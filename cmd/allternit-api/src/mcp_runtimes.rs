//! The runtimes MCP server: `mcp.allternit.com/mcp/runtimes` (contract
//! `handoffs/runtime-views-everywhere-2026-12-03/CONTRACT-mcp-runtimes.md` §D,
//! D-c, D-picks, "Note for step 16").
//!
//! It exposes the owner's runtime sessions (Claude Code, Codex, … working in a
//! chat; see [`crate::runtime_sessions`]) as MCP tools, and the runtime card
//! (`ui://allternit/runtime-card.v1.html`) as an MCP App resource.
//!
//! * **Scope.** An outside OAuth client needs a token with `aud` = this
//!   server's URL and the scope `runtimes:act` (separate from `agents:read`
//!   and `bots:act`). A token without it is refused (403 + RFC 9728
//!   challenge). An enterprise API key needs `runtimes:act` (or `*`) too.
//! * **Owner.** Every tool runs as the caller through the runtime-sessions
//!   routes themselves (dispatched in-process), so their owner checks hold:
//!   a session or host the caller does not own is "not found".
//! * **Outside starts need approval (D-picks).** A `start_runtime_session` from
//!   an outside client (OAuth client or API key) that would start a NEW
//!   session writes a Ready for you item (`ready_action`, source and
//!   `runtimeStart.kind` = `runtime_start`) and answers a pending state. Nothing
//!   starts. Approving it in Ready for you starts the session right away, as
//!   the owner, with the approved runtime, host and folder ([`start_approved`]),
//!   uses the approval up and records the new session id on the item
//!   (`runtimeStart.sessionId`). The client's next identical start then finds
//!   that session and resumes it (the retry's own `cwd` is ignored). Continuing
//!   a session the owner already has (same host and runtime, or by
//!   `runtimeSessionId`) needs no approval.
//! * **Built-in connector (D-c).** In Allternit's own clients the app bridge
//!   (`POST /api/mcp/apps`) answers connector id [`CONNECTOR_ID`] in-process
//!   through [`bridge`]: no `mcp_connectors` row, only app-visible tools, and
//!   the caller must own the runtime session named in the call (403 if not).
//!   The owner acting in their own card is first-party: no approval.
//! * **Person proof through the bridge (gap A).** The in-process calls carry
//!   the incoming request's proof and machine-marker headers ([`Origin`]), so
//!   the respond route's `human_gate` (and the window routes' first-party
//!   check) see the owner's own session under authority enforce. Nothing is
//!   minted: no proof in, no proof through. A bridge call that came with an
//!   outside client's OAuth token or an API key is that outside client
//!   (`client` set), so `runtime_session_respond` answers `human_only`.

use std::sync::Arc;

use axum::{
    body::Body,
    extract::{Extension, State},
    http::{header, HeaderMap, Method, Request, StatusCode},
    response::{IntoResponse, Response},
    routing::post,
    Json, Router,
};
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};
use tower::ServiceExt;

use crate::auth::{is_clerk_issuer, AuthConfig, AuthUser, JwksManager};
use crate::cli_catalog::RuntimeEntry;
use crate::enterprise_auth::CredentialContext;
use crate::mcp_agents::{challenge_value_for, peek_claims, public_mcp_url, McpTokenError, MCP_APP_MIME};
use crate::mcp_apps::AppsError;
use crate::AppState;

/// OAuth scope an outside client needs.
pub const RUNTIMES_SCOPE: &str = "runtimes:act";
/// Connector id the app bridge answers in-process (never a `mcp_connectors` row).
pub const CONNECTOR_ID: &str = "allternit-runtimes";
/// The card resource (contract §C).
pub const CARD_URI: &str = "ui://allternit/runtime-card.v1.html";
/// Same card, named without the extension.
const CARD_URI_SHORT: &str = "ui://allternit/runtime-card.v1";
/// Ready for you source / kind of an outside start request.
pub const START_KIND: &str = "runtime_start";
const CARD_HTML: &str = include_str!("../assets/runtime-card.v1.html");
const SERVER_NAME: &str = "allternit-runtimes";
pub const SERVER_INSTRUCTIONS: &str = "Coding CLIs (Claude Code, Codex, Kimi, ...) running on the user's own computer. \
list_runtimes shows what is set up. open_runtime_session shows a session the user already has; \
start_runtime_session starts one in a chat (from an outside app the user must approve it in Ready for you first). \
send_to_runtime_session sends text to the CLI; stop_runtime_session stops the turn.";
/// Longest events wait the server holds (the card asks for 25 s).
const MAX_WAIT_MS: u64 = 25_000;
/// An approval or pending request older than this is not reused.
const GATE_WINDOW_DAYS: i64 = 7;

// ─── URLs and OAuth metadata ───────────────────────────────────────────────────

/// The OAuth resource (and expected `aud`): `<MCP_PUBLIC_URL>/runtimes`.
pub fn resource_url() -> String {
    format!("{}/runtimes", public_mcp_url().trim_end_matches('/'))
}

pub fn protected_resource_metadata() -> Value {
    json!({
        "resource": resource_url(),
        "authorization_servers": [crate::mcp_agents::oauth_issuer()],
        "scopes_supported": [RUNTIMES_SCOPE],
        "bearer_methods_supported": ["header"],
        "resource_name": "Allternit runtimes"
    })
}

/// True for a `.well-known` path suffix naming this server (`mcp/runtimes`).
pub fn is_resource_path(rest: &str) -> bool {
    rest.trim_matches('/').ends_with("mcp/runtimes") || rest.trim_matches('/') == "runtimes"
}

/// True for the HTTP path of this server.
pub fn is_server_path(path: &str) -> bool {
    path.trim_end_matches('/') == "/mcp/runtimes"
}

// ─── Descriptors ───────────────────────────────────────────────────────────────

fn annotations(read_only: bool) -> Value {
    json!({
        "readOnlyHint": read_only,
        "destructiveHint": false,
        "idempotentHint": read_only,
        "openWorldHint": false
    })
}

fn ui_meta(visibility: &[&str], card: bool) -> Value {
    let mut ui = json!({ "visibility": visibility });
    let mut meta = json!({});
    if card {
        ui["resourceUri"] = json!(CARD_URI);
        meta["ui/resourceUri"] = json!(CARD_URI);
    }
    meta["ui"] = ui;
    meta
}

fn session_arg() -> Value {
    json!({ "type": "string", "description": "The runtime session id (rs_...)." })
}

