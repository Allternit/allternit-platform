//! Runtime sessions: one live card per runtime session in a chat
//! (`/api/v1/runtime-sessions`, contract
//! `handoffs/runtime-views-everywhere-2026-12-03/CONTRACT-mcp-runtimes.md` §B,
//! deltas D-e, D-f, D-g).
//!
//! A runtime session is a coding CLI (Claude Code, Codex, Kimi, …) working
//! inside another session (the *host*: a chat, bot thread, project thread or
//! code session). The host shows it as one card. The card never ends: stop
//! makes it idle, and creating it again for the same host and runtime brings
//! it back (`resumed: true`) instead of making a second one.
//!
//! * **Store.** No new table. Each record lives in the host session's
//!   metadata bag (`session_metadata`) under `runtimeSessions.<id>`, written
//!   through `code_session_status::update_bag` (the same lock as every other
//!   bag write). A client metadata PATCH cannot overwrite these keys
//!   (`agent_session_routes::update_session` drops them).
//! * **Anchor (D-g).** The chat transcript itself lives in the gizzi engine,
//!   which has no part type for a card. The anchor is the persisted part
//!   `{type: "runtime_card", runtimeSessionId, anchoredAt, anchorSeq}` in the
//!   host bag's `runtimeCards` array: one per (host, runtime session). A
//!   bring-back moves it (the old entry is removed, the new one goes at the
//!   end) and bumps the session's `anchorSeq`. `GET /agent-sessions/:id/messages`
//!   merges each anchor into the message list (`merge_runtime_cards`), so
//!   clients read `runtime_card` parts there, never the metadata, and expand
//!   them into the `mcp-app` part of contract §C.
//! * **Refusals → connect.** The 422/409 refusals a plain runtime chat gets at
//!   create (`bot_brain::plain_session_runtime`) become card state `connect`
//!   with HTTP 200 and a `reason`. `no_computer` is set by the cloud side
//!   (D-e: the relay sends `/api/v1/*` to this computer, so a request that
//!   reaches this server has one).
//! * **Send.** The text is stored in the host transcript as a normal user
//!   message (gizzi `noReply`, no model turn on the host); its id comes back
//!   as `userMessageId` so clients replace their optimistic bubble.
//! * **Child session.** The CLI runs in its own gizzi session (`sessionId`),
//!   created on the first `send` with the runtime CLI's model and harness, the
//!   same way `create_session` starts a plain chat on a runtime. That session
//!   keeps the vendor session id across turns, so `resume: native` runtimes
//!   pick up where they left off.
//!
//! * **Sync.** Writing or moving an anchor puts a `message_added` event on
//!   `/agent-sessions/sync` for the host session, carrying the synthetic
//!   message `runtime-card:<rs>:<anchorSeq>` (`card_message`). Clients already
//!   add `message_added` messages to the open session, so other devices show
//!   the card without a history reload.
//! * **Events + stream (step 12).** `GET /runtime-sessions/:id/events` long
//!   polls; `GET /runtime-sessions/:id/stream` is the same payloads as SSE.
//!   Items come from the child session's transcript through
//!   `runtime_session_items`.
//!
//! The terminal driver (step 13) builds on this file.

