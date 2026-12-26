//! Inference usage settlement (Phase B metering).
//!
//! The model router proxies upstream providers (OpenRouter) with OUR key, so
//! every chat completion is a real cost. This module is the accounting half of
//! `routes::model_router`:
//!
//! - a pre-dispatch gate (`check_inference_allowed`): Allternit Cloud models
//!   need a positive `user_credits` balance, whatever its source (pack,
//!   monthly plan credits, comp grant). No row is a 402 `credits_required`,
//!   a row at or below 0 a 402 `credits_exhausted`
//!   (CONTRACT-cloud-credits-2026-11-15; there is no free allowance);
//! - `cloud_models_entitlement`: the same rule as a read-only answer for
//!   clients (`GET /api/v1/billing/credits`, `GET /api/v1/me/usage`), with
//!   the catalog providers the account brings its own key for;
//! - `settle_inference`: always writes an `inference_usage` row (the audit
//!   trail), then deducts the cost via `CostService::deduct_credits_for_usage`
//!   when the user has a credits row (an open-lane row instead goes through
//!   `CostServiceImpl::debit_open_usage`, plan allowance first, then bought,
//!   and records the split; CONTRACT-open-tier D5). Settlement failures are logged
//!   REVENUE-CRITICAL and swallowed — a metering hiccup must never fail the
//!   user's response;
//! - `meter_json_response`: non-streaming settlement (buffer, parse `usage`,
//!   settle, rebuild the response byte-for-byte);
//! - `UsageMeteringBody`: streaming settlement — an `http_body::Body` adapter
//!   that passes every chunk through untouched while scanning SSE `data:`
//!   payloads for the final `usage` object (injected via `stream_options`
//!   in `model_router::ModelRouter::chat_completions`), settling when the
//!   stream ends or is dropped.

use axum::{body::Bytes, response::Response};
use hyper::body::{Body as HttpBody, Frame};
use serde_json::Value;
use sqlx::PgPool;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use tracing::{debug, error};
use uuid::Uuid;

use crate::{
    error::ApiError,
    model_router::RetailPrices,
    services::cost_service::{CostService, CostServiceImpl},
};

/// Cap on buffered non-streaming upstream bodies (they are settled, then
/// rebuilt and forwarded unchanged).
const MAX_BUFFERED_JSON_BODY: usize = 32 * 1024 * 1024;

/// Request header a client sends to name itself (`gizzi-code/<version>`).
pub const CLIENT_HEADER: &str = "x-allternit-client";

/// Who made a completion, written onto its `inference_usage` row
/// (migrations_pg/121). Every field is optional: internal callers that know
/// none of it pass `InferenceAttribution::default()`.
#[derive(Debug, Clone, Default)]
pub struct InferenceAttribution {
    /// Platform project the key belongs to.
    pub project_id: Option<String>,
    /// `api_keys.id` of the key that authenticated (None for device tokens,
    /// `allternit_*` tokens and sessions).
    pub key_id: Option<String>,
    /// `runtime`, `playground`, `gizzi-code` or `api` (see [`derive_client`]).
    pub client: Option<String>,
    /// The `x-request-id` the response carries.
    pub request_id: Option<String>,
    /// When the request started; settlement records the elapsed ms (for a
    /// stream, until the stream ended).
    pub started_at: Option<std::time::Instant>,
    /// The request body to keep beside the usage row for the console Logs
    /// page (Decision D6). Set only when `PLATFORM_LOG_BODIES=1` and the key's
    /// project has `log_bodies` on; see [`record_request_bodies`].
    pub capture_request: Option<Arc<Value>>,
    /// The request carried `X-Allternit-Turn: person` (a composer send by
    /// the person; contract 9.3). Plan models need it.
    pub person_turn: bool,
    /// `inference_usage.billed_to` (migrations_pg/151): `user_wallet` for an
    /// app's call under Sign in with Allternit, `claude_org` for a linked
    /// Claude organization. None leaves the column NULL (plain credits calls
    /// and every row before 151).
    pub billed_to: Option<&'static str>,
    /// The app and grant of an app's call (migrations_pg/151).
    pub oauth_app_id: Option<Uuid>,
    pub oauth_grant_id: Option<Uuid>,
    /// `inference_usage.lane` (migrations_pg/169, CONTRACT-open-tier D5):
    /// [`LANE_OPEN`] or [`LANE_STANDARD`], set by the model router from the
    /// resolved catalog entry ([`InferenceAttribution::with_lane`]). An open
    /// row is debited through `CostServiceImpl::debit_open_usage` (plan
    /// allowance first, then bought) and records the split. None leaves the
    /// column NULL and settles as standard (internal callers and every row
    /// before 169).
    pub lane: Option<&'static str>,
}

/// `inference_usage.lane` for an open-lane catalog row.
pub const LANE_OPEN: &str = "open";
/// `inference_usage.lane` for every other catalog row.
pub const LANE_STANDARD: &str = "standard";

/// `inference_usage.billed_to` for an app's call billed to the person's wallet.
pub const BILLED_TO_USER_WALLET: &str = "user_wallet";
/// `inference_usage.billed_to` for a call billed to a linked Claude organization.
pub const BILLED_TO_CLAUDE_ORG: &str = "claude_org";

/// Header a client sets only on a person's composer send (contract 9.3).
pub const TURN_HEADER: &str = "x-allternit-turn";

/// D7 (contract 9.3): a plan or Copilot turn runs only for a person's own
/// send: the person header, not a paired computer's device token (bots,
/// routines, schedules, missions and sub-agents run there), not a Platform
/// project key and not a playground key.
pub fn person_turn_allowed(attribution: &InferenceAttribution) -> bool {
    attribution.person_turn
        && attribution.project_id.is_none()
        && !matches!(attribution.client.as_deref(), Some("runtime") | Some(crate::services::api_keys::KEY_KIND_PLAYGROUND))
}

/// Largest request + response pair kept for the Logs page, in JSON bytes.
/// A larger pair is not kept at all.
pub const MAX_CAPTURED_BODY_BYTES: usize = 1024 * 1024;

/// Server switch for body capture (console Decision D6). Off unless
/// `PLATFORM_LOG_BODIES=1`; a project must also opt in with `log_bodies`.
pub fn log_bodies_enabled() -> bool {
    std::env::var("PLATFORM_LOG_BODIES")
        .map(|value| value.trim() == "1")
        .unwrap_or(false)
}

fn json_len(value: &Value) -> usize {
    serde_json::to_vec(value).map(|bytes| bytes.len()).unwrap_or(usize::MAX)
}

