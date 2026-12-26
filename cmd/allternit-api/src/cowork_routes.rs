use axum::extract::Extension;
use axum::{
    extract::{Path, Query, State},
    http::{HeaderMap, StatusCode},
    response::IntoResponse,
    routing::{delete, get, post},
    Json, Router,
};
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::sync::Arc;
use tracing::warn;

use crate::auth::get_user;
use crate::auth::AuthUser;
use crate::agent_session_routes::gizzi_client;
use crate::v1_routes::gizzi_base;
use crate::AppState;

fn unauthorized() -> axum::response::Response {
    (
        StatusCode::UNAUTHORIZED,
        Json(json!({"error": "Unauthorized"})),
    )
        .into_response()
}

pub fn cowork_router() -> Router<Arc<AppState>> {
    Router::new()
        .route("/cowork", get(cowork_status))
        .route("/cowork/sessions", get(list_sessions).post(create_session))
        .route(
            "/cowork/sessions/:id",
            get(get_session)
                .put(update_session)
                .patch(update_session)
                .delete(delete_session),
        )
        .route("/cowork/sessions/:id/dag", get(get_session_dag))
        .route("/cowork/personas", get(list_personas).post(create_persona))
        .route(
            "/cowork/personas/:id",
            get(get_persona)
                .put(update_persona)
                .patch(update_persona)
                .delete(delete_persona),
        )
        .route("/cowork/projects", get(list_projects).post(create_project))
        .route(
            "/cowork/projects/:id",
            get(get_project)
                .put(update_project)
                .patch(update_project)
                .delete(delete_project),
        )
        .route(
            "/cowork/projects/:id/status",
            get(get_project_status).patch(patch_project_status),
        )
        .route("/cowork/projects/:id/close", post(close_project_status))
        .route(
            "/cowork/projects/:id/files",
            get(list_project_files).post(create_project_file),
        )
        .route(
            "/cowork/projects/:id/files/:file_id",
            delete(delete_project_file),
        )
        .route("/cowork/memory", get(get_memory).post(store_memory))
        .route(
            "/cowork/memory/search",
            get(search_memory_get).post(search_memory),
        )
        .route("/cowork/memory/health", get(memory_health))
        .route("/cowork/memory/:id", delete(delete_memory).patch(update_memory))
        .route("/cowork/connectors", get(list_connectors))
        .route("/cowork/approvals", get(list_approvals).post(decide_approval))
        .route(
            "/cowork/suggestions",
            get(list_suggestions).post(create_suggestion),
        )
        .route("/cowork/team-execute", post(team_execute))
        .route("/cowork/run-agent", post(run_agent))
}

// ─── Data models ──────────────────────────────────────────────────────────────

#[derive(Serialize)]
struct SessionRow {
    id: String,
    user_id: String,
    project_id: Option<String>,
    title: Option<String>,
    status: String,
    mode: String,
    checkpoint: Option<String>,
    metadata: Option<String>,
    started_at: Option<String>,
    completed_at: Option<String>,
    created_at: String,
    updated_at: String,
}

#[derive(Serialize)]
struct ProjectRow {
    id: String,
    user_id: String,
    title: String,
    description: Option<String>,
    instructions: Option<String>,
    metadata: Option<String>,
    git_remote: Option<String>,
    default_branch: Option<String>,
    created_at: String,
    updated_at: String,
}

#[derive(Serialize)]
struct ProjectFileRow {
    id: String,
    project_id: String,
    user_id: String,
    name: String,
    url: Option<String>,
    upload_id: Option<String>,
    media_type: Option<String>,
    created_at: String,
}

#[derive(Serialize)]
struct PersonaRow {
    id: String,
    user_id: String,
    name: String,
    description: Option<String>,
    system_prompt: String,
    tools: Option<String>,
    #[serde(rename = "isDefault")]
    is_default: i64,
    created_at: String,
    updated_at: String,
}

#[derive(Serialize)]
struct MemoryEntryRow {
    id: String,
    user_id: String,
    project_id: Option<String>,
    session_id: Option<String>,
    content: String,
    #[serde(rename = "type")]
    type_: String,
    tags: Option<String>,
    source: Option<String>,
    created_at: String,
}

#[derive(Serialize)]
struct ConnectorRow {
    id: String,
    user_id: String,
    name: String,
    enabled: i64,
    config: Option<String>,
    last_used: Option<String>,
    created_at: String,
    updated_at: String,
}

#[derive(Serialize)]
struct SuggestionRow {
    id: String,
    user_id: Option<String>,
    content: String,
    source: String,
    dismissed: i64,
    created_at: String,
}

// ─── Helpers ──────────────────────────────────────────────────────────────────

fn is_no_such_table(err: &rusqlite::Error) -> bool {
    if let rusqlite::Error::SqliteFailure(_, Some(msg)) = err {
        msg.contains("no such table")
    } else {
        false
    }
}

// ─── List window (pagination) ────────────────────────────────────────────────

const LIST_DEFAULT_LIMIT: i64 = 100;
const LIST_MAX_LIMIT: i64 = 1000;

#[derive(Debug, Deserialize)]
struct ListQuery {
    // `#[serde(flatten)]` (MemoryPrincipalQuery) hands every query value over
    // as a string, so the bounds accept "200" as well as 200.
    #[serde(default, deserialize_with = "de_opt_i64")]
    limit: Option<i64>,
    #[serde(default, deserialize_with = "de_opt_i64")]
    offset: Option<i64>,
}

/// An optional integer from a number or a numeric string (query strings).
fn de_opt_i64<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<i64>, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum NumOrStr {
        Num(i64),
        Str(String),
    }
    match Option::<NumOrStr>::deserialize(d)? {
        None => Ok(None),
        Some(NumOrStr::Num(n)) => Ok(Some(n)),
        Some(NumOrStr::Str(s)) if s.trim().is_empty() => Ok(None),
        Some(NumOrStr::Str(s)) => s.trim().parse().map(Some).map_err(serde::de::Error::custom),
    }
}

/// Bound an unbounded list query: caller-provided limit wins when under the
/// cap, otherwise the default; offset is clamped non-negative.
fn clamp_list_window(q: &ListQuery) -> (i64, i64) {
    let limit = q
        .limit
        .unwrap_or(LIST_DEFAULT_LIMIT)
        .clamp(1, LIST_MAX_LIMIT);
    let offset = q.offset.unwrap_or(0).max(0);
    (limit, offset)
}

// ─── Sessions ─────────────────────────────────────────────────────────────────

async fn list_sessions(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    _headers: HeaderMap,
    Query(q): Query<ListQuery>,
) -> impl IntoResponse {
    let db = state.db.clone();
    let user_id = user.user_id;
    let (limit, offset) = clamp_list_window(&q);

    let rows = tokio::task::spawn_blocking(move || {
        let conn = db.connect()?;
        let mut stmt = conn.prepare(
            "SELECT id, user_id, project_id, title, status, mode, checkpoint, metadata,
                    started_at, completed_at, created_at, updated_at
             FROM cowork_sessions WHERE user_id = ?1 ORDER BY updated_at DESC
             LIMIT ?2 OFFSET ?3",
        )?;
        let rows = stmt
            .query_map(params![user_id, limit, offset], |row| {
                Ok(SessionRow {
                    id: row.get(0)?,
                    user_id: row.get(1)?,
                    project_id: row.get(2)?,
                    title: row.get(3)?,
                    status: row.get(4)?,
                    mode: row.get(5)?,
                    checkpoint: row.get(6)?,
                    metadata: row.get(7)?,
                    started_at: row.get(8)?,
                    completed_at: row.get(9)?,
                    created_at: row.get(10)?,
                    updated_at: row.get(11)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok::<_, rusqlite::Error>(rows)
    })
    .await;

    match rows {
        Ok(Ok(sessions)) => Json(json!({ "sessions": sessions })).into_response(),
        Ok(Err(e)) => {
            warn!("DB error listing sessions: {}", e);
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({"error": "internal error"})),
            )
                .into_response()
        }
        Err(e) => {
            warn!("DB task panicked: {}", e);
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({"error": "internal error"})),
            )
                .into_response()
        }
    }
}

#[derive(Deserialize)]
struct CreateSessionBody {
    project_id: Option<String>,
    title: Option<String>,
    status: Option<String>,
    mode: Option<String>,
    checkpoint: Option<String>,
    metadata: Option<String>,
    started_at: Option<String>,
    completed_at: Option<String>,
    /// Native (gizzi/mode-session) chat id, when this row backs a UI chat
    /// session. Stored in metadata as `a_native_session_id`; the agent-chat
    /// bridge resolves the session's A:// run through it. Idempotency key:
    /// posting again with the same native id returns the existing row.
    #[serde(rename = "nativeSessionId", alias = "native_session_id", alias = "chatId")]
    native_session_id: Option<String>,
}

async fn create_session(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    _headers: HeaderMap,
    Json(body): Json<CreateSessionBody>,
) -> impl IntoResponse {
    let _activity = crate::trash::activity_lease(&state.db).await;

    let db = state.db.clone();
    let user_id = user.user_id;

    // A:// §7: session start participates in the canonical lifecycle — the
    // row creation submits the session's canonical intent (creating its run)
    // and stamps the linkage into the session metadata. Idempotent on
    // `nativeSessionId`: a repost for a chat that already has a row returns
    // the existing session. Best-effort like all session recording: a DAG
    // failure must never block session creation.
    let native_for_lookup = body.native_session_id.clone();
    let lookup = tokio::task::spawn_blocking({
        let db = db.clone();
        let user_id = user_id.clone();
        move || {
            let mut conn = db.connect()?;
            match native_for_lookup.as_deref().filter(|s| !s.is_empty()) {
                Some(native) => match crate::cowork::dag::find_session_run(&conn, &user_id, native)? {
                    Some(link) => Ok::<_, rusqlite::Error>(Some(link)),
                    None => Ok(None),
                },
                None => Ok(None),
            }
        }
    })
    .await;

    if let Ok(Ok(Some(existing))) = lookup {
        // Idempotent repost: the session row and its run already exist.
        return (
            StatusCode::CREATED,
            Json(json!({
                "session": { "id": existing.session_id },
                "a_intent_id": existing.intent_id,
                "a_run_id": existing.run_id,
            })),
        )
            .into_response();
    }
    if let Ok(Err(e)) = lookup {
        warn!("session DAG lookup failed: {}", e);
    }

    let id = uuid::Uuid::new_v4().to_string();
    let id2 = id.clone();
    let body_native = body.native_session_id.clone();
    let body_title = body.title.clone();
    let link_user_id = user_id.clone();
    let metadata = {
        let caller_meta = body.metadata.clone();
        let mut meta: serde_json::Value = caller_meta
            .as_deref()
            .and_then(|m| serde_json::from_str(m).ok())
            .filter(|v: &serde_json::Value| v.is_object())
            .unwrap_or_else(|| serde_json::json!({}));
        if let Some(native) = body.native_session_id.as_deref() {
            meta["a_native_session_id"] = serde_json::json!(native);
        }
        Some(meta.to_string())
    };

    let result = tokio::task::spawn_blocking(move || {
        let conn = db.connect()?;
        conn.execute(
            "INSERT INTO cowork_sessions (id, user_id, project_id, title, status, mode,
                                          checkpoint, metadata, started_at, completed_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            params![
                id2,
                user_id,
                body.project_id,
                body.title,
                body.status.unwrap_or_else(|| "idle".to_string()),
                body.mode.unwrap_or_else(|| "agent".to_string()),
                body.checkpoint,
                metadata,
                body.started_at,
                body.completed_at,
            ],
        )?;
        Ok::<_, rusqlite::Error>(())
    })
    .await;

    match result {
        Ok(Ok(())) => {
            // Now that the row exists, create the session's A:// run and
            // stamp the linkage. Failure here leaves a working session
            // without DAG linkage (warned above); the agent-chat bridge
            // backfills it lazily on the next turn.
            let link = tokio::task::spawn_blocking({
                let db = state.db.clone();
                let user_id = link_user_id.clone();
                let id = id.clone();
                let native = body_native.clone();
                let title = body_title.clone();
                move || {
                    let mut conn = db.connect()?;
                    crate::cowork::dag::link_run_to_session(
                        &mut conn,
                        &user_id,
                        &id,
                        native.as_deref(),
                        title.as_deref(),
                    )
                }
            })
            .await;
            match link {
                Ok(Ok(link)) => (
                    StatusCode::CREATED,
                    Json(json!({
                        "session": { "id": id },
                        "a_intent_id": link.intent_id,
                        "a_run_id": link.run_id,
                    })),
                )
                    .into_response(),
                Ok(Err(e)) => {
                    warn!("session DAG linkage failed: {}", e);
                    (
                        StatusCode::CREATED,
                        Json(json!({ "session": { "id": id } })),
                    )
                        .into_response()
                }
                Err(e) => {
                    warn!("session DAG task panicked: {}", e);
                    (
                        StatusCode::CREATED,
                        Json(json!({ "session": { "id": id } })),
                    )
                        .into_response()
                }
            }
        }
        Ok(Err(e)) => {
            warn!("DB error creating session: {}", e);
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({"error": "internal error"})),
            )
                .into_response()
        }
        Err(e) => {
            warn!("DB task panicked: {}", e);
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({"error": "internal error"})),
            )
                .into_response()
        }
    }
}

async fn get_session(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    _headers: HeaderMap,
    Path(id): Path<String>,
) -> impl IntoResponse {
    let db = state.db.clone();
    let user_id = user.user_id;

    let row = tokio::task::spawn_blocking(move || {
        let conn = db.connect()?;
        let mut stmt = conn.prepare(
            "SELECT id, user_id, project_id, title, status, mode, checkpoint, metadata,
                    started_at, completed_at, created_at, updated_at
             FROM cowork_sessions WHERE id = ?1 AND user_id = ?2",
        )?;
        let row = stmt.query_row(params![id, user_id], |row| {
            Ok(SessionRow {
                id: row.get(0)?,
                user_id: row.get(1)?,
                project_id: row.get(2)?,
                title: row.get(3)?,
                status: row.get(4)?,
                mode: row.get(5)?,
                checkpoint: row.get(6)?,
                metadata: row.get(7)?,
                started_at: row.get(8)?,
                completed_at: row.get(9)?,
                created_at: row.get(10)?,
                updated_at: row.get(11)?,
            })
        })?;
        Ok::<_, rusqlite::Error>(row)
    })
    .await;

    match row {
        Ok(Ok(session)) => Json(json!({ "session": session })).into_response(),
        Ok(Err(rusqlite::Error::QueryReturnedNoRows)) => {
            (StatusCode::NOT_FOUND, Json(json!({"error": "not_found"}))).into_response()
        }
        Ok(Err(e)) => {
            warn!("DB error getting session: {}", e);
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({"error": "internal error"})),
            )
                .into_response()
        }
        Err(e) => {
            warn!("DB task panicked: {}", e);
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({"error": "internal error"})),
            )
                .into_response()
        }
    }
}

/// A:// DAG state for a session: the linked run, its jobs, and its recent
/// attributed events. User-scoped through the session row (V142 pattern).
async fn get_session_dag(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    _headers: HeaderMap,
    Path(id): Path<String>,
) -> impl IntoResponse {
    let db = state.db.clone();
    let user_id = user.user_id;

    let result = tokio::task::spawn_blocking(move || {
        let conn = db.connect()?;
        // `:id` may be the session row id OR the native (mode-session) chat
        // id — the UI rail only has the latter. Resolve both through the
        // metadata linkage.
        let link = match crate::cowork::dag::session_link(&conn, &user_id, &id)? {
            Some(l) => Some(l),
            None => crate::cowork::dag::find_session_run(&conn, &user_id, &id)?,
        }
        .ok_or_else(|| rusqlite::Error::QueryReturnedNoRows)?;

        let run: Option<serde_json::Value> = conn
            .query_row(
                "SELECT id, workspace_id, initiator, state, entrypoint, created_at, completed_at
                 FROM cowork_runs WHERE id = ?1 AND (user_id = ?2 OR user_id IS NULL)",
                params![link.run_id, user_id],
                |row| {
                    Ok(serde_json::json!({
                        "id": row.get::<_, String>(0)?,
                        "workspace": row.get::<_, String>(1)?,
                        "initiator": row.get::<_, String>(2)?,
                        "state": row.get::<_, String>(3)?,
                        "entrypoint": row.get::<_, String>(4)?,
                        "created_at": row.get::<_, String>(5)?,
                        "completed_at": row.get::<_, Option<String>>(6)?,
                    }))
                },
            )
            .optional()?;

        let mut jobs_stmt = conn.prepare(
            "SELECT id, job_type, state, payload, result, created_at, completed_at
             FROM cowork_jobs WHERE run_id = ?1 ORDER BY created_at DESC LIMIT 50",
        )?;
        let jobs: Vec<serde_json::Value> = jobs_stmt
            .query_map(params![link.run_id], |row| {
                Ok(serde_json::json!({
                    "id": row.get::<_, String>(0)?,
                    "job_type": row.get::<_, String>(1)?,
                    "state": row.get::<_, String>(2)?,
                    "payload": row.get::<_, String>(3)?,
                    "result": row.get::<_, Option<String>>(4)?,
                    "created_at": row.get::<_, String>(5)?,
                    "completed_at": row.get::<_, Option<String>>(6)?,
                }))
            })?
            .collect::<Result<_, _>>()?;

        let mut events_stmt = conn.prepare(
            "SELECT event_type, payload, initiator, delegator, executor, created_at
             FROM cowork_run_events WHERE run_id = ?1 ORDER BY created_at DESC LIMIT 50",
        )?;
        let events: Vec<serde_json::Value> = events_stmt
            .query_map(params![link.run_id], |row| {
                Ok(serde_json::json!({
                    "event_type": row.get::<_, String>(0)?,
                    "payload": row.get::<_, String>(1)?,
                    "initiator": row.get::<_, Option<String>>(2)?,
                    "delegator": row.get::<_, Option<String>>(3)?,
                    "executor": row.get::<_, Option<String>>(4)?,
                    "created_at": row.get::<_, String>(5)?,
                }))
            })?
            .collect::<Result<_, _>>()?;

        Ok::<_, rusqlite::Error>(serde_json::json!({
            "session_id": link.session_id,
            "intent_id": link.intent_id,
            "run": run,
            "jobs": jobs,
            "events": events,
        }))
    })
    .await;

    match result {
        Ok(Ok(dag)) => Json(dag).into_response(),
        Ok(Err(rusqlite::Error::QueryReturnedNoRows)) => (
            StatusCode::NOT_FOUND,
            Json(json!({"error": "session not found"})),
        )
            .into_response(),
        Ok(Err(e)) => {
            warn!("DB error getting session DAG: {}", e);
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({"error": "internal error"})),
            )
                .into_response()
        }
        Err(e) => {
            warn!("DB task panicked: {}", e);
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({"error": "internal error"})),
            )
                .into_response()
        }
    }
}

#[derive(Deserialize)]
struct UpdateSessionBody {
    // Option<Option<T>> patch semantics: outer None = field absent from the
    // request (skip), inner Some(v) = set column to v, where v may be an
    // explicit null that CLEARS the column. Plain values still deserialize as
    // Some(Some(v)), so existing clients are unaffected.
    status: Option<Option<String>>,
    title: Option<Option<String>>,
    checkpoint: Option<Option<String>>,
    metadata: Option<Option<String>>,
    completed_at: Option<Option<String>>,
}

