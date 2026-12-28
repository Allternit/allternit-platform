//! Encrypted OAuth credentials and first-class organization vault resources.

use axum::{
    extract::{Extension, Path, Query, State},
    http::{Method, StatusCode},
    response::{IntoResponse, Response},
    routing::{delete, get, patch, post},
    Json, Router,
};
use rusqlite::{params, OptionalExtension};
use serde::Deserialize;
use serde_json::{json, Value};
use std::sync::Arc;

use crate::{auth::AuthUser, db::DbHandle, enterprise_auth::CredentialContext, AppState};

/// The Vault list and which bot may use what (`/vault/items`).
#[path = "vault_items.rs"]
pub(crate) mod vault_items;

#[derive(Clone)]
pub struct AllternitVault {
    db: DbHandle,
}

impl AllternitVault {
    pub fn new(db: DbHandle) -> Self {
        Self { db }
    }

    /// Legacy agent/session credential storage retained for existing callers.
    pub fn put(
        &self,
        user: &AuthUser,
        provider: &str,
        agent_id: Option<&str>,
        session_id: Option<&str>,
        oauth_value: &str,
        expires_at: Option<&str>,
    ) -> rusqlite::Result<String> {
        let conn = self.db.connect()?;
        let id = uuid::Uuid::new_v4().to_string();
        conn.execute(
            "INSERT INTO allternit_vault_credentials (id, user_id, organization_id, provider, agent_id, session_id, encrypted_value, expires_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8) ON CONFLICT(user_id, provider, IFNULL(agent_id, ''), IFNULL(session_id, '')) WHERE vault_id IS NULL DO UPDATE SET organization_id = excluded.organization_id, encrypted_value = excluded.encrypted_value, expires_at = excluded.expires_at, revoked_at = NULL, updated_at = CURRENT_TIMESTAMP",
            params![id, user.user_id, user.organization_id, provider, agent_id, session_id, crate::token_crypto::seal(oauth_value), expires_at],
        )?;
        conn.query_row("SELECT id FROM allternit_vault_credentials WHERE vault_id IS NULL AND user_id = ?1 AND provider = ?2 AND agent_id IS ?3 AND session_id IS ?4", params![user.user_id, provider, agent_id, session_id], |row| row.get(0))
    }

    pub fn get(
        &self,
        user_id: &str,
        provider: &str,
        agent_id: Option<&str>,
        session_id: Option<&str>,
    ) -> rusqlite::Result<Option<String>> {
        let conn = self.db.connect()?;
        let sealed: Option<String> = conn.query_row("SELECT encrypted_value FROM allternit_vault_credentials WHERE vault_id IS NULL AND user_id = ?1 AND provider = ?2 AND agent_id IS ?3 AND session_id IS ?4 AND revoked_at IS NULL AND (expires_at IS NULL OR expires_at > CURRENT_TIMESTAMP)", params![user_id, provider, agent_id, session_id], |row| row.get(0)).optional()?;
        Ok(sealed
            .map(|value| crate::token_crypto::open(&value))
            .filter(|value| !value.is_empty()))
    }

    pub fn revoke(&self, user_id: &str, id: &str) -> rusqlite::Result<bool> {
        Ok(self.db.connect()?.execute("UPDATE allternit_vault_credentials SET revoked_at = CURRENT_TIMESTAMP, updated_at = CURRENT_TIMESTAMP WHERE id = ?1 AND user_id = ?2 AND revoked_at IS NULL", params![id, user_id])? > 0)
    }
}

/// Resolve a `vault://org/{org_id}/{cred_name}` reference at template-build
/// time. Access rule mirrors `find_vault`: org vaults are readable by any
/// member of that org, so the requester must belong to `reference.org_id`.
/// Returns the decrypted value, or `None` when no live credential matches.
/// The caller is responsible for never persisting the returned value.
pub(crate) fn resolve_org_vault_secret(
    db: &DbHandle,
    requester: &AuthUser,
    reference: &crate::bot_desktop_templates::VaultSecretRef,
) -> Result<Option<String>, String> {
    let requester_org = requester
        .organization_id
        .as_deref()
        .or(requester.tenant_id.as_deref());
    if requester_org != Some(reference.org_id.as_str()) {
        return Err(format!(
            "no vault access to organization {:?} (requester org {:?})",
            reference.org_id, requester_org
        ));
    }
    let conn = db.connect().map_err(|e| e.to_string())?;
    let sealed: Option<String> = conn
        .query_row(
            "SELECT c.encrypted_value FROM allternit_vault_credentials c \
             JOIN allternit_vaults v ON v.id = c.vault_id \
             WHERE v.organization_id = ?1 AND c.provider = ?2 AND c.revoked_at IS NULL \
               AND (c.expires_at IS NULL OR c.expires_at > CURRENT_TIMESTAMP) \
             ORDER BY c.updated_at DESC LIMIT 1",
            params![reference.org_id, reference.name],
            |row| row.get(0),
        )
        .optional()
        .map_err(|e| e.to_string())?;
    Ok(sealed
        .map(|value| crate::token_crypto::open(&value))
        .filter(|value| !value.is_empty()))
}

