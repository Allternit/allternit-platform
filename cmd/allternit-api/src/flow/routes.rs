//! The HTTP side of automation tasks: contract section 10.1 under `/automation`, and the routes of
//! 10.2 that are "also local" under `/account-automations`.
//!
//! Everything is scoped to the signed-in owner, so someone else's id is `not_found`. Two checks
//! come before the work: [`Call::person`] for what only a person may do (it never settles for
//! "nobody proved otherwise", whatever mode the authority kernel is in), and [`Call::not_a_run`]
//! for what a running task may not do.

use super::effects::{self, Answer, Decision};
use super::engine::Engine;
use super::errors::FlowError;
use super::store::{self, NewRun, Result, RunState};
use super::types::{self, Definition, Kind, Problem};
use super::validate;
use super::{draft_words, driver, from_routine, items, replay};
use crate::agent_session_routes::session_parent;
use crate::auth::{AuthUser, INTERNAL_SERVICE_USER_ID};
use crate::authority::adapters::{gate, Gate};
use crate::db::DbHandle;
use crate::AppState;
use async_trait::async_trait;
use axum::body::Bytes;
use axum::extract::rejection::{BytesRejection, QueryRejection};
use axum::extract::{FromRequestParts, Path, Query};
use axum::http::request::Parts;
use axum::http::{HeaderMap, StatusCode};
use axum::routing::{get, post};
use axum::{Extension, Json, Router};
use rusqlite::{params, Connection, OptionalExtension, Row};
use serde::de::DeserializeOwned;
use serde::Deserialize;
use serde_json::{json, Map, Value};
use std::sync::Arc;

const RUN_HEADER: &str = "x-allternit-run-id";
const AGENT_HEADER: &str = "x-allternit-agent-id";
const SESSION_HEADER: &str = "x-allternit-session-id";
/// Helper sessions deeper than this are not looked at: such a caller is refused.
const MAX_PARENTS: usize = 8;
const MAX_KEY: usize = 128;
const MAX_TEXT: usize = 2000;
const MAX_NOTE: usize = 2000;
const MAX_WORDS: usize = 8000;
const LISTED: i64 = 200;

type Payload = std::result::Result<Bytes, BytesRejection>;
type Asked<T> = std::result::Result<Query<T>, QueryRejection>;

/// The engine rides along as an extension, so the one started at boot is the one routes use.
pub fn router(engine: Engine) -> Router<Arc<AppState>> {
    Router::new()
        .route("/automation/items", get(list_items))
        .route("/automation/flows", get(list).post(create))
        .route("/automation/flows/validate", post(check))
        .route("/automation/flows/draft", post(draft))
        .route("/automation/flows/from-routine/:id", post(move_routine))
        .route(
            "/automation/flows/:id",
            get(read).put(update).delete(remove),
        )
        .route("/automation/flows/:id/run", post(run))
        .route("/automation/flows/:id/runs", get(flow_runs))
        .route("/automation/runs", get(all_runs))
        .route("/automation/runs/:run_id", get(one_run))
        .route("/automation/runs/:run_id/stop", post(stop))
        .route("/automation/runs/:run_id/steps/:step_id/retry", post(retry))
        .route(
            "/automation/runs/:run_id/steps/:step_id/resolve-unknown",
            post(resolve_unknown),
        )
        .route(
            "/automation/runs/:run_id/steps/:step_id/answer",
            post(answer),
        )
        .route("/automation/approvals", get(approvals))
        .route("/automation/approvals/:id", get(approval))
        .route("/automation/approvals/:id/prepare", post(prepare))
        .route("/automation/approvals/:id/decision", post(decide))
        .route("/automation/replay-jobs", get(replay_jobs))
        .route("/automation/replay-jobs/:id/claim", post(claim))
        .route("/automation/replay-jobs/:id/steps", post(replay_step))
        .route("/automation/replay-jobs/:id/result", post(replay_result))
        // The local copy, under the account's paths (10.2 "also local").
        .route("/account-automations", get(list).post(create))
        .route(
            "/account-automations/:id",
            get(read).put(update).delete(remove),
        )
        .layer(Extension(engine))
}

