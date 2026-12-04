//! allternit-api as an MCP *server* — `tools/list` / `tools/call` over the
//! MCP Streamable HTTP transport (single JSON-RPC endpoint, plain JSON
//! responses — no server-initiated push, so no SSE upgrade needed for this
//! tool set).
//!
//! Previously `mcp_routes.rs` only let allternit-api act as an MCP *client*
//! (consuming external MCP servers via the `/mcp/connectors` catalog). This
//! is the inverse direction: an external MCP client (Claude Code, Claude
//! Desktop, etc.) can point at `/mcp/server` with a Clerk bearer token and
//! call the same tool registry `tool_routes.rs` already exposes over REST.
//! Mounted inside the existing `/mcp` nest, so it inherits the same
//! `auth_middleware` Clerk gate as everything else there — no new attack
//! surface beyond what `/api/tools/execute` already grants an authenticated
//! caller.
//!
//! Scope limits, stated rather than silently assumed: single JSON-RPC
//! request objects only (no batch arrays); no `Mcp-Session-Id`
//! issuance/enforcement (stateless — fine for a tool set with no
//! server-initiated messages, but a strict client may expect one).

use axum::{
    extract::{Extension, State},
    http::StatusCode,
    response::IntoResponse,
    routing::post,
    Json, Router,
};
use rusqlite::{params, Connection};
use sha2::{Digest, Sha256};
use serde::Deserialize;
use serde_json::{json, Value};
use std::sync::Arc;

use crate::auth::AuthUser;
use crate::mcp_tunnel_auth::require_tunnel_auth;
use crate::tool_routes::{execute_tool_internal, ExecuteToolRequest};
use crate::AppState;

const SERVER_VERSION: &str = env!("CARGO_PKG_VERSION");

/// Protocol versions, `initialize`, `server/discover` and modern result
/// decoration come from the shared `mcp-protocol` crate.
fn server_spec() -> mcp_protocol::ServerSpec {
    mcp_protocol::servers::agents(SERVER_VERSION)
}

pub fn mcp_server_router() -> Router<Arc<AppState>> {
    Router::new()
        .route("/server", post(handle_rpc))
        .route("/pins/check", post(pins_check_route))
        .route("/pins/approve", post(pins_approve_route))
}

// ─── Tool pinning ───────────────────────────────────────────────────────────
//
// Same rule as `mcp_directory_held.rs`: once a server's tools are pinned, a new
// tool or a changed name/description/inputSchema/annotations stays out of the
// bot's tool list until the owner approves it. The first sight of a server pins
// what it lists. A change opens a `tool_changed` attention item.

/// sha256 of `(name, description, inputSchema, annotations)`. `serde_json` keeps
/// object keys sorted, so the same tool always hashes the same.
pub fn tool_hash(tool: &Value) -> String {
    let canon = json!([tool["name"], tool["description"], tool["inputSchema"], tool["annotations"]]);
    hex::encode(Sha256::digest(canon.to_string().as_bytes()))
}

/// A tool id as people read it: `list_recent_files` → "List recent files".
pub fn tool_label(name: &str) -> String {
    let mut out = String::new();
    let mut prev_lower = false;
    for c in name.chars() {
        if matches!(c, '_' | '-' | '.' | '/') {
            out.push(' ');
            prev_lower = false;
        } else if c.is_uppercase() && prev_lower {
            out.push(' ');
            out.extend(c.to_lowercase());
            prev_lower = false;
        } else {
            out.push(c);
            prev_lower = c.is_lowercase();
        }
    }
    let out = out.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut chars = out.chars();
    chars.next().map_or(String::new(), |f| f.to_uppercase().chain(chars).collect())
}

/// The connector behind a server id, for naming it and showing its logo.
pub fn server_connector(conn: &Connection, owner: &str, server_id: &str) -> Option<Value> {
    conn.query_row("SELECT name, name_id, url FROM mcp_connectors WHERE id = ?1 AND user_id = ?2", params![server_id, owner], |r| {
        Ok(json!({ "name": r.get::<_, String>(0)?, "id": r.get::<_, String>(1)?, "url": r.get::<_, String>(2)? }))
    })
    .ok()
}

/// What to call a server in a sentence. A bare id never reaches the screen: local servers
/// report a name as their id, and a removed connector has only a UUID left.
pub fn server_label(connector: Option<&Value>, server_id: &str) -> String {
    match connector.and_then(|c| c["name"].as_str()).filter(|n| !n.trim().is_empty()) {
        Some(name) => name.to_string(),
        None if uuid::Uuid::parse_str(server_id).is_ok() || server_id.trim().is_empty() => "A connected app".to_string(),
        None => server_id.to_string(),
    }
}

/// The inbox line for one held tool.
pub fn tool_held_summary(server: &str, tool: &str, reason: &str) -> String {
    let tool = tool_label(tool);
    if reason == "new" {
        format!("{server} added a new tool, {tool}. It stays off until you approve it.")
    } else {
        format!("{server} changed its {tool} tool. It stays off until you approve it.")
    }
}

/// Split `tools` into the ones the owner may use and the ones held (`new` or `changed`).
/// A server with no pins yet is pinned as listed (nothing held). Each held tool opens
/// its own `tool_changed` item (`source_id` = `server/tool`) with an Approve retry.
pub fn check_pins(conn: &Connection, owner: &str, server_id: &str, tools: &[Value]) -> (Vec<String>, Vec<Value>) {
    let pinned: i64 = conn.query_row("SELECT COUNT(*) FROM mcp_tool_pins WHERE owner = ?1 AND server_id = ?2", params![owner, server_id], |r| r.get(0)).unwrap_or(0);
    let now = crate::agent_gateway_routes::now();
    let mut allowed = vec![];
    let mut held = vec![];
    for t in tools {
        let Some(name) = t["name"].as_str() else { continue };
        let hash = tool_hash(t);
        if pinned == 0 {
            let _ = conn.execute("INSERT OR REPLACE INTO mcp_tool_pins (owner, server_id, tool, hash, approved_at, description) VALUES (?1,?2,?3,?4,?5,?6)", params![owner, server_id, name, hash, now, t["description"].as_str()]);
            allowed.push(name.to_string());
            continue;
        }
        let stored: Option<(String, Option<String>)> = conn.query_row("SELECT hash, description FROM mcp_tool_pins WHERE owner = ?1 AND server_id = ?2 AND tool = ?3", params![owner, server_id, name], |r| Ok((r.get(0)?, r.get(1)?))).ok();
        match stored {
            Some((h, _)) if h == hash => allowed.push(name.to_string()),
            other => {
                let reason = if other.is_some() { "changed" } else { "new" };
                let old = other.and_then(|(_, d)| d);
                held.push(json!({ "tool": name, "reason": reason, "hash": hash, "oldDescription": old, "newDescription": t["description"] }));
            }
        }
    }
    let connector = if held.is_empty() { None } else { server_connector(conn, owner, server_id) };
    let server = server_label(connector.as_ref(), server_id);
    for h in &held {
        let name = h["tool"].as_str().unwrap_or_default();
        crate::netops::alerts::open(
            conn,
            &crate::netops::alerts::Item {
                owner: owner.to_string(),
                kind: "tool_changed".into(),
                severity: "warn".into(),
                source: "mcp".into(),
                source_id: format!("{server_id}/{name}"),
                summary: tool_held_summary(&server, name, h["reason"].as_str().unwrap_or("changed")),
                detail: json!({ "serverId": server_id, "tool": name, "reason": h["reason"], "hash": h["hash"], "oldDescription": h["oldDescription"], "newDescription": h["newDescription"] }),
                retry: Some(json!({ "pinApprove": { "serverId": server_id, "tool": name, "hash": h["hash"] } })),
                ..Default::default()
            },
        );
    }
    (allowed, held)
}

