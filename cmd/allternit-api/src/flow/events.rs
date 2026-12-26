//! Live automation events (contract section 11). They go out on `GET /api/v1/events/stream`
//! (`events_feed`) and are never stored: after a reconnect a client reads `/runs` and `/approvals`.

use once_cell::sync::Lazy;
use serde_json::Value;
use tokio::sync::broadcast::{self, error::RecvError};

pub const AUTOMATION_CHANGED: &str = "automation.changed";
pub const RUN_CHANGED: &str = "automation.run.changed";
pub const STEP_CHANGED: &str = "automation.step.changed";
pub const APPROVAL_REQUESTED: &str = "automation.approval.requested";
pub const APPROVAL_RESOLVED: &str = "automation.approval.resolved";

#[derive(Debug, Clone)]
pub struct FlowEvent {
    pub owner: String,
    pub name: &'static str,
    pub data: Value,
}

static EVENTS: Lazy<broadcast::Sender<FlowEvent>> = Lazy::new(|| broadcast::channel(512).0);

pub fn emit(owner: &str, name: &'static str, data: Value) {
    // No receiver is the normal case: nobody has the app open.
    let _ = EVENTS.send(FlowEvent {
        owner: owner.to_string(),
        name,
        data,
    });
}

pub fn subscribe() -> broadcast::Receiver<FlowEvent> {
    EVENTS.subscribe()
}

/// The next event for `owner` as `(name, data)`. Other people's events are dropped here, before
/// they reach a stream. A lag is skipped; a closed channel never resolves, which turns the
/// caller's `select!` branch off instead of spinning it. Cancel-safe.
pub async fn next_for(
    events: &mut broadcast::Receiver<FlowEvent>,
    owner: &str,
) -> (String, String) {
    loop {
        match events.recv().await {
            Ok(event) if event.owner == owner => {
                return (event.name.to_string(), event.data.to_string())
            }
            Ok(_) | Err(RecvError::Lagged(_)) => continue,
            Err(RecvError::Closed) => std::future::pending::<()>().await,
        }
    }
}
