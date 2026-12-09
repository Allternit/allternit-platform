//! Trash: hold → Undo → Recently deleted (30 days) → purge
//! (Projects redesign, `handoffs/projects-redesign-2026-12-07/CONTRACT.md` §1).
//!
//! Every undoable `DELETE` route records one `trash_items` row (V340) through
//! [`put`] and answers with [`Stamp`]. Two ways a row leaves the lists:
//! - **soft**: tables that already had a `deleted_at` column (`bb_projects`,
//!   `bb_threads`, `content_artifacts`) set it and every reader filters on it;
//! - **moved**: every other kind moves its rows into the ledger as JSON
//!   ([`take_rows`]), so none of the hundreds of readers of `agents`,
//!   `cowork_projects`, … can show a deleted item.
//!
//! Restore replays the `undo` ops. Purge (now, empty trash, or the hourly
//! task once `purge_at` passes) deletes the soft rows and their child rows,
//! removes `blobs` and runs `hooks` (side effects that can't be undone, held
//! back until purge: deleting the engine's session, revoking a bot mailbox).
//!
//! GET    /trash?kind=&cursor=            the caller's trash, newest first
//! POST   /trash/:kind/:id/restore        restore (any time before purge)
//! DELETE /trash/:kind/:id                purge now
//! DELETE /trash                          empty the caller's trash

use std::sync::Arc;

use axum::{
    extract::{Path, Query, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::{delete, get, post},
    Extension, Json, Router,
};
use chrono::{DateTime, Duration, SecondsFormat, Utc};
use rusqlite::{params, params_from_iter, types::Value as Sql, Connection, OptionalExtension, TransactionBehavior};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use tracing::{info, warn};

use crate::auth::AuthUser;
use crate::account_sync::{AccountCloud, SignedAccountCloud};
use crate::db::DbHandle;
use crate::AppState;

// One short deletion exclusion per DB. Existing turn leases, thread creation
// and local scheduler execution hold its read side. Deletion never waits for
// live work: try_write returns 409 and leaves the item visible.
fn activity_lock(db: &DbHandle) -> Arc<tokio::sync::RwLock<()>> {
    static LOCKS: std::sync::OnceLock<std::sync::Mutex<std::collections::HashMap<std::path::PathBuf, Arc<tokio::sync::RwLock<()>>>>> = std::sync::OnceLock::new();
    LOCKS.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner())
        .entry(db.path().to_path_buf()).or_default().clone()
}

pub(crate) async fn activity_lease(db: &DbHandle) -> tokio::sync::OwnedRwLockReadGuard<()> {
    activity_lock(db).read_owned().await
}

pub(crate) fn try_activity_lease(db: &DbHandle) -> Option<tokio::sync::OwnedRwLockReadGuard<()>> {
    activity_lock(db).try_read_owned().ok()
}

pub(crate) fn ensure_session_live(db: &DbHandle, session: &str) -> Result<(), String> {
    let c = db.connect().map_err(|_| "Could not establish session visibility".to_string())?;
    if is_trashed(&c, &["session", "chat"], session) {
        return Err("Session is in Recently deleted".into());
    }
    let raw: Option<String> = c.query_row("SELECT metadata FROM session_metadata WHERE session_id = ?1", [session], |r| r.get(0)).optional().map_err(|e| e.to_string())?;
    if let Some(raw) = raw {
        let meta: Value = serde_json::from_str(&raw).map_err(|_| "Session metadata is unreadable".to_string())?;
        for key in ["botCanonicalFor", "botThreadOf", "botId", "agentId"] {
            if meta[key].as_str().is_some_and(|bot| is_trashed(&c, &["bot"], bot)) { return Err("The session's bot is in Recently deleted".into()); }
        }
        for key in ["projectId", "project_id", "backendProjectId"] {
            if meta[key].as_str().is_some_and(|project| is_trashed(&c, &["project"], project)) { return Err("The session's project is in Recently deleted".into()); }
        }
    }
    let project: Option<String> = c.query_row("SELECT project_id FROM project_session_memberships WHERE session_id = ?1", [session], |r| r.get(0)).optional().map_err(|e| e.to_string())?.flatten();
    if project.as_deref().is_some_and(|p| is_trashed(&c, &["project"], p)) { return Err("The session's project is in Recently deleted".into()); }
    Ok(())
}

type Proofs = std::collections::HashMap<(std::path::PathBuf, String), std::time::Instant>;
fn deletion_proofs() -> &'static std::sync::Mutex<Proofs> {
    static PROOFS: std::sync::OnceLock<std::sync::Mutex<Proofs>> = std::sync::OnceLock::new();
    PROOFS.get_or_init(Default::default)
}

pub(crate) struct QuietDelete {
    proof_keys: Vec<(std::path::PathBuf, String)>,
    _activity: tokio::sync::OwnedRwLockWriteGuard<()>,
    _engine_holds: Vec<crate::agent_session_routes::EngineMembershipHold>,
}

impl Drop for QuietDelete {
    fn drop(&mut self) {
        let mut proofs = deletion_proofs().lock().unwrap_or_else(|e| e.into_inner());
        for key in &self.proof_keys { proofs.remove(key); }
    }
}

pub(crate) fn stop_unconfirmed(message: impl Into<String>) -> Response {
    err(StatusCode::CONFLICT, "stop_unconfirmed", message)
}

