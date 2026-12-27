//! Holds for Mac device writes (native Mac host, contract
//! `docs/contracts/CONTRACT-device-mac-2026-12-11.md` §8, decision D6).
//!
//! Desktop never calls the Mac host for a write (`device.calendar.create`, `device.calendar.delete`,
//! `device.reminders.create`, `device.reminders.update`). It asks for a hold here, a person
//! approves it on a full review screen, then Desktop claims it once and calls the host.
//!
//! - `POST /api/v1/device-mac/holds` `{deviceSerial, deviceName?, method, params, sessionId?}` →
//!   `{"held": true, "holdId", "inboxId": "approval:<id>", "payloadHash", "expiresAt"}`.
//!   400 `bad_params` for a serial that is not `mac:…` or `win:…`, a method that is not a Mac write, or
//!   params that are not an object.
//! - `GET /api/v1/device-mac/holds/:id` → `{"holdId", "state", "outcome"}`; `state` is
//!   `pending | approved | denied | expired | claimed | reported`.
//! - `POST /api/v1/device-mac/holds/:id/claim` → `{"state": "claimed", "deviceSerial", "method",
//!   "params", "payloadHash"}` once. 409 `not_approved` (pending or denied), `expired`,
//!   `already_claimed`.
//! - `POST /api/v1/device-mac/holds/:id/result` `{"outcome": "ok" | "unknown", "result"?}` →
//!   `{"state": "reported", "outcome"}` once, only after a claim. `unknown` = the call left and no
//!   answer came: recorded, never retried (the claim is spent).
//!
//! The hold is a `gateway_approvals` row (authority `allternit`, action [`ACTION`]) made through
//! [`crate::gateway_runner::create_approval`], the same way `messages_mac` holds an iMessage. It
//! expires [`HOLD_TTL_MINUTES`] after it is made (`expires_at` in `phone_messages::ts` form; the
//! phone messages expiry waiter closes it). In the inbox it is an `approval` with subkind
//! [`SUBKIND`]; approve there runs [`approve_gate`] (full review surface only, else 409
//! `review_required`; the `payloadHash` shown, else 409 `changed`; before the deadline, else 409
//! `expired`), then `gateway_runner::respond_reviewed_text`. Every other approve path refuses it
//! (`gateway_runner::is_text_action` names [`ACTION`]). Deny works from anywhere.
//!
//! The outcome is written into the row's `detail_json` (`outcome`, `result`, `reportedAt`): no
//! new table or column.

use std::sync::Arc;

use axum::{
    extract::{Path, State},
    http::StatusCode,
    response::IntoResponse,
    routing::{get, post},
    Extension, Json, Router,
};
use rusqlite::{params, OptionalExtension};
use serde::Deserialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use crate::auth::AuthUser;
use crate::db::DbHandle;
use crate::AppState;

/// The one `gateway_approvals.action` for every Mac device write.
pub const ACTION: &str = "mac device write";
/// The inbox subkind of a Mac device write hold.
pub const SUBKIND: &str = "device_write";
/// Contract §8: 30 minutes.
pub const HOLD_TTL_MINUTES: i64 = 30;
/// The thread a hold lands in when no bot session asked.
const OWNER_THREAD: &str = "device-mac";
/// Write methods and their hold kinds (contract §8, frozen).
const KINDS: &[(&str, &str)] = &[
    ("device.calendar.create", "mac_calendar_create"),
    ("device.calendar.delete", "mac_calendar_delete"),
    ("device.reminders.create", "mac_reminders_create"),
    ("device.reminders.update", "mac_reminders_update"),
];

/// The hold kind for a Mac write method; `None` = not a Mac write (reads never hold).
pub fn kind_for(method: &str) -> Option<&'static str> {
    KINDS.iter().find(|(m, _)| *m == method).map(|(_, k)| *k)
}

