//! Admin emails, broadcasts, newsletter issues, surveys and the segment run
//! (contract §6, §7, §8, §10). All admin only (`ALLTERNIT_ADMIN_USER_IDS`).
//!
//! - `GET  /api/v1/admin/emails?status=&kind=&limit=` → `{ emails: [...] }`
//! - `GET  /api/v1/admin/emails/:id/preview` → `{ subject, html, text }`
//! - `POST /api/v1/admin/emails/:id/approve` → sends now → `{ id, status, error? }`
//! - `POST /api/v1/admin/emails/approve-batch` `{ kind, ids }` → 202
//!   `{ accepted, ids }`; sends in the background at 1/s
//! - `POST /api/v1/admin/emails/broadcast` `{ kind, ref, audience }` →
//!   `{ queued, skipped, alreadyQueued, total }`
//! - `GET/POST /api/v1/admin/newsletter/issues`, `PUT /…/issues/:id`
//!   (edit; `{ status: "approved" }` approves), `GET /…/issues/:id/preview`,
//!   `POST /…/issues/:id/send`
//! - `GET/POST /api/v1/admin/surveys`, `GET /api/v1/admin/surveys/:id/responses`
//! - `POST /api/v1/admin/segments/run` → the job's summary
//!
//! Sends (approve, approve-batch, newsletter send) need
//! `ALLTERNIT_CUSTOMER_EMAILS=1` AND `ALLTERNIT_GIFT_EMAILS=1` and
//! `ALLTERNIT_EMAIL_UNSUBSCRIBE_SECRET`; otherwise 409 with the reason.

use axum::{
    extract::{Path, Query, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post, put},
    Json, Router,
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::Arc;

use crate::services::activity_segments;
use crate::services::customer_emails::Recipient;
use crate::services::product_emails::{self as emails, Audience, EmailRow};
use crate::{error::ApiError, ApiState};

pub fn routes() -> Router<Arc<ApiState>> {
    Router::new()
        .route("/api/v1/admin/emails", get(list_emails))
        .route("/api/v1/admin/emails/approve-batch", post(approve_batch))
        .route("/api/v1/admin/emails/broadcast", post(broadcast))
        .route("/api/v1/admin/emails/:id/preview", get(preview))
        .route("/api/v1/admin/emails/:id/approve", post(approve))
        .route("/api/v1/admin/newsletter/issues", get(list_issues).post(create_issue))
        .route("/api/v1/admin/newsletter/issues/:id", put(update_issue))
        .route("/api/v1/admin/newsletter/issues/:id/preview", get(preview_issue))
        .route("/api/v1/admin/newsletter/issues/:id/send", post(send_issue))
        .route("/api/v1/admin/surveys", get(list_surveys).post(save_survey))
        .route("/api/v1/admin/surveys/:id/responses", get(survey_responses))
        .route("/api/v1/admin/segments/run", post(run_segments))
}

async fn require_admin(state: &ApiState, headers: &HeaderMap) -> Result<String, ApiError> {
    let user = crate::auth::resolve_user_scoped(&state.db, headers, "account").await?;
    if !crate::auth::is_admin_user(&user.id) {
        return Err(ApiError::Forbidden("Admins only".to_string()));
    }
    Ok(user.id)
}

fn parse_id(raw: &str) -> Result<i64, ApiError> {
    raw.trim().parse().map_err(|_| ApiError::BadRequest(format!("not an id: {raw}")))
}

/// Ids arrive as strings (the list returns them as strings) or numbers.
fn id_of(value: &Value) -> Option<i64> {
    value.as_i64().or_else(|| value.as_str()?.trim().parse().ok())
}

fn blocked() -> Result<(), ApiError> {
    match emails::send_blocker() {
        Some(reason) => Err(ApiError::Conflict(reason)),
        None => Ok(()),
    }
}

// ---------------------------------------------------------------- emails

#[derive(Debug, Deserialize)]
struct ListQuery {
    status: Option<String>,
    kind: Option<String>,
    limit: Option<i64>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct EmailItem {
    id: String,
    user_id: String,
    email: Option<String>,
    kind: String,
    #[serde(rename = "ref")]
    reference: String,
    status: String,
    created_at: DateTime<Utc>,
    subject: Option<String>,
}

fn filter(value: &Option<String>) -> Option<String> {
    value.as_deref().map(str::trim).filter(|s| !s.is_empty() && *s != "all").map(str::to_string)
}

async fn list_emails(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    Query(query): Query<ListQuery>,
) -> Result<Json<Value>, ApiError> {
    require_admin(&state, &headers).await?;
    let limit = query.limit.unwrap_or(200).clamp(1, 1000);
    let rows: Vec<EmailRow> = sqlx::query_as(
        "SELECT id, user_id, kind, ref, email, status, created_at FROM customer_emails \
         WHERE ($1::text IS NULL OR status = $1) AND ($2::text IS NULL OR kind = $2) \
         ORDER BY created_at DESC, id DESC LIMIT $3",
    )
    .bind(filter(&query.status))
    .bind(filter(&query.kind))
    .bind(limit)
    .fetch_all(&state.db)
    .await?;
    let issues: HashMap<String, String> = sqlx::query_as::<_, (String, String)>("SELECT ref, subject FROM newsletter_issues")
        .fetch_all(&state.db)
        .await
        .unwrap_or_default()
        .into_iter()
        .collect();
    let items: Vec<EmailItem> = rows
        .into_iter()
        .map(|row| EmailItem {
            subject: emails::subject_for(&row.kind, issues.get(&row.reference).map(String::as_str)),
            id: row.id.to_string(),
            user_id: row.user_id,
            email: row.email,
            kind: row.kind,
            reference: row.reference,
            status: row.status,
            created_at: row.created_at,
        })
        .collect();
    Ok(Json(json!({ "emails": items })))
}

async fn row_or_404(state: &ApiState, raw: &str) -> Result<EmailRow, ApiError> {
    emails::load_row(&state.db, parse_id(raw)?)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("email {raw}")))
}

