//! MCP Events client (Allternit Events P6): Allternit subscribes to events
//! from the external MCP servers a user connected (Gmail, GitHub, Linear, …
//! any server whose `server/discover` / `initialize` advertises `events`), and
//! an event wakes the bot the user chose.
//!
//! ```text
//!  UI ─POST /api/v1/mcp/connectors/:id/events─▶ runtime (this module)
//!       1. mint whsec_ secret (32 random bytes)
//!       2. PUT  cloud /api/v1/runtime/mcp-event-subscriptions/<sub_…> (relay-signed)  → callbackUrl
//!       3. events/subscribe on the connector (mcp-client), delivery.url = callbackUrl
//!          └─ the server POSTs {"type":"verification"} to the cloud, which echoes it
//!  server ─signed event─▶ cloud /mcp/events/callback/<sub_…> (verify, dedupe, queue)
//!       ─relay (24 h retry, wakes the computer)─▶ runtime POST /api/v1/mcp/event-deliveries
//!       → bot_events `connector.event.received` + a Rails ticket for the bot
//!         (the same ticket an inbound webhook trigger makes)
//! ```
//!
//! * **Identity.** The subscription id is
//!   `mcp_protocol::events::subscription_id(owner, connector url, name, arguments)`:
//!   subscribing again with the same identity updates the row (and the bot it
//!   wakes) instead of adding one. One identity wakes one bot.
//! * **Lifecycle.** A background loop ([`run`]) refreshes active subscriptions
//!   before `refreshBefore` (new secret each time: cloud first, so both secrets
//!   verify during the switch), retries `needs_reauth` once the connector has a
//!   working credential again, unsubscribes + ends subscriptions whose connector
//!   was deleted or disabled or whose OAuth grant was revoked, and finishes
//!   cloud removals that failed.
//! * **States** (`status`): `pending` → `active`; `error` (with `error.reason`:
//!   `event_not_found` -32011, `too_many_subscriptions` -32013, `unsupported`
//!   -32014 / no `events` capability, a `-32015` callback reason such as
//!   `challenge_failed`, `invalid_arguments`, `connector_unreachable`,
//!   `cloud_unreachable`, `not_paired`, `terminated`); `needs_reauth` (-32012,
//!   a 401/403 from the connector, a failed token refresh, or a revoked grant).

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use axum::{
    extract::{Extension, Path, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::{delete, get, post},
    Json, Router,
};
use mcp_client::{McpClient, McpError, TransportError};
use mcp_protocol::events::{self as ev, codes};
use rusqlite::{params, OptionalExtension};
use serde::Deserialize;
use serde_json::{json, Value};
use tracing::{debug, info, warn};

use crate::auth::AuthUser;
use crate::mcp_apps::{self, Connector};
use crate::mcp_events_overview::ALLTERNIT_SOURCE;
use crate::relay_auth::{RelaySecret, RelayedAuth};
use crate::AppState;

/// Where the cloud relays verified events (cloud-api `channel_inbound::MCP_EVENTS_RUNTIME_PATH`).
pub const DELIVERY_PATH: &str = "/api/v1/mcp/event-deliveries";
/// Cloud registration endpoint prefix (cloud-api `mcp_event_callbacks::RUNTIME_PREFIX`).
pub const CLOUD_REGISTER_PREFIX: &str = "/api/v1/runtime/mcp-event-subscriptions";
/// Ledger type written for every event that arrives.
pub const LEDGER_TYPE: &str = "connector.event.received";
/// How long a connector's `events/list` is reused.
const LIST_CACHE: Duration = Duration::from_secs(60);
/// Refresh this long before `refreshBefore` (or at half the remaining time, whichever is sooner).
const REFRESH_MARGIN_SECS: i64 = 15 * 60;
const LOOP_EVERY: Duration = Duration::from_secs(60);
const MAX_EVENT_PAGES: usize = 10;
/// Largest `data` kept in the ledger / ticket (the cloud already capped the body at 256 KiB).
const MAX_DATA_BYTES: usize = 64 * 1024;

/// What the user sees when an event's data was over [`MAX_DATA_BYTES`] and dropped.
fn too_large_note(bytes: usize) -> String {
    format!("event too large ({} KB), data dropped", bytes.div_ceil(1024))
}

// ---------------------------------------------------------------- cloud seam

/// The cloud half: registers subscriptions with the public receiver.
#[async_trait]
pub trait CloudRegistry: Send + Sync {
    /// Register (or rotate) `key`; returns the callback URL to give the server.
    async fn register(&self, key: &str, secret: &str, connector_id: &str, event_name: &str) -> Result<String, String>;
    /// Stop the receiver accepting events for `key`.
    async fn remove(&self, key: &str) -> Result<(), String>;
}

/// Production registry: relay-signed HTTP to cloud-api.
pub struct HttpCloud {
    pub base: String,
    pub secret: Arc<dyn RelaySecret>,
}

impl HttpCloud {
    pub fn from_process() -> Self {
        Self { base: crate::phone_sync::cloud_base(), secret: crate::relay_auth::process_secret() }
    }

    async fn send(&self, method: reqwest::Method, path: &str, body: Vec<u8>) -> Result<(u16, Value), String> {
        let (Some(token), Some(owner), Some(runtime_id)) = (self.secret.device_token(), self.secret.paired_owner(), self.secret.runtime_id()) else {
            return Err("not_paired".into());
        };
        let mut req = crate::net_client::client()
            .request(method.clone(), format!("{}{path}", self.base))
            .timeout(Duration::from_secs(20))
            .header("content-type", "application/json");
        for (k, v) in crate::relay_auth::signed_headers(&token, &owner, method.as_str(), path, &body) {
            req = req.header(k, v);
        }
        req = req.header(crate::relay_auth::RUNTIME_ID_HEADER, runtime_id);
        let res = req.body(body).send().await.map_err(|e| format!("cloud_unreachable: {e}"))?;
        let status = res.status().as_u16();
        let value = res.json::<Value>().await.unwrap_or(Value::Null);
        Ok((status, value))
    }
}

#[async_trait]
impl CloudRegistry for HttpCloud {
    async fn register(&self, key: &str, secret: &str, connector_id: &str, event_name: &str) -> Result<String, String> {
        let body = serde_json::to_vec(&json!({ "secret": secret, "connectorId": connector_id, "eventName": event_name })).unwrap_or_default();
        let (status, v) = self.send(reqwest::Method::PUT, &format!("{CLOUD_REGISTER_PREFIX}/{key}"), body).await?;
        match (status, v.get("callbackUrl").and_then(Value::as_str)) {
            (200..=299, Some(url)) => Ok(url.to_string()),
            _ => Err(format!("cloud_refused: {status} {}", v.get("error").and_then(Value::as_str).unwrap_or_default())),
        }
    }

    async fn remove(&self, key: &str) -> Result<(), String> {
        let (status, _) = self.send(reqwest::Method::DELETE, &format!("{CLOUD_REGISTER_PREFIX}/{key}"), Vec::new()).await?;
        if (200..300).contains(&status) || status == 404 { Ok(()) } else { Err(format!("cloud_refused: {status}")) }
    }
}

fn process_cloud() -> Arc<dyn CloudRegistry> {
    static CLOUD: OnceLock<Arc<dyn CloudRegistry>> = OnceLock::new();
    CLOUD.get_or_init(|| Arc::new(HttpCloud::from_process())).clone()
}

/// Everything a subscription operation needs besides the app state.
#[derive(Clone)]
pub struct Ctx {
    pub cloud: Arc<dyn CloudRegistry>,
    /// Let connectors resolve to private addresses (local development / tests).
    pub allow_private: bool,
}

impl Ctx {
    pub fn production() -> Self {
        Self { cloud: process_cloud(), allow_private: mcp_apps::allow_private_hosts() }
    }
}

// ---------------------------------------------------------------- routers

/// `/connectors/:id/events…`, merged into `mcp_routes::mcp_router` (so it is
/// served as `/api/v1/mcp/connectors/:id/events`, next to the connector routes).
pub fn connector_events_router() -> Router<Arc<AppState>> {
    connector_events_router_with(Ctx::production())
}

pub fn connector_events_router_with(ctx: Ctx) -> Router<Arc<AppState>> {
    Router::new()
        .merge(crate::mcp_event_automations::router())
        .merge(crate::mcp_event_templates::router())
        .merge(crate::mcp_events_overview::router())
        .route("/connectors/:id/events", get(list_h).post(subscribe_h))
        .route("/connectors/:id/events/subscriptions/:sid", delete(unsubscribe_h))
        .route("/skills", get(skills_h))
        .route("/skills/prefs", axum::routing::put(skill_prefs_h))
        .route("/watches", get(watches_list_h).post(watch_start_h))
        .route("/watches/:id", delete(watch_stop_h))
        .route("/watches/:id/lines", get(watch_lines_h))
        .route("/watches/:id/resume", post(watch_resume_h))
        .route("/wake-limits", get(wake_limits_get_h).put(wake_limits_put_h))
        .route("/watches/:id/wake-limit", axum::routing::put(watch_wake_limit_h))
        .route("/connectors/:id/feedback", post(crate::mcp_feedback::feedback_h))
        .layer(Extension(ctx))
}

/// Relayed deliveries from the cloud receiver (public surface; RelayedAuth verifies).
pub fn delivery_router(secret: Arc<dyn RelaySecret>) -> Router<Arc<AppState>> {
    Router::new().route(DELIVERY_PATH, post(delivery_h)).layer(crate::relay_auth::secret_layer(secret))
}

// ---------------------------------------------------------------- rows

#[derive(Debug, Clone)]
pub struct SubRow {
    pub id: String,
    pub user_id: String,
    pub connector_id: String,
    pub name: String,
    pub arguments: Value,
    pub bot_id: String,
    pub execution_mode: String,
    pub secret: String,
    pub callback_url: Option<String>,
    pub status: String,
    pub error_code: Option<i64>,
    pub error_reason: Option<String>,
    pub error_message: Option<String>,
    pub had_auth: bool,
    pub refresh_before: Option<String>,
    pub last_event_at: Option<String>,
    pub last_event_id: Option<String>,
    pub event_count: i64,
    pub created_at: String,
    pub updated_at: String,
    pub replay_truncated: bool,
}

const COLS: &str = "id, user_id, connector_id, name, arguments, bot_id, execution_mode, secret, callback_url, status, error_code, error_reason, error_message, had_auth, refresh_before, last_event_at, last_event_id, event_count, created_at, updated_at, replay_truncated";

fn read_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<SubRow> {
    Ok(SubRow {
        id: r.get(0)?,
        user_id: r.get(1)?,
        connector_id: r.get(2)?,
        name: r.get(3)?,
        arguments: serde_json::from_str(&r.get::<_, String>(4)?).unwrap_or_else(|_| json!({})),
        bot_id: r.get(5)?,
        execution_mode: r.get(6)?,
        secret: crate::token_crypto::open(&r.get::<_, String>(7)?),
        callback_url: r.get(8)?,
        status: r.get(9)?,
        error_code: r.get(10)?,
        error_reason: r.get(11)?,
        error_message: r.get(12)?,
        had_auth: r.get::<_, i64>(13)? != 0,
        refresh_before: r.get(14)?,
        last_event_at: r.get(15)?,
        last_event_id: r.get(16)?,
        event_count: r.get(17)?,
        created_at: r.get(18)?,
        updated_at: r.get(19)?,
        replay_truncated: r.get::<_,i64>(20)? != 0,
    })
}

impl SubRow {
    /// The shape the UI reads (documented in the PR / docs dev reference).
    pub fn view(&self) -> Value {
        let error = (self.status == "error" || self.status == "needs_reauth").then(|| {
            json!({ "code": self.error_code, "reason": self.error_reason, "message": self.error_message })
        });
        json!({
            "id": self.id,
            "connectorId": self.connector_id,
            "name": self.name,
            "arguments": self.arguments,
            "botId": self.bot_id,
            "executionMode": self.execution_mode,
            "status": self.status,
            "error": error,
            "refreshBefore": self.refresh_before,
            "lastEventAt": self.last_event_at,
            "lastEventId": self.last_event_id,
            "eventCount": self.event_count,
            "replayTruncated": self.replay_truncated,
            "createdAt": self.created_at,
            "updatedAt": self.updated_at,
        })
    }
}

async fn blocking<T: Send + 'static>(
    state: &Arc<AppState>,
    f: impl FnOnce(&rusqlite::Connection) -> rusqlite::Result<T> + Send + 'static,
) -> Result<T, String> {
    let db = state.db.clone();
    tokio::task::spawn_blocking(move || db.connect().and_then(|c| f(&c)))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())
}

pub async fn get_row(state: &Arc<AppState>, id: &str) -> Result<Option<SubRow>, String> {
    let id = id.to_string();
    blocking(state, move |c| c.query_row(&format!("SELECT {COLS} FROM mcp_event_subscriptions WHERE id = ?1"), params![id], read_row).optional()).await
}

/// A bot's live (not ended) connector-event subscriptions. `list_h` is per
/// connector and does not filter by bot; this is the per-bot read used by
/// `GET /bots/:bot_id/triggers` (bot_triggers_routes).
pub async fn subscriptions_for_bot(state: &Arc<AppState>, user_id: &str, bot_id: &str) -> Result<Vec<SubRow>, String> {
    rows_where(state, "user_id = ?1 AND bot_id = ?2 AND status <> 'ended'", vec![user_id.to_string(), bot_id.to_string()]).await
}

async fn rows_where(state: &Arc<AppState>, clause: &'static str, args: Vec<String>) -> Result<Vec<SubRow>, String> {
    blocking(state, move |c| {
        let mut stmt = c.prepare(&format!("SELECT {COLS} FROM mcp_event_subscriptions WHERE {clause} ORDER BY created_at, id"))?;
        let rows = stmt.query_map(rusqlite::params_from_iter(args.iter()), read_row)?.collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    })
    .await
}

/// Set the status (and error, cleared for `active`/`pending`).
async fn set_status(state: &Arc<AppState>, id: &str, status: &str, code: Option<i64>, reason: Option<&str>, message: Option<&str>) {
    let (id, status, reason, message) = (id.to_string(), status.to_string(), reason.map(String::from), message.map(|m| m.chars().take(500).collect::<String>()));
    let (sub_id, needs_reauth) = (id.clone(), status == "needs_reauth");
    let _ = blocking(state, move |c| {
        c.execute(
            "UPDATE mcp_event_subscriptions SET status = ?2, error_code = ?3, error_reason = ?4, error_message = ?5, updated_at = ?6 WHERE id = ?1",
            params![id, status, code, reason, message, now()],
        )
    })
    .await;
    if needs_reauth {
        crate::mcp_event_push::reauth_subscription(state, &sub_id).await;
    }
}

fn now() -> String {
    chrono::Utc::now().to_rfc3339()
}

/// A fresh `whsec_` secret: 32 random bytes.
pub fn new_secret() -> String {
    use base64::Engine;
    use rand::RngCore;
    let mut key = [0u8; 32];
    rand::rngs::OsRng.fill_bytes(&mut key);
    format!("{}{}", mcp_protocol::webhooks::SECRET_PREFIX, base64::engine::general_purpose::STANDARD.encode(key))
}

// ---------------------------------------------------------------- errors

/// A failure with the state it leaves the subscription in.
#[derive(Debug, Clone, PartialEq)]
pub struct Failure {
    pub status: &'static str,
    pub code: Option<i64>,
    pub reason: String,
    pub message: String,
}

impl Failure {
    fn error(reason: &str, message: impl Into<String>) -> Self {
        Self { status: "error", code: None, reason: reason.into(), message: message.into() }
    }
    fn reauth(code: Option<i64>, message: impl Into<String>) -> Self {
        Self { status: "needs_reauth", code, reason: "needs_reauth".into(), message: message.into() }
    }
}

/// Map an `events/*` error from the connector onto a subscription state.
pub fn classify_error(err: &McpError) -> Failure {
    match err {
        McpError::JsonRpc { code, message, data } => {
            let code = i64::from(*code);
            match code {
                codes::NOT_FOUND => Failure { status: "error", code: Some(code), reason: "event_not_found".into(), message: message.clone() },
                codes::FORBIDDEN => Failure::reauth(Some(code), message.clone()),
                codes::RESOURCE_EXHAUSTED => Failure { status: "error", code: Some(code), reason: "too_many_subscriptions".into(), message: message.clone() },
                codes::UNSUPPORTED => Failure { status: "error", code: Some(code), reason: "unsupported".into(), message: message.clone() },
                codes::CALLBACK_ENDPOINT_ERROR => Failure {
                    status: "error",
                    code: Some(code),
                    reason: data.as_ref().and_then(|d| d.get("reason")).and_then(Value::as_str).unwrap_or("callback_endpoint_error").to_string(),
                    message: message.clone(),
                },
                -32602 => Failure { status: "error", code: Some(code), reason: "invalid_arguments".into(), message: message.clone() },
                -32601 => Failure { status: "error", code: Some(code), reason: "unsupported".into(), message: message.clone() },
                _ => Failure { status: "error", code: Some(code), reason: "connector_error".into(), message: message.clone() },
            }
        }
        McpError::Transport(TransportError::Http { status: 403, message }) if mcp_apps::approval_url_in(message).is_some() => {
            approval_failure(mcp_apps::approval_url_in(message).unwrap_or_default())
        }
        McpError::Transport(TransportError::Http { status: 401 | 403, .. }) | McpError::OAuth(_) => {
            Failure::reauth(None, "the connector rejected its credentials; reconnect it")
        }
        McpError::Timeout(_) => Failure::error("connector_timeout", "the connector did not respond in time"),
        other => Failure::error("connector_unreachable", other.to_string()),
    }
}

/// The connector signed in, but its owner must still approve this app; `message` is the approve link.
fn approval_failure(url: String) -> Failure {
    Failure { status: "error", code: None, reason: "approval_required".into(), message: url }
}

fn apps_failure(e: mcp_apps::AppsError) -> Failure {
    if e.code == "connector_approval_required" {
        return approval_failure(e.message);
    }
    if e.code == "connector_unauthorized" {
        Failure::reauth(None, e.message)
    } else {
        Failure::error(e.code, e.message)
    }
}

// ---------------------------------------------------------------- connector session

pub(crate) async fn session(state: &Arc<AppState>, ctx: &Ctx, user: &str, connector_id: &str) -> Result<(Connector, McpClient), Failure> {
    let connector = mcp_apps::load_connector(state, user, connector_id, ctx.allow_private)
        .await
        .map_err(apps_failure)?
        .ok_or_else(|| Failure::error("connector_not_found", "connector not found"))?;
    if connector.auth_failed() {
        return Err(Failure::reauth(None, "the connector's sign-in expired; reconnect it"));
    }
    let client = mcp_apps::open_session(&connector, ctx.allow_private).await.map_err(apps_failure)?;
    Ok((connector, client))
}

type ListCache = Mutex<HashMap<(String, String, String), (Instant, Result<(bool, Vec<Value>), Failure>)>>;

fn list_cache() -> &'static ListCache {
    static CACHE: OnceLock<ListCache> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// `(supported, events)` from the connector, live, reused for [`LIST_CACHE`].
