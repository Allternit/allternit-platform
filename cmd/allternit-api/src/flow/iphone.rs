//! iPhone actions and shortcuts (contract section 5). Step B5 fills this in.
//!
//! `run` decides by itself whether the action asks first: then it returns `NeedsYou` with an
//! approval from `effects.rs` and is called again with `job.approved`. A phone that is locked or
//! away is `Waiting` `phone_offline`. A shortcut that fetched its request and gave no answer is
//! `Unknown`, never `shortcut_missing`. A failed write must not be `retryable`.
//! The engine treats a run that is cut off by the time limit as `Unknown`.

use super::engine::{Job, Outcome};
use super::errors::FlowError;
use super::store::Result;
use super::types::IphoneStep;
use crate::AppState;
use std::sync::Arc;

/// Done: `{output}`.
pub async fn run(state: &Arc<AppState>, job: &Job, step: &IphoneStep) -> Result<Outcome> {
    let _ = (state, job, step);
    Err(FlowError::new("not_available"))
}