pub fn tool_descriptors() -> Vec<Value> {
    vec![
        json!({
            "name": "list_runtimes",
            "title": "List runtimes",
            "description": "The coding CLIs Allternit can run on the user's computer, with whether each is installed and signed in.",
            "inputSchema": { "type": "object", "properties": {}, "additionalProperties": false },
            "annotations": annotations(false),
            "_meta": ui_meta(&["model"], false)
        }),
        json!({
            "name": "open_runtime_session",
            "title": "Open a runtime session",
            "description": "Show a runtime session the user already has, by runtimeSessionId, or by runtimeId + hostSessionId (brings that chat's card back). Never starts a new one.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "runtimeSessionId": session_arg(),
                    "runtimeId": { "type": "string" },
                    "hostSessionId": { "type": "string" },
                    "hostKind": { "type": "string", "enum": ["chat", "bot_thread", "project_thread", "code"] }
                },
                "additionalProperties": false
            },
            "annotations": annotations(false),
            "_meta": ui_meta(&["model"], true)
        }),
        json!({
            "name": "start_runtime_session",
            "title": "Start a runtime session",
            "description": "Start (or bring back) a runtime in one of the user's chats. From an outside app a new start waits for the user's approval in Ready for you; call again with the same arguments after they approve.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "runtimeId": { "type": "string" },
                    "hostSessionId": { "type": "string" },
                    "hostKind": { "type": "string", "enum": ["chat", "bot_thread", "project_thread", "code"] },
                    "cwd": { "type": "string" }
                },
                "required": ["runtimeId", "hostSessionId"],
                "additionalProperties": false
            },
            "annotations": annotations(false),
            "_meta": ui_meta(&["model"], true)
        }),
        json!({
            "name": "send_to_runtime_session",
            "title": "Send to a runtime",
            "description": "Send text to the runtime session's CLI (its terminal when one is attached, else a headless turn).",
            "inputSchema": {
                "type": "object",
                "properties": { "runtimeSessionId": session_arg(), "text": { "type": "string" } },
                "required": ["runtimeSessionId", "text"],
                "additionalProperties": false
            },
            "annotations": annotations(false),
            "_meta": ui_meta(&["model", "app"], false)
        }),
        json!({
            "name": "stop_runtime_session",
            "title": "Stop a runtime turn",
            "description": "Stop the current turn. The session goes idle and can be picked up again.",
            "inputSchema": {
                "type": "object",
                "properties": { "runtimeSessionId": session_arg() },
                "required": ["runtimeSessionId"],
                "additionalProperties": false
            },
            "annotations": annotations(false),
            "_meta": ui_meta(&["model", "app"], false)
        }),
        json!({
            "name": "runtime_session_events",
            "title": "Runtime session events",
            "description": "Long poll: the session's items after sinceSeq.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "runtimeSessionId": session_arg(),
                    "sinceSeq": { "type": "integer", "minimum": 0 },
                    "waitMs": { "type": "integer", "minimum": 0, "maximum": MAX_WAIT_MS }
                },
                "required": ["runtimeSessionId"],
                "additionalProperties": false
            },
            "annotations": annotations(true),
            "_meta": ui_meta(&["app"], false)
        }),
        json!({
            "name": "runtime_session_set_look",
            "title": "Set the card look",
            "description": "Switch the card between the terminal, desktop and Live window looks, or set a vendor bot's avatar (official, fighter or <packId>/<spriteId>). Send look, avatar or both.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "runtimeSessionId": session_arg(),
                    "look": { "type": "string", "enum": ["terminal", "desktop", "window"] },
                    "avatar": { "type": "string", "maxLength": 129 }
                },
                "required": ["runtimeSessionId"],
                "additionalProperties": false
            },
            "annotations": annotations(false),
            "_meta": ui_meta(&["app"], false)
        }),
        json!({
            "name": "runtime_session_terminal",
            "title": "Open in terminal",
            "description": "Attach a real terminal to the session (the CLI resumes there). Returns terminalId.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "runtimeSessionId": session_arg(),
                    "cols": { "type": "integer", "minimum": 20, "maximum": 500 },
                    "rows": { "type": "integer", "minimum": 5, "maximum": 300 }
                },
                "required": ["runtimeSessionId"],
                "additionalProperties": false
            },
            "annotations": annotations(false),
            "_meta": ui_meta(&["app"], false)
        }),
        // Vendor bot cards (CONTRACT-vendor-bot-cards.md 4c). App only, and each
        // refuses an outside client itself: `handle_rpc` does not check visibility.
        json!({
            "name": "runtime_session_connect",
            "title": "Connect a vendor bot",
            "description": "On a vendor bot card: sign in, check the account again, pick which vendor bot to use, reopen the vendor app, or show its minimized window.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "runtimeSessionId": session_arg(),
                    "action": { "type": "string", "enum": ["sign_in", "check", "pick_agent", "relaunch_app", "show_window"] },
                    "externalAgentId": { "type": "string", "maxLength": 200 }
                },
                "required": ["runtimeSessionId", "action"],
                "additionalProperties": false
            },
            "annotations": annotations(false),
            "_meta": ui_meta(&["app"], false)
        }),
        json!({
            "name": "runtime_session_respond",
            "title": "Answer an approval",
            "description": "Answer an approval on a vendor bot card. A person only: every host shows its own confirm first, and outside apps, API keys and bots are refused (human_only).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "runtimeSessionId": session_arg(),
                    "approvalId": { "type": "string" },
                    "optionId": { "type": "string", "description": "allow_once, allow_always, deny or opt_<n>." }
                },
                "required": ["runtimeSessionId", "approvalId", "optionId"],
                "additionalProperties": false
            },
            "annotations": annotations(false),
            "_meta": ui_meta(&["app"], false)
        }),
        json!({
            "name": "runtime_session_window",
            "title": "Live window frame",
            "description": "The newest frame of a vendor bot's Live window (a JPEG image), or nothing when no frame is newer than after. Long poll up to waitMs.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "runtimeSessionId": session_arg(),
                    "after": { "type": "integer", "minimum": 0 },
                    "waitMs": { "type": "integer", "minimum": 0, "maximum": crate::runtime_session_gateway::MAX_WINDOW_WAIT_MS }
                },
                "required": ["runtimeSessionId"],
                "additionalProperties": false
            },
            "annotations": annotations(true),
            "_meta": ui_meta(&["app"], false)
        }),
        json!({
            "name": "runtime_session_window_input",
            "title": "Type into the Live window",
            "description": "Mouse, key and text input into a vendor bot's Live window, while the person is looking at it (rev = the frame they see).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "runtimeSessionId": session_arg(),
                    "rev": { "type": "integer", "minimum": 0 },
                    "interacting": { "type": "boolean" },
                    "events": { "type": "array", "maxItems": 64, "items": { "type": "object" } }
                },
                "required": ["runtimeSessionId", "rev", "interacting", "events"],
                "additionalProperties": false
            },
            "annotations": annotations(false),
            "_meta": ui_meta(&["app"], false)
        }),
        json!({
            "name": "runtime_session_chain",
            "title": "Pause or resume a chain",
            "description": "On a vendor bot card: pause or resume a task chain that bot is part of. A person only (outside apps, API keys and bots are refused).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "runtimeSessionId": session_arg(),
                    "action": { "type": "string", "enum": ["pause", "resume"] },
                    "chainId": { "type": "string", "maxLength": 80, "description": "The chain id, like tr_01." }
                },
                "required": ["runtimeSessionId", "action", "chainId"],
                "additionalProperties": false
            },
            "annotations": annotations(false),
            "_meta": ui_meta(&["app"], false)
        }),
        json!({
            "name": "runtime_session_allows",
            "title": "List standing rules",
            "description": "On a vendor bot card: list the standing \"Always allow\" rules for that bot. A person only (outside apps, API keys and bots are refused).",
            "inputSchema": {
                "type": "object",
                "properties": { "runtimeSessionId": session_arg() },
                "required": ["runtimeSessionId"],
                "additionalProperties": false
            },
            "annotations": annotations(true),
            "_meta": ui_meta(&["app"], false)
        }),
        json!({
            "name": "runtime_session_allow_revoke",
            "title": "Revoke a standing rule",
            "description": "On a vendor bot card: revoke one standing \"Always allow\" rule. A person only (outside apps, API keys and bots are refused).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "runtimeSessionId": session_arg(),
                    "allowId": { "type": "string", "maxLength": 80, "description": "The allow id, like alw_01." }
                },
                "required": ["runtimeSessionId", "allowId"],
                "additionalProperties": false
            },
            "annotations": annotations(false),
            "_meta": ui_meta(&["app"], false)
        }),
    ]
}

fn descriptor(name: &str) -> Option<Value> {
    tool_descriptors().into_iter().find(|t| t["name"] == name)
}

pub fn resource_descriptors() -> Vec<Value> {
    vec![json!({
        "uri": CARD_URI,
        "name": "runtime-card",
        "title": "Runtime card",
        "description": "A coding CLI's session as a live card.",
        "mimeType": MCP_APP_MIME
    })]
}

pub fn read_resource(uri: &str) -> Option<Value> {
    if uri != CARD_URI && uri != CARD_URI_SHORT {
        return None;
    }
    Some(json!({
        "contents": [{
            "uri": CARD_URI,
            "mimeType": MCP_APP_MIME,
            "text": CARD_HTML,
            "_meta": { "ui": { "csp": { "connectDomains": [], "resourceDomains": [] }, "prefersBorder": true } }
        }]
    }))
}

// ─── Runtime facts for the card ────────────────────────────────────────────────

/// The one install command field the card reads (`runtime.installCommand`):
/// a plain command for catalog tools with a direct recipe (npm / uv / brew /
/// script). Tools the Factory harness installs have none; their card's Set up
/// action installs them.
pub(crate) fn install_command(entry: &RuntimeEntry) -> Option<String> {
    let tool = crate::cli_catalog::find(entry.tool.as_deref()?)?;
    let r = tool.install.as_ref()?;
    if r.harness.is_some() {
        return None;
    }
    let extra = |cmd: &mut Vec<String>| cmd.extend(r.extra_args.iter().cloned());
    let mut cmd: Vec<String> = Vec::new();
    match r.method.as_deref()? {
        "npm" => {
            let package = r.package.as_ref()?;
            cmd.extend(["npm", "install", "-g"].map(String::from));
            extra(&mut cmd);
            cmd.push(match &r.pinned_version {
                Some(pin) => format!("{package}@{pin}"),
                None => package.clone(),
            });
        }
        "uv" => {
            let package = r.package.as_ref()?;
            cmd.extend(["uv", "tool", "install"].map(String::from));
            extra(&mut cmd);
            cmd.push(match &r.pinned_version {
                Some(pin) => format!("{package}=={pin}"),
                None => package.clone(),
            });
        }
        "brew" => {
            cmd.extend(["brew", "install"].map(String::from));
            if r.cask {
                cmd.push("--cask".into());
            }
            extra(&mut cmd);
            cmd.push(r.package.clone()?);
        }
        "script" => {
            let url = r.url.as_ref().filter(|u| u.starts_with("https://"))?;
            return Some(format!("curl -fsSL {url} | bash"));
        }
        _ => return None,
    }
    Some(cmd.join(" "))
}

fn runtime_entry(id: &str) -> Option<&'static RuntimeEntry> {
    crate::cli_catalog::runtime_registry().get(id)
}

/// The card's `runtime` object: the catalog entry (look tokens, connect,
/// desktopApp, …) plus `installCommand`.
pub(crate) fn runtime_view(id: &str) -> Value {
    let Some(entry) = runtime_entry(id) else {
        return json!({ "id": id });
    };
    let mut v = serde_json::to_value(entry).unwrap_or_else(|_| json!({ "id": entry.id, "name": entry.name }));
    v["installCommand"] = install_command(entry).map(Value::from).unwrap_or(Value::Null);
    v
}

fn connect_kind(entry: &RuntimeEntry) -> String {
    if let Some(kind) = entry.connect.as_ref().and_then(|c| c.get("kind")).and_then(Value::as_str) {
        return kind.to_string();
    }
    match entry.adapter.kind.as_str() {
        "unsupported" => "launch".into(),
        "native" => "none".into(),
        _ => "cli".into(),
    }
}

// ─── In-process calls to the runtime-sessions routes ───────────────────────────

fn as_user(user_id: &str) -> AuthUser {
    AuthUser {
        user_id: user_id.to_string(),
        email: None,
        name: None,
        avatar_url: None,
        tenant_id: None,
        organization_id: None,
        organization_role: None,
        organization_slug: None,
    }
}

/// Ids that go into a route path or query: `rs_…`, `ses_…`. Anything else is
/// refused so an argument can never reach another route.
fn safe_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 128 && id.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.')) && !id.contains("..")
}

/// Headers an in-process call carries over from the request that made it:
/// the person proofs (`authorization`, `x-allternit-human-proof`) and every
/// machine marker (so a machine caller is still refused, never upgraded).
const CARRIED_HEADERS: [&str; 6] = [
    "authorization",
    crate::subscription_routes::HUMAN_PROOF_HEADER,
    "x-allternit-internal-token",
    crate::mcp_edge_relay::CLIENT_HEADER,
    "x-allternit-run-id",
    "x-allternit-agent-id",
];

/// Who is behind a tool call (gap A): the incoming request's proof headers,
/// its API key, and whether it was an outside client. The default is a call
/// with no request behind it (no proof).
#[derive(Clone, Debug, Default)]
pub(crate) struct Origin {
    headers: HeaderMap,
    credential: Option<CredentialContext>,
    /// An outside client: its OAuth client id, or `api-key:<id>`.
    client: Option<String>,
}

impl Origin {
    /// From the owner's request (the app bridge, `POST /mcp/runtimes`).
    pub(crate) fn from_request(headers: &HeaderMap, oauth: Option<&crate::auth::OAuthAccessToken>, credential: Option<&CredentialContext>) -> Self {
        let mut carried = HeaderMap::new();
        for name in CARRIED_HEADERS {
            for value in headers.get_all(name) {
                carried.append(header::HeaderName::from_static(name), value.clone());
            }
        }
        let client = oauth.map(|t| t.client.clone()).or_else(|| credential.map(|c| format!("api-key:{}", c.credential_id)));
        Origin { headers: carried, credential: credential.cloned(), client }
    }

