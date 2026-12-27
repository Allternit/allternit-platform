//! Allternit-owned connector standard — catalog + connection engine.
//!
//! Reuses the existing in-process design catalog (`assets/open-design/connectors.json`)
//! and layers owned auth metadata (`assets/connectors.meta.json`) on top. The
//! curated 3 (github/notion/slack — the explicit meta entries) connect/execute
//! entirely in-process: local_cli (e.g. `gh`), api_key, oauth2 PKCE/loopback,
//! device_flow, with tokens sealed by `token_crypto.rs` in `connector_connections`
//! (V16, backend='rust_native'). Every other catalog id is served by the
//! vendored open-connector sidecar (`services/open-connector`) through
//! `crate::open_connector_proxy`: the sidecar holds the real credential in its
//! own encrypted SQLite and Rust keeps only an index row (backend='open_connector',
//! V17, tokens NULL). Connection state for both backends lives in
//! `connector_connections`, scoped by (connector_id, user_id, account_key): a user can
//! connect several accounts of one connector (V278), one of them the default. A third
//! backend, `allternit_native`, marks the Allternit Mail connector: its row is
//! index-only like the sidecar rows, but the credential is the per-agent
//! mailflare key sealed in `agent_identity_channels`, and its MCP tools
//! (`allternit_mail.*`) are served in-process on the internal MCP endpoint.

use axum::{
    extract::{Path, Query, State},
    http::StatusCode,
    response::{Html, IntoResponse},
    routing::{delete, get, patch, post, put},
    Json, Router,
};
use rusqlite::params;
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use crate::auth::get_user;
use crate::AppState;

const CATALOG_JSON: &str = include_str!("../assets/open-design/connectors.json");
const META_JSON: &str = include_str!("../assets/connectors.meta.json");

fn catalog() -> &'static Value {
    static C: std::sync::OnceLock<Value> = std::sync::OnceLock::new();
    C.get_or_init(|| {
        serde_json::from_str(CATALOG_JSON).unwrap_or_else(|_| json!({"connectors": []}))
    })
}

fn meta() -> &'static Value {
    static M: std::sync::OnceLock<Value> = std::sync::OnceLock::new();
    M.get_or_init(|| serde_json::from_str(META_JSON).unwrap_or_else(|_| json!({})))
}

/// Owned auth mapping for a connector: explicit `assets/connectors.meta.json`
/// entry if present, otherwise a synthesized Allternit-owned OAuth2 mapping.
/// Synthesis NEVER invents a provider base_url or OAuth endpoints — those only
/// exist when an explicit meta entry (or a future curated mapping) supplies them.
/// What synthesis guarantees for all 181: a concrete owned auth method + the exact
/// one-click-config knob (`ALLTERNIT_<ID>_CLIENT_ID`), so Connect never answers
/// "not supported"; it answers "register the Allternit OAuth app once (this env)".
fn synthesize_meta(id: &str) -> Value {
    let env = format!(
        "ALLTERNIT_{}_CLIENT_ID",
        id.to_uppercase().replace('-', "_")
    );
    json!({
        "auth_type": "oauth2",
        "tier": 2,
        "mcp_backed": false,
        "connectable": true,
        "synthesized": true,
        "oauth2": { "pkce": false },
        "setup_env": env
    })
}

fn meta_for(id: &str) -> Value {
    meta()
        .get(id)
        .cloned()
        .unwrap_or_else(|| synthesize_meta(id))
}

fn catalog_connectors() -> Vec<Value> {
    catalog()
        .get("connectors")
        .and_then(|c| c.as_array())
        .cloned()
        .unwrap_or_default()
}

fn find_catalog(id: &str) -> Option<Value> {
    catalog_connectors()
        .into_iter()
        .find(|c| c.get("id").and_then(|i| i.as_str()) == Some(id))
}

/// A catalog app's own name (`gmail` is Gmail).
pub(crate) fn connector_name(id: &str) -> Option<String> {
    find_catalog(id)?["name"].as_str().map(str::to_string)
}

pub fn connector_router() -> Router<Arc<AppState>> {
    // NOTE: `/connectors/oauth/callback` is intentionally NOT mounted here.
    // An OAuth provider's browser redirect cannot carry a Clerk JWT, so the
    // callback lives in the public router (`connector_public_router`, mounted
    // unauthenticated in main.rs) alongside the sidecar's `/oauth/callback`.
    Router::new()
        .merge(crate::github_ci::router())
        .route("/connectors", get(list_connectors))
        .route("/connectors/setup-status", get(connectors_setup_status))
        .route("/connectors/mcp", post(mcp_proxy))
        .route("/connectors/mail-asks", get(crate::mail_connector_bridge::list_asks_route))
        .route("/connectors/mail-asks/:ask_id/close", post(crate::mail_connector_bridge::close_ask_route))
        .route("/connectors/:id", get(get_connector))
        .route("/connectors/:id/connect", post(connect_connector))
        .route("/connectors/:id/refresh", post(refresh_connector))
        .route("/connectors/:id/poll", post(poll_device))
        .route("/connectors/:id/execute", post(execute_connector))
        .route("/connectors/:id/disconnect", delete(disconnect_connector))
        .route("/connectors/:id/accounts", get(list_accounts_route))
        .route("/managed-auth/configs", get(managed_configs_route))
        .route("/managed-auth/id-jag", post(managed_idjag_route))
        .route(
            "/connectors/:id/accounts/:conn_id",
            patch(update_account_route).delete(delete_account_route),
        )
        .route(
            "/connectors/:id/accounts/:conn_id/access",
            put(crate::mail_connector_bridge::set_access_route),
        )
}

/// Unified MCP surface: one endpoint (`/api/v1/connectors/mcp`, Clerk-
/// authenticated, same as every other route in this router) exposing every
/// sidecar-backed connector to any MCP-capable agent host, instead of each
/// consumer having to know Allternit's bespoke REST shapes. Proxies straight
/// to the sidecar's own `/mcp` (stateless JSON-RPC — see
/// `open_connector_proxy::proxy_mcp`); the curated 3 (github/notion/slack)
/// are NOT reachable through this surface, only through the REST routes
/// above — they never went through the sidecar to begin with.
///
/// Both entry points are MCP servers built on `mcp-protocol` (dual-era:
/// `initialize`, `server/discover`, `ping` and notifications answered here;
/// list results in canonical order; modern results decorated). The sidecar is
/// reached through the `mcp-client` crate.
async fn mcp_proxy(
    State(state): State<Arc<AppState>>,
    headers: axum::http::HeaderMap,
    Json(body): Json<Value>,
) -> impl IntoResponse {
    let user_id = caller(&headers);
    let bot_conn = bot_connection_header(&headers);
    let bot_id = crate::mail_connector_bridge::bot_header(&headers);
    serve_connectors_mcp(&headers, body, |body| async move {
        let held = match crate::seat_caps::connector_gate(&state.db, &user_id, &body).await {
            crate::seat_caps::Gate::Open(held) => held,
            crate::seat_caps::Gate::Refused(answer) => return Ok(answer),
        };
        if let Some(resp) = handle_meetings_mcp(&state, &body).await {
            held.settle(&state.db, crate::seat_caps::outcome_of(Some(&resp))).await;
            return Ok(resp);
        }
        let is_list = body.get("method").and_then(|m| m.as_str()) == Some("tools/list");
        let resp = proxy_mcp_value(&state.db, user_id, body, bot_conn, bot_id).await;
        let outcome = crate::seat_caps::outcome_of(resp.as_ref().ok());
        held.settle(&state.db, outcome).await;
        let mut resp = resp?;
        if is_list {
            crate::meetings_mcp::extend_list(&mut resp);
        }
        Ok(resp)
    })
    .await
}

/// `meetings__*` tools (docs/meetings/CONTRACT.md section 8): a `tools/call` is answered here with this
/// runtime's device token against cloud-api; `tools/list` gets the tools appended by the callers.
async fn handle_meetings_mcp(state: &Arc<AppState>, body: &Value) -> Option<Value> {
    if body.get("method").and_then(|m| m.as_str()) != Some("tools/call") {
        return None;
    }
    let name = body.get("params").and_then(|p| p.get("name")).and_then(|n| n.as_str())?;
    if !crate::meetings_mcp::is_tool(name) {
        return None;
    }
    let args = body.get("params").and_then(|p| p.get("arguments")).cloned().unwrap_or_else(|| json!({}));
    let id = body.get("id").cloned().unwrap_or(Value::Null);
    let base = state.config.cloud_api_url().unwrap_or_else(crate::phone_sync::cloud_base);
    let token = crate::phone_sync::runtime_bearer();
    Some(crate::meetings_mcp::call_rpc(&base, token.as_deref(), &id, name, &args).await)
}

fn connectors_server_spec() -> mcp_protocol::ServerSpec {
    mcp_protocol::ServerSpec {
        name: "allternit-connectors",
        version: env!("CARGO_PKG_VERSION"),
        capabilities: json!({ "tools": { "listChanged": false } }),
        instructions: None,
    }
}

/// The MCP server front shared by `/connectors/mcp` and
/// `/internal/connectors/mcp`: header checks, era, preflight, then
/// `dispatch` (a JSON-RPC response envelope, or an HTTP error response for
/// a sidecar outage), then `finish` + the spec's HTTP status.
async fn serve_connectors_mcp<F, Fut>(headers: &axum::http::HeaderMap, body: Value, dispatch: F) -> axum::response::Response
where
    F: FnOnce(Value) -> Fut,
    Fut: std::future::Future<Output = Result<Value, axum::response::Response>>,
{
    let h = |name: &str| headers.get(name).and_then(|v| v.to_str().ok());
    let id = body.get("id").cloned().unwrap_or(Value::Null);
    let Some(method) = body.get("method").and_then(|m| m.as_str()).map(str::to_string) else {
        return (StatusCode::BAD_REQUEST, Json(mcp_protocol::rpc_err(&id, -32600, "Invalid Request: no method"))).into_response();
    };
    let params = body.get("params").cloned().unwrap_or_else(|| json!({}));
    if let Some(err) = mcp_protocol::check_headers(&id, &method, &params, h("mcp-method"), h("mcp-name")) {
        return (StatusCode::BAD_REQUEST, Json(err)).into_response();
    }
    let spec = connectors_server_spec();
    let era = mcp_protocol::Era::of(&method, &params, h("mcp-protocol-version"));
    let modern = era.is_modern();
    let reply = |v: Value| {
        let status = StatusCode::from_u16(mcp_protocol::http_status(modern, &v)).unwrap_or(StatusCode::OK);
        (status, Json(v)).into_response()
    };
    if let Some(done) = mcp_protocol::preflight(&spec, &era, &id, &method) {
        if done.is_null() {
            return StatusCode::ACCEPTED.into_response();
        }
        return reply(done);
    }
    if body.get("id").is_none() {
        return StatusCode::ACCEPTED.into_response();
    }
    match dispatch(body).await {
        Ok(response) => reply(mcp_protocol::finish(&spec, &era, &method, response)),
        Err(http_error) => http_error,
    }
}

/// Prefix of cloud-issued runtime-device tokens, mirroring
/// `DEVICE_TOKEN_PREFIX` in allternit-cloud-api's runtime_pairing.rs and what
/// gizzi-code's pairing service sends (`Authorization: Bearer
/// allternit_runtime_…`).
pub(crate) const DEVICE_TOKEN_PREFIX: &str = "allternit_runtime_";

const DEVICE_TOKEN_CACHE_TTL: Duration = Duration::from_secs(300);

