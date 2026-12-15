//! Spaces placement bridge for computer projects. Cloud-api owns membership
//! and placement; the runtime sends only an owned project's read-only summary.
//! No threads, files, local covers or credentials cross this boundary.

use std::sync::Arc;

use axum::{
    extract::{Extension, Path, State},
    http::{header, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, put},
    body::Bytes,
    Json, Router,
};
use rusqlite::{params, OptionalExtension};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::account_sync::{AccountCloud, SignedAccountCloud};
use crate::auth::AuthUser;
use crate::db::DbHandle;
use crate::AppState;

pub fn project_space_router() -> Router<Arc<AppState>> {
    Router::new().route("/projects/:project_id/space", put(place))
        .route("/spaces", get(spaces_list).post(spaces_create))
        .route("/spaces/:space_id", get(spaces_fetch).patch(spaces_edit))
        .route("/spaces/:space_id/items", get(spaces_items))
}

#[derive(Deserialize)]
struct Placement {
    space_id: String,
}

fn error(status: StatusCode, code: &str, message: &str) -> Response {
    (status, [(header::CACHE_CONTROL, "private, no-store")], Json(json!({ "error": { "code": code, "message": message } }))).into_response()
}

fn summary(db: &DbHandle, id: &str, user: &str) -> Result<Option<Value>, String> {
    let conn = db.connect().map_err(|e| e.to_string())?;
    conn.query_row(
        "SELECT title, description, instructions FROM cowork_projects WHERE id = ?1 AND user_id = ?2",
        params![id, user],
        |r| Ok(json!({
            "title": r.get::<_, String>(0)?,
            "description": r.get::<_, Option<String>>(1)?,
            "instructions": r.get::<_, Option<String>>(2)?,
        })),
    )
    .optional()
    .map_err(|e| e.to_string())
}

async fn place(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    Path(id): Path<String>,
    body: Result<Json<Placement>, axum::extract::rejection::JsonRejection>,
) -> Response {
    // SignedAccountCloud acts as the paired owner, never as an arbitrary
    // authenticated runtime user. Check that identity before any cloud call.
    if crate::relay_auth::process_secret().paired_owner().as_deref() != Some(user.user_id.as_str()) {
        return error(StatusCode::FORBIDDEN, "not_paired_owner", "Use your own paired computer to move this project.");
    }
    let body = match body {
        Ok(Json(body)) => body,
        Err(_) => return error(StatusCode::BAD_REQUEST, "bad_body", "Expected JSON {space_id}."),
    };
    if !crate::cowork_routes::valid_project_id(&id) {
        return error(StatusCode::NOT_FOUND, "not_found", "No such project.");
    }
    let space = if body.space_id == "private" {
        body.space_id
    } else {
        match uuid::Uuid::parse_str(&body.space_id) {
            Ok(id) => id.to_string(),
            Err(_) => return error(StatusCode::BAD_REQUEST, "bad_space", "space_id must be private or a space UUID."),
        }
    };
    let (db, project, owner) = (state.db.clone(), id.clone(), user.user_id.clone());
    let mut payload = match tokio::task::spawn_blocking(move || summary(&db, &project, &owner)).await {
        Ok(Ok(Some(p))) => p,
        Ok(Ok(None)) => return error(StatusCode::NOT_FOUND, "not_found", "No such project."),
        _ => return error(StatusCode::INTERNAL_SERVER_ERROR, "internal", "Could not read this project."),
    };
    payload["space_id"] = json!(space);
    match SignedAccountCloud.send("PUT", &format!("/api/v1/projects/{id}/space"), payload.to_string().into_bytes()).await {
        Ok((status, bytes)) => match (StatusCode::from_u16(status), serde_json::from_slice::<Value>(&bytes)) {
            (Ok(status), Ok(value)) => (
                status,
                [(header::CACHE_CONTROL, "private, no-store")],
                Json(value),
            ).into_response(),
            _ => error(StatusCode::BAD_GATEWAY, "bad_cloud_response", "The cloud returned an invalid response."),
        },
        Err(_) => error(StatusCode::BAD_GATEWAY, "cloud_unreachable", "Could not move this project. Try again when connected."),
    }
}

