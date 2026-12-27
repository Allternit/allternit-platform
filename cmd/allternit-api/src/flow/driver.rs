//! What automation steps do on this computer: bot turns, commands, app reads and GitHub checks.
//!
//! The engine may drop any of these futures at any await. Whatever outlives a future is held by a
//! guard that ends it on drop: [`Group`] for a command's processes, [`Loose`] for a session the run
//! does not know yet. Once `on_session` took a session, the engine ends it through `abort`.
//! Nothing here sends, writes to an app or approves; that is `effects.rs`.

use super::engine::{Collected, Covered, Driver, Item, Job, OnSession, Outcome};
use super::store::Result;
use super::types::{
    self, AppStep, BotStep, CommandStep, IfStep, IphoneStep, PlanStep, Reads, ReplayStep,
};
use super::{approvals, consents, effects, errors, iphone, phone, plan, refs, replay};
use crate::agent_session_routes::{self as sessions, TurnEnd};
use crate::connector_routes as connectors;
use crate::db::DbHandle;
use crate::mail_connector_bridge as mail;
use crate::mcp_apps::{allow_private_hosts, load_user_connectors, Connector};
use crate::mcp_user_proxy as proxy;
use crate::open_connector_proxy as sidecar;
use crate::routine_local_scheduler::{run_marker, user_kernel_scope};
use crate::AppState;
use async_trait::async_trait;
use axum::extract::{Path as UrlPath, State};
use axum::http::{HeaderMap, HeaderValue};
use axum::response::IntoResponse;
use axum::Json;
use rusqlite::{params, OptionalExtension};
use serde_json::{json, Map, Value};
use std::collections::HashSet;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncReadExt};

const STDOUT_MAX: usize = 16 * 1024;
const ERROR_MAX: usize = 2000;
const CHECKS_EVERY: Duration = Duration::from_secs(30);
const BUSY_AGAIN: Duration = Duration::from_secs(15);

pub struct RealDriver {
    state: Arc<AppState>,
    /// `connector action` pairs that ran under the connector service's read guard.
    known_reads: Mutex<HashSet<String>>,
}

impl RealDriver {
    pub fn new(state: Arc<AppState>) -> Self {
        Self {
            state,
            known_reads: Mutex::default(),
        }
    }
}

// ─── Outcomes ──────────────────────────────────────────────────────────────

pub(super) fn failed(message: impl Into<String>, retryable: bool) -> Outcome {
    Outcome::Failed {
        code: "step_failed",
        message: message.into(),
        retryable,
    }
}

fn needs_you(reason: &'static str, message: impl Into<String>) -> Outcome {
    Outcome::NeedsYou {
        reason,
        message: message.into(),
        approval_id: None,
    }
}

fn busy(message: &str) -> Outcome {
    Outcome::Waiting {
        reason: "computer_busy",
        message: message.into(),
        check_after: BUSY_AGAIN,
        partial: None,
    }
}

/// The last `max` bytes of a text, cut between characters.
fn tail(text: &str, max: usize) -> &str {
    let mut from = text.len().saturating_sub(max);
    while !text.is_char_boundary(from) {
        from += 1;
    }
    &text[from..]
}

// ─── Brains ────────────────────────────────────────────────────────────────

/// What contract section 7 says about a brain (`provider/model`) working with nobody there.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum BrainRule {
    Fine,
    ChatOnly,
    /// A program that runs its own tools, whatever a session's rules say.
    OwnProgram,
    /// It runs on a plan whose disclosure the person has not accepted yet.
    NeedsConsent,
}

pub(super) const OWN_PROGRAM: &str =
    "This step's brain can't be limited to reading apps. Pick another brain.";

/// The one vendor's program that the runtime can hold to a step's rules ([`tool_rules`]). The
/// others run their own shell and apps next to those rules, so no step works with them.
const LIMITED_PROGRAM: &str = "claude-cli";

pub(super) fn brain_rule(db: &DbHandle, owner: &str, brain: &str) -> BrainRule {
    let provider = brain.split('/').next().unwrap_or_default();
    let refused = consents::refused(db, owner, brain);
    if refused == Some("brain_chat_only") {
        return BrainRule::ChatOnly;
    }
    let added_by_the_person = db
        .connect()
        .and_then(|conn| {
            conn.query_row(
                "SELECT EXISTS (SELECT 1 FROM custom_cli_tools WHERE id = ?1)",
                params![provider],
                |r| r.get::<_, bool>(0),
            )
        })
        .unwrap_or(true);
    let program = provider != LIMITED_PROGRAM && crate::cli_catalog::find(provider).is_some();
    if added_by_the_person || program {
        return BrainRule::OwnProgram;
    }
    if refused.is_some() {
        return BrainRule::NeedsConsent;
    }
    BrainRule::Fine
}

/// May this brain take a step now?
fn brain_allowed(db: &DbHandle, owner: &str, brain: &str) -> std::result::Result<(), Outcome> {
    match brain_rule(db, owner, brain) {
        BrainRule::Fine => Ok(()),
        BrainRule::ChatOnly => Err(Outcome::failed("brain_chat_only", false)),
        BrainRule::OwnProgram => Err(failed(OWN_PROGRAM, false)),
        BrainRule::NeedsConsent => Err(needs_you(
            "plan_consent",
            errors::message("plan_consent_required"),
        )),
    }
}

/// What every turn of a step carries. It marks the turn as this run's, so the task routes refuse
/// whatever it asks of them, and keeps it on the brain that was chosen.
pub(super) fn turn_marker(job: &Job, brain: &str) -> Value {
    consents::pin(run_marker(&job.automation_id, &job.run_id), brain)
}

/// `{providerID, modelID}` as the runtime takes it, from `provider/model`.
pub(crate) fn model_ref(brain: &str) -> Option<Value> {
    let (provider, model) = brain.split_once('/')?;
    let model = model.strip_prefix(&format!("{provider}/")).unwrap_or(model);
    (!provider.is_empty() && !model.is_empty())
        .then(|| json!({ "providerID": provider, "modelID": model }))
}

// ─── Sessions ──────────────────────────────────────────────────────────────

/// A session no run knows about: dropped, its turn is stopped and it is deleted.
pub(super) struct Loose {
    db: DbHandle,
    id: Option<String>,
}

