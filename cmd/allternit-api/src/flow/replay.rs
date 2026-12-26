//! Replays of what a person taught (contract section 5 and the `replay-jobs` routes).
//!
//! A `teach` skill runs in the Desktop window. [`run`] leaves a job for it, named after the run,
//! the step and the try, so a second look finds the same job. [`claim`] gives it to one window in
//! one transaction, [`log`] keeps its lease alive, and [`report`] ends it. A lease that runs out
//! ends the job for good: nobody can say how far the window got, so it isn't started again.
//!
//! A `phone_skill` runs here, on the phone that the Desktop holds.
//!
//! A skill with steps that must not happen twice (submit, pay, send, delete) asks first, for this
//! one time and with the exact inputs. Its effect row is what keeps it from happening twice:
//! [`claim`] moves it to `sending` for a window, `effects::send` does for a phone. A skill's own
//! "run unsafe steps without asking" is never looked at.

use super::effects;
use super::engine::{Covered, Item, Job, Outcome};
use super::errors::FlowError;
use super::phone::Sent;
use super::store::{self, Result};
use super::types::{Kind, ReplayStep};
use super::{approvals, canon};
use crate::db::DbHandle;
use crate::phone_guard::{self, ApprovedRun, TaskCtx};
use crate::{phone_replay, phone_runs, AppState};
use chrono::{Duration as Span, Utc};
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Map, Value};
use std::sync::Arc;
use std::time::Duration;

/// `connectorId` of a replay in an approval.
pub const CONNECTOR: &str = "replay";
const TEACH: &str = "teach";
/// The slowest recorded step is much shorter.
const LEASE_MINUTES: i64 = 5;
/// `claim` and `report` wake the step, so this is only for a window that goes quiet.
const LOOK_AGAIN: Duration = Duration::from_secs(60);
const LOG_MAX: usize = 2000;
const ENTRY_MAX: usize = 8 * 1024;
const VARS_MAX: usize = 256 * 1024;
const MESSAGE_MAX: usize = 500;

/// Done: `{vars, log, receiptHash}`.
pub async fn run(state: &Arc<AppState>, job: &Job, step: &ReplayStep) -> Result<Outcome> {
    if job.test {
        let mut result = nothing_known();
        result["simulated"] = json!(true);
        return Ok(Outcome::Done(result));
    }
    // What has begun is followed to its end, whatever became of the skill in the meantime.
    if let Some(found) = standing(&state.db, &job_id(&job.run_id, &job.step_id, job.attempt))? {
        if found.state != "pending" {
            return follow(&state.db, job, &found);
        }
    }
    let action = action(state, &job.owner, step)?;
    let item = Item {
        value: None,
        kind: Kind::Replay(step.clone()),
    };
    if asks(&action) {
        if job.approved {
            return effects::send(state, job, &[item], false).await;
        }
        let own = Covered {
            step_id: job.step_id.clone(),
            title: job.title.clone(),
            items: vec![item],
        };
        return approvals::request_approval(state, job, &[own]).await;
    }
    if in_window(&action) {
        return offer(&state.db, job, &action);
    }
    Ok(match act(state, job, &action).await {
        Sent::Sent { result, .. } => Outcome::Done(result),
        Sent::NotStarted { reason } => effects::held_up(reason),
        // Every step of it may be repeated.
        Sent::Failed { code, message } => Outcome::Failed {
            code,
            message,
            retryable: true,
        },
        Sent::Unknown | Sent::Going { .. } => Outcome::failed("step_failed", false),
    })
}

// ─── What it would do ──────────────────────────────────────────────────────

