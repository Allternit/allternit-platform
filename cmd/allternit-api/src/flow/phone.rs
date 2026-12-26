//! Texts, calls and replies (contract section 5). Step B4 fills this in.
//!
//! `text` and `call` do one frozen action, exactly as approved. `effects.rs` is the only caller:
//! it has already claimed the effect (`sending`) and it records the answer. Neither may ask for a
//! second yes, and neither may try again after `Unknown`. `replies` serves `wait` for a reply.
//!
//! An `Err` from `text` or `call` counts as `Unknown`, because it says nothing about what left:
//! return `NotStarted` or `Failed` when that is certain. Only `not_available` means "never began".
//!
//! Before that, `sender` and `allowed` serve the question to the person, and `prepare` the opened
//! review screen. A call that was still going when its run was stopped is ended with
//! `effects::settle`.

use super::engine::{Job, Outcome};
use super::errors::FlowError;
use super::store::Result;
use super::types::Kind;
use crate::AppState;
use serde_json::Value;
use std::sync::Arc;
use std::time::Duration;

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
    let _ = (state, owner, kind);
    Err(FlowError::new("not_available"))
}

/// Everything that can refuse a text or call before the person is asked: consent, STOP, carrier
/// registration, a draft-only bot, blocked autonomy. It only refuses: it never asks and never
/// lets one go out without the approval that follows. `text` and `call` check again.
pub async fn allowed(state: &Arc<AppState>, job: &Job, action: &Value) -> Result<()> {
    let _ = (state, job, action);
    Err(FlowError::new("not_available"))
}

/// The review screen of an approval with own-phone texts was opened: make their 30-minute jobs.
/// Called again each time it is opened. `approval` is the full one of contract 6.1.
pub async fn prepare(state: &Arc<AppState>, owner: &str, approval: &Value) -> Result<()> {
    let _ = (state, owner, approval);
    Err(FlowError::new("not_available"))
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
    let _ = (state, job, effect_id, action, external_ref);
    Err(FlowError::new("not_available"))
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
    let _ = (state, job, effect_id, action, external_ref);
    Err(FlowError::new("not_available"))
}

/// The run was stopped during a call.
pub async fn hang_up(state: &Arc<AppState>, owner: &str, external_ref: &str) -> Result<()> {
    let _ = (state, owner, external_ref);
    Err(FlowError::new("not_available"))
}

/// Done with `{timedOut, replied, replies, unreplied}`, or `Waiting` with that as `partial`.
pub async fn replies(state: &Arc<AppState>, job: &Job, of_step: &str) -> Result<Outcome> {
    let _ = (state, job, of_step);
    Err(FlowError::new("not_available"))
}
