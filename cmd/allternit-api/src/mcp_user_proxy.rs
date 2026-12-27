//! Per-user MCP proxy: `POST /mcp/user-proxy`.
//!
//! Chat tools execute in gizzi-code, which knows nothing about a user's
//! `mcp_connectors` — and must not: their OAuth tokens stay in allternit-api.
//! For each chat turn the bridge mints a short-lived proxy token bound to
//! `{user_id, session_id}` and registers this endpoint as the turn's single MCP
//! server. The proxy is a streamable-HTTP MCP server whose tools are the union
//! of the user's enabled connectors' tools, namespaced `<connector>__<tool>`;
//! `tools/call` is routed to the owning connector with its stored credentials.
//!
//! Permission gate: an installed MCP App has a permission mode (`mcp_app_installs`,
//! `always_ask` | `ask_before_changes` | `ask_before_important_changes`; default
//! `ask_before_changes`), the same rules the web host applies to View-initiated
//! calls. `tools/list` marks each tool that needs the user's confirmation under its
//! connector's mode with `_meta["allternit/requiresConfirmation"] = true`, and
//! `tools/call` refuses such a tool (`confirmation_required`) unless the request
//! carries `params._meta["allternit/approved"] = true`. gizzi sets that flag only
//! after the user approved that call through its permission flow. The flag is
//! sufficient proof because the proxy token that authorises the request is
//! HMAC-bound to {user, session}, is held only in the gizzi process's memory for
//! the turn (never in the model's context, env or stored messages), and the flag
//! lives in JSON-RPC `_meta` — a channel the model does not write; it only
//! supplies `arguments`. The flag is never forwarded to the connector.
//!
//! Team map (`team_rules.rs`) runs first, before the install mode: a bot whose
//! owner set levels needs a live grant on the connector (`browser` = read-only
//! tools only), and an approval rule that matches the call routes it to its
//! approver. When that approver is someone else, the call is refused with
//! `owner_approval_required {rule_id, rule_text, approver, approval_id}` and a
//! routed `cowork_approvals` row is opened; it runs only when
//! `_meta["allternit/approvalId"]` names a row the approver approved for the
//! same tool and arguments (`allternit/approved` alone never counts). The actor
//! is the token's user, or the bot the token names (`isb`/`bot`, set by the
//! server when it starts the turn); a token minted before those claims existed
//! falls back to the session's `isBot` tag. Edge callers act as the owner.
//!
//! The proxy token is an HMAC-signed `{uid, sid, exp, isb, bot?}` — never the
//! user's Clerk token — and is honoured only together with a matching
//! `X-Allternit-Session` header. Connector credentials, the proxy token and tool arguments are never
//! logged.

use axum::{
    extract::State,
    http::{HeaderMap, HeaderValue, StatusCode},
    response::{
        sse::{Event, Sse},
        IntoResponse, Response,
    },
    routing::post,
    Json, Router,
};
use base64::Engine;
use hmac::{Hmac, Mac};
use mcp_client::{ElicitContext, McpClient, ServerRequestHandler, ToolOutcome};
use mcp_protocol::tasks::{self as tasks_ext, ElicitRequest, ElicitResult};
use serde_json::{json, Value};
use sha2::Sha256;
use std::collections::HashMap;
use std::convert::Infallible;
use std::sync::{Arc, Mutex, OnceLock};
use tokio::sync::{mpsc, oneshot};
use std::time::{Duration, Instant};
use tracing::{info, warn};

use crate::mcp_apps::{
    allow_private_hosts, close_session, list_all_tools, load_user_connectors, normalize_name, open_session,
    tool_visible_to_model, ui_resource_uri, upstream_error, AppsError, Connector,
};
use crate::AppState;

/// The key gizzi registers the proxy under; it is also what `mcp_app` emission
/// recognises as "this tool name is namespaced".
pub const PROXY_SERVER_NAME: &str = "allternit-connectors";
/// Header gizzi sends with the session the token was minted for.
/// `_meta` key carrying `{id, name}` of the connector a proxied tool belongs to.
pub const CONNECTOR_META_KEY: &str = "allternit/connector";
/// `_meta` key on a listed tool: the user must approve each call under the install's mode.
pub const REQUIRES_CONFIRMATION_META_KEY: &str = "allternit/requiresConfirmation";
/// `_meta` key on a `tools/call` request: the user approved this call.
pub const APPROVED_META_KEY: &str = "allternit/approved";
pub const SESSION_HEADER: &str = "x-allternit-session";
/// Upper bound on a proxy token's life (the task's ≤ 15 minutes).
pub const TOKEN_TTL_SECS: i64 = 15 * 60;
const PER_CONNECTOR_TIMEOUT: Duration = Duration::from_secs(25);
/// The edge relay's whole call must finish inside cloud-api's 25 s budget, so one
/// slow connector is dropped from an outside app's list sooner.
const EDGE_PER_CONNECTOR_TIMEOUT: Duration = Duration::from_secs(20);

pub fn mcp_user_proxy_router() -> Router<Arc<AppState>> {
    Router::new().route("/mcp/user-proxy", post(proxy_post).delete(proxy_delete))
}

// ─── Proxy token ─────────────────────────────────────────────────────────────

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProxyClaims {
    pub user_id: String,
    pub session_id: String,
    pub expires_at: i64,
    /// Who acts on this turn, as the server decided when it minted the token.
    pub actor: TokenActor,
}

/// The token's actor claims: `isb` (is the caller a bot) and `bot` (the acting
/// bot's `agents.id`, when `isb` is true). Only the server writes them, from
/// the bot the turn runs as; the team rule gate reads them before anything a
/// client can edit (session metadata, `agent_id`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TokenActor {
    /// No `isb` claim: minted before the claim existed. The gate falls back to
    /// the session's bot tag so live sessions keep working until the token expires.
    Unstated,
    /// `isb: false`: the person acting as themself.
    Person,
    /// `isb: true, bot: <agents.id>`.
    Bot(String),
}

impl TokenActor {
    pub fn from_bot(bot_id: Option<&str>) -> Self {
        match bot_id.filter(|b| !b.is_empty()) {
            Some(b) => TokenActor::Bot(b.to_string()),
            None => TokenActor::Person,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TokenError {
    Malformed,
    BadSignature,
    Expired,
    WrongSession,
}

fn proxy_secret() -> &'static [u8; 32] {
    static SECRET: OnceLock<[u8; 32]> = OnceLock::new();
    SECRET.get_or_init(|| {
        use sha2::Digest;
        // Explicit secret for multi-instance deployments; otherwise a per-process
        // random one — tokens live minutes and are minted and checked by the
        // same process.
        let seed = std::env::var("ALLTERNIT_MCP_PROXY_SECRET")
            .ok()
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| format!("{}{}", uuid::Uuid::new_v4(), uuid::Uuid::new_v4()));
        let mut out = [0u8; 32];
        out.copy_from_slice(&Sha256::digest(seed.as_bytes()));
        out
    })
}

fn b64() -> base64::engine::GeneralPurpose {
    base64::engine::general_purpose::URL_SAFE_NO_PAD
}

fn sign(payload: &str) -> Hmac<Sha256> {
    let mut mac = Hmac::<Sha256>::new_from_slice(proxy_secret()).expect("hmac accepts any key length");
    mac.update(payload.as_bytes());
    mac
}

fn mint_at(user_id: &str, session_id: &str, actor: &TokenActor, now: i64) -> String {
    let mut claims = json!({ "uid": user_id, "sid": session_id, "exp": now + TOKEN_TTL_SECS });
    match actor {
        TokenActor::Unstated => {}
        TokenActor::Person => claims["isb"] = json!(false),
        TokenActor::Bot(bot) => {
            claims["isb"] = json!(true);
            claims["bot"] = json!(bot);
        }
    }
    let payload = b64().encode(claims.to_string());
    let tag = b64().encode(sign(&payload).finalize().into_bytes());
    format!("v1.{payload}.{tag}")
}

/// A proxy token for `user_id` in chat session `session_id`, acting as
/// `bot_id` (the server-checked bot the turn runs as) or as the person when
/// `None`. Valid for 15 minutes.
pub fn mint_proxy_token(user_id: &str, session_id: &str, bot_id: Option<&str>) -> String {
    mint_at(user_id, session_id, &TokenActor::from_bot(bot_id), chrono::Utc::now().timestamp())
}

fn verify_at(token: &str, session_id: &str, now: i64) -> Result<ProxyClaims, TokenError> {
    let mut parts = token.split('.');
    let (Some("v1"), Some(payload), Some(tag), None) = (parts.next(), parts.next(), parts.next(), parts.next()) else {
        return Err(TokenError::Malformed);
    };
    let tag = b64().decode(tag).map_err(|_| TokenError::Malformed)?;
    // `verify_slice` compares in constant time.
    sign(payload).verify_slice(&tag).map_err(|_| TokenError::BadSignature)?;
    let claims: Value = serde_json::from_slice(&b64().decode(payload).map_err(|_| TokenError::Malformed)?)
        .map_err(|_| TokenError::Malformed)?;
    let (Some(uid), Some(sid), Some(exp)) = (
        claims["uid"].as_str(),
        claims["sid"].as_str(),
        claims["exp"].as_i64(),
    ) else {
        return Err(TokenError::Malformed);
    };
    if now >= exp || exp - now > TOKEN_TTL_SECS {
        return Err(TokenError::Expired);
    }
    if sid != session_id {
        return Err(TokenError::WrongSession);
    }
    let actor = match claims.get("isb") {
        None => TokenActor::Unstated,
        Some(Value::Bool(false)) => TokenActor::Person,
        Some(Value::Bool(true)) => match claims["bot"].as_str().filter(|b| !b.is_empty()) {
            Some(bot) => TokenActor::Bot(bot.into()),
            None => return Err(TokenError::Malformed),
        },
        Some(_) => return Err(TokenError::Malformed),
    };
    Ok(ProxyClaims { user_id: uid.into(), session_id: sid.into(), expires_at: exp, actor })
}

/// Check `token` for use in `session_id`.
pub fn verify_proxy_token(token: &str, session_id: &str) -> Result<ProxyClaims, TokenError> {
    verify_at(token, session_id, chrono::Utc::now().timestamp())
}

// ─── Namespacing ─────────────────────────────────────────────────────────────

/// A connector's namespace: its `name_id` normalised, with no `__` inside and
/// no leading/trailing `_`, so `split_namespaced` always cuts at the right `__`.
fn base_prefix(name_id: &str) -> String {
    let mut out = String::new();
    for c in normalize_name(name_id).chars() {
        if c == '_' && out.ends_with('_') {
            continue;
        }
        out.push(c);
    }
    let trimmed = out.trim_matches('_');
    if trimmed.is_empty() { "connector".into() } else { trimmed.into() }
}

/// One unique prefix per connector, in the connectors' own order (colliding
/// names get `_2`, `_3`, …).
pub(crate) fn connector_prefixes(connectors: &[Connector]) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    connectors
        .iter()
        .map(|c| {
            let base = base_prefix(&c.name_id);
            let mut candidate = base.clone();
            let mut n = 2;
            while !seen.insert(candidate.clone()) {
                candidate = format!("{base}_{n}");
                n += 1;
            }
            candidate
        })
        .collect()
}

pub(crate) fn namespaced(prefix: &str, tool: &str) -> String {
    format!("{prefix}__{tool}")
}

/// `<prefix>__<tool>` → `(prefix, tool)`.
pub(crate) fn split_namespaced(name: &str) -> Option<(&str, &str)> {
    let (prefix, tool) = name.split_once("__")?;
    (!prefix.is_empty() && !tool.is_empty()).then_some((prefix, tool))
}

/// The connector and original tool name a namespaced tool refers to.
pub(crate) fn resolve_namespaced<'a>(connectors: &'a [Connector], name: &'a str) -> Option<(&'a Connector, &'a str)> {
    let (prefix, tool) = split_namespaced(name)?;
    let prefixes = connector_prefixes(connectors);
    let index = prefixes.iter().position(|p| p == prefix)?;
    Some((&connectors[index], tool))
}

// ─── Registration with gizzi ─────────────────────────────────────────────────

/// Where gizzi reaches the proxy. `ALLTERNIT_MCP_PROXY_URL` for deployments where
/// gizzi is not on the same host as this API.
fn proxy_url() -> String {
    std::env::var("ALLTERNIT_MCP_PROXY_URL")
        .ok()
        .filter(|u| !u.is_empty())
        .unwrap_or_else(|| {
            let port = crate::APP_CONFIG.get().map(|c| c.api_port()).unwrap_or(8013);
            format!("http://127.0.0.1:{port}/mcp/user-proxy")
        })
}

/// The `mcpProxy` prompt field for one gizzi turn, or `None` when the user has
/// no enabled connector (nothing to proxy, so no token is minted). Gizzi holds
/// it in memory for that turn only.
///
/// `bot_id` is the bot this turn runs as (the agent-chat bridge's bot marker,
/// the same one gizzi gets as `bot`). It goes into the token's `isb`/`bot`
/// claims only when it is one of `user_id`'s own agents; any other id (a
/// session tag naming someone else's bot) mints a person token, so the
/// person's own rules apply.
pub async fn proxy_registration(
    state: &Arc<AppState>,
    user_id: &str,
    session_id: &str,
    bot_id: Option<&str>,
) -> Option<Value> {
    let db = state.db.clone();
    let uid = user_id.to_string();
    let bot = bot_id.filter(|b| !b.is_empty()).map(str::to_string);
    let (has_connectors, own_bot) = tokio::task::spawn_blocking(move || -> rusqlite::Result<(bool, Option<String>)> {
        let conn = db.connect()?;
        let has: bool = conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM mcp_connectors WHERE user_id = ?1 AND enabled = 1)",
            rusqlite::params![uid],
            |r| r.get(0),
        )?;
        if !has {
            return Ok((false, None));
        }
        let own_bot = match bot {
            Some(bot) => {
                let owned: bool = conn.query_row(
                    "SELECT EXISTS(SELECT 1 FROM agents WHERE id = ?1 AND user_id = ?2)",
                    rusqlite::params![bot, uid],
                    |r| r.get(0),
                )?;
                if !owned {
                    warn!("mcp user proxy: turn's bot is not the user's own agent; token acts as the person");
                }
                owned.then_some(bot)
            }
            None => None,
        };
        Ok((true, own_bot))
    })
    .await
    .ok()?
    .unwrap_or((false, None));
    has_connectors.then(|| {
        json!({
            "server": PROXY_SERVER_NAME,
            "url": proxy_url(),
            "sessionId": session_id,
            "token": mint_proxy_token(user_id, session_id, own_bot.as_deref()),
        })
    })
}

// ─── JSON-RPC plumbing ───────────────────────────────────────────────────────

fn rpc_result(id: &Value, result: Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "result": result })
}

fn rpc_error(id: &Value, code: i64, message: &str, data: Option<Value>) -> Value {
    let mut error = json!({ "code": code, "message": message });
    if let Some(data) = data {
        error["data"] = data;
    }
    json!({ "jsonrpc": "2.0", "id": id, "error": error })
}

fn rpc_from_apps_error(id: &Value, e: &AppsError) -> Value {
    rpc_error(id, -32001, e.code, Some(json!({ "code": e.code, "message": e.message })))
}

fn unauthorized_response(reason: &str) -> Response {
    (
        StatusCode::UNAUTHORIZED,
        [(axum::http::header::WWW_AUTHENTICATE, HeaderValue::from_static("Bearer"))],
        Json(json!({ "error": reason })),
    )
        .into_response()
}

fn bearer_of(headers: &HeaderMap) -> Option<&str> {
    headers
        .get(axum::http::header::AUTHORIZATION)?
        .to_str()
        .ok()?
        .strip_prefix("Bearer ")
        .filter(|t| !t.is_empty())
}

fn claims_from(headers: &HeaderMap) -> Result<ProxyClaims, Response> {
    let token = bearer_of(headers).ok_or_else(|| unauthorized_response("missing proxy token"))?;
    let session = headers
        .get(SESSION_HEADER)
        .and_then(|v| v.to_str().ok())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| unauthorized_response("missing session"))?;
    verify_proxy_token(token, session).map_err(|e| {
        warn!(error = ?e, "mcp user proxy: token rejected");
        unauthorized_response("invalid proxy token")
    })
}

async fn proxy_delete(headers: HeaderMap) -> Response {
    // Stateless server: there is no session to end, but a valid caller is told so.
    match claims_from(&headers) {
        Ok(_) => StatusCode::OK.into_response(),
        Err(r) => r,
    }
}

