//! Runtime side of the public MCP edge.
//!
//! `mcp.allternit.com` is served by cloud-api, because Claude and ChatGPT can't
//! reach a user's Mac or cloud computer. The cloud verifies the OAuth token
//! (`aud`, `bots:act` / `agents:read`, Clerk signature), finds the owner's
//! runtime, and forwards the JSON-RPC body here over the signed relay, with the
//! verified user in `x-allternit-owner`. [`RelayedAuth`] checks that signature
//! (so only cloud-api can reach these paths, and only as the user this runtime
//! is paired as); the connector's own owner checks then run unchanged.
//!
//! * `POST /webhooks/mcp-edge/bots/:vendorBotId` — the vendor-bot connector.
//!   `x-allternit-mcp-client` names the OAuth client (for the keys page and the
//!   revoke check).
//! * `POST /webhooks/mcp-edge/server` — the read-only agents server.
//! * `POST /webhooks/mcp-edge/connectors` — the owner's connectors as one MCP
//!   server (`mcp.allternit.com/mcp/connectors`): the same tool union a chat turn
//!   gets from `mcp_user_proxy`. An outside app can't answer Allternit's approval
//!   prompt, so a tool that needs confirmation is refused, never auto-confirmed.
//! * `POST /webhooks/mcp-edge/runtimes` — the runtimes server
//!   (`mcp.allternit.com/mcp/runtimes`, scope `runtimes:act`): the cloud already
//!   checked the token, so [`crate::mcp_runtimes::serve_runtimes_rpc`] runs as
//!   the verified owner. The caller is always an OUTSIDE client (never the
//!   owner's own app), so a new `start_runtime_session` waits for approval in
//!   Ready for you.
//! * `POST /webhooks/mcp-edge/phone` — Messages on the owner's phone
//!   (`mcp.allternit.com/mcp/phone`, Native Bridge D8). The app is
//!   `mcp:<x-allternit-mcp-client>`; the token's verified `messages:*` scopes
//!   ride in `params._meta["allternit.com/scopes"]` (inside the signed body).
//!   See `phone_messages::serve_edge_rpc`: no grant from the phone = no tools.
//!
//! A vendor bot this runtime doesn't hold answers 404 `{"error":"not_found"}`;
//! the cloud then tries the owner's next runtime.

use std::sync::Arc;

use axum::{
    extract::{Path, State},
    http::HeaderMap,
    response::Response,
    routing::post,
    Router,
};

use crate::relay_auth::{secret_layer, RelaySecret, RelayedAuth};
use crate::AppState;

pub const BOTS_PATH_PREFIX: &str = "/webhooks/mcp-edge/bots";
pub const SERVER_PATH: &str = "/webhooks/mcp-edge/server";
pub const CONNECTORS_PATH: &str = "/webhooks/mcp-edge/connectors";
pub const RUNTIMES_PATH: &str = "/webhooks/mcp-edge/runtimes";
pub const PHONE_PATH: &str = "/webhooks/mcp-edge/phone";
/// Header cloud-api sets to the OAuth client behind the call.
pub const CLIENT_HEADER: &str = "x-allternit-mcp-client";

pub fn mcp_edge_router() -> Router<Arc<AppState>> {
    mcp_edge_router_with(crate::relay_auth::process_secret())
}

pub fn mcp_edge_router_with(secret: Arc<dyn RelaySecret>) -> Router<Arc<AppState>> {
    Router::new()
        .route("/webhooks/mcp-edge/bots/:vendor_bot_id", post(bot_rpc))
        .route(SERVER_PATH, post(agents_rpc))
        .route(CONNECTORS_PATH, post(connectors_rpc))
        .route(RUNTIMES_PATH, post(runtimes_rpc))
        .route(PHONE_PATH, post(phone_rpc))
        .layer(secret_layer(secret))
}

async fn bot_rpc(State(state): State<Arc<AppState>>, Path(vendor_bot_id): Path<String>, headers: HeaderMap, auth: RelayedAuth) -> Response {
    let client = headers.get(CLIENT_HEADER).and_then(|v| v.to_str().ok()).map(str::trim).filter(|c| !c.is_empty()).map(str::to_string);
    let req = match auth.json::<serde_json::Value>() {
        Ok(req) => req,
        Err(resp) => return resp,
    };
    crate::mcp_vendor_bots::serve_bot_rpc(&state, &auth.owner, &vendor_bot_id, client, &req).await
}

async fn agents_rpc(State(state): State<Arc<AppState>>, auth: RelayedAuth) -> Response {
    crate::mcp_server_routes::relayed_agents_rpc(&state, &auth.owner, &auth.body).await
}

