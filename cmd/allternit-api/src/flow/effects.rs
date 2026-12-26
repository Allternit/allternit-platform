//! Approvals and effects (contract sections 4.3 and 6). Step B3 fills this in.
//!
//! `request_approval` freezes one `flow_effects` row per item, opens one approval and returns
//! `NeedsYou { reason: "approval", approval_id }`. An item that already went out in this run (same
//! step, same action hash, effect `sent`) is not frozen again when a failed step asks once more;
//! `send` counts it as sent. `decide` hands the writing of a person's answer to `Engine::approved`,
//! `Engine::send_back` or `Engine::reject` as `record`: answer and next move are one transaction.
//! `send` moves each effect `approved` -> `sending` with one conditional update and hands it to
//! `phone.rs` or the app. It must skip effects already `sent`, because it is called again after a
//! wait, a restart, and after a person settled an unknown one. It stops at the first unknown one.
//! Until then nothing can be approved, so nothing can be sent.

use super::engine::{Covered, Engine, Item, Job, Outcome};
use super::errors::FlowError;
use super::store::Result;
use crate::AppState;
use rusqlite::params;
use serde_json::Value;
use std::sync::Arc;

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

pub async fn request_approval(
    state: &Arc<AppState>,
    job: &Job,
    covered: &[Covered],
) -> Result<Outcome> {
    let _ = (state, job, covered);
    Err(FlowError::new("not_available"))
}

/// `each`: the step has a `forEach`, so its result is `{items: […]}`.
pub async fn send(state: &Arc<AppState>, job: &Job, items: &[Item], each: bool) -> Result<Outcome> {
    let _ = (state, job, items, each);
    Err(FlowError::new("not_available"))
}

/// The review screen was opened: make the own-phone jobs. Returns the full approval.
pub async fn prepare(state: &Arc<AppState>, owner: &str, approval_id: &str) -> Result<Value> {
    known(state, owner, approval_id)?;
    Err(FlowError::new("not_available"))
}

/// Returns the full approval.
pub async fn decide(
    state: &Arc<AppState>,
    engine: &Engine,
    owner: &str,
    approval_id: &str,
    answer: &Answer,
) -> Result<Value> {
    let _ = (engine, answer);
    known(state, owner, approval_id)?;
    Err(FlowError::new("not_available"))
}

/// Someone else's approval, or none at all, is `not_found`.
fn known(state: &AppState, owner: &str, approval_id: &str) -> Result<()> {
    let found: bool = state.db.connect()?.query_row(
        "SELECT EXISTS (SELECT 1 FROM flow_approvals WHERE id = ?1 AND owner = ?2)",
        params![approval_id, owner],
        |r| r.get(0),
    )?;
    if found {
        Ok(())
    } else {
        Err(FlowError::new("not_found"))
    }
}
