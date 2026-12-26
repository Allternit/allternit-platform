//! Asking for a yes and storing the answer (contract section 6).
//!
//! [`request_approval`] freezes one `flow_effects` row per outside action and opens one approval
//! for all of them. A yes is only ever stored by [`settle`], and only two things call it with one:
//! [`decide_named`], after the route has proven a person, and [`decide_queued`], after B8 has
//! verified the signed decision a person gave while this computer was off. Nothing else may.
//!
//! A text to a chat needs more than that: the phone has to say who the chat is with at the moment
//! of the yes. Only [`decide_named`] can ask it, so [`settle`] refuses such a yes from anywhere else.
//!
//! The answer, the effects it covers, the `jti` of a queued decision and the run moving on are one
//! transaction (`record` in `engine.rs`): there is no moment where a crash leaves half of it.

use super::actions::{self, Go};
use super::engine::{Covered, Engine, Job, Outcome};
use super::errors::FlowError;
use super::store::{self, Result, StepState};
use super::types::Kind;
use super::{canon, effects, events, phone, replay};
use crate::auth::constant_time_eq;
use crate::db::DbHandle;
use crate::AppState;
use chrono::{DateTime, Duration, Utc};
use rusqlite::{params, Connection, OptionalExtension, Row, Transaction};
use serde_json::{json, Map, Value};
use std::sync::Arc;

/// How long a yes may still be used.
const VALID_HOURS: i64 = 24;

// ─── Asking ────────────────────────────────────────────────────────────────

/// Freeze what the covered steps would do and ask once for all of it. An action that already went
/// out in this run (same step, same hash) is not asked for again; asking again for the same step
/// takes back the question before it.
pub async fn request_approval(
    state: &Arc<AppState>,
    job: &Job,
    covered: &[Covered],
) -> Result<Outcome> {
    let mut asked: Vec<(&Covered, Go)> = Vec::new();
    for step in covered {
        let mut sent = effects::sent_hashes(&state.db, &job.run_id, &step.step_id)?;
        let all = match actions::of(state, job, &step.items).await {
            Ok(all) => all,
            Err(e) => return replay::held_up(e),
        };
        for go in all {
            match sent.iter().position(|hash| *hash == go.hash) {
                Some(at) => {
                    sent.swap_remove(at);
                }
                None => asked.push((step, go)),
            }
        }
    }
    if asked.is_empty() {
        return match covered {
            // The step asks for itself, so this answer is its own result.
            [own] if own.step_id == job.step_id => {
                let all = actions::of(state, job, &own.items).await?;
                effects::all_sent(&state.db, job, &own.items, &all)
            }
            _ => Ok(Outcome::Done(
                json!({ "answer": "approved", "nothingToSend": true }),
            )),
        };
    }
    for (_, go) in &asked {
        actions::allowed(state, job, go).await?;
    }
    let (id, title) = open(&state.db, job, covered, &asked)?;
    Ok(Outcome::NeedsYou {
        reason: "approval",
        message: title,
        approval_id: Some(id),
    })
}

