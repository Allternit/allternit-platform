//! Texts from the person's own iPhone or Android phone, through the jobs of `phone_messages.rs`.
//!
//! The review screen makes the job, which lives 30 minutes; the yes lives 24 hours. A job that ran
//! out before the phone had it is made again under the same yes. One that the phone had is never
//! made again: what became of it is asked for until the job's time is over.

use super::{bad, failed, Sent};
use crate::db::DbHandle;
use crate::flow::engine::Job;
use crate::flow::errors::FlowError;
use crate::flow::store::{self, Result};
use crate::phone_app::{self, PairedPhone};
use crate::phone_messages::{
    self, AppPhone, FlowText, JobState, PhoneRpc, Principal, SendJob, ThreadFacts, ToolError,
    WentOut,
};
use crate::AppState;
use chrono::Utc;
use serde_json::{json, Value};
use std::sync::Arc;
use std::time::Duration;

const LOOK_AGAIN: Duration = Duration::from_secs(15);
const SEND: &str = "device.messages.send.execute";
/// The app that texts is signed in to another account than the computer, or was told none.
const OTHER_ACCOUNT: &str = "other_account";
const OFFLINE: Sent = Sent::NotStarted {
    reason: "phone_offline",
};

/// The phone paired last, whether or not it can be reached now, and how the screen names it. A yes
/// was given for this one: if another one is paired meanwhile, the action is not the same any more.
pub(super) fn paired(db: &DbHandle, owner: &str, from: &str) -> Result<(PairedPhone, String)> {
    let (platform, name) = match from {
        "my_android" => ("android", "Your Android phone"),
        _ => ("ios", "Your iPhone"),
    };
    let paired = phone_app::paired_phones(db, owner)?;
    let phone = paired
        .into_iter()
        .find(|p| p.platform.as_str() == platform)
        .ok_or_else(|| {
            let message = format!("{name} isn't connected to this computer. Connect it first.");
            bad("step_failed", message)
        })?;
    let label = match phone.name.as_deref().filter(|n| !n.trim().is_empty()) {
        Some(given) => format!("{name} ({given})"),
        None => name.to_string(),
    };
    Ok((phone, label))
}

pub(super) fn sender(state: &Arc<AppState>, owner: &str, from: &str) -> Result<super::Sender> {
    let (phone, label) = paired(&state.db, owner, from)?;
    Ok(super::Sender {
        id: phone.id,
        label,
    })
}

pub(super) fn allowed(state: &Arc<AppState>, job: &Job, action: &Value) -> Result<()> {
    if !phone_messages::enabled_for(&job.owner) {
        return Err(FlowError::new("not_available"));
    }
    let who = principal(&job.automation_id);
    phone_messages::flow_text_allowed(&state.db, &wanted(&job.owner, &who, "", action))
        .map_err(|e| bad("step_failed", said(&e)))
}

/// A task has one name on the phone, so a chat is shared with it once and not with each run.
pub(super) fn principal(automation_id: &str) -> Principal {
    Principal::Workflow(automation_id.to_string())
}

fn wanted<'a>(
    owner: &'a str,
    principal: &'a Principal,
    effect_id: &'a str,
    action: &'a Value,
) -> FlowText<'a> {
    FlowText {
        owner,
        phone_id: action["phoneId"].as_str().unwrap_or_default(),
        principal,
        effect_id,
        to: action["to"].as_str(),
        chat_id: action["chatId"].as_str(),
        body: action["body"].as_str().unwrap_or_default(),
    }
}

/// What the phone says about a chat. A typed number needs no chat.
async fn facts(
    phone: &AppPhone,
    text: &FlowText<'_>,
) -> std::result::Result<ThreadFacts, ToolError> {
    match text.chat_id {
        Some(chat) => phone_messages::thread_facts(phone, &text.principal.as_string(), chat).await,
        None => Ok(ThreadFacts::typed_number()),
    }
}

/// The job for one item of an opened review. Sending makes it later if this can't. Also what the
/// phone calls the chat, so the person reads who gets the text; a typed number has no such name.
pub(super) async fn prepare(
    state: &Arc<AppState>,
    owner: &str,
    automation_id: &str,
    effect_id: &str,
    action: &Value,
) -> std::result::Result<Option<String>, ToolError> {
    let who = principal(automation_id);
    let text = wanted(owner, &who, effect_id, action);
    let phone = app(owner, action);
    let thread = facts(&phone, &text).await?;
    if let Err(e) = phone_messages::flow_job(&state.db, &text, &thread, Utc::now()) {
        no_job(effect_id, &e);
    }
    let name = thread
        .title
        .filter(|t| text.chat_id.is_some() && !t.trim().is_empty());
    Ok(name.map(|t| {
        if thread.is_group {
            format!("{t} (group chat)")
        } else {
            t
        }
    }))
}

pub(super) fn no_job(effect: &str, e: &ToolError) {
    tracing::info!(
        effect,
        code = e.code,
        "no job for an own-phone text yet; sending makes it"
    );
}

fn app(owner: &str, action: &Value) -> AppPhone {
    AppPhone {
        account: owner.to_string(),
        phone_id: action["phoneId"].as_str().unwrap_or_default().to_string(),
    }
}

