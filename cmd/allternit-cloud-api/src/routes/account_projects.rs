//! Account projects (migration 149; surfaces/docs/api/account-projects.mdx).
//!
//! Projects and bots a person makes with no computer, kept on the account so
//! every device lists them. A computer adopts them when it connects: it
//! creates its own cowork project under the same id, then calls `/adopted`.
//! After adoption the computer's copy wins (it mirrors title, description,
//! instructions and deletes back here). A delete is a tombstone.
//!
//! - `GET    /api/v1/account-projects?kind=&include_adopted=&include_deleted=` → `{projects:[…]}`
//! - `POST   /api/v1/account-projects` `{id?, kind, title, description?, instructions?, metadata?}`
//!   → 201 project (200 with the stored row when `id` already exists for this person)
//! - `GET    /api/v1/account-projects/:id`           → project (tombstones included)
//! - `PATCH  /api/v1/account-projects/:id`           `{kind?, title?, description?, instructions?, metadata?}` → project
//! - `DELETE /api/v1/account-projects/:id`           → 204 (sets `deleted_at`; a bot also deletes its plan threads)
//! - `POST   /api/v1/account-projects/:id/adopted`   `{computer_id}` → project
//!
//! Sharing in an organization (migration 172; projects gaps G6, plan decision
//! 10). Read-only summary (title, description, instructions, cover, owner
//! name) plus copy; never threads or files.
//! - `GET    /api/v1/account-projects?scope=org` → `{projects:[SharedProjectSummary]}`, cloud
//!   rows and computer listings shared with the caller's org (`{projects:[], noOrg:true}` with no org)
//! - `PUT    /api/v1/account-projects/:id/visibility` `{visibility}` → summary (cloud row, owner only)
//! - `PUT    /api/v1/account-projects/listings/:projectId`
//!   `{visibility, title, description?, instructions?, cover?}` → summary (computer project, upsert)
//! - `POST   /api/v1/account-projects/:id/copy` → 201 `{project}` (cloud row, a private copy
//!   owned by the caller) or 200 `{summary}` (computer listing; the client creates the copy)
//!
//! The org is only ever the caller's signed Clerk org claim (`o.id`, see
//! `auth/clerk.rs`). A paired runtime acts in the org recorded on its
//! `runtime_devices` row, which pairing approval copies from the approving
//! Clerk session's claim. Never a request body.
//!
//! Auth: a signed-in Clerk session (API tokens 403), or a paired runtime's
//! signed request (`x-allternit-runtime-*`, the same scheme as
//! runtime-presence), which acts as the runtime's owner. Never
//! `require_compute`. Erased with the account (`account_erase.rs`).

use std::sync::Arc;

use axum::{
    body::Bytes,
    extract::{Path, Query, State},
    http::{header, HeaderMap, HeaderValue, Method, StatusCode, Uri},
    response::{IntoResponse, Response},
    routing::{get, post, put},
    Json, Router,
};
use chrono::{DateTime, SecondsFormat, Utc};
use serde::Deserialize;
use serde_json::{json, Map, Value};

use crate::error::ApiError;
use crate::routes::connections::session_user;
use crate::routes::runtime_events::{authenticate_runtime, RUNTIME_ID_HEADER};
use crate::ApiState;

pub const KINDS: [&str; 4] = ["chat", "code", "design", "bot"];
const MAX_TITLE_CHARS: usize = 200;
const MAX_DESCRIPTION_CHARS: usize = 2_000;
const MAX_INSTRUCTIONS_CHARS: usize = 50_000;
const MAX_METADATA_BYTES: usize = 64 * 1024;
const MAX_COMPUTER_ID_CHARS: usize = 128;
const LIST_LIMIT: i64 = 500;

pub fn routes() -> Router<Arc<ApiState>> {
    Router::new()
        .route("/api/v1/account-projects", get(list).post(create))
        .route("/api/v1/account-projects/:id", get(fetch).patch(update).delete(remove))
        .route("/api/v1/account-projects/:id/adopted", post(adopt))
        .route("/api/v1/account-projects/:id/visibility", put(set_visibility))
        .route("/api/v1/account-projects/:id/copy", post(copy))
        .route("/api/v1/account-projects/listings/:project_id", put(put_listing))
}

/// Who is calling: the person, and the computer when a paired runtime signed it.
struct Caller {
    user: String,
    runtime: Option<String>,
}

async fn caller(state: &ApiState, headers: &HeaderMap, method: &Method, uri: &Uri, body: &[u8]) -> Result<Caller, Response> {
    if headers.contains_key(RUNTIME_ID_HEADER) {
        // The runtime signs the path without its query string.
        let (user, runtime) = authenticate_runtime(&state.db, headers, method.as_str(), uri.path(), body, Utc::now().timestamp()).await?;
        return Ok(Caller { user, runtime: Some(runtime) });
    }
    let user = session_user(state, headers).await.map_err(IntoResponse::into_response)?;
    Ok(Caller { user, runtime: None })
}

fn err(e: impl Into<ApiError>) -> Response {
    e.into().into_response()
}

fn reply(result: Result<Response, Response>) -> Response {
    let mut response = result.unwrap_or_else(|r| r);
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("private, no-store"));
    response
}

fn rfc3339(at: DateTime<Utc>) -> String {
    at.to_rfc3339_opts(SecondsFormat::Secs, true)
}

fn bad(message: impl Into<String>) -> Response {
    err(ApiError::BadRequest(message.into()))
}

fn not_found() -> Response {
    err(ApiError::NotFound("No such project.".to_string()))
}

/// A path id: a UUID, else 404 (Postgres would answer 500 for a bad uuid).
fn path_id(id: &str) -> Result<String, Response> {
    uuid::Uuid::parse_str(id).map(|u| u.to_string()).map_err(|_| not_found())
}

type ProjectRow = (
    String,
    String,
    String,
    Option<String>,
    Option<String>,
    Value,
    Option<String>,
    Option<DateTime<Utc>>,
    DateTime<Utc>,
    DateTime<Utc>,
    String,
);

const COLUMNS: &str =
    "id::text, kind, title, description, instructions, metadata, adopted_computer_id, deleted_at, created_at, updated_at, visibility";

fn project((id, kind, title, description, instructions, metadata, adopted, deleted, created, updated, visibility): ProjectRow) -> Value {
    json!({
        "id": id,
        "kind": kind,
        "title": title,
        "description": description,
        "instructions": instructions,
        "metadata": metadata,
        "adopted_computer_id": adopted,
        "created_at": rfc3339(created),
        "updated_at": rfc3339(updated),
        "deleted_at": deleted.map(rfc3339),
        "visibility": visibility,
    })
}

fn check_kind(kind: &str) -> Result<(), Response> {
    if KINDS.contains(&kind) {
        Ok(())
    } else {
        Err(bad("kind must be chat, code, design or bot."))
    }
}