struct CachedDeviceUser {
    identity: DeviceIdentity,
    valid_until: Instant,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct DeviceIdentity {
    pub user_id: String,
    pub email: Option<String>,
    /// `(organization_id, role)` pairs from the owner's Clerk memberships,
    /// as reported by the cloud-api. Empty when the cloud-api did not (or
    /// could not) supply them.
    pub organizations: Vec<(String, String)>,
}

impl DeviceIdentity {
    /// The owner's role in `organization_id`, if the cloud-api reported one.
    pub fn role_in(&self, organization_id: &str) -> Option<&str> {
        self.organizations
            .iter()
            .find(|(id, _)| id == organization_id)
            .map(|(_, role)| role.as_str())
    }
}

/// Parse the verify-token response's `organizations: [{id, role}]`;
/// malformed entries are skipped.
fn parse_device_organizations(body: &Value) -> Vec<(String, String)> {
    body.get("organizations")
        .and_then(|v| v.as_array())
        .map(|rows| {
            rows.iter()
                .filter_map(|row| {
                    let id = row.get("id")?.as_str().filter(|s| !s.is_empty())?;
                    let role = row.get("role")?.as_str().filter(|s| !s.is_empty())?;
                    Some((id.to_string(), role.to_string()))
                })
                .collect()
        })
        .unwrap_or_default()
}

fn device_token_cache() -> &'static Mutex<HashMap<String, CachedDeviceUser>> {
    static CACHE: OnceLock<Mutex<HashMap<String, CachedDeviceUser>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn cached_device_identity(token: &str) -> Option<DeviceIdentity> {
    let cache = device_token_cache().lock().ok()?;
    let entry = cache.get(token)?;
    (Instant::now() < entry.valid_until).then(|| entry.identity.clone())
}

fn remember_device_identity(token: &str, identity: DeviceIdentity) {
    if let Ok(mut cache) = device_token_cache().lock() {
        let now = Instant::now();
        cache.retain(|_, entry| now < entry.valid_until);
        cache.insert(
            token.to_string(),
            CachedDeviceUser {
                identity,
                valid_until: now + DEVICE_TOKEN_CACHE_TTL,
            },
        );
    }
}

/// How long a device's last successful verification is trusted while the
/// cloud-api cannot be reached (network/DNS failure, 5xx, 429). A token the
/// cloud-api *rejects* is never covered by this.
const DEVICE_TOKEN_OFFLINE_GRACE_SECS: u64 = 7 * 24 * 3600;
const DEVICE_IDENTITY_FILE: &str = "device-identity-cache.json";

fn token_key(token: &str) -> String {
    use sha2::{Digest, Sha256};
    hex::encode(Sha256::digest(token.as_bytes()))
}

fn unix_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Persist the last successful verification (keyed by the token's SHA-256,
/// never the token) so a restart during a cloud outage doesn't lock the
/// owner out of their own local runtime.
fn persist_device_identity(data_dir: &std::path::Path, token: &str, identity: &DeviceIdentity) {
    let path = data_dir.join(DEVICE_IDENTITY_FILE);
    let mut all: serde_json::Map<String, Value> = std::fs::read(&path)
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default();
    let now = unix_now();
    all.retain(|_, v| {
        v.get("verified_at")
            .and_then(|t| t.as_u64())
            .is_some_and(|t| now.saturating_sub(t) < DEVICE_TOKEN_OFFLINE_GRACE_SECS)
    });
    let orgs: Vec<Value> = identity
        .organizations
        .iter()
        .map(|(id, role)| json!({ "id": id, "role": role }))
        .collect();
    all.insert(
        token_key(token),
        json!({ "userId": identity.user_id, "email": identity.email, "organizations": orgs, "verified_at": now }),
    );
    if let Ok(bytes) = serde_json::to_vec(&Value::Object(all)) {
        let tmp = path.with_extension("json.tmp");
        if std::fs::write(&tmp, bytes).is_ok() {
            let _ = std::fs::rename(&tmp, &path);
        }
    }
}

/// The persisted identity for `token`, if verified within the grace window.
fn offline_device_identity(data_dir: &std::path::Path, token: &str) -> Option<DeviceIdentity> {
    let all: serde_json::Map<String, Value> =
        serde_json::from_slice(&std::fs::read(data_dir.join(DEVICE_IDENTITY_FILE)).ok()?).ok()?;
    let row = all.get(&token_key(token))?;
    let verified_at = row.get("verified_at")?.as_u64()?;
    if unix_now().saturating_sub(verified_at) >= DEVICE_TOKEN_OFFLINE_GRACE_SECS {
        return None;
    }
    let user_id = row.get("userId")?.as_str().filter(|s| !s.is_empty())?.to_string();
    Some(DeviceIdentity {
        user_id,
        email: row.get("email").and_then(|v| v.as_str()).map(str::to_string),
        organizations: parse_device_organizations(row),
    })
}

/// In-memory, then on-disk last-known-good identity: only for "the cloud-api
/// could not answer", never for a rejection.
fn fallback_device_identity(state: &AppState, token: &str) -> Option<DeviceIdentity> {
    cached_device_identity(token).or_else(|| {
        let identity = offline_device_identity(&state.data_dir, token)?;
        tracing::warn!("cloud-api unreachable; using this device's last verified identity");
        Some(identity)
    })
}

pub(crate) fn device_token_from_headers(headers: &axum::http::HeaderMap) -> Option<&str> {
    headers
        .get(axum::http::header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .filter(|v| v.starts_with(DEVICE_TOKEN_PREFIX))
}

/// Verify a cloud-issued runtime-device token by introspecting it against
/// allternit-cloud-api (`POST /api/v1/runtime-devices/verify-token`) — the
/// `runtime_devices` registry lives in that service's database, so a network
/// introspection call is the honest minimal path. Returns the device owner's
/// user_id; the token-derived identity always wins over any caller-asserted
/// `x-allternit-user-id` header. Fails closed: 401 on rejection, 502 when
/// the cloud-api itself is unreachable or answers garbage.
pub(crate) async fn verify_runtime_device_token(
    state: &AppState,
    token: &str,
) -> Result<DeviceIdentity, axum::response::Response> {
    // Fail closed: without a configured cloud-api URL there is no way to
    // verify a device token, so it cannot authenticate anything.
    if let Some(identity) = cached_device_identity(token) {
        return Ok(identity);
    }

    let Some(base) = state.config.cloud_api_url() else {
        return Err((
            StatusCode::UNAUTHORIZED,
            Json(json!({
                "error": "unauthorized",
                "message": "runtime-device tokens are not verifiable: no cloud-api URL configured",
            })),
        )
            .into_response());
    };
    let url = format!(
        "{}/api/v1/runtime-devices/verify-token",
        base.trim_end_matches('/')
    );
    let resp = match crate::net_client::client()
        .post(&url)
        .bearer_auth(token)
        .timeout(std::time::Duration::from_secs(5))
        .send()
        .await
    {
        Ok(resp) => resp,
        Err(e) => {
            if let Some(identity) = fallback_device_identity(state, token) {
                return Ok(identity);
            }
            return Err((
                StatusCode::BAD_GATEWAY,
                Json(json!({
                    "error": "cloud_api_unavailable",
                    "message": format!("cloud-api token introspection unavailable: {}", e),
                })),
            )
                .into_response());
        }
    };

    if !resp.status().is_success() {
        // Rate-limit / cloud 5xx is not "this runtime is revoked". Reuse a
        // recent successful verify so chat does not 401-loop.
        if resp.status() == StatusCode::TOO_MANY_REQUESTS || resp.status().is_server_error() {
            if let Some(identity) = fallback_device_identity(state, token) {
                return Ok(identity);
            }
            return Err((
                StatusCode::BAD_GATEWAY,
                Json(json!({
                    "error": "cloud_api_unavailable",
                    "message": format!("cloud-api token introspection {}", resp.status()),
                })),
            )
                .into_response());
        }
        return Err((
            StatusCode::UNAUTHORIZED,
            Json(json!({"error": "unauthorized"})),
        )
            .into_response());
    }
    let body = resp.json::<Value>().await.map_err(|e| {
        (
            StatusCode::BAD_GATEWAY,
            Json(json!({
                "error": "cloud_api_unavailable",
                "message": format!("cloud-api introspection decode failed: {}", e),
            })),
        )
            .into_response()
    })?;
    let user_id = body
        .get("userId")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .ok_or_else(|| {
            (
                StatusCode::BAD_GATEWAY,
                Json(json!({
                    "error": "cloud_api_unavailable",
                    "message": "cloud-api introspection response missing userId",
                })),
            )
                .into_response()
        })?;
    let email = body
        .get("email")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty() && s.contains('@'))
        .map(str::to_string);
    let identity = DeviceIdentity {
        user_id,
        email,
        organizations: parse_device_organizations(&body),
    };
    remember_device_identity(token, identity.clone());
    persist_device_identity(&state.data_dir, token, &identity);
    Ok(identity)
}

/// Headless variant of the MCP proxy for peer services with no Clerk session —
/// the local gizzi daemon's MCP client during an agent run. Mounted on the
/// public router via `internal_routes` (`/internal/connectors/mcp`). Two
/// credentials are accepted, checked in this order:
///
/// 1. A cloud-issued runtime-device token (`Authorization: Bearer
///    allternit_runtime_…`), introspected against allternit-cloud-api. The
///    alias user is the device's registered owner — the token-derived
///    identity wins over any caller-asserted header.
/// 2. The internal service token (`internal_auth::require_internal_token`),
///    the same peer-service trust model the ACU gateway uses for
///    `/internal/*`; the user is named explicitly via `x-allternit-user-id`,
///    which is only meaningful because the internal token already
///    authenticated the *service*.
///
/// Anything else is 401 — there is no silent admin bypass.
///
/// The `allternit_mail.*` tools are answered in-process (they are not sidecar
/// tools): `tools/list` merges them into the sidecar's list, and
/// `tools/call` dispatches to `agent_email_routes::call_mail_mcp_tool` with
/// the user_id resolved above.
pub async fn mcp_proxy_internal(
    State(state): State<Arc<AppState>>,
    headers: axum::http::HeaderMap,
    peer: Option<axum::extract::ConnectInfo<std::net::SocketAddr>>,
    Json(body): Json<Value>,
) -> impl IntoResponse {
    let user_id = if let Some(token) = device_token_from_headers(&headers) {
        let token = token.to_string();
        match verify_runtime_device_token(&state, &token).await {
            Ok(identity) => identity.user_id,
            Err(resp) => return resp,
        }
    } else {
        if let Err(status) = crate::internal_auth::require_internal_token(&headers, peer, &state) {
            return (status, Json(json!({"error": "unauthorized"}))).into_response();
        }
        let user_id = headers
            .get("x-allternit-user-id")
            .and_then(|v| v.to_str().ok())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        match user_id {
            Some(user_id) => user_id,
            None => {
                return (
                    StatusCode::BAD_REQUEST,
                    Json(json!({"error": "x-allternit-user-id header is required"})),
                )
                    .into_response()
            }
        }
    };

    // Allternit Mail is served in-process, not by the sidecar: intercept its
    // tools here (ownership is enforced against the authenticated user_id
    // inside the tool handlers, same as the REST surface).
    let bot_conn = bot_connection_header(&headers);
    let bot_id = crate::mail_connector_bridge::bot_header(&headers);
    serve_connectors_mcp(&headers, body, |body| async move {
        // A capped bot's writes need its owner's approval of that exact call.
        let held = match crate::seat_caps::connector_gate(&state.db, &user_id, &body).await {
            crate::seat_caps::Gate::Open(held) => held,
            crate::seat_caps::Gate::Refused(answer) => return Ok(answer),
        };
        let resp = if let Some(resp) = handle_meetings_mcp(&state, &body).await {
            Ok(resp)
        } else if let Some(resp) = handle_allternit_mail_mcp(&state, &user_id, &body).await {
            Ok(resp)
        } else {
            proxy_mcp_value(&state.db, user_id, body, bot_conn, bot_id).await
        };
        let outcome = crate::seat_caps::outcome_of(resp.as_ref().ok());
        held.settle(&state.db, outcome).await;
        resp
    })
    .await
}

/// Serve the `allternit_mail.*` tools on the internal MCP endpoint. Returns
/// `None` (caller should proxy to the sidecar) for anything that isn't a
/// `tools/list` or an `allternit_mail.*` `tools/call`; otherwise the JSON-RPC
/// response envelope.
async fn handle_allternit_mail_mcp(
    state: &Arc<AppState>,
    user_id: &str,
    body: &Value,
) -> Option<Value> {
    let method = body.get("method").and_then(|m| m.as_str())?;
    let id = body.get("id").cloned().unwrap_or(Value::Null);
    let rpc_ok = |result: Value| json!({ "jsonrpc": "2.0", "id": id, "result": result });
    // MCP tool results carry payloads as text content; handler errors map to
    // isError:true (JSON-RPC 200), so MCP clients surface them as tool errors.
    let rpc_tool = |out: Result<Value, (StatusCode, Json<Value>)>| match out {
        Ok(payload) => rpc_ok(json!({
            "content": [{ "type": "text", "text": payload.to_string() }],
            "isError": false,
        })),
        Err((_, Json(e))) => rpc_ok(json!({
            "content": [{ "type": "text", "text": e.to_string() }],
            "isError": true,
        })),
    };

    match method {
        "tools/list" => {
            // Merge with the sidecar's own tools when reachable; the
            // allternit_mail tools must stay listed even when it is down.
            let mut tools = match crate::open_connector_proxy::proxy_mcp(user_id, body.clone()).await
            {
                Ok(resp) => resp
                    .get("result")
                    .and_then(|r| r.get("tools"))
                    .and_then(|t| t.as_array())
                    .cloned()
                    .unwrap_or_default(),
                Err(_) => Vec::new(),
            };
            add_account_param(&mut tools);
            if let Some(own) = crate::agent_email_routes::mail_mcp_tools().as_array() {
                tools.extend(own.iter().cloned());
            }
            tools.extend(crate::phone_outbound::mcp_tools(&state.db, user_id));
            // Native Bridge: flag on and a paired phone reporting `messages`.
            tools.extend(crate::phone_messages::mcp_tools(user_id).await);
            if !user_id.starts_with("platform:") {
                tools.extend(crate::people::mcp_tools());
            }
            tools.extend(crate::platform_tools::mcp_tools(user_id));
            tools.extend(crate::messages_mac::mcp_tools(&state.db, user_id));
            tools.extend(crate::meetings_mcp::tools());
            mcp_protocol::ordering::sort_tools(&mut tools);
            Some(rpc_ok(json!({ "tools": tools })))
        }
        "tools/call" => {
            let name = body
                .get("params")
                .and_then(|p| p.get("name"))
                .and_then(|n| n.as_str())
                .unwrap_or("");
            let phone = crate::phone_outbound::is_tool(name);
            let phone_msgs = crate::phone_messages::is_tool(name);
            let people = crate::people::is_tool(name);
            let platform = crate::platform_tools::is_tool(name);
            let messages = crate::messages_mac::is_tool(name);
            if !phone && !phone_msgs && !people && !platform && !messages && !name.starts_with("allternit_mail.") {
                return None;
            }
            let args = body
                .get("params")
                .and_then(|p| p.get("arguments"))
                .cloned()
                .unwrap_or_else(|| json!({}));
            if phone {
                // The calling session (set by gizzi) names the acting bot and goes on held calls' approvals.
                let meta = body.get("params").and_then(|p| p.get("_meta"));
                return Some(rpc_tool(crate::phone_outbound::call_mcp_tool(state, user_id, name, args, meta).await));
            }
            if phone_msgs {
                // Who asks comes from the session (set by gizzi), never `arguments`.
                let meta = body.get("params").and_then(|p| p.get("_meta"));
                let env = crate::phone_messages::call_mcp_tool(state, user_id, name, args, meta, None).await;
                return Some(rpc_tool(Ok::<Value, (StatusCode, Json<Value>)>(env)));
            }
            if people && user_id.starts_with("platform:") {
                // A Platform API project runtime holds many accounts' people; these
                // tools can't tell which account is asking, so they never run there.
                return Some(rpc_tool(Err::<Value, _>((StatusCode::FORBIDDEN, Json(json!({ "error": "people_tool", "message": "People tools aren't available to hosted agents." }))))));
            }
            if messages {
                let meta = body.get("params").and_then(|p| p.get("_meta"));
                return Some(rpc_tool(crate::messages_mac::call_mcp_tool(&state.db, user_id, name, args, meta).await));
            }
            if platform {
                // The calling session (set by gizzi) names the agent; never the model's input.
                let meta = body.get("params").and_then(|p| p.get("_meta"));
                return Some(rpc_tool(crate::platform_tools::call_mcp_tool(&state.db, user_id, name, args, meta).await));
            }
            if people {
                let out = crate::people::call_mcp_tool(&state.db, user_id, name, &args)
                    .map_err(|m| (StatusCode::BAD_REQUEST, Json(json!({ "error": "people_tool", "message": m }))));
                return Some(rpc_tool(out));
            }
            Some(rpc_tool(
                crate::agent_email_routes::call_mail_mcp_tool(state, user_id, name, args).await,
            ))
        }
        _ => None,
    }
}

/// Header a bot turn's runtime sets to the bot's connector binding
/// `connectionId`: the account to use when a tool call names no `account`.
fn bot_connection_header(headers: &axum::http::HeaderMap) -> Option<String> {
    headers
        .get("x-allternit-connection-id")
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

/// Offer the optional `account` argument on every sidecar tool, so a model
/// with several accounts connected can pick one.
fn add_account_param(tools: &mut [Value]) {
    for tool in tools {
        let Some(schema) = tool.get_mut("inputSchema").and_then(|s| s.as_object_mut()) else {
            continue;
        };
        let props = schema
            .entry("properties")
            .or_insert_with(|| json!({}));
        if let Some(props) = props.as_object_mut() {
            props.entry("account").or_insert_with(|| {
                json!({
                    "type": "string",
                    "description": "Which connected account to use, by email or name. Omit for the default.",
                })
            });
        }
    }
}

/// For a `tools/call`: take the model's `account` argument out of the call
/// (the sidecar's tools do not know it) and resolve the sidecar connection
/// name it, else the bot binding's `connection_id`, else the default account
/// maps to. Anything else runs as the user's default connection.
async fn mcp_call_alias(
    db: &crate::db::DbHandle,
    user_id: &str,
    body: &mut Value,
    bot_conn: Option<&str>,
) -> Result<String, (StatusCode, Json<Value>)> {
    if body.get("method").and_then(|m| m.as_str()) != Some("tools/call") {
        return Ok(user_id.to_string());
    }
    // `execute_action` / `read_action` name the connector in `actionId`, other
    // sidecar tools in their own name (`<service>.<action>`).
    let service = crate::mail_connector_bridge::mcp_action_id(body)
        .and_then(|id| id.split_once('.'))
        .map(|(service, _)| service.to_string());
    let Some(args) = body
        .get_mut("params")
        .and_then(|p| p.get_mut("arguments"))
        .and_then(|a| a.as_object_mut())
    else {
        return Ok(user_id.to_string());
    };
    let account = args
        .remove("account")
        .and_then(|v| v.as_str().map(str::to_string))
        .filter(|s| !s.trim().is_empty());
    let Some(service) = service else {
        return Ok(user_id.to_string());
    };
    let connector_id = crate::open_connector_proxy::allternit_id(&service).unwrap_or(service);
    // An explicit `account` wins over the bot's binding, and a binding to another
    // connector's account says nothing about this one.
    let conn_id = match bot_conn {
        Some(bound) if account.is_none() && is_account_of(db, user_id, &connector_id, bound).await => Some(bound),
        _ => None,
    };
    sidecar_alias(db, user_id, &connector_id, conn_id, account.as_deref()).await
}

async fn is_account_of(db: &crate::db::DbHandle, user_id: &str, connector_id: &str, connection_id: &str) -> bool {
    let (db, uid, cid, id) = (db.clone(), user_id.to_string(), connector_id.to_string(), connection_id.to_string());
    tokio::task::spawn_blocking(move || {
        let conn = db.connect().ok()?;
        Some(load_accounts(&conn, &cid, &uid).ok()?.iter().any(|r| r.id == id))
    })
    .await
    .ok()
    .flatten()
    .unwrap_or(false)
}

/// Shared core of both MCP proxy entry points: forward the JSON-RPC body to
/// the sidecar with the per-user `x-oo-connector-alias` header (the user id,
/// or the connection name of the account the call selected). Mail and calendar
/// actions pass `mail_connector_bridge`'s gate first; the caller here is always
/// an agent host, whatever credential it holds.
async fn proxy_mcp_value(
    db: &crate::db::DbHandle,
    user_id: String,
    mut body: Value,
    bot_conn: Option<String>,
    bot_id: Option<String>,
) -> Result<Value, axum::response::Response> {
    use crate::mail_connector_bridge as mail;
    let rpc_id = body.get("id").cloned().unwrap_or(Value::Null);
    let mut permit = None;
    let alias = match mail::mcp_call(&body) {
        Some(call) => {
            let account = body
                .pointer_mut("/params/arguments")
                .and_then(|a| a.as_object_mut())
                .and_then(|args| args.remove("account"))
                .and_then(|v| v.as_str().map(str::to_string))
                .filter(|s| !s.trim().is_empty());
            let actor = mail::Actor { user_id: user_id.clone(), surface: mail::Surface::Agent, person: false, bot_id };
            let pick = mail::Pick { connection_id: None, account, bound: bot_conn };
            match mail::authorize(db, actor, call.service, &call.action, &call.args, pick, Vec::new(), call.read_only).await {
                Ok(allowed) => {
                    allowed.pin_mcp(&mut body);
                    permit.insert(allowed).alias.clone()
                }
                Err(refusal) => return Ok(mcp_protocol::rpc_ok(&rpc_id, refusal.to_tool_result())),
            }
        }
        None => mcp_call_alias(db, &user_id, &mut body, bot_conn.as_deref())
            .await
            .map_err(|r| r.into_response())?,
    };
    let is_list = body.get("method").and_then(|m| m.as_str()) == Some("tools/list");
    let timeout = permit.as_ref().map_or(crate::open_connector_proxy::CALL_TIMEOUT, |p| p.timeout);
    let answer = crate::open_connector_proxy::proxy_mcp_within(&alias, body, timeout).await;
    if let Some(permit) = permit {
        if permit.settle(db, mail::Ended::of_mcp(&answer)).await {
            return Ok(mcp_protocol::rpc_ok(&rpc_id, mail::unconfirmed().to_tool_result()));
        }
    }
    match answer {
        Ok(mut resp) => {
            if is_list {
                if let Some(tools) = resp
                    .get_mut("result")
                    .and_then(|r| r.get_mut("tools"))
                    .and_then(|t| t.as_array_mut())
                {
                    add_account_param(tools);
                }
            }
            Ok(resp)
        }
        Err(e) if e.unreachable => Err((
            StatusCode::BAD_GATEWAY,
            Json(
                json!({ "error": "sidecar_unavailable", "code": "sidecar_unavailable", "message": "Connector sidecar unavailable — the open-connector process is down or still starting." }),
            ),
        )
            .into_response()),
        Err(e) => Err((
            StatusCode::from_u16(e.status).unwrap_or(StatusCode::BAD_GATEWAY),
            Json(json!({ "error": "mcp_proxy_failed", "code": "mcp_proxy_failed", "message": e.message })),
        )
            .into_response()),
    }
}

/// Public connector routes — mounted OUTSIDE the Clerk-protected router in
/// main.rs. Both are OAuth provider redirect targets: the browser arrives
/// straight from the provider's consent screen with no Allternit session.
/// `/api/v1/connectors/oauth/callback` is the rust-native (curated 3)
/// loopback; `/oauth/callback` proxies to the open-connector sidecar, whose
/// OAuth client configs use `{ALLTERNIT origin}/oauth/callback` as redirect
/// URI (OOMOL_CONNECT_ORIGIN is set to this API's origin by dev-stack-watch).
pub fn connector_public_router() -> Router<Arc<AppState>> {
    Router::new()
        .route("/api/v1/connectors/oauth/callback", get(oauth_callback))
        .route("/oauth/callback", get(sidecar_oauth_callback))
}

/// Sidecar OAuth completion: the provider redirected to this API's origin;
/// forward the query string to the sidecar's own `/oauth/callback` (which
/// knows the pending state) and pipe its HTML completion page back verbatim.
/// On success the sidecar holds the credential; the next `list_connectors`
/// lazily upgrades this user's index row to 'connected' via the live
/// connection view, so no DB write is needed (or possible — this request is
/// unauthenticated) here.
async fn sidecar_oauth_callback(
    axum::extract::RawQuery(query): axum::extract::RawQuery,
) -> impl IntoResponse {
    use crate::oauth_result_page::{render, Outcome};
    // The sidecar's own page is unbranded: keep its status, show ours (its text, as plain text, on failure).
    // A state tagged for the cloud return goes back to the sidecar as it issued it.
    let query = crate::oauth_return::map_state_in_query(&query.unwrap_or_default(), |s| {
        crate::oauth_return::unwrap_state(s).to_string()
    });
    match crate::open_connector_proxy::proxy_oauth_callback(&query).await {
        Ok((status, html)) => {
            let code = StatusCode::from_u16(status).unwrap_or(StatusCode::OK);
            let page = if code.is_success() {
                render(Outcome::Connected, "Connected", "Your account is connected. Allternit can now use it in your chats and bots.")
            } else {
                let reason = plain_text(&html);
                let reason = if reason.is_empty() { "The app didn’t complete the sign-in.".to_string() } else { reason };
                render(Outcome::Failed, "Couldn’t finish connecting", &reason)
            };
            (code, page).into_response()
        }
        Err(e) => (
            StatusCode::BAD_GATEWAY,
            render(Outcome::Failed, "Couldn’t finish connecting", &format!("Allternit’s connector service isn’t running: {}", e.message)),
        )
            .into_response(),
    }
}

/// The visible text of an HTML fragment (tags, scripts and styles dropped, whitespace collapsed), at most 300 chars.
fn plain_text(html: &str) -> String {
    let lower = html.to_ascii_lowercase();
    let mut out = String::new();
    let (mut i, bytes) = (0usize, html.as_bytes());
    while i < bytes.len() {
        if bytes[i] == b'<' {
            for skip in ["<script", "<style"] {
                if lower[i..].starts_with(skip) {
                    let close = format!("</{}", &skip[1..]);
                    i = lower[i..].find(&close).map_or(bytes.len(), |e| i + e);
                    break;
                }
            }
            i = lower[i..].find('>').map_or(bytes.len(), |e| i + e + 1);
            out.push(' ');
        } else {
            let ch = html[i..].chars().next().unwrap_or(' ');
            out.push(ch);
            i += ch.len_utf8();
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(300).collect()
}

pub(crate) fn caller(headers: &axum::http::HeaderMap) -> String {
    get_user(headers)
        .map(|u| u.user_id)
        .unwrap_or_else(|| "local-dev".to_string())
}

/// True for the curated 3 (github/notion/slack) — ids with an explicit entry
/// in `assets/connectors.meta.json`. Those keep the rust-native path; every
/// other catalog id is served by the open-connector sidecar.
pub(crate) fn is_curated(id: &str) -> bool {
    meta().get(id).is_some()
}

// ---------------------------------------------------------------------------
// Multiple accounts per connector (V278). A user can hold several
// `connector_connections` rows per connector, told apart by `account_key`
// (the provider identity, lower-cased). Exactly one row per (connector, user)
// is the default; reads that name no account use it.
// ---------------------------------------------------------------------------

/// One account row of a connector for one user (no tokens).
#[derive(Debug, Clone)]
pub(crate) struct AccountRow {
    pub id: String,
    pub account: String,
    pub account_key: String,
    pub status: String,
    pub is_default: bool,
    pub metadata: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

impl AccountRow {
    fn meta_str(&self, key: &str) -> Option<String> {
        let md: Value = serde_json::from_str(self.metadata.as_deref()?).ok()?;
        md.get(key)
            .and_then(|v| v.as_str())
            .map(str::to_string)
            .filter(|s| !s.is_empty())
    }

    /// User-visible name: the label if one was set, else the provider account.
    pub(crate) fn display(&self) -> String {
        if let Some(l) = self.meta_str("label") {
            return l;
        }
        if !self.account.is_empty() {
            return self.account.clone();
        }
        if !self.account_key.is_empty() && !self.account_key.starts_with("pending:") {
            return self.account_key.clone();
        }
        self.id.clone()
    }

    /// Sidecar `connectionName` / alias for this account: the bare user id for
    /// the default/legacy connection (so pre-existing sidecar connections keep
    /// working), `user_id:key` for an added one (stored at creation, because
    /// the identity is not known until the flow finishes).
    pub(crate) fn sidecar_name(&self, user_id: &str) -> String {
        self.meta_str("connection_name")
            .unwrap_or_else(|| user_id.to_string())
    }

    fn to_json(&self) -> Value {
        let mut v = json!({
            "id": self.id,
            "account": self.account,
            "account_key": self.account_key,
            "status": self.status,
            "is_default": self.is_default,
            "created_at": self.created_at,
            "updated_at": self.updated_at,
        });
        if let Some(l) = self.meta_str("label") {
            v["label"] = json!(l);
        }
        v
    }
}

/// All of one user's accounts for a connector, most recently updated first.
pub(crate) fn load_accounts(
    conn: &rusqlite::Connection,
    connector_id: &str,
    user_id: &str,
) -> rusqlite::Result<Vec<AccountRow>> {
    let mut stmt = conn.prepare(
        "SELECT id, COALESCE(account,''), account_key, status, is_default, metadata,
                COALESCE(created_at,''), COALESCE(updated_at,'')
         FROM connector_connections WHERE connector_id=?1 AND user_id=?2
         ORDER BY updated_at DESC, created_at DESC",
    )?;
    let rows = stmt
        .query_map(params![connector_id, user_id], |r| {
            Ok(AccountRow {
                id: r.get(0)?,
                account: r.get(1)?,
                account_key: r.get(2)?,
                status: r.get(3)?,
                is_default: r.get::<_, i64>(4)? != 0,
                metadata: r.get(5)?,
                created_at: r.get(6)?,
                updated_at: r.get(7)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

/// An explicit connection id / account name matched none of the user's accounts.
#[derive(Debug)]
pub(crate) struct AccountNotFound;

/// Selection rule: explicit (`connection_id`, else `account` matched
/// case-insensitively against account / account_key / label) -> else the
/// default -> else the most recent. Never falls back from an explicit choice:
/// an unknown one is `Err`. `Ok(None)` means the user has no account at all.
/// `rows` must be ordered most recently updated first (`load_accounts`).
pub(crate) fn pick_account<'a>(
    rows: &'a [AccountRow],
    connection_id: Option<&str>,
    account: Option<&str>,
) -> Result<Option<&'a AccountRow>, AccountNotFound> {
    if let Some(cid) = connection_id.map(str::trim).filter(|s| !s.is_empty()) {
        return rows
            .iter()
            .find(|r| r.id == cid)
            .map(Some)
            .ok_or(AccountNotFound);
    }
    if let Some(a) = account.map(str::trim).filter(|s| !s.is_empty()) {
        let a = a.to_lowercase();
        return rows
            .iter()
            .find(|r| {
                r.account.to_lowercase() == a
                    || r.account_key == a
                    || r.display().to_lowercase() == a
            })
            .map(Some)
            .ok_or(AccountNotFound);
    }
    // Default, then most recent; a connected account beats a pending one.
    Ok(rows
        .iter()
        .find(|r| r.is_default && r.status == "connected")
        .or_else(|| rows.iter().find(|r| r.status == "connected"))
        .or_else(|| rows.iter().find(|r| r.is_default))
        .or_else(|| rows.first()))
}

/// 404 for `AccountNotFound`, listing the names the caller could have used.
pub(crate) fn account_not_found(rows: &[AccountRow]) -> (StatusCode, Json<Value>) {
    let labels: Vec<String> = rows.iter().map(|r| r.display()).collect();
    (
        StatusCode::NOT_FOUND,
        Json(json!({ "error": "account_not_found", "accounts": labels })),
    )
}

/// The `account_key` the next write for (connector, user) should land on.
/// - A known identity that matches an existing account (key or account name)
///   lands on that row: re-auth, not a duplicate.
/// - `add`, with other accounts present: a fresh `pending:` row; the key is
///   replaced by the identity once the flow reports it (`settle_account`).
/// - Otherwise the default row is reconnected (today's behaviour).
fn write_key(
    conn: &rusqlite::Connection,
    connector_id: &str,
    user_id: &str,
    add: bool,
    identity: &str,
) -> rusqlite::Result<String> {
    let ident = identity.trim().to_lowercase();
    let rows = load_accounts(conn, connector_id, user_id)?;
    if !ident.is_empty() {
        if let Some(r) = rows
            .iter()
            .find(|r| r.account_key == ident || r.account.to_lowercase() == ident)
        {
            return Ok(r.account_key.clone());
        }
    }
    if add && !rows.is_empty() {
        return Ok(if ident.is_empty() {
            format!("pending:{}", &uuid::Uuid::new_v4().simple().to_string()[..12])
        } else {
            ident
        });
    }
    Ok(match rows.iter().find(|r| r.is_default).or(rows.first()) {
        Some(r) => r.account_key.clone(),
        None => ident,
    })
}

/// After a write: give the row its provider identity as `account_key`
/// (merging into an existing account of the same identity and deleting the
/// duplicate), then make sure the connector has a usable default.
fn settle_account(
    conn: &rusqlite::Connection,
    connector_id: &str,
    user_id: &str,
    row_key: &str,
    identity: &str,
) -> rusqlite::Result<()> {
    let ident = identity.trim().to_lowercase();
    if !ident.is_empty() && ident != row_key {
        let id_of = |key: &str| -> rusqlite::Result<Option<String>> {
            conn.query_row(
                "SELECT id FROM connector_connections WHERE connector_id=?1 AND user_id=?2 AND account_key=?3",
                params![connector_id, user_id, key],
                |r| r.get(0),
            )
            .map(Some)
            .or_else(|e| match e {
                rusqlite::Error::QueryReturnedNoRows => Ok(None),
                e => Err(e),
            })
        };
        let existing = id_of(&ident)?;
        let source = id_of(row_key)?;
        match (existing, source) {
            (Some(target), Some(src)) if target != src => {
                // Same account authorised again: the fresh credential moves
                // onto the established row and the pending one goes away.
                conn.execute(
                    "UPDATE connector_connections SET
                       (auth_type, status, access_token, refresh_token, expires_at, scopes, account, metadata, backend, updated_at)
                     = (SELECT auth_type, status, access_token, refresh_token, expires_at, scopes, account,
                               -- keep the account's own metadata (its renamed label) when the sign-in row has none
                               COALESCE(metadata, (SELECT t.metadata FROM connector_connections t WHERE t.id=?1)),
                               backend, CURRENT_TIMESTAMP
                        FROM connector_connections WHERE id=?2)
                     WHERE id=?1",
                    params![target, src],
                )?;
                conn.execute("DELETE FROM connector_connections WHERE id=?1", params![src])?;
            }
            (None, Some(src)) => {
                conn.execute(
                    "UPDATE connector_connections SET account_key=?2 WHERE id=?1",
                    params![src, ident],
                )?;
            }
            _ => {}
        }
    }
    ensure_default(conn, connector_id, user_id)
}

/// Who signed in, for an OAuth/device connector account: read from the token
/// response when the provider puts it there (Notion's owner, Slack's team),
/// else from the provider's "who am I" endpoint (GitHub `/user`, or a
/// `userinfo_url` in the connector's metadata). "" when it can't be told;
/// the account then keeps its `pending:` key and stays unnamed.
async fn oauth_identity(connector_id: &str, md: &Value, tok: &Value, access: &str) -> String {
    let pick = |v: &Value, keys: &[&str]| -> Option<String> {
        keys.iter()
            .find_map(|k| v.pointer(k).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()))
            .map(str::to_string)
    };
    // Notion: the person who authorised; Slack (OAuth v2): the workspace.
    if let Some(who) = pick(tok, &["/owner/user/person/email", "/owner/user/name", "/team/name", "/workspace_name"]) {
        return who;
    }
    let url = md
        .get("userinfo_url")
        .and_then(Value::as_str)
        .map(str::to_string)
        .or_else(|| connector_id.contains("github").then(|| "https://api.github.com/user".to_string()));
    let Some(url) = url else { return String::new() };
    let Ok(client) = reqwest::Client::builder().timeout(std::time::Duration::from_secs(6)).build() else {
        return String::new();
    };
    let me: Value = match client
        .get(&url)
        .bearer_auth(access)
        .header("Accept", "application/json")
        .header("User-Agent", "Allternit")
        .send()
        .await
    {
        Ok(r) if r.status().is_success() => r.json().await.unwrap_or_else(|_| json!({})),
        _ => return String::new(),
    };
    pick(&me, &["/email", "/login", "/preferred_username", "/username", "/name"]).unwrap_or_default()
}

/// Name a freshly connected row after its provider identity and merge it into
/// an existing account of that identity (re-auth, not a duplicate).
fn name_connected_row(conn: &rusqlite::Connection, row_id: &str, connector_id: &str, user_id: &str, identity: &str) -> rusqlite::Result<()> {
    if identity.trim().is_empty() {
        return Ok(());
    }
    conn.execute(
        "UPDATE connector_connections SET account=CASE WHEN COALESCE(account,'')='' THEN ?2 ELSE account END WHERE id=?1",
        params![row_id, identity.trim()],
    )?;
    let key: String = conn.query_row("SELECT account_key FROM connector_connections WHERE id=?1", params![row_id], |r| r.get(0))?;
    settle_account(conn, connector_id, user_id, &key, identity)
}

/// One default per (connector, user): keep an existing connected default,
/// move off a default that is not connected when another account is, and
/// promote the best row when none is set.
fn ensure_default(
    conn: &rusqlite::Connection,
    connector_id: &str,
    user_id: &str,
) -> rusqlite::Result<()> {
    conn.execute(
        "UPDATE connector_connections SET is_default=0
         WHERE connector_id=?1 AND user_id=?2 AND is_default=1 AND status<>'connected'
           AND EXISTS (SELECT 1 FROM connector_connections o
                       WHERE o.connector_id=?1 AND o.user_id=?2 AND o.status='connected')",
        params![connector_id, user_id],
    )?;
    let defaults: i64 = conn.query_row(
        "SELECT COUNT(*) FROM connector_connections WHERE connector_id=?1 AND user_id=?2 AND is_default=1",
        params![connector_id, user_id],
        |r| r.get(0),
    )?;
    if defaults == 0 {
        conn.execute(
            "UPDATE connector_connections SET is_default=1 WHERE id=(
               SELECT id FROM connector_connections WHERE connector_id=?1 AND user_id=?2
               ORDER BY (status='connected') DESC, updated_at DESC LIMIT 1)",
            params![connector_id, user_id],
        )?;
    }
    Ok(())
}

/// Where a sidecar-backed connect lands: the account row's key plus the
/// sidecar `connectionName` it authorises under.
struct SidecarTarget {
    key: String,
    conn_name: String,
}

fn sidecar_target(
    conn: &rusqlite::Connection,
    connector_id: &str,
    user_id: &str,
    add: bool,
) -> rusqlite::Result<SidecarTarget> {
    let rows = load_accounts(conn, connector_id, user_id)?;
    if add && !rows.is_empty() {
        let key = format!("pending:{}", &uuid::Uuid::new_v4().simple().to_string()[..12]);
        let conn_name = format!("{user_id}:{key}");
        return Ok(SidecarTarget { key, conn_name });
    }
    Ok(match rows.iter().find(|r| r.is_default).or(rows.first()) {
        Some(r) => SidecarTarget {
            key: r.account_key.clone(),
            conn_name: r.sidecar_name(user_id),
        },
        None => SidecarTarget {
            key: String::new(),
            conn_name: user_id.to_string(),
        },
    })
}

async fn resolve_sidecar_target(
    db: &crate::db::DbHandle,
    user_id: &str,
    id: &str,
    add: bool,
) -> Result<SidecarTarget, String> {
    let db = db.clone();
    let uid = user_id.to_string();
    let id_s = id.to_string();
    tokio::task::spawn_blocking(move || {
        let conn = db.connect().map_err(|e| e.to_string())?;
        sidecar_target(&conn, &id_s, &uid, add).map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| format!("db task: {e}"))?
}

/// Added sidecar accounts (alias `user_id:key`) whose OAuth finished in the
/// sidecar: flip their index row to connected and take the identity from the
/// sidecar's account label (merging a re-authorised account into its row).
async fn sync_added_accounts(
    db: &crate::db::DbHandle,
    user_id: &str,
    added: Vec<(String, String, String)>,
) {
    if added.is_empty() {
        return;
    }
    let db = db.clone();
    let uid = user_id.to_string();
    let _ = tokio::task::spawn_blocking(move || {
        let conn = db.connect()?;
        for (service, alias, label) in added {
            let row: Option<(String, String, String)> = conn
                .query_row(
                    "SELECT account_key, status, COALESCE(account,'') FROM connector_connections
                     WHERE connector_id=?1 AND user_id=?2
                       AND json_extract(COALESCE(metadata,'{}'),'$.connection_name')=?3",
                    params![service, uid, alias],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )
                .ok();
            let Some((key, status, account)) = row else { continue };
            if status != "connected" || (!label.is_empty() && account != label) {
                conn.execute(
                    "UPDATE connector_connections SET status='connected', account=CASE WHEN ?4<>'' THEN ?4 ELSE account END, updated_at=CURRENT_TIMESTAMP
                     WHERE connector_id=?1 AND user_id=?2 AND account_key=?3",
                    params![service, uid, key, label],
                )?;
                settle_account(&conn, &service, &uid, &key, &label)?;
            }
        }
        Ok::<_, rusqlite::Error>(())
    })
    .await;
}

/// The sidecar `connectionName` a call for `connector_id` should run under
/// (see `pick_account` for the selection rule). 404 `account_not_found` when
/// an explicit connection/account matches none of the user's accounts.
pub(crate) async fn sidecar_alias(
    db: &crate::db::DbHandle,
    user_id: &str,
    connector_id: &str,
    connection_id: Option<&str>,
    account: Option<&str>,
) -> Result<String, (StatusCode, Json<Value>)> {
    let db = db.clone();
    let (uid, cid) = (user_id.to_string(), connector_id.to_string());
    let (want_conn, want_account) = (connection_id.map(str::to_string), account.map(str::to_string));
    let picked = tokio::task::spawn_blocking(move || {
        let conn = db.connect()?;
        let rows = load_accounts(&conn, &cid, &uid)?;
        Ok::<_, rusqlite::Error>(
            match pick_account(&rows, want_conn.as_deref(), want_account.as_deref()) {
                Err(AccountNotFound) => Err(account_not_found(&rows)),
                Ok(Some(r)) => Ok(r.sidecar_name(&uid)),
                Ok(None) => Ok(uid.clone()),
            },
        )
    })
    .await;
    match picked {
        Ok(Ok(r)) => r,
        // A lookup failure must not break calls that worked before accounts.
        _ => Ok(user_id.to_string()),
    }
}

/// Catalog id of Allternit's own agent-email connector. It lives in
/// `connectors.meta.json` (so `is_curated` is true and the catalog merge never
/// consults the sidecar for it), but connect/disconnect are special-cased:
/// the credential is a per-AGENT mailflare key sealed in
/// `agent_identity_channels`, and the `connector_connections` row is an
/// index-only marker (backend='allternit_native', tokens NULL).
pub(crate) const ALLTERNIT_MAIL_ID: &str = "allternit-mail";

/// Connect handler for the Allternit Mail connector. Connections are per-user
/// but mailboxes are per-agent, so:
/// - With `agent_id` in the body: verify ownership, provision (idempotently)
///   the agent's mailflare mailbox via the same logic as
///   `POST /agents/:id/identity/email`, and upsert the index-only
///   connector_connections row (no tokens — the key stays sealed in
///   agent_identity_channels).
/// - Without `agent_id`: report the rail status so the UI can render a setup
///   hint when the mailflare env is missing.
async fn connect_allternit_mail(
    state: &Arc<AppState>,
    user_id: &str,
    body: ConnectBody,
) -> (StatusCode, Json<Value>) {
    let Some(agent_id) = body.agent_id.filter(|s| !s.trim().is_empty()) else {
        let rail = crate::agent_email_routes::agent_email_status_value().await;
        let configured = rail
            .get("configured")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        return (
            StatusCode::OK,
            Json(json!({
                "status": if configured { "available" } else { "unconfigured" },
                "connector": ALLTERNIT_MAIL_ID,
                "backend": "allternit_native",
                "owned": true,
                "rail": rail,
                "setup_hint": if configured {
                    "Pass {\"agent_id\":\"...\"} to provision (or adopt) the agent's mailbox and mark this connector connected."
                } else {
                    "Allternit Mail is not configured on this deployment: set ALLTERNIT_MAILFLARE_URL and ALLTERNIT_MAILFLARE_ADMIN_KEY (ALLTERNIT_BOT_EMAIL_DOMAIN defaults to bots.allternit.com), then connect with {\"agent_id\":\"...\"}."
                },
            })),
        );
    };

    if let Err((status, Json(e))) =
        crate::agent_email_routes::require_agent_owner_id(state, user_id, &agent_id)
    {
        return (status, Json(e));
    }
    // Same order as POST /agents/:id/identity/email: a local admin key
    // provisions directly; without one, a signed-in runtime gets the mailbox
    // from Allternit's cloud (brokered) — the status above reports that as
    // available, so connecting must work too.
    let provisioned = if let Some(client) = crate::mailflare_client::MailflareClient::from_env() {
        crate::allternit_bus_routes::provision_email_mailflare(state, user_id, &agent_id, client, None).await
    } else if crate::mailflare_client::brokered_available() {
        crate::allternit_bus_routes::provision_email_brokered(state, user_id, &agent_id, None, None).await
    } else {
        return (
            StatusCode::NOT_IMPLEMENTED,
            Json(json!({
                "error": "mailflare_not_configured",
                "id": ALLTERNIT_MAIL_ID,
                "message": "ALLTERNIT_MAILFLARE_URL/ALLTERNIT_MAILFLARE_ADMIN_KEY are not configured.",
            })),
        );
    };
    let address = match provisioned {
        Ok(address) => address,
        Err((status, Json(e))) => return (status, Json(e)),
    };

    // Index-only row: backend='allternit_native', tokens NULL. account carries
    // the provisioned address; metadata ties the row to the agent so later
    // connects for OTHER agents of the same user remain visible.
    let metadata = json!({ "agent_id": agent_id }).to_string();
    let res = {
        let db = state.db.clone();
        let uid = user_id.to_string();
        let acc = address.clone();
        tokio::task::spawn_blocking(move || {
            let conn = db.connect().map_err(|e| e.to_string())?;
            // One mailbox marker per user: always the existing row.
            let key = write_key(&conn, ALLTERNIT_MAIL_ID, &uid, false, "").map_err(|e| e.to_string())?;
            conn.execute(
                "INSERT INTO connector_connections (id, connector_id, user_id, auth_type, status, account, metadata, backend, account_key)
                 VALUES (?1, ?2, ?3, 'allternit_native', 'connected', ?4, ?5, 'allternit_native', ?6)
                 ON CONFLICT(connector_id, user_id, account_key) DO UPDATE SET
                   auth_type='allternit_native', status='connected', account=excluded.account,
                   metadata=excluded.metadata, backend='allternit_native',
                   access_token=NULL, refresh_token=NULL, updated_at=CURRENT_TIMESTAMP",
                params![uuid::Uuid::new_v4().to_string(), ALLTERNIT_MAIL_ID, uid, acc, metadata, key],
            )
            .map_err(|e| e.to_string())?;
            ensure_default(&conn, ALLTERNIT_MAIL_ID, &uid).map_err(|e| e.to_string())?;
            Ok::<_, String>(())
        })
        .await
        .map_err(|e| format!("db task: {e}"))
    };
    match res {
        Ok(Ok(())) => (
            StatusCode::OK,
            Json(json!({
                "status": "connected",
                "connector": ALLTERNIT_MAIL_ID,
                "backend": "allternit_native",
                "owned": true,
                "agent_id": agent_id,
                "address": address,
                "account": address,
            })),
        ),
        Ok(Err(e)) | Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": e })),
        ),
    }
}

/// True when the sidecar rejected an OAuth start because no OAuth client is
/// registered for the provider (`oauth_client_config_required` — the sidecar
/// flattens to HTTP 400; the proxy embeds the code in its message string).
fn sidecar_oauth_app_missing(e: &crate::open_connector_proxy::ProxyError) -> bool {
    !e.unreachable && e.message.contains("oauth_client_config_required")
}

/// Structured answer for `sidecar_oauth_app_missing`, mirroring the
/// rust-native `oauth_registration_required` shape: tell the caller exactly
/// which one-time admin step unblocks Connect.
fn oauth_app_not_configured(id: &str) -> (StatusCode, Json<Value>) {
    let service = crate::open_connector_proxy::sidecar_id(id);
    (
        StatusCode::BAD_REQUEST,
        Json(json!({
            "error": "oauth_app_not_configured",
            "id": id,
            "message": format!("No OAuth client is registered for '{service}' on the connector sidecar, so an authorization URL cannot be issued yet."),
            "setup_hint": format!("One-time admin step: register the OAuth app for '{service}' via the sidecar admin endpoint PUT /api/oauth/configs/{service} (see services/open-connector docs; GET /api/oauth/configs lists what is already configured), then retry Connect."),
        })),
    )
}


/// Snapshot of sidecar state for one catalog render: the slim provider map
/// (`None` = sidecar unreachable — degrade gracefully) and THIS user's live
/// connections (service -> account label), alias-filtered inside the proxy.
struct SidecarView {
    providers: Option<
        std::sync::Arc<
            std::collections::HashMap<String, crate::open_connector_proxy::ProviderSummary>,
        >,
    >,
    connections: std::collections::HashMap<String, String>,
    /// Live added accounts (alias `user_id:key`): (catalog id, alias, label).
    added: Vec<(String, String, String)>,
}

async fn sidecar_view(user_id: &str) -> SidecarView {
    use crate::open_connector_proxy as sidecar;
    match sidecar::provider_summaries().await {
        Ok(map) => {
            let conns = sidecar::list_user_connections_all(user_id)
                .await
                .unwrap_or_default();
            let (default_conns, added): (Vec<_>, Vec<_>) =
                conns.into_iter().partition(|(_, alias, _)| alias == user_id);
            SidecarView {
                providers: Some(map),
                connections: default_conns
                    .into_iter()
                    .map(|(service, _, label)| (service, label))
                    .collect(),
                added,
            }
        }
        Err(_) => SidecarView {
            providers: None,
            connections: std::collections::HashMap::new(),
            added: Vec::new(),
        },
    }
}

/// Detect whether a `local_cli` connector's backing CLI is installed and
/// authenticated on THIS machine. Generic: driven entirely by
/// `meta.local_cli.{cmd,token_args,account_args}`, so gh/gcloud/git/... all
/// light up the same way. Never returns the token itself — only presence.
fn detect_local_cli(m: &Value) -> Value {
    let lc = m.get("local_cli").cloned().unwrap_or_else(|| json!({}));
    let cmd = lc
        .get("cmd")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let token_args: Vec<String> = lc
        .get("token_args")
        .and_then(|v| v.as_array())
        .map(|a| {
            a.iter()
                .filter_map(|x| x.as_str().map(|s| s.to_string()))
                .collect()
        })
        .unwrap_or_default();
    let account_args: Vec<String> = lc
        .get("account_args")
        .and_then(|v| v.as_array())
        .map(|a| {
            a.iter()
                .filter_map(|x| x.as_str().map(|s| s.to_string()))
                .collect()
        })
        .unwrap_or_default();
    if cmd.is_empty() {
        return json!({ "installed": false, "authed": false, "account": "", "cmd": "" });
    }
    match std::process::Command::new(&cmd).args(&token_args).output() {
        Err(_) => json!({ "installed": false, "authed": false, "account": "", "cmd": cmd }),
        Ok(o) if !o.status.success() => json!({
            "installed": true, "authed": false, "account": "", "cmd": cmd,
            "hint": format!("`{}` is installed but not authenticated; run its login once", cmd),
        }),
        Ok(o) => {
            let authed = !String::from_utf8_lossy(&o.stdout).trim().is_empty();
            let mut account = String::new();
            if authed && !account_args.is_empty() {
                if let Ok(a) = std::process::Command::new(&cmd)
                    .args(&account_args)
                    .output()
                {
                    if a.status.success() {
                        account = String::from_utf8_lossy(&a.stdout).trim().to_string();
                    }
                }
            }
            json!({ "installed": true, "authed": authed, "account": account, "cmd": cmd })
        }
    }
}

/// Merge catalog entry + owned meta + live connection status into one view.
/// Curated 3 (github/notion/slack): the rust-native meta path below, untouched.
/// Everything else: sidecar-sourced truth via `merge_sidecar` — never the old
/// synthesized always-`connectable:true` stub.
/// All of one user's `connector_connections` rows in a single query, keyed by
/// `connector_id`. `db.connect()` opens a fresh SQLite connection every call
/// (no pooling — see `db.rs`), so doing this once per request instead of once
/// per connector is the difference between ~1,100 connection opens and one,
/// once the catalog covers the full sidecar provider set (`sidecar_only_entries`)
/// rather than just the legacy 181.
fn fetch_connection_rows(db: &crate::db::DbHandle, user_id: &str) -> ConnRows {
    db.connect()
        .ok()
        .and_then(|conn| {
            let mut stmt = conn
                .prepare("SELECT connector_id, id, status, COALESCE(account,''), is_default, auth_type FROM connector_connections WHERE user_id=?1 ORDER BY connector_id, is_default DESC, updated_at DESC")
                .ok()?;
            let mut out: ConnRows = std::collections::HashMap::new();
            let rows = stmt
                .query_map(params![user_id], |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, String>(2)?,
                        row.get::<_, String>(3)?,
                        row.get::<_, i64>(4)? != 0,
                        row.get::<_, String>(5)?,
                    ))
                })
                .ok()?;
            for (connector_id, id, status, account, is_default, auth_type) in rows.filter_map(|r| r.ok()) {
                // Default row first: it is what the single `connection` shows.
                let entry = out.entry(connector_id).or_insert_with(|| ConnSummary {
                    status: status.clone(),
                    account: account.clone(),
                    accounts: Vec::new(),
                });
                // `auth_type` lets Settings say "Signed in by your organization" for `managed`.
                entry.accounts.push(json!({
                    "id": id, "account": account, "status": status, "is_default": is_default, "auth_type": auth_type,
                }));
            }
            Some(out)
        })
        .unwrap_or_default()
}

/// The default account's status/account (what the legacy single `connection`
/// field reports) plus every account, per connector.
struct ConnSummary {
    status: String,
    account: String,
    accounts: Vec<Value>,
}

type ConnRows = std::collections::HashMap<String, ConnSummary>;

fn merge(
    c: &Value,
    user_id: &str,
    db: &crate::db::DbHandle,
    sv: &SidecarView,
    rows: &ConnRows,
) -> Value {
    let id = c.get("id").and_then(|i| i.as_str()).unwrap_or("");
    if !is_curated(id) {
        return merge_sidecar(c, user_id, db, sv, rows);
    }
    let m = meta_for(id);
    let auth_type = m
        .get("auth_type")
        .and_then(|v| v.as_str())
        .unwrap_or("unknown");
    let tier = m.get("tier").and_then(|v| v.as_i64()).unwrap_or(2);
    let mcp_backed = m
        .get("mcp_backed")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let connectable = m
        .get("connectable")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let base_url = m.get("base_url").and_then(|v| v.as_str());
    let synthesized = m
        .get("synthesized")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let setup_env = m
        .get("setup_env")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string());
    let tools_mapped = m
        .get("tools")
        .and_then(|v| v.as_array())
        .map(|a| !a.is_empty())
        .unwrap_or(false);
    let executable = base_url.is_some() && tools_mapped;

    let (conn_status, account) = rows
        .get(id)
        .map(|s| (s.status.clone(), s.account.clone()))
        .unwrap_or_else(|| ("disconnected".to_string(), String::new()));
    let accounts = rows.get(id).map(|s| s.accounts.clone()).unwrap_or_default();

    let mut out = c.clone();
    if let Some(obj) = out.as_object_mut() {
        obj.insert("provider".to_string(), json!("allternit"));
        obj.insert(
            "auth".to_string(),
            json!({ "type": auth_type, "owned": true, "synthesized": synthesized }),
        );
        obj.insert("auth_type".to_string(), json!(auth_type));
        obj.insert("tier".to_string(), json!(tier));
        obj.insert("mcp_backed".to_string(), json!(mcp_backed));
        obj.insert("connectable".to_string(), json!(connectable));
        obj.insert("executable".to_string(), json!(executable));
        if let Some(b) = base_url {
            obj.insert("base_url".to_string(), json!(b));
        }
        if synthesized {
            if let Some(env) = setup_env {
                obj.insert(
                    "setup".to_string(),
                    json!({
                        "kind": "owned_oauth_app",
                        "set_env": env,
                        "one_click": true,
                        "message": "One-time Allternit OAuth app for this provider; set the env above (or use the Connect button) — no third-party key.",
                    }),
                );
            }
        }
        if auth_type == "local_cli" {
            obj.insert("availability".to_string(), detect_local_cli(&m));
        }
        // Connect falls back to the vendor's official MCP server when no Allternit
        // OAuth app is set (`connect_official`).
        if let Some(server) = crate::official_mcp::signin_server(id) {
            obj.insert("official_server".to_string(), json!({ "url": server.url, "auth": server.auth }));
            obj.insert("connectable".to_string(), json!(true));
            obj.remove("setup");
        }
        // Optional `managed: { as_issuer, token_endpoint, resource }` in the meta: the
        // vendor's own docs confirm it trusts outside ID-JAG issuers. A hint for the
        // admin's Managed authorization form; whether it is on is cloud-api's org config.
        if let Some(hint) = managed_hint(&m) {
            obj.insert("managed".to_string(), hint);
        }
        obj.insert(
            "connection".to_string(),
            json!({ "status": conn_status, "account": account }),
        );
        obj.insert("accounts".to_string(), json!(accounts));
    }
    out
}

/// Sidecar-backed merge: real `connectable`/`executable`/`auth_type` from the
/// sidecar's own catalog, and live connection status from the sidecar's
/// connection list (falling back to the index row). Degrades to an honest
/// `connectable:false` with a clear message when the sidecar is down or lacks
/// the provider — no fake stub, and curated connectors are unaffected.
fn merge_sidecar(
    c: &Value,
    user_id: &str,
    db: &crate::db::DbHandle,
    sv: &SidecarView,
    rows: &ConnRows,
) -> Value {
    let id = c.get("id").and_then(|i| i.as_str()).unwrap_or("");

    let (db_status, db_account) = rows
        .get(id)
        .map(|s| (s.status.clone(), s.account.clone()))
        .unwrap_or_else(|| ("disconnected".to_string(), String::new()));
    let accounts = rows.get(id).map(|s| s.accounts.clone()).unwrap_or_default();

    let mut out = c.clone();
    let mut provider_auth_type = String::from("unknown");
    if let Some(obj) = out.as_object_mut() {
        obj.insert("provider".to_string(), json!("allternit"));
        obj.insert("tier".to_string(), json!(3));
        obj.insert("mcp_backed".to_string(), json!(false));
        obj.insert("backend".to_string(), json!("open_connector"));
        match sv.providers.as_ref().and_then(|m| m.get(id)) {
            Some(p) => {
                provider_auth_type = p
                    .auth_types
                    .first()
                    .cloned()
                    .unwrap_or_else(|| "unknown".to_string());
                obj.insert(
                    "auth".to_string(),
                    json!({ "type": provider_auth_type, "owned": true, "synthesized": false }),
                );
                obj.insert("auth_type".to_string(), json!(provider_auth_type));
                obj.insert("connectable".to_string(), json!(true));
                obj.insert("executable".to_string(), json!(p.executable_actions > 0));
                // Same field name the curated 3 already populate from
                // connectors.meta.json — the frontend derives a real logo
                // from this domain via a favicon service either way.
                if let Some(homepage) = &p.homepage_url {
                    obj.insert("base_url".to_string(), json!(homepage));
                }
                // Tool names for the directory's Tools list; curated entries
                // that already carry full `tools` keep them.
                if !obj.contains_key("tools") && !p.tool_names.is_empty() {
                    obj.insert("toolNames".to_string(), json!(p.tool_names));
                    obj.insert("toolCount".to_string(), json!(p.tool_names.len()));
                }
            }
            None if sv.providers.is_none() => {
                obj.insert(
                    "auth".to_string(),
                    json!({ "type": "unknown", "owned": true, "synthesized": false }),
                );
                obj.insert("auth_type".to_string(), json!("unknown"));
                obj.insert("connectable".to_string(), json!(false));
                obj.insert("executable".to_string(), json!(false));
                obj.insert("setup".to_string(), json!({
                    "kind": "sidecar_unavailable",
                    "one_click": false,
                    "message": "Connector sidecar unavailable — the open-connector process is down or still starting. github/notion/slack are unaffected.",
                }));
            }
            None => {
                obj.insert(
                    "auth".to_string(),
                    json!({ "type": "unknown", "owned": true, "synthesized": false }),
                );
                obj.insert("auth_type".to_string(), json!("unknown"));
                obj.insert("connectable".to_string(), json!(false));
                obj.insert("executable".to_string(), json!(false));
                obj.insert("setup".to_string(), json!({
                    "kind": "not_in_sidecar_catalog",
                    "one_click": false,
                    "message": "This catalog entry has no matching provider in the vendored open-connector catalog yet.",
                }));
            }
        }
        // The sidecar can't sign this one in, but the vendor's official MCP server
        // can: Connect falls back to it (`connect_official`), so offer Connect.
        if let Some(server) = crate::official_mcp::signin_server(id) {
            obj.insert("official_server".to_string(), json!({ "url": server.url, "auth": server.auth }));
            if obj.get("connectable").and_then(Value::as_bool) != Some(true) {
                obj.insert("auth".to_string(), json!({ "type": "oauth2", "owned": true, "synthesized": false }));
                obj.insert("auth_type".to_string(), json!("oauth2"));
                obj.insert("connectable".to_string(), json!(true));
                obj.remove("setup");
            }
        }
        // Live sidecar status wins over the index row; lazily sync the row so
        // `refresh`/`disconnect`/`execute` see it too.
        if let Some(account) = sv.connections.get(id) {
            if db_status != "connected" {
                mark_sidecar_connected(db, id, user_id, &provider_auth_type, account);
            }
            // The default account is the one shown; the live sidecar label
            // only fills in when the default row has none yet.
            let shown = if db_status == "connected" && !db_account.is_empty() {
                db_account.clone()
            } else {
                account.clone()
            };
            obj.insert(
                "connection".to_string(),
                json!({ "status": "connected", "account": shown }),
            );
        } else {
            obj.insert(
                "connection".to_string(),
                json!({ "status": db_status, "account": db_account }),
            );
        }
        obj.insert("accounts".to_string(), json!(accounts));
    }
    out
}

/// Lazily sync the index row when the sidecar reports a live connection the DB
/// doesn't know about yet (e.g. OAuth completed in the popup while this row
/// was still 'pending'). Index-only: tokens stay NULL, backend='open_connector'.
fn mark_sidecar_connected(
    db: &crate::db::DbHandle,
    id: &str,
    user_id: &str,
    auth_type: &str,
    account: &str,
) {
    if let Ok(conn) = db.connect() {
        // The live connection is the legacy-named one (alias = user_id), so
        // it belongs to the row without an added-account connection name.
        let key: String = conn
            .query_row(
                "SELECT account_key FROM connector_connections
                 WHERE connector_id=?1 AND user_id=?2
                   AND json_extract(COALESCE(metadata,'{}'),'$.connection_name') IS NULL
                 ORDER BY is_default DESC, updated_at DESC LIMIT 1",
                params![id, user_id],
                |r| r.get(0),
            )
            .unwrap_or_default();
        let _ = conn.execute(
            "INSERT INTO connector_connections (id, connector_id, user_id, auth_type, status, account, backend, account_key)
             VALUES (?1, ?2, ?3, ?4, 'connected', ?5, 'open_connector', ?6)
             ON CONFLICT(connector_id, user_id, account_key) DO UPDATE SET
               status='connected', account=excluded.account, backend='open_connector',
               access_token=NULL, refresh_token=NULL, updated_at=CURRENT_TIMESTAMP",
            params![uuid::Uuid::new_v4().to_string(), id, user_id, auth_type, account, key],
        );
        let _ = settle_account(&conn, id, user_id, &key, account);
    }
}

/// Build a minimal catalog-shaped entry for a sidecar provider that has no
/// entry at all in Allternit's legacy 181-connector catalog. Fed through
/// `merge_sidecar` exactly like a real catalog entry — that function only
/// ever reads `id` from its input and otherwise sources everything from the
/// sidecar, so a synthesized base is indistinguishable downstream.
fn synthesize_sidecar_catalog_entry(
    id: &str,
    p: &crate::open_connector_proxy::ProviderSummary,
) -> Value {
    json!({
        "id": id,
        "name": p.display_name,
        "category": p.categories.first().cloned().unwrap_or_else(|| "Other".to_string()),
        "categories": p.categories,
        "description": p
            .description
            .clone()
            .unwrap_or_else(|| summarize_tools(&p.display_name, &p.tool_names)),
        "status": "available",
    })
}

/// One-line description from a provider's first actions, for the many
/// catalog providers that ship none: "Get catalog SKU, list orders, and
/// create an order." Falls back to a plain "Connect <name>." line.
fn summarize_tools(display_name: &str, tool_names: &[String]) -> String {
    // Lead with what the connector reads; "Delete object, …" is a poor
    // first impression for a storage service that also lists and searches.
    const READ_VERBS: &[&str] = &["search", "list", "get", "read", "find", "fetch", "query", "retrieve", "view", "lookup"];
    let is_read = |name: &String| {
        let base = name.rsplit('.').next().unwrap_or(name).to_lowercase();
        READ_VERBS.iter().any(|v| base.starts_with(v))
    };
    let ordered: Vec<&String> = tool_names
        .iter()
        .filter(|n| is_read(n))
        .chain(tool_names.iter().filter(|n| !is_read(n)))
        .collect();
    let mut phrases: Vec<String> = Vec::new();
    for name in ordered {
        let base = name.rsplit('.').next().unwrap_or(name);
        let phrase = base.replace(['_', '-'], " ").trim().to_lowercase();
        if phrase.is_empty() || phrases.contains(&phrase) {
            continue;
        }
        phrases.push(phrase);
        if phrases.len() == 3 {
            break;
        }
    }
    let joined = match phrases.len() {
        0 => return format!("Connect {display_name} to Allternit."),
        1 => phrases[0].clone(),
        2 => format!("{} and {}", phrases[0], phrases[1]),
        _ => format!("{}, {}, and {}", phrases[0], phrases[1], phrases[2]),
    };
    let mut chars = joined.chars();
    let first = chars.next().map(|c| c.to_uppercase().to_string()).unwrap_or_default();
    format!("{first}{} in {display_name}.", chars.as_str())
}

/// Every sidecar provider not already present in the legacy 181-entry catalog
/// (by id, after aliasing — `provider_summaries()` keys are already resolved
/// to the Allternit spelling when an alias exists). This is what closes the
/// gap between "Allternit's own catalog has 181 entries" and "open-connector
/// actually has 1,000+ providers": without this, only providers Allternit's
/// legacy catalog already happened to list could ever show up, no matter how
/// many the sidecar supports.
fn sidecar_only_entries(
    sv: &SidecarView,
    legacy_ids: &std::collections::HashSet<&str>,
) -> Vec<Value> {
    sv.providers
        .as_ref()
        .map(|providers| {
            providers
                .iter()
                .filter(|(id, _)| !legacy_ids.contains(id.as_str()))
                .map(|(id, p)| synthesize_sidecar_catalog_entry(id, p))
                .collect()
        })
        .unwrap_or_default()
}

async fn list_connectors(
    State(state): State<Arc<AppState>>,
    headers: axum::http::HeaderMap,
) -> impl IntoResponse {
    let user_id = caller(&headers);
    let db = state.db.clone();
    let sv = sidecar_view(&user_id).await;
    let sidecar_ok = sv.providers.is_some();
    sync_added_accounts(&db, &user_id, sv.added.clone()).await;
    let rows = fetch_connection_rows(&db, &user_id);
    let legacy = catalog_connectors();
    let legacy_ids: std::collections::HashSet<&str> = legacy
        .iter()
        .filter_map(|c| c.get("id").and_then(|i| i.as_str()))
        .collect();
    let mut list: Vec<Value> = legacy
        .iter()
        .map(|c| merge(c, &user_id, &db, &sv, &rows))
        .collect();
    for extra in sidecar_only_entries(&sv, &legacy_ids) {
        list.push(merge_sidecar(&extra, &user_id, &db, &sv, &rows));
    }
    let total = list.len();
    Json(json!({
        "connectors": list,
        "total": total,
        "source": "allternit-owned",
        "standard": "mcp+owned-oauth+openapi",
        "sidecar": if sidecar_ok { "ok" } else { "unavailable" },
    }))
}

/// Aggregate setup status for the three first-party connectors. This is
/// deployment-level state (not per-user) so the UI can show a single
/// "Finish setup" banner when any connector is not yet provisioned.
async fn connectors_setup_status(
    State(_state): State<Arc<AppState>>,
    headers: axum::http::HeaderMap,
) -> impl IntoResponse {
    let _user_id = caller(&headers);

    let mail_status = crate::agent_email_routes::agent_email_status_value().await;
    let mail_configured = mail_status
        .get("configured")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let mail_reachable = mail_status
        .get("reachable")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let mail_domain = mail_status
        .get("domain")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string());

    let sidecar_healthy = crate::open_connector_proxy::is_reachable().await;
    let sidecar_url = crate::open_connector_proxy::sidecar_url();

    let configured_oauth: std::collections::HashSet<String> =
        match crate::open_connector_proxy::configured_oauth_services().await {
            Ok(services) => services.into_iter().collect(),
            Err(_) => std::collections::HashSet::new(),
        };

    let oauth_check = |service: &str| -> Value {
        let configured = configured_oauth.contains(service);
        json!({
            "configured": configured,
            "setup_hint": if configured {
                Value::Null
            } else {
                json!(format!("Run ./scripts/install-connectors.sh to register the OAuth app for {service}."))
            }
        })
    };

    let all_ready = mail_configured && mail_reachable && sidecar_healthy
        && configured_oauth.contains("gmail")
        && configured_oauth.contains("googledrive");

    Json(json!({
        "ready": all_ready,
        "checks": {
            "allternit_mail": {
                "configured": mail_configured,
                "reachable": mail_reachable,
                "domain": mail_domain,
                "setup_hint": if mail_configured { Value::Null } else {
                    json!("Run ./scripts/install-connectors.sh to deploy Allternit Mail to your Cloudflare account.")
                }
            },
            "sidecar": {
                "healthy": sidecar_healthy,
                "url": sidecar_url,
                "setup_hint": if sidecar_healthy { Value::Null } else {
                    json!("Start the open-connector sidecar with ./dev/scripts/start-connector-sidecar.sh, or run ./scripts/install-connectors.sh.")
                }
            },
            "gmail": oauth_check("gmail"),
            "google_drive": oauth_check("googledrive"),
        }
    }))
}

async fn get_connector(
    State(state): State<Arc<AppState>>,
    headers: axum::http::HeaderMap,
    Path(id): Path<String>,
) -> impl IntoResponse {
    let user_id = caller(&headers);
    let rows = fetch_connection_rows(&state.db, &user_id);
    match find_catalog(&id) {
        Some(c) => {
            let sv = sidecar_view(&user_id).await;
            (
                StatusCode::OK,
                Json(merge(&c, &user_id, &state.db, &sv, &rows)),
            )
        }
        None => {
            // Not in the legacy 181-entry catalog — check whether it's one of
            // the ~950 sidecar-only providers before giving up.
            let sv = sidecar_view(&user_id).await;
            match sv.providers.as_ref().and_then(|m| m.get(&id)) {
                Some(p) => {
                    let base = synthesize_sidecar_catalog_entry(&id, p);
                    (
                        StatusCode::OK,
                        Json(merge_sidecar(&base, &user_id, &state.db, &sv, &rows)),
                    )
                }
                None => (
                    StatusCode::NOT_FOUND,
                    Json(json!({ "error": "connector_not_found", "id": id })),
                ),
            }
        }
    }
}

#[derive(Deserialize)]
struct ConnectBody {
    via: Option<String>,
    api_key: Option<String>,
    values: Option<Value>,
    /// `allternit-mail` only: the agent to provision a mailbox for.
    agent_id: Option<String>,
    /// Connect ANOTHER account instead of reconnecting the default one.
    #[serde(default)]
    add: bool,
}

async fn connect_connector(
    State(state): State<Arc<AppState>>,
    headers: axum::http::HeaderMap,
    Path(id): Path<String>,
    body: Option<Json<ConnectBody>>,
) -> axum::response::Response {
    let user_id = caller(&headers);
    let (status, Json(out)) = connect_catalog(&state, &headers, &id, body).await;
    // No way to issue a sign-in on the catalog path: use the vendor's official MCP
    // server when it registers clients itself (see `official_mcp`).
    if let Some(server) = crate::official_mcp::fallback_for(&id, &out) {
        return connect_official(&state, &user_id, &id, server).await;
    }
    (status, Json(out)).into_response()
}

/// Sign in to `server` for catalog connector `id`: the user's MCP connector for its
/// URL (reused or created), a pending `official_mcp` index row, and the MCP OAuth
/// start's `authorize_url` in the shape every client already handles.
async fn connect_official(
    state: &Arc<AppState>,
    user_id: &str,
    id: &str,
    server: &'static crate::official_mcp::OfficialServer,
) -> axum::response::Response {
    let (db, uid) = (state.db.clone(), user_id.to_string());
    let mcp_id = match tokio::task::spawn_blocking(move || {
        let conn = db.connect()?;
        crate::official_mcp::ensure_mcp_connector(&conn, &uid, server)
    })
    .await
    {
        Ok(Ok(mcp_id)) => mcp_id,
        Ok(Err(e)) => return (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({ "error": e.to_string() }))).into_response(),
        Err(e) => return (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({ "error": format!("db task: {e}") }))).into_response(),
    };
    let start = match crate::mcp_directory_routes::start_oauth(state, user_id, &mcp_id, false).await {
        Ok(s) => s,
        Err(e) => return e.into_response(),
    };
    let meta = json!({ "official_mcp": { "mcp_connector_id": mcp_id, "url": server.url } }).to_string();
    match start {
        crate::mcp_directory_routes::OAuthStart::Authorize(url) => {
            if let Err(e) = persist_pending(&state.db, user_id, id, crate::official_mcp::AUTH_TYPE, meta, false).await {
                return (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({ "error": e }))).into_response();
            }
            (
                StatusCode::OK,
                Json(json!({
                    "status": "authorization_required",
                    "auth_type": "oauth2",
                    "owned": true,
                    "connector": id,
                    "authorize_url": url,
                    "backend": "official_mcp",
                    "mcp_connector_id": mcp_id,
                    "server_url": server.url,
                    "instructions": format!("Open authorize_url and approve Allternit in {}; the sign-in returns to Allternit to finish.", server.name),
                })),
            )
                .into_response()
        }
        // Managed sign-in finished without a browser (or refused): that answer as is.
        crate::mcp_directory_routes::OAuthStart::Done(r) => r,
    }
}

