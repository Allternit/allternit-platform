//! Delivery crew (Allternit Apps), migration 184.
//! Contract: `docs/contracts/CONTRACT-delivery-2026-12-11.md` (sections 3-7, 10, 14, 15, 17).
//!
//! Every route lives under `/api/v2/delivery`. Auth is the signed-in Clerk
//! session (API tokens are refused) plus the workspace role from `dl_members`
//! (owner / dispatcher / driver, contract section 3). A caller in several
//! workspaces sends `X-Delivery-Workspace: <dlw_id>`.
//!
//! This file declares every delivery submodule so no later lane edits it.
//! Each lane replaces its own file whole:
//!
//! | File | Lane |
//! |---|---|
//! | `crew.rs`, `orders.rs`, this file | S3 |
//! | `public_track.rs`, `pings.rs` | S4 |
//! | `intake.rs` | S5 |
//! | `routing.rs` | S6 |
//! | `square.rs`, `square_webhook.rs` | S7 |
//! | `texts.rs`, `outbox.rs` | S8 |
//! | `notify.rs` | S10 |
//!
//! Errors are `{"error":"<code>","message":"<plain English>", ...extra}`
//! ([`DlError`]). Customer details are PII: logs, `dl_events` payloads,
//! `delivery.*` events and error messages carry ids, statuses, codes and
//! last-4 digits only (contract section 15). Retention runs from
//! [`start_retention_task`] (hourly, in-process, like the Spaces purge).

pub mod crew;
pub mod equipment;
pub mod intake;
pub mod navigation;
pub mod notify;
pub mod orders;
pub mod outbox;
pub mod pings;
pub mod public_track;
pub mod routing;
pub mod sharing;
pub mod square;
pub mod square_webhook;
pub mod texts;
pub mod records;

use std::sync::Arc;

use axum::{
    http::{header, HeaderMap, HeaderValue, StatusCode},
    response::{IntoResponse, Response},
    Json, Router,
};
use chrono::Utc;
use serde_json::{json, Map, Value};
use sqlx::{PgConnection, PgPool};

use crate::error::ApiError;
use crate::ApiState;

/// Base path of the crew API.
pub const BASE: &str = "/api/v2/delivery";

/// Every delivery route (crew, public tracking, webhooks). All answers are `no-store`.
pub fn routes() -> Router<Arc<ApiState>> {
    Router::new()
        .merge(crew::routes())
        .merge(crate::routes::service::routes())
        .merge(navigation::routes())
        .merge(sharing::routes())
        .merge(orders::routes())
        .merge(public_track::routes())
        .merge(pings::routes())
        .merge(intake::routes())
        .merge(routing::routes())
        .merge(square::routes())
        .merge(square_webhook::routes())
        .merge(texts::routes())
        .merge(records::routes())
        .merge(outbox::routes())
        .merge(notify::routes())
        .layer(axum::middleware::map_response(no_store))
        .layer(axum::middleware::from_fn(classify_limit))
}

// Internal route classification, overwritten before authentication. Never trust
// a caller-supplied marker. Shared ctx/session helpers enforce user/workspace keys.
async fn classify_limit(
    mut request: axum::extract::Request,
    next: axum::middleware::Next,
) -> Response {
    request.headers_mut().remove("x-delivery-internal-limit");
    let lane = match (request.method().as_str(), request.uri().path()) {
        ("POST", "/api/v2/delivery/intake") => Some("intake"),
        ("POST", "/api/v2/delivery/routes/optimize") => Some("optimize"),
        _ => None,
    };
    if let Some(lane) = lane {
        request
            .headers_mut()
            .insert("x-delivery-internal-limit", HeaderValue::from_static(lane));
    }
    next.run(request).await
}

async fn no_store(mut response: Response) -> Response {
    let headers = response.headers_mut();
    if !headers.contains_key(header::CACHE_CONTROL) {
        headers.insert(
            header::CACHE_CONTROL,
            HeaderValue::from_static("private, no-store"),
        );
    }
    response
}