pub async fn connector_events(state: &Arc<AppState>, ctx: &Ctx, user: &str, connector_id: &str) -> Result<(bool, Vec<Value>), Failure> {
    // C13: Allternit's own events, from the owner ledger (no MCP server).
    if connector_id == ALLTERNIT_SOURCE {
        return Ok((true, crate::mcp_events_overview::allternit_event_defs()));
    }
    let key = (state.db.path().to_string_lossy().into_owned(), user.to_string(), connector_id.to_string());
    if let Some((at, hit)) = list_cache().lock().ok().and_then(|c| c.get(&key).cloned()) {
        if at.elapsed() < LIST_CACHE {
            return hit;
        }
    }
    let result = async {
        let (_connector, client) = session(state, ctx, user, connector_id).await?;
        let out = if client.supports_events() {
            client.list_events(MAX_EVENT_PAGES).await.map(|e| (true, e)).map_err(|e| classify_error(&e))
        } else {
            Ok((false, Vec::new()))
        };
        mcp_apps::close_session(client).await;
        out
    }
    .await;
    // Don't cache a missing connector (it may be created a moment later).
    if !matches!(&result, Err(f) if f.reason == "connector_not_found") {
        if let Ok(mut c) = list_cache().lock() {
            c.insert(key, (Instant::now(), result.clone()));
        }
    }
    result
}

fn forget_list(state: &AppState, user: &str, connector_id: &str) {
    if let Ok(mut c) = list_cache().lock() {
        c.remove(&(state.db.path().to_string_lossy().into_owned(), user.to_string(), connector_id.to_string()));
    }
}

// ---------------------------------------------------------------- subscribe / refresh / unsubscribe

/// What a subscribe request asks for.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SubscribeRequest {
    pub name: String,
    #[serde(default = "empty_object")]
    pub arguments: Value,
    pub bot_id: String,
    /// A webhook-trigger execution mode: `REQUIRE_APPROVAL` (default), `PLAN_ONLY`,
    /// `ACCEPT_EDITS` or `BYPASS_PERMISSIONS`.
    #[serde(default)]
    pub execution_mode: Option<String>,
    #[serde(default)]
    pub automation: Option<crate::mcp_event_automations::Rule>,
}

fn empty_object() -> Value {
    json!({})
}

/// Errors a subscribe request is refused with before anything is stored.
#[derive(Debug, PartialEq)]
pub enum Refused {
    BadRequest(String),
    NotFound(&'static str),
}

/// Create or update the subscription for `(user, connector, name, arguments)` and
/// call `events/subscribe`. The row is returned whatever the outcome: its
/// `status`/`error` say whether the server took it.
pub async fn subscribe(
    state: &Arc<AppState>,
    ctx: &Ctx,
    user: &str,
    connector_id: &str,
    req: SubscribeRequest,
) -> Result<SubRow, Refused> {
    if let Some(rule) = &req.automation {
        rule.validate().map_err(Refused::BadRequest)?;
        crate::mcp_event_automations::target_supported(state,user,&rule.bot_id).map_err(Refused::BadRequest)?;
        if !crate::bot_event_routes::verify_bot_ownership(state, user, &rule.bot_id).await {
            return Err(Refused::NotFound("bot_not_found"));
        }
    }
    let name = req.name.trim().to_string();
    if name.is_empty() || name.len() > 200 {
        return Err(Refused::BadRequest("name is required".into()));
    }
    if !req.arguments.is_object() {
        return Err(Refused::BadRequest("arguments must be an object".into()));
    }
    let mode = req
        .execution_mode
        .clone()
        .unwrap_or_else(|| "REQUIRE_APPROVAL".into());
    // The webhook-trigger execution modes (webhook_trigger_routes::validate_trigger_body).
    if !matches!(
        mode.as_str(),
        "PLAN_ONLY" | "REQUIRE_APPROVAL" | "ACCEPT_EDITS" | "BYPASS_PERMISSIONS"
    ) {
        return Err(Refused::BadRequest(
            "executionMode must be PLAN_ONLY, REQUIRE_APPROVAL, ACCEPT_EDITS or BYPASS_PERMISSIONS"
                .into(),
        ));
    }
    if !crate::bot_event_routes::verify_bot_ownership(state, user, &req.bot_id).await {
        return Err(Refused::NotFound("bot_not_found"));
    }
    if connector_id == ALLTERNIT_SOURCE {
        return subscribe_allternit(state, user, &name, req, mode).await;
    }
    let connector = mcp_apps::load_connector(state, user, connector_id, ctx.allow_private)
        .await
        .ok()
        .flatten()
        .ok_or(Refused::NotFound("connector_not_found"))?;
    let (_, definitions) = connector_events(state, ctx, user, connector_id).await.map_err(|e| Refused::BadRequest(e.message))?;
    let definition = definitions.iter().find(|d| d["name"] == name);
    if req.automation.is_some() && definition.is_none() {return Err(Refused::NotFound("event_not_found"));}
    // Preserve ticket-only subscriptions' visible transport error states.
    if let Some(schema) = definition.and_then(|d|d.get("inputSchema")) { crate::mcp_event_automations::validate_event_schema(schema, &req.arguments).map_err(Refused::BadRequest)?; }
    let payload_schema = definition.and_then(|d|d.get("payloadSchema")).cloned();
    if let Some(schema)=&payload_schema {crate::mcp_event_automations::check_event_schema(schema).map_err(Refused::BadRequest)?;}
    let id = ev::subscription_id(user, &connector.url, &name, &req.arguments);
    let existing = get_row(state, &id).await.ok().flatten();
    // Re-subscribing keeps a live secret (idempotent); anything else starts fresh.
    let secret = existing
        .as_ref()
        .filter(|r| r.status == "active")
        .map(|r| r.secret.clone())
        .unwrap_or_else(new_secret);
    {
        let (id, user, cid, name, args, bot, mode, sealed, had_auth) = (
            id.clone(),
            user.to_string(),
            connector_id.to_string(),
            name.clone(),
            ev::canonical_json(&req.arguments),
            req.bot_id.clone(),
            mode.clone(),
            crate::token_crypto::seal(&secret),
            connector.has_token(),
        );
        let automation=req.automation.clone();
        blocking(state, move |c| {
            let tx=c.unchecked_transaction()?;
            tx.execute(
                "INSERT INTO mcp_event_subscriptions (id, user_id, connector_id, name, arguments, bot_id, execution_mode, secret, status, had_auth, created_at, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, 'pending', ?9, ?10, ?10)
                 ON CONFLICT(id) DO UPDATE SET bot_id = excluded.bot_id, execution_mode = excluded.execution_mode,
                    secret = excluded.secret, had_auth = excluded.had_auth, updated_at = excluded.updated_at,
                    status = CASE WHEN mcp_event_subscriptions.status = 'active' THEN 'active' ELSE 'pending' END",
                params![id, user, cid, name, args, bot, mode, sealed, had_auth as i64, now()],
            )?;
            tx.execute("UPDATE mcp_event_subscriptions SET payload_schema=?2 WHERE id=?1",params![id,payload_schema.map(|s|s.to_string())])?;
            if let Some(rule)=&automation {crate::mcp_event_automations::store_rule(&tx,&user,&id,&format!("{id}:default"),rule)?;}
            tx.commit()?;
            Ok(())
        })
        .await
        .map_err(Refused::BadRequest)?;
    }
    activate(state, ctx, &id, &secret).await;
    forget_list(state, user, connector_id);
    get_row(state, &id)
        .await
        .ok()
        .flatten()
        .ok_or(Refused::NotFound("subscription_not_found"))
}

/// A subscription on the Allternit source (C13): stored `active` at once, no
/// cloud receiver and no `events/subscribe` (the owner ledger is local);
/// [`crate::mcp_events_overview::pump`] feeds it through [`ingest`].
async fn subscribe_allternit(state: &Arc<AppState>, user: &str, name: &str, req: SubscribeRequest, mode: String) -> Result<SubRow, Refused> {
    if !crate::mcp_events_overview::is_allternit_event(name) {
        return Err(Refused::NotFound("event_not_found"));
    }
    let id = ev::subscription_id(user, "allternit://events", name, &req.arguments);
    let (sid, user_s, name_s, args, bot, sealed, automation) = (id.clone(), user.to_string(), name.to_string(), ev::canonical_json(&req.arguments), req.bot_id.clone(), crate::token_crypto::seal(&new_secret()), req.automation.clone());
    blocking(state, move |c| {
        let tx = c.unchecked_transaction()?;
        tx.execute(
            "INSERT INTO mcp_event_subscriptions (id, user_id, connector_id, name, arguments, bot_id, execution_mode, secret, status, had_auth, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, 'active', 0, ?9, ?9)
             ON CONFLICT(id) DO UPDATE SET bot_id = excluded.bot_id, execution_mode = excluded.execution_mode, status = 'active',
                error_code = NULL, error_reason = NULL, error_message = NULL, updated_at = excluded.updated_at",
            params![sid, user_s, ALLTERNIT_SOURCE, name_s, args, bot, mode, sealed, now()],
        )?;
        if let Some(rule) = &automation {
            crate::mcp_event_automations::store_rule(&tx, &user_s, &sid, &format!("{sid}:default"), rule)?;
        }
        tx.commit()?;
        Ok(())
    })
    .await
    .map_err(Refused::BadRequest)?;
    get_row(state, &id).await.ok().flatten().ok_or(Refused::NotFound("subscription_not_found"))
}

/// Register `secret` with the cloud, then `events/subscribe` with it. Leaves
/// the row `active` (with `refreshBefore`) or in the failure's state.
async fn activate(state: &Arc<AppState>, ctx: &Ctx, id: &str, secret: &str) -> bool {
    let Ok(Some(row)) = get_row(state, id).await else {
        return false;
    };
    match try_activate(state, ctx, &row, secret).await {
        Ok(()) => true,
        Err(f) => {
            warn!(subscription = %id, reason = %f.reason, "mcp events: subscribe failed");
            if f.status == "needs_reauth" {
                // The server won't deliver; stop the receiver too.
                let _ = ctx.cloud.remove(id).await;
            }
            set_status(
                state,
                id,
                f.status,
                f.code,
                Some(&f.reason),
                Some(&f.message),
            )
            .await;
            false
        }
    }
}

async fn try_activate(
    state: &Arc<AppState>,
    ctx: &Ctx,
    row: &SubRow,
    secret: &str,
) -> Result<(), Failure> {
    let (connector, client) = session(state, ctx, &row.user_id, &row.connector_id).await?;
    let result = async {
        if !client.supports_events() {
            return Err(Failure::error(
                "unsupported",
                "this app does not offer events",
            ));
        }
        let callback = ctx
            .cloud
            .register(&row.id, secret, &row.connector_id, &row.name)
            .await
            .map_err(|e| {
                let reason = if e.starts_with("not_paired") {
                    "not_paired"
                } else {
                    "cloud_unreachable"
                };
                Failure::error(reason, e)
            })?;
        let cursor: Option<String> = blocking(state, {
            let id = row.id.clone();
            move |c| {
                c.query_row(
                    "SELECT cursor FROM mcp_event_subscriptions WHERE id=?1",
                    params![id],
                    |r| r.get(0),
                )
            }
        })
        .await
        .unwrap_or(None);
        let result = client
            .subscribe_event_with_cursor(
                &row.name,
                &row.arguments,
                &callback,
                secret,
                None,
                cursor.as_deref(),
            )
            .await
            .map_err(|e| classify_error(&e))?;
        Ok((callback, result))
    }
    .await;
    mcp_apps::close_session(client).await;
    let (callback, result) = result?;
    let refresh_before = result
        .get("refreshBefore")
        .and_then(Value::as_str)
        .map(String::from);
    let truncated = result.get("truncated").and_then(Value::as_bool).unwrap_or(false);
    let cursor = result
        .get("cursor")
        .and_then(Value::as_str)
        .map(String::from);
    let (id, sealed, had_auth) = (
        row.id.clone(),
        crate::token_crypto::seal(secret),
        connector.has_token(),
    );
    blocking(state, move |c| {
        c.execute(
            "UPDATE mcp_event_subscriptions SET status = 'active', error_code = NULL, error_reason = NULL, error_message = NULL,
                secret = ?2, callback_url = ?3, refresh_before = ?4, cursor = COALESCE(?5, cursor), had_auth = ?6, updated_at = ?7, replay_truncated=?8
              WHERE id = ?1",
            params![id, sealed, callback, refresh_before, cursor, had_auth as i64, now(),truncated as i64],
        )
    })
    .await
    .map_err(|e| Failure::error("internal", e))?;
    info!(subscription = %row.id, event = %row.name, "mcp events: subscribed");
    Ok(())
}

/// Renew `row` with a rotated secret (cloud first, so the old secret keeps verifying meanwhile).
pub async fn refresh(state: &Arc<AppState>, ctx: &Ctx, row: &SubRow) -> bool {
    activate(state, ctx, &row.id, &new_secret()).await
}

/// `events/unsubscribe` on the connector (best effort: it may be gone or
/// unauthorized), then remove at the cloud and delete the row. A failed cloud
/// removal leaves the row `ended` for [`run`] to finish.
pub async fn unsubscribe(state: &Arc<AppState>, ctx: &Ctx, row: &SubRow) {
    if row.connector_id == ALLTERNIT_SOURCE {
        // Nothing registered anywhere: the row is all there is.
        let id = row.id.clone();
        let _ = blocking(state, move |c| c.execute("DELETE FROM mcp_event_subscriptions WHERE id = ?1", params![id])).await;
        forget_list(state, &row.user_id, &row.connector_id);
        return;
    }
    if let Some(url) = row.callback_url.as_deref() {
        match session(state, ctx, &row.user_id, &row.connector_id).await {
            Ok((_c, client)) => {
                if let Err(e) = client
                    .unsubscribe_event(&row.name, &row.arguments, url)
                    .await
                {
                    debug!(subscription = %row.id, "mcp events: unsubscribe refused: {e}");
                }
                mcp_apps::close_session(client).await;
            }
            Err(f) => {
                debug!(subscription = %row.id, reason = %f.reason, "mcp events: unsubscribe skipped")
            }
        }
    }
    end_at_cloud(state, ctx, row).await;
}

async fn end_at_cloud(state: &Arc<AppState>, ctx: &Ctx, row: &SubRow) {
    let id = row.id.clone();
    match ctx.cloud.remove(&row.id).await {
        Ok(()) => {
            let _ = blocking(state, move |c| {
                c.execute(
                    "DELETE FROM mcp_event_subscriptions WHERE id = ?1",
                    params![id],
                )
            })
            .await;
        }
        Err(e) => {
            warn!(subscription = %row.id, "mcp events: cloud removal pending: {e}");
            set_status(
                state,
                &row.id,
                "ended",
                None,
                Some("cloud_unreachable"),
                Some(&e),
            )
            .await;
        }
    }
    forget_list(state, &row.user_id, &row.connector_id);
}

/// End every subscription `user` has on `connector_id` (unsubscribe at the app, remove at the cloud, delete the
/// row), before the connector itself is deleted: afterwards there is nothing left to unsubscribe with.
pub async fn end_connector_subscriptions(
    state: &Arc<AppState>,
    ctx: &Ctx,
    user: &str,
    connector_id: &str,
) -> usize {
    let rows = rows_where(
        state,
        "user_id = ?1 AND connector_id = ?2",
        vec![user.to_string(), connector_id.to_string()],
    )
    .await
    .unwrap_or_default();
    for row in &rows {
        if row.status == "ended" {
            end_at_cloud(state, ctx, row).await;
        } else {
            unsubscribe(state, ctx, row).await;
        }
    }
    // Rows whose cloud removal failed stay `ended` for the lifecycle loop; it finishes them without the connector.
    forget_list(state, user, connector_id);
    rows.len()
}

/// When an active subscription is due for renewal.
pub fn due_for_refresh(
    refresh_before: Option<&str>,
    now: chrono::DateTime<chrono::Utc>,
    updated_at: Option<&str>,
) -> bool {
    let Some(rb) = refresh_before.and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok()) else {
        return false;
    };
    let rb = rb.with_timezone(&chrono::Utc);
    let since = updated_at
        .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
        .map(|t| t.with_timezone(&chrono::Utc));
    // Half the granted window, capped at the margin: a 2-minute TTL refreshes after 1 minute.
    let margin = since
        .map(|s| ((rb - s).num_seconds() / 2).clamp(0, REFRESH_MARGIN_SECS))
        .unwrap_or(REFRESH_MARGIN_SECS);
    now + chrono::Duration::seconds(margin) >= rb
}

/// Failure reasons [`tick`] retries by itself.
pub fn is_transient(reason: &str) -> bool {
    // `approval_required` heals once the owner approves the app on their account.
    matches!(
        reason,
        "connector_unreachable"
            | "connector_timeout"
            | "cloud_unreachable"
            | "not_paired"
            | "timeout"
            | "connection_refused"
            | "http_5xx"
            | "approval_required"
    )
}

/// One pass of the lifecycle loop. Returns how many rows it acted on.
pub async fn tick(state: &Arc<AppState>, ctx: &Ctx) -> usize {
    let Ok(rows) = rows_where(
        state,
        "status IN ('active', 'needs_reauth', 'ended', 'error')",
        vec![],
    )
    .await
    else {
        return 0;
    };
    let mut acted = 0;
    for row in rows {
        // The Allternit source has no connector, receiver or refresh.
        if row.connector_id == ALLTERNIT_SOURCE {
            continue;
        }
        if row.status == "ended" {
            end_at_cloud(state, ctx, &row).await;
            acted += 1;
            continue;
        }
        let connector =
            mcp_apps::load_connector(state, &row.user_id, &row.connector_id, ctx.allow_private)
                .await
                .ok()
                .flatten();
        let Some(connector) = connector else {
            // Connector deleted or disabled: nothing to unsubscribe with; stop the receiver and forget it.
            info!(subscription = %row.id, "mcp events: connector gone, ending subscription");
            end_at_cloud(state, ctx, &row).await;
            acted += 1;
            continue;
        };
        let revoked = row.had_auth && !connector.has_token();
        if row.status == "active" && (revoked || connector.auth_failed()) {
            // The OAuth grant was revoked (or can't be renewed): unsubscribe while we still can, stop the receiver.
            info!(subscription = %row.id, "mcp events: connector credentials lost, unsubscribing");
            if let Some(url) = row.callback_url.as_deref() {
                if let Ok(client) = mcp_apps::open_session(&connector, ctx.allow_private).await {
                    let _ = client
                        .unsubscribe_event(&row.name, &row.arguments, url)
                        .await;
                    mcp_apps::close_session(client).await;
                }
            }
            let _ = ctx.cloud.remove(&row.id).await;
            set_status(
                state,
                &row.id,
                "needs_reauth",
                None,
                Some("needs_reauth"),
                Some("reconnect the app to resume its events"),
            )
            .await;
            acted += 1;
            continue;
        }
        if row.status == "error" {
            // Only failures that can heal on their own are retried; the rest wait for the user.
            if row.error_reason.as_deref().is_some_and(is_transient) {
                activate(state, ctx, &row.id, &new_secret()).await;
                acted += 1;
            }
            continue;
        }
        if row.status == "needs_reauth" {
            if connector.has_token() && !connector.auth_failed() {
                // Signed in again: resume with a fresh secret.
                activate(state, ctx, &row.id, &new_secret()).await;
                acted += 1;
            }
            continue;
        }
        if due_for_refresh(
            row.refresh_before.as_deref(),
            chrono::Utc::now(),
            Some(&row.updated_at),
        ) {
            refresh(state, ctx, &row).await;
            acted += 1;
        }
    }
    acted
}

