//! First-party catalog. Private account copies never require the public bundle edge.
use super::{artifacts_v2 as artifacts, platform_v1::new_id};
use crate::{
    artifacts::{access::Caller, error::ArtifactError as Error, ids, MAX_BODY_BYTES},
    services::{app_bundles as bundles, r2::R2Client},
    ApiState,
};
use axum::{
    extract::{Path, Query, State},
    http::{header, HeaderMap, StatusCode},
    response::{
        sse::{Event, KeepAlive, Sse},
        IntoResponse, Response,
    },
    routing::{get, post},
    Json, Router,
};
use chrono::Utc;
use serde::Deserialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use sqlx::{PgConnection, PgPool};
use std::{convert::Infallible, sync::Arc, time::Duration};
type Result<T> = std::result::Result<T, Error>;
type App = State<Arc<ApiState>>;

pub fn routes() -> Router<Arc<ApiState>> {
    Router::new()
        .route("/api/v1/apps/catalog", get(list))
        .route("/api/v1/apps/catalog/:slug", get(detail))
        .route("/api/v1/apps/catalog/:slug/install", post(install))
        .route("/api/v1/apps/install-jobs/:id", get(progress))
        .route("/api/v1/apps/install-jobs/:id/cancel", post(cancel))
        .route("/api/v2/artifacts/:id/catalog/update", post(update))
        .route("/api/v1/staff/catalog/:slug/releases", post(publish))
}
fn missing() -> Error {
    Error::coded(StatusCode::NOT_FOUND, "not_found", "That app or install was not found.")
}
fn unavailable() -> Error {
    Error::coded(
        StatusCode::SERVICE_UNAVAILABLE,
        "unavailable",
        "Could not load this release. Try again.",
    )
}
fn conflict(code: &'static str) -> Error {
    Error::coded(StatusCode::CONFLICT, code, "This changed. Refresh and try again.")
}
fn denied() -> Error {
    Error::coded(StatusCode::FORBIDDEN, "not_entitled", "Not available on your account yet.")
}
fn bad(msg: &str) -> Error {
    Error::coded(StatusCode::BAD_REQUEST, "bad_request", msg)
}
fn reply(code: StatusCode, v: Value) -> Response {
    (code, [(header::CACHE_CONTROL, "private, no-store")], Json(v)).into_response()
}
fn hash(b: &[u8]) -> String {
    hex::encode(Sha256::digest(b))
}
async fn who(state: &ApiState, h: &HeaderMap) -> Result<Caller> {
    if !artifacts::has_credentials(h) {
        return Err(Error::coded(
            StatusCode::UNAUTHORIZED,
            "sign_in_required",
            "Sign in to continue.",
        ));
    }
    artifacts::caller(state, h).await
}
fn eligible(scope: &str, user: Option<&str>) -> bool {
    if scope == "all" {
        return true;
    }
    let Some(id) = user else { return false };
    match scope {
        "staff" => crate::auth::is_admin_user(id),
        "flag:files_drive" => super::me_flags::files_drive_on(id),
        "flag:native_bridge" => super::me_flags::native_bridge_on(id),
        _ => false,
    }
}

