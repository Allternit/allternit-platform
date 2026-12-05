//! The Team board MCP server: `mcp.allternit.com/mcp/board` (vendor bot cards
//! step 12, contract 4e "Board MCP server").
//!
//! The board is the existing cowork Tasks board (`factory_tasks`, `cowork_nodes`).
//! This file only puts a front door and a card (`ui://allternit/team-board.v1.html`)
//! on it, the same way `mcp_runtimes` does for runtime sessions.
//!
//! * **What a model sees.** Two tools: `board_view {view}` (read) and
//!   `propose_task {title, note, botId?}` (propose). A proposal is a Backlog task
//!   marked `proposed_by`, so it lands in Needs you and nothing runs: the owner
//!   releases it from the card.
//! * **What only the card sees.** `board_act {action, ...}` (claim, move,
//!   release, hold, review, pause, resume, limit, open_card). It is app-only
//!   (`_meta.ui.visibility: ["app"]`) and runs the #3660 routes as the owner,
//!   in-process. An outside client, an API key, or any call that arrives over
//!   `POST /mcp/board` (a model's call) is refused `first_party_only`.
//! * **Owner-only buttons.** Review, release, hold, pause, resume, the limit and
//!   a move to Done are the owner's own button. The routes ask the person gate
//!   (`human_gate`); this file carries the incoming request's person proof and
//!   machine markers through ([`Origin`], as #3634 does for the runtime card) and
//!   never mints one. No proof in, `human_only` out.
//! * **Scope.** An outside OAuth client needs `board:act` with `aud` = this
//!   server's URL. An enterprise API key needs `board:act` (or `*`).
//! * **Built-in connector.** `POST /api/mcp/apps` answers connector id
//!   [`CONNECTOR_ID`] in-process through [`bridge`]; no `mcp_connectors` row.

use std::sync::Arc;

use axum::{
    body::Body,
    extract::{Extension, State},
    http::{header, HeaderMap, Method, Request, StatusCode},
    response::{IntoResponse, Response},
    routing::post,
    Json, Router,
};
use rusqlite::{params, OptionalExtension};
use serde_json::{json, Value};
use tower::ServiceExt;

use crate::auth::{is_clerk_issuer, AuthConfig, AuthUser, JwksManager};
use crate::cowork_nodes::{self, TaskFields};
use crate::enterprise_auth::CredentialContext;
use crate::mcp_agents::{challenge_value_for, peek_claims, public_mcp_url, McpTokenError, MCP_APP_MIME};
use crate::mcp_apps::AppsError;
use crate::AppState;

/// OAuth scope an outside client needs.
pub const BOARD_SCOPE: &str = "board:act";
/// Connector id the app bridge answers in-process (never a `mcp_connectors` row).
pub const CONNECTOR_ID: &str = "allternit-board";
/// The card resource (contract 4e).
pub const CARD_URI: &str = "ui://allternit/team-board.v1.html";
/// Same card, named without the extension.
const CARD_URI_SHORT: &str = "ui://allternit/team-board.v1";
const CARD_HTML: &str = include_str!("../assets/team-board.v1.html");
const SERVER_NAME: &str = "allternit-board";
pub const SERVER_INSTRUCTIONS: &str = "The owner's team board: one task board that the owner and their bots work. \
board_view reads it (view: board, needs_you or by_bot). propose_task suggests a task; it waits in Needs you \
until the owner releases it, and nothing runs before that.";

const VIEWS: [&str; 3] = ["board", "needs_you", "by_bot"];
const COLUMNS: [&str; 5] = ["backlog", "todo", "in-progress", "in-review", "done"];
const ACTIONS: [&str; 9] = ["claim", "move", "release", "hold", "review", "pause", "resume", "limit", "open_card"];
const MAX_TITLE: usize = 200;
const MAX_NOTE: usize = 2000;

// ─── URLs and OAuth metadata ───────────────────────────────────────────────────

/// The OAuth resource (and expected `aud`): `<MCP_PUBLIC_URL>/board`.
pub fn resource_url() -> String {
    format!("{}/board", public_mcp_url().trim_end_matches('/'))
}

pub fn protected_resource_metadata() -> Value {
    json!({
        "resource": resource_url(),
        "authorization_servers": [crate::mcp_agents::oauth_issuer()],
        "scopes_supported": [BOARD_SCOPE],
        "bearer_methods_supported": ["header"],
        "resource_name": "Allternit team board"
    })
}

/// True for a `.well-known` path suffix naming this server (`mcp/board`).
pub fn is_resource_path(rest: &str) -> bool {
    rest.trim_matches('/').ends_with("mcp/board") || rest.trim_matches('/') == "board"
}