pub(super) async fn text(
    state: &Arc<AppState>,
    job: &Job,
    effect_id: &str,
    action: &Value,
    external_ref: Option<&str>,
) -> Result<Sent> {
    if let Some(id) = external_ref {
        return Ok(look(state, &job.owner, action, id).await);
    }
    if let Err(e) = allowed(state, job, action) {
        return Ok(failed(e.code, &e.message));
    }
    let phone = app(&job.owner, action);
    if phone.ready(SEND).await.is_err() {
        return Ok(OFFLINE);
    }
    let who = principal(&job.automation_id);
    let text = wanted(&job.owner, &who, effect_id, action);
    let thread = match facts(&phone, &text).await {
        Ok(thread) => thread,
        Err(e) => return Ok(not_begun(&e)),
    };
    let made = phone_messages::flow_job(&state.db, &text, &thread, Utc::now());
    let made = match made {
        Ok(made) => made,
        Err(e) => return Ok(not_begun(&e)),
    };
    // Someone called it off, or it was already with the phone.
    if !made.state.before_dispatch() {
        return Ok(how(&made));
    }
    let now = Utc::now();
    match phone_messages::dispatch_flow(&state.db, &phone, &text, &made.id, now).await {
        Ok(done) if done.state.before_dispatch() => Ok(OFFLINE),
        Ok(done) => Ok(how(&done)),
        // It says so before the phone gets anything, but a lost answer looks the same from here.
        Err(e) if e.code == "internal" => Ok(Sent::Unknown),
        Err(e) => Ok(not_begun(&e)),
    }
}

/// Nothing was handed to the phone.
fn not_begun(e: &ToolError) -> Sent {
    match e.code {
        "device_offline" | "device_access_off" | "stale_data" | "expired" => OFFLINE,
        // Five an hour to one person: the rest go out when there is room again.
        "rate_limited" => Sent::NotStarted { reason: "event" },
        _ => failed("step_failed", &said(e)),
    }
}

/// How a job that left this computer stands.
fn how(job: &SendJob) -> Sent {
    match job.state {
        JobState::SubmittedToOs | JobState::ConfirmedSent => went_out(&job.id),
        JobState::Cancelled => failed("step_failed", "This text was called off on the phone."),
        JobState::Failed if job.evidence["phone_error"] == OTHER_ACCOUNT => failed(
            "step_failed",
            "Allternit on your phone is signed in to another account than this computer. Sign in \
             to the same account there, then try again. Nothing was sent.",
        ),
        JobState::Failed => failed("step_failed", "The phone didn't send this text."),
        JobState::Executing | JobState::Unknown => Sent::Going {
            external_ref: job.id.clone(),
            check_after: LOOK_AGAIN,
        },
        _ => OFFLINE,
    }
}

fn went_out(job_id: &str) -> Sent {
    Sent::Sent {
        external_ref: Some(job_id.to_string()),
        result: json!({ "status": "sent", "sentAt": store::stamp(Utc::now()) }),
    }
}

/// The phone had this job and hasn't said what became of it.
pub(super) async fn look(state: &Arc<AppState>, owner: &str, action: &Value, job_id: &str) -> Sent {
    let phone = app(owner, action);
    match phone_messages::flow_status(&state.db, &phone, owner, job_id, Utc::now()).await {
        Ok(WentOut::Yes) => went_out(job_id),
        Ok(WentOut::No) => failed("step_failed", "The phone didn't send this text."),
        Ok(WentOut::NeverKnown) => Sent::Unknown,
        Ok(WentOut::NotYetKnown) | Err(_) => Sent::Going {
            external_ref: job_id.to_string(),
            check_after: LOOK_AGAIN,
        },
    }
}

/// The first message that came in from this chat or number after `since`, as `(text, when)`.
/// `None` too when the phone can't be asked now.
pub(super) async fn reply(
    job: &Job,
    action: &Value,
    since: chrono::DateTime<Utc>,
) -> Option<(String, String)> {
    let chat = match (action["chatId"].as_str(), action["to"].as_str()) {
        (Some(chat), _) => chat.to_string(),
        (None, to) => phone_messages::typed_conversation(to?),
    };
    let ask = json!({
        "principal": principal(&job.automation_id).as_string(),
        "conversation_id": chat, "limit": 50,
    });
    let phone = app(&job.owner, action);
    let answer = phone.call("device.messages.read", ask).await.ok()?;
    let messages = answer["result"]["messages"].as_array()?;
    messages
        .iter()
        .filter(|m| m["from_me"] == false)
        .filter_map(|m| {
            let at = store::read_stamp(m["date"].as_str()?)?;
            Some((at, m["body"].as_str().unwrap_or_default().to_string()))
        })
        .filter(|(at, _)| *at > since)
        .min_by_key(|(at, _)| *at)
        .map(|(at, text)| (text, store::stamp(at)))
}

fn said(e: &ToolError) -> String {
    match e.code {
        "permission_denied" => {
            "Share this chat with this task in Allternit on your phone first.".into()
        }
        _ => e.message.clone(),
    }
}