impl Loose {
    /// Make a session. The making goes on when the caller is dropped, so what comes out of it is
    /// still ended.
    pub(super) async fn open<F>(db: &DbHandle, make: F) -> std::result::Result<Self, String>
    where
        F: Future<Output = std::result::Result<String, String>> + Send + 'static,
    {
        let db = db.clone();
        let made = tokio::spawn(async move { make.await.map(|id| Loose { db, id: Some(id) }) });
        made.await.unwrap_or_else(|e| Err(e.to_string()))
    }

    pub(super) fn id(&self) -> &str {
        self.id.as_deref().unwrap_or_default()
    }

    /// The run knows it now and ends it.
    pub(super) fn keep(mut self) -> String {
        self.id.take().unwrap_or_default()
    }
}

impl Drop for Loose {
    fn drop(&mut self) {
        let (Some(id), Ok(runtime)) = (self.id.take(), tokio::runtime::Handle::try_current())
        else {
            return;
        };
        let db = self.db.clone();
        runtime.spawn(async move {
            stop_turn(&db, &id).await;
            sessions::delete_scratch_session(&db, &id).await;
        });
    }
}

/// Stop a session's turn, and look again: a message that was on its way may start one after all.
async fn stop_turn(db: &DbHandle, session: &str) {
    for _ in 0..3 {
        if let Err(e) = sessions::abort_automation_session(db, session).await {
            tracing::warn!(session, error = %e, "could not stop an automation session");
        }
        tokio::time::sleep(Duration::from_secs(2)).await;
        if !matches!(sessions::turn_end(db, session).await, TurnEnd::Busy) {
            return;
        }
    }
    tracing::warn!(
        session,
        "an automation session is still working after a stop"
    );
}

/// Nothing is allowed. The second rule says that this is a step of a task: a vendor's own program
/// is then started with these rules in place of its own (gizzi `drivers/step-limits.ts`).
fn closed_rules() -> Vec<Value> {
    ["*", "automation_step"]
        .iter()
        .map(|p| json!({ "permission": p, "pattern": "*", "action": "deny" }))
        .collect()
}

/// Everything is refused except what is listed; the runtime takes the last rule that matches.
/// So no turn can send, ask, start another agent, or make, change or run a task. It gets the web or
/// the person's apps and drive, never both ([`Reads`]).
pub(super) fn tool_rules(shell: bool, edits: bool, reads: Reads, app_tools: &[String]) -> Value {
    const READS: &[&str] = &[
        "read",
        "glob",
        "grep",
        "list",
        "lsp",
        "current_time",
        "todoread",
        "todowrite",
        "get_context_remaining",
        "history_recall",
        "tool_search",
        "skill",
        "memory_list",
        "memory_recall",
    ];
    // `codesearch` asks a search service on the web; it doesn't look in the person's files.
    const WEB: &[&str] = &["webfetch", "websearch", "codesearch"];
    const DRIVE: &[&str] = &["drive_search", "drive_read"];
    // The connector service's own tools; `read_action` refuses every request that writes.
    const APP_READS: &[&str] = &[
        "list_apps",
        "search_actions",
        "get_action_guide",
        "read_action",
    ];
    let rule = |permission: &str, pattern: &str, action: &str| json!({ "permission": permission, "pattern": pattern, "action": action });
    let app = |tool: &str| format!("mcp__{}__{tool}", proxy::PROXY_SERVER_NAME);

    let mut rules = closed_rules();
    rules.extend(READS.iter().map(|t| rule(t, "*", "allow")));
    match reads {
        Reads::Web => rules.extend(WEB.iter().map(|t| rule(t, "*", "allow"))),
        Reads::Apps => {
            rules.extend(DRIVE.iter().map(|t| rule(t, "*", "allow")));
            rules.extend(APP_READS.iter().map(|t| rule(&app(t), "*", "allow")));
            rules.extend(app_tools.iter().map(|t| rule(&app(t), "*", "allow")));
        }
    }
    for (on, tool) in [(edits, "edit"), (edits, "apply_patch"), (shell, "bash")] {
        if on {
            rules.push(rule(tool, "*", "allow"));
        }
    }
    // Secrets stay unread, as they are for every agent.
    rules.push(rule("read", "*.env", "deny"));
    rules.push(rule("read", "*.env.*", "deny"));
    rules.push(rule("read", "*.env.example", "allow"));
    Value::Array(rules)
}

/// What a turn is told about its own limits.
pub(super) fn reads_note(reads: Reads) -> &'static str {
    match reads {
        Reads::Web => {
            "You can search and open web pages. Your person's apps are off for this step, so you \
             can't read their mail, calendar, drive or other apps. If the work needs them, say so \
             in your answer."
        }
        Reads::Apps => {
            "You can read your person's apps but not send or change anything in them. The web is \
             off for this step: you can't search it or open pages, and don't try another way. If \
             the work needs it, say so in your answer."
        }
    }
}

/// Say in the result, or in what went wrong, what this turn could read and what it went without.
pub(super) fn with_reads(outcome: Outcome, reads: Reads) -> Outcome {
    match outcome {
        Outcome::Done(mut result) => {
            result["reads"] = json!(reads.as_str());
            Outcome::Done(result)
        }
        Outcome::Failed {
            code,
            message,
            retryable,
        } => Outcome::Failed {
            code,
            message: format!("{message} {}", reads.off()),
            retryable,
        },
        other => other,
    }
}

fn bot_prompt(job: &Job, step: &BotStep, reads: Reads) -> String {
    let mut text = format!(
        "[routine: {}]\nYou are doing the step \"{}\" of an automatic task. Nobody is there to \
         answer questions. You can't send anything, and you can't make or run tasks. {}\n{}\n\n{}",
        job.automation_name.replace([']', '\n'], " "),
        job.title,
        reads_note(reads),
        refs::DATA_NOTE,
        step.instructions
    );
    if let Some(note) = &job.note {
        text.push_str(
            "\n\nThis step runs again. This is why: a note from your person, or what a later \
             check printed. Fix what it points at.\n",
        );
        text.push_str(&refs::as_data("why", note));
    }
    if !step.output_fields.is_empty() {
        let shape: Vec<String> = step
            .output_fields
            .iter()
            .map(|f| format!("{}: …", json!(f)))
            .collect();
        text.push_str(&format!(
            "\n\nEnd your answer with one JSON object with exactly these fields, and write \
             nothing after it:\n{{{}}}",
            shape.join(", ")
        ));
    }
    text
}