/// Refuse live/unknown work instead of hiding it. No abort or restart is
/// implied by a failed delete. The engine's atomic idle holds protect direct
/// engine turns as well as the runtime's own turn exclusion.
pub(crate) async fn quiet_delete(db: &DbHandle, owner: &str, store: &str, id: &str) -> Result<QuietDelete, String> {
    let activity = activity_lock(db).try_write_owned().map_err(|_| "Work is running on this computer. Stop it before deleting.".to_string())?;
    let sessions = {
        let c = db.connect().map_err(|e| e.to_string())?;
        if store != "engine" {
            let owned: bool = if store == "bb_threads" {
                c.query_row("SELECT EXISTS(SELECT 1 FROM bb_threads t JOIN bb_projects p ON p.id = t.project_id WHERE t.id = ?1 AND p.user_id = ?2)", params![id, owner], |r| r.get(0))
            } else {
                // store is a code constant supplied by the delete handler.
                c.query_row(&format!("SELECT EXISTS(SELECT 1 FROM {store} WHERE id = ?1 AND user_id = ?2)"), params![id, owner], |r| r.get(0))
            }.map_err(|e| e.to_string())?;
            if !owned { return Err("Owned item was not found; delete was refused.".into()); }
        }
        if store == "bb_threads" {
            return Err("BB thread engine idle proof is unavailable; delete was refused.".into());
        }
        if store == "bb_projects" {
            let children: bool = c.query_row("SELECT EXISTS(SELECT 1 FROM bb_threads WHERE project_id = ?1 AND deleted_at IS NULL)", [id], |r| r.get(0)).map_err(|e| e.to_string())?;
            if children { return Err("BB child-thread idle proof is unavailable; delete was refused.".into()); }
        }
        let mut sessions = std::collections::BTreeSet::new();
        let mut bots = std::collections::HashSet::new();
        if store == "agents" { bots.insert(id.to_string()); }
        if store == "cowork_projects" {
            let mut q = c.prepare("SELECT id FROM agents WHERE user_id = ?1 AND parent_agent_id = ?2 UNION SELECT bot_id FROM project_bots WHERE project_id = ?3").map_err(|e| e.to_string())?;
            let rows = q.query_map(params![owner, format!("project-worker-{id}"), id], |r| r.get::<_, String>(0)).map_err(|e| e.to_string())?;
            for row in rows { bots.insert(row.map_err(|e| e.to_string())?); }
        }
        if store == "engine" {
            crate::project_session_routes::owned_session(&c, owner, id).map_err(|(_, e)| e.to_string())?;
            sessions.insert(id.to_string());
        }
        let mut q = c.prepare("SELECT id, bot_id, project_id, current_session_id FROM bot_threads WHERE user_id = ?1").map_err(|e| e.to_string())?;
        let rows = q.query_map([owner], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, Option<String>>(2)?, r.get::<_, Option<String>>(3)?))).map_err(|e| e.to_string())?;
        for row in rows {
            let (thread, bot, project, current) = row.map_err(|e| e.to_string())?;
            if (store == "bot_threads" && thread == id) || bots.contains(&bot) || (store == "cowork_projects" && project.as_deref() == Some(id)) {
                if let Some(current) = current { sessions.insert(current); }
                let mut generations = c.prepare("SELECT session_id FROM bot_thread_sessions WHERE thread_id = ?1").map_err(|e| e.to_string())?;
                for sid in generations.query_map([thread], |r| r.get::<_, String>(0)).map_err(|e| e.to_string())? { sessions.insert(sid.map_err(|e| e.to_string())?); }
            }
        }
        // Plain project chats and older bot sessions may not have a thread yet.
        let mut q = c.prepare("SELECT session_id, metadata FROM session_metadata").map_err(|e| e.to_string())?;
        let rows = q.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))).map_err(|e| e.to_string())?;
        for row in rows {
            let (sid, raw) = row.map_err(|e| e.to_string())?;
            let meta: Value = serde_json::from_str(&raw).map_err(|_| "Session metadata is unreadable; stop cannot be confirmed".to_string())?;
            let bot_match = ["botCanonicalFor", "botThreadOf", "botId", "agentId"].iter().any(|k| meta[*k].as_str().is_some_and(|b| bots.contains(b)));
            let project_match = store == "cowork_projects" && ["projectId", "project_id", "backendProjectId"].iter().any(|k| meta[*k] == id);
            if bot_match || project_match { sessions.insert(sid); }
        }
        let mut q = c.prepare("SELECT session_id FROM project_session_memberships WHERE user_id = ?1 AND project_id = ?2").map_err(|e| e.to_string())?;
        if store == "cowork_projects" {
            for sid in q.query_map(params![owner, id], |r| r.get::<_, String>(0)).map_err(|e| e.to_string())? { sessions.insert(sid.map_err(|e| e.to_string())?); }
        }
        let mut q = c.prepare("SELECT id, project_id, status, metadata FROM cowork_sessions WHERE user_id = ?1").map_err(|e| e.to_string())?;
        let rows = q.query_map([owner], |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?, r.get::<_, String>(2)?, r.get::<_, Option<String>>(3)?))).map_err(|e| e.to_string())?;
        for row in rows {
            let (sid, project, status, raw) = row.map_err(|e| e.to_string())?;
            if (store == "cowork_sessions" && sid == id) || (store == "cowork_projects" && project.as_deref() == Some(id)) {
                let meta: Value = serde_json::from_str(raw.as_deref().unwrap_or("{}")).map_err(|_| "Session metadata is unreadable".to_string())?;
                if let Some(native) = meta["a_native_session_id"].as_str() { sessions.insert(native.to_string()); }
                else if !matches!(status.as_str(), "completed" | "done" | "failed" | "cancelled" | "archived") { return Err("A Cowork run has no confirmed idle engine session. Stop it before deleting.".into()); }
            }
        }
        let mut q = c.prepare("SELECT id, agent_id, metadata FROM agent_sessions WHERE user_id = ?1").map_err(|e| e.to_string())?;
        let rows = q.query_map([owner], |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?, r.get::<_, Option<String>>(2)?))).map_err(|e| e.to_string())?;
        for row in rows {
            let (sid, bot, raw) = row.map_err(|e| e.to_string())?;
            let meta: Value = serde_json::from_str(raw.as_deref().unwrap_or("{}")).map_err(|_| "Session metadata is unreadable".to_string())?;
            let affected = bot.as_ref().is_some_and(|b| bots.contains(b)) || (store == "cowork_projects" && ["projectId", "project_id", "backendProjectId"].iter().any(|k| meta[*k] == id));
            if affected { sessions.insert(sid); }
        }
        let mut q = c.prepare("SELECT id, agent_id, status, metadata FROM beta_sessions WHERE user_id = ?1").map_err(|e| e.to_string())?;
        let rows = q.query_map([owner], |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?, r.get::<_, String>(2)?, r.get::<_, String>(3)?))).map_err(|e| e.to_string())?;
        for row in rows {
            let (sid, bot, status, raw) = row.map_err(|e| e.to_string())?;
            let meta: Value = serde_json::from_str(&raw).map_err(|_| "Session metadata is unreadable".to_string())?;
            let affected = (store == "beta_sessions" && sid == id) || bot.as_ref().is_some_and(|b| bots.contains(b)) || (store == "cowork_projects" && ["projectId", "project_id"].iter().any(|k| meta[*k] == id));
            if affected {
                // An archived flag is not a cancellation receipt, so status
                // alone never proves the engine stopped. What does: no
                // `beta_work_tasks` row of this session is still queued,
                // leased or running (the session worker and external
                // `/beta/work` workers only drive non-terminal tasks), and
                // the Gizzi session that served earlier turns
                // (`metadata.gizzi_session_id`, see `session_worker`) gets an
                // idle hold below like every other engine session. A session
                // that never ran has neither and deletes at once. Train fix:
                // the guard used to refuse every managed session, so a
                // stopped or archived one could never be deleted.
                let _ = status;
                let pending: bool = c.query_row(
                    "SELECT EXISTS(SELECT 1 FROM beta_work_tasks WHERE session_id = ?1 AND status NOT IN ('succeeded', 'failed', 'cancelled'))",
                    [&sid], |r| r.get(0)).map_err(|e| e.to_string())?;
                if pending { return Err("A managed-session run is queued or running. Interrupt it before deleting.".into()); }
                if let Some(native) = meta["gizzi_session_id"].as_str().filter(|s| !s.is_empty()) { sessions.insert(native.to_string()); }
            }
        }
        // Durable/cloud schedulers do not share a local idle hold. Refuse
        // affected active jobs; do not leave them invisible behind a bot/project.
        let mut q = c.prepare("SELECT id, agent_id, status, gizzi_job_id, config FROM routines WHERE user_id = ?1").map_err(|e| e.to_string())?;
        let rows = q.query_map([owner], |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?, r.get::<_, String>(2)?, r.get::<_, Option<String>>(3)?, r.get::<_, String>(4)?))).map_err(|e| e.to_string())?;
        for row in rows {
            let (routine, bot, status, remote, raw) = row.map_err(|e| e.to_string())?;
            let config: Value = serde_json::from_str(&raw).map_err(|_| "Routine configuration is unreadable".to_string())?;
            let affected = (store == "routines" && routine == id) || bot.as_ref().is_some_and(|b| bots.contains(b)) || (store == "cowork_projects" && crate::automation_routes::delivery_project(&config) == Some(id));
            if affected && (remote.is_some() || (store != "routines" && status == "active")) { return Err("Pause the affected scheduled jobs on their owning runtime before deleting.".into()); }
            if affected {
                let running: bool = c.query_row("SELECT EXISTS(SELECT 1 FROM routine_runs WHERE routine_id = ?1 AND status = 'running')", [&routine], |r| r.get(0)).map_err(|e| e.to_string())?;
                if running || crate::routine_local_scheduler::live_run(&routine).is_some() { return Err("A routine run is still active. Stop it before deleting.".into()); }
            }
        }
        if matches!(store, "agents" | "cowork_projects") {
            let mut q = c.prepare("SELECT id, agent_id, status, gizzi_job_id, config FROM loops WHERE user_id = ?1").map_err(|e| e.to_string())?;
            let rows = q.query_map([owner], |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?, r.get::<_, String>(2)?, r.get::<_, Option<String>>(3)?, r.get::<_, String>(4)?))).map_err(|e| e.to_string())?;
            for row in rows {
                let (loop_id, bot, status, remote, raw) = row.map_err(|e| e.to_string())?;
                let config: Value = serde_json::from_str(&raw).map_err(|_| "Loop configuration is unreadable".to_string())?;
                let affected = bot.as_ref().is_some_and(|b| bots.contains(b)) || (store == "cowork_projects" && crate::automation_routes::delivery_project(&config) == Some(id));
                if affected && (remote.is_some() || status == "active") { return Err("Pause the affected loop jobs on their owning runtime before deleting.".into()); }
                if affected {
                    let running: bool = c.query_row("SELECT EXISTS(SELECT 1 FROM loop_runs WHERE routine_id = ?1 AND status = 'running')", [&loop_id], |r| r.get(0)).map_err(|e| e.to_string())?;
                    if running || crate::routine_local_scheduler::live_run(&loop_id).is_some() { return Err("A loop run is still active. Stop it before deleting.".into()); }
                }
            }
        }
        if store == "cowork_routines" { return Err("Queued Cowork routine work has no confirmed cancellation receipt; delete was refused.".into()); }
        if matches!(store, "agents" | "cowork_projects") {
            let queued: bool = c.query_row("SELECT EXISTS(SELECT 1 FROM cowork_routines WHERE user_id = ?1)", [owner], |r| r.get(0)).map_err(|e| e.to_string())?;
            if queued { return Err("Cowork scheduler work cannot be proven stopped for this owner; delete was refused.".into()); }
        }
        for session in &sessions {
            crate::project_session_routes::owned_session(&c, owner, session).map_err(|(_, e)| e.to_string())?;
        }
        sessions
    };
    // Existing engine holds last 15s. Bound gathering to 5s and require a
    // still-fresh proof at the actual ledger write, not only at preflight.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    let (holds, sessions) = tokio::time::timeout(std::time::Duration::from_secs(5), async {
        let mut holds = Vec::new();
        let mut seen = std::collections::BTreeSet::new();
        let mut pending: std::collections::VecDeque<_> = sessions.into_iter().collect();
        while let Some(session) = pending.pop_front() {
            if !seen.insert(session.clone()) { continue; }
            let (hold, children) = crate::agent_session_routes::quiesce_for_trash(db, &session).await?;
            holds.push(hold);
            // Walk the real child sessions as well as the engine's truncated
            // nested task tree; unseen deeper work cannot be assumed idle.
            for child in children { if !seen.contains(&child) { pending.push_back(child); } }
        }
        Ok::<_, String>((holds, seen))
    }).await.map_err(|_| "Could not establish all idle holds in time; delete was refused.".to_string())??;
    let proof_keys: Vec<_> = sessions.into_iter().map(|sid| (db.path().to_path_buf(), sid)).collect();
    {
        let mut proofs = deletion_proofs().lock().unwrap_or_else(|e| e.into_inner());
        for key in &proof_keys { proofs.insert(key.clone(), deadline); }
    }
    Ok(QuietDelete { proof_keys, _activity: activity, _engine_holds: holds })
}

/// How long the client shows "Deleted · Undo".
pub const UNDO_SECS: i64 = 10;
/// How long an item stays in Recently deleted.
pub const KEEP_DAYS: i64 = 30;
const PAGE: i64 = 50;

/// Kinds a client may name in `/trash/:kind/...` and `?kind=`. `space` is
/// recorded by the spaces routes (CONTRACT §2).
pub const KINDS: &[&str] = &[
    "project", "thread", "session", "chat", "bot", "file", "artifact", "routine", "template",
    "pad_tile_template", "space",
];

/// One step that undoes part of a delete.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Undo {
    /// A deleted row, put back by `INSERT` (`INSERT OR REPLACE` when `replace`).
    Row {
        table: String,
        row: Map<String, Value>,
        #[serde(default)]
        replace: bool,
    },
    /// A column the delete changed on a row that stays, put back by `UPDATE`.
    Set { table: String, key: String, id: Value, column: String, value: Value },
    /// A soft-deleted row: restore clears `deleted_at`, purge deletes the row
    /// and the rows of tables whose foreign key points at it.
    Soft { table: String, key: String, id: Value },
}

