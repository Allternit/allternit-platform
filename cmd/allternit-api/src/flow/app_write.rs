//! One app action a person approved: an email, a post, any tool that changes something
//! (contract sections 4.3 and 5).
//!
//! `effects.rs` is the only caller of [`run`] and has claimed the effect. The approval is the yes,
//! so nothing here asks again, in this or any other inbox. The team map and the person's own
//! blocks can still refuse. What an app says decides how it ended:
//! - it was never reached: `NotStarted`, and the same yes may be used again;
//! - it said no: `Failed`;
//! - no answer, or one that doesn't tell (a timeout, a 5xx): `Unknown`, never tried again.
//!
//! A reply and a stored draft only point at what goes out. [`freeze`] looks it up and puts it into
//! the action before anybody is asked, so the person sees it and their yes covers it. [`recheck`]
//! looks again right before the send, and nothing goes out when it is no longer the same.

use super::canon;
use super::driver::{curated_call, find_app, take, tool_output, App};
use super::engine::Job;
use super::errors::FlowError;
use super::phone::Sent;
use super::store::{self, Result};
use crate::connector_routes as connectors;
use crate::db::DbHandle;
use crate::mail_connector_bridge as mail;
use crate::mcp_apps::{allow_private_hosts, Connector};
use crate::mcp_user_proxy as proxy;
use crate::open_connector_proxy as sidecar;
use crate::team_store::AppKind;
use crate::tool_policy_routes::{load_user_tool_policies, normalize_tool_id, ToolPolicyValue};
use crate::AppState;
use chrono::Utc;
use regex::Regex;
use rusqlite::{params, OptionalExtension};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::sync::{Arc, LazyLock};

const SIGN_IN: &str = "sign_in";
const UNREACHED: &str = "unreached";
const MESSAGE_MAX: usize = 500;
/// What the connector service says when it has no account to call the app with.
const ACCOUNT_GONE: [&str; 3] = [
    "connection_not_found",
    "oauth_token_expired",
    "oauth_refresh_unavailable",
];

fn failed(message: impl Into<String>) -> Sent {
    let message: String = message.into();
    Sent::Failed {
        code: "step_failed",
        message: message.chars().take(MESSAGE_MAX).collect(),
    }
}

fn sent(output: Value) -> Sent {
    Sent::Sent {
        external_ref: None,
        result: json!({ "output": output }),
    }
}

fn changed(message: &str) -> Sent {
    Sent::Failed {
        code: "approval_changed",
        message: message.into(),
    }
}

fn not_started(reason: &'static str) -> Sent {
    Sent::NotStarted { reason }
}

/// The app as the screen names it, "Gmail (mia@example.com)", and the account it works for. The
/// account is part of what is approved: another default after the yes must not send as someone else.
pub fn sender(db: &DbHandle, owner: &str, id: &str) -> Result<(String, Option<Value>)> {
    let conn = db.connect()?;
    let own_server: Option<String> = conn
        .query_row(
            "SELECT name FROM mcp_connectors WHERE id = ?1 AND user_id = ?2",
            params![id, owner],
            |r| r.get(0),
        )
        .optional()?;
    let name = own_server
        .or_else(|| connectors::connector_name(id))
        .unwrap_or_else(|| id.to_string());
    let accounts = connectors::load_accounts(&conn, id, owner)?;
    let Ok(Some(account)) = connectors::pick_account(&accounts, None, None) else {
        return Ok((name, None));
    };
    let label = if account.account.is_empty() {
        name
    } else {
        format!("{name} ({})", account.display())
    };
    Ok((
        label,
        Some(json!({ "id": account.id, "name": account.account })),
    ))
}

