//! MCP Events at the `mcp.allternit.com` edge: `events/list`,
//! `events/subscribe`, `events/unsubscribe`, answered by the edge itself
//! (never relayed to a runtime) after its token and approval checks.
//!
//! Webhook delivery is below; poll and push (`events/poll`, `events/stream`,
//! contract C7) read the same backbone and live in [`stream`]. Profile:
//!
//! * **Principal** = verified user + OAuth client (or `cli-key:<id>`) + edge
//!   target (`agents` | `bot:<id>`). Subscription id =
//!   `mcp_protocol::events::subscription_id(principal, url, name, arguments)`,
//!   so subscribing again with the same identity is a refresh, not a second row.
//! * **Scope**: the agents server sees the agents audience of the registry
//!   (`routes::allternit_events`); a vendor-bot connector sees the bot audience,
//!   and `arguments.bot_id` is bound to the path's bot (another bot's id is
//!   `-32012 Forbidden`).
//! * **Subscribe**: https callback, no private / local hosts (and the address
//!   is re-checked at every delivery), `whsec_` secret of 24–64 bytes. Before a
//!   new subscription (or a new secret, or a verification older than
//!   [`VERIFY_CACHE`]) is active, the callback gets a signed
//!   `{"type":"verification","challenge":…}` and must answer 2xx echoing
//!   `{"challenge":…}`; otherwise `-32015 CallbackEndpointError` with
//!   `data.reason` (`connection_refused | timeout | tls_error | http_4xx |
//!   http_5xx | challenge_failed`). TTL: omitted = 24 h, `null` = clamped to
//!   7 days (we never grant "no expiry"), otherwise clamped to [1 min, 7 days].
//!   A refresh with a new secret rotates it: deliveries are signed with both
//!   keys for [`ROTATION_GRACE`]. User events have seven-day replay with
//!   subscription-scoped cursors. At most [`MAX_SUBSCRIPTIONS`] live subscriptions per
//!   principal (`-32013`, `data: {limit: "subscriptions", max}`).
//! * **Unsubscribe** is idempotent (`{}` whether or not one existed).
//! * **Revoke**: when the owner revokes the app's approval (or a CLI key), the
//!   principal's subscriptions end and each callback gets a signed
//!   `{"type":"terminated", …, "error":{"code":-32012,"message":"Forbidden",
//!   "data":{"reason":"approval_revoked"}}}` (-32024 when the subscription was
//!   made in the official dialect: the dialect is stored on the subscription).
//! * **Terminated notices are durable** (migration 174): ending a subscription
//!   and queuing its notice is one transaction; the delivery worker sends it
//!   from `mcp_event_control_outbox` with the event backoff for 24 h, with one
//!   `webhook-id` across retries. A subscription past its TTL gets one notice
//!   (`NotFound`, `data.reason: "expired"`; renewing is a fresh subscribe).
//!   One notice per subscription lifetime, so expiry then an owner end sends one.
//! * **Owner view**: Settings › Connected apps lists each approval's
//!   subscriptions ([`owner_subscriptions`], via `GET /api/v1/mcp/approvals`)
//!   and ends one ([`end_owner_subscription`], `DELETE
//!   /api/v1/mcp/events/subscriptions/:id`, reason `ended_by_owner`, same
//!   signed `terminated` envelope).

#[path = "mcp_events_stream.rs"]
pub mod stream;

use chrono::{DateTime, Duration as ChronoDuration, Utc};
use rand::RngCore;
use serde_json::{json, Value};
use sqlx::PgPool;

use mcp_protocol::events::{self as ev, codes_for, CodeSet, DeliveryMode, Dialect, EventErrorKind};

use super::allternit_events::{self, Audience};
use super::platform_v1::events::{
    backoff_secs, per_endpoint, post_vetted, standard_headers, timed_post, HttpPoster, Outcome, PostError, Poster, BATCH, DELIVERY_METRICS, KIND_MCP, RETRY_WINDOW_HOURS,
    SIGNER_STANDARD,
};

/// Live subscriptions one principal may hold.
pub const MAX_SUBSCRIPTIONS: i64 = 50;
/// A verified callback isn't re-challenged on refresh within this window.
pub const VERIFY_CACHE: ChronoDuration = ChronoDuration::hours(24);
/// After a secret rotation, deliveries carry signatures for both keys this long.
pub const ROTATION_GRACE: ChronoDuration = ChronoDuration::hours(1);

/// Who is subscribing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Principal {
    pub user_id: String,
    pub client: String,
    /// `agents` | `bot:<vendorBotId>` (`mcp_oauth_approvals.target`).
    pub target: String,
}

impl Principal {
    fn key(&self) -> String {
        format!("{}|{}|{}", self.user_id, self.client, self.target)
    }
    fn bot(&self) -> Option<&str> {
        self.target.strip_prefix("bot:")
    }
    fn audience(&self) -> Audience {
        if self.bot().is_some() {
            Audience::Bot
        } else {
            Audience::Agents
        }
    }
}

/// One stored subscription (a `platform_webhooks` row of kind `mcp_subscription`).
#[derive(Debug, Clone, PartialEq)]
pub struct Subscription {
    pub id: String,
    pub principal: Principal,
    pub name: String,
    pub arguments: Value,
    pub url: String,
    pub secret: String,
    pub previous_secret: Option<String>,
    pub previous_secret_until: Option<DateTime<Utc>>,
    pub refresh_before: Option<DateTime<Utc>>,
    pub verified_at: Option<DateTime<Utc>>,
    pub last_delivery_at: Option<DateTime<Utc>>,
    pub last_error: Option<String>,
    /// The error-code set it was made in; its `terminated` envelope uses it.
    pub dialect: Dialect,
}

/// `platform_webhooks.events_dialect` (NULL = made before migration 174 = legacy).
fn dialect_str(d: Dialect) -> &'static str {
    match d {
        Dialect::Official => "official",
        Dialect::Legacy => "legacy",
    }
}

fn dialect_from(s: Option<&str>) -> Dialect {
    if s == Some("official") {
        Dialect::Official
    } else {
        Dialect::Legacy
    }
}

/// Why a callback check failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CallbackError {
    /// The URL itself is unacceptable (resolves to a private address, …): `-32602`.
    Invalid(String),
    /// The endpoint didn't pass: `-32015` with this `data.reason`.
    Endpoint(&'static str),
}

/// Storage + callback seam, so the protocol logic is tested without Postgres or a network.
#[async_trait::async_trait]
pub trait EventsStore: Send + Sync {
    /// The live (not ended) subscription with this id.
    async fn get(&self, id: &str) -> Result<Option<Subscription>, String>;
    async fn live_count(&self, principal: &Principal) -> Result<i64, String>;
    /// Insert or replace (re-activating an ended row with the same id).
    async fn save(&self, sub: &Subscription) -> Result<(), String>;
    /// End it; `false` when there was nothing live.
    async fn remove(&self, id: &str, reason: &str) -> Result<bool, String>;
    /// Queue retained history and return a safe cursor. Stores without history
    /// keep the non-replay profile.
    async fn replay(&self, _sub: &Subscription, _cursor: Option<&str>) -> Result<(Option<String>, bool), String> { Ok((None, false)) }
    /// POST a signed verification challenge; `Ok` when 2xx echoed it.
    async fn verify_callback(&self, url: &str, secret: &str, subscription_id: &str, challenge: &str) -> Result<(), CallbackError>;
}

/// Which error-code set this request gets. Official only when the client
/// declared the events extension (`io.modelcontextprotocol/events`) in its
/// client capabilities, which SEP-3415 clients do. Protocol version and the
/// `Mcp-Name` header are not signals: ChatGPT speaks 2026-07-28 with its own
/// events profile and documents -32015 for a failed callback check, so it
/// must keep the Legacy set. There is no client-name detection (pin P13).
pub fn pick_dialect(era: &mcp_protocol::Era, params: &Value) -> Dialect {
    const EXT: &str = "io.modelcontextprotocol/events";
    let in_meta = params
        .get("_meta")
        .and_then(|m| m.get(mcp_protocol::META_CLIENT_CAPABILITIES))
        .and_then(|c| c.get("extensions"))
        .and_then(|e| e.get(EXT))
        .is_some();
    let in_era = match era {
        mcp_protocol::Era::Modern { client_capabilities, .. } => client_capabilities.get("extensions").and_then(|e| e.get(EXT)).is_some(),
        mcp_protocol::Era::Legacy { .. } => false,
    };
    if in_meta || in_era {
        Dialect::Official
    } else {
        Dialect::Legacy
    }
}

fn err(id: &Value, code: i64, data: Value) -> Value {
    mcp_protocol::rpc_err_data(id, code, code_message(code), data)
}

/// The error's name for a code of either dialect (`ev::code_name` knows only the legacy numbers).
fn code_message(code: i64) -> &'static str {
    match ev::parse_error_code(code) {
        Some(EventErrorKind::NotFound) => "NotFound",
        Some(EventErrorKind::Forbidden) => "Forbidden",
        Some(EventErrorKind::ResourceExhausted) => "ResourceExhausted",
        Some(EventErrorKind::Unsupported) => "Unsupported",
        Some(EventErrorKind::CallbackEndpointError) => "CallbackEndpointError",
        None => ev::code_name(code),
    }
}

fn invalid(id: &Value, message: &str) -> Value {
    mcp_protocol::rpc_err_data(id, mcp_protocol::codes::INVALID_PARAMS, message, json!({}))
}

fn random_hex(n: usize) -> String {
    let mut b = vec![0u8; n];
    rand::thread_rng().fill_bytes(&mut b);
    hex::encode(b)
}

/// Check the arguments against the event's filters and bind `bot_id` on a
/// bot connector. Returns the arguments that identify the subscription.
fn bind_arguments(principal: &Principal, event: &allternit_events::EventType, arguments: &Value, c: &CodeSet) -> Result<Value, (i64, String)> {
    let Some(obj) = arguments.as_object() else {
        return Err((mcp_protocol::codes::INVALID_PARAMS, "arguments must be an object".into()));
    };
    let audience = principal.audience();
    let allowed: Vec<&str> = event.filter_keys(audience).collect();
    let mut out = serde_json::Map::new();
    for (k, v) in obj {
        if principal.bot().is_some() && k == "bot_id" {
            if v.as_str() != principal.bot() {
                return Err((c.forbidden, "this connector only sees its own bot's events".into()));
            }
            continue;
        }
        if !allowed.contains(&k.as_str()) {
            return Err((mcp_protocol::codes::INVALID_PARAMS, format!("unknown argument '{k}' for {}", event.name)));
        }
        let Some(s) = v.as_str().filter(|s| !s.is_empty() && s.len() <= 256) else {
            return Err((mcp_protocol::codes::INVALID_PARAMS, format!("argument '{k}' must be a non-empty string")));
        };
        out.insert(k.clone(), json!(s));
    }
    if let Some(bot) = principal.bot() {
        out.insert("bot_id".into(), json!(bot));
    }
    Ok(Value::Object(out))
}

/// Answer one `events/*` request. `id` is the JSON-RPC id. The caller
/// decorates the result for the request's era (`mcp_protocol::finish`).
pub async fn handle(store: &dyn EventsStore, principal: &Principal, id: &Value, method: &str, params: &Value, now: DateTime<Utc>, dialect: Dialect) -> Value {
    match method {
        "events/list" => {
            let events = allternit_events::mcp_list(principal.audience());
            mcp_protocol::rpc_ok(id, json!({ "events": events }))
        }
        "events/subscribe" => subscribe(store, principal, id, params, now, dialect).await,
        "events/unsubscribe" => unsubscribe(store, principal, id, params, dialect).await,
        other => mcp_protocol::rpc_err(id, mcp_protocol::codes::METHOD_NOT_FOUND, format!("Method not found: {other}")),
    }
}

fn store_failed(id: &Value, error: String) -> Value {
    tracing::error!("mcp events store: {error}");
    mcp_protocol::rpc_err(id, -32603, "Internal error")
}