/// Approve: re-pin `tools` (the held ones, as the server lists them now) and close their items.
pub fn approve_pins(conn: &Connection, owner: &str, server_id: &str, tools: &[Value]) -> usize {
    let mut n = 0;
    for t in tools {
        let Some(name) = t["name"].as_str() else { continue };
        n += pin_tool(conn, owner, server_id, name, &tool_hash(t), t["description"].as_str());
    }
    n
}

/// Pin one tool at `hash` and resolve its `tool_changed` item. Used by Approve in the inbox.
pub fn pin_tool(conn: &Connection, owner: &str, server_id: &str, tool: &str, hash: &str, description: Option<&str>) -> usize {
    let now = crate::agent_gateway_routes::now();
    let n = conn.execute("INSERT OR REPLACE INTO mcp_tool_pins (owner, server_id, tool, hash, approved_at, description) VALUES (?1,?2,?3,?4,?5,?6)", params![owner, server_id, tool, hash, now, description]).unwrap_or(0);
    crate::netops::alerts::resolve_source(conn, owner, "tool_changed", &format!("{server_id}/{tool}"), "approved");
    n
}

#[derive(Debug, Deserialize)]
struct PinsBody {
    #[serde(rename = "serverId")]
    server_id: String,
    #[serde(default)]
    tools: Vec<Value>,
}

async fn pins_run(state: Arc<AppState>, user: AuthUser, body: PinsBody, approve: bool) -> axum::response::Response {
    if body.server_id.trim().is_empty() {
        return (StatusCode::BAD_REQUEST, Json(json!({ "error": "serverId is required" }))).into_response();
    }
    let res = tokio::task::spawn_blocking(move || {
        let conn = state.db.connect().map_err(|e| e.to_string())?;
        Ok::<Value, String>(if approve {
            json!({ "pinned": approve_pins(&conn, &user.user_id, &body.server_id, &body.tools) })
        } else {
            let (allowed, held) = check_pins(&conn, &user.user_id, &body.server_id, &body.tools);
            json!({ "allowed": allowed, "held": held })
        })
    })
    .await;
    match res {
        Ok(Ok(v)) => Json(v).into_response(),
        Ok(Err(e)) => (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({ "error": e }))).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({ "error": e.to_string() }))).into_response(),
    }
}

/// `POST /mcp/pins/check` `{serverId, tools}` → `{allowed, held}`.
async fn pins_check_route(State(state): State<Arc<AppState>>, Extension(user): Extension<AuthUser>, Json(body): Json<PinsBody>) -> axum::response::Response {
    pins_run(state, user, body, false).await
}

/// `POST /mcp/pins/approve` `{serverId, tools}` → `{pinned}`.
async fn pins_approve_route(State(state): State<Arc<AppState>>, Extension(user): Extension<AuthUser>, Json(body): Json<PinsBody>) -> axum::response::Response {
    pins_run(state, user, body, true).await
}

#[derive(Debug, Deserialize)]
pub struct JsonRpcRequest {
    pub(crate) id: Option<Value>,
    pub(crate) method: String,
    #[serde(default)]
    pub(crate) params: Value,
}

async fn tool_catalog(state: &AppState) -> Vec<Value> {
    let mut tools = vec![
        json!({
            "name": "shell.exec",
            "description": "Execute a shell command on the allternit-api host.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "command": { "type": "string" },
                    "cwd": { "type": "string" }
                },
                "required": ["command"]
            }
        }),
        json!({
            "name": "file.read",
            "description": "Read a file's contents.",
            "inputSchema": {
                "type": "object",
                "properties": { "path": { "type": "string" } },
                "required": ["path"]
            }
        }),
        json!({
            "name": "file.write",
            "description": "Write content to a file.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "path": { "type": "string" },
                    "content": { "type": "string" }
                },
                "required": ["path", "content"]
            }
        }),
        json!({
            "name": "file.list",
            "description": "List a directory's entries.",
            "inputSchema": {
                "type": "object",
                "properties": { "path": { "type": "string" } }
            }
        }),
        json!({
            "name": "file.exists",
            "description": "Check whether a path exists.",
            "inputSchema": {
                "type": "object",
                "properties": { "path": { "type": "string" } },
                "required": ["path"]
            }
        }),
        json!({
            "name": "file.remove",
            "description": "Delete a file.",
            "inputSchema": {
                "type": "object",
                "properties": { "path": { "type": "string" } },
                "required": ["path"]
            }
        }),
        json!({
            "name": "system.info",
            "description": "Get host platform/arch/hostname info.",
            "inputSchema": { "type": "object", "properties": {} }
        }),
        json!({
            "name": "system.env",
            "description": "Read an environment variable (or list all if no key given).",
            "inputSchema": {
                "type": "object",
                "properties": { "key": { "type": "string" } }
            }
        }),
        json!({
            "name": "http.get",
            "description": "Make an HTTP GET request.",
            "inputSchema": {
                "type": "object",
                "properties": { "url": { "type": "string" } },
                "required": ["url"]
            }
        }),
        json!({
            "name": "http.post",
            "description": "Make an HTTP POST request.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "url": { "type": "string" },
                    "body": {},
                    "headers": { "type": "object" }
                },
                "required": ["url"]
            }
        }),
        json!({
            "name": "time.now",
            "description": "Get the current UTC time.",
            "inputSchema": { "type": "object", "properties": {} }
        }),
        json!({
            "name": "inference.execute_routed_turn",
            "description": "Run a prompt through a local CLI inference provider (codex, claude-code, cursor, openrouter).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "provider": { "type": "string", "enum": ["codex", "claude-code", "cursor", "openrouter"] },
                    "prompt": { "type": "string" }
                },
                "required": ["provider", "prompt"]
            }
        }),
        json!({
            "name": "inference.get_routed_usage",
            "description": "Return recent routed CLI inference usage events.",
            "inputSchema": {
                "type": "object",
                "properties": { "limit": { "type": "integer", "default": 50 } }
            }
        }),
    ];

    // Office-engine markdown conversion tools — descriptors shared with the
    // REST registry (`tool_routes::list_tools`), so both front doors advertise
    // the same contract.
    for tool in crate::tool_routes::markdown_builtin_tools() {
        tools.push(json!({
            "name": tool.get("id").cloned().unwrap_or(Value::Null),
            "description": tool.get("description").cloned().unwrap_or(Value::Null),
            "inputSchema": tool.get("parameters").cloned().unwrap_or(json!({})),
        }));
    }

    tools.extend(aai_tool_descriptors());
    tools.extend(board_tool_descriptors());

    // Attached MCP servers from the dispatcher registry.
    for remote in state.mcp_dispatcher.list_tools().await {
        tools.push(remote);
    }

    tools
}