// ---------------------------------------------------------------------------
// Errors (contract 6.2)
// ---------------------------------------------------------------------------

#[derive(Debug)]
pub struct DlError {
    pub status: StatusCode,
    pub code: &'static str,
    pub message: String,
    pub extra: Option<Value>,
}

pub type DlResult<T> = Result<T, DlError>;

impl DlError {
    pub fn new(status: StatusCode, code: &'static str, message: impl Into<String>) -> Self {
        Self {
            status,
            code,
            message: message.into(),
            extra: None,
        }
    }
    /// Extra keys merged into the error body, e.g. `{"allowed":[...]}`.
    pub fn with(mut self, extra: Value) -> Self {
        self.extra = Some(extra);
        self
    }
    pub fn unauthorized() -> Self {
        Self::new(StatusCode::UNAUTHORIZED, "unauthorized", "Sign in first.")
    }
    /// Role too low, not a member, or an unknown id in another workspace (no oracle).
    pub fn forbidden() -> Self {
        Self::new(
            StatusCode::FORBIDDEN,
            "forbidden",
            "Your role in this workspace can't do that.",
        )
    }
    pub fn not_found() -> Self {
        Self::new(StatusCode::NOT_FOUND, "not_found", "Not found.")
    }
    pub fn bad(message: impl Into<String>) -> Self {
        Self::new(StatusCode::BAD_REQUEST, "bad_request", message)
    }
    pub fn workspace_required() -> Self {
        Self::new(
            StatusCode::BAD_REQUEST,
            "workspace_required",
            "Pick a workspace (X-Delivery-Workspace header).",
        )
    }
    pub fn internal() -> Self {
        Self::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "internal",
            "Something went wrong. Try again.",
        )
    }
    pub fn missing_fields(fields: &[&str]) -> Self {
        Self::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            "missing_fields",
            "Some fields are missing.",
        )
        .with(json!({ "fields": fields }))
    }
    pub fn invalid_transition(allowed: &[String]) -> Self {
        Self::new(
            StatusCode::CONFLICT,
            "invalid_transition",
            "That move is not allowed for this order.",
        )
        .with(json!({ "allowed": allowed }))
    }
    pub fn revision_conflict(current: i64) -> Self {
        Self::new(
            StatusCode::CONFLICT,
            "revision_conflict",
            "Someone changed this first. Reload and try again.",
        )
        .with(json!({ "current_revision": current }))
    }
    pub fn payload_too_large() -> Self {
        Self::new(
            StatusCode::PAYLOAD_TOO_LARGE,
            "payload_too_large",
            "The photo is over 8 MB.",
        )
    }
}

impl IntoResponse for DlError {
    fn into_response(self) -> Response {
        let retry_after = self
            .extra
            .as_ref()
            .and_then(|v| v.get("retry_after"))
            .and_then(Value::as_u64)
            .unwrap_or(60)
            .max(1);
        let mut body = Map::new();
        body.insert("error".into(), Value::String(self.code.into()));
        body.insert("message".into(), Value::String(self.message));
        if let Some(Value::Object(extra)) = self.extra {
            for (k, v) in extra {
                body.insert(k, v);
            }
        }
        let mut response = (self.status, Json(Value::Object(body))).into_response();
        if self.status == StatusCode::TOO_MANY_REQUESTS {
            response.headers_mut().insert(
                header::RETRY_AFTER,
                HeaderValue::from_str(&retry_after.to_string()).unwrap(),
            );
        }
        response
    }
}

