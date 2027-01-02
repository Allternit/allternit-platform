//! Owner-configured, write-only forms. Never return artifact content or a
//! submission to an unauthenticated caller. Destinations are provisioned separately.
use super::*;
use crate::routes::delivery::public_track::{check_limit, client_ip};
use serde::Serialize;
use std::collections::{BTreeMap, HashSet};

pub(super) fn routes() -> Router<Arc<ApiState>> {
    Router::new()
        .route("/api/v2/artifacts/:id/forms", get(inbox).put(configure))
        .route(
            "/api/v2/artifacts/:id/forms/:receipt",
            axum::routing::delete(erase),
        )
        .route("/api/v2/public/forms/:handle", get(show).post(submit))
        .route("/api/v2/public/forms/:handle/media/:file", get(media))
        .layer(DefaultBodyLimit::max(32768))
        .layer(axum::middleware::map_response(
            |mut r: Response| async move {
                r.headers_mut().insert(
                    header::CACHE_CONTROL,
                    HeaderValue::from_static("private, no-store"),
                );
                r.headers_mut().insert(
                    "x-content-type-options",
                    HeaderValue::from_static("nosniff"),
                );
                r
            },
        ))
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Spec {
    title: String,
    intro: String,
    forms: Vec<Form>,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Form {
    key: String,
    label: String,
    fields: Vec<Field>,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Field {
    key: String,
    label: String,
    kind: String,
    required: bool,
    #[serde(default)]
    choices: Vec<String>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Settings {
    enabled: bool,
    revision: i64,
    spec: Spec,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Submission {
    form: String,
    request_id: uuid::Uuid,
    revision: i64,
    answers: BTreeMap<String, String>,
}
fn invalid() -> ArtifactError {
    ArtifactError::bad_request("Check the form fields and try again.")
}
fn text_ok(v: &str, n: usize) -> bool {
    !v.trim().is_empty() && v.chars().count() <= n && !v.chars().any(char::is_control)
}
fn key_ok(k: &str) -> bool {
    (1..=36).contains(&k.len())
        && k.starts_with(|c: char| c.is_ascii_lowercase())
        && k.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
        && !matches!(k, "constructor" | "prototype")
}
fn validate(spec: &Spec) -> Result<()> {
    let mut keys = HashSet::new();
    if !text_ok(&spec.title, 80)
        || !text_ok(&spec.intro, 450)
        || !(1..=8).contains(&spec.forms.len())
    {
        return Err(invalid());
    }
    for f in &spec.forms {
        if !keys.insert(&f.key)
            || !key_ok(&f.key)
            || !text_ok(&f.label, 80)
            || !(1..=30).contains(&f.fields.len())
            || !f.fields.iter().any(|x| x.required)
        {
            return Err(invalid());
        }
        let mut fields = HashSet::new();
        for x in &f.fields {
            if !fields.insert(&x.key)
                || !key_ok(&x.key)
                || !text_ok(&x.label, 100)
                || !matches!(
                    x.kind.as_str(),
                    "text" | "textarea" | "tel" | "date" | "email" | "select"
                )
                || x.choices.len() > 30
                || x.choices.iter().any(|v| !text_ok(v, 90))
                || (x.kind == "select") == x.choices.is_empty()
            {
                return Err(invalid());
            }
        }
    }
    Ok(())
}
fn answers(spec: &Spec, b: &Submission) -> Result<Value> {
    let f = spec
        .forms
        .iter()
        .find(|f| f.key == b.form)
        .ok_or_else(invalid)?;
    if b.answers
        .keys()
        .any(|k| !f.fields.iter().any(|x| &x.key == k))
    {
        return Err(invalid());
    }
    let mut out = json!({});
    for field in &f.fields {
        let v = b
            .answers
            .get(&field.key)
            .map(String::as_str)
            .unwrap_or("")
            .trim();
        if v.is_empty() && !field.required {
            continue;
        }
        let valid = match field.kind.as_str() {
            "select" => field.choices.iter().any(|c| c == v),
            "email" => {
                v.split_once('@')
                    .is_some_and(|(a, b)| !a.is_empty() && b.contains('.') && !b.contains('@'))
                    && !v.contains(char::is_whitespace)
            }
            "tel" => {
                (7..=15).contains(&v.bytes().filter(u8::is_ascii_digit).count())
                    && v.bytes()
                        .all(|b| b.is_ascii_digit() || b"+() .-".contains(&b))
            }
            "date" => chrono::NaiveDate::parse_from_str(v, "%Y-%m-%d").is_ok(),
            _ => true,
        };
        if !valid
            || !text_ok(
                &v.replace(['\n', '\r'], " "),
                if field.kind == "textarea" { 1800 } else { 240 },
            )
            || field.kind != "textarea" && v.contains(['\n', '\r'])
        {
            return Err(invalid());
        }
        out[&field.key] = json!(v);
    }
    Ok(out)
}
async fn owner(state: &ApiState, h: &HeaderMap, id: &str) -> Result<ArtifactRow> {
    let who = caller(state, h).await?;
    let (row, access) = load_with_access(&state.db, id, &who).await?;
    require(access, Access::Owner, "Manage public forms")?;
    Ok(row)
}
async fn allowed(state: &ApiState, row: &ArtifactRow) -> Result<()> {
    let org = settings_for(&state.db, row.org_id.as_deref()).await?;
    let row = with_live_capabilities(&state.db, row.clone()).await?;
    if org.as_ref().is_some_and(|s| !s.enabled)
        || !policy(&row.subject(), org.as_ref()).link_allowed
        || crate::routes::share_links::subject_killed(&state.db, Some(&row.id), None).await?
    {
        return Err(ArtifactError::not_found());
    }
    Ok(())
}
async fn inbox(
    State(state): State<Arc<ApiState>>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Result<Json<Value>> {
    owner(&state, &headers, &id).await?;
    let config:Option<Value>=sqlx::query_scalar("SELECT jsonb_build_object('enabled',enabled,'revision',revision,'handle',handle,'spec',spec) FROM hosted_forms WHERE artifact_id=$1 AND NOT managed").bind(&id).fetch_optional(&state.db).await?;
    let replies:Vec<Value>=sqlx::query_scalar("SELECT jsonb_build_object('receipt',receipt,'form',form_key,'answers',answers,'created_at',created_at) FROM hosted_form_receipts WHERE artifact_id=$1 AND answers IS NOT NULL ORDER BY created_at DESC LIMIT 100").bind(&id).fetch_all(&state.db).await?;
    Ok(Json(json!({"config":config,"replies":replies})))
}
async fn erase(
    State(state): State<Arc<ApiState>>,
    Path((id, receipt)): Path<(String, String)>,
    headers: HeaderMap,
) -> Result<Json<Value>> {
    owner(&state, &headers, &id).await?;
    sqlx::query("UPDATE hosted_form_receipts SET answers=NULL WHERE artifact_id=$1 AND receipt=$2")
        .bind(id)
        .bind(receipt)
        .execute(&state.db)
        .await?;
    Ok(Json(json!({"deleted":true})))
}
async fn configure(
    State(state): State<Arc<ApiState>>,
    Path(id): Path<String>,
    headers: HeaderMap,
    Json(s): Json<Settings>,
) -> Result<Json<Value>> {
    let row = owner(&state, &headers, &id).await?;
    if s.enabled {
        allowed(&state, &row).await?;
    }
    validate(&s.spec)?;
    let slug = fetch_app(&state.db, &id)
        .await?
        .app_slug
        .ok_or_else(invalid)?;
    let spec = json!(s.spec);
    let updated = if s.revision == 0 {
        sqlx::query("INSERT INTO hosted_forms(artifact_id,handle,enabled,spec) VALUES($1,$2,$3,$4) ON CONFLICT DO NOTHING").bind(&id).bind(slug).bind(s.enabled).bind(spec).execute(&state.db).await?
    } else {
        sqlx::query("UPDATE hosted_forms SET enabled=$2,spec=$3,revision=revision+1 WHERE artifact_id=$1 AND NOT managed AND revision=$4").bind(&id).bind(s.enabled).bind(spec).bind(s.revision).execute(&state.db).await?
    };
    if updated.rows_affected() != 1 {
        return Err(stale());
    }
    Ok(Json(json!({"saved":true})))
}
fn stale() -> ArtifactError {
    ArtifactError::coded(
        StatusCode::CONFLICT,
        "stale_form",
        "Refresh the form and try again.",
    )
}
#[derive(FromRow)]
struct Published {
    artifact_id: String,
    revision: i64,
    spec: Value,
    destination: Option<Value>,
    logo: bool,
    cover: bool,
}
async fn published(state: &ApiState, handle: &str) -> Result<Published> {
    let p=sqlx::query_as::<_,Published>("SELECT f.artifact_id,f.revision,f.spec,f.destination,f.logo_png IS NOT NULL AS logo,f.cover_jpeg IS NOT NULL AS cover FROM hosted_forms f JOIN artifacts a ON a.id=f.artifact_id WHERE f.handle=$1 AND enabled AND (f.managed OR (a.app_slug=f.handle AND a.app_pinned_version IS NOT NULL))").bind(handle).fetch_optional(&state.db).await?.ok_or_else(ArtifactError::not_found)?;
    let row = fetch_row(&state.db, &p.artifact_id)
        .await?
        .ok_or_else(ArtifactError::not_found)?;
    allowed(state, &row).await?;
    Ok(p)
}
async fn show(
    State(state): State<Arc<ApiState>>,
    Path(handle): Path<String>,
) -> Result<Json<Value>> {
    let p = published(&state, &handle).await?;
    let service:Option<Value>=sqlx::query_scalar("SELECT config->'public' FROM svc_config WHERE artifact_id=$1 AND enabled AND config ? 'public'").bind(&p.artifact_id).fetch_optional(&state.db).await?;
    Ok(Json(
        json!({"spec":p.spec,"revision":p.revision,"logo":p.logo,"cover":p.cover,"service":service}),
    ))
}
async fn media(
    State(state): State<Arc<ApiState>>,
    Path((handle, file)): Path<(String, String)>,
) -> Result<Response> {
    let p = published(&state, &handle).await?;
    let (logo, mime) = match file.as_str() {
        "logo" => (true, "image/png"),
        "cover" => (false, "image/jpeg"),
        _ => return Err(ArtifactError::not_found()),
    };
    let bytes:Option<Vec<u8>>=sqlx::query_scalar("SELECT CASE WHEN $2 THEN logo_png ELSE cover_jpeg END FROM hosted_forms WHERE artifact_id=$1 AND enabled").bind(p.artifact_id).bind(logo).fetch_optional(&state.db).await?.flatten();
    Ok((
        [(header::CONTENT_TYPE, mime)],
        bytes.ok_or_else(ArtifactError::not_found)?,
    )
        .into_response())
}
async fn submit(
    State(state): State<Arc<ApiState>>,
    Path(handle): Path<String>,
    req: axum::extract::Request,
) -> Result<Response> {
    let ip = client_ip(&req);
    if let Err(response) = check_limit(&state, &format!("forms:ip:{ip}"), 15).await {
        return Ok(response);
    }
    let body = axum::body::to_bytes(req.into_body(), 16384)
        .await
        .map_err(|_| invalid())?;
    let b: Submission = serde_json::from_slice(&body).map_err(|_| invalid())?;
    let p = published(&state, &handle).await?;
    if sqlx::query_scalar::<_,bool>("SELECT EXISTS(SELECT 1 FROM svc_config WHERE artifact_id=$1 AND enabled)").bind(&p.artifact_id).fetch_one(&state.db).await? {return Err(stale());}
    if p.revision != b.revision {
        return Err(stale());
    }
    let spec: Spec = serde_json::from_value(p.spec).map_err(|_| invalid())?;
    validate(&spec)?;
    let values = answers(&spec, &b)?;
    let mut tx = state.db.begin().await?;
    let active: bool = sqlx::query_scalar(
        "SELECT enabled AND revision=$2 FROM hosted_forms WHERE artifact_id=$1 FOR UPDATE",
    )
    .bind(&p.artifact_id)
    .bind(p.revision)
    .fetch_optional(&mut *tx)
    .await?
    .unwrap_or(false);
    if !active {
        return Err(stale());
    }
    let fingerprint = hex::encode(Sha256::digest(&body));
    let old:Option<(String,String)>=sqlx::query_as("SELECT receipt,fingerprint FROM hosted_form_receipts WHERE artifact_id=$1 AND request_id=$2").bind(&p.artifact_id).bind(b.request_id).fetch_optional(&mut *tx).await?;
    let response = |r: String| (StatusCode::CREATED, Json(json!({"receipt":r}))).into_response();
    if let Some((receipt, hash)) = old {
        return if hash == fingerprint {
            Ok(response(receipt))
        } else {
            Err(stale())
        };
    }
    let count:i64=sqlx::query_scalar("SELECT count(*) FROM hosted_form_receipts WHERE artifact_id=$1 AND created_at>now()-interval '1 hour'").bind(&p.artifact_id).fetch_one(&mut *tx).await?;
    if count >= 120 {
        return Err(ArtifactError::coded(
            StatusCode::TOO_MANY_REQUESTS,
            "busy",
            "Try again later.",
        ));
    }
    let receipt = hex::encode(rand::random::<[u8; 8]>()).to_uppercase();
    let stored = if let Some(binding) = p.destination {
        crate::routes::delivery::orders::form_draft(&mut tx, &binding, &b.form, &values, &receipt)
            .await
            .map_err(|_| invalid())?;
        None
    } else {
        let mut labeled = json!({});
        for x in &spec.forms.iter().find(|f| f.key == b.form).ok_or_else(invalid)?.fields {
            if let Some(value)=values.get(&x.key) {
                labeled[format!("{} ({})",x.label,x.key)] = value.clone();
            }
        }
        Some(labeled)
    };
    sqlx::query("INSERT INTO hosted_form_receipts(artifact_id,request_id,receipt,fingerprint,form_key,answers) VALUES($1,$2,$3,$4,$5,$6)").bind(p.artifact_id).bind(b.request_id).bind(&receipt).bind(fingerprint).bind(b.form).bind(stored).execute(&mut *tx).await?;
    tx.commit().await?;
    Ok(response(receipt))
}

pub(crate) async fn service_form(state:&ApiState,handle:&str)->Result<(String,Value,Value)>{
 let p=published(state,handle).await?;
 Ok((p.artifact_id,p.spec,p.destination.ok_or_else(ArtifactError::not_found)?))
}
pub(crate) fn service_answers(spec:Value,form:&str,raw:Value)->Result<Value>{
 let spec:Spec=serde_json::from_value(spec).map_err(|_|invalid())?;
 validate(&spec)?;
 answers(&spec,&Submission{form:form.to_owned(),request_id:uuid::Uuid::nil(),revision:0,answers:serde_json::from_value(raw).map_err(|_|invalid())?})
}