/// True for the HTTP path of this server.
pub fn is_server_path(path: &str) -> bool {
    path.trim_end_matches('/') == "/mcp/board"
}

// ─── Descriptors ───────────────────────────────────────────────────────────────

fn annotations(read_only: bool) -> Value {
    json!({ "readOnlyHint": read_only, "destructiveHint": false, "idempotentHint": read_only, "openWorldHint": false })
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

pub fn tool_descriptors() -> Vec<Value> {
    let id = |what: &str| json!({ "type": "string", "description": what });
    vec![
        json!({
            "name": "board_view",
            "title": "Show the team board",
            "description": "The owner's team board. view is board (columns), needs_you (what waits for the owner) or by_bot (each bot's tasks).",
            "inputSchema": { "type": "object", "properties": { "view": { "type": "string", "enum": VIEWS } }, "additionalProperties": false },
            "annotations": annotations(true),
            "_meta": ui_meta(&["model", "app"], true)
        }),
        json!({
            "name": "propose_task",
            "title": "Propose a task",
            "description": "Suggest a task for the owner. It waits in Needs you as a proposal; it never starts and no bot works it until the owner releases it.",
            "inputSchema": {
                "type": "object",
                "properties": { "title": id("Short title, 200 characters at most."), "note": id("Why, in a sentence or two (2000 characters at most)."), "botId": id("The owner's bot making the proposal, if any.") },
                "required": ["title", "note"],
                "additionalProperties": false
            },
            "annotations": annotations(false),
            "_meta": ui_meta(&["model"], false)
        }),
        json!({
            "name": "board_act",
            "title": "Act on the team board",
            "description": "The card's buttons. Only the card in an Allternit app calls this.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "action": { "type": "string", "enum": ACTIONS },
                    "taskId": id("The task id, like t-100."),
                    "chainId": id("The chain id, like tr_01."),
                    "agentId": id("The bot that claims the task."),
                    "column": { "type": "string", "enum": COLUMNS },
                    "note": id("A short note."),
                    "botsMayPickUp": { "type": "boolean" },
                    "held": { "type": "boolean" },
                    "decision": { "type": "string", "enum": ["approve", "changes"] },
                    "limit": { "type": "integer", "minimum": 1, "maximum": 100 },
                    "runtimeSessionId": id("The runtime session id (rs_...) for open_card.")
                },
                "required": ["action"],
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

/// What a model is told about (`tools/list` over HTTP).
pub fn model_tools() -> Vec<Value> {
    tool_descriptors().into_iter().filter(crate::mcp_apps::tool_visible_to_model).collect()
}

/// What the card can call (`tools/list` over the app bridge).
pub fn app_tools() -> Vec<Value> {
    tool_descriptors().into_iter().filter(crate::mcp_apps::tool_visible_to_app).collect()
}

pub fn resource_descriptors() -> Vec<Value> {
    vec![json!({
        "uri": CARD_URI,
        "name": "team-board",
        "title": "Team board",
        "description": "One task board that you and your bots work.",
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

// ─── Who is calling ────────────────────────────────────────────────────────────

/// Headers an in-process call carries over from the request that made it: the
/// person proofs (`authorization`, `x-allternit-human-proof`) and every machine
/// marker (so a machine caller is still refused, never upgraded).
const CARRIED_HEADERS: [&str; 6] = [
    "authorization",
    crate::subscription_routes::HUMAN_PROOF_HEADER,
    "x-allternit-internal-token",
    crate::mcp_edge_relay::CLIENT_HEADER,
    "x-allternit-run-id",
    "x-allternit-agent-id",
];

/// The incoming request behind a tool call: its proof and marker headers, and
/// whether it was an outside client. The default is no request (no proof).
#[derive(Clone, Debug, Default)]
pub(crate) struct Origin {
    headers: HeaderMap,
    /// An outside client: its OAuth client id, or `api-key:<id>`.
    client: Option<String>,
}

impl Origin {
    /// From the owner's request (the app bridge, `POST /mcp/board`).
    pub(crate) fn from_request(headers: &HeaderMap, oauth: Option<&crate::auth::OAuthAccessToken>, credential: Option<&CredentialContext>) -> Self {
        let mut carried = HeaderMap::new();
        for name in CARRIED_HEADERS {
            for value in headers.get_all(name) {
                carried.append(header::HeaderName::from_static(name), value.clone());
            }
        }
        let client = oauth.map(|t| t.client.clone()).or_else(|| credential.map(|c| format!("api-key:{}", c.credential_id)));
        Origin { headers: carried, client }
    }
}

/// Where a call came from. Only the card's bridge may run `board_act`.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Surface {
    /// `POST /mcp/board`: a model's call.
    Rpc,
    /// `POST /api/mcp/apps`: the card.
    App,
}

// ─── Results ───────────────────────────────────────────────────────────────────

fn tool_error(text: impl Into<String>) -> Value {
    json!({ "content": [{ "type": "text", "text": text.into() }], "isError": true })
}

fn tool_ok(text: impl Into<String>, structured: Value) -> Value {
    json!({ "content": [{ "type": "text", "text": text.into() }], "structuredContent": structured })
}

/// A refusal with its code as structured content (`{ error, message }`).
fn refused(code: &str, message: &str) -> Value {
    json!({ "content": [{ "type": "text", "text": message }], "structuredContent": { "error": code, "message": message }, "isError": true })
}

/// The first-party refusal (contract 4c/4e): only the card in an Allternit app.
fn app_only() -> Value {
    refused("first_party_only", "Only the card in an Allternit app can do this.")
}

fn str_arg<'a>(args: &'a Value, key: &str) -> Option<&'a str> {
    args.get(key).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty())
}

/// Ids that go into a route path: task ids, chain ids, bot ids, session ids.
/// Anything else is refused so an argument can never reach another route.
fn safe_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 128 && id.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | ':')) && !id.contains("..")
}

fn id_arg<'a>(args: &'a Value, key: &str) -> Result<&'a str, Value> {
    str_arg(args, key).filter(|id| safe_id(id)).ok_or_else(|| tool_error(format!("{key} is needed.")))
}

