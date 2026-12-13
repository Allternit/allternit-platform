//! Orders, the order state machine (contract 5) and stop actions (contract 7.3, 7.5).
//!
//! - `GET  /api/v2/delivery/orders` (O D; V own routes) · `POST` (O D)
//! - `GET  /api/v2/delivery/orders/:id` (O D; V own) · `PATCH` (O D, revision)
//! - `POST /api/v2/delivery/orders/:id/transition|confirm|book|cancel` (O D, revision)
//! - `POST /api/v2/delivery/orders/:id/attempts` (O D V own) · `/erase` (O) · `GET /events` (O D)
//! - `POST /api/v2/delivery/stops/:id/action` (O D V own)
//!
//! A status change or stop action creates text **holds** through
//! `texts::create_hold` inside the same transaction; a blocked or unapproved
//! text never blocks the status change. `approve:[...]` on the same request
//! goes to `texts::approve` after commit (contract 11.2, 11.4).

use std::sync::Arc;

use axum::{
    body::Bytes,
    extract::{Path, Query, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use base64::Engine;
use chrono::{DateTime, NaiveDate, Utc};
use serde::Deserialize;
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};
use sqlx::PgConnection;

use super::texts::{self, HoldRequest};
use super::{
    body_object, ctx, fire, insert_row, intake, is_e164, log_event, new_id, pick, public_track, s,
    update_row, Cap, Ctx, DlError, DlResult, Emit, Role,
};
use crate::ApiState;

pub fn routes() -> Router<Arc<ApiState>> {
    Router::new()
        .route("/api/v2/delivery/orders", get(list).post(create))
        .route("/api/v2/delivery/orders/:id", get(fetch).patch(patch_order))
        .route("/api/v2/delivery/orders/:id/transition", post(transition))
        .route("/api/v2/delivery/orders/:id/confirm", post(confirm))
        .route("/api/v2/delivery/orders/:id/book", post(book))
        .route("/api/v2/delivery/orders/:id/cancel", post(cancel))
        .route("/api/v2/delivery/orders/:id/attempts", post(attempt))
        .route("/api/v2/delivery/orders/:id/erase", post(erase))
        .route("/api/v2/delivery/orders/:id/events", get(events))
        .route("/api/v2/delivery/stops/:id/action", post(stop_action))
}

// ---------------------------------------------------------------------------
// State machine (contract 5), pure
// ---------------------------------------------------------------------------

pub const STATUSES: [&str; 7] = [
    "draft",
    "received",
    "booked",
    "picked_up",
    "en_route",
    "delivered",
    "cancelled",
];
pub const TYPE_KEYS: [&str; 4] = ["delivery", "delivery_removal", "removal_only", "transfer"];

/// The seed flow of an order type (contract 5.2).
pub fn seed_flow(key: &str) -> Value {
    let transitions = match key {
        "removal_only" => json!({
            "draft": ["received"], "received": ["booked"], "booked": ["en_route"], "en_route": ["delivered", "booked"]
        }),
        "transfer" => json!({
            "draft": ["received"], "received": ["booked"], "booked": ["picked_up"], "picked_up": ["delivered", "booked"]
        }),
        _ => json!({
            "draft": ["received"], "received": ["booked"], "booked": ["picked_up"],
            "picked_up": ["en_route", "booked"], "en_route": ["delivered", "booked"]
        }),
    };
    json!({ "start": "draft", "transitions": transitions })
}

fn seed_stops(key: &str) -> Value {
    match key {
        "delivery_removal" => {
            json!({ "pickup": "warehouse", "delivery": "customer", "removal": "customer" })
        }
        "removal_only" => json!({ "pickup": "none", "delivery": "none", "removal": "customer" }),
        "transfer" => json!({ "pickup": "store", "delivery": "store", "removal": "none" }),
        _ => json!({ "pickup": "warehouse", "delivery": "customer", "removal": "none" }),
    }
}

fn customer_stop(stops: &Value) -> bool {
    s(stops, "delivery") == Some("customer") || s(stops, "removal") == Some("customer")
}

/// Fields needed to enter `received` and `booked` (contract 5.4).
fn seed_required(key: &str) -> Value {
    let at_customer = customer_stop(&seed_stops(key));
    let mut received = vec!["order_no", "customer_name", "customer_phone", "items"];
    if at_customer {
        received.push("address_text");
    }
    let mut booked = received.clone();
    if at_customer {
        booked.extend(["lat", "lng"]);
    }
    booked.extend(["booked_date", "window_start", "window_end"]);
    json!({ "received": received, "booked": booked })
}

fn seed_triggers(key: &str) -> Value {
    let mut t = vec![
        json!({ "on": "received", "text": "received", "to": "customer", "enabled": true }),
        json!({ "on": "booked", "text": "booked", "to": "customer", "enabled": true }),
        json!({ "on": "booked", "text": "rep_confirm", "to": "rep", "enabled": true }),
    ];
    if key != "removal_only" {
        t.push(
            json!({ "on": "picked_up", "text": "picked_up", "to": "customer", "enabled": true }),
        );
    }
    if key != "transfer" {
        t.push(json!({ "on": "start", "text": "on_the_way", "to": "customer", "enabled": true }));
    }
    t.push(json!({ "on": "delivered", "text": "delivered", "to": "customer", "enabled": true }));
    Value::Array(t)
}

fn seed_steps(key: &str) -> Value {
    match key {
        "removal_only" => json!([
            { "key": "received", "label": "Request received" }, { "key": "booked", "label": "Pickup booked" },
            { "key": "en_route", "label": "On the way" }, { "key": "delivered", "label": "Hauled away" }
        ]),
        "transfer" => json!([
            { "key": "received", "label": "Order received" }, { "key": "booked", "label": "Transfer booked" },
            { "key": "picked_up", "label": "Picked up" }, { "key": "delivered", "label": "Handed over" }
        ]),
        _ => json!([
            { "key": "received", "label": "Order received" }, { "key": "booked", "label": "Delivery booked" },
            { "key": "en_route", "label": "On the way" }, { "key": "delivered", "label": "Delivered" }
        ]),
    }
}

/// The four seed order types, `{key,label,flow,triggers,stops,required,steps}`.
pub fn seed_order_types() -> Vec<Value> {
    let labels = [
        ("delivery", "Delivery"),
        ("delivery_removal", "Delivery + removal"),
        ("removal_only", "Removal only"),
        ("transfer", "Transfer / store pickup"),
    ];
    labels
        .iter()
        .map(|(key, label)| {
            json!({
                "key": key, "label": label, "flow": seed_flow(key), "triggers": seed_triggers(key),
                "stops": seed_stops(key), "required": seed_required(key), "steps": seed_steps(key)
            })
        })
        .collect()
}

/// Where an order may go next. Every type allows `cancelled` before
/// `delivered`; `delivered` and `cancelled` are final, except that the owner
/// may reopen `cancelled → received`.
pub fn allowed_next(flow: &Value, from: &str, role: Role) -> Vec<String> {
    let mut out: Vec<String> = flow
        .get("transitions")
        .and_then(|t| t.get(from))
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    match from {
        "delivered" => out.clear(),
        "cancelled" => {
            out.clear();
            if role == Role::Owner {
                out.push("received".into());
            }
        }
        _ => {
            if STATUSES.contains(&from) && !out.iter().any(|x| x == "cancelled") {
                out.push("cancelled".into());
            }
        }
    }
    out.retain(|x| STATUSES.contains(&x.as_str()) && x != from);
    out
}

pub fn check_transition(flow: &Value, from: &str, to: &str, role: Role) -> DlResult<()> {
    let allowed = allowed_next(flow, from, role);
    if allowed.iter().any(|a| a == to) {
        Ok(())
    } else {
        Err(DlError::invalid_transition(&allowed))
    }
}

fn field_ok(order: &Value, field: &str, item_count: i64) -> bool {
    match field {
        "items" => item_count > 0,
        "customer_phone" => s(order, "customer_phone").is_some_and(is_e164),
        "lat" | "lng" => {
            order.get(field).is_some_and(Value::is_number)
                && matches!(s(order, "geocode_status"), Some("ok" | "manual"))
        }
        _ => match order.get(field) {
            None | Some(Value::Null) => false,
            Some(Value::String(x)) => !x.trim().is_empty(),
            Some(_) => true,
        },
    }
}

/// Fields `order` lacks to enter `to` (contract 5.4). `booked` always needs the date and window.
pub fn missing_fields(required: &Value, to: &str, order: &Value, item_count: i64) -> Vec<String> {
    let mut fields: Vec<String> = required
        .get(to)
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    if to == "booked" {
        for f in ["booked_date", "window_start", "window_end"] {
            if !fields.iter().any(|x| x == f) {
                fields.push(f.into());
            }
        }
    }
    let mut out: Vec<String> = Vec::new();
    for f in fields {
        if !field_ok(order, &f, item_count) && !out.contains(&f) {
            out.push(f);
        }
    }
    out
}

/// What a stop action does (contract 5.5).
#[derive(Debug, PartialEq, Eq)]
pub struct StopEffect {
    pub stop_status: &'static str,
    /// The order status it moves to (`picked_up` only once every pickup stop is done).
    pub order_to: Option<&'static str>,
    /// Trigger name for `texts::create_hold` beyond the status itself (`start`).
    pub trigger: Option<&'static str>,
}

/// Is this stop the one that finishes the order (delivery, or removal for `removal_only`)?
fn finishing_stop(kind: &str, type_key: &str) -> bool {
    kind == "delivery" || (kind == "removal" && type_key == "removal_only")
}

pub fn actions_for(kind: &str, type_key: &str) -> Vec<&'static str> {
    let mut a = Vec::new();
    match kind {
        "pickup" => a.push("picked_up"),
        "delivery" | "removal" => {
            if type_key != "transfer" {
                a.push("start");
            }
            a.extend(["arrived", "delivered"]);
            if finishing_stop(kind, type_key) {
                a.push("attempt_failed");
            }
        }
        "dump" => a.extend(["arrived", "delivered"]),
        _ => {}
    }
    a.push("skip");
    a
}