fn consent(m: &Value) -> Value {
    let c = &m["capabilities"];
    let mut ids = Vec::<String>::new();
    let mut lines = Vec::new();
    let mut add = |id: &str, text: &str| {
        if !ids.iter().any(|s| s == id) {
            ids.push(id.to_string());
            lines.push(json!({"id":id,"text":text}));
        }
    };
    for (key, text) in [
        ("storage", "Keep this app’s data in your Allternit account."),
        (
            "ai",
            "Use Allternit AI for drafts and summaries. It uses your plan’s AI credits.",
        ),
        ("tasks", "Run chosen actions later, at times you set."),
        ("events", "Receive events for this app."),
        (
            "computer",
            "Run actions on your computer. Opening the app and reading saved data never need it.",
        ),
    ] {
        if c[key] == true {
            add(key, text)
        }
    }
    for item in c["connectors"].as_array().into_iter().flatten() {
        let id = item["connector"].as_str().unwrap_or_default();
        let tools = item["tools"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect::<Vec<_>>()
            .join(", ");
        add(
            &format!("connectors:{id}"),
            &format!("Use your {id} connection for {tools}. You can disconnect it any time."),
        );
    }
    for j in m["jobs"].as_array().into_iter().flatten() {
        if j["kind"] == "computer" {
            add(
                "computer",
                "Run actions on your computer. Opening the app and reading saved data never need it.",
            )
        }
        add(
            &format!("computer.run:{}", j["name"].as_str().unwrap_or_default()),
            j["consent"].as_str().unwrap_or_default(),
        );
    }
    if m["served_from"]["kind"] == "site" {
        add(
            "game.site",
            if m["served_from"]["save_protocol"] == 1 {
                "Play the pinned game. Turn on account saves in the game to sync progress and settings."
            } else {
                "Play from the game’s own site. Saves stay on this device."
            },
        );
    }
    if c["speech"]["interpret"] == true || m["host_view"] == "interpret" {
        add(
            "speech.interpret",
            "Use live interpretation. It uses the microphone only while you run a session.",
        )
    }
    if !m["session"].is_null() || c["session"] == true {
        add(
            "session",
            "Let Gizzi work inside this app. You choose how far it can go, and Stop always works.",
        )
    }
    if m["session"]["modes"]
        .as_array()
        .is_some_and(|a| a.iter().any(|v| v == "auto"))
    {
        add(
            "session.auto",
            "Autonomous lets Gizzi act without asking first. Paper account only. You can stop it any time.",
        )
    }
    if !m["widget"].is_null() {
        add("widget", "Show a widget on your home screen with this app’s data.")
    }
    for e in m["consent"]["extra"].as_array().into_iter().flatten() {
        add(e["id"].as_str().unwrap_or_default(), e["text"].as_str().unwrap_or_default());
    }
    json!({"text_version":"consent/1","capabilities":ids,"lines":lines})
}
fn verify_consent(m: &Value, given: &Value) -> Result<()> {
    let expected = consent(m);
    let required = &expected["capabilities"];
    let accepted = given["accepted_at"]
        .as_str()
        .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok());
    if given["release"] != m["version"]
        || given["text_version"] != "consent/1"
        || given["tier"] != m["tier"]
        || accepted.is_none()
        || !given["capabilities"].as_array().is_some_and(|a| {
            a.len() == required.as_array().unwrap().len() && required.as_array().unwrap().iter().all(|k| a.contains(k))
        })
    {
        return Err(Error::coded(
            StatusCode::BAD_REQUEST,
            "consent_required",
            "Review this release’s permissions.",
        )
        .with("added", required.clone()));
    }
    Ok(())
}
#[derive(Default, Deserialize)]
struct Search {
    q: Option<String>,
    category: Option<String>,
    limit: Option<usize>,
    cursor: Option<String>,
}
async fn list(State(s): App, h: HeaderMap, Query(q): Query<Search>) -> Result<Response> {
    browse(&s, &h, q, None).await
}
async fn detail(State(s): App, h: HeaderMap, Path(slug): Path<String>) -> Result<Response> {
    browse(&s, &h, Search::default(), Some(slug)).await
}
async fn browse(s: &ApiState, h: &HeaderMap, q: Search, slug: Option<String>) -> Result<Response> {
    let user = if artifacts::has_credentials(h) {
        who(s, h).await.ok().map(|u| u.id)
    } else {
        None
    };
    let rows:Vec<(String,String,Value,Option<Value>)>=sqlx::query_as(
 "SELECT c.slug,c.availability,jsonb_build_object('slug',c.slug,'name',c.name,'icon_set',c.icon_set,'category',c.category,'blurb',c.blurb,'availability',c.availability,
 'release',CASE WHEN r.version IS NOT NULL THEN jsonb_build_object('version',r.version,'tier',r.tier,'capabilities',r.capabilities,'jobs',r.jobs,'session',r.session IS NOT NULL,'widget',r.widget IS NOT NULL,'host_view',r.host_view,'notes',r.notes,'published_at',r.published_at,'size_bytes',b.total_bytes,'file_count',b.file_count) END,
 'installed',CASE WHEN a.id IS NOT NULL OR j.id IS NOT NULL THEN jsonb_build_object('artifact_id',coalesce(a.id,j.artifact_id),'release',coalesce(a.catalog_release,j.job->>'release'),'update_available',coalesce(a.catalog_release<>r.version,false),'install_job',j.job) END),
 CASE WHEN $2::text IS NOT NULL THEN r.manifest END
 FROM catalog_apps c LEFT JOIN catalog_app_releases r ON r.app_id=c.id AND r.version=c.current_release
 LEFT JOIN app_bundles b ON b.id=r.bundle_id
 LEFT JOIN artifacts a ON a.catalog_app_id=c.id AND a.owner_id=$1
 LEFT JOIN catalog_job_status j ON j.catalog_app_id=c.id AND j.user_id=$1 AND j.state IN ('queued','copying')
 WHERE c.retired_at IS NULL AND ($2::text IS NULL OR c.slug=$2) AND ($3::text IS NULL OR c.category=$3)
 AND strpos(lower(c.name||' '||c.blurb||' '||c.slug),lower($4))>0 ORDER BY c.sort_order,c.slug")
 .bind(user.as_deref()).bind(&slug).bind(q.category).bind(q.q.unwrap_or_default()).fetch_all(&s.db).await?;
    let mut items = vec![];
    let mut passed = q.cursor.is_none();
    let limit = q.limit.unwrap_or(50).clamp(1, 200);
    let mut next = Value::Null;
    for (key, scope, mut item, m) in rows {
        if !eligible(&scope, user.as_deref()) {
            continue;
        }
        if slug.is_some() {
            item["consent"] = m.as_ref().map(consent).unwrap_or(Value::Null);
            return Ok(reply(StatusCode::OK, item));
        }
        if !passed {
            passed = q.cursor.as_ref() == Some(&key);
            continue;
        }
        if items.len() == limit {
            next = items.last().map(|x: &Value| x["slug"].clone()).unwrap_or_default();
            break;
        }
        items.push(item);
    }
    if slug.is_some() {
        return Err(missing());
    }
    Ok(reply(StatusCode::OK, json!({"items":items,"next_cursor":next})))
}

pub(super) async fn decorate_shelf(db: &PgPool, user: &str, rows: &mut Vec<Value>) -> std::result::Result<(), sqlx::Error> {
    let copies: Vec<(String, Value)> = sqlx::query_as("SELECT id,info FROM catalog_shelf WHERE owner_id=$1")
        .bind(user)
        .fetch_all(db)
        .await?;
    for row in rows.iter_mut() {
        row["catalog"] = copies
            .iter()
            .find(|(id, _)| row["ref"] == id.as_str())
            .map(|(_, v)| v.clone())
            .unwrap_or_default();
    }
    let mut pending:Vec<Value>=sqlx::query_scalar("SELECT jsonb_build_object('kind','artifact','ref',j.artifact_id,'name',c.name,'icon',NULL,'provenance','you','tier',r.tier,'installed',false,'pinned',false,'link','','catalog',jsonb_build_object('slug',c.slug,'release',r.version,'latest',c.current_release,'update_available',false,'follow',true,'diverged',false,'install_job',j.job)) FROM catalog_job_status j JOIN catalog_apps c ON c.id=j.catalog_app_id JOIN catalog_app_releases r ON r.app_id=c.id AND r.version=j.job->>'release' WHERE j.user_id=$1 AND j.state IN ('queued','copying')").bind(user).fetch_all(db).await?;
    pending.append(rows);
    *rows = pending;
    Ok(())
}

