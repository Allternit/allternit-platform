use axum::extract::Extension;
use axum::{
    extract::{Query, State},
    http::{HeaderMap, StatusCode},
    routing::get,
    Json, Router,
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::sync::Arc;

use crate::auth::get_user;
use crate::auth::AuthUser;
use crate::AppState;

pub fn inbox_router() -> Router<Arc<AppState>> {
    Router::new()
        .route(
            "/inbox",
            get(list_inbox).patch(update_inbox).post(create_inbox),
        )
        .merge(crate::inbox_needs::needs_router())
        .merge(crate::netops::router())
}

#[derive(Deserialize)]
struct ListQuery {
    status: Option<String>,
    #[serde(rename = "type")]
    item_type: Option<String>,
    limit: Option<i64>,
    /// `needs_you` returns only the aggregated owner inbox (`needsYou`); `ready` returns
    /// the Ready for you drafts and their counts (`inbox_needs::ready_response`). Any other
    /// value answers the full list, as before.
    scope: Option<String>,
    /// How long an inbound message may sit before it counts as unanswered.
    minutes: Option<i64>,
    /// `2` with `scope=ready` answers Ready v2 (`inbox_needs::ready_response_v2`): every
    /// "needs you" kind Eoj picked, each with `readySeq` and `readyAnswer`, plus `kinds`.
    /// Without it `scope=ready` answers exactly what it did before.
    v: Option<String>,
}

#[derive(Serialize)]
struct InboxItem {
    id: String,
    agent_id: Option<String>,
    #[serde(rename = "type")]
    item_type: String,
    title: String,
    body: Option<String>,
    severity: String,
    status: String,
    action_url: Option<String>,
    metadata: Option<serde_json::Value>,
    created_at: String,
}

async fn list_inbox(
    State(state): State<Arc<AppState>>,
    Extension(_user): Extension<AuthUser>,
    headers: HeaderMap,
    Query(params): Query<ListQuery>,
) -> impl axum::response::IntoResponse {
    let user = match get_user(&headers) {
        Some(u) => u,
        None => {
            return (
                StatusCode::UNAUTHORIZED,
                Json(json!({"error": "Unauthorized"})),
            )
        }
    };
    // Kernel approvals past their deadline get their `expired` receipt before the feed is read.
    crate::authority::routes::sweep_expired(&state, &user).await;
    let conn = match state.db.connect() {
        Ok(c) => c,
        Err(e) => {
            tracing::error!("inbox: db connect failed: {e}");
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({"items": [], "unreadCount": 0})),
            )
        }
    };

    // The owner-level "Needs you" list, derived live from every source (inbox_needs.rs).
    let minutes = params.minutes.unwrap_or(crate::inbox_needs::DEFAULT_UNANSWERED_MINUTES).clamp(1, 60 * 24);
    let needs_you = match crate::inbox_needs::collect(&conn, &user.user_id, minutes) {
        Ok(v) => v,
        Err(e) => {
            tracing::error!("inbox: needs-you collect failed: {e}");
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({"items": [], "unreadCount": 0, "needsYou": [], "needsYouCount": 0})),
            );
        }
    };
    if params.scope.as_deref() == Some("needs_you") {
        return (
            StatusCode::OK,
            Json(json!({"needsYou": needs_you, "needsYouCount": needs_you.len()})),
        );
    }
    if params.scope.as_deref() == Some("ready") {
        let answer = if params.v.as_deref() == Some("2") {
            crate::inbox_needs::ready_response_v2(&conn, &user.user_id, needs_you)
        } else {
            crate::inbox_needs::ready_response(&conn, &user.user_id, needs_you)
        };
        return match answer {
            Ok(v) => (StatusCode::OK, Json(v)),
            Err(e) => {
                tracing::error!("inbox: ready scope failed: {e}");
                (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    Json(json!({"items": [], "ready": {"count": 0, "newestSeq": 0, "seenSeq": 0}})),
                )
            }
        };
    }

    let limit = params.limit.unwrap_or(50);
    let user_id = user.user_id.clone();
    let mut sql = "SELECT id, agent_id, type, title, body, severity, status, action_url, metadata, created_at FROM inbox_items WHERE user_id = ?1".to_string();
    let mut args: Vec<Box<dyn rusqlite::ToSql>> = vec![Box::new(user_id)];

    if let Some(ref status) = params.status {
        sql.push_str(" AND status = ?");
        args.push(Box::new(status.clone()));
    }
    if let Some(ref t) = params.item_type {
        sql.push_str(" AND type = ?");
        args.push(Box::new(t.clone()));
    }
    sql.push_str(" ORDER BY created_at DESC LIMIT ?");
    args.push(Box::new(limit));

    let args_refs: Vec<&dyn rusqlite::ToSql> = args.iter().map(|a| a.as_ref()).collect();

    let mut stmt = match conn.prepare(&sql) {
        Ok(s) => s,
        Err(_) => {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({"items": [], "unreadCount": 0})),
            )
        }
    };

    let items: Vec<InboxItem> = match stmt.query_map(rusqlite::params_from_iter(args_refs), |row| {
        let metadata_str: Option<String> = row.get(8)?;
        let metadata = metadata_str.and_then(|s| serde_json::from_str(&s).ok());
        Ok(InboxItem {
            id: row.get(0)?,
            agent_id: row.get(1)?,
            item_type: row.get(2)?,
            title: row.get(3)?,
            body: row.get(4)?,
            severity: row.get(5)?,
            status: row.get(6)?,
            action_url: row.get(7)?,
            metadata,
            created_at: row.get(9)?,
        })
    }) {
        Ok(iter) => iter.filter_map(|r| r.ok()).collect(),
        Err(_) => vec![],
    };

    let user_id = user.user_id.clone();
    let unread_count: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM inbox_items WHERE user_id = ?1 AND status = 'unread'",
            [&user_id],
            |row| row.get(0),
        )
        .unwrap_or(0);

    (
        StatusCode::OK,
        Json(json!({"items": items, "unreadCount": unread_count, "needsYou": needs_you, "needsYouCount": needs_you.len()})),
    )
}

