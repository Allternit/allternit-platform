//! Computers console: cloud computer settings (contract
//! `surfaces/docs/dev/computers-console-contract.mdx`, step 2.4).
//!
//! `:id` is the console row id. These routes act only on the caller's cloud
//! computers (`provisioned_instances.id`, same owner rule as
//! `/provisioned-instances/:id/start`). A paired or desktop id is 404
//! `{ "error": "not_a_cloud_computer" }`; clients read 404/405/501 as "not
//! available here".
//!
//! - `GET /api/v1/computers/templates` → `{ templates: [{ id, name, description? }] }`
//!   (the starter allow-list; empty = default Ubuntu only).
//! - `POST /api/v1/computers/:id/restart` → `{ instance }`; 409 `asleep` when
//!   it is not running (never woken), 409 `busy` mid-change.
//! - `POST /api/v1/computers/:id/move` `{ location, confirm: true }` → 202
//!   `{ instance }`: Orgo keeps a computer in the city it was created in (its
//!   `PATCH /computers/{id}/move` changes workspace, not city), so a move is a
//!   fresh computer in the new city and erases the disk (Eoj, 2026-11-21).
//!   The new one is created before the old one is deleted. 400
//!   `confirm_required` / `invalid_location`; 409 `same_location`; 503
//!   `region_unavailable` `{ location }` (old computer untouched). A person's
//!   own session only, like the erase below (403 `person_required`); no typed
//!   name. 409 `busy` / `erase_running` while an erase, move or restore runs.
//! - `GET /api/v1/computers/:id/rebuild` → `{ allowed, code, reason,
//!   lastBackupAt, maxBackupAgeHours, name, unfinished }`: may this computer be
//!   erased now, else why not (`code` + plain `reason`). Read only, so a
//!   paired runtime's device token (`gizzi login`) may ask too. `unfinished`:
//!   an earlier erase or move left no working computer; erase again to finish.
//! - `POST /api/v1/computers/:id/rebuild` `{ confirm: true, name }` → 202
//!   `{ instance }` (status `provisioning` while first boot runs): erase the
//!   computer and start a fresh one on the same row. There is no way back. A
//!   person's own session only: API keys, tokens, OAuth apps, agents and
//!   runtimes are 403 `person_required`. `name` is the console name, exactly
//!   (400 `name_required` / `name_mismatch`). Nothing was erased on 400, 403,
//!   404, 409, 501, 503 `backup_check_failed` and 503 `erase_failed`; 503
//!   `erase_unfinished` = erased, new computer not started, erase again to
//!   retry; 503 `erase_unknown` = not confirmed yet. Pages on an app origin
//!   are 401 `app_session_required`, here and on move and restore.
//!
//! - `GET /api/v1/computers/:id/backups` → `{ backups: [{ id, createdAt,
//!   sizeBytes?, kind }], canRestore }` (step 2.6): the finished Orgo daily
//!   backups, newest first; `canRestore` is Orgo's "can be restored now"
//!   (null when it does not say). Read only, never wakes the computer. 503
//!   `backup_check_failed` when Orgo's answer can't be read.
//! - `POST /api/v1/computers/:id/backups/restore` `{ backupId, confirm: true }`
//!   → 202 `{ instance, backupId }`: an in-place restore (same computer,
//!   same id), which erases what changed since that backup. A person's own
//!   session only (403 `person_required`). 400
//!   `confirm_required` / `backup_id_required`; 404 `backup_not_found`; 409
//!   `restore_unavailable` / `busy` / `erase_running`; 501 `not_supported` while
//!   `ALLTERNIT_ORGO_BACKUP_RESTORE` is off (the default).
//!
//! - `GET /api/v1/computers/:id/ssh-keys` → `{ keys: [{ id, label,
//!   fingerprint, kind, keyType, createdAt, expiresAt }], connect }` (step
//!   2.7): the computer's SSH public keys, oldest first (`kind` `computer` or
//!   `agent`; agent keys carry `expiresAt`), and `connect` `{ host, port,
//!   user, command }` from Orgo while the computer runs and has keys, else
//!   null. Never wakes the computer.
//! - `POST /api/v1/computers/:id/ssh-keys` `{ label, publicKey, kind?,
//!   expiresInMinutes? }` → 201 with the key plus `requiresRestart`: 400
//!   `private_key` / `invalid_public_key` / `one_key_only` /
//!   `public_key_required` / `too_many_keys` / `invalid_kind` /
//!   `invalid_expiry`; 409 `key_exists`, `asleep`, `busy`.
//! - `DELETE /api/v1/computers/:id/ssh-keys/:keyId` → `{ removed,
//!   requiresRestart }`; 404 `key_not_found`. Removing the last key turns
//!   SSH off on the computer.
//!
//! Every error body carries a plain `message`.
//!
//! The location and template on create are fields of
//! `POST /api/v1/provisioned-instances` (`routes/provisioned_instances.rs`).

