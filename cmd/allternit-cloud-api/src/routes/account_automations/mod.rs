//! Automation tasks on the account (migration 209;
//! docs/contracts/CONTRACT-automation-tasks.md sections 3, 6.5 and 10.2).
//!
//! The account copy of every task and workflow, the run summaries and
//! approvals a person's computer reports, and the signed yes that waits up to
//! 24 hours for a computer that is off. Nothing runs here: a start is
//! relayed to the task's computer ([`relay`]).
//!
//! Three callers, never mixed:
//! - **person**: a Clerk session and no machine header. API keys, playground
//!   keys, agent, run, MCP and device credentials are 403 `forbidden_caller`.
//! - **device**: a paired runtime's signed request (`x-allternit-runtime-*`,
//!   the scheme of `runtime_events`). Its owner and runtime id come from the
//!   `runtime_devices` row that verified the signature, never from the body.
//! - person **or** device, where the contract says so ([`caller`]).

mod approvals;
mod consents;
mod definitions;
pub(crate) mod relay;
pub(crate) mod runs;
#[cfg(test)]
mod tests;

use std::sync::Arc;

use axum::{
    body::Bytes,
    extract::{rejection::BytesRejection, DefaultBodyLimit},
    http::{header, HeaderMap, HeaderValue, Method, StatusCode, Uri},
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use chrono::{DateTime, SecondsFormat, Utc};
use serde::de::DeserializeOwned;
use serde_json::{json, Value};

use crate::error::ApiError;
use crate::routes::connections::session_user;
use crate::routes::kernel_relay::machine_marker;
use crate::routes::runtime_events::{authenticate_runtime, RUNTIME_ID_HEADER};
use crate::routes::runtime_pairing::device_token_from_headers;
use crate::ApiState;

const MAX_BODY: usize = 1024 * 1024;
/// Approvals carry every text in full.
const MAX_APPROVALS_BODY: usize = 4 * 1024 * 1024;

type Body = Result<Bytes, BytesRejection>;

pub fn routes() -> Router<Arc<ApiState>> {
    Router::new()
        .route(
            "/api/v1/account-automations",
            get(definitions::list).post(definitions::create),
        )
        .route(
            "/api/v1/account-automations/:id",
            get(definitions::fetch)
                .put(definitions::update)
                .delete(definitions::remove),
        )
        .route("/api/v1/account-automations/:id/runs", get(runs::list))
        .route("/api/v1/account-automations/:id/run", post(relay::run))
        .route(
            "/api/v1/account-automations/runs/report",
            post(runs::report),
        )
        .route(
            "/api/v1/account-automations/approvals",
            get(approvals::list),
        )
        .route(
            "/api/v1/account-automations/approvals/report",
            post(approvals::report).layer(DefaultBodyLimit::max(MAX_APPROVALS_BODY)),
        )
        .route(
            "/api/v1/account-automations/approvals/:id",
            get(approvals::fetch),
        )
        .route(
            "/api/v1/account-automations/approvals/:id/decision",
            post(approvals::decide),
        )
        .route(
            "/api/v1/account-automations/decisions",
            get(approvals::pull),
        )
        .route(
            "/api/v1/account-automations/decisions/:jti/result",
            post(approvals::result),
        )
        .route(
            "/api/v1/account-automations/plan-consents",
            get(consents::list).put(consents::set),
        )
        .layer(DefaultBodyLimit::max(MAX_BODY))
}

/// A refusal in the contract's envelope: `{"error":{"code","message","details"?}}`.
#[derive(Debug)]
pub(crate) struct Refusal {
    pub(crate) status: StatusCode,
    pub(crate) code: &'static str,
    pub(crate) message: &'static str,
    details: Option<Value>,
}

impl Refusal {
    pub(crate) fn new(code: &'static str) -> Self {
        let (status, message) = match code {
            "usage" => (
                StatusCode::BAD_REQUEST,
                "That request is missing something.",
            ),
            "unauthorized" => (StatusCode::UNAUTHORIZED, "Sign in to do this."),
            "forbidden_caller" => (
                StatusCode::FORBIDDEN,
                "Approve it yourself in the Allternit app.",
            ),
            "not_found" => (StatusCode::NOT_FOUND, "That task or run isn't there."),
            "stale_version" => (
                StatusCode::CONFLICT,
                "This changed somewhere else. Reload and try again.",
            ),
            "approval_changed" => (
                StatusCode::CONFLICT,
                "This changed since you saw it. Review it again.",
            ),
            "already_resolved" => (StatusCode::CONFLICT, "This was already answered."),
            "approval_expired" => (
                StatusCode::GONE,
                "That yes is more than 24 hours old. Review it again.",
            ),
            "invalid_definition" => (
                StatusCode::UNPROCESSABLE_ENTITY,
                "Some steps need fixing before this can be saved.",
            ),
            "approval_step_missing" => (
                StatusCode::UNPROCESSABLE_ENTITY,
                "A text or call needs a \"You say yes\" step before it.",
            ),
            // Passed on from the computer, or about reaching it.
            "computer_offline" => (
                StatusCode::SERVICE_UNAVAILABLE,
                "Your computer is off. Turn it on and try again.",
            ),
            "computer_timeout" => (
                StatusCode::GATEWAY_TIMEOUT,
                "Your computer didn't answer. Check the run before trying again.",
            ),
            "not_available" => (
                StatusCode::NOT_IMPLEMENTED,
                "Allternit on this computer can't do this yet. Update it and try again.",
            ),
            "daily_limit" => (
                StatusCode::TOO_MANY_REQUESTS,
                "This has run as often as it can today.",
            ),
            "no_brain" => (
                StatusCode::CONFLICT,
                "Connect a brain to do this.",
            ),
            "brain_chat_only" => (
                StatusCode::UNPROCESSABLE_ENTITY,
                "This plan works in chat only. Pick another brain for tasks.",
            ),
            "bad_reference" => (
                StatusCode::UNPROCESSABLE_ENTITY,
                "A step is asking for something an earlier step didn't give.",
            ),
            "too_many_items" => (
                StatusCode::UNPROCESSABLE_ENTITY,
                "That's more than 50 items. Nothing was sent.",
            ),
            "plan_consent_required" => (
                StatusCode::FORBIDDEN,
                "Read and accept how your plan is used first.",
            ),
            "not_from_a_run" => (
                StatusCode::FORBIDDEN,
                "A running task can't create or change tasks.",
            ),
            _ => (
                StatusCode::INTERNAL_SERVER_ERROR,
                "Something went wrong. Try again.",
            ),
        };
        Self {
            status,
            code,
            message,
            details: None,
        }
    }

    /// The code if it is one a run request can be refused with, else `internal`.
    fn known(code: &str) -> &'static str {
        [
            "usage",
            "forbidden_caller",
            "not_found",
            "invalid_definition",
            "approval_step_missing",
            "not_available",
            "daily_limit",
            "no_brain",
            "brain_chat_only",
            "bad_reference",
            "too_many_items",
            "plan_consent_required",
            "not_from_a_run",
        ]
        .into_iter()
        .find(|known| *known == code)
        .unwrap_or("internal")
    }

    fn details(mut self, details: Value) -> Self {
        self.details = Some(details);
        self
    }

    /// `usage`, with the reason for whoever is building the client.
    fn usage(reason: &str) -> Self {
        Self::new("usage").details(json!({ "reason": reason }))
    }
}

