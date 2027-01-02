//! Artifacts v2 HTTP API (contract: docs/design/artifacts-v2.md §3).
//!
//! One account-level store of typed artifacts that every surface reads and
//! writes. Everything under `/api/v2/artifacts` resolves the caller with
//! `auth::resolve_user_scoped(.., "compute")` (Clerk session or a scoped API
//! token). The public link route (`/api/v2/public/artifacts/:id`) takes no
//! auth and serves only `visibility = 'link'` artifacts the sharing policy
//! still allows. A caller without access gets 404 so existence isn't
//! revealed; a caller who can see an artifact but lacks the level an action
//! needs gets 403.
//!
//! | Action                                              | Needs   |
//! |-----------------------------------------------------|---------|
//! | read artifact / versions                            | view    |
//! | append version, rename, change icon                 | edit    |
//! | sharing, `shared_version`, capabilities, delete     | owner   |
//!
//! Viewers and commenters see `shared_version` (or the latest when it is
//! NULL); editors and the owner see every version.
//!
//! The `/api/v2` prefix keeps clear of every `/api/v1/artifacts*` path
//! (allternit-api's sectioned store, which Desktop proxies on the same
//! origin scheme). Merged into the public router in `lib.rs` because each
//! handler authenticates itself (the legacy auth layer only knows API
//! tokens).

use std::collections::HashMap;
use std::sync::Arc;

use axum::{
    extract::{DefaultBodyLimit, Path, Query, State},
    http::{header, HeaderMap, HeaderValue, StatusCode},
    response::{IntoResponse, Response},
    routing::get,
    Json, Router,
};
use bytes::Bytes;
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use chrono::{DateTime, SecondsFormat, Utc};
use serde::Deserialize;
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};
use sqlx::{FromRow, PgPool};

use crate::artifacts::access::{
    compute_access, visible_version, Access, AccessFacts, Caller, ShareGrant, Via,
};
use crate::artifacts::error::ArtifactError;
use crate::artifacts::sharing::{
    self, policy, uses_ai_or_connectors, validate_capabilities, validate_sharing, OrgSettings,
    ShareInput, SharingSubject,
};
use crate::artifacts::{ids, kinds, MAX_BODY_BYTES, MAX_REQUEST_BYTES};
use crate::routes::runtime_pairing::{device_token_from_headers, runtime_device_for_token};
use crate::{auth, ApiState};

// Page runtime (storage, consents, AI) and the org "Shared outside" list.
#[path = "artifact_runtime.rs"]
pub(crate) mod artifact_runtime;
// "Who can reach this": an app's data, counts and the shared storage rule.
#[path = "artifact_data_access.rs"]
pub(crate) mod artifact_data_access;
// App-origin sessions (D15): one-time handoff -> per-app session.
#[path = "app_handoff.rs"]
pub mod app_handoff;
// Motion cloud render (jobs, queue, MP4 download).
#[path = "artifact_render.rs"]
mod artifact_render;
#[path = "hosted_forms.rs"]
pub(crate) mod hosted_forms;
#[path = "hosted_sites.rs"]
pub(crate) mod hosted_sites;

pub(crate) type Result<T> = std::result::Result<T, ArtifactError>;

const DEFAULT_LIST_LIMIT: i64 = 50;
const MAX_LIST_LIMIT: i64 = 100;
const MAX_TITLE_CHARS: usize = 300;
const MAX_ICON_CHARS: usize = 32;
const MAX_JSON_FIELD_BYTES: usize = 16 * 1024;
const MAX_ALLOWED_EXTERNAL: usize = 1000;
/// Artifact kinds `put_app` refuses (F5): Docs, Sheets, Slides.
const OFFICE_KINDS: [&str; 3] = ["doc", "sheet", "slides"];
/// `plan_status` values (migration 166 checks the same list). NULL reads as `open`.
const PLAN_STATUSES: [&str; 3] = ["open", "approved", "done"];
const DEFAULT_PUBLIC_BASE_URL: &str = "https://ai.allternit.com/a";

#[path = "app_workspace.rs"]
mod app_workspace;
#[path = "app_widgets.rs"]
mod app_widgets;
#[path = "app_agent_control.rs"]
mod app_agent_control;

pub fn routes() -> Router<Arc<ApiState>> {
    Router::new()
        .route("/api/v2/app-sites", get(app_workspace::sites).put(app_workspace::bookmark).layer(DefaultBodyLimit::max(1024)))
        .route("/api/v2/artifacts/:id/workspace", get(app_workspace::read).put(app_workspace::write).patch(app_workspace::edit).layer(DefaultBodyLimit::max(4096)))
        .route(
            "/api/v2/artifacts",
            get(list_artifacts)
                .post(create_artifact)
                .layer(DefaultBodyLimit::max(MAX_REQUEST_BYTES)),
        )
        .route("/api/v1/artifacts/counts", get(count_artifacts))
        .route(
            "/api/v2/artifacts/:id",
            get(get_artifact).patch(patch_artifact).delete(delete_artifact),
        )
        .route(
            "/api/v2/artifacts/:id/versions",
            get(list_versions)
                .post(append_version)
                .layer(DefaultBodyLimit::max(MAX_REQUEST_BYTES)),
        )
        .route("/api/v2/artifacts/:id/versions/:version", get(get_version))
        .route(
            "/api/v2/artifacts/:id/sharing",
            get(get_sharing).put(put_sharing),
        )
        .route("/api/v2/artifacts/:id/library", axum::routing::put(set_library_archive))
        .route("/api/v2/public/artifacts/:id", get(public_artifact))
        // Apps + MCP 2026 (migration 161): make an artifact an app, and the
        // public app record by its slug (no auth).
        .route("/api/v2/artifacts/:id/app/identity", axum::routing::put(update_app_identity))
        .route("/api/v2/artifacts/:id/app", get(get_app).put(put_app).patch(publish_version))
        .route("/api/v2/public/apps/:slug", get(public_app))
        .route("/api/v2/public/apps/:slug/content", get(public_app_content))
        .route(
            "/api/v2/org/artifact-settings",
            get(get_org_settings).put(put_org_settings),
        )
        .merge(artifact_runtime::routes())
        .merge(artifact_data_access::routes())
        .merge(app_widgets::routes())
        .merge(app_agent_control::routes())
        .merge(artifact_render::routes())
        .merge(hosted_forms::routes())
        .merge(hosted_sites::routes())
        .merge(app_handoff::routes())
}

// ---------------------------------------------------------------------------
// Rows and shared helpers
// ---------------------------------------------------------------------------

const ARTIFACT_COLUMNS: &str = "id, owner_id, org_id, kind, runtime_version, title, icon, \
    template_id, origin, capabilities, current_version, shared_version, visibility, \
    link_level, thumbnail_url, created_at, updated_at";

#[derive(Debug, Clone, FromRow)]
pub(crate) struct ArtifactRow {
    pub(crate) id: String,
    pub(crate) owner_id: String,
    pub(crate) org_id: Option<String>,
    pub(crate) kind: String,
    runtime_version: i32,
    title: String,
    icon: Option<String>,
    template_id: Option<String>,
    origin: Value,
    capabilities: Value,
    current_version: i32,
    shared_version: Option<i32>,
    visibility: String,
    #[allow(dead_code)]
    link_level: String,
    thumbnail_url: Option<String>,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
}

impl ArtifactRow {
    fn facts(&self) -> AccessFacts<'_> {
        AccessFacts {
            owner_id: &self.owner_id,
            org_id: self.org_id.as_deref(),
            visibility: &self.visibility,
        }
    }

    fn subject(&self) -> SharingSubject<'_> {
        SharingSubject {
            artifact_id: &self.id,
            kind: &self.kind,
            owner_id: &self.owner_id,
            org_id: self.org_id.as_deref(),
            capabilities: &self.capabilities,
        }
    }
}

#[derive(Debug, Clone, FromRow)]
struct VersionRow {
    version: i32,
    body: String,
    body_format: String,
    meta: Value,
    size_bytes: i32,
    sha256: String,
    author_id: String,
    created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, FromRow)]
struct ShareRow {
    artifact_id: String,
    principal_type: String,
    principal_id: String,
    level: String,
    expires_at: Option<DateTime<Utc>>,
    accepted_at: Option<DateTime<Utc>>,
}

impl ShareRow {
    fn grant(&self) -> ShareGrant {
        ShareGrant {
            principal_type: self.principal_type.clone(),
            principal_id: self.principal_id.clone(),
            level: self.level.clone(),
            expires_at: self.expires_at,
            accepted_at: self.accepted_at,
        }
    }
}

pub(crate) fn ts(at: DateTime<Utc>) -> String {
    at.to_rfc3339_opts(SecondsFormat::Micros, true)
}

/// Whether the request is a person's own interactive session. OAuth access
/// tokens pass the same Clerk check as sessions, and agent or runtime calls can
/// carry the person's token, so both are ruled out here.
pub(crate) async fn person_session(headers: &HeaderMap) -> bool {
    if crate::routes::kernel_relay::machine_marker(headers).is_some() {
        return false;
    }
    // Tests stand in for a session with this header (see account_projects::member).
    #[cfg(test)]
    if headers.contains_key("x-test-session-user") {
        return true;
    }
    crate::routes::sign_requests::interactive_signer(headers).await.is_ok()
}

/// 403 for what only a person may change about an app.
pub(crate) fn session_required() -> ArtifactError {
    ArtifactError::coded(
        StatusCode::FORBIDDEN,
        "session_required",
        "Only you can do this, signed in to Allternit. Open the app's settings. Bots and API keys can't.",
    )
}

pub(crate) async fn caller(state: &ApiState, headers: &HeaderMap) -> Result<Caller> {
    // D15: an app origin (<slug>.allternitusercontent.com) never acts with a
    // workspace session; it uses an app session (app_handoff) or nothing.
    app_handoff::refuse_app_origin(headers)?;
    // Tests stand in for Clerk sessions (org, role, email) with this header;
    // compiled out of every non-test build.
    #[cfg(test)]
    if let Some(raw) = headers.get("x-test-caller").and_then(|v| v.to_str().ok()) {
        let v: Value = serde_json::from_str(raw).expect("x-test-caller is JSON");
        let field = |k: &str| v.get(k).and_then(Value::as_str).map(str::to_string);
        return Ok(Caller {
            id: field("id").expect("x-test-caller.id"),
            email: field("email"),
            name: field("name"),
            image_url: None,
            org_id: field("org_id"),
            org_role: field("org_role"),
            via: match field("via").as_deref() {
                None => Via::Session,
                Some("device") => Via::Device,
                Some(_) => Via::ApiToken,
            },
        });
    }
    match auth::resolve_user_scoped(&state.db, headers, "compute").await {
        Ok(user) => {
            let mut who = Caller::from_resolved(&user);
            if who.is_person() && !person_session(headers).await {
                who.via = Via::ApiToken;
            }
            Ok(who)
        }
        // A paired device's `gizzi login` token (`allternit_runtime_…`) acts
        // as the device's owner, with no org or email (the gizzi
        // `artifact_*` tools fall back to it when no API key is set). Same
        // check as /api/v1/me/usage: hash lookup, expiry, revocation.
        Err(primary) => {
            let Some(token) = device_token_from_headers(headers) else {
                return Err(primary.into());
            };
            let device = runtime_device_for_token(&state.db, token, None).await?;
            Ok(Caller { id: device.user_id, via: Via::Device, ..Caller::default() })
        }
    }
}

async fn fetch_row(db: &PgPool, id: &str) -> Result<Option<ArtifactRow>> {
    Ok(sqlx::query_as::<_, ArtifactRow>(&format!(
        "SELECT {ARTIFACT_COLUMNS} FROM artifacts WHERE id = $1"
    ))
    .bind(id)
    .fetch_optional(db)
    .await?)
}

/// What the live app may use: the capabilities its owner approved
/// (`app_capability_snapshot`), never what a draft asks for. `declared` is the
/// artifact's own list, which belongs to its latest version. While a newer
/// version waits, that list is the draft's and is ignored; when the live version
/// is the latest it still narrows the approval. Pages that are not apps (no tier,
/// as in `app_gate`) use what they declare.
fn live_capabilities(declared: &Value, approved: Option<&Value>, is_app: bool, waiting: bool) -> Value {
    if !is_app {
        return declared.clone();
    }
    let on = |caps: &Value, key: &str| caps.get(key).and_then(Value::as_bool).unwrap_or(false);
    let connectors = |caps: &Value| caps.get("connectors").and_then(Value::as_array).cloned().unwrap_or_default();
    let tools = |entry: &Value| entry.get("tools").and_then(Value::as_array).cloned().unwrap_or_default();
    let none = json!({});
    let approved = approved.unwrap_or(&none);
    let mut out = Map::new();
    for key in ["storage", "ai"] {
        if on(approved, key) && (waiting || on(declared, key)) {
            out.insert(key.to_string(), json!(true));
        }
    }
    let mut kept = connectors(approved);
    if !waiting {
        let declared = connectors(declared);
        kept = kept
            .iter()
            .flat_map(|a| declared.iter().filter(move |d| d["connector"] == a["connector"]).map(move |d| (a, d)))
            .filter_map(|(a, d)| {
                // An entry without tools names the whole connector.
                let (mine, theirs) = (tools(a), tools(d));
                if mine.is_empty() {
                    return Some(d.clone());
                }
                if theirs.is_empty() {
                    return Some(a.clone());
                }
                let both: Vec<Value> = mine.into_iter().filter(|t| theirs.contains(t)).collect();
                (!both.is_empty()).then(|| json!({ "connector": a["connector"], "tools": both }))
            })
            .collect();
    }
    if !kept.is_empty() {
        out.insert("connectors".to_string(), Value::Array(kept));
    }
    Value::Object(out)
}

