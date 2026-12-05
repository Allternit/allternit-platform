//! `GET/PUT /api/v1/events/notify-prefs` (MCP Events C9): how each event key
//! reaches its owner: `push`, `digest` (one summary per window) or `mute`.
//!
//! Keys are `<connectorId>:<event>` or a registry name. A key with no stored
//! row falls back to [`default_mode`] (decision D: push only for things that
//! need the person). The push sender (step 3.4) reads a user's mode with
//! [`mode_for`]. `PUT` replaces the whole item list; `digestWindowSeconds` is
//! optional on `PUT` and keeps its current value when omitted.

use axum::{
    extract::{Extension, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::get,
    Json, Router,
};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::sync::Arc;

use crate::auth::AuthUser;
use crate::AppState;

/// Decision C: one digest summary per 60 minutes.
pub const DEFAULT_DIGEST_WINDOW_SECONDS: i64 = 3600;
const MIN_WINDOW: i64 = 60;
const MAX_WINDOW: i64 = 86_400;
const MAX_ITEMS: usize = 500;
const MAX_KEY: usize = 200;

pub fn event_notify_prefs_router() -> Router<Arc<AppState>> {
    Router::new().route("/events/notify-prefs", get(get_prefs).put(put_prefs))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    Push,
    Digest,
    Mute,
}

impl Mode {
    pub fn as_str(self) -> &'static str {
        match self {
            Mode::Push => "push",
            Mode::Digest => "digest",
            Mode::Mute => "mute",
        }
    }
    pub(crate) fn parse(s: &str) -> Option<Mode> {
        match s {
            "push" => Some(Mode::Push),
            "digest" => Some(Mode::Digest),
            "mute" => Some(Mode::Mute),
            _ => None,
        }
    }
}

/// Decision D: push is on for "approval needed" and "watch needs you" (sign in,
/// lapsed, budget); everything else is a digest line until the person says otherwise.
pub fn default_mode(key: &str) -> Mode {
    match key {
        "mcp_event_approval" | "mcp_watch_attention" | "act.wake.finished" | "approval.requested" | "phone.approval.requested" | "subscription.login_needed" | "thread.needs_user" | "agent.message.sent" => Mode::Push,
        _ => Mode::Digest,
    }
}

/// The mode this user has for `key`: their stored choice, else [`default_mode`].
pub fn mode_for(conn: &Connection, user_id: &str, key: &str) -> rusqlite::Result<Mode> {
    let stored: Option<String> = conn
        .query_row("SELECT mode FROM event_notify_prefs WHERE user_id = ?1 AND key = ?2", params![user_id, key], |r| r.get(0))
        .optional()?;
    Ok(stored.as_deref().and_then(Mode::parse).unwrap_or_else(|| default_mode(key)))
}