// ─── Board_view ────────────────────────────────────────────────────────────────

/// Whether this call is the owner's own person (not an outside client, key or bot).
async fn is_person(state: &Arc<AppState>, user_id: &str, origin: &Origin) -> bool {
    if origin.client.is_some() {
        return false;
    }
    let user = AuthUser {
        user_id: user_id.to_string(),
        email: None,
        name: None,
        avatar_url: None,
        tenant_id: None,
        organization_id: None,
        organization_role: None,
        organization_slug: None,
    };
    crate::runtime_session_gateway::human_gate(state, &origin.headers, &user, false, false).await.is_ok()
}

async fn view(state: &Arc<AppState>, user_id: &str, origin: &Origin, args: &Value) -> Value {
    let view = str_arg(args, "view").unwrap_or("board");
    if !VIEWS.contains(&view) {
        return tool_error("view is board, needs_you or by_bot.");
    }
    let events = match cowork_nodes::ledger_events(&state.rails).await {
        Ok(e) => e,
        Err(e) => return tool_error(e.fact),
    };
    let base = match cowork_nodes::tasks_board(&state.rails, &events, user_id, "") {
        Ok(b) => b,
        Err(e) => return tool_error(e.fact),
    };
    let human = is_person(state, user_id, origin).await;
    let body = crate::factory_tasks::build_view(&state.db, &events, user_id, "", base, view, human);
    let count = match view {
        "board" => body["columns"].as_array().map(|cols| cols.iter().map(|c| c["cards"].as_array().map_or(0, Vec::len)).sum()).unwrap_or(0),
        "needs_you" => body["cards"].as_array().map_or(0, Vec::len),
        _ => body["bots"].as_array().map_or(0, Vec::len),
    };
    let text = match view {
        "needs_you" => format!("{count} task(s) wait for you."),
        "by_bot" => format!("{count} bot(s) on the board."),
        _ => format!("{count} task(s) on the board."),
    };
    let mut result = tool_ok(text, body);
    result["_meta"] = json!({ "ui": { "resourceUri": CARD_URI } });
    result
}

// ─── Propose_task ──────────────────────────────────────────────────────────────

async fn propose(state: &Arc<AppState>, user_id: &str, origin: &Origin, args: &Value) -> Value {
    let Some(title) = str_arg(args, "title") else { return tool_error("title is needed.") };
    if title.chars().count() > MAX_TITLE {
        return tool_error(format!("title is {MAX_TITLE} characters at most."));
    }
    let note = str_arg(args, "note").unwrap_or("");
    if note.chars().count() > MAX_NOTE {
        return tool_error(format!("note is {MAX_NOTE} characters at most."));
    }
    // Who proposes: one of the owner's bots, else the outside app, else "a model".
    let (by_id, by_name) = match str_arg(args, "botId") {
        Some(bot) => {
            let name: Option<String> = safe_id(bot)
                .then(|| state.db.connect().ok())
                .flatten()
                .and_then(|c| c.query_row("SELECT name FROM agents WHERE id = ?1 AND user_id = ?2", params![bot, user_id], |r| r.get(0)).optional().ok().flatten());
            match name {
                Some(n) => (bot.to_string(), n),
                None => return tool_error("That bot is not one of yours."),
            }
        }
        None => {
            let who = origin.client.clone().unwrap_or_else(|| "a model".into());
            (who.clone(), who)
        }
    };
    let task_id = format!("t-{}", &uuid::Uuid::new_v4().simple().to_string()[..12]);
    let fields = TaskFields {
        title: Some(format!("Proposed by {by_name}: {title}")),
        description: (!note.is_empty()).then(|| note.to_string()),
        // Backlog, never todo: nothing is ready, nothing is picked up.
        status: Some("backlog".into()),
        ..Default::default()
    };
    // `proposed_by` rides in the create's own write: the task is never a plain Backlog task.
    if let Err(e) = cowork_nodes::create_with_states(&state.rails, user_id, "", &task_id, &fields, &[("proposed_by", by_id)], false).await {
        return tool_error(e.fact);
    }
    tool_ok(
        "Proposed. It waits in Needs you; nothing runs until the owner releases it.",
        json!({ "proposed": { "taskId": task_id, "column": "backlog", "needsYou": true, "needsYouWhy": { "kind": "proposed" } } }),
    )
}