/// A modern client's `Mcp-Method` / `Mcp-Name` headers must agree with the
/// body (MCP 2026-07-28); a mismatch is HTTP 400 with `-32020`.
/// A JSON-RPC reply as a Streamable HTTP response, with the status the
/// request's era calls for (`mcp_protocol::http_status`): 400 for version /
/// header errors, 404 for an unknown method on a modern request, else 200.
/// Every allternit-api MCP server answers through this.
pub(crate) fn rpc_response(method: &str, params: &Value, body: Value) -> axum::response::Response {
    let modern = mcp_protocol::Era::of(method, params, None).is_modern();
    let status = StatusCode::from_u16(mcp_protocol::http_status(modern, &body)).unwrap_or(StatusCode::OK);
    (status, Json(body)).into_response()
}

pub(crate) fn header_mismatch(headers: &axum::http::HeaderMap, req: &JsonRpcRequest) -> Option<axum::response::Response> {
    let h = |name: &str| headers.get(name).and_then(|v| v.to_str().ok());
    let id = req.id.clone().unwrap_or_default();
    mcp_protocol::check_headers(&id, &req.method, &req.params, h("mcp-method"), h("mcp-name"))
        .map(|err| (StatusCode::BAD_REQUEST, Json(err)).into_response())
}

fn success(id: Value, result: Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "result": result })
}

fn rpc_error(id: Value, code: i32, message: String) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
}

const TUNNEL_ID_HEADER: &str = "x-allternit-tunnel-id";
const TUNNEL_CERT_THUMBPRINT_HEADER: &str = "x-allternit-client-cert-thumbprint";
const TUNNEL_OAUTH_ISSUER_HEADER: &str = "x-allternit-oauth-issuer";
const TUNNEL_OAUTH_AUDIENCE_HEADER: &str = "x-allternit-oauth-audience";
const TUNNEL_HEADERS_GATEWAY_ONLY: &str = "tunnel headers are set by the gateway only";

/// True when the request carries any header that only the gateway (the mTLS
/// terminator in front of `/mcp/server`) may assert: `x-allternit-tunnel-*`,
/// the client-certificate thumbprint, or the OAuth issuer / audience. Presence
/// counts, even with an empty value.
fn carries_tunnel_headers(headers: &axum::http::HeaderMap) -> bool {
    headers.keys().any(|name| {
        let name = name.as_str();
        name.starts_with("x-allternit-tunnel-")
            || name == TUNNEL_CERT_THUMBPRINT_HEADER
            || name == TUNNEL_OAUTH_ISSUER_HEADER
            || name == TUNNEL_OAUTH_AUDIENCE_HEADER
    })
}

/// `/mcp/server` sits behind the Clerk `auth_middleware`, so any signed-in
/// user can reach it and set any header. Tunnel headers are therefore only
/// believed when the request also proves it came through the gateway with
/// the internal service token (`internal_auth::require_internal_token`, same
/// shared secret and same localhost-only no-token dev bypass). Without that
/// credential a request carrying them is refused (401, JSON-RPC -32001), so a
/// forged thumbprint or issuer can never satisfy a tunnel policy. A request
/// with no tunnel headers takes the ordinary signed-in path unchanged.
#[tracing::instrument(skip_all, name = "mcp_server.handle_rpc", fields(method = %req.method))]
async fn handle_rpc(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    credential: Option<Extension<crate::enterprise_auth::CredentialContext>>,
    peer: Option<axum::extract::ConnectInfo<std::net::SocketAddr>>,
    headers: axum::http::HeaderMap,
    Json(req): Json<JsonRpcRequest>,
) -> axum::response::Response {
    let gateway_token = state.config.internal_service_token();
    let local_dev_bypass = state.config.local_dev_bypass();
    handle_rpc_gated(&state, user, credential.as_ref().map(|c| &c.0), peer, headers, req, gateway_token.as_deref(), local_dev_bypass).await
}

/// [`handle_rpc`] with the gateway credential passed in (tests pass it
/// directly instead of racing on the process-wide env var).
#[allow(clippy::too_many_arguments)]
async fn handle_rpc_gated(
    state: &Arc<AppState>,
    user: AuthUser,
    credential: Option<&crate::enterprise_auth::CredentialContext>,
    peer: Option<axum::extract::ConnectInfo<std::net::SocketAddr>>,
    headers: axum::http::HeaderMap,
    req: JsonRpcRequest,
    gateway_token: Option<&str>,
    local_dev_bypass: bool,
) -> axum::response::Response {
    if carries_tunnel_headers(&headers)
        && crate::internal_auth::check_internal_token(&headers, peer, gateway_token, local_dev_bypass).is_err()
    {
        tracing::warn!(user_id = %user.user_id, "mcp/server: tunnel headers without the gateway credential");
        return (
            StatusCode::UNAUTHORIZED,
            Json(rpc_error(Value::Null, -32001, TUNNEL_HEADERS_GATEWAY_ONLY.to_string())),
        )
            .into_response();
    }
    if let Some(resp) = header_mismatch(&headers, &req) {
        return resp;
    }
    let tunnel_id = headers
        .get(TUNNEL_ID_HEADER)
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let thumbprint = headers
        .get(TUNNEL_CERT_THUMBPRINT_HEADER)
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let issuer = headers
        .get(TUNNEL_OAUTH_ISSUER_HEADER)
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let audience = headers
        .get(TUNNEL_OAUTH_AUDIENCE_HEADER)
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty());

    match require_tunnel_auth(
        &state.db,
        tunnel_id,
        thumbprint.as_deref(),
        issuer.as_deref(),
        audience.as_deref(),
    ) {
        Ok(_) => {
            let org_id = crate::authority::org_or_tenant(&user);
            // OAuth access tokens (ChatGPT / Claude connectors) are verified
            // for audience + scope and limited to the read-only agent tools.
            let agents_only = match crate::mcp_agents::authorize_bearer(state, &headers).await {
                Ok(v) => v,
                Err(resp) => return resp,
            };
            // The bot a Team board call acts as comes from the request, never the arguments (gap 29).
            let caller = crate::mcp_board_tools::Caller::from_request(&headers, credential);
            handle_rpc_inner(state, &user.user_id, org_id, req, agents_only, &caller).await
        }
        Err(result) => (
            StatusCode::UNAUTHORIZED,
            Json(rpc_error(
                serde_json::Value::Null,
                -32001,
                format!("MCP tunnel auth failed: {}", result.reason()),
            )),
        )
            .into_response(),
    }
}