/// JSON with every object's keys sorted (recursively), compact, as `JSON.stringify` writes it.
pub fn canonical_json(v: &Value) -> String {
    match v {
        Value::Object(m) => {
            let mut keys: Vec<&String> = m.keys().collect();
            keys.sort();
            let parts: Vec<String> = keys.iter().map(|k| format!("{}:{}", Value::String((*k).clone()), canonical_json(&m[*k]))).collect();
            format!("{{{}}}", parts.join(","))
        }
        Value::Array(a) => format!("[{}]", a.iter().map(canonical_json).collect::<Vec<_>>().join(",")),
        other => other.to_string(),
    }
}

/// Contract §8: SHA-256 hex of `"device.write/v1\0" + serial + "\0" + method + "\0" + canonical params`.
pub fn payload_hash(serial: &str, method: &str, params: &Value) -> String {
    let mut h = Sha256::new();
    h.update(b"device.write/v1\0");
    h.update(serial.as_bytes());
    h.update(b"\0");
    h.update(method.as_bytes());
    h.update(b"\0");
    h.update(canonical_json(params).as_bytes());
    hex::encode(h.finalize())
}

/// The human line the review screen shows. The push stays content-free (it names only the action).
fn summary(method: &str, p: &Value) -> String {
    let s = |k: &str| p[k].as_str().filter(|v| !v.trim().is_empty()).map(str::to_string);
    let title = s("title").map(|t| format!("'{t}'"));
    let target = title.clone().or_else(|| s("id").or_else(|| s("eventId")).or_else(|| s("reminderId")).map(|i| format!("id {i}"))).unwrap_or_default();
    match method {
        "device.calendar.create" => format!("Create event {}{}", title.unwrap_or_default(), s("start").map(|t| format!(" at {t}")).unwrap_or_default()),
        "device.calendar.delete" => format!("Delete event {target}"),
        "device.reminders.create" => format!("Create reminder {}{}", title.unwrap_or_default(), s("due").map(|t| format!(" due {t}")).unwrap_or_default()),
        _ => format!("Update reminder {target}"),
    }
    .trim()
    .to_string()
}

type Refusal = (StatusCode, Value);

fn refuse(status: StatusCode, code: &str, message: &str) -> Refusal {
    (status, json!({ "error": code, "code": code.to_uppercase(), "message": message }))
}