fn open(
    db: &DbHandle,
    job: &Job,
    covered: &[Covered],
    asked: &[(&Covered, Go)],
) -> Result<(String, String)> {
    let mut conn = db.connect()?;
    let tx = store::begin(&mut conn)?;
    let work = store::load(&tx, &job.owner, &job.run_id)?;
    let i = work.index(&job.step_id)?;
    let row = &work.steps[i];
    // Stopped or started over while this was put together: nobody would answer it.
    if work.run.state.is_final() || row.state != StepState::Running || row.tries != job.attempt {
        return Err(FlowError::new("internal"));
    }
    let before = store::open_approvals(&tx, &job.run_id)?;
    let mut steps = vec![job.step_id.clone()];
    steps.extend(covered.iter().map(|c| c.step_id.clone()));
    store::cancel_unsent(&tx, &job.run_id, Some(&steps), "cancelled")?;
    let mut news = store::record_resolved(&tx, &job.owner, &job.run_id, &before)?;

    let (id, now) = (store::new_id("apv"), store::stamp(Utc::now()));
    let mut items = Vec::with_capacity(asked.len());
    let mut hashed = Vec::with_capacity(asked.len());
    for (at, (step, go)) in asked.iter().enumerate() {
        let effect = store::new_id("eff");
        tx.execute(
            "INSERT INTO flow_effects (id, run_id, step_id, item_index, approval_id, state, action,
                                       action_hash, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, 'frozen', ?6, ?7, ?8)",
            params![
                effect,
                job.run_id,
                step.step_id,
                at as i64,
                id,
                go.action.to_string(),
                go.hash,
                now
            ],
        )?;
        items.push(json!({
            "effectId": effect, "stepId": step.step_id, "kind": go.kind, "display": go.display,
            "action": go.action, "actionHash": go.hash,
        }));
        hashed.push((effect, step.step_id.clone(), go.hash.clone()));
    }
    let hash = canon::approval_hash(&id, &job.run_id, &hashed);
    let title = actions::title(asked);
    let can_send_back =
        matches!(&work.def.steps[i].kind, Kind::Ask(ask) if ask.send_back_to.is_some());
    let detail = json!({
        "title": title,
        "items": items,
        "notices": actions::notices(asked.iter().map(|(_, go)| go)),
        "canSendBack": can_send_back,
        "runtimeId": work.run.definition["runsOn"],
    });
    tx.execute(
        "INSERT INTO flow_approvals (id, owner, run_id, step_id, state, hash, detail, created_at,
                                     expires_at)
         VALUES (?1, ?2, ?3, ?4, 'pending', ?5, ?6, ?7, ?8)",
        params![
            id,
            job.owner,
            job.run_id,
            job.step_id,
            hash,
            detail.to_string(),
            now,
            job.expires_at.map(store::stamp)
        ],
    )?;
    // The ledger row drives the push. Title only: what a message says stays on this computer.
    crate::runtime_events::record_user_event(
        &tx,
        &job.owner,
        "approval.requested",
        None,
        &json!({ "approvalId": id, "title": title, "source": "automation" }),
        Some(&format!("flow:approval.requested:{id}")),
    )?;
    tx.commit()?;
    news.push((
        events::APPROVAL_REQUESTED,
        json!({ "approvalId": id, "runId": job.run_id, "title": title }),
    ));
    for (name, data) in news {
        events::emit(&job.owner, name, data);
    }
    Ok((id, title))
}

// ─── Reading one ───────────────────────────────────────────────────────────

/// What [`approval_row`] reads.
pub const APPROVAL: &str = "a.id, a.run_id, a.step_id, a.state, a.hash, a.detail, a.created_at,
    a.expires_at, a.decided_at, a.valid_until, a.note, r.automation_id, r.definition_version,
    r.test, json_extract(r.definition, '$.name')
    FROM flow_approvals a JOIN flow_runs r ON r.id = a.run_id AND r.owner = a.owner";

/// The approval of contract 6.1: the stored detail with what the row itself knows laid over it.
pub fn approval_row(row: &Row<'_>) -> rusqlite::Result<Value> {
    let detail: String = row.get(5)?;
    let mut out = match serde_json::from_str(&detail) {
        Ok(Value::Object(fields)) => fields,
        _ => Map::new(),
    };
    for (i, key) in [
        (0, "id"),
        (1, "runId"),
        (2, "stepId"),
        (3, "state"),
        (4, "hash"),
        (6, "createdAt"),
        (7, "expiresAt"),
        (8, "decidedAt"),
        (9, "validUntil"),
        (10, "note"),
        (11, "automationId"),
        (14, "automationName"),
    ] {
        out.insert(key.into(), json!(row.get::<_, Option<String>>(i)?));
    }
    out.insert("definitionVersion".into(), json!(row.get::<_, i64>(12)?));
    out.insert("test".into(), json!(row.get::<_, bool>(13)?));
    Ok(Value::Object(out))
}

