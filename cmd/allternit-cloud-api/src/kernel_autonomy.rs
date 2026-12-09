//! The stored kernel autonomy level for the cloud kernel (CONTRACT.md 4.2, 4.4; Shell IA step
//! D2-15d-cloud). The same contract as allternit-api's `authority::autonomy` (D2-15d) on the
//! Desktop runtime, kept in cloud-api's own Postgres (`kernel_autonomy`, migration 178).
//!
//! UI labels: Ask first / Balanced / Hands-off = `ask_first` / `ask_risky` / `full`.
//!
//! * **Where it applies.** [`crate::kernel::check`] reads it per call for the tools cloud-api runs
//!   itself (chats with no computer, MCP edge, meetings). A person's Desktop or cloud computer
//!   keeps its own level in its own store; this one never reaches it.
//! * **Default.** No row, or any store error, reads as `ask_first` (the safe side).
//!   [`level_for`] is what `check` uses.
//! * **Human-only classes.** money, client_message, deploy, secret_new_host and irreversible are
//!   `HumanOnly` in `class_rule` before the level is looked at, so no level here can make them
//!   run without a token a person approved. Deploys always ask.
//! * **Who may change it.** `PUT /api/v1/kernel/autonomy` takes a person's signed-in Clerk session
//!   only: the same two gates as the phone's kernel approval resolve
//!   ([`crate::routes::kernel_relay::machine_marker`], then a session that is not an API key). A
//!   run, agent, internal-service, MCP-client or runtime credential, or an `allternit_*` API key,
//!   gets 403 `person_required` and nothing changes.
//! * **Consent receipt first.** A change is one transaction: take the chain lock, append the
//!   consent receipt to the caller's chain ([`crate::kernel::append_in_tx`]), upsert the row that
//!   points at it, commit. No receipt (no `ALLTERNIT_KERNEL_SEED`, store down), no change. The
//!   receipt uses the `approval` kind (CONTRACT.md 11.2 has no `consent` kind) with
//!   `event: "consent"`, decision `consent` and schema [`CONSENT_SCHEMA_ID`], as allternit-api.
//! * **Presence.** `x-allternit-presence-proof` is optional: whether it came is recorded on the
//!   receipt and the row, never required.
//!
//! `GET /api/v1/kernel/autonomy` answers `{ ok, level, set_at, consent_receipt_id }` for any
//! caller of the account (Clerk session or API key); `ask_first` with nulls when nothing is stored.

use std::sync::Arc;

use allternit_authority::policy::is_human_only;
use allternit_authority::{ActionClass, AuthorityError, AutonomyLevel};
use axum::{
    body::Bytes,
    extract::State,
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::get,
    Json, Router,
};
use chrono::{DateTime, SecondsFormat, SubsecRound, Utc};
use serde_json::{json, Value};
use sqlx::PgPool;

use crate::error::ApiError;
use crate::kernel::{self, KernelKey, ReceiptIn, DEFAULT_TENANT};
use crate::ApiState;

pub const PATH: &str = "/api/v1/kernel/autonomy";
/// `schema_id` of the consent receipt a level change writes (the same as allternit-api).
pub const CONSENT_SCHEMA_ID: &str = "allternit.os.AutonomyConsentV1";
/// `kernel_receipts.run_id` of a consent receipt (a column, not the chain key).
const CONSENT_RUN_ID: &str = "kernel:autonomy";
/// The level when nothing is stored (CONTRACT.md 4.4).
pub const DEFAULT_LEVEL: AutonomyLevel = AutonomyLevel::AskFirst;
/// The header Desktop's user-presence proof comes in (allternit-api `authority::presence`).
pub const PRESENCE_PROOF_HEADER: &str = "x-allternit-presence-proof";

pub fn routes() -> Router<Arc<ApiState>> {
    Router::new().route(PATH, get(get_handler).put(put_handler))
}

/// `ask_first`, `ask_risky` or `full`.
pub fn level_str(level: AutonomyLevel) -> &'static str {
    match level {
        AutonomyLevel::AskFirst => "ask_first",
        AutonomyLevel::AskRisky => "ask_risky",
        AutonomyLevel::Full => "full",
    }
}

pub fn parse_level(s: &str) -> Option<AutonomyLevel> {
    match s.trim() {
        "ask_first" => Some(AutonomyLevel::AskFirst),
        "ask_risky" => Some(AutonomyLevel::AskRisky),
        "full" => Some(AutonomyLevel::Full),
        _ => None,
    }
}

/// What GET and PUT answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AutonomyState {
    pub level: &'static str,
    pub set_at: Option<String>,
    pub consent_receipt_id: Option<String>,
}

