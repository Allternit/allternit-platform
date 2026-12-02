//! `GET /projects/:project_id/activity?days=N` — per-day activity counts for a
//! project (G5). Counts coordinator chat messages (`project_messages`, role
//! `coordinator`) plus thread activity (`bot_threads.last_activity_at`) for the
//! project, zero-filled, oldest first. Owner only.

use axum::extract::{Extension, Path, Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use rusqlite::params;
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::Arc;

use crate::auth::AuthUser;
use crate::db::DbHandle;
use crate::AppState;

pub fn project_activity_router() -> Router<Arc<AppState>> {
    Router::new().route("/projects/:project_id/activity", get(activity))
}

#[derive(Debug, Deserialize)]
struct ActivityQuery {
    days: Option<i64>,
}

pub(crate) fn activity_days(
    db: &DbHandle,
    project_id: &str,
    days: i64,
) -> rusqlite::Result<Vec<Value>> {
    let today = chrono::Utc::now().date_naive();
    let start = today - chrono::Duration::days(days - 1);
    let from = start.format("%Y-%m-%d").to_string();
    let conn = db.connect()?;
    let mut stmt = conn.prepare(
        "SELECT d, COUNT(*) FROM (
            SELECT substr(created_at, 1, 10) AS d FROM project_messages WHERE project_id = ?1 AND role = 'coordinator'
            UNION ALL
            SELECT substr(last_activity_at, 1, 10) AS d FROM bot_threads WHERE project_id = ?1
         ) WHERE d >= ?2 GROUP BY d",
    )?;
    let counts: HashMap<String, i64> = stmt
        .query_map(params![project_id, from], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))
        })?
        .filter_map(Result::ok)
        .collect();
    Ok((0..days)
        .map(|i| {
            let date = (start + chrono::Duration::days(i))
                .format("%Y-%m-%d")
                .to_string();
            let count = counts.get(&date).copied().unwrap_or(0);
            json!({ "date": date, "count": count })
        })
        .collect())
}

async fn activity(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    Path(project_id): Path<String>,
    Query(q): Query<ActivityQuery>,
) -> Response {
    let days = q.days.unwrap_or(14).clamp(1, 60);
    let db = state.db.clone();
    let uid = user.user_id.clone();
    let res = tokio::task::spawn_blocking(move || -> rusqlite::Result<Option<Vec<Value>>> {
        if crate::coordinator_routes::project_title(&db, &project_id, &uid)?.is_none() {
            return Ok(None);
        }
        activity_days(&db, &project_id, days).map(Some)
    })
    .await;
    match res {
        Ok(Ok(Some(days))) => Json(json!({ "days": days })).into_response(),
        Ok(Ok(None)) => (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": "project not found" })),
        )
            .into_response(),
        _ => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": "database error" })),
        )
            .into_response(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn state() -> Arc<AppState> {
        let dir = std::env::temp_dir().join(format!("allternit-activity-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let state = crate::test_helpers::app_state(&dir).await;
        state
            .db
            .connect()
            .unwrap()
            .execute(
                "INSERT INTO cowork_projects (id, user_id, title) VALUES ('p1', 'u', 'Launch')",
                [],
            )
            .unwrap();
        state
    }

    #[tokio::test]
    async fn two_reads_make_one_greeting() {
        let state = state().await;
        crate::coordinator_routes::ensure_greeting(&state.db, "p1", "u").unwrap();
        crate::coordinator_routes::ensure_greeting(&state.db, "p1", "u").unwrap();
        let (n, kind): (i64, String) = state
            .db
            .connect()
            .unwrap()
            .query_row(
                "SELECT COUNT(*), json_extract(MAX(payload), '$.kind') FROM project_messages WHERE project_id = 'p1'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!((n, kind.as_str()), (1, "greeting"));
    }

    #[tokio::test]
    async fn activity_returns_requested_days_oldest_first() {
        let state = state().await;
        crate::coordinator_routes::ensure_greeting(&state.db, "p1", "u").unwrap();
        let days = activity_days(&state.db, "p1", 7).unwrap();
        assert_eq!(days.len(), 7);
        assert!(days[0]["date"].as_str() < days[6]["date"].as_str());
        assert_eq!(days[6]["count"], 1);
    }
}