pub fn router() -> Router<Arc<AppState>> {
    Router::new()
        .merge(vault_items::router())
        .route("/vault/credentials", post(put_legacy_credential))
        .route("/vault/credentials/:id", delete(revoke_legacy_credential))
        .route("/beta/vaults", post(create_vault).get(list_vaults))
        .route("/vaults", post(create_vault).get(list_vaults))
        .route(
            "/vaults/:id",
            get(get_vault).patch(update_vault).delete(delete_vault),
        )
        .route(
            "/beta/vaults/:id",
            get(get_vault).patch(update_vault).delete(delete_vault),
        )
        .route(
            "/beta/vaults/:id/credentials",
            post(put_vault_credential).get(list_vault_credentials),
        )
        .route(
            "/beta/vaults/:id/credentials/password",
            post(put_vault_password_credential),
        )
        .route(
            "/beta/vaults/:id/credentials/match",
            get(match_vault_credentials_by_origin),
        )
        .route(
            "/beta/vaults/:id/credentials/:credential_id",
            delete(delete_vault_credential),
        )
        .route(
            "/beta/vaults/:id/credentials/:credential_id/fill",
            post(fill_vault_password_credential),
        )
        .route(
            "/beta/vaults/:id/credentials/:credential_id/use",
            post(record_credential_use),
        )
        .route(
            "/beta/vaults/:id/credentials/:credential_id/uses",
            get(list_credential_uses),
        )
}

type ApiError = (StatusCode, Json<Value>);
fn err(status: StatusCode, code: &str, message: impl Into<String>) -> ApiError {
    (
        status,
        Json(json!({"error": code, "message": message.into()})),
    )
}
fn internal(error: impl std::fmt::Display) -> ApiError {
    err(
        StatusCode::INTERNAL_SERVER_ERROR,
        "vault_error",
        error.to_string(),
    )
}

fn emit_audit_event(
    conn: &rusqlite::Connection,
    org_id: &str,
    actor_id: &str,
    action: &str,
    resource_id: &str,
    metadata: Option<Value>,
) -> rusqlite::Result<()> {
    let id = uuid::Uuid::new_v4().to_string();
    conn.execute(
        "INSERT INTO audit_events (id, organization_id, actor_id, action, resource_type, resource_id, metadata) VALUES (?1, ?2, ?3, ?4, 'vault_credential', ?5, ?6)",
        params![
            id,
            org_id,
            actor_id,
            action,
            resource_id,
            metadata.map(|m| m.to_string()),
        ],
    )?;
    Ok(())
}

pub(crate) fn authorize(
    credential: Option<&CredentialContext>,
    method: Method,
    path: &str,
) -> Result<(), ApiError> {
    if credential.is_some_and(|ctx| !ctx.allows_request(&method, path)) {
        return Err(err(
            StatusCode::FORBIDDEN,
            "insufficient_scope",
            "Credential does not grant the required vault scope.",
        ));
    }
    Ok(())
}

pub(crate) fn organization(user: &AuthUser) -> Result<String, ApiError> {
    user.organization_id.clone().ok_or_else(|| {
        err(
            StatusCode::FORBIDDEN,
            "organization_required",
            "An active organization is required.",
        )
    })
}

fn vault_json(row: &rusqlite::Row<'_>) -> rusqlite::Result<Value> {
    Ok(
        json!({"id": row.get::<_, String>(0)?, "name": row.get::<_, String>(1)?, "description": row.get::<_, Option<String>>(2)?, "created_by": row.get::<_, String>(3)?, "created_at": row.get::<_, String>(4)?, "updated_at": row.get::<_, String>(5)?}),
    )
}

#[derive(Deserialize)]
struct CreateVault {
    name: String,
    description: Option<String>,
}
async fn create_vault(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    credential: Option<Extension<CredentialContext>>,
    Json(body): Json<CreateVault>,
) -> Response {
    if let Err(e) = authorize(
        credential.as_ref().map(|e| &e.0),
        Method::POST,
        "/api/v1/beta/vaults",
    ) {
        return e.into_response();
    }
    if body.name.trim().is_empty() || body.name.len() > 128 {
        return err(
            StatusCode::BAD_REQUEST,
            "invalid_name",
            "Name must be 1-128 characters.",
        )
        .into_response();
    }
    let org = match organization(&user) {
        Ok(org) => org,
        Err(e) => return e.into_response(),
    };
    let result = tokio::task::spawn_blocking(move || {
        let conn = state.db.connect().map_err(internal)?;
        let id = uuid::Uuid::new_v4().to_string();
        conn.execute("INSERT INTO allternit_vaults (id, organization_id, created_by, name, description) VALUES (?1, ?2, ?3, ?4, ?5)", params![id, org, user.user_id, body.name.trim(), body.description]).map_err(internal)?;
        Ok::<_, ApiError>(json!({"id": id, "name": body.name.trim(), "description": body.description}))
    }).await;
    match result {
        Ok(Ok(v)) => (StatusCode::CREATED, Json(v)).into_response(),
        Ok(Err(e)) => e.into_response(),
        Err(e) => internal(e).into_response(),
    }
}

async fn list_vaults(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    credential: Option<Extension<CredentialContext>>,
) -> Response {
    if let Err(e) = authorize(
        credential.as_ref().map(|e| &e.0),
        Method::GET,
        "/api/v1/beta/vaults",
    ) {
        return e.into_response();
    }
    let org = match organization(&user) {
        Ok(org) => org,
        Err(e) => return e.into_response(),
    };
    let result = tokio::task::spawn_blocking(move || -> Result<Vec<Value>, ApiError> {
        let conn = state.db.connect().map_err(internal)?;
        let mut stmt = conn.prepare("SELECT id, name, description, created_by, created_at, updated_at FROM allternit_vaults WHERE organization_id = ?1 ORDER BY created_at DESC").map_err(internal)?;
        let rows = stmt
            .query_map([org], vault_json)
            .map_err(internal)?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(internal)?;
        Ok(rows)
    }).await;
    match result {
        Ok(Ok(v)) => Json(json!({"vaults": v})).into_response(),
        Ok(Err(e)) => e.into_response(),
        Err(e) => internal(e).into_response(),
    }
}