/// Side effects held back until purge.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "hook", rename_all = "snake_case")]
pub enum Hook {
    /// Delete the engine (gizzi) session and its local leftovers.
    GizziSession { session_id: String },
    /// Revoke the bot's email mailbox.
    AgentMailbox { agent_id: String },
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Parent {
    pub kind: String,
    pub id: String,
    pub name: String,
}

/// What a delete records.
#[derive(Debug, Clone, Default)]
pub struct Entry {
    pub kind: String,
    pub id: String,
    pub owner: String,
    pub name: String,
    pub parent: Option<Parent>,
    pub undo: Vec<Undo>,
    pub blobs: Vec<String>,
    pub hooks: Vec<Hook>,
}

/// `DELETE` response body for every undoable kind.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Stamp {
    pub id: String,
    pub kind: String,
    pub name: String,
    pub deleted_at: String,
    pub undo_until: String,
    pub purge_at: String,
}

impl IntoResponse for Stamp {
    fn into_response(self) -> Response {
        (StatusCode::OK, Json(self)).into_response()
    }
}

fn ts(t: DateTime<Utc>) -> String {
    t.to_rfc3339_opts(SecondsFormat::Millis, true)
}

/// Milliseconds since the epoch, for tables that store `deleted_at` that way.
pub fn now_ms() -> i64 {
    Utc::now().timestamp_millis()
}

/// Record `entry` in the ledger. Call it in the same transaction as the delete.
/// Deleting the same item twice keeps the first time (and merges nothing).
pub fn put(conn: &Connection, entry: Entry) -> rusqlite::Result<Stamp> {
    put_at(conn, entry, Utc::now())
}

pub fn put_at(conn: &Connection, entry: Entry, at: DateTime<Utc>) -> rusqlite::Result<Stamp> {
    let mut entry = entry;
    for op in &mut entry.undo {
        if let Undo::Row { table, row, .. } = op {
            if table == "routines" { row.insert("status".into(), json!("paused")); }
            if table == "cowork_routines" { row.insert("enabled".into(), json!(0)); }
        }
    }
    for op in &entry.undo {
        if let Undo::Row { table, row, .. } = op {
            if table == "session_files" {
                if let Some(path) = row.get("storage_path").and_then(Value::as_str) {
                    if !entry.blobs.iter().any(|p| p == path) { entry.blobs.push(path.into()); }
                }
            }
            if table == "cowork_sessions" {
                let meta: Value = row.get("metadata").and_then(Value::as_str).and_then(|raw| serde_json::from_str(raw).ok()).unwrap_or(Value::Null);
                if let Some(native) = meta["a_native_session_id"].as_str() {
                    let hook = Hook::GizziSession { session_id: native.to_string() };
                    if !entry.hooks.contains(&hook) { entry.hooks.push(hook); }
                }
            }
            if table == "bot_thread_sessions" || table == "bot_threads" {
                let key = if table == "bot_threads" { "current_session_id" } else { "session_id" };
                if let Some(session_id) = row.get(key).and_then(Value::as_str) {
                    let hook = Hook::GizziSession { session_id: session_id.into() };
                    if !entry.hooks.contains(&hook) { entry.hooks.push(hook); }
                }
            }
        }
    }
    if matches!(entry.kind.as_str(), "project" | "bot" | "thread" | "session" | "chat") {
        if let Some(path) = conn.path() {
            let proofs = deletion_proofs().lock().unwrap_or_else(|e| e.into_inner());
            for ((db_path, sid), deadline) in proofs.iter() {
                if db_path == std::path::Path::new(path) {
                    if *deadline <= std::time::Instant::now() { return Err(rusqlite::Error::InvalidQuery); }
                    let hook = Hook::GizziSession { session_id: sid.clone() };
                    if !entry.hooks.contains(&hook) { entry.hooks.push(hook); }
                }
            }
            // Every engine-session hook must still be covered, including
            // sessions discovered in a snapshot after preflight.
            for hook in &entry.hooks {
                if let Hook::GizziSession { session_id } = hook {
                    let key = (std::path::PathBuf::from(path), session_id.clone());
                    if !proofs.get(&key).is_some_and(|deadline| *deadline > std::time::Instant::now()) {
                        return Err(rusqlite::Error::InvalidQuery);
                    }
                }
            }
        }
    }
    let purge = at + Duration::days(KEEP_DAYS);
    conn.execute(
        "INSERT OR IGNORE INTO trash_items
            (kind, item_id, owner_id, name, parent_kind, parent_id, parent_name,
             deleted_at, deleted_by, purge_at, undo, blobs, hooks)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?3, ?9, ?10, ?11, ?12)",
        params![
            entry.kind,
            entry.id,
            entry.owner,
            entry.name,
            entry.parent.as_ref().map(|p| p.kind.clone()),
            entry.parent.as_ref().map(|p| p.id.clone()),
            entry.parent.as_ref().map(|p| p.name.clone()),
            ts(at),
            ts(purge),
            enc(&entry.undo),
            enc(&entry.blobs),
            enc(&entry.hooks),
        ],
    )?;
    let (name, deleted_at, purge_at): (String, String, String) = conn.query_row(
        "SELECT name, deleted_at, purge_at FROM trash_items WHERE kind = ?1 AND item_id = ?2 AND owner_id = ?3",
        params![entry.kind, entry.id, entry.owner],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
    )?;
    let undo_until = DateTime::parse_from_rfc3339(&deleted_at)
        .map(|d| ts(d.with_timezone(&Utc) + Duration::seconds(UNDO_SECS)))
        .unwrap_or_else(|_| deleted_at.clone());
    Ok(Stamp { id: entry.id, kind: entry.kind, name, deleted_at, undo_until, purge_at })
}

fn enc<T: Serialize>(v: &T) -> String {
    serde_json::to_string(v).unwrap_or_else(|_| "[]".into())
}

/// True when the item is in the caller's trash (used by routes whose rows
/// live outside this database, e.g. engine sessions).
pub fn is_trashed(conn: &Connection, kinds: &[&str], id: &str) -> bool {
    trashed_ids(conn, kinds).contains(id)
}

/// Includes engine sessions stored beneath trashed bots/projects. The engine
/// still owns their data until purge; they must not reappear in history.
pub fn trashed_ids(conn: &Connection, kinds: &[&str]) -> std::collections::HashSet<String> {
    let mut out = std::collections::HashSet::new();
    if let Ok(mut stmt) = conn.prepare("SELECT kind, item_id, undo, hooks FROM trash_items") {
        if let Ok(rows) = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get::<_, String>(3)?))) {
            for row in rows.flatten() {
                if kinds.contains(&row.0.as_str()) { out.insert(row.1); }
                if kinds.iter().any(|k| matches!(*k, "session" | "chat")) {
                    if let Ok(hooks) = serde_json::from_str::<Vec<Hook>>(&row.3) {
                        for hook in hooks {
                            if let Hook::GizziSession { session_id } = hook { out.insert(session_id); }
                        }
                    }
                    if let Ok(ops) = serde_json::from_str::<Vec<Undo>>(&row.2) {
                        for op in ops {
                            if let Undo::Row { table, row, .. } = op {
                                let key = match table.as_str() {
                                    "bot_thread_sessions" | "project_session_memberships" => "session_id",
                                    "bot_threads" => "current_session_id",
                                    "cowork_sessions" | "agent_sessions" => "id",
                                    _ => continue,
                                };
                                if let Some(id) = row.get(key).and_then(Value::as_str) { out.insert(id.into()); }
                            }
                        }
                    }
                }
            }
        }
    }
    out
}

// ─── Moving rows ──────────────────────────────────────────────────────────────

fn to_json(v: Sql) -> Value {
    use base64::{engine::general_purpose::STANDARD, Engine as _};
    match v {
        Sql::Null => Value::Null,
        Sql::Integer(i) => json!(i),
        Sql::Real(f) => json!(f),
        Sql::Text(s) => Value::String(s),
        Sql::Blob(b) => json!({ "$b64": STANDARD.encode(b) }),
    }
}

fn to_sql(v: &Value) -> Sql {
    use base64::{engine::general_purpose::STANDARD, Engine as _};
    match v {
        Value::Null => Sql::Null,
        Value::Bool(b) => Sql::Integer(*b as i64),
        Value::Number(n) => n.as_i64().map(Sql::Integer).unwrap_or_else(|| Sql::Real(n.as_f64().unwrap_or(0.0))),
        Value::String(s) => Sql::Text(s.clone()),
        Value::Object(o) if o.len() == 1 && o.contains_key("$b64") => o["$b64"]
            .as_str()
            .and_then(|s| STANDARD.decode(s).ok())
            .map(Sql::Blob)
            .unwrap_or(Sql::Null),
        other => Sql::Text(other.to_string()),
    }
}

fn columns(conn: &Connection, table: &str) -> rusqlite::Result<Vec<String>> {
    let mut stmt = conn.prepare("SELECT name FROM pragma_table_info(?1)")?;
    let cols = stmt.query_map([table], |r| r.get::<_, String>(0))?.collect::<Result<Vec<_>, _>>()?;
    Ok(cols)
}

fn has_table(conn: &Connection, table: &str) -> bool {
    conn.query_row("SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1", [table], |_| Ok(()))
        .optional()
        .ok()
        .flatten()
        .is_some()
}

/// Read the rows `WHERE <filter>` from `table` as [`Undo::Row`]s, then delete
/// them. `table` and `filter` are code constants, never client input. A
/// missing table yields nothing (older databases).
pub fn take_rows<P: rusqlite::Params + Clone>(
    conn: &Connection,
    table: &str,
    filter: &str,
    args: P,
) -> rusqlite::Result<Vec<Undo>> {
    if !has_table(conn, table) {
        return Ok(Vec::new());
    }
    let rows = read_rows(conn, table, filter, args.clone())?;
    conn.execute(&format!("DELETE FROM {table} WHERE {filter}"), args)?;
    Ok(rows
        .into_iter()
        .map(|row| Undo::Row { table: table.to_string(), row, replace: false })
        .collect())
}