fn clean_title(title: &str) -> Result<String, Response> {
    let title = title.trim();
    if title.is_empty() {
        return Err(bad("title can't be empty."));
    }
    if title.chars().count() > MAX_TITLE_CHARS {
        return Err(bad(format!("title holds at most {MAX_TITLE_CHARS} characters.")));
    }
    Ok(title.to_string())
}

/// Optional text: blank is null; over `max` characters is a 400.
fn clean_text(field: &str, text: Option<&str>, max: usize) -> Result<Option<String>, Response> {
    let Some(text) = text.map(str::trim).filter(|t| !t.is_empty()) else { return Ok(None) };
    if text.chars().count() > max {
        return Err(bad(format!("{field} holds at most {max} characters.")));
    }
    Ok(Some(text.to_string()))
}

/// Metadata is a JSON object of at most 64 KiB; `brief`, when present, is an object or null.
fn check_metadata(metadata: &Value) -> Result<(), Response> {
    let Some(map) = metadata.as_object() else { return Err(bad("metadata must be a JSON object.")) };
    if metadata.to_string().len() > MAX_METADATA_BYTES {
        return Err(bad("metadata holds at most 64 KiB."));
    }
    if map.get("brief").is_some_and(|b| !(b.is_object() || b.is_null())) {
        return Err(bad("metadata.brief must be an object."));
    }
    Ok(())
}

fn parse_object(body: &Bytes, shape: &str) -> Result<Map<String, Value>, Response> {
    match serde_json::from_slice::<Value>(body) {
        Ok(Value::Object(map)) => Ok(map),
        _ => Err(bad(format!("Expected a JSON body {shape}."))),
    }
}

/// A string field, or a 400 when it is present with another type.
fn str_field<'a>(map: &'a Map<String, Value>, key: &str) -> Result<Option<&'a str>, Response> {
    match map.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => Ok(Some(s)),
        Some(_) => Err(bad(format!("{key} must be a string."))),
    }
}

async fn row_of(state: &ApiState, id: &str, user: &str) -> Result<Option<ProjectRow>, Response> {
    sqlx::query_as(&format!("SELECT {COLUMNS} FROM account_projects WHERE id = $1::uuid AND user_id = $2"))
        .bind(id)
        .bind(user)
        .fetch_optional(&state.db)
        .await
        .map_err(err)
}

#[derive(Deserialize)]
struct ListQuery {
    #[serde(default)]
    kind: Option<String>,
    #[serde(default)]
    include_adopted: Option<bool>,
    #[serde(default)]
    include_deleted: Option<bool>,
    /// `mine` (default) or `org`.
    #[serde(default)]
    scope: Option<String>,
}

async fn list(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    method: Method,
    uri: Uri,
    query: Result<Query<ListQuery>, axum::extract::rejection::QueryRejection>,
) -> Response {
    reply(async {
        if query.as_ref().is_ok_and(|Query(q)| q.scope.as_deref() == Some("org")) {
            let who = member(&state, &headers, &method, &uri, b"").await?;
            return org_list(&state, &who).await;
        }
        let who = caller(&state, &headers, &method, &uri, b"").await?;
        let Ok(Query(q)) = query else {
            return Err(bad("include_adopted and include_deleted are true or false."));
        };
        if !matches!(q.scope.as_deref(), None | Some("") | Some("mine")) {
            return Err(bad("scope is mine or org."));
        }
        let kind = q.kind.filter(|k| !k.is_empty());
        if let Some(kind) = kind.as_deref() {
            check_kind(kind)?;
        }
        let rows: Vec<ProjectRow> = sqlx::query_as(&format!(
            "SELECT {COLUMNS} FROM account_projects WHERE user_id = $1 AND ($2::text IS NULL OR kind = $2) \
             AND ($3 OR adopted_computer_id IS NULL) AND ($4 OR deleted_at IS NULL) \
             ORDER BY updated_at DESC, id LIMIT $5"
        ))
        .bind(&who.user)
        .bind(&kind)
        .bind(q.include_adopted.unwrap_or(true))
        .bind(q.include_deleted.unwrap_or(false))
        .bind(LIST_LIMIT)
        .fetch_all(&state.db)
        .await
        .map_err(err)?;
        Ok(Json(json!({ "projects": rows.into_iter().map(project).collect::<Vec<_>>() })).into_response())
    }
    .await)
}

async fn create(State(state): State<Arc<ApiState>>, headers: HeaderMap, method: Method, uri: Uri, body: Bytes) -> Response {
    reply(async {
        let who = caller(&state, &headers, &method, &uri, &body).await?;
        let shape = "{id?, kind, title, description?, instructions?, metadata?}";
        let map = parse_object(&body, shape)?;
        let id = match str_field(&map, "id")? {
            Some(raw) => uuid::Uuid::parse_str(raw).map_err(|_| bad("id must be a UUID."))?,
            None => uuid::Uuid::new_v4(),
        }
        .to_string();
        let kind = str_field(&map, "kind")?.ok_or_else(|| bad(format!("Expected a JSON body {shape}.")))?;
        check_kind(kind)?;
        let title = clean_title(str_field(&map, "title")?.unwrap_or(""))?;
        let description = clean_text("description", str_field(&map, "description")?, MAX_DESCRIPTION_CHARS)?;
        let instructions = clean_text("instructions", str_field(&map, "instructions")?, MAX_INSTRUCTIONS_CHARS)?;
        let metadata = match map.get("metadata") {
            None | Some(Value::Null) => json!({}),
            Some(m) => m.clone(),
        };
        check_metadata(&metadata)?;
        let inserted: Option<ProjectRow> = sqlx::query_as(&format!(
            "INSERT INTO account_projects (id, user_id, kind, title, description, instructions, metadata) \
             VALUES ($1::uuid, $2, $3, $4, $5, $6, $7) ON CONFLICT (id) DO NOTHING RETURNING {COLUMNS}"
        ))
        .bind(&id)
        .bind(&who.user)
        .bind(kind)
        .bind(&title)
        .bind(&description)
        .bind(&instructions)
        .bind(&metadata)
        .fetch_optional(&state.db)
        .await
        .map_err(err)?;
        if let Some(row) = inserted {
            return Ok((StatusCode::CREATED, Json(project(row))).into_response());
        }
        // The id exists: a retry of the same create answers the stored row.
        match row_of(&state, &id, &who.user).await? {
            Some(row) => Ok(Json(project(row)).into_response()),
            None => Err(err(ApiError::Conflict("That project id is taken.".to_string()))),
        }
    }
    .await)
}

