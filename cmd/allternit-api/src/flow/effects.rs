//! Doing what a person approved, each action at most once (contract section 4.3).
//!
//! [`send`] may be called any number of times for one step: again after a wait, a restart, or once
//! the person has settled an unknown one. The `flow_effects` rows say what is left to do:
//! - an action leaves only after [`claim`] moved its own row `approved` -> `sending`, in one
//!   update that also checks the hash of the arguments about to be used, the 24 hours, and that the
//!   run still goes on. No row changed means that nothing is sent;
//! - `sending` with nothing to ask about, after a crash or a time limit, is `result_unknown`, and
//!   only a person settles that;
//! - `sent`, `failed` and `result_unknown` never become `approved` again.
//!
//! One definite failure doesn't hold up the others: they have the same yes and the same 24 hours.
//! The step then fails and says who was reached and who wasn't. The first unknown one stops the
//! set, because the person has to look before anything more goes out.
//!
//! Asking and answering is in `approvals.rs`. The step's result is always built from the rows.

use super::actions::{self, Go};
use super::engine::{Covered, Item, Job, Outcome};
use super::errors::{self, FlowError};
use super::phone::{self, Sent};
use super::store::{self, Result};
use super::types::Kind;
use super::{app_write, approvals, iphone, replay};
use crate::db::DbHandle;
use crate::AppState;
use chrono::Utc;
use rusqlite::{params, Connection};
use serde_json::{json, Value};
use std::sync::Arc;
use std::time::Duration;

const REACH_AGAIN: Duration = Duration::from_secs(60);

// ─── The rows ──────────────────────────────────────────────────────────────

#[derive(Debug, Clone)]
struct Effect {
    id: String,
    approval: Option<String>,
    state: String,
    hash: String,
    external_ref: Option<String>,
    result: Option<Value>,
    updated_at: String,
}