impl From<sqlx::Error> for DlError {
    fn from(e: sqlx::Error) -> Self {
        // Log the SQLSTATE and constraint only: a row's DETAIL can hold customer data.
        if let Some(db) = e.as_database_error() {
            let code = db.code().map(|c| c.to_string()).unwrap_or_default();
            let constraint = db.constraint().unwrap_or("").to_string();
            match code.as_str() {
                // Bad input value / check / not-null / foreign key / out of range / datetime.
                "22P02" | "22003" | "22007" | "22008" | "22023" | "23502" | "23503" | "23514"
                | "2202E" => {
                    return DlError::bad(format!(
                        "A field has a value that isn't allowed ({constraint})."
                    ));
                }
                "23505" => {
                    return DlError::new(StatusCode::CONFLICT, "conflict", "That already exists.");
                }
                _ => {
                    tracing::error!(code = %code, constraint = %constraint, "delivery: database error")
                }
            }
        } else {
            tracing::error!("delivery: database error: {}", sqlx_kind(&e));
        }
        DlError::internal()
    }
}

fn sqlx_kind(e: &sqlx::Error) -> &'static str {
    match e {
        sqlx::Error::RowNotFound => "row_not_found",
        sqlx::Error::PoolTimedOut => "pool_timed_out",
        sqlx::Error::ColumnDecode { .. } => "column_decode",
        sqlx::Error::Io(_) => "io",
        _ => "other",
    }
}

impl From<ApiError> for DlError {
    fn from(e: ApiError) -> Self {
        match e {
            ApiError::Forbidden(_) => DlError::forbidden(),
            ApiError::Unauthorized(_)
            | ApiError::InvalidToken(_)
            | ApiError::TokenExpired(_)
            | ApiError::InvalidCredentials(_) => DlError::unauthorized(),
            _ => DlError::internal(),
        }
    }
}

// ---------------------------------------------------------------------------
// Roles (contract 3)
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    Owner,
    Dispatcher,
    Driver,
}

impl Role {
    pub fn parse(s: &str) -> Option<Role> {
        match s {
            "owner" => Some(Role::Owner),
            "dispatcher" => Some(Role::Dispatcher),
            "driver" => Some(Role::Driver),
            _ => None,
        }
    }
    pub fn as_str(self) -> &'static str {
        match self {
            Role::Owner => "owner",
            Role::Dispatcher => "dispatcher",
            Role::Driver => "driver",
        }
    }
}

/// A row of the contract 3 table.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cap {
    /// Workspace settings beyond brand and hours (name, tz, warehouse, caps).
    WorkspaceSettings,
    /// Brand, quiet hours, day/slot, reply phone.
    WorkspaceBrandHours,
    /// `sms_enabled`, Square connect, members and roles, retention.
    OwnerOnly,
    /// Trucks, stores, reps, templates.
    MasterData,
    /// Order types (labels, triggers, required, steps).
    OrderTypes,
    /// Intake, orders create/edit, book, week board, optimize, pay link.
    OrdersWrite,
    /// Reading orders.
    OrdersRead,
    /// Approve and deny texts.
    ApproveTexts,
    /// Stop actions, pings, load list.
    StopActions,
    /// Sender phone registration.
    SenderPhone,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Access {
    Yes,
    /// Only on routes where the caller is in `driver_ids`.
    OwnRoutes,
    No,
}

/// The contract 3 role table as code. Every check in the delivery routes goes through it.
pub fn access(role: Role, cap: Cap) -> Access {
    use Access::*;
    match (role, cap) {
        (Role::Owner, _) => Yes,
        (
            Role::Dispatcher,
            Cap::WorkspaceBrandHours | Cap::MasterData | Cap::OrdersWrite | Cap::OrdersRead,
        ) => Yes,
        (Role::Dispatcher, Cap::ApproveTexts | Cap::StopActions) => Yes,
        (Role::Dispatcher, _) => No,
        (Role::Driver, Cap::OrdersRead | Cap::ApproveTexts | Cap::StopActions) => OwnRoutes,
        (Role::Driver, _) => No,
    }
}

/// Whether `user` may act on a route with these drivers for `cap`.
pub fn may_on_route(role: Role, cap: Cap, user: &str, driver_ids: &[String]) -> bool {
    match access(role, cap) {
        Access::Yes => true,
        Access::OwnRoutes => driver_ids.iter().any(|d| d == user),
        Access::No => false,
    }
}

