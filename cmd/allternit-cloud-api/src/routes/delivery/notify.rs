//! Delivery push: crew uses the existing event sink (preferences, quiet hours,
//! durable claims and APNs fanout); customer subscriptions are bearer-token scoped.
use super::{new_id, public_track, DlError, DlResult, Emit};
use crate::{
    routes::{
        notifications,
        web_push::{self, Vapid},
    },
    ApiState,
};
use axum::{
    body::to_bytes,
    extract::{Path, Request, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::get,
    Json, Router,
};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use serde::Deserialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use sqlx::PgPool;
use std::sync::Arc;

const MAX_SUBSCRIPTIONS: i64 = 5;
const LIVE: &str = "SELECT o.id FROM dl_tokens t JOIN dl_orders o ON o.id=t.order_id \
 JOIN dl_workspaces w ON w.id=o.workspace_id WHERE t.id=$1 AND o.id=$2 AND w.id=$3 \
 AND t.revoked_at IS NULL AND t.expires_at>now() AND o.anonymized_at IS NULL \
 AND o.status<>'cancelled' AND w.deleted_at IS NULL FOR UPDATE OF t,o,w";

pub fn routes() -> Router<Arc<ApiState>> {
    // S4's root public_edge wraps this route too, including errors and preflight.
    Router::new().route(
        "/api/v2/public/delivery/track/:token/push",
        get(key).post(subscription),
    )
}

#[derive(Deserialize)]
struct Keys {
    p256dh: String,
    auth: String,
}
#[derive(Deserialize)]
struct Subscription {
    endpoint: String,
    keys: Keys,
}
#[derive(Deserialize)]
struct Change {
    subscription: Option<Subscription>,
    /// POST {subscription:null,endpoint} unsubscribes, so S4's POST-only CORS stays intact.
    endpoint: Option<String>,
}

// Fixed production push providers, not caller-selected DNS. This deliberately
// does not accept arbitrary public-looking hosts (DNS rebinding/SSRF).
fn endpoint_allowed(endpoint: &str) -> bool {
    let Ok(u) = url::Url::parse(endpoint) else {
        return false;
    };
    let host = u.host_str().unwrap_or("");
    endpoint.len() <= 2048
        && u.scheme() == "https"
        && u.username().is_empty()
        && u.password().is_none()
        && u.port().is_none()
        && u.fragment().is_none()
        && u.path() != "/"
        && (matches!(
            host,
            "fcm.googleapis.com" | "updates.push.services.mozilla.com" | "web.push.apple.com"
        ) || host.ends_with(".push.services.mozilla.com")
            || host.ends_with(".notify.windows.com"))
}
fn valid_sub(s: &Subscription) -> bool {
    endpoint_allowed(&s.endpoint)
        && URL_SAFE_NO_PAD
            .decode(&s.keys.p256dh)
            .is_ok_and(|v| v.len() == 65 && v[0] == 4)
        && URL_SAFE_NO_PAD
            .decode(&s.keys.auth)
            .is_ok_and(|v| v.len() == 16)
        && web_push::encrypt_payload(b"", &s.keys.p256dh, &s.keys.auth).is_ok()
}
fn unavailable() -> DlError {
    DlError::new(
        StatusCode::SERVICE_UNAVAILABLE,
        "push_not_configured",
        "Notifications are unavailable.",
    )
}
async fn key(
    State(state): State<Arc<ApiState>>,
    Path(token): Path<String>,
    request: Request,
) -> Response {
    if let Err(r) = public_track::lookup(&state, &token, &request).await {
        return r;
    }
    match Vapid::from_env() {
        Some(v) => Json(json!({"publicKey":v.public_key()})).into_response(),
        None => unavailable().into_response(),
    }
}
async fn subscription(
    State(state): State<Arc<ApiState>>,
    Path(token): Path<String>,
    request: Request,
) -> Response {
    let access = match public_track::lookup(&state, &token, &request).await {
        Ok(a) => a,
        Err(r) => return r,
    };
    let bytes = match to_bytes(request.into_body(), 4096).await {
        Ok(b) => b,
        Err(_) => return DlError::payload_too_large().into_response(),
    };
    let change: Change = match serde_json::from_slice(&bytes) {
        Ok(c) => c,
        Err(_) => return DlError::bad("Invalid subscription.").into_response(),
    };
    match save(&state.db, &access, change).await {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(e) => e.into_response(),
    }
}
async fn save(db: &PgPool, access: &Value, change: Change) -> DlResult<()> {
    let mut tx = db.begin().await?;
    // Serializes subscribe, revoke, cancellation and erase. No subscription may
    // be inserted after a concurrent token rotation, nor bypass the per-order cap.
    let live: Option<String> = sqlx::query_scalar(LIVE)
        .bind(access["token_id"].as_str())
        .bind(access["order_id"].as_str())
        .bind(access["workspace_id"].as_str())
        .fetch_optional(&mut *tx)
        .await?;
    let order = live.ok_or_else(DlError::not_found)?;
    if let Some(s) = change.subscription {
        if !valid_sub(&s) {
            return Err(DlError::bad("Invalid subscription."));
        }
        let exists: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM dl_customer_push WHERE order_id=$1 AND endpoint=$2 AND deleted_at IS NULL)")
            .bind(&order).bind(&s.endpoint).fetch_one(&mut *tx).await?;
        let count: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM dl_customer_push WHERE order_id=$1 AND deleted_at IS NULL",
        )
        .bind(&order)
        .fetch_one(&mut *tx)
        .await?;
        if !exists && count >= MAX_SUBSCRIPTIONS {
            return Err(DlError::new(
                StatusCode::TOO_MANY_REQUESTS,
                "subscription_limit",
                "Too many notification devices.",
            ));
        }
        if Vapid::from_env().is_none() {
            return Err(unavailable());
        }
        // Preserve the subscription id on refresh, so event claims stay stable.
        if exists {
            sqlx::query("UPDATE dl_customer_push SET p256dh=$3,auth=$4 WHERE order_id=$1 AND endpoint=$2 AND deleted_at IS NULL")
                .bind(&order).bind(&s.endpoint).bind(s.keys.p256dh).bind(s.keys.auth)
                .execute(&mut *tx).await?;
        } else {
            sqlx::query("DELETE FROM dl_customer_push WHERE order_id=$1 AND endpoint=$2 AND deleted_at IS NOT NULL")
                .bind(&order).bind(&s.endpoint).execute(&mut *tx).await?;
            sqlx::query("INSERT INTO dl_customer_push(id,order_id,endpoint,p256dh,auth) VALUES($1,$2,$3,$4,$5)")
                .bind(new_id("dlcp_")).bind(&order).bind(s.endpoint).bind(s.keys.p256dh).bind(s.keys.auth)
                .execute(&mut *tx).await?;
        }
    } else {
        let endpoint = change
            .endpoint
            .filter(|e| endpoint_allowed(e))
            .ok_or_else(|| DlError::bad("Invalid endpoint."))?;
        sqlx::query("DELETE FROM dl_customer_push WHERE order_id=$1 AND endpoint=$2")
            .bind(&order)
            .bind(endpoint)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    Ok(())
}

