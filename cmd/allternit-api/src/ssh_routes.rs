//! Saved SSH hosts: `/api/v1/ssh-connections/*`.
//!
//! ## Shell IA B1 (2026-12-04)
//!
//! - `POST /ssh-connections` stores the `key_id` it is given (an `ssh_keys`
//!   row of the same user), seals any inline private key or password
//!   (ssh_key_routes.rs [`seal_ssh_secret`]) and lists the host as a computer:
//!   a `computers` row with kind `byo_vps`, provider [`SSH_PROVIDER`] and
//!   `native_id` = the connection id. Deleting the connection deletes that row
//!   (and deleting the computer deletes the connection, computer_routes.rs).
//! - `POST /ssh-connections/:id/connect` dials the host from this runtime,
//!   does the SSH handshake and signs in, within [`CONNECT_TIMEOUT`]. The host
//!   key is pinned on the first successful connect (trust on first use); a
//!   later connect that sees another key does not sign in. The answer is
//!   always HTTP 200 with `status` one of `connected`, `auth_failed`,
//!   `unreachable`, `host_key_changed`, plus `fingerprint` and `message`, on
//!   top of the connection's fields. Key material is never returned.
//!
//!
//! ## Shell IA B1b (2026-12-04, decision O3a)
//!
//! `POST /ssh-connections/:id/connect` takes an optional JSON body
//! `{ "one_time_password": "..." }`. The password is used for this one
//! sign-in only: it is never stored, logged or echoed. If the saved key is
//! refused (or the host has no key), the runtime signs in with the password
//! on the same SSH session, then appends the user's vault public key (the
//! `key_id` row of `ssh_keys`) to `~/.ssh/authorized_keys` on the host
//! ([`authorized_keys_command`]), so later connects use the key. The answer
//! carries `key_installed`. Host key pinning is unchanged. Decision O3b: the
//! Allternit runtime is never installed on the host from here.
//!
//! ## Shell IA hostkey (2026-12-05, DECISIONS "host_key_changed")
//!
//! `POST /ssh-connections/:id/trust-host-key` with `{ "fingerprint": "SHA256:..." }`
//! re-pins a host whose key changed. It only accepts the exact key this
//! runtime saw on the last `host_key_changed` attempt for that connection
//! ([`SeenKeys`], in memory, [`SEEN_KEY_TTL`]): a key the runtime has not
//! seen is never pinned. Then it connects again and answers like `connect`.
//! A different fingerprint, nothing seen, or a pin/address that changed
//! since is HTTP 409 with `seen_fingerprint`, `given_fingerprint` and
//! `trusted_fingerprint`.

use axum::extract::Extension;
use axum::{
    extract::{Path, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use rusqlite::{params, OptionalExtension};
use russh::client;
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};
use tracing::{info, warn};

use crate::auth::AuthUser;
use crate::computer_routes::SSH_PROVIDER;
use crate::ssh_key_routes::{encryption_unavailable_body, open_ssh_secret, seal_ssh_secret};
use crate::AppState;

/// How long a connect may take: TCP, handshake and sign-in together.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(8);

pub fn ssh_router() -> Router<Arc<AppState>> {
    Router::new()
        .route("/ssh", get(ssh_status))
        .route("/ssh-connections", get(list_ssh).post(create_ssh))
        .route(
            "/ssh-connections/:id",
            get(get_ssh).put(update_ssh).delete(delete_ssh),
        )
        .route("/ssh-connections/:id/connect", post(connect_ssh))
        .route("/ssh-connections/:id/trust-host-key", post(trust_host_key))
        .route("/ssh-connections/:id/disconnect", post(disconnect_ssh))
        .route("/ssh-connections/:id/execute", post(execute_ssh))
        .route("/ssh-connections/test", post(test_ssh))
}

fn json_error(status: StatusCode, error: &str, message: impl Into<String>) -> Response {
    (status, Json(json!({ "error": error, "message": message.into() }))).into_response()
}

fn internal_error(context: &str, e: impl std::fmt::Display) -> Response {
    warn!("{context}: {e}");
    json_error(StatusCode::INTERNAL_SERVER_ERROR, "internal_error", "Something went wrong on this runtime.")
}

// ─── Connection rows ─────────────────────────────────────────────────────────

/// Columns for [`connection_from_row`]. Never selects a secret.
fn connection_select() -> String {
    format!(
        "SELECT s.id, s.name, s.host, s.port, s.username, s.auth_type, s.key_id, s.status, \
         s.os, s.architecture, s.docker_installed, s.allternit_installed, s.allternit_version, \
         s.last_connected_at, s.host_key_fingerprint, s.created_at, s.updated_at, \
         (SELECT c.id FROM computers c WHERE c.provider = '{SSH_PROVIDER}' AND c.native_id = s.id \
            AND c.owner_type = 'user' AND c.owner_id = s.user_id AND c.status != 'deleted' LIMIT 1) \
         FROM ssh_connections s"
    )
}

fn connection_from_row(row: &rusqlite::Row) -> rusqlite::Result<Value> {
    Ok(json!({
        "id": row.get::<_, String>(0)?,
        "name": row.get::<_, String>(1)?,
        "host": row.get::<_, String>(2)?,
        "port": row.get::<_, i64>(3)?,
        "username": row.get::<_, String>(4)?,
        "auth_type": row.get::<_, Option<String>>(5)?,
        "key_id": row.get::<_, Option<String>>(6)?,
        "status": row.get::<_, String>(7)?,
        "os": row.get::<_, Option<String>>(8)?,
        "architecture": row.get::<_, Option<String>>(9)?,
        "docker_installed": row.get::<_, Option<i64>>(10)?.unwrap_or(0) != 0,
        "allternit_installed": row.get::<_, Option<i64>>(11)?.unwrap_or(0) != 0,
        "allternit_version": row.get::<_, Option<String>>(12)?,
        "last_connected": row.get::<_, Option<String>>(13)?,
        "host_key_fingerprint": row.get::<_, Option<String>>(14)?,
        "created_at": row.get::<_, Option<String>>(15)?.unwrap_or_default(),
        "updated_at": row.get::<_, Option<String>>(16)?.unwrap_or_default(),
        "computer_id": row.get::<_, Option<String>>(17)?,
    }))
}

fn load_connection(
    conn: &rusqlite::Connection,
    id: &str,
    user_id: &str,
) -> rusqlite::Result<Option<Value>> {
    conn.query_row(
        &format!("{} WHERE s.id = ?1 AND s.user_id = ?2", connection_select()),
        params![id, user_id],
        connection_from_row,
    )
    .optional()
}

/// Delete a saved host and the computer row that lists it. Returns how many
/// connections were deleted (0 when it was not this user's).
pub(crate) fn delete_ssh_host(
    conn: &mut rusqlite::Connection,
    ssh_id: &str,
    user_id: &str,
) -> rusqlite::Result<usize> {
    let tx = conn.transaction()?;
    let deleted = tx.execute(
        "DELETE FROM ssh_connections WHERE id = ?1 AND user_id = ?2",
        params![ssh_id, user_id],
    )?;
    tx.execute(
        "UPDATE computers SET status = 'deleted', updated_at = CURRENT_TIMESTAMP \
         WHERE provider = ?1 AND native_id = ?2 AND owner_type = 'user' AND owner_id = ?3",
        params![SSH_PROVIDER, ssh_id, user_id],
    )?;
    tx.commit()?;
    Ok(deleted)
}

async fn list_ssh(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    _headers: HeaderMap,
) -> impl axum::response::IntoResponse {
    let db = state.db.clone();
    let user_id = user.user_id;
    let rows = tokio::task::spawn_blocking(move || {
        let conn = db.connect()?;
        let mut stmt = conn.prepare(&format!(
            "{} WHERE s.user_id = ?1 ORDER BY s.created_at DESC",
            connection_select()
        ))?;
        let rows: Vec<Value> = stmt
            .query_map([&user_id], connection_from_row)?
            .filter_map(|r| r.ok())
            .collect();
        Ok::<_, rusqlite::Error>(rows)
    })
    .await;
    match rows {
        Ok(Ok(rows)) => (StatusCode::OK, Json(json!(rows))).into_response(),
        _ => (StatusCode::OK, Json(json!([]))).into_response(),
    }
}

// ─── Create ──────────────────────────────────────────────────────────────────

#[derive(Deserialize)]
struct CreateSsh {
    /// Defaults to the host.
    name: Option<String>,
    host: String,
    port: Option<i64>,
    username: String,
    auth_type: Option<String>,
    /// An `ssh_keys` row of this user to sign in with.
    key_id: Option<String>,
    private_key: Option<String>,
    password: Option<String>,
}

fn is_key_auth(auth_type: &str) -> bool {
    matches!(auth_type, "key" | "private_key" | "publickey")
}

/// The stored `auth_type`: `key` or `password`. An unknown or missing value
/// is inferred from whether a key was given.
fn normalize_auth_type(explicit: Option<&str>, has_key: bool) -> &'static str {
    match explicit.map(str::trim) {
        Some("password") => "password",
        Some(t) if is_key_auth(t) => "key",
        _ if has_key => "key",
        _ => "password",
    }
}

enum CreateError {
    Db(rusqlite::Error),
    KeyNotFound,
}

impl From<rusqlite::Error> for CreateError {
    fn from(e: rusqlite::Error) -> Self {
        Self::Db(e)
    }
}

