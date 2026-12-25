//! Copies between this computer and the account (contract sections 3 and 6.5). Step B8 fills this
//! in. `push` runs after a local save, delete or run change and must never fail the save itself:
//! the caller logs the error. `pull` runs on reconnect and every 60 seconds; it applies account
//! changes by version and queued decisions through `effects::decide`'s checks.
//! Signed out, both do nothing useful and definitions stay local.

use super::engine::Engine;
use super::errors::FlowError;
use super::store::Result;
use crate::AppState;
use std::sync::Arc;

/// What changed here and has to reach the account.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Change {
    Definition { id: String },
    Run { id: String },
    Approval { id: String },
}

pub async fn push(state: &Arc<AppState>, owner: &str, change: &Change) -> Result<()> {
    let _ = (state, owner, change);
    Err(FlowError::new("not_available"))
}

pub async fn pull(state: &Arc<AppState>, engine: &Engine, owner: &str) -> Result<()> {
    let _ = (state, engine, owner);
    Err(FlowError::new("not_available"))
}