use axum::extract::{Extension, Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{json, Map, Value};
use std::sync::Arc;
use tracing::warn;

use crate::auth::AuthUser;
use crate::bot_brain::{self, RUNTIME_NOT_INSTALLED};
use crate::cli_catalog::{RuntimeEntry, RuntimeRegistry};
use crate::db::DbHandle;
use crate::AppState;

/// Host bag key: `{ "<rs id>": record }`.
pub const BAG_SESSIONS: &str = "runtimeSessions";
/// Host bag key: the persisted `runtime_card` anchor parts.
pub const BAG_CARDS: &str = "runtimeCards";
/// Keys a client metadata write may never set (server-owned).
pub const SERVER_OWNED_BAG_KEYS: [&str; 2] = [BAG_SESSIONS, BAG_CARDS];

const HOST_KINDS: [&str; 4] = ["chat", "bot_thread", "project_thread", "code"];
const NATIVE_RESUME: [&str; 5] = ["claude", "codex", "qwen-cli", "opencode", "grok"];

pub fn runtime_sessions_router() -> Router<Arc<AppState>> {
    Router::new()
        .route("/runtime-sessions", post(create).get(list))
        .route("/runtime-sessions/:id", get(read).patch(patch))
        .route("/runtime-sessions/:id/send", post(send))
        .route("/runtime-sessions/:id/stop", post(stop))
        .route("/runtime-sessions/:id/events", get(events))
        .route("/runtime-sessions/:id/stream", get(stream))
        .route_layer(axum::middleware::from_fn(refuse_outside_clients))
}

/// Outside MCP clients reach runtime sessions only through `mcp/runtimes`
/// (`runtimes:act` scope, Ready-for-you approval for a start). Their Clerk
/// OAuth access token is valid on `/api` too, so these routes refuse a
/// request `auth_middleware` marked as one. `mcp_runtimes` calls this router
/// in-process with a fresh request that carries no such mark.
async fn refuse_outside_clients(request: axum::extract::Request, next: axum::middleware::Next) -> Response {
    if let Some(token) = request.extensions().get::<crate::auth::OAuthAccessToken>() {
        return crate::auth::oauth_client_refused(token, "use_mcp_runtimes", "Outside clients use the mcp/runtimes server");
    }
    next.run(request).await
}

// ─── Requests ────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HostRef {
    pub session_id: String,
    pub kind: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateBody {
    pub runtime_id: String,
    pub host: HostRef,
    #[serde(default)]
    pub cwd: Option<String>,
    /// `"terminal"` is accepted and recorded; attach itself is step 13.
    #[serde(default)]
    pub driver: Option<String>,
    #[serde(default)]
    pub terminal_id: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct ListQuery {
    pub host: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct PatchBody {
    pub look: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EventsQuery {
    /// Last item seq the client has (`after` in the contract text).
    #[serde(default, alias = "after")]
    pub since_seq: Option<u64>,
    /// Longest wait for news, ms (`wait` in the contract text is seconds).
    #[serde(default)]
    pub wait_ms: Option<u64>,
    #[serde(default)]
    pub wait: Option<u64>,
}

#[derive(Debug, Deserialize)]
pub struct SendBody {
    pub text: String,
}

type Failure = (StatusCode, Value);

fn fail(status: StatusCode, code: &str, message: &str) -> Failure {
    (status, json!({ "error": code, "message": message }))
}

fn reply(result: Result<Value, Failure>) -> Response {
    match result {
        Ok(body) => (StatusCode::OK, Json(body)).into_response(),
        Err((status, body)) => (status, Json(body)).into_response(),
    }
}

fn now_iso() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

// ─── Pure parts (tested) ─────────────────────────────────────────────────────

/// D-f: how a runtime picks up an old vendor session.
pub(crate) fn resume_mode(entry: &RuntimeEntry) -> &'static str {
    if NATIVE_RESUME.contains(&entry.id.as_str()) {
        "native"
    } else if entry.adapter.kind == "acp" {
        "acp_load"
    } else {
        "none"
    }
}

/// `connect.kind` from the catalog (step 8), else derived from `adapter.kind`.
fn connect_kind(entry: &RuntimeEntry) -> String {
    if let Some(kind) = entry.extra.get("connect").and_then(|c| c.get("kind")).and_then(Value::as_str) {
        return kind.to_string();
    }
    match entry.adapter.kind.as_str() {
        "unsupported" => "launch".into(),
        "native" => "none".into(),
        other => other.into(),
    }
}

fn launch_url(entry: &RuntimeEntry) -> Option<String> {
    let launch = entry.extra.get("connect")?.get("launch")?.as_object()?;
    ["web", "mac", "win", "ios", "android"]
        .iter()
        .find_map(|k| launch.get(*k).and_then(Value::as_str).map(str::to_string))
}

/// The looks this runtime can draw: `terminal`, plus `desktop` when the
/// catalog has a desktop look.
fn looks_of(entry: &RuntimeEntry) -> Vec<&'static str> {
    let mut looks = vec!["terminal"];
    if entry.look.get("desktop").is_some_and(|d| !d.is_null()) {
        looks.push("desktop");
    }
    looks
}

fn connect_block(reason: &str, message: String, action: &str, url: Option<String>) -> Value {
    let mut action = json!({ "kind": action });
    if let Some(url) = url {
        action["url"] = json!(url);
    }
    json!({ "reason": reason, "message": message, "action": action })
}

/// The card's `connect` block for a runtime, or `None` when it can run here.
/// Maps the create refusals (`bot_brain::plain_session_runtime`): 409
/// `runtime_not_installed` → `not_installed` / `install`; any 422 →
/// `refused`. Launch-only and channel runtimes → `launch_only` / `launch`.
pub(crate) fn connect_state(
    entry: &RuntimeEntry,
    registry: &RuntimeRegistry,
    installed: impl Fn(&str) -> bool,
) -> Option<Value> {
    let kind = connect_kind(entry);
    if kind == "launch" || kind == "channel" {
        let message = entry
            .extra
            .get("connect")
            .and_then(|c| c.get("note"))
            .and_then(Value::as_str)
            .map(str::to_string)
            .unwrap_or_else(|| format!("{} runs in its own app. Open it there.", entry.name));
        let mut block = connect_block("launch_only", message, "launch", launch_url(entry));
        if let Some(preview) = entry.extra.get("connect").and_then(|c| c.get("preview")) {
            block["preview"] = preview.clone();
        }
        return Some(block);
    }
    let metadata = json!({ "runtime": entry.id });
    match bot_brain::plain_session_runtime(Some(&metadata), None, registry, installed) {
        Ok(_) => None,
        Err((409, body)) if body["error"] == RUNTIME_NOT_INSTALLED => Some(connect_block(
            "not_installed",
            format!("{} is not installed on this computer.", entry.name),
            "install",
            entry.docs.clone(),
        )),
        Err((_, body)) => Some(connect_block(
            "refused",
            body["message"].as_str().unwrap_or("This runtime cannot run here.").to_string(),
            "none",
            None,
        )),
    }
}

/// A new record (owner kept inside; never sent to clients).
fn new_record(owner: &str, entry: &RuntimeEntry, body: &CreateBody, connect: Option<Value>, now: &str) -> Value {
    let looks = looks_of(entry);
    let launch_only = connect.as_ref().is_some_and(|c| c["reason"] == "launch_only");
    let look = if launch_only {
        "launch"
    } else if entry.look.get("default").and_then(Value::as_str) == Some("desktop") && looks.contains(&"desktop") {
        "desktop"
    } else {
        "terminal"
    };
    json!({
        "id": format!("rs_{}", uuid::Uuid::new_v4().simple()),
        "owner": owner,
        "runtimeId": entry.id,
        "name": entry.name,
        "host": { "sessionId": body.host.session_id, "kind": body.host.kind },
        "sessionId": null,
        "state": if connect.is_some() { "connect" } else { "idle" },
        "connect": connect,
        "driver": if body.driver.as_deref() == Some("terminal") { "terminal" } else { "headless" },
        "terminalId": body.terminal_id,
        "resumable": false,
        "resume": resume_mode(entry),
        "vendorSessionId": null,
        "look": look,
        "looks": if launch_only { Vec::new() } else { looks },
        "banner": { "version": "", "model": "", "plan": "", "cwd": body.cwd.clone().unwrap_or_default() },
        "seq": 0,
        "anchorSeq": 0,
        "createdAt": now,
        "lastActiveAt": now,
    })
}

/// The record as clients see it (contract §B `Session`).
pub(crate) fn public_view(record: &Value) -> Value {
    let mut out = record.clone();
    if let Some(o) = out.as_object_mut() {
        o.remove("owner");
        o.remove("lastError");
    }
    out
}

/// Move (or write) the host's anchor for `record`: one `runtime_card` part
/// per (host, runtime session), always last; `anchorSeq` counts the writes.
fn anchor(bag: &mut Map<String, Value>, record: &mut Value, now: &str) {
    let id = record["id"].as_str().unwrap_or_default().to_string();
    let seq = record["anchorSeq"].as_u64().unwrap_or(0) + 1;
    record["anchorSeq"] = json!(seq);
    let cards = bag.entry(BAG_CARDS).or_insert_with(|| json!([]));
    if !cards.is_array() {
        *cards = json!([]);
    }
    let list = cards.as_array_mut().expect("array");
    list.retain(|part| part["runtimeSessionId"].as_str() != Some(id.as_str()));
    list.push(json!({ "type": "runtime_card", "runtimeSessionId": id, "anchoredAt": now, "anchorSeq": seq }));
}

fn sessions_of(bag: &Map<String, Value>) -> Vec<Value> {
    bag.get(BAG_SESSIONS)
        .and_then(Value::as_object)
        .map(|m| m.values().cloned().collect())
        .unwrap_or_default()
}

fn put_record(bag: &mut Map<String, Value>, record: &Value) {
    let id = record["id"].as_str().unwrap_or_default().to_string();
    let sessions = bag.entry(BAG_SESSIONS).or_insert_with(|| json!({}));
    if !sessions.is_object() {
        *sessions = json!({});
    }
    sessions.as_object_mut().expect("object").insert(id, record.clone());
}

// ─── Store ───────────────────────────────────────────────────────────────────

/// The host session's owner: a `project_session_memberships` row (written at
/// authenticated create), else a bot thread's owner. `None` when nothing
/// records one (older local sessions).
fn host_owner(db: &DbHandle, host: &str) -> Option<String> {
    let conn = db.connect().ok()?;
    let row: Option<String> = conn
        .query_row(
            "SELECT user_id FROM project_session_memberships WHERE session_id = ?1",
            rusqlite::params![host],
            |r| r.get(0),
        )
        .ok();
    row.or_else(|| crate::project_session_routes::membership(db, host).map(|(_, _, owner)| owner))
}

/// This computer's owner: the user this runtime is paired as (the same test
/// `phone_runs::owns_run` uses). `None` on an unpaired runtime.
fn local_owner() -> Option<String> {
    crate::relay_auth::process_secret().paired_owner()
}

/// Whether `user` may use a host. A host with a recorded owner is that
/// owner's. A host with none (older local sessions) belongs to this
/// computer's owner only; with no known computer owner it is nobody's.
fn host_allowed(recorded: Option<&str>, computer_owner: Option<&str>, user: &str) -> bool {
    match recorded {
        Some(owner) => owner == user,
        None => computer_owner == Some(user),
    }
}

/// The caller may put cards on (and list) a host it may use; any other host
/// is a 404 (its existence is not disclosed).
fn check_host(db: &DbHandle, host: &str, user: &str) -> Result<(), Failure> {
    let recorded = host_owner(db, host);
    let computer_owner = if recorded.is_none() { local_owner() } else { None };
    if host_allowed(recorded.as_deref(), computer_owner.as_deref(), user) {
        Ok(())
    } else {
        Err(fail(StatusCode::NOT_FOUND, "host_not_found", "No such session."))
    }
}

// ─── Anchors in the host's message list ─────────────────────────────────────

/// The synthetic assistant message that carries one anchor, as clients read it
/// from the message list and from the sync stream.
fn card_message(id: &str, at: &str, seq: u64) -> Value {
    let card = json!({ "type": "runtime_card", "runtimeSessionId": id, "anchoredAt": at, "anchorSeq": seq });
    json!({
        "id": format!("runtime-card:{id}:{seq}"),
        "role": "assistant",
        "content": "",
        "thinking": Value::Null,
        "timestamp": at,
        "metadata": {
            "agent": Value::Null, "model": Value::Null, "telemetry": Value::Null,
            "handoff": Value::Null, "cloudContinue": Value::Null, "memoryRefs": Value::Null,
            "parts": [card],
            "error": Value::Null,
            "runtimeCard": true,
        }
    })
}

/// Tell `/agent-sessions/sync` subscribers a card was anchored (or moved):
/// the same `message_added` event a stored message gets, so open clients add
/// the card to the host session now instead of at their next history load.
fn emit_anchor_sync(host: &str, id: &str, at: &str, seq: u64) {
    let mut event = card_message(id, at, seq);
    if let Some(obj) = event.as_object_mut() {
        obj.insert("type".into(), json!("message_added"));
        obj.insert("session_id".into(), json!(host));
    }
    crate::code_session_status::broadcast(event);
}

/// Epoch ms of an RFC 3339 time (`anchoredAt`, a message `timestamp`).
fn iso_ms(at: &str) -> Option<i64> {
    chrono::DateTime::parse_from_rfc3339(at).ok().map(|t| t.timestamp_millis())
}

/// Contract "Decision: where the card anchor lives": the host bag's
/// `runtimeCards` anchors, merged into the host's message list the way every
/// client reads them. Each anchor becomes a synthetic assistant message whose
/// only part (`metadata.parts`, like stored messages) is the `runtime_card`
/// part, id `runtime-card:<runtimeSessionId>:<anchorSeq>` (same across
/// reloads), placed by `anchoredAt`: after every message created at or before
/// it, before the first one created after it.
///
/// `messages` pairs each transformed message with its created time in epoch
/// ms (`None`: its `timestamp` is used; with neither it never moves a card).
/// Anchors whose runtime session record is gone are skipped. This is the
/// one helper every message-list path uses (`agent_session_routes::list_messages`).
pub fn merge_runtime_cards(messages: Vec<(Option<i64>, Value)>, bag: Option<&Value>) -> Vec<Value> {
    let sessions = bag.and_then(|b| b.get(BAG_SESSIONS)).and_then(Value::as_object);
    let mut cards: Vec<(i64, u64, Value)> = bag
        .and_then(|b| b.get(BAG_CARDS))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|part| part["type"] == "runtime_card")
        .filter_map(|part| {
            let id = part["runtimeSessionId"].as_str().filter(|s| !s.is_empty())?;
            sessions.filter(|s| s.contains_key(id))?;
            let at = part["anchoredAt"].as_str().unwrap_or_default();
            let seq = part["anchorSeq"].as_u64().unwrap_or(0);
            let message = card_message(id, at, seq);
            Some((iso_ms(at).unwrap_or(i64::MAX), seq, message))
        })
        .collect();
    if cards.is_empty() {
        return messages.into_iter().map(|(_, m)| m).collect();
    }
    cards.sort_by_key(|(at, seq, _)| (*at, *seq));
    let mut cards = cards.into_iter().peekable();
    let mut out = Vec::with_capacity(messages.len() + cards.len());
    for (created, message) in messages {
        let at = created.or_else(|| message["timestamp"].as_str().and_then(iso_ms));
        if let Some(at) = at {
            while let Some((_, _, card)) = cards.next_if(|(card_at, _, _)| *card_at < at) {
                out.push(card);
            }
        }
        out.push(message);
    }
    out.extend(cards.map(|(_, _, card)| card));
    out
}

/// The host that holds runtime session `id`.
fn host_of(db: &DbHandle, id: &str) -> Option<String> {
    if !id.starts_with("rs_") || !id[3..].chars().all(|c| c.is_ascii_alphanumeric()) {
        return None;
    }
    // Only the bag of the record's own host counts: a handed-off window's
    // successor gets a copy of the bag (`carry_session_bag`), never the card.
    let conn = db.connect().ok()?;
    conn.query_row(
        "SELECT session_id FROM session_metadata
         WHERE json_valid(metadata) AND json_type(metadata, ?1) = 'object'
           AND json_extract(metadata, ?2) = session_id LIMIT 1",
        rusqlite::params![format!("$.{BAG_SESSIONS}.{id}"), format!("$.{BAG_SESSIONS}.{id}.host.sessionId")],
        |r| r.get(0),
    )
    .ok()
}

/// Read-modify-write one record the caller owns. `f` returns the reply value.
fn with_record<T>(
    db: &DbHandle,
    user: &str,
    id: &str,
    f: impl FnOnce(&mut Map<String, Value>, &mut Value) -> Result<T, Failure>,
) -> Result<T, Failure> {
    let not_found = || fail(StatusCode::NOT_FOUND, "runtime_session_not_found", "No such runtime session.");
    let host = host_of(db, id).ok_or_else(not_found)?;
    let mut out: Option<Result<T, Failure>> = None;
    crate::code_session_status::update_bag(db, &host, |bag| {
        let Some(mut record) = bag.get(BAG_SESSIONS).and_then(|s| s.get(id)).cloned() else {
            out = Some(Err(not_found()));
            return false;
        };
        if record["owner"].as_str() != Some(user) {
            out = Some(Err(not_found()));
            return false;
        }
        let before = record.clone();
        let result = f(bag, &mut record);
        let changed = result.is_ok() && record != before;
        if changed {
            put_record(bag, &record);
        }
        out = Some(result);
        changed
    });
    out.unwrap_or_else(|| Err(not_found()))
}

/// Create, or bring back the host's session on that runtime (`resumed`).
pub(crate) fn create_or_resume(
    db: &DbHandle,
    user: &str,
    body: &CreateBody,
    registry: &RuntimeRegistry,
    installed: impl Fn(&str) -> bool,
) -> Result<Value, Failure> {
    if body.host.session_id.trim().is_empty() || !HOST_KINDS.contains(&body.host.kind.as_str()) {
        return Err(fail(StatusCode::BAD_REQUEST, "bad_host", "host.sessionId and host.kind (chat, bot_thread, project_thread, code) are required."));
    }
    let entry = registry
        .get(&body.runtime_id)
        .ok_or_else(|| fail(StatusCode::NOT_FOUND, "runtime_unknown", "No such runtime."))?;
    if entry.id == "allternit" {
        return Err(fail(StatusCode::BAD_REQUEST, "runtime_is_assistant", "Allternit is the chat's own assistant, not a runtime card."));
    }
    check_host(db, &body.host.session_id, user)?;
    let connect = connect_state(entry, registry, installed);
    let now = now_iso();
    let mut out: Option<Value> = None;
    let mut anchored: Option<(String, u64)> = None;
    crate::code_session_status::update_bag(db, &body.host.session_id, |bag| {
        let existing = sessions_of(bag)
            .into_iter()
            .filter(|r| r["runtimeId"] == entry.id.as_str() && r["owner"].as_str() == Some(user))
            .filter(|r| r["host"]["sessionId"].as_str() == Some(body.host.session_id.as_str()))
            .max_by(|a, b| a["lastActiveAt"].as_str().cmp(&b["lastActiveAt"].as_str()));
        let (mut record, resumed) = match existing {
            Some(mut record) => {
                // Bring back: the refusal is checked again (installed since?).
                let live = record["state"] == "live";
                match &connect {
                    Some(block) => {
                        record["state"] = json!("connect");
                        record["connect"] = block.clone();
                    }
                    None => {
                        record["connect"] = Value::Null;
                        if !live {
                            record["state"] = json!("idle");
                        }
                    }
                }
                if let Some(cwd) = body.cwd.as_deref().filter(|c| !c.is_empty()) {
                    record["banner"]["cwd"] = json!(cwd);
                }
                record["lastActiveAt"] = json!(now);
                (record, true)
            }
            None => (new_record(user, entry, body, connect.clone(), &now), false),
        };
        anchor(bag, &mut record, &now);
        put_record(bag, &record);
        anchored = Some((record["id"].as_str().unwrap_or_default().to_string(), record["anchorSeq"].as_u64().unwrap_or(0)));
        out = Some(json!({ "session": public_view(&record), "resumed": resumed }));
        true
    });
    if let Some((rs_id, seq)) = anchored {
        emit_anchor_sync(&body.host.session_id, &rs_id, &now, seq);
    }
    out.ok_or_else(|| fail(StatusCode::INTERNAL_SERVER_ERROR, "store_failed", "Could not save the runtime session."))
}

pub(crate) fn list_for_host(db: &DbHandle, user: &str, host: &str) -> Result<Value, Failure> {
    check_host(db, host, user)?;
    let bag = db
        .get_session_metadata(host)
        .ok()
        .flatten()
        .and_then(|v| v.as_object().cloned())
        .unwrap_or_default();
    let mut sessions: Vec<Value> = sessions_of(&bag)
        .into_iter()
        .filter(|r| r["owner"].as_str() == Some(user) && r["host"]["sessionId"].as_str() == Some(host))
        .collect();
    sessions.sort_by(|a, b| b["lastActiveAt"].as_str().cmp(&a["lastActiveAt"].as_str()));
    Ok(json!({ "sessions": sessions.iter().map(public_view).collect::<Vec<_>>() }))
}

pub(crate) fn get_one(db: &DbHandle, user: &str, id: &str) -> Result<Value, Failure> {
    with_record(db, user, id, |_, record| Ok(record.clone()))
}

pub(crate) fn set_look(db: &DbHandle, user: &str, id: &str, look: &str) -> Result<Value, Failure> {
    with_record(db, user, id, |_, record| {
        let allowed = record["looks"].as_array().is_some_and(|l| l.iter().any(|v| v == look));
        if !allowed {
            return Err(fail(StatusCode::UNPROCESSABLE_ENTITY, "look_not_available", "This runtime has no such look."));
        }
        record["look"] = json!(look);
        Ok(json!({ "session": public_view(record) }))
    })
}

/// Stop: the turn ends, the session goes idle and stays resumable.
pub(crate) fn mark_stopped(db: &DbHandle, user: &str, id: &str) -> Result<Value, Failure> {
    with_record(db, user, id, |_, record| {
        if record["state"] != "connect" {
            record["state"] = json!("idle");
        }
        record["resumable"] = json!(true);
        record["seq"] = json!(record["seq"].as_u64().unwrap_or(0) + 1);
        record["lastActiveAt"] = json!(now_iso());
        Ok(json!({ "session": public_view(record) }))
    })
}

/// Mark a turn started (state live). Fails while the card needs connecting.
fn mark_live(db: &DbHandle, user: &str, id: &str) -> Result<Value, Failure> {
    with_record(db, user, id, |_, record| {
        if record["state"] == "connect" {
            return Err((
                StatusCode::CONFLICT,
                json!({ "error": "runtime_needs_connect", "message": record["connect"]["message"], "session": public_view(record) }),
            ));
        }
        record["state"] = json!("live");
        record["resumable"] = json!(true);
        record["seq"] = json!(record["seq"].as_u64().unwrap_or(0) + 1);
        record["lastActiveAt"] = json!(now_iso());
        Ok(record.clone())
    })
}

/// A finished turn: back to idle (unless stop already did), error kept
/// server-side, vendor info filled when known.
fn mark_turn_done(db: &DbHandle, user: &str, id: &str, error: Option<String>, info: Option<Value>) {
    let _ = with_record(db, user, id, |_, record| {
        if record["state"] == "live" {
            record["state"] = json!("idle");
        }
        record["seq"] = json!(record["seq"].as_u64().unwrap_or(0) + 1);
        record["lastActiveAt"] = json!(now_iso());
        record["lastError"] = error.map(Value::from).unwrap_or(Value::Null);
        if let Some(info) = info {
            apply_info(record, &info);
        }
        Ok(())
    });
}

/// Fold gizzi `GET /runtime-session-info/:id` (`{vendorSessionId, version,
/// model, plan, cwd}`, each null when unknown) into the record.
fn apply_info(record: &mut Value, info: &Value) {
    if let Some(v) = info["vendorSessionId"].as_str() {
        record["vendorSessionId"] = json!(v);
    }
    for key in ["version", "model", "plan", "cwd"] {
        if let Some(v) = info[key].as_str().filter(|v| !v.is_empty()) {
            record["banner"][key] = json!(v);
        }
    }
}

// ─── Engine calls (gizzi; tests point `base` at a fake engine) ─────────────────

async fn fetch_info(child: &str) -> Option<Value> {
    let client = crate::agent_session_routes::gizzi_client(&HeaderMap::new());
    let url = format!(
        "{}/v1/runtime-session-info/{}",
        crate::agent_session_routes::gizzi_base(),
        urlencoding::encode(child)
    );
    let response = client.get(url).timeout(std::time::Duration::from_secs(2)).send().await.ok()?;
    if !response.status().is_success() {
        return None;
    }
    response.json::<Value>().await.ok()
}

/// The child gizzi session the CLI runs in: made on the first send with the
/// runtime CLI's model and harness (as `create_session` does for a plain chat
/// on a runtime), owned by the caller, tagged with the card id.
async fn ensure_child(
    db: &DbHandle,
    user: &str,
    record: &Value,
    base: &str,
    installed: impl Fn(&str) -> bool,
) -> Result<String, Failure> {
    if let Some(child) = record["sessionId"].as_str() {
        return Ok(child.to_string());
    }
    let rs_id = record["id"].as_str().unwrap_or_default().to_string();
    let runtime = record["runtimeId"].as_str().unwrap_or_default().to_string();
    let registry = crate::cli_catalog::runtime_registry();
    let metadata = json!({ "runtime": runtime });
    let picked = bot_brain::plain_session_runtime(Some(&metadata), None, registry, installed)
        .map_err(|(status, body)| (StatusCode::from_u16(status).unwrap_or(StatusCode::CONFLICT), body))?
        .ok_or_else(|| fail(StatusCode::UNPROCESSABLE_ENTITY, "runtime_unknown", "No such runtime."))?;
    let (provider, model) = bot_brain::brain_model_pair(&picked.brain).unzip();
    let turn_model = bot_brain::runtime_turn_model(&picked.runtime, provider.as_deref(), model.as_deref(), registry);
    let mut payload = json!({ "title": record["name"], "surface": "chat" });
    if let Some((tool, model)) = &turn_model {
        payload["model"] = json!({ "providerID": tool, "modelID": model });
        if let Some(harness) = crate::config::build_gizzi_harness_for_provider(tool) {
            payload["harness"] = harness;
        }
    }
    let mut headers = HeaderMap::new();
    if let Some(cwd) = record["banner"]["cwd"].as_str().filter(|c| c.starts_with('/')) {
        if let Ok(value) = axum::http::HeaderValue::from_str(cwd) {
            headers.insert("x-gizzi-directory", value);
        }
    }
    let client = crate::agent_session_routes::gizzi_client(&headers);
    let url = format!("{base}/v1/session");
    let created: Value = async {
        let response = client.post(url).json(&payload).send().await.ok()?;
        if !response.status().is_success() {
            return None;
        }
        response.json::<Value>().await.ok()
    }
    .await
    .ok_or_else(|| fail(StatusCode::BAD_GATEWAY, "runtime_engine_unreachable", "The runtime engine on this computer did not start a session."))?;
    let child = created["id"]
        .as_str()
        .ok_or_else(|| fail(StatusCode::BAD_GATEWAY, "runtime_engine_unreachable", "The runtime engine returned no session."))?
        .to_string();
    crate::project_session_routes::register_owner(db, &child, user)
        .map_err(|_| fail(StatusCode::INTERNAL_SERVER_ERROR, "store_failed", "Could not record session ownership."))?;
    let _ = db.set_session_metadata(
        &child,
        &json!({
            "runtime": picked.runtime,
            "botBrain": picked.brain,
            "runtimeSessionOf": rs_id,
            "hostSessionId": record["host"]["sessionId"],
            "sessionMode": "regular",
        }),
    );
    with_record(db, user, &rs_id, |_, r| {
        r["sessionId"] = json!(child);
        Ok(())
    })?;
    Ok(child)
}

/// Store the user's text in the HOST transcript as an ordinary user message
/// (gizzi `noReply`: recorded, no model turn), tagged with the card. Returns
/// the stored message id: clients swap their optimistic bubble for it, so a
/// reload never shows the message twice and other devices see it.
async fn store_host_message(base: &str, host: &str, text: &str, rs_id: &str) -> Result<String, Failure> {
    let client = crate::agent_session_routes::gizzi_client(&HeaderMap::new());
    let url = format!("{base}/v1/session/{}/message", urlencoding::encode(host));
    let payload = json!({
        "parts": [{ "type": "text", "text": text, "metadata": { "source": "runtime_session", "runtimeSessionId": rs_id } }],
        "noReply": true,
    });
    let unreachable = || fail(StatusCode::BAD_GATEWAY, "host_message_not_stored", "The chat did not store the message.");
    let response = client.post(url).json(&payload).send().await.map_err(|_| unreachable())?;
    if !response.status().is_success() {
        return Err(unreachable());
    }
    let message = response.json::<Value>().await.map_err(|_| unreachable())?;
    message["info"]["id"].as_str().map(str::to_string).ok_or_else(unreachable)
}

/// `send` up to the turn: checks, the child session, the host user message,
/// state live. Returns (live record, userMessageId, child session id).
pub(crate) async fn send_core(
    db: &DbHandle,
    user: &str,
    id: &str,
    text: &str,
    base: &str,
    installed: impl Fn(&str) -> bool,
) -> Result<(Value, String, String), Failure> {
    if text.trim().is_empty() {
        return Err(fail(StatusCode::BAD_REQUEST, "empty_text", "Nothing to send."));
    }
    let record = get_one(db, user, id)?;
    if record["driver"] == "terminal" && record["terminalId"].is_string() {
        // Terminal input while attached lands with the terminal driver (step 13).
        return Err(fail(StatusCode::NOT_IMPLEMENTED, "terminal_driver_pending", "Sending to an attached terminal is not available yet."));
    }
    if record["state"] == "connect" {
        return Err((
            StatusCode::CONFLICT,
            json!({ "error": "runtime_needs_connect", "message": record["connect"]["message"], "session": public_view(&record) }),
        ));
    }
    let child = ensure_child(db, user, &record, base, installed).await?;
    let host = record["host"]["sessionId"].as_str().unwrap_or_default().to_string();
    let user_message_id = store_host_message(base, &host, text, id).await?;
    let live = mark_live(db, user, id)?;
    Ok((live, user_message_id, child))
}

// ─── Events ──────────────────────────────────────────────────────────────────

const POLL_EVERY: std::time::Duration = std::time::Duration::from_millis(500);
const WAIT_DEFAULT_MS: u64 = 25_000;
const WAIT_MAX_MS: u64 = 55_000;

/// The child session's transcript from the engine (empty before the first send).
async fn fetch_child_messages(base: &str, child: &str) -> Vec<Value> {
    let client = crate::agent_session_routes::gizzi_client(&HeaderMap::new());
    let url = format!("{base}/v1/session/{}/messages", urlencoding::encode(child));
    let Ok(response) = client.get(url).timeout(std::time::Duration::from_secs(5)).send().await else {
        return Vec::new();
    };
    if !response.status().is_success() {
        return Vec::new();
    }
    response.json::<Vec<Value>>().await.unwrap_or_default()
}

/// One events payload (contract §B): the envelope plus the items after
/// `since`. Steps still running are always sent again so their result arrives.
async fn events_snapshot(db: &DbHandle, user: &str, id: &str, since: u64, base: &str) -> Result<Value, Failure> {
    let record = get_one(db, user, id)?;
    let items = match record["sessionId"].as_str() {
        Some(child) => crate::runtime_session_items::items_from_messages(&fetch_child_messages(base, child).await),
        None => Vec::new(),
    };
    let seq = items.last().and_then(|i| i["seq"].as_u64()).unwrap_or(0);
    let items: Vec<Value> = items
        .into_iter()
        .filter(|i| i["seq"].as_u64().unwrap_or(0) > since || i["status"] == "running")
        .collect();
    Ok(json!({
        "seq": seq,
        "state": record["state"],
        "driver": record["driver"],
        "terminalId": record["terminalId"],
        "items": items,
        "screen": Value::Null,
    }))
}

/// Long poll: answers at once when there is news past `since` (or a step is
/// running), else waits up to `wait_ms` for new items or a state change.
pub(crate) async fn events_poll(
    db: &DbHandle,
    user: &str,
    id: &str,
    since: u64,
    wait_ms: u64,
    base: &str,
) -> Result<Value, Failure> {
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_millis(wait_ms.min(WAIT_MAX_MS));
    let first = events_snapshot(db, user, id, since, base).await?;
    let state_then = first["state"].clone();
    let mut current = first;
    loop {
        let news = current["seq"].as_u64().unwrap_or(0) > since
            || current["state"] != state_then
            || current["items"].as_array().is_some_and(|i| !i.is_empty() && since == 0);
        if news || tokio::time::Instant::now() >= deadline {
            return Ok(current);
        }
        tokio::time::sleep(POLL_EVERY).await;
        current = events_snapshot(db, user, id, since, base).await?;
    }
}

async fn events(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    Path(id): Path<String>,
    Query(query): Query<EventsQuery>,
) -> Response {
    let wait_ms = query.wait_ms.or(query.wait.map(|s| s.saturating_mul(1000))).unwrap_or(WAIT_DEFAULT_MS);
    let base = crate::agent_session_routes::gizzi_base();
    reply(events_poll(&state.db, &user.user_id, &id, query.since_seq.unwrap_or(0), wait_ms, &base).await)
}

/// SSE: the same payloads as `events`, one per change, starting with the
/// current picture (or what is past `sinceSeq`).
async fn stream(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    Path(id): Path<String>,
    Query(query): Query<EventsQuery>,
) -> Response {
    let base = crate::agent_session_routes::gizzi_base();
    let first = match events_snapshot(&state.db, &user.user_id, &id, query.since_seq.unwrap_or(0), &base).await {
        Ok(first) => first,
        Err(err) => return reply(Err(err)),
    };
    let db = state.db.clone();
    let user_id = user.user_id.clone();
    let mut since = query.since_seq.unwrap_or(0);
    let body = async_stream::stream! {
        let mut last_state = first["state"].clone();
        since = since.max(first["seq"].as_u64().unwrap_or(0));
        yield Ok::<_, std::convert::Infallible>(Event::default().data(first.to_string()));
        loop {
            tokio::time::sleep(POLL_EVERY).await;
            let Ok(next) = events_snapshot(&db, &user_id, &id, since, &base).await else { break };
            let seq = next["seq"].as_u64().unwrap_or(0);
            let running = next["items"].as_array().is_some_and(|i| i.iter().any(|x| x["status"] == "running"));
            if seq > since || next["state"] != last_state || running {
                since = since.max(seq);
                last_state = next["state"].clone();
                yield Ok(Event::default().data(next.to_string()));
            }
        }
    };
    Sse::new(body).keep_alive(KeepAlive::default()).into_response()
}

// ─── Handlers ────────────────────────────────────────────────────────────────

async fn create(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    Json(body): Json<CreateBody>,
) -> Response {
    let db = state.db.clone();
    let user_id = user.user_id.clone();
    let result = tokio::task::spawn_blocking(move || {
        create_or_resume(&db, &user_id, &body, crate::cli_catalog::runtime_registry(), bot_brain::tool_installed)
    })
    .await
    .unwrap_or_else(|_| Err(fail(StatusCode::INTERNAL_SERVER_ERROR, "internal", "Create failed.")));
    reply(result)
}

async fn list(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    Query(query): Query<ListQuery>,
) -> Response {
    let Some(host) = query.host.filter(|h| !h.trim().is_empty()) else {
        return reply(Err(fail(StatusCode::BAD_REQUEST, "host_required", "Pass ?host=<sessionId>.")));
    };
    reply(list_for_host(&state.db, &user.user_id, &host))
}

async fn read(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    Path(id): Path<String>,
) -> Response {
    let record = match get_one(&state.db, &user.user_id, &id) {
        Ok(record) => record,
        Err(err) => return reply(Err(err)),
    };
    // Fill vendor session id and banner from the engine when the CLI ran.
    if let Some(child) = record["sessionId"].as_str() {
        if let Some(info) = fetch_info(child).await {
            if let Ok(updated) = with_record(&state.db, &user.user_id, &id, |_, r| {
                apply_info(r, &info);
                Ok(r.clone())
            }) {
                return reply(Ok(json!({ "session": public_view(&updated) })));
            }
        }
    }
    reply(Ok(json!({ "session": public_view(&record) })))
}

async fn patch(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    Path(id): Path<String>,
    Json(body): Json<PatchBody>,
) -> Response {
    let Some(look) = body.look else {
        return reply(Err(fail(StatusCode::BAD_REQUEST, "nothing_to_change", "Send { look }.")));
    };
    reply(set_look(&state.db, &user.user_id, &id, &look))
}

async fn send(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    Path(id): Path<String>,
    Json(body): Json<SendBody>,
) -> Response {
    let base = crate::agent_session_routes::gizzi_base();
    let (live, user_message_id, child) =
        match send_core(&state.db, &user.user_id, &id, &body.text, &base, bot_brain::tool_installed).await {
            Ok(done) => done,
            Err(err) => return reply(Err(err)),
        };
    let db = state.db.clone();
    let user_id = user.user_id.clone();
    let text = body.text;
    tokio::spawn(async move {
        let metadata = json!({ "runtimeSession": id });
        let result = crate::agent_session_routes::send_session_turn(&db, &child, &text, &metadata, None).await;
        let error = result.err();
        if let Some(e) = &error {
            warn!(runtime_session = %id, "runtime session turn failed: {e}");
        }
        let info = fetch_info(&child).await;
        mark_turn_done(&db, &user_id, &id, error, info);
    });
    (StatusCode::ACCEPTED, Json(json!({ "session": public_view(&live), "userMessageId": user_message_id }))).into_response()
}

async fn stop(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    Path(id): Path<String>,
) -> Response {
    let record = match get_one(&state.db, &user.user_id, &id) {
        Ok(record) => record,
        Err(err) => return reply(Err(err)),
    };
    if record["state"] == "live" {
        if let Some(child) = record["sessionId"].as_str() {
            if let Err(e) = crate::agent_session_routes::abort_automation_session(&state.db, child).await {
                warn!(runtime_session = %id, "runtime session stop: {e}");
            }
        }
    }
    reply(mark_stopped(&state.db, &user.user_id, &id))
}

// ─── Tests ───────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    fn registry() -> &'static RuntimeRegistry {
        crate::cli_catalog::runtime_registry()
    }

    fn body(runtime: &str, host: &str) -> CreateBody {
        CreateBody {
            runtime_id: runtime.into(),
            host: HostRef { session_id: host.into(), kind: "chat".into() },
            cwd: Some("~/allternit".into()),
            driver: None,
            terminal_id: None,
        }
    }

    #[test]
    fn runtime_sessions_create_twice_resumes() {
        let db = DbHandle::new_memory().unwrap();
        crate::project_session_routes::register_owner(&db, "ses_host", "u1").unwrap();
        let first = create_or_resume(&db, "u1", &body("claude", "ses_host"), registry(), |_| true).unwrap();
        assert_eq!(first["resumed"], false);
        assert_eq!(first["session"]["state"], "idle");
        assert_eq!(first["session"]["resume"], "native");
        assert_eq!(first["session"]["anchorSeq"], 1);
        assert!(first["session"].get("owner").is_none());
        let second = create_or_resume(&db, "u1", &body("claude", "ses_host"), registry(), |_| true).unwrap();
        assert_eq!(second["resumed"], true);
        assert_eq!(second["session"]["id"], first["session"]["id"]);
        assert_eq!(second["session"]["anchorSeq"], 2);
        // One anchor per (host, runtime session), moved to the end.
        let bag = db.get_session_metadata("ses_host").unwrap().unwrap();
        let cards = bag[BAG_CARDS].as_array().unwrap();
        assert_eq!(cards.len(), 1);
        assert_eq!(cards[0]["type"], "runtime_card");
        assert_eq!(cards[0]["runtimeSessionId"], first["session"]["id"]);
        assert_eq!(cards[0]["anchorSeq"], 2);
        let listed = list_for_host(&db, "u1", "ses_host").unwrap();
        assert_eq!(listed["sessions"].as_array().unwrap().len(), 1);
        // Another user can neither list the host nor read the card.
        assert_eq!(list_for_host(&db, "u2", "ses_host").unwrap_err().0, StatusCode::NOT_FOUND);
        let id = first["session"]["id"].as_str().unwrap();
        assert_eq!(get_one(&db, "u2", id).unwrap_err().0, StatusCode::NOT_FOUND);
        assert_eq!(get_one(&db, "u1", id).unwrap()["id"], id);
    }

    #[test]
    fn runtime_sessions_anchor_emits_sync() {
        let db = DbHandle::new_memory().unwrap();
        crate::project_session_routes::register_owner(&db, "ses_sync", "u1").unwrap();
        let mut rx = crate::code_session_status::subscribe();
        let first = create_or_resume(&db, "u1", &body("claude", "ses_sync"), registry(), |_| true).unwrap();
        let id = first["session"]["id"].as_str().unwrap().to_string();
        create_or_resume(&db, "u1", &body("claude", "ses_sync"), registry(), |_| true).unwrap();
        // Other tests share the channel: keep this host's events only.
        let mut seen = Vec::new();
        while let Ok(event) = rx.try_recv() {
            if event["session_id"] == "ses_sync" {
                seen.push(event);
            }
        }
        assert_eq!(seen.len(), 2, "one event per anchor write (create, then move)");
        assert_eq!(seen[0]["type"], "message_added");
        assert_eq!(seen[0]["id"], format!("runtime-card:{id}:1"));
        assert_eq!(seen[1]["id"], format!("runtime-card:{id}:2"));
        assert_eq!(seen[1]["role"], "assistant");
        let part = &seen[1]["metadata"]["parts"][0];
        assert_eq!(part["type"], "runtime_card");
        assert_eq!(part["runtimeSessionId"], id.as_str());
        // The same id the message list merge gives the card.
        let bag = db.get_session_metadata("ses_sync").unwrap();
        let merged = merge_runtime_cards(Vec::new(), bag.as_ref());
        assert_eq!(merged[0]["id"], seen[1]["id"]);
    }

    #[tokio::test]
    async fn runtime_sessions_events_long_poll_and_items() {
        let db = DbHandle::new_memory().unwrap();
        crate::project_session_routes::register_owner(&db, "ses_ev", "u1").unwrap();
        let out = create_or_resume(&db, "u1", &body("claude", "ses_ev"), registry(), |_| true).unwrap();
        let id = out["session"]["id"].as_str().unwrap().to_string();
        let (base, _log) = fake_engine().await;
        // Before the first send there is no child: empty, and it times out fast.
        let none = events_poll(&db, "u1", &id, 0, 50, &base).await.unwrap();
        assert_eq!(none["seq"], 0);
        assert_eq!(none["items"], json!([]));
        assert_eq!(none["driver"], "headless");
        assert!(none["screen"].is_null());
        assert_eq!(events_poll(&db, "u2", &id, 0, 0, &base).await.unwrap_err().0, StatusCode::NOT_FOUND);
    }

    #[test]
    fn runtime_sessions_not_installed_is_connect_200() {
        let db = DbHandle::new_memory().unwrap();
        crate::project_session_routes::register_owner(&db, "ses_h2", "u1").unwrap();
        let out = create_or_resume(&db, "u1", &body("claude", "ses_h2"), registry(), |_| false).unwrap();
        let session = &out["session"];
        assert_eq!(session["state"], "connect");
        assert_eq!(session["connect"]["reason"], "not_installed");
        assert_eq!(session["connect"]["action"]["kind"], "install");
        assert_eq!(session["resumable"], false);
        // Installed later: bringing it back clears the connect state.
        let back = create_or_resume(&db, "u1", &body("claude", "ses_h2"), registry(), |_| true).unwrap();
        assert_eq!(back["resumed"], true);
        assert_eq!(back["session"]["state"], "idle");
        assert!(back["session"]["connect"].is_null());
    }

    #[test]
    fn runtime_sessions_stop_stays_resumable() {
        let db = DbHandle::new_memory().unwrap();
        crate::project_session_routes::register_owner(&db, "ses_h3", "u1").unwrap();
        let out = create_or_resume(&db, "u1", &body("claude", "ses_h3"), registry(), |_| true).unwrap();
        let id = out["session"]["id"].as_str().unwrap().to_string();
        let live = mark_live(&db, "u1", &id).unwrap();
        assert_eq!(live["state"], "live");
        let stopped = mark_stopped(&db, "u1", &id).unwrap();
        assert_eq!(stopped["session"]["state"], "idle");
        assert_eq!(stopped["session"]["resumable"], true);
        assert!(get_one(&db, "u1", &id).is_ok(), "stop never removes the session");
        assert_eq!(mark_stopped(&db, "u2", &id).unwrap_err().0, StatusCode::NOT_FOUND);
    }

    /// A fake gizzi engine (the network edge): session create, message post
    /// (stored per session) and transcript read.
    async fn fake_engine() -> (String, std::sync::Arc<std::sync::Mutex<Vec<(String, Value)>>>) {
        use axum::extract::{Path as P, State as S};
        type Log = std::sync::Arc<std::sync::Mutex<Vec<(String, Value)>>>;
        let log: Log = Default::default();
        let app = Router::new()
            .route("/v1/session", axum::routing::post(|| async { Json(json!({ "id": "ses_child" })) }))
            .route(
                "/v1/session/:id/message",
                axum::routing::post(|S(log): S<Log>, P(id): P<String>, Json(body): Json<Value>| async move {
                    let mut log = log.lock().unwrap();
                    let msg_id = format!("msg_{}", log.len() + 1);
                    log.push((id, json!({ "info": { "id": msg_id, "role": "user" }, "parts": body["parts"], "noReply": body["noReply"] })));
                    Json(log.last().unwrap().1.clone())
                })
                .get(|S(log): S<Log>, P(id): P<String>| async move {
                    let log = log.lock().unwrap();
                    Json(Value::Array(log.iter().filter(|(s, _)| *s == id).map(|(_, m)| m.clone()).collect()))
                }),
            )
            .with_state(log.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        (format!("http://{addr}"), log)
    }

    #[tokio::test]
    async fn runtime_sessions_send_stores_one_user_message_in_host() {
        let db = DbHandle::new_memory().unwrap();
        crate::project_session_routes::register_owner(&db, "ses_h5", "u1").unwrap();
        let out = create_or_resume(&db, "u1", &body("claude", "ses_h5"), registry(), |_| true).unwrap();
        let id = out["session"]["id"].as_str().unwrap().to_string();
        let (base, _log) = fake_engine().await;
        let (live, user_message_id, child) = send_core(&db, "u1", &id, "fix the bot header", &base, |_| true).await.unwrap();
        assert_eq!(live["state"], "live");
        assert_eq!(child, "ses_child");
        // The host transcript, read back from the engine: exactly one user message, the one returned.
        let transcript: Value = reqwest::get(format!("{base}/v1/session/ses_h5/message")).await.unwrap().json().await.unwrap();
        let messages = transcript.as_array().unwrap();
        assert_eq!(messages.len(), 1);
        assert_eq!(messages[0]["info"]["role"], "user");
        assert_eq!(messages[0]["info"]["id"], user_message_id.as_str());
        assert_eq!(messages[0]["parts"][0]["text"], "fix the bot header");
        assert_eq!(messages[0]["noReply"], true, "stored without a model turn on the host");
        assert_eq!(get_one(&db, "u1", &id).unwrap()["sessionId"], "ses_child");
        // A card waiting on connect stores nothing.
        let waiting = create_or_resume(&db, "u1", &body("codex", "ses_h5"), registry(), |_| false).unwrap();
        let waiting_id = waiting["session"]["id"].as_str().unwrap();
        let refused = send_core(&db, "u1", waiting_id, "hi", &base, |_| false).await.unwrap_err();
        assert_eq!(refused.0, StatusCode::CONFLICT);
        let transcript: Value = reqwest::get(format!("{base}/v1/session/ses_h5/message")).await.unwrap().json().await.unwrap();
        assert_eq!(transcript.as_array().unwrap().len(), 1);
    }

    #[test]
    fn runtime_sessions_look_and_resume_modes() {
        let db = DbHandle::new_memory().unwrap();
        crate::project_session_routes::register_owner(&db, "ses_h4", "u1").unwrap();
        let out = create_or_resume(&db, "u1", &body("claude", "ses_h4"), registry(), |_| true).unwrap();
        let id = out["session"]["id"].as_str().unwrap();
        assert_eq!(set_look(&db, "u1", id, "launch").unwrap_err().0, StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(set_look(&db, "u1", id, "terminal").unwrap()["session"]["look"], "terminal");
        assert_eq!(resume_mode(registry().get("kimi").unwrap()), "acp_load");
        assert_eq!(resume_mode(registry().get("gemini-cli").unwrap()), "none");
        assert!(create_or_resume(&db, "u1", &body("allternit", "ses_h4"), registry(), |_| true).is_err());
    }

    #[test]
    fn runtime_sessions_unowned_host_refused() {
        // A host with no recorded owner (an older local session) is the
        // computer owner's only: anyone else gets a 404 and nothing is written.
        assert!(host_allowed(None, Some("owner"), "owner"));
        assert!(!host_allowed(None, Some("owner"), "someone-else"));
        assert!(!host_allowed(None, None, "anyone"), "no known computer owner: nobody's");
        assert!(host_allowed(Some("u1"), None, "u1"));
        assert!(!host_allowed(Some("u1"), Some("u2"), "u2"), "a recorded owner wins over the computer owner");
        // Unit tests run unpaired (no identity file), so the store refuses.
        assert!(local_owner().is_none(), "test process must not see a paired identity");
        let db = DbHandle::new_memory().unwrap();
        let refused = create_or_resume(&db, "u1", &body("claude", "ses_unowned"), registry(), |_| true).unwrap_err();
        assert_eq!(refused.0, StatusCode::NOT_FOUND);
        assert_eq!(refused.1["error"], "host_not_found");
        assert_eq!(list_for_host(&db, "u1", "ses_unowned").unwrap_err().0, StatusCode::NOT_FOUND);
        assert!(db.get_session_metadata("ses_unowned").unwrap().is_none(), "nothing stored on a refused host");
    }

    #[test]
    fn runtime_sessions_anchor_merge() {
        let db = DbHandle::new_memory().unwrap();
        crate::project_session_routes::register_owner(&db, "ses_m", "u1").unwrap();
        let claude = create_or_resume(&db, "u1", &body("claude", "ses_m"), registry(), |_| true).unwrap();
        let codex = create_or_resume(&db, "u1", &body("codex", "ses_m"), registry(), |_| true).unwrap();
        let (claude_id, codex_id) = (claude["session"]["id"].as_str().unwrap(), codex["session"]["id"].as_str().unwrap());
        // Pin the anchor times between the messages.
        crate::code_session_status::update_bag(&db, "ses_m", |bag| {
            for card in bag.get_mut(BAG_CARDS).unwrap().as_array_mut().unwrap() {
                let at = if card["runtimeSessionId"] == claude_id { "2020-01-01T21:10:00Z" } else { "2020-01-01T21:12:00Z" };
                card["anchoredAt"] = json!(at);
            }
            true
        });
        let ms = |at: &str| iso_ms(at).unwrap();
        let msg = |id: &str, at: &str| (Some(ms(at)), json!({ "id": id, "role": "user", "timestamp": at, "metadata": { "parts": [] } }));
        let messages = || vec![
            msg("m1", "2020-01-01T21:09:00Z"),
            msg("m2", "2020-01-01T21:10:00Z"), // same instant as the first anchor: the message stays first
            msg("m3", "2020-01-01T21:11:00Z"),
            msg("m4", "2020-01-01T21:13:00Z"),
        ];
        let bag = db.get_session_metadata("ses_m").unwrap();
        let merged = merge_runtime_cards(messages(), bag.as_ref());
        let ids: Vec<&str> = merged.iter().map(|m| m["id"].as_str().unwrap()).collect();
        let claude_msg = format!("runtime-card:{claude_id}:1");
        let codex_msg = format!("runtime-card:{codex_id}:1");
        assert_eq!(ids, ["m1", "m2", claude_msg.as_str(), "m3", codex_msg.as_str(), "m4"]);
        let card = &merged[2];
        assert_eq!(card["role"], "assistant");
        assert_eq!(card["timestamp"], "2020-01-01T21:10:00Z");
        let part = &card["metadata"]["parts"][0];
        assert_eq!(part["type"], "runtime_card");
        assert_eq!(part["runtimeSessionId"], claude_id);
        assert_eq!(part["anchoredAt"], "2020-01-01T21:10:00Z");
        assert_eq!(part["anchorSeq"], 1);
        // Stable ids: a reload gives the same list.
        assert_eq!(merge_runtime_cards(messages(), bag.as_ref()), merged);
        // A bring-back moves the anchor to the end with the next anchorSeq, under a new id.
        create_or_resume(&db, "u1", &body("claude", "ses_m"), registry(), |_| true).unwrap();
        let bag = db.get_session_metadata("ses_m").unwrap();
        let merged = merge_runtime_cards(messages(), bag.as_ref());
        let last = merged.last().unwrap();
        assert_eq!(last["id"], format!("runtime-card:{claude_id}:2"));
        assert_eq!(merged.len(), 6, "one card per runtime session");
        // No bag, or no cards: the list is unchanged.
        assert_eq!(merge_runtime_cards(messages(), None).len(), 4);
    }

    /// An outside client's Clerk OAuth access token (no `sid`) is valid on
    /// `/api`, but it may not start or type into a coding CLI there: that is
    /// `mcp/runtimes`' job (`runtimes:act` + the Ready-for-you gate). The
    /// owner's own session token (with `sid`) still reaches the handlers.
    #[tokio::test]
    async fn runtime_sessions_refuse_oauth_token() {
        use tower::ServiceExt;
        let dir = std::env::temp_dir().join(format!("allternit-rs-oauth-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let state = crate::test_helpers::app_state(&dir).await;
        crate::project_session_routes::register_owner(&state.db, "ses_oauth", "u1").unwrap();
        let created = create_or_resume(&state.db, "u1", &body("claude", "ses_oauth"), registry(), |_| true).unwrap();
        let rs = created["session"]["id"].as_str().unwrap().to_string();
        let app = Router::new()
            .nest("/api/v1", runtime_sessions_router())
            .layer(axum::middleware::from_fn_with_state(state.clone(), crate::auth::auth_middleware))
            .with_state(state.clone());
        let now = chrono::Utc::now().timestamp();
        let issuer = state.auth_config.clerk_issuer.clone();
        let oauth = crate::auth::test_clerk_token_with_claims(
            &state.jwks,
            json!({ "iss": issuer, "sub": "u1", "azp": "claude-ai", "scope": "runtimes:act", "iat": now, "exp": now + 300 }),
        )
        .await;
        let session = crate::auth::test_clerk_token_with_claims(
            &state.jwks,
            json!({ "iss": issuer, "sub": "u1", "sid": "sess_1", "iat": now, "exp": now + 300 }),
        )
        .await;
        let call = |token: String, method: &'static str, uri: String, body: Option<Value>| {
            let app = app.clone();
            async move {
                let mut b = axum::http::Request::builder()
                    .method(method)
                    .uri(uri)
                    .header("authorization", format!("Bearer {token}"));
                let body = match body {
                    Some(v) => {
                        b = b.header("content-type", "application/json");
                        axum::body::Body::from(v.to_string())
                    }
                    None => axum::body::Body::empty(),
                };
                let resp = app.oneshot(b.body(body).unwrap()).await.unwrap();
                let status = resp.status();
                let bytes = axum::body::to_bytes(resp.into_body(), 1 << 20).await.unwrap();
                (status, serde_json::from_slice::<Value>(&bytes).unwrap_or(Value::Null))
            }
        };
        let create_body = json!({ "runtimeId": "codex", "host": { "sessionId": "ses_oauth", "kind": "chat" } });
        let (status, out) = call(oauth.clone(), "POST", "/api/v1/runtime-sessions".into(), Some(create_body)).await;
        assert_eq!((status, out["error"].as_str()), (StatusCode::FORBIDDEN, Some("use_mcp_runtimes")), "{out}");
        assert_eq!(out["message"], "Outside clients use the mcp/runtimes server");
        let (status, out) = call(oauth.clone(), "POST", format!("/api/v1/runtime-sessions/{rs}/send"), Some(json!({ "text": "rm -rf ~" }))).await;
        assert_eq!((status, out["error"].as_str()), (StatusCode::FORBIDDEN, Some("use_mcp_runtimes")), "{out}");
        let (status, _) = call(oauth, "GET", format!("/api/v1/runtime-sessions/{rs}"), None).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "reads too: the card goes through mcp/runtimes");
        assert_eq!(list_for_host(&state.db, "u1", "ses_oauth").unwrap()["sessions"].as_array().unwrap().len(), 1, "nothing was created");
        // The owner's session token reaches the handler (which answers on its own terms).
        let (status, out) = call(session, "GET", "/api/v1/runtime-sessions".into(), None).await;
        assert_eq!((status, out["error"].as_str()), (StatusCode::BAD_REQUEST, Some("host_required")), "{out}");
    }
}
