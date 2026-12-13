//! Square hosted links only. Credentials remain in open-connector.
use super::{ctx, log_event, new_id, Cap, DlError, DlResult, Emit, BASE};
use crate::ApiState;
use axum::{
    body::Bytes,
    extract::{Path, State},
    http::{HeaderMap, StatusCode},
    routing::{get, post},
    Json, Router,
};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use sqlx::Row;
use std::{sync::Arc, time::Duration};

pub fn routes() -> Router<Arc<ApiState>> {
    Router::new()
        .route(&format!("{BASE}/square/connect"), post(connect))
        .route(&format!("{BASE}/square/status"), get(status))
        .route(&format!("{BASE}/square/location"), post(location))
        .route(&format!("{BASE}/square/disconnect"), post(disconnect))
        .route(&format!("{BASE}/orders/:id/pay-link"), post(pay_link))
        .layer(axum::middleware::from_fn(
            super::square_webhook::start_worker,
        ))
}

#[cfg(test)]
tokio::task_local! {
    pub(super) static TEST_CONFIG: std::collections::HashMap<&'static str,String>;
}

pub(super) fn config(name: &str) -> Option<String> {
    #[cfg(test)]
    if let Ok(value) = TEST_CONFIG.try_with(|values| values.get(name).cloned()) {
        return value;
    }
    std::env::var(name).ok()
}

fn unavailable() -> DlError {
    DlError::new(StatusCode::SERVICE_UNAVAILABLE, "square_not_connected",
        "Configure the Square OAuth app in open-connector, OPEN_CONNECTOR_URL, OPEN_CONNECTOR_TOKEN and OPEN_CONNECTOR_ADMIN_TOKEN, then connect Square.")
}

/// The only Square actions delivery is allowed to run; there is no charge action.
#[derive(Clone, Copy)]
pub(super) enum Action {
    ListLocations,
    CreatePaymentLink,
    RetrievePaymentLink,
    GetPayment,
}
impl Action {
    fn name(self) -> &'static str {
        match self {
            Self::ListLocations => "list_locations",
            Self::CreatePaymentLink => "create_payment_link",
            Self::RetrievePaymentLink => "retrieve_payment_link",
            Self::GetPayment => "get_payment",
        }
    }
}

/// Read server configuration only; never accept a URL, alias or token from a caller.
async fn connector(
    alias: &str,
    method: reqwest::Method,
    path: &str,
    input: Option<Value>,
    admin: bool,
) -> DlResult<Value> {
    let base = config("OPEN_CONNECTOR_URL")
        .filter(|v| !v.trim().is_empty())
        .ok_or_else(unavailable)?;
    let base = reqwest::Url::parse(base.trim()).map_err(|_| unavailable())?;
    if !matches!(base.scheme(), "http" | "https")
        || !base.username().is_empty()
        || base.password().is_some()
        || base.query().is_some()
        || base.fragment().is_some()
    {
        return Err(unavailable());
    }
    let token = config(if admin {
        "OPEN_CONNECTOR_ADMIN_TOKEN"
    } else {
        "OPEN_CONNECTOR_TOKEN"
    })
    .filter(|v| !v.trim().is_empty())
    .ok_or_else(unavailable)?;
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(12))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|_| unavailable())?;
    let mut request = client
        .request(
            method.clone(),
            format!("{}{}", base.as_str().trim_end_matches('/'), path),
        )
        .bearer_auth(token)
        .header("x-oo-connector-alias", alias);
    if let Some(input) = input {
        request = request.json(&input);
    }
    let response = request.send().await.map_err(|_| unavailable())?;
    if !response.status().is_success() {
        if admin && method == reqwest::Method::DELETE && response.status() == StatusCode::NOT_FOUND
        {
            return Ok(Value::Null);
        }
        return Err(unavailable());
    }
    // Disconnect may have an empty 204 response.
    if response.status() == StatusCode::NO_CONTENT {
        return Ok(Value::Null);
    }
    response.json().await.map_err(|_| unavailable())
}

