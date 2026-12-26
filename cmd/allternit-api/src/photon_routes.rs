//! Production Photon messaging and autonomous bot primitives.
//!
//! Mounted under `/api/v1` by main.rs. All state is persisted in SQLite and
//! secrets are encrypted at rest via `token_crypto`.

use axum::{
    extract::{Extension, Path, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::{get, post, put},
    Json, Router,
};
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::sync::Arc;
use tracing::info;

use crate::allternit_vault::vault_items::{self, KeyAccess, TurnKeys};
use crate::auth::AuthUser;
use crate::AppState;

pub fn photon_router() -> Router<Arc<AppState>> {
    // NOTE (2026-09-14 de-duplication): this router used to also register
    // /photon/agents/:agent_id/inbox (GET+POST),
    // /agents/:agent_id/connectors/resolve, and
    // /agents/:agent_id/identity/email. Those paths are still served, but
    // from allternit_bus_routes::allternit_bus_router, which holds the
    // maintained variants (mailflare provisioning, backend-aware connector
    // resolution, and the connector-resolution test mounts that router).
    // Registering them in both routers made axum panic with "Overlapping
    // method route" at startup.
    Router::new()
        // Secrets
        // POST: web builds before 2026-12-25 send it.
        .route("/agents/:agent_id/secrets/:key", put(set_secret).post(set_secret).delete(delete_secret))
        .route(
            "/agents/:agent_id/secrets/resolve",
            post(resolve_agent_secrets),
        )
        // Identity channels
        .route("/agents/:agent_id/identity", get(get_identity_channels))
        .route("/agents/:agent_id/identity/phone", post(provision_phone))
        // Cross-surface bridge
        .route("/photon/sessions/:session_id/bridge", post(bridge_session))
}
// NOTE (2026-09-14 de-duplication): /agents/:agent_id/identity/wallet used to
// be registered here (post(provision_wallet)), conflicting with
// /agents/:id/identity/wallet (post(provision_agent_wallet)) in
// agent_routes.rs — axum rejects the two param spellings as overlapping. The
// agent_routes registration is canonical: the ai.allternit.com wallet factory
// POSTs {kind, chainId, allowedMethods} and reads {wallet: {id, address,
// keyVaultRef}}, which matches provision_agent_wallet's response shape (and
// the repo ships the services/etrid sidecar it proxies to). The local
// self-contained fallback implementation provision_wallet was removed in the
// 2026-09-14 dead-code sweep (unregistered and unreferenced).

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
        "internal_error",
        error.to_string(),
    )
}

/// Verify the agent exists and is owned by the requesting user.
fn require_agent_owner(
    state: &AppState,
    user: &AuthUser,
    agent_id: &str,
) -> Result<(), ApiError> {
    let conn = state.db.connect().map_err(internal)?;
    let owner: Option<String> = conn
        .query_row(
            "SELECT user_id FROM agents WHERE id = ?1",
            params![agent_id],
            |row| row.get(0),
        )
        .optional()
        .map_err(internal)?;
    match owner {
        Some(owner_id) if owner_id == user.user_id => Ok(()),
        Some(_) => Err(err(StatusCode::FORBIDDEN, "forbidden", "Agent does not belong to user")),
        None => Err(err(StatusCode::NOT_FOUND, "not_found", "Agent not found")),
    }
}

// ============================================================================
// Secrets
// ============================================================================

#[derive(Debug, Deserialize)]
struct SetSecretRequest {
    value: String,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    required: Option<bool>,
}

#[derive(Debug, Deserialize, Clone)]
struct SecretRefInput {
    name: String,
    key: String,
    #[serde(default)]
    required: bool,
}

#[derive(Debug, Deserialize)]
struct ResolveSecretsRequest {
    #[serde(default)]
    refs: Vec<SecretRefInput>,
    /// The bot needs these keys now: open the owner's approval for each that has to ask. Without it
    /// this is only a status check.
    #[serde(default)]
    ask: bool,
    /// The chat that needs them. The approval shows there, and the yes is for its next turn.
    #[serde(default)]
    session_id: Option<String>,
}

