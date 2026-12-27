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
//! * **Seq.** The events envelope `seq` counts items AND state changes:
//!   `seq = itemsSeen + seqMarks.len()`. A change of `state`, `driver`,
//!   `terminalId`, `connect`, `pause`, `block` or `window.available` (any
//!   `with_record` write) adds a mark at the
//!   item count seen so far, so a stop, a turn ending or an attach/detach
//!   moves `seq` with no new item, and waiting polls and streams wake at once
//!   (`wake`). Item `i` (1-based, in the merged list) has seq
//!   `i + (marks below i)`: an item never changes seq once sent, and every
//!   later item or change numbers above the last envelope.
//! * **Terminal driver (step 13).** `POST …/terminal` starts the runtime's CLI
//!   in a new Allternit terminal (catalog `terminal.argv`, or
//!   `terminal.resume` with the vendor session id when known) and sets
//!   `driver: terminal` + `terminalId`; create with `driver: terminal` and a
//!   `terminalId` types the same command into that existing terminal instead.
//!   While attached, `send` types into the PTY (text, then Enter), `stop`
//!   sends Ctrl-C, and events carry `screen`: the pane's visible rows as plain
//!   text (ANSI stripped, `styled: false`, `cursor: null`; the engine's text
//!   read has neither). `DELETE …/terminal` saves the last screen as one
//!   `terminal_excerpt` item (risk 4: turns typed in the terminal live in the
//!   vendor's session file, not this transcript), closes a terminal this API
//!   started (a bound terminal is the user's and stays open), and leaves the
//!   session `idle` and resumable.
//! * **Gateway driver (vendor bot cards, step 6).** A catalog runtime with
//!   `adapter.kind: "gateway"` (Grok Bot, ChatGPT dots, Claude Duet, Muse)
//!   gets `driver: "gateway"`: the record adds `gateway`, `window`, `avatar`,
//!   `pause` and `block` (CONTRACT-vendor-bot-cards.md 4b), send and stop run
//!   the vendor turn through `gateway_runner`, and `POST …/connect` and
//!   `GET …/window` + `POST …/window/input` (4c) drive sign-in, agent pick and the Live window.
//!   `POST …/approvals/:approvalId/respond` answers an approval on the card's
//!   thread, a person only (D5: OAuth clients, API keys and bots get 403
//!   `human_only`).
//!   All of it lives in `runtime_session_gateway`; this file only branches.

use axum::extract::{ConnectInfo, Extension, Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use allternit_terminal_service::{agent_request, TerminalService};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{json, Map, Value};
use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::{Arc, OnceLock};
use tokio::sync::Notify;
use tracing::warn;

use crate::auth::AuthUser;
use crate::bot_brain::{self, RUNTIME_NOT_INSTALLED};
use crate::cli_catalog::{RuntimeEntry, RuntimeRegistry};
use crate::db::DbHandle;
use crate::gateway_vendor_host::{Auth, HttpCloudRelay};
use crate::runtime_session_gateway as gateway;
use crate::AppState;

/// Host bag key: `{ "<rs id>": record }`.
pub const BAG_SESSIONS: &str = "runtimeSessions";
/// Host bag key: the persisted `runtime_card` anchor parts.
pub const BAG_CARDS: &str = "runtimeCards";
/// Keys a client metadata write may never set (server-owned).
pub const SERVER_OWNED_BAG_KEYS: [&str; 3] = [BAG_SESSIONS, BAG_CARDS, gateway::BAG_LINKS];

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
        .route("/runtime-sessions/:id/terminal", post(attach).delete(detach))
        .route("/runtime-sessions/:id/connect", post(connect))
        .route("/runtime-sessions/:id/window", get(window_frame))
        .route("/runtime-sessions/:id/window/input", post(window_input))
        .route("/runtime-sessions/:id/approvals/:approval_id/respond", post(respond))
        .route("/runtime-sessions/:id/allows", get(gateway::allows_list_route))
        .route("/runtime-sessions/:id/allows/:allow_id", axum::routing::delete(gateway::allows_revoke_route))
        .route_layer(axum::middleware::from_fn(refuse_outside_clients))
}

/// `…/approvals/:approvalId/respond`: answered by a person only (D5).
fn is_respond_path(path: &str) -> bool {
    (path.ends_with("/respond") && path.contains("/approvals/")) || path.contains("/allows")
}