/// The row with `capabilities` replaced by [`live_capabilities`], for the routes
/// that run or serve the live app. Read in one statement, so the approval, the
/// draft's list and the version pointers always belong together.
async fn with_live_capabilities<'e>(db: impl sqlx::PgExecutor<'e>, mut row: ArtifactRow) -> Result<ArtifactRow> {
    let (declared, approved, is_app, waiting) = sqlx::query_as::<_, (Value, Option<Value>, bool, bool)>(
        "SELECT capabilities, app_capability_snapshot, app_permission_tier IS NOT NULL, \
             COALESCE(app_pinned_version <> current_version, false) FROM artifacts WHERE id = $1",
    )
    .bind(&row.id)
    .fetch_optional(db)
    .await?
    .ok_or_else(ArtifactError::not_found)?;
    row.capabilities = live_capabilities(&declared, approved.as_ref(), is_app, waiting);
    Ok(row)
}

async fn fetch_shares(db: &PgPool, ids: &[String]) -> Result<Vec<ShareRow>> {
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    Ok(sqlx::query_as::<_, ShareRow>(
        "SELECT artifact_id, principal_type, principal_id, level, expires_at, accepted_at \
         FROM artifact_shares WHERE artifact_id = ANY($1) \
         ORDER BY created_at, principal_type, principal_id",
    )
    .bind(ids)
    .fetch_all(db)
    .await?)
}

async fn fetch_version(db: &PgPool, id: &str, version: i32) -> Result<Option<VersionRow>> {
    Ok(sqlx::query_as::<_, VersionRow>(
        "SELECT version, body, body_format, meta, size_bytes, sha256, author_id, created_at \
         FROM artifact_versions WHERE artifact_id = $1 AND version = $2",
    )
    .bind(id)
    .bind(version)
    .fetch_optional(db)
    .await?)
}

/// The org's artifact settings, or the defaults when it has no row.
pub(crate) async fn org_settings(db: &PgPool, org_id: &str) -> Result<OrgSettings> {
    #[derive(FromRow)]
    struct Row {
        enabled: bool,
        templates: Value,
        external_sharing: bool,
        outside_invites: bool,
        presence: bool,
        connectors: bool,
        allowed_external: Value,
    }
    let row = sqlx::query_as::<_, Row>(
        "SELECT enabled, templates, external_sharing, outside_invites, presence, connectors, \
         allowed_external FROM org_artifact_settings WHERE org_id = $1",
    )
    .bind(org_id)
    .fetch_optional(db)
    .await?;
    Ok(match row {
        None => OrgSettings::default(),
        Some(row) => OrgSettings {
            enabled: row.enabled,
            templates: row.templates,
            external_sharing: row.external_sharing,
            outside_invites: row.outside_invites,
            presence: row.presence,
            connectors: row.connectors,
            allowed_external: row
                .allowed_external
                .as_array()
                .map(|list| list.iter().filter_map(|v| v.as_str().map(str::to_string)).collect())
                .unwrap_or_default(),
        },
    })
}

async fn settings_for(db: &PgPool, org_id: Option<&str>) -> Result<Option<OrgSettings>> {
    match org_id {
        Some(org) => Ok(Some(org_settings(db, org).await?)),
        None => Ok(None),
    }
}

/// Best-effort display names from the `users` mirror (Clerk webhook). A
/// missing table or row just means no name.
pub(crate) async fn profiles(db: &PgPool, ids: &[String]) -> HashMap<String, (Option<String>, Option<String>)> {
    if ids.is_empty() {
        return HashMap::new();
    }
    sqlx::query_as::<_, (String, Option<String>, Option<String>)>(
        "SELECT id, name, avatar_url FROM users WHERE id = ANY($1)",
    )
    .bind(ids)
    .fetch_all(db)
    .await
    .map(|rows| rows.into_iter().map(|(id, name, avatar)| (id, (name, avatar))).collect())
    .unwrap_or_default()
}

/// Load an artifact and the caller's access to it; 404 when they have none.
/// An outside email invite is marked accepted (and stops expiring) the first
/// time its invitee opens the artifact signed in with that email.
pub(crate) async fn load_with_access(db: &PgPool, id: &str, caller: &Caller) -> Result<(ArtifactRow, Access)> {
    let row = fetch_row(db, id).await?.ok_or_else(ArtifactError::not_found)?;
    let shares = fetch_shares(db, std::slice::from_ref(&row.id)).await?;
    let grants: Vec<ShareGrant> = shares.iter().map(ShareRow::grant).collect();
    let now = Utc::now();
    let access = match compute_access(&row.facts(), caller, &grants, now) {
        Some(access) => access,
        // Spaces beta (migration 181): an artifact its owner placed in a team
        // space is viewable by that space's members. Strict deny on any error
        // (before 181 is applied the tables are missing).
        None => {
            let in_space = crate::routes::spaces::artifact_in_members_space(db, &row.id, &row.owner_id, &caller.id)
                .await
                .unwrap_or(false);
            if in_space { Access::View } else { return Err(ArtifactError::not_found()) }
        }
    };
    if access != Access::Owner {
        if let Some(email) = caller.email.as_deref() {
            let pending = grants.iter().any(|g| {
                g.principal_type == "email"
                    && g.principal_id == email
                    && g.accepted_at.is_none()
                    && g.is_live(now)
            });
            if pending {
                sqlx::query(
                    "UPDATE artifact_shares SET accepted_at = now(), expires_at = NULL \
                     WHERE artifact_id = $1 AND principal_type = 'email' AND principal_id = $2 \
                       AND accepted_at IS NULL",
                )
                .bind(&row.id)
                .bind(email)
                .execute(db)
                .await?;
            }
        }
    }
    Ok((row, access))
}

pub(crate) fn require(access: Access, needed: Access, what: &str) -> Result<()> {
    if access >= needed {
        Ok(())
    } else {
        Err(ArtifactError::forbidden(format!(
            "{what} needs {} access; you have {}",
            needed.as_str(),
            access.as_str()
        )))
    }
}

fn owner_json(owner_id: &str, caller: &Caller, names: &HashMap<String, (Option<String>, Option<String>)>) -> Value {
    let (name, image_url) = if owner_id == caller.id {
        (caller.name.clone(), caller.image_url.clone())
    } else {
        names.get(owner_id).cloned().unwrap_or((None, None))
    };
    json!({ "id": owner_id, "name": name, "image_url": image_url })
}

/// The owner sees the full origin; everyone else only where it came from.
fn origin_json(origin: &Value, access: Access) -> Value {
    if access == Access::Owner {
        return origin.clone();
    }
    let mut out = Map::new();
    for key in ["surface", "legacy_source"] {
        if let Some(value) = origin.get(key) {
            out.insert(key.to_string(), value.clone());
        }
    }
    Value::Object(out)
}

/// `plan_status` (NULL read as `open`) of the plan rows among `rows`, by id.
/// Only plan rows read the 166 column, so no other kind depends on it and the
/// shared `ARTIFACT_COLUMNS` / `ArtifactRow` stay as they were.
async fn plan_statuses(db: &PgPool, rows: &[ArtifactRow]) -> Result<HashMap<String, String>> {
    let ids: Vec<String> = rows.iter().filter(|r| r.kind == kinds::PLAN).map(|r| r.id.clone()).collect();
    if ids.is_empty() {
        return Ok(HashMap::new());
    }
    let found: Vec<(String, String)> =
        sqlx::query_as("SELECT id, COALESCE(plan_status, 'open') FROM artifacts WHERE id = ANY($1)")
            .bind(&ids)
            .fetch_all(db)
            .await?;
    Ok(found.into_iter().collect())
}

/// `plans` comes from `plan_statuses`; a plan row gets `plan: {status}`,
/// every other kind has no `plan` field.
fn summary_json(
    row: &ArtifactRow,
    access: Access,
    caller: &Caller,
    names: &HashMap<String, (Option<String>, Option<String>)>,
    plans: &HashMap<String, String>,
) -> Value {
    let mut out = json!({
        "id": row.id,
        "kind": row.kind,
        "title": row.title,
        "icon": row.icon,
        "owner": owner_json(&row.owner_id, caller, names),
        "updated_at": ts(row.updated_at),
        "current_version": row.current_version,
        "visibility": row.visibility,
        "my_access": access,
        "origin": origin_json(&row.origin, access),
        "runtime_version": row.runtime_version,
        "thumbnail_url": row.thumbnail_url,
    });
    if row.kind == kinds::PLAN {
        let status = plans.get(&row.id).map(String::as_str).unwrap_or("open");
        out["plan"] = json!({ "status": status });
    }
    out
}

fn version_json(version: &VersionRow, with_body: bool) -> Value {
    let mut out = json!({
        "version": version.version,
        "body_format": version.body_format,
        "meta": version.meta,
        "size_bytes": version.size_bytes,
        "sha256": version.sha256,
        "author_id": version.author_id,
        "created_at": ts(version.created_at),
    });
    if with_body {
        out["body"] = Value::String(version.body.clone());
    }
    out
}

/// The full `Artifact` for this caller, with the version they see.
async fn artifact_json(db: &PgPool, row: &ArtifactRow, access: Access, caller: &Caller) -> Result<Value> {
    let names = if row.owner_id == caller.id {
        HashMap::new()
    } else {
        profiles(db, std::slice::from_ref(&row.owner_id)).await
    };
    let seen = visible_version(access, row.current_version, row.shared_version);
    let version = fetch_version(db, &row.id, seen)
        .await?
        .ok_or_else(|| ArtifactError::Api(crate::ApiError::Internal(format!(
            "artifact {} is missing version {seen}",
            row.id
        ))))?;
    let plans = plan_statuses(db, std::slice::from_ref(row)).await?;
    let mut out = summary_json(row, access, caller, &names, &plans);
    out["template_id"] = json!(row.template_id);
    out["capabilities"] = row.capabilities.clone();
    out["shared_version"] = json!(row.shared_version);
    out["created_at"] = json!(ts(row.created_at));
    out["version"] = version_json(&version, true);
    Ok(out)
}

/// Bodies are parsed after the caller is authenticated, so an unauthenticated
/// request gets 401 rather than a schema error.
pub(crate) fn parse_json<T: serde::de::DeserializeOwned>(body: &[u8]) -> Result<T> {
    serde_json::from_slice(body)
        .map_err(|error| ArtifactError::bad_request(format!("invalid JSON body: {error}")))
}

fn sha256_hex(body: &str) -> String {
    hex::encode(Sha256::digest(body.as_bytes()))
}

fn check_body(body: &str) -> Result<()> {
    if body.len() > MAX_BODY_BYTES {
        return Err(ArtifactError::coded(
            StatusCode::PAYLOAD_TOO_LARGE,
            "body_too_large",
            format!("An artifact body can be at most {} MiB", MAX_BODY_BYTES / (1024 * 1024)),
        ));
    }
    Ok(())
}

fn check_json_object(value: &Value, field: &str) -> Result<()> {
    if !value.is_object() {
        return Err(ArtifactError::unprocessable("invalid_field", format!("{field} must be an object")));
    }
    if value.to_string().len() > MAX_JSON_FIELD_BYTES {
        return Err(ArtifactError::unprocessable(
            "invalid_field",
            format!("{field} is larger than {} KiB", MAX_JSON_FIELD_BYTES / 1024),
        ));
    }
    Ok(())
}

fn check_title(title: &str) -> Result<String> {
    let title = title.trim();
    if title.is_empty() || title.chars().count() > MAX_TITLE_CHARS {
        return Err(ArtifactError::unprocessable(
            "invalid_title",
            format!("title is required (at most {MAX_TITLE_CHARS} characters)"),
        ));
    }
    Ok(title.to_string())
}

fn check_icon(icon: &str) -> Result<String> {
    let icon = icon.trim();
    if icon.is_empty() || icon.chars().count() > MAX_ICON_CHARS {
        return Err(ArtifactError::unprocessable(
            "invalid_icon",
            format!("icon is one short word (at most {MAX_ICON_CHARS} characters)"),
        ));
    }
    Ok(icon.to_string())
}

fn check_body_format(format: &str) -> Result<()> {
    if !kinds::is_valid_body_format(format) {
        return Err(ArtifactError::unprocessable("invalid_body_format", "body_format must be a MIME type"));
    }
    Ok(())
}

/// Enforced on both create and append, including callers that skip model tools.
fn check_answer_body(kind: &str, format: &str, body: &str) -> Result<()> {
    crate::answer_contract::validate_write(kind, format, body)
        .map_err(|reason| ArtifactError::unprocessable("invalid_answer_template", reason))
}

/// Capabilities shape + the org's connector kill switch.
/// For a dashboard or an ops sheet, set `capabilities.connectors` from the
/// tools its body calls (see `kinds::body_connectors`). Other kinds pass
/// through unchanged.
fn with_dashboard_connectors(mut capabilities: Value, kind: &str, body: &str) -> Value {
    let Some(declared) = kinds::body_connectors(kind, body) else {
        return capabilities;
    };
    if !capabilities.is_object() {
        capabilities = json!({});
    }
    let map = capabilities.as_object_mut().expect("object");
    match declared {
        Some(connectors) => {
            map.insert("connectors".to_string(), connectors);
        }
        None => {
            map.remove("connectors");
        }
    }
    capabilities
}