/// `{text, <fields>…}` from an answer that must end with a JSON object holding every field.
pub(super) fn read_answer(answer: &str, fields: &[String]) -> std::result::Result<Value, String> {
    let answer = answer.trim();
    if fields.is_empty() {
        return Ok(json!({ "text": answer }));
    }
    let body = answer.strip_suffix("```").unwrap_or(answer).trim_end();
    // The outermost object that runs to the very end.
    let found = body.match_indices('{').find_map(|(at, _)| {
        let object: Map<String, Value> = serde_json::from_str(&body[at..]).ok()?;
        Some((at, object))
    });
    let Some((at, object)) = found else {
        return Err(format!(
            "The answer didn't end with the values this step has to give: {}.",
            fields.join(", ")
        ));
    };
    let words = body[..at].trim_end();
    let words = words
        .strip_suffix("```json")
        .or_else(|| words.strip_suffix("```"))
        .unwrap_or(words)
        .trim_end();
    let mut out = Map::new();
    out.insert("text".into(), json!(words));
    let mut missing = Vec::new();
    for field in fields {
        match object.get(field) {
            Some(value) if !value.is_null() => {
                out.insert(field.clone(), value.clone());
            }
            _ => missing.push(field.as_str()),
        }
    }
    if missing.is_empty() {
        Ok(Value::Object(out))
    } else {
        Err(format!("The answer is missing: {}.", missing.join(", ")))
    }
}

/// Only a plain yes or no counts.
fn read_yes_no(answer: &str) -> Option<&'static str> {
    let word = answer.trim();
    let word = word.strip_suffix('.').unwrap_or(word);
    if word.eq_ignore_ascii_case("yes") {
        Some("yes")
    } else if word.eq_ignore_ascii_case("no") {
        Some("no")
    } else {
        None
    }
}

fn answered(answer: &str, fields: &[String]) -> Outcome {
    match read_answer(answer, fields) {
        Ok(result) => Outcome::Done(result),
        Err(why) => failed(why, true),
    }
}

/// A turn that ended with an error instead of an answer.
pub(super) fn turn_failed(error: &str) -> Outcome {
    if crate::routine_local_scheduler::classify(error) == "lane_blocked" {
        return needs_you("sign_in", tail(error, ERROR_MAX));
    }
    failed(tail(error, ERROR_MAX), true)
}

/// Absolute, `~/…`, or a folder in the person's home.
fn folder(workdir: &str) -> std::result::Result<PathBuf, Outcome> {
    let home = dirs::home_dir().unwrap_or_default();
    let path = match workdir.strip_prefix("~/") {
        Some(rest) => home.join(rest),
        None if workdir == "~" => home,
        None => home.join(workdir),
    };
    if path.is_dir() {
        Ok(path)
    } else {
        Err(failed(
            format!("The folder \"{workdir}\" isn't on this computer."),
            false,
        ))
    }
}

/// A bot's name, when it is this owner's and not deleted.
pub(super) fn bot_name(conn: &rusqlite::Connection, owner: &str, bot_id: &str) -> Option<String> {
    if crate::trash::is_trashed(conn, &["bot"], bot_id) {
        return None;
    }
    conn.query_row(
        "SELECT name FROM agents WHERE id = ?1 AND user_id = ?2",
        params![bot_id, owner],
        |r| r.get(0),
    )
    .optional()
    .ok()
    .flatten()
}

/// The brain this computer uses when nobody picked one.
fn usual_brain() -> Option<String> {
    let (provider, model) = crate::default_model();
    Some(format!("{provider}/{model}"))
}

impl RealDriver {
    fn bot_name(&self, owner: &str, bot_id: &str) -> Option<String> {
        bot_name(&self.state.db.connect().ok()?, owner, bot_id)
    }

    /// The bot's name, when a step may work with it.
    pub(super) fn usable_bot(
        &self,
        owner: &str,
        bot: &str,
    ) -> std::result::Result<String, Outcome> {
        let db = &self.state.db;
        let Some(name) = self.bot_name(owner, bot) else {
            return Err(failed("The bot of this step isn't there any more.", false));
        };
        // Their tools can't be limited from here, so a step may not run on them.
        if crate::bot_routing::terminal_binding(db, bot).is_some()
            || crate::placement::bot_target(db, bot).is_some()
        {
            return Err(failed(
                format!("{name} works in a terminal or on another computer, so it can't do this step here. Pick another bot."),
                false,
            ));
        }
        Ok(name)
    }

    /// The brain a bot uses by itself.
    pub(super) fn bot_brain(&self, bot: &str) -> Option<String> {
        let model = sessions::bot_turn_model(&self.state.db, "", bot)?;
        let (provider, id) = (model["providerID"].as_str()?, model["modelID"].as_str()?);
        Some(format!("{provider}/{id}"))
    }

    /// The bot's own project folder, where its turns work when the step names none.
    pub(super) fn bot_folder(&self, bot_id: &str) -> Option<String> {
        let conn = self.state.db.connect().ok()?;
        conn.query_row(
            "SELECT json_extract(config, '$.projectWorkspace.directory') FROM agents WHERE id = ?1",
            params![bot_id],
            |r| r.get::<_, Option<String>>(0),
        )
        .ok()
        .flatten()
        .filter(|d| !d.is_empty())
    }

    /// Read from the account whether the brain [`Self::brain`] is going to take may be used.
    async fn look_up_consent(&self, job: &Job, usual: impl FnOnce() -> Option<String> + Send) {
        let brain = job.brain.clone().or_else(usual);
        consents::look(&self.state.db, &job.owner, brain.as_deref()).await;
    }

    /// The brain a turn runs on: the step's or task's, else `usual`.
    pub(super) fn brain(
        &self,
        job: &Job,
        usual: impl FnOnce() -> Option<String>,
    ) -> std::result::Result<String, Outcome> {
        let brain = job
            .brain
            .clone()
            .or_else(usual)
            .filter(|b| model_ref(b).is_some())
            .ok_or_else(|| needs_you("brain", errors::message("no_brain")))?;
        brain_allowed(&self.state.db, &job.owner, &brain)?;
        Ok(brain)
    }

    /// What this go at a step reads, from the definition its run started with.
    pub(super) fn reads(&self, job: &Job) -> std::result::Result<Reads, Outcome> {
        let stored = self.state.db.connect().and_then(|conn| {
            conn.query_row(
                "SELECT definition FROM flow_runs WHERE id = ?1 AND owner = ?2",
                params![job.run_id, job.owner],
                |r| r.get::<_, String>(0),
            )
        });
        let def = stored
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .and_then(|value: Value| types::parse(&value).ok());
        def.and_then(|def| Some(def.reads(def.step(&job.step_id)?, job.note.is_some())))
            .ok_or_else(|| Outcome::failed("internal", true))
    }