#[derive(Deserialize)]
struct UpdateBody {
    item_id: String,
    status: String,
}

async fn update_inbox(
    State(state): State<Arc<AppState>>,
    Extension(_user): Extension<AuthUser>,
    headers: HeaderMap,
    Json(body): Json<UpdateBody>,
) -> impl axum::response::IntoResponse {
    let user = match get_user(&headers) {
        Some(u) => u,
        None => {
            return (
                StatusCode::UNAUTHORIZED,
                Json(json!({"error": "Unauthorized"})),
            )
        }
    };
    let conn = match state.db.connect() {
        Ok(c) => c,
        Err(_) => {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({"error": "DB error"})),
            )
        }
    };

    // Verify ownership
    let owned: bool = conn
        .query_row(
            "SELECT 1 FROM inbox_items WHERE id = ?1 AND user_id = ?2",
            [&body.item_id, &user.user_id],
            |_| Ok(true),
        )
        .unwrap_or(false);

    if !owned {
        return (
            StatusCode::FORBIDDEN,
            Json(json!({"error": "Access denied"})),
        );
    }

    match conn.execute(
        "UPDATE inbox_items SET status = ?1, updated_at = CURRENT_TIMESTAMP WHERE id = ?2 AND user_id = ?3",
        [&body.status, &body.item_id, &user.user_id],
    ) {
        Ok(_) => (StatusCode::OK, Json(json!({"success": true}))),
        Err(_) => (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({"error": "Failed to update"}))),
    }
}

#[derive(Deserialize)]
struct CreateBody {
    agent_id: Option<String>,
    #[serde(rename = "type")]
    item_type: String,
    title: String,
    body: Option<String>,
    severity: Option<String>,
    action_url: Option<String>,
    metadata: Option<serde_json::Value>,
}