/// Names only: no field of this response ever carries a value. The shape is
/// frozen, additions only (Vault contract).
#[derive(Debug, Default, Serialize)]
struct ResolveSecretsResponse {
    /// Always empty. Kept so older clients, which read values from here, still
    /// parse the response and simply find none.
    secrets: Vec<Value>,
    /// Keys that are stored and usable. A key nobody set a rule for is listed
    /// here too, and is still not handed to the bot (`KeyAccess::NoRule`).
    ready: Vec<String>,
    /// Keys the owner has to say yes to: `{ key, approval_id, state }`. `approval_id` is null until
    /// someone asked (`state` "ask"). States: `HeldKey`.
    held: Vec<Value>,
    /// Keys in `ready` that nobody set a rule for: the bot doesn't get them until the owner does.
    needs_rule: Vec<String>,
    missing: Vec<String>,
    errors: Vec<String>,
}

/// The keys a turn hands to the bot's tool processes. Every turn that delivers
/// keys calls this, so the Vault access rules decide for all of them. A key that
/// asks is left out and only named. Call it only when the turn is about to run:
/// it spends a waiting yes.
pub(crate) fn bot_tool_secrets(
    db: &crate::db::DbHandle,
    user_id: &str,
    agent_id: &str,
    session_id: &str,
) -> TurnKeys {
    vault_items::keys_for_turn(db, user_id, agent_id, session_id, stored_bot_keys(db, user_id, agent_id))
}

/// Put a turn's keys on the gizzi prompt: the values as `toolSecrets`, and the names of the held
/// ones as `heldSecrets` with what gizzi needs to ask for them. Both stay in gizzi's memory for the
/// turn.
pub(crate) fn add_turn_keys(payload: &mut Value, keys: &TurnKeys, agent_id: &str, session_id: &str) {
    if !keys.values.is_empty() {
        payload["toolSecrets"] = Value::Object(keys.values.clone());
    }
    if !keys.held.is_empty() {
        payload["heldSecrets"] = json!({ "agentId": agent_id, "sessionId": session_id, "keys": keys.held });
    }
}

/// The bot's stored keys (`KEY` to value) for its own tool processes, or an
/// empty map unless `user_id` owns the bot. The result goes only into the
/// turn's in-memory `toolSecrets` field for gizzi: never into a response, a
/// session bag, `system`, `metadata` or a log line.
fn stored_bot_keys(
    db: &crate::db::DbHandle,
    user_id: &str,
    agent_id: &str,
) -> serde_json::Map<String, Value> {
    let rows = || -> rusqlite::Result<Vec<(String, String)>> {
        let conn = db.connect()?;
        let mut stmt = conn.prepare(
            "SELECT s.key, s.encrypted_value FROM agent_secrets s JOIN agents a ON a.id = s.agent_id
             WHERE s.agent_id = ?1 AND a.user_id = ?2 AND s.key NOT LIKE 'harness:%'",
        )?;
        let rows = stmt.query_map(params![agent_id, user_id], |r| Ok((r.get(0)?, r.get(1)?)))?;
        rows.collect()
    };
    rows()
        .unwrap_or_else(|error| {
            tracing::warn!(%agent_id, %error, "could not read the bot's keys; the turn runs without them");
            Vec::new()
        })
        .into_iter()
        .filter_map(|(key, sealed)| {
            let plain = crate::token_crypto::open(&sealed);
            (!plain.is_empty()).then(|| (key, Value::String(plain)))
        })
        .collect()
}