impl AutonomyState {
    fn default_level() -> Self {
        Self { level: level_str(DEFAULT_LEVEL), set_at: None, consent_receipt_id: None }
    }
}

/// RFC 3339, whole seconds, `Z`: the same text allternit-api answers.
fn ts(t: DateTime<Utc>) -> String {
    t.to_rfc3339_opts(SecondsFormat::Secs, true)
}

/// The stored row for `user_id` (tenant `default`), or `None`. A level that does not parse reads
/// as no row (the CHECK constraint makes that unreachable; fail toward `ask_first` anyway).
pub async fn read<'e, E>(conn: E, user_id: &str) -> Result<Option<AutonomyState>, sqlx::Error>
where
    E: sqlx::PgExecutor<'e>,
{
    let row: Option<(String, DateTime<Utc>, String)> = sqlx::query_as(
        "SELECT level, set_at, consent_receipt_id FROM kernel_autonomy WHERE owner_user_id = $1 AND tenant = $2",
    )
    .bind(user_id)
    .bind(DEFAULT_TENANT)
    .fetch_optional(conn)
    .await?;
    Ok(row.and_then(|(level, set_at, rid)| {
        parse_level(&level).map(|l| AutonomyState { level: level_str(l), set_at: Some(ts(set_at)), consent_receipt_id: Some(rid) })
    }))
}

/// The level [`crate::kernel::check`] applies for `principal`. No row is `ask_first`; any store
/// error (migration 178 not applied, Postgres down) is `ask_first`, warned once per process.
/// A principal that is not a person (`platform:<project>`) never has a row.
pub async fn level_for(db: &PgPool, principal: &str) -> AutonomyLevel {
    match read(db, principal).await {
        Ok(Some(s)) => parse_level(s.level).unwrap_or(DEFAULT_LEVEL),
        Ok(None) => DEFAULT_LEVEL,
        Err(e) => {
            static WARNED: std::sync::Once = std::sync::Once::new();
            WARNED.call_once(|| tracing::warn!(error = %e, "kernel autonomy: store read failed, using ask_first"));
            DEFAULT_LEVEL
        }
    }
}

/// The five classes no level touches, for the receipt (what the person consented to keep asking).
fn human_only_classes() -> Vec<&'static str> {
    use ActionClass::*;
    let all = [
        (Money, "money"),
        (ClientMessage, "client_message"),
        (Deploy, "deploy"),
        (SecretNewHost, "secret_new_host"),
        (Irreversible, "irreversible"),
    ];
    all.into_iter().filter(|(c, _)| is_human_only(*c)).map(|(_, n)| n).collect()
}

/// A person's level change. The caller has already proven a person's session.
pub struct Change<'a> {
    pub user_id: &'a str,
    pub level: AutonomyLevel,
    /// Which person proof passed: `session` (a Clerk session) on cloud-api.
    pub person_proof: &'a str,
    /// Whether an `x-allternit-presence-proof` header came with the PUT (recorded, not required).
    pub presence_proof: bool,
}

/// Write the consent receipt, then the level, in one transaction. Any receipt failure (broken
/// store, missing table) returns the error and stores nothing.
pub async fn set_with_consent(db: &PgPool, key: &KernelKey, change: Change<'_>, now: DateTime<Utc>) -> Result<AutonomyState, sqlx::Error> {
    // Whole seconds, so what PUT answers and what GET reads back are the same text.
    let now = now.trunc_subsecs(0);
    let mut tx = db.begin().await?;
    // Hold the chain lock across the read, so two changes at once record the right `from`.
    kernel::lock_chain(&mut *tx, change.user_id).await?;
    let from = read(&mut *tx, change.user_id).await?.map(|s| s.level).unwrap_or(level_str(DEFAULT_LEVEL));
    let to = level_str(change.level);
    let receipt_id = kernel::append_in_tx(
        &mut *tx,
        key,
        ReceiptIn {
            run_id: CONSENT_RUN_ID,
            principal: change.user_id,
            kind: "approval",
            schema_id: CONSENT_SCHEMA_ID,
            decision: "consent",
            payload: json!({
                "event": "consent", "subject": "autonomy_level", "from": from, "to": to,
                "caller_kind": "human", "person_proof": change.person_proof,
                "presence_proof": change.presence_proof,
                "human_only_classes": human_only_classes(),
            }),
            idempotency_key: None,
        },
    )
    .await?;
    sqlx::query(
        "INSERT INTO kernel_autonomy (owner_user_id, tenant, level, consent_receipt_id, presence_proof, set_at)
         VALUES ($1, $2, $3, $4, $5, $6)
         ON CONFLICT (owner_user_id, tenant) DO UPDATE SET
           level = EXCLUDED.level, consent_receipt_id = EXCLUDED.consent_receipt_id,
           presence_proof = EXCLUDED.presence_proof, set_at = EXCLUDED.set_at",
    )
    .bind(change.user_id)
    .bind(DEFAULT_TENANT)
    .bind(to)
    .bind(&receipt_id)
    .bind(change.presence_proof)
    .bind(now)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(AutonomyState { level: to, set_at: Some(ts(now)), consent_receipt_id: Some(receipt_id) })
}