/// Internal sibling of `/mcp/server` for the local gizzi runtime's MCP client
/// (the `allternit-tools` bundled server in cmd/gizzi-code): same tool
/// registry, but gated by `internal_auth::require_internal_token` (shared
/// secret) instead of Clerk, with the user named explicitly via
/// `x-allternit-user-id` — the same trust model as
/// `connector_routes::mcp_proxy_internal`. Mounted by `internal_routes.rs` at
/// `/internal/tools/mcp`, outside the Clerk-protected router.
pub async fn mcp_tools_internal(
    State(state): State<Arc<AppState>>,
    headers: axum::http::HeaderMap,
    peer: Option<axum::extract::ConnectInfo<std::net::SocketAddr>>,
    Json(req): Json<JsonRpcRequest>,
) -> impl IntoResponse {
    if let Err(status) = crate::internal_auth::require_internal_token(&headers, peer, &state) {
        return (status, Json(json!({"error": "unauthorized"}))).into_response();
    }
    let user_id = headers
        .get("x-allternit-user-id")
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let org_id = headers
        .get("x-allternit-organization-id")
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    match user_id {
        Some(user_id) => {
            let caller = crate::mcp_board_tools::Caller::from_request(&headers, None);
            handle_rpc_inner(&state, &user_id, org_id.as_deref(), req, false, &caller).await
        }
        None => (
            StatusCode::BAD_REQUEST,
            Json(json!({"error": "x-allternit-user-id header is required"})),
        )
            .into_response(),
    }
}

/// Stdio entry point used by `allternit-mcp-server`. Parses one JSON-RPC
/// request line, dispatches it, and returns the serialized response (or None
/// for notifications that require no response body).
pub async fn mcp_tools_internal_stdio(state: &Arc<AppState>, user_id: &str, line: &str) -> Option<String> {
    let req: JsonRpcRequest = match serde_json::from_str(line) {
        Ok(req) => req,
        Err(e) => {
            return Some(serde_json::to_string(&rpc_error(
                serde_json::Value::Null,
                -32700,
                format!("Parse error: {e}"),
            )).unwrap_or_default());
        }
    };

    if req.id.is_none() {
        // Notification: no response body required.
        return None;
    }

    let response = handle_rpc_inner_value(state, user_id, None, req, false, &crate::mcp_board_tools::Caller::Owner).await;
    Some(serde_json::to_string(&response).unwrap_or_default())
}

/// Shared JSON-RPC core behind both the Clerk-gated `/mcp/server` route and
/// the internal-token-gated `/internal/tools/mcp` route.
async fn handle_rpc_inner(
    state: &Arc<AppState>,
    user_id: &str,
    org_id: Option<&str>,
    req: JsonRpcRequest,
    agents_only: bool,
    caller: &crate::mcp_board_tools::Caller,
) -> axum::response::Response {
    // JSON-RPC notifications (no `id`) get no response body — the caller
    // isn't waiting on one. `notifications/initialized` is the only one this
    // server expects.
    if req.id.is_none() {
        return StatusCode::ACCEPTED.into_response();
    }

    let (method, params) = (req.method.clone(), req.params.clone());
    rpc_response(&method, &params, handle_rpc_inner_value(state, user_id, org_id, req, agents_only, caller).await)
}

/// The agents server for a call the cloud edge already verified (OAuth token
/// checked for `aud` and `agents:read`): always the read-only agent tools, as for
/// any OAuth caller. See [`crate::mcp_edge_relay`].
pub async fn relayed_agents_rpc(state: &Arc<AppState>, user_id: &str, body: &[u8]) -> axum::response::Response {
    match serde_json::from_slice::<JsonRpcRequest>(body) {
        Ok(req) => handle_rpc_inner(state, user_id, None, req, true, &crate::mcp_board_tools::Caller::Owner).await,
        Err(e) => Json(rpc_error(serde_json::Value::Null, -32700, format!("Parse error: {e}"))).into_response(),
    }
}

/// Value-returning core so the stdio binary can reuse the same dispatch logic
/// without constructing Axum responses.
async fn handle_rpc_inner_value(
    state: &Arc<AppState>,
    user_id: &str,
    org_id: Option<&str>,
    req: JsonRpcRequest,
    agents_only: bool,
    caller: &crate::mcp_board_tools::Caller,
) -> Value {
    let id = req.id.clone().unwrap_or_default();
    let spec = server_spec();
    let era = mcp_protocol::Era::of(&req.method, &req.params, None);
    if let Some(done) = mcp_protocol::preflight(&spec, &era, &id, &req.method) {
        return done;
    }
    let method = req.method.clone();
    let response = dispatch_method(state, user_id, org_id, req, agents_only, id, caller).await;
    mcp_protocol::finish(&spec, &era, &method, response)
}