    /// The app tools a turn gets: none while it has the web.
    pub(super) async fn app_tools_for(&self, owner: &str, reads: Reads) -> Vec<String> {
        match reads {
            Reads::Web => Vec::new(),
            Reads::Apps => self.app_tools(owner).await,
        }
    }

    /// `None`: a turn can start now.
    pub(super) async fn held_up(&self, owner: &str) -> Option<Outcome> {
        if crate::bots_pause::is_paused_db(&self.state.db, owner) {
            return Some(busy(
                "Your bots are paused. This goes on when you resume them.",
            ));
        }
        if !crate::platform_agents::gizzi_ready().await {
            return Some(busy("Allternit is still starting on this computer."));
        }
        None
    }

    /// Tools of the person's own app connections that a turn may use with nobody there.
    async fn app_tools(&self, owner: &str) -> Vec<String> {
        let actor = proxy::TokenActor::Person;
        let caller = proxy::RpcCaller::Turn {
            session_id: "",
            actor: &actor,
        };
        let body = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" });
        let listed =
            proxy::dispatch_rpc(&self.state, owner, caller, &body, allow_private_hosts()).await;
        let tools = listed.and_then(|l| l["result"]["tools"].as_array().cloned());
        tools
            .unwrap_or_default()
            .iter()
            .filter(|t| proxy::runs_unattended(t))
            .filter_map(|t| t["name"].as_str().map(str::to_string))
            .collect()
    }

    async fn bot_turn(
        &self,
        job: &Job,
        step: &BotStep,
        code: bool,
        on_session: OnSession<'_>,
    ) -> std::result::Result<Outcome, Outcome> {
        let db = &self.state.db;
        let bot = step.bot_id.clone();
        let name = self.usable_bot(&job.owner, &bot)?;
        self.look_up_consent(job, || self.bot_brain(&bot)).await;
        let brain = self.brain(job, || self.bot_brain(&bot))?;
        if code && brain.starts_with("chatgpt/") {
            return Err(failed(
                "ChatGPT can only write text in a task, not change files. Pick another brain for this step.",
                false,
            ));
        }
        let dir = match step.workdir.as_deref() {
            Some(dir) => Some(folder(dir)?.to_string_lossy().into_owned()),
            None => self.bot_folder(&bot),
        };
        if let Some(wait) = self.held_up(&job.owner).await {
            return Err(wait);
        }
        // `code` works in the shell. A `bot` step only edits files in a folder the step names.
        let edits = code || step.workdir.is_some();
        let reads = self.reads(job)?;
        let apps = self.app_tools_for(&job.owner, reads).await;
        let rules = tool_rules(code, edits, reads, &apps);

        let made = {
            let (db, bot, name) = (db.clone(), bot.clone(), name.clone());
            let title = format!("{}: {}", job.automation_name, job.title);
            async move {
                sessions::create_bot_thread_session_in(
                    &db,
                    &bot,
                    &name,
                    &title,
                    false,
                    None,
                    dir.as_deref(),
                )
                .await
            }
        };
        let session = Loose::open(db, made).await.map_err(|e| failed(e, true))?;
        if crate::gateway_runner::is_vendor_session(db, session.id()) {
            return Err(failed(
                format!("{name} works in another company's app, so it can't do this step here. Pick another bot."),
                false,
            ));
        }
        // Limited first: without its rules the session never gets a turn.
        sessions::restrict_session(session.id(), rules)
            .await
            .map_err(|e| failed(e, true))?;
        if !on_session(session.id()) {
            return Err(failed("This step was stopped.", false));
        }
        let session = session.keep();
        let marker = turn_marker(job, &brain);
        let text = bot_prompt(job, step, reads);
        let turn =
            sessions::send_bot_turn_marked(db, &session, &bot, &text, Some(&brain), &marker).await;
        let end = match turn {
            Ok(answer) => answered(&answer, &step.output_fields),
            Err(error) => {
                let digest = sessions::latest_turn_digest(db, &session).await;
                match digest.and_then(|d| d.blocked) {
                    Some(tool) => failed(
                        format!(
                            "The bot tried to use {tool}, which it can't do on its own in a task."
                        ),
                        true,
                    ),
                    None => turn_failed(&error),
                }
            }
        };
        Ok(with_reads(end, reads))
    }

    async fn yes_or_no(&self, job: &Job, step: &IfStep) -> std::result::Result<Outcome, Outcome> {
        let db = &self.state.db;
        self.look_up_consent(job, usual_brain).await;
        let brain = self.brain(job, usual_brain)?;
        if let Some(wait) = self.held_up(&job.owner).await {
            return Err(wait);
        }
        let made = {
            let (db, title) = (
                db.clone(),
                format!("{}: {}", job.automation_name, job.title),
            );
            async move { sessions::create_plain_session(&db, &title, None, None).await }
        };
        // Never kept: it is ended and deleted when this returns or is dropped.
        let session = Loose::open(db, made).await.map_err(|e| failed(e, true))?;
        sessions::restrict_session(session.id(), Value::Array(closed_rules()))
            .await
            .map_err(|e| failed(e, true))?;
        let text = format!(
            "Answer this question for an automatic task with one word, yes or no, and nothing \
             else.\n{}\n\n{}",
            refs::DATA_NOTE,
            step.question
        );
        let marker = turn_marker(job, &brain);
        let turn =
            sessions::send_session_turn(db, session.id(), &text, &marker, model_ref(&brain)).await;
        Ok(match turn {
            Ok(answer) => match read_yes_no(&answer) {
                Some(answer) => Outcome::Done(json!({ "answer": answer })),
                None => failed("The answer was neither yes nor no.", true),
            },
            Err(error) => turn_failed(&error),
        })
    }
}

// ─── Commands ──────────────────────────────────────────────────────────────

/// A command's process group. Dropped, everything in it is killed.
struct Group(Option<u32>);

impl Group {
    fn kill(&mut self) {
        #[cfg(unix)]
        if let Some(pid) = self.0.take() {
            // SAFETY: only sends a signal; the group was made for this command.
            unsafe {
                libc::killpg(pid as libc::pid_t, libc::SIGKILL);
            }
        }
    }
}

impl Drop for Group {
    fn drop(&mut self) {
        self.kill();
    }
}