fn ok(s: AutonomyState) -> Response {
    (StatusCode::OK, Json(json!({ "ok": true, "level": s.level, "set_at": s.set_at, "consent_receipt_id": s.consent_receipt_id }))).into_response()
}

fn refuse(code: StatusCode, why: &str) -> Response {
    (code, Json(json!({ "ok": false, "error": why }))).into_response()
}

/// The same shape as allternit-api's kernel errors: `{ ok: false, error: AuthorityError }`.
fn unavailable(message: String) -> Response {
    (StatusCode::SERVICE_UNAVAILABLE, Json(json!({ "ok": false, "error": AuthorityError::kernel_unavailable(message) }))).into_response()
}

/// Any caller of the account: a Clerk session or an `allternit_*` API key.
async fn account_user(state: &ApiState, headers: &HeaderMap) -> Result<String, ApiError> {
    // Tests stand in for a Clerk session with this header; compiled out of every non-test build
    // (same pattern as connections::session_user).
    #[cfg(test)]
    if let Some(id) = headers.get("x-test-session-user").and_then(|v| v.to_str().ok()) {
        return Ok(id.to_string());
    }
    Ok(crate::auth::resolve_user(&state.db, headers).await?.id)
}

/// `GET /api/v1/kernel/autonomy`: `{ ok, level, set_at, consent_receipt_id }`; `ask_first` with
/// nulls when nothing is stored.
async fn get_handler(State(state): State<Arc<ApiState>>, headers: HeaderMap) -> Response {
    let user = match account_user(&state, &headers).await {
        Ok(u) => u,
        Err(e) => return e.into_response(),
    };
    match read(&state.db, &user).await {
        Ok(s) => ok(s.unwrap_or_else(AutonomyState::default_level)),
        Err(e) => {
            tracing::error!("kernel autonomy: read failed: {e}");
            refuse(StatusCode::SERVICE_UNAVAILABLE, "store_unavailable")
        }
    }
}

/// `PUT /api/v1/kernel/autonomy` `{ "level": "ask_first" | "ask_risky" | "full" }`. A person's
/// Clerk session only; consent receipt first.
async fn put_handler(State(state): State<Arc<ApiState>>, headers: HeaderMap, body: Bytes) -> Response {
    // 1. Never a machine credential, whatever else it carries.
    if let Some(reason) = crate::routes::kernel_relay::machine_marker(&headers) {
        tracing::warn!(reason, "kernel autonomy: refused a level change without a person's session");
        return refuse(StatusCode::FORBIDDEN, "person_required");
    }
    // 2. A person's Clerk session. An API key is a machine: 403. No sign-in at all: 401.
    let user = match crate::routes::connections::session_user(&state, &headers).await {
        Ok(u) => u,
        Err(ApiError::Forbidden(_)) => {
            tracing::warn!("kernel autonomy: refused a level change from an API key");
            return refuse(StatusCode::FORBIDDEN, "person_required");
        }
        Err(e) => return e.into_response(),
    };
    let Some(level) = serde_json::from_slice::<Value>(&body).ok().and_then(|b| b.get("level").and_then(Value::as_str).and_then(parse_level)) else {
        return refuse(StatusCode::BAD_REQUEST, "invalid_body");
    };
    // 3. No kernel key, no receipt, no change.
    let key = match kernel::key_from_env() {
        Ok(k) => k,
        Err(e) => return unavailable(format!("kernel autonomy key: {e}")),
    };
    let presence_proof = headers.get(PRESENCE_PROOF_HEADER).and_then(|v| v.to_str().ok()).is_some_and(|v| !v.trim().is_empty());
    let change = Change { user_id: &user, level, person_proof: "session", presence_proof };
    match set_with_consent(&state.db, &key, change, Utc::now()).await {
        Ok(s) => ok(s),
        Err(e) => {
            tracing::error!("kernel autonomy: change not stored: {e}");
            unavailable(format!("kernel autonomy write: {e}"))
        }
    }
}

#[cfg(test)]
#[path = "kernel_autonomy_tests.rs"]
mod tests;