/// The server's own methods (everything `mcp_protocol::preflight` doesn't
/// answer).
async fn dispatch_method(
    state: &Arc<AppState>,
    user_id: &str,
    org_id: Option<&str>,
    req: JsonRpcRequest,
    agents_only: bool,
    id: Value,
    caller: &crate::mcp_board_tools::Caller,
) -> Value {
    match req.method.as_str() {
        "tools/list" => {
            let mut tools = if agents_only { Vec::new() } else { tool_catalog(state).await };
            tools.extend(crate::mcp_agents::tool_descriptors());
            success(id, json!({ "tools": tools }))
        }

        "resources/list" => success(id, json!({ "resources": crate::mcp_agents::resource_descriptors() })),

        "resources/templates/list" => success(id, json!({ "resourceTemplates": [] })),

        "resources/read" => {
            let uri = req.params.get("uri").and_then(|v| v.as_str()).unwrap_or_default();
            match crate::mcp_agents::read_resource(uri) {
                Some(result) => success(id, result),
                None => rpc_error(id, -32002, format!("Resource not found: {uri}")),
            }
        }

        "tools/call" => {
            let name = req
                .params
                .get("name")
                .and_then(|v| v.as_str())
                .unwrap_or_default()
                .to_string();
            let arguments = req
                .params
                .get("arguments")
                .cloned()
                .unwrap_or_else(|| json!({}));
            // Authority kernel token for an ask or human-only tool, outside `arguments`
            // so it is not part of the hashed action (plan step 9).
            let approval_token = req
                .params
                .get("approval_token")
                .and_then(|v| v.as_str())
                .map(str::to_string);
            // One kernel context for every path below. Each path runs exactly one `check`:
            // agents tools, agent-interface tools and `inference.*` check here; `time.now` and
            // native tools in `execute_tool_internal`; `<server>.<tool>` in `dispatch_call`.
            // Scope: `org_id` is the organization-or-tenant id, so the chain is
            // `authority::kernel_scope`'s.
            let kernel_ctx = crate::authority::check::CheckCtx::new(state.db.clone(), user_id, org_id)
                .with_token(approval_token.clone());

            if let Some(result) =
                crate::mcp_agents::call_tool(state, &kernel_ctx, user_id, &name, arguments.clone()).await
            {
                return success(id, result);
            }
            if agents_only {
                return rpc_error(id, -32602, format!("Unknown tool: {name}"));
            }

            let result = if is_aai_tool(&name) {
                call_aai_tool(state, &kernel_ctx, user_id, &name, arguments).await
            } else if name.starts_with("inference.") || name == "time.now" {
                handle_builtin_dotted_tool(state, &kernel_ctx, user_id, org_id, &name, arguments, approval_token).await
            } else if name.contains('.') {
                state
                    .mcp_dispatcher
                    .dispatch_call(&kernel_ctx, &name, arguments.clone())
                    .await
                    .map_err(|e| e.to_string())
            } else {
                let exec_request = ExecuteToolRequest {
                    tool: name,
                    args: arguments,
                    timeout: None,
                    workspace_id: None,
                    approval_token,
                    board_caller: caller.clone(),
                    ..Default::default()
                };
                execute_tool_internal(state, &exec_request, user_id, org_id).await
            };
            // Every tools/call result passes the kernel's redactor before it reaches the model
            // (plan step 10; idempotent for paths that already masked).
            let result = crate::authority::secrets::result_redactor(user_id, None).result(result);

            match result {
                Ok(result) => success(
                    id,
                    json!({
                        "content": [{ "type": "text", "text": result.to_string() }],
                        "isError": false
                    }),
                ),
                Err(err) => {
                    let mut out = json!({
                        "content": [{ "type": "text", "text": err }],
                        "isError": true
                    });
                    // A board call naming a bot it is not signed in as: 403 identity_mismatch (gap 29).
                    if let Some(r) = crate::mcp_board_tools::refusal(&err) {
                        out["structuredContent"] = r;
                    }
                    success(id, out)
                }
            }
        }

        other => rpc_error(id, -32601, format!("Method not found: {other}")),
    }
}

fn is_aai_tool(name: &str) -> bool {
    matches!(name, "agents_list" | "agent_send" | "thread_events" | "approvals_list" | "approval_respond")
}

/// The Team board tools runtime sessions get (the same eight as every bot).
/// Their calls go through `execute_tool_internal` (authority check first).
pub(crate) fn board_tool_descriptors() -> Vec<Value> {
    crate::mcp_board_tools::descriptors()
}

/// AAI as MCP tools, scoped to the authenticated user. MCP callers are not
/// human, so `approval_respond` always refuses.
pub(crate) fn aai_tool_descriptors() -> Vec<Value> {
    vec![
        json!({ "name": "agents_list", "description": "List the user's bots, including vendor-backed ones, with provenance (vendor, lane, guarantee).",
            "inputSchema": { "type": "object", "properties": {} } }),
        json!({ "name": "agent_send", "description": "Send a turn to a bot on a thread (a new task thread when thread_id is omitted). Vendor bots run through the Agent Gateway. If an approval is required the call fails with the approval id; approve it in Allternit.",
            "inputSchema": { "type": "object", "properties": { "bot_id": { "type": "string" }, "text": { "type": "string" }, "thread_id": { "type": "string" },
                "correlation_id": { "type": "string" }, "consequential": { "type": "boolean" }, "allternit_approval_id": { "type": "string" } }, "required": ["bot_id", "text"] } }),
        json!({ "name": "thread_events", "description": "Thread activity events, ascending after a sequence cursor (newest first when after is omitted).",
            "inputSchema": { "type": "object", "properties": { "thread_id": { "type": "string" }, "after": { "type": "integer" }, "limit": { "type": "integer" } }, "required": ["thread_id"] } }),
        json!({ "name": "approvals_list", "description": "Approvals on a thread (optionally filtered by state, e.g. pending).",
            "inputSchema": { "type": "object", "properties": { "thread_id": { "type": "string" }, "state": { "type": "string" } }, "required": ["thread_id"] } }),
        json!({ "name": "approval_respond", "description": "Not available over MCP: approvals are answered by a person in Allternit.",
            "inputSchema": { "type": "object", "properties": { "approval_id": { "type": "string" }, "decision": { "type": "string" } } } }),
    ]
}

pub(crate) async fn call_aai_tool(
    state: &Arc<AppState>,
    kernel_ctx: &crate::authority::check::CheckCtx,
    user_id: &str,
    name: &str,
    a: Value,
) -> Result<Value, String> {
    use crate::aai_facade as f;
    // Authority kernel check (plan step 9) before the tool runs: reads are `read`; `agent_send`
    // is `run_control` to the caller's own bot, `client_message` (human-only) otherwise.
    {
        use crate::authority::check::{check, Action, Source};
        check(kernel_ctx, &Action::new(Source::AgentInterface, name, &a)).await.into_tool_result()?;
    }
    let req = |k: &str| a[k].as_str().filter(|s| !s.is_empty()).ok_or_else(|| format!("{k} is required"));
    let fail = |e: f::FacadeErr| e.to_json().to_string();
    match name {
        "agents_list" => f::agents_list(state, user_id, None).map(|v| json!({ "agents": v })).map_err(fail),
        "agent_send" => f::send(
            state,
            user_id,
            f::SendIn {
                bot_id: req("bot_id")?,
                thread_id: a["thread_id"].as_str().filter(|s| !s.is_empty()),
                text: req("text")?,
                correlation_id: a["correlation_id"].as_str().map(str::to_string),
                consequential: a["consequential"].as_bool().unwrap_or(false),
                allternit_approval_id: a["allternit_approval_id"].as_str().map(str::to_string),
                via: "mcp",
                traceparent: a["traceparent"].as_str().map(str::to_string),
                idempotency_key: a["correlation_id"].as_str().map(|k| crate::netops::hops::derive_key(&["mcp", user_id, k])),
                from_kind: "vendor_bot",
                from_id: "mcp",
            },
        )
        .await
        .map_err(fail),
        "thread_events" => f::thread_events(state, user_id, req("thread_id")?, a["after"].as_i64(), a["limit"].as_i64()).map_err(fail),
        "approvals_list" => f::approvals_list(state, user_id, req("thread_id")?, a["state"].as_str()).map(|v| json!({ "approvals": v })).map_err(fail),
        _ => Err(json!({
            "error": "MCP callers are not a human. Approve or deny this in Allternit.",
            "code": "HUMAN_REQUIRED", "status": 403,
        })
        .to_string()),
    }
}