async fn subscribe(store: &dyn EventsStore, principal: &Principal, id: &Value, params: &Value, now: DateTime<Utc>, dialect: Dialect) -> Value {
    let c = codes_for(dialect);
    let p: ev::SubscribeParams = match serde_json::from_value(params.clone()) {
        Ok(p) => p,
        Err(e) => return invalid(id, &format!("invalid events/subscribe params: {e}")),
    };
    let Some(event) = allternit_events::find(&p.name).filter(|e| e.visible_to(principal.audience())) else {
        return err(id, c.not_found, json!({ "kind": "event", "name": p.name }));
    };
    if p.delivery.mode != DeliveryMode::Webhook {
        let mode = serde_json::to_value(p.delivery.mode).unwrap_or(Value::Null);
        return err(id, c.unsupported, json!({ "feature": "deliveryMode", "value": mode }));
    }
    let (url, _) = match ev::validate_webhook(&p.delivery, true) {
        Ok(v) => v,
        Err(e) => return invalid(id, &e),
    };
    let secret = p.delivery.secret.clone().unwrap_or_default();
    let arguments = match bind_arguments(principal, event, &p.arguments, &c) {
        Ok(a) => a,
        Err((code, msg)) if code == c.forbidden => return err(id, code, json!({ "reason": msg })),
        Err((_, msg)) => return invalid(id, &msg),
    };
    let sub_id = ev::subscription_id(&principal.key(), &url, event.name, &arguments);
    if let Some(cursor)=p.cursor.as_deref() { if let Err(e)=parse_cursor(cursor,&replay_scope(&sub_id)) {return invalid(id,&e);} }
    let existing = match store.get(&sub_id).await {
        Ok(e) => e,
        Err(e) => return store_failed(id, e),
    };
    if existing.is_none() {
        match store.live_count(principal).await {
            Ok(n) if n >= MAX_SUBSCRIPTIONS => return err(id, c.resource_exhausted, json!({ "limit": "subscriptions", "max": MAX_SUBSCRIPTIONS })),
            Ok(_) => {}
            Err(e) => return store_failed(id, e),
        }
    }
    let needs_challenge = match &existing {
        None => true,
        Some(s) => s.secret != secret || s.verified_at.is_none_or(|v| now - v > VERIFY_CACHE),
    };
    let mut verified_at = existing.as_ref().and_then(|s| s.verified_at);
    if needs_challenge {
        match store.verify_callback(&url, &secret, &sub_id, &random_hex(24)).await {
            Ok(()) => verified_at = Some(now),
            Err(CallbackError::Invalid(msg)) => return invalid(id, &msg),
            Err(CallbackError::Endpoint(reason)) => return err(id, c.callback_endpoint_error, json!({ "reason": reason })),
        }
    }
    let ttl_ms = ev::grant_ttl_ms(p.ttl_ms);
    let refresh_before = now + ChronoDuration::milliseconds(ttl_ms as i64);
    let (previous_secret, previous_secret_until) = match &existing {
        Some(old) if old.secret != secret => (Some(old.secret.clone()), Some(now + ROTATION_GRACE)),
        Some(old) => (old.previous_secret.clone(), old.previous_secret_until),
        None => (None, None),
    };
    let sub = Subscription {
        id: sub_id.clone(),
        principal: principal.clone(),
        name: event.name.to_string(),
        arguments,
        url,
        secret,
        previous_secret,
        previous_secret_until,
        refresh_before: Some(refresh_before),
        verified_at,
        last_delivery_at: existing.as_ref().and_then(|s| s.last_delivery_at),
        last_error: existing.as_ref().and_then(|s| s.last_error.clone()),
        // Stored when created; a refresh keeps the stored one (`save`).
        dialect: existing.as_ref().map_or(dialect, |s| s.dialect),
    };
    if let Err(e) = store.save(&sub).await {
        return store_failed(id, e);
    }
    let (cursor, truncated) = match store.replay(&sub, p.cursor.as_deref()).await {
        Ok(v) => v, Err(e) => return invalid(id, &e),
    };
    mcp_protocol::rpc_ok(
        id,
        json!({
            "id": sub_id,
            "refreshBefore": refresh_before.to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
            "cursor": cursor,
            "truncated": truncated,
            "deliveryStatus": {
                "active": true,
                "lastDeliveryAt": sub.last_delivery_at.map(|t| t.to_rfc3339_opts(chrono::SecondsFormat::Secs, true)),
                "lastError": sub.last_error,
            }
        }),
    )
}

async fn unsubscribe(store: &dyn EventsStore, principal: &Principal, id: &Value, params: &Value, dialect: Dialect) -> Value {
    let c = codes_for(dialect);
    let p: ev::UnsubscribeParams = match serde_json::from_value(params.clone()) {
        Ok(p) => p,
        Err(e) => return invalid(id, &format!("invalid events/unsubscribe params: {e}")),
    };
    let (url, _) = match ev::validate_webhook(&p.delivery, false) {
        Ok(v) => v,
        Err(e) => return invalid(id, &e),
    };
    // Unknown names and foreign bots can't match anything we hold: still `{}`.
    if let Some(event) = allternit_events::find(&p.name).filter(|e| e.visible_to(principal.audience())) {
        if let Ok(arguments) = bind_arguments(principal, event, &p.arguments, &c) {
            let sub_id = ev::subscription_id(&principal.key(), &url, event.name, &arguments);
            if let Err(e) = store.remove(&sub_id, "unsubscribed").await {
                return store_failed(id, e);
            }
        }
    }
    mcp_protocol::rpc_ok(id, json!({}))
}

// ─── production store ────────────────────────────────────────────────────────

pub struct PgEventsStore<'a> {
    pub db: &'a PgPool,
}

type Row = (
    String,
    String,
    String,
    String,
    Vec<String>,
    Value,
    String,
    String,
    Option<String>,
    Option<DateTime<Utc>>,
    Option<DateTime<Utc>>,
    Option<DateTime<Utc>>,
    Option<DateTime<Utc>>,
    Option<String>,
    Option<String>,
);

#[async_trait::async_trait]
impl EventsStore for PgEventsStore<'_> {
    async fn get(&self, id: &str) -> Result<Option<Subscription>, String> {
        let row: Option<Row> = sqlx::query_as(
            "SELECT w.id, w.user_id, w.client_id, w.target, w.events, w.arguments, w.url, w.secret, w.previous_secret, w.previous_secret_until, \
                    w.refresh_before, w.verified_at, \
                    (SELECT max(delivered_at) FROM platform_webhook_deliveries d WHERE d.webhook_id = w.id), \
                    (SELECT d.last_error FROM platform_webhook_deliveries d WHERE d.webhook_id = w.id AND d.last_error IS NOT NULL ORDER BY d.created_at DESC LIMIT 1), \
                    w.events_dialect \
             FROM platform_webhooks w WHERE w.id = $1 AND w.kind = 'mcp_subscription' AND w.deleted_at IS NULL",
        )
        .bind(id)
        .fetch_optional(self.db)
        .await
        .map_err(|e| e.to_string())?;
        Ok(row.map(|r| Subscription {
            id: r.0,
            principal: Principal { user_id: r.1, client: r.2, target: r.3 },
            name: r.4.into_iter().next().unwrap_or_default(),
            arguments: r.5,
            url: r.6,
            secret: r.7,
            previous_secret: r.8,
            previous_secret_until: r.9,
            refresh_before: r.10,
            verified_at: r.11,
            last_delivery_at: r.12,
            last_error: r.13,
            dialect: dialect_from(r.14.as_deref()),
        }))
    }

    async fn live_count(&self, p: &Principal) -> Result<i64, String> {
        sqlx::query_scalar(
            "SELECT count(*) FROM platform_webhooks WHERE kind = 'mcp_subscription' AND deleted_at IS NULL AND user_id = $1 AND client_id = $2 AND target = $3 \
               AND (refresh_before IS NULL OR refresh_before > now())",
        )
        .bind(&p.user_id)
        .bind(&p.client)
        .bind(&p.target)
        .fetch_one(self.db)
        .await
        .map_err(|e| e.to_string())
    }

    async fn save(&self, s: &Subscription) -> Result<(), String> {
        sqlx::query(
            "INSERT INTO platform_webhooks (id, kind, signer, project_id, user_id, client_id, target, url, events, arguments, secret, previous_secret, previous_secret_until, refresh_before, verified_at, events_dialect, updated_at) \
             VALUES ($1, $2, $3, NULL, $4, $5, $6, $7, ARRAY[$8], $9, $10, $11, $12, $13, $14, $15, now()) \
             ON CONFLICT (id) DO UPDATE SET secret = EXCLUDED.secret, previous_secret = EXCLUDED.previous_secret, previous_secret_until = EXCLUDED.previous_secret_until, \
               refresh_before = EXCLUDED.refresh_before, verified_at = EXCLUDED.verified_at, \
               events_dialect = CASE WHEN platform_webhooks.deleted_at IS NULL THEN COALESCE(platform_webhooks.events_dialect, EXCLUDED.events_dialect) ELSE EXCLUDED.events_dialect END, \
               deleted_at = NULL, deactivated_reason = NULL, updated_at = now()",
        )
        .bind(&s.id)
        .bind(KIND_MCP)
        .bind(SIGNER_STANDARD)
        .bind(&s.principal.user_id)
        .bind(&s.principal.client)
        .bind(&s.principal.target)
        .bind(&s.url)
        .bind(&s.name)
        .bind(&s.arguments)
        .bind(&s.secret)
        .bind(&s.previous_secret)
        .bind(s.previous_secret_until)
        .bind(s.refresh_before)
        .bind(s.verified_at)
        .bind(dialect_str(s.dialect))
        .execute(self.db)
        .await
        .map_err(|e| e.to_string())?;
        Ok(())
    }

    async fn replay(&self, sub: &Subscription, requested: Option<&str>) -> Result<(Option<String>, bool), String> {
        let mut tx = self.db.begin().await.map_err(|e|e.to_string())?;
        // Serialize with event emission: sequence allocation cannot outrun commit.
        sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1, 0))").bind(&sub.principal.user_id).execute(&mut *tx).await.map_err(|e|e.to_string())?;
        let ceiling:i64=sqlx::query_scalar("SELECT COALESCE(max(mcp_sequence),0) FROM platform_events WHERE subject='user' AND user_id=$1").bind(&sub.principal.user_id).fetch_one(&mut *tx).await.map_err(|e|e.to_string())?;
        let scope = replay_scope(&sub.id);
        let after = match requested {Some(c)=>parse_cursor(c,&scope)?,None=>ceiling};
        if after>ceiling {return Err("cursor is ahead of this account's history".into())}
        let truncated:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM platform_events WHERE subject='user' AND user_id=$1 AND mcp_sequence>$2 AND created_at<now()-interval '7 days' AND type=$3 AND data @> $4::jsonb)").bind(&sub.principal.user_id).bind(after).bind(&sub.name).bind(&sub.arguments).fetch_one(&mut *tx).await.map_err(|e|e.to_string())?;
        if requested.is_some() {
            sqlx::query("INSERT INTO platform_webhook_deliveries(id,webhook_id,event_id) SELECT 'whd_'||replace(gen_random_uuid()::text,'-',''),$1,e.id FROM platform_events e WHERE e.subject='user' AND e.user_id=$2 AND e.type=$3 AND e.data @> $4::jsonb AND e.mcp_sequence>$5 AND e.created_at>=now()-interval '7 days' ON CONFLICT DO NOTHING")
                .bind(&sub.id).bind(&sub.principal.user_id).bind(&sub.name).bind(&sub.arguments).bind(after).execute(&mut *tx).await.map_err(|e|e.to_string())?;
            // Expired delivery failures are recoverable. Permanent 413 failures stay failed.
            sqlx::query("UPDATE platform_webhook_deliveries d SET state='pending',next_attempt_at=now(),attempts=0,last_error=NULL,replay_started_at=now() FROM platform_events e WHERE d.event_id=e.id AND d.webhook_id=$1 AND d.state='failed' AND d.last_status IS DISTINCT FROM 413 AND d.last_status IS DISTINCT FROM 410 AND e.mcp_sequence>$2 AND e.created_at>=now()-interval '7 days'")
                .bind(&sub.id).bind(after).execute(&mut *tx).await.map_err(|e|e.to_string())?;
        }
        let pending:Option<i64>=sqlx::query_scalar("SELECT min(e.mcp_sequence) FROM platform_webhook_deliveries d JOIN platform_events e ON e.id=d.event_id WHERE d.webhook_id=$1 AND e.created_at>=now()-interval '7 days' AND (d.state='pending' OR (d.state='failed' AND d.last_status IS DISTINCT FROM 413 AND d.last_status IS DISTINCT FROM 410))").bind(&sub.id).fetch_one(&mut *tx).await.map_err(|e|e.to_string())?;
        tx.commit().await.map_err(|e|e.to_string())?;
        Ok((Some(make_cursor(&scope,pending.map(|n|n-1).unwrap_or(ceiling).min(ceiling))),truncated))
    }

    async fn remove(&self, id: &str, reason: &str) -> Result<bool, String> {
        let live: Option<String> = sqlx::query_scalar("SELECT id FROM platform_webhooks WHERE id = $1 AND kind = 'mcp_subscription' AND deleted_at IS NULL")
            .bind(id)
            .fetch_optional(self.db)
            .await
            .map_err(|e| e.to_string())?;
        if live.is_none() {
            return Ok(false);
        }
        super::platform_v1::events::deactivate_endpoint(self.db, id, reason).await.map_err(|e| e.to_string())?;
        Ok(true)
    }

    async fn verify_callback(&self, url: &str, secret: &str, subscription_id: &str, challenge: &str) -> Result<(), CallbackError> {
        verify_callback_http(url, secret, subscription_id, challenge).await
    }
}