/// Keep a settled completion's request and response bodies for 30 days
/// (`inference_request_bodies`, migrations_pg/125). A no-op unless the
/// attribution carries a captured request, a request id and a project. The
/// pair must fit [`MAX_CAPTURED_BODY_BYTES`]. A second settlement under the
/// same request id (open-lane handoff) replaces the response. Failures are
/// logged and swallowed: capture never fails the user's response.
pub async fn record_request_bodies(
    db: &PgPool,
    attribution: &InferenceAttribution,
    response: Option<Value>,
) {
    let (Some(request), Some(request_id), Some(project_id)) = (
        attribution.capture_request.as_deref(),
        attribution.request_id.as_deref(),
        attribution.project_id.as_deref(),
    ) else {
        return;
    };
    let size = json_len(request).saturating_add(response.as_ref().map(json_len).unwrap_or(0));
    if size > MAX_CAPTURED_BODY_BYTES {
        debug!(request_id, size, "request bodies over the capture cap; not kept");
        return;
    }
    if let Err(error) = sqlx::query(
        "INSERT INTO inference_request_bodies (request_id, project_id, request, response, expires_at) \
         VALUES ($1, $2, $3, $4, NOW() + INTERVAL '30 days') \
         ON CONFLICT (request_id) DO UPDATE \
         SET response = EXCLUDED.response, expires_at = EXCLUDED.expires_at",
    )
    .bind(request_id)
    .bind(project_id)
    .bind(sqlx::types::Json(request))
    .bind(response.map(sqlx::types::Json))
    .execute(db)
    .await
    {
        error!(%error, request_id, "failed to keep request bodies");
    }
}

/// How often [`start_request_body_purge_task`] deletes expired bodies.
pub const BODY_PURGE_INTERVAL: std::time::Duration = std::time::Duration::from_secs(60 * 60);

/// Delete kept bodies past their 30 days. Reads already skip them; this makes
/// "kept for 30 days" true in storage too. Returns the rows deleted.
pub async fn purge_expired_request_bodies(db: &PgPool) -> Result<u64, sqlx::Error> {
    Ok(sqlx::query("DELETE FROM inference_request_bodies WHERE expires_at <= NOW()")
        .execute(db)
        .await?
        .rows_affected())
}

/// Hourly sweep for [`purge_expired_request_bodies`]; the first tick runs at startup.
pub fn start_request_body_purge_task(db: PgPool) {
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(BODY_PURGE_INTERVAL);
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            interval.tick().await;
            match purge_expired_request_bodies(&db).await {
                Ok(0) => {}
                Ok(deleted) => tracing::info!(deleted, "expired request bodies deleted"),
                // A schema without migration 125 has no table: nothing to purge.
                Err(error) => debug!(%error, "request body purge skipped"),
            }
        }
    });
}

/// Raw SSE bytes of a streamed response kept for body capture, up to the cap.
#[derive(Default)]
struct StreamCapture {
    bytes: Vec<u8>,
    overflowed: bool,
}

impl StreamCapture {
    fn push(&mut self, data: &[u8]) {
        if self.overflowed {
            return;
        }
        if self.bytes.len() + data.len() > MAX_CAPTURED_BODY_BYTES {
            self.overflowed = true;
            self.bytes = Vec::new();
            return;
        }
        self.bytes.extend_from_slice(data);
    }

    /// The stream as `{object: "chat.completion.stream", chunks: [...]}`, one
    /// entry per `data:` payload; `None` when it went over the cap.
    fn into_response(self) -> Option<Value> {
        if self.overflowed {
            return None;
        }
        let text = String::from_utf8_lossy(&self.bytes);
        let chunks: Vec<Value> = text
            .lines()
            .filter_map(|line| line.trim().strip_prefix("data:"))
            .map(str::trim)
            .filter(|payload| !payload.is_empty() && *payload != "[DONE]")
            .filter_map(|payload| serde_json::from_str::<Value>(payload).ok())
            .collect();
        Some(serde_json::json!({ "object": "chat.completion.stream", "chunks": chunks }))
    }
}

impl InferenceAttribution {
    /// Tag the lane of the model that serves this completion: pass
    /// `ModelRouter::is_open_lane_alias(alias)` (the catalog's `is_open_lane`).
    pub fn with_lane(mut self, open_lane: bool) -> Self {
        self.lane = Some(if open_lane { LANE_OPEN } else { LANE_STANDARD });
        self
    }

    /// Whether settlement bills this completion as open spend (D5).
    pub fn is_open_lane(&self) -> bool {
        self.lane == Some(LANE_OPEN)
    }

    fn latency_ms(&self) -> Option<i64> {
        self.started_at
            .map(|started| i64::try_from(started.elapsed().as_millis()).unwrap_or(i64::MAX))
    }
}

/// The `client` a completion is recorded under (console Decision D3): a paired
/// computer's device token is `runtime`; a console playground key is
/// `playground`; `X-Allternit-Client: gizzi-code/<ver>` is `gizzi-code`;
/// anything else is `api`. Earlier rules win, so a header cannot relabel a
/// device or playground call.
pub fn derive_client(device_token: bool, key_kind: Option<&str>, client_header: Option<&str>) -> &'static str {
    if device_token {
        "runtime"
    } else if key_kind == Some(crate::services::api_keys::KEY_KIND_PLAYGROUND) {
        "playground"
    } else if client_header
        .map(|value| value.trim().to_ascii_lowercase().starts_with("gizzi-code"))
        .unwrap_or(false)
    {
        "gizzi-code"
    } else {
        "api"
    }
}

/// The user's credit balance if they have a `user_credits` row. The Some/None
/// distinction matters: None means no credits row (deduction no-ops, the gate
/// answers `credits_required`), Some(<= 0) means a row that ran out
/// (`credits_exhausted`).
pub async fn credit_balance_row(db: &PgPool, user_id: &str) -> Result<Option<f64>, ApiError> {
    sqlx::query_scalar("SELECT balance_usd FROM user_credits WHERE user_id = $1")
        .bind(user_id)
        .fetch_optional(db)
        .await
        .map_err(ApiError::DatabaseError)
}

/// Where a person buys Cloud credits (the contract's `billing_url`).
pub const CLOUD_CREDITS_BILLING_URL: &str = "https://ai.allternit.com/settings/billing";
/// 402 code: the account has no credits row.
pub const CREDITS_REQUIRED: &str = "credits_required";
/// 402 code: the account's credits row is at or below 0.
pub const CREDITS_EXHAUSTED: &str = "credits_exhausted";

/// The gate's verdict for a balance: `None` when allowed, else the 402 code.
pub fn credits_reason(balance: Option<f64>) -> Option<&'static str> {
    match balance {
        Some(balance) if balance > 0.0 => None,
        Some(_) => Some(CREDITS_EXHAUSTED),
        None => Some(CREDITS_REQUIRED),
    }
}

/// The person-facing message for a 402 code (contract wording).
pub fn credits_message(code: &str) -> &'static str {
    if code == CREDITS_EXHAUSTED {
        "Your Allternit Cloud credits are used up. Add credits to keep going."
    } else {
        "Allternit Cloud models need credits. Buy credits or choose a plan."
    }
}

/// The contract's 402 body. `packs` is the `GET /api/v1/billing/packs` list.
pub fn credits_required_body(code: &str, balance_usd: f64) -> Value {
    serde_json::json!({
        "error": {
            "type": "billing_error",
            "code": code,
            "message": credits_message(code),
            "balance_usd": balance_usd,
            "packs": crate::routes::billing_checkout::credit_pack_catalog(),
            "billing_url": CLOUD_CREDITS_BILLING_URL,
        }
    })
}

/// Pre-dispatch gate for Allternit Cloud models (the consumer path of
/// `/v1/chat/completions` and the artifact-runtime model call). A positive
/// balance is allowed; no credits row is a 402 `credits_required`; a row at
/// or below 0 is a 402 `credits_exhausted`. BYOK, person models and
/// platform-project runtimes never reach this call.
pub fn check_inference_allowed(balance: Option<f64>) -> Result<(), ApiError> {
    match credits_reason(balance) {
        None => Ok(()),
        Some(code) => Err(ApiError::CreditsRequired { code, balance_usd: balance.unwrap_or(0.0).max(0.0) }),
    }
}

