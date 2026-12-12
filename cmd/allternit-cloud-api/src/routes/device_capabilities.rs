//! Mac / Windows device capability states (CONTRACT-device-mac-2026-12-11, step 10).
//!
//! * `PUT /api/v1/runtime-devices/me/device-capabilities` — runtime device
//!   credential (same as its heartbeat). Body
//!   `{ serial: "mac:<uuid>"|"win:<uuid>", name?, capabilities: { <cap>: { enabled: bool, available: bool, availability: string } } }`
//!   with `<cap>` in calendar|reminders|contacts|location|home. Replaces the stored map and
//!   answers `{ ok: true, pendingNarrowings: [{ capability, enabled: false }] }`; the pending
//!   list is returned once and then cleared.
//! * `GET /api/v1/devices/capabilities` — user session. `{ devices: [{ serial, platform, name,
//!   online, capabilities, updated_at }] }` (online = reported within 3 minutes).
//! * `POST /api/v1/devices/:serial/capabilities/:capability/set` — user session. Body
//!   `{ enabled: false }` turns it off (stored + queued for Desktop). `enabled: true` is
//!   refused: 403 `{ error: "widen_on_mac" }`; widening happens only on the device.

use axum::{
    extract::{Path, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post, put},
    Json, Router,
};
use chrono::{DateTime, Utc};
use serde::Deserialize;
use serde_json::{json, Map, Value};
use sqlx::PgPool;
use std::sync::Arc;

use super::runtime_pairing::{device_token_from_headers, runtime_device_for_token};
use crate::{ApiError, ApiState};

pub const CAPABILITIES: [&str; 5] = ["calendar", "reminders", "contacts", "location", "home"];
const ONLINE_WINDOW_SECS: i64 = 180;

pub fn routes() -> Router<Arc<ApiState>> {
    Router::new()
        .route("/api/v1/runtime-devices/me/device-capabilities", put(report))
        .route("/api/v1/devices/capabilities", get(list))
        .route("/api/v1/devices/:serial/capabilities/:capability/set", post(set_capability))
}

#[derive(Debug, Deserialize)]
struct ReportBody {
    serial: String,
    #[serde(default)]
    name: Option<String>,
    capabilities: Map<String, Value>,
}

fn bad(msg: &str) -> ApiError {
    ApiError::BadRequest(msg.to_string())
}

fn platform_of(serial: &str) -> Option<&'static str> {
    let id = |p: &str| serial.strip_prefix(p).filter(|r| !r.is_empty() && r.len() <= 100 && !r.chars().any(|c| c.is_whitespace() || c.is_control()));
    if id("mac:").is_some() {
        Some("macos")
    } else if id("win:").is_some() {
        Some("windows")
    } else {
        None
    }
}

/// Validate and normalise the reported map: fixed names, booleans/strings only.
fn validate_caps(raw: &Map<String, Value>) -> Result<Value, ApiError> {
    let mut out = Map::new();
    for (name, entry) in raw {
        if !CAPABILITIES.contains(&name.as_str()) {
            return Err(bad("unknown capability name"));
        }
        let e = entry.as_object().ok_or_else(|| bad("capability entry must be an object"))?;
        let enabled = e.get("enabled").and_then(Value::as_bool).ok_or_else(|| bad("enabled must be a boolean"))?;
        let available = e.get("available").and_then(Value::as_bool).ok_or_else(|| bad("available must be a boolean"))?;
        let availability = e.get("availability").and_then(Value::as_str).ok_or_else(|| bad("availability must be a string"))?;
        if availability.len() > 40 || availability.chars().any(|c| c.is_control()) {
            return Err(bad("availability too long"));
        }
        out.insert(name.clone(), json!({ "enabled": enabled, "available": available, "availability": availability }));
    }
    Ok(Value::Object(out))
}

