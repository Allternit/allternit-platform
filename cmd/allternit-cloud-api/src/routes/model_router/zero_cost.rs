//! Zero company cost gate for `POST /v1/chat/completions`.
//!
//! A request that sends `X-Allternit-Cost-Policy: zero_company_cost` may only
//! run on a route that costs Allternit nothing: the person's own provider key
//! (`user_byok`) or their own online model host (`user_device`). Anything else
//! is refused with a `zero_cost_policy_error`, never sent to a paid route.
//!
//! Flow: resolve a candidate route, check it against the registry
//! ([`policy::evaluate`]), reserve daily quota, mark the reservation
//! dispatched, dispatch, then reconcile (JSON) or wrap the stream so it
//! reconciles at its end. An error or non-2xx releases the hold.
//! Prompts and message content are never logged or stored here.

use std::sync::Arc;

use axum::http::{header, HeaderValue};
use axum::response::{IntoResponse, Response};
use chrono::Utc;

use crate::model_router::ChatCompletionRequest;
use crate::routes::model_hosts;
use crate::services::inference_keys;
use crate::services::inference_settlement::InferenceAttribution;
use crate::services::oauth_spend;
use crate::services::zero_cost::{
    self as policy, quota, BillingClass, ZeroCostError, ZeroCostRequest,
};
use crate::{ApiError, ApiState};

/// Which zero-cost route served the request: `user_byok` or `user_device`.
pub(super) const ROUTE_CLASS_HEADER: &str = "x-allternit-route-class";

/// Output tokens reserved when the request sets no `max_tokens` /
/// `max_completion_tokens`.
const DEFAULT_OUTPUT_TOKENS: u64 = 4096;

/// A route that costs Allternit nothing.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Candidate {
    /// The person's own key for `provider_id`; `upstream` is the model id
    /// sent to that provider.
    Byok {
        provider_id: String,
        upstream: String,
    },
    /// The person's own online host `host_id` serving `model_id`.
    Device { host_id: String, model_id: String },
}

impl Candidate {
    fn billing_class(&self) -> BillingClass {
        match self {
            Candidate::Byok { .. } => BillingClass::UserByok,
            Candidate::Device { .. } => BillingClass::UserDevice,
        }
    }

    /// Registry provider id: the key's provider, or `model_host`.
    fn registry_provider(&self) -> &str {
        match self {
            Candidate::Byok { provider_id, .. } => provider_id,
            Candidate::Device { .. } => "model_host",
        }
    }
}

/// Whether the person's own key routes `provider_id`: the same decision the
/// BYOK branch of `chat_completions_attributed` makes.
async fn routes_on_own_key(
    state: &ApiState,
    user_id: &str,
    provider_id: &str,
) -> Result<bool, ApiError> {
    let has_key = match &state.inference_key_service {
        Some(service) => service.has_key(user_id, provider_id).await?,
        None => false,
    };
    Ok(inference_keys::should_route_byok(
        inference_keys::byok_enabled(),
        inference_keys::byok_base_url(provider_id).is_some(),
        has_key,
    ))
}

/// Find a zero-cost route for `model`, in order: a catalog alias (not open
/// lane) on the person's own key, a `<provider>/<model>` on their own key,
/// then `<host>/<model>` on their own online host. The inner `Err` lists why
/// nothing matched; the outer one is a database error.
async fn resolve(
    state: &Arc<ApiState>,
    user_id: &str,
    model: &str,
) -> Result<Result<Candidate, Vec<String>>, ApiError> {
    let router = &state.model_router;
    let mut reasons = Vec::new();

    if router.is_open_lane_alias(model) {
        reasons.push(format!(
            "{model} is an open-lane model, which Allternit pays for"
        ));
    }
    // Mirrors the BYOK block: a catalog alias first, else a direct
    // `<provider>/<vendor model>`.
    if let Some(provider_id) = router
        .provider_for_alias(model)
        .filter(|_| !router.is_open_lane_alias(model))
    {
        if routes_on_own_key(state, user_id, provider_id).await? {
            let upstream = router
                .upstream_for_alias(model)
                .ok_or_else(|| ApiError::BadRequest(format!("Unknown model alias: {model}")))?;
            return Ok(Ok(Candidate::Byok {
                provider_id: provider_id.to_string(),
                upstream: upstream.to_string(),
            }));
        }
        reasons.push(format!("no own {provider_id} key for {model}"));
    } else if let Some((provider_id, vendor_model)) = inference_keys::direct_model(model) {
        if routes_on_own_key(state, user_id, provider_id).await? {
            return Ok(Ok(Candidate::Byok {
                provider_id: provider_id.to_string(),
                upstream: vendor_model.to_string(),
            }));
        }
        reasons.push(format!("no own {provider_id} key for {model}"));
    }

    match model_hosts::parse_model_ref(model) {
        Some((host_id, model_id)) => {
            if model_hosts::owner_serves(user_id, host_id, model_id).await {
                return Ok(Ok(Candidate::Device {
                    host_id: host_id.to_string(),
                    model_id: model_id.to_string(),
                }));
            }
            reasons.push(format!(
                "no online host {host_id} of yours serves {model_id}"
            ));
        }
        None if reasons.is_empty() => {
            reasons.push(format!(
                "{model} does not run on your own key or your own host"
            ));
        }
        None => {}
    }
    Ok(Err(reasons))
}