/// Move a root and its declared CASCADE children, preserving parent-first
/// restore order even when SQLite foreign-key enforcement is enabled later.
/// Foreign keys with SET NULL/RESTRICT are references, not owned children.
pub fn take_tree<P: rusqlite::Params>(conn: &Connection, table: &str, filter: &str, args: P) -> rusqlite::Result<Vec<Undo>> {
    fn visit(conn: &Connection, table: &str, row: Map<String, Value>, rows: &mut Vec<(String, Map<String, Value>)>, seen: &mut std::collections::HashSet<String>) -> rusqlite::Result<()> {
        let identity = format!("{table}:{}", Value::Object(row.clone()));
        if !seen.insert(identity) { return Ok(()); }
        rows.push((table.to_string(), row.clone()));
        let mut stmt = conn.prepare("SELECT name FROM sqlite_master WHERE type = 'table'")?;
        let tables = stmt.query_map([], |r| r.get::<_, String>(0))?.collect::<Result<Vec<_>, _>>()?;
        for child in tables {
            let mut fk = conn.prepare("SELECT \"from\", \"to\" FROM pragma_foreign_key_list(?1) WHERE \"table\" = ?2 AND on_delete = 'CASCADE'")?;
            let refs = fk.query_map(params![child, table], |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?)))?.collect::<Result<Vec<_>, _>>()?;
            for (from, to) in refs {
                let key = match to {
                    Some(k) => k,
                    None => conn.query_row("SELECT name FROM pragma_table_info(?1) WHERE pk = 1", [table], |r| r.get(0))?,
                };
                let Some(value) = row.get(&key).filter(|v| !v.is_null()) else { continue };
                for child_row in read_rows(conn, &child, &format!("\"{from}\" = ?1"), params![to_sql(value)])? {
                    visit(conn, &child, child_row, rows, seen)?;
                }
            }
        }
        Ok(())
    }
    let mut rows = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for row in read_rows(conn, table, filter, args)? {
        visit(conn, table, row, &mut rows, &mut seen)?;
    }
    for (table, row) in rows.iter().rev() {
        let filter = row.keys().enumerate().map(|(i, key)| format!("\"{key}\" IS ?{}", i + 1)).collect::<Vec<_>>().join(" AND ");
        conn.execute(&format!("DELETE FROM \"{table}\" WHERE {filter}"), params_from_iter(row.values().map(to_sql)))?;
    }
    Ok(rows.into_iter().map(|(table, row)| Undo::Row { table, row, replace: false }).collect())
}

/// BB already has tombstone columns. A project's live threads share its
/// timestamp; earlier independent thread deletions are deliberately untouched.
pub fn soft_bb(conn: &Connection, owner: &str, kind: &str, id: &str) -> rusqlite::Result<Option<Stamp>> {
    let tx = rusqlite::Transaction::new_unchecked(conn, TransactionBehavior::Immediate)?;
    let at = Utc::now();
    let millis = at.timestamp_millis();
    let (table, name, parent) = if kind == "project" {
        let name = tx.query_row("SELECT name FROM bb_projects WHERE id = ?1 AND user_id = ?2 AND deleted_at IS NULL", params![id, owner], |r| r.get::<_, String>(0)).optional()?;
        let Some(name) = name else { return Ok(None) };
        ("bb_projects", name, None)
    } else {
        let meta = tx.query_row("SELECT COALESCE(t.title, t.title_fallback, ''), p.id, p.name FROM bb_threads t JOIN bb_projects p ON p.id = t.project_id WHERE t.id = ?1 AND p.user_id = ?2 AND t.deleted_at IS NULL AND p.deleted_at IS NULL", params![id, owner], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?))).optional()?;
        let Some((name, project, project_name)) = meta else { return Ok(None) };
        ("bb_threads", name, Some(Parent { kind: "project".into(), id: project, name: project_name }))
    };
    let mut undo = vec![Undo::Soft { table: table.into(), key: "id".into(), id: json!(id) }];
    if kind == "project" {
        let mut stmt = tx.prepare("SELECT id FROM bb_threads WHERE project_id = ?1 AND deleted_at IS NULL")?;
        let children = stmt.query_map([id], |r| r.get::<_, String>(0))?.collect::<Result<Vec<_>, _>>()?;
        drop(stmt);
        for child in children {
            tx.execute("UPDATE bb_threads SET deleted_at = ?1, deleted_by = ?2 WHERE id = ?3", params![millis, owner, child])?;
            undo.push(Undo::Soft { table: "bb_threads".into(), key: "id".into(), id: json!(child) });
        }
    }
    tx.execute(&format!("UPDATE {table} SET deleted_at = ?1, deleted_by = ?2 WHERE id = ?3"), params![millis, owner, id])?;
    let stamp = put_at(&tx, Entry { kind: kind.into(), id: id.into(), owner: owner.into(), name, parent, undo, ..Default::default() }, at)?;
    tx.commit()?;
    Ok(Some(stamp))
}

/// Convenience for an owner-scoped table without external delete effects.
/// Callers supply code constants for table/owner/name columns.
pub fn move_owned(conn: &Connection, owner: &str, kind: &str, id: &str, table: &str, owner_column: &str, name_column: &str) -> rusqlite::Result<Option<Stamp>> {
    let tx = rusqlite::Transaction::new_unchecked(conn, TransactionBehavior::Immediate)?;
    let mut undo = take_tree(&tx, table, &format!("id = ?1 AND {owner_column} = ?2"), params![id, owner])?;
    let Some(Undo::Row { row, .. }) = undo.first() else { return Ok(None) };
    let raw_name = row.get(name_column).and_then(Value::as_str).unwrap_or_default();
    let name = if matches!(name_column, "template" | "doc_json") {
        serde_json::from_str::<Value>(raw_name).ok().and_then(|v| {
            v.get("name").or_else(|| v.get("team").and_then(|t| t.get("name"))).and_then(Value::as_str).map(str::to_string)
        }).unwrap_or_else(|| "Template".into())
    } else { raw_name.to_string() };
    let parent = if table == "bot_threads" {
        let project = row.get("project_id").and_then(Value::as_str);
        let bot = row.get("bot_id").and_then(Value::as_str);
        let target = project.map(|id| ("project", "cowork_projects", "title", id))
            .or_else(|| bot.map(|id| ("bot", "agents", "name", id)));
        match target {
            Some((kind, table, column, id)) => tx.query_row(&format!("SELECT {column} FROM {table} WHERE id = ?1 AND user_id = ?2"), params![id, owner], |r| r.get::<_, String>(0)).optional()?
                .map(|name| Parent { kind: kind.into(), id: id.into(), name }),
            None => None,
        }
    } else { None };
    if table == "bot_threads" {
        undo.extend(take_rows(&tx, "project_session_memberships", "thread_id = ?1 AND user_id = ?2", params![id, owner])?);
    }
    let stamp = put(&tx, Entry { kind: kind.into(), id: id.into(), owner: owner.into(), name, parent, undo, ..Default::default() })?;
    tx.commit()?;
    Ok(Some(stamp))
}

/// Read the rows `WHERE <filter>` without deleting them.
pub fn read_rows<P: rusqlite::Params>(
    conn: &Connection,
    table: &str,
    filter: &str,
    args: P,
) -> rusqlite::Result<Vec<Map<String, Value>>> {
    if !has_table(conn, table) {
        return Ok(Vec::new());
    }
    let mut stmt = conn.prepare(&format!("SELECT * FROM {table} WHERE {filter}"))?;
    let names: Vec<String> = stmt.column_names().into_iter().map(String::from).collect();
    let rows = stmt
        .query_map(args, |r| {
            let mut row = Map::new();
            for (i, name) in names.iter().enumerate() {
                row.insert(name.clone(), to_json(r.get::<_, Sql>(i)?));
            }
            Ok(row)
        })?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}

// ─── Restore ──────────────────────────────────────────────────────────────────

#[derive(Debug)]
pub enum Fail {
    NotFound,
    ParentInTrash(Parent),
    Conflict(String),
    Db(rusqlite::Error),
}

impl From<rusqlite::Error> for Fail {
    fn from(e: rusqlite::Error) -> Self {
        Fail::Db(e)
    }
}

fn err(status: StatusCode, code: &str, message: impl Into<String>) -> Response {
    (status, Json(json!({ "error": { "code": code, "message": message.into() } }))).into_response()
}

impl IntoResponse for Fail {
    fn into_response(self) -> Response {
        match self {
            Fail::NotFound => err(StatusCode::NOT_FOUND, "not_found", "Not in Recently deleted"),
            Fail::ParentInTrash(p) => err(
                StatusCode::CONFLICT,
                "parent_in_trash",
                format!("Restore {} \"{}\" first", p.kind.replace('_', " "), p.name),
            ),
            Fail::Conflict(m) => err(StatusCode::CONFLICT, "conflict", m),
            Fail::Db(e) => {
                warn!("trash db error: {e}");
                err(StatusCode::INTERNAL_SERVER_ERROR, "internal", "Something went wrong")
            }
        }
    }
}

struct Stored {
    kind: String,
    id: String,
    parent: Option<Parent>,
    purge_at: String,
    undo: Vec<Undo>,
    blobs: Vec<String>,
    hooks: Vec<Hook>,
}

fn load(conn: &Connection, owner: &str, kind: &str, id: &str) -> rusqlite::Result<Option<Stored>> {
    conn.query_row(
        "SELECT kind, item_id, parent_kind, parent_id, parent_name, undo, blobs, hooks, purge_at
         FROM trash_items WHERE kind = ?1 AND item_id = ?2 AND owner_id = ?3",
        params![kind, id, owner],
        stored_row,
    )
    .optional()
}

fn decode<T: serde::de::DeserializeOwned>(r: &rusqlite::Row, column: usize) -> rusqlite::Result<T> {
    serde_json::from_str(&r.get::<_, String>(column)?).map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(column, rusqlite::types::Type::Text, Box::new(e))
    })
}

fn stored_row(r: &rusqlite::Row) -> rusqlite::Result<Stored> {
    let parent = match (r.get::<_, Option<String>>(2)?, r.get::<_, Option<String>>(3)?) {
        (Some(kind), Some(id)) => Some(Parent { kind, id, name: r.get::<_, Option<String>>(4)?.unwrap_or_default() }),
        _ => None,
    };
    Ok(Stored {
        kind: r.get(0)?,
        id: r.get(1)?,
        parent,
        purge_at: r.get(8)?,
        undo: decode(r, 5)?,
        blobs: decode(r, 6)?,
        hooks: decode(r, 7)?,
    })
}