/// The action a person approves. `args.steps` are the steps that must not happen twice, and
/// `args.content` changes with anything the recording does.
pub fn action(state: &AppState, owner: &str, step: &ReplayStep) -> Result<Value> {
    let inputs = step.inputs.clone().unwrap_or_default();
    if step.source == TEACH {
        return Ok(taught(&state.db.connect()?, owner, &step.skill_id, &inputs)?.0);
    }
    let Some(mut skill) = phone_replay::load(&state.data_dir, &step.skill_id) else {
        return Err(failure("This phone skill isn't on this computer any more."));
    };
    phone_replay::mark_sensitive(&mut skill);
    let mut steps = Vec::new();
    for (at, one) in skill.steps.iter().enumerate().filter(|(_, s)| s.sensitive) {
        let effect = one.effect.as_deref().unwrap_or("security_setting");
        if matches!(effect, "text" | "call") {
            return Err(FlowError::new("send_type_not_allowed"));
        }
        if phone_guard::is_money_effect(effect) {
            return Err(failure(
                "This skill can spend money. Run it yourself from your phone skills.",
            ));
        }
        steps.push(json!({ "step": at + 1, "label": one.label, "effect": effect }));
    }
    // Where a step finds its button heals by itself, so that isn't part of what it does.
    let does: Vec<Value> = skill
        .steps
        .iter()
        .map(|s| {
            let mut args = s.args.clone();
            if let Some(args) = args.as_object_mut() {
                args.remove("element_id");
            }
            json!([s.op, args, s.label])
        })
        .collect();
    Ok(json!({
        "type": "app", "connectorId": CONNECTOR, "tool": step.skill_id,
        "args": {
            "source": step.source, "title": skill.name, "inputs": inputs, "steps": steps,
            "phone": skill.serial, "content": canon::sha256(&canon::canonical(&json!(does))),
        },
    }))
}

/// The same for a taught skill, with the skill itself.
fn taught(
    conn: &Connection,
    owner: &str,
    skill_id: &str,
    inputs: &Map<String, Value>,
) -> Result<(Value, Value)> {
    let body: Option<String> = conn
        .query_row(
            "SELECT body_json FROM teach_skills WHERE user_id = ?1 AND id = ?2",
            params![owner, skill_id],
            |r| r.get(0),
        )
        .optional()?;
    let skill: Option<Value> = body.and_then(|b| serde_json::from_str(&b).ok());
    let Some(skill) = skill else {
        return Err(failure("This skill isn't on this computer any more."));
    };
    let workflow = &skill["workflow"];
    if workflow["steps"].as_array().map_or(true, Vec::is_empty) {
        // Without exact steps nobody can say which of them must not happen twice.
        return Err(failure("Record this skill again: it has no exact steps."));
    }
    let mut steps = Vec::new();
    unsafe_steps(&workflow["steps"], &mut steps);
    let action = json!({
        "type": "app", "connectorId": CONNECTOR, "tool": skill_id,
        "args": {
            "source": TEACH, "title": skill["title"], "inputs": inputs, "steps": steps,
            "content": canon::sha256(&canon::canonical(workflow)),
        },
    });
    Ok((action, skill))
}

/// Steps in a `for_each` count as well.
fn unsafe_steps(steps: &Value, out: &mut Vec<Value>) {
    for step in steps.as_array().into_iter().flatten() {
        if step["unsafe_to_repeat"] == true {
            let label = step["note"].as_str().or(step["kind"].as_str());
            out.push(json!({ "step": step["id"], "label": label }));
        }
        unsafe_steps(&step["steps"], out);
    }
}

fn asks(action: &Value) -> bool {
    let steps = action["args"]["steps"].as_array();
    steps.is_some_and(|s| !s.is_empty())
}

/// Whether the Desktop window does it, so that [`claim`] and not `effects.rs` begins it.
pub fn in_window(action: &Value) -> bool {
    action["connectorId"] == CONNECTOR && action["args"]["source"] == TEACH
}

/// What is shown as the sender.
pub fn label(action: &Value) -> &'static str {
    if in_window(action) {
        "Allternit Desktop"
    } else {
        "Your phone"
    }
}

fn nothing_known() -> Value {
    json!({ "vars": {}, "log": [], "receiptHash": null })
}

/// The result when only the person knows that it happened.
pub fn confirmed() -> Value {
    let mut result = nothing_known();
    result["confirmed"] = json!(true);
    result
}

fn failure(message: &str) -> FlowError {
    FlowError {
        message: message.into(),
        ..FlowError::new("step_failed")
    }
}

// ─── A job for the window ──────────────────────────────────────────────────

