//! Replays of what a person taught (contract section 5 and the `replay-jobs` routes).
//!
//! A `teach` skill runs in the Desktop window. [`run`] leaves a job for it, named after the run,
//! the step and the try, so a second look finds the same job. [`claim`] gives it to one window in
//! one transaction, [`log`] keeps its lease alive, and [`report`] ends it. A lease that runs out
//! ends the job for good: nobody can say how far the window got, so it isn't started again.
//!
//! A `phone_skill` runs here, on the phone that the Desktop holds. Which phone is part of the action:
//! a skill that names none is for the one phone that is connected when it is first looked at, and
//! that phone stays the one for the rest of the run ([`which_phone`]).
//!
//! A skill with steps that must not happen twice (submit, pay, send, delete) asks first, for this
//! one time and with the exact inputs. Its effect row is what keeps it from happening twice:
//! [`claim`] moves it to `sending` for a window, `effects::send` does for a phone. A skill's own
//! "run unsafe steps without asking" is never looked at.
//!
//! A replay that stops part way names the unsafe steps that are done or may be ([`told`]), because
//! another go begins at the first step. Its log is where that comes from, also for a phone skill.

use super::effects;
use super::engine::{Covered, Item, Job, Outcome};
use super::errors::FlowError;
use super::phone::Sent;
use super::store::{self, Result};
use super::types::{Kind, ReplayStep};
use super::{approvals, canon};
use crate::auth::constant_time_eq;
use crate::db::DbHandle;
use crate::phone_guard::{self, ApprovedRun, TaskCtx};
use crate::{phone_replay, phone_runs, AppState};
use chrono::{Duration as Span, Utc};
use hmac::{Hmac, Mac};
use rand::RngCore;
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

