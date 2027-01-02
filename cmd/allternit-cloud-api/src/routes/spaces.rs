//! Spaces (beta), migration 181; handoffs/projects-redesign-2026-12-07/CONTRACT.md section 2.
//!
//! A team space is a shelf a group shares. Everyone on it sees the projects
//! and artifacts placed there, so nobody has to share each project one by one.
//! Each person also has one implicit private space, id `"private"`, which has
//! no row and always exists. With the client's `spaces` beta flag off, nothing
//! calls these routes; every answer is harmless when unused (the list is just
//! the private space).
//!
//! Built on G6 org sharing (migration 172, `account_projects.rs`): a project in
//! a team space shows to its members as the same read-only summary G6 shares
//! with an org (title, description, instructions, cover, owner name). Never
//! threads or files; threads stay with the owner's computer.
//!
//! - `GET    /api/v1/spaces` → `{spaces:[Space]}`, private first
//! - `POST   /api/v1/spaces` `{name, color?, logo?}` → 201 Space (caller is its owner)
//! - `GET    /api/v1/spaces/:id` → Space (members only, else 404)
//! - `PATCH  /api/v1/spaces/:id` `{name?, color?, logo?}` → Space (owner role)
//! - `DELETE /api/v1/spaces/:id` → trash item (owner role; soft delete, kind `space`)
//! - `POST   /api/v1/spaces/:id/members` `{email, role?}` → Space (owner role; adds or changes a role)
//! - `DELETE /api/v1/spaces/:id/members/:user_id` → `{space_id, user_id, removed}` (owner role)
//! - `GET    /api/v1/spaces/:id/items?type=project|artifact|folder&folder_id=` → `{items:[SpaceItem]}`
//! - `POST   /api/v1/spaces/:id/folders` `{name}` → 201 folder (any member)
//! - `PATCH  /api/v1/spaces/:id/folders/:folder_id` `{name}` / `DELETE` → folder / `{id, removed}` (its maker or an owner)
//! - `PUT    /api/v1/projects/:id/space` `{space_id, title?, description?, instructions?, cover?, color?, mode?, waiting_count?}`
//!   → `{id, space_id, item?}` (`"private"` takes it back). A computer project sends its
//!   summary (allternit-api `project_space.rs` does, signed); a cloud project's comes from its row.
//! - `PATCH  /api/v1/projects/:id/space` `{title, description?, instructions?}` refreshes an existing computer summary only
//! - `PUT    /api/v1/artifacts/:id/space` `{space_id, folder_id?}` → `{id, space_id, folder_id}` (artifact owner)
//! - `GET    /api/v1/spaces/trash` → `{items:[TrashItem], next_cursor:null}` (spaces the caller owns)
//! - `POST   /api/v1/trash/space/:id/restore` → `{id, kind}` · `DELETE /api/v1/trash/space/:id` → purge now
//!
//! Roles: `owner` renames, deletes, restores and changes members; the space's
//! maker always stays an owner. `member` sees, places their own items and
//! makes folders. When an owner removes a member, their items go back to
//! their private space. A deleted space's items show in their owners' private
//! spaces until it is restored; the hourly purge (`start_space_purge_task`)
//! removes it 30 days after the delete.
//!
//! Auth: a signed-in Clerk session or a paired runtime's signed request
//! (`account_projects::member`), never an API token. Errors are
//! `{error:{code, message}}`. Erased with the account (`account_erase.rs`).

use std::collections::HashMap;
use std::sync::Arc;

use axum::{
    body::Bytes,
    extract::{Path, Query, State},
    http::{header, HeaderMap, HeaderValue, Method, StatusCode, Uri},
    response::{IntoResponse, Response},
    routing::{delete, get, patch, post, put},
    Json, Router,
};
use base64::{engine::general_purpose::STANDARD, Engine as _};
use chrono::{DateTime, Duration, SecondsFormat, Utc};
use serde::Deserialize;
use serde_json::{json, Map, Value};
use sqlx::{PgPool, Postgres, Transaction};

use crate::routes::account_projects::{member, Member};
use crate::ApiState;

pub const PRIVATE: &str = "private";
const DEFAULT_COLOR: &str = "#3b82f6";
const PRIVATE_COLOR: &str = "#5c5c5a";
const MAX_NAME_CHARS: usize = 80;
const MAX_TITLE_CHARS: usize = 200;
const MAX_DESCRIPTION_CHARS: usize = 2_000;
const MAX_INSTRUCTIONS_CHARS: usize = 50_000;
const MAX_COVER_CHARS: usize = 2_048;
const MAX_OWNED_SPACES: i64 = 50;
const MAX_MEMBERS: i64 = 100;
const MAX_FOLDERS: i64 = 200;
const ITEM_LIMIT: i64 = 500;
const UNDO_SECONDS: i64 = 10;
const PURGE_DAYS: i64 = 30;
const MODES: [&str; 4] = ["chat", "code", "design", "bot"];

pub fn routes() -> Router<Arc<ApiState>> {
    Router::new()
        .route("/api/v1/spaces", get(list).post(create))
        .route("/api/v1/spaces/trash", get(trash_list))
        .route("/api/v1/spaces/:id", get(fetch).patch(update).delete(remove))
        .route("/api/v1/spaces/:id/members", post(add_member))
        .route("/api/v1/spaces/:id/members/:user_id", delete(remove_member))
        .route("/api/v1/spaces/:id/items", get(items))
        .route("/api/v1/spaces/:id/folders", post(create_folder))
        .route("/api/v1/spaces/:id/folders/:folder_id", patch(rename_folder).delete(delete_folder))
        .route("/api/v1/projects/:id/space", put(place_project).patch(refresh_project))
        .route("/api/v1/artifacts/:id/space", put(place_artifact))
        .route("/api/v1/trash/space/:id/restore", post(restore))
        .route("/api/v1/trash/space/:id", delete(purge_now))
}

// ---------------------------------------------------------------------------
// Answers
// ---------------------------------------------------------------------------

fn fail(status: StatusCode, code: &str, message: &str) -> Response {
    (status, Json(json!({ "error": { "code": code, "message": message } }))).into_response()
}

fn db_err(e: sqlx::Error) -> Response {
    tracing::error!("spaces: database error: {e}");
    fail(StatusCode::INTERNAL_SERVER_ERROR, "internal", "Something went wrong. Try again.")
}

fn missing() -> Response {
    fail(StatusCode::NOT_FOUND, "not_found", "No such space.")
}

fn not_owner() -> Response {
    fail(StatusCode::FORBIDDEN, "not_owner", "Only an owner of this space can do that.")
}

fn private_space() -> Response {
    fail(StatusCode::BAD_REQUEST, "private_space", "Your private space can't be deleted or shared.")
}

fn bad(code: &str, message: &str) -> Response {
    fail(StatusCode::BAD_REQUEST, code, message)
}

fn reply(result: Result<Response, Response>) -> Response {
    let mut response = result.unwrap_or_else(|r| r);
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("private, no-store"));
    response
}

fn ts(at: DateTime<Utc>) -> String {
    at.to_rfc3339_opts(SecondsFormat::Secs, true)
}

// ---------------------------------------------------------------------------
// Input
// ---------------------------------------------------------------------------

/// A space in a path: the caller's private space, or a team space's UUID.
#[derive(Debug, Clone, PartialEq)]
enum SpaceRef {
    Private,
    Team(String),
}

fn space_ref(id: &str) -> Result<SpaceRef, Response> {
    if id == PRIVATE {
        return Ok(SpaceRef::Private);
    }
    uuid::Uuid::parse_str(id).map(|u| SpaceRef::Team(u.to_string())).map_err(|_| missing())
}

fn object(body: &[u8], shape: &str) -> Result<Map<String, Value>, Response> {
    if body.is_empty() {
        return Ok(Map::new());
    }
    match serde_json::from_slice::<Value>(body) {
        Ok(Value::Object(map)) => Ok(map),
        _ => Err(bad("bad_body", &format!("Expected a JSON body {shape}."))),
    }
}

fn text<'a>(map: &'a Map<String, Value>, key: &str) -> Result<Option<&'a str>, Response> {
    match map.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => Ok(Some(s)),
        Some(_) => Err(bad("bad_body", &format!("{key} must be a string."))),
    }
}

fn clean_name(name: Option<&str>, field: &str) -> Result<String, Response> {
    let name = name.map(str::trim).unwrap_or("");
    if name.is_empty() {
        return Err(bad("bad_name", &format!("{field} can't be empty.")));
    }
    if name.chars().count() > MAX_NAME_CHARS {
        return Err(bad("bad_name", &format!("{field} holds at most {MAX_NAME_CHARS} characters.")));
    }
    Ok(name.to_string())
}

/// `#rrggbb`, lower-cased.
fn clean_color(color: &str) -> Result<String, Response> {
    let c = color.trim();
    let ok = c.len() == 7 && c.starts_with('#') && c[1..].bytes().all(|b| b.is_ascii_hexdigit());
    if ok {
        Ok(c.to_ascii_lowercase())
    } else {
        Err(bad("bad_color", "color is a hex color like #3b82f6."))
    }
}