/// The bot thread and session a hold belongs to (the session's thread, else the owner's own).
fn cx_for(db: &DbHandle, owner: &str, session: Option<&str>) -> crate::gateway_runner::Cx {
    let mut cx = crate::gateway_runner::Cx {
        owner: owner.into(),
        thread_id: OWNER_THREAD.into(),
        bot_id: String::new(),
        generation: 1,
        session_id: String::new(),
        exec: json!({ "vendor": "device" }),
    };
    let Some(sid) = session.filter(|s| !s.is_empty()) else { return cx };
    cx.session_id = sid.into();
    let row: Option<(String, i64, String)> = db.connect().ok().and_then(|c| {
        c.query_row(
            "SELECT s.thread_id, s.generation, t.bot_id FROM bot_thread_sessions s JOIN bot_threads t ON t.id = s.thread_id WHERE s.session_id = ?1 AND t.user_id = ?2 ORDER BY s.generation DESC LIMIT 1",
            params![sid, owner],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()
        .ok()
        .flatten()
    });
    match row {
        Some((thread_id, generation, bot_id)) => {
            cx.thread_id = thread_id;
            cx.generation = generation;
            cx.bot_id = bot_id;
        }
        None => cx.bot_id = db.get_session_metadata(sid).ok().flatten().and_then(|m| m["agentId"].as_str().map(str::to_string)).unwrap_or_default(),
    }
    cx
}

#[derive(Deserialize)]
pub struct HoldBody {
    #[serde(rename = "deviceSerial")]
    pub device_serial: String,
    #[serde(rename = "deviceName", default)]
    pub device_name: Option<String>,
    pub method: String,
    #[serde(default)]
    pub params: Value,
    #[serde(rename = "sessionId", default)]
    pub session_id: Option<String>,
}

/// Insert the hold. Principal = the signed-in owner, never a field of the request.
pub fn hold(db: &DbHandle, owner: &str, b: &HoldBody) -> Result<Value, Refusal> {
    let serial = b.device_serial.trim();
    // Windows writes use the same hold path (contract section 8, step 17).
    if !(serial.starts_with("mac:") || serial.starts_with("win:")) || serial.len() <= 4 {
        return Err(refuse(StatusCode::BAD_REQUEST, "bad_params", "deviceSerial must be a Mac or Windows serial (mac:… or win:…)."));
    }
    let Some(kind) = kind_for(&b.method) else {
        return Err(refuse(StatusCode::BAD_REQUEST, "bad_params", "method must be a Mac write: device.calendar.create/delete or device.reminders.create/update."));
    };
    if !b.params.is_object() {
        return Err(refuse(StatusCode::BAD_REQUEST, "bad_params", "params must be an object."));
    }
    let internal = |e: String| refuse(StatusCode::INTERNAL_SERVER_ERROR, "internal", &e);
    let hash = payload_hash(serial, &b.method, &b.params);
    let expires = crate::phone_messages::ts(chrono::Utc::now() + chrono::Duration::minutes(HOLD_TTL_MINUTES));
    let detail = json!({
        "kind": kind, "subkind": SUBKIND, "deviceSerial": serial,
        "deviceName": b.device_name.as_deref().map(str::trim).filter(|n| !n.is_empty()).unwrap_or("Mac"),
        "principal": owner, "method": b.method, "params": b.params, "summary": summary(&b.method, &b.params),
        "payloadHash": hash, "expiresAt": expires, "approveFrom": crate::phone_messages::FULL_REVIEW_SURFACES,
    });
    let cx = cx_for(db, owner, b.session_id.as_deref());
    let aid = crate::gateway_runner::create_approval(db, &cx, "allternit", ACTION, None, detail, None).map_err(|e| internal(e.message))?;
    let conn = db.connect().map_err(|e| internal(e.to_string()))?;
    conn.execute("UPDATE gateway_approvals SET expires_at = ?1 WHERE id = ?2", params![expires, aid]).map_err(|e| internal(e.to_string()))?;
    crate::phone_messages::start_expiry_waiter(db);
    crate::phone_messages::expiry_changed();
    Ok(json!({ "held": true, "holdId": aid, "inboxId": format!("approval:{aid}"), "payloadHash": hash, "expiresAt": expires }))
}

struct HoldRow {
    state: String,
    consumed: bool,
    detail: Value,
    past: bool,
}

fn read(conn: &rusqlite::Connection, owner: &str, aid: &str) -> rusqlite::Result<Option<HoldRow>> {
    let row: Option<(String, String, i64, String, Option<String>)> = conn
        .query_row("SELECT action, state, consumed, detail_json, expires_at FROM gateway_approvals WHERE id = ?1 AND owner = ?2", params![aid, owner], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
        })
        .optional()?;
    Ok(row.filter(|r| r.0 == ACTION).map(|(_, state, consumed, detail, expires_at)| HoldRow {
        state,
        consumed: consumed != 0,
        detail: serde_json::from_str(&detail).unwrap_or(Value::Null),
        past: expires_at.as_deref().and_then(|e| chrono::DateTime::parse_from_rfc3339(e).ok()).is_some_and(|t| t <= chrono::Utc::now()),
    }))
}

fn not_found() -> Refusal {
    refuse(StatusCode::NOT_FOUND, "not_found", "No such Mac hold.")
}