/// `connectorId` of a replay in an approval.
pub const CONNECTOR: &str = "replay";
const TEACH: &str = "teach";
/// The slowest recorded step is much shorter.
const LEASE_MINUTES: i64 = 5;
/// `claim` and `report` wake the step, so this is only for a window that goes quiet.
const LOOK_AGAIN: Duration = Duration::from_secs(60);
/// Desktop only lists the phones it holds.
const LIST_WITHIN: Duration = Duration::from_secs(15);
const DESKTOP_CLOSED: &str = "desktop_closed";
const LOG_MAX: usize = 2000;
const ENTRY_MAX: usize = 8 * 1024;
const VARS_MAX: usize = 256 * 1024;
const MESSAGE_MAX: usize = 500;
const NAME_MAX: usize = 80;
const NAMES_MAX: usize = 50;
/// The row of `flow_cache` with this computer's [`secret`]. Nothing sends that table anywhere.
const SECRET: &str = "replay.profile_secret";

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
    let action = match action(state, job, step).await {
        Ok(action) => action,
        Err(e) => return held_up(e),
    };
    let item = Item {
        value: None,
        kind: Kind::Replay(step.clone()),
    };
    // It is compared with what was approved, also when by now it wouldn't have to ask.
    if job.approved {
        return effects::send(state, job, &[item], false).await;
    }
    if asks(&action) {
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
/// `args.content` changes with anything the recording does. `args.phone` is the one phone it is for,
/// and `args.profile` holds a [`seal`] of each value it takes from the person's profile: the account
/// gets a copy of the action, and a plain hash of a short value could be guessed.
pub async fn action(state: &AppState, job: &Job, step: &ReplayStep) -> Result<Value> {
    let inputs = step.inputs.clone().unwrap_or_default();
    if step.source == TEACH {
        return Ok(taught(&state.db.connect()?, &job.owner, &step.skill_id, &inputs)?.0);
    }
    let Some(skill) = phone_replay::load(&state.data_dir, &step.skill_id) else {
        return Err(failure("This phone skill isn't on this computer any more."));
    };
    let phone = match its_phone(&skill) {
        Some(phone) => phone.to_string(),
        None => which_phone(state, job, &step.skill_id).await?,
    };
    on_a_phone(skill, step, &phone)
}

/// The phone a skill was recorded on, if it says so.
fn its_phone(skill: &phone_replay::Skill) -> Option<&str> {
    let serial = skill.serial.as_deref().map(str::trim);
    serial.filter(|s| !s.is_empty())
}

/// The phone for a skill that names none: the one this run has asked about already, else the only one
/// that is connected. With several, picking one would be a guess.
async fn which_phone(state: &AppState, job: &Job, skill_id: &str) -> Result<String> {
    if let Some(phone) = asked_about(&state.db, &job.run_id, skill_id)? {
        return Ok(phone);
    }
    let listed = phone_replay::call_tool_within("phone.devices", json!({}), LIST_WITHIN).await;
    let listed = listed.ok().filter(|answer| answer["ok"] != false);
    let Some(listed) = listed else {
        let closed =
            FlowError::new("phone_not_chosen").details(json!({ "waitsFor": DESKTOP_CLOSED }));
        return Err(FlowError {
            message: "Open Allternit Desktop, so it can say which phone this is for.".into(),
            ..closed
        });
    };
    only_one(&listed)
}

fn asked_about(db: &DbHandle, run_id: &str, skill_id: &str) -> Result<Option<String>> {
    Ok(db
        .connect()?
        .query_row(
            "SELECT json_extract(action, '$.args.phone') FROM flow_effects
             WHERE run_id = ?1 AND state NOT IN ('cancelled', 'expired')
               AND json_extract(action, '$.connectorId') = ?2
               AND json_extract(action, '$.tool') = ?3
               AND json_extract(action, '$.args.phone') IS NOT NULL
             ORDER BY rowid DESC LIMIT 1",
            params![run_id, CONNECTOR, skill_id],
            |r| r.get(0),
        )
        .optional()?)
}

/// Desktop's `phone.devices`. Its `serials` are the phones only, without this computer itself.
fn only_one(listed: &Value) -> Result<String> {
    let phones = listed["serials"].as_array();
    let phones: &[Value] = phones.map(Vec::as_slice).unwrap_or_default();
    match phones {
        [] => Err(failure(
            "No phone is connected to Allternit Desktop. Connect the one this skill is for.",
        )),
        [Value::String(one)] => Ok(one.clone()),
        _ => Err(FlowError::new("phone_not_chosen")),
    }
}

/// An action that can't be made yet because Desktop is closed waits for it. Anything else fails.
pub(super) fn held_up(e: FlowError) -> Result<Outcome> {
    let waits = |d: &Value| d["waitsFor"] == DESKTOP_CLOSED;
    if e.details.as_ref().is_some_and(waits) {
        Ok(effects::held_up(DESKTOP_CLOSED))
    } else {
        Err(e)
    }
}

/// The same for a phone skill that was read already. `phone` counts when the skill names none.
fn on_a_phone(mut skill: phone_replay::Skill, step: &ReplayStep, phone: &str) -> Result<Value> {
    let phone = its_phone(&skill).unwrap_or(phone).to_string();
    if phone.is_empty() {
        return Err(FlowError::new("phone_not_chosen"));
    }
    let inputs = step.inputs.clone().unwrap_or_default();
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
            "phone": phone, "content": canon::sha256(&canon::canonical(&json!(does))),
        },
    }))
}

/// The same for a taught skill, with the skill itself and what it takes from the person's profile.
fn taught(
    conn: &Connection,
    owner: &str,
    skill_id: &str,
    inputs: &Map<String, Value>,
) -> Result<(Value, Value, BTreeMap<String, String>)> {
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
    // Everything of the recording that the window goes by.
    let does = json!([workflow, skill["inputs"], skill["steps"], skill["domain"]]);
    let mut used = BTreeSet::new();
    from_profile(&does, &mut used);
    let profile = profile(conn, owner, used)?;
    let mut action = json!({
        "type": "app", "connectorId": CONNECTOR, "tool": skill_id,
        "args": {
            "source": TEACH, "title": skill["title"], "inputs": inputs, "steps": steps,
            "content": canon::sha256(&canon::canonical(&does)),
        },
    });
    if !profile.is_empty() {
        let secret = secret(conn, owner)?;
        let mut sealed = Map::new();
        for (name, value) in &profile {
            sealed.insert(name.clone(), json!(seal(&secret, name, value)?));
        }
        action["args"]["profile"] = Value::Object(sealed);
    }
    Ok((action, skill, profile))
}