async fn preview(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    require_admin(&state, &headers).await?;
    let row = row_or_404(&state, &id).await?;
    let recipient = emails::recipient_for(&row)
        .await
        .unwrap_or(Recipient { email: row.email.clone().unwrap_or_default(), first_name: None });
    let secret = crate::services::product_activity::unsubscribe_secret();
    let built = emails::build(&state.db, &row, &recipient, secret.as_deref())
        .await
        .map_err(ApiError::BadRequest)?;
    Ok(Json(json!({ "subject": built.email.subject, "html": built.email.html, "text": built.email.body })))
}

async fn approve(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Json<emails::Outcome>, ApiError> {
    require_admin(&state, &headers).await?;
    blocked()?;
    let row = row_or_404(&state, &id).await?;
    let outcome = emails::send_row(&state.db, &row).await?;
    if outcome.status != "failed" && outcome.error.is_some() {
        // Not sendable (already sent / skipped / other kind): say why.
        return Err(ApiError::Conflict(outcome.error.unwrap_or_default()));
    }
    Ok(Json(outcome))
}

#[derive(Debug, Deserialize)]
struct BatchBody {
    kind: String,
    #[serde(default)]
    ids: Vec<Value>,
}

async fn approve_batch(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    Json(body): Json<BatchBody>,
) -> Result<Response, ApiError> {
    require_admin(&state, &headers).await?;
    blocked()?;
    let wanted: Vec<i64> = body.ids.iter().filter_map(id_of).collect();
    if wanted.is_empty() {
        return Err(ApiError::BadRequest("ids is empty".to_string()));
    }
    let ids: Vec<(i64,)> = sqlx::query_as(
        "SELECT id FROM customer_emails WHERE kind = $1 AND id = ANY($2) AND status IN ('queued', 'failed') ORDER BY id",
    )
    .bind(&body.kind)
    .bind(&wanted)
    .fetch_all(&state.db)
    .await?;
    let ids: Vec<i64> = ids.into_iter().map(|(id,)| id).collect();
    emails::spawn_batch(state.db.clone(), ids.clone());
    let ids: Vec<String> = ids.iter().map(i64::to_string).collect();
    Ok((StatusCode::ACCEPTED, Json(json!({ "accepted": ids.len(), "ids": ids }))).into_response())
}

// ---------------------------------------------------------------- broadcast

/// The people in an audience: every Clerk sign-up, the paying ones, or the
/// newsletter subscribers (contract §10).
async fn audience(state: &ApiState, name: &str) -> Result<Vec<Audience>, ApiError> {
    let users = crate::routes::admin_customers::clerk_users().await?;
    let mut people: Vec<Audience> = users
        .iter()
        .filter_map(|user| {
            Some(Audience {
                user_id: user["id"].as_str()?.to_string(),
                email: crate::services::customer_emails::recipient_from_clerk_user(user).map(|r| r.email),
            })
        })
        .collect();
    let keep: Option<Vec<(String,)>> = match name {
        "all_signups" => None,
        "paying" => Some(
            sqlx::query_as(&format!(
                "SELECT DISTINCT user_id FROM billing_subscriptions WHERE status IN ('active', 'trialing', 'past_due') AND {}",
                crate::routes::admin_customers::PLAN_ROWS
            ))
            .fetch_all(&state.db)
            .await?,
        ),
        "newsletter" => Some(
            sqlx::query_as("SELECT user_id FROM user_usage_prefs WHERE newsletter")
                .fetch_all(&state.db)
                .await?,
        ),
        other => return Err(ApiError::BadRequest(format!("unknown audience {other}"))),
    };
    if let Some(keep) = keep {
        let keep: std::collections::HashSet<String> = keep.into_iter().map(|(u,)| u).collect();
        people.retain(|p| keep.contains(&p.user_id));
    }
    Ok(people)
}

#[derive(Debug, Deserialize)]
struct BroadcastBody {
    kind: String,
    #[serde(rename = "ref")]
    reference: String,
    #[serde(default = "default_audience")]
    audience: String,
}

fn default_audience() -> String {
    "all_signups".to_string()
}

fn valid_ref(reference: &str) -> bool {
    let b = reference.as_bytes();
    b.len() == 7 && b[4] == b'-' && b.iter().enumerate().all(|(i, c)| i == 4 || c.is_ascii_digit())
}

async fn broadcast(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    Json(body): Json<BroadcastBody>,
) -> Result<Json<emails::BroadcastResult>, ApiError> {
    require_admin(&state, &headers).await?;
    // Newsletter issues go out through their own send (it checks approval).
    if body.kind != "thanks_survey" {
        return Err(ApiError::BadRequest(format!("{} is not a broadcast kind (thanks_survey)", body.kind)));
    }
    if !valid_ref(&body.reference) {
        return Err(ApiError::BadRequest("ref must be YYYY-MM".to_string()));
    }
    let people = audience(&state, &body.audience).await?;
    Ok(Json(emails::queue_broadcast(&state.db, &body.kind, &body.reference, &people).await?))
}

// ---------------------------------------------------------------- newsletter

#[derive(Debug, Serialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
struct Issue {
    #[serde(serialize_with = "id_string")]
    id: i64,
    #[sqlx(rename = "ref")]
    #[serde(rename = "ref")]
    reference: String,
    subject: String,
    body_md: String,
    status: String,
    created_at: DateTime<Utc>,
    sent_at: Option<DateTime<Utc>>,
}

fn id_string<S: serde::Serializer>(id: &i64, s: S) -> Result<S::Ok, S::Error> {
    s.serialize_str(&id.to_string())
}

const ISSUE_COLUMNS: &str = "id, ref, subject, body_md, status, created_at, sent_at";

async fn list_issues(State(state): State<Arc<ApiState>>, headers: HeaderMap) -> Result<Json<Value>, ApiError> {
    require_admin(&state, &headers).await?;
    let issues: Vec<Issue> = sqlx::query_as(&format!("SELECT {ISSUE_COLUMNS} FROM newsletter_issues ORDER BY ref DESC"))
        .fetch_all(&state.db)
        .await?;
    Ok(Json(json!({ "issues": issues })))
}

#[derive(Debug, Deserialize)]
struct IssueBody {
    #[serde(rename = "ref")]
    reference: Option<String>,
    subject: Option<String>,
    #[serde(alias = "bodyMd")]
    body_md: Option<String>,
    status: Option<String>,
}

fn unique_ref(error: sqlx::Error) -> ApiError {
    match &error {
        sqlx::Error::Database(db) if db.is_unique_violation() => {
            ApiError::Conflict("An issue with that month already exists.".to_string())
        }
        _ => error.into(),
    }
}

async fn create_issue(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    Json(body): Json<IssueBody>,
) -> Result<Json<Issue>, ApiError> {
    require_admin(&state, &headers).await?;
    let reference = body.reference.as_deref().map(str::trim).unwrap_or_default().to_string();
    let subject = body.subject.as_deref().map(str::trim).unwrap_or_default().to_string();
    if !valid_ref(&reference) || subject.is_empty() {
        return Err(ApiError::BadRequest("ref (YYYY-MM) and subject are required".to_string()));
    }
    let issue: Issue = sqlx::query_as(&format!(
        "INSERT INTO newsletter_issues (ref, subject, body_md, status) VALUES ($1, $2, $3, 'draft') RETURNING {ISSUE_COLUMNS}"
    ))
    .bind(&reference)
    .bind(&subject)
    .bind(body.body_md.unwrap_or_default())
    .fetch_one(&state.db)
    .await
    .map_err(unique_ref)?;
    Ok(Json(issue))
}

async fn issue_or_404(state: &ApiState, raw: &str) -> Result<Issue, ApiError> {
    sqlx::query_as(&format!("SELECT {ISSUE_COLUMNS} FROM newsletter_issues WHERE id = $1"))
        .bind(parse_id(raw)?)
        .fetch_optional(&state.db)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("newsletter issue {raw}")))
}