fn check_capabilities(capabilities: &Value, settings: Option<&OrgSettings>) -> Result<()> {
    validate_capabilities(capabilities)?;
    let wants_connectors = capabilities
        .get("connectors")
        .and_then(Value::as_array)
        .is_some_and(|list| !list.is_empty());
    if wants_connectors && settings.is_some_and(|s| !s.connectors) {
        return Err(ArtifactError::unprocessable(
            "connectors_disabled",
            "Your organization has turned off connectors in artifacts.",
        ));
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// GET /api/v2/artifacts
// ---------------------------------------------------------------------------

#[derive(Debug, Deserialize)]
struct ListQuery {
    scope: Option<String>,
    kind: Option<String>,
    q: Option<String>,
    origin: Option<String>,
    cursor: Option<String>,
    limit: Option<i64>,
    archived: Option<bool>,
}

fn encode_cursor(updated_at: DateTime<Utc>, id: &str) -> String {
    URL_SAFE_NO_PAD.encode(format!("{}|{id}", ts(updated_at)))
}

fn decode_cursor(cursor: &str) -> Result<(DateTime<Utc>, String)> {
    let invalid = || ArtifactError::bad_request("invalid cursor");
    let raw = URL_SAFE_NO_PAD.decode(cursor).map_err(|_| invalid())?;
    let raw = String::from_utf8(raw).map_err(|_| invalid())?;
    let (at, id) = raw.split_once('|').ok_or_else(invalid)?;
    let at = DateTime::parse_from_rfc3339(at).map_err(|_| invalid())?.with_timezone(&Utc);
    Ok((at, id.to_string()))
}

fn like_pattern(q: &str) -> String {
    let escaped = q.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_");
    format!("%{escaped}%")
}

/// The rows `$1` (caller id) may see under `$2` (scope: mine, shared or
/// all), with `$3` the caller's org and `$4` their email. Shared by the list
/// and the counts so the two can never disagree.
fn visible_to_caller() -> &'static str {
    "(
             (a.owner_id = $1 AND $2 <> 'shared')
             OR ($2 <> 'mine' AND a.owner_id <> $1 AND (
                 (a.visibility = 'org' AND a.org_id IS NOT NULL AND a.org_id = $3)
                 OR EXISTS (
                     SELECT 1 FROM artifact_shares s
                     WHERE s.artifact_id = a.id
                       AND (s.accepted_at IS NOT NULL OR s.expires_at IS NULL OR s.expires_at > now())
                       AND ((s.principal_type = 'user' AND s.principal_id = $1)
                         OR (s.principal_type = 'email' AND s.principal_id = $4)
                         OR (s.principal_type = 'group' AND s.principal_id = $3))
                 )
             ))
         )"
}

#[derive(Debug, Deserialize)]
struct CountsQuery {
    scope: Option<String>,
}

/// GET /api/v1/artifacts/counts: how many artifacts of each kind the caller
/// sees in their (unarchived) list. Plans are in `byKind` but not `total`,
/// matching the default list, which leaves plans out.
async fn count_artifacts(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    Query(query): Query<CountsQuery>,
) -> Result<Json<Value>> {
    let caller = caller(&state, &headers).await?;
    let scope = query.scope.as_deref().unwrap_or("all");
    if !["mine", "shared", "all"].contains(&scope) {
        return Err(ArtifactError::bad_request("scope must be mine, shared or all"));
    }
    let visible = visible_to_caller();
    let sql = format!(
        "SELECT a.kind, count(*) FROM artifacts a
         WHERE {visible}
         AND NOT EXISTS (SELECT 1 FROM artifact_library_archives la
                         WHERE la.artifact_id = a.id AND la.user_id = $1)
         GROUP BY a.kind"
    );
    let rows: Vec<(String, i64)> = sqlx::query_as(&sql)
        .bind(&caller.id)
        .bind(scope)
        .bind(caller.org_id.as_deref())
        .bind(caller.email.as_deref())
        .fetch_all(&state.db)
        .await?;
    let total: i64 = rows.iter().filter(|(kind, _)| kind != "plan").map(|(_, n)| n).sum();
    let by_kind: Map<String, Value> = rows.into_iter().map(|(kind, n)| (kind, json!(n))).collect();
    Ok(Json(json!({ "total": total, "byKind": by_kind })))
}

