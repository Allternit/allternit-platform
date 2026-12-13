//! Signed Square notifications. The durable inbox uses append-only dl_events;
//! dl_webhook_events is written only after reconciliation succeeds.
use super::{
    square::{action, payment_event, Action},
    DlError, DlResult, BASE,
};
use crate::ApiState;
use axum::{
    body::Bytes,
    extract::{Request, State},
    http::{HeaderMap, StatusCode},
    middleware::Next,
    response::Response,
    routing::post,
    Router,
};
use base64::{engine::general_purpose::STANDARD, Engine};
use hmac::{Hmac, Mac};
use serde_json::{json, Value};
use sha2::Sha256;
use sqlx::{PgPool, Row};
use std::sync::Arc;
#[cfg(not(test))]
use std::{sync::OnceLock, time::Duration};

pub fn routes() -> Router<Arc<ApiState>> {
    Router::new()
        .route(&format!("{BASE}/webhooks/square"), post(webhook))
        .layer(axum::middleware::from_fn(start_worker))
}

/// Start on the first delivery request after boot; pending rows survive restarts.
/// Mounted on both Square routers so a crew status poll also resumes the inbox.
pub(super) async fn start_worker(
    State(state): State<Arc<ApiState>>,
    request: Request,
    next: Next,
) -> Response {
    #[cfg(not(test))]
    {
        static STARTED: OnceLock<()> = OnceLock::new();
        STARTED.get_or_init(|| {
            let db = state.db.clone();
            tokio::spawn(async move {
                let mut cursor = 0_i64;
                let mut timer = tokio::time::interval(Duration::from_secs(15));
                loop {
                    timer.tick().await;
                    if reconcile_pending(&db, &mut cursor).await.is_err() {
                        tracing::warn!(
                            code = "square_reconcile_unavailable",
                            "Square reconciliation will retry"
                        );
                    }
                }
            });
        });
    }
    #[cfg(test)]
    let _ = state;
    next.run(request).await
}

fn valid_signature(key: &str, url: &str, raw: &[u8], signature: &str) -> bool {
    let Ok(signature) = STANDARD.decode(signature) else {
        return false;
    };
    let Ok(mut mac) = Hmac::<Sha256>::new_from_slice(key.as_bytes()) else {
        return false;
    };
    mac.update(url.as_bytes());
    mac.update(raw);
    mac.verify_slice(&signature).is_ok()
}

async fn webhook(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    body: Bytes,
) -> DlResult<StatusCode> {
    let key = super::square::config("SQUARE_WEBHOOK_SIGNATURE_KEY").filter(|s| !s.is_empty());
    let url = super::square::config("SQUARE_WEBHOOK_URL").filter(|s| !s.is_empty());
    let (Some(key), Some(url)) = (key, url) else {
        return Err(DlError::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "square_webhook_unconfigured",
            "Configure SQUARE_WEBHOOK_SIGNATURE_KEY and SQUARE_WEBHOOK_URL.",
        ));
    };
    let signature = headers
        .get("x-square-hmacsha256-signature")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    // No JSON is parsed, logged or trusted until exact-byte signature verification.
    if !valid_signature(&key, &url, &body, signature) {
        return Err(DlError::new(
            StatusCode::UNAUTHORIZED,
            "invalid_signature",
            "Invalid webhook signature.",
        ));
    }
    let Ok(event) = serde_json::from_slice::<Value>(&body) else {
        return Ok(StatusCode::OK);
    };
    if event["type"] != "payment.updated" {
        return Ok(StatusCode::OK);
    }
    let (Some(event_id), Some(merchant), Some(payment), Some(order)) = (
        event["event_id"].as_str(),
        event["merchant_id"].as_str(),
        event
            .pointer("/data/object/payment/id")
            .and_then(Value::as_str),
        event
            .pointer("/data/object/payment/order_id")
            .and_then(Value::as_str),
    ) else {
        return Ok(StatusCode::OK);
    };
    if [event_id, merchant, payment, order]
        .iter()
        .any(|s| s.is_empty() || s.len() > 255)
    {
        return Ok(StatusCode::OK);
    }
    // Only ids go into the durable inbox. Unknown merchants are irrelevant.
    // This is a private system inbox, not an arbitrary seller workspace: one
    // merchant can be connected to several workspaces. The worker resolves the
    // actual tenant through persisted Square order/link + merchant, including
    // when a notification races the link creation commit.
    let result: DlResult<()> = async {
        let mut tx = state.db.begin().await?;
        sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1, 711))").bind(event_id).execute(&mut *tx).await?;
        let exists: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM dl_events WHERE kind='square.payment.pending' AND payload->>'event_id'=$1)")
            .bind(event_id).fetch_one(&mut *tx).await?;
        if !exists {
            let known: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM dl_workspaces WHERE square_merchant_id=$1 AND deleted_at IS NULL)")
                .bind(merchant).fetch_one(&mut *tx).await?;
            if known {
                super::log_event(&mut tx,"square:inbox",None,None,"square","square.payment.pending",
                    json!({"event_id":event_id,"merchant_id":merchant,"payment_id":payment,"square_order_id":order}),false).await?;
            }
        }
        tx.commit().await?; Ok(())
    }.await;
    if result.is_err() {
        // Payment-correctness amendment: Square must retry if durable acceptance
        // failed. Never acknowledge a verified update that could be lost.
        tracing::error!(
            code = "square_inbox_write_failed",
            "Square inbox persistence failed; notification must retry"
        );
        return Err(DlError::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "square_inbox_unavailable",
            "Payment notification was not stored. Retry delivery.",
        ));
    }
    Ok(StatusCode::OK)
}