struct RequestKey {
    owner: String,
    route: String,
    key: String,
    digest: String,
}
impl RequestKey {
    fn parse(owner: &str, route: String, h: &HeaderMap, body: &Value) -> Result<Self> {
        let key = h
            .get("idempotency-key")
            .and_then(|s| s.to_str().ok())
            .filter(|s| !s.is_empty() && s.len() <= 128)
            .ok_or_else(|| bad("Include an Idempotency-Key."))?;
        Ok(Self {
            owner: owner.into(),
            route,
            key: key.into(),
            digest: hash(bundles::canonical_json(body).as_bytes()),
        })
    }
    async fn previous(&self, db: &mut PgConnection) -> Result<Option<Value>> {
        sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1,203))")
            .bind(format!("{}:{}:{}", self.owner, self.route, self.key))
            .execute(&mut *db)
            .await?;
        let old: Option<(String, Value)> = sqlx::query_as(
            "SELECT digest,reply FROM catalog_requests WHERE user_id=$1 AND route=$2 AND request_key=$3 AND expires_at>now()",
        )
        .bind(&self.owner)
        .bind(&self.route)
        .bind(&self.key)
        .fetch_optional(db)
        .await?;
        match old {
            Some((d, v)) if d == self.digest => Ok(Some(v)),
            Some(_) => Err(conflict("idempotency_conflict")),
            None => Ok(None),
        }
    }
    async fn save(&self, db: &mut PgConnection, out: &Value) -> Result<()> {
        sqlx::query("INSERT INTO catalog_requests(user_id,route,request_key,digest,reply) VALUES($1,$2,$3,$4,$5) ON CONFLICT(user_id,route,request_key) DO UPDATE SET digest=excluded.digest,reply=excluded.reply,expires_at=excluded.expires_at")
 .bind(&self.owner).bind(&self.route).bind(&self.key).bind(&self.digest).bind(out).execute(db).await?;
        Ok(())
    }
}
fn field<'a>(body: &'a Value, key: &str) -> Result<&'a str> {
    body[key]
        .as_str()
        .filter(|v| !v.trim().is_empty() && v.len() <= 240)
        .ok_or_else(|| bad(&format!("Check {key}.")))
}
fn caps(m: &Value) -> Value {
    m.get("capabilities").cloned().unwrap_or_else(|| json!({}))
}
async fn policy(db: &mut PgConnection, org: Option<&str>, m: &Value) -> Result<()> {
    let blocked: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM org_artifact_settings WHERE org_id=$1 AND (NOT enabled OR (NOT connectors AND $2)))",
    )
    .bind(org)
    .bind(m["capabilities"]["connectors"].as_array().is_some_and(|a| !a.is_empty()))
    .fetch_one(db)
    .await?;
    if blocked {
        return Err(denied());
    }
    Ok(())
}

// Release metadata cannot opt unrelated local storage into account sync.
fn game_save_keys(slug: &str) -> Result<Value> {
    match slug {
        "gizzi-rpg" => Ok(json!([
            "gizzi-slot",
            "gizzi-unregistered-v1",
            "gizzi-unregistered-v1.backup",
            "gizzi-slot-2",
            "gizzi-slot-2.backup",
            "gizzi-slot-3",
            "gizzi-slot-3.backup"
        ])),
        "gizzi-brawl" => Ok(json!([
            "stickmanSettings",
            "brawl.ink",
            "brawl.calm",
            "gizzi-brawl.story.v1",
            "gizzi-brawl.story.v1.backup",
            "gizzi-brawl.cup.v1",
            "gizzi-brawl.cup.v1.backup",
            "gizzi-brawl.practice.v1.player",
            "gizzi-brawl.practice.v1.clawd",
            "gizzi-brawl.practice.v1.opencode",
            "gizzi-brawl.practice.v1.kimi",
            "gizzi-brawl.practice.v1.qwen",
            "gizzi-brawl.practice.v1.deepseek",
            "gizzi-brawl.practice.v1.gemini",
            "gizzi-brawl.practice.v1.openclaw",
            "gizzi-brawl.practice.v1.hermes",
            "gizzi-brawl.practice.v1.husk",
            "gizzi-brawl.practice.v1.nemotron",
            "gizzi-brawl.practice.v1.muse",
            "gizzi-brawl.practice.v1.glm",
            "gizzi-brawl.practice.v1.ollama",
            "gizzi-brawl.practice.v1.omp",
            "gizzi-brawl.practice.v1.codex",
            "gizzi-brawl.practice.v1.grok",
            "gizzi-brawl.practice.v1.dot",
            "gizzi-brawl.practice.v1.coda",
            "gizzi-brawl.practice.v1.gems",
            "gizzi-brawl.practice.v1.grokbot",
            "gizzi-brawl.practice.v1.pi",
            "gizzi-brawl.practice.v1.rogue",
            "gizzi-brawl.practice.v1.zest"
        ])),
        _ => Err(denied()),
    }
}

// Only allow the two approved first-party game sites. A deployment alias
// also needs a configured Pages project, never a caller-selected project.
fn site_manifest(slug: &str, version: &str, site: &Value) -> Result<Value> {
    let (origin, project) = match slug {
        "gizzi-rpg" => ("https://gizzirpg.allternit.com", "ALLTERNIT_RPG_PAGES_PROJECT"),
        "gizzi-brawl" => ("https://brawl.allternit.com", "ALLTERNIT_BRAWL_PAGES_PROJECT"),
        _ => return Err(denied()),
    };
    if site["kind"] != "site" || site["origin"] != origin {
        return Err(denied());
    }
    let tag = field(site, "release")?;
    if tag.len() > 80 || !tag.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b)) {
        return Err(bad("Invalid game tag."));
    }
    let mut source = json!({"kind":"site","origin":origin,"release":tag});
    if let Some(value) = site.get("pinned_url") {
        let project = std::env::var(project).map_err(|_| denied())?;
        let url = value.as_str().ok_or_else(denied)?;
        let deployment = url
            .strip_prefix("https://")
            .and_then(|s| s.strip_suffix(format!(".{project}.pages.dev/").as_str()))
            .ok_or_else(denied)?;
        if deployment.len() != 8 || !deployment.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(denied());
        }
        source["pinned_url"] = value.clone();
    }
    if let Some(protocol) = site.get("save_protocol") {
        if protocol != &json!(1) || source.get("pinned_url").is_none() {
            return Err(bad("Account saves require a supported pinned release."));
        }
        let keys = game_save_keys(slug)?;
        source["save_protocol"] = json!(1);
        source["save_keys"] = keys.clone();
        return Ok(json!({
            "version":version, "tier":"app", "served_from":source, "capabilities":{"storage":true},
            "saves":{"localStorage":keys}, "frame_allow":["fullscreen","gamepad","autoplay"]
        }));
    }
    Ok(
        json!({"version":version,"tier":"app","served_from":source,"capabilities":{},"frame_allow":["fullscreen","gamepad","autoplay"]}),
    )
}