/// Background lifecycle loop (refresh, re-auth resume, connector removal / revoke).
pub async fn run(state: Arc<AppState>) {
    let ctx = Ctx::production();
    if let Err(e)=crate::mcp_event_automations::recover(&state){warn!(error=%e,"event automation recovery failed");}
    resume_on_start(&state, &ctx).await;
    let lifecycle=async {loop {
        tokio::time::sleep(LOOP_EVERY).await;
        let n=tick(&state,&ctx).await;
        if n>0 {debug!(acted=n,"mcp events lifecycle pass");}
    }};
    let work=async {loop {
        if let Err(e)=crate::mcp_event_automations::dispatch(&state,&crate::mcp_event_automations::BotExecutor).await {warn!(error=%e,"event automation dispatch failed");}
        tokio::time::sleep(Duration::from_secs(5)).await;
    }};
    // C5: due batches become turns (no fixed tick; it waits for the next due batch).
    let wakes = {
        let st = state.clone();
        let runner: crate::mcp_wake::Runner = Arc::new(move |f: Flushed| {
            let st = st.clone();
            Box::pin(async move { run_flushed(&st, f).await })
        });
        crate::mcp_wake::drive(state.db.clone(), runner)
    };
    // A slow bot turn must not prevent subscription renewal or access revocation.
    tokio::select! {_=lifecycle=>{},_=work=>{},_=wakes=>{},_=crate::mcp_event_push::run_digests(state.clone())=>{},_=crate::mcp_events_overview::pump(state.clone())=>{}}
}

// ---------------------------------------------------------------- ingest

/// What one relayed delivery did.
#[derive(Debug, PartialEq)]
pub enum Ingested {
    /// Ledger entry written and the bot's ticket created.
    Triggered {
        /// The Rails ticket for the subscription's bot; `None` for an own
        /// event (loop guard: no ticket is made for work the runtime caused).
        ticket_id: Option<String>,
        ledger_id: String,
        /// The runtime caused this event itself (loop guard, C5): marked
        /// `data.own` and woke nothing.
        own: bool,
        /// What triage decided for the subscription's automation rules
        /// (`None`: no rule to run, so no triage call was made).
        triage: Option<Triage>,
    },
    Duplicate,
    /// A `terminated` envelope: the subscription's state was updated.
    Terminated,
    /// No such subscription for this owner (cloud should stop retrying).
    Unknown,
    Invalid(&'static str),
}

/// Handle one delivery the cloud verified and relayed for `owner`.
pub async fn ingest(state: &Arc<AppState>, owner: &str, body: &Value) -> Result<Ingested, String> {
    let Some(key) = body.get("subscriptionKey").and_then(Value::as_str) else {
        return Ok(Ingested::Invalid("subscriptionKey required"));
    };
    let Some(event) = body.get("event").filter(|e| e.is_object()) else {
        return Ok(Ingested::Invalid("event required"));
    };
    let Some(row) = get_row(state, key).await?.filter(|r| r.user_id == owner) else {
        return Ok(Ingested::Unknown);
    };

    if event.get("type").and_then(Value::as_str) == Some("terminated") {
        let code = event.pointer("/error/code").and_then(Value::as_i64);
        let reason = event
            .pointer("/error/data/reason")
            .and_then(Value::as_str)
            .unwrap_or("terminated");
        let message = event
            .pointer("/error/message")
            .and_then(Value::as_str)
            .unwrap_or("the app ended this subscription");
        let status = if code == Some(codes::FORBIDDEN) {
            "needs_reauth"
        } else {
            "error"
        };
        set_status(state, &row.id, status, code, Some(reason), Some(message)).await;
        forget_list(state, &row.user_id, &row.connector_id);
        return Ok(Ingested::Terminated);
    }

    if row.status != "active" {
        return Ok(Ingested::Unknown);
    }
    if event.get("name").and_then(Value::as_str) != Some(row.name.as_str()) {
        return Ok(Ingested::Invalid("event name does not match subscription"));
    }
    if body
        .get("webhookId")
        .and_then(Value::as_str)
        .zip(event.get("eventId").and_then(Value::as_str))
        .is_some_and(|(a, b)| a != b)
    {
        return Ok(Ingested::Invalid("eventId must match webhookId"));
    }
    let name = event
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or(&row.name)
        .to_string();
    let event_id = event
        .get("eventId")
        .and_then(Value::as_str)
        .or_else(|| body.get("webhookId").and_then(Value::as_str))
        .unwrap_or_default()
        .chars()
        .take(200)
        .collect::<String>();
    if event_id.is_empty() {
        return Ok(Ingested::Invalid("eventId required"));
    }
    let idempotency = format!("mcp-event:{}:{event_id}", row.id);
    {
        let (bot, key) = (row.bot_id.clone(), idempotency.clone());
        let seen = blocking(state, move |c| {
            c.query_row(
                "SELECT 1 FROM bot_events WHERE bot_id = ?1 AND idempotency_key = ?2",
                params![bot, key],
                |_| Ok(()),
            )
            .optional()
        })
        .await?;
        if seen.is_some() {
            return Ok(Ingested::Duplicate);
        }
    }
    let schema: Option<String> = blocking(state, {let id=row.id.clone();move |c|c.query_row("SELECT payload_schema FROM mcp_event_subscriptions WHERE id=?1",params![id],|r|r.get(0))}).await?;
    if let Some(schema) = schema {
        let schema:Value=serde_json::from_str(&schema).map_err(|e|e.to_string())?;
        if crate::mcp_event_automations::validate_event_schema(&schema, event.get("data").unwrap_or(&Value::Null)).is_err() {return Ok(Ingested::Invalid("event data does not match payload schema"));}
    }
    let connector_name = connector_label(state, &row).await;
    let mut data = event.get("data").cloned().unwrap_or(Value::Null);
    if data.to_string().len() > MAX_DATA_BYTES {
        let bytes = data.to_string().len();
        warn!(subscription = %row.id, bytes, "mcp events: event too large, data dropped");
        data = json!({ "truncated": true, "bytes": bytes, "note": too_large_note(bytes) });
    }
    let payload = json!({
        "connectorId": row.connector_id,
        "connectorName": connector_name,
        "subscriptionId": row.id,
        "name": name,
        "eventId": event_id,
        "timestamp": event.get("timestamp"),
        "cursor": event.get("cursor"),
        "data": data,
    });

    // The same ticket an inbound webhook trigger makes (webhook_trigger_routes), for the subscription's bot.
    let trigger = crate::webhook_trigger_routes::WebhookTrigger {
        id: row.id.clone(),
        user_id: row.user_id.clone(),
        org_id: None,
        name: format!("{connector_name}: {name}"),
        source: format!("mcp:{connector_name}"),
        event_type: name.clone(),
        target_agent_id: row.bot_id.clone(),
        prompt_template: None,
        execution_mode: row.execution_mode.clone(),
        active: true,
        created_at: row.created_at.clone(),
        updated_at: row.updated_at.clone(),
        verify: "address".into(),
        route_id: None,
        public_url: None,
        has_secret: false,
    };
    let mut automation_payload=payload.clone();
    automation_payload["data"]=event.get("data").cloned().unwrap_or(Value::Null);
    // C5 loop guard (P2): an event this runtime caused carries `data.own`
    // from here on, so no rule, watch or ready scan wakes for it.
    let (own, automation_payload) = {
        let (owner, mut p) = (owner.to_string(), automation_payload);
        blocking(state, move |c| crate::mcp_wake::mark_own(c, &owner, &mut p, chrono::Utc::now().timestamp_millis()).map(|own| (own, p))).await?
    };
    // Triage once for the rules (decision A); a watch reuses the cached answer.
    let has_rules = !own && {
        let sid = row.id.clone();
        blocking(state, move |c| c.query_row("SELECT EXISTS(SELECT 1 FROM mcp_event_rules WHERE subscription_id=?1)", params![sid], |r| r.get::<_, bool>(0))).await.unwrap_or(false)
    };
    let triage = if has_rules {
        Some(crate::mcp_wake::triage_once(owner, Some(&event_id), &name, &connector_name, &event_line(&automation_payload), None).await)
    } else {
        None
    };
    crate::mcp_event_automations::enqueue_triaged(state, owner, &row.id, &event_id, &automation_payload, triage.unwrap_or(Triage::Act))?;
    // Decision D: a raw event pushes only for an explicit Push pref, queues for Digest, and an own event never does.
    crate::mcp_event_push::raw_event_bg(state, own, owner, &row.connector_id, &connector_name, &name, &event_line(&automation_payload)).await;
    // The ticket is a record for the bot (webhook_trigger_routes::create_mcp_ticket
    // writes a Rails ticket file; nothing turns it into a turn). An own event
    // gets none, so a future ticket event (task.updated) can never loop.
    let ticket_id = if own {
        None
    } else {
        Some(crate::webhook_trigger_routes::create_mcp_ticket(
            &state.db,
            &state.rails,
            &trigger,
            &name,
            &payload,
            &event_id,
        )
        .map_err(|e| format!("ticket: {e}"))?)
    };

    blocking(state,{let sid=row.id.clone();let eid=event_id.clone();let tid=ticket_id.clone();move |c| {
        c.execute("UPDATE mcp_event_receipts SET ticket_id=?3 WHERE subscription_id=?1 AND event_id=?2",params![sid,eid,tid])?;
        c.execute("UPDATE mcp_event_jobs SET ticket_id=COALESCE(ticket_id,?3) WHERE subscription_id=?1 AND EXISTS(SELECT 1 FROM json_each(event_ids) WHERE value=?2)",params![sid,eid,tid])
    }}).await?;
    let mut ledger_payload = payload.clone();
    ledger_payload["ticketId"] = json!(ticket_id);
    let append = crate::bot_event_routes::AppendEventBody {
        event_type: LEDGER_TYPE.to_string(),
        actor: crate::bot_event_routes::ActorBody {
            r#type: "connector".into(),
            id: row.connector_id.clone(),
        },
        payload: ledger_payload,
        occurred_at: None,
        session_id: None,
        goal_id: None,
        wih_id: None,
        task_id: None,
        run_id: None,
        idempotency_key: Some(idempotency),
    };
    let (db, bot) = (state.db.clone(), row.bot_id.clone());
    let at = event
        .get("timestamp")
        .and_then(Value::as_str)
        .filter(|t| chrono::DateTime::parse_from_rfc3339(t).is_ok())
        .map(String::from)
        .unwrap_or_else(now);
    let (stored, _fresh) = tokio::task::spawn_blocking(move || {
        crate::bot_event_routes::append_event(&db, &bot, &append, &at)
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(|e| e.to_string())?;
    let (id, eid, cursor) = (
        row.id.clone(),
        event_id.clone(),
        event
            .get("cursor")
            .and_then(Value::as_str)
            .map(String::from),
    );
    let _ = blocking(state, move |c| {
        c.execute(
            "UPDATE mcp_event_subscriptions SET last_event_at = ?2, last_event_id = ?3, event_count = event_count + 1, cursor=COALESCE(?4,cursor) WHERE id = ?1",
            params![id, now(), eid, cursor],
        )
    })
    .await;
    info!(subscription = %row.id, event = %name, ticket = ?ticket_id, own, "mcp events: event received");
    Ok(Ingested::Triggered {
        ticket_id,
        ledger_id: stored.id,
        own,
        triage,
    })
}

async fn connector_label(state: &Arc<AppState>, row: &SubRow) -> String {
    let (cid, uid) = (row.connector_id.clone(), row.user_id.clone());
    blocking(state, move |c| {
        c.query_row("SELECT name FROM mcp_connectors WHERE id = ?1 AND user_id = ?2", params![cid, uid], |r| r.get::<_, String>(0)).optional()
    })
    .await
    .ok()
    .flatten()
    .unwrap_or_else(|| row.connector_id.clone())
}

// ---------------------------------------------------------------- handlers

fn err(status: StatusCode, code: &str, message: &str) -> Response {
    (status, Json(json!({ "error": message, "code": code }))).into_response()
}

async fn list_h(State(state): State<Arc<AppState>>, Extension(ctx): Extension<Ctx>, Extension(user): Extension<AuthUser>, Path(id): Path<String>) -> Response {
    // The Allternit source (C13) always exists; it has no connector row.
    let exists = id == ALLTERNIT_SOURCE || mcp_apps::load_connector(&state, &user.user_id, &id, ctx.allow_private).await.ok().flatten().is_some();
    let subs = rows_where(&state, "user_id = ?1 AND connector_id = ?2 AND status <> 'ended'", vec![user.user_id.clone(), id.clone()]).await.unwrap_or_default();
    let archived=crate::mcp_event_automations::archived(&state,&user.user_id,&id).unwrap_or_default();
    if !exists && subs.is_empty() && archived.is_empty() {
        return err(StatusCode::NOT_FOUND, "connector_not_found", "connector not found");
    }
    let (supported, events, error) = match connector_events(&state, &ctx, &user.user_id, &id).await {
        Ok((s, e)) => (s, e, Value::Null),
        Err(f) => {
            let approve_url = (f.reason == "approval_required").then(|| f.message.clone());
            (false, vec![], json!({ "reason": f.reason, "message": f.message, "needsReauth": f.status == "needs_reauth", "approveUrl": approve_url }))
        }
    };
    Json(json!({
        "connectorId": id,
        "supported": supported,
        "events": events,
        "subscriptions": subs.iter().map(SubRow::view).collect::<Vec<_>>(),
        "archivedSubscriptions": archived,
        "error": error,
    }))
    .into_response()
}

async fn subscribe_h(
    State(state): State<Arc<AppState>>,
    Extension(ctx): Extension<Ctx>,
    Extension(user): Extension<AuthUser>,
    Path(id): Path<String>,
    Json(req): Json<SubscribeRequest>,
) -> Response {
    match subscribe(&state, &ctx, &user.user_id, &id, req).await {
        Ok(row) => {
            let status = if row.status == "active" { StatusCode::OK } else { StatusCode::BAD_GATEWAY };
            (status, Json(json!({ "subscription": row.view() }))).into_response()
        }
        Err(Refused::BadRequest(m)) => err(StatusCode::BAD_REQUEST, "bad_request", &m),
        Err(Refused::NotFound(code)) => err(StatusCode::NOT_FOUND, code, "not found"),
    }
}

async fn unsubscribe_h(
    State(state): State<Arc<AppState>>,
    Extension(ctx): Extension<Ctx>,
    Extension(user): Extension<AuthUser>,
    Path((id, sid)): Path<(String, String)>,
) -> Response {
    let row = get_row(&state, &sid).await.ok().flatten().filter(|r| r.user_id == user.user_id && r.connector_id == id);
    let Some(row) = row else { return err(StatusCode::NOT_FOUND, "subscription_not_found", "subscription not found") };
    unsubscribe(&state, &ctx, &row).await;
    StatusCode::NO_CONTENT.into_response()
}

async fn delivery_h(State(state): State<Arc<AppState>>, auth: RelayedAuth) -> Response {
    let body: Value = match auth.json() {
        Ok(v) => v,
        Err(r) => return r,
    };
    match ingest(&state, &auth.owner, &body).await {
        Ok(Ingested::Triggered { ticket_id, ledger_id, own, triage }) => {
            if let (Some(key), Some(event)) = (body.get("subscriptionKey").and_then(Value::as_str), body.get("event")) {
                if let Ok(Some(row)) = get_row(&state, key).await {
                    // P3: the ready scan is a wake too, so it takes the same
                    // pipeline: never for our own events, only past the `when`
                    // seam, and not when triage dropped the event (its caps
                    // still decide whether it runs).
                    if !own && triage != Some(Triage::Drop) && crate::mcp_wake::when_passes(None, event) {
                        crate::ready_scan::on_connector_event(&state, &auth.owner);
                    }
                    // Webhook watches tied to a chat session show the event as
                    // a line; the pipeline decides whether and when it wakes.
                    for offer in bump_webhook_watches(&auth.owner, &row.connector_id, &row.name, event) {
                        if !own {
                            offer_to_pipeline(&state, offer);
                        }
                    }
                }
            }
            Json(json!({ "status": "triggered", "ticketId": ticket_id, "eventId": ledger_id })).into_response()
        }
        Ok(Ingested::Duplicate) => Json(json!({ "status": "duplicate" })).into_response(),
        Ok(Ingested::Terminated) => Json(json!({ "status": "terminated" })).into_response(),
        // 410: the cloud marks the queued event dead instead of retrying for 24 h.
        Ok(Ingested::Unknown) => err(StatusCode::GONE, "subscription_not_found", "no such subscription"),
        Ok(Ingested::Invalid(why)) => err(StatusCode::BAD_REQUEST, "invalid", why),
        // 5xx: the cloud retries (the ledger idempotency key makes that safe).
        Err(e) => {
            warn!("mcp events: delivery failed: {e}");
            err(StatusCode::SERVICE_UNAVAILABLE, "unavailable", "try again")
        }
    }
}


// ---------------------------------------------------------------- skills from connected servers (SEP-2640)

/// `GET /api/v1/mcp/skills` → the user's skill catalog ([`crate::mcp_skills::SkillItem`]:
/// `{id, source, from, server, connectorId, uri, name, description, enabled, defaultEnabled}`),
/// the `skill://` resources of every enabled connector. A connector that is down,
/// needs sign-in or has no skills is left out (the list is a convenience).
async fn skills_h(State(state): State<Arc<AppState>>, Extension(ctx): Extension<Ctx>, Extension(user): Extension<AuthUser>) -> Response {
    Json(crate::mcp_skills::catalog_refresh(&state, &ctx, &user.user_id).await).into_response()
}

#[derive(Deserialize)]
struct SkillPrefBody {
    id: String,
    enabled: bool,
}

/// `PUT /api/v1/mcp/skills/prefs` `{id, enabled}` → the updated catalog item;
/// an id not in the caller's catalog → 404 `{"error":"skill_not_found"}`.
async fn skill_prefs_h(
    State(state): State<Arc<AppState>>,
    Extension(ctx): Extension<Ctx>,
    Extension(user): Extension<AuthUser>,
    Json(body): Json<SkillPrefBody>,
) -> Response {
    match crate::mcp_skills::set_pref(&state, &ctx, &user.user_id, &body.id, body.enabled).await {
        Ok(item) => Json(item).into_response(),
        Err(crate::mcp_skills::PrefError::NotFound) => (StatusCode::NOT_FOUND, Json(json!({ "error": "skill_not_found" }))).into_response(),
        Err(crate::mcp_skills::PrefError::Db(e)) => {
            warn!("mcp skills: saving a switch failed: {e}");
            err(StatusCode::INTERNAL_SERVER_ERROR, "skill_pref_failed", "could not save the switch")
        }
    }
}

// ---------------------------------------------------------------- poll watches (SEP-3415 `events/poll`)
//
// A watch is held by one live session (lane 37's "Watching" chip). While it
// exists a task polls the connector; delete it (or let its lease lapse) and
// the task ends. Each watch also has a row in `mcp_watches`
// ([`crate::mcp_watch_store`], contract C4): the map is the live view, the
// row the durable copy (cursor, lease, state), so a restart resumes active
// watches from their cursor ([`resume_on_start`]) and marks the rest lapsed.
// Nothing runs on a schedule: with no watch, events keep arriving the old
// way, by webhook, and wake the bot.
// Events a watch fetches go through [`ingest`] against the active
// subscription for the same event (same dedupe key as the webhook copy), so
// a bot is woken once however the event arrived.

use mcp_client::PollBatch;
use tokio_util::sync::CancellationToken;

use crate::db::DbHandle;
use crate::mcp_wake::{Flushed, Offer, Triage};
use crate::mcp_watch_store::{self as store, WatchRow};

const WATCH_LEASE: Duration = Duration::from_secs(2 * 60 * 60);
const MAX_WATCHES_PER_USER: usize = 20;
const MAX_FAIL_BACKOFF_MS: u64 = 5 * 60_000;

#[async_trait]
trait EventPoller: Send {
    async fn poll(&mut self, cursor: Option<&str>) -> Result<PollBatch, String>;
    async fn close(&mut self) {}
}

type Sink = Arc<dyn Fn(Value) -> futures::future::BoxFuture<'static, ()> + Send + Sync>;

struct WatchEntry {
    id: String,
    user_id: String,
    server: String,
    event: String,
    arguments: Value,
    session_id: String,
    started_at: String,
    token: CancellationToken,
    lease_until: Arc<Mutex<Instant>>,
    event_count: Arc<std::sync::atomic::AtomicU64>,
    last_event_at: Arc<Mutex<Option<String>>>,
    /// `"poll"` or `"webhook"`.
    delivery: &'static str,
    /// Latest / first `next_poll_ms` from the server; 0 = no batch yet.
    poll_ms: Arc<std::sync::atomic::AtomicU64>,
    first_poll_ms: Arc<std::sync::atomic::AtomicU64>,
    lines: Arc<Mutex<LineRing>>,
    /// What "Wakes this chat" needs (decision C): set on webhook watches, and
    /// on poll watches whose chat has a bot.
    wake: Option<WakeTarget>,
    /// Events whose data was over 64 KB and dropped.
    too_large: Arc<std::sync::atomic::AtomicU64>,
    /// Whether a poll batch was truncated (the server dropped events this
    /// watch can never see). Stays true once set.
    truncated: Arc<std::sync::atomic::AtomicBool>,
    /// The durable copy (`None` only in tests that run without a database).
    store: Option<DbHandle>,
}

/// Who a watch wakes. Its events go through the C5 pipeline
/// ([`crate::mcp_wake`]): loop guard, `when`, triage, the 60 s batch window
/// and the daily budget.
struct WakeTarget {
    bot_id: String,
    /// The connector's name, for the turn's note.
    server_name: String,
    /// The watch's standing instruction, added after the event line.
    instruction: Option<String>,
    /// The subscription this watch created (stopping the watch removes it);
    /// `None` when it reused one the user already had.
    owned_subscription: Option<String>,
    /// The watch's C8 filters (`mcp_watches.when_json`), for the `when` seam.
    when_json: Option<String>,
    /// The watch's C8 digest window (`mcp_watches.digest_window_seconds`).
    digest_window_seconds: u32,
    last_woke_at: Mutex<Option<String>>,
    /// Why the last wake started no turn, in plain words; cleared by the next
    /// turn that runs.
    last_wake_error: Mutex<Option<String>>,
    /// Why today's wakes are stopped by the budget (`budgetReached`); cleared
    /// by the next turn that runs.
    budget_reached: Mutex<Option<String>>,
    /// Events carried by the last woken turn, wakes per day for this watch and
    /// wakes used today; -1 until the first wake (view: null / null / 0).
    last_wake_count: std::sync::atomic::AtomicI64,
    wake_limit: std::sync::atomic::AtomicI64,
    wakes_today: std::sync::atomic::AtomicI64,
    /// Recent event ids this watch already woke for (poll watches), so a
    /// replayed event never wakes the chat twice.
    seen: Mutex<std::collections::VecDeque<String>>,
}

impl WakeTarget {
    fn new(bot_id: &str, server_name: &str, instruction: Option<String>, owned_subscription: Option<String>) -> Self {
        WakeTarget {
            bot_id: bot_id.to_string(),
            server_name: server_name.to_string(),
            instruction: instruction.map(|i| i.trim().chars().take(INSTRUCTION_CHARS).collect::<String>()).filter(|i| !i.is_empty()),
            owned_subscription,
            when_json: None,
            digest_window_seconds: 0,
            last_woke_at: Mutex::new(None),
            last_wake_error: Mutex::new(None),
            budget_reached: Mutex::new(None),
            last_wake_count: std::sync::atomic::AtomicI64::new(-1),
            wake_limit: std::sync::atomic::AtomicI64::new(-1),
            wakes_today: std::sync::atomic::AtomicI64::new(0),
            seen: Mutex::new(Default::default()),
        }
    }

    fn with_when(mut self, when_json: Option<String>, digest_window_seconds: u32) -> Self {
        self.when_json = when_json;
        self.digest_window_seconds = digest_window_seconds;
        self
    }
}

/// Takes a polled event offered to the watched chat (production hands it to
/// [`crate::mcp_wake::intake`]; tests record it).
type WakeFn = Arc<dyn Fn(Offer) + Send + Sync>;

const INSTRUCTION_CHARS: usize = 2000;

const LINE_RING: usize = 500;
const LINE_CHARS: usize = 200;
const LIVE_POLL_MS: u64 = 2000;
/// The `next_poll_ms` a stream read reports: the loop re-reads at once.
const STREAM_POLL_MS: u64 = 1;

/// The last [`LINE_RING`] event lines of one watch; `n` counts from 1.
#[derive(Default)]
struct LineRing {
    total: u64,
    buf: std::collections::VecDeque<(u64, String, String)>,
    /// `(n, eventId)` of recent lines that came from an event, so the overview
    /// can tell a line from the same event the ledger also holds.
    ids: std::collections::VecDeque<(u64, String)>,
}

impl LineRing {
    fn push(&mut self, text: String) {
        self.total += 1;
        self.buf.push_back((self.total, now(), text));
        while self.buf.len() > LINE_RING {
            self.buf.pop_front();
        }
    }

    /// A line from an event; its `eventId` is kept beside it when it has one.
    fn push_event(&mut self, text: String, event_id: Option<&str>) {
        self.push(text);
        if let Some(id) = event_id {
            self.ids.push_back((self.total, id.to_string()));
            while self.ids.len() > LINE_RING {
                self.ids.pop_front();
            }
        }
    }

    fn event_id_of(&self, n: u64) -> Option<&str> {
        self.ids.iter().find(|(m, _)| *m == n).map(|(_, id)| id.as_str())
    }
}

/// `data.line ?? data.message ?? data.text ??` compact JSON, cut to 200 chars.
fn event_line(event: &Value) -> String {
    let data = event.get("data").unwrap_or(event);
    let text = ["line", "message", "text"]
        .iter()
        .find_map(|k| data.get(*k).and_then(Value::as_str).map(String::from))
        .unwrap_or_else(|| data.to_string());
    text.chars().take(LINE_CHARS).collect()
}

impl WatchEntry {
    fn mode(&self) -> &'static str {
        use std::sync::atomic::Ordering::Relaxed;
        let first = self.first_poll_ms.load(Relaxed);
        if self.delivery == "webhook" {
            "webhook"
        } else if first > 0 && first <= LIVE_POLL_MS {
            "live"
        } else {
            "poll"
        }
    }

    fn view(&self) -> Value {
        use std::sync::atomic::Ordering::Relaxed;
        let (tail, total) = match self.lines.lock() {
            Ok(l) => (l.buf.iter().rev().take(3).rev().map(|(_, _, t)| t.clone()).collect::<Vec<_>>(), l.total),
            Err(_) => (Vec::new(), 0),
        };
        json!({
            "watchId": self.id,
            "server": self.server,
            "event": self.event,
            "arguments": self.arguments,
            "sessionId": self.session_id,
            "startedAt": self.started_at,
            "eventCount": self.event_count.load(std::sync::atomic::Ordering::Relaxed),
            "lastEventAt": self.last_event_at.lock().ok().and_then(|g| g.clone()),
            "mode": self.mode(),
            // A stream has no poll interval: null, with mode "live".
            "pollMs": Some(self.poll_ms.load(Relaxed)).filter(|m| *m > 0 && *m != STREAM_POLL_MS && self.delivery == "poll"),
            "tail": tail,
            "lineCount": total,
            "lastWokeAt": self.wake.as_ref().and_then(|w| w.last_woke_at.lock().ok().and_then(|g| g.clone())),
            "tooLargeCount": self.too_large.load(Relaxed),
            "lastWakeError": self.wake.as_ref().and_then(|w| w.last_wake_error.lock().ok().and_then(|g| g.clone())),
            // Which limit stopped it: "watch" | "user" | "spend"; null otherwise.
            "budgetReached": self.wake.as_ref().and_then(|w| w.budget_reached.lock().ok().and_then(|g| g.clone())),
            "lastWakeCount": self.wake.as_ref().map(|w| w.last_wake_count.load(Relaxed)).filter(|n| *n >= 0),
            "wakeLimit": self.wake.as_ref().map(|w| w.wake_limit.load(Relaxed)).filter(|n| *n >= 0),
            "wakesToday": self.wake.as_ref().map(|w| w.wakes_today.load(Relaxed)).unwrap_or(0),
            "state": store::ACTIVE,
            "stateReason": null,
            "stateAt": self.started_at,
            "truncated": self.truncated.load(Relaxed),
            "resumable": false,
        })
    }
}

fn watches() -> &'static Mutex<HashMap<String, WatchEntry>> {
    static W: OnceLock<Mutex<HashMap<String, WatchEntry>>> = OnceLock::new();
    W.get_or_init(|| Mutex::new(HashMap::new()))
}

/// What a poll loop runs with besides its poller.
struct LoopParts {
    token: CancellationToken,
    lease_until: Arc<Mutex<Instant>>,
    sink: Sink,
    timing: (Arc<std::sync::atomic::AtomicU64>, Arc<std::sync::atomic::AtomicU64>),
    lines: Arc<Mutex<LineRing>>,
    truncated: Arc<std::sync::atomic::AtomicBool>,
    /// The cursor to start from (a resumed watch's stored cursor).
    cursor: Option<String>,
    /// Where each new cursor is stored: (database, watch id).
    store: Option<(DbHandle, String)>,
    /// Renew the lease after every batch (a watch with no chat open).
    keep_alive: bool,
}

/// The poll loop: runs until `token` is cancelled or the lease lapses.
/// Returns true when it ended because the lease lapsed.
async fn poll_loop<P: EventPoller>(mut poller: P, parts: LoopParts) -> bool {
    let LoopParts { token, lease_until, sink, timing, lines, truncated, mut cursor, store, keep_alive } = parts;
    let mut delay = Duration::ZERO;
    let mut lease_written = Instant::now();
    let mut fails = 0u32;
    let mut lapsed = false;
    loop {
        tokio::select! {
            _ = token.cancelled() => break,
            _ = tokio::time::sleep(delay) => {}
        }
        if lease_until.lock().map(|l| Instant::now() >= *l).unwrap_or(true) {
            lapsed = true;
            break;
        }
        let polled = tokio::select! {
            _ = token.cancelled() => break,
            r = poller.poll(cursor.as_deref()) => r,
        };
        match polled {
            Ok(batch) => {
                fails = 0;
                let ms = batch.next_poll_ms.max(1);
                timing.0.store(ms, std::sync::atomic::Ordering::Relaxed);
                let _ = timing.1.compare_exchange(0, ms, std::sync::atomic::Ordering::Relaxed, std::sync::atomic::Ordering::Relaxed);
                truncated.fetch_or(batch.truncated, std::sync::atomic::Ordering::Relaxed);
                if batch.truncated {
                    // Once per batch: the server dropped events we can never see.
                    if let Ok(mut l) = lines.lock() {
                        l.push("Some events were missed".to_string());
                    }
                }
                for e in batch.events {
                    sink(e).await;
                }
                // A batch with no cursor keeps the one we have (C4: a null
                // cursor is never stored and never replaces a stored one).
                if let Some(next) = batch.cursor.filter(|c| cursor.as_deref() != Some(c.as_str())) {
                    if let Some((db, id)) = &store {
                        let (id, c) = (id.clone(), next.clone());
                        store::spawn_write(db, "cursor", move |conn| store::set_cursor(conn, &id, &c));
                    }
                    cursor = Some(next);
                }
                delay = Duration::from_millis(batch.next_poll_ms);
                if keep_alive {
                    if let Ok(mut l) = lease_until.lock() {
                        *l = Instant::now() + WATCH_LEASE;
                    }
                    // The stored lease, at most every 10 min.
                    if lease_written.elapsed() >= Duration::from_secs(600) {
                        lease_written = Instant::now();
                        if let Some((db, id)) = &store {
                            let (id, until) = (id.clone(), lease_deadline());
                            store::spawn_write(db, "lease", move |c| store::set_lease(c, &id, until));
                        }
                    }
                }
            }
            Err(e) => {
                fails = (fails + 1).min(10);
                debug!("mcp events: poll failed ({fails}): {e}");
                delay = Duration::from_millis((mcp_client::events_poll::DEFAULT_POLL_MS << fails.min(5)).min(MAX_FAIL_BACKOFF_MS));
            }
        }
    }
    poller.close().await;
    lapsed
}

/// Register a watch and start its task. Returns the watch id.
#[cfg(test)]
#[allow(clippy::too_many_arguments)]
fn spawn_watch<P: EventPoller + 'static>(user_id: &str, server: &str, event: &str, arguments: Value, session_id: &str, poller: P, sink: Sink) -> String {
    spawn_watch_with(user_id, server, event, arguments, session_id, poller, sink, None)
}