/// Prompt tokens (the same estimate Sign in with Allternit reserves with).
fn prompt_estimate(request: &ChatCompletionRequest) -> u64 {
    oauth_spend::input_token_estimate(request)
}

/// Tokens to hold: prompt estimate plus `max_tokens` (or
/// `max_completion_tokens`, or 4096). The request is not changed.
fn reserve_estimate(request: &ChatCompletionRequest) -> u64 {
    let output = request
        .max_tokens
        .map(u64::from)
        .or_else(|| {
            request
                .extra
                .get("max_completion_tokens")
                .and_then(serde_json::Value::as_u64)
        })
        .unwrap_or(DEFAULT_OUTPUT_TOKENS);
    prompt_estimate(request).saturating_add(output)
}

async fn release_logged(guard: quota::QuotaGuard) {
    let id = guard.id().to_string();
    if let Err(error) = guard.release().await {
        tracing::error!(reservation = %id, %error, "zero-cost reservation release failed");
    }
}

/// Run one opted-in chat completion on a zero-cost route, or refuse it.
/// Policy refusals come back as `Ok(zero_cost_policy_error response)`, like
/// `billing::spend_allowed`; dispatch errors as `Err`, after the hold is
/// released.
pub(super) async fn chat_completions(
    state: &Arc<ApiState>,
    user_id: &str,
    request: ChatCompletionRequest,
    attribution: InferenceAttribution,
    zc: ZeroCostRequest,
) -> Result<Response, ApiError> {
    let model = request.model.clone();

    // a. A candidate route, or no reservation at all.
    let candidate = match resolve(state, user_id, &model).await? {
        Ok(candidate) => candidate,
        Err(reasons) => return Ok(ZeroCostError::NoEligibleRoute { reasons }.into_response()),
    };

    // b. The registry record must be enabled, zero-cost, permitted, in review.
    let record = policy::find(candidate.billing_class(), candidate.registry_provider());
    if let Err(refusal) = policy::evaluate(record, &zc, Utc::now().date_naive()) {
        return Ok(refusal.into_response());
    }
    let Some(record) = record else {
        return Ok(ZeroCostError::NoEligibleRoute {
            reasons: vec!["no route matches this model".to_string()],
        }
        .into_response());
    };

    // c. Idempotency key and token hold.
    let idempotency_key = zc
        .idempotency_key
        .clone()
        .or_else(|| attribution.request_id.clone())
        .unwrap_or_else(|| format!("req_{}", uuid::Uuid::new_v4().simple()));
    let prompt_tokens = prompt_estimate(&request);
    let est_tokens = i64::try_from(reserve_estimate(&request)).unwrap_or(i64::MAX);
    let streaming = request.is_streaming();

    // d. Reserve, then mark dispatched; never dispatch on a failed mark.
    let mut guard = match quota::reserve_at(
        &state.db,
        user_id,
        &idempotency_key,
        &record.id,
        record.billing_class.as_str(),
        &model,
        est_tokens,
        quota::limits_from_env(),
        Utc::now(),
    )
    .await
    {
        Ok(guard) => guard,
        Err(refusal) => return Ok(refusal.into_response()),
    };
    if let Err(refusal) = guard.dispatched().await {
        release_logged(guard).await;
        return Ok(refusal.into_response());
    }

    tracing::info!(
        user_id = %user_id,
        route_id = %record.id,
        streaming = streaming,
        "zero-cost chat completion dispatched"
    );

    // e. Dispatch on the person's own key or own host.
    let dispatched = match &candidate {
        Candidate::Byok {
            provider_id,
            upstream,
        } => {
            super::byok_chat_completions(
                state,
                user_id,
                provider_id,
                upstream.clone(),
                request,
                attribution,
            )
            .await
        }
        Candidate::Device { .. } => match serde_json::to_value(&request) {
            Ok(body) => model_hosts::relay_chat(user_id, body).await,
            Err(error) => Err(ApiError::from(error)),
        },
    };

    // f. Error or non-2xx gives the hold back; success reconciles.
    let response = match dispatched {
        Ok(response) => response,
        Err(error) => {
            release_logged(guard).await;
            return Err(error);
        }
    };
    if !response.status().is_success() {
        release_logged(guard).await;
        return Ok(response);
    }
    let event_stream = streaming
        || response
            .headers()
            .get(header::CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .is_some_and(|value| value.starts_with("text/event-stream"));
    let mut response = if event_stream {
        quota::guard_stream(response, guard, prompt_tokens)
    } else {
        quota::reconcile_json(response, guard, prompt_tokens).await?
    };

    // g. Which zero-cost class served it.
    response.headers_mut().insert(
        ROUTE_CLASS_HEADER,
        HeaderValue::from_static(record.billing_class.as_str()),
    );
    Ok(response)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::auth::{AuthContext, AuthenticatedUser};
    use crate::routes::test_support::{test_state, MockGateway};
    use axum::http::StatusCode;
    use serde_json::{json, Value};

    const MIGRATION: &str = include_str!("../../../migrations_pg/173_zero_cost_quota.sql");

    fn request(model: &str) -> ChatCompletionRequest {
        serde_json::from_value(json!({
            "model": model,
            "messages": [{ "role": "user", "content": "hello" }],
        }))
        .unwrap()
    }

    fn opt_in() -> ZeroCostRequest {
        ZeroCostRequest {
            allow_paid_fallback: false,
            idempotency_key: None,
        }
    }

    /// Test state with migration 173 applied; None (test skipped) when
    /// `TEST_DATABASE_URL` is not set.
    async fn state_with_quota_tables() -> Option<Arc<ApiState>> {
        if std::env::var("TEST_DATABASE_URL").is_err() {
            eprintln!("skipped: TEST_DATABASE_URL is not set");
            return None;
        }
        let state = test_state(Arc::new(MockGateway::new(None, vec![]))).await;
        sqlx::raw_sql(MIGRATION).execute(&state.db).await.unwrap();
        Some(state)
    }

    async fn reservations_for(state: &ApiState, user_id: &str) -> i64 {
        sqlx::query_scalar("SELECT COUNT(*) FROM zero_cost_reservations WHERE user_id = $1")
            .bind(user_id)
            .fetch_one(&state.db)
            .await
            .unwrap()
    }

    async fn error_body(response: Response) -> (StatusCode, Value) {
        let status = response.status();
        let bytes = axum::body::to_bytes(response.into_body(), 1_000_000)
            .await
            .unwrap();
        (status, serde_json::from_slice(&bytes).unwrap())
    }

    #[test]
    fn reserve_estimate_adds_output_cap_or_default() {
        let base = request("kimi-k3");
        let prompt = prompt_estimate(&base);
        assert_eq!(reserve_estimate(&base), prompt + DEFAULT_OUTPUT_TOKENS);

        let mut capped = request("kimi-k3");
        capped.max_tokens = Some(100);
        assert_eq!(reserve_estimate(&capped), prompt + 100);

        let mut completion_cap = request("kimi-k3");
        completion_cap
            .extra
            .insert("max_completion_tokens".to_string(), json!(250));
        assert_eq!(reserve_estimate(&completion_cap), prompt + 250);
        // The estimate never changes the request.
        assert_eq!(completion_cap.max_tokens, None);
    }

    #[test]
    fn candidates_map_to_their_registry_records() {
        let byok = Candidate::Byok {
            provider_id: "openai".into(),
            upstream: "gpt-test".into(),
        };
        assert_eq!(byok.billing_class(), BillingClass::UserByok);
        assert_eq!(byok.registry_provider(), "openai");
        let device = Candidate::Device {
            host_id: "h1".into(),
            model_id: "lfm".into(),
        };
        assert_eq!(device.billing_class(), BillingClass::UserDevice);
        let record = policy::find(device.billing_class(), device.registry_provider())
            .expect("device record");
        assert_eq!(record.id, "user_device:model_host");
    }

    /// (1) No own key (the test state has no key service) and no host: refused
    /// before any reservation row is written.
    #[tokio::test]
    async fn no_key_and_no_host_is_refused_with_no_reservation() {
        let Some(state) = state_with_quota_tables().await else {
            return;
        };
        let user = format!("user_zc_{}", uuid::Uuid::new_v4().simple());
        for model in ["kimi-k3", "xai/grok-4", "nohost/lfm2.5-350m"] {
            let response = chat_completions(
                &state,
                &user,
                request(model),
                InferenceAttribution::default(),
                opt_in(),
            )
            .await
            .unwrap();
            let (status, body) = error_body(response).await;
            assert_eq!(status, StatusCode::FORBIDDEN, "{model}");
            assert_eq!(body["error"]["code"], "NO_ELIGIBLE_ROUTE", "{model}");
            assert!(
                !body["error"]["reasons"].as_array().unwrap().is_empty(),
                "{model}"
            );
        }
        assert_eq!(reservations_for(&state, &user).await, 0);
    }

    async fn reservation_states(state: &ApiState, user_id: &str) -> Vec<String> {
        sqlx::query_scalar(
            "SELECT state FROM zero_cost_reservations WHERE user_id = $1 ORDER BY created_at",
        )
        .bind(user_id)
        .fetch_all(&state.db)
        .await
        .unwrap()
    }

    fn chunk(content: &str, finish: Option<&str>, usage: Option<Value>) -> Value {
        let mut c = json!({
            "id": "chatcmpl-test",
            "object": "chat.completion.chunk",
            "created": 1,
            "model": "lfm2.5-350m",
            "choices": [{ "index": 0, "delta": { "content": content }, "finish_reason": finish }],
        });
        if let Some(usage) = usage {
            c["usage"] = usage;
        }
        c
    }

    /// (2) User A's real online host serves A, and is refused for user B with
    /// nothing reserved for B. A's JSON call ends RECONCILED and is labelled
    /// `user_device`.
    #[tokio::test]
    async fn own_host_serves_owner_and_refuses_others() {
        let Some(state) = state_with_quota_tables().await else {
            return;
        };
        let id = uuid::Uuid::new_v4().simple().to_string();
        let (user_a, user_b, host) = (
            format!("user_zc_a_{id}"),
            format!("user_zc_b_{id}"),
            format!("host-{id}"),
        );
        let usage = json!({ "prompt_tokens": 5, "completion_tokens": 2, "total_tokens": 7 });
        model_hosts::test_host::register(
            &user_a,
            &host,
            &["lfm2.5-350m"],
            model_hosts::test_host::Reply::Chunks(vec![chunk("hi", Some("stop"), Some(usage))]),
        )
        .await;
        let model = format!("{host}/lfm2.5-350m");

        let refused = chat_completions(
            &state,
            &user_b,
            request(&model),
            InferenceAttribution::default(),
            opt_in(),
        )
        .await
        .unwrap();
        let (status, body) = error_body(refused).await;
        assert_eq!(status, StatusCode::FORBIDDEN);
        assert_eq!(body["error"]["code"], "NO_ELIGIBLE_ROUTE");
        assert_eq!(reservations_for(&state, &user_b).await, 0);

        let served = chat_completions(
            &state,
            &user_a,
            request(&model),
            InferenceAttribution::default(),
            opt_in(),
        )
        .await
        .unwrap();
        assert_eq!(served.status(), StatusCode::OK);
        assert_eq!(served.headers()[ROUTE_CLASS_HEADER], "user_device");
        let (_, body) = error_body(served).await;
        assert_eq!(body["choices"][0]["message"]["content"], "hi");
        assert_eq!(
            reservation_states(&state, &user_a).await,
            vec!["RECONCILED".to_string()]
        );
        let used: (i64, i64, i64, i64) = sqlx::query_as(
            "SELECT requests_used, requests_reserved, tokens_used, tokens_reserved \
             FROM zero_cost_quota_windows WHERE user_id = $1",
        )
        .bind(&user_a)
        .fetch_one(&state.db)
        .await
        .unwrap();
        assert_eq!(used, (1, 0, 7, 0));
    }

    /// (4) A host error gives the hold back: the row ends RELEASED and the
    /// caller gets the relay's error.
    #[tokio::test]
    async fn host_error_releases_the_hold() {
        let Some(state) = state_with_quota_tables().await else {
            return;
        };
        let id = uuid::Uuid::new_v4().simple().to_string();
        let (user, host) = (format!("user_zc_err_{id}"), format!("host-err-{id}"));
        model_hosts::test_host::register(
            &user,
            &host,
            &["lfm2.5-350m"],
            model_hosts::test_host::Reply::Error("out of memory".to_string()),
        )
        .await;
        let response = chat_completions(
            &state,
            &user,
            request(&format!("{host}/lfm2.5-350m")),
            InferenceAttribution::default(),
            opt_in(),
        )
        .await
        .unwrap();
        assert_eq!(response.status(), StatusCode::BAD_GATEWAY);
        assert_eq!(
            reservation_states(&state, &user).await,
            vec!["RELEASED".to_string()]
        );
    }

    /// (5) A stream reaches the caller unchanged and ends RECONCILED with the
    /// usage from its last chunk.
    #[tokio::test]
    async fn stream_passes_through_and_reconciles() {
        let Some(state) = state_with_quota_tables().await else {
            return;
        };
        let id = uuid::Uuid::new_v4().simple().to_string();
        let (user, host) = (format!("user_zc_sse_{id}"), format!("host-sse-{id}"));
        let usage = json!({ "prompt_tokens": 9, "completion_tokens": 3, "total_tokens": 12 });
        let chunks = vec![
            chunk("he", None, None),
            chunk("llo", Some("stop"), Some(usage)),
        ];
        model_hosts::test_host::register(
            &user,
            &host,
            &["lfm2.5-350m"],
            model_hosts::test_host::Reply::Chunks(chunks.clone()),
        )
        .await;
        let mut streamed = request(&format!("{host}/lfm2.5-350m"));
        streamed.stream = Some(true);
        let response = chat_completions(
            &state,
            &user,
            streamed,
            InferenceAttribution::default(),
            opt_in(),
        )
        .await
        .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let bytes = axum::body::to_bytes(response.into_body(), 1_000_000)
            .await
            .unwrap();
        let expected = format!(
            "data: {}\n\ndata: {}\n\ndata: [DONE]\n\n",
            chunks[0], chunks[1]
        );
        assert_eq!(String::from_utf8(bytes.to_vec()).unwrap(), expected);
        // Reconcile runs as the body ends; give its write a moment to land.
        for _ in 0..50 {
            if reservation_states(&state, &user).await == ["RECONCILED"] {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        assert_eq!(
            reservation_states(&state, &user).await,
            vec!["RECONCILED".to_string()]
        );
    }

    fn dev_auth() -> AuthContext {
        AuthContext {
            user: AuthenticatedUser::development_user(),
            is_development: true,
        }
    }

    /// (3) Without the header (`None`) the attributed path is unchanged: the
    /// test state's router is disabled, so it stops at the same 503 as before.
    /// With the header, plan and linked models are refused before any plan or
    /// linked-org route runs.
    #[tokio::test]
    async fn header_absent_keeps_the_existing_path() {
        let Some(state) = state_with_quota_tables().await else {
            return;
        };
        let none = super::super::chat_completions_attributed(
            &state,
            dev_auth(),
            request("kimi-k3"),
            InferenceAttribution::default(),
            None,
        )
        .await;
        assert!(
            matches!(none, Err(ApiError::ServiceUnavailable(_))),
            "expected the unchanged 503 path"
        );

        for model in ["plan/claude/opus", "linked/claude/claude-opus-4"] {
            let refused = super::super::chat_completions_attributed(
                &state,
                dev_auth(),
                request(model),
                InferenceAttribution::default(),
                Some(opt_in()),
            )
            .await
            .unwrap();
            let (status, body) = error_body(refused).await;
            assert_eq!(status, StatusCode::FORBIDDEN, "{model}");
            assert_eq!(body["error"]["code"], "NO_ELIGIBLE_ROUTE", "{model}");
        }
        assert_eq!(reservations_for(&state, "dev-user").await, 0);
    }
}