pub(super) async fn action(alias: &str, action: Action, input: Value) -> DlResult<Value> {
    let result = connector(
        alias,
        reqwest::Method::POST,
        &format!("/v1/actions/square.{}", action.name()),
        Some(json!({"input": input})),
        false,
    )
    .await?;
    if result["success"] != true {
        return Err(unavailable());
    }
    result.get("data").cloned().ok_or_else(unavailable)
}

fn seller_locations(value: &Value) -> DlResult<(String, Vec<Value>)> {
    let locations: Vec<Value> = value["locations"]
        .as_array()
        .ok_or_else(unavailable)?
        .iter()
        .filter(|l| l["status"] == "ACTIVE" && l["currency"] == "USD" && l["id"].as_str().is_some())
        .cloned()
        .collect();
    let merchant = locations
        .first()
        .and_then(|l| l["merchant_id"].as_str())
        .filter(|s| !s.is_empty())
        .ok_or_else(unavailable)?
        .to_string();
    if locations.iter().any(|l| l["merchant_id"] != merchant) {
        return Err(unavailable());
    }
    Ok((merchant, locations))
}

async fn connect(State(state): State<Arc<ApiState>>, headers: HeaderMap) -> DlResult<Json<Value>> {
    let c = ctx(&state, &headers).await?;
    c.need(Cap::OwnerOnly)?;
    let result = connector(
        &c.workspace_id,
        reqwest::Method::POST,
        "/api/oauth/authorizations",
        Some(json!({"service":"square", "connectionName":c.workspace_id})),
        true,
    )
    .await?;
    let url = result["authorizationUrl"]
        .as_str()
        .ok_or_else(unavailable)?;
    let parsed = reqwest::Url::parse(url).map_err(|_| unavailable())?;
    if parsed.scheme() != "https"
        || !matches!(
            parsed.host_str(),
            Some("connect.squareup.com" | "connect.squareupsandbox.com")
        )
        || parsed.path() != "/oauth2/authorize"
        || parsed.query_pairs().all(|(k, _)| k != "state")
    {
        return Err(unavailable());
    }
    Ok(Json(json!({"connect_url":url})))
}

async fn status(State(state): State<Arc<ApiState>>, headers: HeaderMap) -> DlResult<Json<Value>> {
    let c = ctx(&state, &headers).await?;
    c.need(Cap::OrdersWrite)?;
    let mut tx = state.db.begin().await?;
    let row = sqlx::query("SELECT square_merchant_id, square_location_id FROM dl_workspaces WHERE id=$1 AND deleted_at IS NULL FOR UPDATE")
        .bind(&c.workspace_id).fetch_one(&mut *tx).await?;
    let old: Option<String> = row.try_get("square_merchant_id")?;
    let selected: Option<String> = row.try_get("square_location_id")?;
    let result = action(&c.workspace_id, Action::ListLocations, json!({}))
        .await
        .and_then(|v| seller_locations(&v));
    let (merchant, locations) = match result {
        Ok(v) => v,
        Err(e) => {
            return Ok(Json(
                json!({"connected":false,"merchant_id":old,"location_id":selected,"locations":[],"error":e.code,"message":e.message}),
            ))
        }
    };
    if old.as_deref().is_some_and(|v| v != merchant) {
        let has_history: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM dl_payment_links p JOIN dl_orders o ON o.id=p.order_id WHERE o.workspace_id=$1) OR EXISTS(SELECT 1 FROM dl_events WHERE workspace_id=$1 AND kind='square.link.intent')")
            .bind(&c.workspace_id).fetch_one(&mut *tx).await?;
        if has_history {
            return Err(DlError::new(
                StatusCode::CONFLICT,
                "square_merchant_changed",
                "Reconnect the original Square merchant to preserve payment history.",
            ));
        }
    }
    let selected = selected.filter(|id| locations.iter().any(|l| l["id"] == *id));
    sqlx::query("UPDATE dl_workspaces SET square_connection_alias=id, square_merchant_id=$2, square_location_id=$3, updated_at=now() WHERE id=$1")
        .bind(&c.workspace_id).bind(&merchant).bind(&selected).execute(&mut *tx).await?;
    tx.commit().await?;
    Ok(Json(
        json!({"connected":true,"merchant_id":merchant,"location_id":selected,"locations":locations.iter().map(|l| json!({"id":l["id"],"name":l["name"]})).collect::<Vec<_>>()}),
    ))
}