/// Compatibility wake-up used by S3/S4. Their post-commit fire() already emits
/// the canonical event to these members. Never send a second direct push: the
/// sink's atomic event claim owns dedupe and the existing user preferences.
/// Body is intentionally ignored: only the sink's privacy-safe event formatter is used.
pub fn spawn_crew_push(
    db: PgPool,
    workspace_id: String,
    user_ids: Vec<String>,
    _body: String,
    _tag: String,
) {
    tokio::spawn(async move {
        let has_member: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM dl_members m JOIN dl_workspaces w ON w.id=m.workspace_id WHERE m.workspace_id=$1 AND m.user_id=ANY($2) AND w.deleted_at IS NULL)")
            .bind(workspace_id).bind(user_ids).fetch_one(&db).await.unwrap_or(false);
        if has_member {
            wake_crew(&db).await;
        }
    });
}
async fn wake_crew(db: &PgPool) {
    if let Some(vapid) = Vapid::from_env() {
        let transport = web_push::default_transport();
        // Includes web_push::send_to_user -> APNs. Do not call APNs a second time.
        let _ = notifications::sink_once(db, transport.as_ref(), &vapid).await;
    }
}

/// Called only after a committed delivery event has been emitted. The existing
/// sink handles crew, while only order status transitions reach customers.
pub(super) async fn after_event(db: &PgPool, workspace: &str, event: &Emit) {
    wake_crew(db).await;
    if event.name != "delivery.order.updated" {
        return;
    }
    let Some(body) = customer_body(event.data["status"].as_str().unwrap_or("")) else {
        return;
    };
    let Some(order) = event.data["order_id"].as_str() else {
        return;
    };
    let Some(vapid) = Vapid::from_env() else {
        return;
    };
    let ids: Vec<String> = sqlx::query_scalar("SELECT c.id FROM dl_customer_push c JOIN dl_orders o ON o.id=c.order_id WHERE o.id=$1 AND o.workspace_id=$2 AND c.deleted_at IS NULL LIMIT 5")
        .bind(order).bind(workspace).fetch_all(db).await.unwrap_or_default();
    for id in ids {
        // Same durable, atomic claim mechanism as the crew sink, separate namespace.
        let claim = format!("delivery-customer:{}:{}:{}", event.name, event.row_id, id);
        let claimed = sqlx::query("INSERT INTO notification_push_log(event_id,user_id,event_type) VALUES($1,$2,$3) ON CONFLICT DO NOTHING")
            .bind(&claim).bind(&id).bind(event.name).execute(db).await;
        if !claimed.is_ok_and(|r| r.rows_affected() == 1) {
            continue;
        }
        let outcome = send_customer(
            db,
            &vapid,
            workspace,
            order,
            &id,
            event.data["status"].as_str().unwrap_or(""),
            body,
        )
        .await;
        let _ = sqlx::query("UPDATE notification_push_log SET outcome=$2 WHERE event_id=$1")
            .bind(claim)
            .bind(outcome)
            .execute(db)
            .await;
    }
}
fn customer_body(status: &str) -> Option<&'static str> {
    match status {
        "received" => Some("Your delivery order was received"),
        "booked" => Some("Your delivery is booked"),
        "picked_up" => Some("Your delivery was picked up"),
        "en_route" => Some("Your delivery is on the way"),
        "delivered" => Some("Your delivery was delivered"),
        // Cancel revokes tokens; never send after that revocation.
        _ => None,
    }
}
async fn send_customer(
    db: &PgPool,
    vapid: &Vapid,
    workspace: &str,
    order: &str,
    id: &str,
    status: &str,
    body: &str,
) -> &'static str {
    let Ok(mut tx) = db.begin().await else {
        return "unreachable";
    };
    let row: Option<(String,String,String)> = sqlx::query_as(
        "SELECT c.endpoint,c.p256dh,c.auth FROM dl_customer_push c JOIN dl_orders o ON o.id=c.order_id \
         JOIN dl_workspaces w ON w.id=o.workspace_id JOIN dl_tokens t ON t.order_id=o.id \
         WHERE c.id=$1 AND o.id=$2 AND w.id=$3 AND c.deleted_at IS NULL \
         AND t.revoked_at IS NULL AND t.expires_at>now() AND o.anonymized_at IS NULL \
         AND o.status=$4 AND w.deleted_at IS NULL FOR UPDATE OF t,o,w,c")
        .bind(id).bind(order).bind(workspace).bind(status).fetch_optional(&mut *tx).await.ok().flatten();
    let Some((endpoint, p256dh, auth)) = row else {
        return "skipped";
    };
    if !endpoint_allowed(&endpoint) {
        return "skipped";
    }
    let Ok(Some(url)) = public_track::current_url(&mut tx, order).await else {
        return "skipped";
    };
    let Some(path) = url
        .strip_prefix(&public_track::track_origin())
        .filter(|p| p.starts_with('/') && !p.starts_with("//"))
    else {
        return "skipped";
    };
    let payload = json!({"type":"event","title":"Delivery update","body":body,"url":path,"tag":"delivery-status"}).to_string();
    let Ok(encrypted) = web_push::encrypt_payload(payload.as_bytes(), &p256dh, &auth) else {
        return "skipped";
    };
    let Ok(authorization) = vapid.authorization(&endpoint) else {
        return "skipped";
    };
    let topic = hex::encode(Sha256::digest(order.as_bytes()))[..32].to_string();
    let transport = web_push::default_transport();
    let sent = transport
        .post(
            &endpoint,
            vec![
                ("Authorization".into(), authorization),
                ("Content-Encoding".into(), "aes128gcm".into()),
                ("Content-Type".into(), "application/octet-stream".into()),
                ("TTL".into(), "300".into()),
                ("Urgency".into(), "normal".into()),
                ("Topic".into(), topic),
            ],
            encrypted,
        )
        .await;
    let outcome = match sent {
        Ok(200..=299) => "sent",
        Ok(404 | 410) => {
            let _ = sqlx::query("DELETE FROM dl_customer_push WHERE id=$1")
                .bind(id)
                .execute(&mut *tx)
                .await;
            "unreachable"
        }
        _ => "unreachable",
    };
    // Keep token/revocation locks through transport so erase/revoke cannot finish before a send.
    let _ = tx.commit().await;
    outcome
}