/// POST `{"type":"verification","challenge":…}` signed (Standard Webhooks +
/// `X-MCP-Subscription-Id`) and require a 2xx echoing the challenge.
pub async fn verify_callback_http(url: &str, secret: &str, subscription_id: &str, challenge: &str) -> Result<(), CallbackError> {
    let key = mcp_protocol::webhooks::parse_secret(secret).map_err(|e| CallbackError::Invalid(e.to_string()))?;
    let body = serde_json::to_vec(&ev::verification_envelope(challenge)).unwrap_or_default();
    let msg_id = format!("msg_verify_{}", random_hex(12));
    let mut headers = standard_headers(&[&key], &msg_id, Utc::now().timestamp(), &body);
    headers.push((ev::HEADER_SUBSCRIPTION_ID.to_string(), subscription_id.to_string()));
    headers.push(("user-agent".into(), "Allternit-Webhooks/1.0".into()));
    headers.push(("content-type".into(), "application/json".into()));
    match post_vetted(url, &headers, &body, 4096).await {
        Ok((status, reply)) if (200..300).contains(&status) => {
            if ev::challenge_echoed(&reply, challenge) {
                Ok(())
            } else {
                Err(CallbackError::Endpoint(ev::callback_reasons::CHALLENGE_FAILED))
            }
        }
        Ok((status, _)) if (400..500).contains(&status) => Err(CallbackError::Endpoint(ev::callback_reasons::HTTP_4XX)),
        Ok((status, _)) if status >= 500 => Err(CallbackError::Endpoint(ev::callback_reasons::HTTP_5XX)),
        Ok(_) => Err(CallbackError::Endpoint(ev::callback_reasons::CHALLENGE_FAILED)),
        Err(PostError::Refused(msg)) => Err(CallbackError::Invalid(msg)),
        Err(PostError::Timeout) => Err(CallbackError::Endpoint(ev::callback_reasons::TIMEOUT)),
        Err(PostError::Tls) => Err(CallbackError::Endpoint(ev::callback_reasons::TLS_ERROR)),
        Err(PostError::Connect | PostError::Other) => Err(CallbackError::Endpoint(ev::callback_reasons::CONNECTION_REFUSED)),
    }
}

/// The owner revoked `client`'s approval for `target` (or a CLI key): end that
/// principal's subscriptions now and queue a signed `terminated` notice for
/// each callback (sent and retried by the delivery worker; the subscription
/// is gone either way). Returns how many ended.
pub async fn terminate_principal(db: &PgPool, user_id: &str, client: &str, target: &str, reason: &'static str) -> Result<usize, sqlx::Error> {
    // Open `events/stream` requests of this principal end too (`notifications/events/terminated`).
    stream::end_streams(&Principal { user_id: user_id.into(), client: client.into(), target: target.into() }, reason);
    let subs: Vec<String> = sqlx::query_scalar(
        "SELECT id FROM platform_webhooks WHERE kind = 'mcp_subscription' AND deleted_at IS NULL AND user_id = $1 AND client_id = $2 AND target = $3",
    )
    .bind(user_id)
    .bind(client)
    .bind(target)
    .fetch_all(db)
    .await?;
    end_and_notify(db, subs, reason).await
}

/// Why an owner-ended subscription stopped (`deactivated_reason`, and
/// `data.reason` of its `terminated` envelope).
pub const REASON_ENDED_BY_OWNER: &str = "ended_by_owner";

/// The owner ends one of their own subscriptions (Settings › Connected apps).
/// `false` = no live subscription with that id belongs to `user_id` (the
/// route answers 404, so another owner's ids are not confirmed to exist).
pub async fn end_owner_subscription(db: &PgPool, user_id: &str, id: &str) -> Result<bool, sqlx::Error> {
    let subs: Vec<String> = sqlx::query_scalar(
        "SELECT id FROM platform_webhooks WHERE kind = 'mcp_subscription' AND deleted_at IS NULL AND user_id = $1 AND id = $2",
    )
    .bind(user_id)
    .bind(id)
    .fetch_all(db)
    .await?;
    Ok(end_and_notify(db, subs, REASON_ENDED_BY_OWNER).await? > 0)
}

/// End each subscription and queue its `terminated` notice (`Forbidden`,
/// `data.reason` = `reason`) in one transaction, so a crash can't end one
/// without telling its callback.
async fn end_and_notify(db: &PgPool, subs: Vec<String>, reason: &'static str) -> Result<usize, sqlx::Error> {
    let mut queued = 0u64;
    for id in &subs {
        let mut tx = db.begin().await?;
        queued += queue_terminated(&mut *tx, id, KIND_FORBIDDEN, reason).await?;
        super::platform_v1::events::deactivate_endpoint_in(&mut *tx, id, reason).await?;
        tx.commit().await?;
    }
    DELIVERY_METRICS.terminated_queued(false, queued);
    Ok(subs.len())
}

/// Why a subscription past its TTL stopped (`data.reason` of its notice).
pub const REASON_EXPIRED: &str = "expired";
/// `mcp_event_control_outbox.error_kind`: which code of the subscription's dialect.
const KIND_FORBIDDEN: &str = "forbidden";
const KIND_NOT_FOUND: &str = "not_found";

/// The generation part of a notice's dedupe key: one notice per lifetime
/// (`refresh_before` changes on every subscribe and refresh).
const DEDUPE_KEY_SQL: &str = "w.id || ':' || COALESCE((extract(epoch FROM w.refresh_before) * 1000000)::bigint::text, 'none')";

/// Queue a `terminated` notice for a live subscription (no-op when it is
/// not live or this lifetime already has one). Returns 1 when queued.
async fn queue_terminated(conn: &mut sqlx::PgConnection, id: &str, error_kind: &str, reason: &str) -> Result<u64, sqlx::Error> {
    let r = sqlx::query(&format!(
        "INSERT INTO mcp_event_control_outbox (id, subscription_id, dedupe_key, error_kind, reason, subscription_refresh_before) \
         SELECT 'msg_terminated_' || replace(gen_random_uuid()::text, '-', ''), w.id, {DEDUPE_KEY_SQL}, $2, $3, w.refresh_before \
         FROM platform_webhooks w WHERE w.id = $1 AND w.kind = 'mcp_subscription' AND w.deleted_at IS NULL \
         ON CONFLICT (dedupe_key) DO NOTHING"
    ))
    .bind(id)
    .bind(error_kind)
    .bind(reason)
    .execute(&mut *conn)
    .await?;
    Ok(r.rows_affected())
}

/// Queue one `terminated` notice (`NotFound`, reason `expired`) for every
/// live subscription whose TTL passed in the last 7 days and has none yet.
/// The row stays (the owner view shows it as not active; renewing works as
/// before). Run by the delivery worker every 60 s. Returns how many queued.
pub async fn queue_expired_terminations(db: &PgPool) -> Result<u64, sqlx::Error> {
    let r = sqlx::query(&format!(
        "INSERT INTO mcp_event_control_outbox (id, subscription_id, dedupe_key, error_kind, reason, subscription_refresh_before) \
         SELECT 'msg_terminated_' || replace(gen_random_uuid()::text, '-', ''), w.id, {DEDUPE_KEY_SQL}, $1, $2, w.refresh_before \
         FROM platform_webhooks w \
         WHERE w.kind = 'mcp_subscription' AND w.deleted_at IS NULL \
           AND w.refresh_before <= now() AND w.refresh_before > now() - interval '7 days' \
         ON CONFLICT (dedupe_key) DO NOTHING"
    ))
    .bind(KIND_NOT_FOUND)
    .bind(REASON_EXPIRED)
    .execute(db)
    .await?;
    DELIVERY_METRICS.terminated_queued(true, r.rows_affected());
    Ok(r.rows_affected())
}

/// One subscription as its owner sees it (never the callback URL or secret).
#[derive(Debug, Clone, PartialEq)]
pub struct OwnerSubscription {
    pub id: String,
    pub client: String,
    pub target: String,
    pub name: String,
    pub arguments: Value,
    pub created_at: DateTime<Utc>,
    pub refresh_before: Option<DateTime<Utc>>,
    pub last_delivery_at: Option<DateTime<Utc>>,
    /// The newest failed delivery's error, when nothing was delivered after it.
    pub last_error: Option<String>,
}

impl OwnerSubscription {
    /// Live = not past its TTL. An expired one gets no events until the app renews it.
    pub fn active(&self, now: DateTime<Utc>) -> bool {
        self.refresh_before.is_none_or(|r| r > now)
    }

    pub fn to_json(&self, now: DateTime<Utc>) -> Value {
        json!({
            "id": self.id,
            "name": self.name,
            "arguments": self.arguments,
            "createdAt": self.created_at.to_rfc3339(),
            "refreshBefore": self.refresh_before.map(|t| t.to_rfc3339()),
            "active": self.active(now),
            "lastDeliveryAt": self.last_delivery_at.map(|t| t.to_rfc3339()),
            "lastError": self.last_error,
        })
    }
}

/// Every not-ended MCP Events subscription `user_id` owns, oldest first.
pub async fn owner_subscriptions(db: &PgPool, user_id: &str) -> Result<Vec<OwnerSubscription>, sqlx::Error> {
    type R = (String, String, String, Vec<String>, Value, DateTime<Utc>, Option<DateTime<Utc>>, Option<DateTime<Utc>>, Option<String>);
    let rows: Vec<R> = sqlx::query_as(
        "SELECT w.id, w.client_id, w.target, w.events, w.arguments, w.created_at, w.refresh_before, last.delivered, \
                (SELECT d.last_error FROM platform_webhook_deliveries d \
                  WHERE d.webhook_id = w.id AND d.last_error IS NOT NULL AND d.state <> 'delivered' \
                    AND (last.delivered IS NULL OR d.created_at > last.delivered) \
                  ORDER BY d.created_at DESC LIMIT 1) \
         FROM platform_webhooks w \
         CROSS JOIN LATERAL (SELECT max(delivered_at) AS delivered FROM platform_webhook_deliveries d WHERE d.webhook_id = w.id) last \
         WHERE w.kind = 'mcp_subscription' AND w.deleted_at IS NULL AND w.user_id = $1 \
         ORDER BY w.created_at, w.id",
    )
    .bind(user_id)
    .fetch_all(db)
    .await?;
    Ok(rows
        .into_iter()
        .map(|r| OwnerSubscription {
            id: r.0,
            client: r.1,
            target: r.2,
            name: r.3.into_iter().next().unwrap_or_default(),
            arguments: r.4,
            created_at: r.5,
            refresh_before: r.6,
            last_delivery_at: r.7,
            last_error: r.8,
        })
        .collect())
}

