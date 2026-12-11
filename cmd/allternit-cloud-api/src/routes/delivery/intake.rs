//! Stub owned by lane S5 of the Delivery crew program: photo extraction, the
//! geocoding client and `POST /intake` (contract 7.2, 12.5, 13). Lane S5
//! replaces this file whole and keeps [`spawn_geocode`], which S3 calls after
//! an order's `address_text` is created or changed (`geocode_status = pending`).

use std::sync::Arc;

use axum::Router;
use sqlx::PgPool;

use crate::ApiState;

pub fn routes() -> Router<Arc<ApiState>> {
    Router::new()
}

/// Geocode the order in the background: `ok` with lat/lng, or `failed`
/// (the crew drops a pin, `manual`). Never logs the address.
pub fn spawn_geocode(_db: PgPool, _order_id: String) {}
