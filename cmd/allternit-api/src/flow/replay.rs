//! Replays (contract section 5 and the `replay-jobs` routes). Step B6 fills this in.
//!
//! `run` puts a `flow_replay_jobs` row there for the Desktop window and returns `Waiting`
//! `desktop_closed` until it is claimed, then until `report` ends it. The engine calls `run` again
//! on every check, so it must find its own job by run, step and attempt instead of adding another.
//! `claim`, `log` and `report` are the Desktop's side; only the claimer may use the last two.

use super::engine::{Job, Outcome};
use super::errors::FlowError;
use super::store::Result;
use super::types::ReplayStep;
use crate::AppState;
use rusqlite::params;
use serde_json::Value;
use std::sync::Arc;

/// Done: `{vars, log, receiptHash}`.
pub async fn run(state: &Arc<AppState>, job: &Job, step: &ReplayStep) -> Result<Outcome> {
    let _ = (state, job, step);
    Err(FlowError::new("not_available"))
}

/// Returns `{job, leaseUntil}`; a second claim is `already_claimed`.
pub async fn claim(
    state: &Arc<AppState>,
    owner: &str,
    job_id: &str,
    device_id: &str,
) -> Result<Value> {
    let _ = device_id;
    known(state, owner, job_id)?;
    Err(FlowError::new("not_available"))
}

/// `entry` is `{index, action, ok, detail?, unsafe}`.
pub async fn log(state: &Arc<AppState>, owner: &str, job_id: &str, entry: &Value) -> Result<()> {
    let _ = entry;
    known(state, owner, job_id)?;
    Err(FlowError::new("not_available"))
}

/// `result` is `{ok, vars?, receiptHash, error?}`. Returns `{job}`.
pub async fn report(
    state: &Arc<AppState>,
    owner: &str,
    job_id: &str,
    result: &Value,
) -> Result<Value> {
    let _ = result;
    known(state, owner, job_id)?;
    Err(FlowError::new("not_available"))
}

/// Someone else's job, or none at all, is `not_found`.
fn known(state: &AppState, owner: &str, job_id: &str) -> Result<()> {
    let found: bool = state.db.connect()?.query_row(
        "SELECT EXISTS (SELECT 1 FROM flow_replay_jobs WHERE id = ?1 AND owner = ?2)",
        params![job_id, owner],
        |r| r.get(0),
    )?;
    if found {
        Ok(())
    } else {
        Err(FlowError::new("not_found"))
    }
}