async fn create_ssh(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    _headers: HeaderMap,
    Json(body): Json<CreateSsh>,
) -> impl axum::response::IntoResponse {
    let host = body.host.trim().to_string();
    let username = body.username.trim().to_string();
    if host.is_empty() || username.is_empty() {
        return json_error(StatusCode::BAD_REQUEST, "invalid_host", "A user and a host are required.");
    }
    let port = body.port.unwrap_or(22);
    if !(1..=65535).contains(&port) {
        return json_error(StatusCode::BAD_REQUEST, "invalid_port", "The port must be between 1 and 65535.");
    }
    let name = body
        .name
        .as_deref()
        .map(str::trim)
        .filter(|n| !n.is_empty())
        .unwrap_or(host.as_str())
        .to_string();
    let key_id = body.key_id.map(|k| k.trim().to_string()).filter(|k| !k.is_empty());
    let has_key = key_id.is_some() || body.private_key.as_deref().is_some_and(|k| !k.trim().is_empty());
    let auth_type = normalize_auth_type(body.auth_type.as_deref(), has_key);

    let (sealed_key, sealed_password) = match (
        seal_ssh_secret(body.private_key.as_deref().map(str::trim)),
        seal_ssh_secret(body.password.as_deref()),
    ) {
        (Ok(k), Ok(p)) => (k, p),
        _ => return (StatusCode::SERVICE_UNAVAILABLE, Json(encryption_unavailable_body())).into_response(),
    };

    let db = state.db.clone();
    let user_id = user.user_id;
    let id = uuid::Uuid::new_v4().to_string();
    let computer_id = format!("cmp_{}", uuid::Uuid::new_v4().simple());
    let result = tokio::task::spawn_blocking(move || -> Result<(Option<Value>, bool), CreateError> {
        let mut conn = db.connect()?;
        let tx = conn.transaction()?;
        // The same user@host:port is one saved server: reuse its row (and its
        // pinned host key) instead of a duplicate with no pin.
        let existing: Option<String> = tx
            .query_row(
                "SELECT id FROM ssh_connections WHERE user_id = ?1 AND lower(host) = lower(?2) AND port = ?3 AND username = ?4 ORDER BY (host_key_fingerprint IS NULL) ASC, created_at ASC, id ASC LIMIT 1",
                params![user_id, host, port, username],
                |r| r.get(0),
            )
            .optional()?;
        if let Some(existing_id) = existing {
            // A key from another user's keys is still refused.
            if let Some(key_id) = &key_id {
                let owned: Option<i64> = tx
                    .query_row(
                        "SELECT 1 FROM ssh_keys WHERE id = ?1 AND user_id = ?2",
                        params![key_id, user_id],
                        |r| r.get(0),
                    )
                    .optional()?;
                if owned.is_none() {
                    return Err(CreateError::KeyNotFound);
                }
            }
            // Credentials sent again replace the saved ones as a whole (the
            // row then signs in exactly as a fresh create would); none sent
            // keeps them. Train fix: they used to be merged, so a password
            // sent for a host saved with a key kept `key_id`, and connect
            // (which prefers a saved vault key) silently ignored the password.
            if sealed_key.is_some() || sealed_password.is_some() || key_id.is_some() {
                tx.execute(
                    "UPDATE ssh_connections SET auth_type = ?1, key_id = ?2, \
                     encrypted_private_key = ?3, encrypted_password = ?4, updated_at = CURRENT_TIMESTAMP \
                     WHERE id = ?5 AND user_id = ?6",
                    params![auth_type, key_id, sealed_key, sealed_password, existing_id, user_id],
                )?;
            }
            tx.commit()?;
            return Ok((load_connection(&conn, &existing_id, &user_id)?, true));
        }
        if let Some(key_id) = &key_id {
            let owned: Option<i64> = tx
                .query_row(
                    "SELECT 1 FROM ssh_keys WHERE id = ?1 AND user_id = ?2",
                    params![key_id, user_id],
                    |r| r.get(0),
                )
                .optional()?;
            if owned.is_none() {
                return Err(CreateError::KeyNotFound);
            }
        }
        tx.execute(
            "INSERT INTO ssh_connections (id, user_id, name, host, port, username, auth_type, key_id, encrypted_private_key, encrypted_password, status) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, 'disconnected')",
            params![id, user_id, name, host, port, username, auth_type, key_id, sealed_key, sealed_password],
        )?;
        tx.execute(
            "INSERT INTO computers (id, kind, provider, status, owner_type, owner_id, name, host, native_id, billing_source) \
             VALUES (?1, 'byo_vps', ?2, 'stopped', 'user', ?3, ?4, ?5, ?6, 'free')",
            params![computer_id, SSH_PROVIDER, user_id, name, host, id],
        )?;
        tx.commit()?;
        Ok((load_connection(&conn, &id, &user_id)?, false))
    })
    .await;

    match result {
        Ok(Ok((Some(mut row), reused))) => {
            if let Some(obj) = row.as_object_mut() {
                obj.insert("reused".into(), json!(reused));
            }
            let status = if reused { StatusCode::OK } else { StatusCode::CREATED };
            (status, Json(row)).into_response()
        }
        Ok(Ok((None, _))) => internal_error("ssh connection missing after insert", "no row"),
        Ok(Err(CreateError::KeyNotFound)) => json_error(
            StatusCode::BAD_REQUEST,
            "key_not_found",
            "That key is not in your keys. Pick another key or add it first.",
        ),
        Ok(Err(CreateError::Db(e))) => internal_error("DB error creating ssh connection", e),
        Err(e) => internal_error("ssh create task panicked", e),
    }
}

async fn get_ssh(
    Path(id): Path<String>,
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    _headers: HeaderMap,
) -> impl axum::response::IntoResponse {
    let db = state.db.clone();
    let user_id = user.user_id;
    let row = tokio::task::spawn_blocking(move || -> rusqlite::Result<Option<Value>> {
        load_connection(&db.connect()?, &id, &user_id)
    })
    .await;
    match row {
        Ok(Ok(Some(row))) => (StatusCode::OK, Json(row)).into_response(),
        Ok(Ok(None)) => json_error(StatusCode::NOT_FOUND, "not_found", "Not found"),
        Ok(Err(e)) => internal_error("DB error reading ssh connection", e),
        Err(e) => internal_error("ssh get task panicked", e),
    }
}

#[derive(Deserialize)]
struct UpdateSsh {
    name: Option<String>,
    host: Option<String>,
    port: Option<i64>,
    username: Option<String>,
    auth_type: Option<String>,
}

async fn update_ssh(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    _headers: HeaderMap,
    Path(id): Path<String>,
    Json(body): Json<UpdateSsh>,
) -> impl axum::response::IntoResponse {
    if body.port.is_some_and(|p| !(1..=65535).contains(&p)) {
        return json_error(StatusCode::BAD_REQUEST, "invalid_port", "The port must be between 1 and 65535.");
    }
    let auth_type = body
        .auth_type
        .as_deref()
        .map(|t| normalize_auth_type(Some(t), is_key_auth(t)));
    let db = state.db.clone();
    let user_id = user.user_id;

    let result = tokio::task::spawn_blocking(move || -> rusqlite::Result<Option<Value>> {
        let mut conn = db.connect()?;
        let tx = conn.transaction()?;
        // A pinned host key belongs to the old host/port: a new address
        // starts trust on first use again instead of reporting a changed key.
        let updated = tx.execute(
            "UPDATE ssh_connections SET
                name = COALESCE(?1, name),
                host = COALESCE(?2, host),
                port = COALESCE(?3, port),
                username = COALESCE(?4, username),
                auth_type = COALESCE(?5, auth_type),
                host_key_fingerprint = CASE WHEN (?2 IS NOT NULL AND ?2 != host) OR (?3 IS NOT NULL AND ?3 != port)
                    THEN NULL ELSE host_key_fingerprint END,
                host_key_pinned_at = CASE WHEN (?2 IS NOT NULL AND ?2 != host) OR (?3 IS NOT NULL AND ?3 != port)
                    THEN NULL ELSE host_key_pinned_at END,
                updated_at = CURRENT_TIMESTAMP
             WHERE id = ?6 AND user_id = ?7",
            params![
                body.name.as_deref().map(str::trim),
                body.host.as_deref().map(str::trim),
                body.port,
                body.username.as_deref().map(str::trim),
                auth_type,
                id,
                user_id
            ],
        )?;
        if updated > 0 {
            tx.execute(
                "UPDATE computers SET
                    name = (SELECT name FROM ssh_connections WHERE id = ?2),
                    host = (SELECT host FROM ssh_connections WHERE id = ?2)
                 WHERE provider = ?1 AND native_id = ?2 AND owner_type = 'user' AND owner_id = ?3 AND status != 'deleted'",
                params![SSH_PROVIDER, id, user_id],
            )?;
        }
        tx.commit()?;
        load_connection(&conn, &id, &user_id)
    })
    .await;

    match result {
        Ok(Ok(Some(mut row))) => {
            row["success"] = json!(true);
            Json(row).into_response()
        }
        Ok(Ok(None)) => json_error(StatusCode::NOT_FOUND, "not_found", "Not found"),
        Ok(Err(e)) => internal_error("DB error updating ssh connection", e),
        Err(e) => internal_error("ssh update task panicked", e),
    }
}

async fn delete_ssh(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    _headers: HeaderMap,
    Path(id): Path<String>,
) -> impl axum::response::IntoResponse {
    let db = state.db.clone();
    let user_id = user.user_id;
    let result = tokio::task::spawn_blocking(move || -> rusqlite::Result<usize> {
        let mut conn = db.connect()?;
        delete_ssh_host(&mut conn, &id, &user_id)
    })
    .await;
    match result {
        Ok(Ok(_)) => Json(json!({"success": true})).into_response(),
        Ok(Err(e)) => internal_error("DB error deleting ssh connection", e),
        Err(e) => internal_error("ssh delete task panicked", e),
    }
}

// ─── Host key pinning (trust on first use) ──────────────────────────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PinDecision {
    /// Nothing pinned yet: accept, and pin it once sign-in succeeds.
    TrustOnFirstUse,
    Match,
    Mismatch,
}

fn pin_decision(pinned: Option<&str>, seen: &str) -> PinDecision {
    match pinned.map(str::trim).filter(|p| !p.is_empty()) {
        None => PinDecision::TrustOnFirstUse,
        Some(p) if p == seen => PinDecision::Match,
        Some(_) => PinDecision::Mismatch,
    }
}

/// russh handler that checks the host key against the pin and remembers the
/// key it saw (fingerprint only), so a refused key can be reported.
struct PinningClient {
    pinned: Option<String>,
    seen: Arc<Mutex<Option<String>>>,
}

impl client::Handler for PinningClient {
    type Error = russh::Error;

    async fn check_server_key(
        &mut self,
        server_public_key: &russh::keys::PublicKey,
    ) -> Result<bool, Self::Error> {
        let seen = server_public_key
            .fingerprint(russh::keys::HashAlg::Sha256)
            .to_string();
        let accept = pin_decision(self.pinned.as_deref(), &seen) != PinDecision::Mismatch;
        if let Ok(mut slot) = self.seen.lock() {
            *slot = Some(seen);
        }
        Ok(accept)
    }
}

// ─── Connect outcome ─────────────────────────────────────────────────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AuthMethod {
    Key,
    Password,
}

/// What a connect attempt found. Carries fingerprints and messages only,
/// never key material.
#[derive(Debug, Clone, PartialEq, Eq)]
enum ProbeOutcome {
    Connected { fingerprint: String },
    AuthFailed { fingerprint: Option<String>, username: String, method: AuthMethod },
    Unreachable { message: String },
    HostKeyChanged { expected: String, seen: String },
}