/// Why this person's rules don't let the action happen at all. Reads only: unlike the gate of a
/// chat turn it opens no ask for anybody.
fn blocked(
    db: &DbHandle,
    owner: &str,
    ids: &[&str],
    tool: &str,
    args: &Value,
) -> Result<Option<&'static str>> {
    let conn = db.connect()?;
    let policies = load_user_tool_policies(&conn, owner)?;
    for id in ids {
        for kind in ["connectors", "mcps"] {
            let app = format!("{kind}:{id}");
            let tool = normalize_tool_id(&app, tool);
            if policies.iter().any(|p| {
                p.policy == ToolPolicyValue::Block && p.owner_id == app && p.tool_id == tool
            }) {
                return Ok(Some("You blocked this app action, so nothing was done."));
            }
        }
        // An app step acts as the person, not as a bot. A rule that names the person as the
        // approver is met by the approval itself.
        let rules = crate::team_rules::preview_call(
            &conn,
            owner,
            None,
            AppKind::Connector,
            id,
            tool,
            false,
            args,
        )?;
        if rules.denied.is_some() || rules.matches.iter().any(|(_, who)| who != owner) {
            return Ok(Some(
                "Your team's rules need someone else's OK for this, so a task can't do it. \
                 Nothing was done.",
            ));
        }
    }
    Ok(None)
}

/// Before the person is asked.
pub async fn allowed(state: &Arc<AppState>, owner: &str, action: &Value) -> Result<()> {
    let (id, tool) = names(action);
    let app = find_app(state, owner, id).await;
    let mut why =
        blocked(&state.db, owner, &ids(id, &app), tool, &action["args"])?.map(String::from);
    let gated = mail::service(id).filter(|_| why.is_none() && matches!(app, App::Service));
    if let Some(service) = gated {
        let bare = tool.rsplit('.').next().unwrap_or_default();
        let account = action["account"]["id"].as_str();
        let access = mail::task_access(
            &state.db,
            owner,
            service,
            bare,
            &action["args"],
            account,
            false,
        );
        why = access.await.err().map(|e| e.message);
    }
    why.map_or(Ok(()), |message| Err(refused(message)))
}

fn refused(message: String) -> FlowError {
    FlowError {
        message,
        ..FlowError::new("step_failed")
    }
}

fn names(action: &Value) -> (&str, &str) {
    let name = |key: &str| action[key].as_str().unwrap_or_default();
    (name("connectorId"), name("tool"))
}

/// Rules may name the app or the server behind it.
fn ids<'a>(id: &'a str, app: &'a App) -> Vec<&'a str> {
    match app {
        App::Mcp(server) if server.id != id => vec![id, server.id.as_str()],
        _ => vec![id],
    }
}

/// Do exactly `action` (`{type: "app", connectorId, tool, args, account?}`), once.
pub async fn run(state: &Arc<AppState>, owner: &str, action: &Value) -> Sent {
    let (id, tool) = names(action);
    let args = action["args"].clone();
    let app = find_app(state, owner, id).await;
    match blocked(&state.db, owner, &ids(id, &app), tool, &args) {
        Ok(None) => {}
        Ok(Some(why)) => return failed(why),
        Err(_) => return not_started(UNREACHED),
    }
    match sender(&state.db, owner, id) {
        Ok((_, now)) if now.as_ref() == action.get("account") => {}
        Ok(_) => {
            return changed(
                "This app now uses another account than the one you said yes to. Nothing was sent.",
            )
        }
        Err(_) => return not_started(UNREACHED),
    }
    let account = action["account"]["id"].as_str();
    match app {
        App::Mcp(server) => by_server(state, owner, &server, tool, args).await,
        App::Curated => {
            let body = json!({ "tool": tool, "input": args, "connection_id": account });
            match curated_call(state, owner, id, body).await {
                Ok((_, answer)) => curated_ended(answer),
                Err(e) => failed(e),
            }
        }
        App::Service => by_service(state, owner, id, account, tool, args).await,
    }
}

async fn by_server(
    state: &Arc<AppState>,
    owner: &str,
    server: &Connector,
    tool: &str,
    args: Value,
) -> Sent {
    let (answer, handed_over) =
        proxy::call_approved(state, owner, server, tool, args, allow_private_hosts()).await;
    match answer {
        Ok(result) => match tool_output(result) {
            Ok(output) => sent(output),
            Err((_, message)) => failed(format!("The app said no: {message}")),
        },
        Err(e) if !handed_over => match e.code {
            "connector_unauthorized" => not_started(SIGN_IN),
            "connector_timeout"
            | "connector_unreachable"
            | "connector_unavailable"
            | "connector_http_error" => not_started(UNREACHED),
            _ => failed(e.message),
        },
        // An error in the protocol's own form is the server's answer to this very call.
        Err(e) if e.code == "connector_error" => failed(e.message),
        Err(e) if e.code == "connector_unauthorized" => failed(RECONNECT),
        Err(_) => Sent::Unknown,
    }
}