pub(crate) fn find_vault(conn: &rusqlite::Connection, id: &str, org: &str) -> Result<Value, ApiError> {
    conn.query_row("SELECT id, name, description, created_by, created_at, updated_at FROM allternit_vaults WHERE id = ?1 AND organization_id = ?2", params![id, org], vault_json).optional().map_err(internal)?.ok_or_else(|| err(StatusCode::NOT_FOUND, "vault_not_found", "No such vault."))
}

async fn get_vault(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    credential: Option<Extension<CredentialContext>>,
    Path(id): Path<String>,
) -> Response {
    if let Err(e) = authorize(
        credential.as_ref().map(|e| &e.0),
        Method::GET,
        &format!("/api/v1/beta/vaults/{id}"),
    ) {
        return e.into_response();
    }
    let org = match organization(&user) {
        Ok(org) => org,
        Err(e) => return e.into_response(),
    };
    match tokio::task::spawn_blocking(move || {
        find_vault(&state.db.connect().map_err(internal)?, &id, &org)
    })
    .await
    {
        Ok(Ok(v)) => Json(v).into_response(),
        Ok(Err(e)) => e.into_response(),
        Err(e) => internal(e).into_response(),
    }
}

#[derive(Deserialize)]
struct UpdateVault {
    name: Option<String>,
    description: Option<String>,
}

async fn update_vault(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    credential: Option<Extension<CredentialContext>>,
    Path(id): Path<String>,
    Json(body): Json<UpdateVault>,
) -> Response {
    if let Err(e) = authorize(
        credential.as_ref().map(|e| &e.0),
        Method::PATCH,
        &format!("/api/v1/beta/vaults/{id}"),
    ) {
        return e.into_response();
    }
    if let Some(name) = &body.name {
        if name.trim().is_empty() || name.len() > 128 {
            return err(
                StatusCode::BAD_REQUEST,
                "invalid_name",
                "Name must be 1-128 characters.",
            )
            .into_response();
        }
    }
    if body.name.is_none() && body.description.is_none() {
        return err(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            "Provide name and/or description to update.",
        )
        .into_response();
    }
    let org = match organization(&user) {
        Ok(org) => org,
        Err(e) => return e.into_response(),
    };
    let result = tokio::task::spawn_blocking(move || {
        let conn = state.db.connect().map_err(internal)?;
        // 404 semantics match get/delete: the vault must belong to the caller's org.
        find_vault(&conn, &id, &org)?;
        if let Some(name) = &body.name {
            conn.execute(
                "UPDATE allternit_vaults SET name = ?2, updated_at = CURRENT_TIMESTAMP WHERE id = ?1",
                params![id, name.trim()],
            )
            .map_err(internal)?;
        }
        if let Some(description) = &body.description {
            conn.execute(
                "UPDATE allternit_vaults SET description = ?2, updated_at = CURRENT_TIMESTAMP WHERE id = ?1",
                params![id, description],
            )
            .map_err(internal)?;
        }
        find_vault(&conn, &id, &org)
    })
    .await;
    match result {
        Ok(Ok(v)) => Json(v).into_response(),
        Ok(Err(e)) => e.into_response(),
        Err(e) => internal(e).into_response(),
    }
}

async fn delete_vault(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    credential: Option<Extension<CredentialContext>>,
    Path(id): Path<String>,
) -> Response {
    if let Err(e) = authorize(
        credential.as_ref().map(|e| &e.0),
        Method::DELETE,
        &format!("/api/v1/beta/vaults/{id}"),
    ) {
        return e.into_response();
    }
    let org = match organization(&user) {
        Ok(org) => org,
        Err(e) => return e.into_response(),
    };
    let result = tokio::task::spawn_blocking(move || {
        state
            .db
            .connect()
            .map_err(internal)?
            .execute(
                "DELETE FROM allternit_vaults WHERE id = ?1 AND organization_id = ?2",
                params![id, org],
            )
            .map_err(internal)
    })
    .await;
    match result {
        Ok(Ok(0)) => {
            err(StatusCode::NOT_FOUND, "vault_not_found", "No such vault.").into_response()
        }
        Ok(Ok(_)) => StatusCode::NO_CONTENT.into_response(),
        Ok(Err(e)) => e.into_response(),
        Err(e) => internal(e).into_response(),
    }
}

#[derive(Deserialize)]
struct PutCredential {
    provider: String,
    agent_id: Option<String>,
    session_id: Option<String>,
    oauth_value: String,
    expires_at: Option<String>,
}
fn valid_credential(body: &PutCredential) -> bool {
    !body.provider.trim().is_empty() && !body.oauth_value.is_empty()
}

#[derive(Deserialize)]
struct PutPasswordCredential {
    provider: String,
    username: String,
    password: String,
    origin_pattern: Option<String>,
    sites: Option<Vec<PasswordCredentialSite>>,
    expires_at: Option<String>,
}

#[derive(Deserialize)]
struct PasswordCredentialSite {
    origin: String,
    path_pattern: Option<String>,
}

#[derive(Deserialize)]
struct CredentialUseRequest {
    actor: String,
    context: Option<String>,
    origin: Option<String>,
}

fn valid_password_credential(body: &PutPasswordCredential) -> bool {
    !body.provider.trim().is_empty()
        && !body.username.trim().is_empty()
        && !body.password.is_empty()
}

