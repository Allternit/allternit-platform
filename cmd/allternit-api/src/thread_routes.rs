//! Durable bot threads (`bot_threads`, `bot_thread_sessions`,
//! `bot_thread_deps`, `project_bots`; migration V186). Spec:
//! `docs/architecture/BOT_THREAD_PARITY_SPEC.md` P3.1–P3.4.
//!
//! A thread is a unit of work owned by a bot. It outlives any one model
//! context: each context window is a *generation* backed by one gizzi
//! session. When a generation fills up (or the user switches to a model with
//! a smaller window) the client reports usage, the server answers
//! `shouldHandoff`, and `POST /threads/:id/handoff` writes the checkpoint,
//! ends the generation, and seeds a fresh session with the checkpoint (gizzi
//! `noReply`, so no model turn). The UI draws each generation boundary as the
//! "rip" divider.
//!
//! * **Kinds.** `standing` threads are long-lived (a bot's main chat, a
//!   routine's home) and never resolve; `task` threads have an objective and
//!   resolve done/failed.
//! * **Status** uses the spec grammar (queued · planning · working · blocked ·
//!   needs_you · review · done · failed · paused · idle), plus `proposed` (a
//!   task the bot suggested, waiting for the user's go-ahead) and `declined`
//!   (a suggestion the user turned down; see `bot_suggestions`); the server derives
//!   the panel `group` (waiting / working / queued / idle / resolved), so no
//!   surface infers state from transcript text.
//! * **Sync.** Existing bot chats (gizzi sessions tagged `botThreadOf` /
//!   `botCanonicalFor`) become threads the first time a list is read —
//!   generation 1, no big-bang migration.
//! * **Events.** Lifecycle changes land on the bot ledger (`bot_events`) with
//!   `thread_id`: thread.created / started / blocked / needs_user /
//!   checkpointed / completed / failed / paused / resumed.

use axum::extract::{Extension, Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post, put};
use axum::{Json, Router};
use rusqlite::{params, OptionalExtension, Row};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::future::Future;
use std::sync::Arc;
use tracing::warn;

use crate::auth::AuthUser;
use crate::bot_event_routes::{append_event, verify_bot_ownership, ActorBody, AppendEventBody};
use crate::db::DbHandle;
use crate::enterprise_auth::CredentialContext;
use crate::order_source::{self, OrderedBy};
use crate::AppState;

/// Hand off to a fresh generation at this share of the model's window.
pub const HANDOFF_FRACTION: f64 = 0.70;

pub const STATUSES: &[&str] = &[
    "queued", "planning", "working", "blocked", "needs_you", "review", "done", "failed", "paused", "idle", "proposed", "declined",
];

/// Panel group for a status (Threads panel sections).
pub fn group_of(status: &str) -> &'static str {
    match status {
        "needs_you" | "blocked" | "review" | "proposed" => "waiting",
        "working" | "planning" => "working",
        "queued" => "queued",
        "done" | "failed" | "declined" => "resolved",
        _ => "idle",
    }
}

fn event_for_status(status: &str) -> &'static str {
    match status {
        "working" | "planning" => "thread.started",
        "blocked" => "thread.blocked",
        "needs_you" | "review" => "thread.needs_user",
        "done" => "thread.completed",
        "failed" => "thread.failed",
        "paused" => "thread.paused",
        "queued" => "thread.queued",
        "proposed" => "thread.proposed",
        "declined" => "thread.declined",
        _ => "thread.idle",
    }
}

pub fn thread_router() -> Router<Arc<AppState>> {
    Router::new()
        .merge(crate::project_session_routes::router())
        .route("/threads", get(list_threads).post(create_thread))
        .route("/threads/by-session/:session_id", get(thread_by_session))
        .route("/threads/:id", get(get_thread).patch(patch_thread).delete(delete_thread))
        .route("/threads/:id/starters", post(thread_starters))
        .route("/threads/:id/resolve", post(resolve_thread))
        .route("/threads/:id/archive", post(archive_thread))
        .route("/threads/:id/unarchive", post(unarchive_thread))
        .route("/threads/:id/usage", post(report_usage))
        .route("/threads/:id/handoff", post(handoff))
        .route("/threads/:id/deps", put(set_deps))
        .route("/threads/:id/pull-request", post(crate::thread_prs::create_pull_request))
        .route("/threads/:id/events", get(thread_events))
        .route("/projects/:project_id/bots", get(get_team).put(put_team))
        .route("/bot-projects", get(bot_projects))
}