/// Someone else's approval, or none at all, is `not_found`.
pub fn full(db: &DbHandle, owner: &str, id: &str) -> Result<Value> {
    db.connect()?
        .query_row(
            &format!("SELECT {APPROVAL} WHERE a.id = ?1 AND a.owner = ?2"),
            params![id, owner],
            approval_row,
        )
        .optional()?
        .ok_or_else(|| FlowError::new("not_found"))
}

/// The review screen was opened: make the own-phone jobs, name the chats and show what a replay takes
/// from the person's profile. Returns the full approval. The names and those values are only in this
/// answer: they are not stored, so the account's copy doesn't have them.
pub async fn prepare(state: &Arc<AppState>, owner: &str, id: &str) -> Result<Value> {
    let mut approval = full(&state.db, owner, id)?;
    let on_a_phone = approval["items"].as_array().is_some_and(|items| {
        items.iter().any(|item| {
            matches!(
                item["action"]["from"].as_str(),
                Some("my_iphone" | "my_android")
            )
        })
    });
    if on_a_phone && approval["state"] == "pending" {
        phone::prepare(state, owner, &mut approval).await?;
    }
    if approval["state"] == "pending" {
        let conn = state.db.connect()?;
        for item in approval["items"].as_array_mut().into_iter().flatten() {
            if let Some(lines) = replay::profile_lines(&conn, owner, &item["action"])? {
                item["display"]["profile"] = lines;
            }
        }
    }
    Ok(approval)
}

// ─── Answering ─────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decision {
    Approve,
    Reject,
    SendBack,
}

/// The body of `POST /approvals/:id/decision`. The route has already proven it is a person.
#[derive(Debug, Clone)]
pub struct Answer {
    pub decision: Decision,
    pub hash: String,
    pub note: Option<String>,
}

/// Where an answer came from, and when the person gave it.
struct Via<'a> {
    name: &'static str,
    at: DateTime<Utc>,
    /// The one-time id of a queued decision.
    jti: Option<&'a str>,
    /// The phone has just said who every chat in it is.
    named: bool,
}