async fn location(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    body: Bytes,
) -> DlResult<Json<Value>> {
    let c = ctx(&state, &headers).await?;
    c.need(Cap::OwnerOnly)?;
    let b = super::body_object(&body)?;
    let id = b
        .get("location_id")
        .and_then(Value::as_str)
        .ok_or_else(|| DlError::missing_fields(&["location_id"]))?;
    let mut tx = state.db.begin().await?;
    let old: Option<String> =
        sqlx::query_scalar("SELECT square_merchant_id FROM dl_workspaces WHERE id=$1 FOR UPDATE")
            .bind(&c.workspace_id)
            .fetch_one(&mut *tx)
            .await?;
    let (merchant, locations) =
        seller_locations(&action(&c.workspace_id, Action::ListLocations, json!({})).await?)?;
    if old.as_deref() != Some(merchant.as_str()) {
        return Err(DlError::bad(
            "Refresh Square status before choosing a location.",
        ));
    }
    if !locations.iter().any(|l| l["id"] == id) {
        return Err(DlError::bad(
            "Choose an active USD location from Square status.",
        ));
    }
    sqlx::query("UPDATE dl_workspaces SET square_location_id=$2, square_connection_alias=id, updated_at=now() WHERE id=$1")
        .bind(&c.workspace_id).bind(id).execute(&mut *tx).await?;
    tx.commit().await?;
    Ok(Json(json!({"status":"connected"})))
}

async fn disconnect(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
) -> DlResult<StatusCode> {
    let c = ctx(&state, &headers).await?;
    c.need(Cap::OwnerOnly)?;
    let mut tx = state.db.begin().await?;
    sqlx::query("SELECT id FROM dl_workspaces WHERE id=$1 FOR UPDATE")
        .bind(&c.workspace_id)
        .fetch_one(&mut *tx)
        .await?;
    connector(
        &c.workspace_id,
        reqwest::Method::DELETE,
        "/api/connections/square",
        Some(json!({"connectionName":c.workspace_id})),
        true,
    )
    .await?;
    // Retain merchant binding for historical links. Disconnect never cancels checkout.
    sqlx::query("UPDATE dl_workspaces SET square_connection_alias=NULL, square_location_id=NULL, updated_at=now() WHERE id=$1")
        .bind(&c.workspace_id).execute(&mut *tx).await?;
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}

fn price(order: &Value, b: &serde_json::Map<String, Value>) -> DlResult<i64> {
    let amount = order["price_cents"]
        .as_i64()
        .filter(|v| *v > 0 && *v <= i32::MAX as i64)
        .ok_or_else(|| DlError::missing_fields(&["price_cents"]))?;
    if b.get("amount_cents")
        .is_some_and(|v| v.as_i64() != Some(amount))
    {
        return Err(DlError::bad(
            "Edit the order price before creating its payment link.",
        ));
    }
    Ok(amount)
}

