//! Computer agents: one stored row per computer-use run (the Agents wall).
//!
//! Every surface lists, filters and follows the agents working on the
//! owner's computers from here (`computer_agent_runs`, V318). Rows are
//! written at these choke points only:
//!
//! * [`on_step`]: every executed step of `computer_toolset::execute` that
//!   names a `run_id` (subtask steps included, through `execute_step`). A call
//!   with no `run_id` is a one-off and makes no row.
//! * [`on_ask`]: the run waits for a person (`request_human`, a blocked page).
//!   Its row must be live before they can press Stop, also on its first call.
//! * [`on_run_started`] / [`on_run_ended`]: `aci_routes::start_run` (ACU
//!   planning runs and phone web runs) and the end of their task.
//! * [`subtask_started`] / [`SubtaskRun`]: the child run of a `run_subtask`,
//!   `run_skill` or `run_parallel` / best-of-N subtask loop, with
//!   `parent_run_id` set (plan step B4).
//!
//! `driver` (V321) says who drives a run: `server` (a task of this process:
//! ACU, phone web, a subtask loop) or `client` (a toolset client). A live
//! `client` run with no call for [`IDLE_TTL_SECS`] (the control-lease TTL)
//! ends as `done` with `stop_reason` `idle` ([`sweep_idle`]); a run waiting on
//! the person (`needs_you`, `paused`) ends after [`WAITING_TTL_SECS`], and one
//! held by an ask (`computer_v2::run_has_ask`) or a blocked page
//! (`computer_block::is_held`) not before that closes. A
//! `server` run is never swept: a planning step can take longer than the
//! lease TTL. At API start a `server` run whose task is gone ends as `failed`
//! with `stop_reason` [`RESTART_REASON`] ([`end_orphaned_after_restart`]).
//!
//! Owner scoping: every read and write is by `owner` (the caller's user id).
//! A toolset call that names another owner's `run_id` never touches that row.
//! `session_id`, `thread_id` and `project_id` are display links: each is
//! stored only after it is checked against the owner's own rows, and none is
//! an authority for anything.
//!
//! Events (owner-wide fan-in, `GET /computer-agents/events` SSE and
//! `/ws/computer-agents/events?token=`), each `{type, ts, data}`:
//! * `agent.upserted` `{agent}`: a run appeared, came back from idle, or its
//!   status changed.
//! * `agent.step` `{run_id, step_count, step, member, ok, x, y, screen_w,
//!   screen_h, frame_step_id, at}`: one executed step.
//! * `agent.ended` `{run_id, status, stop_reason, agent}` (`agent` is null
//!   for a stopped phone run that has no row).
//! * `breaker.changed` `{breaker}` (`computer_breaker::state_json`).
//! * `computer.subtask` `{phase, run_id, parent_run_id, goal, message?}`: a
//!   subtask child run `started`, ran a `step`, or `finished` (`message` is
//!   its summary). `goal` and `message` are masked like logged goals
//!   ([`mask_text`]).
//!
//! Stop: [`stop_run`] is the one stop path (`/computer-agents/:run_id/stop`,
//! `/aci/stop/:id`); [`stop_all`] stops every live run of the owner.