/// Embedded raster identity only: no URLs, SVG scripts or tracking requests.
fn clean_logo(value: Option<&str>) -> Result<Option<String>, Response> {
    let Some(value) = value.filter(|v| !v.is_empty()) else { return Ok(None) };
    if value.len() > 65_536 { return Err(bad("bad_logo", "Logo must fit in 64 KiB. Choose a smaller image.")); }
    let (payload, png) = if let Some(v) = value.strip_prefix("data:image/png;base64,") { (v, true) }
        else if let Some(v) = value.strip_prefix("data:image/jpeg;base64,") { (v, false) }
        else { return Err(bad("bad_logo", "Logo must be a base64 PNG or JPEG.")) };
    let bytes = STANDARD.decode(payload).map_err(|_| bad("bad_logo", "Logo is not valid base64."))?;
    let valid = if png { bytes.starts_with(b"\x89PNG\r\n\x1a\n") && bytes.len() >= 24 }
        else { bytes.starts_with(&[0xff, 0xd8, 0xff]) && bytes.ends_with(&[0xff, 0xd9]) && bytes.len() >= 12 };
    if !valid { return Err(bad("bad_logo", "Logo does not match its image type.")); }
    let dimensions = if png && &bytes[12..16] == b"IHDR" {
        Some((u32::from_be_bytes(bytes[16..20].try_into().unwrap()), u32::from_be_bytes(bytes[20..24].try_into().unwrap())))
    } else if !png {
        // Read JPEG frame dimensions before any client decodes the image.
        let mut at = 2; let mut dimensions = None;
        while at + 4 <= bytes.len() && bytes[at] == 0xff {
            while at < bytes.len() && bytes[at] == 0xff { at += 1; }
            let Some(&marker) = bytes.get(at) else { break }; at += 1;
            if marker == 0xda || marker == 0xd9 { break }
            if marker == 0x01 || (0xd0..=0xd7).contains(&marker) { continue }
            if at + 2 > bytes.len() { break }
            let len = u16::from_be_bytes([bytes[at], bytes[at + 1]]) as usize;
            if len < 2 || at + len > bytes.len() { break }
            if matches!(marker, 0xc0 | 0xc1 | 0xc2 | 0xc3 | 0xc5 | 0xc6 | 0xc7 | 0xc9 | 0xca | 0xcb | 0xcd | 0xce | 0xcf) && len >= 7 {
                dimensions = Some((u16::from_be_bytes([bytes[at + 5], bytes[at + 6]]) as u32, u16::from_be_bytes([bytes[at + 3], bytes[at + 4]]) as u32));
                break;
            }
            at += len;
        }
        dimensions
    } else { None };
    if !matches!(dimensions, Some((1..=1024, 1..=1024))) {
        return Err(bad("bad_logo", "Logo dimensions must be between 1 and 1024 pixels."));
    }
    Ok(Some(value.to_string()))
}

fn clean_text(field: &str, value: Option<&str>, max: usize) -> Result<Option<String>, Response> {
    let Some(value) = value.map(str::trim).filter(|v| !v.is_empty()) else { return Ok(None) };
    if value.chars().count() > max {
        return Err(bad("bad_body", &format!("{field} holds at most {max} characters.")));
    }
    Ok(Some(value.to_string()))
}

