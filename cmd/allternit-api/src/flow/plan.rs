//! `plan` steps: one Gizzi Code session plans, then runs its helpers (contract section 2.3).
//! Step B6 fills this in. `run` reports its session through `on_session` before the first turn and
//! ends it when that returns `false`. `step.goal` holds marked data, so the prompt must carry
//! `refs::DATA_NOTE`. Helpers get read-only app tools only. At most `step.max_helpers` helpers and
//! `step.max_minutes` minutes.

use super::engine::{Job, OnSession, Outcome};
use super::errors::FlowError;
use super::store::Result;
use super::types::PlanStep;
use crate::AppState;
use std::sync::Arc;

/// Done: `{plan: […], result}`.
pub async fn run(
    state: &Arc<AppState>,
    job: &Job,
    step: &PlanStep,
    on_session: OnSession<'_>,
) -> Result<Outcome> {
    let _ = (state, job, step, on_session);
    Err(FlowError::new("not_available"))
}