const RECONNECT: &str = "The app refused the sign-in. Connect it again, then try again.";

/// How a request through one of our own connections ended (`connector_routes::execute_connector`).
fn curated_ended(mut answer: Value) -> Sent {
    let words = |v: &Value| v["message"].as_str().unwrap_or_default().to_string();
    match answer["error"].as_str() {
        None => {}
        // The provider was asked. Only a connection that was never made is certain.
        Some("provider_request_failed") if answer["not_sent"] == json!(true) => {
            return not_started(UNREACHED)
        }
        Some("provider_request_failed") => return Sent::Unknown,
        Some("execute_needs_tool_or_path" | "managed_use_mcp") => return failed(words(&answer)),
        // Everything else is about the account, from before the request was made.
        Some(_) => return not_started(SIGN_IN),
    }
    match answer["provider_status"].as_u64() {
        Some(200..=299) => sent(take(&mut answer, "result")),
        Some(401) => failed(RECONNECT),
        Some(status @ 400..=499) if status != 408 => failed(format!(
            "The app said no ({status}): {}",
            words(&answer["result"])
        )),
        _ => Sent::Unknown,
    }
}

async fn by_service(
    state: &Arc<AppState>,
    owner: &str,
    id: &str,
    account: Option<&str>,
    tool: &str,
    mut args: Value,
) -> Sent {
    let provider = match sidecar::get_provider(id).await {
        Ok(provider) => provider,
        Err(e) if e.status == 404 => return failed("This app isn't available any more."),
        Err(_) => return not_started(UNREACHED),
    };
    let Ok(name) = connectors::resolve_action_id(id, &sidecar::sidecar_id(id), tool, &provider)
    else {
        return failed(format!("There is no {tool} in this app."));
    };
    let answer = if let Some(service) = mail::service(id) {
        let bare = name.rsplit('.').next().unwrap_or_default();
        let access = mail::task_access(&state.db, owner, service, bare, &args, account, false);
        let (alias, wait) = match access.await {
            Ok(access) => access,
            Err(e) if e.status.is_server_error() => return not_started(UNREACHED),
            Err(e) if e.code == "account_not_found" => return not_started(SIGN_IN),
            Err(e) => return failed(e.message),
        };
        if mail::sends_by_reference(service, bare) {
            if let Some(end) = recheck(service, bare, &alias, &mut args).await {
                return end;
            }
        }
        let answer = sidecar::execute_within(&name, &alias, args, wait).await;
        // Mail can go out although the answer is an error: only a clear no counts as one.
        if mail::Ended::of(&answer) == mail::Ended::Unclear {
            return Sent::Unknown;
        }
        answer
    } else {
        let Ok(alias) = connectors::sidecar_alias(&state.db, owner, id, account, None).await else {
            return not_started(SIGN_IN);
        };
        sidecar::execute(&name, &alias, args).await
    };
    match answer {
        Ok(answer) if answer["success"] == json!(false) => {
            let why = answer["message"].as_str().unwrap_or_default();
            failed(format!("The app said no: {why}"))
        }
        Ok(mut answer) => sent(take(&mut answer, "data")),
        Err(e) => service_refused(e.status, &e.message, e.unreachable),
    }
}

fn account_gone(message: &str) -> bool {
    ACCOUNT_GONE.iter().any(|code| message.contains(code))
}

/// The service answers 4xx when an action was refused, and 500 for every other end, a provider
/// that gave no answer among them.
fn service_refused(status: u16, message: &str, unreachable: bool) -> Sent {
    // The error carries the service's whole answer; the person needs its `message`.
    let words = message
        .find('{')
        .and_then(|at| serde_json::from_str::<Value>(&message[at..]).ok())
        .and_then(|answer| answer["message"].as_str().map(str::to_string));
    let words = words.unwrap_or_else(|| status.to_string());
    match status {
        _ if unreachable => Sent::Unknown,
        408 => Sent::Unknown,
        // It had no account to call the app with.
        400..=499 if account_gone(message) => not_started(SIGN_IN),
        400..=499 => failed(format!("The app said no: {words}")),
        _ => Sent::Unknown,
    }
}