impl ProbeOutcome {
    /// The `status` of the connect response.
    fn status(&self) -> &'static str {
        match self {
            Self::Connected { .. } => "connected",
            Self::AuthFailed { .. } => "auth_failed",
            Self::Unreachable { .. } => "unreachable",
            Self::HostKeyChanged { .. } => "host_key_changed",
        }
    }

    /// The fingerprint to show: the key seen on this attempt.
    fn fingerprint(&self) -> Option<&str> {
        match self {
            Self::Connected { fingerprint } => Some(fingerprint.as_str()).filter(|f| !f.is_empty()),
            Self::AuthFailed { fingerprint, .. } => fingerprint.as_deref(),
            Self::Unreachable { .. } => None,
            Self::HostKeyChanged { seen, .. } => Some(seen.as_str()),
        }
    }

    fn message(&self) -> String {
        match self {
            Self::Connected { .. } => "Connected.".to_string(),
            Self::AuthFailed { username, method: AuthMethod::Key, .. } => format!(
                "The server refused this key for {username}. Its public key needs to be in ~/.ssh/authorized_keys on the host."
            ),
            Self::AuthFailed { username, method: AuthMethod::Password, .. } => {
                format!("The server refused the password for {username}.")
            }
            Self::Unreachable { message } => message.clone(),
            Self::HostKeyChanged { expected, seen } => format!(
                "This host's key changed (saved {expected}, now {seen}), so Allternit did not sign in. If you changed the server's key, check the new one and trust it, or remove the server and add it again."
            ),
        }
    }

    /// `ssh_connections.status` after this attempt. Stays inside the values
    /// older clients decode (connected / disconnected / connecting / error).
    fn connection_status(&self) -> &'static str {
        match self {
            Self::Connected { .. } => "connected",
            _ => "error",
        }
    }

    /// `computers.status` of the host's row after this attempt.
    fn computer_status(&self) -> &'static str {
        match self {
            Self::Connected { .. } => "running",
            Self::Unreachable { .. } => "stopped",
            Self::AuthFailed { .. } | Self::HostKeyChanged { .. } => "error",
        }
    }

    /// The fingerprint to pin: only after a successful sign-in. The store
    /// keeps an existing pin (COALESCE), so this never replaces one.
    fn pin_to_store(&self) -> Option<&str> {
        match self {
            Self::Connected { fingerprint } if !fingerprint.is_empty() => Some(fingerprint.as_str()),
            _ => None,
        }
    }

    /// Body of the connect response, on top of the connection's fields.
    fn apply_to(&self, row: &mut Value) {
        row["status"] = json!(self.status());
        row["success"] = json!(matches!(self, Self::Connected { .. }));
        row["fingerprint"] = json!(self.fingerprint());
        row["message"] = json!(self.message());
        if let Self::HostKeyChanged { expected, .. } = self {
            row["expected_fingerprint"] = json!(expected);
        }
    }
}

/// A failed `client::connect`: a refused pinned key is `host_key_changed`,
/// anything else (refused, no route, DNS, handshake) is `unreachable`.
fn classify_connect_error(
    pinned: Option<&str>,
    seen: Option<&str>,
    error: &str,
    host: &str,
    port: u16,
) -> ProbeOutcome {
    if let (Some(expected), Some(seen)) = (pinned, seen) {
        if pin_decision(Some(expected), seen) == PinDecision::Mismatch {
            return ProbeOutcome::HostKeyChanged {
                expected: expected.trim().to_string(),
                seen: seen.to_string(),
            };
        }
    }
    ProbeOutcome::Unreachable { message: format!("Couldn't reach {host}:{port}: {error}") }
}

// ─── Keys seen on a host_key_changed attempt ─────────────────────────────────

/// How long a key seen on a `host_key_changed` attempt can be trusted.
const SEEN_KEY_TTL: Duration = Duration::from_secs(15 * 60);

/// The key a connect saw when it refused a changed host key, with the pin
/// and address it was checked against. Fingerprints only.
#[derive(Debug, Clone, PartialEq, Eq)]
struct SeenKey {
    expected: String,
    seen: String,
    host: String,
    port: u16,
    at: Instant,
}

/// (user_id, connection id) -> the key seen on the last attempt, when that
/// attempt was `host_key_changed`. Any other outcome clears it. In memory
/// only: after a restart the user connects again before trusting.
#[derive(Default)]
struct SeenKeys(Mutex<HashMap<(String, String), SeenKey>>);

impl SeenKeys {
    fn global() -> &'static SeenKeys {
        static SEEN: OnceLock<SeenKeys> = OnceLock::new();
        SEEN.get_or_init(SeenKeys::default)
    }

    /// Record what a connect to `target` found.
    fn record(&self, user_id: &str, id: &str, target: &SshTarget, outcome: &ProbeOutcome) {
        let Ok(mut map) = self.0.lock() else { return };
        let key = (user_id.to_string(), id.to_string());
        match outcome {
            ProbeOutcome::HostKeyChanged { expected, seen } => {
                map.insert(
                    key,
                    SeenKey {
                        expected: expected.clone(),
                        seen: seen.clone(),
                        host: target.host.clone(),
                        port: target.port,
                        at: Instant::now(),
                    },
                );
            }
            _ => {
                map.remove(&key);
            }
        }
    }

    /// The key seen on the last attempt, if it is recent enough.
    fn get(&self, user_id: &str, id: &str) -> Option<SeenKey> {
        let map = self.0.lock().ok()?;
        map.get(&(user_id.to_string(), id.to_string()))
            .filter(|k| k.at.elapsed() <= SEEN_KEY_TTL)
            .cloned()
    }

    fn forget(&self, user_id: &str, id: &str) {
        if let Ok(mut map) = self.0.lock() {
            map.remove(&(user_id.to_string(), id.to_string()));
        }
    }
}

/// Why a trust request is refused (all HTTP 409).
#[derive(Debug, Clone, PartialEq, Eq)]
enum TrustRefusal {
    /// No recent `host_key_changed` attempt: there is no seen key to trust.
    NothingSeen,
    /// The fingerprint given is not the one this runtime saw.
    Mismatch { seen: String },
}

/// Accept `given` only if it is exactly the key seen on the last attempt.
fn check_trust(seen: Option<&SeenKey>, given: &str) -> Result<SeenKey, TrustRefusal> {
    let Some(seen) = seen else { return Err(TrustRefusal::NothingSeen) };
    if given.trim() != seen.seen || seen.seen.is_empty() {
        return Err(TrustRefusal::Mismatch { seen: seen.seen.clone() });
    }
    Ok(seen.clone())
}

// ─── Credentials ─────────────────────────────────────────────────────────────

