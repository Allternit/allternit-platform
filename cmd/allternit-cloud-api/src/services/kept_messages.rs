//! Kept messages (contracts/agent-rooms). Step 2 stub: what
//! [`super::room_outbox`] builds against; the queue lands in step 3.

use async_trait::async_trait;
use serde_json::Value;

/// What one request to a computer came to.
#[derive(Debug)]
pub enum RelayResult {
    /// The relay had no live connection: the computer never saw it.
    NotSent,
    /// It was sent and no full answer came back: it may have been delivered.
    Unknown,
    /// The runtime itself answered, whatever the status.
    Answer { status: u16, body: Value },
    /// Revoked, not paired or not allowed: it will never work.
    Denied,
    /// The cloud could not try (no capacity, token or database problem).
    Unavailable,
}

/// The two things outside this database that delivery needs. A trait so tests
/// can stand in for the computers and for Clerk.
#[async_trait]
pub trait Edge: Send + Sync {
    /// POST `body` to a runtime. `wake` may start a sleeping cloud computer.
    async fn post(&self, owner: &str, runtime_id: &str, path: &str, body: &Value, wake: bool) -> RelayResult;
    /// The person's organizations, or `None` when Clerk could not answer.
    async fn orgs(&self, user_id: &str) -> Option<Vec<String>>;
}
