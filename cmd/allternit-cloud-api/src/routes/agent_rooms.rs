//! Agent rooms (contracts/agent-rooms). Step 2 stub: routes land in step 4.

use std::sync::Arc;

use axum::Router;

use crate::ApiState;

pub fn routes() -> Router<Arc<ApiState>> {
    Router::new()
}