async fn connect_catalog(
    state: &Arc<AppState>,
    headers: &axum::http::HeaderMap,
    id: &str,
    body: Option<Json<ConnectBody>>,
) -> (StatusCode, Json<Value>) {
    let id = id.to_string();
    // Legacy 181-entry catalog first; falls through to a bare `{id}` stub for
    // the ~950 sidecar-only providers (never in that catalog by design — see
    // `sidecar_only_entries`). `connect_sidecar` verifies real existence via
    // `sidecar::get_provider` and 404s honestly if the id is wrong.
    let c = find_catalog(&id).unwrap_or_else(|| json!({ "id": id }));
    let m = meta_for(&id);
    let user_id = caller(&headers);
    let body = body.map(|Json(b)| b).unwrap_or(ConnectBody {
        via: None,
        api_key: None,
        values: None,
        agent_id: None,
        add: false,
    });
    let add = body.add;
    if id == ALLTERNIT_MAIL_ID {
        return connect_allternit_mail(&state, &user_id, body).await;
    }
    // Managed sign-in wins when the user's org turned it on for this connector.
    // An explicit `via` (e.g. "oauth2" from "Connect with sign-in instead") is
    // the user's choice and is honoured as is.
    match body.via.as_deref() {
        Some("managed") => return connect_managed(&state, &user_id, &id, &c, &m, None).await,
        None => {
            let cloud = crate::managed_auth::cloud();
            if let Some(cfg) = crate::managed_auth::applicable_config(cloud.as_ref(), &user_id, &id).await {
                return connect_managed(&state, &user_id, &id, &c, &m, Some(cfg)).await;
            }
        }
        Some(_) => {}
    }
    if !is_curated(&id) {
        return connect_sidecar(&state, &user_id, &id, &c, body).await;
    }
    let via = body.via.unwrap_or_else(|| {
        m.get("auth_type")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string()
    });

    match via.as_str() {
        "local_cli" => connect_local_cli(&state, &user_id, &id, &c, &m, add).await,
        "api_key" => {
            connect_api_key(
                &state,
                &user_id,
                &id,
                &c,
                body.api_key.as_deref(),
                body.values.as_ref(),
                add,
            )
            .await
        }
        "oauth2" => connect_oauth2(&state, &user_id, &id, &c, &m, add).await,
        "device_flow" => connect_device(&state, &user_id, &id, &c, &m, add).await,
        other => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "unsupported_auth_type", "via": other })),
        ),
    }
}

