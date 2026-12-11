//! Stub owned by lane S6 of the Delivery crew program: POST /routes/optimize and the VROOM client (contract 12.1-12.3).
//! Lane S6 replaces this file whole. `delivery/mod.rs` already merges `routes()`.
//! Route params: orders, stops, routes, messages and requests use `:id`;
//! templates use `:kind` (matchit refuses two names at one position).

use std::sync::Arc;

use axum::Router;

use crate::ApiState;

pub fn routes() -> Router<Arc<ApiState>> {
    Router::new()
}
