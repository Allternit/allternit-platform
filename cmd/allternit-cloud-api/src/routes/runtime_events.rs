//! `POST /api/v1/runtime/events` — runtimes forward their `bot_events`
//! ledger up to the cloud event backbone (SPEC-allternit-events §2.4).
//!
//! ## Contract (the runtime forwarder builds against exactly this)
//!
//! **Auth** — the runtime relay signature, in the runtime → cloud direction,
//! keyed with the same device-token key cloud-api uses to sign relayed
//! requests down to the runtime (`runtime_relay::sign_runtime_request`,
//! allternit-api `relay_auth`):
//!
//! ```text
//! x-allternit-runtime-id:  <runtime_devices.id this runtime paired as>
//! x-allternit-runtime-ts:  <unix seconds, within ±300 s of the cloud's clock>
//! x-allternit-runtime-sig: v1=<hex HMAC-SHA256(relay_key, "<ts>.POST./api/v1/runtime/events.<hex sha256(raw body)>")>
//! relay_key = lowercase hex sha256(device_token), used as its ASCII bytes
//!             (allternit-api: relay_auth::relay_key_from_device_token)
//! ```
//!
//! The device must be live (not revoked, credential not expired). The key of a
//! just-rotated credential is accepted during its grace window. The owner is
//! the runtime's paired user; the body can't name another one.
//!
//! **Body** (≤ 1 MiB, ≤ 100 events):
//!
//! ```json
//! { "events": [ { "id": "<ledger id, unique per runtime>", "type": "channel.message.received",
//!                 "at": "2026-10-05T12:00:00Z", "bot_id": "b1", "thread_id": "t1", "data": { … } } ] }
//! ```
//!
//! `id` (1–128 chars) is the idempotency key, scoped to the runtime: sending
//! the same id again is a `duplicate`, never a second event. `type` is the
//! ledger name; [`allternit_events::from_runtime`] maps it onto the registry
//! (`channel.message.received` → `message.received`, `agent.approval.requested`
//! → `approval.requested`, `run.completed` → `agent.run.completed`, registry
//! names pass through). Unmapped types (and our own outbound echoes) are
//! `ignored`, not errors, so the forwarder can send its whole outbox cursor.
//! **`status.snapshot`** is not an event: its `data` is the runtime's whole
//! status (`needsYou` ids, bots, loops, …). It is kept as that runtime's latest
//! (`status_snapshots`, answered `accepted`, or `duplicate` when the content is
//! unchanged), never pushed as an alert, and every inbox id that left
//! `needsYou` has its delivered iPhone notifications revoked
//! ([`notifications::ingest_snapshot`]), then plans the Live Activity and widget pushes
//! ([`super::live_activity::on_snapshot`]).
//!
//! **`bar_job.changed`** is not an event either: its `data` (`jobId`, `title`, `appName`, `state`,
//! `approverUserId`, `approverName`, `requesterUserId`, `botName`, `amount`, `receipt`, `error`,
//! and for the approver `inboxId`, `question`, `contentHash`, `approveInline`, `private`) plans the
//! bar job Live Activity push for this runtime's owner ([`super::live_activity::on_bar_job`]).
//!
//! Cloud sets `runtimeId` in every event's `data` (the authenticated runtime,
//! whatever the body said).
//!
//! `at` is optional (RFC 3339; default now). `bot_id` / `thread_id` are copied
//! into `data` (unless `data` already has them) because subscriptions filter
//! on `data`. `data` must be a JSON object of at most 250 KiB serialized
//! (`too_large` otherwise; MCP deliveries are capped at 256 KiB).
//!
//! **Answer** `200 {"results":[{"id","status","eventId"?}], "accepted", "duplicates", "ignored", "rejected"}`
//! with `status` ∈ `accepted | duplicate | ignored | too_large | invalid`, one
//! per input event, in order. The forwarder advances its cursor past every
//! result (a `too_large`/`invalid` event will never be accepted). `401` bad or
//! missing signature, `400` malformed body, `413` body too big; on `5xx` the
//! forwarder retries the same batch (idempotent).

use std::sync::Arc;

use axum::{
    body::Bytes,
    extract::State,
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::post,
    Json, Router,
};
use chrono::{DateTime, Utc};
use serde::Deserialize;
use serde_json::{json, Value};
use sqlx::PgPool;

use super::{allternit_events, apns, notifications};
use super::runtime_relay::sign_runtime_request;
use crate::ApiState;

pub const PATH: &str = "/api/v1/runtime/events";
pub const RUNTIME_ID_HEADER: &str = "x-allternit-runtime-id";
pub(crate) const SIG_HEADER: &str = "x-allternit-runtime-sig";
pub(crate) const TS_HEADER: &str = "x-allternit-runtime-ts";
pub const MAX_SKEW_SECS: i64 = 300;
pub const MAX_BODY_BYTES: usize = 1024 * 1024;
pub const MAX_EVENTS: usize = 100;
/// Leaves room for the delivery envelope inside the 256 KiB MCP cap.
pub const MAX_DATA_BYTES: usize = 250 * 1024;
/// The forwarded type that carries the runtime's status, not an event.
pub const STATUS_SNAPSHOT: &str = "status.snapshot";
/// An Island bar job changed state. Not stored: planned as a Live Activity push ([`super::live_activity::on_bar_job`]).
pub const BAR_JOB_CHANGED: &str = "bar_job.changed";

pub fn routes() -> Router<Arc<ApiState>> {
    Router::new().route(PATH, post(ingest_route))
}

#[derive(Debug, Deserialize)]
struct Batch {
    events: Vec<Value>,
}

