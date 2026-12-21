//! Reviewed native/CLI inputs for owner-only applications. No URLs are fetched here.
//! A share creates an immutable inbox record. It cannot start an arbitrary agent.
use super::*;
use base64::{engine::general_purpose::STANDARD, Engine};

const DESTINATIONS: &str = "SELECT a.id, COALESCE(a.app_name,a.title,'App'), a.app_slug, p.version
    FROM artifacts a JOIN private_app_releases p ON p.artifact_id=a.id AND p.owner_id=a.owner_id
    LEFT JOIN org_artifact_settings o ON o.org_id=a.org_id
    WHERE a.owner_id=$1 AND (a.org_id IS NULL OR a.org_id=$2) AND COALESCE(o.enabled,true)
    AND a.visibility='private' AND a.app_install_scope='private' AND a.app_permission_tier='full'
    AND a.app_slug IS NOT NULL AND p.grants ? 'context' AND p.grants ? 'storage'
    AND p.version=COALESCE((SELECT i.pinned_version FROM app_installs i WHERE i.user_id=a.owner_id
    AND i.app_kind='artifact' AND i.app_ref=a.id AND i.pinned),a.app_pinned_version)
    ORDER BY 2";

pub(super) async fn destinations(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
) -> Result<Json<Value>> {
    let who = caller(&state, &headers).await?;
    let mut apps = Vec::new();
    for (id, name, slug, version) in
        sqlx::query_as::<_, (String, String, String, i32)>(DESTINATIONS)
            .bind(&who.id)
            .bind(&who.org_id)
            .fetch_all(&state.db)
            .await?
    {
        if !crate::routes::share_links::subject_killed(&state.db, Some(&id), None).await? {
            apps.push(json!({"id":id,"name":name,"slug":slug,"version":version}));
        }
    }
    Ok(Json(json!({"apps":apps})))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Input {
    request: String,
    attachment: Option<Attachment>,
    version: i32,
    #[serde(default)]
    url: String,
    #[serde(default)]
    text: String,
    #[serde(default)]
    title: String,
    #[serde(default)]
    note: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Attachment {
    mime: String,
    data: String,
}
fn valid(input: &Input) -> bool {
    let key = &input.request;
    if key.len() != 36
        || !key.bytes().enumerate().all(|(i, b)| {
            if matches!(i, 8 | 13 | 18 | 23) {
                b == b'-'
            } else {
                b.is_ascii_hexdigit()
            }
        })
        || input.text.len() > 200000
        || input.title.len() > 180
        || input.note.len() > 3000
        || input.url.len() > 4096
    {
        return false;
    }
    if input.url.is_empty() {
        return !input.text.trim().is_empty() || input.attachment.is_some();
    }
    url::Url::parse(&input.url).is_ok_and(|u| {
        matches!(u.scheme(), "https" | "http")
            && u.username().is_empty()
            && u.password().is_none()
            && !u.query_pairs().any(|(k, _)| {
                matches!(
                    k.to_ascii_lowercase().as_str(),
                    "token"
                        | "key"
                        | "api_key"
                        | "auth"
                        | "signature"
                        | "access_token"
                        | "x-amz-signature"
                )
            })
    })
}
pub(super) async fn receive(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(input): Json<Input>,
) -> Result<Json<Value>> {
    if !valid(&input) {
        return Err(ArtifactError::bad_request("Review the link and text."));
    }
    let who = caller(&state, &headers).await?;
    let eligible = sqlx::query_as::<_, (String, String, String, i32)>(DESTINATIONS)
        .bind(&who.id)
        .bind(&who.org_id)
        .fetch_all(&state.db)
        .await?
        .into_iter()
        .any(|(app, _, _, v)| app == id && v == input.version);
    if !eligible || crate::routes::share_links::subject_killed(&state.db, Some(&id), None).await? {
        return Err(ArtifactError::not_found());
    }
    let request = input.request.to_ascii_lowercase();
    let key = format!("capture.v1.{request}");
    let mut record = json!({"id":request,"url":input.url,"text":input.text,"title":input.title,"note":input.note});
    let c = ctx(&state, &headers, &id).await?;
    if c.caller.id != who.id || c.access != Access::Owner {
        return Err(ArtifactError::not_found());
    }
    c.allowed().storage.map_err(deny)?;
    app_gate(&state.db, &c, AppMethod::Storage).await?;
    let mut parts = Vec::new();
    if let Some(file) = input.attachment {
        let invalid =
            || ArtifactError::bad_request("Choose a supported image, audio or video up to 10 MiB.");
        if !matches!(
            file.mime.as_str(),
            "image/jpeg"
                | "image/png"
                | "image/webp"
                | "image/heic"
                | "video/mp4"
                | "video/quicktime"
                | "video/webm"
                | "audio/mp4"
                | "audio/mpeg"
                | "audio/wav"
                | "audio/x-m4a"
        ) {
            return Err(invalid());
        }
        let raw = STANDARD.decode(file.data).map_err(|_| invalid())?;
        if raw.is_empty() || raw.len() > 10 * 1024 * 1024 {
            return Err(invalid());
        }
        let kind = if file.mime.starts_with("image/") {
            "Image"
        } else if file.mime.starts_with("audio/") {
            "Audio"
        } else {
            "Video"
        };
        record["kind"] = json!(kind);
        if input.title.trim().is_empty() {
            record["title"] = json!(kind);
        }
        record["media"] = json!({"type":file.mime,"size":raw.len(),"id":request});
        for (i, chunk) in raw.chunks(1536 * 1024).enumerate() {
            parts.push((
                format!("temporary.media.{request}.{i}"),
                STANDARD.encode(chunk),
            ));
        }
        parts.push((
            format!("temporary.media.{request}.ready"),
            raw.len().to_string(),
        ));
        record["digest"] = json!(hex::encode(Sha256::digest(&raw)));
    }
    let plan = voice_usage::plan_for_user(&state.db, &who.id).await?;
    let limit = user_files::caps_for_plan(&plan).total_bytes;
    let mut tx = state.db.begin().await?;
    sqlx::query("SELECT pg_advisory_xact_lock(hashtext($1))")
        .bind(&id)
        .execute(&mut *tx)
        .await?;
    let selected:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM artifacts a WHERE a.id=$1 AND a.owner_id=$2
        AND a.visibility='private' AND a.app_install_scope='private' AND a.app_permission_tier='full'
        AND COALESCE((SELECT i.pinned_version FROM app_installs i WHERE i.user_id=a.owner_id AND i.app_kind='artifact'
        AND i.app_ref=a.id AND i.pinned),a.app_pinned_version)=$3)")
        .bind(&id).bind(&who.id).bind(input.version).fetch_one(&mut *tx).await?;
    if !selected {
        return Err(ArtifactError::not_found());
    }
    use sha2::{Digest, Sha256};
    let marker = format!("capture-receipt.v1.{request}");
    let digest = hex::encode(Sha256::digest(record.to_string().as_bytes()));
    let old:Option<String>=sqlx::query_scalar("SELECT value FROM artifact_storage WHERE artifact_id=$1 AND scope='personal' AND user_id=$2 AND key=$3")
        .bind(&id).bind(&who.id).bind(&marker).fetch_optional(&mut *tx).await?;
    let receipt = Json(json!({"request":request,"status":"waiting_for_review"}));
    if let Some(value) = old {
        if value == digest {
            return Ok(receipt);
        }
        return Err(ArtifactError::coded(
            StatusCode::CONFLICT,
            "capture_changed",
            "Review the earlier share.",
        ));
    }
    parts.push((marker, digest));
    parts.push((key, record.to_string()));
    let bytes = parts
        .iter()
        .map(|(k, v)| rules::entry_bytes(k, v) as u64)
        .sum::<u64>();
    if user_files::locked_usage(&mut tx, &who.id)
        .await?
        .saturating_add(bytes)
        > limit
    {
        return Err(ArtifactError::coded(
            StatusCode::PAYLOAD_TOO_LARGE,
            "storage_full",
            "Free some account storage and retry.",
        ));
    }
    for (k, v) in parts {
        sqlx::query(
            "INSERT INTO artifact_storage (artifact_id,scope,user_id,key,value,bytes,updated_at)
            VALUES ($1,'personal',$2,$3,$4,$5,now())",
        )
        .bind(&id)
        .bind(&who.id)
        .bind(&k)
        .bind(&v)
        .bind(rules::entry_bytes(&k, &v) as i32)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    Ok(receipt)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reject_credential_bearing_links_and_empty_shares() {
        let mut input: Input = serde_json::from_value(json!({
            "request":"014a0278-fce6-40df-a2cc-7c0973779fb5",
            "version":1,
            "url":"https://example.org/"
        }))
        .unwrap();
        assert!(valid(&input));
        for value in [
            "",
            "javascript:alert(1)",
            "https://example.org/?token=secret",
            "https://name@example.org",
        ] {
            input.url = value.to_string();
            assert!(!valid(&input));
        }
    }
}