struct Row {
    id: String,
    run_id: String,
    step_id: String,
    skill_id: String,
    inputs: Map<String, Value>,
    state: String,
    lease_until: Option<String>,
    log: Vec<Value>,
    vars: Option<Value>,
    receipt_hash: Option<String>,
    error: Option<Value>,
}

const COLUMNS: &str = "id, run_id, step_id, skill_id, inputs, state, lease_until, log, vars,
                       receipt_hash, error";

fn row(r: &rusqlite::Row<'_>) -> rusqlite::Result<Row> {
    let json = |text: Option<String>| text.and_then(|t| serde_json::from_str::<Value>(&t).ok());
    let (inputs, log) = (json(r.get(4)?), json(r.get(7)?));
    Ok(Row {
        id: r.get(0)?,
        run_id: r.get(1)?,
        step_id: r.get(2)?,
        skill_id: r.get(3)?,
        inputs: match inputs {
            Some(Value::Object(map)) => map,
            _ => Map::new(),
        },
        state: r.get(5)?,
        lease_until: r.get(6)?,
        log: match log {
            Some(Value::Array(all)) => all,
            _ => Vec::new(),
        },
        vars: json(r.get(8)?),
        receipt_hash: r.get(9)?,
        error: json(r.get(10)?),
    })
}

impl Row {
    /// Stamps have one fixed form, so they compare as text.
    fn alive(&self, now: &str) -> bool {
        self.state == "claimed" && self.lease_until.as_deref().is_some_and(|until| now < until)
    }

    fn json(&self) -> Value {
        json!({
            "id": self.id, "runId": self.run_id, "stepId": self.step_id, "skillId": self.skill_id,
            "inputs": self.inputs, "state": self.state,
        })
    }
}

/// The same try always has the same job.
fn job_id(run_id: &str, step_id: &str, attempt: i64) -> String {
    let hash = canon::sha256(&canon::canonical(&json!([run_id, step_id, attempt])));
    let hex = hash.rsplit(':').next().unwrap_or_default();
    format!("rpj_{}", hex.chars().take(32).collect::<String>())
}

fn standing(db: &DbHandle, id: &str) -> Result<Option<Row>> {
    Ok(db
        .connect()?
        .query_row(
            &format!("SELECT {COLUMNS} FROM flow_replay_jobs WHERE id = ?1"),
            [id],
            row,
        )
        .optional()?)
}

/// Someone else's job, or none at all, is `not_found`.
fn known(conn: &Connection, owner: &str, id: &str) -> Result<Row> {
    conn.query_row(
        &format!("SELECT {COLUMNS} FROM flow_replay_jobs WHERE id = ?1 AND owner = ?2"),
        params![id, owner],
        row,
    )
    .optional()?
    .ok_or_else(|| FlowError::new("not_found"))
}

/// Put the job there for a window to take. What it needs a yes for has one by now.
pub fn offer(db: &DbHandle, job: &Job, action: &Value) -> Result<Outcome> {
    db.connect()?.execute(
        "INSERT OR IGNORE INTO flow_replay_jobs
             (id, owner, run_id, step_id, skill_id, inputs, state, created_at, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, 'pending', ?7, ?7)",
        params![
            job_id(&job.run_id, &job.step_id, job.attempt),
            job.owner,
            job.run_id,
            job.step_id,
            action["tool"].as_str(),
            action["args"]["inputs"].to_string(),
            store::stamp(Utc::now())
        ],
    )?;
    Ok(effects::held_up("desktop_closed"))
}