pub fn stop_effect(
    action: &str,
    kind: &str,
    type_key: &str,
    stop_status: &str,
) -> DlResult<StopEffect> {
    let allowed = actions_for(kind, type_key);
    let finished = matches!(stop_status, "done" | "skipped");
    if finished || !allowed.contains(&action) {
        let list: Vec<String> = if finished {
            Vec::new()
        } else {
            allowed.iter().map(|x| x.to_string()).collect()
        };
        return Err(DlError::invalid_transition(&list));
    }
    let eff = match action {
        "picked_up" => StopEffect {
            stop_status: "done",
            order_to: Some("picked_up"),
            trigger: None,
        },
        "start" => StopEffect {
            stop_status: "en_route",
            order_to: Some("en_route"),
            trigger: Some("start"),
        },
        "arrived" => StopEffect {
            stop_status: "arrived",
            order_to: None,
            trigger: None,
        },
        "delivered" => StopEffect {
            stop_status: "done",
            order_to: if finishing_stop(kind, type_key) {
                Some("delivered")
            } else {
                None
            },
            trigger: None,
        },
        "attempt_failed" => StopEffect {
            stop_status: "skipped",
            order_to: None,
            trigger: None,
        },
        _ => StopEffect {
            stop_status: "skipped",
            order_to: None,
            trigger: None,
        },
    };
    Ok(eff)
}

// ---------------------------------------------------------------------------
// Shared DB helpers (also used by crew.rs and later lanes)
// ---------------------------------------------------------------------------

/// The order summary every list shows. Needs aliases `o` (dl_orders) and `t` (dl_order_types).
pub const ORDER_SUMMARY: &str = "jsonb_build_object('id', o.id, 'order_no', o.order_no, 'type', t.key, \
    'status', o.status, 'revision', o.revision, 'customer_name', o.customer_name, 'address_text', o.address_text, \
    'lat', o.lat, 'lng', o.lng, 'pickup_location', o.pickup_location, 'geocode_status', o.geocode_status, 'booked_date', o.booked_date, \
    'window_start', o.window_start, 'window_end', o.window_end, 'truck_id', o.truck_id, 'store_id', o.store_id, 'rep_id', o.rep_id, \
    'payment_status', o.payment_status, 'opted_out', o.opted_out_at IS NOT NULL)";

/// SQL condition: the order `o` has a stop on a route driven by `$n`.
pub fn driver_clause(n: usize) -> String {
    format!(
        "EXISTS (SELECT 1 FROM dl_stops ds JOIN dl_routes dr ON dr.id = ds.route_id \
         WHERE ds.order_id = o.id AND ${n} = ANY(dr.driver_ids))"
    )
}

/// An order row and its order type row, locked for update.
#[derive(Clone, Debug)]
pub struct Locked {
    pub order: Value,
    pub otype: Value,
}

impl Locked {
    pub fn id(&self) -> String {
        s(&self.order, "id").unwrap_or_default().to_string()
    }
    pub fn status(&self) -> String {
        s(&self.order, "status").unwrap_or_default().to_string()
    }
    pub fn type_key(&self) -> String {
        s(&self.otype, "key").unwrap_or_default().split("__").next().unwrap_or_default().to_string()
    }
}

pub async fn lock_order(conn: &mut PgConnection, ws: &str, id: &str) -> DlResult<Locked> {
    texts::lock(conn, ws).await?;
    let row: Option<(Value, Value)> = sqlx::query_as(
        "SELECT to_jsonb(o.*), to_jsonb(t.*) FROM dl_orders o JOIN dl_order_types t ON t.id = o.type_id \
         WHERE o.id = $1 AND o.workspace_id = $2 FOR UPDATE OF o",
    )
    .bind(id)
    .bind(ws)
    .fetch_optional(&mut *conn)
    .await?;
    row.map(|(order, otype)| Locked { order, otype })
        .ok_or_else(DlError::not_found)
}

async fn item_count(conn: &mut PgConnection, order_id: &str) -> DlResult<i64> {
    Ok(
        sqlx::query_scalar("SELECT count(*) FROM dl_items WHERE order_id = $1")
            .bind(order_id)
            .fetch_one(&mut *conn)
            .await?,
    )
}

async fn ttl_days(conn: &mut PgConnection, ws: &str) -> DlResult<i32> {
    Ok(
        sqlx::query_scalar("SELECT token_ttl_days FROM dl_workspaces WHERE id = $1")
            .bind(ws)
            .fetch_optional(&mut *conn)
            .await?
            .unwrap_or(14),
    )
}

pub async fn driver_sees_order(
    conn: &mut PgConnection,
    user: &str,
    order_id: &str,
) -> DlResult<bool> {
    Ok(sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM dl_stops s JOIN dl_routes r ON r.id = s.route_id \
         WHERE s.order_id = $1 AND $2 = ANY(r.driver_ids))",
    )
    .bind(order_id)
    .bind(user)
    .fetch_one(&mut *conn)
    .await?)
}

fn revision_given(b: &Map<String, Value>, headers: &HeaderMap) -> Option<i64> {
    b.get("revision").and_then(Value::as_i64).or_else(|| {
        headers
            .get("if-match")
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.trim().trim_matches('"').parse().ok())
    })
}

fn check_revision(order: &Value, given: Option<i64>) -> DlResult<()> {
    let current = order.get("revision").and_then(Value::as_i64).unwrap_or(0);
    match given {
        Some(r) if r == current => Ok(()),
        Some(_) => Err(DlError::revision_conflict(current)),
        None => Err(DlError::bad(
            "Send the order's revision (body or If-Match).",
        )),
    }
}

fn flag(b: &Map<String, Value>, key: &str) -> bool {
    b.get(key).and_then(Value::as_bool).unwrap_or(false)
}

/// Move the order to `to` with no flow check (callers check), log a public
/// `status.<to>` event and queue `delivery.order.updated`. Side effects:
/// `delivered` extends the token; `cancelled` revokes it, cancels live holds
/// and skips open stops.
pub async fn set_status(
    conn: &mut PgConnection,
    ws: &str,
    actor: &str,
    order: &Value,
    to: &str,
    emits: &mut Vec<Emit>,
) -> DlResult<Value> {
    let id = s(order, "id").unwrap_or_default().to_string();
    let from = s(order, "status").unwrap_or_default().to_string();
    let updated: Value = sqlx::query_scalar(
        "UPDATE dl_orders AS o SET status = $2, revision = o.revision + 1, updated_at = now(), \
         delivered_at = CASE WHEN $2 = 'delivered' THEN now() ELSE o.delivered_at END, \
         cancelled_at = CASE WHEN $2 = 'cancelled' THEN now() WHEN $2 = 'received' THEN NULL ELSE o.cancelled_at END \
         WHERE o.id = $1 RETURNING to_jsonb(o.*)",
    )
    .bind(&id)
    .bind(to)
    .fetch_one(&mut *conn)
    .await?;
    match to {
        "delivered" => {
            let ttl = ttl_days(conn, ws).await?;
            public_track::extend_on_delivered(conn, &id, ttl).await?;
        }
        "cancelled" => {
            public_track::revoke_tokens(conn, &id).await?;
            texts::cancel_live_holds(conn, &id).await?;
            sqlx::query(
                "UPDATE dl_stops SET status = 'skipped', revision = revision + 1 \
                 WHERE order_id = $1 AND status IN ('pending', 'en_route', 'arrived')",
            )
            .bind(&id)
            .execute(&mut *conn)
            .await?;
        }
        _ => {}
    }
    let ev = log_event(
        conn,
        ws,
        Some(&id),
        None,
        actor,
        &format!("status.{to}"),
        json!({ "from": from, "to": to }),
        true,
    )
    .await?;
    emits.push(Emit {
        name: "delivery.order.updated",
        data: json!({
            "workspace_id": ws, "order_id": id, "order_no": s(&updated, "order_no"),
            "status": to, "previous_status": from
        }),
        row_id: ev.to_string(),
        drivers: None,
    });
    Ok(updated)
}

/// Flow-checked status change plus its holds. On `dry_run` nothing changes
/// except the holds (contract 6.1). Returns the order as it now is.
#[allow(clippy::too_many_arguments)]
pub async fn to_status(
    conn: &mut PgConnection,
    ctx: &Ctx,
    l: &Locked,
    to: &str,
    dry: bool,
    track_url: Option<&str>,
    emits: &mut Vec<Emit>,
    holds: &mut Vec<Value>,
) -> DlResult<Value> {
    let id = l.id();
    check_transition(&l.otype["flow"], &l.status(), to, ctx.role)?;
    if to == "received" || to == "booked" {
        let n = item_count(conn, &id).await?;
        let missing = missing_fields(&l.otype["required"], to, &l.order, n);
        if !missing.is_empty() {
            let refs: Vec<&str> = missing.iter().map(String::as_str).collect();
            return Err(DlError::missing_fields(&refs));
        }
    }
    let order = if dry {
        let mut o = l.order.clone();
        o["status"] = Value::String(to.into());
        o
    } else {
        set_status(conn, &ctx.workspace_id, &ctx.actor(), &l.order, to, emits).await?
    };
    let actor = ctx.actor();
    let req = HoldRequest {
        workspace_id: &ctx.workspace_id,
        order_id: &id,
        on: to,
        actor: &actor,
        track_url,
        dry_run: dry,
    };
    holds.extend(texts::create_hold(conn, &req).await?);
    Ok(order)
}

/// `approve:[{message_id, body_hash}]` on a status request, after commit.
pub async fn approve_inline(
    state: &ApiState,
    ctx: &Ctx,
    b: &Map<String, Value>,
) -> DlResult<Vec<Value>> {
    let Some(list) = b
        .get("approve")
        .and_then(Value::as_array)
        .filter(|l| !l.is_empty())
    else {
        return Ok(Vec::new());
    };
    let approvals: Vec<texts::Approval> = serde_json::from_value(Value::Array(list.clone()))
        .map_err(|_| DlError::bad("approve is a list of {message_id, body_hash}."))?;
    texts::approve(
        &state.db,
        ctx,
        b.get("surface").and_then(Value::as_str),
        &approvals,
    )
    .await
}

// ---------------------------------------------------------------------------
// Order fields
// ---------------------------------------------------------------------------

const ORDER_FIELDS: &[&str] = &[
    "order_no",
    "store_id",
    "rep_id",
    "customer_name",
    "customer_phone",
    "address_text",
    "lat",
    "lng",
    "ready_at",
    "pickup_location",
    "transfer",
    "price_cents",
    "tax_note",
    "notes",
    "photo_id",
];
const PATCH_ONLY_FIELDS: &[&str] = &["window_start", "window_end"];
const ITEM_FIELDS: &[&str] = &[
    "sku",
    "description",
    "qty",
    "size_units",
    "is_removal",
    "removal_text",
    "dump_run",
    "length_in", "width_in", "height_in", "weight_lb", "cargo_zone",
];
const MAX_TEXT: usize = 2_000;
const MAX_ITEMS: usize = 100;