/// [`spawn_watch`] that also wakes the watched chat: each fresh event is
/// offered to the [`WakeFn`] (production: the C5 pipeline, the same one a
/// webhook watch uses).
#[cfg(test)]
#[allow(clippy::too_many_arguments)]
fn spawn_watch_with<P: EventPoller + 'static>(user_id: &str, server: &str, event: &str, arguments: Value, session_id: &str, poller: P, sink: Sink, wake: Option<(WakeTarget, WakeFn)>) -> String {
    let spec = WatchSpec { id: new_watch_id(), user_id: user_id.to_string(), server: server.to_string(), event: event.to_string(), arguments, session_id: session_id.to_string(), cursor: None, lease: WATCH_LEASE, store: None, keep_alive: false };
    spawn_watch_spec(spec, poller, sink, wake)
}

fn new_watch_id() -> String {
    format!("wch_{}", uuid::Uuid::new_v4().simple())
}

/// Everything a poll watch starts from: a new watch, or a stored row resumed.
struct WatchSpec {
    id: String,
    user_id: String,
    server: String,
    event: String,
    arguments: Value,
    session_id: String,
    /// The stored cursor of a resumed watch.
    cursor: Option<String>,
    /// How long until the lease lapses.
    lease: Duration,
    /// The database holding the watch's row; cursor and state go there.
    store: Option<DbHandle>,
    /// Renew the lease after every batch (a watch with no chat open).
    keep_alive: bool,
}

fn spawn_watch_spec<P: EventPoller + 'static>(spec: WatchSpec, poller: P, sink: Sink, wake: Option<(WakeTarget, WakeFn)>) -> String {
    let WatchSpec { id, user_id, server, event, arguments, session_id, cursor, lease, store: db, keep_alive } = spec;
    let (user_id, server, event, session_id) = (user_id.as_str(), server.as_str(), event.as_str(), session_id.as_str());
    let (wake, on_wake) = match wake {
        Some((t, f)) => (Some(t), Some(f)),
        None => (None, None),
    };
    let too_large = Arc::new(std::sync::atomic::AtomicU64::new(0));
    let truncated = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let token = CancellationToken::new();
    let lease_until = Arc::new(Mutex::new(Instant::now() + lease));
    let count = Arc::new(std::sync::atomic::AtomicU64::new(0));
    let last = Arc::new(Mutex::new(None));
    let lines = Arc::new(Mutex::new(LineRing::default()));
    let (poll_ms, first_poll_ms) = (Arc::new(std::sync::atomic::AtomicU64::new(0)), Arc::new(std::sync::atomic::AtomicU64::new(0)));
    let counted: Sink = {
        let (count, last, sink, lines, too_large) = (count.clone(), last.clone(), sink, lines.clone(), too_large.clone());
        let (watch_id, owner) = (id.clone(), user_id.to_string());
        Arc::new(move |e: Value| {
            let bytes = e.get("data").map_or(0, |d| d.to_string().len());
            let line = if bytes > MAX_DATA_BYTES {
                too_large.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                too_large_note(bytes)
            } else {
                event_line(&e)
            };
            if let Ok(mut l) = lines.lock() {
                l.push_event(line.clone(), e.get("eventId").and_then(Value::as_str));
            }
            count.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            if let Ok(mut l) = last.lock() {
                *l = Some(now());
            }
            let wake_turn = on_wake.as_ref().and_then(|f| poll_wake(&watch_id, &owner, &e, &line).map(|o| (f.clone(), o)));
            let fut = sink(e);
            let both: futures::future::BoxFuture<'static, ()> = Box::pin(async move {
                fut.await;
                if let Some((f, w)) = wake_turn {
                    f(w);
                }
            });
            both
        })
    };
    let entry = WatchEntry {
        id: id.clone(),
        user_id: user_id.to_string(),
        server: server.to_string(),
        event: event.to_string(),
        arguments,
        session_id: session_id.to_string(),
        started_at: now(),
        token: token.clone(),
        lease_until: lease_until.clone(),
        event_count: count,
        last_event_at: last,
        delivery: "poll",
        poll_ms: poll_ms.clone(),
        first_poll_ms: first_poll_ms.clone(),
        lines: lines.clone(),
        wake,
        too_large,
        truncated: truncated.clone(),
        store: db.clone(),
    };
    if let Ok(mut w) = watches().lock() {
        w.insert(id.clone(), entry);
    }
    let reg_id = id.clone();
    let parts = LoopParts { token, lease_until: lease_until.clone(), sink: counted, timing: (poll_ms, first_poll_ms), lines, truncated, cursor, store: db.clone().map(|d| (d, id.clone())), keep_alive };
    tokio::spawn(async move {
        let lapsed = poll_loop(poller, parts).await;
        // Only this run's entry: a resume may already hold the same id.
        if let Ok(mut w) = watches().lock() {
            if w.get(&reg_id).is_some_and(|e| Arc::ptr_eq(&e.lease_until, &lease_until)) {
                w.remove(&reg_id);
            }
        }
        if let (true, Some(db)) = (lapsed, db) {
            store::spawn_write(&db, "lapse", move |c| {
                store::lapse_if_expired(c, &reg_id, chrono::Utc::now())?;
                crate::mcp_event_push::watch_lapsed(c, &crate::mcp_event_push::CloudSink, &reg_id);
                Ok(())
            });
        }
    });
    id
}

/// A webhook watch: a session entry with no poller. Deliveries bump it
/// ([`bump_webhook_watches`]); it lives until the user stops it.
#[cfg(test)]
#[allow(clippy::too_many_arguments)]
fn register_webhook_watch(user_id: &str, server: &str, event: &str, arguments: Value, session_id: &str, bot_id: &str, server_name: &str, instruction: Option<String>, owned_subscription: Option<String>) -> String {
    register_webhook_watch_as(new_watch_id(), None, user_id, server, event, arguments, session_id, bot_id, server_name, instruction, owned_subscription)
}

/// A webhook watch under a given id (a new row, or a stored row re-attached
/// after a restart or a resume), with the database holding its row.
#[allow(clippy::too_many_arguments)]
fn register_webhook_watch_as(id: String, db: Option<DbHandle>, user_id: &str, server: &str, event: &str, arguments: Value, session_id: &str, bot_id: &str, server_name: &str, instruction: Option<String>, owned_subscription: Option<String>) -> String {
    register_webhook_watch_when(id, db, user_id, server, event, arguments, session_id, bot_id, server_name, instruction, owned_subscription, None, 0)
}

/// [`register_webhook_watch_as`] with the watch's C8 filters (`when_json`, digest window).
#[allow(clippy::too_many_arguments)]
fn register_webhook_watch_when(id: String, db: Option<DbHandle>, user_id: &str, server: &str, event: &str, arguments: Value, session_id: &str, bot_id: &str, server_name: &str, instruction: Option<String>, owned_subscription: Option<String>, when_json: Option<String>, digest_window_seconds: u32) -> String {
    let entry = WatchEntry {
        id: id.clone(),
        user_id: user_id.to_string(),
        server: server.to_string(),
        event: event.to_string(),
        arguments,
        session_id: session_id.to_string(),
        started_at: now(),
        token: CancellationToken::new(),
        lease_until: Arc::new(Mutex::new(Instant::now() + WATCH_LEASE)),
        event_count: Arc::new(std::sync::atomic::AtomicU64::new(0)),
        last_event_at: Arc::new(Mutex::new(None)),
        delivery: "webhook",
        poll_ms: Arc::new(std::sync::atomic::AtomicU64::new(0)),
        first_poll_ms: Arc::new(std::sync::atomic::AtomicU64::new(0)),
        lines: Arc::new(Mutex::new(LineRing::default())),
        wake: Some(WakeTarget::new(bot_id, server_name, instruction, owned_subscription).with_when(when_json, digest_window_seconds)),
        too_large: Arc::new(std::sync::atomic::AtomicU64::new(0)),
        truncated: Arc::new(std::sync::atomic::AtomicBool::new(false)),
        store: db,
    };
    if let Ok(mut w) = watches().lock() {
        w.insert(id.clone(), entry);
    }
    id
}