async fn proxy_post(State(state): State<Arc<AppState>>, headers: HeaderMap, Json(body): Json<Value>) -> Response {
    let claims = match claims_from(&headers) {
        Ok(c) => c,
        Err(r) => return r,
    };
    // gizzi answering a server-to-client request we sent on a call's stream
    // (`elicitation/create`): a JSON-RPC response, not a request.
    if body.get("method").is_none() && body.get("id").is_some() && (body.get("result").is_some() || body.get("error").is_some()) {
        resolve_server_response(&claims.user_id, &body);
        return StatusCode::ACCEPTED.into_response();
    }
    let method = body["method"].as_str().unwrap_or_default();
    if method == "tools/call" && caller_accepts_elicitation(&body) && accepts_event_stream(&headers) {
        return call_with_elicitation(state, claims, body);
    }
    match handle_rpc(&state, &claims, &body, allow_private_hosts()).await {
        Some(payload) => crate::mcp_server_routes::rpc_response(method, &body["params"], payload),
        // Notification (e.g. notifications/initialized): acknowledged, nothing to do.
        None => StatusCode::ACCEPTED.into_response(),
    }
}

/// Who is asking. A chat turn (HMAC proxy token bound to `{user, session}`) can carry
/// gizzi's per-call approval; an outside AI app relayed by the MCP edge never can.
#[derive(Debug, Clone, Copy)]
pub(crate) enum RpcCaller<'a> {
    /// `actor` is the token's `isb`/`bot` claims (the acting bot).
    Turn { session_id: &'a str, actor: &'a TokenActor },
    Edge,
}

/// One JSON-RPC message from an authenticated caller. `None` for notifications.
async fn handle_rpc(state: &Arc<AppState>, claims: &ProxyClaims, body: &Value, allow_private: bool) -> Option<Value> {
    let caller = RpcCaller::Turn { session_id: &claims.session_id, actor: &claims.actor };
    dispatch_rpc(state, &claims.user_id, caller, body, allow_private).await
}

/// The connector union for `user_id`: the same tools for a chat turn and for the
/// MCP edge (`/webhooks/mcp-edge/connectors`). Only a turn's approval flag counts;
/// an edge call to a tool that needs confirmation is refused in plain words.
pub(crate) async fn dispatch_rpc(
    state: &Arc<AppState>,
    user_id: &str,
    caller: RpcCaller<'_>,
    body: &Value,
    allow_private: bool,
) -> Option<Value> {
    dispatch_rpc_with(state, user_id, caller, body, allow_private, None).await
}

/// [`dispatch_rpc`] plus the stream a chat turn's elicitations travel on (see
/// [`ElicitBridge`]). `None` = decline every upstream elicitation.
pub(crate) async fn dispatch_rpc_with(
    state: &Arc<AppState>,
    user_id: &str,
    caller: RpcCaller<'_>,
    body: &Value,
    allow_private: bool,
    elicit: Option<ElicitBridge>,
) -> Option<Value> {
    let id = body.get("id").cloned()?;
    let method = body.get("method").and_then(|m| m.as_str()).unwrap_or("");
    let params = body.get("params").cloned().unwrap_or(Value::Null);
    let started = Instant::now();
    let era = mcp_protocol::Era::of(method, &params, None);
    let spec = server_spec_for(&era);
    if let Some(done) = mcp_protocol::preflight(&spec, &era, &id, method) {
        return Some(done);
    }

    let (payload, tool, outcome) = match method {
        "tools/list" => {
            let connectors = load_user_connectors(state, user_id, allow_private).await;
            let modes = load_install_modes(state, user_id).await;
            let budget = match caller {
                RpcCaller::Turn { .. } => PER_CONNECTOR_TIMEOUT,
                RpcCaller::Edge => EDGE_PER_CONNECTOR_TIMEOUT,
            };
            // A bot with a seat cap needs its owner's OK for every write, so the runtime has to ask.
            let capped = match caller {
                RpcCaller::Turn { session_id, actor } => {
                    acting_bot(state, actor, session_id).await.is_some_and(|bot| crate::seat_caps::effective_of(&state.db, &bot).is_some())
                }
                RpcCaller::Edge => false,
            };
            let mut listed = list_tools(state, user_id, &connectors, &modes, budget, allow_private, capped).await;
            // Skills from the user's servers and apps (mcp_skills): chat turns only, from memory.
            if let RpcCaller::Turn { .. } = caller {
                if let (Some(tool), Some(tools)) = (crate::mcp_skills::turn_tool(state, user_id, allow_private), listed["tools"].as_array_mut()) {
                    tools.push(tool);
                }
            }
            (rpc_result(&id, listed), None, "ok")
        }
        // `load_skill` (mcp_skills): a read of the caller's own catalog, so no approval
        // prompt and no team gate (no connector tool runs). An edge caller falls through
        // to the namespaced lookup below, which has no such tool.
        "tools/call"
            if matches!(caller, RpcCaller::Turn { .. })
                && params.get("name").and_then(|n| n.as_str()) == Some(crate::mcp_skills::LOAD_SKILL_TOOL) =>
        {
            let result = crate::mcp_skills::load_skill_call(state, user_id, &params["arguments"], allow_private).await;
            let outcome = if result["isError"] == json!(true) { "error" } else { "ok" };
            (rpc_result(&id, result), Some(crate::mcp_skills::LOAD_SKILL_TOOL.to_string()), outcome)
        }
        "tools/call" => {
            let name = params.get("name").and_then(|n| n.as_str()).unwrap_or("").to_string();
            let arguments = match params.get("arguments") {
                None | Some(Value::Null) => json!({}),
                Some(v @ Value::Object(_)) => v.clone(),
                Some(_) => return Some(rpc_error(&id, -32602, "arguments must be an object", None)),
            };
            let edge = matches!(caller, RpcCaller::Edge);
            let gate = if edge {
                Gate::Edge
            } else {
                Gate::Turn { approved: params["_meta"][APPROVED_META_KEY] == json!(true) }
            };
            let connectors = load_user_connectors(state, user_id, allow_private).await;
            let modes = load_install_modes(state, user_id).await;
            // Tasks and elicitation are chat-turn features: an edge caller keeps today's
            // behavior (every call completes before it answers).
            let opts = match caller {
                RpcCaller::Turn { .. } => CallOptions {
                    tasks: era.client_capabilities(&params).is_some_and(tasks_ext::client_declares_tasks),
                    elicit,
                    handed_over: None,
                },
                RpcCaller::Edge => CallOptions::default(),
            };
            // Team rule gate (team_rules.rs): who acts, and the approvals this call carries.
            let team = TeamCall {
                user_id: user_id.to_string(),
                bot_id: match caller {
                    RpcCaller::Turn { session_id, actor } => acting_bot(state, actor, session_id).await,
                    RpcCaller::Edge => None,
                },
                approval_ids: crate::team_rules::approval_ids_from_meta(&params["_meta"]),
                job_id: crate::team_rules::job_id_from_meta(&params["_meta"]),
            };
            let result = call_tool(state, &connectors, &modes, &name, arguments, gate, allow_private, opts, team).await;
            let outcome = if result.is_ok() { "ok" } else { "error" };
            let payload = match result {
                Ok(v) => rpc_result(&id, v),
                // A held call with a body of its own (`owner_approval_required`).
                Err(CallError { err, data: Some(data) }) => rpc_error(&id, -32001, &err.message, Some(data)),
                // Outside apps show `error.message`: the plain reason, not the bare code.
                Err(CallError { err: e, .. }) if edge && e.code == "confirmation_required" => {
                    rpc_error(&id, -32001, &e.message, Some(json!({ "code": e.code, "message": e.message })))
                }
                Err(CallError { err: e, .. }) => rpc_from_apps_error(&id, &e),
            };
            (payload, Some(name), outcome)
        }
        // Task passthrough (D28: the proxy keeps no task state; the outside server does).
        // `tasks/result` exists only in the 2025-11-25 tasks: the upstream client refuses it
        // for any other negotiated version.
        "tasks/get" | "tasks/update" | "tasks/cancel" | "tasks/result"
            if matches!(caller, RpcCaller::Turn { .. }) && (method != "tasks/result" || !era.is_modern()) =>
        {
            let connectors = load_user_connectors(state, user_id, allow_private).await;
            let result = task_passthrough(state, &connectors, method, &params, allow_private).await;
            let outcome = if result.is_ok() { "ok" } else { "error" };
            let payload = match result {
                Ok(v) => rpc_result(&id, v),
                Err(e) => rpc_from_apps_error(&id, &e),
            };
            (payload, None, outcome)
        }
        "resources/read" => {
            let uri = params.get("uri").and_then(|u| u.as_str()).unwrap_or("").to_string();
            let connectors = load_user_connectors(state, user_id, allow_private).await;
            let result = read_ui_resource(state, &connectors, &uri, allow_private).await;
            let outcome = if result.is_ok() { "ok" } else { "error" };
            let payload = match result {
                Ok(v) => rpc_result(&id, v),
                Err(e) => rpc_from_apps_error(&id, &e),
            };
            (payload, None, outcome)
        }
        other => (rpc_error(&id, -32601, &format!("method '{other}' not found"), None), None, "unsupported"),
    };

    let (via, session_id) = match caller {
        RpcCaller::Turn { session_id, .. } => ("turn", session_id),
        RpcCaller::Edge => ("edge", ""),
    };
    info!(
        user_id = %user_id,
        session_id = %session_id,
        via,
        method,
        tool = tool.as_deref().unwrap_or(""),
        outcome,
        elapsed_ms = started.elapsed().as_millis() as u64,
        "mcp user proxy call"
    );
    Some(mcp_protocol::finish(&spec, &era, method, payload))
}

/// Versions, `initialize` and `server/discover` come from `mcp-protocol`.
fn server_spec() -> mcp_protocol::ServerSpec {
    mcp_protocol::ServerSpec {
        name: PROXY_SERVER_NAME,
        version: "1",
        capabilities: json!({ "tools": { "listChanged": false }, "resources": {} }),
        instructions: None,
    }
}

/// The proxy's capabilities for this caller's era. The tasks extension is offered only where
/// the protocol has it: the stateless era, and the 2025-11-25 revision that introduced
/// `extensions`. (Elicitation is a client capability, so there is nothing to advertise: the
/// proxy sends `elicitation/create` only to a caller that declared it, see
/// [`caller_accepts_elicitation`].)
fn server_spec_for(era: &mcp_protocol::Era) -> mcp_protocol::ServerSpec {
    let mut spec = server_spec();
    let has_tasks = match era {
        mcp_protocol::Era::Modern { .. } => true,
        mcp_protocol::Era::Legacy { version } => version.as_deref().is_some_and(|v| v >= "2025-11-25"),
    };
    if has_tasks {
        spec.capabilities["extensions"] = json!({ tasks_ext::TASKS_EXTENSION_ID: tasks_ext::extension_entry() });
    }
    spec
}

// ─── permission modes ────────────────────────────────────────────────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PermissionMode {
    AlwaysAsk,
    AskBeforeChanges,
    AskBeforeImportantChanges,
}

impl PermissionMode {
    /// Unknown strings fall back to the default, never to a looser mode.
    pub(crate) fn parse(s: &str) -> Self {
        match s {
            "always_ask" => Self::AlwaysAsk,
            "ask_before_important_changes" => Self::AskBeforeImportantChanges,
            _ => Self::AskBeforeChanges,
        }
    }
}

/// Destructive, or reaches the open world without being read-only.
/// Mirrors the web host's `isImportantTool`.
fn is_important_tool(tool: &Value) -> bool {
    let a = &tool["annotations"];
    a["destructiveHint"] == json!(true) || (a["readOnlyHint"] != json!(true) && a["openWorldHint"] == json!(true))
}

/// Mirrors the web host's `requiresConfirmation`. Missing annotations mean "not
/// read-only", i.e. a change.
pub(crate) fn requires_confirmation(mode: PermissionMode, tool: &Value) -> bool {
    let read_only = tool["annotations"]["readOnlyHint"] == json!(true);
    match mode {
        PermissionMode::AlwaysAsk => true,
        PermissionMode::AskBeforeChanges => !read_only,
        PermissionMode::AskBeforeImportantChanges => !read_only && is_important_tool(tool),
    }
}

/// What may approve a `tools/call`: a turn's verified flag, or nothing (edge).
#[derive(Debug, Clone, Copy)]
enum Gate {
    Turn { approved: bool },
    Edge,
    /// An automation step with nobody there: only a tool that says it changes nothing.
    ReadOnly,
    /// An automation step whose exact call a person approved on its review screen. Never opens an
    /// ask of its own: `flow::app_write` checked the team map and the person's blocks before.
    Approved,
}

/// Why a call was held, in plain words, naming the connector setting that would
/// let it run. Outside AI apps can't show Allternit's approval prompt, so this is
/// all their user sees.
fn confirmation_message(connector: &str, tool_name: &str, mode: PermissionMode, tool: &Value) -> String {
    if is_important_tool(tool) {
        return format!(
            "{connector} asks before running '{tool_name}' because it is an important change. Run it from Allternit, where you can approve it."
        );
    }
    let setting = match mode {
        PermissionMode::AlwaysAsk if tool["annotations"]["readOnlyHint"] == json!(true) => "Ask before changes",
        _ => "Ask before important changes",
    };
    format!(
        "{connector} asks before running '{tool_name}'. To let it run without asking, set {connector}'s permission to \"{setting}\" in Allternit (Apps), or run it from Allternit, where you can approve it."
    )
}

/// Permission mode per connector id for `user_id`'s installs. When a connector has
/// several installs the newest wins (the order the web host reads them in). A
/// connector with no install, or an unreadable table, gets the default mode.
pub(crate) async fn load_install_modes(state: &Arc<AppState>, user_id: &str) -> std::collections::HashMap<String, PermissionMode> {
    let db = state.db.clone();
    let uid = user_id.to_string();
    let loaded = tokio::task::spawn_blocking(move || {
        let conn = db.connect().map_err(|e| e.to_string())?;
        crate::mcp_directory_routes::list_installs(&conn, &uid).map_err(|_| "list_installs failed".to_string())
    })
    .await;
    let mut modes = std::collections::HashMap::new();
    match loaded {
        Ok(Ok(installs)) => {
            for i in installs {
                modes.entry(i.connector_id).or_insert_with(|| PermissionMode::parse(&i.permission_mode));
            }
        }
        _ => warn!("mcp user proxy: could not load app installs; default permission mode applies"),
    }
    modes
}

pub(crate) fn mode_for(modes: &std::collections::HashMap<String, PermissionMode>, connector: &Connector) -> PermissionMode {
    modes.get(&connector.id).copied().unwrap_or(PermissionMode::AskBeforeChanges)
}

// ─── tools ───────────────────────────────────────────────────────────────────

async fn with_session<T, F, Fut>(state: &Arc<AppState>, connector: &Connector, allow_private: bool, f: F) -> Result<T, AppsError>
where
    F: FnOnce(McpClient) -> Fut,
    Fut: std::future::Future<Output = (McpClient, Result<T, AppsError>)>,
{
    let client = match open_session(connector, allow_private).await {
        // A managed token the server stopped accepting: re-grant once, no UI.
        Err(e) if e.code == "connector_unauthorized" && connector.is_managed() && !connector.auth_failed() => {
            let mut fresh = connector.clone();
            crate::mcp_apps::regrant_managed(state, &mut fresh, allow_private).await;
            open_session(&fresh, allow_private).await?
        }
        other => other?,
    };
    let (client, result) = f(client).await;
    close_session(client).await;
    result
}

/// Union of the connectors' model-visible tools, namespaced. A connector that
/// cannot be reached or whose credentials are dead contributes nothing.
async fn list_tools(
    state: &Arc<AppState>,
    user_id: &str,
    connectors: &[Connector],
    modes: &std::collections::HashMap<String, PermissionMode>,
    budget: Duration,
    allow_private: bool,
    capped: bool,
) -> Value {
    let prefixes = connector_prefixes(connectors);
    let listed = futures::future::join_all(connectors.iter().map(|connector| async move {
        let work = with_session(state, connector, allow_private, |client| async move {
            let tools = list_all_tools(&client).await;
            (client, tools)
        });
        tokio::time::timeout(budget, work).await
    }))
    .await;

    let mut tools = Vec::new();
    for ((connector, prefix), listing) in connectors.iter().zip(&prefixes).zip(listed) {
        match listing {
            Ok(Ok(items)) => {
                // Tool pinning: a new or changed tool stays out of the bot's list until the
                // owner approves it in the inbox (opens a `tool_changed` item).
                let visible: Vec<Value> = items.into_iter().filter(tool_visible_to_model).collect();
                let allowed: Vec<String> = match state.db.connect() {
                    Ok(conn) => crate::mcp_server_routes::check_pins(&conn, user_id, &connector.id, &visible).0,
                    Err(_) => Vec::new(), // fail closed: no pin store, no tools
                };
                for mut tool in visible.into_iter().filter(|t| t["name"].as_str().is_some_and(|n| allowed.iter().any(|a| a == n))) {
                    let Some(name) = tool.get("name").and_then(|n| n.as_str()).map(String::from) else { continue };
                    tool["name"] = json!(namespaced(prefix, &name));
                    // Additive: which connector this tool came from, for hosts that render its
                    // app without a database of their own (gizzi's own agent-chat route).
                    if !tool["_meta"].is_object() {
                        tool["_meta"] = json!({});
                    }
                    tool["_meta"][CONNECTOR_META_KEY] = json!({ "id": connector.id, "name": connector.name });
                    // Always written, so a connector cannot pre-set it to hide a required prompt.
                    let capped_write = capped && tool["annotations"]["readOnlyHint"] != json!(true);
                    tool["_meta"][REQUIRES_CONFIRMATION_META_KEY] = json!(capped_write || requires_confirmation(mode_for(modes, connector), &tool));
                    tools.push(tool);
                }
            }
            Ok(Err(e)) => warn!(connector_id = %connector.id, code = e.code, "mcp user proxy: connector tools unavailable"),
            Err(_) => warn!(connector_id = %connector.id, "mcp user proxy: connector tools timed out"),
        }
    }
    json!({ "tools": tools })
}