#[derive(Debug, Deserialize)]
struct RuntimeEvent {
    id: String,
    #[serde(rename = "type")]
    kind: String,
    #[serde(default)]
    at: Option<String>,
    #[serde(default)]
    bot_id: Option<String>,
    #[serde(default)]
    thread_id: Option<String>,
    #[serde(default)]
    data: Option<Value>,
}

fn json_error(status: StatusCode, error: &str) -> Response {
    (status, Json(json!({ "error": error }))).into_response()
}

/// The relay keys a runtime may sign with: its current credential hash, plus
/// the previous one while its rotation grace is open. `None` = unknown,
/// revoked or expired runtime.
async fn runtime_keys(db: &PgPool, runtime_id: &str) -> Result<Option<(String, Vec<String>)>, sqlx::Error> {
    let row: Option<(Option<String>, Option<String>, Option<DateTime<Utc>>, Option<String>)> = sqlx::query_as(
        "SELECT user_id, credential_hash, credential_expires_at, status FROM runtime_devices WHERE id = $1 AND revoked_at IS NULL",
    )
    .bind(runtime_id)
    .fetch_optional(db)
    .await?;
    let Some((Some(user_id), Some(hash), expires, status)) = row else { return Ok(None) };
    if expires.is_some_and(|e| e <= Utc::now()) || status.as_deref() == Some("revoked") {
        return Ok(None);
    }
    let mut keys = vec![hash];
    // Older schemas (and test fixtures) may not have the rotation columns.
    let previous: Result<Option<(Option<String>, Option<DateTime<Utc>>)>, _> =
        sqlx::query_as("SELECT previous_credential_hash, previous_credential_expires_at FROM runtime_devices WHERE id = $1")
            .bind(runtime_id)
            .fetch_optional(db)
            .await;
    if let Ok(Some((Some(prev), Some(until)))) = previous {
        if until > Utc::now() {
            keys.push(prev);
        }
    }
    Ok(Some((user_id, keys)))
}

fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// Verify the signature headers against the runtime's keys. Returns the owner.
async fn authenticate(db: &PgPool, headers: &HeaderMap, body: &[u8], now: i64) -> Result<(String, String), Response> {
    authenticate_runtime(db, headers, "POST", PATH, body, now).await
}

/// Verify a runtime → cloud request signed for `(method, path, body)` (the
/// scheme above, any runtime → cloud route). Returns `(owner, runtime_id)`.
pub(crate) async fn authenticate_runtime(
    db: &PgPool,
    headers: &HeaderMap,
    method: &str,
    path: &str,
    body: &[u8],
    now: i64,
) -> Result<(String, String), Response> {
    let h = |n: &str| headers.get(n).and_then(|v| v.to_str().ok()).map(str::trim).filter(|v| !v.is_empty());
    let unauthorized = |why: &str| json_error(StatusCode::UNAUTHORIZED, why);
    let (Some(runtime_id), Some(ts), Some(sig)) = (h(RUNTIME_ID_HEADER), h(TS_HEADER), h(SIG_HEADER)) else {
        return Err(unauthorized("runtime_signature_required"));
    };
    let ts: i64 = ts.parse().map_err(|_| unauthorized("bad_timestamp"))?;
    if (now - ts).abs() > MAX_SKEW_SECS {
        return Err(unauthorized("stale_timestamp"));
    }
    let keys = match runtime_keys(db, runtime_id).await {
        Ok(Some(k)) => k,
        Ok(None) => return Err(unauthorized("invalid_runtime")),
        Err(e) => {
            tracing::error!("runtime events: device lookup failed: {e}");
            return Err(json_error(StatusCode::INTERNAL_SERVER_ERROR, "internal"));
        }
    };
    let (user_id, keys) = keys;
    let ok = keys.iter().any(|k| ct_eq(sign_runtime_request(k, ts, method, path, body).as_bytes(), sig.as_bytes()));
    if !ok {
        return Err(unauthorized("invalid_signature"));
    }
    Ok((user_id, runtime_id.to_string()))
}

