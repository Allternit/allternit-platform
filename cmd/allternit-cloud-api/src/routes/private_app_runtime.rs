//! File access is a short-lived lease. API calls still use the existing
//! workspace runtime and never receive this lease as a login credential.
use super::*;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Install {
    bundle_id: String,
    expected_version: i32,
    reviewed_code: bool,
    #[serde(default)]
    grants: Vec<String>,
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
    // This grants access and moves the live version: a person's session only.
    if !who.is_person() {
        return Ok(artifacts::session_required().into_response());
    }
    if secret().is_none() {
        return Ok(StatusCode::SERVICE_UNAVAILABLE.into_response());
    }
    let mut tx = state.db.begin().await?;
    let Some((current, tier, snapshot, declared)) = sqlx::query_as::<_, (i32,String,Value,Value)>(
        "SELECT current_version,app_permission_tier,COALESCE(app_capability_snapshot,'{}'::jsonb),capabilities FROM artifacts WHERE id=$1 AND owner_id=$2 AND visibility='private'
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
    if !valid_grants(&input.grants, &tier, &snapshot, &declared) {
        return Ok(fail(
            StatusCode::FORBIDDEN,
            "invalid_release_access",
            "Review this release's capabilities again.",
        ));
    }
    let found=sqlx::query_scalar::<_,String>(
        "SELECT manifest_sha256 FROM app_bundles WHERE id=$1 AND owner_id=$2 AND state='committed' AND entry='index.html' FOR SHARE"
    ).bind(&input.bundle_id).bind(&who.id).fetch_optional(&mut *tx).await?;
    let Some(sha) = found else {
        return Ok(absent());
    };
    if input.grants.iter().any(|g| g == "context") {
        let Ok(store) = crate::services::r2::R2Client::from_env() else {
            return Ok(StatusCode::SERVICE_UNAVAILABLE.into_response());
        };
        let Ok(manifest) = crate::services::app_bundles::read_manifest(&store, &sha).await else {
            return Ok(StatusCode::SERVICE_UNAVAILABLE.into_response());
        };
        if manifest["tier"] != "full"
            || !["storage", "session", "context"]
                .iter()
                .all(|key| manifest["capabilities"][*key] == true)
        {
            return Ok(fail(
                StatusCode::FORBIDDEN,
                "invalid_release_access",
                "Review the bundle permissions.",
            ));
        }
    }
    let version = current + 1;
    let meta = json!({"release_version":version,"release_grants":input.grants});
    sqlx::query("INSERT INTO private_app_releases(artifact_id,owner_id,version,bundle_id,grants) VALUES($1,$2,$3,$4,$5)")
        .bind(&id).bind(&who.id).bind(version).bind(&input.bundle_id).bind(json!(input.grants)).execute(&mut *tx).await?;
    let body = "Open this private app in your Allternit workspace.";
    sqlx::query("INSERT INTO artifact_versions(artifact_id,version,body,body_format,meta,size_bytes,sha256,author_id,author_kind)
        VALUES($1,$2,$3,'private_app_bundle',$7,$4,$5,$6,'owner')")
        .bind(&id).bind(version).bind(body).bind(body.len() as i32).bind(hex::encode(Sha256::digest(body.as_bytes())))
        .bind(&who.id).bind(meta).execute(&mut *tx).await?;
    sqlx::query("UPDATE artifacts SET current_version=$2,app_pinned_version=$2,updated_at=now() WHERE id=$1")
        .bind(&id).bind(version).execute(&mut *tx).await?;
    tx.commit().await?;
    Ok(Json(json!({"artifact_id":id,"version":version})).into_response())
}

fn valid_grants(grants: &[String], tier: &str, snapshot: &Value, declared: &Value) -> bool {
    use artifacts::artifact_runtime::capability_set;
    let available = capability_set(snapshot);
    let current = capability_set(declared);
    grants.len() <= 64
        && grants.iter().all(|g| {
            if g == "context" {
                return tier == "full"
                    && ["storage", "session"]
                        .iter()
                        .all(|required| grants.iter().any(|grant| grant.as_str() == *required));
            }
            if g == "session"
                || g == "interpret_sheet"
                || (tier == "full" && matches!(g.as_str(), "computer" | "tasks"))
            {
                return true;
            }
            let eligible = matches!(g.as_str(), "ai" | "storage")
                || (tier == "full" && g.starts_with("connector:") && !g.contains('*'));
            eligible && current.contains(g) && available.contains(g)
        })
}

#[derive(Deserialize)]
pub(super) struct Launch {
    version: i32,
}

pub(super) async fn launch(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(expected): Json<Launch>,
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
    let Some((bundle,version,grants))=sqlx::query_as::<_,(String,i32,Value)>(
        "SELECT p.bundle_id,p.version,p.grants FROM private_app_releases p
        JOIN artifacts a ON p.artifact_id=a.id AND COALESCE((SELECT i.pinned_version FROM app_installs i WHERE i.user_id=p.owner_id AND i.app_kind='artifact' AND i.app_ref=p.artifact_id AND i.pinned),a.app_pinned_version)=p.version AND p.owner_id=a.owner_id
        WHERE a.id=$1 AND p.owner_id=$2 AND (a.org_id IS NULL OR a.org_id=$3)
        AND a.visibility='private' AND a.app_install_scope='private' FOR SHARE"
    ).bind(&id).bind(&who.id).bind(who.org_id.as_deref()).fetch_optional(&mut *tx).await? else{return Ok(absent())};
    if expected.version != version {
        return Ok(fail(
            StatusCode::CONFLICT,
            "release_changed",
            "Reload to review your selected version.",
        ));
    }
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
        Json(json!({"host_id":host,"bundle_id":bundle,"token":token,"version":version,"grants":grants})),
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
        JOIN artifacts a ON a.id=p.artifact_id AND COALESCE((SELECT i.pinned_version FROM app_installs i WHERE i.user_id=p.owner_id AND i.app_kind='artifact' AND i.app_ref=p.artifact_id AND i.pinned),a.app_pinned_version)=p.version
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

// A lease is never a session. Recheck owner, pin, scope and expiry before
// allowing the trusted host to perform operations on behalf of a live page.
#[derive(Deserialize)]
pub(super) struct Check {
    version: i32,
    host_id: String,
    grant: String,
}
pub(super) async fn check(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(input): Json<Check>,
) -> Result<Response, ApiError> {
    let who = match artifacts::caller(&state, &headers).await {
        Ok(c) => c,
        Err(e) => return Ok(e.into_response()),
    };
    if secret().is_none() || !available(&state, &id, &who.id).await? {
        return Ok(absent());
    }
    let allowed:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM private_app_releases p
      JOIN private_app_leases l ON l.artifact_id=p.artifact_id AND l.version=p.version
      JOIN artifacts a ON a.id=p.artifact_id AND a.owner_id=p.owner_id
      WHERE p.artifact_id=$1 AND p.owner_id=$2 AND p.version=$3 AND l.host_id=$4 AND l.expires_at>now()
      AND (a.org_id IS NULL OR a.org_id=$5) AND p.grants ? $6
      AND (a.app_permission_tier='full' OR ($6::text NOT IN ('computer','tasks','context') AND $6::text NOT LIKE 'connector:%'))
      AND COALESCE((SELECT i.pinned_version FROM app_installs i WHERE i.user_id=p.owner_id AND i.app_kind='artifact' AND i.app_ref=p.artifact_id AND i.pinned),a.app_pinned_version)=p.version)")
       .bind(id).bind(who.id).bind(input.version).bind(input.host_id).bind(who.org_id).bind(input.grant).fetch_one(&state.db).await?;
    if !allowed {
        return Ok(absent());
    }
    Ok(StatusCode::NO_CONTENT.into_response())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn grants_can_only_narrow_the_reviewed_declaration() {
        let caps = json!({"storage":true,"connectors":[{"connector":"docs","tools":["read"]}]});
        let context = ["storage".into(), "session".into(), "context".into()];
        assert!(valid_grants(&context, "full", &caps, &caps));
        assert!(!valid_grants(&context, "app", &caps, &caps));
        assert!(!valid_grants(&context[1..], "full", &caps, &caps));
        assert!(valid_grants(&["storage".into()], "app", &caps, &caps));
        assert!(!valid_grants(&["ai".into()], "full", &caps, &caps));
        assert!(!valid_grants(
            &["connector:docs/read".into()],
            "app",
            &caps,
            &caps
        ));
        assert!(!valid_grants(
            &["connector:docs/*".into()],
            "full",
            &caps,
            &caps
        ));
        assert!(valid_grants(
            &["connector:docs/read".into()],
            "full",
            &caps,
            &caps
        ));
        assert!(!valid_grants(
            &["storage".into()],
            "full",
            &caps,
            &json!({})
        ));
    }
}