/// Check and normalize editable order fields. Returns whether the address
/// changed without a pin (geocode needed).
async fn clean_order_fields(
    conn: &mut PgConnection,
    ws: &str,
    set: &mut Map<String, Value>,
) -> DlResult<bool> {
    for (k, v) in set.iter() {
        if let Value::String(x) = v {
            if x.chars().count() > MAX_TEXT {
                return Err(DlError::bad(format!("{k} is too long.")));
            }
        }
    }
    if let Some(v) = set.get("customer_phone") {
        if !(v.is_null() || v.as_str().is_some_and(is_e164)) {
            return Err(DlError::bad(
                "customer_phone must be an E.164 number like +16125550100.",
            ));
        }
    }
    for (field, table) in [
        ("store_id", "dl_stores"),
        ("rep_id", "dl_reps"),
        ("photo_id", "dl_photos"),
    ] {
        if let Some(id) = set.get(field).and_then(Value::as_str) {
            let sql = format!(
                "SELECT EXISTS (SELECT 1 FROM {table} WHERE id = $1 AND workspace_id = $2)"
            );
            let ok: bool = sqlx::query_scalar(&sql)
                .bind(id)
                .bind(ws)
                .fetch_one(&mut *conn)
                .await?;
            if !ok {
                return Err(DlError::bad(format!("{field} is not in this workspace.")));
            }
        }
    }
    let has_lat = set.get("lat").is_some_and(Value::is_number);
    let has_lng = set.get("lng").is_some_and(Value::is_number);
    if has_lat != has_lng {
        return Err(DlError::bad("Send lat and lng together."));
    }
    if has_lat {
        // A pin dropped by the crew.
        set.insert("geocode_status".into(), json!("manual"));
        return Ok(false);
    }
    let address = set
        .get("address_text")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|a| !a.is_empty());
    if address.is_some() {
        set.insert("geocode_status".into(), json!("pending"));
        set.insert("lat".into(), Value::Null);
        set.insert("lng".into(), Value::Null);
        return Ok(true);
    }
    Ok(false)
}

async fn replace_items(conn: &mut PgConnection, order_id: &str, items: &Value) -> DlResult<()> {
    let list = items
        .as_array()
        .ok_or_else(|| DlError::bad("items is a list."))?;
    if list.len() > MAX_ITEMS {
        return Err(DlError::bad(format!("At most {MAX_ITEMS} items.")));
    }
    sqlx::query("DELETE FROM dl_items WHERE order_id = $1")
        .bind(order_id)
        .execute(&mut *conn)
        .await?;
    for (i, item) in list.iter().enumerate() {
        let obj = item
            .as_object()
            .ok_or_else(|| DlError::bad("Each item is an object."))?;
        super::equipment::validate_item(item)?;
        let mut row = pick(obj, ITEM_FIELDS);
        row.insert("id".into(), json!(new_id("dli2_")));
        row.insert("order_id".into(), json!(order_id));
        row.insert("position".into(), json!(i));
        insert_row(conn, "dl_items", &row).await?;
    }
    Ok(())
}

async fn duplicate_of(
    conn: &mut PgConnection,
    ws: &str,
    store: Option<&str>,
    order_no: &str,
    except: &str,
) -> DlResult<Option<String>> {
    if order_no.trim().is_empty() {
        return Ok(None);
    }
    Ok(sqlx::query_scalar(
        "SELECT id FROM dl_orders WHERE workspace_id = $1 AND COALESCE(store_id, '') = COALESCE($2, '') \
         AND order_no = $3 AND status <> 'cancelled' AND id <> $4 LIMIT 1",
    )
    .bind(ws)
    .bind(store)
    .bind(order_no)
    .bind(except)
    .fetch_optional(&mut *conn)
    .await?)
}

fn duplicate(order_id: String) -> DlError {
    DlError::new(
        StatusCode::CONFLICT,
        "duplicate_order",
        "That store already has an order with this number.",
    )
    .with(json!({ "order_id": order_id }))
}