/// Connect a non-curated connector via the open-connector sidecar. The secret
/// lands only in the sidecar's encrypted store; Rust keeps an index row
/// (backend='open_connector', tokens NULL). Response shapes match exactly what
/// `owned-connector.ts` already expects, so the frontend needs no changes.
async fn connect_sidecar(
    state: &Arc<AppState>,
    user_id: &str,
    id: &str,
    c: &Value,
    body: ConnectBody,
) -> (StatusCode, Json<Value>) {
    use crate::open_connector_proxy as sidecar;
    let provider = match sidecar::get_provider(id).await {
        Ok(p) => p,
        Err(e) if e.unreachable => {
            return (
                StatusCode::BAD_GATEWAY,
                Json(
                    json!({ "error": "sidecar_unavailable", "id": id, "message": "Connector sidecar unavailable — the open-connector process is down or still starting." }),
                ),
            );
        }
        Err(e) => {
            return (
                StatusCode::NOT_FOUND,
                Json(json!({ "error": "connector_not_found", "id": id, "message": e.message })),
            );
        }
    };
    let auth_types: Vec<String> = provider
        .get("authTypes")
        .and_then(|v| v.as_array())
        .map(|a| {
            a.iter()
                .filter_map(|x| x.as_str().map(|s| s.to_string()))
                .collect()
        })
        .unwrap_or_default();
    let via = body
        .via
        .clone()
        .unwrap_or_else(|| auth_types.first().cloned().unwrap_or_default());
    // Which account row / sidecar connectionName this connect authorises.
    let target = match resolve_sidecar_target(&state.db, user_id, id, body.add).await {
        Ok(t) => t,
        Err(e) => {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({ "error": e })),
            )
        }
    };

    match via.as_str() {
        "oauth2" => {
            let auth = match sidecar::start_oauth(id, &target.conn_name).await {
                Ok(a) => a,
                Err(e) if e.unreachable => {
                    return (
                        StatusCode::BAD_GATEWAY,
                        Json(
                            json!({ "error": "sidecar_unavailable", "id": id, "message": "Connector sidecar unavailable — the open-connector process is down or still starting." }),
                        ),
                    );
                }
                Err(e) if sidecar_oauth_app_missing(&e) => {
                    return oauth_app_not_configured(id);
                }
                Err(e) => {
                    return (
                        StatusCode::from_u16(e.status).unwrap_or(StatusCode::BAD_GATEWAY),
                        Json(
                            json!({ "error": "sidecar_oauth_failed", "id": id, "message": e.message }),
                        ),
                    );
                }
            };
            // A sidecar started with the cloud return origin: tag its state with this
            // runtime so api.allternit.com can carry the browser back here.
            let authorize_url = crate::oauth_return::tag_sidecar_authorize_url(
                auth.get("authorizationUrl").and_then(|v| v.as_str()).unwrap_or(""),
                &crate::oauth_return::ReturnPlan::current(),
            );
            if authorize_url.is_empty() {
                return (
                    StatusCode::BAD_GATEWAY,
                    Json(
                        json!({ "error": "sidecar_bad_response", "id": id, "message": "Sidecar returned no authorizationUrl — is an OAuth client configured for this provider?" }),
                    ),
                );
            }
            if let Err(e) =
                persist_sidecar_row(&state.db, user_id, id, "oauth2", "pending", "", &target).await
            {
                return (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    Json(json!({ "error": e })),
                );
            }
            (
                StatusCode::OK,
                Json(json!({
                    "status": "authorization_required",
                    "auth_type": "oauth2",
                    "owned": true,
                    "connector": c.get("id"),
                    "authorize_url": authorize_url,
                    "backend": "open_connector",
                    "instructions": "Open authorize_url, approve Allternit; the provider redirects back to the Allternit callback, which forwards to the connector sidecar to finish.",
                })),
            )
        }
        "api_key" => {
            let key = body
                .api_key
                .map(|s| s.trim().to_string())
                .unwrap_or_default();
            if key.is_empty() {
                return (
                    StatusCode::BAD_REQUEST,
                    Json(json!({ "error": "api_key_required", "id": id })),
                );
            }
            let resp = sidecar::upsert_credential(
                id,
                &target.conn_name,
                json!({ "authType": "api_key", "values": { "apiKey": key } }),
            )
            .await;
            finish_sidecar_connect(state, user_id, id, c, "api_key", resp, &target).await
        }
        "no_auth" => {
            let resp =
                sidecar::upsert_credential(id, &target.conn_name, json!({ "authType": "no_auth" })).await;
            finish_sidecar_connect(state, user_id, id, c, "no_auth", resp, &target).await
        }
        "custom_credential" => {
            let values = body
                .values
                .and_then(|v| v.as_object().cloned())
                .unwrap_or_default();
            if values.is_empty() {
                return (
                    StatusCode::BAD_REQUEST,
                    Json(
                        json!({ "error": "custom_credential_requires_values", "id": id, "message": "This provider needs structured credentials. Pass them in `values`." }),
                    ),
                );
            }
            let resp = sidecar::upsert_credential(
                id,
                &target.conn_name,
                json!({ "authType": "custom_credential", "values": values }),
            )
            .await;
            finish_sidecar_connect(state, user_id, id, c, "custom_credential", resp, &target).await
        }
        other => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "unsupported_auth_type", "via": other })),
        ),
    }
}

/// Shared tail for the non-OAuth sidecar connect paths: on success, upsert the
/// index row (status='connected', tokens NULL, backend='open_connector') and
/// return the exact `{status:"connected", ...}` shape the frontend expects.
async fn finish_sidecar_connect(
    state: &Arc<AppState>,
    user_id: &str,
    id: &str,
    c: &Value,
    auth_type: &str,
    resp: Result<Value, crate::open_connector_proxy::ProxyError>,
    target: &SidecarTarget,
) -> (StatusCode, Json<Value>) {
    let r = match resp {
        Ok(r) => r,
        Err(e) if e.unreachable => {
            return (
                StatusCode::BAD_GATEWAY,
                Json(
                    json!({ "error": "sidecar_unavailable", "id": id, "message": "Connector sidecar unavailable — the open-connector process is down or still starting." }),
                ),
            );
        }
        Err(e) => {
            return (
                StatusCode::from_u16(e.status).unwrap_or(StatusCode::BAD_GATEWAY),
                Json(json!({ "error": "sidecar_connect_failed", "id": id, "message": e.message })),
            );
        }
    };
    let account = r
        .get("profile")
        .and_then(|p| p.get("displayName"))
        .and_then(|v| v.as_str())
        .or_else(|| r.get("alias").and_then(|v| v.as_str()))
        .unwrap_or("")
        .to_string();
    match persist_sidecar_row(&state.db, user_id, id, auth_type, "connected", &account, target).await {
        Ok(()) => (
            StatusCode::OK,
            Json(json!({
                "status": "connected",
                "connector": c.get("id"),
                "auth_type": auth_type,
                "owned": true,
                "account": account,
                "backend": "open_connector",
            })),
        ),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": e })),
        ),
    }
}

