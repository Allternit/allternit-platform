//! Zero company cost routing admin view (admin only, `ALLTERNIT_ADMIN_USER_IDS`).
//!
//! - `GET /api/v1/admin/zero-cost/routes` — the policy, the daily limits and,
//!   per route, whether a zero-cost request may run on it today and why not.
//!
//! Read-only. Aggregate status counts are optional during a rolling migration.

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
    pub free_keys: Vec<serde_json::Value>,
}

async fn get_routes(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
) -> Result<Json<ZeroCostRoutesResponse>, ApiError> {
    require_admin(&state, &headers).await?;
    let limits = quota::limits_from_env();
    // Keep policy and funding visible when metrics are slow or migration 205 is pending.
    let counts = tokio::time::timeout(
        std::time::Duration::from_secs(2),
        sqlx::query_as::<_, (String, i64, i64)>(
            "SELECT route_id, COUNT(*) FILTER (WHERE free_http_status = 429),
                    COUNT(*) FILTER (WHERE free_http_status <> 429)
             FROM zero_cost_reservations
             WHERE free_http_status >= 400 AND created_at >= NOW() - INTERVAL '24 hours'
             GROUP BY route_id",
        )
        .fetch_all(&state.db),
    )
    .await
    .ok()
    .and_then(Result::ok);
    Ok(Json(ZeroCostRoutesResponse {
        policy: "zero_company_cost",
        max_company_inference_cost_micro_usd: 0,
        allow_paid_fallback: false,
        limits: LimitsView {
            daily_requests: limits.daily_requests,
            daily_tokens: limits.daily_tokens,
        },
        free_keys: zero_cost::registry::FREE_PROVIDERS
            .iter()
            .map(|p| {
                let review = zero_cost::registry::free_review(p.provider_id);
                let route = format!("free-key/{}", p.provider_id);
                let recent = counts.as_ref().map(|all| {
                    let (_, limited, other) = all
                        .iter()
                        .find(|row| row.0 == route)
                        .cloned()
                        .unwrap_or_default();
                    serde_json::json!({"limited":limited,"other":other})
                });
                serde_json::json!({"name":p.name, "enabled":review.is_some(),"recent":recent,
                "reason":p.restriction,"expires":review.map(|r|r.expires)})
            })
            .collect(),
        routes: zero_cost::eligibility(Utc::now().date_naive()),
    }))
}