struct Ran {
    /// `None`: ended by a signal.
    code: Option<i32>,
    stdout: String,
    stderr: String,
}

/// The person's own shell, as a login shell so their programs are found.
fn shell() -> String {
    std::env::var("SHELL")
        .ok()
        .filter(|s| Path::new(s).is_absolute() && Path::new(s).is_file())
        .unwrap_or_else(|| "sh".into())
}

/// Keep only the end of what a stream says.
async fn read_tail(stream: Option<impl AsyncRead + Unpin>, max: usize) -> String {
    let mut kept: Vec<u8> = Vec::new();
    if let Some(mut stream) = stream {
        let mut chunk = vec![0u8; 8 * 1024];
        while let Ok(n) = stream.read(&mut chunk).await {
            if n == 0 {
                break;
            }
            kept.extend_from_slice(&chunk[..n]);
            if kept.len() > max {
                kept.drain(..kept.len() - max);
            }
        }
    }
    // A character cut in half at the start is dropped, not shown broken.
    let from = kept
        .iter()
        .take(3)
        .take_while(|b| (**b & 0xC0) == 0x80)
        .count();
    let text = String::from_utf8_lossy(&kept[from..]);
    tail(&text, max).to_string()
}

async fn run_command(shell: &str, step: &CommandStep, dir: &Path) -> std::io::Result<Ran> {
    let mut command = tokio::process::Command::new(shell);
    command
        .arg("-lc")
        .arg(&step.command)
        .env_clear()
        .envs(crate::tool_routes::safe_subprocess_env())
        .envs(&step.env)
        .current_dir(dir)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    #[cfg(unix)]
    command.process_group(0);
    let mut child = command.spawn()?;
    let mut group = Group(child.id());
    let (out, err) = (child.stdout.take(), child.stderr.take());
    let ended = async {
        let status = child.wait().await;
        // What it left in the background ends too, which also closes the pipes.
        group.kill();
        status
    };
    let (status, stdout, stderr) =
        tokio::join!(ended, read_tail(out, STDOUT_MAX), read_tail(err, ERROR_MAX));
    Ok(Ran {
        code: status?.code(),
        stdout,
        stderr,
    })
}

fn command_ended(ran: Ran) -> Outcome {
    if ran.code == Some(0) {
        return Outcome::Done(json!({ "stdout": ran.stdout, "exitCode": 0 }));
    }
    let how = match ran.code {
        Some(code) => format!("The command ended with exit code {code}."),
        None => "The command was ended before it finished.".to_string(),
    };
    // A step this goes back to reads it to know what to fix.
    let said = format!("{}\n{}", tail(&ran.stdout, ERROR_MAX), ran.stderr);
    failed(format!("{how}\n{}", said.trim()).trim_end(), true)
}

impl RealDriver {
    /// The same gates as the shell tool (`tool_routes`).
    async fn command_allowed(
        &self,
        job: &Job,
        step: &CommandStep,
    ) -> std::result::Result<(), String> {
        use crate::authority::check::{check, Action, CheckCtx, Source};
        use crate::permission_policy::{evaluate, PermissionAction};
        if !self.state.config.host_control_enabled() {
            return Err("Commands are turned off on this computer.".into());
        }
        let policy = self.state.config.active_permission_policy();
        if !matches!(
            evaluate(policy.as_ref(), "shell.exec", None, None),
            PermissionAction::Allow
        ) {
            return Err("This computer's rules don't let a task run commands.".into());
        }
        let scope = user_kernel_scope(&self.state.db, &job.owner);
        let ctx = CheckCtx::new(self.state.db.clone(), &job.owner, scope.as_deref())
            .with_run_id(Some(job.run_id.clone()));
        let args = json!({ "command": step.command, "cwd": step.workdir });
        let action = Action::new(Source::Native, "shell.exec", &args);
        if check(&ctx, &action).await.into_tool_result().is_err() {
            return Err("This computer's rules don't let a task run this command.".into());
        }
        Ok(())
    }
}

// ─── Apps ──────────────────────────────────────────────────────────────────

/// Where a step's app is reached.
pub(super) enum App {
    /// An MCP server the person connected.
    Mcp(Connector),
    /// One of the apps this server talks to itself (GitHub, …).
    Curated,
    /// The connector service, which holds a read to requests that can't write.
    Service,
}

/// `(code, message)` of a read that didn't work.
pub(super) type AppError = (String, String);

fn app_failed((code, message): AppError) -> Outcome {
    match code.as_str() {
        "not_connected" | "connector_unauthorized" | "account_not_found" => {
            needs_you("sign_in", "Connect this app again, then try again.")
        }
        "not_read_only" | "read_only_refused" => failed(
            "This would change something in the app, so it needs your yes first. Nothing was changed.",
            false,
        ),
        _ => failed(format!("The app didn't answer as it should: {}", tail(&message, ERROR_MAX)), true),
    }
}

/// Whether an action's own name (`list_messages`, `gmail.list_messages`) says that it reads.
/// Any other name needs a yes.
fn named_as_read(tool: &str) -> bool {
    const READS: &[&str] = &[
        "browse", "check", "count", "describe", "download", "export", "fetch", "find", "get",
        "list", "lookup", "query", "read", "retrieve", "search", "show", "view",
    ];
    let name = tool.rsplit('.').next().unwrap_or(tool);
    READS.contains(&name.split('_').next().unwrap_or_default())
}

/// Take a field out of a JSON object; `Null` when it isn't there.
pub(super) fn take(from: &mut Value, key: &str) -> Value {
    from.get_mut(key).map(Value::take).unwrap_or_default()
}

/// The bare output of an MCP tool result.
pub(super) fn tool_output(result: Value) -> std::result::Result<Value, AppError> {
    let texts: Vec<&str> = result["content"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|p| p["text"].as_str())
        .collect();
    let body = match &result["structuredContent"] {
        Value::Null => match texts.as_slice() {
            [] => Value::Null,
            [one] => serde_json::from_str(one).unwrap_or_else(|_| json!(one)),
            many => json!(many.join("\n")),
        },
        structured => structured.clone(),
    };
    if result["isError"] == json!(true) {
        let code = body["error"]["code"].as_str().unwrap_or("app_error");
        let message = body["error"]["message"].as_str().map(str::to_string);
        return Err((code.into(), message.unwrap_or_else(|| texts.join("\n"))));
    }
    Ok(body)
}

