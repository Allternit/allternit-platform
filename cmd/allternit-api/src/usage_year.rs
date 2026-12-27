//! Private activity, never the organization's invoice or another member's data.
use super::*;
use chrono::Datelike;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct YearQuery {
    year: i32,
}

pub(super) async fn get_year(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    Query(YearQuery { year }): Query<YearQuery>,
) -> impl IntoResponse {
    if !(2000..=chrono::Utc::now().year()).contains(&year) {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({"error":"invalid_year"})),
        )
            .into_response();
    }
    let Some(org) = user.organization_id.filter(|id| !id.is_empty()) else {
        return (
            StatusCode::FORBIDDEN,
            Json(json!({"error":"no_active_organization"})),
        )
            .into_response();
    };
    let db = state.db.clone();
    let result = tokio::task::spawn_blocking(move || -> rusqlite::Result<_> {
        let conn = db.connect()?;
        let member: bool = conn.query_row(
            "SELECT EXISTS (SELECT 1 FROM organization_members WHERE organization_id=?1 AND user_id=?2)",
            params![org,user.user_id], |r| r.get(0),
        )?;
        if !member { return Ok(None); }
        let mut query = conn.prepare(
            "SELECT date(created_at) AS day, COUNT(*),
                    SUM(COALESCE(prompt_tokens,0)+COALESCE(completion_tokens,0))
             FROM llm_usage_events
             WHERE tenant_id=?1 AND user_id=?2 AND created_at>=?3 AND created_at<?4
               AND status!='in_progress' AND date(created_at) IS NOT NULL
               AND datetime(created_at)<=datetime('now')
             GROUP BY date(created_at) ORDER BY day",
        )?;
        let days = query.query_map(
            params![org,user.user_id,format!("{year}-01-01"),format!("{}-01-01",year+1)],
            |r| Ok(json!({"day":r.get::<_,String>(0)?,"calls":r.get::<_,i64>(1)?,"tokens":r.get::<_,i64>(2)?})),
        )?.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(Some(json!({"year":year,"organization_id":org,"user_id":user.user_id,"days":days})))
    }).await;
    match result {
        Ok(Ok(Some(value))) => (
            [(axum::http::header::CACHE_CONTROL, "private, no-store")],
            Json(value),
        )
            .into_response(),
        Ok(Ok(None)) => (
            StatusCode::FORBIDDEN,
            Json(json!({"error":"inactive_membership"})),
        )
            .into_response(),
        _ => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({"error":"usage_unavailable"})),
        )
            .into_response(),
    }
}