/// The outside client behind a relayed runtimes call. Never `None`: a relayed
/// call is never the owner's own app, so the outside start gate always applies.
fn outside_client(headers: &HeaderMap) -> String {
    headers.get(CLIENT_HEADER).and_then(|v| v.to_str().ok()).map(str::trim).filter(|c| !c.is_empty()).unwrap_or("oauth-client").to_string()
}

async fn runtimes_rpc(State(state): State<Arc<AppState>>, headers: HeaderMap, auth: RelayedAuth) -> Response {
    let req = match auth.json::<serde_json::Value>() {
        Ok(req) => req,
        Err(resp) => return resp,
    };
    let client = outside_client(&headers);
    let origin = crate::mcp_runtimes::Origin::outside(client.clone());
    crate::mcp_runtimes::serve_runtimes_rpc(&state, &auth.owner, Some(client), &origin, &req).await
}

async fn connectors_rpc(State(state): State<Arc<AppState>>, auth: RelayedAuth) -> Response {
    use axum::response::IntoResponse;
    let req = match auth.json::<serde_json::Value>() {
        Ok(req) => req,
        Err(resp) => return resp,
    };
    let allow_private = crate::mcp_apps::allow_private_hosts();
    match crate::mcp_user_proxy::dispatch_rpc(&state, &auth.owner, crate::mcp_user_proxy::RpcCaller::Edge, &req, allow_private).await {
        Some(payload) => crate::mcp_server_routes::rpc_response(req["method"].as_str().unwrap_or_default(), &req["params"], payload),
        None => axum::http::StatusCode::ACCEPTED.into_response(),
    }
}

/// The outside app behind a relayed call, as `mcp:<client_id>`; `None` when
/// the header is missing or not a valid id.
pub fn phone_principal(headers: &HeaderMap) -> Option<crate::phone_messages::Principal> {
    let client = headers.get(CLIENT_HEADER).and_then(|v| v.to_str().ok()).map(str::trim).filter(|c| !c.is_empty())?;
    crate::phone_messages::Principal::parse(&format!("mcp:{client}"))
}