/// Build the SET-clause pieces for update_session from the fields present in
/// the request. Outer None = field absent (skip); inner Some(v) sets the
/// column, where v may be an explicit null that CLEARS the column.
fn session_update_sets(body: &UpdateSessionBody) -> Vec<(&'static str, Option<String>)> {
    let mut sets = Vec::new();
    if let Some(v) = &body.status {
        sets.push(("status = ?", v.clone()));
    }
    if let Some(v) = &body.title {
        sets.push(("title = ?", v.clone()));
    }
    if let Some(v) = &body.checkpoint {
        sets.push(("checkpoint = ?", v.clone()));
    }
    if let Some(v) = &body.metadata {
        sets.push(("metadata = ?", v.clone()));
    }
    if let Some(v) = &body.completed_at {
        sets.push(("completed_at = ?", v.clone()));
    }
    sets
}

async fn update_session(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    _headers: HeaderMap,
    Path(id): Path<String>,
    Json(body): Json<UpdateSessionBody>,
) -> impl IntoResponse {
    let db = state.db.clone();
    let user_id = user.user_id;
    // Captured before the body/id move into the update closure: a terminal
    // status finalizes the session's A:// run after the PATCH succeeds.
    let completing = matches!(
        body.status.as_ref().and_then(|s| s.as_deref()),
        Some("completed") | Some("complete") | Some("ended")
    );
    let session_id = id.clone();
    let fin_user_id = user_id.clone();

    let result = tokio::task::spawn_blocking(move || {
        let conn = db.connect()?;
        // Build the SET clause only from fields present in the request so an
        // explicit null can clear a column (COALESCE(?, col) made that
        // impossible before).
        let sets = session_update_sets(&body);
        if !sets.is_empty() {
            let clause = sets
                .iter()
                .map(|(column, _)| *column)
                .collect::<Vec<_>>()
                .join(", ");
            let sql = format!(
                "UPDATE cowork_sessions SET {}, updated_at = CURRENT_TIMESTAMP WHERE id = ? AND user_id = ?",
                clause
            );
            let mut all: Vec<&dyn rusqlite::ToSql> = sets
                .iter()
                .map(|(_, value)| value as &dyn rusqlite::ToSql)
                .collect();
            all.push(&id);
            all.push(&user_id);
            conn.execute(&sql, rusqlite::params_from_iter(all))?;
        }
        Ok::<_, rusqlite::Error>(())
    })
    .await;

    match result {
        Ok(Ok(())) => {
            // Session reaching a terminal status finalizes its A:// run
            // (typed Result + run.completed). Best-effort: the PATCH itself
            // already succeeded.
            if completing {
                let fin = tokio::task::spawn_blocking({
                    let db = state.db.clone();
                    let user_id = fin_user_id.clone();
                    let id = session_id.clone();
                    move || {
                        let mut conn = db.connect()?;
                        crate::cowork::dag::finalize_session_run(&mut conn, &id, &user_id)
                    }
                })
                .await;
                if let Ok(Err(e)) = fin {
                    warn!("session run finalize failed: {}", e);
                }
            }
            Json(json!({"ok": true})).into_response()
        }
        Ok(Err(e)) => {
            warn!("DB error updating session: {}", e);
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({"error": "internal error"})),
            )
                .into_response()
        }
        Err(e) => {
            warn!("DB task panicked: {}", e);
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({"error": "internal error"})),
            )
                .into_response()
        }
    }
}

async fn delete_session(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    _headers: HeaderMap,
    Path(id): Path<String>,
) -> impl IntoResponse {
    let _quiet = match crate::trash::quiet_delete(&state.db, &user.user_id, "cowork_sessions", &id).await {
        Ok(guard) => guard,
        Err(message) => return crate::trash::stop_unconfirmed(message),
    };

    let db = state.db.clone();
    let user_id = user.user_id;
    let session_id = id.clone();
    let fin_user_id = user_id.clone();

    // Finalize the session's A:// run before the row (and its linkage)
    // disappears. Best-effort: deletion must not fail on a DAG error.
    let fin = tokio::task::spawn_blocking({
        let db = db.clone();
        let user_id = fin_user_id;
        let id = session_id.clone();
        move || {
            let mut conn = db.connect()?;
            crate::cowork::dag::finalize_session_run(&mut conn, &id, &user_id)
        }
    })
    .await;
    if let Ok(Err(e)) = fin {
        warn!("session run finalize failed: {}", e);
    }

    // Recently deleted (Projects redesign §1).
    let result = tokio::task::spawn_blocking(move || {
        let _quiet = _quiet;
        let conn = db.connect()?;
        let tx = conn.unchecked_transaction()?;
        let undo = crate::trash::take_tree(&tx, "cowork_sessions", "id = ?1 AND user_id = ?2", params![id, user_id])?;
        let Some(crate::trash::Undo::Row { row, .. }) = undo.first() else { return Ok(None) };
        let name = row.get("title").and_then(|v| v.as_str()).unwrap_or_default().to_string();
        let parent = match row.get("project_id").and_then(|v| v.as_str()) {
            Some(project_id) => tx
                .query_row(
                    "SELECT title FROM cowork_projects WHERE id = ?1 AND user_id = ?2 AND COALESCE(json_extract(metadata, '$.workspaceDeleted'), 0) <> 1 AND NOT EXISTS (SELECT 1 FROM trash_items t WHERE t.kind = 'project' AND t.item_id = cowork_projects.id)",
                    params![project_id, user_id],
                    |r| r.get::<_, String>(0),
                )
                .optional()?
                .map(|name| crate::trash::Parent { kind: "project".into(), id: project_id.to_string(), name }),
            None => None,
        };
        let stamp = crate::trash::put(
            &tx,
            crate::trash::Entry {
                kind: "session".into(),
                id: id.clone(),
                owner: user_id.clone(),
                name,
                parent,
                undo,
                ..Default::default()
            },
        )?;
        tx.commit()?;
        Ok::<_, rusqlite::Error>(Some(stamp))
    })
    .await;

    match result {
        Ok(Ok(Some(stamp))) => stamp.into_response(),
        Ok(Ok(None)) => (
            StatusCode::NOT_FOUND,
            Json(json!({"error": {"code": "not_found", "message": "Session not found"}})),
        )
            .into_response(),
        Ok(Err(e)) => {
            warn!("DB error deleting session: {}", e);
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({"error": "internal error"})),
            )
                .into_response()
        }
        Err(e) => {
            warn!("DB task panicked: {}", e);
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({"error": "internal error"})),
            )
                .into_response()
        }
    }
}

// ─── Personas ─────────────────────────────────────────────────────────────────

async fn list_personas(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    _headers: HeaderMap,
    Query(q): Query<ListQuery>,
) -> impl IntoResponse {
    let db = state.db.clone();
    let user_id = user.user_id;
    let (limit, offset) = clamp_list_window(&q);

    let rows = tokio::task::spawn_blocking(move || {
        let conn = db.connect()?;
        let mut stmt = conn.prepare(
            "SELECT id, user_id, name, description, system_prompt, tools, is_default, created_at, updated_at
             FROM cowork_personas WHERE user_id = ?1 ORDER BY updated_at DESC
             LIMIT ?2 OFFSET ?3"
        )?;
        let rows = stmt.query_map(params![user_id, limit, offset], |row| {
            Ok(PersonaRow {
                id: row.get(0)?,
                user_id: row.get(1)?,
                name: row.get(2)?,
                description: row.get(3)?,
                system_prompt: row.get(4)?,
                tools: row.get(5)?,
                is_default: row.get(6)?,
                created_at: row.get(7)?,
                updated_at: row.get(8)?,
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;
        Ok::<_, rusqlite::Error>(rows)
    })
    .await;

    match rows {
        Ok(Ok(personas)) => Json(json!({ "personas": personas })).into_response(),
        Ok(Err(e)) => {
            warn!("DB error listing personas: {}", e);
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({"error": "internal error"})),
            )
                .into_response()
        }
        Err(e) => {
            warn!("DB task panicked: {}", e);
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({"error": "internal error"})),
            )
                .into_response()
        }
    }
}

#[derive(Deserialize)]
struct CreatePersonaBody {
    name: String,
    description: Option<String>,
    system_prompt: String,
    tools: Option<String>,
    #[serde(rename = "isDefault")]
    is_default: Option<bool>,
}

async fn create_persona(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    _headers: HeaderMap,
    Json(body): Json<CreatePersonaBody>,
) -> impl IntoResponse {
    let id = uuid::Uuid::new_v4().to_string();
    let db = state.db.clone();
    let id2 = id.clone();
    let user_id = user.user_id;

    let result = tokio::task::spawn_blocking(move || {
        let conn = db.connect()?;
        conn.execute(
            "INSERT INTO cowork_personas (id, user_id, name, description, system_prompt, tools, is_default)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                id2,
                user_id,
                body.name,
                body.description,
                body.system_prompt,
                body.tools,
                body.is_default.map(|b| if b { 1 } else { 0 }).unwrap_or(0),
            ],
        )?;
        Ok::<_, rusqlite::Error>(())
    })
    .await;

    match result {
        Ok(Ok(())) => (
            StatusCode::CREATED,
            Json(json!({ "persona": { "id": id } })),
        )
            .into_response(),
        Ok(Err(e)) => {
            warn!("DB error creating persona: {}", e);
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({"error": "internal error"})),
            )
                .into_response()
        }
        Err(e) => {
            warn!("DB task panicked: {}", e);
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({"error": "internal error"})),
            )
                .into_response()
        }
    }
}

async fn get_persona(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    _headers: HeaderMap,
    Path(id): Path<String>,
) -> impl IntoResponse {
    let db = state.db.clone();
    let user_id = user.user_id;

    let row = tokio::task::spawn_blocking(move || {
        let conn = db.connect()?;
        let mut stmt = conn.prepare(
            "SELECT id, user_id, name, description, system_prompt, tools, is_default, created_at, updated_at
             FROM cowork_personas WHERE id = ?1 AND user_id = ?2"
        )?;
        let row = stmt.query_row(params![id, user_id], |row| {
            Ok(PersonaRow {
                id: row.get(0)?,
                user_id: row.get(1)?,
                name: row.get(2)?,
                description: row.get(3)?,
                system_prompt: row.get(4)?,
                tools: row.get(5)?,
                is_default: row.get(6)?,
                created_at: row.get(7)?,
                updated_at: row.get(8)?,
            })
        })?;
        Ok::<_, rusqlite::Error>(row)
    })
    .await;

    match row {
        Ok(Ok(persona)) => Json(json!({ "persona": persona })).into_response(),
        Ok(Err(rusqlite::Error::QueryReturnedNoRows)) => {
            (StatusCode::NOT_FOUND, Json(json!({"error": "not_found"}))).into_response()
        }
        Ok(Err(e)) => {
            warn!("DB error getting persona: {}", e);
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({"error": "internal error"})),
            )
                .into_response()
        }
        Err(e) => {
            warn!("DB task panicked: {}", e);
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({"error": "internal error"})),
            )
                .into_response()
        }
    }
}

#[derive(Deserialize)]
struct UpdatePersonaBody {
    // Option<Option<T>> patch semantics: outer None = absent (skip), inner
    // Some(v) = set (explicit null clears the column).
    name: Option<Option<String>>,
    description: Option<Option<String>>,
    system_prompt: Option<Option<String>>,
    tools: Option<Option<String>>,
    #[serde(rename = "isDefault")]
    is_default: Option<bool>,
}

async fn update_persona(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    _headers: HeaderMap,
    Path(id): Path<String>,
    Json(body): Json<UpdatePersonaBody>,
) -> impl IntoResponse {
    let db = state.db.clone();
    let user_id = user.user_id;

    let result = tokio::task::spawn_blocking(move || {
        let conn = db.connect()?;
        // Build the SET clause only from fields present in the request so an
        // explicit null can clear a column (COALESCE(?, col) made that
        // impossible before). is_default stays plain Option<bool> since the
        // column is NOT NULL; present = set, absent = skip.
        let mut sets: Vec<&str> = Vec::new();
        let mut vals: Vec<Option<String>> = Vec::new();
        if let Some(v) = body.name {
            sets.push("name = ?");
            vals.push(v);
        }
        if let Some(v) = body.description {
            sets.push("description = ?");
            vals.push(v);
        }
        if let Some(v) = body.system_prompt {
            sets.push("system_prompt = ?");
            vals.push(v);
        }
        if let Some(v) = body.tools {
            sets.push("tools = ?");
            vals.push(v);
        }
        let flag: Option<i64> = body.is_default.map(|b| if b { 1 } else { 0 });
        if flag.is_some() {
            sets.push("is_default = ?");
        }
        if !sets.is_empty() {
            let sql = format!(
                "UPDATE cowork_personas SET {}, updated_at = CURRENT_TIMESTAMP WHERE id = ? AND user_id = ?",
                sets.join(", ")
            );
            let mut all: Vec<&dyn rusqlite::ToSql> =
                vals.iter().map(|v| v as &dyn rusqlite::ToSql).collect();
            if let Some(ref f) = flag {
                all.push(f);
            }
            all.push(&id);
            all.push(&user_id);
            conn.execute(&sql, rusqlite::params_from_iter(all))?;
        }
        Ok::<_, rusqlite::Error>(())
    })
    .await;

    match result {
        Ok(Ok(())) => Json(json!({"success": true})).into_response(),
        Ok(Err(e)) => {
            warn!("DB error updating persona: {}", e);
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({"error": "internal error"})),
            )
                .into_response()
        }
        Err(e) => {
            warn!("DB task panicked: {}", e);
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({"error": "internal error"})),
            )
                .into_response()
        }
    }
}

async fn delete_persona(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    _headers: HeaderMap,
    Path(id): Path<String>,
) -> impl IntoResponse {
    let db = state.db.clone();
    let user_id = user.user_id;

    let result = tokio::task::spawn_blocking(move || {
        let conn = db.connect()?;
        conn.execute(
            "DELETE FROM cowork_personas WHERE id = ?1 AND user_id = ?2",
            params![id, user_id],
        )?;
        Ok::<_, rusqlite::Error>(())
    })
    .await;

    match result {
        Ok(Ok(())) => Json(json!({"success": true})).into_response(),
        Ok(Err(e)) => {
            warn!("DB error deleting persona: {}", e);
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({"error": "internal error"})),
            )
                .into_response()
        }
        Err(e) => {
            warn!("DB task panicked: {}", e);
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({"error": "internal error"})),
            )
                .into_response()
        }
    }
}

// ─── Projects ─────────────────────────────────────────────────────────────────

async fn list_projects(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    _headers: HeaderMap,
    Query(q): Query<ListQuery>,
) -> impl IntoResponse {
    let db = state.db.clone();
    let user_id = user.user_id;
    let (limit, offset) = clamp_list_window(&q);

    let rows = tokio::task::spawn_blocking(move || {
        let conn = db.connect()?;
        let mut stmt = conn.prepare(
            "SELECT id, user_id, title, description, instructions, metadata, git_remote, default_branch, created_at, updated_at
             FROM cowork_projects WHERE user_id = ?1 AND json_extract(metadata, '$.workspace.key') IS NULL ORDER BY updated_at DESC
             LIMIT ?2 OFFSET ?3"
        )?;
        let rows = stmt.query_map(params![user_id, limit, offset], |row| {
            Ok(ProjectRow {
                id: row.get(0)?,
                user_id: row.get(1)?,
                title: row.get(2)?,
                description: row.get(3)?,
                instructions: row.get(4)?,
                metadata: row.get(5)?,
                git_remote: row.get(6)?,
                default_branch: row.get(7)?,
                created_at: row.get(8)?,
                updated_at: row.get(9)?,
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;
        Ok::<_, rusqlite::Error>(rows)
    })
    .await;

    match rows {
        Ok(Ok(projects)) => Json(json!({ "projects": projects })).into_response(),
        Ok(Err(e)) => {
            warn!("DB error listing projects: {}", e);
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({"error": "internal error"})),
            )
                .into_response()
        }
        Err(e) => {
            warn!("DB task panicked: {}", e);
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({"error": "internal error"})),
            )
                .into_response()
        }
    }
}

#[derive(Deserialize)]
struct CreateProjectBody {
    /// Optional caller-chosen id (an account project's id from cloud-api, so
    /// the same project keeps one id everywhere). Creating the same id again
    /// for the same person is a no-op that answers 200.
    #[serde(default)]
    id: Option<String>,
    title: String,
    description: Option<String>,
    instructions: Option<String>,
    metadata: Option<String>,
    git_remote: Option<String>,
    default_branch: Option<String>,
}

pub(crate) enum CreateOutcome {
    Created,
    /// The same person already has a project with this id (a retried create).
    Existed,
    /// Someone else's project has this id.
    Taken,
}

/// A caller-chosen project id: 1-128 ASCII letters, digits, `-` or `_`
/// (UUIDs from cloud-api account projects fit).
pub(crate) fn valid_project_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 128 && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// Insert a project under `id`, idempotent per person.
fn insert_project_row(
    conn: &rusqlite::Connection,
    id: &str,
    user_id: &str,
    body: &CreateProjectBody,
) -> rusqlite::Result<CreateOutcome> {
    insert_project(
        conn,
        id,
        user_id,
        &body.title,
        body.description.as_deref(),
        body.instructions.as_deref(),
        body.metadata.as_deref(),
        body.git_remote.as_deref(),
        body.default_branch.as_deref(),
    )
}

/// `INSERT OR IGNORE` a cowork project row; shared with account_sync, which
/// adopts account projects under their cloud id.
#[allow(clippy::too_many_arguments)]
pub(crate) fn insert_project(
    conn: &rusqlite::Connection,
    id: &str,
    user_id: &str,
    title: &str,
    description: Option<&str>,
    instructions: Option<&str>,
    metadata: Option<&str>,
    git_remote: Option<&str>,
    default_branch: Option<&str>,
) -> rusqlite::Result<CreateOutcome> {
    if crate::trash::is_trashed(conn, &["project"], id) { return Ok(CreateOutcome::Taken); }

    let inserted = conn.execute(
        "INSERT OR IGNORE INTO cowork_projects (id, user_id, title, description, instructions, metadata, git_remote, default_branch)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        params![id, user_id, title, description, instructions, metadata, git_remote, default_branch],
    )?;
    if inserted > 0 {
        return Ok(CreateOutcome::Created);
    }
    let owner: Option<String> = conn
        .query_row("SELECT user_id FROM cowork_projects WHERE id = ?1", params![id], |r| r.get(0))
        .optional()?;
    Ok(if owner.as_deref() == Some(user_id) { CreateOutcome::Existed } else { CreateOutcome::Taken })
}

async fn create_project(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    _headers: HeaderMap,
    Json(body): Json<CreateProjectBody>,
) -> impl IntoResponse {
    let id = match body.id.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        Some(given) if valid_project_id(given) => given.to_string(),
        Some(_) => {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({"error": "id holds 1-128 letters, digits, '-' or '_'"})),
            )
                .into_response()
        }
        None => uuid::Uuid::new_v4().to_string(),
    };
    let db = state.db.clone();
    let id2 = id.clone();
    let user_id = user.user_id;

    let result = tokio::task::spawn_blocking(move || {
        let conn = db.connect()?;
        insert_project_row(&conn, &id2, &user_id, &body)
    })
    .await;

    match result {
        Ok(Ok(CreateOutcome::Created)) => (
            StatusCode::CREATED,
            Json(json!({ "project": { "id": id } })),
        )
            .into_response(),
        Ok(Ok(CreateOutcome::Existed)) => (StatusCode::OK, Json(json!({ "project": { "id": id } }))).into_response(),
        Ok(Ok(CreateOutcome::Taken)) => (
            StatusCode::CONFLICT,
            Json(json!({"error": "that project id is taken"})),
        )
            .into_response(),
        Ok(Err(e)) => {
            warn!("DB error creating project: {}", e);
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({"error": "internal error"})),
            )
                .into_response()
        }
        Err(e) => {
            warn!("DB task panicked: {}", e);
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({"error": "internal error"})),
            )
                .into_response()
        }
    }
}

