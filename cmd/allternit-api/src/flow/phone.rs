//! Texts, calls and replies (contract section 5).
//!
//! `text` and `call` do one frozen action, exactly as approved. `effects.rs` is the only caller:
//! it has already claimed the effect (`sending`) and it records the answer. Neither may ask for a
//! second yes, and neither may try again after `Unknown`. `replies` serves `wait` for a reply.
//!
//! An `Err` from `text` or `call` counts as `Unknown`, because it says nothing about what left:
//! return `NotStarted` or `Failed` when that is certain. Only `not_available` means "never began".
//!
//! Before that, `sender` and `allowed` serve the question to the person, and `prepare` the opened
//! review screen. `see_out` ends a call that was still going when its run was stopped and writes its
//! real ending with `effects::settle`.
//!
//! What goes out comes from the number or phone in the approved action, never from whatever the
//! default is by then: `actions::of` asks `sender` again, and a different answer is a different
//! action, which nobody approved.

use super::effects;
use super::engine::{Job, Outcome};
use super::errors::FlowError;
use super::store::{self, Result};
use super::types::Kind;
use crate::channel_gateway::SendOutcome;
use crate::channel_phone::PhoneNumber;
use crate::channel_transports::HttpSend;
use crate::db::DbHandle;
use crate::phone_messages::{self, AppPhone};
use crate::phone_outbound::{self, OutError};
use crate::AppState;
use chrono::{TimeDelta, Utc};
use rusqlite::params;
use serde_json::{json, Value};
use std::sync::Arc;
use std::time::Duration;
use tokio::task::JoinSet;

mod call;
mod own;
mod replies;
#[cfg(test)]
mod tests;

/// How one outside action ended.
#[derive(Debug, Clone, PartialEq)]
pub enum Sent {
    /// `result` is the step result for this recipient.
    Sent {
        external_ref: Option<String>,
        result: Value,
    },
    /// Handed over and still going on, like a call: ask again with `external_ref`. Only `text` and
    /// `call` may say so.
    Going {
        external_ref: String,
        check_after: Duration,
    },
    /// Certain that nothing left this computer: the effect goes back to `approved`. `reason` is
    /// `sign_in` (the person has to connect it again), a `waiting.reason` of contract 4.2, or
    /// anything else for "not reached, try again soon".
    NotStarted {
        reason: &'static str,
    },
    Failed {
        code: &'static str,
        message: String,
    },
    Unknown,
}

/// The number or phone a text or call goes out from: it is part of the action a person approves.
#[derive(Debug, Clone, PartialEq)]
pub struct Sender {
    /// `numberId` or `phoneId` of contract 6.1.
    pub id: String,
    /// `display.fromLabel`, like "Your Allternit number +1 612 555 0100".
    pub label: String,
}

/// Must give the same id every time for the same step: the action's hash holds it.
pub async fn sender(state: &Arc<AppState>, owner: &str, kind: &Kind) -> Result<Sender> {
    let bot = match kind {
        Kind::Text(step) if step.from != BOT_NUMBER => {
            return own::sender(state, owner, &step.from)
        }
        Kind::Text(step) => step.bot_id.as_deref(),
        Kind::Call(step) => Some(step.from_bot.as_str()),
        _ => return Err(FlowError::new("internal")),
    };
    // Without a bot, "the only number there is" would be a guess.
    let bot = bot.ok_or_else(|| FlowError::new("bad_reference"))?;
    let from = phone_outbound::pick_number(&state.db, owner, Some(bot), None);
    let from = from.map_err(|e| bad("step_failed", e.sentence()))?;
    Ok(Sender {
        label: format!("Your Allternit number {}", from.e164),
        id: from.number_id,
    })
}

/// The person's own phone (`my_iphone` or `my_android`) and how the screen names it. Actions on an
/// iPhone go to the same one as texts from it.
pub(super) fn own_phone(
    db: &DbHandle,
    owner: &str,
    from: &str,
) -> Result<(crate::phone_app::PairedPhone, String)> {
    own::paired(db, owner, from)
}