fn normalize_origin(origin: &str) -> String {
    origin.trim().to_lowercase().trim_start_matches("https://").trim_start_matches("http://").split('/').next().unwrap_or(origin).to_string()
}

fn credential_json(row: &rusqlite::Row<'_>) -> rusqlite::Result<Value> {
    Ok(json!({
        "id": row.get::<_, String>(0)?,
        "credential_type": row.get::<_, String>(1)?,
        "provider": row.get::<_, String>(2)?,
        "username": row.get::<_, Option<String>>(3)?,
        "origin_pattern": row.get::<_, Option<String>>(4)?,
        "agent_id": row.get::<_, Option<String>>(5)?,
        "session_id": row.get::<_, Option<String>>(6)?,
        "expires_at": row.get::<_, Option<String>>(7)?,
        "last_used_at": row.get::<_, Option<String>>(8)?,
        "use_count": row.get::<_, i64>(9)?,
        "created_at": row.get::<_, String>(10)?,
        "updated_at": row.get::<_, String>(11)?,
    }))
}

/// Returns true if `origin` is in the credential's allowed set.
/// A credential with no origin restrictions is treated as globally usable
/// (matching existing behavior for OAuth-style entries).
fn origin_allowed(
    conn: &rusqlite::Connection,
    credential_id: &str,
    origin: &str,
) -> rusqlite::Result<bool> {
    let normalized = normalize_origin(origin);
    if normalized.is_empty() {
        return Ok(true);
    }
    let pattern: Option<String> = conn
        .query_row(
            "SELECT origin_pattern FROM allternit_vault_credentials WHERE id = ?1",
            params![credential_id],
            |row| row.get::<_, Option<String>>(0),
        )
        .optional()?
        .flatten();
    if pattern.as_ref().is_some_and(|p| normalize_origin(p) == normalized) {
        return Ok(true);
    }
    let count: i64 = conn.query_row(
        "SELECT COUNT(*) FROM vault_credential_sites WHERE credential_id = ?1 AND origin = ?2",
        params![credential_id, normalized],
        |row| row.get(0),
    )?;
    if count > 0 {
        return Ok(true);
    }
    // Unrestricted credential: no pattern and no sites.
    let site_count: i64 = conn.query_row(
        "SELECT COUNT(*) FROM vault_credential_sites WHERE credential_id = ?1",
        params![credential_id],
        |row| row.get(0),
    )?;
    Ok(pattern.is_none() && site_count == 0)
}

fn log_credential_use(
    conn: &rusqlite::Connection,
    org_id: &str,
    user_id: &str,
    credential_id: &str,
    action: &str,
    origin: Option<&str>,
    actor: Option<&str>,
    context: Option<&str>,
) -> rusqlite::Result<()> {
    let id = uuid::Uuid::new_v4().to_string();
    conn.execute(
        "INSERT INTO vault_credential_use_log (id, credential_id, organization_id, user_id, action, origin, actor, context) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        params![
            id,
            credential_id,
            org_id,
            user_id,
            action,
            origin.map(normalize_origin),
            actor,
            context,
        ],
    )?;
    Ok(())
}

async fn put_vault_credential(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    credential: Option<Extension<CredentialContext>>,
    Path(id): Path<String>,
    Json(body): Json<PutCredential>,
) -> Response {
    if let Err(e) = authorize(
        credential.as_ref().map(|e| &e.0),
        Method::POST,
        &format!("/api/v1/beta/vaults/{id}/credentials"),
    ) {
        return e.into_response();
    }
    if !valid_credential(&body) {
        return err(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            "provider and oauth_value are required.",
        )
        .into_response();
    }
    let org = match organization(&user) {
        Ok(org) => org,
        Err(e) => return e.into_response(),
    };
    let result = tokio::task::spawn_blocking(move || {
        let conn = state.db.connect().map_err(internal)?; find_vault(&conn, &id, &org)?;
        let credential_id = uuid::Uuid::new_v4().to_string();
        conn.execute("INSERT INTO allternit_vault_credentials (id, vault_id, user_id, organization_id, provider, agent_id, session_id, encrypted_value, expires_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9) ON CONFLICT(vault_id, provider, IFNULL(agent_id, ''), IFNULL(session_id, '')) WHERE vault_id IS NOT NULL DO UPDATE SET user_id = excluded.user_id, encrypted_value = excluded.encrypted_value, expires_at = excluded.expires_at, revoked_at = NULL, updated_at = CURRENT_TIMESTAMP", params![credential_id, id, user.user_id, org, body.provider.trim(), body.agent_id, body.session_id, crate::token_crypto::seal(&body.oauth_value), body.expires_at]).map_err(internal)?;
        let stored_id: String = conn.query_row("SELECT id FROM allternit_vault_credentials WHERE vault_id = ?1 AND provider = ?2 AND agent_id IS ?3 AND session_id IS ?4", params![id, body.provider.trim(), body.agent_id, body.session_id], |row| row.get(0)).map_err(internal)?;
        Ok::<_, ApiError>(json!({"id": stored_id, "vault_id": id, "provider": body.provider, "agent_id": body.agent_id, "session_id": body.session_id, "expires_at": body.expires_at}))
    }).await;
    match result {
        Ok(Ok(v)) => (StatusCode::CREATED, Json(v)).into_response(),
        Ok(Err(e)) => e.into_response(),
        Err(e) => internal(e).into_response(),
    }
}

