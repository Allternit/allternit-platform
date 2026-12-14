//! Private, read-only Google Business Profile review reader. Never republishes a review.
use super::*;
use crate::{
    artifacts::access::Access,
    routes::artifacts_v2::{caller, load_with_access, require},
};
use axum::extract::Query;
use std::collections::HashMap;
fn unavailable() -> Error {
    Error::coded(
        StatusCode::SERVICE_UNAVAILABLE,
        "google_unavailable",
        "Reconnect Google Business Profile or retry later.",
    )
}
fn env(key: &str) -> Result<String> {
    std::env::var(key)
        .ok()
        .filter(|s| !s.is_empty())
        .ok_or_else(unavailable)
}
async fn read_json(r: reqwest::RequestBuilder) -> Result<Value> {
    let response = r.send().await.map_err(|_| unavailable())?;
    if !response.status().is_success() {
        return Err(unavailable());
    }
    response.json().await.map_err(|_| unavailable())
}
pub(super) async fn list(
    State(state): State<Arc<ApiState>>,
    Path(id): Path<String>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> Result<Json<Value>> {
    let who = caller(&state, &headers).await?;
    let (row, access) = load_with_access(&state.db, &id, &who).await?;
    require(access, Access::Owner, "Sync business reviews")?;
    if row.owner_id != who.id {
        return Err(denied());
    }
    let (account,location,grant):(String,String,uuid::Uuid)=sqlx::query_as("SELECT account_id,location_id,grant_id FROM svc_google_locations WHERE artifact_id=$1 AND owner_id=$2").bind(&id).bind(&who.id).fetch_optional(&state.db).await?.ok_or_else(Error::not_found)?;
    let context = format!("reviews:{id}:{account}:{location}:{grant}");
    let cursor = q.get("cursor").map(|s| open(&context, s)).transpose()?;
    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(std::time::Duration::from_secs(15))
        .build()
        .map_err(|_| unavailable())?;
    let auth = read_json(client.post("https://oauth2.googleapis.com/token").form(&[
        ("grant_type", "refresh_token".to_owned()),
        ("client_id", env("BUSINESS_GOOGLE_CLIENT_ID")?),
        ("client_secret", env("BUSINESS_GOOGLE_CLIENT_SECRET")?),
        (
            "refresh_token",
            env(&format!("BUSINESS_GOOGLE_REFRESH_{}", grant.simple()))?,
        ),
    ]))
    .await?;
    let mut request = client
        .get(format!(
            "https://mybusiness.googleapis.com/v4/accounts/{account}/locations/{location}/reviews"
        ))
        .bearer_auth(auth["access_token"].as_str().ok_or_else(unavailable)?)
        .query(&[("pageSize", "50")]);
    if let Some(token) = cursor {
        request = request.query(&[("pageToken", token)])
    }
    let data = read_json(request).await?;
    let reviews:Vec<Value>=data["reviews"].as_array().into_iter().flatten().filter_map(|r|{
 let rating=["ONE","TWO","THREE","FOUR","FIVE"].iter().position(|v|*v==string(r,"starRating"))?+1;
 Some(json!({"id":digest(r["reviewId"].as_str()?),"rating":rating,"comment":string(r,"comment")}))
 }).collect();
    let next = data["nextPageToken"]
        .as_str()
        .filter(|t| !t.is_empty())
        .map(|t| seal(&context, t))
        .transpose()?;
    let mut out = json!({"reviews":reviews});
    if let Some(token) = next {
        out["next"] = json!(token)
    }
    Ok(Json(out))
}
