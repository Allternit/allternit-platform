//! Exact drive.file web OAuth and private explicit-file imports. Never logs provider bodies/URLs.
use crate::{
    services::{
        r2::{ObjectStore, R2Client, R2Error},
        user_files, voice_usage,
    },
    ApiState,
};
use axum::{
    http::StatusCode,
    response::{IntoResponse, Response},
    Json,
};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use sqlx::{PgPool, Postgres, Row, Transaction};
use std::{sync::Arc, time::Duration};
use uuid::Uuid;

pub const SCOPE: &str = "https://www.googleapis.com/auth/drive.file";
pub const CALLBACK: &str = "https://api.allternit.com/api/v1/drive/google/callback";
pub const RETURNS: [&str; 2] = [
    "https://ai.allternit.com/settings/drive",
    "https://m.allternit.com/settings/drive",
];
pub const MAX_FILE: usize = 1_048_576;
pub const MAX_TOTAL: usize = 10_485_760;
pub const MAX_FILES: usize = 20;
pub type Result<T> = std::result::Result<T, Error>;
pub struct Error {
    pub status: u16,
    pub code: &'static str,
    pub retry: Option<u64>,
}
impl Error {
    pub fn new(status: u16, code: &'static str) -> Self {
        Self {
            status,
            code,
            retry: None,
        }
    }
}
impl From<sqlx::Error> for Error {
    fn from(_: sqlx::Error) -> Self {
        Self::new(503, "storage_unavailable")
    }
}
impl IntoResponse for Error {
    fn into_response(self) -> Response {
        let mut response = (
            StatusCode::from_u16(self.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR),
            Json(
                json!({"error":{"code":self.code,"message":self.code},"retry_after_s":self.retry}),
            ),
        )
            .into_response();
        response
            .headers_mut()
            .insert("cache-control", "no-store".parse().unwrap());
        if let Some(n) = self.retry {
            if let Ok(v) = n.to_string().parse() {
                response.headers_mut().insert("retry-after", v);
            }
        }
        response
    }
}
pub struct Config {
    pub client: String,
    pub secret: String,
    pub key: String,
    pub app: String,
}
impl Config {
    pub fn load(state: &ApiState) -> Option<Self> {
        fn env(k: &str) -> Option<String> {
            std::env::var(k).ok().filter(|s| !s.trim().is_empty())
        }
        state.credential_cipher.as_ref()?;
        R2Client::from_env().ok()?;
        if env("DRIVE_GOOGLE_CALLBACK_URL")?.as_str() != CALLBACK {
            return None;
        }
        let app = env("DRIVE_GOOGLE_APP_ID")?;
        if !app.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        Some(Self {
            client: env("DRIVE_GOOGLE_WEB_CLIENT_ID")?,
            secret: env("DRIVE_GOOGLE_WEB_CLIENT_SECRET")?,
            key: env("DRIVE_GOOGLE_PICKER_API_KEY")?,
            app,
        })
    }
}
pub fn capability(state: &ApiState) -> Value {
    let cfg = Config::load(state);
    let ok = cfg.is_some();
    json!({"configured":ok,"scope":SCOPE,"client_id":cfg.as_ref().map(|c| &c.client),"api_key":cfg.as_ref().map(|c| &c.key),"app_id":cfg.as_ref().map(|c| &c.app),"callback_url":if ok {Some(CALLBACK)}else{None},"flows":{"web_oauth":ok,"web_js_picker":ok,"desktop_system_picker":false,"ios":false,"android":false},"limits":{"selected_files":MAX_FILES,"file_bytes":MAX_FILE,"index_bytes":MAX_TOTAL},"status":if ok {"configured"} else {"not_configured"}})
}
pub fn exact_scope(scope: &str) -> bool {
    let scopes: Vec<_> = scope.split_whitespace().collect();
    scopes.len() == 1 && scopes[0] == SCOPE
}
pub fn return_url(raw: Option<&str>) -> Result<String> {
    let value = raw.unwrap_or(RETURNS[0]);
    if RETURNS.contains(&value) {
        Ok(value.into())
    } else {
        Err(Error::new(400, "bad_request"))
    }
}
pub fn ids(ids: &[String]) -> Result<()> {
    if ids.is_empty() || ids.len() > MAX_FILES {
        return Err(Error::new(400, "bad_request"));
    }
    let mut seen = std::collections::HashSet::new();
    for id in ids {
        if id.len() < 3
            || id.len() > 200
            || !id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
            || !seen.insert(id)
        {
            return Err(Error::new(400, "bad_request"));
        }
    }
    Ok(())
}
fn hash(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}
fn random() -> String {
    let mut b = [0u8; 32];
    use rand::RngCore;
    rand::rngs::OsRng.fill_bytes(&mut b);
    URL_SAFE_NO_PAD.encode(b)
}
fn seal(state: &ApiState, text: &str) -> Result<String> {
    state
        .credential_cipher
        .as_ref()
        .ok_or(Error::new(503, "not_configured"))?
        .encrypt(text)
        .map_err(|_| Error::new(503, "not_configured"))
}
fn open(state: &ApiState, text: &str) -> Result<String> {
    state
        .credential_cipher
        .as_ref()
        .ok_or(Error::new(503, "not_configured"))?
        .decrypt(text)
        .map_err(|_| Error::new(503, "not_configured"))
}
pub async fn lease<'a>(db: &'a PgPool, user: &str) -> Result<Transaction<'a, Postgres>> {
    let mut tx = db.begin().await?;
    let locked: bool =
        sqlx::query_scalar("SELECT pg_try_advisory_xact_lock(hashtextextended($1, 891245))")
            .bind(user)
            .fetch_one(&mut *tx)
            .await?;
    if !locked {
        return Err(Error::new(409, "busy"));
    }
    Ok(tx)
}
#[derive(Serialize, Deserialize)]
struct Tokens {
    client_id: String,
    access_token: String,
    refresh_token: String,
    expires_at: i64,
}
fn http() -> Result<reqwest::Client> {
    reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .connect_timeout(Duration::from_secs(5))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|_| Error::new(502, "provider_unavailable"))
}
async fn bounded(mut response: reqwest::Response, max: usize) -> Result<Vec<u8>> {
    if response.status().as_u16() == 429 {
        let retry = response
            .headers()
            .get("retry-after")
            .and_then(|v| v.to_str().ok())
            .and_then(|s| {
                s.parse::<u64>().ok().or_else(|| {
                    chrono::DateTime::parse_from_rfc2822(s)
                        .ok()
                        .map(|d| (d.with_timezone(&Utc) - Utc::now()).num_seconds().max(1) as u64)
                })
            })
            .unwrap_or(60)
            .clamp(1, 86400);
        return Err(Error {
            status: 429,
            code: "rate_limited",
            retry: Some(retry),
        });
    }
    if !response.status().is_success() {
        return Err(Error::new(
            if matches!(response.status().as_u16(), 401 | 403 | 404 | 410) {
                404
            } else {
                502
            },
            "provider_unavailable",
        ));
    }
    if response.content_length().is_some_and(|n| n > max as u64) {
        return Err(Error::new(413, "file_too_large"));
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|_| Error::new(502, "provider_unavailable"))?
    {
        if bytes.len() + chunk.len() > max {
            return Err(Error::new(413, "file_too_large"));
        }
        bytes.extend_from_slice(&chunk)
    }
    Ok(bytes)
}
async fn json_response(response: reqwest::Response) -> Result<Value> {
    serde_json::from_slice(&bounded(response, 65536).await?)
        .map_err(|_| Error::new(502, "provider_unavailable"))
}
async fn google_json(access: &str, path: &str) -> Result<Value> {
    json_response(
        http()?
            .get(format!("https://www.googleapis.com/drive/v3/{path}"))
            .bearer_auth(access)
            .send()
            .await
            .map_err(|_| Error::new(502, "provider_unavailable"))?,
    )
    .await
}
async fn verify_token(cfg: &Config, access: &str) -> Result<()> {
    let info = json_response(
        http()?
            .get("https://oauth2.googleapis.com/tokeninfo")
            .query(&[("access_token", access)])
            .send()
            .await
            .map_err(|_| Error::new(502, "provider_unavailable"))?,
    )
    .await?;
    if !exact_scope(info["scope"].as_str().unwrap_or(""))
        || info["aud"].as_str().or_else(|| info["issued_to"].as_str()) != Some(cfg.client.as_str())
    {
        return Err(Error::new(400, "scope_rejected"));
    }
    Ok(())
}
async fn token_exchange(
    cfg: &Config,
    fields: &[(&str, &str)],
    previous: Option<&str>,
) -> Result<Tokens> {
    let mut form = vec![
        ("client_id", cfg.client.as_str()),
        ("client_secret", cfg.secret.as_str()),
    ];
    form.extend_from_slice(fields);
    let result = json_response(
        http()?
            .post("https://oauth2.googleapis.com/token")
            .form(&form)
            .send()
            .await
            .map_err(|_| Error::new(502, "provider_unavailable"))?,
    )
    .await?;
    if let Some(scope) = result["scope"].as_str() {
        if !exact_scope(scope) {
            return Err(Error::new(400, "scope_rejected"));
        }
    }
    let access = result["access_token"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or(Error::new(502, "provider_unavailable"))?;
    verify_token(cfg, access).await?;
    let refresh = result["refresh_token"]
        .as_str()
        .or(previous)
        .filter(|s| !s.is_empty())
        .ok_or(Error::new(502, "provider_unavailable"))?;
    Ok(Tokens {
        client_id: cfg.client.clone(),
        access_token: access.into(),
        refresh_token: refresh.into(),
        expires_at: Utc::now().timestamp()
            + result["expires_in"].as_i64().unwrap_or(300).clamp(60, 3600),
    })
}
pub async fn start(
    state: &ApiState,
    user: &str,
    tenant: &str,
    return_to: Option<&str>,
) -> Result<Value> {
    let cfg = Config::load(state).ok_or(Error::new(503, "not_configured"))?;
    let ret = return_url(return_to)?;
    let _lease = lease(&state.db, user).await?;
    let pending: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM drive_google_cleanup WHERE user_id=$1 AND sealed_revoke IS NOT NULL)").bind(user).fetch_one(&state.db).await?;
    if pending {
        return Err(Error::new(409, "cleanup_pending"));
    }
    // A second start supersedes the first; no cross-account callback can race it.
    sqlx::query(
        "DELETE FROM drive_google_states WHERE user_id=$1 AND tenant=$2 OR expires_at<now()",
    )
    .bind(user)
    .bind(tenant)
    .execute(&state.db)
    .await?;
    let gen_id = Uuid::new_v4();
    sqlx::query("INSERT INTO drive_google_connections(user_id,tenant,source_id,generation) VALUES($1,$2,$3,$4) ON CONFLICT(user_id,tenant) DO NOTHING").bind(user).bind(tenant).bind(Uuid::new_v4()).bind(gen_id).execute(&state.db).await?;
    let generation: Uuid = sqlx::query_scalar(
        "SELECT generation FROM drive_google_connections WHERE user_id=$1 AND tenant=$2",
    )
    .bind(user)
    .bind(tenant)
    .fetch_one(&state.db)
    .await?;
    let nonce = random();
    let verifier = random();
    let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
    sqlx::query("INSERT INTO drive_google_states(state_hash,user_id,tenant,generation,sealed_verifier,return_to,redirect_uri,expires_at) VALUES($1,$2,$3,$4,$5,$6,$7,now()+interval '10 minutes')").bind(hash(nonce.as_bytes())).bind(user).bind(tenant).bind(generation).bind(seal(state,&verifier)?).bind(ret).bind(CALLBACK).execute(&state.db).await?;
    let mut url = url::Url::parse("https://accounts.google.com/o/oauth2/v2/auth").unwrap();
    url.query_pairs_mut().extend_pairs([
        ("client_id", cfg.client.as_str()),
        ("redirect_uri", CALLBACK),
        ("response_type", "code"),
        ("scope", SCOPE),
        ("access_type", "offline"),
        ("prompt", "consent"),
        ("include_granted_scopes", "false"),
        ("state", nonce.as_str()),
        ("code_challenge", challenge.as_str()),
        ("code_challenge_method", "S256"),
    ]);
    Ok(json!({"url":url.to_string(),"expires_in":600}))
}
async fn queue_revoke(state: &ApiState, user: &str, tenant: &str, tokens: &Tokens) -> Result<Uuid> {
    let id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO drive_google_cleanup(id,user_id,tenant,sealed_revoke) VALUES($1,$2,$3,$4)",
    )
    .bind(id)
    .bind(user)
    .bind(tenant)
    .bind(seal(
        state,
        &serde_json::to_string(tokens).map_err(|_| Error::new(503, "not_configured"))?,
    )?)
    .execute(&state.db)
    .await?;
    Ok(id)
}
async fn invalidate(state: &ApiState, user: &str, tenant: &str, file: Option<Uuid>) -> Result<()> {
    let mut tx = state.db.begin().await?;
    sqlx::query("INSERT INTO drive_google_cleanup(id,user_id,tenant,object_key,copy_id) SELECT gen_random_uuid(),f.user_id,f.tenant,u.key,u.id FROM drive_google_files f JOIN user_files u ON u.id=f.copy_id AND u.user_id=f.user_id WHERE f.user_id=$1 AND f.tenant=$2 AND ($3::uuid IS NULL OR f.id=$3)").bind(user).bind(tenant).bind(file).execute(&mut *tx).await?;
    sqlx::query("UPDATE user_files SET deleted_at=now() WHERE id IN(SELECT copy_id FROM drive_google_files WHERE user_id=$1 AND tenant=$2 AND ($3::uuid IS NULL OR id=$3)) AND user_id=$1").bind(user).bind(tenant).bind(file).execute(&mut *tx).await?;
    sqlx::query("UPDATE drive_google_files SET text_body=NULL,text_hash=NULL,copy_id=NULL,status='unavailable',notice='Source is unavailable or being refreshed' WHERE user_id=$1 AND tenant=$2 AND ($3::uuid IS NULL OR id=$3)").bind(user).bind(tenant).bind(file).execute(&mut *tx).await?;
    tx.commit().await?;
    Ok(())
}
pub async fn disconnect(state: &ApiState, user: &str, tenant: &str) -> Result<Value> {
    let _lease = lease(&state.db, user).await?;
    let mut tx = state.db.begin().await?;
    // Hide everything and invalidate all outstanding state in the same commit.
    sqlx::query("INSERT INTO drive_google_cleanup(id,user_id,tenant,object_key,copy_id) SELECT gen_random_uuid(),f.user_id,f.tenant,u.key,u.id FROM drive_google_files f JOIN user_files u ON u.id=f.copy_id AND u.user_id=f.user_id WHERE f.user_id=$1 AND f.tenant=$2").bind(user).bind(tenant).execute(&mut *tx).await?;
    sqlx::query("UPDATE user_files SET deleted_at=now() WHERE id IN(SELECT copy_id FROM drive_google_files WHERE user_id=$1 AND tenant=$2) AND user_id=$1").bind(user).bind(tenant).execute(&mut *tx).await?;
    if let Some(stored) = sqlx::query_scalar::<_, Option<String>>(
        "SELECT sealed_tokens FROM drive_google_connections WHERE user_id=$1 AND tenant=$2",
    )
    .bind(user)
    .bind(tenant)
    .fetch_optional(&mut *tx)
    .await?
    .flatten()
    {
        sqlx::query(
            "INSERT INTO drive_google_cleanup(id,user_id,tenant,sealed_revoke) VALUES($1,$2,$3,$4)",
        )
        .bind(Uuid::new_v4())
        .bind(user)
        .bind(tenant)
        .bind(stored)
        .execute(&mut *tx)
        .await?;
    }
    sqlx::query("DELETE FROM drive_google_files WHERE user_id=$1 AND tenant=$2")
        .bind(user)
        .bind(tenant)
        .execute(&mut *tx)
        .await?;
    sqlx::query("DELETE FROM drive_google_states WHERE user_id=$1 AND tenant=$2")
        .bind(user)
        .bind(tenant)
        .execute(&mut *tx)
        .await?;
    sqlx::query("UPDATE drive_google_connections SET sealed_tokens=NULL,account_id=NULL,account_label=NULL,generation=$3 WHERE user_id=$1 AND tenant=$2").bind(user).bind(tenant).bind(Uuid::new_v4()).execute(&mut *tx).await?;
    tx.commit().await?;
    Ok(json!({"connected":false,"cleanup_pending":true}))
}
pub async fn callback(
    state: &ApiState,
    nonce: &str,
    code: Option<&str>,
    scope: Option<&str>,
    cancelled: bool,
) -> Result<(String, bool)> {
    if nonce.len() > 200 {
        return Err(Error::new(400, "bad_state"));
    }
    let cfg = Config::load(state).ok_or(Error::new(503, "not_configured"))?;
    let key = hash(nonce.as_bytes());
    let user: String = sqlx::query_scalar(
        "SELECT user_id FROM drive_google_states WHERE state_hash=$1 AND expires_at>now()",
    )
    .bind(&key)
    .fetch_optional(&state.db)
    .await?
    .ok_or(Error::new(400, "bad_state"))?;
    let _lease = lease(&state.db, &user).await?;
    let row = sqlx::query(
        "DELETE FROM drive_google_states WHERE state_hash=$1 AND expires_at>now() RETURNING *",
    )
    .bind(&key)
    .fetch_optional(&state.db)
    .await?
    .ok_or(Error::new(400, "bad_state"))?;
    let tenant: String = row.get("tenant");
    let generation: Uuid = row.get("generation");
    let ret: String = row.get("return_to");
    return_url(Some(&ret))?;
    if row.get::<String, _>("redirect_uri") != CALLBACK {
        return Err(Error::new(400, "bad_state"));
    }
    let current: Option<Uuid> = sqlx::query_scalar(
        "SELECT generation FROM drive_google_connections WHERE user_id=$1 AND tenant=$2",
    )
    .bind(&user)
    .bind(&tenant)
    .fetch_optional(&state.db)
    .await?;
    if current != Some(generation) {
        return Err(Error::new(400, "bad_state"));
    }
    if cancelled {
        return Ok((ret, false));
    }
    let result:Result<()>=async {
  if !exact_scope(scope.unwrap_or("")) {return Err(Error::new(400,"scope_rejected"))}
  let code=code.filter(|s|!s.is_empty() && s.len()<8192).ok_or(Error::new(400,"bad_request"))?;
  let verifier=open(state,&row.get::<String,_>("sealed_verifier"))?;
  let tokens=token_exchange(&cfg,&[("grant_type","authorization_code"),("code",code),("redirect_uri",CALLBACK),("code_verifier",&verifier)],None).await?;
  // Durable revocation receipt before any subsequent provider/DB failure.
  let receipt=queue_revoke(state,&user,&tenant,&tokens).await?;
  let about=google_json(&tokens.access_token,"about?fields=user(emailAddress,displayName,permissionId)").await?;
  let account=about["user"]["permissionId"].as_str().filter(|s|!s.is_empty() && s.len()<=200).ok_or(Error::new(502,"provider_unavailable"))?;
  let old=sqlx::query("SELECT account_id,sealed_tokens,source_id FROM drive_google_connections WHERE user_id=$1 AND tenant=$2").bind(&user).bind(&tenant).fetch_one(&state.db).await?;
  let switched=old.get::<Option<String>,_>("account_id").as_deref().is_some_and(|id| id!=account);
  let source=if switched {Uuid::new_v4()} else {old.get::<Uuid,_>("source_id")};
  if switched {
   invalidate(state,&user,&tenant,None).await?;
   sqlx::query("DELETE FROM drive_google_files WHERE user_id=$1 AND tenant=$2").bind(&user).bind(&tenant).execute(&state.db).await?;
   if let Some(sealed)=old.get::<Option<String>,_>("sealed_tokens") {let previous:Tokens=serde_json::from_str(&open(state,&sealed)?).map_err(|_|Error::new(503,"not_configured"))?;queue_revoke(state,&user,&tenant,&previous).await?;}
  }
  let label=json!({"display_name":about["user"]["displayName"].as_str().map(|s|s.chars().take(120).collect::<String>()),"email":about["user"]["emailAddress"].as_str().map(|s|s.chars().take(254).collect::<String>())});
  let sealed=seal(state,&serde_json::to_string(&tokens).map_err(|_|Error::new(503,"not_configured"))?)?;
  let mut tx=state.db.begin().await?;
  let updated=sqlx::query("UPDATE drive_google_connections SET sealed_tokens=$3,account_id=$4,account_label=$5,source_id=$7,next_refresh_at=now(),retry_at=NULL WHERE user_id=$1 AND tenant=$2 AND generation=$6").bind(&user).bind(&tenant).bind(sealed).bind(account).bind(label).bind(generation).bind(source).execute(&mut *tx).await?;
  if updated.rows_affected()!=1 {return Err(Error::new(400,"bad_state"))}
  sqlx::query("DELETE FROM drive_google_cleanup WHERE id=$1").bind(receipt).execute(&mut *tx).await?;tx.commit().await?;Ok(())
 }.await;
    if let Err(ref error) = result {
        invalidate(state, &user, &tenant, None).await?;
        backoff(state, &user, &tenant, error).await?;
    }
    Ok((ret, result.is_ok()))
}
async fn access(state: &ApiState, user: &str, tenant: &str) -> Result<Tokens> {
    let cfg = Config::load(state).ok_or(Error::new(503, "not_configured"))?;
    let row=sqlx::query("SELECT sealed_tokens,retry_at,generation FROM drive_google_connections WHERE user_id=$1 AND tenant=$2").bind(user).bind(tenant).fetch_optional(&state.db).await?.ok_or(Error::new(409,"not_connected"))?;
    if let Some(retry) = row.get::<Option<DateTime<Utc>>, _>("retry_at") {
        if retry > Utc::now() {
            return Err(Error {
                status: 429,
                code: "rate_limited",
                retry: Some((retry - Utc::now()).num_seconds().max(1) as u64),
            });
        }
    }
    let sealed = row
        .get::<Option<String>, _>("sealed_tokens")
        .ok_or(Error::new(409, "not_connected"))?;
    let mut tokens: Tokens = serde_json::from_str(&open(state, &sealed)?)
        .map_err(|_| Error::new(503, "not_configured"))?;
    if tokens.client_id != cfg.client {
        return Err(Error::new(409, "not_connected"));
    }
    if tokens.expires_at < Utc::now().timestamp() + 60 {
        tokens = token_exchange(
            &cfg,
            &[
                ("grant_type", "refresh_token"),
                ("refresh_token", &tokens.refresh_token),
            ],
            Some(&tokens.refresh_token),
        )
        .await?;
        let updated=sqlx::query("UPDATE drive_google_connections SET sealed_tokens=$3 WHERE user_id=$1 AND tenant=$2 AND generation=$4 AND sealed_tokens IS NOT NULL")
            .bind(user).bind(tenant)
            .bind(seal(state,&serde_json::to_string(&tokens).map_err(|_|Error::new(503,"not_configured"))?)?)
            .bind(row.get::<Uuid,_>("generation")).execute(&state.db).await?;
        if updated.rows_affected() != 1 {
            return Err(Error::new(409, "not_connected"));
        }
    }
    Ok(tokens)
}
pub async fn picker_token(state: &ApiState, user: &str, tenant: &str) -> Result<Value> {
    let _lease = lease(&state.db, user).await?;
    let cfg = Config::load(state).ok_or(Error::new(503, "not_configured"))?;
    let tokens = access(state, user, tenant).await?;
    if let Err(error) = verify_token(&cfg, &tokens.access_token).await {
        invalidate(state, user, tenant, None).await?;
        backoff(state, user, tenant, &error).await?;
        return Err(error);
    }
    let source: Uuid = sqlx::query_scalar(
        "SELECT source_id FROM drive_google_connections WHERE user_id=$1 AND tenant=$2",
    )
    .bind(user)
    .bind(tenant)
    .fetch_one(&state.db)
    .await?;
    Ok(
        json!({"access_token":tokens.access_token,"expires_in":(tokens.expires_at-Utc::now().timestamp()).max(0),"scope":SCOPE,"source_id":source,"client_id":cfg.client,"api_key":cfg.key,"app_id":cfg.app}),
    )
}
/// Journal the exact R2 key BEFORE uploading, including store_bytes' cancellation
/// window between PUT and user_files INSERT. Only the cleanup worker consumes it.
struct JournalStore<'a> {
    db: &'a PgPool,
    inner: R2Client,
    user: &'a str,
    tenant: &'a str,
}
#[async_trait::async_trait]
impl ObjectStore for JournalStore<'_> {
    fn presign_get(&self, b: &str, k: &str, t: Duration) -> std::result::Result<String, R2Error> {
        ObjectStore::presign_get(&self.inner, b, k, t)
    }
    async fn head(&self, b: &str, k: &str) -> std::result::Result<Option<u64>, R2Error> {
        ObjectStore::head(&self.inner, b, k).await
    }
    async fn get(&self, b: &str, k: &str) -> std::result::Result<Option<Vec<u8>>, R2Error> {
        ObjectStore::get(&self.inner, b, k).await
    }
    async fn delete(&self, b: &str, k: &str) -> std::result::Result<(), R2Error> {
        ObjectStore::delete(&self.inner, b, k).await
    }
    async fn put(
        &self,
        b: &str,
        k: &str,
        data: Vec<u8>,
        ct: &str,
    ) -> std::result::Result<(), R2Error> {
        let copy = k
            .split('/')
            .nth(2)
            .and_then(|s| Uuid::parse_str(s).ok())
            .ok_or(R2Error::Unavailable)?;
        sqlx::query("INSERT INTO drive_google_cleanup(id,user_id,tenant,object_key,copy_id,not_before) VALUES($1,$2,$3,$4,$5,now()+interval '10 minutes')").bind(Uuid::new_v4()).bind(self.user).bind(self.tenant).bind(k).bind(copy).execute(self.db).await.map_err(|_|R2Error::Unavailable)?;
        ObjectStore::put(&self.inner, b, k, data, ct).await
    }
}
fn storage_error(e: user_files::Failure) -> Error {
    match e {
        user_files::Failure::Refused(r) => Error::new(
            r.status,
            match r.code {
                "file-too-large" => "file_too_large",
                "storage-quota-exceeded" => "storage_quota_exceeded",
                "storage-full" => "storage_full",
                _ => "storage_unavailable",
            },
        ),
        _ => Error::new(503, "storage_unavailable"),
    }
}
fn text_kind(mime: &str) -> Option<(&'static str, &'static str)> {
    match mime {
        "application/vnd.google-apps.document" => {
            Some(("text/markdown", "Google Docs markdown export"))
        }
        "application/vnd.google-apps.spreadsheet" => Some((
            "text/csv",
            "Sheets CSV export contains the first sheet only",
        )),
        "text/plain" | "text/markdown" | "text/csv" | "application/json" => Some(("", "")),
        _ => None,
    }
}
async fn metadata(access: &str, id: &str) -> Result<Value> {
    let v=google_json(access,&format!("files/{id}?fields=id,name,mimeType,modifiedTime,version,trashed,isAppAuthorized,capabilities(canDownload)")).await?;
    if v["id"].as_str() != Some(id)
        || v["trashed"].as_bool() != Some(false)
        || v["isAppAuthorized"].as_bool() != Some(true)
    {
        return Err(Error::new(404, "not_found"));
    }
    Ok(v)
}
async fn backoff(state: &ApiState, user: &str, tenant: &str, e: &Error) -> Result<()> {
    if e.status == 429 {
        sqlx::query("UPDATE drive_google_connections SET retry_at=now()+($3::bigint * interval '1 second') WHERE user_id=$1 AND tenant=$2").bind(user).bind(tenant).bind(e.retry.unwrap_or(60) as i64).execute(&state.db).await?;
    }
    Ok(())
}
/// Caller holds the owner lease. Every visible read checks live grant metadata.
async fn refresh_file(
    state: &ApiState,
    user: &str,
    tenant: &str,
    access_token: &str,
    id: Uuid,
) -> Result<Value> {
    let file =
        sqlx::query("SELECT * FROM drive_google_files WHERE user_id=$1 AND tenant=$2 AND id=$3")
            .bind(user)
            .bind(tenant)
            .bind(id)
            .fetch_optional(&state.db)
            .await?
            .ok_or(Error::new(404, "not_found"))?;
    let google_id: String = file.get("google_id");
    let meta = match metadata(access_token, &google_id).await {
        Ok(v) => v,
        Err(e) => {
            invalidate(state, user, tenant, Some(id)).await?;
            backoff(state, user, tenant, &e).await?;
            return Err(e);
        }
    };
    let modified = meta["modifiedTime"]
        .as_str()
        .filter(|s| s.len() <= 100)
        .ok_or(Error::new(502, "provider_unavailable"))?;
    let mime = meta["mimeType"]
        .as_str()
        .unwrap_or("application/octet-stream");
    let revision = meta["version"]
        .as_str()
        .filter(|s| !s.is_empty() && s.len() <= 100)
        .ok_or(Error::new(502, "provider_unavailable"))?;
    if text_kind(mime).is_some() && meta["capabilities"]["canDownload"].as_bool() != Some(true) {
        return Err(Error::new(404, "not_found"));
    }
    let name = meta["name"]
        .as_str()
        .unwrap_or("Drive file")
        .chars()
        .take(120)
        .collect::<String>();
    if file.get::<String, _>("revision") == revision
        && file.get::<String, _>("modified_at") == modified
        && file.get::<String, _>("mime") == mime
        && matches!(file.get::<String, _>("status").as_str(), "ready" | "notice")
    {
        sqlx::query("UPDATE drive_google_files SET name=$4,checked_at=now() WHERE user_id=$1 AND tenant=$2 AND id=$3").bind(user).bind(tenant).bind(id).bind(&name).execute(&state.db).await?;
        return Ok(
            json!({"id":id,"name":name,"status":file.get::<String,_>("status"),"notice":file.get::<Option<String>,_>("notice")}),
        );
    }
    // Hide previous text/index/copy before fetching changed source data.
    invalidate(state, user, tenant, Some(id)).await?;
    let Some((export, notice)) = text_kind(mime) else {
        let notice = if mime == "application/vnd.google-apps.folder" {
            "Folder selected: child grants are not imported. Select individual files."
        } else {
            "Metadata only. Export this file to UTF-8 text in Google Drive before importing its contents."
        };
        sqlx::query("UPDATE drive_google_files SET name=$4,mime=$5,modified_at=$6,status='notice',notice=$7,revision=$8,checked_at=now() WHERE user_id=$1 AND tenant=$2 AND id=$3").bind(user).bind(tenant).bind(id).bind(&name).bind(mime).bind(modified).bind(notice).bind(revision).execute(&state.db).await?;
        return Ok(json!({"id":id,"name":name,"status":"notice","notice":notice}));
    };
    if meta["capabilities"]["canDownload"].as_bool() != Some(true) {
        return Err(Error::new(404, "not_found"));
    }
    let endpoint = if export.is_empty() {
        format!("https://www.googleapis.com/drive/v3/files/{google_id}?alt=media")
    } else {
        format!(
            "https://www.googleapis.com/drive/v3/files/{google_id}/export?mimeType={}",
            urlencoding::encode(export)
        )
    };
    let response = http()?
        .get(endpoint)
        .bearer_auth(access_token)
        .send()
        .await
        .map_err(|_| Error::new(502, "provider_unavailable"))?;
    let bytes = bounded(response, MAX_FILE).await?;
    let text = String::from_utf8(bytes).map_err(|_| Error::new(415, "unsupported_text"))?;
    if text.contains('\0') || text.is_empty() {
        return Err(Error::new(415, "unsupported_text"));
    }
    // Detect a source mutation during download/export before publishing its text.
    let after = metadata(access_token, &google_id).await?;
    if after["modifiedTime"] != meta["modifiedTime"] || after["version"] != meta["version"] {
        return Err(Error::new(409, "source_changed"));
    }
    let used:i64=sqlx::query_scalar("SELECT COALESCE(SUM(octet_length(text_body)),0)::bigint FROM drive_google_files WHERE user_id=$1 AND tenant=$2").bind(user).bind(tenant).fetch_one(&state.db).await?;
    if used as usize + text.len() > MAX_TOTAL {
        return Err(Error::new(413, "index_limit"));
    }
    let r2 = R2Client::from_env().map_err(|_| Error::new(503, "storage_unavailable"))?;
    let total = user_files::global_usage(&r2)
        .await
        .ok_or(Error::new(503, "storage_unavailable"))?;
    if total.saturating_add(text.len() as u64) > user_files::GLOBAL_R2_CEILING_BYTES {
        return Err(Error::new(507, "storage_full"));
    }
    let store = JournalStore {
        db: &state.db,
        inner: r2,
        user,
        tenant,
    };
    let plan = voice_usage::plan_for_user(&state.db, user)
        .await
        .map_err(|_| Error::new(503, "storage_unavailable"))?;
    let stored = user_files::store_bytes(
        &state.db,
        &store,
        user,
        &plan,
        &format!("{name}.txt"),
        "text/plain; charset=utf-8",
        text.as_bytes().to_vec(),
        Utc::now(),
    )
    .await
    .map_err(storage_error)?;
    // Never return store_bytes' permanent linkUrl or copy identity in citations.
    let copy = stored["fileId"]
        .as_str()
        .and_then(|s| Uuid::parse_str(s).ok())
        .ok_or(Error::new(503, "storage_unavailable"))?;
    let mut tx = state.db.begin().await?;
    let updated=sqlx::query("UPDATE drive_google_files SET name=$4,mime=$5,modified_at=$6,status='ready',notice=$7,text_body=$8,text_hash=$9,copy_id=$10,revision=$11,checked_at=now() WHERE user_id=$1 AND tenant=$2 AND id=$3 AND EXISTS(SELECT 1 FROM drive_google_connections c WHERE c.user_id=$1 AND c.tenant=$2 AND c.generation=drive_google_files.generation AND c.sealed_tokens IS NOT NULL)").bind(user).bind(tenant).bind(id).bind(&name).bind(mime).bind(modified).bind(notice).bind(&text).bind(hash(text.as_bytes())).bind(copy).bind(revision).execute(&mut *tx).await?;
    if updated.rows_affected() != 1 {
        return Err(Error::new(409, "not_connected"));
    }
    sqlx::query("DELETE FROM drive_google_cleanup WHERE user_id=$1 AND tenant=$2 AND copy_id=$3")
        .bind(user)
        .bind(tenant)
        .bind(copy)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(json!({"id":id,"name":name,"status":"ready","notice":notice}))
}
async fn file_list(state: &ApiState, user: &str, tenant: &str) -> Result<Vec<Value>> {
    let rows=sqlx::query("SELECT id,name,mime,status,notice,modified_at FROM drive_google_files WHERE user_id=$1 AND tenant=$2 ORDER BY id LIMIT 20").bind(user).bind(tenant).fetch_all(&state.db).await?;
    Ok(rows.into_iter().map(|r|json!({"id":r.get::<Uuid,_>("id"),"name":r.get::<String,_>("name"),"mime":r.get::<String,_>("mime"),"status":r.get::<String,_>("status"),"notice":r.get::<Option<String>,_>("notice"),"modified_at":r.get::<String,_>("modified_at")})).collect())
}
pub async fn status(state: &ApiState, user: &str, tenant: &str) -> Result<Value> {
    let _lease = lease(&state.db, user).await?;
    let row=sqlx::query("SELECT source_id,sealed_tokens IS NOT NULL AS connected,account_label FROM drive_google_connections WHERE user_id=$1 AND tenant=$2").bind(user).bind(tenant).fetch_optional(&state.db).await?;
    let pending: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM drive_google_cleanup WHERE user_id=$1 AND tenant=$2)",
    )
    .bind(user)
    .bind(tenant)
    .fetch_one(&state.db)
    .await?;
    let files = file_list(state, user, tenant).await?;
    Ok(match row {
        None => json!({"connected":false,"scope":SCOPE,"files":[],"cleanup_pending":pending}),
        Some(r) => {
            json!({"connected":r.get::<bool,_>("connected"),"source_id":r.get::<Uuid,_>("source_id"),"account":r.get::<Option<Value>,_>("account_label"),"scope":SCOPE,"files":files,"cleanup_pending":pending})
        }
    })
}
pub async fn picked(
    state: &ApiState,
    user: &str,
    tenant: &str,
    selected: &[String],
) -> Result<Value> {
    ids(selected)?;
    let _lease = lease(&state.db, user).await?;
    let tokens = match access(state, user, tenant).await {
        Ok(t) => t,
        Err(e) => {
            invalidate(state, user, tenant, None).await?;
            backoff(state, user, tenant, &e).await?;
            return Err(e);
        }
    };
    let connection=sqlx::query("SELECT source_id,generation FROM drive_google_connections WHERE user_id=$1 AND tenant=$2 AND sealed_tokens IS NOT NULL").bind(user).bind(tenant).fetch_one(&state.db).await?;
    let count:i64=sqlx::query_scalar("SELECT COUNT(*) FROM drive_google_files WHERE user_id=$1 AND tenant=$2 AND NOT(google_id=ANY($3))").bind(user).bind(tenant).bind(selected).fetch_one(&state.db).await?;
    if count as usize + selected.len() > MAX_FILES {
        return Err(Error::new(413, "selection_limit"));
    }
    let mut outcomes = Vec::new();
    let mut complete = true;
    for google_id in selected {
        let id:Uuid=sqlx::query_scalar("INSERT INTO drive_google_files(id,user_id,tenant,generation,google_id) VALUES($1,$2,$3,$4,$5) ON CONFLICT(user_id,tenant,google_id) DO UPDATE SET google_id=EXCLUDED.google_id RETURNING id").bind(Uuid::new_v4()).bind(user).bind(tenant).bind(connection.get::<Uuid,_>("generation")).bind(google_id).fetch_one(&state.db).await?;
        match refresh_file(state, user, tenant, &tokens.access_token, id).await {
            Ok(value) => outcomes.push(value),
            Err(e) => {
                invalidate(state, user, tenant, Some(id)).await?;
                backoff(state, user, tenant, &e).await?;
                complete = false;
                outcomes.push(json!({"id":id,"status":"error","code":e.code}));
                if e.status == 429 {
                    break;
                }
            }
        }
    }
    if outcomes.len() != selected.len() {
        complete = false;
        for _ in outcomes.len()..selected.len() {
            outcomes.push(json!({"status":"error","code":"rate_limited"}))
        }
    }
    Ok(
        json!({"source_id":connection.get::<Uuid,_>("source_id"),"complete":complete,"outcomes":outcomes,"files":file_list(state,user,tenant).await?}),
    )
}
pub async fn read(state: &ApiState, user: &str, tenant: &str, id: Uuid) -> Result<Value> {
    let _lease = lease(&state.db, user).await?;
    let tokens = match access(state, user, tenant).await {
        Ok(t) => t,
        Err(e) => {
            invalidate(state, user, tenant, None).await?;
            backoff(state, user, tenant, &e).await?;
            return Err(e);
        }
    };
    read_locked(state, user, tenant, &tokens.access_token, id).await
}
async fn read_locked(
    state: &ApiState,
    user: &str,
    tenant: &str,
    token: &str,
    id: Uuid,
) -> Result<Value> {
    if let Err(e) = refresh_file(state, user, tenant, token, id).await {
        invalidate(state, user, tenant, Some(id)).await?;
        backoff(state, user, tenant, &e).await?;
        return Err(e);
    }
    let row=sqlx::query("SELECT f.*,c.source_id FROM drive_google_files f JOIN drive_google_connections c USING(user_id,tenant) WHERE f.user_id=$1 AND f.tenant=$2 AND f.id=$3 AND c.sealed_tokens IS NOT NULL AND f.generation=c.generation").bind(user).bind(tenant).bind(id).fetch_optional(&state.db).await?.ok_or(Error::new(404,"not_found"))?;
    let text = row.get::<Option<String>, _>("text_body");
    let hash = row.get::<Option<String>, _>("text_hash");
    Ok(
        json!({"id":id,"name":row.get::<String,_>("name"),"text":text,"notice":row.get::<Option<String>,_>("notice"),"untrusted":true,"citation_ref":hash.map(|h|format!("file:gdrive-picked:{}:{id}:{h}",row.get::<Uuid,_>("source_id")))}),
    )
}
pub async fn search(
    state: &ApiState,
    user: &str,
    tenant: &str,
    query: &str,
    limit: usize,
) -> Result<Value> {
    if query.trim().is_empty() || query.len() > 500 || !(1..=20).contains(&limit) {
        return Err(Error::new(400, "bad_request"));
    }
    // Hold the lifecycle lease through response assembly. Disconnect cannot
    // finish between files and then be followed by an older cached result.
    let _lease = lease(&state.db, user).await?;
    let tokens = match access(state, user, tenant).await {
        Ok(tokens) => tokens,
        Err(error) => {
            invalidate(state, user, tenant, None).await?;
            backoff(state, user, tenant, &error).await?;
            return Err(error);
        }
    };
    let candidates: Vec<Uuid> = sqlx::query_scalar(
        "SELECT id FROM drive_google_files WHERE user_id=$1 AND tenant=$2 ORDER BY id LIMIT 20",
    )
    .bind(user)
    .bind(tenant)
    .fetch_all(&state.db)
    .await?;
    let mut hits = Vec::new();
    let mut partial = false;
    let needle = query.to_lowercase();
    for id in candidates {
        match read_locked(state, user, tenant, &tokens.access_token, id).await {
            Ok(value) => {
                if let Some(text) = value["text"].as_str() {
                    if text.to_lowercase().contains(&needle)
                        || value["name"]
                            .as_str()
                            .unwrap_or("")
                            .to_lowercase()
                            .contains(&needle)
                    {
                        hits.push(json!({"id":id,"name":value["name"],"snippet":text.chars().take(500).collect::<String>()}));
                        if hits.len() >= limit {
                            break;
                        }
                    }
                }
            }
            Err(_) => partial = true,
        }
    }
    Ok(json!({"hits":hits,"partial":partial,"untrusted":true}))
}
async fn cleanup(state: &ApiState) -> Result<()> {
    let rows = sqlx::query(
        "SELECT * FROM drive_google_cleanup WHERE not_before<=now() ORDER BY not_before LIMIT 50",
    )
    .fetch_all(&state.db)
    .await?;
    for row in rows {
        let user: String = row.get("user_id");
        let Ok(_lease) = lease(&state.db, &user).await else {
            continue;
        };
        let id: Uuid = row.get("id");
        // Another worker may have completed this receipt while we waited for lease.
        let Some(row) =
            sqlx::query("SELECT * FROM drive_google_cleanup WHERE id=$1 AND not_before<=now()")
                .bind(id)
                .fetch_optional(&state.db)
                .await?
        else {
            continue;
        };
        let result: Result<()> = async {
            if let Some(copy) = row.get::<Option<Uuid>, _>("copy_id") {
                let live: bool = sqlx::query_scalar(
                    "SELECT EXISTS(SELECT 1 FROM drive_google_files WHERE copy_id=$1)",
                )
                .bind(copy)
                .fetch_one(&state.db)
                .await?;
                if live {
                    return Err(Error::new(409, "busy"));
                }
                sqlx::query("UPDATE user_files SET deleted_at=now() WHERE id=$1 AND user_id=$2")
                    .bind(copy)
                    .bind(&user)
                    .execute(&state.db)
                    .await?;
            }
            if let Some(key) = row.get::<Option<String>, _>("object_key") {
                let r2 =
                    R2Client::from_env().map_err(|_| Error::new(503, "storage_unavailable"))?;
                ObjectStore::delete(&r2, user_files::BUCKET, &key)
                    .await
                    .map_err(|_| Error::new(503, "storage_unavailable"))?;
            }
            if let Some(sealed) = row.get::<Option<String>, _>("sealed_revoke") {
                let tokens: Tokens = serde_json::from_str(&open(state, &sealed)?)
                    .map_err(|_| Error::new(503, "not_configured"))?;
                let response = http()?
                    .post("https://oauth2.googleapis.com/revoke")
                    .form(&[("token", tokens.refresh_token)])
                    .send()
                    .await
                    .map_err(|_| Error::new(502, "provider_unavailable"))?;
                if response.status().as_u16() != 400 {
                    bounded(response, 8192).await?;
                }
            }
            Ok(())
        }
        .await;
        match result {
            Ok(()) => {
                sqlx::query("DELETE FROM drive_google_cleanup WHERE id=$1")
                    .bind(id)
                    .execute(&state.db)
                    .await?;
            }
            Err(e) => {
                let delay = e.retry.unwrap_or(60).max(60).min(86400);
                sqlx::query("UPDATE drive_google_cleanup SET attempts=LEAST(attempts+1,100000),not_before=now()+($2::bigint * interval '1 second') WHERE id=$1").bind(id).bind(delay as i64).execute(&state.db).await?;
            }
        }
    }
    sqlx::query("DELETE FROM drive_google_states WHERE expires_at<now()")
        .execute(&state.db)
        .await?;
    Ok(())
}
async fn refresh_due(state: &ApiState) -> Result<()> {
    let rows=sqlx::query("SELECT user_id,tenant FROM drive_google_connections WHERE sealed_tokens IS NOT NULL AND next_refresh_at<=now() AND (retry_at IS NULL OR retry_at<=now()) ORDER BY next_refresh_at LIMIT 10").fetch_all(&state.db).await?;
    for row in rows {
        let user: String = row.get("user_id");
        let tenant: String = row.get("tenant");
        let Ok(_lease) = lease(&state.db, &user).await else {
            continue;
        };
        // Recheck the schedule under the cross-process owner lease: one job/account.
        let claimed=sqlx::query("UPDATE drive_google_connections SET next_refresh_at=now()+interval '10 minutes' WHERE user_id=$1 AND tenant=$2 AND sealed_tokens IS NOT NULL AND next_refresh_at<=now()").bind(&user).bind(&tenant).execute(&state.db).await?;
        if claimed.rows_affected() == 0 {
            continue;
        }
        let tokens = match access(state, &user, &tenant).await {
            Ok(tokens) => tokens,
            Err(e) => {
                invalidate(state, &user, &tenant, None).await?;
                backoff(state, &user, &tenant, &e).await?;
                continue;
            }
        };
        let files: Vec<Uuid> = sqlx::query_scalar(
            "SELECT id FROM drive_google_files WHERE user_id=$1 AND tenant=$2 ORDER BY id LIMIT 20",
        )
        .bind(&user)
        .bind(&tenant)
        .fetch_all(&state.db)
        .await?;
        for id in files {
            if let Err(e) = refresh_file(state, &user, &tenant, &tokens.access_token, id).await {
                invalidate(state, &user, &tenant, Some(id)).await?;
                backoff(state, &user, &tenant, &e).await?;
                if e.status == 429 {
                    break;
                }
            }
        }
    }
    Ok(())
}
pub fn start_worker(state: Arc<ApiState>) {
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(Duration::from_secs(60));
        loop {
            interval.tick().await;
            // Fixed messages only: provider errors/URLs/tokens/document bodies never log.
            if cleanup(&state).await.is_err() {
                tracing::warn!("Drive cleanup deferred");
            }
            if refresh_due(&state).await.is_err() {
                tracing::warn!("Drive refresh deferred");
            }
        }
    });
}