/// A project id: a cloud project's UUID, or a computer's id
/// (`valid_project_id` in allternit-api: 1-128 of `[A-Za-z0-9_-]`).
fn valid_item_id(id: &str) -> bool {
    (1..=128).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

// ---------------------------------------------------------------------------
// Membership
// ---------------------------------------------------------------------------

/// A live team space the caller belongs to, with the caller's role.
struct Team {
    id: String,
    name: String,
    color: String,
    logo: Option<String>,
    maker: String,
    role: String,
    created_at: DateTime<Utc>,
}

impl Team {
    fn is_owner(&self) -> bool {
        self.role == "owner"
    }
}

type TeamRow = (String, String, String, String, String, DateTime<Utc>, Option<String>);

fn team((id, name, color, maker, role, created_at, logo): TeamRow) -> Team {
    Team { id, name, color, maker, role, created_at, logo }
}

/// The caller's view of a live team space; 404 when it is deleted or the
/// caller is not on it (existence is never revealed).
async fn team_of(db: &PgPool, id: &str, user: &str) -> Result<Team, Response> {
    let row: Option<TeamRow> = sqlx::query_as(
        "SELECT s.id::text, s.name, s.color, s.owner_user_id, m.role, s.created_at, s.logo \
         FROM spaces s JOIN space_members m ON m.space_id = s.id AND m.user_id = $2 \
         WHERE s.id = $1::uuid AND s.deleted_at IS NULL",
    )
    .bind(id)
    .bind(user)
    .fetch_optional(db)
    .await
    .map_err(db_err)?;
    row.map(team).ok_or_else(missing)
}

/// Serialize team writes with member removal and deletion. Membership is
/// checked after taking the space row lock, and held through the mutation.
async fn lock_team(db: &PgPool, id: &str, user: &str) -> Result<(Transaction<'static, Postgres>, Team), Response> {
    let mut tx = db.begin().await.map_err(db_err)?;
    let locked: Option<String> = sqlx::query_scalar(
        "SELECT id::text FROM spaces WHERE id = $1::uuid AND deleted_at IS NULL FOR UPDATE",
    )
    .bind(id)
    .fetch_optional(&mut *tx)
    .await
    .map_err(db_err)?;
    if locked.is_none() {
        return Err(missing());
    }
    let row: Option<TeamRow> = sqlx::query_as(
        "SELECT s.id::text, s.name, s.color, s.owner_user_id, m.role, s.created_at, s.logo \
         FROM spaces s JOIN space_members m ON m.space_id = s.id AND m.user_id = $2 \
         WHERE s.id = $1::uuid AND s.deleted_at IS NULL",
    )
    .bind(id)
    .bind(user)
    .fetch_optional(&mut *tx)
    .await
    .map_err(db_err)?;
    Ok((tx, row.map(team).ok_or_else(missing)?))
}

async fn lock_owned_team(db: &PgPool, id: &str, who: &Member) -> Result<(Transaction<'static, Postgres>, Team), Response> {
    let SpaceRef::Team(id) = space_ref(id)? else { return Err(private_space()) };
    let (tx, t) = lock_team(db, &id, &who.user).await?;
    if !t.is_owner() {
        return Err(not_owner());
    }
    Ok((tx, t))
}

type MemberRow = (String, String, Option<String>, Option<String>, Option<String>, String);

/// Members of the given spaces, owners first, keyed by space id.
async fn members_of(db: &PgPool, ids: &[String]) -> Result<HashMap<String, Vec<Value>>, Response> {
    let mut out: HashMap<String, Vec<Value>> = HashMap::new();
    if ids.is_empty() {
        return Ok(out);
    }
    let rows: Vec<MemberRow> = sqlx::query_as(
        "SELECT m.space_id::text, m.user_id, u.name, u.email, u.avatar_url, m.role \
         FROM space_members m LEFT JOIN users u ON u.id = m.user_id \
         WHERE m.space_id::text = ANY($1) ORDER BY (m.role = 'owner') DESC, m.created_at, m.user_id",
    )
    .bind(ids)
    .fetch_all(db)
    .await
    .map_err(db_err)?;
    for (space, user_id, name, email, avatar, role) in rows {
        out.entry(space).or_default().push(json!({
            "user_id": user_id,
            "name": name.unwrap_or_default(),
            "email": email.unwrap_or_default(),
            "avatar_url": avatar,
            "role": role,
        }));
    }
    Ok(out)
}

fn team_json(t: &Team, members: Vec<Value>) -> Value {
    json!({
        "id": t.id,
        "name": t.name,
        "color": t.color,
        "logo": t.logo,
        "identity_version": 1,
        "kind": "team",
        "role": t.role,
        "members": members,
        "created_at": ts(t.created_at),
    })
}

async fn team_space_json(db: &PgPool, t: &Team) -> Result<Value, Response> {
    let mut members = members_of(db, std::slice::from_ref(&t.id)).await?;
    Ok(team_json(t, members.remove(&t.id).unwrap_or_default()))
}

/// The implicit private space: only the caller.
async fn private_json(db: &PgPool, who: &Member) -> Result<Value, Response> {
    let me: Option<(Option<String>, Option<String>, Option<String>, Option<DateTime<Utc>>)> =
        sqlx::query_as("SELECT name, email, avatar_url, created_at FROM users WHERE id = $1")
            .bind(&who.user)
            .fetch_optional(db)
            .await
            .map_err(db_err)?;
    let (name, email, avatar, created) = me.unwrap_or((None, None, None, None));
    let profile: Option<(String, String, Option<String>)> = sqlx::query_as(
        "SELECT name, color, logo FROM space_private_profiles WHERE user_id = $1")
        .bind(&who.user).fetch_optional(db).await.map_err(db_err)?;
    let (space_name, color, logo) = profile.unwrap_or(("Private".into(), PRIVATE_COLOR.into(), None));
    Ok(json!({
        "id": PRIVATE,
        "name": space_name,
        "color": color,
        "logo": logo,
        "identity_version": 1,
        "kind": "private",
        "role": "owner",
        "members": [{
            "user_id": who.user,
            "name": name.or_else(|| who.name.clone()).unwrap_or_default(),
            "email": email.unwrap_or_default(),
            "avatar_url": avatar,
            "role": "owner",
        }],
        "created_at": ts(created.unwrap_or_else(Utc::now)),
    }))
}

// ---------------------------------------------------------------------------
// Spaces
// ---------------------------------------------------------------------------

async fn list(State(state): State<Arc<ApiState>>, headers: HeaderMap, method: Method, uri: Uri) -> Response {
    reply(async {
        let who = member(&state, &headers, &method, &uri, &[]).await?;
        let rows: Vec<TeamRow> = sqlx::query_as(
            "SELECT s.id::text, s.name, s.color, s.owner_user_id, m.role, s.created_at, s.logo \
             FROM spaces s JOIN space_members m ON m.space_id = s.id AND m.user_id = $1 \
             WHERE s.deleted_at IS NULL ORDER BY lower(s.name), s.created_at",
        )
        .bind(&who.user)
        .fetch_all(&state.db)
        .await
        .map_err(db_err)?;
        let teams: Vec<Team> = rows.into_iter().map(team).collect();
        let ids: Vec<String> = teams.iter().map(|t| t.id.clone()).collect();
        let mut members = members_of(&state.db, &ids).await?;
        let mut spaces = vec![private_json(&state.db, &who).await?];
        for t in &teams {
            spaces.push(team_json(t, members.remove(&t.id).unwrap_or_default()));
        }
        Ok(Json(json!({ "spaces": spaces })).into_response())
    }
    .await)
}

async fn create(State(state): State<Arc<ApiState>>, headers: HeaderMap, method: Method, uri: Uri, body: Bytes) -> Response {
    reply(async {
        let who = member(&state, &headers, &method, &uri, &body).await?;
        if body.len() > 70_000 { return Err(bad("bad_body", "Workspace identity is too large.")); }
        let map = object(&body, "{name, color?, logo?}")?;
        let logo = clean_logo(text(&map, "logo")?)?;
        let name = clean_name(text(&map, "name")?, "name")?;
        if name.eq_ignore_ascii_case(PRIVATE) || name.eq_ignore_ascii_case("Private space") {
            return Err(bad("bad_name", "Pick another name: your private space already has it."));
        }
        let color = match text(&map, "color")? {
            Some(c) => clean_color(c)?,
            None => DEFAULT_COLOR.to_string(),
        };
        let owned: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM spaces WHERE owner_user_id = $1 AND deleted_at IS NULL")
            .bind(&who.user)
            .fetch_one(&state.db)
            .await
            .map_err(db_err)?;
        if owned >= MAX_OWNED_SPACES {
            return Err(fail(StatusCode::CONFLICT, "space_limit", "You can own at most 50 spaces."));
        }
        let id = uuid::Uuid::new_v4().to_string();
        let mut tx = state.db.begin().await.map_err(db_err)?;
        let created: DateTime<Utc> = sqlx::query_scalar(
            "INSERT INTO spaces (id, owner_user_id, name, color, logo) VALUES ($1::uuid, $2, $3, $4, $5) RETURNING created_at",
        )
        .bind(&id)
        .bind(&who.user)
        .bind(&name)
        .bind(&color)
        .bind(&logo)
        .fetch_one(&mut *tx)
        .await
        .map_err(db_err)?;
        sqlx::query("INSERT INTO space_members (space_id, user_id, role) VALUES ($1::uuid, $2, 'owner')")
            .bind(&id)
            .bind(&who.user)
            .execute(&mut *tx)
            .await
            .map_err(db_err)?;
        tx.commit().await.map_err(db_err)?;
        let t = Team { id, name, color, logo, maker: who.user.clone(), role: "owner".into(), created_at: created };
        let space = team_space_json(&state.db, &t).await?;
        Ok((StatusCode::CREATED, Json(space)).into_response())
    }
    .await)
}

async fn fetch(State(state): State<Arc<ApiState>>, headers: HeaderMap, method: Method, uri: Uri, Path(id): Path<String>) -> Response {
    reply(async {
        let who = member(&state, &headers, &method, &uri, &[]).await?;
        match space_ref(&id)? {
            SpaceRef::Private => Ok(Json(private_json(&state.db, &who).await?).into_response()),
            SpaceRef::Team(id) => {
                let t = team_of(&state.db, &id, &who.user).await?;
                Ok(Json(team_space_json(&state.db, &t).await?).into_response())
            }
        }
    }
    .await)
}

async fn update(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    method: Method,
    uri: Uri,
    Path(id): Path<String>,
    body: Bytes,
) -> Response {
    reply(async {
        let who = member(&state, &headers, &method, &uri, &body).await?;
        if body.len() > 70_000 { return Err(bad("bad_body", "Workspace identity is too large.")); }
        let map = object(&body, "{name?, color?, logo?}")?;
        let name = if map.contains_key("name") { Some(clean_name(text(&map, "name")?, "name")?) } else { None };
        let color = text(&map, "color")?.map(clean_color).transpose()?;
        let logo = clean_logo(text(&map, "logo")?)?;
        let set_logo = map.contains_key("logo");
        if id == PRIVATE {
            // One atomic upsert: concurrent partial edits preserve omitted fields.
            sqlx::query("INSERT INTO space_private_profiles (user_id, name, color, logo) VALUES ($1, COALESCE($2, 'Private'), COALESCE($3, '#5c5c5a'), $4) ON CONFLICT (user_id) DO UPDATE SET name = COALESCE($2, space_private_profiles.name), color = COALESCE($3, space_private_profiles.color), logo = CASE WHEN $5 THEN $4 ELSE space_private_profiles.logo END")
                .bind(&who.user).bind(&name).bind(&color).bind(&logo).bind(set_logo)
                .execute(&state.db).await.map_err(db_err)?;
            return Ok(Json(private_json(&state.db, &who).await?).into_response());
        }
        let (mut tx, mut t) = lock_owned_team(&state.db, &id, &who).await?;
        if map.contains_key("name") {
            t.name = clean_name(text(&map, "name")?, "name")?;
        }
        if let Some(color) = text(&map, "color")? {
            t.color = clean_color(color)?;
        }
        if set_logo { t.logo = logo; }
        sqlx::query("UPDATE spaces SET name = $2, color = $3, logo = $4, updated_at = now() WHERE id = $1::uuid AND deleted_at IS NULL")
            .bind(&t.id)
            .bind(&t.name)
            .bind(&t.color)
            .bind(&t.logo)
            .execute(&mut *tx)
            .await
            .map_err(db_err)?;
        tx.commit().await.map_err(db_err)?;
        Ok(Json(team_space_json(&state.db, &t).await?).into_response())
    }
    .await)
}

fn trash_json(id: &str, name: &str, deleted_at: DateTime<Utc>) -> Value {
    json!({
        "id": id,
        "kind": "space",
        "name": name,
        "deleted_at": ts(deleted_at),
        "undo_until": ts(deleted_at + Duration::seconds(UNDO_SECONDS)),
        "purge_at": ts(deleted_at + Duration::days(PURGE_DAYS)),
    })
}

/// Soft delete (trash kind `space`): hidden from every list and get at once;
/// `POST /api/v1/trash/space/:id/restore` brings it back until the purge.
async fn remove(State(state): State<Arc<ApiState>>, headers: HeaderMap, method: Method, uri: Uri, Path(id): Path<String>) -> Response {
    reply(async {
        let who = member(&state, &headers, &method, &uri, &[]).await?;
        let (mut tx, t) = lock_owned_team(&state.db, &id, &who).await?;
        let deleted: DateTime<Utc> = sqlx::query_scalar(
            "UPDATE spaces SET deleted_at = now(), deleted_by = $2 WHERE id = $1::uuid AND deleted_at IS NULL RETURNING deleted_at",
        )
        .bind(&t.id)
        .bind(&who.user)
        .fetch_optional(&mut *tx)
        .await
        .map_err(db_err)?
        .ok_or_else(missing)?;
        tx.commit().await.map_err(db_err)?;
        Ok(Json(trash_json(&t.id, &t.name, deleted)).into_response())
    }
    .await)
}

// ---------------------------------------------------------------------------
// Members
// ---------------------------------------------------------------------------

async fn add_member(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    method: Method,
    uri: Uri,
    Path(id): Path<String>,
    body: Bytes,
) -> Response {
    reply(async {
        let who = member(&state, &headers, &method, &uri, &body).await?;
        let (mut tx, mut t) = lock_owned_team(&state.db, &id, &who).await?;
        let map = object(&body, "{email, role?}")?;
        let email = text(&map, "email")?.map(str::trim).unwrap_or("");
        if email.is_empty() || !email.contains('@') || email.len() > 320 {
            return Err(bad("bad_email", "Enter the person's email address."));
        }
        let role = match text(&map, "role")? {
            None | Some("member") => "member",
            Some("owner") => "owner",
            Some(_) => return Err(bad("bad_role", "role is owner or member.")),
        };
        let found: Option<String> = sqlx::query_scalar(
            "SELECT id FROM users WHERE lower(email) = lower($1) ORDER BY created_at NULLS LAST LIMIT 1",
        )
        .bind(email)
        .fetch_optional(&mut *tx)
        .await
        .map_err(db_err)?;
        let Some(user_id) = found else {
            return Err(fail(StatusCode::NOT_FOUND, "no_account", "No Allternit account uses that email. Ask them to sign up first."));
        };
        if user_id == t.maker && role != "owner" {
            return Err(fail(StatusCode::CONFLICT, "maker_stays_owner", "The person who made this space always stays an owner."));
        }
        let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM space_members WHERE space_id = $1::uuid AND user_id <> $2")
            .bind(&t.id)
            .bind(&user_id)
            .fetch_one(&mut *tx)
            .await
            .map_err(db_err)?;
        if count >= MAX_MEMBERS {
            return Err(fail(StatusCode::CONFLICT, "member_limit", "A space holds at most 100 people."));
        }
        sqlx::query(
            "INSERT INTO space_members (space_id, user_id, role) VALUES ($1::uuid, $2, $3) \
             ON CONFLICT (space_id, user_id) DO UPDATE SET role = EXCLUDED.role",
        )
        .bind(&t.id)
        .bind(&user_id)
        .bind(role)
        .execute(&mut *tx)
        .await
        .map_err(db_err)?;
        if user_id == who.user {
            t.role = role.to_string();
        }
        tx.commit().await.map_err(db_err)?;
        Ok(Json(team_space_json(&state.db, &t).await?).into_response())
    }
    .await)
}

async fn remove_member(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    method: Method,
    uri: Uri,
    Path((id, user_id)): Path<(String, String)>,
) -> Response {
    reply(async {
        let who = member(&state, &headers, &method, &uri, &[]).await?;
        let SpaceRef::Team(id) = space_ref(&id)? else { return Err(private_space()) };
        let (mut tx, t) = lock_team(&state.db, &id, &who.user).await?;
        if !t.is_owner() {
            return Err(not_owner());
        }
        if user_id == t.maker {
            return Err(fail(
                StatusCode::CONFLICT,
                "maker_stays_owner",
                "The person who made this space can't leave it. Delete the space instead.",
            ));
        }
        let removed = sqlx::query("DELETE FROM space_members WHERE space_id = $1::uuid AND user_id = $2")
            .bind(&t.id)
            .bind(&user_id)
            .execute(&mut *tx)
            .await
            .map_err(db_err)?
            .rows_affected();
        if removed == 0 {
            return Err(fail(StatusCode::NOT_FOUND, "not_found", "That person is not on this space."));
        }
        // Their items go back to their private space.
        sqlx::query("DELETE FROM space_items WHERE space_id = $1::uuid AND owner_user_id = $2")
            .bind(&t.id)
            .bind(&user_id)
            .execute(&mut *tx)
            .await
            .map_err(db_err)?;
        tx.commit().await.map_err(db_err)?;
        Ok(Json(json!({ "space_id": t.id, "user_id": user_id, "removed": true })).into_response())
    }
    .await)
}

// ---------------------------------------------------------------------------
// Items and folders
// ---------------------------------------------------------------------------

#[derive(Deserialize)]
struct ItemsQuery {
    #[serde(default, rename = "type")]
    kind: Option<String>,
    #[serde(default)]
    folder_id: Option<String>,
}

/// type, id, title, color, mode, updated_at, owner id, owner name, waiting,
/// folder, description, instructions, cover, source.
type ItemRow = (
    String,
    String,
    String,
    Option<String>,
    Option<String>,
    DateTime<Utc>,
    String,
    Option<String>,
    Option<i32>,
    Option<String>,
    Option<String>,
    Option<String>,
    Option<String>,
    Option<String>,
);

fn item_json(
    (kind, id, title, color, mode, updated, owner, owner_name, waiting, folder, description, instructions, cover, source): ItemRow,
) -> Value {
    let mut map = Map::new();
    map.insert("type".into(), json!(kind));
    map.insert("id".into(), json!(id));
    map.insert("title".into(), json!(title));
    map.insert("updated_at".into(), json!(ts(updated)));
    map.insert("updated_by".into(), json!(owner_name.clone().unwrap_or_default()));
    map.insert("owner".into(), json!({ "user_id": owner, "name": owner_name.unwrap_or_default() }));
    for (key, value) in [
        ("color", color),
        ("mode", mode),
        ("folder_id", folder),
        ("description", description),
        ("instructions", instructions),
        ("cover", cover),
        ("source", source),
    ] {
        if let Some(value) = value {
            map.insert(key.into(), json!(value));
        }
    }
    if let Some(waiting) = waiting {
        map.insert("waiting_count".into(), json!(waiting));
    }
    Value::Object(map)
}

fn folder_json(id: &str, name: &str, space: &str, owner: &str, owner_name: Option<String>, updated: DateTime<Utc>) -> Value {
    json!({
        "type": "folder",
        "id": id,
        "title": name,
        "name": name,
        "space_id": space,
        "updated_at": ts(updated),
        "updated_by": owner_name.clone().unwrap_or_default(),
        "owner": { "user_id": owner, "name": owner_name.unwrap_or_default() },
    })
}

/// A project placed in a team space only counts while it exists: a cloud
/// project's row is live, and an artifact still exists for its owner.
const LIVE_PROJECT: &str = "(si.source = 'computer' OR EXISTS (SELECT 1 FROM account_projects ap \
     WHERE ap.id::text = si.item_id AND ap.user_id = si.owner_user_id AND ap.deleted_at IS NULL))";

async fn items(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    method: Method,
    uri: Uri,
    Path(id): Path<String>,
    query: Result<Query<ItemsQuery>, axum::extract::rejection::QueryRejection>,
) -> Response {
    reply(async {
        let who = member(&state, &headers, &method, &uri, &[]).await?;
        let Query(query) = query.map_err(|_| bad("bad_query", "Expected type and folder_id query parameters."))?;
        let place = space_ref(&id)?;
        let space_id = match &place {
            SpaceRef::Private => None,
            SpaceRef::Team(id) => Some(team_of(&state.db, id, &who.user).await?.id),
        };
        let kind = query.kind.as_deref().filter(|k| !k.is_empty());
        if kind.is_some_and(|k| !["project", "artifact", "folder"].contains(&k)) {
            return Err(bad("bad_type", "type is project, artifact or folder."));
        }
        let folder = match query.folder_id.as_deref().filter(|f| !f.is_empty()) {
            Some(f) => Some(uuid::Uuid::parse_str(f).map(|u| u.to_string()).map_err(|_| bad("bad_folder", "No such folder."))?),
            None => None,
        };
        let wants = |k: &str| kind.is_none_or(|w| w == k);
        let mut out: Vec<(DateTime<Utc>, Value)> = Vec::new();

        if wants("project") && folder.is_none() {
            let rows: Vec<ItemRow> = match &space_id {
                Some(space) => sqlx::query_as(&format!(
                    "SELECT 'project'::text, si.item_id, \
                       CASE WHEN si.source = 'cloud' THEN ap.title ELSE si.title END, \
                       CASE WHEN si.source = 'cloud' THEN ap.metadata->>'color' ELSE si.color END, \
                       CASE WHEN si.source = 'cloud' THEN ap.kind ELSE si.mode END, \
                       GREATEST(si.updated_at, ap.updated_at), si.owner_user_id, si.owner_name, \
                       si.waiting_count, NULL::text, \
                       CASE WHEN si.source = 'cloud' THEN ap.description ELSE si.description END, \
                       CASE WHEN si.source = 'cloud' THEN ap.instructions ELSE si.instructions END, \
                       CASE WHEN si.source = 'cloud' THEN CASE WHEN ap.metadata->>'cover' LIKE 'https://%' \
                         THEN ap.metadata->>'cover' END ELSE si.cover END, si.source \
                     FROM space_items si LEFT JOIN account_projects ap \
                       ON ap.id::text = si.item_id AND ap.user_id = si.owner_user_id \
                     WHERE si.space_id = $1::uuid AND si.item_type = 'project' AND {LIVE_PROJECT} \
                     ORDER BY GREATEST(si.updated_at, ap.updated_at) DESC LIMIT $2"
                ))
                .bind(space)
                .bind(ITEM_LIMIT)
                .fetch_all(&state.db)
                .await
                .map_err(db_err)?,
                // Private: the caller's cloud projects that are not on a live
                // team space. Projects on a computer come from that computer.
                None => sqlx::query_as(
                    "SELECT 'project'::text, ap.id::text, ap.title, ap.metadata->>'color', ap.kind, ap.updated_at, ap.user_id, \
                       (SELECT name FROM users WHERE id = ap.user_id), NULL::int, NULL::text, ap.description, ap.instructions, \
                       ap.metadata->>'cover', 'cloud'::text \
                     FROM account_projects ap WHERE ap.user_id = $1 AND ap.deleted_at IS NULL AND NOT EXISTS ( \
                       SELECT 1 FROM space_items si JOIN spaces s ON s.id = si.space_id AND s.deleted_at IS NULL \
                       WHERE si.owner_user_id = ap.user_id AND si.item_type = 'project' AND si.item_id = ap.id::text) \
                     ORDER BY ap.updated_at DESC LIMIT $2",
                )
                .bind(&who.user)
                .bind(ITEM_LIMIT)
                .fetch_all(&state.db)
                .await
                .map_err(db_err)?,
            };
            out.extend(rows.into_iter().map(|r| (r.5, item_json(r))));
        }

        if wants("artifact") {
            let rows: Vec<ItemRow> = match &space_id {
                Some(space) => sqlx::query_as(
                    "SELECT 'artifact'::text, a.id, a.title, NULL::text, a.kind, a.updated_at, si.owner_user_id, \
                       COALESCE((SELECT name FROM users WHERE id = si.owner_user_id), si.owner_name), NULL::int, \
                       si.folder_id::text, NULL::text, NULL::text, a.thumbnail_url, NULL::text \
                     FROM space_items si JOIN artifacts a ON a.id = si.item_id AND a.owner_id = si.owner_user_id \
                     WHERE si.space_id = $1::uuid AND si.item_type = 'artifact' \
                       AND ($2::text IS NULL OR si.folder_id = $2::uuid) \
                     ORDER BY a.updated_at DESC LIMIT $3",
                )
                .bind(space)
                .bind(&folder)
                .bind(ITEM_LIMIT)
                .fetch_all(&state.db)
                .await
                .map_err(db_err)?,
                // Private: the caller's artifacts not on a live team space,
                // with the private folder each sits in.
                None => sqlx::query_as(
                    "SELECT 'artifact'::text, a.id, a.title, NULL::text, a.kind, a.updated_at, a.owner_id, \
                       (SELECT name FROM users WHERE id = a.owner_id), NULL::int, si.folder_id::text, \
                       NULL::text, NULL::text, a.thumbnail_url, NULL::text \
                     FROM artifacts a LEFT JOIN space_items si \
                       ON si.owner_user_id = a.owner_id AND si.item_type = 'artifact' AND si.item_id = a.id AND si.space_id IS NULL \
                     WHERE a.owner_id = $1 AND NOT EXISTS ( \
                       SELECT 1 FROM space_items t JOIN spaces s ON s.id = t.space_id AND s.deleted_at IS NULL \
                       WHERE t.owner_user_id = a.owner_id AND t.item_type = 'artifact' AND t.item_id = a.id) \
                       AND ($2::text IS NULL OR si.folder_id = $2::uuid) \
                     ORDER BY a.updated_at DESC LIMIT $3",
                )
                .bind(&who.user)
                .bind(&folder)
                .bind(ITEM_LIMIT)
                .fetch_all(&state.db)
                .await
                .map_err(db_err)?,
            };
            out.extend(rows.into_iter().map(|r| (r.5, item_json(r))));
        }

        if wants("folder") && folder.is_none() {
            let rows: Vec<(String, String, String, Option<String>, DateTime<Utc>)> = sqlx::query_as(
                "SELECT f.id::text, f.name, f.owner_user_id, (SELECT name FROM users WHERE id = f.owner_user_id), f.updated_at \
                 FROM space_folders f \
                 WHERE ($1::text IS NOT NULL AND f.space_id = $1::uuid) \
                    OR ($1::text IS NULL AND f.space_id IS NULL AND f.owner_user_id = $2) \
                 ORDER BY lower(f.name) LIMIT $3",
            )
            .bind(&space_id)
            .bind(&who.user)
            .bind(MAX_FOLDERS)
            .fetch_all(&state.db)
            .await
            .map_err(db_err)?;
            let space = space_id.clone().unwrap_or_else(|| PRIVATE.to_string());
            out.extend(rows.into_iter().map(|(fid, name, owner, owner_name, updated)| {
                (updated, folder_json(&fid, &name, &space, &owner, owner_name, updated))
            }));
        }

        out.sort_by(|a, b| b.0.cmp(&a.0));
        let items: Vec<Value> = out.into_iter().map(|(_, v)| v).collect();
        Ok(Json(json!({ "items": items })).into_response())
    }
    .await)
}

/// The space a folder can be made in: any member of a team space, or the
/// caller's own private space. `None` = private.
async fn writable_space(db: &PgPool, id: &str, who: &Member) -> Result<(Option<String>, Option<Team>, Transaction<'static, Postgres>), Response> {
    match space_ref(id)? {
        SpaceRef::Private => Ok((None, None, db.begin().await.map_err(db_err)?)),
        SpaceRef::Team(id) => {
            let (tx, t) = lock_team(db, &id, &who.user).await?;
            Ok((Some(t.id.clone()), Some(t), tx))
        }
    }
}

async fn create_folder(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    method: Method,
    uri: Uri,
    Path(id): Path<String>,
    body: Bytes,
) -> Response {
    reply(async {
        let who = member(&state, &headers, &method, &uri, &body).await?;
        let (space, _, mut tx) = writable_space(&state.db, &id, &who).await?;
        let name = clean_name(text(&object(&body, "{name}")?, "name")?, "name")?;
        let count: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM space_folders WHERE ($1::text IS NOT NULL AND space_id = $1::uuid) \
             OR ($1::text IS NULL AND space_id IS NULL AND owner_user_id = $2)",
        )
        .bind(&space)
        .bind(&who.user)
        .fetch_one(&mut *tx)
        .await
        .map_err(db_err)?;
        if count >= MAX_FOLDERS {
            return Err(fail(StatusCode::CONFLICT, "folder_limit", "A space holds at most 200 folders."));
        }
        let fid = uuid::Uuid::new_v4().to_string();
        let updated: DateTime<Utc> = sqlx::query_scalar(
            "INSERT INTO space_folders (id, space_id, owner_user_id, name) VALUES ($1::uuid, $2::uuid, $3, $4) RETURNING updated_at",
        )
        .bind(&fid)
        .bind(&space)
        .bind(&who.user)
        .bind(&name)
        .fetch_one(&mut *tx)
        .await
        .map_err(db_err)?;
        tx.commit().await.map_err(db_err)?;
        let space = space.unwrap_or_else(|| PRIVATE.to_string());
        Ok((StatusCode::CREATED, Json(folder_json(&fid, &name, &space, &who.user, who.name.clone(), updated))).into_response())
    }
    .await)
}