    /// A call the cloud edge relayed (`/webhooks/mcp-edge/runtimes`): always an
    /// outside client, with no proof headers and no API key of its own.
    pub(crate) fn outside(client: String) -> Self {
        Origin { headers: HeaderMap::new(), credential: None, client: Some(client) }
    }
}

/// One request to `runtime_sessions_router` as `user_id`: the same handlers,
/// owner checks and refusals as `/api/v1/runtime-sessions*`.
async fn api(state: &Arc<AppState>, user_id: &str, method: Method, uri: &str, body: Option<Value>) -> (StatusCode, Value) {
    api_from(state, user_id, &Origin::default(), method, uri, body).await
}

/// [`api`] carrying the origin's proof headers and API key, so the route's
/// own person and first-party checks judge the real caller.
async fn api_from(state: &Arc<AppState>, user_id: &str, origin: &Origin, method: Method, uri: &str, body: Option<Value>) -> (StatusCode, Value) {
    let mut builder = Request::builder().method(method).uri(uri).extension(as_user(user_id));
    if let Some(c) = &origin.credential {
        builder = builder.extension(c.clone());
    }
    if let Some(h) = builder.headers_mut() {
        h.extend(origin.headers.clone());
    }
    let body = match body {
        Some(b) => {
            builder = builder.header(header::CONTENT_TYPE, "application/json");
            Body::from(b.to_string())
        }
        None => Body::empty(),
    };
    let Ok(request) = builder.body(body) else {
        return (StatusCode::BAD_REQUEST, json!({ "error": "bad_request", "message": "Bad runtime session request." }));
    };
    let response = crate::runtime_sessions::runtime_sessions_router()
        .with_state(state.clone())
        .oneshot(request)
        .await
        .unwrap_or_else(|never| match never {});
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), 8 << 20).await.unwrap_or_default();
    (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
}

fn tool_error(text: impl Into<String>) -> Value {
    json!({ "content": [{ "type": "text", "text": text.into() }], "isError": true })
}

fn tool_ok(text: impl Into<String>, structured: Value) -> Value {
    json!({ "content": [{ "type": "text", "text": text.into() }], "structuredContent": structured })
}

fn card_result(text: String, structured: Value) -> Value {
    let mut result = tool_ok(text, structured);
    result["_meta"] = json!({ "ui": { "resourceUri": CARD_URI } });
    result
}

/// A route answer as a tool result: 2xx → structured content, else the
/// route's own message as a tool error.
fn from_route((status, body): (StatusCode, Value), text: &str) -> Value {
    if status.is_success() {
        tool_ok(text, body)
    } else {
        let msg = body["message"].as_str().or(body["error"].as_str()).unwrap_or("The runtime session refused that.");
        tool_error(msg.to_string())
    }
}

/// The card for one session answer (`{session, resumed?}`).
fn card_from_route((status, body): (StatusCode, Value)) -> Value {
    if !status.is_success() {
        return from_route((status, body), "");
    }
    let session = body["session"].clone();
    let runtime_id = session["runtimeId"].as_str().unwrap_or_default();
    let name = session["name"].as_str().unwrap_or(runtime_id);
    let state = session["state"].as_str().unwrap_or("idle");
    card_result(
        format!("{name}: {state}."),
        json!({ "session": session, "runtime": runtime_view(runtime_id), "items": [], "resumed": body["resumed"] }),
    )
}

fn str_arg<'a>(args: &'a Value, key: &str) -> Option<&'a str> {
    args.get(key).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty())
}

fn session_id_arg(args: &Value) -> Result<&str, Value> {
    match str_arg(args, "runtimeSessionId") {
        Some(id) if safe_id(id) => Ok(id),
        Some(_) => Err(tool_error("That runtimeSessionId is not valid.")),
        None => Err(tool_error("runtimeSessionId is required.")),
    }
}

/// The caller's existing session on (`host`, `runtime`), if any. `Err` = the
/// host is not the caller's (or the route refused).
async fn existing_session(state: &Arc<AppState>, user_id: &str, host: &str, runtime: &RuntimeEntry) -> Result<Option<Value>, Value> {
    let (status, body) = api(state, user_id, Method::GET, &format!("/runtime-sessions?host={host}"), None).await;
    if !status.is_success() {
        return Err(from_route((status, body), ""));
    }
    Ok(body["sessions"]
        .as_array()
        .and_then(|s| s.iter().find(|r| r["runtimeId"] == runtime.id.as_str()).cloned()))
}

fn create_body(runtime: &RuntimeEntry, host: &str, kind: &str, cwd: Option<&str>) -> Value {
    let mut body = json!({ "runtimeId": runtime.id, "host": { "sessionId": host, "kind": kind } });
    if let Some(cwd) = cwd {
        body["cwd"] = json!(cwd);
    }
    body
}

fn host_args(args: &Value) -> Result<(&str, &str), Value> {
    let host = str_arg(args, "hostSessionId").ok_or_else(|| tool_error("hostSessionId is required."))?;
    if !safe_id(host) {
        return Err(tool_error("That hostSessionId is not valid."));
    }
    Ok((host, str_arg(args, "hostKind").unwrap_or("chat")))
}

fn runtime_arg(args: &Value) -> Result<&'static RuntimeEntry, Value> {
    let id = str_arg(args, "runtimeId").ok_or_else(|| tool_error("runtimeId is required."))?;
    runtime_entry(id).ok_or_else(|| tool_error(format!("No runtime called {id}. Call list_runtimes.")))
}

// ─── Outside starts: approval in Ready for you ─────────────────────────────────

#[derive(Debug, PartialEq)]
pub(crate) enum Gate {
    /// Approved and now used up: start with the approved request.
    Approved { cwd: Option<String> },
    /// Waiting in Ready for you (`ready:<id>`).
    Pending { id: String, seq: i64 },
    /// The owner declined it (used up; asking again makes a new request).
    Denied,
}

fn mark_used(conn: &Connection, id: &str) -> rusqlite::Result<bool> {
    let n = conn.execute(
        "UPDATE inbox_items SET metadata = json_set(metadata, '$.runtimeStart.usedAt', ?1)
         WHERE id = ?2 AND json_extract(metadata, '$.runtimeStart.usedAt') IS NULL",
        params![chrono::Utc::now().to_rfc3339(), id],
    )?;
    Ok(n == 1)
}