async fn fetch(State(state): State<Arc<ApiState>>, headers: HeaderMap, method: Method, uri: Uri, Path(id): Path<String>) -> Response {
    reply(async {
        let who = caller(&state, &headers, &method, &uri, b"").await?;
        let id = path_id(&id)?;
        match row_of(&state, &id, &who.user).await? {
            Some(row) => Ok(Json(project(row)).into_response()),
            None => Err(not_found()),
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
        let who = caller(&state, &headers, &method, &uri, &body).await?;
        let id = path_id(&id)?;
        let map = parse_object(&body, "{kind?, title?, description?, instructions?, metadata?}")?;
        let kind = str_field(&map, "kind")?;
        if let Some(kind) = kind {
            check_kind(kind)?;
        }
        let title = str_field(&map, "title")?.map(clean_title).transpose()?;
        let set_description = map.contains_key("description");
        let description = clean_text("description", str_field(&map, "description")?, MAX_DESCRIPTION_CHARS)?;
        let set_instructions = map.contains_key("instructions");
        let instructions = clean_text("instructions", str_field(&map, "instructions")?, MAX_INSTRUCTIONS_CHARS)?;
        // Metadata merges by top-level key; a key set to null is removed.
        let metadata = match map.get("metadata") {
            None | Some(Value::Null) => None,
            Some(m) => {
                check_metadata(m)?;
                Some(m.clone())
            }
        };
        let row: Option<ProjectRow> = sqlx::query_as(&format!(
            "UPDATE account_projects SET \
               kind = COALESCE($3, kind), \
               title = COALESCE($4, title), \
               description = CASE WHEN $5 THEN $6 ELSE description END, \
               instructions = CASE WHEN $7 THEN $8 ELSE instructions END, \
               metadata = CASE WHEN $9::jsonb IS NULL THEN metadata ELSE jsonb_strip_nulls(metadata || $9::jsonb) END, \
               updated_at = now() \
             WHERE id = $1::uuid AND user_id = $2 AND deleted_at IS NULL RETURNING {COLUMNS}"
        ))
        .bind(&id)
        .bind(&who.user)
        .bind(kind)
        .bind(&title)
        .bind(set_description)
        .bind(&description)
        .bind(set_instructions)
        .bind(&instructions)
        .bind(&metadata)
        .fetch_optional(&state.db)
        .await
        .map_err(err)?;
        match row {
            Some(row) => Ok(Json(project(row)).into_response()),
            None => Err(not_found()),
        }
    }
    .await)
}

async fn remove(State(state): State<Arc<ApiState>>, headers: HeaderMap, method: Method, uri: Uri, Path(id): Path<String>) -> Response {
    reply(async {
        let who = caller(&state, &headers, &method, &uri, b"").await?;
        let id = path_id(&id)?;
        // One transaction: tombstone the project and, for a bot, erase its chat-only threads.
        let mut tx = state.db.begin().await.map_err(err)?;
        let kind: Option<String> = sqlx::query_scalar(
            "UPDATE account_projects SET \
               updated_at = CASE WHEN deleted_at IS NULL THEN now() ELSE updated_at END, \
               deleted_at = COALESCE(deleted_at, now()) \
             WHERE id = $1::uuid AND user_id = $2 RETURNING kind",
        )
        .bind(&id)
        .bind(&who.user)
        .fetch_optional(&mut *tx)
        .await
        .map_err(err)?;
        let Some(kind) = kind else {
            return Err(not_found());
        };
        if kind == "bot" {
            sqlx::query("DELETE FROM plan_threads WHERE project_id = $1::uuid AND user_id = $2")
                .bind(&id)
                .bind(&who.user)
                .execute(&mut *tx)
                .await
                .map_err(err)?;
        }
        tx.commit().await.map_err(err)?;
        Ok(StatusCode::NO_CONTENT.into_response())
    }
    .await)
}

async fn adopt(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    method: Method,
    uri: Uri,
    Path(id): Path<String>,
    body: Bytes,
) -> Response {
    reply(async {
        let who = caller(&state, &headers, &method, &uri, &body).await?;
        let id = path_id(&id)?;
        let map = parse_object(&body, "{computer_id}")?;
        let computer = str_field(&map, "computer_id")?.map(str::trim).filter(|c| !c.is_empty());
        let Some(computer) = computer.filter(|c| c.chars().count() <= MAX_COMPUTER_ID_CHARS) else {
            return Err(bad("computer_id is the runtime id of one of your computers."));
        };
        match &who.runtime {
            // A computer adopts only for itself.
            Some(runtime) if runtime != computer => {
                return Err(err(ApiError::Forbidden("A computer can adopt projects only for itself.".to_string())));
            }
            Some(_) => {}
            None => {
                let mine: bool = sqlx::query_scalar(
                    "SELECT EXISTS (SELECT 1 FROM runtime_devices WHERE id = $1 AND user_id = $2 AND revoked_at IS NULL)",
                )
                .bind(computer)
                .bind(&who.user)
                .fetch_one(&state.db)
                .await
                .map_err(err)?;
                if !mine {
                    return Err(bad("computer_id is the runtime id of one of your computers."));
                }
            }
        }
        // First computer wins; the same computer adopting again is a no-op. Office keeps a whole company in one of these
        // rows (`metadata.officeCompany`): no computer adopts it, or deleting that copy would delete the company.
        let row: Option<ProjectRow> = sqlx::query_as(&format!(
            "UPDATE account_projects SET \
               updated_at = CASE WHEN adopted_computer_id IS NULL THEN now() ELSE updated_at END, \
               adopted_computer_id = $3 \
             WHERE id = $1::uuid AND user_id = $2 AND deleted_at IS NULL \
               AND NOT (metadata ? 'officeCompany') \
               AND (adopted_computer_id IS NULL OR adopted_computer_id = $3) RETURNING {COLUMNS}"
        ))
        .bind(&id)
        .bind(&who.user)
        .bind(computer)
        .fetch_optional(&state.db)
        .await
        .map_err(err)?;
        if let Some(row) = row {
            return Ok(Json(project(row)).into_response());
        }
        match row_of(&state, &id, &who.user).await? {
            Some(row) if row.7.is_none() => Err(err(ApiError::Conflict("Another computer already adopted this project.".to_string()))),
            _ => Err(not_found()),
        }
    }
    .await)
}

// ---- Sharing in an organization (migration 172) ----

const MAX_COVER_CHARS: usize = 2_048;
const COPY_SUFFIX: &str = " (copy)";

/// The caller with their signed org claim and display name.
pub(crate) struct Member {
    pub(crate) user: String,
    pub(crate) org: Option<String>,
    pub(crate) name: Option<String>,
}

/// Like [`caller`], plus the org. A Clerk session gives its signed `o.id`
/// claim; a paired runtime gives the org stored on its `runtime_devices` row,
/// copied from the approving Clerk session's claim at pairing.
pub(crate) async fn member(
    state: &ApiState,
    headers: &HeaderMap,
    method: &Method,
    uri: &Uri,
    body: &[u8],
) -> Result<Member, Response> {
    if headers.contains_key(RUNTIME_ID_HEADER) {
        let (user, runtime) = authenticate_runtime(
            &state.db,
            headers,
            method.as_str(),
            uri.path(),
            body,
            Utc::now().timestamp(),
        )
        .await?;
        let org: Option<String> = sqlx::query_scalar(
            "SELECT organization_id FROM runtime_devices WHERE id = $1 AND user_id = $2",
        )
        .bind(&runtime)
        .bind(&user)
        .fetch_optional(&state.db)
        .await
        .map_err(err)?
        .flatten();
        return Ok(Member {
            user,
            org: org.filter(|o| !o.is_empty()),
            name: None,
        });
    }
    // Tests stand in for a Clerk session (and its org and name claims) with
    // these headers; compiled out of every non-test build.
    #[cfg(test)]
    if let Some(user) = test_header(headers, "x-test-session-user") {
        return Ok(Member {
            user,
            org: test_header(headers, "x-test-session-org"),
            name: test_header(headers, "x-test-session-name"),
        });
    }
    let user = crate::auth::require_session_user(&state.db, headers)
        .await
        .map_err(err)?;
    Ok(Member {
        user: user.id,
        org: user.organization_id.filter(|o| !o.is_empty()),
        name: user.name.filter(|n| !n.trim().is_empty()),
    })
}

#[cfg(test)]
fn test_header(headers: &HeaderMap, name: &str) -> Option<String> {
    headers
        .get(name)
        .and_then(|v| v.to_str().ok())
        .map(str::to_string)
}

/// `{error, message}` with one of the contract's codes.
fn coded(status: StatusCode, code: &str, message: &str) -> Response {
    (status, Json(json!({ "error": code, "message": message }))).into_response()
}

fn missing() -> Response {
    coded(StatusCode::NOT_FOUND, "not_found", "No such project.")
}

fn no_org() -> Response {
    coded(
        StatusCode::CONFLICT,
        "no_org",
        "Join or switch to an organization to share with it.",
    )
}

fn parse_visibility(map: &Map<String, Value>) -> Result<&'static str, Response> {
    match map.get("visibility").and_then(Value::as_str) {
        Some("private") => Ok("private"),
        Some("org") => Ok("org"),
        _ => Err(coded(
            StatusCode::BAD_REQUEST,
            "bad_visibility",
            "visibility is private or org.",
        )),
    }
}

