//! Stub owned by lane S8 of the Delivery crew program: sender phone, GET /outbox, claim, result, inbound (contract 7.1, 7.6, 11.6, 11.7).
//! Lane S8 replaces this file whole. `delivery/mod.rs` already merges `routes()`.
//! Route params: orders, stops, routes, messages and requests use `:id`;
//! templates use `:kind` (matchit refuses two names at one position).

use std::sync::Arc;

use axum::Router;

use crate::ApiState;

pub fn routes() -> Router<Arc<ApiState>> {
    Router::new()
}