// ─── Board_act ─────────────────────────────────────────────────────────────────

/// One request to the Team board routes (`factory_tasks::router`) as `user_id`:
/// the same handlers, owner checks and refusals as `/api/factory/tasks/*`. The
/// origin's proof headers ride along; nothing is minted.
async fn route(state: &Arc<AppState>, user_id: &str, origin: &Origin, method: Method, uri: &str, body: Option<Value>) -> (StatusCode, Value) {
    let bad = || (StatusCode::BAD_REQUEST, json!({ "error": "bad_request", "message": "Bad board request." }));
    let mut builder = Request::builder().method(method).uri(uri).header("x-allternit-user-id", user_id);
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
    let Ok(request) = builder.body(body) else { return bad() };
    let response = crate::factory_tasks::router().with_state(state.clone()).oneshot(request).await.unwrap_or_else(|never| match never {});
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), 8 << 20).await.unwrap_or_default();
    (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
}

/// A route answer as a tool result: 2xx is structured content, else the
/// route's own code and message as a refusal the card reads.
fn from_route((status, body): (StatusCode, Value), text: &str) -> Value {
    if status.is_success() {
        return tool_ok(text, body);
    }
    let code = body["error"].as_str().or(body["error"]["code"].as_str()).unwrap_or("refused");
    let message = body["message"].as_str().or(body["error"]["fact"].as_str()).unwrap_or("The board refused that.");
    let mut out = refused(code, message);
    if let Some(owner) = body.get("owner") {
        out["structuredContent"]["owner"] = owner.clone();
    }
    out
}

async fn act(state: &Arc<AppState>, user_id: &str, origin: &Origin, args: &Value) -> Value {
    let Some(action) = str_arg(args, "action") else { return tool_error("action is needed.") };
    let note = str_arg(args, "note").map(|n| n.chars().take(MAX_NOTE).collect::<String>());
    match run_action(state, user_id, origin, action, args, note).await {
        Ok(v) | Err(v) => v,
    }
}