async fn pay_link(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
    body: Bytes,
) -> DlResult<(StatusCode, Json<Value>)> {
    let c = ctx(&state, &headers).await?;
    c.need(Cap::OrdersWrite)?;
    let b = super::body_object(&body)?;
    if b.keys()
        .any(|k| !["amount_cents", "note", "revision"].contains(&k.as_str()))
    {
        return Err(DlError::bad("Unsupported payment link field."));
    }
    let note = match b.get("note") {
        None => None,
        Some(Value::String(s)) if s.is_empty() => None,
        Some(Value::String(s)) if s.chars().count() <= 500 => Some(s.clone()),
        _ => return Err(DlError::bad("Note must be at most 500 characters.")),
    };
    let mut tx = state.db.begin().await?;
    let workspace: Value = sqlx::query_scalar("SELECT to_jsonb(w) FROM dl_workspaces w WHERE id=$1 AND deleted_at IS NULL FOR NO KEY UPDATE")
        .bind(&c.workspace_id).fetch_one(&mut *tx).await?;
    let order: Value = sqlx::query_scalar(
        "SELECT to_jsonb(o) FROM dl_orders o WHERE id=$1 AND workspace_id=$2 FOR NO KEY UPDATE",
    )
    .bind(&id)
    .bind(&c.workspace_id)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(DlError::not_found)?;
    let revision = order["revision"].as_i64().ok_or_else(DlError::internal)?;
    let given = if let Some(value) = b.get("revision") {
        Some(
            value
                .as_i64()
                .filter(|v| *v > 0)
                .ok_or_else(|| DlError::bad("Revision must be a positive integer."))?,
        )
    } else if let Some(value) = headers.get("if-match") {
        Some(
            value
                .to_str()
                .ok()
                .and_then(|v| v.trim().trim_matches('"').parse::<i64>().ok())
                .filter(|v| *v > 0)
                .ok_or_else(|| DlError::bad("If-Match must contain the order revision."))?,
        )
    } else {
        None
    };
    if let Some(given) = given {
        if given != revision {
            return Err(DlError::revision_conflict(revision));
        }
    }
    if order["status"] == "cancelled"
        || order["anonymized_at"].is_string()
        || matches!(order["payment_status"].as_str(), Some("paid" | "refunded"))
    {
        return Err(DlError::new(
            StatusCode::CONFLICT,
            "payment_unavailable",
            "This order cannot receive a payment link.",
        ));
    }
    let amount = price(&order, &b)?;
    let location = workspace["square_location_id"]
        .as_str()
        .ok_or_else(unavailable)?;
    if workspace["square_connection_alias"].as_str() != Some(c.workspace_id.as_str()) {
        return Err(unavailable());
    }
    // Recheck live ownership before creating a checkout. Never trust a caller's location.
    let (merchant, locations) =
        seller_locations(&action(&c.workspace_id, Action::ListLocations, json!({})).await?)?;
    if workspace["square_merchant_id"] != merchant || !locations.iter().any(|l| l["id"] == location)
    {
        return Err(unavailable());
    }
    let existing: Option<Value> = sqlx::query_scalar("SELECT to_jsonb(p) FROM dl_payment_links p WHERE order_id=$1 ORDER BY created_at DESC LIMIT 1")
        .bind(&id).fetch_optional(&mut *tx).await?;
    if let Some(p) = existing {
        if p["status"] == "open" && p["amount_cents"] == amount {
            // Verify the persisted link, never an id supplied in a request.
            let live = action(
                &c.workspace_id,
                Action::RetrievePaymentLink,
                json!({"id":p["square_link_id"]}),
            )
            .await?;
            if live["id"] != p["square_link_id"] || live["order_id"] != p["square_order_id"] {
                return Err(unavailable());
            }
            return Ok((
                StatusCode::CREATED,
                Json(json!({"payment":{"url":p["url"],"amount_cents":amount,"status":"open"}})),
            ));
        }
        return Err(DlError::new(StatusCode::CONFLICT,"payment_link_exists","A payment link already exists. Resolve it in Square before changing this order's payment."));
    }
    // Commit an immutable request identity BEFORE contacting Square. A process
    // death after Square succeeds must not mint a second link on a later revision.
    // Only ids and a note digest are persisted here, never the note itself.
    let note_hash = format!(
        "{:x}",
        Sha256::digest(note.as_deref().unwrap_or("").as_bytes())
    );
    let intent: Option<Value> = sqlx::query_scalar("SELECT payload FROM dl_events WHERE workspace_id=$1 AND order_id=$2 AND kind='square.link.intent' ORDER BY id DESC LIMIT 1")
        .bind(&c.workspace_id).bind(&id).fetch_optional(&mut *tx).await?;
    let intent = if let Some(intent) = intent {
        if intent["amount_cents"] != amount
            || intent["location_id"] != location
            || intent["merchant_id"] != merchant
            || intent["note_hash"] != note_hash
        {
            return Err(DlError::new(StatusCode::CONFLICT,"payment_link_pending","Retry the original payment link request before changing its price, note or Square location."));
        }
        intent
    } else {
        let intent = json!({"idempotency_key":format!("{id}:{revision}:{amount}"),"amount_cents":amount,"location_id":location,"merchant_id":merchant,"note_hash":note_hash});
        // The inbox has no parent FK locks; this independent transaction can
        // commit while the outer transaction serializes order writes.
        let mut durable = state.db.begin().await?;
        log_event(
            &mut durable,
            &c.workspace_id,
            Some(&id),
            None,
            &c.actor(),
            "square.link.intent",
            intent.clone(),
            false,
        )
        .await?;
        durable.commit().await?;
        intent
    };
    let mut input = json!({"idempotency_key":intent["idempotency_key"],"location_id":location,
        "name":"Delivery payment","amount_cents":amount,"currency":"USD"});
    if let Some(note) = note {
        input["note"] = json!(note);
    }
    let link = action(&c.workspace_id, Action::CreatePaymentLink, input).await?;
    let link_id = link["id"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or_else(unavailable)?;
    let square_order = link["order_id"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or_else(unavailable)?;
    let url = link["url"].as_str().ok_or_else(unavailable)?;
    if reqwest::Url::parse(url).ok().map_or(true, |u| {
        u.scheme() != "https"
            || u.host_str().is_none()
            || !u.username().is_empty()
            || u.password().is_some()
    }) {
        return Err(unavailable());
    }
    sqlx::query("INSERT INTO dl_payment_links (id,order_id,square_link_id,square_order_id,url,amount_cents,created_by) VALUES ($1,$2,$3,$4,$5,$6,$7)")
        .bind(new_id("dlpl_")).bind(&id).bind(link_id).bind(square_order).bind(url).bind(amount as i32).bind(c.actor()).execute(&mut *tx).await?;
    sqlx::query("UPDATE dl_orders SET square_link_id=$2, payment_status='link_sent', revision=revision+1, updated_at=now() WHERE id=$1")
        .bind(&id).bind(link_id).execute(&mut *tx).await?;
    let event = payment_event(&mut tx, &c.workspace_id, &id, &c.actor(), "link_sent").await?;
    tx.commit().await?;
    super::fire(&state.db, &c.workspace_id, vec![event]);
    Ok((
        StatusCode::CREATED,
        Json(json!({"payment":{"url":url,"amount_cents":amount,"status":"open"}})),
    ))
}

pub(super) async fn payment_event(
    conn: &mut sqlx::PgConnection,
    workspace: &str,
    order: &str,
    actor: &str,
    status: &str,
) -> DlResult<Emit> {
    let data = json!({"workspace_id":workspace,"order_id":order,"payment_status":status});
    let id = log_event(
        conn,
        workspace,
        Some(order),
        None,
        actor,
        "delivery.payment.updated",
        data.clone(),
        true,
    )
    .await?;
    Ok(Emit {
        name: "delivery.payment.updated",
        data,
        row_id: id.to_string(),
        drivers: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn payment_amount_comes_from_order() {
        assert_eq!(
            price(&json!({"price_cents":12900}), &serde_json::Map::new()).unwrap(),
            12900
        );
        assert!(price(
            &json!({"price_cents":12900}),
            json!({"amount_cents":1}).as_object().unwrap()
        )
        .is_err());
        assert!(price(
            &json!({"price_cents":null}),
            json!({"amount_cents":100}).as_object().unwrap()
        )
        .is_err());
    }
}

#[cfg(test)]
#[path = "square_tests.rs"]
mod route_tests;