/// A computer's project id (`valid_project_id` in allternit-api): 1-128 of `[A-Za-z0-9_-]`.
fn valid_project_id(id: &str) -> bool {
    (1..=128).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

fn copy_title(title: &str) -> String {
    let base: String = title
        .chars()
        .take(MAX_TITLE_CHARS - COPY_SUFFIX.chars().count())
        .collect();
    format!("{}{COPY_SUFFIX}", base.trim_end())
}

/// id, source, title, description, instructions, cover, owner name, org id, visibility, updated_at.
type SummaryRow = (
    String,
    String,
    String,
    Option<String>,
    Option<String>,
    Option<String>,
    String,
    String,
    String,
    DateTime<Utc>,
);

const SUMMARY_CLOUD: &str =
    "id::text, 'cloud'::text, title, description, instructions, metadata->>'cover', \
     COALESCE(owner_name, ''), COALESCE(org_id, ''), visibility, updated_at";
const SUMMARY_LISTING: &str =
    "project_id, 'computer'::text, title, description, instructions, cover, \
     COALESCE(owner_name, ''), COALESCE(org_id, ''), visibility, updated_at";

/// Optional fields go in only when set (`description?` in the contract).
fn put_some(map: &mut Map<String, Value>, fields: [(&str, Option<String>); 3]) {
    for (key, value) in fields {
        if let Some(value) = value {
            map.insert(key.to_string(), Value::String(value));
        }
    }
}

/// A `SharedProjectSummary`: the read-only view. Never threads or files.
fn summary(
    (id, source, title, description, instructions, cover, owner, org, visibility, updated): SummaryRow,
) -> Value {
    let mut map = Map::new();
    map.insert("id".into(), json!(id));
    map.insert("source".into(), json!(source));
    map.insert("title".into(), json!(title));
    put_some(
        &mut map,
        [
            ("description", description),
            ("instructions", instructions),
            ("cover", cover),
        ],
    );
    map.insert("ownerName".into(), json!(owner));
    map.insert("orgId".into(), json!(org));
    map.insert("visibility".into(), json!(visibility));
    map.insert("updatedAt".into(), json!(rfc3339(updated)));
    Value::Object(map)
}

/// `GET ?scope=org`: everything shared with the caller's org, cloud rows and
/// computer listings. A cloud row a computer adopted under the same id and
/// also listed shows once (the cloud row).
async fn org_list(state: &ApiState, who: &Member) -> Result<Response, Response> {
    let Some(org) = who.org.as_deref() else {
        return Ok(Json(json!({ "projects": [], "noOrg": true })).into_response());
    };
    let rows: Vec<SummaryRow> = sqlx::query_as(&format!(
        "SELECT {SUMMARY_CLOUD} FROM account_projects \
         WHERE org_id = $1 AND visibility = 'org' AND deleted_at IS NULL \
         UNION ALL \
         SELECT {SUMMARY_LISTING} FROM project_listings pl \
         WHERE pl.org_id = $1 AND pl.visibility = 'org' AND NOT EXISTS ( \
           SELECT 1 FROM account_projects ap WHERE ap.id::text = pl.project_id AND ap.user_id = pl.user_id \
             AND ap.org_id = $1 AND ap.visibility = 'org' AND ap.deleted_at IS NULL) \
         ORDER BY 10 DESC, 1 LIMIT $2"
    ))
    .bind(org)
    .bind(LIST_LIMIT)
    .fetch_all(&state.db)
    .await
    .map_err(err)?;
    Ok(
        Json(json!({ "projects": rows.into_iter().map(summary).collect::<Vec<_>>() }))
            .into_response(),
    )
}

async fn set_visibility(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    method: Method,
    uri: Uri,
    Path(id): Path<String>,
    body: Bytes,
) -> Response {
    reply(async {
        let who = member(&state, &headers, &method, &uri, &body).await?;
        let id = uuid::Uuid::parse_str(&id).map(|u| u.to_string()).map_err(|_| missing())?;
        let visibility = parse_visibility(&parse_object(&body, "{visibility}")?)?;
        if visibility == "org" && who.org.is_none() {
            return Err(no_org());
        }
        // Sharing stamps the org and owner name from the signed claim; going
        // private keeps them, and the org list filters on visibility.
        let row: Option<SummaryRow> = sqlx::query_as(&format!(
            "UPDATE account_projects SET visibility = $3, \
               org_id = CASE WHEN $3 = 'org' THEN $4 ELSE org_id END, \
               owner_name = CASE WHEN $3 = 'org' \
                 THEN COALESCE($5, (SELECT name FROM users WHERE id = $2), owner_name) ELSE owner_name END \
             WHERE id = $1::uuid AND user_id = $2 AND deleted_at IS NULL RETURNING {SUMMARY_CLOUD}"
        ))
        .bind(&id)
        .bind(&who.user)
        .bind(visibility)
        .bind(&who.org)
        .bind(&who.name)
        .fetch_optional(&state.db)
        .await
        .map_err(err)?;
        if let Some(row) = row {
            return Ok(Json(summary(row)).into_response());
        }
        let exists: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM account_projects WHERE id = $1::uuid AND deleted_at IS NULL)")
            .bind(&id)
            .fetch_one(&state.db)
            .await
            .map_err(err)?;
        Err(if exists { coded(StatusCode::FORBIDDEN, "not_owner", "Only the owner can share this project.") } else { missing() })
    }
    .await)
}

