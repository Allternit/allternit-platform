use super::*;
use crate::routes::artifacts_v2 as artifacts;
use sha2::{Digest, Sha256};

#[path = "private_app_runtime.rs"]
mod private;
pub(super) fn routes() -> Router<Arc<ApiState>> {
    Router::new()
        .route(
            "/api/v2/artifacts/:id/bundle-private",
            post(private::install).layer(DefaultBodyLimit::max(16384)),
        )
        .route("/api/v2/artifacts/:id/bundle-check",post(private::check).layer(DefaultBodyLimit::max(2048)))
        .route("/api/v2/artifacts/:id/bundle-launch", post(private::launch))
        .route(
            "/api/v2/artifacts/:id/bundle",
            post(publish)
                .delete(revoke)
                .layer(DefaultBodyLimit::max(1024)),
        )
        .route("/__bundle/:host", get(current))
        .route("/__bundle/:host/r/:release/*path", get(file))
}

fn secret() -> Option<String> {
    std::env::var("ALLTERNIT_BUNDLE_EDGE_KEY")
        .ok()
        .filter(|s| s.len() >= 32 && s.bytes().all(|b| b.is_ascii_graphic()))
}
fn edge(headers: &HeaderMap, host: &str) -> bool {
    app_bundles::is_bundle_host_label(host)
        && secret().is_some_and(|key| {
            headers
                .get("x-bundle-edge")
                .is_some_and(|v| v.as_bytes() == key.as_bytes())
        })
}
fn absent() -> Response {
    StatusCode::NOT_FOUND.into_response()
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Publish {
    bundle_id: String,
    expected_version: i32,
    public_files: bool,
}

async fn publish(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(input): Json<Publish>,
) -> Result<Response, ApiError> {
    let who = match artifacts::caller(&state, &headers).await {
        Ok(c) => c,
        Err(e) => return Ok(e.into_response()),
    };
    let (row, _) = match artifacts::load_with_access(&state.db, &id, &who).await {
        Ok(pair) => pair,
        Err(e) => return Ok(e.into_response()),
    };
    if row.owner_id != who.id {
        return Ok(absent());
    }
    // This moves the live version, so a key or device can't do it in any mode.
    if !who.is_person() {
        return Ok(artifacts::session_required().into_response());
    }
    if secret().is_none() {
        return Ok(fail(
            StatusCode::SERVICE_UNAVAILABLE,
            "unavailable",
            "Bundle hosting is not configured.",
        ));
    }
    if !input.public_files
        || !artifacts::bundle_public(&state.db, &id)
            .await
            .unwrap_or(false)
    {
        return Ok(fail(
            StatusCode::FORBIDDEN,
            "public_files_required",
            "Only link-shared browser apps may publish static files.",
        ));
    }
    let Some(digest)=sqlx::query_scalar::<_,String>("SELECT manifest_sha256 FROM app_bundles WHERE id=$1 AND owner_id=$2 AND state='committed' AND manifest_sha256 IS NOT NULL AND entry='index.html'")
        .bind(&input.bundle_id).bind(&who.id).fetch_optional(&state.db).await? else{return Ok(absent())};
    let r2 = match store() {
        Ok(s) => s,
        Err(f) => return reply(f),
    };
    let manifest = match app_bundles::read_manifest(&r2, &digest).await {
        Ok(v) => v,
        Err(f) => return reply(f),
    };
    if manifest["tier"] != "browser"
        || ["jobs", "saves", "csp_connect"]
            .iter()
            .any(|k| manifest.get(*k).is_some())
    {
        return Ok(fail(
            StatusCode::UNPROCESSABLE_ENTITY,
            "unsupported",
            "Choose a static browser folder without jobs, remote connections or a save bridge.",
        ));
    }
    let mut tx = state.db.begin().await?;
    let Some(version)=sqlx::query_scalar::<_,i32>("SELECT current_version FROM artifacts WHERE id=$1 AND owner_id=$2 AND kind='page' AND visibility='link' AND app_permission_tier='browser' AND app_install_scope='link' AND app_pinned_version IS NOT NULL FOR UPDATE")
        .bind(&id).bind(&who.id).fetch_optional(&mut *tx).await? else{return Ok(absent())};
    if version != input.expected_version {
        return Ok(fail(
            StatusCode::CONFLICT,
            "stale_version",
            "Reload the app before publishing.",
        ));
    }
    // Do not hold the app row lock during a network read. Recheck the
    // immutable release and its ownership after that read.
    let still_committed=sqlx::query_scalar::<_,String>("SELECT manifest_sha256 FROM app_bundles WHERE id=$1 AND owner_id=$2 AND state='committed' AND manifest_sha256=$3 FOR SHARE")
        .bind(&input.bundle_id).bind(&who.id).bind(&digest).fetch_optional(&mut *tx).await?;
    if still_committed.is_none() {
        return Ok(absent());
    }
    let next = version + 1;
    let Some(host) = sqlx::query_scalar::<_, String>(
        "INSERT INTO app_bundle_hosts(host_id,artifact_id,owner_id,current_bundle_id,current_version)
         VALUES($1,$2,$3,$4,$5)
         ON CONFLICT(artifact_id) DO UPDATE SET current_bundle_id=excluded.current_bundle_id,
         current_version=excluded.current_version WHERE app_bundle_hosts.owner_id=excluded.owner_id
         AND app_bundle_hosts.revoked_at IS NULL RETURNING host_id"
    ).bind(app_bundles::mint_host_id()).bind(&id).bind(&who.id).bind(&input.bundle_id)
        .bind(next).fetch_optional(&mut *tx).await? else { return Ok(absent()) };
    sqlx::query(
        "INSERT INTO app_bundle_releases(host_id,bundle_id) VALUES($1,$2) ON CONFLICT DO NOTHING",
    )
    .bind(&host)
    .bind(&input.bundle_id)
    .execute(&mut *tx)
    .await?;
    let body = app_bundles::canonical_json(&manifest);
    if hex::encode(Sha256::digest(body.as_bytes())) != digest {
        return Ok(StatusCode::BAD_GATEWAY.into_response());
    }
    let meta = json!({"bundle_id":input.bundle_id,"host_id":host});
    sqlx::query("INSERT INTO artifact_versions(artifact_id,version,body,body_format,meta,size_bytes,sha256,author_id,author_kind) VALUES($1,$2,$3,'app_bundle',$4,$5,$6,$7,'owner')")
        .bind(&id).bind(next).bind(&body).bind(meta).bind(body.len() as i32).bind(hex::encode(Sha256::digest(body.as_bytes()))).bind(&who.id).execute(&mut *tx).await?;
    sqlx::query("UPDATE artifacts SET current_version=$2,app_pinned_version=$2,updated_at=now() WHERE id=$1").bind(&id).bind(next).execute(&mut *tx).await?;
    tx.commit().await?;
    Ok(Json(json!({"artifact_id":id,"version":next,"host_id":host})).into_response())
}

async fn revoke(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Response, ApiError> {
    let who = match artifacts::caller(&state, &headers).await {
        Ok(c) => c,
        Err(e) => return Ok(e.into_response()),
    };
    // Takes the app's files offline.
    if !who.is_person() {
        return Ok(artifacts::session_required().into_response());
    }
    let mut tx = state.db.begin().await?;
    sqlx::query("DELETE FROM private_app_releases WHERE artifact_id=$1 AND owner_id=$2")
        .bind(&id)
        .bind(&who.id)
        .execute(&mut *tx)
        .await?;
    sqlx::query("DELETE FROM app_bundle_hosts h USING artifacts a WHERE h.artifact_id=a.id AND a.id=$1 AND h.owner_id=$2 AND a.owner_id=$2")
        .bind(id).bind(who.id).execute(&mut *tx).await?;
    tx.commit().await?;
    Ok(Json(json!({"revoked":true})).into_response())
}

async fn current(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    Path(host): Path<String>,
) -> Result<Response, ApiError> {
    if !edge(&headers, &host) {
        return Ok(absent());
    }
    let Some((id,release))=sqlx::query_as::<_,(String,String)>("SELECT h.artifact_id,h.current_bundle_id FROM app_bundle_hosts h JOIN artifacts a ON a.id=h.artifact_id AND a.owner_id=h.owner_id JOIN app_bundles b ON b.id=h.current_bundle_id AND b.state='committed' WHERE h.host_id=$1 AND h.revoked_at IS NULL")
        .bind(host).fetch_optional(&state.db).await? else{return Ok(absent())};
    if !artifacts::bundle_public(&state.db, &id)
        .await
        .unwrap_or(false)
    {
        return Ok(absent());
    }
    Ok(Json(json!({"release":release})).into_response())
}

fn range(raw: &str, len: usize) -> Option<(usize, usize)> {
    let (left, right) = raw.strip_prefix("bytes=")?.split_once('-')?;
    if len == 0 {
        return None;
    }
    let parse = |s: &str| {
        if s.bytes().all(|v| v.is_ascii_digit()) {
            s.parse::<usize>().ok()
        } else {
            None
        }
    };
    if left.is_empty() {
        let count = parse(right)?;
        return (count > 0).then_some((len.saturating_sub(count), len - 1));
    }
    let start = parse(left)?;
    let end = if right.is_empty() {
        len - 1
    } else {
        parse(right)?.min(len - 1)
    };
    (start <= end).then_some((start, end))
}

async fn file(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    Path((host, release, path)): Path<(String, String, String)>,
) -> Result<Response, ApiError> {
    if !edge(&headers, &host) {
        return Ok(absent());
    }
    let (_, hash, size, mime) =
        if let Some(token) = headers.get("x-bundle-lease") {
            let Some(leased) = private::leased_file(&state, &host, &release, token.to_str().unwrap_or_default(), &path).await? else {
                return Ok(absent());
            };
            leased
        } else {
            if app_bundles::check_path(&path).is_err() || path.starts_with("jobs/") {
                return Ok(absent());
            }
            let Some((id, hash, size, mime)) = sqlx::query_as::<_, (String, String, i64, String)>(
                "SELECT a.id,f.sha256,f.size_bytes,f.mime FROM app_bundle_hosts h
         JOIN artifacts a ON a.id=h.artifact_id AND a.owner_id=h.owner_id
         JOIN app_bundle_releases r ON r.host_id=h.host_id
         JOIN app_bundles b ON b.id=r.bundle_id AND b.owner_id=h.owner_id AND b.state='committed'
         JOIN app_bundle_files f ON f.bundle_id=b.id
         WHERE h.host_id=$1 AND h.revoked_at IS NULL AND b.id=$2 AND f.path=$3",
            )
            .bind(host)
            .bind(release)
            .bind(&path)
            .fetch_optional(&state.db)
            .await?
            else {
                return Ok(absent());
            };
            if !artifacts::bundle_public(&state.db, &id)
                .await
                .unwrap_or(false)
            {
                return Ok(absent());
            }
            (id, hash, size, mime)
        };
    let tag = format!("\"{hash}\"");
    if headers
        .get("if-none-match")
        .is_some_and(|h| h.as_bytes() == tag.as_bytes())
    {
        return Ok((StatusCode::NOT_MODIFIED, [("etag", tag)]).into_response());
    }
    let size = size as usize;
    let part = if let Some(raw) = headers.get("range") {
        let Some(span) = raw.to_str().ok().and_then(|s| range(s, size)) else {
            return Ok((
                StatusCode::RANGE_NOT_SATISFIABLE,
                [("content-range", format!("bytes */{size}"))],
            )
                .into_response());
        };
        Some(span)
    } else {
        None
    };
    let r2 = match store() {
        Ok(s) => s,
        Err(f) => return reply(f),
    };
    let Ok(Some(bytes)) = r2
        .get_bounded(
            crate::services::user_files::BUCKET,
            &app_bundles::blob_key(&hash),
            size,
        )
        .await
    else {
        return Ok(StatusCode::BAD_GATEWAY.into_response());
    };
    if bytes.len() != size || hex::encode(Sha256::digest(&bytes)) != hash {
        return Ok(StatusCode::BAD_GATEWAY.into_response());
    }
    let mut payload = bytes::Bytes::from(bytes);
    let mut response = if let Some((start, end)) = part {
        payload = payload.slice(start..=end);
        (
            StatusCode::PARTIAL_CONTENT,
            [("content-range", format!("bytes {start}-{end}/{size}"))],
            payload,
        )
            .into_response()
    } else {
        payload.into_response()
    };
    for (name, value) in [
        ("etag", tag.as_str()),
        ("content-type", &mime),
        ("accept-ranges", "bytes"),
        ("cache-control", "no-store"),
        ("content-disposition", "attachment"),
        ("content-security-policy", "default-src 'none'; sandbox"),
        ("x-content-type-options", "nosniff"),
    ] {
        if let Ok(v) = value.parse() {
            response.headers_mut().insert(name, v);
        }
    }
    Ok(response)
}

#[cfg(test)]
mod tests {
    use super::range;
    #[test]
    fn bundle_byte_ranges() {
        assert_eq!(range("bytes=0-2", 4), Some((0, 2)));
        assert_eq!(range("bytes=-2", 4), Some((2, 3)));
        assert_eq!(range("bytes=3-", 4), Some((3, 3)));
        assert_eq!(range("bytes=0-99", 4), Some((0, 3)));
        for bad in [
            "bytes=1-0",
            "bytes=4-",
            "bytes=0-1,2-3",
            "bytes=-0",
            "items=0-1",
        ] {
            assert_eq!(range(bad, 4), None)
        }
        assert_eq!(range("bytes=0-", 0), None);
    }
}
