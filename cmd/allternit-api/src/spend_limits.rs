//! Spend limits for bots and threads (spec P8.1). The limit lives on the bot
//! (`agents.config.spendLimit.monthlyUsd`) and is enforced by gizzi, where
//! every turn runs: over budget, a session pauses until the 1st (bot) or
//! until the limit is raised (thread) instead of running up a bill.
//!
//! Raising or removing a limit needs the person's own session
//! (`autonomy::by_person`); lowering or adding one needs only the owner.

use std::sync::Arc;

use axum::{
    extract::{Extension, Path, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::get,
    Json, Router,
};
use rusqlite::{params, Connection, OptionalExtension, Transaction, TransactionBehavior};
use serde::Deserialize;
use serde_json::{json, Value};
use tracing::warn;

use crate::{autonomy, auth::AuthUser, db::DbHandle, enterprise_auth::CredentialContext, AppState};

pub fn spend_limit_router() -> Router<Arc<AppState>> {
    Router::new()
        .route("/agents/:id/spend", get(get_bot_spend).put(set_bot_limit))
        .route("/threads/:id/budget", get(get_thread_budget).put(set_thread_budget))
}

async fn gizzi_budget(method: reqwest::Method, scope: &str, id: &str, body: Option<Value>) -> Result<Value, String> {
    let url = format!(
        "{}/v1/session/budget/{scope}/{}",
        crate::agent_session_routes::gizzi_base(),
        urlencoding::encode(id)
    );
    let client = crate::agent_session_routes::gizzi_client(&HeaderMap::new());
    let mut req = client.request(method, url);
    if let Some(b) = body {
        req = req.json(&b);
    }
    let res = req.send().await.map_err(|e| format!("gizzi unreachable: {e}"))?;
    if !res.status().is_success() {
        return Err(format!("gizzi refused ({})", res.status()));
    }
    res.json::<Value>().await.map_err(|e| e.to_string())
}

/// Push a bot's monthly limit to gizzi (null clears it).
pub async fn push_bot_limit(bot_id: &str, monthly_usd: Option<f64>) -> Result<Value, String> {
    gizzi_budget(reqwest::Method::PUT, "agent", bot_id, Some(json!({ "limitUsd": monthly_usd }))).await
}

fn owns(db: &DbHandle, user_id: &str, bot_id: &str) -> bool {
    db.connect()
        .ok()
        .and_then(|c| {
            c.query_row("SELECT 1 FROM agents WHERE id = ?1 AND user_id = ?2", params![bot_id, user_id], |_| Ok(()))
                .optional()
                .ok()
                .flatten()
        })
        .is_some()
}

async fn get_bot_spend(State(state): State<Arc<AppState>>, Extension(user): Extension<AuthUser>, Path(id): Path<String>) -> Response {
    if !owns(&state.db, &user.user_id, &id) {
        return (StatusCode::NOT_FOUND, Json(json!({ "error": "bot not found" }))).into_response();
    }
    match gizzi_budget(reqwest::Method::GET, "agent", &id, None).await {
        Ok(v) => Json(v).into_response(),
        Err(e) => (StatusCode::BAD_GATEWAY, Json(json!({ "error": e }))).into_response(),
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct BotLimitBody {
    monthly_usd: Option<f64>,
}

/// `None` is "no limit": removing one raises it.
fn raises(new: Option<f64>, old: Option<f64>) -> bool {
    match (new, old) {
        (_, None) => false,
        (None, Some(_)) => true,
        (Some(n), Some(o)) => n > o,
    }
}

/// The monthly limit a parsed `agents.config` sets, if it is one that is enforced.
pub(crate) fn limit_in(config: &Value) -> Option<f64> {
    config["spendLimit"]["monthlyUsd"].as_f64().filter(|n| *n >= 0.0)
}

/// Is the monthly limit in the config `new` higher than in `old`, or gone? Anything that isn't a
/// number from 0 up is enforced as no limit, so writing one over a limit removes it.
pub(crate) fn config_limit_raised(old: &Value, new: &Value) -> bool {
    let (old, new) = (&old["spendLimit"]["monthlyUsd"], &new["spendLimit"]["monthlyUsd"]);
    if old.is_null() || old == new {
        return false;
    }
    // A stored value that isn't a number can't be compared.
    old.as_f64().map_or(true, |o| raises(new.as_f64().filter(|n| *n >= 0.0), Some(o)))
}

/// Store the bot's limit (`None` clears it). Compared and written in one transaction.
fn save_bot_limit(conn: &Connection, user_id: &str, bot_id: &str, monthly_usd: Option<f64>, by_person: bool) -> Result<(), Response> {
    let failed = |e: rusqlite::Error| {
        warn!(bot = %bot_id, error = %e, "couldn't save the spend limit");
        (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({ "error": "couldn't save the spend limit" }))).into_response()
    };
    let tx = Transaction::new_unchecked(conn, TransactionBehavior::Immediate).map_err(failed)?;
    let current: Option<Option<f64>> = tx
        .query_row(
            "SELECT json_extract(config, '$.spendLimit.monthlyUsd') FROM agents WHERE id = ?1 AND user_id = ?2",
            params![bot_id, user_id],
            |r| r.get(0),
        )
        .optional()
        .map_err(failed)?;
    let Some(current) = current else {
        return Err((StatusCode::NOT_FOUND, Json(json!({ "error": "bot not found" }))).into_response());
    };
    if !by_person && raises(monthly_usd, current) {
        return Err(autonomy::person_required("bot spend limit"));
    }
    tx.execute(
        "UPDATE agents SET config = CASE WHEN ?3 IS NULL
             THEN json_remove(COALESCE(config, '{}'), '$.spendLimit')
             ELSE json_set(COALESCE(config, '{}'), '$.spendLimit', json_object('monthlyUsd', ?3)) END
         WHERE id = ?1 AND user_id = ?2",
        params![bot_id, user_id, monthly_usd],
    )
    .map_err(failed)?;
    tx.commit().map_err(failed)
}

async fn set_bot_limit(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    credential: Option<Extension<CredentialContext>>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(body): Json<BotLimitBody>,
) -> Response {
    if body.monthly_usd.map_or(false, |v| !(v >= 0.0)) {
        return (StatusCode::BAD_REQUEST, Json(json!({ "error": "monthlyUsd must be 0 or more" }))).into_response();
    }
    let by_person = autonomy::by_person(&state, &headers, credential.is_some(), &user.user_id).await;
    let saved = match state.db.connect() {
        Ok(conn) => save_bot_limit(&conn, &user.user_id, &id, body.monthly_usd, by_person),
        Err(_) => Err((StatusCode::INTERNAL_SERVER_ERROR, Json(json!({ "error": "database error" }))).into_response()),
    };
    if let Err(refused) = saved {
        return refused;
    }
    match push_bot_limit(&id, body.monthly_usd).await {
        Ok(v) => Json(v).into_response(),
        // Saved on the bot; gizzi picks it up at the next sync.
        Err(e) => Json(json!({ "limitUsd": body.monthly_usd, "pending": e })).into_response(),
    }
}

/// The thread's first window: its budget covers every window after it.
fn thread_root_session(db: &DbHandle, user_id: &str, thread_id: &str) -> Option<String> {
    db.connect().ok().and_then(|c| {
        c.query_row(
            "SELECT s.session_id FROM bot_thread_sessions s JOIN bot_threads t ON t.id = s.thread_id
             WHERE s.thread_id = ?1 AND t.user_id = ?2 ORDER BY s.generation ASC LIMIT 1",
            params![thread_id, user_id],
            |r| r.get::<_, String>(0),
        )
        .optional()
        .ok()
        .flatten()
    })
}

async fn get_thread_budget(State(state): State<Arc<AppState>>, Extension(user): Extension<AuthUser>, Path(id): Path<String>) -> Response {
    let Some(root) = thread_root_session(&state.db, &user.user_id, &id) else {
        return (StatusCode::NOT_FOUND, Json(json!({ "error": "thread not found" }))).into_response();
    };
    match gizzi_budget(reqwest::Method::GET, "session", &root, None).await {
        Ok(v) => Json(v).into_response(),
        Err(e) => (StatusCode::BAD_GATEWAY, Json(json!({ "error": e }))).into_response(),
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ThreadBudgetBody {
    usd: Option<f64>,
}

/// Would this thread budget loosen the one gizzi reports? An answer without `limitUsd` can't be
/// compared, so it counts as yes.
fn thread_budget_loosens(current: &Value, usd: Option<f64>) -> bool {
    match current.get("limitUsd") {
        Some(Value::Null) => false,
        Some(limit) => limit.as_f64().map_or(true, |old| raises(usd, Some(old))),
        None => true,
    }
}

async fn set_thread_budget(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    credential: Option<Extension<CredentialContext>>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(body): Json<ThreadBudgetBody>,
) -> Response {
    let Some(root) = thread_root_session(&state.db, &user.user_id, &id) else {
        return (StatusCode::NOT_FOUND, Json(json!({ "error": "thread not found" }))).into_response();
    };
    if !autonomy::by_person(&state, &headers, credential.is_some(), &user.user_id).await {
        // The thread's budget lives only in gizzi.
        match gizzi_budget(reqwest::Method::GET, "session", &root, None).await {
            Ok(current) if thread_budget_loosens(&current, body.usd) => return autonomy::person_required("thread budget"),
            Ok(_) => {}
            Err(e) => return (StatusCode::BAD_GATEWAY, Json(json!({ "error": e }))).into_response(),
        }
    }
    match set_thread_budget_for(&root, body.usd).await {
        Ok(v) => Json(v).into_response(),
        Err(e) => (StatusCode::BAD_GATEWAY, Json(json!({ "error": e }))).into_response(),
    }
}

pub async fn set_thread_budget_for(root_session: &str, usd: Option<f64>) -> Result<Value, String> {
    gizzi_budget(reqwest::Method::PUT, "session", root_session, Some(json!({ "limitUsd": usd }))).await
}

/// gizzi keeps limits in its own database; bring it up to date after a
/// restart of either side (retries until gizzi answers).
pub fn spawn_sync(state: Arc<AppState>) {
    tokio::spawn(async move {
        for attempt in 0..30u64 {
            let limits: Vec<(String, f64)> = state
                .db
                .connect()
                .ok()
                .and_then(|c| {
                    c.prepare("SELECT id, json_extract(config, '$.spendLimit.monthlyUsd') FROM agents WHERE json_extract(config, '$.spendLimit.monthlyUsd') IS NOT NULL")
                        .and_then(|mut st| st.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).map(|rows| rows.filter_map(Result::ok).collect()))
                        .ok()
                })
                .unwrap_or_default();
            let mut ok = true;
            for (bot, usd) in &limits {
                if let Err(e) = push_bot_limit(bot, Some(*usd)).await {
                    ok = false;
                    if attempt == 29 {
                        warn!(bot = %bot, error = %e, "spend limit sync gave up");
                    }
                    break;
                }
            }
            if ok {
                return;
            }
            tokio::time::sleep(std::time::Duration::from_secs(10 + attempt * 5)).await;
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn raising_or_removing_a_bot_limit_needs_a_person() {
        let conn = DbHandle::new_memory().expect("migrated db").connect().expect("connect");
        conn.execute("INSERT OR IGNORE INTO users (id, email, name) VALUES ('user-a', 'a@x.test', 'A')", []).unwrap();
        conn.execute("INSERT INTO agents (id, user_id, name, model, provider, is_bot, config) VALUES ('bot-1','user-a','Ada','m','p',1,'{}')", []).unwrap();
        let save = |usd: Option<f64>, by_person: bool| match save_bot_limit(&conn, "user-a", "bot-1", usd, by_person) {
            Ok(()) => StatusCode::OK,
            Err(r) => r.status(),
        };
        let stored = || conn.query_row("SELECT json_extract(config, '$.spendLimit.monthlyUsd') FROM agents WHERE id = 'bot-1'", [], |r| r.get::<_, Option<f64>>(0)).unwrap();

        assert_eq!(save(Some(20.0), false), StatusCode::OK, "a first limit is tighter than none");
        assert_eq!(save(Some(20.5), false), StatusCode::FORBIDDEN);
        assert_eq!(save(None, false), StatusCode::FORBIDDEN, "null removes the limit");
        assert_eq!(stored(), Some(20.0), "refused changes write nothing");
        assert_eq!(save(Some(5.0), false), StatusCode::OK);
        assert_eq!(save(Some(50.0), true), StatusCode::OK);
        assert_eq!(save(None, true), StatusCode::OK);
        assert_eq!(stored(), None);
        assert_eq!(save_bot_limit(&conn, "user-b", "bot-1", Some(1.0), true).unwrap_err().status(), StatusCode::NOT_FOUND);
    }

    #[test]
    fn a_thread_budget_is_compared_with_what_gizzi_reports() {
        let current = json!({ "limitUsd": 2 });
        assert!(!thread_budget_loosens(&current, Some(2.0)));
        assert!(!thread_budget_loosens(&current, Some(1.0)));
        assert!(thread_budget_loosens(&current, Some(3.0)));
        assert!(thread_budget_loosens(&current, None));
        assert!(!thread_budget_loosens(&json!({ "limitUsd": null }), Some(3.0)));
        assert!(thread_budget_loosens(&json!({}), Some(3.0)));
    }
}