async fn publish(State(s): App, h: HeaderMap, Path(slug): Path<String>, Json(body): Json<Value>) -> Result<Response> {
    let caller = who(&s, &h).await?;
    if !crate::auth::is_admin_user(&caller.id) || super::runtime_pairing::device_token_from_headers(&h).is_some() {
        return Err(denied());
    }
    let key = RequestKey::parse(&caller.id, format!("publish/{slug}"), &h, &body)?;

    let version = field(&body, "version")?;
    let notes = body["notes"]
        .as_str()
        .filter(|v| v.len() <= 4000)
        .ok_or_else(|| bad("Check release notes."))?;
    let scope = body["availability"].as_str();
    if scope.is_some_and(|s| !matches!(s, "all" | "staff" | "flag:files_drive" | "flag:native_bridge")) {
        return Err(bad("Unknown availability."));
    }
    if slug.len() < 2
        || slug.len() > 41
        || !slug.as_bytes()[0].is_ascii_lowercase()
        || !slug
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
    {
        return Err(bad("Check the app slug."));
    }
    let mut tx = s.db.begin().await?;
    if let Some(v) = key.previous(&mut tx).await? {
        return Ok(reply(StatusCode::CREATED, v));
    }
    tx.commit().await?;
    let (id, digest, m, html) = if let Some(site) = body.get("served_from") {
        if body.get("bundle_id").is_some() {
            return Err(bad("Choose one release source."));
        }
        let manifest = site_manifest(&slug, version, site)?;
        (
            None,
            None,
            manifest,
            String::from("<p>Open this game in the signed-in Allternit workspace.</p>"),
        )
    } else {
        let id = field(&body, "bundle_id")?;
        let (digest,entry_hash,entry_size):(String,String,i64)=sqlx::query_as(
 "SELECT b.manifest_sha256,f.sha256,f.size_bytes FROM app_bundles b JOIN app_bundle_files f ON f.bundle_id=b.id AND f.path=b.entry WHERE b.id=$1 AND b.owner_id=$2 AND b.state='committed' AND b.staff AND f.mime='text/html' AND b.manifest_sha256 IS NOT NULL")
 .bind(id).bind(&caller.id).fetch_optional(&s.db).await?.ok_or_else(missing)?;
        if entry_size <= 0 || entry_size > MAX_BODY_BYTES as i64 {
            return Err(bad("The private entry must fit in a page."));
        }
        let store = R2Client::from_env().map_err(|_| unavailable())?;
        let m = bundles::read_manifest(&store, &digest).await.map_err(|_| unavailable())?;
        if m["version"] != version
            || (m.get("host_view").is_some()
                && (slug != "interpret" || m["host_view"] != "interpret" || m["capabilities"]["speech"]["interpret"] != true))
        {
            return Err(bad("Check the release version and host view."));
        }
        let html = store
            .get_bounded(bundles::BUCKET, &bundles::blob_key(&entry_hash), entry_size as usize)
            .await
            .map_err(|_| unavailable())?
            .ok_or_else(unavailable)?;
        if html.len() != entry_size as usize || hash(&html) != entry_hash {
            return Err(unavailable());
        }
        let html = String::from_utf8(html).map_err(|_| bad("The app entry must be UTF-8."))?;
        (Some(id), Some(digest), m, html)
    };
    let mut tx = s.db.begin().await?;
    if let Some(v) = key.previous(&mut tx).await? {
        return Ok(reply(StatusCode::CREATED, v));
    }
    if let Some(id) = id {
        sqlx::query_scalar::<_, String>(
        "SELECT id FROM app_bundles WHERE id=$1 AND state='committed' AND manifest_sha256=$2 AND owner_id=$3 AND staff FOR SHARE",
    )
    .bind(id)
    .bind(&digest)
    .bind(&caller.id)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(missing)?;
    }
    if let Some(c) = body.get("create") {
        sqlx::query("INSERT INTO catalog_apps(id,slug,name,icon_set,category,blurb,availability) VALUES($1,$2,$3,$4,$5,$6,$7) ON CONFLICT(slug) DO NOTHING")
 .bind(format!("cat_{}",hex::encode(rand::random::<[u8;6]>()))).bind(&slug).bind(field(c,"name")?).bind(field(c,"icon_set")?).bind(field(c,"category")?).bind(field(c,"blurb")?).bind(scope.unwrap_or("staff")).execute(&mut *tx).await?;
    }
    let app: String = sqlx::query_scalar("SELECT id FROM catalog_apps WHERE slug=$1 AND retired_at IS NULL FOR UPDATE")
        .bind(&slug)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(missing)?;
    let inserted=sqlx::query("INSERT INTO catalog_app_releases(app_id,version,bundle_id,tier,capabilities,jobs,session,widget,host_view,saves,manifest,notes,published_by,entry_html)
 VALUES($1,$2,$3,$4,$5,coalesce($6::jsonb,'[]'),$7,$8,$9,$10,$11,$12,$13,$14) ON CONFLICT DO NOTHING")
 .bind(&app).bind(version).bind(id).bind(field(&m,"tier")?).bind(caps(&m)).bind(m.get("jobs")).bind(m.get("session")).bind(m.get("widget")).bind(m["host_view"].as_str()).bind(m.get("saves")).bind(&m).bind(notes).bind(&caller.id).bind(html).execute(&mut *tx).await?;
    if inserted.rows_affected() != 1 {
        return Err(conflict("release_exists"));
    }
    sqlx::query("UPDATE catalog_apps SET current_release=$2,availability=coalesce($3,availability),updated_at=now() WHERE id=$1")
        .bind(&app)
        .bind(version)
        .bind(scope)
        .execute(&mut *tx)
        .await?;
    let out = json!({"app_id":app,"version":version});
    key.save(&mut tx, &out).await?;
    tx.commit().await?;
    Ok(reply(StatusCode::CREATED, out))
}

async fn install(State(s): App, h: HeaderMap, Path(slug): Path<String>, Json(body): Json<Value>) -> Result<Response> {
    let caller = who(&s, &h).await?;
    let user = &caller.id;
    let key = RequestKey::parse(user, format!("install/{slug}"), &h, &body)?;
    let mut tx = s.db.begin().await?;
    if let Some(v) = key.previous(&mut tx).await? {
        return Ok(reply(StatusCode::ACCEPTED, v));
    }
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1,204))")
        .bind(format!("{user}:{slug}"))
        .execute(&mut *tx)
        .await?;
    let (app,scope,release,m):(String,String,String,Value)=sqlx::query_as(
 "SELECT c.id,c.availability,r.version,r.manifest FROM catalog_apps c JOIN catalog_app_releases r ON c.id=r.app_id AND c.current_release=r.version WHERE c.slug=$1 AND c.retired_at IS NULL FOR SHARE OF c")
 .bind(&slug).fetch_optional(&mut *tx).await?.ok_or_else(missing)?;
    if !eligible(&scope, Some(user)) {
        return Err(denied());
    }
    policy(&mut tx, caller.org_id.as_deref(), &m).await?;
    let existing:Option<Value>=sqlx::query_scalar("SELECT jsonb_build_object('job_id',j.id,'artifact_id',j.artifact_id,'state',j.state) FROM app_install_jobs j LEFT JOIN artifacts a ON a.id=j.artifact_id AND a.owner_id=j.user_id AND a.catalog_app_id=j.catalog_app_id WHERE j.user_id=$1 AND j.catalog_app_id=$2 AND (j.state IN ('queued','copying') OR (j.state='ready' AND a.id IS NOT NULL)) ORDER BY j.created_at DESC LIMIT 1")
 .bind(user).bind(&app).fetch_optional(&mut *tx).await?;
    let out = if let Some(v) = existing {
        v
    } else {
        if body["consent"]["release"] != release.as_str() {
            return Err(conflict("stale_version"));
        }
        verify_consent(&m, &body["consent"])?;
        let job = new_id("ins_");
        let artifact = ids::new_artifact_id();
        sqlx::query("INSERT INTO app_install_jobs(id,user_id,catalog_app_id,release,artifact_id,bytes_total,consent,org_id) VALUES($1,$2,$3,$4,$5,$6,$7,$8)")
 .bind(&job).bind(user).bind(&app).bind(release).bind(&artifact).bind(bundles::canonical_json(&m).len() as i64).bind(&body["consent"]).bind(&caller.org_id).execute(&mut *tx).await?;
        json!({"job_id":job,"artifact_id":artifact,"state":"queued"})
    };
    key.save(&mut tx, &out).await?;
    tx.commit().await?;
    Ok(reply(StatusCode::ACCEPTED, out))
}
async fn job(db: &PgPool, id: &str, user: &str) -> Result<Value> {
    sqlx::query_scalar("SELECT job FROM catalog_job_status WHERE id=$1 AND user_id=$2")
        .bind(id)
        .bind(user)
        .fetch_optional(db)
        .await?
        .ok_or_else(missing)
}
async fn progress(State(s): App, h: HeaderMap, Path(id): Path<String>) -> Result<Response> {
    let user = who(&s, &h).await?.id;
    let first = job(&s.db, &id, &user).await?;
    if !h
        .get(header::ACCEPT)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|a| a.contains("text/event-stream"))
    {
        return Ok(reply(StatusCode::OK, first));
    }
    let stream = futures_util::stream::unfold(
        (s, id, user, Some(first), Value::Null),
        |(s, id, user, initial, last)| async move {
            if !last.is_null() && !matches!(last["state"].as_str(), Some("queued" | "copying")) {
                return None;
            }
            let mut item = initial;
            loop {
                let v = match item.take() {
                    Some(v) => v,
                    None => {
                        tokio::time::sleep(Duration::from_millis(450)).await;
                        job(&s.db, &id, &user).await.ok()?
                    }
                };
                if v != last {
                    let name = if matches!(v["state"].as_str(), Some("queued" | "copying")) {
                        "progress"
                    } else {
                        "done"
                    };
                    return Some((
                        Ok::<Event, Infallible>(Event::default().event(name).data(v.to_string())),
                        (s, id, user, None, v),
                    ));
                }
            }
        },
    );
    let mut response = Sse::new(stream)
        .keep_alive(KeepAlive::new().interval(Duration::from_secs(15)))
        .into_response();
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, header::HeaderValue::from_static("private, no-store"));
    Ok(response)
}
async fn cancel(State(s): App, h: HeaderMap, Path(id): Path<String>) -> Result<Response> {
    let user = who(&s, &h).await?.id;
    let result=sqlx::query("UPDATE app_install_jobs SET state='canceled',updated_at=now() WHERE id=$1 AND user_id=$2 AND state IN ('queued','copying','canceled')").bind(&id).bind(&user).execute(&s.db).await?;
    if result.rows_affected() == 0 {
        job(&s.db, &id, &user).await?;
        return Err(conflict("already_done"));
    }
    Ok(reply(StatusCode::OK, json!({"state":"canceled"})))
}

