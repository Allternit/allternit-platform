//! Texts, calls and replies (contract section 5). Step B4 fills this in.
//!
//! `text` and `call` do one frozen action, exactly as approved. `effects.rs` is the only caller:
//! it has already claimed the effect (`sending`) and it records the answer. Neither may ask for a
//! second yes, and neither may try again after `Unknown`. `replies` serves `wait` for a reply.

use super::engine::{Job, Outcome};
use super::errors::FlowError;
use super::store::Result;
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
    /// Handed over and still going on, like a call: ask again with `external_ref`.
    Going {
        external_ref: String,
        check_after: Duration,
    },
    /// Certain that nothing left this computer: the effect goes back to `approved`.
    NotStarted {
        reason: &'static str,
    },
    Failed {
        code: &'static str,
        message: String,
    },
    Unknown,
}

/// `action` is the text action of contract 6.1.
pub async fn text(
    state: &Arc<AppState>,
    job: &Job,
    effect_id: &str,
    action: &Value,
) -> Result<Sent> {
    let _ = (state, job, effect_id, action);
    Err(FlowError::new("not_available"))
}

/// `action` is the call action of contract 6.1. `external_ref`: a call that was `Going`.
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