/// `cloud_models` on `GET /api/v1/billing/credits` and `GET /api/v1/me/usage`
/// (contract D4, D5): whether this account may run Allternit Cloud models,
/// and the catalog providers it has its own key for (rows a client must not
/// lock, because the server routes them through that key first).
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct CloudModelsEntitlement {
    pub allowed: bool,
    pub reason: Option<&'static str>,
    pub balance_usd: f64,
    pub byok_providers: Vec<String>,
    pub free: serde_json::Value,
}

/// The one entitlement function both endpoints use. `balance` is the
/// caller's [`credit_balance_row`].
pub async fn cloud_models_entitlement(db: &PgPool, user_id: &str, balance: Option<f64>) -> CloudModelsEntitlement {
    let reason = credits_reason(balance);
    CloudModelsEntitlement {
        allowed: reason.is_none(),
        reason,
        balance_usd: balance.unwrap_or(0.0).max(0.0),
        byok_providers: byok_catalog_providers(db, user_id).await,
        free: free_entitlement(db,user_id).await,
    }
}

/// The setup endpoint applies session, region and eligibility checks separately.
/// This hint never unlocks paid rows or changes their default.
async fn free_entitlement(db:&PgPool,user:&str)->serde_json::Value {
    use crate::services::zero_cost::registry::{FREE_PROVIDERS,free_review};
    let mut available=false;
    let mut connected=Vec::new();
    for p in FREE_PROVIDERS {
        if let Some(review)=free_review(p.provider_id) {
            available=true;
            let saved=sqlx::query_scalar::<_,bool>(
                "SELECT EXISTS(SELECT 1 FROM user_inference_keys WHERE user_id=$1 AND provider_id=$2 AND status=$3)")
                .bind(user).bind(p.provider_id).bind(format!("free_only:{}",review.version))
                .fetch_one(db).await.unwrap_or(false);
            if saved { connected.push(p.provider_id); }
        }
    }
    serde_json::json!({"status":if !available {"restricted"} else if connected.is_empty() {"setup"} else {"connected"},
        "providers":connected,"setup":"/api/v1/inference/free-keys"})
}

/// Providers the account has an active key for that also route catalog
/// aliases (`inference_keys::byok_base_url`), while BYOK is switched on. A
/// failed read lists none: the client then shows locks it would not need,
/// which the server answers correctly anyway (BYOK routes before the gate).
async fn byok_catalog_providers(db: &PgPool, user_id: &str) -> Vec<String> {
    use crate::services::inference_keys::{byok_base_url, byok_enabled};
    if !byok_enabled() {
        return Vec::new();
    }
    let providers: Vec<String> = match sqlx::query_scalar::<_, String>(
        "SELECT provider_id FROM user_inference_keys WHERE user_id = $1 AND status = 'active' ORDER BY provider_id",
    )
    .bind(user_id)
    .fetch_all(db)
    .await
    {
        Ok(rows) => rows,
        Err(error) => {
            tracing::warn!(%error, user_id, "BYOK key list unavailable for cloud_models; listing none");
            Vec::new()
        }
    };
    providers.into_iter().filter(|provider| byok_base_url(provider).is_some()).collect()
}

/// Cost of one completion in USD: `(prompt/1M) * prompt_price + (completion/1M) * completion_price`,
/// plus the wholesale equivalent when live upstream pricing was available.
fn inference_cost(
    prices: &RetailPrices,
    prompt_tokens: u64,
    completion_tokens: u64,
) -> (f64, Option<f64>) {
    let cost = (prompt_tokens as f64 / 1_000_000.0) * prices.prompt_per_1m
        + (completion_tokens as f64 / 1_000_000.0) * prices.completion_per_1m;
    let wholesale = match (
        prices.wholesale_prompt_per_1m,
        prices.wholesale_completion_per_1m,
    ) {
        (Some(prompt), Some(completion)) => Some(
            (prompt_tokens as f64 / 1_000_000.0) * prompt
                + (completion_tokens as f64 / 1_000_000.0) * completion,
        ),
        _ => None,
    };
    (cost, wholesale)
}

/// Settle one completion: write the `inference_usage` row unconditionally,
/// then deduct the retail cost when the user has a credits row and
/// `charge_user` is set (BYOK calls pass false: their key pays upstream, so we
/// only meter tokens). Every failure is logged REVENUE-CRITICAL and swallowed
/// — metering must never fail the user's response; a missed deduction is
/// recoverable from the usage table, a failed completion is not.
#[allow(clippy::too_many_arguments)]
pub async fn settle_inference(
    db: &PgPool,
    user_id: &str,
    model: &str,
    pool_id: Option<&str>,
    charge_user: bool,
    prices: &RetailPrices,
    prompt_tokens: u64,
    completion_tokens: u64,
    estimated: bool,
    attribution: &InferenceAttribution,
) {
    let (cost_usd, wholesale_cost_usd) = inference_cost(prices, prompt_tokens, completion_tokens);
    let usage_id = Uuid::new_v4().to_string();
    let ref_id = format!("inference-{}", Uuid::new_v4().simple());

    // The payer columns (migrations_pg/151) are written only when the call
    // names a payer, and `lane` (migrations_pg/169) only when the router
    // tagged one, so every other call keeps the earlier statement.
    let mut columns = String::from(
        "id, user_id, model, prompt_tokens, completion_tokens, cost_usd, wholesale_cost_usd, estimated, pool_id, \
         project_id, key_id, client, request_id, latency_ms",
    );
    let mut placeholders = 14;
    if attribution.billed_to.is_some() {
        columns.push_str(", billed_to, oauth_app_id, oauth_grant_id");
        placeholders += 3;
    }
    if attribution.lane.is_some() {
        columns.push_str(", lane");
        placeholders += 1;
    }
    let values = (1..=placeholders).map(|n| format!("${n}")).collect::<Vec<_>>().join(", ");
    let sql = format!("INSERT INTO inference_usage ({columns}) VALUES ({values})");
    let mut insert = sqlx::query(&sql)
        .bind(&usage_id)
        .bind(user_id)
        .bind(model)
        .bind(prompt_tokens as i64)
        .bind(completion_tokens as i64)
        .bind(cost_usd)
        .bind(wholesale_cost_usd)
        .bind(estimated)
        .bind(pool_id)
        .bind(&attribution.project_id)
        .bind(&attribution.key_id)
        .bind(&attribution.client)
        .bind(&attribution.request_id)
        .bind(attribution.latency_ms());
    if let Some(billed_to) = attribution.billed_to {
        insert = insert.bind(billed_to).bind(attribution.oauth_app_id).bind(attribution.oauth_grant_id);
    }
    if let Some(lane) = attribution.lane {
        insert = insert.bind(lane);
    }
    if let Err(error) = insert.execute(db).await {
        error!(
            "REVENUE-CRITICAL: failed to record inference usage for user {} (model {}, ${:.6}, ref {}): {}",
            user_id, model, cost_usd, ref_id, error
        );
        return;
    }

    match (credit_balance_row(db, user_id).await, charge_user) {
        (Ok(Some(_)), true) if attribution.is_open_lane() => {
            settle_open_debit(db, user_id, &usage_id, &ref_id, cost_usd).await;
        }
        (Ok(Some(_)), true) => {
            let cost_service = CostServiceImpl::new(db.clone());
            if let Err(error) = cost_service
                .deduct_credits_for_usage(user_id, &ref_id, cost_usd, "inference")
                .await
            {
                error!(
                    "REVENUE-CRITICAL: failed to deduct ${:.6} inference credits from user {} ({}): {}",
                    cost_usd, user_id, ref_id, error
                );
            }
        }
        (Ok(Some(_)), false) => {
            debug!(
                user_id,
                "BYOK inference usage recorded without deduction (user's own provider key pays upstream)"
            );
        }
        (Ok(None), _) => {
            debug!(
                user_id,
                "inference usage recorded without deduction (plan-cap user, no credits row)"
            );
        }
        (Err(error), _) => {
            error!(
                "REVENUE-CRITICAL: failed to check the credit balance before inference deduction for user {} ({}): {}",
                user_id, ref_id, error
            );
        }
    }
}