#[derive(sqlx::FromRow)]
struct Release {
    app_id: String,
    name: String,
    availability: String,
    version: String,
    bundle_id: Option<String>,
    manifest: Value,
    tier: String,
    entry_html: String,
}
async fn release(db: &mut PgConnection, app: &str, v: &str) -> Result<Release> {
    sqlx::query_as("SELECT c.id AS app_id,c.name,c.availability,r.version,r.bundle_id,r.manifest,r.tier,r.entry_html FROM catalog_app_releases r JOIN catalog_apps c ON r.app_id=c.id WHERE c.id=$1 AND r.version=$2 AND c.retired_at IS NULL AND r.entry_html IS NOT NULL FOR SHARE OF c")
 .bind(app).bind(v).fetch_optional(db).await?.ok_or_else(missing)
}
async fn apply(db: &mut PgConnection, owner: &str, org: Option<&str>, id: &str, prior: i32, r: &Release) -> Result<i32> {
    if !eligible(&r.availability, Some(owner)) {
        return Err(denied());
    }
    policy(db, org, &r.manifest).await?;
    let snapshot = caps(&r.manifest);
    let mut runtime = snapshot.clone();
    if let Some(obj) = runtime.as_object_mut() {
        obj.retain(|key, _| matches!(key.as_str(), "storage" | "ai" | "connectors"));
    }
    crate::artifacts::sharing::validate_capabilities(&runtime)?;
    let grants = artifacts::artifact_runtime::capability_set(&snapshot);
    let (bundle_id, meta) = if let Some(source) = r.bundle_id.as_deref() {
        let copy = bundles::copy_for_install(db, source, owner, Utc::now())
            .await
            .map_err(|_| unavailable())?;
        if copy.manifest_sha256 != hash(bundles::canonical_json(&r.manifest).as_bytes()) {
            return Err(unavailable());
        }
        let meta = json!({"bundle_id":copy.bundle_id,"manifest_sha256":copy.manifest_sha256});
        (Some(copy.bundle_id), meta)
    } else if r.manifest["served_from"]["kind"] == "site" {
        (None, json!({"catalog_site":true}))
    } else {
        return Err(unavailable());
    };
    if prior == 0 {
        sqlx::query("INSERT INTO artifacts(id,owner_id,org_id,kind,title,origin,app_name,app_slug,app_install_scope,catalog_app_id,visibility)
 VALUES($1,$2,$3,'page',$4,'{\"surface\":\"catalog\"}'::jsonb,$4,$5,'private',$6,'private')")
 .bind(id).bind(owner).bind(org).bind(&r.name).bind(super::share_links::mint_label(16)).bind(&r.app_id).execute(&mut *db).await?;
    }
    let n = prior + 1;
    // A self-contained private page is served by the existing authenticated host.
    // Its manifest and source bundle are retained in the immutable release tables.
    sqlx::query("INSERT INTO artifact_versions(artifact_id,version,body,body_format,meta,size_bytes,sha256,author_id) VALUES($1,$2,$3,'text/html',$4,$5,$6,$7)")
 .bind(id).bind(n).bind(&r.entry_html).bind(meta).bind(r.entry_html.len() as i32).bind(hash(r.entry_html.as_bytes())).bind(owner).execute(&mut *db).await?;
    sqlx::query("INSERT INTO catalog_versions(artifact_id,version,app_id,release,bundle_id) VALUES($1,$2,$3,$4,$5)")
        .bind(id)
        .bind(n)
        .bind(&r.app_id)
        .bind(&r.version)
        .bind(&bundle_id)
        .execute(&mut *db)
        .await?;
    let changed=sqlx::query("UPDATE artifacts SET current_version=$3,app_pinned_version=$3,app_permission_tier=$4,capabilities=$5,app_capability_snapshot=$6,catalog_release=$7,catalog_diverged=false,updated_at=now() WHERE id=$1 AND owner_id=$2 AND catalog_app_id=$8 AND visibility='private' AND app_install_scope='private'")
 .bind(id).bind(owner).bind(n).bind(&r.tier).bind(&runtime).bind(&snapshot).bind(&r.version).bind(&r.app_id).execute(&mut *db).await?;
    if changed.rows_affected() != 1 {
        return Err(conflict("stale_version"));
    }
    sqlx::query("INSERT INTO app_installs(id,user_id,org_id,app_kind,app_ref,pinned_version,granted_tier,granted_capabilities) VALUES($1,$2,$3,'artifact',$4,$5,$6,$7)
 ON CONFLICT(user_id,app_kind,app_ref) DO UPDATE SET pinned_version=excluded.pinned_version,granted_tier=excluded.granted_tier,granted_capabilities=excluded.granted_capabilities,updated_at=now()")
 .bind(new_id("ain_")).bind(owner).bind(org).bind(id).bind(n).bind(&r.tier).bind(json!(grants)).execute(db).await?;
    Ok(n)
}
fn same_permissions(a: &Value, b: &Value) -> bool {
    [
        "tier",
        "capabilities",
        "jobs",
        "session",
        "widget",
        "consent",
        "host_view",
        "saves",
        "served_from",
        "frame_allow",
        "csp_connect",
    ]
    .iter()
    .all(|k| a[*k] == b[*k])
}
async fn update(State(s): App, h: HeaderMap, Path(id): Path<String>, Json(body): Json<Value>) -> Result<Response> {
    let caller = who(&s, &h).await?;
    let key = RequestKey::parse(&caller.id, format!("update/{id}"), &h, &body)?;
    let mut tx = s.db.begin().await?;
    if let Some(v) = key.previous(&mut tx).await? {
        return Ok(reply(StatusCode::OK, v));
    }
    let (app,version,previous,org,latest):(String,i32,Value,Option<String>,String)=sqlx::query_as(
 "SELECT a.catalog_app_id,a.current_version,r.manifest,a.org_id,c.current_release FROM artifacts a JOIN catalog_apps c ON c.id=a.catalog_app_id JOIN catalog_app_releases r ON r.app_id=c.id AND r.version=a.catalog_release WHERE a.id=$1 AND a.owner_id=$2 AND a.app_slug IS NOT NULL FOR UPDATE OF a")
 .bind(&id).bind(&caller.id).fetch_optional(&mut *tx).await?.ok_or_else(missing)?;
    if body["expected_version"].as_i64() != Some(version as i64) || body["to_release"] != latest.as_str() {
        return Err(conflict("stale_version"));
    }
    if org != caller.org_id {
        return Err(denied());
    }
    let r = release(&mut tx, &app, &latest).await?;
    if !same_permissions(&previous, &r.manifest) || !unchanged_grant(&mut tx, &id, &caller.id, &previous, false).await? {
        verify_consent(&r.manifest, &body["consent"])?;
    }
    let n = apply(&mut tx, &caller.id, org.as_deref(), &id, version, &r).await?;
    let out = json!({"artifact_id":id,"release":latest,"version":n});
    key.save(&mut tx, &out).await?;
    tx.commit().await?;
    Ok(reply(StatusCode::OK, out))
}

// Claim one job at a time. A terminated worker leaves a renewable lease.
// Cancellation races only the final transaction, never a visible half-copy.
async fn finish(db: &PgPool, id: &str) -> Result<()> {
    let mut tx = db.begin().await?;
    let row:Option<(String,Option<String>,String,String,String,Value)>=sqlx::query_as(
 "SELECT user_id,org_id,artifact_id,catalog_app_id,release,consent FROM app_install_jobs WHERE id=$1 AND state='copying' FOR UPDATE")
 .bind(id).fetch_optional(&mut *tx).await?;
    let Some((owner, org, artifact, app, v, given)) = row else {
        return Ok(());
    };
    let r = release(&mut tx, &app, &v).await?;
    verify_consent(&r.manifest, &given)?;
    apply(&mut tx, &owner, org.as_deref(), &artifact, 0, &r).await?;
    sqlx::query("UPDATE app_install_jobs SET state='ready',bytes_done=bytes_total,updated_at=now() WHERE id=$1")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(())
}
async fn tick(db: &PgPool) -> Result<bool> {
    let id:Option<String>=sqlx::query_scalar("UPDATE app_install_jobs SET state='copying',updated_at=now() WHERE id=(
 SELECT id FROM app_install_jobs WHERE state='queued' OR (state='copying' AND updated_at<now()-interval '2 minutes') ORDER BY created_at LIMIT 1 FOR UPDATE SKIP LOCKED) RETURNING id")
 .fetch_optional(db).await?;
    let Some(id) = id else { return Ok(false) };
    if let Err(e) = finish(db, &id).await {
        let code = match e {
            Error::Coded { code, .. } => code,
            _ => "unavailable",
        };
        sqlx::query("UPDATE app_install_jobs SET state='failed',error=$2,updated_at=now() WHERE id=$1 AND state='copying'")
            .bind(&id)
            .bind(code)
            .execute(db)
            .await?;
    }
    Ok(true)
}
// Lock the existing grant through the update. A user can narrow their
// grant independently of a release, so comparing manifests alone is unsafe.
async fn unchanged_grant(db: &mut PgConnection, id: &str, owner: &str, m: &Value, automatic: bool) -> Result<bool> {
    let grant:Option<(String,Value,bool)>=sqlx::query_as("SELECT granted_tier,granted_capabilities,pinned FROM app_installs WHERE user_id=$1 AND app_ref=$2 AND app_kind='artifact' FOR UPDATE")
 .bind(owner).bind(id).fetch_optional(db).await?;
    Ok(grant.is_some_and(|(tier, values, pinned)| {
        (!automatic || !pinned)
            && m["tier"] == tier.as_str()
            && artifacts::artifact_runtime::capability_set(&values) == artifacts::artifact_runtime::capability_set(&caps(m))
    }))
}
async fn follow_one(db: &PgPool, id: &str) -> Result<()> {
    let mut tx = db.begin().await?;
    let row: Option<(String, Option<String>, String, i32, String, Value)> = sqlx::query_as(
        "SELECT a.owner_id,a.org_id,c.id,a.current_version,c.current_release,r.manifest FROM artifacts a
 JOIN catalog_apps c ON c.id=a.catalog_app_id
 JOIN catalog_app_releases r ON r.app_id=c.id AND r.version=a.catalog_release
 WHERE a.id=$1 AND a.catalog_follow AND NOT a.catalog_diverged AND a.app_pinned_version=a.current_version
 AND a.app_slug IS NOT NULL AND a.visibility='private' AND a.app_install_scope='private'
 AND c.retired_at IS NULL AND a.catalog_release<>c.current_release FOR UPDATE OF a SKIP LOCKED",
    )
    .bind(id)
    .fetch_optional(&mut *tx)
    .await?;
    let Some((owner, org, app, v, latest, old)) = row else {
        return Ok(());
    };
    let r = release(&mut tx, &app, &latest).await?;
    if same_permissions(&old, &r.manifest)
        && eligible(&r.availability, Some(&owner))
        && unchanged_grant(&mut tx, id, &owner, &old, true).await?
    {
        apply(&mut tx, &owner, org.as_deref(), id, v, &r).await?;
        tx.commit().await?;
    }
    Ok(())
}
async fn follow(db: &PgPool, cursor: &mut String) -> Result<()> {
    let ids:Vec<String>=sqlx::query_scalar("SELECT a.id FROM artifacts a JOIN catalog_apps c ON c.id=a.catalog_app_id WHERE a.id>$1 AND a.catalog_follow AND NOT a.catalog_diverged AND c.retired_at IS NULL AND a.catalog_release<>c.current_release ORDER BY a.id LIMIT 32")
 .bind(cursor.as_str()).fetch_all(db).await?;
    *cursor = if ids.len() == 32 { ids[31].clone() } else { String::new() };
    for id in ids {
        if follow_one(db, &id).await.is_err() {
            tracing::warn!("catalog update skipped");
        }
    }
    sqlx::query("DELETE FROM catalog_requests WHERE expires_at<=now()")
        .execute(db)
        .await?;
    Ok(())
}
pub fn start_worker(db: PgPool) {
    tokio::spawn(async move {
        let mut cursor = String::new();
        let mut next = tokio::time::Instant::now();
        while !db.is_closed() {
            if next <= tokio::time::Instant::now() {
                if follow(&db, &mut cursor).await.is_err() {
                    tracing::warn!("catalog follow pass unavailable");
                }
                next = tokio::time::Instant::now() + Duration::from_secs(60);
            }
            match tick(&db).await {
                Ok(true) => continue,
                Ok(false) => tokio::time::sleep(Duration::from_secs(1)).await,
                Err(_) => tokio::time::sleep(Duration::from_secs(10)).await,
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::routes::test_support::{test_state, MockGateway};

    fn manifest() -> Value {
        json!({"version":"1.0.0","tier":"app","capabilities":{"storage":true}})
    }

    fn accepted() -> Value {
        json!({"release":"1.0.0","tier":"app","text_version":"consent/1","capabilities":["storage"],"accepted_at":"2026-12-19T00:00:00Z"})
    }

    #[test]
    fn game_source_is_not_a_general_url_launcher() {
        let site = json!({"kind":"site","origin":"https://brawl.allternit.com","release":"review"});
        assert!(site_manifest("gizzi-brawl", "1.0.0", &site).is_ok());
        assert!(site_manifest("gizzi-rpg", "1.0.0", &site).is_err());
        assert!(site_manifest("other", "1.0.0", &site).is_err());
    }
    #[test]
    fn game_saves_require_a_pin_and_an_explicit_storage_grant() {
        let site = json!({"kind":"site","origin":"https://brawl.allternit.com","release":"v1","save_protocol":1});
        assert!(site_manifest("gizzi-brawl", "1.0.0", &site).is_err());
        let mut m = manifest();
        m["served_from"] = site;
        assert!(verify_consent(&m, &accepted()).is_err());
        let mut approval = accepted();
        approval["capabilities"] = json!(["storage", "game.site"]);
        assert!(verify_consent(&m, &approval).is_ok());
        assert_eq!(game_save_keys("gizzi-rpg").unwrap().as_array().unwrap().len(), 7);
        assert_eq!(game_save_keys("gizzi-brawl").unwrap().as_array().unwrap().len(), 31);
        assert!(game_save_keys("unknown").is_err());
    }

    #[test]
    fn permission_changes_require_review() {
        let m = manifest();
        assert!(verify_consent(&m, &accepted()).is_ok());
        for key in ["release", "tier", "accepted_at", "capabilities", "text_version"] {
            let mut record = accepted();
            record[key] = Value::Null;
            assert!(verify_consent(&m, &record).is_err());
        }
        let mut changed = m.clone();
        changed["capabilities"]["ai"] = json!(true);
        assert!(!same_permissions(&m, &changed));
        assert!(verify_consent(&changed, &accepted()).is_err());
        assert!(!eligible("flag:unknown", Some("user")));
    }

    #[tokio::test]
    async fn private_install_is_atomic_and_scoped() {
        let state = test_state(Arc::new(MockGateway::new(None, vec![]))).await;
        let db = &state.db;
        let mut tx = db.begin().await.unwrap();
        sqlx::query("SELECT set_config('search_path',quote_ident(current_schema()) || ', public',true)")
            .execute(&mut *tx)
            .await
            .unwrap();
        for migration in [
            include_str!("../../migrations_pg/085_artifacts_v2.sql"),
            include_str!("../../migrations_pg/161_apps_mcp_2026.sql"),
            include_str!("../../migrations_pg/201_app_bundles.sql"),
            include_str!("../../migrations_pg/202_catalog_apps.sql"),
        ] {
            sqlx::raw_sql(migration).execute(&mut *tx).await.unwrap();
        }
        tx.commit().await.unwrap();
        sqlx::query("INSERT INTO app_bundles(id,owner_id,entry,state,manifest_sha256) VALUES('bundle','staff','index.html','committed',$1)")
            .bind(hash(bundles::canonical_json(&manifest()).as_bytes())).execute(db).await.unwrap();
        sqlx::query("INSERT INTO catalog_apps(id,slug,name,icon_set,category,blurb,current_release) VALUES('cat','review','Review','review','test','Test','1.0.0')").execute(db).await.unwrap();
        sqlx::query("INSERT INTO catalog_app_releases(app_id,version,bundle_id,tier,manifest,published_by,entry_html) VALUES('cat','1.0.0','bundle','app',$1,'staff','<main>Test</main>')").bind(manifest()).execute(db).await.unwrap();
        for (id, status) in [("stop", "canceled"), ("start", "copying")] {
            sqlx::query("INSERT INTO app_install_jobs(id,user_id,catalog_app_id,release,artifact_id,state,consent) VALUES($1,'owner','cat','1.0.0','copy',$2,$3)").bind(id).bind(status).bind(accepted()).execute(db).await.unwrap();
            finish(db, id).await.unwrap();
            assert!(job(db, id, "other").await.is_err());
            assert_eq!(
                job(db, id, "owner").await.unwrap()["state"],
                if status == "canceled" { "canceled" } else { "ready" }
            );
        }
        let (visibility, version, edited): (String, i32, bool) = sqlx::query_as(
            "SELECT visibility,current_version,catalog_diverged FROM artifacts WHERE id='copy' AND owner_id='owner'",
        )
        .fetch_one(db)
        .await
        .unwrap();
        assert_eq!((visibility.as_str(), version, edited), ("private", 1, false));
        let mut tx = db.begin().await.unwrap();
        assert!(unchanged_grant(&mut tx, "copy", "owner", &manifest(), true).await.unwrap());
        sqlx::query("UPDATE app_installs SET granted_capabilities='[]' WHERE app_ref='copy'")
            .execute(&mut *tx)
            .await
            .unwrap();
        assert!(!unchanged_grant(&mut tx, "copy", "owner", &manifest(), true).await.unwrap());
        let diverged: bool =
            sqlx::query_scalar("UPDATE artifacts SET current_version=2 WHERE id='copy' RETURNING catalog_diverged")
                .fetch_one(&mut *tx)
                .await
                .unwrap();
        assert!(diverged);
    }
}
