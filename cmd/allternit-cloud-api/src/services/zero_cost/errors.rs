//! Errors for the zero company cost policy. Bodies follow
//! `{"error":{"type":"zero_cost_policy_error","code":...,"message":...}}`.

use axum::http::{header, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use chrono::{DateTime, Utc};
use serde_json::json;

/// Where a quota reservation is in its life.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReservationState {
    Reserved,
    Dispatched,
    Reconciled,
    Released,
    Unknown,
}

impl ReservationState {
    pub fn as_str(&self) -> &'static str {
        match self {
            ReservationState::Reserved => "RESERVED",
            ReservationState::Dispatched => "DISPATCHED",
            ReservationState::Reconciled => "RECONCILED",
            ReservationState::Released => "RELEASED",
            ReservationState::Unknown => "UNKNOWN",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "RESERVED" => Some(ReservationState::Reserved),
            "DISPATCHED" => Some(ReservationState::Dispatched),
            "RECONCILED" => Some(ReservationState::Reconciled),
            "RELEASED" => Some(ReservationState::Released),
            "UNKNOWN" => Some(ReservationState::Unknown),
            _ => None,
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum ZeroCostError {
    #[error("no eligible zero-cost route")]
    NoEligibleRoute { reasons: Vec<String> },
    #[error("route cost unverified: {route_id}")]
    PriceUnverified { route_id: String },
    #[error("route permission unverified: {route_id}: {reason}")]
    PermissionUnverified {
        route_id: String,
        reason: &'static str,
    },
    #[error("zero-cost quota exhausted: {dimension}")]
    QuotaExhausted {
        dimension: &'static str,
        limit: i64,
        resets_at: DateTime<Utc>,
    },
    #[error("duplicate request in state {}", .state.as_str())]
    DuplicateRequest { state: ReservationState },
    #[error("unsupported cost policy: {detail}")]
    PolicyUnsupported { detail: String },
    #[error("database error")]
    Database(#[from] sqlx::Error),
}

fn body(code: &str, message: String, extra: serde_json::Value) -> serde_json::Value {
    let mut err = json!({
        "type": "zero_cost_policy_error",
        "code": code,
        "message": message,
    });
    if let (Some(obj), Some(more)) = (err.as_object_mut(), extra.as_object()) {
        for (k, v) in more {
            obj.insert(k.clone(), v.clone());
        }
    }
    json!({ "error": err })
}

impl IntoResponse for ZeroCostError {
    fn into_response(self) -> Response {
        // Log the kind only; never prompts, keys or raw database text.
        match &self {
            ZeroCostError::Database(e) => {
                tracing::error!(error = %e, "zero-cost policy database error")
            }
            other => tracing::warn!(error = %other, "zero-cost policy refusal"),
        }
        let mut retry_after: Option<i64> = None;
        let (status, payload) = match &self {
            ZeroCostError::NoEligibleRoute { reasons } => (
                StatusCode::FORBIDDEN,
                body(
                    "NO_ELIGIBLE_ROUTE",
                    "No route is available at zero company cost for this request.".into(),
                    json!({ "reasons": reasons }),
                ),
            ),
            ZeroCostError::PriceUnverified { route_id } => (
                StatusCode::FORBIDDEN,
                body(
                    "PRICE_UNVERIFIED",
                    "The cost of this route is not verified as zero.".into(),
                    json!({ "route_id": route_id }),
                ),
            ),
            ZeroCostError::PermissionUnverified { route_id, reason } => (
                StatusCode::FORBIDDEN,
                body(
                    "PERMISSION_UNVERIFIED",
                    "This route is not verified as allowed at zero company cost.".into(),
                    json!({ "route_id": route_id, "reason": reason }),
                ),
            ),
            ZeroCostError::QuotaExhausted {
                dimension,
                limit,
                resets_at,
            } => {
                let secs = (*resets_at - Utc::now()).num_seconds().max(1);
                retry_after = Some(secs);
                (
                    StatusCode::TOO_MANY_REQUESTS,
                    body(
                        "QUOTA_EXHAUSTED",
                        "The zero-cost quota is used up for now.".into(),
                        json!({
                            "dimension": dimension,
                            "limit": limit,
                            "resets_at": resets_at,
                        }),
                    ),
                )
            }
            ZeroCostError::DuplicateRequest { state } => (
                StatusCode::CONFLICT,
                body(
                    "DUPLICATE_REQUEST",
                    "A request with this idempotency key was already seen.".into(),
                    json!({ "state": state.as_str() }),
                ),
            ),
            ZeroCostError::PolicyUnsupported { detail } => (
                StatusCode::BAD_REQUEST,
                body("POLICY_UNSUPPORTED", detail.clone(), json!({})),
            ),
            ZeroCostError::Database(_) => (
                StatusCode::INTERNAL_SERVER_ERROR,
                body(
                    "INTERNAL_ERROR",
                    "The zero-cost policy check failed. Try again.".into(),
                    json!({}),
                ),
            ),
        };
        let mut resp = (status, Json(payload)).into_response();
        if let Some(secs) = retry_after {
            if let Ok(v) = HeaderValue::from_str(&secs.to_string()) {
                resp.headers_mut().insert(header::RETRY_AFTER, v);
            }
        }
        resp
    }
}