/// Decrypted sign-in material. No Debug: it must never reach a log.
enum Credentials {
    Key { pem: String, passphrase: Option<String> },
    Password(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CredentialsError {
    MissingPrivateKey,
    MissingPassword,
}

/// Pick what to sign in with. A key from the user's keys (`key_id`) wins,
/// then the auth type decides between an inline key and a password.
/// `vault_key` is `(private_key, passphrase)` of the `key_id` row.
fn pick_credentials(
    auth_type: &str,
    vault_key: Option<(Option<String>, Option<String>)>,
    inline_key: Option<String>,
    password: Option<String>,
) -> Result<Credentials, CredentialsError> {
    if let Some((pem, passphrase)) = vault_key {
        return pem
            .map(|pem| Credentials::Key { pem, passphrase })
            .ok_or(CredentialsError::MissingPrivateKey);
    }
    if is_key_auth(auth_type) {
        return inline_key
            .map(|pem| Credentials::Key { pem, passphrase: None })
            .ok_or(CredentialsError::MissingPrivateKey);
    }
    match (password, inline_key) {
        (Some(pw), _) => Ok(Credentials::Password(pw)),
        (None, Some(pem)) => Ok(Credentials::Key { pem, passphrase: None }),
        (None, None) => Err(CredentialsError::MissingPassword),
    }
}

/// Ready-to-use signer: the key is parsed before any network traffic.
enum Signer {
    Key(Arc<russh::keys::PrivateKey>),
    Password(String),
}

impl Signer {
    fn method(&self) -> AuthMethod {
        match self {
            Self::Key(_) => AuthMethod::Key,
            Self::Password(_) => AuthMethod::Password,
        }
    }
}

/// A saved host, loaded with its decrypted credentials.
struct SshTarget {
    host: String,
    port: u16,
    username: String,
    key_id: Option<String>,
    pinned: Option<String>,
    /// Tried in order on one SSH session: the saved credential, then the
    /// one-time password when one was given (decision O3a).
    signers: Vec<Signer>,
    /// OpenSSH public key line of the `key_id` row, for authorized_keys.
    vault_public_key: Option<String>,
}

/// The signers to try, in order. With no one-time password: the saved
/// credential only. With one: a saved key first and the password after it;
/// a host with no key signs in with the one-time password instead of a
/// saved password. A key that is set but unusable stays an error.
fn plan_signers(
    saved: Result<Credentials, CredentialsError>,
    has_key_id: bool,
    one_time_password: Option<String>,
) -> Result<Vec<Credentials>, CredentialsError> {
    match (saved, one_time_password) {
        (saved, None) => saved.map(|c| vec![c]),
        (Ok(key @ Credentials::Key { .. }), Some(otp)) => Ok(vec![key, Credentials::Password(otp)]),
        (Ok(Credentials::Password(_)), Some(otp)) => Ok(vec![Credentials::Password(otp)]),
        (Err(CredentialsError::MissingPrivateKey), Some(_)) if has_key_id => {
            Err(CredentialsError::MissingPrivateKey)
        }
        (Err(_), Some(otp)) => Ok(vec![Credentials::Password(otp)]),
    }
}

/// Load a saved host for `user_id`, decrypt its credentials and parse the
/// key. `one_time_password` (connect only) is added as described in
/// [`plan_signers`]; it is never written anywhere.
async fn load_target(
    state: &Arc<AppState>,
    id: &str,
    user_id: &str,
    one_time_password: Option<String>,
) -> Result<SshTarget, Response> {
    struct Raw {
        host: String,
        port: i64,
        username: String,
        auth_type: String,
        key_id: Option<String>,
        inline_key: Option<String>,
        password: Option<String>,
        pinned: Option<String>,
        vault_key: Option<Option<(Option<String>, Option<String>)>>,
        vault_public_key: Option<String>,
    }
    let db = state.db.clone();
    let (id, user_id) = (id.to_string(), user_id.to_string());
    let raw = tokio::task::spawn_blocking(move || {
        let conn = db.connect()?;
        let mut raw = conn
            .query_row(
                "SELECT host, port, username, auth_type, key_id, encrypted_private_key, encrypted_password, host_key_fingerprint \
                 FROM ssh_connections WHERE id = ?1 AND user_id = ?2",
                params![id, user_id],
                |row| {
                    Ok(Raw {
                        host: row.get(0)?,
                        port: row.get(1)?,
                        username: row.get(2)?,
                        auth_type: row.get::<_, Option<String>>(3)?.unwrap_or_default(),
                        key_id: row.get::<_, Option<String>>(4)?.filter(|k| !k.is_empty()),
                        inline_key: open_ssh_secret(row.get::<_, Option<String>>(5)?.as_deref()),
                        password: open_ssh_secret(row.get::<_, Option<String>>(6)?.as_deref()),
                        pinned: row.get::<_, Option<String>>(7)?.filter(|p| !p.is_empty()),
                        vault_key: None,
                        vault_public_key: None,
                    })
                },
            )
            .optional()?;
        if let Some(raw) = raw.as_mut() {
            if let Some(key_id) = &raw.key_id {
                let vault = conn
                    .query_row(
                        "SELECT private_key, passphrase, public_key FROM ssh_keys WHERE id = ?1 AND user_id = ?2",
                        params![key_id, user_id],
                        |row| {
                            Ok((
                                (
                                    open_ssh_secret(row.get::<_, Option<String>>(0)?.as_deref()),
                                    open_ssh_secret(row.get::<_, Option<String>>(1)?.as_deref()),
                                ),
                                row.get::<_, Option<String>>(2)?.filter(|p| !p.trim().is_empty()),
                            ))
                        },
                    )
                    .optional()?;
                raw.vault_public_key = vault.as_ref().and_then(|(_, public)| public.clone());
                raw.vault_key = Some(vault.map(|(key, _)| key));
            }
        }
        Ok::<_, rusqlite::Error>(raw)
    })
    .await;

    let raw = match raw {
        Ok(Ok(Some(raw))) => raw,
        Ok(Ok(None)) => return Err(json_error(StatusCode::NOT_FOUND, "not_found", "Not found")),
        Ok(Err(e)) => return Err(internal_error("DB error loading ssh connection", e)),
        Err(e) => return Err(internal_error("ssh load task panicked", e)),
    };

    let Ok(port) = u16::try_from(raw.port) else {
        return Err(json_error(StatusCode::UNPROCESSABLE_ENTITY, "invalid_port", "The saved port is not valid."));
    };
    let vault_key = match raw.vault_key {
        Some(None) => {
            return Err(json_error(
                StatusCode::UNPROCESSABLE_ENTITY,
                "key_not_found",
                "The key saved for this host was deleted. Pick another key.",
            ))
        }
        Some(Some(key)) => Some(key),
        None => None,
    };
    let saved = pick_credentials(&raw.auth_type, vault_key, raw.inline_key, raw.password);
    let credentials = match plan_signers(saved, raw.key_id.is_some(), one_time_password) {
        Ok(c) => c,
        Err(CredentialsError::MissingPrivateKey) => {
            return Err(json_error(
                StatusCode::UNPROCESSABLE_ENTITY,
                "missing_private_key",
                "No private key is saved for this host.",
            ))
        }
        Err(CredentialsError::MissingPassword) => {
            return Err(json_error(
                StatusCode::UNPROCESSABLE_ENTITY,
                "missing_password",
                "No key or password is saved for this host.",
            ))
        }
    };
    let mut signers = Vec::with_capacity(credentials.len());
    for credential in credentials {
        signers.push(match credential {
            Credentials::Password(pw) => Signer::Password(pw),
            Credentials::Key { pem, passphrase } => {
                match russh::keys::decode_secret_key(&pem, passphrase.as_deref()) {
                    Ok(key) => Signer::Key(Arc::new(key)),
                    // The parse error is not returned: it could echo key text.
                    Err(_) => {
                        return Err(json_error(
                            StatusCode::UNPROCESSABLE_ENTITY,
                            "invalid_private_key",
                            "The saved key could not be read. If it has a passphrase, save the key again with it.",
                        ))
                    }
                }
            }
        });
    }
    // A vault key with no saved public part: derive it from the private key.
    let vault_public_key = match (&raw.key_id, raw.vault_public_key) {
        (None, _) => None,
        (Some(_), Some(public)) => Some(public),
        (Some(_), None) => signers.iter().find_map(|s| match s {
            Signer::Key(key) => key.public_key().to_openssh().ok(),
            Signer::Password(_) => None,
        }),
    };
    Ok(SshTarget {
        host: raw.host,
        port,
        username: raw.username,
        key_id: raw.key_id,
        pinned: raw.pinned,
        signers,
        vault_public_key,
    })
}

// ─── Dial + sign in ──────────────────────────────────────────────────────────

/// A signed-in SSH session.
struct OpenSession {
    handle: client::Handle<PinningClient>,
    /// Host key fingerprint seen on this session.
    fingerprint: String,
    /// Which signer got in.
    method: AuthMethod,
}

/// TCP + handshake + sign-in. The signers are tried in order on the same
/// session, so a one-time password goes to the host whose key was just
/// checked. On success returns the session; otherwise the outcome to report
/// (for `auth_failed`, the method of the last signer tried).
async fn open_session(target: &SshTarget) -> Result<OpenSession, ProbeOutcome> {
    let seen = Arc::new(Mutex::new(None::<String>));
    let handler = PinningClient { pinned: target.pinned.clone(), seen: seen.clone() };
    let config = Arc::new(client::Config {
        inactivity_timeout: Some(CONNECT_TIMEOUT),
        ..Default::default()
    });
    let take_seen = || seen.lock().ok().and_then(|s| s.clone());

    let mut handle = match client::connect(config, (target.host.as_str(), target.port), handler).await {
        Ok(handle) => handle,
        Err(e) => {
            return Err(classify_connect_error(
                target.pinned.as_deref(),
                take_seen().as_deref(),
                &e.to_string(),
                &target.host,
                target.port,
            ))
        }
    };
    let fingerprint = take_seen().unwrap_or_default();

    let mut last_method = AuthMethod::Key;
    for signer in &target.signers {
        last_method = signer.method();
        let auth = match signer {
            Signer::Key(key) => {
                // RSA keys sign with the best SHA-2 hash the server offers;
                // other key types ignore the hash.
                let hash = if key.algorithm().is_rsa() {
                    handle.best_supported_rsa_hash().await.ok().flatten().flatten()
                } else {
                    None
                };
                handle
                    .authenticate_publickey(
                        target.username.as_str(),
                        russh::keys::PrivateKeyWithHashAlg::new(key.clone(), hash),
                    )
                    .await
            }
            Signer::Password(pw) => handle.authenticate_password(target.username.as_str(), pw.as_str()).await,
        };
        match auth {
            Ok(client::AuthResult::Success) => {
                return Ok(OpenSession { handle, fingerprint, method: last_method })
            }
            Ok(client::AuthResult::Failure { .. }) => continue,
            // The russh error never carries the password.
            Err(e) => {
                return Err(ProbeOutcome::Unreachable {
                    message: format!(
                        "The connection to {}:{} dropped while signing in: {e}",
                        target.host, target.port
                    ),
                })
            }
        }
    }

    let _ = handle.disconnect(russh::Disconnect::ByApplication, "", "en").await;
    Err(ProbeOutcome::AuthFailed {
        fingerprint: Some(fingerprint).filter(|f| !f.is_empty()),
        username: target.username.clone(),
        method: last_method,
    })
}

/// [`open_session`] within [`CONNECT_TIMEOUT`].
async fn open_session_timed(target: &SshTarget) -> Result<OpenSession, ProbeOutcome> {
    match tokio::time::timeout(CONNECT_TIMEOUT, open_session(target)).await {
        Ok(result) => result,
        Err(_) => Err(ProbeOutcome::Unreachable {
            message: format!(
                "{}:{} did not answer within {} seconds.",
                target.host,
                target.port,
                CONNECT_TIMEOUT.as_secs()
            ),
        }),
    }
}

/// Store what a connect found: status, last connect, the first pin, the
/// computer row's status and the key's last use.
fn record_outcome(
    conn: &mut rusqlite::Connection,
    id: &str,
    user_id: &str,
    key_id: Option<&str>,
    outcome: &ProbeOutcome,
) -> rusqlite::Result<()> {
    let tx = conn.transaction()?;
    let connected = matches!(outcome, ProbeOutcome::Connected { .. });
    tx.execute(
        "UPDATE ssh_connections SET
            status = ?1,
            last_connected_at = CASE WHEN ?2 THEN CURRENT_TIMESTAMP ELSE last_connected_at END,
            host_key_pinned_at = CASE WHEN host_key_fingerprint IS NULL AND ?3 IS NOT NULL
                THEN CURRENT_TIMESTAMP ELSE host_key_pinned_at END,
            host_key_fingerprint = COALESCE(host_key_fingerprint, ?3),
            updated_at = CURRENT_TIMESTAMP
         WHERE id = ?4 AND user_id = ?5",
        params![outcome.connection_status(), connected, outcome.pin_to_store(), id, user_id],
    )?;
    tx.execute(
        "UPDATE computers SET status = ?1 \
         WHERE provider = ?2 AND native_id = ?3 AND owner_type = 'user' AND owner_id = ?4 AND status != 'deleted'",
        params![outcome.computer_status(), SSH_PROVIDER, id, user_id],
    )?;
    if connected {
        if let Some(key_id) = key_id {
            tx.execute(
                "UPDATE ssh_keys SET last_used_at = CURRENT_TIMESTAMP WHERE id = ?1 AND user_id = ?2",
                params![key_id, user_id],
            )?;
        }
    }
    tx.commit()
}

// ─── Install the vault public key (decision O3a) ─────────────────────────────

/// Printed by [`authorized_keys_command`] when it appended the key.
const KEY_INSTALLED_MARK: &str = "allternit-key-installed";
/// Printed by [`authorized_keys_command`] when the key was already there.
const KEY_PRESENT_MARK: &str = "allternit-key-present";
/// How long adding the key may take once signed in.
const INSTALL_TIMEOUT: Duration = Duration::from_secs(10);

/// An OpenSSH public key reduced to characters that are safe inside a
/// double-quoted string in any shell: `key` is "type base64", `line` adds
/// the comment with every character outside a small safe set removed.
#[derive(Debug, Clone, PartialEq, Eq)]
struct AuthorizedKey {
    key: String,
    line: String,
}

/// Parse one public key line. `None` unless it is exactly one line of
/// `type base64 [comment]` with a known key type and a base64 body, so
/// nothing from the stored text can reach the shell unescaped.
fn authorized_key(public_key: &str) -> Option<AuthorizedKey> {
    let trimmed = public_key.trim();
    if trimmed.is_empty() || trimmed.contains(['\n', '\r', '\0']) {
        return None;
    }
    let mut parts = trimmed.split_whitespace();
    let key_type = parts.next()?;
    let body = parts.next()?;
    let known_type = ["ssh-", "ecdsa-sha2-", "sk-"].iter().any(|p| key_type.starts_with(p));
    let type_ok = key_type
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '.' | '@' | '_'));
    let body_ok = body.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '/' | '='));
    if !known_type || !type_ok || !body_ok {
        return None;
    }
    let comment: String = parts
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, ' ' | '@' | '.' | '_' | '-' | '+' | '=' | ':' | ',' | '/'))
        .collect();
    let comment = comment.split_whitespace().collect::<Vec<_>>().join(" ");
    let key = format!("{key_type} {body}");
    let line = if comment.is_empty() { key.clone() } else { format!("{key} {comment}") };
    Some(AuthorizedKey { key, line })
}