/// May this approve go ahead? Before the deadline (409 `expired`), from a full review surface
/// (`phone_messages::FULL_REVIEW_SURFACES`, else 409 `review_required`), with the `payloadHash`
/// the screen showed (else 409 `changed`). The inbox runs it, then the reviewed decide.
pub fn approve_gate(db: &DbHandle, owner: &str, aid: &str, surface: Option<&str>, shown_hash: Option<&str>) -> Result<(), Refusal> {
    let conn = db.connect().map_err(|e| refuse(StatusCode::INTERNAL_SERVER_ERROR, "internal", &e.to_string()))?;
    let row = read(&conn, owner, aid).map_err(|e| refuse(StatusCode::INTERNAL_SERVER_ERROR, "internal", &e.to_string()))?.ok_or_else(not_found)?;
    drop(conn);
    if row.state == "expired" || (row.state == "pending" && row.past) {
        if row.state == "pending" {
            let _ = crate::phone_messages::expire_due(db, chrono::Utc::now());
        }
        return Err(refuse(StatusCode::CONFLICT, "expired", "This hold expired. Ask again if it is still needed."));
    }
    if !surface.is_some_and(|s| crate::phone_messages::FULL_REVIEW_SURFACES.contains(&s)) {
        return Err(refuse(StatusCode::CONFLICT, "review_required", "Open the full review to approve this change to your Mac. You can deny it from here."));
    }
    let want = row.detail["payloadHash"].as_str().unwrap_or("");
    let fresh = payload_hash(row.detail["deviceSerial"].as_str().unwrap_or(""), row.detail["method"].as_str().unwrap_or(""), &row.detail["params"]);
    if want.is_empty() || want != fresh || shown_hash != Some(want) {
        return Err((StatusCode::CONFLICT, json!({ "error": "changed", "code": "CHANGED", "message": "This change is not the one you reviewed. Open it again.", "payloadHash": want })));
    }
    Ok(())
}

/// Claim an approved hold, once: approved, not consumed and before its deadline → consumed, in
/// one transaction. Then the kernel token is spent. Returns what Desktop sends to the host.
pub fn claim(db: &DbHandle, owner: &str, aid: &str) -> Result<Value, Refusal> {
    let internal = |e: rusqlite::Error| refuse(StatusCode::INTERNAL_SERVER_ERROR, "internal", &e.to_string());
    let mut conn = db.connect().map_err(internal)?;
    let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate).map_err(internal)?;
    let row = read(&tx, owner, aid).map_err(internal)?.ok_or_else(not_found)?;
    if row.consumed {
        return Err(refuse(StatusCode::CONFLICT, "already_claimed", "This hold was already used."));
    }
    if row.state == "expired" || row.past {
        if row.state == "approved" {
            tx.execute("UPDATE gateway_approvals SET state = 'expired' WHERE id = ?1 AND state = 'approved' AND consumed = 0", params![aid]).map_err(internal)?;
            tx.commit().map_err(internal)?;
            crate::phone_messages::closed_by_expiry(db, &[aid.to_string()]);
        }
        return Err(refuse(StatusCode::CONFLICT, "expired", "This hold expired. Ask again if it is still needed."));
    }
    if row.state != "approved" {
        return Err((StatusCode::CONFLICT, json!({ "error": "not_approved", "code": "NOT_APPROVED", "state": row.state, "message": "This hold is not approved." })));
    }
    tx.execute("UPDATE gateway_approvals SET consumed = 1 WHERE id = ?1 AND consumed = 0", params![aid]).map_err(internal)?;
    tx.commit().map_err(internal)?;
    if let Err(why) = crate::authority::adapters::gateway::consume(db, aid) {
        return Err(refuse(StatusCode::CONFLICT, "kernel_refused", &why));
    }
    let d = &row.detail;
    Ok(json!({ "state": "claimed", "holdId": aid, "deviceSerial": d["deviceSerial"], "method": d["method"], "params": d["params"], "payloadHash": d["payloadHash"] }))
}

/// Record the outcome of a claimed hold, once. `unknown` is final: the claim is spent, nothing retries.
pub fn report(db: &DbHandle, owner: &str, aid: &str, outcome: &str, result: Option<&Value>) -> Result<Value, Refusal> {
    if !matches!(outcome, "ok" | "unknown") {
        return Err(refuse(StatusCode::BAD_REQUEST, "bad_params", "outcome must be ok or unknown."));
    }
    let internal = |e: rusqlite::Error| refuse(StatusCode::INTERNAL_SERVER_ERROR, "internal", &e.to_string());
    let conn = db.connect().map_err(internal)?;
    let row = read(&conn, owner, aid).map_err(internal)?.ok_or_else(not_found)?;
    if !row.consumed {
        return Err(refuse(StatusCode::CONFLICT, "not_claimed", "Claim the hold before reporting its result."));
    }
    let n = conn
        .execute(
            "UPDATE gateway_approvals SET detail_json = json_set(detail_json, '$.outcome', ?1, '$.result', json(?2), '$.reportedAt', ?3)
             WHERE id = ?4 AND owner = ?5 AND consumed = 1 AND json_extract(detail_json, '$.outcome') IS NULL",
            params![outcome, result.cloned().unwrap_or(Value::Null).to_string(), crate::phone_messages::ts(chrono::Utc::now()), aid, owner],
        )
        .map_err(internal)?;
    if n == 0 {
        return Err(refuse(StatusCode::CONFLICT, "already_reported", "This hold's result is already recorded."));
    }
    Ok(json!({ "state": "reported", "holdId": aid, "outcome": outcome }))
}