fn now(name: &'static str) -> Via<'static> {
    Via {
        name,
        at: Utc::now(),
        jti: None,
        named: false,
    }
}

/// A proven person's answer. The same answer again returns the approval as it is. For a yes, the
/// phone is asked once more who its chats are: a chat nobody can name is `recipient_unnamed`. A
/// profile value that changed since is `approval_changed`. No other answer needs either.
pub async fn decide_named(
    state: &Arc<AppState>,
    engine: &Engine,
    owner: &str,
    id: &str,
    answer: &Answer,
) -> Result<Value> {
    let mut named = false;
    if answer.decision == Decision::Approve {
        let asked = full(&state.db, owner, id)?;
        // Anything else is refused, or was answered before, whoever the chats are.
        if asked["state"] == "pending" && asked["hash"] == answer.hash.as_str() {
            replay::profile_unchanged(&state.db.connect()?, owner, &asked)?;
            phone::named(owner, &asked).await?;
            named = true;
        }
    }
    let via = Via {
        named,
        ..now("review")
    };
    settle(&state.db, engine, owner, id, answer, &via)?;
    full(&state.db, owner, id)
}

/// The same without a phone to ask, so never a yes to a chat.
pub fn decide(
    db: &DbHandle,
    engine: &Engine,
    owner: &str,
    id: &str,
    answer: &Answer,
) -> Result<Value> {
    settle(db, engine, owner, id, answer, &now("review"))?;
    full(db, owner, id)
}

/// Don't send, from the Needs you list. It can only say no, so it needs no hash.
pub fn turn_down(db: &DbHandle, engine: &Engine, owner: &str, id: &str) -> Result<()> {
    let answer = Answer {
        decision: Decision::Reject,
        hash: look(db, owner, id)?.hash,
        note: None,
    };
    settle(db, engine, owner, id, &answer, &now("needs_you"))
}

struct Seen {
    run_id: String,
    step_id: String,
    state: String,
    hash: String,
    can_send_back: bool,
}

fn look(db: &DbHandle, owner: &str, id: &str) -> Result<Seen> {
    db.connect()?
        .query_row(
            "SELECT run_id, step_id, state, hash,
                    COALESCE(json_extract(detail, '$.canSendBack'), 0)
             FROM flow_approvals WHERE id = ?1 AND owner = ?2",
            params![id, owner],
            |r| {
                Ok(Seen {
                    run_id: r.get(0)?,
                    step_id: r.get(1)?,
                    state: r.get(2)?,
                    hash: r.get(3)?,
                    can_send_back: r.get(4)?,
                })
            },
        )
        .optional()?
        .ok_or_else(|| FlowError::new("not_found"))
}

/// Saying the same thing twice is fine. Anything else comes too late.
fn answered(seen: &Seen, answer: &Answer) -> Result<()> {
    match (seen.state.as_str(), answer.decision) {
        ("approved", Decision::Approve)
        | ("rejected", Decision::Reject)
        | ("sent_back", Decision::SendBack) => Ok(()),
        ("expired", _) => Err(FlowError::new("approval_expired")),
        _ => Err(FlowError::new("already_resolved")),
    }
}

fn settle(
    db: &DbHandle,
    engine: &Engine,
    owner: &str,
    id: &str,
    answer: &Answer,
    via: &Via<'_>,
) -> Result<()> {
    let seen = look(db, owner, id)?;
    if !constant_time_eq(&answer.hash, &seen.hash) {
        return Err(FlowError::new("approval_changed"));
    }
    if seen.state != "pending" {
        return answered(&seen, answer);
    }
    if answer.decision == Decision::Approve && !via.named && texts_a_chat(db, id)? {
        return Err(FlowError::new("recipient_unnamed"));
    }
    let note = answer.note.as_deref().map(str::trim);
    let note = note.filter(|n| !n.is_empty());
    let (run, step) = (seen.run_id.as_str(), seen.step_id.as_str());
    let record = |tx: &Transaction<'_>| write(tx, owner, id, answer, note, via);
    let done = match answer.decision {
        Decision::Approve => engine.approved(owner, run, step, note, record),
        Decision::Reject => engine.reject(owner, run, step, record),
        Decision::SendBack => match note {
            Some(note) if seen.can_send_back => engine.send_back(owner, run, step, note, record),
            _ => Err(FlowError::new("usage")),
        },
    };
    match done {
        // Somebody answered in the same moment: theirs counts.
        Err(e) if e.code == "already_resolved" => {
            let seen = look(db, owner, id)?;
            if seen.state == "pending" {
                return Err(e);
            }
            answered(&seen, answer)
        }
        other => other,
    }
}

/// Goes by the frozen actions, which are what would go out.
fn texts_a_chat(db: &DbHandle, id: &str) -> Result<bool> {
    Ok(db.connect()?.query_row(
        "SELECT EXISTS (SELECT 1 FROM flow_effects
                        WHERE approval_id = ?1 AND json_extract(action, '$.type') = 'text'
                          AND json_extract(action, '$.chatId') IS NOT NULL)",
        [id],
        |r| r.get(0),
    )?)
}