async fn get_project(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    _headers: HeaderMap,
    Path(id): Path<String>,
) -> impl IntoResponse {
    let db = state.db.clone();
    let user_id = user.user_id;

    let row = tokio::task::spawn_blocking(move || {
        let conn = db.connect()?;
        let mut stmt = conn.prepare(
            "SELECT id, user_id, title, description, instructions, metadata, git_remote, default_branch, created_at, updated_at
             FROM cowork_projects WHERE id = ?1 AND user_id = ?2 AND COALESCE(json_extract(metadata, '$.workspaceDeleted'), 0) <> 1 AND NOT EXISTS (SELECT 1 FROM trash_items t WHERE t.kind = 'project' AND t.item_id = cowork_projects.id)"
        )?;
        let row = stmt.query_row(params![id, user_id], |row| {
            Ok(ProjectRow {
                id: row.get(0)?,
                user_id: row.get(1)?,
                title: row.get(2)?,
                description: row.get(3)?,
                instructions: row.get(4)?,
                metadata: row.get(5)?,
                git_remote: row.get(6)?,
                default_branch: row.get(7)?,
                created_at: row.get(8)?,
                updated_at: row.get(9)?,
            })
        })?;
        Ok::<_, rusqlite::Error>(row)
    })
    .await;

    match row {
        Ok(Ok(project)) => Json(json!({ "project": project })).into_response(),
        Ok(Err(rusqlite::Error::QueryReturnedNoRows)) => {
            (StatusCode::NOT_FOUND, Json(json!({"error": "not_found"}))).into_response()
        }
        Ok(Err(e)) => {
            warn!("DB error getting project: {}", e);
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({"error": "internal error"})),
            )
                .into_response()
        }
        Err(e) => {
            warn!("DB task panicked: {}", e);
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({"error": "internal error"})),
            )
                .into_response()
        }
    }
}

#[derive(Deserialize)]
struct UpdateProjectBody {
    // Option<Option<T>> patch semantics: outer None = absent (skip), inner
    // Some(v) = set (explicit null clears the column).
    title: Option<Option<String>>,
    description: Option<Option<String>>,
    instructions: Option<Option<String>>,
    metadata: Option<Option<String>>,
    git_remote: Option<Option<String>>,
    default_branch: Option<Option<String>>,
}

async fn update_project(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    _headers: HeaderMap,
    Path(id): Path<String>,
    Json(body): Json<UpdateProjectBody>,
) -> impl IntoResponse {
    let db = state.db.clone();
    let user_id = user.user_id;
    let touches_listing = body.title.is_some() || body.description.is_some() || body.instructions.is_some() || body.metadata.is_some();
    let (follow_db, follow_user, follow_id) = (state.db.clone(), user_id.clone(), id.clone());

    let result = tokio::task::spawn_blocking(move || {
        let conn = db.connect()?;
        // Build the SET clause only from fields present in the request so an
        // explicit null can clear a column (COALESCE(?, col) made that
        // impossible before).
        let mut sets: Vec<&str> = Vec::new();
        let mut vals: Vec<Option<String>> = Vec::new();
        if let Some(v) = body.title {
            sets.push("title = ?");
            vals.push(v);
        }
        if let Some(v) = body.description {
            sets.push("description = ?");
            vals.push(v);
        }
        if let Some(v) = body.instructions {
            sets.push("instructions = ?");
            vals.push(v);
        }
        if let Some(v) = body.metadata {
            // `status` belongs to the status-page endpoints: keep the stored
            // page so a client writing back a stale metadata copy can't undo
            // a bot's newer update.
            sets.push(
                "metadata = CASE WHEN json_valid(?)
                       AND json_type(CASE WHEN json_valid(metadata) THEN metadata ELSE '{}' END, '$.status') IS NOT NULL
                     THEN json_set(?, '$.status', json(json_extract(metadata, '$.status'))) ELSE ? END",
            );
            vals.push(v.clone());
            vals.push(v.clone());
            vals.push(v);
        }
        if let Some(v) = body.git_remote {
            sets.push("git_remote = ?");
            vals.push(v);
        }
        if let Some(v) = body.default_branch {
            sets.push("default_branch = ?");
            vals.push(v);
        }
        if !sets.is_empty() {
            let sql = format!(
                "UPDATE cowork_projects SET {}, updated_at = CURRENT_TIMESTAMP WHERE id = ? AND user_id = ?",
                sets.join(", ")
            );
            let mut all: Vec<&dyn rusqlite::ToSql> =
                vals.iter().map(|v| v as &dyn rusqlite::ToSql).collect();
            all.push(&id);
            all.push(&user_id);
            conn.execute(&sql, rusqlite::params_from_iter(all))?;
        }
        Ok::<_, rusqlite::Error>(())
    })
    .await;

    match result {
        Ok(Ok(())) => {
            if touches_listing {
                crate::project_share::follow_edit(follow_db, follow_user, follow_id);
            }
            Json(json!({"success": true})).into_response()
        }
        Ok(Err(e)) => {
            warn!("DB error updating project: {}", e);
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({"error": "internal error"})),
            )
                .into_response()
        }
        Err(e) => {
            warn!("DB task panicked: {}", e);
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({"error": "internal error"})),
            )
                .into_response()
        }
    }
}

// ─── Project status pages ─────────────────────────────────────────────────────

fn status_error_response(e: crate::project_status::StatusError) -> axum::response::Response {
    use crate::project_status::StatusError;
    match e {
        StatusError::NotFound => {
            (StatusCode::NOT_FOUND, Json(json!({"error": "not_found"}))).into_response()
        }
        StatusError::ProofRequired => (
            StatusCode::BAD_REQUEST,
            Json(json!({"error": "proof_required"})),
        )
            .into_response(),
        StatusError::Closed => (
            StatusCode::CONFLICT,
            Json(json!({"error": "project_closed"})),
        )
            .into_response(),
        StatusError::BadRequest(msg) => (
            StatusCode::BAD_REQUEST,
            Json(json!({"error": "bad_request", "message": msg})),
        )
            .into_response(),
        StatusError::Db(e) => {
            warn!("DB error on project status: {}", e);
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({"error": "internal error"})),
            )
                .into_response()
        }
    }
}

async fn get_project_status(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    _headers: HeaderMap,
    Path(id): Path<String>,
) -> impl IntoResponse {
    let db = state.db.clone();
    let user_id = user.user_id;
    let result = tokio::task::spawn_blocking(move || {
        let conn = db.connect().map_err(crate::project_status::StatusError::Db)?;
        crate::project_status::get_status(&conn, &id, &user_id)
    })
    .await;
    match result {
        Ok(Ok(status)) => Json(json!({ "status": status })).into_response(),
        Ok(Err(e)) => status_error_response(e),
        Err(e) => {
            warn!("DB task panicked: {}", e);
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({"error": "internal error"})),
            )
                .into_response()
        }
    }
}

async fn patch_project_status(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    _headers: HeaderMap,
    Path(id): Path<String>,
    Json(body): Json<crate::project_status::PatchBody>,
) -> impl IntoResponse {
    let db = state.db.clone();
    let user_id = user.user_id;
    let result = tokio::task::spawn_blocking(move || {
        let conn = db.connect().map_err(crate::project_status::StatusError::Db)?;
        crate::project_status::patch_status(&conn, &id, &user_id, &body)
    })
    .await;
    match result {
        Ok(Ok(status)) => Json(json!({ "status": status })).into_response(),
        Ok(Err(e)) => status_error_response(e),
        Err(e) => {
            warn!("DB task panicked: {}", e);
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({"error": "internal error"})),
            )
                .into_response()
        }
    }
}

async fn close_project_status(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    _headers: HeaderMap,
    Path(id): Path<String>,
    Json(body): Json<crate::project_status::CloseBody>,
) -> impl IntoResponse {
    let db = state.db.clone();
    let user_id = user.user_id;
    let reopen = body.reopen == Some(true);
    let pid = id.clone();
    let result = tokio::task::spawn_blocking(move || {
        let conn = db.connect().map_err(crate::project_status::StatusError::Db)?;
        crate::project_status::close_project(&conn, &id, &user_id, &body)
    })
    .await;
    match result {
        Ok(Ok((status, jobs))) => {
            // Cloud-scheduled routines run from gizzi's cron store; stop or
            // restart those jobs too. The local scheduler already skips paused rows.
            if !jobs.job_ids.is_empty() {
                use crate::thread_closeout::{CloseKind, CronControl, GizziCron, Stopped};
                let tag = format!("project-{pid}");
                let res = if reopen {
                    GizziCron.reopen(&tag, &jobs.job_ids).await
                } else {
                    let stopped = Stopped { job_ids: jobs.job_ids.clone(), ..Default::default() };
                    GizziCron.close(&tag, &stopped, CloseKind::Paused).await
                };
                if let Err(e) = res {
                    warn!(project = %pid, error = %e, "project close: gizzi cron update failed");
                }
            }
            Json(json!({ "status": status, "paused_routines": jobs.paused })).into_response()
        }
        Ok(Err(e)) => status_error_response(e),
        Err(e) => {
            warn!("DB task panicked: {}", e);
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({"error": "internal error"})),
            )
                .into_response()
        }
    }
}

/// Delete a project and what hangs off it, in one transaction. Its bot
/// threads stay with their bots, detached from the project (the bots' work
/// isn't lost); the project's team rows and Al's project chat go with it.
/// Before, only the project row went, leaving threads and team rows pointing
/// at a project that no longer existed. Returns whether a project was deleted.
pub(crate) fn delete_project_rows(conn: &rusqlite::Connection, id: &str, user_id: &str) -> rusqlite::Result<bool> {
    let tx = conn.unchecked_transaction()?;
    let deleted = remove_project_rows(&tx, id, user_id)?;
    tx.commit()?;
    Ok(deleted)
}

/// The removal itself, inside the caller's transaction.
fn remove_project_rows(tx: &rusqlite::Connection, id: &str, user_id: &str) -> rusqlite::Result<bool> {
    // A registered workspace (a code or design project a browser holds) keeps
    // an empty row with only its key: that browser re-registers it whenever its
    // page opens, and a removed row would come back on every other device.
    let scrubbed = tx.execute(
        "UPDATE cowork_projects
         SET title = '', description = NULL, instructions = NULL,
             metadata = json_object('workspace', json_object('key', json_extract(metadata, '$.workspace.key')), 'workspaceDeleted', 1),
             updated_at = CURRENT_TIMESTAMP
         WHERE id = ?1 AND user_id = ?2 AND json_valid(metadata) AND json_extract(metadata, '$.workspace.key') IS NOT NULL",
        params![id, user_id],
    )?;
    let deleted = if scrubbed > 0 {
        scrubbed
    } else {
        tx.execute(
            "DELETE FROM cowork_projects WHERE id = ?1 AND user_id = ?2 AND COALESCE(json_extract(metadata, '$.workspaceDeleted'), 0) <> 1 AND NOT EXISTS (SELECT 1 FROM trash_items t WHERE t.kind = 'project' AND t.item_id = cowork_projects.id)",
            params![id, user_id],
        )?
    };
    if deleted > 0 {
        tx.execute(
            "UPDATE bot_threads SET project_id = NULL WHERE project_id = ?1 AND user_id = ?2",
            params![id, user_id],
        )?;
        // Subagents started from the Delegate board live and die with the project.
        tx.execute(
            "DELETE FROM agents WHERE type = 'project-subagent' AND parent_agent_id = ?1 AND user_id = ?2",
            params![format!("project-worker-{id}"), user_id],
        )?;
        tx.execute("DELETE FROM project_bots WHERE project_id = ?1", params![id])?;
        tx.execute(
            "DELETE FROM project_messages WHERE project_id = ?1 AND user_id = ?2",
            params![id, user_id],
        )?;
    }
    Ok(deleted > 0)
}

/// `DELETE /cowork/projects/:id` for a person (Projects redesign §1): the same
/// removal as [`delete_project_rows`], with every row it deletes or changes
/// recorded in the trash ledger so Restore puts the project, its bots, its
/// Delegate subagents, its messages and its threads' links back. Account sync
/// still calls `delete_project_rows` (the account already deleted it).
pub(crate) fn trash_project_rows(
    conn: &rusqlite::Connection,
    id: &str,
    user_id: &str,
) -> rusqlite::Result<Option<crate::trash::Stamp>> {
    use crate::trash::{read_rows, take_rows, take_tree, Undo};
    let tx = rusqlite::Transaction::new_unchecked(conn, rusqlite::TransactionBehavior::Immediate)?;
    if crate::trash::is_trashed(&tx, &["project"], id) { return Ok(None); }
    let Some(row) = read_rows(&tx, "cowork_projects", "id = ?1 AND user_id = ?2", params![id, user_id])?.pop() else {
        return Ok(None);
    };
    let name = row.get("title").and_then(|v| v.as_str()).unwrap_or_default().to_string();
    // Snapshot threads before removing the subagents that own some of them.
    // All of these children live in the parent's one ledger entry and share
    // its deletion/restore boundary; independently trashed children stay out.
    let threads = take_tree(&tx, "bot_threads", "project_id = ?1 AND user_id = ?2", params![id, user_id])?;
    let mut agents = take_tree(&tx, "agents", "type = 'project-subagent' AND parent_agent_id = ?1 AND user_id = ?2", params![format!("project-worker-{id}"), user_id])?;
    let mut undo = vec![Undo::Row { table: "cowork_projects".into(), row, replace: true }];
    // Restore parent, worker bots, then threads and generation links.
    undo.append(&mut agents);
    undo.extend(threads);
    undo.extend(take_rows(&tx, "project_bots", "project_id = ?1", params![id])?);
    undo.extend(take_rows(&tx, "project_messages", "project_id = ?1 AND user_id = ?2", params![id, user_id])?);
    undo.extend(take_tree(&tx, "cowork_sessions", "project_id = ?1 AND user_id = ?2", params![id, user_id])?);
    undo.extend(take_rows(&tx, "cowork_project_files", "project_id = ?1 AND user_id = ?2", params![id, user_id])?);
    undo.extend(take_rows(&tx, "project_session_memberships", "project_id = ?1 AND user_id = ?2", params![id, user_id])?);
    if !remove_project_rows(&tx, id, user_id)? { return Ok(None); }
    let stamp = crate::trash::put(
        &tx,
        crate::trash::Entry {
            kind: "project".into(),
            id: id.to_string(),
            owner: user_id.to_string(),
            name,
            undo,
            ..Default::default()
        },
    )?;
    tx.commit()?;
    Ok(Some(stamp))
}

async fn delete_project(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    _headers: HeaderMap,
    Path(id): Path<String>,
) -> impl IntoResponse {
    let _quiet = match crate::trash::quiet_delete(&state.db, &user.user_id, "cowork_projects", &id).await {
        Ok(guard) => guard,
        Err(message) => return crate::trash::stop_unconfirmed(message),
    };

    let db = state.db.clone();
    let user_id = user.user_id;

    let result = tokio::task::spawn_blocking(move || {
        let _quiet = _quiet;
        let conn = db.connect()?;
        trash_project_rows(&conn, &id, &user_id)
    })
    .await;

    match result {
        Ok(Ok(Some(stamp))) => stamp.into_response(),
        Ok(Ok(None)) => (
            StatusCode::NOT_FOUND,
            Json(json!({"error": {"code": "not_found", "message": "Project not found"}})),
        )
            .into_response(),
        Ok(Err(e)) => {
            warn!("DB error deleting project: {}", e);
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({"error": "internal error"})),
            )
                .into_response()
        }
        Err(e) => {
            warn!("DB task panicked: {}", e);
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({"error": "internal error"})),
            )
                .into_response()
        }
    }
}

// ─── Project files ────────────────────────────────────────────────────────────
//
// Metadata rows for files attached to a project (Claude-style project
// knowledge). Blobs live behind /api/v1/uploads (`upload_id`) or external
// URLs (`url`); these rows only record what belongs to which project.

async fn list_project_files(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    _headers: HeaderMap,
    Path(id): Path<String>,
    Query(q): Query<ListQuery>,
) -> impl IntoResponse {
    let db = state.db.clone();
    let user_id = user.user_id;
    let (limit, offset) = clamp_list_window(&q);

    let rows = tokio::task::spawn_blocking(move || {
        let conn = db.connect()?;
        let mut stmt = conn.prepare(
            "SELECT id, project_id, user_id, name, url, upload_id, media_type, created_at
             FROM cowork_project_files WHERE project_id = ?1 AND user_id = ?2 ORDER BY created_at DESC
             LIMIT ?3 OFFSET ?4",
        )?;
        let rows = stmt
            .query_map(params![id, user_id, limit, offset], |row| {
                Ok(ProjectFileRow {
                    id: row.get(0)?,
                    project_id: row.get(1)?,
                    user_id: row.get(2)?,
                    name: row.get(3)?,
                    url: row.get(4)?,
                    upload_id: row.get(5)?,
                    media_type: row.get(6)?,
                    created_at: row.get(7)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok::<_, rusqlite::Error>(rows)
    })
    .await;

    match rows {
        Ok(Ok(files)) => Json(json!({ "files": files })).into_response(),
        Ok(Err(e)) if is_no_such_table(&e) => {
            // Backend predates the V28 migration — report an empty list rather
            // than 500ing so clients can render their normal empty state.
            Json(json!({ "files": [] })).into_response()
        }
        Ok(Err(e)) => {
            warn!("DB error listing project files: {}", e);
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({"error": "internal error"})),
            )
                .into_response()
        }
        Err(e) => {
            warn!("DB task panicked: {}", e);
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({"error": "internal error"})),
            )
                .into_response()
        }
    }
}

#[derive(Deserialize)]
struct CreateProjectFileBody {
    name: String,
    url: Option<String>,
    upload_id: Option<String>,
    media_type: Option<String>,
}

async fn create_project_file(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    _headers: HeaderMap,
    Path(project_id): Path<String>,
    Json(body): Json<CreateProjectFileBody>,
) -> impl IntoResponse {
    let id = uuid::Uuid::new_v4().to_string();
    let db = state.db.clone();
    let id2 = id.clone();
    let user_id = user.user_id;

    let result = tokio::task::spawn_blocking(move || {
        let conn = db.connect()?;
        conn.execute(
            "INSERT INTO cowork_project_files (id, project_id, user_id, name, url, upload_id, media_type)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                id2,
                project_id,
                user_id,
                body.name,
                body.url,
                body.upload_id,
                body.media_type,
            ],
        )?;
        Ok::<_, rusqlite::Error>(())
    })
    .await;

    match result {
        Ok(Ok(())) => (
            StatusCode::CREATED,
            Json(json!({ "file": { "id": id } })),
        )
            .into_response(),
        Ok(Err(e)) => {
            warn!("DB error creating project file: {}", e);
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({"error": "internal error"})),
            )
                .into_response()
        }
        Err(e) => {
            warn!("DB task panicked: {}", e);
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({"error": "internal error"})),
            )
                .into_response()
        }
    }
}