async fn put_listing(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    method: Method,
    uri: Uri,
    Path(project_id): Path<String>,
    body: Bytes,
) -> Response {
    reply(async {
        let who = member(&state, &headers, &method, &uri, &body).await?;
        if !valid_project_id(&project_id) {
            return Err(coded(StatusCode::BAD_REQUEST, "bad_project_id", "projectId is 1-128 letters, digits, _ or -."));
        }
        let map = parse_object(&body, "{visibility, title, description?, instructions?, cover?}")?;
        let visibility = parse_visibility(&map)?;
        if visibility == "org" && who.org.is_none() {
            return Err(no_org());
        }
        let title = clean_title(str_field(&map, "title")?.unwrap_or(""))?;
        let description = clean_text("description", str_field(&map, "description")?, MAX_DESCRIPTION_CHARS)?;
        let instructions = clean_text("instructions", str_field(&map, "instructions")?, MAX_INSTRUCTIONS_CHARS)?;
        let cover = clean_text("cover", str_field(&map, "cover")?, MAX_COVER_CHARS)?;
        // Upsert on (user_id, project_id): the caller only ever writes their own listing.
        let row: SummaryRow = sqlx::query_as(&format!(
            "INSERT INTO project_listings \
               (user_id, project_id, org_id, visibility, title, description, instructions, cover, owner_name, updated_at) \
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, COALESCE($9, (SELECT name FROM users WHERE id = $1)), now()) \
             ON CONFLICT (user_id, project_id) DO UPDATE SET \
               org_id = EXCLUDED.org_id, visibility = EXCLUDED.visibility, title = EXCLUDED.title, \
               description = EXCLUDED.description, instructions = EXCLUDED.instructions, cover = EXCLUDED.cover, \
               owner_name = COALESCE(EXCLUDED.owner_name, project_listings.owner_name), updated_at = now() \
             RETURNING {SUMMARY_LISTING}"
        ))
        .bind(&who.user)
        .bind(&project_id)
        .bind(&who.org)
        .bind(visibility)
        .bind(&title)
        .bind(&description)
        .bind(&instructions)
        .bind(&cover)
        .bind(&who.name)
        .fetch_one(&state.db)
        .await
        .map_err(err)?;
        Ok(Json(summary(row)).into_response())
    }
    .await)
}

type CopySource = (
    String,
    String,
    String,
    Option<String>,
    Option<String>,
    Value,
    String,
    Option<String>,
);

async fn copy(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    method: Method,
    uri: Uri,
    Path(id): Path<String>,
    body: Bytes,
) -> Response {
    reply(async {
        let who = member(&state, &headers, &method, &uri, &body).await?;
        // A cloud row: a new private row owned by the caller with the summary fields only.
        if let Ok(uuid) = uuid::Uuid::parse_str(&id) {
            let source: Option<CopySource> = sqlx::query_as(
                "SELECT user_id, kind, title, description, instructions, metadata, visibility, org_id \
                 FROM account_projects WHERE id = $1::uuid AND deleted_at IS NULL",
            )
            .bind(uuid.to_string())
            .fetch_optional(&state.db)
            .await
            .map_err(err)?;
            if let Some((owner, kind, title, description, instructions, metadata, visibility, org)) = source {
                if owner != who.user {
                    if visibility != "org" {
                        return Err(missing());
                    }
                    if org.is_none() || org != who.org {
                        return Err(not_in_org());
                    }
                }
                let metadata = match metadata.get("cover").filter(|c| !c.is_null()) {
                    Some(cover) => json!({ "cover": cover }),
                    None => json!({}),
                };
                let row: ProjectRow = sqlx::query_as(&format!(
                    "INSERT INTO account_projects (id, user_id, kind, title, description, instructions, metadata) \
                     VALUES ($1::uuid, $2, $3, $4, $5, $6, $7) RETURNING {COLUMNS}"
                ))
                .bind(uuid::Uuid::new_v4().to_string())
                .bind(&who.user)
                .bind(&kind)
                .bind(copy_title(&title))
                .bind(&description)
                .bind(&instructions)
                .bind(&metadata)
                .fetch_one(&state.db)
                .await
                .map_err(err)?;
                return Ok((StatusCode::CREATED, Json(json!({ "project": project(row) }))).into_response());
            }
        }
        // A computer listing: answer the summary; the client creates the copy
        // on the caller's own computer. The caller's own listing wins.
        if !valid_project_id(&id) {
            return Err(missing());
        }
        let listing: Option<(String, Option<String>, Option<String>, Option<String>)> = sqlx::query_as(
            "SELECT title, description, instructions, cover FROM project_listings \
             WHERE project_id = $1 AND (user_id = $2 OR (visibility = 'org' AND org_id = $3)) \
             ORDER BY (user_id = $2) DESC, updated_at DESC LIMIT 1",
        )
        .bind(&id)
        .bind(&who.user)
        .bind(&who.org)
        .fetch_optional(&state.db)
        .await
        .map_err(err)?;
        if let Some((title, description, instructions, cover)) = listing {
            let mut map = Map::new();
            map.insert("title".into(), json!(title));
            put_some(&mut map, [("description", description), ("instructions", instructions), ("cover", cover)]);
            return Ok(Json(json!({ "summary": Value::Object(map) })).into_response());
        }
        let shared: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM project_listings WHERE project_id = $1 AND visibility = 'org')")
            .bind(&id)
            .fetch_one(&state.db)
            .await
            .map_err(err)?;
        Err(if shared { not_in_org() } else { missing() })
    }
    .await)
}