// ─── Replies and stored drafts ─────────────────────────────────────────────

type Lookup<T> = std::result::Result<T, sidecar::ProxyError>;

/// What a reply or a stored draft sends, as the provider has it now.
struct Letter {
    /// `args.approvedReply`: what the person sees and says yes to.
    shown: Value,
    /// A reply in the provider's own form. It works the reply out again as it sends, and sends
    /// nothing when it isn't this one.
    raw: Value,
}

/// Put who gets a reply or a stored draft, and all it says, into the action. `true`: it is one of
/// these. An error: it could not be read in full, so nobody can be asked about it.
pub async fn freeze(state: &Arc<AppState>, job: &Job, action: &mut Value) -> Result<bool> {
    // The review trusts this field, so nobody else may fill it in, for any app.
    if !action["args"][mail::APPROVED_REPLY].is_null() {
        return Err(refused(mail::reserved().message));
    }
    let (id, tool) = names(action);
    let bare = tool.rsplit('.').next().unwrap_or_default().to_string();
    let Some(service) = mail::service(id).filter(|s| mail::sends_by_reference(s, &bare)) else {
        return Ok(false);
    };
    if !matches!(find_app(state, &job.owner, id).await, App::Service) {
        return Ok(false);
    }
    let shown = match kept(&state.db, job, action)? {
        Some(shown) => shown,
        None => {
            let (args, account) = (&action["args"], action["account"]["id"].as_str());
            let (alias, _) =
                mail::task_account(&state.db, &job.owner, service, &bare, args, account, false)
                    .await
                    .map_err(|e| refused(e.message))?;
            let now = letter(service, &bare, &alias, args).await.map_err(|e| {
                refused(if account_gone(&e.message) {
                    "Connect this app again, then try again. Nothing was sent.".into()
                } else {
                    mail::not_shown_in_full().message
                })
            })?;
            now.shown
        }
    };
    action["args"][mail::APPROVED_REPLY] = shown;
    Ok(true)
}