/// Store an answer. Runs inside the engine's transaction; an error undoes all of it.
fn write(
    tx: &Transaction<'_>,
    owner: &str,
    id: &str,
    answer: &Answer,
    note: Option<&str>,
    via: &Via<'_>,
) -> Result<()> {
    if let Some(jti) = via.jti {
        if !consume(tx, jti, id, Applied::Applied)? {
            return Err(FlowError::new("already_resolved"));
        }
    }
    let (state, hash, detail, expires_at, shown): (String, String, String, Option<String>, bool) =
        tx.query_row(
            "SELECT a.state, a.hash, a.detail, a.expires_at,
                    COALESCE(json_extract(s.detail, '$.approvalId') = a.id, 0)
             FROM flow_approvals a
             JOIN flow_steps s ON s.run_id = a.run_id AND s.step_id = a.step_id
             WHERE a.id = ?1 AND a.owner = ?2",
            params![id, owner],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
        )?;
    if state != "pending" || !shown {
        return Err(FlowError::new("already_resolved"));
    }
    let past = |t: &DateTime<Utc>| *t <= via.at;
    if expires_at
        .as_deref()
        .and_then(store::read_stamp)
        .as_ref()
        .is_some_and(past)
    {
        return Err(FlowError::new("approval_expired"));
    }
    let valid_until = via.at + Duration::hours(VALID_HOURS);
    let yes = answer.decision == Decision::Approve;
    let (effects, to) = match answer.decision {
        Decision::Approve => ("approved", "approved"),
        Decision::Reject => ("cancelled", "rejected"),
        Decision::SendBack => ("cancelled", "sent_back"),
    };
    let frozen = if yes {
        if valid_until <= Utc::now() {
            return Err(FlowError::new("approval_expired"));
        }
        Some(verify(tx, id, &hash, &answer.hash, &detail)?)
    } else {
        None
    };
    let moved = tx.execute(
        "UPDATE flow_effects SET state = ?2, updated_at = ?3
         WHERE approval_id = ?1 AND state = 'frozen'",
        params![id, effects, store::stamp(Utc::now())],
    )?;
    // All or nothing.
    if frozen.is_some_and(|n| n != moved) {
        return Err(FlowError::new("approval_changed"));
    }
    tx.execute(
        "UPDATE flow_approvals
         SET state = ?2, decided_at = ?3, valid_until = ?4, decided_via = ?5, note = ?6
         WHERE id = ?1 AND state = 'pending'",
        params![
            id,
            to,
            store::stamp(via.at),
            yes.then(|| store::stamp(valid_until)),
            via.name,
            note
        ],
    )?;
    Ok(())
}

/// Work every hash out again from the frozen effects: what the person saw, what is stored and what
/// would go out must be one and the same. Returns how many effects there are.
fn verify(tx: &Connection, id: &str, stored: &str, sent: &str, detail: &str) -> Result<usize> {
    let changed = || FlowError::new("approval_changed");
    let mut query = tx.prepare(
        "SELECT id, run_id, step_id, action, action_hash FROM flow_effects
         WHERE approval_id = ?1 AND state = 'frozen'",
    )?;
    let rows = query
        .query_map([id], |r| {
            Ok([r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?])
        })?
        .collect::<rusqlite::Result<Vec<[String; 5]>>>()?;
    let shown: Value = serde_json::from_str(detail).map_err(|_| changed())?;
    let shown = shown["items"].as_array().ok_or_else(changed)?;
    let run_id = match rows.first() {
        Some(row) if rows.len() == shown.len() => row[1].clone(),
        _ => return Err(changed()),
    };
    let mut hashed = Vec::with_capacity(rows.len());
    for item in shown {
        let [effect, run, step, action, hash] = rows
            .iter()
            .find(|row| item["effectId"] == row[0].as_str())
            .ok_or_else(changed)?;
        let action: Value = serde_json::from_str(action).map_err(|_| changed())?;
        let same = *run == run_id
            && item["stepId"] == step.as_str()
            && constant_time_eq(&canon::action_hash(&action), hash)
            && constant_time_eq(&canon::action_hash(&item["action"]), hash);
        if !same {
            return Err(changed());
        }
        hashed.push((effect.clone(), step.clone(), hash.clone()));
    }
    let computed = canon::approval_hash(id, &run_id, &hashed);
    if constant_time_eq(&computed, stored) && constant_time_eq(&computed, sent) {
        Ok(rows.len())
    } else {
        Err(changed())
    }
}

