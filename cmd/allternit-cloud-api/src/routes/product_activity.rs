//! Product activity routes (migration 176; contract:
//! handoffs/admin-console-split-2026-12-04/CONTRACT.md in the workspace).
//!
//! - `POST /api/v1/activity`: a batch of up to 50 allow-listed events from a
//!   signed-in client. 204 for any valid body, also when the user turned
//!   "Share usage" off (then nothing is stored). 400 bad body, 401 no auth,
//!   429 over 600 events per user per hour.
//! - `GET` / `PUT /api/v1/me/usage-prefs`: `{ share_usage, tips_email }`.
//! - `GET` / `POST /api/v1/email/unsubscribe?t=<token>`: no sign-in; the
//!   HMAC token names the user. GET shows a confirm page, POST (also the
//!   RFC 8058 one-click POST) turns tips email and the newsletter off.
//! - `GET` / `POST /api/v1/email/newsletter?t=<token>`: no sign-in. GET only
//!   shows a confirm page (so mail scanners never opt anyone in); POST turns
//!   the monthly newsletter on (contract §10).
//! - Admin only (`ALLTERNIT_ADMIN_USER_IDS`, 403 otherwise):
//!   `GET /api/v1/admin/activity?user_id=&limit=&before=` and
//!   `GET /api/v1/admin/segments`.

