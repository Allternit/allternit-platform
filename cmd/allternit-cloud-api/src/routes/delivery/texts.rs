//! Stub owned by lane S8 of the Delivery crew program: holds, hash, approve,
//! deny, template rendering, quiet hours, opt-out and caps (contract 7.4, 11).
//! Lane S8 replaces this file whole and keeps the signatures below, which
//! S3's `orders.rs` and `crew.rs` call:
//!
//! - [`create_hold`] after every status change, stop action and route start
//!   (inside the same transaction; also on `dry_run`, contract 6.1)
//! - [`approve`] after commit when a request carries `approve:[...]`
//! - [`cancel_live_holds`] when an order is cancelled or erased
//!
//! Until S8 lands no hold is created and nothing can be approved, so no text
//! can ever be queued (the safe failure).

use std::sync::Arc;

use axum::Router;
use serde::Deserialize;
use serde_json::{json, Value};
use sqlx::{PgConnection, PgPool};

use super::{Ctx, DlResult};
use crate::ApiState;

pub fn routes() -> Router<Arc<ApiState>> {
    Router::new()
}

/// What happened, for the order type's triggers (contract 5.3).
#[derive(Clone, Debug)]
pub struct HoldRequest<'a> {
    pub workspace_id: &'a str,
    pub order_id: &'a str,
    /// The status entered (`received`, `booked`, `picked_up`, `delivered`)
    /// or the stop action (`start`).
    pub on: &'a str,
    /// `user:<id>` or `agent:<client>`.
    pub actor: &'a str,
    /// The raw tracking URL when it was issued in this same transaction
    /// (book). Only the SHA-256 is stored, so later texts cannot rebuild it.
    pub track_url: Option<&'a str>,
    pub dry_run: bool,
}

/// Evaluate the triggers and insert `held` rows. Returns the holds in the
/// contract 7.3 shape (`{id, kind, to_role, to_last4, recipient_label, body,
/// body_hash, expires_at, status, blocked?}`).
pub async fn create_hold(_conn: &mut PgConnection, _req: &HoldRequest<'_>) -> DlResult<Vec<Value>> {
    Ok(Vec::new())
}

/// One item of `approve:[...]`.
#[derive(Clone, Debug, Deserialize)]
pub struct Approval {
    pub message_id: String,
    pub body_hash: String,
}

/// Contract 11.4, per item. Returns `[{message_id, status:"queued"|"error", code?}]`.
pub async fn approve(
    _db: &PgPool,
    _ctx: &Ctx,
    _surface: Option<&str>,
    approvals: &[Approval],
) -> DlResult<Vec<Value>> {
    Ok(approvals
        .iter()
        .map(|a| json!({ "message_id": a.message_id, "status": "error", "code": "sms_disabled" }))
        .collect())
}

/// Cancel the order's held and queued texts; body and number are nulled.
pub async fn cancel_live_holds(conn: &mut PgConnection, order_id: &str) -> DlResult<u64> {
    Ok(sqlx::query(
        "UPDATE dl_messages SET status = 'cancelled', body = NULL, to_e164 = NULL, updated_at = now() \
         WHERE order_id = $1 AND status IN ('held', 'queued')",
    )
    .bind(order_id)
    .execute(&mut *conn)
    .await?
    .rows_affected())
}