pub(super) async fn reconcile_pending(db: &PgPool, cursor: &mut i64) -> DlResult<()> {
    let jobs: Vec<(i64,Value)> = sqlx::query_as(
        "SELECT e.id,e.payload FROM dl_events e LEFT JOIN dl_webhook_events d ON d.event_id=e.payload->>'event_id' \
         WHERE e.kind='square.payment.pending' AND d.event_id IS NULL AND e.id>$1 ORDER BY e.id LIMIT 50")
        .bind(*cursor).fetch_all(db).await?;
    for (id, job) in &jobs {
        *cursor = *id;
        if reconcile(db, job).await.is_err() {
            tracing::warn!(
                code = "square_payment_retry",
                "Square payment verification pending"
            );
        }
    }
    if jobs.len() < 50 {
        *cursor = 0;
    }
    Ok(())
}

/// All money fields and identifiers are bound to a persisted link and live
/// workspace. Only a server-side get_payment response can change payment state.
fn payment_state(
    payment: &Value,
    payment_id: &str,
    order_id: &str,
    location: &str,
    amount: i64,
) -> Option<&'static str> {
    if payment["id"] != payment_id
        || payment["order_id"] != order_id
        || payment["location_id"] != location
        || payment
            .pointer("/amount_money/amount")
            .and_then(Value::as_i64)
            != Some(amount)
        || payment
            .pointer("/amount_money/currency")
            .and_then(Value::as_str)
            != Some("USD")
    {
        return None;
    }
    if let Some(refund) = payment.get("refunded_money").filter(|v| !v.is_null()) {
        let refunded = refund["amount"].as_i64()?;
        if refund["currency"] != "USD" || refunded < 0 || refunded > amount {
            return None;
        }
        if refunded > 0 {
            return Some("refunded");
        }
    }
    if payment["status"] == "COMPLETED" {
        Some("paid")
    } else {
        None
    }
}