fn sha_hex(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

// ---------------------------------------------------------------------------
// Handlers
// ---------------------------------------------------------------------------

#[derive(Debug, Deserialize)]
struct ListQuery {
    status: Option<String>,
    date: Option<String>,
    truck_id: Option<String>,
    store_id: Option<String>,
    q: Option<String>,
    cursor: Option<String>,
    limit: Option<i64>,
}

fn parse_date(v: &str) -> DlResult<NaiveDate> {
    NaiveDate::parse_from_str(v.trim(), "%Y-%m-%d")
        .map_err(|_| DlError::bad("Dates look like 2026-12-16."))
}

fn parse_time(v: Option<&Value>, field: &str) -> DlResult<DateTime<Utc>> {
    v.and_then(Value::as_str)
        .and_then(|t| DateTime::parse_from_rfc3339(t).ok())
        .map(|t| t.with_timezone(&Utc))
        .ok_or_else(|| DlError::bad(format!("{field} is an RFC 3339 time.")))
}

fn encode_cursor(at: &DateTime<Utc>, id: &str) -> String {
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(format!("{}|{id}", at.to_rfc3339()))
}

fn decode_cursor(c: &str) -> DlResult<(DateTime<Utc>, String)> {
    let raw = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(c)
        .map_err(|_| DlError::bad("Bad cursor."))?;
    let text = String::from_utf8(raw).map_err(|_| DlError::bad("Bad cursor."))?;
    let (at, id) = text
        .split_once('|')
        .ok_or_else(|| DlError::bad("Bad cursor."))?;
    let at = DateTime::parse_from_rfc3339(at)
        .map_err(|_| DlError::bad("Bad cursor."))?
        .with_timezone(&Utc);
    Ok((at, id.to_string()))
}

async fn list(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    Query(q): Query<ListQuery>,
) -> DlResult<Response> {
    let ctx = ctx(&state, &headers).await?;
    ctx.need_some(Cap::OrdersRead)?;
    let limit = q.limit.unwrap_or(50).clamp(1, 200);
    let date = q
        .date
        .as_deref()
        .filter(|d| !d.is_empty())
        .map(parse_date)
        .transpose()?;
    let cursor = q
        .cursor
        .as_deref()
        .filter(|c| !c.is_empty())
        .map(decode_cursor)
        .transpose()?;
    let search =
        q.q.as_deref()
            .map(str::trim)
            .filter(|x| !x.is_empty())
            .map(|x| {
                x.to_lowercase()
                    .replace('\\', "\\\\")
                    .replace('%', "\\%")
                    .replace('_', "\\_")
            });
    let driver = if ctx.is_staff() {
        None
    } else {
        Some(ctx.user_id.clone())
    };
    let sql = format!(
        "SELECT {ORDER_SUMMARY} || jsonb_build_object('preview_item',(SELECT jsonb_build_object('description',i.description,'is_removal',i.is_removal) FROM dl_items i WHERE i.order_id=o.id ORDER BY i.position LIMIT 1)), o.created_at, o.id FROM dl_orders o JOIN dl_order_types t ON t.id = o.type_id \
         WHERE o.workspace_id = $1 AND ($2::text IS NULL OR o.status = $2) AND ($3::date IS NULL OR o.booked_date = $3) \
         AND ($4::text IS NULL OR o.truck_id = $4) AND ($5::text IS NULL OR o.store_id = $5) \
         AND ($6::text IS NULL OR lower(o.order_no || ' ' || coalesce(o.customer_name, '')) LIKE '%' || $6 || '%') \
         AND ($7::timestamptz IS NULL OR (o.created_at, o.id) < ($7, $8)) \
         AND ($9::text IS NULL OR {}) ORDER BY o.created_at DESC, o.id DESC LIMIT $10",
        driver_clause(9)
    );
    let rows: Vec<(Value, DateTime<Utc>, String)> = sqlx::query_as(&sql)
        .bind(&ctx.workspace_id)
        .bind(q.status.as_deref().filter(|x| !x.is_empty()))
        .bind(date)
        .bind(q.truck_id.as_deref().filter(|x| !x.is_empty()))
        .bind(q.store_id.as_deref().filter(|x| !x.is_empty()))
        .bind(search)
        .bind(cursor.as_ref().map(|c| c.0))
        .bind(cursor.as_ref().map(|c| c.1.clone()).unwrap_or_default())
        .bind(driver)
        .bind(limit + 1)
        .fetch_all(&state.db)
        .await?;
    let more = rows.len() as i64 > limit;
    let page: Vec<&(Value, DateTime<Utc>, String)> = rows.iter().take(limit as usize).collect();
    let next = if more {
        page.last().map(|(_, at, id)| encode_cursor(at, id))
    } else {
        None
    };
    let orders: Vec<Value> = page.into_iter().map(|(v, _, _)| v.clone()).collect();
    Ok(Json(json!({ "orders": orders, "next_cursor": next })).into_response())
}

/// The full order view (contract 7.3 `GET /orders/:id`).
pub async fn order_bundle(conn: &mut PgConnection, ws: &str, id: &str) -> DlResult<Value> {
    let v: Option<Value> = sqlx::query_scalar(
        "SELECT jsonb_build_object( \
           'order', to_jsonb(o.*) || jsonb_build_object('type', t.key), \
           'items', COALESCE((SELECT jsonb_agg(to_jsonb(i.*) ORDER BY i.position) FROM dl_items i WHERE i.order_id = o.id), '[]'::jsonb), \
           'stops', COALESCE((SELECT jsonb_agg(to_jsonb(st.*) ORDER BY st.seq) FROM dl_stops st WHERE st.order_id = o.id), '[]'::jsonb), \
           'events', COALESCE((SELECT jsonb_agg(to_jsonb(e.*) ORDER BY e.at, e.id) FROM dl_events e WHERE e.order_id = o.id), '[]'::jsonb), \
           'attempts', COALESCE((SELECT jsonb_agg(to_jsonb(a.*) ORDER BY a.at) FROM dl_attempts a WHERE a.order_id = o.id), '[]'::jsonb), \
           'messages', COALESCE((SELECT jsonb_agg(jsonb_strip_nulls(jsonb_build_object('id', m.id, 'kind', m.kind, 'status', m.status, \
               'to_last4', m.to_last4, 'expires_at', m.expires_at, \
               'recipient_e164', CASE WHEN m.status IN ('held','queued') THEN m.to_e164 END, \
               'body', CASE WHEN m.status IN ('held', 'queued') THEN m.body END)) ORDER BY m.created_at) \
               FROM dl_messages m WHERE m.order_id = o.id), '[]'::jsonb), \
           'payment', (SELECT jsonb_build_object('url', p.url, 'amount_cents', p.amount_cents, 'status', p.status) \
               FROM dl_payment_links p WHERE p.order_id = o.id ORDER BY p.created_at DESC LIMIT 1), \
           'token', COALESCE((SELECT jsonb_build_object('active', true, 'expires_at', k.expires_at, 'last_seen_at', k.last_seen_at) \
               FROM dl_tokens k WHERE k.order_id = o.id AND k.revoked_at IS NULL AND k.expires_at > now() LIMIT 1), \
               jsonb_build_object('active', false, 'expires_at', NULL, 'last_seen_at', NULL))) \
         FROM dl_orders o JOIN dl_order_types t ON t.id = o.type_id WHERE o.id = $1 AND o.workspace_id = $2",
    )
    .bind(id)
    .bind(ws)
    .fetch_optional(&mut *conn)
    .await?;
    v.ok_or_else(DlError::not_found)
}

async fn fetch(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> DlResult<Response> {
    let ctx = ctx(&state, &headers).await?;
    ctx.need_some(Cap::OrdersRead)?;
    let mut conn = state.db.begin().await?;
    texts::lock(&mut conn, &ctx.workspace_id).await?;
    let swept = texts::sweep(&mut conn, &ctx.workspace_id).await?;
    if !ctx.is_staff() && !driver_sees_order(&mut conn, &ctx.user_id, &id).await? {
        return Err(DlError::forbidden());
    }
    let result = order_bundle(&mut conn, &ctx.workspace_id, &id).await?;
    conn.commit().await?;
    fire(&state.db, &ctx.workspace_id, swept);
    Ok(Json(result).into_response())
}

async fn create(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    body: Bytes,
) -> DlResult<Response> {
    let ctx = ctx(&state, &headers).await?;
    ctx.need(Cap::OrdersWrite)?;
    let b = body_object(&body)?;
    let idem = headers
        .get("idempotency-key")
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .map(|k| sha_hex(k.as_bytes()));
    let body_hash = sha_hex(&body);
    let mut tx = state.db.begin().await?;
    if let Some(key) = &idem {
        // Serialize the same key; the first result is answered again.
        sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1, 0))")
            .bind(format!("dl_idem:{}:{key}", ctx.workspace_id))
            .execute(&mut *tx)
            .await?;
        let prior: Option<(Option<String>, Option<String>)> = sqlx::query_as(
            "SELECT order_id, payload->>'body' FROM dl_events WHERE workspace_id = $1 AND kind = 'order.created' \
             AND payload->>'idem' = $2 LIMIT 1",
        )
        .bind(&ctx.workspace_id)
        .bind(key)
        .fetch_optional(&mut *tx)
        .await?;
        if let Some((Some(order_id), prior_body)) = prior {
            if prior_body.as_deref() != Some(body_hash.as_str()) {
                return Err(DlError::new(
                    StatusCode::CONFLICT,
                    "idempotency_conflict",
                    "This Idempotency-Key was used with a different body.",
                ));
            }
            let bundle = order_bundle(&mut tx, &ctx.workspace_id, &order_id).await?;
            return Ok((
                StatusCode::CREATED,
                Json(json!({ "order": bundle["order"] })),
            )
                .into_response());
        }
    }
    let type_key = b
        .get("type_key")
        .and_then(Value::as_str)
        .unwrap_or("delivery");
    let type_id: Option<String> =
        sqlx::query_scalar("SELECT id FROM dl_order_types WHERE workspace_id = $1 AND key = $2")
            .bind(&ctx.workspace_id)
            .bind(type_key)
            .fetch_optional(&mut *tx)
            .await?;
    let type_id = type_id.ok_or_else(|| DlError::bad("Unknown type_key."))?;
    let mut row = pick(&b, ORDER_FIELDS);
    let geocode = clean_order_fields(&mut tx, &ctx.workspace_id, &mut row).await?;
    let order_no = row
        .get("order_no")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    if let Some(existing) = duplicate_of(
        &mut tx,
        &ctx.workspace_id,
        row.get("store_id").and_then(Value::as_str),
        &order_no,
        "",
    )
    .await?
    {
        return Err(duplicate(existing));
    }
    let id = new_id("dlo_");
    row.insert("id".into(), json!(id));
    row.insert("workspace_id".into(), json!(ctx.workspace_id));
    row.insert("type_id".into(), json!(type_id));
    row.insert("status".into(), json!("draft"));
    row.insert("created_by".into(), json!(ctx.actor()));
    if type_key.split("__").next() == Some("transfer") {
        row.insert("transfer".into(), json!(true));
    }
    insert_row(&mut tx, "dl_orders", &row).await?;
    if let Some(items) = b.get("items") {
        replace_items(&mut tx, &id, items).await?;
    }
    let mut payload = json!({ "type": type_key, "source": "manual" });
    if let Some(key) = &idem {
        payload["idem"] = json!(key);
        payload["body"] = json!(body_hash);
    }
    let ev = log_event(
        &mut tx,
        &ctx.workspace_id,
        Some(&id),
        None,
        &ctx.actor(),
        "order.created",
        payload,
        false,
    )
    .await?;
    let bundle = order_bundle(&mut tx, &ctx.workspace_id, &id).await?;
    tx.commit().await?;
    fire(
        &state.db,
        &ctx.workspace_id,
        vec![Emit {
            name: "delivery.order.created",
            data: json!({ "workspace_id": ctx.workspace_id, "order_id": id, "order_no": order_no, "type": type_key, "source": "manual" }),
            row_id: ev.to_string(),
            drivers: None,
        }],
    );
    if geocode {
        intake::spawn_geocode(state.db.clone(), id.clone());
    }
    Ok((
        StatusCode::CREATED,
        Json(json!({ "order": bundle["order"] })),
    )
        .into_response())
}

async fn patch_order(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
    body: Bytes,
) -> DlResult<Response> {
    let ctx = ctx(&state, &headers).await?;
    ctx.need(Cap::OrdersWrite)?;
    let b = body_object(&body)?;
    let mut tx = state.db.begin().await?;
    let l = lock_order(&mut tx, &ctx.workspace_id, &id).await?;
    check_revision(&l.order, revision_given(&b, &headers))?;
    if l.order.get("anonymized_at").is_some_and(|v| !v.is_null()) {
        return Err(DlError::new(
            StatusCode::CONFLICT,
            "invalid_transition",
            "This order was erased.",
        )
        .with(json!({ "allowed": [] })));
    }
    let mut fields: Vec<&str> = ORDER_FIELDS.to_vec();
    fields.extend_from_slice(PATCH_ONLY_FIELDS);
    let mut set = pick(&b, &fields);
    if let Some(key) = b.get("type_key").and_then(Value::as_str) {
        if l.otype["key"] != key {
            if l.order["status"] != "draft" {
                return Err(DlError::bad("Only drafts can switch order types."));
            }
            let type_id: String = sqlx::query_scalar("SELECT id FROM dl_order_types WHERE workspace_id=$1 AND key=$2")
                .bind(&ctx.workspace_id).bind(key).fetch_optional(&mut *tx).await?
                .ok_or_else(|| DlError::bad("Unknown order type."))?;
            set.insert("type_id".into(),json!(type_id));
            set.insert("transfer".into(),json!(key.split("__").next()==Some("transfer")));
        }
    }
    let geocode = clean_order_fields(&mut tx, &ctx.workspace_id, &mut set).await?;
    if set.contains_key("order_no") || set.contains_key("store_id") {
        let order_no = set
            .get("order_no")
            .and_then(Value::as_str)
            .or(s(&l.order, "order_no"))
            .unwrap_or("");
        let store = if set.contains_key("store_id") {
            set.get("store_id").and_then(Value::as_str)
        } else {
            s(&l.order, "store_id")
        };
        if let Some(existing) =
            duplicate_of(&mut tx, &ctx.workspace_id, store, order_no, &id).await?
        {
            return Err(duplicate(existing));
        }
    }
    update_row(
        &mut tx,
        "dl_orders",
        &id,
        &ctx.workspace_id,
        &set,
        "revision = t.revision + 1, updated_at = now()",
    )
    .await?
    .ok_or_else(DlError::not_found)?;
    if let Some(items) = b.get("items") {
        replace_items(&mut tx, &id, items).await?;
    }
    if set.contains_key("window_start") || set.contains_key("window_end") {
        // The window moves with the order; no text is made (contract 7.3).
        sqlx::query(
            "UPDATE dl_stops st SET window_start = o.window_start, window_end = o.window_end \
             FROM dl_orders o WHERE o.id = st.order_id AND st.order_id = $1 AND st.kind IN ('delivery', 'removal') \
             AND st.status = 'pending'",
        )
        .bind(&id)
        .execute(&mut *tx)
        .await?;
    }
    if geocode
        || b.contains_key("items")
        || set.keys().any(|key| {
            matches!(
                key.as_str(),
                "lat"
                    | "lng"
                    | "window_start"
                    | "window_end"
                    | "ready_at"
                    | "pickup_location"
                    | "store_id"
                    | "type_id"
            )
        })
    {
        invalidate_route_plan(&mut tx, &ctx.workspace_id, &id).await?;
    }
    let drivers = order_drivers(&mut tx, &ctx.workspace_id, &id).await?;
    let changed: Vec<&String> = set.keys().collect();
    let edited = log_event(
        &mut tx,
        &ctx.workspace_id,
        Some(&id),
        None,
        &ctx.actor(),
        "order.edited",
        json!({ "fields": changed }),
        false,
    )
    .await?;
    let bundle = order_bundle(&mut tx, &ctx.workspace_id, &id).await?;
    tx.commit().await?;
    fire(
        &state.db,
        &ctx.workspace_id,
        vec![Emit {
            name: "delivery.order.updated",
            row_id: edited.to_string(),
            drivers: Some(drivers),
            data: json!({"workspace_id":ctx.workspace_id,"order_id":id,"order_no":bundle["order"]["order_no"],
            "status":bundle["order"]["status"],"previous_status":l.order["status"]}),
        }],
    );
    if geocode {
        intake::spawn_geocode(state.db.clone(), id.clone());
    }
    Ok(Json(json!({ "order": bundle["order"] })).into_response())
}