fn status(db: &DbHandle, owner: &str, aid: &str) -> Result<Value, Refusal> {
    let conn = db.connect().map_err(|e| refuse(StatusCode::INTERNAL_SERVER_ERROR, "internal", &e.to_string()))?;
    let row = read(&conn, owner, aid).map_err(|e| refuse(StatusCode::INTERNAL_SERVER_ERROR, "internal", &e.to_string()))?.ok_or_else(not_found)?;
    let outcome = row.detail.get("outcome").cloned().unwrap_or(Value::Null);
    let state = match (row.state.as_str(), row.consumed) {
        (_, true) if !outcome.is_null() => "reported",
        (_, true) => "claimed",
        ("pending", _) if row.past => "expired",
        (s, _) => s,
    };
    Ok(json!({ "holdId": aid, "state": state, "outcome": outcome, "expiresAt": row.detail["expiresAt"] }))
}

// ---------------------------------------------------------------- routes

pub fn router() -> Router<Arc<AppState>> {
    Router::new()
        .route("/device-mac/holds", post(post_hold))
        .route("/device-mac/holds/:id", get(get_hold))
        .route("/device-mac/holds/:id/claim", post(post_claim))
        .route("/device-mac/holds/:id/result", post(post_result))
}

async fn run(f: impl FnOnce() -> Result<Value, Refusal> + Send + 'static) -> axum::response::Response {
    match tokio::task::spawn_blocking(f).await {
        Ok(Ok(v)) => Json(v).into_response(),
        Ok(Err((s, v))) => (s, Json(v)).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({ "error": "internal", "message": e.to_string() }))).into_response(),
    }
}

async fn post_hold(State(state): State<Arc<AppState>>, Extension(user): Extension<AuthUser>, Json(b): Json<HoldBody>) -> axum::response::Response {
    let db = state.db.clone();
    run(move || hold(&db, &user.user_id, &b)).await
}

async fn get_hold(State(state): State<Arc<AppState>>, Extension(user): Extension<AuthUser>, Path(id): Path<String>) -> axum::response::Response {
    let db = state.db.clone();
    run(move || status(&db, &user.user_id, &id)).await
}

async fn post_claim(State(state): State<Arc<AppState>>, Extension(user): Extension<AuthUser>, Path(id): Path<String>) -> axum::response::Response {
    let db = state.db.clone();
    run(move || claim(&db, &user.user_id, &id)).await
}

#[derive(Deserialize)]
struct ResultBody {
    outcome: String,
    #[serde(default)]
    result: Option<Value>,
}