/// Edit and/or change status. A content edit without a status puts an
/// approved issue back to draft, so what goes out is what was approved.
async fn update_issue(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(body): Json<IssueBody>,
) -> Result<Json<Issue>, ApiError> {
    require_admin(&state, &headers).await?;
    let current = issue_or_404(&state, &id).await?;
    if current.status == "sent" {
        return Err(ApiError::Conflict("This issue was already sent.".to_string()));
    }
    let reference = body.reference.as_deref().map(str::trim).map(str::to_string).unwrap_or(current.reference.clone());
    let subject = body.subject.as_deref().map(str::trim).map(str::to_string).unwrap_or(current.subject.clone());
    let body_md = body.body_md.clone().unwrap_or(current.body_md.clone());
    if !valid_ref(&reference) || subject.is_empty() {
        return Err(ApiError::BadRequest("ref (YYYY-MM) and subject are required".to_string()));
    }
    let edited = reference != current.reference || subject != current.subject || body_md != current.body_md;
    let status = match body.status.as_deref() {
        Some(s @ ("draft" | "approved")) => s.to_string(),
        Some(other) => return Err(ApiError::BadRequest(format!("status {other}: use draft or approved (send sends)"))),
        None if edited => "draft".to_string(),
        None => current.status.clone(),
    };
    let issue: Issue = sqlx::query_as(&format!(
        "UPDATE newsletter_issues SET ref = $2, subject = $3, body_md = $4, status = $5 WHERE id = $1 RETURNING {ISSUE_COLUMNS}"
    ))
    .bind(current.id)
    .bind(&reference)
    .bind(&subject)
    .bind(&body_md)
    .bind(&status)
    .fetch_one(&state.db)
    .await
    .map_err(unique_ref)?;
    Ok(Json(issue))
}