impl From<sqlx::Error> for Refusal {
    fn from(error: sqlx::Error) -> Self {
        tracing::error!(%error, "account automations store error");
        Self::new("internal")
    }
}

impl IntoResponse for Refusal {
    fn into_response(self) -> Response {
        let mut error = json!({ "code": self.code, "message": self.message });
        if let Some(details) = self.details {
            error["details"] = details;
        }
        answer(self.status, json!({ "error": error }))
    }
}

type Answer = Result<Response, Refusal>;

/// Everything here is one person's own data: never cached.
fn answer(status: StatusCode, body: Value) -> Response {
    let mut response = (status, Json(body)).into_response();
    response.headers_mut().insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("private, no-store"),
    );
    response
}

/// The signed-in person, or a refusal.
async fn person(state: &ApiState, headers: &HeaderMap) -> Result<String, Refusal> {
    if let Some(reason) = machine_marker(headers) {
        tracing::info!(reason, "account automations: refused a machine caller");
        return Err(Refusal::new("forbidden_caller"));
    }
    if device_token_from_headers(headers).is_some() {
        return Err(Refusal::new("forbidden_caller"));
    }
    match session_user(state, headers).await {
        Ok(user) => Ok(user),
        Err(ApiError::Forbidden(_)) => Err(Refusal::new("forbidden_caller")),
        Err(ApiError::DatabaseError(error)) => Err(error.into()),
        Err(_) => Err(Refusal::new("unauthorized")),
    }
}