/// Upsert the sidecar-backed index row. Index-only: access_token/refresh_token
/// are always NULL — the sidecar's own encrypted SQLite is the token vault.
async fn persist_sidecar_row(
    db: &crate::db::DbHandle,
    user_id: &str,
    id: &str,
    auth_type: &str,
    status: &str,
    account: &str,
    target: &SidecarTarget,
) -> Result<(), String> {
    let db = db.clone();
    let uid = user_id.to_string();
    let id_s = id.to_string();
    let at = auth_type.to_string();
    let st = status.to_string();
    let acc = account.to_string();
    let key = target.key.clone();
    // Only added accounts carry a connection name; the default keeps the bare
    // user id and needs no metadata.
    let metadata = (target.conn_name != user_id)
        .then(|| json!({ "connection_name": target.conn_name }).to_string());
    tokio::task::spawn_blocking(move || {
        let conn = db.connect().map_err(|e| e.to_string())?;
        conn.execute(
            "INSERT INTO connector_connections (id, connector_id, user_id, auth_type, status, account, backend, account_key, metadata)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, 'open_connector', ?7, ?8)
             ON CONFLICT(connector_id, user_id, account_key) DO UPDATE SET
               auth_type=excluded.auth_type, status=excluded.status, account=excluded.account,
               backend='open_connector', access_token=NULL, refresh_token=NULL,
               metadata=COALESCE(excluded.metadata, metadata),
               updated_at=CURRENT_TIMESTAMP",
            params![uuid::Uuid::new_v4().to_string(), id_s, uid, at, st, acc, key, metadata],
        )
        .map_err(|e| e.to_string())?;
        settle_account(&conn, &id_s, &uid, &key, &acc).map_err(|e| e.to_string())?;
        Ok(())
    })
    .await
    .map_err(|e| format!("db task: {}", e))?
}

/// Refresh/reconnect an existing connection using how it was originally authed:
/// local_cli re-derives + re-seals the token (e.g. re-run `gh auth token`);
/// oauth2 / device_flow re-open the owned authorization; api_key must re-POST
/// /connect with the key. Never stores plaintext.
async fn refresh_connector(
    State(state): State<Arc<AppState>>,
    headers: axum::http::HeaderMap,
    Path(id): Path<String>,
) -> axum::response::Response {
    // Signed in through the vendor's official MCP server: refresh is that sign-in again.
    let (db, uid, id_s) = (state.db.clone(), caller(&headers), id.clone());
    let official = tokio::task::spawn_blocking(move || {
        db.connect().ok().and_then(|conn| {
            conn.query_row(
                "SELECT auth_type FROM connector_connections WHERE connector_id=?1 AND user_id=?2 ORDER BY is_default DESC, updated_at DESC LIMIT 1",
                params![id_s, uid],
                |r| r.get::<_, String>(0),
            )
            .ok()
        })
    })
    .await
    .ok()
    .flatten()
    .as_deref()
        == Some(crate::official_mcp::AUTH_TYPE);
    if let Some(server) = crate::official_mcp::signin_server(&id).filter(|_| official) {
        return connect_official(&state, &caller(&headers), &id, server).await;
    }
    refresh_catalog(state, headers, id).await.into_response()
}

async fn refresh_catalog(
    state: Arc<AppState>,
    headers: axum::http::HeaderMap,
    id: String,
) -> (StatusCode, Json<Value>) {
    // See `connect_connector` for why this falls back to a bare stub instead
    // of 404ing for sidecar-only ids.
    let c = find_catalog(&id).unwrap_or_else(|| json!({ "id": id }));
    let m = meta_for(&id);
    let user_id = caller(&headers);

    let db = state.db.clone();
    let id_s = id.to_string();
    let uid = user_id.clone();
    let row = tokio::task::spawn_blocking(move || {
        let conn = db.connect()?;
        conn.query_row(
            "SELECT auth_type, status FROM connector_connections WHERE connector_id=?1 AND user_id=?2 ORDER BY is_default DESC, updated_at DESC LIMIT 1",
            params![id_s, uid],
            |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
        )
    })
    .await;
    let (stored_auth, _stored_status) = match row {
        Ok(Ok(v)) => v,
        _ => {
            return (
                StatusCode::CONFLICT,
                Json(
                    json!({ "error": "not_connected", "id": id, "message": "Nothing to refresh — connect this connector first." }),
                ),
            )
        }
    };

    if stored_auth == "managed" {
        return connect_managed(&state, &user_id, &id, &c, &m, None).await;
    }
    if !is_curated(&id) {
        // Sidecar-backed: oauth2 re-opens the sidecar authorization; api_key
        // rotation is a fresh /connect, same as the rust-native rule.
        return match stored_auth.as_str() {
            "api_key" => (
                StatusCode::BAD_REQUEST,
                Json(
                    json!({ "error": "api_key_refresh_via_connect", "id": id, "message": "Re-POST /connect with {\"api_key\":\"...\"} to rotate an api_key connector." }),
                ),
            ),
            other => {
                connect_sidecar(
                    &state,
                    &user_id,
                    &id,
                    &c,
                    ConnectBody {
                        via: Some(other.to_string()),
                        api_key: None,
                        values: None,
                        agent_id: None,
                        add: false,
                    },
                )
                .await
            }
        };
    }

    match stored_auth.as_str() {
        "local_cli" => connect_local_cli(&state, &user_id, &id, &c, &m, false).await,
        "oauth2" => connect_oauth2(&state, &user_id, &id, &c, &m, false).await,
        "device_flow" => connect_device(&state, &user_id, &id, &c, &m, false).await,
        "api_key" => (
            StatusCode::BAD_REQUEST,
            Json(
                json!({ "error": "api_key_refresh_via_connect", "id": id, "message": "Re-POST /connect with {\"api_key\":\"...\"} to rotate an api_key connector." }),
            ),
        ),
        other => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "unsupported_auth_type", "via": other })),
        ),
    }
}

fn managed_error_response(status: StatusCode, e: &crate::managed_auth::ManagedError) -> axum::response::Response {
    (status, Json(json!({ "error": { "code": e.code, "message": e.message } }))).into_response()
}

/// `GET /api/v1/managed-auth/configs`: the managed configs this user may use
/// (no secrets), so Settings can show which connectors sign in through the org.
async fn managed_configs_route(headers: axum::http::HeaderMap) -> axum::response::Response {
    let user_id = caller(&headers);
    let cloud = crate::managed_auth::cloud();
    match crate::managed_auth::configs(cloud.as_ref(), &user_id).await {
        Ok(list) => Json(json!({ "configs": list })).into_response(),
        Err(e) if e.code == "not_paired" || e.code == "other_account" => Json(json!({ "configs": [], "reason": e.message })).into_response(),
        Err(e) => managed_error_response(StatusCode::BAD_GATEWAY, &e),
    }
}

#[derive(Deserialize)]
struct LocalIdJagBody {
    connector_id: Option<String>,
    /// The MCP server URL a client (gizzi) is connecting to; matched against each config's `resource`.
    server_url: Option<String>,
    org_id: Option<String>,
}

/// `POST /api/v1/managed-auth/id-jag` (local, for gizzi's `allternit` IdP mode):
/// an ID-JAG for a connector or MCP server URL, fetched from cloud-api with this
/// runtime's device credential, plus the vendor client credentials gizzi needs for
/// the JWT-bearer step. Only for the user this runtime is paired as; `not_configured`
/// (404) tells the client to use its normal sign-in. Never cached.
async fn managed_idjag_route(headers: axum::http::HeaderMap, Json(body): Json<LocalIdJagBody>) -> axum::response::Response {
    let user_id = caller(&headers);
    let cloud = crate::managed_auth::cloud();
    // 503: whether this server is managed can't be known right now (not paired,
    // cloud down); the client keeps its normal sign-in. 404: not managed.
    let list = match crate::managed_auth::configs(cloud.as_ref(), &user_id).await {
        Ok(list) => list,
        Err(e) => return managed_error_response(StatusCode::SERVICE_UNAVAILABLE, &e),
    };
    let cfg = list.iter().find(|c| {
        body.org_id.as_deref().map_or(true, |o| c.org_id == o)
            && match (&body.connector_id, &body.server_url) {
                (Some(id), _) => &c.connector_id == id,
                (None, Some(url)) => crate::managed_auth::same_resource(&c.resource, url),
                (None, None) => false,
            }
    });
    let Some(cfg) = cfg else {
        let e = crate::managed_auth::ManagedError::from_cloud(404, &json!({ "error": { "code": "not_configured" } }));
        return managed_error_response(StatusCode::NOT_FOUND, &e);
    };
    match crate::managed_auth::request_id_jag(cloud.as_ref(), &user_id, &cfg.connector_id, Some(&cfg.org_id)).await {
        Ok(jag) => (
            [(axum::http::header::CACHE_CONTROL, "no-store")],
            Json(json!({
                "id_jag": jag.id_jag,
                "token_endpoint": jag.token_endpoint,
                "client_id": jag.client_id,
                "client_secret": jag.client_secret,
                "expires_in": jag.expires_in,
                "connector_id": cfg.connector_id,
                "org_id": cfg.org_id,
                "as_issuer": cfg.as_issuer,
                "resource": cfg.resource,
                "scopes": cfg.scopes,
            })),
        )
            .into_response(),
        Err(e) => {
            let status = if e.code.starts_with("cloud_") { StatusCode::BAD_GATEWAY } else { StatusCode::FORBIDDEN };
            managed_error_response(status, &e)
        }
    }
}

/// The meta's `managed` block, when complete.
fn managed_hint(m: &Value) -> Option<Value> {
    let b = m.get("managed")?;
    let field = |k: &str| b.get(k).and_then(|v| v.as_str()).filter(|v| v.starts_with("https://"));
    Some(json!({ "as_issuer": field("as_issuer")?, "token_endpoint": field("token_endpoint")?, "resource": field("resource")? }))
}

/// Whether the connector also has a normal sign-in to offer after a managed
/// failure ("Connect with sign-in instead"). Sidecar connectors run their own
/// OAuth; curated ones say so in their meta.
fn has_sign_in(id: &str, m: &Value) -> bool {
    if !is_curated(id) {
        return true;
    }
    let alt = m.get("alt").and_then(|a| a.as_array()).cloned().unwrap_or_default();
    m.get("auth_type").and_then(|v| v.as_str()) == Some("oauth2") || alt.iter().any(|a| a.as_str() == Some("oauth2"))
}

/// Managed sign-in (`managed_auth`): org config → ID-JAG from cloud-api → RFC 7523
/// grant at the vendor. No browser. A failure is a plain error with the normal
/// sign-in offered as a separate button — never a silent fallback.
async fn connect_managed(
    state: &Arc<AppState>,
    user_id: &str,
    id: &str,
    c: &Value,
    m: &Value,
    cfg: Option<crate::managed_auth::ManagedConfig>,
) -> (StatusCode, Json<Value>) {
    let cloud = crate::managed_auth::cloud();
    let fallback = has_sign_in(id, m);
    let refused = |e: crate::managed_auth::ManagedError| (StatusCode::CONFLICT, Json(e.to_json(id, fallback)));
    let cfg = match cfg {
        Some(cfg) => cfg,
        None => match crate::managed_auth::configs(cloud.as_ref(), user_id).await {
            Ok(list) => match crate::managed_auth::pick_config(&list, id, None) {
                Some(cfg) => cfg.clone(),
                None => return refused(crate::managed_auth::ManagedError::from_cloud(404, &json!({ "error": { "code": "not_configured" } }))),
            },
            Err(e) => return refused(e),
        },
    };
    let allow_private = crate::mcp_apps::allow_private_hosts();
    let tokens = match crate::managed_auth::grant(cloud.as_ref(), user_id, &cfg, allow_private).await {
        Ok(t) => t,
        Err(e) => {
            tracing::warn!(connector_id = id, code = %e.code, "managed connect refused");
            return refused(e);
        }
    };
    let name = c.get("name").and_then(|v| v.as_str()).unwrap_or(id).to_string();
    let (db, uid, cfg2) = (state.db.clone(), user_id.to_string(), cfg.clone());
    let saved = tokio::task::spawn_blocking(move || db.connect().and_then(|conn| crate::managed_auth::store(&conn, &uid, &name, &cfg2, &tokens))).await;
    match saved {
        Ok(Ok(mcp_connector_id)) => (
            StatusCode::OK,
            Json(json!({
                "status": "connected",
                "connector": id,
                "auth_type": "managed",
                "owned": true,
                "org_id": cfg.org_id,
                "mcp_connector_id": mcp_connector_id,
            })),
        ),
        Ok(Err(e)) => (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({ "error": e.to_string() }))),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({ "error": format!("db task: {e}") }))),
    }
}

/// The user's default account of `id` when it is a managed one: its config.
async fn managed_default(db: &crate::db::DbHandle, user_id: &str, id: &str) -> Option<crate::managed_auth::ManagedConfig> {
    let (db, uid, id_s) = (db.clone(), user_id.to_string(), id.to_string());
    let meta: Option<String> = tokio::task::spawn_blocking(move || {
        db.connect().ok()?.query_row(
            "SELECT s.metadata FROM connector_connections c
               JOIN mcp_oauth_sessions s ON s.mcp_connector_id = json_extract(c.metadata, '$.managed.mcp_connector_id')
              WHERE c.connector_id=?1 AND c.user_id=?2 AND c.is_default=1 AND c.auth_type='managed'
                AND s.state LIKE 'managed:%' LIMIT 1",
            params![id_s, uid],
            |r| r.get(0),
        )
        .ok()
    })
    .await
    .ok()
    .flatten();
    let (_, cfg) = crate::managed_auth::config_from_session(&serde_json::from_str(&meta?).ok()?)?;
    Some(cfg)
}

/// New managed token for the REST execute path (both copies updated).
async fn regrant_execute(state: &Arc<AppState>, user_id: &str, id: &str, c: &Value) -> Result<String, (StatusCode, Json<Value>)> {
    let m = meta_for(id);
    let Some(cfg) = managed_default(&state.db, user_id, id).await else {
        return Err((StatusCode::CONFLICT, Json(json!({ "error": "not_connected", "id": id }))));
    };
    let name = c.get("name").and_then(|v| v.as_str()).unwrap_or(id).to_string();
    let cloud = crate::managed_auth::cloud();
    match crate::managed_auth::regrant(state, cloud.as_ref(), user_id, None, &name, &cfg, crate::mcp_apps::allow_private_hosts()).await {
        Ok(tokens) => Ok(tokens["access_token"].as_str().unwrap_or_default().to_string()),
        Err(e) => Err((StatusCode::CONFLICT, Json(e.to_json(id, has_sign_in(id, &m))))),
    }
}

async fn connect_local_cli(
    state: &Arc<AppState>,
    user_id: &str,
    id: &str,
    c: &Value,
    m: &Value,
    add: bool,
) -> (StatusCode, Json<Value>) {
    let lc = m.get("local_cli").cloned().unwrap_or_else(|| json!({}));
    let cmd = lc
        .get("cmd")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let token_args: Vec<String> = lc
        .get("token_args")
        .and_then(|v| v.as_array())
        .map(|a| {
            a.iter()
                .filter_map(|x| x.as_str().map(|s| s.to_string()))
                .collect()
        })
        .unwrap_or_default();
    let account_args: Vec<String> = lc
        .get("account_args")
        .and_then(|v| v.as_array())
        .map(|a| {
            a.iter()
                .filter_map(|x| x.as_str().map(|s| s.to_string()))
                .collect()
        })
        .unwrap_or_default();

    if cmd.is_empty() || token_args.is_empty() {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "local_cli_not_configured", "id": id })),
        );
    }

    // Run `<cmd> <token_args>` (e.g. `gh auth token`).
    let token_out = tokio::process::Command::new(&cmd)
        .args(&token_args)
        .output()
        .await;
    let token = match token_out {
        Ok(o) if o.status.success() => String::from_utf8_lossy(&o.stdout).trim().to_string(),
        Ok(o) => {
            let stderr = String::from_utf8_lossy(&o.stderr).trim().to_string();
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({
                    "error": "local_cli_not_authenticated",
                    "id": id,
                    "message": format!("`{}` is not authenticated. Run the login flow once (e.g. `gh auth login`).", cmd),
                    "stderr": stderr,
                })),
            );
        }
        Err(e) => {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({
                    "error": "local_cli_missing",
                    "id": id,
                    "message": format!("`{}` not found on this machine: {}. Install it and authenticate once.", cmd, e),
                })),
            );
        }
    };

    if token.is_empty() {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "local_cli_empty_token", "id": id })),
        );
    }

    // Best-effort account label (e.g. `gh api user --jq .login`).
    let mut account = String::new();
    if !account_args.is_empty() {
        if let Ok(o) = tokio::process::Command::new(&cmd)
            .args(&account_args)
            .output()
            .await
        {
            if o.status.success() {
                account = String::from_utf8_lossy(&o.stdout).trim().to_string();
            }
        }
    }

    let db = state.db.clone();
    let cid = uuid::Uuid::new_v4().to_string();
    let id_s = id.to_string();
    let uid = user_id.to_string();
    let tok = crate::token_crypto::seal(&token);
    let acc = account.clone();
    let scopes = m
        .get("scopes")
        .cloned()
        .unwrap_or_else(|| json!([]))
        .to_string();
    let res = tokio::task::spawn_blocking(move || {
        let conn = db.connect()?;
        let key = write_key(&conn, &id_s, &uid, add, &acc)?;
        conn.execute(
            "INSERT INTO connector_connections (id, connector_id, user_id, auth_type, status, access_token, account, scopes, account_key)
             VALUES (?1, ?2, ?3, 'local_cli', 'connected', ?4, ?5, ?6, ?7)
             ON CONFLICT(connector_id, user_id, account_key) DO UPDATE SET
               auth_type='local_cli', status='connected', access_token=excluded.access_token,
               account=excluded.account, scopes=excluded.scopes, updated_at=CURRENT_TIMESTAMP",
            params![cid, id_s, uid, tok, acc, scopes, key],
        )?;
        settle_account(&conn, &id_s, &uid, &key, &acc)?;
        Ok::<_, rusqlite::Error>(())
    })
    .await;

    match res {
        Ok(Ok(())) => (
            StatusCode::OK,
            Json(json!({
                "status": "connected",
                "connector": c.get("id"),
                "auth_type": "local_cli",
                "owned": true,
                "account": account,
            })),
        ),
        Ok(Err(e)) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": e.to_string() })),
        ),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": format!("db task: {}", e) })),
        ),
    }
}

async fn connect_api_key(
    state: &Arc<AppState>,
    user_id: &str,
    id: &str,
    c: &Value,
    api_key: Option<&str>,
    values: Option<&Value>,
    add: bool,
) -> (StatusCode, Json<Value>) {
    let key = if let Some(k) = api_key.map(str::trim).filter(|s| !s.is_empty()) {
        k.to_string()
    } else if let Some(v) = values {
        if let Some(s) = v.as_str() {
            s.trim().to_string()
        } else if v.is_object() && !v.as_object().unwrap().is_empty() {
            if let Some(ak) = v.get("apiKey").or_else(|| v.get("api_key")).and_then(|s| s.as_str()) {
                ak.trim().to_string()
            } else {
                v.to_string()
            }
        } else {
            String::new()
        }
    } else {
        String::new()
    };

    if key.is_empty() {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "api_key_required", "id": id })),
        );
    }
    let db = state.db.clone();
    let cid = uuid::Uuid::new_v4().to_string();
    let id_s = id.to_string();
    let uid = user_id.to_string();
    let key = crate::token_crypto::seal(&key);
    let res = tokio::task::spawn_blocking(move || {
        let conn = db.connect()?;
        // No provider identity comes with a bare key: `add` makes a new
        // pending-keyed account, otherwise the default row is rotated.
        let row_key = write_key(&conn, &id_s, &uid, add, "")?;
        conn.execute(
            "INSERT INTO connector_connections (id, connector_id, user_id, auth_type, status, access_token, account_key)
             VALUES (?1, ?2, ?3, 'api_key', 'connected', ?4, ?5)
             ON CONFLICT(connector_id, user_id, account_key) DO UPDATE SET
               auth_type='api_key', status='connected', access_token=excluded.access_token, updated_at=CURRENT_TIMESTAMP",
            params![cid, id_s, uid, key, row_key],
        )?;
        settle_account(&conn, &id_s, &uid, &row_key, "")?;
        Ok::<_, rusqlite::Error>(())
    })
    .await;
    match res {
        Ok(Ok(())) => (
            StatusCode::OK,
            Json(
                json!({ "status": "connected", "connector": c.get("id"), "auth_type": "api_key", "owned": true }),
            ),
        ),
        Ok(Err(e)) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": e.to_string() })),
        ),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": format!("db task: {}", e) })),
        ),
    }
}

#[derive(Deserialize)]
pub(crate) struct ExecuteBody {
    pub(crate) tool: Option<String>,
    pub(crate) input: Option<Value>,
    pub(crate) path: Option<String>,
    pub(crate) method: Option<String>,
    /// Which connected account to use: an account row id ...
    #[serde(default, alias = "connectionId")]
    pub(crate) connection_id: Option<String>,
    /// ... or its email / name (case-insensitive). Neither: the default.
    #[serde(default)]
    account: Option<String>,
    /// The approval a held mail send is retried with (`mail_connector_bridge`).
    #[serde(default, alias = "approvalId")]
    approval_id: Option<String>,
}

/// Synthesized connector-MCP: execute any tool declared in `meta.tools[]` against
/// `meta.base_url` — no per-connector Rust code. Supports `{path}` templating from
/// input, GET/DELETE query pass-through, and JSON body for POST/PUT/PATCH. Optional
/// `query` / `body` arrays in a tool entry restrict which input keys are forwarded;
/// otherwise GET forwards all leftover scalar inputs as query and writes send all
/// leftover input as the JSON body.
fn generic_dispatch(
    meta: &Value,
    tool: &str,
    input: &Value,
    base_url: &str,
) -> Option<(String, String, Option<Value>)> {
    if tool.is_empty() {
        return None;
    }
    let tools = meta.get("tools").and_then(|v| v.as_array())?;
    let t = tools
        .iter()
        .find(|t| t.get("name").and_then(|n| n.as_str()) == Some(tool))?;
    let method = t
        .get("method")
        .and_then(|v| v.as_str())
        .unwrap_or("GET")
        .to_uppercase();
    let mut path = t
        .get("path")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    if path.is_empty() {
        return None;
    }

    // Collect {path} template tokens.
    let mut tokens: Vec<String> = Vec::new();
    let mut rest = path.as_str();
    while let Some(start) = rest.find('{') {
        if let Some(end) = rest[start..].find('}') {
            tokens.push(rest[start + 1..start + end].to_string());
            rest = &rest[start + end + 1..];
        } else {
            break;
        }
    }

    let obj = input.as_object();
    let mut used: Vec<String> = Vec::new();
    for name in &tokens {
        if let Some(val) = obj.and_then(|o| o.get(name)).and_then(|v| v.as_str()) {
            path = path.replace(&format!("{{{}}}", name), &urlencoding(val));
            used.push(name.clone());
        }
    }

    let query_keys: Option<Vec<String>> = t.get("query").and_then(|v| v.as_array()).map(|a| {
        a.iter()
            .filter_map(|x| x.as_str().map(|s| s.to_string()))
            .collect()
    });
    let body_keys: Option<Vec<String>> = t.get("body").and_then(|v| v.as_array()).map(|a| {
        a.iter()
            .filter_map(|x| x.as_str().map(|s| s.to_string()))
            .collect()
    });

    let mut url = format!("{}{}", base_url, path);
    let mut req_body: Option<Value> = None;

    if method == "GET" || method == "DELETE" {
        let mut pairs: Vec<(String, String)> = Vec::new();
        if let Some(o) = obj {
            for (k, v) in o.iter() {
                if used.contains(k) {
                    continue;
                }
                if let Some(ref qk) = query_keys {
                    if !qk.contains(k) {
                        continue;
                    }
                }
                if let Some(s) = v.as_str() {
                    pairs.push((k.clone(), s.to_string()));
                } else if let Some(n) = v.as_i64() {
                    pairs.push((k.clone(), n.to_string()));
                } else if let Some(b) = v.as_bool() {
                    pairs.push((k.clone(), b.to_string()));
                }
            }
        }
        if !pairs.is_empty() {
            let qs: String = pairs
                .iter()
                .map(|(k, v)| format!("{}={}", urlencoding(k), urlencoding(v)))
                .collect::<Vec<_>>()
                .join("&");
            url = format!("{}?{}", url, qs);
        }
    } else {
        let mut bmap = serde_json::Map::new();
        if let Some(o) = obj {
            for (k, v) in o.iter() {
                if used.contains(k) {
                    continue;
                }
                if let Some(ref bk) = body_keys {
                    if !bk.contains(k) {
                        continue;
                    }
                }
                bmap.insert(k.clone(), v.clone());
            }
        }
        req_body = Some(Value::Object(bmap));
    }
    Some((method, url, req_body))
}

