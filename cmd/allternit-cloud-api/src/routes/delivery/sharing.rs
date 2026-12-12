//! Hosted entry points are public locators. All data stays on the signed-in
//! workspace origin, behind live membership checks.
use super::{ctx, session_user, Cap, DlError, DlResult};
use crate::ApiState;
use axum::{
    extract::{Path, State},
    http::{HeaderMap, StatusCode},
    routing::{delete, get},
    Json, Router,
};
use serde_json::{json, Value};
use std::sync::Arc;

pub fn routes() -> Router<Arc<ApiState>> {
    Router::new()
        .route(
            "/api/v2/delivery/share",
            get(details).post(register).delete(disable),
        )
        .route("/api/v2/delivery/shared/:slug", get(resolve))
        .route("/api/v2/delivery/invites/:code", delete(revoke))
}
pub(super) async fn verified_email(user: &str) -> DlResult<String> {
    match crate::services::user_trust::clerk_primary_email_status(user).await {
        Ok(Some((email, true))) => Ok(email.trim().to_lowercase()),
        Ok(_) => Err(DlError::new(
            StatusCode::FORBIDDEN,
            "verified_email_required",
            "Sign in with the verified primary email on your invitation.",
        )),
        Err(_) => Err(DlError::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "verification_unavailable",
            "Could not verify your account. Try again.",
        )),
    }
}
fn url(slug: &str) -> DlResult<String> {
    // Crew links have a dedicated Worker route, independent of generic artifact hosting.
    let id = slug.strip_prefix("crew-").ok_or_else(DlError::internal)?;
    if id.len() != 32 || !id.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)) {
        return Err(DlError::internal());
    }
    Ok(format!("https://{slug}.allternitusercontent.com"))
}
async fn register(State(state): State<Arc<ApiState>>, headers: HeaderMap) -> DlResult<Json<Value>> {
    let c = ctx(&state, &headers).await?;
    c.need(Cap::OwnerOnly)?;
    let slug = format!("crew-{}", hex::encode(rand::random::<[u8; 16]>()));
    url(&slug)?;
    let saved:String=sqlx::query_scalar("INSERT INTO dl_app_links(workspace_id,slug,created_by) VALUES($1,$2,$3) ON CONFLICT(workspace_id) DO UPDATE SET workspace_id=EXCLUDED.workspace_id RETURNING slug")
        .bind(&c.workspace_id).bind(slug).bind(&c.user_id).fetch_one(&state.db).await?;
    Ok(Json(json!({"url":url(&saved)?})))
}
async fn details(State(state): State<Arc<ApiState>>, headers: HeaderMap) -> DlResult<Json<Value>> {
    let c = ctx(&state, &headers).await?;
    c.need(Cap::OwnerOnly)?;
    let slug: Option<String> =
        sqlx::query_scalar("SELECT slug FROM dl_app_links WHERE workspace_id=$1")
            .bind(&c.workspace_id)
            .fetch_optional(&state.db)
            .await?;
    let pending:Vec<Value>=sqlx::query_scalar("SELECT jsonb_build_object('id',id,'email',email,'role',role,'expires_at',expires_at) FROM dl_invites WHERE workspace_id=$1 AND accepted_at IS NULL AND expires_at>now() ORDER BY created_at DESC").bind(&c.workspace_id).fetch_all(&state.db).await?;
    Ok(Json(
        json!({"url":slug.as_deref().map(url).transpose()?,"pending":pending}),
    ))
}
async fn disable(State(state): State<Arc<ApiState>>, headers: HeaderMap) -> DlResult<Json<Value>> {
    let c = ctx(&state, &headers).await?;
    c.need(Cap::OwnerOnly)?;
    sqlx::query("DELETE FROM dl_app_links WHERE workspace_id=$1")
        .bind(&c.workspace_id)
        .execute(&state.db)
        .await?;
    Ok(Json(json!({"disabled":true})))
}
async fn revoke(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> DlResult<Json<Value>> {
    let c = ctx(&state, &headers).await?;
    c.need(Cap::OwnerOnly)?;
    if sqlx::query("UPDATE dl_invites SET expires_at=now() WHERE workspace_id=$1 AND id=$2 AND accepted_at IS NULL AND expires_at>now()").bind(&c.workspace_id).bind(id).execute(&state.db).await?.rows_affected()==0{return Err(DlError::not_found())}
    Ok(Json(json!({"revoked":true})))
}
async fn resolve(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    Path(slug): Path<String>,
) -> DlResult<Json<Value>> {
    let user = session_user(&state, &headers).await?;
    let member:Option<String>=sqlx::query_scalar("SELECT w.id FROM dl_app_links l JOIN dl_workspaces w ON w.id=l.workspace_id JOIN dl_members m ON m.workspace_id=w.id WHERE l.slug=$1 AND m.user_id=$2 AND w.deleted_at IS NULL").bind(&slug).bind(&user).fetch_optional(&state.db).await?;
    if let Some(ws) = member {
        return Ok(Json(json!({"workspace_id":ws})));
    }
    let email = verified_email(&user).await?;
    let invite:Option<Value>=sqlx::query_scalar("SELECT jsonb_build_object('id',i.id,'name',w.brand_name,'role',i.role,'expires_at',i.expires_at) FROM dl_app_links l JOIN dl_workspaces w ON w.id=l.workspace_id JOIN dl_invites i ON i.workspace_id=w.id WHERE l.slug=$1 AND lower(i.email)=$2 AND w.deleted_at IS NULL AND i.accepted_at IS NULL AND i.expires_at>now() ORDER BY i.created_at DESC LIMIT 1").bind(slug).bind(email).fetch_optional(&state.db).await?;
    Ok(Json(json!({"invitation":invite})))
}