#[cfg(test)]
mod tests {
    use super::super::public_track::tests::{fixture, TOKEN};
    use super::*;
    use axum::{
        body::Body,
        http::{header, Request as HttpRequest},
    };
    use tower::ServiceExt;

    async fn call(router: Router, method: &str, token: &str, body: Value) -> Response {
        router
            .oneshot(
                HttpRequest::builder()
                    .method(method)
                    .uri(format!("/api/v2/public/delivery/track/{token}/push"))
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(body.to_string()))
                    .unwrap(),
            )
            .await
            .unwrap()
    }
    #[tokio::test]
    async fn push_uses_s4_gates_for_guessed_revoked_expired_and_erased_orders() {
        let state = fixture().await;
        let router = crate::create_router(state.clone());
        let guessed = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
        let mut responses = vec![call(router.clone(), "GET", guessed, Value::Null).await];
        for sql in [
            "UPDATE dl_tokens SET revoked_at=now()",
            "UPDATE dl_tokens SET revoked_at=NULL,expires_at=now()-interval '1 second'",
            "UPDATE dl_tokens SET expires_at=now()+interval '1 day'; UPDATE dl_orders SET anonymized_at=now()",
            "UPDATE dl_orders SET anonymized_at=NULL; UPDATE dl_workspaces SET deleted_at=now()",
        ] {
            sqlx::raw_sql(sql).execute(&state.db).await.unwrap();
            responses.push(call(router.clone(),"POST",TOKEN,json!({"subscription":null,"endpoint":"https://web.push.apple.com/x"})).await);
        }
        for response in responses {
            assert_eq!(response.status(), StatusCode::NOT_FOUND);
            assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
            let bytes = to_bytes(response.into_body(), 4096).await.unwrap();
            assert_eq!(
                serde_json::from_slice::<Value>(&bytes).unwrap(),
                json!({"error":"not_found"})
            );
        }
    }
    #[tokio::test]
    async fn unsubscribing_is_order_scoped_and_idempotent() {
        let state = fixture().await;
        sqlx::raw_sql("INSERT INTO dl_orders(id,workspace_id,type_id,status,created_by) VALUES('other','w','type','booked','driver');
            INSERT INTO dl_customer_push(id,order_id,endpoint,p256dh,auth) VALUES
            ('a','order','https://web.push.apple.com/x','p','a'),('b','other','https://web.push.apple.com/x','p','a')")
            .execute(&state.db).await.unwrap();
        let router = crate::create_router(state.clone());
        for _ in 0..2 {
            let r = call(
                router.clone(),
                "POST",
                TOKEN,
                json!({"subscription":null,"endpoint":"https://web.push.apple.com/x"}),
            )
            .await;
            assert_eq!(r.status(), StatusCode::NO_CONTENT);
            assert_eq!(r.headers()[header::CACHE_CONTROL], "no-store");
        }
        let remaining: Vec<String> = sqlx::query_scalar("SELECT order_id FROM dl_customer_push")
            .fetch_all(&state.db)
            .await
            .unwrap();
        assert_eq!(remaining, vec!["other".to_string()]);
    }
    #[tokio::test]
    async fn subscribe_rejects_ssrf_before_configuration_and_persists_nothing() {
        let state = fixture().await;
        let r = call(
            crate::create_router(state.clone()),
            "POST",
            TOKEN,
            json!({"subscription":{
            "endpoint":"https://127.0.0.1/private","keys":{"p256dh":"x","auth":"x"}}}),
        )
        .await;
        assert_eq!(r.status(), StatusCode::BAD_REQUEST);
        let count: i64 = sqlx::query_scalar("SELECT count(*) FROM dl_customer_push")
            .fetch_one(&state.db)
            .await
            .unwrap();
        assert_eq!(count, 0);
    }
    #[tokio::test]
    async fn subscription_cap_is_enforced_on_the_locked_order() {
        let state = fixture().await;
        for i in 0..MAX_SUBSCRIPTIONS {
            sqlx::query("INSERT INTO dl_customer_push(id,order_id,endpoint,p256dh,auth) VALUES($1,'order',$2,'p','a')")
                .bind(format!("sub{i}")).bind(format!("https://web.push.apple.com/{i}"))
                .execute(&state.db).await.unwrap();
        }
        let r=call(crate::create_router(state.clone()),"POST",TOKEN,json!({"subscription":{
            "endpoint":"https://web.push.apple.com/sixth","keys":{
                "p256dh":"BCVxsr7N_eNgVRqvHtD0zTZsEc6-VV-JvLexhqUzORcxaOzi6-AYWXvTBHm4bjyPjs7Vd8pZGH6SRpkNtoIAiw4",
                "auth":URL_SAFE_NO_PAD.encode([1u8;16])}}})).await;
        assert_eq!(r.status(), StatusCode::TOO_MANY_REQUESTS);
        let count: i64 = sqlx::query_scalar("SELECT count(*) FROM dl_customer_push")
            .fetch_one(&state.db)
            .await
            .unwrap();
        assert_eq!(count, MAX_SUBSCRIPTIONS);
    }
    #[test]
    fn rejects_ssrf_and_credentials_even_for_provider_looking_urls() {
        for e in [
            "http://fcm.googleapis.com/x",
            "https://127.0.0.1/x",
            "https://[::1]/x",
            "https://fcm.googleapis.com.evil.test/x",
            "https://user@fcm.googleapis.com/x",
            "https://fcm.googleapis.com:8443/x",
            "https://push.example.com/x",
            "https://fcm.googleapis.com/x#fragment",
        ] {
            assert!(!endpoint_allowed(e), "{e}");
        }
        for e in [
            "https://fcm.googleapis.com/fcm/send/x",
            "https://updates.push.services.mozilla.com/wpush/v2/x",
            "https://web.push.apple.com/x",
            "https://a.notify.windows.com/x",
        ] {
            assert!(endpoint_allowed(e), "{e}");
        }
    }
    #[test]
    fn customer_messages_are_closed_status_vocabulary() {
        assert_eq!(
            customer_body("en_route"),
            Some("Your delivery is on the way")
        );
        for s in ["cancelled", "customer name", "123 Main St", "paid", ""] {
            assert_eq!(customer_body(s), None);
        }
    }
    #[test]
    fn keys_must_be_bounded_uncompressed_p256_and_auth_secret() {
        let mut s = Subscription { endpoint:"https://web.push.apple.com/x".into(), keys:Keys { p256dh:"BCVxsr7N_eNgVRqvHtD0zTZsEc6-VV-JvLexhqUzORcxaOzi6-AYWXvTBHm4bjyPjs7Vd8pZGH6SRpkNtoIAiw4".into(), auth:URL_SAFE_NO_PAD.encode([1u8;16]) } };
        assert!(valid_sub(&s));
        s.keys.auth = URL_SAFE_NO_PAD.encode([1u8; 17]);
        assert!(!valid_sub(&s));
        s.keys.auth = URL_SAFE_NO_PAD.encode([1u8; 16]);
        s.keys.p256dh = URL_SAFE_NO_PAD.encode([0u8; 65]);
        assert!(!valid_sub(&s));
    }
}