/// The connector service wraps what an action gave in `{ok, data}` or `{ok: false, error}`.
fn service_output(result: Value) -> std::result::Result<Value, AppError> {
    let mut body = tool_output(result)?;
    if body["ok"] == json!(true) {
        return Ok(take(&mut body, "data"));
    }
    let text = |key: &str| body["error"][key].as_str().map(str::to_string);
    Err((
        text("code").unwrap_or_else(|| "app_error".into()),
        text("message").unwrap_or_else(|| "the app gave no answer".into()),
    ))
}

pub(super) async fn find_app(state: &Arc<AppState>, owner: &str, id: &str) -> App {
    // An app connected through its own MCP server is a catalog row that names the server.
    let server: Option<String> = state.db.connect().ok().and_then(|conn| {
        conn.query_row(
            "SELECT COALESCE(json_extract(metadata, '$.official_mcp.mcp_connector_id'),
                             json_extract(metadata, '$.managed.mcp_connector_id'))
             FROM connector_connections
             WHERE connector_id = ?1 AND user_id = ?2 AND status = 'connected'
               AND json_valid(metadata)
             ORDER BY is_default DESC, updated_at DESC LIMIT 1",
            params![id, owner],
            |r| r.get::<_, Option<String>>(0),
        )
        .optional()
        .ok()
        .flatten()
        .flatten()
    });
    let wanted = server.as_deref().unwrap_or(id);
    let theirs = load_user_connectors(state, owner, allow_private_hosts()).await;
    if let Some(found) = theirs.into_iter().find(|c| c.id == wanted) {
        App::Mcp(found)
    } else if connectors::is_curated(id) {
        App::Curated
    } else {
        App::Service
    }
}

/// One request through a curated app's own connection: this server's status and answer.
pub(super) async fn curated_call(
    state: &Arc<AppState>,
    owner: &str,
    id: &str,
    body: Value,
) -> std::result::Result<(u16, Value), String> {
    // Only a curated app: any other goes through the service, where mail has a gate of its own.
    if !connectors::is_curated(id) {
        return Err("This app isn't available any more.".into());
    }
    let mut headers = HeaderMap::new();
    let user = HeaderValue::from_str(owner).map_err(|e| e.to_string())?;
    headers.insert("x-allternit-user-id", user);
    let body: connectors::ExecuteBody = serde_json::from_value(body).map_err(|e| e.to_string())?;
    let response = connectors::execute_connector(
        State(state.clone()),
        None,
        None,
        headers,
        UrlPath(id.to_string()),
        Json(body),
    )
    .await
    .into_response();
    let status = response.status().as_u16();
    // The request is over by now: an answer too big to read doesn't change what happened.
    let bytes = axum::body::to_bytes(response.into_body(), 8 * 1024 * 1024)
        .await
        .unwrap_or_default();
    Ok((
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    ))
}

impl RealDriver {
    async fn app(&self, owner: &str, id: &str) -> App {
        find_app(&self.state, owner, id).await
    }

    /// One GET through a curated app's own connection.
    async fn curated(
        &self,
        owner: &str,
        id: &str,
        body: Value,
    ) -> std::result::Result<Value, AppError> {
        let (status, mut answer) = curated_call(&self.state, owner, id, body)
            .await
            .map_err(|e| ("internal".to_string(), e))?;
        if (200..300).contains(&status) {
            return Ok(take(&mut answer, "result"));
        }
        let text = |v: &Value| v.as_str().map(str::to_string);
        // The app's own 401 comes back as this server's status, with its answer in `result`.
        let code = match status {
            401 => "not_connected".to_string(),
            _ => text(&answer["error"]).unwrap_or_else(|| "app_error".into()),
        };
        let message = text(&answer["message"])
            .or_else(|| text(&answer["result"]["message"]))
            .unwrap_or_else(|| status.to_string());
        Err((code, message))
    }

    /// One action under the connector service's read guard: a request that could write is refused
    /// before it leaves this computer. Some services change things through GET, so the action's
    /// name has to say that it reads as well.
    async fn guarded(
        &self,
        owner: &str,
        id: &str,
        tool: &str,
        args: &Map<String, Value>,
    ) -> std::result::Result<Value, AppError> {
        if !named_as_read(tool) {
            return Err(("not_read_only".into(), String::new()));
        }
        let down = |e: sidecar::ProxyError| ("app_error".to_string(), e.message);
        let provider = sidecar::get_provider(id).await.map_err(down)?;
        let action = connectors::resolve_action_id(id, &sidecar::sidecar_id(id), tool, &provider)
            .map_err(|_| {
            (
                "unknown_action".to_string(),
                format!("There is no {tool} in this app."),
            )
        })?;
        let input = Value::Object(args.clone());
        let account = match mail::service(id) {
            Some(service) => {
                let bare = action.rsplit('.').next().unwrap_or_default();
                mail::task_access(&self.state.db, owner, service, bare, &input, None, true)
                    .await
                    .map_err(|e| (e.code.to_string(), e.message))?
                    .0
            }
            None => connectors::sidecar_alias(&self.state.db, owner, id, None, None)
                .await
                .map_err(|_| ("account_not_found".to_string(), String::new()))?,
        };
        let body = json!({
            "jsonrpc": "2.0", "id": 1, "method": "tools/call",
            "params": { "name": "read_action", "arguments": { "actionId": action, "input": input } },
        });
        let mut answer = sidecar::proxy_mcp(&account, body).await.map_err(down)?;
        if let Some(message) = answer["error"]["message"].as_str() {
            return Err(("app_error".into(), message.to_string()));
        }
        let output = service_output(take(&mut answer, "result"))?;
        self.known_reads_guard().insert(format!("{id} {tool}"));
        Ok(output)
    }

    fn known_reads_guard(&self) -> std::sync::MutexGuard<'_, HashSet<String>> {
        self.known_reads.lock().unwrap_or_else(|e| e.into_inner())
    }
}

// ─── GitHub checks ─────────────────────────────────────────────────────────

/// `None`: still going, or nothing there yet. Both are the bodies GitHub gives for one commit.
fn checks_passed(runs: &[Value], status: &Value) -> Option<bool> {
    let statuses = status["total_count"].as_i64().unwrap_or(0);
    let old = (statuses > 0).then(|| status["state"].as_str().unwrap_or("pending"));
    if runs.is_empty() && old.is_none() {
        return None;
    }
    let going = runs.iter().any(|r| r["status"] != "completed") || old == Some("pending");
    if going {
        return None;
    }
    let fine = |r: &Value| {
        matches!(
            r["conclusion"].as_str(),
            Some("success" | "neutral" | "skipped")
        )
    };
    Some(runs.iter().all(fine) && old.is_none_or(|s| s == "success"))
}