/// Put the item back. Its children deleted with it come back too (they are
/// part of its `undo`).
pub fn restore(conn: &Connection, owner: &str, kind: &str, id: &str) -> Result<(), Fail> {
    // Serialize the lookup and restore against purge and another restore.
    let tx = rusqlite::Transaction::new_unchecked(conn, TransactionBehavior::Immediate)?;
    let item = load(&tx, owner, kind, id)?.ok_or(Fail::NotFound)?;
    if item.purge_at <= ts(Utc::now()) {
        return Err(Fail::Conflict("The 30-day restore period has ended".into()));
    }
    if let Some(parent) = &item.parent {
        if is_trashed(&tx, &[parent.kind.as_str()], &parent.id) {
            return Err(Fail::ParentInTrash(parent.clone()));
        }
    }
    for op in &item.undo {
        match op {
            Undo::Row { table, row, replace } => {
                if !has_table(&tx, table) {
                    return Err(Fail::Conflict(format!("Cannot restore missing table {table}")));
                }
                // Columns added after the delete take their defaults; columns
                // dropped since are skipped.
                let now = columns(&tx, table)?;
                let cols: Vec<&String> = row.keys().filter(|c| now.contains(c)).collect();
                if cols.is_empty() {
                    continue;
                }
                if *replace && table == "cowork_projects" {
                    if let Some(id) = row.get("id") {
                        let live: Option<bool> = tx.query_row(
                            "SELECT COALESCE(json_extract(metadata, '$.workspaceDeleted'), 0) = 1 FROM cowork_projects WHERE id = ?1",
                            params![to_sql(id)], |r| r.get(0),
                        ).optional()?;
                        if live == Some(false) { return Err(Fail::Conflict("A project with the same id exists again".into())); }
                    }
                }
                let sql = format!(
                    "INSERT {}INTO {table} ({}) VALUES ({})",
                    if *replace { "OR REPLACE " } else { "" },
                    cols.iter().map(|c| format!("\"{c}\"")).collect::<Vec<_>>().join(", "),
                    (1..=cols.len()).map(|i| format!("?{i}")).collect::<Vec<_>>().join(", "),
                );
                tx.execute(&sql, params_from_iter(cols.iter().map(|c| to_sql(&row[*c]))))
                    .map_err(|e| match e {
                        rusqlite::Error::SqliteFailure(f, _)
                            if f.code == rusqlite::ErrorCode::ConstraintViolation =>
                        {
                            Fail::Conflict("Something with the same id exists again".into())
                        }
                        e => Fail::Db(e),
                    })?;
            }
            Undo::Set { table, key, id, column, value } => {
                if has_table(&tx, table) {
                    tx.execute(
                        &format!("UPDATE {table} SET \"{column}\" = ?1 WHERE \"{key}\" = ?2"),
                        params![to_sql(value), to_sql(id)],
                    )?;
                }
            }
            Undo::Soft { table, key, id } => {
                let changed = tx.execute(
                    &format!("UPDATE {table} SET deleted_at = NULL WHERE \"{key}\" = ?1 AND deleted_at IS NOT NULL"),
                    params![to_sql(id)],
                )?;
                if changed != 1 { return Err(Fail::Conflict("Deleted item no longer exists".into())); }
                if columns(&tx, table)?.iter().any(|c| c == "deleted_by") {
                    tx.execute(&format!("UPDATE {table} SET deleted_by = NULL WHERE \"{key}\" = ?1"), params![to_sql(id)])?;
                }
            }
        }
    }
    tx.execute("DELETE FROM trash_items WHERE kind = ?1 AND item_id = ?2", params![item.kind, item.id])?;
    tx.commit()?;
    Ok(())
}

// ─── Purge ────────────────────────────────────────────────────────────────────

/// Delete a row and, through foreign keys (SQLite here runs with them off, so
/// nothing cascades by itself), the rows that point at it.
fn cascade_delete(conn: &Connection, table: &str, key: &str, id: &Sql, depth: u8) -> rusqlite::Result<()> {
    if !has_table(conn, table) {
        return Ok(());
    }
    // Respect CASCADE and SET NULL; a reference is not ownership.
    let mut refs: Vec<(String, String, String, String)> = Vec::new();
    {
        let mut tables = conn.prepare("SELECT name FROM sqlite_master WHERE type = 'table'")?;
        let names = tables.query_map([], |r| r.get::<_, String>(0))?.collect::<Result<Vec<_>, _>>()?;
        for child in names {
            let mut fks = conn.prepare("SELECT \"table\", \"from\", \"to\", on_delete FROM pragma_foreign_key_list(?1)")?;
            let rows = fks
                .query_map([&child], |r| {
                    Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, Option<String>>(2)?, r.get::<_, String>(3)?))
                })?
                .collect::<Result<Vec<_>, _>>()?;
            for (parent, from, to, action) in rows {
                if parent == table {
                    refs.push((child.clone(), from, to.unwrap_or_else(|| key.to_string()), action));
                }
            }
        }
    }
    for (child, from, to, action) in refs {
        let value: Option<Sql> = if to == key {
            Some(id.clone())
        } else {
            conn.query_row(&format!("SELECT \"{to}\" FROM {table} WHERE \"{key}\" = ?1"), [id], |r| r.get(0))
                .optional()?
        };
        let Some(value) = value else { continue };
        if action == "SET NULL" {
            conn.execute(&format!("UPDATE {child} SET \"{from}\" = NULL WHERE \"{from}\" = ?1"), [&value])?;
            continue;
        }
        if action != "CASCADE" {
            // These rows have no declared delete ownership; leave them alone.
            continue;
        }
        if depth >= 32 {
            return Err(rusqlite::Error::InvalidQuery);
        }
        let child_key = conn
            .query_row("SELECT name FROM pragma_table_info(?1) WHERE pk = 1", [&child], |r| r.get::<_, String>(0))
            .optional()?;
        if let Some(child_key) = child_key.filter(|k| k != &from) {
            let mut stmt = conn.prepare(&format!("SELECT \"{child_key}\" FROM {child} WHERE \"{from}\" = ?1"))?;
            let ids = stmt.query_map([&value], |r| r.get::<_, Sql>(0))?.collect::<Result<Vec<_>, _>>()?;
            for cid in ids {
                cascade_delete(conn, &child, &child_key, &cid, depth + 1)?;
            }
        }
        conn.execute(&format!("DELETE FROM {child} WHERE \"{from}\" = ?1"), [&value])?;
    }
    conn.execute(&format!("DELETE FROM {table} WHERE \"{key}\" = ?1"), [id])?;
    Ok(())
}

/// Remove the ledger rows (and soft rows) in one transaction; returns what
/// still has to happen outside the database.
fn purge_rows(conn: &Connection, items: Vec<Stored>) -> rusqlite::Result<(Vec<String>, Vec<Hook>)> {
    let tx = conn;
    let (mut blobs, mut hooks) = (Vec::new(), Vec::new());
    for item in items {
        for op in item.undo.iter().rev() {
            if let Undo::Soft { table, key, id } = op {
                let still_deleted = tx.query_row(
                    &format!("SELECT deleted_at IS NOT NULL FROM {table} WHERE \"{key}\" = ?1"),
                    params![to_sql(id)], |r| r.get::<_, bool>(0),
                ).optional()?.unwrap_or(false);
                if still_deleted { cascade_delete(&tx, table, key, &to_sql(id), 0)?; }
            }
        }
        tx.execute("DELETE FROM trash_items WHERE kind = ?1 AND item_id = ?2", params![item.kind, item.id])?;
        blobs.extend(item.blobs);
        hooks.extend(item.hooks);
    }
    for path in &blobs {
        tx.execute("INSERT INTO trash_cleanup (id, blobs, hooks) VALUES (?1, ?2, '[]')",
            params![uuid::Uuid::new_v4().to_string(), enc(&vec![path])])?;
    }
    for hook in &hooks {
        tx.execute("INSERT INTO trash_cleanup (id, blobs, hooks) VALUES (?1, '[]', ?2)",
            params![uuid::Uuid::new_v4().to_string(), enc(&vec![hook])])?;
    }
    Ok((blobs, hooks))
}

/// Retry persisted side effects. A failed blob/hook stays queued after restart.
async fn finish(db: &DbHandle) -> Result<(), Fail> {
    let work: Vec<(String, Vec<String>, Vec<Hook>)> = {
        let c = db.connect()?;
        let mut stmt = c.prepare("SELECT id, blobs, hooks FROM trash_cleanup")?;
        let rows = stmt.query_map([], |r| Ok((r.get(0)?, decode(r, 1)?, decode(r, 2)?)))?
            .collect::<Result<Vec<_>, _>>()?;
        rows
    };
    let mut failed = false;
    for (id, blobs, hooks) in work {
        let mut done = true;
        for path in blobs {
            // Do not follow directory symlinks while purging.
            let result = match tokio::fs::symlink_metadata(&path).await {
                Ok(m) if m.is_dir() => tokio::fs::remove_dir_all(&path).await,
                Ok(_) => tokio::fs::remove_file(&path).await,
                Err(e) => Err(e),
            };
            if let Err(e) = result {
                if e.kind() != std::io::ErrorKind::NotFound {
                    warn!(path, "trash purge: blob not removed: {e}");
                    done = false;
                }
            }
        }
        for hook in hooks {
            done &= match hook {
                Hook::GizziSession { session_id } => crate::agent_session_routes::purge_engine_session(db, &session_id).await,
                Hook::AgentMailbox { agent_id } => crate::agent_email_routes::revoke_agent_mailbox(&agent_id, db).await,
            };
        }
        if done {
            db.connect()?.execute("DELETE FROM trash_cleanup WHERE id = ?1", [id])?;
        } else {
            failed = true;
        }
    }
    if failed { Err(Fail::Conflict("Purge cleanup is queued for retry".into())) } else { Ok(()) }
}