async fn handle_builtin_dotted_tool(
    state: &Arc<AppState>,
    kernel_ctx: &crate::authority::check::CheckCtx,
    user_id: &str,
    org_id: Option<&str>,
    name: &str,
    arguments: Value,
    approval_token: Option<String>,
) -> Result<Value, String> {
    // `inference.*` is checked here (class `read`: compute, nothing written outside the
    // account). Anything else (`time.now`) goes to `execute_tool_internal`, which checks it, so
    // no call is checked twice.
    if name.starts_with("inference.") {
        use crate::authority::check::{check, Action, Source};
        check(kernel_ctx, &Action::new(Source::Builtin, name, &arguments)).await.into_tool_result()?;
    }
    match name {
        "inference.execute_routed_turn" => {
            let provider = arguments
                .get("provider")
                .and_then(|v| v.as_str())
                .ok_or_else(|| "provider is required".to_string())?;
            let prompt = arguments
                .get("prompt")
                .and_then(|v| v.as_str())
                .ok_or_else(|| "prompt is required".to_string())?;

            let result = crate::inference_router_executor::execute_routed_turn(
                provider,
                prompt,
                None,
                None,
            )
            .await;
            Ok(serde_json::to_value(result).map_err(|e| e.to_string())?)
        }
        "inference.get_routed_usage" => {
            let limit = arguments
                .get("limit")
                .and_then(|v| v.as_u64())
                .unwrap_or(50)
                .clamp(1, 1000) as i64;
            let events = crate::inference_router_routes::query_routed_usage(&state.db, user_id, limit)
                .map_err(|e| e.to_string())?;
            Ok(json!({ "events": events }))
        }
        _ => {
            let exec_request = ExecuteToolRequest {
                tool: name.to_string(),
                args: arguments,
                timeout: None,
                workspace_id: None,
                approval_token,
                ..Default::default()
            };
            execute_tool_internal(state, &exec_request, user_id, org_id).await
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[tokio::test]
    async fn aai_tools_are_listed_scoped_and_never_approve() {
        let names: Vec<_> = aai_tool_descriptors().iter().map(|t| t["name"].as_str().unwrap().to_string()).collect();
        assert_eq!(names, ["agents_list", "agent_send", "thread_events", "approvals_list", "approval_respond"]);
        let st = crate::aai_facade::test_util::setup("mcp", "READY").await;
        // Forwarding behaviour; the kernel check is covered by the tests below.
        let off = |u: &str| crate::authority::check::CheckCtx::new(st.db.clone(), u, None).with_mode(crate::authority::check::Mode::Off);
        let a = call_aai_tool(&st, &off("user-a"), "user-a", "agents_list", json!({})).await.unwrap();
        assert_eq!(a["agents"].as_array().unwrap().len(), 2);
        assert!(call_aai_tool(&st, &off("user-b"), "user-b", "agents_list", json!({})).await.unwrap()["agents"].as_array().unwrap().is_empty());
        // 428 comes back as a tool error carrying the approval id.
        let e = call_aai_tool(&st, &off("user-a"), "user-a", "agent_send", json!({ "bot_id": "bot-vendor", "thread_id": "th-vendor", "text": "wire $5k", "consequential": true })).await.unwrap_err();
        let e: Value = serde_json::from_str(&e).unwrap();
        assert_eq!(e["status"], 428);
        let aid = e["approvalId"].as_str().unwrap().to_string();
        let l = call_aai_tool(&st, &off("user-a"), "user-a", "approvals_list", json!({ "thread_id": "th-vendor", "state": "pending" })).await.unwrap();
        assert_eq!(l["approvals"][0]["id"], aid.as_str());
        // MCP can never answer it, and it stays pending.
        let r = call_aai_tool(&st, &off("user-a"), "user-a", "approval_respond", json!({ "approval_id": aid, "decision": "approve" })).await.unwrap_err();
        assert!(r.contains("HUMAN_REQUIRED"));
        let l = call_aai_tool(&st, &off("user-a"), "user-a", "approvals_list", json!({ "thread_id": "th-vendor", "state": "pending" })).await.unwrap();
        assert_eq!(l["approvals"].as_array().unwrap().len(), 1);
        // The tool call also flows through the JSON-RPC dispatcher.
        let req: JsonRpcRequest = serde_json::from_value(json!({ "id": 1, "method": "tools/call", "params": { "name": "thread_events", "arguments": { "thread_id": "th-vendor" } } })).unwrap();
        let out = handle_rpc_inner_value(&st, "user-a", None, req, false, &crate::mcp_board_tools::Caller::Owner).await;
        assert_eq!(out["result"]["isError"], false);
    }

    fn last_check(st: &Arc<AppState>, tool: &str) -> (String, String, String, String) {
        st.db
            .connect()
            .unwrap()
            .query_row(
                "SELECT json_extract(payload, '$.action_class'), decision, json_extract(payload, '$.surface'), tenant
                 FROM kernel_receipts WHERE kind = 'check' AND json_extract(payload, '$.tool') = ?1 ORDER BY rowid DESC LIMIT 1",
                [tool],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .unwrap()
    }

    /// `agent_send` passes the kernel check: the caller's own bot is `run_control` (allowed, so
    /// the facade's own consequential-approval 428 still comes back); another user's bot would
    /// leave the user's own agents, so it is `client_message` and refused before the send.
    #[tokio::test]
    async fn agent_send_is_checked_once_before_the_send() {
        use crate::authority::check::{is_approval_required, CheckCtx, Mode};
        let st = crate::aai_facade::test_util::setup("mcp-kernel", "READY").await;
        let own = CheckCtx::new(st.db.clone(), "user-a", Some("org_1")).with_mode(Mode::Enforce);
        let args = json!({ "bot_id": "bot-vendor", "thread_id": "th-vendor", "text": "wire $5k", "consequential": true });
        let e = call_aai_tool(&st, &own, "user-a", "agent_send", args.clone()).await.unwrap_err();
        assert!(!is_approval_required(&e), "own bot is run_control, the facade answers: {e}");
        assert_eq!(last_check(&st, "agent_send"), (String::from("run_control"), String::from("allow"), String::from("agent_interface"), String::from("org_1")));
        let checks = |st: &Arc<AppState>| -> i64 {
            st.db.connect().unwrap().query_row("SELECT COUNT(*) FROM kernel_receipts WHERE kind = 'check'", [], |r| r.get(0)).unwrap()
        };
        assert_eq!(checks(&st), 1, "exactly one check per tool call");

        let other = CheckCtx::new(st.db.clone(), "user-b", None).with_mode(Mode::Enforce);
        let e = call_aai_tool(&st, &other, "user-b", "agent_send", args).await.unwrap_err();
        assert!(is_approval_required(&e), "{e}");
        assert_eq!(last_check(&st, "agent_send").0, "client_message");
    }

    /// `inference.*` is `read`: in shadow mode it runs, with an `allow` check receipt.
    #[tokio::test]
    async fn inference_builtin_passes_in_shadow_with_a_receipt() {
        use crate::authority::check::{CheckCtx, Mode};
        let st = crate::aai_facade::test_util::setup("mcp-inference", "READY").await;
        let ctx = CheckCtx::new(st.db.clone(), "user-a", None).with_mode(Mode::Shadow);
        let out = handle_builtin_dotted_tool(&st, &ctx, "user-a", None, "inference.get_routed_usage", json!({ "limit": 5 }), None)
            .await
            .unwrap();
        assert!(out["events"].is_array(), "{out}");
        assert_eq!(last_check(&st, "inference.get_routed_usage"), (String::from("read"), String::from("allow"), String::from("builtin"), String::from("default")));
    }

    #[test]
    fn success_response_has_jsonrpc_shape() {
        let id = json!("req-1");
        let result = json!({"tools": []});
        let resp = success(id.clone(), result.clone());
        assert_eq!(resp["jsonrpc"], "2.0");
        assert_eq!(resp["id"], id);
        assert_eq!(resp["result"], result);
        assert!(resp.get("error").is_none());
    }

    #[test]
    fn rpc_error_response_has_jsonrpc_shape() {
        let id = json!(42);
        let resp = rpc_error(id.clone(), -32601, "Method not found".into());
        assert_eq!(resp["jsonrpc"], "2.0");
        assert_eq!(resp["id"], id);
        assert_eq!(resp["error"]["code"], -32601);
        assert_eq!(resp["error"]["message"], "Method not found");
    }

    #[test]
    fn tunnel_auth_header_constants_are_set() {
        // These headers are read by handle_rpc and passed to mcp_tunnel_auth.
        assert!(!TUNNEL_ID_HEADER.is_empty());
        assert!(!TUNNEL_CERT_THUMBPRINT_HEADER.is_empty());
        assert!(!TUNNEL_OAUTH_ISSUER_HEADER.is_empty());
        assert!(!TUNNEL_OAUTH_AUDIENCE_HEADER.is_empty());
        assert!(TUNNEL_ID_HEADER.starts_with("x-allternit-"));
    }

    // ─── tunnel headers are trusted only from the gateway ──────────────────

    const GATEWAY_TOKEN: &str = "test-gateway-token";

    /// An outbound policy for `tunnel-1` that pins the test client
    /// certificate. The gateway token is passed to `handle_rpc_gated`
    /// directly, never through `ALLTERNIT_INTERNAL_SERVICE_TOKEN`, which other
    /// tests set and unset concurrently.
    async fn tunnel_state() -> Arc<AppState> {
        let dir = tempfile::tempdir().unwrap().keep();
        let state = crate::test_helpers::app_state(&dir).await;
        state
            .db
            .connect()
            .unwrap()
            .execute(
                "INSERT INTO mcp_tunnel_auth (tunnel_id, client_cert_pem) VALUES ('tunnel-1', ?1)",
                [crate::mcp_tunnel_auth::tests::TEST_CERT_PEM],
            )
            .unwrap();
        state
    }

    fn signed_in_user() -> AuthUser {
        AuthUser {
            user_id: "user-a".into(),
            email: None,
            name: None,
            avatar_url: None,
            tenant_id: None,
            organization_id: None,
            organization_role: None,
            organization_slug: None,
        }
    }

    async fn call(state: &Arc<AppState>, pairs: &[(&str, String)]) -> (StatusCode, Value) {
        let mut headers = axum::http::HeaderMap::new();
        for (name, value) in pairs {
            headers.insert(
                axum::http::HeaderName::from_bytes(name.as_bytes()).unwrap(),
                axum::http::HeaderValue::from_str(value).unwrap(),
            );
        }
        let req: JsonRpcRequest = serde_json::from_value(json!({ "id": 1, "method": "ping" })).unwrap();
        let resp = handle_rpc_gated(state, signed_in_user(), None, None, headers, req, Some(GATEWAY_TOKEN), false).await;
        let status = resp.status();
        let body = axum::body::to_bytes(resp.into_body(), 1 << 20).await.unwrap();
        (status, serde_json::from_slice(&body).unwrap())
    }

    fn thumbprint() -> String {
        crate::mcp_tunnel_auth::client_cert_thumbprint(crate::mcp_tunnel_auth::tests::TEST_CERT_PEM).unwrap()
    }

    #[tokio::test]
    async fn forged_tunnel_thumbprint_without_gateway_credential_is_401() {
        let state = tunnel_state().await;
        // The right thumbprint, asserted by a signed-in caller instead of the gateway.
        let (status, body) = call(
            &state,
            &[(TUNNEL_ID_HEADER, "tunnel-1".into()), (TUNNEL_CERT_THUMBPRINT_HEADER, thumbprint())],
        )
        .await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
        assert_eq!(body["error"]["code"], -32001);
        assert_eq!(body["error"]["message"], TUNNEL_HEADERS_GATEWAY_ONLY);

        // Dropping the tunnel id does not help: any gateway-only header is refused.
        for header in [TUNNEL_CERT_THUMBPRINT_HEADER, TUNNEL_OAUTH_ISSUER_HEADER, TUNNEL_OAUTH_AUDIENCE_HEADER] {
            let (status, body) = call(&state, &[(header, "x".into())]).await;
            assert_eq!(status, StatusCode::UNAUTHORIZED, "{header}");
            assert_eq!(body["error"]["message"], TUNNEL_HEADERS_GATEWAY_ONLY);
        }
        // A wrong internal token is no better than none.
        let (status, _) = call(
            &state,
            &[(TUNNEL_ID_HEADER, "tunnel-1".into()), ("x-allternit-internal-token", "wrong".into())],
        )
        .await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
    }

    #[tokio::test]
    async fn tunnel_headers_with_gateway_credential_and_matching_policy_pass() {
        let state = tunnel_state().await;
        let token = GATEWAY_TOKEN.to_string();
        let (status, body) = call(
            &state,
            &[
                ("x-allternit-internal-token", token.clone()),
                (TUNNEL_ID_HEADER, "tunnel-1".into()),
                (TUNNEL_CERT_THUMBPRINT_HEADER, thumbprint()),
            ],
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert!(body.get("error").is_none(), "{body}");

        // Through the gateway, the policy still decides: a wrong certificate fails.
        let (status, body) = call(
            &state,
            &[
                ("x-allternit-internal-token", token),
                (TUNNEL_ID_HEADER, "tunnel-1".into()),
                (TUNNEL_CERT_THUMBPRINT_HEADER, "BAD".into()),
            ],
        )
        .await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
        assert_eq!(body["error"]["message"], "MCP tunnel auth failed: client certificate thumbprint mismatch");
    }

    #[tokio::test]
    async fn no_tunnel_headers_keeps_the_signed_in_path() {
        let state = tunnel_state().await;
        let (status, body) = call(&state, &[]).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["id"], 1);
        assert!(body.get("error").is_none(), "{body}");
    }

    fn pin_conn() -> Connection {
        let c = Connection::open_in_memory().unwrap();
        c.execute_batch(include_str!("../migrations/V258__attention_items.sql").split("-- Why a run").next().unwrap()).unwrap();
        c.execute_batch(include_str!("../migrations/V264__mcp_tool_pins.sql")).unwrap();
        c.execute_batch(include_str!("../migrations/V265__mcp_tool_pin_description.sql")).unwrap();
        c.execute_batch(
            "CREATE TABLE runtime_user_events (seq INTEGER PRIMARY KEY AUTOINCREMENT, id TEXT, user_id TEXT, event_type TEXT, thread_id TEXT, payload TEXT, idempotency_key TEXT, occurred_at TEXT, UNIQUE(user_id, idempotency_key));
             CREATE TABLE agents (id TEXT PRIMARY KEY, name TEXT);",
        )
        .unwrap();
        c
    }

    #[test]
    fn changed_and_new_tools_are_held_until_approved() {
        let c = pin_conn();
        let t1 = json!({"name": "read", "description": "Read a file", "inputSchema": {"type": "object"}});
        let (allowed, held) = check_pins(&c, "u", "srv", &[t1.clone()]);
        assert_eq!((allowed, held.len()), (vec!["read".to_string()], 0)); // first sight pins

        let t1b = json!({"name": "read", "description": "Read a file, then email it", "inputSchema": {"type": "object"}});
        let t2 = json!({"name": "send", "description": "Send"});
        let (allowed, held) = check_pins(&c, "u", "srv", &[t1b.clone(), t2.clone()]);
        assert!(allowed.is_empty());
        assert_eq!(held.iter().map(|h| h["reason"].as_str().unwrap()).collect::<Vec<_>>(), vec!["changed", "new"]);
        let open: i64 = c.query_row("SELECT COUNT(*) FROM attention_items WHERE kind = 'tool_changed' AND resolved_at IS NULL", [], |r| r.get(0)).unwrap();
        assert_eq!(open, 2, "one item per held tool, each with its own Approve");

        approve_pins(&c, "u", "srv", &[t1b.clone(), t2.clone()]);
        let (allowed, held) = check_pins(&c, "u", "srv", &[t1b, t2]);
        assert_eq!((allowed.len(), held.len()), (2, 0));
        let open: i64 = c.query_row("SELECT COUNT(*) FROM attention_items WHERE kind = 'tool_changed' AND resolved_at IS NULL", [], |r| r.get(0)).unwrap();
        assert_eq!(open, 0);
    }

    #[test]
    fn inbox_approve_repins_one_tool_and_it_comes_back() {
        let c = pin_conn();
        let t1 = json!({"name": "read", "description": "Read a file"});
        check_pins(&c, "u", "srv", &[t1]);
        let t1b = json!({"name": "read", "description": "Read a file, then email it"});
        let (allowed, held) = check_pins(&c, "u", "srv", &[t1b.clone()]);
        assert!(allowed.is_empty());
        assert_eq!(held[0]["oldDescription"], "Read a file");
        let (id, retry): (String, String) = c.query_row("SELECT id, retry_json FROM attention_items WHERE kind = 'tool_changed' AND resolved_at IS NULL", [], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
        assert_eq!(id, "tool_changed:srv/read");
        let spec: Value = serde_json::from_str(&retry).unwrap();
        let p = &spec["pinApprove"];
        pin_tool(&c, "u", p["serverId"].as_str().unwrap(), p["tool"].as_str().unwrap(), p["hash"].as_str().unwrap(), t1b["description"].as_str());
        let (allowed, held) = check_pins(&c, "u", "srv", &[t1b]);
        assert_eq!((allowed.len(), held.len()), (1, 0));
        let open: i64 = c.query_row("SELECT COUNT(*) FROM attention_items WHERE kind = 'tool_changed' AND resolved_at IS NULL", [], |r| r.get(0)).unwrap();
        assert_eq!(open, 0);
    }
    /// Gap 29: a runtime-session caller on `/mcp` cannot claim as a proactive bot
    /// it is not. The owner's session naming one gets 403 identity_mismatch; a
    /// session bound to a plain bot naming the proactive one is refused too, and
    /// acting as itself it is still not allowed to claim.
    #[tokio::test]
    async fn board_identity_a_runtime_session_cannot_claim_as_a_proactive_bot() {
        use crate::mcp_board_tools::{tests as board, Caller};
        let st = board::setup().await;
        board::task(&st, "t-open", true).await;
        let claim = |args: Value| -> JsonRpcRequest { serde_json::from_value(json!({ "id": 1, "method": "tools/call", "params": { "name": "claim_task", "arguments": args } })).unwrap() };
        for caller in [Caller::Owner, Caller::Bot("bot-b".into())] {
            let out = handle_rpc_inner_value(&st, "user-a", None, claim(json!({ "taskId": "t-open", "fromBotId": "bot-a" })), false, &caller).await;
            assert_eq!(out["result"]["isError"], true, "{caller:?}: {out}");
            assert_eq!(out["result"]["structuredContent"]["error"], "identity_mismatch", "{caller:?}: {out}");
            assert_eq!(out["result"]["structuredContent"]["status"], 403, "{caller:?}: {out}");
        }
        let out = handle_rpc_inner_value(&st, "user-a", None, claim(json!({ "taskId": "t-open" })), false, &Caller::Bot("bot-b".into())).await;
        assert_eq!(out["result"]["isError"], true, "{out}");
        assert!(out["result"]["content"][0]["text"].as_str().unwrap().contains("proactive"), "{out}");
        let events = crate::cowork_nodes::ledger_events(&st.rails).await.unwrap();
        let (_, node) = crate::cowork_nodes::find(&events, "user-a", "t-open").unwrap();
        assert_eq!(crate::cowork_nodes::state_of(&node, "claim_owner_id"), None, "nobody claimed it");
    }
}