async fn list_vault_credentials(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    credential: Option<Extension<CredentialContext>>,
    Path(id): Path<String>,
) -> Response {
    if let Err(e) = authorize(
        credential.as_ref().map(|e| &e.0),
        Method::GET,
        &format!("/api/v1/beta/vaults/{id}/credentials"),
    ) {
        return e.into_response();
    }
    let org = match organization(&user) {
        Ok(org) => org,
        Err(e) => return e.into_response(),
    };
    let result = tokio::task::spawn_blocking(move || -> Result<Vec<Value>, ApiError> {
        let conn = state.db.connect().map_err(internal)?; find_vault(&conn, &id, &org)?;
        let mut stmt = conn.prepare("SELECT id, credential_type, provider, username, origin_pattern, agent_id, session_id, expires_at, last_used_at, use_count, created_at, updated_at FROM allternit_vault_credentials WHERE vault_id = ?1 AND revoked_at IS NULL ORDER BY created_at DESC").map_err(internal)?;
        let rows = stmt
            .query_map([id], credential_json)
            .map_err(internal)?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(internal)?;
        Ok(rows)
    }).await;
    match result {
        Ok(Ok(v)) => Json(json!({"credentials": v})).into_response(),
        Ok(Err(e)) => e.into_response(),
        Err(e) => internal(e).into_response(),
    }
}

async fn delete_vault_credential(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    credential: Option<Extension<CredentialContext>>,
    Path((id, credential_id)): Path<(String, String)>,
) -> Response {
    if let Err(e) = authorize(
        credential.as_ref().map(|e| &e.0),
        Method::DELETE,
        &format!("/api/v1/beta/vaults/{id}/credentials/{credential_id}"),
    ) {
        return e.into_response();
    }
    let org = match organization(&user) {
        Ok(org) => org,
        Err(e) => return e.into_response(),
    };
    let result = tokio::task::spawn_blocking(move || {
        let conn = state.db.connect().map_err(internal)?; find_vault(&conn, &id, &org)?;
        conn.execute("UPDATE allternit_vault_credentials SET revoked_at = CURRENT_TIMESTAMP, updated_at = CURRENT_TIMESTAMP WHERE id = ?1 AND vault_id = ?2 AND revoked_at IS NULL", params![credential_id, id]).map_err(internal)
    }).await;
    match result {
        Ok(Ok(0)) => err(
            StatusCode::NOT_FOUND,
            "credential_not_found",
            "No such credential.",
        )
        .into_response(),
        Ok(Ok(_)) => StatusCode::NO_CONTENT.into_response(),
        Ok(Err(e)) => e.into_response(),
        Err(e) => internal(e).into_response(),
    }
}

async fn put_vault_password_credential(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    credential: Option<Extension<CredentialContext>>,
    Path(id): Path<String>,
    Json(body): Json<PutPasswordCredential>,
) -> Response {
    if let Err(e) = authorize(
        credential.as_ref().map(|e| &e.0),
        Method::POST,
        &format!("/api/v1/beta/vaults/{id}/credentials/password"),
    ) {
        return e.into_response();
    }
    if !valid_password_credential(&body) {
        return err(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            "provider, username, and password are required.",
        )
        .into_response();
    }
    let org = match organization(&user) {
        Ok(org) => org,
        Err(e) => return e.into_response(),
    };
    let result = tokio::task::spawn_blocking(move || {
        let conn = state.db.connect().map_err(internal)?;
        find_vault(&conn, &id, &org)?;
        let tx = conn.unchecked_transaction().map_err(internal)?;
        let credential_id = uuid::Uuid::new_v4().to_string();
        let origin_pattern = body
            .origin_pattern
            .as_deref()
            .or_else(|| body.sites.as_ref().and_then(|s| s.first()).map(|s| s.origin.as_str()))
            .map(normalize_origin);
        tx.execute(
            "INSERT INTO allternit_vault_credentials (id, vault_id, user_id, organization_id, credential_type, provider, username, origin_pattern, encrypted_value, expires_at) VALUES (?1, ?2, ?3, ?4, 'password', ?5, ?6, ?7, ?8, ?9) ON CONFLICT(vault_id, provider, IFNULL(agent_id, ''), IFNULL(session_id, '')) WHERE vault_id IS NOT NULL DO UPDATE SET user_id = excluded.user_id, username = excluded.username, origin_pattern = excluded.origin_pattern, encrypted_value = excluded.encrypted_value, expires_at = excluded.expires_at, revoked_at = NULL, updated_at = CURRENT_TIMESTAMP",
            params![
                credential_id,
                id,
                user.user_id,
                org,
                body.provider.trim(),
                body.username.trim(),
                origin_pattern,
                crate::token_crypto::seal(&body.password),
                body.expires_at,
            ],
        ).map_err(internal)?;
        tx.execute("DELETE FROM vault_credential_sites WHERE credential_id = ?1", params![credential_id]).map_err(internal)?;
        if let Some(sites) = &body.sites {
            for site in sites {
                tx.execute(
                    "INSERT INTO vault_credential_sites (id, credential_id, origin, path_pattern) VALUES (?1, ?2, ?3, ?4)",
                    params![
                        uuid::Uuid::new_v4().to_string(),
                        credential_id,
                        normalize_origin(&site.origin),
                        site.path_pattern.as_deref(),
                    ],
                ).map_err(internal)?;
            }
        }
        tx.commit().map_err(internal)?;
        emit_audit_event(
            &conn,
            &org,
            &user.user_id,
            "vault.credential.created",
            &credential_id,
            Some(json!({"credential_type": "password", "provider": body.provider.trim(), "origin_pattern": origin_pattern})),
        ).map_err(internal)?;
        let stored_id: String = conn.query_row("SELECT id FROM allternit_vault_credentials WHERE id = ?1", params![credential_id], |row| row.get(0)).map_err(internal)?;
        Ok::<_, ApiError>(json!({"id": stored_id, "vault_id": id, "credential_type": "password", "provider": body.provider, "username": body.username, "origin_pattern": origin_pattern}))
    }).await;
    match result {
        Ok(Ok(v)) => (StatusCode::CREATED, Json(v)).into_response(),
        Ok(Err(e)) => e.into_response(),
        Err(e) => internal(e).into_response(),
    }
}