/// `owner/name`, as it goes into a path.
fn repo_ok(repo: &str) -> bool {
    let part = |s: &str| {
        !s.is_empty()
            && s != "."
            && s != ".."
            && s.bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
    };
    repo.split_once('/')
        .is_some_and(|(owner, name)| part(owner) && part(name))
}

impl RealDriver {
    async fn checks(
        &self,
        owner: &str,
        repo: &str,
        git_ref: &str,
    ) -> std::result::Result<Option<bool>, AppError> {
        let commit = format!("/repos/{repo}/commits/{}", urlencoding::encode(git_ref));
        let mut runs: Vec<Value> = Vec::new();
        for page in 1..=10 {
            let path = format!("{commit}/check-runs?per_page=100&page={page}");
            let mut answer = self
                .curated(owner, "github", json!({ "path": path, "method": "GET" }))
                .await?;
            let total = answer["total_count"].as_u64().unwrap_or(0) as usize;
            let Value::Array(more) = take(&mut answer, "check_runs") else {
                break;
            };
            let last = more.is_empty();
            runs.extend(more);
            if last || runs.len() >= total {
                break;
            }
        }
        let path = format!("{commit}/status");
        let status = self
            .curated(owner, "github", json!({ "path": path, "method": "GET" }))
            .await?;
        Ok(checks_passed(&runs, &status))
    }
}

// ─── The driver ────────────────────────────────────────────────────────────

fn either(outcome: std::result::Result<Outcome, Outcome>) -> Outcome {
    outcome.unwrap_or_else(|e| e)
}

#[async_trait]
impl Driver for RealDriver {
    async fn bot(
        &self,
        job: &Job,
        step: &BotStep,
        code: bool,
        on_session: OnSession<'_>,
    ) -> Outcome {
        either(self.bot_turn(job, step, code, on_session).await)
    }

    async fn command(&self, job: &Job, step: &CommandStep) -> Outcome {
        if let Err(why) = self.command_allowed(job, step).await {
            return failed(why, false);
        }
        let dir = match folder(step.workdir.as_deref().unwrap_or("~")) {
            Ok(dir) => dir,
            Err(gone) => return gone,
        };
        match run_command(&shell(), step, &dir).await {
            Ok(ran) => command_ended(ran),
            Err(e) => failed(format!("The command could not start: {e}"), true),
        }
    }

    async fn decide(&self, job: &Job, step: &IfStep) -> Outcome {
        either(self.yes_or_no(job, step).await)
    }

    async fn app_is_read_only(&self, job: &Job, step: &AppStep) -> bool {
        let (id, tool) = (step.connector_id.as_str(), step.tool.as_str());
        match self.app(&job.owner, id).await {
            App::Mcp(server) => proxy::unattended_tool(
                &self.state,
                &job.owner,
                &server,
                tool,
                allow_private_hosts(),
            )
            .await
            .is_some(),
            App::Curated => connectors::curated_read(id, tool),
            // The service has no list of reads. An action that ran to its end under the guard sent
            // nothing but reads; anything else stays unknown.
            App::Service => {
                let known = self.known_reads_guard().contains(&format!("{id} {tool}"));
                known || self.guarded(&job.owner, id, tool, &step.args).await.is_ok()
            }
        }
    }

    async fn app_read(&self, job: &Job, step: &AppStep) -> Outcome {
        let (id, tool) = (step.connector_id.as_str(), step.tool.as_str());
        let args = Value::Object(step.args.clone());
        let read = match self.app(&job.owner, id).await {
            App::Mcp(server) => proxy::call_unattended(
                &self.state,
                &job.owner,
                &server,
                tool,
                args,
                allow_private_hosts(),
            )
            .await
            .map_err(|e| (e.code.to_string(), e.message))
            .and_then(tool_output),
            App::Curated if connectors::curated_read(id, tool) => {
                let body = json!({ "tool": tool, "input": args });
                self.curated(&job.owner, id, body).await
            }
            App::Curated => Err(("not_read_only".into(), String::new())),
            App::Service => self.guarded(&job.owner, id, tool, &step.args).await,
        };
        match read {
            Ok(output) => Outcome::Done(output),
            Err(e) => app_failed(e),
        }
    }

    async fn github_checks(&self, job: &Job, repo: &str, git_ref: &str) -> Outcome {
        if !repo_ok(repo) || git_ref.trim().is_empty() {
            return failed(
                "This step needs a repository and a branch or commit.",
                false,
            );
        }
        match self.checks(&job.owner, repo, git_ref).await {
            Ok(Some(passed)) => Outcome::Done(json!({ "passed": passed, "timedOut": false })),
            Ok(None) => Outcome::Waiting {
                reason: "event",
                message: format!("Waiting for the checks of {repo}."),
                check_after: CHECKS_EVERY,
                partial: None,
            },
            Err(e) => app_failed(e),
        }
    }

    async fn collect(&self, job: &Job, step: &BotStep, session_id: &str) -> Collected {
        let end = match sessions::turn_end(&self.state.db, session_id).await {
            TurnEnd::Busy => return Collected::Busy,
            TurnEnd::Gone => return Collected::Gone,
            TurnEnd::Ended(Ok(answer)) => answered(&answer, &step.output_fields),
            TurnEnd::Ended(Err(error)) => turn_failed(&error),
        };
        Collected::Ended(match self.reads(job) {
            Ok(reads) => with_reads(end, reads),
            Err(_) => end,
        })
    }

    async fn abort(&self, _owner: &str, session_id: &str) {
        stop_turn(&self.state.db, session_id).await;
    }

    async fn left_going(&self, owner: &str, run_id: &str) {
        phone::see_out(&self.state, owner, run_id).await;
    }

    async fn request_approval(&self, job: &Job, covered: &[Covered]) -> Result<Outcome> {
        approvals::request_approval(&self.state, job, covered).await
    }

    async fn send(&self, job: &Job, items: &[Item], each: bool) -> Result<Outcome> {
        effects::send(&self.state, job, items, each).await
    }

    async fn replies(&self, job: &Job, of_step: &str) -> Result<Outcome> {
        phone::replies(&self.state, job, of_step).await
    }

    async fn iphone(&self, job: &Job, step: &IphoneStep) -> Result<Outcome> {
        iphone::run(&self.state, job, step).await
    }

