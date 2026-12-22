//! Personal, free-only keys. Do not derive eligibility from the ordinary BYOK flag.
use crate::{
    model_router::ChatCompletionRequest,
    services::{
        inference_keys::mask_key,
        zero_cost::{
            quota,
            registry::{free_review, FreeReview, FREE_PROVIDERS},
        },
    },
    ApiError, ApiState,
};
use axum::{
    extract::{ConnectInfo, Extension, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD as B64, Engine as _};
use chrono::Utc;
use hmac::{Hmac, Mac};
use serde::Deserialize;
use serde_json::{json, Value};
use sha2::Sha256;
use std::{
    net::SocketAddr,
    sync::{Arc, OnceLock},
    time::Duration,
};

pub(crate) type Peer = Option<Extension<ConnectInfo<SocketAddr>>>;

fn allowed(review: &FreeReview, peer: &Peer, headers: &HeaderMap) -> bool {
    // The edge must overwrite this header. Ignore it on direct requests.
    std::env::var("FREE_GEO_HEADER_TRUSTED").as_deref() == Ok("1")
        && peer.as_ref().is_some_and(|p| p.0 .0.ip().is_loopback())
        && headers.get_all("cf-ipcountry").iter().count() == 1
        && headers
            .get("cf-ipcountry")
            .and_then(|v| v.to_str().ok())
            .is_some_and(|c| {
                c.len() == 2
                    && c != "XX"
                    && c.bytes().all(|b| b.is_ascii_uppercase())
                    && review.regions.iter().any(|r| r == c)
            })
}

fn unavailable() -> ApiError {
    ApiError::ServiceUnavailable("Free access cannot be verified. Try again later.".into())
}
fn stale() -> ApiError {
    ApiError::Conflict("Setup expired or your account changed. Start again.".into())
}
fn blocked() -> ApiError {
    ApiError::Forbidden("Free access is unavailable for this account or location.".into())
}

async fn eligible(
    state: &ApiState,
    user: &str,
    id: &str,
    peer: &Peer,
    h: &HeaderMap,
) -> Result<FreeReview, ApiError> {
    let review = free_review(id)
        .filter(|r| allowed(r, peer, h))
        .ok_or_else(blocked)?;
    if state.inference_key_service.is_none() {
        return Err(unavailable());
    }
    if !matches!(
        crate::services::user_trust::clerk_primary_email_status(user).await,
        Ok(Some((_, true)))
    ) {
        return Err(ApiError::Forbidden(
            "Verify your email before using a free key.".into(),
        ));
    }
    Ok(review)
}

// Process-local proofs expire on restart. Never cache a caller's key or log a proof.
fn tag(parts: &[&str]) -> Hmac<Sha256> {
    static SECRET: OnceLock<[u8; 32]> = OnceLock::new();
    let mut mac =
        Hmac::<Sha256>::new_from_slice(SECRET.get_or_init(rand::random)).expect("fixed HMAC key");
    for s in parts {
        mac.update(&(s.len() as u64).to_be_bytes());
        mac.update(s.as_bytes());
    }
    mac
}
fn token(parts: &[&str]) -> String {
    B64.encode(tag(parts).finalize().into_bytes())
}
fn revision(user: &str, id: &str, nonce: Option<&[u8]>, version: &str) -> String {
    token(&[
        "revision",
        user,
        id,
        &nonce.map(|n| B64.encode(n)).unwrap_or_default(),
        version,
    ])
}

async fn nonce(state: &ApiState, user: &str, id: &str) -> Result<Option<Vec<u8>>, ApiError> {
    sqlx::query_scalar(
        "SELECT key_nonce FROM user_inference_keys WHERE user_id=$1 AND provider_id=$2",
    )
    .bind(user)
    .bind(id)
    .fetch_optional(&state.db)
    .await
    .map_err(ApiError::DatabaseError)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Preference {
    provider_id: String,
    revision: String,
}

pub(super) async fn prefer(
    State(state): State<Arc<ApiState>>,
    h: HeaderMap,
    Json(input): Json<Preference>,
) -> Result<Json<Value>, ApiError> {
    let user = crate::auth::require_session_user(&state.db, &h).await?.id;
    let id = &input.provider_id;
    let r = free_review(id).ok_or_else(blocked)?;
    let old = nonce(&state, &user, id).await?.ok_or_else(stale)?;
    if input.revision != revision(&user, id, Some(&old), &r.version) {
        return Err(stale());
    }
    let updated=sqlx::query("UPDATE user_inference_keys SET free_preferred_at=clock_timestamp() WHERE user_id=$1 AND provider_id=$2 AND key_nonce=$3 AND status=$4")
        .bind(user).bind(id).bind(old).bind(format!("free_only:{}",r.version))
        .execute(&state.db).await.map_err(ApiError::DatabaseError)?;
    if updated.rows_affected() != 1 {
        return Err(stale());
    }
    Ok(Json(json!({"preferred":id})))
}

type Control = (String, Vec<u8>, String, Option<chrono::DateTime<Utc>>);
async fn controls(state: &ApiState, user: &str) -> Result<Vec<Control>, ApiError> {
    sqlx::query_as(
        r"SELECT provider_id,key_nonce,status,free_retry_at FROM user_inference_keys
        WHERE user_id=$1 AND starts_with(status,'free_only:')
        ORDER BY free_preferred_at DESC NULLS LAST, created_at, provider_id",
    )
    .bind(user)
    .fetch_all(&state.db)
    .await
    .map_err(ApiError::DatabaseError)
}

// Return a suggestion only. The client must explicitly authorize each new send.
async fn suggestion(
    state: &ApiState,
    user: &str,
    current: &str,
    peer: &Peer,
    h: &HeaderMap,
) -> Option<Value> {
    for (id, nonce, status, retry) in controls(state, user).await.ok()? {
        if id == current || retry.is_some_and(|at| at > Utc::now()) {
            continue;
        }
        let Some(r) = free_review(&id).filter(|r| allowed(r, peer, h)) else {
            continue;
        };
        if status != format!("free_only:{}", r.version) {
            continue;
        }
        let p = FREE_PROVIDERS.iter().find(|p| p.provider_id == id)?;
        return Some(
            json!({"model":format!("free-key/{id}"),"provider_id":id,"name":p.name,
            "disclosure":p.disclosure,"revision":revision(user,&id,Some(&nonce),&r.version)}),
        );
    }
    None
}

pub(super) async fn list(
    State(state): State<Arc<ApiState>>,
    peer: Peer,
    h: HeaderMap,
) -> Result<Response, ApiError> {
    let user = crate::auth::require_session_user(&state.db, &h).await?.id;
    let service = state
        .inference_key_service
        .as_ref()
        .ok_or_else(unavailable)?;

    let order = controls(&state, &user).await?;
    let mut rows = Vec::new();
    for p in FREE_PROVIDERS {
        let id = p.provider_id;
        let review = free_review(id);
        let enabled = review.as_ref().is_some_and(|r| allowed(r, &peer, &h));
        let version = review.as_ref().map_or("", |r| r.version.as_str());
        let snapshot = service.free_snapshot(&user, id).await?;
        let old = snapshot.as_ref().map(|s| s.0.as_slice());
        let key = snapshot.as_ref();
        let ready = enabled && key.is_some_and(|k| k.2 == format!("free_only:{version}"));
        let mut row = json!(p);
        row["enabled"] = json!(enabled);
        row["revision"] = json!(revision(&user, id, old, version));
        row["masked"] = json!(key.map(|k| &k.1));
        row["free_only"] = json!(key.is_some_and(|k| k.2.starts_with("free_only:")));
        let entry = order
            .iter()
            .find(|e| e.0 == id && Some(e.1.as_slice()) == old);
        let retry = entry.and_then(|e| e.3).filter(|at| *at > Utc::now());
        row["retry_at"] = json!(retry);
        row["model"] = json!((ready && retry.is_none()).then(|| format!("free-key/{id}")));
        if review.is_some() && !enabled {
            row["restriction"] = json!("Region unknown or unsupported.");
        }
        rows.push(row);
    }
    rows.sort_by_key(|row| {
        order
            .iter()
            .position(|e| row["provider_id"] == e.0)
            .unwrap_or(usize::MAX)
    });
    Ok((
        [(axum::http::header::CACHE_CONTROL, "private, no-store")],
        Json(json!({"providers":rows})),
    )
        .into_response())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Input {
    provider_id: String,
    api_key: String,
    revision: String,
    accepted: bool,
    #[serde(default)]
    replace: bool,
    #[serde(default)]
    proof: String,
}

async fn prepare(
    state: &ApiState,
    peer: Peer,
    h: HeaderMap,
    input: &Input,
) -> Result<(String, FreeReview, Option<Vec<u8>>), ApiError> {
    let user = crate::auth::require_session_user(&state.db, &h).await?.id;
    let id = &input.provider_id;
    let key = input.api_key.trim();
    if !input.accepted
        || !(12..=1024).contains(&key.len())
        || !key.bytes().all(|b| b.is_ascii_graphic())
    {
        return Err(ApiError::BadRequest(
            "Review the terms and enter a valid key.".into(),
        ));
    }
    let review = eligible(state, &user, id, &peer, &h).await?;
    let old = nonce(state, &user, id).await?;
    if input.revision != revision(&user, id, old.as_deref(), &review.version) {
        return Err(stale());
    }
    Ok((user, review, old))
}

fn proof_mac(input: &Input, r: &FreeReview, expires: &str) -> Hmac<Sha256> {
    tag(&[
        "checked",
        &input.revision,
        &r.model,
        &r.endpoint,
        input.api_key.trim(),
        expires,
    ])
}

pub(super) async fn check(
    State(state): State<Arc<ApiState>>,
    peer: Peer,
    h: HeaderMap,
    Json(input): Json<Input>,
) -> Result<Response, ApiError> {
    let (user, r, _) = prepare(&state, peer, h, &input).await?;
    let key = input.api_key.trim();
    let probe = json!([{"role":"user","content":"Reply OK."}]);
    let result = send(
        &state,
        &user,
        &r,
        key,
        probe,
        3,
        16,
        &uuid::Uuid::new_v4().to_string(),
        None,
    )
    .await?;
    let (_, limits) = match result {
        Ok(data) => data,
        Err(refusal) => return Ok(refusal),
    };
    let expires = (Utc::now().timestamp() + 300).to_string();
    let proof = format!(
        "{}.{}",
        expires,
        B64.encode(proof_mac(&input, &r, &expires).finalize().into_bytes())
    );
    Ok((
        [(axum::http::header::CACHE_CONTROL, "no-store")],
        Json(json!({"proof":proof,"masked":mask_key(key),"limits":limits,"model":r.model})),
    )
        .into_response())
}

pub(super) async fn save(
    State(state): State<Arc<ApiState>>,
    peer: Peer,
    h: HeaderMap,
    Json(input): Json<Input>,
) -> Result<Json<Value>, ApiError> {
    let (user, r, old) = prepare(&state, peer, h, &input).await?;
    let (expires, signature) = input.proof.split_once('.').ok_or_else(stale)?;
    if expires.parse::<i64>().unwrap_or_default() <= Utc::now().timestamp()
        || old.is_some() != input.replace
    {
        return Err(stale());
    }
    proof_mac(&input, &r, expires)
        .verify_slice(&B64.decode(signature).map_err(|_| stale())?)
        .map_err(|_| stale())?;
    let key = input.api_key.trim();
    state
        .inference_key_service
        .as_ref()
        .ok_or_else(unavailable)?
        .save_free(&user, &input.provider_id, key, &r.version, old)
        .await?;
    Ok(Json(
        json!({"masked":mask_key(key),"model":format!("free-key/{}",input.provider_id)}),
    ))
}

fn retry_seconds(value: &str, now: chrono::DateTime<Utc>) -> Option<u64> {
    if let Ok(n) = value.trim().parse::<u64>() {
        return Some(n);
    }
    let at = chrono::DateTime::parse_from_rfc2822(value)
        .ok()?
        .with_timezone(&Utc);
    Some(((at - now).num_milliseconds().max(0) as u64).div_ceil(1000))
}

fn limited(retry: Option<u64>, next: Option<Value>) -> Response {
    let body = json!({"error":{
        "code":"free_quota_exhausted", "scope":"provider","retry_after":retry,"next":next,
        "message":"Wait or approve another free key for this request."
    }});
    let mut res = (StatusCode::TOO_MANY_REQUESTS, Json(body)).into_response();
    if let Some(seconds) = retry {
        if let Ok(value) = seconds.to_string().parse() {
            res.headers_mut()
                .insert(axum::http::header::RETRY_AFTER, value);
        }
    }
    res
}

// One explicit destination per request. No upstream options from the caller,
// plugins, provider fallback, auto routing, image input or paid tools.
fn payload(r: &FreeReview, messages: Value, cap: u32) -> Value {
    json!({"model":r.model,"messages":messages,"max_tokens":cap,"stream":false,
        "provider":{"only":[r.endpoint],"allow_fallbacks":false,"data_collection":"deny",
                    "max_price":{"prompt":0,"completion":0,"request":0}}})
}

async fn send(
    state: &ApiState,
    user: &str,
    r: &FreeReview,
    key: &str,
    messages: Value,
    cap: u32,
    estimate: i64,
    request_id: &str,
    chat_context: Option<(&[u8], &Peer, &HeaderMap)>,
) -> Result<Result<(Value, Value), Response>, ApiError> {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(45))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|_| unavailable())?;
    let reservation = quota::reserve_at(
        &state.db,
        user,
        &format!("free:{request_id}"),
        &format!("free-key/{}", r.provider),
        "user_byok",
        &r.model,
        estimate + i64::from(cap),
        quota::limits_from_env(),
        Utc::now(),
    )
    .await;
    let mut guard = match reservation {
        Ok(g)=>g,
        Err(crate::services::zero_cost::ZeroCostError::QuotaExhausted{resets_at,..})=>return Ok(Err((StatusCode::TOO_MANY_REQUESTS,
            Json(json!({"error":{"code":"free_quota_exhausted","scope":"person","resets_at":resets_at,"message":"Wait for your account limit to reset."}}))).into_response())),
        Err(refusal)=>return Ok(Err(refusal.into_response())),
    };
    guard.dispatched().await.map_err(|_| unavailable())?;
    let response = client
        .post("https://openrouter.ai/api/v1/chat/completions")
        .bearer_auth(key)
        .json(&payload(r, messages, cap))
        .send()
        .await
        .map_err(|_| unavailable())?;
    if !response.status().is_success() {
        let _ = sqlx::query(
            "UPDATE zero_cost_reservations SET free_http_status=$1 WHERE id=$2 AND user_id=$3",
        )
        .bind(i32::from(response.status().as_u16()))
        .bind(guard.id())
        .bind(user)
        .execute(&state.db)
        .await;
    }
    if response.status().as_u16() == 429 {
        let retry = response
            .headers()
            .get("retry-after")
            .and_then(|v| retry_seconds(v.to_str().ok()?, Utc::now()));
        guard.release().await.map_err(|_| unavailable())?;
        let next = if let Some((nonce, peer, h)) = chat_context {
            // No upstream reset given: use a short local hold, never call it the provider reset.
            let until = Utc::now()
                .checked_add_signed(
                    chrono::Duration::try_seconds(
                        retry.unwrap_or(60).try_into().map_err(|_| unavailable())?,
                    )
                    .ok_or_else(unavailable)?,
                )
                .ok_or_else(unavailable)?;
            sqlx::query("UPDATE user_inference_keys SET free_retry_at=GREATEST(free_retry_at,$1) WHERE user_id=$2 AND provider_id=$3 AND key_nonce=$4")
                .bind(until).bind(user).bind(&r.provider).bind(nonce).execute(&state.db).await.map_err(ApiError::DatabaseError)?;
            suggestion(state, user, &r.provider, peer, h).await
        } else {
            None
        };
        return Ok(Err(limited(retry, next)));
    }
    if !response.status().is_success() {
        let denied = matches!(response.status().as_u16(), 401 | 403);
        guard.release().await.map_err(|_| unavailable())?;
        return Err(if denied {
            ApiError::BadRequest("Key rejected. Check the key and provider permissions.".into())
        } else {
            unavailable()
        });
    }
    let header = |name: &str| {
        response
            .headers()
            .get(name)
            .and_then(|v| v.to_str().ok()?.parse::<u64>().ok())
    };
    let limits = json!({"requests":header("x-ratelimit-limit"),"remaining":header("x-ratelimit-remaining"),
        "observed_at":Utc::now(),"source":"provider","scope":"provider window"});
    let body: Value = response.json().await.map_err(|_| unavailable())?;
    if body["choices"][0]["message"]["content"].as_str().is_none() {
        return Err(unavailable());
    }
    let usage = &body["usage"];
    // Keep an ambiguous or unexpectedly billable result out of setup and chat.
    if usage["cost"].as_f64() != Some(0.0) {
        return Err(unavailable());
    }
    guard
        .reconcile(
            usage["prompt_tokens"].as_i64().unwrap_or(estimate),
            usage["completion_tokens"]
                .as_i64()
                .unwrap_or(i64::from(cap)),
        )
        .await
        .map_err(|_| unavailable())?;
    Ok(Ok((body, limits)))
}

pub(crate) async fn chat(
    state: &ApiState,
    user: &str,
    peer: Peer,
    h: &HeaderMap,
    mut request: ChatCompletionRequest,
) -> Result<Response, ApiError> {
    let id = request
        .model
        .strip_prefix("free-key/")
        .ok_or_else(blocked)?;
    let approved = request.extra.remove("free_key_revision");
    if !request.extra.is_empty()
        || request.messages.is_empty()
        || request.messages.iter().any(|m| {
            !m.content.is_string()
                || !m.extra.is_empty()
                || !matches!(m.role.as_str(), "user" | "assistant" | "system")
        })
    {
        return Err(ApiError::BadRequest(
            "Free keys support plain text without tools.".into(),
        ));
    }
    if let Some(line) = crate::services::hard_line::standard_check(&request.messages) {
        crate::services::open_lane::record_block(&state.db, user, line.category()).await;
        return Ok(crate::services::open_lane::hard_line_response(
            line.category(),
        ));
    }
    let estimate = serde_json::to_vec(&request.messages)?.len() as i64;
    if estimate > 32000 {
        return Err(ApiError::BadRequest(
            "Shorten this chat before sending.".into(),
        ));
    }
    let r = eligible(state, user, id, &peer, h).await?;
    let (key, nonce, retry_at) = state
        .inference_key_service
        .as_ref()
        .ok_or_else(unavailable)?
        .free_key(user, id, &r.version)
        .await?;
    if let Some(approved) = approved {
        if approved.as_str() != Some(revision(user, id, Some(&nonce), &r.version).as_str()) {
            return Err(stale());
        }
    }
    if let Some(at) = retry_at.filter(|at| *at > Utc::now()) {
        return Ok(limited(
            Some((at - Utc::now()).num_seconds().max(0) as u64 + 1),
            suggestion(state, user, id, &peer, h).await,
        ));
    }
    let request_id = h
        .get("idempotency-key")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| uuid::Uuid::parse_str(s).ok())
        .ok_or_else(|| ApiError::BadRequest("Provide a UUID Idempotency-Key.".into()))?;
    let outcome = send(
        state,
        user,
        &r,
        &key,
        json!(request.messages),
        request.max_tokens.unwrap_or(1024).clamp(1, 1024),
        estimate,
        &request_id.to_string(),
        Some((&nonce, &peer, h)),
    )
    .await?;
    match outcome {
        Ok((body,_)) if request.is_streaming() => {
            // Native readers consume SSE. Buffer a single free text completion so a
            // 429 is always an HTTP refusal before any bytes have been returned.
            let chunk=json!({"id":request_id.to_string(),"model":request.model,"object":"chat.completion.chunk",
                "choices":[{"index":0,"delta":{"role":"assistant","content":body["choices"][0]["message"]["content"]},"finish_reason":null}]});
            let end=json!({"choices":[{"index":0,"delta":{},"finish_reason":"stop"}],"usage":body["usage"]});
            Ok(([(axum::http::header::CONTENT_TYPE,"text/event-stream"),(axum::http::header::CACHE_CONTROL,"no-store")],
                format!("data: {chunk}\n\ndata: {end}\n\ndata: [DONE]\n\n")).into_response())
        }
        Ok((body,_))=>Ok(Json(json!({"id":request_id.to_string(),"model":request.model,"object":"chat.completion","choices":[{"index":0,"message":{"role":"assistant","content":body["choices"][0]["message"]["content"]},"finish_reason":body["choices"][0]["finish_reason"]}],"usage":body["usage"]})).into_response()),
        Err(response)=>Ok(response)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retry_window_accepts_both_http_forms_without_guessing() {
        let now = chrono::DateTime::parse_from_rfc3339("2026-12-20T20:00:00Z")
            .unwrap()
            .with_timezone(&Utc);
        assert_eq!(retry_seconds("90", now), Some(90));
        assert_eq!(
            retry_seconds("Sun, 20 Dec 2026 20:01:00 GMT", now),
            Some(60)
        );
        assert_eq!(retry_seconds("yesterday", now), None);
        assert_eq!(retry_seconds("-4", now), None);
    }

    #[test]
    fn setup_revision_is_bound_to_account_provider_key_and_review() {
        let first = revision("a", "openrouter", None, "v1");
        for changed in [
            revision("b", "openrouter", None, "v1"),
            revision("a", "groq", None, "v1"),
            revision("a", "openrouter", Some(&[1]), "v1"),
            revision("a", "openrouter", None, "v2"),
        ] {
            assert_ne!(first, changed);
        }
    }

    #[test]
    fn text_adapter_pins_endpoint_and_zero_price() {
        let r = FreeReview {
            provider: "openrouter".into(),
            reviewer: "test".into(),
            regions: vec!["US".into()],
            model: "test/model:free".into(),
            endpoint: "test-only".into(),
            expires: Utc::now().date_naive(),
            evidence: "https://example.invalid".into(),
            version: "1".into(),
        };
        let body = payload(&r, json!([]), 3);
        assert_eq!(body["provider"]["only"], json!(["test-only"]));
        assert_eq!(body["provider"]["allow_fallbacks"], false);
        assert_eq!(
            body["provider"]["max_price"],
            json!({"prompt":0,"completion":0,"request":0})
        );
        assert!(body.get("tools").is_none());
    }
}