use axum::{
    body::Bytes,
    extract::{Query, State},
    http::{header, HeaderMap, StatusCode},
    response::{Html, IntoResponse, Response},
    routing::get,
    Json, Router,
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::sync::Arc;

use crate::services::product_activity::{self as activity, ActivityBatch, EventCount, UsagePrefs};
use crate::{error::ApiError, ApiState};

pub fn routes() -> Router<Arc<ApiState>> {
    Router::new()
        .route("/api/v1/activity", axum::routing::post(post_activity))
        .route("/api/v1/me/usage-prefs", get(get_usage_prefs).put(put_usage_prefs))
        .route("/api/v1/email/unsubscribe", get(unsubscribe_page).post(unsubscribe))
        .route("/api/v1/email/newsletter", get(newsletter_page).post(newsletter_opt_in))
        .route("/api/v1/admin/activity", get(admin_activity))
        .route("/api/v1/admin/segments", get(admin_segments))
}

async fn require_admin(state: &ApiState, headers: &HeaderMap) -> Result<String, ApiError> {
    let user = crate::auth::resolve_user_scoped(&state.db, headers, "account").await?;
    if !crate::auth::is_admin_user(&user.id) {
        return Err(ApiError::Forbidden("Admins only".to_string()));
    }
    Ok(user.id)
}

async fn post_activity(State(state): State<Arc<ApiState>>, headers: HeaderMap, body: Bytes) -> Result<Response, ApiError> {
    let user = crate::auth::resolve_user(&state.db, &headers).await?;
    let batch: ActivityBatch = serde_json::from_slice(&body)
        .map_err(|error| ApiError::BadRequest(format!("activity body: {error}")))?;
    let batch = activity::clean_batch(batch, Utc::now()).map_err(|error| ApiError::BadRequest(error.to_string()))?;
    if batch.events.is_empty() || !activity::get_prefs(&state.db, &user.id).await?.share_usage {
        return Ok(StatusCode::NO_CONTENT.into_response());
    }
    if let Err(retry_after) = activity::take_allowance(&user.id, batch.events.len()).await {
        return Ok((
            StatusCode::TOO_MANY_REQUESTS,
            [(header::RETRY_AFTER, retry_after.to_string())],
            Json(json!({
                "error": "activity_rate_limited",
                "message": format!("More than {} events this hour.", activity::EVENTS_PER_HOUR),
                "retry_after": retry_after,
            })),
        )
            .into_response());
    }
    activity::insert_events(&state.db, &user.id, &batch).await?;
    Ok(StatusCode::NO_CONTENT.into_response())
}

async fn get_usage_prefs(State(state): State<Arc<ApiState>>, headers: HeaderMap) -> Result<Json<UsagePrefs>, ApiError> {
    let user = crate::auth::resolve_user_scoped(&state.db, &headers, "account").await?;
    Ok(Json(activity::get_prefs(&state.db, &user.id).await?))
}

#[derive(Debug, Deserialize)]
struct PrefsUpdate {
    #[serde(default)]
    share_usage: Option<bool>,
    #[serde(default)]
    tips_email: Option<bool>,
}

async fn put_usage_prefs(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Json<UsagePrefs>, ApiError> {
    let user = crate::auth::resolve_user_scoped(&state.db, &headers, "account").await?;
    let update: PrefsUpdate = serde_json::from_slice(&body)
        .map_err(|error| ApiError::BadRequest(format!("usage prefs body: {error}")))?;
    if update.share_usage.is_none() && update.tips_email.is_none() {
        return Err(ApiError::BadRequest("Send share_usage, tips_email or both.".to_string()));
    }
    Ok(Json(activity::set_prefs(&state.db, &user.id, update.share_usage, update.tips_email).await?))
}

#[derive(Debug, Deserialize)]
struct TokenQuery {
    #[serde(default)]
    t: Option<String>,
}

fn page(status: StatusCode, title: &str, body: &str) -> Response {
    let html = format!(
        "<!DOCTYPE html><html lang=\"en\"><head><meta charset=\"utf-8\">\
         <meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\
         <title>{title}</title>\
         <style>body{{font-family:-apple-system,system-ui,sans-serif;max-width:32rem;margin:4rem auto;padding:0 1.25rem;color:#1a1a1a;line-height:1.5}}\
         button{{font:inherit;padding:.6rem 1.1rem;border-radius:.5rem;border:1px solid #1a1a1a;background:#1a1a1a;color:#fff;cursor:pointer}}</style>\
         </head><body><h1>{title}</h1>{body}</body></html>"
    );
    (status, Html(html)).into_response()
}

/// The user a request's token names, or the page to answer with. `verify`
/// is the token kind's check (unsubscribe or newsletter).
fn token_user(query: &TokenQuery, verify: fn(&str, &str) -> Option<String>) -> Result<String, Response> {
    let Some(secret) = activity::unsubscribe_secret() else {
        return Err(page(
            StatusCode::SERVICE_UNAVAILABLE,
            "This link is not available",
            "<p>Please try again later.</p>",
        ));
    };
    query
        .t
        .as_deref()
        .and_then(|token| verify(&secret, token))
        .ok_or_else(|| {
            page(
                StatusCode::BAD_REQUEST,
                "This link is not valid",
                "<p>Open the newest email from Allternit and use its link, or change your email settings in Allternit Settings.</p>",
            )
        })
}

async fn unsubscribe_page(Query(query): Query<TokenQuery>) -> Response {
    if let Err(page) = token_user(&query, activity::verify_unsubscribe_token) {
        return page;
    }
    // The token passed verification, so it holds only base64url and '.'.
    let token = query.t.as_deref().unwrap_or_default().trim();
    page(
        StatusCode::OK,
        "Stop tips emails?",
        &format!(
            "<p>You will stop getting emails with bots and guides for how you use Allternit, \
             and the monthly update if you get it. Account and billing emails still arrive.</p>\
             <form method=\"post\" action=\"/api/v1/email/unsubscribe?t={token}\"><button type=\"submit\">Unsubscribe</button></form>"
        ),
    )
}

async fn unsubscribe(State(state): State<Arc<ApiState>>, Query(query): Query<TokenQuery>) -> Response {
    let user_id = match token_user(&query, activity::verify_unsubscribe_token) {
        Ok(user_id) => user_id,
        Err(page) => return page,
    };
    match activity::unsubscribe_marketing(&state.db, &user_id).await {
        Ok(()) => page(
            StatusCode::OK,
            "You are unsubscribed",
            "<p>You will not get tips emails or the monthly update from Allternit. \
             You can turn tips back on in Settings.</p>",
        ),
        Err(error) => {
            tracing::error!("unsubscribe failed: {}", error);
            page(StatusCode::INTERNAL_SERVER_ERROR, "Something went wrong", "<p>Please try the link again.</p>")
        }
    }
}

async fn newsletter_page(Query(query): Query<TokenQuery>) -> Response {
    if let Err(page) = token_user(&query, activity::verify_newsletter_token) {
        return page;
    }
    // Verified, so the token holds only base64url and '.'. GET never subscribes.
    let token = query.t.as_deref().unwrap_or_default().trim();
    page(
        StatusCode::OK,
        "Get the monthly update?",
        &format!(
            "<p>One short email a month about what is new in Allternit. You can stop it from any issue.</p>\
             <form method=\"post\" action=\"/api/v1/email/newsletter?t={token}\"><button type=\"submit\">Send me the monthly update</button></form>"
        ),
    )
}

async fn newsletter_opt_in(State(state): State<Arc<ApiState>>, Query(query): Query<TokenQuery>) -> Response {
    let user_id = match token_user(&query, activity::verify_newsletter_token) {
        Ok(user_id) => user_id,
        Err(page) => return page,
    };
    match activity::opt_in_newsletter(&state.db, &user_id).await {
        Ok(()) => page(
            StatusCode::OK,
            "You are signed up",
            "<p>The monthly update from Allternit will come to this email address.</p>",
        ),
        Err(error) => {
            tracing::error!("newsletter opt-in failed: {}", error);
            page(StatusCode::INTERNAL_SERVER_ERROR, "Something went wrong", "<p>Please try the link again.</p>")
        }
    }
}

#[derive(Debug, Deserialize)]
struct ActivityQuery {
    #[serde(default)]
    user_id: Option<String>,
    #[serde(default)]
    limit: Option<i64>,
    #[serde(default)]
    before: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ActivityRow {
    user_id: String,
    event: String,
    surface: String,
    props: Value,
    at: DateTime<Utc>,
}

async fn admin_activity(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    Query(query): Query<ActivityQuery>,
) -> Result<Json<Value>, ApiError> {
    require_admin(&state, &headers).await?;
    let before = query
        .before
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .map(|s| DateTime::parse_from_rfc3339(s.trim()).map(|d| d.with_timezone(&Utc)))
        .transpose()
        .map_err(|_| ApiError::BadRequest("before must be an RFC 3339 time".to_string()))?;
    let user_id = query.user_id.filter(|id| !id.trim().is_empty());
    let limit = query.limit.unwrap_or(200).clamp(1, 1000);
    let rows: Vec<(String, String, String, String, DateTime<Utc>)> = sqlx::query_as(
        "SELECT user_id, event, surface, props::text, occurred_at FROM product_activity \
         WHERE ($1::text IS NULL OR user_id = $1) AND ($2::timestamptz IS NULL OR occurred_at < $2) \
         ORDER BY occurred_at DESC, id DESC LIMIT $3",
    )
    .bind(&user_id)
    .bind(before)
    .bind(limit)
    .fetch_all(&state.db)
    .await?;
    let events: Vec<ActivityRow> = rows
        .into_iter()
        .map(|(user_id, event, surface, props, at)| ActivityRow {
            user_id,
            event,
            surface,
            props: serde_json::from_str(&props).unwrap_or_else(|_| json!({})),
            at,
        })
        .collect();
    Ok(Json(json!({ "events": events })))
}

/// Segment ids and their admin labels (contract §8), in display order.
const SEGMENTS: &[(&str, &str)] = &[
    ("no_first_chat_48h", "No first chat after 48 hours"),
    ("heavy_coder", "Heavy coder (10+ code sessions in 7 days)"),
    ("sales_bot_no_inbox", "Sales bot, no inbox connected"),
    ("idle_computer_7d", "Paid computer idle 7 days"),
    ("weekly_recap", "Ran a bot this week"),
    ("power_free", "Free plan, active 5 of 7 days"),
];

async fn admin_segments(State(state): State<Arc<ApiState>>, headers: HeaderMap) -> Result<Json<Value>, ApiError> {
    require_admin(&state, &headers).await?;
    let counts: Vec<(String, i64)> = sqlx::query_as(
        "SELECT segment, COUNT(*)::bigint FROM user_activity_rollup, UNNEST(segments) AS segment GROUP BY segment",
    )
    .fetch_all(&state.db)
    .await?;
    let mut segments: Vec<Value> = SEGMENTS
        .iter()
        .map(|(id, label)| {
            let count = counts.iter().find(|(s, _)| s.as_str() == *id).map(|(_, c)| *c).unwrap_or(0);
            json!({ "id": id, "label": label, "count": count })
        })
        .collect();
    segments.extend(
        counts
            .iter()
            .filter(|(s, _)| !SEGMENTS.iter().any(|(id, _)| *id == s.as_str()))
            .map(|(s, c)| json!({ "id": s, "label": s, "count": c })),
    );
    let top: Vec<(String, i64)> = sqlx::query_as(
        "SELECT event, COUNT(*)::bigint AS n FROM product_activity \
         WHERE occurred_at >= now() - interval '7 days' GROUP BY event ORDER BY n DESC, event LIMIT 10",
    )
    .fetch_all(&state.db)
    .await?;
    let top: Vec<EventCount> = top.into_iter().map(|(event, count)| EventCount { event, count }).collect();
    let (d1, d7, d30): (i64, i64, i64) = sqlx::query_as(
        "SELECT \
           COUNT(DISTINCT user_id) FILTER (WHERE occurred_at >= now() - interval '1 day')::bigint, \
           COUNT(DISTINCT user_id) FILTER (WHERE occurred_at >= now() - interval '7 days')::bigint, \
           COUNT(DISTINCT user_id)::bigint \
         FROM product_activity WHERE occurred_at >= now() - interval '30 days'",
    )
    .fetch_one(&state.db)
    .await?;
    Ok(Json(json!({
        "segments": segments,
        "topEvents7d": top,
        "activeUsers": { "d1": d1, "d7": d7, "d30": d30 },
    })))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::routes::test_support::{authed_request, test_state, MockGateway, DEV_USER};
    use http_body_util::BodyExt;
    use tower::ServiceExt;

    async fn setup() -> Arc<ApiState> {
        let state = test_state(Arc::new(MockGateway::new(None, vec![]))).await;
        // 176 widens customer_emails' kind check; a minimal table stands in for 021.
        sqlx::raw_sql(
            "CREATE TABLE IF NOT EXISTS customer_emails (id bigserial PRIMARY KEY, user_id text NOT NULL, \
             kind text NOT NULL, ref text NOT NULL DEFAULT '', status text NOT NULL)",
        )
        .execute(&state.db)
        .await
        .unwrap();
        let sql = include_str!("../../migrations_pg/176_product_activity.sql").replace("public.", "");
        sqlx::raw_sql(&sql).execute(&state.db).await.expect("migration 176");
        sqlx::raw_sql(&sql).execute(&state.db).await.expect("migration 176 twice");
        state
    }

    fn dev_token_on() -> std::sync::MutexGuard<'static, ()> {
        use crate::auth::dev_token::{ALLOW_DEV_TOKEN_ENV, DEV_TOKEN_ENV_LOCK};
        let g = DEV_TOKEN_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        std::env::set_var(ALLOW_DEV_TOKEN_ENV, "true");
        g
    }

    async fn call(state: &Arc<ApiState>, method: &str, path: &str, body: Value) -> (StatusCode, Value) {
        let body = if body.is_null() { String::new() } else { body.to_string() };
        let res = routes().with_state(state.clone()).oneshot(authed_request(method, path, &body)).await.unwrap();
        let status = res.status();
        let bytes = res.into_body().collect().await.unwrap().to_bytes();
        (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
    }

    async fn stored(state: &Arc<ApiState>) -> Vec<(String, String)> {
        sqlx::query_as("SELECT event, props::text FROM product_activity WHERE user_id = $1 ORDER BY id")
            .bind(DEV_USER)
            .fetch_all(&state.db)
            .await
            .unwrap()
    }

    #[tokio::test]
    #[serial_test::serial]
    async fn activity_drops_unknown_events_and_keys_and_stores_the_rest() {
        let _g = dev_token_on();
        let state = setup().await;
        let (status, _) = call(
            &state,
            "POST",
            "/api/v1/activity",
            json!({
                "surface": "desktop",
                "app_version": "1.0.7",
                "events": [
                    { "event": "chat.sent", "at": "2026-12-04T17:01:02Z",
                      "props": { "model_id": "claude-sonnet-5-5", "count": 1, "prompt": "my secret plan" } },
                    { "event": "keystrokes.logged", "props": { "count": 9 } },
                    { "event": "connector.connected", "props": { "connector_id": "gmail", "email": "a@b.com" } }
                ]
            }),
        )
        .await;
        assert_eq!(status, StatusCode::NO_CONTENT);
        let rows: Vec<(String, Value)> = stored(&state)
            .await
            .into_iter()
            .map(|(event, props)| (event, serde_json::from_str(&props).unwrap()))
            .collect();
        assert_eq!(
            rows,
            vec![
                ("chat.sent".to_string(), json!({ "model_id": "claude-sonnet-5-5", "count": 1 })),
                ("connector.connected".to_string(), json!({ "connector_id": "gmail" })),
            ]
        );
        let (last_surface,): (Option<String>,) =
            sqlx::query_as("SELECT last_surface FROM user_activity_rollup WHERE user_id = $1")
                .bind(DEV_USER)
                .fetch_one(&state.db)
                .await
                .unwrap();
        assert_eq!(last_surface.as_deref(), Some("desktop"));

        // A body that is not the contract shape is a 400, not a silent 204.
        let (status, _) = call(&state, "POST", "/api/v1/activity", json!({ "surface": "toaster", "events": [] })).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
    }

    #[tokio::test]
    #[serial_test::serial]
    async fn opted_out_user_gets_204_and_nothing_is_stored() {
        let _g = dev_token_on();
        let state = setup().await;
        let (status, body) = call(&state, "PUT", "/api/v1/me/usage-prefs", json!({ "share_usage": false })).await;
        assert_eq!((status, body), (StatusCode::OK, json!({ "share_usage": false, "tips_email": true })));

        let (status, _) = call(
            &state,
            "POST",
            "/api/v1/activity",
            json!({ "surface": "ios", "events": [{ "event": "app.opened" }, { "event": "chat.sent" }] }),
        )
        .await;
        assert_eq!(status, StatusCode::NO_CONTENT);
        assert!(stored(&state).await.is_empty());
    }

    #[tokio::test]
    #[serial_test::serial]
    async fn admin_activity_is_403_for_a_non_admin() {
        let _g = dev_token_on();
        let state = setup().await;
        std::env::remove_var("ALLTERNIT_ADMIN_USER_IDS");
        let (status, _) = call(&state, "GET", "/api/v1/admin/activity", Value::Null).await;
        assert_eq!(status, StatusCode::FORBIDDEN);
        let (status, _) = call(&state, "GET", "/api/v1/admin/segments", Value::Null).await;
        assert_eq!(status, StatusCode::FORBIDDEN);

        std::env::set_var("ALLTERNIT_ADMIN_USER_IDS", DEV_USER);
        call(&state, "POST", "/api/v1/activity", json!({ "surface": "web", "events": [{ "event": "app.opened" }] })).await;
        let (status, body) = call(&state, "GET", &format!("/api/v1/admin/activity?user_id={DEV_USER}"), Value::Null).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["events"][0]["event"], "app.opened");
        assert_eq!(body["events"][0]["surface"], "web");
        std::env::remove_var("ALLTERNIT_ADMIN_USER_IDS");
    }

    #[tokio::test]
    #[serial_test::serial]
    async fn unsubscribe_post_turns_tips_off_only_for_a_valid_token() {
        let state = setup().await;
        std::env::set_var(activity::UNSUBSCRIBE_SECRET_ENV, "test-unsub-secret");
        let token = activity::unsubscribe_token("test-unsub-secret", "user_unsub");
        let post = |t: String| {
            axum::http::Request::builder()
                .method("POST")
                .uri(format!("/api/v1/email/unsubscribe?t={t}"))
                .header("content-type", "application/x-www-form-urlencoded")
                .body(axum::body::Body::from("List-Unsubscribe=One-Click"))
                .unwrap()
        };

        let forged = activity::unsubscribe_token("wrong-secret", "user_unsub");
        let res = routes().with_state(state.clone()).oneshot(post(forged)).await.unwrap();
        assert_eq!(res.status(), StatusCode::BAD_REQUEST);
        assert!(activity::get_prefs(&state.db, "user_unsub").await.unwrap().tips_email);

        activity::opt_in_newsletter(&state.db, "user_unsub").await.unwrap();
        let res = routes().with_state(state.clone()).oneshot(post(token)).await.unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        assert_eq!(
            activity::get_prefs(&state.db, "user_unsub").await.unwrap(),
            UsagePrefs { share_usage: true, tips_email: false }
        );
        assert!(!activity::newsletter_on(&state.db, "user_unsub").await.unwrap(), "unsubscribe stops the newsletter too");
        std::env::remove_var(activity::UNSUBSCRIBE_SECRET_ENV);
    }

    #[tokio::test]
    #[serial_test::serial]
    async fn newsletter_get_never_subscribes_and_post_does() {
        let state = setup().await;
        std::env::set_var(activity::UNSUBSCRIBE_SECRET_ENV, "test-news-secret");
        let send = |method: &str, t: String| {
            axum::http::Request::builder()
                .method(method)
                .uri(format!("/api/v1/email/newsletter?t={t}"))
                .body(axum::body::Body::empty())
                .unwrap()
        };
        let token = activity::newsletter_token("test-news-secret", "user_news");

        // A mail scanner opening the link: the confirm page, still not subscribed.
        let res = routes().with_state(state.clone()).oneshot(send("GET", token.clone())).await.unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let html = String::from_utf8(res.into_body().collect().await.unwrap().to_bytes().to_vec()).unwrap();
        assert!(html.contains("Send me the monthly update"));
        assert!(!activity::newsletter_on(&state.db, "user_news").await.unwrap());

        // An unsubscribe token is not a newsletter token.
        let wrong_kind = activity::unsubscribe_token("test-news-secret", "user_news");
        let res = routes().with_state(state.clone()).oneshot(send("POST", wrong_kind)).await.unwrap();
        assert_eq!(res.status(), StatusCode::BAD_REQUEST);
        assert!(!activity::newsletter_on(&state.db, "user_news").await.unwrap());

        let res = routes().with_state(state.clone()).oneshot(send("POST", token)).await.unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        assert!(activity::newsletter_on(&state.db, "user_news").await.unwrap());
        std::env::remove_var(activity::UNSUBSCRIBE_SECRET_ENV);
    }
}