/// A folder the caller may rename or delete: its maker, or an owner of its
/// team space; in the private space, its owner.
async fn managed_folder(db: &PgPool, id: &str, folder_id: &str, who: &Member) -> Result<(String, Option<String>, Transaction<'static, Postgres>), Response> {
    let (space, team, mut tx) = writable_space(db, id, who).await?;
    let fid = uuid::Uuid::parse_str(folder_id).map(|u| u.to_string()).map_err(|_| fail(StatusCode::NOT_FOUND, "not_found", "No such folder."))?;
    let maker: Option<String> = sqlx::query_scalar(
        "SELECT owner_user_id FROM space_folders WHERE id = $1::uuid \
         AND (($2::text IS NOT NULL AND space_id = $2::uuid) OR ($2::text IS NULL AND space_id IS NULL AND owner_user_id = $3))",
    )
    .bind(&fid)
    .bind(&space)
    .bind(&who.user)
    .fetch_optional(&mut *tx)
    .await
    .map_err(db_err)?;
    let Some(maker) = maker else { return Err(fail(StatusCode::NOT_FOUND, "not_found", "No such folder.")) };
    if maker != who.user && !team.as_ref().is_some_and(Team::is_owner) {
        return Err(fail(StatusCode::FORBIDDEN, "not_owner", "Only the folder's maker or an owner of the space can change it."));
    }
    Ok((fid, space, tx))
}