/// The `terminated` error code for a notice kind in a dialect.
pub fn terminated_code(dialect: Dialect, error_kind: &str) -> i64 {
    let c = codes_for(dialect);
    if error_kind == KIND_NOT_FOUND {
        c.not_found
    } else {
        c.forbidden
    }
}

/// The signed `terminated` envelope for one subscription. `msg_id` is the
/// `webhook-id` (`msg_terminated_<hex>`, the same on every retry).
pub fn terminated_request(msg_id: &str, subscription_id: &str, secret: &str, code: i64, reason: &str, now_unix: i64) -> Option<(Vec<(String, String)>, Vec<u8>)> {
    let key = mcp_protocol::webhooks::parse_secret(secret).ok()?;
    let mut envelope = ev::terminated_envelope(subscription_id, code, json!({ "reason": reason }));
    envelope["error"]["message"] = json!(code_message(code));
    let body = serde_json::to_vec(&envelope).ok()?;
    let mut headers = standard_headers(&[&key], msg_id, now_unix, &body);
    headers.push((ev::HEADER_SUBSCRIPTION_ID.to_string(), subscription_id.to_string()));
    headers.push(("user-agent".into(), "Allternit-Webhooks/1.0".into()));
    headers.push(("content-type".into(), "application/json".into()));
    Some((headers, body))
}

#[derive(sqlx::FromRow)]
struct DueControl {
    id: String,
    subscription_id: String,
    error_kind: String,
    reason: String,
    attempts: i32,
    created_at: DateTime<Utc>,
    url: String,
    secret: String,
    dialect: Option<String>,
    /// The subscription was subscribed again (or renewed) after this notice
    /// was queued: telling the client it ended would end the new one.
    superseded: bool,
}

/// Send due `terminated` notices (production poster).
pub async fn deliver_control_due(db: &PgPool) -> Result<usize, sqlx::Error> {
    deliver_control_due_with(db, &HttpPoster).await
}

/// [`deliver_control_due`] through any [`Poster`]: one batch, serial inside
/// a subscription, up to 8 subscriptions at once. Returns how many were tried.
pub async fn deliver_control_due_with(db: &PgPool, poster: &dyn Poster) -> Result<usize, sqlx::Error> {
    let mut due: Vec<DueControl> = sqlx::query_as(
        "UPDATE mcp_event_control_outbox o SET next_attempt_at = now() + interval '5 minutes' \
         FROM platform_webhooks w \
         WHERE o.id IN (SELECT p.id FROM mcp_event_control_outbox p JOIN platform_webhooks pw ON pw.id = p.subscription_id \
                        WHERE p.state = 'pending' AND p.next_attempt_at <= now() ORDER BY p.next_attempt_at LIMIT $1 FOR UPDATE OF p SKIP LOCKED) \
           AND w.id = o.subscription_id \
         RETURNING o.id, o.subscription_id, o.error_kind, o.reason, o.attempts, o.created_at, w.url, w.secret, w.events_dialect AS dialect, \
                   (w.deleted_at IS NULL AND w.refresh_before IS DISTINCT FROM o.subscription_refresh_before) AS superseded",
    )
    .bind(BATCH)
    .fetch_all(db)
    .await?;
    let n = due.len();
    due.sort_by(|a, b| (a.created_at, &a.id).cmp(&(b.created_at, &b.id)));
    per_endpoint(due, |c| c.subscription_id.clone(), |c| async move {
        let outcome = deliver_control_one(db, poster, &c).await?;
        DELIVERY_METRICS.record(true, outcome);
        Ok::<(), sqlx::Error>(())
    })
    .await?;
    Ok(n)
}

async fn finish_control(db: &PgPool, id: &str, state: &str, attempts: i32, status: Option<i32>, error: Option<&str>) -> Result<(), sqlx::Error> {
    sqlx::query(
        "UPDATE mcp_event_control_outbox SET state = $2, attempts = $3, last_status = $4, last_error = $5, \
         delivered_at = CASE WHEN $2 = 'delivered' THEN now() ELSE delivered_at END WHERE id = $1",
    )
    .bind(id)
    .bind(state)
    .bind(attempts)
    .bind(status)
    .bind(error)
    .execute(db)
    .await?;
    Ok(())
}

async fn deliver_control_one(db: &PgPool, poster: &dyn Poster, c: &DueControl) -> Result<Outcome, sqlx::Error> {
    if c.superseded {
        finish_control(db, &c.id, "failed", c.attempts, None, Some("subscription renewed")).await?;
        return Ok(Outcome::Failed);
    }
    let code = terminated_code(dialect_from(c.dialect.as_deref()), &c.error_kind);
    let Some((headers, body)) = terminated_request(&c.id, &c.subscription_id, &c.secret, code, &c.reason, Utc::now().timestamp()) else {
        finish_control(db, &c.id, "failed", c.attempts, None, Some("subscription secret unusable")).await?;
        return Ok(Outcome::Failed);
    };
    let attempts = c.attempts + 1;
    match timed_post(poster, &c.url, &headers, &body).await {
        Ok((status, _)) if (200..300).contains(&status) => {
            finish_control(db, &c.id, "delivered", attempts, Some(status as i32), None).await?;
            Ok(Outcome::Delivered)
        }
        // Gone or refused for size: the receiver will never take it.
        Ok((status @ (410 | 413), _)) => {
            finish_control(db, &c.id, "failed", attempts, Some(status as i32), Some(&format!("HTTP {status}"))).await?;
            Ok(Outcome::Failed)
        }
        other => {
            let (status, error) = match other {
                Ok((s, _)) => (Some(s as i32), format!("HTTP {s}")),
                Err(e) => (None, e.message()),
            };
            let give_up = Utc::now() - c.created_at > ChronoDuration::hours(RETRY_WINDOW_HOURS);
            sqlx::query(
                "UPDATE mcp_event_control_outbox SET attempts = $2, last_status = $3, last_error = $4, \
                 state = CASE WHEN $5 THEN 'failed' ELSE 'pending' END, \
                 next_attempt_at = now() + make_interval(secs => $6::float8) WHERE id = $1",
            )
            .bind(&c.id)
            .bind(attempts)
            .bind(status)
            .bind(&error)
            .bind(give_up)
            .bind(backoff_secs(attempts) as f64)
            .execute(db)
            .await?;
            if give_up {
                tracing::info!(subscription = %c.subscription_id, "mcp events: terminated notice not delivered in 24 h: {error}");
            }
            Ok(if give_up { Outcome::Failed } else { Outcome::Retry })
        }
    }
}

/// Test doubles shared with `mcp_edge` tests.
#[cfg(test)]
pub(crate) mod testing {
    use super::*;
    use base64::{engine::general_purpose::STANDARD as B64, Engine};
    use std::collections::HashMap;
    use std::sync::Mutex;

    /// In-memory store with a scripted callback.
    #[derive(Default)]
    pub struct MemStore {
        pub subs: Mutex<HashMap<String, Subscription>>,
        pub challenges: Mutex<Vec<(String, String)>>,
        pub callback: Mutex<Option<CallbackError>>,
    }

    #[async_trait::async_trait]
    impl EventsStore for MemStore {
        async fn get(&self, id: &str) -> Result<Option<Subscription>, String> {
            Ok(self.subs.lock().unwrap().get(id).cloned())
        }
        async fn live_count(&self, p: &Principal) -> Result<i64, String> {
            Ok(self.subs.lock().unwrap().values().filter(|s| &s.principal == p).count() as i64)
        }
        async fn save(&self, s: &Subscription) -> Result<(), String> {
            self.subs.lock().unwrap().insert(s.id.clone(), s.clone());
            Ok(())
        }
        async fn remove(&self, id: &str, _: &str) -> Result<bool, String> {
            Ok(self.subs.lock().unwrap().remove(id).is_some())
        }
        async fn verify_callback(&self, url: &str, secret: &str, _: &str, _: &str) -> Result<(), CallbackError> {
            self.challenges.lock().unwrap().push((url.into(), secret.into()));
            match self.callback.lock().unwrap().clone() {
                Some(e) => Err(e),
                None => Ok(()),
            }
        }
    }

    pub fn secret(b: u8) -> String {
        format!("whsec_{}", B64.encode([b; 32]))
    }

}

#[cfg(test)]
mod tests {
    use super::testing::*;
    use super::*;
    use mcp_protocol::events::codes;
    use base64::{engine::general_purpose::STANDARD as B64, Engine};
    use std::collections::HashMap;
    use std::sync::Mutex;

    fn agents() -> Principal {
        Principal { user_id: "u1".into(), client: "chatgpt".into(), target: "agents".into() }
    }

    fn bot(id: &str) -> Principal {
        Principal { user_id: "u1".into(), client: "chatgpt".into(), target: format!("bot:{id}") }
    }

    fn sub_params(name: &str, args: Value, secret: &str, ttl: Option<Value>) -> Value {
        let mut p = json!({ "name": name, "arguments": args, "delivery": { "mode": "webhook", "url": "https://cb.example.com/hook/1", "secret": secret } });
        if let Some(t) = ttl {
            p["ttlMs"] = t;
        }
        p
    }

    fn t0() -> DateTime<Utc> {
        DateTime::parse_from_rfc3339("2026-10-05T12:00:00Z").unwrap().with_timezone(&Utc)
    }

    async fn sub(store: &MemStore, p: &Principal, params: Value, now: DateTime<Utc>) -> Value {
        handle(store, p, &json!(1), "events/subscribe", &params, now, Dialect::Legacy).await
    }

    #[tokio::test]
    async fn list_is_scoped_to_the_server() {
        let store = MemStore::default();
        let a = handle(&store, &agents(), &json!(1), "events/list", &json!({}), t0(), Dialect::Legacy).await;
        let names: Vec<_> = a["result"]["events"].as_array().unwrap().iter().map(|e| e["name"].as_str().unwrap()).collect();
        assert!(names.contains(&"approval.requested") && !names.contains(&"vendor.ticket.created"));
        assert_eq!(a["result"]["events"][0]["delivery"], json!(["webhook", "poll", "push"]));
        let b = handle(&store, &bot("b1"), &json!(1), "events/list", &json!({}), t0(), Dialect::Legacy).await;
        let names: Vec<_> = b["result"]["events"].as_array().unwrap().iter().map(|e| e["name"].as_str().unwrap()).collect();
        assert!(names.contains(&"vendor.ticket.created") && !names.contains(&"approval.requested"));
    }

    #[tokio::test]
    async fn subscribe_is_idempotent_by_identity_and_verifies_once() {
        let store = MemStore::default();
        let r1 = sub(&store, &agents(), sub_params("approval.requested", json!({ "bot_id": "b1" }), &secret(1), None), t0()).await;
        let id = r1["result"]["id"].as_str().unwrap().to_string();
        assert!(id.starts_with("sub_"));
        assert_eq!(r1["result"]["cursor"], Value::Null);
        assert_eq!(r1["result"]["truncated"], false);
        assert_eq!(r1["result"]["deliveryStatus"]["active"], true);
        assert_eq!(r1["result"]["refreshBefore"], "2026-10-06T12:00:00Z", "24 h default");
        // Same identity, same secret, an hour later: refresh, same id, no new challenge.
        let r2 = sub(&store, &agents(), sub_params("approval.requested", json!({ "bot_id": "b1" }), &secret(1), None), t0() + ChronoDuration::hours(1)).await;
        assert_eq!(r2["result"]["id"], id.as_str());
        assert_eq!(r2["result"]["refreshBefore"], "2026-10-06T13:00:00Z");
        assert_eq!(store.challenges.lock().unwrap().len(), 1);
        assert_eq!(store.subs.lock().unwrap().len(), 1);
        // Different arguments = a different subscription.
        let r3 = sub(&store, &agents(), sub_params("approval.requested", json!({ "bot_id": "b2" }), &secret(1), None), t0()).await;
        assert_ne!(r3["result"]["id"], id.as_str());
        // A stale verification is re-challenged.
        sub(&store, &agents(), sub_params("approval.requested", json!({ "bot_id": "b1" }), &secret(1), None), t0() + ChronoDuration::hours(30)).await;
        assert_eq!(store.challenges.lock().unwrap().len(), 3);
    }