/// Outside MCP clients reach runtime sessions only through `mcp/runtimes`
/// (`runtimes:act` scope, Ready-for-you approval for a start). Their Clerk
/// OAuth access token is valid on `/api` too, so these routes refuse a
/// request `auth_middleware` marked as one. `mcp_runtimes` calls this router
/// in-process with a fresh request that carries no such mark. An approval
/// answer is refused as `human_only`: no outside client answers one, through
/// `mcp/runtimes` either.
async fn refuse_outside_clients(request: axum::extract::Request, next: axum::middleware::Next) -> Response {
    if let Some(token) = request.extensions().get::<crate::auth::OAuthAccessToken>() {
        if is_respond_path(request.uri().path()) {
            return crate::auth::oauth_client_refused(token, gateway::HUMAN_ONLY, gateway::HUMAN_ONLY_MESSAGE);
        }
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
    /// `"terminal"`: open the CLI in a terminal right away: `terminalId`
    /// binds an existing terminal (the Code terminal "/" list), none starts
    /// a new one (attach).
    #[serde(default)]
    pub driver: Option<String>,
    #[serde(default)]
    pub terminal_id: Option<String>,
    /// Gateway runtimes only (contract 4c): the account, agent and browser lane to use.
    #[serde(default)]
    pub gateway: Option<gateway::GatewayBody>,
}

#[derive(Debug, Deserialize)]
pub struct ListQuery {
    pub host: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct PatchBody {
    #[serde(default)]
    pub look: Option<String>,
    /// Gateway cards: `official` | `fighter` | `<packId>/<spriteId>` (contract 4c).
    #[serde(default)]
    pub avatar: Option<String>,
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
    /// The `screen.revision` the client draws: a different one answers at once.
    #[serde(default)]
    pub screen_rev: Option<u64>,
}

#[derive(Debug, Default, Deserialize)]
pub struct AttachBody {
    #[serde(default)]
    pub cols: Option<u16>,
    #[serde(default)]
    pub rows: Option<u16>,
}

#[derive(Debug, Deserialize)]
pub struct SendBody {
    pub text: String,
}

pub type Failure = (StatusCode, Value);

pub(crate) fn fail(status: StatusCode, code: &str, message: &str) -> Failure {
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
    if let Some(kind) = entry.connect.as_ref().and_then(|c| c.get("kind")).and_then(Value::as_str) {
        return kind.to_string();
    }
    match entry.adapter.kind.as_str() {
        "unsupported" => "launch".into(),
        "native" => "none".into(),
        other => other.into(),
    }
}

fn launch_url(entry: &RuntimeEntry) -> Option<String> {
    let launch = entry.connect.as_ref()?.get("launch")?.as_object()?;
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
            .connect
            .as_ref()
            .and_then(|c| c.get("note"))
            .and_then(Value::as_str)
            .map(str::to_string)
            .unwrap_or_else(|| format!("{} runs in its own app. Open it there.", entry.name));
        let mut block = connect_block("launch_only", message, "launch", launch_url(entry));
        if let Some(preview) = entry.connect.as_ref().and_then(|c| c.get("preview")) {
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
    let mut record = base_record(owner, entry, body, connect, now);
    if gateway::is_gateway(entry) {
        gateway::decorate_new(&mut record, entry, body.gateway.as_ref());
    }
    record
}

fn base_record(owner: &str, entry: &RuntimeEntry, body: &CreateBody, connect: Option<Value>, now: &str) -> Value {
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
        // A terminal driver is set by attach/bind once the terminal runs.
        "driver": "headless",
        "terminalId": null,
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
        for key in INTERNAL_KEYS.iter().chain(gateway::HIDDEN_KEYS.iter()) {
            o.remove(*key);
        }
    }
    out
}

/// Record keys kept server-side (never sent to clients). The gateway driver's
/// own hidden keys (`runtime_session_gateway::HIDDEN_KEYS`) are removed too.
const INTERNAL_KEYS: [&str; 10] = [
    "owner",
    "lastError",
    "itemsSeen",
    "childSeen",
    "seqMarks",
    "excerpts",
    "terminalOwned",
    "terminalSize",
    "bindingToken",
    "laneHandle",
];

/// Fields (JSON pointers) whose change a waiting events read must see.
const WATCHED: [&str; 7] = ["/state", "/driver", "/terminalId", "/connect", "/pause", "/block", "/window/available"];

fn seq_of(record: &Value) -> u64 {
    record["itemsSeen"].as_u64().unwrap_or(0) + record["seqMarks"].as_array().map_or(0, |m| m.len() as u64)
}

/// Keep `seq` = items seen + state changes (module doc, "Seq"). A change of
/// a watched field since `before` adds a mark at the item count seen so far.
/// Returns whether `seq` moved (waiting reads must wake).
fn settle_seq(before: &Value, record: &mut Value) -> bool {
    if WATCHED.iter().any(|p| before.pointer(p) != record.pointer(p)) {
        let seen = record["itemsSeen"].as_u64().unwrap_or(0);
        if !record["seqMarks"].is_array() {
            record["seqMarks"] = json!([]);
        }
        record["seqMarks"].as_array_mut().expect("array").push(json!(seen));
    }
    let seq = seq_of(record);
    let moved = record["seq"].as_u64() != Some(seq);
    record["seq"] = json!(seq);
    moved
}

/// The items of the card: the child transcript's items with the saved
/// terminal excerpts in place (each after the child items seen when it was
/// saved), numbered by the session seq (module doc, "Seq"). Empty when the
/// engine returned fewer child items than were already seen (a failed read):
/// numbering a short list would hand out wrong seqs.
fn merged_items(child: Vec<Value>, record: &Value) -> Vec<Value> {
    if (child.len() as u64) < record["childSeen"].as_u64().unwrap_or(0) {
        return Vec::new();
    }
    let excerpts = record["excerpts"].as_array().cloned().unwrap_or_default();
    let mut excerpts = excerpts.into_iter().peekable();
    let mut out = Vec::new();
    for (i, item) in child.into_iter().enumerate() {
        while let Some(e) = excerpts.next_if(|e| e["afterChild"].as_u64().unwrap_or(0) <= i as u64) {
            out.push(e["item"].clone());
        }
        out.push(item);
    }
    out.extend(excerpts.map(|e| e["item"].clone()));
    let marks: Vec<u64> = record["seqMarks"]
        .as_array()
        .map(|m| m.iter().filter_map(Value::as_u64).collect())
        .unwrap_or_default();
    for (i, item) in out.iter_mut().enumerate() {
        let position = i as u64 + 1;
        item["seq"] = json!(position + marks.iter().filter(|m| **m < position).count() as u64);
    }
    out
}

/// Wakes events polls and streams waiting on runtime session `id`.
fn waker(id: &str) -> Arc<Notify> {
    static WAKERS: OnceLock<std::sync::Mutex<HashMap<String, Arc<Notify>>>> = OnceLock::new();
    let mut map = WAKERS.get_or_init(Default::default).lock().unwrap_or_else(|p| p.into_inner());
    map.entry(id.to_string()).or_default().clone()
}

fn wake(id: &str) {
    waker(id).notify_waiters();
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
pub(crate) fn with_record<T>(
    db: &DbHandle,
    user: &str,
    id: &str,
    f: impl FnOnce(&mut Map<String, Value>, &mut Value) -> Result<T, Failure>,
) -> Result<T, Failure> {
    with_record_final(db, user, id, f).map(|(out, _)| out)
}

/// `with_record`, plus the record as stored: `seq` settled after `f`, so a
/// reply built from it carries the new seq.
pub(crate) fn with_record_final<T>(
    db: &DbHandle,
    user: &str,
    id: &str,
    f: impl FnOnce(&mut Map<String, Value>, &mut Value) -> Result<T, Failure>,
) -> Result<(T, Value), Failure> {
    let not_found = || fail(StatusCode::NOT_FOUND, "runtime_session_not_found", "No such runtime session.");
    let host = host_of(db, id).ok_or_else(not_found)?;
    let mut out: Option<Result<(T, Value), Failure>> = None;
    let mut moved = false;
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
        moved = result.is_ok() && settle_seq(&before, &mut record);
        let changed = result.is_ok() && record != before;
        if changed {
            put_record(bag, &record);
        }
        out = Some(result.map(|value| (value, record)));
        changed
    });
    if moved {
        wake(id);
    }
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
    // A gateway card's connect state comes from its account (read here, outside the bag lock).
    let facts = gateway::is_gateway(entry).then(|| {
        let asked = body.gateway.as_ref();
        gateway::lookup_account(
            db,
            user,
            &gateway::adapter_of(entry, asked),
            asked.and_then(|g| g.account_binding_id.as_deref()),
            asked.and_then(|g| g.external_agent_id.as_deref()),
        )
    });
    let connect = if facts.is_some() { None } else { connect_state(entry, registry, installed) };
    let stamp = chrono::Utc::now();
    let now = now_iso();
    let mut out: Option<Value> = None;
    let mut anchored: Option<(String, u64)> = None;
    let mut moved: Option<String> = None;
    crate::code_session_status::update_bag(db, &body.host.session_id, |bag| {
        let existing = sessions_of(bag)
            .into_iter()
            .filter(|r| r["runtimeId"] == entry.id.as_str() && r["owner"].as_str() == Some(user))
            .filter(|r| r["host"]["sessionId"].as_str() == Some(body.host.session_id.as_str()))
            .max_by(|a, b| a["lastActiveAt"].as_str().cmp(&b["lastActiveAt"].as_str()));
        let (mut record, resumed, before) = match existing {
            Some(mut record) if facts.is_some() => {
                let before = record.clone();
                // Bring back: the account is checked again (signed in since?).
                if let Some(facts) = &facts {
                    gateway::evaluate(&mut record, facts, stamp);
                }
                record["lastActiveAt"] = json!(now);
                (record, true, before)
            }
            Some(mut record) => {
                let before = record.clone();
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
                (record, true, before)
            }
            None => {
                let mut record = new_record(user, entry, body, connect.clone(), &now);
                if let Some(facts) = &facts {
                    gateway::evaluate(&mut record, facts, stamp);
                }
                (record.clone(), false, record)
            }
        };
        anchor(bag, &mut record, &now);
        if settle_seq(&before, &mut record) {
            moved = record["id"].as_str().map(str::to_string);
        }
        put_record(bag, &record);
        anchored = Some((record["id"].as_str().unwrap_or_default().to_string(), record["anchorSeq"].as_u64().unwrap_or(0)));
        out = Some(json!({ "session": public_view(&record), "resumed": resumed }));
        true
    });
    if let Some((rs_id, seq)) = anchored {
        emit_anchor_sync(&body.host.session_id, &rs_id, &now, seq);
    }
    if let Some(rs_id) = moved {
        wake(&rs_id);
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
    with_record_final(db, user, id, |_, record| {
        let allowed = record["looks"].as_array().is_some_and(|l| l.iter().any(|v| v == look));
        if !allowed {
            return Err(fail(StatusCode::UNPROCESSABLE_ENTITY, "look_not_available", "This runtime has no such look."));
        }
        record["look"] = json!(look);
        Ok(())
    })
    .map(|(_, record)| json!({ "session": public_view(&record) }))
}

/// Stop: the turn ends, the session goes idle and stays resumable.
pub(crate) fn mark_stopped(db: &DbHandle, user: &str, id: &str) -> Result<Value, Failure> {
    with_record_final(db, user, id, |_, record| {
        if record["state"] != "connect" {
            record["state"] = json!("idle");
        }
        record["resumable"] = json!(true);
        record["lastActiveAt"] = json!(now_iso());
        Ok(())
    })
    .map(|(_, record)| json!({ "session": public_view(&record) }))
}

/// Mark a turn started (state live). Fails while the card needs connecting.
fn mark_live(db: &DbHandle, user: &str, id: &str) -> Result<Value, Failure> {
    with_record_final(db, user, id, |_, record| {
        if record["state"] == "connect" {
            return Err((
                StatusCode::CONFLICT,
                json!({ "error": "runtime_needs_connect", "message": record["connect"]["message"], "session": public_view(record) }),
            ));
        }
        record["state"] = json!("live");
        record["resumable"] = json!(true);
        record["lastActiveAt"] = json!(now_iso());
        Ok(())
    })
    .map(|(_, record)| record)
}

/// A finished turn: back to idle (unless stop already did), error kept
/// server-side, vendor info filled when known.
fn mark_turn_done(db: &DbHandle, user: &str, id: &str, error: Option<String>, info: Option<Value>) {
    let _ = with_record(db, user, id, |_, record| {
        if record["state"] == "live" {
            record["state"] = json!("idle");
        }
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
pub(crate) async fn store_host_message(base: &str, host: &str, text: &str, rs_id: &str) -> Result<String, Failure> {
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

/// `send` up to the turn. Attached to a terminal: the text is typed into it
/// (then Enter) and stored in the host transcript. Otherwise: the child
/// session, the host user message, state live. Returns (record,
/// userMessageId, the child session id for a headless turn; `None` when the
/// text went to the terminal).
pub(crate) async fn send_core(
    db: &DbHandle,
    terms: &TerminalService,
    user: &str,
    id: &str,
    text: &str,
    base: &str,
    installed: impl Fn(&str) -> bool,
) -> Result<(Value, String, Option<String>), Failure> {
    if text.trim().is_empty() {
        return Err(fail(StatusCode::BAD_REQUEST, "empty_text", "Nothing to send."));
    }
    let record = get_one(db, user, id)?;
    if record["state"] == "connect" {
        return Err(needs_connect(&record));
    }
    let host = record["host"]["sessionId"].as_str().unwrap_or_default().to_string();
    if let Some(tid) = attached(&record).map(str::to_string) {
        if let Err(err) = type_line(terms, &tid, text).await {
            if err.1["error"] == "terminal_gone" {
                let _ = unbind(db, user, id, &tid, None);
            }
            return Err(err);
        }
        let user_message_id = store_host_message(base, &host, text, id).await?;
        let (_, touched) = with_record_final(db, user, id, |_, r| {
            r["lastActiveAt"] = json!(now_iso());
            Ok(())
        })?;
        return Ok((touched, user_message_id, None));
    }
    let child = ensure_child(db, user, &record, base, installed).await?;
    let user_message_id = store_host_message(base, &host, text, id).await?;
    let live = mark_live(db, user, id)?;
    Ok((live, user_message_id, Some(child)))
}

fn needs_connect(record: &Value) -> Failure {
    (
        StatusCode::CONFLICT,
        json!({ "error": "runtime_needs_connect", "message": record["connect"]["message"], "session": public_view(record) }),
    )
}

// ─── Terminal driver (step 13) ───────────────────────────────────────────────

const DEFAULT_COLS: u16 = 100;
const DEFAULT_ROWS: u16 = 30;
/// Rows read from a terminal whose size this API did not set (a bound one):
/// the engine returns at most its visible rows.
const UNKNOWN_SIZE_ROWS: u16 = 120;

/// The terminal the session is attached to, if any.
fn attached(record: &Value) -> Option<&str> {
    if record["driver"] == "terminal" {
        record["terminalId"].as_str()
    } else {
        None
    }
}

/// The command that opens this runtime's CLI: catalog `terminal.resume` with
/// the vendor session id filled in (`{id}`) when one is known and the runtime
/// can resume, else catalog `terminal.argv`, else the catalog tool's binary
/// (plus the known resume argument for Claude Code and Codex, for a catalog
/// without the `terminal` block).
pub(crate) fn terminal_argv(entry: &RuntimeEntry, vendor_session: Option<&str>) -> Option<Vec<String>> {
    // `terminal` is a typed catalog field (`RuntimeEntry::terminal`), not in `extra`.
    let block = entry.terminal.as_ref();
    let list = |key: &str| -> Option<Vec<String>> {
        let items: Vec<String> = match key {
            "resume" => block?.resume.clone()?,
            _ => block?.argv.clone(),
        };
        (!items.is_empty()).then_some(items)
    };
    let vendor = vendor_session.filter(|v| !v.is_empty() && resume_mode(entry) != "none");
    if let Some(id) = vendor {
        if let Some(resume) = list("resume") {
            return Some(resume.into_iter().map(|a| a.replace("{id}", id)).collect());
        }
    }
    if let Some(argv) = list("argv") {
        return Some(argv);
    }
    let mut argv = vec![crate::cli_catalog::find(entry.tool.as_deref()?)?.bin.to_string()];
    let resume_arg = match entry.id.as_str() {
        "claude" => Some("--resume"),
        "codex" => Some("resume"),
        _ => None,
    };
    if let (Some(arg), Some(id)) = (resume_arg, vendor) {
        argv.push(arg.to_string());
        argv.push(id.to_string());
    }
    Some(argv)
}

/// One shell line for `argv` (POSIX single quotes where needed), typed into
/// a terminal the user already has open.
fn shell_line(argv: &[String]) -> String {
    argv.iter()
        .map(|a| {
            let plain = !a.is_empty() && a.chars().all(|c| c.is_ascii_alphanumeric() || "-_./=:@%+,".contains(c));
            if plain {
                a.clone()
            } else {
                format!("'{}'", a.replace('\'', r"'\''"))
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Where the CLI runs: the card's folder when it is a real path (`~/` is
/// expanded), else the home folder.
fn terminal_cwd(record: &Value) -> String {
    let home = dirs::home_dir();
    let cwd = record["banner"]["cwd"].as_str().unwrap_or_default();
    let expanded = match (cwd.strip_prefix("~/"), &home) {
        (Some(rest), Some(home)) => home.join(rest),
        _ => std::path::PathBuf::from(cwd),
    };
    if !cwd.is_empty() && expanded.is_absolute() && expanded.is_dir() {
        return expanded.to_string_lossy().into_owned();
    }
    home.map(|h| h.to_string_lossy().into_owned()).unwrap_or_else(|| "/".into())
}

fn command_for(record: &Value) -> Result<Vec<String>, Failure> {
    let entry = crate::cli_catalog::runtime_registry()
        .get(record["runtimeId"].as_str().unwrap_or_default())
        .ok_or_else(|| fail(StatusCode::NOT_FOUND, "runtime_unknown", "No such runtime."))?;
    terminal_argv(entry, record["vendorSessionId"].as_str()).ok_or_else(|| {
        fail(StatusCode::UNPROCESSABLE_ENTITY, "no_terminal_command", "This runtime has no terminal command.")
    })
}

/// A terminal opens only on a card that can run and has no turn running.
fn ready_for_terminal(record: &Value) -> Result<(), Failure> {
    if record["state"] == "connect" {
        return Err(needs_connect(record));
    }
    if record["state"] == "live" {
        return Err(fail(StatusCode::CONFLICT, "runtime_busy", "A turn is running. Stop it first, then open the terminal."));
    }
    Ok(())
}

/// A terminal service reply that failed, as this API's error.
fn terminal_failure(r: allternit_terminal_service::Reply) -> Failure {
    if r.status == 404 {
        return fail(StatusCode::CONFLICT, "terminal_gone", "The terminal for this session has closed. Open it again.");
    }
    (
        StatusCode::from_u16(r.status).unwrap_or(StatusCode::BAD_GATEWAY),
        json!({ "error": "terminal_unavailable", "message": r.body.message }),
    )
}

/// Type `text` into terminal `tid`, then Enter as its own write, so a TUI
/// reads the text as typed rather than as one pasted line.
async fn type_line(terms: &TerminalService, tid: &str, text: &str) -> Result<(), Failure> {
    for chunk in [text, "\r"] {
        let r = terms.input(tid, chunk).await;
        if r.status >= 400 {
            return Err(terminal_failure(r));
        }
    }
    Ok(())
}

/// The events `screen` while attached: the pane's visible rows as plain text
/// (`styled: false`; the engine's text read has no cell styles or cursor, so
/// `cursor` is null). Null when not attached or the read fails.
async fn screen_of(terms: &TerminalService, record: &Value) -> Value {
    let Some(tid) = attached(record) else { return Value::Null };
    let size = &record["terminalSize"];
    let rows = size["rows"].as_u64().and_then(|r| u16::try_from(r).ok()).unwrap_or(UNKNOWN_SIZE_ROWS);
    let Ok(read) = terms.screen(tid, rows).await else { return Value::Null };
    let widest = || {
        read["rows"]
            .as_array()
            .and_then(|r| r.iter().filter_map(Value::as_str).map(|s| s.chars().count() as u64).max())
            .unwrap_or(0)
    };
    let cols = size["cols"].as_u64().unwrap_or_else(widest);
    json!({ "rows": read["rows"], "cols": cols, "cursor": null, "styled": false, "revision": read["revision"] })
}

/// The last screen as one `terminal_excerpt` item (blank rows at both ends
/// dropped). `None` for an empty or unread screen.
fn excerpt_item(screen: &Value, tid: &str) -> Option<Value> {
    let mut rows: Vec<String> = screen["rows"]
        .as_array()?
        .iter()
        .filter_map(Value::as_str)
        .map(|r| r.trim_end().to_string())
        .collect();
    while rows.last().is_some_and(|r| r.is_empty()) {
        rows.pop();
    }
    let first = rows.iter().position(|r| !r.is_empty())?;
    let rows = rows.split_off(first);
    Some(json!({ "kind": "terminal_excerpt", "text": rows.join("\n"), "rows": rows, "terminalId": tid, "at": now_iso() }))
}

/// Put the terminal driver on the record. `(false, session)` when another
/// terminal got there first (the record is left as it was).
fn bind_record(db: &DbHandle, user: &str, id: &str, tid: &str, owned: bool, size: Value) -> Result<(bool, Value), Failure> {
    with_record_final(db, user, id, |_, r| {
        if attached(r).is_some_and(|t| t != tid) {
            return Ok(false);
        }
        ready_for_terminal(r)?;
        r["driver"] = json!("terminal");
        r["terminalId"] = json!(tid);
        r["terminalOwned"] = json!(owned);
        r["terminalSize"] = size;
        r["state"] = json!("live");
        r["resumable"] = json!(true);
        r["lastActiveAt"] = json!(now_iso());
        Ok(true)
    })
    .map(|(bound, record)| (bound, public_view(&record)))
}

/// Back to headless, while the record is still on `tid`: driver and terminal
/// cleared, state idle (unless it waits on connect), resumable. `excerpt` is
/// saved as one item after the child items seen so far.
fn unbind(db: &DbHandle, user: &str, id: &str, tid: &str, excerpt: Option<Value>) -> Result<Value, Failure> {
    with_record_final(db, user, id, |_, r| {
        if r["terminalId"].as_str() != Some(tid) {
            return Ok(());
        }
        if let Some(item) = excerpt {
            let child_seen = r["childSeen"].as_u64().unwrap_or(0);
            if !r["excerpts"].is_array() {
                r["excerpts"] = json!([]);
            }
            let list = r["excerpts"].as_array_mut().expect("array");
            list.push(json!({ "afterChild": child_seen, "item": item }));
            let count = list.len() as u64;
            r["itemsSeen"] = json!(child_seen + count);
        }
        r["driver"] = json!("headless");
        r["terminalId"] = Value::Null;
        if let Some(o) = r.as_object_mut() {
            o.remove("terminalOwned");
            o.remove("terminalSize");
        }
        if r["state"] != "connect" {
            r["state"] = json!("idle");
        }
        r["resumable"] = json!(true);
        r["lastActiveAt"] = json!(now_iso());
        Ok(())
    })
    .map(|(_, record)| public_view(&record))
}

/// `POST …/terminal`: start the runtime's CLI (resuming the vendor session
/// when known) in a new terminal and attach. Idempotent while attached.
/// `{ terminalId, session }`.
pub(crate) async fn attach_terminal(
    db: &DbHandle,
    terms: &TerminalService,
    user: &str,
    id: &str,
    cols: u16,
    rows: u16,
) -> Result<Value, Failure> {
    let record = get_one(db, user, id)?;
    if let Some(tid) = attached(&record) {
        return Ok(json!({ "terminalId": tid, "session": public_view(&record) }));
    }
    ready_for_terminal(&record)?;
    let argv = command_for(&record)?;
    let title = record["name"].as_str().unwrap_or("Runtime");
    let request = agent_request(&argv, &terminal_cwd(&record), title, cols, rows);
    let tid = terms.create(request, Some(argv)).await.map_err(terminal_failure)?;
    match bind_record(db, user, id, &tid, true, json!({ "cols": cols, "rows": rows })) {
        Ok((true, session)) => Ok(json!({ "terminalId": tid, "session": session })),
        Ok((false, session)) => {
            // Another attach won: keep that terminal, close this one.
            terms.close(&tid, true).await;
            Ok(json!({ "terminalId": session["terminalId"], "session": session }))
        }
        Err(err) => {
            terms.close(&tid, true).await;
            Err(err)
        }
    }
}

/// Create with `driver: terminal` + `terminalId` (the Code terminal "/"
/// list): type the CLI command into that terminal and attach to it. The
/// terminal stays the user's: detach leaves it open.
pub(crate) async fn bind_terminal(
    db: &DbHandle,
    terms: &TerminalService,
    user: &str,
    id: &str,
    tid: &str,
) -> Result<Value, Failure> {
    let record = get_one(db, user, id)?;
    match attached(&record) {
        Some(t) if t == tid => return Ok(json!({ "terminalId": tid, "session": public_view(&record) })),
        Some(_) => {
            return Err(fail(StatusCode::CONFLICT, "terminal_attached", "This session is open in another terminal. Close that one first."))
        }
        None => {}
    }
    ready_for_terminal(&record)?;
    let argv = command_for(&record)?;
    // Nothing is typed into a terminal that is not there.
    terms.screen(tid, 1).await.map_err(|r| {
        if r.status == 404 {
            fail(StatusCode::NOT_FOUND, "terminal_not_found", "No such terminal.")
        } else {
            terminal_failure(r)
        }
    })?;
    // A program already holds the terminal: typing would feed it the command.
    // `None` (engine cannot tell: no pid, no tty, not Unix) is let through.
    if terms.foreground_busy(tid).await == Some(true) {
        return Err(fail(
            StatusCode::CONFLICT,
            "terminal_busy",
            "Finish or exit the program in this terminal first.",
        ));
    }
    type_line(terms, tid, &shell_line(&argv)).await?;
    let (_, session) = bind_record(db, user, id, tid, false, Value::Null)?;
    Ok(json!({ "terminalId": tid, "session": session }))
}

/// `DELETE …/terminal`: save the last screen as a `terminal_excerpt` item,
/// close the terminal when this API started it (SIGTERM first), and go back
/// to idle + resumable. Idempotent when not attached.
pub(crate) async fn detach_terminal(db: &DbHandle, terms: &TerminalService, user: &str, id: &str) -> Result<Value, Failure> {
    let record = get_one(db, user, id)?;
    let Some(tid) = attached(&record).map(str::to_string) else {
        return Ok(json!({ "session": public_view(&record) }));
    };
    let screen = screen_of(terms, &record).await;
    if record["terminalOwned"] == true {
        terms.close(&tid, true).await;
    }
    let session = unbind(db, user, id, &tid, excerpt_item(&screen, &tid))?;
    Ok(json!({ "session": session }))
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

/// Transcript items with the time of their message as `at` (RFC 3339), so a
/// gateway card can order them with the ledger's items. Each message maps on
/// its own and the `seq` numbers run on across them.
fn timed_items(messages: &[Value]) -> Vec<Value> {
    let mut out: Vec<Value> = Vec::new();
    for message in messages {
        let at = message["info"]["time"]["created"]
            .as_i64()
            .and_then(chrono::DateTime::from_timestamp_millis)
            .map(|t| t.to_rfc3339_opts(chrono::SecondsFormat::Secs, true));
        for mut item in crate::runtime_session_items::items_from_messages(std::slice::from_ref(message)) {
            item["seq"] = json!(out.len() + 1);
            if let Some(at) = &at {
                item["at"] = json!(at);
            }
            out.push(item);
        }
    }
    out
}

/// One events payload (contract §B): the envelope plus the items after
/// `since`. Steps still running are always sent again so their result
/// arrives. The items that exist are counted on the record first, so a
/// later state change numbers after them (module doc, "Seq").
async fn events_snapshot(
    db: &DbHandle,
    terms: &TerminalService,
    user: &str,
    id: &str,
    since: u64,
    base: &str,
) -> Result<Value, Failure> {
    let record = get_one(db, user, id)?;
    let gateway = record["driver"] == gateway::DRIVER;
    let child = match record["sessionId"].as_str() {
        Some(child) => {
            let messages = fetch_child_messages(base, child).await;
            if gateway {
                timed_items(&messages)
            } else {
                crate::runtime_session_items::items_from_messages(&messages)
            }
        }
        None => Vec::new(),
    };
    // A gateway card: the vendor side comes from the thread's ledger rows
    // (plan step 7, D7), the user's own messages from the transcript.
    let child = if gateway {
        match (record["gateway"]["vendorBotId"].as_str(), record["gateway"]["threadId"].as_str()) {
            (Some(bot), Some(thread)) => {
                let rows = crate::runtime_session_gateway_items::read_ledger_rows(db, bot, thread)
                    .map_err(|e| fail(StatusCode::INTERNAL_SERVER_ERROR, "ledger_unreadable", &e))?;
                let ledger = crate::runtime_session_gateway_items::items_from_rows(&rows, Some(bot));
                crate::runtime_session_gateway_items::merge_with_transcript(child, ledger)
            }
            _ => child,
        }
    } else {
        child
    };
    let count = child.len() as u64;
    let record = with_record(db, user, id, |_, r| {
        let child_seen = r["childSeen"].as_u64().unwrap_or(0).max(count);
        r["childSeen"] = json!(child_seen);
        let merged = child_seen + r["excerpts"].as_array().map_or(0, |e| e.len() as u64);
        if merged > r["itemsSeen"].as_u64().unwrap_or(0) {
            r["itemsSeen"] = json!(merged);
        }
        Ok(r.clone())
    })?;
    let items: Vec<Value> = merged_items(child, &record)
        .into_iter()
        .filter(|i| {
            i["seq"].as_u64().unwrap_or(0) > since
                || i["status"] == "running"
                || (gateway && crate::runtime_session_gateway_items::needs_resend(i))
        })
        .collect();
    Ok(json!({
        "seq": seq_of(&record),
        "state": record["state"],
        "driver": record["driver"],
        "terminalId": record["terminalId"],
        "items": items,
        "screen": screen_of(terms, &record).await,
        "connect": record["connect"],
        "pause": record.get("pause").cloned().unwrap_or(Value::Null),
        "block": record.get("block").cloned().unwrap_or(Value::Null),
        "window": gateway::envelope_window(&record),
    }))
}

/// Long poll: answers at once when there is news past `since` (a new item or
/// state change, a running step on a first read, or a screen other than
/// `screen_rev`), else waits up to `wait_ms`. A write to the session wakes it
/// at once; the engine side (new items, the screen) is read every 500 ms.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn events_poll(
    db: &DbHandle,
    terms: &TerminalService,
    user: &str,
    id: &str,
    since: u64,
    wait_ms: u64,
    base: &str,
    screen_rev: Option<u64>,
) -> Result<Value, Failure> {
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_millis(wait_ms.min(WAIT_MAX_MS));
    let wake_on = waker(id);
    let mut notified = Box::pin(wake_on.notified());
    let first = events_snapshot(db, terms, user, id, since, base).await?;
    let state_then = first["state"].clone();
    let screen_then = first["screen"]["revision"].clone();
    let mut current = first;
    loop {
        let screen_now = &current["screen"]["revision"];
        let news = current["seq"].as_u64().unwrap_or(0) > since
            || current["state"] != state_then
            || *screen_now != screen_then
            || screen_rev.is_some_and(|r| !screen_now.is_null() && screen_now.as_u64() != Some(r))
            || current["items"].as_array().is_some_and(|i| !i.is_empty() && since == 0);
        let now = tokio::time::Instant::now();
        if news || now >= deadline {
            return Ok(current);
        }
        tokio::select! {
            _ = notified.as_mut() => {}
            _ = tokio::time::sleep(POLL_EVERY.min(deadline - now)) => {}
        }
        notified = Box::pin(wake_on.notified());
        current = events_snapshot(db, terms, user, id, since, base).await?;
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
    let since = query.since_seq.unwrap_or(0);
    reply(events_poll(&state.db, &state.terminal_sessions, &user.user_id, &id, since, wait_ms, &base, query.screen_rev).await)
}

/// SSE: the same payloads as `events`, one per change (item, state, screen),
/// starting with the current picture (or what is past `sinceSeq`).
async fn stream(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    Path(id): Path<String>,
    Query(query): Query<EventsQuery>,
) -> Response {
    let base = crate::agent_session_routes::gizzi_base();
    let terms = state.terminal_sessions.clone();
    let wake_on = waker(&id);
    let first = match events_snapshot(&state.db, &terms, &user.user_id, &id, query.since_seq.unwrap_or(0), &base).await {
        Ok(first) => first,
        Err(err) => return reply(Err(err)),
    };
    let db = state.db.clone();
    let user_id = user.user_id.clone();
    let mut since = query.since_seq.unwrap_or(0);
    let body = async_stream::stream! {
        let mut last_state = first["state"].clone();
        let mut last_screen = first["screen"]["revision"].clone();
        since = since.max(first["seq"].as_u64().unwrap_or(0));
        yield Ok::<_, std::convert::Infallible>(Event::default().data(first.to_string()));
        loop {
            let notified = wake_on.notified();
            tokio::select! {
                _ = notified => {}
                _ = tokio::time::sleep(POLL_EVERY) => {}
            }
            let Ok(next) = events_snapshot(&db, &terms, &user_id, &id, since, &base).await else { break };
            let seq = next["seq"].as_u64().unwrap_or(0);
            let running = next["items"].as_array().is_some_and(|i| i.iter().any(|x| x["status"] == "running"));
            let screen = next["screen"]["revision"].clone();
            if seq > since || next["state"] != last_state || screen != last_screen || running {
                since = since.max(seq);
                last_state = next["state"].clone();
                last_screen = screen;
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
    peer: Option<ConnectInfo<SocketAddr>>,
    headers: HeaderMap,
    Json(body): Json<CreateBody>,
) -> Response {
    let wants_terminal = body.driver.as_deref() == Some("terminal");
    if wants_terminal {
        // Start anywhere safety switch (D6): off refuses a terminal another device asks for.
        if let Some(refused) = crate::session_start_routes::refuse_if_off(&headers, peer.map(|c| c.0)) {
            return refused;
        }
    }
    let terminal_id = body.terminal_id.clone().filter(|t| !t.trim().is_empty());
    let db = state.db.clone();
    let user_id = user.user_id.clone();
    let result = tokio::task::spawn_blocking(move || {
        create_or_resume(&db, &user_id, &body, crate::cli_catalog::runtime_registry(), bot_brain::tool_installed)
    })
    .await
    .unwrap_or_else(|_| Err(fail(StatusCode::INTERNAL_SERVER_ERROR, "internal", "Create failed.")));
    let mut out = match result {
        Ok(out) => out,
        Err(err) => return reply(Err(err)),
    };
    if wants_terminal && out["session"]["state"] != "connect" {
        let id = out["session"]["id"].as_str().unwrap_or_default().to_string();
        let terms = &state.terminal_sessions;
        let opened = match terminal_id {
            Some(tid) => bind_terminal(&state.db, terms, &user.user_id, &id, &tid).await,
            None => attach_terminal(&state.db, terms, &user.user_id, &id, DEFAULT_COLS, DEFAULT_ROWS).await,
        };
        match opened {
            Ok(opened) => {
                out["session"] = opened["session"].clone();
                out["terminalId"] = opened["terminalId"].clone();
            }
            // The card exists either way; the error carries it.
            Err((status, mut body)) => {
                body["session"] = out["session"].clone();
                return reply(Err((status, body)));
            }
        }
    }
    reply(Ok(out))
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
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(body): Json<PatchBody>,
) -> Response {
    if body.look.is_none() && body.avatar.is_none() {
        return reply(Err(fail(StatusCode::BAD_REQUEST, "nothing_to_change", "Send { look } or { avatar }.")));
    }
    let mut out = None;
    if let Some(avatar) = &body.avatar {
        match gateway::set_avatar(&state.db, &user.user_id, &id, avatar) {
            Ok(v) => out = Some(v),
            Err(err) => return reply(Err(err)),
        }
    }
    if let Some(look) = &body.look {
        let was_window = get_one(&state.db, &user.user_id, &id).is_ok_and(|r| gateway::is_gateway_record(&r) && r["look"] == "window");
        out = Some(match set_look(&state.db, &user.user_id, &id, look) {
            Ok(v) => v,
            Err(err) => return reply(Err(err)),
        });
        if was_window && look != "window" {
            // The card left the Live window: stop the lane's capture (4c).
            let local = gateway::ForwardGateway { state: state.clone(), user: user.clone() };
            let relay = HttpCloudRelay::from_env();
            let _ = gateway::window_stop(&state.db, &relay, &local, &Auth::from_headers(&headers), &user.user_id, &id).await;
        }
    }
    reply(out.ok_or_else(|| fail(StatusCode::BAD_REQUEST, "nothing_to_change", "Send { look } or { avatar }.")))
}

async fn send(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    credential: Option<Extension<crate::enterprise_auth::CredentialContext>>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(body): Json<SendBody>,
) -> Response {
    let base = crate::agent_session_routes::gizzi_base();
    if get_one(&state.db, &user.user_id, &id).is_ok_and(|r| gateway::is_gateway_record(&r)) {
        let tx = crate::gateway_runner::transport(&state);
        let rt = crate::thread_routes::GizziRuntime { db: state.db.clone() };
        let order = crate::order_source::from_request(&state, &headers, &user, credential.as_ref().map(|c| &c.0), Some("chat")).await;
        return match crate::order_source::scope(order, gateway::send(&state.db, tx, rt, &user.user_id, &id, &body.text, &base)).await {
            Ok((record, user_message_id)) => {
                (StatusCode::ACCEPTED, Json(json!({ "session": public_view(&record), "userMessageId": user_message_id }))).into_response()
            }
            Err(err) => reply(Err(err)),
        };
    }
    let terms = &state.terminal_sessions;
    let (record, user_message_id, child) =
        match send_core(&state.db, terms, &user.user_id, &id, &body.text, &base, bot_brain::tool_installed).await {
            Ok(done) => done,
            Err(err) => return reply(Err(err)),
        };
    if let Some(child) = child {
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
    }
    (StatusCode::ACCEPTED, Json(json!({ "session": public_view(&record), "userMessageId": user_message_id }))).into_response()
}

/// Stop. Attached: Ctrl-C to the CLI (its turn stops, the terminal stays).
/// Headless: the turn is aborted and the session goes idle, never away.
async fn stop(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    Path(id): Path<String>,
) -> Response {
    let record = match get_one(&state.db, &user.user_id, &id) {
        Ok(record) => record,
        Err(err) => return reply(Err(err)),
    };
    if gateway::is_gateway_record(&record) {
        let tx = crate::gateway_runner::transport(&state);
        return reply(gateway::stop(&state.db, tx.as_ref(), &user.user_id, &id).await);
    }
    if let Some(tid) = attached(&record).map(str::to_string) {
        let r = state.terminal_sessions.input(&tid, "\u{3}").await;
        if r.status == 404 {
            return reply(unbind(&state.db, &user.user_id, &id, &tid, None).map(|session| json!({ "session": session })));
        }
        return reply(Ok(json!({ "session": public_view(&record) })));
    }
    if record["state"] == "live" {
        if let Some(child) = record["sessionId"].as_str() {
            if let Err(e) = crate::agent_session_routes::abort_automation_session(&state.db, child).await {
                warn!(runtime_session = %id, "runtime session stop: {e}");
            }
        }
    }
    reply(mark_stopped(&state.db, &user.user_id, &id))
}

/// A terminal is a shell on this computer, so an API key, an agent, a run or an MCP client doesn't
/// get one. Not `gateway::first_party_refusal`: that also asks for a session proof when the kernel
/// enforces, which a phone's terminal doesn't carry.
fn machine_refusal(headers: &HeaderMap, api_key: bool, user: &AuthUser) -> Option<Response> {
    let (_, why) = crate::authority::routes::machine_marker(headers, api_key, &user.user_id)?;
    warn!(why, "terminal refused: not the person's own app");
    Some(reply(Err(fail(StatusCode::FORBIDDEN, "first_party_only", "Open terminals from an Allternit app."))))
}

async fn attach(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    credential: Option<Extension<crate::enterprise_auth::CredentialContext>>,
    peer: Option<ConnectInfo<SocketAddr>>,
    headers: HeaderMap,
    Path(id): Path<String>,
    body: Option<Json<AttachBody>>,
) -> Response {
    if let Some(refused) = machine_refusal(&headers, credential.is_some(), &user) {
        return refused;
    }
    // Start anywhere safety switch (D6), as `POST /terminal/create`.
    if let Some(refused) = crate::session_start_routes::refuse_if_off(&headers, peer.map(|c| c.0)) {
        return refused;
    }
    let body = body.map(|Json(b)| b).unwrap_or_default();
    let cols = body.cols.filter(|c| *c > 0).unwrap_or(DEFAULT_COLS);
    let rows = body.rows.filter(|r| *r > 0).unwrap_or(DEFAULT_ROWS);
    reply(attach_terminal(&state.db, &state.terminal_sessions, &user.user_id, &id, cols, rows).await)
}

async fn detach(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    credential: Option<Extension<crate::enterprise_auth::CredentialContext>>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Response {
    if let Some(refused) = machine_refusal(&headers, credential.is_some(), &user) {
        return refused;
    }
    reply(detach_terminal(&state.db, &state.terminal_sessions, &user.user_id, &id).await)
}

/// `POST …/connect` (gateway cards, contract 4c): sign in, check, pick the
/// vendor agent, reopen the vendor app.
async fn connect(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    peer: Option<ConnectInfo<SocketAddr>>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(body): Json<gateway::ConnectBody>,
) -> Response {
    let relayed = crate::session_start_routes::is_relayed(&headers, peer.map(|c| c.0));
    let tx = crate::gateway_runner::transport(&state);
    let local = gateway::ForwardGateway { state: state.clone(), user: user.clone() };
    let relay = HttpCloudRelay::from_env();
    let auth = Auth::from_headers(&headers);
    reply(gateway::connect(&state.db, tx.as_ref(), &relay, &local, &auth, &user.user_id, &id, relayed, body).await)
}

/// `GET …/window?after=<rev>&wait=<ms>` (gateway cards, contract 4c): the
/// newest Live window frame, or 204 when nothing is newer than `after`.
/// First party only; owner only (404 otherwise); the wait is capped at 25 s.
async fn window_frame(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    credential: Option<Extension<crate::enterprise_auth::CredentialContext>>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Query(q): Query<gateway::WindowQuery>,
) -> Response {
    if let Some(refused) = gateway::first_party_refusal(&state, &headers, &user, credential.is_some()).await {
        return reply(Err(refused));
    }
    let local = gateway::ForwardGateway { state: state.clone(), user: user.clone() };
    let relay = HttpCloudRelay::from_env();
    let auth = Auth::from_headers(&headers);
    match gateway::window_frame(&state.db, &relay, &local, &auth, &user.user_id, &id, q.after.unwrap_or(0), q.wait.unwrap_or(0)).await {
        Ok(Some(frame)) => {
            let mut resp = Json(frame).into_response();
            resp.headers_mut().insert(axum::http::header::CACHE_CONTROL, axum::http::HeaderValue::from_static("no-store"));
            resp
        }
        Ok(None) => StatusCode::NO_CONTENT.into_response(),
        Err(err) => reply(Err(err)),
    }
}

/// `POST …/window/input` (gateway cards, contract 4c O5): first party only
/// (rule 1 here), then the card's rules and the lane's gateway.
async fn window_input(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    credential: Option<Extension<crate::enterprise_auth::CredentialContext>>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(body): Json<gateway::WindowInputBody>,
) -> Response {
    if let Some(refused) = gateway::first_party_refusal(&state, &headers, &user, credential.is_some()).await {
        return reply(Err(refused));
    }
    let local = gateway::ForwardGateway { state: state.clone(), user: user.clone() };
    let relay = HttpCloudRelay::from_env();
    let auth = Auth::from_headers(&headers);
    let now_ms = chrono::Utc::now().timestamp_millis();
    reply(gateway::window_input(&state.db, &relay, &local, &auth, &user.user_id, &id, body, now_ms).await)
}

/// `POST …/approvals/:approvalId/respond` (gateway cards, contract 4c, D5):
/// a person answers an approval on the card's thread. Who is asking is
/// checked before the body is read, so a refused caller learns nothing.
async fn respond(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    oauth: Option<Extension<crate::auth::OAuthAccessToken>>,
    credential: Option<Extension<crate::enterprise_auth::CredentialContext>>,
    headers: HeaderMap,
    Path((id, approval_id)): Path<(String, String)>,
    body: axum::body::Bytes,
) -> Response {
    let gate = match gateway::human_gate(&state, &headers, &user, oauth.is_some(), credential.is_some()).await {
        Ok(gate) => gate,
        Err(refused) => return reply(Err(refused)),
    };
    let body: gateway::RespondBody = match serde_json::from_slice(&body) {
        Ok(body) => body,
        Err(_) => return reply(Err(fail(StatusCode::BAD_REQUEST, "bad_request", "Send { optionId }."))),
    };
    reply(gateway::respond(&state, &gate, &user.user_id, &id, &approval_id, &body.option_id).await)
}

// ─── Tests ───────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    fn registry() -> &'static RuntimeRegistry {
        crate::cli_catalog::runtime_registry()
    }

    /// A terminal service with no pane engine (cards that never attach).
    fn no_terminals() -> TerminalService {
        TerminalService::with_socket("/nonexistent/pane.sock".into(), "/nonexistent/allternit-factory".into())
    }

    fn body(runtime: &str, host: &str) -> CreateBody {
        CreateBody {
            runtime_id: runtime.into(),
            host: HostRef { session_id: host.into(), kind: "chat".into() },
            cwd: Some("~/allternit".into()),
            driver: None,
            terminal_id: None,
            gateway: None,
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
        let terms = no_terminals();
        let none = events_poll(&db, &terms, "u1", &id, 0, 50, &base, None).await.unwrap();
        assert_eq!(none["seq"], 0);
        assert_eq!(none["items"], json!([]));
        assert_eq!(none["driver"], "headless");
        assert!(none["screen"].is_null());
        assert_eq!(events_poll(&db, &terms, "u2", &id, 0, 0, &base, None).await.unwrap_err().0, StatusCode::NOT_FOUND);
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
        let terms = no_terminals();
        let (live, user_message_id, child) = send_core(&db, &terms, "u1", &id, "fix the bot header", &base, |_| true).await.unwrap();
        assert_eq!(live["state"], "live");
        assert_eq!(child.as_deref(), Some("ses_child"));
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
        let refused = send_core(&db, &terms, "u1", waiting_id, "hi", &base, |_| false).await.unwrap_err();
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
        // auth_middleware refuses every OAuth access token off /mcp first (#3599), naming mcp/runtimes.
        assert_eq!((status, out["error"].as_str()), (StatusCode::FORBIDDEN, Some("oauth_token_mcp_only")), "{out}");
        assert!(out["message"].as_str().is_some_and(|m| m.contains("/mcp/runtimes")), "{out}");
        let (status, out) = call(oauth.clone(), "POST", format!("/api/v1/runtime-sessions/{rs}/send"), Some(json!({ "text": "rm -rf ~" }))).await;
        assert_eq!((status, out["error"].as_str()), (StatusCode::FORBIDDEN, Some("oauth_token_mcp_only")), "{out}");
        let (status, _) = call(oauth, "GET", format!("/api/v1/runtime-sessions/{rs}"), None).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "reads too: the card goes through mcp/runtimes");
        assert_eq!(list_for_host(&state.db, "u1", "ses_oauth").unwrap()["sessions"].as_array().unwrap().len(), 1, "nothing was created");
        // The owner's session token reaches the handler (which answers on its own terms).
        let (status, out) = call(session, "GET", "/api/v1/runtime-sessions".into(), None).await;
        assert_eq!((status, out["error"].as_str()), (StatusCode::BAD_REQUEST, Some("host_required")), "{out}");
    }

    // ─── Respond (vendor bot cards, D5: a person only) ──────────────────

    fn person(id: &str) -> AuthUser {
        AuthUser { user_id: id.into(), email: None, name: None, avatar_url: None, tenant_id: None, organization_id: None, organization_role: None, organization_slug: None }
    }

    /// A Grok Bot card (fixture runtime) owned by u1 in `needs_approval` on
    /// thread `thr_card`, with pending approvals `gap_card` and `gap_card2` on
    /// that thread and `gap_other` on another of u1's threads.
    async fn respond_setup() -> (Arc<AppState>, String) {
        let dir = std::env::temp_dir().join(format!("allternit-rs-respond-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let state = crate::test_helpers::app_state(&dir).await;
        crate::project_session_routes::register_owner(&state.db, "ses_rsp", "u1").unwrap();
        let created = create_or_resume(&state.db, "u1", &body("grok-bot", "ses_rsp"), &gateway::fixtures::registry(), |_| true).unwrap();
        let rs = created["session"]["id"].as_str().unwrap().to_string();
        with_record(&state.db, "u1", &rs, |_, r| {
            r["gateway"]["threadId"] = json!("thr_card");
            gateway::set_state(r, "needs_approval", Value::Null, Value::Null, Value::Null);
            Ok(())
        })
        .unwrap();
        let c = state.db.connect().unwrap();
        c.execute("INSERT INTO agents (id, user_id, name, model, provider, is_bot, config) VALUES ('bot_card', 'u1', 'Scout', 'm', 'p', 1, '{}')", []).unwrap();
        for t in ["thr_card", "thr_other"] {
            c.execute(
                "INSERT INTO bot_threads (id, user_id, bot_id, title, status, last_activity_at, created_at, updated_at) VALUES (?1,'u1','bot_card','T','needs_you','2026-12-04T15:00:00Z','2026-12-04T15:00:00Z','2026-12-04T15:00:00Z')",
                rusqlite::params![t],
            )
            .unwrap();
        }
        for (a, t, detail) in [("gap_card", "thr_card", "{}"), ("gap_card2", "thr_card", "{}"), ("gap_other", "thr_other", "{}"), ("gap_handoff", "thr_card", "{\"variant\":\"handoff\"}")] {
            c.execute(
                "INSERT INTO gateway_approvals (id, owner, thread_id, bot_id, authority, action, detail_json, state, created_at) VALUES (?1,'u1',?2,'bot_card','allternit','send consequential work to the vendor',?3,'pending','2026-12-04T15:00:00Z')",
                rusqlite::params![a, t, detail],
            )
            .unwrap();
        }
        (state, rs)
    }

    fn approval_state(state: &Arc<AppState>, id: &str) -> String {
        state.db.connect().unwrap().query_row("SELECT state FROM gateway_approvals WHERE id = ?1", rusqlite::params![id], |r| r.get(0)).unwrap()
    }

    /// POST the respond route with an injected caller (no auth middleware):
    /// `credential` = an API or bot key, `headers` = machine markers.
    async fn respond_as(
        state: &Arc<AppState>,
        caller: &str,
        credential: Option<crate::enterprise_auth::CredentialContext>,
        headers: &[(&str, &str)],
        rs: &str,
        approval: &str,
        body: Value,
    ) -> (StatusCode, Value) {
        use tower::ServiceExt;
        let app = Router::new().nest("/api/v1", runtime_sessions_router()).with_state(state.clone());
        let mut b = axum::http::Request::builder()
            .method("POST")
            .uri(format!("/api/v1/runtime-sessions/{rs}/approvals/{approval}/respond"))
            .header("content-type", "application/json")
            .extension(person(caller));
        if let Some(c) = credential {
            b = b.extension(c);
        }
        for (k, v) in headers {
            b = b.header(*k, *v);
        }
        let resp = app.oneshot(b.body(axum::body::Body::from(body.to_string())).unwrap()).await.unwrap();
        let status = resp.status();
        let bytes = axum::body::to_bytes(resp.into_body(), 1 << 20).await.unwrap();
        (status, serde_json::from_slice::<Value>(&bytes).unwrap_or(Value::Null))
    }

    /// An outside client's OAuth token never answers an approval: since #3599
    /// `auth_middleware` refuses every OAuth access token off `/mcp`
    /// (`oauth_token_mcp_only`, naming mcp/runtimes) before the router's
    /// `human_only` layer is reached. The approval stays pending.
    #[tokio::test]
    async fn runtime_sessions_respond_refuses_oauth_client_human_only() {
        use tower::ServiceExt;
        let (state, rs) = respond_setup().await;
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
        let req = axum::http::Request::builder()
            .method("POST")
            .uri(format!("/api/v1/runtime-sessions/{rs}/approvals/gap_card/respond"))
            .header("authorization", format!("Bearer {oauth}"))
            .header("content-type", "application/json")
            .body(axum::body::Body::from(json!({ "optionId": "allow_once" }).to_string()))
            .unwrap();
        let resp = app.oneshot(req).await.unwrap();
        let status = resp.status();
        let out: Value = serde_json::from_slice(&axum::body::to_bytes(resp.into_body(), 1 << 20).await.unwrap()).unwrap();
        assert_eq!((status, out["error"].as_str()), (StatusCode::FORBIDDEN, Some("oauth_token_mcp_only")), "{out}");
        assert!(out["message"].as_str().is_some_and(|m| m.contains("/mcp/runtimes")), "{out}");
        assert_eq!(approval_state(&state, "gap_card"), "pending");
    }

    /// An API key (any scope) is not a person.
    #[tokio::test]
    async fn runtime_sessions_respond_refuses_api_key_human_only() {
        let (state, rs) = respond_setup().await;
        let key = crate::enterprise_auth::CredentialContext { credential_id: "k1".into(), kind: "access", scopes: vec!["*".into()] };
        let (status, out) = respond_as(&state, "u1", Some(key), &[], &rs, "gap_card", json!({ "optionId": "allow_once" })).await;
        assert_eq!((status, out["error"].as_str()), (StatusCode::FORBIDDEN, Some("human_only")), "{out}");
        // Refused before the body is read: a bad body from a key is still human_only.
        let key = crate::enterprise_auth::CredentialContext { credential_id: "k1".into(), kind: "access", scopes: vec![] };
        let (status, out) = respond_as(&state, "u1", Some(key), &[], &rs, "gap_card", json!({ "nope": 1 })).await;
        assert_eq!((status, out["error"].as_str()), (StatusCode::FORBIDDEN, Some("human_only")), "{out}");
        assert_eq!(approval_state(&state, "gap_card"), "pending");
    }

    /// A bot never answers: its `vendor-bot:<id>` key, a worker bearer and the
    /// agent header each get `human_only`.
    #[tokio::test]
    async fn runtime_sessions_respond_refuses_bot_token_human_only() {
        let (state, rs) = respond_setup().await;
        let bot_key = crate::enterprise_auth::CredentialContext { credential_id: "vb1".into(), kind: "access_token", scopes: vec!["bots:act".into()] };
        let (status, out) = respond_as(&state, "u1", Some(bot_key), &[], &rs, "gap_card", json!({ "optionId": "allow_once" })).await;
        assert_eq!((status, out["error"].as_str()), (StatusCode::FORBIDDEN, Some("human_only")), "{out}");
        for header in [("authorization", "Bearer atok_bot_worker"), ("x-allternit-agent-id", "bot_card")] {
            let (status, out) = respond_as(&state, "u1", None, &[header], &rs, "gap_card", json!({ "optionId": "allow_once" })).await;
            assert_eq!((status, out["error"].as_str()), (StatusCode::FORBIDDEN, Some("human_only")), "{header:?}: {out}");
        }
        assert_eq!(approval_state(&state, "gap_card"), "pending");
    }

    /// The standing-allow routes (step 10) with an injected caller (no auth middleware).
    async fn allows_as(state: &Arc<AppState>, caller: &str, credential: Option<crate::enterprise_auth::CredentialContext>, method: &str, uri: &str) -> (StatusCode, Value) {
        use tower::ServiceExt;
        let app = Router::new().nest("/api/v1", runtime_sessions_router()).with_state(state.clone());
        let mut b = axum::http::Request::builder().method(method).uri(uri).extension(person(caller));
        if let Some(c) = credential {
            b = b.extension(c);
        }
        let resp = app.oneshot(b.body(axum::body::Body::empty()).unwrap()).await.unwrap();
        let status = resp.status();
        let bytes = axum::body::to_bytes(resp.into_body(), 1 << 20).await.unwrap();
        (status, serde_json::from_slice::<Value>(&bytes).unwrap_or(Value::Null))
    }

    /// Owner lists and gets a clean 404 revoking an allow that is not there; a
    /// different user gets 404 on the card itself (it reads like a missing one).
    #[tokio::test]
    async fn runtime_sessions_allows_routes_are_owner_only_and_a_stranger_gets_404() {
        let (state, rs) = respond_setup().await;
        let list = format!("/api/v1/runtime-sessions/{rs}/allows");
        let one = format!("/api/v1/runtime-sessions/{rs}/allows/al_nope");
        let (status, out) = allows_as(&state, "u1", None, "GET", &list).await;
        assert_eq!((status, out["allows"].is_array()), (StatusCode::OK, true), "{out}");
        let (status, _) = allows_as(&state, "u1", None, "DELETE", &one).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "no such allow");
        for (method, uri) in [("GET", &list), ("DELETE", &one)] {
            let (status, out) = allows_as(&state, "u2", None, method, uri).await;
            assert_eq!(status, StatusCode::NOT_FOUND, "{method}: another user's card: {out}");
        }
    }

    /// An API key is not a person: 403 `human_only` on both allows routes.
    #[tokio::test]
    async fn runtime_sessions_allows_routes_refuse_an_api_key_human_only() {
        let (state, rs) = respond_setup().await;
        let key = crate::enterprise_auth::CredentialContext { credential_id: "k1".into(), kind: "access", scopes: vec!["*".into()] };
        for (method, uri) in [("GET", format!("/api/v1/runtime-sessions/{rs}/allows")), ("DELETE", format!("/api/v1/runtime-sessions/{rs}/allows/al_x"))] {
            let (status, out) = allows_as(&state, "u1", Some(key.clone()), method, &uri).await;
            assert_eq!((status, out["error"].as_str()), (StatusCode::FORBIDDEN, Some("human_only")), "{method}: {out}");
        }
    }

    /// An outside client's OAuth token is refused on both allows routes: since
    /// #3599 `auth_middleware` refuses OAuth access tokens off `/mcp`
    /// (`oauth_token_mcp_only`) before the router's `human_only` layer.
    #[tokio::test]
    async fn runtime_sessions_allows_routes_refuse_an_oauth_client_human_only() {
        use tower::ServiceExt;
        let (state, rs) = respond_setup().await;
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
        for (method, uri) in [("GET", format!("/api/v1/runtime-sessions/{rs}/allows")), ("DELETE", format!("/api/v1/runtime-sessions/{rs}/allows/al_x"))] {
            let req = axum::http::Request::builder().method(method).uri(uri).header("authorization", format!("Bearer {oauth}")).body(axum::body::Body::empty()).unwrap();
            let resp = app.clone().oneshot(req).await.unwrap();
            let status = resp.status();
            let out: Value = serde_json::from_slice(&axum::body::to_bytes(resp.into_body(), 1 << 20).await.unwrap()).unwrap();
            assert_eq!((status, out["error"].as_str()), (StatusCode::FORBIDDEN, Some("oauth_token_mcp_only")), "{method}: {out}");
        }
    }

    /// The owner's own session answers: 200, the approval resolves as
    /// ("user", owner), and the card leaves needs_approval once none is left.
    #[tokio::test]
    async fn runtime_sessions_respond_owner_answers_and_card_settles() {
        let (state, rs) = respond_setup().await;
        let (status, out) = respond_as(&state, "u1", None, &[], &rs, "gap_card", json!({ "optionId": "deny" })).await;
        assert_eq!(status, StatusCode::OK, "{out}");
        assert_eq!(out["approval"], json!({ "approvalId": "gap_card", "state": "denied" }));
        assert_eq!(out["session"]["state"], "needs_approval", "gap_card2 still waits on the card's thread");
        let (status, out) = respond_as(&state, "u1", None, &[], &rs, "gap_card2", json!({ "optionId": "opt_1" })).await;
        assert_eq!(status, StatusCode::OK, "{out}");
        assert_eq!(out["approval"]["state"], "approved");
        // The hand-off on the same thread is still pending, so the card still waits.
        assert_eq!(out["session"]["state"], "needs_approval", "the hand-off still waits");
        let actor: (String, String) = state
            .db
            .connect()
            .unwrap()
            .query_row("SELECT actor_type, actor_id FROM gateway_approvals WHERE id = 'gap_card2'", [], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap();
        assert_eq!(actor, ("user".to_string(), "u1".to_string()));
        // A hand-off is finished in the vendor's own window.
        let (status, out) = respond_as(&state, "u1", None, &[], &rs, "gap_handoff", json!({ "optionId": "allow_once" })).await;
        assert_eq!((status, out["error"].as_str()), (StatusCode::CONFLICT, Some("hand_off")), "{out}");
        assert_eq!(out["action"]["kind"], "open_app");
        assert_eq!(approval_state(&state, "gap_handoff"), "pending");
        // Resolved elsewhere (the vendor app): the card settles to idle.
        state.db.connect().unwrap().execute("UPDATE gateway_approvals SET state = 'cancelled' WHERE id = 'gap_handoff'", []).unwrap();
        assert_eq!(gateway::approval_settled(&state.db, "u1", &rs).unwrap()["session"]["state"], "idle");
        // Answered twice: a clean 409.
        let (status, out) = respond_as(&state, "u1", None, &[], &rs, "gap_card", json!({ "optionId": "allow_once" })).await;
        assert_eq!((status, out["error"].as_str()), (StatusCode::CONFLICT, Some("already_resolved")), "{out}");
        // An option the card does not offer.
        let (status, out) = respond_as(&state, "u1", None, &[], &rs, "gap_card", json!({ "optionId": "yes please" })).await;
        assert_eq!((status, out["error"].as_str()), (StatusCode::BAD_REQUEST, Some("unknown_option")), "{out}");
    }

    fn bridge_respond(rs: &str, approval: &str) -> Value {
        json!({ "name": "runtime_session_respond", "arguments": { "runtimeSessionId": rs, "approvalId": approval, "optionId": "deny" } })
    }

    /// Gap A: the card's respond goes through the app bridge, in process.
    /// Under authority enforce the gate needs the owner's person proof: the
    /// bridge carries the incoming request's proof header through (without
    /// it the owner would be refused as human_only). Nothing is minted.
    #[tokio::test]
    async fn runtime_sessions_bridge_respond_carries_the_person_proof_under_enforce() {
        let (state, rs) = respond_setup().await;
        gateway::GATE_MODE
            .scope(crate::authority::check::Mode::Enforce, async {
                // No request proof behind the call: refused.
                let none = crate::mcp_runtimes::Origin::default();
                let out = crate::mcp_runtimes::bridge(&state, "u1", &none, "tools/call", &bridge_respond(&rs, "gap_card")).await.unwrap();
                assert_eq!((out["isError"].as_bool(), out["content"][0]["text"].as_str()), (Some(true), Some(gateway::HUMAN_ONLY_MESSAGE)), "{out}");
                assert_eq!(approval_state(&state, "gap_card"), "pending");
                // The owner's Desktop request carries its proof: answered.
                let mut headers = HeaderMap::new();
                headers.insert(crate::subscription_routes::HUMAN_PROOF_HEADER, crate::subscription_routes::test_desktop_proof().parse().unwrap());
                let owner = crate::mcp_runtimes::Origin::from_request(&headers, None, None);
                let out = crate::mcp_runtimes::bridge(&state, "u1", &owner, "tools/call", &bridge_respond(&rs, "gap_card")).await.unwrap();
                assert!(out.get("isError").is_none(), "{out}");
                assert_eq!(out["structuredContent"]["approval"]["state"], "denied");
                // A machine marker beside the proof is still a machine: refused.
                headers.insert("x-allternit-agent-id", "bot_card".parse().unwrap());
                let machine = crate::mcp_runtimes::Origin::from_request(&headers, None, None);
                let out = crate::mcp_runtimes::bridge(&state, "u1", &machine, "tools/call", &bridge_respond(&rs, "gap_card2")).await.unwrap();
                assert_eq!(out["content"][0]["text"], gateway::HUMAN_ONLY_MESSAGE, "{out}");
                assert_eq!(approval_state(&state, "gap_card2"), "pending");
            })
            .await;
    }

    /// Gap A: a bridge call that came with an outside client's OAuth token
    /// (or an API key) is that client, so respond is human_only, even with a
    /// proof header beside it.
    #[tokio::test]
    async fn runtime_sessions_bridge_respond_from_an_oauth_request_is_human_only() {
        let (state, rs) = respond_setup().await;
        let mut headers = HeaderMap::new();
        headers.insert(crate::subscription_routes::HUMAN_PROOF_HEADER, crate::subscription_routes::test_desktop_proof().parse().unwrap());
        let token = crate::auth::OAuthAccessToken { client: "claude-ai".into(), scopes: vec!["runtimes:act".into()] };
        let key = crate::enterprise_auth::CredentialContext { credential_id: "k1".into(), kind: "access", scopes: vec!["*".into()] };
        for origin in [crate::mcp_runtimes::Origin::from_request(&headers, Some(&token), None), crate::mcp_runtimes::Origin::from_request(&headers, None, Some(&key))] {
            let out = crate::mcp_runtimes::bridge(&state, "u1", &origin, "tools/call", &bridge_respond(&rs, "gap_card")).await.unwrap();
            assert_eq!((out["isError"].as_bool(), out["structuredContent"]["error"].as_str()), (Some(true), Some("human_only")), "{out}");
        }
        assert_eq!(approval_state(&state, "gap_card"), "pending");
    }

    /// `GET …/window`: an API key is refused (first party only), someone
    /// else's card is 404, and a card with no account is 409 before the
    /// gateway is asked.
    #[tokio::test]
    async fn runtime_sessions_window_frame_refusals() {
        use tower::ServiceExt;
        let (state, rs) = respond_setup().await;
        let get = |caller: &str, key: Option<crate::enterprise_auth::CredentialContext>| {
            let mut b = axum::http::Request::builder().method("GET").uri(format!("/api/v1/runtime-sessions/{rs}/window?after=0&wait=100")).extension(person(caller));
            if let Some(k) = key {
                b = b.extension(k);
            }
            b.body(axum::body::Body::empty()).unwrap()
        };
        let call = |req: axum::http::Request<axum::body::Body>| {
            let app = Router::new().nest("/api/v1", runtime_sessions_router()).with_state(state.clone());
            async move {
                let resp = app.oneshot(req).await.unwrap();
                let status = resp.status();
                let bytes = axum::body::to_bytes(resp.into_body(), 1 << 20).await.unwrap();
                (status, serde_json::from_slice::<Value>(&bytes).unwrap_or(Value::Null))
            }
        };
        let key = crate::enterprise_auth::CredentialContext { credential_id: "k1".into(), kind: "access", scopes: vec!["*".into()] };
        let (status, out) = call(get("u1", Some(key))).await;
        assert_eq!((status, out["error"].as_str()), (StatusCode::FORBIDDEN, Some("first_party_only")), "{out}");
        let (status, _) = call(get("u2", None)).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        // The grok-bot card has no account behind it: connect first, the gateway is never asked.
        let (status, out) = call(get("u1", None)).await;
        assert_eq!((status, out["error"].as_str()), (StatusCode::CONFLICT, Some("runtime_needs_connect")), "{out}");
    }

    /// An approval on another thread (even the owner's own) is not this
    /// card's: 404, nothing answered. Another user's card is 404 too.
    #[tokio::test]
    async fn runtime_sessions_respond_thread_mismatch_is_404() {
        let (state, rs) = respond_setup().await;
        let (status, out) = respond_as(&state, "u1", None, &[], &rs, "gap_other", json!({ "optionId": "allow_once" })).await;
        assert_eq!((status, out["error"].as_str()), (StatusCode::NOT_FOUND, Some("approval_not_found")), "{out}");
        assert_eq!(approval_state(&state, "gap_other"), "pending");
        let (status, _) = respond_as(&state, "u1", None, &[], &rs, "gap_missing", json!({ "optionId": "allow_once" })).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        let (status, _) = respond_as(&state, "u2", None, &[], &rs, "gap_card", json!({ "optionId": "allow_once" })).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        assert_eq!(approval_state(&state, "gap_card"), "pending");
    }

    // ─── Terminal driver (step 13) ───────────────────────────────────────

    /// What the fake pane engine holds per terminal: the command it runs and
    /// everything typed into it.
    #[cfg(unix)]
    #[derive(Default)]
    struct FakePanes {
        terms: std::sync::Mutex<HashMap<String, (Vec<String>, String)>>,
        /// The pid `factory.terminal.get` reports per terminal (default null).
        pids: std::sync::Mutex<HashMap<String, u32>>,
    }

    #[cfg(unix)]
    impl FakePanes {
        fn typed(&self, tid: &str) -> Option<String> {
            self.terms.lock().unwrap().get(tid).map(|t| t.1.clone())
        }
        fn command(&self, tid: &str) -> Vec<String> {
            self.terms.lock().unwrap()[tid].0.clone()
        }
    }

    /// A fake Factory pane engine (a separate process in production, so the
    /// edge) on a Unix socket, speaking the real wire protocol: one request
    /// per connection; terminal create/write/get/close, and `pane.read`
    /// showing what was typed.
    #[cfg(unix)]
    async fn fake_panes() -> (tempfile::TempDir, Arc<FakePanes>, TerminalService) {
        use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
        let dir = tempfile::tempdir().unwrap();
        let sock = dir.path().join("pane.sock");
        let listener = tokio::net::UnixListener::bind(&sock).unwrap();
        let fake = Arc::new(FakePanes::default());
        let shared = fake.clone();
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                let fake = shared.clone();
                tokio::spawn(async move {
                    let (read, mut write) = stream.into_split();
                    let mut line = String::new();
                    if BufReader::new(read).read_line(&mut line).await.unwrap_or(0) == 0 {
                        return;
                    }
                    let req: Value = serde_json::from_str(line.trim()).unwrap();
                    let p = &req["params"];
                    let tid = p["terminal_id"].as_str().unwrap_or_default().to_string();
                    let missing = json!({ "error": { "code": "terminal_not_found", "message": "no such terminal" } });
                    let mut out = {
                        let mut terms = fake.terms.lock().unwrap();
                        match req["method"].as_str().unwrap() {
                            "factory.terminal.create" => {
                                let command = p["command"].as_array().unwrap().iter().map(|a| a.as_str().unwrap().to_string()).collect();
                                terms.insert(tid.clone(), (command, String::new()));
                                json!({ "result": { "terminal": { "terminal_id": tid, "running": true } } })
                            }
                            "factory.terminal.write" => match terms.get_mut(&tid) {
                                Some(t) => {
                                    t.1.push_str(p["data"].as_str().unwrap());
                                    json!({ "result": {} })
                                }
                                None => missing,
                            },
                            "factory.terminal.get" => match terms.get(&tid) {
                                Some(_) => {
                                    let pid = fake.pids.lock().unwrap().get(&tid).copied();
                                    json!({ "result": { "terminal": { "terminal_id": tid, "pane_id": format!("p-{tid}"), "running": true, "pid": pid } } })
                                }
                                None => missing,
                            },
                            "pane.read" => {
                                assert_eq!(p["strip_ansi"], true);
                                let pane = p["pane_id"].as_str().unwrap().trim_start_matches("p-");
                                let typed = terms.get(pane).map(|t| t.1.clone()).unwrap_or_default();
                                let text = format!("> {}\n\n", typed.replace('\r', "\n> "));
                                json!({ "result": { "read": { "text": text, "revision": typed.len() } } })
                            }
                            "factory.terminal.close" => {
                                terms.remove(&tid);
                                json!({ "result": {} })
                            }
                            other => panic!("unexpected method {other}"),
                        }
                    };
                    out["id"] = req["id"].clone();
                    let _ = write.write_all(format!("{out}\n").as_bytes()).await;
                });
            }
        });
        let service = TerminalService::with_socket(sock, dir.path().join("no-allternit-factory"));
        (dir, fake, service)
    }

    #[cfg(unix)]
    fn card(db: &DbHandle, host: &str) -> String {
        crate::project_session_routes::register_owner(db, host, "u1").unwrap();
        let out = create_or_resume(db, "u1", &body("claude", host), registry(), |_| true).unwrap();
        out["session"]["id"].as_str().unwrap().to_string()
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn runtime_sessions_terminal_attach_returns_id_and_sets_driver() {
        let db = DbHandle::new_memory().unwrap();
        let id = card(&db, "ses_t1");
        with_record(&db, "u1", &id, |_, r| {
            r["vendorSessionId"] = json!("9f2c-vendor");
            Ok(())
        })
        .unwrap();
        let (_dir, panes, terms) = fake_panes().await;
        let out = attach_terminal(&db, &terms, "u1", &id, 100, 30).await.unwrap();
        let tid = out["terminalId"].as_str().unwrap().to_string();
        assert_eq!(out["session"]["driver"], "terminal");
        assert_eq!(out["session"]["terminalId"], tid.as_str());
        assert_eq!(out["session"]["state"], "live");
        assert!(out["session"].get("terminalOwned").is_none(), "internal keys stay server-side");
        // The real CLI runs, resuming the vendor session.
        let command = panes.command(&tid);
        assert_eq!(&command[command.len() - 2..], ["--resume", "9f2c-vendor"]);
        // Attach again: the same terminal, no second one.
        let again = attach_terminal(&db, &terms, "u1", &id, 100, 30).await.unwrap();
        assert_eq!(again["terminalId"], tid.as_str());
        assert_eq!(panes.terms.lock().unwrap().len(), 1);
        // Events while attached: the envelope names the terminal, the screen is plain text rows.
        let ev = events_poll(&db, &terms, "u1", &id, 0, 0, "http://127.0.0.1:9", None).await.unwrap();
        assert_eq!(ev["driver"], "terminal");
        assert_eq!(ev["terminalId"], tid.as_str());
        assert_eq!(ev["screen"]["rows"][0], "> ");
        assert_eq!(ev["screen"]["cols"], 100);
        assert_eq!(ev["screen"]["styled"], false);
        // Someone else's card: no terminal.
        assert_eq!(attach_terminal(&db, &terms, "u2", &id, 100, 30).await.unwrap_err().0, StatusCode::NOT_FOUND);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn runtime_sessions_terminal_send_while_attached_is_terminal_input() {
        let db = DbHandle::new_memory().unwrap();
        let id = card(&db, "ses_t2");
        let (_dir, panes, terms) = fake_panes().await;
        let (base, _log) = fake_engine().await;
        let tid = attach_terminal(&db, &terms, "u1", &id, 100, 30).await.unwrap()["terminalId"].as_str().unwrap().to_string();
        let (record, user_message_id, child) = send_core(&db, &terms, "u1", &id, "fix the bot header", &base, |_| true).await.unwrap();
        assert_eq!(child, None, "no headless turn while attached");
        assert_eq!(panes.typed(&tid).as_deref(), Some("fix the bot header\r"), "typed, then Enter");
        assert!(record["sessionId"].is_null(), "no child session was made");
        // The user's text is still one message in the host transcript.
        let transcript: Value = reqwest::get(format!("{base}/v1/session/ses_t2/message")).await.unwrap().json().await.unwrap();
        assert_eq!(transcript.as_array().unwrap().len(), 1);
        assert_eq!(transcript[0]["info"]["id"], user_message_id.as_str());
        // The terminal closed under the card: the send fails and the card goes back to headless.
        panes.terms.lock().unwrap().clear();
        let gone = send_core(&db, &terms, "u1", &id, "again", &base, |_| true).await.unwrap_err();
        assert_eq!(gone.1["error"], "terminal_gone");
        let after = get_one(&db, "u1", &id).unwrap();
        assert_eq!(after["driver"], "headless");
        assert_eq!(after["state"], "idle");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn runtime_sessions_terminal_detach_keeps_session_idle_resumable() {
        let db = DbHandle::new_memory().unwrap();
        let id = card(&db, "ses_t3");
        let (_dir, panes, terms) = fake_panes().await;
        let (base, _log) = fake_engine().await;
        let tid = attach_terminal(&db, &terms, "u1", &id, 100, 30).await.unwrap()["terminalId"].as_str().unwrap().to_string();
        send_core(&db, &terms, "u1", &id, "fix the bot header", &base, |_| true).await.unwrap();
        let seq_attached = events_poll(&db, &terms, "u1", &id, 0, 0, &base, None).await.unwrap()["seq"].as_u64().unwrap();
        let out = detach_terminal(&db, &terms, "u1", &id).await.unwrap();
        let session = &out["session"];
        assert_eq!(session["state"], "idle");
        assert_eq!(session["resumable"], true);
        assert_eq!(session["driver"], "headless");
        assert!(session["terminalId"].is_null());
        assert!(panes.typed(&tid).is_none(), "a terminal this API started is closed");
        // The last screen is one terminal_excerpt item, after everything sent before.
        let ev = events_poll(&db, &terms, "u1", &id, seq_attached, 0, &base, None).await.unwrap();
        let items = ev["items"].as_array().unwrap();
        assert_eq!(items.len(), 1, "{ev}");
        assert_eq!(items[0]["kind"], "terminal_excerpt");
        assert_eq!(items[0]["text"], "> fix the bot header\n>");
        assert!(items[0]["seq"].as_u64().unwrap() > seq_attached);
        assert!(ev["screen"].is_null());
        // Detach again: nothing to do, still idle.
        assert_eq!(detach_terminal(&db, &terms, "u1", &id).await.unwrap()["session"]["state"], "idle");

        // A terminal the user already had ("/" list): the CLI is typed into it, and detach leaves it open.
        let own = terms.create(agent_request(&["zsh".to_string()], "/", "zsh", 80, 24), None).await.unwrap();
        let bound = bind_terminal(&db, &terms, "u1", &id, &own).await.unwrap();
        assert_eq!(bound["terminalId"], own.as_str());
        assert_eq!(bound["session"]["driver"], "terminal");
        let typed = panes.typed(&own).unwrap();
        assert!(typed.ends_with('\r') && typed.contains("claude"), "{typed}");
        detach_terminal(&db, &terms, "u1", &id).await.unwrap();
        assert!(panes.typed(&own).is_some(), "the user's terminal stays open");
        assert_eq!(
            bind_terminal(&db, &terms, "u1", &id, "no-such-terminal").await.unwrap_err().0,
            StatusCode::NOT_FOUND
        );
    }

    #[tokio::test]
    async fn runtime_sessions_terminal_state_change_bumps_seq() {
        let db = DbHandle::new_memory().unwrap();
        crate::project_session_routes::register_owner(&db, "ses_t4", "u1").unwrap();
        let out = create_or_resume(&db, "u1", &body("claude", "ses_t4"), registry(), |_| true).unwrap();
        let id = out["session"]["id"].as_str().unwrap().to_string();
        let terms = no_terminals();
        let (base, _log) = fake_engine().await;
        let s0 = events_poll(&db, &terms, "u1", &id, 0, 0, &base, None).await.unwrap()["seq"].as_u64().unwrap();
        // A poll waiting past s0 wakes on a state change with no new item.
        let waiting = {
            let (db, terms, id, base) = (db.clone(), terms.clone(), id.clone(), base.clone());
            tokio::spawn(async move {
                let started = std::time::Instant::now();
                let ev = events_poll(&db, &terms, "u1", &id, s0, 20_000, &base, None).await.unwrap();
                (ev, started.elapsed())
            })
        };
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        mark_live(&db, "u1", &id).unwrap();
        let (ev, took) = waiting.await.unwrap();
        assert_eq!(ev["state"], "live");
        let s1 = ev["seq"].as_u64().unwrap();
        assert!(s1 > s0, "seq moves on a state change: {s0} -> {s1}");
        // The poll waits up to 20 s; returning well before that is the wake. 2 s was
        // below what a loaded full `cargo test` run takes for the snapshots (2.9-5.5 s seen).
        assert!(took < std::time::Duration::from_secs(10), "woken, not timed out: {took:?}");
        let stopped = mark_stopped(&db, "u1", &id).unwrap();
        assert!(stopped["session"]["seq"].as_u64().unwrap() > s1);
        // A write that changes nothing watched leaves seq alone.
        let same = set_look(&db, "u1", &id, "terminal").unwrap();
        assert_eq!(same["session"]["seq"], stopped["session"]["seq"]);
        // Items keep their seq once sent; later items number above every envelope.
        let record = json!({ "childSeen": 3, "seqMarks": [0, 2], "excerpts": [] });
        let items = merged_items(vec![json!({}), json!({}), json!({})], &record);
        let seqs: Vec<u64> = items.iter().map(|i| i["seq"].as_u64().unwrap()).collect();
        assert_eq!(seqs, [2, 3, 5]);
        assert_eq!(seq_of(&json!({ "itemsSeen": 3, "seqMarks": [0, 2] })), 5);
        assert!(merged_items(vec![json!({})], &record).is_empty(), "a short engine read sends nothing");
    }

    /// A busy terminal (a program holds the tty foreground) is never typed
    /// into; the same terminal with no program in front takes the command.
    /// The "shell" is a python process on a pty whose foreground group is
    /// handed to a child, which is what a running program looks like to `ps`.
    #[cfg(unix)]
    #[tokio::test]
    async fn runtime_sessions_terminal_busy_refused() {
        use std::io::BufRead;
        // A raw string: `\` line continuations would strip the Python indentation.
        let script = r#"import os,pty,sys,time
pid,fd=pty.fork()
if pid==0:
    kid=os.fork()
    if kid==0:
        os.setpgid(0,0)
        time.sleep(60)
        os._exit(0)
    time.sleep(0.3)
    os.tcsetpgrp(0,kid)
    print('ready',flush=True)
    time.sleep(60)
    os._exit(0)
print(pid,flush=True)
time.sleep(60)
"#;
        let mut shell = std::process::Command::new("python3").args(["-c", script]).stdout(std::process::Stdio::piped()).spawn().unwrap();
        let mut lines = std::io::BufReader::new(shell.stdout.take().unwrap()).lines();
        let pid: u32 = lines.next().unwrap().unwrap().trim().parse().unwrap();
        tokio::time::sleep(std::time::Duration::from_millis(1000)).await;

        let db = DbHandle::new_memory().unwrap();
        let id = card(&db, "ses_busy");
        let (_dir, panes, terms) = fake_panes().await;
        panes.terms.lock().unwrap().insert("t-busy".into(), (vec![], String::new()));
        panes.pids.lock().unwrap().insert("t-busy".into(), pid);
        let err = bind_terminal(&db, &terms, "u1", &id, "t-busy").await.unwrap_err();
        // Reap the helper before asserting so a failure leaves nothing behind.
        let busy = (err.0, err.1["error"].clone());
        let typed = panes.typed("t-busy");
        let _ = shell.kill();
        let _ = shell.wait();
        assert_eq!(busy, (StatusCode::CONFLICT, json!("terminal_busy")));
        assert_eq!(typed.as_deref(), Some(""), "nothing was typed into the busy terminal");
        assert_eq!(get_one(&db, "u1", &id).unwrap()["driver"], "headless");

        // No pid known (null): the engine cannot tell, so the command goes in.
        panes.terms.lock().unwrap().insert("t-free".into(), (vec![], String::new()));
        let out = bind_terminal(&db, &terms, "u1", &id, "t-free").await.unwrap();
        assert_eq!(out["session"]["driver"], "terminal");
        assert!(!panes.typed("t-free").unwrap().is_empty());
    }
}