pub(crate) async fn execute_connector(
    State(state): State<Arc<AppState>>,
    credential: Option<axum::extract::Extension<crate::enterprise_auth::CredentialContext>>,
    oauth: Option<axum::extract::Extension<crate::auth::OAuthAccessToken>>,
    headers: axum::http::HeaderMap,
    Path(id): Path<String>,
    Json(body): Json<ExecuteBody>,
) -> impl IntoResponse {
    // See `connect_connector` for why this falls back to a bare stub instead
    // of 404ing for sidecar-only ids.
    let c = find_catalog(&id).unwrap_or_else(|| json!({ "id": id }));
    let m = meta_for(&id);
    let base_url = m
        .get("base_url")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let user_id = caller(&headers);

    if !is_curated(&id) {
        if managed_default(&state.db, &user_id, &id).await.is_some() {
            let name = c.get("name").and_then(|v| v.as_str()).unwrap_or(&id).to_string();
            return (
                StatusCode::CONFLICT,
                Json(json!({
                    "error": "managed_use_mcp",
                    "id": id,
                    "message": format!("{name} is signed in through your organization and runs through its MCP server. Use it from a chat or a bot."),
                })),
            );
        }
        use crate::mail_connector_bridge as mail;
        let person = mail::service(&id).is_some()
            && mail::person_at(&state, &headers, credential.is_some(), oauth.is_some(), &user_id).await;
        let actor = mail::Actor { user_id, surface: mail::Surface::Api, person, bot_id: mail::bot_header(&headers) };
        return execute_sidecar(&state, actor, &id, &c, body).await;
    }

    // Load active connection + token.
    let db = state.db.clone();
    let id_s = id.to_string();
    let uid = user_id.clone();
    let (want_conn, want_account) = (body.connection_id.clone(), body.account.clone());
    let picked = tokio::task::spawn_blocking(move || {
        let conn = db.connect()?;
        let rows = load_accounts(&conn, &id_s, &uid)?;
        match pick_account(&rows, want_conn.as_deref(), want_account.as_deref()) {
            Err(AccountNotFound) => Ok(Err(account_not_found(&rows))),
            Ok(None) => Err(rusqlite::Error::QueryReturnedNoRows),
            Ok(Some(r)) => conn
                .query_row(
                    "SELECT status, COALESCE(access_token,''), auth_type, expires_at FROM connector_connections WHERE id=?1",
                    params![r.id],
                    |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get::<_, Option<String>>(3)?)),
                )
                .map(Ok),
        }
    })
    .await;
    let row = match picked {
        Ok(Ok(Err(not_found))) => return not_found,
        Ok(Ok(Ok(v))) => Ok(Ok(v)),
        Ok(Err(e)) => Ok(Err(e)),
        Err(e) => Err(e),
    };

    let (status, token, auth_type, expires_at) = match row {
        Ok(Ok(v)) => v,
        _ => {
            return (
                StatusCode::CONFLICT,
                Json(
                    json!({ "error": "not_connected", "id": id, "message": "Connect this connector first, then execute." }),
                ),
            )
        }
    };
    let mut token = crate::token_crypto::open(&token);
    // Managed sign-in renews itself: an expired token is re-granted before use.
    let managed = auth_type == "managed";
    let expired = expires_at
        .as_deref()
        .and_then(|e| chrono::DateTime::parse_from_rfc3339(e).ok())
        .is_some_and(|e| e.timestamp() <= chrono::Utc::now().timestamp() + 60);
    if managed && (expired || token.is_empty()) {
        match regrant_execute(&state, &user_id, &id, &c).await {
            Ok(t) => token = t,
            Err(resp) => return resp,
        }
    }
    if status != "connected" || token.is_empty() {
        return (
            StatusCode::CONFLICT,
            Json(json!({ "error": "not_connected", "id": id })),
        );
    }

    let client = crate::net_client::client();
    let tool = body.tool.clone().unwrap_or_default();
    let input = body.input.clone().unwrap_or_else(|| json!({}));

    // Dispatch order: hand-written (github) -> meta tools[] (generic, long-tail) -> raw path passthrough.
    // Triple = (method, url, optional_json_body).
    let built: Option<(String, String, Option<Value>)> = if id == "github" {
        match tool.as_str() {
            "github_search_repositories" => {
                let q = input.get("query").and_then(|v| v.as_str()).unwrap_or("");
                Some((
                    "GET".to_string(),
                    format!(
                        "{}/search/repositories?q={}&per_page=5",
                        base_url,
                        urlencoding(q)
                    ),
                    None,
                ))
            }
            "github_get_issue" => {
                let owner = input.get("owner").and_then(|v| v.as_str()).unwrap_or("");
                let repo = input.get("repo").and_then(|v| v.as_str()).unwrap_or("");
                let number = input
                    .get("issue_number")
                    .and_then(|v| v.as_i64())
                    .map(|n| n.to_string())
                    .or_else(|| {
                        input
                            .get("issue_number")
                            .and_then(|v| v.as_str())
                            .map(|s| s.to_string())
                    })
                    .unwrap_or_default();
                Some((
                    "GET".to_string(),
                    format!("{}/repos/{}/{}/issues/{}", base_url, owner, repo, number),
                    None,
                ))
            }
            _ => generic_dispatch(&m, &tool, &input, &base_url),
        }
    } else {
        generic_dispatch(&m, &tool, &input, &base_url)
    };
    let built = built.or_else(|| {
        body.path.clone().map(|p| {
            (
                body.method.clone().unwrap_or_else(|| "GET".to_string()),
                format!("{}{}", base_url, p),
                None,
            )
        })
    });

    let (method, url, req_body) = match built {
        Some(u) => u,
        None => {
            return (
                StatusCode::BAD_REQUEST,
                Json(
                    json!({ "error": "execute_needs_tool_or_path", "id": id, "message": "Provide a known 'tool' (hand-written or meta tools[]) or a generic 'path'." }),
                ),
            )
        }
    };

    let build = |token: &str| {
        let mut req = match method.to_uppercase().as_str() {
            "POST" => client.post(&url),
            "PUT" => client.put(&url),
            "PATCH" => client.patch(&url),
            "DELETE" => client.delete(&url),
            _ => client.get(&url),
        };
        req = req
            .header("Authorization", format!("Bearer {}", token))
            .header("User-Agent", "Allternit-Connectors/1.0")
            .header("Accept", "application/vnd.github+json, application/json");
        if let Some(b) = &req_body {
            req = req.json(b);
        }
        req
    };

    let mut resp = build(&token).send().await;
    // A managed token the provider stopped accepting: re-grant once and retry, no UI.
    if managed && matches!(&resp, Ok(r) if r.status() == reqwest::StatusCode::UNAUTHORIZED) {
        match regrant_execute(&state, &user_id, &id, &c).await {
            Ok(t) => resp = build(&t).send().await,
            Err(refused) => return refused,
        }
    }
    match resp {
        Ok(r) => {
            let code = StatusCode::from_u16(r.status().as_u16()).unwrap_or(StatusCode::BAD_GATEWAY);
            let body_json: Value = r.json().await.unwrap_or_else(|_| json!({}));
            (
                code,
                Json(
                    json!({ "status": "ok", "connector": c.get("id"), "tool": tool, "provider_status": code.as_u16(), "result": body_json }),
                ),
            )
        }
        Err(e) => (
            StatusCode::BAD_GATEWAY,
            // `not_sent`: no connection was made, so the provider can't have done anything.
            Json(json!({ "error": "provider_request_failed", "id": id, "message": e.to_string(), "not_sent": e.is_connect() })),
        ),
    }
}

/// Whether a curated connector's tool only reads: our own GET calls above, and the catalog's tools
/// that say `GET`. Anything not listed is not known to.
pub(crate) fn curated_read(id: &str, tool: &str) -> bool {
    (id == "github" && matches!(tool, "github_search_repositories" | "github_get_issue"))
        || meta_for(id)["tools"].as_array().is_some_and(|tools| {
            tools.iter().any(|t| {
                t["name"].as_str() == Some(tool)
                    && t["method"].as_str().is_some_and(|m| m.eq_ignore_ascii_case("GET"))
            })
        })
}

/// Execute a non-curated connector through the sidecar: resolve the tool name
/// to a sidecar action id (`{service}.{name}`), then proxy `POST
/// /v1/actions/:actionId` with the per-user alias. Response is normalized to
/// the same `{status:"ok", result:...}` shape the curated path returns. Mail and
/// calendar actions pass `mail_connector_bridge`'s gate first.
async fn execute_sidecar(
    state: &Arc<AppState>,
    actor: crate::mail_connector_bridge::Actor,
    id: &str,
    c: &Value,
    body: ExecuteBody,
) -> (StatusCode, Json<Value>) {
    use crate::open_connector_proxy as sidecar;
    let tool = body.tool.clone().unwrap_or_default();
    if tool.is_empty() {
        return (
            StatusCode::BAD_REQUEST,
            Json(
                json!({ "error": "execute_needs_tool", "id": id, "message": "Sidecar-backed connectors execute by action id — pass a 'tool' from this connector's action list (GET /api/v1/connectors/:id)." }),
            ),
        );
    }
    let provider = match sidecar::get_provider(id).await {
        Ok(p) => p,
        Err(e) if e.unreachable => {
            return (
                StatusCode::BAD_GATEWAY,
                Json(
                    json!({ "error": "sidecar_unavailable", "code": "sidecar_unavailable", "id": id, "message": "Connector sidecar unavailable — the open-connector process is down or still starting." }),
                ),
            );
        }
        Err(e) => {
            return (
                StatusCode::from_u16(e.status).unwrap_or(StatusCode::BAD_GATEWAY),
                Json(
                    json!({ "error": "sidecar_provider_unavailable", "id": id, "message": e.message }),
                ),
            );
        }
    };
    let sidecar_service = sidecar::sidecar_id(id);
    let action_id = match resolve_action_id(id, &sidecar_service, &tool, &provider) {
        Ok(a) => a,
        Err(resp) => return resp,
    };
    let mut input = body.input.clone().unwrap_or_else(|| json!({}));
    // Which of the user's accounts runs this: explicit, else default, else
    // most recent. No account row at all keeps the legacy connection name.
    let gated = action_id
        .split_once('.')
        .and_then(|(service, action)| Some((crate::mail_connector_bridge::service(service)?, action)));
    let outcome = if let Some((service, action)) = gated {
        let pick = crate::mail_connector_bridge::Pick {
            connection_id: body.connection_id.clone(),
            account: body.account.clone(),
            bound: None,
        };
        let approvals = body.approval_id.clone().into_iter().collect();
        let permit = match crate::mail_connector_bridge::authorize(&state.db, actor, service, action, &input, pick, approvals, false).await {
            Ok(permit) => permit,
            Err(refusal) => return (refusal.status, Json(refusal.to_json())),
        };
        permit.pin(&mut input);
        let outcome = sidecar::execute_within(&action_id, &permit.alias, input, permit.timeout).await;
        if permit.settle(&state.db, crate::mail_connector_bridge::Ended::of(&outcome)).await {
            let refusal = crate::mail_connector_bridge::unconfirmed();
            return (refusal.status, Json(refusal.to_json()));
        }
        outcome
    } else {
        let alias = match sidecar_alias(
            &state.db,
            &actor.user_id,
            id,
            body.connection_id.as_deref(),
            body.account.as_deref(),
        )
        .await
        {
            Ok(a) => a,
            Err(resp) => return resp,
        };
        sidecar::execute(&action_id, &alias, input).await
    };
    match outcome {
        Ok(env) => {
            let data = env.get("data").cloned().unwrap_or_else(|| json!({}));
            let result = data.get("result").cloned().unwrap_or(data);
            (
                StatusCode::OK,
                Json(
                    json!({ "status": "ok", "connector": c.get("id"), "tool": tool, "provider_status": 200, "result": result, "backend": "open_connector" }),
                ),
            )
        }
        Err(e) if e.unreachable => (
            StatusCode::BAD_GATEWAY,
            Json(
                json!({ "error": "sidecar_unavailable", "code": "sidecar_unavailable", "id": id, "message": "Connector sidecar unavailable — the open-connector process is down or still starting." }),
            ),
        ),
        Err(e) => (
            StatusCode::from_u16(e.status).unwrap_or(StatusCode::BAD_GATEWAY),
            Json(
                json!({ "error": "sidecar_action_failed", "code": "sidecar_action_failed", "id": id, "tool": tool, "message": e.message }),
            ),
        ),
    }
}

/// Map a caller-supplied tool name to a sidecar action id: exact action-id
/// match first, then action display name, then accept a qualified
/// `{service}.{name}` string using either the Allternit catalog id or the
/// sidecar provider id as prefix (rewriting to the sidecar id before calling
/// /v1/actions).
pub(crate) fn resolve_action_id(
    allternit_id: &str,
    sidecar_id: &str,
    tool: &str,
    provider: &Value,
) -> Result<String, (StatusCode, Json<Value>)> {
    let actions = provider.get("actions").and_then(|v| v.as_array());
    if let Some(actions) = actions {
        if actions
            .iter()
            .any(|a| a.get("id").and_then(|v| v.as_str()) == Some(tool))
        {
            return Ok(tool.to_string());
        }
        if let Some(a) = actions
            .iter()
            .find(|a| a.get("name").and_then(|v| v.as_str()) == Some(tool))
        {
            if let Some(aid) = a.get("id").and_then(|v| v.as_str()) {
                return Ok(aid.to_string());
            }
        }
    }
    // Accept prefixes in either spelling and normalize to the sidecar id.
    for prefix in [allternit_id, sidecar_id] {
        if let Some(rest) = tool.strip_prefix(&format!("{}.", prefix)) {
            return Ok(format!("{}.{}", sidecar_id, rest));
        }
    }
    let available: Vec<&str> = actions
        .map(|a| {
            a.iter()
                .filter_map(|x| x.get("id").and_then(|v| v.as_str()))
                .take(10)
                .collect()
        })
        .unwrap_or_default();
    Err((
        StatusCode::BAD_REQUEST,
        Json(
            json!({ "error": "unknown_action", "id": allternit_id, "tool": tool, "message": "Unknown tool for this provider. Pass one of available_actions (or its short name).", "available_actions": available }),
        ),
    ))
}

async fn disconnect_connector(
    State(state): State<Arc<AppState>>,
    headers: axum::http::HeaderMap,
    Path(id): Path<String>,
) -> impl IntoResponse {
    let user_id = caller(&headers);
    if id == ALLTERNIT_MAIL_ID {
        // Remove only the index row — never the agent's mailbox or its sealed
        // key (mailbox teardown is tied to agent deletion, not connector
        // toggles).
        let db = state.db.clone();
        let res = tokio::task::spawn_blocking(move || {
            let conn = db.connect()?;
            conn.execute(
                "DELETE FROM connector_connections WHERE connector_id=?1 AND user_id=?2",
                params![ALLTERNIT_MAIL_ID, user_id],
            )?;
            Ok::<_, rusqlite::Error>(())
        })
        .await;
        return match res {
            Ok(Ok(())) => (
                StatusCode::OK,
                Json(json!({ "status": "disconnected", "connector": id })),
            ),
            Ok(Err(e)) => (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({ "error": e.to_string() })),
            ),
            Err(e) => (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({ "error": format!("db task: {}", e) })),
            ),
        };
    }
    // A sign-in through the vendor's official MCP server: remove that MCP connector
    // (its tokens, sessions and bot bindings) along with the catalog rows.
    let (db, uid, id_s) = (state.db.clone(), user_id.clone(), id.clone());
    let linked = tokio::task::spawn_blocking(move || {
        db.connect().ok().and_then(|c| crate::official_mcp::linked_mcp_connectors(&c, &uid, &id_s).ok()).unwrap_or_default()
    })
    .await
    .unwrap_or_default();
    for mcp_id in linked {
        if let Err(e) = crate::mcp_routes::delete_connector_with(&state, &crate::mcp_events_client::Ctx::production(), &user_id, &mcp_id).await {
            return (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({ "error": "official_mcp_delete_failed", "id": id, "message": e })));
        }
    }
    if !is_curated(&id) && !only_managed_accounts(&state.db, &user_id, &id).await {
        // Proxy the real disconnect to the sidecar first, once per account
        // (the default/legacy name always, plus each added account's). If it
        // is down, bail so the user can retry — otherwise the sidecar would
        // keep the secret while our index row says disconnected. Other errors
        // (e.g. the connection is already gone) fall through to index cleanup.
        let names = account_sidecar_names(&state.db, &user_id, &id).await;
        for name in names {
            if let Err(e) = crate::open_connector_proxy::disconnect(&id, &name).await {
                if e.unreachable {
                    return (
                        StatusCode::BAD_GATEWAY,
                        Json(
                            json!({ "error": "sidecar_unavailable", "id": id, "message": "Connector sidecar unavailable — credential NOT removed. Retry when it is back." }),
                        ),
                    );
                }
            }
        }
    }
    let db = state.db.clone();
    let id_s = id.clone();
    let res = tokio::task::spawn_blocking(move || {
        let conn = db.connect()?;
        // A managed account also signed in the vendor's MCP server: remove that too.
        crate::managed_auth::forget(&conn, &user_id, &id_s)?;
        // Every account of this connector for this user.
        for row in load_accounts(&conn, &id_s, &user_id)? {
            crate::mail_connector_bridge::forget_access(&conn, &user_id, &id_s, &row.id)?;
        }
        let n = conn.execute(
            "DELETE FROM connector_connections WHERE connector_id=?1 AND user_id=?2",
            params![id_s, user_id],
        )?;
        Ok::<_, rusqlite::Error>(n)
    })
    .await;
    match res {
        Ok(Ok(_)) => (
            StatusCode::OK,
            Json(json!({ "status": "disconnected", "connector": id })),
        ),
        Ok(Err(e)) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": e.to_string() })),
        ),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": format!("db task: {}", e) })),
        ),
    }
}

/// Every account of this connector is a managed or official-MCP one (nothing lives in the sidecar).
async fn only_managed_accounts(db: &crate::db::DbHandle, user_id: &str, id: &str) -> bool {
    let (db, uid, id_s) = (db.clone(), user_id.to_string(), id.to_string());
    tokio::task::spawn_blocking(move || {
        db.connect().ok()?.query_row(
            "SELECT COUNT(*) > 0 AND SUM(auth_type NOT IN ('managed', 'official_mcp')) = 0 FROM connector_connections WHERE connector_id=?1 AND user_id=?2",
            params![id_s, uid],
            |r| r.get::<_, bool>(0),
        )
        .ok()
    })
    .await
    .ok()
    .flatten()
    .unwrap_or(false)
}

/// Sidecar connection names to clear for a connector: the user's default name
/// (even with no row, so a stray connection never survives) plus every added
/// account's stored name.
async fn account_sidecar_names(
    db: &crate::db::DbHandle,
    user_id: &str,
    connector_id: &str,
) -> Vec<String> {
    let db = db.clone();
    let (uid, cid) = (user_id.to_string(), connector_id.to_string());
    let mut names = vec![user_id.to_string()];
    let rows = tokio::task::spawn_blocking(move || {
        let conn = db.connect().ok()?;
        load_accounts(&conn, &cid, &uid).ok()
    })
    .await
    .ok()
    .flatten()
    .unwrap_or_default();
    for r in rows {
        let n = r.sidecar_name(user_id);
        if !names.contains(&n) {
            names.push(n);
        }
    }
    names
}

/// `GET /connectors/:id/accounts` -> `{"accounts":[{id, account, account_key,
/// status, is_default, created_at, updated_at, label?}]}`, default first.
async fn list_accounts_route(
    State(state): State<Arc<AppState>>,
    headers: axum::http::HeaderMap,
    Path(id): Path<String>,
) -> impl IntoResponse {
    let user_id = caller(&headers);
    if !is_curated(&id) {
        // Pick up added accounts whose sign-in just finished in the sidecar.
        if let Ok(live) = crate::open_connector_proxy::list_user_connections_all(&user_id).await {
            let added = live.into_iter().filter(|(_, alias, _)| *alias != user_id).collect();
            sync_added_accounts(&state.db, &user_id, added).await;
        }
    }
    accounts_response(&state.db, &user_id, &id, StatusCode::OK, json!({})).await
}

/// The `{"accounts":[...]}` body (default first, then most recent), merged
/// with `extra`'s fields, under `status`.
async fn accounts_response(
    db: &crate::db::DbHandle,
    user_id: &str,
    connector_id: &str,
    status: StatusCode,
    extra: Value,
) -> (StatusCode, Json<Value>) {
    let db = db.clone();
    let (uid, cid) = (user_id.to_string(), connector_id.to_string());
    let rows = tokio::task::spawn_blocking(move || {
        let conn = db.connect()?;
        let mut rows = load_accounts(&conn, &cid, &uid)?;
        rows.sort_by_key(|r| !r.is_default);
        let mut body = extra;
        body["accounts"] = json!(rows.iter().map(AccountRow::to_json).collect::<Vec<_>>());
        crate::mail_connector_bridge::add_access(&conn, &uid, &cid, &mut body)?;
        Ok::<_, rusqlite::Error>(body)
    })
    .await;
    match rows {
        Ok(Ok(body)) => (status, Json(body)),
        Ok(Err(e)) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": e.to_string() })),
        ),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": format!("db task: {}", e) })),
        ),
    }
}

#[derive(Deserialize)]
struct UpdateAccountBody {
    /// `true` makes this the connector's default account.
    default: Option<bool>,
    /// Display name stored in `metadata.label`; empty clears it.
    label: Option<String>,
}

/// `PATCH /connectors/:id/accounts/:conn_id` with `{"default":true}` and/or
/// `{"label":"Work"}` -> the `GET .../accounts` body. 404 `account_not_found`
/// when `conn_id` is not one of this user's accounts of this connector.
async fn update_account_route(
    State(state): State<Arc<AppState>>,
    headers: axum::http::HeaderMap,
    Path((id, conn_id)): Path<(String, String)>,
    Json(body): Json<UpdateAccountBody>,
) -> impl IntoResponse {
    let user_id = caller(&headers);
    let db = state.db.clone();
    let (cid, uid, rid) = (id.clone(), user_id.clone(), conn_id.clone());
    let res = tokio::task::spawn_blocking(move || {
        let conn = db.connect()?;
        let rows = load_accounts(&conn, &cid, &uid)?;
        if !rows.iter().any(|r| r.id == rid) {
            return Ok::<_, rusqlite::Error>(Err(account_not_found(&rows)));
        }
        if let Some(label) = body.label {
            let label = label.trim().to_string();
            if label.is_empty() {
                conn.execute(
                    "UPDATE connector_connections SET metadata=json_remove(COALESCE(metadata,'{}'),'$.label') WHERE id=?1 AND connector_id=?2 AND user_id=?3",
                    params![rid, cid, uid],
                )?;
            } else {
                conn.execute(
                    "UPDATE connector_connections SET metadata=json_set(COALESCE(metadata,'{}'),'$.label',?4) WHERE id=?1 AND connector_id=?2 AND user_id=?3",
                    params![rid, cid, uid, label],
                )?;
            }
        }
        if body.default == Some(true) {
            conn.execute(
                "UPDATE connector_connections SET is_default=(id=?1) WHERE connector_id=?2 AND user_id=?3",
                params![rid, cid, uid],
            )?;
        }
        Ok(Ok(()))
    })
    .await;
    match res {
        Ok(Ok(Ok(()))) => accounts_response(&state.db, &user_id, &id, StatusCode::OK, json!({})).await,
        Ok(Ok(Err(not_found))) => not_found,
        Ok(Err(e)) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": e.to_string() })),
        ),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": format!("db task: {}", e) })),
        ),
    }
}