fn not_in_org() -> Response {
    coded(
        StatusCode::FORBIDDEN,
        "not_in_org",
        "This project is shared with another organization.",
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::routes::test_support::{seed_runtime_device, test_state, MockGateway};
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
        read(router.clone().oneshot(req).await.unwrap()).await
    }

    async fn read(response: Response) -> (StatusCode, Value) {
        let status = response.status();
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        (status, if bytes.is_empty() { Value::Null } else { serde_json::from_slice(&bytes).unwrap() })
    }

    /// A request signed the way allternit-api's runtime → cloud calls are.
    async fn signed(router: &Router, method: &str, path: &str, runtime: &str, body: Option<Value>) -> (StatusCode, Value) {
        let bytes = body.map(|b| b.to_string().into_bytes()).unwrap_or_default();
        let key = crate::routes::runtime_pairing::sha256_hex(format!("token-of-{runtime}").as_bytes());
        let ts = Utc::now().timestamp();
        let signed_path = path.split('?').next().unwrap();
        let sig = crate::routes::runtime_relay::sign_runtime_request(&key, ts, method, signed_path, &bytes);
        let req = Request::builder()
            .method(method)
            .uri(path)
            .header("content-type", "application/json")
            .header("x-allternit-runtime-id", runtime)
            .header("x-allternit-runtime-ts", ts.to_string())
            .header("x-allternit-runtime-sig", sig)
            .body(Body::from(bytes))
            .unwrap();
        read(router.clone().oneshot(req).await.unwrap()).await
    }

    async fn setup() -> (Router, sqlx::PgPool) {
        let state = test_state(Arc::new(MockGateway::new(None, vec![]))).await;
        sqlx::raw_sql(include_str!("../../migrations_pg/141_plan_threads.sql")).execute(&state.db).await.expect("141 applies");
        sqlx::raw_sql(include_str!("../../migrations_pg/149_account_projects.sql")).execute(&state.db).await.expect("149 applies");
        sqlx::raw_sql(include_str!("../../migrations_pg/149_account_projects.sql")).execute(&state.db).await.expect("149 re-applies");
        sqlx::raw_sql(include_str!("../../migrations_pg/172_account_project_sharing.sql")).execute(&state.db).await.expect("172 applies");
        let db = state.db.clone();
        (routes().with_state(state), db)
    }

    #[tokio::test]
    async fn no_computer_person_creates_lists_edits_and_tombstones_projects() {
        let (router, _db) = setup().await;
        let id = "7d6c3c52-6d0f-4a3a-9a57-2f4f0d1b9b01";
        let body = json!({
            "id": id, "kind": "bot", "title": "  Morning helper ",
            "description": "Reads my mail", "metadata": { "cover": "sunrise", "brief": { "status": "ready", "local_date": "2026-11-18" } },
        });
        let (status, created) = send(&router, "POST", "/api/v1/account-projects", "user_a", Some(body.clone())).await;
        assert_eq!(status, StatusCode::CREATED, "{created}");
        assert_eq!((created["id"].as_str(), created["title"].as_str()), (Some(id), Some("Morning helper")));
        assert_eq!(created["metadata"]["brief"]["status"], "ready");
        assert!(created["adopted_computer_id"].is_null() && created["deleted_at"].is_null());

        // A retry with the same id answers the stored row, not a second project.
        let (status, again) = send(&router, "POST", "/api/v1/account-projects", "user_a", Some(body.clone())).await;
        assert_eq!((status, again["id"].as_str()), (StatusCode::OK, Some(id)));
        let (status, _) = send(&router, "POST", "/api/v1/account-projects", "user_b", Some(body)).await;
        assert_eq!(status, StatusCode::CONFLICT);

        let (status, code) = send(&router, "POST", "/api/v1/account-projects", "user_a", Some(json!({ "kind": "code", "title": "Site" }))).await;
        assert_eq!(status, StatusCode::CREATED, "{code}");
        let (_, bots) = send(&router, "GET", "/api/v1/account-projects?kind=bot", "user_a", None).await;
        assert_eq!(bots["projects"].as_array().unwrap().len(), 1);
        let (_, all) = send(&router, "GET", "/api/v1/account-projects", "user_a", None).await;
        assert_eq!(all["projects"].as_array().unwrap().len(), 2);
        let (_, other) = send(&router, "GET", "/api/v1/account-projects", "user_b", None).await;
        assert_eq!(other["projects"], json!([]));
        let (status, _) = send(&router, "GET", &format!("/api/v1/account-projects/{id}"), "user_b", None).await;
        assert_eq!(status, StatusCode::NOT_FOUND);

        // Edit: metadata merges by key, null removes one, description clears.
        let (status, edited) = send(&router, "PATCH", &format!("/api/v1/account-projects/{id}"), "user_a", Some(json!({
            "title": "Mail helper", "description": null, "metadata": { "cover": null, "emoji": "sun" },
        }))).await;
        assert_eq!(status, StatusCode::OK, "{edited}");
        assert_eq!(edited["title"], "Mail helper");
        assert!(edited["description"].is_null());
        assert_eq!(edited["metadata"], json!({ "emoji": "sun", "brief": { "status": "ready", "local_date": "2026-11-18" } }));

        for bad_body in [json!({ "kind": "folder", "title": "x" }), json!({ "kind": "code", "title": "  " }), json!({ "kind": "code", "title": "x", "metadata": [] }), json!({ "id": "nope", "kind": "code", "title": "x" })] {
            let (status, _) = send(&router, "POST", "/api/v1/account-projects", "user_a", Some(bad_body.clone())).await;
            assert_eq!(status, StatusCode::BAD_REQUEST, "{bad_body}");
        }

        // Delete is a tombstone: hidden from the default list, readable by id and with include_deleted.
        let (status, _) = send(&router, "DELETE", &format!("/api/v1/account-projects/{id}"), "user_b", None).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        let (status, _) = send(&router, "DELETE", &format!("/api/v1/account-projects/{id}"), "user_a", None).await;
        assert_eq!(status, StatusCode::NO_CONTENT);
        let (_, listed) = send(&router, "GET", "/api/v1/account-projects", "user_a", None).await;
        assert_eq!(listed["projects"].as_array().unwrap().len(), 1);
        let (_, with_deleted) = send(&router, "GET", "/api/v1/account-projects?include_deleted=true", "user_a", None).await;
        assert_eq!(with_deleted["projects"].as_array().unwrap().len(), 2);
        let (_, gone) = send(&router, "GET", &format!("/api/v1/account-projects/{id}"), "user_a", None).await;
        assert!(gone["deleted_at"].is_string());
        let (status, _) = send(&router, "PATCH", &format!("/api/v1/account-projects/{id}"), "user_a", Some(json!({ "title": "x" }))).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn the_first_computer_adopts_and_only_for_itself() {
        let (router, db) = setup().await;
        seed_runtime_device(&db, "rt_home", "user_a").await;
        seed_runtime_device(&db, "rt_work", "user_a").await;
        seed_runtime_device(&db, "rt_other", "user_b").await;
        let (_, made) = send(&router, "POST", "/api/v1/account-projects", "user_a", Some(json!({ "kind": "design", "title": "Logo" }))).await;
        let id = made["id"].as_str().unwrap().to_string();
        let adopted = format!("/api/v1/account-projects/{id}/adopted");

        // The computer sees the row with its own signed request (no Clerk session).
        let (status, pulled) = signed(&router, "GET", "/api/v1/account-projects?include_adopted=false", "rt_home", None).await;
        assert_eq!((status, pulled["projects"][0]["id"].as_str()), (StatusCode::OK, Some(id.as_str())), "{pulled}");
        let (status, _) = signed(&router, "GET", "/api/v1/account-projects", "rt_other", None).await;
        assert_eq!(status, StatusCode::OK);

        let (status, _) = signed(&router, "POST", &adopted, "rt_home", Some(json!({ "computer_id": "rt_work" }))).await;
        assert_eq!(status, StatusCode::FORBIDDEN);
        let (status, _) = signed(&router, "POST", &adopted, "rt_other", Some(json!({ "computer_id": "rt_other" }))).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        let (status, row) = signed(&router, "POST", &adopted, "rt_home", Some(json!({ "computer_id": "rt_home" }))).await;
        assert_eq!((status, row["adopted_computer_id"].as_str()), (StatusCode::OK, Some("rt_home")), "{row}");
        let (status, _) = signed(&router, "POST", &adopted, "rt_home", Some(json!({ "computer_id": "rt_home" }))).await;
        assert_eq!(status, StatusCode::OK);
        let (status, _) = send(&router, "POST", &adopted, "user_a", Some(json!({ "computer_id": "rt_work" }))).await;
        assert_eq!(status, StatusCode::CONFLICT);
        let (status, _) = send(&router, "POST", &adopted, "user_a", Some(json!({ "computer_id": "rt_other" }))).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);

        let (_, unadopted) = send(&router, "GET", "/api/v1/account-projects?include_adopted=false", "user_a", None).await;
        assert_eq!(unadopted["projects"], json!([]));
        let (_, all) = send(&router, "GET", "/api/v1/account-projects", "user_a", None).await;
        assert_eq!(all["projects"].as_array().unwrap().len(), 1);

        // The company Office keeps in the account stays there: a computer's copy could delete it.
        let (_, office) = send(&router, "POST", "/api/v1/account-projects", "user_a", Some(json!({ "kind": "bot", "title": "Bakery (Office)", "metadata": { "officeCompany": "personal" } }))).await;
        let office = format!("/api/v1/account-projects/{}", office["id"].as_str().unwrap());
        let (status, _) = signed(&router, "POST", &format!("{office}/adopted"), "rt_home", Some(json!({ "computer_id": "rt_home" }))).await;
        assert_eq!(status, StatusCode::CONFLICT);
        let (_, kept) = send(&router, "GET", &office, "user_a", None).await;
        assert!(kept["adopted_computer_id"].is_null(), "{kept}");

        // A bad signature is refused.
        let req = Request::builder().method("GET").uri("/api/v1/account-projects")
            .header("x-allternit-runtime-id", "rt_home").header("x-allternit-runtime-ts", Utc::now().timestamp().to_string())
            .header("x-allternit-runtime-sig", "v1=bad").body(Body::empty()).unwrap();
        assert_eq!(router.clone().oneshot(req).await.unwrap().status(), StatusCode::UNAUTHORIZED);
    }

    #[tokio::test]
    async fn deleting_a_bot_deletes_its_chat_only_threads_but_not_a_code_projects() {
        let state = test_state(Arc::new(MockGateway::new(None, vec![]))).await;
        sqlx::raw_sql(include_str!("../../migrations_pg/141_plan_threads.sql")).execute(&state.db).await.expect("141 applies");
        sqlx::raw_sql(include_str!("../../migrations_pg/149_account_projects.sql")).execute(&state.db).await.expect("149 applies");
        sqlx::raw_sql(include_str!("../../migrations_pg/172_account_project_sharing.sql")).execute(&state.db).await.expect("172 applies");
        let db = state.db.clone();
        let router = routes().merge(crate::routes::plan_threads::routes()).with_state(state);
        let plan = router.clone();
        let (_, bot) = send(&router, "POST", "/api/v1/account-projects", "user_a", Some(json!({ "kind": "bot", "title": "Helper" }))).await;
        let (_, code) = send(&router, "POST", "/api/v1/account-projects", "user_a", Some(json!({ "kind": "code", "title": "Site" }))).await;
        let (bot_id, code_id) = (bot["id"].as_str().unwrap(), code["id"].as_str().unwrap());
        for project in [bot_id, code_id] {
            let (status, _) = send(&plan, "POST", "/api/v1/plan-threads", "user_a", Some(json!({ "model": "plan/claude/sonnet", "project_id": project }))).await;
            assert_eq!(status, StatusCode::CREATED);
        }
        let (status, _) = send(&router, "DELETE", &format!("/api/v1/account-projects/{bot_id}"), "user_a", None).await;
        assert_eq!(status, StatusCode::NO_CONTENT);
        let left: Vec<Option<String>> = sqlx::query_scalar("SELECT project_id::text FROM plan_threads").fetch_all(&db).await.unwrap();
        assert_eq!(left, vec![Some(code_id.to_string())]);
    }


    /// A Clerk session with an org claim (or none) and a name claim.
    async fn send_in(
        router: &Router,
        method: &str,
        path: &str,
        user: &str,
        org: Option<&str>,
        body: Option<Value>,
    ) -> (StatusCode, Value) {
        let mut builder = Request::builder()
            .method(method)
            .uri(path)
            .header("x-test-session-user", user)
            .header("x-test-session-name", format!("Name of {user}"));
        if let Some(org) = org {
            builder = builder.header("x-test-session-org", org);
        }
        let req = match body {
            Some(body) => builder
                .header("content-type", "application/json")
                .body(Body::from(body.to_string()))
                .unwrap(),
            None => builder.body(Body::empty()).unwrap(),
        };
        read(router.clone().oneshot(req).await.unwrap()).await
    }

    #[tokio::test]
    async fn org_members_see_and_copy_shared_projects_but_other_orgs_do_not() {
        let state = test_state(Arc::new(MockGateway::new(None, vec![]))).await;
        for sql in [
            include_str!("../../migrations_pg/141_plan_threads.sql"),
            include_str!("../../migrations_pg/149_account_projects.sql"),
        ] {
            sqlx::raw_sql(sql)
                .execute(&state.db)
                .await
                .expect("base migrations apply");
        }
        for _ in 0..2 {
            sqlx::raw_sql(include_str!(
                "../../migrations_pg/172_account_project_sharing.sql"
            ))
            .execute(&state.db)
            .await
            .expect("172 applies and re-applies");
        }
        sqlx::raw_sql("CREATE TABLE IF NOT EXISTS users (id TEXT PRIMARY KEY, name TEXT)")
            .execute(&state.db)
            .await
            .unwrap();
        let router = routes().with_state(state);
        let org_list = "/api/v1/account-projects?scope=org";

        // No org: an empty list, and sharing to the org is refused.
        let (status, none) = send_in(&router, "GET", org_list, "solo", None, None).await;
        assert_eq!(
            (status, none.clone()),
            (StatusCode::OK, json!({ "projects": [], "noOrg": true }))
        );
        let (_, mine) = send_in(
            &router,
            "POST",
            "/api/v1/account-projects",
            "solo",
            None,
            Some(json!({ "kind": "code", "title": "Mine" })),
        )
        .await;
        let path = format!(
            "/api/v1/account-projects/{}/visibility",
            mine["id"].as_str().unwrap()
        );
        let (status, body) = send_in(
            &router,
            "PUT",
            &path,
            "solo",
            None,
            Some(json!({ "visibility": "org" })),
        )
        .await;
        assert_eq!(
            (status, body["error"].as_str()),
            (StatusCode::CONFLICT, Some("no_org"))
        );

        // The owner shares a cloud project; org_id and ownerName come from the claim, never the body.
        let (_, made) = send_in(&router, "POST", "/api/v1/account-projects", "ann", Some("org_a"), Some(json!({
            "kind": "design", "title": "Brand refresh", "instructions": "Use the grid", "metadata": { "cover": "violet", "brief": { "status": "ready" } },
        }))).await;
        let id = made["id"].as_str().unwrap().to_string();
        let visibility = format!("/api/v1/account-projects/{id}/visibility");
        let (status, shared) = send_in(
            &router,
            "PUT",
            &visibility,
            "ann",
            Some("org_a"),
            Some(json!({ "visibility": "org", "org_id": "org_b" })),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{shared}");
        assert_eq!(
            (
                shared["source"].as_str(),
                shared["orgId"].as_str(),
                shared["ownerName"].as_str()
            ),
            (Some("cloud"), Some("org_a"), Some("Name of ann"))
        );
        assert_eq!(shared["cover"], "violet");
        let (status, body) = send_in(
            &router,
            "PUT",
            &visibility,
            "bob",
            Some("org_a"),
            Some(json!({ "visibility": "private" })),
        )
        .await;
        assert_eq!(
            (status, body["error"].as_str()),
            (StatusCode::FORBIDDEN, Some("not_owner"))
        );
        let (status, body) = send_in(
            &router,
            "PUT",
            &visibility,
            "ann",
            Some("org_a"),
            Some(json!({ "visibility": "team" })),
        )
        .await;
        assert_eq!(
            (status, body["error"].as_str()),
            (StatusCode::BAD_REQUEST, Some("bad_visibility"))
        );

        // A computer project is listed; a bad id is refused.
        let (status, listed) = send_in(
            &router,
            "PUT",
            "/api/v1/account-projects/listings/proj_local-1",
            "ann",
            Some("org_a"),
            Some(json!({
                "visibility": "org", "title": "Docs rewrite", "description": "Plain words",
            })),
        )
        .await;
        assert_eq!(
            (status, listed["source"].as_str(), listed["id"].as_str()),
            (StatusCode::OK, Some("computer"), Some("proj_local-1")),
            "{listed}"
        );
        assert!(listed.get("instructions").is_none());
        let (status, body) = send_in(
            &router,
            "PUT",
            "/api/v1/account-projects/listings/bad%20id",
            "ann",
            Some("org_a"),
            Some(json!({ "visibility": "org", "title": "x" })),
        )
        .await;
        assert_eq!(
            (status, body["error"].as_str()),
            (StatusCode::BAD_REQUEST, Some("bad_project_id"))
        );

        // Same org sees both, with the summary only; another org sees none.
        let (_, seen) = send_in(&router, "GET", org_list, "bob", Some("org_a"), None).await;
        let sources: Vec<&str> = seen["projects"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| p["source"].as_str().unwrap())
            .collect();
        assert_eq!(sources.len(), 2, "{seen}");
        assert!(sources.contains(&"cloud") && sources.contains(&"computer"));
        assert!(seen["projects"]
            .as_array()
            .unwrap()
            .iter()
            .all(|p| p.get("metadata").is_none()));
        let (_, other) = send_in(&router, "GET", org_list, "cat", Some("org_b"), None).await;
        assert_eq!(other["projects"], json!([]));

        // Copy: a member gets a private row of their own; another org is refused.
        let copy = format!("/api/v1/account-projects/{id}/copy");
        let (status, body) = send_in(&router, "POST", &copy, "cat", Some("org_b"), None).await;
        assert_eq!(
            (status, body["error"].as_str()),
            (StatusCode::FORBIDDEN, Some("not_in_org"))
        );
        let (status, copied) = send_in(&router, "POST", &copy, "bob", Some("org_a"), None).await;
        assert_eq!(status, StatusCode::CREATED, "{copied}");
        assert_eq!(copied["project"]["title"], "Brand refresh (copy)");
        assert_eq!(copied["project"]["metadata"], json!({ "cover": "violet" }));
        let (_, bobs) = send_in(
            &router,
            "GET",
            "/api/v1/account-projects",
            "bob",
            Some("org_a"),
            None,
        )
        .await;
        assert_eq!(bobs["projects"].as_array().unwrap().len(), 1);
        let (_, still) = send_in(&router, "GET", org_list, "bob", Some("org_a"), None).await;
        assert_eq!(
            still["projects"].as_array().unwrap().len(),
            2,
            "a copy is private"
        );

        let (status, summary) = send_in(
            &router,
            "POST",
            "/api/v1/account-projects/proj_local-1/copy",
            "bob",
            Some("org_a"),
            None,
        )
        .await;
        assert_eq!(
            (status, summary["summary"]["title"].as_str()),
            (StatusCode::OK, Some("Docs rewrite")),
            "{summary}"
        );
        let (status, _) = send_in(
            &router,
            "POST",
            "/api/v1/account-projects/proj_local-1/copy",
            "cat",
            Some("org_b"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::FORBIDDEN);
        let (status, _) = send_in(
            &router,
            "POST",
            "/api/v1/account-projects/nothing_here/copy",
            "bob",
            Some("org_a"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::NOT_FOUND);

        // Going private hides it from the org but keeps the row.
        let (status, _) = send_in(
            &router,
            "PUT",
            &visibility,
            "ann",
            Some("org_a"),
            Some(json!({ "visibility": "private" })),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        let (_, after) = send_in(&router, "GET", org_list, "bob", Some("org_a"), None).await;
        assert_eq!(after["projects"].as_array().unwrap().len(), 1);
    }
}