/// The signed-in caller in one workspace.
#[derive(Clone, Debug)]
pub struct Ctx {
    pub user_id: String,
    pub workspace_id: String,
    pub role: Role,
    pub tz: String,
}

impl Ctx {
    /// `user:<id>`, the actor string for `dl_events` and `created_by`.
    pub fn actor(&self) -> String {
        format!("user:{}", self.user_id)
    }
    /// Full access to `cap`, else 403. `OwnRoutes` does not pass here; use [`Ctx::on_route`].
    pub fn need(&self, cap: Cap) -> DlResult<()> {
        match access(self.role, cap) {
            Access::Yes => Ok(()),
            _ => Err(DlError::forbidden()),
        }
    }
    /// Any access to `cap` (full or own routes), else 403.
    pub fn need_some(&self, cap: Cap) -> DlResult<()> {
        match access(self.role, cap) {
            Access::No => Err(DlError::forbidden()),
            _ => Ok(()),
        }
    }
    pub fn is_staff(&self) -> bool {
        matches!(self.role, Role::Owner | Role::Dispatcher)
    }
    pub fn on_route(&self, cap: Cap, driver_ids: &[String]) -> DlResult<()> {
        if may_on_route(self.role, cap, &self.user_id, driver_ids) {
            Ok(())
        } else {
            Err(DlError::forbidden())
        }
    }
}

/// The signed-in Clerk user; API tokens are 403.
pub async fn session_user(state: &ApiState, headers: &HeaderMap) -> DlResult<String> {
    #[cfg(test)]
    let test_user = headers
        .get("x-test-session-user")
        .and_then(|v| v.to_str().ok())
        .map(str::to_string);
    #[cfg(not(test))]
    let test_user: Option<String> = None;
    // Verified MCP identity exists only during private in-process dispatch.
    // External HTTP headers cannot establish this context. Limits below still apply.
    let internal = super::mcp_edge_delivery::internal_user();
    let user = match internal.or(test_user) {
        Some(user) => user,
        None => {
            crate::auth::require_session_user(&state.db, headers)
                .await?
                .id
        }
    };
    delivery_limit(state, &format!("dl:user:{user}"), 120).await?;
    if headers
        .get("x-delivery-internal-limit")
        .and_then(|v| v.to_str().ok())
        == Some("intake")
    {
        delivery_limit(state, &format!("dl:intake:{user}"), 20).await?;
    }
    Ok(user)
}

async fn delivery_limit(state: &ApiState, key: &str, max: u32) -> DlResult<()> {
    state
        .rate_limiter
        .check_with_limit(key, max)
        .await
        .map(|_| ())
        .map_err(|info| {
            DlError::new(
                StatusCode::TOO_MANY_REQUESTS,
                "rate_limited",
                "Too many requests. Try again shortly.",
            )
            .with(json!({"retry_after":info.reset_after.as_secs()+1}))
        })
}