async fn set_secret(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    Path((agent_id, key)): Path<(String, String)>,
    Json(req): Json<SetSecretRequest>,
) -> Result<Response, ApiError> {
    require_agent_owner(&state, &user, &agent_id)?;

    if key.trim().is_empty() {
        return Err(err(StatusCode::BAD_REQUEST, "invalid_key", "Secret key cannot be empty"));
    }
    if key.starts_with(crate::agent_routes::HARNESS_KEY_PREFIX) {
        return Err(err(StatusCode::BAD_REQUEST, "invalid_key", "Provider keys and cloud sign-ins are saved with the bot's harness_config"));
    }

    if req.value.is_empty() {
        return Err(err(StatusCode::BAD_REQUEST, "empty_value", "Secret value cannot be empty"));
    }
    let sealed = crate::agent_gateway_routes::seal_strict(&req.value).ok_or_else(|| {
        err(StatusCode::SERVICE_UNAVAILABLE, "encryption_unavailable", "This computer could not make an encryption key, so the key was not saved.")
    })?;

    tokio::task::spawn_blocking({
        let db = state.db.clone();
        let agent_id = agent_id.clone();
        let key = key.clone();
        let name = req.name.clone();
        let description = req.description.clone();
        let required = req.required;
        let user_id = user.user_id.clone();
        move || {
            let mut conn = db.connect().map_err(internal)?;
            // The key and its Ask rule are one write: a new key never exists without a rule.
            // Replacing a key's value keeps the rule it has.
            let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate).map_err(internal)?;
            let id = uuid::Uuid::new_v4().to_string();
            tx.execute(
                "INSERT INTO agent_secrets (id, agent_id, user_id, name, key, encrypted_value, required, description, updated_at)
                 VALUES (?1, ?2, ?3, COALESCE(?4, ?5), ?5, ?6, COALESCE(?7, 0), ?8, CURRENT_TIMESTAMP)
                 ON CONFLICT(agent_id, key) DO UPDATE SET
                     name = COALESCE(?4, agent_secrets.name),
                     encrypted_value = excluded.encrypted_value,
                     required = COALESCE(?7, agent_secrets.required),
                     description = COALESCE(?8, agent_secrets.description),
                     updated_at = CURRENT_TIMESTAMP",
                params![id, agent_id, user_id, name, key, sealed, required.map(i32::from), description],
            )
            .map_err(internal)?;
            // Writes nothing when the key was already there: its row kept its own id.
            vault_items::ask_for_new_key(&tx, &user_id, &agent_id, &id).map_err(internal)?;
            tx.commit().map_err(internal)?;
            Ok::<_, ApiError>(())
        }
    })
    .await
    .map_err(|e| internal(e))??;

    Ok((StatusCode::NO_CONTENT, ()).into_response())
}

/// Remove a bot's key and its rules. A turn already running keeps the copy it got.
async fn delete_secret(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    Path((agent_id, key)): Path<(String, String)>,
) -> Result<Response, ApiError> {
    require_agent_owner(&state, &user, &agent_id)?;
    let mut conn = state.db.connect().map_err(internal)?;
    let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate).map_err(internal)?;
    // Provider keys and cloud sign-ins share the table and belong to the bot's harness_config.
    let row_id: Option<String> = tx
        .query_row(
            "SELECT id FROM agent_secrets WHERE agent_id = ?1 AND key = ?2 AND key NOT LIKE 'harness:%'",
            params![agent_id, key],
            |r| r.get(0),
        )
        .optional()
        .map_err(internal)?;
    let Some(row_id) = row_id else {
        return Err(err(StatusCode::NOT_FOUND, "not_found", "This bot has no key with this name"));
    };
    tx.execute("DELETE FROM agent_secrets WHERE id = ?1", params![row_id]).map_err(internal)?;
    vault_items::forget_key(&tx, &row_id).map_err(internal)?;
    tx.commit().map_err(internal)?;
    if let Err(error) = vault_items::close_asks(&state.db, &conn, &user.user_id, &format!("bot:{row_id}")) {
        tracing::warn!(%error, "a removed key's open approval could not be closed");
    }
    Ok(StatusCode::NO_CONTENT.into_response())
}