/// The names in every `{{profile.name}}`, found the way the window finds them (`teach-runner.ts`).
fn from_profile(value: &Value, names: &mut BTreeSet<String>) {
    static USED: OnceLock<regex::Regex> = OnceLock::new();
    match value {
        Value::String(text) => {
            let used = USED.get_or_init(|| {
                regex::Regex::new(r"\{\{\s*profile\.([a-zA-Z0-9_.-]+)\s*\}\}").unwrap()
            });
            names.extend(used.captures_iter(text).map(|found| found[1].to_string()));
        }
        Value::Array(all) => all.iter().for_each(|one| from_profile(one, names)),
        Value::Object(fields) => fields.values().for_each(|one| from_profile(one, names)),
        _ => {}
    }
}

/// These values of the person's profile, as they are now. One that isn't filled in refuses the whole
/// replay, before the person is asked and before a window gets it: it would type nothing there.
fn profile(
    conn: &Connection,
    owner: &str,
    names: BTreeSet<String>,
) -> Result<BTreeMap<String, String>> {
    if names.is_empty() {
        return Ok(BTreeMap::new());
    }
    let kept = kept_profile(conn, owner)?;
    let mut values = BTreeMap::new();
    for name in names {
        let Some(value) = filled_in(&kept, &name) else {
            return Err(failure(&format!(
                "This skill uses \"{name}\" from your business profile, and it isn't filled in. Fill it in, then try again. Nothing was done."
            )));
        };
        let value = value.to_string();
        values.insert(name, value);
    }
    Ok(values)
}

fn kept_profile(conn: &Connection, owner: &str) -> Result<Value> {
    let body: Option<String> = conn
        .query_row(
            "SELECT body_json FROM teach_profiles WHERE user_id = ?1",
            [owner],
            |r| r.get(0),
        )
        .optional()?;
    let body: Option<Value> = body.and_then(|b| serde_json::from_str(&b).ok());
    Ok(body.unwrap_or_default())
}

fn filled_in<'a>(kept: &'a Value, name: &str) -> Option<&'a str> {
    let value = kept["values"][name]["value"].as_str();
    value.filter(|v| !v.trim().is_empty())
}

/// What `args.profile` says of one value. Only this computer can make it or check a guess.
fn seal(secret: &[u8], name: &str, value: &str) -> Result<String> {
    let mac = Hmac::<sha2::Sha256>::new_from_slice(secret);
    let mut mac = mac.map_err(|_| FlowError::new("internal"))?;
    mac.update(canon::canonical(&json!([name, value])).as_bytes());
    let sealed = hex::encode(mac.finalize().into_bytes());
    Ok(format!("hmac-sha256:{sealed}"))
}

/// 32 random bytes of this computer, made when they are first needed. They must stay here: never
/// synced, logged or part of an answer. If they get lost, new ones are made, and what was approved
/// with the old ones is `approval_changed`.
fn secret(conn: &Connection, owner: &str) -> Result<Vec<u8>> {
    let read = || {
        conn.query_row(
            "SELECT value FROM flow_cache WHERE owner = ?1 AND key = ?2",
            params![owner, SECRET],
            |r| r.get::<_, String>(0),
        )
        .optional()
    };
    let usable = |text: &str| hex::decode(text).ok().filter(|bytes| bytes.len() == 32);
    let before = read()?;
    if let Some(secret) = before.as_deref().and_then(usable) {
        return Ok(secret);
    }
    let mut new = [0u8; 32];
    rand::rngs::OsRng.fill_bytes(&mut new);
    // Only what was just read is replaced. Of two at the same time the first one's stays, and both
    // read that one back.
    conn.execute(
        "INSERT INTO flow_cache (owner, key, value, updated_at) VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT(owner, key) DO UPDATE SET value = excluded.value,
                                               updated_at = excluded.updated_at
         WHERE flow_cache.value = ?5",
        params![
            owner,
            SECRET,
            hex::encode(new),
            store::stamp(Utc::now()),
            before
        ],
    )?;
    let kept = read()?;
    kept.as_deref()
        .and_then(usable)
        .ok_or_else(|| FlowError::new("internal"))
}