// ─── Who is calling ────────────────────────────────────────────────────────

struct Call {
    state: Arc<AppState>,
    engine: Engine,
    user: AuthUser,
    headers: HeaderMap,
    api_key: bool,
    /// An outside client (an MCP connector) with an OAuth token: a real sign-in, but not a person
    /// looking at our screen.
    outside_client: bool,
}

#[async_trait]
impl FromRequestParts<Arc<AppState>> for Call {
    type Rejection = FlowError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &Arc<AppState>,
    ) -> std::result::Result<Self, FlowError> {
        let found = &parts.extensions;
        // A worker's token gets this far without an account: it owns nothing here.
        let user = found
            .get::<AuthUser>()
            .ok_or_else(|| FlowError::new("forbidden_caller"))?;
        let engine = found
            .get::<Engine>()
            .ok_or_else(|| FlowError::new("internal"))?;
        Ok(Self {
            state: state.clone(),
            engine: engine.clone(),
            user: user.clone(),
            headers: parts.headers.clone(),
            api_key: found
                .get::<crate::enterprise_auth::CredentialContext>()
                .is_some(),
            outside_client: found.get::<crate::auth::OAuthAccessToken>().is_some(),
        })
    }
}

impl Call {
    fn owner(&self) -> &str {
        &self.user.user_id
    }

    fn db(&self) -> &DbHandle {
        &self.state.db
    }

    /// A person's own session, proven. `Unproven` is a no here in every kernel mode.
    async fn person(&self) -> Result<()> {
        if !self.outside_client {
            let gate = gate(&self.state, &self.headers, &self.user, self.api_key).await;
            if gate == Gate::Person {
                return Ok(());
            }
        }
        Err(FlowError::new("forbidden_caller"))
    }

    /// Making, changing, stopping and retrying: no run, and no API key (contract 10.2: a key starts
    /// tasks and reads runs, nothing else).
    async fn may_change(&self) -> Result<()> {
        if self.api_key {
            return Err(FlowError::new("forbidden_caller"));
        }
        self.not_a_run().await
    }

    /// A run can't make, change or start tasks. The caller's session is looked up among the turns
    /// of routines and of steps, and so are the sessions that started it as a helper.
    async fn not_a_run(&self) -> Result<()> {
        // Outside clients go through the scoped, approval-gated `/mcp/*` servers. A task here can
        // run commands on this computer.
        if self.outside_client {
            return Err(FlowError::new("forbidden_caller"));
        }
        let refused = || Err(FlowError::new("not_from_a_run"));
        // The internal service acts for no owner of its own, so it has no tasks to change.
        if self.headers.contains_key(RUN_HEADER) || self.owner() == INTERNAL_SERVICE_USER_ID {
            return refused();
        }
        let named = match self.headers.get(SESSION_HEADER).map(|v| v.to_str()) {
            Some(Ok(named)) => named.trim(),
            Some(Err(_)) => return refused(),
            None => "",
        };
        if named.is_empty() {
            // A bot that doesn't say which session it speaks from may be a step of a run.
            return if self.headers.contains_key(AGENT_HEADER) {
                refused()
            } else {
                Ok(())
            };
        }
        let mut session = named.to_string();
        for _ in 0..MAX_PARENTS {
            if works_for_a_run(self.db(), &session)? {
                return refused();
            }
            match session_parent(&session).await {
                Ok(Some(parent)) => session = parent,
                Ok(None) => return Ok(()),
                Err(error) => {
                    tracing::warn!(%error, "could not tell whether a caller is an automation run");
                    return Err(FlowError::new("internal"));
                }
            }
        }
        refused()
    }
}