/// An outside client asks to start `runtime` in `host`: find the request's
/// Ready for you item (approved, waiting or declined), or write a new one.
pub(crate) fn outside_start_gate(
    conn: &Connection,
    owner: &str,
    client: &str,
    runtime: &RuntimeEntry,
    host: &str,
    kind: &str,
    cwd: Option<&str>,
) -> Result<Gate, String> {
    let since = (chrono::Utc::now() - chrono::Duration::days(GATE_WINDOW_DAYS)).to_rfc3339();
    let row: Option<(String, String, Option<String>)> = conn
        .query_row(
            "SELECT id, status, metadata FROM inbox_items
             WHERE user_id = ?1 AND type = ?2
               AND json_extract(metadata, '$.source') = ?3
               AND json_extract(metadata, '$.runtimeStart.runtimeId') = ?4
               AND json_extract(metadata, '$.runtimeStart.hostSessionId') = ?5
               AND json_extract(metadata, '$.runtimeStart.usedAt') IS NULL
               AND created_at >= ?6
             ORDER BY created_at DESC LIMIT 1",
            params![owner, crate::inbox_needs::READY_KIND, START_KIND, runtime.id, host, since],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()
        .map_err(|e| e.to_string())?;
    if let Some((id, status, meta)) = row {
        let meta: Value = meta.and_then(|m| serde_json::from_str(&m).ok()).unwrap_or(Value::Null);
        return match status.as_str() {
            "unread" => Ok(Gate::Pending { id, seq: meta["readySeq"].as_i64().unwrap_or(0) }),
            "approved" => {
                if !mark_used(conn, &id).map_err(|e| e.to_string())? {
                    // Another call used it first.
                    return Ok(Gate::Denied);
                }
                Ok(Gate::Approved { cwd: meta["runtimeStart"]["cwd"].as_str().map(str::to_string) })
            }
            _ => {
                mark_used(conn, &id).map_err(|e| e.to_string())?;
                Ok(Gate::Denied)
            }
        };
    }
    let title = format!("Start {}?", runtime.name);
    let folder = cwd.map(|c| format!(" in {c}")).unwrap_or_default();
    let body = format!(
        "{client} asked to start {}{folder} in one of your chats. Nothing runs until you approve.",
        runtime.name
    );
    let draft = crate::inbox_needs::ReadyDraft {
        title: &title,
        body: &body,
        source: START_KIND,
        ..Default::default()
    };
    let (id, seq) = crate::inbox_needs::insert_ready_action(conn, owner, &draft)?;
    let request = json!({
        "kind": START_KIND,
        "runtimeId": runtime.id,
        "hostSessionId": host,
        "hostKind": kind,
        "cwd": cwd,
        "client": client,
        "usedAt": Value::Null,
    });
    conn.execute(
        "UPDATE inbox_items SET metadata = json_set(metadata, '$.runtimeStart', json(?1)) WHERE id = ?2",
        params![request.to_string(), id],
    )
    .map_err(|e| e.to_string())?;
    Ok(Gate::Pending { id, seq })
}

/// The owner approved a Ready for you item: when it is an outside
/// `runtime_start` request, start that session now, in-process as the owner
/// (the same `runtime_sessions` path a tool call uses), with the approved
/// runtime, host and folder. Uses the approval up first, so a client retry
/// racing the approval starts it at most once; on success the new session id
/// goes into `runtimeStart.sessionId`. `None` = not a runtime start item.
pub(crate) async fn start_approved(state: &Arc<AppState>, owner: &str, row_id: &str) -> Option<Value> {
    let body = {
        let conn = state.db.connect().ok()?;
        let raw: Option<String> = conn
            .query_row(
                "SELECT json_extract(metadata, '$.runtimeStart') FROM inbox_items
                 WHERE id = ?1 AND user_id = ?2 AND type = ?3 AND json_extract(metadata, '$.source') = ?4",
                params![row_id, owner, crate::inbox_needs::READY_KIND, START_KIND],
                |r| r.get(0),
            )
            .optional()
            .ok()
            .flatten();
        let request: Value = serde_json::from_str(&raw?).ok()?;
        let Some(runtime) = request["runtimeId"].as_str().and_then(runtime_entry) else {
            return Some(json!({ "state": "failed", "error": "unknown_runtime" }));
        };
        let host = request["hostSessionId"].as_str().unwrap_or("");
        if !safe_id(host) {
            return Some(json!({ "state": "failed", "error": "bad_host" }));
        }
        if !mark_used(&conn, row_id).unwrap_or(false) {
            // The client's own retry got there first and started it.
            return Some(json!({ "state": "already_started" }));
        }
        let kind = request["hostKind"].as_str().unwrap_or("chat");
        create_body(runtime, host, kind, request["cwd"].as_str())
    };
    let (status, out) = api(state, owner, Method::POST, "/runtime-sessions", Some(body)).await;
    let conn = state.db.connect().ok();
    match out["session"]["id"].as_str().filter(|_| status.is_success()) {
        Some(id) => {
            if let Some(c) = &conn {
                let _ = c.execute(
                    "UPDATE inbox_items SET metadata = json_set(metadata, '$.runtimeStart.sessionId', ?1) WHERE id = ?2 AND user_id = ?3",
                    params![id, row_id, owner],
                );
            }
            Some(json!({ "state": "started", "session": out["session"], "resumed": out["resumed"] }))
        }
        None => {
            // Not started: give the approval back so the client's retry can try again.
            if let Some(c) = &conn {
                let _ = c.execute(
                    "UPDATE inbox_items SET metadata = json_set(metadata, '$.runtimeStart.usedAt', NULL) WHERE id = ?1 AND user_id = ?2",
                    params![row_id, owner],
                );
            }
            Some(json!({ "state": "failed", "error": out.get("error").cloned().unwrap_or(json!(status.as_u16())) }))
        }
    }
}

/// What the card shows while an outside start waits (no session yet).
fn pending_result(runtime: &RuntimeEntry, id: &str, seq: i64) -> Value {
    let message = format!("Waiting for your approval in Ready for you. {} starts only after you approve.", runtime.name);
    card_result(
        format!("Asked the user to approve starting {} in Ready for you. Nothing has started. Call start_runtime_session again with the same arguments after they approve.", runtime.name),
        json!({
            "pending": true,
            "approvalId": format!("ready:{id}"),
            "readySeq": seq,
            "runtime": runtime_view(&runtime.id),
            "session": {
                "id": Value::Null,
                "runtimeId": runtime.id,
                "name": runtime.name,
                "state": "connect",
                "connect": { "reason": "approval_pending", "message": message, "action": { "kind": "none" } },
                "driver": "headless",
                "look": "terminal",
                "looks": []
            },
            "items": []
        }),
    )
}

// ─── Tools ─────────────────────────────────────────────────────────────────────

fn list_runtimes(status: &std::collections::HashMap<String, (bool, bool)>) -> Value {
    let runtimes: Vec<Value> = crate::cli_catalog::runtime_registry()
        .runtimes
        .iter()
        .filter(|r| r.id != "allternit")
        .map(|r| {
            let (installed, signed_in) = crate::cli_catalog::runtime_install_state(r, status);
            let kind = connect_kind(r);
            let runs_here = !matches!(kind.as_str(), "launch" | "channel");
            json!({
                "id": r.id,
                "name": r.name,
                "vendor": r.vendor,
                "connectKind": kind,
                "installed": installed,
                "signedIn": signed_in,
                "ready": runs_here && installed && signed_in,
            })
        })
        .collect();
    let ready = runtimes.iter().filter(|r| r["ready"] == true).count();
    tool_ok(format!("{} runtimes, {ready} ready on this computer.", runtimes.len()), json!({ "runtimes": runtimes }))
}

/// Run one tool as `user_id`. `client` is the outside client behind the call
/// (`None` = the owner's own app or chat).
pub async fn call_tool(state: &Arc<AppState>, user_id: &str, client: Option<&str>, name: &str, args: &Value) -> Value {
    call_tool_from(state, user_id, client, &Origin::default(), name, args).await
}

/// [`call_tool`] for a call made by a request (`origin`): the vendor card
/// tools reach their routes with its proof headers.
pub(crate) async fn call_tool_from(state: &Arc<AppState>, user_id: &str, client: Option<&str>, origin: &Origin, name: &str, args: &Value) -> Value {
    match call_tool_inner(state, user_id, client, origin, name, args).await {
        Ok(v) | Err(v) => v,
    }
}

/// A frame route answer as a tool result: the JPEG as an image block plus
/// `{ frame, rev }`; 204 is `{ frame: null, rev: after }` and no image.
fn frame_result((status, body): (StatusCode, Value), after: u64) -> Value {
    if status == StatusCode::NO_CONTENT || (status.is_success() && body.is_null()) {
        return tool_ok("No newer frame.", json!({ "frame": Value::Null, "rev": after }));
    }
    if !status.is_success() {
        return from_route((status, body), "");
    }
    let rev = body["rev"].as_u64().unwrap_or(after);
    json!({
        "content": [
            { "type": "image", "data": body["data"], "mimeType": body["mime"].as_str().unwrap_or("image/jpeg") },
            { "type": "text", "text": format!("Frame {rev}.") }
        ],
        "structuredContent": { "frame": body, "rev": rev }
    })
}

async fn call_tool_inner(state: &Arc<AppState>, user_id: &str, client: Option<&str>, origin: &Origin, name: &str, args: &Value) -> Result<Value, Value> {
    match name {
        "list_runtimes" => Ok(list_runtimes(&crate::cli_catalog::owner_cli_status().await)),
        "open_runtime_session" => {
            if str_arg(args, "runtimeSessionId").is_some() {
                let id = session_id_arg(args)?;
                return Ok(card_from_route(api(state, user_id, Method::GET, &format!("/runtime-sessions/{id}"), None).await));
            }
            let runtime = runtime_arg(args)?;
            let (host, kind) = host_args(args)?;
            match existing_session(state, user_id, host, runtime).await? {
                // Bring it back: same session, anchor moved to the end of the chat.
                Some(_) => Ok(card_from_route(api(state, user_id, Method::POST, "/runtime-sessions", Some(create_body(runtime, host, kind, None))).await)),
                None => Err(tool_error(format!("There is no {} session in that chat yet. Use start_runtime_session.", runtime.name))),
            }
        }
        "start_runtime_session" => {
            let runtime = runtime_arg(args)?;
            let (host, kind) = host_args(args)?;
            let cwd = str_arg(args, "cwd");
            let Some(client) = client else {
                // The owner's own app: start or bring back.
                return Ok(card_from_route(api(state, user_id, Method::POST, "/runtime-sessions", Some(create_body(runtime, host, kind, cwd))).await));
            };
            if existing_session(state, user_id, host, runtime).await?.is_some() {
                // Continuing a session the owner already has needs no approval;
                // an outside client never changes its folder.
                return Ok(card_from_route(api(state, user_id, Method::POST, "/runtime-sessions", Some(create_body(runtime, host, kind, None))).await));
            }
            let db = state.db.clone();
            let (owner, client, host_s, kind_s, cwd_s) = (user_id.to_string(), client.to_string(), host.to_string(), kind.to_string(), cwd.map(str::to_string));
            let gate = tokio::task::spawn_blocking(move || {
                let conn = db.connect().map_err(|e| e.to_string())?;
                outside_start_gate(&conn, &owner, &client, runtime, &host_s, &kind_s, cwd_s.as_deref())
            })
            .await
            .map_err(|_| tool_error("Could not ask for approval. Try again."))?
            .map_err(|_| tool_error("Could not ask for approval. Try again."))?;
            match gate {
                Gate::Pending { id, seq } => Ok(pending_result(runtime, &id, seq)),
                Gate::Denied => Err(tool_error(format!("The user declined starting {} in Ready for you.", runtime.name))),
                Gate::Approved { cwd } => Ok(card_from_route(
                    api(state, user_id, Method::POST, "/runtime-sessions", Some(create_body(runtime, host, kind, cwd.as_deref()))).await,
                )),
            }
        }
        "send_to_runtime_session" => {
            let id = session_id_arg(args)?;
            let text = args.get("text").and_then(Value::as_str).filter(|t| !t.trim().is_empty()).ok_or_else(|| tool_error("text is required."))?;
            Ok(from_route(api(state, user_id, Method::POST, &format!("/runtime-sessions/{id}/send"), Some(json!({ "text": text }))).await, "Sent."))
        }
        "stop_runtime_session" => {
            let id = session_id_arg(args)?;
            Ok(from_route(api(state, user_id, Method::POST, &format!("/runtime-sessions/{id}/stop"), None).await, "Stopped. The session stays and can be picked up again."))
        }
        "runtime_session_events" => {
            let id = session_id_arg(args)?;
            let since = args.get("sinceSeq").and_then(Value::as_u64).unwrap_or(0);
            let wait = args.get("waitMs").and_then(Value::as_u64).unwrap_or(0).min(MAX_WAIT_MS);
            Ok(from_route(api(state, user_id, Method::GET, &format!("/runtime-sessions/{id}/events?sinceSeq={since}&waitMs={wait}"), None).await, "Events."))
        }
        "runtime_session_set_look" => {
            let id = session_id_arg(args)?;
            let look = match str_arg(args, "look") {
                Some(l) if matches!(l, "terminal" | "desktop" | "window") => Some(l),
                Some(_) => return Err(tool_error("look must be terminal, desktop or window.")),
                None => None,
            };
            let avatar = str_arg(args, "avatar");
            if look.is_none() && avatar.is_none() {
                return Err(tool_error("Send look, avatar or both."));
            }
            let mut patch = json!({});
            if let Some(look) = look {
                patch["look"] = json!(look);
            }
            if let Some(avatar) = avatar {
                patch["avatar"] = json!(avatar);
            }
            Ok(from_route(api_from(state, user_id, origin, Method::PATCH, &format!("/runtime-sessions/{id}"), Some(patch)).await, "Look changed."))
        }
        "runtime_session_terminal" => {
            let id = session_id_arg(args)?;
            let cols = args.get("cols").and_then(Value::as_u64).unwrap_or(100).clamp(20, 500);
            let rows = args.get("rows").and_then(Value::as_u64).unwrap_or(30).clamp(5, 300);
            Ok(from_route(api_from(state, user_id, origin, Method::POST, &format!("/runtime-sessions/{id}/terminal"), Some(json!({ "cols": cols, "rows": rows }))).await, "Terminal attached."))
        }
        "runtime_session_connect" => {
            if client.is_some() {
                return Err(app_only());
            }
            let id = session_id_arg(args)?;
            let action = str_arg(args, "action")
                .filter(|a| matches!(*a, "sign_in" | "check" | "pick_agent" | "relaunch_app" | "show_window"))
                .ok_or_else(|| tool_error("action is sign_in, check, pick_agent, relaunch_app or show_window."))?;
            let mut body = json!({ "action": action });
            if let Some(agent) = str_arg(args, "externalAgentId") {
                body["externalAgentId"] = json!(agent);
            }
            Ok(from_route(api_from(state, user_id, origin, Method::POST, &format!("/runtime-sessions/{id}/connect"), Some(body)).await, "Done."))
        }
        "runtime_session_respond" => {
            // D5: an outside client never answers an approval, whatever its scope.
            if client.is_some() {
                return Err(refused(crate::runtime_session_gateway::HUMAN_ONLY, crate::runtime_session_gateway::HUMAN_ONLY_MESSAGE));
            }
            let id = session_id_arg(args)?;
            let approval = str_arg(args, "approvalId").filter(|a| safe_id(a)).ok_or_else(|| tool_error("approvalId is required."))?;
            let option = str_arg(args, "optionId").ok_or_else(|| tool_error("optionId is required."))?;
            Ok(from_route(
                api_from(state, user_id, origin, Method::POST, &format!("/runtime-sessions/{id}/approvals/{approval}/respond"), Some(json!({ "optionId": option }))).await,
                "Answered.",
            ))
        }
        "runtime_session_chain" => {
            // Human only, like respond: an outside client never pauses a chain.
            if client.is_some() {
                return Err(refused(crate::runtime_session_gateway::HUMAN_ONLY, crate::runtime_session_gateway::HUMAN_ONLY_MESSAGE));
            }
            let id = session_id_arg(args)?;
            let action = str_arg(args, "action").filter(|a| matches!(*a, "pause" | "resume")).ok_or_else(|| tool_error("action is pause or resume."))?;
            let chain = str_arg(args, "chainId").filter(|c| safe_id(c)).ok_or_else(|| tool_error("chainId is required."))?;
            if !chain_is_the_cards(state, user_id, id, chain).await {
                return Err(refused("not_found", "That chain is not this bot's."));
            }
            let uri = format!("/factory/tasks/chains/{chain}/{action}");
            Ok(from_route(factory_route(state, user_id, origin, Method::POST, &uri).await, "Updated."))
        }
        "runtime_session_allows" | "runtime_session_allow_revoke" => {
            // Human only, like respond: an outside client never reads or changes standing rules.
            // The route is owner-only and checks the person proof carried in `origin`.
            if client.is_some() {
                return Err(refused(crate::runtime_session_gateway::HUMAN_ONLY, crate::runtime_session_gateway::HUMAN_ONLY_MESSAGE));
            }
            let id = session_id_arg(args)?;
            if crate::runtime_sessions::get_one(&state.db, user_id, id).is_err() {
                return Err(refused("not_found", "That card is not yours."));
            }
            if name == "runtime_session_allows" {
                return Ok(from_route(api_from(state, user_id, origin, Method::GET, &format!("/runtime-sessions/{id}/allows"), None).await, "Listed."));
            }
            let allow = str_arg(args, "allowId").filter(|a| safe_id(a)).ok_or_else(|| tool_error("allowId is required."))?;
            Ok(from_route(api_from(state, user_id, origin, Method::DELETE, &format!("/runtime-sessions/{id}/allows/{allow}"), None).await, "Revoked."))
        }
        "runtime_session_window_input" => {
            if client.is_some() {
                return Err(app_only());
            }
            let id = session_id_arg(args)?;
            let rev = args.get("rev").and_then(Value::as_u64).ok_or_else(|| tool_error("rev is required."))?;
            let events = args.get("events").filter(|e| e.is_array()).cloned().ok_or_else(|| tool_error("events is required."))?;
            let interacting = args.get("interacting").and_then(Value::as_bool).unwrap_or(false);
            Ok(from_route(
                api_from(state, user_id, origin, Method::POST, &format!("/runtime-sessions/{id}/window/input"), Some(json!({ "rev": rev, "interacting": interacting, "events": events }))).await,
                "Input sent.",
            ))
        }
        "runtime_session_window" => {
            // Frames are first party only (4c): never to an outside client.
            if client.is_some() {
                return Err(app_only());
            }
            let id = session_id_arg(args)?;
            let after = args.get("after").and_then(Value::as_u64).unwrap_or(0);
            let wait = args.get("waitMs").and_then(Value::as_u64).unwrap_or(0).min(crate::runtime_session_gateway::MAX_WINDOW_WAIT_MS);
            Ok(frame_result(api_from(state, user_id, origin, Method::GET, &format!("/runtime-sessions/{id}/window?after={after}&wait={wait}"), None).await, after))
        }
        other => Err(tool_error(format!("Unknown tool: {other}"))),
    }
}

/// A route of the board's task API, in-process, for the owner carrying the
/// request's proof headers (the route's own person check judges the caller).
async fn factory_route(state: &Arc<AppState>, user_id: &str, origin: &Origin, method: Method, uri: &str) -> (StatusCode, Value) {
    let mut builder = Request::builder().method(method).uri(uri).header("x-allternit-user-id", user_id);
    if let Some(h) = builder.headers_mut() {
        h.extend(origin.headers.clone());
    }
    let Ok(request) = builder.body(Body::empty()) else {
        return (StatusCode::BAD_REQUEST, json!({ "error": "bad_request", "message": "Bad chain request." }));
    };
    let response = crate::factory_tasks::router().with_state(state.clone()).oneshot(request).await.unwrap_or_else(|never| match never {});
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), 8 << 20).await.unwrap_or_default();
    (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
}