async fn preview_issue(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let admin = require_admin(&state, &headers).await?;
    let issue = issue_or_404(&state, &id).await?;
    let recipient = Recipient { email: String::new(), first_name: None };
    let secret = crate::services::product_activity::unsubscribe_secret().unwrap_or_else(|| "preview-only-secret-not-set".to_string());
    let email = crate::services::customer_emails::newsletter_email(
        &recipient,
        &issue.subject,
        &issue.body_md,
        &emails::unsubscribe_url(&secret, &admin),
    );
    Ok(Json(json!({ "subject": email.subject, "html": email.html, "text": email.body })))
}

/// Queue the approved issue for every newsletter subscriber and send it at
/// 1/s; the issue becomes `sent`.
async fn send_issue(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    require_admin(&state, &headers).await?;
    blocked()?;
    let issue = issue_or_404(&state, &id).await?;
    if issue.status != "approved" {
        return Err(ApiError::Conflict(format!("Approve the issue first (it is {}).", issue.status)));
    }
    let people = audience(&state, "newsletter").await?;
    let result = emails::queue_broadcast(&state.db, "newsletter", &issue.reference, &people).await?;
    sqlx::query("UPDATE newsletter_issues SET status = 'sent', sent_at = now() WHERE id = $1")
        .bind(issue.id)
        .execute(&state.db)
        .await?;
    emails::spawn_batch(state.db.clone(), result.queued_ids.clone());
    Ok(Json(json!({
        "queued": result.queued,
        "skipped": result.skipped,
        "alreadyQueued": result.already_queued,
        "total": result.total,
        "sending": result.queued_ids.len(),
    })))
}