/// Ingest one batch for an authenticated runtime. Pure of HTTP so tests can drive it.
pub async fn ingest(db: &PgPool, user_id: &str, runtime_id: &str, events: Vec<Value>) -> Result<Value, sqlx::Error> {
    let source = format!("runtime:{runtime_id}");
    let mut results = Vec::with_capacity(events.len());
    let (mut accepted, mut duplicates, mut ignored, mut rejected) = (0, 0, 0, 0);
    for raw in events {
        let raw_id = raw.get("id").and_then(Value::as_str).map(str::to_string);
        let Ok(ev) = serde_json::from_value::<RuntimeEvent>(raw) else {
            rejected += 1;
            results.push(json!({ "id": raw_id, "status": "invalid" }));
            continue;
        };
        let at = match ev.at.as_deref() {
            None => None,
            Some(s) => match DateTime::parse_from_rfc3339(s) {
                Ok(t) => Some(t.with_timezone(&Utc)),
                Err(_) => {
                    rejected += 1;
                    results.push(json!({ "id": ev.id, "status": "invalid" }));
                    continue;
                }
            },
        };
        let mut data = match ev.data {
            None | Some(Value::Null) => json!({}),
            Some(Value::Object(m)) => Value::Object(m),
            Some(_) => {
                rejected += 1;
                results.push(json!({ "id": ev.id, "status": "invalid" }));
                continue;
            }
        };
        if ev.id.is_empty() || ev.id.len() > 128 || ev.kind.is_empty() {
            rejected += 1;
            results.push(json!({ "id": ev.id, "status": "invalid" }));
            continue;
        }
        if ev.kind == STATUS_SNAPSHOT {
            if serde_json::to_vec(&data).map(|b| b.len()).unwrap_or(usize::MAX) > MAX_DATA_BYTES {
                rejected += 1;
                results.push(json!({ "id": ev.id, "status": "too_large" }));
                continue;
            }
            match notifications::ingest_snapshot(db, user_id, runtime_id, &data).await? {
                notifications::SnapshotIngest::Unchanged => {
                    duplicates += 1;
                    results.push(json!({ "id": ev.id, "status": "duplicate" }));
                }
                notifications::SnapshotIngest::Stored { revoke, previous } => {
                    if !revoke.is_empty() {
                        let (db, user) = (db.clone(), user_id.to_string());
                        tokio::spawn(async move {
                            apns::revoke(&db, &user, &revoke).await;
                            super::fcm::revoke(&db, &user, &revoke).await;
                        });
                    }
                    tokio::spawn(super::live_activity::on_snapshot(db.clone(), user_id.to_string(), runtime_id.to_string(), previous));
                    accepted += 1;
                    results.push(json!({ "id": ev.id, "status": "accepted" }));
                }
            }
            continue;
        }
        if ev.kind == BAR_JOB_CHANGED {
            // Not a stored event: the job's Live Activity push, for this runtime's owner.
            if serde_json::to_vec(&data).map(|b| b.len()).unwrap_or(usize::MAX) > MAX_DATA_BYTES {
                rejected += 1;
                results.push(json!({ "id": ev.id, "status": "too_large" }));
                continue;
            }
            tokio::spawn(super::live_activity::on_bar_job(db.clone(), user_id.to_string(), runtime_id.to_string(), data));
            accepted += 1;
            results.push(json!({ "id": ev.id, "status": "accepted" }));
            continue;
        }
        let Some(name) = allternit_events::from_runtime(&ev.kind, &data) else {
            ignored += 1;
            results.push(json!({ "id": ev.id, "status": "ignored" }));
            continue;
        };
        for (key, value) in [("bot_id", ev.bot_id), ("thread_id", ev.thread_id)] {
            if let Some(v) = value {
                data.as_object_mut().expect("object").entry(key).or_insert(json!(v));
            }
        }
        data.as_object_mut().expect("object").insert("runtimeId".into(), json!(runtime_id));
        if serde_json::to_vec(&data).map(|b| b.len()).unwrap_or(usize::MAX) > MAX_DATA_BYTES {
            rejected += 1;
            results.push(json!({ "id": ev.id, "status": "too_large" }));
            continue;
        }
        // The user event commits first and dedupes on (source, id), so a fan-out
        // that failed would never run again on the runtime's retry. The fan-out
        // therefore stores its Platform events under a key derived from the same
        // source id (idempotent), and a duplicate replays just that part.
        let fan_key = format!("{source}:{}", ev.id);
        match allternit_events::emit_user_event(db, user_id, name, &data, at, &source, Some(&ev.id)).await? {
            Some(event_id) => {
                platform_fan_out_keyed(db, user_id, name, &data, Some(FanOut { key: &fan_key, replay: false })).await?;
                accepted += 1;
                results.push(json!({ "id": ev.id, "status": "accepted", "eventId": event_id }));
            }
            None => {
                // Replay: only the keyed, idempotent Platform event + delivery inserts run
                // (conflicts are no-ops); bookkeeping already ran on the first emit.
                platform_fan_out_keyed(db, user_id, name, &data, Some(FanOut { key: &fan_key, replay: true })).await?;
                duplicates += 1;
                    results.push(json!({ "id": ev.id, "status": "duplicate" }));
                }
                notifications::SnapshotIngest::Stored { revoke, previous } => {
                    if !revoke.is_empty() {
                        let (db, user) = (db.clone(), user_id.to_string());
                        tokio::spawn(async move {
                            apns::revoke(&db, &user, &revoke).await;
                            super::fcm::revoke(&db, &user, &revoke).await;
                        });
                    }
                    tokio::spawn(super::live_activity::on_snapshot(db.clone(), user_id.to_string(), runtime_id.to_string(), previous));
                    accepted += 1;
                    results.push(json!({ "id": ev.id, "status": "accepted" }));
                }
            }
            continue;
        }
        if ev.kind == BAR_JOB_CHANGED {
            // Not a stored event: the job's Live Activity push, for this runtime's owner.
            if serde_json::to_vec(&data).map(|b| b.len()).unwrap_or(usize::MAX) > MAX_DATA_BYTES {
                rejected += 1;
                results.push(json!({ "id": ev.id, "status": "too_large" }));
                continue;
            }
            tokio::spawn(super::live_activity::on_bar_job(db.clone(), user_id.to_string(), runtime_id.to_string(), data));
            accepted += 1;
            results.push(json!({ "id": ev.id, "status": "accepted" }));
            continue;
        }
        let Some(name) = allternit_events::from_runtime(&ev.kind, &data) else {
            ignored += 1;
            results.push(json!({ "id": ev.id, "status": "ignored" }));
            continue;
        };
        for (key, value) in [("bot_id", ev.bot_id), ("thread_id", ev.thread_id)] {
            if let Some(v) = value {
                data.as_object_mut().expect("object").entry(key).or_insert(json!(v));
            }
        }
        data.as_object_mut().expect("object").insert("runtimeId".into(), json!(runtime_id));
        if serde_json::to_vec(&data).map(|b| b.len()).unwrap_or(usize::MAX) > MAX_DATA_BYTES {
            rejected += 1;
            results.push(json!({ "id": ev.id, "status": "too_large" }));
            continue;
        }
        // The user event commits first and dedupes on (source, id), so a fan-out
        // that failed would never run again on the runtime's retry. The fan-out
        // therefore stores its Platform events under a key derived from the same
        // source id (idempotent), and a duplicate re-runs it until that key exists.
        let fan_key = format!("{source}:{}", ev.id);
        match allternit_events::emit_user_event(db, user_id, name, &data, at, &source, Some(&ev.id)).await? {
            Some(event_id) => {
                platform_fan_out_keyed(db, user_id, name, &data, Some(&fan_key)).await?;
                accepted += 1;
                results.push(json!({ "id": ev.id, "status": "accepted", "eventId": event_id }));
            }
            None => {
                let done: bool = sqlx::query_scalar(
                    "SELECT EXISTS (SELECT 1 FROM platform_events WHERE source = $1 AND source_id LIKE $2)",
                )
                .bind(FANOUT_SOURCE)
                .bind(format!("{}:%", escape_like(&fan_key)))
                .fetch_one(db)
                .await?;
                if !done {
                    platform_fan_out_keyed(db, user_id, name, &data, Some(&fan_key)).await?;
                }
                duplicates += 1;
                results.push(json!({ "id": ev.id, "status": "duplicate" }));
            }
        }
    }
    Ok(json!({ "results": results, "accepted": accepted, "duplicates": duplicates, "ignored": ignored, "rejected": rejected }))
}