/// Open-lane deduction (CONTRACT-open-tier D5): `debit_open_usage` takes
/// plan allowance first, then bought credits, under the same ledger ref an
/// ordinary deduction would use, and the split goes onto the usage row. A
/// replayed ref moved nothing, so the row keeps NULL parts (no second write).
async fn settle_open_debit(db: &PgPool, user_id: &str, usage_id: &str, ref_id: &str, cost_usd: f64) {
    let debit = match CostServiceImpl::new(db.clone()).debit_open_usage(user_id, cost_usd, ref_id).await {
        Ok(debit) => debit,
        Err(error) => {
            error!(
                "REVENUE-CRITICAL: failed to debit ${:.6} open inference credits from user {} ({}): {}",
                cost_usd, user_id, ref_id, error
            );
            return;
        }
    };
    if debit.replayed {
        debug!(user_id, ref_id, "open debit already settled; usage row left as is");
        return;
    }
    if let Err(error) = sqlx::query("UPDATE inference_usage SET open_plan_usd = $1, open_bought_usd = $2 WHERE id = $3")
        .bind(debit.plan_usd)
        .bind(debit.bought_usd)
        .bind(usage_id)
        .execute(db)
        .await
    {
        error!(
            "REVENUE-CRITICAL: open debit for user {} ({}) took plan ${:.6} + bought ${:.6} but the usage row {} was not updated: {}",
            user_id, ref_id, debit.plan_usd, debit.bought_usd, usage_id, error
        );
    }
}

/// Settle a non-streaming upstream response: buffer the JSON body, read the
/// `usage` object, settle, and rebuild the response with identical
/// status/headers/body. Missing usage falls back to an honest prompt-only
/// estimate (request chars/4, completion 0) marked `estimated` — the response
/// text is not re-tokenized here.
pub async fn meter_json_response(
    db: &PgPool,
    user_id: &str,
    model: &str,
    pool_id: Option<&str>,
    charge_user: bool,
    prices: &RetailPrices,
    prompt_chars: usize,
    response: Response,
    attribution: &InferenceAttribution,
) -> Result<Response, ApiError> {
    let (parts, body) = response.into_parts();
    let bytes = axum::body::to_bytes(body, MAX_BUFFERED_JSON_BODY)
        .await
        .map_err(|error| ApiError::Internal(format!("Failed to buffer the upstream response: {error}")))?;

    if parts.status.is_success() {
        let parsed = serde_json::from_slice::<Value>(&bytes).ok();
        let usage = parsed.as_ref().and_then(|value| {
            let usage = &value["usage"];
            let prompt = usage["prompt_tokens"].as_u64();
            let completion = usage["completion_tokens"].as_u64();
            (prompt.is_some() || completion.is_some())
                .then(|| (prompt.unwrap_or(0), completion.unwrap_or(0)))
        });
        let (prompt_tokens, completion_tokens, estimated) = match usage {
            Some((prompt, completion)) => (prompt, completion, false),
            None => ((prompt_chars / 4) as u64, 0, true),
        };
        settle_inference(
            db,
            user_id,
            model,
            pool_id,
            charge_user,
            prices,
            prompt_tokens,
            completion_tokens,
            estimated,
            attribution,
        )
        .await;
        if attribution.capture_request.is_some() {
            record_request_bodies(db, attribution, parsed).await;
        }
    }

    Ok(Response::from_parts(parts, axum::body::Body::from(bytes)))
}

/// Everything end-of-stream settlement needs, owned so it can move into the
/// spawned settlement task.
pub struct StreamSettlement {
    pub db: Arc<PgPool>,
    pub user_id: String,
    pub model: String,
    /// Pool the request routed to (None for unseeded providers and BYOK);
    /// settled rows carry it so pool budgets can be summed.
    pub pool_id: Option<String>,
    /// false for BYOK (user's own key pays upstream): meter, never deduct.
    pub charge_user: bool,
    pub prices: RetailPrices,
    /// chars/4 estimate of the request prompt, used only when the upstream
    /// never reports usage.
    pub prompt_token_estimate: u64,
    /// Project, key, client and request id for the usage row.
    pub attribution: InferenceAttribution,
}

/// Wrap a streaming (SSE) response body in the metering adapter. Every chunk
/// is forwarded untouched; settlement fires when the stream ends or the body
/// is dropped.
pub fn meter_stream_response(response: Response, settlement: StreamSettlement) -> Response {
    let (parts, body) = response.into_parts();
    Response::from_parts(
        parts,
        axum::body::Body::new(UsageMeteringBody::new(body, settlement)),
    )
}

/// `http_body::Body` adapter: poll_frame passthrough plus SSE byte scanning.
/// The scanner accumulates raw bytes, splits on newlines, and only fully
/// JSON-parses `data:` payloads that contain `"usage"` (the final chunk per
/// OpenAI `stream_options.include_usage`); completion text chars are counted
/// with a tolerant string scan for the no-usage fallback estimate.
pub struct UsageMeteringBody {
    inner: Pin<Box<axum::body::Body>>,
    scanner: SseUsageScanner,
    settlement: Option<StreamSettlement>,
    /// Set when the request's bodies are being kept (see
    /// [`record_request_bodies`]).
    capture: Option<StreamCapture>,
}

impl UsageMeteringBody {
    pub fn new(inner: axum::body::Body, settlement: StreamSettlement) -> Self {
        let capture = settlement
            .attribution
            .capture_request
            .is_some()
            .then(StreamCapture::default);
        Self {
            inner: Box::pin(inner),
            scanner: SseUsageScanner::default(),
            settlement: Some(settlement),
            capture,
        }
    }

    /// Fire exactly once — at end of stream or on drop (client disconnect,
    /// upstream abort). Settlement spawns onto the runtime; the stream itself
    /// is never blocked by accounting.
    fn fire_settlement(&mut self) {
        let Some(settlement) = self.settlement.take() else {
            return;
        };
        let (prompt_tokens, completion_tokens, estimated) = match self.scanner.usage {
            Some((prompt, completion)) => (prompt, completion, false),
            None => (
                settlement.prompt_token_estimate,
                (self.scanner.completion_chars / 4) as u64,
                true,
            ),
        };
        let capture = self.capture.take();
        tokio::spawn(async move {
            settle_inference(
                &settlement.db,
                &settlement.user_id,
                &settlement.model,
                settlement.pool_id.as_deref(),
                settlement.charge_user,
                &settlement.prices,
                prompt_tokens,
                completion_tokens,
                estimated,
                &settlement.attribution,
            )
            .await;
            if let Some(response) = capture.and_then(StreamCapture::into_response) {
                record_request_bodies(&settlement.db, &settlement.attribution, Some(response)).await;
            }
        });
    }
}

