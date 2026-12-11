//! Stub owned by lane S4 of the Delivery crew program: public tracking
//! (contract 8) and the token helpers. Lane S4 replaces this file whole and
//! keeps the three helper signatures below, which S3's `orders.rs` calls:
//!
//! - [`issue_token`] from `POST /orders/:id/book` (only when the order has no live token)
//! - [`revoke_tokens`] from `POST /orders/:id/cancel` and erase
//! - [`extend_on_delivered`] when an order becomes `delivered`
//!
//! The bodies here are minimal working versions (32 random bytes,
//! base64url, only the SHA-256 stored, D11) so booking works before S4 lands.

use std::sync::Arc;

use axum::Router;
use base64::Engine;
use chrono::{DateTime, Utc};
use sha2::{Digest, Sha256};
use sqlx::PgConnection;

use super::{new_id, DlResult};
use crate::ApiState;

pub fn routes() -> Router<Arc<ApiState>> {
    Router::new()
}

/// A freshly issued tracking link. `tracking_url` holds the raw token and
/// exists only in this value: the database keeps the SHA-256.
#[derive(Clone, Debug)]
pub struct IssuedToken {
    pub tracking_url: String,
    pub expires_at: DateTime<Utc>,
}

/// Origin of the customer page, `https://track.allternitusercontent.com` by default.
pub fn track_origin() -> String {
    std::env::var("DELIVERY_TRACK_ORIGIN")
        .ok()
        .map(|v| v.trim().trim_end_matches('/').to_string())
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| "https://track.allternitusercontent.com".to_string())
}

/// Revoke any live token of the order and issue a new one. Until delivery it
/// stays valid to the order's window end (or now) plus `ttl_days`;
/// [`extend_on_delivered`] resets it to `delivered_at + ttl_days`.
pub async fn issue_token(
    conn: &mut PgConnection,
    order_id: &str,
    ttl_days: i32,
) -> DlResult<IssuedToken> {
    revoke_tokens(conn, order_id).await?;
    let raw: [u8; 32] = rand::random();
    let token = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(raw);
    let hash = Sha256::digest(token.as_bytes()).to_vec();
    let expires_at: DateTime<Utc> = sqlx::query_scalar(
        "INSERT INTO dl_tokens (id, order_id, token_hash, expires_at) \
         SELECT $1, o.id, $3, GREATEST(COALESCE(o.window_end, now()), now()) + make_interval(days => $4) \
         FROM dl_orders o WHERE o.id = $2 RETURNING expires_at",
    )
    .bind(new_id("dltk_"))
    .bind(order_id)
    .bind(hash)
    .bind(ttl_days)
    .fetch_one(&mut *conn)
    .await?;
    Ok(IssuedToken {
        tracking_url: format!("{}/{}", track_origin(), token),
        expires_at,
    })
}

/// Revoke every live token of the order and drop its customer push rows.
pub async fn revoke_tokens(conn: &mut PgConnection, order_id: &str) -> DlResult<()> {
    sqlx::query(
        "UPDATE dl_tokens SET revoked_at = now() WHERE order_id = $1 AND revoked_at IS NULL",
    )
    .bind(order_id)
    .execute(&mut *conn)
    .await?;
    sqlx::query("DELETE FROM dl_customer_push WHERE order_id = $1")
        .bind(order_id)
        .execute(&mut *conn)
        .await?;
    Ok(())
}

/// The live token now expires `ttl_days` after delivery (D11).
pub async fn extend_on_delivered(
    conn: &mut PgConnection,
    order_id: &str,
    ttl_days: i32,
) -> DlResult<()> {
    sqlx::query(
        "UPDATE dl_tokens SET expires_at = now() + make_interval(days => $2) WHERE order_id = $1 AND revoked_at IS NULL",
    )
    .bind(order_id)
    .bind(ttl_days)
    .execute(&mut *conn)
    .await?;
    Ok(())
}