/// For the open review screen only: `[{name, value}]`, what this replay would type from the
/// person's profile. A value that isn't the one that was asked about any more is left out, and then
/// nobody can say yes to it. Never store what this returns. `None`: it uses no profile.
pub(super) fn profile_lines(
    conn: &Connection,
    owner: &str,
    action: &Value,
) -> Result<Option<Value>> {
    let Some(asked) = action["args"]["profile"].as_object() else {
        return Ok(None);
    };
    if !in_window(action) || asked.is_empty() {
        return Ok(None);
    }
    let (kept, secret) = (kept_profile(conn, owner)?, secret(conn, owner)?);
    let mut lines = Vec::with_capacity(asked.len());
    for (name, sealed) in asked {
        let mut line = json!({ "name": name });
        if let Some(value) = filled_in(&kept, name) {
            let now = seal(&secret, name, value)?;
            if constant_time_eq(&now, sealed.as_str().unwrap_or_default()) {
                line["value"] = json!(value);
            }
        }
        lines.push(line);
    }
    Ok(Some(json!(lines)))
}

/// Asked again for a yes: every profile value in this approval must still be the one it was made
/// with. The window's [`claim`] checks it once more.
pub(super) fn profile_unchanged(conn: &Connection, owner: &str, approval: &Value) -> Result<()> {
    for item in approval["items"].as_array().into_iter().flatten() {
        let lines = profile_lines(conn, owner, &item["action"])?;
        let lines = lines.as_ref().and_then(Value::as_array);
        for line in lines.into_iter().flatten() {
            if line["value"].is_null() {
                let name = line["name"].as_str().unwrap_or_default();
                return Err(FlowError {
                    message: format!(
                        "\"{name}\" in your business profile changed since this was asked. Change it back, or say no and run the task again. Nothing was done."
                    ),
                    ..FlowError::new("approval_changed")
                });
            }
        }
    }
    Ok(())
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
                // Whatever was asked before: what is done must not happen again by itself.
                retryable: !job.approved && told(&found.log, false).is_none(),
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
                    message: stopped(
                        Some("Allternit Desktop stopped in the middle of this."),
                        &found.log,
                    ),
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
    stopped(said, &found.log)
}

// ─── What is done already ──────────────────────────────────────────────────

/// Why a replay stopped, and what it had done by then.
fn stopped(said: Option<&str>, log: &[Value]) -> String {
    let said = said.map(str::trim).filter(|s| !s.is_empty());
    let said = said.unwrap_or("The replay stopped before its end.");
    let mut message: String = said.chars().take(MESSAGE_MAX).collect();
    if let Some(told) = told(log, false) {
        if !message.ends_with(['.', '!', '?']) {
            message.push('.');
        }
        message = format!("{message} {told}");
    }
    message
}

/// An unsafe step that began and wasn't seen to end well.
fn half_done(entry: &Value) -> bool {
    entry["unsafe"] == true && entry["ok"] != true
}

/// The unsafe steps that are done or may be. `cut_off`: nobody can say what came after the last
/// entry. `None`: there is nothing that another go would do twice.
fn told(log: &[Value], cut_off: bool) -> Option<String> {
    let done = names(log.iter().filter(|e| e["unsafe"] == true && !half_done(e)));
    let maybe = names(log.iter().filter(|e| half_done(e)));
    let mut told = Vec::new();
    if let Some(done) = &done {
        told.push(format!("Already done: {done}."));
    }
    match &maybe {
        Some(maybe) => told.push(format!("May be done: {maybe}.")),
        None if cut_off && done.is_some() => told.push("What came next may be done too.".into()),
        None if cut_off => told.push("Part of it may be done.".into()),
        None => {}
    }
    if told.is_empty() {
        return None;
    }
    told.push("Another go does all of it again.".into());
    Some(told.join(" "))
}