impl HttpBody for UsageMeteringBody {
    type Data = Bytes;
    type Error = axum::Error;

    fn poll_frame(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Self::Data>, Self::Error>>> {
        let this = self.get_mut();
        match this.inner.as_mut().poll_frame(cx) {
            Poll::Pending => Poll::Pending,
            Poll::Ready(Some(Ok(frame))) => {
                if let Some(data) = frame.data_ref() {
                    this.scanner.push(data);
                    if let Some(capture) = this.capture.as_mut() {
                        capture.push(data);
                    }
                }
                Poll::Ready(Some(Ok(frame)))
            }
            Poll::Ready(Some(Err(error))) => Poll::Ready(Some(Err(error))),
            Poll::Ready(None) => {
                this.fire_settlement();
                Poll::Ready(None)
            }
        }
    }
}

impl Drop for UsageMeteringBody {
    fn drop(&mut self) {
        // A dropped body (client disconnect, upstream abort) still settles
        // with whatever was captured — partial usage is real usage.
        self.fire_settlement();
    }
}

/// Incremental SSE scanner: byte buffer, last `usage` object seen, and a
/// running count of completion text chars for the fallback estimate.
#[derive(Default)]
pub(crate) struct SseUsageScanner {
    buf: Vec<u8>,
    pub(crate) usage: Option<(u64, u64)>,
    pub(crate) completion_chars: usize,
}

impl SseUsageScanner {
    pub(crate) fn push(&mut self, bytes: &[u8]) {
        self.buf.extend_from_slice(bytes);
        while let Some(pos) = self.buf.iter().position(|&b| b == b'\n') {
            let line: Vec<u8> = self.buf.drain(..=pos).collect();
            self.scan_line(&line);
        }
    }

    fn scan_line(&mut self, line: &[u8]) {
        let Ok(line) = std::str::from_utf8(line) else {
            return;
        };
        let Some(payload) = line.trim().strip_prefix("data:") else {
            return;
        };
        let payload = payload.trim();
        if payload.is_empty() || payload == "[DONE]" {
            return;
        }
        if payload.contains("\"usage\"") {
            // The usage chunk carries no content; parse it fully. Tolerate
            // malformed payloads — a missed usage just means the estimate
            // fallback fires.
            if let Ok(value) = serde_json::from_str::<Value>(payload) {
                let usage = &value["usage"];
                if usage.is_object() {
                    let prompt = usage["prompt_tokens"].as_u64();
                    let completion = usage["completion_tokens"].as_u64();
                    if prompt.is_some() || completion.is_some() {
                        self.usage = Some((prompt.unwrap_or(0), completion.unwrap_or(0)));
                    }
                }
            }
            return;
        }
        self.completion_chars += content_chars(payload);
    }
}

/// Sum the char counts of every `"content": "…"` string value in a delta
/// payload. Deliberately a tolerant scan rather than a full JSON parse (per
/// the lazy-parse contract): a missed escape only skews a fallback estimate,
/// never a billed number.
fn content_chars(payload: &str) -> usize {
    let mut total = 0;
    let mut rest = payload;
    while let Some(idx) = rest.find("\"content\":") {
        rest = &rest[idx + "\"content\":".len()..];
        let trimmed = rest.trim_start();
        if !trimmed.starts_with('"') {
            rest = trimmed;
            continue;
        }
        // Walk to the closing quote, honoring backslash escapes.
        let bytes = trimmed.as_bytes();
        let mut end = 1;
        while end < bytes.len() {
            match bytes[end] {
                b'\\' => end += 2,
                b'"' => break,
                _ => end += 1,
            }
        }
        if end >= bytes.len() {
            break;
        }
        if let Ok(text) = serde_json::from_str::<String>(&trimmed[..=end]) {
            total += text.chars().count();
        }
        rest = &trimmed[end + 1..];
    }
    total
}

#[cfg(test)]
mod tests {
    use super::*;
    use sqlx::PgPool;

    async fn test_pool() -> PgPool {
        let url = std::env::var("TEST_DATABASE_URL")
            .unwrap_or_else(|_| "postgres://allternit:allternit_pg_2026@localhost:5432/allternit_test".to_string());
        let schema = format!("test_{}", uuid::Uuid::new_v4().simple());
        let schema_for_hook = schema.clone();
        let pool = sqlx::postgres::PgPoolOptions::new()
            .max_connections(1)
            .after_connect(move |conn, _meta| {
                let schema = schema_for_hook.clone();
                Box::pin(async move {
                    sqlx::query(&format!("CREATE SCHEMA IF NOT EXISTS {}", schema))
                        .execute(&mut *conn)
                        .await?;
                    sqlx::query(&format!("SET search_path TO {}", schema))
                        .execute(&mut *conn)
                        .await?;
                    Ok(())
                })
            })
            .connect(&url)
            .await
            .unwrap();
        // Inference usage schema (migrations_pg 007 + 009 + 121), minus the users FK.
        sqlx::query("DROP TABLE IF EXISTS inference_usage CASCADE")
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query(
            r#"
            CREATE TABLE inference_usage (
                id TEXT PRIMARY KEY,
                user_id TEXT NOT NULL,
                model TEXT NOT NULL,
                prompt_tokens BIGINT NOT NULL,
                completion_tokens BIGINT NOT NULL,
                cost_usd DOUBLE PRECISION NOT NULL,
                wholesale_cost_usd DOUBLE PRECISION,
                estimated BOOLEAN NOT NULL DEFAULT FALSE,
                pool_id TEXT,
                created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
                -- migrations_pg/121: who made each completion.
                project_id TEXT,
                key_id TEXT,
                client TEXT,
                request_id TEXT,
                latency_ms BIGINT,
                -- migrations_pg/169: lane and the open split.
                lane TEXT,
                open_plan_usd DOUBLE PRECISION,
                open_bought_usd DOUBLE PRECISION
            )
            "#,
        )
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query("DROP TABLE IF EXISTS user_credits CASCADE")
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query(
            r#"
            CREATE TABLE user_credits (
                user_id TEXT PRIMARY KEY,
                balance_usd DOUBLE PRECISION NOT NULL DEFAULT 0 CHECK (balance_usd >= 0),
                bought_usd DOUBLE PRECISION NOT NULL DEFAULT 0,
                created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
                updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
            )
            "#,
        )
        .execute(&pool)
        .await
        .unwrap();
        // migrations_pg/169: the open allowance (D4/D5).
        sqlx::raw_sql(
            "DROP TABLE IF EXISTS user_open_allowance CASCADE;
             CREATE TABLE user_open_allowance (user_id TEXT PRIMARY KEY, allowance_usd DOUBLE PRECISION NOT NULL DEFAULT 0,
                 used_usd DOUBLE PRECISION NOT NULL DEFAULT 0, period_start TIMESTAMPTZ, grant_key TEXT,
                 updated_at TIMESTAMPTZ NOT NULL DEFAULT now());",
        )
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query("DROP TABLE IF EXISTS credit_transactions CASCADE")
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query(
            r#"
            CREATE TABLE credit_transactions (
                id TEXT PRIMARY KEY,
                user_id TEXT NOT NULL,
                amount_usd DOUBLE PRECISION NOT NULL,
                transaction_id TEXT NOT NULL UNIQUE,
                source TEXT NOT NULL,
                created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
            )
            "#,
        )
        .execute(&pool)
        .await
        .unwrap();
        pool
    }