use axum::{
    extract::{Path, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{delete, get, post},
    Json, Router,
};
use serde::Deserialize;
use std::sync::Arc;

use crate::routes::paired_computers::signed_in_caller;
use crate::routes::sign_requests::{interactive_signer, Fail};
use crate::services::provisioning::{
    CloudActionError, SshKeyInput, REBUILD_BACKUP_MAX_AGE_HOURS, STARTER_TEMPLATES,
};
use crate::{ApiError, ApiState};

pub fn routes() -> Router<Arc<ApiState>> {
    Router::new()
        .route("/api/v1/computers/templates", get(list_templates))
        .route("/api/v1/computers/:id/restart", post(restart))
        .route("/api/v1/computers/:id/move", post(move_computer))
        .route(
            "/api/v1/computers/:id/rebuild",
            get(rebuild_check).post(rebuild),
        )
        .route("/api/v1/computers/:id/backups", get(list_backups))
        .route(
            "/api/v1/computers/:id/backups/restore",
            post(restore_backup),
        )
        .route(
            "/api/v1/computers/:id/ssh-keys",
            get(list_ssh_keys).post(add_ssh_key),
        )
        .route(
            "/api/v1/computers/:id/ssh-keys/:key_id",
            delete(remove_ssh_key),
        )
}

/// The JSON response for a cloud action error.
pub(crate) fn action_error_response(error: &CloudActionError) -> Response {
    let (status, body) = error.parts();
    (
        StatusCode::from_u16(status).unwrap_or(StatusCode::SERVICE_UNAVAILABLE),
        Json(body),
    )
        .into_response()
}

async fn list_templates(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
) -> Result<Json<serde_json::Value>, ApiError> {
    crate::auth::resolve_user_scoped(&state.db, &headers, "compute").await?;
    Ok(Json(serde_json::json!({ "templates": STARTER_TEMPLATES })))
}

async fn restart(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Response, ApiError> {
    let user = crate::auth::resolve_user_scoped(&state.db, &headers, "compute").await?;
    Ok(
        match state
            .provisioning_service
            .restart_cloud(&id, &user.id)
            .await
        {
            Ok(instance) => Json(serde_json::json!({ "instance": instance })).into_response(),
            Err(error) => action_error_response(&error),
        },
    )
}

#[derive(Debug, Default, Deserialize)]
pub struct MoveRequest {
    #[serde(default)]
    location: Option<String>,
    #[serde(default)]
    confirm: bool,
}

async fn move_computer(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
    body: Option<Json<MoveRequest>>,
) -> Result<Response, ApiError> {
    let user_id = match erasing_person(&headers, "move a computer").await {
        Ok(user_id) => user_id,
        Err(refused) => return Ok(refused),
    };
    if let Err(error) = state
        .provisioning_service
        .console_cloud_row(&id, &user_id)
        .await
    {
        return Ok(action_error_response(&error));
    }
    let request = body.map(|Json(request)| request).unwrap_or_default();
    let Some(location) = request.location.filter(|l| !l.trim().is_empty()) else {
        return Ok(action_error_response(&CloudActionError::InvalidLocation));
    };
    if !request.confirm {
        return Ok((
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({
                "error": "confirm_required",
                "message": "Moving starts a fresh computer in the new city and erases this one's files. Send {\"confirm\": true}.",
            })),
        )
            .into_response());
    }
    let service = state.provisioning_service.clone();
    Ok(
        match to_the_end(async move { service.move_cloud(&id, &user_id, &location).await }).await {
            Ok(instance) => (
                StatusCode::ACCEPTED,
                Json(serde_json::json!({ "instance": instance })),
            )
                .into_response(),
            Err(error) => action_error_response(&error),
        },
    )
}

/// Run a move or restore in its own task: a client that hangs up must not
/// stop it halfway. If the task itself dies, reconcile settles the row.
async fn to_the_end<T: Send + 'static>(
    change: impl std::future::Future<Output = Result<T, CloudActionError>> + Send + 'static,
) -> Result<T, CloudActionError> {
    tokio::spawn(change).await.unwrap_or_else(|error| {
        tracing::error!(%error, "move or restore task failed; reconcile settles the row");
        Err(CloudActionError::Api(ApiError::Internal(
            "the change stopped halfway".to_string(),
        )))
    })
}