async fn phone_rpc(State(state): State<Arc<AppState>>, headers: HeaderMap, auth: RelayedAuth) -> Response {
    use axum::response::IntoResponse;
    let Some(principal) = phone_principal(&headers) else {
        return (axum::http::StatusCode::BAD_REQUEST, axum::Json(serde_json::json!({ "error": "client_required" }))).into_response();
    };
    let req = match auth.json::<serde_json::Value>() {
        Ok(req) => req,
        Err(resp) => return resp,
    };
    match crate::phone_messages::serve_edge_rpc(&state, &auth.owner, &principal, &req).await {
        Some(payload) => crate::mcp_server_routes::rpc_response(req["method"].as_str().unwrap_or_default(), &req["params"], payload),
        None => axum::http::StatusCode::ACCEPTED.into_response(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::relay_auth::{relayed_post, StaticRelaySecret};
    use axum::http::StatusCode;
    use serde_json::{json, Value};
    use tower::ServiceExt;

    const TOKEN: &str = "device-token";

    async fn app(tag: &str) -> Router {
        let st = crate::aai_facade::test_util::setup(tag, "READY").await;
        mcp_edge_router_with(Arc::new(StaticRelaySecret { token: TOKEN.into(), owner: "user-a".into() })).with_state(st)
    }

    async fn call(app: &Router, path: &str, body: &Value, signed_as: Option<(&str, &str)>, client: Option<&str>) -> (StatusCode, Value) {
        let mut req = relayed_post(path, body.to_string().as_bytes(), signed_as);
        if let Some(c) = client {
            req.headers_mut().insert(CLIENT_HEADER, c.parse().unwrap());
        }
        let resp = app.clone().oneshot(req).await.unwrap();
        let status = resp.status();
        let bytes = axum::body::to_bytes(resp.into_body(), 1 << 20).await.unwrap();
        (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
    }

    fn list() -> Value {
        json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" })
    }

    #[tokio::test]
    async fn an_unsigned_or_wrongly_signed_call_never_reaches_the_connector() {
        let app = app("edge-unsigned").await;
        let path = "/webhooks/mcp-edge/bots/bot-vendor";
        assert_eq!(call(&app, path, &list(), None, None).await.0, StatusCode::UNAUTHORIZED);
        assert_eq!(call(&app, path, &list(), Some(("other-token", "user-a")), None).await.0, StatusCode::UNAUTHORIZED);
        // Signed by this runtime's key but for a different owner than it is paired as.
        assert_eq!(call(&app, path, &list(), Some((TOKEN, "user-b")), None).await.0, StatusCode::UNAUTHORIZED);
        // The connectors union behind mcp.allternit.com/mcp/connectors is behind the same signature.
        assert_eq!(call(&app, CONNECTORS_PATH, &list(), None, None).await.0, StatusCode::UNAUTHORIZED);
        assert_eq!(call(&app, CONNECTORS_PATH, &list(), Some((TOKEN, "user-b")), None).await.0, StatusCode::UNAUTHORIZED);
        let (status, body) = call(&app, CONNECTORS_PATH, &list(), Some((TOKEN, "user-a")), None).await;
        assert_eq!(status, StatusCode::OK);
        assert!(body["result"]["tools"].is_array(), "{body}");
    }

    #[tokio::test]
    async fn a_signed_call_runs_the_connector_as_the_verified_owner() {
        let app = app("edge-owner").await;
        let (status, body) = call(&app, "/webhooks/mcp-edge/bots/bot-vendor", &list(), Some((TOKEN, "user-a")), Some("claude-connector")).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["result"]["tools"].as_array().map(Vec::len), Some(crate::mcp_vendor_bots::tool_descriptors().len()), "{body}");
    }

    #[tokio::test]
    async fn protocol_errors_get_the_spec_http_status_through_the_relay() {
        let app = app("edge-status").await;
        let path = "/webhooks/mcp-edge/bots/bot-vendor";
        let owner = Some((TOKEN, "user-a"));
        let modern = |method: &str, version: &str| json!({ "jsonrpc": "2.0", "id": 9, "method": method, "params": { "_meta": { "io.modelcontextprotocol/protocolVersion": version } } });
        let (status, body) = call(&app, path, &modern("nope/nope", "2026-07-28"), owner, None).await;
        assert_eq!((status, body["error"]["code"].as_i64()), (StatusCode::NOT_FOUND, Some(-32601)), "modern unknown method is 404");
        let (status, body) = call(&app, path, &modern("tools/list", "2099-01-01"), owner, None).await;
        assert_eq!((status, body["error"]["code"].as_i64()), (StatusCode::BAD_REQUEST, Some(-32022)));
        // Legacy clients keep getting 200 for every JSON-RPC error.
        let (status, body) = call(&app, path, &json!({ "jsonrpc": "2.0", "id": 9, "method": "nope/nope" }), owner, None).await;
        assert_eq!((status, body["error"]["code"].as_i64()), (StatusCode::OK, Some(-32601)));
        let (status, _) = call(&app, "/webhooks/mcp-edge/server", &modern("nope/nope", "2026-07-28"), owner, None).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "agents server too");
    }

    /// `/mcp/phone`: signed like every edge path, the app must be named, and
    /// with nothing allowed (here: the flag off) it lists no tools.
    #[tokio::test]
    async fn the_phone_edge_is_signed_names_its_client_and_lists_nothing_unallowed() {
        let app = app("edge-phone").await;
        let scoped = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list", "params": { "_meta": { "allternit.com/scopes": ["messages:read"] } } });
        assert_eq!(call(&app, PHONE_PATH, &scoped, None, Some("claude-desktop")).await.0, StatusCode::UNAUTHORIZED);
        assert_eq!(call(&app, PHONE_PATH, &scoped, Some((TOKEN, "user-b")), Some("claude-desktop")).await.0, StatusCode::UNAUTHORIZED);
        let (status, body) = call(&app, PHONE_PATH, &scoped, Some((TOKEN, "user-a")), None).await;
        assert_eq!((status, body["error"].as_str()), (StatusCode::BAD_REQUEST, Some("client_required")));
        let (status, body) = call(&app, PHONE_PATH, &scoped, Some((TOKEN, "user-a")), Some("bad client id!")).await;
        assert_eq!((status, body["error"].as_str()), (StatusCode::BAD_REQUEST, Some("client_required")));
        let (status, body) = call(&app, PHONE_PATH, &scoped, Some((TOKEN, "user-a")), Some("claude-desktop")).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["result"]["tools"], json!([]), "{body}");
        let init = json!({ "jsonrpc": "2.0", "id": 2, "method": "initialize", "params": { "protocolVersion": "2025-06-18" } });
        let (status, body) = call(&app, PHONE_PATH, &init, Some((TOKEN, "user-a")), Some("claude-desktop")).await;
        assert_eq!((status, body["result"]["serverInfo"]["name"].as_str()), (StatusCode::OK, Some("allternit-phone-messages")), "{body}");
    }

    #[tokio::test]
    async fn a_bot_this_runtime_does_not_hold_is_a_plain_404() {
        let app = app("edge-404").await;
        for bot in ["nope", "bot-native"] {
            let (status, body) = call(&app, &format!("/webhooks/mcp-edge/bots/{bot}"), &list(), Some((TOKEN, "user-a")), None).await;
            assert_eq!((status, body["error"].as_str()), (StatusCode::NOT_FOUND, Some("not_found")), "{bot}");
        }
    }

    #[tokio::test]
    async fn a_revoked_client_is_refused_on_its_next_call() {
        let st = crate::aai_facade::test_util::setup("edge-revoked", "READY").await;
        let app = mcp_edge_router_with(Arc::new(StaticRelaySecret { token: TOKEN.into(), owner: "user-a".into() })).with_state(st.clone());
        let path = "/webhooks/mcp-edge/bots/bot-vendor";
        assert_eq!(call(&app, path, &list(), Some((TOKEN, "user-a")), Some("claude-connector")).await.0, StatusCode::OK);
        st.db.connect().unwrap().execute("UPDATE vendor_connector_clients SET revoked_at = '2026-01-01T00:00:00Z' WHERE client = 'claude-connector'", []).unwrap();
        assert_eq!(call(&app, path, &list(), Some((TOKEN, "user-a")), Some("claude-connector")).await.0, StatusCode::UNAUTHORIZED);
    }

    #[tokio::test]
    async fn the_runtimes_server_is_behind_the_relay_signature_and_lists_its_tools() {
        let app = app("edge-runtimes").await;
        assert_eq!(call(&app, RUNTIMES_PATH, &list(), None, None).await.0, StatusCode::UNAUTHORIZED);
        assert_eq!(call(&app, RUNTIMES_PATH, &list(), Some((TOKEN, "user-b")), None).await.0, StatusCode::UNAUTHORIZED);
        let (status, body) = call(&app, RUNTIMES_PATH, &list(), Some((TOKEN, "user-a")), Some("claude-ai")).await;
        assert_eq!(status, StatusCode::OK);
        let names: Vec<&str> = body["result"]["tools"].as_array().unwrap().iter().filter_map(|t| t["name"].as_str()).collect();
        assert!(names.contains(&"start_runtime_session") && names.contains(&"list_runtimes"), "{names:?}");
    }

    #[tokio::test]
    async fn a_relayed_runtimes_start_is_always_an_outside_start_that_waits_for_approval() {
        let st = crate::aai_facade::test_util::setup("edge-runtimes-start", "READY").await;
        let app = mcp_edge_router_with(Arc::new(StaticRelaySecret { token: TOKEN.into(), owner: "user-a".into() })).with_state(st.clone());
        crate::project_session_routes::register_owner(&st.db, "ses_edge", "user-a").unwrap();
        let start = json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": { "name": "start_runtime_session", "arguments": { "runtimeId": "claude", "hostSessionId": "ses_edge", "cwd": "~/work" } } });
        // No client header: still an outside caller, never the owner's own app.
        for client in [Some("claude-ai"), None] {
            let (status, body) = call(&app, RUNTIMES_PATH, &start, Some((TOKEN, "user-a")), client).await;
            assert_eq!(status, StatusCode::OK, "{body}");
            assert_eq!(body["result"]["structuredContent"]["pending"], true, "{body}");
            assert_eq!(body["result"]["structuredContent"]["session"]["connect"]["reason"], "approval_pending");
        }
        let c = st.db.connect().unwrap();
        let started: i64 = c.query_row("SELECT COUNT(*) FROM inbox_items WHERE user_id = 'user-a' AND type = 'ready_action'", [], |r| r.get(0)).unwrap();
        assert!(started >= 1, "the start waits in Ready for you");
        assert!(crate::runtime_sessions::list_for_host(&st.db, "user-a", "ses_edge").unwrap()["sessions"].as_array().unwrap().is_empty(), "nothing started");
    }

    #[tokio::test]
    async fn the_agents_server_is_reachable_read_only() {
        let app = app("edge-agents").await;
        let (status, body) = call(&app, SERVER_PATH, &list(), Some((TOKEN, "user-a")), None).await;
        assert_eq!(status, StatusCode::OK);
        let names: Vec<&str> = body["result"]["tools"].as_array().unwrap().iter().filter_map(|t| t["name"].as_str()).collect();
        assert!(names.contains(&"list_agents") && !names.iter().any(|n| n.starts_with("shell")), "{names:?}");
    }
}