use std::{
    collections::{HashMap, HashSet},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use axum::{
    extract::{
        ws::{Message, WebSocket, WebSocketUpgrade},
        Extension, Path, Query, State,
    },
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use once_cell::sync::Lazy;
use rusqlite::{params, params_from_iter, Connection, OptionalExtension, TransactionBehavior};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::auth::AuthUser;
use crate::computer_routes::ComputerResponse;
use crate::computer_toolset::{ActionActor, Target, ToolsetRequest};
use crate::db::DbHandle;
use crate::AppState;

/// A working run with no call for this long ends as `done` (`idle`). Same as
/// the control lease's TTL.
pub const IDLE_TTL_SECS: i64 = 120;
/// A run waiting on the person (`needs_you`, `paused`) ends after this long.
pub const WAITING_TTL_SECS: i64 = 3600;
/// `status=recent` lists live runs plus runs that ended in this window.
pub const RECENT_HOURS: i64 = 24;
/// The most rows one list returns.
pub const LIST_LIMIT: i64 = 200;
/// The `stop_reason` of a run ended by [`sweep_idle`]. Only such a run comes
/// back to life when its agent calls again.
pub const IDLE_REASON: &str = "idle";
/// The `stop_reason` of a server-driven run whose task an API restart ended.
/// Such a run also comes back (as `client`-driven) when it calls again: an
/// ACU run lives on in the ACU process.
pub const RESTART_REASON: &str = "api_restart";
/// `driver` values (V321).
pub const DRIVER_SERVER: &str = "server";
pub const DRIVER_CLIENT: &str = "client";

const RUN_ID_MAX: usize = 128;
const LINK_MAX: usize = 200;
const APP_MAX: usize = 80;

/// Live statuses; anything else is ended.
pub const LIVE_STATUSES: [&str; 3] = ["working", "needs_you", "paused"];
/// Statuses a run can end with.
pub const END_STATUSES: [&str; 3] = ["stopped", "done", "failed"];

/// Owner-wide events: `(owner, {type, ts, data})`.
pub static AGENT_EVENTS: Lazy<tokio::sync::broadcast::Sender<(String, Value)>> = Lazy::new(|| tokio::sync::broadcast::channel(512).0);

/// Runs `aci_routes::start_run` started (ACU planning, phone web) whose task
/// is alive in this process: a stop cancels the ACU engine's run only for
/// these, and the restart cleanup leaves them alone. (The idle sweep reads the
/// stored `driver` instead.)
static SERVER_DRIVEN: Lazy<Mutex<HashSet<String>>> = Lazy::new(|| Mutex::new(HashSet::new()));

/// Subtask child runs whose loop is alive in this process.
static SUBTASKS: Lazy<Mutex<HashSet<String>>> = Lazy::new(|| Mutex::new(HashSet::new()));

/// The server-driven runs alive in this process (both sets above).
fn live_tasks() -> HashSet<String> {
    let mut live = SERVER_DRIVEN.lock().unwrap_or_else(|p| p.into_inner()).clone();
    live.extend(SUBTASKS.lock().unwrap_or_else(|p| p.into_inner()).iter().cloned());
    live
}

// ---------------------------------------------------------------- model

/// One run row as every client gets it.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct AgentRun {
    pub run_id: String,
    #[serde(skip)]
    pub owner: String,
    pub computer_id: Option<String>,
    pub computer_name: Option<String>,
    /// this_device | cloud | sandbox | browser | phone
    pub target: String,
    pub bot_id: Option<String>,
    pub agent_name: Option<String>,
    pub session_id: Option<String>,
    pub thread_id: Option<String>,
    pub project_id: Option<String>,
    pub parent_run_id: Option<String>,
    pub app: Option<String>,
    /// working | needs_you | paused | stopped | done | failed
    pub status: String,
    pub stop_reason: Option<String>,
    pub step_count: i64,
    /// The model's few words on the latest step ("Clicking Send"), masked.
    pub step: Option<String>,
    pub frame_step_id: Option<String>,
    pub started_at: String,
    pub updated_at: String,
    pub ended_at: Option<String>,
}

impl AgentRun {
    pub fn is_live(&self) -> bool {
        self.ended_at.is_none()
    }
}

const COLS: &str = "run_id, owner, computer_id, computer_name, target, bot_id, agent_name, session_id, thread_id, project_id, parent_run_id, app, status, stop_reason, step_count, step, frame_step_id, started_at, updated_at, ended_at";

fn row(r: &rusqlite::Row<'_>) -> rusqlite::Result<AgentRun> {
    Ok(AgentRun {
        run_id: r.get(0)?,
        owner: r.get(1)?,
        computer_id: r.get(2)?,
        computer_name: r.get(3)?,
        target: r.get(4)?,
        bot_id: r.get(5)?,
        agent_name: r.get(6)?,
        session_id: r.get(7)?,
        thread_id: r.get(8)?,
        project_id: r.get(9)?,
        parent_run_id: r.get(10)?,
        app: r.get(11)?,
        status: r.get(12)?,
        stop_reason: r.get(13)?,
        step_count: r.get(14)?,
        step: r.get(15)?,
        frame_step_id: r.get(16)?,
        started_at: r.get(17)?,
        updated_at: r.get(18)?,
        ended_at: r.get(19)?,
    })
}

/// RFC 3339 UTC with milliseconds ("...Z"): every time in the table is
/// written in this one shape so text comparison orders them.
pub fn now() -> String {
    stamp(chrono::Utc::now())
}

fn stamp(t: chrono::DateTime<chrono::Utc>) -> String {
    t.to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

fn ago(secs: i64) -> String {
    stamp(chrono::Utc::now() - chrono::Duration::seconds(secs))
}

fn clip(v: Option<&str>, max: usize) -> Option<String> {
    let t = v?.trim();
    if t.is_empty() {
        return None;
    }
    Some(t.chars().take(max).collect())
}

/// A run id we key rows by: non-empty, at most 128 chars, no control chars.
pub fn clean_run_id(v: Option<&str>) -> Option<String> {
    let t = v?.trim();
    (!t.is_empty() && t.chars().count() <= RUN_ID_MAX && !t.chars().any(char::is_control)).then(|| t.to_string())
}

/// The wall's `target` for a toolset target.
pub fn target_kind(target: &Target) -> &'static str {
    match target {
        Target::ThisDevice => "this_device",
        Target::Guest { .. } => "cloud",
        Target::Browser { .. } => "browser",
    }
}

/// The app (or site) a step works in, for the tile header: the input's
/// `app` / `bundle_id`, else the host of its `url`. Display only.
pub fn app_of(input: &Value) -> Option<String> {
    let named = ["app", "app_name", "bundle_id"].iter().find_map(|k| input.get(*k).and_then(Value::as_str)).map(str::to_string);
    let host = || input.get("url").and_then(Value::as_str).and_then(|u| reqwest::Url::parse(u).ok()).and_then(|u| u.host_str().map(str::to_string));
    clip(named.or_else(host).as_deref(), APP_MAX)
}

// ---------------------------------------------------------------- events

/// Send one owner-wide event.
pub fn publish(owner: &str, kind: &str, data: Value) {
    let _ = AGENT_EVENTS.send((owner.to_string(), json!({ "type": kind, "ts": now(), "data": data })));
}

pub(crate) fn publish_upserted(run: &AgentRun) {
    publish(&run.owner, "agent.upserted", json!({ "agent": run }));
}

pub(crate) fn publish_ended(run: &AgentRun) {
    publish(&run.owner, "agent.ended", json!({ "run_id": run.run_id, "status": run.status, "stop_reason": run.stop_reason, "agent": run }));
}

// ---------------------------------------------------------------- store

/// What one executed step tells the registry. `owner` is the caller; the
/// link fields are already checked (see [`check_links`]).
#[derive(Debug, Clone, Default)]
pub struct StepRecord {
    pub run_id: String,
    pub owner: String,
    pub computer_id: Option<String>,
    pub computer_name: Option<String>,
    pub target: String,
    pub bot_id: Option<String>,
    pub agent_name: Option<String>,
    pub session_id: Option<String>,
    pub thread_id: Option<String>,
    pub project_id: Option<String>,
    pub app: Option<String>,
    pub step: Option<String>,
    pub frame_step_id: Option<String>,
}

/// The result of [`record_step`].
#[derive(Debug, Clone, PartialEq)]
pub enum StepOutcome {
    /// The row after the step; `changed` when it is new, came back from idle,
    /// or its status changed (an `agent.upserted` is due).
    Recorded { run: AgentRun, changed: bool },
    /// The run id is another owner's, or the run already ended (stopped,
    /// failed, or done by its client): nothing written.
    Ignored,
}

pub fn get_run(conn: &Connection, owner: &str, run_id: &str) -> rusqlite::Result<Option<AgentRun>> {
    conn.query_row(&format!("SELECT {COLS} FROM computer_agent_runs WHERE run_id = ?1 AND owner = ?2"), params![run_id, owner], row).optional()
}

fn insert_client_run(conn: &Connection, s: &StepRecord, step_count: i64, at: &str) -> rusqlite::Result<usize> {
    conn.execute(
        "INSERT INTO computer_agent_runs (run_id, owner, computer_id, computer_name, target, bot_id, agent_name, session_id, thread_id, project_id, app, status, step_count, step, frame_step_id, started_at, updated_at, driver)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, 'working', ?15, ?12, ?13, ?14, ?14, 'client')",
        params![s.run_id, s.owner, s.computer_id, s.computer_name, s.target, s.bot_id, s.agent_name, s.session_id, s.thread_id, s.project_id, s.app, s.step, s.frame_step_id, at, step_count],
    )
}

/// The result of [`open_for_ask`].
#[derive(Debug, Clone, PartialEq)]
pub enum AskRow {
    /// The row is new, or was over and is live again.
    Opened(AgentRun),
    /// Already live, or another owner's: nothing written.
    Kept,
    /// The run was stopped: it may not ask.
    Stopped,
}

/// Make sure a run that waits for a person has a live row, so a stop has
/// something to end. No step is counted. A row that ended without a stop is
/// opened again, also one its client ended: a chat keeps its run id from one
/// turn to the next and ends the run after each.
pub fn open_for_ask(conn: &mut Connection, s: &StepRecord) -> rusqlite::Result<AskRow> {
    let at = now();
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let existing: Option<(String, String, bool)> = tx
        .query_row("SELECT owner, status, ended_at IS NOT NULL FROM computer_agent_runs WHERE run_id = ?1", params![s.run_id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .optional()?;
    match existing {
        None => {
            insert_client_run(&tx, s, 0, &at)?;
        }
        Some((owner, ..)) if owner != s.owner => return Ok(AskRow::Kept),
        Some((_, _, false)) => return Ok(AskRow::Kept),
        Some((_, status, true)) if status == "stopped" => return Ok(AskRow::Stopped),
        Some(_) => {
            tx.execute(
                "UPDATE computer_agent_runs SET status = 'working', stop_reason = NULL, ended_at = NULL, driver = 'client', updated_at = ?2 WHERE run_id = ?1",
                params![s.run_id, at],
            )?;
        }
    }
    let run = tx.query_row(&format!("SELECT {COLS} FROM computer_agent_runs WHERE run_id = ?1"), params![s.run_id], row)?;
    tx.commit()?;
    Ok(AskRow::Opened(run))
}

/// Insert the run on its first step, else count the step on it.
pub fn record_step(conn: &mut Connection, s: &StepRecord) -> rusqlite::Result<StepOutcome> {
    let at = now();
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let existing: Option<(String, String, Option<String>, Option<String>)> = tx
        .query_row("SELECT owner, status, ended_at, stop_reason FROM computer_agent_runs WHERE run_id = ?1", params![s.run_id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
        .optional()?;
    let changed = match &existing {
        None => {
            insert_client_run(&tx, s, 1, &at)?;
            true
        }
        Some((owner, ..)) if owner != &s.owner => return Ok(StepOutcome::Ignored),
        Some((_, _, Some(_), reason)) if !matches!(reason.as_deref(), Some(IDLE_REASON | RESTART_REASON)) => return Ok(StepOutcome::Ignored),
        Some((_, status, ended_at, _)) => {
            tx.execute(
                "UPDATE computer_agent_runs SET
                    computer_id = COALESCE(?2, computer_id),
                    computer_name = COALESCE(?3, computer_name),
                    target = ?4,
                    bot_id = COALESCE(?5, bot_id),
                    agent_name = COALESCE(?6, agent_name),
                    session_id = COALESCE(?7, session_id),
                    thread_id = COALESCE(?8, thread_id),
                    project_id = COALESCE(?9, project_id),
                    app = COALESCE(?10, app),
                    driver = CASE WHEN ended_at IS NOT NULL AND stop_reason = 'api_restart' THEN 'client' ELSE COALESCE(driver, 'client') END,
                    status = 'working', stop_reason = NULL, ended_at = NULL,
                    step_count = step_count + 1,
                    step = COALESCE(?11, step),
                    frame_step_id = COALESCE(?12, frame_step_id),
                    updated_at = ?13
                 WHERE run_id = ?1",
                params![s.run_id, s.computer_id, s.computer_name, s.target, s.bot_id, s.agent_name, s.session_id, s.thread_id, s.project_id, s.app, s.step, s.frame_step_id, at],
            )?;
            ended_at.is_some() || status != "working"
        }
    };
    let run = tx.query_row(&format!("SELECT {COLS} FROM computer_agent_runs WHERE run_id = ?1"), params![s.run_id], row)?;
    tx.commit()?;
    Ok(StepOutcome::Recorded { run, changed })
}

/// A run the server starts itself (`aci_routes::start_run`), stored with
/// `driver = 'server'`. A run id that already exists is left alone, except
/// that a live one of the same owner becomes server-driven.
#[derive(Debug, Clone, Default)]
pub struct NewRun {
    pub run_id: String,
    pub owner: String,
    pub computer_id: Option<String>,
    pub computer_name: Option<String>,
    pub target: String,
    pub bot_id: Option<String>,
    pub thread_id: Option<String>,
    pub step: Option<String>,
}

pub fn insert_run(conn: &Connection, n: &NewRun) -> rusqlite::Result<Option<AgentRun>> {
    let at = now();
    let added = conn.execute(
        "INSERT INTO computer_agent_runs (run_id, owner, computer_id, computer_name, target, bot_id, thread_id, status, step_count, step, started_at, updated_at, driver)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 'working', 0, ?8, ?9, ?9, 'server') ON CONFLICT(run_id) DO NOTHING",
        params![n.run_id, n.owner, n.computer_id, n.computer_name, n.target, n.bot_id, n.thread_id, n.step, at],
    )?;
    if added == 0 {
        // The row is left alone, but the server drives the run from now on.
        conn.execute(
            "UPDATE computer_agent_runs SET driver = 'server' WHERE run_id = ?1 AND owner = ?2 AND ended_at IS NULL",
            params![n.run_id, n.owner],
        )?;
        return Ok(None);
    }
    get_run(conn, &n.owner, &n.run_id)
}

/// Set a live run's status (`needs_you`, `paused`, `working`). `None` when the
/// run is not the owner's, is ended, or already has that status.
pub fn set_live_status(conn: &Connection, owner: &str, run_id: &str, status: &str) -> rusqlite::Result<Option<AgentRun>> {
    if !LIVE_STATUSES.contains(&status) {
        return Ok(None);
    }
    let n = conn.execute(
        "UPDATE computer_agent_runs SET status = ?3, updated_at = ?4 WHERE run_id = ?1 AND owner = ?2 AND ended_at IS NULL AND status != ?3",
        params![run_id, owner, status, now()],
    )?;
    if n == 0 {
        return Ok(None);
    }
    get_run(conn, owner, run_id)
}

/// End a live run. `None` when it is not the owner's or already ended.
pub fn end_run(conn: &Connection, owner: &str, run_id: &str, status: &str, reason: Option<&str>) -> rusqlite::Result<Option<AgentRun>> {
    let status = if END_STATUSES.contains(&status) { status } else { "done" };
    let at = now();
    let n = conn.execute(
        "UPDATE computer_agent_runs SET status = ?3, stop_reason = ?4, ended_at = ?5, updated_at = ?5 WHERE run_id = ?1 AND owner = ?2 AND ended_at IS NULL",
        params![run_id, owner, status, clip(reason, LINK_MAX), at],
    )?;
    if n == 0 {
        return Ok(None);
    }
    get_run(conn, owner, run_id)
}

/// End every live client-driven run that has gone quiet (see the module
/// doc); a `driver = 'server'` row is never swept, nor is a run held for a
/// person. Returns the ended rows, every owner's.
pub fn sweep_idle(conn: &Connection) -> rusqlite::Result<Vec<AgentRun>> {
    let (idle, waiting) = (ago(IDLE_TTL_SECS), ago(WAITING_TTL_SECS));
    let stale: Vec<(String, String)> = conn
        .prepare(
            "SELECT run_id, owner FROM computer_agent_runs WHERE ended_at IS NULL AND (driver IS NULL OR driver != 'server') AND (
                (status = 'working' AND updated_at < ?1) OR (status IN ('needs_you', 'paused') AND updated_at < ?2))
             LIMIT 500",
        )?
        .query_map(params![idle, waiting], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    let mut ended = Vec::new();
    for (run_id, owner) in stale {
        // Held for a person (an ask, queued ones too, or a blocked page).
        if crate::computer_v2::run_has_ask(&run_id) || crate::computer_block::is_held(&run_id) {
            continue;
        }
        if let Some(run) = end_run(conn, &owner, &run_id, "done", Some(IDLE_REASON))? {
            ended.push(run);
        }
    }
    Ok(ended)
}

/// Which rows a list returns.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Scope {
    /// working, needs_you, paused.
    Active,
    /// Live runs plus runs that ended in the last [`RECENT_HOURS`].
    #[default]
    Recent,
    /// Every stored run (newest first, at most [`LIST_LIMIT`]).
    All,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct ListQuery {
    #[serde(default)]
    pub status: Scope,
    #[serde(default)]
    pub session_id: Option<String>,
    #[serde(default)]
    pub bot_id: Option<String>,
    #[serde(default)]
    pub computer_id: Option<String>,
}

/// The WHERE clause (owner + filters, without the status scope) and its params.
fn filter_clause(owner: &str, q: &ListQuery) -> (String, Vec<String>) {
    let mut sql = String::from("owner = ?1");
    let mut args = vec![owner.to_string()];
    for (col, v) in [("session_id", &q.session_id), ("bot_id", &q.bot_id), ("computer_id", &q.computer_id)] {
        if let Some(v) = v.as_deref().map(str::trim).filter(|v| !v.is_empty()) {
            args.push(v.to_string());
            sql.push_str(&format!(" AND {col} = ?{}", args.len()));
        }
    }
    (sql, args)
}

pub fn list(conn: &Connection, owner: &str, q: &ListQuery) -> rusqlite::Result<Vec<AgentRun>> {
    let (mut sql, mut args) = filter_clause(owner, q);
    match q.status {
        Scope::Active => sql.push_str(" AND ended_at IS NULL"),
        Scope::Recent => {
            args.push(ago(RECENT_HOURS * 3600));
            sql.push_str(&format!(" AND (ended_at IS NULL OR ended_at >= ?{})", args.len()));
        }
        Scope::All => {}
    }
    let query = format!("SELECT {COLS} FROM computer_agent_runs WHERE {sql} ORDER BY (ended_at IS NULL) DESC, updated_at DESC, run_id LIMIT {LIST_LIMIT}");
    let mut stmt = conn.prepare(&query)?;
    let rows = stmt.query_map(params_from_iter(args.iter()), row)?.collect();
    rows
}

/// Counts for the wall header, under the same filters as the list:
/// `{active, working, needs_you, paused, ended_recent}`.
pub fn counts(conn: &Connection, owner: &str, q: &ListQuery) -> rusqlite::Result<Value> {
    let (sql, mut args) = filter_clause(owner, q);
    args.push(ago(RECENT_HOURS * 3600));
    let query = format!(
        "SELECT
            COALESCE(SUM(ended_at IS NULL AND status = 'working'), 0),
            COALESCE(SUM(ended_at IS NULL AND status = 'needs_you'), 0),
            COALESCE(SUM(ended_at IS NULL AND status = 'paused'), 0),
            COALESCE(SUM(ended_at IS NOT NULL AND ended_at >= ?{}), 0)
         FROM computer_agent_runs WHERE {sql}",
        args.len()
    );
    let (working, needs_you, paused, ended): (i64, i64, i64, i64) = conn.query_row(&query, params_from_iter(args.iter()), |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?;
    Ok(json!({ "active": working + needs_you + paused, "working": working, "needs_you": needs_you, "paused": paused, "ended_recent": ended }))
}

/// The links a client sends, kept only when they are the owner's own:
/// `(session_id, thread_id, thread's bot_id, project_id)`.
pub fn check_links(conn: &Connection, owner: &str, session_id: Option<&str>, project_id: Option<&str>) -> (Option<String>, Option<String>, Option<String>, Option<String>) {
    let session = clip(session_id, LINK_MAX).filter(|s| session_owned(conn, owner, s));
    let (thread, bot) = session
        .as_deref()
        .and_then(|s| {
            conn.query_row(
                "SELECT t.id, t.bot_id FROM bot_thread_sessions s JOIN bot_threads t ON t.id = s.thread_id WHERE s.session_id = ?1 AND t.user_id = ?2 ORDER BY s.generation DESC LIMIT 1",
                params![s, owner],
                |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?)),
            )
            .optional()
            .ok()
            .flatten()
        })
        .map(|(t, b)| (Some(t), b))
        .unwrap_or((None, None));
    let project = clip(project_id, LINK_MAX).filter(|p| crate::computer_safety::project_owned(conn, owner, p).unwrap_or(false));
    (session, thread, bot, project)
}

/// True when `session_id` is one of the owner's chat sessions (agent, cowork,
/// beta, bot-thread or project sessions).
pub fn session_owned(conn: &Connection, owner: &str, session_id: &str) -> bool {
    const SQL: &str = "SELECT 1 FROM agent_sessions WHERE id = ?1 AND user_id = ?2
        UNION ALL SELECT 1 FROM cowork_sessions WHERE id = ?1 AND user_id = ?2
        UNION ALL SELECT 1 FROM beta_sessions WHERE id = ?1 AND user_id = ?2
        UNION ALL SELECT 1 FROM bot_thread_sessions s JOIN bot_threads t ON t.id = s.thread_id WHERE s.session_id = ?1 AND t.user_id = ?2
        UNION ALL SELECT 1 FROM project_session_memberships WHERE session_id = ?1 AND user_id = ?2
        LIMIT 1";
    conn.query_row(SQL, params![session_id, owner], |_| Ok(())).optional().ok().flatten().is_some()
}

/// The thread is the owner's bot thread: `Some(bot_id)` (possibly empty).
fn thread_owned(conn: &Connection, owner: &str, thread_id: &str) -> Option<Option<String>> {
    conn.query_row("SELECT bot_id FROM bot_threads WHERE id = ?1 AND user_id = ?2", params![thread_id, owner], |r| r.get::<_, Option<String>>(0)).optional().ok().flatten()
}

// ---------------------------------------------------------------- hooks

/// After one executed toolset step (`computer_toolset::execute_unredacted`
/// and `execute_step`): count it on the run's row and send `agent.step`
/// (plus `agent.upserted` when the row is new or its status changed).
/// Then count the step on the breaker (`computer_breaker::record_action`),
/// after the row is written so a trip's `paused` status is the last word.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn on_step(
    state: &Arc<AppState>,
    user: &AuthUser,
    computer: &ComputerResponse,
    target: &Target,
    req: &ToolsetRequest,
    actor: &ActionActor,
    point: Option<(i64, i64)>,
    screen: Option<(u32, u32)>,
    ok: bool,
    frame_step_id: Option<String>,
) {
    record_step_row(state, user, computer, target, req, actor, point, screen, ok, frame_step_id).await;
    let run_id = clean_run_id(req.run_id.as_deref());
    crate::computer_breaker::record_action(state, &user.user_id, run_id.as_deref(), ok).await;
}

#[allow(clippy::too_many_arguments)]
async fn record_step_row(
    state: &Arc<AppState>,
    user: &AuthUser,
    computer: &ComputerResponse,
    target: &Target,
    req: &ToolsetRequest,
    actor: &ActionActor,
    point: Option<(i64, i64)>,
    screen: Option<(u32, u32)>,
    ok: bool,
    frame_step_id: Option<String>,
) {
    let Some(run_id) = clean_run_id(req.run_id.as_deref()) else { return };
    let owner = user.user_id.clone();
    let mut rec = StepRecord {
        run_id: run_id.clone(),
        owner: owner.clone(),
        computer_id: Some(computer.id.clone()),
        computer_name: clip(Some(&computer.name), LINK_MAX),
        target: target_kind(target).to_string(),
        bot_id: None,
        agent_name: actor.name.clone(),
        app: app_of(&req.input),
        step: actor.step.clone(),
        frame_step_id: frame_step_id.clone(),
        ..Default::default()
    };
    let fallback_bot = actor.agent_id.clone().or_else(|| computer.bot_id.clone().filter(|b| !b.trim().is_empty()));
    let (session, project) = (req.session_id.clone(), req.project_id.clone());
    let db = state.db.clone();
    let outcome = tokio::task::spawn_blocking(move || -> rusqlite::Result<StepOutcome> {
        let mut conn = db.connect()?;
        let (session_id, thread_id, thread_bot, project_id) = check_links(&conn, &rec.owner, session.as_deref(), project.as_deref());
        rec.bot_id = thread_bot.filter(|b| !b.is_empty()).or(fallback_bot);
        (rec.session_id, rec.thread_id, rec.project_id) = (session_id, thread_id, project_id);
        record_step(&mut conn, &rec)
    })
    .await;
    let (run, changed) = match outcome {
        Ok(Ok(StepOutcome::Recorded { run, changed })) => (run, changed),
        Ok(Ok(StepOutcome::Ignored)) => return,
        other => {
            tracing::warn!(run_id = %run_id, ?other, "computer agent row could not be written");
            return;
        }
    };
    if changed {
        publish_upserted(&run);
    }
    publish(
        &owner,
        "agent.step",
        json!({
            "run_id": run.run_id,
            "step_count": run.step_count,
            "step": run.step,
            "member": req.member,
            "ok": ok,
            "x": point.map(|p| p.0),
            "y": point.map(|p| p.1),
            "screen_w": screen.map(|s| s.0),
            "screen_h": screen.map(|s| s.1),
            "frame_step_id": run.frame_step_id,
            "at": run.updated_at,
        }),
    );
}

/// What a run's latest toolset call says about the run, kept so [`on_ask`] can
/// write the same row [`on_step`] would after the call.
#[derive(Debug, Clone, Default)]
struct RunCall {
    actor: ActionActor,
    session_id: Option<String>,
    project_id: Option<String>,
    app: Option<String>,
}

/// By `(owner, run_id)`.
static RUN_CALLS: Lazy<Mutex<HashMap<(String, String), (RunCall, Instant)>>> = Lazy::new(|| Mutex::new(HashMap::new()));
const RUN_CALL_TTL: Duration = Duration::from_secs(3600);

/// A toolset call of a named run starts (`computer_toolset::execute_unredacted`).
pub(crate) fn note_call(owner: &str, req: &ToolsetRequest) {
    let Some(run_id) = clean_run_id(req.run_id.as_deref()) else { return };
    let call = RunCall {
        // No step text: it is masked with the owner's secrets only later.
        actor: ActionActor { step: None, ..ActionActor::from_request(req, &[]) },
        session_id: req.session_id.clone(),
        project_id: req.project_id.clone(),
        app: app_of(&req.input),
    };
    let mut calls = RUN_CALLS.lock().unwrap_or_else(|p| p.into_inner());
    calls.retain(|_, (_, at)| at.elapsed() < RUN_CALL_TTL);
    calls.insert((owner.to_string(), run_id), (call, Instant::now()));
}

/// The run is about to wait for a person: its row is live before the ask is
/// shown ([`open_for_ask`]), so [`stop_run`] has a row to end and the run's
/// next call gets `run_stopped`. `false`: the run was stopped already. A call
/// without a run id of its own is a one-off and still makes no row.
pub(crate) async fn on_ask(state: &Arc<AppState>, user: &AuthUser, computer: &ComputerResponse, target: &Target, run_id: &str) -> bool {
    let Some(run_id) = clean_run_id(Some(run_id)).filter(|r| !crate::computer_toolset::is_one_off_run(r)) else { return true };
    let owner = user.user_id.clone();
    let call = RUN_CALLS.lock().unwrap_or_else(|p| p.into_inner()).get(&(owner.clone(), run_id.clone())).map(|(c, _)| c.clone()).unwrap_or_default();
    let mut rec = StepRecord {
        run_id: run_id.clone(),
        owner,
        computer_id: Some(computer.id.clone()),
        computer_name: clip(Some(&computer.name), LINK_MAX),
        target: target_kind(target).to_string(),
        agent_name: call.actor.name,
        app: call.app,
        ..Default::default()
    };
    let fallback_bot = call.actor.agent_id.or_else(|| computer.bot_id.clone().filter(|b| !b.trim().is_empty()));
    let (session, project) = (call.session_id, call.project_id);
    let db = state.db.clone();
    let opened = tokio::task::spawn_blocking(move || -> rusqlite::Result<AskRow> {
        let mut conn = db.connect()?;
        let (session_id, thread_id, thread_bot, project_id) = check_links(&conn, &rec.owner, session.as_deref(), project.as_deref());
        rec.bot_id = thread_bot.filter(|b| !b.is_empty()).or(fallback_bot);
        (rec.session_id, rec.thread_id, rec.project_id) = (session_id, thread_id, project_id);
        // The client had ended this run: that task's "For this task" grants
        // ended with it, and an ask must not make them count again.
        let over = get_run(&conn, &rec.owner, &rec.run_id)?.is_some_and(|r| !r.is_live() && !matches!(r.stop_reason.as_deref(), Some(IDLE_REASON | RESTART_REASON)));
        if over {
            crate::task_grants::revoke_for_run(&db, &rec.owner, &rec.run_id);
        }
        open_for_ask(&mut conn, &rec)
    })
    .await;
    match opened {
        Ok(Ok(AskRow::Opened(run))) => publish_upserted(&run),
        Ok(Ok(AskRow::Kept)) => {}
        Ok(Ok(AskRow::Stopped)) => return false,
        other => tracing::error!(run_id = %run_id, ?other, "no row for a run that asks for a person: a stop can't be stored"),
    }
    true
}

/// A toolset call answered 409 `approval_required`: the run waits on the
/// person. Only a row that already exists changes.
pub(crate) async fn on_needs_you(state: &Arc<AppState>, user: &AuthUser, run_id: Option<&str>) {
    let Some(run_id) = clean_run_id(run_id) else { return };
    let (db, owner) = (state.db.clone(), user.user_id.clone());
    if let Ok(Ok(Some(run))) = tokio::task::spawn_blocking(move || set_live_status(&db.connect()?, &owner, &run_id, "needs_you")).await {
        publish_upserted(&run);
    }
}

/// The person answered (or the ask timed out): a run [`on_needs_you`] marked
/// works again. A run paused or ended meanwhile keeps its status.
pub(crate) async fn on_person_done(state: &Arc<AppState>, user: &AuthUser, run_id: &str) {
    let Some(run_id) = clean_run_id(Some(run_id)) else { return };
    let (db, owner) = (state.db.clone(), user.user_id.clone());
    let done = tokio::task::spawn_blocking(move || {
        let conn = db.connect()?;
        match get_run(&conn, &owner, &run_id)? {
            Some(run) if run.status == "needs_you" => set_live_status(&conn, &owner, &run_id, "working"),
            _ => Ok(None),
        }
    })
    .await;
    if let Ok(Ok(Some(run))) = done {
        publish_upserted(&run);
    }
}

/// A run `aci_routes::start_run` started (ACU planning or phone web). The run
/// is exempt from the idle sweep until [`on_run_ended`].
pub(crate) async fn on_run_started(db: &DbHandle, mut n: NewRun) {
    SERVER_DRIVEN.lock().unwrap_or_else(|p| p.into_inner()).insert(n.run_id.clone());
    let db = db.clone();
    let done = tokio::task::spawn_blocking(move || -> rusqlite::Result<Option<AgentRun>> {
        let conn = db.connect()?;
        // The thread is a display link: kept only when it is the owner's.
        let thread_bot = n.thread_id.as_deref().and_then(|t| thread_owned(&conn, &n.owner, t));
        if thread_bot.is_none() {
            n.thread_id = None;
        }
        n.bot_id = n.bot_id.or(thread_bot.flatten()).filter(|b| !b.trim().is_empty());
        n.step = clip(n.step.as_deref(), 120);
        insert_run(&conn, &n)
    })
    .await;
    match done {
        Ok(Ok(Some(run))) => publish_upserted(&run),
        Ok(Ok(None)) => {}
        other => tracing::warn!(?other, "computer agent run row could not be written"),
    }
}

/// The task of a server-driven run finished.
pub(crate) async fn on_run_ended(db: &DbHandle, owner: &str, run_id: &str, status: &str, reason: Option<&str>) {
    SERVER_DRIVEN.lock().unwrap_or_else(|p| p.into_inner()).remove(run_id);
    let (db, owner, run_id, status, reason) = (db.clone(), owner.to_string(), run_id.to_string(), status.to_string(), reason.map(str::to_string));
    if let Ok(Ok(Some(run))) = tokio::task::spawn_blocking(move || end_run(&db.connect()?, &owner, &run_id, &status, reason.as_deref())).await {
        publish_ended(&run);
    }
}

// ---------------------------------------------------------------- subtasks

/// Mask text that leaves the server in an event: vault secrets and
/// key-shaped strings, then the goal masking (`key=value` credentials) every
/// logged goal and safety event gets (`aci_safety::mask_sensitive_data`).
pub(crate) fn mask_text(text: &str, secrets: &[String]) -> String {
    let mut spans = crate::computer_safety::find_pii(text, &["secret"], secrets);
    spans.sort_by_key(|s| s.0);
    let (mut out, mut at) = (String::with_capacity(text.len()), 0);
    for (s, e, _) in spans {
        let s = s.max(at);
        if e <= s {
            continue;
        }
        out.push_str(&text[at..s]);
        out.push_str("[secret redacted]");
        at = e;
    }
    out.push_str(&text[at..]);
    crate::aci_safety::mask_sensitive_data(&out)
}

/// A subtask child run as it starts. `goal` is raw; it is masked here.
#[derive(Debug, Clone, Default)]
pub(crate) struct NewSubtask {
    pub run_id: String,
    pub parent_run_id: String,
    pub owner: String,
    pub computer_id: Option<String>,
    pub computer_name: Option<String>,
    pub target: String,
    pub bot_id: Option<String>,
    pub agent_name: Option<String>,
    pub goal: String,
    /// The loop's steps run under the parent's run id (a single
    /// `run_subtask` / `run_skill`), so this row counts them itself.
    pub count_steps: bool,
}

/// Write (or restart) a child row: `parent_run_id` set, server-driven, live,
/// its step the masked goal. A run id another owner holds is left alone
/// (`None`). A `run_parallel` child id (`<parent>:s1`) repeats across fan-outs
/// of one parent, so an existing row of the same owner starts over.
pub(crate) fn insert_subtask(conn: &Connection, n: &NewSubtask, goal: &str) -> rusqlite::Result<Option<AgentRun>> {
    let at = now();
    conn.execute(
        "INSERT INTO computer_agent_runs (run_id, owner, computer_id, computer_name, target, bot_id, agent_name, parent_run_id, status, step_count, step, started_at, updated_at, driver)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, 'working', 0, ?9, ?10, ?10, 'server')
         ON CONFLICT(run_id) DO UPDATE SET
            computer_id = excluded.computer_id, computer_name = excluded.computer_name, target = excluded.target,
            bot_id = excluded.bot_id, agent_name = excluded.agent_name, parent_run_id = excluded.parent_run_id,
            status = 'working', stop_reason = NULL, ended_at = NULL, step_count = 0, step = excluded.step,
            frame_step_id = NULL, started_at = excluded.started_at, updated_at = excluded.updated_at, driver = 'server'
         WHERE computer_agent_runs.owner = excluded.owner",
        params![n.run_id, n.owner, n.computer_id, n.computer_name, n.target, n.bot_id, n.agent_name, n.parent_run_id, clip(Some(goal), 120), at],
    )?;
    get_run(conn, &n.owner, &n.run_id)
}

/// Count one step on a child row whose steps run under its parent's run id
/// (a single `run_subtask` / `run_skill`). `None` when the row is ended.
fn count_subtask_step(conn: &Connection, owner: &str, run_id: &str, step: &str) -> rusqlite::Result<Option<AgentRun>> {
    let n = conn.execute(
        "UPDATE computer_agent_runs SET step_count = step_count + 1, step = ?3, updated_at = ?4 WHERE run_id = ?1 AND owner = ?2 AND ended_at IS NULL",
        params![run_id, owner, step, now()],
    )?;
    if n == 0 {
        return Ok(None);
    }
    get_run(conn, owner, run_id)
}

/// How a subtask body's `status` ends its child row: `(row status, stop_reason)`.
/// A loop that handed the goal back to the planner (escalated, use_api,
/// needs_confirmation) ran as asked: `done` with that reason.
pub(crate) fn subtask_end(status: &str) -> (&'static str, Option<&'static str>) {
    match status {
        "done" => ("done", None),
        "escalated" => ("done", Some("escalated")),
        "use_api" => ("done", Some("use_api")),
        "needs_confirmation" => ("done", Some("needs_confirmation")),
        "stopped" => ("stopped", Some("stopped")),
        "paused" => ("stopped", Some("paused")),
        "denied" => ("failed", Some("denied")),
        _ => ("failed", Some("error")),
    }
}

/// The one-line summary a `finished` event carries for a subtask body (or
/// the driver error that ended it), before masking.
pub(crate) fn subtask_summary(out: Result<&Value, &str>) -> String {
    let body = match out {
        Ok(b) => b,
        Err(e) => return format!("Failed: {e}"),
    };
    let status = body.get("status").and_then(Value::as_str).unwrap_or("failed");
    let actions = body.get("actions").and_then(Value::as_u64).unwrap_or(0);
    let acts = if actions == 1 { "1 action".to_string() } else { format!("{actions} actions") };
    let head = match status {
        "done" => format!("Done in {acts}"),
        "escalated" => format!("Handed back to the planner after {acts}"),
        "use_api" => "Handed to an API call; the screen is untouched".to_string(),
        "needs_confirmation" => format!("Waiting for the person to confirm a step, after {acts}"),
        "paused" => format!("Paused after {acts}"),
        "stopped" => format!("Stopped after {acts}"),
        "denied" => format!("A step was not allowed, after {acts}"),
        other => format!("Ended {other} after {acts}"),
    };
    match body.get("reason").and_then(Value::as_str).map(str::trim).filter(|r| !r.is_empty()) {
        Some(r) => format!("{head}: {r}"),
        None => format!("{head}."),
    }
}

/// One live subtask child run: sends its `computer.subtask` events and ends
/// its row. Dropped without [`SubtaskRun::finished`] (the call's future was
/// cancelled), it ends the row as `failed` (`cancelled`).
pub(crate) struct SubtaskRun {
    db: DbHandle,
    owner: String,
    run_id: String,
    parent_run_id: String,
    goal: String,
    secrets: Vec<String>,
    /// The child's steps run under the parent's run id, so `on_step` does not
    /// count them on this row: [`SubtaskRun::step`] does.
    count_steps: bool,
    ended: bool,
}

impl SubtaskRun {
    fn event(&self, phase: &str, message: Option<&str>) {
        let mut data = json!({ "phase": phase, "run_id": self.run_id, "parent_run_id": self.parent_run_id, "goal": self.goal });
        if let Some(m) = message {
            data["message"] = json!(m);
        }
        publish(&self.owner, "computer.subtask", data);
    }

    /// One step of the loop ran. `message` is plain server text (what kind of
    /// step), never screen or model text.
    pub(crate) async fn step(&self, message: &str) {
        if self.count_steps {
            let (db, o, r, m) = (self.db.clone(), self.owner.clone(), self.run_id.clone(), message.to_string());
            match tokio::task::spawn_blocking(move || count_subtask_step(&db.connect()?, &o, &r, &m)).await {
                Ok(Ok(_)) => {}
                other => tracing::warn!(run_id = %self.run_id, ?other, "subtask step not counted"),
            }
        }
        self.event("step", Some(message));
    }

    /// The child run was stopped on its own (`/computer-agents/<child>/stop`):
    /// a single subtask's steps run under its parent's run id, so the
    /// breaker gate on those steps does not see it.
    pub(crate) async fn stopped(&self) -> bool {
        let (db, o, r) = (self.db.clone(), self.owner.clone(), self.run_id.clone());
        matches!(
            tokio::task::spawn_blocking(move || get_run(&db.connect()?, &o, &r)).await,
            Ok(Ok(Some(run))) if run.status == "stopped"
        )
    }

    /// The loop ended: end the row with [`subtask_end`] (a row a stop already
    /// ended stays as the stop left it) and send `finished` with the masked
    /// summary.
    pub(crate) async fn finished(mut self, out: Result<&Value, &str>) {
        self.ended = true;
        let status = match out {
            Ok(b) => b.get("status").and_then(Value::as_str).unwrap_or("failed").to_string(),
            Err(_) => "failed".to_string(),
        };
        let summary = mask_text(&subtask_summary(out), &self.secrets).chars().take(400).collect::<String>();
        self.end(&status).await;
        self.event("finished", Some(&summary));
    }

    async fn end(&self, status: &str) {
        SUBTASKS.lock().unwrap_or_else(|p| p.into_inner()).remove(&self.run_id);
        let (row_status, reason) = subtask_end(status);
        let (db, o, r) = (self.db.clone(), self.owner.clone(), self.run_id.clone());
        match tokio::task::spawn_blocking(move || end_run(&db.connect()?, &o, &r, row_status, reason)).await {
            Ok(Ok(Some(run))) => publish_ended(&run),
            Ok(Ok(None)) => {}
            other => tracing::warn!(run_id = %self.run_id, ?other, "subtask row not ended"),
        }
    }
}

impl Drop for SubtaskRun {
    fn drop(&mut self) {
        if self.ended {
            return;
        }
        SUBTASKS.lock().unwrap_or_else(|p| p.into_inner()).remove(&self.run_id);
        let Ok(rt) = tokio::runtime::Handle::try_current() else { return };
        let me = SubtaskRun {
            db: self.db.clone(),
            owner: self.owner.clone(),
            run_id: self.run_id.clone(),
            parent_run_id: self.parent_run_id.clone(),
            goal: self.goal.clone(),
            secrets: Vec::new(),
            count_steps: false,
            ended: true,
        };
        rt.spawn(async move {
            me.end("cancelled").await;
            me.event("finished", Some("Cancelled: the call that ran the subtask ended."));
        });
    }
}

/// A subtask loop starts a child run: write the row (`parent_run_id` set),
/// send `agent.upserted` and `computer.subtask` `started`.
pub(crate) async fn subtask_started(db: &DbHandle, n: NewSubtask) -> SubtaskRun {
    let secrets: Vec<String> = crate::aci_credentials::CREDENTIALS.screening_secrets(&n.owner).into_iter().map(|(_, v, _)| v).collect();
    let goal = mask_text(&n.goal, &secrets).chars().take(LINK_MAX).collect::<String>();
    SUBTASKS.lock().unwrap_or_else(|p| p.into_inner()).insert(n.run_id.clone());
    let sub = SubtaskRun {
        db: db.clone(),
        owner: n.owner.clone(),
        run_id: n.run_id.clone(),
        parent_run_id: n.parent_run_id.clone(),
        goal: goal.clone(),
        secrets,
        count_steps: n.count_steps,
        ended: false,
    };
    let (db, g) = (db.clone(), goal);
    match tokio::task::spawn_blocking(move || insert_subtask(&db.connect()?, &n, &g)).await {
        Ok(Ok(Some(run))) => publish_upserted(&run),
        Ok(Ok(None)) => {}
        other => tracing::warn!(run_id = %sub.run_id, ?other, "subtask row could not be written"),
    }
    sub.event("started", None);
    sub
}

/// Run [`sweep_idle`] and send `agent.ended` for each run it ended.
pub async fn sweep_and_publish(db: &DbHandle) {
    let db = db.clone();
    match tokio::task::spawn_blocking(move || sweep_idle(&db.connect()?)).await {
        Ok(Ok(ended)) => ended.iter().for_each(publish_ended),
        other => tracing::warn!(?other, "computer agent idle sweep failed"),
    }
}

/// At start: a live server-driven run (`driver = 'server'`, or a phone row
/// from before V321) whose task is not alive in this process (`live`) was
/// driven by a task of the API process that is gone (ACU watcher, phone web,
/// subtask loop), so it ends as `failed` ([`RESTART_REASON`]) instead of
/// staying open forever. Returns the ended rows.
///
/// An ACU run keeps running in the ACU process; if it calls the toolset
/// again with its run id, [`record_step`] brings the row back as
/// client-driven, so the idle sweep ends it when it goes quiet.
pub fn end_orphaned_after_restart(conn: &Connection, live: &HashSet<String>) -> rusqlite::Result<Vec<AgentRun>> {
    let orphans: Vec<(String, String)> = conn
        .prepare("SELECT run_id, owner FROM computer_agent_runs WHERE ended_at IS NULL AND (driver = 'server' OR (driver IS NULL AND target = 'phone')) LIMIT 500")?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    let mut ended = Vec::new();
    for (run_id, owner) in orphans.into_iter().filter(|(r, _)| !live.contains(r)) {
        if let Some(run) = end_run(conn, &owner, &run_id, "failed", Some(RESTART_REASON))? {
            ended.push(run);
        }
    }
    Ok(ended)
}

/// The idle sweep, every 30 s, until shutdown (started in main.rs). It first
/// ends the runs a restart orphaned ([`end_orphaned_after_restart`]).
pub fn spawn_idle_sweeper(state: Arc<AppState>, mut shutdown: tokio::sync::broadcast::Receiver<()>) {
    tokio::spawn(async move {
        let db = state.db.clone();
        let live = live_tasks();
        match tokio::task::spawn_blocking(move || end_orphaned_after_restart(&db.connect()?, &live)).await {
            Ok(Ok(ended)) => ended.iter().for_each(publish_ended),
            other => tracing::warn!(?other, "computer agent restart cleanup failed"),
        }
        let mut interval = tokio::time::interval(Duration::from_secs(30));
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            tokio::select! {
                _ = shutdown.recv() => break,
                _ = interval.tick() => sweep_and_publish(&state.db).await,
            }
        }
    });
}

// ---------------------------------------------------------------- stop

/// Why a stop was refused.
#[derive(Debug)]
pub enum StopError {
    /// No run with that id is the caller's (another owner's run looks the same).
    NotFound,
    Db(String),
}

/// One stopped run.
#[derive(Debug, Clone)]
pub struct Stopped {
    pub run_id: String,
    /// Always "stopped" (a run that had already ended answers its own status).
    pub status: String,
    pub agent: Option<AgentRun>,
}

/// The result of [`stop_all`].
#[derive(Debug, Clone)]
pub struct StoppedAll {
    pub run_ids: Vec<String>,
    pub epoch: i64,
}

/// Who may stop a phone run (`phone_runs`, not in this table): the account
/// its starter named, else the runtime's paired owner or the owner of its
/// holds / card (`phone_runs::owns_run`). A run nobody can trace is nobody's.
fn phone_run_owned(state: &Arc<AppState>, owner: &str, run_id: &str, run_owner: &str) -> bool {
    if !run_owner.is_empty() {
        return run_owner == owner;
    }
    crate::phone_runs::owns_run(&state.db, owner, run_id)
}

/// What a run id names for this caller.
enum Stoppable {
    /// A row in `computer_agent_runs` (any target).
    Row(AgentRun),
    /// A phone task, skill or Explore run (`phone_runs`) with no row.
    PhoneOnly,
}

async fn stoppable(state: &Arc<AppState>, owner: &str, run_id: &str) -> Result<Stoppable, StopError> {
    let (db, rid) = (state.db.clone(), run_id.to_string());
    let found = tokio::task::spawn_blocking(move || -> rusqlite::Result<Option<AgentRun>> {
        db.connect()?.query_row(&format!("SELECT {COLS} FROM computer_agent_runs WHERE run_id = ?1"), params![rid], row).optional()
    })
    .await
    .map_err(|e| StopError::Db(e.to_string()))?
    .map_err(|e| StopError::Db(e.to_string()))?;
    match found {
        Some(run) if run.owner == owner => Ok(Stoppable::Row(run)),
        Some(_) => Err(StopError::NotFound),
        None => {
            let phone = crate::phone_runs::active_runs().into_iter().find(|(id, _)| id == run_id);
            match phone {
                Some((id, run_owner)) if phone_run_owned(state, owner, &id, &run_owner) => Ok(Stoppable::PhoneOnly),
                _ => Err(StopError::NotFound),
            }
        }
    }
}

/// Stop one run of `owner` without writing the event row (callers write one:
/// `stop` for [`stop_run`], one `stop_all` for [`stop_all`]):
/// * signal the loop that drives it: a phone web run's flag
///   (`aci_routes`), a phone task / skill / Explore flag (`phone_runs`), and
///   the ACU engine's cancel for a run the server started;
/// * end its row (and its fan-out children's) as `stopped`, so the next
///   toolset call of the run, or of a subtask loop inside it, gets
///   `run_stopped` (`computer_breaker::check`);
/// * release its agent lease, end its agent display and Safari window
///   (`computer_agent_display::end_run`), revoke its run-scoped grants;
/// * send `agent.ended`.
///
/// Returns the run's row after the stop (if it had a live one) and the ids
/// this call stopped (the run when anything was stopped, plus children).
async fn halt(state: &Arc<AppState>, owner: &str, run_id: &str, reason: &str, row: Option<&AgentRun>) -> (Option<AgentRun>, Vec<String>) {
    let web_flag = crate::aci_routes::request_phone_web_stop(run_id);
    let phone_flag = crate::phone_runs::request_stop(run_id);
    let server_driven = SERVER_DRIVEN.lock().unwrap_or_else(|p| p.into_inner()).remove(run_id);
    if server_driven && !web_flag && row.is_some_and(|r| r.target != "phone") {
        crate::aci_routes::cancel_acu_run(state, run_id);
    }
    crate::computer_breaker::forget_run(owner, run_id);

    let (db, o, rid, why) = (state.db.clone(), owner.to_string(), run_id.to_string(), reason.to_string());
    let ended = tokio::task::spawn_blocking(move || -> rusqlite::Result<(Option<AgentRun>, Vec<AgentRun>)> {
        let conn = db.connect()?;
        let me = end_run(&conn, &o, &rid, "stopped", Some(&why))?;
        let children: Vec<String> = conn
            .prepare("SELECT run_id FROM computer_agent_runs WHERE owner = ?1 AND ended_at IS NULL AND (parent_run_id = ?2 OR run_id LIKE ?2 || ':%')")?
            .query_map(params![o, rid], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        let mut kids = Vec::new();
        for child in children {
            if let Some(k) = end_run(&conn, &o, &child, "stopped", Some(&why))? {
                kids.push(k);
            }
        }
        // A pause on this run has nothing left to hold.
        crate::computer_breaker::set_scope(&conn, &o, &crate::computer_breaker::run_scope(&rid), "closed", None)?;
        // The agent's control lease goes back (the run held it as `run_id`).
        let now_s = chrono::Utc::now().timestamp();
        for r in me.iter().chain(kids.iter()) {
            if let Some(cid) = r.computer_id.as_deref() {
                let holder = crate::computer_control_lease::Holder { kind: crate::computer_control_lease::HolderKind::Agent, id: r.run_id.clone(), label: None, device_id: None };
                crate::computer_control_lease::release(&conn, cid, &holder, now_s)?;
            }
        }
        Ok((me, kids))
    })
    .await;
    let (me, kids) = match ended {
        Ok(Ok(v)) => v,
        other => {
            tracing::error!(?other, run_id, "stop: run row not ended");
            (None, Vec::new())
        }
    };
    for r in std::iter::once(run_id.to_string()).chain(kids.iter().map(|k| k.run_id.clone())) {
        crate::computer_agent_display::end_run(&r);
        revoke_run_grants(state, owner, &r);
    }
    match &me {
        Some(run) => publish_ended(run),
        // A phone run with no row (or one that had ended): still tell the wall.
        None if web_flag || phone_flag => publish(owner, "agent.ended", json!({ "run_id": run_id, "status": "stopped", "stop_reason": reason, "agent": null })),
        None => {}
    }
    kids.iter().for_each(publish_ended);
    let mut stopped: Vec<String> = Vec::new();
    if me.is_some() || web_flag || phone_flag {
        stopped.push(run_id.to_string());
    }
    stopped.extend(kids.iter().map(|k| k.run_id.clone()));
    (me, stopped)
}

/// Revoke what was granted for this run only. Run-scoped credential
/// approvals go with `computer_agent_display::end_run` (via
/// `computer_block::forget_run`); task grants scoped to a run arrive with
/// plan step B3 (`task_grants::revoke_for_run`) and are revoked here.
fn revoke_run_grants(state: &Arc<AppState>, owner: &str, run_id: &str) {
    crate::aci_credentials::RUN_CREDENTIAL_ALLOWS.forget_run(run_id);
    let n = crate::task_grants::revoke_for_run(&state.db, owner, run_id);
    if n > 0 {
        tracing::info!(run_id, revoked = n, "stop: the run's \"For this task\" grants ended");
    }
}

/// The one stop path (plan D4): `/computer-agents/:run_id/stop` and
/// `/aci/stop/:id` both call it. Owner only: another owner's run answers
/// [`StopError::NotFound`]. Stopping an ended run answers its row as is.
/// Writes one `stop` event row and one audit row.
pub async fn stop_run(state: &Arc<AppState>, owner: &str, run_id: &str, reason: Option<&str>, by: &crate::computer_breaker::Actor) -> Result<Stopped, StopError> {
    let target = stoppable(state, owner, run_id).await?;
    let row = match &target {
        Stoppable::Row(r) if !r.is_live() => {
            // Still signal the loops: a server-driven run can outlive its row.
            crate::aci_routes::request_phone_web_stop(run_id);
            crate::phone_runs::request_stop(run_id);
            return Ok(Stopped { run_id: r.run_id.clone(), status: r.status.clone(), agent: Some(r.clone()) });
        }
        Stoppable::Row(r) => Some(r.clone()),
        Stoppable::PhoneOnly => None,
    };
    let reason = reason.map(str::trim).filter(|r| !r.is_empty()).unwrap_or("stopped").chars().take(LINK_MAX).collect::<String>();
    let (ended, _) = halt(state, owner, run_id, &reason, row.as_ref()).await;
    let (db, o, rid, why, actor) = (state.db.clone(), owner.to_string(), run_id.to_string(), reason.clone(), by.clone());
    let written = tokio::task::spawn_blocking(move || -> rusqlite::Result<()> {
        crate::computer_breaker::write_event(&db.connect()?, &o, "stop", &crate::computer_breaker::run_scope(&rid), &actor.kind, actor.device.as_deref(), Some(&why), std::slice::from_ref(&rid), None)?;
        crate::computer_breaker::audit(&o, "computer_agents.stop", format!("actor={} reason={why}", actor.kind), Some(&rid));
        Ok(())
    })
    .await;
    if !matches!(written, Ok(Ok(()))) {
        tracing::error!(?written, run_id, "stop: event row not written");
    }
    Ok(Stopped { run_id: run_id.to_string(), status: "stopped".into(), agent: ended })
}

/// Stop every live run of `owner` (rows and phone runs), bump the stop epoch,
/// write ONE `stop_all` event row and one audit row, send `breaker.changed`.
pub async fn stop_all(state: &Arc<AppState>, owner: &str, reason: Option<&str>, by: &crate::computer_breaker::Actor) -> Result<StoppedAll, StopError> {
    stop_all_started_before(state, owner, reason, by, None).await
}

/// True when a run that started at `started_at` is covered by a stop cut at
/// `cutoff`: no cutoff covers every run, and a start time that can't be read
/// is covered too (a safety stop errs toward stopping).
pub fn started_before(started_at: &str, cutoff: Option<chrono::DateTime<chrono::Utc>>) -> bool {
    match (cutoff, chrono::DateTime::parse_from_rfc3339(started_at)) {
        (None, _) => true,
        (Some(cut), Ok(t)) => t.with_timezone(&chrono::Utc) < cut,
        (Some(_), Err(_)) => true,
    }
}

/// [`stop_all`], limited to the runs started before `cutoff` (plan step B5:
/// a cloud stop epoch this runtime missed while offline, applied at relay
/// connect, never touches a run started after the epoch). Phone runs with no
/// row carry no start time and are stopped either way.
pub async fn stop_all_started_before(
    state: &Arc<AppState>,
    owner: &str,
    reason: Option<&str>,
    by: &crate::computer_breaker::Actor,
    cutoff: Option<chrono::DateTime<chrono::Utc>>,
) -> Result<StoppedAll, StopError> {
    let reason = reason.map(str::trim).filter(|r| !r.is_empty()).unwrap_or("stop_all").chars().take(LINK_MAX).collect::<String>();
    let (db, o) = (state.db.clone(), owner.to_string());
    let live: Vec<AgentRun> = tokio::task::spawn_blocking(move || -> rusqlite::Result<Vec<AgentRun>> {
        let conn = db.connect()?;
        let mut stmt = conn.prepare(&format!("SELECT {COLS} FROM computer_agent_runs WHERE owner = ?1 AND ended_at IS NULL ORDER BY started_at"))?;
        let rows = stmt.query_map(params![o], row)?.collect();
        rows
    })
    .await
    .map_err(|e| StopError::Db(e.to_string()))?
    .map_err(|e| StopError::Db(e.to_string()))?;
    let live: Vec<AgentRun> = live.into_iter().filter(|r| started_before(&r.started_at, cutoff)).collect();

    let mut run_ids = Vec::new();
    for run in &live {
        // A child that already ended with its parent answers nothing here.
        let (_, ids) = halt(state, owner, &run.run_id, &reason, Some(run)).await;
        let fresh: Vec<String> = ids.into_iter().filter(|id| !run_ids.contains(id)).collect();
        run_ids.extend(fresh);
    }
    for (id, run_owner) in crate::phone_runs::active_runs() {
        if run_ids.contains(&id) || !phone_run_owned(state, owner, &id, &run_owner) {
            continue;
        }
        let (_, ids) = halt(state, owner, &id, &reason, None).await;
        run_ids.extend(ids);
    }

    let (db, o, ids, why, actor) = (state.db.clone(), owner.to_string(), run_ids.clone(), reason.clone(), by.clone());
    let epoch = tokio::task::spawn_blocking(move || -> rusqlite::Result<i64> {
        let conn = db.connect()?;
        let epoch = crate::computer_breaker::bump_epoch(&conn, &o)?;
        crate::computer_breaker::write_event(&conn, &o, "stop_all", crate::computer_breaker::OWNER_SCOPE, &actor.kind, actor.device.as_deref(), Some(&why), &ids, Some(epoch))?;
        crate::computer_breaker::audit(&o, "computer_agents.stop_all", format!("actor={} runs={} epoch={epoch} reason={why}", actor.kind, ids.len()), None);
        Ok(epoch)
    })
    .await
    .map_err(|e| StopError::Db(e.to_string()))?
    .map_err(|e| StopError::Db(e.to_string()))?;
    crate::computer_breaker::publish_changed(state, owner).await;
    Ok(StoppedAll { run_ids, epoch })
}

// ---------------------------------------------------------------- routes

pub fn router() -> Router<Arc<AppState>> {
    Router::new()
        .route("/computer-agents", get(list_h))
        .route("/computer-agents/events", get(events_sse_h))
        .route("/computer-agents/stop-all", post(stop_all_h))
        .route("/computer-agents/:run_id/frame", get(frame_h))
        .route("/computer-agents/:run_id/steps", get(steps_h))
        .route("/computer-agents/:run_id/end", post(end_h))
        .route("/computer-agents/:run_id/stop", post(stop_h))
        // GET /computer-agents/breaker, POST .../breaker/pause, .../breaker/resume
        .merge(crate::computer_breaker::routes())
}

/// Mounted at `/ws/computer-agents` behind the auth middleware, like
/// `/ws/computers`.
pub fn ws_router() -> Router<Arc<AppState>> {
    Router::new().route("/events", get(events_ws_h))
}

fn error(status: StatusCode, code: &str, message: &str) -> Response {
    (status, Json(json!({ "error": code, "message": message }))).into_response()
}

fn not_found() -> Response {
    error(StatusCode::NOT_FOUND, "run_not_found", "No agent run with that id on your account.")
}

fn db_error() -> Response {
    error(StatusCode::INTERNAL_SERVER_ERROR, "db_error", "The agent list couldn't be read.")
}

/// `GET /computer-agents?status=active|recent|all&session_id=&bot_id=&computer_id=`
async fn list_h(State(state): State<Arc<AppState>>, Extension(user): Extension<AuthUser>, Query(q): Query<ListQuery>) -> Response {
    sweep_and_publish(&state.db).await;
    let db = state.db.clone();
    let owner = user.user_id.clone();
    let res = tokio::task::spawn_blocking(move || -> rusqlite::Result<(Vec<AgentRun>, Value, Value)> {
        let conn = db.connect()?;
        Ok((list(&conn, &owner, &q)?, counts(&conn, &owner, &q)?, crate::computer_breaker::state_json(&conn, &owner)?))
    })
    .await;
    match res {
        Ok(Ok((agents, counts, breaker))) => Json(json!({ "agents": agents, "breaker": breaker, "counts": counts })).into_response(),
        _ => db_error(),
    }
}

/// The owner's run, or 404 (another owner's run is indistinguishable from none).
async fn owned_run(state: &Arc<AppState>, user: &AuthUser, run_id: &str) -> Result<AgentRun, Response> {
    let (db, owner, run_id) = (state.db.clone(), user.user_id.clone(), run_id.to_string());
    match tokio::task::spawn_blocking(move || get_run(&db.connect()?, &owner, &run_id)).await {
        Ok(Ok(Some(run))) => Ok(run),
        Ok(Ok(None)) => Err(not_found()),
        _ => Err(db_error()),
    }
}

/// The run's computer, checked again for the caller (the same check as
/// `/computers/:id/history`): a run row alone never opens a computer's
/// history to someone who can no longer use the computer.
async fn run_computer(state: &Arc<AppState>, user: &AuthUser, run: &AgentRun, headers: &HeaderMap) -> Result<String, Response> {
    let Some(cid) = run.computer_id.as_deref() else { return Err(error(StatusCode::NOT_FOUND, "no_frame", "This run has no frame yet.")) };
    crate::computer_toolset::resolve_computer(state, user, cid, headers).await.map(|c| c.id).map_err(|_| not_found())
}

#[derive(Debug, Deserialize)]
struct FrameQuery {
    #[serde(default)]
    w: Option<u32>,
}

/// `GET /computer-agents/:run_id/frame?w=`: the run's newest redacted
/// history snapshot as PNG, at most `w` px (64..1280, default 480) on its
/// long side. 404 for another owner's run or a run with no frame.
async fn frame_h(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    Path(run_id): Path<String>,
    Query(q): Query<FrameQuery>,
    headers: HeaderMap,
) -> Response {
    let run = match owned_run(&state, &user, &run_id).await {
        Ok(r) => r,
        Err(r) => return r,
    };
    let computer = match run_computer(&state, &user, &run, &headers).await {
        Ok(c) => c,
        Err(r) => return r,
    };
    let edge = q.w.unwrap_or(480).clamp(64, 1280);
    let (root, preferred) = (state.data_dir.clone(), run.frame_step_id.clone());
    let png = tokio::task::spawn_blocking(move || crate::computer_history::frame_for_run(&root, &computer, &run.run_id, preferred.as_deref(), edge)).await.ok().flatten();
    match png {
        Some(png) => ([("content-type", "image/png"), ("cache-control", "private, no-store")], png).into_response(),
        None => error(StatusCode::NOT_FOUND, "no_frame", "This run has no frame yet."),
    }
}

/// `GET /computer-agents/:run_id/steps`: the run's history steps, oldest
/// first (`computer_history::Step`: id, run_id, at, label, ok, thumbnail,
/// snapshot). A full frame is `/computers/{computer_id}/history/{id}/snapshot`.
async fn steps_h(State(state): State<Arc<AppState>>, Extension(user): Extension<AuthUser>, Path(run_id): Path<String>, headers: HeaderMap) -> Response {
    let run = match owned_run(&state, &user, &run_id).await {
        Ok(r) => r,
        Err(r) => return r,
    };
    if run.computer_id.is_none() {
        return Json(json!({ "run_id": run.run_id, "computer_id": null, "steps": [] })).into_response();
    }
    let computer = match run_computer(&state, &user, &run, &headers).await {
        Ok(c) => c,
        Err(r) => return r,
    };
    let (root, cid, rid) = (state.data_dir.clone(), computer.clone(), run.run_id.clone());
    let steps = tokio::task::spawn_blocking(move || crate::computer_history::steps_for_run(&root, &cid, &rid)).await.unwrap_or_default();
    Json(json!({ "run_id": run.run_id, "computer_id": computer, "steps": steps })).into_response()
}

#[derive(Debug, Default, Deserialize)]
struct EndBody {
    /// done (default) | failed
    #[serde(default)]
    status: Option<String>,
    #[serde(default)]
    reason: Option<String>,
}

/// `POST /computer-agents/:run_id/end`: the driving client marks its run
/// finished (`done`, or `failed`). Ending an ended run answers its row as is.
async fn end_h(State(state): State<Arc<AppState>>, Extension(user): Extension<AuthUser>, Path(run_id): Path<String>, body: Option<Json<EndBody>>) -> Response {
    let body = body.map(|Json(b)| b).unwrap_or_default();
    let status = match body.status.as_deref().unwrap_or("done") {
        s @ ("done" | "failed") => s.to_string(),
        _ => return error(StatusCode::BAD_REQUEST, "invalid_status", "status must be \"done\" or \"failed\"."),
    };
    let run = match owned_run(&state, &user, &run_id).await {
        Ok(r) => r,
        Err(r) => return r,
    };
    if !run.is_live() {
        return Json(json!({ "run_id": run.run_id, "status": run.status, "agent": run })).into_response();
    }
    let (db, owner, rid, reason) = (state.db.clone(), user.user_id.clone(), run.run_id.clone(), body.reason.clone());
    SERVER_DRIVEN.lock().unwrap_or_else(|p| p.into_inner()).remove(&rid);
    match tokio::task::spawn_blocking(move || end_run(&db.connect()?, &owner, &rid, &status, reason.as_deref())).await {
        Ok(Ok(Some(ended))) => {
            publish_ended(&ended);
            Json(json!({ "run_id": ended.run_id, "status": ended.status, "agent": ended })).into_response()
        }
        // Ended between the read and the write: answer the row as it is now.
        Ok(Ok(None)) => match owned_run(&state, &user, &run_id).await {
            Ok(r) => Json(json!({ "run_id": r.run_id, "status": r.status, "agent": r })).into_response(),
            Err(r) => r,
        },
        _ => db_error(),
    }
}

#[derive(Debug, Default, Deserialize)]
struct StopBody {
    #[serde(default)]
    reason: Option<String>,
}

/// `POST /computer-agents/:run_id/stop {reason?}`: owner only;
/// `{run_id, status: "stopped", agent}`. 404 for another owner's run.
async fn stop_h(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    credential: Option<Extension<crate::enterprise_auth::CredentialContext>>,
    headers: HeaderMap,
    Path(run_id): Path<String>,
    body: Option<Json<StopBody>>,
) -> Response {
    let reason = body.and_then(|Json(b)| b.reason);
    let actor = crate::computer_breaker::actor_for(&headers, credential.is_some(), &user);
    match stop_run(&state, &user.user_id, &run_id, reason.as_deref(), &actor).await {
        Ok(s) => Json(json!({ "run_id": s.run_id, "status": s.status, "agent": s.agent })).into_response(),
        Err(StopError::NotFound) => not_found(),
        Err(StopError::Db(_)) => db_error(),
    }
}

#[derive(Debug, Default, Deserialize)]
struct StopAllBody {
    #[serde(default)]
    reason: Option<String>,
    /// hotkey | driver | person (default by caller): who pressed Stop all.
    /// `cloud`: cloud-api forwarding the owner's Stop all from another
    /// runtime or a phone (plan step B5); never sent back up.
    #[serde(default)]
    source: Option<String>,
    /// With `source: cloud`: the owner's cloud stop epoch. Applied once.
    #[serde(default)]
    epoch: Option<i64>,
    /// With `source: cloud`, at relay connect: the epoch's time. Only runs
    /// started before it are stopped.
    #[serde(default)]
    before: Option<String>,
}

/// `POST /computer-agents/stop-all {reason, source?, epoch?, before?}`:
/// `{stopped, run_ids, epoch}`. Instant, no confirm (pick P5). Any of the
/// owner's sessions or agents may call it: stopping never acts.
///
/// Cross-runtime (plan step B5, D6): a Stop all pressed here by a person, the
/// hotkey or the driver is then sent up to cloud-api
/// ([`crate::computer_breaker::notify_cloud`]), which stops the owner's other
/// runtimes. A stop cloud forwards here (`source: "cloud"`) is never sent
/// back up, so a stop cannot loop. Its `epoch` is applied once
/// ([`crate::computer_breaker::claim_cloud_epoch`]): an epoch already applied
/// answers `{stopped: 0, applied: false}`; with `before` (the replay at relay
/// connect) only the runs started before it stop.
async fn stop_all_h(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    credential: Option<Extension<crate::enterprise_auth::CredentialContext>>,
    headers: HeaderMap,
    body: Option<Json<StopAllBody>>,
) -> Response {
    let body = body.map(|Json(b)| b).unwrap_or_default();
    let mut actor = crate::computer_breaker::actor_for(&headers, credential.is_some(), &user);
    if let Some(src) = body.source.as_deref().filter(|s| matches!(*s, "hotkey" | "driver" | "cloud")) {
        actor.kind = src.to_string();
    }
    let from_cloud = actor.kind == "cloud";
    let mut cutoff = None;
    if from_cloud {
        if let Some(epoch) = body.epoch.filter(|e| *e > 0) {
            let (db, owner) = (state.db.clone(), user.user_id.clone());
            let claimed = tokio::task::spawn_blocking(move || -> rusqlite::Result<(bool, i64)> {
                let conn = db.connect()?;
                let fresh = crate::computer_breaker::claim_cloud_epoch(&conn, &owner, epoch)?;
                let local: i64 = conn
                    .query_row("SELECT epoch FROM computer_breaker WHERE owner = ?1 AND scope = 'owner'", params![owner], |r| r.get(0))
                    .optional()?
                    .unwrap_or(0);
                Ok((fresh, local))
            })
            .await;
            match claimed {
                Ok(Ok((true, _))) => {}
                Ok(Ok((false, local))) => return Json(json!({ "stopped": 0, "run_ids": [], "epoch": local, "cloud_epoch": epoch, "applied": false })).into_response(),
                _ => return db_error(),
            }
        }
        cutoff = body.before.as_deref().and_then(|b| chrono::DateTime::parse_from_rfc3339(b).ok()).map(|t| t.with_timezone(&chrono::Utc));
    }
    match stop_all_started_before(&state, &user.user_id, body.reason.as_deref(), &actor, cutoff).await {
        Ok(all) => {
            if !from_cloud && crate::computer_breaker::notifies_cloud(&actor.kind) {
                let reason = body.reason.as_deref().map(str::trim).filter(|r| !r.is_empty()).unwrap_or("stop_all").chars().take(LINK_MAX).collect::<String>();
                crate::computer_breaker::notify_cloud(&state, &user.user_id, &reason, &actor.kind);
            }
            Json(json!({ "stopped": all.run_ids.len(), "run_ids": all.run_ids, "epoch": all.epoch, "cloud_epoch": body.epoch.filter(|_| from_cloud), "applied": true })).into_response()
        }
        Err(_) => db_error(),
    }
}

/// The caller's own events, as `(type, json text)`.
fn owner_events(owner: String) -> impl futures::Stream<Item = (String, String)> {
    let rx = AGENT_EVENTS.subscribe();
    futures::stream::unfold((rx, owner), |(mut rx, owner)| async move {
        loop {
            match rx.recv().await {
                Ok((who, event)) if who == owner => {
                    let kind = event.get("type").and_then(Value::as_str).unwrap_or("agent.event").to_string();
                    return Some(((kind, event.to_string()), (rx, owner)));
                }
                Ok(_) | Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                Err(tokio::sync::broadcast::error::RecvError::Closed) => return None,
            }
        }
    })
}

/// `GET /computer-agents/events`: SSE of the caller's agent events. The SSE
/// `event:` name is the event's `type`; `data:` is the whole `{type, ts, data}`.
async fn events_sse_h(Extension(user): Extension<AuthUser>) -> Response {
    use axum::response::sse::{Event, KeepAlive, Sse};
    use futures::StreamExt;
    let stream = owner_events(user.user_id.clone()).map(|(kind, text)| Ok::<_, std::convert::Infallible>(Event::default().event(kind).data(text)));
    Sse::new(stream).keep_alive(KeepAlive::default()).into_response()
}

#[derive(Debug, Deserialize)]
struct WsQuery {
    token: String,
}

/// `/ws/computer-agents/events?token=`: the same events on a websocket, one
/// JSON text frame each, with a `{type:"ping"}` every 25 s. The token is a
/// purpose-`agents` ws token (`POST /computer-agents/ws-token`) for the
/// signed-in caller.
async fn events_ws_h(ws: WebSocketUpgrade, State(state): State<Arc<AppState>>, Extension(user): Extension<AuthUser>, Query(q): Query<WsQuery>) -> Response {
    if let Err(r) = crate::computer_ws::verify_agents_ws_token(&state, &user, &q.token) {
        return r;
    }
    let owner = user.user_id.clone();
    ws.on_upgrade(move |socket| events_socket(socket, owner))
}

async fn events_socket(socket: WebSocket, owner: String) {
    use futures::{SinkExt, StreamExt};
    let (mut tx, mut rx) = socket.split();
    let events = owner_events(owner);
    futures::pin_mut!(events);
    let mut ping = tokio::time::interval(Duration::from_secs(25));
    loop {
        tokio::select! {
            ev = events.next() => {
                let Some((_, text)) = ev else { break };
                if tx.send(Message::Text(text)).await.is_err() {
                    break;
                }
            }
            _ = ping.tick() => {
                if tx.send(Message::Text(json!({ "type": "ping" }).to_string())).await.is_err() {
                    break;
                }
            }
            incoming = rx.next() => {
                if matches!(incoming, Some(Ok(Message::Close(_))) | None | Some(Err(_))) {
                    break;
                }
            }
        }
    }
}

// ---------------------------------------------------------------- tests

#[cfg(test)]
mod computer_agents_tests {
    use super::*;

    fn user(id: &str) -> AuthUser {
        AuthUser { user_id: id.into(), email: None, name: None, avatar_url: None, tenant_id: None, organization_id: None, organization_role: None, organization_slug: None }
    }

    async fn setup(tag: &str) -> Arc<AppState> {
        let dir = std::env::temp_dir().join(format!("allternit-cagents-{tag}-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let st = crate::test_helpers::app_state(&dir).await;
        st.db
            .connect()
            .unwrap()
            .execute(
                "INSERT INTO computers (id, kind, provider, status, owner_type, owner_id, name, os, native_id, billing_source)
                 VALUES ('computer-1', 'cloud_desktop', 'incus', 'running', 'user', 'user-a', 'Builder Box', 'ubuntu-24.04', 'sandbox-1', 'credits')",
                [],
            )
            .unwrap();
        st
    }

    fn browser_target() -> Target {
        Target::Browser { base: "http://127.0.0.1:1".into(), session_id: "s".into(), public_only: true }
    }

    fn req(member: &str, run: &str, step: &str) -> ToolsetRequest {
        serde_json::from_value(json!({ "toolset": "browser", "member": member, "run_id": run, "step": step, "agent_name": "Ada", "input": { "url": "https://reminders.example.com/list" } })).unwrap()
    }

    async fn step(st: &Arc<AppState>, who: &str, member: &str, run: &str, text: &str, frame: Option<&str>) {
        let u = user(who);
        let computer = crate::computer_routes::fetch_computer(st, &user("user-a"), "computer-1").await.unwrap().unwrap();
        let r = req(member, run, text);
        let actor = ActionActor::from_request(&r, &[]);
        on_step(st, &u, &computer, &browser_target(), &r, &actor, Some((10, 20)), Some((1280, 800)), true, frame.map(str::to_string)).await;
    }

    async fn list_json(st: &Arc<AppState>, who: &str, q: ListQuery) -> Value {
        let res = list_h(State(st.clone()), Extension(user(who)), Query(q)).await;
        assert_eq!(res.status(), StatusCode::OK);
        let bytes = axum::body::to_bytes(res.into_body(), usize::MAX).await.unwrap();
        serde_json::from_slice(&bytes).unwrap()
    }

    /// Three toolset steps of one run make one row that follows them: the
    /// count, the latest step words, the newest frame, and one
    /// `agent.upserted` (first step) plus an `agent.step` per step.
    #[tokio::test]
    async fn computer_agents_row_follows_three_toolset_calls() {
        let st = setup("three").await;
        let mut events = AGENT_EVENTS.subscribe();
        step(&st, "user-a", "navigate", "run-1", "Opening Reminders", Some("frame-1")).await;
        step(&st, "user-a", "left_click", "run-1", "Selecting the list", None).await;
        step(&st, "user-a", "left_click", "run-1", "Deleting a reminder", Some("frame-3")).await;

        let run = get_run(&st.db.connect().unwrap(), "user-a", "run-1").unwrap().expect("row");
        assert_eq!(run.step_count, 3);
        assert_eq!(run.status, "working");
        assert_eq!(run.step.as_deref(), Some("Deleting a reminder"));
        assert_eq!(run.frame_step_id.as_deref(), Some("frame-3"));
        assert_eq!(run.computer_id.as_deref(), Some("computer-1"));
        assert_eq!(run.computer_name.as_deref(), Some("Builder Box"));
        assert_eq!(run.target, "browser");
        assert_eq!(run.app.as_deref(), Some("reminders.example.com"));
        assert_eq!(run.agent_name.as_deref(), Some("Ada"));

        let mut kinds = Vec::new();
        while let Ok((owner, ev)) = events.try_recv() {
            if owner == "user-a" && (ev["data"]["run_id"] == "run-1" || ev["data"]["agent"]["run_id"] == "run-1") {
                kinds.push(ev["type"].as_str().unwrap().to_string());
            }
        }
        assert_eq!(kinds, vec!["agent.upserted", "agent.step", "agent.step", "agent.step"]);
    }

    /// The list is owner-scoped: a second owner sees no rows and no counts,
    /// and its own call naming the first owner's run id changes nothing.
    #[tokio::test]
    async fn computer_agents_list_is_owner_scoped() {
        let st = setup("scoped").await;
        step(&st, "user-a", "navigate", "run-a", "Opening", None).await;

        let mine = list_json(&st, "user-a", ListQuery::default()).await;
        assert_eq!(mine["agents"].as_array().unwrap().len(), 1);
        assert_eq!(mine["agents"][0]["run_id"], "run-a");
        assert!(mine["agents"][0].get("owner").is_none(), "owner is never sent");
        assert_eq!(mine["counts"]["active"], 1);
        assert_eq!(mine["breaker"]["state"], "closed");

        let theirs = list_json(&st, "user-b", ListQuery { status: Scope::All, ..Default::default() }).await;
        assert!(theirs["agents"].as_array().unwrap().is_empty());
        assert_eq!(theirs["counts"]["active"], 0);

        // user-b drives a step under user-a's run id: user-a's row is untouched.
        step(&st, "user-b", "left_click", "run-a", "Hijack", None).await;
        let run = get_run(&st.db.connect().unwrap(), "user-a", "run-a").unwrap().unwrap();
        assert_eq!(run.step_count, 1);
        assert_eq!(run.step.as_deref(), Some("Opening"));
        assert!(get_run(&st.db.connect().unwrap(), "user-b", "run-a").unwrap().is_none());
    }

    /// The frame route answers the owner's newest redacted snapshot and 404s
    /// for another owner, even one who names the run id.
    #[tokio::test]
    async fn computer_agents_frame_404s_for_another_owner() {
        let st = setup("frame").await;
        let mut png = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageRgba8(image::RgbaImage::new(40, 30)).write_to(&mut png, image::ImageFormat::Png).unwrap();
        let saved = crate::computer_history::save(
            &st.data_dir,
            "computer-1",
            crate::computer_history::Step { id: uuid::Uuid::new_v4().to_string(), run_id: "run-f".into(), at: chrono::Utc::now().to_rfc3339(), label: "left click".into(), ok: true, thumbnail: None, snapshot: false, event: None, actor: None },
            Some(png.into_inner()),
        )
        .unwrap();
        assert!(saved.is_some());
        step(&st, "user-a", "left_click", "run-f", "Clicking", saved.as_deref()).await;

        let call = |who: &str| frame_h(State(st.clone()), Extension(user(who)), Path("run-f".into()), Query(FrameQuery { w: Some(200) }), HeaderMap::new());
        let mine = call("user-a").await;
        assert_eq!(mine.status(), StatusCode::OK);
        assert_eq!(mine.headers()["content-type"], "image/png");
        assert_eq!(call("user-b").await.status(), StatusCode::NOT_FOUND);

        let steps = steps_h(State(st.clone()), Extension(user("user-b")), Path("run-f".into()), HeaderMap::new()).await;
        assert_eq!(steps.status(), StatusCode::NOT_FOUND);
    }

    /// A quiet run ends as `done` (idle) after the lease TTL, a server-driven
    /// run does not, and a quiet run's next call brings it back.
    #[tokio::test]
    async fn computer_agents_idle_runs_end_and_come_back() {
        let st = setup("idle").await;
        step(&st, "user-a", "navigate", "run-q", "Opening", None).await;
        step(&st, "user-a", "navigate", "run-s", "Opening", None).await;
        let conn = st.db.connect().unwrap();
        conn.execute("UPDATE computer_agent_runs SET updated_at = ?1", params![ago(IDLE_TTL_SECS + 5)]).unwrap();
        conn.execute("UPDATE computer_agent_runs SET driver = 'server' WHERE run_id = 'run-s'", []).unwrap();
        let ended = sweep_idle(&conn).unwrap();
        assert_eq!(ended.iter().map(|r| r.run_id.as_str()).collect::<Vec<_>>(), vec!["run-q"]);
        let q = get_run(&conn, "user-a", "run-q").unwrap().unwrap();
        assert_eq!((q.status.as_str(), q.stop_reason.as_deref()), ("done", Some(IDLE_REASON)));

        step(&st, "user-a", "left_click", "run-q", "Back", None).await;
        let q = get_run(&conn, "user-a", "run-q").unwrap().unwrap();
        assert_eq!((q.status.as_str(), q.ended_at.is_none(), q.step_count), ("working", true, 2));

        // A run its client ended stays ended.
        end_run(&conn, "user-a", "run-q", "done", Some("finished")).unwrap();
        step(&st, "user-a", "left_click", "run-q", "Late", None).await;
        assert_eq!(get_run(&conn, "user-a", "run-q").unwrap().unwrap().step_count, 2);
    }

    /// Plan step B4: a subtask child row has `parent_run_id`; a server-driven
    /// row (an ACU run, a subtask child) survives the idle sweep that ends a
    /// quiet client run; after a restart (nothing alive in memory) both end
    /// `failed` / `api_restart`; an ACU run that calls again comes back as
    /// client-driven; a stop of the parent stops a live child.
    #[tokio::test]
    async fn computer_subtask_events_server_rows_survive_sweep_and_end_on_restart() {
        let st = setup("subrestart").await;
        let sub = |id: &str, parent: &str| NewSubtask {
            run_id: id.into(),
            parent_run_id: parent.into(),
            owner: "user-a".into(),
            computer_id: Some("computer-1".into()),
            target: "this_device".into(),
            goal: "Fill the form".into(),
            ..Default::default()
        };
        let child = subtask_started(&st.db, sub("par-1:s1", "par-1")).await;
        on_run_started(&st.db, NewRun { run_id: "acu-restart-1".into(), owner: "user-a".into(), target: "browser".into(), ..Default::default() }).await;
        step(&st, "user-a", "navigate", "client-1", "Opening", None).await;
        let conn = st.db.connect().unwrap();
        let row = get_run(&conn, "user-a", "par-1:s1").unwrap().expect("child row");
        assert_eq!((row.parent_run_id.as_deref(), row.status.as_str(), row.step.as_deref()), (Some("par-1"), "working", Some("Fill the form")));

        conn.execute("UPDATE computer_agent_runs SET updated_at = ?1", params![ago(IDLE_TTL_SECS + 5)]).unwrap();
        let swept = sweep_idle(&conn).unwrap();
        assert_eq!(swept.iter().map(|r| r.run_id.as_str()).collect::<Vec<_>>(), vec!["client-1"]);
        assert!(get_run(&conn, "user-a", "par-1:s1").unwrap().unwrap().is_live());
        assert!(get_run(&conn, "user-a", "acu-restart-1").unwrap().unwrap().is_live());

        // A simulated restart: no task of the new process is alive.
        let mut ended: Vec<String> = end_orphaned_after_restart(&conn, &HashSet::new()).unwrap().into_iter().map(|r| r.run_id).collect();
        ended.sort();
        assert_eq!(ended, vec!["acu-restart-1".to_string(), "par-1:s1".to_string()]);
        for id in ["acu-restart-1", "par-1:s1"] {
            let r = get_run(&conn, "user-a", id).unwrap().unwrap();
            assert_eq!((r.status.as_str(), r.stop_reason.as_deref()), ("failed", Some(RESTART_REASON)), "{id}");
        }
        // The ACU process still runs it: its next call brings the row back,
        // now swept like any client run.
        step(&st, "user-a", "navigate", "acu-restart-1", "Still going", None).await;
        assert!(get_run(&conn, "user-a", "acu-restart-1").unwrap().unwrap().is_live());
        let driver: String = conn.query_row("SELECT driver FROM computer_agent_runs WHERE run_id = 'acu-restart-1'", [], |r| r.get(0)).unwrap();
        assert_eq!(driver, DRIVER_CLIENT);
        drop(child);

        // A stop of the parent stops its live child.
        let kid = subtask_started(&st.db, sub("par-2:s1", "par-2")).await;
        step(&st, "user-a", "navigate", "par-2", "Fanning out", None).await;
        let out = stop_run(&st, "user-a", "par-2", None, &crate::computer_breaker::Actor::new("person")).await.unwrap();
        assert_eq!(out.status, "stopped");
        assert_eq!(get_run(&conn, "user-a", "par-2:s1").unwrap().unwrap().status, "stopped");
        kid.finished(Ok(&json!({ "status": "stopped", "actions": 0 }))).await;
        assert_eq!(get_run(&conn, "user-a", "par-2:s1").unwrap().unwrap().status, "stopped");
    }

    // ------------------------------------------------ plan step B5: cloud stop epochs

    /// A live run row of `owner` that started at `started_at`.
    fn live_at(st: &Arc<AppState>, owner: &str, run_id: &str, started_at: &str) {
        let mut conn = st.db.connect().unwrap();
        let rec = StepRecord { run_id: run_id.into(), owner: owner.into(), target: "cloud".into(), ..Default::default() };
        record_step(&mut conn, &rec).unwrap();
        conn.execute("UPDATE computer_agent_runs SET started_at = ?1 WHERE run_id = ?2", params![started_at, run_id]).unwrap();
    }

    async fn stop_all_json(st: &Arc<AppState>, owner: &str, body: Value) -> Value {
        let body: StopAllBody = serde_json::from_value(body).unwrap();
        let res = stop_all_h(State(st.clone()), Extension(user(owner)), None, HeaderMap::new(), Some(Json(body))).await;
        assert_eq!(res.status(), StatusCode::OK);
        serde_json::from_slice(&axum::body::to_bytes(res.into_body(), usize::MAX).await.unwrap()).unwrap()
    }

    /// The replay at relay connect: a cloud epoch this runtime missed stops
    /// the runs started before the epoch's time, never one started after it,
    /// and the same epoch is applied once (a second delivery is a no-op).
    #[tokio::test]
    async fn computer_agents_cloud_epoch_spares_runs_started_after() {
        let st = setup("cloud-epoch").await;
        live_at(&st, "own-c", "before-epoch", "2026-12-04T10:00:00.000Z");
        live_at(&st, "own-c", "after-epoch", "2026-12-04T10:05:00.000Z");
        live_at(&st, "someone-else", "theirs", "2026-12-04T09:00:00.000Z");

        let out = stop_all_json(&st, "own-c", json!({ "source": "cloud", "epoch": 4, "before": "2026-12-04T10:01:00.000Z", "reason": "Stop all" })).await;
        assert_eq!(out["run_ids"], json!(["before-epoch"]));
        assert_eq!(out["applied"], true);
        let conn = st.db.connect().unwrap();
        assert_eq!(get_run(&conn, "own-c", "before-epoch").unwrap().unwrap().status, "stopped");
        assert_eq!(get_run(&conn, "own-c", "after-epoch").unwrap().unwrap().status, "working");
        assert_eq!(get_run(&conn, "someone-else", "theirs").unwrap().unwrap().status, "working");

        // Delivered again (live forward and replay both arrived): nothing more stops.
        let again = stop_all_json(&st, "own-c", json!({ "source": "cloud", "epoch": 4 })).await;
        assert_eq!((again["applied"].as_bool(), again["stopped"].as_u64()), (Some(false), Some(0)));
        assert_eq!(get_run(&conn, "own-c", "after-epoch").unwrap().unwrap().status, "working");
        // An older epoch is not applied either; a newer one with no `before` stops everything left.
        assert_eq!(stop_all_json(&st, "own-c", json!({ "source": "cloud", "epoch": 3 })).await["applied"], false);
        let newer = stop_all_json(&st, "own-c", json!({ "source": "cloud", "epoch": 5 })).await;
        assert_eq!(newer["run_ids"], json!(["after-epoch"]));
        // The cloud row never shows as an open breaker.
        let b = crate::computer_breaker::state_json(&conn, "own-c").unwrap();
        assert_eq!((b["state"].as_str(), b["scopes"].as_array().map(Vec::len)), (Some("closed"), Some(0)));
    }

    /// A stop that came from cloud is never sent back up (no loop); a person's,
    /// the hotkey's and the driver's are. The request is signed as the paired
    /// owner only, with this runtime's id, and cloud can verify it.
    #[test]
    fn computer_agents_cloud_notify_is_signed_and_never_loops() {
        use crate::computer_breaker::{cloud_notify_request, notifies_cloud, CLOUD_STOP_ALL_PATH};
        assert!(notifies_cloud("person") && notifies_cloud("hotkey") && notifies_cloud("driver"));
        assert!(!notifies_cloud("cloud") && !notifies_cloud("agent"));

        struct Paired(Option<&'static str>);
        impl crate::relay_auth::RelaySecret for Paired {
            fn device_token(&self) -> Option<String> { Some("tok-b5".into()) }
            fn paired_owner(&self) -> Option<String> { Some("user-a".into()) }
            fn runtime_id(&self) -> Option<String> { self.0.map(str::to_string) }
        }
        assert!(cloud_notify_request(&Paired(None), "user-a", "Stop all", "hotkey").is_none(), "no runtime id: cloud can't find the key");
        assert!(cloud_notify_request(&Paired(Some("rt-1")), "user-b", "Stop all", "hotkey").is_none(), "another account is not this runtime's to speak for");
        let (path, headers, body) = cloud_notify_request(&Paired(Some("rt-1")), "user-a", "Stop all", "hotkey").unwrap();
        assert_eq!(path, CLOUD_STOP_ALL_PATH);
        let sent: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!((sent["source"].as_str(), sent["reason"].as_str()), (Some("hotkey"), Some("Stop all")));
        let mut h = HeaderMap::new();
        for (k, v) in &headers {
            h.insert(axum::http::HeaderName::from_bytes(k.as_bytes()).unwrap(), v.parse().unwrap());
        }
        assert_eq!(h.get(crate::relay_auth::RUNTIME_ID_HEADER).unwrap(), "rt-1");
        let secret = crate::relay_auth::StaticRelaySecret { token: "tok-b5".into(), owner: "user-a".into() };
        assert_eq!(crate::relay_auth::verify_relay(&secret, &h, "POST", CLOUD_STOP_ALL_PATH, &body, crate::relay_auth::unix_now()).unwrap(), "user-a");
    }
}