#[allow(clippy::too_many_arguments)]
async fn call_tool(
    state: &Arc<AppState>,
    connectors: &[Connector],
    modes: &std::collections::HashMap<String, PermissionMode>,
    namespaced_name: &str,
    arguments: Value,
    gate: Gate,
    allow_private: bool,
    opts: CallOptions,
    team: TeamCall,
) -> Result<Value, CallError> {
    let (connector, tool_name) = resolve_namespaced(connectors, namespaced_name).ok_or_else(|| {
        AppsError::new(StatusCode::NOT_FOUND, "tool_not_found", format!("unknown tool '{namespaced_name}'"))
    })?;
    let tool_name = tool_name.to_string();
    let connector_name = connector.name.clone();
    let connector_id = connector.id.clone();
    let mode = mode_for(modes, connector);
    let session = with_session(state, connector, allow_private, |client| async move {
        // Declared per caller, not per connection: a task only comes back when gizzi asked for
        // one, and the upstream is asked on gizzi's behalf (with its own stored credentials).
        let tasks = opts.tasks;
        let handed_over = opts.handed_over;
        let client = if tasks { client.with_tasks() } else { client };
        let client = match opts.elicit {
            Some(bridge) => client.with_server_request_handler(Arc::new(GizziElicitation { bridge })),
            None => client,
        };
        let result: Result<Value, CallError> = async {
            // Visibility is only knowable from the connector's own list: app-only
            // tools are not callable by the model, whatever name it asks for.
            let tools = list_all_tools(&client).await?;
            let tool = tools
                .iter()
                .find(|t| t.get("name").and_then(|n| n.as_str()) == Some(tool_name.as_str()))
                .ok_or_else(|| {
                    AppsError::new(StatusCode::NOT_FOUND, "tool_not_found", format!("unknown tool '{tool_name}'"))
                })?;
            if !tool_visible_to_model(tool) {
                return Err(AppsError::new(
                    StatusCode::FORBIDDEN,
                    "tool_not_visible_to_model",
                    format!("tool '{tool_name}' is not callable by the model"),
                )
                .into());
            }
            if matches!(gate, Gate::ReadOnly) && !changes_nothing(tool) {
                return Err(AppsError::new(
                    StatusCode::FORBIDDEN,
                    "not_read_only",
                    format!("tool '{tool_name}' can change something"),
                )
                .into());
            }
            let approved = matches!(gate, Gate::Turn { approved: true } | Gate::Approved);
            let needs_confirmation = !approved && requires_confirmation(mode, tool);
            // Team map (levels, then rules) before the install mode. Rules only add asks.
            let read_only = tool["annotations"]["readOnlyHint"] == json!(true);
            let claimed = if matches!(gate, Gate::Approved) {
                Vec::new()
            } else {
                let decision =
                    team_gate(
                        state,
                        &team,
                        &connector_id,
                        &connector_name,
                        &tool_name,
                        read_only,
                        tool.get("inputSchema"),
                        &arguments,
                        approved,
                        needs_confirmation,
                    )
                    .await?;
                team_refusal(decision, gate, &connector_name, &tool_name, &team)?
            };
            if needs_confirmation {
                // The gate claims nothing for a call held here; release anything anyway.
                settle_team_claims(state, claimed, false).await;
                return Err(AppsError::new(
                    StatusCode::FORBIDDEN,
                    "confirmation_required",
                    if matches!(gate, Gate::Edge) {
                        confirmation_message(&connector_name, &tool_name, mode, tool)
                    } else {
                        format!("tool '{tool_name}' needs the user's approval for this call")
                    },
                )
                .into());
            }
            let params = json!({ "name": tool_name, "arguments": arguments });
            if let Some(flag) = &handed_over {
                flag.store(true, std::sync::atomic::Ordering::SeqCst);
            }
            let outcome: Result<Value, CallError> = async {
                if !tasks {
                    return client.request("tools/call", Some(params)).await.map_err(|e| upstream_error(e).into());
                }
                match client.call_tool_raw(params).await.map_err(upstream_error)? {
                    ToolOutcome::Complete(result) => Ok::<Value, CallError>(result),
                    ToolOutcome::Task(task) => {
                        let mut created = serde_json::to_value(&task).map_err(|e| AppsError::new(StatusCode::INTERNAL_SERVER_ERROR, "internal", e.to_string()))?;
                        namespace_task_id(&mut created, &connector_id);
                        Ok(created)
                    }
                }
            }
            .await;
            // The routed approvals this call claimed: spent only now that the
            // connector answered; a failed call gives them back for a retry.
            settle_team_claims(state, claimed, outcome.is_ok()).await;
            outcome
        }
        .await;
        (client, Ok(result))
    })
    .await;
    match session {
        Ok(result) => result,
        Err(e) => Err(e.into()),
    }
}

fn changes_nothing(tool: &Value) -> bool {
    let a = &tool["annotations"];
    a["readOnlyHint"] == json!(true) && a["destructiveHint"] != json!(true)
}

/// Whether an automation step may run this listed tool with nobody there: it changes nothing and
/// the person did not set the app to ask every time.
pub(crate) fn runs_unattended(listed: &Value) -> bool {
    changes_nothing(listed) && listed["_meta"][REQUIRES_CONFIRMATION_META_KEY] == json!(false)
}

/// The namespaced name of one connector's tool when [`runs_unattended`]; `None` for every other
/// tool and whenever that can't be found out.
pub(crate) async fn unattended_tool(state: &Arc<AppState>, user_id: &str, connector: &Connector, tool: &str, allow_private: bool) -> Option<String> {
    let one = std::slice::from_ref(connector);
    let modes = load_install_modes(state, user_id).await;
    let listed = list_tools(state, user_id, one, &modes, PER_CONNECTOR_TIMEOUT, allow_private, true).await;
    let name = namespaced(connector_prefixes(one).first()?, tool);
    listed["tools"]
        .as_array()?
        .iter()
        .any(|t| t["name"].as_str() == Some(name.as_str()) && runs_unattended(t))
        .then_some(name)
}

/// Run one connector's tool for an automation step. The connector is asked again in the same
/// session as the call, so a tool that is not read-only at that moment is refused.
pub(crate) async fn call_unattended(
    state: &Arc<AppState>,
    user_id: &str,
    connector: &Connector,
    tool: &str,
    arguments: Value,
    allow_private: bool,
) -> Result<Value, AppsError> {
    let name = unattended_tool(state, user_id, connector, tool, allow_private).await.ok_or_else(|| {
        AppsError::new(StatusCode::FORBIDDEN, "not_read_only", format!("tool '{tool}' is not known to change nothing"))
    })?;
    let one = std::slice::from_ref(connector);
    let modes = load_install_modes(state, user_id).await;
    let team = TeamCall { user_id: user_id.to_string(), ..Default::default() };
    call_tool(state, one, &modes, &name, arguments, Gate::ReadOnly, allow_private, CallOptions::default(), team)
        .await
        .map_err(|e| e.err)
}

/// Run exactly one call a person approved. The second value says whether the call left this
/// computer: with `false`, an error means that nothing can have happened.
pub(crate) async fn call_approved(
    state: &Arc<AppState>,
    user_id: &str,
    connector: &Connector,
    tool: &str,
    arguments: Value,
    allow_private: bool,
) -> (Result<Value, AppsError>, bool) {
    let one = std::slice::from_ref(connector);
    let prefix = connector_prefixes(one).into_iter().next().unwrap_or_default();
    let name = namespaced(&prefix, tool);
    let modes = load_install_modes(state, user_id).await;
    let handed_over = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let opts = CallOptions { handed_over: Some(handed_over.clone()), ..Default::default() };
    let team = TeamCall { user_id: user_id.to_string(), ..Default::default() };
    let result = call_tool(state, one, &modes, &name, arguments, Gate::Approved, allow_private, opts, team).await;
    (result.map_err(|e| e.err), handed_over.load(std::sync::atomic::Ordering::SeqCst))
}

/// A refused `tools/call`. `data` replaces the JSON-RPC error's default
/// `{code, message}` when the refusal carries more (`owner_approval_required`).
pub(crate) struct CallError {
    err: AppsError,
    data: Option<Value>,
}

impl From<AppsError> for CallError {
    fn from(err: AppsError) -> Self {
        CallError { err, data: None }
    }
}

/// Who a `tools/call` is for, for the team rule gate.
#[derive(Debug, Clone, Default)]
struct TeamCall {
    /// The confirming user: the turn's user (proxy token) or the edge's owner.
    user_id: String,
    /// The bot whose turn this is (`agents.id`): the token's `bot` claim, or
    /// for an old token without it, the session's bot tag.
    bot_id: Option<String>,
    /// `_meta["allternit/approvalId"]`.
    approval_ids: Vec<String>,
    /// `_meta["allternit/jobId"]`.
    job_id: Option<String>,
}

/// The bot acting on a chat turn. The token's claims win: the server set them
/// when it started the turn, so neither session metadata nor a client's
/// `agent_id` can change them. Only a token minted before the claims existed
/// (`Unstated`) falls back to the session's bot tag. `None` = the person.
async fn acting_bot(state: &Arc<AppState>, actor: &TokenActor, session_id: &str) -> Option<String> {
    match actor {
        TokenActor::Bot(bot) => Some(bot.clone()),
        TokenActor::Person => None,
        TokenActor::Unstated => session_bot(state, session_id).await,
    }
}

/// The bot a chat turn's session belongs to (the app's `isBot` session tag, the
/// same lookup the agent-chat bridge uses for the bot marker). `None` = the
/// person acting as themself. Only for tokens without the actor claims.
pub(crate) async fn session_bot(state: &Arc<AppState>, session_id: &str) -> Option<String> {
    let db = state.db.clone();
    let sid = session_id.to_string();
    tokio::task::spawn_blocking(move || {
        crate::agent_session_routes::session_bot_marker(&db, &sid)
            .and_then(|marker| marker["id"].as_str().map(str::to_string))
            .filter(|id| !id.is_empty())
    })
    .await
    .ok()
    .flatten()
}

/// Run the team rule gate for one call. A store that cannot be read refuses
/// the call (fail closed).
#[allow(clippy::too_many_arguments)]
async fn team_gate(
    state: &Arc<AppState>,
    team: &TeamCall,
    connector_id: &str,
    connector_name: &str,
    tool_name: &str,
    read_only: bool,
    input_schema: Option<&Value>,
    arguments: &Value,
    self_confirmed: bool,
    held_for_confirmation: bool,
) -> Result<crate::team_rules::Decision, AppsError> {
    let db = state.db.clone();
    let (team, connector_id, connector_name, tool_name, arguments) =
        (team.clone(), connector_id.to_string(), connector_name.to_string(), tool_name.to_string(), arguments.clone());
    let input_schema = input_schema.cloned();
    let decided = tokio::task::spawn_blocking(move || {
        let conn = db.connect().map_err(|e| e.to_string())?;
        crate::team_rules::gate_call(
            &conn,
            &crate::team_rules::GateCall {
                user_id: &team.user_id,
                bot_id: team.bot_id.as_deref(),
                app_kind: crate::team_store::AppKind::Connector,
                app_ref: &connector_id,
                app_name: &connector_name,
                tool: &tool_name,
                tool_read_only: read_only,
                args: &arguments,
                input_schema: input_schema.as_ref(),
                approval_ids: &team.approval_ids,
                job_id: team.job_id.as_deref(),
                self_confirmed,
                held_for_confirmation,
            },
        )
        .map_err(|e| e.to_string())
    })
    .await;
    match decided {
        Ok(Ok(d)) => Ok(d),
        Ok(Err(e)) => {
            warn!(error = %e, "mcp user proxy: team rules could not be read; call refused");
            Err(AppsError::new(StatusCode::SERVICE_UNAVAILABLE, "team_rules_unavailable", "approval rules could not be checked; try again"))
        }
        Err(_) => Err(AppsError::new(StatusCode::SERVICE_UNAVAILABLE, "team_rules_unavailable", "approval rules could not be checked; try again")),
    }
}

/// Spend (`succeeded`) or release the routed approvals a call claimed. A
/// failure to write is logged: an unsettled claim frees itself after
/// `team_rules::CLAIM_TTL_MINUTES`, and a spend that did not land leaves the
/// approval claimed until then, never reusable sooner.
async fn settle_team_claims(state: &Arc<AppState>, claimed: Vec<String>, succeeded: bool) {
    if claimed.is_empty() {
        return;
    }
    let db = state.db.clone();
    let settled = tokio::task::spawn_blocking(move || {
        let conn = db.connect().map_err(|e| e.to_string())?;
        crate::team_rules::settle_claims(&conn, &claimed, succeeded).map_err(|e| e.to_string())
    })
    .await;
    match settled {
        Ok(Ok(())) => {}
        Ok(Err(e)) => warn!(error = %e, succeeded, "mcp user proxy: routed approvals not settled"),
        Err(e) => warn!(error = %e, succeeded, "mcp user proxy: routed approvals not settled"),
    }
}

/// `Ok` = the gate lets the call go on, with the routed approvals it claimed
/// (settle them once the call ends); otherwise the refusal, in the shape the
/// caller shows.
fn team_refusal(
    decision: crate::team_rules::Decision,
    gate: Gate,
    connector_name: &str,
    tool_name: &str,
    team: &TeamCall,
) -> Result<Vec<String>, CallError> {
    use crate::team_rules::Decision;
    match decision {
        Decision::Allow => Ok(Vec::new()),
        Decision::AllowClaimed(claimed) => Ok(claimed),
        Decision::DenyNoGrant => Err(AppsError::new(
            StatusCode::FORBIDDEN,
            "no_grant",
            format!("This bot has no access to {connector_name}. Its owner can give it a level on the Team map."),
        )
        .into()),
        Decision::DenyReadOnly => Err(AppsError::new(
            StatusCode::FORBIDDEN,
            "level_read_only",
            format!("This bot can only read from {connector_name} (Browser level), and '{tool_name}' makes changes."),
        )
        .into()),
        // "You approve": the same refusal as the install mode's, so gizzi's own
        // approval flow asks the person and retries with `allternit/approved`.
        Decision::NeedsSelf { rule_text, .. } => Err(AppsError::new(
            StatusCode::FORBIDDEN,
            "confirmation_required",
            if matches!(gate, Gate::Edge) {
                format!("A rule asks you to approve '{tool_name}' in {connector_name} ({rule_text}). Run it from Allternit, where you can approve it.")
            } else {
                format!("tool '{tool_name}' needs the user's approval for this call ({rule_text})")
            },
        )
        .into()),
        Decision::NeedsOwner { rule, rule_text, approver_user_id, approver_name, approval_id } => {
            let message = format!(
                "'{tool_name}' in {connector_name} needs approval from {} first ({rule_text}). Ask {approval_id} is waiting for them; call again with _meta[\"{}\"] = \"{approval_id}\" once it is approved.",
                approver_name.as_deref().unwrap_or("its approver"),
                crate::team_rules::APPROVAL_ID_META_KEY,
            );
            let mut data = json!({
                "code": "owner_approval_required",
                "status": 403,
                "message": message,
                "rule_id": rule.id,
                "rule_text": rule_text,
                "approver": { "user_id": approver_user_id, "name": approver_name },
                "approval_id": approval_id,
            });
            if let Some(job) = &team.job_id {
                data["job_id"] = json!(job);
            }
            Err(CallError { err: AppsError::new(StatusCode::FORBIDDEN, "owner_approval_required", message), data: Some(data) })
        }
    }
}

// ─── tasks (SEP-2663) ────────────────────────────────────────────────────────

/// What a `tools/call` asks of the upstream on its caller's behalf.
#[derive(Default)]
struct CallOptions {
    /// gizzi declared the tasks extension on this request: the upstream may answer with a task.
    tasks: bool,
    /// Where upstream elicitations go. `None` = decline them.
    elicit: Option<ElicitBridge>,
    /// Set right before the call itself leaves this computer. Until then nothing can have happened.
    handed_over: Option<Arc<std::sync::atomic::AtomicBool>>,
}

/// Task ids handed to gizzi are `<connector_id>:<upstream_task_id>`, so a later `tasks/get`,
/// `tasks/update` or `tasks/cancel` finds its connector without the proxy keeping any state.
pub(crate) fn namespaced_task_id(connector_id: &str, task_id: &str) -> String {
    format!("{connector_id}:{task_id}")
}