/// A job that a window has taken.
fn follow(db: &DbHandle, job: &Job, found: &Row) -> Result<Outcome> {
    let now = store::stamp(Utc::now());
    if found.alive(&now) {
        return Ok(working());
    }
    match found.state.as_str() {
        "done" => {
            settle(db, found)?;
            Ok(Outcome::Done(result(found)))
        }
        "failed" => {
            settle(db, found)?;
            Ok(Outcome::Failed {
                code: "step_failed",
                message: why(found),
                retryable: !job.approved,
            })
        }
        state => {
            if state == "claimed" {
                let rows = db.connect()?.execute(
                    "UPDATE flow_replay_jobs SET state = 'lost', updated_at = ?2
                     WHERE id = ?1 AND state = 'claimed' AND lease_until <= ?2",
                    params![found.id, now],
                )?;
                if rows == 0 {
                    // It just said something.
                    return Ok(working());
                }
            }
            if !job.approved {
                return Ok(Outcome::Failed {
                    code: "timed_out",
                    message: "Allternit Desktop stopped in the middle of this.".into(),
                    retryable: false,
                });
            }
            // The person has looked, and it did happen.
            if !effects::sent_hashes(db, &job.run_id, &job.step_id)?.is_empty() {
                return Ok(Outcome::Done(confirmed()));
            }
            Ok(Outcome::Unknown)
        }
    }
}

fn working() -> Outcome {
    Outcome::Waiting {
        reason: "event",
        message: "Allternit Desktop is doing this.".into(),
        check_after: LOOK_AGAIN,
        partial: None,
    }
}

fn result(found: &Row) -> Value {
    json!({
        "vars": found.vars.clone().unwrap_or_else(|| json!({})), "log": found.log,
        "receiptHash": found.receipt_hash,
    })
}

fn why(found: &Row) -> String {
    let error = found.error.as_ref();
    let said = error.and_then(|e| e["message"].as_str().or(e.as_str()));
    let said = said.unwrap_or("The replay stopped before its end.");
    said.chars().take(MESSAGE_MAX).collect()
}

/// Carry a job's end over to the effect it was approved as. Fine to do twice.
fn settle(db: &DbHandle, found: &Row) -> Result<()> {
    let end = match found.state.as_str() {
        "done" => Sent::Sent {
            external_ref: Some(found.id.clone()),
            result: result(found),
        },
        "failed" => Sent::Failed {
            code: "step_failed",
            message: why(found),
        },
        "lost" => Sent::Unknown,
        _ => return Ok(()),
    };
    if let Some(effect) = effects::sending(db, &found.run_id, &found.step_id)? {
        effects::settle(db, &effect, &end)?;
    }
    Ok(())
}

// ─── The window's side ─────────────────────────────────────────────────────

/// Returns `{job, leaseUntil}`; a second claim is `already_claimed`. `job.skill` is the recording
/// that was checked, and the one to run. `job.unsafeApproved` says whether its `unsafe_to_repeat`
/// steps have their yes; without it none of them may run.
pub async fn claim(
    state: &Arc<AppState>,
    owner: &str,
    job_id: &str,
    device_id: &str,
) -> Result<Value> {
    let mut conn = state.db.connect()?;
    let tx = store::begin(&mut conn)?;
    let mut found = known(&tx, owner, job_id)?;
    if found.state != "pending" {
        return Err(FlowError::new("already_claimed"));
    }
    if !wanted(&tx, &found)? {
        return Err(FlowError::new("not_found"));
    }
    let (action, skill) = taught(&tx, owner, &found.skill_id, &found.inputs)?;
    let unsafe_approved = asks(&action);
    if unsafe_approved
        && !effects::claim_step(
            &tx,
            &found.run_id,
            &found.step_id,
            &canon::action_hash(&action),
        )?
    {
        // The step looks again by itself, and asks or stops.
        wake(&tx, &found)?;
        tx.commit()?;
        return Err(FlowError::new("approval_changed"));
    }
    let (now, lease) = (store::stamp(Utc::now()), lease());
    let rows = tx.execute(
        "UPDATE flow_replay_jobs SET state = 'claimed', device_id = ?2, lease_until = ?3,
                                     updated_at = ?4
         WHERE id = ?1 AND state = 'pending'",
        params![found.id, device_id, lease, now],
    )?;
    if rows != 1 {
        return Err(FlowError::new("already_claimed"));
    }
    wake(&tx, &found)?;
    tx.commit()?;
    found.state = "claimed".into();
    let mut job = found.json();
    job["skill"] = skill;
    job["unsafeApproved"] = json!(unsafe_approved);
    Ok(json!({ "job": job, "leaseUntil": lease }))
}