// ─── A decision given while this computer was off (6.5) ────────────────────

/// What a decision token says. B8 has verified its signature, `typ`, `aud` and `sub` first.
#[derive(Debug, Clone)]
pub struct Queued {
    pub jti: String,
    pub approval_id: String,
    pub run_id: String,
    pub answer: Answer,
    pub iat: DateTime<Utc>,
}

/// What is reported back to the account.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Applied {
    Applied,
    Expired,
    RefusedHash,
    RefusedState,
}

impl Applied {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Applied => "applied",
            Self::Expired => "expired",
            Self::RefusedHash => "refused_hash",
            Self::RefusedState => "refused_state",
        }
    }

    fn read(text: &str) -> Self {
        match text {
            "applied" => Self::Applied,
            "expired" => Self::Expired,
            "refused_hash" => Self::RefusedHash,
            _ => Self::RefusedState,
        }
    }
}

/// `false`: this decision was used before.
fn consume(conn: &Connection, jti: &str, id: &str, result: Applied) -> Result<bool> {
    let rows = conn.execute(
        "INSERT OR IGNORE INTO flow_consumed_decisions (jti, approval_id, result, at)
         VALUES (?1, ?2, ?3, ?4)",
        params![jti, id, result.as_str(), store::stamp(Utc::now())],
    )?;
    Ok(rows == 1)
}

fn used(db: &DbHandle, jti: &str) -> Result<Option<Applied>> {
    let result: Option<String> = db
        .connect()?
        .query_row(
            "SELECT result FROM flow_consumed_decisions WHERE jti = ?1",
            [jti],
            |r| r.get(0),
        )
        .optional()?;
    Ok(result.as_deref().map(Applied::read))
}

/// Use a queued decision, once. Used again it does nothing and returns what it did the first time,
/// so a report that got lost can be sent again. `Err` means that nothing was decided and the
/// decision may be tried again. A yes to a text to a chat is refused: whoever gave it saw no name.
/// The question stays open, for an answer with the phone at hand.
pub fn decide_queued(
    db: &DbHandle,
    engine: &Engine,
    owner: &str,
    queued: &Queued,
) -> Result<Applied> {
    if let Some(before) = used(db, &queued.jti)? {
        return Ok(before);
    }
    let via = Via {
        name: "queued",
        // A clock that runs ahead must not make the yes last longer.
        at: queued.iat.min(Utc::now()),
        jti: Some(&queued.jti),
        named: false,
    };
    let id = queued.approval_id.as_str();
    let done = if via.at + Duration::hours(VALID_HOURS) <= Utc::now() {
        Err(FlowError::new("approval_expired"))
    } else {
        look(db, owner, id).and_then(|seen| match seen.state.as_str() {
            _ if seen.run_id != queued.run_id => Err(FlowError::new("not_found")),
            "pending" => settle(db, engine, owner, id, &queued.answer, &via),
            // Answered on this computer already, whatever the answer was.
            _ => Err(FlowError::new("already_resolved")),
        })
    };
    // Another worker may have used the same decision in the meantime.
    if let Some(before) = used(db, &queued.jti)? {
        return Ok(before);
    }
    let result = match done {
        Err(e) if e.code == "internal" => return Err(e),
        Err(e) if e.code == "approval_expired" => Applied::Expired,
        Err(e) if e.code == "approval_changed" => Applied::RefusedHash,
        // `Ok` without a used `jti`: the same answer was given here a moment ago.
        Ok(()) | Err(_) => Applied::RefusedState,
    };
    consume(&db.connect()?, &queued.jti, id, result)?;
    Ok(result)
}