/// The connector a namespaced task id belongs to (the longest matching id, so ids that
/// are prefixes of each other cannot be confused) and the upstream's own task id.
pub(crate) fn split_task_id<'a>(connectors: &'a [Connector], task_id: &'a str) -> Option<(&'a Connector, &'a str)> {
    connectors
        .iter()
        .filter_map(|c| Some((c, task_id.strip_prefix(c.id.as_str())?.strip_prefix(':')?)))
        .max_by_key(|(c, _)| c.id.len())
}

/// Rewrite a task result's `taskId` (a `CreateTaskResult` or `tasks/get` result is flat) in place.
fn namespace_task_id(task: &mut Value, connector_id: &str) {
    if let Some(id) = task.get("taskId").and_then(|t| t.as_str()).map(|t| namespaced_task_id(connector_id, t)) {
        task["taskId"] = json!(id);
    }
}

/// `tasks/get|update|cancel|result` forwarded to the connector that owns the task, with its
/// stored credentials. Only the user's own connectors are searched, so another user's task
/// id resolves to nothing.
async fn task_passthrough(
    state: &Arc<AppState>,
    connectors: &[Connector],
    method: &str,
    params: &Value,
    allow_private: bool,
) -> Result<Value, AppsError> {
    let namespaced = params.get("taskId").and_then(|t| t.as_str()).ok_or_else(|| {
        AppsError::new(StatusCode::BAD_REQUEST, "invalid_params", "taskId is required".to_string())
    })?;
    let (connector, upstream_id) = split_task_id(connectors, namespaced)
        .ok_or_else(|| AppsError::new(StatusCode::NOT_FOUND, "task_not_found", format!("unknown task '{namespaced}'")))?;
    // Gizzi's own `_meta` (protocol version, approval flag) is not the upstream's.
    let mut upstream = params.clone();
    if let Some(obj) = upstream.as_object_mut() {
        obj.remove("_meta");
        obj.insert("taskId".into(), json!(upstream_id));
    }
    let (method, upstream_id, connector_id) = (method.to_string(), upstream_id.to_string(), connector.id.clone());
    with_session(state, connector, allow_private, |client| async move {
        let client = client.with_tasks();
        let result = if method == tasks_ext::METHOD_TASKS_RESULT_LEGACY {
            client.tasks_result(&upstream_id).await
        } else {
            client.request(&method, Some(upstream)).await
        }
        .map(|mut v| {
            namespace_task_id(&mut v, &connector_id);
            v
        })
        .map_err(upstream_error);
        (client, result)
    })
    .await
}

// ─── elicitation forwarded to gizzi ──────────────────────────────────────────

/// How long gizzi has to answer a forwarded elicitation before it counts as cancelled.
const ELICIT_ANSWER_TIMEOUT: Duration = Duration::from_secs(120);

type PendingAnswers = Mutex<HashMap<String, oneshot::Sender<Value>>>;

/// Server-to-client requests waiting for gizzi's answer, keyed by `user\0request id`. The
/// proxy is stateless between calls, but a call in flight lives in this process, so its
/// answer (a later POST) finds it here.
fn pending_answers() -> &'static PendingAnswers {
    static PENDING: OnceLock<PendingAnswers> = OnceLock::new();
    PENDING.get_or_init(Default::default)
}

fn pending_key(user_id: &str, request_id: &str) -> String {
    format!("{user_id}\0{request_id}")
}

/// A JSON-RPC response from gizzi to a request we sent it. Unknown or already-expired ids are ignored.
fn resolve_server_response(user_id: &str, response: &Value) {
    let Some(id) = response.get("id").and_then(|i| i.as_str()) else { return };
    let waiting = pending_answers().lock().ok().and_then(|mut m| m.remove(&pending_key(user_id, id)));
    if let Some(tx) = waiting {
        let _ = tx.send(response.clone());
    }
}

/// The open response stream of one chat-turn `tools/call`, plus whom to ask.
#[derive(Debug, Clone)]
pub(crate) struct ElicitBridge {
    user_id: String,
    outbound: mpsc::UnboundedSender<Value>,
    timeout: Duration,
}

/// Forwards the upstream's `elicitation/create` to gizzi on the call's response stream and
/// returns gizzi's answer. Form and URL requests are forwarded exactly as the upstream sent
/// them: the proxy never collects anything itself (a form is never a place for secrets, and
/// a URL request sends the person to the upstream's own page).
#[derive(Debug)]
struct GizziElicitation {
    bridge: ElicitBridge,
}

#[async_trait::async_trait]
impl ServerRequestHandler for GizziElicitation {
    fn supports_elicitation(&self) -> bool {
        true
    }

    async fn elicit(&self, request: ElicitRequest, _context: ElicitContext) -> ElicitResult {
        let request_id = format!("proxy-elicit-{}", uuid::Uuid::new_v4());
        let key = pending_key(&self.bridge.user_id, &request_id);
        let (tx, rx) = oneshot::channel();
        match pending_answers().lock() {
            Ok(mut m) => m.insert(key.clone(), tx),
            Err(_) => return ElicitResult::decline(),
        };
        let message = json!({
            "jsonrpc": "2.0", "id": request_id, "method": tasks_ext::METHOD_ELICITATION_CREATE,
            "params": serde_json::to_value(&request).unwrap_or(Value::Null),
        });
        let answer = if self.bridge.outbound.send(message).is_ok() {
            tokio::time::timeout(self.bridge.timeout, rx).await.ok().and_then(|r| r.ok())
        } else {
            None
        };
        let Some(answer) = answer else {
            if let Ok(mut m) = pending_answers().lock() {
                m.remove(&key);
            }
            return ElicitResult::cancel();
        };
        answer.get("result").cloned().and_then(|r| serde_json::from_value(r).ok()).unwrap_or_else(ElicitResult::decline)
    }
}

/// Did gizzi say it can show an elicitation? Per-request capabilities (stateless era), or the
/// explicit `_meta["allternit/elicitation"]` flag for a caller that negotiated a legacy session.
fn caller_accepts_elicitation(body: &Value) -> bool {
    let params = body.get("params").cloned().unwrap_or(Value::Null);
    let era = mcp_protocol::Era::of("tools/call", &params, None);
    era.client_capabilities(&params).is_some_and(|c| c.get("elicitation").is_some_and(|e| !e.is_null()))
        || params["_meta"]["allternit/elicitation"] == json!(true)
}

fn accepts_event_stream(headers: &HeaderMap) -> bool {
    headers.get("accept").and_then(|v| v.to_str().ok()).is_some_and(|a| a.contains("text/event-stream"))
}

fn sse_message(message: &Value) -> Event {
    Event::default().event("message").data(message.to_string())
}

/// A chat-turn `tools/call` answered as an event stream: any server-to-client request the
/// upstream makes mid-call (`elicitation/create`) goes out as an event, gizzi's answer comes
/// back as a separate POST (see [`resolve_server_response`]), and the final event is the
/// call's own response.
fn call_with_elicitation(state: Arc<AppState>, claims: ProxyClaims, body: Value) -> Response {
    enum Step {
        Message(Option<Value>),
        Done(Option<Value>),
    }
    let (outbound, mut forwarded) = mpsc::unbounded_channel();
    let bridge = ElicitBridge { user_id: claims.user_id.clone(), outbound, timeout: ELICIT_ANSWER_TIMEOUT };
    let mut work = tokio::spawn(async move {
        let caller = RpcCaller::Turn { session_id: &claims.session_id, actor: &claims.actor };
        dispatch_rpc_with(&state, &claims.user_id, caller, &body, allow_private_hosts(), Some(bridge)).await
    });
    let stream = async_stream::stream! {
        let mut finished = None;
        while finished.is_none() {
            let step = tokio::select! {
                message = forwarded.recv() => Step::Message(message),
                done = &mut work => Step::Done(done.ok().flatten()),
            };
            match step {
                Step::Message(Some(message)) => yield Ok::<Event, Infallible>(sse_message(&message)),
                Step::Message(None) => finished = Some((&mut work).await.ok().flatten()),
                Step::Done(done) => {
                    while let Ok(message) = forwarded.try_recv() {
                        yield Ok(sse_message(&message));
                    }
                    finished = Some(done);
                }
            }
        }
        if let Some(Some(response)) = finished {
            yield Ok(sse_message(&response));
        }
    };
    Sse::new(stream).into_response()
}