async fn resolve_agent_secrets(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    Path(agent_id): Path<String>,
    Json(req): Json<ResolveSecretsRequest>,
) -> Result<Response, ApiError> {
    require_agent_owner(&state, &user, &agent_id)?;

    if req.refs.is_empty() {
        return Ok(Json(ResolveSecretsResponse::default()).into_response());
    }

    let result = tokio::task::spawn_blocking({
        let db = state.db.clone();
        let agent_id = agent_id.clone();
        let refs = req.refs.clone();
        let user_id = user.user_id.clone();
        let session_id = req.session_id.clone().filter(|s| !s.is_empty() && s.len() <= 200);
        move || {
            let conn = db.connect().map_err(internal)?;
            let mut out = ResolveSecretsResponse::default();
            let check = if req.ask { vault_items::ask_for_key } else { vault_items::key_access };

            for r in refs {
                let sealed: Option<String> = conn
                    .query_row(
                        "SELECT encrypted_value FROM agent_secrets WHERE agent_id = ?1 AND key = ?2",
                        params![agent_id, r.key],
                        |row| row.get(0),
                    )
                    .optional()
                    .map_err(internal)?;

                match sealed {
                    Some(value) => {
                        // Opened only to check it is usable; dropped here.
                        if crate::token_crypto::open(&value).is_empty() {
                            if r.required {
                                out.missing.push(r.key.clone());
                            }
                            out.errors.push(format!("{}: could not decrypt", r.key));
                            continue;
                        }
                        // Provider keys and cloud sign-ins have no rule and are never handed over.
                        if r.key.starts_with(crate::agent_routes::HARNESS_KEY_PREFIX) {
                            out.ready.push(r.key);
                            continue;
                        }
                        match check(&db, &user_id, &agent_id, &r.key, session_id.as_deref()) {
                            Ok(KeyAccess::Held(why, approval_id)) => out.held.push(json!({ "key": r.key, "approval_id": approval_id, "state": why })),
                            Ok(KeyAccess::NoRule) => {
                                out.needs_rule.push(r.key.clone());
                                out.ready.push(r.key);
                            }
                            Ok(_) => out.ready.push(r.key),
                            Err(error) => {
                                tracing::warn!(%agent_id, %error, "could not check a key's rule");
                                out.errors.push(format!("{}: could not check its rule", r.key));
                            }
                        }
                    }
                    None => {
                        if r.required {
                            out.missing.push(r.key);
                        }
                    }
                }
            }
            Ok::<_, ApiError>(out)
        }
    })
    .await
    .map_err(|e| internal(e))??;

    Ok(Json(result).into_response())
}

// ============================================================================
// Identity channels
// ============================================================================

#[derive(Debug, Serialize)]
struct IdentityChannelsResponse {
    agent_id: String,
    email: Option<Value>,
    phone: Option<Value>,
    wallet: Option<Value>,
}

async fn get_identity_channels(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    Path(agent_id): Path<String>,
) -> Result<Response, ApiError> {
    require_agent_owner(&state, &user, &agent_id)?;

    let row = tokio::task::spawn_blocking({
        let db = state.db.clone();
        let agent_id = agent_id.clone();
        move || {
            let conn = db.connect().map_err(internal)?;
            let row = conn
                .query_row(
                    "SELECT email_address, email_provider, email_send_enabled, email_receive_enabled,
                            phone_number, phone_provider, phone_voice_enabled, phone_sms_enabled,
                            wallet_address, wallet_provider, wallet_chain_id, wallet_allowed_methods
                     FROM agent_identity_channels
                     WHERE agent_id = ?1",
                    params![agent_id],
                    |row| {
                        Ok(IdentityChannelsResponse {
                            agent_id: agent_id.clone(),
                            email: if row.get::<_, Option<String>>(0)?.is_some() {
                                Some(json!({
                                    "address": row.get::<_, Option<String>>(0)?,
                                    "provider": row.get::<_, Option<String>>(1)?,
                                    "sendEnabled": row.get::<_, i32>(2)? != 0,
                                    "receiveEnabled": row.get::<_, i32>(3)? != 0,
                                }))
                            } else {
                                None
                            },
                            phone: if row.get::<_, Option<String>>(4)?.is_some() {
                                Some(json!({
                                    "number": row.get::<_, Option<String>>(4)?,
                                    "provider": row.get::<_, Option<String>>(5)?,
                                    "voiceEnabled": row.get::<_, i32>(6)? != 0,
                                    "smsEnabled": row.get::<_, i32>(7)? != 0,
                                }))
                            } else {
                                None
                            },
                            wallet: if row.get::<_, Option<String>>(8)?.is_some() {
                                Some(json!({
                                    "address": row.get::<_, Option<String>>(8)?,
                                    "provider": row.get::<_, Option<String>>(9)?,
                                    "chainId": row.get::<_, Option<String>>(10)?,
                                    "allowedMethods": row.get::<_, Option<String>>(11)?,
                                }))
                            } else {
                                None
                            },
                        })
                    },
                )
                .optional()
                .map_err(internal)?;
            Ok::<_, ApiError>(row)
        }
    })
    .await
    .map_err(|e| internal(e))??;

    match row {
        Some(r) => Ok(Json(r).into_response()),
        None => Ok(Json(IdentityChannelsResponse {
            agent_id,
            email: None,
            phone: None,
            wallet: None,
        })
        .into_response()),
    }
}