/// Store the device's reported map; return (and clear) pending narrowings.
pub async fn store_report(
    db: &PgPool,
    account_id: &str,
    runtime_id: &str,
    body_serial: &str,
    name: Option<&str>,
    caps: &Value,
) -> Result<Vec<Value>, ApiError> {
    let platform = platform_of(body_serial).ok_or_else(|| bad("serial must start with mac: or win:"))?;
    let mut tx = db.begin().await?;
    let pending: Option<Value> = sqlx::query_scalar(
        "SELECT pending_narrowing FROM device_capabilities WHERE account_id = $1 AND serial = $2 FOR UPDATE",
    )
    .bind(account_id)
    .bind(body_serial)
    .fetch_optional(&mut *tx)
    .await?;
    let pending = pending.and_then(|v| v.as_array().cloned()).unwrap_or_default();
    // A narrowing wins over a stale report: Desktop applies it now, so the stored
    // map shows it off from the moment it is handed over.
    let mut stored = caps.clone();
    for n in &pending {
        if let Some(entry) = n.get("capability").and_then(Value::as_str).and_then(|c| stored.get_mut(c)) {
            entry["enabled"] = json!(false);
        }
    }
    sqlx::query(
        "INSERT INTO device_capabilities (account_id, serial, platform, name, runtime_id, device_capabilities, pending_narrowing, updated_at)
         VALUES ($1, $2, $3, $4, $5, $6, '[]'::jsonb, now())
         ON CONFLICT (account_id, serial) DO UPDATE
           SET platform = EXCLUDED.platform, name = COALESCE(EXCLUDED.name, device_capabilities.name),
               runtime_id = EXCLUDED.runtime_id, device_capabilities = EXCLUDED.device_capabilities,
               pending_narrowing = '[]'::jsonb, updated_at = now()",
    )
    .bind(account_id)
    .bind(body_serial)
    .bind(platform)
    .bind(name.map(|n| n.trim().chars().take(256).collect::<String>()).filter(|n| !n.is_empty()))
    .bind(runtime_id)
    .bind(&stored)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(pending)
}

async fn report(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    Json(body): Json<ReportBody>,
) -> Result<Response, ApiError> {
    let token = device_token_from_headers(&headers)
        .ok_or_else(|| ApiError::Unauthorized("Runtime credential required".to_string()))?;
    let device = runtime_device_for_token(&state.db, token, None).await?;
    let serial = body.serial.trim().to_string();
    let caps = validate_caps(&body.capabilities)?;
    let pending = store_report(&state.db, &device.user_id, &device.id, &serial, body.name.as_deref(), &caps).await?;
    Ok(Json(json!({ "ok": true, "pendingNarrowings": pending })).into_response())
}

#[derive(Debug, sqlx::FromRow)]
struct Row {
    serial: String,
    platform: String,
    name: Option<String>,
    device_capabilities: Value,
    updated_at: DateTime<Utc>,
}

pub async fn devices_for_account(db: &PgPool, account_id: &str) -> Result<Vec<Value>, sqlx::Error> {
    let rows = sqlx::query_as::<_, Row>(
        "SELECT serial, platform, name, device_capabilities, updated_at FROM device_capabilities
         WHERE account_id = $1 ORDER BY serial",
    )
    .bind(account_id)
    .fetch_all(db)
    .await?;
    let now = Utc::now();
    Ok(rows
        .into_iter()
        .map(|r| {
            json!({
                "serial": r.serial,
                "platform": r.platform,
                "name": r.name,
                "online": (now - r.updated_at).num_seconds() <= ONLINE_WINDOW_SECS,
                "capabilities": r.device_capabilities,
                "updated_at": r.updated_at.to_rfc3339(),
            })
        })
        .collect())
}

async fn list(State(state): State<Arc<ApiState>>, headers: HeaderMap) -> Result<Response, ApiError> {
    let user = super::connections::session_user(&state, &headers).await?;
    let devices = devices_for_account(&state.db, &user).await?;
    Ok(Json(json!({ "devices": devices })).into_response())
}

#[derive(Debug, Deserialize)]
struct SetBody {
    enabled: bool,
}