async fn rename_folder(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    method: Method,
    uri: Uri,
    Path((id, folder_id)): Path<(String, String)>,
    body: Bytes,
) -> Response {
    reply(async {
        let who = member(&state, &headers, &method, &uri, &body).await?;
        let (fid, space, mut tx) = managed_folder(&state.db, &id, &folder_id, &who).await?;
        let name = clean_name(text(&object(&body, "{name}")?, "name")?, "name")?;
        let (owner, updated): (String, DateTime<Utc>) = sqlx::query_as(
            "UPDATE space_folders SET name = $2, updated_at = now() WHERE id = $1::uuid RETURNING owner_user_id, updated_at",
        )
        .bind(&fid)
        .bind(&name)
        .fetch_one(&mut *tx)
        .await
        .map_err(db_err)?;
        let owner_name: Option<String> = sqlx::query_scalar("SELECT name FROM users WHERE id = $1")
            .bind(&owner)
            .fetch_optional(&mut *tx)
            .await
            .map_err(db_err)?
            .flatten();
        tx.commit().await.map_err(db_err)?;
        let space = space.unwrap_or_else(|| PRIVATE.to_string());
        Ok(Json(folder_json(&fid, &name, &space, &owner, owner_name, updated)).into_response())
    }
    .await)
}

/// Deleting a folder keeps its artifacts: they stay in the space, loose.
async fn delete_folder(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    method: Method,
    uri: Uri,
    Path((id, folder_id)): Path<(String, String)>,
) -> Response {
    reply(async {
        let who = member(&state, &headers, &method, &uri, &[]).await?;
        let (fid, _, mut tx) = managed_folder(&state.db, &id, &folder_id, &who).await?;
        sqlx::query("DELETE FROM space_folders WHERE id = $1::uuid")
            .bind(&fid)
            .execute(&mut *tx)
            .await
            .map_err(db_err)?;
        // A private placement only records the folder; with none left it says nothing.
        sqlx::query("DELETE FROM space_items WHERE space_id IS NULL AND folder_id IS NULL")
            .execute(&mut *tx)
            .await
            .map_err(db_err)?;
        tx.commit().await.map_err(db_err)?;
        Ok(Json(json!({ "id": fid, "removed": true })).into_response())
    }
    .await)
}

// ---------------------------------------------------------------------------
// Placing projects and artifacts
// ---------------------------------------------------------------------------

/// A space a project or artifact can move to: the caller's private space, or
/// a live team space the caller is on (any role).
async fn target(db: &PgPool, map: &Map<String, Value>, who: &Member) -> Result<SpaceRef, Response> {
    let Some(id) = text(map, "space_id")? else {
        return Err(bad("bad_space", "space_id is required (\"private\" takes it back)."));
    };
    let place = space_ref(id)?;
    if let SpaceRef::Team(id) = &place {
        team_of(db, id, &who.user).await?;
    }
    Ok(place)
}

type CloudProject = (String, Option<String>, Option<String>, Option<String>, Option<String>, String);

async fn place_project(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    method: Method,
    uri: Uri,
    Path(id): Path<String>,
    body: Bytes,
) -> Response {
    reply(async {
        let who = member(&state, &headers, &method, &uri, &body).await?;
        if !valid_item_id(&id) {
            return Err(fail(StatusCode::NOT_FOUND, "not_found", "No such project."));
        }
        let id = uuid::Uuid::parse_str(&id).map(|id| id.to_string()).unwrap_or(id);
        let mut map = object(&body, "{space_id, title?, description?, instructions?, cover?, color?, mode?, waiting_count?}")?;
        let place = target(&state.db, &map, &who).await?;
        let mut tx = match &place {
            SpaceRef::Private => state.db.begin().await.map_err(db_err)?,
            SpaceRef::Team(id) => lock_team(&state.db, id, &who.user).await?.0,
        };
        let SpaceRef::Team(space) = place else {
            sqlx::query("DELETE FROM space_items WHERE owner_user_id = $1 AND item_type = 'project' AND item_id = $2")
                .bind(&who.user)
                .bind(&id)
                .execute(&mut *tx)
                .await
                .map_err(db_err)?;
            tx.commit().await.map_err(db_err)?;
            return Ok(Json(json!({ "id": id, "space_id": PRIVATE })).into_response());
        };

        // A cloud project: the row is the summary, and only its owner moves it.
        let mut source = "computer";
        let mut base: Option<CloudProject> = None;
        if let Ok(uuid) = uuid::Uuid::parse_str(&id) {
            let row = sqlx::query_as::<_, (String, String, Option<String>, Option<String>, Option<String>, Option<String>, String, Option<DateTime<Utc>>)>(
                "SELECT user_id, title, description, instructions, metadata->>'cover', metadata->>'color', kind, deleted_at \
                 FROM account_projects WHERE id = $1::uuid",
            )
            .bind(uuid.to_string())
            .fetch_optional(&mut *tx)
            .await
            .map_err(db_err)?
            .map(|(owner, title, d, i, cover, color, kind, deleted)| (owner, (title, d, i, cover, color, kind), deleted));
            if let Some((owner, row, deleted)) = row {
                if owner != who.user || deleted.is_some() {
                    return Err(fail(StatusCode::NOT_FOUND, "not_found", "No such project."));
                }
                source = "cloud";
                base = Some(row);
            }
        }
        if source == "cloud" {
            // A placement cannot override the cloud project's canonical summary.
            for key in ["title", "description", "instructions", "cover", "color", "mode"] {
                map.remove(key);
            }
        }
        let (b_title, b_desc, b_instr, b_cover, b_color, b_mode) = match base {
            Some((t, d, i, c, col, m)) => (Some(t), d, i, c, col, Some(m)),
            None => (None, None, None, None, None, None),
        };
        let title = match text(&map, "title")?.map(str::trim).filter(|t| !t.is_empty()) {
            Some(t) => Some(t.to_string()),
            None => b_title,
        };
        let Some(title) = title else {
            return Err(bad("title_required", "A project on a computer sends its title."));
        };
        if title.chars().count() > MAX_TITLE_CHARS {
            return Err(bad("bad_body", "title holds at most 200 characters."));
        }
        let description = clean_text("description", text(&map, "description")?, MAX_DESCRIPTION_CHARS)?.or(b_desc);
        let instructions = clean_text("instructions", text(&map, "instructions")?, MAX_INSTRUCTIONS_CHARS)?.or(b_instr);
        // Only an https cover reaches other people (G6's rule: never a data: URL or a local path).
        let cover = clean_text("cover", text(&map, "cover")?, MAX_COVER_CHARS)?
            .or(b_cover)
            .filter(|c| c.starts_with("https://") && c.len() <= MAX_COVER_CHARS);
        let color = match text(&map, "color")? {
            Some(c) => Some(clean_color(c)?),
            None => b_color.and_then(|c| clean_color(&c).ok()),
        };
        let mode = match text(&map, "mode")? {
            Some(m) if MODES.contains(&m) => Some(m.to_string()),
            Some(_) => return Err(bad("bad_mode", "mode is chat, code, design or bot.")),
            None => b_mode,
        };
        let waiting = match map.get("waiting_count") {
            None | Some(Value::Null) => None,
            Some(v) => Some(
                v.as_u64()
                    .and_then(|n| i32::try_from(n).ok())
                    .ok_or_else(|| bad("bad_body", "waiting_count is a whole number."))?,
            ),
        };
        let row: ItemRow = sqlx::query_as(
            "INSERT INTO space_items (owner_user_id, item_type, item_id, space_id, folder_id, source, title, description, \
               instructions, cover, color, mode, waiting_count, owner_name, placed_at, updated_at) \
             VALUES ($1, 'project', $2, $3::uuid, NULL, $4, $5, $6, $7, $8, $9, $10, $11, \
               COALESCE($12, (SELECT name FROM users WHERE id = $1)), now(), now()) \
             ON CONFLICT (owner_user_id, item_type, item_id) DO UPDATE SET \
               space_id = EXCLUDED.space_id, folder_id = NULL, source = EXCLUDED.source, title = EXCLUDED.title, \
               description = EXCLUDED.description, instructions = EXCLUDED.instructions, cover = EXCLUDED.cover, \
               color = EXCLUDED.color, mode = EXCLUDED.mode, waiting_count = EXCLUDED.waiting_count, \
               owner_name = COALESCE(EXCLUDED.owner_name, space_items.owner_name), \
               placed_at = CASE WHEN space_items.space_id IS DISTINCT FROM EXCLUDED.space_id THEN now() ELSE space_items.placed_at END, \
               updated_at = now() \
             RETURNING 'project'::text, item_id, title, color, mode, updated_at, owner_user_id, owner_name, waiting_count, \
               NULL::text, description, instructions, cover, source",
        )
        .bind(&who.user)
        .bind(&id)
        .bind(&space)
        .bind(source)
        .bind(&title)
        .bind(&description)
        .bind(&instructions)
        .bind(&cover)
        .bind(&color)
        .bind(&mode)
        .bind(waiting)
        .bind(&who.name)
        .fetch_one(&mut *tx)
        .await
        .map_err(db_err)?;
        tx.commit().await.map_err(db_err)?;
        Ok(Json(json!({ "id": id, "space_id": space, "item": item_json(row) })).into_response())
    }
    .await)
}