async fn delete_project_file(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    _headers: HeaderMap,
    Path((project_id, file_id)): Path<(String, String)>,
) -> impl IntoResponse {
    let db = state.db.clone();
    let user_id = user.user_id;

    // Recently deleted (Projects redesign §1). The blob behind `upload_id`
    // was never removed with the row (uploads can be shared), so neither the
    // trash nor its purge touches it.
    let result = tokio::task::spawn_blocking(move || {
        let conn = db.connect()?;
        let tx = conn.unchecked_transaction()?;
        let project_name: Option<String> = tx
            .query_row(
                "SELECT title FROM cowork_projects WHERE id = ?1 AND user_id = ?2 AND COALESCE(json_extract(metadata, '$.workspaceDeleted'), 0) <> 1 AND NOT EXISTS (SELECT 1 FROM trash_items t WHERE t.kind = 'project' AND t.item_id = cowork_projects.id)",
                params![project_id, user_id],
                |r| r.get(0),
            )
            .optional()?;
        let undo = crate::trash::take_rows(
            &tx,
            "cowork_project_files",
            "id = ?1 AND project_id = ?2 AND user_id = ?3",
            params![file_id, project_id, user_id],
        )?;
        let Some(crate::trash::Undo::Row { row, .. }) = undo.first() else { return Ok(None) };
        let name = row.get("name").and_then(|v| v.as_str()).unwrap_or_default().to_string();
        let stamp = crate::trash::put(
            &tx,
            crate::trash::Entry {
                kind: "file".into(),
                id: file_id.clone(),
                owner: user_id.clone(),
                name,
                parent: project_name.map(|name| crate::trash::Parent { kind: "project".into(), id: project_id.clone(), name }),
                undo,
                ..Default::default()
            },
        )?;
        tx.commit()?;
        Ok::<_, rusqlite::Error>(Some(stamp))
    })
    .await;

    match result {
        Ok(Ok(Some(stamp))) => stamp.into_response(),
        Ok(Ok(None)) => (
            StatusCode::NOT_FOUND,
            Json(json!({"error": {"code": "not_found", "message": "File not found"}})),
        )
            .into_response(),
        Ok(Err(e)) => {
            warn!("DB error deleting project file: {}", e);
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({"error": "internal error"})),
            )
                .into_response()
        }
        Err(e) => {
            warn!("DB task panicked: {}", e);
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({"error": "internal error"})),
            )
                .into_response()
        }
    }
}

// ─── Memory ───────────────────────────────────────────────────────────────────

#[derive(Debug, serde::Deserialize)]
pub struct MemoryPrincipalQuery {
    /// Principal scope (A-T2): when set, only entries owned by or granted to
    /// this principal are returned (default-deny cross-principal).
    pub principal: Option<String>,
    /// With `principal`: only entries that principal owns (a bot's own
    /// memory), not unowned or granted ones.
    #[serde(default)]
    pub owned: bool,
    /// A bot's id: scopes to that bot's own principal (resolved here, so
    /// clients never build A:// ids). Implies `owned`.
    pub bot: Option<String>,
    /// List window bounds, clamped the same way as every other list endpoint.
    #[serde(flatten)]
    pub window: ListQuery,
}

async fn get_memory(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    _headers: HeaderMap,
    Query(query): Query<MemoryPrincipalQuery>,
) -> impl IntoResponse {
    let db = state.db.clone();
    let user_id = user.user_id;
    let owned = query.owned || query.bot.is_some();
    let bot = query.bot;
    let (limit, offset) = clamp_list_window(&query.window);
    let explicit = query.principal;

    let rows = tokio::task::spawn_blocking(move || {
        let conn = db.connect()?;
        let principal = match bot.as_deref() {
            Some(b) => match bot_memory_principal(&conn, &user_id, b)? {
                Some(p) => Some(p),
                None => return Ok((Vec::new(), None)),
            },
            None => explicit,
        };
        // Principal-scoped path enforces owner+grants (A-T2); unscoped keeps
        // the legacy user-filtered behavior.
        let memories = allternit_cowork_runtime::sqlite_store::search_memory_entries(
            &conn,
            &user_id,
            principal.as_deref(),
            None,
            limit,
            offset,
        )
        .map_err(|e| rusqlite::Error::ToSqlConversionFailure(Box::new(e)))?;
        Ok::<_, rusqlite::Error>((memories, principal))
    })
    .await;

    match rows {
        Ok(Ok((mut memories, principal))) => {
            if let (true, Some(p)) = (owned, principal.as_deref()) {
                memories.retain(|m| m["owner_principal"].as_str() == Some(p));
            }
            Json(json!({ "memories": memories })).into_response()
        }
        Ok(Err(e)) if is_no_such_table(&e) => {
            Json(json!({ "memories": Vec::<MemoryEntryRow>::new() })).into_response()
        }
        Ok(Err(e)) => {
            warn!("DB error getting memories: {}", e);
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({"error": "internal error"})),
            )
                .into_response()
        }
        Err(e) => {
            warn!("DB task panicked: {}", e);
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({"error": "internal error"})),
            )
                .into_response()
        }
    }
}

/// The principal that owns a bot's memory: its A:// principal when it has
/// one, else a stable local id (bots that only exist on this device, like
/// the packaged Gizzi, have no agents row). `None` when the id belongs to
/// another user's bot. Entries stay user-scoped either way.
pub(crate) fn bot_memory_principal(conn: &rusqlite::Connection, user_id: &str, bot_id: &str) -> rusqlite::Result<Option<String>> {
    let local = || format!("a://local/bot/{bot_id}");
    match conn.query_row(
        "SELECT user_id, principal_id FROM agents WHERE id = ?1",
        rusqlite::params![bot_id],
        |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?)),
    ) {
        Ok((owner, _)) if owner != user_id => Ok(None),
        Ok((_, p)) => Ok(Some(p.filter(|p| !p.is_empty()).unwrap_or_else(local))),
        Err(rusqlite::Error::QueryReturnedNoRows) => Ok(Some(local())),
        Err(e) => Err(e),
    }
}

/// Forget one memory entry (the bot detail Memory tab's "Forget").
async fn delete_memory(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    Path(id): Path<String>,
) -> impl IntoResponse {
    let db = state.db.clone();
    let user_id = user.user_id;
    let result = tokio::task::spawn_blocking(move || {
        // Bot/project memory lives in its Memory Drive: forget it there.
        match crate::memory_drive_cowork::forget(&db, &user_id, &id) {
            Ok(Some(found)) => return Ok(found),
            Ok(None) => {}
            Err(e) => return Err(rusqlite::Error::ToSqlConversionFailure(Box::new(e))),
        }
        let conn = db.connect()?;
        allternit_cowork_runtime::sqlite_store::delete_memory_entry(&conn, &user_id, &id)
            .map_err(|e| rusqlite::Error::ToSqlConversionFailure(Box::new(e)))
    })
    .await;
    match result {
        Ok(Ok(true)) => StatusCode::NO_CONTENT.into_response(),
        Ok(Ok(false)) => (StatusCode::NOT_FOUND, Json(json!({"error": "memory not found"}))).into_response(),
        Ok(Err(e)) => {
            warn!("DB error deleting memory: {}", e);
            (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({"error": "internal error"}))).into_response()
        }
        Err(e) => {
            warn!("DB task panicked: {}", e);
            (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({"error": "internal error"}))).into_response()
        }
    }
}

#[derive(Deserialize)]
struct UpdateMemoryBody {
    content: Option<String>,
    #[serde(rename = "type")]
    type_: Option<String>,
}

/// Edit one memory entry in place (`PATCH /cowork/memory/:id`): new text
/// and/or type, same id. Drive-backed entries change in one drive commit,
/// never as delete + re-add.
async fn update_memory(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    Path(id): Path<String>,
    Json(body): Json<UpdateMemoryBody>,
) -> impl IntoResponse {
    if body.content.is_none() && body.type_.is_none() {
        return (StatusCode::BAD_REQUEST, Json(json!({"error": "send content or type"}))).into_response();
    }
    let db = state.db.clone();
    let user_id = user.user_id;
    let result = tokio::task::spawn_blocking(move || {
        crate::memory_drive_cowork::update(&db, &user_id, &id, body.content.as_deref(), body.type_.as_deref())
    })
    .await;
    match result {
        Ok(Ok(true)) => StatusCode::NO_CONTENT.into_response(),
        Ok(Ok(false)) => (StatusCode::NOT_FOUND, Json(json!({"error": "memory not found"}))).into_response(),
        Ok(Err(crate::memory_drive_service::ServiceError::Provenance(msg))) => {
            (StatusCode::UNPROCESSABLE_ENTITY, Json(json!({"error": msg}))).into_response()
        }
        Ok(Err(e)) => {
            warn!("Error updating memory: {}", e);
            (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({"error": "internal error"}))).into_response()
        }
        Err(e) => {
            warn!("DB task panicked: {}", e);
            (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({"error": "internal error"}))).into_response()
        }
    }
}

#[derive(Deserialize)]
struct StoreMemoryBody {
    project_id: Option<String>,
    session_id: Option<String>,
    content: String,
    #[serde(rename = "type")]
    type_: Option<String>,
    tags: Option<String>,
    source: Option<String>,
    /// Owning principal (A-T2); writes are attributed to this principal.
    principal: Option<String>,
    /// Principals explicitly granted access (default-deny otherwise).
    grants: Option<Vec<String>>,
    /// A bot's id: the entry is owned by that bot's principal.
    bot: Option<String>,
}

async fn store_memory(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    _headers: HeaderMap,
    Json(body): Json<StoreMemoryBody>,
) -> impl IntoResponse {
    let db = state.db.clone();
    let user_id = user.user_id;
    let type_ = body.type_.clone().unwrap_or_else(|| "fact".to_string());

    let result = tokio::task::spawn_blocking(move || {
        let mut conn = db.connect()?;
        let principal = match body.bot.as_deref() {
            Some(b) => Some(
                bot_memory_principal(&conn, &user_id, b)?
                    .ok_or(rusqlite::Error::QueryReturnedNoRows)?,
            ),
            None => body.principal.clone(),
        };
        // A bot's or project's memory is saved to its Memory Drive.
        let drive_entry = crate::memory_drive_cowork::CoworkEntry {
            project_id: body.project_id.clone(),
            session_id: body.session_id.clone(),
            content: body.content.clone(),
            type_: type_.clone(),
            tags: body.tags.clone(),
            source: body.source.clone(),
            owner_principal: principal.clone(),
            grants: body.grants.clone().unwrap_or_default(),
            ..Default::default()
        };
        match crate::memory_drive_cowork::store(&db, &user_id, drive_entry) {
            Ok(Some(id)) => return Ok(id),
            Ok(None) => {}
            Err(e) => return Err(rusqlite::Error::ToSqlConversionFailure(Box::new(e))),
        }
        allternit_cowork_runtime::sqlite_store::store_memory_entry(
            &mut conn,
            &user_id,
            body.project_id.as_deref(),
            body.session_id.as_deref(),
            &body.content,
            &type_,
            body.tags.as_deref(),
            body.source.as_deref(),
            principal.as_deref(),
            &body.grants.clone().unwrap_or_default(),
        )
        .map_err(|e| rusqlite::Error::ToSqlConversionFailure(Box::new(e)))
    })
    .await;

    match result {
        Ok(Ok(id)) => {
            (StatusCode::CREATED, Json(json!({ "memory": { "id": id } }))).into_response()
        }
        Ok(Err(rusqlite::Error::QueryReturnedNoRows)) => {
            (StatusCode::NOT_FOUND, Json(json!({"error": "bot not found"}))).into_response()
        }
        Ok(Err(e)) => {
            warn!("DB error storing memory: {}", e);
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({"error": "internal error"})),
            )
                .into_response()
        }
        Err(e) => {
            warn!("DB task panicked: {}", e);
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({"error": "internal error"})),
            )
                .into_response()
        }
    }
}

#[derive(Deserialize)]
struct SearchMemoryBody {
    query: String,
    limit: Option<i64>,
}

async fn search_memory(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    _headers: HeaderMap,
    Json(body): Json<SearchMemoryBody>,
) -> impl IntoResponse {
    let db = state.db.clone();
    let user_id = user.user_id;
    let limit = body
        .limit
        .unwrap_or(LIST_DEFAULT_LIMIT)
        .clamp(1, LIST_MAX_LIMIT);
    let pattern = format!("%{}%", body.query.replace('%', "\\%").replace('_', "\\_"));

    let rows = tokio::task::spawn_blocking(move || {
        let conn = db.connect()?;
        let mut stmt = conn.prepare(
            "SELECT id, user_id, project_id, session_id, content, type, tags, source, created_at
             FROM cowork_memory_entries
             WHERE user_id = ?1 AND content LIKE ?2 ESCAPE '\\'
             ORDER BY created_at DESC
             LIMIT ?3",
        )?;
        let rows = stmt
            .query_map(params![user_id, pattern, limit], |row| {
                Ok(MemoryEntryRow {
                    id: row.get(0)?,
                    user_id: row.get(1)?,
                    project_id: row.get(2)?,
                    session_id: row.get(3)?,
                    content: row.get(4)?,
                    type_: row.get(5)?,
                    tags: row.get(6)?,
                    source: row.get(7)?,
                    created_at: row.get(8)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok::<_, rusqlite::Error>(rows)
    })
    .await;

    match rows {
        Ok(Ok(memories)) => Json(json!({ "results": memories })).into_response(),
        Ok(Err(e)) if is_no_such_table(&e) => {
            Json(json!({ "results": Vec::<MemoryEntryRow>::new() })).into_response()
        }
        Ok(Err(e)) => {
            warn!("DB error searching memories: {}", e);
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({"error": "internal error"})),
            )
                .into_response()
        }
        Err(e) => {
            warn!("DB task panicked: {}", e);
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({"error": "internal error"})),
            )
                .into_response()
        }
    }
}

#[derive(Deserialize)]
struct SearchMemoryQuery {
    query: Option<String>,
    limit: Option<i64>,
}

async fn search_memory_get(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    Query(params): Query<SearchMemoryQuery>,
) -> impl IntoResponse {
    let query = params.query.unwrap_or_default();
    let body = SearchMemoryBody {
        query,
        limit: params.limit,
    };
    search_memory(State(state), Extension(user), HeaderMap::new(), Json(body)).await
}

async fn memory_health(
    State(state): State<Arc<AppState>>,
    Extension(_user): Extension<AuthUser>,
    headers: HeaderMap,
) -> impl IntoResponse {
    let _user = match get_user(&headers) {
        Some(u) => u,
        None => return unauthorized(),
    };
    let db = state.db.clone();

    let healthy = tokio::task::spawn_blocking(move || {
        let conn = db.connect()?;
        conn.execute("SELECT 1", [])?;
        Ok::<_, rusqlite::Error>(())
    })
    .await;

    match healthy {
        Ok(Ok(())) => Json(json!({"status": "healthy", "connected": true})).into_response(),
        Ok(Err(e)) => {
            warn!("DB health check failed: {}", e);
            Json(json!({"status": "unhealthy", "connected": false, "error": e.to_string()}))
                .into_response()
        }
        Err(e) => {
            warn!("DB health task panicked: {}", e);
            Json(json!({"status": "unhealthy", "connected": false, "error": "internal error"}))
                .into_response()
        }
    }
}

// ─── Connectors / Approvals / Suggestions ─────────────────────────────────────

async fn list_connectors(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    _headers: HeaderMap,
    Query(q): Query<ListQuery>,
) -> impl IntoResponse {
    let db = state.db.clone();
    let user_id = user.user_id;
    let (limit, offset) = clamp_list_window(&q);

    let rows = tokio::task::spawn_blocking(move || {
        let conn = db.connect()?;
        let mut stmt = conn.prepare(
            "SELECT id, user_id, name, enabled, config, last_used, created_at, updated_at
             FROM cowork_connectors WHERE user_id = ?1 ORDER BY updated_at DESC
             LIMIT ?2 OFFSET ?3",
        )?;
        let rows = stmt
            .query_map(params![user_id, limit, offset], |row| {
                Ok(ConnectorRow {
                    id: row.get(0)?,
                    user_id: row.get(1)?,
                    name: row.get(2)?,
                    enabled: row.get(3)?,
                    config: row.get(4)?,
                    last_used: row.get(5)?,
                    created_at: row.get(6)?,
                    updated_at: row.get(7)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok::<_, rusqlite::Error>(rows)
    })
    .await;

    match rows {
        Ok(Ok(connectors)) => Json(json!({ "connectors": connectors })).into_response(),
        Ok(Err(e)) if is_no_such_table(&e) => {
            Json(json!({ "connectors": Vec::<ConnectorRow>::new() })).into_response()
        }
        Ok(Err(e)) => {
            warn!("DB error listing connectors: {}", e);
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({"error": "internal error"})),
            )
                .into_response()
        }
        Err(e) => {
            warn!("DB task panicked: {}", e);
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({"error": "internal error"})),
            )
                .into_response()
        }
    }
}

/// Prepare the approvals list statement, filtering out decided rows.
///
/// Prefers the V143+ filter (`dismissed = 0`) so decided/dismissed approvals
/// leave the pending set; on schemas where the dismissed column does not
/// exist yet, degrades to the unfiltered select rather than erroring. A
/// missing table surfaces as a prepare error and is handled by the caller's
/// is_no_such_table fallback.
pub(crate) fn prepare_approvals_list_stmt(
    conn: &rusqlite::Connection,
) -> rusqlite::Result<rusqlite::Statement<'_>> {
    conn.prepare(
        "SELECT id, user_id, content, source, dismissed, created_at
         FROM cowork_approvals
         WHERE (user_id = ?1 OR user_id IS NULL) AND dismissed = 0
         ORDER BY created_at DESC
         LIMIT ?2 OFFSET ?3",
    )
    .or_else(|e| {
        if e.to_string().contains("no such column") {
            // The fallback cannot project `dismissed` either on a pre-V143
            // schema; substitute a literal 0 (never dismissed) instead.
            conn.prepare(
                "SELECT id, user_id, content, source, 0 AS dismissed, created_at
                 FROM cowork_approvals
                 WHERE (user_id = ?1 OR user_id IS NULL)
                 ORDER BY created_at DESC
                 LIMIT ?2 OFFSET ?3",
            )
        } else {
            Err(e)
        }
    })
}

async fn list_approvals(
    State(state): State<Arc<AppState>>,
    Extension(_user): Extension<AuthUser>,
    credential: Option<Extension<crate::enterprise_auth::CredentialContext>>,
    oauth: Option<Extension<crate::auth::OAuthAccessToken>>,
    headers: HeaderMap,
    Query(q): Query<ListQuery>,
) -> impl IntoResponse {
    let user = match get_user(&headers) {
        Some(u) => u,
        None => return unauthorized(),
    };
    let db = state.db.clone();
    let user_id = _user.user_id;
    let (limit, offset) = clamp_list_window(&q);
    // Agents hold this user's token too: what a mail ask contains is for the person only.
    let person = crate::mail_connector_bridge::person_at(&state, &headers, credential.is_some(), oauth.is_some(), &user_id).await;

    let rows = tokio::task::spawn_blocking(move || {
        let conn = db.connect()?;
        // A:// §8.18 / §16: approvals are per-user; never return other users' rows.
        let mut stmt = prepare_approvals_list_stmt(&conn)?;
        let rows = stmt
            .query_map(params![user_id, limit, offset], |row| {
                let (content, source): (String, String) = (row.get(2)?, row.get(3)?);
                Ok(SuggestionRow {
                    id: row.get(0)?,
                    user_id: row.get(1)?,
                    content: if person { content } else { crate::mail_connector_bridge::without_contents(&source, content) },
                    source,
                    dismissed: row.get(4)?,
                    created_at: row.get(5)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok::<_, rusqlite::Error>(rows)
    })
    .await;

    match rows {
        Ok(Ok(approvals)) => Json(json!({
            "approvals": &approvals,
            "pending": &approvals,
        }))
            .into_response(),
        Ok(Err(e)) if is_no_such_table(&e) => Json(json!({
            "approvals": Vec::<SuggestionRow>::new(),
            "pending": Vec::<SuggestionRow>::new(),
        }))
            .into_response(),
        Ok(Err(e)) => {
            warn!("DB error listing approvals: {}", e);
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({"error": "internal error"})),
            )
                .into_response()
        }
        Err(e) => {
            warn!("DB task panicked: {}", e);
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({"error": "internal error"})),
            )
                .into_response()
        }
    }
}

// ─── Approval decisions ───────────────────────────────────────────────────────

