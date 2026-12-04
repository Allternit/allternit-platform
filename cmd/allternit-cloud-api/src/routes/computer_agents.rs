//! Cross-runtime Stop all and the merged agents list (Agents wall, plan step
//! B5, decision D6). Stop all is local first: the runtime where it was pressed
//! stops its own runs, then tells this module, which reaches the owner's other
//! runtimes. A phone or the web with no computer of its own calls it directly.
//!
//! | Route | Caller | What |
//! |---|---|---|
//! | `POST /api/v1/computer-agents/stop-all` `{reason?, source?}` | a person's session, or a paired runtime (runtime signature, as `runtime_events`) | store a new stop epoch, forward the stop to each ONLINE runtime of the owner (the signing runtime excepted), in parallel, [`FORWARD_TIMEOUT`] each |
//! | `GET /api/v1/computer-agents?status=&session_id=&bot_id=&computer_id=` | a person's session | the merged list from the owner's online runtimes |
//!
//! Stop-all answers `{stopped, run_ids, epoch, runtimes: [{runtime_id,
//! stopped, run_ids} | {runtime_id, error}], unreachable: [runtime_id]}`.
//! `stopped` is the sum over the runtimes that answered; `unreachable` lists
//! every runtime that did not confirm the stop (offline, or the forward
//! failed). Those get the epoch when their relay connects again.
//!
//! **Epochs** (`computer_stop_epochs`, migration 175): 1, 2, 3, … per owner.
//! The forward carries `{source: "cloud", epoch}`; allternit-api records the
//! newest cloud epoch it applied (`computer_breaker::claim_cloud_epoch`) and
//! never notifies cloud back for a `source: "cloud"` stop, so a stop cannot
//! loop. At relay connect ([`on_runtime_connected`], called from
//! `runtime_relay::runtime_socket`) the runtime is sent the newest epoch with
//! `before` = its time; a runtime that has not applied it stops only the runs
//! it started before that time.
//!
//! **Auth.** Stopping never acts, so any person's session of the owner may
//! stop all, and so may any of the owner's paired runtimes. The forward goes
//! over the signed relay (`relay_request_no_wake`): only already-connected
//! runtimes are reached, and nothing is woken (a sleeping cloud computer gets
//! the epoch when it wakes). The list is a person's session only.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

