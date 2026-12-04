//! The circuit breaker for computer-use agents (Agents wall, plan D5).
//!
//! One breaker, checked before anything acts:
//! * `computer_toolset::execute` (right after the computer is resolved) and
//!   `computer_toolset::execute_step` (every subtask step) call [`gate`];
//! * `aci_routes::start_run` calls [`gate`] for the owner (and the named
//!   computer), and [`check_run_start`] for the run-start limit that used to
//!   be `aci_safety::CircuitBreaker` (30 starts a minute, 300 an hour; the
//!   `ALLTERNIT_ACI_*` env names still override it).
//!
//! State is stored (`computer_breaker`, `computer_breaker_events`, V318), and
//! every check reads it, so an API restart cannot silently resume a paused
//! agent. The counting windows below are memory only: a restart forgets a
//! half-full window, never a pause.
//!
//! Scopes: `owner` (every run of the owner), `computer:<id>` (the runs on one
//! computer: Desktop / the driver report person input there), `run:<id>` (one
//! run). A scope is `closed`, `paused` (a person or a device paused it) or
//! `tripped` (the breaker paused it). Both open states refuse calls with
//! `breaker_paused`. A trip pauses, it never stops (pick P12): Resume or Stop.
//!
//! Trips (pick P6 defaults, owner settings key `breaker` in the `default`
//! scope of `computer_safety_settings`):
//! * `max_failures` (5) failed actions of ONE run inside
//!   `failure_window_secs` (30) pause that run only;
//! * more than `max_actions_per_minute` (60) actions in a minute across all
//!   of the owner's runs pause every run (scope `owner`).
//!
//! A pause also releases each paused run's control lease
//! (`computer_v2::release_for_person`), and `computer_v2::take_back_after_person`
//! refuses while the breaker is open, so the person keeps the screen until
//! Resume. Resume needs a person's session (the `kernel_decide` gate).
//!
//! Every pause, resume and trip writes a `computer_breaker_events` row and an
//! audit row, and sends `breaker.changed {breaker}` on the owner-wide agents
//! stream (`computer_agents`).