/// The person signed in to an Allternit app, or the refusal, for a call that
/// wipes a disk (`action`, e.g. "erase a computer"). An API key, a device or
/// runtime token, an OAuth app's token and anything an agent sends is 403; no
/// sign-in, or a page on an app origin, is 401.
async fn erasing_person(headers: &HeaderMap, action: &str) -> Result<String, Response> {
    let refused = || {
        (
            StatusCode::FORBIDDEN,
            Json(serde_json::json!({
                "error": "person_required",
                "message": format!("Only you can {action}, signed in to Allternit yourself. Agents, tokens and API keys can't. Nothing was erased."),
            })),
        )
            .into_response()
    };
    if let Err(error) = super::artifacts_v2::app_handoff::refuse_app_origin(headers) {
        return Err(error.into_response());
    }
    if super::kernel_relay::machine_marker(headers).is_some() {
        return Err(refused());
    }
    // Tests stand in for a Clerk session with this header; compiled out of
    // every non-test build (same pattern as connections::session_user).
    #[cfg(test)]
    if let Some(id) = headers
        .get("x-test-session-user")
        .and_then(|v| v.to_str().ok())
    {
        return Ok(id.to_string());
    }
    match interactive_signer(headers).await {
        Ok(person) => Ok(person.id),
        Err(Fail::Refused(_)) => Err(refused()),
        Err(Fail::Api(error)) => Err(error.into_response()),
    }
}

/// The name the console shows for the caller's cloud computer.
async fn console_name(state: &ApiState, user_id: &str, id: &str) -> Result<String, ApiError> {
    super::computers_console::find_machine(&state.db, user_id, None, id)
        .await?
        .map(|computer| computer.name)
        .ok_or_else(|| ApiError::NotFound("computer".to_string()))
}

async fn rebuild_check(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Response, ApiError> {
    let user_id = signed_in_caller(&state, &headers).await?.user_id;
    let check = match state
        .provisioning_service
        .rebuild_check(&id, &user_id)
        .await
    {
        Ok(check) => check,
        Err(error) => return Ok(action_error_response(&error)),
    };
    let refusal = check.refusal.as_ref().map(|error| error.parts().1);
    let part = |key: &str| refusal.as_ref().map(|body| body[key].clone());
    Ok(Json(serde_json::json!({
        "allowed": refusal.is_none(),
        "code": part("error"),
        "reason": part("message"),
        "lastBackupAt": check.last_backup_at.map(|at| at.to_rfc3339()),
        "maxBackupAgeHours": REBUILD_BACKUP_MAX_AGE_HOURS,
        "name": console_name(&state, &user_id, &id).await?,
        "unfinished": check.unfinished,
    }))
    .into_response())
}

#[derive(Debug, Default, Deserialize)]
pub struct RebuildRequest {
    #[serde(default)]
    confirm: bool,
    #[serde(default)]
    name: Option<String>,
}

async fn rebuild(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
    body: Option<Json<RebuildRequest>>,
) -> Result<Response, ApiError> {
    let user_id = match erasing_person(&headers, "erase a computer").await {
        Ok(user_id) => user_id,
        Err(refused) => return Ok(refused),
    };
    if let Err(error) = state
        .provisioning_service
        .console_cloud_row(&id, &user_id)
        .await
    {
        return Ok(action_error_response(&error));
    }
    let request = body.map(|Json(request)| request).unwrap_or_default();
    let bad_request = |code: &str, message: &str| {
        (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "error": code, "message": message })),
        )
            .into_response()
    };
    if !request.confirm {
        return Ok(bad_request(
            "confirm_required",
            "This can't be undone. Download what you need first. To erase, send {\"confirm\": true} and the computer's name.",
        ));
    }
    // Apps from before the name check send no name.
    let Some(name) = request.name else {
        return Ok(bad_request(
            "name_required",
            "Type this computer's name to erase it. If your app doesn't ask for the name, update it. Nothing was erased.",
        ));
    };
    if name != console_name(&state, &user_id, &id).await? {
        return Ok(bad_request(
            "name_mismatch",
            "That isn't this computer's name. Nothing was erased.",
        ));
    }
    // Its own task: a client that hangs up must not stop an erase between the
    // delete and the create.
    let service = state.provisioning_service.clone();
    let erased = tokio::spawn(async move { service.rebuild_cloud(&id, &user_id).await })
        .await
        .unwrap_or_else(|error| {
            tracing::error!(%error, "rebuild task failed; reconcile settles the row");
            Err(CloudActionError::EraseUnknown)
        });
    Ok(match erased {
        Ok(instance) => (
            StatusCode::ACCEPTED,
            Json(serde_json::json!({ "instance": instance })),
        )
            .into_response(),
        Err(error) => action_error_response(&error),
    })
}