/// A Platform API project's hosted runtime (owner `platform:<project>`): the
/// project's webhooks get the event too, for the account of the agent it came
/// from (`bot_id` = the agent id). The account comes from our own agent row,
/// never from the runtime, and an event with no agent of this project is not
/// sent to any webhook. Runs once per event (after the idempotent store).
pub(crate) async fn platform_fan_out(db: &PgPool, user_id: &str, name: &str, data: &Value) -> Result<(), sqlx::Error> {
    platform_fan_out_keyed(db, user_id, name, data, None).await
}

/// A keyed fan-out. `replay` = the event was already stored once: skip bookkeeping.
#[derive(Clone, Copy)]
struct FanOut<'a> {
    key: &'a str,
    replay: bool,
}

/// `platform_events.source` of a Platform event stored by a keyed fan-out.
const FANOUT_SOURCE: &str = "runtime_fanout";

/// [`emit_event`](crate::routes::platform_v1::events::emit_event), stored once
/// per `key` and project: a second call with the same key writes nothing.
async fn emit_fan_out_event(db: &PgPool, project: &str, account: Option<&str>, name: &str, payload: Value, key: Option<FanOut<'_>>) -> Result<(), sqlx::Error> {
    let Some(FanOut { key, .. }) = key else {
        crate::routes::platform_v1::events::emit_event(db, project, account, name, payload).await?;
        return Ok(());
    };
    let id = crate::routes::platform_v1::new_id("evt_");
    let mut tx = db.begin().await?;
    let stored: Option<String> = sqlx::query_scalar(
        "INSERT INTO platform_events (id, project_id, account_id, type, data, source, source_id) VALUES ($1, $2, $3, $4, $5, $6, $7) \
         ON CONFLICT (source, source_id) WHERE source_id IS NOT NULL DO NOTHING RETURNING id",
    )
    .bind(&id)
    .bind(project)
    .bind(account)
    .bind(name)
    .bind(&payload)
    .bind(FANOUT_SOURCE)
    .bind(format!("{key}:{project}"))
    .fetch_optional(&mut *tx)
    .await?;
    if stored.is_some() {
        sqlx::query(
            "INSERT INTO platform_webhook_deliveries (id, webhook_id, event_id) \
             SELECT 'whd_' || replace(gen_random_uuid()::text, '-', ''), w.id, $2 FROM platform_webhooks w \
             WHERE w.project_id = $1 AND w.deleted_at IS NULL AND ($3 = ANY(w.events) OR '*' = ANY(w.events)) \
             ON CONFLICT DO NOTHING",
        )
        .bind(project)
        .bind(&id)
        .bind(name)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    Ok(())
}

async fn platform_fan_out_keyed(db: &PgPool, user_id: &str, name: &str, data: &Value, key: Option<FanOut<'_>>) -> Result<(), sqlx::Error> {
    let replay = key.is_some_and(|k| k.replay);
    if !crate::routes::platform_v1::events::EVENT_TYPES.contains(&name) {
        return Ok(());
    }
    if name.starts_with("phone.") {
        return phone_fan_out(db, user_id, name, data, key).await;
    }
    let Some(project) = user_id.strip_prefix("platform:") else { return Ok(()) };
    let Some(agent) = data["bot_id"].as_str() else { return Ok(()) };
    let account: Option<String> = sqlx::query_scalar("SELECT account_id FROM platform_agents WHERE id = $1 AND project_id = $2")
        .bind(agent)
        .bind(project)
        .fetch_optional(db)
        .await?;
    let Some(account) = account else { return Ok(()) };
    let pick = |k: &str| data.get(k).cloned().unwrap_or(Value::Null);
    let payload = match name {
        "message.received" => json!({
            "agent_id": agent, "channel": pick("channel").as_str().map(str::to_string).or_else(|| pick("provider").as_str().map(str::to_string)),
            "from": pick("from"), "text": pick("text"), "thread_id": pick("thread_id"),
        }),
        "approval.requested" => {
            let legacy = json!({
                "agent_id": agent, "approval_id": pick("approvalId"), "action": pick("action"), "summary": pick("summary"), "thread_id": pick("thread_id"),
            });
            // The mirror row never blocks the webhook: on a store error the
            // legacy event still goes out.
            let mirrored = twin_approval_row(db, project, &account, agent, data).await.unwrap_or_else(|e| {
                tracing::warn!("platform approvals: twin approval not mirrored: {e}");
                None
            });
            match mirrored {
                // The legacy fields plus the Platform approval object (`apr_…`,
                // for /v1/approvals/{id}). Sent even when the row already existed
                // (the list alias may mirror it first); the ledger id dedupes.
                Some((row, _)) => {
                    let mut payload = crate::routes::platform_v1::approvals::event_payload(&row);
                    for k in ["agent_id", "action", "summary", "thread_id"] {
                        payload[k] = legacy[k].clone();
                    }
                    payload
                }
                None => legacy,
            }
        }
        // Decided on the runtime (the owner in the Allternit app, or our own
        // relay echoed back): the row moves once, and only that move is reported.
        "approval.resolved" => {
            if replay {
                return Ok(());
            }
            if let (Some(source_ref), Some(state)) = (data["approvalId"].as_str(), data["state"].as_str().or_else(|| data["decision"].as_str())) {
                if let Err(e) = crate::routes::platform_v1::approvals::mirror_twin_resolution(db, project, source_ref, state).await {
                    tracing::warn!("platform approvals: twin resolution not mirrored: {e}");
                }
            }
            return Ok(());
        }
        "inbox.item.created" => json!({
            "agent_id": agent, "item_id": pick("itemId"), "kind": pick("kind"), "title": pick("title"), "severity": pick("severity"),
        }),
        _ => return Ok(()),
    };
    emit_fan_out_event(db, project, Some(&account), name, payload, key).await
}

/// The `platform_approvals` row for a twin `approval.requested`: linked to the
/// conversation whose `runtime_session_id` is the event's `thread_id` (and that
/// conversation's latest response), expiring at the event's `expires_at`, or
/// never when it carries none. `(row, true)` when this event created it.
async fn twin_approval_row(
    db: &PgPool,
    project: &str,
    account: &str,
    agent: &str,
    data: &Value,
) -> Result<Option<(crate::routes::platform_v1::approvals::ApprovalRow, bool)>, sqlx::Error> {
    use crate::routes::platform_v1::approvals;
    let Some(source_ref) = data["approvalId"].as_str().filter(|s| !s.is_empty() && s.len() <= 128) else { return Ok(None) };
    let (conversation_id, response_id) = approvals::link_twin(db, project, agent, &approvals::link_keys(data)).await?;
    let action = data["action"].as_str().unwrap_or("action").to_string();
    approvals::insert(
        db,
        approvals::NewApproval {
            project_id: project,
            source: "twin",
            source_ref,
            account_id: Some(account),
            conversation_id,
            response_id,
            kind: action.clone(),
            proposed_action: json!({
                "action": action, "authority": data.get("authority"), "agent_id": agent,
                "thread_id": data.get("thread_id"), "remote_ref": data.get("remoteRef"), "summary": data.get("summary"),
                // Routing (lane 14): `platform_v1::approvals::routing` reads these snake_case keys.
                "approver_user_id": data.get("approverUserId"), "rule_id": data.get("ruleId"), "actor_ref": data.get("actorRef"),
            }),
            status: "pending",
            // The event's deadline, or none: twin approvals don't expire on their own.
            expires_at: approvals::deadline(data),
        },
    )
    .await
}

/// `phone.step` / `phone.run.completed` / `phone.approval.requested` /
/// `phone.approval.resolved` from a person's own Desktop: the
/// phones are theirs, so every live Platform API project they own gets the
/// event (project-wide, no account) when one of its endpoints subscribes to it. The payload is rebuilt from an allowlist; screen text, frames
/// and typed values never reach the runtime's ledger row to begin with.
async fn phone_fan_out(db: &PgPool, user_id: &str, name: &str, data: &Value, key: Option<FanOut<'_>>) -> Result<(), sqlx::Error> {
    let replay = key.is_some_and(|k| k.replay);
    if user_id.starts_with("platform:") || user_id.starts_with(crate::services::provisioning::HOSTED_DRIVER_OWNER_PREFIX) {
        return Ok(());
    }
    if name == "phone.run.completed" && !replay {
        // Runs a project started: close, meter minutes, finish fleet runs.
        // Bookkeeping must never stop the event itself from being delivered.
        if let Err(e) = crate::routes::platform_v1::phones::on_run_completed(db, user_id, data).await {
            tracing::warn!("platform phones: run completion not recorded: {e}");
        }
    }
    let approval = name.starts_with("phone.approval.");
    if approval && !replay {
        // A run that waits on a hold shows `waiting_approval` (bookkeeping, best effort).
        if let Err(e) = crate::routes::platform_v1::phones::on_approval_event(db, user_id, name, data).await {
            tracing::warn!("platform phones: hold not recorded: {e}");
        }
    }
    let keys: &[&str] = match name {
        "phone.step" => &["step_id", "run_id", "serial", "tool", "label", "ok", "error", "duration_ms", "source", "snapshot"],
        "phone.run.completed" => &["run_id", "serial", "ok", "status", "skill", "source", "steps", "failed", "model_calls", "duration_ms", "held_ms", "holds"],
        // Never a screenshot, the crop or screen text: only these.
        "phone.approval.requested" | "phone.approval.resolved" => &["approval_id", "run_id", "serial", "effect", "tool", "state"],
        _ => return Ok(()),
    };
    // Trace export: every live project of the owner that has it on (best
    // effort). A hold is not a span of its own; the run's span carries it.
    let traced: Vec<String> = if approval || replay {
        Vec::new()
    } else {
        sqlx::query_scalar(
            "SELECT p.id FROM platform_projects p JOIN platform_project_tracing t ON t.project_id = p.id \
             WHERE p.owner_user_id = $1 AND p.archived_at IS NULL AND t.enabled",
        )
        .bind(user_id)
        .fetch_all(db)
        .await
        .unwrap_or_default()
    };
    for project in traced {
        crate::routes::platform_v1::project_tracing::emit(db, &project, crate::routes::platform_v1::project_tracing::phone_span(name, data));
    }
    // Only projects with an endpoint that wants it: a phone step is frequent,
    // and an event nobody subscribed to would only be stored.
    let projects: Vec<String> = sqlx::query_scalar(
        "SELECT p.id FROM platform_projects p WHERE p.owner_user_id = $1 AND p.archived_at IS NULL \
           AND EXISTS (SELECT 1 FROM platform_webhooks w WHERE w.project_id = p.id AND w.deleted_at IS NULL \
                         AND ($2 = ANY(w.events) OR '*' = ANY(w.events)))",
    )
    .bind(user_id)
    .bind(name)
    .fetch_all(db)
    .await?;
    if projects.is_empty() {
        return Ok(());
    }
    let mut payload = Value::Object(keys.iter().map(|k| ((*k).to_string(), data.get(*k).cloned().unwrap_or(Value::Null))).collect());
    if let Some(holds) = data.get("holds").filter(|h| name == "phone.run.completed" && h.is_array()) {
        payload["holds"] = crate::routes::platform_v1::phones::public_holds(holds);
    }
    for project in projects {
        emit_fan_out_event(db, &project, None, name, payload.clone(), key).await?;
    }
    Ok(())
}

async fn ingest_route(State(state): State<Arc<ApiState>>, headers: HeaderMap, body: Bytes) -> Response {
    if body.len() > MAX_BODY_BYTES {
        return json_error(StatusCode::PAYLOAD_TOO_LARGE, "body_too_large");
    }
    let (user_id, runtime_id) = match authenticate(&state.db, &headers, &body, Utc::now().timestamp()).await {
        Ok(v) => v,
        Err(resp) => return resp,
    };
    let batch: Batch = match serde_json::from_slice(&body) {
        Ok(b) => b,
        Err(_) => return json_error(StatusCode::BAD_REQUEST, "invalid_body"),
    };
    if batch.events.len() > MAX_EVENTS {
        return json_error(StatusCode::PAYLOAD_TOO_LARGE, "too_many_events");
    }
    match ingest(&state.db, &user_id, &runtime_id, batch.events).await {
        Ok(v) => Json(v).into_response(),
        Err(e) => {
            tracing::error!(runtime = %runtime_id, "runtime events ingest failed: {e}");
            json_error(StatusCode::INTERNAL_SERVER_ERROR, "internal")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::routes::runtime_pairing::sha256_hex;
    use crate::routes::test_support::{events_backbone_schema as events_schema, seed_runtime_device, test_pool};

    fn signed(runtime: &str, key: &str, ts: i64, body: &[u8]) -> HeaderMap {
        let mut h = HeaderMap::new();
        h.insert(RUNTIME_ID_HEADER, runtime.parse().unwrap());
        h.insert(TS_HEADER, ts.to_string().parse().unwrap());
        h.insert(SIG_HEADER, sign_runtime_request(key, ts, "POST", PATH, body).parse().unwrap());
        h
    }

    #[tokio::test]
    async fn the_relay_signature_authenticates_the_runtime_and_its_owner() {
        let db = test_pool().await;
        seed_runtime_device(&db, "rt-1", "user-1").await;
        let key = sha256_hex(b"token-of-rt-1");
        let body = br#"{"events":[]}"#;
        let now = Utc::now().timestamp();
        assert_eq!(authenticate(&db, &signed("rt-1", &key, now, body), body, now).await.unwrap(), ("user-1".into(), "rt-1".into()));
        // Wrong key, tampered body, stale clock, unknown runtime, missing headers.
        assert!(authenticate(&db, &signed("rt-1", &sha256_hex(b"nope"), now, body), body, now).await.is_err());
        assert!(authenticate(&db, &signed("rt-1", &key, now, body), br#"{"events":[1]}"#, now).await.is_err());
        assert!(authenticate(&db, &signed("rt-1", &key, now - 301, body), body, now).await.is_err());
        assert!(authenticate(&db, &signed("rt-x", &key, now, body), body, now).await.is_err());
        assert!(authenticate(&db, &HeaderMap::new(), body, now).await.is_err());
        sqlx::query("UPDATE runtime_devices SET revoked_at = now() WHERE id = 'rt-1'").execute(&db).await.unwrap();
        assert!(authenticate(&db, &signed("rt-1", &key, now, body), body, now).await.is_err());
    }

    #[tokio::test]
    async fn ingest_maps_dedupes_ignores_and_fans_out_to_matching_subscriptions() {
        let db = test_pool().await;
        events_schema(&db).await;
        // A live, verified subscription for bot b1's messages, one for b2, one unverified.
        for (id, args, verified) in [("sub_b1", json!({ "bot_id": "b1" }), true), ("sub_b2", json!({ "bot_id": "b2" }), true), ("sub_unverified", json!({}), false)] {
            sqlx::query(
                "INSERT INTO platform_webhooks (id, kind, signer, user_id, client_id, target, url, events, secret, arguments, refresh_before, verified_at) \
                 VALUES ($1, 'mcp_subscription', 'standard_webhooks', 'user-1', 'c', 'agents', 'https://93.184.216.34/cb', ARRAY['message.received'], 'whsec_x', $2, now() + interval '1 day', CASE WHEN $3 THEN now() END)",
            )
            .bind(id)
            .bind(&args)
            .bind(verified)
            .execute(&db)
            .await
            .unwrap();
        }
        let batch = vec![
            json!({ "id": "e1", "type": "channel.message.received", "at": "2026-10-05T12:00:00Z", "bot_id": "b1", "thread_id": "t1", "data": { "text": "hi" } }),
            json!({ "id": "e2", "type": "channel.message.received", "bot_id": "b1", "data": { "own": true } }),
            json!({ "id": "e3", "type": "inbox.changed", "data": {} }),
            json!({ "id": "e4", "type": "message.status", "data": {} }),
            json!({ "id": "e5", "type": "approval.requested", "data": "not an object" }),
            json!({ "type": "approval.requested" }),
            json!({ "id": "e6", "type": "approval.requested", "data": { "blob": "x".repeat(MAX_DATA_BYTES) } }),
        ];
        let r = ingest(&db, "user-1", "rt-1", batch.clone()).await.unwrap();
        let statuses: Vec<_> = r["results"].as_array().unwrap().iter().map(|x| x["status"].as_str().unwrap().to_string()).collect();
        assert_eq!(statuses, ["accepted", "ignored", "ignored", "ignored", "invalid", "invalid", "too_large"]);
        let (name, data, occurred): (String, Value, Option<DateTime<Utc>>) =
            sqlx::query_as("SELECT type, data, occurred_at FROM platform_events WHERE subject = 'user' AND user_id = 'user-1'").fetch_one(&db).await.unwrap();
        assert_eq!(name, "message.received");
        assert_eq!((data["bot_id"].as_str(), data["thread_id"].as_str(), data["text"].as_str()), (Some("b1"), Some("t1"), Some("hi")));
        assert_eq!(occurred.unwrap().to_rfc3339(), "2026-10-05T12:00:00+00:00");
        let delivered_to: Vec<String> = sqlx::query_scalar("SELECT webhook_id FROM platform_webhook_deliveries").fetch_all(&db).await.unwrap();
        assert_eq!(delivered_to, vec!["sub_b1".to_string()]);

        // The same id again is a duplicate (a forwarder retry), not a second event.
        let again = ingest(&db, "user-1", "rt-1", batch[..1].to_vec()).await.unwrap();
        assert_eq!(again["results"][0]["status"], "duplicate");
        assert_eq!(sqlx::query_scalar::<_, i64>("SELECT count(*) FROM platform_events").fetch_one(&db).await.unwrap(), 1);
        // Idempotency is per runtime: another runtime's e1 is its own event.
        let other = ingest(&db, "user-1", "rt-2", batch[..1].to_vec()).await.unwrap();
        assert_eq!(other["results"][0]["status"], "accepted");
    }

    #[tokio::test]
    async fn a_twin_approval_requested_event_carries_its_routing_into_the_row() {
        let db = test_pool().await;
        crate::routes::test_support::platform_schema(&db).await;
        sqlx::query("INSERT INTO platform_projects (id, owner_user_id, name, env) VALUES ('prj_1', 'user-1', 'Test', 'sandbox')").execute(&db).await.unwrap();
        sqlx::query("INSERT INTO platform_accounts (id, project_id, name) VALUES ('acct', 'prj_1', 'Acct')").execute(&db).await.unwrap();
        let routed = json!({ "approvalId": "ap-1", "action": "send_email", "approverUserId": "user_boss", "ruleId": "arl_9", "actorRef": "b:agent_7" });
        let (row, created) = twin_approval_row(&db, "prj_1", "acct", "agent_7", &routed).await.unwrap().unwrap();
        assert!(created);
        assert_eq!((row.proposed_action["approver_user_id"].as_str(), row.proposed_action["rule_id"].as_str()), (Some("user_boss"), Some("arl_9")));
        let stored: (Option<String>, Option<String>, Option<String>) =
            sqlx::query_as("SELECT approver_user_id, rule_id, actor_ref FROM platform_approvals WHERE source_ref = 'ap-1'").fetch_one(&db).await.unwrap();
        assert_eq!(stored, (Some("user_boss".into()), Some("arl_9".into()), Some("b:agent_7".into())));
        // An event with no routing stays unrouted (today's behavior).
        twin_approval_row(&db, "prj_1", "acct", "agent_7", &json!({ "approvalId": "ap-2", "action": "x" })).await.unwrap().unwrap();
        let unrouted: Option<String> = sqlx::query_scalar("SELECT approver_user_id FROM platform_approvals WHERE source_ref = 'ap-2'").fetch_one(&db).await.unwrap();
        assert_eq!(unrouted, None);
    }

    #[tokio::test]
    async fn a_fan_out_that_fails_once_still_reaches_the_platform_webhook_exactly_once_after_the_retry() {
        let db = test_pool().await;
        crate::routes::test_support::platform_schema(&db).await;
        sqlx::query("INSERT INTO platform_projects (id, owner_user_id, name, env) VALUES ('prj_1', 'user-1', 'Test', 'sandbox')").execute(&db).await.unwrap();
        sqlx::query("INSERT INTO platform_accounts (id, project_id, name) VALUES ('acct', 'prj_1', 'Acct')").execute(&db).await.unwrap();
        sqlx::query("INSERT INTO platform_agents (id, project_id, account_id, name, greeting) VALUES ('agent_1', 'prj_1', 'acct', 'Ada', 'Hi')").execute(&db).await.unwrap();
        sqlx::query("INSERT INTO platform_webhooks (id, project_id, url, events, secret) VALUES ('wh_1', 'prj_1', 'https://93.184.216.34/p', ARRAY['message.received'], 'whsec_x')")
            .execute(&db)
            .await
            .unwrap();
        // The first project-scoped Platform event store fails (a transient database error).
        sqlx::raw_sql(
            "CREATE SEQUENCE fail_once; \
             CREATE FUNCTION fail_first() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN IF nextval('fail_once') = 1 THEN RAISE EXCEPTION 'transient'; END IF; RETURN NEW; END $$; \
             CREATE TRIGGER fail_first BEFORE INSERT ON platform_events FOR EACH ROW WHEN (NEW.project_id IS NOT NULL) EXECUTE FUNCTION fail_first();",
        )
        .execute(&db)
        .await
        .unwrap();
        let batch = vec![json!({ "id": "e1", "type": "channel.message.received", "bot_id": "agent_1", "thread_id": "t1", "data": { "text": "hi" } })];
        assert!(ingest(&db, "platform:prj_1", "rt-1", batch.clone()).await.is_err(), "the fan-out error reaches the runtime");
        // The runtime retries the batch, then once more.
        let retry = ingest(&db, "platform:prj_1", "rt-1", batch.clone()).await.unwrap();
        assert_eq!(retry["results"][0]["status"], "duplicate");
        ingest(&db, "platform:prj_1", "rt-1", batch).await.unwrap();
        let events: i64 = sqlx::query_scalar("SELECT count(*) FROM platform_events WHERE project_id = 'prj_1' AND type = 'message.received'").fetch_one(&db).await.unwrap();
        let deliveries: i64 = sqlx::query_scalar("SELECT count(*) FROM platform_webhook_deliveries WHERE webhook_id = 'wh_1'").fetch_one(&db).await.unwrap();
        assert_eq!((events, deliveries), (1, 1));
    }

    #[tokio::test]
    async fn a_phone_event_for_two_projects_that_failed_after_the_first_is_completed_by_the_retry() {
        let db = test_pool().await;
        crate::routes::test_support::platform_schema(&db).await;
        for (p, w) in [("prj_1", "wh_1"), ("prj_2", "wh_2")] {
            sqlx::query("INSERT INTO platform_projects (id, owner_user_id, name, env) VALUES ($1, 'user-1', 'Test', 'sandbox')").bind(p).execute(&db).await.unwrap();
            sqlx::query("INSERT INTO platform_webhooks (id, project_id, url, events, secret) VALUES ($1, $2, 'https://93.184.216.34/p', ARRAY['phone.step'], 'whsec_x')")
                .bind(w)
                .bind(p)
                .execute(&db)
                .await
                .unwrap();
        }
        // The second project-scoped Platform event store fails once.
        sqlx::raw_sql(
            "CREATE SEQUENCE fail_once; \
             CREATE FUNCTION fail_second() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN IF nextval('fail_once') = 2 THEN RAISE EXCEPTION 'transient'; END IF; RETURN NEW; END $$; \
             CREATE TRIGGER fail_second BEFORE INSERT ON platform_events FOR EACH ROW WHEN (NEW.project_id IS NOT NULL) EXECUTE FUNCTION fail_second();",
        )
        .execute(&db)
        .await
        .unwrap();
        let batch = vec![json!({ "id": "s1", "type": "phone.step", "data": { "run_id": "r1", "serial": "A1", "tool": "phone.tap", "ok": true } })];
        assert!(ingest(&db, "user-1", "rt-1", batch.clone()).await.is_err());
        let retry = ingest(&db, "user-1", "rt-1", batch.clone()).await.unwrap();
        assert_eq!(retry["results"][0]["status"], "duplicate");
        ingest(&db, "user-1", "rt-1", batch).await.unwrap();
        for (p, w) in [("prj_1", "wh_1"), ("prj_2", "wh_2")] {
            let events: i64 = sqlx::query_scalar("SELECT count(*) FROM platform_events WHERE project_id = $1 AND type = 'phone.step'").bind(p).fetch_one(&db).await.unwrap();
            let deliveries: i64 = sqlx::query_scalar("SELECT count(*) FROM platform_webhook_deliveries WHERE webhook_id = $1").bind(w).fetch_one(&db).await.unwrap();
            assert_eq!((events, deliveries), (1, 1), "{p}");
        }
    }

    #[tokio::test]
    async fn a_duplicate_retry_does_not_run_the_phone_bookkeeping_again() {
        let db = test_pool().await;
        crate::routes::test_support::platform_schema(&db).await;
        sqlx::query("INSERT INTO platform_projects (id, owner_user_id, name, env) VALUES ('prj_1', 'user-1', 'Test', 'sandbox')").execute(&db).await.unwrap();
        sqlx::query("INSERT INTO platform_phone_runs (project_id, run_id, owner_user_id, serial, kind) VALUES ('prj_1', 'r1', 'user-1', 'A1', 'task')")
            .execute(&db)
            .await
            .unwrap();
        let batch = vec![json!({ "id": "a1", "type": "phone.approval.requested", "data": { "approval_id": "apr_1", "run_id": "r1", "serial": "A1", "effect": "pay", "tool": "phone.tap", "state": "requested" } })];
        let status = || sqlx::query_scalar::<_, String>("SELECT status FROM platform_phone_runs WHERE run_id = 'r1'").fetch_one(&db);
        ingest(&db, "user-1", "rt-1", batch.clone()).await.unwrap();
        assert_eq!(status().await.unwrap(), "waiting_approval", "the first emit runs the bookkeeping");
        // The run moved on (approved on the phone); the runtime resends the same event.
        sqlx::query("UPDATE platform_phone_runs SET status = 'running' WHERE run_id = 'r1'").execute(&db).await.unwrap();
        let again = ingest(&db, "user-1", "rt-1", batch).await.unwrap();
        assert_eq!(again["results"][0]["status"], "duplicate");
        assert_eq!(status().await.unwrap(), "running", "a duplicate must not flip the run back");
    }
}
