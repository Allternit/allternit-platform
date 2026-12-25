//! Automatic starts (contract section 2.2). Step B8 fills this in.
//!
//! `arm` works out `flow_definitions.next_run_at` after a save (`store::update` clears it).
//! `fire_due` starts the timed tasks whose time has come, `fire_event` those that listen for an
//! event. Both go through `Engine::start_run` with a key made of the due time or the event's own
//! id, so the same moment or event never starts two runs. Only the `runsOn` computer fires.

use super::engine::Engine;
use super::errors::FlowError;
use super::store::Result;
use crate::AppState;
use serde_json::Value;
use std::sync::Arc;

#[derive(Debug, Clone)]
pub struct Happened {
    pub owner: String,
    /// `allternit`, `app`, `github`, `webhook` or `iphone`.
    pub source: String,
    pub event: String,
    /// The sender's id for this one event.
    pub event_id: String,
    /// Untrusted; `{{start.*}}` reads it.
    pub data: Value,
}

pub async fn arm(state: &Arc<AppState>, owner: &str, automation_id: &str) -> Result<()> {
    let _ = (state, owner, automation_id);
    Err(FlowError::new("not_available"))
}

/// Returns the ids of the runs it started.
pub async fn fire_due(state: &Arc<AppState>, engine: &Engine) -> Result<Vec<String>> {
    let _ = (state, engine);
    Err(FlowError::new("not_available"))
}

/// Returns the ids of the runs it started.
pub async fn fire_event(
    state: &Arc<AppState>,
    engine: &Engine,
    event: &Happened,
) -> Result<Vec<String>> {
    let _ = (state, engine, event);
    Err(FlowError::new("not_available"))
}