/// True when some task of `chain` is claimed by this card's bot or waits on
/// this card.
async fn chain_is_the_cards(state: &Arc<AppState>, user_id: &str, session_id: &str, chain: &str) -> bool {
    let Ok(record) = crate::runtime_sessions::get_one(&state.db, user_id, session_id) else { return false };
    let bot = record["gateway"]["vendorBotId"].as_str().map(str::to_string);
    let Ok(events) = crate::cowork_nodes::ledger_events(&state.rails).await else { return false };
    crate::cowork_nodes::user_task_nodes(&events, user_id, None).into_iter().any(|(_, n)| {
        crate::cowork_nodes::state_of(&n, "chain_id") == Some(chain)
            && (bot.as_deref().is_some_and(|b| crate::cowork_nodes::state_of(&n, "claim_owner_id") == Some(b))
                || crate::cowork_nodes::state_of(&n, "chain_waiting_cards").unwrap_or_default().split(',').any(|c| c == session_id))
    })
}

/// A refusal with its code as structured content (`{ error, message }`).
fn refused(code: &str, message: &str) -> Value {
    json!({ "content": [{ "type": "text", "text": message }], "structuredContent": { "error": code, "message": message }, "isError": true })
}

/// The first-party refusal (contract 4c): only the card in an Allternit app.
fn app_only() -> Value {
    refused("first_party_only", "Only the card in an Allternit app can do this.")
}

// ─── App bridge (built-in connector, D-c) ──────────────────────────────────────

/// `POST /api/mcp/apps` for connector id [`CONNECTOR_ID`], answered in-process
/// for the signed-in caller. Only app-visible tools; the caller must own the
/// runtime session the call names (403 otherwise, same answer for "missing").
/// `origin` is the app's own request: its proof headers ride into the routes
/// (gap A), and an OAuth- or API-key-originated call is that outside client.
pub(crate) async fn bridge(state: &Arc<AppState>, user_id: &str, origin: &Origin, method: &str, params: &Value) -> Result<Value, AppsError> {
    match method {
        "tools/list" => Ok(json!({ "tools": tool_descriptors() })),
        "resources/list" => Ok(json!({ "resources": resource_descriptors() })),
        "resources/templates/list" => Ok(json!({ "resourceTemplates": [] })),
        "resources/read" => {
            let uri = params["uri"].as_str().unwrap_or_default();
            read_resource(uri).ok_or_else(|| AppsError::new(StatusCode::NOT_FOUND, "resource_not_found", format!("unknown resource '{uri}'")))
        }
        "tools/call" => {
            let name = params["name"].as_str().unwrap_or_default();
            let tool = descriptor(name).ok_or_else(|| AppsError::new(StatusCode::NOT_FOUND, "tool_not_found", format!("unknown tool '{name}'")))?;
            if !crate::mcp_apps::tool_visible_to_app(&tool) {
                return Err(AppsError::new(StatusCode::FORBIDDEN, "tool_not_visible_to_app", format!("tool '{name}' is not callable from an app")));
            }
            let args = &params["arguments"];
            let not_owner = || AppsError::new(StatusCode::FORBIDDEN, "not_owner", "this runtime session is not yours");
            let id = str_arg(args, "runtimeSessionId").filter(|id| safe_id(id)).ok_or_else(not_owner)?;
            if crate::runtime_sessions::get_one(&state.db, user_id, id).is_err() {
                return Err(not_owner());
            }
            // The owner acting in their own card: first-party, no approval
            // (unless the request itself was an outside client's).
            Ok(call_tool_from(state, user_id, origin.client.as_deref(), origin, name, args).await)
        }
        other => Err(AppsError::new(StatusCode::FORBIDDEN, "action_not_allowed", format!("action '{other}' is not allowed"))),
    }
}

// ─── JSON-RPC ──────────────────────────────────────────────────────────────────

fn rpc_ok(id: Value, result: Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "result": result })
}

fn rpc_err(id: Value, code: i32, message: String) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
}

fn server_spec() -> mcp_protocol::ServerSpec {
    mcp_protocol::ServerSpec {
        name: SERVER_NAME,
        version: env!("CARGO_PKG_VERSION"),
        capabilities: json!({ "tools": { "listChanged": false }, "resources": { "subscribe": false, "listChanged": false } }),
        instructions: Some(SERVER_INSTRUCTIONS),
    }
}

/// The JSON-RPC core for one already-authorized caller.
pub async fn handle_rpc(state: &Arc<AppState>, user_id: &str, client: Option<&str>, req: &Value) -> Option<Value> {
    handle_rpc_from(state, user_id, client, &Origin::default(), req).await
}