async fn run_action(state: &Arc<AppState>, user_id: &str, origin: &Origin, action: &str, args: &Value, note: Option<String>) -> Result<Value, Value> {
    let node = |args: &Value| -> Result<String, Value> { Ok(format!("/factory/tasks/nodes/task-{}", id_arg(args, "taskId")?.trim_start_matches("task-"))) };
    let chain = |args: &Value| -> Result<String, Value> { Ok(format!("/factory/tasks/chains/{}", id_arg(args, "chainId")?)) };
    match action {
        "open_card" => {
            let id = id_arg(args, "runtimeSessionId")?;
            if crate::runtime_sessions::get_one(&state.db, user_id, id).is_err() {
                return Err(refused("not_found", "That card is not yours."));
            }
            Ok(tool_ok("Open the live card.", json!({ "link": format!("allternit://runtime-card/{id}") })))
        }
        "claim" => {
            let uri = format!("{}/claim", node(args)?);
            let agent = id_arg(args, "agentId")?;
            Ok(from_route(route(state, user_id, origin, Method::POST, &uri, Some(json!({ "agentId": agent }))).await, "Claimed."))
        }
        "move" => {
            let uri = format!("{}/move", node(args)?);
            let column = str_arg(args, "column").filter(|c| COLUMNS.contains(c)).ok_or_else(|| tool_error("column is backlog, todo, in-progress, in-review or done."))?;
            let mut body = json!({ "column": column });
            if let Some(n) = note {
                body["note"] = json!(n);
            }
            Ok(from_route(route(state, user_id, origin, Method::POST, &uri, Some(body)).await, "Moved."))
        }
        "release" => {
            let uri = format!("{}/release", node(args)?);
            let may = args.get("botsMayPickUp").and_then(Value::as_bool).ok_or_else(|| tool_error("botsMayPickUp is true or false."))?;
            Ok(from_route(route(state, user_id, origin, Method::POST, &uri, Some(json!({ "botsMayPickUp": may }))).await, "Updated."))
        }
        "hold" => {
            let uri = format!("{}/hold", node(args)?);
            let held = args.get("held").and_then(Value::as_bool).ok_or_else(|| tool_error("held is true or false."))?;
            let mut body = json!({ "held": held });
            if let Some(n) = note {
                body["note"] = json!(n);
            }
            Ok(from_route(route(state, user_id, origin, Method::POST, &uri, Some(body)).await, "Updated."))
        }
        "review" => {
            let uri = format!("{}/review", node(args)?);
            let decision = str_arg(args, "decision").filter(|d| matches!(*d, "approve" | "changes")).ok_or_else(|| tool_error("decision is approve or changes."))?;
            let mut body = json!({ "decision": decision });
            if let Some(n) = note {
                body["note"] = json!(n);
            }
            Ok(from_route(route(state, user_id, origin, Method::POST, &uri, Some(body)).await, "Reviewed."))
        }
        "pause" | "resume" => {
            let uri = format!("{}/{action}", chain(args)?);
            Ok(from_route(route(state, user_id, origin, Method::POST, &uri, None).await, "Updated."))
        }
        "limit" => {
            let uri = chain(args)?;
            let limit = args.get("limit").and_then(Value::as_i64).filter(|n| (1..=100).contains(n)).ok_or_else(|| tool_error("limit is 1 to 100."))?;
            Ok(from_route(route(state, user_id, origin, Method::PATCH, &uri, Some(json!({ "limit": limit }))).await, "Updated."))
        }
        other => Err(tool_error(format!("Unknown action: {other}"))),
    }
}

// ─── Tool dispatch ─────────────────────────────────────────────────────────────

async fn call_tool(state: &Arc<AppState>, user_id: &str, surface: Surface, origin: &Origin, name: &str, args: &Value) -> Value {
    match name {
        "board_view" => view(state, user_id, origin, args).await,
        "propose_task" => propose(state, user_id, origin, args).await,
        "board_act" => {
            // Only the card, only the owner's own request: a model's call over
            // HTTP, an OAuth client or an API key never gets here.
            if surface != Surface::App || origin.client.is_some() {
                return app_only();
            }
            act(state, user_id, origin, args).await
        }
        other => tool_error(format!("Unknown tool: {other}")),
    }
}

// ─── App bridge (built-in connector) ───────────────────────────────────────────