/// Purge items matching `filter` (a code constant) with `args`.
async fn purge_where(db: &DbHandle, filter: &'static str, args: Vec<String>) -> Result<usize, Fail> {
    let db2 = db.clone();
    let (n, _blobs, _hooks) = tokio::task::spawn_blocking(move || -> Result<_, Fail> {
        let conn = db2.connect()?;
        // Hold the write lock across selection and deletion, so restore
        // cannot win after we selected an item and then lose its rows.
        let tx = rusqlite::Transaction::new_unchecked(&conn, TransactionBehavior::Immediate)?;
        let items = {
            let mut stmt = tx.prepare(&format!(
                "WITH RECURSIVE selected(kind, item_id, owner_id) AS (
                    SELECT kind, item_id, owner_id FROM trash_items WHERE {filter}
                    UNION
                    SELECT t.kind, t.item_id, t.owner_id FROM trash_items t JOIN selected p
                        ON t.parent_kind = p.kind AND t.parent_id = p.item_id AND t.owner_id = p.owner_id
                 )
                 SELECT t.kind, t.item_id, t.parent_kind, t.parent_id, t.parent_name, t.undo, t.blobs, t.hooks, t.purge_at
                 FROM trash_items t JOIN selected p USING (kind, item_id, owner_id)"
            ))?;
            let rows = stmt.query_map(params_from_iter(args.iter()), stored_row)?.collect::<Result<Vec<_>, _>>()?;
            rows
        };
        let n = items.len();
        let (blobs, hooks) = purge_rows(&tx, items)?;
        tx.commit()?;
        Ok((n, blobs, hooks))
    })
    .await
    .map_err(|_| Fail::Conflict("purge task failed".into()))??;
    finish(db).await?;
    Ok(n)
}

/// Hard-delete everything whose `purge_at` has passed. Returns how many.
pub async fn purge_expired(db: &DbHandle) -> usize {
    match purge_where(db, "purge_at <= ?1", vec![ts(Utc::now())]).await {
        Ok(n) => n,
        Err(e) => {
            warn!("trash purge failed: {e:?}");
            0
        }
    }
}

/// In-process hourly purge (no launchd/cron). Runs once shortly after start.
pub fn spawn_purge_task(db: DbHandle) {
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(std::time::Duration::from_secs(3600));
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            interval.tick().await;
            let n = purge_expired(&db).await;
            if n > 0 {
                info!(purged = n, "trash: purged items older than {KEEP_DAYS} days");
            }
        }
    });
}

// ─── Routes ───────────────────────────────────────────────────────────────────

/// Hide trashed resources before placement/proxy handlers can read or mutate
/// them. Static collection actions (sync, prs, etc.) have no matching ledger id.
pub async fn hide_trashed(
    State(state): State<Arc<AppState>>,
    request: axum::extract::Request,
    next: axum::middleware::Next,
) -> Response {
    let path = request.uri().path().strip_prefix("/api/v1/").unwrap_or_else(|| request.uri().path().trim_start_matches('/'));
    let segments: Vec<&str> = path.split('/').collect();
    let target = match segments.as_slice() {
        ["agent-sessions", id, ..] => Some((vec!["session", "chat"], *id)),
        ["cowork", "projects", id, ..] | ["projects", id, ..] => Some((vec!["project"], *id)),
        ["cowork", "sessions", id, ..] | ["beta", "sessions", id, ..] => Some((vec!["session"], *id)),
        ["threads", id, ..] => Some((vec!["thread"], *id)),
        ["agents", id, ..] | ["bots", id, ..] => Some((vec!["bot"], *id)),
        ["artifacts", id, ..] | ["content-artifacts", id, ..] => Some((vec!["artifact"], *id)),
        _ => None,
    };
    if let Some((kinds, raw)) = target {
        let id = match urlencoding::decode(raw) {
            Ok(id) => id,
            Err(_) => return err(StatusCode::BAD_REQUEST, "bad_id", "Invalid item id"),
        };
        let db = state.db.clone();
        let id = id.into_owned();
        match tokio::task::spawn_blocking(move || {
            let c = db.connect()?;
            // Fail closed if the ledger cannot be read.
            c.query_row("SELECT COUNT(*) FROM trash_items", [], |r| r.get::<_, i64>(0))?;
            Ok::<_, rusqlite::Error>(is_trashed(&c, &kinds, &id))
        }).await {
            Ok(Ok(true)) => return err(StatusCode::NOT_FOUND, "not_found", "Item is in Recently deleted"),
            Ok(Ok(false)) => {},
            _ => return err(StatusCode::INTERNAL_SERVER_ERROR, "internal", "Could not read Recently deleted"),
        }
    }
    next.run(request).await
}

pub fn trash_router() -> Router<Arc<AppState>> {
    Router::new()
        .route("/trash", get(list).delete(empty))
        .route("/trash/:kind/:id/restore", post(restore_route))
        .route("/trash/:kind/:id", delete(purge_one))
}

#[derive(Debug, Deserialize)]
pub struct ListQuery {
    pub kind: Option<String>,
    pub cursor: Option<String>,
}

fn known(kind: &str) -> Result<(), Response> {
    if KINDS.contains(&kind) {
        Ok(())
    } else {
        Err(err(StatusCode::BAD_REQUEST, "bad_kind", format!("Unknown kind \"{kind}\"")))
    }
}