/// The caller and their role in the workspace named by `X-Delivery-Workspace`,
/// or their only workspace. Not a member: 403. Several and no header: 400.
pub async fn ctx(state: &ApiState, headers: &HeaderMap) -> DlResult<Ctx> {
    let user_id = session_user(state, headers).await?;
    let wanted = headers
        .get("x-delivery-workspace")
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|v| !v.is_empty());
    let rows: Vec<(String, String, String)> = if let Some(board) =
        super::mcp_edge_delivery::guest_board()
    {
        if wanted != Some(board.as_str()) || user_id != format!("guest:{board}") {
            return Err(DlError::forbidden());
        }
        sqlx::query_as("SELECT id, 'dispatcher'::text, tz FROM dl_workspaces WHERE id = $1 AND deleted_at IS NULL")
            .bind(board).fetch_all(&state.db).await?
    } else {
        sqlx::query_as(
        "SELECT m.workspace_id, m.role, w.tz FROM dl_members m JOIN dl_workspaces w ON w.id = m.workspace_id \
         WHERE m.user_id = $1 AND w.deleted_at IS NULL AND ($2::text IS NULL OR m.workspace_id = $2) LIMIT 2",
    )
    .bind(&user_id)
    .bind(wanted)
    .fetch_all(&state.db)
    .await?
    };
    let (workspace_id, role, tz) = match rows.len() {
        0 => return Err(DlError::forbidden()),
        1 => rows.into_iter().next().unwrap_or_default(),
        _ => return Err(DlError::workspace_required()),
    };
    let role = Role::parse(&role).ok_or_else(DlError::forbidden)?;
    if headers
        .get("x-delivery-internal-limit")
        .and_then(|v| v.to_str().ok())
        == Some("optimize")
    {
        // Rate keys follow authorized tenancy, never an arbitrary header value.
        delivery_limit(state, &format!("dl:optimize:{workspace_id}"), 6).await?;
    }
    Ok(Ctx {
        user_id,
        workspace_id,
        role,
        tz,
    })
}

// ---------------------------------------------------------------------------
// Small helpers shared by every delivery file
// ---------------------------------------------------------------------------

/// `dlw_…` style id: the prefix and 24 hex characters.
pub fn new_id(prefix: &str) -> String {
    crate::routes::platform_v1::new_id(prefix)
}

/// The last 4 digits of a phone number, the only form that may be logged.
pub fn last4(phone: &str) -> String {
    let digits: Vec<char> = phone.chars().filter(|c| c.is_ascii_digit()).collect();
    digits[digits.len().saturating_sub(4)..].iter().collect()
}

/// `+` and 7 to 15 digits, first digit not 0.
pub fn is_e164(s: &str) -> bool {
    let Some(rest) = s.strip_prefix('+') else {
        return false;
    };
    (7..=15).contains(&rest.len())
        && rest.bytes().all(|b| b.is_ascii_digit())
        && !rest.starts_with('0')
}

/// `#rrggbb`.
pub fn is_hex_color(s: &str) -> bool {
    s.len() == 7 && s.starts_with('#') && s[1..].bytes().all(|b| b.is_ascii_hexdigit())
}

/// A JSON object body; an empty body is `{}`.
pub fn body_object(body: &[u8]) -> DlResult<Map<String, Value>> {
    if body.is_empty() {
        return Ok(Map::new());
    }
    match serde_json::from_slice::<Value>(body) {
        Ok(Value::Object(map)) => Ok(map),
        _ => Err(DlError::bad("Expected a JSON object.")),
    }
}

/// Keep only `allowed` keys of `input`.
pub fn pick(input: &Map<String, Value>, allowed: &[&str]) -> Map<String, Value> {
    input
        .iter()
        .filter(|(k, _)| allowed.contains(&k.as_str()))
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect()
}

/// `INSERT INTO <table>` the columns named by `row`'s keys (callers whitelist
/// them; the names are never user text). Postgres casts each JSON value to
/// the column type; a bad value is 400.
pub async fn insert_row(
    conn: &mut PgConnection,
    table: &'static str,
    row: &Map<String, Value>,
) -> DlResult<Value> {
    let cols: Vec<&str> = row.keys().map(String::as_str).collect();
    let sel: Vec<String> = cols.iter().map(|c| format!("r.{c}")).collect();
    let sql = format!(
        "INSERT INTO {table} AS t ({}) SELECT {} FROM jsonb_populate_record(NULL::{table}, $1) r RETURNING to_jsonb(t.*)",
        cols.join(", "),
        sel.join(", ")
    );
    Ok(sqlx::query_scalar::<_, Value>(&sql)
        .bind(Value::Object(row.clone()))
        .fetch_one(&mut *conn)
        .await?)
}