/// `entry` is `{index, action, ok, detail?, unsafe}`. An error here means: stop now.
pub async fn log(state: &Arc<AppState>, owner: &str, job_id: &str, entry: &Value) -> Result<()> {
    let mut conn = state.db.connect()?;
    let tx = store::begin(&mut conn)?;
    let mut found = known(&tx, owner, job_id)?;
    let now = store::stamp(Utc::now());
    if !found.alive(&now) || !wanted(&tx, &found)? {
        return Err(FlowError::new("already_resolved"));
    }
    let approved = effects::is_sending(&tx, &found.run_id, &found.step_id)?;
    if entry["unsafe"] == true && !approved {
        return Err(failure("This step needs a yes that it doesn't have."));
    }
    if found.log.len() >= LOG_MAX || entry.to_string().len() > ENTRY_MAX {
        return Err(FlowError::new("usage"));
    }
    found.log.push(entry.clone());
    tx.execute(
        "UPDATE flow_replay_jobs SET log = ?2, lease_until = ?3, updated_at = ?4 WHERE id = ?1",
        params![found.id, json!(found.log).to_string(), lease(), now],
    )?;
    tx.commit()?;
    Ok(())
}

/// `result` is `{ok, vars?, receiptHash, error?}`. Returns `{job}`. The same end may be reported
/// again; only the first one counts.
pub async fn report(
    state: &Arc<AppState>,
    owner: &str,
    job_id: &str,
    result: &Value,
) -> Result<Value> {
    let ended = {
        let mut conn = state.db.connect()?;
        let tx = store::begin(&mut conn)?;
        let mut found = known(&tx, owner, job_id)?;
        if found.state == "claimed" {
            let vars = result.get("vars").filter(|v| !v.is_null()).cloned();
            if vars
                .as_ref()
                .is_some_and(|v| v.to_string().len() > VARS_MAX)
            {
                return Err(FlowError::new("usage"));
            }
            // It broke off in a step that must not happen twice: it may have happened.
            let last = found.log.last();
            let open = last.is_some_and(|e| e["unsafe"] == true && e["ok"] != true);
            found.state = match (result["ok"] == true, open) {
                (true, _) => "done",
                (false, true) => "lost",
                (false, false) => "failed",
            }
            .into();
            found.vars = vars;
            found.receipt_hash = result["receiptHash"].as_str().map(str::to_string);
            found.error = result.get("error").filter(|e| !e.is_null()).cloned();
            tx.execute(
                "UPDATE flow_replay_jobs SET state = ?2, vars = ?3, receipt_hash = ?4, error = ?5,
                                             updated_at = ?6
                 WHERE id = ?1",
                params![
                    found.id,
                    found.state,
                    found.vars.as_ref().map(Value::to_string),
                    found.receipt_hash,
                    found.error.as_ref().map(Value::to_string),
                    store::stamp(Utc::now())
                ],
            )?;
            wake(&tx, &found)?;
            tx.commit()?;
        } else if !matches!(found.state.as_str(), "done" | "failed") {
            return Err(FlowError::new("already_resolved"));
        }
        found
    };
    settle(&state.db, &ended)?;
    Ok(json!({ "job": ended.json() }))
}

fn lease() -> String {
    store::stamp(Utc::now() + Span::minutes(LEASE_MINUTES))
}

/// The run goes on and still stands at the try this job was made for.
fn wanted(conn: &Connection, found: &Row) -> Result<bool> {
    let tries: Option<i64> = conn
        .query_row(
            "SELECT s.tries FROM flow_steps s JOIN flow_runs r ON r.id = s.run_id
             WHERE s.run_id = ?1 AND s.step_id = ?2 AND s.state IN ('running', 'waiting')
               AND r.ended_at IS NULL",
            params![found.run_id, found.step_id],
            |r| r.get(0),
        )
        .optional()?;
    Ok(tries.is_some_and(|tries| job_id(&found.run_id, &found.step_id, tries) == found.id))
}