/// `{ items: [{ id, kind, name, parent, deleted_at, purge_at }], next_cursor }`.
fn read_items(conn: &Connection, owner: &str, kind: Option<&str>, limit: i64, offset: i64) -> rusqlite::Result<Vec<Value>> {
    let mut stmt = conn.prepare(
        "SELECT item_id, kind, name, parent_kind, parent_id, parent_name, deleted_at, purge_at
         FROM trash_items
         WHERE owner_id = ?1 AND (?2 IS NULL OR kind = ?2) AND purge_at > ?5
         ORDER BY deleted_at DESC, kind, item_id
         LIMIT ?3 OFFSET ?4",
    )?;
    let items = stmt
        .query_map(params![owner, kind, limit, offset, ts(Utc::now())], |r| {
            let parent = match (r.get::<_, Option<String>>(3)?, r.get::<_, Option<String>>(4)?) {
                (Some(k), Some(i)) => json!({ "kind": k, "id": i, "name": r.get::<_, Option<String>>(5)?.unwrap_or_default() }),
                _ => Value::Null,
            };
            Ok(json!({
                "id": r.get::<_, String>(0)?,
                "kind": r.get::<_, String>(1)?,
                "name": r.get::<_, String>(2)?,
                "parent": parent,
                "deleted_at": r.get::<_, String>(6)?,
                "purge_at": r.get::<_, String>(7)?,
            }))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(items)
}

pub fn list_page(conn: &Connection, owner: &str, kind: Option<&str>, offset: i64) -> rusqlite::Result<Value> {
    let mut items = read_items(conn, owner, kind, PAGE + 1, offset)?;
    let next = if items.len() as i64 > PAGE {
        items.truncate(PAGE as usize);
        Value::String((offset + PAGE).to_string())
    } else {
        Value::Null
    };
    Ok(json!({ "items": items, "next_cursor": next }))
}

fn require_paired_owner(owner: &str, paired: Option<&str>) -> Result<(), Response> {
    match paired {
        Some(paired) if paired == owner => Ok(()),
        Some(_) => Err(err(StatusCode::FORBIDDEN, "not_paired_owner", "Cloud trash requires your own paired computer")),
        None => Err(err(StatusCode::CONFLICT, "not_paired", "Pair this computer to include cloud spaces in Recently deleted")),
    }
}

async fn cloud_json<C: AccountCloud>(cloud: &C, owner: &str, paired: Option<&str>, method: &str, path: &str) -> Result<Value, Response> {
    require_paired_owner(owner, paired)?;
    match cloud.send(method, path, Vec::new()).await {
        Ok((status, bytes)) => {
            let status = StatusCode::from_u16(status).map_err(|_| err(StatusCode::BAD_GATEWAY, "bad_cloud_response", "Invalid cloud status"))?;
            let value: Value = serde_json::from_slice(&bytes).map_err(|_| err(StatusCode::BAD_GATEWAY, "bad_cloud_response", "Invalid cloud JSON"))?;
            if !status.is_success() { return Err((status, Json(value)).into_response()); }
            Ok(value)
        }
        Err(_) => Err(err(StatusCode::BAD_GATEWAY, "cloud_unreachable", "Cloud spaces trash is unavailable")),
    }
}

async fn cloud_spaces<C: AccountCloud>(cloud: &C, owner: &str, paired: Option<&str>) -> Result<Vec<Value>, Response> {
    let page = cloud_json(cloud, owner, paired, "GET", "/api/v1/spaces/trash").await?;
    // P2 exports the complete list with next_cursor:null. Do not silently
    // drop another page if that upstream contract changes.
    if !page.get("next_cursor").is_some_and(Value::is_null) {
        return Err(err(StatusCode::BAD_GATEWAY, "bad_cloud_response", "Cloud spaces trash pagination changed"));
    }
    let Some(items) = page.get("items").and_then(Value::as_array) else {
        return Err(err(StatusCode::BAD_GATEWAY, "bad_cloud_response", "Cloud spaces trash has no items array"));
    };
    // P2 currently caps this query at 200 while returning a null cursor.
    // A full page is ambiguous; refuse a misleading complete result.
    if items.len() >= 200 {
        return Err(err(StatusCode::BAD_GATEWAY, "cloud_trash_limit", "Cloud spaces trash reached its upstream limit; a complete list is unavailable"));
    }
    let mut normalized = Vec::with_capacity(items.len());
    for item in items {
        let valid = item["kind"] == "space"
            && item["id"].as_str().is_some_and(|s| uuid::Uuid::parse_str(s).is_ok())
            && item["name"].is_string();
        let deleted = item["deleted_at"].as_str().and_then(|s| DateTime::parse_from_rfc3339(s).ok());
        let purge = item["purge_at"].as_str().and_then(|s| DateTime::parse_from_rfc3339(s).ok());
        let (Some(deleted), Some(purge)) = (deleted, purge) else {
            return Err(err(StatusCode::BAD_GATEWAY, "bad_cloud_response", "Invalid space trash timestamps"));
        };
        if !valid { return Err(err(StatusCode::BAD_GATEWAY, "bad_cloud_response", "Invalid space trash item")); }
        normalized.push(json!({"id": item["id"], "kind": "space", "name": item["name"], "parent": null,
            "deleted_at": ts(deleted.with_timezone(&Utc)), "purge_at": ts(purge.with_timezone(&Utc))}));
    }
    Ok(normalized)
}

fn aggregate_page(mut items: Vec<Value>, kind: Option<&str>, offset: usize, cloud_included: bool) -> Value {
    let now = ts(Utc::now());
    items.retain(|item| item["purge_at"].as_str().is_some_and(|at| at > now.as_str()));
    items.sort_by(|a, b| b["deleted_at"].as_str().cmp(&a["deleted_at"].as_str())
        .then_with(|| a["kind"].as_str().cmp(&b["kind"].as_str()))
        .then_with(|| a["id"].as_str().cmp(&b["id"].as_str())));
    let more = items.len().saturating_sub(offset) > PAGE as usize;
    let page: Vec<Value> = items.into_iter().skip(offset).take(PAGE as usize).collect();
    let next = more.then(|| format!("trash-v1/{}/{}", kind.unwrap_or("all"), offset + PAGE as usize));
    json!({"items": page, "next_cursor": next, "coverage": {"local": kind != Some("space"), "cloud_spaces": cloud_included}, "warnings": []})
}

fn page_offset(cursor: Option<&str>, kind: Option<&str>) -> Result<usize, Response> {
    let Some(cursor) = cursor else { return Ok(0) };
    let prefix = format!("trash-v1/{}/", kind.unwrap_or("all"));
    cursor.strip_prefix(&prefix).and_then(|s| s.parse::<usize>().ok()).filter(|offset| *offset <= i64::MAX as usize)
        .ok_or_else(|| err(StatusCode::BAD_REQUEST, "bad_cursor", "Use next_cursor with the same kind filter"))
}

fn cloud_list_part(result: Result<Vec<Value>, Response>) -> (Vec<Value>, bool, Vec<String>) {
    match result {
        Ok(items) => (items, true, Vec::new()),
        Err(response) => {
            let warning = match response.status() {
                StatusCode::CONFLICT => "Cloud spaces were not loaded: this computer is not paired.",
                StatusCode::FORBIDDEN => "Cloud spaces were not loaded: use the account's own paired computer.",
                _ => "Cloud spaces were not loaded completely (unavailable, invalid, or at the 200-item upstream limit). Empty is unavailable until cloud coverage is complete.",
            };
            (Vec::new(), false, vec![warning.into()])
        }
    }
}

fn list_response(items: Vec<Value>, kind: Option<&str>, offset: usize, cloud_included: bool, warnings: Vec<String>) -> Value {
    let mut page = aggregate_page(items, kind, offset, cloud_included);
    page["warnings"] = json!(warnings);
    page
}

async fn list(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    Query(q): Query<ListQuery>,
) -> Response {
    let kind = q.kind.filter(|k| !k.is_empty());
    if let Some(k) = &kind { if let Err(r) = known(k) { return r; } }
    let offset = match page_offset(q.cursor.as_deref(), kind.as_deref()) { Ok(n) => n, Err(r) => return r };
    let needs_cloud = kind.is_none() || kind.as_deref() == Some("space");
    let (mut items, cloud_included, warnings) = if needs_cloud {
        let paired = crate::relay_auth::process_secret().paired_owner();
        cloud_list_part(cloud_spaces(&SignedAccountCloud, &user.user_id, paired.as_deref()).await)
    } else { (Vec::new(), false, Vec::new()) };
    if kind.as_deref() != Some("space") {
        let db = state.db.clone();
        let owner = user.user_id;
        let filter = kind.clone();
        match tokio::task::spawn_blocking(move || read_items(&db.connect()?, &owner, filter.as_deref(), -1, 0)).await {
            Ok(Ok(local)) => items.extend(local.into_iter().filter(|v| v["kind"] != "space")),
            Ok(Err(e)) => return Fail::Db(e).into_response(),
            Err(_) => return err(StatusCode::INTERNAL_SERVER_ERROR, "internal", "Could not read trash"),
        }
    }
    let page = list_response(items, kind.as_deref(), offset, cloud_included, warnings);
    ([(axum::http::header::CACHE_CONTROL, "private, no-store")], Json(page)).into_response()
}

async fn forward_space(owner: &str, method: &str, id: &str, restore: bool) -> Response {
    let id = match uuid::Uuid::parse_str(id) {
        Ok(id) => id.to_string(),
        Err(_) => return err(StatusCode::BAD_REQUEST, "bad_id", "Expected a space UUID"),
    };
    let suffix = if restore { "/restore" } else { "" };
    let paired = crate::relay_auth::process_secret().paired_owner();
    match cloud_json(&SignedAccountCloud, owner, paired.as_deref(), method, &format!("/api/v1/trash/space/{id}{suffix}")).await {
        Ok(value) if value["kind"] == "space" && value["id"] == id =>
            ([(axum::http::header::CACHE_CONTROL, "private, no-store")], Json(value)).into_response(),
        Ok(_) => err(StatusCode::BAD_GATEWAY, "bad_cloud_response", "Invalid space trash result"),
        Err(r) => r,
    }
}

async fn restore_route(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    Path((kind, id)): Path<(String, String)>,
) -> Response {
    if let Err(r) = known(&kind) {
        return r;
    }
    if kind == "space" { return forward_space(&user.user_id, "POST", &id, true).await; }
    let db = state.db.clone();
    let (k, i) = (kind.clone(), id.clone());
    match tokio::task::spawn_blocking(move || {
        let conn = db.connect()?;
        restore(&conn, &user.user_id, &k, &i)
    })
    .await
    {
        Ok(Ok(())) => Json(json!({ "id": id, "kind": kind })).into_response(),
        Ok(Err(f)) => f.into_response(),
        Err(_) => err(StatusCode::INTERNAL_SERVER_ERROR, "internal", "Something went wrong"),
    }
}

async fn purge_one(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    Path((kind, id)): Path<(String, String)>,
) -> Response {
    if let Err(r) = known(&kind) {
        return r;
    }
    if kind == "space" { return forward_space(&user.user_id, "DELETE", &id, false).await; }
    match purge_where(&state.db, "kind = ?1 AND item_id = ?2 AND owner_id = ?3", vec![kind.clone(), id.clone(), user.user_id]).await {
        Ok(0) => Fail::NotFound.into_response(),
        Ok(_) => Json(json!({ "id": id, "kind": kind, "purged": true })).into_response(),
        Err(f) => f.into_response(),
    }
}

async fn empty(State(state): State<Arc<AppState>>, Extension(user): Extension<AuthUser>) -> Response {
    // Fetch the entire cloud half before purging anything locally. Cloud
    // failures are visible, and retries are safe after partial completion.
    let paired = crate::relay_auth::process_secret().paired_owner();
    let spaces = match cloud_spaces(&SignedAccountCloud, &user.user_id, paired.as_deref()).await {
        Ok(items) => items,
        Err(r) => return r,
    };
    let mut space_purged = 0;
    for item in spaces {
        let Some(id) = item["id"].as_str() else { continue };
        let path = format!("/api/v1/trash/space/{id}");
        match cloud_json(&SignedAccountCloud, &user.user_id, paired.as_deref(), "DELETE", &path).await {
            Ok(result) if result["id"] == id && result["kind"] == "space" && result["purged"] == true => space_purged += 1,
            Err(r) if r.status() == StatusCode::NOT_FOUND => {}, // another tab already purged it
            _ => return (StatusCode::BAD_GATEWAY, Json(json!({"error": {"code": "partial_purge", "message": "Cloud empty stopped; local trash was kept. Retry to finish."}, "local_purged": 0, "space_purged": space_purged}))).into_response(),
        }
    }
    match purge_where(&state.db, "owner_id = ?1 AND kind <> 'space'", vec![user.user_id]).await {
        Ok(n) => Json(json!({"purged": n + space_purged, "local_purged": n, "space_purged": space_purged, "coverage": {"local": true, "cloud_spaces": true}})).into_response(),
        Err(f) => {
            warn!("empty trash local purge failed after cloud purge: {f:?}");
            (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({"error": {"code": "partial_purge", "message": "Cloud spaces purged; local cleanup is incomplete. Retry to finish."}, "space_purged": space_purged}))).into_response()
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn conn() -> Connection {
        let c = Connection::open_in_memory().unwrap();
        c.execute_batch("CREATE TABLE bb_projects (id TEXT); CREATE TABLE bb_threads (id TEXT); CREATE TABLE content_artifacts (id TEXT);").unwrap();
        c.execute_batch(include_str!("../migrations/V340__trash_items.sql")).unwrap();
        c.execute_batch(
            "CREATE TABLE bots (id TEXT PRIMARY KEY, user_id TEXT, name TEXT, avatar BLOB);
             CREATE TABLE notes (id TEXT PRIMARY KEY, title TEXT, deleted_at INTEGER);
             CREATE TABLE note_lines (id TEXT PRIMARY KEY, note_id TEXT REFERENCES notes(id) ON DELETE CASCADE, body TEXT);",
        )
        .unwrap();
        c
    }

    fn entry(kind: &str, id: &str, undo: Vec<Undo>) -> Entry {
        Entry { kind: kind.into(), id: id.into(), owner: "u1".into(), name: "N".into(), undo, ..Default::default() }
    }

    #[test]
    fn moved_row_restores_byte_for_byte_and_only_for_its_owner() {
        let c = conn();
        c.execute("INSERT INTO bots VALUES ('b1', 'u1', 'Matt', x'00ff')", []).unwrap();
        let undo = take_rows(&c, "bots", "id = ?1 AND user_id = ?2", params!["b1", "u1"]).unwrap();
        let stamp = put(&c, entry("bot", "b1", undo)).unwrap();
        assert_eq!(c.query_row("SELECT COUNT(*) FROM bots", [], |r| r.get::<_, i64>(0)).unwrap(), 0);
        assert!(stamp.purge_at > stamp.undo_until && stamp.undo_until > stamp.deleted_at);

        assert!(matches!(restore(&c, "u2", "bot", "b1"), Err(Fail::NotFound)));
        restore(&c, "u1", "bot", "b1").unwrap();
        let (name, avatar): (String, Vec<u8>) =
            c.query_row("SELECT name, avatar FROM bots WHERE id = 'b1'", [], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
        assert_eq!((name.as_str(), avatar), ("Matt", vec![0, 255]));
        assert!(!is_trashed(&c, &["bot"], "b1"));
    }

    #[test]
    fn child_waits_for_parent_and_soft_purge_takes_children_rows() {
        let c = conn();
        c.execute_batch(
            "INSERT INTO notes VALUES ('n1', 'Plan', 5);
             INSERT INTO note_lines VALUES ('l1', 'n1', 'x');",
        )
        .unwrap();
        put(&c, entry("project", "n1", vec![Undo::Soft { table: "notes".into(), key: "id".into(), id: json!("n1") }])).unwrap();
        let mut child = entry("thread", "t1", vec![]);
        child.parent = Some(Parent { kind: "project".into(), id: "n1".into(), name: "Plan".into() });
        put(&c, child).unwrap();
        assert!(matches!(restore(&c, "u1", "thread", "t1"), Err(Fail::ParentInTrash(_))));

        let item = load(&c, "u1", "project", "n1").unwrap().unwrap();
        purge_rows(&c, vec![item]).unwrap();
        let left: i64 = c.query_row("SELECT (SELECT COUNT(*) FROM notes) + (SELECT COUNT(*) FROM note_lines)", [], |r| r.get(0)).unwrap();
        assert_eq!(left, 0);
    }

    #[test]
    fn expired_or_corrupt_snapshots_cannot_report_a_successful_restore() {
        let c = conn();
        put_at(&c, entry("bot", "old", vec![]), Utc::now() - Duration::days(31)).unwrap();
        assert!(matches!(restore(&c, "u1", "bot", "old"), Err(Fail::Conflict(_))));
        put(&c, entry("bot", "bad", vec![])).unwrap();
        c.execute("UPDATE trash_items SET undo = 'broken' WHERE item_id = 'bad'", []).unwrap();
        assert!(matches!(restore(&c, "u1", "bot", "bad"), Err(Fail::Db(_))));
        assert!(is_trashed(&c, &["bot"], "bad"));
    }

    #[test]
    fn cascade_snapshots_restore_children_but_preserve_non_owned_references() {
        let c = conn();
        c.execute_batch("INSERT INTO notes VALUES ('n', 'Note', NULL);
            INSERT INTO note_lines VALUES ('line', 'n', 'Keep me');
            CREATE TABLE links (id TEXT PRIMARY KEY, note_id TEXT REFERENCES notes(id) ON DELETE SET NULL);
            INSERT INTO links VALUES ('link', 'n');").unwrap();
        let tx = c.unchecked_transaction().unwrap();
        let undo = take_tree(&tx, "notes", "id = ?1", ["n"]).unwrap();
        put(&tx, entry("project", "n", undo)).unwrap();
        tx.commit().unwrap();
        assert_eq!(c.query_row("SELECT COUNT(*) FROM note_lines", [], |r| r.get::<_, i64>(0)).unwrap(), 0);
        restore(&c, "u1", "project", "n").unwrap();
        let body: String = c.query_row("SELECT body FROM note_lines WHERE note_id = 'n'", [], |r| r.get(0)).unwrap();
        assert_eq!(body, "Keep me");
        c.execute("UPDATE notes SET deleted_at = 1 WHERE id = 'n'", []).unwrap();
        put(&c, entry("project", "n", vec![Undo::Soft { table: "notes".into(), key: "id".into(), id: json!("n") }])).unwrap();
        let item = load(&c, "u1", "project", "n").unwrap().unwrap();
        let tx = c.unchecked_transaction().unwrap();
        purge_rows(&tx, vec![item]).unwrap();
        tx.commit().unwrap();
        let link: Option<String> = c.query_row("SELECT note_id FROM links WHERE id = 'link'", [], |r| r.get(0)).unwrap();
        assert_eq!(link, None, "a SET NULL reference is retained, not cascade-deleted");
    }

    #[test]
    fn combined_pages_include_both_stores_and_bind_cursor_to_filter() {
        let at = ts(Utc::now());
        let purge = ts(Utc::now() + Duration::days(30));
        let items: Vec<Value> = (0..51).map(|i| json!({"id": format!("{i:03}"), "kind": if i == 50 {"space"} else {"bot"}, "deleted_at": at, "purge_at": purge})).collect();
        let first = aggregate_page(items.clone(), None, 0, true);
        assert_eq!(first["items"].as_array().unwrap().len(), 50);
        let cursor = first["next_cursor"].as_str().unwrap();
        assert_eq!(page_offset(Some(cursor), None).unwrap(), 50);
        assert!(page_offset(Some(cursor), Some("bot")).is_err());
        let second = aggregate_page(items, None, 50, true);
        assert_eq!(second["items"][0]["kind"], "space");
        assert_eq!(second["coverage"]["cloud_spaces"], true);
        assert!(second["next_cursor"].is_null());
        assert!(page_offset(Some("-1"), None).is_err());
    }

    struct CloudPage(Value);
    #[async_trait::async_trait]
    impl AccountCloud for CloudPage {
        async fn send(&self, method: &str, path: &str, _body: Vec<u8>) -> Result<(u16, Vec<u8>), String> {
            assert_eq!((method, path), ("GET", "/api/v1/spaces/trash"));
            Ok((200, self.0.to_string().into_bytes()))
        }
    }

    #[tokio::test]
    async fn cloud_trash_checks_the_paired_owner_and_rejects_incomplete_lists() {
        let cloud = CloudPage(json!({"items": [], "next_cursor": null}));
        assert_eq!(cloud_spaces(&cloud, "other", Some("owner")).await.unwrap_err().status(), StatusCode::FORBIDDEN);
        assert_eq!(cloud_spaces(&cloud, "owner", None).await.unwrap_err().status(), StatusCode::CONFLICT);
        assert!(cloud_spaces(&cloud, "owner", Some("owner")).await.unwrap().is_empty());
        let paginated = CloudPage(json!({"items": [], "next_cursor": "next"}));
        assert_eq!(cloud_spaces(&paginated, "owner", Some("owner")).await.unwrap_err().status(), StatusCode::BAD_GATEWAY);
        let truncated = CloudPage(json!({"items": vec![json!({}); 200], "next_cursor": null}));
        assert_eq!(cloud_spaces(&truncated, "owner", Some("owner")).await.unwrap_err().status(), StatusCode::BAD_GATEWAY);
    }


    #[tokio::test]
    async fn partial_cloud_coverage_keeps_local_trash_visible_with_a_warning() {
        let c = conn();
        put(&c, entry("bot", "local-bot", vec![])).unwrap();
        let cloud = CloudPage(json!({"items": [], "next_cursor": null}));
        let (mut items, included, warnings) = cloud_list_part(cloud_spaces(&cloud, "owner", None).await);
        items.extend(read_items(&c, "u1", None, -1, 0).unwrap());
        let page = list_response(items, None, 0, included, warnings);
        assert_eq!(page["items"][0]["id"], "local-bot");
        assert_eq!(page["coverage"], json!({"local": true, "cloud_spaces": false}));
        assert!(page["warnings"].as_array().unwrap()[0].as_str().unwrap().contains("not paired"));
        let capped = CloudPage(json!({"items": vec![json!({}); 200], "next_cursor": null}));
        let (mut items, included, warnings) = cloud_list_part(cloud_spaces(&capped, "owner", Some("owner")).await);
        items.extend(read_items(&c, "u1", None, -1, 0).unwrap());
        let capped_page = list_response(items, None, 0, included, warnings);
        assert_eq!(capped_page["items"][0]["id"], "local-bot");
        assert_eq!(capped_page["coverage"]["cloud_spaces"], false);
        assert!(!capped_page["warnings"].as_array().unwrap().is_empty());
    }

    #[tokio::test]
    async fn live_work_prevents_delete_without_hiding_history_and_restore_keeps_routine_paused() {
        let temp = tempfile::tempdir().unwrap();
        let db = DbHandle::new(temp.path().join("trash.db")).unwrap();
        db.connect().unwrap().execute("INSERT INTO agents (id,user_id,name,model,provider) VALUES ('b','u','Bot','m','p')", []).unwrap();
        let live = activity_lease(&db).await;
        assert!(quiet_delete(&db, "u", "agents", "b").await.is_err());
        let name: String = db.connect().unwrap().query_row("SELECT name FROM agents WHERE id='b'", [], |r| r.get(0)).unwrap();
        assert_eq!(name, "Bot");
        assert!(!is_trashed(&db.connect().unwrap(), &["bot"], "b"));
        drop(live);
        let quiet = quiet_delete(&db, "u", "agents", "b").await.unwrap();
        move_owned(&db.connect().unwrap(), "u", "bot", "b", "agents", "user_id", "name").unwrap().unwrap();
        drop(quiet);
        restore(&db.connect().unwrap(), "u", "bot", "b").unwrap();
        assert_eq!(db.connect().unwrap().query_row("SELECT name FROM agents WHERE id='b'", [], |r| r.get::<_, String>(0)).unwrap(), "Bot");

        let c = conn();
        c.execute_batch("CREATE TABLE routines (id TEXT PRIMARY KEY, user_id TEXT, name TEXT, status TEXT); INSERT INTO routines VALUES ('r','u1','Routine','active');").unwrap();
        move_owned(&c, "u1", "routine", "r", "routines", "user_id", "name").unwrap().unwrap();
        restore(&c, "u1", "routine", "r").unwrap();
        assert_eq!(c.query_row("SELECT status FROM routines WHERE id='r'", [], |r| r.get::<_, String>(0)).unwrap(), "paused");
    }

}