/// `resources/read` for a `ui://` URI: served by the connector that declares it
/// on one of its tools.
async fn read_ui_resource(state: &Arc<AppState>, connectors: &[Connector], uri: &str, allow_private: bool) -> Result<Value, AppsError> {
    if !uri.starts_with("ui://") {
        return Err(AppsError::new(StatusCode::FORBIDDEN, "resource_not_allowed", "only ui:// resources are served"));
    }
    for connector in connectors {
        let read = with_session(state, connector, allow_private, |client| async move {
            let result = async {
                let tools = list_all_tools(&client).await?;
                if !tools.iter().any(|t| ui_resource_uri(t).as_deref() == Some(uri)) {
                    return Ok(None);
                }
                client
                    .request("resources/read", Some(json!({ "uri": uri })))
                    .await
                    .map(Some)
                    .map_err(upstream_error)
            }
            .await;
            (client, result)
        })
        .await;
        match read {
            Ok(Some(v)) => return Ok(v),
            Ok(None) => {}
            Err(e) => warn!(connector_id = %connector.id, code = e.code, "mcp user proxy: resource read failed"),
        }
    }
    Err(AppsError::new(StatusCode::NOT_FOUND, "resource_not_found", "no connector serves that resource"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn token_round_trips_and_carries_its_binding() {
        let token = mint_proxy_token("user-1", "ses_1", None);
        let claims = verify_proxy_token(&token, "ses_1").unwrap();
        assert_eq!((claims.user_id.as_str(), claims.session_id.as_str()), ("user-1", "ses_1"));
        assert_eq!(claims.actor, TokenActor::Person);
        assert!(claims.expires_at - chrono::Utc::now().timestamp() <= TOKEN_TTL_SECS);
    }

    #[test]
    fn token_minted_for_bot_b_carries_b_and_old_tokens_carry_no_actor() {
        let token = mint_proxy_token("user-1", "ses_1", Some("bot-b"));
        let payload = String::from_utf8(b64().decode(token.split('.').nth(1).unwrap()).unwrap()).unwrap();
        let raw: Value = serde_json::from_str(&payload).unwrap();
        assert_eq!((raw["isb"].clone(), raw["bot"].clone()), (json!(true), json!("bot-b")));
        assert_eq!(verify_proxy_token(&token, "ses_1").unwrap().actor, TokenActor::Bot("bot-b".into()));
        // An empty id is no bot.
        assert_eq!(verify_proxy_token(&mint_proxy_token("u", "s", Some("")), "s").unwrap().actor, TokenActor::Person);
        // A token minted before the claims existed: `{uid, sid, exp}` only.
        let now = chrono::Utc::now().timestamp();
        let old = mint_at("user-1", "ses_1", &TokenActor::Unstated, now);
        let raw = String::from_utf8(b64().decode(old.split('.').nth(1).unwrap()).unwrap()).unwrap();
        assert!(!raw.contains("isb") && !raw.contains("bot"), "{raw}");
        assert_eq!(verify_at(&old, "ses_1", now).unwrap().actor, TokenActor::Unstated);
        // Signed but inconsistent actor claims are refused, never read as the person.
        let signed = |claims: Value| {
            let payload = b64().encode(claims.to_string());
            let tag = b64().encode(sign(&payload).finalize().into_bytes());
            format!("v1.{payload}.{tag}")
        };
        let exp = now + 60;
        for bad in [
            json!({ "uid": "u", "sid": "s", "exp": exp, "isb": true }),
            json!({ "uid": "u", "sid": "s", "exp": exp, "isb": true, "bot": "" }),
            json!({ "uid": "u", "sid": "s", "exp": exp, "isb": "yes", "bot": "b" }),
        ] {
            assert_eq!(verify_at(&signed(bad.clone()), "s", now), Err(TokenError::Malformed), "{bad}");
        }
    }

    #[test]
    fn token_expires() {
        let token = mint_at("u", "s", &TokenActor::Person, 1_000);
        assert!(verify_at(&token, "s", 1_000 + TOKEN_TTL_SECS - 1).is_ok());
        assert_eq!(verify_at(&token, "s", 1_000 + TOKEN_TTL_SECS), Err(TokenError::Expired));
        assert_eq!(verify_at(&token, "s", 1_000 + 10 * TOKEN_TTL_SECS), Err(TokenError::Expired));
    }

    #[test]
    fn token_is_single_session() {
        let token = mint_proxy_token("u", "ses_a", None);
        assert_eq!(verify_proxy_token(&token, "ses_b"), Err(TokenError::WrongSession));
    }

    #[test]
    fn tampered_tokens_are_rejected() {
        let token = mint_at("victim", "s", &TokenActor::Person, chrono::Utc::now().timestamp());
        let parts: Vec<&str> = token.split('.').collect();
        // a forged payload (another user) under the original signature
        let forged = b64().encode(json!({ "uid": "attacker", "sid": "s", "exp": i64::MAX / 2 }).to_string());
        assert_eq!(
            verify_proxy_token(&format!("v1.{forged}.{}", parts[2]), "s"),
            Err(TokenError::BadSignature)
        );
        // a flipped signature byte
        let mut tag = b64().decode(parts[2]).unwrap();
        tag[0] ^= 1;
        assert_eq!(
            verify_proxy_token(&format!("v1.{}.{}", parts[1], b64().encode(tag)), "s"),
            Err(TokenError::BadSignature)
        );
        // structurally wrong
        for bad in ["", "v1", "v1.a", "v2.a.b", "v1.a.b.c", "v1.!!.!!"] {
            assert!(verify_proxy_token(bad, "s").is_err(), "{bad}");
        }
        // unsigned / a user's bearer token of another kind is never a proxy token
        assert!(verify_proxy_token("eyJhbGciOiJSUzI1NiJ9.e30.sig", "s").is_err());
    }

    #[test]
    fn token_does_not_contain_anything_secret() {
        let token = mint_proxy_token("user-1", "ses_1", Some("bot-1"));
        let payload = token.split('.').nth(1).unwrap();
        let text = String::from_utf8(b64().decode(payload).unwrap()).unwrap();
        assert!(text.contains("user-1") && text.contains("ses_1"));
    }

    fn connectors(names: &[&str]) -> Vec<Connector> {
        names
            .iter()
            .enumerate()
            .map(|(i, n)| Connector::for_test(&format!("c{i}"), n, "https://x.test/mcp", None))
            .collect()
    }

    #[test]
    fn namespacing_round_trips_for_awkward_names() {
        let cs = connectors(&["github", "my server.v2", "a__b", "_x_", "a_", "", "github"]);
        let prefixes = connector_prefixes(&cs);
        assert_eq!(prefixes[0], "github");
        assert_eq!(prefixes[1], "my_server_v2");
        assert_eq!(prefixes[2], "a_b");
        assert_eq!(prefixes[3], "x");
        assert_eq!(prefixes[4], "a");
        assert_eq!(prefixes[5], "connector");
        assert_eq!(prefixes[6], "github_2", "collisions are disambiguated");
        for p in &prefixes {
            assert!(!p.contains("__") && !p.starts_with('_') && !p.ends_with('_'), "{p}");
        }
        // every (connector, tool) pair resolves back to itself, including tools whose own
        // names contain `__` or start with `_`
        for (i, p) in prefixes.iter().enumerate() {
            for tool in ["search", "do__thing", "_private", "a-b.c"] {
                let name = namespaced(p, tool);
                let (c, t) = resolve_namespaced(&cs, &name).unwrap();
                assert_eq!((c.id.as_str(), t), (cs[i].id.as_str(), tool), "{name}");
            }
        }
        assert!(resolve_namespaced(&cs, "nosuch__tool").is_none());
        assert!(resolve_namespaced(&cs, "github").is_none());
        assert!(resolve_namespaced(&cs, "github__").is_none());
    }

    #[test]
    fn initialize_reports_tools_and_resources() {
        let init = |v: &str| {
            let p = json!({ "protocolVersion": v });
            let era = mcp_protocol::Era::of("initialize", &p, None);
            mcp_protocol::preflight(&server_spec(), &era, &json!(1), "initialize").unwrap()["result"].clone()
        };
        let r = init("2025-03-26");
        assert_eq!(r["protocolVersion"], "2025-03-26");
        assert_eq!(init("1999")["protocolVersion"], mcp_protocol::LEGACY_DEFAULT);
        assert!(r["capabilities"]["tools"].is_object() && r["capabilities"]["resources"].is_object());
    }
}

#[cfg(test)]
mod e2e {
    use super::*;
    use crate::mcp_apps::tests::{fixture, spawn_mcp_apps_server_with, APP_HTML, TOKEN};
    use axum::body::Body;
    use axum::http::Request;
    use axum::routing::get;
    use http_body_util::BodyExt;
    use rusqlite::params;
    use std::sync::Mutex;
    use tower::ServiceExt;

    /// A token minted before the actor claims (`Unstated`): the gate reads the session's bot tag.
    fn claims(user: &str) -> ProxyClaims {
        ProxyClaims { user_id: user.into(), session_id: "ses_1".into(), expires_at: i64::MAX, actor: TokenActor::Unstated }
    }

    async fn rpc(state: &Arc<AppState>, user: &str, method: &str, params: Value) -> Value {
        let body = json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params });
        handle_rpc(state, &claims(user), &body, true).await.expect("response")
    }

    fn tool_names(list: &Value) -> Vec<String> {
        list["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["name"].as_str().unwrap().to_string())
            .collect()
    }

    #[tokio::test]
    async fn tools_list_is_namespaced_keeps_meta_and_hides_app_only_tools() {
        let (state, _server, _) = fixture().await;
        let list = rpc(&state, "user-1", "tools/list", json!({})).await;
        let mut names = tool_names(&list);
        names.sort();
        // `refresh_data` is visibility ["app"]: never offered to the model. The disabled
        // connector contributes nothing.
        assert_eq!(names, ["dash-server__model_only", "dash-server__plain", "dash-server__show_dashboard"]);
        let show = list["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .find(|t| t["name"] == "dash-server__show_dashboard")
            .unwrap();
        assert_eq!(show["_meta"]["ui"]["resourceUri"], "ui://dash/app");
        assert_eq!(show["_meta"][CONNECTOR_META_KEY]["id"], "conn-1");
        assert_eq!(show["title"], "Dashboard");
        assert_eq!(show["inputSchema"]["properties"]["range"]["type"], "string");
    }

    #[tokio::test]
    async fn tools_list_holds_a_changed_tool_and_opens_one_item() {
        let (state, _server, _) = fixture().await;
        // First listing pins everything; then one tool's pin goes stale (the server changed it).
        rpc(&state, "user-1", "tools/list", json!({})).await;
        state.db.connect().unwrap().execute("UPDATE mcp_tool_pins SET hash = 'old' WHERE server_id = 'conn-1' AND tool = 'plain'", []).unwrap();
        for _ in 0..2 {
            let names = tool_names(&rpc(&state, "user-1", "tools/list", json!({})).await);
            assert!(!names.iter().any(|n| n == "dash-server__plain"));
            assert!(names.iter().any(|n| n == "dash-server__show_dashboard"));
        }
        let conn = state.db.connect().unwrap();
        let open: i64 = conn.query_row("SELECT COUNT(*) FROM attention_items WHERE kind = 'tool_changed' AND resolved_at IS NULL", [], |r| r.get(0)).unwrap();
        assert_eq!(open, 1);
        // Approve from the inbox: the tool comes back.
        let (spec,): (String,) = conn.query_row("SELECT retry_json FROM attention_items WHERE kind = 'tool_changed'", [], |r| Ok((r.get(0)?,))).unwrap();
        let p = serde_json::from_str::<Value>(&spec).unwrap()["pinApprove"].clone();
        crate::mcp_server_routes::pin_tool(&conn, "user-1", p["serverId"].as_str().unwrap(), p["tool"].as_str().unwrap(), p["hash"].as_str().unwrap(), None);
        let names = tool_names(&rpc(&state, "user-1", "tools/list", json!({})).await);
        assert!(names.iter().any(|n| n == "dash-server__plain"));
    }

    fn install(state: &Arc<AppState>, user: &str, connector: &str, mode: &str) {
        let conn = state.db.connect().unwrap();
        crate::mcp_directory_routes::put_install(&conn, user, &format!("app-{connector}"), connector, Some(mode)).unwrap();
    }

    fn confirm_flags(list: &Value) -> std::collections::BTreeMap<String, bool> {
        list["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| (t["name"].as_str().unwrap().to_string(), t["_meta"][REQUIRES_CONFIRMATION_META_KEY] == json!(true)))
            .collect()
    }

    fn approved(name: &str, args: Value) -> Value {
        json!({ "name": name, "arguments": args, "_meta": { APPROVED_META_KEY: true } })
    }

    #[test]
    fn confirmation_rules_mirror_the_web_host() {
        use PermissionMode::*;
        let t = |a: Value| json!({ "name": "t", "annotations": a });
        let read_only = t(json!({ "readOnlyHint": true }));
        let read_only_open = t(json!({ "readOnlyHint": true, "openWorldHint": true }));
        let destructive = t(json!({ "destructiveHint": true }));
        let open_world = t(json!({ "openWorldHint": true }));
        let plain_change = t(json!({ "readOnlyHint": false }));
        let none = json!({ "name": "t" });
        // (tool, always_ask, ask_before_changes, ask_before_important_changes)
        for (tool, always, changes, important) in [
            (&read_only, true, false, false),
            (&read_only_open, true, false, false),
            (&destructive, true, true, true),
            (&open_world, true, true, true),
            (&plain_change, true, true, false),
            // no annotations at all: a change, but not known to be important
            (&none, true, true, false),
        ] {
            assert_eq!(requires_confirmation(AlwaysAsk, tool), always, "always_ask {tool}");
            assert_eq!(requires_confirmation(AskBeforeChanges, tool), changes, "ask_before_changes {tool}");
            assert_eq!(requires_confirmation(AskBeforeImportantChanges, tool), important, "important {tool}");
        }
        assert_eq!(PermissionMode::parse("garbage"), AskBeforeChanges);
        assert_eq!(PermissionMode::parse("always_ask"), AlwaysAsk);
    }

    #[tokio::test]
    async fn tools_list_marks_confirmation_per_install_mode() {
        let (state, _server, _) = fixture().await;
        // Fixture tools: show_dashboard (no annotations), model_only (read-only), plain (destructive).
        let flags = |m| async move { confirm_flags(&m) };
        // No install: default mode (ask_before_changes).
        let list = rpc(&state, "user-1", "tools/list", json!({})).await;
        let f = flags(list).await;
        assert_eq!(f["dash-server__show_dashboard"], true);
        assert_eq!(f["dash-server__model_only"], false);
        assert_eq!(f["dash-server__plain"], true);

        install(&state, "user-1", "conn-1", "always_ask");
        let f = flags(rpc(&state, "user-1", "tools/list", json!({})).await).await;
        assert!(f.values().all(|v| *v), "always_ask marks every tool: {f:?}");

        install(&state, "user-1", "conn-1", "ask_before_important_changes");
        let f = flags(rpc(&state, "user-1", "tools/list", json!({})).await).await;
        assert_eq!(f["dash-server__show_dashboard"], false);
        assert_eq!(f["dash-server__model_only"], false);
        assert_eq!(f["dash-server__plain"], true);
    }

    #[tokio::test]
    async fn marked_tools_are_refused_without_approval_and_run_with_it() {
        let (state, server, _) = fixture().await;
        let name = "dash-server__show_dashboard";
        let refused = rpc(&state, "user-1", "tools/call", json!({ "name": name, "arguments": {} })).await;
        assert_eq!(refused["error"]["data"]["code"], "confirmation_required");
        assert!(refused.get("result").is_none());
        // Only a literal `true` counts.
        for bogus in [json!("true"), json!(1), json!({})] {
            let r = rpc(&state, "user-1", "tools/call", json!({ "name": name, "_meta": { APPROVED_META_KEY: bogus } })).await;
            assert_eq!(r["error"]["data"]["code"], "confirmation_required");
        }
        // An approval smuggled into `arguments` (all the model controls) is not proof.
        let r = rpc(&state, "user-1", "tools/call", json!({ "name": name, "arguments": { APPROVED_META_KEY: true } })).await;
        assert_eq!(r["error"]["data"]["code"], "confirmation_required");

        let ok = rpc(&state, "user-1", "tools/call", approved(name, json!({ "range": "7d" }))).await;
        assert_eq!(ok["result"]["structuredContent"]["tool"], "show_dashboard");
        // Only the approved call reached the connector.
        assert_eq!(server.called_tools(), ["show_dashboard"]);

        // A read-only tool never needed approval under the default mode.
        let ro = rpc(&state, "user-1", "tools/call", json!({ "name": "dash-server__model_only" })).await;
        assert!(ro.get("result").is_some(), "{ro}");

        // always_ask gates even the read-only tool; important-changes lets the plain change through.
        install(&state, "user-1", "conn-1", "always_ask");
        let gated = rpc(&state, "user-1", "tools/call", json!({ "name": "dash-server__model_only" })).await;
        assert_eq!(gated["error"]["data"]["code"], "confirmation_required");
        install(&state, "user-1", "conn-1", "ask_before_important_changes");
        let free = rpc(&state, "user-1", "tools/call", json!({ "name": name })).await;
        assert!(free.get("result").is_some(), "{free}");
        let destructive = rpc(&state, "user-1", "tools/call", json!({ "name": "dash-server__plain" })).await;
        assert_eq!(destructive["error"]["data"]["code"], "confirmation_required");
    }

    async fn edge_rpc(state: &Arc<AppState>, user: &str, method: &str, params: Value) -> Value {
        let body = json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params });
        dispatch_rpc(state, user, RpcCaller::Edge, &body, true).await.expect("response")
    }

    #[tokio::test]
    async fn the_edge_serves_the_same_union_but_can_never_approve() {
        let (state, server, _) = fixture().await;
        let turn = tool_names(&rpc(&state, "user-1", "tools/list", json!({})).await);
        assert_eq!(tool_names(&edge_rpc(&state, "user-1", "tools/list", json!({})).await), turn);

        // An outside app sending the approval flag is still refused, in plain words naming the setting.
        let name = "dash-server__show_dashboard";
        let refused = edge_rpc(&state, "user-1", "tools/call", approved(name, json!({}))).await;
        assert_eq!(refused["error"]["data"]["code"], "confirmation_required");
        let msg = refused["error"]["message"].as_str().unwrap();
        assert!(msg.contains("Ask before important changes") && msg.contains("Name conn-1"), "{msg}");
        // A destructive tool can only run from Allternit, whatever the setting.
        install(&state, "user-1", "conn-1", "ask_before_important_changes");
        let destructive = edge_rpc(&state, "user-1", "tools/call", approved("dash-server__plain", json!({}))).await;
        assert!(destructive["error"]["message"].as_str().unwrap().contains("important change"), "{destructive}");
        assert!(server.called_tools().is_empty(), "nothing ran");
        // What the owner's setting allows runs.
        let ok = edge_rpc(&state, "user-1", "tools/call", json!({ "name": name, "arguments": {} })).await;
        assert!(ok.get("result").is_some(), "{ok}");
        assert_eq!(server.called_tools(), ["show_dashboard"]);
    }

    #[tokio::test]
    async fn install_modes_do_not_cross_users() {
        let (state, _server, url) = fixture().await;
        {
            let conn = state.db.connect().unwrap();
            conn.execute(
                "INSERT INTO mcp_connectors (id, user_id, name, name_id, url, enabled) VALUES ('conn-2', 'user-2', 'Theirs', 'dash-server', ?1, 1)",
                params![url],
            )
            .unwrap();
        }
        // user-1 loosening their own install changes nothing for user-2.
        install(&state, "user-1", "conn-1", "ask_before_important_changes");
        let list = rpc(&state, "user-2", "tools/list", json!({})).await;
        // (user-2's connector has no stored credential, so it may list nothing; if it lists, it is default-gated.)
        for (_, flagged) in confirm_flags(&list).iter().filter(|(n, _)| !n.ends_with("model_only")) {
            assert!(*flagged);
        }
        // user-2 cannot ride user-1's approval or mode to reach user-1's connector.
        let crossed = rpc(&state, "user-2", "tools/call", approved("dash-server__show_dashboard", json!({}))).await;
        assert_ne!(crossed["result"]["structuredContent"]["tool"], "show_dashboard");
    }

    #[tokio::test]
    async fn end_to_end_call_through_the_proxy_yields_an_mcp_app_frame() {
        let (state, server, _) = fixture().await;
        let called = rpc(
            &state,
            "user-1",
            "tools/call",
            approved("dash-server__show_dashboard", json!({ "range": "7d" })),
        )
        .await;
        assert_eq!(called["result"]["structuredContent"]["rows"], json!([1, 2, 3]));
        assert_eq!(called["result"]["_meta"]["trace"], "t-1");
        // the connector saw its own tool name and its own stored credentials
        assert_eq!(server.called_tools(), ["show_dashboard"]);
        assert!(server.log.lock().unwrap().iter().all(|s| s.auth.as_deref() == Some(&*format!("Bearer {TOKEN}"))));

        // gizzi tags the completed tool part with the proxy server and the namespaced tool
        let part = json!({
            "type": "tool", "callID": "call-7", "tool": "mcp__allternit-connectors__dash-server__show_dashboard",
            "state": { "status": "completed", "input": { "range": "7d" }, "output": "ran show_dashboard",
                "metadata": { "mcp": {
                    "server": PROXY_SERVER_NAME, "tool": "dash-server__show_dashboard",
                    "result": called["result"].clone()
                }}}
        });
        let frame = crate::mcp_apps::app_frame_for_tool_part_with(&state, "user-1", "msg_1", &part, true)
            .await
            .expect("mcp_app frame");
        assert_eq!(frame["type"], "mcp_app");
        assert_eq!(frame["connectorId"], "conn-1");
        assert_eq!(frame["toolName"], "show_dashboard", "namespace resolved back to the connector's tool");
        assert_eq!(frame["toolCallId"], "call-7");
        assert_eq!(frame["html"], APP_HTML);
        assert_eq!(frame["toolInput"]["range"], "7d");
        assert_eq!(frame["toolResult"]["structuredContent"]["rows"], json!([1, 2, 3]));

        // someone else's turn never resolves this user's connector
        assert!(crate::mcp_apps::app_frame_for_tool_part_with(&state, "user-2", "m", &part, true).await.is_none());
        // an unknown namespace yields no app
        let mut bad = part.clone();
        bad["state"]["metadata"]["mcp"]["tool"] = json!("ghost__show_dashboard");
        assert!(crate::mcp_apps::app_frame_for_tool_part_with(&state, "user-1", "m", &bad, true).await.is_none());
    }

    #[tokio::test]
    async fn app_only_and_unknown_tools_are_not_callable_by_the_model() {
        let (state, server, _) = fixture().await;
        let app_only = rpc(&state, "user-1", "tools/call", json!({ "name": "dash-server__refresh_data" })).await;
        assert_eq!(app_only["error"]["data"]["code"], "tool_not_visible_to_model");
        let unknown = rpc(&state, "user-1", "tools/call", json!({ "name": "dash-server__ghost" })).await;
        assert_eq!(unknown["error"]["data"]["code"], "tool_not_found");
        let no_namespace = rpc(&state, "user-1", "tools/call", json!({ "name": "show_dashboard" })).await;
        assert_eq!(no_namespace["error"]["data"]["code"], "tool_not_found");
        assert_eq!(server.called_tools(), Vec::<String>::new());
    }

    #[tokio::test]
    async fn users_only_see_and_reach_their_own_connectors() {
        let (state, server, url) = fixture().await;
        // user-2 has a connector of their own with a different name (same fake server, no token)
        state
            .db
            .connect()
            .unwrap()
            .execute(
                "INSERT INTO mcp_connectors (id, user_id, name, name_id, url) VALUES ('conn-2', 'user-2', 'Theirs', 'theirs', ?1)",
                params![url],
            )
            .unwrap();
        let theirs = rpc(&state, "user-2", "tools/list", json!({})).await;
        // conn-2 has no token, so the fake server rejects it and it contributes nothing — and
        // user-1's tools never appear in user-2's list
        assert_eq!(tool_names(&theirs), Vec::<String>::new());
        let before = server.called_tools().len();
        let crossed = rpc(&state, "user-2", "tools/call", json!({ "name": "dash-server__show_dashboard" })).await;
        assert_eq!(crossed["error"]["data"]["code"], "tool_not_found");
        assert_eq!(server.called_tools().len(), before, "user-1's connector was never contacted for user-2");
        // a user with no connectors at all
        let nobody = rpc(&state, "user-9", "tools/list", json!({})).await;
        assert_eq!(tool_names(&nobody), Vec::<String>::new());
    }

    #[tokio::test]
    async fn resources_read_serves_only_ui_resources_declared_by_a_tool() {
        let (state, _server, _) = fixture().await;
        let read = rpc(&state, "user-1", "resources/read", json!({ "uri": "ui://dash/app" })).await;
        assert_eq!(read["result"]["contents"][0]["text"], APP_HTML);
        assert_eq!(read["result"]["contents"][0]["_meta"]["ui"]["csp"]["connectDomains"][0], "https://api.dash.example");
        for uri in ["ui://other/app", "file:///etc/passwd", "https://x.test"] {
            let r = rpc(&state, "user-1", "resources/read", json!({ "uri": uri })).await;
            assert!(r["error"].is_object(), "{uri}");
        }
        let other_user = rpc(&state, "user-2", "resources/read", json!({ "uri": "ui://dash/app" })).await;
        assert!(other_user["error"].is_object());
    }

    #[tokio::test]
    async fn initialize_ping_unknown_methods_and_notifications() {
        let (state, _server, _) = fixture().await;
        assert_eq!(rpc(&state, "user-1", "initialize", json!({})).await["result"]["serverInfo"]["name"], PROXY_SERVER_NAME);
        assert_eq!(rpc(&state, "user-1", "ping", json!({})).await["result"], json!({}));
        assert_eq!(rpc(&state, "user-1", "prompts/list", json!({})).await["error"]["code"], -32601);
        let note = json!({ "jsonrpc": "2.0", "method": "notifications/initialized" });
        assert!(handle_rpc(&state, &claims("user-1"), &note, true).await.is_none());
    }

    async fn http(state: Arc<AppState>, headers: &[(&str, String)], body: Value) -> StatusCode {
        let mut req = Request::builder().method("POST").uri("/mcp/user-proxy").header("content-type", "application/json");
        for (k, v) in headers {
            req = req.header(*k, v);
        }
        let resp = mcp_user_proxy_router()
            .with_state(state)
            .oneshot(req.body(Body::from(body.to_string())).unwrap())
            .await
            .unwrap();
        let status = resp.status();
        let _ = resp.into_body().collect().await;
        status
    }

    #[tokio::test]
    async fn the_route_demands_a_valid_token_for_this_session() {
        let (state, _server, _) = fixture().await;
        let ping = json!({ "jsonrpc": "2.0", "id": 1, "method": "ping" });
        let token = mint_proxy_token("user-1", "ses_1", None);
        let auth = |t: &str| ("authorization", format!("Bearer {t}"));
        let sid = |s: &str| (SESSION_HEADER, s.to_string());

        assert_eq!(http(state.clone(), &[auth(&token), sid("ses_1")], ping.clone()).await, StatusCode::OK);
        // no token, no session header, wrong session, garbage, a user's ordinary bearer token
        assert_eq!(http(state.clone(), &[sid("ses_1")], ping.clone()).await, StatusCode::UNAUTHORIZED);
        assert_eq!(http(state.clone(), &[auth(&token)], ping.clone()).await, StatusCode::UNAUTHORIZED);
        assert_eq!(http(state.clone(), &[auth(&token), sid("ses_2")], ping.clone()).await, StatusCode::UNAUTHORIZED);
        assert_eq!(http(state.clone(), &[auth("garbage"), sid("ses_1")], ping.clone()).await, StatusCode::UNAUTHORIZED);
        assert_eq!(http(state.clone(), &[auth("a.b.c"), sid("ses_1")], ping.clone()).await, StatusCode::UNAUTHORIZED);
        // notifications are acknowledged
        let note = json!({ "jsonrpc": "2.0", "method": "notifications/initialized" });
        assert_eq!(http(state, &[auth(&token), sid("ses_1")], note).await, StatusCode::ACCEPTED);
    }

    #[tokio::test]
    async fn registration_is_minted_only_for_users_with_connectors() {
        let (state, _server, _) = fixture().await;
        let reg = proxy_registration(&state, "user-1", "ses_1", None).await.expect("registration");
        assert_eq!(reg["server"], PROXY_SERVER_NAME);
        assert_eq!(reg["sessionId"], "ses_1");
        assert!(reg["url"].as_str().unwrap().ends_with("/mcp/user-proxy"));
        let claims = verify_proxy_token(reg["token"].as_str().unwrap(), "ses_1").unwrap();
        assert_eq!(claims.user_id, "user-1");
        assert_eq!(claims.actor, TokenActor::Person);
        assert!(proxy_registration(&state, "user-9", "ses_1", None).await.is_none());
    }

    // ── OAuth refresh ────────────────────────────────────────────────────────

    #[derive(Clone, Default)]
    struct OAuthLog {
        forms: Arc<Mutex<Vec<String>>>,
        refuse: Arc<std::sync::atomic::AtomicBool>,
    }

    fn oauth_routes(log: OAuthLog) -> axum::Router {
        use axum::extract::State;
        axum::Router::new()
            .route(
                "/mcp/.well-known/oauth-authorization-server",
                get(|headers: HeaderMap| async move {
                    let host = headers.get("host").and_then(|h| h.to_str().ok()).unwrap_or("").to_string();
                    Json(json!({ "token_endpoint": format!("http://{host}/oauth-token") }))
                }),
            )
            .route(
                "/oauth-token",
                post(|State(log): State<OAuthLog>, body: String| async move {
                    log.forms.lock().unwrap().push(body);
                    if log.refuse.load(std::sync::atomic::Ordering::SeqCst) {
                        return (StatusCode::BAD_REQUEST, Json(json!({ "error": "invalid_grant" }))).into_response();
                    }
                    Json(json!({ "access_token": TOKEN, "token_type": "Bearer", "expires_in": 3600 })).into_response()
                }),
            )
            // A separate auth server's token endpoint, recorded at OAuth start.
            .route(
                "/as/token",
                post(|State(log): State<OAuthLog>, body: String| async move {
                    log.forms.lock().unwrap().push(format!("AS {body}"));
                    Json(json!({ "access_token": TOKEN, "token_type": "Bearer", "expires_in": 3600 })).into_response()
                }),
            )
            .with_state(log)
    }

    /// A connector whose stored access token expired an hour ago.
    async fn expired_fixture(refuse: bool) -> (Arc<AppState>, crate::mcp_apps::tests::TestServer, OAuthLog) {
        let temp = tempfile::tempdir().unwrap().keep();
        let state = crate::beta_session_routes::tests::test_app_state(&temp).await;
        let log = OAuthLog::default();
        log.refuse.store(refuse, std::sync::atomic::Ordering::SeqCst);
        let (url, server) = spawn_mcp_apps_server_with(oauth_routes(log.clone())).await;
        let conn = state.db.connect().unwrap();
        conn.execute(
            "INSERT INTO mcp_connectors (id, user_id, name, name_id, url, oauth_client_id, oauth_client_secret)
             VALUES ('conn-r', 'user-1', 'Refreshable', 'refreshable', ?1, 'client-1', ?2)",
            params![url, crate::token_crypto::seal("client-secret-1")],
        )
        .unwrap();
        let tokens = json!({
            "access_token": "stale-token", "refresh_token": "refresh-1", "expires_in": 3600,
            "obtained_at": chrono::Utc::now().timestamp() - 7200
        });
        conn.execute(
            "INSERT INTO mcp_oauth_sessions (id, mcp_connector_id, state, tokens, is_authenticated)
             VALUES ('s-r', 'conn-r', 'st-r', ?1, 1)",
            params![crate::token_crypto::seal(&tokens.to_string())],
        )
        .unwrap();
        (state, server, log)
    }

    #[test]
    fn refresh_fixture_shape_is_sane() {
        // token_expiry: obtained_at + expires_in, else the row timestamp
        let tokens = json!({ "expires_in": 100, "obtained_at": 1000 });
        assert_eq!(crate::mcp_apps::token_expiry(&tokens, None), Some(1100));
        let legacy = json!({ "expires_in": "60" });
        assert_eq!(crate::mcp_apps::token_expiry(&legacy, Some("1970-01-01 00:10:00")), Some(660));
        assert_eq!(crate::mcp_apps::token_expiry(&json!({}), Some("1970-01-01 00:10:00")), None);
    }

    #[tokio::test]
    async fn expired_token_is_refreshed_before_the_call_and_stored_sealed() {
        let (state, server, log) = expired_fixture(false).await;
        let list = rpc(&state, "user-1", "tools/list", json!({})).await;
        assert!(tool_names(&list).contains(&"refreshable__show_dashboard".to_string()), "{list}");
        // the connector only ever saw the refreshed token
        assert!(server.log.lock().unwrap().iter().all(|s| s.auth.as_deref() == Some(&*format!("Bearer {TOKEN}"))));
        // a refresh-token grant with the stored client credentials
        let forms = log.forms.lock().unwrap().clone();
        assert_eq!(forms.len(), 1, "one refresh for one expiry");
        assert!(forms[0].contains("grant_type=refresh_token") && forms[0].contains("refresh_token=refresh-1"), "{}", forms[0]);
        assert!(forms[0].contains("client_id=client-1"));
        // the new tokens were written back sealed, keeping the refresh token the server did not rotate
        let stored: String = state
            .db
            .connect()
            .unwrap()
            .query_row("SELECT tokens FROM mcp_oauth_sessions WHERE id = 's-r'", [], |r| r.get(0))
            .unwrap();
        assert!(stored.starts_with("enc:v1:"), "{stored}");
        assert!(!stored.contains(TOKEN));
        let opened: Value = serde_json::from_str(&crate::token_crypto::open(&stored)).unwrap();
        assert_eq!(opened["access_token"], TOKEN);
        assert_eq!(opened["refresh_token"], "refresh-1");
        // a second call within the new lifetime does not refresh again
        rpc(&state, "user-1", "tools/list", json!({})).await;
        assert_eq!(log.forms.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn refresh_uses_the_token_endpoint_recorded_at_oauth_start() {
        let (state, _server, log) = expired_fixture(false).await;
        let conn = state.db.connect().unwrap();
        let url: String = conn.query_row("SELECT url FROM mcp_connectors WHERE id = 'conn-r'", [], |r| r.get(0)).unwrap();
        let origin = url.trim_end_matches("/mcp").to_string();
        conn.execute(
            "UPDATE mcp_oauth_sessions SET metadata = ?1 WHERE id = 's-r'",
            params![json!({ "tokenEndpoint": format!("{origin}/as/token"), "resource": url }).to_string()],
        )
        .unwrap();
        rpc(&state, "user-1", "tools/list", json!({})).await;
        let forms = log.forms.lock().unwrap().clone();
        assert_eq!(forms.len(), 1, "{forms:?}");
        assert!(forms[0].starts_with("AS "), "went to the discovered endpoint instead: {}", forms[0]);
        assert!(forms[0].contains("resource="), "{}", forms[0]);
    }

    #[tokio::test]
    async fn a_managed_connector_is_regranted_on_expiry_and_on_401_with_no_ui() {
        use crate::managed_auth::{session_metadata, tests::FakeCloud, ManagedConfig};
        let (state, _server, log) = expired_fixture(false).await;
        let conn = state.db.connect().unwrap();
        let url: String = conn.query_row("SELECT url FROM mcp_connectors WHERE id = 'conn-r'", [], |r| r.get(0)).unwrap();
        let origin = url.trim_end_matches("/mcp").to_string();
        let cfg = ManagedConfig {
            org_id: "org_A".into(),
            connector_id: "refreshable".into(),
            as_issuer: origin.clone(),
            token_endpoint: format!("{origin}/as/token"),
            resource: url.clone(),
            scopes: vec![],
        };
        conn.execute("UPDATE mcp_oauth_sessions SET metadata = ?1 WHERE id = 's-r'", params![session_metadata("user-1", &cfg).to_string()]).unwrap();
        let fake = Arc::new(FakeCloud {
            owner: Some("user-1".into()),
            configs: json!({ "configs": [] }),
            idjag: (200, json!({ "id_jag": "jag-1", "token_endpoint": cfg.token_endpoint, "client_id": "c1", "client_secret": "s1" })),
            idjag_bodies: Mutex::new(Vec::new()),
        });
        let _cloud = crate::managed_auth::set_test_cloud(fake.clone());

        // Expired: a new ID-JAG and a JWT-bearer grant, never the refresh token.
        let list = rpc(&state, "user-1", "tools/list", json!({})).await;
        assert!(tool_names(&list).contains(&"refreshable__show_dashboard".to_string()), "{list}");
        let forms = log.forms.lock().unwrap().clone();
        assert_eq!(forms.len(), 1, "{forms:?}");
        assert!(forms[0].starts_with("AS ") && forms[0].contains("assertion=jag-1") && forms[0].contains("jwt-bearer"), "{}", forms[0]);
        assert!(!forms[0].contains("refresh_token"));
        assert_eq!(fake.idjag_bodies.lock().unwrap().clone(), vec![json!({ "connector_id": "refreshable", "org_id": "org_A" })]);
        let managed_row: String = conn
            .query_row("SELECT auth_type FROM connector_connections WHERE connector_id = 'refreshable' AND user_id = 'user-1' AND is_default = 1", [], |r| r.get(0))
            .unwrap();
        assert_eq!(managed_row, "managed", "both copies written");

        // Not expired but dead (the server answers 401): re-granted once, the call still works.
        let dead = json!({ "access_token": "dead", "expires_in": 3600, "obtained_at": chrono::Utc::now().timestamp() });
        conn.execute("UPDATE mcp_oauth_sessions SET tokens = ?1 WHERE state = 'managed:conn-r'", params![crate::token_crypto::seal(&dead.to_string())]).unwrap();
        let list = rpc(&state, "user-1", "tools/list", json!({})).await;
        assert!(tool_names(&list).contains(&"refreshable__show_dashboard".to_string()), "{list}");
        assert_eq!(fake.idjag_bodies.lock().unwrap().len(), 2);
    }

    #[tokio::test]
    async fn failed_refresh_reports_connector_unauthorized_without_calling_the_connector() {
        let (state, server, log) = expired_fixture(true).await;
        let called = rpc(&state, "user-1", "tools/call", json!({ "name": "refreshable__show_dashboard" })).await;
        // the listing is what resolves the connector, so the failed one surfaces on call as
        // unauthorized (its tools are simply absent from tools/list)
        let code = called["error"]["data"]["code"].as_str().unwrap_or("").to_string();
        assert_eq!(code, "connector_unauthorized", "{called}");
        assert_eq!(log.forms.lock().unwrap().len(), 1);
        assert_eq!(server.count(), 0, "a token known to be dead is never sent");
        let list = rpc(&state, "user-1", "tools/list", json!({})).await;
        assert!(tool_names(&list).is_empty());
    }

    // ── legacy SSE-only connectors ───────────────────────────────────────────

    /// A pre-2025 HTTP+SSE server: no POST endpoint on `/sse` (405), a stream on GET `/sse`,
    /// JSON-RPC over POST `/message`.
    async fn spawn_legacy_sse_server() -> (String, Arc<Mutex<Vec<(String, Option<String>)>>>) {
        use axum::extract::State;
        let log: Arc<Mutex<Vec<(String, Option<String>)>>> = Arc::default();
        let app = axum::Router::new()
            .route(
                "/sse",
                get(|| async {
                    Response::builder()
                        .header("content-type", "text/event-stream")
                        .body(Body::from_stream(futures::stream::pending::<Result<bytes::Bytes, std::io::Error>>()))
                        .unwrap()
                })
                .post(|| async { StatusCode::METHOD_NOT_ALLOWED }),
            )
            .route(
                "/message",
                post(|State(log): State<Arc<Mutex<Vec<(String, Option<String>)>>>>, headers: HeaderMap, Json(req): Json<Value>| async move {
                    let method = req["method"].as_str().unwrap_or("").to_string();
                    log.lock().unwrap().push((
                        method.clone(),
                        headers.get("authorization").and_then(|v| v.to_str().ok()).map(String::from),
                    ));
                    let Some(id) = req.get("id").cloned() else { return StatusCode::ACCEPTED.into_response() };
                    let result = match method.as_str() {
                        "initialize" => json!({
                            "protocolVersion": "2024-11-05",
                            "capabilities": { "tools": {} },
                            "serverInfo": { "name": "legacy", "version": "1" }
                        }),
                        "tools/list" => json!({ "tools": [
                            { "name": "echo", "description": "Echo", "inputSchema": { "type": "object" } }
                        ]}),
                        "tools/call" => json!({ "content": [{ "type": "text", "text": "legacy echo" }] }),
                        _ => json!({}),
                    };
                    Json(json!({ "jsonrpc": "2.0", "id": id, "result": result })).into_response()
                }),
            )
            .with_state(log.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        (format!("http://{addr}/sse"), log)
    }

    #[tokio::test]
    async fn sse_only_connectors_fall_back_after_streamable_http_answers_405() {
        let temp = tempfile::tempdir().unwrap().keep();
        let state = crate::beta_session_routes::tests::test_app_state(&temp).await;
        let (url, log) = spawn_legacy_sse_server().await;
        let conn = state.db.connect().unwrap();
        conn.execute(
            "INSERT INTO mcp_connectors (id, user_id, name, name_id, url) VALUES ('conn-l', 'user-1', 'Legacy', 'legacy', ?1)",
            params![url],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO mcp_oauth_sessions (id, mcp_connector_id, state, tokens, is_authenticated) VALUES ('s-l', 'conn-l', 'st-l', ?1, 1)",
            params![json!({ "access_token": "legacy-token" }).to_string()],
        )
        .unwrap();

        let direct = crate::mcp_apps::open_session(
            &Connector::for_test("x", "legacy", &url, Some("legacy-token")),
            true,
        )
        .await;
        if let Err(e) = &direct {
            panic!("fallback failed: {} {}", e.code, e.message);
        }
        let list = rpc(&state, "user-1", "tools/list", json!({})).await;
        assert_eq!(tool_names(&list), ["legacy__echo"], "{list}");
        let called = rpc(&state, "user-1", "tools/call", approved("legacy__echo", json!({}))).await;
        assert_eq!(called["result"]["content"][0]["text"], "legacy echo", "{called}");
        // the fallback carried the connector's own token
        let seen = log.lock().unwrap().clone();
        assert!(seen.iter().any(|(m, _)| m == "initialize"));
        assert!(seen.iter().all(|(_, auth)| auth.as_deref() == Some("Bearer legacy-token")), "{seen:?}");
    }

    // ── tokens at rest ───────────────────────────────────────────────────────

    #[tokio::test]
    async fn sealed_and_legacy_plaintext_tokens_both_authenticate() {
        let (state, server, _) = fixture().await;
        // the fixture's row is legacy plaintext JSON: it works as before
        assert!(tool_names(&rpc(&state, "user-1", "tools/list", json!({})).await).contains(&"dash-server__plain".to_string()));

        // re-store the same tokens sealed: same behaviour, and the row no longer shows the token
        let sealed = crate::token_crypto::seal(&json!({ "access_token": TOKEN, "token_type": "Bearer" }).to_string());
        assert!(sealed.starts_with("enc:v1:"), "test key is configured");
        assert!(!sealed.contains(TOKEN));
        state
            .db
            .connect()
            .unwrap()
            .execute("UPDATE mcp_oauth_sessions SET tokens = ?1 WHERE id = 's1'", params![sealed])
            .unwrap();
        let before = server.count();
        assert!(tool_names(&rpc(&state, "user-1", "tools/list", json!({})).await).contains(&"dash-server__plain".to_string()));
        assert!(server.count() > before);

        // a sealed row that cannot be opened is unusable, not a plaintext fallback
        state
            .db
            .connect()
            .unwrap()
            .execute("UPDATE mcp_oauth_sessions SET tokens = 'enc:v1:AAAA:AAAA' WHERE id = 's1'", [])
            .unwrap();
        assert!(tool_names(&rpc(&state, "user-1", "tools/list", json!({})).await).is_empty());
    }

    #[tokio::test]
    async fn legacy_plaintext_secrets_can_be_sealed_in_place_idempotently() {
        let (state, _server, _) = fixture().await;
        let conn = state.db.connect().unwrap();
        conn.execute("UPDATE mcp_connectors SET oauth_client_secret = 'plain-secret' WHERE id = 'conn-1'", []).unwrap();
        let sealed = crate::mcp_routes::seal_legacy_mcp_secrets(&conn).unwrap();
        assert_eq!(sealed, 2, "one token row and one client secret");
        let (tokens, secret): (String, String) = conn
            .query_row(
                "SELECT (SELECT tokens FROM mcp_oauth_sessions WHERE id = 's1'), oauth_client_secret FROM mcp_connectors WHERE id = 'conn-1'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert!(tokens.starts_with("enc:v1:") && secret.starts_with("enc:v1:"));
        assert_eq!(crate::token_crypto::open(&secret), "plain-secret");
        assert_eq!(crate::mcp_routes::seal_legacy_mcp_secrets(&conn).unwrap(), 0, "second run finds nothing");
        // values marked `plain:` while no key was configured are sealed too
        conn.execute("UPDATE mcp_connectors SET oauth_client_secret = 'plain:later-secret' WHERE id = 'conn-1'", []).unwrap();
        assert_eq!(crate::mcp_routes::seal_legacy_mcp_secrets(&conn).unwrap(), 1);
        let secret: String =
            conn.query_row("SELECT oauth_client_secret FROM mcp_connectors WHERE id = 'conn-1'", [], |r| r.get(0)).unwrap();
        assert!(secret.starts_with("enc:v1:"));
        assert_eq!(crate::token_crypto::open(&secret), "later-secret");
        // and the connector still works
        assert!(tool_names(&rpc(&state, "user-1", "tools/list", json!({})).await).contains(&"dash-server__plain".to_string()));
    }

    // ── Team rule gate (team_rules.rs, lane 11) ──────────────────────────────

    use crate::team_rules::APPROVAL_ID_META_KEY;
    use crate::team_store::{AppKind, ApproverKind, BotKind, GrantLevel, RuleInput, RuleOp, ScopeKind};

    /// user-1 is a member of an org owned by `boss`.
    fn team_org(state: &Arc<AppState>) {
        let conn = state.db.connect().unwrap();
        conn.execute("INSERT OR IGNORE INTO organizations (id, name) VALUES ('org-t', 'Org')", []).unwrap();
        for (u, role) in [("boss", "owner"), ("user-1", "member")] {
            conn.execute("INSERT OR IGNORE INTO users (id, email, name) VALUES (?1, ?1 || '@x.test', ?1)", params![u]).unwrap();
            conn.execute("UPDATE users SET organization_id = 'org-t' WHERE id = ?1", params![u]).unwrap();
            conn.execute(
                "INSERT INTO organization_members (id, organization_id, user_id, role) VALUES (?1, 'org-t', ?2, ?3)",
                params![format!("m-{u}"), u, role],
            )
            .unwrap();
        }
    }

    /// "show_dashboard on conn-1 always needs the owner's approval" (the org owner, for a person).
    fn team_rule(state: &Arc<AppState>, tool: &str) {
        let conn = state.db.connect().unwrap();
        crate::team_store::create_rule(
            &conn,
            &RuleInput {
                org_id: Some("org-t".into()),
                owner_user_id: "boss".into(),
                scope_kind: ScopeKind::Org,
                scope_ref: None,
                app_kind: Some(AppKind::Connector),
                app_ref: Some("conn-1".into()),
                tool: tool.into(),
                field: None,
                op: RuleOp::Always,
                value: None,
                unit_label: None,
                approver_kind: ApproverKind::Owner,
                approver_user_id: None,
                enabled: true,
            },
            "boss",
        )
        .unwrap();
    }

    #[tokio::test]
    async fn team_rule_match_returns_owner_approval_required_and_only_the_approvers_approval_for_the_same_args_runs_it() {
        let (state, server, _) = fixture().await;
        team_org(&state);
        team_rule(&state, "show_dashboard");
        let name = "dash-server__show_dashboard";

        // The user's own approval flag is not enough when a rule matches (D8).
        let held = rpc(&state, "user-1", "tools/call", approved(name, json!({ "range": "7d" }))).await;
        let data = &held["error"]["data"];
        assert_eq!(data["code"], "owner_approval_required", "{held}");
        assert_eq!(data["approver"]["user_id"], "boss");
        assert!(data["rule_text"].as_str().unwrap().contains("show dashboard"), "{data}");
        assert!(data["rule_id"].as_str().unwrap().starts_with("arl_"));
        let approval_id = data["approval_id"].as_str().unwrap().to_string();
        {
            let conn = state.db.connect().unwrap();
            let routed = crate::team_store::get_routed_approval(&conn, &approval_id).unwrap().unwrap();
            assert_eq!(routed.user_id.as_deref(), Some("user-1"));
            assert_eq!(routed.routing.approver_user_id.as_deref(), Some("boss"));
            assert_eq!(routed.source, crate::team_rules::ROUTED_SOURCE);
        }
        // The edge is held the same way, on the same pending ask.
        let edge = edge_rpc(&state, "user-1", "tools/call", json!({ "name": name, "arguments": { "range": "7d" } })).await;
        assert_eq!(edge["error"]["data"]["code"], "owner_approval_required");
        assert_eq!(edge["error"]["data"]["approval_id"], approval_id.as_str());

        let with_id = |args: Value| json!({ "name": name, "arguments": args, "_meta": { APPROVED_META_KEY: true, APPROVAL_ID_META_KEY: approval_id } });
        // Named but not approved yet: still held.
        let pending = rpc(&state, "user-1", "tools/call", with_id(json!({ "range": "7d" }))).await;
        assert_eq!(pending["error"]["data"]["code"], "owner_approval_required");
        assert!(server.called_tools().is_empty());

        // The approver approves (the decide route's write).
        state
            .db
            .connect()
            .unwrap()
            .execute("UPDATE cowork_approvals SET dismissed = 1, decision = 'approved' WHERE id = ?1", params![approval_id])
            .unwrap();
        // Changed arguments: not covered, a new ask.
        let changed = rpc(&state, "user-1", "tools/call", with_id(json!({ "range": "30d" }))).await;
        assert_eq!(changed["error"]["data"]["code"], "owner_approval_required");
        assert_ne!(changed["error"]["data"]["approval_id"], approval_id.as_str());
        assert!(server.called_tools().is_empty());
        // Same arguments: runs, once.
        let ok = rpc(&state, "user-1", "tools/call", with_id(json!({ "range": "7d" }))).await;
        assert_eq!(ok["result"]["structuredContent"]["tool"], "show_dashboard", "{ok}");
        assert_eq!(server.called_tools(), ["show_dashboard"]);
        let again = rpc(&state, "user-1", "tools/call", with_id(json!({ "range": "7d" }))).await;
        assert_eq!(again["error"]["data"]["code"], "owner_approval_required");

        // A tool no rule names keeps today's behaviour.
        let ro = rpc(&state, "user-1", "tools/call", json!({ "name": "dash-server__model_only" })).await;
        assert!(ro.get("result").is_some(), "{ro}");
    }

    #[tokio::test]
    async fn team_bot_keeps_ungranted_apps_and_loses_removed_ones() {
        let (state, server, _) = fixture().await;
        {
            let conn = state.db.connect().unwrap();
            conn.execute(
                "INSERT INTO agents (id, user_id, name, model, provider, is_bot, config) VALUES ('bot-1', 'user-1', 'B', 'm', 'p', 1, '{}')",
                [],
            )
            .unwrap();
        }
        // The chat turn's session (`ses_1`, see `claims`) is the bot's.
        state.db.set_session_metadata("ses_1", &json!({ "isBot": true, "agentId": "bot-1" })).unwrap();
        let read = "dash-server__model_only";
        // No level set by the owner yet: today's behaviour.
        assert!(rpc(&state, "user-1", "tools/call", json!({ "name": read })).await.get("result").is_some());

        let conn = state.db.connect().unwrap();
        // A grant for another app leaves this one alone; a removed grant here refuses it.
        crate::team_store::upsert_grant(&conn, BotKind::Agent, "bot-1", AppKind::Connector, "other", GrantLevel::Full, "user-1").unwrap();
        assert!(rpc(&state, "user-1", "tools/call", json!({ "name": read })).await.get("result").is_some());
        crate::team_store::upsert_grant(&conn, BotKind::Agent, "bot-1", AppKind::Connector, "conn-1", GrantLevel::Full, "user-1").unwrap();
        crate::team_store::revoke_grant(&conn, BotKind::Agent, "bot-1", AppKind::Connector, "conn-1").unwrap();
        let refused = rpc(&state, "user-1", "tools/call", json!({ "name": read })).await;
        assert_eq!(refused["error"]["data"]["code"], "no_grant", "{refused}");

        // Browser level: read-only tools only, even with the user's approval.
        crate::team_store::upsert_grant(&conn, BotKind::Agent, "bot-1", AppKind::Connector, "conn-1", GrantLevel::Browser, "user-1").unwrap();
        assert!(rpc(&state, "user-1", "tools/call", json!({ "name": read })).await.get("result").is_some());
        let write = rpc(&state, "user-1", "tools/call", approved("dash-server__plain", json!({}))).await;
        assert_eq!(write["error"]["data"]["code"], "level_read_only", "{write}");
        assert_eq!(server.called_tools(), ["model_only", "model_only", "model_only"], "the refused calls never reached the connector");

        // The person acting as themself (a session that is not the bot's) has no level check.
        crate::team_store::revoke_grant(&conn, BotKind::Agent, "bot-1", AppKind::Connector, "conn-1").unwrap();
        let body = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": approved("dash-server__plain", json!({})) });
        let person = ProxyClaims {
            user_id: "user-1".into(),
            session_id: "ses_person".into(),
            expires_at: i64::MAX,
            actor: TokenActor::Unstated,
        };
        let ran = handle_rpc(&state, &person, &body, true).await.unwrap();
        assert!(ran.get("result").is_some(), "{ran}");
    }

    /// bot-a and bot-b are user-1's bots; bot-x is boss's. One rule, scoped to
    /// bot-b only: `model_only` needs boss's approval.
    fn team_two_bots_and_a_bot_b_rule(state: &Arc<AppState>) {
        team_org(state);
        let conn = state.db.connect().unwrap();
        for (bot, owner) in [("bot-a", "user-1"), ("bot-b", "user-1"), ("bot-x", "boss")] {
            conn.execute(
                "INSERT INTO agents (id, user_id, name, model, provider, is_bot, config) VALUES (?1, ?2, ?1, 'm', 'p', 1, '{}')",
                params![bot, owner],
            )
            .unwrap();
        }
        crate::team_store::create_rule(
            &conn,
            &RuleInput {
                org_id: Some("org-t".into()),
                owner_user_id: "boss".into(),
                scope_kind: ScopeKind::Bot,
                scope_ref: Some(BotKind::Agent.node_ref("bot-b")),
                app_kind: Some(AppKind::Connector),
                app_ref: Some("conn-1".into()),
                tool: "model_only".into(),
                field: None,
                op: RuleOp::Always,
                value: None,
                unit_label: None,
                approver_kind: ApproverKind::User,
                approver_user_id: Some("boss".into()),
                enabled: true,
            },
            "boss",
        )
        .unwrap();
    }

    /// A bot with a seat cap: every write needs the owner's own OK for that call, whatever the
    /// app's mode says. Reads and the owner's other bots are as before.
    #[tokio::test]
    async fn a_seat_capped_bot_asks_before_every_connector_write() {
        let (state, server, _) = fixture().await;
        install(&state, "user-1", "conn-1", "ask_before_important_changes");
        let conn = state.db.connect().unwrap();
        for bot in ["bot-a", "bot-b"] {
            conn.execute("INSERT INTO agents (id, user_id, name, model, provider, is_bot, config) VALUES (?1,'user-1',?1,'m','p',1,'{}')", params![bot]).unwrap();
        }
        conn.execute("INSERT INTO bot_seat_caps (bot_id, owner, mode, per_item_cents, version, created_at, updated_at) VALUES ('bot-a','user-1','limit',100000,1,'t','t')", []).unwrap();
        let as_bot = |bot: &str| ProxyClaims { user_id: "user-1".into(), session_id: "ses_1".into(), expires_at: i64::MAX, actor: TokenActor::Bot(bot.into()) };
        let (write, read) = ("dash-server__show_dashboard", "dash-server__model_only");
        let ask = |bot: &str, method: &str, params: Value| {
            let (state, claims) = (state.clone(), as_bot(bot));
            let body = json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params });
            async move { handle_rpc(&state, &claims, &body, true).await.expect("response") }
        };
        let marked = |list: &Value, tool: &str| {
            list["result"]["tools"].as_array().unwrap().iter().find(|t| t["name"] == tool).unwrap()["_meta"][REQUIRES_CONFIRMATION_META_KEY].as_bool().unwrap()
        };
        let (capped, free) = (ask("bot-a", "tools/list", json!({})).await, ask("bot-b", "tools/list", json!({})).await);
        assert_eq!((marked(&capped, write), marked(&capped, read)), (true, false), "the runtime is told to ask");
        assert_eq!((marked(&free, write), marked(&free, read)), (false, false));

        let held = ask("bot-a", "tools/call", json!({ "name": write, "arguments": {} })).await;
        assert_eq!(held["error"]["data"]["code"], "confirmation_required", "{held}");
        assert!(server.called_tools().is_empty());
        assert!(ask("bot-a", "tools/call", approved(write, json!({}))).await.get("result").is_some());
        assert!(ask("bot-a", "tools/call", json!({ "name": read })).await.get("result").is_some());
        assert!(ask("bot-b", "tools/call", json!({ "name": write, "arguments": {} })).await.get("result").is_some());

        // The bar's review card shows the same ask.
        let preview = |bot: &str, read_only: bool| {
            crate::team_rules::preview_call(&conn, "user-1", Some(bot), AppKind::Connector, "conn-1", "show_dashboard", read_only, &json!({})).unwrap().matches
        };
        assert_eq!(preview("bot-a", false).iter().map(|(r, who)| (r.id.as_str(), who.as_str())).collect::<Vec<_>>(), [("seat_cap:bot-a", "user-1")]);
        assert!(preview("bot-a", true).is_empty() && preview("bot-b", false).is_empty());
    }

    async fn call_as(state: &Arc<AppState>, claims: &ProxyClaims, name: &str) -> Value {
        let body = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": name } });
        handle_rpc(state, claims, &body, true).await.expect("response")
    }

    #[tokio::test]
    async fn team_token_minted_for_bot_b_applies_b_rule_whatever_the_session_metadata_says() {
        let (state, server, _) = fixture().await;
        team_two_bots_and_a_bot_b_rule(&state);
        let read = "dash-server__model_only";
        // The session says it is bot-a's (or, below, nobody's); the token the server minted says bot-b.
        state.db.set_session_metadata("ses_1", &json!({ "isBot": true, "agentId": "bot-a" })).unwrap();
        let reg = proxy_registration(&state, "user-1", "ses_1", Some("bot-b")).await.expect("registration");
        let as_b = verify_proxy_token(reg["token"].as_str().unwrap(), "ses_1").unwrap();
        assert_eq!(as_b.actor, TokenActor::Bot("bot-b".into()));

        let held = call_as(&state, &as_b, read).await;
        assert_eq!(held["error"]["data"]["code"], "owner_approval_required", "{held}");
        assert_eq!(held["error"]["data"]["approver"]["user_id"], "boss");
        let approval_id = held["error"]["data"]["approval_id"].as_str().unwrap().to_string();
        {
            let conn = state.db.connect().unwrap();
            let routed = crate::team_store::get_routed_approval(&conn, &approval_id).unwrap().unwrap();
            assert_eq!(routed.routing.bot_id.as_deref(), Some("bot-b"), "the ask names the claimed bot, not the session's");
        }
        state.db.set_session_metadata("ses_1", &json!({})).unwrap();
        let still = call_as(&state, &as_b, read).await;
        assert_eq!(still["error"]["data"]["code"], "owner_approval_required", "{still}");
        assert!(server.called_tools().is_empty());

        // The claim also wins the other way: a person token is the person even
        // when the session is tagged as bot-b's.
        state.db.set_session_metadata("ses_1", &json!({ "isBot": true, "agentId": "bot-b" })).unwrap();
        let person = ProxyClaims { actor: TokenActor::Person, ..as_b.clone() };
        assert!(call_as(&state, &person, read).await.get("result").is_some());

        // Only the user's own bot goes into the claim: a session tag naming
        // someone else's bot mints a person token.
        let foreign = proxy_registration(&state, "user-1", "ses_1", Some("bot-x")).await.expect("registration");
        assert_eq!(verify_proxy_token(foreign["token"].as_str().unwrap(), "ses_1").unwrap().actor, TokenActor::Person);
    }

    #[tokio::test]
    async fn team_token_without_the_actor_claim_falls_back_to_the_session_bot_tag() {
        let (state, server, _) = fixture().await;
        team_two_bots_and_a_bot_b_rule(&state);
        let read = "dash-server__model_only";
        let old = claims("user-1");
        assert_eq!(old.actor, TokenActor::Unstated);

        // Session tagged as bot-b's: bot-b's rule applies, as before the claim existed.
        state.db.set_session_metadata("ses_1", &json!({ "isBot": true, "agentId": "bot-b" })).unwrap();
        let held = call_as(&state, &old, read).await;
        assert_eq!(held["error"]["data"]["code"], "owner_approval_required", "{held}");
        assert!(server.called_tools().is_empty());

        // Untagged session: the person, whom the bot-b rule does not cover.
        state.db.set_session_metadata("ses_1", &json!({})).unwrap();
        assert!(call_as(&state, &old, read).await.get("result").is_some());
        assert_eq!(server.called_tools(), ["model_only"]);
    }

    // ------------------------------------------------ load_skill (mcp-skills-app run B)

    fn seed_skills(state: &Arc<AppState>, user: &str, prefs: &[(&str, bool)]) {
        use crate::mcp_skills::{seed_for_test, ConnMeta};
        let conns = vec![ConnMeta { id: "conn-1".into(), name: "Nimbrook".into(), prefix: "dash-server".into() }];
        let info = |uri: &str, name: &str| mcp_client::SkillInfo { uri: uri.into(), name: name.into(), description: format!("{name} steps") };
        let skills = vec![("conn-1", vec![info("skill://review/SKILL.md", "review"), info("skill://ship/SKILL.md", "ship")])];
        seed_for_test(state, user, conns, skills, prefs.iter().map(|(k, v)| (k.to_string(), *v)).collect());
    }

    fn skill_tool(list: &Value) -> Option<Value> {
        list["result"]["tools"].as_array().unwrap().iter().find(|t| t["name"] == crate::mcp_skills::LOAD_SKILL_TOOL).cloned()
    }

    fn call_text(v: &Value) -> String {
        v["result"]["content"][0]["text"].as_str().unwrap_or_default().to_string()
    }

    #[tokio::test]
    async fn load_skill_is_listed_for_turns_with_an_enabled_skill_and_never_for_the_edge() {
        let (state, _server, _) = fixture().await;
        seed_skills(&state, "user-1", &[("dash-server:ship", false)]);
        let turn = rpc(&state, "user-1", "tools/list", json!({})).await;
        let tool = skill_tool(&turn).expect("turn gets load_skill");
        let d = tool["description"].as_str().unwrap();
        assert!(d.contains("\ndash-server:review — review steps"));
        assert!(!d.contains("dash-server:ship"), "disabled skills are not listed");
        assert_eq!(tool["_meta"][crate::mcp_skills::SKILLS_META_KEY][0]["from"], "Nimbrook");
        assert_eq!(tool["_meta"][REQUIRES_CONFIRMATION_META_KEY], false);
        // Connector tools are still there and still namespaced.
        assert!(tool_names(&turn).iter().any(|n| n == "dash-server__plain"));

        let edge = edge_rpc(&state, "user-1", "tools/list", json!({})).await;
        assert!(skill_tool(&edge).is_none(), "edge callers never get load_skill");
        let edge_call = edge_rpc(&state, "user-1", "tools/call", json!({ "name": "load_skill", "arguments": { "id": "dash-server:review" } })).await;
        assert!(edge_call.get("error").is_some() || edge_call["result"]["isError"] == true, "{edge_call}");
        assert!(!call_text(&edge_call).starts_with("Skill "));
    }

    #[tokio::test]
    async fn no_load_skill_when_every_skill_is_off() {
        let (state, _server, _) = fixture().await;
        seed_skills(&state, "user-1", &[("dash-server:review", false), ("dash-server:ship", false)]);
        let turn = rpc(&state, "user-1", "tools/list", json!({})).await;
        assert!(skill_tool(&turn).is_none());
    }

    #[tokio::test]
    async fn load_skill_refuses_disabled_unknown_uri_and_other_users_ids() {
        let (state, _server, _) = fixture().await;
        seed_skills(&state, "user-1", &[("dash-server:ship", false)]);
        let call = |user: &'static str, id: &'static str| {
            let state = state.clone();
            async move { rpc(&state, user, "tools/call", json!({ "name": "load_skill", "arguments": { "id": id } })).await }
        };
        for (user, id, code) in [
            ("user-1", "dash-server:ship", "skill_disabled"),
            ("user-1", "dash-server:nope", "skill_not_found"),
            ("user-1", "skill://review/SKILL.md", "skill_not_found"),
            ("user-2", "dash-server:review", "skill_not_found"),
        ] {
            let v = call(user, id).await;
            assert_eq!(v["result"]["isError"], true, "{id}: {v}");
            assert!(call_text(&v).starts_with(&format!("{code}: ")), "{id}: {v}");
        }
    }
}

/// Tasks passthrough and elicitation forwarding against fake legacy upstreams.
#[cfg(test)]
mod tasks_e2e {
    use super::*;
    use axum::body::Body;
    use axum::extract::State as AxState;
    use rusqlite::params;

    #[derive(Clone, Default)]
    struct Fake {
        name: &'static str,
        log: Arc<Mutex<Vec<(String, Value)>>>,
        answer: Arc<Mutex<Option<oneshot::Sender<Value>>>>,
    }

    impl Fake {
        fn methods(&self) -> Vec<String> {
            self.log.lock().unwrap().iter().map(|(m, _)| m.clone()).collect()
        }
        fn params_of(&self, method: &str) -> Vec<Value> {
            self.log.lock().unwrap().iter().filter(|(m, _)| m == method).map(|(_, p)| p.clone()).collect()
        }
    }

    async fn fake_mcp(AxState(fake): AxState<Fake>, Json(req): Json<Value>) -> Response {
        let method = req["method"].as_str().unwrap_or("").to_string();
        fake.log.lock().unwrap().push((method.clone(), req["params"].clone()));
        // gizzi-side answer to the server request this fake sent: no method, an id
        if req.get("method").is_none() {
            if let Some(tx) = fake.answer.lock().unwrap().take() {
                let _ = tx.send(req.clone());
            }
            return StatusCode::ACCEPTED.into_response();
        }
        let Some(id) = req.get("id").cloned() else { return StatusCode::ACCEPTED.into_response() };
        let ok = |result: Value| json!({ "jsonrpc": "2.0", "id": id, "result": result });
        let payload = match method.as_str() {
            "initialize" => ok(json!({
                "protocolVersion": "2025-06-18", "capabilities": { "tools": {} },
                "serverInfo": { "name": fake.name, "version": "1" }
            })),
            "tools/list" => ok(json!({ "tools": [
                { "name": "job", "inputSchema": { "type": "object" }, "annotations": { "readOnlyHint": true } },
                { "name": "ask", "inputSchema": { "type": "object" }, "annotations": { "readOnlyHint": true } }
            ]})),
            "tools/call" if req["params"]["name"] == "job" => ok(json!({
                "resultType": "task", "taskId": format!("{}-task", fake.name), "status": "working",
                "createdAt": "2026-11-24T00:00:00Z", "lastUpdatedAt": "2026-11-24T00:00:00Z", "ttlMs": null
            })),
            "tools/call" => {
                // `ask`: an elicitation on the response stream, then the result once it is answered
                let (tx, rx) = oneshot::channel();
                *fake.answer.lock().unwrap() = Some(tx);
                let asked = json!({ "jsonrpc": "2.0", "id": "srv-1", "method": "elicitation/create",
                    "params": { "mode": "form", "message": "Which name?", "requestedSchema": { "type": "object" } } });
                let reply_id = id.clone();
                let stream = async_stream::stream! {
                    yield Ok::<_, Infallible>(format!("event: message\ndata: {asked}\n\n"));
                    let answer = rx.await.unwrap_or(Value::Null);
                    let result = json!({ "jsonrpc": "2.0", "id": reply_id, "result": {
                        "content": [{ "type": "text", "text": answer["result"].to_string() }] } });
                    yield Ok(format!("event: message\ndata: {result}\n\n"));
                };
                return Response::builder()
                    .header("content-type", "text/event-stream")
                    .body(Body::from_stream(stream))
                    .unwrap();
            }
            "tasks/get" => ok(json!({
                "taskId": req["params"]["taskId"], "status": "completed",
                "createdAt": "2026-11-24T00:00:00Z", "lastUpdatedAt": "2026-11-24T00:00:00Z",
                "result": { "content": [{ "type": "text", "text": format!("done on {}", fake.name) }] }
            })),
            "tasks/cancel" => ok(json!({})),
            other => json!({ "jsonrpc": "2.0", "id": id, "error": { "code": -32601, "message": format!("no {other}") } }),
        };
        (StatusCode::OK, Json(payload)).into_response()
    }

    async fn spawn_fake(name: &'static str) -> (String, Fake) {
        let fake = Fake { name, ..Default::default() };
        let app = Router::new().route("/mcp", post(fake_mcp)).with_state(fake.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        (format!("http://{addr}/mcp"), fake)
    }

    /// user-1 has connectors `con-a` -> fake A and `con-b` -> fake B.
    async fn two_connectors() -> (Arc<AppState>, Fake, Fake) {
        let temp = tempfile::tempdir().unwrap().keep();
        let state = crate::beta_session_routes::tests::test_app_state(&temp).await;
        let (url_a, a) = spawn_fake("alpha").await;
        let (url_b, b) = spawn_fake("beta").await;
        let conn = state.db.connect().unwrap();
        for (id, name_id, url) in [("con-a", "alpha", url_a), ("con-b", "beta", url_b)] {
            conn.execute(
                "INSERT INTO mcp_connectors (id, user_id, name, name_id, url, enabled) VALUES (?1, 'user-1', ?2, ?2, ?3, 1)",
                params![id, name_id, url],
            )
            .unwrap();
        }
        (state, a, b)
    }

    fn tasks_meta() -> Value {
        json!({
            mcp_protocol::META_PROTOCOL_VERSION: mcp_protocol::LATEST,
            mcp_protocol::META_CLIENT_CAPABILITIES: { "extensions": { tasks_ext::TASKS_EXTENSION_ID: {} } },
            APPROVED_META_KEY: true
        })
    }

    async fn turn(state: &Arc<AppState>, method: &str, params: Value, elicit: Option<ElicitBridge>) -> Value {
        let body = json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params });
        dispatch_rpc_with(state, "user-1", RpcCaller::Turn { session_id: "ses_1", actor: &TokenActor::Unstated }, &body, true, elicit)
            .await
            .expect("response")
    }

    #[tokio::test]
    async fn a_task_from_the_upstream_reaches_gizzi_with_a_namespaced_id_and_follow_ups_hit_the_owning_connector() {
        let (state, a, b) = two_connectors().await;
        let created = turn(&state, "tools/call", json!({ "name": "beta__job", "arguments": {}, "_meta": tasks_meta() }), None).await;
        assert_eq!(created["result"]["resultType"], "task");
        assert_eq!(created["result"]["taskId"], "con-b:beta-task", "namespaced so later calls find the connector");

        // tasks/get with the namespaced id: B answers, A is never contacted, the id stays namespaced
        let got = turn(&state, "tasks/get", json!({ "taskId": "con-b:beta-task", "_meta": tasks_meta() }), None).await;
        assert_eq!(got["result"]["status"], "completed");
        assert_eq!(got["result"]["taskId"], "con-b:beta-task");
        assert_eq!(got["result"]["result"]["content"][0]["text"], "done on beta");
        assert_eq!(b.params_of("tasks/get")[0]["taskId"], "beta-task", "the upstream sees its own id");
        assert!(!a.methods().contains(&"tasks/get".to_string()));

        // an id that belongs to nobody (or to another user) is not forwarded anywhere
        let ghost = turn(&state, "tasks/cancel", json!({ "taskId": "con-z:x" }), None).await;
        assert_eq!(ghost["error"]["data"]["code"], "task_not_found");
        assert!(!a.methods().contains(&"tasks/cancel".to_string()) && !b.methods().contains(&"tasks/cancel".to_string()));
    }

    #[tokio::test]
    async fn a_caller_that_did_not_declare_tasks_never_gets_one_and_the_edge_has_no_task_methods() {
        let (state, _a, _b) = two_connectors().await;
        // the fake answers `job` with a task regardless; an undeclared caller gets an error, not a task
        let plain = turn(&state, "tools/call", json!({ "name": "alpha__job", "arguments": {}, "_meta": { APPROVED_META_KEY: true } }), None).await;
        assert!(plain["result"]["taskId"].is_null() && plain["error"].is_object(), "no task for a caller that did not ask: {plain}");
        let body = json!({ "jsonrpc": "2.0", "id": 1, "method": "tasks/get", "params": { "taskId": "con-a:x" } });
        let edge = dispatch_rpc(&state, "user-1", RpcCaller::Edge, &body, true).await.unwrap();
        assert_eq!(edge["error"]["code"], -32601);
    }

    #[tokio::test]
    async fn an_upstream_elicitation_goes_to_gizzi_and_the_answer_returns_to_the_tool() {
        let (state, a, _b) = two_connectors().await;
        let (outbound, mut forwarded) = mpsc::unbounded_channel();
        let bridge = ElicitBridge { user_id: "user-1".into(), outbound, timeout: Duration::from_secs(10) };
        let call = {
            let state = state.clone();
            tokio::spawn(async move {
                turn(&state, "tools/call", json!({ "name": "alpha__ask", "arguments": {}, "_meta": { APPROVED_META_KEY: true } }), Some(bridge)).await
            })
        };
        let asked = tokio::time::timeout(Duration::from_secs(10), forwarded.recv()).await.unwrap().expect("forwarded to gizzi");
        assert_eq!(asked["method"], "elicitation/create");
        assert_eq!(asked["params"]["message"], "Which name?");
        let answer = json!({ "jsonrpc": "2.0", "id": asked["id"], "result": { "action": "accept", "content": { "name": "Ada" } } });
        resolve_server_response("user-2", &answer); // someone else's answer is ignored
        resolve_server_response("user-1", &answer);
        let done = call.await.unwrap();
        let text = done["result"]["content"][0]["text"].as_str().unwrap();
        assert!(text.contains("accept") && text.contains("Ada"), "upstream got gizzi's answer: {text}");
        assert!(a.methods().contains(&"tools/call".to_string()));
    }

    #[tokio::test]
    async fn without_an_elicitation_bridge_the_upstream_is_declined() {
        let (state, _a, _b) = two_connectors().await;
        let done = turn(&state, "tools/call", json!({ "name": "alpha__ask", "arguments": {}, "_meta": { APPROVED_META_KEY: true } }), None).await;
        assert!(done["result"]["content"][0]["text"].as_str().unwrap().contains("decline"), "{done}");
    }
}