/// The command that adds `key` to `~/.ssh/authorized_keys` on the host:
/// creates `~/.ssh` (700) and the file (600), skips a key that is already
/// there (the same type + body, with or without a comment), keeps the last
/// line intact when the file does not end in a newline, and prints
/// [`KEY_INSTALLED_MARK`] or [`KEY_PRESENT_MARK`].
///
/// It runs under `sh -c '…'` so the user's login shell (fish, csh) does not
/// matter. The script holds no single quote and no backslash, and the key
/// parts are limited to [`authorized_key`]'s character set, so no stored
/// text can break out of the quoting.
fn authorized_keys_command(key: &AuthorizedKey) -> String {
    let script = format!(
        "umask 077; d=\"$HOME/.ssh\"; f=\"$d/authorized_keys\"; \
         mkdir -p \"$d\" && chmod 700 \"$d\" && touch \"$f\" && chmod 600 \"$f\" || exit 1; \
         if grep -qxF -e \"{key}\" \"$f\" || grep -qF -e \"{key} \" \"$f\"; then echo {present}; exit 0; fi; \
         if [ -s \"$f\" ] && [ -n \"$(tail -c 1 \"$f\")\" ]; then echo >> \"$f\"; fi; \
         echo \"{line}\" >> \"$f\" && echo {installed}",
        key = key.key,
        line = key.line,
        present = KEY_PRESENT_MARK,
        installed = KEY_INSTALLED_MARK,
    );
    debug_assert!(!script.contains(['\'', '\\']));
    format!("sh -c '{script}'")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum KeyInstall {
    Installed,
    AlreadyPresent,
}

/// Read what [`authorized_keys_command`] printed.
fn parse_install_output(stdout: &str, exit_code: Option<u32>) -> Result<KeyInstall, String> {
    let marks: Vec<&str> = stdout.lines().map(str::trim).collect();
    if marks.contains(&KEY_INSTALLED_MARK) {
        Ok(KeyInstall::Installed)
    } else if marks.contains(&KEY_PRESENT_MARK) {
        Ok(KeyInstall::AlreadyPresent)
    } else {
        Err(match exit_code {
            Some(code) => format!("the command on the host exited with code {code}"),
            None => "the host did not finish the command".to_string(),
        })
    }
}

/// Run [`authorized_keys_command`] on a signed-in session.
async fn install_public_key(
    handle: &client::Handle<PinningClient>,
    key: &AuthorizedKey,
) -> Result<KeyInstall, String> {
    let run = async {
        let mut channel = handle
            .channel_open_session()
            .await
            .map_err(|e| format!("could not open a channel: {e}"))?;
        channel
            .exec(true, authorized_keys_command(key).as_str())
            .await
            .map_err(|e| format!("could not run the command: {e}"))?;
        let mut stdout = String::new();
        let mut exit_code = None;
        loop {
            match channel.wait().await {
                Some(russh::ChannelMsg::Data { data }) => stdout.push_str(&String::from_utf8_lossy(&data)),
                Some(russh::ChannelMsg::ExitStatus { exit_status }) => exit_code = Some(exit_status),
                Some(russh::ChannelMsg::Eof) | None => break,
                _ => {}
            }
        }
        parse_install_output(&stdout, exit_code)
    };
    tokio::time::timeout(INSTALL_TIMEOUT, run)
        .await
        .unwrap_or_else(|_| Err(format!("the host did not answer within {} seconds", INSTALL_TIMEOUT.as_secs())))
}

/// The `message` after a connect that used the one-time password.
fn one_time_password_message(install: Option<&Result<KeyInstall, String>>, has_key_id: bool) -> String {
    match install {
        Some(Ok(KeyInstall::Installed)) => "Connected with the one-time password. Your public key was added to ~/.ssh/authorized_keys on the host, so next time the key signs in.".to_string(),
        Some(Ok(KeyInstall::AlreadyPresent)) => "Connected with the one-time password. Your public key was already in ~/.ssh/authorized_keys on the host. If the key is still refused, check the host's SSH settings.".to_string(),
        Some(Err(reason)) => format!("Connected with the one-time password, but your public key was not added to ~/.ssh/authorized_keys: {reason}."),
        None if has_key_id => "Connected with the one-time password. Your key has no public part saved, so nothing was added to ~/.ssh/authorized_keys.".to_string(),
        None => "Connected with the one-time password. This host has no key from your keys, so nothing was added to ~/.ssh/authorized_keys. Pick a key to sign in without a password next time.".to_string(),
    }
}

/// Optional body of `POST /ssh-connections/:id/connect`. No Debug: the
/// password must never reach a log.
#[derive(Deserialize, Default)]
struct ConnectSsh {
    one_time_password: Option<String>,
}

/// Read the optional connect body. Empty means none. A body that is not
/// valid JSON is refused with a fixed message (the parser's error could
/// quote the password).
fn parse_connect_body(bytes: &[u8]) -> Result<ConnectSsh, Response> {
    if bytes.iter().all(u8::is_ascii_whitespace) {
        return Ok(ConnectSsh::default());
    }
    serde_json::from_slice(bytes).map_err(|_| {
        json_error(
            StatusCode::BAD_REQUEST,
            "invalid_body",
            "The body must be JSON like {\"one_time_password\": \"...\"}.",
        )
    })
}

async fn connect_ssh(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    _headers: HeaderMap,
    Path(id): Path<String>,
    body: axum::body::Bytes,
) -> impl axum::response::IntoResponse {
    let one_time_password = match parse_connect_body(&body) {
        Ok(b) => b.one_time_password.filter(|p| !p.is_empty()),
        Err(resp) => return resp,
    };
    run_connect(&state, &user, id, one_time_password).await
}

/// Dial, sign in, record and answer: the body of `connect` (also used by
/// `trust-host-key` after it re-pins).
async fn run_connect(
    state: &Arc<AppState>,
    user: &AuthUser,
    id: String,
    one_time_password: Option<String>,
) -> Response {
    let otp_given = one_time_password.is_some();
    let target = match load_target(state, &id, &user.user_id, one_time_password).await {
        Ok(t) => t,
        Err(resp) => return resp,
    };

    let mut used_one_time_password = false;
    let mut install: Option<Result<KeyInstall, String>> = None;
    let mut signed_in_with_key = false;
    let outcome = match open_session_timed(&target).await {
        Ok(session) => {
            signed_in_with_key = session.method == AuthMethod::Key;
            // Every password signer comes from the one-time password when
            // one was given (plan_signers).
            used_one_time_password = otp_given && session.method == AuthMethod::Password;
            if used_one_time_password {
                if let Some(key) = target.vault_public_key.as_deref() {
                    install = Some(match authorized_key(key) {
                        Some(key) => install_public_key(&session.handle, &key).await,
                        None => Err("the saved public key is not a single OpenSSH key line".to_string()),
                    });
                }
            }
            let _ = tokio::time::timeout(
                Duration::from_secs(2),
                session.handle.disconnect(russh::Disconnect::ByApplication, "", "en"),
            )
            .await;
            ProbeOutcome::Connected { fingerprint: session.fingerprint }
        }
        Err(outcome) => outcome,
    };
    SeenKeys::global().record(&user.user_id, &id, &target, &outcome);
    info!(
        connection = %id,
        status = outcome.status(),
        one_time_password_used = used_one_time_password,
        key_installed = matches!(install, Some(Ok(KeyInstall::Installed))),
        "ssh connect {}@{}:{}",
        target.username,
        target.host,
        target.port
    );

    let db = state.db.clone();
    let user_id = user.user_id.clone();
    // The key was used only if it signed in.
    let key_id = target.key_id.clone().filter(|_| signed_in_with_key);
    let recorded = outcome.clone();
    let row = tokio::task::spawn_blocking(move || -> rusqlite::Result<Option<Value>> {
        let mut conn = db.connect()?;
        record_outcome(&mut conn, &id, &user_id, key_id.as_deref(), &recorded)?;
        load_connection(&conn, &id, &user_id)
    })
    .await;

    let mut body = match row {
        Ok(Ok(Some(row))) => row,
        Ok(Ok(None)) => return json_error(StatusCode::NOT_FOUND, "not_found", "Not found"),
        Ok(Err(e)) => return internal_error("DB error recording ssh connect", e),
        Err(e) => return internal_error("ssh connect task panicked", e),
    };
    outcome.apply_to(&mut body);
    body["key_installed"] = json!(matches!(install, Some(Ok(KeyInstall::Installed))));
    if used_one_time_password {
        body["message"] = json!(one_time_password_message(install.as_ref(), target.key_id.is_some()));
    }
    (StatusCode::OK, Json(body)).into_response()
}

/// Body of `POST /ssh-connections/:id/trust-host-key`.
#[derive(Deserialize)]
struct TrustHostKey {
    fingerprint: String,
}

/// 409 for a trust request, with every fingerprint involved.
fn trust_conflict(error: &str, message: String, seen: Option<&str>, given: &str, trusted: Option<&str>) -> Response {
    (
        StatusCode::CONFLICT,
        Json(json!({
            "error": error,
            "message": message,
            "seen_fingerprint": seen,
            "given_fingerprint": given,
            "trusted_fingerprint": trusted,
        })),
    )
        .into_response()
}

/// Re-pin a host whose key changed, to the key this runtime saw on the last
/// `host_key_changed` attempt, then connect again (module docs).
async fn trust_host_key(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    _headers: HeaderMap,
    Path(id): Path<String>,
    Json(body): Json<TrustHostKey>,
) -> impl axum::response::IntoResponse {
    let given = body.fingerprint.trim().to_string();
    if given.is_empty() {
        return json_error(StatusCode::BAD_REQUEST, "invalid_body", "Send the new key's fingerprint as {\"fingerprint\": \"SHA256:...\"}.");
    }

    // The saved host (also the 404 for another user's or a missing id).
    let db = state.db.clone();
    let (row_id, row_user) = (id.clone(), user.user_id.clone());
    let current = tokio::task::spawn_blocking(move || -> rusqlite::Result<Option<Option<String>>> {
        let conn = db.connect()?;
        conn.query_row(
            "SELECT host_key_fingerprint FROM ssh_connections WHERE id = ?1 AND user_id = ?2",
            params![row_id, row_user],
            |r| r.get::<_, Option<String>>(0),
        )
        .optional()
    })
    .await;
    let trusted = match current {
        Ok(Ok(Some(row))) => row,
        Ok(Ok(None)) => return json_error(StatusCode::NOT_FOUND, "not_found", "Not found"),
        Ok(Err(e)) => return internal_error("DB error loading ssh host for trust", e),
        Err(e) => return internal_error("ssh trust task panicked", e),
    };
    let trusted = trusted.map(|t| t.trim().to_string()).filter(|t| !t.is_empty());

    let seen = match check_trust(SeenKeys::global().get(&user.user_id, &id).as_ref(), &given) {
        Ok(seen) => seen,
        Err(TrustRefusal::NothingSeen) => {
            return trust_conflict(
                "host_key_not_seen",
                "This computer has not seen a new key for this server recently. Connect again, check the key it shows, then trust it.".into(),
                None,
                &given,
                trusted.as_deref(),
            )
        }
        Err(TrustRefusal::Mismatch { seen }) => {
            return trust_conflict(
                "fingerprint_mismatch",
                format!("The server showed {seen}, not {given}. Nothing was trusted."),
                Some(&seen),
                &given,
                trusted.as_deref(),
            )
        }
    };

    // Re-pin only if the pin and address are still the ones the seen key
    // was checked against.
    let db = state.db.clone();
    let (row_id, row_user) = (id.clone(), user.user_id.clone());
    let pin = seen.clone();
    let updated = tokio::task::spawn_blocking(move || -> rusqlite::Result<usize> {
        let conn = db.connect()?;
        conn.execute(
            "UPDATE ssh_connections SET host_key_fingerprint = ?1, host_key_pinned_at = CURRENT_TIMESTAMP, \
                updated_at = CURRENT_TIMESTAMP \
             WHERE id = ?2 AND user_id = ?3 AND host_key_fingerprint = ?4 AND host = ?5 AND port = ?6",
            params![pin.seen, row_id, row_user, pin.expected, pin.host, pin.port as i64],
        )
    })
    .await;
    match updated {
        Ok(Ok(1)) => {}
        Ok(Ok(_)) => {
            SeenKeys::global().forget(&user.user_id, &id);
            return trust_conflict(
                "host_changed_since",
                "This server's saved key or address changed since the last connect. Connect again, check the key it shows, then trust it.".into(),
                Some(&seen.seen),
                &given,
                trusted.as_deref(),
            );
        }
        Ok(Err(e)) => return internal_error("DB error re-pinning ssh host key", e),
        Err(e) => return internal_error("ssh trust task panicked", e),
    }
    SeenKeys::global().forget(&user.user_id, &id);
    info!(connection = %id, old = %seen.expected, new = %seen.seen, "ssh host key re-pinned by the user");

    run_connect(&state, &user, id, None).await
}

async fn disconnect_ssh(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    _headers: HeaderMap,
    Path(id): Path<String>,
) -> impl axum::response::IntoResponse {
    let db = state.db.clone();
    let user_id = user.user_id;

    let result = tokio::task::spawn_blocking(move || -> rusqlite::Result<Option<Value>> {
        let conn = db.connect()?;
        conn.execute(
            "UPDATE ssh_connections SET status = 'disconnected', updated_at = CURRENT_TIMESTAMP WHERE id = ?1 AND user_id = ?2",
            params![id, user_id],
        )?;
        load_connection(&conn, &id, &user_id)
    })
    .await;

    match result {
        Ok(Ok(Some(mut row))) => {
            row["success"] = json!(true);
            Json(row).into_response()
        }
        Ok(Ok(None)) => json_error(StatusCode::NOT_FOUND, "not_found", "Not found"),
        Ok(Err(e)) => internal_error("DB error disconnecting ssh", e),
        Err(e) => internal_error("ssh disconnect task panicked", e),
    }
}

// ─── Execute ─────────────────────────────────────────────────────────────────

#[derive(Deserialize)]
struct ExecuteSsh {
    command: String,
}

async fn execute_ssh(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    _headers: HeaderMap,
    Path(id): Path<String>,
    Json(body): Json<ExecuteSsh>,
) -> impl axum::response::IntoResponse {
    let target = match load_target(&state, &id, &user.user_id, None).await {
        Ok(t) => t,
        Err(resp) => return resp,
    };

    let OpenSession { handle, fingerprint, .. } = match open_session_timed(&target).await {
        Ok(session) => session,
        Err(outcome) => {
            SeenKeys::global().record(&user.user_id, &id, &target, &outcome);
            let (status, error) = match outcome {
                ProbeOutcome::AuthFailed { .. } => (StatusCode::UNAUTHORIZED, "ssh_auth_failed"),
                ProbeOutcome::HostKeyChanged { .. } => (StatusCode::CONFLICT, "host_key_changed"),
                _ => (StatusCode::SERVICE_UNAVAILABLE, "connection_failed"),
            };
            return (
                status,
                Json(json!({
                    "error": error,
                    "status": outcome.status(),
                    "fingerprint": outcome.fingerprint(),
                    "message": outcome.message(),
                })),
            )
                .into_response();
        }
    };

    // First successful sign-in pins the host key here too.
    if target.pinned.is_none() && !fingerprint.is_empty() {
        let db = state.db.clone();
        let (id, user_id) = (id.clone(), user.user_id.clone());
        let fp = fingerprint.clone();
        let _ = tokio::task::spawn_blocking(move || -> rusqlite::Result<usize> {
            db.connect()?.execute(
                "UPDATE ssh_connections SET host_key_fingerprint = ?1, host_key_pinned_at = CURRENT_TIMESTAMP \
                 WHERE id = ?2 AND user_id = ?3 AND host_key_fingerprint IS NULL",
                params![fp, id, user_id],
            )
        })
        .await;
    }

    let mut channel = match handle.channel_open_session().await {
        Ok(ch) => ch,
        Err(e) => {
            warn!("Failed to open SSH channel: {}", e);
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({"error": "channel_open_failed", "message": e.to_string()})),
            )
                .into_response();
        }
    };

    if let Err(e) = channel.exec(true, body.command.as_str()).await {
        warn!("Failed to exec command on SSH channel: {}", e);
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({"error": "exec_failed", "message": e.to_string()})),
        )
            .into_response();
    }

    let mut stdout = String::new();
    let mut stderr = String::new();
    let mut exit_code: Option<u32> = None;

    loop {
        match channel.wait().await {
            Some(russh::ChannelMsg::Data { data }) => {
                stdout.push_str(&String::from_utf8_lossy(&data));
            }
            Some(russh::ChannelMsg::ExtendedData { data, ext }) if ext == 1 => {
                stderr.push_str(&String::from_utf8_lossy(&data));
            }
            Some(russh::ChannelMsg::ExitStatus { exit_status }) => {
                exit_code = Some(exit_status);
            }
            Some(russh::ChannelMsg::Eof) | None => break,
            _ => {}
        }
    }

    let _ = handle
        .disconnect(russh::Disconnect::ByApplication, "done", "en")
        .await;

    info!(
        "SSH execute success on {}@{}: {}",
        target.username, target.host, body.command
    );

    Json(json!({
        "success": true,
        "stdout": stdout,
        "stderr": stderr,
        "exit_code": exit_code,
    }))
    .into_response()
}