#[derive(Debug, Serialize)]
struct ProvisionPhoneResponse {
    number: String,
    provider: &'static str,
}

async fn provision_phone(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    Path(agent_id): Path<String>,
) -> Result<Response, ApiError> {
    require_agent_owner(&state, &user, &agent_id)?;

    let pool = std::env::var("ALLTERNIT_BOT_PHONE_POOL")
        .ok()
        .filter(|s| !s.is_empty())
        .ok_or_else(|| {
            err(
                StatusCode::NOT_IMPLEMENTED,
                "phone_pool_not_configured",
                "ALLTERNIT_BOT_PHONE_POOL is not configured.",
            )
        })?;

    let numbers: Vec<String> = pool.split(',').map(|s| s.trim().to_string()).collect();
    if numbers.is_empty() {
        return Err(err(
            StatusCode::NOT_IMPLEMENTED,
            "phone_pool_empty",
            "ALLTERNIT_BOT_PHONE_POOL is empty.",
        ));
    }

    let number = tokio::task::spawn_blocking({
        let db = state.db.clone();
        let agent_id = agent_id.clone();
        let user_id = user.user_id.clone();
        let numbers = numbers.clone();
        move || {
            let conn = db.connect().map_err(internal)?;
            // Allocate the first number in the pool not already assigned to another agent.
            let mut stmt = conn
                .prepare("SELECT phone_number FROM agent_identity_channels WHERE phone_number IS NOT NULL")
                .map_err(internal)?;
            let assigned: std::collections::HashSet<String> = stmt
                .query_map([], |row| row.get::<_, String>(0))
                .map_err(internal)?
                .collect::<rusqlite::Result<_>>()
                .map_err(internal)?;

            let chosen = numbers
                .into_iter()
                .find(|n| !assigned.contains(n))
                .ok_or_else(|| err(StatusCode::CONFLICT, "phone_pool_exhausted", "Phone number pool is exhausted"))?;

            let id = uuid::Uuid::new_v4().to_string();
            conn.execute(
                "INSERT INTO agent_identity_channels (id, agent_id, user_id, phone_number, phone_provider, phone_voice_enabled, phone_sms_enabled, updated_at)
                 VALUES (?1, ?2, ?3, ?4, 'vapi', 1, 1, CURRENT_TIMESTAMP)
                 ON CONFLICT(agent_id) DO UPDATE SET
                     phone_number = excluded.phone_number,
                     phone_provider = excluded.phone_provider,
                     phone_voice_enabled = excluded.phone_voice_enabled,
                     phone_sms_enabled = excluded.phone_sms_enabled,
                     updated_at = CURRENT_TIMESTAMP",
                params![id, agent_id, user_id, chosen],
            )
            .map_err(internal)?;
            Ok::<_, ApiError>(chosen)
        }
    })
    .await
    .map_err(|e| internal(e))??;

    Ok(Json(ProvisionPhoneResponse { number, provider: "vapi" }).into_response())
}

// ============================================================================
// Cross-surface bridge
// ============================================================================

#[derive(Debug, Deserialize)]
struct BridgeSessionRequest {
    target_surface: String,
    payload: Value,
}

async fn bridge_session(
    Extension(_user): Extension<AuthUser>,
    Path(session_id): Path<String>,
    Json(req): Json<BridgeSessionRequest>,
) -> impl IntoResponse {
    info!(
        session_id = %session_id,
        target_surface = %req.target_surface,
        "Cross-surface bridge requested"
    );

    (
        StatusCode::ACCEPTED,
        Json(json!({
            "session_id": session_id,
            "target_surface": req.target_surface,
            "status": "bridged",
            "payload": req.payload,
        })),
    )
}

#[cfg(test)]
mod secret_value_tests {
    use super::*;
    use tower::ServiceExt;

    const VALUE: &str = "made-up-value-do-not-leak-1234";

    fn user(id: &str) -> AuthUser {
        AuthUser {
            user_id: id.to_string(),
            email: None,
            name: None,
            avatar_url: None,
            tenant_id: None,
            organization_id: None,
            organization_role: None,
            organization_slug: None,
        }
    }

