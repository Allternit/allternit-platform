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

fn person(who: &Caller) -> Result<()> {
    if who.is_person() {
        return Ok(());
    }
    Err(ArtifactError::coded(
        StatusCode::FORBIDDEN,
        "session_required",
        "Sign in to Allternit to change this.",
    ))
}

// `None` means the lookup failed or the answer is not usable.
async fn doh(name: &str, kind: &str) -> Option<Value> {
    // The network edge: tests never leave the process.
    if cfg!(test) {
        return None;
    }
    let url = url::Url::parse_with_params(
        "https://cloudflare-dns.com/dns-query",
        &[("name", name), ("type", kind)],
    )
    .ok()?;
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(4))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .ok()?;
    let mut response = client
        .get(url)
        .header(header::ACCEPT, "application/dns-json")
        .send()
        .await
        .ok()?;
    if response.status() != StatusCode::OK {
        return None;
    }
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.ok()? {
        if body.len() + chunk.len() > 65536 {
            return None;
        }
        body.extend_from_slice(&chunk);
    }
    serde_json::from_slice(&body).ok()
}

// Records of one type at exactly this name. NXDOMAIN (3) is a definite "none".
fn answers(data: &Value, name: &str, kind: u64) -> Option<Vec<String>> {
    if !matches!(data["Status"].as_u64(), Some(0 | 3)) || data["TC"].as_bool() == Some(true) {
        return None;
    }
    Some(
        data["Answer"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|r| {
                r["type"].as_u64() == Some(kind)
                    && r["name"]
                        .as_str()
                        .is_some_and(|n| n.trim_end_matches('.').eq_ignore_ascii_case(name))
            })
            .filter_map(|r| r["data"].as_str().map(str::to_string))
            .collect(),
    )
}

// Same exactness as reconcile.py verified(): one account proof and it is ours.
fn txt_state(data: Option<&Value>, host: &str, proof: &str) -> &'static str {
    let Some(mut values) = data.and_then(|d| answers(d, &format!("_allternit.{host}"), 16)) else {
        return "unknown";
    };
    values.retain(|v| v.starts_with("\"allternit="));
    values.sort();
    values.dedup();
    match values.as_slice() {
        [] => "missing",
        [one] if *one == format!("\"allternit={proof}\"") => "found",
        _ => "wrong",
    }
}

fn cname_state(data: Option<&Value>, host: &str, target: &str) -> &'static str {
    match data.and_then(|d| answers(d, host, 5)) {
        None => "unknown",
        Some(values)
            if values
                .iter()
                .any(|v| v.trim_end_matches('.').eq_ignore_ascii_case(target)) =>
        {
            "found"
        }
        Some(_) => "missing",
    }
}

/// Advisory DNS look for the owner. Only `check_requested_at` is written;
/// the reconciler alone decides phase, claim and lease.
pub(super) async fn check(
    State(state): State<Arc<ApiState>>,
    Path((id, key)): Path<(String, String)>,
    headers: HeaderMap,
) -> Result<Json<Value>> {
    let who = caller(&state, &headers).await?;
    // Statements autocommit, and the connection goes back before any DNS call.
    let mut db = state.db.acquire().await?;
    owned(&mut db, &id, &who, false).await?;
    let claimed = sqlx::query_as::<_, (String, String, Value)>(
        "UPDATE hosted_site_domains SET check_requested_at=now()
         WHERE artifact_id=$1 AND id::text=$2
           AND (check_requested_at IS NULL OR check_requested_at<=now()-interval '20 seconds')
         RETURNING hostname, proof::text, to_jsonb(check_requested_at)",
    )
    .bind(&id)
    .bind(&key)
    .fetch_optional(&mut *db)
    .await?;
    let Some((host, proof, checked_at)) = claimed else {
        let exists =
            sqlx::query("SELECT 1 FROM hosted_site_domains WHERE artifact_id=$1 AND id::text=$2")
                .bind(&id)
                .bind(&key)
                .fetch_optional(&mut *db)
                .await?;
        return Err(match exists {
            Some(_) => ArtifactError::coded(
                StatusCode::TOO_MANY_REQUESTS,
                "check_too_soon",
                "Wait a few seconds before checking again.",
            ),
            None => ArtifactError::not_found(),
        });
    };
    drop(db);

    let (mut txt, mut cname) = ("unknown", "unknown");
    if valid(&host) {
        let proof_name = format!("_allternit.{host}");
        let target = target();
        let (txt_data, cname_data) = tokio::join!(doh(&proof_name, "TXT"), async {
            match target {
                Some(_) => doh(&host, "CNAME").await,
                None => None,
            }
        });
        txt = txt_state(txt_data.as_ref(), &host, &proof);
        if let Some(target) = &target {
            cname = cname_state(cname_data.as_ref(), &host, target);
        }
    }

    let mut tx = snapshot(&state.db).await?;
    let (app, site) = owned(&mut tx, &id, &who, false).await?;
    let ready = site.enabled && eligible(&mut tx, &app, &site).await?;
    let status = sqlx::query_scalar::<_, String>(
        "SELECT CASE WHEN phase='active' AND (valid_until<=now() OR NOT $3) THEN 'paused' ELSE phase END
         FROM hosted_site_domains WHERE artifact_id=$1 AND id::text=$2",
    )
    .bind(&id)
    .bind(&key)
    .bind(ready)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(ArtifactError::not_found)?;
    tx.commit().await?;
    Ok(Json(
        json!({"txt":txt,"cname":cname,"status":status,"checked_at":checked_at}),
    ))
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
    person(&who)?;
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
    person(&who)?;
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

#[test]
fn dns_answers_are_exact() {
    let reply = |name: &str, kind: u64, data: &str| json!({"Status":0,"Answer":[{"name":name,"type":kind,"data":data}]});
    let txt = reply("_allternit.store.org.", 16, "\"allternit=abc\"");
    assert_eq!(txt_state(Some(&txt), "store.org", "abc"), "found");
    assert_eq!(txt_state(Some(&txt), "store.org", "a"), "wrong");
    assert_eq!(txt_state(Some(&txt), "other.org", "abc"), "missing");
    assert_eq!(
        txt_state(Some(&json!({"Status":2})), "store.org", "abc"),
        "unknown"
    );
    assert_eq!(txt_state(None, "store.org", "abc"), "unknown");
    let cname = reply("www.store.org.", 5, "site-edge.allternitusercontent.com.");
    let target = "site-edge.allternitusercontent.com";
    assert_eq!(cname_state(Some(&cname), "www.store.org", target), "found");
    assert_eq!(
        cname_state(
            Some(&cname),
            "www.store.org",
            "site-x.allternitusercontent.com"
        ),
        "missing"
    );
    assert_eq!(
        cname_state(Some(&json!({"Status":3})), "www.store.org", target),
        "missing"
    );
    assert_eq!(cname_state(None, "www.store.org", target), "unknown");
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