async fn test_ssh(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    _headers: HeaderMap,
) -> impl axum::response::IntoResponse {
    let db = state.db.clone();
    let user_id = user.user_id;

    let connections = tokio::task::spawn_blocking(move || {
        let conn = db.connect()?;
        let mut stmt =
            conn.prepare("SELECT id, name, host, port FROM ssh_connections WHERE user_id = ?1")?;
        let rows = stmt
            .query_map(params![user_id], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, i64>(3)?,
                ))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok::<_, rusqlite::Error>(rows)
    })
    .await;

    let conns = match connections {
        Ok(Ok(rows)) => rows,
        _ => {
            return (
                StatusCode::OK,
                Json(json!({"success": true, "connections": [], "latency_ms": 0})),
            )
                .into_response();
        }
    };

    let mut results = Vec::new();
    let mut total_latency = 0u64;
    let mut reachable = 0usize;

    for (id, name, host, port) in conns {
        let start = std::time::Instant::now();
        let result = tokio::net::TcpStream::connect((host.as_str(), port as u16)).await;
        let latency_ms = start.elapsed().as_millis() as u64;
        total_latency += latency_ms;

        match result {
            Ok(_) => {
                reachable += 1;
                results.push(json!({
                    "id": id,
                    "name": name,
                    "host": host,
                    "port": port,
                    "reachable": true,
                    "latency_ms": latency_ms,
                }));
            }
            Err(e) => {
                results.push(json!({
                    "id": id,
                    "name": name,
                    "host": host,
                    "port": port,
                    "reachable": false,
                    "latency_ms": latency_ms,
                    "error": e.to_string(),
                }));
            }
        }
    }

    let avg_latency = if !results.is_empty() {
        total_latency / results.len() as u64
    } else {
        0
    };

    Json(json!({
        "success": true,
        "connections": results,
        "reachable": reachable,
        "total": results.len(),
        "avg_latency_ms": avg_latency,
    }))
    .into_response()
}

