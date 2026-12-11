//! Stub owned by lane S10 of the Delivery crew program: crew push, customer
//! web push and the `dl_customer_push` routes (contract 8, 10). Lane S10
//! replaces this file whole and keeps [`spawn_crew_push`], which S3 calls when
//! a route is published ("drivers get a push").

use std::sync::Arc;

use axum::Router;
use sqlx::PgPool;

use crate::ApiState;

pub fn routes() -> Router<Arc<ApiState>> {
    Router::new()
}

/// Push `body` (order number and a status word only, never names, phones or
/// addresses) to these members of the workspace, in the background.
pub fn spawn_crew_push(
    _db: PgPool,
    _workspace_id: String,
    _user_ids: Vec<String>,
    _body: String,
    _tag: String,
) {
}
