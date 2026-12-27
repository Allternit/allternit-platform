//! Owner controls only. No DNS writes, provider tokens or tenant content here.
use super::*;

pub(super) fn valid(host: &str) -> bool {
    let Some((_, suffix)) = host.rsplit_once('.') else {
        return false;
    };
    host.len() <= 230
        && suffix.len() >= 2
        && suffix.bytes().all(|b| b.is_ascii_lowercase())
        && host.split('.').all(|p| {
            !p.is_empty()
                && p.len() <= 63
                && !p.starts_with('-')
                && !p.ends_with('-')
                && !p.starts_with("xn--")
                && p.bytes()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
        })
        && ![
            "allternit.com",
            "allternitusercontent.com",
            "workers.dev",
            "pages.dev",
            "localhost",
            "local",
            "internal",
            "invalid",
            "test",
            "example",
            "onion",
            "home.arpa",
        ]
        .iter()
        .any(|base| host == *base || host.ends_with(&format!(".{base}")))
}

fn target() -> Option<String> {
    std::env::var("ALLTERNIT_SITE_CNAME").ok().filter(|s| {
        s.strip_suffix(".allternitusercontent.com")
            .is_some_and(|name| {
                name.starts_with("site-") && valid(&format!("{name}.net")) && !name.contains('.')
            })
    })
}

pub(super) async fn list(
    State(state): State<Arc<ApiState>>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Result<Json<Value>> {
    let who = caller(&state, &headers).await?;
    let mut tx = snapshot(&state.db).await?;
    let (app, site) = owned(&mut tx, &id, &who, false).await?;
    let ready = site.enabled && eligible(&mut tx, &app, &site).await?;
    let domains=sqlx::query_scalar::<_, Value>("SELECT jsonb_build_object(
        'id',id,'hostname',hostname,'txt_name','_allternit.'||hostname,'txt_value','allternit='||proof::text,
        'status',CASE WHEN phase='active' AND (valid_until<=now() OR NOT $2) THEN 'paused' ELSE phase END,
        'checked_at',checked_at) FROM hosted_site_domains WHERE artifact_id=$1 ORDER BY hostname")
        .bind(&id).bind(ready).fetch_all(&mut *tx).await?;
    let mut usage=sqlx::query_scalar::<_,Value>("SELECT jsonb_build_object(
        'reads',coalesce((SELECT reads FROM hosted_site_reads WHERE artifact_id=$1 AND day=(now() AT TIME ZONE 'UTC')::date),0),
        'html_bytes',coalesce((SELECT octet_length(body) FROM artifact_versions WHERE artifact_id=$1 AND version=$2),0))")
        .bind(&id).bind(app.version).fetch_one(&mut *tx).await?;
    if ready && site.workspace_id.is_some() {
        usage["service"]=sqlx::query_scalar::<_,Value>("SELECT jsonb_build_object(
            'media_bytes',coalesce((SELECT sum(received) FROM svc_media WHERE artifact_id=$1 AND state='ready'),0),
            'analysis_today',(SELECT CASE WHEN usage_day=(now() AT TIME ZONE 'UTC')::date THEN used ELSE 0 END
                FROM svc_brains WHERE artifact_id=$1 AND enabled AND granted_by=$2))")
            .bind(&site.form_artifact_id).bind(&who.id).fetch_one(&mut *tx).await?;
    }
    tx.commit().await?;
    Ok(Json(
        json!({"usage":usage,"domains":domains,"target":target(),"ready":ready,"host":site.host}),
    ))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Connect {
    hostname: String,
}

pub(super) async fn connect(
    State(state): State<Arc<ApiState>>,
    Path(id): Path<String>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Json<Value>> {
    let who = caller(&state, &headers).await?;
    let data: Connect = parse_json(&body)?;
    let hostname = data.hostname.trim().to_ascii_lowercase();
    if !valid(&hostname) {
        return Err(ArtifactError::unprocessable(
            "domain_invalid",
            "Enter an exact public hostname without a path or wildcard.",
        ));
    }
    let mut tx = state.db.begin().await?;
    let (app, site) = owned(&mut tx, &id, &who, true).await?;
    if !site.enabled || !eligible(&mut tx, &app, &site).await? {
        return Err(invalid());
    }
    if target().is_none() {
        return Err(ArtifactError::coded(
            StatusCode::SERVICE_UNAVAILABLE,
            "domains_off",
            "Custom domain provisioning is off.",
        ));
    }
    let inserted = sqlx::query(
        "INSERT INTO hosted_site_domains(id,artifact_id,hostname,proof)
       SELECT $1,$2,$3,$4 WHERE (SELECT count(*) FROM hosted_site_domains WHERE artifact_id=$2)<5
       ON CONFLICT (artifact_id,hostname) DO NOTHING",
    )
    .bind(uuid::Uuid::new_v4())
    .bind(&id)
    .bind(hostname)
    .bind(uuid::Uuid::new_v4())
    .execute(&mut *tx)
    .await?;
    if inserted.rows_affected() != 1 {
        return Err(ArtifactError::coded(
            StatusCode::CONFLICT,
            "domain_limit",
            "Already added or five domains connected.",
        ));
    }
    tx.commit().await?;
    Ok(Json(json!({"pending":true})))
}

pub(super) async fn disconnect(
    State(state): State<Arc<ApiState>>,
    Path((id, key)): Path<(String, String)>,
    headers: HeaderMap,
) -> Result<Json<Value>> {
    let who = caller(&state, &headers).await?;
    let mut tx = state.db.begin().await?;
    owned(&mut tx, &id, &who, true).await?;
    // The random binding ID prevents a delayed request removing a replacement.
    let gone = sqlx::query("DELETE FROM hosted_site_domains WHERE artifact_id=$1 AND id::text=$2")
        .bind(&id)
        .bind(key)
        .execute(&mut *tx)
        .await?;
    if gone.rows_affected() != 1 {
        return Err(ArtifactError::not_found());
    }
    tx.commit().await?;
    Ok(Json(json!({"removed":true})))
}

#[test]
fn exact_public_names_only() {
    assert!(valid("www.studio-example.org"));
    for name in [
        "*.a.com",
        "allternit.com",
        "a.allternitusercontent.com",
        "a.test",
        "a..org",
        "-x.net",
        "x.net/",
        "127.0.0.1",
        "[::1]",
        "a.net:443",
        "https://a.net",
        "a.net.",
        "a.b%2fc.com",
    ] {
        assert!(!valid(name), "{name}");
    }
}

// Count successful HTML reads, including bots. Never queue database work
// behind a customer request or collect browser identifiers.
pub(super) fn record_read(pool: &PgPool, id: String) {
    let Some(mut conn) = pool.try_acquire() else {
        return;
    };
    tokio::spawn(async move {
        let write=sqlx::query("INSERT INTO hosted_site_reads(artifact_id,day,reads)
            VALUES ($1,(now() AT TIME ZONE 'UTC')::date,1)
            ON CONFLICT (artifact_id) DO UPDATE SET day=excluded.day,
            reads=CASE WHEN hosted_site_reads.day=excluded.day THEN hosted_site_reads.reads+1 ELSE 1 END")
            .bind(id).execute(&mut *conn);
        let _ = tokio::time::timeout(std::time::Duration::from_millis(120), write).await;
    });
}