use std::{
    collections::{HashMap, VecDeque},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use axum::{
    extract::{Extension, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use once_cell::sync::Lazy;
use rusqlite::{params, params_from_iter, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::auth::AuthUser;
use crate::computer_safety::BreakerSettings;
use crate::AppState;

pub const DEFAULT_MAX_FAILURES: u32 = 5;
pub const DEFAULT_FAILURE_WINDOW_SECS: u32 = 30;
pub const DEFAULT_MAX_ACTIONS_PER_MINUTE: u32 = 60;
/// ⌃⌥⌘. on macOS (Desktop registers Ctrl+Alt+Shift+. elsewhere).
pub const DEFAULT_HOTKEY: &str = "Control+Alt+Command+.";

pub const OWNER_SCOPE: &str = "owner";

/// The tool error code of a call on a stopped run.
pub const RUN_STOPPED: &str = "run_stopped";
/// The tool error code of a call while the breaker is open.
pub const BREAKER_PAUSED: &str = "breaker_paused";

const REASON_MAX: usize = 200;

pub fn computer_scope(computer_id: &str) -> String {
    format!("computer:{computer_id}")
}

pub fn run_scope(run_id: &str) -> String {
    format!("run:{run_id}")
}

/// The fan-out parent of a child run id (`<parent>:s1`, `<parent>:r2`,
/// `computer_parallel`): stopping or pausing the parent covers its children.
pub fn parent_of(run_id: &str) -> Option<&str> {
    let (parent, tail) = run_id.rsplit_once(':')?;
    let mut chars = tail.chars();
    let kind_ok = matches!(chars.next(), Some('s' | 'r'));
    let digits = chars.as_str();
    (kind_ok && !digits.is_empty() && digits.chars().all(|c| c.is_ascii_digit()) && !parent.is_empty()).then_some(parent)
}

fn clip(v: Option<&str>) -> Option<String> {
    let t = v?.trim();
    (!t.is_empty()).then(|| t.chars().take(REASON_MAX).collect())
}

// ---------------------------------------------------------------- limits

/// The owner's effective breaker settings (defaults filled in).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Limits {
    pub max_failures: u32,
    pub failure_window_secs: u32,
    pub max_actions_per_minute: u32,
    pub pause_on_person_input: bool,
    pub hotkey: String,
    /// The `/aci/run` start limit (env only, see [`StartLimiter`]).
    pub run_starts_per_minute: u32,
    pub run_starts_per_hour: u32,
}

impl Limits {
    pub fn from_settings(s: Option<&BreakerSettings>) -> Limits {
        let s = s.cloned().unwrap_or_default();
        Limits {
            max_failures: s.max_failures.unwrap_or(DEFAULT_MAX_FAILURES).max(1),
            failure_window_secs: s.failure_window_secs.unwrap_or(DEFAULT_FAILURE_WINDOW_SECS).max(1),
            max_actions_per_minute: s.max_actions_per_minute.unwrap_or(DEFAULT_MAX_ACTIONS_PER_MINUTE).max(1),
            pause_on_person_input: s.pause_on_person_input.unwrap_or(true),
            hotkey: s.hotkey.filter(|h| !h.trim().is_empty()).unwrap_or_else(|| DEFAULT_HOTKEY.to_string()),
            run_starts_per_minute: START_LIMITER.max_per_minute,
            run_starts_per_hour: START_LIMITER.max_per_hour,
        }
    }
}

/// The owner's limits. A store error answers the defaults.
pub fn read_limits(conn: &Connection, owner: &str) -> Limits {
    let settings = crate::computer_safety::read_breaker_settings(conn, owner).unwrap_or_else(|e| {
        tracing::error!(error = %e, "breaker settings unreadable; defaults apply");
        None
    });
    Limits::from_settings(settings.as_ref())
}

// ---------------------------------------------------------------- the gate

/// Why a call may not act.
#[derive(Debug, Clone, PartialEq)]
pub enum Block {
    /// The run (or its fan-out parent) was stopped.
    RunStopped { run_id: String },
    /// A scope covering the call is paused or tripped.
    Paused { scope: String, state: String, reason: Option<String> },
}

impl Block {
    pub fn code(&self) -> &'static str {
        match self {
            Block::RunStopped { .. } => RUN_STOPPED,
            Block::Paused { .. } => BREAKER_PAUSED,
        }
    }

    /// The tool error text: both say stop, do not retry.
    pub fn message(&self) -> String {
        match self {
            Block::RunStopped { .. } => {
                "This run was stopped. Stop now and do not retry: no further actions of this run will run. Start a new run only if the person asks for one.".to_string()
            }
            Block::Paused { reason, .. } => {
                let why = reason.as_deref().map(|r| format!(" ({r})")).unwrap_or_default();
                format!("Computer use is paused{why}. Stop now and do not retry: the person resumes or stops it from Allternit.")
            }
        }
    }
}

/// The open (paused or tripped) scope that covers this call, or a stopped
/// run. `None`: the call may act.
pub fn check(conn: &Connection, owner: &str, run_id: Option<&str>, computer_id: Option<&str>) -> rusqlite::Result<Option<Block>> {
    let runs: Vec<&str> = run_id.filter(|r| !r.is_empty()).map(|r| [Some(r), parent_of(r)].into_iter().flatten().collect()).unwrap_or_default();
    for r in &runs {
        let status: Option<String> = conn
            .query_row("SELECT status FROM computer_agent_runs WHERE run_id = ?1 AND owner = ?2 AND ended_at IS NOT NULL", params![r, owner], |row| row.get(0))
            .optional()?;
        if status.as_deref() == Some("stopped") {
            return Ok(Some(Block::RunStopped { run_id: r.to_string() }));
        }
    }
    let mut scopes = vec![OWNER_SCOPE.to_string()];
    scopes.extend(computer_id.filter(|c| !c.is_empty()).map(computer_scope));
    scopes.extend(runs.iter().map(|r| run_scope(r)));
    let marks = (0..scopes.len()).map(|i| format!("?{}", i + 2)).collect::<Vec<_>>().join(", ");
    let sql = format!(
        "SELECT scope, state, reason FROM computer_breaker WHERE owner = ?1 AND state != 'closed' AND scope IN ({marks})
         ORDER BY (scope = 'owner') DESC, since LIMIT 1"
    );
    let args: Vec<String> = std::iter::once(owner.to_string()).chain(scopes).collect();
    conn.query_row(&sql, params_from_iter(args.iter()), |r| Ok(Block::Paused { scope: r.get(0)?, state: r.get(1)?, reason: r.get(2)? })).optional()
}

/// [`check`] off the async runtime. A store error lets the call through and
/// is logged loudly (the audit row still gates the action).
pub async fn gate(state: &Arc<AppState>, owner: &str, run_id: Option<&str>, computer_id: Option<&str>) -> Option<Block> {
    let (db, owner, run, cid) = (state.db.clone(), owner.to_string(), run_id.map(str::to_string), computer_id.map(str::to_string));
    match tokio::task::spawn_blocking(move || check(&db.connect()?, &owner, run.as_deref(), cid.as_deref())).await {
        Ok(Ok(block)) => block,
        other => {
            tracing::error!(?other, "breaker state unreadable; the call goes on");
            None
        }
    }
}

/// `computer_v2::take_back_after_person`: true while the breaker holds the
/// computer for the person (any open scope covering the agent `run_id` on
/// `computer_id`, whoever owns them).
pub fn holds_computer(conn: &Connection, computer_id: &str, run_id: &str) -> rusqlite::Result<bool> {
    let owners: Vec<String> = conn
        .prepare(
            "SELECT owner FROM computer_agent_runs WHERE run_id = ?1
             UNION SELECT owner_id FROM computers WHERE id = ?2 AND owner_type = 'user'
             UNION SELECT a.user_id FROM computers c JOIN agents a ON a.id = c.owner_id WHERE c.id = ?2 AND c.owner_type = 'bot'",
        )?
        .query_map(params![run_id, computer_id], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    for owner in owners {
        if matches!(check(conn, &owner, Some(run_id), Some(computer_id))?, Some(Block::Paused { .. })) {
            return Ok(true);
        }
    }
    Ok(false)
}

// ---------------------------------------------------------------- stored state

pub fn now() -> String {
    crate::computer_agents::now()
}

/// Set one scope's state. Returns true when it changed.
pub fn set_scope(conn: &Connection, owner: &str, scope: &str, state: &str, reason: Option<&str>) -> rusqlite::Result<bool> {
    let prior: Option<String> = conn.query_row("SELECT state FROM computer_breaker WHERE owner = ?1 AND scope = ?2", params![owner, scope], |r| r.get(0)).optional()?;
    if prior.as_deref() == Some(state) || (prior.is_none() && state == "closed") {
        return Ok(false);
    }
    let at = now();
    conn.execute(
        "INSERT INTO computer_breaker (owner, scope, state, reason, since, epoch, updated_at) VALUES (?1, ?2, ?3, ?4, ?5, 0, ?5)
         ON CONFLICT(owner, scope) DO UPDATE SET state = excluded.state, reason = excluded.reason, since = excluded.since, updated_at = excluded.updated_at",
        params![owner, scope, state, clip(reason), at],
    )?;
    Ok(true)
}

/// Bump the owner's stop epoch (stop-all). Returns the new epoch.
pub fn bump_epoch(conn: &Connection, owner: &str) -> rusqlite::Result<i64> {
    let at = now();
    conn.execute(
        "INSERT INTO computer_breaker (owner, scope, state, since, epoch, updated_at) VALUES (?1, 'owner', 'closed', ?2, 1, ?2)
         ON CONFLICT(owner, scope) DO UPDATE SET epoch = computer_breaker.epoch + 1, updated_at = excluded.updated_at",
        params![owner, at],
    )?;
    conn.query_row("SELECT epoch FROM computer_breaker WHERE owner = ?1 AND scope = 'owner'", params![owner], |r| r.get(0))
}

/// One `computer_breaker_events` row. Returns its id.
#[allow(clippy::too_many_arguments)]
pub fn write_event(conn: &Connection, owner: &str, kind: &str, scope: &str, actor_kind: &str, device: Option<&str>, reason: Option<&str>, run_ids: &[String], epoch: Option<i64>) -> rusqlite::Result<String> {
    let id = uuid::Uuid::new_v4().to_string();
    conn.execute(
        "INSERT INTO computer_breaker_events (id, owner, kind, scope, actor_kind, device, reason, run_ids_json, epoch, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
        params![id, owner, kind, scope, actor_kind, clip(device), clip(reason), serde_json::to_string(run_ids).unwrap_or_else(|_| "[]".into()), epoch, now()],
    )?;
    Ok(id)
}

/// The audit row of a stop, pause, resume or trip (best effort: the event
/// row above is the record the wall reads).
pub fn audit(owner: &str, tool: &str, intent: String, run_id: Option<&str>) {
    let mut row = crate::policy_audit::PolicyAuditRow::new(crate::policy_audit::PolicyDecision::Allowed, tool);
    row.actor = Some(owner.to_string());
    row.intent = Some(intent);
    row.run_id = run_id.map(str::to_string);
    if let Err(e) = crate::policy_audit::record(&row) {
        tracing::warn!(error = %e, tool, "breaker audit row not written");
    }
}

/// The breaker as every client reads it:
/// `{state: closed|paused|tripped, scopes[], reason, since, epoch, settings}`.
/// `scopes` lists the open ones: `{scope, kind: owner|computer|run, id, state,
/// reason, since}`; `reason` / `since` are the owner scope's when it is open,
/// else the oldest open scope's.
pub fn state_json(conn: &Connection, owner: &str) -> rusqlite::Result<Value> {
    let rows: Vec<(String, String, Option<String>, String, i64)> = conn
        .prepare("SELECT scope, state, reason, since, epoch FROM computer_breaker WHERE owner = ?1 ORDER BY (scope = 'owner') DESC, since")?
        .query_map(params![owner], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)))?
        .collect::<rusqlite::Result<_>>()?;
    let epoch = rows.iter().find(|r| r.0 == OWNER_SCOPE).map(|r| r.4).unwrap_or(0);
    let open: Vec<_> = rows.iter().filter(|r| r.1 != "closed").collect();
    let state = if open.is_empty() {
        "closed"
    } else if open.iter().any(|r| r.1 == "tripped") {
        "tripped"
    } else {
        "paused"
    };
    let scopes: Vec<Value> = open
        .iter()
        .map(|(scope, st, reason, since, _)| {
            let (kind, id) = match scope.split_once(':') {
                Some((k, id)) => (k, Some(id)),
                None => (scope.as_str(), None),
            };
            json!({ "scope": scope, "kind": kind, "id": id, "state": st, "reason": reason, "since": since })
        })
        .collect();
    let head = open.first();
    Ok(json!({
        "state": state,
        "scopes": scopes,
        "reason": head.and_then(|r| r.2.clone()),
        "since": head.map(|r| r.3.clone()),
        "epoch": epoch,
        "settings": read_limits(conn, owner),
    }))
}

/// [`state_json`] off the async runtime; the closed shape on a store error.
pub async fn state_for(state: &Arc<AppState>, owner: &str) -> Value {
    let (db, owner) = (state.db.clone(), owner.to_string());
    match tokio::task::spawn_blocking(move || state_json(&db.connect()?, &owner)).await {
        Ok(Ok(v)) => v,
        _ => json!({ "state": "closed", "scopes": [], "reason": null, "since": null, "epoch": 0, "settings": Limits::from_settings(None) }),
    }
}

/// Send `breaker.changed {breaker}` to the owner's agents stream.
pub async fn publish_changed(state: &Arc<AppState>, owner: &str) {
    let breaker = state_for(state, owner).await;
    crate::computer_agents::publish(owner, "breaker.changed", json!({ "breaker": breaker }));
}

// ---------------------------------------------------------------- cloud (plan step B5)

/// The breaker row that remembers the newest cloud stop epoch this runtime
/// applied (`epoch` = that number, `state` always `closed`, so no gate or
/// resume ever reads it). Cloud epochs are the owner's, across runtimes
/// (cloud-api `computer_stop_epochs`); the `owner` row's epoch is this
/// runtime's own stop-all count.
pub const CLOUD_SCOPE: &str = "cloud";

/// The cloud route a local Stop all is sent up to (runtime signature).
pub const CLOUD_STOP_ALL_PATH: &str = "/api/v1/computer-agents/stop-all";

/// Who pressed a local Stop all that the owner's other runtimes must hear.
/// `cloud` (a stop cloud sent here) never goes back up: no loops.
pub fn notifies_cloud(actor_kind: &str) -> bool {
    matches!(actor_kind, "person" | "hotkey" | "driver")
}

/// Claim cloud epoch `epoch` for `owner`: true when it is newer than the last
/// one applied (and is now recorded), false when it was already applied.
/// One statement, so two deliveries of the same epoch (the live forward and
/// the replay at relay connect) apply it once.
pub fn claim_cloud_epoch(conn: &Connection, owner: &str, epoch: i64) -> rusqlite::Result<bool> {
    let at = now();
    let changed = conn.execute(
        "INSERT INTO computer_breaker (owner, scope, state, since, epoch, updated_at) VALUES (?1, ?2, 'closed', ?3, ?4, ?3)
         ON CONFLICT(owner, scope) DO UPDATE SET epoch = excluded.epoch, updated_at = excluded.updated_at
         WHERE computer_breaker.epoch < excluded.epoch",
        params![owner, CLOUD_SCOPE, at, epoch],
    )?;
    Ok(changed > 0)
}

/// The request a local Stop all sends up: `(path, headers, body)`, or `None`
/// when this runtime is not paired, or `owner` is not the account it is paired
/// as (its signature speaks only for that account).
pub fn cloud_notify_request(secret: &dyn crate::relay_auth::RelaySecret, owner: &str, reason: &str, source: &str) -> Option<(String, Vec<(String, String)>, Vec<u8>)> {
    let (token, paired, runtime_id) = (secret.device_token()?, secret.paired_owner()?, secret.runtime_id()?);
    if paired != owner {
        return None;
    }
    let body = serde_json::to_vec(&json!({ "reason": reason, "source": source })).ok()?;
    let mut headers: Vec<(String, String)> =
        crate::relay_auth::signed_headers(&token, &paired, "POST", CLOUD_STOP_ALL_PATH, &body).into_iter().map(|(k, v)| (k.to_string(), v)).collect();
    headers.push((crate::relay_auth::RUNTIME_ID_HEADER.to_string(), runtime_id));
    Some((CLOUD_STOP_ALL_PATH.to_string(), headers, body))
}

/// Best effort, off the caller's path: tell cloud-api about a local Stop all
/// so the owner's other runtimes stop too (plan D6, step 3). Cloud answers
/// with the epoch it stored; this runtime claims it, so the replay at relay
/// connect does not apply its own stop again.
pub fn notify_cloud(state: &Arc<AppState>, owner: &str, reason: &str, source: &str) {
    let secret = crate::relay_auth::process_secret();
    let Some((path, headers, body)) = cloud_notify_request(secret.as_ref(), owner, reason, source) else { return };
    let (db, owner) = (state.db.clone(), owner.to_string());
    tokio::spawn(async move {
        let url = format!("{}{path}", crate::phone_sync::cloud_base());
        let mut req = crate::net_client::client().post(&url).timeout(Duration::from_secs(10)).header("content-type", "application/json");
        for (k, v) in headers {
            req = req.header(k, v);
        }
        let answer: Result<Value, String> = match req.body(body).send().await {
            Ok(r) if r.status().is_success() => r.json().await.map_err(|e| e.to_string()),
            Ok(r) => Err(format!("cloud answered {}", r.status())),
            Err(e) => Err(e.to_string()),
        };
        match answer {
            Ok(v) => {
                tracing::info!(stopped = v["stopped"].as_u64(), unreachable = v["unreachable"].as_array().map(Vec::len), "stop all sent to the owner's other computers");
                if let Some(epoch) = v["epoch"].as_i64() {
                    let _ = tokio::task::spawn_blocking(move || db.connect().and_then(|c| claim_cloud_epoch(&c, &owner, epoch))).await;
                }
            }
            Err(e) => tracing::warn!(error = %e, "stop all not sent to the owner's other computers"),
        }
    });
}

// ---------------------------------------------------------------- pause / resume / trip

/// Who changed the breaker (stored on the event row).
#[derive(Debug, Clone, Default)]
pub struct Actor {
    /// person | agent | hotkey | driver | breaker | cloud | system
    pub kind: String,
    pub device: Option<String>,
}

impl Actor {
    pub fn new(kind: &str) -> Actor {
        Actor { kind: kind.to_string(), device: None }
    }
}

/// Live runs a scope covers, as `(run_id, computer_id)`.
fn live_runs_in(conn: &Connection, owner: &str, scope: &str) -> rusqlite::Result<Vec<(String, Option<String>)>> {
    let (filter, arg) = match scope.split_once(':') {
        Some(("computer", id)) => ("AND computer_id = ?2", id.to_string()),
        Some(("run", id)) => ("AND (run_id = ?2 OR parent_run_id = ?2 OR run_id LIKE ?2 || ':%')", id.to_string()),
        _ => ("AND ?2 = ?2", String::new()),
    };
    conn.prepare(&format!("SELECT run_id, computer_id FROM computer_agent_runs WHERE owner = ?1 AND ended_at IS NULL {filter}"))?
        .query_map(params![owner, arg], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect()
}

/// Pause (a person or device) or trip (the breaker) one scope: its live runs
/// show `paused`, their leases go back to the person, one event row, one
/// audit row, `breaker.changed`. Returns the breaker JSON.
pub async fn pause(state: &Arc<AppState>, owner: &str, scope: &str, tripped: bool, actor: &Actor, reason: Option<&str>) -> Value {
    let (db, o, sc, reason_s, actor_c) = (state.db.clone(), owner.to_string(), scope.to_string(), reason.map(str::to_string), actor.clone());
    let done = tokio::task::spawn_blocking(move || -> rusqlite::Result<(bool, Vec<crate::computer_agents::AgentRun>, Vec<(String, Option<String>)>)> {
        let conn = db.connect()?;
        let changed = set_scope(&conn, &o, &sc, if tripped { "tripped" } else { "paused" }, reason_s.as_deref())?;
        let runs = live_runs_in(&conn, &o, &sc)?;
        let mut updated = Vec::new();
        for (run_id, _) in &runs {
            if let Some(run) = crate::computer_agents::set_live_status(&conn, &o, run_id, "paused")? {
                updated.push(run);
            }
        }
        if changed {
            let ids: Vec<String> = runs.iter().map(|r| r.0.clone()).collect();
            write_event(&conn, &o, if tripped { "trip" } else { "pause" }, &sc, &actor_c.kind, actor_c.device.as_deref(), reason_s.as_deref(), &ids, None)?;
        }
        Ok((changed, updated, runs))
    })
    .await;
    let (changed, updated, runs) = match done {
        Ok(Ok(v)) => v,
        other => {
            tracing::error!(?other, owner, scope, "breaker pause not stored");
            return state_for(state, owner).await;
        }
    };
    updated.iter().for_each(crate::computer_agents::publish_upserted);
    // The person gets the screen back until Resume.
    for (run_id, computer_id) in &runs {
        if let Some(cid) = computer_id {
            let holder = crate::computer_control_lease::Holder { kind: crate::computer_control_lease::HolderKind::Agent, id: run_id.clone(), label: None, device_id: None };
            if let Err(e) = crate::computer_v2::release_for_person(state, cid, &holder).await {
                tracing::warn!(run_id, error = %e.message, "breaker pause: lease not released");
            }
        }
    }
    if changed {
        let tool = if tripped { "computer_breaker.trip" } else { "computer_breaker.pause" };
        let intent = format!("scope={scope} actor={} runs={} reason={}", actor.kind, runs.len(), reason.unwrap_or(""));
        let owner_s = owner.to_string();
        let _ = tokio::task::spawn_blocking(move || audit(&owner_s, tool, intent, None)).await;
        publish_changed(state, owner).await;
    }
    state_for(state, owner).await
}

/// What a resume closes.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct ResumeBody {
    #[serde(default)]
    pub computer_id: Option<String>,
    #[serde(default)]
    pub run_id: Option<String>,
}

/// Close the named scopes (none named: every open scope of the owner), and
/// set each paused run nothing else holds back to `working`.
pub async fn resume(state: &Arc<AppState>, owner: &str, body: &ResumeBody, actor: &Actor) -> Value {
    let named: Vec<String> = [body.computer_id.as_deref().map(computer_scope), body.run_id.as_deref().map(run_scope)]
        .into_iter()
        .flatten()
        .filter(|s| !s.ends_with(':'))
        .collect();
    let (db, o, actor_c, named_c) = (state.db.clone(), owner.to_string(), actor.clone(), named.clone());
    let done = tokio::task::spawn_blocking(move || -> rusqlite::Result<(Vec<String>, Vec<crate::computer_agents::AgentRun>)> {
        let conn = db.connect()?;
        let open: Vec<String> = conn
            .prepare("SELECT scope FROM computer_breaker WHERE owner = ?1 AND state != 'closed'")?
            .query_map(params![o], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        let closing: Vec<String> = if named_c.is_empty() { open } else { open.into_iter().filter(|s| named_c.contains(s)).collect() };
        for scope in &closing {
            set_scope(&conn, &o, scope, "closed", None)?;
        }
        let paused: Vec<(String, Option<String>)> = conn
            .prepare("SELECT run_id, computer_id FROM computer_agent_runs WHERE owner = ?1 AND ended_at IS NULL AND status = 'paused'")?
            .query_map(params![o], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        let mut resumed = Vec::new();
        for (run_id, cid) in paused {
            if check(&conn, &o, Some(&run_id), cid.as_deref())?.is_none() {
                if let Some(run) = crate::computer_agents::set_live_status(&conn, &o, &run_id, "working")? {
                    resumed.push(run);
                }
            }
        }
        if !closing.is_empty() {
            let ids: Vec<String> = resumed.iter().map(|r| r.run_id.clone()).collect();
            let scope = if closing.len() == 1 { closing[0].clone() } else { "all".to_string() };
            write_event(&conn, &o, "resume", &scope, &actor_c.kind, actor_c.device.as_deref(), None, &ids, None)?;
        }
        Ok((closing, resumed))
    })
    .await;
    let (closed, resumed) = match done {
        Ok(Ok(v)) => v,
        other => {
            tracing::error!(?other, owner, "breaker resume not stored");
            return state_for(state, owner).await;
        }
    };
    resumed.iter().for_each(crate::computer_agents::publish_upserted);
    if !closed.is_empty() {
        let intent = format!("scopes={} actor={} runs={}", closed.join(","), actor.kind, resumed.len());
        let owner_s = owner.to_string();
        let _ = tokio::task::spawn_blocking(move || audit(&owner_s, "computer_breaker.resume", intent, None)).await;
        publish_changed(state, owner).await;
    }
    state_for(state, owner).await
}

// ---------------------------------------------------------------- counting

/// What one counted action tripped.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Trip {
    None,
    /// Too many failed actions of this run in the window.
    Run(String),
    /// Too many actions across the owner's runs in a minute.
    Owner,
}

/// The counting windows (memory only).
#[derive(Debug, Default)]
pub struct Windows {
    actions: HashMap<String, VecDeque<Instant>>,
    failures: HashMap<(String, String), VecDeque<Instant>>,
}

fn prune(q: &mut VecDeque<Instant>, now: Instant, window: Duration) {
    while q.front().is_some_and(|t| now.saturating_duration_since(*t) >= window) {
        q.pop_front();
    }
}

impl Windows {
    /// Count one executed action at `now`.
    pub fn count(&mut self, owner: &str, run_id: Option<&str>, ok: bool, limits: &Limits, now: Instant) -> Trip {
        let minute = Duration::from_secs(60);
        if self.actions.len() > 10_000 {
            self.actions.retain(|_, q| {
                prune(q, now, minute);
                !q.is_empty()
            });
        }
        let q = self.actions.entry(owner.to_string()).or_default();
        prune(q, now, minute);
        q.push_back(now);
        if q.len() > limits.max_actions_per_minute as usize {
            q.clear();
            return Trip::Owner;
        }
        let Some(run) = run_id.filter(|r| !r.is_empty()) else { return Trip::None };
        if ok {
            return Trip::None;
        }
        let window = Duration::from_secs(limits.failure_window_secs as u64);
        if self.failures.len() > 10_000 {
            self.failures.retain(|_, q| {
                prune(q, now, window);
                !q.is_empty()
            });
        }
        let q = self.failures.entry((owner.to_string(), run.to_string())).or_default();
        prune(q, now, window);
        q.push_back(now);
        if q.len() >= limits.max_failures as usize {
            q.clear();
            return Trip::Run(run.to_string());
        }
        Trip::None
    }

    /// Forget a run's failures (it was stopped or resumed).
    pub fn forget_run(&mut self, owner: &str, run_id: &str) {
        self.failures.remove(&(owner.to_string(), run_id.to_string()));
    }
}

static WINDOWS: Lazy<Mutex<Windows>> = Lazy::new(|| Mutex::new(Windows::default()));

pub fn forget_run(owner: &str, run_id: &str) {
    WINDOWS.lock().unwrap_or_else(|p| p.into_inner()).forget_run(owner, run_id);
}

/// After one executed toolset step (`computer_agents::on_step`): count it,
/// and trip the breaker when a limit is crossed.
pub async fn record_action(state: &Arc<AppState>, owner: &str, run_id: Option<&str>, ok: bool) {
    let (db, o) = (state.db.clone(), owner.to_string());
    let limits = tokio::task::spawn_blocking(move || db.connect().map(|c| read_limits(&c, &o)))
        .await
        .ok()
        .and_then(Result::ok)
        .unwrap_or_else(|| Limits::from_settings(None));
    let trip = WINDOWS.lock().unwrap_or_else(|p| p.into_inner()).count(owner, run_id, ok, &limits, Instant::now());
    match trip {
        Trip::None => {}
        Trip::Owner => {
            let why = format!("over {} actions in a minute", limits.max_actions_per_minute);
            pause(state, owner, OWNER_SCOPE, true, &Actor::new("breaker"), Some(&why)).await;
        }
        Trip::Run(run) => {
            let why = format!("{} failed actions in {} s", limits.max_failures, limits.failure_window_secs);
            pause(state, owner, &run_scope(&run), true, &Actor::new("breaker"), Some(&why)).await;
        }
    }
}

// ---------------------------------------------------------------- run-start limit

/// The `/aci/run` start limit, per `org:user` key: at most N starts a minute
/// and an hour, a cooldown after a burst, and a cooldown after N start errors
/// in a row. Moved here from `aci_safety` (Risk 4); env overrides:
/// `ALLTERNIT_ACI_MAX_ACTIONS_PER_MINUTE` (30), `ALLTERNIT_ACI_MAX_ACTIONS_PER_HOUR`
/// (300), `ALLTERNIT_ACI_BURST_COOLDOWN_MS` (5000),
/// `ALLTERNIT_ACI_ERROR_COOLDOWN_MS` (10000), `ALLTERNIT_ACI_ERROR_THRESHOLD` (5).
pub struct StartLimiter {
    max_per_minute: u32,
    max_per_hour: u32,
    cooldown_after_burst_ms: u64,
    cooldown_after_errors_ms: u64,
    consecutive_error_threshold: u32,
    state: Mutex<HashMap<String, StartWindow>>,
}

#[derive(Debug, Default)]
struct StartWindow {
    starts: Vec<Instant>,
    consecutive_errors: u32,
    cooldown_until: Option<Instant>,
}

fn env_num<T: std::str::FromStr>(name: &str, default: T) -> T {
    std::env::var(name).ok().and_then(|s| s.trim().parse().ok()).unwrap_or(default)
}

impl StartLimiter {
    pub fn from_env() -> Self {
        Self::new(
            env_num("ALLTERNIT_ACI_MAX_ACTIONS_PER_MINUTE", 30),
            env_num("ALLTERNIT_ACI_MAX_ACTIONS_PER_HOUR", 300),
            env_num("ALLTERNIT_ACI_BURST_COOLDOWN_MS", 5000),
            env_num("ALLTERNIT_ACI_ERROR_COOLDOWN_MS", 10000),
            env_num("ALLTERNIT_ACI_ERROR_THRESHOLD", 5),
        )
    }

    pub fn new(max_per_minute: u32, max_per_hour: u32, cooldown_after_burst_ms: u64, cooldown_after_errors_ms: u64, consecutive_error_threshold: u32) -> Self {
        StartLimiter { max_per_minute, max_per_hour, cooldown_after_burst_ms, cooldown_after_errors_ms, consecutive_error_threshold, state: Mutex::new(HashMap::new()) }
    }

    /// Count one run start, or refuse it with the reason.
    pub fn check(&self, key: &str) -> Result<(), String> {
        let mut store = self.state.lock().unwrap_or_else(|p| p.into_inner());
        let entry = store.entry(key.to_string()).or_default();
        let now = Instant::now();
        let (minute_ago, hour_ago) = (now.checked_sub(Duration::from_secs(60)), now.checked_sub(Duration::from_secs(3600)));
        if let Some(h) = hour_ago {
            entry.starts.retain(|t| *t > h);
        }
        if let Some(until) = entry.cooldown_until {
            if now < until {
                return Err(format!("rate limited: cooldown for {} more seconds", (until - now).as_secs()));
            }
            entry.cooldown_until = None;
        }
        let last_minute = entry.starts.iter().filter(|t| minute_ago.is_none_or(|m| **t > m)).count();
        if last_minute >= self.max_per_minute as usize {
            entry.cooldown_until = Some(now + Duration::from_millis(self.cooldown_after_burst_ms));
            return Err(format!("rate limit exceeded: {} actions per minute", self.max_per_minute));
        }
        if entry.starts.len() >= self.max_per_hour as usize {
            return Err(format!("rate limit exceeded: {} actions per hour", self.max_per_hour));
        }
        entry.starts.push(now);
        Ok(())
    }

    pub fn record_error(&self, key: &str) {
        let mut store = self.state.lock().unwrap_or_else(|p| p.into_inner());
        let entry = store.entry(key.to_string()).or_default();
        entry.consecutive_errors += 1;
        if entry.consecutive_errors >= self.consecutive_error_threshold {
            entry.cooldown_until = Some(Instant::now() + Duration::from_millis(self.cooldown_after_errors_ms));
            entry.consecutive_errors = 0;
        }
    }

    pub fn record_success(&self, key: &str) {
        if let Some(entry) = self.state.lock().unwrap_or_else(|p| p.into_inner()).get_mut(key) {
            entry.consecutive_errors = 0;
        }
    }
}

pub static START_LIMITER: Lazy<StartLimiter> = Lazy::new(StartLimiter::from_env);

/// `aci_safety::evaluate_request`: count one `/aci/run` start.
pub fn check_run_start(key: &str) -> Result<(), String> {
    START_LIMITER.check(key)
}

/// A run start failed (`aci_routes::start_run`).
pub fn run_start_error(key: &str) {
    START_LIMITER.record_error(key);
}

/// A run start reached the engine.
pub fn run_start_ok(key: &str) {
    START_LIMITER.record_success(key);
}

// ---------------------------------------------------------------- routes

/// Mounted by `computer_agents::router` (under the protected `/api/v1`).
pub fn routes() -> Router<Arc<AppState>> {
    Router::new()
        .route("/computer-agents/breaker", get(get_h))
        .route("/computer-agents/breaker/pause", post(pause_h))
        .route("/computer-agents/breaker/resume", post(resume_h))
}

fn error(status: StatusCode, code: &str, message: &str) -> Response {
    (status, Json(json!({ "error": code, "message": message }))).into_response()
}

/// Who is calling, for the event row: a machine credential is `agent`.
pub fn actor_for(headers: &HeaderMap, api_credential: bool, user: &AuthUser) -> Actor {
    let machine = crate::authority::routes::machine_marker(headers, api_credential, &user.user_id).is_some();
    let device = headers.get("x-allternit-device-id").and_then(|v| v.to_str().ok()).map(str::to_string);
    Actor { kind: if machine { "agent" } else { "person" }.to_string(), device }
}

/// `GET /computer-agents/breaker`
async fn get_h(State(state): State<Arc<AppState>>, Extension(user): Extension<AuthUser>) -> Response {
    Json(state_for(&state, &user.user_id).await).into_response()
}

#[derive(Debug, Default, Deserialize)]
pub struct PauseBody {
    #[serde(default)]
    pub computer_id: Option<String>,
    #[serde(default)]
    pub reason: Option<String>,
    /// person | agent | hotkey | driver (who saw the reason; default by caller)
    #[serde(default)]
    pub source: Option<String>,
}

/// `POST /computer-agents/breaker/pause {computer_id, reason}`: Desktop or the
/// driver signals person input on a computer (any of the owner's sessions or
/// agents may pause; pausing never acts). No `computer_id`: every run.
async fn pause_h(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    credential: Option<Extension<crate::enterprise_auth::CredentialContext>>,
    headers: HeaderMap,
    body: Option<Json<PauseBody>>,
) -> Response {
    let body = body.map(|Json(b)| b).unwrap_or_default();
    let scope = match body.computer_id.as_deref().map(str::trim).filter(|c| !c.is_empty()) {
        Some(cid) => match crate::computer_toolset::resolve_computer(&state, &user, cid, &headers).await {
            Ok(c) => computer_scope(&c.id),
            Err(_) => return error(StatusCode::NOT_FOUND, "computer_not_found", "No computer with that id on your account."),
        },
        None => OWNER_SCOPE.to_string(),
    };
    let mut actor = actor_for(&headers, credential.is_some(), &user);
    if let Some(src) = body.source.as_deref().filter(|s| matches!(*s, "hotkey" | "driver")) {
        actor.kind = src.to_string();
    }
    let reason = clip(body.reason.as_deref()).unwrap_or_else(|| "paused".into());
    Json(pause(&state, &user.user_id, &scope, false, &actor, Some(&reason)).await).into_response()
}

/// `POST /computer-agents/breaker/resume {computer_id?, run_id?}`: a person's
/// session only (the `kernel_decide` gate: agent, run, API-key, MCP and
/// service credentials get 403).
async fn resume_h(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    credential: Option<Extension<crate::enterprise_auth::CredentialContext>>,
    headers: HeaderMap,
    body: Option<Json<ResumeBody>>,
) -> Response {
    let gate = crate::authority::adapters::gate(&state, &headers, &user, credential.is_some()).await;
    if let crate::authority::adapters::Gate::Refuse(why) = gate {
        tracing::warn!(user_id = %user.user_id, "breaker resume refused: not a person's session");
        return error(StatusCode::FORBIDDEN, "forbidden_caller", why);
    }
    let mut body = body.map(|Json(b)| b).unwrap_or_default();
    // A named computer is the owner's (resolved like every computer route).
    if let Some(cid) = body.computer_id.as_deref().map(str::trim).filter(|c| !c.is_empty()) {
        match crate::computer_toolset::resolve_computer(&state, &user, cid, &headers).await {
            Ok(c) => body.computer_id = Some(c.id),
            Err(_) => return error(StatusCode::NOT_FOUND, "computer_not_found", "No computer with that id on your account."),
        }
    } else {
        body.computer_id = None;
    }
    body.run_id = body.run_id.as_deref().map(str::trim).filter(|r| !r.is_empty()).map(str::to_string);
    if let Some(run) = &body.run_id {
        forget_run(&user.user_id, run);
    }
    Json(resume(&state, &user.user_id, &body, &Actor::new("person")).await).into_response()
}

// ---------------------------------------------------------------- tests

#[cfg(test)]
mod computer_breaker_tests {
    use super::*;
    use crate::computer_agents::{get_run, AgentRun};

    fn user(id: &str) -> AuthUser {
        AuthUser { user_id: id.into(), email: None, name: None, avatar_url: None, tenant_id: None, organization_id: None, organization_role: None, organization_slug: None }
    }

    async fn setup(tag: &str) -> Arc<AppState> {
        let dir = std::env::temp_dir().join(format!("allternit-cbreaker-{tag}-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        crate::test_helpers::app_state(&dir).await
    }

    /// A live toolset-driven run row for `owner`.
    fn live_run(st: &Arc<AppState>, owner: &str, run_id: &str, computer: Option<&str>) {
        let conn = st.db.connect().unwrap();
        let rec = crate::computer_agents::StepRecord {
            run_id: run_id.into(),
            owner: owner.into(),
            computer_id: computer.map(str::to_string),
            target: "cloud".into(),
            ..Default::default()
        };
        let mut conn = conn;
        crate::computer_agents::record_step(&mut conn, &rec).unwrap();
    }

    fn run(st: &Arc<AppState>, owner: &str, run_id: &str) -> AgentRun {
        get_run(&st.db.connect().unwrap(), owner, run_id).unwrap().expect("row")
    }

    fn limits() -> Limits {
        Limits::from_settings(None)
    }

    /// 5 failed actions of one run inside 30 s trip that run only: another
    /// run of the same owner keeps going.
    #[tokio::test]
    async fn computer_breaker_five_failures_pause_that_run_only() {
        let mut w = Windows::default();
        let t0 = Instant::now();
        for i in 0..4 {
            assert_eq!(w.count("o1", Some("run-a"), false, &limits(), t0 + Duration::from_secs(i * 5)), Trip::None);
        }
        // Failures older than the window fall out: a slow trickle never trips.
        let mut slow = Windows::default();
        for i in 0..10 {
            assert_eq!(slow.count("o1", Some("run-a"), false, &limits(), t0 + Duration::from_secs(i * 31)), Trip::None);
        }
        assert_eq!(w.count("o1", Some("run-b"), false, &limits(), t0 + Duration::from_secs(21)), Trip::None);
        assert_eq!(w.count("o1", Some("run-a"), false, &limits(), t0 + Duration::from_secs(22)), Trip::Run("run-a".into()));

        // The trip pauses run-a only, through the stored breaker.
        let st = setup("fail").await;
        live_run(&st, "own-fail", "run-a", Some("c1"));
        live_run(&st, "own-fail", "run-b", Some("c1"));
        let b = pause(&st, "own-fail", &run_scope("run-a"), true, &Actor::new("breaker"), Some("5 failed actions in 30 s")).await;
        assert_eq!(b["state"], "tripped");
        assert_eq!(b["scopes"][0]["scope"], "run:run-a");
        assert_eq!(run(&st, "own-fail", "run-a").status, "paused");
        assert_eq!(run(&st, "own-fail", "run-b").status, "working");
        let conn = st.db.connect().unwrap();
        assert!(matches!(check(&conn, "own-fail", Some("run-a"), Some("c1")).unwrap(), Some(Block::Paused { .. })));
        assert_eq!(check(&conn, "own-fail", Some("run-b"), Some("c1")).unwrap(), None);
    }

    /// 61 actions in a minute across the owner's runs trip the owner scope:
    /// every run pauses.
    #[tokio::test]
    async fn computer_breaker_61_actions_in_a_minute_pause_all() {
        let mut w = Windows::default();
        let t0 = Instant::now();
        for i in 0..60u64 {
            let run = if i % 2 == 0 { "r1" } else { "r2" };
            assert_eq!(w.count("o2", Some(run), true, &limits(), t0 + Duration::from_millis(i * 900)), Trip::None, "action {}", i + 1);
        }
        assert_eq!(w.count("o2", Some("r1"), true, &limits(), t0 + Duration::from_millis(54_500)), Trip::Owner);
        // Another owner is counted on its own.
        assert_eq!(w.count("o3", Some("r9"), true, &limits(), t0 + Duration::from_millis(54_600)), Trip::None);

        let st = setup("rate").await;
        live_run(&st, "own-rate", "r1", Some("c1"));
        live_run(&st, "own-rate", "r2", Some("c2"));
        let b = pause(&st, "own-rate", OWNER_SCOPE, true, &Actor::new("breaker"), Some("over 60 actions in a minute")).await;
        assert_eq!(b["state"], "tripped");
        assert_eq!(run(&st, "own-rate", "r1").status, "paused");
        assert_eq!(run(&st, "own-rate", "r2").status, "paused");
        let kinds: Vec<String> = st
            .db
            .connect()
            .unwrap()
            .prepare("SELECT kind FROM computer_breaker_events WHERE owner = 'own-rate'")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        assert_eq!(kinds, vec!["trip"]);
    }

    /// A paused run's next toolset call gets `breaker_paused` (and nothing
    /// runs); the pause survives a restart because it is stored.
    #[tokio::test]
    async fn computer_breaker_paused_run_gets_breaker_paused() {
        let st = setup("paused").await;
        st.db
            .connect()
            .unwrap()
            .execute(
                "INSERT INTO computers (id, kind, provider, status, owner_type, owner_id, name, os, native_id, billing_source)
                 VALUES ('computer-p', 'cloud_desktop', 'incus', 'running', 'user', 'own-p', 'Box', 'ubuntu-24.04', 'sandbox-p', 'credits')",
                [],
            )
            .unwrap();
        live_run(&st, "own-p", "run-p", Some("computer-p"));
        pause(&st, "own-p", &computer_scope("computer-p"), false, &Actor::new("driver"), Some("person input")).await;

        let req: crate::computer_toolset::ToolsetRequest =
            serde_json::from_value(json!({ "toolset": "computer", "member": "screenshot", "run_id": "run-p", "input": {} })).unwrap();
        let (status, body) = crate::computer_toolset::execute(&st, &user("own-p"), "computer-p", &HeaderMap::new(), req).await;
        assert_eq!(status, StatusCode::CONFLICT);
        assert_eq!(body["error"], BREAKER_PAUSED);
        assert!(body["content"][0]["text"].as_str().unwrap().contains("do not retry"));

        // A fresh read of the store (what a restarted API sees) is still paused.
        let b = state_json(&st.db.connect().unwrap(), "own-p").unwrap();
        assert_eq!(b["state"], "paused");
        assert_eq!(b["scopes"][0]["kind"], "computer");
    }

    /// Resume needs a person's session: an API-key caller gets 403 and the
    /// breaker stays open.
    #[tokio::test]
    async fn computer_breaker_resume_by_api_key_is_403() {
        let st = setup("resume").await;
        live_run(&st, "own-r", "run-r", None);
        pause(&st, "own-r", OWNER_SCOPE, false, &Actor::new("hotkey"), Some("hotkey")).await;
        let key = crate::enterprise_auth::CredentialContext { credential_id: "key-1".into(), kind: "api_key", scopes: vec!["*".into()] };
        let res = resume_h(State(st.clone()), Extension(user("own-r")), Some(Extension(key)), HeaderMap::new(), None).await;
        assert_eq!(res.status(), StatusCode::FORBIDDEN);
        assert_eq!(state_json(&st.db.connect().unwrap(), "own-r").unwrap()["state"], "paused");
        assert_eq!(run(&st, "own-r", "run-r").status, "paused");
    }

    /// Stop all stops a toolset-driven run, an ACU run and a phone run of the
    /// caller, leaves another owner's run alone, and writes ONE event row.
    #[tokio::test]
    async fn computer_breaker_stop_all_stops_every_kind_with_one_event() {
        let st = setup("stopall").await;
        live_run(&st, "own-s", "toolset-run", Some("c1"));
        crate::computer_agents::on_run_started(
            &st.db,
            crate::computer_agents::NewRun { run_id: "acu-run".into(), owner: "own-s".into(), target: "browser".into(), ..Default::default() },
        )
        .await;
        let phone = crate::phone_runs::RunReg::enter("task-stopall-own-s", Some("serial-stopall"), "phone_task", None).owned_by("own-s");
        live_run(&st, "other-owner", "theirs", Some("c9"));

        let out = crate::computer_agents::stop_all(&st, "own-s", Some("Stop all"), &Actor::new("person")).await.unwrap();
        let mut ids = out.run_ids.clone();
        ids.sort();
        assert_eq!(ids, vec!["acu-run", "task-stopall-own-s", "toolset-run"]);
        assert_eq!(out.epoch, 1);
        assert_eq!(run(&st, "own-s", "toolset-run").status, "stopped");
        assert_eq!(run(&st, "own-s", "acu-run").status, "stopped");
        assert!(phone.stopped(), "the phone loop's stop flag is set");
        assert_eq!(run(&st, "other-owner", "theirs").status, "working");

        let conn = st.db.connect().unwrap();
        let rows: Vec<(String, String)> = conn
            .prepare("SELECT kind, run_ids_json FROM computer_breaker_events WHERE owner = 'own-s'")
            .unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].0, "stop_all");
        assert!(rows[0].1.contains("toolset-run") && rows[0].1.contains("acu-run") && rows[0].1.contains("task-stopall-own-s"));

        // The stopped toolset run's next call is refused with run_stopped.
        assert_eq!(check(&conn, "own-s", Some("toolset-run"), None).unwrap(), Some(Block::RunStopped { run_id: "toolset-run".into() }));
        // And so is a fan-out child of it.
        assert!(matches!(check(&conn, "own-s", Some("toolset-run:s1"), None).unwrap(), Some(Block::RunStopped { .. })));
    }

    /// Another owner's run cannot be stopped (404, row untouched), through
    /// the one stop path and through `/aci/stop`.
    #[tokio::test]
    async fn computer_breaker_other_owner_cannot_stop() {
        let st = setup("owner").await;
        live_run(&st, "own-x", "run-x", None);
        let res = crate::computer_agents::stop_run(&st, "intruder", "run-x", None, &Actor::new("person")).await;
        assert!(matches!(res, Err(crate::computer_agents::StopError::NotFound)));
        let res = crate::aci_routes::aci_stop(State(st.clone()), Extension(user("intruder")), None, HeaderMap::new(), axum::extract::Path("run-x".into())).await;
        assert_eq!(res.status(), StatusCode::NOT_FOUND);
        assert_eq!(run(&st, "own-x", "run-x").status, "working");

        let ok = crate::computer_agents::stop_run(&st, "own-x", "run-x", Some("Stop"), &Actor::new("person")).await.unwrap();
        assert_eq!(ok.status, "stopped");
        assert_eq!(run(&st, "own-x", "run-x").status, "stopped");
    }

    /// The `/aci/run` start limit moved from `aci_safety::CircuitBreaker`:
    /// over the per-minute limit refuses, and a burst cools down.
    #[test]
    fn computer_breaker_run_start_limit_still_works() {
        let l = StartLimiter::new(2, 10, 60_000, 10, 2);
        assert!(l.check("org:user").is_ok());
        assert!(l.check("org:user").is_ok());
        let refused = l.check("org:user").unwrap_err();
        assert!(refused.contains("per minute"), "{refused}");
        assert!(l.check("org:user").unwrap_err().contains("cooldown"));
        assert!(l.check("org:other").is_ok(), "keys are counted apart");
        // Through the real entry point: the safety decision refuses the 31st start.
        let key = format!("org:{}", uuid::Uuid::new_v4());
        let mut refused_at = None;
        for i in 1..=40 {
            if !crate::aci_safety::evaluate_request("open the reminders app", &key).allowed {
                refused_at = Some(i);
                break;
            }
        }
        if crate::aci_safety::HOST_POLICY.mode == crate::aci_safety::SafetyMode::Enforce {
            assert_eq!(refused_at, Some(START_LIMITER.max_per_minute as usize + 1));
        }
    }

    #[test]
    fn computer_breaker_parent_of_fan_out_children() {
        assert_eq!(parent_of("run-1:s2"), Some("run-1"));
        assert_eq!(parent_of("run-1:r10"), Some("run-1"));
        assert_eq!(parent_of("run-1"), None);
        assert_eq!(parent_of("urn:abc"), None);
        assert_eq!(parent_of(":s1"), None);
    }
}