/// Called by the existing project edit hook. The cloud updates only an
/// existing placement; a private project stays private. Failures are logged
/// and do not turn a successful local edit into a false cloud success.
pub fn follow_edit(db: DbHandle, user_id: String, project_id: String) {
    if crate::relay_auth::process_secret().paired_owner().as_deref() != Some(user_id.as_str()) {
        return;
    }
    tokio::spawn(async move {
        let id = project_id.clone();
        let payload = tokio::task::spawn_blocking(move || summary(&db, &id, &user_id)).await;
        let Ok(Ok(Some(payload))) = payload else { return };
        match SignedAccountCloud.send("PATCH", &format!("/api/v1/projects/{project_id}/space"), payload.to_string().into_bytes()).await {
            Ok((200 | 404, _)) => {}, // no placement is normal when the beta is unused
            Ok((status, _)) => tracing::warn!("space summary refresh for {project_id} answered {status}"),
            Err(e) => tracing::warn!("space summary refresh for {project_id} failed: {e}"),
        }
    });
}

/// CLI/native callers use the paired runtime signing path, not a new credential store.
async fn spaces_proxy(user: AuthUser, method: &str, id: Option<String>, items: bool, body: Bytes) -> Response {
    if crate::relay_auth::process_secret().paired_owner().as_deref() != Some(user.user_id.as_str()) {
        return error(StatusCode::FORBIDDEN, "not_paired_owner", "Use your own paired computer to manage workspaces.");
    }
    let path = match id {
        None => "/api/v1/spaces".to_string(),
        Some(id) if id == "private" => "/api/v1/spaces/private".to_string(),
        Some(id) => match uuid::Uuid::parse_str(&id) {
            Ok(id) => format!("/api/v1/spaces/{id}"),
            Err(_) => return error(StatusCode::NOT_FOUND, "not_found", "No such workspace."),
        },
    };
    let path = if items { format!("{path}/items") } else { path };
    if body.len() > 70_000 { return error(StatusCode::PAYLOAD_TOO_LARGE, "bad_body", "Workspace identity is too large."); }
    match SignedAccountCloud.send(method, &path, body.to_vec()).await {
        Ok((status, bytes)) => match (StatusCode::from_u16(status), serde_json::from_slice::<Value>(&bytes)) {
            (Ok(status), Ok(value)) => (status, [(header::CACHE_CONTROL, "private, no-store")], Json(value)).into_response(),
            _ => error(StatusCode::BAD_GATEWAY, "bad_cloud_response", "The workspace service returned an invalid response."),
        },
        Err(_) => error(StatusCode::BAD_GATEWAY, "cloud_unreachable", "Workspaces are unavailable. Reconnect and retry."),
    }
}
async fn spaces_list(Extension(user): Extension<AuthUser>) -> Response { spaces_proxy(user, "GET", None, false, Bytes::new()).await }
async fn spaces_create(Extension(user): Extension<AuthUser>, body: Bytes) -> Response { spaces_proxy(user, "POST", None, false, body).await }
async fn spaces_fetch(Extension(user): Extension<AuthUser>, Path(id): Path<String>) -> Response { spaces_proxy(user, "GET", Some(id), false, Bytes::new()).await }
async fn spaces_edit(Extension(user): Extension<AuthUser>, Path(id): Path<String>, body: Bytes) -> Response { spaces_proxy(user, "PATCH", Some(id), false, body).await }

async fn spaces_items(Extension(user): Extension<AuthUser>, Path(id): Path<String>) -> Response { spaces_proxy(user, "GET", Some(id), true, Bytes::new()).await }