/// A delivered event for `(owner, connector, event)`: count it and append its
/// line on every matching webhook watch. Returns the event offered to each
/// matching watch that wakes a chat, for the C5 pipeline
/// ([`crate::mcp_wake::intake`]), which decides whether and when it wakes.
fn bump_webhook_watches(owner: &str, connector_id: &str, event_name: &str, event: &Value) -> Vec<Offer> {
    let w = watches().lock().unwrap_or_else(|p| p.into_inner());
    let mut out = Vec::new();
    for e in w.values().filter(|e| e.delivery == "webhook" && e.user_id == owner && e.server == connector_id && e.event == event_name) {
        e.event_count.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        if let Ok(mut l) = e.last_event_at.lock() {
            *l = Some(now());
        }
        let line = event_line(event);
        if let Ok(mut l) = e.lines.lock() {
            l.push_event(line.clone(), event.get("eventId").and_then(Value::as_str));
        }
        renew_lease(e);
        out.extend(offer_for(e, owner, event, &line));
    }
    out
}

/// A fresh [`WATCH_LEASE`], in memory and in the watch's row.
fn renew_lease(e: &WatchEntry) {
    if let Ok(mut l) = e.lease_until.lock() {
        *l = Instant::now() + WATCH_LEASE;
    }
    if let Some(db) = &e.store {
        let (id, until) = (e.id.clone(), lease_deadline());
        store::spawn_write(db, "lease", move |c| store::set_lease(c, &id, until));
    }
}

/// When a lease taken now ends, as stored in `mcp_watches.lease_until`.
fn lease_deadline() -> chrono::DateTime<chrono::Utc> {
    chrono::Utc::now() + chrono::Duration::from_std(WATCH_LEASE).unwrap_or_default()
}

// ---- durable watches (contract C4) and where they may run (P16)

/// The cloud's no-computer 409 (`ApiError::ComputeRequired`, cloud
/// error.rs; body from `account_compute::compute_required_body`).
const COMPUTE_REQUIRED_MESSAGE: &str = "Agents need a computer. Link your own, subscribe, or buy credits.";
const COMPUTE_DOCS_URL: &str = "https://docs.allternit.com/api/account-compute-status";

/// P16: watches run only on the owner's own computer (Desktop, an Allternit
/// cloud computer or a self-hosted server), the same rule as the ready scan.
/// Anywhere else, such as a plan chat with no computer, start and resume
/// answer with the cloud's 409 no-computer body. Local dev (the dev bypass)
/// and unit tests, whose AppState has no host flags, are let through.
fn may_run_watches(state: &AppState) -> bool {
    crate::ready_scan::Host::of(state).allows_scan() || state.config.local_dev_bypass() || cfg!(test)
}

fn compute_required(state: &Arc<AppState>) -> Option<Response> {
    if may_run_watches(state) {
        return None;
    }
    let body = json!({ "error": { "code": "compute_required", "message": COMPUTE_REQUIRED_MESSAGE, "docs_url": COMPUTE_DOCS_URL, "paths": [] } });
    Some((StatusCode::CONFLICT, Json(body)).into_response())
}

/// The connector's display name, for wake turns.
async fn server_name(state: &Arc<AppState>, user_id: &str, server: &str) -> String {
    let (uid, cid) = (user_id.to_string(), server.to_string());
    blocking(state, move |c| c.query_row("SELECT name FROM mcp_connectors WHERE id = ?1 AND user_id = ?2", params![cid, uid], |r| r.get::<_, String>(0)).optional())
        .await
        .ok()
        .flatten()
        .unwrap_or_else(|| server.to_string())
}

/// Write a new watch's row. A failed write is logged; the watch still runs.
async fn persist(state: &Arc<AppState>, row: &WatchRow) {
    let r = row.clone();
    if let Err(e) = blocking(state, move |c| store::insert(c, &r)).await {
        warn!(error = %e, watch = %row.id, "mcp watch store: insert failed");
    }
}

/// Start the task of a poll row (new, resumed, or back after a restart): the
/// connector poller from `cursor`, the ingest sink, and a wake when the row
/// has a bot (a chat with no bot still gets the lines).
async fn start_poll_row(state: &Arc<AppState>, ctx: &Ctx, row: &WatchRow, max_age_ms: Option<u64>, lease: Duration) -> String {
    // A watch with no chat and no bot ("just notify me", C6) pushes each
    // event by the user's notify prefs; the ledger keeps the rest.
    let notify_only = row.session_id.is_empty() && row.bot_id.is_none();
    let sink: Sink = {
        let (state, owner, connector, event, when_json) = (state.clone(), row.user_id.clone(), row.connector_id.clone(), row.event.clone(), row.when_json.clone());
        Arc::new(move |e: Value| {
            let (state, owner, connector, event, when_json) = (state.clone(), owner.clone(), connector.clone(), event.clone(), when_json.clone());
            Box::pin(async move {
                // A "just notify me" watch has no wake pipeline: its `when` applies here.
                if notify_only && crate::mcp_wake::when_passes(when_json.as_deref(), &e) {
                    let name = server_name(&state, &owner, &connector).await;
                    crate::mcp_event_push::raw_event_bg(&state, false, &owner, &connector, &name, &event, &event_line(&e)).await;
                }
                wake_from_poll(&state, &owner, &connector, &event, e).await
            })
        })
    };
    let wake = match row.bot_id.as_deref() {
        Some(bot_id) => {
            let name = server_name(state, &row.user_id, &row.connector_id).await;
            let on_wake: WakeFn = {
                let state = state.clone();
                Arc::new(move |o: Offer| offer_to_pipeline(&state, o))
            };
            Some((WakeTarget::new(bot_id, &name, row.instruction.clone(), None).with_when(row.when_json.clone(), row.digest_window_seconds), on_wake))
        }
        None => None,
    };
    let spec = WatchSpec {
        id: row.id.clone(),
        user_id: row.user_id.clone(),
        server: row.connector_id.clone(),
        event: row.event.clone(),
        arguments: row.arguments.clone(),
        session_id: row.session_id.clone(),
        cursor: row.cursor.clone(),
        lease,
        store: Some(state.db.clone()),
        // A watch with no chat runs until it is stopped (nothing renews it).
        keep_alive: row.session_id.is_empty(),
    };
    if row.connector_id == ALLTERNIT_SOURCE {
        let poller = AllternitPoller { db: state.db.clone(), owner: row.user_id.clone(), event: row.event.clone() };
        return spawn_watch_spec(spec, poller, sink, wake);
    }
    spawn_watch_spec(spec, ConnectorPoller::new(state, ctx, row, max_age_ms), sink, wake)
}

/// Put a stored row back to work. Poll rows restart from the stored cursor
/// with `maxAgeMs` = min(age of the cursor, 24 h); webhook rows go back on the
/// map with the subscription they created (`subscription_id`), so Stop still
/// unsubscribes it. False when the row cannot run (a webhook row with no bot).
async fn attach_row(state: &Arc<AppState>, ctx: &Ctx, row: &WatchRow, lease: Duration) -> bool {
    if row.delivery == "webhook" {
        let Some(bot_id) = row.bot_id.as_deref() else { return false };
        let name = server_name(state, &row.user_id, &row.connector_id).await;
        register_webhook_watch_when(row.id.clone(), Some(state.db.clone()), &row.user_id, &row.connector_id, &row.event, row.arguments.clone(), &row.session_id, bot_id, &name, row.instruction.clone(), row.subscription_id.clone(), row.when_json.clone(), row.digest_window_seconds);
        return true;
    }
    start_poll_row(state, ctx, row, row.resume_max_age_ms(chrono::Utc::now()), lease).await;
    true
}

/// On start (C4): every `active` row whose lease is still valid resumes from
/// its cursor for the rest of its lease; every other `active` row becomes
/// `lapsed`. On a runtime that may not run watches (P16) every `active` row
/// becomes `lapsed` (`compute_required`).
async fn resume_on_start(state: &Arc<AppState>, ctx: &Ctx) {
    let allowed = may_run_watches(state);
    let at = chrono::Utc::now();
    let rows = blocking(state, move |c| if allowed { store::start_pass(c, at) } else { store::lapse_all_active(c, store::NO_COMPUTER).map(|_| Vec::new()) }).await;
    let rows = match rows {
        Ok(rows) => rows,
        Err(e) => {
            warn!(error = %e, "mcp watch store: start pass failed");
            return;
        }
    };
    let mut resumed = 0usize;
    for row in rows {
        if attach_row(state, ctx, &row, row.lease_left(at)).await {
            resumed += 1;
        } else {
            let id = row.id.clone();
            store::spawn_write(&state.db, "lapse", move |c| store::set_state(c, &id, store::LAPSED, Some(store::RESTART)));
        }
    }
    info!(resumed, "mcp watches: resumed after start");
}

/// The event as offered to this watch's chat, or `None` when the watch wakes
/// no chat. Whether and when it wakes is the pipeline's call.
fn offer_for(e: &WatchEntry, owner: &str, event: &Value, line: &str) -> Option<Offer> {
    let t = e.wake.as_ref()?;
    Some(Offer {
        watch_id: e.id.clone(),
        owner: owner.to_string(),
        session_id: e.session_id.clone(),
        bot_id: t.bot_id.clone(),
        event: e.event.clone(),
        server_name: t.server_name.clone(),
        instruction: t.instruction.clone(),
        when_json: t.when_json.clone(),
        digest_window_seconds: t.digest_window_seconds,
        line: line.to_string(),
        event_id: event.get("eventId").and_then(Value::as_str).map(String::from),
        event_body: event.clone(),
    })
}

/// A polled event for a poll watch: offered to its chat if this event is new
/// to the watch (its `eventId` was not seen).
fn poll_wake(watch_id: &str, owner: &str, event: &Value, line: &str) -> Option<Offer> {
    let w = watches().lock().unwrap_or_else(|p| p.into_inner());
    let e = w.get(watch_id)?;
    let t = e.wake.as_ref()?;
    if let Some(id) = event.get("eventId").and_then(Value::as_str) {
        let mut seen = t.seen.lock().ok()?;
        if seen.iter().any(|s| s == id) {
            return None;
        }
        seen.push_back(id.to_string());
        while seen.len() > 200 {
            seen.pop_front();
        }
    }
    offer_for(e, owner, event, line)
}

/// Hand a polled or delivered event to the C5 pipeline (loop guard, `when`,
/// triage, batch window); the wake driver ([`run_flushed`]) starts the turn.
fn offer_to_pipeline(state: &Arc<AppState>, offer: Offer) {
    let db = state.db.clone();
    tokio::spawn(async move {
        crate::mcp_wake::intake(&db, offer).await;
    });
}

const CANNOT_ASK_BOT: &str = "This bot can't take event wakes: its tool permissions can't be set to ask";
const CANNOT_ASK_PLACED: &str = "This chat runs on another computer, which can't set event turns to ask, so events don't wake it";

/// Why a woken turn cannot run with permissions set to ask (P1, decision 5),
/// so it must not run at all: a vendor adapter or a terminal pane takes text
/// only. A chat placed on another computer goes through that server's
/// `POST /agent-sessions/:id/messages`; a current server forwards
/// `metadata.tools.toolAccess: "on_demand"` (agent_session_routes::
/// send_message_payload) and says so at `GET /fabric/event-turn-ask`
/// (fabric_routes.rs). The placement record holds no usable version
/// (`installed_version` is never written), so an older server, one that is
/// unreachable, or one that does not answer true is refused.
async fn cannot_ask(state: &AppState, owner: &str, bot_id: &str, session_id: &str) -> Option<&'static str> {
    if crate::bot_routing::terminal_binding(&state.db, bot_id).is_some() || crate::mcp_event_automations::target_supported(state, owner, bot_id).is_err() {
        return Some(CANNOT_ASK_BOT);
    }
    if let Some(target) = crate::placement::session_target(&state.db, session_id) {
        let reply = crate::placement::call(&target, reqwest::Method::GET, "/fabric/event-turn-ask", None).await;
        if !placed_honors_ask(&reply) {
            return Some(CANNOT_ASK_PLACED);
        }
    }
    None
}

/// True only when the placed server answered that it forwards the ask setting.
fn placed_honors_ask(reply: &Result<serde_json::Value, String>) -> bool {
    reply.as_ref().ok().and_then(|v| v.get("eventTurnAsk")).and_then(|v| v.as_bool()) == Some(true)
}

/// Start the turn of one due batch: one turn in the watched session, through
/// the server-side bot turn entry, with permissions forced to ask for this
/// turn only ([`crate::mcp_wake::turn_metadata`], P1) and usage on the owner.
/// A batch the budget stopped only sets `budgetReached`. A session that is
/// closed (archived or ended) or gone gets no turn; its lines are already on
/// the watch.
async fn run_flushed(state: &Arc<AppState>, flushed: Flushed) {
    let t = match flushed {
        Flushed::Stopped { watch_id, reason, limit } => {
            debug!(watch = %watch_id, reason, "mcp watch: wake stopped by the budget");
            set_budget_reached(&watch_id, Some(limit.to_string()));
            refresh_wake_counts(state, &watch_id, None).await;
            pause_for_budget(state, &watch_id).await;
            crate::mcp_event_push::attention(state, &watch_id, "budget").await;
            return;
        }
        Flushed::Turn(t) => t,
    };
    let (watch_id, owner, session, bot) = (t.batch.watch_id.clone(), t.batch.user_id.clone(), t.batch.session_id.clone(), t.batch.bot_id.clone());
    refresh_wake_counts(state, &watch_id, Some(t.batch.total)).await;
    if !watches().lock().map(|w| w.contains_key(&watch_id)).unwrap_or(false) {
        crate::mcp_wake::finish_async(&state.db, t, Some("watch stopped".into())).await;
        return;
    }
    // A watch with no chat wakes its bot in a new chat of that bot.
    let session = if session.is_empty() {
        match no_chat_session(state, &bot).await {
            Ok(s) => s,
            Err(e) => {
                warn!(watch = %watch_id, "mcp watch: no chat for the woken bot: {e}");
                set_wake_result(&watch_id, Some(wake_error_message(&e)), false);
                crate::mcp_wake::finish_async(&state.db, t, Some(e)).await;
                return;
            }
        }
    } else if !session_open(state, &session, &bot).await {
        debug!(watch = %watch_id, "mcp watch: session closed or gone, line only");
        set_wake_result(&watch_id, Some("Chat is closed".to_string()), false);
        crate::mcp_wake::finish_async(&state.db, t, Some("chat closed".into())).await;
        return;
    } else {
        session
    };
    if let Some(why) = cannot_ask(state, &owner, &bot, &session).await {
        set_wake_result(&watch_id, Some(why.to_string()), false);
        crate::mcp_wake::finish_async(&state.db, t, Some(why.into())).await;
        return;
    }
    set_wake_result(&watch_id, None, true);
    let metadata = crate::mcp_wake::turn_metadata(&t);
    let ledger = crate::usage_ledger::LedgerCtx::surface("bot").tenant(None, Some(&owner));
    let turn = crate::usage_ledger::scope(ledger, crate::agent_session_routes::send_bot_turn_marked(&state.db, &session, &bot, &t.text, None, &metadata)).await;
    let error = turn.err();
    if let Some(e) = &error {
        warn!(watch = %watch_id, "mcp watch: woken turn failed: {e}");
        set_wake_result(&watch_id, Some(wake_error_message(e)), false);
    }
    if error.is_none() {
        crate::mcp_event_push::wake_finished(state, &watch_id, &t.batch.server_name, &t.batch.event, t.batch.lines.first().map(String::as_str).unwrap_or("")).await;
    }
    crate::mcp_wake::finish_async(&state.db, t, error).await;
}

/// A new chat of `bot` for a wake of a watch with no chat open.
async fn no_chat_session(state: &Arc<AppState>, bot: &str) -> Result<String, String> {
    let b = bot.to_string();
    let name = blocking(state, move |c| c.query_row("SELECT name FROM agents WHERE id = ?1", params![b], |r| r.get::<_, String>(0)).optional()).await?.unwrap_or_else(|| bot.to_string());
    // A thread of the bot (not its main chat), as the web client's "+ New thread" makes.
    crate::agent_session_routes::create_bot_thread_session(&state.db, bot, &name, "App event", false, None).await
}

/// `mcp_watches.state_reason` of a watch the budget paused (C5).
const BUDGET_REASON: &str = "budget";

/// The budget stopped a watch (C5): it stops running and its row is stored as
/// `paused` with stateReason `budget`, so the stopped row (with Resume) shows
/// after a restart too. Its subscription stays for Resume to reuse; Resume
/// (`store::reactivate`) clears the state.
async fn pause_for_budget(state: &Arc<AppState>, watch_id: &str) {
    let removed = watches().lock().unwrap_or_else(|p| p.into_inner()).remove(watch_id);
    if let Some(e) = removed {
        e.token.cancel();
    }
    let id = watch_id.to_string();
    if let Err(e) = blocking(state, move |c| store::set_state(c, &id, store::PAUSED, Some(BUDGET_REASON))).await {
        warn!(error = %e, watch = %watch_id, "mcp watch store: budget pause failed");
    }
}

/// Store a watch's wake counts on its running entry (the view's
/// `lastWakeCount`, `wakeLimit`, `wakesToday`): `last` is the batch size of the
/// turn that just started (None keeps the earlier one).
async fn refresh_wake_counts(state: &Arc<AppState>, watch_id: &str, last: Option<i64>) {
    let Some(owner) = watches().lock().ok().and_then(|w| w.get(watch_id).map(|e| e.user_id.clone())) else { return };
    let id = watch_id.to_string();
    let counts = blocking(state, move |c| crate::mcp_wake::watch_counts(c, &owner, &id, chrono::Utc::now().timestamp_millis())).await;
    let Ok((limit, today)) = counts else { return };
    let Ok(w) = watches().lock() else { return };
    if let Some(t) = w.get(watch_id).and_then(|e| e.wake.as_ref()) {
        use std::sync::atomic::Ordering::Relaxed;
        t.wake_limit.store(limit, Relaxed);
        t.wakes_today.store(today, Relaxed);
        if let Some(n) = last {
            t.last_wake_count.store(n, Relaxed);
        }
    }
}

/// The budget stopped (or, with `None`, no longer stops) a watch's wakes.
fn set_budget_reached(watch_id: &str, reason: Option<String>) {
    let Ok(w) = watches().lock() else { return };
    if let Some(t) = w.get(watch_id).and_then(|e| e.wake.as_ref()) {
        if let Ok(mut b) = t.budget_reached.lock() {
            *b = reason;
        }
    }
}

/// Record a wake's outcome on its watch: `error` (None clears it) and, when a
/// turn started, `lastWokeAt` (which also clears `budgetReached`).
fn set_wake_result(watch_id: &str, error: Option<String>, woke: bool) {
    let Ok(w) = watches().lock() else { return };
    let Some(t) = w.get(watch_id).and_then(|e| e.wake.as_ref()) else { return };
    if woke {
        if let Ok(mut l) = t.last_woke_at.lock() {
            *l = Some(now());
        }
        if let Ok(mut b) = t.budget_reached.lock() {
            *b = None;
        }
    }
    if let Ok(mut l) = t.last_wake_error.lock() {
        *l = error;
    };
}