#[derive(Deserialize)]
struct ApprovalDecisionBody {
    /// Frontend sends `actionId` (the cowork_approvals row id).
    #[serde(rename = "actionId")]
    action_id: Option<String>,
    /// Tolerated alias for non-gate callers.
    id: Option<String>,
    /// Frontend sends `decision`; `action` is accepted as an alias.
    decision: Option<String>,
    action: Option<String>,
    /// The person's answer to a provider question on a D16 subscription
    /// card (relayed to the paused fabric task).
    answer: Option<String>,
    /// `"always"`: relay gizzi's project-scoped "always" (cards with `always` patterns).
    /// `"task"`: "Allow for this task" — relay a session-scoped `task` reply
    /// and record a one-task grant for the bot thread (`task_grants`). Only
    /// honoured when the card carries a `grantKey`; otherwise it is "once".
    #[serde(default)]
    scope: Option<String>,
}

enum ApprovalOutcome {
    Approved,
    Rejected,
    Dismissed,
}

fn normalize_approval_decision(raw: &str) -> Option<ApprovalOutcome> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "approved" | "approve" | "allow" | "grant" => Some(ApprovalOutcome::Approved),
        "rejected" | "reject" | "deny" | "denied" => Some(ApprovalOutcome::Rejected),
        "dismissed" | "dismiss" => Some(ApprovalOutcome::Dismissed),
        _ => None,
    }
}

/// Apply an approval decision to a cowork_approvals row, scoped to the
/// requesting user (NULL-user rows are global and match anyone). Returns the
/// number of rows updated — 0 means the row is missing or owned by someone
/// else, which the caller maps to 404.
fn apply_approval_decision(
    conn: &rusqlite::Connection,
    approval_id: &str,
    outcome: &ApprovalOutcome,
    user_id: &str,
) -> rusqlite::Result<usize> {
    write_approval_decision(conn, approval_id, outcome, user_id, false)
}

/// Close a still-open row with this decision. Exactly one of several
/// concurrent decisions gets 1 back; only that one relays, mints or runs.
fn claim_open_approval(
    conn: &rusqlite::Connection,
    approval_id: &str,
    outcome: &ApprovalOutcome,
    user_id: &str,
) -> rusqlite::Result<usize> {
    write_approval_decision(conn, approval_id, outcome, user_id, true)
}

/// Withdraw a still-open routed ask as its requester (the Island bar's cancel,
/// `bar_routes.rs`): closed as dismissed, with `approval.resolved` recorded, the
/// same write as a requester's own dismiss. `false` when it was already closed.
pub(crate) fn withdraw_routed_ask(conn: &rusqlite::Connection, approval_id: &str, requester: &str) -> rusqlite::Result<bool> {
    Ok(claim_open_approval(conn, approval_id, &ApprovalOutcome::Dismissed, requester)? > 0)
}

/// Owner ledger → the cloud event backbone (`approval.resolved`). A gateway
/// approval also resolves on its bot ledger; both carry the approval id, so
/// the forwarder sends them as one event.
fn record_approval_resolved(conn: &rusqlite::Connection, approval_id: &str, outcome: &ApprovalOutcome, user_id: &str) {
    let decision = match outcome {
        ApprovalOutcome::Approved => "approved",
        ApprovalOutcome::Rejected => "rejected",
        ApprovalOutcome::Dismissed => "dismissed",
    };
    let source: Option<String> = conn
        .query_row("SELECT source FROM cowork_approvals WHERE id = ?1", rusqlite::params![approval_id], |r| r.get(0))
        .ok();
    let _ = crate::runtime_events::record_user_event(
        conn,
        user_id,
        "approval.resolved",
        None,
        &serde_json::json!({ "approvalId": approval_id, "decision": decision, "source": source }),
        Some(&format!("approval:{approval_id}:resolved")),
    );
}

fn write_approval_decision(
    conn: &rusqlite::Connection,
    approval_id: &str,
    outcome: &ApprovalOutcome,
    user_id: &str,
    only_open: bool,
) -> rusqlite::Result<usize> {
    let n = write_approval_decision_row(conn, approval_id, outcome, user_id, only_open)?;
    if n > 0 {
        record_approval_resolved(conn, approval_id, outcome, user_id);
    }
    Ok(n)
}

fn write_approval_decision_row(
    conn: &rusqlite::Connection,
    approval_id: &str,
    outcome: &ApprovalOutcome,
    user_id: &str,
    only_open: bool,
) -> rusqlite::Result<usize> {
    let stored: Option<&str> = match outcome {
        ApprovalOutcome::Approved => Some("approved"),
        ApprovalOutcome::Rejected => Some("rejected"),
        ApprovalOutcome::Dismissed => None,
    };
    let open = if only_open { " AND dismissed = 0" } else { "" };
    conn.execute(
        &format!(
            "UPDATE cowork_approvals
             SET dismissed = 1, decision = ?2, decided_at = CURRENT_TIMESTAMP
             WHERE id = ?1 AND (user_id = ?3 OR user_id IS NULL){open}"
        ),
        params![approval_id, stored, user_id],
    )
    .or_else(|e| {
        // Schema predating V144 has no decision/decided_at columns;
        // degrade to a plain dismiss so the endpoint still resolves.
        if e.to_string().contains("no such column") {
            conn.execute(
                &format!(
                    "UPDATE cowork_approvals
                     SET dismissed = 1
                     WHERE id = ?1 AND (user_id = ?2 OR user_id IS NULL){open}"
                ),
                params![approval_id, user_id],
            )
        } else {
            Err(e)
        }
    })
}

/// Autopilot (`floor_autopilot_eval::after_permission_ask`): approve one gizzi
/// permission ask once, as the person's decide path does for "Approve" with no
/// scope: claim the open row, relay `{reply: "once"}` to the runtime. Never
/// "always" or "task", never a subscription card (only a person decides those,
/// D16), never a row that isn't a live runtime ask. When the relay fails the row
/// is reopened so the card is still there for the person.
/// `Ok(true)`: approved and relayed; `Ok(false)`: nothing to do (already decided,
/// gone, or not answerable on autopilot).
pub(crate) async fn autopilot_approve_once(db: &crate::db::DbHandle, user_id: &str, approval_id: &str) -> Result<bool, String> {
    let (db2, uid, aid) = (db.clone(), user_id.to_string(), approval_id.to_string());
    let claimed = tokio::task::spawn_blocking(move || -> rusqlite::Result<Option<(String, serde_json::Value)>> {
        let conn = db2.connect()?;
        let row: Option<(String, i64)> = conn
            .query_row(
                "SELECT content, dismissed FROM cowork_approvals WHERE id = ?1 AND user_id = ?2 AND source = 'gizzi-permission'",
                params![aid, uid],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        let Some((content, dismissed)) = row else { return Ok(None) };
        if dismissed != 0 {
            return Ok(None);
        }
        let parsed: serde_json::Value = serde_json::from_str(&content).unwrap_or(serde_json::Value::Null);
        if crate::subscription_routes::is_subscription_card(&parsed) {
            return Ok(None);
        }
        let Some(request_id) = extract_gizzi_request_id(&content) else { return Ok(None) };
        // Non-subscription cards: `{reply: "once"}`, the same body the person's approve relays.
        let Ok(body) = crate::subscription_routes::permission_reply_body(&db2, &uid, &parsed, "once", None) else { return Ok(None) };
        if claim_open_approval(&conn, &aid, &ApprovalOutcome::Approved, &uid)? == 0 {
            return Ok(None);
        }
        // Plan step 11a: the autopilot is not a person, so the kernel row is withdrawn (with
        // the source on its receipt), never approved. A reopened card gets a fresh kernel row.
        crate::authority::adapters::cowork::unlink(&db2, &aid, "approved once by the Floor autopilot under the owner's rules (not a person)");
        Ok(Some((request_id, body)))
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(|e| e.to_string())?;
    let Some((request_id, body)) = claimed else { return Ok(false) };
    let sent = gizzi_client(&HeaderMap::new())
        .post(format!("{}/permission/{}/reply", gizzi_base(), request_id))
        .json(&body)
        .send()
        .await;
    let failure = match sent {
        Ok(resp) if resp.status().is_success() => return Ok(true),
        Ok(resp) => format!("agent runtime rejected the permission reply ({})", resp.status()),
        Err(e) => format!("the agent runtime could not be reached: {e}"),
    };
    let (db3, uid, aid) = (db.clone(), user_id.to_string(), approval_id.to_string());
    let _ = tokio::task::spawn_blocking(move || {
        if let Ok(conn) = db3.connect() {
            reopen_approval(&conn, &aid, &uid);
        }
    })
    .await;
    Err(failure)
}

/// Undo a claim whose follow-up (minting the human action) failed, so the
/// card is still there for the person.
fn reopen_approval(conn: &rusqlite::Connection, approval_id: &str, user_id: &str) {
    // The claim recorded `approval.resolved`; it didn't happen after all.
    let _ = conn.execute(
        "DELETE FROM runtime_user_events WHERE user_id = ?1 AND idempotency_key = ?2",
        params![user_id, format!("approval:{approval_id}:resolved")],
    );
    // A mail ask gets its `decidedBy` last. One that has it was taken back meanwhile: that stands.
    let _ = conn.execute(
        "UPDATE cowork_approvals SET dismissed = 0, decision = NULL, decided_at = NULL
         WHERE id = ?1 AND (user_id = ?2 OR user_id IS NULL)
           AND (source IS NOT 'mail-send' OR json_extract(content, '$.decidedBy') IS NULL)",
        params![approval_id, user_id],
    );
}

/// Pull the gizzi permission request id out of a cowork_approvals content
/// payload written by the agent-chat bridge (see
/// `v1_routes::gizzi_permission_approval_content`). Only `gizzi-permission`
/// rows carry it; returns None for gate rows and malformed content.
fn extract_gizzi_request_id(content: &str) -> Option<String> {
    serde_json::from_str::<serde_json::Value>(content)
        .ok()?
        .get("requestId")?
        .as_str()
        .map(str::to_string)
}

/// What an approval row asks for, as far as Subscription Fabric (D16) cares.
#[derive(Debug, PartialEq)]
enum SubscriptionApproval {
    /// Not a subscription approval.
    None,
    /// A gizzi `subscription` permission ask (a tool-belt call waiting on
    /// the person): approving it mints the human action the tool submits with.
    ToolAsk,
    /// A task an agent prepared through the subscription MCP server:
    /// approving it runs the task.
    Prepared,
}

fn subscription_approval(content: &str) -> SubscriptionApproval {
    let Ok(value) = serde_json::from_str::<serde_json::Value>(content) else {
        return SubscriptionApproval::None;
    };
    if value.get("kind").and_then(|v| v.as_str()) == Some(crate::subscription_mcp::PREPARED_KIND) {
        return SubscriptionApproval::Prepared;
    }
    if value.get("requestId").and_then(|v| v.as_str()).is_some()
        && value.pointer("/details/actionType").and_then(|v| v.as_str()) == Some("subscription")
    {
        return SubscriptionApproval::ToolAsk;
    }
    SubscriptionApproval::None
}

enum DecideOutcome {
    NotFound,
    AnswerRequired,
    /// A subscription card without the complete task it would run (an
    /// Allternit runtime older than D16 task binding): it cannot be approved.
    TaskRequired,
    /// Something other than a person's session tried to decide a
    /// subscription card. Only a person decides those (D16).
    PersonRequired(&'static str),
    /// A routed (team rule) ask that this caller may not approve.
    ApproverRequired(&'static str),
    /// A mail ask that was already answered (409 `ask_closed`), or approved without the person's
    /// proof (403 `person_required`).
    MailRefused(crate::mail_connector_bridge::Refusal),
    /// The authority kernel refused the decision (plan step 11a): `(code, fact)`. The row was
    /// reopened.
    Kernel(String, String),
    /// Decided; relay `(gizzi request id, reply body)` when it answers a
    /// live runtime ask for the first time, and whether approving it runs a
    /// prepared subscription task.
    Decided {
        relay: Option<(String, serde_json::Value)>,
        prepared: bool,
    },
}

/// Who may decide a `cowork_approvals` row, for rows the team rule gate routed
/// to an approver (`approver_user_id` set, V294).
#[derive(Debug, PartialEq)]
enum RoutedDecider {
    /// Not a routed row (or a schema before V294): today's rules apply.
    NotRouted,
    /// Allowed; read and write the row as its requester.
    As(String),
    /// The caller may see the row but not approve it.
    Refused(&'static str),
    /// Not the caller's to decide.
    NotFound,
}

/// The approver decides; an owner/admin of the requester's org may too; the
/// requester may only withdraw (reject or dismiss) their own ask, never approve
/// it. Approving also needs a person's session (`not_person` = false).
fn routed_decider(
    conn: &rusqlite::Connection,
    approval_id: &str,
    decider: &str,
    outcome: &ApprovalOutcome,
    not_person: bool,
) -> rusqlite::Result<RoutedDecider> {
    let row: Option<(Option<String>, Option<String>)> = match conn
        .query_row(
            "SELECT user_id, approver_user_id FROM cowork_approvals WHERE id = ?1",
            params![approval_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()
    {
        Ok(row) => row,
        Err(e) if e.to_string().contains("no such column") || is_no_such_table(&e) => return Ok(RoutedDecider::NotRouted),
        Err(e) => return Err(e),
    };
    let Some((requester, Some(approver))) = row else {
        return Ok(RoutedDecider::NotRouted);
    };
    let approving = matches!(outcome, ApprovalOutcome::Approved);
    let is_requester = requester.as_deref() == Some(decider);
    let allowed = if decider == approver {
        true
    } else if is_requester {
        !approving
    } else {
        let org: Option<String> = conn
            .query_row(
                "SELECT organization_id FROM users WHERE id = ?1",
                params![requester.as_deref().unwrap_or("")],
                |r| r.get::<_, Option<String>>(0),
            )
            .optional()?
            .flatten();
        match org {
            Some(org) => crate::rbac::is_org_admin(conn, &org, decider)?,
            None => false,
        }
    };
    if !allowed {
        return Ok(if is_requester {
            RoutedDecider::Refused("A rule sends this request to someone else to approve. You can withdraw it, not approve it.")
        } else {
            RoutedDecider::NotFound
        });
    }
    if approving && not_person {
        return Ok(RoutedDecider::Refused("Rule approvals are given by a person signed in to Allternit, not by an agent or API token."));
    }
    Ok(RoutedDecider::As(requester.unwrap_or_else(|| decider.to_string())))
}

async fn decide_approval(
    State(state): State<Arc<AppState>>,
    Extension(auth_user): Extension<AuthUser>,
    credential: Option<Extension<crate::enterprise_auth::CredentialContext>>,
    headers: HeaderMap,
    body: Result<Json<ApprovalDecisionBody>, axum::extract::rejection::JsonRejection>,
) -> impl IntoResponse {
    let user = match get_user(&headers) {
        Some(u) => u,
        None => return unauthorized(),
    };
    let Json(body) = match body {
        Ok(b) => b,
        Err(_) => {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({"error": "invalid request body"})),
            )
                .into_response()
        }
    };
    let raw_decision = body
        .decision
        .as_deref()
        .or(body.action.as_deref())
        .unwrap_or("");
    let outcome = match normalize_approval_decision(raw_decision) {
        Some(o) => o,
        None => {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({"error": "invalid decision"})),
            )
                .into_response()
        }
    };
    let approval_id = match body.action_id.as_deref().or(body.id.as_deref()) {
        Some(id) if !id.trim().is_empty() => id.to_string(),
        _ => {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({"error": "actionId is required"})),
            )
                .into_response()
        }
    };
    // Project actions (Projects G1, `source` = `project:*`) run only through their own
    // person-gated routes or the kernel inbox; a plain close here would skip the merge path.
    let source = state
        .db
        .connect()
        .ok()
        .and_then(|c| {
            c.query_row(
                "SELECT source FROM cowork_approvals WHERE id = ?1",
                params![approval_id],
                |r| r.get::<_, Option<String>>(0),
            )
            .optional()
            .ok()
            .flatten()
            .flatten()
        });
    if source.as_deref().is_some_and(|s| s.starts_with("project:")) {
        return (
            StatusCode::CONFLICT,
            Json(json!({"error": "decide_in_project", "message": "Approve or deny this in the project chat."})),
        )
            .into_response();
    }

    let decision_label = match outcome {
        ApprovalOutcome::Approved => "approved",
        ApprovalOutcome::Rejected => "rejected",
        ApprovalOutcome::Dismissed => "dismissed",
    };
    // Relay mapping to the gizzi permission reply endpoint: approving answers
    // the ask once; rejecting denies it. Dismissals are local-only.
    let gizzi_reply = match outcome {
        ApprovalOutcome::Approved => Some("once"),
        ApprovalOutcome::Rejected => Some("reject"),
        ApprovalOutcome::Dismissed => None,
    };
    let db = state.db.clone();
    let user_id = user.user_id;
    let id_for_response = approval_id.clone();
    let label_for_response = decision_label.to_string();
    let answer = body.answer.clone();
    let want_task = matches!(outcome, ApprovalOutcome::Approved) && body.scope.as_deref() == Some("task");
    let want_always = matches!(outcome, ApprovalOutcome::Approved) && body.scope.as_deref() == Some("always");
    // D16: the agent runtime authenticates as the owning user (in Desktop
    // its device token is the same one the person's UI sends), so the user
    // id alone can't tell a person from the agent. A subscription card is
    // decided only with a person's session proof; anything else is refused
    // before anything is minted or relayed.
    let not_person = crate::subscription_routes::person_acted(&state, &headers, &user_id).await.err();
    // A one-task grant reaches past this one ask, so only a person may give it:
    // without a person's session proof "Allow for this task" counts as once.
    let want_task = want_task && not_person.is_none();
    // Plan step 11a: only a person approves or rejects. Agent, run, API-key, MCP and service
    // credentials are refused (403); a dismiss (local-only, answers nothing) is still allowed.
    let gate = match crate::authority::adapters::gate(&state, &headers, &auth_user, credential.is_some()).await {
        // Stopping a mail never needs the proof.
        crate::authority::adapters::Gate::Refuse(why)
            if matches!(outcome, ApprovalOutcome::Rejected) && source.as_deref() == Some(crate::mail_connector_bridge::ASK_SOURCE) =>
        {
            crate::authority::adapters::Gate::Unproven(why)
        }
        gate => gate,
    };
    let by_person = gate == crate::authority::adapters::Gate::Person;
    if let (crate::authority::adapters::Gate::Refuse(why), false) = (&gate, matches!(outcome, ApprovalOutcome::Dismissed)) {
        warn!(approval_id = %id_for_response, "refused an approval decision from a machine credential");
        return (StatusCode::FORBIDDEN, Json(json!({"error": "person_required", "code": "person_required", "message": why, "detail": why}))).into_response();
    }

    let result = tokio::task::spawn_blocking(move || {
        let conn = db.connect()?;
        // Owner routing (V294, team_rules.rs): a routed ask is decided by its
        // approver or an org owner/admin, and never approved by its requester
        // (nor by an agent: approving needs a person's session). The row is
        // then read and written under its requester's id, as every other row.
        let decider = user_id.clone();
        let mail_send = conn
            .query_row("SELECT source FROM cowork_approvals WHERE id = ?1", params![approval_id], |r| r.get::<_, Option<String>>(0))
            .optional()?
            .flatten()
            .as_deref()
            == Some(crate::mail_connector_bridge::ASK_SOURCE);
        // A mail ask says `person_required` itself, below, once it is known to be this caller's.
        let (user_id, routed) = match routed_decider(&conn, &approval_id, &decider, &outcome, not_person.is_some() && !mail_send)? {
            RoutedDecider::NotRouted => (decider.clone(), false),
            RoutedDecider::As(requester) => (requester, true),
            RoutedDecider::Refused(detail) => return Ok(DecideOutcome::ApproverRequired(detail)),
            RoutedDecider::NotFound => return Ok(DecideOutcome::NotFound),
        };
        // Whatever the kernel mode is: approving a mail needs the person's proof.
        if mail_send && not_person.is_some() && matches!(outcome, ApprovalOutcome::Approved) {
            return Ok(DecideOutcome::MailRefused(crate::mail_connector_bridge::person_only()));
        }
        // Read the row before deciding: its content carries the gizzi
        // request id we must relay to, and its dismissed flag guarantees a
        // single relay per row (a re-decide must not re-answer the runtime).
        let prior: Option<(String, i64)> = conn
            .query_row(
                "SELECT content, dismissed FROM cowork_approvals
                 WHERE id = ?1 AND (user_id = ?2 OR user_id IS NULL)",
                params![approval_id, user_id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .or_else(|e| {
                // Pre-V143 schema without the dismissed column.
                if e.to_string().contains("no such column") {
                    conn.query_row(
                        "SELECT content FROM cowork_approvals
                         WHERE id = ?1 AND (user_id = ?2 OR user_id IS NULL)",
                        params![approval_id, user_id],
                        |row| Ok((row.get(0)?, 0i64)),
                    )
                } else {
                    Err(e)
                }
            })
            .optional()?;
        if let (Some(reason), Some((content, _))) = (not_person, prior.as_ref()) {
            let parsed: serde_json::Value =
                serde_json::from_str(content).unwrap_or(serde_json::Value::Null);
            if crate::subscription_routes::is_subscription_card(&parsed) {
                return Ok(DecideOutcome::PersonRequired(reason));
            }
        }
        let Some((content, dismissed)) = prior.as_ref() else {
            return Ok(DecideOutcome::NotFound);
        };
        let parsed: serde_json::Value = serde_json::from_str(content).unwrap_or(serde_json::Value::Null);
        // An answered mail ask stays answered: a send may already depend on it.
        let decide_mail_again = || {
            let decision = match outcome {
                ApprovalOutcome::Approved => "approved",
                ApprovalOutcome::Rejected => "rejected",
                ApprovalOutcome::Dismissed => "closed",
            };
            crate::mail_connector_bridge::decide_again(&conn, &approval_id, &decider, decision).map(|decided| match decided {
                Ok(()) => DecideOutcome::Decided { relay: None, prepared: false },
                Err(refusal) => DecideOutcome::MailRefused(refusal),
            })
        };
        if *dismissed != 0 && mail_send {
            return decide_mail_again();
        }
        if *dismissed != 0 {
            // A re-decide of a closed row only updates the record: the
            // runtime was answered (and any task run) by the first decision.
            let updated = apply_approval_decision(&conn, &approval_id, &outcome, &user_id)?;
            if updated == 0 {
                return Ok(DecideOutcome::NotFound);
            }
            if routed {
                // The new decision is this person's.
                conn.execute(
                    "UPDATE cowork_approvals SET content = json_set(content, '$.decidedBy', ?2) WHERE id = ?1",
                    params![approval_id, decider],
                )?;
            }
            return Ok(DecideOutcome::Decided { relay: None, prepared: false });
        }
        let request_id = extract_gizzi_request_id(content);
        // A provider question approved without an answer stays open.
        if let (Some(reply), Some(_)) = (gizzi_reply, request_id.as_ref()) {
            if crate::subscription_routes::card_needs_answer(&parsed, reply, answer.as_deref()) {
                return Ok(DecideOutcome::AnswerRequired);
            }
        }
        // Claim the row first, atomically: of two concurrent decisions (a
        // double click, two devices) only the one that closes it relays,
        // mints a human action or runs a prepared task.
        if claim_open_approval(&conn, &approval_id, &outcome, &user_id)? == 0 {
            // Someone answered in between.
            return if mail_send { decide_mail_again() } else { Ok(DecideOutcome::Decided { relay: None, prepared: false }) };
        }
        // The authority kernel (plan step 11a): a person's approve/reject resolves the linked
        // `approval_requests` row (one receipt) before anything is relayed, minted or run; a
        // dismiss withdraws it. A kernel refusal reopens the row.
        if matches!(outcome, ApprovalOutcome::Dismissed) {
            crate::authority::adapters::cowork::unlink(&db, &approval_id, "dismissed in the app without an answer");
        } else {
            let kernel_owner = crate::authority::adapters::cowork::kernel_owner(&conn, &approval_id).unwrap_or_else(|| user_id.clone());
            let linked = crate::authority::adapters::cowork::request_id(&db, &approval_id);
            let (mk_db, mk_id) = (db.clone(), approval_id.clone());
            let decided = crate::authority::adapters::resolve(
                &db,
                &gate,
                linked,
                &kernel_owner,
                matches!(outcome, ApprovalOutcome::Approved),
                Some(format!("decided by {decider}")),
                move || crate::authority::adapters::cowork::link_existing(&mk_db, &mk_id),
            );
            if let Err(e) = decided {
                reopen_approval(&conn, &approval_id, &user_id);
                return Ok(DecideOutcome::Kernel(crate::authority::adapters::code_str(&e), e.message));
            }
        }
        if routed {
            // Who decided a routed ask, for the record (the gate trusts the route above).
            let _ = conn.execute(
                "UPDATE cowork_approvals SET content = json_set(content, '$.decidedBy', ?2) WHERE id = ?1",
                params![approval_id, decider],
            );
        }
        // What to relay to the runtime: an approved subscription card mints
        // its human action here, where the person approved it (D16).
        // "Allow for this task" only where the card offered it (a grantable class).
        let gizzi_reply = match gizzi_reply {
            Some("once") if want_task && parsed.get("grantKey").and_then(|v| v.as_str()).is_some() => Some("task"),
            // "Always allow" on a card that offers remembered patterns (gizzi keeps
            // never-remembered classes as once itself).
            Some("once")
                if want_always
                    && !crate::subscription_routes::is_subscription_card(&parsed)
                    && parsed.get("always").and_then(|v| v.as_array()).is_some_and(|a| !a.is_empty()) =>
            {
                Some("always")
            }
            other => other,
        };
        let relay = match (gizzi_reply, request_id) {
            (Some(reply), Some(request_id)) => {
                match crate::subscription_routes::permission_reply_body(&db, &user_id, &parsed, reply, answer.as_deref()) {
                    Ok(body) => Some((request_id, body)),
                    Err(Ok(crate::subscription_routes::CardReplyRefusal::AnswerRequired)) => {
                        reopen_approval(&conn, &approval_id, &user_id);
                        return Ok(DecideOutcome::AnswerRequired);
                    }
                    Err(Ok(crate::subscription_routes::CardReplyRefusal::TaskRequired)) => {
                        reopen_approval(&conn, &approval_id, &user_id);
                        return Ok(DecideOutcome::TaskRequired);
                    }
                    Err(Err(e)) => {
                        reopen_approval(&conn, &approval_id, &user_id);
                        return Err(e);
                    }
                }
            }
            _ => None,
        };
        // D16: approving a task an agent prepared through the subscription
        // MCP server is the human act that runs it (once, first decision).
        let prepared = gizzi_reply == Some("once") && subscription_approval(content) == SubscriptionApproval::Prepared;
        Ok::<_, rusqlite::Error>(DecideOutcome::Decided { relay, prepared })
    })
    .await;

    match result {
        Ok(Ok(DecideOutcome::NotFound)) => (
            StatusCode::NOT_FOUND,
            Json(json!({"error": "approval not found", "code": "approval_not_found"})),
        )
            .into_response(),
        Ok(Ok(DecideOutcome::PersonRequired(reason))) => {
            warn!(approval_id = %id_for_response, reason, "refused a subscription card decision without a person's session");
            (
                StatusCode::FORBIDDEN,
                Json(json!({"error": "person_required", "detail": "Subscription cards are decided by a person signed in to Allternit, not by an agent or API token."})),
            )
                .into_response()
        }
        Ok(Ok(DecideOutcome::ApproverRequired(detail))) => {
            warn!(approval_id = %id_for_response, "refused a routed approval decision by someone other than its approver");
            (
                StatusCode::FORBIDDEN,
                Json(json!({"error": "approver_required", "code": "approver_required", "message": detail, "detail": detail})),
            )
                .into_response()
        }
        Ok(Ok(DecideOutcome::MailRefused(refusal))) => (refusal.status, Json(refusal.to_json())).into_response(),
        Ok(Ok(DecideOutcome::Kernel(code, fact))) => {
            warn!(approval_id = %id_for_response, code = %code, "the authority kernel refused an approval decision");
            let status = if code == "forbidden_caller" { StatusCode::FORBIDDEN } else { StatusCode::CONFLICT };
            (status, Json(json!({"error": code, "code": code, "message": fact, "detail": fact}))).into_response()
        }
        Ok(Ok(DecideOutcome::TaskRequired)) => (
            StatusCode::CONFLICT,
            Json(json!({"error": "task_required", "detail": "This request came from an older version of Allternit and can't be sent. Reject it, update Allternit, then ask again."})),
        )
            .into_response(),
        Ok(Ok(DecideOutcome::AnswerRequired)) => (
            StatusCode::BAD_REQUEST,
            Json(json!({"error": "answer_required", "detail": "Type an answer to send to the provider, or reject the card."})),
        )
            .into_response(),
        Ok(Ok(DecideOutcome::Decided { relay, prepared })) => {
            // An Island bar job waiting on this routed ask resumes (approved) or
            // fails (rejected, withdrawn, too late). No-op for any other row.
            crate::bar_routes::on_routed_decision(&state, &id_for_response);
            // Relay to the gizzi runtime when this decision answers one of
            // its permission asks. A 4xx means the ask is unanswerable
            // (unknown/expired request id) — surface that to the caller; a
            // transient transport failure only warns so a briefly unreachable
            // runtime never blocks the local decision.
            let task_reply = relay.as_ref().is_some_and(|(_, b)| b.get("reply").and_then(|v| v.as_str()) == Some("task"));
            // `None`: nothing to relay; `Some(Ok)`: gizzi took it; `Some(Err)`: it never got there.
            let mut relayed: Option<Result<(), String>> = None;
            if let Some((request_id, reply_body)) = relay {
                if by_person {
                    approve_login_behind_card(&state, &auth_user.user_id, &id_for_response, &reply_body).await;
                }
                let gizzi = gizzi_base();
                let client = gizzi_client(&headers);
                match client
                    .post(format!("{}/permission/{}/reply", gizzi, request_id))
                    .json(&reply_body)
                    .send()
                    .await
                {
                    Ok(resp) if resp.status().is_success() => relayed = Some(Ok(())),
                    Ok(resp) => {
                        let status = resp.status();
                        warn!(
                            status = %status,
                            request_id = %request_id,
                            "gizzi rejected permission reply relay"
                        );
                        return (
                            StatusCode::BAD_GATEWAY,
                            Json(json!({
                                "error": format!(
                                    "agent runtime rejected the permission reply ({})",
                                    status
                                ),
                                // The decision is recorded; only the hand-off to the session failed.
                                "decided": true,
                                "id": id_for_response,
                                "decision": label_for_response,
                                "relayed": false,
                            })),
                        )
                            .into_response();
                    }
                    Err(e) => {
                        warn!(
                            error = %e,
                            request_id = %request_id,
                            "failed to relay permission reply to gizzi"
                        );
                        relayed = Some(Err(format!("the agent runtime could not be reached: {e}")));
                    }
                }
            }
            let mut body = json!({
                "ok": true,
                "id": id_for_response,
                "decision": label_for_response,
            });
            // A relay that never reached the session is reported, not swallowed:
            // the decision stands, and the surface can say the session didn't get it.
            match relayed {
                Some(Ok(())) => body["relayed"] = json!(true),
                Some(Err(e)) => {
                    body["relayed"] = json!(false);
                    body["relayError"] = json!(e);
                }
                None => {}
            }
            // One-task grant: the bot thread this ask came from now allows this class.
            if task_reply {
                let db = state.db.clone();
                let owner = auth_user.user_id.clone();
                let approval = id_for_response.clone();
                let grant = tokio::task::spawn_blocking(move || {
                    let conn = db.connect().ok()?;
                    let content: String = conn
                        .query_row("SELECT content FROM cowork_approvals WHERE id = ?1", params![approval], |r| r.get(0))
                        .ok()?;
                    drop(conn);
                    let parsed: serde_json::Value = serde_json::from_str(&content).ok()?;
                    let key = parsed.get("grantKey").and_then(|v| v.as_str())?.to_string();
                    let session = parsed.get("sessionId").and_then(|v| v.as_str()).unwrap_or("");
                    let (thread, bot) = crate::task_grants::thread_for_session(&db, &owner, session)?;
                    crate::task_grants::create(&db, &owner, &bot, &thread, &[key], "card", &approval).ok()
                })
                .await
                .ok()
                .flatten();
                body["scope"] = json!("task");
                if let Some(g) = grant {
                    body["grant"] = g.to_json();
                }
            }
            if prepared {
                body["execution"] =
                    crate::subscription_mcp::execute_prepared(&state, &auth_user, &id_for_response).await;
            }
            Json(body).into_response()
        }
        Ok(Err(e)) => {
            warn!("DB error deciding approval: {}", e);
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({"error": "internal error"})),
            )
                .into_response()
        }
        Err(e) => {
            warn!("DB task panicked: {}", e);
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({"error": "internal error"})),
            )
                .into_response()
        }
    }
}

