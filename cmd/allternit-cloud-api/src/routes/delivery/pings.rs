//! Driver GPS batches. The route and stop locks serialize with crew transitions;
//! no location is accepted outside this driver's active en-route stop.
use super::{ctx, Cap, Ctx, DlError, DlResult};
use crate::ApiState;
use axum::{
    extract::State,
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::post,
    Json, Router,
};
use chrono::{DateTime, Utc};
use serde::Deserialize;
use serde_json::{json, Value};
use sqlx::{PgConnection, Postgres, QueryBuilder};
use std::sync::Arc;

pub fn routes() -> Router<Arc<ApiState>> {
    Router::new().route("/api/v2/delivery/pings", post(pings))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Batch {
    route_id: String,
    stop_id: String,
    pings: Vec<Ping>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Ping {
    lat: f64,
    lng: f64,
    accuracy_m: f64,
    at: DateTime<Utc>,
}

impl Ping {
    fn usable(&self, now: DateTime<Utc>) -> bool {
        self.lat.is_finite()
            && (-90.0..=90.0).contains(&self.lat)
            && self.lng.is_finite()
            && (-180.0..=180.0).contains(&self.lng)
            && self.accuracy_m.is_finite()
            && (0.0..=200.0).contains(&self.accuracy_m)
            && self.at <= now
            && self.at >= now - chrono::Duration::seconds(60)
    }
}

async fn pings(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> DlResult<Response> {
    let caller = ctx(&state, &headers).await?;
    Ok(Json(run_ping(&state, &caller, body).await?).into_response())
}

/// S9 calls the same implementation, including the per-route limiter.
pub async fn run_ping(state: &ApiState, caller: &Ctx, body: Value) -> DlResult<Value> {
    caller.need_some(Cap::StopActions)?;
    let body: Batch =
        serde_json::from_value(body).map_err(|_| DlError::bad("Invalid ping batch."))?;
    if !(1..=20).contains(&body.pings.len()) {
        return Err(DlError::bad("Send 1 to 20 pings."));
    }
    let mut tx = state.db.begin().await?;
    // Lock the stop first, as run_stop_action does. Route finish and driver edits
    // lock the route: holding both prevents a stale authorization at insert time.
    let active = lock_active(&mut tx, caller, &body.route_id, &body.stop_id).await?;
    if let Err(info) = state
        .rate_limiter
        .check_with_limit(&format!("dl:pings:{}", body.route_id), 12)
        .await
    {
        return Err(DlError::new(
            StatusCode::TOO_MANY_REQUESTS,
            "rate_limited",
            "Too many ping batches.",
        )
        .with(json!({"retry_after":info.reset_after.as_secs()+1})));
    }
    let now = Utc::now();
    let valid: Vec<_> = body
        .pings
        .iter()
        .filter(|p| p.usable(now) && p.at >= active)
        .collect();
    let mut accepted = 0;
    if !valid.is_empty() {
        let mut query = QueryBuilder::<Postgres>::new(
            "INSERT INTO dl_pings (route_id,stop_id,user_id,lat,lng,accuracy_m,at) ",
        );
        query.push_values(valid, |mut row, p| {
            row.push_bind(&body.route_id)
                .push_bind(&body.stop_id)
                .push_bind(&caller.user_id)
                .push_bind(p.lat)
                .push_bind(p.lng)
                .push_bind(p.accuracy_m.ceil() as i32)
                .push_bind(p.at);
        });
        query.push(" ON CONFLICT (route_id,at) DO NOTHING");
        accepted = query.build().execute(&mut *tx).await?.rows_affected();
    }
    // The hourly delivery retention hook also prunes idle routes' pings at 48h.
    sqlx::query("DELETE FROM dl_pings WHERE route_id=$1 AND at<now()-interval '48 hours'")
        .bind(&body.route_id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(json!({"accepted":accepted}))
}

async fn lock_active(
    conn: &mut PgConnection,
    caller: &Ctx,
    route: &str,
    stop: &str,
) -> DlResult<DateTime<Utc>> {
    let row: Option<(String,String,Vec<String>,Option<DateTime<Utc>>)> = sqlx::query_as(
        "SELECT st.status,r.status,r.driver_ids,st.started_at FROM dl_stops st JOIN dl_routes r ON r.id=st.route_id \
         WHERE st.id=$1 AND r.id=$2 AND r.workspace_id=$3 FOR UPDATE OF st,r")
        .bind(stop).bind(route).bind(&caller.workspace_id).fetch_optional(conn).await?;
    let (stop_status, route_status, drivers, started) = row.ok_or_else(DlError::forbidden)?;
    // Owner/dispatcher may drive too, but nobody may submit another driver's GPS.
    if !drivers.contains(&caller.user_id) {
        return Err(DlError::forbidden());
    }
    if stop_status != "en_route" || route_status != "started" || started.is_none() {
        return Err(DlError::new(
            StatusCode::CONFLICT,
            "not_en_route",
            "This stop is not en route.",
        ));
    }
    Ok(started.unwrap())
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{
        body::{to_bytes, Body},
        http::Request,
    };
    use tower::ServiceExt;

    #[tokio::test]
    async fn ping_refused_when_stop_is_not_en_route() {
        let state = super::super::public_track::tests::fixture().await;
        sqlx::query("UPDATE dl_stops SET status='arrived'")
            .execute(&state.db)
            .await
            .unwrap();
        sqlx::query("DELETE FROM dl_pings")
            .execute(&state.db)
            .await
            .unwrap();
        let router = super::super::routes().with_state(state.clone());
        let body = json!({"route_id":"route","stop_id":"stop","pings":[{"lat":44.97,"lng":-93.26,"accuracy_m":12,"at":Utc::now()}]});
        let response = router
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v2/delivery/pings")
                    .header("content-type", "application/json")
                    .header("x-test-session-user", "driver")
                    .body(Body::from(body.to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::CONFLICT);
        let body: Value =
            serde_json::from_slice(&to_bytes(response.into_body(), 4096).await.unwrap()).unwrap();
        assert_eq!(body["error"], "not_en_route");
        let count: i64 = sqlx::query_scalar("SELECT count(*) FROM dl_pings")
            .fetch_one(&state.db)
            .await
            .unwrap();
        assert_eq!(count, 0);
    }
}
