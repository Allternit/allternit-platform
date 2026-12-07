//! A person's own cloud kernel receipts, for the phones (Shell IA D2-16k).
//!
//! cloud-api writes receipts to `kernel_receipts` ([`crate::kernel::append`]): approval relay
//! hops, policy checks for chats with no computer, cloud approval resolves, phone holds and
//! autonomy consent. The phones call only the cloud, so this is where they list them. The shape
//! matches allternit-api's `GET /api/v1/kernel/receipts` and `/verify` (`authority::routes`,
//! `authority::audit::{list, verify_chain}`), so Desktop and phone clients read one shape.
//!
//! | Route | Caller | What |
//! |---|---|---|
//! | `GET /api/v1/kernel/relay/receipts?limit=N&before=IDX` | Clerk session only | the caller's own receipts, newest first (limit 50 by default, 200 at most) |
//! | `GET /api/v1/kernel/relay/receipts/verify` | Clerk session only | recompute every hash, link and signature of the caller's chain |
//!
//! **Who.** The same gates as `kernel_relay`'s phone routes: a run, agent, internal-service,
//! MCP-client or runtime credential gets 403 `person_required` before anything is read; an API
//! key gets 403 `person_required`; no sign-in gets 401. Rows are always the caller's own chain
//! (`principal` = their user id, tenant `default`). Read-only.
//!
//! **Differences from allternit-api.** cloud-api's rows have no stored `payload_hash` (the row
//! hash covers the payload itself, see [`crate::kernel`]), so `payload_hash` here is computed:
//! `sha256:` + hex SHA-256 of the stored canonical payload text, the same definition. Each row
//! also carries `action` (see [`action_of`]; for receipts with only a request id, the owner's `kernel_approval_relay` row's `actionSummary`) and the page carries `next_before`.

use std::collections::HashMap;
use std::sync::Arc;