// ---------------------------------------------------------------- surveys

pub const QUESTION_TYPES: &[&str] = &["multi", "scale_1_5", "scale", "text", "yes_no"];

#[derive(Debug, Deserialize)]
struct SurveyBody {
    id: String,
    title: String,
    #[serde(default)]
    questions: Vec<Value>,
    status: Option<String>,
}

fn valid_slug(id: &str) -> bool {
    !id.is_empty() && id.len() <= 64 && id.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_')
}

/// Each question: `{ id, text, type, options?, optional? }`.
fn check_questions(questions: &[Value]) -> Result<(), String> {
    let mut seen = std::collections::HashSet::new();
    for q in questions {
        let id = q["id"].as_str().unwrap_or_default();
        if !valid_slug(id) || !seen.insert(id.to_string()) {
            return Err(format!("question id {id:?} must be a unique lowercase slug"));
        }
        if q["text"].as_str().map(str::trim).unwrap_or_default().is_empty() {
            return Err(format!("question {id} needs text"));
        }
        let kind = q["type"].as_str().unwrap_or_default();
        if !QUESTION_TYPES.contains(&kind) {
            return Err(format!("question {id}: type {kind:?} (multi, scale_1_5, text, yes_no)"));
        }
        if kind == "multi" && q["options"].as_array().is_none_or(|o| o.is_empty() || o.iter().any(|v| !v.is_string())) {
            return Err(format!("question {id}: multi needs options"));
        }
    }
    Ok(())
}

async fn list_surveys(State(state): State<Arc<ApiState>>, headers: HeaderMap) -> Result<Json<Value>, ApiError> {
    require_admin(&state, &headers).await?;
    let rows: Vec<(String, String, Value, String, DateTime<Utc>, i64)> = sqlx::query_as(
        "SELECT s.id, s.title, s.questions, s.status, s.created_at, \
           (SELECT COUNT(*) FROM survey_responses r WHERE r.survey_id = s.id)::bigint \
         FROM surveys s ORDER BY s.created_at DESC",
    )
    .fetch_all(&state.db)
    .await?;
    let surveys: Vec<Value> = rows
        .into_iter()
        .map(|(id, title, questions, status, created_at, responses)| {
            json!({ "id": id, "title": title, "questions": questions, "status": status,
                    "createdAt": created_at, "responseCount": responses })
        })
        .collect();
    Ok(Json(json!({ "surveys": surveys })))
}