async fn list_backups(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Response, ApiError> {
    let user = crate::auth::resolve_user_scoped(&state.db, &headers, "compute").await?;
    Ok(
        match state
            .provisioning_service
            .cloud_backups(&id, &user.id)
            .await
        {
            Ok(list) => Json(serde_json::json!({
                "backups": list.backups,
                "canRestore": list.can_restore,
            }))
            .into_response(),
            Err(error) => action_error_response(&error),
        },
    )
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RestoreBackupRequest {
    #[serde(default)]
    backup_id: Option<String>,
    #[serde(default)]
    confirm: bool,
}

async fn restore_backup(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
    body: Option<Json<RestoreBackupRequest>>,
) -> Result<Response, ApiError> {
    let user_id = match erasing_person(&headers, "restore a backup").await {
        Ok(user_id) => user_id,
        Err(refused) => return Ok(refused),
    };
    if let Err(error) = state
        .provisioning_service
        .console_cloud_row(&id, &user_id)
        .await
    {
        return Ok(action_error_response(&error));
    }
    let request = body.map(|Json(request)| request).unwrap_or_default();
    let Some(backup_id) = request.backup_id.filter(|b| !b.trim().is_empty()) else {
        return Ok((
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({
                "error": "backup_id_required",
                "message": "Pick a backup to restore.",
            })),
        )
            .into_response());
    };
    if !request.confirm {
        return Ok((
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({
                "error": "confirm_required",
                "message": "Restoring puts this computer back to that backup and erases what changed since. Send {\"confirm\": true}.",
            })),
        )
            .into_response());
    }
    let service = state.provisioning_service.clone();
    let backup = backup_id.clone();
    let restored =
        to_the_end(async move { service.restore_cloud_backup(&id, &user_id, &backup).await }).await;
    Ok(
        match restored {
            Ok(instance) => (
                StatusCode::ACCEPTED,
                Json(serde_json::json!({ "instance": instance, "backupId": backup_id })),
            )
                .into_response(),
            Err(error) => action_error_response(&error),
        },
    )
}

/// The note shown when Orgo needs one restart before a key change works.
const RESTART_NOTE: &str = "Saved. Restart this computer once to put the change in place; until then the old keys keep working.";

async fn list_ssh_keys(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Response, ApiError> {
    let user = crate::auth::resolve_user_scoped(&state.db, &headers, "compute").await?;
    Ok(
        match state.provisioning_service.ssh_keys(&id, &user.id).await {
            Ok(list) => Json(serde_json::json!({ "keys": list.keys, "connect": list.connect }))
                .into_response(),
            Err(error) => action_error_response(&error),
        },
    )
}

async fn add_ssh_key(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
    body: Option<Json<SshKeyInput>>,
) -> Result<Response, ApiError> {
    let user = crate::auth::resolve_user_scoped(&state.db, &headers, "compute").await?;
    let input = body.map(|Json(input)| input).unwrap_or_default();
    Ok(
        match state
            .provisioning_service
            .add_ssh_key(&id, &user.id, input)
            .await
        {
            Ok((key, requires_restart)) => {
                let mut body = serde_json::to_value(&key).unwrap_or_default();
                body["requiresRestart"] = serde_json::Value::Bool(requires_restart);
                if requires_restart {
                    body["message"] = serde_json::Value::String(RESTART_NOTE.to_string());
                }
                (StatusCode::CREATED, Json(body)).into_response()
            }
            Err(error) => action_error_response(&error),
        },
    )
}

async fn remove_ssh_key(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    Path((id, key_id)): Path<(String, String)>,
) -> Result<Response, ApiError> {
    let user = crate::auth::resolve_user_scoped(&state.db, &headers, "compute").await?;
    Ok(
        match state
            .provisioning_service
            .remove_ssh_key(&id, &user.id, &key_id)
            .await
        {
            Ok(requires_restart) => {
                let mut body =
                    serde_json::json!({ "removed": key_id, "requiresRestart": requires_restart });
                if requires_restart {
                    body["message"] = serde_json::Value::String(RESTART_NOTE.to_string());
                }
                Json(body).into_response()
            }
            Err(error) => action_error_response(&error),
        },
    )
}

#[cfg(test)]
#[path = "computers_cloud_tests.rs"]
mod tests;