/// `UPDATE <table>` the columns named by `set`'s keys on the row `id` of
/// workspace `ws`. `None` when no such row. An empty `set` reads the row.
pub async fn update_row(
    conn: &mut PgConnection,
    table: &'static str,
    id: &str,
    ws: &str,
    set: &Map<String, Value>,
    extra_set: &str,
) -> DlResult<Option<Value>> {
    let mut parts: Vec<String> = set.keys().map(|c| format!("{c} = r.{c}")).collect();
    if !extra_set.is_empty() {
        parts.push(extra_set.to_string());
    }
    if parts.is_empty() {
        let sql =
            format!("SELECT to_jsonb(t.*) FROM {table} t WHERE t.id = $1 AND t.workspace_id = $2");
        return Ok(sqlx::query_scalar::<_, Value>(&sql)
            .bind(id)
            .bind(ws)
            .fetch_optional(&mut *conn)
            .await?);
    }
    let sql = format!(
        "UPDATE {table} AS t SET {} FROM jsonb_populate_record(NULL::{table}, $3) r \
         WHERE t.id = $1 AND t.workspace_id = $2 RETURNING to_jsonb(t.*)",
        parts.join(", ")
    );
    Ok(sqlx::query_scalar::<_, Value>(&sql)
        .bind(id)
        .bind(ws)
        .bind(Value::Object(set.clone()))
        .fetch_optional(&mut *conn)
        .await?)
}

/// A string field of a JSON row.
pub fn s<'a>(v: &'a Value, key: &str) -> Option<&'a str> {
    v.get(key).and_then(Value::as_str)
}

// ---------------------------------------------------------------------------
// Audit log (dl_events) and delivery.* events (contract 10)
// ---------------------------------------------------------------------------

/// Append a `dl_events` row and return its id. `payload` holds ids, statuses,
/// codes and last-4 digits only.
#[allow(clippy::too_many_arguments)]
pub async fn log_event(
    conn: &mut PgConnection,
    workspace_id: &str,
    order_id: Option<&str>,
    route_id: Option<&str>,
    actor: &str,
    kind: &str,
    payload: Value,
    public: bool,
) -> DlResult<i64> {
    Ok(sqlx::query_scalar::<_, i64>(
        "INSERT INTO dl_events (workspace_id, order_id, route_id, actor, kind, payload, public) \
         VALUES ($1, $2, $3, $4, $5, $6, $7) RETURNING id",
    )
    .bind(workspace_id)
    .bind(order_id)
    .bind(route_id)
    .bind(actor)
    .bind(kind)
    .bind(payload)
    .bind(public)
    .fetch_one(&mut *conn)
    .await?)
}

/// One `delivery.*` event to emit after the transaction commits.
#[derive(Clone, Debug)]
pub struct Emit {
    pub name: &'static str,
    pub data: Value,
    /// Unique per change (a `dl_events` id or a row id), part of `source_id`.
    pub row_id: String,
    /// `Some(drivers)` for route events: those drivers get it too.
    pub drivers: Option<Vec<String>>,
}

/// Emit `delivery.*` events to the workspace's members in the background:
/// owners and dispatchers always, drivers only for their own route events.
/// `source_id` = `<event>:<row id>:<member>` so a retry never duplicates.
pub fn fire(db: &PgPool, workspace_id: &str, emits: Vec<Emit>) {
    if emits.is_empty() {
        return;
    }
    let db = db.clone();
    let workspace_id = workspace_id.to_string();
    tokio::spawn(async move {
        let members: Vec<(String, String)> =
            match sqlx::query_as("SELECT user_id, role FROM dl_members WHERE workspace_id = $1")
                .bind(&workspace_id)
                .fetch_all(&db)
                .await
            {
                Ok(m) => m,
                Err(_) => return,
            };
        let now = Utc::now();
        for e in emits {
            for (user, role) in &members {
                let staff = role == "owner" || role == "dispatcher";
                let driver_here = e
                    .drivers
                    .as_ref()
                    .is_some_and(|d| d.iter().any(|x| x == user));
                if !staff && !driver_here {
                    continue;
                }
                let source_id = format!("{}:{}:{}", e.name, e.row_id, user);
                if let Err(err) = crate::routes::allternit_events::emit_user_event(
                    &db,
                    user,
                    e.name,
                    &e.data,
                    Some(now),
                    "delivery",
                    Some(&source_id),
                )
                .await
                {
                    tracing::warn!(
                        event = e.name,
                        "delivery: event emit failed: {}",
                        sqlx_kind(&err)
                    );
                }
            }
            notify::after_event(&db, &workspace_id, &e).await;
        }
    });
}

