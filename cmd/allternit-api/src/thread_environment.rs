//! `GET /threads/:id/environment`: where a thread runs and which tools its bot
//! has. Every field comes from a real record; one the server cannot establish
//! is left out so the client hides that row.

use std::sync::Arc;

use axum::extract::{Extension, Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Map, Value};

use crate::auth::AuthUser;
use crate::AppState;

pub fn thread_environment_router() -> Router<Arc<AppState>> {
    Router::new().route("/threads/:id/environment", get(get_environment))
}

fn not_found() -> Response {
    (
        StatusCode::NOT_FOUND,
        Json(json!({ "error": "thread_not_found" })),
    )
        .into_response()
}

async fn get_environment(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    Path(id): Path<String>,
) -> Response {
    let db = state.db.clone();
    let res = tokio::task::spawn_blocking(move || -> rusqlite::Result<Option<Value>> {
        let conn = db.connect()?;
        environment(&db, &conn, &user.user_id, &id)
    })
    .await;
    match res {
        Ok(Ok(Some(v))) => Json(v).into_response(),
        Ok(Ok(None)) => not_found(),
        _ => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": "database error" })),
        )
            .into_response(),
    }
}

fn environment(
    db: &crate::db::DbHandle,
    conn: &Connection,
    user_id: &str,
    thread_id: &str,
) -> rusqlite::Result<Option<Value>> {
    let row: Option<(String, Option<String>)> = conn
        .query_row(
            "SELECT bot_id, current_session_id FROM bot_threads WHERE id = ?1 AND user_id = ?2",
            params![thread_id, user_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    let Some((bot_id, session)) = row else {
        return Ok(None);
    };

    // Where it runs: the bot's execution binding (terminal, vendor), else a
    // connected server it is placed on, else this computer.
    let (agent_type, binding_type, harness): (Option<String>, Option<String>, Option<String>) =
        conn.query_row(
            "SELECT (SELECT a.type FROM agents a WHERE a.id = ?1),
                    (SELECT b.type FROM bot_execution_bindings b WHERE b.bot_id = ?1),
                    (SELECT b.harness FROM bot_execution_bindings b WHERE b.bot_id = ?1)",
            params![bot_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .unwrap_or((None, None, None));
    let kind =
        crate::coordinator_routes::worker_kind(agent_type.as_deref(), binding_type.as_deref());
    let target = session
        .as_deref()
        .and_then(|s| crate::placement::session_target(db, s))
        .or_else(|| crate::placement::bot_target(db, &bot_id));
    let mut runs_on = Map::new();
    match (kind, target) {
        ("terminal" | "vendor", _) => {
            runs_on.insert("kind".into(), json!(kind));
            runs_on.insert(
                "label".into(),
                json!(harness
                    .filter(|h| !h.is_empty())
                    .unwrap_or_else(|| kind.to_string())),
            );
        }
        (_, Some(t)) => {
            runs_on.insert("kind".into(), json!("cloud"));
            runs_on.insert("label".into(), json!(t.name));
            runs_on.insert("computerId".into(), json!(t.id));
            // Only ready targets are returned by placement.
            runs_on.insert("online".into(), json!(true));
        }
        _ => {
            let host = hostname::get()
                .ok()
                .map(|h| h.to_string_lossy().to_string())
                .filter(|h| !h.is_empty());
            runs_on.insert("kind".into(), json!("local"));
            runs_on.insert(
                "label".into(),
                json!(host.unwrap_or_else(|| "local".to_string())),
            );
        }
    }

    let mut tools = Map::new();
    // Skills: the bot's allow-list, or every installed skill when it has none.
    let skills: Vec<String> = crate::bot_hub_routes::allowed_skills(conn, user_id, &bot_id)
        .unwrap_or_else(crate::bot_hub_routes::installed_skill_names);
    if !skills.is_empty() {
        tools.insert(
            "skills".into(),
            json!(skills
                .iter()
                .map(|s| json!({ "id": s, "name": s }))
                .collect::<Vec<_>>()),
        );
    }
    // Memory: the bot's own principal and how many entries it owns.
    if let Ok(Some(principal)) = crate::cowork_routes::bot_memory_principal(conn, user_id, &bot_id)
    {
        let count = crate::bot_hub_routes::memory_count(conn, user_id, &bot_id);
        let mut m = Map::new();
        m.insert("scope".into(), json!(principal));
        if let Some(c) = count {
            m.insert("count".into(), json!(c));
        }
        tools.insert("memory".into(), Value::Object(m));
    }
    // Connectors: each one the user has an account for.
    let ids: Vec<String> = {
        let mut stmt = conn.prepare("SELECT DISTINCT connector_id FROM connector_connections WHERE user_id = ?1 ORDER BY connector_id")?;
        let rows = stmt
            .query_map(params![user_id], |r| r.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        rows
    };
    let mut connectors = Vec::new();
    for cid in ids {
        let accounts = crate::connector_routes::load_accounts(conn, &cid, user_id)?;
        let connected = accounts.iter().any(|a| a.status == "connected");
        connectors.push(json!({ "id": cid, "name": cid, "connected": connected }));
    }
    if !connectors.is_empty() {
        tools.insert("connectors".into(), json!(connectors));
    }
    // sandbox: no per-thread sandbox record exists, so it is omitted.

    Ok(Some(
        json!({ "runsOn": Value::Object(runs_on), "tools": Value::Object(tools) }),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use rusqlite::params;

    fn user(id: &str) -> AuthUser {
        AuthUser {
            user_id: id.into(),
            email: None,
            name: None,
            avatar_url: None,
            tenant_id: None,
            organization_id: None,
            organization_role: None,
            organization_slug: None,
        }
    }

    #[tokio::test]
    async fn the_owner_gets_where_it_runs_and_another_user_gets_404() {
        let dir =
            std::env::temp_dir().join(format!("allternit-thread-env-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let state = crate::test_helpers::app_state(&dir).await;
        // bot_threads.bot_id references agents(id).
        state
            .db
            .connect()
            .unwrap()
            .execute(
                "INSERT INTO agents (id, user_id, name, model, provider, is_bot, config) VALUES ('scout', 'owner', 'scout', 'm', 'p', 1, '{}')",
                params![],
            )
            .unwrap();
        state
            .db
            .connect()
            .unwrap()
            .execute(
                "INSERT INTO bot_threads (id, user_id, bot_id, project_id, kind, title, status, current_session_id,
                     created_by, last_activity_at, created_at, updated_at)
                 VALUES ('t1', 'owner', 'scout', NULL, 'task', 'T', 'idle', NULL, 'user', 'x', 'x', 'x')",
                params![],
            )
            .unwrap();
        let ok = get_environment(
            State(state.clone()),
            Extension(user("owner")),
            Path("t1".into()),
        )
        .await;
        assert_eq!(ok.status(), StatusCode::OK);
        let body = axum::body::to_bytes(ok.into_body(), usize::MAX)
            .await
            .unwrap();
        let v: Value = serde_json::from_slice(&body).unwrap();
        assert!(v["runsOn"]["kind"].is_string());
        let other = get_environment(
            State(state),
            Extension(user("someone-else")),
            Path("t1".into()),
        )
        .await;
        assert_eq!(other.status(), StatusCode::NOT_FOUND);
    }
}