async fn match_vault_credentials_by_origin(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    credential: Option<Extension<CredentialContext>>,
    Path(id): Path<String>,
    Query(params): Query<std::collections::HashMap<String, String>>,
) -> Response {
    if let Err(e) = authorize(
        credential.as_ref().map(|e| &e.0),
        Method::GET,
        &format!("/api/v1/beta/vaults/{id}/credentials/match"),
    ) {
        return e.into_response();
    }
    let origin = match params.get("origin").filter(|s| !s.is_empty()) {
        Some(o) => normalize_origin(o),
        None => {
            return err(StatusCode::BAD_REQUEST, "invalid_request", "origin query parameter is required.").into_response();
        }
    };
    let org = match organization(&user) {
        Ok(org) => org,
        Err(e) => return e.into_response(),
    };
    let origin_clone = origin.clone();
    let result = tokio::task::spawn_blocking(move || -> Result<Vec<Value>, ApiError> {
        let conn = state.db.connect().map_err(internal)?;
        find_vault(&conn, &id, &org)?;
        let mut stmt = conn.prepare(
            "SELECT c.id, c.credential_type, c.provider, c.username, c.origin_pattern, c.agent_id, c.session_id, c.expires_at, c.last_used_at, c.use_count, c.created_at, c.updated_at \
             FROM allternit_vault_credentials c \
             LEFT JOIN vault_credential_sites s ON s.credential_id = c.id \
             WHERE c.vault_id = ?1 AND c.credential_type = 'password' AND c.revoked_at IS NULL \
             AND (c.origin_pattern = ?2 OR s.origin = ?2) \
             GROUP BY c.id \
             ORDER BY c.use_count DESC, c.last_used_at DESC"
        ).map_err(internal)?;
        let rows = stmt
            .query_map(params![id, origin_clone], credential_json)
            .map_err(internal)?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(internal)?;
        Ok(rows)
    }).await;
    match result {
        Ok(Ok(v)) => Json(json!({"credentials": v, "origin": origin})).into_response(),
        Ok(Err(e)) => e.into_response(),
        Err(e) => internal(e).into_response(),
    }
}