async fn ssh_status() -> impl IntoResponse {
    Json(json!({
        "status": "ok",
        "service": "ssh",
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ensure_test_key() {
        use std::sync::Once;
        static ONCE: Once = Once::new();
        ONCE.call_once(|| {
            if std::env::var("ALLTERNIT_ENCRYPTION_KEY").is_err() {
                std::env::set_var("ALLTERNIT_ENCRYPTION_KEY", "ssh-routes-test-key-0123456789abcdef");
            }
        });
    }

    fn test_user(id: &str) -> AuthUser {
        AuthUser {
            user_id: id.into(),
            organization_id: None,
            tenant_id: None,
            email: None,
            name: None,
            avatar_url: None,
            organization_role: None,
            organization_slug: None,
        }
    }

    async fn body_json(resp: Response) -> Value {
        let bytes = axum::body::to_bytes(resp.into_body(), 1 << 20).await.unwrap();
        serde_json::from_slice(&bytes).unwrap()
    }

    fn describe(r: Result<Credentials, CredentialsError>) -> String {
        match r {
            Ok(Credentials::Key { pem, passphrase }) => format!("key:{pem}:{}", passphrase.unwrap_or_default()),
            Ok(Credentials::Password(pw)) => format!("password:{pw}"),
            Err(e) => format!("err:{e:?}"),
        }
    }

    #[test]
    fn host_key_pin_trusts_first_use_then_requires_a_match() {
        assert_eq!(pin_decision(None, "SHA256:a"), PinDecision::TrustOnFirstUse);
        assert_eq!(pin_decision(Some(""), "SHA256:a"), PinDecision::TrustOnFirstUse);
        assert_eq!(pin_decision(Some("SHA256:a"), "SHA256:a"), PinDecision::Match);
        assert_eq!(pin_decision(Some(" SHA256:a "), "SHA256:a"), PinDecision::Match);
        assert_eq!(pin_decision(Some("SHA256:a"), "SHA256:b"), PinDecision::Mismatch);
    }

    #[test]
    fn refused_pinned_key_is_host_key_changed_everything_else_unreachable() {
        assert_eq!(
            classify_connect_error(Some("SHA256:old"), Some("SHA256:new"), "Unknown server key", "h", 22),
            ProbeOutcome::HostKeyChanged { expected: "SHA256:old".into(), seen: "SHA256:new".into() }
        );
        // Same key, but the handshake failed for another reason.
        assert!(matches!(
            classify_connect_error(Some("SHA256:a"), Some("SHA256:a"), "kex failed", "h", 22),
            ProbeOutcome::Unreachable { .. }
        ));
        // Never got as far as a host key.
        let refused = classify_connect_error(None, None, "Connection refused", "10.0.0.5", 2222);
        assert_eq!(refused.status(), "unreachable");
        assert!(refused.message().contains("10.0.0.5:2222"));
    }

    #[test]
    fn outcome_status_mapping() {
        let connected = ProbeOutcome::Connected { fingerprint: "SHA256:a".into() };
        let auth = ProbeOutcome::AuthFailed {
            fingerprint: Some("SHA256:a".into()),
            username: "root".into(),
            method: AuthMethod::Key,
        };
        let down = ProbeOutcome::Unreachable { message: "Couldn't reach h:22".into() };
        let changed = ProbeOutcome::HostKeyChanged { expected: "SHA256:a".into(), seen: "SHA256:b".into() };

        let statuses: Vec<_> = [&connected, &auth, &down, &changed].iter().map(|o| o.status()).collect();
        assert_eq!(statuses, ["connected", "auth_failed", "unreachable", "host_key_changed"]);
        // Stored row statuses stay inside what older clients decode.
        for o in [&connected, &auth, &down, &changed] {
            assert!(["connected", "error"].contains(&o.connection_status()));
        }
        assert_eq!(connected.computer_status(), "running");
        assert_eq!(down.computer_status(), "stopped");
        assert_eq!(auth.computer_status(), "error");
        assert_eq!(changed.computer_status(), "error");

        // Only a successful sign-in pins a key.
        assert_eq!(connected.pin_to_store(), Some("SHA256:a"));
        assert_eq!(ProbeOutcome::Connected { fingerprint: String::new() }.pin_to_store(), None);
        assert_eq!(auth.pin_to_store(), None);
        assert_eq!(changed.pin_to_store(), None);

        assert_eq!(changed.fingerprint(), Some("SHA256:b"));
        assert_eq!(down.fingerprint(), None);
        assert!(auth.message().contains("authorized_keys"));

        let mut body = json!({ "id": "x", "status": "error" });
        changed.apply_to(&mut body);
        assert_eq!(body["status"], "host_key_changed");
        assert_eq!(body["success"], false);
        assert_eq!(body["fingerprint"], "SHA256:b");
        assert_eq!(body["expected_fingerprint"], "SHA256:a");
    }

    #[test]
    fn credentials_prefer_the_saved_key_then_follow_auth_type() {
        let vault = Some((Some("VAULT".to_string()), Some("pp".to_string())));
        assert_eq!(describe(pick_credentials("password", vault, Some("INLINE".into()), Some("pw".into()))), "key:VAULT:pp");
        assert_eq!(describe(pick_credentials("key", Some((None, None)), None, None)), "err:MissingPrivateKey");
        assert_eq!(describe(pick_credentials("key", None, Some("INLINE".into()), Some("pw".into()))), "key:INLINE:");
        assert_eq!(describe(pick_credentials("private_key", None, None, Some("pw".into()))), "err:MissingPrivateKey");
        assert_eq!(describe(pick_credentials("password", None, None, Some("pw".into()))), "password:pw");
        assert_eq!(describe(pick_credentials("password", None, Some("INLINE".into()), None)), "key:INLINE:");
        assert_eq!(describe(pick_credentials("password", None, None, None)), "err:MissingPassword");
    }

    #[test]
    fn one_time_password_follows_a_saved_key_and_replaces_a_saved_password() {
        let describe_all = |r: Result<Vec<Credentials>, CredentialsError>| -> String {
            match r {
                Ok(list) => list.into_iter().map(|c| describe(Ok(c))).collect::<Vec<_>>().join(","),
                Err(e) => format!("err:{e:?}"),
            }
        };
        let key = || Ok(Credentials::Key { pem: "PEM".into(), passphrase: None });
        let otp = || Some("otp".to_string());
        // No one-time password: only the saved credential, as before.
        assert_eq!(describe_all(plan_signers(key(), true, None)), "key:PEM:");
        assert_eq!(describe_all(plan_signers(Err(CredentialsError::MissingPassword), false, None)), "err:MissingPassword");
        // Key first, then the password on the same session.
        assert_eq!(describe_all(plan_signers(key(), true, otp())), "key:PEM:,password:otp");
        assert_eq!(describe_all(plan_signers(key(), false, otp())), "key:PEM:,password:otp");
        // No key: the one-time password is used instead of a saved one.
        assert_eq!(describe_all(plan_signers(Ok(Credentials::Password("saved".into())), false, otp())), "password:otp");
        assert_eq!(describe_all(plan_signers(Err(CredentialsError::MissingPassword), false, otp())), "password:otp");
        assert_eq!(describe_all(plan_signers(Err(CredentialsError::MissingPrivateKey), false, otp())), "password:otp");
        // A chosen vault key with no private part stays an error.
        assert_eq!(describe_all(plan_signers(Err(CredentialsError::MissingPrivateKey), true, otp())), "err:MissingPrivateKey");
    }

    #[test]
    fn authorized_key_keeps_type_body_and_a_safe_comment() {
        let k = authorized_key("  ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIOab+/= eoj@laptop  \n").unwrap();
        assert_eq!(k.key, "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIOab+/=");
        assert_eq!(k.line, "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIOab+/= eoj@laptop");
        // No comment.
        let k = authorized_key("ecdsa-sha2-nistp256 AAAAE2VjZHNh").unwrap();
        assert_eq!(k.line, k.key);
        // Shell syntax in the comment is stripped, never passed through.
        let k = authorized_key("ssh-rsa AAAAB3Nza me'; rm -rf ~ $(id) `id` \"x\" \\ end").unwrap();
        assert_eq!(k.line, "ssh-rsa AAAAB3Nza me rm -rf id id x end");
        for c in ['\'', '"', '$', '`', '\\', ';', '(', ')', '~'] {
            assert!(!k.line.contains(c), "{c} leaked");
        }
        // Not one public key line.
        assert_eq!(authorized_key(""), None);
        assert_eq!(authorized_key("ssh-ed25519"), None);
        assert_eq!(authorized_key("ssh-ed25519 AAAA\nssh-rsa BBBB"), None);
        assert_eq!(authorized_key("ssh-ed25519 AAAA$(id)"), None);
        assert_eq!(authorized_key("ssh-ed25519\"; AAAA"), None);
        assert_eq!(authorized_key("from=\"10.0.0.1\" ssh-ed25519 AAAA"), None);
        assert_eq!(authorized_key("-----BEGIN OPENSSH PRIVATE KEY----- AAAA"), None);
    }

    #[test]
    fn authorized_keys_command_is_quoted_and_skips_a_present_key() {
        let k = authorized_key("ssh-ed25519 AAAAC3Nza+/= eoj@laptop").unwrap();
        let cmd = authorized_keys_command(&k);
        // One single-quoted sh script, with no quote or backslash inside it.
        let script = cmd.strip_prefix("sh -c '").and_then(|c| c.strip_suffix('\'')).unwrap();
        assert!(!script.contains(['\'', '\\', '\n']));
        // ~/.ssh 700 and the file 600, created if missing.
        assert!(script.contains("umask 077"));
        assert!(script.contains("mkdir -p \"$d\" && chmod 700 \"$d\""));
        assert!(script.contains("touch \"$f\" && chmod 600 \"$f\""));
        assert!(script.contains("f=\"$d/authorized_keys\""));
        // Already there (with or without a comment): skip.
        assert!(script.contains("grep -qxF -e \"ssh-ed25519 AAAAC3Nza+/=\" \"$f\""));
        assert!(script.contains("grep -qF -e \"ssh-ed25519 AAAAC3Nza+/= \" \"$f\""));
        assert!(script.contains(&format!("then echo {KEY_PRESENT_MARK}; exit 0; fi")));
        // Otherwise append the full line once, after fixing a missing final newline.
        assert!(script.contains("[ -n \"$(tail -c 1 \"$f\")\" ]; then echo >> \"$f\"; fi"));
        assert!(script.contains(&format!("echo \"ssh-ed25519 AAAAC3Nza+/= eoj@laptop\" >> \"$f\" && echo {KEY_INSTALLED_MARK}")));
        assert_eq!(script.matches(">> \"$f\"").count(), 2);
    }

    #[test]
    fn install_output_and_messages() {
        assert_eq!(parse_install_output("allternit-key-installed\n", Some(0)), Ok(KeyInstall::Installed));
        assert_eq!(parse_install_output("motd\nallternit-key-present\n", Some(0)), Ok(KeyInstall::AlreadyPresent));
        assert!(parse_install_output("", Some(1)).unwrap_err().contains("code 1"));
        assert!(parse_install_output("", None).is_err());

        assert!(one_time_password_message(Some(&Ok(KeyInstall::Installed)), true).contains("was added"));
        assert!(one_time_password_message(Some(&Ok(KeyInstall::AlreadyPresent)), true).contains("already"));
        assert!(one_time_password_message(Some(&Err("x".into())), true).contains("not added"));
        assert!(one_time_password_message(None, false).contains("nothing was added"));
        assert!(one_time_password_message(None, true).contains("no public part"));
    }

    #[test]
    fn connect_body_is_optional_and_errors_never_quote_it() {
        assert!(parse_connect_body(b"").ok().unwrap().one_time_password.is_none());
        assert!(parse_connect_body(b"  \n").ok().unwrap().one_time_password.is_none());
        assert!(parse_connect_body(b"{}").ok().unwrap().one_time_password.is_none());
        assert_eq!(
            parse_connect_body(br#"{"one_time_password":"pw"}"#).ok().unwrap().one_time_password.as_deref(),
            Some("pw")
        );
        assert!(parse_connect_body(br#"{"one_time_password":"pw","other":1}"#).is_ok());
        let err = parse_connect_body(br#"{"one_time_password": 12345678}"#).err().unwrap();
        assert_eq!(err.status(), StatusCode::BAD_REQUEST);
    }

    #[test]
    fn auth_type_is_normalized() {
        assert_eq!(normalize_auth_type(None, false), "password");
        assert_eq!(normalize_auth_type(None, true), "key");
        assert_eq!(normalize_auth_type(Some("private_key"), false), "key");
        assert_eq!(normalize_auth_type(Some("password"), true), "password");
        assert_eq!(normalize_auth_type(Some("weird"), true), "key");
    }

    #[tokio::test]
    async fn saved_host_is_a_computer_connect_reports_unreachable_and_delete_removes_both() {
        ensure_test_key();
        let temp = tempfile::tempdir().unwrap();
        let state = crate::test_helpers::app_state(temp.path()).await;
        let user = test_user("u-ssh");
        let conn = state.db.connect().unwrap();
        let sealed_key = crate::ssh_key_routes::seal_ssh_secret(Some("-----BEGIN OPENSSH PRIVATE KEY-----\nnot-real\n-----END OPENSSH PRIVATE KEY-----"))
            .unwrap()
            .unwrap();
        conn.execute(
            "INSERT INTO ssh_keys (id, user_id, name, public_key, private_key, fingerprint) VALUES ('key-1', 'u-ssh', 'laptop', 'ssh-ed25519 AAAA', ?1, 'aa')",
            [&sealed_key],
        )
        .unwrap();
        // A local port with nothing listening: connect is refused at once.
        let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let create = |key_id: Option<&str>, password: Option<&str>| CreateSsh {
            name: None,
            host: "127.0.0.1".into(),
            port: Some(port as i64),
            username: "root".into(),
            auth_type: None,
            key_id: key_id.map(Into::into),
            private_key: None,
            password: password.map(Into::into),
        };

        // A key that isn't this user's is refused.
        let resp = create_ssh(State(state.clone()), Extension(test_user("someone-else")), HeaderMap::new(), Json(create(Some("key-1"), None)))
            .await
            .into_response();
        assert_eq!(resp.status(), StatusCode::BAD_REQUEST);

        // key_id is stored, and the host is listed as a byo_vps computer.
        let resp = create_ssh(State(state.clone()), Extension(user.clone()), HeaderMap::new(), Json(create(Some("key-1"), None)))
            .await
            .into_response();
        assert_eq!(resp.status(), StatusCode::CREATED);
        let keyed = body_json(resp).await;
        assert_eq!(keyed["key_id"], "key-1");
        assert_eq!(keyed["auth_type"], "key");
        assert_eq!(keyed["name"], "127.0.0.1");
        let keyed_id = keyed["id"].as_str().unwrap().to_string();
        let computer_id = keyed["computer_id"].as_str().unwrap().to_string();
        let (kind, provider, native_id, status): (String, String, String, String) = conn
            .query_row(
                "SELECT kind, provider, native_id, status FROM computers WHERE id = ?1",
                [&computer_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .unwrap();
        assert_eq!((kind.as_str(), provider.as_str(), native_id.as_str(), status.as_str()), ("byo_vps", "ssh", keyed_id.as_str(), "stopped"));

        // The saved key isn't a real key: refused before dialling, no key text echoed.
        let resp = connect_ssh(State(state.clone()), Extension(user.clone()), HeaderMap::new(), Path(keyed_id.clone()), axum::body::Bytes::new())
            .await
            .into_response();
        assert_eq!(resp.status(), StatusCode::UNPROCESSABLE_ENTITY);
        assert!(!body_json(resp).await.to_string().contains("not-real"));

        // The same root@127.0.0.1:port again is the same saved server (#3752
        // hostkey reuse): 200, same id, `reused`. The password sent now
        // replaces the saved sign-in instead of being dropped, and it is
        // sealed at rest.
        let resp = create_ssh(State(state.clone()), Extension(user.clone()), HeaderMap::new(), Json(create(None, Some("hunter2"))))
            .await
            .into_response();
        assert_eq!(resp.status(), StatusCode::OK);
        let reused = body_json(resp).await;
        assert_eq!(reused["reused"], true);
        assert_eq!(reused["auth_type"], "password");
        assert_eq!(reused["key_id"], Value::Null);
        let pw_id = reused["id"].as_str().unwrap().to_string();
        assert_eq!(pw_id, keyed_id);
        let hosts: i64 = conn
            .query_row("SELECT COUNT(*) FROM ssh_connections WHERE user_id = 'u-ssh'", [], |r| r.get(0))
            .unwrap();
        assert_eq!(hosts, 1);
        let stored: String = conn
            .query_row("SELECT encrypted_password FROM ssh_connections WHERE id = ?1", [&pw_id], |r| r.get(0))
            .unwrap();
        assert!(crate::token_crypto::is_sealed(&stored));
        assert!(!stored.contains("hunter2"));

        // Nothing listening: `unreachable`, HTTP 200, no secret in the body.
        let resp = connect_ssh(State(state.clone()), Extension(user.clone()), HeaderMap::new(), Path(pw_id.clone()), axum::body::Bytes::new())
            .await
            .into_response();
        assert_eq!(resp.status(), StatusCode::OK);
        let body = body_json(resp).await;
        assert_eq!(body["status"], "unreachable");
        assert_eq!(body["success"], false);
        assert_eq!(body["key_installed"], false);
        assert!(body["message"].as_str().unwrap().contains(&port.to_string()));
        assert!(!body.to_string().contains("hunter2"));
        assert_eq!(body["host_key_fingerprint"], Value::Null);

        // A one-time password is never echoed or stored, and the iOS `{}` body still works.
        let otp_body = axum::body::Bytes::from_static(br#"{"one_time_password":"once-only-otp"}"#);
        for body in [otp_body, axum::body::Bytes::from_static(b"{}")] {
            let resp = connect_ssh(State(state.clone()), Extension(user.clone()), HeaderMap::new(), Path(pw_id.clone()), body)
                .await
                .into_response();
            assert_eq!(resp.status(), StatusCode::OK);
            let answer = body_json(resp).await;
            assert_eq!(answer["status"], "unreachable");
            assert!(!answer.to_string().contains("once-only-otp"));
        }
        let stored_pw: String = conn
            .query_row("SELECT encrypted_password FROM ssh_connections WHERE id = ?1", [&pw_id], |r| r.get(0))
            .unwrap();
        assert_eq!(stored_pw, stored);
        // Not JSON: a fixed message that never quotes the body.
        let resp = connect_ssh(State(state.clone()), Extension(user.clone()), HeaderMap::new(), Path(pw_id.clone()), axum::body::Bytes::from_static(b"once-only-otp"))
            .await
            .into_response();
        assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
        assert!(!body_json(resp).await.to_string().contains("once-only-otp"));

        // Trust on first use: the first success pins, a later one never replaces it.
        let mut conn = state.db.connect().unwrap();
        record_outcome(&mut conn, &pw_id, "u-ssh", None, &ProbeOutcome::AuthFailed {
            fingerprint: Some("SHA256:first".into()),
            username: "root".into(),
            method: AuthMethod::Password,
        })
        .unwrap();
        let pin = |conn: &rusqlite::Connection| -> Option<String> {
            conn.query_row("SELECT host_key_fingerprint FROM ssh_connections WHERE id = ?1", [&pw_id], |r| r.get(0)).unwrap()
        };
        assert_eq!(pin(&conn), None);
        record_outcome(&mut conn, &pw_id, "u-ssh", None, &ProbeOutcome::Connected { fingerprint: "SHA256:first".into() }).unwrap();
        record_outcome(&mut conn, &pw_id, "u-ssh", None, &ProbeOutcome::Connected { fingerprint: "SHA256:other".into() }).unwrap();
        assert_eq!(pin(&conn).as_deref(), Some("SHA256:first"));
        let computer_status: String = conn
            .query_row("SELECT status FROM computers WHERE provider = 'ssh' AND native_id = ?1", [&pw_id], |r| r.get(0))
            .unwrap();
        assert_eq!(computer_status, "running");

        // Delete removes the connection and its computer row.
        let resp = delete_ssh(State(state.clone()), Extension(user.clone()), HeaderMap::new(), Path(keyed_id.clone()))
            .await
            .into_response();
        assert_eq!(resp.status(), StatusCode::OK);
        let left: i64 = conn
            .query_row("SELECT COUNT(*) FROM ssh_connections WHERE id = ?1", [&keyed_id], |r| r.get(0))
            .unwrap();
        assert_eq!(left, 0);
        let status: String = conn.query_row("SELECT status FROM computers WHERE id = ?1", [&computer_id], |r| r.get(0)).unwrap();
        assert_eq!(status, "deleted");
    }

    #[test]
    fn trust_accepts_only_the_exact_seen_key() {
        let seen = SeenKey {
            expected: "SHA256:old".into(),
            seen: "SHA256:new".into(),
            host: "h".into(),
            port: 22,
            at: Instant::now(),
        };
        assert_eq!(check_trust(None, "SHA256:new"), Err(TrustRefusal::NothingSeen));
        assert_eq!(
            check_trust(Some(&seen), "SHA256:other"),
            Err(TrustRefusal::Mismatch { seen: "SHA256:new".into() })
        );
        // Fingerprints are case-sensitive base64: no case folding.
        assert!(check_trust(Some(&seen), "sha256:NEW").is_err());
        // The old (trusted) key is not "the new key".
        assert!(check_trust(Some(&seen), "SHA256:old").is_err());
        assert_eq!(check_trust(Some(&seen), " SHA256:new ").unwrap().seen, "SHA256:new");
    }

    #[tokio::test]
    async fn trust_host_key_repins_only_the_seen_key_then_connects() {
        ensure_test_key();
        let temp = tempfile::tempdir().unwrap();
        let state = crate::test_helpers::app_state(temp.path()).await;
        let user = test_user("u-trust");
        // A local port with nothing listening: the retry connect is `unreachable`.
        let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let resp = create_ssh(
            State(state.clone()),
            Extension(user.clone()),
            HeaderMap::new(),
            Json(CreateSsh {
                name: None,
                host: "127.0.0.1".into(),
                port: Some(port as i64),
                username: "root".into(),
                auth_type: None,
                key_id: None,
                private_key: None,
                password: Some("hunter2".into()),
            }),
        )
        .await
        .into_response();
        assert_eq!(resp.status(), StatusCode::CREATED);
        let id = body_json(resp).await["id"].as_str().unwrap().to_string();
        let conn = state.db.connect().unwrap();
        conn.execute("UPDATE ssh_connections SET host_key_fingerprint = 'SHA256:old' WHERE id = ?1", [&id]).unwrap();
        let pin = || -> Option<String> {
            conn.query_row("SELECT host_key_fingerprint FROM ssh_connections WHERE id = ?1", [&id], |r| r.get(0)).unwrap()
        };
        let trust = |who: AuthUser, fingerprint: &str| {
            trust_host_key(
                State(state.clone()),
                Extension(who),
                HeaderMap::new(),
                Path(id.clone()),
                Json(TrustHostKey { fingerprint: fingerprint.into() }),
            )
        };
        let target = SshTarget {
            host: "127.0.0.1".into(),
            port,
            username: "root".into(),
            key_id: None,
            pinned: Some("SHA256:old".into()),
            signers: Vec::new(),
            vault_public_key: None,
        };

        // Nothing seen yet: never pinned.
        let resp = trust(user.clone(), "SHA256:new").await.into_response();
        assert_eq!(resp.status(), StatusCode::CONFLICT);
        let body = body_json(resp).await;
        assert_eq!(body["error"], "host_key_not_seen");
        assert_eq!(body["seen_fingerprint"], Value::Null);
        assert_eq!(body["given_fingerprint"], "SHA256:new");
        assert_eq!(body["trusted_fingerprint"], "SHA256:old");
        assert_eq!(pin().as_deref(), Some("SHA256:old"));

        // The runtime saw SHA256:new on a host_key_changed attempt.
        let changed = ProbeOutcome::HostKeyChanged { expected: "SHA256:old".into(), seen: "SHA256:new".into() };
        SeenKeys::global().record("u-trust", &id, &target, &changed);

        // Another user's request is a 404 and pins nothing.
        let resp = trust(test_user("someone-else"), "SHA256:new").await.into_response();
        assert_eq!(resp.status(), StatusCode::NOT_FOUND);

        // A key the runtime did not see: 409 with both fingerprints, pin unchanged.
        let resp = trust(user.clone(), "SHA256:evil").await.into_response();
        assert_eq!(resp.status(), StatusCode::CONFLICT);
        let body = body_json(resp).await;
        assert_eq!(body["error"], "fingerprint_mismatch");
        assert_eq!(body["seen_fingerprint"], "SHA256:new");
        assert_eq!(body["given_fingerprint"], "SHA256:evil");
        assert_eq!(pin().as_deref(), Some("SHA256:old"));

        // The seen key: re-pinned, then connected again (normal connect answer).
        let resp = trust(user.clone(), " SHA256:new ").await.into_response();
        assert_eq!(resp.status(), StatusCode::OK);
        let body = body_json(resp).await;
        assert_eq!(body["status"], "unreachable");
        assert_eq!(body["host_key_fingerprint"], "SHA256:new");
        assert!(!body.to_string().contains("hunter2"));
        assert_eq!(pin().as_deref(), Some("SHA256:new"));

        // Used up: trusting again needs a new host_key_changed attempt.
        let resp = trust(user.clone(), "SHA256:new").await.into_response();
        assert_eq!(resp.status(), StatusCode::CONFLICT);
        assert_eq!(body_json(resp).await["error"], "host_key_not_seen");

        // Seen against a pin that is no longer saved: refused, pin unchanged.
        let stale = ProbeOutcome::HostKeyChanged { expected: "SHA256:old".into(), seen: "SHA256:third".into() };
        SeenKeys::global().record("u-trust", &id, &target, &stale);
        let resp = trust(user.clone(), "SHA256:third").await.into_response();
        assert_eq!(resp.status(), StatusCode::CONFLICT);
        assert_eq!(body_json(resp).await["error"], "host_changed_since");
        assert_eq!(pin().as_deref(), Some("SHA256:new"));

        // Any other outcome clears what was seen.
        SeenKeys::global().record("u-trust", &id, &target, &changed);
        SeenKeys::global().record("u-trust", &id, &target, &ProbeOutcome::Unreachable { message: "down".into() });
        assert_eq!(SeenKeys::global().get("u-trust", &id), None);
    }
}