/// A person said yes to a card that asks to fill in a login: approve the login ask behind it before
/// the bot is told, so it can fill at once. Any other card has no `loginApprovalId`.
async fn approve_login_behind_card(state: &Arc<AppState>, owner: &str, card_id: &str, reply: &serde_json::Value) {
    let Some(reply) = reply.get("reply").and_then(|v| v.as_str()).filter(|r| *r != "reject") else { return };
    let content = state.db.connect().and_then(|c| c.query_row("SELECT content FROM cowork_approvals WHERE id = ?1", params![card_id], |r| r.get::<_, String>(0)));
    let card: serde_json::Value = content.ok().and_then(|c| serde_json::from_str(&c).ok()).unwrap_or_default();
    if let (Some(login), Some(pattern)) = (card["loginApprovalId"].as_str(), card["patterns"][0].as_str()) {
        crate::aci_routes::approve_login_behind_prompt(state, owner, login, pattern, reply == "task").await;
    }
}

/// The Needs-you inbox's approve/deny for a `gizzi-permission` row
/// (`inbox_needs`, kind `gizzi_permission`). It runs the same decision as the
/// ApprovalGate card (`POST /cowork/approvals/decide`), so the row closes once
/// and gizzi gets the same reply. The caller's headers pass through, so the
/// person-proof checks are unchanged.
pub(crate) async fn decide_from_inbox(
    state: &Arc<AppState>,
    user: &AuthUser,
    credential: Option<Extension<crate::enterprise_auth::CredentialContext>>,
    headers: &HeaderMap,
    approval_id: &str,
    approve: bool,
) -> Result<serde_json::Value, axum::response::Response> {
    let mut headers = headers.clone();
    if get_user(&headers).is_none() {
        // auth_middleware sets this header; the extension is the same identity.
        if let Ok(v) = axum::http::HeaderValue::from_str(&user.user_id) {
            headers.insert("x-allternit-user-id", v);
        }
    }
    let body = ApprovalDecisionBody {
        action_id: Some(approval_id.to_string()),
        id: None,
        decision: Some(if approve { "approve" } else { "deny" }.to_string()),
        action: None,
        answer: None,
        scope: None,
    };
    let resp = decide_approval(State(state.clone()), Extension(user.clone()), credential, headers, Ok(Json(body))).await.into_response();
    let status = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), 1 << 20).await.unwrap_or_default();
    let v: serde_json::Value = serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null);
    if status.is_success() {
        Ok(v)
    } else {
        Err((status, Json(v)).into_response())
    }
}

/// The kernel inbox resolved a card (`authority::adapters::cowork::write_back`): decide it like
/// the card's approve/reject (claim, relay `once` / `reject` to gizzi, the routed-ask hook).
/// Never calls the kernel, so a kernel decision cannot loop back. `actor` is the person who
/// resolved it in the kernel (the card's kernel owner: the approver of a routed ask).
///
/// Cards that need more than a yes or no stay open for the card to finish (the kernel already
/// holds the decision, so the card's later answer adds no second receipt): a provider question
/// that needs an answer, a card from a runtime older than D16 task binding, and an approved
/// prepared subscription task (it runs from the signed-in app).
pub(crate) async fn decide_from_kernel(state: &Arc<AppState>, approval_id: &str, approve: bool, actor: &str) -> Result<(), String> {
    let (db, aid, decider) = (state.db.clone(), approval_id.to_string(), actor.to_string());
    let claimed = tokio::task::spawn_blocking(move || -> rusqlite::Result<Option<Option<(String, serde_json::Value)>>> {
        let conn = db.connect()?;
        let outcome = if approve { ApprovalOutcome::Approved } else { ApprovalOutcome::Rejected };
        let (user_id, routed) = match routed_decider(&conn, &aid, &decider, &outcome, false)? {
            RoutedDecider::NotRouted => (decider.clone(), false),
            RoutedDecider::As(requester) => (requester, true),
            RoutedDecider::Refused(_) | RoutedDecider::NotFound => return Ok(None),
        };
        let row: Option<(String, i64)> = conn
            .query_row(
                "SELECT content, dismissed FROM cowork_approvals WHERE id = ?1 AND (user_id = ?2 OR user_id IS NULL)",
                params![aid, user_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        let Some((content, dismissed)) = row else { return Ok(None) };
        if dismissed != 0 {
            return Ok(None);
        }
        if approve && subscription_approval(&content) == SubscriptionApproval::Prepared {
            return Ok(None);
        }
        let parsed: serde_json::Value = serde_json::from_str(&content).unwrap_or(serde_json::Value::Null);
        let relay = match extract_gizzi_request_id(&content) {
            Some(request_id) => {
                match crate::subscription_routes::permission_reply_body(&db, &user_id, &parsed, if approve { "once" } else { "reject" }, None) {
                    Ok(body) => Some((request_id, body)),
                    Err(_) => return Ok(None),
                }
            }
            None => None,
        };
        if claim_open_approval(&conn, &aid, &outcome, &user_id)? == 0 {
            return Ok(None);
        }
        if routed {
            let _ = conn.execute(
                "UPDATE cowork_approvals SET content = json_set(content, '$.decidedBy', ?2) WHERE id = ?1",
                params![aid, decider],
            );
        }
        Ok(Some(relay))
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(|e| e.to_string())?;
    let Some(relay) = claimed else { return Ok(()) };
    crate::bar_routes::on_routed_decision(state, approval_id);
    if let Some((request_id, body)) = relay {
        approve_login_behind_card(state, actor, approval_id, &body).await;
        let sent = gizzi_client(&HeaderMap::new())
            .post(format!("{}/permission/{}/reply", gizzi_base(), request_id))
            .json(&body)
            .send()
            .await;
        match sent {
            Ok(resp) if resp.status().is_success() => {}
            Ok(resp) => return Err(format!("agent runtime rejected the permission reply ({})", resp.status())),
            Err(e) => return Err(format!("the agent runtime could not be reached: {e}")),
        }
    }
    Ok(())
}


async fn list_suggestions(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    _headers: HeaderMap,
    Query(q): Query<ListQuery>,
) -> impl IntoResponse {
    let db = state.db.clone();
    let user_id = user.user_id;
    let (limit, offset) = clamp_list_window(&q);

    let rows = tokio::task::spawn_blocking(move || {
        let conn = db.connect()?;
        let mut stmt = conn.prepare(
            "SELECT id, user_id, content, source, dismissed, created_at
             FROM cowork_suggestions
             WHERE (user_id = ?1 OR user_id IS NULL) AND dismissed = 0
             ORDER BY created_at DESC
             LIMIT ?2 OFFSET ?3",
        )?;
        let rows = stmt
            .query_map(params![user_id, limit, offset], |row| {
                Ok(SuggestionRow {
                    id: row.get(0)?,
                    user_id: row.get(1)?,
                    content: row.get(2)?,
                    source: row.get(3)?,
                    dismissed: row.get(4)?,
                    created_at: row.get(5)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok::<_, rusqlite::Error>(rows)
    })
    .await;

    match rows {
        Ok(Ok(suggestions)) => Json(json!({ "suggestions": suggestions })).into_response(),
        Ok(Err(e)) if is_no_such_table(&e) => {
            Json(json!({ "suggestions": Vec::<SuggestionRow>::new() })).into_response()
        }
        Ok(Err(e)) => {
            warn!("DB error listing suggestions: {}", e);
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({"error": "internal error"})),
            )
                .into_response()
        }
        Err(e) => {
            warn!("DB task panicked: {}", e);
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({"error": "internal error"})),
            )
                .into_response()
        }
    }
}

#[derive(Deserialize)]
struct CreateSuggestionBody {
    content: String,
    source: Option<String>,
    // NOTE: a client-supplied user_id used to be accepted here and allowed
    // forging the owning user. It was removed; the owner always comes from
    // the authenticated AuthUser extension.
}

async fn create_suggestion(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    _headers: HeaderMap,
    Json(body): Json<CreateSuggestionBody>,
) -> impl IntoResponse {
    let db = state.db.clone();
    let id = uuid::Uuid::new_v4().to_string();
    let id2 = id.clone();
    let user_id = user.user_id;

    let result = tokio::task::spawn_blocking(move || {
        let conn = db.connect()?;
        conn.execute(
            "INSERT INTO cowork_suggestions (id, user_id, content, source, dismissed)
             VALUES (?1, ?2, ?3, ?4, 0)",
            params![
                id2,
                user_id,
                body.content,
                body.source.unwrap_or_else(|| "system".to_string())
            ],
        )?;
        Ok::<_, rusqlite::Error>(())
    })
    .await;

    match result {
        Ok(Ok(())) => (StatusCode::CREATED, Json(json!({ "id": id }))).into_response(),
        Ok(Err(e)) => {
            warn!("DB error creating suggestion: {}", e);
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({"error": "internal error"})),
            )
                .into_response()
        }
        Err(e) => {
            warn!("DB task panicked: {}", e);
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({"error": "internal error"})),
            )
                .into_response()
        }
    }
}