/// Have the engine look at the step on its next tick.
fn wake(conn: &Connection, found: &Row) -> Result<()> {
    conn.execute(
        "UPDATE flow_steps SET wake_at = ?3
         WHERE run_id = ?1 AND step_id = ?2 AND state = 'waiting'",
        params![found.run_id, found.step_id, store::stamp(Utc::now())],
    )?;
    Ok(())
}

// ─── A phone skill ─────────────────────────────────────────────────────────

/// Run a phone skill once. With steps that must not happen twice, `effects.rs` calls this and has
/// claimed them. The phone guard lets exactly those pass and refuses any other sensitive step.
pub async fn act(state: &Arc<AppState>, job: &Job, approved: &Value) -> Sent {
    let args = &approved["args"];
    let step = ReplayStep {
        source: args["source"].as_str().unwrap_or_default().into(),
        skill_id: approved["tool"].as_str().unwrap_or_default().into(),
        inputs: args["inputs"].as_object().cloned(),
    };
    let now = action(state, &job.owner, &step);
    if step.source == TEACH || now.ok().as_ref() != Some(approved) {
        return Sent::Failed {
            code: "approval_changed",
            message: super::errors::message("approval_changed").into(),
        };
    }
    if !phone_replay::gateway_available() {
        return Sent::NotStarted {
            reason: "desktop_closed",
        };
    }
    let steps: Vec<(u32, String)> = args["steps"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|s| {
            let at = u32::try_from(s["step"].as_u64()?).ok()?;
            Some((at, s["effect"].as_str()?.to_string()))
        })
        .collect();
    let run_id = phone_replay::new_skill_run_id();
    // Gone as soon as this ends or is dropped.
    let _yes = ApprovedRun::enter(&run_id, &job.owner, steps.clone());
    let who = TaskCtx {
        owner: job.owner.clone(),
        source: phone_guard::TASK_SOURCE.into(),
        ..TaskCtx::default()
    };
    let inputs = phone_replay::inputs_of(&step.inputs.clone().unwrap_or_default());
    let model = phone_replay::brain(&state.db, None, job.brain.as_deref());
    let report = phone_replay::run_skill(
        &state.db,
        &state.data_dir,
        &step.skill_id,
        args["phone"].as_str(),
        &inputs,
        model,
        "skill",
        Some(run_id),
        &who,
    )
    .await;
    match report {
        Ok(report) => {
            phone_runs::record_run_completed(&state.db, &report, "skill");
            ended(&step, &steps, &report)
        }
        // It could not begin.
        Err(why) => broke(&why),
    }
}

fn broke(why: &str) -> Sent {
    Sent::Failed {
        code: "step_failed",
        message: why.chars().take(MESSAGE_MAX).collect(),
    }
}

fn ended(step: &ReplayStep, unsafe_ones: &[(u32, String)], report: &Value) -> Sent {
    let done = report["steps"].as_array().cloned().unwrap_or_default();
    let is_unsafe = |s: &Value| {
        let at = s["index"].as_u64().map(|i| i + 1);
        unsafe_ones.iter().any(|(n, _)| Some(u64::from(*n)) == at)
    };
    let status = report["status"].as_str().unwrap_or_default();
    if status != "succeeded" {
        if status == "phone_locked" && done.len() <= 1 {
            return Sent::NotStarted {
                reason: "phone_offline",
            };
        }
        // Stopped before it touched anything in its last step, or in the middle of it.
        let before = matches!(status, "denied" | "approval_timeout" | "phone_locked");
        if !before && done.last().is_some_and(is_unsafe) {
            return Sent::Unknown;
        }
        return broke(report["error"].as_str().unwrap_or("The replay stopped."));
    }
    let log: Vec<Value> = done
        .iter()
        .map(|s| {
            json!({ "index": s["index"], "action": s["label"], "ok": s["ok"],
                    "unsafe": is_unsafe(s) })
        })
        .collect();
    let receipt = json!({ "skillId": step.skill_id, "inputs": step.inputs, "log": log });
    Sent::Sent {
        external_ref: report["run_id"].as_str().map(str::to_string),
        result: json!({
            "vars": {}, "log": log, "receiptHash": canon::sha256(&canon::canonical(&receipt)),
        }),
    }
}