// ---------------------------------------------------------------------------
// Retention (contract 15)
// ---------------------------------------------------------------------------

/// Hourly retention pass, started from `main.rs` beside the Spaces purge.
/// No OS-level scheduled job: it runs inside cloud-api.
pub fn start_retention_task(db: PgPool) {
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(std::time::Duration::from_secs(3600));
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            tick.tick().await;
            match run_retention(&db).await {
                Ok(0) => {}
                Ok(n) => tracing::info!(rows = n, "delivery: retention pass"),
                // Before migration 184 is applied the tables are missing; try again next hour.
                Err(e) => tracing::warn!("delivery: retention pass skipped: {}", sqlx_kind(&e)),
            }
        }
    });
}

/// Delete or scrub what contract 15 says to. Returns the rows touched.
/// `dl_events` is kept (its payloads hold no PII).
pub async fn run_retention(db: &PgPool) -> Result<u64, sqlx::Error> {
    let mut total = texts::maintain(db).await?;
    let steps: [&str; 9] = [
        "UPDATE dl_tokens SET token_encrypted=NULL WHERE token_encrypted IS NOT NULL AND (expires_at<=now() OR revoked_at IS NOT NULL)",
        // GPS pings: 48 hours.
        "DELETE FROM dl_pings WHERE at < now() - interval '48 hours'",
        // Intake photos: 30 days after the order is delivered or cancelled.
        "UPDATE dl_photos p SET expires_at = COALESCE(o.delivered_at, o.cancelled_at) + interval '30 days' \
         FROM dl_orders o WHERE o.photo_id = p.id AND p.kind = 'intake' AND p.expires_at IS NULL \
         AND COALESCE(o.delivered_at, o.cancelled_at) IS NOT NULL",
        // Proof and signature photos: 12 months after delivery.
        "UPDATE dl_photos p SET expires_at = o.delivered_at + interval '12 months' \
         FROM dl_stops st JOIN dl_orders o ON o.id = st.order_id \
         WHERE (p.id = ANY(st.photo_ids) OR p.id = st.signature_photo_id) AND p.kind IN ('proof', 'signature') \
         AND p.expires_at IS NULL AND o.delivered_at IS NOT NULL",
        // Photos never attached to anything: 30 days. Workspace logos are never
        // attached to an order; they live until replaced or cleared (crew.rs).
        "UPDATE dl_photos p SET expires_at = p.created_at + interval '30 days' WHERE p.expires_at IS NULL \
         AND p.kind <> 'logo' \
         AND p.created_at < now() - interval '30 days' \
         AND NOT EXISTS (SELECT 1 FROM dl_orders o WHERE o.photo_id = p.id) \
         AND NOT EXISTS (SELECT 1 FROM dl_stops st WHERE p.id = ANY(st.photo_ids) OR p.id = st.signature_photo_id) \
         AND NOT EXISTS (SELECT 1 FROM dl_attempts a WHERE a.photo_id = p.id)",
        "DELETE FROM dl_photos WHERE expires_at IS NOT NULL AND expires_at < now()",
        // Customer push subscriptions go with the token.
        "DELETE FROM dl_customer_push c WHERE NOT EXISTS (SELECT 1 FROM dl_tokens t WHERE t.order_id = c.order_id \
         AND t.revoked_at IS NULL AND t.expires_at > now())",
        // Text body and number are NULL at every terminal status (safety net for S8's own nulling).
        "UPDATE dl_messages SET body = NULL, to_e164 = NULL, updated_at = now() \
         WHERE status IN ('submitted', 'failed', 'expired', 'denied', 'cancelled', 'unknown') \
         AND (body IS NOT NULL OR to_e164 IS NOT NULL)",
        // Customer PII on finished orders: retention_months after delivered/cancelled.
        "UPDATE dl_orders o SET customer_name = NULL, customer_phone = NULL, address_text = NULL, lat = NULL, \
         lng = NULL, notes = NULL, extraction = NULL, confidence = NULL, anonymized_at = now(), updated_at = now() \
         FROM dl_workspaces w WHERE w.id = o.workspace_id AND o.anonymized_at IS NULL \
         AND o.status IN ('delivered', 'cancelled') \
         AND COALESCE(o.delivered_at, o.cancelled_at) < now() - make_interval(months => w.retention_months)",
    ];
    for sql in steps {
        total += sqlx::query(sql).execute(db).await?.rows_affected();
    }
    Ok(total)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn role_table_matches_contract_section_3() {
        // Owner can do everything.
        for cap in [
            Cap::WorkspaceSettings,
            Cap::OwnerOnly,
            Cap::OrderTypes,
            Cap::SenderPhone,
            Cap::OrdersWrite,
        ] {
            assert_eq!(access(Role::Owner, cap), Access::Yes);
        }
        // Dispatcher: brand and hours, master data, orders, texts, stops; not the owner rows.
        assert_eq!(
            access(Role::Dispatcher, Cap::WorkspaceBrandHours),
            Access::Yes
        );
        assert_eq!(access(Role::Dispatcher, Cap::MasterData), Access::Yes);
        assert_eq!(access(Role::Dispatcher, Cap::OrdersWrite), Access::Yes);
        assert_eq!(access(Role::Dispatcher, Cap::ApproveTexts), Access::Yes);
        assert_eq!(access(Role::Dispatcher, Cap::WorkspaceSettings), Access::No);
        assert_eq!(access(Role::Dispatcher, Cap::OwnerOnly), Access::No);
        assert_eq!(access(Role::Dispatcher, Cap::OrderTypes), Access::No);
        assert_eq!(access(Role::Dispatcher, Cap::SenderPhone), Access::No);
        // Driver: read, approve and stop actions on own routes only; nothing else.
        assert_eq!(access(Role::Driver, Cap::OrdersRead), Access::OwnRoutes);
        assert_eq!(access(Role::Driver, Cap::StopActions), Access::OwnRoutes);
        assert_eq!(access(Role::Driver, Cap::ApproveTexts), Access::OwnRoutes);
        for cap in [
            Cap::OrdersWrite,
            Cap::MasterData,
            Cap::WorkspaceBrandHours,
            Cap::OwnerOnly,
            Cap::SenderPhone,
        ] {
            assert_eq!(access(Role::Driver, cap), Access::No);
        }
    }

    #[test]
    fn driver_acts_only_on_routes_they_drive() {
        let drivers = vec!["user_a".to_string()];
        assert!(may_on_route(
            Role::Driver,
            Cap::StopActions,
            "user_a",
            &drivers
        ));
        assert!(!may_on_route(
            Role::Driver,
            Cap::StopActions,
            "user_b",
            &drivers
        ));
        assert!(!may_on_route(
            Role::Driver,
            Cap::OrdersWrite,
            "user_a",
            &drivers
        ));
        assert!(may_on_route(
            Role::Dispatcher,
            Cap::StopActions,
            "user_b",
            &drivers
        ));
    }

    #[test]
    fn phones_log_as_last4_and_validate_as_e164() {
        assert_eq!(last4("+16125550100"), "0100");
        assert_eq!(last4("12"), "12");
        assert!(is_e164("+16125550100"));
        assert!(!is_e164("6125550100"));
        assert!(!is_e164("+0612555"));
        assert!(!is_e164("+1612555O100"));
    }
}