/// Move a durable bot thread and its generations to Recently deleted.
async fn delete_thread(State(state): State<Arc<AppState>>, Extension(user): Extension<AuthUser>, Path(id): Path<String>) -> Response {
    let _quiet = match crate::trash::quiet_delete(&state.db, &user.user_id, "bot_threads", &id).await {
        Ok(guard) => guard,
        Err(message) => return crate::trash::stop_unconfirmed(message),
    };

    let db = state.db.clone();
    match tokio::task::spawn_blocking(move || {
        let _quiet = _quiet;
        crate::trash::move_owned(&db.connect()?, &user.user_id, "thread", &id, "bot_threads", "user_id", "title")
    }).await {
        Ok(Ok(Some(stamp))) => stamp.into_response(),
        Ok(Ok(None)) => (StatusCode::NOT_FOUND, Json(json!({"error": {"code": "not_found", "message": "Thread not found"}}))).into_response(),
        Ok(Err(e)) => crate::trash::Fail::Db(e).into_response(),
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

// ─── Wire types ─────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct TodoItem {
    pub text: String,
    /// done | active | pending
    pub state: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GenerationView {
    pub generation: i64,
    pub session_id: String,
    pub model: Option<String>,
    pub context_window: Option<i64>,
    pub tokens_used: i64,
    pub reason: String,
    pub checkpoint_summary: Option<String>,
    pub started_at: String,
    pub ended_at: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ThreadView {
    pub id: String,
    pub bot_id: String,
    pub project_id: Option<String>,
    pub parent_thread_id: Option<String>,
    pub kind: String,
    pub incognito: bool,
    pub title: String,
    pub objective: Option<String>,
    pub success_criteria: Option<String>,
    pub status: String,
    pub group: &'static str,
    pub status_line: Option<String>,
    pub todo: Vec<TodoItem>,
    /// `[done, total]` from the todo list — the row's k/n ring.
    pub progress: [usize; 2],
    pub summary: Option<String>,
    pub result_revision: i64,
    /// Result revision the owner approved (project_thread_approvals), if any.
    pub approved_revision: Option<i64>,
    /// True when a dependent waits on the owner's approval of this thread's
    /// current result: an `approval` edge points here, the thread is in
    /// review/done with a summary, and `approved_revision != result_revision`.
    /// Clients show Approve and POST `/threads/:id/approve-result` with
    /// `{ resultRevision }`.
    pub needs_approval: bool,
    pub checkpoint: Option<Value>,
    pub current_session_id: Option<String>,
    pub generation: i64,
    /// Share of the current generation's context window in use (0–1).
    pub context_used: Option<f64>,
    pub depends_on: Vec<String>,
    #[serde(default)]
    pub dependency_conditions: std::collections::BTreeMap<String, DependencyCondition>,
    pub created_by: String,
    /// Who gave the order (V353), set by the server when the thread was created;
    /// `kind: "unknown"` when it was not recorded. `created_by` is not proof of it.
    pub ordered_by: OrderedBy,
    pub last_activity_at: String,
    pub resolved_at: Option<String>,
    /// Set when the thread was archived (V277). An archived thread is closed:
    /// its panel `group` reads `resolved` and it drops out of open-thread lists.
    pub archived_at: Option<String>,
    pub archived: bool,
    /// One line: what this thread is for (V281). Joins the thread's system context.
    pub purpose: Option<String>,
    /// Icon key from `THREAD_ICONS`.
    pub icon: Option<String>,
    /// Colour key from `THREAD_COLORS`; clients map it to a design token.
    pub color: Option<String>,
    /// A suggestion's repeat schedule (`origin.schedule`, set by
    /// `POST /bot-routing/suggest`): `{cron, tz}`, plus `routineId` once
    /// approving it made the routine. `null` for every other thread.
    pub schedule: Option<Value>,
    /// `bot` | `subagent` | `terminal` | `vendor`: what kind of worker runs this thread.
    pub worker_kind: &'static str,
    /// `short` | `document` | `null`: how a client shows the result (inline or opened).
    pub result_kind: Option<&'static str>,
    pub created_at: String,
    /// The worker's git branch: session metadata `worktree.branch` on a
    /// single-thread read, else the branch stored with its PRs. Omitted when unknown.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    /// PRs this thread opened (`bot_thread_prs`, V314).
    pub prs: Vec<crate::thread_prs::PrRef>,
    /// Files in the thread's result (`checkpoint.artifacts`). Omitted without one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub artifact_count: Option<usize>,
}

/// `document` when the result has artifacts, runs past 280 characters or spans
/// more than one paragraph; `short` for any other result; `None` without one.
pub fn result_kind(summary: Option<&str>, checkpoint: Option<&Value>) -> Option<&'static str> {
    let has_artifacts = checkpoint.and_then(|c| c.get("artifacts")).and_then(Value::as_array).is_some_and(|a| !a.is_empty());
    let text = summary.map(str::trim).unwrap_or_default();
    if has_artifacts {
        return Some("document");
    }
    if text.is_empty() {
        return None;
    }
    let paragraphs = text.split("\n\n").filter(|p| !p.trim().is_empty()).count();
    Some(if text.chars().count() > 280 || paragraphs > 1 { "document" } else { "short" })
}

/// Icon keys a thread may wear (the app maps each to a Phosphor icon).
pub const THREAD_ICONS: &[&str] = &[
    "chat", "briefcase", "code", "pencil", "search", "idea", "rocket", "chart", "megaphone", "gear", "bug", "book", "calendar", "mail", "cart", "heart",
];
/// Colour keys a thread may wear (the app maps each to an existing design token).
pub const THREAD_COLORS: &[&str] = &["blue", "green", "amber", "red", "teal", "orange", "slate", "ink"];
pub const MAX_PURPOSE_CHARS: usize = 160;

/// The thread's look as sent by a client. An empty string clears a field.
#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LookBody {
    pub purpose: Option<String>,
    pub icon: Option<String>,
    pub color: Option<String>,
}

impl LookBody {
    /// Trim, validate and normalise: `Some("")` means clear.
    pub fn checked(mut self) -> Result<Self, String> {
        if let Some(p) = self.purpose.as_mut() {
            let one_line = p.split_whitespace().collect::<Vec<_>>().join(" ");
            if one_line.chars().count() > MAX_PURPOSE_CHARS {
                return Err(format!("purpose must be at most {MAX_PURPOSE_CHARS} characters"));
            }
            *p = one_line;
        }
        if let Some(i) = self.icon.as_deref() {
            if !i.is_empty() && !THREAD_ICONS.contains(&i) {
                return Err(format!("unknown icon `{i}`"));
            }
        }
        if let Some(c) = self.color.as_deref() {
            if !c.is_empty() && !THREAD_COLORS.contains(&c) {
                return Err(format!("unknown color `{c}`"));
            }
        }
        Ok(self)
    }
}

/// Write a thread's look. `None` leaves a field alone; `Some("")` clears it.
pub fn set_look(db: &DbHandle, id: &str, look: &LookBody) -> rusqlite::Result<()> {
    let conn = db.connect()?;
    conn.execute(
        "UPDATE bot_threads SET
             purpose = CASE WHEN ?2 IS NULL THEN purpose ELSE NULLIF(?2, '') END,
             icon = CASE WHEN ?3 IS NULL THEN icon ELSE NULLIF(?3, '') END,
             color = CASE WHEN ?4 IS NULL THEN color ELSE NULLIF(?4, '') END,
             updated_at = ?5
         WHERE id = ?1",
        params![id, look.purpose, look.icon, look.color, now()],
    )?;
    Ok(())
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateThreadBody {
    pub bot_id: String,
    pub title: String,
    pub project_id: Option<String>,
    pub parent_thread_id: Option<String>,
    #[serde(default = "default_kind")]
    pub kind: String,
    #[serde(default)]
    pub incognito: bool,
    pub objective: Option<String>,
    pub success_criteria: Option<String>,
    pub status: Option<String>,
    #[serde(default)]
    pub todo: Vec<TodoItem>,
    pub created_by: Option<String>,
    pub origin: Option<Value>,
    /// Adopt an existing chat session as generation 1 instead of creating one.
    pub session_id: Option<String>,
    #[serde(default)]
    pub depends_on: Vec<String>,
    #[serde(default)]
    pub dependency_conditions: std::collections::BTreeMap<String, DependencyCondition>,
}

fn default_kind() -> String {
    "task".into()
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PatchThreadBody {
    pub title: Option<String>,
    pub objective: Option<String>,
    pub success_criteria: Option<String>,
    pub status: Option<String>,
    pub status_line: Option<String>,
    pub todo: Option<Vec<TodoItem>>,
    pub summary: Option<String>,
    pub project_id: Option<String>,
    /// Look (V281): purpose, icon key, colour key. An empty string clears.
    pub purpose: Option<String>,
    pub icon: Option<String>,
    pub color: Option<String>,
    /// `urgent` | `normal`: carried on the `thread.needs_user` ledger event so
    /// the quiet-hours pager can let an urgent ask through.
    pub urgency: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct ResolveBody {
    #[serde(default = "default_done")]
    pub status: String,
    pub summary: Option<String>,
}

fn default_done() -> String {
    "done".into()
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UsageBody {
    pub tokens_used: i64,
    pub context_window: Option<i64>,
    pub model: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HandoffBody {
    /// Checkpoint the next generation starts from. Empty → the server writes
    /// it from the current window's transcript (automatic handoff).
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub decisions: Vec<String>,
    #[serde(default)]
    pub open_items: Vec<String>,
    #[serde(default)]
    pub artifacts: Vec<String>,
    /// budget | model_switch | routine_run | manual
    #[serde(default = "default_reason")]
    pub reason: String,
    pub model: Option<String>,
    pub context_window: Option<i64>,
}

fn default_reason() -> String {
    "manual".into()
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DependencyCondition { #[default] Result, Approval, Merged }
impl DependencyCondition {
    pub fn as_str(self) -> &'static str { match self { Self::Result => "result", Self::Approval => "approval", Self::Merged => "merged" } }
}

/// Store one dependency edge. `bot_thread_deps.condition` only allows
/// `result`/`approval` (V313 CHECK), so a `merged` edge is a `result` edge plus
/// a `bot_thread_dep_merged` row (V314).
fn insert_dep(conn: &rusqlite::Connection, thread_id: &str, dep: &str, condition: DependencyCondition) -> rusqlite::Result<()> {
    let column = if condition == DependencyCondition::Approval { "approval" } else { "result" };
    conn.execute("INSERT OR IGNORE INTO bot_thread_deps (thread_id, depends_on, condition) VALUES (?1, ?2, ?3)", params![thread_id, dep, column])?;
    if condition == DependencyCondition::Merged {
        conn.execute("INSERT OR IGNORE INTO bot_thread_dep_merged (thread_id, depends_on) VALUES (?1, ?2)", params![thread_id, dep])?;
    }
    Ok(())
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DepsBody {
    pub depends_on: Vec<String>,
    #[serde(default)]
    pub dependency_conditions: std::collections::BTreeMap<String, DependencyCondition>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TeamBody {
    pub bot_ids: Vec<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ListQuery {
    pub project_id: Option<String>,
    pub bot_id: Option<String>,
    #[serde(default)]
    pub include_resolved: bool,
    #[serde(default)]
    pub include_incognito: bool,
    /// Archived threads come back with `includeResolved` or `includeArchived`.
    #[serde(default)]
    pub include_archived: bool,
}

// ─── Persistence ────────────────────────────────────────────────────────────

fn now() -> String {
    chrono::Utc::now().to_rfc3339()
}

const COLS: &str = "t.id, t.bot_id, t.project_id, t.parent_thread_id, t.kind, t.incognito, t.title, t.objective, \
     t.success_criteria, t.status, t.status_line, t.todo, t.summary, t.checkpoint, t.current_session_id, \
     t.created_by, t.last_activity_at, t.resolved_at, t.created_at, t.user_id, t.archived_at, t.purpose, t.icon, t.color, t.origin, t.ordered_by_json";

struct Stored {
    view: ThreadView,
    user_id: String,
}

fn map_row(row: &Row<'_>) -> rusqlite::Result<Stored> {
    let todo: Vec<TodoItem> = row
        .get::<_, Option<String>>(11)?
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default();
    let done = todo.iter().filter(|t| t.state == "done").count();
    let status: String = row.get(9)?;
    let archived_at: Option<String> = row.get(20)?;
    Ok(Stored {
        view: ThreadView {
            id: row.get(0)?,
            bot_id: row.get(1)?,
            project_id: row.get(2)?,
            parent_thread_id: row.get(3)?,
            kind: row.get(4)?,
            incognito: row.get::<_, i64>(5)? != 0,
            title: row.get(6)?,
            objective: row.get(7)?,
            success_criteria: row.get(8)?,
            group: if archived_at.is_some() { "resolved" } else { group_of(&status) },
            status,
            status_line: row.get(10)?,
            progress: [done, todo.len()],
            todo,
            summary: row.get(12)?,
            result_revision: 0,
            approved_revision: None,
            needs_approval: false,
            checkpoint: row.get::<_, Option<String>>(13)?.and_then(|s| serde_json::from_str(&s).ok()),
            current_session_id: row.get(14)?,
            generation: 0,
            context_used: None,
            depends_on: vec![],
            dependency_conditions: Default::default(),
            created_by: row.get(15)?,
            ordered_by: order_source::from_stored(row.get::<_, Option<String>>(25)?.as_deref()),
            last_activity_at: row.get(16)?,
            resolved_at: row.get(17)?,
            archived: archived_at.is_some(),
            archived_at,
            purpose: row.get(21)?,
            icon: row.get(22)?,
            color: row.get(23)?,
            schedule: schedule_of_origin(row.get::<_, Option<String>>(24)?.as_deref()),
            worker_kind: "bot",
            result_kind: None,
            created_at: row.get(18)?,
            branch: None,
            prs: vec![],
            artifact_count: None,
        },
        user_id: row.get(19)?,
    })
}

/// `{cron, tz, routineId?}` from a thread's stored `origin` JSON, when it
/// carries a suggestion schedule (`bot_suggestions`).
pub(crate) fn schedule_of_origin(origin: Option<&str>) -> Option<Value> {
    let o: Value = serde_json::from_str(origin?).ok()?;
    let s = o.get("schedule")?;
    let cron = s.get("cron")?.as_str()?;
    let tz = s.get("tz").and_then(Value::as_str).unwrap_or("UTC");
    let mut out = json!({ "cron": cron, "tz": tz });
    if let Some(r) = o.get("scheduleRoutineId").and_then(Value::as_str) {
        out["routineId"] = json!(r);
    }
    Some(out)
}

/// Fill generation, context use and dependencies.
fn enrich(conn: &rusqlite::Connection, v: &mut ThreadView) -> rusqlite::Result<()> {
    v.result_revision = conn.query_row("SELECT result_revision FROM bot_threads WHERE id = ?1", params![v.id], |r| r.get(0))?;
    v.approved_revision = conn
        .query_row("SELECT result_revision FROM project_thread_approvals WHERE thread_id = ?1", params![v.id], |r| r.get(0))
        .optional()?;
    let gated: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM bot_thread_deps WHERE depends_on = ?1 AND condition = 'approval')",
        params![v.id],
        |r| r.get(0),
    )?;
    let has_result = v.summary.as_deref().is_some_and(|s| !s.trim().is_empty());
    v.result_kind = result_kind(v.summary.as_deref(), v.checkpoint.as_ref());
    let kinds: Option<(Option<String>, Option<String>)> = conn
        .query_row(
            "SELECT a.type, (SELECT b.type FROM bot_execution_bindings b WHERE b.bot_id = a.id) FROM agents a WHERE a.id = ?1",
            params![v.bot_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    if let Some((agent_type, binding)) = kinds {
        v.worker_kind = crate::coordinator_routes::worker_kind(agent_type.as_deref(), binding.as_deref());
    }
    v.needs_approval = gated
        && v.project_id.is_some()
        && matches!(v.status.as_str(), "review" | "done")
        && has_result
        && v.approved_revision != Some(v.result_revision);
    // A result that waits on the owner is "waiting" on every surface (rail glyph,
    // Needs you counts), even if the thread was already marked done.
    if v.needs_approval && v.archived_at.is_none() {
        v.group = "waiting";
    }
    let gen: Option<(i64, i64, Option<i64>)> = conn
        .query_row(
            "SELECT generation, tokens_used, context_window FROM bot_thread_sessions
             WHERE thread_id = ?1 ORDER BY generation DESC LIMIT 1",
            params![v.id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?;
    if let Some((g, used, window)) = gen {
        v.generation = g;
        v.context_used = window.filter(|w| *w > 0).map(|w| (used as f64 / w as f64).min(1.0));
    }
    let mut stmt = conn.prepare("SELECT depends_on FROM bot_thread_deps WHERE thread_id = ?1 ORDER BY depends_on")?;
    v.depends_on = stmt.query_map(params![v.id], |r| r.get(0))?.filter_map(Result::ok).collect();
    let mut stmt = conn.prepare("SELECT depends_on, condition FROM bot_thread_deps WHERE thread_id = ?1")?;
    v.dependency_conditions = stmt.query_map(params![v.id], |r| {
        let condition: String = r.get(1)?;
        Ok((r.get(0)?, if condition == "approval" { DependencyCondition::Approval } else { DependencyCondition::Result }))
    })?.collect::<rusqlite::Result<_>>()?;
    let mut stmt = conn.prepare("SELECT depends_on FROM bot_thread_dep_merged WHERE thread_id = ?1")?;
    let merged: Vec<String> = stmt.query_map(params![v.id], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
    for dep in merged {
        if let Some(c) = v.dependency_conditions.get_mut(&dep) {
            *c = DependencyCondition::Merged;
        }
    }
    v.prs = crate::thread_prs::prs_for_thread(conn, &v.id)?;
    v.branch = crate::thread_prs::stored_branch(conn, &v.id)?;
    v.artifact_count = v.checkpoint.as_ref().and_then(|c| c.get("artifacts")).and_then(Value::as_array).map(Vec::len);
    Ok(())
}

fn load(db: &DbHandle, id: &str) -> rusqlite::Result<Option<Stored>> {
    let conn = db.connect()?;
    let stored = conn
        .query_row(&format!("SELECT {COLS} FROM bot_threads t WHERE t.id = ?1"), params![id], map_row)
        .optional()?;
    match stored {
        Some(mut s) => {
            enrich(&conn, &mut s.view)?;
            Ok(Some(s))
        }
        None => Ok(None),
    }
}

/// Load a thread view by id (no owner check — callers already scoped it).
pub fn load_view(db: &DbHandle, id: &str) -> rusqlite::Result<Option<ThreadView>> {
    Ok(load(db, id)?.map(|s| s.view))
}

fn generations(db: &DbHandle, id: &str) -> rusqlite::Result<Vec<GenerationView>> {
    let conn = db.connect()?;
    let mut stmt = conn.prepare(
        "SELECT generation, session_id, model, context_window, tokens_used, reason, checkpoint_summary,
                started_at, ended_at
         FROM bot_thread_sessions WHERE thread_id = ?1 ORDER BY generation",
    )?;
    let rows = stmt.query_map(params![id], |r| {
        Ok(GenerationView {
            generation: r.get(0)?,
            session_id: r.get(1)?,
            model: r.get(2)?,
            context_window: r.get(3)?,
            tokens_used: r.get(4)?,
            reason: r.get(5)?,
            checkpoint_summary: r.get(6)?,
            started_at: r.get(7)?,
            ended_at: r.get(8)?,
        })
    })?;
    rows.collect()
}

/// Record a lifecycle event on the bot ledger, tagged with the thread.
pub(crate) fn ledger(db: &DbHandle, bot_id: &str, thread_id: &str, event_type: &str, actor: (&str, &str), payload: Value, session_id: Option<&str>) {
    let key = format!("{thread_id}:{event_type}:{}", uuid::Uuid::new_v4());
    let body = AppendEventBody {
        event_type: event_type.to_string(),
        actor: ActorBody { r#type: actor.0.to_string(), id: actor.1.to_string() },
        payload,
        occurred_at: None,
        session_id: session_id.map(str::to_string),
        goal_id: None,
        wih_id: None,
        task_id: None,
        run_id: None,
        idempotency_key: Some(key.clone()),
    };
    match append_event(db, bot_id, &body, &now()) {
        Ok(_) => {
            if let Ok(conn) = db.connect() {
                let _ = conn.execute(
                    "UPDATE bot_events SET thread_id = ?1 WHERE bot_id = ?2 AND idempotency_key = ?3",
                    params![thread_id, bot_id, key],
                );
            }
        }
        Err(e) => warn!(thread = %thread_id, error = %e, "failed to ledger thread event"),
    }
}

/// Existing bot chats become threads (generation 1) the first time they are
/// listed. Idempotent: sessions already attached to a thread are skipped.
pub fn sync_user_threads(db: &DbHandle, user_id: &str) -> rusqlite::Result<usize> {
    let conn = db.connect()?;
    let orphans: Vec<(String, String, bool, Option<String>)> = {
        let mut stmt = conn.prepare(
            "SELECT m.session_id,
                    COALESCE(json_extract(m.metadata, '$.botCanonicalFor'), json_extract(m.metadata, '$.botThreadOf')),
                    json_extract(m.metadata, '$.botCanonicalFor') IS NOT NULL,
                    json_extract(m.metadata, '$.projectId')
             FROM session_metadata m
             JOIN agents a ON a.id = COALESCE(json_extract(m.metadata, '$.botCanonicalFor'), json_extract(m.metadata, '$.botThreadOf'))
             WHERE a.user_id = ?1
               AND COALESCE(json_extract(m.metadata, '$.isGroupChat'), 0) = 0
               AND NOT EXISTS (SELECT 1 FROM bot_thread_sessions s WHERE s.session_id = m.session_id)
               AND EXISTS (SELECT 1 FROM project_session_memberships p WHERE p.session_id = m.session_id AND p.user_id = a.user_id)",
        )?;
        let rows = stmt.query_map(params![user_id], |r| Ok((r.get(0)?, r.get(1)?, r.get::<_, i64>(2)? != 0, r.get(3)?)))?;
        rows.filter_map(Result::ok).collect()
    };
    // Moved generations no longer have live bot_thread_sessions rows. They
    // are intentionally absent, not orphan chats to import under a new id.
    let trashed = crate::trash::trashed_ids(&conn, &["session", "chat"]);
    let orphans: Vec<_> = orphans.into_iter().filter(|(id, _, _, _)| !trashed.contains(id)).collect();
    let ts = now();
    for (session_id, bot_id, canonical, project_id) in &orphans {
        let id = uuid::Uuid::new_v4().to_string();
        let (kind, title) = if *canonical { ("standing", "Main chat") } else { ("task", "Thread") };
        conn.execute(
            "INSERT INTO bot_threads (id, user_id, bot_id, project_id, kind, title, status, current_session_id,
                 created_by, last_activity_at, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, 'idle', ?7, 'import', ?8, ?8, ?8)",
            params![id, user_id, bot_id, project_id, kind, title, session_id, ts],
        )?;
        conn.execute(
            "INSERT OR IGNORE INTO bot_thread_sessions (thread_id, generation, session_id, reason, started_at)
             VALUES (?1, 1, ?2, 'start', ?3)",
            params![id, session_id, ts],
        )?;
    }
    Ok(orphans.len())
}

fn list(db: &DbHandle, user_id: &str, q: &ListQuery) -> rusqlite::Result<Vec<ThreadView>> {
    let conn = db.connect()?;
    let mut sql = format!("SELECT {COLS} FROM bot_threads t WHERE t.user_id = ?1");
    let mut args: Vec<String> = vec![user_id.to_string()];
    if let Some(p) = &q.project_id {
        args.push(p.clone());
        sql.push_str(&format!(" AND t.project_id = ?{}", args.len()));
    }
    if let Some(b) = &q.bot_id {
        args.push(b.clone());
        sql.push_str(&format!(" AND t.bot_id = ?{}", args.len()));
    }
    if !q.include_resolved {
        sql.push_str(" AND t.status NOT IN ('done', 'failed', 'declined')");
        if !q.include_archived {
            sql.push_str(" AND t.archived_at IS NULL");
        }
    }
    if !q.include_incognito {
        sql.push_str(" AND t.incognito = 0");
    }
    sql.push_str(" ORDER BY t.last_activity_at DESC LIMIT 500");
    let mut stmt = conn.prepare(&sql)?;
    let rows: Vec<Stored> = stmt
        .query_map(rusqlite::params_from_iter(args.iter()), map_row)?
        .filter_map(Result::ok)
        .collect();
    let mut out = Vec::with_capacity(rows.len());
    for mut s in rows {
        enrich(&conn, &mut s.view)?;
        out.push(s.view);
    }
    Ok(out)
}

/// Reject a dependency that would make a cycle (A waits on B waits on A).
fn creates_cycle(conn: &rusqlite::Connection, thread_id: &str, depends_on: &[String]) -> rusqlite::Result<bool> {
    let mut frontier: Vec<String> = depends_on.to_vec();
    let mut seen = std::collections::HashSet::new();
    while let Some(next) = frontier.pop() {
        if next == thread_id {
            return Ok(true);
        }
        if !seen.insert(next.clone()) {
            continue;
        }
        let mut stmt = conn.prepare("SELECT depends_on FROM bot_thread_deps WHERE thread_id = ?1")?;
        let ups: Vec<String> = stmt.query_map(params![next], |r| r.get(0))?.filter_map(Result::ok).collect();
        frontier.extend(ups);
    }
    Ok(false)
}

fn valid_dependencies(conn: &rusqlite::Connection, owner: &str, project: Option<&str>, id: &str, deps: &[String], conditions: &std::collections::BTreeMap<String, DependencyCondition>) -> rusqlite::Result<bool> {
    if conditions.keys().any(|k| !deps.contains(k)) || creates_cycle(conn, id, deps)? { return Ok(false); }
    for dep in deps {
        let owned: bool = conn.query_row("SELECT EXISTS(SELECT 1 FROM bot_threads WHERE id = ?1 AND user_id = ?2 AND project_id IS ?3)", params![dep, owner, project], |r| r.get(0))?;
        if !owned { return Ok(false); }
    }
    Ok(true)
}

// ─── Runtime seam ───────────────────────────────────────────────────────────

/// gizzi operations a thread needs. Production calls gizzi; tests record.
pub trait ThreadRuntime: Send + Sync {
    fn create_session(
        &self,
        bot_id: &str,
        bot_name: &str,
        title: &str,
        canonical: bool,
        thread_id: &str,
    ) -> impl Future<Output = Result<String, String>> + Send;
    fn seed(&self, session_id: &str, text: &str) -> impl Future<Output = Result<(), String>> + Send;
    /// Apply a gizzi permission ruleset to a thread session (P8.3 channel tools).
    fn restrict(&self, _session_id: &str, _rules: Value) -> impl Future<Output = Result<(), String>> + Send {
        async { Ok(()) }
    }
    /// gizzi's native context handoff: ends `session_id`'s window with a
    /// checkpoint baton and continues in a fresh, linked session. Returns the
    /// new session id and the baton (`summary`, `decisions`, `openItems`,
    /// `artifacts`, `nextSteps`). `baton` set → gizzi uses it as written.
    fn handoff(
        &self,
        session_id: &str,
        reason: &str,
        context: &str,
        baton: Option<Value>,
    ) -> impl Future<Output = Result<(String, Value), String>> + Send;
    /// The session's lineage after it, oldest first: `(session_id, reason,
    /// baton)` for every window it handed off to. Empty when it is the head.
    fn successors(&self, _session_id: &str) -> impl Future<Output = Vec<(String, String, Value)>> + Send {
        async { Vec::new() }
    }
}

/// Thread handoff reasons → gizzi's (`threshold | model_switch | manual | quota`).
fn gizzi_reason(reason: &str) -> &'static str {
    match reason {
        "budget" | "threshold" => "threshold",
        "model_switch" => "model_switch",
        "quota" => "quota",
        _ => "manual",
    }
}

/// And back: gizzi-initiated handoffs recorded on the thread.
fn thread_reason(reason: &str) -> &str {
    if reason == "threshold" { "budget" } else { reason }
}

pub struct GizziRuntime {
    pub db: DbHandle,
}

impl ThreadRuntime for GizziRuntime {
    async fn create_session(&self, bot_id: &str, bot_name: &str, title: &str, canonical: bool, thread_id: &str) -> Result<String, String> {
        crate::agent_session_routes::create_bot_thread_session(&self.db, bot_id, bot_name, title, canonical, Some(thread_id)).await
    }
    async fn seed(&self, session_id: &str, text: &str) -> Result<(), String> {
        crate::agent_session_routes::seed_session_message(&self.db, session_id, text).await
    }
    async fn restrict(&self, session_id: &str, rules: Value) -> Result<(), String> {
        crate::agent_session_routes::restrict_session(session_id, rules).await
    }
    async fn handoff(&self, session_id: &str, reason: &str, context: &str, baton: Option<Value>) -> Result<(String, Value), String> {
        let (next, baton) = crate::agent_session_routes::gizzi_handoff(&self.db, session_id, gizzi_reason(reason), context, baton).await?;
        // The API's own per-session bag (bot flags, thread id, surface) moves
        // with the conversation to its new window.
        crate::agent_session_routes::carry_session_bag(&self.db, session_id, &next);
        Ok((next, baton))
    }
    async fn successors(&self, session_id: &str) -> Vec<(String, String, Value)> {
        let Ok(chain) = crate::agent_session_routes::gizzi_lineage(&self.db, session_id).await else {
            return Vec::new();
        };
        let Some(at) = chain.iter().position(|s| s["id"] == session_id) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for pair in chain[at..].windows(2) {
            let (prev, next) = (&pair[0], &pair[1]);
            let Some(id) = next["id"].as_str() else { break };
            crate::agent_session_routes::carry_session_bag(&self.db, prev["id"].as_str().unwrap_or_default(), id);
            out.push((
                id.to_string(),
                thread_reason(prev["handoff"]["reason"].as_str().unwrap_or("manual")).to_string(),
                prev["handoff"]["baton"].clone(),
            ));
        }
        out
    }
}

fn bot_name(db: &DbHandle, bot_id: &str) -> String {
    db.connect()
        .ok()
        .and_then(|c| {
            c.query_row(
                "SELECT COALESCE(json_extract(config, '$.botProfile.displayName'), name) FROM agents WHERE id = ?1",
                params![bot_id],
                |r| r.get::<_, String>(0),
            )
            .ok()
        })
        .unwrap_or_else(|| "Bot".into())
}

/// Create a thread; generation 1 adopts `session_id` or gets a new session.
/// Tools that write or send. A tainted thread (or a bot below `act_within_scope`) gets these
/// set to `ask`, so a hijacked model can only propose an action; the proposal becomes an
/// approval card. A `read_only` bot gets `deny`.
const WRITE_SEND_TOOLS: [&str; 10] = ["bash", "write", "edit", "send_agent_email", "message_agent", "project_send", "channel_*", "phone_*", "send_text", "send_email"];

/// The send tools a hosted agent can be allowed ([`crate::platform_agents::tool_rules`] patterns).
const PLATFORM_SEND_TOOLS: [&str; 4] = ["*phone_text*", "*phone_call*", "*allternit_mail*", "*agent_channel_post*"];

/// The gizzi permission ruleset for a thread session: the bot's channel rules, then the
/// envelope and taint restrictions.
///
/// A Platform agent (owner `platform:…`) shares its project's runtime with every other
/// account's agents, so its threads start from the same rules as its API sessions: deny
/// everything, then its own tools. Envelope and taint then tighten only the send tools it
/// was allowed: gizzi applies the last matching rule, so an `ask` on a tool the agent
/// lacks would loosen that tool's deny. Channel tool rules are owner settings a synthetic
/// project owner can't make, and are not read for it.
///
/// A bot with a seat cap also gets the cap's asks on top (`seat_caps::with_cap`).
pub fn session_rules(db: &DbHandle, bot_id: &str, channel: &str, tainted: bool) -> Option<Value> {
    let platform = db
        .connect()
        .ok()
        .and_then(|c| c.query_row("SELECT user_id FROM agents WHERE id = ?1", params![bot_id], |r| r.get::<_, String>(0)).ok())
        .is_some_and(|o| o.starts_with("platform:"));
    let mut rules: Vec<Value> = if platform {
        crate::platform_agents::tool_rules(&crate::platform_agents::agent_tools(db, bot_id)).as_array().cloned().unwrap_or_default()
    } else {
        crate::channel_tools::channel_rules(db, bot_id, channel).and_then(|v| v.as_array().cloned()).unwrap_or_default()
    };
    let envelope = crate::autonomy::own_envelope_of(db, bot_id);
    let action = match envelope.as_str() {
        "read_only" => Some("deny"),
        "draft" | "act_after_approval" => Some("ask"),
        _ => tainted.then_some("ask"),
    };
    if let Some(action) = action {
        let tighten: Vec<&str> = if platform {
            PLATFORM_SEND_TOOLS.into_iter().filter(|p| rules.iter().any(|r| r["permission"] == *p && r["action"] == "allow")).collect()
        } else {
            WRITE_SEND_TOOLS.to_vec()
        };
        for tool in tighten {
            rules.push(json!({ "permission": tool, "action": action, "pattern": "*" }));
        }
    }
    if crate::seat_caps::effective_of(db, bot_id).is_some() {
        rules = crate::seat_caps::with_cap(&rules);
    }
    (!rules.is_empty()).then(|| Value::Array(rules))
}

/// Re-apply the thread session's tool rules (call it when the trust floor drops).
pub async fn enforce_envelope(db: &DbHandle, thread_id: &str) {
    let row = db.connect().ok().and_then(|c| {
        let floor = crate::netops::provenance::trust_floor(&c, thread_id);
        c.query_row("SELECT bot_id, current_session_id, created_by FROM bot_threads WHERE id = ?1", params![thread_id], |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?, r.get::<_, String>(2)?)))
            .ok()
            .map(|(b, s, ch)| (b, s, ch, floor))
    });
    let Some((bot, Some(session), channel, floor)) = row else { return };
    if let Some(rules) = session_rules(db, &bot, &channel, floor.is_some_and(|f| f.tainted())) {
        if let Err(e) = crate::agent_session_routes::restrict_session(&session, rules).await {
            tracing::warn!(error = %e, thread_id, "couldn't tighten the thread's tool rules");
        }
    }
}

/// [`enforce_envelope`] from sync code, when a runtime is running.
pub fn enforce_envelope_bg(db: &DbHandle, thread_id: &str) {
    if let Ok(h) = tokio::runtime::Handle::try_current() {
        let (db, t) = (db.clone(), thread_id.to_string());
        h.spawn(async move { enforce_envelope(&db, &t).await });
    }
}

pub async fn create<R: ThreadRuntime>(db: &DbHandle, rt: &R, user_id: &str, mut body: CreateThreadBody) -> Result<ThreadView, String> {
    let _activity = crate::trash::activity_lease(db).await;
    if body.title.trim().is_empty() {
        return Err("title is required".into());
    }
    if body.kind != "standing" && body.kind != "task" {
        return Err("kind must be standing or task".into());
    }
    let status = body.status.clone().unwrap_or_else(|| "idle".into());
    if !STATUSES.contains(&status.as_str()) {
        return Err(format!("unknown status `{status}`"));
    }
    if let Some(project) = body.project_id.as_deref() {
        let conn = db.connect().map_err(|e| e.to_string())?;
        body.project_id = Some(crate::project_session_routes::canonical_project(&conn, user_id, project).map_err(|(_, e)| e.to_string())?);
    }
    let id = uuid::Uuid::new_v4().to_string();
    {
        let conn = db.connect().map_err(|e| e.to_string())?;
        if !valid_dependencies(&conn, user_id, body.project_id.as_deref(), &id, &body.depends_on, &body.dependency_conditions).map_err(|e| e.to_string())? {
            return Err("invalid dependencies: require same owner/project, no cycles, and conditions only on listed edges".into());
        }
    }
    let session_id = match body.session_id.clone() {
        Some(s) => {
            let c = db.connect().map_err(|e| e.to_string())?;
            crate::project_session_routes::owned_session(&c, user_id, &s).map_err(|(_, e)| e.to_string())?;
            s
        },
        None => rt.create_session(&body.bot_id, &bot_name(db, &body.bot_id), body.title.trim(), false, &id).await?,
    };
    // P8.3: the bot's tool rules for the channel this thread came from, plus the bot's envelope.
    let channel = body.created_by.as_deref().unwrap_or("user");
    if let Some(rules) = session_rules(db, &body.bot_id, channel, false) {
        if let Err(e) = rt.restrict(&session_id, rules).await {
            tracing::warn!(error = %e, channel, "couldn't apply the channel's tool rules");
        }
    }
    let ts = now();
    {
        let mut connection = db.connect().map_err(|e| e.to_string())?;
        let conn = connection.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate).map_err(|e| e.to_string())?;
        if !valid_dependencies(&conn, user_id, body.project_id.as_deref(), &id, &body.depends_on, &body.dependency_conditions).map_err(|e| e.to_string())? {
            return Err("dependency cycle".into());
        }
        conn.execute(
            "INSERT INTO bot_threads (id, user_id, bot_id, project_id, parent_thread_id, kind, incognito, title,
                 objective, success_criteria, status, todo, current_session_id, created_by, origin,
                 started_at, last_activity_at, created_at, updated_at, ordered_by_json)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?17, ?17, ?18)",
            params![
                id,
                user_id,
                body.bot_id,
                body.project_id,
                body.parent_thread_id,
                body.kind,
                body.incognito as i64,
                body.title.trim(),
                body.objective,
                body.success_criteria,
                status,
                serde_json::to_string(&body.todo).ok(),
                session_id,
                body.created_by.clone().unwrap_or_else(|| "user".into()),
                body.origin.as_ref().map(|o| o.to_string()),
                (group_of(&status) == "working").then(|| ts.clone()),
                ts,
                order_source::to_stored(&order_source::current()),
            ],
        )
        .map_err(|e| e.to_string())?;
        conn.execute(
            "INSERT INTO bot_thread_sessions (thread_id, generation, session_id, reason, started_at) VALUES (?1, 1, ?2, 'start', ?3)",
            params![id, session_id, ts],
        )
        .map_err(|e| e.to_string())?;
        for dep in &body.depends_on {
            insert_dep(&conn, &id, dep, body.dependency_conditions.get(dep).copied().unwrap_or_default()).map_err(|e| e.to_string())?;
        }
        if let Some(p) = &body.project_id {
            conn.execute(
                "INSERT OR IGNORE INTO project_bots (project_id, bot_id, added_at) VALUES (?1, ?2, ?3)",
                params![p, body.bot_id, ts],
            )
            .map_err(|e| e.to_string())?;
        }
        conn.commit().map_err(|e| e.to_string())?;
    }
    // Provenance: a thread made by the owner or by a bot/coordinator on the team starts trusted.
    // Threads from outside channels are labelled by their ingress (channel, email).
    let ingress = match channel {
        "bot" | "coordinator" => Some(crate::netops::provenance::Trust::Team),
        "user" | "routine" => Some(crate::netops::provenance::Trust::Owner),
        _ => None,
    };
    if let (Some(trust), Ok(conn)) = (ingress, db.connect()) {
        crate::netops::provenance::label(&conn, &id, trust, "thread", channel, body.objective.as_deref().unwrap_or(body.title.as_str()));
    }
    if !body.incognito {
        ledger(
            db,
            &body.bot_id,
            &id,
            "thread.created",
            ("user", user_id),
            json!({ "title": body.title.trim(), "kind": body.kind, "projectId": body.project_id, "createdBy": body.created_by }),
            Some(&session_id),
        );
    }
    load(db, &id).map_err(|e| e.to_string())?.map(|s| s.view).ok_or_else(|| "thread vanished".into())
}

/// What gizzi's baton can't know about a thread: its objective, done-when
/// and plan. Carried at the top of the next window's checkpoint.
fn thread_context(t: &ThreadView) -> String {
    let mut out = String::new();
    if let Some(p) = t.purpose.as_deref().filter(|p| !p.is_empty()) {
        out.push_str(&format!("Purpose of this thread: {p}\n"));
    }
    if let Some(o) = t.objective.as_deref() {
        out.push_str(&format!("Objective: {o}\n"));
    }
    if let Some(c) = t.success_criteria.as_deref() {
        out.push_str(&format!("Done when: {c}\n"));
    }
    if !t.todo.is_empty() {
        out.push_str("Plan:\n");
        for item in &t.todo {
            let mark = match item.state.as_str() { "done" => "[x]", "active" => "[~]", _ => "[ ]" };
            out.push_str(&format!("{mark} {}\n", item.text));
        }
    }
    out
}

fn strings(v: &Value, k: &str) -> Vec<String> {
    v.get(k).and_then(Value::as_array).map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect()).unwrap_or_default()
}

/// End the current generation and start the next one. gizzi does the
/// handoff itself (checkpoint baton on the thread's own model, linked
/// session); the thread records the new generation.
pub async fn do_handoff<R: ThreadRuntime>(db: &DbHandle, rt: &R, user_id: &str, id: &str, mut body: HandoffBody) -> Result<ThreadView, String> {
    let stored = load(db, id).map_err(|e| e.to_string())?.ok_or("thread not found")?;
    let t = stored.view;
    let context = thread_context(&t);
    let session = match t.current_session_id.as_deref() {
        Some(sid) => {
            let given = (!body.summary.trim().is_empty()).then(|| {
                json!({
                    "summary": body.summary.trim(),
                    "decisions": body.decisions,
                    "openItems": body.open_items,
                    "artifacts": body.artifacts,
                })
            });
            let (next, baton) = rt.handoff(sid, &body.reason, &context, given).await?;
            if body.summary.trim().is_empty() {
                body.summary = baton["summary"].as_str().unwrap_or_default().to_string();
            }
            for (field, key) in [(&mut body.decisions, "decisions"), (&mut body.open_items, "openItems"), (&mut body.artifacts, "artifacts")] {
                if field.is_empty() {
                    *field = strings(&baton, key);
                }
            }
            next
        }
        None => {
            // A thread with no window yet: start one from the thread's own state.
            if body.summary.trim().is_empty() {
                body.summary = t
                    .summary
                    .clone()
                    .or_else(|| t.status_line.clone())
                    .unwrap_or_else(|| format!("Continuing \"{}\" in a fresh context.", t.title));
            }
            let canonical = is_canonical(db, &t);
            let session = rt.create_session(&t.bot_id, &bot_name(db, &t.bot_id), &t.title, canonical, &t.id).await?;
            let mut seed = format!("[checkpoint: generation {}] Continuing this thread in a fresh context.\n\n{context}", t.generation.max(1));
            seed.push_str(&format!("\nWhere things stand:\n{}\n", body.summary.trim()));
            rt.seed(&session, &seed).await?;
            session
        }
    };
    advance(db, ("user", user_id), &t, &session, &body)?;
    load(db, id).map_err(|e| e.to_string())?.map(|s| s.view).ok_or_else(|| "thread vanished".into())
}

/// A conversation arriving from outside (email, phone, a chat channel) is
/// a thread (P6.2): the same conversation key continues its open thread,
/// a new one starts a task thread for the bot. Returns the thread's session.
pub async fn channel_thread<R: ThreadRuntime>(
    db: &DbHandle,
    rt: &R,
    bot_id: &str,
    channel: &str,
    key: &str,
    title: &str,
    objective: &str,
) -> Result<String, String> {
    channel_thread_under(db, rt, bot_id, channel, key, title, objective, None).await
}

/// [`channel_thread`] as a sub-thread of `parent` (a bot "@mentioned" in a
/// channel conversation that another bot's thread holds).
#[allow(clippy::too_many_arguments)]
pub async fn channel_thread_under<R: ThreadRuntime>(
    db: &DbHandle,
    rt: &R,
    bot_id: &str,
    channel: &str,
    key: &str,
    title: &str,
    objective: &str,
    parent: Option<&str>,
) -> Result<String, String> {
    let (owner, open): (Option<String>, Option<(String, Option<String>)>) = {
        let conn = db.connect().map_err(|e| e.to_string())?;
        let owner = conn
            .query_row("SELECT user_id FROM agents WHERE id = ?1", params![bot_id], |r| r.get::<_, String>(0))
            .ok();
        let open = conn
            .query_row(
                "SELECT id, current_session_id FROM bot_threads
                 WHERE bot_id = ?1 AND json_extract(origin, '$.channelKey') = ?2
                   AND status NOT IN ('done', 'failed', 'declined') AND archived_at IS NULL
                 ORDER BY updated_at DESC LIMIT 1",
                params![bot_id, key],
                |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?)),
            )
            .ok();
        (owner, open)
    };
    if let Some((_, Some(session))) = open {
        return Ok(session);
    }
    let user_id = owner.ok_or("that bot doesn't exist")?;
    let body: CreateThreadBody = serde_json::from_value(json!({
        "botId": bot_id,
        "title": title,
        "kind": "task",
        "objective": objective,
        "createdBy": channel,
        "origin": { "channel": channel, "channelKey": key },
        "parentThreadId": parent,
    }))
    .map_err(|e| e.to_string())?;
    // A bot that opens the conversation is named by its caller. Otherwise someone
    // outside wrote or called first, and the channel does not prove who.
    let order = order_source::current_or(OrderedBy::unknown_via(if channel == "phone" { "phone" } else { "outside_app" }));
    order_source::scope(order, create(db, rt, &user_id, body))
        .await?
        .current_session_id
        .ok_or_else(|| "the thread has no session".into())
}

/// "Re: Fwd: Pricing" → "pricing": one conversation, whatever the prefixes.
pub fn conversation_subject(subject: &str) -> String {
    let mut s = subject.trim();
    loop {
        let lower = s.to_ascii_lowercase();
        let cut = ["re:", "fw:", "fwd:", "aw:"].iter().find(|p| lower.starts_with(*p)).map(|p| p.len());
        match cut {
            Some(n) => s = s[n..].trim_start(),
            None => break,
        }
    }
    s.to_lowercase()
}

/// A routine's run (P4.4): its own standing thread, not the bot's main chat;
/// each run after the first starts a fresh generation whose checkpoint
/// carries the last run forward. Returns the session the run goes to.
pub async fn routine_generation<R: ThreadRuntime>(
    db: &DbHandle,
    rt: &R,
    user_id: &str,
    bot_id: &str,
    routine_id: &str,
    routine_name: &str,
    instruction: &str,
) -> Result<String, String> {
    let (known, runs): (Option<String>, i64) = db
        .connect()
        .ok()
        .and_then(|c| {
            c.query_row(
                "SELECT json_extract(metadata, '$.threadId'), COALESCE(json_extract(metadata, '$.threadRuns'), 0) FROM routines WHERE id = ?1",
                params![routine_id],
                |r| Ok((r.get::<_, Option<String>>(0)?, r.get::<_, i64>(1)?)),
            )
            .ok()
        })
        .unwrap_or((None, 0));
    let count_run = || {
        if let Ok(conn) = db.connect() {
            let _ = conn.execute(
                "UPDATE routines SET metadata = json_set(COALESCE(metadata, '{}'), '$.threadRuns', ?2) WHERE id = ?1",
                params![routine_id, runs + 1],
            );
        }
    };
    if let Some(id) = known {
        if let Some(stored) = load(db, &id).map_err(|e| e.to_string())? {
            let t = stored.view;
            let session = if runs == 0 {
                t.current_session_id.clone().ok_or("routine thread has no session")?
            } else {
                let body: HandoffBody = serde_json::from_value(json!({ "reason": "routine_run" })).map_err(|e| e.to_string())?;
                do_handoff(db, rt, user_id, &t.id, body)
                    .await?
                    .current_session_id
                    .ok_or("routine thread has no session")?
            };
            count_run();
            return Ok(session);
        }
    }
    let body: CreateThreadBody = serde_json::from_value(json!({
        "botId": bot_id,
        "title": routine_name,
        "kind": "standing",
        "objective": instruction,
        "createdBy": "routine",
    }))
    .map_err(|e| e.to_string())?;
    let t = order_source::scope(order_source::person(db, user_id, Some("routine")), create(db, rt, user_id, body)).await?;
    if let Ok(conn) = db.connect() {
        let _ = conn.execute(
            "UPDATE routines SET metadata = json_set(COALESCE(metadata, '{}'), '$.threadId', ?2) WHERE id = ?1",
            params![routine_id, t.id],
        );
    }
    let session = t.current_session_id.ok_or("routine thread has no session")?;
    if let Ok(conn) = db.connect() {
        let _ = conn.execute(
            "UPDATE routines SET metadata = json_set(COALESCE(metadata, '{}'), '$.threadRuns', 1) WHERE id = ?1",
            params![routine_id],
        );
    }
    Ok(session)
}

/// When gizzi handed a thread's window off on its own (its window crossed
/// the threshold between turns), record the generations it made. Returns
/// whether the thread moved.
pub async fn sync_lineage<R: ThreadRuntime>(db: &DbHandle, rt: &R, id: &str) -> Result<bool, String> {
    let Some(stored) = load(db, id).map_err(|e| e.to_string())? else {
        return Ok(false);
    };
    let Some(current) = stored.view.current_session_id.clone() else {
        return Ok(false);
    };
    let successors = rt.successors(&current).await;
    for (session, reason, baton) in &successors {
        let t = load(db, id).map_err(|e| e.to_string())?.ok_or("thread vanished")?.view;
        let body = HandoffBody {
            summary: baton["summary"].as_str().unwrap_or_default().to_string(),
            decisions: strings(baton, "decisions"),
            open_items: strings(baton, "openItems"),
            artifacts: strings(baton, "artifacts"),
            reason: reason.clone(),
            model: baton["model"]["modelID"].as_str().map(str::to_string),
            context_window: None,
        };
        advance(db, ("system", "gizzi"), &t, session, &body)?;
    }
    Ok(!successors.is_empty())
}

pub(crate) fn is_canonical(db: &DbHandle, t: &ThreadView) -> bool {
    db.connect()
        .ok()
        .and_then(|c| {
            c.query_row(
                "SELECT json_extract(config, '$.canonicalThreadId') FROM agents WHERE id = ?1",
                params![t.bot_id],
                |r| r.get::<_, Option<String>>(0),
            )
            .ok()
            .flatten()
        })
        .map_or(false, |pin| Some(pin) == t.current_session_id)
}

/// Close the current generation with its checkpoint and open `session` as the next.
/// A hand-off can finish while its caller is gone. `sync_user_threads` then sees
/// the new session with no thread and imports it as its own "Thread", and gizzi
/// keeps returning that session for every later hand-off. The import is the same
/// conversation, so it folds back into the thread being advanced.
fn fold_imported_copy(conn: &rusqlite::Connection, t: &ThreadView, session: &str) -> rusqlite::Result<()> {
    let copy: Option<String> = conn
        .query_row(
            "SELECT b.id FROM bot_threads b
             JOIN bot_thread_sessions s ON s.thread_id = b.id
             WHERE s.session_id = ?1 AND b.id != ?2 AND b.bot_id = ?3 AND b.created_by = 'import'
               AND (SELECT COUNT(*) FROM bot_thread_sessions o WHERE o.thread_id = b.id) = 1",
            params![session, t.id, t.bot_id],
            |r| r.get(0),
        )
        .optional()?;
    if let Some(copy) = copy {
        conn.execute("UPDATE bot_events SET thread_id = ?2 WHERE thread_id = ?1", params![copy, t.id])?;
        conn.execute("DELETE FROM bot_thread_sessions WHERE thread_id = ?1", params![copy])?;
        conn.execute("DELETE FROM bot_threads WHERE id = ?1", params![copy])?;
    }
    Ok(())
}

fn advance(db: &DbHandle, actor: (&str, &str), t: &ThreadView, session: &str, body: &HandoffBody) -> Result<(), String> {
    let canonical = is_canonical(db, t);
    let next_gen = t.generation.max(1) + 1;
    let ts = now();
    let carried = json!({
        "summary": body.summary.trim(),
        "decisions": body.decisions,
        "openItems": body.open_items,
        "artifacts": body.artifacts,
        "generation": next_gen - 1,
    });
    {
        let conn = db.connect().map_err(|e| e.to_string())?;
        fold_imported_copy(&conn, t, session).map_err(|e| e.to_string())?;
        conn.execute(
            "INSERT INTO bot_thread_sessions (thread_id, generation, session_id, model, context_window, reason, started_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![t.id, next_gen, session, body.model, body.context_window, body.reason, ts],
        )
        .map_err(|e| e.to_string())?;
        conn.execute(
            "UPDATE bot_thread_sessions SET ended_at = ?3, checkpoint_summary = ?4 WHERE thread_id = ?1 AND generation = ?2",
            params![t.id, next_gen - 1, ts, body.summary.trim()],
        )
        .map_err(|e| e.to_string())?;
        conn.execute(
            "UPDATE bot_threads SET current_session_id = ?2, checkpoint = ?3, last_activity_at = ?4, updated_at = ?4 WHERE id = ?1",
            params![t.id, session, carried.to_string(), ts],
        )
        .map_err(|e| e.to_string())?;
        if canonical {
            conn.execute(
                "UPDATE agents SET config = json_set(COALESCE(config, '{}'), '$.canonicalThreadId', ?2) WHERE id = ?1",
                params![t.bot_id, session],
            )
            .map_err(|e| e.to_string())?;
        }
    }
    // Vendor threads: the old generation's remote context starts closing.
    crate::gateway_runner::on_generation_advanced(db, &t.id, next_gen - 1);
    if !t.incognito {
        ledger(
            db,
            &t.bot_id,
            &t.id,
            "thread.checkpointed",
            actor,
            json!({ "generation": next_gen, "reason": body.reason, "carried": carried }),
            Some(session),
        );
    }
    Ok(())
}

// ─── Handlers ───────────────────────────────────────────────────────────────

fn err(status: StatusCode, message: impl Into<String>) -> Response {
    (status, Json(json!({ "error": message.into() }))).into_response()
}

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> rusqlite::Result<T> + Send + 'static) -> Result<T, Response> {
    match tokio::task::spawn_blocking(f).await {
        Ok(Ok(v)) => Ok(v),
        Ok(Err(e)) => {
            warn!(error = %e, "thread DB error");
            Err(err(StatusCode::INTERNAL_SERVER_ERROR, "database error"))
        }
        Err(e) => {
            warn!(error = %e, "thread DB task panicked");
            Err(err(StatusCode::INTERNAL_SERVER_ERROR, "database error"))
        }
    }
}

/// Load a thread the caller owns.
async fn owned(state: &AppState, user: &AuthUser, id: &str) -> Result<ThreadView, Response> {
    let db = state.db.clone();
    let id = id.to_string();
    match blocking(move || load(&db, &id)).await? {
        Some(s) if s.user_id == user.user_id => Ok(s.view),
        _ => Err(err(StatusCode::NOT_FOUND, "thread not found")),
    }
}

async fn list_threads(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    Query(q): Query<ListQuery>,
) -> Response {
    let db = state.db.clone();
    let uid = user.user_id.clone();
    match blocking(move || {
        sync_user_threads(&db, &uid)?;
        list(&db, &uid, &q)
    })
    .await
    {
        Ok(threads) => Json(json!({ "threads": threads })).into_response(),
        Err(r) => r,
    }
}

async fn create_thread(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    credential: Option<Extension<CredentialContext>>,
    headers: HeaderMap,
    Json(raw): Json<Value>,
) -> Response {
    let body: CreateThreadBody = match serde_json::from_value(raw.clone()) {
        Ok(b) => b,
        Err(e) => return err(StatusCode::BAD_REQUEST, format!("invalid thread: {e}")),
    };
    let look = match serde_json::from_value::<LookBody>(raw).map_err(|e| e.to_string()).and_then(LookBody::checked) {
        Ok(l) => l,
        Err(e) => return err(StatusCode::BAD_REQUEST, e),
    };
    if !verify_bot_ownership(&state, &user.user_id, &body.bot_id).await {
        return err(StatusCode::FORBIDDEN, "bot not found or access denied");
    }
    let rt = GizziRuntime { db: state.db.clone() };
    let order = order_source::from_request(&state, &headers, &user, credential.as_ref().map(|c| &c.0), Some("chat")).await;
    match order_source::scope(order, create(&state.db, &rt, &user.user_id, body)).await {
        Ok(mut t) => {
            if look.purpose.is_some() || look.icon.is_some() || look.color.is_some() {
                let db = state.db.clone();
                let tid = t.id.clone();
                if let Err(r) = blocking(move || set_look(&db, &tid, &look)).await {
                    return r;
                }
                if let Ok(Some(fresh)) = load_view(&state.db, &t.id) {
                    t = fresh;
                }
            }
            (StatusCode::CREATED, Json(json!({ "thread": t }))).into_response()
        }
        Err(e) if e.contains("required") || e.contains("unknown") || e.contains("kind") || e.contains("cycle") || e.contains("dependencies") => {
            err(StatusCode::BAD_REQUEST, e)
        }
        Err(e) => err(StatusCode::BAD_GATEWAY, e),
    }
}

async fn get_thread(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    Path(id): Path<String>,
) -> Response {
    if let Err(r) = owned(&state, &user, &id).await {
        return r;
    }
    // Pick up windows gizzi handed off on its own since the last read.
    let rt = GizziRuntime { db: state.db.clone() };
    if let Err(e) = sync_lineage(&state.db, &rt, &id).await {
        warn!(error = %e, thread = %id, "thread lineage sync failed");
    }
    // PR state and checks (snapshot, at most once a minute per PR).
    crate::thread_prs::refresh_thread(&state, &id).await;
    let mut t = match owned(&state, &user, &id).await {
        Ok(t) => t,
        Err(r) => return r,
    };
    if let Some(session) = t.current_session_id.clone() {
        if let Some(branch) = crate::agent_session_routes::session_branch(&session).await {
            t.branch = Some(branch);
        }
    }
    let db = state.db.clone();
    match blocking(move || generations(&db, &id)).await {
        Ok(gens) => Json(json!({ "thread": t, "generations": gens })).into_response(),
        Err(r) => r,
    }
}

async fn thread_by_session(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    Path(session_id): Path<String>,
) -> Response {
    let db = state.db.clone();
    let uid = user.user_id.clone();
    let found = blocking(move || {
        sync_user_threads(&db, &uid)?;
        db.connect()?
            .query_row(
                "SELECT thread_id FROM bot_thread_sessions WHERE session_id = ?1",
                params![session_id],
                |r| r.get::<_, String>(0),
            )
            .optional()
    })
    .await;
    match found {
        Ok(Some(id)) => match owned(&state, &user, &id).await {
            Ok(t) => Json(json!({ "thread": t })).into_response(),
            Err(r) => r,
        },
        Ok(None) => err(StatusCode::NOT_FOUND, "no thread for that session"),
        Err(r) => r,
    }
}

pub(crate) async fn patch_thread(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    Path(id): Path<String>,
    Json(body): Json<PatchThreadBody>,
) -> Response {
    let before = match owned(&state, &user, &id).await {
        Ok(t) => t,
        Err(r) => return r,
    };
    if body.project_id.as_deref().is_some_and(|p| Some(p) != before.project_id.as_deref()) {
        return err(StatusCode::CONFLICT, "change membership with the project session attach endpoint");
    }
    if let Some(s) = body.status.as_deref() {
        if !STATUSES.contains(&s) {
            return err(StatusCode::BAD_REQUEST, format!("unknown status `{s}`"));
        }
    }
    if let Some(u) = body.urgency.as_deref() {
        if u != "urgent" && u != "normal" {
            return err(StatusCode::BAD_REQUEST, "urgency must be urgent or normal");
        }
    }
    let look = match (LookBody { purpose: body.purpose.clone(), icon: body.icon.clone(), color: body.color.clone() }).checked() {
        Ok(l) => l,
        Err(e) => return err(StatusCode::BAD_REQUEST, e),
    };
    let urgency = body.urgency.clone();
    let db = state.db.clone();
    let tid = id.clone();
    let status_changed = body.status.as_deref().filter(|s| *s != before.status).map(str::to_string);
    let res = blocking(move || {
        let ts = now();
        let conn = db.connect()?;
        conn.execute(
            "UPDATE bot_threads SET
                 title = COALESCE(?2, title), objective = COALESCE(?3, objective),
                 success_criteria = COALESCE(?4, success_criteria), status = COALESCE(?5, status),
                 status_line = COALESCE(?6, status_line), todo = COALESCE(?7, todo),
                 summary = COALESCE(?8, summary), project_id = COALESCE(?9, project_id),
                 started_at = CASE WHEN ?5 IN ('working', 'planning') AND started_at IS NULL THEN ?10 ELSE started_at END,
                 resolved_at = CASE WHEN ?5 IN ('done', 'failed', 'declined') THEN ?10
                                    WHEN ?5 IS NOT NULL THEN NULL ELSE resolved_at END,
                 last_activity_at = ?10, updated_at = ?10
             WHERE id = ?1",
            params![
                tid,
                body.title,
                body.objective,
                body.success_criteria,
                body.status,
                body.status_line,
                body.todo.as_ref().and_then(|t| serde_json::to_string(t).ok()),
                body.summary,
                body.project_id,
                ts
            ],
        )?;
        if look.purpose.is_some() || look.icon.is_some() || look.color.is_some() {
            set_look(&db, &tid, &look)?;
        }
        load(&db, &tid)
    })
    .await;
    match res {
        Ok(Some(s)) => {
            // Close-out (W3): resolving or pausing a thread ends its task
            // grants and stops the reminders/routines tied to it; coming back
            // from either turns the routines back on.
            if let Some(to) = status_changed.as_deref() {
                let db = state.db.clone();
                let tid = s.view.id.clone();
                let closing = matches!(to, "done" | "failed" | "declined");
                let pausing = to == "paused";
                let reopening = (before.group == "resolved" || before.status == "paused") && !closing && !pausing && !s.view.archived;
                if closing || pausing || reopening {
                    tokio::spawn(async move {
                        if closing {
                            crate::thread_closeout::thread_closed(&db, &tid).await;
                        } else if pausing {
                            crate::thread_closeout::thread_paused(&db, &tid).await;
                        } else {
                            crate::thread_closeout::thread_reopened(&db, &tid).await;
                        }
                    });
                }
            }
            // A running thread that stops frees its bot for the next delegated task.
            if matches!(before.status.as_str(), "working" | "planning") && !matches!(s.view.status.as_str(), "working" | "planning") {
                if let Some(project_id) = s.view.project_id.clone() {
                    let next = crate::delegate_routes::pump(&state.db, &project_id, &s.view.bot_id);
                    if !next.is_empty() {
                        let st = state.clone();
                        let uid = user.user_id.clone();
                        tokio::spawn(async move {
                            let rt = crate::coordinator_routes::GizziCoordinator { state: st.clone() };
                            crate::coordinator_routes::start_threads(&st.db, &rt, &uid, &project_id, next).await;
                        });
                    }
                }
            }
            // A thread reaching review/done may unblock queued dependents.
            if matches!(s.view.status.as_str(), "review" | "done") {
                if let Some(project_id) = s.view.project_id.clone() {
                    let ready = crate::coordinator_routes::ready_dependents(&state.db, &project_id, &s.view.id);
                    if !ready.is_empty() {
                        let st = state.clone();
                        let uid = user.user_id.clone();
                        tokio::spawn(async move {
                            let rt = crate::coordinator_routes::GizziCoordinator { state: st.clone() };
                            crate::coordinator_routes::start_threads(&st.db, &rt, &uid, &project_id, ready).await;
                        });
                    }
                }
            }
            if let (Some(status), false) = (status_changed, s.view.incognito) {
                let event = if before.group == "resolved" && s.view.group != "resolved" { "thread.resumed" } else { event_for_status(&status) };
                let mut payload = json!({ "from": before.status, "to": status, "statusLine": s.view.status_line });
                if event == "thread.needs_user" {
                    payload["urgency"] = json!(urgency.as_deref().unwrap_or("normal"));
                }
                ledger(
                    &state.db,
                    &s.view.bot_id,
                    &s.view.id,
                    event,
                    ("user", &user.user_id),
                    payload,
                    s.view.current_session_id.as_deref(),
                );
            }
            Json(json!({ "thread": s.view })).into_response()
        }
        Ok(None) => err(StatusCode::NOT_FOUND, "thread not found"),
        Err(r) => r,
    }
}

pub(crate) async fn resolve_thread(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    Path(id): Path<String>,
    Json(body): Json<ResolveBody>,
) -> Response {
    if body.status != "done" && body.status != "failed" {
        return err(StatusCode::BAD_REQUEST, "status must be done or failed");
    }
    let t = match owned(&state, &user, &id).await {
        Ok(t) => t,
        Err(r) => return r,
    };
    if t.kind == "standing" {
        return err(StatusCode::CONFLICT, "standing threads don't resolve; pause them instead");
    }
    patch_thread(
        State(state),
        Extension(user),
        Path(id),
        Json(PatchThreadBody { status: Some(body.status), summary: body.summary, ..Default::default() }),
    )
    .await
}

/// What reopening does, for a follow-up sent from the project chat to a
/// finished or paused thread: `working` again, tied routines back on, and
/// `thread.resumed` in the bot's ledger.
pub(crate) async fn reopen_for_follow_up(db: &DbHandle, thread_id: &str, actor: (&str, &str)) -> Result<(), String> {
    let before = load_view(db, thread_id).map_err(|e| e.to_string())?.ok_or("thread not found")?;
    {
        let conn = db.connect().map_err(|e| e.to_string())?;
        let ts = now();
        conn.execute(
            "UPDATE bot_threads SET status = 'working', resolved_at = NULL, started_at = COALESCE(started_at, ?2),
                 last_activity_at = ?2, updated_at = ?2
             WHERE id = ?1",
            params![thread_id, ts],
        )
        .map_err(|e| e.to_string())?;
    }
    let (d, tid) = (db.clone(), thread_id.to_string());
    tokio::spawn(async move { crate::thread_closeout::thread_reopened(&d, &tid).await });
    if !before.incognito {
        ledger(
            db,
            &before.bot_id,
            &before.id,
            "thread.resumed",
            actor,
            json!({ "from": before.status, "to": "working", "statusLine": before.status_line }),
            before.current_session_id.as_deref(),
        );
    }
    Ok(())
}

/// Archive or unarchive a thread (V277). Archiving closes it (close-out
/// hook: grants revoked, tied reminders/routines stopped); its transcript stays
/// readable. Unarchiving reopens it unless its status is already resolved.
pub async fn set_archived(db: &DbHandle, id: &str, archived: bool, actor: (&str, &str)) -> Result<ThreadView, String> {
    let before = load(db, id).map_err(|e| e.to_string())?.ok_or("thread not found")?.view;
    if before.archived == archived {
        return Ok(before);
    }
    {
        let conn = db.connect().map_err(|e| e.to_string())?;
        let ts = now();
        conn.execute(
            "UPDATE bot_threads SET archived_at = CASE WHEN ?2 THEN ?3 ELSE NULL END, updated_at = ?3 WHERE id = ?1",
            params![id, archived, ts],
        )
        .map_err(|e| e.to_string())?;
    }
    let after = load(db, id).map_err(|e| e.to_string())?.ok_or("thread not found")?.view;
    if !after.incognito {
        ledger(
            db,
            &after.bot_id,
            &after.id,
            if archived { "thread.archived" } else { "thread.unarchived" },
            actor,
            json!({ "status": after.status }),
            after.current_session_id.as_deref(),
        );
    }
    if archived {
        crate::thread_closeout::thread_closed(db, id).await;
    } else if group_of(&after.status) != "resolved" && after.status != "paused" {
        crate::thread_closeout::thread_reopened(db, id).await;
    }
    Ok(after)
}

/// Three first tasks for a thread with a purpose, written by the bot's brain
/// through the same one-shot completion path the rest of the API uses. A
/// static fallback comes back (`source: "fallback"`) when the call fails, so
/// the chips always have something to offer.
pub fn fallback_starters(purpose: &str) -> Vec<String> {
    let p = purpose.trim().trim_end_matches('.');
    vec![
        format!("Outline a plan for: {p}"),
        format!("What do you need from me to get going on: {p}?"),
        format!("Suggest the first three tasks for: {p}"),
    ]
}

/// Parse a model reply into at most three one-line tasks (JSON array or lines).
pub fn parse_starters(reply: &str) -> Vec<String> {
    let trimmed = reply.trim();
    let from_json = trimmed.find('[').zip(trimmed.rfind(']')).and_then(|(a, b)| serde_json::from_str::<Vec<String>>(&trimmed[a..=b]).ok());
    let lines: Vec<String> = match from_json {
        Some(v) => v.into_iter().map(|l| l.trim().to_string()).collect(),
        None => trimmed
            .lines()
            .map(|l| l.trim().trim_start_matches(|c: char| c == '-' || c == '*' || c == ' ').trim_start_matches(|c: char| c.is_ascii_digit()).trim_start_matches(['.', ')']).trim().to_string())
            .collect(),
    };
    lines.into_iter().filter(|l| !l.is_empty() && l.chars().count() <= 200).take(3).collect()
}

async fn thread_starters(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    Path(id): Path<String>,
) -> Response {
    let t = match owned(&state, &user, &id).await {
        Ok(t) => t,
        Err(r) => return r,
    };
    let Some(purpose) = t.purpose.clone().filter(|p| !p.is_empty()) else {
        return err(StatusCode::BAD_REQUEST, "this thread has no purpose");
    };
    let bot = bot_name(&state.db, &t.bot_id);
    let system = format!(
        "You are {bot}. A thread was just opened for this purpose: {purpose}. Suggest exactly three first tasks the user could ask you to do there. \
         Each is one short imperative sentence the user would send as their own message. Reply with a JSON array of three strings and nothing else."
    );
    let reply = crate::gizzi_completion::complete_ephemeral("Suggest the three starter tasks.", Some(&system), None).await;
    let parsed = reply.as_deref().map(parse_starters).unwrap_or_default();
    if parsed.len() == 3 {
        Json(json!({ "starters": parsed, "source": "model" })).into_response()
    } else {
        Json(json!({ "starters": fallback_starters(&purpose), "source": "fallback" })).into_response()
    }
}

async fn archive_thread(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    Path(id): Path<String>,
) -> Response {
    let t = match owned(&state, &user, &id).await {
        Ok(t) => t,
        Err(r) => return r,
    };
    if t.kind == "standing" && is_canonical(&state.db, &t) {
        return err(StatusCode::CONFLICT, "a bot's main chat can't be archived");
    }
    match set_archived(&state.db, &id, true, ("user", &user.user_id)).await {
        Ok(t) => Json(json!({ "thread": t })).into_response(),
        Err(e) => err(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

async fn unarchive_thread(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    Path(id): Path<String>,
) -> Response {
    if let Err(r) = owned(&state, &user, &id).await {
        return r;
    }
    match set_archived(&state.db, &id, false, ("user", &user.user_id)).await {
        Ok(t) => Json(json!({ "thread": t })).into_response(),
        Err(e) => err(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

async fn report_usage(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    Path(id): Path<String>,
    Json(body): Json<UsageBody>,
) -> Response {
    if let Err(r) = owned(&state, &user, &id).await {
        return r;
    }
    // gizzi hands a full window off by itself after the turn; when it has,
    // the report is for a closed window and the thread already moved on.
    let rt = GizziRuntime { db: state.db.clone() };
    match sync_lineage(&state.db, &rt, &id).await {
        Ok(true) => {
            let t = match owned(&state, &user, &id).await {
                Ok(t) => t,
                Err(r) => return r,
            };
            return Json(json!({ "contextUsed": null, "shouldHandoff": false, "handedOff": true, "thread": t, "threshold": HANDOFF_FRACTION }))
                .into_response();
        }
        Ok(false) => {}
        Err(e) => warn!(error = %e, thread = %id, "thread lineage sync failed"),
    }
    let t = match owned(&state, &user, &id).await {
        Ok(t) => t,
        Err(r) => return r,
    };
    let db = state.db.clone();
    let res = blocking(move || {
        let conn = db.connect()?;
        let (stored_window, stored_model): (Option<i64>, Option<String>) = conn.query_row(
            "SELECT context_window, model FROM bot_thread_sessions WHERE thread_id = ?1 AND generation = ?2",
            params![t.id, t.generation.max(1)],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        conn.execute(
            "UPDATE bot_thread_sessions SET tokens_used = ?3,
                 context_window = COALESCE(?4, context_window), model = COALESCE(?5, model)
             WHERE thread_id = ?1 AND generation = ?2",
            params![t.id, t.generation.max(1), body.tokens_used, body.context_window, body.model],
        )?;
        let window = body.context_window.or(stored_window);
        let fraction = window.filter(|w| *w > 0).map(|w| body.tokens_used as f64 / w as f64);
        let switched_down = matches!((stored_window, body.context_window), (Some(old), Some(new)) if new < old)
            && body.model.is_some()
            && body.model != stored_model;
        let should = fraction.map_or(false, |f| f >= HANDOFF_FRACTION);
        let reason = if switched_down && should { Some("model_switch") } else if should { Some("budget") } else { None };
        Ok(json!({ "contextUsed": fraction, "shouldHandoff": should, "reason": reason, "threshold": HANDOFF_FRACTION }))
    })
    .await;
    match res {
        Ok(v) => Json(v).into_response(),
        Err(r) => r,
    }
}

async fn handoff(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    Path(id): Path<String>,
    Json(body): Json<HandoffBody>,
) -> Response {
    if let Err(r) = owned(&state, &user, &id).await {
        return r;
    }
    let rt = GizziRuntime { db: state.db.clone() };
    match do_handoff(&state.db, &rt, &user.user_id, &id, body).await {
        Ok(t) => Json(json!({ "thread": t })).into_response(),
        Err(e) => err(StatusCode::BAD_GATEWAY, e),
    }
}

async fn set_deps(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    Path(id): Path<String>,
    Json(body): Json<DepsBody>,
) -> Response {
    if let Err(r) = owned(&state, &user, &id).await {
        return r;
    }
    let db = state.db.clone();
    let tid = id.clone();
    let res = blocking(move || {
        let mut connection = db.connect()?;
        let conn = connection.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let project: Option<String> = conn.query_row("SELECT project_id FROM bot_threads WHERE id = ?1 AND user_id = ?2", params![tid, user.user_id], |r| r.get(0))?;
        if !valid_dependencies(&conn, &user.user_id, project.as_deref(), &tid, &body.depends_on, &body.dependency_conditions)? { return Ok(None); }
        conn.execute("DELETE FROM bot_thread_deps WHERE thread_id = ?1", params![tid])?;
        conn.execute("DELETE FROM bot_thread_dep_merged WHERE thread_id = ?1", params![tid])?;
        for dep in &body.depends_on {
            insert_dep(&conn, &tid, dep, body.dependency_conditions.get(dep).copied().unwrap_or_default())?;
        }
        conn.commit()?;
        load(&db, &tid)
    })
    .await;
    match res {
        Ok(Some(s)) => Json(json!({ "thread": s.view })).into_response(),
        Ok(None) => err(StatusCode::BAD_REQUEST, "invalid dependencies: require same owner/project, no cycles, and conditions only on listed edges"),
        Err(r) => r,
    }
}

/// Bot projects for the Bots launch: every project with a bot team (or
/// tagged `metadata.kind = "bots"`), its team, and live thread counts per
/// panel group — "Cloud pricing launch · 1 waiting · 1 working".
pub fn bot_project_overview(db: &DbHandle, user_id: &str) -> rusqlite::Result<Vec<Value>> {
    let conn = db.connect()?;
    let mut stmt = conn.prepare(
        "SELECT p.id, p.title, p.description, p.metadata, p.updated_at,
                (SELECT MAX(t.last_activity_at) FROM bot_threads t WHERE t.project_id = p.id AND t.incognito = 0)
         FROM cowork_projects p
         WHERE p.user_id = ?1
           AND json_extract(p.metadata, '$.workspace.key') IS NULL
           AND (EXISTS (SELECT 1 FROM project_bots b WHERE b.project_id = p.id)
                OR json_extract(p.metadata, '$.kind') = 'bots')",
    )?;
    let projects: Vec<(String, String, Option<String>, Option<String>, Option<String>, Option<String>)> = stmt
        .query_map(params![user_id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?)))?
        .filter_map(Result::ok)
        .collect();
    let mut out = Vec::with_capacity(projects.len());
    for (id, title, description, metadata, updated, last_thread) in projects {
        let mut team_stmt = conn.prepare("SELECT bot_id FROM project_bots WHERE project_id = ?1 ORDER BY added_at")?;
        let team: Vec<String> = team_stmt.query_map(params![id], |r| r.get(0))?.filter_map(Result::ok).collect();
        let mut counts = json!({ "waiting": 0, "working": 0, "queued": 0, "idle": 0, "resolved": 0 });
        let mut c_stmt = conn.prepare("SELECT status, COUNT(*) FROM bot_threads WHERE project_id = ?1 AND incognito = 0 GROUP BY status")?;
        for row in c_stmt.query_map(params![id], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))? {
            let (status, n) = row?;
            let g = group_of(&status);
            counts[g] = json!(counts[g].as_i64().unwrap_or(0) + n);
        }
        let meta: Value = metadata.and_then(|m| serde_json::from_str(&m).ok()).unwrap_or(Value::Null);
        let activity = match (last_thread, updated) {
            (Some(a), Some(b)) => Some(if a > b { a } else { b }),
            (a, b) => a.or(b),
        };
        out.push(json!({
            "id": id,
            "title": title,
            "description": description,
            "botIds": team,
            "counts": counts,
            "lastActivityAt": activity,
            "archived": meta.get("archived").and_then(Value::as_bool).unwrap_or(false),
            "favorite": meta.get("favorite").and_then(Value::as_bool).unwrap_or(false),
            "status": meta.get("status").cloned().unwrap_or(Value::Null),
        }));
    }
    out.sort_by(|a, b| b["lastActivityAt"].as_str().cmp(&a["lastActivityAt"].as_str()));
    Ok(out)
}

async fn bot_projects(State(state): State<Arc<AppState>>, Extension(user): Extension<AuthUser>) -> Response {
    let db = state.db.clone();
    let uid = user.user_id.clone();
    match blocking(move || bot_project_overview(&db, &uid)).await {
        Ok(projects) => Json(json!({ "projects": projects })).into_response(),
        Err(r) => r,
    }
}

#[derive(Debug, Deserialize)]
pub struct EventsQuery {
    pub limit: Option<i64>,
    /// Ascending, cursor-paged: only events with `sequence` greater than this.
    /// Absent = the newest-first default.
    pub after: Option<i64>,
}

/// The thread's activity (its `thread.*`, `routine.*` and other ledger
/// events), newest first — the inspector's Activity tab.
async fn thread_events(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    Path(id): Path<String>,
    Query(q): Query<EventsQuery>,
) -> Response {
    let t = match owned(&state, &user, &id).await {
        Ok(t) => t,
        Err(r) => return r,
    };
    let db = state.db.clone();
    let limit = q.limit.unwrap_or(100).clamp(1, 500);
    let after = q.after;
    let res = blocking(move || {
        let conn = db.connect()?;
        let mut stmt = conn.prepare(
            "SELECT id, seq, event_type, actor_type, actor_id, payload, session_id, occurred_at
             FROM bot_events WHERE bot_id = ?1 AND thread_id = ?2 AND (?4 IS NULL OR seq > ?4)
             ORDER BY CASE WHEN ?4 IS NULL THEN -seq ELSE seq END LIMIT ?3",
        )?;
        let rows = stmt.query_map(params![t.bot_id, t.id, limit, after], |r| {
            Ok(json!({
                "id": r.get::<_, String>(0)?,
                "sequence": r.get::<_, i64>(1)?,
                "type": r.get::<_, String>(2)?,
                "actor": { "type": r.get::<_, String>(3)?, "id": r.get::<_, String>(4)? },
                "payload": r.get::<_, String>(5).ok().and_then(|p| serde_json::from_str::<Value>(&p).ok()).unwrap_or(Value::Null),
                "sessionId": r.get::<_, Option<String>>(6)?,
                "occurredAt": r.get::<_, String>(7)?,
            }))
        })?;
        rows.collect::<rusqlite::Result<Vec<Value>>>()
    })
    .await;
    match res {
        Ok(events) => {
            // Cursor for `?after=`: the highest sequence in this page.
            let cursor = events.iter().filter_map(|e| e["sequence"].as_i64()).max();
            Json(json!({ "events": events, "cursor": cursor })).into_response()
        }
        Err(r) => r,
    }
}

async fn get_team(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    Path(project_id): Path<String>,
) -> Response {
    let db = state.db.clone();
    let uid = user.user_id.clone();
    let res = blocking(move || {
        let conn = db.connect()?;
        let mut stmt = conn.prepare(
            "SELECT p.bot_id FROM project_bots p JOIN agents a ON a.id = p.bot_id
             WHERE p.project_id = ?1 AND a.user_id = ?2 ORDER BY p.added_at",
        )?;
        let ids: Vec<String> = stmt.query_map(params![project_id, uid], |r| r.get(0))?.filter_map(Result::ok).collect();
        Ok(ids)
    })
    .await;
    match res {
        Ok(ids) => Json(json!({ "botIds": ids })).into_response(),
        Err(r) => r,
    }
}

async fn put_team(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    Path(project_id): Path<String>,
    Json(body): Json<TeamBody>,
) -> Response {
    for bot in &body.bot_ids {
        if !verify_bot_ownership(&state, &user.user_id, bot).await {
            return err(StatusCode::FORBIDDEN, format!("bot {bot} not found or access denied"));
        }
    }
    let db = state.db.clone();
    let res = blocking(move || {
        let conn = db.connect()?;
        conn.execute("DELETE FROM project_bots WHERE project_id = ?1", params![project_id])?;
        let ts = now();
        for bot in &body.bot_ids {
            conn.execute(
                "INSERT OR IGNORE INTO project_bots (project_id, bot_id, added_at) VALUES (?1, ?2, ?3)",
                params![project_id, bot, ts],
            )?;
        }
        Ok(body.bot_ids)
    })
    .await;
    match res {
        Ok(ids) => Json(json!({ "botIds": ids })).into_response(),
        Err(r) => r,
    }
}

// ─── Tests ──────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use axum::http::Request;
    use http_body_util::BodyExt;
    use std::sync::Mutex;
    use tower::ServiceExt;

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

    #[derive(Default)]
    struct FakeRt {
        created: Mutex<Vec<(String, bool)>>,
        seeded: Mutex<Vec<(String, String)>>,
        /// (session, reason, context, caller baton) per gizzi handoff call.
        handoffs: Mutex<Vec<(String, String, String, Option<Value>)>>,
        /// The baton gizzi writes when the caller gives none.
        written: Option<Value>,
        /// gizzi lineage after a session: session → [(next, reason, baton)].
        lineage: std::collections::HashMap<String, Vec<(String, String, Value)>>,
        prefix: &'static str,
        restricted: Mutex<Vec<(String, Value)>>,
    }

    impl ThreadRuntime for FakeRt {
        async fn create_session(&self, _b: &str, _n: &str, title: &str, canonical: bool, _t: &str) -> Result<String, String> {
            let mut c = self.created.lock().unwrap();
            c.push((title.to_string(), canonical));
            Ok(format!("{}sess-{}", self.prefix, c.len()))
        }
        async fn seed(&self, s: &str, text: &str) -> Result<(), String> {
            self.seeded.lock().unwrap().push((s.to_string(), text.to_string()));
            Ok(())
        }
        async fn handoff(&self, s: &str, reason: &str, context: &str, baton: Option<Value>) -> Result<(String, Value), String> {
            let mut h = self.handoffs.lock().unwrap();
            h.push((s.to_string(), reason.to_string(), context.to_string(), baton.clone()));
            let out = baton.or_else(|| self.written.clone()).unwrap_or_else(|| json!({"summary": "Continuing in a fresh context."}));
            Ok((format!("{}next-{}", self.prefix, h.len()), out))
        }
        async fn successors(&self, s: &str) -> Vec<(String, String, Value)> {
            self.lineage.get(s).cloned().unwrap_or_default()
        }
        async fn restrict(&self, s: &str, rules: Value) -> Result<(), String> {
            self.restricted.lock().unwrap().push((s.to_string(), rules));
            Ok(())
        }
    }

    async fn setup(tag: &str) -> Arc<AppState> {
        let dir = std::env::temp_dir().join(format!("allternit-threads-{tag}-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let state = crate::test_helpers::app_state(&dir).await;
        let conn = state.db.connect().unwrap();
        conn.execute(
            "INSERT INTO agents (id, user_id, name, model, provider, is_bot, config)
             VALUES ('bot-1', 'user-a', 'ledger', 'm', 'p', 1, '{\"botProfile\":{\"displayName\":\"Ledger\"}}')",
            [],
        )
        .unwrap();
        state
    }

    fn body(title: &str) -> CreateThreadBody {
        serde_json::from_value(json!({ "botId": "bot-1", "title": title })).unwrap()
    }

    async fn call(state: &Arc<AppState>, method: &str, uri: &str, u: &str, b: Option<Value>) -> (StatusCode, Value) {
        let app = thread_router().with_state(state.clone());
        let mut req = Request::builder().method(method).uri(uri).extension(user(u));
        let body = match b {
            Some(v) => {
                req = req.header("content-type", "application/json");
                Body::from(v.to_string())
            }
            None => Body::empty(),
        };
        let resp = app.oneshot(req.body(body).unwrap()).await.unwrap();
        let status = resp.status();
        let bytes = resp.into_body().collect().await.unwrap().to_bytes();
        (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
    }

    /// Morning briefing paused itself on `UNIQUE constraint failed: bot_thread_sessions.session_id`:
    /// a hand-off finished while its caller was gone, the chat import made the
    /// new session its own "Thread", and every later run got that session back.
    #[tokio::test]
    async fn handoff_folds_back_a_session_the_import_took() {
        let state = setup("fold-import").await;
        let rt = FakeRt::default();
        let t = create(&state.db, &rt, "user-a", body("Morning briefing")).await.unwrap();
        {
            let conn = state.db.connect().unwrap();
            conn.execute(
                "INSERT INTO bot_threads (id, user_id, bot_id, kind, title, status, current_session_id, created_by, last_activity_at, created_at, updated_at)
                 VALUES ('dup', 'user-a', 'bot-1', 'task', 'Thread', 'idle', 'next-1', 'import', 't', 't', 't')",
                [],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO bot_thread_sessions (thread_id, generation, session_id, reason, started_at) VALUES ('dup', 1, 'next-1', 'start', 't')",
                [],
            )
            .unwrap();
        }
        let handoff: HandoffBody = serde_json::from_value(json!({ "reason": "routine_run" })).unwrap();
        let moved = do_handoff(&state.db, &rt, "user-a", &t.id, handoff).await.unwrap();
        assert_eq!(moved.current_session_id.as_deref(), Some("next-1"));
        assert_eq!(moved.generation, t.generation + 1);
        assert!(load(&state.db, "dup").unwrap().is_none(), "the imported copy is gone");

        // A session that belongs to a thread the user really has stays an error.
        let other = create(&state.db, &rt, "user-a", body("Other")).await.unwrap();
        let taken = other.current_session_id.clone().unwrap();
        let conn = state.db.connect().unwrap();
        conn.execute("UPDATE bot_thread_sessions SET session_id = 'next-2' WHERE session_id = ?1", params![taken]).unwrap();
        drop(conn);
        let handoff: HandoffBody = serde_json::from_value(json!({ "reason": "routine_run" })).unwrap();
        assert!(do_handoff(&state.db, &rt, "user-a", &t.id, handoff).await.is_err());
        assert!(load(&state.db, &other.id).unwrap().is_some());
    }

    #[test]
    fn groups_follow_the_status_grammar() {
        assert_eq!(group_of("needs_you"), "waiting");
        assert_eq!(group_of("blocked"), "waiting");
        assert_eq!(group_of("working"), "working");
        assert_eq!(group_of("queued"), "queued");
        assert_eq!(group_of("failed"), "resolved");
        assert_eq!(group_of("paused"), "idle");
    }

    #[tokio::test]
    async fn a_thread_carries_a_purpose_icon_and_colour() {
        let state = setup("look").await;
        let rt = FakeRt::default();
        let t = create(&state.db, &rt, "user-a", body("Launch")).await.unwrap();
        assert!(t.purpose.is_none() && t.icon.is_none() && t.color.is_none());

        let (s, v) = call(&state, "PATCH", &format!("/threads/{}", t.id), "user-a", Some(json!({"purpose": "  Plan the\n launch ", "icon": "rocket", "color": "teal"}))).await;
        assert_eq!(s, StatusCode::OK);
        assert_eq!(v["thread"]["purpose"], "Plan the launch");
        assert_eq!(v["thread"]["icon"], "rocket");
        assert_eq!(v["thread"]["color"], "teal");
        assert!(thread_context(&load_view(&state.db, &t.id).unwrap().unwrap()).starts_with("Purpose of this thread: Plan the launch"));

        let (s, _) = call(&state, "PATCH", &format!("/threads/{}", t.id), "user-a", Some(json!({"color": "#ff0000"}))).await;
        assert_eq!(s, StatusCode::BAD_REQUEST, "only palette keys");
        let (s, _) = call(&state, "PATCH", &format!("/threads/{}", t.id), "user-a", Some(json!({"icon": "nope"}))).await;
        assert_eq!(s, StatusCode::BAD_REQUEST);

        let (_, v) = call(&state, "PATCH", &format!("/threads/{}", t.id), "user-a", Some(json!({"purpose": ""}))).await;
        assert!(v["thread"]["purpose"].is_null(), "an empty purpose clears it");
        assert_eq!(v["thread"]["icon"], "rocket", "other fields stay");
    }

    #[test]
    fn starters_parse_from_json_or_lines_and_fall_back() {
        assert_eq!(parse_starters("Sure:\n[\"A\", \"B\", \"C\", \"D\"]"), vec!["A", "B", "C"]);
        assert_eq!(parse_starters("1. One\n2. Two\n- Three"), vec!["One", "Two", "Three"]);
        assert_eq!(fallback_starters("Ship the site.").len(), 3);
    }

    #[tokio::test]
    async fn create_patch_and_progress_ring() {
        let state = setup("create").await;
        let rt = FakeRt::default();
        let mut b = body("GPU unit economics");
        state.db.connect().unwrap().execute("INSERT INTO cowork_projects (id,user_id,title) VALUES ('proj-1','user-a','Project')", []).unwrap();
        b.project_id = Some("proj-1".into());
        b.todo = vec![
            TodoItem { text: "Pull pricing".into(), state: "done".into() },
            TodoItem { text: "Model costs".into(), state: "active".into() },
            TodoItem { text: "Price it".into(), state: "pending".into() },
        ];
        let t = create(&state.db, &rt, "user-a", b).await.unwrap();
        assert_eq!(t.progress, [1, 3]);
        assert_eq!(t.generation, 1);
        assert_eq!(t.current_session_id.as_deref(), Some("sess-1"));
        assert_eq!(rt.created.lock().unwrap()[0], ("GPU unit economics".to_string(), false));

        let (s, v) = call(&state, "PATCH", &format!("/threads/{}", t.id), "user-a", Some(json!({"status": "needs_you", "statusLine": "Pick a margin"}))).await;
        assert_eq!(s, StatusCode::OK);
        assert_eq!(v["thread"]["group"], "waiting");

        let (_, list) = call(&state, "GET", "/threads?projectId=proj-1", "user-a", None).await;
        assert_eq!(list["threads"].as_array().unwrap().len(), 1);
        let (_, team) = call(&state, "GET", "/projects/proj-1/bots", "user-a", None).await;
        assert_eq!(team["botIds"], json!(["bot-1"]));

        let (s, _) = call(&state, "GET", &format!("/threads/{}", t.id), "user-b", None).await;
        assert_eq!(s, StatusCode::NOT_FOUND, "other users can't read it");

        let conn = state.db.connect().unwrap();
        let events: Vec<String> = conn
            .prepare("SELECT event_type FROM bot_events WHERE thread_id = ?1 ORDER BY seq")
            .unwrap()
            .query_map(params![t.id], |r| r.get(0))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        assert_eq!(events, vec!["thread.created", "thread.needs_user"]);
        let (s, ev) = call(&state, "GET", &format!("/threads/{}/events", t.id), "user-a", None).await;
        assert_eq!(s, StatusCode::OK);
        let types: Vec<&str> = ev["events"].as_array().unwrap().iter().map(|e| e["type"].as_str().unwrap()).collect();
        assert_eq!(types, vec!["thread.needs_user", "thread.created"]);
        let urgency = |c: &rusqlite::Connection| -> Vec<String> {
            c.prepare("SELECT json_extract(payload, '$.urgency') FROM bot_events WHERE thread_id = ?1 AND event_type = 'thread.needs_user' ORDER BY seq")
                .unwrap()
                .query_map(params![t.id], |r| r.get::<_, Option<String>>(0))
                .unwrap()
                .map(|r| r.unwrap().unwrap_or_default())
                .collect()
        };
        assert_eq!(urgency(&conn), vec!["normal"], "unmarked needs-you is normal");

        // A bot marks it urgent: the ledger carries it, so it reaches the owner in quiet hours.
        call(&state, "PATCH", &format!("/threads/{}", t.id), "user-a", Some(json!({"status": "working"}))).await;
        let (s, _) = call(&state, "PATCH", &format!("/threads/{}", t.id), "user-a", Some(json!({"status": "needs_you", "statusLine": "Site is down", "urgency": "urgent"}))).await;
        assert_eq!(s, StatusCode::OK);
        assert_eq!(urgency(&conn), vec!["normal", "urgent"]);
        let (s, _) = call(&state, "PATCH", &format!("/threads/{}", t.id), "user-a", Some(json!({"urgency": "panic"}))).await;
        assert_eq!(s, StatusCode::BAD_REQUEST);
    }

    #[tokio::test]
    async fn usage_signals_handoff_and_handoff_starts_a_seeded_generation() {
        let state = setup("handoff").await;
        let rt = FakeRt::default();
        let mut b = body("Pricing engine");
        b.objective = Some("Wire pricing into checkout".into());
        let t = create(&state.db, &rt, "user-a", b).await.unwrap();

        let (_, u) = call(&state, "POST", &format!("/threads/{}/usage", t.id), "user-a", Some(json!({"tokensUsed": 100000, "contextWindow": 200000, "model": "sonnet"}))).await;
        assert_eq!(u["shouldHandoff"], false);
        let (_, u) = call(&state, "POST", &format!("/threads/{}/usage", t.id), "user-a", Some(json!({"tokensUsed": 142000, "contextWindow": 200000}))).await;
        assert_eq!(u["shouldHandoff"], true);
        assert_eq!(u["reason"], "budget");

        let next = do_handoff(
            &state.db,
            &rt,
            "user-a",
            &t.id,
            serde_json::from_value(json!({"summary": "Checkout calls the new price table", "decisions": ["35% margin"], "openItems": ["Annual plan discount"], "reason": "budget"})).unwrap(),
        )
        .await
        .unwrap();
        assert_eq!(next.generation, 2);
        assert_eq!(next.current_session_id.as_deref(), Some("next-1"));
        assert_eq!(next.checkpoint.as_ref().unwrap()["decisions"], json!(["35% margin"]));
        // gizzi does the handoff; the caller's summary and the thread's
        // objective travel with it.
        let calls = rt.handoffs.lock().unwrap().clone();
        assert_eq!(calls[0].0, "sess-1");
        assert_eq!(calls[0].1, "budget");
        assert!(calls[0].2.contains("Objective: Wire pricing into checkout"));
        assert_eq!(calls[0].3.as_ref().unwrap()["summary"], "Checkout calls the new price table");
        assert!(rt.seeded.lock().unwrap().is_empty());

        let gens = generations(&state.db, &t.id).unwrap();
        assert_eq!(gens.len(), 2);
        assert_eq!(gens[0].tokens_used, 142000);
        assert!(gens[0].ended_at.is_some());
        assert_eq!(gens[0].checkpoint_summary.as_deref(), Some("Checkout calls the new price table"));
    }

    #[tokio::test]
    async fn automatic_handoff_carries_gizzis_baton() {
        let state = setup("auto").await;
        let rt = FakeRt {
            written: Some(json!({"summary": "H100 all-in is $1.94/hr", "decisions": ["35% margin"], "openItems": ["Annual discount"], "artifacts": ["pricing.xlsx"], "nextSteps": ["Ship"]})),
            ..Default::default()
        };
        let t = create(&state.db, &rt, "user-a", body("Economics")).await.unwrap();
        let auto: HandoffBody = serde_json::from_value(json!({"reason": "model_switch"})).unwrap();
        let next = do_handoff(&state.db, &rt, "user-a", &t.id, auto).await.unwrap();
        assert_eq!(next.checkpoint.as_ref().unwrap()["summary"], "H100 all-in is $1.94/hr");
        assert_eq!(next.checkpoint.as_ref().unwrap()["artifacts"], json!(["pricing.xlsx"]));
        let calls = rt.handoffs.lock().unwrap().clone();
        assert_eq!(calls[0].1, "model_switch");
        assert!(calls[0].3.is_none());
        assert_eq!(gizzi_reason("budget"), "threshold");
        assert_eq!(gizzi_reason("routine_run"), "manual");

        // No window yet: start one from the thread's own state.
        let bare = FakeRt { prefix: "b-", ..Default::default() };
        let t2 = create(&state.db, &bare, "user-a", body("Engine")).await.unwrap();
        state
            .db
            .connect()
            .unwrap()
            .execute("UPDATE bot_threads SET status_line = 'Wiring checkout', current_session_id = NULL WHERE id = ?1", params![t2.id])
            .unwrap();
        let auto: HandoffBody = serde_json::from_value(json!({"reason": "budget"})).unwrap();
        let next2 = do_handoff(&state.db, &bare, "user-a", &t2.id, auto).await.unwrap();
        assert_eq!(next2.checkpoint.as_ref().unwrap()["summary"], "Wiring checkout");
        assert!(bare.seeded.lock().unwrap()[0].1.contains("Wiring checkout"));
        assert!(bare.handoffs.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn a_routine_runs_in_its_own_thread_one_generation_per_run() {
        let state = setup("routine").await;
        state
            .db
            .connect()
            .unwrap()
            .execute(
                "INSERT INTO routines (id, user_id, agent_id, name, schedule_type, schedule_expression, config, metadata)
                 VALUES ('r1', 'user-a', 'bot-1', 'Monthly close', 'cron', '0 8 1 * *', '{}', '{}')",
                [],
            )
            .unwrap();
        let rt = FakeRt::default();
        let first = routine_generation(&state.db, &rt, "user-a", "bot-1", "r1", "Monthly close", "Close the books").await.unwrap();
        assert_eq!(first, "sess-1");
        let tid: String = state
            .db
            .connect()
            .unwrap()
            .query_row("SELECT json_extract(metadata, '$.threadId') FROM routines WHERE id = 'r1'", [], |r| r.get(0))
            .unwrap();
        let t = load(&state.db, &tid).unwrap().unwrap().view;
        assert_eq!((t.kind.as_str(), t.title.as_str()), ("standing", "Monthly close"));

        // Next run: a fresh generation in the same thread, via gizzi's handoff.
        let second = routine_generation(&state.db, &rt, "user-a", "bot-1", "r1", "Monthly close", "Close the books").await.unwrap();
        assert_eq!(second, "next-1");
        assert_eq!(rt.handoffs.lock().unwrap()[0].1, "routine_run");
        assert_eq!(load(&state.db, &tid).unwrap().unwrap().view.generation, 2);
    }

    #[tokio::test]
    async fn a_placed_session_lives_on_its_server_and_calls_pass_through() {
        use axum::routing::{get as aget, post as apost};
        // A fake second Allternit.
        let remote = axum::Router::new()
            .route(
                "/api/v1/agent-sessions",
                apost(|axum::Json(b): axum::Json<Value>| async move {
                    axum::Json(json!({ "id": "ses_remote1", "name": b["name"] }))
                }),
            )
            .route(
                "/api/v1/agent-sessions/:id/messages",
                aget(|axum::extract::Path(id): axum::extract::Path<String>, h: axum::http::HeaderMap| async move {
                    let auth = h.get("authorization").and_then(|v| v.to_str().ok()).unwrap_or("").to_string();
                    axum::Json(json!([{ "id": "m1", "role": "assistant", "content": format!("from {id} with {auth}") }]))
                })
                .post(|axum::Json(b): axum::Json<Value>| async move {
                    axum::Json(json!({ "id": "m2", "role": "assistant", "content": format!("did: {} | {}", b["text"], b["system"].as_str().unwrap_or("").starts_with("+# Bot identity")) }))
                }),
            );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, remote).await.unwrap() });

        let state = setup("placement").await;
        let conn = state.db.connect().unwrap();
        conn.execute(
            "INSERT INTO remote_backend_targets (id, user_id, name, status, gateway_url, encrypted_gateway_token)
             VALUES ('tgt1', 'user-a', 'My server', 'ready', ?1, ?2)",
            params![format!("http://{addr}"), crate::token_crypto::seal("atok_1")],
        )
        .unwrap();
        conn.execute(
            "UPDATE agents SET config = json_set(COALESCE(config, '{}'), '$.placement', json_object('targetId', 'tgt1')) WHERE id = 'bot-1'",
            [],
        )
        .unwrap();

        // The bot's new thread session is created on the server.
        let sid = crate::agent_session_routes::create_bot_thread_session(&state.db, "bot-1", "Ledger", "Pricing", false, Some("t1"))
            .await
            .unwrap();
        assert_eq!(sid, "ses_remote1");
        assert_eq!(crate::placement::session_target(&state.db, &sid).unwrap().id, "tgt1");

        // Server-started turns go there, carrying the bot.
        let reply = crate::agent_session_routes::send_bot_turn(&state.db, &sid, "bot-1", "Price it").await.unwrap();
        assert_eq!(reply, "did: \"Price it\" | true");

        // App calls for that session pass through, with the server's token.
        let app = axum::Router::new()
            .route("/agent-sessions/:id/messages", aget(|| async { "local" }))
            .route_layer(axum::middleware::from_fn_with_state(state.clone(), crate::placement::passthrough))
            .with_state(state.clone());
        let res = tower::ServiceExt::oneshot(
            app,
            Request::builder().uri("/agent-sessions/ses_remote1/messages").body(Body::empty()).unwrap(),
        )
        .await
        .unwrap();
        let bytes = axum::body::to_bytes(res.into_body(), 1 << 20).await.unwrap();
        let v: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(v[0]["content"], "from ses_remote1 with Bearer atok_1");
    }

    #[tokio::test]
    async fn an_email_conversation_is_one_thread_until_it_is_done() {
        let state = setup("email").await;
        let rt = FakeRt::default();
        assert_eq!(conversation_subject("Re: Fwd: RE: H100 pricing"), "h100 pricing");
        let key = format!("email:dana@acme.com:{}", conversation_subject("H100 pricing"));
        let s1 = channel_thread(&state.db, &rt, "bot-1", "email", &key, "H100 pricing", "What's your H100 rate?").await.unwrap();
        let again = format!("email:dana@acme.com:{}", conversation_subject("Re: H100 pricing"));
        let s2 = channel_thread(&state.db, &rt, "bot-1", "email", &again, "Re: H100 pricing", "And annual?").await.unwrap();
        assert_eq!(s1, s2, "a reply continues the same thread");
        let (created_by, status): (String, String) = state
            .db
            .connect()
            .unwrap()
            .query_row("SELECT created_by, status FROM bot_threads WHERE current_session_id = ?1", params![s1], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap();
        assert_eq!(created_by, "email");
        state.db.connect().unwrap().execute("UPDATE bot_threads SET status = 'done' WHERE current_session_id = ?1", params![s1]).unwrap();
        let s3 = channel_thread(&state.db, &rt, "bot-1", "email", &key, "H100 pricing", "New question").await.unwrap();
        assert_ne!(s3, s1, "after it's done, a new email starts a new thread");
        let _ = status;
    }

    #[tokio::test]
    async fn a_thread_from_a_channel_gets_that_channels_tool_rules() {
        let state = setup("chtools").await;
        state
            .db
            .connect()
            .unwrap()
            .execute(
                "UPDATE agents SET config = json_set(COALESCE(config, '{}'), '$.channelTools', json('{\"mention\":{\"deny\":[\"bash\"],\"ask\":[]}}')) WHERE id = 'bot-1'",
                [],
            )
            .unwrap();
        let rt = FakeRt::default();
        let mut b = body("From a mention");
        b.created_by = Some("mention".into());
        create(&state.db, &rt, "user-a", b).await.unwrap();
        create(&state.db, &rt, "user-a", body("Typed by the user")).await.unwrap();
        let r = rt.restricted.lock().unwrap().clone();
        assert_eq!(r.len(), 1, "only the mention thread is restricted");
        assert_eq!(r[0].1, json!([{ "permission": "bash", "action": "deny", "pattern": "*" }]));
    }

    /// Who ordered a thread is the server's word. A bot that names a person in the body, or in
    /// `createdBy`, is still the bot; nothing sent later changes it.
    #[tokio::test]
    async fn who_ordered_a_thread_comes_from_the_caller_not_the_body() {
        let state = setup("ordered-by").await;
        let rt = FakeRt::default();
        let claims = json!({
            "botId": "bot-1", "title": "Ship it", "createdBy": "user",
            "orderedBy": { "kind": "person", "id": "user-a", "name": "Ann", "via": "chat" },
            "ordered_by": { "kind": "person", "id": "user-a", "name": "Ann", "via": "chat" },
        });
        let by_bot = order_source::bot(&state.db, "user-a", "bot-1", Some("mention"));
        let t = order_source::scope(by_bot, create(&state.db, &rt, "user-a", serde_json::from_value(claims.clone()).unwrap())).await.unwrap();
        let ledger = json!({ "kind": "bot", "id": "bot-1", "name": "Ledger", "via": "mention" });
        assert_eq!(serde_json::to_value(&t).unwrap()["orderedBy"], ledger);

        let person = json!({ "orderedBy": { "kind": "person", "id": "user-a" }, "title": "Ship it now" });
        let (status, _) = call(&state, "PATCH", &format!("/threads/{}", t.id), "user-a", Some(person)).await;
        assert_eq!(status, StatusCode::OK);
        let (_, read) = call(&state, "GET", &format!("/threads/{}", t.id), "user-a", None).await;
        assert_eq!(read["thread"]["orderedBy"], ledger, "{read}");

        // Nobody vouched for the caller: the same claims are stored as not recorded.
        let t = create(&state.db, &rt, "user-a", serde_json::from_value(claims).unwrap()).await.unwrap();
        assert_eq!(serde_json::to_value(&t).unwrap()["orderedBy"], json!({ "kind": "unknown", "id": null, "name": null, "via": null }));
        // A thread from before V353 has no value at all and reads the same, in the list too.
        state.db.connect().unwrap().execute("UPDATE bot_threads SET ordered_by_json = NULL WHERE id = ?1", params![t.id]).unwrap();
        let (_, all) = call(&state, "GET", "/threads", "user-a", None).await;
        let old = all["threads"].as_array().unwrap().iter().find(|x| x["id"] == json!(t.id)).unwrap();
        assert_eq!(old["orderedBy"]["kind"], "unknown");
    }

    #[tokio::test]
    async fn routine_and_channel_threads_say_how_the_order_came_in() {
        let state = setup("ordered-via").await;
        let rt = FakeRt::default();
        let order_of = |session: &str| -> Value {
            let raw: Option<String> = state.db.connect().unwrap()
                .query_row("SELECT ordered_by_json FROM bot_threads WHERE current_session_id = ?1", params![session], |r| r.get(0)).unwrap();
            serde_json::to_value(order_source::from_stored(raw.as_deref())).unwrap()
        };
        let s = routine_generation(&state.db, &rt, "user-a", "bot-1", "r1", "Morning briefing", "Brief me").await.unwrap();
        assert_eq!((order_of(&s)["kind"].clone(), order_of(&s)["id"].clone(), order_of(&s)["via"].clone()), (json!("person"), json!("user-a"), json!("routine")));

        // Whoever wrote or called is not proven, so nobody is named.
        let s = channel_thread(&state.db, &rt, "bot-1", "phone", "p:1", "Phone", "call").await.unwrap();
        assert_eq!(order_of(&s), json!({ "kind": "unknown", "id": null, "name": null, "via": "phone" }));
        let s = channel_thread(&state.db, &rt, "bot-1", "email", "email:x", "Mail", "hello").await.unwrap();
        assert_eq!(order_of(&s)["via"], "outside_app");
        // A bot that writes first is the one who ordered it.
        let by_bot = order_source::bot(&state.db, "user-a", "bot-1", Some("chat"));
        let s = order_source::scope(by_bot, channel_thread(&state.db, &rt, "bot-1", "email", "email:y", "Mail", "hello")).await.unwrap();
        assert_eq!(order_of(&s)["kind"], "bot");
    }

    /// A Platform agent's phone thread got only channel/envelope rules (none by default), so on a
    /// shared project runtime bash and write were reachable from a call and every schema was sent.
    #[tokio::test]
    async fn a_platform_agents_thread_starts_from_deny_all_plus_its_own_tools() {
        let state = setup("platform-rules").await;
        crate::platform_agents::upsert_bot(&state.db, "platform:proj_1", "agent_p", &json!({ "name": "Desk", "tools": ["send_text"] })).unwrap();
        let rt = FakeRt::default();
        let mut b = body("Call from +14155550123");
        b.bot_id = "agent_p".into();
        b.created_by = Some("phone".into());
        create(&state.db, &rt, "platform:proj_1", b).await.unwrap();
        let r = rt.restricted.lock().unwrap().clone();
        assert_eq!(r.len(), 1, "the platform agent's thread is restricted");
        let rules = r[0].1.as_array().unwrap().clone();
        assert_eq!(rules[0], json!({ "permission": "*", "pattern": "*", "action": "deny" }));
        assert!(rules.iter().any(|x| x["permission"] == "*phone_text*" && x["action"] == "allow"));
        // gizzi applies the last matching rule: bash must end denied even in a tainted thread,
        // where the send tools the agent has drop to ask.
        let tainted = session_rules(&state.db, "agent_p", "phone", true).unwrap();
        let last = |perm: &str| tainted.as_array().unwrap().iter().rev().find(|x| x["permission"] == perm).map(|x| x["action"].clone());
        assert_eq!(last("bash"), None, "bash is never mentioned after deny-all");
        assert_eq!(last("*phone_text*"), Some(json!("ask")));
        assert!(!tainted.as_array().unwrap().iter().any(|x| x["action"] == "ask" && x["permission"] == "*phone_call*"), "a tool the agent lacks never loosens to ask");
    }

    #[tokio::test]
    async fn gizzi_initiated_handoffs_become_generations() {
        let state = setup("lineage").await;
        let mut rt = FakeRt::default();
        let t = create(&state.db, &rt, "user-a", body("Research")).await.unwrap();
        assert!(!sync_lineage(&state.db, &rt, &t.id).await.unwrap());

        rt.lineage.insert(
            "sess-1".into(),
            vec![
                ("g-2".into(), "budget".into(), json!({"summary": "Read 12 papers", "decisions": ["Use RLHF baseline"]})),
                ("g-3".into(), "model_switch".into(), json!({"summary": "Draft outline done", "model": {"modelID": "haiku"}})),
            ],
        );
        assert!(sync_lineage(&state.db, &rt, &t.id).await.unwrap());
        let t = load(&state.db, &t.id).unwrap().unwrap().view;
        assert_eq!(t.generation, 3);
        assert_eq!(t.current_session_id.as_deref(), Some("g-3"));
        assert_eq!(t.checkpoint.as_ref().unwrap()["summary"], "Draft outline done");
        let gens = generations(&state.db, &t.id).unwrap();
        assert_eq!(gens[0].checkpoint_summary.as_deref(), Some("Read 12 papers"));
        assert_eq!(gens[2].model.as_deref(), Some("haiku"));
        // Already at the head: nothing more to record.
        assert!(!sync_lineage(&state.db, &rt, &t.id).await.unwrap());
    }

    #[tokio::test]
    async fn existing_bot_chats_become_threads_once() {
        let state = setup("sync").await;
        for id in ["s-main", "s-side", "s-group"] { crate::project_session_routes::register_owner(&state.db, id, "user-a").unwrap(); }
        state.db.set_session_metadata("s-main", &json!({"isBot": true, "botCanonicalFor": "bot-1"})).unwrap();
        state.db.set_session_metadata("s-side", &json!({"isBot": true, "botThreadOf": "bot-1"})).unwrap();
        state.db.set_session_metadata("s-group", &json!({"isGroupChat": true, "botThreadOf": "bot-1"})).unwrap();
        assert_eq!(sync_user_threads(&state.db, "user-a").unwrap(), 2);
        assert_eq!(sync_user_threads(&state.db, "user-a").unwrap(), 0);
        let (_, list) = call(&state, "GET", "/threads?botId=bot-1", "user-a", None).await;
        let kinds: Vec<&str> = list["threads"].as_array().unwrap().iter().map(|t| t["kind"].as_str().unwrap()).collect();
        assert!(kinds.contains(&"standing") && kinds.contains(&"task"));
        let (s, by) = call(&state, "GET", "/threads/by-session/s-main", "user-a", None).await;
        assert_eq!(s, StatusCode::OK);
        assert_eq!(by["thread"]["kind"], "standing");
    }

    #[tokio::test]
    async fn dependencies_reject_cycles_and_standing_threads_do_not_resolve() {
        let state = setup("deps").await;
        let rt = FakeRt::default();
        let a = create(&state.db, &rt, "user-a", body("Economics")).await.unwrap();
        let mut bb = body("Engine");
        bb.depends_on = vec![a.id.clone()];
        let b = create(&state.db, &rt, "user-a", bb).await.unwrap();
        assert_eq!(b.depends_on, vec![a.id.clone()]);
        let (s, _) = call(&state, "PUT", &format!("/threads/{}/deps", a.id), "user-a", Some(json!({"dependsOn": [b.id]}))).await;
        assert_eq!(s, StatusCode::BAD_REQUEST);

        let mut sb = body("Main chat");
        sb.kind = "standing".into();
        let st = create(&state.db, &rt, "user-a", sb).await.unwrap();
        let (s, _) = call(&state, "POST", &format!("/threads/{}/resolve", st.id), "user-a", Some(json!({"status": "done"}))).await;
        assert_eq!(s, StatusCode::CONFLICT);
        let (s, v) = call(&state, "POST", &format!("/threads/{}/resolve", a.id), "user-a", Some(json!({"status": "done", "summary": "H100 at $1.94/hr all-in"}))).await;
        assert_eq!(s, StatusCode::OK);
        assert_eq!(v["thread"]["group"], "resolved");
        let (_, open) = call(&state, "GET", "/threads", "user-a", None).await;
        assert!(open["threads"].as_array().unwrap().iter().all(|t| t["id"] != json!(a.id)), "resolved hidden by default");
    }

    #[tokio::test]
    async fn bot_project_overview_counts_threads_by_group() {
        let state = setup("overview").await;
        state
            .db
            .connect()
            .unwrap()
            .execute(
                "INSERT INTO cowork_projects (id, user_id, title, metadata) VALUES
                   ('p1', 'user-a', 'Cloud pricing launch', NULL),
                   ('p2', 'user-a', 'Plain chat project', NULL),
                   ('p3', 'user-a', 'Empty bots project', '{\"kind\":\"bots\"}')",
                [],
            )
            .unwrap();
        let rt = FakeRt::default();
        for (title, status) in [("Economics", "needs_you"), ("Research", "working"), ("Page", "queued"), ("SDK", "done")] {
            let mut b = body(title);
            b.project_id = Some("p1".into());
            b.status = Some(status.into());
            create(&state.db, &rt, "user-a", b).await.unwrap();
        }
        let (s, v) = call(&state, "GET", "/bot-projects", "user-a", None).await;
        assert_eq!(s, StatusCode::OK);
        let projects = v["projects"].as_array().unwrap();
        let titles: Vec<&str> = projects.iter().map(|p| p["title"].as_str().unwrap()).collect();
        assert!(titles.contains(&"Cloud pricing launch") && titles.contains(&"Empty bots project"));
        assert!(!titles.contains(&"Plain chat project"), "projects without a bot team stay out");
        let p1 = projects.iter().find(|p| p["id"] == "p1").unwrap();
        assert_eq!(p1["botIds"], json!(["bot-1"]));
        assert_eq!(p1["counts"], json!({"waiting": 1, "working": 1, "queued": 1, "idle": 0, "resolved": 1}));
    }

    #[tokio::test]
    async fn incognito_threads_are_hidden_and_leave_no_ledger_trail() {
        let state = setup("incognito").await;
        let rt = FakeRt::default();
        let mut b = body("Quick question");
        b.incognito = true;
        let t = create(&state.db, &rt, "user-a", b).await.unwrap();
        let (_, list) = call(&state, "GET", "/threads", "user-a", None).await;
        assert!(list["threads"].as_array().unwrap().is_empty());
        let n: i64 = state.db.connect().unwrap().query_row("SELECT COUNT(*) FROM bot_events WHERE thread_id = ?1", params![t.id], |r| r.get(0)).unwrap();
        assert_eq!(n, 0);
    }
    #[tokio::test]
    async fn dependency_update_rejects_foreign_edges_without_erasing_the_previous_gate() {
        let state = setup("dependency-owner-rollback").await;
        state.db.connect().unwrap().execute_batch("INSERT INTO cowork_projects (id,user_id,title) VALUES ('p','user-a','Goal');").unwrap();
        let rt = FakeRt::default();
        let mut a_body = body("A"); a_body.project_id = Some("p".into());
        let a = create(&state.db, &rt, "user-a", a_body).await.unwrap();
        let mut c_body = body("C"); c_body.project_id = Some("p".into()); c_body.depends_on = vec![a.id.clone()];
        c_body.dependency_conditions.insert(a.id.clone(), DependencyCondition::Approval);
        let c = create(&state.db, &rt, "user-a", c_body).await.unwrap();
        let (status, _) = call(&state, "PUT", &format!("/threads/{}/deps", c.id), "user-a", Some(json!({"dependsOn":["unowned"],"dependencyConditions":{"unowned":"result"}}))).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        let saved = load_view(&state.db, &c.id).unwrap().unwrap();
        assert_eq!(saved.depends_on, vec![a.id.clone()]);
        assert_eq!(saved.dependency_conditions.get(&a.id), Some(&DependencyCondition::Approval));
        let (status, _) = call(&state, "PUT", &format!("/threads/{}/deps", c.id), "user-a", Some(json!({"dependsOn":[a.id],"dependencyConditions":{"absent-edge":"approval"}}))).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(load_view(&state.db, &c.id).unwrap().unwrap().dependency_conditions, saved.dependency_conditions);
    }

}