fn works_for_a_run(db: &DbHandle, session_id: &str) -> Result<bool> {
    if crate::routine_local_scheduler::session_running_automation(session_id) {
        return Ok(true);
    }
    Ok(db.connect()?.query_row(
        "SELECT EXISTS (SELECT 1 FROM flow_steps WHERE session_id = ?1)",
        [session_id],
        |r| r.get(0),
    )?)
}

// ─── What was sent ─────────────────────────────────────────────────────────

fn wrong(field: &str, why: &str) -> FlowError {
    FlowError::new("usage").details(json!({ "problems": [{ "field": field, "message": why }] }))
}

/// A JSON object with no fields we don't know. No body at all reads as `{}`.
fn body<T: DeserializeOwned>(sent: Payload) -> Result<T> {
    let sent = sent.map_err(|_| wrong("body", "This request is too big to read."))?;
    let bytes: &[u8] = if sent.is_empty() { b"{}" } else { &sent };
    serde_json::from_slice(bytes).map_err(|e| wrong("body", &e.to_string()))
}

fn query<T>(sent: Asked<T>) -> Result<T> {
    match sent {
        Ok(Query(asked)) => Ok(asked),
        Err(e) => Err(wrong("query", &e.body_text())),
    }
}

fn at_most(field: &str, text: Option<&str>, max: usize) -> Result<()> {
    if text.is_some_and(|t| t.chars().count() > max) {
        return Err(wrong(field, &format!("At most {max} characters.")));
    }
    Ok(())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Nothing {}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DefinitionBody {
    definition: Map<String, Value>,
}

// ─── Saving ────────────────────────────────────────────────────────────────

/// This computer's id in the account: what `runsOn` holds and the relay looks up. None until the
/// computer is paired.
pub(super) fn this_computer() -> Option<String> {
    crate::relay_auth::process_secret().runtime_id()
}

fn missing(fields: &Map<String, Value>, key: &str) -> bool {
    fields.get(key).map_or(true, Value::is_null)
}

/// Fill in what the server decides, so a definition that was never saved can be checked too.
fn complete(mut fields: Map<String, Value>) -> Value {
    if missing(&fields, "id") {
        fields.insert("id".into(), json!("atm_new"));
    }
    if missing(&fields, "version") {
        fields.insert("version".into(), json!(1));
    }
    // Every task needs a computer to run on, and this is one.
    if missing(&fields, "runsOn") {
        fields.insert("runsOn".into(), json!(this_computer()));
    }
    Value::Object(fields)
}

/// What the validator can't see from the definition alone: whose bots these are, and which brains
/// may work with nobody there.
fn owned_parts(db: &DbHandle, conn: &Connection, owner: &str, def: &Definition) -> Vec<Problem> {
    let mut found = Vec::new();
    let mut brains = vec![(None, def.brain.as_deref())];
    for step in &def.steps {
        let id = Some(step.id.as_str());
        let bot = match &step.kind {
            Kind::Bot(s) | Kind::Code(s) => Some(("botId", s.bot_id.as_str())),
            Kind::Text(s) => s.bot_id.as_deref().map(|bot| ("botId", bot)),
            Kind::Call(s) => Some(("fromBot", s.from_bot.as_str())),
            Kind::Plan(s) => s.bot_id.as_deref().map(|bot| ("botId", bot)),
            _ => None,
        };
        if let Some((field, bot)) = bot {
            if driver::bot_name(conn, owner, bot).is_none() {
                found.push(Problem::new(id, field, "Pick one of your own bots."));
            }
        }
        brains.push((
            id,
            match &step.kind {
                Kind::Bot(s) | Kind::Code(s) => s.brain.as_deref(),
                Kind::If(s) => s.brain.as_deref(),
                Kind::Plan(s) => s.brain.as_deref(),
                _ => None,
            },
        ));
    }
    for (id, brain) in brains {
        let Some(brain) = brain else { continue };
        let problem = Problem::new(id, "brain", driver::OWN_PROGRAM);
        match driver::brain_rule(db, owner, brain) {
            driver::BrainRule::Fine => {}
            driver::BrainRule::OwnProgram => found.push(problem),
            driver::BrainRule::ChatOnly => found.push(problem.code("brain_chat_only")),
            driver::BrainRule::NeedsConsent => found.push(problem.code("plan_consent_required")),
        }
    }
    found
}

/// Everything a save checks, before the store writes it.
pub(super) fn ready(
    db: &DbHandle,
    conn: &Connection,
    owner: &str,
    fields: Map<String, Value>,
) -> Result<Value> {
    let value = complete(fields);
    let def = validate::check(&value)?;
    let found = owned_parts(db, conn, owner, &def);
    if found.is_empty() {
        Ok(value)
    } else {
        Err(validate::refuse(&found))
    }
}

async fn list(call: Call) -> Result<Json<Value>> {
    let all: Vec<Value> = store::list(call.db(), call.owner())?
        .into_iter()
        .map(|s| json!({ "definition": s.definition, "updatedAt": s.updated_at }))
        .collect();
    Ok(Json(json!({ "automations": all })))
}

async fn create(call: Call, sent: Payload) -> Result<(StatusCode, Json<Value>)> {
    call.may_change().await?;
    let fields = body::<DefinitionBody>(sent)?.definition;
    if !missing(&fields, "id") || !missing(&fields, "version") {
        return Err(wrong(
            "definition",
            "A new task gets its id and version here.",
        ));
    }
    let definition = ready(call.db(), &call.db().connect()?, call.owner(), fields)?;
    let saved = store::create(call.db(), call.owner(), &definition)?;
    Ok((StatusCode::CREATED, Json(json!({ "definition": saved }))))
}

/// `{id, state, at}` of the newest run, as in the items list.
pub(super) fn last_run(db: &DbHandle, owner: &str, id: &str) -> Result<Option<Value>> {
    let newest = store::runs(db, owner, Some(id), None, 1)?
        .into_iter()
        .next();
    Ok(newest.map(|r| json!({ "id": r["id"], "state": r["state"], "at": r["createdAt"] })))
}

async fn read(call: Call, Path(id): Path<String>) -> Result<Json<Value>> {
    let found = store::get(call.db(), call.owner(), &id)?;
    Ok(Json(json!({
        "definition": found.definition,
        "updatedAt": found.updated_at,
        "lastRun": last_run(call.db(), call.owner(), &id)?,
        "pausedReason": found.paused_reason,
    })))
}

async fn update(call: Call, Path(id): Path<String>, sent: Payload) -> Result<Json<Value>> {
    call.may_change().await?;
    let mut fields = body::<DefinitionBody>(sent)?.definition;
    let current = store::get(call.db(), call.owner(), &id)?;
    if !missing(&fields, "id") && fields["id"] != id.as_str() {
        return Err(wrong("definition.id", "This is another task's id."));
    }
    fields.insert("id".into(), json!(id));
    let Some(version) = fields.get("version").and_then(Value::as_i64) else {
        return Err(wrong("definition.version", "Send the version you read."));
    };
    if version != current.version {
        return Err(store::stale(&current));
    }
    let definition = ready(call.db(), &call.db().connect()?, call.owner(), fields)?;
    let saved = store::update(call.db(), call.owner(), &id, &definition)?;
    Ok(Json(json!({ "definition": saved })))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct VersionQuery {
    version: i64,
}

async fn remove(
    call: Call,
    Path(id): Path<String>,
    asked: Asked<VersionQuery>,
) -> Result<StatusCode> {
    call.may_change().await?;
    let version = query(asked)?.version;
    call.engine.delete(call.owner(), &id, version)?;
    Ok(StatusCode::NO_CONTENT)
}

/// `201` for a new task; `200` when this routine had already become one.
async fn move_routine(
    call: Call,
    Path(id): Path<String>,
    sent: Payload,
) -> Result<(StatusCode, Json<Value>)> {
    call.may_change().await?;
    let Nothing {} = body(sent)?;
    let (definition, new) = from_routine::convert(call.db(), call.owner(), &id)?;
    let status = if new {
        StatusCode::CREATED
    } else {
        StatusCode::OK
    };
    Ok((status, Json(json!({ "definition": definition }))))
}

async fn check(call: Call, sent: Payload) -> Result<Json<Value>> {
    let value = complete(body::<DefinitionBody>(sent)?.definition);
    if value.to_string().len() > validate::MAX_BYTES {
        // `check` says it with the right problem, before anything is parsed.
        validate::check(&value)?;
    }
    let problems = match types::parse(&value) {
        Err(problems) => problems,
        Ok(def) => {
            let mut found = validate::problems(&def);
            let conn = call.db().connect()?;
            for problem in owned_parts(call.db(), &conn, call.owner(), &def) {
                // The validator already names a chat-only default brain.
                if !found
                    .iter()
                    .any(|p| p.step_id == problem.step_id && p.field == problem.field)
                {
                    found.push(problem);
                }
            }
            found
        }
    };
    Ok(Json(
        json!({ "ok": problems.is_empty(), "problems": problems }),
    ))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DraftBody {
    words: String,
    current: Option<Value>,
    brain: Option<String>,
}

async fn draft(call: Call, sent: Payload) -> Result<Json<Value>> {
    call.person().await?;
    let DraftBody {
        words,
        current,
        brain,
    } = body(sent)?;
    if words.trim().is_empty() {
        return Err(wrong("words", "Say what the task should do."));
    }
    at_most("words", Some(&words), MAX_WORDS)?;
    let words = draft_words::Words {
        words,
        current,
        brain,
    };
    Ok(Json(
        draft_words::draft(&call.state, call.owner(), &words).await?,
    ))
}

// ─── The items list ────────────────────────────────────────────────────────

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ItemsQuery {
    cursor: Option<String>,
    limit: Option<i64>,
}

async fn list_items(call: Call, asked: Asked<ItemsQuery>) -> Result<Json<Value>> {
    let ItemsQuery { cursor, limit } = query(asked)?;
    let limit = limit.unwrap_or(items::DEFAULT_LIMIT);
    if !(1..=items::MAX_LIMIT).contains(&limit) {
        return Err(wrong("limit", "Ask for 1 to 500 items."));
    }
    let cursor = match cursor.as_deref() {
        Some(cursor) => Some(
            items::Cursor::read(cursor)
                .ok_or_else(|| wrong("cursor", "Use the nextCursor of the page before."))?,
        ),
        None => None,
    };
    Ok(Json(items::page(call.db(), call.owner(), cursor, limit)?))
}

// ─── Runs ──────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Source {
    Hand,
    Shortcuts,
    Api,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RunBody {
    #[serde(default)]
    inputs: Option<Map<String, Value>>,
    text: Option<String>,
    source: Source,
    #[serde(default)]
    test: bool,
}

/// Contract 2.2: the iPhone's own automation starts a task through the Shortcuts app.
fn run_start(definition: Option<&Definition>, source: Source) -> Value {
    if source == Source::Shortcuts && definition.is_some_and(|d| d.start.is_iphone()) {
        return json!({ "kind": "event", "source": "iphone" });
    }
    let source = match source {
        Source::Hand => "hand",
        Source::Shortcuts => "shortcuts",
        Source::Api => "api",
    };
    json!({ "kind": "ask", "source": source })
}

async fn run(
    call: Call,
    Path(id): Path<String>,
    sent: Payload,
) -> Result<(StatusCode, Json<Value>)> {
    call.not_a_run().await?;
    let key = call
        .headers
        .get("idempotency-key")
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|k| !k.is_empty() && k.len() <= MAX_KEY)
        .ok_or_else(|| {
            wrong(
                "Idempotency-Key",
                "Send this header with 1 to 128 characters.",
            )
        })?;
    let RunBody {
        inputs,
        text,
        source,
        test,
    } = body(sent)?;
    at_most("text", text.as_deref(), MAX_TEXT)?;
    let mut inputs = inputs.unwrap_or_default();
    if let Some(text) = text {
        if inputs.insert("text".into(), json!(text)).is_some() {
            return Err(wrong("text", "Send the text once."));
        }
    }
    if Value::Object(inputs.clone()).to_string().len() > validate::MAX_BYTES {
        return Err(wrong("inputs", "These inputs are over 256 KB."));
    }
    // A deleted task still answers a key it has seen, so a missing one is left to the engine.
    let definition = store::get(call.db(), call.owner(), &id)
        .ok()
        .and_then(|s| types::parse(&s.definition).ok());
    let other = match (&definition, this_computer()) {
        (Some(d), Some(here)) => d.runs_on.clone().filter(|on| *on != here),
        _ => None,
    };
    if let Some(on) = other {
        // Only the task's own computer runs it.
        return Err(FlowError::new("computer_offline").details(json!({ "runsOn": on })));
    }
    let new = NewRun {
        owner: call.owner().to_string(),
        automation_id: id,
        start: run_start(definition.as_ref(), source),
        inputs,
        idempotency_key: key.to_string(),
        test,
    };
    let (run, created) = call.engine.start_run(&new)?;
    let status = if created {
        StatusCode::CREATED
    } else {
        StatusCode::OK
    };
    Ok((status, Json(json!({ "run": run }))))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LimitQuery {
    limit: Option<i64>,
}

async fn flow_runs(
    call: Call,
    Path(id): Path<String>,
    asked: Asked<LimitQuery>,
) -> Result<Json<Value>> {
    let limit = query(asked)?.limit.unwrap_or(50);
    store::get(call.db(), call.owner(), &id)?;
    let runs = store::runs(call.db(), call.owner(), Some(&id), None, limit)?;
    Ok(Json(json!({ "runs": runs })))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StateQuery {
    state: Option<String>,
}

async fn all_runs(call: Call, asked: Asked<StateQuery>) -> Result<Json<Value>> {
    let state = match query(asked)?.state.as_deref() {
        Some(state) => {
            Some(RunState::read(state).ok_or_else(|| wrong("state", "That state isn't known."))?)
        }
        None => None,
    };
    let runs = store::runs(call.db(), call.owner(), None, state, LISTED)?;
    Ok(Json(json!({ "runs": runs })))
}

fn run_answer(run: Value) -> Json<Value> {
    Json(json!({ "run": run }))
}

async fn one_run(call: Call, Path(id): Path<String>) -> Result<Json<Value>> {
    Ok(run_answer(store::run_json(call.db(), call.owner(), &id)?))
}

async fn stop(call: Call, Path(id): Path<String>) -> Result<Json<Value>> {
    if call.api_key {
        return Err(FlowError::new("forbidden_caller"));
    }
    Ok(run_answer(call.engine.stop(call.owner(), &id)?))
}

async fn retry(call: Call, Path((run_id, step_id)): Path<(String, String)>) -> Result<Json<Value>> {
    call.may_change().await?;
    Ok(run_answer(call.engine.retry(
        call.owner(),
        &run_id,
        &step_id,
    )?))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct WentOutBody {
    went_out: bool,
}

async fn resolve_unknown(
    call: Call,
    Path((run_id, step_id)): Path<(String, String)>,
    sent: Payload,
) -> Result<Json<Value>> {
    call.person().await?;
    let went_out = body::<WentOutBody>(sent)?.went_out;
    Ok(run_answer(call.engine.resolve_unknown(
        call.owner(),
        &run_id,
        &step_id,
        went_out,
    )?))
}

#[derive(Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
enum YesNo {
    Yes,
    No,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AnswerBody {
    answer: YesNo,
    note: Option<String>,
}

async fn answer(
    call: Call,
    Path((run_id, step_id)): Path<(String, String)>,
    sent: Payload,
) -> Result<Json<Value>> {
    call.person().await?;
    let AnswerBody { answer, note } = body(sent)?;
    at_most("note", note.as_deref(), MAX_NOTE)?;
    Ok(run_answer(call.engine.answer(
        call.owner(),
        &run_id,
        &step_id,
        answer == YesNo::Yes,
        note.as_deref(),
    )?))
}

// ─── Approvals ─────────────────────────────────────────────────────────────

const APPROVAL_STATES: &[&str] = &[
    "pending",
    "approved",
    "rejected",
    "sent_back",
    "expired",
    "cancelled",
];

const APPROVAL: &str = "a.id, a.run_id, a.step_id, a.state, a.hash, a.detail, a.created_at,
    a.expires_at, a.decided_at, a.valid_until, a.note, r.automation_id, r.definition_version,
    r.test, json_extract(r.definition, '$.name')
    FROM flow_approvals a JOIN flow_runs r ON r.id = a.run_id AND r.owner = a.owner";

/// The stored detail with what the row itself knows laid over it.
fn approval_row(row: &Row<'_>) -> rusqlite::Result<Value> {
    let detail: String = row.get(5)?;
    let mut out = match serde_json::from_str(&detail) {
        Ok(Value::Object(fields)) => fields,
        _ => Map::new(),
    };
    for (i, key) in [
        (0, "id"),
        (1, "runId"),
        (2, "stepId"),
        (3, "state"),
        (4, "hash"),
        (6, "createdAt"),
        (7, "expiresAt"),
        (8, "decidedAt"),
        (9, "validUntil"),
        (10, "note"),
        (11, "automationId"),
        (14, "automationName"),
    ] {
        out.insert(key.into(), json!(row.get::<_, Option<String>>(i)?));
    }
    out.insert("definitionVersion".into(), json!(row.get::<_, i64>(12)?));
    out.insert("test".into(), json!(row.get::<_, bool>(13)?));
    Ok(Value::Object(out))
}

/// `ApprovalSummary`: no items and no hash, so a list row can't approve.
fn approval_summary(full: &Value) -> Value {
    let mut counts = Map::new();
    for item in full["items"].as_array().into_iter().flatten() {
        if let Some(kind) = item["kind"].as_str() {
            let seen = counts.get(kind).and_then(Value::as_i64).unwrap_or(0);
            counts.insert(kind.to_string(), json!(seen + 1));
        }
    }
    let mut out = json!({ "counts": counts });
    for key in [
        "id",
        "runId",
        "automationId",
        "automationName",
        "title",
        "createdAt",
        "expiresAt",
        "state",
    ] {
        out[key] = full[key].clone();
    }
    out
}

async fn approvals(call: Call, asked: Asked<StateQuery>) -> Result<Json<Value>> {
    let state = query(asked)?.state;
    if state
        .as_deref()
        .is_some_and(|s| !APPROVAL_STATES.contains(&s))
    {
        return Err(wrong("state", "That state isn't known."));
    }
    let conn = call.db().connect()?;
    let mut found = conn.prepare(&format!(
        "SELECT {APPROVAL} WHERE a.owner = ?1 AND (?2 IS NULL OR a.state = ?2)
         ORDER BY a.created_at DESC, a.rowid DESC LIMIT ?3"
    ))?;
    let all = found
        .query_map(params![call.owner(), state, LISTED], approval_row)?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let all: Vec<Value> = all.iter().map(approval_summary).collect();
    Ok(Json(json!({ "approvals": all })))
}

async fn approval(call: Call, Path(id): Path<String>) -> Result<Json<Value>> {
    call.person().await?;
    let found = call
        .db()
        .connect()?
        .query_row(
            &format!("SELECT {APPROVAL} WHERE a.id = ?1 AND a.owner = ?2"),
            params![id, call.owner()],
            approval_row,
        )
        .optional()?
        .ok_or_else(|| FlowError::new("not_found"))?;
    Ok(Json(json!({ "approval": found })))
}

async fn prepare(call: Call, Path(id): Path<String>) -> Result<Json<Value>> {
    call.person().await?;
    let approval = effects::prepare(&call.state, call.owner(), &id).await?;
    Ok(Json(json!({ "approval": approval })))
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Decided {
    Approve,
    Reject,
    SendBack,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DecisionBody {
    decision: Decided,
    hash: String,
    note: Option<String>,
}

async fn decide(call: Call, Path(id): Path<String>, sent: Payload) -> Result<Json<Value>> {
    call.person().await?;
    let DecisionBody {
        decision,
        hash,
        note,
    } = body(sent)?;
    at_most("note", note.as_deref(), MAX_NOTE)?;
    let decision = match decision {
        Decided::Approve => Decision::Approve,
        Decided::Reject => Decision::Reject,
        Decided::SendBack => Decision::SendBack,
    };
    let said = note.as_deref().is_some_and(|n| !n.trim().is_empty());
    if decision == Decision::SendBack && !said {
        return Err(wrong("note", "Say what should change."));
    }
    let answer = Answer {
        decision,
        hash,
        note,
    };
    let approval = effects::decide(&call.state, &call.engine, call.owner(), &id, &answer).await?;
    Ok(Json(json!({ "approval": approval })))
}

// ─── Replays: the Desktop window's side ────────────────────────────────────

async fn replay_jobs(call: Call, asked: Asked<StateQuery>) -> Result<Json<Value>> {
    let state = query(asked)?.state.unwrap_or_else(|| "pending".into());
    let conn = call.db().connect()?;
    let mut found = conn.prepare(
        "SELECT id, run_id, step_id, skill_id, inputs, state FROM flow_replay_jobs
         WHERE owner = ?1 AND state = ?2 ORDER BY created_at, rowid LIMIT ?3",
    )?;
    let jobs = found
        .query_map(params![call.owner(), state, LISTED], |r| {
            let inputs: String = r.get(4)?;
            Ok(json!({
                "id": r.get::<_, String>(0)?,
                "runId": r.get::<_, String>(1)?,
                "stepId": r.get::<_, String>(2)?,
                "skillId": r.get::<_, String>(3)?,
                "inputs": serde_json::from_str::<Value>(&inputs).unwrap_or_else(|_| json!({})),
                "state": r.get::<_, String>(5)?,
            }))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(Json(json!({ "jobs": jobs })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ClaimBody {
    device_id: String,
}

async fn claim(call: Call, Path(id): Path<String>, sent: Payload) -> Result<Json<Value>> {
    call.may_change().await?;
    let device = body::<ClaimBody>(sent)?.device_id;
    if device.trim().is_empty() || device.len() > 128 {
        return Err(wrong("deviceId", "Send this computer's id."));
    }
    Ok(Json(
        replay::claim(&call.state, call.owner(), &id, &device).await?,
    ))
}

#[allow(dead_code)] // Read for its shape; B6 gets the JSON as it was sent.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ReplayStepBody {
    index: i64,
    action: String,
    ok: bool,
    detail: Option<Value>,
    #[serde(rename = "unsafe")]
    is_unsafe: bool,
}

async fn replay_step(call: Call, Path(id): Path<String>, sent: Payload) -> Result<StatusCode> {
    call.may_change().await?;
    let entry: Value = body(sent)?;
    shaped::<ReplayStepBody>(&entry)?;
    replay::log(&call.state, call.owner(), &id, &entry).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[allow(dead_code)] // Read for its shape; B6 gets the JSON as it was sent.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ReplayResultBody {
    ok: bool,
    vars: Option<Map<String, Value>>,
    receipt_hash: String,
    error: Option<Value>,
}

async fn replay_result(call: Call, Path(id): Path<String>, sent: Payload) -> Result<Json<Value>> {
    call.may_change().await?;
    let result: Value = body(sent)?;
    shaped::<ReplayResultBody>(&result)?;
    Ok(Json(
        replay::report(&call.state, call.owner(), &id, &result).await?,
    ))
}

fn shaped<T: DeserializeOwned>(value: &Value) -> Result<()> {
    T::deserialize(value)
        .map(|_| ())
        .map_err(|e| wrong("body", &e.to_string()))
}