    fn test_prices() -> RetailPrices {
        // Live-pricing shape: wholesale 0.10/0.20 per 1M with the 1.5x default markup.
        RetailPrices {
            prompt_per_1m: 0.15,
            completion_per_1m: 0.30,
            wholesale_prompt_per_1m: Some(0.10),
            wholesale_completion_per_1m: Some(0.20),
        }
    }

    #[tokio::test]
    async fn settle_inference_records_usage_and_deducts_exact_cost() {
        let pool = test_pool().await;
        sqlx::query("INSERT INTO user_credits (user_id, balance_usd) VALUES ('user_1', 25.0)")
            .execute(&pool)
            .await
            .unwrap();

        settle_inference(&pool, "user_1", "gpt-4o", Some("pool_test"), true, &test_prices(), 1_000_000, 500_000, false, &InferenceAttribution::default()).await;

        // (1M/1M)*0.15 + (0.5M/1M)*0.30 = 0.30 retail; wholesale = 0.10 + 0.10 = 0.20.
        let balance = credit_balance_row(&pool, "user_1").await.unwrap().unwrap();
        assert!((balance - 24.70).abs() < 1e-9, "balance after deduction: {balance}");

        let (model, prompt, completion, cost, wholesale, estimated, pool_id): (
            String,
            i64,
            i64,
            f64,
            Option<f64>,
            bool,
            Option<String>,
        ) = sqlx::query_as(
            "SELECT model, prompt_tokens, completion_tokens, cost_usd, wholesale_cost_usd, estimated, pool_id FROM inference_usage WHERE user_id = 'user_1'",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(model, "gpt-4o");
        assert_eq!(prompt, 1_000_000);
        assert_eq!(completion, 500_000);
        assert!((cost - 0.30).abs() < 1e-9);
        assert!((wholesale.unwrap() - 0.20).abs() < 1e-9);
        assert!(!estimated);
        assert_eq!(pool_id.as_deref(), Some("pool_test"), "the pool is recorded on the usage row");

        let (source, ref_like): (String, i64) = sqlx::query_as(
            "SELECT source, COUNT(*)::BIGINT FROM credit_transactions WHERE user_id = 'user_1' AND transaction_id LIKE 'inference-%' GROUP BY source",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(source, "inference");
        assert_eq!(ref_like, 1);
    }

    #[tokio::test]
    async fn byok_settlement_meters_tokens_but_deducts_nothing() {
        let pool = test_pool().await;
        sqlx::query("INSERT INTO user_credits (user_id, balance_usd) VALUES ('user_1', 25.0)")
            .execute(&pool)
            .await
            .unwrap();

        // Zero-priced retail: BYOK charges nothing, so cost_usd records 0.00
        // while the token counts stay exact (documented choice: the price is
        // cosmetic, the user's own key paid upstream).
        let zero_prices = RetailPrices {
            prompt_per_1m: 0.0,
            completion_per_1m: 0.0,
            wholesale_prompt_per_1m: None,
            wholesale_completion_per_1m: None,
        };
        settle_inference(&pool, "user_1", "gpt-4o", None, false, &zero_prices, 1_000_000, 500_000, false, &InferenceAttribution::default()).await;

        let (cost, prompt, completion): (f64, i64, i64) = sqlx::query_as(
            "SELECT cost_usd, prompt_tokens, completion_tokens FROM inference_usage WHERE user_id = 'user_1'",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(cost, 0.0);
        assert_eq!(prompt, 1_000_000);
        assert_eq!(completion, 500_000);

        let debits: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM credit_transactions")
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(debits, 0, "BYOK never writes a ledger deduction");
        let balance: f64 =
            sqlx::query_scalar("SELECT balance_usd FROM user_credits WHERE user_id = 'user_1'")
                .fetch_one(&pool)
                .await
                .unwrap();
        assert!((balance - 25.0).abs() < 1e-9, "balance untouched: {balance}");
    }

    /// Max (`super`) wallet: a $110 plan grant ($55 open allowance) and
    /// `bought` dollars of packs on top.
    async fn max_wallet(pool: &PgPool, user: &str, bought: f64) -> CostServiceImpl {
        let service = CostServiceImpl::new(pool.clone());
        service
            .grant_plan_credits_keyed(
                user,
                &format!("stripe-invoice-{user}"),
                "stripe_subscription",
                110.0,
                50.0,
                crate::services::cost_service::open_allowance_for("super", 110.0),
            )
            .await
            .unwrap();
        if bought > 0.0 {
            service.add_credits(user, bought, &format!("stripe-evt-{user}"), "stripe").await.unwrap();
        }
        service
    }

    /// (balance, bought read per D1, open allowance used).
    async fn open_wallet(pool: &PgPool, user: &str) -> (f64, f64, f64) {
        sqlx::query_as(
            "SELECT c.balance_usd, LEAST(c.bought_usd, GREATEST(c.balance_usd, 0)), COALESCE(a.used_usd, 0)
             FROM user_credits c LEFT JOIN user_open_allowance a ON a.user_id = c.user_id WHERE c.user_id = $1",
        )
        .bind(user)
        .fetch_one(pool)
        .await
        .unwrap()
    }

    /// $60 for 1M prompt tokens.
    fn sixty_dollar_prices() -> RetailPrices {
        RetailPrices { prompt_per_1m: 60.0, completion_per_1m: 0.0, wholesale_prompt_per_1m: None, wholesale_completion_per_1m: None }
    }

    // Contract D2 regression: a standard (non-open) request on a balance made
    // only of plan credits debits the exact cost as before, never touches the
    // open allowance, and records lane `standard` with no open split.
    #[tokio::test]
    async fn standard_request_on_plan_only_balance_settles_as_before() {
        let pool = test_pool().await;
        max_wallet(&pool, "plan_only", 0.0).await;
        let attribution = InferenceAttribution::default().with_lane(false);
        settle_inference(&pool, "plan_only", "gpt-4o", None, true, &sixty_dollar_prices(), 1_000_000, 0, false, &attribution).await;

        let (balance, bought, used) = open_wallet(&pool, "plan_only").await;
        assert!((balance - 50.0).abs() < 1e-9, "exact $60 off $110: {balance}");
        assert!(bought.abs() < 1e-9 && used.abs() < 1e-9, "bought {bought} used {used}");
        let (lane, plan, from_bought): (Option<String>, Option<f64>, Option<f64>) =
            sqlx::query_as("SELECT lane, open_plan_usd, open_bought_usd FROM inference_usage WHERE user_id = 'plan_only'")
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(lane.as_deref(), Some(LANE_STANDARD));
        assert_eq!((plan, from_bought), (None, None));
        let (amount, source): (f64, String) =
            sqlx::query_as("SELECT amount_usd, source FROM credit_transactions WHERE amount_usd < 0")
                .fetch_one(&pool)
                .await
                .unwrap();
        assert!((amount + 60.0).abs() < 1e-9);
        assert_eq!(source, "inference");
    }

    // D5: a $60 open request on Max with $20 bought takes the $55 allowance
    // from plan credits, the other $5 from bought, and records both parts.
    #[tokio::test]
    async fn open_request_on_max_splits_plan_then_bought_and_records_both() {
        let pool = test_pool().await;
        max_wallet(&pool, "max_user", 20.0).await;
        let attribution = InferenceAttribution::default().with_lane(true);
        settle_inference(&pool, "max_user", "glm-5.3-flash-open", None, true, &sixty_dollar_prices(), 1_000_000, 0, false, &attribution).await;

        let (balance, bought, used) = open_wallet(&pool, "max_user").await;
        assert!((balance - 70.0).abs() < 1e-9, "$60 off $130: {balance}");
        assert!((bought - 15.0).abs() < 1e-9, "bought {bought}");
        assert!((used - 55.0).abs() < 1e-9, "allowance used {used}");
        let (lane, cost, plan, from_bought): (Option<String>, f64, Option<f64>, Option<f64>) = sqlx::query_as(
            "SELECT lane, cost_usd, open_plan_usd, open_bought_usd FROM inference_usage WHERE user_id = 'max_user'",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(lane.as_deref(), Some(LANE_OPEN));
        assert!((cost - 60.0).abs() < 1e-9);
        assert!(plan.is_some_and(|p| (p - 55.0).abs() < 1e-9), "plan part {plan:?}");
        assert!(from_bought.is_some_and(|b| (b - 5.0).abs() < 1e-9), "bought part {from_bought:?}");
        let debits: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM credit_transactions WHERE amount_usd < 0")
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(debits, 1, "one ledger row per settlement");
    }

    #[tokio::test]
    async fn settle_inference_without_credits_row_records_only() {
        let pool = test_pool().await;

        settle_inference(&pool, "user_plan_cap", "gpt-4o", None, true, &test_prices(), 1000, 500, true, &InferenceAttribution::default()).await;

        let rows: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM inference_usage WHERE user_id = 'user_plan_cap'",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(rows, 1, "the accounting trail is written even without a deduction");
        let debits: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM credit_transactions")
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(debits, 0, "plan-cap users are recorded only");
    }

    #[test]
    fn gate_allows_only_a_positive_balance() {
        assert!(check_inference_allowed(Some(0.01)).is_ok());
        for (balance, code) in [(None, CREDITS_REQUIRED), (Some(0.0), CREDITS_EXHAUSTED), (Some(-1.0), CREDITS_EXHAUSTED)] {
            match check_inference_allowed(balance) {
                Err(ApiError::CreditsRequired { code: got, balance_usd }) => {
                    assert_eq!(got, code, "{balance:?}");
                    assert_eq!(balance_usd, 0.0, "a negative balance reports 0");
                }
                other => panic!("{balance:?}: expected CreditsRequired, got {other:?}"),
            }
        }
    }

    /// CONTRACT-cloud-credits-2026-11-15: the 402 body every client reads.
    #[tokio::test]
    async fn no_credits_row_is_a_402_with_the_contract_body_and_four_packs() {
        use axum::response::IntoResponse;
        let response = check_inference_allowed(None).unwrap_err().into_response();
        assert_eq!(response.status(), axum::http::StatusCode::PAYMENT_REQUIRED);
        let bytes = axum::body::to_bytes(response.into_body(), 1 << 16).await.unwrap();
        let body: Value = serde_json::from_slice(&bytes).unwrap();
        let error = &body["error"];
        assert_eq!(error["type"], "billing_error");
        assert_eq!(error["code"], "credits_required");
        assert_eq!(error["message"], "Allternit Cloud models need credits. Buy credits or choose a plan.");
        assert_eq!(error["balance_usd"], 0.0);
        assert_eq!(error["billing_url"], "https://ai.allternit.com/settings/billing");
        let packs = error["packs"].as_array().unwrap();
        assert_eq!(packs.len(), 4, "{body}");
        assert_eq!(packs[0], serde_json::json!({ "id": "credits_10", "label": "$10", "credits_usd": 10.0, "price_usd": 10.0 }));

        let response = check_inference_allowed(Some(0.0)).unwrap_err().into_response();
        let bytes = axum::body::to_bytes(response.into_body(), 1 << 16).await.unwrap();
        let body: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(body["error"]["code"], "credits_exhausted");
        assert_eq!(body["error"]["message"], "Your Allternit Cloud credits are used up. Add credits to keep going.");
    }

    #[tokio::test]
    async fn entitlement_follows_the_gate_and_lists_byok_catalog_providers() {
        let pool = test_pool().await;
        sqlx::query(
            "CREATE TABLE user_inference_keys (user_id TEXT NOT NULL, provider_id TEXT NOT NULL, status TEXT NOT NULL, PRIMARY KEY (user_id, provider_id))",
        )
        .execute(&pool)
        .await
        .unwrap();
        // Active keys of BYOK providers count; a revoked key does not.
        for (provider, status) in [("openrouter", "active"), ("xai", "active"), ("fireworks", "revoked")] {
            sqlx::query("INSERT INTO user_inference_keys VALUES ('user_k', $1, $2)")
                .bind(provider)
                .bind(status)
                .execute(&pool)
                .await
                .unwrap();
        }
        let none = cloud_models_entitlement(&pool, "user_k", None).await;
        assert!(!none.allowed);
        assert_eq!(none.reason, Some("credits_required"));
        assert_eq!(none.byok_providers, vec!["openrouter".to_string(), "xai".to_string()], "active keys only");
        let spent = cloud_models_entitlement(&pool, "user_k", Some(0.0)).await;
        assert_eq!((spent.allowed, spent.reason), (false, Some("credits_exhausted")));
        let funded = cloud_models_entitlement(&pool, "user_other", Some(5.0)).await;
        assert_eq!((funded.allowed, funded.reason, funded.balance_usd), (true, None, 5.0));
        assert!(funded.byok_providers.is_empty());
        let json = serde_json::to_value(&funded).unwrap();
        assert_eq!(json, serde_json::json!({ "allowed": true, "reason": null, "balance_usd": 5.0, "byok_providers": [] }));
    }

    #[tokio::test]
    async fn meter_json_response_settles_and_preserves_the_response() {
        let pool = test_pool().await;
        sqlx::query("INSERT INTO user_credits (user_id, balance_usd) VALUES ('user_1', 10.0)")
            .execute(&pool)
            .await
            .unwrap();
        let body = serde_json::json!({
            "id": "chatcmpl-1",
            "object": "chat.completion",
            "created": 1,
            "model": "openai/gpt-4o",
            "choices": [{ "index": 0, "message": { "role": "assistant", "content": "hi" } }],
            "usage": { "prompt_tokens": 1_000_000, "completion_tokens": 500_000, "total_tokens": 1_500_000 },
        })
        .to_string();
        let response = Response::builder()
            .status(200)
            .header("content-type", "application/json")
            .body(axum::body::Body::from(body.clone()))
            .unwrap();

        let response = meter_json_response(&pool, "user_1", "gpt-4o", None, true, &test_prices(), 400, response, &InferenceAttribution::default())
            .await
            .unwrap();

        assert_eq!(response.status(), 200);
        assert_eq!(
            response.headers()["content-type"].to_str().unwrap(),
            "application/json"
        );
        let bytes = axum::body::to_bytes(response.into_body(), MAX_BUFFERED_JSON_BODY)
            .await
            .unwrap();
        assert_eq!(bytes.as_ref(), body.as_bytes(), "the body is forwarded unchanged");

        let balance = credit_balance_row(&pool, "user_1").await.unwrap().unwrap();
        assert!((balance - 9.70).abs() < 1e-9, "exact usage math deducted: {balance}");
    }

    #[test]
    fn scanner_captures_usage_split_across_chunks() {
        let mut scanner = SseUsageScanner::default();
        // Split mid-JSON: the scanner must reassemble lines across chunk boundaries.
        scanner.push(b"data: {\"choices\":[{\"delta\":{\"content\":\"Hello\"}}]}\n\nda");
        scanner.push(b"ta: {\"choices\":[{\"delta\":{\"content\":\" world\"}}]}\n\ndata: {\"choices\":[],\"us");
        scanner.push(b"age\":{\"prompt_tokens\":33,\"completion_tokens\":17,\"total_tokens\":50}}\n\ndata: [DONE]\n\n");
        assert_eq!(scanner.usage, Some((33, 17)));
    }

    #[test]
    fn scanner_accumulates_completion_chars_when_no_usage_arrives() {
        let mut scanner = SseUsageScanner::default();
        scanner.push(b"data: {\"choices\":[{\"delta\":{\"content\":\"Hello\"}}]}\n\n");
        scanner.push(b"data: {\"choices\":[{\"delta\":{\"content\":\" wor\"}}]}\n\n");
        scanner.push(b"data: {\"choices\":[{\"delta\":{\"content\":\"ld!\"}}]}\n\n");
        scanner.push(b"data: [DONE]\n\n");
        assert_eq!(scanner.usage, None);
        assert_eq!(scanner.completion_chars, "Hello world!".len());
    }

    #[test]
    fn content_chars_tolerates_escapes_and_non_string_values() {
        assert_eq!(content_chars("{\"content\":\"a\\\"b\"}"), 3);
        assert_eq!(content_chars("{\"content\":null}"), 0);
        assert_eq!(content_chars("{\"content\": \"spaced\"}"), 6);
        assert_eq!(content_chars("{\"role\":\"assistant\"}"), 0);
    }

    #[tokio::test]
    async fn metering_body_settles_once_and_forwards_all_bytes() {
        let pool = test_pool().await;
        sqlx::query("INSERT INTO user_credits (user_id, balance_usd) VALUES ('user_1', 25.0)")
            .execute(&pool)
            .await
            .unwrap();
        let sse = b"data: {\"choices\":[{\"delta\":{\"content\":\"hi\"}}]}\n\ndata: {\"usage\":{\"prompt_tokens\":1000000,\"completion_tokens\":500000}}\n\ndata: [DONE]\n\n";
        let inner = axum::body::Body::from(&sse[..]);
        let settlement = StreamSettlement {
            db: Arc::new(pool.clone()),
            user_id: "user_1".to_string(),
            model: "gpt-4o".to_string(),
            pool_id: None,
            charge_user: true,
            prices: test_prices(),
            prompt_token_estimate: 0,
            attribution: InferenceAttribution {
                project_id: Some("proj_stream".to_string()),
                key_id: Some("ak_stream".to_string()),
                client: Some("gizzi-code".to_string()),
                request_id: Some("req_stream".to_string()),
                started_at: Some(std::time::Instant::now()),
                capture_request: None,
                person_turn: false,
                ..Default::default()
            },
        };
        let body = axum::body::Body::new(UsageMeteringBody::new(inner, settlement));

        // Draining the wrapped body drives settlement at end of stream.
        let forwarded = axum::body::to_bytes(body, MAX_BUFFERED_JSON_BODY)
            .await
            .unwrap();
        assert_eq!(forwarded.as_ref(), &sse[..], "chunks pass through untouched");

        // Settlement is spawned; give it a moment, then assert exactly one
        // usage row and one deduction (the second fire — Drop — is a no-op).
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        let rows: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM inference_usage")
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(rows, 1);
        let balance = credit_balance_row(&pool, "user_1").await.unwrap().unwrap();
        assert!((balance - 24.70).abs() < 1e-9, "stream settled exactly once: {balance}");
        let (project, key, client, request, latency): (Option<String>, Option<String>, Option<String>, Option<String>, Option<i64>) =
            sqlx::query_as("SELECT project_id, key_id, client, request_id, latency_ms FROM inference_usage")
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(project.as_deref(), Some("proj_stream"));
        assert_eq!(key.as_deref(), Some("ak_stream"));
        assert_eq!(client.as_deref(), Some("gizzi-code"));
        assert_eq!(request.as_deref(), Some("req_stream"), "the streamed row carries the response's request id");
        assert!(latency.is_some_and(|ms| ms >= 0));
    }

    #[test]
    fn client_is_derived_device_then_playground_then_header() {
        assert_eq!(derive_client(true, Some("playground"), Some("gizzi-code/2.3.0")), "runtime");
        assert_eq!(derive_client(false, Some("playground"), Some("gizzi-code/2.3.0")), "playground");
        assert_eq!(derive_client(false, Some("standard"), Some("gizzi-code/2.3.0")), "gizzi-code");
        assert_eq!(derive_client(false, None, Some(" Gizzi-Code/1.0")), "gizzi-code");
        assert_eq!(derive_client(false, None, Some("curl/8.4")), "api");
        assert_eq!(derive_client(false, Some("standard"), None), "api");
    }

    #[tokio::test]
    async fn settled_row_carries_project_key_client_and_request_id() {
        let pool = test_pool().await;
        let attribution = InferenceAttribution {
            project_id: Some("proj_1".to_string()),
            key_id: Some("ak_1".to_string()),
            client: Some("api".to_string()),
            request_id: Some("req_1".to_string()),
            started_at: Some(std::time::Instant::now()),
            capture_request: None,
            person_turn: false,
            ..Default::default()
        };
        settle_inference(&pool, "user_1", "gpt-4o", None, true, &test_prices(), 10, 5, false, &attribution).await;
        settle_inference(&pool, "user_2", "gpt-4o", None, true, &test_prices(), 10, 5, false, &InferenceAttribution::default()).await;

        let row = |user: &'static str| {
            let pool = pool.clone();
            async move {
                sqlx::query_as::<_, (Option<String>, Option<String>, Option<String>, Option<String>, Option<i64>)>(
                    "SELECT project_id, key_id, client, request_id, latency_ms FROM inference_usage WHERE user_id = $1",
                )
                .bind(user)
                .fetch_one(&pool)
                .await
                .unwrap()
            }
        };
        let (project, key, client, request, latency) = row("user_1").await;
        assert_eq!(project.as_deref(), Some("proj_1"));
        assert_eq!(key.as_deref(), Some("ak_1"));
        assert_eq!(client.as_deref(), Some("api"));
        assert_eq!(request.as_deref(), Some("req_1"));
        assert!(latency.is_some_and(|ms| ms >= 0));
        // An internal caller with no attribution still records the usage, NULLs alongside.
        assert_eq!(row("user_2").await, (None, None, None, None, None));
    }
}