async fn create_inbox(
    State(state): State<Arc<AppState>>,
    Extension(_user): Extension<AuthUser>,
    headers: HeaderMap,
    Json(body): Json<CreateBody>,
) -> impl axum::response::IntoResponse {
    let user = match get_user(&headers) {
        Some(u) => u,
        None => {
            return (
                StatusCode::UNAUTHORIZED,
                Json(json!({"error": "Unauthorized"})),
            )
        }
    };
    let conn = match state.db.connect() {
        Ok(c) => c,
        Err(_) => {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({"error": "DB error"})),
            )
        }
    };

    // Ready drafts get their seq and a checked card only from `inbox_needs::insert_ready_action`.
    if body.item_type == crate::inbox_needs::READY_KIND {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({
                "error": "ready_action items are written by the ready scan",
                "code": "RESERVED_TYPE"
            })),
        );
    }
    let id = uuid::Uuid::new_v4().to_string();
    let metadata_str = body.metadata.map(|m| m.to_string());

    match conn.execute(
        "INSERT INTO inbox_items (id, user_id, agent_id, type, title, body, severity, status, action_url, metadata) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 'unread', ?8, ?9)",
        rusqlite::params![
            &id,
            &user.user_id,
            &body.agent_id,
            &body.item_type,
            &body.title,
            &body.body,
            body.severity.as_deref().unwrap_or("info"),
            &body.action_url,
            &metadata_str,
        ],
    ) {
        Ok(_) => (StatusCode::CREATED, Json(json!({"success": true, "id": id}))),
        Err(_) => (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({"error": "Failed to create"}))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{body::Body, http::Request};
    use rusqlite::params;
    use serde_json::Value;
    use tower::ServiceExt;

    async fn get(app: &Router, path: &str) -> Value {
        let user = AuthUser {
            user_id: "user-a".into(),
            email: None,
            name: None,
            avatar_url: None,
            tenant_id: None,
            organization_id: None,
            organization_role: None,
            organization_slug: None,
        };
        let resp = app
            .clone()
            .oneshot(
                Request::get(path)
                    .header("x-allternit-user-id", "user-a")
                    .extension(user)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let bytes = axum::body::to_bytes(resp.into_body(), 1 << 20)
            .await
            .unwrap();
        serde_json::from_slice(&bytes).unwrap()
    }

    #[tokio::test]
    async fn ready_v1_answer_is_unchanged() {
        let dir =
            std::env::temp_dir().join(format!("allternit-inbox-routes-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let st = crate::test_helpers::app_state(&dir).await;
        let rid = {
            let c = st.db.connect().unwrap();
            c.execute("INSERT INTO agents (id, user_id, name, model, provider, is_bot, config) VALUES ('bot-a', 'user-a', 'Ledger', 'm', 'p', 1, '{}')", []).unwrap();
            let t = chrono::Utc::now().to_rfc3339();
            c.execute("INSERT INTO bot_threads (id, user_id, bot_id, title, status, status_line, last_activity_at, created_at, updated_at) VALUES ('t1', 'user-a', 'bot-a', 'Thread t1', 'needs_you', 'decide', ?1, ?1, ?1)", params![t]).unwrap();
            let d = crate::inbox_needs::ReadyDraft {
                bot_id: Some("bot-a"),
                title: "Assign ALT-218",
                body: "Assign Dana",
                source: "linear",
                ..Default::default()
            };
            crate::inbox_needs::insert_ready_action(&c, "user-a", &d)
                .unwrap()
                .0
        };
        let app = inbox_router().with_state(st.clone());

        // v1: only ready_action, the same two keys and fields as before Ready v2.
        let v1 = get(&app, "/inbox?scope=ready").await;
        let keys: Vec<&String> = v1.as_object().unwrap().keys().collect();
        assert_eq!(keys, ["items", "ready"]);
        let items = v1["items"].as_array().unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(
            (items[0]["id"].as_str(), items[0]["kind"].as_str()),
            (Some(format!("ready:{rid}").as_str()), Some("ready_action"))
        );
        assert_eq!(items[0]["readySeq"], 1);
        assert!(items[0].get("readyAnswer").is_none());
        assert_eq!(
            v1["ready"],
            json!({ "count": 1, "newestSeq": 1, "seenSeq": 0 })
        );

        // v2 is opt-in: the bot thread joins, with its answer and the kinds list.
        let v2 = get(&app, "/inbox?scope=ready&v=2").await;
        let thread = v2["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|i| i["id"] == "thread:t1")
            .unwrap();
        assert_eq!(
            (thread["readySeq"].as_i64(), thread["readyAnswer"].as_str()),
            (Some(2), Some("reply"))
        );
        assert_eq!(v2["kinds"].as_array().unwrap().len(), 9);
        assert_eq!(
            v2["ready"],
            json!({ "count": 2, "newestSeq": 2, "seenSeq": 0 })
        );

        // A v2 read (and its ledger) leaves the v1 answer exactly as it was.
        assert_eq!(get(&app, "/inbox?scope=ready").await, v1);
    }
}