    #[tokio::test]
    async fn refresh_with_a_new_secret_rotates_and_keeps_the_old_one_for_the_grace_window() {
        let store = MemStore::default();
        let r = sub(&store, &agents(), sub_params("thread.needs_user", json!({}), &secret(1), None), t0()).await;
        let id = r["result"]["id"].as_str().unwrap().to_string();
        let later = t0() + ChronoDuration::minutes(5);
        sub(&store, &agents(), sub_params("thread.needs_user", json!({}), &secret(2), None), later).await;
        let s = store.subs.lock().unwrap().get(&id).cloned().unwrap();
        assert_eq!(s.secret, secret(2));
        assert_eq!(s.previous_secret.as_deref(), Some(secret(1).as_str()));
        assert_eq!(s.previous_secret_until, Some(later + ROTATION_GRACE));
        assert_eq!(store.challenges.lock().unwrap().last().unwrap().1, secret(2), "the new secret is challenged");
    }

    #[tokio::test]
    async fn ttl_rules() {
        let store = MemStore::default();
        let cases = [
            (Some(json!(3_600_000)), "2026-10-05T13:00:00Z"),
            (Some(Value::Null), "2026-10-12T12:00:00Z"),
            (Some(json!(10)), "2026-10-05T12:01:00Z"),
            (Some(json!(99_999_999_999u64)), "2026-10-12T12:00:00Z"),
        ];
        for (i, (ttl, want)) in cases.into_iter().enumerate() {
            let r = sub(&store, &agents(), sub_params("approval.requested", json!({ "thread_id": format!("t{i}") }), &secret(1), ttl), t0()).await;
            assert_eq!(r["result"]["refreshBefore"], want, "{r}");
        }
    }

    #[tokio::test]
    async fn validation_errors_use_the_extension_codes() {
        let store = MemStore::default();
        let code = |v: &Value| v["error"]["code"].as_i64().unwrap();
        let unknown = sub(&store, &agents(), sub_params("nope.event", json!({}), &secret(1), None), t0()).await;
        assert_eq!((code(&unknown), unknown["error"]["message"].as_str(), unknown["error"]["data"]["kind"].as_str()), (codes::NOT_FOUND, Some("NotFound"), Some("event")));
        // Platform-only and bot-only events are not on the agents server.
        assert_eq!(code(&sub(&store, &agents(), sub_params("message.status", json!({}), &secret(1), None), t0()).await), codes::NOT_FOUND);
        assert_eq!(code(&sub(&store, &agents(), sub_params("vendor.ticket.created", json!({}), &secret(1), None), t0()).await), codes::NOT_FOUND);
        let mut poll = sub_params("approval.requested", json!({}), &secret(1), None);
        poll["delivery"]["mode"] = json!("poll");
        let unsupported = sub(&store, &agents(), poll, t0()).await;
        assert_eq!((code(&unsupported), unsupported["error"]["data"]["value"].as_str()), (codes::UNSUPPORTED, Some("poll")));
        let short = format!("whsec_{}", B64.encode([1u8; 8]));
        assert_eq!(code(&sub(&store, &agents(), sub_params("approval.requested", json!({}), &short, None), t0()).await), -32602);
        let mut private = sub_params("approval.requested", json!({}), &secret(1), None);
        private["delivery"]["url"] = json!("https://10.0.0.1/x");
        assert_eq!(code(&sub(&store, &agents(), private, t0()).await), -32602);
        assert_eq!(code(&sub(&store, &agents(), sub_params("approval.requested", json!({ "evil": "x" }), &secret(1), None), t0()).await), -32602);
        assert!(store.challenges.lock().unwrap().is_empty(), "nothing invalid is ever challenged");
    }

    #[tokio::test]
    async fn a_failed_challenge_is_32015_with_the_reason_and_nothing_is_stored() {
        let store = MemStore::default();
        *store.callback.lock().unwrap() = Some(CallbackError::Endpoint(ev::callback_reasons::CHALLENGE_FAILED));
        let r = sub(&store, &agents(), sub_params("approval.requested", json!({}), &secret(1), None), t0()).await;
        assert_eq!(r["error"]["code"], codes::CALLBACK_ENDPOINT_ERROR);
        assert_eq!(r["error"]["message"], "CallbackEndpointError");
        assert_eq!(r["error"]["data"]["reason"], "challenge_failed");
        assert!(store.subs.lock().unwrap().is_empty());
        *store.callback.lock().unwrap() = Some(CallbackError::Endpoint(ev::callback_reasons::TIMEOUT));
        let r = sub(&store, &agents(), sub_params("approval.requested", json!({}), &secret(1), None), t0()).await;
        assert_eq!(r["error"]["data"]["reason"], "timeout");
    }

    #[tokio::test]
    async fn a_bot_connector_is_bound_to_its_bot() {
        let store = MemStore::default();
        let r = sub(&store, &bot("b1"), sub_params("vendor.ticket.created", json!({}), &secret(1), None), t0()).await;
        let id = r["result"]["id"].as_str().unwrap().to_string();
        assert_eq!(store.subs.lock().unwrap()[&id].arguments, json!({ "bot_id": "b1" }));
        // Naming its own bot is the same subscription; another bot is Forbidden.
        let same = sub(&store, &bot("b1"), sub_params("vendor.ticket.created", json!({ "bot_id": "b1" }), &secret(1), None), t0()).await;
        assert_eq!(same["result"]["id"], id.as_str());
        let other = sub(&store, &bot("b1"), sub_params("vendor.ticket.created", json!({ "bot_id": "b2" }), &secret(1), None), t0()).await;
        assert_eq!(other["error"]["code"], codes::FORBIDDEN);
        // The same callback for another bot's connector is a different subscription.
        let b2 = sub(&store, &bot("b2"), sub_params("vendor.ticket.created", json!({}), &secret(1), None), t0()).await;
        assert_ne!(b2["result"]["id"], id.as_str());
    }

    #[tokio::test]
    async fn another_bots_id_is_forbidden_with_the_code_set_of_the_dialect() {
        let store = MemStore::default();
        let params = sub_params("vendor.ticket.created", json!({ "bot_id": "b2" }), &secret(1), None);
        let legacy = handle(&store, &bot("b1"), &json!(1), "events/subscribe", &params, t0(), Dialect::Legacy).await;
        assert_eq!((legacy["error"]["code"].as_i64(), legacy["error"]["message"].as_str()), (Some(-32012), Some("Forbidden")));
        let official = handle(&store, &bot("b1"), &json!(1), "events/subscribe", &params, t0(), Dialect::Official).await;
        assert_eq!((official["error"]["code"].as_i64(), official["error"]["message"].as_str()), (Some(-32024), Some("Forbidden")));
    }

    #[tokio::test]
    async fn an_unknown_event_is_not_found_in_the_dialects_code() {
        let store = MemStore::default();
        let params = sub_params("nope.event", json!({}), &secret(1), None);
        let legacy = handle(&store, &agents(), &json!(1), "events/subscribe", &params, t0(), Dialect::Legacy).await;
        let official = handle(&store, &agents(), &json!(1), "events/subscribe", &params, t0(), Dialect::Official).await;
        assert_eq!(legacy["error"]["code"], -32011);
        assert_eq!((official["error"]["code"].as_i64(), official["error"]["message"].as_str()), (Some(-32023), Some("NotFound")));
        // Invalid params stay -32602 in both.
        let bad = handle(&store, &agents(), &json!(1), "events/subscribe", &json!({ "name": 5 }), t0(), Dialect::Official).await;
        assert_eq!(bad["error"]["code"], -32602);
    }

    #[test]
    fn the_dialect_is_picked_from_the_request_not_the_client_name() {
        use mcp_protocol::Era;
        let legacy_era = Era::Legacy { version: Some("2025-06-18".into()) };
        let modern = Era::Modern { version: "2026-07-28".into(), client_capabilities: json!({}) };
        let none = json!({});
        assert_eq!(pick_dialect(&legacy_era, &none), Dialect::Legacy);
        assert_eq!(pick_dialect(&Era::Legacy { version: None }, &none), Dialect::Legacy);
        // ChatGPT: 2026-07-28, no events extension declared -> keeps -32015 etc.
        assert_eq!(pick_dialect(&modern, &none), Dialect::Legacy);
        let declared = json!({ "_meta": { "io.modelcontextprotocol/clientCapabilities": { "extensions": { "io.modelcontextprotocol/events": {} } } } });
        assert_eq!(pick_dialect(&legacy_era, &declared), Dialect::Official);
        let modern_declared = Era::Modern { version: "2026-07-28".into(), client_capabilities: json!({ "extensions": { "io.modelcontextprotocol/events": {} } }) };
        assert_eq!(pick_dialect(&modern_declared, &none), Dialect::Official);
        let other_ext = json!({ "_meta": { "io.modelcontextprotocol/clientCapabilities": { "extensions": { "io.modelcontextprotocol/ui": {} } } } });
        assert_eq!(pick_dialect(&legacy_era, &other_ext), Dialect::Legacy);
    }

    #[tokio::test]
    async fn events_list_has_the_routine_and_alert_events_for_agents_only() {
        let store = MemStore::default();
        let names = |v: Value| v["result"]["events"].as_array().unwrap().iter().map(|e| e["name"].as_str().unwrap().to_string()).collect::<Vec<_>>();
        let a = names(handle(&store, &agents(), &json!(1), "events/list", &json!({}), t0(), Dialect::Official).await);
        let b = names(handle(&store, &bot("b1"), &json!(1), "events/list", &json!({}), t0(), Dialect::Official).await);
        for n in ["routine.failed", "routine.paused", "computer.alert"] {
            assert!(a.iter().any(|x| x == n) && !b.iter().any(|x| x == n), "{n}");
        }
    }

    #[tokio::test]
    async fn quota_is_per_principal() {
        let store = MemStore::default();
        for i in 0..MAX_SUBSCRIPTIONS {
            let r = sub(&store, &agents(), sub_params("approval.requested", json!({ "thread_id": format!("t{i}") }), &secret(1), None), t0()).await;
            assert!(r.get("result").is_some());
        }
        let over = sub(&store, &agents(), sub_params("approval.requested", json!({ "thread_id": "one-more" }), &secret(1), None), t0()).await;
        assert_eq!((over["error"]["code"].as_i64(), over["error"]["data"]["limit"].as_str()), (Some(codes::RESOURCE_EXHAUSTED), Some("subscriptions")));
        // Refreshing an existing one is still fine; another principal has its own quota.
        assert!(sub(&store, &agents(), sub_params("approval.requested", json!({ "thread_id": "t0" }), &secret(1), None), t0()).await.get("result").is_some());
        assert!(sub(&store, &bot("b1"), sub_params("thread.needs_user", json!({}), &secret(1), None), t0()).await.get("result").is_some());
    }

    #[tokio::test]
    async fn unsubscribe_is_idempotent_and_binds_like_subscribe() {
        let store = MemStore::default();
        sub(&store, &bot("b1"), sub_params("thread.needs_user", json!({}), &secret(1), None), t0()).await;
        let un = json!({ "name": "thread.needs_user", "arguments": {}, "delivery": { "url": "https://cb.example.com/hook/1" } });
        assert_eq!(handle(&store, &bot("b1"), &json!(2), "events/unsubscribe", &un, t0(), Dialect::Legacy).await["result"], json!({}));
        assert!(store.subs.lock().unwrap().is_empty());
        assert_eq!(handle(&store, &bot("b1"), &json!(3), "events/unsubscribe", &un, t0(), Dialect::Legacy).await["result"], json!({}));
        let unknown = json!({ "name": "x.y", "delivery": { "url": "https://cb.example.com/hook/1" } });
        assert_eq!(handle(&store, &bot("b1"), &json!(4), "events/unsubscribe", &unknown, t0(), Dialect::Legacy).await["result"], json!({}));
    }