async fn list_artifacts(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    Query(query): Query<ListQuery>,
) -> Result<Json<Value>> {
    let caller = caller(&state, &headers).await?;
    let scope = query.scope.as_deref().unwrap_or("all");
    if !["mine", "shared", "all"].contains(&scope) {
        return Err(ArtifactError::bad_request("scope must be mine, shared or all"));
    }
    let limit = query.limit.unwrap_or(DEFAULT_LIST_LIMIT).clamp(1, MAX_LIST_LIMIT);
    let cursor = query.cursor.as_deref().filter(|c| !c.is_empty()).map(decode_cursor).transpose()?;
    let q = query.q.as_deref().map(str::trim).filter(|q| !q.is_empty()).map(like_pattern);
    let kind = query.kind.as_deref().filter(|k| !k.is_empty());
    let origin = query.origin.as_deref().filter(|o| !o.is_empty());

    // Non-owned rows count when shared with the caller (user / email / org
    // group, live invites only) or visible to their org. `link` artifacts
    // are never listed for non-owners.
    let visible = visible_to_caller();
    let sql = format!(
        "SELECT {ARTIFACT_COLUMNS} FROM artifacts a
         WHERE {visible}
         -- D11: plans are listed only when asked for (kind=plan), so they
         -- never flood the default list on any client version.
         AND (($5::text IS NULL AND a.kind <> 'plan') OR a.kind = $5)
         AND ($6::text IS NULL OR a.title ILIKE $6 ESCAPE '\\')
         AND ($7::text IS NULL OR a.origin->>'surface' = $7)
         AND ($8::timestamptz IS NULL OR (a.updated_at, a.id) < ($8, $9))
         AND EXISTS (SELECT 1 FROM artifact_library_archives la
                     WHERE la.artifact_id = a.id AND la.user_id = $1) = $11
         ORDER BY a.updated_at DESC, a.id DESC
         LIMIT $10"
    );
    let mut rows = sqlx::query_as::<_, ArtifactRow>(&sql)
        .bind(&caller.id)
        .bind(scope)
        .bind(caller.org_id.as_deref())
        .bind(caller.email.as_deref())
        .bind(kind)
        .bind(q)
        .bind(origin)
        .bind(cursor.as_ref().map(|(at, _)| *at))
        .bind(cursor.as_ref().map(|(_, id)| id.as_str()).unwrap_or(""))
        .bind(limit + 1)
        .bind(query.archived.unwrap_or(false))
        .fetch_all(&state.db)
        .await?;
    let next_cursor = if rows.len() as i64 > limit {
        rows.truncate(limit as usize);
        rows.last().map(|r| encode_cursor(r.updated_at, &r.id))
    } else {
        None
    };

    let ids: Vec<String> = rows.iter().map(|r| r.id.clone()).collect();
    let mut grants: HashMap<String, Vec<ShareGrant>> = HashMap::new();
    for share in fetch_shares(&state.db, &ids).await? {
        grants.entry(share.artifact_id.clone()).or_default().push(share.grant());
    }
    let mut owner_ids: Vec<String> =
        rows.iter().filter(|r| r.owner_id != caller.id).map(|r| r.owner_id.clone()).collect();
    owner_ids.sort();
    owner_ids.dedup();
    let names = profiles(&state.db, &owner_ids).await;
    let plans = plan_statuses(&state.db, &rows).await?;
    let now = Utc::now();
    let items: Vec<Value> = rows
        .iter()
        .filter_map(|row| {
            let row_grants = grants.get(&row.id).map(Vec::as_slice).unwrap_or(&[]);
            compute_access(&row.facts(), &caller, row_grants, now)
                .map(|access| summary_json(row, access, &caller, &names, &plans))
        })
        .collect();
    Ok(Json(json!({ "items": items, "next_cursor": next_cursor, "archive_supported": true })))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LibraryArchiveRequest {
    archived: bool,
}

async fn set_library_archive(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
    body: Bytes,
) -> Result<StatusCode> {
    let caller = caller(&state, &headers).await?;
    let request: LibraryArchiveRequest = parse_json(&body)?;
    // Any authorized viewer may organize their own library. This never
    // archives another user's copy or grants access to a removed share.
    load_with_access(&state.db, &id, &caller).await?;
    if request.archived {
        sqlx::query("INSERT INTO artifact_library_archives (user_id, artifact_id) VALUES ($1, $2) ON CONFLICT DO NOTHING")
            .bind(&caller.id).bind(&id).execute(&state.db).await?;
    } else {
        sqlx::query("DELETE FROM artifact_library_archives WHERE user_id = $1 AND artifact_id = $2")
            .bind(&caller.id).bind(&id).execute(&state.db).await?;
    }
    Ok(StatusCode::NO_CONTENT)
}

// ---------------------------------------------------------------------------
// POST /api/v2/artifacts
// ---------------------------------------------------------------------------

#[derive(Debug, Deserialize)]
struct CreateRequest {
    id: Option<String>,
    kind: String,
    title: String,
    icon: Option<String>,
    template_id: Option<String>,
    origin: Option<Value>,
    capabilities: Option<Value>,
    body: String,
    body_format: Option<String>,
    meta: Option<Value>,
    runtime_version: Option<i32>,
}

async fn create_artifact(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Response> {
    let caller = caller(&state, &headers).await?;
    let request: CreateRequest = parse_json(&body)?;

    let id = match request.id.as_deref() {
        Some(id) if !ids::is_valid_client_id(id) => {
            return Err(ArtifactError::unprocessable(
                "invalid_id",
                "id must start with 'art_' followed by letters, digits, '_' or '-' (at most 128 chars)",
            ))
        }
        Some(id) => id.to_string(),
        None => ids::new_artifact_id(),
    };

    // Idempotent create: an id the caller already owns returns that artifact
    // unchanged (200), before any other validation can fail a retry.
    if request.id.is_some() {
        if let Some(existing) = fetch_row(&state.db, &id).await? {
            if existing.owner_id != caller.id {
                return Err(ArtifactError::coded(StatusCode::CONFLICT, "id_conflict", "That id is already in use"));
            }
            let body = artifact_json(&state.db, &existing, Access::Owner, &caller).await?;
            return Ok((StatusCode::OK, Json(body)).into_response());
        }
    }

    let kind = request.kind.trim().to_string();
    if !kinds::is_valid_kind_name(&kind) {
        return Err(ArtifactError::unprocessable("invalid_kind", "kind must be a lower-case name"));
    }
    let title = check_title(&request.title)?;
    let icon = request.icon.as_deref().map(check_icon).transpose()?;
    let template_id = request.template_id.as_deref().map(str::trim).filter(|t| !t.is_empty()).map(str::to_string);
    if template_id.as_ref().is_some_and(|t| t.len() > 128) {
        return Err(ArtifactError::unprocessable("invalid_field", "template_id is at most 128 chars"));
    }
    let origin = request.origin.unwrap_or_else(|| json!({}));
    check_json_object(&origin, "origin")?;
    let meta = request.meta.unwrap_or_else(|| json!({}));
    check_json_object(&meta, "meta")?;
    // A page declares what it needs up front; when the creator (often the
    // model) only wrote it into `meta.capabilities`, that becomes the record's
    // declaration so the link rule and the runtime see it from the start.
    let capabilities = request
        .capabilities
        .or_else(|| meta.get("capabilities").filter(|c| c.as_object().is_some_and(|m| !m.is_empty())).cloned())
        .unwrap_or_else(|| json!({}));
    let body_format = request
        .body_format
        .as_deref()
        .map(str::trim)
        .filter(|f| !f.is_empty())
        .unwrap_or_else(|| kinds::default_body_format(&kind))
        .to_string();
    check_body_format(&body_format)?;
    check_body(&request.body)?;
    check_answer_body(&kind, &body_format, &request.body)?;
    let runtime_version = request.runtime_version.unwrap_or(2);
    match runtime_version {
        2 => {}
        1 => {
            let has_source = origin
                .get("legacy_source")
                .and_then(Value::as_str)
                .is_some_and(|s| !s.trim().is_empty());
            if !has_source {
                return Err(ArtifactError::unprocessable(
                    "legacy_source_required",
                    "runtime_version 1 (legacy) needs origin.legacy_source",
                ));
            }
        }
        _ => {
            return Err(ArtifactError::unprocessable("invalid_runtime_version", "runtime_version must be 1 or 2"))
        }
    }

    let settings = settings_for(&state.db, caller.org_id.as_deref()).await?;
    if settings.as_ref().is_some_and(|s| !s.enabled) {
        return Err(ArtifactError::coded(
            StatusCode::FORBIDDEN,
            "artifacts_disabled",
            "Your organization has turned off artifacts.",
        ));
    }
    check_capabilities(&capabilities, settings.as_ref())?;
    let capabilities = with_dashboard_connectors(capabilities, &kind, &request.body);

    let mut tx = state.db.begin().await?;
    let inserted = sqlx::query(
        "INSERT INTO artifacts (id, owner_id, org_id, kind, runtime_version, title, icon, \
             template_id, origin, capabilities, current_version) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, 1) \
         ON CONFLICT (id) DO NOTHING",
    )
    .bind(&id)
    .bind(&caller.id)
    .bind(caller.org_id.as_deref())
    .bind(&kind)
    .bind(runtime_version)
    .bind(&title)
    .bind(icon.as_deref())
    .bind(template_id.as_deref())
    .bind(&origin)
    .bind(&capabilities)
    .execute(&mut *tx)
    .await?
    .rows_affected();
    if inserted == 0 {
        // Lost a race with a concurrent create of the same id.
        tx.rollback().await?;
        let existing = fetch_row(&state.db, &id).await?.ok_or_else(ArtifactError::not_found)?;
        if existing.owner_id != caller.id {
            return Err(ArtifactError::coded(StatusCode::CONFLICT, "id_conflict", "That id is already in use"));
        }
        let body = artifact_json(&state.db, &existing, Access::Owner, &caller).await?;
        return Ok((StatusCode::OK, Json(body)).into_response());
    }
    sqlx::query(
        "INSERT INTO artifact_versions (artifact_id, version, body, body_format, meta, size_bytes, sha256, author_id) \
         VALUES ($1, 1, $2, $3, $4, $5, $6, $7)",
    )
    .bind(&id)
    .bind(&request.body)
    .bind(&body_format)
    .bind(&meta)
    .bind(request.body.len() as i32)
    .bind(sha256_hex(&request.body))
    .bind(&caller.id)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;

    let row = fetch_row(&state.db, &id).await?.ok_or_else(ArtifactError::not_found)?;
    let body = artifact_json(&state.db, &row, Access::Owner, &caller).await?;
    Ok((StatusCode::CREATED, Json(body)).into_response())
}

// ---------------------------------------------------------------------------
// GET / PATCH / DELETE /api/v2/artifacts/:id
// ---------------------------------------------------------------------------

async fn get_artifact(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Json<Value>> {
    let caller = caller(&state, &headers).await?;
    let (row, access) = load_with_access(&state.db, &id, &caller).await?;
    Ok(Json(artifact_json(&state.db, &row, access, &caller).await?))
}

async fn patch_artifact(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
    body: Bytes,
) -> Result<Json<Value>> {
    let caller = caller(&state, &headers).await?;
    let patch: Value = parse_json(&body)?;
    let Some(patch) = patch.as_object() else {
        return Err(ArtifactError::bad_request("body must be a JSON object"));
    };
    let (row, access) = load_with_access(&state.db, &id, &caller).await?;

    let touches_content = patch.contains_key("title") || patch.contains_key("icon");
    let touches_owner = patch.contains_key("shared_version")
        || patch.contains_key("capabilities")
        || patch.contains_key("plan_status");
    if !touches_content && !touches_owner {
        return Err(ArtifactError::bad_request(
            "nothing to change: send title, icon, shared_version, capabilities or plan_status",
        ));
    }
    if touches_content {
        require(access, Access::Edit, "Renaming or changing the icon")?;
    }
    if touches_owner {
        require(access, Access::Owner, "Changing the shared version, capabilities or plan status")?;
    }

    let mut title = row.title.clone();
    let mut icon = row.icon.clone();
    let mut shared_version = row.shared_version;
    let mut capabilities = row.capabilities.clone();

    if let Some(value) = patch.get("title") {
        let Some(text) = value.as_str() else {
            return Err(ArtifactError::unprocessable("invalid_title", "title must be a string"));
        };
        title = check_title(text)?;
    }
    if let Some(value) = patch.get("icon") {
        icon = match value {
            Value::Null => None,
            Value::String(text) => Some(check_icon(text)?),
            _ => return Err(ArtifactError::unprocessable("invalid_icon", "icon must be a string or null")),
        };
    }
    if let Some(value) = patch.get("shared_version") {
        shared_version = match value {
            Value::Null => None,
            other => {
                let Some(v) = other.as_i64() else {
                    return Err(ArtifactError::unprocessable(
                        "invalid_shared_version",
                        "shared_version must be a version number or null",
                    ));
                };
                if v < 1 || v > row.current_version as i64 {
                    return Err(ArtifactError::unprocessable(
                        "invalid_shared_version",
                        format!("shared_version must be between 1 and {}", row.current_version),
                    ));
                }
                Some(v as i32)
            }
        };
    }
    if let Some(value) = patch.get("capabilities") {
        let settings = settings_for(&state.db, row.org_id.as_deref()).await?;
        check_capabilities(value, settings.as_ref())?;
        if row.visibility == "link" && uses_ai_or_connectors(value) {
            return Err(ArtifactError::unprocessable(
                "link_not_allowed",
                "Artifacts that use AI or connectors can't be shared with anyone who has the link. Change who can open it first.",
            ));
        }
        capabilities = value.clone();
    }
    // D12: plan status changes without a new version. Gizzi sets it.
    let mut plan_status = None;
    if let Some(value) = patch.get("plan_status") {
        if row.kind != kinds::PLAN {
            return Err(ArtifactError::unprocessable("not_a_plan", "plan_status is only for plan artifacts"));
        }
        let Some(status) = value.as_str().filter(|s| PLAN_STATUSES.contains(s)) else {
            return Err(ArtifactError::unprocessable(
                "invalid_plan_status",
                "plan_status must be open, approved or done",
            ));
        };
        plan_status = Some(status.to_string());
    }

    let mut tx = state.db.begin().await?;
    if let Some(status) = &plan_status {
        sqlx::query("UPDATE artifacts SET plan_status = $2 WHERE id = $1")
            .bind(&row.id)
            .bind(status)
            .execute(&mut *tx)
            .await?;
    }
    let updated = sqlx::query_as::<_, ArtifactRow>(&format!(
        "UPDATE artifacts SET title = $2, icon = $3, shared_version = $4, capabilities = $5, \
             updated_at = now() \
         WHERE id = $1 RETURNING {ARTIFACT_COLUMNS}"
    ))
    .bind(&row.id)
    .bind(&title)
    .bind(icon.as_deref())
    .bind(shared_version)
    .bind(&capabilities)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(ArtifactError::not_found)?;
    tx.commit().await?;
    Ok(Json(artifact_json(&state.db, &updated, access, &caller).await?))
}

async fn delete_artifact(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<StatusCode> {
    let caller = caller(&state, &headers).await?;
    let (row, access) = load_with_access(&state.db, &id, &caller).await?;
    require(access, Access::Owner, "Deleting an artifact")?;
    // Permanent: versions, shares, storage, consents and comments cascade.
    sqlx::query("DELETE FROM artifacts WHERE id = $1")
        .bind(&row.id)
        .execute(&state.db)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

// ---------------------------------------------------------------------------
// Versions
// ---------------------------------------------------------------------------

async fn list_versions(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Json<Value>> {
    let caller = caller(&state, &headers).await?;
    let (row, access) = load_with_access(&state.db, &id, &caller).await?;
    let only = (!access.sees_all_versions())
        .then(|| visible_version(access, row.current_version, row.shared_version));
    let versions = sqlx::query_as::<_, (i32, String, DateTime<Utc>, i32, Value)>(
        "SELECT version, author_id, created_at, size_bytes, meta FROM artifact_versions \
         WHERE artifact_id = $1 AND ($2::int IS NULL OR version = $2) ORDER BY version DESC",
    )
    .bind(&row.id)
    .bind(only)
    .fetch_all(&state.db)
    .await?;
    let items: Vec<Value> = versions
        .into_iter()
        .map(|(version, author_id, created_at, size_bytes, meta)| {
            json!({
                "version": version,
                "author_id": author_id,
                "created_at": ts(created_at),
                "size_bytes": size_bytes,
                "meta": meta,
            })
        })
        .collect();
    Ok(Json(json!({ "items": items })))
}

async fn get_version(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    Path((id, version)): Path<(String, i32)>,
) -> Result<Json<Value>> {
    let caller = caller(&state, &headers).await?;
    let (row, access) = load_with_access(&state.db, &id, &caller).await?;
    if !access.sees_all_versions()
        && version != visible_version(access, row.current_version, row.shared_version)
    {
        return Err(ArtifactError::Api(crate::ApiError::NotFound("Version not found".to_string())));
    }
    let found = fetch_version(&state.db, &row.id, version)
        .await?
        .ok_or_else(|| ArtifactError::Api(crate::ApiError::NotFound("Version not found".to_string())))?;
    let mut out = version_json(&found, true);
    out["artifact_id"] = json!(row.id);
    Ok(Json(out))
}

#[derive(Debug, Deserialize)]
struct AppendRequest {
    base_version: i32,
    body: String,
    body_format: Option<String>,
    meta: Option<Value>,
    author: Option<String>,
}

async fn append_version(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
    body: Bytes,
) -> Result<Response> {
    let caller = caller(&state, &headers).await?;
    let request: AppendRequest = parse_json(&body)?;
    let (row, access) = load_with_access(&state.db, &id, &caller).await?;
    require(access, Access::Edit, "Saving a new version")?;
    check_body(&request.body)?;
    let meta = request.meta.unwrap_or_else(|| json!({}));
    check_json_object(&meta, "meta")?;
    let author_id = match request.author.as_deref().unwrap_or("user") {
        "user" => caller.id.clone(),
        "assistant" => "assistant".to_string(),
        _ => return Err(ArtifactError::unprocessable("invalid_author", "author must be 'user' or 'assistant'")),
    };
    let author_kind = caller.author_kind(access, author_id == "assistant");
    if let Some(format) = request.body_format.as_deref() {
        check_body_format(format)?;
    }

    let mut tx = state.db.begin().await?;
    let current: i32 = sqlx::query_scalar("SELECT current_version FROM artifacts WHERE id = $1 FOR UPDATE")
        .bind(&row.id)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(ArtifactError::not_found)?;
    if request.base_version != current {
        tx.rollback().await?;
        return Err(ArtifactError::coded(
            StatusCode::CONFLICT,
            "stale_version",
            format!(
                "Version {} is not the latest (latest is {current}); merge onto it and retry",
                request.base_version
            ),
        )
        .with("current_version", json!(current)));
    }
    let body_format = match request.body_format {
        Some(format) => format,
        None => sqlx::query_scalar(
            "SELECT body_format FROM artifact_versions WHERE artifact_id = $1 AND version = $2",
        )
        .bind(&row.id)
        .bind(current)
        .fetch_optional(&mut *tx)
        .await?
        .unwrap_or_else(|| kinds::default_body_format(&row.kind).to_string()),
    };
    let next = current + 1;
    check_answer_body(&row.kind, &body_format, &request.body)?;
    sqlx::query(
        "INSERT INTO artifact_versions (artifact_id, version, body, body_format, meta, size_bytes, sha256, author_id, author_kind) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)",
    )
    .bind(&row.id)
    .bind(next)
    .bind(&request.body)
    .bind(&body_format)
    .bind(&meta)
    .bind(request.body.len() as i32)
    .bind(sha256_hex(&request.body))
    .bind(&author_id)
    .bind(author_kind)
    .execute(&mut *tx)
    .await?;
    // A dashboard's connector declaration follows its body on every save.
    let capabilities = with_dashboard_connectors(row.capabilities.clone(), &row.kind, &request.body);
    let updated = sqlx::query_as::<_, ArtifactRow>(&format!(
        "UPDATE artifacts SET current_version = $2, capabilities = $3, updated_at = now() WHERE id = $1 \
         RETURNING {ARTIFACT_COLUMNS}"
    ))
    .bind(&row.id)
    .bind(next)
    .bind(&capabilities)
    .fetch_one(&mut *tx)
    .await?;
    // The trigger has already decided whether this save went live.
    let release = fetch_release(&mut *tx, &row.id).await?;
    tx.commit().await?;
    let mut body = artifact_json(&state.db, &updated, access, &caller).await?;
    body["app_release"] = release.map_or(Value::Null, |r| r.save_json(access));
    Ok((StatusCode::CREATED, Json(body)).into_response())
}

// ---------------------------------------------------------------------------
// Sharing
// ---------------------------------------------------------------------------

fn public_url(id: &str) -> String {
    let base = std::env::var("ARTIFACTS_PUBLIC_BASE_URL")
        .ok()
        .map(|b| b.trim().trim_end_matches('/').to_string())
        .filter(|b| !b.is_empty())
        .unwrap_or_else(|| DEFAULT_PUBLIC_BASE_URL.to_string());
    format!("{base}/{id}")
}

/// E7, as in `put_app`: a full app reaches the viewer's own connectors.
const FULL_APP_LINK_REASON: &str = "This app uses full access, so it can't be opened by link.";

async fn sharing_json(db: &PgPool, row: &ArtifactRow) -> Result<Value> {
    let shares = fetch_shares(db, std::slice::from_ref(&row.id)).await?;
    let user_ids: Vec<String> = shares
        .iter()
        .filter(|s| s.principal_type == "user")
        .map(|s| s.principal_id.clone())
        .collect();
    let names = profiles(db, &user_ids).await;
    let settings = settings_for(db, row.org_id.as_deref()).await?;
    let mut policy = policy(&row.subject(), settings.as_ref());
    let app = fetch_app(db, &row.id).await?;
    if app.app_slug.is_some() && app.app_permission_tier.as_deref() == Some("full") {
        policy.link_allowed = false;
        policy.reason = Some(FULL_APP_LINK_REASON.to_string());
    }
    let shares: Vec<Value> = shares
        .iter()
        .map(|s| {
            let display = match s.principal_type.as_str() {
                "user" => names.get(&s.principal_id).and_then(|(name, _)| name.clone()),
                "email" => Some(s.principal_id.clone()),
                _ => None,
            };
            json!({
                "principal_type": s.principal_type,
                "principal_id": s.principal_id,
                "level": s.level,
                "display": display,
                "expires_at": s.expires_at.map(ts),
                "accepted_at": s.accepted_at.map(ts),
            })
        })
        .collect();
    let mut out = json!({
        "visibility": row.visibility,
        "shares": shares,
        "policy": policy,
    });
    if row.visibility == "link" {
        out["link_url"] = json!(public_url(&row.id));
    }
    Ok(out)
}

async fn get_sharing(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Json<Value>> {
    let caller = caller(&state, &headers).await?;
    let (row, access) = load_with_access(&state.db, &id, &caller).await?;
    require(access, Access::Owner, "Sharing settings")?;
    Ok(Json(sharing_json(&state.db, &row).await?))
}

#[derive(Debug, Deserialize)]
struct SharingRequest {
    visibility: String,
    #[serde(default)]
    shares: Vec<ShareInput>,
}

async fn put_sharing(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
    body: Bytes,
) -> Result<Json<Value>> {
    let caller = caller(&state, &headers).await?;
    let request: SharingRequest = parse_json(&body)?;
    let (row, access) = load_with_access(&state.db, &id, &caller).await?;
    require(access, Access::Owner, "Changing who can open an artifact")?;
    let settings = settings_for(&state.db, row.org_id.as_deref()).await?;
    let visibility = request.visibility.trim();
    let shares = validate_sharing(&row.subject(), settings.as_ref(), visibility, &request.shares)?;

    let types: Vec<String> = shares.iter().map(|s| s.principal_type.clone()).collect();
    let principals: Vec<String> = shares.iter().map(|s| s.principal_id.clone()).collect();
    let mut tx = state.db.begin().await?;
    // Locked, so it can't become an app or change tier before this commits.
    let (is_app, tier, was) = sqlx::query_as::<_, (bool, Option<String>, String)>(
        "SELECT app_slug IS NOT NULL, app_permission_tier, visibility FROM artifacts WHERE id = $1 FOR UPDATE",
    )
    .bind(&row.id)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(ArtifactError::not_found)?;
    if is_app && !caller.is_person() {
        return Err(session_required());
    }
    let full = is_app && tier.as_deref() == Some("full");
    if full && visibility == "link" && was != "link" {
        return Err(ArtifactError::unprocessable("link_not_allowed", FULL_APP_LINK_REASON));
    }
    // An app opens and installs by its scope too, so it follows the audience.
    // A full app is only ever for its owner or their organization (`put_app`).
    let install_scope = match (is_app, full) {
        (false, _) => None,
        (true, false) => Some(visibility),
        (true, true) if visibility == "org" && row.org_id.is_some() => Some("org"),
        (true, true) => Some("private"),
    };
    sqlx::query("UPDATE artifacts SET visibility = $2, app_install_scope = COALESCE($3, app_install_scope) WHERE id = $1")
        .bind(&row.id)
        .bind(visibility)
        .bind(install_scope)
        .execute(&mut *tx)
        .await?;
    sqlx::query(
        "DELETE FROM artifact_shares s WHERE s.artifact_id = $1 AND NOT EXISTS (
             SELECT 1 FROM UNNEST($2::text[], $3::text[]) AS keep(principal_type, principal_id)
             WHERE keep.principal_type = s.principal_type AND keep.principal_id = s.principal_id)",
    )
    .bind(&row.id)
    .bind(&types)
    .bind(&principals)
    .execute(&mut *tx)
    .await?;
    for share in &shares {
        // New outside invites expire in 30 days unless accepted; an existing
        // row keeps its invite dates and only changes level.
        let expires = (share.principal_type == "email")
            .then(|| Utc::now() + chrono::Duration::days(sharing::OUTSIDE_INVITE_DAYS));
        sqlx::query(
            "INSERT INTO artifact_shares (artifact_id, principal_type, principal_id, level, invited_by, expires_at) \
             VALUES ($1, $2, $3, $4, $5, $6) \
             ON CONFLICT (artifact_id, principal_type, principal_id) DO UPDATE SET level = EXCLUDED.level",
        )
        .bind(&row.id)
        .bind(&share.principal_type)
        .bind(&share.principal_id)
        .bind(&share.level)
        .bind(&caller.id)
        .bind(expires)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    let row = fetch_row(&state.db, &row.id).await?.ok_or_else(ArtifactError::not_found)?;
    Ok(Json(sharing_json(&state.db, &row).await?))
}

// ---------------------------------------------------------------------------
// GET /api/v2/public/artifacts/:id (no auth)
// ---------------------------------------------------------------------------

async fn public_artifact(
    State(state): State<Arc<ApiState>>,
    Path(id): Path<String>,
) -> Result<Response> {
    if !ids::is_valid_client_id(&id) {
        return Err(ArtifactError::not_found());
    }
    let row = fetch_row(&state.db, &id).await?.ok_or_else(ArtifactError::not_found)?;
    if row.visibility != "link" {
        return Err(ArtifactError::not_found());
    }
    // Re-check the policy on every read: an org that turns external sharing
    // (or artifacts) off closes existing links immediately. This link can show
    // the newest version, so what that version declares counts, approved or not.
    let settings = settings_for(&state.db, row.org_id.as_deref()).await?;
    if settings.as_ref().is_some_and(|s| !s.enabled)
        || !policy(&row.subject(), settings.as_ref()).link_allowed
    {
        return Err(ArtifactError::not_found());
    }
    let seen = row.shared_version.unwrap_or(row.current_version);
    let version = fetch_version(&state.db, &row.id, seen).await?.ok_or_else(ArtifactError::not_found)?;
    let owner_name = profiles(&state.db, std::slice::from_ref(&row.owner_id))
        .await
        .remove(&row.owner_id)
        .and_then(|(name, _)| name);
    let body = json!({
        "id": row.id,
        "kind": row.kind,
        "title": row.title,
        "icon": row.icon,
        "body": version.body,
        "body_format": version.body_format,
        "meta": version.meta,
        "version": version.version,
        "updated_at": ts(row.updated_at),
        "runtime_version": row.runtime_version,
        "owner_name": owner_name,
    });
    let mut response = Json(body).into_response();
    let headers = response.headers_mut();
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("private, no-store"));
    headers.insert("x-robots-tag", HeaderValue::from_static("noindex"));
    Ok(response)
}

// ---------------------------------------------------------------------------
// Apps (Apps + MCP 2026, plan v3 lane 7; columns from migration 161)
//
// * `GET /api/v2/artifacts/:id/app` (view) -> `{ app: AppPackage | null }`
// * `PUT /api/v2/artifacts/:id/app` (owner) `{ name, icon?, tier: browser|app|full,
//   install_scope?: private|people|org|link, tools?: [..], skill_ref?: "skill://..",
//   (skill_ref: one of the owner's skills, 422 `skill_ref_not_found` otherwise;
//   installers get it as skill://app/<slug>/<name>/SKILL.md, mcp_edge_skills)
//   pinned_version?, export_mcp? }` -> `{ app: AppPackage }`. `export_mcp` lands in
//   `capability_snapshot.export_mcp` (omitted keeps the stored value). Makes the artifact an app (or
//   re-publishes it): `app_slug` is minted once and never changes;
//   `capability_snapshot` is the artifact's capabilities at this moment;
//   `pinned_version` defaults to the shared version (or the latest).
// * `GET /api/v2/public/apps/:slug` (auth optional) -> `{ slug, name, icon, tier,
//   pinned_version, capability_snapshot, install, install_reason?, made_by }`.
//   `slug` is the app's slug or (link apps only) one of its active hosted link
//   names. A `link` app is open signed out while its org's link policy allows
//   it; any other visibility needs a signed-in caller (app session or
//   workspace) with access per `load_with_access`. 404 when the slug is
//   unknown, the link is paused or deleted, the caller has no access, link
//   sharing was turned off, or its org turned artifacts off; 410 `killed`
//   once an admin killed a link to it. `no-store`, so a kill shows on the
//   next request.
//
// Lane 8 rules: `full` tier is for the owner's and the org's own use, so a
// full-tier app can't be installed by link (422 `full_tier_not_allowed`); the
// runtime caps everyone else at `app` (artifact_runtime::max_tier). Install
// rule (D14): the owner and the app's org install any tier; anyone else
// (a link recipient) installs `browser` tier only (`install_reason`
// `tier_too_high`), and an org-scoped app only inside the org (`org_only`).
// ---------------------------------------------------------------------------

const MAX_APP_NAME_CHARS: usize = 80;
const APP_SLUG_LEN: usize = 16;
const APP_TIERS: [&str; 3] = ["browser", "app", "full"];
/// Migration 212 checks the same list.
const APP_UPDATE_MODES: [&str; 3] = ["ask", "mine", "bots"];
const APP_INSTALL_SCOPES: [&str; 4] = ["private", "people", "org", "link"];

#[derive(Debug, Clone, FromRow)]
struct AppRow {
    app_name: Option<String>,
    app_icon: Option<String>,
    app_slug: Option<String>,
    app_pinned_version: Option<i32>,
    app_capability_snapshot: Option<Value>,
    app_permission_tier: Option<String>,
    app_install_scope: Option<String>,
    app_tools: Option<Value>,
    app_skill_ref: Option<String>,
}

const APP_COLUMNS: &str = "app_name, app_icon, app_slug, app_pinned_version, \
    app_capability_snapshot, app_permission_tier, app_install_scope, app_tools, app_skill_ref";

impl AppRow {
    /// `None` until the owner makes the artifact an app.
    fn json(&self) -> Option<Value> {
        let slug = self.app_slug.as_ref()?;
        Some(json!({
            "slug": slug,
            "name": self.app_name,
            "icon": self.app_icon,
            "tier": self.app_permission_tier,
            "install_scope": self.app_install_scope,
            "pinned_version": self.app_pinned_version,
            "capability_snapshot": self.app_capability_snapshot,
            "tools": self.app_tools.clone().unwrap_or_else(|| json!([])),
            "skill_ref": self.app_skill_ref,
        }))
    }
}

async fn fetch_app(db: &PgPool, id: &str) -> Result<AppRow> {
    sqlx::query_as::<_, AppRow>(&format!("SELECT {APP_COLUMNS} FROM artifacts WHERE id = $1"))
        .bind(id)
        .fetch_optional(db)
        .await?
        .ok_or_else(ArtifactError::not_found)
}

/// Where an app's release stands (migration 212).
#[derive(Debug, FromRow)]
struct ReleaseRow {
    app_update_mode: String,
    current_version: i32,
    live_version: Option<i32>,
    last_version: Option<i32>,
    last_previous: Option<i32>,
    last_cause: Option<String>,
    last_at: Option<DateTime<Utc>>,
    can_undo: bool,
    capabilities: Value,
    approved: Value,
    same_permissions: bool,
}

/// Short plain names for what `wanted` has and `have` doesn't. `part` words a
/// connector both sides have with different tools.
fn permission_names(wanted: &Value, have: &Value, part: &str) -> Vec<String> {
    let have = artifact_runtime::capability_set(have);
    let mut names: Vec<String> = Vec::new();
    for capability in artifact_runtime::capability_set(wanted) {
        if have.contains(&capability) {
            continue;
        }
        let name = match capability.strip_prefix("connector:").and_then(|c| c.split_once('/')) {
            Some((connector, _)) => {
                let prefix = format!("connector:{connector}/");
                if have.contains(&format!("{prefix}*")) {
                    continue;
                }
                let title = connector
                    .split(['_', '-', ' '])
                    .filter(|word| !word.is_empty())
                    .map(|word| {
                        let mut letters = word.chars();
                        letters.next().map(|c| c.to_uppercase().collect::<String>() + letters.as_str()).unwrap_or_default()
                    })
                    .collect::<Vec<_>>()
                    .join(" ");
                if have.iter().any(|h| h.starts_with(&prefix)) {
                    format!("Use {part} {title} actions")
                } else {
                    format!("Use {title}")
                }
            }
            None if capability == "ai" => "Use AI".to_string(),
            None if capability == "storage" => "Save data".to_string(),
            None => format!("Use {capability}"),
        };
        if !names.contains(&name) {
            names.push(name);
        }
    }
    names
}

/// `None` when the artifact is not an app. `can_undo` is true only when the
/// undo PATCH would pass its own checks: the last event moved the app forward,
/// and the version before it has the same format.
async fn fetch_release<'e>(db: impl sqlx::PgExecutor<'e>, id: &str) -> Result<Option<ReleaseRow>> {
    Ok(sqlx::query_as::<_, ReleaseRow>(
        "SELECT a.app_update_mode, a.current_version, a.app_pinned_version AS live_version, \
             h.version AS last_version, h.prev_version AS last_previous, h.cause AS last_cause, \
             h.published_at AS last_at, a.capabilities, \
             COALESCE(a.app_capability_snapshot, '{}'::jsonb) - 'export_mcp' AS approved, \
             COALESCE((a.app_capability_snapshot - 'export_mcp') = a.capabilities, false) AS same_permissions, \
             COALESCE(h.version = a.app_pinned_version AND h.prev_version < h.version \
                 AND EXISTS (SELECT 1 FROM artifact_versions v JOIN artifact_versions prev USING (artifact_id) \
                     WHERE v.artifact_id = a.id AND v.version = h.version AND prev.version = h.prev_version \
                       AND v.body_format = prev.body_format AND length(trim(prev.body)) > 0), false) AS can_undo \
         FROM artifacts a LEFT JOIN LATERAL ( \
             SELECT version, prev_version, cause, published_at FROM hosted_app_history \
             WHERE artifact_id = a.id AND prev_version <> version ORDER BY event_id DESC LIMIT 1) h ON true \
         WHERE a.id = $1 AND a.app_slug IS NOT NULL",
    )
    .bind(id)
    .fetch_optional(db)
    .await?)
}

impl ReleaseRow {
    fn pending(&self) -> Option<i32> {
        (self.live_version != Some(self.current_version)).then_some(self.current_version)
    }

    /// What the waiting version asks for beyond (or short of) what the owner
    /// approved; null when nothing waits or nothing differs. Owner only.
    fn pending_permissions(&self, access: Access) -> Value {
        if access != Access::Owner || self.pending().is_none() || self.same_permissions {
            return Value::Null;
        }
        json!({
            "added": permission_names(&self.capabilities, &self.approved, "more"),
            "removed": permission_names(&self.approved, &self.capabilities, "some"),
            "capabilities": self.capabilities,
        })
    }

    /// Adds the update fields to the app record. People who only see the
    /// shared version are not told about drafts or the release history.
    fn add_to(&self, app: &mut Value, access: Access) {
        let editor = access.sees_all_versions();
        app["pinned_version"] = json!(self.live_version);
        app["auto_publish"] = json!(self.app_update_mode != "ask");
        app["update_mode"] = json!(self.app_update_mode);
        app["current_version"] = json!(if editor { Some(self.current_version) } else { self.live_version });
        app["pending_version"] = json!(self.pending().filter(|_| editor));
        app["pending_permissions"] = self.pending_permissions(access);
        app["last_update"] = match (self.last_version, self.last_previous, self.last_at) {
            (Some(version), Some(previous), Some(at)) if editor => {
                let cause = self.last_cause.as_deref().unwrap_or("owner");
                json!({
                    "version": version,
                    "previous_version": previous,
                    "by": if cause == "auto_bot" { "bot" } else { "owner" },
                    "automatic": cause != "owner",
                    "at": ts(at),
                })
            }
            _ => Value::Null,
        };
        app["can_undo"] = json!(self.can_undo && access == Access::Owner);
    }

    /// `app_release` in the response to a save.
    fn save_json(&self, access: Access) -> Value {
        json!({
            "live_version": self.live_version,
            "pending_version": self.pending(),
            "pending_permissions": self.pending_permissions(access),
            "published": self.live_version == Some(self.current_version),
            "update_mode": self.app_update_mode,
            "can_undo": self.can_undo && access == Access::Owner,
            "previous_version": self.last_previous,
        })
    }
}

async fn get_app(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Json<Value>> {
    let caller = caller(&state, &headers).await?;
    let (row, access) = load_with_access(&state.db, &id, &caller).await?;
    let mut app = fetch_app(&state.db, &row.id).await?.json();
    if let Some(record) = app.as_mut() {
        if let Some(release) = fetch_release(&state.db, &row.id).await? {
            release.add_to(record, access);
        }
    }
    Ok(Json(json!({ "app": app })))
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct AppRequest {
    name: String,
    icon: Option<String>,
    tier: String,
    install_scope: Option<String>,
    tools: Option<Value>,
    skill_ref: Option<String>,
    pinned_version: Option<i64>,
    /// Whether the app is offered over MCP (`app_capability_snapshot.export_mcp`).
    /// Omitted keeps the stored value.
    export_mcp: Option<bool>,
}

fn check_app_name(name: &str) -> Result<String> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > MAX_APP_NAME_CHARS || name.chars().any(char::is_control) {
        return Err(ArtifactError::unprocessable(
            "invalid_app_name",
            format!("An app needs a name of 1 to {MAX_APP_NAME_CHARS} characters"),
        ));
    }
    Ok(name.to_string())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PublishVersion {
    expected_version: i32,
    version: Option<i32>,
    /// `ask`, `mine` or `bots`. Wins over `auto_publish`.
    update_mode: Option<String>,
    /// From before the modes: true is `mine` (or the mode that already
    /// publishes), false is `ask`.
    auto_publish: Option<bool>,
    /// The `pending_permissions.capabilities` the owner reviewed, sent back.
    approve_capabilities: Option<Value>,
}

// Move only the release pointer and the update mode. Publishing must not widen
// sharing, reconfigure tools, or mint a new installation/slug.
async fn publish_version(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
    body: Bytes,
) -> Result<Json<Value>> {
    let caller = caller(&state, &headers).await?;
    let req: PublishVersion = parse_json(&body)?;
    if req.version.is_none() && req.update_mode.is_none() && req.auto_publish.is_none() {
        return Err(ArtifactError::bad_request("nothing to change: send version or update_mode"));
    }
    if req.update_mode.as_deref().is_some_and(|m| !APP_UPDATE_MODES.contains(&m)) {
        return Err(ArtifactError::unprocessable("invalid_update_mode", "update_mode is ask, mine or bots"));
    }
    let (row, access) = load_with_access(&state.db, &id, &caller).await?;
    require(access, Access::Owner, "Publishing a version")?;
    let conflict = || {
        ArtifactError::coded(
            StatusCode::CONFLICT,
            "release_conflict",
            "Check the published version, content and permissions before updating.",
        )
    };

    let permissions_changed = || {
        ArtifactError::coded(
            StatusCode::CONFLICT,
            "permissions_changed",
            "This version asks for new permissions. Review them first.",
        )
    };
    let target = req.version.unwrap_or(req.expected_version);
    let moves = target != req.expected_version;
    let forward = target > req.expected_version;
    let approving = req.approve_capabilities.is_some();
    if approving && !caller.is_person() {
        return Err(session_required());
    }
    if approving && !forward {
        return Err(ArtifactError::bad_request("approve_capabilities goes with the newer version it is for"));
    }
    let settings = if approving { settings_for(&state.db, row.org_id.as_deref()).await? } else { None };

    // The row stays locked from these checks to the update.
    let mut tx = state.db.begin().await?;
    // The approval is compared as jsonb (5 equals 5.0) and is only a check: what
    // gets stored below is the artifact's own value.
    let (mode, current, live, visibility, capabilities, same_permissions, reviewed) =
        sqlx::query_as::<_, (String, i32, Option<i32>, String, Value, bool, bool)>(
            "SELECT app_update_mode, current_version, app_pinned_version, visibility, capabilities, \
                 COALESCE((app_capability_snapshot - 'export_mcp') = capabilities, false), \
                 COALESCE(capabilities = $3::jsonb, false) \
             FROM artifacts WHERE id = $1 AND owner_id = $2 AND app_slug IS NOT NULL FOR UPDATE",
        )
        .bind(&row.id)
        .bind(&caller.id)
        .bind(req.approve_capabilities.as_ref())
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(conflict)?;
    let new_mode = match (req.update_mode.as_deref(), req.auto_publish) {
        (Some(chosen), _) => chosen,
        (None, Some(false)) => "ask",
        (None, Some(true)) if mode == "ask" => "mine",
        (None, _) => mode.as_str(),
    };
    if !caller.is_person() && (new_mode != mode || (moves && mode != "bots")) {
        return Err(session_required());
    }
    if !caller.is_person() && forward {
        // After an undo, only a person moves the app forward again.
        let undone: Option<bool> = sqlx::query_scalar(
            "SELECT version < prev_version FROM hosted_app_history \
             WHERE artifact_id = $1 AND prev_version <> version ORDER BY event_id DESC LIMIT 1",
        )
        .bind(&row.id)
        .fetch_optional(&mut *tx)
        .await?;
        if undone == Some(true) {
            return Err(session_required());
        }
    }
    if live != Some(req.expected_version) {
        return Err(conflict());
    }
    // Changing only the mode publishes nothing, so it needs no release checks.
    // A body without update_mode keeps every check it always had.
    if moves || req.update_mode.is_none() {
        // (same format as the live version, not blank)
        let content = sqlx::query_as::<_, (bool, bool)>(
            "SELECT v.body_format = live.body_format, length(trim(v.body)) > 0 \
             FROM artifact_versions v JOIN artifact_versions live USING (artifact_id) \
             WHERE v.artifact_id = $1 AND v.version = $2 AND live.version = $3",
        )
        .bind(&row.id)
        .bind(target)
        .bind(req.expected_version)
        .fetch_optional(&mut *tx)
        .await?;
        let same_format = content.is_some_and(|(same, _)| same);
        if !caller.is_person() && moves && (!same_permissions || (content.is_some() && !same_format)) {
            return Err(session_required());
        }
        let follows_latest = req.update_mode.is_none() && req.auto_publish == Some(true);
        if content != Some((true, true))
            || !(1..=current).contains(&target)
            || (follows_latest && target != current)
            || (!moves && !same_permissions)
        {
            return Err(conflict());
        }
        // Going back needs no approval: what was approved doesn't change.
        if forward && ((approving && !reviewed) || (!approving && !same_permissions)) {
            return Err(permissions_changed());
        }
        if approving {
            check_capabilities(&capabilities, settings.as_ref())?;
            if visibility == "link" && uses_ai_or_connectors(&capabilities) {
                return Err(ArtifactError::unprocessable(
                    "link_not_allowed",
                    "Apps that use AI or connectors can't be opened by anyone who has the link. Change who can open it first.",
                ));
            }
        }
    }
    let saved = sqlx::query_as::<_, AppRow>(&format!(
        "UPDATE artifacts SET app_pinned_version = $2, app_update_mode = $3, \
             app_auto_publish = ($3 <> 'ask'), \
             app_capability_snapshot = CASE WHEN $6::boolean THEN capabilities \
                 || CASE WHEN app_capability_snapshot ? 'export_mcp' \
                    THEN jsonb_build_object('export_mcp', app_capability_snapshot->'export_mcp') \
                    ELSE '{{}}'::jsonb END \
                 ELSE app_capability_snapshot END, \
             updated_at = now() \
         WHERE id = $1 AND owner_id = $4 AND app_slug IS NOT NULL AND app_pinned_version = $5 \
         RETURNING {APP_COLUMNS}"
    ))
    .bind(&row.id)
    .bind(target)
    .bind(new_mode)
    .bind(&caller.id)
    .bind(req.expected_version)
    .bind(approving)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(conflict)?;
    if moves && !caller.is_person() {
        // The trigger can't tell who called. The row is locked, so the newest
        // event is this release.
        sqlx::query(
            "UPDATE hosted_app_history SET cause = 'auto_bot' \
             WHERE event_id = (SELECT max(event_id) FROM hosted_app_history WHERE artifact_id = $1)",
        )
        .bind(&row.id)
        .execute(&mut *tx)
        .await?;
    }
    let release = fetch_release(&mut *tx, &row.id).await?.ok_or_else(ArtifactError::not_found)?;
    tx.commit().await?;
    let mut app = saved.json().ok_or_else(ArtifactError::not_found)?;
    release.add_to(&mut app, access);
    Ok(Json(json!({ "app": app })))
}

// App artwork is separate from the short icon word on an artifact.
fn check_app_icon(raw: &str) -> Result<String> {
    use base64::{engine::general_purpose::STANDARD, Engine as _};
    let invalid = || ArtifactError::unprocessable("invalid_icon", "Choose a square PNG of at most 128 pixels.");
    let Some(encoded) = raw.strip_prefix("data:image/png;base64,") else {
        if raw.contains(':') { return Err(invalid()); }
        return check_icon(raw);
    };
    if encoded.len() > 100_000 { return Err(invalid()); }
    let data = STANDARD.decode(encoded).map_err(|_| invalid())?;
    let reader = image::io::Reader::with_format(std::io::Cursor::new(&data), image::ImageFormat::Png);
    let (w, h) = reader.into_dimensions().map_err(|_| invalid())?;
    if w == 0 || w != h || w > 128 { return Err(invalid()); }
    let mut reader = image::io::Reader::with_format(std::io::Cursor::new(&data), image::ImageFormat::Png);
    let mut limits = image::io::Limits::default();
    limits.max_image_width = Some(128);
    limits.max_image_height = Some(128);
    limits.max_alloc = Some(4 * 1024 * 1024);
    reader.limits(limits);
    let pixels = reader.decode().map_err(|_| invalid())?.into_rgba8();
    let mut png = std::io::Cursor::new(Vec::new());
    pixels.write_to(&mut png, image::ImageOutputFormat::Png).map_err(|_| invalid())?;
    Ok(format!("data:image/png;base64,{}", STANDARD.encode(png.into_inner())))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct IdentityChange {
    expected_version: i32,
    expected_name: String,
    expected_icon: Option<String>,
    name: String,
    icon: Option<String>,
}

async fn update_app_identity(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
    body: Bytes,
) -> Result<Json<Value>> {
    let caller = caller(&state, &headers).await?;
    let req: IdentityChange = parse_json(&body)?;
    let (row, access) = load_with_access(&state.db, &id, &caller).await?;
    require(access, Access::Owner, "Editing the app name and icon")?;
    let name = check_app_name(&req.name)?;
    let icon = req.icon.as_deref().map(check_app_icon).transpose()?;
    let changed = sqlx::query_as::<_, AppRow>(&format!(
        "UPDATE artifacts SET app_name=$3, app_icon=$4, updated_at=now()
         WHERE id=$1 AND owner_id=$2 AND app_slug IS NOT NULL AND app_pinned_version=$5
           AND app_name=$6 AND app_icon IS NOT DISTINCT FROM $7
         RETURNING {APP_COLUMNS}"
    ))
    .bind(&row.id).bind(&caller.id).bind(name).bind(icon)
    .bind(req.expected_version).bind(req.expected_name).bind(req.expected_icon)
    .fetch_optional(&state.db).await?
    .ok_or_else(|| ArtifactError::coded(StatusCode::CONFLICT, "identity_conflict",
        "The app changed. Reload it before editing the name or icon."))?;
    Ok(Json(json!({ "app": changed.json() })))
}

async fn put_app(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
    body: Bytes,
) -> Result<Json<Value>> {
    let caller = caller(&state, &headers).await?;
    let req: AppRequest = parse_json(&body)?;
    let (row, access) = load_with_access(&state.db, &id, &caller).await?;
    require(access, Access::Owner, "Making an artifact an app")?;
    // F5 (contract freeze 2026-11-24): Office documents are not installable
    // as apps for now, the same as Claude. The UI hides the action too.
    if OFFICE_KINDS.contains(&row.kind.as_str()) {
        return Err(ArtifactError::unprocessable(
            "kind_not_installable",
            "Docs, Slides and Sheets can't be made into apps yet.",
        ));
    }
    // A plan is a chat's record, not something to install (D10).
    if row.kind == kinds::PLAN {
        return Err(ArtifactError::unprocessable("kind_not_installable", "A plan can't be made into an app."));
    }

    let name = check_app_name(&req.name)?;
    let icon = req.icon.as_deref().map(check_app_icon).transpose()?;
    if !APP_TIERS.contains(&req.tier.as_str()) {
        return Err(ArtifactError::unprocessable("invalid_tier", "tier is browser, app or full"));
    }
    let install_scope = req.install_scope.clone().unwrap_or_else(|| row.visibility.clone());
    if !APP_INSTALL_SCOPES.contains(&install_scope.as_str()) {
        return Err(ArtifactError::unprocessable(
            "invalid_install_scope",
            "install_scope is private, people, org or link",
        ));
    }
    // E7: full reaches the viewer's own connectors, so it is for the owner and
    // their org only, never for whoever holds a link.
    if req.tier == "full" && install_scope == "link" {
        return Err(ArtifactError::unprocessable(
            "full_tier_not_allowed",
            "A full-level app is only for you and your organization. Pick app level to share it by link.",
        ));
    }
    if req.tier == "full" && install_scope == "org" && row.org_id.is_none() {
        return Err(ArtifactError::unprocessable(
            "invalid_install_scope",
            "Only an artifact in an organization can be installed by the organization.",
        ));
    }
    let tools = req.tools.clone().unwrap_or_else(|| json!([]));
    if !tools.is_array() || tools.to_string().len() > MAX_JSON_FIELD_BYTES {
        return Err(ArtifactError::unprocessable(
            "invalid_tools",
            format!("tools is a list of tool definitions, at most {} KiB", MAX_JSON_FIELD_BYTES / 1024),
        ));
    }
    if let Some(skill) = req.skill_ref.as_deref() {
        if !skill.starts_with("skill://") || skill.len() <= "skill://".len() || skill.len() > 512 {
            return Err(ArtifactError::unprocessable("invalid_skill_ref", "skill_ref is a skill:// link"));
        }
        // Decision 7: skill://user/<name>, skill://org/<org_id>/<name> or
        // skill://<name>, naming a skill the publisher can read right now.
        let store = crate::routes::cloud_skills::PgSkillStore { db: &state.db };
        match crate::routes::mcp_edge_skills::resolve_skill_ref(&store, &caller.id, skill).await {
            Ok(Some(_)) => {}
            Ok(None) => {
                return Err(ArtifactError::unprocessable(
                    "skill_ref_not_found",
                    "skill_ref must name one of your skills: skill://user/<name> or skill://org/<org_id>/<name>.",
                ))
            }
            Err(e) => {
                tracing::warn!(error = %e, "put_app: skill_ref check failed");
                return Err(ArtifactError::unprocessable(
                    "skill_ref_not_found",
                    "Could not check that skill right now. Try again in a moment.",
                ));
            }
        }
    }
    // Omitted keeps the live version, so an access change never publishes a draft.
    let pinned_version = match req.pinned_version {
        None => None,
        Some(v) if v >= 1 && v <= row.current_version as i64 => Some(v as i32),
        Some(_) => {
            return Err(ArtifactError::unprocessable(
                "invalid_pinned_version",
                format!("pinned_version must be between 1 and {}", row.current_version),
            ))
        }
    };

    // The capability snapshot is the owner's approval. It is retaken only when
    // the app is first made, or when the request names a version to put live
    // (a different one, or the latest). Any other edit keeps what was approved.
    // The slug is minted once (COALESCE keeps an existing one). A clash on a
    // fresh 16-character name is retried; it never changes an existing slug.
    for _ in 0..3 {
        let minted = crate::routes::share_links::mint_label(APP_SLUG_LEN);
        let updated = sqlx::query_as::<_, AppRow>(&format!(
            "UPDATE artifacts SET app_name = $2, app_icon = $3, app_slug = COALESCE(app_slug, $4), \
                 app_pinned_version = COALESCE($5::int, app_pinned_version, shared_version, current_version), \
                 app_capability_snapshot = (CASE \
                     WHEN app_slug IS NULL OR $5::int = current_version \
                          OR ($5::int IS NOT NULL AND $5::int IS DISTINCT FROM app_pinned_version) \
                     THEN capabilities ELSE COALESCE(app_capability_snapshot, '{{}}'::jsonb) END) \
                     || CASE WHEN COALESCE($10::boolean, (app_capability_snapshot->>'export_mcp')::boolean) IS NULL \
                     THEN '{{}}'::jsonb ELSE jsonb_build_object('export_mcp', \
                          COALESCE($10::boolean, (app_capability_snapshot->>'export_mcp')::boolean)) END, \
                 app_permission_tier = $6, app_install_scope = $7, app_tools = $8, \
                 app_skill_ref = $9, updated_at = now() \
             WHERE id = $1 AND ($11::boolean OR app_slug IS NULL) RETURNING {APP_COLUMNS}"
        ))
        .bind(&row.id)
        .bind(&name)
        .bind(icon.as_deref())
        .bind(&minted)
        .bind(pinned_version)
        .bind(&req.tier)
        .bind(&install_scope)
        .bind(&tools)
        .bind(req.skill_ref.as_deref())
        .bind(req.export_mcp)
        .bind(caller.is_person())
        .fetch_optional(&state.db)
        .await;
        match updated {
            Ok(Some(app)) => return Ok(Json(json!({ "app": app.json() }))),
            // Without a session only an artifact that is not an app yet matches.
            Ok(None) if !caller.is_person() => return Err(session_required()),
            Ok(None) => return Err(ArtifactError::not_found()),
            Err(sqlx::Error::Database(e)) if e.code().as_deref() == Some("23505") => continue,
            Err(e) => return Err(e.into()),
        }
    }
    Err(ArtifactError::coded(
        StatusCode::SERVICE_UNAVAILABLE,
        "slug_unavailable",
        "Couldn't name the app. Try again.",
    ))
}

#[derive(Debug, FromRow)]
struct PublicAppRow {
    id: String,
    owner_id: String,
    org_id: Option<String>,
    visibility: String,
    #[sqlx(flatten)]
    app: AppRow,
}

/// D14 install rule: `Ok(())` installs; `Err(reason)` is `install_reason`.
fn install_rule(
    tier: &str,
    install_scope: Option<&str>,
    app_owner: &str,
    app_org: Option<&str>,
    viewer: Option<&Caller>,
) -> std::result::Result<(), &'static str> {
    let own = viewer.is_some_and(|v| v.id == app_owner);
    let same_org = viewer.is_some_and(|v| app_org.is_some() && v.org_id.as_deref() == app_org);
    if own || same_org {
        return Ok(());
    }
    if install_scope == Some("org") {
        return Err("org_only");
    }
    if tier == "browser" {
        Ok(())
    } else {
        Err("tier_too_high")
    }
}

/// The app a public slug (or, for a link app, one of its active hosted link
/// names) opens, with the same gates for the record and its content: 404
/// unknown / paused / org artifacts off / link policy off / caller without
/// access to a non-link app, 410 `killed`.
async fn resolve_public_app(state: &ApiState, slug: &str, headers: &HeaderMap) -> Result<(PublicAppRow, Option<Caller>)> {
    if slug.is_empty()
        || slug.len() > 63
        || !slug.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
    {
        return Err(ArtifactError::not_found());
    }
    // An app session is checked against the slug before the app is looked up:
    // a bad one is 401 whether or not the slug exists (no existence oracle).
    let app_session = app_handoff::app_session_for_slug(&state.db, headers, slug).await?;
    // The app's own slug first, then a hosted link name pointing at it.
    let mut row = sqlx::query_as::<_, PublicAppRow>(&format!(
        "SELECT id, owner_id, org_id, visibility, {APP_COLUMNS} FROM artifacts WHERE app_slug = $1"
    ))
    .bind(slug)
    .fetch_optional(&state.db)
    .await?;
    if row.is_none() {
        let link = sqlx::query_as::<_, (Option<String>, String)>(
            "SELECT artifact_id, status FROM share_links \
             WHERE subdomain = $1 AND kind = 'hosted' AND subject = 'artifact'",
        )
        .bind(slug)
        .fetch_optional(&state.db)
        .await?;
        match link {
            Some((_, status)) if status == "killed" => return Err(killed_app()),
            Some((Some(artifact_id), status)) if status == "active" => {
                row = sqlx::query_as::<_, PublicAppRow>(&format!(
                    "SELECT id, owner_id, org_id, visibility, {APP_COLUMNS} FROM artifacts WHERE id = $1"
                ))
                .bind(&artifact_id)
                .fetch_optional(&state.db)
                .await?;
            }
            _ => {}
        }
    }
    let row = row.ok_or_else(ArtifactError::not_found)?;
    if crate::routes::share_links::subject_killed(&state.db, Some(&row.id), None).await? {
        return Err(killed_app());
    }
    // An org that turns artifacts off closes its apps at once (same re-check
    // as the public link route).
    let settings = settings_for(&state.db, row.org_id.as_deref()).await?;
    if settings.as_ref().is_some_and(|s| !s.enabled) {
        return Err(ArtifactError::not_found());
    }
    // Bind the validated session to the record too, even if a slug was reassigned.
    let session_viewer = match app_session {
        Some((id, who)) if id == row.id => Some(who),
        Some(_) => return Err(ArtifactError::not_found()),
        None => None,
    };
    let authorized_viewer = if row.visibility == "link" {
        // Open to anyone, signed out too, while link sharing is still allowed
        // for it: an org that turns external sharing off closes its link apps.
        let full = fetch_row(&state.db, &row.id).await?.ok_or_else(ArtifactError::not_found)?;
        let full = with_live_capabilities(&state.db, full).await?;
        if !policy(&full.subject(), settings.as_ref()).link_allowed {
            return Err(ArtifactError::not_found());
        }
        session_viewer
    } else {
        // private / people / org: only by the app's own slug (never a hosted
        // link name), for a signed-in caller (this app's session, else a
        // workspace caller) that load_with_access lets in: owner, shares,
        // org, Spaces, live invites. Signed out or denied is 404, never 403.
        if row.app.app_slug.as_deref() != Some(slug) {
            return Err(ArtifactError::not_found());
        }
        let viewer = match session_viewer {
            Some(who) => Some(who),
            // caller() refuses a workspace session from an app origin.
            None if has_credentials(headers) => caller(state, headers).await.ok(),
            None => None,
        };
        let viewer = viewer.ok_or_else(ArtifactError::not_found)?;
        if row.visibility == "private" && viewer.id != row.owner_id {
            return Err(ArtifactError::not_found());
        }
        // Denied is not_found; a database error stays a 5xx.
        load_with_access(&state.db, &row.id, &viewer).await?;
        Some(viewer)
    };
    if row.app.app_permission_tier.is_none() {
        return Err(ArtifactError::not_found());
    }
    Ok((row, authorized_viewer))
}

async fn public_app(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    Path(slug): Path<String>,
) -> Result<Response> {
    // A registered first-party launch link exposes no workspace or member details.
    if slug.starts_with("crew-") && slug.len()==37 && slug[5..].bytes().all(|b| b.is_ascii_hexdigit()) {
        let active:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM dl_app_links l JOIN dl_workspaces w ON w.id=l.workspace_id WHERE l.slug=$1 AND w.deleted_at IS NULL)")
            .bind(&slug).fetch_one(&state.db).await?;
        if !active {return Err(ArtifactError::not_found())}
        return Ok(([(header::CACHE_CONTROL,"private, no-store"),(header::HeaderName::from_static("x-robots-tag"),"noindex")],
            Json(json!({"slug":slug,"name":"Delivery crew","tier":"app","install":false,"launch":"delivery"}))).into_response());
    }
    let (row, authorized_viewer) = resolve_public_app(&state, &slug, &headers).await?;
    let tier = row.app.app_permission_tier.clone().ok_or_else(ArtifactError::not_found)?;
    // Signed in is optional: it only widens `install` for the owner and the org.
    let viewer = match authorized_viewer {
        Some(owner) => Some(owner),
        None if has_credentials(&headers) => caller(&state, &headers).await.ok(),
        None => None,
    };
    let install = install_rule(
        &tier,
        row.app.app_install_scope.as_deref(),
        &row.owner_id,
        row.org_id.as_deref(),
        viewer.as_ref(),
    );
    let made_by = profiles(&state.db, std::slice::from_ref(&row.owner_id))
        .await
        .remove(&row.owner_id)
        .and_then(|(name, _)| name);
    let mut body = json!({
        // Always the app's own slug, also when it was opened by a link name.
        "slug": row.app.app_slug.clone().unwrap_or(slug),
        "name": row.app.app_name,
        "icon": row.app.app_icon,
        "tier": tier,
        "pinned_version": row.app.app_pinned_version,
        "capability_snapshot": row.app.app_capability_snapshot,
        "install": install.is_ok(),
        "made_by": made_by,
    });
    if let Err(reason) = install {
        body["install_reason"] = json!(reason);
    }
    let mut response = Json(body).into_response();
    let headers = response.headers_mut();
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("private, no-store"));
    headers.insert("x-robots-tag", HeaderValue::from_static("noindex"));
    Ok(response)
}

// GET /api/v2/public/apps/:slug/content (lane 32c) -> the app's page at its
// pinned version (else the latest): `{ slug, kind, title, icon, body,
// body_format, meta, version, updated_at, runtime_version, artifact_id? }`,
// the public link route's shape keyed by slug. Same 404/410 gates as the
// record. A `browser` tier app shared by link is public; any other app needs
// `Authorization: Bearer aps_…` for this artifact (D15), or, off the app
// domain, a workspace caller with view access: else 401
// `app_session_required` (401 `app_session_invalid` for an expired, unknown
// or another app's session, checked before the slug is looked up). `artifact_id` is sent only to such an authorized caller, never
// to an anonymous one. `no-store`.
async fn public_app_content(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    Path(slug): Path<String>,
) -> Result<Response> {
    let (app, authorized_viewer) = resolve_public_app(&state, &slug, &headers).await?;
    let row = fetch_row(&state.db, &app.id).await?.ok_or_else(ArtifactError::not_found)?;
    let row = with_live_capabilities(&state.db, row).await?;
    let settings = settings_for(&state.db, row.org_id.as_deref()).await?;
    let public = row.visibility=="link" && app.app.app_permission_tier.as_deref() == Some("browser")
        && app.app.app_install_scope.as_deref() == Some("link")
        && policy(&row.subject(), settings.as_ref()).link_allowed;

    // Who is asking: an app session for this artifact first, then (never from
    // an app origin; app_session_caller refuses that) a workspace caller.
    let viewer = match authorized_viewer {
        Some(owner) => Some(owner),
        None => match app_handoff::app_session_caller(&state.db, &headers, &row.id).await {
            Ok(Some(who)) => Some(who),
            Ok(None) if has_credentials(&headers) => caller(&state, &headers).await.ok(),
            Ok(None) => None,
            // A stale or wrong session doesn't hide a public app.
            Err(_) if public => None,
            Err(e) => return Err(e),
        },
    };
    let authorized = match viewer.as_ref() {
        Some(who) => match load_with_access(&state.db, &row.id, who).await {
            Ok(_) => true,
            Err(_) if public => false,
            Err(e) => return Err(e),
        },
        None => false,
    };
    if !public && !authorized {
        return Err(ArtifactError::coded(
            StatusCode::UNAUTHORIZED,
            "app_session_required",
            "Sign in to open this app.",
        ));
    }

    let published=app.app.app_pinned_version.ok_or_else(ArtifactError::not_found)?;
    let seen=if let Some(who)=viewer.as_ref().filter(|_|authorized) {
        sqlx::query_scalar::<_,i32>("SELECT pinned_version FROM app_installs WHERE user_id=$1 AND app_kind='artifact' AND app_ref=$2 AND pinned AND pinned_version IS NOT NULL")
            .bind(&who.id).bind(&row.id).fetch_optional(&state.db).await?.unwrap_or(published)
    } else {published};
    let version = fetch_version(&state.db, &row.id, seen).await?.ok_or_else(ArtifactError::not_found)?;
    let mut body = json!({
        "slug": app.app.app_slug.clone().unwrap_or(slug),
        "kind": row.kind,
        "title": row.title,
        "icon": row.icon,
        "body": version.body,
        "body_format": version.body_format,
        "meta": version.meta,
        "version": version.version,
        "updated_at": ts(row.updated_at),
        "runtime_version": row.runtime_version,
    });
    if authorized {
        body["artifact_id"] = json!(row.id);
    }
    // A page's editable metadata must never authorize native host functions.
    if authorized && viewer.as_ref().is_some_and(|u|u.id==row.owner_id) && version.meta.get("bundle_id").is_some() {
        let view = sqlx::query_scalar::<_,String>(
            "SELECT r.host_view FROM catalog_versions v JOIN artifacts a ON a.id=v.artifact_id
             JOIN catalog_app_releases r ON r.app_id=v.app_id AND r.version=v.release
             JOIN catalog_apps c ON c.id=r.app_id
             WHERE a.id=$1 AND v.version=$2 AND a.catalog_app_id=c.id AND c.slug='interpret'
             AND a.visibility='private' AND NOT a.catalog_diverged AND r.host_view='interpret'")
            .bind(&row.id).bind(seen).fetch_optional(&state.db).await?;
        if let Some(view)=view {body["host_view"]=json!(view);}
    }
    if authorized && viewer.as_ref().is_some_and(|u|u.id==row.owner_id) && version.meta["catalog_site"]==true {
        let site = sqlx::query_scalar::<_,Value>(
            "SELECT r.manifest->'served_from' FROM catalog_versions v JOIN artifacts a ON a.id=v.artifact_id
             JOIN catalog_app_releases r ON r.app_id=v.app_id AND r.version=v.release
             JOIN catalog_apps c ON c.id=r.app_id
             WHERE a.id=$1 AND v.version=$2 AND a.catalog_app_id=c.id AND c.retired_at IS NULL
             AND a.visibility='private' AND NOT a.catalog_diverged AND r.bundle_id IS NULL")
            .bind(&row.id).bind(seen).fetch_optional(&state.db).await?;
        if let Some(site)=site { body["served_from"]=site; }
    }
    let mut response = Json(body).into_response();
    let headers = response.headers_mut();
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("private, no-store"));
    headers.insert("x-robots-tag", HeaderValue::from_static("noindex"));
    Ok(response)
}

fn killed_app() -> ArtifactError {
    ArtifactError::coded(StatusCode::GONE, "killed", "This app was turned off by Allternit.")
}

/// Whether the request carries anything `caller` could resolve (so an
/// anonymous visitor never waits on a Clerk lookup).
pub(crate) fn has_credentials(headers: &HeaderMap) -> bool {
    #[cfg(test)]
    if headers.contains_key("x-test-caller") {
        return true;
    }
    headers.contains_key(header::AUTHORIZATION) || headers.contains_key(header::COOKIE)
}

// ---------------------------------------------------------------------------
// Org artifact settings
// ---------------------------------------------------------------------------

async fn org_settings_json(db: &PgPool, org_id: &str) -> Result<Value> {
    let settings = org_settings(db, org_id).await?;
    let meta = sqlx::query_as::<_, (Option<String>, DateTime<Utc>)>(
        "SELECT updated_by, updated_at FROM org_artifact_settings WHERE org_id = $1",
    )
    .bind(org_id)
    .fetch_optional(db)
    .await?;
    let mut out = serde_json::to_value(&settings).map_err(crate::ApiError::from)?;
    out["org_id"] = json!(org_id);
    out["updated_by"] = json!(meta.as_ref().and_then(|(by, _)| by.clone()));
    out["updated_at"] = json!(meta.map(|(_, at)| ts(at)));
    Ok(out)
}

async fn get_org_settings(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
) -> Result<Json<Value>> {
    let caller = caller(&state, &headers).await?;
    let Some(org_id) = caller.org_id.clone() else {
        // Personal account: no org, so the defaults that matter for it
        // (links and outside invites allowed) live in the sharing policy.
        let mut out = serde_json::to_value(OrgSettings::default()).map_err(crate::ApiError::from)?;
        out["org_id"] = Value::Null;
        out["can_edit"] = json!(false);
        return Ok(Json(out));
    };
    let mut out = org_settings_json(&state.db, &org_id).await?;
    out["can_edit"] = json!(caller.is_org_admin());
    Ok(Json(out))
}

async fn put_org_settings(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Json<Value>> {
    let caller = caller(&state, &headers).await?;
    let update: Value = parse_json(&body)?;
    let Some(org_id) = caller.org_id.clone() else {
        return Err(ArtifactError::forbidden("Artifact settings belong to an organization; you're not in one"));
    };
    if !caller.is_org_admin() {
        return Err(ArtifactError::forbidden("Only organization admins can change artifact settings"));
    }
    let Some(update) = update.as_object() else {
        return Err(ArtifactError::bad_request("body must be a JSON object"));
    };
    let mut settings = org_settings(&state.db, &org_id).await?;
    for (key, value) in update {
        let flag = |name: &str| {
            value.as_bool().ok_or_else(|| {
                ArtifactError::unprocessable("invalid_settings", format!("{name} must be a boolean"))
            })
        };
        match key.as_str() {
            "enabled" => settings.enabled = flag("enabled")?,
            "external_sharing" => settings.external_sharing = flag("external_sharing")?,
            "outside_invites" => settings.outside_invites = flag("outside_invites")?,
            "presence" => settings.presence = flag("presence")?,
            "connectors" => settings.connectors = flag("connectors")?,
            "templates" => {
                let valid = value
                    .as_object()
                    .is_some_and(|map| map.iter().all(|(k, v)| kinds::is_valid_kind_name(k) && v.is_boolean()));
                if !valid {
                    return Err(ArtifactError::unprocessable(
                        "invalid_settings",
                        "templates must be an object of {kind: boolean}",
                    ));
                }
                settings.templates = value.clone();
            }
            "allowed_external" => {
                let list: Option<Vec<String>> = value.as_array().and_then(|items| {
                    items
                        .iter()
                        .map(|v| v.as_str().filter(|id| ids::is_valid_client_id(id)).map(str::to_string))
                        .collect()
                });
                match list {
                    Some(mut list) if list.len() <= MAX_ALLOWED_EXTERNAL => {
                        list.sort();
                        list.dedup();
                        settings.allowed_external = list;
                    }
                    _ => {
                        return Err(ArtifactError::unprocessable(
                            "invalid_settings",
                            format!("allowed_external must be a list of at most {MAX_ALLOWED_EXTERNAL} artifact ids"),
                        ))
                    }
                }
            }
            // Read-only fields echoed back from a GET are ignored.
            "org_id" | "updated_by" | "updated_at" | "can_edit" => {}
            other => {
                return Err(ArtifactError::unprocessable(
                    "invalid_settings",
                    format!("unknown setting '{other}'"),
                ))
            }
        }
    }
    sqlx::query(
        "INSERT INTO org_artifact_settings (org_id, enabled, templates, external_sharing, \
             outside_invites, presence, connectors, allowed_external, updated_by, updated_at) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, now()) \
         ON CONFLICT (org_id) DO UPDATE SET enabled = EXCLUDED.enabled, \
             templates = EXCLUDED.templates, external_sharing = EXCLUDED.external_sharing, \
             outside_invites = EXCLUDED.outside_invites, presence = EXCLUDED.presence, \
             connectors = EXCLUDED.connectors, allowed_external = EXCLUDED.allowed_external, \
             updated_by = EXCLUDED.updated_by, updated_at = now()",
    )
    .bind(&org_id)
    .bind(settings.enabled)
    .bind(&settings.templates)
    .bind(settings.external_sharing)
    .bind(settings.outside_invites)
    .bind(settings.presence)
    .bind(settings.connectors)
    .bind(json!(settings.allowed_external))
    .bind(&caller.id)
    .execute(&state.db)
    .await?;
    let mut out = org_settings_json(&state.db, &org_id).await?;
    out["can_edit"] = json!(true);
    Ok(Json(out))
}

#[cfg(test)]
#[path = "artifacts_v2_tests.rs"]
mod tests;

// Static bytes are accessible without an account. Recheck the same public
// audience, org policy and kill switch as public_app_content on every read.
pub(crate) async fn bundle_public(db: &PgPool, id: &str) -> Result<bool> {
    let Some(row) = fetch_row(db, id).await? else { return Ok(false) };
    let row = with_live_capabilities(db, row).await?;
    let settings = settings_for(db, row.org_id.as_deref()).await?;
    let app = fetch_app(db, id).await?;
    Ok(row.kind == "page" && row.visibility == "link"
        && app.app_permission_tier.as_deref() == Some("browser")
        && app.app_install_scope.as_deref() == Some("link")
        && app.app_slug.is_some() && app.app_pinned_version.is_some()
        && settings.as_ref().is_none_or(|s| s.enabled)
        && policy(&row.subject(), settings.as_ref()).link_allowed
        && !crate::routes::share_links::subject_killed(db, Some(id), None).await?)
}