/// Turn one capability off; `Ok(false)` = unknown device or capability not reported.
pub async fn narrow(db: &PgPool, account_id: &str, serial: &str, capability: &str) -> Result<bool, sqlx::Error> {
    let result = sqlx::query(
        "UPDATE device_capabilities
            SET device_capabilities = jsonb_set(device_capabilities, ARRAY[$3::text, 'enabled'], 'false'::jsonb),
                pending_narrowing = CASE WHEN pending_narrowing @> jsonb_build_array(jsonb_build_object('capability', $3::text, 'enabled', false))
                                         THEN pending_narrowing
                                         ELSE pending_narrowing || jsonb_build_array(jsonb_build_object('capability', $3::text, 'enabled', false)) END
          WHERE account_id = $1 AND serial = $2 AND device_capabilities ? $3",
    )
    .bind(account_id)
    .bind(serial)
    .bind(capability)
    .execute(db)
    .await?;
    Ok(result.rows_affected() > 0)
}

async fn set_capability(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    Path((serial, capability)): Path<(String, String)>,
    Json(body): Json<SetBody>,
) -> Result<Response, ApiError> {
    let user = super::connections::session_user(&state, &headers).await?;
    if body.enabled {
        return Ok((
            StatusCode::FORBIDDEN,
            Json(json!({ "error": "widen_on_mac", "message": "Turning a capability on is done on the device itself." })),
        )
            .into_response());
    }
    if platform_of(&serial).is_none() || !CAPABILITIES.contains(&capability.as_str()) {
        return Err(bad("unknown device serial or capability"));
    }
    if !narrow(&state.db, &user, &serial, &capability).await? {
        return Err(ApiError::NotFound("device or capability not found".to_string()));
    }
    Ok(Json(json!({ "ok": true, "serial": serial, "capability": capability, "enabled": false, "pending": true })).into_response())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::routes::test_support::test_pool;

    const USER: &str = "user_a";

    async fn pool() -> PgPool {
        let db = test_pool().await;
        sqlx::raw_sql(&include_str!("../../migrations_pg/190_runtime_device_capabilities.sql").replace("public.", ""))
            .execute(&db)
            .await
            .unwrap();
        db
    }

    fn cap(enabled: bool) -> Value {
        json!({ "enabled": enabled, "available": true, "availability": "available" })
    }

    #[tokio::test]
    #[serial_test::serial]
    async fn report_list_narrow_once() {
        let db = pool().await;
        let raw = json!({ "calendar": cap(true), "reminders": cap(true) });
        let caps = validate_caps(raw.as_object().unwrap()).unwrap();
        let serial = "mac:abc-123";
        let first = store_report(&db, USER, "rt1", serial, Some("Joe's Mac"), &caps).await.unwrap();
        assert!(first.is_empty());

        // List returns the frozen row shape.
        let list = devices_for_account(&db, USER).await.unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0]["serial"], "mac:abc-123");
        assert_eq!(list[0]["platform"], "macos");
        assert_eq!(list[0]["name"], "Joe's Mac");
        assert_eq!(list[0]["online"], true);
        assert_eq!(list[0]["capabilities"]["calendar"], cap(true));
        assert!(list[0]["updated_at"].is_string());

        // Turn-on is refused before any storage: validation of the route body is the
        // 403 branch; here the storage path must not widen anything.
        assert!(narrow(&db, USER, serial, "calendar").await.unwrap());
        assert!(!narrow(&db, USER, serial, "home").await.unwrap(), "unreported capability");
        assert!(!narrow(&db, "user_b", serial, "calendar").await.unwrap(), "other account");
        let list = devices_for_account(&db, USER).await.unwrap();
        assert_eq!(list[0]["capabilities"]["calendar"]["enabled"], false);

        // Next report (Desktop still says enabled) gets the narrowing exactly once.
        let second = store_report(&db, USER, "rt1", serial, None, &caps).await.unwrap();
        assert_eq!(second, vec![json!({ "capability": "calendar", "enabled": false })]);
        let third = store_report(&db, USER, "rt1", serial, None, &caps).await.unwrap();
        assert!(third.is_empty());
    }

    #[test]
    fn validation_and_widen_refusal_shape() {
        assert!(platform_of("mac:x").is_some() && platform_of("win:x").is_some());
        assert!(platform_of("app:x").is_none() && platform_of("mac:").is_none());
        let bad_name = json!({ "email": cap(true) });
        assert!(validate_caps(bad_name.as_object().unwrap()).is_err());
        let bad_type = json!({ "calendar": { "enabled": "yes", "available": true, "availability": "x" } });
        assert!(validate_caps(bad_type.as_object().unwrap()).is_err());
    }

    #[tokio::test]
    #[serial_test::serial]
    async fn routes_report_list_turn_on_refused_turn_off_once() {
        use crate::routes::test_support::{seed_runtime_device, test_state, MockGateway};
        use axum::body::Body;
        use axum::http::Request;
        use tower::ServiceExt;

        let state = test_state(Arc::new(MockGateway::new(None, vec![]))).await;
        sqlx::raw_sql(include_str!("../../migrations_pg/190_runtime_device_capabilities.sql").replace("public.", "").as_str())
            .execute(&state.db)
            .await
            .unwrap();
        seed_runtime_device(&state.db, "rt1", USER).await;
        let token = "allternit_runtime_rt1";
        let hash = crate::routes::runtime_pairing::sha256_hex(token.as_bytes());
        sqlx::query("UPDATE runtime_devices SET credential_hash = $2 WHERE id = $1")
            .bind("rt1")
            .bind(hash)
            .execute(&state.db)
            .await
            .unwrap();

        async fn call(state: &Arc<ApiState>, method: &str, uri: &str, auth: (&str, String), body: Option<Value>) -> (StatusCode, Value) {
            let r = Request::builder()
                .method(method)
                .uri(uri)
                .header("content-type", "application/json")
                .header(auth.0, auth.1);
            let b = body.map(|b| Body::from(b.to_string())).unwrap_or_else(Body::empty);
            let resp = routes().with_state(state.clone()).oneshot(r.body(b).unwrap()).await.unwrap();
            let status = resp.status();
            let bytes = axum::body::to_bytes(resp.into_body(), 1 << 20).await.unwrap();
            (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
        }
        let dev = || ("authorization", format!("Bearer {token}"));
        let person = || ("x-test-session-user", USER.to_string());
        let report_body = json!({ "serial": "mac:abc", "name": "Joe's Mac", "capabilities": { "calendar": cap(true), "reminders": cap(true) } });

        let (s, b) = call(&state, "PUT", "/api/v1/runtime-devices/me/device-capabilities", dev(), Some(report_body.clone())).await;
        assert_eq!(s, StatusCode::OK, "{b}");
        assert_eq!(b["pendingNarrowings"], json!([]));

        let (s, b) = call(&state, "GET", "/api/v1/devices/capabilities", person(), None).await;
        assert_eq!(s, StatusCode::OK);
        assert_eq!(b["devices"][0]["serial"], "mac:abc");
        assert_eq!(b["devices"][0]["platform"], "macos");
        assert_eq!(b["devices"][0]["capabilities"]["calendar"], cap(true));

        let uri = "/api/v1/devices/mac:abc/capabilities/calendar/set";
        let (s, b) = call(&state, "POST", uri, person(), Some(json!({ "enabled": true }))).await;
        assert_eq!(s, StatusCode::FORBIDDEN);
        assert_eq!(b["error"], "widen_on_mac");

        let (s, _) = call(&state, "POST", uri, person(), Some(json!({ "enabled": false }))).await;
        assert_eq!(s, StatusCode::OK);

        let (_, b) = call(&state, "PUT", "/api/v1/runtime-devices/me/device-capabilities", dev(), Some(report_body.clone())).await;
        assert_eq!(b["pendingNarrowings"], json!([{ "capability": "calendar", "enabled": false }]));
        let (_, b) = call(&state, "PUT", "/api/v1/runtime-devices/me/device-capabilities", dev(), Some(report_body)).await;
        assert_eq!(b["pendingNarrowings"], json!([]), "returned exactly once");

        let (s, _) = call(&state, "PUT", "/api/v1/runtime-devices/me/device-capabilities", dev(), Some(json!({ "serial": "app:x", "capabilities": {} }))).await;
        assert_eq!(s, StatusCode::BAD_REQUEST);
    }
}