/// [`handle_rpc`] for a request (`origin`: its proof headers reach the routes).
pub(crate) async fn handle_rpc_from(state: &Arc<AppState>, user_id: &str, client: Option<&str>, origin: &Origin, req: &Value) -> Option<Value> {
    let id = req.get("id").cloned()?;
    let method = req["method"].as_str().unwrap_or_default();
    let spec = server_spec();
    let era = mcp_protocol::Era::of(method, &req["params"], None);
    if let Some(done) = mcp_protocol::preflight(&spec, &era, &id, method) {
        return Some(done);
    }
    let response = match method {
        "tools/list" => rpc_ok(id, json!({ "tools": tool_descriptors() })),
        "resources/list" => rpc_ok(id, json!({ "resources": resource_descriptors() })),
        "resources/templates/list" => rpc_ok(id, json!({ "resourceTemplates": [] })),
        "resources/read" => {
            let uri = req["params"]["uri"].as_str().unwrap_or_default();
            match read_resource(uri) {
                Some(result) => rpc_ok(id, result),
                None => rpc_err(id, -32002, format!("Resource not found: {uri}")),
            }
        }
        "tools/call" => {
            let name = req["params"]["name"].as_str().unwrap_or_default();
            if descriptor(name).is_none() {
                return Some(mcp_protocol::finish(&spec, &era, method, rpc_err(id, -32602, format!("Unknown tool: {name}"))));
            }
            let args = req["params"].get("arguments").cloned().unwrap_or_else(|| json!({}));
            rpc_ok(id, call_tool_from(state, user_id, client, origin, name, &args).await)
        }
        other => rpc_err(id, -32601, format!("Method not found: {other}")),
    };
    Some(mcp_protocol::finish(&spec, &era, method, response))
}

/// One call for an already-authorized owner (shared with a future cloud edge
/// relay path, which verifies the OAuth token itself).
pub(crate) async fn serve_runtimes_rpc(state: &Arc<AppState>, owner: &str, client: Option<String>, origin: &Origin, req: &Value) -> Response {
    match handle_rpc_from(state, owner, client.as_deref(), origin, req).await {
        Some(body) => crate::mcp_server_routes::rpc_response(req["method"].as_str().unwrap_or_default(), &req["params"], body),
        None => StatusCode::ACCEPTED.into_response(),
    }
}

// ─── Auth ──────────────────────────────────────────────────────────────────────

fn client_label(claims: &Value) -> String {
    ["azp", "client_id", "cid"]
        .iter()
        .find_map(|k| claims[k].as_str())
        .filter(|c| !c.is_empty())
        .unwrap_or("oauth-client")
        .to_string()
}

fn challenge_response(status: StatusCode, body: Value, error: (&str, &str)) -> Response {
    let mut resp = (status, Json(body)).into_response();
    resp.headers_mut().insert(header::WWW_AUTHENTICATE, challenge_value_for(&resource_url(), Some(error)));
    resp
}

fn insufficient_scope() -> Response {
    challenge_response(
        StatusCode::FORBIDDEN,
        json!({ "error": "insufficient_scope", "scope": RUNTIMES_SCOPE }),
        ("insufficient_scope", "runtimes:act is required"),
    )
}

/// How a caller is treated. `Ok(None)` = the owner's own session (desktop,
/// Allternit app session token): first-party. `Ok(Some(client))` = an outside
/// client whose token (or API key) carries `runtimes:act`. `Err` = a ready
/// 401/403 with the RFC 9728 challenge.
pub async fn authorize(
    jwks: &JwksManager,
    config: &AuthConfig,
    headers: &HeaderMap,
    user: &AuthUser,
    credential: Option<&CredentialContext>,
) -> Result<Option<String>, Response> {
    if let Some(c) = credential {
        if !c.allows(RUNTIMES_SCOPE) {
            return Err(insufficient_scope());
        }
        return Ok(Some(format!("api-key:{}", c.credential_id)));
    }
    let Some(token) = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .map(str::trim)
    else {
        return Ok(None);
    };
    let Some(claims) = peek_claims(token) else { return Ok(None) };
    let issuer = claims.get("iss").and_then(Value::as_str).unwrap_or("");
    if claims.get("sid").is_some() || !is_clerk_issuer(issuer, &config.clerk_issuer) {
        return Ok(None);
    }
    match crate::mcp_agents::verify_oauth_claims(jwks, token, config, &resource_url(), RUNTIMES_SCOPE).await {
        Ok((verified, claims)) if verified.user_id == user.user_id => Ok(Some(client_label(&claims))),
        Ok(_) => Err(challenge_response(StatusCode::UNAUTHORIZED, json!({ "error": "invalid_token" }), ("invalid_token", "The access token is invalid"))),
        Err(McpTokenError::Invalid(msg)) => Err(challenge_response(
            StatusCode::UNAUTHORIZED,
            json!({ "error": "invalid_token", "message": msg }),
            ("invalid_token", "The access token is invalid"),
        )),
        Err(McpTokenError::InsufficientScope) => Err(insufficient_scope()),
    }
}

// ─── HTTP ──────────────────────────────────────────────────────────────────────

/// `POST /mcp/runtimes`, mounted inside the `/mcp` nest next to `/server`.
pub fn mcp_runtimes_router() -> Router<Arc<AppState>> {
    Router::new().route("/runtimes", post(handle_http))
}

async fn handle_http(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    credential: Option<Extension<CredentialContext>>,
    headers: HeaderMap,
    Json(req): Json<Value>,
) -> Response {
    let h = |name: &str| headers.get(name).and_then(|v| v.to_str().ok());
    if let Some(err) = mcp_protocol::check_headers(&req["id"], req["method"].as_str().unwrap_or_default(), &req["params"], h("mcp-method"), h("mcp-name")) {
        return (StatusCode::BAD_REQUEST, Json(err)).into_response();
    }
    let client = match authorize(&state.jwks, &state.auth_config, &headers, &user, credential.as_ref().map(|Extension(c)| c)).await {
        Ok(c) => c,
        Err(resp) => return resp,
    };
    let origin = Origin::from_request(&headers, None, credential.as_ref().map(|Extension(c)| c));
    serve_runtimes_rpc(&state, &user.user_id, client, &origin, &req).await
}