/// A paired computer, proven by its signature.
struct Device {
    user: String,
    runtime: String,
}

async fn device(
    state: &ApiState,
    headers: &HeaderMap,
    method: &Method,
    uri: &Uri,
    body: &[u8],
) -> Result<Device, Refusal> {
    // The runtime signs the path without its query string.
    let now = Utc::now().timestamp();
    match authenticate_runtime(&state.db, headers, method.as_str(), uri.path(), body, now).await {
        Ok((user, runtime)) => Ok(Device { user, runtime }),
        Err(refused) if refused.status().is_server_error() => Err(Refusal::new("internal")),
        Err(_) => Err(Refusal::new("unauthorized")),
    }
}

/// Who is calling a route open to both: `device` is true for a paired computer.
struct Caller {
    user: String,
    device: bool,
}

async fn caller(
    state: &ApiState,
    headers: &HeaderMap,
    method: &Method,
    uri: &Uri,
    body: &[u8],
) -> Result<Caller, Refusal> {
    if headers.contains_key(RUNTIME_ID_HEADER) {
        let device = device(state, headers, method, uri, body).await?;
        return Ok(Caller {
            user: device.user,
            device: true,
        });
    }
    Ok(Caller {
        user: person(state, headers).await?,
        device: false,
    })
}

fn bytes(body: Body) -> Result<Bytes, Refusal> {
    body.map_err(|_| Refusal::usage("the request is too big or was cut off"))
}

fn parse<T: DeserializeOwned>(body: &[u8]) -> Result<T, Refusal> {
    serde_json::from_slice(body).map_err(|e| Refusal::usage(&e.to_string()))
}

fn rfc3339(at: DateTime<Utc>) -> String {
    at.to_rfc3339_opts(SecondsFormat::Secs, true)
}

fn time(value: &Value) -> Option<DateTime<Utc>> {
    let at = DateTime::parse_from_rfc3339(value.as_str()?).ok()?;
    Some(at.with_timezone(&Utc))
}

fn new_id(prefix: &str) -> String {
    format!("{prefix}{}", uuid::Uuid::new_v4().simple())
}

/// `<prefix>` and 8 to 40 of `[a-z0-9]`.
fn valid_id(id: &str, prefix: &str) -> bool {
    id.strip_prefix(prefix).is_some_and(|rest| {
        (8..=40).contains(&rest.len())
            && rest
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
    })
}

/// Another person's id, a malformed id and a missing one all look the same.
fn path_id(id: &str, prefix: &str) -> Result<(), Refusal> {
    if valid_id(id, prefix) {
        Ok(())
    } else {
        Err(Refusal::new("not_found"))
    }
}

/// Postgres can't keep a NUL character inside `jsonb`.
fn has_nul(value: &Value) -> bool {
    match value {
        Value::String(s) => s.contains('\0'),
        Value::Array(items) => items.iter().any(has_nul),
        Value::Object(map) => map.iter().any(|(k, v)| k.contains('\0') || has_nul(v)),
        _ => false,
    }
}
