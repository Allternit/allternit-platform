//! Registered Android sender only. Transport is native; this module never sends SMS.
use super::texts::{self, err, s};
use super::{ctx, fire, is_e164, log_event, new_id, Cap, DlError, DlResult, Emit};
use crate::ApiState;
use axum::{
    extract::{Path, Query, State},
    http::{HeaderMap, StatusCode},
    routing::{get, post},
    Json, Router,
};
use chrono::{DateTime, Utc};
use serde::Deserialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use sqlx::PgConnection;
use std::sync::Arc;

pub fn routes() -> Router<Arc<ApiState>> {
    Router::new()
        .route(
            "/api/v2/delivery/sender-phone",
            post(register).delete(revoke),
        )
        .route("/api/v2/delivery/sender-phone/devices", get(devices))
        .route("/api/v2/delivery/outbox/recipients", get(recipients))
        .route("/api/v2/delivery/outbox", get(list))
        .route("/api/v2/delivery/outbox/:id/claim", post(claim))
        .route("/api/v2/delivery/outbox/:id/result", post(result))
        .route("/api/v2/delivery/outbox/inbound", post(inbound))
}
/// Private owner setup inventory: UUIDs from the existing registry, never credentials/serials.
async fn devices(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
) -> DlResult<(HeaderMap, Json<Value>)> {
    let c = ctx(&state, &headers).await?;
    c.need(Cap::SenderPhone)?;
    let phones: Value = sqlx::query_scalar("SELECT coalesce(jsonb_agg(jsonb_build_object('id',p.id,'label',coalesce(p.name,p.model,'Android phone'),'runtime_linked',true) ORDER BY p.id),'[]'::jsonb) FROM registered_phones p JOIN runtime_devices r ON r.id=p.runtime_id AND r.user_id=p.account_id AND r.revoked_at IS NULL AND r.status <> 'revoked' WHERE p.account_id=$1")
        .bind(&c.user_id).fetch_one(&state.db).await?;
    Ok((private_headers(), Json(json!({"devices":phones}))))
}
fn private_headers() -> HeaderMap {
    let mut h = HeaderMap::new();
    h.insert("cache-control", "private, no-store".parse().unwrap());
    h
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RecipientsQuery {
    after: Option<String>,
}
/// Bounded keyset pages. Opted-out sources remain eligible for START. No inbox query API.
async fn recipients(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    Query(q): Query<RecipientsQuery>,
) -> DlResult<(HeaderMap, Json<Value>)> {
    if q.after.as_ref().is_some_and(|v| !is_e164(v)) {
        return Err(DlError::bad("Invalid recipient cursor."));
    }
    let c = ctx(&state, &headers).await?;
    let mut tx = state.db.begin().await?;
    texts::lock(&mut tx, &c.workspace_id).await?;
    sender(&mut tx, &c, &headers).await?;
    let mut numbers: Vec<String> = sqlx::query_scalar("SELECT phone FROM (SELECT customer_phone AS phone FROM dl_orders WHERE workspace_id=$1 AND anonymized_at IS NULL UNION SELECT r.phone FROM dl_reps r JOIN dl_orders o ON o.rep_id=r.id AND o.workspace_id=r.workspace_id WHERE o.workspace_id=$1 AND o.anonymized_at IS NULL) n WHERE phone IS NOT NULL AND ($2::text IS NULL OR phone > $2) ORDER BY phone LIMIT 201")
        .bind(&c.workspace_id).bind(q.after).fetch_all(&mut *tx).await?;
    let more = numbers.len() > 200;
    numbers.truncate(200);
    let next = if more { numbers.last().cloned() } else { None };
    tx.commit().await?;
    Ok((
        private_headers(),
        Json(json!({"recipients":numbers,"next":next})),
    ))
}
fn token_hash(token: &str) -> String {
    hex::encode(Sha256::digest(token.as_bytes()))
}
fn credential(headers: &HeaderMap) -> DlResult<&str> {
    headers
        .get("x-delivery-sender-token")
        .and_then(|v| v.to_str().ok())
        .filter(|v| v.starts_with("dlsend_") && v.len() == 71)
        .ok_or_else(DlError::unauthorized)
}
/// All phone requests need a Clerk session AND the sender secret. The latter is
/// deliberately not a bearer accepted by general APIs, MCP or agent tools.
async fn sender(conn: &mut PgConnection, c: &super::Ctx, headers: &HeaderMap) -> DlResult<Value> {
    let device = headers
        .get("x-delivery-device-id")
        .and_then(|v| v.to_str().ok())
        .ok_or_else(DlError::unauthorized)?;
    let token = credential(headers)?;
    let p:Value=sqlx::query_scalar("SELECT to_jsonb(p)-'credential_hash' FROM dl_sender_phones p JOIN registered_phones rp ON rp.id::text=p.device_id AND rp.account_id=p.user_id JOIN runtime_devices rd ON rd.id=rp.runtime_id AND rd.user_id=p.user_id AND rd.revoked_at IS NULL AND rd.status <> 'revoked' JOIN dl_members m ON m.workspace_id=p.workspace_id AND m.user_id=p.user_id AND m.role='owner' WHERE p.workspace_id=$1 AND p.user_id=$2 AND p.device_id=$3 AND p.active AND p.credential_hash=$4 AND p.credential_revoked_at IS NULL FOR UPDATE OF p").bind(&c.workspace_id).bind(&c.user_id).bind(device).bind(token_hash(token)).fetch_optional(&mut *conn).await?.ok_or_else(DlError::unauthorized)?;
    sqlx::query("UPDATE dl_sender_phones SET last_seen_at=now() WHERE id=$1")
        .bind(s(&p, "id"))
        .execute(conn)
        .await?;
    Ok(p)
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Register {
    device_id: String,
    label: String,
    sim_subscription_id: Option<i32>,
}
async fn register(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    Json(b): Json<Register>,
) -> DlResult<Json<Value>> {
    let c = ctx(&state, &headers).await?;
    c.need(Cap::SenderPhone)?;
    if b.label.trim().is_empty()
        || b.label.chars().count() > 80
        || b.label.chars().any(char::is_control)
        || b.sim_subscription_id.is_some_and(|n| n < 0)
    {
        return Err(DlError::bad(
            "Use a label of 1–80 characters and a nonnegative SIM subscription id.",
        ));
    }
    let mut tx = state.db.begin().await?;
    texts::lock(&mut tx, &c.workspace_id).await?;
    // registered_phones is the Android adb/Phone Link registry, not APNs/Web Push.
    // The registry UUID, owner and live runtime binding must all agree. Never
    // accept a serial, user-entered device label or a generic push device id.
    let owned:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM registered_phones rp JOIN runtime_devices rd ON rd.id=rp.runtime_id AND rd.user_id=rp.account_id AND rd.revoked_at IS NULL AND rd.status <> 'revoked' WHERE rp.id::text=$1 AND rp.account_id=$2)").bind(&b.device_id).bind(&c.user_id).fetch_one(&mut *tx).await?;
    if !owned {
        return Err(DlError::forbidden());
    }
    sqlx::query("UPDATE dl_sender_phones SET active=false,credential_hash=NULL,credential_revoked_at=now() WHERE workspace_id=$1 AND active").bind(&c.workspace_id).execute(&mut *tx).await?;
    let id = new_id("dls_");
    let token = format!("dlsend_{}", hex::encode(rand::random::<[u8; 32]>()));
    let p:Value=sqlx::query_scalar("INSERT INTO dl_sender_phones(id,workspace_id,user_id,device_id,label,platform,sim_subscription_id,active,credential_hash,credential_created_at) VALUES($1,$2,$3,$4,$5,'android',$6,true,$7,now()) RETURNING jsonb_build_object('id',id,'workspace_id',workspace_id,'device_id',device_id,'label',label,'platform',platform,'sim_subscription_id',sim_subscription_id,'active',active)").bind(&id).bind(&c.workspace_id).bind(&c.user_id).bind(&b.device_id).bind(b.label.trim()).bind(b.sim_subscription_id).bind(token_hash(&token)).fetch_one(&mut *tx).await?;
    log_event(
        &mut tx,
        &c.workspace_id,
        None,
        None,
        &c.actor(),
        "sender.registered",
        json!({"sender_phone_id":id}),
        false,
    )
    .await?;
    tx.commit().await?;
    // One-time UI-only return; never include this in an event, log or model tool.
    Ok(Json(json!({"sender_phone":p,"sender_token":token})))
}
async fn revoke(State(state): State<Arc<ApiState>>, headers: HeaderMap) -> DlResult<StatusCode> {
    let c = ctx(&state, &headers).await?;
    c.need(Cap::SenderPhone)?;
    let mut tx = state.db.begin().await?;
    texts::lock(&mut tx, &c.workspace_id).await?;
    sqlx::query("UPDATE dl_sender_phones SET active=false,credential_hash=NULL,credential_revoked_at=now() WHERE workspace_id=$1 AND active").bind(&c.workspace_id).execute(&mut *tx).await?;
    log_event(
        &mut tx,
        &c.workspace_id,
        None,
        None,
        &c.actor(),
        "sender.revoked",
        json!({}),
        false,
    )
    .await?;
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}
async fn list(State(state): State<Arc<ApiState>>, headers: HeaderMap) -> DlResult<Json<Value>> {
    let c = ctx(&state, &headers).await?;
    let mut tx = state.db.begin().await?;
    texts::lock(&mut tx, &c.workspace_id).await?;
    sender(&mut tx, &c, &headers).await?;
    let swept = texts::sweep(&mut tx, &c.workspace_id).await?;
    let jobs:Value=sqlx::query_scalar("SELECT coalesce(jsonb_agg(jsonb_build_object('id',m.id,'order_no_suffix',right(o.order_no,4),'expires_at',m.expires_at) ORDER BY m.created_at),'[]'::jsonb) FROM dl_messages m JOIN dl_orders o ON o.id=m.order_id WHERE m.workspace_id=$1 AND m.status='queued' AND m.expires_at>now()").bind(&c.workspace_id).fetch_one(&mut *tx).await?;
    tx.commit().await?;
    fire(&state.db, &c.workspace_id, swept);
    Ok(Json(json!({"jobs":jobs})))
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Claim {
    device_id: String,
    available_sims: Vec<AvailableSim>,
    sim_subscription_id: i32,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AvailableSim {
    subscription_id: i32,
    sms_capable: bool,
}
fn sim_ok(configured: Option<i64>, b: &Claim) -> bool {
    b.available_sims.len() <= 16
        && b.available_sims.iter().enumerate().all(|(i, sim)| {
            sim.subscription_id >= 0
                && !b.available_sims[..i]
                    .iter()
                    .any(|other| other.subscription_id == sim.subscription_id)
        })
        && b.sim_subscription_id >= 0
        && configured.is_none_or(|n| n == i64::from(b.sim_subscription_id))
        && b.available_sims
            .iter()
            .any(|sim| sim.subscription_id == b.sim_subscription_id && sim.sms_capable)
}
async fn claim(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(b): Json<Claim>,
) -> DlResult<Json<Value>> {
    let c = ctx(&state, &headers).await?;
    let mut tx = state.db.begin().await?;
    texts::lock(&mut tx, &c.workspace_id).await?;
    let p = sender(&mut tx, &c, &headers).await?;
    if b.device_id != s(&p, "device_id") {
        return Err(DlError::forbidden());
    }
    if !sim_ok(p["sim_subscription_id"].as_i64(), &b) {
        return Err(err("sim_unavailable"));
    }
    let swept = texts::sweep(&mut tx, &c.workspace_id).await?;
    let m = texts::message(&mut tx, &c.workspace_id, &id).await?;
    if m["status"] != "queued" {
        let code = if m["status"] == "expired" {
            "expired"
        } else {
            "already_decided"
        };
        tx.commit().await?;
        fire(&state.db, &c.workspace_id, swept);
        return Err(err(code));
    }
    texts::validate(&mut tx, &m).await?;
    if let Some(code) = texts::blocked(&mut tx, &c.workspace_id, s(&m, "to_e164"), false).await? {
        return Err(err(code));
    }
    sqlx::query("UPDATE dl_messages SET status='sending',sender_phone_id=$2,claimed_at=now(),outcome=outcome||jsonb_build_object('sim_subscription_id',$3::int),updated_at=now() WHERE id=$1 AND status='queued'").bind(&id).bind(s(&p,"id")).bind(b.sim_subscription_id).execute(&mut *tx).await?;
    log_event(
        &mut tx,
        &c.workspace_id,
        Some(s(&m, "order_id")),
        None,
        "phone",
        "text.claimed",
        json!({"message_id":id,"sender_phone_id":p["id"]}),
        false,
    )
    .await?;
    tx.commit().await?;
    fire(&state.db, &c.workspace_id, swept);
    // A dropped HTTP response is ambiguous: the second claim must fail. Native
    // must never retry SMS on timeout; result_timeout transitions to unknown.
    Ok(Json(
        json!({"id":id,"to":m["to_e164"],"body":m["body"],"body_hash":m["body_hash"],"expires_at":m["expires_at"],"sim_subscription_id":b.sim_subscription_id}),
    ))
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ResultBody {
    outcome: String,
    code: Option<String>,
}
fn result_status(b: &ResultBody) -> DlResult<&'static str> {
    match b.outcome.as_str() {
        "submitted" => Ok("submitted"),
        // Only deterministic failures before invoking the SMS service are safe.
        "failed"
            if matches!(
                b.code.as_deref(),
                Some(
                    "permission_denied"
                        | "sim_unavailable"
                        | "invalid_recipient"
                        | "service_unavailable_before_submit"
                )
            ) =>
        {
            Ok("failed")
        }
        "failed" => Ok("unknown"),
        _ => Err(DlError::bad("Outcome must be submitted or failed.")),
    }
}
async fn result(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(b): Json<ResultBody>,
) -> DlResult<Json<Value>> {
    let status = result_status(&b)?;
    let c = ctx(&state, &headers).await?;
    let mut tx = state.db.begin().await?;
    texts::lock(&mut tx, &c.workspace_id).await?;
    let p = sender(&mut tx, &c, &headers).await?;
    let swept = texts::sweep(&mut tx, &c.workspace_id).await?;
    let m = texts::message(&mut tx, &c.workspace_id, &id).await?;
    if s(&m, "sender_phone_id") != s(&p, "id") {
        return Err(DlError::forbidden());
    }
    if m["status"] != "sending" {
        let prior = s(&m, "status").to_string();
        tx.commit().await?;
        fire(&state.db, &c.workspace_id, swept);
        if matches!(prior.as_str(), "submitted" | "failed" | "unknown") {
            return Ok(Json(json!({"status":prior})));
        }
        return Err(err("already_decided"));
    }
    let code = if status == "unknown" {
        "ambiguous_failure"
    } else if status == "submitted" {
        "submitted"
    } else {
        b.code.as_deref().unwrap_or("failed")
    };
    sqlx::query("UPDATE dl_messages SET status=$2,body=NULL,to_e164=NULL,outcome=jsonb_build_object('code',$3::text,'at',now()),updated_at=now() WHERE id=$1").bind(&id).bind(status).bind(code).execute(&mut *tx).await?;
    let event = log_event(
        &mut tx,
        &c.workspace_id,
        Some(s(&m, "order_id")),
        None,
        "phone",
        "text.result",
        json!({"message_id":id,"status":status,"code":code}),
        false,
    )
    .await?;
    tx.commit().await?;
    fire(&state.db, &c.workspace_id, swept);
    fire(
        &state.db,
        &c.workspace_id,
        vec![Emit {
            name: "delivery.text.updated",
            row_id: event.to_string(),
            drivers: None,
            data: json!({"workspace_id":c.workspace_id,"message_id":id,"order_id":m["order_id"],"kind":m["kind"],"status":status,"code":code}),
        }],
    );
    Ok(Json(json!({"status":status})))
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Inbound {
    from_e164: String,
    kind: String,
    at: DateTime<Utc>,
}
async fn inbound(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    Json(b): Json<Inbound>,
) -> DlResult<Json<Value>> {
    if !is_e164(&b.from_e164)
        || !matches!(b.kind.as_str(), "stop" | "start" | "other")
        || b.at > Utc::now() + chrono::Duration::minutes(5)
        || b.at < Utc::now() - chrono::Duration::hours(24)
    {
        return Err(DlError::bad("Invalid inbound classification or timestamp."));
    }
    let c = ctx(&state, &headers).await?;
    let mut tx = state.db.begin().await?;
    texts::lock(&mut tx, &c.workspace_id).await?;
    sender(&mut tx, &c, &headers).await?;
    let swept = texts::sweep(&mut tx, &c.workspace_id).await?;
    let orders:Vec<(String,String)>=sqlx::query_as("SELECT o.id,o.order_no FROM dl_orders o LEFT JOIN dl_reps rp ON rp.id=o.rep_id AND rp.workspace_id=o.workspace_id WHERE o.workspace_id=$1 AND o.anonymized_at IS NULL AND (o.customer_phone=$2 OR rp.phone=$2)").bind(&c.workspace_id).bind(&b.from_e164).fetch_all(&mut *tx).await?;
    if orders.is_empty() {
        return Err(DlError::not_found());
    }
    // Associate only unambiguous business replies. Never upload handset inboxes.
    if let Some((order,))=sqlx::query_as::<_,(String,)>("SELECT min(o.id) FROM dl_orders o JOIN dl_messages m ON m.order_id=o.id WHERE o.workspace_id=$1 AND o.customer_phone=$2 AND o.anonymized_at IS NULL AND m.to_role='customer' AND m.status IN ('submitted','sending','unknown') AND m.approved_at<=$3 AND m.approved_at>$3 - interval '7 days' HAVING count(DISTINCT o.id)=1")
        .bind(&c.workspace_id).bind(&b.from_e164).bind(b.at).fetch_optional(&mut *tx).await? {
        let id=format!("reply_{}_{}",order,b.at.timestamp_millis());
        sqlx::query("INSERT INTO dl_crew_records(id,order_id,kind,label,at) SELECT $1,$2,'reply',$3,$4 FROM dl_orders WHERE id=$2 AND anonymized_at IS NULL FOR SHARE ON CONFLICT DO NOTHING")
            .bind(id).bind(order).bind(&b.kind).bind(b.at).execute(&mut *tx).await?;
    }
    if b.kind == "stop" {
        sqlx::query("INSERT INTO dl_optouts(workspace_id,phone_e164,at,source) VALUES($1,$2,$3,'inbound_stop') ON CONFLICT(workspace_id,phone_e164) DO UPDATE SET at=greatest(dl_optouts.at,EXCLUDED.at),source='inbound_stop',cleared_at=NULL WHERE dl_optouts.at<=EXCLUDED.at AND (dl_optouts.cleared_at IS NULL OR dl_optouts.cleared_at<=EXCLUDED.at)").bind(&c.workspace_id).bind(&b.from_e164).bind(b.at).execute(&mut *tx).await?;
    } else if b.kind == "start" {
        sqlx::query("INSERT INTO dl_optouts(workspace_id,phone_e164,at,source,cleared_at) VALUES($1,$2,$3,'inbound_stop',$3) ON CONFLICT(workspace_id,phone_e164) DO UPDATE SET cleared_at=EXCLUDED.cleared_at WHERE dl_optouts.at<=EXCLUDED.cleared_at AND (dl_optouts.cleared_at IS NULL OR dl_optouts.cleared_at<EXCLUDED.cleared_at)").bind(&c.workspace_id).bind(&b.from_e164).bind(b.at).execute(&mut *tx).await?;
    }
    // Re-read the authoritative optout to prevent late/replayed START/STOP from
    // resurrecting a cleared flag or incorrectly cancelling current messages.
    let at: Option<DateTime<Utc>> = sqlx::query_scalar(
        "SELECT at FROM dl_optouts WHERE workspace_id=$1 AND phone_e164=$2 AND cleared_at IS NULL",
    )
    .bind(&c.workspace_id)
    .bind(&b.from_e164)
    .fetch_optional(&mut *tx)
    .await?;
    if b.kind != "other" {
        sqlx::query(
            "UPDATE dl_orders SET opted_out_at=$3 WHERE workspace_id=$1 AND customer_phone=$2",
        )
        .bind(&c.workspace_id)
        .bind(&b.from_e164)
        .bind(at)
        .execute(&mut *tx)
        .await?;
        sqlx::query("UPDATE dl_reps SET opted_out_at=$3 WHERE workspace_id=$1 AND phone=$2")
            .bind(&c.workspace_id)
            .bind(&b.from_e164)
            .bind(at)
            .execute(&mut *tx)
            .await?;
        if at.is_some() {
            sqlx::query("UPDATE dl_messages SET status='cancelled',body=NULL,to_e164=NULL,outcome=NULL,updated_at=now() WHERE workspace_id=$1 AND to_e164=$2 AND status IN ('held','queued')").bind(&c.workspace_id).bind(&b.from_e164).execute(&mut *tx).await?;
        }
    }
    let event = log_event(
        &mut tx,
        &c.workspace_id,
        None,
        None,
        "phone",
        if b.kind == "other" {
            "customer.replied"
        } else {
            "customer.optout"
        },
        json!({"matched_orders":orders.len(),"kind":b.kind}),
        false,
    )
    .await?;
    tx.commit().await?;
    fire(&state.db, &c.workspace_id, swept);
    fire(
        &state.db,
        &c.workspace_id,
        vec![Emit {
            name: if b.kind == "other" {
                "delivery.customer.request"
            } else {
                "delivery.customer.optout"
            },
            row_id: event.to_string(),
            drivers: None,
            data: json!({"workspace_id":c.workspace_id,"matched_orders":orders.len()}),
        }],
    );
    if b.kind == "other" {
        let users:Vec<String>=sqlx::query_scalar("SELECT user_id FROM dl_members WHERE workspace_id=$1 AND role IN ('owner','dispatcher')").bind(&c.workspace_id).fetch_all(&state.db).await?;
        for (order, no) in &orders {
            super::notify::spawn_crew_push(
                state.db.clone(),
                c.workspace_id.clone(),
                users.clone(),
                format!("A customer replied about order {}", no),
                format!("delivery:{order}"),
            );
        }
    }
    Ok(Json(json!({"matched_orders":orders.len()})))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn selected_sim_must_be_available_and_match_registration() {
        let b = Claim {
            device_id: "phone".into(),
            sim_subscription_id: 2,
            available_sims: vec![AvailableSim {
                subscription_id: 2,
                sms_capable: true,
            }],
        };
        assert!(sim_ok(Some(2), &b));
        assert!(!sim_ok(Some(1), &b));
        assert!(sim_ok(None, &b));
        assert!(!sim_ok(
            None,
            &Claim {
                available_sims: vec![],
                ..b
            }
        ));
    }
    #[test]
    fn ambiguous_failure_never_becomes_retryable() {
        assert_eq!(
            result_status(&ResultBody {
                outcome: "failed".into(),
                code: Some("timeout".into())
            })
            .unwrap(),
            "unknown"
        );
        assert_eq!(
            result_status(&ResultBody {
                outcome: "failed".into(),
                code: Some("permission_denied".into())
            })
            .unwrap(),
            "failed"
        );
        assert!(result_status(&ResultBody {
            outcome: "delivered".into(),
            code: None
        })
        .is_err());
    }
    #[test]
    fn sender_credential_is_not_a_device_id() {
        let mut h = HeaderMap::new();
        h.insert("x-delivery-sender-token", "phone-id".parse().unwrap());
        assert!(credential(&h).is_err());
    }
}

#[cfg(test)]
mod integration_tests {
    use super::super::texts::integration_tests::{app, approval, fixture, held, request, PHONE};
    use super::*;
    async fn registration(app: Router) -> Value {
        let (status, p) = request(
            app,
            "POST",
            "/api/v2/delivery/sender-phone",
            "owner",
            None,
            json!({"device_id":PHONE,"label":"Business Android","sim_subscription_id":2}),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{p}");
        assert!(p["sender_phone"].get("credential_hash").is_none());
        p
    }
    fn claim_body() -> Value {
        json!({"device_id":PHONE,"sim_subscription_id":2,"available_sims":[{"subscription_id":2,"sms_capable":true}]})
    }
    #[tokio::test]
    async fn private_setup_inventory_and_recipients_require_owner_and_scoped_sender() {
        let state = fixture().await;
        let app = app(state.clone());
        let (status, inventory) = request(
            app.clone(),
            "GET",
            "/api/v2/delivery/sender-phone/devices",
            "owner",
            None,
            Value::Null,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(inventory["devices"][0]["id"], PHONE);
        assert_eq!(inventory["devices"][0]["runtime_linked"], true);
        assert!(inventory["devices"][0].get("serial").is_none());
        assert!(inventory["devices"][0].get("credential_hash").is_none());
        assert_eq!(
            request(
                app.clone(),
                "GET",
                "/api/v2/delivery/sender-phone/devices",
                "dispatcher",
                None,
                Value::Null
            )
            .await
            .0,
            StatusCode::FORBIDDEN
        );
        let path = "/api/v2/delivery/outbox/recipients";
        assert_eq!(
            request(app.clone(), "GET", path, "owner", None, Value::Null)
                .await
                .0,
            StatusCode::UNAUTHORIZED
        );
        let p = registration(app.clone()).await;
        let token = s(&p, "sender_token");
        sqlx::query("INSERT INTO dl_optouts(workspace_id,phone_e164,source) VALUES('w','+16125550100','manual')").execute(&state.db).await.unwrap();
        let (status, contacts) =
            request(app.clone(), "GET", path, "owner", Some(token), Value::Null).await;
        assert_eq!(status, StatusCode::OK);
        assert!(
            contacts["recipients"]
                .as_array()
                .unwrap()
                .contains(&json!("+16125550100")),
            "opted-out customer must still be able to START"
        );
        assert!(contacts
            .as_object()
            .unwrap()
            .keys()
            .all(|k| k == "recipients" || k == "next"));
        let (_, page) = request(
            app.clone(),
            "GET",
            "/api/v2/delivery/outbox/recipients?after=%2B19999999999",
            "owner",
            Some(token),
            Value::Null,
        )
        .await;
        assert_eq!(page["recipients"], json!([]));
        assert_eq!(
            request(
                app.clone(),
                "GET",
                path,
                "dispatcher",
                Some(token),
                Value::Null
            )
            .await
            .0,
            StatusCode::UNAUTHORIZED
        );
        sqlx::query("UPDATE runtime_devices SET revoked_at=now() WHERE id=(SELECT runtime_id FROM registered_phones WHERE id::text=$1)").bind(PHONE).execute(&state.db).await.unwrap();
        assert_eq!(
            request(app.clone(), "GET", path, "owner", Some(token), Value::Null)
                .await
                .0,
            StatusCode::UNAUTHORIZED
        );
        let (_, inventory) = request(
            app,
            "GET",
            "/api/v2/delivery/sender-phone/devices",
            "owner",
            None,
            Value::Null,
        )
        .await;
        assert_eq!(inventory["devices"], json!([]));
    }
    #[tokio::test]
    async fn registered_device_claims_once_and_terminal_results_scrub_review() {
        let state = fixture().await;
        let app = app(state.clone());
        let p = registration(app.clone()).await;
        let token = s(&p, "sender_token");
        let h = held(app.clone(), "order", "received").await;
        let path = format!("/api/v2/delivery/outbox/{}/claim", s(&h, "id"));
        assert_eq!(
            request(
                app.clone(),
                "POST",
                &path,
                "owner",
                Some(token),
                claim_body()
            )
            .await
            .0,
            StatusCode::CONFLICT
        );
        assert_eq!(
            approval(app.clone(), &h, "android_sheet").await["status"],
            "queued"
        );
        assert_eq!(
            request(app.clone(), "POST", &path, "owner", None, claim_body())
                .await
                .0,
            StatusCode::UNAUTHORIZED
        );
        assert_eq!(
            request(
                app.clone(),
                "POST",
                &path,
                "dispatcher",
                Some(token),
                claim_body()
            )
            .await
            .0,
            StatusCode::UNAUTHORIZED
        );
        let jobs = request(
            app.clone(),
            "GET",
            "/api/v2/delivery/outbox",
            "owner",
            Some(token),
            Value::Null,
        )
        .await
        .1;
        assert_eq!(jobs["jobs"][0]["id"], h["id"]);
        assert!(jobs["jobs"][0].get("body").is_none());
        assert!(jobs["jobs"][0].get("to").is_none());
        let (status, job) = request(
            app.clone(),
            "POST",
            &path,
            "owner",
            Some(token),
            claim_body(),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(job["to"], "+16125550100");
        assert_eq!(job["body"], h["body"]);
        assert_eq!(job["body_hash"], h["body_hash"]);
        assert_eq!(
            request(
                app.clone(),
                "POST",
                &path,
                "owner",
                Some(token),
                claim_body()
            )
            .await
            .0,
            StatusCode::CONFLICT
        );
        let result_path = format!("/api/v2/delivery/outbox/{}/result", s(&h, "id"));
        let result = request(
            app.clone(),
            "POST",
            &result_path,
            "owner",
            Some(token),
            json!({"outcome":"submitted"}),
        )
        .await;
        assert_eq!(result.1["status"], "submitted");
        let (_, summary) = request(
            app.clone(),
            "GET",
            &format!("/api/v2/delivery/messages/{}", s(&h, "id")),
            "owner",
            None,
            Value::Null,
        )
        .await;
        assert!(summary.get("body").is_none());
        assert!(summary.get("recipient_e164").is_none());
        let row: (Option<String>, Option<String>) =
            sqlx::query_as("SELECT body,to_e164 FROM dl_messages WHERE id=$1")
                .bind(s(&h, "id"))
                .fetch_one(&state.db)
                .await
                .unwrap();
        assert_eq!(row, (None, None));
    }
    #[tokio::test]
    async fn sender_rotation_and_registration_ownership_are_enforced() {
        let state = fixture().await;
        let app = app(state.clone());
        let forged = request(
            app.clone(),
            "POST",
            "/api/v2/delivery/sender-phone",
            "owner",
            None,
            json!({"device_id":"arbitrary-string","label":"Forged"}),
        )
        .await;
        assert_eq!(forged.0, StatusCode::FORBIDDEN);
        let first = registration(app.clone()).await;
        let second = registration(app.clone()).await;
        assert_ne!(first["sender_token"], second["sender_token"]);
        assert_eq!(
            request(
                app.clone(),
                "GET",
                "/api/v2/delivery/outbox",
                "owner",
                Some(s(&first, "sender_token")),
                Value::Null
            )
            .await
            .0,
            StatusCode::UNAUTHORIZED
        );
        assert_eq!(
            request(
                app.clone(),
                "GET",
                "/api/v2/delivery/outbox",
                "owner",
                Some(s(&second, "sender_token")),
                Value::Null
            )
            .await
            .0,
            StatusCode::OK
        );
        assert_eq!(
            request(
                app.clone(),
                "DELETE",
                "/api/v2/delivery/sender-phone",
                "owner",
                None,
                Value::Null
            )
            .await
            .0,
            StatusCode::NO_CONTENT
        );
        assert_eq!(
            request(
                app,
                "GET",
                "/api/v2/delivery/outbox",
                "owner",
                Some(s(&second, "sender_token")),
                Value::Null
            )
            .await
            .0,
            StatusCode::UNAUTHORIZED
        );
        let hashes: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM dl_sender_phones WHERE credential_hash IS NOT NULL",
        )
        .fetch_one(&state.db)
        .await
        .unwrap();
        assert_eq!(hashes, 0);
    }
    #[tokio::test]
    async fn optouts_require_known_recipients_and_reject_reply_content() {
        let state = fixture().await;
        let app = app(state.clone());
        let p = registration(app.clone()).await;
        let token = s(&p, "sender_token");
        let h = held(app.clone(), "order", "received").await;
        let path = "/api/v2/delivery/outbox/inbound";
        let at = Utc::now();
        assert_eq!(
            request(
                app.clone(),
                "POST",
                path,
                "owner",
                Some(token),
                json!({"from_e164":"+16125559999","kind":"stop","at":at})
            )
            .await
            .0,
            StatusCode::NOT_FOUND
        );
        assert_eq!(
            request(
                app.clone(),
                "POST",
                path,
                "owner",
                Some(token),
                json!({"from_e164":"+16125550100","kind":"other","at":at,"body":"Private reply"})
            )
            .await
            .0,
            StatusCode::UNPROCESSABLE_ENTITY
        );
        let (status, b) = request(
            app.clone(),
            "POST",
            path,
            "owner",
            Some(token),
            json!({"from_e164":"+16125550100","kind":"stop","at":at}),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(b["matched_orders"], 1);
        let row: (String, Option<String>, Option<String>) =
            sqlx::query_as("SELECT status,body,to_e164 FROM dl_messages WHERE id=$1")
                .bind(s(&h, "id"))
                .fetch_one(&state.db)
                .await
                .unwrap();
        assert_eq!(row, ("cancelled".into(), None, None));
        // A fresh requested update, not the cancelled received message's
        // idempotency key: terminal messages must never be resurrected.
        let new_hold = held(app.clone(), "order", "update").await;
        assert_eq!(new_hold["blocked"], "opted_out");
        request(
            app.clone(),
            "POST",
            path,
            "owner",
            Some(token),
            json!({"from_e164":"+16125550100","kind":"start","at":at-chrono::Duration::seconds(1)}),
        )
        .await;
        assert_eq!(
            approval(app.clone(), &new_hold, "delivery_app").await["code"],
            "already_decided"
        );
        request(
            app.clone(),
            "POST",
            path,
            "owner",
            Some(token),
            json!({"from_e164":"+16125550100","kind":"start","at":at+chrono::Duration::seconds(1)}),
        )
        .await;
        // START clears the optout, but cannot resurrect a cancelled hold
        // whose recipient/body have already been scrubbed.
        let opted_out: Option<DateTime<Utc>> = sqlx::query_scalar(
            "SELECT opted_out_at FROM dl_orders WHERE id='order'",
        ).fetch_one(&state.db).await.unwrap();
        assert!(opted_out.is_none());
        assert_eq!(approval(app, &new_hold, "delivery_app").await["code"], "already_decided");
    }
    #[tokio::test]
    async fn claimed_timeout_becomes_unknown_and_never_requeues() {
        let state = fixture().await;
        let app = app(state.clone());
        let p = registration(app.clone()).await;
        let token = s(&p, "sender_token");
        let h = held(app.clone(), "order", "received").await;
        approval(app.clone(), &h, "delivery_app").await;
        let path = format!("/api/v2/delivery/outbox/{}/claim", s(&h, "id"));
        assert_eq!(
            request(
                app.clone(),
                "POST",
                &path,
                "owner",
                Some(token),
                claim_body()
            )
            .await
            .0,
            StatusCode::OK
        );
        sqlx::query("UPDATE dl_messages SET claimed_at=now()-interval '11 minutes' WHERE id=$1")
            .bind(s(&h, "id"))
            .execute(&state.db)
            .await
            .unwrap();
        request(
            app.clone(),
            "GET",
            "/api/v2/delivery/outbox",
            "owner",
            Some(token),
            Value::Null,
        )
        .await;
        let again = held(app.clone(), "order", "received").await;
        assert_eq!(again["status"], "unknown");
        assert!(again.get("body").is_none());
        assert!(again.get("recipient_e164").is_none());
        assert_eq!(
            request(app, "POST", &path, "owner", Some(token), claim_body())
                .await
                .0,
            StatusCode::CONFLICT
        );
    }
    #[tokio::test]
    async fn claim_rechecks_stale_order_and_kill_switch_and_optout() {
        let state = fixture().await;
        let app = app(state.clone());
        let p = registration(app.clone()).await;
        let token = s(&p, "sender_token");
        let h = held(app.clone(), "order", "received").await;
        approval(app.clone(), &h, "delivery_app").await;
        let path = format!("/api/v2/delivery/outbox/{}/claim", s(&h, "id"));
        sqlx::query("UPDATE dl_workspaces SET sms_enabled=false WHERE id='w'")
            .execute(&state.db)
            .await
            .unwrap();
        assert_eq!(
            request(
                app.clone(),
                "POST",
                &path,
                "owner",
                Some(token),
                claim_body()
            )
            .await
            .1["error"],
            "sms_disabled"
        );
        sqlx::query("UPDATE dl_workspaces SET sms_enabled=true WHERE id='w'")
            .execute(&state.db)
            .await
            .unwrap();
        sqlx::query("INSERT INTO dl_optouts(workspace_id,phone_e164,source) VALUES('w','+16125550100','manual')").execute(&state.db).await.unwrap();
        assert_eq!(
            request(
                app.clone(),
                "POST",
                &path,
                "owner",
                Some(token),
                claim_body()
            )
            .await
            .1["error"],
            "opted_out"
        );
        sqlx::query("UPDATE dl_optouts SET cleared_at=now();")
            .execute(&state.db)
            .await
            .unwrap();
        sqlx::query("UPDATE dl_orders SET revision=revision+1,customer_phone='+16125550999' WHERE id='order'").execute(&state.db).await.unwrap();
        assert_eq!(
            request(app, "POST", &path, "owner", Some(token), claim_body())
                .await
                .1["error"],
            "changed"
        );
    }
    #[tokio::test]
    async fn concurrent_claims_return_exactly_one_dispatch_body() {
        let base = fixture().await;
        let schema: String = sqlx::query_scalar("SELECT current_schema()")
            .fetch_one(&base.db)
            .await
            .unwrap();
        let pool = sqlx::postgres::PgPoolOptions::new()
            .max_connections(4)
            .after_connect(move |conn, _| {
                let schema = schema.clone();
                Box::pin(async move {
                    sqlx::query(&format!("SET search_path TO {schema},public"))
                        .execute(conn)
                        .await?;
                    Ok(())
                })
            })
            .connect_with(base.db.connect_options().as_ref().clone())
            .await
            .unwrap();
        let mut state = Arc::try_unwrap(base).ok().unwrap();
        state.db = pool;
        let state = Arc::new(state);
        let app = app(state.clone());
        let p = registration(app.clone()).await;
        let token = s(&p, "sender_token");
        let h = held(app.clone(), "order", "received").await;
        approval(app.clone(), &h, "delivery_app").await;
        let (_, review) = request(
            app.clone(),
            "GET",
            &format!("/api/v2/delivery/messages/{}", s(&h, "id")),
            "owner",
            None,
            Value::Null,
        )
        .await;
        assert_eq!(review["status"], "queued");
        assert_eq!(review["recipient_e164"], "+16125550100");
        let path = format!("/api/v2/delivery/outbox/{}/claim", s(&h, "id"));
        let (a, b) = tokio::join!(
            request(
                app.clone(),
                "POST",
                &path,
                "owner",
                Some(token),
                claim_body()
            ),
            request(
                app.clone(),
                "POST",
                &path,
                "owner",
                Some(token),
                claim_body()
            )
        );
        let rows = [a, b];
        assert_eq!(rows.iter().filter(|r| r.0 == StatusCode::OK).count(), 1);
        assert_eq!(rows.iter().filter(|r| r.1.get("body").is_some()).count(), 1);
        assert_eq!(
            rows.iter().filter(|r| r.0 == StatusCode::CONFLICT).count(),
            1
        );
        // A replacement credential is bound to a new sender row; it cannot
        // report the first row's claim even on the same physical registered phone.
        let replacement = registration(app.clone()).await;
        let path = format!("/api/v2/delivery/outbox/{}/result", s(&h, "id"));
        assert_eq!(
            request(
                app.clone(),
                "POST",
                &path,
                "owner",
                Some(token),
                json!({"outcome":"submitted"})
            )
            .await
            .0,
            StatusCode::UNAUTHORIZED
        );
        assert_eq!(
            request(
                app,
                "POST",
                &path,
                "owner",
                Some(s(&replacement, "sender_token")),
                json!({"outcome":"submitted"})
            )
            .await
            .0,
            StatusCode::FORBIDDEN
        );
        let status: String = sqlx::query_scalar("SELECT status FROM dl_messages WHERE id=$1")
            .bind(s(&h, "id"))
            .fetch_one(&state.db)
            .await
            .unwrap();
        assert_eq!(status, "sending");
    }
}
