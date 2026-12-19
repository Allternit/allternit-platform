//! File access is a short-lived lease. API calls still use the existing
//! workspace runtime and never receive this lease as a login credential.
use super::*;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Install {
    bundle_id: String,
    expected_version: i32,
    reviewed_code: bool,
}

async fn available(state: &ApiState, id: &str, owner: &str) -> Result<bool, ApiError> {
    let allowed:bool=sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM artifacts a LEFT JOIN org_artifact_settings o ON a.org_id=o.org_id
        WHERE a.id=$1 AND a.owner_id=$2 AND a.kind='page' AND a.visibility='private'
        AND a.app_slug IS NOT NULL AND a.app_permission_tier IN ('app','full')
        AND a.app_install_scope='private' AND COALESCE(o.enabled,true))"
    ).bind(id).bind(owner).fetch_one(&state.db).await?;
    Ok(allowed && !crate::routes::share_links::subject_killed(&state.db, Some(id), None).await?)
}

pub(super) async fn install(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(input): Json<Install>,
) -> Result<Response, ApiError> {
    let who = match artifacts::caller(&state, &headers).await {
        Ok(c) => c,
        Err(e) => return Ok(e.into_response()),
    };
    if !input.reviewed_code || !available(&state, &id, &who.id).await? {
        return Ok(absent());
    }
    if secret().is_none() {
        return Ok(StatusCode::SERVICE_UNAVAILABLE.into_response());
    }
    let mut tx = state.db.begin().await?;
    let Some(current) = sqlx::query_scalar::<_, i32>(
        "SELECT current_version FROM artifacts WHERE id=$1 AND owner_id=$2 AND visibility='private'
         AND app_permission_tier IN ('app','full') AND app_install_scope='private'
         AND (org_id IS NULL OR org_id=$3) FOR UPDATE",
    )
    .bind(&id)
    .bind(&who.id)
    .bind(who.org_id.as_deref())
    .fetch_optional(&mut *tx)
    .await?
    else {
        return Ok(absent());
    };
    if current != input.expected_version {
        return Ok(fail(
            StatusCode::CONFLICT,
            "stale_version",
            "Review the latest version.",
        ));
    }
    let found=sqlx::query_scalar::<_,String>(
        "SELECT id FROM app_bundles WHERE id=$1 AND owner_id=$2 AND state='committed' AND entry='index.html' FOR SHARE"
    ).bind(&input.bundle_id).bind(&who.id).fetch_optional(&mut *tx).await?;
    if found.is_none() {
        return Ok(absent());
    }
    let version = current + 1;
    sqlx::query("DELETE FROM private_app_releases WHERE artifact_id=$1")
        .bind(&id)
        .execute(&mut *tx)
        .await?;
    sqlx::query("INSERT INTO private_app_releases(artifact_id,owner_id,version,bundle_id) VALUES($1,$2,$3,$4)")
        .bind(&id).bind(&who.id).bind(version).bind(&input.bundle_id).execute(&mut *tx).await?;
    let body = "Open this private app in your Allternit workspace.";
    sqlx::query("INSERT INTO artifact_versions(artifact_id,version,body,body_format,meta,size_bytes,sha256,author_id)
        VALUES($1,$2,$3,'private_app_bundle','{}'::jsonb,$4,$5,$6)")
        .bind(&id).bind(version).bind(body).bind(body.len() as i32).bind(hex::encode(Sha256::digest(body.as_bytes())))
        .bind(&who.id).execute(&mut *tx).await?;
    sqlx::query("UPDATE artifacts SET current_version=$2,app_pinned_version=$2,updated_at=now() WHERE id=$1")
        .bind(&id).bind(version).execute(&mut *tx).await?;
    tx.commit().await?;
    Ok(Json(json!({"artifact_id":id,"version":version})).into_response())
}

pub(super) async fn launch(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Response, ApiError> {
    let who = match artifacts::caller(&state, &headers).await {
        Ok(c) => c,
        Err(e) => return Ok(e.into_response()),
    };
    if secret().is_none() || !available(&state, &id, &who.id).await? {
        return Ok(absent());
    }
    let host = app_bundles::mint_host_id();
    let token = hex::encode(rand::random::<[u8; 32]>());
    let digest = hex::encode(Sha256::digest(token.as_bytes()));
    let mut tx = state.db.begin().await?;
    sqlx::query("DELETE FROM private_app_leases WHERE expires_at<=now()")
        .execute(&mut *tx)
        .await?;
    let Some((bundle,version))=sqlx::query_as::<_,(String,i32)>(
        "SELECT p.bundle_id,p.version FROM private_app_releases p
        JOIN artifacts a ON p.artifact_id=a.id AND a.app_pinned_version=p.version AND p.owner_id=a.owner_id
        WHERE a.id=$1 AND p.owner_id=$2 AND (a.org_id IS NULL OR a.org_id=$3)
        AND a.visibility='private' AND a.app_install_scope='private' FOR SHARE"
    ).bind(&id).bind(&who.id).bind(who.org_id.as_deref()).fetch_optional(&mut *tx).await? else{return Ok(absent())};
    sqlx::query(
        "INSERT INTO private_app_leases(host_id,path_digest,artifact_id,version,expires_at)
        VALUES($1,$2,$3,$4,now()+interval '30 minutes')",
    )
    .bind(&host)
    .bind(digest)
    .bind(&id)
    .bind(version)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok((
        [("cache-control", "private, no-store")],
        Json(json!({"host_id":host,"bundle_id":bundle,"token":token,"version":version})),
    )
        .into_response())
}

pub(super) async fn leased_file(
    state: &ApiState,
    host: &str,
    release: &str,
    token: &str,
    file: &str,
) -> Result<Option<(String, String, i64, String)>, ApiError> {
    if token.len() != 64 || file.starts_with("jobs/") || app_bundles::check_path(file).is_err() {
        return Ok(None);
    }
    let digest = hex::encode(Sha256::digest(token.as_bytes()));
    let row = sqlx::query_as::<_, (String, String, String, i64, String)>(
        "SELECT p.artifact_id,p.owner_id,f.sha256,f.size_bytes,f.mime FROM private_app_leases l
        JOIN private_app_releases p ON p.artifact_id=l.artifact_id AND p.version=l.version
        JOIN artifacts a ON a.id=p.artifact_id AND a.app_pinned_version=p.version
        JOIN app_bundles b ON b.id=p.bundle_id AND b.owner_id=p.owner_id AND b.state='committed'
        JOIN app_bundle_files f ON f.bundle_id=b.id
        WHERE l.host_id=$1 AND l.path_digest=$2 AND l.expires_at>now() AND b.id=$3 AND f.path=$4",
    )
    .bind(host)
    .bind(digest)
    .bind(release)
    .bind(file)
    .fetch_optional(&state.db)
    .await?;
    if let Some((id, owner, hash, size, mime)) = row {
        if available(state, &id, &owner).await? {
            return Ok(Some((id, hash, size, mime)));
        }
    }
    Ok(None)
}