fn effects(conn: &Connection, run_id: &str, step_id: &str) -> Result<Vec<Effect>> {
    let mut query = conn.prepare(
        "SELECT id, approval_id, state, action_hash, external_ref, result, updated_at
         FROM flow_effects WHERE run_id = ?1 AND step_id = ?2 ORDER BY rowid",
    )?;
    let rows = query
        .query_map(params![run_id, step_id], |r| {
            let result: Option<String> = r.get(5)?;
            Ok(Effect {
                id: r.get(0)?,
                approval: r.get(1)?,
                state: r.get(2)?,
                hash: r.get(3)?,
                external_ref: r.get(4)?,
                result: result.and_then(|t| serde_json::from_str(&t).ok()),
                updated_at: r.get(6)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

/// The hashes of what a step already sent in this run, one for each time.
pub fn sent_hashes(db: &DbHandle, run_id: &str, step_id: &str) -> Result<Vec<String>> {
    let rows = effects(&db.connect()?, run_id, step_id)?;
    let sent = rows.into_iter().filter(|e| e.state == "sent");
    Ok(sent.map(|e| e.hash).collect())
}

/// Each action's own row: one that went out before, else one of the newest approval.
fn pair(rows: Vec<Effect>, all: &[Go]) -> Vec<Option<Effect>> {
    let newest = rows.last().and_then(|e| e.approval.clone());
    let mut rows: Vec<Option<Effect>> = rows.into_iter().map(Some).collect();
    let mut take = |want: &dyn Fn(&Effect) -> bool| {
        let at = rows.iter().position(|e| e.as_ref().is_some_and(want))?;
        rows[at].take()
    };
    let mut out = Vec::with_capacity(all.len());
    for go in all {
        let found = take(&|e| e.hash == go.hash && e.state == "sent");
        out.push(match found {
            Some(effect) => Some(effect),
            None => take(&|e| e.hash == go.hash && e.approval == newest && e.state != "cancelled"),
        });
    }
    out
}

// ─── One action ────────────────────────────────────────────────────────────

/// The only way to `sending`. `false`: not this time, and nothing may be sent.
fn claim(conn: &Connection, effect_id: &str, hash: &str) -> Result<bool> {
    let rows = conn.execute(
        "UPDATE flow_effects SET state = 'sending', tries = tries + 1, updated_at = ?3
         WHERE id = ?1 AND state = 'approved' AND action_hash = ?2
           AND EXISTS (SELECT 1 FROM flow_approvals a
                       WHERE a.id = flow_effects.approval_id AND a.state = 'approved'
                         AND a.valid_until > ?3)
           AND EXISTS (SELECT 1 FROM flow_runs r
                       WHERE r.id = flow_effects.run_id AND r.test = 0 AND r.ended_at IS NULL)",
        params![effect_id, hash, store::stamp(Utc::now())],
    )?;
    Ok(rows == 1)
}

/// The same for a step whose one action another window begins, in that window's transaction.
pub(super) fn claim_step(
    conn: &Connection,
    run_id: &str,
    step_id: &str,
    hash: &str,
) -> Result<bool> {
    let rows = effects(conn, run_id, step_id)?;
    match rows.last() {
        Some(e) if e.state == "approved" && e.hash == hash => claim(conn, &e.id, hash),
        _ => Ok(false),
    }
}

/// The effect of this step that has begun and not ended.
pub(super) fn sending(db: &DbHandle, run_id: &str, step_id: &str) -> Result<Option<String>> {
    let rows = effects(&db.connect()?, run_id, step_id)?;
    Ok(rows
        .into_iter()
        .find(|e| e.state == "sending")
        .map(|e| e.id))
}

pub(super) fn is_sending(conn: &Connection, run_id: &str, step_id: &str) -> Result<bool> {
    let rows = effects(conn, run_id, step_id)?;
    Ok(rows.iter().any(|e| e.state == "sending"))
}

/// Write down how a claimed action ended or goes on. It counts whatever became of the run in the
/// meantime. What is known to have begun never becomes `approved` again. For a call that was going
/// on when its run was stopped, B4 calls this too. `false`: it was no longer `sending`, because a
/// restart or a person has settled it.
pub fn settle(db: &DbHandle, effect_id: &str, end: &Sent) -> Result<bool> {
    let (state, external_ref, result) = match end {
        Sent::Sent {
            external_ref,
            result,
        } => ("sent", external_ref.as_deref(), Some(result.clone())),
        Sent::Going { external_ref, .. } => ("sending", Some(external_ref.as_str()), None),
        Sent::NotStarted { .. } => ("approved", None, None),
        Sent::Failed { code, message } => {
            let error = json!({ "code": code, "message": message });
            ("failed", None, Some(error))
        }
        Sent::Unknown => ("result_unknown", None, None),
    };
    let rows = db.connect()?.execute(
        "UPDATE flow_effects
         SET state = CASE WHEN ?2 = 'approved' AND external_ref IS NOT NULL THEN 'sending'
                          WHEN ?2 = 'approved' AND EXISTS (SELECT 1 FROM flow_runs r
                               WHERE r.id = flow_effects.run_id AND r.ended_at IS NOT NULL)
                          THEN 'cancelled' ELSE ?2 END,
             external_ref = COALESCE(?3, external_ref), result = ?4, updated_at = ?5
         WHERE id = ?1 AND state = 'sending'",
        params![
            effect_id,
            state,
            external_ref,
            result.map(|r| r.to_string()),
            store::stamp(Utc::now())
        ],
    )?;
    Ok(rows == 1)
}

/// Hand a claimed action over, exactly as approved.
async fn hand_over(
    state: &Arc<AppState>,
    job: &Job,
    effect: &Effect,
    action: &Value,
) -> Result<Sent> {
    let (id, going) = (effect.id.as_str(), effect.external_ref.as_deref());
    let answer = match action["type"].as_str() {
        Some("text") => phone::text(state, job, id, action, going).await,
        Some("call") => phone::call(state, job, id, action, going).await,
        _ if action["connectorId"] == iphone::CONNECTOR => {
            Ok(iphone::act(&job.owner, action).await)
        }
        _ if action["connectorId"] == replay::CONNECTOR => {
            Ok(replay::act(state, job, action).await)
        }
        _ => Ok(app_write::run(state, &job.owner, action).await),
    };
    match answer {
        Ok(end) => Ok(end),
        Err(e) if e.code == "not_available" => {
            let end = Sent::NotStarted { reason: e.code };
            settle(&state.db, id, &end)?;
            Err(e)
        }
        // It says nothing about what left this computer.
        Err(e) => {
            tracing::warn!(effect = id, code = e.code, "an approved action ended oddly");
            Ok(Sent::Unknown)
        }
    }
}

/// Lost, this would turn into `result_unknown`: never sent again, but the person has to look.
/// `false`: whoever called doesn't hold this effect any more and must not go on with the set.
async fn write_down(db: &DbHandle, effect_id: &str, end: &Sent) -> bool {
    for pause in [1, 5, 15, 0] {
        match settle(db, effect_id, end) {
            Ok(settled) => return settled,
            Err(e) => tracing::warn!(
                effect = effect_id,
                code = e.code,
                "could not save how an approved action ended"
            ),
        }
        tokio::time::sleep(Duration::from_secs(pause)).await;
    }
    false
}

// ─── A step's whole set ────────────────────────────────────────────────────

/// Do what the person said yes to and what has not been done yet. `each`: the step has a
/// `forEach`, so its result is `{items: […]}`.
pub async fn send(state: &Arc<AppState>, job: &Job, items: &[Item], each: bool) -> Result<Outcome> {
    let db = &state.db;
    let all = actions::of(state, job, items).await?;
    if job.test {
        cancel(db, job, None)?;
        return Ok(simulated(items, each, &all));
    }
    let rows = pair(effects(&db.connect()?, &job.run_id, &job.step_id)?, &all);
    if rows.iter().any(Option::is_none) {
        // Something it would send now is not what the person saw. Nothing more goes out.
        cancel(db, job, Some("approval_changed"))?;
        return Ok(Outcome::failed("approval_changed", false));
    }
    // Asked again, then cut off before the person could answer.
    if rows.iter().flatten().any(|e| e.state == "frozen") {
        return ask_again(state, job, items).await;
    }
    for (go, effect) in all.iter().zip(rows.iter().flatten()) {
        match effect.state.as_str() {
            "sent" | "failed" => continue,
            // The Desktop window claims this one itself, at the moment it begins.
            "approved" if replay::in_window(&go.action) => {
                if expire(db, job)? {
                    return ask_again(state, job, items).await;
                }
                return replay::offer(db, job, &go.action);
            }
            "approved" => {
                let mine = claim(&db.connect()?, &effect.id, &go.hash)?;
                if !mine {
                    if expire(db, job)? {
                        return ask_again(state, job, items).await;
                    }
                    // The run was stopped a moment ago.
                    return Ok(Outcome::failed("step_failed", false));
                }
            }
            "expired" => return ask_again(state, job, items).await,
            // Still going: `phone.rs` gets its `external_ref` and only asks how it is.
            "sending" if go.kind != "app" && effect.external_ref.is_some() => {}
            _ => return Ok(Outcome::Unknown),
        }
        let end = hand_over(state, job, effect, &go.action).await?;
        if !write_down(db, &effect.id, &end).await {
            return Ok(Outcome::Unknown);
        }
        match end {
            Sent::Sent { .. } | Sent::Failed { .. } => {}
            Sent::Unknown => return Ok(Outcome::Unknown),
            Sent::Going { check_after, .. } => {
                // The run was stopped while this was handed over, so nothing looks at it again.
                if has_ended(db, &job.run_id)? {
                    phone::see_out(state, &job.owner, &job.run_id).await;
                    return Ok(Outcome::failed("step_failed", false));
                }
                return Ok(match go.kind {
                    "call" => waiting("call", "On a call.", check_after),
                    _ => waiting("event", "Your phone is sending this.", check_after),
                });
            }
            Sent::NotStarted { reason } => return Ok(held_up(reason)),
        }
    }
    let rows = pair(effects(&db.connect()?, &job.run_id, &job.step_id)?, &all);
    Ok(ended(items, each, &all, &rows))
}

fn waiting(reason: &'static str, message: &str, check_after: Duration) -> Outcome {
    Outcome::Waiting {
        reason,
        message: message.into(),
        check_after,
        partial: None,
    }
}

/// Nothing left this computer. The yes still counts.
pub(super) fn held_up(reason: &'static str) -> Outcome {
    match reason {
        "sign_in" => Outcome::NeedsYou {
            reason,
            message: "Connect this app again, then try again. Nothing was sent.".into(),
            approval_id: None,
        },
        "shortcut_missing" => Outcome::NeedsYou {
            reason,
            message: errors::message(reason).into(),
            approval_id: None,
        },
        "phone_offline" => waiting(reason, errors::message(reason), REACH_AGAIN),
        iphone::SWITCHED_OFF => waiting(
            "phone_offline",
            "Turn on Shortcuts for Allternit on your iPhone: Settings, Device Access.",
            REACH_AGAIN,
        ),
        "desktop_closed" => waiting(reason, "Open Allternit Desktop.", REACH_AGAIN),
        _ => waiting(
            "event",
            "This can't be reached right now. It goes out as soon as it can.",
            REACH_AGAIN,
        ),
    }
}

/// The yes is too old, or its question was lost: this step asks by itself. What already went out
/// stays out of the new question.
async fn ask_again(state: &Arc<AppState>, job: &Job, items: &[Item]) -> Result<Outcome> {
    let step = Covered {
        step_id: job.step_id.clone(),
        title: job.title.clone(),
        items: items.to_vec(),
    };
    approvals::request_approval(state, job, &[step]).await
}

/// End approved effects whose 24 hours are over. `false`: there were none.
fn expire(db: &DbHandle, job: &Job) -> Result<bool> {
    let rows = db.connect()?.execute(
        "UPDATE flow_effects SET state = 'expired', updated_at = ?3
         WHERE run_id = ?1 AND step_id = ?2 AND state = 'approved'
           AND EXISTS (SELECT 1 FROM flow_approvals a
                       WHERE a.id = flow_effects.approval_id AND a.valid_until <= ?3)",
        params![job.run_id, job.step_id, store::stamp(Utc::now())],
    )?;
    Ok(rows > 0)
}

fn has_ended(db: &DbHandle, run_id: &str) -> Result<bool> {
    Ok(db.connect()?.query_row(
        "SELECT ended_at IS NOT NULL FROM flow_runs WHERE id = ?1",
        [run_id],
        |r| r.get(0),
    )?)
}

/// Call off what this step has not sent. `why` is kept with each one.
fn cancel(db: &DbHandle, job: &Job, why: Option<&'static str>) -> Result<()> {
    let why = why.map(|code| json!({ "code": code, "message": errors::message(code) }));
    db.connect()?.execute(
        "UPDATE flow_effects SET state = 'cancelled', result = ?3, updated_at = ?4
         WHERE run_id = ?1 AND step_id = ?2 AND state IN ('frozen', 'approved')",
        params![
            job.run_id,
            job.step_id,
            why.map(|w| w.to_string()),
            store::stamp(Utc::now())
        ],
    )?;
    Ok(())
}

// ─── The step's result ─────────────────────────────────────────────────────

/// Whether the result is a list: a `forEach`, or one text to several people.
fn is_list(items: &[Item], each: bool) -> bool {
    let several =
        |i: &Item| matches!(&i.kind, Kind::Text(t) if matches!(t.to, Some(Value::Array(_))));
    each || items.iter().any(several)
}

/// One entry of a list, with what it was about.
fn entry(go: &Go, mut result: Value) -> Value {
    if go.kind == "app" {
        result["item"] = go.value.clone().unwrap_or(Value::Null);
    } else if go.kind == "text" {
        let key = if go.action["to"].is_null() {
            "chatId"
        } else {
            "to"
        };
        result["to"] = go.action[key].clone();
    }
    result
}

fn whole(items: &[Item], each: bool, mut results: Vec<Value>) -> Value {
    if is_list(items, each) {
        json!({ "items": results })
    } else {
        results.pop().unwrap_or_else(|| json!({}))
    }
}

/// A result kept with the row, or what is known when a person said that it went out.
fn result_of(go: &Go, effect: &Effect) -> Value {
    if let Some(result) = &effect.result {
        return result.clone();
    }
    match go.kind {
        "app" if go.action["connectorId"] == replay::CONNECTOR => replay::confirmed(),
        "app" => json!({ "output": null, "confirmed": true }),
        "call" => json!({
            "outcome": "answered", "summary": "", "followUps": [], "durationSec": 0, "tries": 1,
            "confirmed": true,
        }),
        _ => json!({ "status": "sent", "sentAt": effect.updated_at, "confirmed": true }),
    }
}

/// Every action has ended one way or the other.
fn ended(items: &[Item], each: bool, all: &[Go], rows: &[Option<Effect>]) -> Outcome {
    let list = is_list(items, each);
    let mut results = Vec::with_capacity(all.len());
    let mut not_sent: Vec<(String, &Value)> = Vec::new();
    for (at, (go, effect)) in all.iter().zip(rows).enumerate() {
        match (effect, effect.as_ref().and_then(|e| e.result.as_ref())) {
            (Some(e), _) if e.state == "sent" => {
                let result = result_of(go, e);
                results.push(if list { entry(go, result) } else { result });
            }
            (Some(e), Some(error)) if e.state == "failed" => {
                let who = go.display["recipients"][0]["address"].as_str();
                let who = who.map_or_else(|| format!("number {}", at + 1), str::to_string);
                not_sent.push((who, error));
            }
            // The run was stopped, or a row is gone.
            _ => return Outcome::failed("step_failed", false),
        }
    }
    let Some(&(_, first)) = not_sent.first() else {
        return Outcome::Done(whole(items, each, results));
    };
    let words = |error: &Value| error["message"].as_str().unwrap_or_default().to_string();
    let message = if all.len() == 1 {
        words(first)
    } else {
        let why: Vec<String> = not_sent
            .iter()
            .map(|(who, error)| format!("{who}: {}", words(error)))
            .collect();
        format!(
            "{} of {} went out. {}",
            results.len(),
            all.len(),
            why.join(" ")
        )
    };
    Outcome::Failed {
        code: FlowError::new(first["code"].as_str().unwrap_or("step_failed")).code,
        message,
        // Another go needs a new question, which only a person starts.
        retryable: false,
    }
}

/// For a step that asks for itself and has nothing left to ask about.
pub fn all_sent(db: &DbHandle, job: &Job, items: &[Item], all: &[Go]) -> Result<Outcome> {
    let rows = pair(effects(&db.connect()?, &job.run_id, &job.step_id)?, all);
    let each = items.iter().any(|i| i.value.is_some());
    Ok(ended(items, each, all, &rows))
}

/// A test run does nothing outside, and says so.
fn simulated(items: &[Item], each: bool, all: &[Go]) -> Outcome {
    let list = is_list(items, each);
    let results = all
        .iter()
        .map(|go| {
            let result = match go.kind {
                "app" => json!({ "output": null, "simulated": true }),
                "call" => json!({
                    "outcome": "answered", "summary": "", "followUps": [], "durationSec": 0,
                    "tries": 0, "simulated": true,
                }),
                _ => json!({ "status": "simulated", "sentAt": null, "simulated": true }),
            };
            if list {
                entry(go, result)
            } else {
                result
            }
        })
        .collect();
    let mut result = whole(items, each, results);
    result["simulated"] = json!(true);
    Outcome::Done(result)
}
