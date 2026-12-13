//! Only reviewed artifact revisions can run on the privileged bridge.
//! Resolve the channel on every launch. Never fall back to another crew.
use super::delivery::{DlError, DlResult};
use crate::ApiState;
use sha2::{Digest, Sha256};

pub(super) async fn visible(state: &ApiState, user: &str) -> Result<bool, sqlx::Error> {
    sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM dl_active_apps a JOIN dl_members m USING(workspace_id) WHERE m.user_id=$1)")
        .bind(user).fetch_one(&state.db).await
}

fn checked(body: String, digest: &str) -> DlResult<String> {
    if hex::encode(Sha256::digest(body.as_bytes())) != digest {
        return Err(DlError::internal());
    }
    Ok(body)
}

pub(super) async fn member(
    state: &ApiState,
    user: &str,
    workspace: Option<&str>,
    slug: Option<&str>,
) -> DlResult<(String, i64)> {
    let mut rows: Vec<(String,String,i64)> = sqlx::query_as(
        "SELECT a.body,a.digest,a.revision FROM dl_active_apps a JOIN dl_members m USING(workspace_id)
         WHERE m.user_id=$1 AND ($2::text IS NULL OR a.workspace_id=$2) AND ($3::text IS NULL OR EXISTS (SELECT FROM dl_app_links l WHERE l.workspace_id=a.workspace_id AND l.slug=$3)) LIMIT 2")
        .bind(user).bind(workspace).bind(slug).fetch_all(&state.db).await?;
    match rows.len() {
        0 => Err(DlError::forbidden()),
        1 => {
            let (body, digest, revision) = rows.remove(0);
            Ok((checked(body, &digest)?, revision))
        }
        _ => Err(DlError::bad("Open a specific crew link.")),
    }
}

pub(super) async fn guest(state: &ApiState, slug: &str, grant: &str) -> DlResult<String> {
    let (body, digest): (String, String) = sqlx::query_as(
        "SELECT a.body,a.digest FROM dl_active_apps a JOIN dl_app_links l USING(workspace_id)
         WHERE l.slug=$1 AND a.guest_grant_sha256=$2",
    )
    .bind(slug)
    .bind(grant)
    .fetch_optional(&state.db)
    .await?
    .ok_or_else(DlError::forbidden)?;
    checked(body, &digest)
}