/// A refused or failed woken turn, in plain words for the watch row.
fn wake_error_message(e: &str) -> String {
    let lower = e.to_ascii_lowercase();
    if lower.contains("subscription") || lower.contains("human") {
        return "This chat's model can't run on its own (subscription model)".to_string();
    }
    if lower.contains("ended") || lower.contains("archived") {
        return "Chat is closed".to_string();
    }
    let code = e.split(['(', ')']).nth(1).filter(|c| !c.is_empty() && c.len() <= 40).unwrap_or(e);
    format!("Couldn't start: {}", code.chars().take(120).collect::<String>())
}

/// Whether the watched session still takes turns: it still belongs to the
/// watch's bot, and (for a session on this runtime) gizzi still has it and it
/// is neither archived nor ended.
async fn session_open(state: &Arc<AppState>, session_id: &str, bot_id: &str) -> bool {
    if crate::mcp_user_proxy::session_bot(state, session_id).await.as_deref() != Some(bot_id) {
        return false;
    }
    if crate::placement::session_target(&state.db, session_id).is_some() {
        return true;
    }
    let url = format!("{}/v1/session/{}", crate::agent_session_routes::gizzi_base(), urlencoding::encode(session_id));
    let client = crate::agent_session_routes::gizzi_client(&axum::http::HeaderMap::new());
    let Ok(res) = client.get(url).timeout(Duration::from_secs(10)).send().await else { return false };
    if !res.status().is_success() {
        return false;
    }
    let Ok(info) = res.json::<Value>().await else { return false };
    info.pointer("/time/archived").is_none_or(Value::is_null) && info.get("ended").is_none_or(Value::is_null)
}

/// Stop a watch the user owns. `None` when it did not exist; otherwise the
/// subscription the watch created, if any, for the caller to remove.
fn stop_watch(user_id: &str, id: &str) -> Option<Option<String>> {
    let Ok(mut w) = watches().lock() else { return None };
    if !w.get(id).is_some_and(|e| e.user_id == user_id) {
        return None;
    }
    let e = w.remove(id)?;
    e.token.cancel();
    let owned = e.wake.and_then(|t| t.owned_subscription);
    // Another webhook watch still on the same subscription keeps it.
    let shared = owned.as_ref().is_some_and(|sid| w.values().any(|o| o.wake.as_ref().and_then(|t| t.owned_subscription.as_ref()) == Some(sid)));
    Some(owned.filter(|_| !shared))
}

// ---- shared connector sessions and streams (MCP Events step 4.2)

/// Most `events/stream` streams one connector session carries. A watch past
/// it polls instead (4.1's client does not enforce a cap; this does).
pub(crate) const MAX_STREAMS_PER_CONNECTOR: usize = 4;
/// Longest a stream watch waits for the next item before it hands the poll
/// loop an empty batch (so the loop checks its lease and cancellation).
const STREAM_WAIT: Duration = Duration::from_secs(60);
/// Most stream items handed over in one batch.
const STREAM_BATCH: usize = 100;

/// `(user, connector)`.
type PoolKey = (String, String);

struct Pooled<C> {
    client: C,
    /// Bumped each time the key gets a new session, so a holder of an old
    /// one can neither release nor drop the new one.
    gen: u64,
    users: usize,
    streams: usize,
}

/// One client session per `(user, connector)`, shared by every watch on that
/// connector (poll and stream), with a count of the streams it carries.
pub(crate) struct SessionPool<C: Clone> {
    inner: tokio::sync::Mutex<(u64, HashMap<PoolKey, Pooled<C>>)>,
}

impl<C: Clone> SessionPool<C> {
    pub(crate) fn new() -> Self {
        SessionPool { inner: tokio::sync::Mutex::new((0, HashMap::new())) }
    }

    /// The shared session for `key` and its generation, opened with `open`
    /// when there is none. Pair every acquire with [`Self::release`].
    pub(crate) async fn acquire<F, Fut>(&self, key: &PoolKey, open: F) -> Result<(C, u64), String>
    where
        F: FnOnce() -> Fut,
        Fut: std::future::Future<Output = Result<C, String>>,
    {
        let mut g = self.inner.lock().await;
        if let Some(p) = g.1.get_mut(key) {
            p.users += 1;
            return Ok((p.client.clone(), p.gen));
        }
        // Opened under the lock, so two watches never open two sessions.
        let client = open().await?;
        g.0 += 1;
        let gen = g.0;
        g.1.insert(key.clone(), Pooled { client: client.clone(), gen, users: 1, streams: 0 });
        Ok((client, gen))
    }

    /// One holder is done. Returns the session to close when it was the last.
    pub(crate) async fn release(&self, key: &PoolKey, gen: u64) -> Option<C> {
        let mut g = self.inner.lock().await;
        let p = g.1.get_mut(key).filter(|p| p.gen == gen)?;
        p.users = p.users.saturating_sub(1);
        if p.users == 0 && p.streams == 0 {
            return g.1.remove(key).map(|p| p.client);
        }
        None
    }

    /// The session failed: the next acquire opens a fresh one. Returns the
    /// failed session to close. Other holders find out on their next call.
    pub(crate) async fn invalidate(&self, key: &PoolKey, gen: u64) -> Option<C> {
        let mut g = self.inner.lock().await;
        if g.1.get(key).is_some_and(|p| p.gen == gen) {
            return g.1.remove(key).map(|p| p.client);
        }
        None
    }

    /// Room for one more stream on this session? Takes a slot when there is.
    pub(crate) async fn try_stream(&self, key: &PoolKey, gen: u64) -> bool {
        let mut g = self.inner.lock().await;
        match g.1.get_mut(key).filter(|p| p.gen == gen) {
            Some(p) if p.streams < MAX_STREAMS_PER_CONNECTOR => {
                p.streams += 1;
                true
            }
            _ => false,
        }
    }

    /// A stream on this session ended: its slot is free again.
    pub(crate) async fn end_stream(&self, key: &PoolKey, gen: u64) {
        let mut g = self.inner.lock().await;
        if let Some(p) = g.1.get_mut(key).filter(|p| p.gen == gen) {
            p.streams = p.streams.saturating_sub(1);
        }
    }

    #[cfg(test)]
    pub(crate) async fn counts(&self, key: &PoolKey) -> Option<(usize, usize)> {
        self.inner.lock().await.1.get(key).map(|p| (p.users, p.streams))
    }
}

fn session_pool() -> &'static SessionPool<McpClient> {
    static P: OnceLock<SessionPool<McpClient>> = OnceLock::new();
    P.get_or_init(SessionPool::new)
}

/// How a watch takes its events from a connector: a stream while the server
/// offers push and the session has a free stream slot, else polling.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Delivery {
    Stream,
    Poll,
}

/// Whether the event definition lists push (`events/stream`) delivery.
pub(crate) fn offers_push(def: Option<&Value>) -> bool {
    def.and_then(|d| d.get("delivery")).and_then(Value::as_array).is_some_and(|d| d.iter().any(|m| m.as_str() == Some("push")))
}

/// Stream when push is offered and a stream slot is free on the shared
/// session; the fifth stream on a connector polls.
pub(crate) async fn choose_delivery<C: Clone>(pool: &SessionPool<C>, key: &PoolKey, gen: u64, push: bool) -> Delivery {
    if push && pool.try_stream(key, gen).await {
        Delivery::Stream
    } else {
        Delivery::Poll
    }
}

/// What one batch read from an [`mcp_client::EventStream`] gave.
enum StreamRead {
    Batch(PollBatch),
    /// The stream ended (`Terminated`, `GaveUp`, closed); `fresh` = reopen it
    /// on a fresh client (GaveUp), `push_gone` = the server no longer streams
    /// this event (Unsupported), so poll from now on.
    Ended { reason: String, fresh: bool, push_gone: bool },
}

/// Wait up to [`STREAM_WAIT`] for stream items, then take what else is ready.
async fn read_stream(stream: &mut mcp_client::EventStream) -> StreamRead {
    use futures::FutureExt;
    use mcp_client::EventStreamItem as I;
    let mut events = Vec::new();
    let mut truncated = false;
    let first = match tokio::time::timeout(STREAM_WAIT, stream.next()).await {
        Ok(item) => item,
        // Quiet: an empty batch keeps the loop checking its lease.
        Err(_) => return StreamRead::Batch(PollBatch { events, cursor: stream.cursor(), next_poll_ms: STREAM_POLL_MS, truncated }),
    };
    let mut next = first;
    loop {
        match next {
            None => return StreamRead::Ended { reason: "stream closed".into(), fresh: true, push_gone: false },
            Some(I::Event(e)) => events.push(e),
            Some(I::Active { truncated: t, .. }) => truncated |= t,
            Some(I::Heartbeat { .. }) | Some(I::Reconnecting { .. }) => {}
            Some(I::Error { code, message, .. }) => debug!(code, "mcp events: stream error: {message}"),
            Some(I::Terminated { kind, message, .. }) => {
                let push_gone = matches!(kind, Some(mcp_protocol::events::EventErrorKind::Unsupported));
                return StreamRead::Ended { reason: format!("stream terminated: {message}"), fresh: false, push_gone };
            }
            Some(I::GaveUp { reason }) => return StreamRead::Ended { reason: format!("stream gave up: {reason}"), fresh: true, push_gone: false },
        }
        if events.len() >= STREAM_BATCH {
            break;
        }
        match stream.next().now_or_never() {
            Some(item) => next = item,
            None => break,
        }
    }
    StreamRead::Batch(PollBatch { events, cursor: stream.cursor(), next_poll_ms: STREAM_POLL_MS, truncated })
}

/// The real poller: the connector's shared session (one per user and
/// connector), streaming when the server offers `events/stream` and a slot
/// is free (max [`MAX_STREAMS_PER_CONNECTOR`]), polling otherwise. A stream
/// that gives up is reopened on a fresh client from the last cursor.
struct ConnectorPoller {
    state: Arc<AppState>,
    ctx: Ctx,
    user: String,
    connector_id: String,
    event: String,
    arguments: Value,
    /// Sent as `maxAgeMs` only when the caller asked for it.
    max_age_ms: Option<u64>,
    /// The shared session this watch holds, with its pool generation.
    held: Option<(McpClient, u64)>,
    /// The open stream, holding one of the session's stream slots.
    stream: Option<mcp_client::EventStream>,
    /// Whether the event is offered by push; `None` until first checked.
    push: Option<bool>,
}

impl ConnectorPoller {
    fn new(state: &Arc<AppState>, ctx: &Ctx, row: &WatchRow, max_age_ms: Option<u64>) -> Self {
        ConnectorPoller {
            state: state.clone(),
            ctx: ctx.clone(),
            user: row.user_id.clone(),
            connector_id: row.connector_id.clone(),
            event: row.event.clone(),
            arguments: row.arguments.clone(),
            max_age_ms,
            held: None,
            stream: None,
            push: None,
        }
    }

    fn key(&self) -> PoolKey {
        (self.user.clone(), self.connector_id.clone())
    }

    /// Drop the stream (freeing its slot) and the session; `broken` = the
    /// session failed, so the next call opens a fresh one.
    async fn let_go(&mut self, broken: bool) {
        let key = self.key();
        let Some((_, gen)) = self.held.take() else { return };
        if self.stream.take().is_some() {
            session_pool().end_stream(&key, gen).await;
        }
        let spare = if broken { session_pool().invalidate(&key, gen).await } else { session_pool().release(&key, gen).await };
        if let Some(c) = spare {
            mcp_apps::close_session(c).await;
        }
    }
}

#[async_trait]
impl EventPoller for ConnectorPoller {
    async fn poll(&mut self, cursor: Option<&str>) -> Result<PollBatch, String> {
        let key = self.key();
        if self.held.is_none() {
            let (state, ctx, user, cid) = (self.state.clone(), self.ctx.clone(), self.user.clone(), self.connector_id.clone());
            let held = session_pool().acquire(&key, || async move { session(&state, &ctx, &user, &cid).await.map(|(_, c)| c).map_err(|f| f.message) }).await?;
            self.held = Some(held);
        }
        let (client, gen) = self.held.clone().expect("held above");
        if self.push.is_none() {
            let push = match connector_events(&self.state, &self.ctx, &self.user, &self.connector_id).await {
                Ok((true, defs)) => client.supports_events() && offers_push(defs.iter().find(|d| d.get("name").and_then(Value::as_str) == Some(self.event.as_str()))),
                _ => false,
            };
            self.push = Some(push);
        }
        if self.stream.is_none() && choose_delivery(session_pool(), &key, gen, self.push == Some(true)).await == Delivery::Stream {
            let config = mcp_client::EventStreamConfig { max_age_ms: if cursor.is_none() { self.max_age_ms } else { None }, ..Default::default() };
            self.stream = Some(client.events_stream(&self.event, self.arguments.clone(), cursor.map(String::from), config));
        }
        if let Some(stream) = self.stream.as_mut() {
            return match read_stream(stream).await {
                StreamRead::Batch(b) => Ok(b),
                StreamRead::Ended { reason, fresh, push_gone } => {
                    if push_gone {
                        self.push = Some(false);
                    }
                    if self.stream.take().is_some() {
                        session_pool().end_stream(&key, gen).await;
                    }
                    if fresh {
                        // GaveUp: the next call reopens it on a fresh client.
                        self.let_go(true).await;
                    }
                    Err(reason)
                }
            };
        }
        let r = client.poll_events_max_age(&self.event, &self.arguments, cursor, self.max_age_ms).await;
        match r {
            Ok(b) => Ok(b),
            Err(e) => {
                self.let_go(true).await;
                Err(e.to_string())
            }
        }
    }
    async fn close(&mut self) {
        self.let_go(false).await;
    }
}

/// The Allternit source (C13): the owner ledger read from a cursor, no MCP
/// server ([`crate::mcp_events_overview::events_after`]).
struct AllternitPoller {
    db: DbHandle,
    owner: String,
    event: String,
}

#[async_trait]
impl EventPoller for AllternitPoller {
    async fn poll(&mut self, cursor: Option<&str>) -> Result<PollBatch, String> {
        let (db, owner, event, cursor) = (self.db.clone(), self.owner.clone(), self.event.clone(), cursor.map(String::from));
        let (events, next) = tokio::task::spawn_blocking(move || db.connect().and_then(|c| crate::mcp_events_overview::events_after(&c, &owner, &event, cursor.as_deref())))
            .await
            .map_err(|e| e.to_string())?
            .map_err(|e| e.to_string())?;
        Ok(PollBatch { events, cursor: Some(next), next_poll_ms: crate::mcp_events_overview::ALLTERNIT_POLL_MS, truncated: false })
    }
}

#[derive(Deserialize)]
struct WatchRequest {
    server: String,
    event: String,
    /// The watching chat; empty = a watch with no chat open (C5/C6): it
    /// wakes `bot_id`, or with no bot just notifies (push and feed).
    #[serde(default)]
    session_id: String,
    /// The bot a watch wakes: needed for a webhook watch with no chat; in a
    /// chat it defaults to the chat's bot.
    #[serde(default, alias = "botId")]
    bot_id: Option<String>,
    #[serde(default = "empty_object")]
    arguments: Value,
    /// `"poll"` (default) or `"webhook"`.
    #[serde(default)]
    delivery: Option<String>,
    /// Webhook watches: added after the event line in each woken turn.
    #[serde(default)]
    instruction: Option<String>,
    /// Poll watches: sent to the server as `maxAgeMs` when given.
    #[serde(default, alias = "maxAgeMs")]
    max_age_ms: Option<u64>,
    /// C8 filters: an event must pass every one to wake the watch (max 8).
    #[serde(default)]
    when: Vec<crate::mcp_wake::WhenFilter>,
    /// C8 digest window: 0 (off) or 300 to 86400 seconds.
    #[serde(default, rename = "digestWindowSeconds", alias = "digest_window_seconds")]
    digest_window_seconds: u32,
}

/// The C8 part of a watch request, as the row stores it: the `when` filters
/// as JSON (none when empty) and the digest window, checked like a rule's.
fn watch_filters(when: &[crate::mcp_wake::WhenFilter], digest_window_seconds: u32) -> Result<Option<String>, String> {
    crate::mcp_wake::validate_when(when)?;
    crate::mcp_wake::validate_digest_window(digest_window_seconds)?;
    Ok((!when.is_empty()).then(|| serde_json::to_string(when).unwrap_or_default()))
}