    #[test]
    fn terminated_is_signed_standard_webhooks_with_the_subscription_header() {
        let code = terminated_code(Dialect::Legacy, KIND_FORBIDDEN);
        let (headers, body) = terminated_request("msg_terminated_1", "sub_abc", &secret(3), code, "approval_revoked", 1_700_000_000).unwrap();
        let h: HashMap<_, _> = headers.into_iter().collect();
        let v: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(v["type"], "terminated");
        assert_eq!(v["error"]["code"], codes::FORBIDDEN);
        assert_eq!(v["error"]["message"], "Forbidden");
        assert_eq!(v["error"]["data"]["reason"], "approval_revoked");
        assert_eq!(h["X-MCP-Subscription-Id"], "sub_abc");
        assert_eq!(h["webhook-id"], "msg_terminated_1");
        let key = mcp_protocol::webhooks::parse_secret(&secret(3)).unwrap();
        assert!(mcp_protocol::webhooks::verify(&key, &h["webhook-id"], &h["webhook-timestamp"], &h["webhook-signature"], &body, 1_700_000_000).is_ok());
    }

    // ── Postgres: the real store, the delivery worker, revoke ─────────────────

    mod pg {
        use super::*;
        use crate::routes::platform_v1::events::{deliver_due_with, envelope, sign, Poster};
        use crate::routes::test_support::{events_backbone_schema, test_pool};

        /// Records every POST and answers with a scripted status per URL.
        #[derive(Default)]
        struct Rec {
            sent: Mutex<Vec<(String, HashMap<String, String>, Vec<u8>)>>,
            status: Mutex<HashMap<String, u16>>,
        }

        #[async_trait::async_trait]
        impl Poster for Rec {
            async fn post(&self, url: &str, headers: &[(String, String)], body: &[u8]) -> Result<(u16, Vec<u8>), PostError> {
                self.sent.lock().unwrap().push((url.into(), headers.iter().cloned().collect(), body.to_vec()));
                Ok((self.status.lock().unwrap().get(url).copied().unwrap_or(200), vec![]))
            }
        }

        async fn db() -> PgPool {
            let db = test_pool().await;
            events_backbone_schema(&db).await;
            // Twice: 057 must be re-runnable.
            sqlx::raw_sql(&include_str!("../../migrations_pg/057_allternit_events_backbone.sql").replace("public.", "")).execute(&db).await.unwrap();
            db
        }

        #[tokio::test]
        async fn replay_is_scoped_filtered_and_keeps_pending_cursor_safe() {
            let db=db().await;
            let p=agents();
            let id=subscribe_pg(&db,&p,"message.received",json!({"bot_id":"b1"}),"https://93.184.216.34/replay",&secret(1),Utc::now()).await;
            let store=PgEventsStore{db:&db};
            let sub=store.get(&id).await.unwrap().unwrap();
            let (start,truncated)=store.replay(&sub,None).await.unwrap();
            assert!(!truncated);
            sqlx::query("UPDATE platform_webhooks SET refresh_before=now()-interval '1 minute' WHERE id=$1").bind(&id).execute(&db).await.unwrap();
            let wanted=allternit_events::emit_user_event(&db,&p.user_id,"message.received",&json!({"bot_id":"b1","text":"a"}),None,"replay-test",Some("a")).await.unwrap().unwrap();
            allternit_events::emit_user_event(&db,&p.user_id,"message.received",&json!({"bot_id":"b2","text":"foreign bot"}),None,"replay-test",Some("b")).await.unwrap();
            allternit_events::emit_user_event(&db,"another-owner","message.received",&json!({"bot_id":"b1","text":"foreign owner"}),None,"replay-test",Some("c")).await.unwrap();
            sqlx::query("UPDATE platform_webhooks SET refresh_before=now()+interval '1 day' WHERE id=$1").bind(&id).execute(&db).await.unwrap();
            let (safe,_) = store.replay(&sub,start.as_deref()).await.unwrap();
            let rows:Vec<String>=sqlx::query_scalar("SELECT event_id FROM platform_webhook_deliveries WHERE webhook_id=$1").bind(&id).fetch_all(&db).await.unwrap();
            assert_eq!(rows,vec![wanted]);
            assert_eq!(safe,start,"Cursor must not skip the retained event still awaiting delivery");
            store.replay(&sub,start.as_deref()).await.unwrap();
            assert_eq!(sqlx::query_scalar::<_,i64>("SELECT count(*) FROM platform_webhook_deliveries WHERE webhook_id=$1").bind(&id).fetch_one(&db).await.unwrap(),1);
            assert!(store.replay(&sub,Some("mcp1:another-subscription:0")).await.is_err());
            sqlx::query("UPDATE platform_events SET created_at=now()-interval '8 days' WHERE source='replay-test'").execute(&db).await.unwrap();
            assert!(store.replay(&sub,start.as_deref()).await.unwrap().1);
        }