/// `DELETE /connectors/:id/accounts/:conn_id` removes one account (its
/// sidecar credential too) -> `{"status":"removed","id":<conn_id>,"accounts":[...]}`.
/// If it was the default, the most recently updated remaining account is
/// promoted (connected ones first).
async fn delete_account_route(
    State(state): State<Arc<AppState>>,
    headers: axum::http::HeaderMap,
    Path((id, conn_id)): Path<(String, String)>,
) -> impl IntoResponse {
    let user_id = caller(&headers);
    let db = state.db.clone();
    let (cid, uid, rid) = (id.clone(), user_id.clone(), conn_id.clone());
    let found = tokio::task::spawn_blocking(move || {
        let conn = db.connect()?;
        let rows = load_accounts(&conn, &cid, &uid)?;
        Ok::<_, rusqlite::Error>(match rows.iter().find(|r| r.id == rid) {
            Some(r) => Ok(r.clone()),
            None => Err(account_not_found(&rows)),
        })
    })
    .await;
    let row = match found {
        Ok(Ok(Ok(r))) => r,
        Ok(Ok(Err(not_found))) => return not_found,
        Ok(Err(e)) => {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({ "error": e.to_string() })),
            )
        }
        Err(e) => {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({ "error": format!("db task: {}", e) })),
            )
        }
    };
    if !is_curated(&id) {
        // Same rule as full disconnect: if the sidecar is down, keep the row
        // so the credential is not orphaned.
        if let Err(e) =
            crate::open_connector_proxy::disconnect(&id, &row.sidecar_name(&user_id)).await
        {
            if e.unreachable {
                return (
                    StatusCode::BAD_GATEWAY,
                    Json(
                        json!({ "error": "sidecar_unavailable", "id": id, "message": "Connector sidecar unavailable — credential NOT removed. Retry when it is back." }),
                    ),
                );
            }
        }
    }
    let db = state.db.clone();
    let (cid, uid, rid) = (id.clone(), user_id.clone(), conn_id.clone());
    let res = tokio::task::spawn_blocking(move || {
        let conn = db.connect()?;
        conn.execute(
            "DELETE FROM connector_connections WHERE id=?1 AND connector_id=?2 AND user_id=?3",
            params![rid, cid, uid],
        )?;
        crate::mail_connector_bridge::forget_access(&conn, &uid, &cid, &rid)?;
        ensure_default(&conn, &cid, &uid)
    })
    .await;
    match res {
        Ok(Ok(())) => {
            accounts_response(&state.db, &user_id, &id, StatusCode::OK, json!({ "status": "removed", "id": conn_id })).await
        }
        Ok(Err(e)) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": e.to_string() })),
        ),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": format!("db task: {}", e) })),
        ),
    }
}

fn env_name(id: &str, suffix: &str) -> String {
    format!(
        "ALLTERNIT_{}_{}",
        id.to_uppercase().replace('-', "_"),
        suffix
    )
}
fn read_client(id: &str, m: &Value) -> (Option<String>, Option<String>) {
    let cid = std::env::var(env_name(id, "CLIENT_ID"))
        .ok()
        .filter(|s| !s.is_empty())
        .or_else(|| {
            m.get("oauth2")
                .and_then(|o| o.get("client_id"))
                .and_then(|v| v.as_str())
                .map(|s| s.to_string())
        })
        .or_else(|| {
            m.get("device")
                .and_then(|o| o.get("client_id"))
                .and_then(|v| v.as_str())
                .map(|s| s.to_string())
        });
    let sec = std::env::var(env_name(id, "CLIENT_SECRET"))
        .ok()
        .filter(|s| !s.is_empty())
        .or_else(|| {
            m.get("oauth2")
                .and_then(|o| o.get("client_secret"))
                .and_then(|v| v.as_str())
                .map(|s| s.to_string())
        });
    (cid, sec)
}
fn oauth_registration_required(id: &str) -> (StatusCode, Json<Value>) {
    let env = env_name(id, "CLIENT_ID");
    let sec_env = env_name(id, "CLIENT_SECRET");
    (
        StatusCode::OK,
        Json(json!({
            "status": "oauth_app_registration_required",
            "connector": id,
            "owned": true,
            "set_env": env,
            "message": format!("Owned OAuth needs a one-time Allternit OAuth app client id for '{}'. Set {} (and optionally {}). No third-party key. GitHub works today via local_cli (`gh`).", id, env, sec_env),
        })),
    )
}

fn scopes_of(m: &Value) -> Vec<String> {
    m.get("scopes")
        .and_then(|v| v.as_array())
        .map(|a| {
            a.iter()
                .filter_map(|x| x.as_str().map(|s| s.to_string()))
                .collect()
        })
        .unwrap_or_default()
}

async fn persist_pending(
    db: &crate::db::DbHandle,
    user_id: &str,
    id: &str,
    auth_type: &str,
    metadata: String,
    add: bool,
) -> Result<(), String> {
    let db = db.clone();
    let uid = user_id.to_string();
    let id_s = id.to_string();
    let at = auth_type.to_string();
    tokio::task::spawn_blocking(move || {
        let conn = db.connect().map_err(|e| e.to_string())?;
        // `add`: a new pending account next to the existing ones (its state is
        // what the callback / poll finds); otherwise the default row restarts.
        let key = write_key(&conn, &id_s, &uid, add, "").map_err(|e| e.to_string())?;
        conn.execute(
            "INSERT INTO connector_connections (id, connector_id, user_id, auth_type, status, metadata, account_key)
             VALUES (?1, ?2, ?3, ?4, 'pending', ?5, ?6)
             ON CONFLICT(connector_id, user_id, account_key) DO UPDATE SET
               status='pending', auth_type=excluded.auth_type, metadata=excluded.metadata,
               access_token=NULL, refresh_token=NULL, updated_at=CURRENT_TIMESTAMP",
            params![uuid::Uuid::new_v4().to_string(), id_s, uid, at, metadata, key],
        )
        .map_err(|e| e.to_string())?;
        ensure_default(&conn, &id_s, &uid).map_err(|e| e.to_string())?;
        Ok(())
    })
    .await
    .map_err(|e| format!("db task: {}", e))?
}

async fn connect_oauth2(
    state: &Arc<AppState>,
    user_id: &str,
    id: &str,
    c: &Value,
    m: &Value,
    add: bool,
) -> (StatusCode, Json<Value>) {
    let (client_id, client_secret) = read_client(id, m);
    let client_id = match client_id {
        Some(v) => v,
        None => return oauth_registration_required(id),
    };
    let oa = m.get("oauth2").cloned().unwrap_or_else(|| json!({}));
    let authorize = oa
        .get("authorize_url")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let token_url = oa
        .get("token_url")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    if authorize.is_empty() || token_url.is_empty() {
        // Client id is present, but Allternit has not mapped this provider's OAuth
        // endpoints yet. Honest status — never fabricate an authorize URL.
        return (
            StatusCode::OK,
            Json(json!({
                "status": "owned_oauth_endpoint_mapping_needed",
                "connector": id,
                "owned": true,
                "message": format!("Allternit client id is set for '{}', but its OAuth authorize/token endpoints are not mapped in connectors.meta.json yet. Add oauth2.authorize_url + token_url to finish; execution stays gated until then.", id),
            })),
        );
    }
    // Paired runtimes return through api.allternit.com (see `oauth_return`), so a
    // sign-in started from a phone or another computer can finish.
    let plan = crate::oauth_return::ReturnPlan::current();
    let redirect = plan.redirect_uri(crate::oauth_return::Target::Connectors);
    let oauth_state = plan.wrap_state(&uuid::Uuid::new_v4().to_string());
    let meta_json = json!({ "state": oauth_state, "token_url": token_url, "redirect_uri": redirect, "client_id": client_id, "client_secret": client_secret }).to_string();
    if let Err(e) = persist_pending(&state.db, user_id, id, "oauth2", meta_json, add).await {
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": e })),
        );
    }
    let scopes = scopes_of(m);
    let mut url = format!(
        "{}?client_id={}&redirect_uri={}&response_type=code&state={}",
        authorize,
        urlencoding(&client_id),
        urlencoding(&redirect),
        urlencoding(&oauth_state)
    );
    if !scopes.is_empty() {
        url.push_str(&format!("&scope={}", urlencoding(&scopes.join(" "))));
    }
    (
        StatusCode::OK,
        Json(json!({
            "status": "authorization_required",
            "auth_type": "oauth2",
            "owned": true,
            "connector": c.get("id"),
            "authorize_url": url,
            "redirect_uri": redirect,
            "state": oauth_state,
            "instructions": "Open authorize_url, approve Allternit; the provider redirects back to Allternit (through api.allternit.com when this computer is paired) to finish. No third-party key.",
        })),
    )
}

#[derive(Deserialize)]
struct CallbackQuery {
    code: Option<String>,
    state: Option<String>,
    error: Option<String>,
    error_description: Option<String>,
}

async fn oauth_callback(
    State(state): State<Arc<AppState>>,
    Query(q): Query<CallbackQuery>,
) -> Html<String> {
    if let Some(err) = q.error.clone() {
        let desc = q.error_description.clone().unwrap_or(err);
        return crate::oauth_result_page::render(crate::oauth_result_page::Outcome::Failed, "Sign-in was cancelled", &desc);
    }
    let code = match q.code.clone() {
        Some(c) => c,
        None => return crate::oauth_result_page::render(crate::oauth_result_page::Outcome::Failed, "Couldn’t finish signing in", "The app didn’t send back a sign-in code."),
    };
    let st = match q.state.clone() {
        Some(s) => s,
        None => return crate::oauth_result_page::render(crate::oauth_result_page::Outcome::Failed, "Couldn’t finish signing in", "This sign-in link is incomplete."),
    };

    let db = state.db.clone();
    let st2 = st.clone();
    let found = tokio::task::spawn_blocking(move || {
        let conn = db.connect()?;
        let mut stmt = conn.prepare(
            "SELECT id, connector_id, user_id, COALESCE(metadata,'{}') FROM connector_connections WHERE status='pending' AND json_extract(metadata,'$.state')=?1",
        )?;
        let row = stmt
            .query_row(params![st2], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, Option<String>>(2)?, r.get::<_, String>(3)?))
            })
            .ok();
        Ok::<_, rusqlite::Error>(row)
    })
    .await;

    let (row_id, connector_id, user_id, metadata_s) = match found {
        Ok(Ok(Some(r))) => r,
        _ => {
            return crate::oauth_result_page::render(crate::oauth_result_page::Outcome::Failed, "This sign-in has expired", "Start connecting again from Allternit.")
        }
    };
    let md: Value = serde_json::from_str(&metadata_s).unwrap_or_else(|_| json!({}));
    let token_url = md
        .get("token_url")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let redirect = md
        .get("redirect_uri")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let client_id = md
        .get("client_id")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let client_secret = md
        .get("client_secret")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string());

    let client = crate::net_client::client();
    let mut form: Vec<(&str, String)> = vec![
        ("grant_type", "authorization_code".to_string()),
        ("code", code),
        ("redirect_uri", redirect),
        ("client_id", client_id.clone()),
    ];
    if let Some(ref sec) = client_secret {
        form.push(("client_secret", sec.clone()));
    }
    let resp = client
        .post(&token_url)
        .form(&form)
        .header("Accept", "application/json")
        .send()
        .await;
    match resp {
        Ok(r) if r.status().is_success() => {
            let tok: Value = r.json().await.unwrap_or_else(|_| json!({}));
            let access = tok
                .get("access_token")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let refresh = tok
                .get("refresh_token")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string());
            let expires_at = tok
                .get("expires_in")
                .and_then(|v| v.as_i64())
                .map(|s| (chrono::Utc::now() + chrono::Duration::seconds(s)).to_rfc3339());
            if access.is_empty() {
                return crate::oauth_result_page::render(crate::oauth_result_page::Outcome::Failed, "Couldn’t finish connecting", "The app accepted the sign-in but didn’t return an access token.");
            }
            let db2 = state.db.clone();
            let cid = connector_id.clone();
            let sealed_access = crate::token_crypto::seal(&access);
            let refr = refresh.as_deref().map(crate::token_crypto::seal);
            let exp = expires_at.clone();
            // Only the row this sign-in started: its state is unique to one user.
            let st3 = st.clone();
            let uid3 = user_id.unwrap_or_default();
            let who = oauth_identity(&connector_id, &md, &tok, &access).await;
            let _ = tokio::task::spawn_blocking(move || {
                let conn = db2.connect()?;
                let n = conn.execute(
                    "UPDATE connector_connections SET status='connected', access_token=?1, refresh_token=?2, expires_at=?3, metadata=NULL, updated_at=CURRENT_TIMESTAMP WHERE id=?6 AND connector_id=?4 AND status='pending' AND json_extract(metadata,'$.state')=?5",
                    params![sealed_access, refr, exp, cid, st3, row_id],
                )?;
                if n > 0 {
                    name_connected_row(&conn, &row_id, &cid, &uid3, &who)?;
                }
                ensure_default(&conn, &cid, &uid3)?;
                Ok::<_, rusqlite::Error>(())
            })
            .await;
            crate::oauth_result_page::render(crate::oauth_result_page::Outcome::Connected, "Connected", "Your account is connected. Allternit can now use it in your chats and bots.")
        }
        Ok(r) => {
            let body = r.text().await.unwrap_or_default();
            crate::oauth_result_page::render(crate::oauth_result_page::Outcome::Failed, "Couldn’t finish connecting", &format!("The app refused to complete the sign-in: {}", body.chars().take(300).collect::<String>()))
        }
        Err(e) => crate::oauth_result_page::render(crate::oauth_result_page::Outcome::Failed, "Couldn’t finish connecting", &format!("Allternit couldn’t reach the app to complete the sign-in: {e}")),
    }
}

async fn connect_device(
    state: &Arc<AppState>,
    user_id: &str,
    id: &str,
    c: &Value,
    m: &Value,
    add: bool,
) -> (StatusCode, Json<Value>) {
    let (client_id, _) = read_client(id, m);
    let client_id = match client_id {
        Some(v) => v,
        None => return oauth_registration_required(id),
    };
    let device_url = m
        .get("device")
        .and_then(|d| d.get("device_url"))
        .and_then(|v| v.as_str())
        .or_else(|| {
            if id == "github" {
                Some("https://github.com/login/device/code")
            } else {
                None
            }
        })
        .unwrap_or("")
        .to_string();
    let token_url = m
        .get("device")
        .and_then(|d| d.get("token_url"))
        .and_then(|v| v.as_str())
        .or_else(|| {
            if id == "github" {
                Some("https://github.com/login/oauth/access_token")
            } else {
                None
            }
        })
        .unwrap_or("")
        .to_string();
    let scopes = scopes_of(m);
    let client = crate::net_client::client();
    let mut form: Vec<(&str, String)> = vec![("client_id", client_id.clone())];
    if !scopes.is_empty() {
        form.push(("scope", scopes.join(" ")));
    }
    let resp = client
        .post(&device_url)
        .form(&form)
        .header("Accept", "application/json")
        .header("User-Agent", "Allternit-Connectors/1.0")
        .send()
        .await;
    match resp {
        Ok(r) if r.status().is_success() => {
            let d: Value = r.json().await.unwrap_or_else(|_| json!({}));
            let device_code = d
                .get("device_code")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let user_code = d
                .get("user_code")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let verification_uri = d
                .get("verification_uri")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let expires_in = d.get("expires_in").and_then(|v| v.as_i64()).unwrap_or(900);
            let interval = d.get("interval").and_then(|v| v.as_i64()).unwrap_or(5);
            if device_code.is_empty() {
                return (
                    StatusCode::BAD_GATEWAY,
                    Json(json!({ "error": "device_flow_no_code", "provider": d })),
                );
            }
            let meta_json = json!({ "device_code": device_code, "token_url": token_url, "client_id": client_id, "interval": interval }).to_string();
            if let Err(e) = persist_pending(&state.db, user_id, id, "device_flow", meta_json, add).await
            {
                return (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    Json(json!({ "error": e })),
                );
            }
            (
                StatusCode::OK,
                Json(json!({
                    "status": "device_authorization_required",
                    "auth_type": "device_flow",
                    "owned": true,
                    "connector": c.get("id"),
                    "user_code": user_code,
                    "verification_uri": verification_uri,
                    "expires_in": expires_in,
                    "interval": interval,
                    "instructions": "Enter user_code at verification_uri to approve Allternit, then call POST /api/v1/connectors/:id/poll to complete. No third-party key.",
                })),
            )
        }
        Ok(r) => {
            let status = r.status().as_u16();
            let body: Value = r.json().await.unwrap_or_else(|_| json!({}));
            (
                StatusCode::OK,
                Json(json!({
                    "status": "device_provider_reached",
                    "auth_type": "device_flow",
                    "owned": true,
                    "connector": c.get("id"),
                    "provider_status": status,
                    "provider": body,
                    "message": "Owned device flow reached the provider endpoint; it rejected the (unregistered/test) client id, which proves the wiring is live. Register the Allternit OAuth app and set its client id to complete.",
                })),
            )
        }
        Err(e) => (
            StatusCode::BAD_GATEWAY,
            Json(json!({ "error": "device_request_failed", "message": e.to_string() })),
        ),
    }
}

async fn poll_device(
    State(state): State<Arc<AppState>>,
    headers: axum::http::HeaderMap,
    Path(id): Path<String>,
) -> impl IntoResponse {
    let user_id = caller(&headers);
    let db = state.db.clone();
    let id_s = id.clone();
    let uid = user_id.clone();
    let found = tokio::task::spawn_blocking(move || {
        let conn = db.connect()?;
        let v = conn
            .query_row(
                "SELECT id, COALESCE(metadata,'{}') FROM connector_connections WHERE connector_id=?1 AND user_id=?2 AND status='pending' ORDER BY updated_at DESC LIMIT 1",
                params![id_s, uid],
                |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
            )
            .ok();
        Ok::<_, rusqlite::Error>(v)
    })
    .await;

    let (row_id, metadata_s) = match found {
        Ok(Ok(Some(s))) => s,
        _ => {
            return (
                StatusCode::CONFLICT,
                Json(json!({ "error": "no_pending_device_flow", "id": id })),
            )
        }
    };
    let md: Value = serde_json::from_str(&metadata_s).unwrap_or_else(|_| json!({}));
    let device_code = md
        .get("device_code")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let token_url = md
        .get("token_url")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let client_id = md
        .get("client_id")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();

    let client = crate::net_client::client();
    let form: Vec<(&str, String)> = vec![
        ("client_id", client_id),
        ("device_code", device_code),
        (
            "grant_type",
            "urn:ietf:params:oauth:grant-type:device_code".to_string(),
        ),
    ];
    let resp = client
        .post(&token_url)
        .form(&form)
        .header("Accept", "application/json")
        .header("User-Agent", "Allternit-Connectors/1.0")
        .send()
        .await;
    match resp {
        Ok(r) => {
            let d: Value = r.json().await.unwrap_or_else(|_| json!({}));
            if let Some(err) = d.get("error").and_then(|v| v.as_str()) {
                let status = if err == "authorization_pending" || err == "slow_down" {
                    "pending"
                } else {
                    "error"
                };
                return (
                    StatusCode::OK,
                    Json(json!({ "status": status, "provider_error": err, "id": id })),
                );
            }
            let access = d
                .get("access_token")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            if access.is_empty() {
                return (
                    StatusCode::BAD_GATEWAY,
                    Json(json!({ "error": "no_access_token", "provider": d })),
                );
            }
            let db2 = state.db.clone();
            let cid = id.clone();
            let acc = crate::token_crypto::seal(&access);
            let uid2 = user_id.clone();
            let who = oauth_identity(&id, &json!({}), &d, &access).await;
            let _ = tokio::task::spawn_blocking(move || {
                let conn = db2.connect()?;
                let n = conn.execute(
                    "UPDATE connector_connections SET status='connected', access_token=?1, metadata=NULL, updated_at=CURRENT_TIMESTAMP WHERE id=?4 AND connector_id=?2 AND user_id=?3 AND status='pending'",
                    params![acc, cid, uid2, row_id],
                )?;
                if n > 0 {
                    name_connected_row(&conn, &row_id, &cid, &uid2, &who)?;
                }
                ensure_default(&conn, &cid, &uid2)?;
                Ok::<_, rusqlite::Error>(())
            })
            .await;
            (
                StatusCode::OK,
                Json(
                    json!({ "status": "connected", "connector": id, "auth_type": "device_flow", "owned": true }),
                ),
            )
        }
        Err(e) => (
            StatusCode::BAD_GATEWAY,
            Json(json!({ "error": "device_poll_failed", "message": e.to_string() })),
        ),
    }
}