async fn save_survey(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    Json(body): Json<SurveyBody>,
) -> Result<Json<Value>, ApiError> {
    require_admin(&state, &headers).await?;
    if !valid_slug(&body.id) || body.title.trim().is_empty() {
        return Err(ApiError::BadRequest("id (lowercase slug) and title are required".to_string()));
    }
    check_questions(&body.questions).map_err(ApiError::BadRequest)?;
    let status = body.status.as_deref().unwrap_or("draft");
    if !matches!(status, "draft" | "open" | "closed") {
        return Err(ApiError::BadRequest(format!("status {status}: draft, open or closed")));
    }
    let (id, title, questions, status, created_at): (String, String, Value, String, DateTime<Utc>) = sqlx::query_as(
        "INSERT INTO surveys (id, title, questions, status) VALUES ($1, $2, $3, $4) \
         ON CONFLICT (id) DO UPDATE SET title = EXCLUDED.title, questions = EXCLUDED.questions, status = EXCLUDED.status \
         RETURNING id, title, questions, status, created_at",
    )
    .bind(&body.id)
    .bind(body.title.trim())
    .bind(Value::Array(body.questions))
    .bind(status)
    .fetch_one(&state.db)
    .await?;
    Ok(Json(json!({ "id": id, "title": title, "questions": questions, "status": status, "createdAt": created_at })))
}

async fn survey_responses(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    require_admin(&state, &headers).await?;
    let rows: Vec<(String, Option<String>, Value, DateTime<Utc>)> = sqlx::query_as(
        "SELECT r.user_id, \
           (SELECT c.email FROM customer_emails c WHERE c.user_id = r.user_id AND c.email IS NOT NULL \
              ORDER BY c.created_at DESC LIMIT 1), \
           r.answers, r.created_at \
         FROM survey_responses r WHERE r.survey_id = $1 ORDER BY r.created_at DESC",
    )
    .bind(&id)
    .fetch_all(&state.db)
    .await?;
    let responses: Vec<Value> = rows
        .into_iter()
        .map(|(user_id, email, answers, created_at)| {
            json!({ "userId": user_id, "email": email, "answers": answers, "createdAt": created_at })
        })
        .collect();
    Ok(Json(json!({ "responses": responses })))
}

// ---------------------------------------------------------------- segments