// ─── Execution ────────────────────────────────────────────────────────────────

#[derive(Deserialize)]
struct TeamExecuteBody {
    command: Option<String>,
    agent_id: Option<String>,
    prompt: Option<String>,
}

async fn team_execute(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    _headers: HeaderMap,
    Json(body): Json<TeamExecuteBody>,
) -> impl IntoResponse {
    // A:// §5: this endpoint now submits a canonical IntentEnvelope instead
    // of the dead-end cowork_executions insert (the table was written and
    // never read). The intent resolves to a real queued run.
    let intent_id = format!("intent_{}", uuid::Uuid::new_v4());
    let db = state.db.clone();
    let user_id = user.user_id;
    let description = body
        .prompt
        .clone()
        .or_else(|| body.command.clone())
        .unwrap_or_else(|| "team execution".to_string());
    let envelope = allternit_cowork_runtime::IntentEnvelope {
        version: "a/0.1".to_string(),
        intent_id: intent_id.clone(),
        workspace: "a://workspace/default".to_string(),
        initiator: user_id.clone(),
        delegator: None,
        target: body.agent_id.clone(),
        action: allternit_cowork_runtime::IntentAction {
            action_type: "team_execute".to_string(),
            description,
            payload: Some(json!({
                "command": body.command,
                "prompt": body.prompt,
            })),
        },
        permissions: vec![],
        compute: None,
        model: None,
        approval: None,
        return_channel: None,
        causation_chain: body
            .agent_id
            .clone()
            .map(|a| vec![user_id.clone(), a])
            .unwrap_or_default(),
    };

    let result = tokio::task::spawn_blocking(move || {
        let mut conn = db.connect()?;
        allternit_cowork_runtime::sqlite_store::submit_intent_for_user(
            &mut conn,
            &envelope,
            Some(user_id.as_str()),
        )
        .map_err(|e| rusqlite::Error::ToSqlConversionFailure(Box::new(e)))
    })
    .await;

    match result {
        Ok(Ok(submission)) => (
            StatusCode::OK,
            Json(json!({
                "intent_id": submission.intent_id,
                "run_id": submission.run_id,
                "created": submission.created,
                "status": "queued",
            })),
        )
            .into_response(),
        Ok(Err(e)) => {
            warn!("DB error creating team execution: {}", e);
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({"error": "internal error"})),
            )
                .into_response()
        }
        Err(e) => {
            warn!("DB task panicked: {}", e);
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({"error": "internal error"})),
            )
                .into_response()
        }
    }
}

#[derive(Deserialize)]
struct RunAgentBody {
    agent_id: Option<String>,
    role: Option<String>,
    prompt: Option<String>,
    spec: Option<serde_json::Value>,
}

async fn run_agent(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    _headers: HeaderMap,
    Json(body): Json<RunAgentBody>,
) -> impl IntoResponse {
    // A:// §5: canonical intent submission replaces the dead-end
    // cowork_executions insert.
    let intent_id = format!("intent_{}", uuid::Uuid::new_v4());
    let db = state.db.clone();
    let user_id = user.user_id;
    let agent_id = body.agent_id.or_else(|| {
        body.spec
            .as_ref()
            .and_then(|s| s.get("id").and_then(|v| v.as_str()).map(|s| s.to_string()))
    });
    let prompt = body.prompt.or_else(|| {
        body.spec.as_ref().and_then(|s| {
            s.get("prompt")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string())
        })
    });
    let command = body.role.or_else(|| {
        body.spec.as_ref().and_then(|s| {
            s.get("role")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string())
        })
    });
    let description = prompt.clone().or_else(|| command.clone()).unwrap_or_else(|| "agent run".to_string());
    let envelope = allternit_cowork_runtime::IntentEnvelope {
        version: "a/0.1".to_string(),
        intent_id: intent_id.clone(),
        workspace: "a://workspace/default".to_string(),
        initiator: user_id.clone(),
        delegator: None,
        target: agent_id.clone(),
        action: allternit_cowork_runtime::IntentAction {
            action_type: "agent_run".to_string(),
            description,
            payload: Some(json!({ "command": command, "prompt": prompt })),
        },
        permissions: vec![],
        compute: None,
        model: None,
        approval: None,
        return_channel: None,
        causation_chain: agent_id
            .clone()
            .map(|a| vec![user_id.clone(), a])
            .unwrap_or_default(),
    };

    let result = tokio::task::spawn_blocking(move || {
        let mut conn = db.connect()?;
        allternit_cowork_runtime::sqlite_store::submit_intent_for_user(
            &mut conn,
            &envelope,
            Some(user_id.as_str()),
        )
        .map_err(|e| rusqlite::Error::ToSqlConversionFailure(Box::new(e)))
    })
    .await;

    match result {
        Ok(Ok(submission)) => (
            StatusCode::OK,
            Json(json!({
                "intent_id": submission.intent_id,
                "run_id": submission.run_id,
                "created": submission.created,
                "status": "queued",
            })),
        )
            .into_response(),
        Ok(Err(e)) => {
            warn!("DB error creating agent execution: {}", e);
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({"error": "internal error"})),
            )
                .into_response()
        }
        Err(e) => {
            warn!("DB task panicked: {}", e);
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({"error": "internal error"})),
            )
                .into_response()
        }
    }
}