        /// Subscribe through the real Postgres store (challenge scripted OK).
        struct PgOk<'a>(PgEventsStore<'a>);
        #[async_trait::async_trait]
        impl EventsStore for PgOk<'_> {
            async fn get(&self, id: &str) -> Result<Option<Subscription>, String> { self.0.get(id).await }
            async fn live_count(&self, p: &Principal) -> Result<i64, String> { self.0.live_count(p).await }
            async fn save(&self, s: &Subscription) -> Result<(), String> { self.0.save(s).await }
            async fn replay(&self,s:&Subscription,cursor:Option<&str>)->Result<(Option<String>,bool),String>{self.0.replay(s,cursor).await}
            async fn remove(&self, id: &str, r: &str) -> Result<bool, String> { self.0.remove(id, r).await }
            async fn verify_callback(&self, _: &str, _: &str, _: &str, _: &str) -> Result<(), CallbackError> { Ok(()) }
        }

        async fn subscribe_pg(db: &PgPool, p: &Principal, name: &str, args: Value, url: &str, secret: &str, now: DateTime<Utc>) -> String {
            subscribe_pg_in(db, p, name, args, url, secret, now, Dialect::Legacy).await
        }

        #[allow(clippy::too_many_arguments)]
        async fn subscribe_pg_in(db: &PgPool, p: &Principal, name: &str, args: Value, url: &str, secret: &str, now: DateTime<Utc>, dialect: Dialect) -> String {
            let store = PgOk(PgEventsStore { db });
            let mut params = sub_params(name, args, secret, None);
            params["delivery"]["url"] = json!(url);
            let r = handle(&store, p, &json!(1), "events/subscribe", &params, now, dialect).await;
            r["result"]["id"].as_str().unwrap_or_else(|| panic!("{r}")).to_string()
        }

        #[tokio::test]
        async fn store_round_trip_refresh_and_unsubscribe() {
            let db = db().await;
            let now = Utc::now();
            let id = subscribe_pg(&db, &agents(), "approval.requested", json!({ "bot_id": "b1" }), "https://93.184.216.34/a", &secret(1), now).await;
            let again = subscribe_pg(&db, &agents(), "approval.requested", json!({ "bot_id": "b1" }), "https://93.184.216.34/a", &secret(2), now).await;
            assert_eq!(id, again);
            let store = PgEventsStore { db: &db };
            let s = store.get(&id).await.unwrap().unwrap();
            assert_eq!((s.name.as_str(), s.secret.clone(), s.previous_secret.clone()), ("approval.requested", secret(2), Some(secret(1))));
            assert_eq!(s.arguments, json!({ "bot_id": "b1" }));
            assert_eq!(store.live_count(&agents()).await.unwrap(), 1);
            let n: i64 = sqlx::query_scalar("SELECT count(*) FROM platform_webhooks").fetch_one(&db).await.unwrap();
            assert_eq!(n, 1);
            assert!(store.remove(&id, "unsubscribed").await.unwrap());
            assert!(store.get(&id).await.unwrap().is_none());
            assert!(!store.remove(&id, "unsubscribed").await.unwrap());
            // Subscribing again revives the same row.
            subscribe_pg(&db, &agents(), "approval.requested", json!({ "bot_id": "b1" }), "https://93.184.216.34/a", &secret(2), now).await;
            assert!(store.get(&id).await.unwrap().is_some());
        }

        #[tokio::test]
        async fn mcp_deliveries_are_standard_webhooks_signed_and_filtered_by_arguments() {
            let db = db().await;
            let now = Utc::now();
            let b1 = subscribe_pg(&db, &agents(), "message.received", json!({ "bot_id": "b1" }), "https://93.184.216.34/b1", &secret(1), now).await;
            subscribe_pg(&db, &agents(), "message.received", json!({ "bot_id": "b2" }), "https://93.184.216.34/b2", &secret(1), now).await;
            let evt = allternit_events::emit_user_event(&db, "u1", "message.received", &json!({ "bot_id": "b1", "text": "hi" }), Some(now), "runtime:rt", Some("e1")).await.unwrap().unwrap();
            // Another user's event never reaches u1's subscriptions.
            allternit_events::emit_user_event(&db, "u2", "message.received", &json!({ "bot_id": "b1" }), None, "runtime:rt2", Some("e1")).await.unwrap();
            let rec = Rec::default();
            assert_eq!(deliver_due_with(&db, &rec).await.unwrap(), 1);
            let sent = rec.sent.lock().unwrap();
            let (url, h, body) = &sent[0];
            assert_eq!(url, "https://93.184.216.34/b1");
            assert_eq!(h["X-MCP-Subscription-Id"], b1);
            assert_eq!(h["webhook-id"], evt, "webhook-id is the event id, stable across retries");
            let v: Value = serde_json::from_slice(body).unwrap();
            assert_eq!((v["eventId"].as_str(), v["name"].as_str(), v["data"]["text"].as_str()), (Some(evt.as_str()), Some("message.received"), Some("hi")));
            assert!(v["cursor"].as_str().is_some_and(|c|c.starts_with("mcp1:")));
            assert!(v["timestamp"].as_str().unwrap().ends_with('Z'));
            // Signed with the current key and, during the rotation window, the previous one too.
            let key = mcp_protocol::webhooks::parse_secret(&secret(1)).unwrap();
            assert!(mcp_protocol::webhooks::verify(&key, &h["webhook-id"], &h["webhook-timestamp"], &h["webhook-signature"], body, Utc::now().timestamp()).is_ok());
            assert!(!h.contains_key("allternit-signature"));
        }

        #[tokio::test]
        async fn a_rotated_secret_dual_signs_during_the_grace_window() {
            let db = db().await;
            let now = Utc::now();
            subscribe_pg(&db, &agents(), "thread.needs_user", json!({}), "https://93.184.216.34/r", &secret(1), now).await;
            subscribe_pg(&db, &agents(), "thread.needs_user", json!({}), "https://93.184.216.34/r", &secret(2), now).await;
            allternit_events::emit_user_event(&db, "u1", "thread.needs_user", &json!({}), None, "cloud", None).await.unwrap();
            let rec = Rec::default();
            deliver_due_with(&db, &rec).await.unwrap();
            let sent = rec.sent.lock().unwrap();
            let (_, h, body) = &sent[0];
            assert_eq!(h["webhook-signature"].split(' ').count(), 2);
            for s in [secret(1), secret(2)] {
                let key = mcp_protocol::webhooks::parse_secret(&s).unwrap();
                assert!(mcp_protocol::webhooks::verify(&key, &h["webhook-id"], &h["webhook-timestamp"], &h["webhook-signature"], body, Utc::now().timestamp()).is_ok());
            }
        }

        #[tokio::test]
        async fn gone_ends_the_subscription_413_is_not_retried_and_5xx_is() {
            let db = db().await;
            let now = Utc::now();
            let gone = subscribe_pg(&db, &agents(), "call.ended", json!({ "bot_id": "g" }), "https://93.184.216.34/gone", &secret(1), now).await;
            subscribe_pg(&db, &agents(), "call.ended", json!({ "bot_id": "t" }), "https://93.184.216.34/big", &secret(1), now).await;
            subscribe_pg(&db, &agents(), "call.ended", json!({ "bot_id": "f" }), "https://93.184.216.34/flaky", &secret(1), now).await;
            for bot in ["g", "t", "f"] {
                allternit_events::emit_user_event(&db, "u1", "call.ended", &json!({ "bot_id": bot }), None, "cloud", None).await.unwrap();
            }
            let rec = Rec::default();
            rec.status.lock().unwrap().extend([("https://93.184.216.34/gone".to_string(), 410), ("https://93.184.216.34/big".to_string(), 413), ("https://93.184.216.34/flaky".to_string(), 503)]);
            assert_eq!(deliver_due_with(&db, &rec).await.unwrap(), 3);
            let rows: Vec<(String, String, i32)> = sqlx::query_as("SELECT w.url, d.state, d.attempts FROM platform_webhook_deliveries d JOIN platform_webhooks w ON w.id = d.webhook_id ORDER BY w.url").fetch_all(&db).await.unwrap();
            assert_eq!(rows, vec![
                ("https://93.184.216.34/big".into(), "failed".into(), 1),
                ("https://93.184.216.34/flaky".into(), "pending".into(), 1),
                ("https://93.184.216.34/gone".into(), "failed".into(), 1),
            ]);
            let (ended, reason): (bool, Option<String>) = sqlx::query_as("SELECT deleted_at IS NOT NULL, deactivated_reason FROM platform_webhooks WHERE id = $1").bind(&gone).fetch_one(&db).await.unwrap();
            assert!(ended);
            assert_eq!(reason.as_deref(), Some("gone"));
            // A gone subscription gets nothing further.
            allternit_events::emit_user_event(&db, "u1", "call.ended", &json!({ "bot_id": "g" }), None, "cloud", None).await.unwrap();
            let to_gone: i64 = sqlx::query_scalar("SELECT count(*) FROM platform_webhook_deliveries WHERE webhook_id = $1").bind(&gone).fetch_one(&db).await.unwrap();
            assert_eq!(to_gone, 1);
        }

        #[tokio::test]
        async fn oversize_and_expired_deliveries_are_never_sent() {
            let db = db().await;
            let now = Utc::now();
            let id = subscribe_pg(&db, &agents(), "usage.threshold", json!({}), "https://93.184.216.34/u", &secret(1), now).await;
            let big = json!({ "blob": "x".repeat(mcp_protocol::events::MAX_EVENT_BYTES) });
            allternit_events::emit_user_event(&db, "u1", "usage.threshold", &big, None, "cloud", None).await.unwrap();
            allternit_events::emit_user_event(&db, "u1", "usage.threshold", &json!({ "meter": "m" }), None, "cloud", None).await.unwrap();
            sqlx::query("UPDATE platform_webhooks SET refresh_before = now() - interval '1 second' WHERE id = $1").bind(&id).execute(&db).await.unwrap();
            let rec = Rec::default();
            deliver_due_with(&db, &rec).await.unwrap();
            assert!(rec.sent.lock().unwrap().is_empty());
            let errors: Vec<String> = sqlx::query_scalar("SELECT last_error FROM platform_webhook_deliveries WHERE state = 'failed' ORDER BY last_error").fetch_all(&db).await.unwrap();
            assert_eq!(errors.len(), 2);
            assert!(errors.iter().any(|e| e.contains("256 KiB")) || errors.iter().all(|e| e.contains("expired")), "{errors:?}");
            // An expired subscription isn't fanned out to at all.
            allternit_events::emit_user_event(&db, "u1", "usage.threshold", &json!({}), None, "cloud", None).await.unwrap();
            let n: i64 = sqlx::query_scalar("SELECT count(*) FROM platform_webhook_deliveries").fetch_one(&db).await.unwrap();
            assert_eq!(n, 2);
        }

        #[tokio::test]
        async fn revoking_the_approval_ends_only_that_principals_subscriptions() {
            let db = db().await;
            let now = Utc::now();
            let mine = subscribe_pg(&db, &agents(), "approval.requested", json!({}), "https://93.184.216.34/m", &secret(1), now).await;
            let other_client = Principal { client: "claude".into(), ..agents() };
            let theirs = subscribe_pg(&db, &other_client, "approval.requested", json!({}), "https://93.184.216.34/m", &secret(1), now).await;
            let bot_sub = subscribe_pg(&db, &bot("b1"), "thread.needs_user", json!({}), "https://93.184.216.34/m", &secret(1), now).await;
            allternit_events::emit_user_event(&db, "u1", "approval.requested", &json!({}), None, "cloud", None).await.unwrap();
            assert_eq!(terminate_principal(&db, "u1", "chatgpt", "agents", "approval_revoked").await.unwrap(), 1);
            let live: Vec<String> = sqlx::query_scalar("SELECT id FROM platform_webhooks WHERE deleted_at IS NULL ORDER BY id").fetch_all(&db).await.unwrap();
            let mut want = vec![theirs, bot_sub];
            want.sort();
            assert_eq!(live, want);
            let (reason,): (Option<String>,) = sqlx::query_as("SELECT deactivated_reason FROM platform_webhooks WHERE id = $1").bind(&mine).fetch_one(&db).await.unwrap();
            assert_eq!(reason.as_deref(), Some("approval_revoked"));
            // Its queued delivery is dropped, the other client's still goes.
            let pending: Vec<String> = sqlx::query_scalar("SELECT webhook_id FROM platform_webhook_deliveries WHERE state = 'pending'").fetch_all(&db).await.unwrap();
            assert!(!pending.contains(&mine) && pending.len() == 1);
        }

        #[tokio::test]
        async fn the_owner_sees_and_ends_only_their_own_subscriptions() {
            let db = db().await;
            let now = Utc::now();
            let ok = subscribe_pg(&db, &agents(), "approval.requested", json!({ "bot_id": "b1" }), "https://93.184.216.34/ok", &secret(1), now).await;
            let flaky = subscribe_pg(&db, &agents(), "thread.needs_user", json!({}), "https://93.184.216.34/flaky", &secret(1), now).await;
            let someone_else = Principal { user_id: "u2".into(), ..agents() };
            let theirs = subscribe_pg(&db, &someone_else, "approval.requested", json!({}), "https://93.184.216.34/u2", &secret(1), now).await;

            allternit_events::emit_user_event(&db, "u1", "approval.requested", &json!({ "bot_id": "b1" }), None, "cloud", None).await.unwrap();
            allternit_events::emit_user_event(&db, "u1", "thread.needs_user", &json!({}), None, "cloud", None).await.unwrap();
            let rec = Rec::default();
            rec.status.lock().unwrap().insert("https://93.184.216.34/flaky".into(), 503);
            assert_eq!(deliver_due_with(&db, &rec).await.unwrap(), 2);

            let mine = owner_subscriptions(&db, "u1").await.unwrap();
            assert_eq!(mine.iter().map(|s| s.id.as_str()).collect::<Vec<_>>().len(), 2);
            assert!(!mine.iter().any(|s| s.id == theirs));
            let a = mine.iter().find(|s| s.id == ok).unwrap();
            assert_eq!((a.client.as_str(), a.target.as_str(), a.name.as_str(), &a.arguments), ("chatgpt", "agents", "approval.requested", &json!({ "bot_id": "b1" })));
            assert!(a.last_delivery_at.is_some() && a.last_error.is_none() && a.active(Utc::now()));
            let f = mine.iter().find(|s| s.id == flaky).unwrap();
            assert!(f.last_delivery_at.is_none() && f.last_error.is_some(), "{f:?}");
            // The owner view never carries the callback or secret.
            let j = a.to_json(Utc::now());
            assert_eq!(j["active"], json!(true));
            assert!(j.get("url").is_none() && j.get("secret").is_none());
            for key in ["id", "name", "arguments", "createdAt", "refreshBefore", "lastDeliveryAt", "lastError"] {
                assert!(j.get(key).is_some(), "{key}");
            }

            // A later success clears the shown error.
            rec.status.lock().unwrap().insert("https://93.184.216.34/flaky".into(), 200);
            sqlx::query("UPDATE platform_webhook_deliveries SET next_attempt_at = now()").execute(&db).await.unwrap();
            deliver_due_with(&db, &rec).await.unwrap();
            let f = owner_subscriptions(&db, "u1").await.unwrap().into_iter().find(|s| s.id == flaky).unwrap();
            assert!(f.last_delivery_at.is_some() && f.last_error.is_none(), "{f:?}");

            // Past its TTL: still listed, not active.
            sqlx::query("UPDATE platform_webhooks SET refresh_before = now() - interval '1 second' WHERE id = $1").bind(&flaky).execute(&db).await.unwrap();
            let f = owner_subscriptions(&db, "u1").await.unwrap().into_iter().find(|s| s.id == flaky).unwrap();
            assert!(!f.active(Utc::now()));

            // Someone else can't end it, and isn't told it exists.
            assert!(!end_owner_subscription(&db, "u2", &ok).await.unwrap());
            assert!(end_owner_subscription(&db, "u1", &ok).await.unwrap());
            assert!(!end_owner_subscription(&db, "u1", &ok).await.unwrap(), "already ended");
            let (reason,): (Option<String>,) = sqlx::query_as("SELECT deactivated_reason FROM platform_webhooks WHERE id = $1").bind(&ok).fetch_one(&db).await.unwrap();
            assert_eq!(reason.as_deref(), Some(REASON_ENDED_BY_OWNER));
            let left: Vec<String> = owner_subscriptions(&db, "u1").await.unwrap().into_iter().map(|s| s.id).collect();
            assert_eq!(left, vec![flaky]);
            assert_eq!(owner_subscriptions(&db, "u2").await.unwrap().len(), 1);
            // Ending one doesn't stop the others' events.
            allternit_events::emit_user_event(&db, "u1", "approval.requested", &json!({ "bot_id": "b1" }), None, "cloud", None).await.unwrap();
            let to_ended: i64 = sqlx::query_scalar("SELECT count(*) FROM platform_webhook_deliveries WHERE webhook_id = $1").bind(&ok).fetch_one(&db).await.unwrap();
            assert_eq!(to_ended, 1);
        }

        #[test]
        fn an_owner_ended_subscription_gets_a_signed_terminated_envelope() {
            let code = terminated_code(Dialect::Official, KIND_FORBIDDEN);
            let (headers, body) = terminated_request("msg_terminated_2", "sub_x", &secret(4), code, REASON_ENDED_BY_OWNER, 1_700_000_000).unwrap();
            let h: HashMap<String, String> = headers.into_iter().collect();
            let v: Value = serde_json::from_slice(&body).unwrap();
            // Official dialect: -32024, still named Forbidden (not the legacy-only `code_name` fallback).
            assert_eq!((v["error"]["code"].as_i64(), v["error"]["message"].as_str()), (Some(-32024), Some("Forbidden")));
            assert_eq!(v["error"]["data"]["reason"], json!("ended_by_owner"));
            let key = mcp_protocol::webhooks::parse_secret(&secret(4)).unwrap();
            assert!(mcp_protocol::webhooks::verify(&key, &h["webhook-id"], &h["webhook-timestamp"], &h["webhook-signature"], &body, 1_700_000_000).is_ok());
        }

        async fn outbox_row(db: &PgPool, subscription_id: &str) -> (String, i32) {
            sqlx::query_as("SELECT state, attempts FROM mcp_event_control_outbox WHERE subscription_id = $1").bind(subscription_id).fetch_one(db).await.unwrap()
        }

        #[tokio::test]
        async fn a_terminated_notice_is_retried_until_delivered_with_one_webhook_id() {
            let db = db().await;
            let url = "https://93.184.216.34/t";
            let id = subscribe_pg_in(&db, &agents(), "approval.requested", json!({}), url, &secret(1), Utc::now(), Dialect::Official).await;
            assert!(end_owner_subscription(&db, "u1", &id).await.unwrap());
            let rec = Rec::default();
            rec.status.lock().unwrap().insert(url.into(), 503);
            assert_eq!(deliver_control_due_with(&db, &rec).await.unwrap(), 1);
            assert_eq!(outbox_row(&db, &id).await, ("pending".to_string(), 1));
            // The backoff holds it until it is due again.
            assert_eq!(deliver_control_due_with(&db, &rec).await.unwrap(), 0);
            sqlx::query("UPDATE mcp_event_control_outbox SET next_attempt_at = now()").execute(&db).await.unwrap();
            rec.status.lock().unwrap().insert(url.into(), 200);
            assert_eq!(deliver_control_due_with(&db, &rec).await.unwrap(), 1);
            assert_eq!(outbox_row(&db, &id).await, ("delivered".to_string(), 2));
            {
                let sent = rec.sent.lock().unwrap();
                assert_eq!(sent.len(), 2);
                let (to, h, body) = &sent[1];
                assert_eq!(to, url);
                assert!(h["webhook-id"].starts_with("msg_terminated_"));
                assert_eq!(h["webhook-id"], sent[0].1["webhook-id"], "one webhook-id across retries");
                assert_eq!(h["X-MCP-Subscription-Id"], id);
                let v: Value = serde_json::from_slice(body).unwrap();
                assert_eq!(v["type"], "terminated");
                // Made in the official dialect, so the official Forbidden.
                assert_eq!((v["error"]["code"].as_i64(), v["error"]["message"].as_str()), (Some(-32024), Some("Forbidden")));
                assert_eq!(v["error"]["data"]["reason"], json!(REASON_ENDED_BY_OWNER));
                let key = mcp_protocol::webhooks::parse_secret(&secret(1)).unwrap();
                assert!(mcp_protocol::webhooks::verify(&key, &h["webhook-id"], &h["webhook-timestamp"], &h["webhook-signature"], body, Utc::now().timestamp()).is_ok());
            }
            // Delivered: never sent again.
            sqlx::query("UPDATE mcp_event_control_outbox SET next_attempt_at = now()").execute(&db).await.unwrap();
            assert_eq!(deliver_control_due_with(&db, &rec).await.unwrap(), 0);
        }

        #[tokio::test]
        async fn a_subscription_past_its_ttl_gets_exactly_one_terminated() {
            let db = db().await;
            let url = "https://93.184.216.34/x";
            let id = subscribe_pg(&db, &agents(), "thread.needs_user", json!({}), url, &secret(1), Utc::now()).await;
            subscribe_pg(&db, &agents(), "thread.needs_user", json!({}), "https://93.184.216.34/live", &secret(1), Utc::now()).await;
            sqlx::query("UPDATE platform_webhooks SET refresh_before = now() - interval '1 minute' WHERE id = $1").bind(&id).execute(&db).await.unwrap();
            assert_eq!(queue_expired_terminations(&db).await.unwrap(), 1, "only the expired one");
            assert_eq!(queue_expired_terminations(&db).await.unwrap(), 0, "the check runs every minute; one notice per lifetime");
            // The owner ending it afterwards adds no second notice.
            assert!(end_owner_subscription(&db, "u1", &id).await.unwrap());
            let rec = Rec::default();
            assert_eq!(deliver_control_due_with(&db, &rec).await.unwrap(), 1);
            sqlx::query("UPDATE mcp_event_control_outbox SET next_attempt_at = now()").execute(&db).await.unwrap();
            assert_eq!(queue_expired_terminations(&db).await.unwrap(), 0);
            assert_eq!(deliver_control_due_with(&db, &rec).await.unwrap(), 0);
            let sent = rec.sent.lock().unwrap();
            assert_eq!(sent.len(), 1);
            assert_eq!(sent[0].0, url);
            let v: Value = serde_json::from_slice(&sent[0].2).unwrap();
            // Legacy subscription: legacy NotFound, so the client resubscribes rather than stops.
            assert_eq!(
                (v["error"]["code"].as_i64(), v["error"]["message"].as_str(), v["error"]["data"]["reason"].as_str()),
                (Some(codes::NOT_FOUND), Some("NotFound"), Some(REASON_EXPIRED))
            );
        }

        /// Holds every POST to `slow` until a POST to another URL went
        /// through; records the order and how many POSTs each URL had open.
        struct Gate {
            slow: String,
            released: tokio::sync::Semaphore,
            open: Mutex<HashMap<String, (usize, usize)>>,
            order: Mutex<Vec<(String, String)>>,
        }

        #[async_trait::async_trait]
        impl Poster for Gate {
            async fn post(&self, url: &str, _: &[(String, String)], body: &[u8]) -> Result<(u16, Vec<u8>), PostError> {
                {
                    let mut open = self.open.lock().unwrap();
                    let e = open.entry(url.to_string()).or_default();
                    e.0 += 1;
                    e.1 = e.1.max(e.0);
                }
                if url == self.slow {
                    let _permit = self.released.acquire().await.unwrap();
                }
                tokio::task::yield_now().await;
                self.open.lock().unwrap().get_mut(url).unwrap().0 -= 1;
                let v: Value = serde_json::from_slice(body).unwrap();
                self.order.lock().unwrap().push((url.to_string(), v["eventId"].as_str().unwrap_or_default().to_string()));
                if url != self.slow {
                    self.released.add_permits(1);
                }
                Ok((200, vec![]))
            }
        }

        #[tokio::test]
        async fn a_slow_subscription_does_not_block_another() {
            let db = db().await;
            let now = Utc::now();
            let (slow_url, fast_url) = ("https://93.184.216.34/slow", "https://93.184.216.34/fast");
            subscribe_pg(&db, &agents(), "call.ended", json!({ "bot_id": "s" }), slow_url, &secret(1), now).await;
            subscribe_pg(&db, &agents(), "call.ended", json!({ "bot_id": "f" }), fast_url, &secret(1), now).await;
            let first = allternit_events::emit_user_event(&db, "u1", "call.ended", &json!({ "bot_id": "s" }), None, "cloud", None).await.unwrap().unwrap();
            let second = allternit_events::emit_user_event(&db, "u1", "call.ended", &json!({ "bot_id": "s" }), None, "cloud", None).await.unwrap().unwrap();
            allternit_events::emit_user_event(&db, "u1", "call.ended", &json!({ "bot_id": "f" }), None, "cloud", None).await.unwrap();
            // The slow subscription's events are the oldest, so it is served first.
            sqlx::query("UPDATE platform_events SET created_at = now() - interval '2 minutes' WHERE id = $1").bind(&first).execute(&db).await.unwrap();
            sqlx::query("UPDATE platform_events SET created_at = now() - interval '1 minute' WHERE id = $1").bind(&second).execute(&db).await.unwrap();
            let gate = Gate { slow: slow_url.into(), released: tokio::sync::Semaphore::new(0), open: Mutex::default(), order: Mutex::default() };
            let n = tokio::time::timeout(std::time::Duration::from_secs(10), deliver_due_with(&db, &gate))
                .await
                .expect("a slow receiver held up another subscription's delivery")
                .unwrap();
            assert_eq!(n, 3);
            let order = gate.order.lock().unwrap().clone();
            assert_eq!(order[0].0, fast_url, "{order:?}");
            let slow_events: Vec<&str> = order.iter().filter(|(u, _)| u == slow_url).map(|(_, e)| e.as_str()).collect();
            assert_eq!(slow_events, vec![first.as_str(), second.as_str()], "oldest first inside one subscription");
            assert_eq!(gate.open.lock().unwrap()[slow_url].1, 1, "one subscription's deliveries never overlap");
            let delivered: i64 = sqlx::query_scalar("SELECT count(*) FROM platform_webhook_deliveries WHERE state = 'delivered'").fetch_one(&db).await.unwrap();
            assert_eq!(delivered, 3);
        }

        #[tokio::test]
        async fn platform_webhooks_keep_the_051_body_and_signature_byte_for_byte() {
            let db = db().await;
            let project = "prj_1".to_string();
            sqlx::query("INSERT INTO platform_projects (id, owner_user_id, name) VALUES ('prj_1', 'o', 'p')").execute(&db).await.unwrap();
            sqlx::query("INSERT INTO platform_webhooks (id, project_id, url, events, secret) VALUES ('wh_1', $1, 'https://93.184.216.34/p', ARRAY['*'], 'whsec_plain')").bind(&project).execute(&db).await.unwrap();
            let evt = crate::routes::platform_v1::events::emit_event(&db, &project, Some("acct_1"), "message.received", json!({ "x": 1 })).await.unwrap();
            let rec = Rec::default();
            deliver_due_with(&db, &rec).await.unwrap();
            let sent = rec.sent.lock().unwrap();
            let (_, h, body) = &sent[0];
            let created: DateTime<Utc> = sqlx::query_scalar("SELECT created_at FROM platform_events WHERE id = $1").bind(&evt).fetch_one(&db).await.unwrap();
            let want = serde_json::to_vec(&envelope(&evt, "message.received", created, &project, Some("acct_1"), &json!({ "x": 1 }))).unwrap();
            assert_eq!(body, &want);
            let ts: i64 = h["allternit-signature"].split(',').next().unwrap().trim_start_matches("t=").parse().unwrap();
            assert_eq!(h["allternit-signature"], sign("whsec_plain", ts, body));
            assert_eq!(h["user-agent"], "Allternit-Webhooks/1.0");
            assert_eq!(h["content-type"], "application/json");
            assert!(!h.contains_key("webhook-signature") && !h.contains_key("X-MCP-Subscription-Id"));
            // A Platform 410 keeps the 051 rule: retried, endpoint kept.
            drop(sent);
            sqlx::query("UPDATE platform_webhook_deliveries SET state = 'pending', next_attempt_at = now()").execute(&db).await.unwrap();
            rec.status.lock().unwrap().insert("https://93.184.216.34/p".into(), 410);
            deliver_due_with(&db, &rec).await.unwrap();
            let (state, deleted): (String, bool) = sqlx::query_as("SELECT d.state, w.deleted_at IS NOT NULL FROM platform_webhook_deliveries d JOIN platform_webhooks w ON w.id = d.webhook_id").fetch_one(&db).await.unwrap();
            assert_eq!((state.as_str(), deleted), ("pending", false));
        }

        #[tokio::test]
        async fn a_platform_endpoint_can_opt_into_standard_webhooks() {
            let db = db().await;
            sqlx::query("INSERT INTO platform_projects (id, owner_user_id, name) VALUES ('prj_1', 'o', 'p')").execute(&db).await.unwrap();
            sqlx::query("INSERT INTO platform_webhooks (id, project_id, url, events, secret, signer) VALUES ('wh_1', 'prj_1', 'https://93.184.216.34/p', ARRAY['message.status'], $1, 'standard_webhooks')")
                .bind(secret(5))
                .execute(&db)
                .await
                .unwrap();
            let evt = crate::routes::platform_v1::events::emit_event(&db, "prj_1", None, "message.status", json!({ "id": "m1" })).await.unwrap();
            let rec = Rec::default();
            deliver_due_with(&db, &rec).await.unwrap();
            let sent = rec.sent.lock().unwrap();
            let (_, h, body) = &sent[0];
            // Same Platform event object; Standard Webhooks headers; no MCP header.
            let v: Value = serde_json::from_slice(body).unwrap();
            assert_eq!((v["object"].as_str(), v["type"].as_str(), v["project_id"].as_str()), (Some("event"), Some("message.status"), Some("prj_1")));
            assert_eq!(h["webhook-id"], evt);
            let key = mcp_protocol::webhooks::parse_secret(&secret(5)).unwrap();
            assert!(mcp_protocol::webhooks::verify(&key, &h["webhook-id"], &h["webhook-timestamp"], &h["webhook-signature"], body, Utc::now().timestamp()).is_ok());
            assert!(!h.contains_key("allternit-signature") && !h.contains_key("X-MCP-Subscription-Id"));
        }
    }
}

/// Cursors are scoped to one authorized subscription, including its principal and filters.
pub(crate) fn replay_scope(subscription_id:&str)->String { subscription_id.to_string() }
pub(crate) fn make_cursor(scope:&str,sequence:i64)->String { format!("mcp1:{scope}:{sequence}") }
fn parse_cursor(cursor:&str,scope:&str)->Result<i64,String> {cursor.strip_prefix(&format!("mcp1:{scope}:" )).and_then(|s|s.parse::<i64>().ok()).filter(|n|*n>=0).ok_or_else(||"invalid cursor or cursor belongs to another subscription".into())}