async fn run_segments(State(state): State<Arc<ApiState>>, headers: HeaderMap) -> Result<Json<activity_segments::RunSummary>, ApiError> {
    require_admin(&state, &headers).await?;
    Ok(Json(activity_segments::run_now(&state.db).await?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::routes::test_support::{authed_request, test_state, MockGateway, DEV_USER};
    use http_body_util::BodyExt;
    use tower::ServiceExt;

    async fn setup() -> Arc<ApiState> {
        let state = test_state(Arc::new(MockGateway::new(None, vec![]))).await;
        sqlx::raw_sql(
            "CREATE TABLE IF NOT EXISTS customer_emails (id bigserial PRIMARY KEY, user_id text NOT NULL, \
               kind text NOT NULL, ref text NOT NULL DEFAULT '', email text, status text NOT NULL, error text, \
               created_at timestamptz NOT NULL DEFAULT now(), UNIQUE (user_id, kind, ref))",
        )
        .execute(&state.db)
        .await
        .unwrap();
        for sql in [
            include_str!("../../migrations_pg/176_product_activity.sql"),
            include_str!("../../migrations_pg/177_thanks_survey_seed.sql"),
        ] {
            sqlx::raw_sql(&sql.replace("public.", "")).execute(&state.db).await.expect("migration");
        }
        state
    }

    fn admin_on() -> std::sync::MutexGuard<'static, ()> {
        use crate::auth::dev_token::{ALLOW_DEV_TOKEN_ENV, DEV_TOKEN_ENV_LOCK};
        let g = DEV_TOKEN_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        std::env::set_var(ALLOW_DEV_TOKEN_ENV, "true");
        std::env::set_var("ALLTERNIT_ADMIN_USER_IDS", DEV_USER);
        g
    }

    async fn call(state: &Arc<ApiState>, method: &str, path: &str, body: Value) -> (StatusCode, Value) {
        let body = if body.is_null() { String::new() } else { body.to_string() };
        let res = routes().with_state(state.clone()).oneshot(authed_request(method, path, &body)).await.unwrap();
        let status = res.status();
        let bytes = res.into_body().collect().await.unwrap().to_bytes();
        (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
    }

    #[tokio::test]
    #[serial_test::serial]
    async fn approve_with_the_gates_off_is_409_with_the_reason_and_sends_nothing() {
        let _g = admin_on();
        std::env::remove_var("ALLTERNIT_CUSTOMER_EMAILS");
        std::env::remove_var("ALLTERNIT_GIFT_EMAILS");
        let state = setup().await;
        crate::services::activity_segments::queue_email(&state.db, "u1", "gift_first_bot", "2026-12-04", Some("u1@example.com"), 0)
            .await
            .unwrap();
        let (status, list) = call(&state, "GET", "/api/v1/admin/emails?status=queued", Value::Null).await;
        assert_eq!(status, StatusCode::OK, "{list}");
        assert_eq!(list["emails"][0]["subject"], "Your first bot is ready");
        let id = list["emails"][0]["id"].as_str().unwrap().to_string();

        let (status, body) = call(&state, "POST", &format!("/api/v1/admin/emails/{id}/approve"), json!({})).await;
        assert_eq!(status, StatusCode::CONFLICT);
        assert!(body.to_string().contains("ALLTERNIT_GIFT_EMAILS=1"), "{body}");
        let (status, _) =
            call(&state, "POST", "/api/v1/admin/emails/approve-batch", json!({ "kind": "gift_first_bot", "ids": [id] })).await;
        assert_eq!(status, StatusCode::CONFLICT);
        let (row_status,): (String,) = sqlx::query_as("SELECT status FROM customer_emails").fetch_one(&state.db).await.unwrap();
        assert_eq!(row_status, "queued");

        // The preview still renders for review, with the unsubscribe footer.
        let (status, preview) = call(&state, "GET", &format!("/api/v1/admin/emails/{id}/preview"), Value::Null).await;
        assert_eq!(status, StatusCode::OK);
        assert!(preview["html"].as_str().unwrap().contains("allternit_template=inbox-triage"));
        assert!(preview["text"].as_str().unwrap().contains("/api/v1/email/unsubscribe?t="));
        std::env::remove_var("ALLTERNIT_ADMIN_USER_IDS");
    }

    #[tokio::test]
    #[serial_test::serial]
    async fn newsletter_issue_edit_approve_and_survey_seed() {
        let _g = admin_on();
        let state = setup().await;
        let (status, issue) = call(
            &state,
            "POST",
            "/api/v1/admin/newsletter/issues",
            json!({ "ref": "2027-01", "subject": "January", "body_md": "Hello **all**" }),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{issue}");
        assert_eq!(issue["bodyMd"], "Hello **all**");
        let id = issue["id"].as_str().unwrap().to_string();
        let (_, approved) =
            call(&state, "PUT", &format!("/api/v1/admin/newsletter/issues/{id}"), json!({ "status": "approved" })).await;
        assert_eq!(approved["status"], "approved");
        // Editing the text after approval needs a new approval.
        let (_, edited) =
            call(&state, "PUT", &format!("/api/v1/admin/newsletter/issues/{id}"), json!({ "body_md": "Hello again" })).await;
        assert_eq!(edited["status"], "draft");
        let (status, _) = call(&state, "POST", "/api/v1/admin/newsletter/issues", json!({ "ref": "2027-01", "subject": "Dup" })).await;
        assert_eq!(status, StatusCode::CONFLICT);

        // Migration 177 seeds the thank-you survey as a draft with 5 questions.
        let (_, surveys) = call(&state, "GET", "/api/v1/admin/surveys", Value::Null).await;
        let thanks = surveys["surveys"].as_array().unwrap().iter().find(|s| s["id"] == "thanks-2026-12").unwrap().clone();
        assert_eq!(thanks["status"], "draft");
        assert_eq!(thanks["questions"].as_array().unwrap().len(), 5);
        assert_eq!(thanks["responseCount"], 0);

        let (status, _) = call(
            &state,
            "POST",
            "/api/v1/admin/surveys",
            json!({ "id": "bad", "title": "Bad", "questions": [{ "id": "q", "text": "Pick", "type": "multi" }] }),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "multi without options is refused");
        std::env::remove_var("ALLTERNIT_ADMIN_USER_IDS");
    }
}