/// "step 2 (Press Order), 3 times; step 5 (Pay)".
fn names<'a>(entries: impl Iterator<Item = &'a Value>) -> Option<String> {
    let mut all: Vec<(String, usize)> = Vec::new();
    for entry in entries {
        let what = entry["action"].as_str().unwrap_or_default();
        let what = what.split_whitespace().collect::<Vec<_>>().join(" ");
        let what: String = what.chars().take(NAME_MAX).collect();
        let name = match entry["index"].as_i64() {
            Some(at) => format!("step {} ({what})", at + 1),
            None => what,
        };
        match all.iter_mut().find(|(known, _)| *known == name) {
            Some((_, times)) => *times += 1,
            None => all.push((name, 1)),
        }
    }
    let more = all.len().saturating_sub(NAMES_MAX);
    let mut list: Vec<String> = all
        .into_iter()
        .take(NAMES_MAX)
        .map(|(name, times)| match times {
            1 => name,
            n => format!("{name}, {n} times"),
        })
        .collect();
    if more > 0 {
        list.push(format!("and {more} more"));
    }
    (!list.is_empty()).then(|| list.join("; "))
}

/// The same for a try that nobody knows the end of.
pub(super) fn so_far(
    conn: &Connection,
    run_id: &str,
    step_id: &str,
    attempt: i64,
) -> Result<String> {
    let log: Option<String> = conn
        .query_row(
            "SELECT log FROM flow_replay_jobs WHERE id = ?1",
            [job_id(run_id, step_id, attempt)],
            |r| r.get(0),
        )
        .optional()?;
    let log: Vec<Value> = log
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default();
    Ok(told(&log, true).unwrap_or_default())
}

