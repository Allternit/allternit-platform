//! Zero company cost routing admin view (admin only, `ALLTERNIT_ADMIN_USER_IDS`).
//!
//! - `GET /api/v1/admin/zero-cost/routes` — the policy, the daily limits and,
//!   per route, whether a zero-cost request may run on it today and why not.
//!
//! Read-only; no database. Data comes from `services::zero_cost`.

use axum::{extract::State, http::HeaderMap, routing::get, Json, Router};
use chrono::Utc;
use serde::Serialize;
use std::sync::Arc;

use crate::{
    error::ApiError,
    services::zero_cost::{self, policy::RouteEligibility, quota},
    ApiState,
};

pub fn routes() -> Router<Arc<ApiState>> {
    Router::new().route("/api/v1/admin/zero-cost/routes", get(get_routes))
}

async fn require_admin(state: &ApiState, headers: &HeaderMap) -> Result<(), ApiError> {
    let user = crate::auth::resolve_user_scoped(&state.db, headers, "account").await?;
    if !crate::auth::is_admin_user(&user.id) {
        return Err(ApiError::Forbidden("Admins only".to_string()));
    }
    Ok(())
}

#[derive(Debug, Serialize)]
pub struct LimitsView {
    pub daily_requests: i64,
    pub daily_tokens: i64,
}

#[derive(Debug, Serialize)]
pub struct ZeroCostRoutesResponse {
    pub policy: &'static str,
    pub max_company_inference_cost_micro_usd: i64,
    pub allow_paid_fallback: bool,
    pub limits: LimitsView,
    pub routes: Vec<RouteEligibility>,
}

async fn get_routes(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
) -> Result<Json<ZeroCostRoutesResponse>, ApiError> {
    require_admin(&state, &headers).await?;
    let limits = quota::limits_from_env();
    Ok(Json(ZeroCostRoutesResponse {
        policy: "zero_company_cost",
        max_company_inference_cost_micro_usd: 0,
        allow_paid_fallback: false,
        limits: LimitsView {
            daily_requests: limits.daily_requests,
            daily_tokens: limits.daily_tokens,
        },
        routes: zero_cost::eligibility(Utc::now().date_naive()),
    }))
}