use axum::{
    extract::{Query, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::get,
    Json, Router,
};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use chrono::{DateTime, SecondsFormat, Utc};
use ed25519_dalek::{Signature, Verifier, VerifyingKey};
use serde::Deserialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use sqlx::PgPool;

use crate::error::ApiError;
use crate::kernel::{canonical, DEFAULT_TENANT, GENESIS_HASH};
use crate::ApiState;

pub const RECEIPTS_PATH: &str = "/api/v1/kernel/relay/receipts";
pub const VERIFY_PATH: &str = "/api/v1/kernel/relay/receipts/verify";
pub const DEFAULT_LIMIT: i64 = 50;
pub const MAX_LIMIT: i64 = 200;
/// `schema_id` of an autonomy consent receipt (`kernel_autonomy`, platform #3792).
const CONSENT_SCHEMA_ID: &str = "allternit.os.AutonomyConsentV1";
/// How many previous-key receipt ids the verify report names.
const PREVIOUS_KEY_IDS: usize = 5;

pub fn routes() -> Router<Arc<ApiState>> {
    Router::new().route(RECEIPTS_PATH, get(list)).route(VERIFY_PATH, get(verify))
}

fn err(status: StatusCode, code: &str, message: &str) -> Response {
    (status, Json(json!({ "ok": false, "error": { "code": code, "message": message } }))).into_response()
}

fn sha256_tagged(bytes: &[u8]) -> String {
    format!("sha256:{}", hex::encode(Sha256::digest(bytes)))
}

/// The caller's user id, or the refusal: machine credential or API key = 403 `person_required`,
/// no sign-in = 401.
async fn person(state: &ApiState, headers: &HeaderMap) -> Result<String, Response> {
    if let Some(reason) = super::kernel_relay::machine_marker(headers) {
        tracing::info!(reason, "kernel receipts: refused a caller without a person's session");
        return Err(err(StatusCode::FORBIDDEN, "person_required", "only a person's signed-in session can read receipts"));
    }
    match super::connections::session_user(state, headers).await {
        Ok(u) => Ok(u),
        Err(ApiError::Forbidden(_)) => Err(err(StatusCode::FORBIDDEN, "person_required", "only a person's signed-in session can read receipts")),
        Err(e) => Err(e.into_response()),
    }
}

#[derive(Deserialize, Default)]
pub(crate) struct ListQuery {
    #[serde(default)]
    pub limit: Option<i64>,
    /// Return rows older than this `idx` (paging, newest first).
    #[serde(default)]
    pub before: Option<i64>,
}

/// One stored row, as read for listing and verifying.
#[derive(sqlx::FromRow)]
struct Row {
    receipt_id: String,
    run_id: String,
    idx: i64,
    domain: String,
    kind: String,
    schema_id: String,
    schema_version: String,
    payload: String,
    decision: String,
    prev_hash: String,
    hash: String,
    signature: String,
    key_id: String,
    signer_pub: String,
    created_at: DateTime<Utc>,
}

const SELECT_ROW: &str = "SELECT receipt_id, run_id, idx, domain, kind, schema_id, schema_version, payload, decision,
        prev_hash, hash, signature, key_id, signer_pub, created_at FROM kernel_receipts";

fn non_empty(v: &Value) -> Option<&str> {
    v.as_str().map(str::trim).filter(|s| !s.is_empty())
}

/// The action a receipt is about, read from the payload schemas cloud-api writes. `None` when the
/// payload names none (relay hops and cloud resolves carry only a request id; `list_rows` then
/// fills it from the owner's relay row, see [`relay_summaries`]): never guessed.
/// * `allternit.os.PolicyCheck` (`kind` `check`): the tool, e.g. `send_invoice`.
/// * `allternit.os.ApprovalHold` (`hold_resolved`): the hold's effect, e.g. `pay`.
/// * `allternit.os.AutonomyConsentV1` (#3792): `autonomy_level: <from> → <to>`.
pub fn action_of(schema_id: &str, payload: &Value) -> Option<String> {
    if schema_id == CONSENT_SCHEMA_ID || non_empty(&payload["subject"]) == Some("autonomy_level") {
        let subject = non_empty(&payload["subject"]).unwrap_or("autonomy_level");
        return match (non_empty(&payload["from"]), non_empty(&payload["to"])) {
            (Some(from), Some(to)) => Some(format!("{subject}: {from} → {to}")),
            (None, Some(to)) => Some(format!("{subject}: {to}")),
            _ => Some(subject.to_string()),
        };
    }
    non_empty(&payload["tool"]).or_else(|| non_empty(&payload["effect"])).map(str::to_string)
}

/// `relay` maps request id -> the relay row's `kernel.actionSummary` (see [`relay_summaries`]); it
/// fills `action` only when the payload itself names none.
fn row_json(r: &Row, relay: &HashMap<String, String>) -> Value {
    let payload: Value = serde_json::from_str(&r.payload).unwrap_or(Value::Null);
    let action = action_of(&r.schema_id, &payload).or_else(|| non_empty(&payload["request_id"]).and_then(|id| relay.get(id).cloned()));
    json!({
        "receipt_id": r.receipt_id, "run_id": r.run_id, "idx": r.idx, "kind": r.kind, "decision": r.decision,
        "schema_id": r.schema_id, "action": action, "payload": payload,
        "payload_hash": sha256_tagged(r.payload.as_bytes()), "prev_hash": r.prev_hash, "hash": r.hash,
        "signature": r.signature, "key_id": r.key_id,
        "created_at": r.created_at.to_rfc3339_opts(SecondsFormat::Millis, true),
    })
}

/// One batch query per page: the owner's relay rows for the request ids the page's receipts carry
/// but whose payload names no action (relay hops and resolves). Maps request id to the non-empty
/// `kernel.actionSummary`. A request id with no row of the owner's is simply absent.
async fn relay_summaries(db: &PgPool, owner: &str, rows: &[Row]) -> Result<HashMap<String, String>, sqlx::Error> {
    let ids: Vec<String> = rows
        .iter()
        .filter_map(|r| {
            let payload: Value = serde_json::from_str(&r.payload).ok()?;
            if action_of(&r.schema_id, &payload).is_some() {
                return None;
            }
            non_empty(&payload["request_id"]).map(str::to_string)
        })
        .collect();
    if ids.is_empty() {
        return Ok(HashMap::new());
    }
    let found: Vec<(String, String)> = sqlx::query_as(
        "SELECT DISTINCT ON (request_id) request_id, btrim(kernel->>'actionSummary') FROM kernel_approval_relay
         WHERE owner_user_id = $1 AND request_id = ANY($2) AND btrim(coalesce(kernel->>'actionSummary', '')) <> ''
         ORDER BY request_id, created_at DESC",
    )
    .bind(owner)
    .bind(&ids)
    .fetch_all(db)
    .await?;
    Ok(found.into_iter().collect())
}

/// The owner's receipts, newest first, and the cursor for the next page (`None` = no more).
pub(crate) async fn list_rows(db: &PgPool, owner: &str, q: &ListQuery) -> Result<(Vec<Value>, Option<i64>), sqlx::Error> {
    let limit = q.limit.unwrap_or(DEFAULT_LIMIT).clamp(1, MAX_LIMIT);
    let rows: Vec<Row> = sqlx::query_as(&format!("{SELECT_ROW} WHERE principal = $1 AND tenant = $2 AND idx < $3 ORDER BY idx DESC LIMIT $4"))
        .bind(owner)
        .bind(DEFAULT_TENANT)
        .bind(q.before.unwrap_or(i64::MAX))
        .bind(limit)
        .fetch_all(db)
        .await?;
    let next = (rows.len() as i64 == limit).then(|| rows.last().map(|r| r.idx)).flatten().filter(|i| *i > 0);
    let relay = relay_summaries(db, owner, &rows).await?;
    Ok((rows.iter().map(|r| row_json(r, &relay)).collect(), next))
}

/// `GET /api/v1/kernel/relay/receipts`.
async fn list(State(state): State<Arc<ApiState>>, headers: HeaderMap, Query(q): Query<ListQuery>) -> Response {
    list_for(&state, &headers, q).await
}

pub(crate) async fn list_for(state: &ApiState, headers: &HeaderMap, q: ListQuery) -> Response {
    let owner = match person(state, headers).await {
        Ok(u) => u,
        Err(r) => return r,
    };
    match list_rows(&state.db, &owner, &q).await {
        Ok((receipts, next_before)) => {
            (StatusCode::OK, Json(json!({ "ok": true, "body": { "receipts": receipts, "next_before": next_before } }))).into_response()
        }
        Err(e) => {
            tracing::error!("kernel receipts: list failed: {e}");
            err(StatusCode::SERVICE_UNAVAILABLE, "kernel_unavailable", "kernel receipt log unavailable")
        }
    }
}

/// Why a row failed (the same names as allternit-api's `audit::BadReason`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BadReason {
    /// Recomputing the row hash gives a different value, or the `kind` / `decision` columns differ
    /// from the hashed payload (a field was edited).
    HashMismatch,
    /// `idx` or `prev_hash` does not follow the previous row, or the chain starts wrong.
    BrokenLink,
    /// The signature does not verify against the row's own signer key, or that key does not match `key_id`.
    BadSignature,
}

