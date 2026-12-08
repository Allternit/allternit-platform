//! Authenticated native Guidance V1. Selected-computer routing stays in the
//! existing owner relay; this handler only talks to this computer's engine.
use std::{collections::HashMap, sync::Arc};
use axum::{body::Body, extract::{Extension, Path, Query, State}, http::{HeaderMap, StatusCode}, response::{IntoResponse, Response}, routing::get, Json, Router};
use serde_json::json;
use crate::{auth::AuthUser, AppState};

pub fn router() -> Router<Arc<AppState>> {
    Router::new().route("/v1/session/:id/guidance", get(read).patch(update))
}
async fn read(State(state): State<Arc<AppState>>, Extension(user): Extension<AuthUser>, headers: HeaderMap,
    Path(id): Path<String>, Query(query): Query<HashMap<String, String>>) -> Response {
    forward(&state, &user, headers, id, query, reqwest::Method::GET, None).await
}
async fn update(State(state): State<Arc<AppState>>, Extension(user): Extension<AuthUser>, headers: HeaderMap,
    Path(id): Path<String>, Query(query): Query<HashMap<String, String>>, Json(body): Json<serde_json::Value>) -> Response {
    forward(&state, &user, headers, id, query, reqwest::Method::PATCH, Some(body)).await
}
async fn forward(state: &Arc<AppState>, user: &AuthUser, headers: HeaderMap, id: String,
    query: HashMap<String, String>, method: reqwest::Method, body: Option<serde_json::Value>) -> Response {
    // Fail closed on ownership/database errors. Metadata cannot grant access.
    let conn = match state.db.connect() {
        Ok(c) => c,
        Err(_) => return (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({"error":"membership database error"}))).into_response(),
    };
    if let Err((status, message)) = crate::project_session_routes::owned_session(&conn, &user.user_id, &id) {
        return (status, Json(json!({"error":message}))).into_response();
    }
    drop(conn);
    let url = format!("{}/v1/session/{}/guidance", crate::agent_session_routes::gizzi_base(), urlencoding::encode(&id));
    let mut request = crate::agent_session_routes::gizzi_client(&headers).request(method, url);
    // Only the native directory convention crosses this seam; never reroute
    // using model-supplied identity or an arbitrary upstream URL.
    if let Some(directory) = query.get("directory") { request = request.query(&[("directory", directory)]); }
    if let Some(body) = body { request = request.json(&body); }
    match request.send().await {
        Ok(upstream) => {
            let status = StatusCode::from_u16(upstream.status().as_u16()).unwrap_or(StatusCode::BAD_GATEWAY);
            let content_type = upstream.headers().get("content-type").cloned();
            match upstream.bytes().await {
                Ok(bytes) => {
                    let mut response = (status, Body::from(bytes)).into_response();
                    if let Some(value) = content_type { response.headers_mut().insert("content-type", value); }
                    response
                }
                Err(_) => (StatusCode::BAD_GATEWAY, Json(json!({"error":"guidance_runtime_unavailable"}))).into_response(),
            }
        }
        Err(_) => (StatusCode::BAD_GATEWAY, Json(json!({"error":"guidance_runtime_unavailable"}))).into_response(),
    }
}

/// Startup gate shared by native creation callers; a successful PATCH alone
/// can still mean pending or unsupported.
pub(crate) fn selection_active(state: &serde_json::Value, mode: &str) -> bool {
    state.get("version").and_then(serde_json::Value::as_u64) == Some(1)
        && state.get("requested").and_then(serde_json::Value::as_str) == Some(mode)
        && state.get("status").and_then(serde_json::Value::as_str) == Some("active")
        && state.get("pending").is_none()
        && (mode == "auto" || state.get("effective").and_then(serde_json::Value::as_str) == Some(mode))
        && matches!(state.get("effective").and_then(serde_json::Value::as_str), Some("full" | "lean"))
        && state.get("context").and_then(serde_json::Value::as_str) != Some("external")
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn explicit_start_refuses_pending_unsupported_and_effective_mismatch() {
        let active = json!({"version":1,"requested":"lean","effective":"lean","status":"active","context":"fresh"});
        assert!(selection_active(&active, "lean"));
        let mut pending = active.clone(); pending["pending"] = json!("lean");
        assert!(!selection_active(&pending, "lean"));
        let mut unsupported = active.clone(); unsupported["status"] = json!("unsupported");
        assert!(!selection_active(&unsupported, "lean"));
        let mut mismatch = active.clone(); mismatch["effective"] = json!("full");
        assert!(!selection_active(&mismatch, "lean"));
        assert!(!selection_active(&active, "full"));
    }
}