/// Refresh a computer summary without moving or recreating a placement.
/// The runtime edit hook uses this: removed members cannot publish again,
/// and an edit racing a move cannot move the project back.
async fn refresh_project(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    method: Method,
    uri: Uri,
    Path(id): Path<String>,
    body: Bytes,
) -> Response {
    reply(async {
        let who = member(&state, &headers, &method, &uri, &body).await?;
        let space: Option<String> = sqlx::query_scalar(
            "SELECT space_id::text FROM space_items WHERE owner_user_id = $1 AND item_type = 'project' \
             AND item_id = $2 AND source = 'computer' AND space_id IS NOT NULL",
        )
        .bind(&who.user)
        .bind(&id)
        .fetch_optional(&state.db)
        .await
        .map_err(db_err)?;
        let Some(space) = space else { return Err(missing()) };
        let (mut tx, _) = lock_team(&state.db, &space, &who.user).await?;
        let map = object(&body, "{title, description?, instructions?}")?;
        let title = clean_text("title", text(&map, "title")?, MAX_TITLE_CHARS)?
            .ok_or_else(|| bad("title_required", "A project on a computer sends its title."))?;
        let description = clean_text("description", text(&map, "description")?, MAX_DESCRIPTION_CHARS)?;
        let instructions = clean_text("instructions", text(&map, "instructions")?, MAX_INSTRUCTIONS_CHARS)?;
        let updated = sqlx::query(
            "UPDATE space_items SET title = $4, description = $5, instructions = $6, updated_at = now() \
             WHERE owner_user_id = $1 AND item_type = 'project' AND item_id = $2 AND space_id = $3::uuid AND source = 'computer'",
        )
        .bind(&who.user)
        .bind(&id)
        .bind(&space)
        .bind(&title)
        .bind(&description)
        .bind(&instructions)
        .execute(&mut *tx)
        .await
        .map_err(db_err)?;
        if updated.rows_affected() == 0 {
            return Err(missing());
        }
        tx.commit().await.map_err(db_err)?;
        Ok(Json(json!({ "id": id, "space_id": space })).into_response())
    }
    .await)
}

async fn place_artifact(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    method: Method,
    uri: Uri,
    Path(id): Path<String>,
    body: Bytes,
) -> Response {
    reply(async {
        let who = member(&state, &headers, &method, &uri, &body).await?;
        let no_artifact = || fail(StatusCode::NOT_FOUND, "not_found", "No such artifact.");
        let title: String = sqlx::query_scalar("SELECT title FROM artifacts WHERE id = $1 AND owner_id = $2")
            .bind(&id)
            .bind(&who.user)
            .fetch_optional(&state.db)
            .await
            .map_err(db_err)?
            .ok_or_else(no_artifact)?;
        let map = object(&body, "{space_id, folder_id?}")?;
        let place = target(&state.db, &map, &who).await?;
        let mut tx = match &place {
            SpaceRef::Private => state.db.begin().await.map_err(db_err)?,
            SpaceRef::Team(id) => lock_team(&state.db, id, &who.user).await?.0,
        };
        let space = match &place {
            SpaceRef::Private => None,
            SpaceRef::Team(id) => Some(id.clone()),
        };
        // A team space lets its members open the artifact, so putting an app on
        // one or taking it off changes who can open it: a person's session only.
        // Locked, so the artifact can't become an app before this commits.
        if !super::artifacts_v2::person_session(&headers).await {
            let refused: Option<bool> = sqlx::query_scalar(
                "SELECT a.app_slug IS NOT NULL AND ($3 OR EXISTS (SELECT 1 FROM space_items si \
                     WHERE si.owner_user_id = a.owner_id AND si.item_type = 'artifact' \
                       AND si.item_id = a.id AND si.space_id IS NOT NULL)) \
                 FROM artifacts a WHERE a.id = $1 AND a.owner_id = $2 FOR UPDATE OF a",
            )
            .bind(&id)
            .bind(&who.user)
            .bind(space.is_some())
            .fetch_optional(&mut *tx)
            .await
            .map_err(db_err)?;
            if refused.unwrap_or(false) {
                return Err(fail(
                    StatusCode::FORBIDDEN,
                    "session_required",
                    "Only you can change who opens an app, signed in to Allternit.",
                ));
            }
        }
        let folder = match text(&map, "folder_id")? {
            Some(f) => {
                let fid = uuid::Uuid::parse_str(f).map(|u| u.to_string()).map_err(|_| bad("bad_folder", "No such folder in that space."))?;
                let ok: bool = sqlx::query_scalar(
                    "SELECT EXISTS (SELECT 1 FROM space_folders WHERE id = $1::uuid AND \
                     (($2::text IS NOT NULL AND space_id = $2::uuid) OR ($2::text IS NULL AND space_id IS NULL AND owner_user_id = $3)))",
                )
                .bind(&fid)
                .bind(&space)
                .bind(&who.user)
                .fetch_one(&mut *tx)
                .await
                .map_err(db_err)?;
                if !ok {
                    return Err(bad("bad_folder", "No such folder in that space."));
                }
                Some(fid)
            }
            None => None,
        };
        if space.is_none() && folder.is_none() {
            sqlx::query("DELETE FROM space_items WHERE owner_user_id = $1 AND item_type = 'artifact' AND item_id = $2")
                .bind(&who.user)
                .bind(&id)
                .execute(&mut *tx)
                .await
                .map_err(db_err)?;
        } else {
            sqlx::query(
                "INSERT INTO space_items (owner_user_id, item_type, item_id, space_id, folder_id, source, title, owner_name) \
                 VALUES ($1, 'artifact', $2, $3::uuid, $4::uuid, 'cloud', $5, COALESCE($6, (SELECT name FROM users WHERE id = $1))) \
                 ON CONFLICT (owner_user_id, item_type, item_id) DO UPDATE SET \
                   space_id = EXCLUDED.space_id, folder_id = EXCLUDED.folder_id, title = EXCLUDED.title, \
                   owner_name = COALESCE(EXCLUDED.owner_name, space_items.owner_name), \
                   placed_at = CASE WHEN space_items.space_id IS DISTINCT FROM EXCLUDED.space_id THEN now() ELSE space_items.placed_at END, \
                   updated_at = now()",
            )
            .bind(&who.user)
            .bind(&id)
            .bind(&space)
            .bind(&folder)
            .bind(&title)
            .bind(&who.name)
            .execute(&mut *tx)
            .await
            .map_err(db_err)?;
        }
        tx.commit().await.map_err(db_err)?;
        Ok(Json(json!({
            "id": id,
            "space_id": space.unwrap_or_else(|| PRIVATE.to_string()),
            "folder_id": folder,
        }))
        .into_response())
    }
    .await)
}

/// Whether `user` sees `artifact_id` (owned by `owner_id`) through a live team
/// space they are on. `artifacts_v2::load_with_access` grants `view` on it.
pub(crate) async fn artifact_in_members_space(db: &PgPool, artifact_id: &str, owner_id: &str, user: &str) -> Result<bool, sqlx::Error> {
    sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM space_items si \
           JOIN spaces s ON s.id = si.space_id AND s.deleted_at IS NULL \
           JOIN space_members m ON m.space_id = si.space_id AND m.user_id = $3 \
         WHERE si.item_type = 'artifact' AND si.item_id = $1 AND si.owner_user_id = $2)",
    )
    .bind(artifact_id)
    .bind(owner_id)
    .bind(user)
    .fetch_one(db)
    .await
}

// ---------------------------------------------------------------------------
// Trash (kind `space`)
// ---------------------------------------------------------------------------

/// Deleted spaces the caller owns, newest first, as trash items
/// (`{id, kind, name, parent, deleted_at, purge_at}`). The trash list merges these.
pub async fn trash_items(db: &PgPool, user: &str) -> Result<Vec<Value>, sqlx::Error> {
    let rows: Vec<(String, String, DateTime<Utc>)> = sqlx::query_as(
        "SELECT s.id::text, s.name, s.deleted_at FROM spaces s \
         JOIN space_members m ON m.space_id = s.id AND m.user_id = $1 AND m.role = 'owner' \
         WHERE s.deleted_at IS NOT NULL ORDER BY s.deleted_at DESC LIMIT 200",
    )
    .bind(user)
    .fetch_all(db)
    .await?;
    Ok(rows
        .into_iter()
        .map(|(id, name, deleted)| {
            json!({
                "id": id,
                "kind": "space",
                "name": name,
                "parent": Value::Null,
                "deleted_at": ts(deleted),
                "purge_at": ts(deleted + Duration::days(PURGE_DAYS)),
            })
        })
        .collect())
}