// ─── Tests ─────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use crate::auth::{test_clerk_token_with_claims, CLERK_PROXY_ISSUER};

    async fn state() -> Arc<AppState> {
        let dir = std::env::temp_dir().join(format!("allternit-mcp-runtimes-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        crate::test_helpers::app_state(&dir).await
    }

    fn now() -> i64 {
        chrono::Utc::now().timestamp()
    }

    fn bearer(token: &str) -> HeaderMap {
        let mut h = HeaderMap::new();
        h.insert(header::AUTHORIZATION, format!("Bearer {token}").parse().unwrap());
        h
    }

    async fn authorize_with_scope(scope: &str) -> Result<Option<String>, Response> {
        let cfg = AuthConfig::default();
        let jwks = JwksManager::new(&cfg);
        let claims = json!({ "iss": CLERK_PROXY_ISSUER, "sub": "user_1", "aud": resource_url(), "scope": scope,
                             "azp": "claude-ai", "iat": now(), "exp": now() + 300 });
        let token = test_clerk_token_with_claims(&jwks, claims).await;
        authorize(&jwks, &cfg, &bearer(&token), &as_user("user_1"), None).await
    }

    #[tokio::test]
    async fn mcp_runtimes_token_without_scope_is_refused() {
        let err = authorize_with_scope("openid agents:read bots:act").await.unwrap_err();
        assert_eq!(err.status(), StatusCode::FORBIDDEN);
        let challenge = err.headers().get(header::WWW_AUTHENTICATE).unwrap().to_str().unwrap();
        assert!(challenge.contains("insufficient_scope"), "{challenge}");
        // With the scope it is an outside client, named by its OAuth client id.
        assert_eq!(authorize_with_scope("openid runtimes:act").await.unwrap(), Some("claude-ai".to_string()));
    }

    #[tokio::test]
    async fn mcp_runtimes_api_key_needs_the_scope_and_no_token_is_first_party() {
        let cfg = AuthConfig::default();
        let jwks = JwksManager::new(&cfg);
        let user = as_user("user_1");
        let key = CredentialContext { credential_id: "k1".into(), kind: "access", scopes: vec!["api:write".into()] };
        assert_eq!(authorize(&jwks, &cfg, &HeaderMap::new(), &user, Some(&key)).await.unwrap_err().status(), StatusCode::FORBIDDEN);
        let key = CredentialContext { scopes: vec!["api:write".into(), RUNTIMES_SCOPE.into()], ..key };
        assert_eq!(authorize(&jwks, &cfg, &HeaderMap::new(), &user, Some(&key)).await.unwrap(), Some("api-key:k1".to_string()));
        assert_eq!(authorize(&jwks, &cfg, &HeaderMap::new(), &user, None).await.unwrap(), None);
    }

    #[test]
    fn mcp_runtimes_metadata_names_the_scope() {
        let m = protected_resource_metadata();
        assert_eq!(m["scopes_supported"], json!([RUNTIMES_SCOPE]));
        assert!(m["resource"].as_str().unwrap().ends_with("/runtimes"));
        assert!(is_resource_path("mcp/runtimes") && is_server_path("/mcp/runtimes/") && !is_server_path("/mcp/runtimes/x"));
    }

    #[test]
    fn mcp_runtimes_tools_match_the_contract() {
        let tools = tool_descriptors();
        let names: Vec<&str> = tools.iter().map(|t| t["name"].as_str().unwrap()).collect();
        assert_eq!(names, [
            "list_runtimes", "open_runtime_session", "start_runtime_session", "send_to_runtime_session",
            "stop_runtime_session", "runtime_session_events", "runtime_session_set_look", "runtime_session_terminal",
            "runtime_session_connect", "runtime_session_respond", "runtime_session_window", "runtime_session_window_input",
            "runtime_session_chain", "runtime_session_allows", "runtime_session_allow_revoke",
        ]);
        for t in &tools {
            let name = t["name"].as_str().unwrap();
            assert_eq!(t["annotations"]["readOnlyHint"], json!(matches!(name, "runtime_session_events" | "runtime_session_window" | "runtime_session_allows")), "{name}");
            let card = matches!(name, "open_runtime_session" | "start_runtime_session");
            assert_eq!(t["_meta"]["ui"]["resourceUri"].as_str() == Some(CARD_URI), card, "{name}");
            let vis: Vec<&str> = t["_meta"]["ui"]["visibility"].as_array().unwrap().iter().map(|v| v.as_str().unwrap()).collect();
            let want: &[&str] = match name {
                "list_runtimes" | "open_runtime_session" | "start_runtime_session" => &["model"],
                "send_to_runtime_session" | "stop_runtime_session" => &["model", "app"],
                _ => &["app"],
            };
            assert_eq!(vis, want, "{name}");
        }
        // The card View's argument names are the server's.
        let events = descriptor("runtime_session_events").unwrap();
        for arg in ["runtimeSessionId", "sinceSeq", "waitMs"] {
            assert!(events["inputSchema"]["properties"].get(arg).is_some(), "{arg}");
            assert!(CARD_HTML.contains(arg), "card uses {arg}");
        }
        let term = descriptor("runtime_session_terminal").unwrap();
        assert!(term["inputSchema"]["properties"].get("cols").is_some() && term["inputSchema"]["properties"].get("rows").is_some());
        // The vendor bot tools (the last three) are the step 9 card's; this card does not call them.
        for t in &names[3..8] {
            assert!(CARD_HTML.contains(&format!("\"{t}\"")), "card names {t}");
        }
        let look = descriptor("runtime_session_set_look").unwrap();
        assert_eq!(look["inputSchema"]["properties"]["look"]["enum"], json!(["terminal", "desktop", "window"]));
        assert!(look["inputSchema"]["properties"].get("avatar").is_some());
        assert_eq!(look["inputSchema"]["required"], json!(["runtimeSessionId"]));
        assert!(CARD_HTML.contains("installCommand"));
    }

    #[tokio::test]
    async fn mcp_runtimes_resources_read_returns_the_card_with_the_app_mime_type() {
        let st = state().await;
        let req = json!({ "jsonrpc": "2.0", "id": 1, "method": "resources/read", "params": { "uri": CARD_URI } });
        let out = handle_rpc(&st, "u1", Some("claude-ai"), &req).await.unwrap();
        let c = &out["result"]["contents"][0];
        assert_eq!(c["mimeType"], "text/html;profile=mcp-app");
        assert_eq!(c["mimeType"], MCP_APP_MIME);
        assert_eq!(c["uri"], CARD_URI);
        assert!(c["text"].as_str().unwrap().contains("runtime_session_events"));
        let list = handle_rpc(&st, "u1", None, &json!({ "jsonrpc": "2.0", "id": 2, "method": "resources/list" })).await.unwrap();
        assert_eq!(list["result"]["resources"][0]["uri"], CARD_URI);
        assert!(read_resource(CARD_URI_SHORT).is_some() && read_resource("ui://allternit/other").is_none());
    }

    async fn bridge_call(st: &Arc<AppState>, user: &str, body: Value) -> (StatusCode, Value) {
        let req = Request::builder()
            .method(Method::POST)
            .uri("/mcp/apps")
            .header(header::CONTENT_TYPE, "application/json")
            .extension(as_user(user))
            .body(Body::from(body.to_string()))
            .unwrap();
        let resp = crate::mcp_apps::mcp_apps_router().with_state(st.clone()).oneshot(req).await.unwrap();
        let status = resp.status();
        let bytes = axum::body::to_bytes(resp.into_body(), 8 << 20).await.unwrap();
        (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
    }

    async fn owned_session(st: &Arc<AppState>, host: &str) -> String {
        crate::project_session_routes::register_owner(&st.db, host, "u1").unwrap();
        let out = call_tool(st, "u1", None, "start_runtime_session", &json!({ "runtimeId": "claude", "hostSessionId": host })).await;
        assert!(out.get("isError").is_none(), "{out}");
        out["structuredContent"]["session"]["id"].as_str().unwrap().to_string()
    }

    /// Vendor card tools are app only, and `handle_rpc` does not check
    /// visibility: each tool refuses an outside client (OAuth or API key) itself.
    #[tokio::test]
    async fn mcp_runtimes_vendor_card_tools_refuse_outside_clients() {
        let st = state().await;
        let rs = owned_session(&st, "ses_vendor_tools").await;
        for client in ["claude-ai", "api-key:k1"] {
            let out = call_tool(&st, "u1", Some(client), "runtime_session_respond", &json!({ "runtimeSessionId": rs, "approvalId": "gap_1", "optionId": "allow_once" })).await;
            assert_eq!((out["isError"].as_bool(), out["structuredContent"]["error"].as_str()), (Some(true), Some("human_only")), "{client}: {out}");
            let out = call_tool(&st, "u1", Some(client), "runtime_session_connect", &json!({ "runtimeSessionId": rs, "action": "check" })).await;
            assert_eq!(out["structuredContent"]["error"], "first_party_only", "{client}: {out}");
            let input = json!({ "runtimeSessionId": rs, "rev": 1, "interacting": true, "events": [{ "type": "text", "text": "hi" }] });
            let out = call_tool(&st, "u1", Some(client), "runtime_session_window_input", &input).await;
            assert_eq!(out["structuredContent"]["error"], "first_party_only", "{client}: {out}");
            let out = call_tool(&st, "u1", Some(client), "runtime_session_window", &json!({ "runtimeSessionId": rs, "after": 0 })).await;
            assert_eq!(out["structuredContent"]["error"], "first_party_only", "{client}: {out}");
            let out = call_tool(&st, "u1", Some(client), "runtime_session_chain", &json!({ "runtimeSessionId": rs, "action": "pause", "chainId": "tr_01" })).await;
            assert_eq!(out["structuredContent"]["error"], "human_only", "{client}: {out}");
            let out = call_tool(&st, "u1", Some(client), "runtime_session_allows", &json!({ "runtimeSessionId": rs })).await;
            assert_eq!(out["structuredContent"]["error"], "human_only", "{client}: {out}");
            let out = call_tool(&st, "u1", Some(client), "runtime_session_allow_revoke", &json!({ "runtimeSessionId": rs, "allowId": "alw_1" })).await;
            assert_eq!(out["structuredContent"]["error"], "human_only", "{client}: {out}");
        }
        // Someone who does not own the card cannot revoke its rules: not found.
        let out = call_tool(&st, "u2", None, "runtime_session_allow_revoke", &json!({ "runtimeSessionId": rs, "allowId": "alw_1" })).await;
        assert_eq!((out["isError"].as_bool(), out["structuredContent"]["error"].as_str()), (Some(true), Some("not_found")), "{out}");
        // The owner pausing a chain that is not this card's bot's is refused.
        let out = call_tool(&st, "u1", None, "runtime_session_chain", &json!({ "runtimeSessionId": rs, "action": "pause", "chainId": "tr_nope" })).await;
        assert_eq!((out["isError"].as_bool(), out["structuredContent"]["error"].as_str()), (Some(true), Some("not_found")), "{out}");
        // The owner's own card reaches the route, which answers on its own terms (a Claude card is no vendor bot).
        let out = call_tool(&st, "u1", None, "runtime_session_connect", &json!({ "runtimeSessionId": rs, "action": "check" })).await;
        assert_eq!(out["isError"], true, "{out}");
        assert_eq!(out["content"][0]["text"], "This card is not a vendor bot.");
    }

    #[tokio::test]
    async fn mcp_runtimes_bridge_refuses_a_caller_who_is_not_the_owner() {
        let st = state().await;
        let rs = owned_session(&st, "ses_bridge").await;
        let stop = |rs: &str| json!({ "action": "tools/call", "connectorId": CONNECTOR_ID, "params": { "name": "stop_runtime_session", "arguments": { "runtimeSessionId": rs } } });
        // Someone else: 403, and no mcp_connectors row is needed or written.
        let (status, body) = bridge_call(&st, "u2", stop(&rs)).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
        assert_eq!(body["code"], "not_owner");
        let (status, _) = bridge_call(&st, "u2", stop("rs_missing")).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "missing looks the same as not yours");
        // The owner: answered in-process.
        let (status, body) = bridge_call(&st, "u1", stop(&rs)).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["structuredContent"]["session"]["id"], rs.as_str());
        // A model-only tool is not callable from the card.
        let start = json!({ "action": "tools/call", "connectorId": CONNECTOR_ID, "params": { "name": "start_runtime_session", "arguments": { "runtimeId": "codex", "hostSessionId": "ses_bridge" } } });
        assert_eq!(bridge_call(&st, "u1", start).await.0, StatusCode::FORBIDDEN);
        // The card resource comes through the bridge too.
        let read = json!({ "action": "resources/read", "connectorId": CONNECTOR_ID, "params": { "uri": CARD_URI } });
        let (status, body) = bridge_call(&st, "u2", read).await;
        assert_eq!((status, body["contents"][0]["mimeType"].as_str()), (StatusCode::OK, Some(MCP_APP_MIME)));
        let rows: i64 = st.db.connect().unwrap().query_row("SELECT COUNT(*) FROM mcp_connectors", [], |r| r.get(0)).unwrap();
        assert_eq!(rows, 0);
    }

    fn sessions_in(st: &Arc<AppState>, host: &str) -> usize {
        crate::runtime_sessions::list_for_host(&st.db, "u1", host).unwrap()["sessions"].as_array().unwrap().len()
    }

    #[tokio::test]
    async fn mcp_runtimes_outside_start_waits_for_approval_in_ready_for_you() {
        let st = state().await;
        crate::project_session_routes::register_owner(&st.db, "ses_out", "u1").unwrap();
        let args = json!({ "runtimeId": "claude", "hostSessionId": "ses_out", "cwd": "~/work" });
        let first = call_tool(&st, "u1", Some("claude-ai"), "start_runtime_session", &args).await;
        assert!(first.get("isError").is_none(), "{first}");
        assert_eq!(first["structuredContent"]["pending"], true);
        assert_eq!(first["structuredContent"]["session"]["state"], "connect");
        assert_eq!(first["_meta"]["ui"]["resourceUri"], CARD_URI);
        assert_eq!(sessions_in(&st, "ses_out"), 0, "nothing starts before approval");
        let approval = first["structuredContent"]["approvalId"].as_str().unwrap().to_string();
        let row_id = approval.trim_start_matches("ready:").to_string();
        let c = st.db.connect().unwrap();
        let (kind, source, request_kind): (String, String, String) = c
            .query_row(
                "SELECT type, json_extract(metadata, '$.source'), json_extract(metadata, '$.runtimeStart.kind') FROM inbox_items WHERE id = ?1 AND user_id = 'u1'",
                params![row_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .unwrap();
        assert_eq!((kind.as_str(), source.as_str(), request_kind.as_str()), ("ready_action", START_KIND, START_KIND));
        // It shows in Ready for you.
        let ready = crate::inbox_needs::collect(&c, "u1", 30).unwrap();
        assert!(ready.iter().any(|i| i["id"] == approval.as_str() && i["kind"] == "ready_action"), "{ready:?}");
        // Asking again while it waits: the same request, not a second one.
        let again = call_tool(&st, "u1", Some("claude-ai"), "start_runtime_session", &args).await;
        assert_eq!(again["structuredContent"]["approvalId"], approval.as_str());
        let n: i64 = c.query_row("SELECT COUNT(*) FROM inbox_items WHERE user_id = 'u1' AND type = 'ready_action'", [], |r| r.get(0)).unwrap();
        assert_eq!(n, 1);
        // Approved: the next ask starts it with the approved folder, once.
        c.execute("UPDATE inbox_items SET status = 'approved' WHERE id = ?1", params![row_id]).unwrap();
        let started = call_tool(&st, "u1", Some("claude-ai"), "start_runtime_session", &json!({ "runtimeId": "claude", "hostSessionId": "ses_out", "cwd": "/etc" })).await;
        assert!(started.get("isError").is_none(), "{started}");
        assert!(started["structuredContent"]["session"]["id"].as_str().unwrap().starts_with("rs_"));
        assert_eq!(started["structuredContent"]["session"]["banner"]["cwd"], "~/work");
        assert_eq!(sessions_in(&st, "ses_out"), 1);
        // Continuing the session the user now has needs no new approval.
        let cont = call_tool(&st, "u1", Some("claude-ai"), "start_runtime_session", &args).await;
        assert_eq!(cont["structuredContent"]["session"]["id"], started["structuredContent"]["session"]["id"]);
        assert_eq!(cont["structuredContent"]["resumed"], true);
        let n: i64 = c.query_row("SELECT COUNT(*) FROM inbox_items WHERE user_id = 'u1' AND type = 'ready_action'", [], |r| r.get(0)).unwrap();
        assert_eq!(n, 1);
    }

    async fn decide(st: &Arc<AppState>, approval: &str, decision: &str) -> (StatusCode, Value) {
        let req = Request::builder()
            .method(Method::POST)
            .uri(format!("/inbox/{approval}/approve"))
            .header(header::CONTENT_TYPE, "application/json")
            .extension(as_user("u1"))
            .body(Body::from(json!({ "decision": decision }).to_string()))
            .unwrap();
        let resp = crate::inbox_needs::needs_router().with_state(st.clone()).oneshot(req).await.unwrap();
        let status = resp.status();
        let bytes = axum::body::to_bytes(resp.into_body(), 8 << 20).await.unwrap();
        (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
    }

    /// Approving the Ready for you item starts the session (once, with the
    /// approved folder); the client's identical retry resumes that session.
    /// A decline starts nothing and stays declined.
    #[tokio::test]
    async fn mcp_runtimes_approve_starts_once() {
        let st = state().await;
        crate::project_session_routes::register_owner(&st.db, "ses_ok", "u1").unwrap();
        let args = json!({ "runtimeId": "claude", "hostSessionId": "ses_ok", "cwd": "~/work" });
        let first = call_tool(&st, "u1", Some("claude-ai"), "start_runtime_session", &args).await;
        let approval = first["structuredContent"]["approvalId"].as_str().unwrap().to_string();
        assert_eq!(sessions_in(&st, "ses_ok"), 0);

        let (status, out) = decide(&st, &approval, "approve").await;
        assert_eq!(status, StatusCode::OK, "{out}");
        assert_eq!(out["result"]["state"], "approved");
        assert_eq!(out["result"]["runtimeStart"]["state"], "started", "{out}");
        let started = out["result"]["runtimeStart"]["session"]["id"].as_str().unwrap().to_string();
        assert!(started.starts_with("rs_"));
        assert_eq!(out["result"]["runtimeStart"]["session"]["banner"]["cwd"], "~/work");
        assert_eq!(sessions_in(&st, "ses_ok"), 1, "approve started exactly one session");
        let c = st.db.connect().unwrap();
        let (used, recorded): (Option<String>, Option<String>) = c
            .query_row(
                "SELECT json_extract(metadata, '$.runtimeStart.usedAt'), json_extract(metadata, '$.runtimeStart.sessionId') FROM inbox_items WHERE id = ?1",
                params![approval.trim_start_matches("ready:")],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert!(used.is_some(), "the approval is used up");
        assert_eq!(recorded.as_deref(), Some(started.as_str()));
        // Approving again changes nothing.
        assert_eq!(decide(&st, &approval, "approve").await.0, StatusCode::NOT_FOUND);

        // The client's identical retry returns that session, resumed, with no new item.
        let retry = call_tool(&st, "u1", Some("claude-ai"), "start_runtime_session", &json!({ "runtimeId": "claude", "hostSessionId": "ses_ok", "cwd": "/etc" })).await;
        assert!(retry.get("isError").is_none(), "{retry}");
        assert_eq!(retry["structuredContent"]["session"]["id"], started.as_str());
        assert_eq!(retry["structuredContent"]["resumed"], true);
        assert_eq!(retry["structuredContent"]["session"]["banner"]["cwd"], "~/work");
        assert_eq!(sessions_in(&st, "ses_ok"), 1);
        let n: i64 = c.query_row("SELECT COUNT(*) FROM inbox_items WHERE user_id = 'u1' AND type = 'ready_action'", [], |r| r.get(0)).unwrap();
        assert_eq!(n, 1);

        // Declined: nothing starts, and the client's retry is told so.
        crate::project_session_routes::register_owner(&st.db, "ses_no", "u1").unwrap();
        let no = json!({ "runtimeId": "codex", "hostSessionId": "ses_no" });
        let asked = call_tool(&st, "u1", Some("claude-ai"), "start_runtime_session", &no).await;
        let denied_id = asked["structuredContent"]["approvalId"].as_str().unwrap().to_string();
        let (status, out) = decide(&st, &denied_id, "deny").await;
        assert_eq!(status, StatusCode::OK, "{out}");
        assert_eq!(out["result"]["state"], "denied");
        assert!(out["result"]["runtimeStart"].is_null());
        assert_eq!(sessions_in(&st, "ses_no"), 0);
        let again = call_tool(&st, "u1", Some("claude-ai"), "start_runtime_session", &no).await;
        assert_eq!(again["isError"], true, "{again}");
        assert_eq!(sessions_in(&st, "ses_no"), 0);
    }

    #[tokio::test]
    async fn mcp_runtimes_owner_starts_directly_and_outside_cannot_use_another_users_host() {
        let st = state().await;
        let rs = owned_session(&st, "ses_mine").await;
        assert!(rs.starts_with("rs_"));
        // u2's outside client: the host is not theirs, so no approval is even asked for.
        let out = call_tool(&st, "u2", Some("claude-ai"), "start_runtime_session", &json!({ "runtimeId": "codex", "hostSessionId": "ses_mine" })).await;
        assert_eq!(out["isError"], true, "{out}");
        let n: i64 = st.db.connect().unwrap().query_row("SELECT COUNT(*) FROM inbox_items WHERE type = 'ready_action'", [], |r| r.get(0)).unwrap();
        assert_eq!(n, 0);
        // And cannot send to u1's session.
        let send = call_tool(&st, "u2", Some("claude-ai"), "send_to_runtime_session", &json!({ "runtimeSessionId": rs, "text": "rm -rf" })).await;
        assert_eq!(send["isError"], true);
        // Ids never reach another route.
        let bad = call_tool(&st, "u1", None, "stop_runtime_session", &json!({ "runtimeSessionId": "../runtime-sessions" })).await;
        assert_eq!(bad["isError"], true);
    }

    #[test]
    fn mcp_runtimes_install_command_is_one_plain_field() {
        // Harness-installed CLIs have none (their Set up action installs them).
        let claude = runtime_entry("claude").unwrap();
        assert!(install_command(claude).is_none());
        assert!(runtime_view("claude").get("installCommand").is_some());
    }

    /// The same outside-client token that `/api/v1/runtime-sessions` refuses
    /// works through `/mcp/runtimes`: its in-process calls (`api()`) build a
    /// fresh request without the `OAuthAccessToken` mark.
    #[tokio::test]
    async fn mcp_runtimes_inprocess_not_refused() {
        let st = state().await;
        let rs = owned_session(&st, "ses_inproc").await;
        let app = Router::new()
            .nest("/api/v1", crate::runtime_sessions::runtime_sessions_router())
            .nest("/mcp", mcp_runtimes_router())
            .layer(axum::middleware::from_fn_with_state(st.clone(), crate::auth::auth_middleware))
            .with_state(st.clone());
        let claims = json!({ "iss": CLERK_PROXY_ISSUER, "sub": "u1", "aud": resource_url(), "scope": "openid runtimes:act",
                             "azp": "claude-ai", "iat": now(), "exp": now() + 300 });
        let token = test_clerk_token_with_claims(&st.jwks, claims).await;
        let post = |uri: String, body: Value| {
            Request::builder()
                .method(Method::POST)
                .uri(uri)
                .header(header::AUTHORIZATION, format!("Bearer {token}"))
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(body.to_string()))
                .unwrap()
        };
        // Direct: refused.
        let resp = app.clone().oneshot(post(format!("/api/v1/runtime-sessions/{rs}/stop"), json!({}))).await.unwrap();
        assert_eq!(resp.status(), StatusCode::FORBIDDEN);
        // Through mcp/runtimes: the tool runs the same route in-process.
        let rpc = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call",
                          "params": { "name": "stop_runtime_session", "arguments": { "runtimeSessionId": rs } } });
        let resp = app.oneshot(post("/mcp/runtimes".into(), rpc)).await.unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let bytes = axum::body::to_bytes(resp.into_body(), 8 << 20).await.unwrap();
        let out: Value = serde_json::from_slice(&bytes).unwrap();
        assert!(out["result"].get("isError").is_none(), "{out}");
        assert_eq!(out["result"]["structuredContent"]["session"]["id"], rs.as_str());
    }
}