/// Keep what a phone skill did before it stopped, where a window's log is kept too.
fn keep(db: &DbHandle, job: &Job, action: &Value, state: &str, log: &[Value]) -> Result<()> {
    db.connect()?.execute(
        "INSERT OR REPLACE INTO flow_replay_jobs
             (id, owner, run_id, step_id, skill_id, inputs, state, log, created_at, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?9)",
        params![
            job_id(&job.run_id, &job.step_id, job.attempt),
            job.owner,
            job.run_id,
            job.step_id,
            action["tool"].as_str(),
            action["args"]["inputs"].to_string(),
            state,
            json!(log).to_string(),
            store::stamp(Utc::now())
        ],
    )?;
    Ok(())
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
/// that was checked, and the one to run. For a step with a yes that is exactly what was approved,
/// whatever the recording asks for by now; anything else is `approval_changed`.
/// `job.profile` is `{name: value}`, what the recording takes from the person's profile, checked in
/// the same way. `job.unsafeApproved` says whether its `unsafe_to_repeat` steps have their yes;
/// without it none of them may run.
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
    let (action, skill, profile) = taught(&tx, owner, &found.skill_id, &found.inputs)?;
    let unsafe_approved = asks(&action);
    if (unsafe_approved || has_yes(&tx, &found)?)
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
    job["profile"] = json!(profile);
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
            let open = found.log.iter().any(half_done);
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

/// Whether this try of the step stands on a yes. An earlier try's yes is used up and doesn't count.
fn has_yes(conn: &Connection, found: &Row) -> Result<bool> {
    Ok(conn.query_row(
        "SELECT COALESCE(json_extract(s.detail, '$.approved'), 0)
                OR EXISTS (SELECT 1 FROM flow_effects e
                           WHERE e.run_id = s.run_id AND e.step_id = s.step_id
                             AND e.state IN ('frozen', 'approved', 'sending'))
         FROM flow_steps s WHERE s.run_id = ?1 AND s.step_id = ?2",
        params![found.run_id, found.step_id],
        |r| r.get(0),
    )?)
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
    // Read once: the copy that is compared with the yes is the copy that runs.
    let skill = phone_replay::load(&state.data_dir, &step.skill_id)
        .filter(|_| step.source != TEACH)
        .filter(|s| {
            let phone = args["phone"].as_str().unwrap_or_default();
            on_a_phone(s.clone(), &step, phone).ok().as_ref() == Some(approved)
        });
    let Some(skill) = skill else {
        return Sent::Failed {
            code: "approval_changed",
            message: super::errors::message("approval_changed").into(),
        };
    };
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
    let report = phone_replay::run_loaded(
        &state.db,
        &state.data_dir,
        skill,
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
            let (end, log) = ended(&step, &steps, &report);
            let state_now = match &end {
                Sent::Unknown => Some("lost"),
                Sent::Failed { .. } => Some("failed"),
                _ => None,
            };
            if let Some(state_now) = state_now.filter(|_| !steps.is_empty()) {
                if let Err(e) = keep(&state.db, job, approved, state_now, &log) {
                    tracing::warn!(code = e.code, "could not keep what a phone skill had done");
                }
            }
            end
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

/// How the phone's part ended, with its log. An entry that is not `ok` was begun.
fn ended(step: &ReplayStep, unsafe_ones: &[(u32, String)], report: &Value) -> (Sent, Vec<Value>) {
    let is_unsafe = |s: &Value| {
        let at = s["index"].as_u64().map(|i| i + 1);
        unsafe_ones.iter().any(|(n, _)| Some(u64::from(*n)) == at)
    };
    let mut log: Vec<Value> = report["steps"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|s| {
            json!({ "index": s["index"], "action": s["label"], "ok": s["ok"],
                    "unsafe": is_unsafe(s) })
        })
        .collect();
    let status = report["status"].as_str().unwrap_or_default();
    if status != "succeeded" {
        // Waiting starts it over under the same yes, so nothing unsafe may be done yet.
        let acted = log.iter().any(|e| e["unsafe"] == true && e["ok"] == true);
        if status == "phone_locked" && log.len() <= 1 && !acted {
            let reason = "phone_offline";
            return (Sent::NotStarted { reason }, log);
        }
        // Stopped before it touched anything in its last step, or in the middle of it.
        let before = matches!(status, "denied" | "approval_timeout" | "phone_locked");
        if before && log.last().is_some_and(|e| e["ok"] != true) {
            log.pop();
        }
        if log.iter().any(half_done) {
            return (Sent::Unknown, log);
        }
        let end = Sent::Failed {
            code: "step_failed",
            message: stopped(report["error"].as_str(), &log),
        };
        return (end, log);
    }
    let receipt = json!({ "skillId": step.skill_id, "inputs": step.inputs, "log": log });
    let end = Sent::Sent {
        external_ref: report["run_id"].as_str().map(str::to_string),
        result: json!({
            "vars": {}, "log": log, "receiptHash": canon::sha256(&canon::canonical(&receipt)),
        }),
    };
    (end, log)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A phone skill of which steps 2 and 4 must not happen twice, stopped with `status` after
    /// `steps`: each one its number and whether it ended well.
    fn phone(status: &str, steps: &[(u32, bool)]) -> (Sent, String) {
        let skill = ReplayStep {
            source: "phone_skill".into(),
            skill_id: "pay".into(),
            inputs: None,
        };
        let labels = ["Open", "Order", "Look", "Send"];
        let steps: Vec<Value> = steps
            .iter()
            .map(|(n, ok)| json!({ "index": n - 1, "label": labels[*n as usize - 1], "ok": ok }))
            .collect();
        let report = json!({ "status": status, "steps": steps, "error": "It got stuck" });
        let guarded = [(2u32, "submit".to_string()), (4, "send".to_string())];
        let (end, log) = ended(&skill, &guarded, &report);
        (end, told(&log, true).unwrap())
    }

    fn message(end: Sent) -> String {
        match end {
            Sent::Failed { message, .. } => message,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_failure_after_an_unsafe_step_says_that_it_is_done() {
        let (end, _) = phone("failed", &[(1, true), (2, true), (3, false)]);
        assert_eq!(
            message(end),
            "It got stuck. Already done: step 2 (Order). Another go does all of it again."
        );
        // Stopped between two steps, or before the next unsafe one was touched.
        for (status, last) in [("cancelled", (3, true)), ("denied", (4, false))] {
            let (end, _) = phone(status, &[(1, true), (2, true), last]);
            let message = message(end);
            assert!(
                message.contains("Already done: step 2 (Order)."),
                "{message}"
            );
            assert!(!message.contains("step 4"), "{message}");
        }
    }

    #[test]
    fn a_failure_before_any_unsafe_step_is_only_a_failure() {
        let (end, _) = phone("failed", &[(1, false)]);
        assert_eq!(message(end), "It got stuck");
        let (end, _) = phone("denied", &[(1, true), (2, false)]);
        assert_eq!(message(end), "It got stuck");
    }

    #[test]
    fn a_phone_that_locks_after_its_first_unsafe_step_does_not_start_over() {
        let steps = vec![json!({ "index": 0, "label": "Order", "ok": true })];
        let report = json!({ "status": "phone_locked", "steps": steps, "error": "Locked" });
        let skill = ReplayStep {
            source: "phone_skill".into(),
            skill_id: "pay".into(),
            inputs: None,
        };
        let (end, _) = ended(&skill, &[(1, "submit".to_string())], &report);
        assert!(message(end).contains("Already done: step 1 (Order)."));
        // Locked before it was touched: that can wait.
        let report = json!({ "status": "phone_locked",
                             "steps": [{ "index": 0, "label": "Order", "ok": false }] });
        let (end, _) = ended(&skill, &[(1, "submit".to_string())], &report);
        assert!(matches!(end, Sent::NotStarted { .. }));
    }

    #[test]
    fn an_unsafe_step_that_broke_off_is_unknown_and_named() {
        let (end, so_far) = phone("failed", &[(1, true), (2, true), (3, true), (4, false)]);
        assert_eq!(end, Sent::Unknown);
        assert_eq!(
            so_far,
            "Already done: step 2 (Order). May be done: step 4 (Send). \
             Another go does all of it again."
        );
    }

    #[test]
    fn everyone_who_needs_the_secret_at_once_gets_the_same_one() {
        let db = DbHandle::new_memory().unwrap();
        let get = |owner: &str| secret(&db.connect().unwrap(), owner).unwrap();
        let all: Vec<Vec<u8>> = std::thread::scope(|s| {
            let asked: Vec<_> = (0..8).map(|_| s.spawn(|| get("me"))).collect();
            asked.into_iter().map(|one| one.join().unwrap()).collect()
        });
        assert!(all.iter().all(|one| *one == all[0] && one.len() == 32));
        assert_ne!(get("you"), all[0]);
        // One that can't be read is as good as lost.
        let conn = db.connect().unwrap();
        conn.execute("UPDATE flow_cache SET value = 'broken'", [])
            .unwrap();
        let new = get("me");
        assert!(new != all[0] && new == get("me"));
    }

    #[tokio::test]
    async fn a_skill_that_names_no_phone_is_for_the_one_that_was_asked_about() {
        let dir = tempfile::tempdir().unwrap();
        let state = crate::test_helpers::app_state(dir.path()).await;
        let tap = phone_replay::PStep {
            op: "phone.find_and_tap".into(),
            args: json!({ "match": "Delete" }),
            label: "find \"Delete\"".into(),
            ..Default::default()
        };
        let skill = phone_replay::Skill {
            name: "tidy".into(),
            steps: vec![tap],
            ..Default::default()
        };
        phone_replay::store(&state.data_dir, &skill).unwrap();
        let step = ReplayStep {
            source: "phone_skill".into(),
            skill_id: "tidy".into(),
            inputs: None,
        };
        let job = Job {
            owner: "me".into(),
            run_id: "run_1".into(),
            automation_id: "atm_1".into(),
            automation_name: "Evening".into(),
            step_id: "do".into(),
            title: "Tidy up".into(),
            attempt: 1,
            test: false,
            brain: None,
            note: None,
            deadline: Utc::now(),
            expires_at: None,
            approved: false,
        };
        let with = |serials: Value| {
            let desktop: phone_replay::FakeTool = Arc::new(move |_: &str, _: &Value| {
                Ok::<_, String>(json!({ "ok": true, "serials": serials }))
            });
            phone_replay::FAKE_TOOL.scope(desktop, action(&state, &job, &step))
        };
        let several = with(json!(["usb:1", "link:2"])).await.unwrap_err();
        assert_eq!(several.code, "phone_not_chosen");
        let asked = with(json!(["usb:1"])).await.unwrap();
        assert_eq!(asked["args"]["phone"], "usb:1");
        state
            .db
            .connect()
            .unwrap()
            .execute(
                "INSERT INTO flow_effects (id, run_id, step_id, state, action, action_hash, updated_at)
                 VALUES ('eff_1', 'run_1', 'do', 'approved', ?1, ?2, 'now')",
                params![asked.to_string(), canon::action_hash(&asked)],
            )
            .unwrap();
        // Another phone took its place after the yes. It must not do this.
        let later = with(json!(["link:2"])).await.unwrap();
        assert_eq!(later, asked);
    }
}