    async fn replay(&self, job: &Job, step: &ReplayStep) -> Result<Outcome> {
        replay::run(&self.state, job, step).await
    }

    async fn plan(&self, job: &Job, step: &PlanStep, on_session: OnSession<'_>) -> Result<Outcome> {
        let bot = step.bot_id.as_deref().filter(|b| !b.is_empty());
        let usual = || bot.map_or_else(usual_brain, |bot| self.bot_brain(bot));
        self.look_up_consent(job, usual).await;
        plan::run(&self.state, job, step, on_session).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_program_that_keeps_to_the_steps_rules_works_in_a_task() {
        let dir = std::env::temp_dir().join(format!("flow-brains-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let db = DbHandle::new(dir.join("test.db")).unwrap();
        let rule = |brain: &str| brain_rule(&db, "ann", brain);
        assert_eq!(rule("allternit/fast"), BrainRule::Fine);
        assert_eq!(rule("plan/claude/sonnet"), BrainRule::ChatOnly);
        assert_eq!(rule("claude-cli/claude-opus-5-5"), BrainRule::NeedsConsent);
        assert_eq!(rule("chatgpt/gpt-6.1-sol"), BrainRule::NeedsConsent);
        assert_eq!(rule("codex-cli/default"), BrainRule::OwnProgram);
        assert_eq!(rule("grok/grok-4.6"), BrainRule::OwnProgram);
    }

    fn step(command: &str) -> CommandStep {
        serde_json::from_value(json!({ "command": command })).unwrap()
    }

    #[tokio::test]
    async fn a_command_keeps_the_end_of_its_output_and_its_exit_code() {
        let long =
            step("i=0; while [ $i -lt 4000 ]; do echo \"line $i\"; i=$((i+1)); done; exit 3");
        let ran = run_command("sh", &long, &std::env::temp_dir())
            .await
            .unwrap();
        assert!(ran.stdout.len() <= STDOUT_MAX);
        assert!(ran.stdout.ends_with("line 3999\n"));
        let Outcome::Failed { message, .. } = command_ended(ran) else {
            panic!("a non-zero exit is a failure");
        };
        assert!(message.contains("exit code 3") && message.contains("line 3999"));
    }

    #[tokio::test]
    async fn an_env_value_is_never_run() {
        let dir = tempfile::tempdir().unwrap();
        let evil = "$(touch hit); \"`touch hit`\"";
        let mut echo = step("printf %s \"$WHO\"");
        echo.env.insert("WHO".into(), evil.into());
        let ran = run_command("sh", &echo, dir.path()).await.unwrap();
        assert_eq!(ran.stdout, evil);
        assert!(!dir.path().join("hit").exists());
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn dropping_a_command_kills_what_it_started() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().to_path_buf();
        // The child of the shell would write after the shell is gone.
        let slow = step("(sleep 2; touch late) & touch began; wait");
        let work = tokio::spawn(async move { run_command("sh", &slow, &path).await.map(|_| ()) });
        for _ in 0..500 {
            if dir.path().join("began").exists() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert!(dir.path().join("began").exists());
        work.abort();
        tokio::time::sleep(Duration::from_secs(3)).await;
        assert!(!dir.path().join("late").exists());
    }

    #[test]
    fn every_output_field_must_be_in_the_answer() {
        let fields = ["happened".to_string(), "steps".to_string()];
        let read = |answer: &str| read_answer(answer, &fields);
        let good = read(
            "Done {ok}.\n```json\n{\"happened\": \"yes\", \"steps\": {\"a\": 1}, \"x\": 2}\n```",
        );
        let want = json!({ "text": "Done {ok}.", "happened": "yes", "steps": { "a": 1 } });
        assert_eq!(good, Ok(want));
        assert!(read("{\"happened\": \"yes\"}")
            .unwrap_err()
            .contains("steps"));
        assert!(read("{\"happened\": \"yes\", \"steps\": null}").is_err());
        assert!(read("{\"happened\": 1, \"steps\": 2} and more").is_err());
        assert!(read("It happened: yes").is_err());
    }

    #[test]
    fn only_a_plain_yes_or_no_decides() {
        assert_eq!(read_yes_no(" Yes.\n"), Some("yes"));
        assert_eq!(read_yes_no("NO"), Some("no"));
        for unsure in ["", "yes and no", "Yes, because", "not sure", "nope", "true"] {
            assert_eq!(read_yes_no(unsure), None, "{unsure}");
        }
    }

    #[test]
    fn a_tool_nobody_vouches_for_is_not_a_read() {
        assert!(connectors::curated_read("github", "github_get_issue"));
        assert!(!connectors::curated_read("github", "issues.comment"));
        assert!(!connectors::curated_read("slack", "github_get_issue"));
        let listed = |annotations: Value, asks: bool| {
            json!({
                "name": "a__b",
                "annotations": annotations,
                "_meta": { (proxy::REQUIRES_CONFIRMATION_META_KEY): asks }
            })
        };
        let read = json!({ "readOnlyHint": true });
        assert!(proxy::runs_unattended(&listed(read.clone(), false)));
        assert!(!proxy::runs_unattended(&listed(read, true)));
        assert!(!proxy::runs_unattended(&listed(json!({}), false)));
        // Linkhut deletes through GET, which the service's guard alone would let pass.
        assert!(named_as_read("list_bookmarks") && named_as_read("gmail.list_messages"));
        assert!(!named_as_read("delete_bookmark") && !named_as_read("linkhut.delete_bookmark"));
        assert!(!named_as_read("getaway") && !named_as_read(""));
        let torn = json!({ "readOnlyHint": true, "destructiveHint": true });
        assert!(!proxy::runs_unattended(&listed(torn, false)));
    }

    #[test]
    fn checks_are_over_only_when_all_of_them_are() {
        let none = json!({ "total_count": 0, "state": "pending" });
        let run = |status: &str, end: Value| json!({ "status": status, "conclusion": end });
        let good = run("completed", json!("success"));
        let bad = run("completed", json!("failure"));
        let going = run("in_progress", Value::Null);
        assert_eq!(checks_passed(&[], &none), None);
        assert_eq!(checks_passed(&[good.clone(), going], &none), None);
        assert_eq!(checks_passed(&[good.clone()], &none), Some(true));
        assert_eq!(checks_passed(&[good.clone(), bad], &none), Some(false));
        let old = json!({ "total_count": 1, "state": "failure" });
        assert_eq!(checks_passed(&[good], &old), Some(false));
    }
}