/// What this step already froze for the same action in this run. Once a reply is out, the thread
/// has another last message, and a sent draft is gone: looked up again, what went out would look
/// like something new and be asked for, or sent, a second time. One with a yes that still counts is
/// kept as well, because [`recheck`] compares it with the provider at the moment it goes out.
fn kept(db: &DbHandle, job: &Job, action: &Value) -> Result<Option<Value>> {
    let conn = db.connect()?;
    // Asking, `step_id` is the "You say yes" step and the rows belong to the steps it covers.
    let mut query = conn.prepare(
        "SELECT e.state, e.action, COALESCE(a.valid_until > ?3, 0)
         FROM flow_effects e LEFT JOIN flow_approvals a ON a.id = e.approval_id
         WHERE e.run_id = ?1 AND (e.step_id = ?2 OR e.step_id IN (
             SELECT c.value FROM flow_runs r, json_each(r.definition, '$.steps') s,
                                 json_each(s.value, '$.covers') c
             WHERE r.id = ?1 AND json_extract(s.value, '$.id') = ?2))
         ORDER BY e.rowid DESC",
    )?;
    let now = store::stamp(Utc::now());
    let rows = query
        .query_map(params![job.run_id, job.step_id, now], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, bool>(2)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut with_a_yes = None;
    for (state, stored, counts) in rows {
        let mut stored: Value = serde_json::from_str(&stored).unwrap_or_default();
        let shown = stored["args"]
            .as_object_mut()
            .and_then(|args| args.remove(mail::APPROVED_REPLY));
        if stored != *action {
            continue;
        }
        match state.as_str() {
            "sent" | "sending" | "result_unknown" if shown.is_some() => return Ok(shown),
            "approved" if job.approved => with_a_yes = with_a_yes.or(shown),
            // Another action of the same yes may still go out. A new question looks again.
            "failed" if job.approved && counts => with_a_yes = with_a_yes.or(shown),
            _ => {}
        }
    }
    Ok(with_a_yes)
}

/// The last look before the send. `None`: it is still what the person said yes to, and `args` are
/// what the provider gets. Nothing has left this computer when it isn't, or can't be told.
async fn recheck(service: &str, action: &str, alias: &str, args: &mut Value) -> Option<Sent> {
    let approved = args
        .as_object_mut()
        .and_then(|args| args.remove(mail::APPROVED_REPLY));
    let now = match letter(service, action, alias, args).await {
        Ok(now) => now,
        Err(e) => return Some(lookup_ended(&e)),
    };
    if approved.as_ref() != Some(&now.shown) {
        return Some(changed(
            "Who gets this, or what it says, changed after you said yes. Nothing was sent.",
        ));
    }
    if action != "send_draft" {
        args[mail::APPROVED_REPLY] = now.raw;
    }
    None
}

/// A look that didn't work. The yes stays good while the app can't be reached.
fn lookup_ended(e: &sidecar::ProxyError) -> Sent {
    match e.status {
        _ if e.unreachable => not_started(UNREACHED),
        400..=499 if account_gone(&e.message) => not_started(SIGN_IN),
        400..=499 if ![408, 429].contains(&e.status) && !e.message.contains("rate_limited") => {
            changed("What you said yes to can't be read in full any more. Nothing was sent.")
        }
        _ => not_started(UNREACHED),
    }
}

async fn letter(service: &str, action: &str, alias: &str, args: &Value) -> Lookup<Letter> {
    let raw = mail::task_lookup(service, action, alias, args).await?;
    let shown = if action == "send_draft" {
        draft_shown(service, args, &raw)
    } else {
        reply_shown(service, args, &raw)
    };
    let shown = shown
        .filter(|s| s.to_string().len() <= mail::MAX_REVIEW_BYTES)
        .ok_or_else(mail::unreadable)?;
    Ok(Letter { shown, raw })
}

/// To, Cc and Bcc.
type People = [Vec<Value>; 3];

/// `about` is `threadId` or `draftId`. `content` is everything that must not change, also what the
/// words shown leave out: the HTML itself, and which message a reply answers.
fn as_shown(
    people: People,
    subject: &str,
    body: String,
    files: &[Value],
    about: (&str, &str),
    content: &Value,
) -> Option<Value> {
    let [to, cc, bcc] = people;
    if (to.is_empty() && cc.is_empty() && bcc.is_empty()) || about.1.is_empty() {
        return None;
    }
    let file = |f: &Value| {
        Some(json!({ "name": f["filename"].as_str()?, "sha256": f["sha256"].as_str()? }))
    };
    let files: Vec<Value> = files.iter().map(file).collect::<Option<_>>()?;
    let content = hex::encode(Sha256::digest(canon::canonical(content)));
    let mut shown = json!({
        "to": to, "cc": cc, "bcc": bcc, "subject": subject, "body": body, "files": files,
        "contentSha256": content,
    });
    shown[about.0] = json!(about.1);
    Some(shown)
}

/// `raw`: the provider's `resolve_reply`. What it says is in the arguments, under each service's own
/// names. `threadId` is the message it answers where a service has no threads.
fn reply_shown(service: &str, args: &Value, raw: &Value) -> Option<Value> {
    let text = |key: &str| match &args[key] {
        Value::Null => Some(None),
        Value::String(text) => Some(Some(text.trim()).filter(|t| !t.is_empty())),
        _ => None,
    };
    let html = args["isHtml"] == true;
    let one = |text| {
        if html {
            words(None, text)
        } else {
            words(text, None)
        }
    };
    let body = match service {
        "generic_email" => words(text("text")?, text("html")?)?,
        "outlook" => {
            let parts = [words(text("comment")?, None)?, one(text("body")?)?];
            let parts: Vec<String> = parts.into_iter().filter(|p| !p.is_empty()).collect();
            parts.join("\n\n")
        }
        _ => one(text("messageBody")?.or(text("body")?))?,
    };
    let list = |key: &str| {
        let all = raw[key].as_array()?.iter();
        all.map(|p| {
            person(
                p["address"].as_str()?,
                p["name"].as_str().unwrap_or_default(),
            )
        })
        .collect::<Option<Vec<Value>>>()
    };
    let thread = args["threadId"].as_str().or(raw["messageId"].as_str())?;
    as_shown(
        [list("to")?, list("cc")?, list("bcc")?],
        raw["subject"].as_str()?,
        body,
        &mail::attached(service, args).ok()?,
        ("threadId", thread),
        raw,
    )
}

/// `raw`: the stored draft with its `files`, download tokens taken out.
fn draft_shown(service: &str, args: &Value, raw: &Value) -> Option<Value> {
    let files = raw["files"].as_array()?;
    if service == "gmail" {
        let payload = &raw["message"]["payload"];
        let headers = payload["headers"].as_array()?;
        let list = |name: &str| {
            let of_it = headers.iter().filter(|h| {
                let found = h["name"].as_str().unwrap_or_default();
                found.eq_ignore_ascii_case(name)
            });
            let lines: Vec<&str> = of_it.filter_map(|h| h["value"].as_str()).collect();
            addresses(&lines.join(","))
        };
        let (mut plain, mut html) = (Vec::new(), Vec::new());
        parts(payload, &mut plain, &mut html)?;
        let joined = |all: Vec<String>| Some(all.join("\n\n")).filter(|t| !t.trim().is_empty());
        let (plain, html) = (joined(plain), joined(html));
        return as_shown(
            [list("To")?, list("Cc")?, list("Bcc")?],
            raw["message"]["subject"].as_str()?,
            words(plain.as_deref(), html.as_deref())?,
            files,
            ("draftId", args["draftId"].as_str()?),
            &json!({ "payload": payload, "files": files }),
        );
    }
    let list = |key: &str| {
        let all = raw[key].as_array()?.iter().map(|p| &p["emailAddress"]);
        all.map(|p| {
            person(
                p["address"].as_str()?,
                p["name"].as_str().unwrap_or_default(),
            )
        })
        .collect::<Option<Vec<Value>>>()
    };
    let content = raw["body"]["content"].as_str()?;
    let body = if raw["body"]["contentType"]
        .as_str()?
        .eq_ignore_ascii_case("html")
    {
        words(None, Some(content))?
    } else {
        words(Some(content), None)?
    };
    // Not the whole message: it also holds when it was last looked at or moved.
    let sent: Vec<&Value> = [
        "from",
        "sender",
        "replyTo",
        "importance",
        "isDeliveryReceiptRequested",
        "isReadReceiptRequested",
        "body",
    ]
    .iter()
    .map(|key| &raw[*key])
    .collect();
    as_shown(
        [
            list("toRecipients")?,
            list("ccRecipients")?,
            list("bccRecipients")?,
        ],
        raw["subject"].as_str().unwrap_or_default(),
        body,
        files,
        ("draftId", args["messageId"].as_str()?),
        &json!({ "message": sent, "files": files }),
    )
}

/// The text parts of a Gmail message. `None`: there is something in it that can't be shown.
fn parts(part: &Value, plain: &mut Vec<String>, html: &mut Vec<String>) -> Option<()> {
    if part["filename"]
        .as_str()
        .is_some_and(|name| !name.is_empty())
    {
        // It is in `files`.
        return Some(());
    }
    let into = match part["mimeType"].as_str()? {
        kind if kind.starts_with("multipart/") => {
            let inside = part["parts"].as_array().into_iter().flatten();
            for one in inside {
                parts(one, plain, html)?;
            }
            return Some(());
        }
        "text/plain" => plain,
        "text/html" => html,
        _ => return None,
    };
    let body = &part["body"];
    if let Some(data) = body["data"].as_str() {
        let engine = &base64::engine::general_purpose::URL_SAFE_NO_PAD;
        let bytes = base64::Engine::decode(engine, data.trim_end_matches('=')).ok()?;
        into.push(String::from_utf8(bytes).ok()?);
    } else if body["size"].as_u64() != Some(0) {
        return None;
    }
    Some(())
}

/// The words of a message. Mail programs show the HTML, so that comes first; a plain version that
/// says something else is shown too. `None`: there is HTML, but nothing in it to read.
fn words(plain: Option<&str>, html: Option<&str>) -> Option<String> {
    let Some(html) = html else {
        return Some(plain.unwrap_or_default().to_string());
    };
    let read = readable(html);
    if read.is_empty() {
        return None;
    }
    let letters = |text: &str| -> String { text.chars().filter(|c| c.is_alphanumeric()).collect() };
    Some(match plain {
        Some(plain) if letters(plain) != letters(&read) => {
            format!("{read}\n\nPlain text version:\n{plain}")
        }
        _ => read,
    })
}

/// HTML as text, with where each link really goes.
fn readable(html: &str) -> String {
    static RULES: LazyLock<Vec<(Regex, &str)>> = LazyLock::new(|| {
        [
            // Some mail programs show what is in one of these.
            (r"(?i)<!--\s*\[if", "<[if"),
            (r"(?s)<!--.*?-->", " "),
            // `html_to_text` would take it for a `head`, and drop what is in it.
            (r"(?i)</?header\b[^>]*>", " "),
            (r"\s+", " "),
            (
                r#"(?i)<a\b[^>]*?\bhref\s*=\s*["']?([^"'\s>]+)[^>]*>(.*?)</a\s*>"#,
                "$2 ($1)",
            ),
            (r"(?i)<img\b[^>]*>", " [image] "),
            (
                r"(?i)<(br|/p|/div|/li|/tr|/h[1-6]|/blockquote)\b[^>]*>",
                "\n",
            ),
        ]
        .into_iter()
        .map(|(pattern, with)| (Regex::new(pattern).expect("constant regex"), with))
        .collect()
    });
    let text = RULES.iter().fold(html.to_string(), |text, (rule, with)| {
        rule.replace_all(&text, *with).into_owned()
    });
    let text = crate::email_otp::html_to_text(&text);
    let mut out = String::with_capacity(text.len());
    for line in text.lines() {
        let line = line.split_whitespace().collect::<Vec<_>>().join(" ");
        if !(line.is_empty() && (out.is_empty() || out.ends_with("\n\n"))) {
            out.push_str(&line);
            out.push('\n');
        }
    }
    out.trim().to_string()
}

/// One person, or `None` when the address could be read in two ways.
fn person(address: &str, name: &str) -> Option<Value> {
    let address = address.trim();
    let (user, host) = address.split_once('@')?;
    let odd = |c: char| c.is_whitespace() || c.is_control() || "<>()[],;:\"\\@".contains(c);
    if user.is_empty() || host.is_empty() || user.contains(odd) || host.contains(odd) {
        return None;
    }
    // Characters that can't be seen, or turn the text around, can make a name look like another.
    let hidden = |c: char| {
        c.is_control()
            || matches!(c, '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{2069}' | '\u{feff}')
    };
    let name: String = name.chars().filter(|c| !hidden(*c)).collect();
    Some(match name.trim() {
        "" => json!({ "address": address }),
        name => json!({ "address": address, "name": name }),
    })
}

/// The people in a To, Cc or Bcc line.
fn addresses(line: &str) -> Option<Vec<Value>> {
    let (mut all, mut one) = (Vec::new(), String::new());
    let (mut quoted, mut escaped, mut angle) = (false, false, false);
    for c in line.chars() {
        if c == ',' && !quoted && !angle {
            all.push(std::mem::take(&mut one));
            continue;
        }
        match c {
            _ if escaped => escaped = false,
            '\\' if quoted => escaped = true,
            '"' => quoted = !quoted,
            '<' if !quoted => angle = true,
            '>' if !quoted => angle = false,
            _ => {}
        }
        one.push(c);
    }
    all.push(one);
    let named = |one: &str| match one.strip_suffix('>').and_then(|o| o.rsplit_once('<')) {
        Some((name, address)) => {
            let name = name.trim().trim_matches('"').replace("\\\"", "\"");
            person(address, &name)
        }
        None => person(one, ""),
    };
    let all = all.iter().map(|one| one.trim());
    all.filter(|one| !one.is_empty()).map(named).collect()
}