async fn cowork_status() -> impl IntoResponse {
    Json(json!({
        "status": "ok",
        "service": "cowork",
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deleting_a_registered_workspace_leaves_an_empty_row_that_keeps_its_key() {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE cowork_projects (id TEXT PRIMARY KEY, user_id TEXT NOT NULL, title TEXT, description TEXT, instructions TEXT, metadata TEXT, updated_at TEXT);
             CREATE TABLE bot_threads (id TEXT PRIMARY KEY, user_id TEXT NOT NULL, project_id TEXT);
             CREATE TABLE project_bots (project_id TEXT NOT NULL, bot_id TEXT NOT NULL);
             CREATE TABLE project_messages (id TEXT PRIMARY KEY, project_id TEXT NOT NULL, user_id TEXT NOT NULL);
             CREATE TABLE agents (id TEXT PRIMARY KEY, user_id TEXT, type TEXT, parent_agent_id TEXT);
             INSERT INTO cowork_projects (id, user_id, title, metadata) VALUES ('w1','u1','Site','{\"workspace\":{\"key\":\"code-a\",\"directory\":\"/secret\"}}');",
        )
        .unwrap();
        assert!(delete_project_rows(&conn, "w1", "u1").unwrap());
        let (title, key, deleted, directory): (String, String, i64, Option<String>) = conn
            .query_row(
                "SELECT title, json_extract(metadata, '$.workspace.key'), json_extract(metadata, '$.workspaceDeleted'), json_extract(metadata, '$.workspace.directory') FROM cowork_projects WHERE id = 'w1'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .unwrap();
        assert_eq!((title.as_str(), key.as_str(), deleted, directory), ("", "code-a", 1, None));
    }

    #[test]
    fn deleting_a_project_detaches_its_threads_and_drops_its_team_and_chat() {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE cowork_projects (id TEXT PRIMARY KEY, user_id TEXT NOT NULL, title TEXT, description TEXT, instructions TEXT, metadata TEXT, updated_at TEXT);
             CREATE TABLE bot_threads (id TEXT PRIMARY KEY, user_id TEXT NOT NULL, project_id TEXT);
             CREATE TABLE project_bots (project_id TEXT NOT NULL, bot_id TEXT NOT NULL);
             CREATE TABLE project_messages (id TEXT PRIMARY KEY, project_id TEXT NOT NULL, user_id TEXT NOT NULL);
             CREATE TABLE agents (id TEXT PRIMARY KEY, user_id TEXT, type TEXT, parent_agent_id TEXT);
             CREATE TABLE trash_items (kind TEXT NOT NULL, item_id TEXT NOT NULL, PRIMARY KEY (kind, item_id));
             INSERT INTO agents VALUES ('w1','u1','project-subagent','project-worker-p1'), ('w2','u1','project-subagent','project-worker-p2');
             INSERT INTO cowork_projects (id, user_id) VALUES ('p1','u1'), ('p2','u1');
             INSERT INTO bot_threads VALUES ('t1','u1','p1'), ('t2','u1','p2');
             INSERT INTO project_bots VALUES ('p1','b1'), ('p2','b1');
             INSERT INTO project_messages VALUES ('m1','p1','u1'), ('m2','p2','u1');",
        )
        .unwrap();
        assert!(!delete_project_rows(&conn, "p1", "u2").unwrap(), "not your project");
        assert!(delete_project_rows(&conn, "p1", "u1").unwrap());
        let one = |sql: &str| conn.query_row(sql, [], |r| r.get::<_, i64>(0)).unwrap();
        assert_eq!(one("SELECT COUNT(*) FROM cowork_projects"), 1);
        assert_eq!(one("SELECT COUNT(*) FROM bot_threads WHERE id='t1' AND project_id IS NULL"), 1, "thread kept, detached");
        assert_eq!(one("SELECT COUNT(*) FROM bot_threads WHERE project_id='p2'"), 1, "other project untouched");
        assert_eq!(one("SELECT COUNT(*) FROM project_bots"), 1);
        assert_eq!(one("SELECT COUNT(*) FROM project_messages"), 1);
        assert_eq!(one("SELECT COUNT(*) FROM agents WHERE id = 'w2'"), 1, "only the deleted project's workers go");
        assert_eq!(one("SELECT COUNT(*) FROM agents"), 1);
    }

    fn normalize(s: &str) -> Option<ApprovalOutcome> {
        normalize_approval_decision(s)
    }

    #[test]
    fn bot_memory_principal_uses_the_bots_principal_or_a_stable_local_id() {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        conn.execute_batch("CREATE TABLE agents (id TEXT PRIMARY KEY, user_id TEXT NOT NULL, principal_id TEXT);
            INSERT INTO agents VALUES ('b1', 'u1', 'a://workspace/ws/bot/b1'), ('b2', 'u1', NULL);").unwrap();
        assert_eq!(bot_memory_principal(&conn, "u1", "b1").unwrap().as_deref(), Some("a://workspace/ws/bot/b1"));
        assert_eq!(bot_memory_principal(&conn, "u1", "b2").unwrap().as_deref(), Some("a://local/bot/b2"));
        assert_eq!(bot_memory_principal(&conn, "u2", "b1").unwrap(), None, "not your bot");
        assert_eq!(
            bot_memory_principal(&conn, "u1", "local-agent-9").unwrap().as_deref(),
            Some("a://local/bot/local-agent-9"),
            "device-only bots still get their own memory"
        );
    }

    #[test]
    fn normalize_approval_decision_frontend_values() {
        assert!(matches!(normalize("approved"), Some(ApprovalOutcome::Approved)));
        assert!(matches!(normalize("rejected"), Some(ApprovalOutcome::Rejected)));
    }

    #[test]
    fn normalize_approval_decision_aliases_and_case() {
        assert!(matches!(normalize("Approve"), Some(ApprovalOutcome::Approved)));
        assert!(matches!(normalize(" deny "), Some(ApprovalOutcome::Rejected)));
        assert!(matches!(normalize("dismiss"), Some(ApprovalOutcome::Dismissed)));
    }

    #[test]
    fn normalize_approval_decision_approved_aliases() {
        for alias in ["approve", "allow", "grant", "APPROVED", " Allow "] {
            assert!(
                matches!(normalize(alias), Some(ApprovalOutcome::Approved)),
                "expected {alias:?} to normalize to Approved"
            );
        }
    }

    #[test]
    fn normalize_approval_decision_rejected_aliases() {
        for alias in ["reject", "deny", "denied", "REJECTED", " Deny "] {
            assert!(
                matches!(normalize(alias), Some(ApprovalOutcome::Rejected)),
                "expected {alias:?} to normalize to Rejected"
            );
        }
    }

    #[test]
    fn normalize_approval_decision_dismissed_aliases() {
        for alias in ["dismissed", "DISMISS"] {
            assert!(
                matches!(normalize(alias), Some(ApprovalOutcome::Dismissed)),
                "expected {alias:?} to normalize to Dismissed"
            );
        }
    }

    #[test]
    fn normalize_approval_decision_rejects_unknown() {
        assert!(normalize("").is_none());
        assert!(normalize("maybe").is_none());
        assert!(normalize("approved!").is_none());
    }

    // ── Scratch-DB tests over the cowork_approvals table ─────────────────────
    //
    // V143 DDL + the V144 decision columns, matching the production schema a
    // migrated node ends up with.

    const APPROVALS_DDL_V144: &str = "
        CREATE TABLE cowork_approvals (
            id         TEXT PRIMARY KEY,
            user_id    TEXT,
            content    TEXT NOT NULL,
            source     TEXT NOT NULL DEFAULT 'system',
            dismissed  INTEGER NOT NULL DEFAULT 0,
            created_at DATETIME DEFAULT CURRENT_TIMESTAMP,
            decision   TEXT,
            decided_at DATETIME
        );
    ";

    fn scratch_approvals_db() -> rusqlite::Connection {
        let conn = rusqlite::Connection::open_in_memory().expect("in-memory db");
        conn.execute_batch(APPROVALS_DDL_V144).expect("ddl");
        conn
    }

    fn insert_approval(conn: &rusqlite::Connection, id: &str, user_id: Option<&str>, content: &str) {
        conn.execute(
            "INSERT INTO cowork_approvals (id, user_id, content) VALUES (?1, ?2, ?3)",
            params![id, user_id, content],
        )
        .expect("insert");
    }

    /// Mirror of list_approvals' row mapping, fed by prepare_approvals_list_stmt.
    fn list_pending_ids(
        conn: &rusqlite::Connection,
        user_id: &str,
    ) -> Vec<(String, Option<String>)> {
        let mut stmt = prepare_approvals_list_stmt(conn).expect("prepare");
        stmt.query_map(params![user_id, 100, 0], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, Option<String>>(1)?))
        })
        .expect("query")
        .collect::<Result<Vec<_>, _>>()
        .expect("rows")
    }

    #[test]
    fn list_approvals_excludes_decided_rows_from_pending() {
        let conn = scratch_approvals_db();
        insert_approval(&conn, "a-pending", Some("user-a"), "still pending");
        insert_approval(&conn, "a-decided", Some("user-a"), "decided");
        apply_approval_decision(&conn, "a-decided", &ApprovalOutcome::Approved, "user-a")
            .expect("decide");

        let ids = list_pending_ids(&conn, "user-a");
        assert_eq!(ids.len(), 1, "decided rows must leave the pending set");
        assert_eq!(ids[0].0, "a-pending");
    }

    #[test]
    fn list_approvals_scopes_to_user_and_null_rows() {
        let conn = scratch_approvals_db();
        insert_approval(&conn, "own", Some("user-a"), "own");
        insert_approval(&conn, "global", None, "global");
        insert_approval(&conn, "other", Some("user-b"), "other user");

        let ids = list_pending_ids(&conn, "user-a");
        let keys: Vec<String> = ids.iter().map(|(id, _)| id.clone()).collect();
        assert!(keys.contains(&"own".to_string()));
        assert!(keys.contains(&"global".to_string()));
        assert!(!keys.contains(&"other".to_string()));
    }

    #[test]
    fn list_approvals_falls_back_when_dismissed_column_missing() {
        // Pre-V143 schema: no dismissed column. The statement builder must
        // degrade to the unfiltered select instead of erroring.
        let conn = rusqlite::Connection::open_in_memory().expect("in-memory db");
        conn.execute_batch(
            "CREATE TABLE cowork_approvals (
                id         TEXT PRIMARY KEY,
                user_id    TEXT,
                content    TEXT NOT NULL,
                source     TEXT NOT NULL DEFAULT 'system',
                created_at DATETIME DEFAULT CURRENT_TIMESTAMP
            );",
        )
        .expect("ddl");
        insert_approval(&conn, "legacy-1", Some("user-a"), "legacy");
        insert_approval(&conn, "legacy-2", Some("user-a"), "legacy");

        let ids = list_pending_ids(&conn, "user-a");
        assert_eq!(ids.len(), 2, "fallback select must still return rows");
    }

    #[test]
    fn list_approvals_missing_table_errors_for_caller_fallback() {
        let conn = rusqlite::Connection::open_in_memory().expect("in-memory db");
        let err = prepare_approvals_list_stmt(&conn).unwrap_err();
        assert!(is_no_such_table(&err));
    }

    /// D16 bypass regression: gizzi's ALLTERNIT_API_TOKEN is a runtime-device
    /// token that authenticates as the owning user (in Desktop, the same token
    /// the person's UI sends), so an agent's bash tool could POST
    /// /cowork/approvals and approve its own subscription card, minting
    /// `approval.confirm`. Without a person's session proof the decision is
    /// refused (row untouched, nothing minted); with it the card is decided,
    /// and ordinary cards are unaffected.
    #[tokio::test]
    async fn only_a_person_decides_subscription_cards() {
        use axum::body::Body;
        use axum::http::Request;
        use tower::ServiceExt;

        const USER: &str = "user-1";
        let temp = tempfile::tempdir().unwrap();
        let state = crate::test_helpers::app_state(temp.path()).await;
        let card = serde_json::json!({
            "actionId": "perm_X", "requestId": "perm_X", "sessionId": "ses_1",
            "summary": "Send to ChatGPT",
            "details": {"actionType": "subscription", "target": "chatgpt", "consequence": "…"},
            "subscription": {"kind": "question", "provider": "chatgpt"},
        })
        .to_string();
        let plain = serde_json::json!({
            "actionId": "perm_B", "requestId": "perm_B",
            "details": {"actionType": "bash", "target": "ls", "consequence": "…"},
        })
        .to_string();
        {
            let conn = state.db.connect().unwrap();
            insert_approval(&conn, "perm_X", Some(USER), &card);
            insert_approval(&conn, "perm_B", Some(USER), &plain);
        }
        let app = cowork_router()
            .layer(Extension(AuthUser {
                user_id: USER.into(),
                email: None,
                name: None,
                avatar_url: None,
                tenant_id: None,
                organization_id: None,
                organization_role: None,
                organization_slug: None,
            }))
            .with_state(state.clone());
        let decide = |auth: Option<(&'static str, String)>, body: serde_json::Value| {
            let app = app.clone();
            async move {
                let mut req = Request::builder()
                    .method("POST")
                    .uri("/cowork/approvals")
                    .header("content-type", "application/json")
                    .header("x-allternit-user-id", USER);
                if let Some((k, v)) = auth {
                    req = req.header(k, v);
                }
                let res = app.oneshot(req.body(Body::from(body.to_string())).unwrap()).await.unwrap();
                let status = res.status();
                let bytes = axum::body::to_bytes(res.into_body(), usize::MAX).await.unwrap();
                (status, serde_json::from_slice::<serde_json::Value>(&bytes).unwrap_or_default())
            }
        };
        let minted = || {
            state
                .db
                .connect()
                .unwrap()
                .query_row("SELECT COUNT(*) FROM subs_human_actions", [], |r| r.get::<_, i64>(0))
                .unwrap()
        };
        let pending = |id: &str| {
            state
                .db
                .connect()
                .unwrap()
                .query_row("SELECT dismissed FROM cowork_approvals WHERE id = ?1", params![id], |r| r.get::<_, i64>(0))
                .unwrap()
                == 0
        };

        let other_person =
            crate::auth::test_clerk_token(&state.jwks, &state.auth_config.clerk_issuer, "user-2", 60).await;
        for auth in [
            None,
            Some(("authorization", "Bearer allternit_runtime_abc".to_string())),
            Some(("authorization", "Bearer at-org-token".to_string())),
            Some(("authorization", "Bearer atok_worker".to_string())),
            Some(("x-allternit-internal-token", "svc".to_string())),
            Some((crate::subscription_routes::HUMAN_PROOF_HEADER, other_person)),
        ] {
            for decision in ["approved", "rejected", "dismissed"] {
                let (status, body) = decide(
                    auth.clone(),
                    serde_json::json!({"actionId": "perm_X", "decision": decision, "answer": "yes"}),
                )
                .await;
                assert_eq!(status, StatusCode::FORBIDDEN, "{auth:?} {decision}: {body}");
                assert_eq!(body["error"], "person_required");
            }
        }
        assert!(pending("perm_X"), "the card stays open for the person");
        assert_eq!(minted(), 0, "no human action minted for an agent");

        // Ordinary cards are unaffected by the subscription rule.
        let (status, body) = decide(
            Some(("authorization", "Bearer allternit_runtime_abc".to_string())),
            serde_json::json!({"actionId": "perm_B", "decision": "dismissed"}),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");

        // A person's session decides the subscription card. Dismissal is
        // local-only, so the test never reaches a live gizzi on this host;
        // the approve-mints path is covered by permission_reply_body's tests.
        let proof = crate::auth::test_clerk_token(&state.jwks, &state.auth_config.clerk_issuer, USER, 60).await;
        // The provider asked a question: approving without an answer is
        // refused before the row is claimed, so the card stays open and
        // nothing is minted.
        let (status, body) = decide(
            Some((crate::subscription_routes::HUMAN_PROOF_HEADER, proof.clone())),
            serde_json::json!({"actionId": "perm_X", "decision": "approved", "answer": "  "}),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
        assert_eq!(body["error"], "answer_required");
        assert!(pending("perm_X"));
        assert_eq!(minted(), 0);
        let (status, body) = decide(
            Some((crate::subscription_routes::HUMAN_PROOF_HEADER, proof)),
            serde_json::json!({"actionId": "perm_X", "decision": "dismissed"}),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert!(!pending("perm_X"));
    }

    /// Team rule gate (lane 11): a routed ask is approved by its approver (or an
    /// org owner/admin), never by the requester, and never without a person's
    /// session. The requester may still withdraw it.
    #[tokio::test]
    async fn routed_ask_the_actor_cannot_approve_only_the_approver() {
        use axum::body::Body;
        use axum::http::Request;
        use tower::ServiceExt;

        let temp = tempfile::tempdir().unwrap();
        let state = crate::test_helpers::app_state(temp.path()).await;
        {
            let conn = state.db.connect().unwrap();
            conn.execute("INSERT INTO organizations (id, name) VALUES ('org-r', 'Org')", []).unwrap();
            for (u, role) in [("boss", "member"), ("asker", "member"), ("admin-1", "admin"), ("other", "member")] {
                conn.execute(
                    "INSERT OR IGNORE INTO users (id, email, organization_id) VALUES (?1, ?1 || '@x.test', 'org-r')",
                    params![u],
                )
                .unwrap();
                conn.execute(
                    "INSERT INTO organization_members (id, organization_id, user_id, role) VALUES (?1, 'org-r', ?2, ?3)",
                    params![format!("m-{u}"), u, role],
                )
                .unwrap();
            }
            for id in ["apr_rule_1", "apr_rule_2", "apr_rule_3"] {
                let routing = crate::team_store::ApprovalRouting {
                    approver_user_id: Some("boss".into()),
                    rule_id: Some("arl_1".into()),
                    bot_id: None,
                    job_id: None,
                };
                crate::team_store::insert_routed_approval(
                    &conn,
                    &crate::team_store::NewRoutedApproval {
                        id,
                        user_id: Some("asker"),
                        content: r#"{"kind":"team_rule","argsHash":"h"}"#,
                        source: crate::team_rules::ROUTED_SOURCE,
                        routing: &routing,
                    },
                )
                .unwrap();
            }
        }
        let app = cowork_router()
            .layer(Extension(AuthUser {
                user_id: "asker".into(),
                email: None,
                name: None,
                avatar_url: None,
                tenant_id: None,
                organization_id: None,
                organization_role: None,
                organization_slug: None,
            }))
            .with_state(state.clone());
        let decide = |user: &'static str, person: bool, id: &'static str, decision: &'static str| {
            let app = app.clone();
            let state = state.clone();
            async move {
                let mut req = Request::builder()
                    .method("POST")
                    .uri("/cowork/approvals")
                    .header("content-type", "application/json")
                    .header("x-allternit-user-id", user);
                if person {
                    let proof = crate::auth::test_clerk_token(&state.jwks, &state.auth_config.clerk_issuer, user, 60).await;
                    req = req.header(crate::subscription_routes::HUMAN_PROOF_HEADER, proof);
                }
                let body = serde_json::json!({ "actionId": id, "decision": decision });
                let res = app.oneshot(req.body(Body::from(body.to_string())).unwrap()).await.unwrap();
                let status = res.status();
                let bytes = axum::body::to_bytes(res.into_body(), usize::MAX).await.unwrap();
                (status, serde_json::from_slice::<serde_json::Value>(&bytes).unwrap_or_default())
            }
        };
        let decision = |id: &str| -> (i64, Option<String>) {
            state
                .db
                .connect()
                .unwrap()
                .query_row("SELECT dismissed, decision FROM cowork_approvals WHERE id = ?1", params![id], |r| {
                    Ok((r.get(0)?, r.get(1)?))
                })
                .unwrap()
        };

        // The requester (the actor) cannot approve their own routed ask, even as a person.
        let (status, body) = decide("asker", true, "apr_rule_1", "approved").await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
        assert_eq!(body["error"], "approver_required");
        assert_eq!(decision("apr_rule_1"), (0, None), "the ask stays open");
        // Someone unrelated does not even find it.
        let (status, _) = decide("other", true, "apr_rule_1", "approved").await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        // The approver, without a person's session (an agent's token), cannot approve.
        let (status, body) = decide("boss", false, "apr_rule_1", "approved").await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
        assert_eq!(decision("apr_rule_1"), (0, None));

        // The approver approves.
        let (status, body) = decide("boss", true, "apr_rule_1", "approved").await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(decision("apr_rule_1"), (1, Some("approved".to_string())));
        let by: String = state
            .db
            .connect()
            .unwrap()
            .query_row("SELECT json_extract(content, '$.decidedBy') FROM cowork_approvals WHERE id = 'apr_rule_1'", [], |r| r.get(0))
            .unwrap();
        assert_eq!(by, "boss");
        // An org admin may decide too; the requester may withdraw their own ask.
        let (status, body) = decide("admin-1", true, "apr_rule_2", "approved").await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let (status, body) = decide("asker", false, "apr_rule_3", "rejected").await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(decision("apr_rule_3"), (1, Some("rejected".to_string())));
    }

    /// Two concurrent decisions on one card: only one claims it, so only one
    /// relays to the runtime, mints a human action or runs a prepared task.
    #[test]
    fn only_the_first_decision_claims_an_open_row() {
        let conn = scratch_approvals_db();
        insert_approval(&conn, "row", Some("user-a"), "A");
        assert_eq!(claim_open_approval(&conn, "row", &ApprovalOutcome::Approved, "user-a").unwrap(), 1);
        assert_eq!(claim_open_approval(&conn, "row", &ApprovalOutcome::Rejected, "user-a").unwrap(), 0);
        let decision: Option<String> = conn
            .query_row("SELECT decision FROM cowork_approvals WHERE id = 'row'", [], |r| r.get(0))
            .unwrap();
        assert_eq!(decision.as_deref(), Some("approved"), "the losing decision doesn't overwrite the winner");
        reopen_approval(&conn, "row", "user-a");
        assert_eq!(claim_open_approval(&conn, "row", &ApprovalOutcome::Approved, "user-a").unwrap(), 1);
    }

    #[test]
    fn decide_approval_does_not_touch_another_users_row() {
        let conn = scratch_approvals_db();
        insert_approval(&conn, "row-a", Some("user-a"), "A");
        insert_approval(&conn, "row-b", Some("user-b"), "B");

        // user-b tries to decide user-a's row: 0 rows updated, row untouched.
        let updated = apply_approval_decision(&conn, "row-a", &ApprovalOutcome::Approved, "user-b")
            .expect("update");
        assert_eq!(updated, 0, "cross-user decide must update nothing");

        let dismissed: i64 = conn
            .query_row(
                "SELECT dismissed FROM cowork_approvals WHERE id = 'row-a'",
                [],
                |row| row.get(0),
            )
            .expect("select");
        assert_eq!(dismissed, 0, "row-a must remain pending");
    }

    #[test]
    fn decide_approval_null_user_row_is_global() {
        let conn = scratch_approvals_db();
        insert_approval(&conn, "global", None, "global");
        let updated = apply_approval_decision(&conn, "global", &ApprovalOutcome::Rejected, "user-a")
            .expect("update");
        assert_eq!(updated, 1);
        let (dismissed, decision): (i64, Option<String>) = conn
            .query_row(
                "SELECT dismissed, decision FROM cowork_approvals WHERE id = 'global'",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .expect("select");
        assert_eq!(dismissed, 1);
        assert_eq!(decision.as_deref(), Some("rejected"));
    }

    #[test]
    fn decide_approval_records_decision_columns() {
        let conn = scratch_approvals_db();
        insert_approval(&conn, "own", Some("user-a"), "A");
        apply_approval_decision(&conn, "own", &ApprovalOutcome::Approved, "user-a").expect("update");
        let (dismissed, decision): (i64, Option<String>) = conn
            .query_row(
                "SELECT dismissed, decision FROM cowork_approvals WHERE id = 'own'",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .expect("select");
        assert_eq!(dismissed, 1);
        assert_eq!(decision.as_deref(), Some("approved"));
    }

    #[test]
    fn decide_approval_falls_back_without_decision_columns() {
        // Pre-V144 schema: no decision/decided_at columns.
        let conn = rusqlite::Connection::open_in_memory().expect("in-memory db");
        conn.execute_batch(
            "CREATE TABLE cowork_approvals (
                id         TEXT PRIMARY KEY,
                user_id    TEXT,
                content    TEXT NOT NULL,
                source     TEXT NOT NULL DEFAULT 'system',
                dismissed  INTEGER NOT NULL DEFAULT 0,
                created_at DATETIME DEFAULT CURRENT_TIMESTAMP
            );",
        )
        .expect("ddl");
        insert_approval(&conn, "own", Some("user-a"), "A");
        insert_approval(&conn, "other", Some("user-b"), "B");

        let updated = apply_approval_decision(&conn, "own", &ApprovalOutcome::Approved, "user-a")
            .expect("fallback update");
        assert_eq!(updated, 1);
        let cross = apply_approval_decision(&conn, "other", &ApprovalOutcome::Approved, "user-a")
            .expect("cross update");
        assert_eq!(cross, 0, "fallback path must keep user scoping");
    }

    #[test]
    fn subscription_approvals_are_recognised_by_content() {
        let tool_ask = serde_json::json!({
            "actionId": "per_1", "requestId": "per_1",
            "details": {"actionType": "subscription"}
        })
        .to_string();
        assert_eq!(subscription_approval(&tool_ask), SubscriptionApproval::ToolAsk);
        let prepared = serde_json::json!({"kind": "subscription_task", "actionId": "subsprep_1"}).to_string();
        assert_eq!(subscription_approval(&prepared), SubscriptionApproval::Prepared);
        // An ordinary tool ask, a gate row without a runtime request, junk.
        let bash = serde_json::json!({"requestId": "per_2", "details": {"actionType": "bash"}}).to_string();
        assert_eq!(subscription_approval(&bash), SubscriptionApproval::None);
        let no_request = serde_json::json!({"details": {"actionType": "subscription"}}).to_string();
        assert_eq!(subscription_approval(&no_request), SubscriptionApproval::None);
        assert_eq!(subscription_approval("not json"), SubscriptionApproval::None);
    }

    #[test]
    fn extract_gizzi_request_id_reads_bridge_content() {
        let content = serde_json::json!({
            "actionId": "perm_1",
            "sessionId": "ses_1",
            "riskLevel": "medium",
            "summary": "bash requested by Bash",
            "details": { "actionType": "bash", "target": "rm -rf tmp", "consequence": "…" },
            "requestId": "perm_1",
            "toolName": "Bash",
            "patterns": ["rm -rf tmp"],
            "always": [],
            "messageId": "msg_1",
        })
        .to_string();
        assert_eq!(extract_gizzi_request_id(&content).as_deref(), Some("perm_1"));
    }

    #[test]
    fn extract_gizzi_request_id_ignores_gate_rows_and_malformed_content() {
        // Plain-text gate rows have no JSON requestId.
        assert_eq!(extract_gizzi_request_id("still pending"), None);
        // Malformed JSON must not panic.
        assert_eq!(extract_gizzi_request_id("{not json"), None);
        // Valid JSON without a requestId (approval-gate payload).
        let gate = serde_json::json!({
            "actionId": "act_1", "sessionId": "ses_1", "riskLevel": "high",
            "summary": "Approve act_1?",
            "details": { "actionType": "bash", "target": "x", "consequence": "y" },
        })
        .to_string();
        assert_eq!(extract_gizzi_request_id(&gate), None);
        // Non-string requestId is ignored.
        let numeric = serde_json::json!({ "requestId": 42 }).to_string();
        assert_eq!(extract_gizzi_request_id(&numeric), None);
    }

    // ── update_session SET-clause semantics (scratch DB over V1 DDL) ─────────

    const SESSIONS_DDL_V1: &str = "
        CREATE TABLE cowork_sessions (
            id           TEXT PRIMARY KEY,
            user_id      TEXT NOT NULL,
            project_id   TEXT,
            title        TEXT,
            status       TEXT NOT NULL DEFAULT 'idle',
            mode         TEXT NOT NULL DEFAULT 'agent',
            checkpoint   TEXT,
            metadata     TEXT,
            started_at   DATETIME,
            completed_at DATETIME,
            created_at   DATETIME DEFAULT CURRENT_TIMESTAMP,
            updated_at   DATETIME DEFAULT CURRENT_TIMESTAMP
        );
    ";

    fn scratch_sessions_db() -> rusqlite::Connection {
        let conn = rusqlite::Connection::open_in_memory().expect("in-memory db");
        conn.execute_batch(SESSIONS_DDL_V1).expect("ddl");
        conn
    }

    fn insert_session(conn: &rusqlite::Connection, id: &str, user_id: &str) {
        conn.execute(
            "INSERT INTO cowork_sessions (id, user_id, title, status, checkpoint)
             VALUES (?1, ?2, 'orig-title', 'idle', 'cp-1')",
            params![id, user_id],
        )
        .expect("insert");
    }

    /// Apply update_session's SET-clause builder + UPDATE to a scratch DB,
    /// exactly as the handler does.
    fn apply_session_update(
        conn: &rusqlite::Connection,
        id: &str,
        user_id: &str,
        body: &UpdateSessionBody,
    ) {
        let sets = session_update_sets(body);
        if sets.is_empty() {
            return;
        }
        let clause = sets
            .iter()
            .map(|(column, _)| *column)
            .collect::<Vec<_>>()
            .join(", ");
        let sql = format!(
            "UPDATE cowork_sessions SET {}, updated_at = CURRENT_TIMESTAMP WHERE id = ? AND user_id = ?",
            clause
        );
        let mut all: Vec<&dyn rusqlite::ToSql> = sets
            .iter()
            .map(|(_, value)| value as &dyn rusqlite::ToSql)
            .collect();
        all.push(&id);
        all.push(&user_id);
        conn.execute(&sql, rusqlite::params_from_iter(all))
            .expect("update");
    }

    fn session_field(conn: &rusqlite::Connection, id: &str, column: &str) -> Option<String> {
        conn.query_row(
            &format!("SELECT {column} FROM cowork_sessions WHERE id = ?1"),
            params![id],
            |row| row.get(0),
        )
        .expect("select")
    }

    #[test]
    fn update_session_absent_field_leaves_value() {
        let conn = scratch_sessions_db();
        insert_session(&conn, "s1", "user-a");
        // Only title present: status and checkpoint must be untouched.
        let body = UpdateSessionBody {
            status: None,
            title: Some(Some("new-title".to_string())),
            checkpoint: None,
            metadata: None,
            completed_at: None,
        };
        apply_session_update(&conn, "s1", "user-a", &body);

        assert_eq!(session_field(&conn, "s1", "title").as_deref(), Some("new-title"));
        assert_eq!(session_field(&conn, "s1", "status").as_deref(), Some("idle"));
        assert_eq!(session_field(&conn, "s1", "checkpoint").as_deref(), Some("cp-1"));
    }

    #[test]
    fn update_session_explicit_null_clears_value() {
        let conn = scratch_sessions_db();
        insert_session(&conn, "s1", "user-a");
        let body = UpdateSessionBody {
            status: None,
            title: Some(None),
            checkpoint: Some(None),
            metadata: None,
            completed_at: None,
        };
        apply_session_update(&conn, "s1", "user-a", &body);

        assert_eq!(session_field(&conn, "s1", "title"), None);
        assert_eq!(session_field(&conn, "s1", "checkpoint"), None);
        assert_eq!(session_field(&conn, "s1", "status").as_deref(), Some("idle"));
    }

    #[test]
    fn update_session_plain_value_sets_and_scopes_to_user() {
        let conn = scratch_sessions_db();
        insert_session(&conn, "s1", "user-a");
        insert_session(&conn, "s2", "user-b");

        // user-b attempts to update user-a's session: WHERE clause blocks it.
        let body = UpdateSessionBody {
            status: Some(Some("running".to_string())),
            title: None,
            checkpoint: None,
            metadata: None,
            completed_at: None,
        };
        apply_session_update(&conn, "s1", "user-b", &body);
        assert_eq!(session_field(&conn, "s1", "status").as_deref(), Some("idle"));

        // Own session updates fine.
        apply_session_update(&conn, "s1", "user-a", &body);
        assert_eq!(session_field(&conn, "s1", "status").as_deref(), Some("running"));
        assert_eq!(session_field(&conn, "s2", "status").as_deref(), Some("idle"));
    }
}