fn urlencoding(s: &str) -> String {
    // Minimal percent-encoding for query parameters (no extra crate).
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char)
            }
            b' ' => out.push('+'),
            _ => out.push_str(&format!("%{:02X}", b)),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    #[test]
    fn sidecar_error_html_becomes_plain_text() {
        let html = "<html><head><style>p{color:red}</style><script>x()</script></head><body><h2>Error</h2><p>Bad  state — retry</p></body></html>";
        assert_eq!(super::plain_text(html), "Error Bad state — retry");
        assert_eq!(super::plain_text("no tags"), "no tags");
        assert_eq!(super::plain_text(""), "");
    }

    use super::*;

    #[test]
    fn summarize_tools_reads_like_a_description() {
        let names = vec![
            "firstbase.get_catalog_sku".to_string(),
            "firstbase.list_orders".to_string(),
            "firstbase.create_order".to_string(),
            "firstbase.cancel_order".to_string(),
        ];
        assert_eq!(
            summarize_tools("Firstbase", &names),
            "Get catalog sku, list orders, and create order in Firstbase."
        );
        let storage = vec![
            "s3.delete_object".to_string(),
            "s3.generate_presigned_url".to_string(),
            "s3.list_objects".to_string(),
            "s3.get_object".to_string(),
        ];
        assert_eq!(
            summarize_tools("AWS S3", &storage),
            "List objects, get object, and delete object in AWS S3."
        );
        assert_eq!(summarize_tools("Acme", &[]), "Connect Acme to Allternit.");
    }

    #[test]
    fn synthesized_entry_uses_catalog_category_and_description() {
        let p = crate::open_connector_proxy::ProviderSummary {
            auth_types: vec!["api_key".into()],
            executable_actions: 1,
            display_name: "Firstbase".into(),
            homepage_url: Some("https://www.firstbase.com".into()),
            categories: vec!["Productivity".into()],
            description: None,
            tool_names: vec!["firstbase.list_orders".into()],
        };
        let e = synthesize_sidecar_catalog_entry("firstbase", &p);
        assert_eq!(e["category"], "Productivity");
        assert_eq!(e["description"], "List orders in Firstbase.");
    }
    use axum::body::Body;
    use axum::http::Request;
    use http_body_util::BodyExt;
    use std::path::Path;
    use tower::ServiceExt;

    #[test]
    fn catalog_contains_allternit_mail() {
        let entry = find_catalog(ALLTERNIT_MAIL_ID).expect("allternit-mail in catalog");
        assert_eq!(
            entry.get("name").and_then(|v| v.as_str()),
            Some("Allternit Mail")
        );
        assert_eq!(
            entry.get("category").and_then(|v| v.as_str()),
            Some("Email")
        );
        let tools: Vec<&str> = entry
            .get("allowedToolNames")
            .and_then(|v| v.as_array())
            .map(|a| a.iter().filter_map(|t| t.as_str()).collect())
            .unwrap_or_default();
        assert_eq!(tools, vec!["allternit_mail.send", "allternit_mail.status", "allternit_mail.list", "allternit_mail.read", "allternit_mail.read_otp"]);

        // Meta entry makes it curated (catalog merge never consults the
        // sidecar for it) and marks the native backend.
        assert!(is_curated(ALLTERNIT_MAIL_ID));
        let m = meta_for(ALLTERNIT_MAIL_ID);
        assert_eq!(
            m.get("auth_type").and_then(|v| v.as_str()),
            Some("allternit_native")
        );
        assert_eq!(
            m.get("connectable").and_then(|v| v.as_bool()),
            Some(true)
        );
    }

    #[test]
    fn oauth_app_missing_detection() {
        let missing = crate::open_connector_proxy::ProxyError {
            status: 400,
            message: "open-connector sidecar returned 400: {\"error\":{\"code\":\"oauth_client_config_required\",\"message\":\"Configure an OAuth client for gmail first.\"}}"
                .to_string(),
            unreachable: false,
        };
        assert!(sidecar_oauth_app_missing(&missing));

        let other = crate::open_connector_proxy::ProxyError {
            status: 400,
            message: "open-connector sidecar returned 400: {\"error\":{\"code\":\"invalid_input\"}}"
                .to_string(),
            unreachable: false,
        };
        assert!(!sidecar_oauth_app_missing(&other));

        let down = crate::open_connector_proxy::ProxyError {
            status: 502,
            message: "open-connector sidecar unreachable: connection refused".to_string(),
            unreachable: true,
        };
        assert!(!sidecar_oauth_app_missing(&down));

        let (status, Json(body)) = oauth_app_not_configured("gmail");
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(
            body.get("error").and_then(|v| v.as_str()),
            Some("oauth_app_not_configured")
        );
        let hint = body
            .get("setup_hint")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        assert!(hint.contains("PUT /api/oauth/configs/gmail"), "hint: {hint}");
    }

    async fn test_app_state(temp: &Path) -> Arc<AppState> {
        let config = crate::AppConfig {
            company: Default::default(),
            user: Default::default(),
        };
        let db = crate::db::DbHandle::new(temp.join("test.db")).expect("test db");
        let auth_config = crate::auth::AuthConfig::from_app_config(&config);
        let jwks = crate::auth::JwksManager::new(&auth_config);
        let rails = crate::rails::RailsState::new(temp.join("rails"))
            .await
            .expect("test rails");
        let desktop_host_registry = crate::desktop_host_registry::DesktopHostRegistry::new(db.clone());
        Arc::new(AppState {
            config,
            db: db.clone(),
            data_dir: temp.to_path_buf(),
            jwks,
            auth_config,
            vm_driver: None,
            incus_driver: None,
            desktop_host_registry,
            desktop_host_provisioner: None,
            bot_desktop_sessions: Arc::new(tokio::sync::RwLock::new(std::collections::HashMap::new())),
            computer_guest_tokens: Arc::new(tokio::sync::RwLock::new(std::collections::HashMap::new())),
            phone_link: crate::phone_ws::PhoneLinkRegistry::new_http(),
            rails,
            vm_sessions: crate::vm_session_routes::new_vm_session_store(),
            cowork_scheduler: None,
            cowork_background: None,
            cowork_run_manager: None,
            webhook_secret: None,
            office_runtime: Arc::new(tokio::sync::RwLock::new(
                crate::office_routes::OfficeRuntimeFile::default(),
            )),
            office_cli_docs: Arc::new(tokio::sync::RwLock::new(std::collections::HashMap::new())),
            office_cli_watches: Arc::new(tokio::sync::RwLock::new(std::collections::HashMap::new())),
            office_cli_mcp_sessions: Arc::new(tokio::sync::RwLock::new(std::collections::HashMap::new())),
            design_skill_cache: crate::design_connector_routes::DesignSkillCache::new(),
            terminal_sessions: crate::terminal_routes::TerminalSessionStore::new(),
            mcp_dispatcher: crate::mcp_dispatcher::McpDispatcher::new(),
            approval_store: Arc::new(crate::permission_policy::ApprovalStore::new()),
            passkey_state: None,
            resource_class_catalog: crate::fabric::sku::ResourceClassCatalog::builtin(),
            fabric_node_provider: allternit_computer_cloud::providers::fabric_node::FabricNodeProvider::new(
                std::sync::Arc::new(allternit_computer_cloud::providers::fabric_node::FabricNodePool::new()),
                "__test__".to_string(),
            ),
            fabric_provider_registry: allternit_computer_cloud::fabric::FabricProviderRegistry::empty(),
            fabric_scheduler: crate::fabric::Scheduler::new(crate::fabric::CostEngine::default_engine()),
            fabric_price_cache: crate::fabric::PriceCache::new(db.clone()),
            os_control_plane: None,
            dp_jwks: crate::auth_dp_jwt::DataPlaneJwks::disabled(),
            deployment_scheduler: Arc::new(
                crate::deployment_scheduler::DeploymentSchedulerState::new(),
            ),
        })
    }

    async fn body_json(body: Body) -> Value {
        let bytes = body.collect().await.unwrap().to_bytes();
        serde_json::from_slice(&bytes).unwrap()
    }

    #[tokio::test]
    async fn connect_allternit_mail_without_agent_returns_rail_status() {
        let temp = tempfile::tempdir().unwrap().keep();
        let state = test_app_state(&temp).await;
        let app = connector_router().with_state(state);

        let resp = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/connectors/allternit-mail/connect")
                    .header("content-type", "application/json")
                    .header("x-allternit-user-id", "user-1")
                    .body(Body::from("{}"))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let body = body_json(resp.into_body()).await;
        assert_eq!(body["backend"], "allternit_native");
        // No mailflare env in tests. A signed-in runtime still has mail
        // through Allternit's cloud (brokered); otherwise the rail reports
        // unconfigured with a setup hint instead of attempting a connect.
        if crate::mailflare_client::brokered_available() {
            assert_eq!(body["status"], "available");
            assert_eq!(body["rail"]["configured"], true);
        } else {
            assert_eq!(body["status"], "unconfigured");
            assert_eq!(body["rail"]["configured"], false);
            assert!(
                body["setup_hint"]
                    .as_str()
                    .unwrap()
                    .contains("ALLTERNIT_MAILFLARE_URL"),
                "hint: {}",
                body["setup_hint"]
            );
        }
    }

    #[tokio::test]
    async fn disconnect_allternit_mail_removes_row_only() {
        let temp = tempfile::tempdir().unwrap().keep();
        let state = test_app_state(&temp).await;
        {
            let conn = state.db.connect().unwrap();
            conn.execute(
                "INSERT INTO connector_connections (id, connector_id, user_id, auth_type, status, account, backend)
                 VALUES ('c1', 'allternit-mail', 'user-1', 'allternit_native', 'connected', 'a@b.c', 'allternit_native')",
                [],
            )
            .unwrap();
        }
        let app = connector_router().with_state(state.clone());
        let resp = app
            .oneshot(
                Request::builder()
                    .method("DELETE")
                    .uri("/connectors/allternit-mail/disconnect")
                    .header("x-allternit-user-id", "user-1")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let body = body_json(resp.into_body()).await;
        assert_eq!(body["status"], "disconnected");
        let conn = state.db.connect().unwrap();
        let n: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM connector_connections WHERE connector_id='allternit-mail' AND user_id='user-1'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(n, 0, "disconnect must delete the index row");
    }

    /// `tools/list` through the real handler: the 13 phone Messages tools show
    /// with the flag on and a phone whose `state` frame reports `messages`
    /// (only the phone edge is held by the test), and none otherwise.
    #[tokio::test]
    async fn phone_messages_tools_list_needs_the_flag_and_a_messages_phone() {
        let temp = tempfile::tempdir().unwrap().keep();
        let state = test_app_state(&temp).await;
        let list = |user: &'static str| {
            let state = state.clone();
            async move {
                let resp = handle_allternit_mail_mcp(
                    &state,
                    user,
                    &json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" }),
                )
                .await
                .expect("tools/list intercepted");
                resp["result"]["tools"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .filter_map(|t| t["name"].as_str().map(str::to_string))
                    .filter(|n| n.starts_with("phone_messages_"))
                    .collect::<Vec<_>>()
            }
        };

        let phone = uuid::Uuid::new_v4().to_string();
        let on = crate::phone_app::test_hold_control("nb-flag-on", &phone, true).await;
        let off_phone = uuid::Uuid::new_v4().to_string();
        let off = crate::phone_app::test_hold_control("nb-flag-off", &off_phone, true).await;
        let no_cap_phone = uuid::Uuid::new_v4().to_string();
        let no_cap = crate::phone_app::test_hold_control("nb-no-cap", &no_cap_phone, false).await;
        std::env::set_var("ALLTERNIT_NATIVE_BRIDGE_USER_IDS", "nb-flag-on,nb-no-cap,nb-no-phone");

        let listed = list("nb-flag-on").await;
        assert_eq!(listed.len(), 13, "flag on + messages phone: {listed:?}");
        for short in crate::phone_messages::TOOLS {
            assert!(listed.contains(&crate::phone_messages::wire_name(short)), "{short}");
        }
        assert!(list("nb-flag-off").await.is_empty(), "flag off lists none");
        assert!(list("nb-no-cap").await.is_empty(), "phone without the messages capability lists none");
        assert!(list("nb-no-phone").await.is_empty(), "no paired phone lists none");

        on.release().await;
        off.release().await;
        no_cap.release().await;
    }

    #[tokio::test]
    async fn mcp_tools_list_and_status_are_served_in_process() {
        let temp = tempfile::tempdir().unwrap().keep();
        let state = test_app_state(&temp).await;

        // tools/list: sidecar is down in tests, but the allternit_mail tools
        // must still be listed.
        let resp = handle_allternit_mail_mcp(
            &state,
            "user-1",
            &json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" }),
        )
        .await
        .expect("tools/list intercepted");
        let body = resp;
        let tools = body["result"]["tools"].as_array().unwrap();
        let names: Vec<&str> = tools.iter().filter_map(|t| t["name"].as_str()).collect();
        assert!(names.contains(&"allternit_mail.send"), "tools: {names:?}");
        assert!(names.contains(&"allternit_mail.status"), "tools: {names:?}");
        assert_eq!(body["id"], 1);

        // allternit_mail.status without agent_id: rail status only (no
        // mailflare env in tests → configured:false).
        let resp = handle_allternit_mail_mcp(
            &state,
            "user-1",
            &json!({
                "jsonrpc": "2.0", "id": 2, "method": "tools/call",
                "params": { "name": "allternit_mail.status", "arguments": {} }
            }),
        )
        .await
        .expect("status tool intercepted");
        let body = resp;
        assert_eq!(body["result"]["isError"], false);
        let payload: Value =
            serde_json::from_str(body["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        // Configured here only when this runtime is signed in (cloud-brokered mail).
        assert_eq!(payload["configured"], crate::mailflare_client::brokered_available());

        // Unknown allternit_mail tool → MCP tool error, not a proxy fallback.
        let resp = handle_allternit_mail_mcp(
            &state,
            "user-1",
            &json!({
                "jsonrpc": "2.0", "id": 3, "method": "tools/call",
                "params": { "name": "allternit_mail.nope", "arguments": {} }
            }),
        )
        .await
        .expect("unknown mail tool intercepted");
        let body = resp;
        assert_eq!(body["result"]["isError"], true);

        // Non-mail tools/call and other methods fall through to the sidecar.
        assert!(handle_allternit_mail_mcp(
            &state,
            "user-1",
            &json!({
                "jsonrpc": "2.0", "id": 4, "method": "tools/call",
                "params": { "name": "list_apps", "arguments": {} }
            }),
        )
        .await
        .is_none());
    }

    #[tokio::test]
    async fn mcp_send_enforces_agent_ownership() {
        let temp = tempfile::tempdir().unwrap().keep();
        let state = test_app_state(&temp).await;
        {
            let conn = state.db.connect().unwrap();
            conn.execute(
                "INSERT INTO agents (id, user_id, name, model, provider) VALUES ('agent-1', 'owner-1', 'A', 'm', 'p')",
                [],
            )
            .unwrap();
        }
        // A different user cannot send through someone else's agent.
        let resp = handle_allternit_mail_mcp(
            &state,
            "intruder",
            &json!({
                "jsonrpc": "2.0", "id": 5, "method": "tools/call",
                "params": { "name": "allternit_mail.send", "arguments": {
                    "agent_id": "agent-1", "to": "x@y.z", "subject": "hi", "text": "body"
                } }
            }),
        )
        .await
        .expect("send intercepted");
        let body = resp;
        assert_eq!(body["result"]["isError"], true);
        let payload: Value =
            serde_json::from_str(body["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(payload["error"], "forbidden");
    }

    #[tokio::test]
    async fn resolver_marks_sidecar_and_native_connections() {
        let temp = tempfile::tempdir().unwrap().keep();
        let state = test_app_state(&temp).await;
        {
            let conn = state.db.connect().unwrap();
            conn.execute(
                "INSERT INTO agents (id, user_id, name, model, provider) VALUES ('agent-1', 'user-1', 'A', 'm', 'p')",
                [],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO connector_connections (id, connector_id, user_id, auth_type, status, backend)
                 VALUES ('c1', 'gmail', 'user-1', 'oauth2', 'connected', 'open_connector')",
                [],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO connector_connections (id, connector_id, user_id, auth_type, status, account, backend)
                 VALUES ('c2', 'allternit-mail', 'user-1', 'allternit_native', 'connected', 'agent-1@agents.test', 'allternit_native')",
                [],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO agent_identity_channels (id, agent_id, user_id, email_address, email_provider, email_send_enabled, email_receive_enabled)
                 VALUES ('ch1', 'agent-1', 'user-1', 'agent-1@agents.test', 'mailflare', 1, 1)",
                [],
            )
            .unwrap();
        }
        let app = crate::allternit_bus_routes::allternit_bus_router().with_state(state);
        let user = crate::auth::AuthUser {
            user_id: "user-1".to_string(),
            email: None,
            name: None,
            avatar_url: None,
            tenant_id: None,
            organization_id: None,
            organization_role: None,
            organization_slug: None,
        };
        let resp = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/agents/agent-1/connectors/resolve")
                    .header("content-type", "application/json")
                    .extension(user)
                    .body(Body::from(
                        json!({ "bindings": [
                            { "connector_id": "gmail", "provider": "gmail", "label": "Gmail" },
                            { "connector_id": "allternit-mail", "provider": "allternit-mail", "label": "Allternit Mail" }
                        ] })
                        .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let body = body_json(resp.into_body()).await;
        assert_eq!(body["missing"].as_array().unwrap().len(), 0);
        assert_eq!(body["credentials"].as_array().unwrap().len(), 0);
        let conns = body["connections"].as_array().unwrap();
        assert_eq!(conns.len(), 2, "connections: {conns:?}");
        let gmail = conns
            .iter()
            .find(|c| c["connector_id"] == "gmail")
            .expect("gmail marker");
        assert_eq!(gmail["backend"], "open_connector");
        assert_eq!(gmail["via"], "mcp");
        assert_eq!(gmail["connected"], true);
        let mail = conns
            .iter()
            .find(|c| c["connector_id"] == "allternit-mail")
            .expect("mail marker");
        assert_eq!(mail["backend"], "allternit_native");
        assert_eq!(mail["via"], "agent_email");
        assert_eq!(mail["address"], "agent-1@agents.test");
    }

    #[tokio::test]
    async fn connectors_setup_status_returns_shape_when_unconfigured() {
        let temp = tempfile::tempdir().unwrap().keep();
        let state = test_app_state(&temp).await;
        let app = connector_router().with_state(state);

        let resp = app
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/connectors/setup-status")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let body = body_json(resp.into_body()).await;
        assert_eq!(body["ready"], false);
        let checks = body.get("checks").expect("checks object");
        assert!(checks.get("allternit_mail").is_some());
        assert!(checks.get("sidecar").is_some());
        assert!(checks.get("gmail").is_some());
        assert!(checks.get("google_drive").is_some());
        // No mail env vars here: Allternit Mail is configured only when this
        // runtime is signed in (cloud-brokered mail).
        assert_eq!(checks["allternit_mail"]["configured"], crate::mailflare_client::brokered_available());
        // Sidecar / OAuth state depends on the host environment; only assert shape.
        assert!(checks["sidecar"]["healthy"].is_boolean());
        assert!(checks["gmail"]["configured"].is_boolean());
        assert!(checks["google_drive"]["configured"].is_boolean());
        assert!(checks["gmail"]["setup_hint"].is_string());
    }
}

#[cfg(test)]
mod device_org_role_tests {
    use super::{parse_device_organizations, DeviceIdentity};
    use serde_json::json;

    #[test]
    fn verify_token_organizations_are_parsed_and_looked_up_by_org() {
        let body = json!({
            "userId": "user_owner",
            "organizations": [
                { "id": "org_a", "role": "org:admin" },
                { "id": "org_b", "role": "org:member" },
                { "id": "", "role": "org:admin" },
                { "id": "org_c" },
                "junk"
            ]
        });
        let identity = DeviceIdentity {
            user_id: "user_owner".into(),
            email: None,
            organizations: parse_device_organizations(&body),
        };
        assert_eq!(identity.organizations.len(), 2, "malformed entries are skipped");
        assert_eq!(identity.role_in("org_a"), Some("org:admin"));
        assert_eq!(identity.role_in("org_b"), Some("org:member"));
        assert_eq!(identity.role_in("org_other"), None, "no membership → role unknown");
    }

    #[test]
    fn an_older_cloud_api_without_organizations_yields_no_roles() {
        assert!(parse_device_organizations(&json!({ "userId": "u" })).is_empty());
        assert!(parse_device_organizations(&json!({ "organizations": null })).is_empty());
    }

    /// End to end through the local upsert: the device path's role (from the
    /// cloud-verified identity) promotes the owner, and an unknown org keeps
    /// whatever role is already stored.
    #[test]
    fn device_path_role_reaches_the_local_membership_row() {
        let temp = tempfile::tempdir().unwrap();
        let db = crate::db::DbHandle::new(temp.path().join("t.db")).unwrap();
        let identity = DeviceIdentity {
            user_id: "user_owner".into(),
            email: Some("owner@test.local".into()),
            organizations: vec![("org_a".into(), "org:admin".into())],
        };
        let user_for = |org: &str| crate::auth::AuthUser {
            user_id: identity.user_id.clone(),
            email: identity.email.clone(),
            name: None,
            avatar_url: None,
            tenant_id: Some(org.into()),
            organization_id: Some(org.into()),
            organization_role: identity.role_in(org).map(str::to_string),
            organization_slug: None,
        };
        let role_of = |org: &str| -> String {
            db.connect()
                .unwrap()
                .query_row(
                    "SELECT role FROM organization_members WHERE organization_id = ?1 AND user_id = 'user_owner'",
                    [org],
                    |r| r.get(0),
                )
                .unwrap()
        };
        crate::auth::ensure_user_in_db(&db, &user_for("org_a")).unwrap();
        assert_eq!(role_of("org_a"), "admin");
        crate::auth::ensure_user_in_db(&db, &user_for("org_x")).unwrap();
        assert_eq!(role_of("org_x"), "member");
    }
}

#[cfg(test)]
mod offline_identity_tests {
    use super::*;

    #[test]
    fn last_verified_identity_survives_restart_and_expires() {
        let dir = tempfile::tempdir().unwrap();
        let identity = DeviceIdentity {
            user_id: "user_1".into(),
            email: Some("a@b.c".into()),
            organizations: vec![("org_1".into(), "admin".into())],
        };
        assert!(offline_device_identity(dir.path(), "allternit_runtime_x").is_none());
        persist_device_identity(dir.path(), "allternit_runtime_x", &identity);
        assert_eq!(offline_device_identity(dir.path(), "allternit_runtime_x"), Some(identity));
        // Another token is not covered, and the token itself is never stored.
        assert!(offline_device_identity(dir.path(), "allternit_runtime_y").is_none());
        let raw = std::fs::read_to_string(dir.path().join(DEVICE_IDENTITY_FILE)).unwrap();
        assert!(!raw.contains("allternit_runtime_x"));
        // Past the grace window it no longer counts.
        let stale = raw.replace(
            &format!("\"verified_at\":{}", unix_now()),
            "\"verified_at\":1",
        );
        std::fs::write(dir.path().join(DEVICE_IDENTITY_FILE), stale).unwrap();
        assert!(offline_device_identity(dir.path(), "allternit_runtime_x").is_none());
    }
}

#[cfg(test)]
mod multi_account_tests {
    use super::*;

    fn row(id: &str, account: &str, key: &str, status: &str, is_default: bool) -> AccountRow {
        AccountRow {
            id: id.into(),
            account: account.into(),
            account_key: key.into(),
            status: status.into(),
            is_default,
            metadata: None,
            created_at: String::new(),
            updated_at: String::new(),
        }
    }

    #[test]
    fn selection_is_explicit_then_default_then_most_recent() {
        // Most recently updated first, as `load_accounts` returns them.
        let rows = vec![
            row("c2", "Work@Example.com", "work@example.com", "connected", false),
            row("c1", "me@example.com", "me@example.com", "connected", true),
        ];
        assert_eq!(pick_account(&rows, None, None).unwrap().unwrap().id, "c1");
        assert_eq!(pick_account(&rows, Some("c2"), None).unwrap().unwrap().id, "c2");
        assert_eq!(
            pick_account(&rows, None, Some("WORK@example.com")).unwrap().unwrap().id,
            "c2"
        );
        // Unknown explicit choices never fall back to the default.
        assert!(pick_account(&rows, Some("nope"), None).is_err());
        assert!(pick_account(&rows, None, Some("other@example.com")).is_err());
        // No default connected: most recent connected wins over a pending default.
        let rows = vec![
            row("c3", "b@x.com", "b@x.com", "connected", false),
            row("c1", "", "pending:1", "pending", true),
        ];
        assert_eq!(pick_account(&rows, None, None).unwrap().unwrap().id, "c3");
        assert!(pick_account(&[], None, None).unwrap().is_none());
    }

    #[test]
    fn adding_an_account_keeps_the_default_and_reauth_does_not_duplicate() {
        let temp = tempfile::tempdir().unwrap();
        let db = crate::db::DbHandle::new(temp.path().join("t.db")).unwrap();
        let conn = db.connect().unwrap();
        let connect = |add: bool, ident: &str| {
            let key = write_key(&conn, "gmail", "u1", add, ident).unwrap();
            conn.execute(
                "INSERT INTO connector_connections (id, connector_id, user_id, auth_type, status, account, account_key)
                 VALUES (?1, 'gmail', 'u1', 'oauth2', 'connected', ?2, ?3)
                 ON CONFLICT(connector_id, user_id, account_key) DO UPDATE SET status='connected', account=excluded.account",
                params![uuid::Uuid::new_v4().to_string(), ident, key],
            )
            .unwrap();
            settle_account(&conn, "gmail", "u1", &key, ident).unwrap();
        };
        connect(false, "A@x.com");
        connect(true, "b@x.com");
        connect(true, "B@x.com"); // same account again: re-auth
        let rows = load_accounts(&conn, "gmail", "u1").unwrap();
        assert_eq!(rows.len(), 2);
        let default = rows.iter().find(|r| r.is_default).unwrap();
        assert_eq!(default.account_key, "a@x.com");
        assert_eq!(rows.iter().filter(|r| r.is_default).count(), 1);
    }

    #[test]
    fn an_oauth_sign_in_is_named_after_who_signed_in_and_reauth_merges() {
        // GitHub/Notion/Slack: the row starts pending with no identity and is
        // named once the callback learns who signed in.
        let temp = tempfile::tempdir().unwrap();
        let db = crate::db::DbHandle::new(temp.path().join("t.db")).unwrap();
        let conn = db.connect().unwrap();
        let sign_in = |who: &str| {
            let key = write_key(&conn, "github", "u1", true, "").unwrap();
            let id = uuid::Uuid::new_v4().to_string();
            conn.execute(
                "INSERT INTO connector_connections (id, connector_id, user_id, auth_type, status, account_key)
                 VALUES (?1, 'github', 'u1', 'oauth2', 'connected', ?2)",
                params![id, key],
            )
            .unwrap();
            name_connected_row(&conn, &id, "github", "u1", who).unwrap();
        };
        sign_in("octocat");
        // The person renames it; signing in again must keep that name.
        conn.execute(
            "UPDATE connector_connections SET metadata='{\"label\":\"Personal\"}' WHERE account_key='octocat'",
            [],
        )
        .unwrap();
        sign_in("work-bot");
        sign_in("OctoCat"); // the same GitHub account again
        let rows = load_accounts(&conn, "github", "u1").unwrap();
        assert_eq!(rows.len(), 2);
        let octo = rows.iter().find(|r| r.account_key == "octocat").unwrap();
        assert_eq!(octo.meta_str("label").as_deref(), Some("Personal"));
        assert!(rows.iter().any(|r| r.account_key == "work-bot"));
        assert_eq!(rows.iter().filter(|r| r.is_default).count(), 1);
    }
}
