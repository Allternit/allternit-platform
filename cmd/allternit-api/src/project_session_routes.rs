//! Canonical membership is independent of engine project/workdir bindings.
//! Never infer ownership from client-editable session metadata.
use std::{collections::HashMap, sync::{Arc, Mutex, OnceLock}};
use axum::{extract::{Extension, Path, State}, http::StatusCode, response::{IntoResponse, Response}, routing::{get, post}, Json, Router};
use rusqlite::{params, OptionalExtension, TransactionBehavior};
use serde::Deserialize;
use serde_json::{json, Value};
use crate::{auth::AuthUser, db::DbHandle, AppState};

type Failure = (StatusCode, &'static str);
fn response(e: Failure) -> Response { (e.0, Json(json!({"error": e.1}))).into_response() }
fn db_error(_: rusqlite::Error) -> Failure { (StatusCode::INTERNAL_SERVER_ERROR, "membership database error") }

pub fn router() -> Router<Arc<AppState>> {
    Router::new()
        .route("/projects/:project_id/sessions", get(list))
        .route("/projects/:project_id/sessions/:session_id/attach", post(attach))
        .route("/projects/:project_id/sessions/:session_id", axum::routing::delete(detach))
        // `:id`, not `:thread_id`: this merges into thread_router beside
        // `/threads/:id`, and axum 0.7 panics on two names for one segment.
        .route("/threads/:id/approve-result", post(approve))
}

// Use stable session keys as well as thread keys. A first attachment must not
// change the lock identity while an already-starting turn holds the session key.
fn lock(db: &DbHandle, key: &str) -> Arc<tokio::sync::RwLock<()>> {
    static LOCKS: OnceLock<Mutex<HashMap<String, std::sync::Weak<tokio::sync::RwLock<()>>>>> = OnceLock::new();
    let key = format!("{db:?}:{key}");
    let mut locks = LOCKS.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner());
    locks.retain(|_, v| v.strong_count() > 0);
    if let Some(l) = locks.get(&key).and_then(std::sync::Weak::upgrade) { return l; }
    let l = Arc::new(tokio::sync::RwLock::new(()));
    locks.insert(key, Arc::downgrade(&l));
    l
}
fn keys(db: &DbHandle, session: &str) -> Vec<String> {
    let mut keys = vec![format!("session:{session}")];
    if let Ok(c) = db.connect() {
        if let Ok(t) = c.query_row("SELECT thread_id FROM bot_thread_sessions WHERE session_id = ?1", params![session], |r| r.get::<_, String>(0)) {
            keys.push(format!("thread:{t}"));
        }
    }
    keys
}
/// allternit-api side of the membership exclusion: every gateway turn path
/// holds a read lease for the length of its engine call, and attach/detach
/// try the write side (409 when a turn holds it). A turn whose HTTP caller
/// went away keeps running in the engine; the engine's own MembershipGate
/// covers it from then on (see `agent_session_routes::membership_idle`), so
/// this lease never waits on the engine and cannot wedge a session.
pub(crate) struct TurnLease {
    _guards: Vec<tokio::sync::OwnedRwLockReadGuard<()>>,
}
pub(crate) async fn turn_lease(db: &DbHandle, session: &str) -> TurnLease {
    let mut guards = Vec::new();
    for key in keys(db, session) { guards.push(lock(db, &key).read_owned().await); }
    TurnLease { _guards: guards }
}

/// Record authenticated creation only. A client cannot set this through metadata.
pub(crate) fn register_owner(db: &DbHandle, session: &str, owner: &str) -> rusqlite::Result<()> {
    let changed = db.connect()?.execute("INSERT INTO project_session_memberships (session_id, user_id) VALUES (?1, ?2) ON CONFLICT(session_id) DO UPDATE SET user_id = project_session_memberships.user_id WHERE project_session_memberships.user_id = excluded.user_id", params![session, owner])?;
    if changed == 0 { return Err(rusqlite::Error::InvalidQuery); }
    Ok(())
}

/// Canonical override, including explicit null after detach. Engine projectID
/// remains an execution resource and is never rewritten by attachment.
/// Takes the caller's connection so list paths that transform many sessions
/// use one connection for the whole list instead of one per row.
pub(crate) fn overlay_on(c: &rusqlite::Connection, session: &str, metadata: &mut serde_json::Map<String, Value>) {
    if let Some((project, thread, _)) = membership_on(c, session) {
        metadata.insert("projectId".into(), json!(project));
        metadata.insert("project_id".into(), json!(project));
        metadata.insert("backendProjectId".into(), json!(project));
        metadata.insert("threadId".into(), json!(thread));
    }
}