/// `POST /api/mcp/apps` for connector id [`CONNECTOR_ID`], answered in-process
/// for the signed-in caller. Only app-visible tools. `origin` is the card's own
/// request: its proof headers ride into the routes, and an OAuth- or
/// API-key-originated call is that outside client (so `board_act` is refused).
pub(crate) async fn bridge(state: &Arc<AppState>, user_id: &str, origin: &Origin, method: &str, params: &Value) -> Result<Value, AppsError> {
    match method {
        "tools/list" => Ok(json!({ "tools": app_tools() })),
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
            let empty = json!({});
            let args = params.get("arguments").unwrap_or(&empty);
            Ok(call_tool(state, user_id, Surface::App, origin, name, args).await)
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

/// The JSON-RPC core for one already-authorized caller (`origin.client` set for
/// an outside client).
pub(crate) async fn handle_rpc_from(state: &Arc<AppState>, user_id: &str, origin: &Origin, req: &Value) -> Option<Value> {
    let id = req.get("id").cloned()?;
    let method = req["method"].as_str().unwrap_or_default();
    let spec = server_spec();
    let era = mcp_protocol::Era::of(method, &req["params"], None);
    if let Some(done) = mcp_protocol::preflight(&spec, &era, &id, method) {
        return Some(done);
    }
    let response = match method {
        "tools/list" => rpc_ok(id, json!({ "tools": model_tools() })),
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
            rpc_ok(id, call_tool(state, user_id, Surface::Rpc, origin, name, &args).await)
        }
        other => rpc_err(id, -32601, format!("Method not found: {other}")),
    };
    Some(mcp_protocol::finish(&spec, &era, method, response))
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
    challenge_response(StatusCode::FORBIDDEN, json!({ "error": "insufficient_scope", "scope": BOARD_SCOPE }), ("insufficient_scope", "board:act is required"))
}

/// How a caller is treated. `Ok(None)` = the owner's own session (Desktop,
/// Allternit app session token): first-party. `Ok(Some(client))` = an outside
/// client whose token (or API key) carries `board:act`. `Err` = a ready 401/403
/// with the RFC 9728 challenge.
pub async fn authorize(
    jwks: &JwksManager,
    config: &AuthConfig,
    headers: &HeaderMap,
    user: &AuthUser,
    credential: Option<&CredentialContext>,
) -> Result<Option<String>, Response> {
    if let Some(c) = credential {
        if !c.allows(BOARD_SCOPE) {
            return Err(insufficient_scope());
        }
        return Ok(Some(format!("api-key:{}", c.credential_id)));
    }
    let Some(token) = headers.get(header::AUTHORIZATION).and_then(|v| v.to_str().ok()).and_then(|v| v.strip_prefix("Bearer ")).map(str::trim) else {
        return Ok(None);
    };
    let Some(claims) = peek_claims(token) else { return Ok(None) };
    let issuer = claims.get("iss").and_then(Value::as_str).unwrap_or("");
    if claims.get("sid").is_some() || !is_clerk_issuer(issuer, &config.clerk_issuer) {
        return Ok(None);
    }
    match crate::mcp_agents::verify_oauth_claims(jwks, token, config, &resource_url(), BOARD_SCOPE).await {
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

/// `POST /mcp/board`, mounted inside the `/mcp` nest next to `/runtimes`.
pub fn mcp_board_router() -> Router<Arc<AppState>> {
    Router::new().route("/board", post(handle_http))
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
    let mut origin = Origin::from_request(&headers, None, credential.as_ref().map(|Extension(c)| c));
    origin.client = client;
    match handle_rpc_from(&state, &user.user_id, &origin, &req).await {
        Some(body) => crate::mcp_server_routes::rpc_response(req["method"].as_str().unwrap_or_default(), &req["params"], body),
        None => StatusCode::ACCEPTED.into_response(),
    }
}

// ─── Tests ─────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime_session_gateway as gateway;

    async fn state() -> Arc<AppState> {
        let dir = std::env::temp_dir().join(format!("allternit-mcp-board-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let state = crate::test_helpers::app_state(&dir).await;
        allternit_factory_engine::policy::inject_policy(&state.rails.root_dir, &state.rails.ledger, None, "gateway").await.unwrap();
        state
            .db
            .connect()
            .unwrap()
            .execute_batch(
                "INSERT INTO agents (id, user_id, name, model, provider, is_bot, config) VALUES ('bot-a', 'user-a', 'Duet', 'm', 'p', 1, '{}');
                 INSERT INTO agents (id, user_id, name, model, provider, is_bot, config) VALUES ('bot-b', 'user-a', 'dots', 'm', 'p', 1, '{}');",
            )
            .unwrap();
        state
    }

    async fn task(state: &AppState, id: &str) {
        let f = TaskFields { title: Some(format!("Task {id}")), ..Default::default() };
        cowork_nodes::create(&state.rails, "user-a", "", id, &f, false).await.unwrap();
    }

    async fn column_of(state: &AppState, id: &str) -> &'static str {
        let events = cowork_nodes::ledger_events(&state.rails).await.unwrap();
        let (_, node) = cowork_nodes::find(&events, "user-a", id).unwrap();
        crate::factory_tasks::column_of(&node)
    }

    fn act_args(args: Value) -> Value {
        json!({ "name": "board_act", "arguments": args })
    }

    fn names(tools: &[Value]) -> Vec<&str> {
        tools.iter().filter_map(|t| t["name"].as_str()).collect()
    }

    fn proof_headers() -> HeaderMap {
        let mut headers = HeaderMap::new();
        headers.insert(crate::subscription_routes::HUMAN_PROOF_HEADER, crate::subscription_routes::test_desktop_proof().parse().unwrap());
        headers
    }

    #[tokio::test]
    async fn mcp_board_tool_lists_split_the_model_from_the_card() {
        // The model: read and propose only. The card: read and act.
        assert_eq!(names(&model_tools()), ["board_view", "propose_task"]);
        assert_eq!(names(&app_tools()), ["board_view", "board_act"]);
        let st = state().await;
        let list = bridge(&st, "user-a", &Origin::default(), "tools/list", &json!({})).await.unwrap();
        assert_eq!(names(list["tools"].as_array().unwrap()), ["board_view", "board_act"]);
        // The model's own HTTP list never shows board_act.
        let req = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list", "params": {} });
        let out = handle_rpc_from(&st, "user-a", &Origin::default(), &req).await.unwrap();
        let listed = out["result"]["tools"].as_array().cloned().unwrap_or_default();
        assert!(!names(&listed).contains(&"board_act"), "{out}");
        // The card resource is served.
        assert!(read_resource(CARD_URI).is_some() && read_resource("ui://allternit/other").is_none());
    }

    #[tokio::test]
    async fn mcp_board_act_from_an_outside_client_is_refused() {
        let st = state().await;
        task(&st, "t-1").await;
        let args = act_args(json!({ "action": "claim", "taskId": "t-1", "agentId": "bot-a" }));
        // An OAuth client's call, even through the bridge, even with a proof header beside it.
        let token = crate::auth::OAuthAccessToken { client: "claude-ai".into(), scopes: vec![BOARD_SCOPE.into()] };
        let oauth = Origin::from_request(&proof_headers(), Some(&token), None);
        let out = bridge(&st, "user-a", &oauth, "tools/call", &args).await.unwrap();
        assert_eq!((out["isError"].as_bool(), out["structuredContent"]["error"].as_str()), (Some(true), Some("first_party_only")), "{out}");
        // An API key.
        let key = CredentialContext { credential_id: "k1".into(), kind: "access", scopes: vec!["*".into()] };
        let keyed = Origin::from_request(&proof_headers(), None, Some(&key));
        let out = bridge(&st, "user-a", &keyed, "tools/call", &args).await.unwrap();
        assert_eq!(out["structuredContent"]["error"], "first_party_only", "{out}");
        // A model's call over POST /mcp/board, even the owner's own session.
        let rpc = json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": { "name": "board_act", "arguments": args["arguments"].clone() } });
        let mut owner = Origin::from_request(&proof_headers(), None, None);
        let out = handle_rpc_from(&st, "user-a", &owner, &rpc).await.unwrap();
        assert_eq!(out["result"]["structuredContent"]["error"], "first_party_only", "{out}");
        owner.client = Some("claude-ai".into());
        let out = handle_rpc_from(&st, "user-a", &owner, &rpc).await.unwrap();
        assert_eq!(out["result"]["structuredContent"]["error"], "first_party_only", "{out}");
        // Nothing was claimed.
        let events = cowork_nodes::ledger_events(&st.rails).await.unwrap();
        let (_, node) = cowork_nodes::find(&events, "user-a", "t-1").unwrap();
        assert!(cowork_nodes::state_of(&node, "claim_owner_id").is_none());
    }

    #[tokio::test]
    async fn mcp_board_card_claims_once_and_a_second_claim_names_the_owner() {
        let st = state().await;
        task(&st, "t-1").await;
        let args = act_args(json!({ "action": "claim", "taskId": "t-1", "agentId": "bot-a" }));
        let out = bridge(&st, "user-a", &Origin::default(), "tools/call", &args).await.unwrap();
        assert_eq!(out["structuredContent"]["card"]["owner"]["id"], "bot-a", "{out}");
        // The owner claiming again is the same answer (cowork_nodes::claim_task is idempotent for the holder).
        let out = bridge(&st, "user-a", &Origin::default(), "tools/call", &args).await.unwrap();
        assert_eq!(out["structuredContent"]["card"]["owner"]["id"], "bot-a", "{out}");
        // Another bot's claim is refused and names the owner.
        let other = act_args(json!({ "action": "claim", "taskId": "t-1", "agentId": "bot-b" }));
        let out = bridge(&st, "user-a", &Origin::default(), "tools/call", &other).await.unwrap();
        assert_eq!((out["isError"].as_bool(), out["structuredContent"]["error"].as_str()), (Some(true), Some("already_claimed")), "{out}");
        assert_eq!(out["structuredContent"]["owner"]["id"], "bot-a");
        // A path-shaped id never reaches another route.
        let bad = act_args(json!({ "action": "claim", "taskId": "../chains/x", "agentId": "bot-a" }));
        let out = bridge(&st, "user-a", &Origin::default(), "tools/call", &bad).await.unwrap();
        assert_eq!(out["isError"], true, "{out}");
    }

    #[tokio::test]
    async fn mcp_board_propose_task_lands_in_needs_you() {
        let st = state().await;
        let origin = Origin { headers: HeaderMap::new(), client: Some("claude-ai".into()) };
        let out = call_tool(&st, "user-a", Surface::Rpc, &origin, "propose_task", &json!({ "title": "Clear the cache", "note": "41 GB of it is old.", "botId": "bot-a" })).await;
        assert!(out.get("isError").is_none(), "{out}");
        let id = out["structuredContent"]["proposed"]["taskId"].as_str().unwrap().to_string();
        let seen = call_tool(&st, "user-a", Surface::Rpc, &origin, "board_view", &json!({ "view": "needs_you" })).await;
        let cards = seen["structuredContent"]["cards"].as_array().unwrap();
        let card = cards.iter().find(|c| c["taskId"] == id.as_str()).unwrap_or_else(|| panic!("proposal is in Needs you: {seen}"));
        assert_eq!((card["needsYouWhy"]["kind"].as_str(), card["column"].as_str()), (Some("proposed"), Some("backlog")), "{card}");
        assert!(card["owner"].is_null() && card["botsMayPickUp"] == false, "{card}");
        assert!(card["title"].as_str().unwrap().starts_with("Proposed by Duet:"), "{card}");
        // Nothing runs: it is not in a working column and no bot may pick it up.
        assert_eq!(column_of(&st, &id).await, "backlog");
        // A bot that is not the owner's is refused and writes nothing.
        let out = call_tool(&st, "user-a", Surface::Rpc, &origin, "propose_task", &json!({ "title": "x", "note": "y", "botId": "someone-else" })).await;
        assert_eq!(out["isError"], true, "{out}");
        // The card resource names no raw HTML sinks.
        assert!(!CARD_HTML.contains("innerHTML") && CARD_HTML.contains("__TEAM_BOARD_FIXTURE__"));
    }

    /// GAP 36: the marker is in the create's own write, so the task is never a plain Backlog task.
    #[tokio::test]
    async fn mcp_board_propose_task_carries_proposed_by_from_the_create() {
        let st = state().await;
        let origin = Origin { headers: HeaderMap::new(), client: Some("claude-ai".into()) };
        let out = call_tool(&st, "user-a", Surface::Rpc, &origin, "propose_task", &json!({ "title": "Rotate logs", "botId": "bot-a" })).await;
        let id = out["structuredContent"]["proposed"]["taskId"].as_str().unwrap().to_string();
        let events = cowork_nodes::ledger_events(&st.rails).await.unwrap();
        let (_, node) = cowork_nodes::find(&events, "user-a", &id).unwrap();
        assert_eq!(cowork_nodes::state_of(&node, "proposed_by"), Some("bot-a"));
        let seen = call_tool(&st, "user-a", Surface::Rpc, &origin, "board_view", &json!({ "view": "needs_you" })).await;
        assert!(seen["structuredContent"]["cards"].as_array().unwrap().iter().any(|c| c["taskId"] == id.as_str()), "{seen}");
        // The create itself takes initial states: one write, node and marker together.
        let f = TaskFields { title: Some("Direct".into()), status: Some("backlog".into()), ..Default::default() };
        cowork_nodes::create_with_states(&st.rails, "user-a", "", "t-direct", &f, &[("proposed_by", "bot-a".into())], false).await.unwrap();
        let events = cowork_nodes::ledger_events(&st.rails).await.unwrap();
        let (_, node) = cowork_nodes::find(&events, "user-a", "t-direct").unwrap();
        assert_eq!(cowork_nodes::state_of(&node, "proposed_by"), Some("bot-a"));
    }

    #[tokio::test]
    async fn mcp_board_review_needs_the_person_proof() {
        let st = state().await;
        task(&st, "t-9").await;
        cowork_nodes::bot_move(&st.rails, "user-a", "t-9", "in-review").await.unwrap();
        let review = act_args(json!({ "action": "review", "taskId": "t-9", "decision": "approve" }));
        let to_done = act_args(json!({ "action": "move", "taskId": "t-9", "column": "done" }));
        gateway::GATE_MODE
            .scope(crate::authority::check::Mode::Enforce, async {
                // No person proof behind the call: refused, and nothing changes.
                let out = bridge(&st, "user-a", &Origin::default(), "tools/call", &review).await.unwrap();
                assert_eq!((out["isError"].as_bool(), out["structuredContent"]["error"].as_str()), (Some(true), Some("human_only")), "{out}");
                let out = bridge(&st, "user-a", &Origin::default(), "tools/call", &to_done).await.unwrap();
                assert_eq!(out["isError"], true, "a move to Done without proof is refused: {out}");
                assert_eq!(column_of(&st, "t-9").await, "in-review");
                // A machine marker beside the proof is still a machine.
                let mut headers = proof_headers();
                headers.insert("x-allternit-agent-id", "bot_card".parse().unwrap());
                let machine = Origin::from_request(&headers, None, None);
                let out = bridge(&st, "user-a", &machine, "tools/call", &review).await.unwrap();
                assert_eq!(out["structuredContent"]["error"], "human_only", "{out}");
                assert_eq!(column_of(&st, "t-9").await, "in-review");
                // The owner's own request carries its proof: approved, closed.
                let owner = Origin::from_request(&proof_headers(), None, None);
                let out = bridge(&st, "user-a", &owner, "tools/call", &review).await.unwrap();
                assert!(out.get("isError").is_none(), "{out}");
                assert_eq!(out["structuredContent"]["card"]["column"], "done", "{out}");
            })
            .await;
    }
}