/// Destination/window/item changes invalidate old route geometry and all
/// downstream ETAs. Stops resolve coordinates from the current order, so no
/// stale destination copy is kept. Caller holds the workspace write lock.
pub async fn invalidate_route_plan(conn: &mut PgConnection, ws: &str, order: &str) -> DlResult<()> {
    let routes: Vec<String> = sqlx::query_scalar("SELECT DISTINCT r.id FROM dl_routes r JOIN dl_stops st ON st.route_id=r.id WHERE r.workspace_id=$1 AND st.order_id=$2 AND r.status NOT IN ('done','cancelled')")
        .bind(ws).bind(order).fetch_all(&mut *conn).await?;
    if !routes.is_empty() {
        sqlx::query("UPDATE dl_routes SET vroom_solution=NULL,vroom_request=NULL,optimized_at=NULL,revision=revision+1 WHERE id=ANY($1)")
            .bind(&routes).execute(&mut *conn).await?;
        sqlx::query("UPDATE dl_stops SET eta=NULL,revision=revision+1 WHERE route_id=ANY($1) AND status IN ('pending','en_route')")
            .bind(&routes).execute(&mut *conn).await?;
    }
    Ok(())
}
pub async fn order_drivers(
    conn: &mut PgConnection,
    ws: &str,
    order: &str,
) -> DlResult<Vec<String>> {
    Ok(sqlx::query_scalar("SELECT DISTINCT unnest(r.driver_ids) FROM dl_routes r JOIN dl_stops st ON st.route_id=r.id WHERE r.workspace_id=$1 AND st.order_id=$2 AND r.status NOT IN ('done','cancelled')")
        .bind(ws).bind(order).fetch_all(conn).await?)
}

async fn transition(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
    body: Bytes,
) -> DlResult<Response> {
    let ctx = ctx(&state, &headers).await?;
    ctx.need(Cap::OrdersWrite)?;
    let b = body_object(&body)?;
    let to = b
        .get("to")
        .and_then(Value::as_str)
        .ok_or_else(|| DlError::bad("to is required."))?
        .to_string();
    Ok(Json(run_transition(&state, &ctx, &id, &to, &b, &headers).await?).into_response())
}

async fn confirm(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
    body: Bytes,
) -> DlResult<Response> {
    let ctx = ctx(&state, &headers).await?;
    ctx.need(Cap::OrdersWrite)?;
    let b = body_object(&body)?;
    Ok(Json(run_transition(&state, &ctx, &id, "received", &b, &headers).await?).into_response())
}

async fn cancel(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
    body: Bytes,
) -> DlResult<Response> {
    let ctx = ctx(&state, &headers).await?;
    ctx.need(Cap::OrdersWrite)?;
    let b = body_object(&body)?;
    let out = run_transition(&state, &ctx, &id, "cancelled", &b, &headers).await?;
    Ok(Json(json!({ "order": out["order"] })).into_response())
}

async fn book(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
    body: Bytes,
) -> DlResult<Response> {
    let ctx = ctx(&state, &headers).await?;
    ctx.need(Cap::OrdersWrite)?;
    let b = body_object(&body)?;
    Ok(Json(run_book(&state, &ctx, &id, &b, revision_given(&b, &headers)).await?).into_response())
}

/// `POST /orders/:id/transition` (and `/confirm`, `/cancel`) for callers
/// that already checked the role. Returns `{order, pending_texts, approved}`.
pub async fn run_transition(
    state: &ApiState,
    ctx: &Ctx,
    id: &str,
    to: &str,
    b: &Map<String, Value>,
    headers: &HeaderMap,
) -> DlResult<Value> {
    if to == "booked" {
        return run_book(state, ctx, id, b, revision_given(b, headers)).await;
    }
    if !STATUSES.contains(&to) {
        return Err(DlError::bad("Unknown status."));
    }
    let dry = flag(b, "dry_run");
    let mut tx = state.db.begin().await?;
    let l = lock_order(&mut tx, &ctx.workspace_id, id).await?;
    check_revision(&l.order, revision_given(b, headers))?;
    let (mut emits, mut holds) = (Vec::new(), Vec::new());
    let order = to_status(&mut tx, ctx, &l, to, dry, None, &mut emits, &mut holds).await?;
    tx.commit().await?;
    fire(&state.db, &ctx.workspace_id, emits);
    texts::fire_holds(&state.db, &ctx.workspace_id, &holds);
    let approved = approve_inline(state, ctx, b).await?;
    Ok(json!({ "order": order, "pending_texts": holds, "approved": approved }))
}

/// `POST /orders/:id/book`: confirm a draft first, set the date, window and
/// truck, place the stops on that (date, truck) route, issue the tracking
/// token, and move to `booked` (holds for `booked` and `rep_confirm`).
/// Re-booking an order already `booked` moves it with no new holds.
/// Also used by the MCP `delivery_book` tool (S9).
pub async fn run_book(
    state: &ApiState,
    ctx: &Ctx,
    id: &str,
    b: &Map<String, Value>,
    revision: Option<i64>,
) -> DlResult<Value> {
    let date = parse_date(
        b.get("date")
            .and_then(Value::as_str)
            .ok_or_else(|| DlError::bad("date is required."))?,
    )?;
    let start = parse_time(b.get("window_start"), "window_start")?;
    let end = parse_time(b.get("window_end"), "window_end")?;
    if end <= start {
        return Err(DlError::bad("window_end must be after window_start."));
    }
    let truck_id = b
        .get("truck_id")
        .and_then(Value::as_str)
        .filter(|t| !t.is_empty())
        .map(str::to_string);
    let dry = flag(b, "dry_run");
    let mut tx = state.db.begin().await?;
    let mut l = lock_order(&mut tx, &ctx.workspace_id, id).await?;
    check_revision(&l.order, revision)?;
    if let Some(truck) = &truck_id {
        let ok: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM dl_trucks WHERE id = $1 AND workspace_id = $2 AND active)",
        )
        .bind(truck)
        .bind(&ctx.workspace_id)
        .fetch_one(&mut *tx)
        .await?;
        if !ok {
            return Err(DlError::bad(
                "truck_id is not an active truck in this workspace.",
            ));
        }
    }
    let (mut emits, mut holds) = (Vec::new(), Vec::new());
    if l.status() == "draft" {
        l.order = to_status(
            &mut tx, ctx, &l, "received", dry, None, &mut emits, &mut holds,
        )
        .await?;
    }
    // Booking fields (on a copy when dry).
    l.order["booked_date"] = json!(date.format("%Y-%m-%d").to_string());
    l.order["window_start"] = json!(start.to_rfc3339());
    l.order["window_end"] = json!(end.to_rfc3339());
    if let Some(truck) = &truck_id {
        l.order["truck_id"] = json!(truck);
    }
    if !dry {
        l.order = sqlx::query_scalar(
            "UPDATE dl_orders AS o SET booked_date = $2, window_start = $3, window_end = $4, \
             truck_id = COALESCE($5, o.truck_id), updated_at = now() WHERE o.id = $1 RETURNING to_jsonb(o.*)",
        )
        .bind(id)
        .bind(date)
        .bind(start)
        .bind(end)
        .bind(&truck_id)
        .fetch_one(&mut *tx)
        .await?;
    }
    let mut tracking = Value::Null;
    if l.status() != "booked" {
        let mut track_url: Option<String> = None;
        if !dry {
            // Check the fields before a token exists, so a refused booking issues nothing.
            let n = item_count(&mut tx, id).await?;
            let missing = missing_fields(&l.otype["required"], "booked", &l.order, n);
            if !missing.is_empty() {
                let refs: Vec<&str> = missing.iter().map(String::as_str).collect();
                return Err(DlError::missing_fields(&refs));
            }
            let live: bool = sqlx::query_scalar(
                "SELECT EXISTS (SELECT 1 FROM dl_tokens WHERE order_id = $1 AND revoked_at IS NULL AND expires_at > now())",
            )
            .bind(id)
            .fetch_one(&mut *tx)
            .await?;
            if !live {
                let ttl = ttl_days(&mut tx, &ctx.workspace_id).await?;
                let issued = public_track::issue_token(&mut tx, id, ttl).await?;
                tracking =
                    json!({ "tracking_url": issued.tracking_url, "expires_at": issued.expires_at });
                track_url = Some(issued.tracking_url);
            }
        }
        l.order = to_status(
            &mut tx,
            ctx,
            &l,
            "booked",
            dry,
            track_url.as_deref(),
            &mut emits,
            &mut holds,
        )
        .await?;
    } else if !dry {
        l.order = sqlx::query_scalar(
            "UPDATE dl_orders AS o SET revision = o.revision + 1 WHERE o.id = $1 RETURNING to_jsonb(o.*)",
        )
        .bind(id)
        .fetch_one(&mut *tx)
        .await?;
        log_event(
            &mut tx,
            &ctx.workspace_id,
            Some(id),
            None,
            &ctx.actor(),
            "order.rebooked",
            json!({ "date": date }),
            false,
        )
        .await?;
    }
    if !dry {
        if let Some(truck) = s(&l.order, "truck_id").map(str::to_string) {
            place_stops(&mut tx, ctx, &l, &truck, date).await?;
        }
    }
    if !dry {
        invalidate_route_plan(&mut tx, &ctx.workspace_id, id).await?;
    }
    tx.commit().await?;
    fire(&state.db, &ctx.workspace_id, emits);
    texts::fire_holds(&state.db, &ctx.workspace_id, &holds);
    let approved = approve_inline(state, ctx, b).await?;
    Ok(
        json!({ "order": l.order, "pending_texts": holds, "approved": approved, "tracking": tracking }),
    )
}