pub(crate) fn membership(db: &DbHandle, session: &str) -> Option<(Option<String>, String, String)> {
    let c = db.connect().ok()?;
    membership_on(&c, session)
}
fn membership_on(c: &rusqlite::Connection, session: &str) -> Option<(Option<String>, String, String)> {
    let row: Option<(Option<String>, String, String)> = {
        let mut stmt = c.prepare_cached("SELECT project_id, thread_id, user_id FROM project_session_memberships WHERE session_id = ?1 AND thread_id IS NOT NULL UNION ALL SELECT t.project_id, t.id, t.user_id FROM bot_threads t JOIN bot_thread_sessions s ON s.thread_id = t.id WHERE s.session_id = ?1 LIMIT 1").ok()?;
        stmt.query_row(params![session], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).optional().ok()?
    };
    let (project, thread, owner) = row?;
    let project = project.map(|p| canonical_project(c, &owner, &p)).transpose().ok()?;
    Some((project, thread, owner))
}

/// Only explicit, owner-scoped workspace aliases are accepted. Duplicate
/// native IDs across modes require a canonical ID or full workspace key.
pub(crate) fn canonical_project(c: &rusqlite::Connection, owner: &str, project: &str) -> Result<String, Failure> {
    if c.query_row("SELECT EXISTS(SELECT 1 FROM cowork_projects WHERE id = ?1 AND user_id = ?2)", params![project, owner], |r| r.get::<_, bool>(0)).map_err(db_error)? {
        return Ok(project.into());
    }
    let mut stmt = c.prepare("SELECT id FROM cowork_projects WHERE user_id = ?1 AND json_valid(metadata) AND (json_extract(metadata, '$.workspace.key') = ?2 OR json_extract(metadata, '$.workspace.nativeId') = ?2)").map_err(db_error)?;
    let ids = stmt.query_map(params![owner, project], |r| r.get::<_, String>(0)).map_err(db_error)?.collect::<rusqlite::Result<Vec<_>>>().map_err(db_error)?;
    match ids.as_slice() {
        [id] => Ok(id.clone()),
        [] => Err((StatusCode::NOT_FOUND, "project not found")),
        _ => Err((StatusCode::CONFLICT, "ambiguous project alias; use canonical project ID")),
    }
}
fn owned_project(c: &rusqlite::Connection, owner: &str, project: &str) -> Result<(), Failure> {
    canonical_project(c, owner, project).map(|_| ())
}

pub(crate) fn owned_session(c: &rusqlite::Connection, owner: &str, session: &str) -> Result<(), Failure> {
    let mut stmt = c.prepare("SELECT user_id FROM project_session_memberships WHERE session_id = ?1 UNION SELECT t.user_id FROM bot_threads t JOIN bot_thread_sessions s ON s.thread_id = t.id WHERE s.session_id = ?1 UNION SELECT user_id FROM cowork_sessions WHERE id = ?1 UNION SELECT user_id FROM agent_sessions WHERE id = ?1 AND user_id IS NOT NULL UNION SELECT user_id FROM beta_sessions WHERE id = ?1").map_err(db_error)?;
    let owners = stmt.query_map(params![session], |r| r.get::<_, String>(0)).map_err(db_error)?.collect::<rusqlite::Result<Vec<_>>>().map_err(db_error)?;
    if owners.is_empty() || owners.iter().any(|u| u != owner) { return Err((StatusCode::NOT_FOUND, "owned session not found")); }
    Ok(())
}