async fn post_result(State(state): State<Arc<AppState>>, Extension(user): Extension<AuthUser>, Path(id): Path<String>, Json(b): Json<ResultBody>) -> axum::response::Response {
    let db = state.db.clone();
    run(move || report(&db, &user.user_id, &id, &b.outcome, b.result.as_ref())).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use axum::http::Request;
    use tower::ServiceExt;

    fn user(id: &str) -> AuthUser {
        AuthUser { user_id: id.into(), email: None, name: None, avatar_url: None, tenant_id: None, organization_id: None, organization_role: None, organization_slug: None }
    }

    async fn call(app: &Router, method: &str, uri: &str, body: Option<Value>) -> (StatusCode, Value) {
        let req = Request::builder()
            .method(method)
            .uri(uri)
            .header("content-type", "application/json")
            .header(crate::subscription_routes::HUMAN_PROOF_HEADER, crate::subscription_routes::test_desktop_proof())
            .extension(user("user-a"))
            .body(body.map_or(Body::empty(), |b| Body::from(b.to_string())))
            .unwrap();
        let resp = app.clone().oneshot(req).await.unwrap();
        let status = resp.status();
        let bytes = axum::body::to_bytes(resp.into_body(), 1 << 20).await.unwrap();
        (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
    }

    /// A Mac write is held; approve from a notification (or any non-inbox path) is refused
    /// `review_required`; the iOS sheet with the shown hash approves; the claim works once; an
    /// expired hold refuses approve; deny works from a notification.
    #[tokio::test]
    async fn a_mac_write_is_held_and_released_only_by_a_full_review() {
        let dir = std::env::temp_dir().join(format!("allternit-device-mac-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let st = crate::test_helpers::app_state(&dir).await;
        let app = router().with_state(st.clone());
        let inbox = crate::inbox_needs::needs_router().with_state(st.clone());
        let state_of = |aid: &str| -> String { st.db.connect().unwrap().query_row("SELECT state FROM gateway_approvals WHERE id = ?1", params![aid], |r| r.get(0)).unwrap() };
        let write = json!({ "deviceSerial": "mac:test-1", "deviceName": "Studio Mac", "method": "device.calendar.create", "params": { "title": "Dinner", "start": "2026-12-12T19:00:00Z", "end": "2026-12-12T20:00:00Z" } });

        // Reads never hold; a phone (`app:`) serial is refused.
        let (s, _) = call(&app, "POST", "/device-mac/holds", Some(json!({ "deviceSerial": "mac:test-1", "method": "device.calendar.list", "params": {} }))).await;
        assert_eq!(s, StatusCode::BAD_REQUEST);
        let (s, _) = call(&app, "POST", "/device-mac/holds", Some(json!({ "deviceSerial": "app:phone", "method": "device.calendar.create", "params": {} }))).await;
        assert_eq!(s, StatusCode::BAD_REQUEST);

        // Held, with the frozen payload hash and a 30-minute deadline.
        let (s, v) = call(&app, "POST", "/device-mac/holds", Some(write.clone())).await;
        assert_eq!(s, StatusCode::OK, "{v}");
        let aid = v["holdId"].as_str().unwrap().to_string();
        let hash = v["payloadHash"].as_str().unwrap().to_string();
        let mut h = Sha256::new();
        h.update(b"device.write/v1\0mac:test-1\0device.calendar.create\0{\"end\":\"2026-12-12T20:00:00Z\",\"start\":\"2026-12-12T19:00:00Z\",\"title\":\"Dinner\"}");
        assert_eq!(hash, hex::encode(h.finalize()));
        let left = chrono::DateTime::parse_from_rfc3339(v["expiresAt"].as_str().unwrap()).unwrap().with_timezone(&chrono::Utc) - chrono::Utc::now();
        assert!(left > chrono::Duration::minutes(29) && left <= chrono::Duration::minutes(30));
        let (action, detail): (String, String) = st.db.connect().unwrap().query_row("SELECT action, detail_json FROM gateway_approvals WHERE id = ?1", params![aid], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
        let detail: Value = serde_json::from_str(&detail).unwrap();
        assert_eq!((action.as_str(), detail["kind"].as_str(), detail["principal"].as_str()), (ACTION, Some("mac_calendar_create"), Some("user-a")));

        // In Needs you as a device_write, never inline; the summary carries no title.
        let items = crate::inbox_needs::collect(&st.db.connect().unwrap(), "user-a", 60).unwrap();
        let it = items.iter().find(|i| i["id"] == json!(format!("approval:{aid}"))).expect("hold in the inbox");
        assert_eq!((it["subkind"].as_str(), it["approveInline"].as_bool(), it["payloadHash"].as_str()), (Some(SUBKIND), Some(false), Some(hash.as_str())));
        assert!(!it["summary"].as_str().unwrap().contains("Dinner"));

        // Pending: nothing to claim.
        assert_eq!(call(&app, "POST", &format!("/device-mac/holds/{aid}/claim"), None).await.1["error"], "not_approved");

        // A notification, or any path but the full review, is refused review_required.
        let (s, r) = call(&inbox, "POST", &format!("/inbox/approval:{aid}/approve"), Some(json!({ "surface": "notification", "payloadHash": hash }))).await;
        assert_eq!((s, r["error"].as_str()), (StatusCode::CONFLICT, Some("review_required")), "{r}");
        let tx = crate::gateway_runner::transport(&st);
        let e = crate::gateway_runner::respond_approval(&st.db, tx.as_ref(), "user-a", &aid, "approve", ("user", "user-a"), &crate::authority::adapters::Gate::Person).await.unwrap_err();
        assert_eq!((e.status, e.code.as_str()), (409, "REVIEW_REQUIRED"));
        // The full review with a different hash: changed.
        let (s, r) = call(&inbox, "POST", &format!("/inbox/approval:{aid}/approve"), Some(json!({ "surface": "ios_sheet", "payloadHash": "0".repeat(64) }))).await;
        assert_eq!((s, r["error"].as_str()), (StatusCode::CONFLICT, Some("changed")), "{r}");
        assert_eq!(state_of(&aid), "pending");

        // The iOS sheet with the hash it showed approves.
        let (s, r) = call(&inbox, "POST", &format!("/inbox/approval:{aid}/approve"), Some(json!({ "surface": "ios_sheet", "payloadHash": hash }))).await;
        assert_eq!(s, StatusCode::OK, "{r}");
        assert_eq!(state_of(&aid), "approved");

        // Claimed once, with exactly what was approved; never twice.
        let (s, c) = call(&app, "POST", &format!("/device-mac/holds/{aid}/claim"), None).await;
        assert_eq!(s, StatusCode::OK, "{c}");
        assert_eq!((c["method"].as_str(), c["params"]["title"].as_str(), c["payloadHash"].as_str()), (Some("device.calendar.create"), Some("Dinner"), Some(hash.as_str())));
        let (s, c) = call(&app, "POST", &format!("/device-mac/holds/{aid}/claim"), None).await;
        assert_eq!((s, c["error"].as_str()), (StatusCode::CONFLICT, Some("already_claimed")));

        // `unknown` is recorded once and stays final.
        let (s, _) = call(&app, "POST", &format!("/device-mac/holds/{aid}/result"), Some(json!({ "outcome": "unknown" }))).await;
        assert_eq!(s, StatusCode::OK);
        assert_eq!(call(&app, "POST", &format!("/device-mac/holds/{aid}/result"), Some(json!({ "outcome": "ok" }))).await.1["error"], "already_reported");
        let (_, g) = call(&app, "GET", &format!("/device-mac/holds/{aid}"), None).await;
        assert_eq!((g["state"].as_str(), g["outcome"].as_str()), (Some("reported"), Some("unknown")));

        // An expired hold refuses approve, even from the full review.
        let (_, v) = call(&app, "POST", "/device-mac/holds", Some(write.clone())).await;
        let aid2 = v["holdId"].as_str().unwrap().to_string();
        let past = crate::phone_messages::ts(chrono::Utc::now() - chrono::Duration::minutes(1));
        st.db.connect().unwrap().execute("UPDATE gateway_approvals SET expires_at = ?1 WHERE id = ?2", params![past, aid2]).unwrap();
        let (s, r) = call(&inbox, "POST", &format!("/inbox/approval:{aid2}/approve"), Some(json!({ "surface": "ios_sheet", "payloadHash": v["payloadHash"] }))).await;
        assert_eq!((s, r["error"].as_str()), (StatusCode::CONFLICT, Some("expired")), "{r}");
        assert_eq!(state_of(&aid2), "expired");
        assert_eq!(approve_gate(&st.db, "user-a", &aid2, Some("ios_sheet"), v["payloadHash"].as_str()).unwrap_err().1["error"], "expired");

        // Deny works from a notification.
        let (_, v) = call(&app, "POST", "/device-mac/holds", Some(write)).await;
        let aid3 = v["holdId"].as_str().unwrap().to_string();
        let (s, r) = call(&inbox, "POST", &format!("/inbox/approval:{aid3}/approve"), Some(json!({ "decision": "deny", "surface": "notification" }))).await;
        assert_eq!(s, StatusCode::OK, "{r}");
        assert_eq!(state_of(&aid3), "denied");
    }
}
