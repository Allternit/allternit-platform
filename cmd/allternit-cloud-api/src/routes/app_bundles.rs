//! App bundle upload (Allternit Apps contract `allternit-apps-contract/1` §3.2, §4.2-§4.3;
//! step B1). Service: `services::app_bundles`. Error bodies are `{ error, message, ...extra }`.
//!
//! * `POST /api/v1/app-bundles/begin` `{ entry, files: [{ path, sha256, size, mime }], staff? }`
//!   -> 201 `{ bundle_id, expires_at, have, missing: [{ sha256, size, put_url, headers, expires_at }] }`.
//!   413 `too_large` / `quota_exceeded`, 400 `bad_request`, 403 `not_entitled` (staff flag
//!   from a non-staff caller). A repeat with the same file list returns the same open bundle.
//! * `POST /api/v1/app-bundles/:id/commit` `{ manifest }` -> `{ bundle_id, total_bytes,
//!   file_count, manifest_sha256 }`. 409 `bundle_incomplete` `{ missing }`, 422
//!   `manifest_invalid` `{ errors }`, 422 `hash_mismatch` `{ sha256 }`.
//! * `GET /api/v1/app-bundles/:id` -> `{ id, state, entry, total_bytes, file_count, manifest }`
//!   for the owner; 404 `not_found` for anyone else.
//!
//! Staff = `ALLTERNIT_ADMIN_USER_IDS` (`auth::is_admin_user`). Storage outages answer
//! 503 `unavailable`.

use axum::{
    extract::{DefaultBodyLimit, Path, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use chrono::Utc;
use serde::Deserialize;
use serde_json::{json, Value};
use std::sync::Arc;

use crate::routes::paired_computers::{signed_in_caller, Caller};
use crate::services::{
    app_bundles::{self, BeginRequest, Failure},
    r2::R2Client,
    voice_usage,
};
use crate::{ApiError, ApiState};

/// 20,000 file rows at a few hundred bytes each, for begin and the commit manifest.
const MAX_REQUEST_BYTES: usize = 16 * 1024 * 1024;

#[path = "app_bundle_serve.rs"]
mod serving;

pub fn routes() -> Router<Arc<ApiState>> {
    Router::new()
        .merge(serving::routes())
        .route(
            "/api/v1/app-bundles/begin",
            post(begin).layer(DefaultBodyLimit::max(MAX_REQUEST_BYTES)),
        )
        .route(
            "/api/v1/app-bundles/:id/commit",
            post(commit).layer(DefaultBodyLimit::max(MAX_REQUEST_BYTES)),
        )
        .route("/api/v1/app-bundles/:id", get(describe))
}

fn fail(status: StatusCode, error: &str, message: &str) -> Response {
    (status, Json(json!({ "error": error, "message": message }))).into_response()
}

fn reply(f: Failure) -> Result<Response, ApiError> {
    match f {
        Failure::Api(e) => Err(e),
        Failure::Refused(r) => {
            let mut body = json!({ "error": r.code, "message": r.message });
            if let (Some(obj), Value::Object(extra)) = (body.as_object_mut(), r.extra) {
                obj.extend(extra);
            }
            Ok((StatusCode::from_u16(r.status).unwrap_or(StatusCode::BAD_REQUEST), Json(body)).into_response())
        }
    }
}

/// 401 `sign_in_required` for a missing or bad session (§1, §9); other auth errors pass through.
async fn caller(state: &ApiState, headers: &HeaderMap) -> Result<Caller, Result<Response, ApiError>> {
    if let Err(e) = super::artifacts_v2::app_handoff::refuse_app_origin(headers) {
        return Err(Ok(e.into_response()));
    }
    match signed_in_caller(state, headers).await {
        Ok(c) => Ok(c),
        Err(ApiError::Unauthorized(_) | ApiError::InvalidToken(_) | ApiError::TokenExpired(_) | ApiError::InvalidCredentials(_)) => {
            Err(Ok(fail(StatusCode::UNAUTHORIZED, "sign_in_required", "Sign in to continue.")))
        }
        Err(e) => Err(Err(e)),
    }
}

fn store() -> Result<R2Client, Failure> {
    R2Client::from_env().map_err(|_| {
        Failure::Refused(app_bundles::Refusal {
            status: 503,
            code: "unavailable",
            message: "File storage is not available right now. Try again.".into(),
            extra: json!({}),
        })
    })
}

async fn begin(State(state): State<Arc<ApiState>>, headers: HeaderMap, body: axum::body::Bytes) -> Result<Response, ApiError> {
    let who = match caller(&state, &headers).await {
        Ok(c) => c,
        Err(r) => return r,
    };
    let Ok(req) = serde_json::from_slice::<BeginRequest>(&body) else {
        return Ok(fail(StatusCode::BAD_REQUEST, "bad_request", "That request wasn't valid."));
    };
    let plan = voice_usage::plan_for_user(&state.db, &who.user_id).await?;
    let r2 = match store() {
        Ok(r) => r,
        Err(f) => return reply(f),
    };
    let is_staff = crate::auth::is_admin_user(&who.user_id);
    match app_bundles::begin(&state.db, &r2, &who.user_id, &plan, is_staff, req, Utc::now()).await {
        Ok(v) => Ok((StatusCode::CREATED, Json(v)).into_response()),
        Err(f) => reply(f),
    }
}

#[derive(Debug, Deserialize)]
struct CommitBody {
    manifest: Value,
}

async fn commit(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
    body: axum::body::Bytes,
) -> Result<Response, ApiError> {
    let who = match caller(&state, &headers).await {
        Ok(c) => c,
        Err(r) => return r,
    };
    let Ok(b) = serde_json::from_slice::<CommitBody>(&body) else {
        return Ok(fail(StatusCode::BAD_REQUEST, "bad_request", "That request wasn't valid."));
    };
    // Ownership first, so another account's id answers 404 even when storage is down.
    if let Err(f) = app_bundles::find_owned(&state.db, &who.user_id, &id, Utc::now()).await {
        return reply(f);
    }
    let plan = voice_usage::plan_for_user(&state.db, &who.user_id).await?;
    let r2 = match store() {
        Ok(r) => r,
        Err(f) => return reply(f),
    };
    match app_bundles::commit(&state.db, &r2, &who.user_id, &plan, &id, b.manifest, Utc::now()).await {
        Ok(v) => Ok(Json(v).into_response()),
        Err(f) => reply(f),
    }
}

async fn describe(State(state): State<Arc<ApiState>>, headers: HeaderMap, Path(id): Path<String>) -> Result<Response, ApiError> {
    let who = match caller(&state, &headers).await {
        Ok(c) => c,
        Err(r) => return r,
    };
    let row = match app_bundles::find_owned(&state.db, &who.user_id, &id, Utc::now()).await {
        Ok(r) => r,
        Err(f) => return reply(f),
    };
    let r2 = match store() {
        Ok(r) => r,
        Err(f) if row.state == "committed" => return reply(f),
        // An open bundle has no manifest to read, so it needs no storage.
        Err(_) => return Ok(Json(json!({ "id": row.id, "state": row.state, "entry": row.entry, "total_bytes": row.total_bytes, "file_count": row.file_count, "manifest": null })).into_response()),
    };
    match app_bundles::describe(&r2, &row).await {
        Ok(v) => Ok(Json(v).into_response()),
        Err(f) => reply(f),
    }
}

#[cfg(test)]
#[path = "app_bundles_tests.rs"]
mod tests;