async fn trash_list(State(state): State<Arc<ApiState>>, headers: HeaderMap, method: Method, uri: Uri) -> Response {
    reply(async {
        let who = member(&state, &headers, &method, &uri, &[]).await?;
        let items = trash_items(&state.db, &who.user).await.map_err(db_err)?;
        Ok(Json(json!({ "items": items, "next_cursor": Value::Null })).into_response())
    }
    .await)
}

/// A deleted space the caller owns; 404 otherwise.
async fn trashed(db: &PgPool, id: &str, user: &str) -> Result<String, Response> {
    let uuid = uuid::Uuid::parse_str(id).map(|u| u.to_string()).map_err(|_| missing())?;
    let found: Option<String> = sqlx::query_scalar(
        "SELECT s.id::text FROM spaces s JOIN space_members m ON m.space_id = s.id AND m.user_id = $2 AND m.role = 'owner' \
         WHERE s.id = $1::uuid AND s.deleted_at IS NOT NULL",
    )
    .bind(&uuid)
    .bind(user)
    .fetch_optional(db)
    .await
    .map_err(db_err)?;
    found.ok_or_else(missing)
}

async fn restore(State(state): State<Arc<ApiState>>, headers: HeaderMap, method: Method, uri: Uri, Path(id): Path<String>) -> Response {
    reply(async {
        let who = member(&state, &headers, &method, &uri, &[]).await?;
        let id = trashed(&state.db, &id, &who.user).await?;
        let restored = sqlx::query("UPDATE spaces SET deleted_at = NULL, deleted_by = NULL, updated_at = now() WHERE id = $1::uuid AND deleted_at > now() - interval '30 days'")
            .bind(&id)
            .execute(&state.db)
            .await
            .map_err(db_err)?;
        if restored.rows_affected() == 0 {
            return Err(missing());
        }
        Ok(Json(json!({ "id": id, "kind": "space" })).into_response())
    }
    .await)
}

async fn purge_now(State(state): State<Arc<ApiState>>, headers: HeaderMap, method: Method, uri: Uri, Path(id): Path<String>) -> Response {
    reply(async {
        let who = member(&state, &headers, &method, &uri, &[]).await?;
        let id = trashed(&state.db, &id, &who.user).await?;
        if purge(&state.db, &[id.clone()], false).await.map_err(db_err)? == 0 {
            return Err(missing());
        }
        Ok(Json(json!({ "id": id, "kind": "space", "purged": true })).into_response())
    }
    .await)
}

/// Hard-deletes spaces. Members, folders and placements cascade; with no
/// placement row an item is back in its owner's private space.
async fn purge(db: &PgPool, ids: &[String], expired_only: bool) -> Result<u64, sqlx::Error> {
    if ids.is_empty() {
        return Ok(0);
    }
    let done = sqlx::query("DELETE FROM spaces WHERE id::text = ANY($1) AND deleted_at IS NOT NULL \
                  AND (NOT $2 OR deleted_at < now() - interval '30 days')")
        .bind(ids)
        .bind(expired_only)
        .execute(db)
        .await?
        .rows_affected();
    // Private placements that only named a folder that went with a space.
    sqlx::query("DELETE FROM space_items WHERE space_id IS NULL AND folder_id IS NULL")
        .execute(db)
        .await?;
    Ok(done)
}

/// One purge pass: spaces deleted more than 30 days ago.
pub async fn purge_expired(db: &PgPool) -> Result<u64, sqlx::Error> {
    let ids: Vec<String> = sqlx::query_scalar(
        "SELECT id::text FROM spaces WHERE deleted_at IS NOT NULL AND deleted_at < now() - make_interval(days => $1) LIMIT 500",
    )
    .bind(PURGE_DAYS as i32)
    .fetch_all(db)
    .await?;
    purge(db, &ids, true).await
}