/// The user's digest window in seconds ([`DEFAULT_DIGEST_WINDOW_SECONDS`] when never set).
pub fn digest_window_seconds(conn: &Connection, user_id: &str) -> rusqlite::Result<i64> {
    Ok(conn
        .query_row("SELECT digest_window_seconds FROM event_notify_settings WHERE user_id = ?1", params![user_id], |r| r.get(0))
        .optional()?
        .unwrap_or(DEFAULT_DIGEST_WINDOW_SECONDS))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Item {
    key: String,
    mode: Mode,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct PutBody {
    items: Vec<Item>,
    digest_window_seconds: Option<i64>,
}

fn read(conn: &Connection, user_id: &str) -> rusqlite::Result<Value> {
    let mut stmt = conn.prepare("SELECT key, mode FROM event_notify_prefs WHERE user_id = ?1 ORDER BY key")?;
    let items: Vec<Value> = stmt
        .query_map(params![user_id], |r| Ok(json!({ "key": r.get::<_, String>(0)?, "mode": r.get::<_, String>(1)? })))?
        .collect::<Result<_, _>>()?;
    Ok(json!({ "items": items, "digestWindowSeconds": digest_window_seconds(conn, user_id)? }))
}

fn fail(status: StatusCode, msg: &str) -> Response {
    (status, Json(json!({ "error": msg }))).into_response()
}

async fn get_prefs(State(state): State<Arc<AppState>>, Extension(user): Extension<AuthUser>) -> Response {
    let db = state.db.clone();
    let res = tokio::task::spawn_blocking(move || db.connect().and_then(|c| read(&c, &user.user_id))).await;
    match res {
        Ok(Ok(v)) => Json(v).into_response(),
        _ => fail(StatusCode::INTERNAL_SERVER_ERROR, "database error"),
    }
}

async fn put_prefs(State(state): State<Arc<AppState>>, Extension(user): Extension<AuthUser>, Json(body): Json<PutBody>) -> Response {
    if body.items.len() > MAX_ITEMS {
        return fail(StatusCode::UNPROCESSABLE_ENTITY, "too many items");
    }
    if body.items.iter().any(|i| i.key.trim().is_empty() || i.key.len() > MAX_KEY) {
        return fail(StatusCode::UNPROCESSABLE_ENTITY, "key must be 1-200 characters");
    }
    if let Some(w) = body.digest_window_seconds {
        if !(MIN_WINDOW..=MAX_WINDOW).contains(&w) {
            return fail(StatusCode::UNPROCESSABLE_ENTITY, "digestWindowSeconds must be between 60 and 86400");
        }
    }
    let db = state.db.clone();
    let res = tokio::task::spawn_blocking(move || -> rusqlite::Result<Value> {
        let mut c = db.connect()?;
        let tx = c.transaction()?;
        tx.execute("DELETE FROM event_notify_prefs WHERE user_id = ?1", params![user.user_id])?;
        for i in &body.items {
            tx.execute(
                "INSERT INTO event_notify_prefs (user_id, key, mode) VALUES (?1, ?2, ?3)
                 ON CONFLICT(user_id, key) DO UPDATE SET mode = excluded.mode, updated_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now')",
                params![user.user_id, i.key.trim(), i.mode.as_str()],
            )?;
        }
        if let Some(w) = body.digest_window_seconds {
            tx.execute(
                "INSERT INTO event_notify_settings (user_id, digest_window_seconds) VALUES (?1, ?2)
                 ON CONFLICT(user_id) DO UPDATE SET digest_window_seconds = excluded.digest_window_seconds, updated_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now')",
                params![user.user_id, w],
            )?;
        }
        tx.commit()?;
        read(&c, &user.user_id)
    })
    .await;
    match res {
        Ok(Ok(v)) => Json(v).into_response(),
        _ => fail(StatusCode::INTERNAL_SERVER_ERROR, "database error"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{body::Body, http::Request};
    use tower::ServiceExt;

    async fn app() -> (Router, Arc<AppState>) {
        let dir = std::env::temp_dir().join(format!("allternit-prefs-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let state = crate::test_helpers::app_state(&dir).await;
        (event_notify_prefs_router().with_state(state.clone()), state)
    }

    fn user(id: &str) -> AuthUser {
        AuthUser { user_id: id.into(), email: None, name: None, avatar_url: None, tenant_id: None, organization_id: None, organization_role: None, organization_slug: None }
    }

    async fn call(app: &Router, who: &str, method: &str, body: Option<Value>) -> (StatusCode, Value) {
        let mut req = Request::builder().method(method).uri("/events/notify-prefs").extension(user(who));
        let body = match body {
            Some(b) => {
                req = req.header("content-type", "application/json");
                Body::from(b.to_string())
            }
            None => Body::empty(),
        };
        let resp = app.clone().oneshot(req.body(body).unwrap()).await.unwrap();
        let status = resp.status();
        let bytes = axum::body::to_bytes(resp.into_body(), 1 << 20).await.unwrap();
        (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
    }

    #[tokio::test]
    async fn get_returns_no_items_and_the_60_minute_digest_window_by_default() {
        let (app, _) = app().await;
        let (status, body) = call(&app, "user-a", "GET", None).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body, json!({ "items": [], "digestWindowSeconds": 3600 }));
    }

    #[tokio::test]
    async fn put_round_trips_and_is_scoped_to_the_caller() {
        let (app, state) = app().await;
        let put = json!({ "items": [{ "key": "conn-1:issue.opened", "mode": "mute" }, { "key": "approval.requested", "mode": "digest" }], "digestWindowSeconds": 1800 });
        let (status, body) = call(&app, "user-a", "PUT", Some(put)).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["digestWindowSeconds"], 1800);
        let (_, got) = call(&app, "user-a", "GET", None).await;
        assert_eq!(got["items"], json!([{ "key": "approval.requested", "mode": "digest" }, { "key": "conn-1:issue.opened", "mode": "mute" }]));
        assert_eq!(call(&app, "user-b", "GET", None).await.1, json!({ "items": [], "digestWindowSeconds": 3600 }));
        // A second PUT replaces the list and keeps the window when it is omitted.
        let (_, body) = call(&app, "user-a", "PUT", Some(json!({ "items": [{ "key": "conn-1:issue.opened", "mode": "push" }] }))).await;
        assert_eq!(body, json!({ "items": [{ "key": "conn-1:issue.opened", "mode": "push" }], "digestWindowSeconds": 1800 }));
        // The push sender's read: stored choice first, then the decision-D default.
        let c = state.db.connect().unwrap();
        assert_eq!(mode_for(&c, "user-a", "conn-1:issue.opened").unwrap(), Mode::Push);
        assert_eq!(mode_for(&c, "user-a", "approval.requested").unwrap(), Mode::Push);
        assert_eq!(mode_for(&c, "user-a", "conn-1:other").unwrap(), Mode::Digest);
        assert_eq!(mode_for(&c, "user-b", "conn-1:issue.opened").unwrap(), Mode::Digest);
    }

    #[tokio::test]
    async fn bad_mode_is_422_and_stores_nothing() {
        let (app, _) = app().await;
        let (status, _) = call(&app, "user-a", "PUT", Some(json!({ "items": [{ "key": "k", "mode": "shout" }] }))).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
        let (status, _) = call(&app, "user-a", "PUT", Some(json!({ "items": [], "digestWindowSeconds": 5 }))).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(call(&app, "user-a", "GET", None).await.1["items"], json!([]));
    }

    #[tokio::test]
    async fn unknown_fields_are_rejected() {
        let (app, _) = app().await;
        let (status, _) = call(&app, "user-a", "PUT", Some(json!({ "items": [], "extra": true }))).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
        let (status, _) = call(&app, "user-a", "PUT", Some(json!({ "items": [{ "key": "k", "mode": "push", "x": 1 }] }))).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    }
}