use axum::{
    body::Bytes,
    extract::{RawQuery, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use chrono::{DateTime, Utc};
use serde_json::{json, Value};
use sqlx::PgPool;

use super::runtime_relay::{connected_runtime_ids, relay_request_no_wake, NoWakeRelay, RelayRequest};
use crate::ApiState;

pub const STOP_ALL_PATH: &str = "/api/v1/computer-agents/stop-all";
pub const LIST_PATH: &str = "/api/v1/computer-agents";
/// The same paths on the runtime's allternit-api.
const RUNTIME_STOP_ALL_PATH: &str = "/api/v1/computer-agents/stop-all";
const RUNTIME_LIST_PATH: &str = "/api/v1/computer-agents";
/// One runtime's answer, at most.
pub const FORWARD_TIMEOUT: Duration = Duration::from_secs(5);
const MAX_BODY_BYTES: usize = 8 * 1024;
const MAX_ANSWER_BYTES: usize = 2 * 1024 * 1024;
const REASON_MAX: usize = 200;
/// The list filters passed through to each runtime (nothing else is).
const LIST_KEYS: [&str; 4] = ["status", "session_id", "bot_id", "computer_id"];

pub fn routes() -> Router<Arc<ApiState>> {
    Router::new().route(STOP_ALL_PATH, post(stop_all_route)).route(LIST_PATH, get(list_route))
}

fn err(status: StatusCode, code: &str, message: &str) -> Response {
    (status, Json(json!({ "error": code, "message": message }))).into_response()
}

fn clip(v: Option<&str>, n: usize) -> Option<String> {
    let t = v?.trim();
    (!t.is_empty()).then(|| t.chars().take(n).collect())
}

/// Who pressed Stop all, as the caller said (stored on the epoch row only).
fn source_of(v: Option<&str>) -> String {
    match v.map(str::trim) {
        Some(s @ ("person" | "hotkey" | "driver" | "agent")) => s.to_string(),
        _ => "person".to_string(),
    }
}

// ---------------------------------------------------------------- epochs

/// One stored epoch.
#[derive(Debug, Clone, PartialEq)]
pub struct Epoch {
    pub epoch: i64,
    pub reason: Option<String>,
    pub created_at: DateTime<Utc>,
}

/// Store the owner's next epoch. Two stop-alls at once race on the primary
/// key; the loser takes the next number.
pub async fn next_epoch(db: &PgPool, owner: &str, reason: Option<&str>, source: &str, origin: Option<&str>) -> Result<Epoch, sqlx::Error> {
    let mut last_err = None;
    for _ in 0..4 {
        let res: Result<(i64, DateTime<Utc>), sqlx::Error> = sqlx::query_as(
            "INSERT INTO computer_stop_epochs (owner_user_id, epoch, reason, source, origin_runtime_id)
             SELECT $1, COALESCE(MAX(epoch), 0) + 1, $2, $3, $4 FROM computer_stop_epochs WHERE owner_user_id = $1
             RETURNING epoch, created_at",
        )
        .bind(owner)
        .bind(reason)
        .bind(source)
        .bind(origin)
        .fetch_one(db)
        .await;
        match res {
            Ok((epoch, created_at)) => return Ok(Epoch { epoch, reason: reason.map(str::to_string), created_at }),
            Err(sqlx::Error::Database(e)) if e.code().as_deref() == Some("23505") => last_err = Some(sqlx::Error::Database(e)),
            Err(e) => return Err(e),
        }
    }
    Err(last_err.unwrap_or(sqlx::Error::RowNotFound))
}

/// The owner's newest epoch, if any.
pub async fn latest_epoch(db: &PgPool, owner: &str) -> Result<Option<Epoch>, sqlx::Error> {
    let row: Option<(i64, Option<String>, DateTime<Utc>)> =
        sqlx::query_as("SELECT epoch, reason, created_at FROM computer_stop_epochs WHERE owner_user_id = $1 ORDER BY epoch DESC LIMIT 1")
            .bind(owner)
            .fetch_optional(db)
            .await?;
    Ok(row.map(|(epoch, reason, created_at)| Epoch { epoch, reason, created_at }))
}

// ---------------------------------------------------------------- fan-out

/// The owner's paired runtimes, split into `(online, offline)`. Online = a
/// live relay connection right now.
pub async fn owner_runtimes(db: &PgPool, owner: &str) -> Result<(Vec<String>, Vec<String>), sqlx::Error> {
    let ids: Vec<String> = sqlx::query_scalar(
        "SELECT id FROM runtime_devices WHERE user_id = $1 AND revoked_at IS NULL AND credential_expires_at > CURRENT_TIMESTAMP
         ORDER BY last_seen_at DESC NULLS LAST, created_at DESC",
    )
    .bind(owner)
    .fetch_all(db)
    .await?;
    let connected: HashSet<String> = connected_runtime_ids().await;
    Ok(ids.into_iter().partition(|id| connected.contains(id)))
}

/// One signed call to an online runtime, never waking it, [`FORWARD_TIMEOUT`]
/// for the whole answer. `Ok((status, json))` when it answered.
async fn call_runtime(db: &PgPool, owner: &str, runtime_id: &str, method: &str, path: &str, body: Option<&Value>) -> Result<(u16, Value), String> {
    let call = async {
        let (headers, body) = match body {
            Some(b) => (HashMap::from([("content-type".to_string(), "application/json".to_string())]), b.to_string()),
            None => (HashMap::new(), String::new()),
        };
        let request = RelayRequest { method: method.to_string(), path: path.to_string(), headers, body, body_encoding: "utf8".to_string() };
        let response = match relay_request_no_wake(db, owner, runtime_id, request, HashMap::new()).await {
            Ok(NoWakeRelay::Response(r)) => r,
            Ok(NoWakeRelay::Offline) => return Err("offline".to_string()),
            Err(e) => return Err(e.to_string()),
        };
        let status = response.status().as_u16();
        let bytes = axum::body::to_bytes(response.into_body(), MAX_ANSWER_BYTES).await.map_err(|e| e.to_string())?;
        // The relay's own refusals, as opposed to the runtime's answers.
        let value: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
        if matches!(status, 503 | 504) && matches!(value["error"].as_str(), Some("runtime_offline" | "runtime_timeout")) {
            return Err(value["error"].as_str().unwrap_or("offline").to_string());
        }
        Ok((status, value))
    };
    match tokio::time::timeout(FORWARD_TIMEOUT, call).await {
        Ok(r) => r,
        Err(_) => Err("timeout".to_string()),
    }
}

/// The same call to each runtime in `ids`, in parallel.
async fn call_each(db: &PgPool, owner: &str, ids: &[String], method: &str, path: &str, body: Option<&Value>) -> Vec<(String, Result<(u16, Value), String>)> {
    let calls = ids.iter().map(|id| async move { (id.clone(), call_runtime(db, owner, id, method, path, body).await) });
    futures::future::join_all(calls).await
}

// ---------------------------------------------------------------- stop all

/// The stop-all answer (see the module docs).
pub async fn stop_all(db: &PgPool, owner: &str, reason: Option<&str>, source: &str, origin: Option<&str>) -> Result<Value, sqlx::Error> {
    let epoch = next_epoch(db, owner, reason, source, origin).await?;
    let (online, offline) = owner_runtimes(db, owner).await?;
    let online: Vec<String> = online.into_iter().filter(|id| Some(id.as_str()) != origin).collect();
    let mut unreachable: Vec<String> = offline.into_iter().filter(|id| Some(id.as_str()) != origin).collect();
    let body = json!({ "reason": reason, "source": "cloud", "epoch": epoch.epoch });
    let mut stopped = 0u64;
    let mut run_ids: Vec<Value> = Vec::new();
    let mut runtimes: Vec<Value> = Vec::new();
    for (runtime_id, answer) in call_each(db, owner, &online, "POST", RUNTIME_STOP_ALL_PATH, Some(&body)).await {
        match answer {
            Ok((status, v)) if (200..300).contains(&status) => {
                let n = v["stopped"].as_u64().unwrap_or(0);
                let ids = v["run_ids"].as_array().cloned().unwrap_or_default();
                stopped += n;
                run_ids.extend(ids.iter().cloned());
                runtimes.push(json!({ "runtime_id": &runtime_id, "stopped": n, "run_ids": ids }));
            }
            Ok((status, v)) => {
                let code = v["error"].as_str().map(str::to_string).unwrap_or_else(|| format!("http_{status}"));
                runtimes.push(json!({ "runtime_id": &runtime_id, "error": code }));
                unreachable.push(runtime_id);
            }
            Err(e) => {
                runtimes.push(json!({ "runtime_id": &runtime_id, "error": e }));
                unreachable.push(runtime_id);
            }
        }
    }
    tracing::info!(owner, epoch = epoch.epoch, stopped, runtimes = runtimes.len(), unreachable = unreachable.len(), source, "computer agents: stop all");
    Ok(json!({ "stopped": stopped, "run_ids": run_ids, "epoch": epoch.epoch, "runtimes": runtimes, "unreachable": unreachable }))
}

/// `POST /api/v1/computer-agents/stop-all {reason?, source?}`.
async fn stop_all_route(State(state): State<Arc<ApiState>>, headers: HeaderMap, body: Bytes) -> Response {
    if body.len() > MAX_BODY_BYTES {
        return err(StatusCode::PAYLOAD_TOO_LARGE, "body_too_large", "The request is too large.");
    }
    // A paired runtime signs; anything else must be a person's session.
    let signed = headers.contains_key(super::runtime_events::RUNTIME_ID_HEADER);
    let (owner, origin) = if signed {
        match super::runtime_events::authenticate_runtime(&state.db, &headers, "POST", STOP_ALL_PATH, &body, Utc::now().timestamp()).await {
            Ok((owner, runtime_id)) => (owner, Some(runtime_id)),
            Err(resp) => return resp,
        }
    } else {
        match super::connections::session_user(&state, &headers).await {
            Ok(u) => (u, None),
            Err(e) => return e.into_response(),
        }
    };
    let req: Value = if body.is_empty() { json!({}) } else { serde_json::from_slice(&body).unwrap_or(Value::Null) };
    if !req.is_object() {
        return err(StatusCode::BAD_REQUEST, "invalid_body", "The body must be a JSON object.");
    }
    let reason = clip(req["reason"].as_str(), REASON_MAX);
    let source = source_of(req["source"].as_str());
    match stop_all(&state.db, &owner, reason.as_deref(), &source, origin.as_deref()).await {
        Ok(v) => Json(v).into_response(),
        Err(e) => {
            tracing::error!(error = %e, "computer agents: stop all not stored");
            err(StatusCode::SERVICE_UNAVAILABLE, "unavailable", "Stop all couldn't be sent to your other computers. Stop them on each computer.")
        }
    }
}

/// At relay connect (`runtime_relay::runtime_socket`, after `authenticated`):
/// send the owner's newest epoch to the runtime, with `before` = the epoch's
/// time. The runtime applies it only when it is newer than the last one it
/// applied, and then stops only the runs it started before `before`.
/// Best effort; returns the runtime's answer for tests.
pub async fn on_runtime_connected(db: &PgPool, runtime_id: &str) -> Option<Result<(u16, Value), String>> {
    let owner: Option<String> = sqlx::query_scalar("SELECT user_id FROM runtime_devices WHERE id = $1 AND revoked_at IS NULL")
        .bind(runtime_id)
        .fetch_optional(db)
        .await
        .ok()
        .flatten();
    let owner = owner?;
    // No table yet (a schema without migration 175) or no epoch: nothing to send.
    let epoch = latest_epoch(db, &owner).await.ok().flatten()?;
    let body = json!({
        "reason": epoch.reason,
        "source": "cloud",
        "epoch": epoch.epoch,
        "before": epoch.created_at.to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
    });
    let answer = call_runtime(db, &owner, runtime_id, "POST", RUNTIME_STOP_ALL_PATH, Some(&body)).await;
    match &answer {
        Ok((status, v)) if (200..300).contains(status) => {
            if v["stopped"].as_u64().unwrap_or(0) > 0 {
                tracing::info!(runtime_id, epoch = epoch.epoch, stopped = v["stopped"].as_u64(), "computer agents: missed stop epoch applied at connect");
            }
        }
        other => tracing::debug!(runtime_id, epoch = epoch.epoch, ?other, "computer agents: stop epoch not applied at connect"),
    }
    Some(answer)
}

// ---------------------------------------------------------------- merged list

/// Rank of a breaker state: any tripped or paused beats closed.
fn breaker_rank(b: &Value) -> u8 {
    match b["state"].as_str() {
        Some("tripped") => 2,
        Some("paused") => 1,
        _ => 0,
    }
}

/// Merge the runtimes' `{agents, breaker, counts}` answers: every row gets
/// its `runtime_id`, newest `updated_at` first; counts add up; the worst
/// breaker wins (with its `runtime_id`).
pub fn merge_lists(answers: Vec<(String, Value)>) -> Value {
    let mut agents: Vec<Value> = Vec::new();
    let mut counts = serde_json::Map::new();
    let mut breaker = json!({ "state": "closed", "scopes": [], "reason": null, "since": null });
    for (runtime_id, v) in answers {
        for mut a in v["agents"].as_array().cloned().unwrap_or_default() {
            if let Some(o) = a.as_object_mut() {
                o.insert("runtime_id".into(), json!(&runtime_id));
                agents.push(a);
            }
        }
        if let Some(c) = v["counts"].as_object() {
            for (k, n) in c {
                if let Some(n) = n.as_i64() {
                    let sum = counts.get(k).and_then(Value::as_i64).unwrap_or(0) + n;
                    counts.insert(k.clone(), json!(sum));
                }
            }
        }
        let b = &v["breaker"];
        if b.is_object() && breaker_rank(b) > breaker_rank(&breaker) {
            breaker = b.clone();
            breaker["runtime_id"] = json!(&runtime_id);
        }
    }
    agents.sort_by(|a, b| b["updated_at"].as_str().unwrap_or("").cmp(a["updated_at"].as_str().unwrap_or("")));
    json!({ "agents": agents, "breaker": breaker, "counts": Value::Object(counts) })
}

/// The list filters, re-encoded from the allowed keys only.
fn list_query(raw: Option<&str>) -> String {
    let pairs: Vec<String> = raw
        .unwrap_or("")
        .split('&')
        .filter_map(|p| p.split_once('='))
        .filter(|(k, v)| LIST_KEYS.contains(k) && !v.is_empty() && v.len() <= 200 && v.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_.:%".contains(&b)))
        .map(|(k, v)| format!("{k}={v}"))
        .collect();
    if pairs.is_empty() { String::new() } else { format!("?{}", pairs.join("&")) }
}

/// The merged list for `owner` (see [`merge_lists`]), plus `unreachable[]`.
pub async fn merged_list(db: &PgPool, owner: &str, raw_query: Option<&str>) -> Result<Value, sqlx::Error> {
    let (online, mut unreachable) = owner_runtimes(db, owner).await?;
    let path = format!("{RUNTIME_LIST_PATH}{}", list_query(raw_query));
    let mut answers = Vec::new();
    for (runtime_id, answer) in call_each(db, owner, &online, "GET", &path, None).await {
        match answer {
            Ok((status, v)) if (200..300).contains(&status) && v["agents"].is_array() => answers.push((runtime_id, v)),
            _ => unreachable.push(runtime_id),
        }
    }
    let mut out = merge_lists(answers);
    out["unreachable"] = json!(unreachable);
    Ok(out)
}

/// `GET /api/v1/computer-agents?status=…`: a person's session only.
async fn list_route(State(state): State<Arc<ApiState>>, headers: HeaderMap, RawQuery(query): RawQuery) -> Response {
    if let Some(reason) = super::kernel_relay::machine_marker(&headers) {
        return err(StatusCode::FORBIDDEN, "forbidden_caller", reason);
    }
    let owner = match super::connections::session_user(&state, &headers).await {
        Ok(u) => u,
        Err(e) => return e.into_response(),
    };
    match merged_list(&state.db, &owner, query.as_deref()).await {
        Ok(v) => Json(v).into_response(),
        Err(e) => {
            tracing::error!(error = %e, "computer agents: list failed");
            err(StatusCode::SERVICE_UNAVAILABLE, "unavailable", "The agent list couldn't be read.")
        }
    }
}

#[cfg(test)]
#[path = "computer_agents_tests.rs"]
mod tests;