impl BadReason {
    pub fn as_str(self) -> &'static str {
        match self {
            BadReason::HashMismatch => "hash_mismatch",
            BadReason::BrokenLink => "broken_link",
            BadReason::BadSignature => "bad_signature",
        }
    }
}

/// One row on its own. `Ok(true)` = valid and signed by the current key (or the current key is
/// unknown), `Ok(false)` = valid but signed by a previous key.
fn check_row(r: &Row, current_kid: Option<&str>) -> Result<bool, BadReason> {
    let payload: Value = serde_json::from_str(&r.payload).map_err(|_| BadReason::HashMismatch)?;
    // `append` writes kind and decision into the payload; the columns must say the same.
    if payload["kind"].as_str() != Some(r.kind.as_str()) || payload["decision"].as_str() != Some(r.decision.as_str()) {
        return Err(BadReason::HashMismatch);
    }
    let want = sha256_tagged(
        canonical(&json!({
            "run_id": r.run_id, "idx": r.idx, "domain": r.domain, "schema_id": r.schema_id,
            "schema_version": r.schema_version, "payload": payload, "prev_hash": r.prev_hash,
        }))
        .as_bytes(),
    );
    if want != r.hash {
        return Err(BadReason::HashMismatch);
    }
    let vk = URL_SAFE_NO_PAD
        .decode(&r.signer_pub)
        .ok()
        .and_then(|raw| <[u8; 32]>::try_from(raw).ok())
        .and_then(|raw| VerifyingKey::from_bytes(&raw).ok())
        .ok_or(BadReason::BadSignature)?;
    let kid = URL_SAFE_NO_PAD.encode(Sha256::digest(vk.to_bytes()));
    let sig = URL_SAFE_NO_PAD.decode(&r.signature).ok().and_then(|b| <[u8; 64]>::try_from(b).ok()).ok_or(BadReason::BadSignature)?;
    if kid != r.key_id || vk.verify(r.hash.as_bytes(), &Signature::from_bytes(&sig)).is_err() {
        return Err(BadReason::BadSignature);
    }
    Ok(current_kid.map_or(true, |k| k == r.key_id))
}