    async fn state_with_key(temp: &std::path::Path) -> Arc<AppState> {
        let state = crate::test_helpers::app_state(temp).await;
        let conn = state.db.connect().unwrap();
        conn.execute(
            "INSERT INTO agents (id, user_id, name, model, provider, is_bot) VALUES ('b1', 'u1', 'Ada', 'm', 'p', 1)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO agent_secrets (id, agent_id, user_id, name, key, encrypted_value) VALUES ('s1', 'b1', 'u1', 'Demo', 'DEMO_API_KEY', ?1)",
            params![crate::token_crypto::seal(VALUE)],
        )
        .unwrap();
        // A provider key is in the same table, and is not one of the bot's tool keys.
        conn.execute(
            "INSERT INTO agent_secrets (id, agent_id, user_id, name, key, encrypted_value) VALUES ('s2', 'b1', 'u1', 'P', 'harness:byok.openai.apiKey', ?1)",
            params![crate::token_crypto::seal("made-up-provider-value")],
        )
        .unwrap();
        state
    }

    async fn resolve(state: Arc<AppState>, as_user: &str) -> (StatusCode, String) {
        let body = json!({ "refs": [
            { "name": "Demo", "key": "DEMO_API_KEY", "required": true },
            { "name": "Gone", "key": "GONE_KEY", "required": true },
            { "name": "Optional", "key": "OPTIONAL_KEY" },
        ] });
        let response = photon_router()
            .with_state(state)
            .oneshot(
                axum::http::Request::builder()
                    .method("POST")
                    .uri("/agents/b1/secrets/resolve")
                    .header("content-type", "application/json")
                    .extension(user(as_user))
                    .body(axum::body::Body::from(body.to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();
        let status = response.status();
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX).await.unwrap();
        (status, String::from_utf8(bytes.to_vec()).unwrap())
    }

    #[tokio::test]
    async fn resolve_returns_names_and_never_a_value() {
        let temp = tempfile::tempdir().unwrap();
        let state = state_with_key(temp.path()).await;
        let (status, text) = resolve(state.clone(), "u1").await;
        assert_eq!(status, StatusCode::OK);
        assert!(!text.contains(VALUE));
        assert_eq!(
            serde_json::from_str::<Value>(&text).unwrap(),
            json!({ "secrets": [], "ready": ["DEMO_API_KEY"], "held": [], "needs_rule": ["DEMO_API_KEY"], "missing": ["GONE_KEY"], "errors": [] })
        );
        let (status, text) = resolve(state, "u2").await;
        assert_eq!(status, StatusCode::FORBIDDEN);
        assert!(!text.contains(VALUE));
    }

    /// PUT, and POST from older web builds; the label is kept when only a value is sent.
    #[tokio::test]
    async fn a_key_can_be_replaced_with_put_or_post() {
        let temp = tempfile::tempdir().unwrap();
        let state = state_with_key(temp.path()).await;
        for (method, value) in [("PUT", "made-up-put-value"), ("POST", "made-up-post-value")] {
            let response = photon_router()
                .with_state(state.clone())
                .oneshot(
                    axum::http::Request::builder()
                        .method(method)
                        .uri("/agents/b1/secrets/DEMO_API_KEY")
                        .header("content-type", "application/json")
                        .extension(user("u1"))
                        .body(axum::body::Body::from(json!({ "value": value }).to_string()))
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(response.status(), StatusCode::NO_CONTENT, "{method}");
            let (name, sealed): (String, String) = state
                .db
                .connect()
                .unwrap()
                .query_row("SELECT name, encrypted_value FROM agent_secrets WHERE agent_id = 'b1' AND key = 'DEMO_API_KEY'", [], |r| Ok((r.get(0)?, r.get(1)?)))
                .unwrap();
            assert_eq!((name.as_str(), crate::token_crypto::open(&sealed).as_str()), ("Demo", value));
        }
    }

    /// The lookup behind the rule check (`vault_items` tests cover the rules).
    #[tokio::test]
    async fn only_the_owner_turn_gets_the_keys() {
        let temp = tempfile::tempdir().unwrap();
        let state = state_with_key(temp.path()).await;
        assert_eq!(stored_bot_keys(&state.db, "u1", "b1")["DEMO_API_KEY"], VALUE);
        assert!(stored_bot_keys(&state.db, "u2", "b1").is_empty());
        assert!(stored_bot_keys(&state.db, "u1", "other").is_empty());
    }
}