/// `POST /api/v1/mcp/watches {server, event, session_id, bot_id?}` →
/// `{watch_id}`. Posting the same (server, event, arguments, session) again
/// returns the same id and renews its lease. An empty `session_id` is a
/// watch with no chat open: it wakes `bot_id` in a new chat of that bot, or
/// with no bot only notifies. Connector `allternit` is Allternit's own
/// events, read from the owner ledger (C13).
async fn watch_start_h(State(state): State<Arc<AppState>>, Extension(ctx): Extension<Ctx>, Extension(user): Extension<AuthUser>, Json(req): Json<WatchRequest>) -> Response {
    if req.server.is_empty() || req.event.is_empty() {
        return err(StatusCode::BAD_REQUEST, "bad_request", "server and event are required");
    }
    if !req.arguments.is_object() {
        return err(StatusCode::BAD_REQUEST, "bad_request", "arguments must be an object");
    }
    let when_json = match watch_filters(&req.when, req.digest_window_seconds) {
        Ok(w) => w,
        Err(m) => return err(StatusCode::BAD_REQUEST, "bad_request", &m),
    };
    let mut webhook = match req.delivery.as_deref() {
        None | Some("poll") => false,
        Some("webhook") => true,
        Some(_) => return err(StatusCode::BAD_REQUEST, "bad_request", "delivery must be poll or webhook"),
    };
    if let Some(r) = compute_required(&state) {
        return r;
    }
    let no_chat = req.session_id.is_empty();
    let bot_id = match req.bot_id.as_deref().map(str::trim).filter(|b| !b.is_empty()) {
        Some(b) => {
            if !crate::bot_event_routes::verify_bot_ownership(&state, &user.user_id, b).await {
                return err(StatusCode::NOT_FOUND, "bot_not_found", "bot not found");
            }
            Some(b.to_string())
        }
        None if no_chat => None,
        None => crate::mcp_user_proxy::session_bot(&state, &req.session_id).await,
    };
    {
        let w = watches().lock().unwrap_or_else(|p| p.into_inner());
        let wanted = if webhook { "webhook" } else { "poll" };
        if let Some(e) = w.values().find(|e| {
            e.user_id == user.user_id && e.server == req.server && e.event == req.event && e.session_id == req.session_id && e.delivery == wanted && ev::canonical_json(&e.arguments) == ev::canonical_json(&req.arguments)
        }) {
            renew_lease(e);
            return Json(json!({ "watch_id": e.id })).into_response();
        }
        if w.values().filter(|e| e.user_id == user.user_id).count() >= MAX_WATCHES_PER_USER {
            return err(StatusCode::TOO_MANY_REQUESTS, "too_many_watches", "stop a watch before starting another");
        }
    }
    let modes: Vec<String> = match connector_events(&state, &ctx, &user.user_id, &req.server).await {
        Ok((true, events)) => {
            let def = events.iter().find(|e| e.get("name").and_then(Value::as_str) == Some(req.event.as_str()));
            let Some(def) = def else { return err(StatusCode::NOT_FOUND, "event_not_found", "the server has no such event") };
            // No list = every mode (older servers).
            def.get("delivery").and_then(Value::as_array).map_or_else(|| vec!["poll".into(), "webhook".into(), "push".into()], |d| d.iter().filter_map(|m| m.as_str().map(String::from)).collect())
        }
        Ok((false, _)) => return err(StatusCode::UNPROCESSABLE_ENTITY, "unsupported", "the server has no events"),
        Err(f) if f.reason == "connector_not_found" => return err(StatusCode::NOT_FOUND, "connector_not_found", "connector not found"),
        Err(f) => return err(StatusCode::BAD_GATEWAY, &f.reason, &f.message),
    };
    let offers = |m: &str| modes.iter().any(|x| x == m);
    // A stream is polling with the server pushing; a watch that polls can take either.
    let pollable = offers("poll") || offers("push");
    if webhook && bot_id.is_none() {
        // No bot to wake: "just notify me" runs as a polling watch; in a chat,
        // the chat needs a bot.
        if !no_chat {
            return err(StatusCode::UNPROCESSABLE_ENTITY, "no_bot", "this session has no bot to wake");
        }
        if !pollable {
            return err(StatusCode::UNPROCESSABLE_ENTITY, "no_bot", "pick a bot to wake: this app only sends this event by webhook");
        }
        webhook = false;
    }
    if webhook && !offers("webhook") {
        return err(StatusCode::UNPROCESSABLE_ENTITY, "webhook_unsupported", "this event is not offered by webhook");
    }
    if !webhook && !pollable {
        return err(StatusCode::UNPROCESSABLE_ENTITY, "poll_unsupported", "this event is only offered by webhook");
    }
    // The Allternit source has no app to call it: its watches read the ledger.
    if req.server == ALLTERNIT_SOURCE {
        webhook = false;
    }
    if webhook {
        let bot_id = bot_id.expect("checked above");
        // A subscription the user already had stays when this watch stops.
        let existing = rows_where(&state, "user_id = ?1 AND connector_id = ?2 AND name = ?3", vec![user.user_id.clone(), req.server.clone(), req.event.clone()])
            .await
            .unwrap_or_default()
            .into_iter()
            .filter(|r| ev::canonical_json(&r.arguments) == ev::canonical_json(&req.arguments))
            .map(|r| r.id)
            .collect::<Vec<_>>();
        let sub = SubscribeRequest { name: req.event.clone(), arguments: req.arguments.clone(), bot_id: bot_id.clone(), execution_mode: None, automation: None };
        let row = match subscribe(&state, &ctx, &user.user_id, &req.server, sub).await {
            Ok(row) => row,
            Err(r) => {
                return match r {
                    Refused::BadRequest(m) => err(StatusCode::BAD_REQUEST, "bad_request", &m),
                    Refused::NotFound(c) => err(StatusCode::NOT_FOUND, c, "not found"),
                }
            }
        };
        let owned = (!existing.contains(&row.id)).then(|| row.id.clone());
        let name = server_name(&state, &user.user_id, &req.server).await;
        let mut stored = WatchRow::new(&new_watch_id(), &user.user_id, &req.server, &req.event, &req.arguments, &req.session_id, Some(bot_id.as_str()), "webhook", req.instruction.as_deref(), lease_deadline());
        stored.subscription_id = owned.clone();
        stored.when_json = when_json.clone();
        stored.digest_window_seconds = req.digest_window_seconds;
        persist(&state, &stored).await;
        let (when_json, digest) = (stored.when_json.clone(), stored.digest_window_seconds);
        let id = register_webhook_watch_when(stored.id, Some(state.db.clone()), &user.user_id, &req.server, &req.event, req.arguments, &req.session_id, &bot_id, &name, req.instruction, owned, when_json, digest);
        return Json(json!({ "watch_id": id })).into_response();
    }
    // A polling (or streaming) watch wakes its bot like a webhook watch does.
    // A chat with no bot still gets the lines.
    let mut row = WatchRow::new(&new_watch_id(), &user.user_id, &req.server, &req.event, &req.arguments, &req.session_id, bot_id.as_deref(), "poll", req.instruction.as_deref(), lease_deadline());
    row.when_json = when_json;
    row.digest_window_seconds = req.digest_window_seconds;
    persist(&state, &row).await;
    let id = start_poll_row(&state, &ctx, &row, req.max_age_ms, WATCH_LEASE).await;
    Json(json!({ "watch_id": id })).into_response()
}

/// Hand a polled event to the bot the user chose for this event (the same
/// path a webhook delivery takes). No active subscription = nobody to wake;
/// the watch still counts the event.
async fn wake_from_poll(state: &Arc<AppState>, owner: &str, connector_id: &str, event_name: &str, mut event: Value) {
    let rows = rows_where(state, "user_id = ?1 AND connector_id = ?2 AND name = ?3 AND status = 'active'", vec![owner.to_string(), connector_id.to_string(), event_name.to_string()])
        .await
        .unwrap_or_default();
    let Some(row) = rows.first() else { return };
    if event.get("name").is_none() {
        event["name"] = json!(event_name);
    }
    let body = json!({ "subscriptionKey": row.id, "event": event });
    if let Err(e) = ingest(state, owner, &body).await {
        warn!("mcp events: polled event not delivered: {e}");
    }
}

/// `DELETE /api/v1/mcp/watches/:id` → 204 (404 when not the caller's).
/// Stopping a webhook watch also removes the subscription it created
/// (`events/unsubscribe` at the app, removal at the cloud).
/// A lapsed or paused watch (stored, not running) is ended the same way.
async fn watch_stop_h(State(state): State<Arc<AppState>>, Extension(ctx): Extension<Ctx>, Extension(user): Extension<AuthUser>, Path(id): Path<String>) -> Response {
    let owned = match stop_watch(&user.user_id, &id) {
        Some(owned) => owned,
        None => {
            let (uid, wid) = (user.user_id.clone(), id.clone());
            let Some(stored) = blocking(&state, move |c| store::get(c, &wid)).await.ok().flatten().filter(|r| r.user_id == uid && r.state != store::ENDED) else {
                return err(StatusCode::NOT_FOUND, "watch_not_found", "watch not found");
            };
            // The subscription the watch created, unless a running watch shares it.
            let w = watches().lock().unwrap_or_else(|p| p.into_inner());
            let owned = stored.subscription_id.filter(|sid| !w.values().any(|o| o.wake.as_ref().and_then(|t| t.owned_subscription.as_ref()) == Some(sid)));
            drop(w);
            owned
        }
    };
    let wid = id.clone();
    if let Err(e) = blocking(&state, move |c| store::set_state(c, &wid, store::ENDED, Some(store::STOPPED))).await {
        warn!(error = %e, watch = %id, "mcp watch store: end failed");
    }
    // A stopped watch wakes nothing more: drop its open batch.
    crate::mcp_wake::forget_watch(&state.db, &id).await;
    if let Some(sid) = owned {
        if let Ok(Some(row)) = get_row(&state, &sid).await.map(|r| r.filter(|r| r.user_id == user.user_id)) {
            unsubscribe(&state, &ctx, &row).await;
        }
    }
    StatusCode::NO_CONTENT.into_response()
}

/// `POST /api/v1/mcp/watches/:id/resume` → `{watch_id, watch}` (C4). A
/// lapsed or paused watch starts again from its stored cursor (poll:
/// `maxAgeMs` = min(age of the cursor, 24 h)) with a fresh lease; a running
/// watch just gets a fresh lease. 404 when not the caller's, 409
/// `not_resumable` for an ended watch, 409 `compute_required` on a runtime
/// that is not the owner's computer (P16).
async fn watch_resume_h(State(state): State<Arc<AppState>>, Extension(ctx): Extension<Ctx>, Extension(user): Extension<AuthUser>, Path(id): Path<String>) -> Response {
    if let Some(r) = compute_required(&state) {
        return r;
    }
    {
        let w = watches().lock().unwrap_or_else(|p| p.into_inner());
        if let Some(e) = w.get(&id).filter(|e| e.user_id == user.user_id) {
            renew_lease(e);
            return Json(json!({ "watch_id": e.id, "watch": e.view() })).into_response();
        }
        if w.values().filter(|e| e.user_id == user.user_id).count() >= MAX_WATCHES_PER_USER {
            return err(StatusCode::TOO_MANY_REQUESTS, "too_many_watches", "stop a watch before starting another");
        }
    }
    let wid = id.clone();
    let mut row = match blocking(&state, move |c| store::get(c, &wid)).await {
        Ok(Some(row)) if row.user_id == user.user_id => row,
        Ok(_) => return err(StatusCode::NOT_FOUND, "watch_not_found", "watch not found"),
        Err(e) => return err(StatusCode::INTERNAL_SERVER_ERROR, "store_error", &e),
    };
    if row.state == store::ENDED {
        return err(StatusCode::CONFLICT, "not_resumable", "this watch has ended; start a new one");
    }
    if row.delivery == "webhook" {
        if let Err(r) = ensure_subscription(&state, &ctx, &mut row).await {
            return r;
        }
    }
    let (wid, until) = (row.id.clone(), lease_deadline());
    if let Err(e) = blocking(&state, move |c| store::reactivate(c, &wid, until)).await {
        return err(StatusCode::INTERNAL_SERVER_ERROR, "store_error", &e);
    }
    if !attach_row(&state, &ctx, &row, WATCH_LEASE).await {
        let wid = row.id.clone();
        store::spawn_write(&state.db, "lapse", move |c| store::set_state(c, &wid, store::LAPSED, Some(store::RESTART)));
        return err(StatusCode::UNPROCESSABLE_ENTITY, "no_bot", "this session has no bot to wake");
    }
    let view = watches().lock().unwrap_or_else(|p| p.into_inner()).get(&row.id).map(WatchEntry::view);
    Json(json!({ "watch_id": row.id, "watch": view })).into_response()
}

/// Resume of a webhook row: keep its stored subscription while it is still
/// active, otherwise subscribe again and store the one this watch now owns
/// (none when the user already had a matching subscription).
async fn ensure_subscription(state: &Arc<AppState>, ctx: &Ctx, row: &mut WatchRow) -> Result<(), Response> {
    let Some(bot_id) = row.bot_id.clone() else { return Ok(()) };
    if let Some(sid) = row.subscription_id.clone() {
        if let Ok(Some(sub)) = get_row(state, &sid).await {
            if sub.user_id == row.user_id && sub.status == "active" {
                return Ok(());
            }
        }
    }
    let existing = rows_where(state, "user_id = ?1 AND connector_id = ?2 AND name = ?3", vec![row.user_id.clone(), row.connector_id.clone(), row.event.clone()])
        .await
        .unwrap_or_default()
        .into_iter()
        .filter(|r| r.status == "active" && ev::canonical_json(&r.arguments) == ev::canonical_json(&row.arguments))
        .map(|r| r.id)
        .collect::<Vec<_>>();
    let req = SubscribeRequest { name: row.event.clone(), arguments: row.arguments.clone(), bot_id, execution_mode: None, automation: None };
    let sub = subscribe(state, ctx, &row.user_id, &row.connector_id, req).await.map_err(|r| match r {
        Refused::BadRequest(m) => err(StatusCode::BAD_REQUEST, "bad_request", &m),
        Refused::NotFound(c) => err(StatusCode::NOT_FOUND, c, "not found"),
    })?;
    row.subscription_id = (!existing.contains(&sub.id)).then_some(sub.id);
    let (wid, sid) = (row.id.clone(), row.subscription_id.clone());
    if let Err(e) = blocking(state, move |c| store::set_subscription(c, &wid, sid.as_deref())).await {
        warn!(error = %e, watch = %row.id, "mcp watch store: subscription write failed");
    }
    Ok(())
}

#[derive(Deserialize)]
struct LinesQuery {
    #[serde(default)]
    after: u64,
}

/// `GET /api/v1/mcp/watches/:id/lines?after=<n>` → `{lines: [{n, at, text}], next}`.
async fn watch_lines_h(Extension(user): Extension<AuthUser>, Path(id): Path<String>, axum::extract::Query(q): axum::extract::Query<LinesQuery>) -> Response {
    let w = watches().lock().unwrap_or_else(|p| p.into_inner());
    let Some(e) = w.get(&id).filter(|e| e.user_id == user.user_id) else {
        return err(StatusCode::NOT_FOUND, "watch_not_found", "watch not found");
    };
    Json(lines_after(&e.lines, q.after)).into_response()
}

fn lines_after(ring: &Mutex<LineRing>, after: u64) -> Value {
    let l = ring.lock().unwrap_or_else(|p| p.into_inner());
    let lines: Vec<Value> = l.buf.iter().filter(|(n, _, _)| *n > after).map(|(n, at, text)| json!({ "n": n, "at": at, "text": text })).collect();
    json!({ "lines": lines, "next": l.total })
}

#[derive(Deserialize)]
struct WatchQuery {
    session_id: Option<String>,
}

/// `GET /api/v1/mcp/watches?session_id=` → `{watches: [...]}`: the running
/// watches, then the stored ones that can be resumed (lapsed or paused, with
/// `state`, `stateReason` and `resumable: true`).
async fn watches_list_h(State(state): State<Arc<AppState>>, Extension(user): Extension<AuthUser>, axum::extract::Query(q): axum::extract::Query<WatchQuery>) -> Response {
    Json(json!({ "watches": watch_views(&state, &user.user_id, q.session_id.as_deref()).await })).into_response()
}

/// `user`'s watches as the UI reads them: running first (oldest first), then
/// the stored ones that can be resumed. `session` narrows to one chat.
pub(crate) async fn watch_views(state: &Arc<AppState>, user: &str, session: Option<&str>) -> Vec<Value> {
    let (mut views, live): (Vec<Value>, std::collections::HashSet<String>) = {
        let w = watches().lock().unwrap_or_else(|p| p.into_inner());
        let mut list: Vec<&WatchEntry> = w.values().filter(|e| e.user_id == user && session.map_or(true, |s| e.session_id == s)).collect();
        list.sort_by(|a, b| a.started_at.cmp(&b.started_at).then(a.id.cmp(&b.id)));
        (list.iter().map(|e| e.view()).collect(), list.iter().map(|e| e.id.clone()).collect())
    };
    let (uid, sid) = (user.to_string(), session.map(String::from));
    let stored = blocking(state, move |c| store::resumable_for(c, &uid, sid.as_deref())).await.unwrap_or_default();
    views.extend(stored.iter().filter(|r| !live.contains(&r.id)).map(WatchRow::view));
    let owner = user.to_string();
    let base = views.clone();
    let filled = blocking(state, move |c| {
        let now = chrono::Utc::now().timestamp_millis();
        for v in views.iter_mut() {
            let Some(id) = v["watchId"].as_str().map(str::to_string) else { continue };
            let (limit, today) = crate::mcp_wake::watch_counts(c, &owner, &id, now)?;
            v["wakeLimit"] = json!(limit);
            v["wakesToday"] = json!(today);
            if v["lastWakeCount"].is_null() {
                v["lastWakeCount"] = json!(crate::mcp_wake::last_wake_count(c, &id)?);
            }
            if v["budgetReached"].is_null() && v["stateReason"] == "budget" {
                v["budgetReached"] = json!(crate::mcp_wake::budget_reached_kind(c, &owner, &id, now)?);
            }
        }
        Ok(views)
    })
    .await;
    filled.unwrap_or(base)
}

/// The latest lines of `user`'s running watches, for the overview's `recent`
/// (`{at, connectorId, event, text, watchId}`).
pub(crate) fn recent_watch_lines(user: &str) -> Vec<Value> {
    let w = watches().lock().unwrap_or_else(|p| p.into_inner());
    let mut out = Vec::new();
    for e in w.values().filter(|e| e.user_id == user) {
        let l = e.lines.lock().unwrap_or_else(|p| p.into_inner());
        out.extend(l.buf.iter().rev().take(crate::mcp_events_overview::RECENT_MAX).map(|(n, at, text)| {
            // `eventId` is only for `merge_recent`'s de-duplication; it is not in the shape.
            json!({ "at": at, "connectorId": e.server, "event": e.event, "text": text, "watchId": e.id, "subscriptionId": null, "eventId": l.event_id_of(*n) })
        }));
    }
    out
}

/// `user`'s subscriptions that have not ended, newest first, in their view shape.
pub(crate) fn subscription_views(c: &rusqlite::Connection, user: &str) -> rusqlite::Result<Vec<Value>> {
    let mut stmt = c.prepare(&format!("SELECT {COLS} FROM mcp_event_subscriptions WHERE user_id = ?1 AND status <> 'ended' ORDER BY created_at DESC, id"))?;
    let rows = stmt.query_map(params![user], read_row)?.collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows.iter().map(SubRow::view).collect())
}

/// The line text of a received event (`data.line`, `message` or `text`), if any.
pub(crate) fn event_text(payload: &Value) -> Option<String> {
    let data = payload.get("data")?;
    ["line", "message", "text"].iter().find_map(|k| data.get(*k).and_then(Value::as_str)).map(|t| t.chars().take(LINE_CHARS).collect())
}

/// Reauth (C10): retry now every subscription `user` has on `connector_id`
/// that needs sign-in or failed, with a fresh secret. Returns the connector's
/// subscriptions as they are afterwards.
pub(crate) async fn retry_connector(state: &Arc<AppState>, ctx: &Ctx, user: &str, connector_id: &str) -> Vec<Value> {
    let stuck = rows_where(state, "user_id = ?1 AND connector_id = ?2 AND status IN ('needs_reauth', 'error')", vec![user.to_string(), connector_id.to_string()]).await.unwrap_or_default();
    for row in &stuck {
        activate(state, ctx, &row.id, &new_secret()).await;
    }
    forget_list(state, user, connector_id);
    rows_where(state, "user_id = ?1 AND connector_id = ?2 AND status <> 'ended'", vec![user.to_string(), connector_id.to_string()])
        .await
        .unwrap_or_default()
        .iter()
        .map(SubRow::view)
        .collect()
}