/// Recompute every hash, link and signature of the owner's chain in order (allternit-api's
/// `ChainReport` shape). Rows signed by another key that still verify against their own stored
/// public key count as `signed_by_previous_key`, never as tampered.
pub(crate) async fn verify_chain(db: &PgPool, owner: &str, current_kid: Option<&str>) -> Result<Value, sqlx::Error> {
    let rows: Vec<Row> = sqlx::query_as(&format!("{SELECT_ROW} WHERE principal = $1 AND tenant = $2 ORDER BY idx ASC"))
        .bind(owner)
        .bind(DEFAULT_TENANT)
        .fetch_all(db)
        .await?;
    let (mut previous, mut previous_ids) = (0u64, Vec::<String>::new());
    let mut expect_prev = GENESIS_HASH.to_string();
    for (n, r) in rows.iter().enumerate() {
        let outcome = if r.idx != n as i64 || r.prev_hash != expect_prev { Err(BadReason::BrokenLink) } else { check_row(r, current_kid) };
        match outcome {
            Ok(true) => {}
            Ok(false) => {
                previous += 1;
                if previous_ids.len() < PREVIOUS_KEY_IDS {
                    previous_ids.push(r.receipt_id.clone());
                }
            }
            Err(reason) => {
                return Ok(json!({
                    "ok": false, "rows": n as u64 + 1,
                    "first_bad": { "receipt_id": r.receipt_id, "idx": r.idx, "reason": reason.as_str() },
                    "signed_by_previous_key": previous, "previous_key_ids": previous_ids,
                }));
            }
        }
        expect_prev = r.hash.clone();
    }
    Ok(json!({
        "ok": true, "rows": rows.len() as u64, "first_bad": Value::Null,
        "signed_by_previous_key": previous, "previous_key_ids": previous_ids,
    }))
}

/// `GET /api/v1/kernel/relay/receipts/verify`.
async fn verify(State(state): State<Arc<ApiState>>, headers: HeaderMap) -> Response {
    verify_for(&state, &headers).await
}

pub(crate) async fn verify_for(state: &ApiState, headers: &HeaderMap) -> Response {
    let owner = match person(state, headers).await {
        Ok(u) => u,
        Err(r) => return r,
    };
    // No seed is fine for verifying: every row carries its own public key.
    let current_kid = crate::kernel::key_from_env().ok().map(|k| k.kid().to_string());
    match verify_chain(&state.db, &owner, current_kid.as_deref()).await {
        Ok(report) => (StatusCode::OK, Json(json!({ "ok": true, "body": report }))).into_response(),
        Err(e) => {
            tracing::error!("kernel receipts: verify failed: {e}");
            err(StatusCode::SERVICE_UNAVAILABLE, "kernel_unavailable", "kernel receipt log unavailable")
        }
    }
}

#[cfg(test)]
#[path = "kernel_receipts_tests.rs"]
mod tests;