/// Everything that can refuse a text or call before the person is asked: consent, STOP, carrier
/// registration, a draft-only bot, blocked autonomy. It only refuses: it never asks and never
/// lets one go out without the approval that follows. `text` and `call` check again.
pub async fn allowed(state: &Arc<AppState>, job: &Job, action: &Value) -> Result<()> {
    let channel = match action["type"].as_str() {
        Some("call") => "call",
        _ if action["from"] != BOT_NUMBER => return own::allowed(state, job, action),
        _ => "sms",
    };
    let words = if channel == "call" { "purpose" } else { "body" };
    let to = action["to"].as_str().unwrap_or_default();
    let refused = |e: OutError| bad(code(&e), sentence(&e));
    let from = number(&state.db, &job.owner, action).map_err(refused)?;
    let words = action[words].as_str().unwrap_or_default();
    if let Some(Sent::Failed { code, message }) =
        stopped_by_rules(&state.db, &from, channel, to, words)
    {
        return Err(bad(code, message));
    }
    phone_outbound::may_reach(&state.db, http(), &from, to, channel)
        .await
        .map_err(refused)
}

/// The review screen of an approval with own-phone texts was opened: make their 30-minute jobs.
/// Called again each time it is opened. `approval` is the full one of contract 6.1. A phone that is
/// away doesn't keep the screen shut: `text` makes the job that is missing.
///
/// A chat is only an id until its phone says who it is. That name goes on the answer for this screen
/// and is not stored, so it isn't in the copy the cloud keeps. Without it the chat stays nameless,
/// even if the task's own list has a name for it: nobody can say yes to that one. The approval of a
/// test gets its names and no jobs.
pub async fn prepare(state: &Arc<AppState>, owner: &str, approval: &mut Value) -> Result<()> {
    let test = approval["test"] == true;
    let automation = approval["automationId"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    for item in approval["items"].as_array_mut().into_iter().flatten() {
        let action = &item["action"];
        if action["type"] != "text" || action["from"] == BOT_NUMBER {
            continue;
        }
        let effect = item["effectId"].as_str().unwrap_or_default();
        let name = if test {
            chat_name(owner, &automation, action).await
        } else {
            let found = own::prepare(state, owner, &automation, effect, action).await;
            found.unwrap_or_else(|e| {
                own::no_job(effect, &e);
                None
            })
        };
        if !to_a_chat(action) {
            continue;
        }
        let address = action["chatId"].clone();
        item["display"]["recipients"] = match name {
            Some(name) => json!([{ "name": name, "address": address }]),
            None => json!([{ "address": address }]),
        };
    }
    Ok(())
}

/// Whether this action texts a chat, which is only an id to everyone but the phone.
fn to_a_chat(action: &Value) -> bool {
    action["type"] == "text" && !action["chatId"].is_null()
}

/// Asked again for a yes: the phone must still say who every chat in this approval is.
pub(super) async fn named(owner: &str, approval: &Value) -> Result<()> {
    let automation = approval["automationId"].as_str().unwrap_or_default();
    let mut known: Vec<(&Value, &Value)> = Vec::new();
    for item in approval["items"].as_array().into_iter().flatten() {
        let action = &item["action"];
        let chat = (&action["phoneId"], &action["chatId"]);
        if !to_a_chat(action) || known.contains(&chat) {
            continue;
        }
        if chat_name(owner, automation, action).await.is_none() {
            return Err(FlowError::new("recipient_unnamed"));
        }
        known.push(chat);
    }
    Ok(())
}

/// What the phone calls the chat of this action, if it can be asked now and the chat is shared with
/// this task. Makes no job.
async fn chat_name(owner: &str, automation_id: &str, action: &Value) -> Option<String> {
    let chat = action["chatId"].as_str()?;
    let phone = AppPhone {
        account: owner.to_string(),
        phone_id: action["phoneId"].as_str()?.to_string(),
    };
    let who = own::principal(automation_id).as_string();
    let asked = phone_messages::thread_facts(&phone, &who, chat).await;
    let thread = asked.ok().filter(|t| t.shared)?;
    let title = thread.title.filter(|t| !t.trim().is_empty())?;
    Some(if thread.is_group {
        format!("{title} (group chat)")
    } else {
        title
    })
}

/// `action` is the text action of contract 6.1. `external_ref`: a text that was `Going`; then only
/// ask how it ended.
pub async fn text(
    state: &Arc<AppState>,
    job: &Job,
    effect_id: &str,
    action: &Value,
    external_ref: Option<&str>,
) -> Result<Sent> {
    if action["from"] != BOT_NUMBER {
        return own::text(state, job, effect_id, action, external_ref).await;
    }
    let db = &state.db;
    let (to, body) = (
        action["to"].as_str().unwrap_or_default(),
        action["body"].as_str().unwrap_or_default(),
    );
    let from = match number(db, &job.owner, action) {
        Ok(from) => from,
        Err(e) => return Ok(refused(&e)),
    };
    if let Some(end) = stopped_by_rules(db, &from, "sms", to, body) {
        return Ok(end);
    }
    let runtime = phone_outbound::runtime(state);
    let end = phone_outbound::text_approved(db, &runtime, http(), &from, to, body, effect_id).await;
    let sent = |id: Option<String>| Sent::Sent {
        external_ref: id,
        result: json!({ "status": "sent", "sentAt": store::stamp(Utc::now()) }),
    };
    Ok(match end {
        Ok(SendOutcome::Sent { remote_id, .. }) => sent(Some(remote_id)),
        // This effect had been sent before.
        Ok(SendOutcome::Replay { state, remote_id }) if state == "confirmed" => sent(remote_id),
        // Nothing was posted, and the same key can't post twice.
        Ok(SendOutcome::RateLimited { .. }) => Sent::NotStarted { reason: "event" },
        Ok(_) => Sent::Unknown,
        Err(e) => refused(&e),
    })
}

/// `action` is the call action of contract 6.1. `external_ref`: a call that was `Going`; then only
/// ask how it is.
pub async fn call(
    state: &Arc<AppState>,
    job: &Job,
    effect_id: &str,
    action: &Value,
    external_ref: Option<&str>,
) -> Result<Sent> {
    call::act(state, job, effect_id, action, external_ref).await
}

/// Done with `{timedOut, replied, replies, unreplied}`, or `Waiting` with that as `partial`.
pub async fn replies(state: &Arc<AppState>, job: &Job, of_step: &str) -> Result<Outcome> {
    replies::look(state, job, of_step).await
}

/// Nothing looks at what this run still has going on: hang its calls up, and write down how each of
/// them really ended. Returns when all have ended, or when that can't be known any more.
pub async fn see_out(state: &Arc<AppState>, owner: &str, run_id: &str) {
    let going = match going(&state.db, owner, run_id) {
        Ok(going) => going,
        Err(e) => {
            tracing::warn!(run_id, code = e.code, "could not look for calls to end");
            return;
        }
    };
    let mut all = JoinSet::new();
    for one in going {
        let (state, owner) = (state.clone(), owner.to_string());
        all.spawn(async move { see_one_out(&state, &owner, &one).await });
    }
    while all.join_next().await.is_some() {}
}

struct GoingOn {
    effect_id: String,
    action: Value,
    external_ref: String,
}

/// Also what was just given up on: its call may still be going.
fn going(db: &DbHandle, owner: &str, run_id: &str) -> Result<Vec<GoingOn>> {
    let conn = db.connect()?;
    let mut query = conn.prepare(
        "SELECT e.id, e.action, e.external_ref FROM flow_effects e
         JOIN flow_runs r ON r.id = e.run_id
         WHERE e.run_id = ?1 AND r.owner = ?2 AND e.external_ref IS NOT NULL
           AND e.state IN ('sending', 'result_unknown')
           AND json_extract(e.action, '$.type') IN ('text', 'call')",
    )?;
    let rows = query
        .query_map(params![run_id, owner], |r| {
            Ok(GoingOn {
                effect_id: r.get(0)?,
                action: serde_json::from_str(&r.get::<_, String>(1)?).unwrap_or(Value::Null),
                external_ref: r.get(2)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

async fn see_one_out(state: &Arc<AppState>, owner: &str, going: &GoingOn) {
    let (id, action, external_ref) = (&going.effect_id, &going.action, &going.external_ref);
    let is_call = action["type"] == "call";
    if is_call && call::dialing(external_ref) {
        // The work that is dialing it sees that the run has ended, and comes here by itself.
        return;
    }
    let until = Utc::now() + LONGEST;
    while Utc::now() < until {
        let end = if is_call {
            call::look(state, owner, id, action, external_ref, true).await
        } else {
            Ok(own::look(state, owner, action, external_ref).await)
        };
        match end {
            Ok(Sent::Going { check_after, .. }) => {
                tokio::time::sleep(check_after.min(OFTEN)).await;
            }
            Ok(end) => match effects::settle(&state.db, id, &end) {
                Ok(_) => return,
                Err(_) => tokio::time::sleep(OFTEN).await,
            },
            Err(_) => tokio::time::sleep(OFTEN).await,
        }
    }
}

// ─── Shared by the parts ───────────────────────────────────────────────────

const BOT_NUMBER: &str = "bot_number";
/// How often a call that is being ended is looked at.
const OFTEN: Duration = Duration::from_secs(3);
/// More than the longest call, or the longest job on a phone, can take.
const LONGEST: TimeDelta = TimeDelta::minutes(40);

/// The way to Allternit's servers. Tests put a stand-in here, and only here.
#[cfg(not(test))]
fn http() -> Arc<dyn HttpSend> {
    Arc::new(crate::channel_transports::ReqwestSend)
}

#[cfg(test)]
fn http() -> Arc<dyn HttpSend> {
    Arc::new(tests::Cloud)
}

fn bad(code: &str, message: String) -> FlowError {
    FlowError {
        message,
        ..FlowError::new(code)
    }
}

fn failed(code: &'static str, message: &str) -> Sent {
    Sent::Failed {
        code,
        message: message.to_string(),
    }
}

/// The very number in the action, if it is still this person's and still belongs to its bot.
fn number(
    db: &DbHandle,
    owner: &str,
    action: &Value,
) -> std::result::Result<PhoneNumber, OutError> {
    let id = action["numberId"].as_str().filter(|id| !id.is_empty());
    let id = id.ok_or_else(|| OutError::NotFound("This step has no phone number.".into()))?;
    phone_outbound::pick_number(db, owner, action["botId"].as_str(), Some(id))
}

/// What the person set for this bot: blocked, or drafts only. That it should ask first is no
/// reason here, because it has.
fn stopped_by_rules(
    db: &DbHandle,
    from: &PhoneNumber,
    channel: &str,
    to: &str,
    words: &str,
) -> Option<Sent> {
    let (draft_only, why) = phone_outbound::blocked(db, from, channel, to, words)?;
    Some(if draft_only {
        failed("draft_only", super::errors::message("draft_only"))
    } else {
        failed("step_failed", &why)
    })
}

/// The code of contract section 13.
fn code(e: &OutError) -> &'static str {
    match e {
        OutError::NoConsent(_) | OutError::NoTextConsent(_) => "no_consent",
        OutError::OptedOut(_) => "opted_out",
        OutError::NotActive => "sms_not_active",
        _ => "step_failed",
    }
}

fn sentence(e: &OutError) -> String {
    match code(e) {
        "step_failed" => e.sentence(),
        code => super::errors::message(code).to_string(),
    }
}

fn refused(e: &OutError) -> Sent {
    failed(code(e), &sentence(e))
}