/// Hourly, in process (no launchd/cron): purge spaces past their 30 days.
pub fn start_space_purge_task(db: PgPool) {
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(std::time::Duration::from_secs(3600));
        loop {
            tick.tick().await;
            match purge_expired(&db).await {
                Ok(0) => {}
                Ok(n) => tracing::info!("spaces: purged {n} deleted spaces past 30 days"),
                // Before migration 181 is applied the table is missing; try again next hour.
                Err(e) => tracing::warn!("spaces: purge pass failed: {e}"),
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::routes::test_support::{test_state, MockGateway};
    use axum::body::Body;
    use axum::http::Request;
    use http_body_util::BodyExt;
    use tower::ServiceExt;

    async fn send(router: &Router, method: &str, path: &str, user: &str, body: Option<Value>) -> (StatusCode, Value) {
        let builder = Request::builder().method(method).uri(path).header("x-test-session-user", user);
        let req = match body {
            Some(body) => builder.header("content-type", "application/json").body(Body::from(body.to_string())).unwrap(),
            None => builder.body(Body::empty()).unwrap(),
        };
        let response = router.clone().oneshot(req).await.unwrap();
        let status = response.status();
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        (status, if bytes.is_empty() { Value::Null } else { serde_json::from_slice(&bytes).unwrap() })
    }

    async fn setup() -> (Router, PgPool) {
        let state = test_state(Arc::new(MockGateway::new(None, vec![]))).await;
        for sql in [
            "CREATE TABLE IF NOT EXISTS users (id TEXT PRIMARY KEY, email TEXT, name TEXT, avatar_url TEXT, created_at TIMESTAMPTZ DEFAULT now())",
            "CREATE TABLE IF NOT EXISTS artifacts (id TEXT PRIMARY KEY, owner_id TEXT NOT NULL, kind TEXT NOT NULL, title TEXT NOT NULL, \
             thumbnail_url TEXT, updated_at TIMESTAMPTZ NOT NULL DEFAULT now())",
            "INSERT INTO users (id, email, name) VALUES ('ana', 'ana@example.com', 'Ana'), ('bo', 'Bo@Example.com', 'Bo'), ('cy', 'cy@example.com', 'Cy')",
            "INSERT INTO artifacts (id, owner_id, kind, title) VALUES ('art_ana', 'ana', 'document', 'Launch notes')",
        ] {
            sqlx::raw_sql(sql).execute(&state.db).await.expect("fixture");
        }
        sqlx::raw_sql(include_str!("../../migrations_pg/141_plan_threads.sql")).execute(&state.db).await.expect("141 applies");
        sqlx::raw_sql(include_str!("../../migrations_pg/149_account_projects.sql")).execute(&state.db).await.expect("149 applies");
        sqlx::raw_sql(include_str!("../../migrations_pg/172_account_project_sharing.sql")).execute(&state.db).await.expect("172 applies");
        for _ in 0..2 {
            sqlx::raw_sql(include_str!("../../migrations_pg/181_spaces.sql")).execute(&state.db).await.expect("181 applies and re-applies");
            sqlx::raw_sql(include_str!("../../migrations_pg/187_space_identity.sql")).execute(&state.db).await.expect("187 applies and re-applies");
        }
        let db = state.db.clone();
        (routes().with_state(state), db)
    }

    fn ids(items: &Value) -> Vec<String> {
        items["items"].as_array().unwrap().iter().map(|i| i["id"].as_str().unwrap().to_string()).collect()
    }

    /// The beta's whole access story: only members see a space and what is on
    /// it, only owners change it, a removed member's items leave with them,
    /// and a delete is undoable from the trash.
    #[tokio::test]
    async fn members_see_the_shelf_strangers_do_not_and_delete_is_undoable() {
        let (router, db) = setup().await;

        // Unused: just the private space, always there.
        let (status, list) = send(&router, "GET", "/api/v1/spaces", "cy", None).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(list["spaces"].as_array().unwrap().len(), 1);
        assert_eq!((list["spaces"][0]["id"].as_str(), list["spaces"][0]["kind"].as_str()), (Some("private"), Some("private")));

        let (status, space) = send(&router, "POST", "/api/v1/spaces", "ana", Some(json!({ "name": "Marketing", "color": "#E0734F" }))).await;
        assert_eq!(status, StatusCode::CREATED);
        assert_eq!((space["role"].as_str(), space["color"].as_str()), (Some("owner"), Some("#e0734f")));
        let sid = space["id"].as_str().unwrap().to_string();
        let path = format!("/api/v1/spaces/{sid}");

        // A stranger can't tell it exists.
        assert_eq!(send(&router, "GET", &path, "bo", None).await.0, StatusCode::NOT_FOUND);
        assert_eq!(send(&router, "GET", &format!("{path}/items"), "bo", None).await.0, StatusCode::NOT_FOUND);
        let (status, err) = send(&router, "PUT", "/api/v1/projects/site-1/space", "bo", Some(json!({ "space_id": sid, "title": "Site" }))).await;
        assert_eq!((status, err["error"]["code"].as_str()), (StatusCode::NOT_FOUND, Some("not_found")));

        // Add Bo by email (any case); unknown emails are refused.
        let (status, err) = send(&router, "POST", &format!("{path}/members"), "ana", Some(json!({ "email": "nobody@example.com" }))).await;
        assert_eq!((status, err["error"]["code"].as_str()), (StatusCode::NOT_FOUND, Some("no_account")));
        let (status, space) = send(&router, "POST", &format!("{path}/members"), "ana", Some(json!({ "email": "bo@example.com" }))).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(space["members"].as_array().unwrap().len(), 2);

        // Membership changes, including self-removal, require an owner.
        assert_eq!(send(&router, "DELETE", &format!("{path}/members/bo"), "bo", None).await.0, StatusCode::FORBIDDEN);
        // A member can't rename, delete or add people.
        assert_eq!(send(&router, "PATCH", &path, "bo", Some(json!({ "name": "Mine" }))).await.0, StatusCode::FORBIDDEN);
        assert_eq!(send(&router, "DELETE", &path, "bo", None).await.0, StatusCode::FORBIDDEN);
        assert_eq!(
            send(&router, "POST", &format!("{path}/members"), "bo", Some(json!({ "email": "cy@example.com" }))).await.0,
            StatusCode::FORBIDDEN
        );

        // Bo places a computer project (summary only) and Ana places an artifact; both see both.
        let (status, placed) = send(
            &router,
            "PUT",
            "/api/v1/projects/site-1/space",
            "bo",
            Some(json!({ "space_id": sid, "title": "Site", "mode": "code", "cover": "data:image/png;base64,xx", "waiting_count": 2 })),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(placed["item"]["cover"], Value::Null, "a data: cover never reaches other people");
        assert_eq!(placed["item"]["waiting_count"], json!(2));
        // An edit refreshes an existing listing without moving it.
        assert_eq!(send(&router, "PATCH", "/api/v1/projects/site-1/space", "bo", Some(json!({"title": "Site revised"}))).await.0, StatusCode::OK);
        let (_, revised) = send(&router, "GET", &format!("{path}/items?type=project"), "ana", None).await;
        assert_eq!(revised["items"][0]["title"], "Site revised");
        assert_eq!(send(&router, "PUT", "/api/v1/artifacts/art_ana/space", "ana", Some(json!({ "space_id": sid }))).await.0, StatusCode::OK);
        assert_eq!(
            send(&router, "PUT", "/api/v1/artifacts/art_ana/space", "bo", Some(json!({ "space_id": sid }))).await.0,
            StatusCode::NOT_FOUND,
            "only the artifact's owner places it"
        );
        let (_, seen) = send(&router, "GET", &format!("{path}/items"), "ana", None).await;
        let mut seen_ids = ids(&seen);
        seen_ids.sort();
        assert_eq!(seen_ids, vec!["art_ana", "site-1"]);
        assert!(artifact_in_members_space(&db, "art_ana", "ana", "bo").await.unwrap());
        assert!(!artifact_in_members_space(&db, "art_ana", "ana", "cy").await.unwrap());

        // Removing Bo sends his project back to his private space.
        let (status, _) = send(&router, "DELETE", &format!("{path}/members/bo"), "ana", None).await;
        assert_eq!(status, StatusCode::OK);
        let (_, seen) = send(&router, "GET", &format!("{path}/items?type=project"), "ana", None).await;
        assert!(ids(&seen).is_empty());
        assert!(!artifact_in_members_space(&db, "art_ana", "ana", "bo").await.unwrap());
        assert_eq!(send(&router, "PATCH", "/api/v1/projects/site-1/space", "bo", Some(json!({"title": "Cannot reappear"}))).await.0, StatusCode::NOT_FOUND);

        // The maker can't leave; deleting is a soft delete with the trash shape, and restore brings it back.
        assert_eq!(send(&router, "DELETE", &format!("{path}/members/ana"), "ana", None).await.0, StatusCode::CONFLICT);
        let (status, gone) = send(&router, "DELETE", &path, "ana", None).await;
        assert_eq!((status, gone["kind"].as_str(), gone["name"].as_str()), (StatusCode::OK, Some("space"), Some("Marketing")));
        assert!(gone["undo_until"].is_string() && gone["purge_at"].is_string());
        assert_eq!(send(&router, "GET", &path, "ana", None).await.0, StatusCode::NOT_FOUND);
        let (_, list) = send(&router, "GET", "/api/v1/spaces", "ana", None).await;
        assert_eq!(list["spaces"].as_array().unwrap().len(), 1);
        // While it is in the trash, Ana's artifact shows in her private space.
        let (_, private) = send(&router, "GET", "/api/v1/spaces/private/items?type=artifact", "ana", None).await;
        assert_eq!(ids(&private), vec!["art_ana"]);
        let (_, trash) = send(&router, "GET", "/api/v1/spaces/trash", "ana", None).await;
        assert_eq!(ids(&trash), vec![sid.clone()]);
        let (status, _) = send(&router, "POST", &format!("/api/v1/trash/space/{sid}/restore"), "ana", None).await;
        assert_eq!(status, StatusCode::OK);
        let (_, seen) = send(&router, "GET", &format!("{path}/items"), "ana", None).await;
        assert_eq!(ids(&seen), vec!["art_ana"]);

        // Past 30 days the purge removes it and the artifact is simply private again.
        send(&router, "DELETE", &path, "ana", None).await;
        sqlx::query("UPDATE spaces SET deleted_at = now() - interval '31 days'").execute(&db).await.unwrap();
        assert_eq!(send(&router, "POST", &format!("/api/v1/trash/space/{sid}/restore"), "ana", None).await.0, StatusCode::NOT_FOUND);
        assert_eq!(purge_expired(&db).await.unwrap(), 1);
        let left: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM space_items").fetch_one(&db).await.unwrap();
        assert_eq!(left, 0);
    }

    #[tokio::test]
    async fn cloud_summary_follows_edits_and_tombstones_cannot_be_placed_as_computer_projects() {
        let (router, db) = setup().await;
        let (_, space) = send(&router, "POST", "/api/v1/spaces", "ana", Some(json!({"name": "Team"}))).await;
        let sid = space["id"].as_str().unwrap();
        let pid = uuid::Uuid::new_v4().to_string();
        sqlx::query("INSERT INTO account_projects (id, user_id, kind, title) VALUES ($1::uuid, 'ana', 'code', 'Before')")
            .bind(&pid).execute(&db).await.unwrap();
        let move_path = format!("/api/v1/projects/{pid}/space");
        assert_eq!(send(&router, "PUT", &move_path, "ana", Some(json!({"space_id": sid}))).await.0, StatusCode::OK);
        sqlx::query("UPDATE account_projects SET title = 'After', description = NULL WHERE id = $1::uuid")
            .bind(&pid).execute(&db).await.unwrap();
        let (_, items) = send(&router, "GET", &format!("/api/v1/spaces/{sid}/items?type=project"), "ana", None).await;
        assert_eq!(items["items"][0]["title"], "After");
        sqlx::query("UPDATE account_projects SET deleted_at = now() WHERE id = $1::uuid")
            .bind(&pid).execute(&db).await.unwrap();
        let (_, hidden) = send(&router, "GET", &format!("/api/v1/spaces/{sid}/items?type=project"), "ana", None).await;
        assert_eq!(hidden["items"], json!([]));
        assert_eq!(send(&router, "PUT", &move_path, "ana", Some(json!({"space_id": sid, "title": "Fake computer copy"}))).await.0, StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn folders_group_artifacts_and_private_identity_is_account_scoped() {
        let (router, _db) = setup().await;
        assert_eq!(send(&router, "PATCH", "/api/v1/spaces/private", "ana", Some(json!({ "name": "Ana work" }))).await.0, StatusCode::OK);
        let (_, own) = send(&router, "GET", "/api/v1/spaces/private", "ana", None).await;
        let (_, other) = send(&router, "GET", "/api/v1/spaces/private", "bo", None).await;
        assert_eq!(own["name"], "Ana work");
        assert_eq!(other["name"], "Private");
        assert_eq!(send(&router, "PATCH", "/api/v1/spaces/private", "ana", Some(json!({"logo":"data:image/svg+xml;base64,PHN2Zz4="}))).await.0, StatusCode::BAD_REQUEST);
        assert_eq!(send(&router, "DELETE", "/api/v1/spaces/private", "ana", None).await.0, StatusCode::BAD_REQUEST);

        let (status, folder) = send(&router, "POST", "/api/v1/spaces/private/folders", "ana", Some(json!({ "name": "Drafts" }))).await;
        assert_eq!(status, StatusCode::CREATED);
        let fid = folder["id"].as_str().unwrap().to_string();
        let (status, placed) =
            send(&router, "PUT", "/api/v1/artifacts/art_ana/space", "ana", Some(json!({ "space_id": "private", "folder_id": fid }))).await;
        assert_eq!((status, placed["folder_id"].as_str()), (StatusCode::OK, Some(fid.as_str())));
        let (_, inside) = send(&router, "GET", &format!("/api/v1/spaces/private/items?folder_id={fid}"), "ana", None).await;
        assert_eq!(ids(&inside), vec!["art_ana"]);
        // Someone else's private folder is not a place to put things.
        assert_eq!(send(&router, "GET", "/api/v1/spaces/private/items?type=folder", "bo", None).await.1["items"], json!([]));

        // Deleting the folder keeps the artifact, loose.
        let (status, _) = send(&router, "DELETE", &format!("/api/v1/spaces/private/folders/{fid}"), "ana", None).await;
        assert_eq!(status, StatusCode::OK);
        let (_, all) = send(&router, "GET", "/api/v1/spaces/private/items", "ana", None).await;
        assert_eq!(ids(&all), vec!["art_ana"]);
        assert_eq!(all["items"][0].get("folder_id"), None);
    }
    #[tokio::test]
    async fn workspace_identity_round_trips_and_only_owner_can_change_it() {
        let (router, _db) = setup().await;
        let logo = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+/l1sAAAAASUVORK5CYII=";
        let (status, made) = send(&router, "POST", "/api/v1/spaces", "ana", Some(json!({"name":"Studio", "color":"#AABBCC", "logo":logo}))).await;
        assert_eq!(status, StatusCode::CREATED);
        assert_eq!(made["logo"], logo);
        assert_eq!(made["color"], "#aabbcc");
        let path = format!("/api/v1/spaces/{}", made["id"].as_str().unwrap());
        assert_eq!(send(&router, "POST", &format!("{path}/members"), "ana", Some(json!({"email":"Bo@Example.com"}))).await.0, StatusCode::OK);
        assert_eq!(send(&router, "PATCH", &path, "bo", Some(json!({"name":"Hijacked"}))).await.0, StatusCode::FORBIDDEN);
        let (_, seen) = send(&router, "GET", &path, "bo", None).await;
        assert_eq!(seen["logo"], logo);
        let (_, removed) = send(&router, "PATCH", &path, "ana", Some(json!({"logo":null}))).await;
        assert_eq!(removed["logo"], Value::Null);
        assert_eq!(removed["name"], "Studio");
        assert_eq!(send(&router, "PATCH", &path, "ana", Some(json!({"logo":"https://tracking.example/logo.png"}))).await.0, StatusCode::BAD_REQUEST);
        let oversized = format!("data:image/png;base64,{}", "a".repeat(65_536));
        assert_eq!(send(&router, "PATCH", &path, "ana", Some(json!({"logo":oversized}))).await.0, StatusCode::BAD_REQUEST);
    }

}