async fn fill_vault_password_credential(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    credential: Option<Extension<CredentialContext>>,
    Path((id, credential_id)): Path<(String, String)>,
    Json(body): Json<CredentialUseRequest>,
) -> Response {
    if let Err(e) = authorize(
        credential.as_ref().map(|e| &e.0),
        Method::POST,
        &format!("/api/v1/beta/vaults/{id}/credentials/{credential_id}/fill"),
    ) {
        return e.into_response();
    }
    let org = match organization(&user) {
        Ok(org) => org,
        Err(e) => return e.into_response(),
    };
    let actor = body.actor.clone();
    let context = body.context.clone();
    let origin = body.origin.clone();
    let user_id = user.user_id.clone();
    let credential_id_clone = credential_id.clone();
    let result = tokio::task::spawn_blocking(move || {
        let conn = state.db.connect().map_err(internal)?;
        find_vault(&conn, &id, &org)?;
        let (username, encrypted): (Option<String>, String) = conn.query_row(
            "SELECT username, encrypted_value FROM allternit_vault_credentials WHERE id = ?1 AND vault_id = ?2 AND credential_type = 'password' AND revoked_at IS NULL",
            params![credential_id_clone, id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        ).map_err(internal)?;
        if let Some(ref o) = origin {
            if !origin_allowed(&conn, &credential_id_clone, o).map_err(internal)? {
                return Err(err(StatusCode::FORBIDDEN, "origin_not_allowed", "Credential is not scoped for the requested origin."));
            }
        }
        let password = crate::token_crypto::open(&encrypted);
        if password.is_empty() {
            return Err(err(StatusCode::INTERNAL_SERVER_ERROR, "vault_error", "Failed to decrypt credential."));
        }
        conn.execute(
            "UPDATE allternit_vault_credentials SET use_count = use_count + 1, last_used_at = CURRENT_TIMESTAMP, updated_at = CURRENT_TIMESTAMP WHERE id = ?1",
            params![credential_id_clone],
        ).map_err(internal)?;
        emit_audit_event(
            &conn,
            &org,
            &user_id,
            "vault.credential.filled",
            &credential_id_clone,
            Some(json!({"actor": actor, "context": context, "origin": origin})),
        ).map_err(internal)?;
        log_credential_use(
            &conn,
            &org,
            &user_id,
            &credential_id_clone,
            "fill",
            origin.as_deref(),
            Some(&actor),
            context.as_deref(),
        ).map_err(internal)?;
        Ok::<_, ApiError>(json!({"credential_id": credential_id_clone, "username": username, "password": password}))
    }).await;
    match result {
        Ok(Ok(v)) => Json(v).into_response(),
        Ok(Err(e)) => e.into_response(),
        Err(e) => internal(e).into_response(),
    }
}

async fn record_credential_use(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    credential: Option<Extension<CredentialContext>>,
    Path((id, credential_id)): Path<(String, String)>,
    Json(body): Json<CredentialUseRequest>,
) -> Response {
    if let Err(e) = authorize(
        credential.as_ref().map(|e| &e.0),
        Method::POST,
        &format!("/api/v1/beta/vaults/{id}/credentials/{credential_id}/use"),
    ) {
        return e.into_response();
    }
    let org = match organization(&user) {
        Ok(org) => org,
        Err(e) => return e.into_response(),
    };
    let credential_id_clone = credential_id.clone();
    let actor = body.actor.clone();
    let actor_clone = actor.clone();
    let context = body.context.clone();
    let origin = body.origin.clone();
    let user_id = user.user_id.clone();
    let result = tokio::task::spawn_blocking(move || {
        let conn = state.db.connect().map_err(internal)?;
        find_vault(&conn, &id, &org)?;
        let affected = conn.execute(
            "UPDATE allternit_vault_credentials SET use_count = use_count + 1, last_used_at = CURRENT_TIMESTAMP, updated_at = CURRENT_TIMESTAMP WHERE id = ?1 AND vault_id = ?2 AND revoked_at IS NULL",
            params![credential_id_clone, id],
        ).map_err(internal)?;
        if affected > 0 {
            emit_audit_event(
                &conn,
                &org,
                &user_id,
                "vault.credential.used",
                &credential_id_clone,
                Some(json!({"actor": actor_clone, "context": context, "origin": origin})),
            ).map_err(internal)?;
            log_credential_use(
                &conn,
                &org,
                &user_id,
                &credential_id_clone,
                "use",
                origin.as_deref(),
                Some(&actor_clone),
                context.as_deref(),
            ).map_err(internal)?;
        }
        Ok::<_, ApiError>(affected)
    }).await;
    match result {
        Ok(Ok(0)) => err(StatusCode::NOT_FOUND, "credential_not_found", "No such credential.").into_response(),
        Ok(Ok(_)) => Json(json!({"credential_id": credential_id, "actor": actor, "recorded_at": chrono::Utc::now().to_rfc3339()})).into_response(),
        Ok(Err(e)) => e.into_response(),
        Err(e) => internal(e).into_response(),
    }
}

async fn list_credential_uses(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    credential: Option<Extension<CredentialContext>>,
    Path((id, credential_id)): Path<(String, String)>,
) -> Response {
    if let Err(e) = authorize(
        credential.as_ref().map(|e| &e.0),
        Method::GET,
        &format!("/api/v1/beta/vaults/{id}/credentials/{credential_id}/uses"),
    ) {
        return e.into_response();
    }
    let org = match organization(&user) {
        Ok(org) => org,
        Err(e) => return e.into_response(),
    };
    let credential_id_clone = credential_id.clone();
    let result = tokio::task::spawn_blocking(move || -> Result<Vec<Value>, ApiError> {
        let conn = state.db.connect().map_err(internal)?;
        find_vault(&conn, &id, &org)?;
        let mut stmt = conn
            .prepare(
                "SELECT id, action, origin, actor, context, created_at FROM vault_credential_use_log WHERE credential_id = ?1 ORDER BY created_at DESC LIMIT 250",
            )
            .map_err(internal)?;
        let rows = stmt
            .query_map(params![credential_id_clone], |row| {
                Ok(json!({
                    "id": row.get::<_, String>(0)?,
                    "action": row.get::<_, String>(1)?,
                    "origin": row.get::<_, Option<String>>(2)?,
                    "actor": row.get::<_, Option<String>>(3)?,
                    "context": row.get::<_, Option<String>>(4)?,
                    "created_at": row.get::<_, String>(5)?,
                }))
            })
            .map_err(internal)?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(internal)?;
        Ok(rows)
    })
    .await;
    match result {
        Ok(Ok(v)) => Json(json!({"uses": v})).into_response(),
        Ok(Err(e)) => e.into_response(),
        Err(e) => internal(e).into_response(),
    }
}

async fn put_legacy_credential(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    credential: Option<Extension<CredentialContext>>,
    Json(body): Json<PutCredential>,
) -> Response {
    if let Err(e) = authorize(
        credential.as_ref().map(|e| &e.0),
        Method::POST,
        "/api/v1/vault/credentials",
    ) {
        return e.into_response();
    }
    if !valid_credential(&body) || (body.agent_id.is_none() && body.session_id.is_none()) {
        return err(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            "provider, oauth_value, and an agent_id or session_id are required.",
        )
        .into_response();
    }
    let result = tokio::task::spawn_blocking(move || {
        let id = AllternitVault::new(state.db.clone()).put(&user, &body.provider, body.agent_id.as_deref(), body.session_id.as_deref(), &body.oauth_value, body.expires_at.as_deref())?;
        Ok::<_, rusqlite::Error>(json!({"id": id, "provider": body.provider, "agent_id": body.agent_id, "session_id": body.session_id, "expires_at": body.expires_at}))
    }).await;
    match result {
        Ok(Ok(value)) => (StatusCode::CREATED, Json(value)).into_response(),
        Ok(Err(e)) => internal(e).into_response(),
        Err(e) => internal(e).into_response(),
    }
}

async fn revoke_legacy_credential(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    credential: Option<Extension<CredentialContext>>,
    Path(id): Path<String>,
) -> Response {
    if let Err(e) = authorize(
        credential.as_ref().map(|e| &e.0),
        Method::DELETE,
        &format!("/api/v1/vault/credentials/{id}"),
    ) {
        return e.into_response();
    }
    match tokio::task::spawn_blocking(move || {
        AllternitVault::new(state.db.clone()).revoke(&user.user_id, &id)
    })
    .await
    {
        Ok(Ok(true)) => StatusCode::NO_CONTENT.into_response(),
        Ok(Ok(false)) => err(
            StatusCode::NOT_FOUND,
            "credential_not_found",
            "No such credential.",
        )
        .into_response(),
        Ok(Err(e)) => internal(e).into_response(),
        Err(e) => internal(e).into_response(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn auth_user(org_id: &str, user_id: &str) -> AuthUser {
        AuthUser {
            user_id: user_id.to_string(),
            email: Some(format!("{}@test.local", user_id)),
            name: None,
            avatar_url: None,
            tenant_id: None,
            organization_id: Some(org_id.to_string()),
            organization_role: None,
            organization_slug: None,
        }
    }

    #[tokio::test]
    async fn patch_vault_round_trip_and_404() {
        use tower::ServiceExt;

        let temp = tempfile::tempdir().unwrap();
        let state = crate::test_helpers::app_state(temp.path()).await;
        {
            let conn = state.db.connect().unwrap();
            conn.execute(
                "INSERT INTO organizations (id, name) VALUES ('org-v', 'Vault Org')",
                [],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO users (id, email) VALUES ('user-v', 'user-v@test.local')",
                [],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO allternit_vaults (id, organization_id, created_by, name, description)
                 VALUES ('vault-1', 'org-v', 'user-v', 'Original', 'old description')",
                [],
            )
            .unwrap();
        }
        let app = router().with_state(state);

        // PATCH name + description → 200 with the updated vault.
        let resp = app
            .clone()
            .oneshot(
                axum::http::Request::builder()
                    .method("PATCH")
                    .uri("/vaults/vault-1")
                    .header("content-type", "application/json")
                    .extension(auth_user("org-v", "user-v"))
                    .body(axum::body::Body::from(
                        json!({"name": "Renamed", "description": "new description"}).to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let body = axum::body::to_bytes(resp.into_body(), usize::MAX)
            .await
            .unwrap();
        let body: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(body["name"], json!("Renamed"));
        assert_eq!(body["description"], json!("new description"));
        assert_eq!(body["id"], json!("vault-1"));

        // GET reflects the update.
        let resp = app
            .clone()
            .oneshot(
                axum::http::Request::builder()
                    .method("GET")
                    .uri("/vaults/vault-1")
                    .extension(auth_user("org-v", "user-v"))
                    .body(axum::body::Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let body = axum::body::to_bytes(resp.into_body(), usize::MAX)
            .await
            .unwrap();
        let body: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(body["name"], json!("Renamed"));

        // PATCH on a missing vault → 404 (same as GET/DELETE).
        let resp = app
            .clone()
            .oneshot(
                axum::http::Request::builder()
                    .method("PATCH")
                    .uri("/vaults/nope")
                    .header("content-type", "application/json")
                    .extension(auth_user("org-v", "user-v"))
                    .body(axum::body::Body::from(json!({"name": "X"}).to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::NOT_FOUND);

        // Invalid name → 400.
        let resp = app
            .clone()
            .oneshot(
                axum::http::Request::builder()
                    .method("PATCH")
                    .uri("/vaults/vault-1")
                    .header("content-type", "application/json")
                    .extension(auth_user("org-v", "user-v"))
                    .body(axum::body::Body::from(json!({"name": "  "}).to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::BAD_REQUEST);

        // Empty body → 400.
        let resp = app
            .clone()
            .oneshot(
                axum::http::Request::builder()
                    .method("PATCH")
                    .uri("/vaults/vault-1")
                    .header("content-type", "application/json")
                    .extension(auth_user("org-v", "user-v"))
                    .body(axum::body::Body::from(json!({}).to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
    }

    #[test]
    fn enterprise_vault_paths_require_vault_scopes() {
        let ctx = CredentialContext {
            credential_id: "1".into(),
            kind: "test",
            scopes: vec!["api:write".into()],
        };
        assert!(authorize(Some(&ctx), Method::POST, "/api/v1/beta/vaults").is_err());
    }

    #[test]
    fn origin_allowed_respects_pattern_and_sites() {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        conn.execute(
            "CREATE TABLE allternit_vault_credentials (id TEXT PRIMARY KEY, origin_pattern TEXT)",
            [],
        )
        .unwrap();
        conn.execute(
            "CREATE TABLE vault_credential_sites (credential_id TEXT, origin TEXT)",
            [],
        )
        .unwrap();

        // Credential scoped to a single origin pattern.
        conn.execute(
            "INSERT INTO allternit_vault_credentials (id, origin_pattern) VALUES ('c1', 'example.com')",
            [],
        )
        .unwrap();
        assert!(origin_allowed(&conn, "c1", "https://example.com/login").unwrap());
        assert!(!origin_allowed(&conn, "c1", "https://evil.com").unwrap());

        // Credential scoped via sites table.
        conn.execute(
            "INSERT INTO allternit_vault_credentials (id, origin_pattern) VALUES ('c2', NULL)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO vault_credential_sites (credential_id, origin) VALUES ('c2', 'github.com')",
            [],
        )
        .unwrap();
        assert!(origin_allowed(&conn, "c2", "https://github.com").unwrap());
        assert!(!origin_allowed(&conn, "c2", "https://gitlab.com").unwrap());

        // Unrestricted credential.
        conn.execute(
            "INSERT INTO allternit_vault_credentials (id, origin_pattern) VALUES ('c3', NULL)",
            [],
        )
        .unwrap();
        assert!(origin_allowed(&conn, "c3", "https://anywhere.test").unwrap());
    }
}