async fn reconcile(db: &PgPool, job: &Value) -> DlResult<()> {
    let event = job["event_id"].as_str().ok_or_else(DlError::internal)?;
    let merchant = job["merchant_id"].as_str().ok_or_else(DlError::internal)?;
    let order = job["square_order_id"]
        .as_str()
        .ok_or_else(DlError::internal)?;
    let payment_id = job["payment_id"].as_str().ok_or_else(DlError::internal)?;
    // Find the workspace through the stored link, never from notification input alone.
    let matches: Vec<String> = sqlx::query_scalar("SELECT o.workspace_id FROM dl_payment_links p JOIN dl_orders o ON o.id=p.order_id JOIN dl_workspaces w ON w.id=o.workspace_id WHERE p.square_order_id=$1 AND w.square_merchant_id=$2 AND w.deleted_at IS NULL LIMIT 2")
        .bind(order).bind(merchant).fetch_all(db).await?;
    if matches.is_empty() {
        return Ok(());
    } // Link may still be committing.
    if matches.len() != 1 {
        return Err(DlError::internal());
    } // Never choose an ambiguous tenant.
    let workspace = &matches[0];
    let mut tx = db.begin().await?;
    let w = sqlx::query("SELECT square_connection_alias, square_merchant_id, square_location_id FROM dl_workspaces WHERE id=$1 AND deleted_at IS NULL FOR UPDATE")
        .bind(workspace).fetch_one(&mut *tx).await?;
    let alias: Option<String> = w.try_get("square_connection_alias")?;
    let current_merchant: Option<String> = w.try_get("square_merchant_id")?;

    if alias.as_deref() != Some(workspace.as_str()) || current_merchant.as_deref() != Some(merchant)
    {
        return Ok(());
    }

    let row = sqlx::query("SELECT o.id, o.payment_status, p.id AS link_id, p.amount_cents, p.square_link_id, o.square_link_id AS current_link FROM dl_payment_links p JOIN dl_orders o ON o.id=p.order_id WHERE p.square_order_id=$1 AND o.workspace_id=$2 FOR UPDATE OF o,p")
        .bind(order).bind(workspace).fetch_optional(&mut *tx).await?;
    let Some(row) = row else {
        return Ok(());
    };
    let order_id: String = row.try_get("id")?;
    let location: Option<String> = sqlx::query_scalar("SELECT payload->>'location_id' FROM dl_events WHERE workspace_id=$1 AND order_id=$2 AND kind='square.link.intent' ORDER BY id DESC LIMIT 1")
        .bind(workspace).bind(&order_id).fetch_optional(&mut *tx).await?;
    let Some(location) = location else {
        return Ok(());
    };
    let claimed =
        sqlx::query("INSERT INTO dl_webhook_events(event_id) VALUES ($1) ON CONFLICT DO NOTHING")
            .bind(event)
            .execute(&mut *tx)
            .await?;
    if claimed.rows_affected() == 0 {
        return Ok(());
    }
    let payment = action(
        &workspace,
        Action::GetPayment,
        json!({"payment_id":payment_id}),
    )
    .await?;
    let amount: i32 = row.try_get("amount_cents")?;
    let next = payment_state(
        &payment["payment"],
        payment_id,
        order,
        &location,
        amount as i64,
    );
    let previous: String = row.try_get("payment_status")?;
    let link_id: String = row.try_get("link_id")?;
    let link: String = row.try_get("square_link_id")?;
    let current: Option<String> = row.try_get("current_link")?;
    let mut emit = None;
    if let Some(next) = next {
        sqlx::query("UPDATE dl_payment_links SET status='paid', paid_at=coalesce(paid_at,now()) WHERE id=$1")
            .bind(&link_id).execute(&mut *tx).await?;
        // A stale event cannot regress refunded -> paid, paid -> unpaid, or
        // change an order now pointing at a different link.
        if current.as_deref() == Some(link.as_str()) && previous != next && previous != "refunded" {
            sqlx::query("UPDATE dl_orders SET payment_status=$2, revision=revision+1, updated_at=now() WHERE id=$1")
                .bind(&order_id).bind(next).execute(&mut *tx).await?;
            emit = Some(payment_event(&mut tx, &workspace, &order_id, "square", next).await?);
        }
    }
    tx.commit().await?;
    if let Some(emit) = emit {
        super::fire(db, &workspace, vec![emit]);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn signature_covers_external_url_and_exact_raw_bytes() {
        let key = "sandbox-signature-key";
        let url = "https://api.example.test/api/v2/delivery/webhooks/square";
        let raw = br#"{ "type": "payment.updated" }"#;
        let mut mac = Hmac::<Sha256>::new_from_slice(key.as_bytes()).unwrap();
        mac.update(url.as_bytes());
        mac.update(raw);
        let sig = STANDARD.encode(mac.finalize().into_bytes());
        assert!(valid_signature(key, url, raw, &sig));
        assert!(!valid_signature(
            key,
            url,
            br#"{"type":"payment.updated"}"#,
            &sig
        ));
        assert!(!valid_signature(key, "http://localhost/webhook", raw, &sig));
        assert!(!valid_signature("wrong", url, raw, &sig));
        assert!(!valid_signature(key, url, raw, "invalid"));
    }
    #[test]
    fn money_and_ids_must_match_stored_link() {
        let p = json!({"id":"payment","order_id":"order","location_id":"location","amount_money":{"amount":1000,"currency":"USD"},"status":"COMPLETED"});
        assert_eq!(
            payment_state(&p, "payment", "order", "location", 1000),
            Some("paid")
        );
        for field in ["id", "order_id", "location_id"] {
            let mut bad = p.clone();
            bad[field] = json!("other");
            assert_eq!(
                payment_state(&bad, "payment", "order", "location", 1000),
                None
            );
        }
        assert_eq!(payment_state(&p, "payment", "order", "location", 1), None);
        let mut bad = p.clone();
        bad["amount_money"]["currency"] = json!("CAD");
        assert_eq!(
            payment_state(&bad, "payment", "order", "location", 1000),
            None
        );
        let mut refunded = p;
        refunded["refunded_money"] = json!({"amount":100,"currency":"USD"});
        assert_eq!(
            payment_state(&refunded, "payment", "order", "location", 1000),
            Some("refunded")
        );
    }
}