/// Put the order's stops on the (date, truck) route, creating the route as
/// `draft` when needed. Pending stops on other routes are removed.
async fn place_stops(
    conn: &mut PgConnection,
    ctx: &Ctx,
    l: &Locked,
    truck_id: &str,
    date: NaiveDate,
) -> DlResult<String> {
    let order_id = l.id();
    let (route_id, status): (String, String) = sqlx::query_as(
        "INSERT INTO dl_routes (id, workspace_id, date, truck_id, created_by) VALUES ($1, $2, $3, $4, $5) \
         ON CONFLICT (workspace_id, date, truck_id) DO UPDATE SET workspace_id = EXCLUDED.workspace_id \
         RETURNING id, status",
    )
    .bind(new_id("dlrt_"))
    .bind(&ctx.workspace_id)
    .bind(date)
    .bind(truck_id)
    .bind(ctx.actor())
    .fetch_one(&mut *conn)
    .await?;
    if status == "done" || status == "cancelled" {
        return Err(DlError::new(
            StatusCode::CONFLICT,
            "invalid_transition",
            "That truck's route for that day is closed.",
        )
        .with(json!({ "allowed": [] })));
    }
    sqlx::query(
        "DELETE FROM dl_stops WHERE order_id = $1 AND route_id <> $2 AND status = 'pending'",
    )
    .bind(&order_id)
    .bind(&route_id)
    .execute(&mut *conn)
    .await?;
    let (items, removals): (i64, i64) = sqlx::query_as(
        "SELECT count(*) FILTER (WHERE NOT is_removal), count(*) FILTER (WHERE is_removal) FROM dl_items WHERE order_id = $1",
    )
    .bind(&order_id)
    .fetch_one(&mut *conn)
    .await?;
    let stops = &l.otype["stops"];
    let key = l.type_key();
    let has_removal =
        s(stops, "removal") == Some("customer") && (key == "removal_only" || removals > 0);
    let mut kinds: Vec<(&str, i32)> = Vec::new();
    if s(stops, "pickup").is_some_and(|p| p != "none") {
        kinds.push(("pickup", 300));
    }
    if s(stops, "delivery").is_some_and(|d| d != "none") {
        let extra = (items.max(1) - 1) as i32 * 120 + if has_removal { 900 } else { 0 };
        kinds.push(("delivery", 600 + extra));
    }
    if has_removal {
        kinds.push(("removal", 900));
        kinds.push(("dump", 600));
    }
    for (kind, duration) in kinds {
        let at_customer = kind == "delivery" || kind == "removal";
        sqlx::query(
            "INSERT INTO dl_stops (id, route_id, order_id, kind, seq, window_start, window_end, planned_duration_s) \
             SELECT $1, $2, o.id, $4, (SELECT COALESCE(MAX(seq), 0) + 1 FROM dl_stops WHERE route_id = $2), \
                    CASE WHEN $5 THEN o.window_start END, CASE WHEN $5 THEN o.window_end END, $6 \
             FROM dl_orders o WHERE o.id = $3 \
             ON CONFLICT (route_id, order_id, kind) DO UPDATE SET window_start = EXCLUDED.window_start, \
                    window_end = EXCLUDED.window_end, planned_duration_s = EXCLUDED.planned_duration_s",
        )
        .bind(new_id("dlsp_"))
        .bind(&route_id)
        .bind(&order_id)
        .bind(kind)
        .bind(at_customer)
        .bind(duration)
        .execute(&mut *conn)
        .await?;
    }
    Ok(route_id)
}

/// Record a failed attempt and apply its outcome to the order: `rescheduled`
/// or `returned` → `booked`, `cancelled` → `cancelled`, `left_safe` → no change.
async fn record_attempt(
    conn: &mut PgConnection,
    ctx: &Ctx,
    l: &Locked,
    stop_id: Option<&str>,
    a: &Map<String, Value>,
    emits: &mut Vec<Emit>,
    holds: &mut Vec<Value>,
) -> DlResult<(Value, Value)> {
    let order_id = l.id();
    let mut row = pick(
        a,
        &[
            "reason",
            "outcome",
            "rescheduled_for_start",
            "rescheduled_for_end",
            "safe_place",
            "calls_made",
            "notes",
            "photo_id",
        ],
    );
    row.insert("id".into(), json!(new_id("dla_")));
    row.insert("order_id".into(), json!(order_id));
    row.insert("stop_id".into(), json!(stop_id));
    row.insert("decided_by".into(), json!(ctx.actor()));
    let attempt = insert_row(conn, "dl_attempts", &row).await?;
    let outcome = s(&attempt, "outcome").unwrap_or_default().to_string();
    log_event(
        conn,
        &ctx.workspace_id,
        Some(&order_id),
        None,
        &ctx.actor(),
        "attempt.failed",
        json!({ "attempt_id": attempt["id"], "stop_id": stop_id, "reason": attempt["reason"], "outcome": outcome }),
        false,
    )
    .await?;
    let status = l.status();
    let order = match outcome.as_str() {
        "rescheduled" | "returned" if matches!(status.as_str(), "picked_up" | "en_route") => {
            // System move defined by contract 5.1, not a flow edge a person picks.
            sqlx::query("UPDATE dl_stops SET status = 'skipped', revision = revision + 1 WHERE order_id = $1 AND status IN ('en_route', 'arrived')")
                .bind(&order_id)
                .execute(&mut *conn)
                .await?;
            set_status(
                conn,
                &ctx.workspace_id,
                &ctx.actor(),
                &l.order,
                "booked",
                emits,
            )
            .await?
        }
        "cancelled" => to_status(conn, ctx, l, "cancelled", false, None, emits, holds).await?,
        _ => l.order.clone(),
    };
    Ok((attempt, order))
}

async fn attempt(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
    body: Bytes,
) -> DlResult<Response> {
    let ctx = ctx(&state, &headers).await?;
    ctx.need_some(Cap::StopActions)?;
    let b = body_object(&body)?;
    let mut tx = state.db.begin().await?;
    if !ctx.is_staff() && !driver_sees_order(&mut tx, &ctx.user_id, &id).await? {
        return Err(DlError::forbidden());
    }
    let l = lock_order(&mut tx, &ctx.workspace_id, &id).await?;
    let stop_id = b.get("stop_id").and_then(Value::as_str).map(str::to_string);
    if let Some(stop) = &stop_id {
        let ok: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM dl_stops WHERE id = $1 AND order_id = $2)",
        )
        .bind(stop)
        .bind(&id)
        .fetch_one(&mut *tx)
        .await?;
        if !ok {
            return Err(DlError::bad("stop_id is not a stop of this order."));
        }
    }
    let (mut emits, mut holds) = (Vec::new(), Vec::new());
    let (attempt, order) = record_attempt(
        &mut tx,
        &ctx,
        &l,
        stop_id.as_deref(),
        &b,
        &mut emits,
        &mut holds,
    )
    .await?;
    tx.commit().await?;
    fire(&state.db, &ctx.workspace_id, emits);
    Ok((
        StatusCode::CREATED,
        Json(json!({ "attempt": attempt, "order": order })),
    )
        .into_response())
}