/// Transactional public store operation; runtime-idle must also be established
/// by the HTTP handler while holding the exclusive turn lease.
pub fn change_membership(db: &DbHandle, owner: &str, project: &str, session: &str, expected: Option<Option<String>>, detach: bool) -> Result<Value, Failure> {
    change_membership_inner(db, owner, project, session, expected, detach, false)
}
fn change_membership_inner(db: &DbHandle, owner: &str, project: &str, session: &str, expected: Option<Option<String>>, detach: bool, passive_import: bool) -> Result<Value, Failure> {
    let mut c = db.connect().map_err(db_error)?;
    let tx = c.transaction_with_behavior(TransactionBehavior::Immediate).map_err(db_error)?;
    let project = canonical_project(&tx, owner, project)?;
    owned_session(&tx, owner, session)?;
    let existing: Option<(String, Option<String>, Option<String>)> = tx.query_row(
        "SELECT user_id, project_id, thread_id FROM project_session_memberships WHERE session_id = ?1", params![session], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).optional().map_err(db_error)?;
    let thread: Option<(String, String, Option<String>, String)> = tx.query_row(
        "SELECT t.id, t.user_id, t.project_id, t.status FROM bot_threads t JOIN bot_thread_sessions s ON s.thread_id = t.id WHERE s.session_id = ?1",
        params![session], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))).optional().map_err(db_error)?;
    let cowork: Option<(String, Option<String>, String)> = tx.query_row(
        "SELECT user_id, project_id, status FROM cowork_sessions WHERE id = ?1", params![session], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).optional().map_err(db_error)?;
    if !passive_import && (thread.as_ref().is_some_and(|r| matches!(r.3.as_str(), "working" | "planning")) || cowork.as_ref().is_some_and(|r| matches!(r.2.as_str(), "running" | "working" | "active"))) {
        return Err((StatusCode::CONFLICT, "session has an active turn"));
    }
    let bag: Option<String> = tx.query_row("SELECT metadata FROM session_metadata WHERE session_id = ?1 UNION ALL SELECT COALESCE(metadata, '{}') FROM agent_sessions WHERE id = ?1 AND user_id = ?2 UNION ALL SELECT metadata FROM beta_sessions WHERE id = ?1 AND user_id = ?2 LIMIT 1", params![session, owner], |r| r.get(0)).optional().map_err(db_error)?;
    let bag: Value = bag.as_deref().map(serde_json::from_str).transpose().map_err(|_| (StatusCode::CONFLICT, "invalid saved session metadata"))?.unwrap_or_else(|| json!({}));
    let current = if let Some(r) = existing.as_ref().filter(|r| r.2.is_some()) { r.1.clone() }
        else { thread.as_ref().and_then(|r| r.2.clone()).or_else(|| cowork.as_ref().and_then(|r| r.1.clone())).or_else(|| bag.get("projectId").or_else(|| bag.get("project_id")).and_then(Value::as_str).map(str::to_owned)) };
    let current = current.map(|p| canonical_project(&tx, owner, &p)).transpose()?;
    let expected = expected.map(|p| p.map(|p| match canonical_project(&tx, owner, &p) { Ok(id) => Ok(id), Err((StatusCode::NOT_FOUND, _)) => Ok(p), Err(e) => Err(e) }).transpose()).transpose()?;
    if expected.as_ref().is_some_and(|p| p != &current) { return Err((StatusCode::CONFLICT, "stale expected project membership")); }
    if detach && current.as_deref().is_some_and(|p| p != project.as_str()) { return Err((StatusCode::CONFLICT, "session belongs to another project")); }
    if let Some(ref p) = current { owned_project(&tx, owner, p)?; }
    let target = if detach { None } else { Some(project.clone()) };
    if passive_import && current != target { return Err((StatusCode::CONFLICT, "passive import cannot move membership")); }
    if current != target {
        if let Some(ref t) = thread {
            let linked: bool = tx.query_row("SELECT EXISTS(SELECT 1 FROM bot_thread_deps WHERE thread_id = ?1 OR depends_on = ?1)", params![t.0], |r| r.get(0)).map_err(db_error)?;
            if linked { return Err((StatusCode::CONFLICT, "resolve thread dependencies before changing projects")); }
        }
    }
    if thread.is_none() && existing.as_ref().is_some_and(|r| r.2.is_some()) { return Err((StatusCode::CONFLICT, "saved thread association is unavailable")); }
    let tid = thread.as_ref().map(|r| r.0.clone()).or_else(|| existing.as_ref().and_then(|r| r.2.clone())).unwrap_or_else(|| format!("thread-{}", uuid::Uuid::new_v4()));
    if thread.is_none() && existing.as_ref().and_then(|r| r.2.as_ref()).is_none() {
        // Passive identity only. No runtime creation, model selection, grants,
        // environment writes, memory copy, files, or execution are performed.
        let worker = format!("project-session-owner-{owner}");
        tx.execute(r#"INSERT OR IGNORE INTO agents (id, user_id, name, type, provider, model, config, is_bot, enabled_modes) VALUES (?1, ?2, 'Session', 'project-worker', '', '', '{"internal":true,"passiveProjectSession":true}', 0, '[]')"#, params![worker, owner]).map_err(db_error)?;
        let worker_owner: String = tx.query_row("SELECT user_id FROM agents WHERE id = ?1", params![worker], |r| r.get(0)).map_err(db_error)?;
        if worker_owner != owner { return Err((StatusCode::CONFLICT, "passive session identity collision")); }
        tx.execute("INSERT INTO bot_threads (id, user_id, bot_id, project_id, kind, title, status, current_session_id, created_by, last_activity_at, created_at, updated_at) VALUES (?1, ?2, ?3, ?4, 'task', ?5, 'idle', ?6, 'user', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP, CURRENT_TIMESTAMP)", params![tid, owner, worker, target, tx.query_row("SELECT COALESCE(title, 'Session') FROM cowork_sessions WHERE id = ?1 UNION ALL SELECT COALESCE(name, 'Session') FROM agent_sessions WHERE id = ?1 AND user_id = ?2 UNION ALL SELECT COALESCE(name, 'Session') FROM beta_sessions WHERE id = ?1 AND user_id = ?2 LIMIT 1", params![session, owner], |r| r.get::<_, String>(0)).optional().map_err(db_error)?.unwrap_or_else(|| bag.get("title").and_then(Value::as_str).unwrap_or("Session").to_owned()), session]).map_err(db_error)?;
        tx.execute("INSERT INTO bot_thread_sessions (thread_id, generation, session_id, reason, started_at) VALUES (?1, 1, ?2, 'start', CURRENT_TIMESTAMP)", params![tid, session]).map_err(db_error)?;
    }
    tx.execute("UPDATE bot_threads SET project_id = ?2 WHERE id = ?1 AND user_id = ?3", params![tid, target, owner]).map_err(db_error)?;
    let sessions: Vec<String> = {
        let mut stmt = tx.prepare("SELECT session_id FROM bot_thread_sessions WHERE thread_id = ?1").map_err(db_error)?;
        let rows = stmt.query_map(params![tid], |r| r.get(0)).map_err(db_error)?;
        rows.collect::<rusqlite::Result<Vec<_>>>().map_err(db_error)?
    };
    for sid in sessions {
        owned_session(&tx, owner, &sid)?;
        tx.execute("INSERT INTO project_session_memberships (session_id, user_id, project_id, thread_id) VALUES (?1, ?2, ?3, ?4) ON CONFLICT(session_id) DO UPDATE SET project_id = excluded.project_id, thread_id = excluded.thread_id, updated_at = CURRENT_TIMESTAMP", params![sid, owner, target, tid]).map_err(db_error)?;
        tx.execute("INSERT INTO session_metadata (session_id, metadata) VALUES (?1, json_set(COALESCE((SELECT metadata FROM agent_sessions WHERE id = ?1 AND user_id = ?4 UNION ALL SELECT metadata FROM beta_sessions WHERE id = ?1 AND user_id = ?4 LIMIT 1), '{}'), '$.projectId', ?2, '$.project_id', ?2, '$.backendProjectId', ?2, '$.threadId', ?3)) ON CONFLICT(session_id) DO UPDATE SET metadata = json_set(session_metadata.metadata, '$.projectId', ?2, '$.project_id', ?2, '$.backendProjectId', ?2, '$.threadId', ?3), updated_at = CURRENT_TIMESTAMP", params![sid, target, tid, owner]).map_err(db_error)?;
        tx.execute("UPDATE cowork_sessions SET project_id = ?2 WHERE id = ?1 AND user_id = ?3", params![sid, target, owner]).map_err(db_error)?;
        for table in ["agent_sessions", "beta_sessions"] {
            tx.execute(&format!("UPDATE {table} SET metadata = json_set(COALESCE(metadata, '{{}}'), '$.projectId', ?2, '$.project_id', ?2, '$.backendProjectId', ?2, '$.threadId', ?3) WHERE id = ?1 AND user_id = ?4"), params![sid, target, tid, owner]).map_err(db_error)?;
        }
    }
    tx.commit().map_err(db_error)?;
    Ok(json!({"projectId": target, "sessionId": session, "threadId": tid}))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AttachBody {
    // Value preserves the distinction between omitted and explicitly null.
    #[serde(default)]
    #[serde(deserialize_with = "expected_project")]
    expected_project_id: Option<Option<String>>,
}
fn expected_project<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<Option<String>>, D::Error> { Ok(Some(Option::<String>::deserialize(d)?)) }

async fn mutate(state: Arc<AppState>, user: AuthUser, project: String, session: String, expected: Option<Option<String>>, detach: bool) -> Response {
    let preflight = (|| -> Result<Vec<String>, Failure> {
        let c = state.db.connect().map_err(db_error)?;
        canonical_project(&c, &user.user_id, &project)?;
        owned_session(&c, &user.user_id, &session)?;
        let mut stmt = c.prepare("SELECT session_id FROM bot_thread_sessions WHERE thread_id = (SELECT thread_id FROM bot_thread_sessions WHERE session_id = ?1)").map_err(db_error)?;
        let mut ids = stmt.query_map(params![session], |r| r.get::<_, String>(0)).map_err(db_error)?.collect::<rusqlite::Result<Vec<_>>>().map_err(db_error)?;
        if ids.is_empty() { ids.push(session.clone()); }
        Ok(ids)
    })();
    let sessions = match preflight { Ok(ids) => ids, Err(e) => return response(e) };
    let mut leases = Vec::new();
    // The shared thread lock covers all generations; stable session keys also
    // cover turns that started before their first passive thread association.
    let mut all_keys: Vec<String> = sessions.iter().flat_map(|s| keys(&state.db, s)).collect();
    all_keys.sort(); all_keys.dedup();
    for key in all_keys {
        let Ok(lease) = lock(&state.db, &key).try_write_owned() else { return response((StatusCode::CONFLICT, "session has an active turn")); };
        leases.push(lease);
    }
    // Fail closed when the runtime cannot establish idle, including placed
    // sessions. A local idle status is not evidence about another device.
    // Each engine hold is atomic with the engine's turn start: a turn running
    // there refuses it (409), and a turn arriving while held waits. Holds are
    // released below, or on drop for every early return.
    let mut holds = Vec::new();
    for sid in sessions {
        match crate::agent_session_routes::membership_idle(&state.db, &sid).await {
            Ok(hold) => holds.push(hold),
            Err(e) => return response(e),
        }
    }
    let result = change_membership(&state.db, &user.user_id, &project, &session, expected, detach);
    for hold in holds { hold.release().await; }
    drop(leases);
    match result { Ok(v) => Json(v).into_response(), Err(e) => response(e) }
}
async fn attach(State(state): State<Arc<AppState>>, Extension(user): Extension<AuthUser>, Path((project, session)): Path<(String, String)>, Json(body): Json<AttachBody>) -> Response {
    mutate(state, user, project, session, body.expected_project_id, false).await
}
async fn detach(State(state): State<Arc<AppState>>, Extension(user): Extension<AuthUser>, Path((project, session)): Path<(String, String)>) -> Response {
    mutate(state, user, project, session, None, true).await
}

/// Owned, non-incognito sessions that have no thread membership yet and whose
/// saved project (same precedence as `change_membership_inner`: thread, Cowork
/// row, then metadata bags) is this canonical project ID or one of its
/// explicit workspace aliases. Returns `(session_id, saved_project)`.
/// Sessions already materialized for this owner are skipped: re-importing
/// them was a no-op (same project) or a passive-import conflict (moved).
fn legacy_candidates(c: &rusqlite::Connection, owner: &str, project: &str) -> rusqlite::Result<Vec<(String, String)>> {
    let mut stmt = c.prepare(
        "WITH owned(sid) AS (
            SELECT id FROM cowork_sessions WHERE user_id = ?1
            UNION SELECT id FROM agent_sessions WHERE user_id = ?1
            UNION SELECT id FROM beta_sessions WHERE user_id = ?1
            UNION SELECT session_id FROM project_session_memberships WHERE user_id = ?1 AND thread_id IS NULL
            UNION SELECT s.session_id FROM bot_thread_sessions s JOIN bot_threads t ON t.id = s.thread_id WHERE t.user_id = ?1
        ),
        names(name) AS (
            SELECT ?2
            UNION SELECT json_extract(metadata, '$.workspace.key') FROM cowork_projects WHERE id = ?2 AND user_id = ?1 AND json_valid(metadata)
            UNION SELECT json_extract(metadata, '$.workspace.nativeId') FROM cowork_projects WHERE id = ?2 AND user_id = ?1 AND json_valid(metadata)
        ),
        saved(sid, project) AS (
            SELECT o.sid, COALESCE(t.project_id, c.project_id, json_extract(m.metadata, '$.projectId'), json_extract(m.metadata, '$.project_id'), json_extract(a.metadata, '$.projectId'), json_extract(a.metadata, '$.project_id'), json_extract(b.metadata, '$.projectId'), json_extract(b.metadata, '$.project_id'))
            FROM owned o
            LEFT JOIN cowork_sessions c ON c.id = o.sid
            LEFT JOIN bot_thread_sessions s ON s.session_id = o.sid
            LEFT JOIN bot_threads t ON t.id = s.thread_id
            LEFT JOIN session_metadata m ON m.session_id = o.sid
            LEFT JOIN agent_sessions a ON a.id = o.sid AND a.user_id = ?1
            LEFT JOIN beta_sessions b ON b.id = o.sid AND b.user_id = ?1
            WHERE NOT EXISTS (SELECT 1 FROM project_session_memberships p WHERE p.session_id = o.sid AND p.user_id = ?1 AND p.thread_id IS NOT NULL)
              AND NOT EXISTS (SELECT 1 FROM ephemeral_sessions e WHERE e.session_id = o.sid)
        )
        SELECT sid, project FROM saved WHERE project IN (SELECT name FROM names WHERE name IS NOT NULL) ORDER BY sid",
    )?;
    let rows = stmt.query_map(params![owner, project], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
    rows.collect()
}

pub fn list_memberships(db: &DbHandle, owner: &str, project: &str) -> Result<Value, Failure> {
    let c = db.connect().map_err(db_error)?;
    let project = canonical_project(&c, owner, project)?;
    // Materialize passive identity for legacy owned Cowork rows and sessions
    // whose ownership was recorded at authenticated creation. Metadata alone
    // never supplies the owner. No runtime/model writes occur here.
    // Only sessions not yet materialized and whose saved project names this
    // project come back, so a page load no longer scans every owned session.
    let legacy = legacy_candidates(&c, owner, &project).map_err(db_error)?;
    for (sid, saved) in legacy {
        // The SQL prefilter is a superset; canonical_project keeps the exact
        // alias rules (an owned project ID wins, ambiguous aliases never match).
        if canonical_project(&c, owner, &saved).ok().as_deref() == Some(project.as_str()) {
            // Materialize identity only: same canonical membership, even
            // while a legacy turn runs. No execution settings are changed.
            match change_membership_inner(db, owner, &project, &sid, None, false, true) {
                Ok(_) => {},
                Err((StatusCode::CONFLICT, _)) => {},
                Err(e) => return Err(e),
            }
        }
    }
    // Incognito sessions are excluded in SQL rather than with one ephemeral
    // lookup (and one new connection) per row.
    let mut stmt = c.prepare("SELECT s.session_id, t.id, t.title, COALESCE(cs.status, t.status), m.metadata, COALESCE(o.origin_surface, a.origin_surface) FROM bot_threads t JOIN bot_thread_sessions s ON s.thread_id = t.id LEFT JOIN cowork_sessions cs ON cs.id = s.session_id AND cs.user_id = t.user_id LEFT JOIN session_metadata m ON m.session_id = s.session_id LEFT JOIN agent_sessions a ON a.id = s.session_id AND a.user_id = t.user_id LEFT JOIN session_origin_surface o ON o.session_id = s.session_id WHERE t.user_id = ?1 AND t.project_id = ?2 AND t.incognito = 0 AND NOT EXISTS (SELECT 1 FROM ephemeral_sessions e WHERE e.session_id = s.session_id) ORDER BY t.last_activity_at DESC, s.generation DESC").map_err(db_error)?;
    let rows = stmt.query_map(params![owner, project], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get::<_, String>(3)?, r.get::<_, Option<String>>(4)?, r.get::<_, Option<String>>(5)?))).map_err(db_error)?;
    let mut sessions = Vec::new();
    for row in rows {
        let (sid, tid, title, status, raw, origin) = row.map_err(db_error)?;
        let metadata: Value = raw.as_deref().and_then(|s| serde_json::from_str(s).ok()).unwrap_or_else(|| json!({}));
        sessions.push(json!({"sessionId": sid, "threadId": tid, "projectId": project, "originSurface": origin.or_else(|| metadata["originSurface"].as_str().map(str::to_owned)), "name": title, "status": status, "metadata": metadata}));
    }
    Ok(json!({"sessions": sessions}))
}
async fn list(State(state): State<Arc<AppState>>, Extension(user): Extension<AuthUser>, Path(project): Path<String>) -> Response {
    // SQLite work (materialization writes included) runs off the async workers.
    let db = state.db.clone();
    let listed = tokio::task::spawn_blocking(move || list_memberships(&db, &user.user_id, &project)).await;
    match listed {
        Ok(Ok(mut v)) => {
            if let Some(sessions) = v["sessions"].as_array_mut() {
                crate::agent_session_routes::enrich_project_sessions(&state.db, sessions).await;
            }
            Json(v).into_response()
        },
        Ok(Err(e)) => response(e),
        Err(_) => response((StatusCode::INTERNAL_SERVER_ERROR, "membership database error")),
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ApproveBody { result_revision: i64 }

async fn approve(State(state): State<Arc<AppState>>, Extension(user): Extension<AuthUser>, human: Option<Extension<crate::auth::InteractiveOwner>>, Path(thread): Path<String>, Json(body): Json<ApproveBody>) -> Response {
    if human.is_none() { return response((StatusCode::FORBIDDEN, "result approval requires the signed-in owner")); }
    let result = (|| -> Result<String, Failure> {
        let mut c = state.db.connect().map_err(db_error)?;
        let tx = c.transaction_with_behavior(TransactionBehavior::Immediate).map_err(db_error)?;
        let row: Option<(String, i64)> = tx.query_row("SELECT project_id, result_revision FROM bot_threads WHERE id = ?1 AND user_id = ?2 AND status IN ('review', 'done') AND summary IS NOT NULL AND length(trim(summary)) > 0", params![thread, user.user_id], |r| Ok((r.get(0)?, r.get(1)?))).optional().map_err(db_error)?;
        let Some((project, version)) = row else { return Err((StatusCode::CONFLICT, "owned thread has no result to approve")); };
        owned_project(&tx, &user.user_id, &project)?;
        if body.result_revision != version { return Err((StatusCode::CONFLICT, "stale result revision")); }
        tx.execute("INSERT INTO project_thread_approvals (thread_id, user_id, result_revision) VALUES (?1, ?2, ?3) ON CONFLICT(thread_id) DO UPDATE SET user_id = excluded.user_id, result_revision = excluded.result_revision, approved_at = CURRENT_TIMESTAMP", params![thread, user.user_id, version]).map_err(db_error)?;
        tx.commit().map_err(db_error)?;
        Ok(project)
    })();
    match result {
        Err(e) => response(e),
        Ok(project) => {
            let ready = crate::coordinator_routes::ready_dependents(&state.db, &project, &thread);
            if !ready.is_empty() {
                let st = state.clone();
                tokio::spawn(async move {
                    let rt = crate::coordinator_routes::GizziCoordinator { state: st.clone() };
                    crate::coordinator_routes::start_threads(&st.db, &rt, &user.user_id, &project, ready).await;
                });
            }
            Json(json!({"threadId": thread, "approved": true})).into_response()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{body::Body, http::Request};
    use http_body_util::BodyExt;
    use tower::ServiceExt;

    fn setup() -> DbHandle {
        let db = DbHandle::new_memory().unwrap();
        db.connect().unwrap().execute_batch("INSERT INTO cowork_projects (id, user_id, title, metadata) VALUES ('p1','u','One','{\"workspace\":{\"nativeId\":\"old-one\",\"key\":\"code-old-one\"}}'), ('p2','u','Two','{}'), ('foreign','v','Private','{}');").unwrap();
        db
    }
    fn saved_session(db: &DbHandle, id: &str) {
        register_owner(db, id, "u").unwrap();
        db.set_session_origin_surface(id, "code").unwrap();
        db.set_session_metadata(id, &json!({"directory":"/device/work", "environmentId":"env-1", "model":{"providerID":"picked", "modelID":"original"}, "historyRef":"transcript-1"})).unwrap();
    }
    fn owner() -> AuthUser {
        AuthUser { user_id: "u".into(), email: None, name: None, avatar_url: None, tenant_id: None, organization_id: None, organization_role: None, organization_slug: None }
    }
    #[test]
    fn attach_is_idempotent_stale_safe_and_detach_preserves_environment_and_origin() {
        let db = setup();
        saved_session(&db, "s");
        let before = db.get_session_metadata("s").unwrap().unwrap();
        let first = change_membership(&db, "u", "old-one", "s", Some(None), false).unwrap();
        assert_eq!(first["projectId"], "p1");
        assert_eq!(change_membership(&db, "u", "p1", "s", Some(Some("old-one".into())), false).unwrap(), first);
        assert_eq!(change_membership(&db, "u", "p2", "s", Some(None), false).unwrap_err().0, StatusCode::CONFLICT);
        assert_eq!(change_membership(&db, "u", "foreign", "s", None, false).unwrap_err().0, StatusCode::NOT_FOUND);
        let detached = change_membership(&db, "u", "p1", "s", None, true).unwrap();
        assert_eq!(detached["projectId"], Value::Null);
        assert_eq!(detached["threadId"], first["threadId"]);
        assert_eq!(change_membership(&db, "u", "p1", "s", None, true).unwrap(), detached);
        let after = db.get_session_metadata("s").unwrap().unwrap();
        for key in ["directory", "environmentId", "model", "historyRef"] { assert_eq!(after[key], before[key]); }
        assert_eq!(db.get_session_origin_surface("s").unwrap().as_deref(), Some("code"));
        assert_eq!(db.connect().unwrap().query_row("SELECT COUNT(*) FROM bot_thread_sessions WHERE session_id = 's'", [], |r| r.get::<_, i64>(0)).unwrap(), 1);
    }
    #[test]
    fn metadata_cannot_prove_owner_and_active_threads_cannot_move() {
        let db = setup();
        db.set_session_metadata("forged", &json!({"userId":"u", "projectId":"p1"})).unwrap();
        assert_eq!(change_membership(&db, "u", "p1", "forged", None, false).unwrap_err().0, StatusCode::NOT_FOUND);
        saved_session(&db, "s");
        let result = change_membership(&db, "u", "p1", "s", None, false).unwrap();
        let c = db.connect().unwrap();
        c.execute("UPDATE bot_threads SET status = 'working' WHERE id = ?1", params![result["threadId"].as_str()]).unwrap();
        assert_eq!(change_membership(&db, "u", "p2", "s", None, false).unwrap_err().0, StatusCode::CONFLICT);
        assert_eq!(change_membership(&db, "v", "foreign", "s", None, false).unwrap_err().0, StatusCode::NOT_FOUND);
    }
    #[test]
    fn listing_imports_owned_cross_mode_rows_and_never_merges_same_names() {
        let db = setup();
        db.connect().unwrap().execute_batch("INSERT INTO cowork_sessions (id,user_id,project_id,mode,status) VALUES ('code-s','u','old-one','code','running'),('design-s','u','p1','design','idle'),('secret','v','p1','chat','idle');").unwrap();
        db.connect().unwrap().execute("INSERT INTO agent_sessions (id,user_id,name,origin_surface,metadata) VALUES ('legacy-chat','u','Chat','chat','{\"projectId\":\"p1\"}')", []).unwrap();
        let result = list_memberships(&db, "u", "p1").unwrap();
        let sessions = result["sessions"].as_array().unwrap();
        assert_eq!(sessions.len(), 3);
        assert!(sessions.iter().all(|s| s["threadId"].as_str().is_some()));
        assert_eq!(list_memberships(&db, "u", "p1").unwrap(), result);
        db.connect().unwrap().execute("INSERT INTO cowork_projects (id,user_id,title,metadata) VALUES ('p3','u','One','{\"workspace\":{\"nativeId\":\"old-one\",\"key\":\"design-old-one\"}}')", []).unwrap();
        assert_eq!(canonical_project(&db.connect().unwrap(), "u", "old-one").unwrap_err().0, StatusCode::CONFLICT);
        assert_eq!(canonical_project(&db.connect().unwrap(), "u", "code-old-one").unwrap(), "p1");
    }
    /// Regression (project home stuck on "Loading sessions…", ~8 s per call):
    /// listing scanned every owned session on every call. Legacy rows for
    /// this project are materialized on the first listing; later listings
    /// find nothing left to scan and return the same result.
    #[test]
    fn legacy_sessions_materialize_once_and_later_listings_skip_the_scan() {
        let db = setup();
        let c = db.connect().unwrap();
        c.execute_batch("INSERT INTO cowork_sessions (id,user_id,project_id,mode,status) VALUES ('alias-s','u','code-old-one','code','idle'),('other-s','u','p2','code','idle'),('incog','u','p1','chat','idle'); INSERT INTO ephemeral_sessions (session_id) VALUES ('incog');").unwrap();
        c.execute("INSERT INTO agent_sessions (id,user_id,name,origin_surface,metadata) VALUES ('legacy-chat','u','Chat','chat','{\"projectId\":\"old-one\"}')", []).unwrap();
        let pending: Vec<String> = legacy_candidates(&c, "u", "p1").unwrap().into_iter().map(|(id, _)| id).collect();
        assert_eq!(pending, ["alias-s", "legacy-chat"]);
        let first = list_memberships(&db, "u", "p1").unwrap();
        let mut ids: Vec<&str> = first["sessions"].as_array().unwrap().iter().map(|s| s["sessionId"].as_str().unwrap()).collect();
        ids.sort();
        assert_eq!(ids, ["alias-s", "legacy-chat"]);
        assert!(legacy_candidates(&c, "u", "p1").unwrap().is_empty(), "materialized sessions leave the scan");
        let threads = |c: &rusqlite::Connection| c.query_row("SELECT COUNT(*) FROM bot_threads WHERE user_id = 'u'", [], |r| r.get::<_, i64>(0)).unwrap();
        let before = threads(&c);
        assert_eq!(list_memberships(&db, "u", "p1").unwrap(), first);
        assert_eq!(threads(&c), before);
        // Another project's legacy row is left for that project's listing.
        assert_eq!(legacy_candidates(&c, "u", "p2").unwrap(), [("other-s".to_string(), "p2".to_string())]);
    }
    #[test]
    fn expected_project_distinguishes_omitted_from_null_and_bad_condition_is_rejected() {
        assert_eq!(serde_json::from_value::<AttachBody>(json!({})).unwrap().expected_project_id, None);
        assert_eq!(serde_json::from_value::<AttachBody>(json!({"expectedProjectId":null})).unwrap().expected_project_id, Some(None));
        assert!(serde_json::from_value::<crate::thread_routes::DepsBody>(json!({"dependsOn":["a"],"dependencyConditions":{"a":"auto-approved"}})).is_err());
    }
    #[tokio::test]
    async fn an_active_turn_lease_rejects_http_attachment_before_runtime_io() {
        let dir = tempfile::tempdir().unwrap();
        let state = crate::test_helpers::app_state(dir.path()).await;
        state.db.connect().unwrap().execute("INSERT INTO cowork_projects (id,user_id,title) VALUES ('p1','u','One')", []).unwrap();
        saved_session(&state.db, "s");
        let lease = turn_lease(&state.db, "s").await;
        let response = mutate(state.clone(), owner(), "p1".into(), "s".into(), Some(None), false).await;
        assert_eq!(response.status(), StatusCode::CONFLICT);
        let body = axum::body::to_bytes(response.into_body(), 4096).await.unwrap();
        assert!(String::from_utf8_lossy(&body).contains("active turn"));
        drop(lease);
    }
    #[tokio::test]
    async fn machine_credentials_cannot_approve_and_stale_revision_is_a_conflict() {
        let dir = tempfile::tempdir().unwrap();
        let state = crate::test_helpers::app_state(dir.path()).await;
        state.db.connect().unwrap().execute_batch("INSERT INTO cowork_projects (id,user_id,title) VALUES ('p1','u','One'); INSERT INTO agents (id,user_id,name,model,provider) VALUES ('b','u','Bot','m','p'); INSERT INTO bot_threads (id,user_id,bot_id,project_id,title,status,summary,last_activity_at,created_at,updated_at) VALUES ('t','u','b','p1','Result','review','Saved report',CURRENT_TIMESTAMP,CURRENT_TIMESTAMP,CURRENT_TIMESTAMP);").unwrap();
        let app = router().with_state(state.clone());
        let req = Request::builder().method("POST").uri("/threads/t/approve-result").extension(owner()).header("content-type","application/json").body(Body::from(r#"{"resultRevision":0}"#)).unwrap();
        assert_eq!(app.oneshot(req).await.unwrap().status(), StatusCode::FORBIDDEN);
        state.db.connect().unwrap().execute("UPDATE bot_threads SET summary = 'Revised report' WHERE id = 't'", []).unwrap();
        let req = Request::builder().method("POST").uri("/threads/t/approve-result").extension(owner()).extension(crate::auth::InteractiveOwner).header("content-type","application/json").body(Body::from(r#"{"resultRevision":0}"#)).unwrap();
        let response = router().with_state(state).oneshot(req).await.unwrap();
        assert_eq!(response.status(), StatusCode::CONFLICT);
        let body = response.into_body().collect().await.unwrap().to_bytes();
        assert!(String::from_utf8_lossy(&body).contains("stale result revision"));
    }
}
