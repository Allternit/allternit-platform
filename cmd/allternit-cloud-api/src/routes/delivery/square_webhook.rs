//! Stub owned by lane S7 of the Delivery crew program: POST /webhooks/square (contract 12.4).
//! Lane S7 replaces this file whole. `delivery/mod.rs` already merges `routes()`.
//! Route params: orders, stops, routes, messages and requests use `:id`;
//! templates use `:kind` (matchit refuses two names at one position).

use std::sync::Arc;

use axum::Router;

use crate::ApiState;

pub fn routes() -> Router<Arc<ApiState>> {
    Router::new()
}