async fn erase(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> DlResult<Response> {
    let ctx = ctx(&state, &headers).await?;
    ctx.need(Cap::OwnerOnly)?;
    let mut tx = state.db.begin().await?;
    lock_order(&mut tx, &ctx.workspace_id, &id).await?;
    public_track::revoke_tokens(&mut tx, &id).await?;
    texts::cancel_live_holds(&mut tx, &id).await?;
    let order: Value = sqlx::query_scalar(
        "UPDATE dl_orders AS o SET customer_name = NULL, customer_phone = NULL, address_text = NULL, lat = NULL, \
         lng = NULL, notes = NULL, extraction = NULL, confidence = NULL, anonymized_at = now(), updated_at = now(), \
         revision = o.revision + 1 WHERE o.id = $1 RETURNING to_jsonb(o.*)",
    )
    .bind(&id)
    .fetch_one(&mut *tx)
    .await?;
    sqlx::query("UPDATE dl_messages SET body = NULL, to_e164 = NULL WHERE order_id = $1")
        .bind(&id)
        .execute(&mut *tx)
        .await?;
    log_event(
        &mut tx,
        &ctx.workspace_id,
        Some(&id),
        None,
        &ctx.actor(),
        "order.erased",
        json!({}),
        false,
    )
    .await?;
    tx.commit().await?;
    Ok(Json(json!({ "order": order })).into_response())
}

async fn events(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> DlResult<Response> {
    let ctx = ctx(&state, &headers).await?;
    ctx.need(Cap::OrdersWrite)?;
    let rows: Option<Value> = sqlx::query_scalar(
        "SELECT COALESCE(jsonb_agg(to_jsonb(e.*) ORDER BY e.at, e.id), '[]'::jsonb) FROM dl_events e \
         WHERE e.order_id = $1 AND e.workspace_id = $2 AND EXISTS (SELECT 1 FROM dl_orders o WHERE o.id = $1 AND o.workspace_id = $2)",
    )
    .bind(&id)
    .bind(&ctx.workspace_id)
    .fetch_optional(&state.db)
    .await?;
    Ok(Json(json!({ "events": rows.unwrap_or_else(|| json!([])) })).into_response())
}

/// `POST /stops/:id/action` (contract 5.5). Also used by the MCP `delivery_stop_action` tool (S9).
async fn stop_action(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
    body: Bytes,
) -> DlResult<Response> {
    let ctx = ctx(&state, &headers).await?;
    ctx.need_some(Cap::StopActions)?;
    let b = body_object(&body)?;
    Ok(Json(run_stop_action(&state, &ctx, &id, &b).await?).into_response())
}

pub async fn run_stop_action(
    state: &ApiState,
    ctx: &Ctx,
    stop_id: &str,
    b: &Map<String, Value>,
) -> DlResult<Value> {
    let action = b
        .get("action")
        .and_then(Value::as_str)
        .ok_or_else(|| DlError::bad("action is required."))?
        .to_string();
    let dry = flag(b, "dry_run");
    let mut tx = state.db.begin().await?;
    texts::lock(&mut tx, &ctx.workspace_id).await?;
    let row: Option<(Value, Value)> = sqlx::query_as(
        "SELECT to_jsonb(st.*), to_jsonb(r.*) FROM dl_stops st JOIN dl_routes r ON r.id = st.route_id \
         WHERE st.id = $1 AND r.workspace_id = $2 FOR UPDATE OF st",
    )
    .bind(stop_id)
    .bind(&ctx.workspace_id)
    .fetch_optional(&mut *tx)
    .await?;
    let (stop, route) = row.ok_or_else(DlError::forbidden)?;
    let drivers: Vec<String> = route["driver_ids"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    ctx.on_route(Cap::StopActions, &drivers)?;
    let route_id = s(&route, "id").unwrap_or_default().to_string();
    if matches!(s(&route, "status"), Some("done" | "cancelled")) {
        return Err(DlError::invalid_transition(&[]));
    }
    let order_id = s(&stop, "order_id").unwrap_or_default().to_string();
    let kind = s(&stop, "kind").unwrap_or_default().to_string();
    let l = lock_order(&mut tx, &ctx.workspace_id, &order_id).await?;
    let eff = stop_effect(
        &action,
        &kind,
        &l.type_key(),
        s(&stop, "status").unwrap_or_default(),
    )?;

    // Proof and removal checks for the stop that finishes the order.
    let photo_id = b
        .get("photo_id")
        .and_then(Value::as_str)
        .map(str::to_string);
    let signature = b
        .get("signature_photo_id")
        .and_then(Value::as_str)
        .map(str::to_string);
    for p in [&photo_id, &signature].into_iter().flatten() {
        let ok: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM dl_photos WHERE id = $1 AND workspace_id = $2)",
        )
        .bind(p)
        .bind(&ctx.workspace_id)
        .fetch_one(&mut *tx)
        .await?;
        if !ok {
            return Err(DlError::bad("That photo is not in this workspace."));
        }
    }
    let no_proof = b
        .get("no_proof_reason")
        .and_then(Value::as_str)
        .is_some_and(|r| !r.trim().is_empty());
    if eff.order_to == Some("delivered") {
        if photo_id.is_none() && signature.is_none() && !no_proof {
            return Err(DlError::missing_fields(&["photo_id"]));
        }
        if l.type_key() == "delivery_removal" {
            let removals: bool = sqlx::query_scalar(
                "SELECT EXISTS (SELECT 1 FROM dl_items WHERE order_id = $1 AND is_removal)",
            )
            .bind(&order_id)
            .fetch_one(&mut *tx)
            .await?;
            let note = b
                .get("note")
                .and_then(Value::as_str)
                .is_some_and(|n| !n.trim().is_empty());
            if removals && !flag(b, "removals_loaded") && !note {
                return Err(DlError::missing_fields(&["removals_loaded"]));
            }
        }
    }
    let attempt_input = if action == "attempt_failed" {
        Some(
            b.get("attempt")
                .and_then(Value::as_object)
                .cloned()
                .ok_or_else(|| DlError::missing_fields(&["attempt"]))?,
        )
    } else {
        None
    };

    let (mut emits, mut holds) = (Vec::new(), Vec::new());
    let mut stop_now = stop.clone();
    if dry {
        stop_now["status"] = json!(eff.stop_status);
    } else {
        if action == "start" {
            // One en_route stop per route: the previous one goes back to pending.
            let paused: Vec<String> = sqlx::query_scalar(
                "UPDATE dl_stops SET status = 'pending', started_at = NULL, revision = revision + 1 \
                 WHERE route_id = $1 AND status = 'en_route' AND id <> $2 RETURNING id",
            )
            .bind(&route_id)
            .bind(stop_id)
            .fetch_all(&mut *tx)
            .await?;
            for p in paused {
                log_event(
                    &mut tx,
                    &ctx.workspace_id,
                    None,
                    Some(&route_id),
                    &ctx.actor(),
                    "stop.paused",
                    json!({ "stop_id": p }),
                    false,
                )
                .await?;
            }
        }
        stop_now = sqlx::query_scalar(
            "UPDATE dl_stops AS st SET status = $2, revision = st.revision + 1, \
             started_at = CASE WHEN $2 = 'en_route' THEN now() ELSE st.started_at END, \
             arrived_at = CASE WHEN $2 = 'arrived' THEN now() ELSE st.arrived_at END, \
             done_at = CASE WHEN $2 = 'done' THEN now() ELSE st.done_at END, \
             photo_ids = CASE WHEN $3::text IS NULL THEN st.photo_ids ELSE array_append(st.photo_ids, $3) END, \
             signature_photo_id = COALESCE($4, st.signature_photo_id) \
             WHERE st.id = $1 RETURNING to_jsonb(st.*)",
        )
        .bind(stop_id)
        .bind(eff.stop_status)
        .bind(&photo_id)
        .bind(&signature)
        .fetch_one(&mut *tx)
        .await?;
        let ev = log_event(
            &mut tx,
            &ctx.workspace_id,
            Some(&order_id),
            Some(&route_id),
            &ctx.actor(),
            &format!("stop.{action}"),
            json!({ "stop_id": stop_id, "kind": kind, "status": eff.stop_status, "no_proof": no_proof }),
            false,
        )
        .await?;
        emits.push(Emit {
            name: "delivery.stop.updated",
            data: json!({
                "workspace_id": ctx.workspace_id, "route_id": route_id, "stop_id": stop_id,
                "order_id": order_id, "kind": kind, "status": eff.stop_status
            }),
            row_id: ev.to_string(),
            drivers: Some(drivers.clone()),
        });
    }

    let mut order = l.order.clone();
    match (action.as_str(), eff.order_to) {
        ("picked_up", Some(to)) => {
            let all_done: bool = if dry {
                true
            } else {
                sqlx::query_scalar(
                    "SELECT NOT EXISTS (SELECT 1 FROM dl_stops WHERE order_id = $1 AND kind = 'pickup' \
                     AND status NOT IN ('done', 'skipped'))",
                )
                .bind(&order_id)
                .fetch_one(&mut *tx)
                .await?
            };
            if all_done && l.status() != to {
                order = to_status(&mut tx, ctx, &l, to, dry, None, &mut emits, &mut holds).await?;
            }
        }
        ("attempt_failed", _) => {
            if let Some(a) = attempt_input.as_ref().filter(|_| !dry) {
                order = record_attempt(&mut tx, ctx, &l, Some(stop_id), a, &mut emits, &mut holds)
                    .await?
                    .1;
            }
        }
        (_, Some(to)) if l.status() != to => {
            order = to_status(&mut tx, ctx, &l, to, dry, None, &mut emits, &mut holds).await?;
        }
        _ => {}
    }
    if let Some(trigger) = eff.trigger {
        let actor = ctx.actor();
        let req = HoldRequest {
            workspace_id: &ctx.workspace_id,
            order_id: &order_id,
            on: trigger,
            actor: &actor,
            track_url: None,
            dry_run: dry,
        };
        holds.extend(texts::create_hold(&mut tx, &req).await?);
    }
    tx.commit().await?;
    fire(&state.db, &ctx.workspace_id, emits);
    texts::fire_holds(&state.db, &ctx.workspace_id, &holds);
    let approved = approve_inline(state, ctx, b).await?;
    Ok(json!({ "stop": stop_now, "order": order, "pending_texts": holds, "approved": approved }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn order(fields: Value) -> Value {
        fields
    }

    #[tokio::test]
    async fn editing_a_destination_invalidates_stale_geometry_and_downstream_etas() {
        use axum::{body::Body, http::Request};
        use tower::ServiceExt;
        let state = super::super::public_track::tests::fixture().await;
        sqlx::raw_sql("UPDATE dl_members SET role='owner'; UPDATE dl_routes SET vroom_request='{}',vroom_solution='{}',optimized_at=now(); UPDATE dl_stops SET eta=now();")
            .execute(&state.db).await.unwrap();
        let response = routes().with_state(state.clone()).oneshot(Request::builder().method("PATCH")
            .uri("/api/v2/delivery/orders/order").header("content-type","application/json")
            .header("x-test-session-user","driver")
            .body(Body::from(json!({"revision":1,"address_text":"New destination","lat":45.0,"lng":-93.0}).to_string())).unwrap()).await.unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let fresh: bool = sqlx::query_scalar("SELECT vroom_solution IS NULL AND vroom_request IS NULL AND optimized_at IS NULL FROM dl_routes WHERE id='route'").fetch_one(&state.db).await.unwrap();
        assert!(fresh);
        let stale: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM dl_stops WHERE route_id='route' AND eta IS NOT NULL",
        )
        .fetch_one(&state.db)
        .await
        .unwrap();
        assert_eq!(stale, 0);
        let (lat, status): (f64, String) =
            sqlx::query_as("SELECT lat,geocode_status FROM dl_orders WHERE id='order'")
                .fetch_one(&state.db)
                .await
                .unwrap();
        assert_eq!(lat, 45.0);
        assert_eq!(status, "manual");
    }

    #[test]
    fn delivery_flow_follows_contract_5_2() {
        let flow = seed_flow("delivery");
        assert!(check_transition(&flow, "draft", "received", Role::Dispatcher).is_ok());
        assert!(check_transition(&flow, "received", "booked", Role::Dispatcher).is_ok());
        assert!(check_transition(&flow, "booked", "picked_up", Role::Driver).is_ok());
        assert!(check_transition(&flow, "picked_up", "en_route", Role::Driver).is_ok());
        assert!(check_transition(&flow, "en_route", "delivered", Role::Driver).is_ok());
        // No skipping ahead.
        let err = check_transition(&flow, "draft", "booked", Role::Owner).unwrap_err();
        assert_eq!(err.code, "invalid_transition");
        assert_eq!(
            err.extra.unwrap()["allowed"],
            json!(["received", "cancelled"])
        );
        assert!(check_transition(&flow, "booked", "en_route", Role::Owner).is_err());
    }

    #[test]
    fn cancel_from_any_open_status_and_finals_are_final() {
        for key in TYPE_KEYS {
            let flow = seed_flow(key);
            for from in ["draft", "received", "booked"] {
                assert!(
                    check_transition(&flow, from, "cancelled", Role::Dispatcher).is_ok(),
                    "{key} {from}"
                );
            }
            assert!(allowed_next(&flow, "delivered", Role::Owner).is_empty());
            assert!(check_transition(&flow, "delivered", "cancelled", Role::Owner).is_err());
        }
    }

    #[test]
    fn only_the_owner_reopens_a_cancelled_order() {
        let flow = seed_flow("delivery");
        assert!(check_transition(&flow, "cancelled", "received", Role::Owner).is_ok());
        assert!(check_transition(&flow, "cancelled", "received", Role::Dispatcher).is_err());
        assert!(check_transition(&flow, "cancelled", "booked", Role::Owner).is_err());
    }

    #[test]
    fn removal_only_and_transfer_skip_their_missing_steps() {
        let removal = seed_flow("removal_only");
        assert!(check_transition(&removal, "booked", "en_route", Role::Driver).is_ok());
        assert!(check_transition(&removal, "booked", "picked_up", Role::Driver).is_err());
        let transfer = seed_flow("transfer");
        assert!(check_transition(&transfer, "picked_up", "delivered", Role::Driver).is_ok());
        assert!(check_transition(&transfer, "picked_up", "en_route", Role::Driver).is_err());
    }

    #[test]
    fn received_needs_contact_address_and_items() {
        let required = seed_required("delivery");
        let o = order(
            json!({ "order_no": "A4412", "customer_name": "Sam", "customer_phone": "612-555-0100", "address_text": " " }),
        );
        let missing = missing_fields(&required, "received", &o, 0);
        assert_eq!(missing, vec!["customer_phone", "items", "address_text"]);
        let ok = order(
            json!({ "order_no": "A4412", "customer_name": "Sam", "customer_phone": "+16125550100", "address_text": "1 Main" }),
        );
        assert!(missing_fields(&required, "received", &ok, 1).is_empty());
    }

    #[test]
    fn booked_needs_a_geocoded_address_and_a_window() {
        let required = seed_required("delivery");
        let mut o = json!({
            "order_no": "A1", "customer_name": "Sam", "customer_phone": "+16125550100", "address_text": "1 Main",
            "lat": 44.9, "lng": -93.2, "geocode_status": "failed"
        });
        assert_eq!(
            missing_fields(&required, "booked", &o, 1),
            vec!["lat", "lng", "booked_date", "window_start", "window_end"]
        );
        o["geocode_status"] = json!("manual");
        o["booked_date"] = json!("2026-12-16");
        o["window_start"] = json!("2026-12-16T16:00:00Z");
        o["window_end"] = json!("2026-12-16T18:00:00Z");
        assert!(missing_fields(&required, "booked", &o, 1).is_empty());
        // A transfer has no customer stop, so no address or pin.
        let t = json!({ "order_no": "T1", "customer_name": "Sam", "customer_phone": "+16125550100",
            "booked_date": "2026-12-16", "window_start": "x", "window_end": "y" });
        assert!(missing_fields(&seed_required("transfer"), "booked", &t, 1).is_empty());
    }

    #[test]
    fn stop_actions_follow_contract_5_5() {
        let e = stop_effect("start", "delivery", "delivery", "pending").unwrap();
        assert_eq!(
            e,
            StopEffect {
                stop_status: "en_route",
                order_to: Some("en_route"),
                trigger: Some("start")
            }
        );
        let e = stop_effect("delivered", "delivery", "delivery", "arrived").unwrap();
        assert_eq!((e.stop_status, e.order_to), ("done", Some("delivered")));
        let e = stop_effect("picked_up", "pickup", "delivery", "pending").unwrap();
        assert_eq!((e.stop_status, e.order_to), ("done", Some("picked_up")));
        assert_eq!(
            stop_effect("arrived", "dump", "delivery_removal", "pending")
                .unwrap()
                .order_to,
            None
        );
        // Removal stop finishes a removal-only order, not a delivery+removal one.
        assert_eq!(
            stop_effect("delivered", "removal", "removal_only", "arrived")
                .unwrap()
                .order_to,
            Some("delivered")
        );
        assert_eq!(
            stop_effect("delivered", "removal", "delivery_removal", "arrived")
                .unwrap()
                .order_to,
            None
        );
        assert_eq!(
            stop_effect("skip", "pickup", "delivery", "pending")
                .unwrap()
                .stop_status,
            "skipped"
        );
    }

    #[test]
    fn refused_stop_actions() {
        // A transfer has no en_route: start is refused.
        assert_eq!(
            stop_effect("start", "delivery", "transfer", "pending")
                .unwrap_err()
                .code,
            "invalid_transition"
        );
        // Wrong kind.
        assert!(stop_effect("start", "pickup", "delivery", "pending").is_err());
        // A finished stop takes no action.
        let err = stop_effect("skip", "delivery", "delivery", "done").unwrap_err();
        assert_eq!(err.extra.unwrap()["allowed"], json!([]));
    }

    #[test]
    fn seeds_cover_four_types_with_the_default_texts() {
        let types = seed_order_types();
        assert_eq!(types.len(), 4);
        let delivery = &types[0];
        let enabled: Vec<&str> = delivery["triggers"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|t| t["enabled"] == json!(true) && t["to"] == json!("customer"))
            .map(|t| t["text"].as_str().unwrap())
            .collect();
        assert_eq!(
            enabled,
            vec!["received", "booked", "picked_up", "on_the_way", "delivered"]
        );
        let transfer = types
            .iter()
            .find(|t| t["key"] == json!("transfer"))
            .unwrap();
        assert!(!transfer["triggers"]
            .as_array()
            .unwrap()
            .iter()
            .any(|t| t["text"] == json!("on_the_way")));
    }
}

/// Reusable draft-only destination for owner-provisioned hosted forms. The
/// binding is server-side. Public answers never select a workspace or role.
pub(crate) async fn form_draft(
    conn: &mut PgConnection,
    binding: &Value,
    form: &str,
    answers: &Value,
    receipt: &str,
) -> DlResult<()> {
    service_draft(conn,binding,form,answers,receipt,None).await.map(|_|())
}

pub(crate) async fn service_draft(conn:&mut PgConnection,binding:&Value,form:&str,answers:&Value,receipt:&str,existing:Option<&str>)->DlResult<String>{
    let invalid = || DlError::bad("Check the request details.");
    if binding["kind"] != "delivery.draft" {
        return Err(invalid());
    }
    let workspace = binding["workspace"].as_str().ok_or_else(invalid)?;
    let owner = binding["owner"].as_str().ok_or_else(invalid)?;
    let read = |key: &str| answers[key].as_str().unwrap_or("").trim();
    let key = binding["types"][read("service")].as_str().ok_or_else(invalid)?;
    let type_id: String = sqlx::query_scalar(
        "SELECT t.id FROM dl_order_types t JOIN dl_workspaces w ON t.workspace_id=w.id
         JOIN dl_members m ON m.workspace_id=w.id WHERE w.deleted_at IS NULL AND w.id=$1
         AND t.key=$2 AND m.user_id=$3 AND m.role='owner' FOR SHARE OF w,m,t",
    )
    .bind(workspace).bind(key).bind(owner).fetch_optional(&mut *conn).await?
    .ok_or_else(DlError::not_found)?;
    let digits: String = read("customer_phone").chars().filter(char::is_ascii_digit).collect();
    let phone = if digits.len()==10 && !read("customer_phone").starts_with('+') {
        format!("+1{digits}")
    } else {
        format!("+{digits}")
    };
    if !is_e164(&phone) || read("customer_name").is_empty() || read("items").is_empty() {
        return Err(invalid());
    }
    let mut notes = format!("Unverified public request · {form}");
    for (field, value) in answers.as_object().ok_or_else(invalid)? {
        if !matches!(field.as_str(), "customer_name"|"customer_phone"|"address_text"|"items") {
            notes.push_str(&format!("\n{}: {}",field.replace('_'," "),value.as_str().unwrap_or("")));
        }
    }
    let order = if let Some(id)=existing {
        if sqlx::query("UPDATE dl_orders SET type_id=$3,customer_name=$4,customer_phone=$5,address_text=$6,notes=$7,transfer=$8,revision=revision+1,updated_at=now() WHERE workspace_id=$1 AND id=$2 AND status='draft' AND created_by='public_form' AND booked_date IS NULL")
            .bind(workspace).bind(id).bind(type_id).bind(read("customer_name")).bind(phone).bind(read("address_text")).bind(notes).bind(key=="transfer").execute(&mut *conn).await?.rows_affected()!=1{return Err(invalid())}
        id.to_owned()
    }else{
    let order = new_id("dlo_");
    sqlx::query("INSERT INTO dl_orders(id,workspace_id,type_id,order_no,status,customer_name,customer_phone,address_text,notes,created_by,transfer)
        VALUES($1,$2,$3,$4,'draft',$5,$6,$7,$8,'public_form',$9)")
        .bind(&order).bind(workspace).bind(type_id).bind(format!("WEB-{receipt}"))
        .bind(read("customer_name")).bind(phone).bind(read("address_text")).bind(notes)
        .bind(key=="transfer").execute(&mut *conn).await?;
    order
    };
    let mut items=vec![];
    for (field,removal) in [("items",key=="removal_only"),("removals",true)] {
        for line in read(field).lines().map(str::trim).filter(|v|!v.is_empty()) {
            let (qty, description)=line.split_once(' ').and_then(|(n,d)|{
                let q=n.trim_end_matches(['x','X','×']).parse::<u16>().ok()?;
                (q>0 && q<=100 && !d.trim().is_empty()).then_some((q,d.trim()))
            }).unwrap_or((1,line));
            items.push(json!({"description":description,"qty":qty,"is_removal":removal}));
        }
    }
    replace_items(conn,&order,&Value::Array(items)).await?;
    log_event(conn,workspace,Some(&order),None,"public_form",if existing.is_some(){"order.updated"}else{"order.created"},json!({"source":"public_form","type":key}),false).await?;
    Ok(order)
}

#[tokio::test]
async fn hosted_form_draft_is_unverified_and_has_no_side_effects() {
    let state=super::public_track::tests::fixture().await;
    let mut tx=state.db.begin().await.unwrap();
    let binding=json!({"kind":"delivery.draft","workspace":"w","owner":"owner","types":{"Moving":"delivery"}});
    let data=json!({"customer_name":"Test","customer_phone":"6125550100","items":"2 Chairs\n1 Table","service":"Moving","rep_name":"Staff"});
    assert!(form_draft(&mut tx,&binding,"rep",&data,"1234").await.is_err());
    sqlx::query("INSERT INTO dl_members(workspace_id,user_id,role) VALUES('w','owner','owner')").execute(&mut *tx).await.unwrap();
    form_draft(&mut tx,&binding,"rep",&data,"1234").await.unwrap();
    let ok:bool=sqlx::query_scalar("SELECT status='draft' AND payment_status='none' AND booked_date IS NULL AND notes LIKE '%Staff%' AND (SELECT sum(qty) FROM dl_items WHERE order_id=o.id)=3 AND NOT EXISTS(SELECT 1 FROM dl_messages WHERE order_id=o.id) FROM dl_orders o WHERE order_no='WEB-1234'").fetch_one(&mut *tx).await.unwrap();
    assert!(ok);
    tx.rollback().await.unwrap();
}
