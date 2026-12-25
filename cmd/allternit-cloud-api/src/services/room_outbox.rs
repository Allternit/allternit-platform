//! Room posts on their way to each agent. Step 2 stub: the signatures the
//! kept-message drain calls; bodies land in step 4.

use allternit_cloud_core::CredentialCipher;
use chrono::{DateTime, Utc};
use serde_json::Value;
use sqlx::PgPool;

use super::kept_messages::Edge;

/// Deliver what is due to the agents on one computer. Call when it is online.
pub async fn drain_runtime(_db: &PgPool, _cipher: Option<&CredentialCipher>, _edge: &dyn Edge, _owner: &str, _runtime_id: &str) -> Result<(), sqlx::Error> {
    Ok(())
}

/// Apply one heartbeat `MessageReceipt` from `runtime_id` to a room post's
/// receipt. `false` when the id is not a room post for that computer.
pub async fn apply_receipt(_db: &PgPool, _runtime_id: &str, _receipt: &Value) -> Result<bool, sqlx::Error> {
    Ok(false)
}

/// Once a minute: expire old receipts and drop history past its limits.
pub async fn sweep(_db: &PgPool, _now: DateTime<Utc>) -> Result<(), sqlx::Error> {
    Ok(())
}