// ---------------------------------------------------------------- wake limits (C5, decision B)

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct WakeLimitsBody {
    #[serde(default)]
    per_watch_per_day: Option<i64>,
    #[serde(default)]
    per_user_per_day: Option<i64>,
    #[serde(default)]
    spend_per_day_usd: Option<f64>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct WatchWakeLimitBody {
    per_day: i64,
}

/// A body that does not parse (unknown field, wrong type) or fails validation.
fn invalid(message: &str) -> Response {
    err(StatusCode::UNPROCESSABLE_ENTITY, "invalid", message)
}

/// `GET /api/v1/mcp/wake-limits` → `{perWatchPerDay, perUserPerDay, spendPerDayUsd}`
/// for the caller (defaults 20, 60 and 1.0 until edited).
async fn wake_limits_get_h(State(state): State<Arc<AppState>>, Extension(user): Extension<AuthUser>) -> Response {
    let uid = user.user_id.clone();
    match blocking(&state, move |c| crate::mcp_wake::user_limits(c, &uid)).await {
        Ok(l) => Json(l.view()).into_response(),
        Err(e) => err(StatusCode::INTERNAL_SERVER_ERROR, "store_error", &e),
    }
}

/// `PUT /api/v1/mcp/wake-limits {perWatchPerDay?, perUserPerDay?, spendPerDayUsd?}`
/// → the caller's limits after the edit. Fields left out keep their value.
/// Per-day counts are whole numbers 1..=1000; spend is 0..=10000 USD (0 = no
/// event wake runs). Unknown fields or bad values → 422.
async fn wake_limits_put_h(State(state): State<Arc<AppState>>, Extension(user): Extension<AuthUser>, Json(body): Json<Value>) -> Response {
    let b: WakeLimitsBody = match serde_json::from_value(body) {
        Ok(b) => b,
        Err(e) => return invalid(&e.to_string()),
    };
    let uid = user.user_id.clone();
    let r = blocking(&state, move |c| Ok(crate::mcp_wake::set_user_limits(c, &uid, b.per_watch_per_day, b.per_user_per_day, b.spend_per_day_usd))).await;
    match r {
        Ok(Ok(l)) => Json(l.view()).into_response(),
        Ok(Err(m)) => invalid(&m),
        Err(e) => err(StatusCode::INTERNAL_SERVER_ERROR, "store_error", &e),
    }
}

/// `PUT /api/v1/mcp/watches/:id/wake-limit {perDay}` → `{watchId, perDay}`:
/// this watch's wakes per day (1..=1000). 404 when the watch is not the
/// caller's (running or stored, not ended); bad body → 422.
async fn watch_wake_limit_h(State(state): State<Arc<AppState>>, Extension(user): Extension<AuthUser>, Path(id): Path<String>, Json(body): Json<Value>) -> Response {
    let b: WatchWakeLimitBody = match serde_json::from_value(body) {
        Ok(b) => b,
        Err(e) => return invalid(&e.to_string()),
    };
    let live = watches().lock().unwrap_or_else(|p| p.into_inner()).get(&id).is_some_and(|e| e.user_id == user.user_id);
    if !live {
        let (wid, uid) = (id.clone(), user.user_id.clone());
        let stored = blocking(&state, move |c| store::get(c, &wid)).await.ok().flatten().is_some_and(|r| r.user_id == uid && r.state != store::ENDED);
        if !stored {
            return err(StatusCode::NOT_FOUND, "watch_not_found", "watch not found");
        }
    }
    let wid = id.clone();
    match blocking(&state, move |c| Ok(crate::mcp_wake::set_watch_limit(c, &wid, b.per_day))).await {
        Ok(Ok(())) => Json(json!({ "watchId": id, "perDay": b.per_day })).into_response(),
        Ok(Err(m)) => invalid(&m),
        Err(e) => err(StatusCode::INTERNAL_SERVER_ERROR, "store_error", &e),
    }
}

#[cfg(test)]
mod watch_tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct Fake(Arc<AtomicUsize>, Arc<AtomicUsize>);

    #[async_trait]
    impl EventPoller for Fake {
        async fn poll(&mut self, _cursor: Option<&str>) -> Result<PollBatch, String> {
            self.0.fetch_add(1, Ordering::SeqCst);
            Ok(PollBatch { events: vec![json!({ "eventId": "e" })], cursor: Some("c".into()), next_poll_ms: 5, truncated: false })
        }
        async fn close(&mut self) {
            self.1.fetch_add(1, Ordering::SeqCst);
        }
    }

    struct Lines(u64, Vec<Value>);

    #[async_trait]
    impl EventPoller for Lines {
        async fn poll(&mut self, _cursor: Option<&str>) -> Result<PollBatch, String> {
            Ok(PollBatch { events: std::mem::take(&mut self.1), cursor: None, next_poll_ms: self.0, truncated: false })
        }
    }

    fn noop_sink() -> Sink {
        Arc::new(|_| Box::pin(async {}))
    }

    fn key(c: &str) -> PoolKey {
        ("pool-user".to_string(), c.to_string())
    }

    #[tokio::test]
    async fn three_watches_on_one_connector_share_one_session() {
        let pool: SessionPool<u32> = SessionPool::new();
        let opened = Arc::new(AtomicUsize::new(0));
        let open = |o: Arc<AtomicUsize>| move || async move { Ok::<u32, String>(o.fetch_add(1, Ordering::SeqCst) as u32 + 100) };
        let a = pool.acquire(&key("conn"), open(opened.clone())).await.unwrap();
        let b = pool.acquire(&key("conn"), open(opened.clone())).await.unwrap();
        let c = pool.acquire(&key("conn"), open(opened.clone())).await.unwrap();
        assert_eq!(opened.load(Ordering::SeqCst), 1, "one session for three watches");
        assert!(a == b && b == c, "every watch holds the same session");
        assert_eq!(pool.counts(&key("conn")).await, Some((3, 0)));
        // Another connector gets its own.
        let other = pool.acquire(&key("other"), open(opened.clone())).await.unwrap();
        assert_eq!((opened.load(Ordering::SeqCst), other.0 != a.0), (2, true));
        // The session closes only when the last watch lets go.
        assert_eq!(pool.release(&key("conn"), a.1).await, None);
        assert_eq!(pool.release(&key("conn"), b.1).await, None);
        assert_eq!(pool.release(&key("conn"), c.1).await, Some(a.0));
        // A failed (or given-up) session is replaced; the old holder's release touches nothing.
        let d = pool.acquire(&key("other"), open(opened.clone())).await.unwrap();
        assert_eq!(pool.invalidate(&key("other"), other.1).await, Some(other.0));
        let fresh = pool.acquire(&key("other"), open(opened.clone())).await.unwrap();
        assert!(fresh.1 != d.1 && opened.load(Ordering::SeqCst) == 3, "a fresh client after a failure");
        assert_eq!(pool.release(&key("other"), d.1).await, None);
        assert_eq!(pool.counts(&key("other")).await, Some((1, 0)));
    }

    #[tokio::test]
    async fn a_fifth_stream_on_a_connector_falls_back_to_poll() {
        let pool: SessionPool<u32> = SessionPool::new();
        let (_, gen) = pool.acquire(&key("conn"), || async { Ok::<u32, String>(7) }).await.unwrap();
        let mut got = Vec::new();
        for _ in 0..5 {
            got.push(choose_delivery(&pool, &key("conn"), gen, true).await);
        }
        assert_eq!(got, vec![Delivery::Stream, Delivery::Stream, Delivery::Stream, Delivery::Stream, Delivery::Poll]);
        assert_eq!(pool.counts(&key("conn")).await, Some((1, MAX_STREAMS_PER_CONNECTOR)));
        // A server that does not push always polls.
        assert_eq!(choose_delivery(&pool, &key("conn"), gen, false).await, Delivery::Poll);
        // One stream ends: the next watch streams again.
        pool.end_stream(&key("conn"), gen).await;
        assert_eq!(choose_delivery(&pool, &key("conn"), gen, true).await, Delivery::Stream);
        // Push is read from the event's delivery list.
        assert!(offers_push(Some(&json!({ "delivery": ["poll", "push"] }))));
        assert!(!offers_push(Some(&json!({ "delivery": ["webhook", "poll"] }))));
        assert!(!offers_push(None));
    }

    #[tokio::test]
    async fn a_streaming_watch_has_no_poll_interval() {
        let id = spawn_watch("stream-user", "conn", "log.stream", json!({}), "s", Lines(STREAM_POLL_MS, vec![json!({ "data": { "line": "x" } })]), noop_sink());
        tokio::time::sleep(Duration::from_millis(80)).await;
        let view = watches().lock().unwrap()[&id].view();
        assert_eq!(view["mode"], "live");
        assert!(view["pollMs"].is_null(), "{view}");
    }

    #[tokio::test]
    async fn watch_view_has_mode_tail_and_lines() {
        let long = "x".repeat(300);
        let events = vec![json!({ "data": { "line": "one" } }), json!({ "data": { "message": "two" } }), json!({ "data": { "text": "three" } }), json!({ "data": { "n": 4 } }), json!({ "data": { "line": long } })];
        let live = spawn_watch("lines-user", "conn", "log.line", json!({}), "s", Lines(1000, events.clone()), noop_sink());
        let slow = spawn_watch("lines-user", "conn", "log.other", json!({}), "s", Lines(30_000, vec![]), noop_sink());
        tokio::time::sleep(Duration::from_millis(80)).await;
        let (view, slow_view, lines) = {
            let w = watches().lock().unwrap();
            (w[&live].view(), w[&slow].view(), lines_after(&w[&live].lines, 1))
        };
        assert_eq!(view["mode"], "live");
        assert_eq!(view["pollMs"], 1000);
        assert_eq!(view["lineCount"], 5);
        assert_eq!(view["tail"].as_array().unwrap().len(), 3);
        assert_eq!(view["tail"][0], "three");
        assert_eq!(view["tail"][1], "{\"n\":4}");
        assert_eq!(view["tail"][2].as_str().unwrap().chars().count(), 200);
        assert_eq!(slow_view["mode"], "poll");
        assert_eq!(slow_view["pollMs"], 30_000);
        assert_eq!(lines["next"], 5);
        assert_eq!(lines["lines"].as_array().unwrap().len(), 4, "after=1 skips line 1");
        assert_eq!(lines["lines"][0]["n"], 2);
        assert_eq!(lines["lines"][0]["text"], "two");
        assert!(stop_watch("lines-user", &live).is_some() && stop_watch("lines-user", &slow).is_some());
    }

    #[test]
    fn line_ring_keeps_500() {
        let mut r = LineRing::default();
        for i in 0..520 {
            r.push(format!("l{i}"));
        }
        assert_eq!(r.buf.len(), 500);
        assert_eq!(r.buf.front().unwrap().0, 21);
        assert_eq!(r.total, 520);
    }

    #[test]
    fn webhook_delivery_bumps_only_the_matching_watch() {
        let id = register_webhook_watch("hook-user", "conn-w", "deploy.done", json!({}), "sess", "bot", "Deploys", None, None);
        let other = register_webhook_watch("hook-user", "conn-w", "other.event", json!({}), "sess", "bot", "Deploys", None, None);
        assert_eq!(bump_webhook_watches("hook-user", "conn-w", "deploy.done", &json!({ "data": { "message": "shipped" } })).len(), 1);
        assert_eq!(bump_webhook_watches("someone-else", "conn-w", "deploy.done", &json!({})).len(), 0);
        let w = watches().lock().unwrap();
        let v = w[&id].view();
        assert_eq!((v["mode"].as_str(), v["eventCount"].as_u64(), v["lineCount"].as_u64()), (Some("webhook"), Some(1), Some(1)));
        assert_eq!(v["tail"][0], "shipped");
        assert_eq!(w[&other].view()["eventCount"], 0);
        drop(w);
        assert!(stop_watch("hook-user", &id).is_some() && stop_watch("hook-user", &other).is_some());
    }

    struct Batch(Option<PollBatch>);

    #[async_trait]
    impl EventPoller for Batch {
        async fn poll(&mut self, _cursor: Option<&str>) -> Result<PollBatch, String> {
            Ok(self.0.take().unwrap_or(PollBatch { events: vec![], cursor: None, next_poll_ms: 30_000, truncated: false }))
        }
    }

    fn once(events: Vec<Value>, truncated: bool) -> Batch {
        Batch(Some(PollBatch { events, cursor: Some("c".into()), next_poll_ms: 30_000, truncated }))
    }

    /// The pipeline edge: records what each watch offered to its chat.
    fn recording_wake() -> (WakeTarget, WakeFn, Arc<Mutex<Vec<Offer>>>) {
        let offers = Arc::new(Mutex::new(Vec::new()));
        let f: WakeFn = {
            let offers = offers.clone();
            Arc::new(move |o: Offer| offers.lock().unwrap().push(o))
        };
        (WakeTarget::new("bot", "Fake Mail", None, None), f, offers)
    }

    #[tokio::test]
    async fn polled_events_with_no_subscription_are_offered_to_the_chat() {
        let (target, f, offers) = recording_wake();
        // Two events in one poll batch, no subscription row anywhere: both go
        // to the pipeline, whose 60 s window makes them one turn (mcp_wake tests).
        let events = vec![json!({ "eventId": "p1", "data": { "message": "new mail" } }), json!({ "eventId": "p2", "data": { "message": "more mail" } })];
        let id = spawn_watch_with("wake-poll-user", "conn", "email.received", json!({}), "sess", once(events, false), noop_sink(), Some((target, f)));
        tokio::time::sleep(Duration::from_millis(80)).await;
        let view = watches().lock().unwrap()[&id].view();
        assert_eq!(view["eventCount"], 2);
        assert!(view["budgetReached"].is_null());
        let offers = offers.lock().unwrap();
        let lines: Vec<&str> = offers.iter().map(|o| o.line.as_str()).collect();
        assert_eq!(lines, vec!["new mail", "more mail"]);
        assert_eq!((offers[0].watch_id.as_str(), offers[0].session_id.as_str(), offers[0].server_name.as_str()), (id.as_str(), "sess", "Fake Mail"));
        drop(offers);
        assert!(stop_watch("wake-poll-user", &id).is_some());
    }

    #[tokio::test]
    async fn a_replayed_event_id_is_not_offered_twice() {
        let (target, f, offers) = recording_wake();
        let id = spawn_watch_with("wake-dup-user", "conn", "email.received", json!({}), "sess", once(vec![json!({ "eventId": "same" })], false), noop_sink(), Some((target, f)));
        tokio::time::sleep(Duration::from_millis(60)).await;
        assert!(poll_wake(&id, "wake-dup-user", &json!({ "eventId": "same" }), "x").is_none());
        assert_eq!(offers.lock().unwrap().len(), 1);
        assert!(stop_watch("wake-dup-user", &id).is_some());
    }

    #[tokio::test]
    async fn truncated_batch_adds_the_missed_events_line_once() {
        let id = spawn_watch("trunc-user", "conn", "log.line", json!({}), "s", once(vec![json!({ "data": { "line": "a" } }), json!({ "data": { "line": "b" } })], true), noop_sink());
        tokio::time::sleep(Duration::from_millis(80)).await;
        let lines = lines_after(&watches().lock().unwrap()[&id].lines, 0);
        let texts: Vec<&str> = lines["lines"].as_array().unwrap().iter().map(|l| l["text"].as_str().unwrap()).collect();
        assert_eq!(texts, vec!["Some events were missed", "a", "b"]);
        assert!(stop_watch("trunc-user", &id).is_some());
    }

    #[tokio::test]
    async fn oversize_payload_shows_a_visible_note_and_is_counted() {
        let big = json!({ "eventId": "big", "data": { "blob": "x".repeat(70_000) } });
        let id = spawn_watch("big-user", "conn", "log.line", json!({}), "s", once(vec![big], false), noop_sink());
        tokio::time::sleep(Duration::from_millis(80)).await;
        let (view, lines) = {
            let w = watches().lock().unwrap();
            (w[&id].view(), lines_after(&w[&id].lines, 0))
        };
        assert_eq!(lines["lines"][0]["text"], "event too large (69 KB), data dropped");
        assert_eq!(view["tooLargeCount"], 1);
        assert!(stop_watch("big-user", &id).is_some());
    }

    /// Records the cursor of every poll and plays its batches in order, then idles.
    struct Script(Arc<Mutex<Vec<Option<String>>>>, std::collections::VecDeque<PollBatch>);

    #[async_trait]
    impl EventPoller for Script {
        async fn poll(&mut self, cursor: Option<&str>) -> Result<PollBatch, String> {
            self.0.lock().unwrap().push(cursor.map(String::from));
            Ok(self.1.pop_front().unwrap_or(PollBatch { events: vec![], cursor: None, next_poll_ms: 30_000, truncated: false }))
        }
    }

    fn stored_row(db: &DbHandle, id: &str, cursor: Option<&str>) -> WatchRow {
        let c = db.connect().unwrap();
        let row = WatchRow::new(id, "store-user", "conn", "email.received", &json!({}), "sess", None, "poll", None, chrono::Utc::now() + chrono::Duration::hours(1));
        store::insert(&c, &row).unwrap();
        if let Some(cur) = cursor {
            store::set_cursor(&c, id, cur).unwrap();
        }
        store::get(&c, id).unwrap().unwrap()
    }

    fn spec_from(row: &WatchRow, db: &DbHandle) -> WatchSpec {
        WatchSpec { id: row.id.clone(), user_id: row.user_id.clone(), server: row.connector_id.clone(), event: row.event.clone(), arguments: row.arguments.clone(), session_id: row.session_id.clone(), cursor: row.cursor.clone(), lease: row.lease_left(chrono::Utc::now()), store: Some(db.clone()), keep_alive: false }
    }

    #[tokio::test]
    async fn a_restarted_watch_resumes_from_its_stored_cursor() {
        let db = DbHandle::new_memory().unwrap();
        stored_row(&db, "wch_resume", Some("c7"));
        // The start pass hands back the active row with its cursor and a short maxAgeMs.
        let rows = store::start_pass(&db.connect().unwrap(), chrono::Utc::now()).unwrap();
        let row = rows.into_iter().find(|r| r.id == "wch_resume").expect("valid lease resumes");
        assert!(row.resume_max_age_ms(chrono::Utc::now()).is_some_and(|ms| ms < 60_000));

        let seen = Arc::new(Mutex::new(Vec::new()));
        let id = spawn_watch_spec(spec_from(&row, &db), Script(seen.clone(), Default::default()), noop_sink(), None);
        tokio::time::sleep(Duration::from_millis(60)).await;
        assert_eq!(seen.lock().unwrap().first().cloned().flatten().as_deref(), Some("c7"), "the first poll sends the stored cursor");
        let view = watches().lock().unwrap()[&id].view();
        assert_eq!((view["state"].as_str(), view["resumable"].as_bool()), (Some("active"), Some(false)));
        assert!(stop_watch("store-user", &id).is_some());
    }

    #[tokio::test]
    async fn a_batch_with_no_cursor_never_clears_the_stored_one() {
        let db = DbHandle::new_memory().unwrap();
        let row = stored_row(&db, "wch_nullcur", None);
        let batch = |cursor: Option<&str>| PollBatch { events: vec![], cursor: cursor.map(String::from), next_poll_ms: 1, truncated: false };
        let script = Script(Arc::new(Mutex::new(Vec::new())), vec![batch(Some("c8")), batch(None), batch(None)].into());
        let id = spawn_watch_spec(spec_from(&row, &db), script, noop_sink(), None);
        let mut stored = None;
        for _ in 0..50 {
            tokio::time::sleep(Duration::from_millis(20)).await;
            stored = store::get(&db.connect().unwrap(), "wch_nullcur").unwrap().and_then(|r| r.cursor);
            if stored.is_some() {
                break;
            }
        }
        // Let the two cursor-less batches run, then look again.
        tokio::time::sleep(Duration::from_millis(60)).await;
        let after = store::get(&db.connect().unwrap(), "wch_nullcur").unwrap().unwrap();
        assert_eq!((stored.as_deref(), after.cursor.as_deref()), (Some("c8"), Some("c8")));
        assert!(stop_watch("store-user", &id).is_some());
    }

    #[tokio::test]
    async fn poll_stops_when_the_watch_is_deleted() {
        let (polls, closed, seen) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
        let sink: Sink = {
            let seen = seen.clone();
            Arc::new(move |_| {
                seen.fetch_add(1, Ordering::SeqCst);
                Box::pin(async {})
            })
        };
        let id = spawn_watch("poll-user", "conn", "email.received", json!({}), "sess-1", Fake(polls.clone(), closed.clone()), sink);
        tokio::time::sleep(Duration::from_millis(120)).await;
        assert!(polls.load(Ordering::SeqCst) >= 2, "poll loop should be running");
        assert!(seen.load(Ordering::SeqCst) >= 2);
        assert!(watches().lock().unwrap().get(&id).is_some_and(|e| e.event_count.load(Ordering::Relaxed) >= 2));

        assert!(stop_watch("someone-else", &id).is_none(), "another user cannot stop it");
        assert!(stop_watch("poll-user", &id).is_some());
        tokio::time::sleep(Duration::from_millis(60)).await;
        let after = polls.load(Ordering::SeqCst);
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert_eq!(polls.load(Ordering::SeqCst), after, "no polls after delete");
        assert_eq!(closed.load(Ordering::SeqCst), 1, "the session is closed");
        assert!(!watches().lock().unwrap().contains_key(&id));
        assert!(stop_watch("poll-user", &id).is_none());
    }
}

#[cfg(test)]
#[path = "mcp_events_client_tests.rs"]
mod tests;
