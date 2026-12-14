//! Google Drive mounts on the runtime (Projects redesign lane P3,
//! `handoffs/projects-redesign-2026-12-07/CONTRACT.md` section 3).
//!
//! A **source** is where Drive files come from; a **mount** is one folder of a
//! source shown in one or more targets (project, bot, computer, Library,
//! space schema reserved). Agents in a session whose project or bot has a mount get
//! gizzi's `drive_search` and `drive_read` tools, which call the
//! `/bot-routing/drive/*` routes here.
//!
//! - **`gdrive_local`** (this module): Google Drive for desktop's folder on
//!   this computer ([`discover`]). Files and the index ([`index`]) reside on
//!   this runtime. Authenticated search/read responses return filenames,
//!   snippets and document text to clients and agents; that content can leave
//!   the computer and enter the session's model-provider context. Local source
//!   access needs no Google OAuth scope or paid Google assessment.
//! - **`gdrive_picked`**: files picked in Google's picker with the `drive.file`
//!   scope. Its OAuth exchange and token live in cloud-api
//!   (`/api/v1/drive/google/*`); its rows land in the same tables. Until that
//!   ships, creating a mount on a picked source answers `not_configured`.
//!
//! Routes (nested under `/api/v1`; errors `{ error: { code, message } }`):
//! * `GET /drive/sources` — finds local Drive folders, then lists the caller's sources.
//! * `POST /drive/mounts` `{source_id, path?, targets, access}` → Mount.
//! * `GET /drive/mounts?target_kind=&target_id=` → `{ mounts }`.
//! * `PATCH /drive/mounts/:id` `{targets?, access?}` · `DELETE /drive/mounts/:id`.
//! * `GET /drive/mounts/:id/files?limit=&offset=` → `{ files }` (Library view).
//! * `POST /drive/mounts/:id/search` `{query, limit}` → `[hit]`.
//! * `GET /drive/mounts/:id/files/:file_id/text` → `{name, mime, text, modified_at, truncated}`.
//!
//! Agent routes (gizzi, `{error, code}` like every `/bot-routing` route; the
//! session's owner comes from `agent_user_tools::resolve_owner`, never from
//! the model):
//! * `POST /bot-routing/drive/mounts` `{sessionId}` → `{ mounts }` visible to the session.
//! * `POST /bot-routing/drive/search` `{sessionId, query, mountId?, limit?}` → `{ hits }`.
//! * `POST /bot-routing/drive/read` `{sessionId, mountId, fileId}` → file text + mount label.
//!
//! **Sync.** [`spawn`] runs a scan pass over every local mount each minute
//! (every few seconds while text is still being extracted, and at once after
//! a mount is created). A periodic scan, not fs events: File Provider and
//! virtual-drive folders don't report every remote change as an fs event,
//! and a scan also sees a signed-out account. It never wakes the computer or
//! resets idle.

pub mod discover;
pub mod index;
mod mcp;

use std::path::{Path as FsPath, PathBuf};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use axum::extract::{Extension, Path, Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use tokio::sync::Notify;

use crate::auth::AuthUser;
use crate::db::DbHandle;
use crate::AppState;

use self::index::Index;

/// A mount whose last pass is older than this shows `stale`.
const STALE_AFTER_MINUTES: i64 = 30;
const PASS_EVERY: Duration = Duration::from_secs(60);
const PASS_WHILE_EXTRACTING: Duration = Duration::from_secs(5);
const MAX_TARGETS: usize = 20;
const MAX_QUERY_CHARS: usize = 500;

pub const TARGET_KINDS: &[&str] = &["project", "bot", "computer", "library", "space", "session"];

// ─── shared state ─────────────────────────────────────────────────────────────

/// One open index per data dir. Production has a single data dir; keying by path
/// keeps an index from outliving the directory it was opened in (tests each use
/// their own temp dir: a process-wide single index wrote to a deleted dir and failed
/// with "attempt to write a readonly database", train 20261213-0919).
static INDEX: OnceLock<std::sync::Mutex<std::collections::HashMap<PathBuf, Arc<Index>>>> = OnceLock::new();
static WAKE: OnceLock<Arc<Notify>> = OnceLock::new();

// One lifetime lease per mount; never hold two mount leases at once, and
// always acquire before opening a metadata write transaction or index lock.
fn mount_lifetime(id: &str) -> Arc<std::sync::Mutex<()>> {
    static LIFETIMES: OnceLock<
        std::sync::Mutex<std::collections::HashMap<String, std::sync::Weak<std::sync::Mutex<()>>>>,
    > = OnceLock::new();
    let mut map = LIFETIMES
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    map.retain(|_, lease| lease.strong_count() != 0);
    if let Some(lease) = map.get(id).and_then(std::sync::Weak::upgrade) {
        return lease;
    }
    let lease = Arc::new(std::sync::Mutex::new(()));
    map.insert(id.to_owned(), Arc::downgrade(&lease));
    lease
}

fn mount_exists(conn: &Connection, id: &str) -> Result<bool, rusqlite::Error> {
    conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM drive_mounts WHERE id=?1)",
        params![id],
        |r| r.get(0),
    )
}

// Recover deletion interrupted between the separate metadata/index databases.
fn sweep_orphaned_mounts(conn: &Connection, idx: &Index) -> Result<(), ApiErr> {
    for id in idx.mounts()? {
        let lifetime = mount_lifetime(&id);
        let _lease = lifetime.lock().unwrap_or_else(|e| e.into_inner());
        if !mount_exists(conn, &id)? {
            idx.forget(&id)?;
        }
    }
    Ok(())
}

fn index_path(data_dir: &FsPath) -> PathBuf {
    data_dir.join("drive-mounts").join("index.sqlite")
}

fn index(data_dir: &FsPath) -> Result<Arc<Index>, ApiErr> {
    let path = index_path(data_dir);
    let mut open = INDEX.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner());
    if let Some(i) = open.get(&path) {
        return Ok(i.clone());
    }
    let opened = Arc::new(Index::open(&path).map_err(|e| ApiErr::internal(e.to_string()))?);
    open.insert(path, opened.clone());
    Ok(opened)
}

fn wake() -> Arc<Notify> {
    WAKE.get_or_init(|| Arc::new(Notify::new())).clone()
}

fn now() -> String {
    chrono::Utc::now().to_rfc3339()
}

fn this_computer() -> String {
    crate::relay_auth::process_secret()
        .runtime_id()
        .unwrap_or_else(|| "local".to_string())
}

/// Same selected-computer boundary as Files: this is the runtime that owns
/// these physical files, not a cloud account-wide folder lookup.
pub(crate) fn local_owner(caller: &str) -> Result<String, ApiErr> {
    let paired = crate::relay_auth::process_secret().paired_owner();
    let owner = paired
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or("local-dev-user");
    if caller != owner {
        return Err(ApiErr::new(
            StatusCode::FORBIDDEN,
            "wrong_runtime_owner",
            "Select your paired computer's Files runtime to use its local Google Drive folders.",
        ));
    }
    Ok(owner.to_string())
}

fn validate_targets(conn: &Connection, owner: &str, targets: &[Target]) -> Result<(), ApiErr> {
    for t in targets {
        let owned = match t.kind.as_str() {
            "project" => crate::project_session_routes::canonical_project(conn, owner, &t.id).is_ok(),
            "bot" => conn.query_row("SELECT EXISTS(SELECT 1 FROM agents WHERE id = ?1 AND user_id = ?2)", params![t.id, owner], |r| r.get::<_, bool>(0))?,
            "session" => !crate::trash::is_trashed(conn, &["session", "chat"], &t.id)
                && crate::project_session_routes::owned_session(conn, owner, &t.id).is_ok(),
            "computer" => t.id == this_computer(),
            "library" => t.id == "library" || t.id == owner,
            // Spaces belong to cloud-api. Until an authoritative runtime
            // membership contract exists, never trust a client supplied id.
            "space" => return Err(ApiErr::new(StatusCode::NOT_IMPLEMENTED, "space_unavailable", "Local Drive space mounts require verified runtime space membership; use a project, bot or Library target.")),
            _ => false,
        };
        if !owned {
            return Err(ApiErr::not_found("owned mount target"));
        }
    }
    Ok(())
}

fn canonical_targets(conn: &Connection, owner: &str, targets: &mut [Target]) -> Result<(), ApiErr> {
    for t in targets.iter_mut().filter(|t| t.kind == "project") {
        t.id = crate::project_session_routes::canonical_project(conn, owner, &t.id)
            .map_err(|(status, msg)| ApiErr::new(status, "not_found", msg))?;
    }
    Ok(())
}

/// Additive Files roots envelope: virtual mounts deliberately use their own
/// read-only APIs rather than mutable filesystem roots. A normal Files
/// mutation can never resolve these IDs to an engine root/item.
pub(crate) fn file_views(db: &DbHandle, caller: &str) -> Vec<allternit_files_core::DriveMountView> {
    let Ok(owner) = local_owner(caller) else {
        return Vec::new();
    };
    let Ok(conn) = db.connect() else {
        return Vec::new();
    };
    list_mounts(&conn, Some(&owner), Some(("computer", &this_computer())))
        .unwrap_or_default().into_iter()
        .filter(|m| current_dir(&conn, m).is_ok())
        .map(|m| {
            let label = crate::files_v2::routing::safe_file_name(&m.label, "Drive");
            allternit_files_core::DriveMountView {
                files_url: format!("/api/v1/files/v2/drive/mounts/{}/files", m.id),
                search_url: format!("/api/v1/files/v2/drive/mounts/{}/search", m.id),
                text_url_template: format!("/api/v1/files/v2/drive/mounts/{}/files/{{file_id}}/text", m.id),
                id: m.id,
                name: m.label,
                kind: "gdrive_local".to_string(),
                read_only: true,
                path_hint: format!("~/Google Drive/{label}"),
                status: m.status,
            }
        }).collect()
}

async fn google_config() -> Json<Value> {
    Json(
        json!({"configured": false, "client_id": null, "api_key": null, "app_id": null,
        "status": "not_configured", "message": "Google Picker is not configured. Use Google Drive for desktop on your paired computer, or export a document and import it into Files. Selected-file import is not available yet."}),
    )
}

// ─── errors ───────────────────────────────────────────────────────────────────

#[derive(Debug)]
pub struct ApiErr {
    status: StatusCode,
    code: &'static str,
    message: String,
}

impl ApiErr {
    fn new(status: StatusCode, code: &'static str, message: impl Into<String>) -> Self {
        Self {
            status,
            code,
            message: message.into(),
        }
    }
    fn bad(message: impl Into<String>) -> Self {
        Self::new(StatusCode::BAD_REQUEST, "bad_request", message)
    }
    fn not_found(what: &str) -> Self {
        Self::new(
            StatusCode::NOT_FOUND,
            "not_found",
            format!("No such {what}."),
        )
    }
    fn internal(detail: impl Into<String>) -> Self {
        tracing::warn!(error = %detail.into(), "drive mounts: internal error");
        Self::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "internal",
            "Something went wrong reading Drive mounts.",
        )
    }
}

impl IntoResponse for ApiErr {
    fn into_response(self) -> Response {
        (
            self.status,
            Json(json!({ "error": { "code": self.code, "message": self.message } })),
        )
            .into_response()
    }
}

impl From<rusqlite::Error> for ApiErr {
    fn from(e: rusqlite::Error) -> Self {
        Self::internal(e.to_string())
    }
}

/// The `/bot-routing` shape gizzi reads: `{ error, code }`.
fn tool_err(e: ApiErr) -> Response {
    (
        e.status,
        Json(json!({ "error": e.message, "code": e.code })),
    )
        .into_response()
}

async fn blocking<T: Send + 'static>(
    f: impl FnOnce() -> Result<T, ApiErr> + Send + 'static,
) -> Result<T, ApiErr> {
    static REQUESTS: OnceLock<Arc<tokio::sync::Semaphore>> = OnceLock::new();
    let permit = REQUESTS
        .get_or_init(|| Arc::new(tokio::sync::Semaphore::new(2)))
        .clone()
        .try_acquire_owned()
        .map_err(|_| {
            ApiErr::new(
                StatusCode::TOO_MANY_REQUESTS,
                "busy",
                "Drive is busy; retry shortly.",
            )
        })?;
    tokio::task::spawn_blocking(move || {
        let _permit = permit;
        f()
    })
    .await
    .map_err(|e| ApiErr::internal(e.to_string()))?
}

// ─── records ──────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Target {
    pub kind: String,
    pub id: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct Source {
    pub id: String,
    pub kind: String,
    pub label: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub computer_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub account_email: Option<String>,
    pub status: String,
    pub files: i64,
    pub indexed: i64,
    pub last_sync_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Mount {
    pub id: String,
    pub source_id: String,
    pub source_kind: String,
    pub label: String,
    pub path: String,
    pub targets: Vec<Target>,
    pub access: String,
    pub status: String,
    pub files: i64,
    pub indexed: i64,
    pub last_sync_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// `stale` is derived: a ready mount whose last pass is too old.
fn shown_status(status: &str, last_sync_at: Option<&str>) -> String {
    if status == "ready" {
        if let Some(t) = last_sync_at.and_then(|t| chrono::DateTime::parse_from_rfc3339(t).ok()) {
            if chrono::Utc::now().signed_duration_since(t)
                > chrono::Duration::minutes(STALE_AFTER_MINUTES)
            {
                return "stale".into();
            }
        }
    }
    status.to_string()
}

const MOUNT_COLS: &str = "m.id, m.source_id, s.kind, m.label, m.path, m.access, m.status, m.files, m.indexed, m.last_sync_at, m.error";

fn mount_row(conn: &Connection, r: &rusqlite::Row<'_>) -> rusqlite::Result<Mount> {
    let id: String = r.get(0)?;
    let status: String = r.get(6)?;
    let last: Option<String> = r.get(9)?;
    Ok(Mount {
        targets: targets_of(conn, &id)?,
        source_id: r.get(1)?,
        source_kind: r.get(2)?,
        label: r.get(3)?,
        path: r.get(4)?,
        access: r.get(5)?,
        status: shown_status(&status, last.as_deref()),
        files: r.get(7)?,
        indexed: r.get(8)?,
        last_sync_at: last,
        error: r.get(10)?,
        id,
    })
}

fn targets_of(conn: &Connection, mount_id: &str) -> rusqlite::Result<Vec<Target>> {
    let mut s = conn.prepare("SELECT target_kind, target_id FROM drive_mount_targets WHERE mount_id = ?1 ORDER BY target_kind, target_id")?;
    let rows = s.query_map(params![mount_id], |r| {
        Ok(Target {
            kind: r.get(0)?,
            id: r.get(1)?,
        })
    })?;
    rows.collect()
}

/// One mount the user owns (`None` user = this runtime's single local owner).
fn get_mount(conn: &Connection, user: Option<&str>, id: &str) -> rusqlite::Result<Option<Mount>> {
    let sql = format!(
        "SELECT {MOUNT_COLS} FROM drive_mounts m JOIN drive_sources s ON s.id = m.source_id WHERE m.id = ?1 AND m.user_id = ?2 AND s.user_id = ?2"
    );
    conn.query_row(&sql, params![id, user], |r| mount_row(conn, r))
        .optional()
}

fn list_mounts(
    conn: &Connection,
    user: Option<&str>,
    target: Option<(&str, &str)>,
) -> rusqlite::Result<Vec<Mount>> {
    let sql = format!(
        "SELECT {MOUNT_COLS} FROM drive_mounts m JOIN drive_sources s ON s.id = m.source_id
         WHERE m.user_id = ?1 AND s.user_id = ?1
           AND (?2 IS NULL OR EXISTS (SELECT 1 FROM drive_mount_targets t WHERE t.mount_id = m.id AND t.target_kind = ?2 AND (?3 IS NULL OR t.target_id = ?3)))
         ORDER BY m.label COLLATE NOCASE, m.id"
    );
    let mut s = conn.prepare(&sql)?;
    let rows = s.query_map(
        params![user, target.map(|t| t.0), target.map(|t| t.1)],
        |r| mount_row(conn, r),
    )?;
    rows.collect()
}

/// Mounts shown in any of `targets`.
fn mounts_for_targets(
    conn: &Connection,
    user: Option<&str>,
    targets: &[Target],
) -> rusqlite::Result<Vec<Mount>> {
    let mut out: Vec<Mount> = Vec::new();
    for t in targets {
        for m in list_mounts(conn, user, Some((&t.kind, &t.id)))? {
            if !out.iter().any(|o| o.id == m.id) {
                out.push(m);
            }
        }
    }
    Ok(out)
}

fn set_targets(conn: &Connection, mount_id: &str, targets: &[Target]) -> rusqlite::Result<()> {
    conn.execute(
        "DELETE FROM drive_mount_targets WHERE mount_id = ?1",
        params![mount_id],
    )?;
    for t in targets {
        conn.execute(
            "INSERT OR IGNORE INTO drive_mount_targets(mount_id, target_kind, target_id) VALUES (?1, ?2, ?3)",
            params![mount_id, t.kind, t.id],
        )?;
    }
    Ok(())
}

fn check_targets(targets: &[Target]) -> Result<Vec<Target>, ApiErr> {
    if targets.is_empty() {
        return Err(ApiErr::bad("Pick at least one place for the mount (a project, bot, session, computer, the Library or a space)."));
    }
    if targets.len() > MAX_TARGETS {
        return Err(ApiErr::bad(format!(
            "A mount can show in at most {MAX_TARGETS} places."
        )));
    }
    let mut out = Vec::new();
    for t in targets {
        let kind = t.kind.trim();
        if !TARGET_KINDS.contains(&kind) {
            return Err(ApiErr::bad(format!(
                "Unknown target kind '{kind}'. Use one of: {}.",
                TARGET_KINDS.join(", ")
            )));
        }
        let id = t.id.trim();
        // The Library has one target per user.
        let id = if kind == "library" && id.is_empty() {
            "library"
        } else {
            id
        };
        if id.is_empty() || id.len() > 200 || id.chars().any(|c| c.is_control()) {
            return Err(ApiErr::bad(format!("The {kind} target needs an id.")));
        }
        let t = Target {
            kind: kind.into(),
            id: id.into(),
        };
        if !out.contains(&t) {
            out.push(t);
        }
    }
    Ok(out)
}

fn check_access(a: &str) -> Result<String, ApiErr> {
    match a.trim() {
        "" | "read" => Ok("read".into()),
        "ask_write" => Err(ApiErr::new(
            StatusCode::NOT_IMPLEMENTED,
            "read_only",
            "Drive mounts are read-only. ask_write is not supported.",
        )),
        other => Err(ApiErr::bad(format!(
            "Unknown access '{other}'. Use read or ask_write."
        ))),
    }
}

// ─── sources ──────────────────────────────────────────────────────────────────

/// Upsert the Drive folders found on this computer as the user's local
/// sources, and mark ones no longer found as signed out.
fn refresh_local_sources(
    conn: &Connection,
    user_id: &str,
    found: &[discover::Found],
) -> rusqlite::Result<()> {
    let at = now();
    let computer = this_computer();
    for f in found {
        conn.execute(
            "INSERT INTO drive_sources(id, user_id, kind, label, computer_id, path, account_email, status, created_at, updated_at)
             VALUES (?1, ?2, 'gdrive_local', ?3, ?4, ?5, ?6, 'ready', ?7, ?7)
             ON CONFLICT(id) DO UPDATE SET label = excluded.label, computer_id = excluded.computer_id,
               account_email = excluded.account_email,
               status = CASE WHEN drive_sources.status = 'signed_out' THEN 'ready' ELSE drive_sources.status END,
               updated_at = excluded.updated_at WHERE drive_sources.user_id = excluded.user_id",
            params![f.id, user_id, f.label, computer, f.path.to_string_lossy(), f.account_email, at],
        )?;
    }
    let ids: Vec<&str> = found.iter().map(|f| f.id.as_str()).collect();
    let mut s =
        conn.prepare("SELECT id FROM drive_sources WHERE user_id = ?1 AND kind = 'gdrive_local'")?;
    let known: Vec<String> = s
        .query_map(params![user_id], |r| r.get(0))?
        .collect::<Result<_, _>>()?;
    for id in known.iter().filter(|k| !ids.contains(&k.as_str())) {
        conn.execute(
            "UPDATE drive_sources SET status = 'signed_out', error = NULL, updated_at = ?2 WHERE id = ?1",
            params![id, at],
        )?;
    }
    Ok(())
}

fn list_sources(conn: &Connection, user: Option<&str>) -> rusqlite::Result<Vec<Source>> {
    let mut s = conn.prepare(
        "SELECT s.id, s.kind, s.label, s.computer_id, s.path, s.account_email, s.status, s.last_sync_at, s.error,
                COALESCE((SELECT SUM(files) FROM drive_mounts WHERE source_id = s.id), 0),
                COALESCE((SELECT SUM(indexed) FROM drive_mounts WHERE source_id = s.id), 0),
                (SELECT MAX(last_sync_at) FROM drive_mounts WHERE source_id = s.id)
         FROM drive_sources s WHERE s.user_id = ?1 ORDER BY s.kind, s.label COLLATE NOCASE",
    )?;
    let rows = s.query_map(params![user], |r| {
        let status: String = r.get(6)?;
        let last: Option<String> = r.get::<_, Option<String>>(11)?.or(r.get(7)?);
        Ok(Source {
            id: r.get(0)?,
            kind: r.get(1)?,
            label: r.get(2)?,
            computer_id: r.get(3)?,
            path: r.get(4)?,
            account_email: r.get(5)?,
            status: shown_status(&status, last.as_deref()),
            last_sync_at: last,
            error: r.get(8)?,
            files: r.get(9)?,
            indexed: r.get(10)?,
        })
    })?;
    rows.collect()
}

/// The folder on this computer a local mount reads, checked to stay inside
/// its source.
fn mount_dir(source_path: &str, rel: &str) -> Option<PathBuf> {
    index::safe_join(FsPath::new(source_path), rel)
}

// ─── HTTP: user routes ────────────────────────────────────────────────────────

pub fn router() -> Router<Arc<AppState>> {
    Router::new()
        .route("/drive/google/config", get(google_config))
        .route("/drive/mcp/:session_id", post(mcp::route))
        // Virtual, read-only Files drive views. No OS symlink, copied tree,
        // writable engine root, or arbitrary filesystem path is introduced.
        .route("/files/v2/drive/mounts", get(list_route))
        .route("/files/v2/drive/mounts/:id/files", get(files_route))
        .route("/files/v2/drive/mounts/:id/search", post(search_route))
        .route(
            "/files/v2/drive/mounts/:id/files/:file_id/text",
            get(text_route),
        )
        .route("/drive/sources", get(sources_route))
        .route("/drive/mounts", get(list_route).post(create_route))
        .route(
            "/drive/mounts/:id",
            axum::routing::patch(patch_route).delete(delete_route),
        )
        .route("/drive/mounts/:id/files", get(files_route))
        .route("/drive/mounts/:id/search", post(search_route))
        .route("/drive/mounts/:id/files/:file_id/text", get(text_route))
        .route("/bot-routing/drive/mounts", post(session_mounts_route))
        .route("/bot-routing/drive/search", post(session_search_route))
        .route("/bot-routing/drive/read", post(session_read_route))
        .layer(axum::extract::DefaultBodyLimit::max(16 * 1024))
}

async fn sources_route(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
) -> Result<Json<Vec<Source>>, ApiErr> {
    let db = state.db.clone();
    let uid = local_owner(&user.user_id)?;
    blocking(move || {
        let found = discover::discover();
        let conn = db.connect()?;
        refresh_local_sources(&conn, &uid, &found)?;
        Ok(Json(list_sources(&conn, Some(&uid))?))
    })
    .await
}

#[derive(Debug, Deserialize)]
struct CreateBody {
    source_id: String,
    #[serde(default)]
    path: Option<String>,
    #[serde(default)]
    file_ids: Option<Vec<String>>,
    #[serde(default)]
    targets: Vec<Target>,
    #[serde(default)]
    access: Option<String>,
    #[serde(default)]
    label: Option<String>,
}

async fn create_route(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    Json(body): Json<CreateBody>,
) -> Result<(StatusCode, Json<Mount>), ApiErr> {
    let mut targets = check_targets(&body.targets)?;
    let access = check_access(body.access.as_deref().unwrap_or(""))?;
    let db = state.db.clone();
    let uid = local_owner(&user.user_id)?;
    let mount = blocking(move || {
        let mut connection = db.connect()?;
        let conn = connection.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        canonical_targets(&conn, &uid, &mut targets)?;
        validate_targets(&conn, &uid, &targets)?;
        let count: i64 = conn.query_row("SELECT COUNT(*) FROM drive_mounts WHERE user_id = ?1", params![uid], |r| r.get(0))?;
        if count >= 20 { return Err(ApiErr::bad("At most 20 Drive mounts are supported on a computer.")); }
        let source: Option<(String, Option<String>, String)> = conn
            .query_row(
                "SELECT kind, path, label FROM drive_sources WHERE id = ?1 AND user_id = ?2",
                params![body.source_id.trim(), uid],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?;
        let Some((kind, source_path, source_label)) = source else { return Err(ApiErr::not_found("Drive source")) };
        if kind != "gdrive_local" || body.file_ids.is_some() {
            return Err(ApiErr::new(
                StatusCode::NOT_IMPLEMENTED,
                "not_configured",
                "Mounting picked Google Drive files isn't available yet. Mount a folder from Google Drive for desktop instead.",
            ));
        }
        let source_path = source_path.ok_or_else(|| ApiErr::internal("local source without a path"))?;
        if !discover::discover().iter().any(|f| f.id == body.source_id.trim() && f.path == FsPath::new(&source_path)) {
            return Err(ApiErr::not_found("Drive source on this computer"));
        }
        let rel = body.path.as_deref().unwrap_or("").trim().to_string();
        if rel.len() > 2048 { return Err(ApiErr::bad("Folder path is too long.")); }
        let dir = mount_dir(&source_path, &rel).ok_or_else(|| ApiErr::bad("That folder is outside the Drive folder."))?;
        if !dir.is_dir() {
            return Err(ApiErr::new(StatusCode::NOT_FOUND, "not_found", "That folder isn't in Google Drive on this computer."));
        }
        let label = body
            .label
            .as_deref()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .map(|l| l.chars().take(120).collect::<String>())
            .or_else(|| rel.rsplit('/').next().filter(|n| !n.is_empty()).map(str::to_string))
            .unwrap_or(source_label);
        let id = format!("dm_{}", uuid::Uuid::new_v4().simple());
        let at = now();
        conn.execute(
            "INSERT INTO drive_mounts(id, user_id, source_id, label, path, access, status, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, 'syncing', ?7, ?7)",
            params![id, uid, body.source_id.trim(), label, rel, access, at],
        )?;
        set_targets(&conn, &id, &targets)?;
        let mount = get_mount(&conn, Some(&uid), &id)?.ok_or_else(|| ApiErr::internal("mount vanished after insert"))?;
        conn.commit()?;
        Ok(mount)
    })
    .await?;
    wake().notify_one();
    Ok((StatusCode::CREATED, Json(mount)))
}

#[derive(Debug, Deserialize)]
struct ListQuery {
    target_kind: Option<String>,
    target_id: Option<String>,
}

async fn list_route(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    Query(q): Query<ListQuery>,
) -> Result<Json<Value>, ApiErr> {
    let db = state.db.clone();
    let uid = local_owner(&user.user_id)?;
    let kind = q
        .target_kind
        .map(|k| k.trim().to_string())
        .filter(|k| !k.is_empty());
    if let Some(k) = &kind {
        if !TARGET_KINDS.contains(&k.as_str()) {
            return Err(ApiErr::bad(format!("Unknown target kind '{k}'.")));
        }
    }
    let tid = q
        .target_id
        .map(|t| t.trim().to_string())
        .filter(|t| !t.is_empty());
    blocking(move || {
        let conn = db.connect()?;
        let tid = match (kind.as_deref(), tid) {
            (Some("project"), Some(id)) => Some(
                crate::project_session_routes::canonical_project(&conn, &uid, &id)
                    .map_err(|(status, msg)| ApiErr::new(status, "not_found", msg))?,
            ),
            (None, Some(_)) => return Err(ApiErr::bad("target_kind is required with target_id")),
            (_, id) => id,
        };
        let mounts = match &kind {
            Some(k) => {
                let mut s =
                    list_mounts(&conn, Some(&uid), Some((k, tid.as_deref().unwrap_or(""))))?;
                if tid.is_none() {
                    // A kind without an id: every mount shown in any target of that kind.
                    s = list_mounts(&conn, Some(&uid), None)?
                        .into_iter()
                        .filter(|m| m.targets.iter().any(|t| &t.kind == k))
                        .collect();
                }
                s
            }
            None => list_mounts(&conn, Some(&uid), None)?,
        };
        Ok(Json(json!({ "mounts": mounts })))
    })
    .await
}

#[derive(Debug, Deserialize)]
struct PatchBody {
    #[serde(default)]
    targets: Option<Vec<Target>>,
    #[serde(default)]
    access: Option<String>,
}

async fn patch_route(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    Path(id): Path<String>,
    Json(body): Json<PatchBody>,
) -> Result<Json<Mount>, ApiErr> {
    let mut targets = body.targets.as_deref().map(check_targets).transpose()?;
    let access = body.access.as_deref().map(check_access).transpose()?;
    let db = state.db.clone();
    let uid = local_owner(&user.user_id)?;
    blocking(move || {
        let lifetime = mount_lifetime(&id);
        let _lease = lifetime.lock().unwrap_or_else(|e| e.into_inner());
        let mut connection = db.connect()?;
        let conn =
            connection.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        if get_mount(&conn, Some(&uid), &id)?.is_none() {
            return Err(ApiErr::not_found("mount"));
        }
        if let Some(t) = &mut targets {
            canonical_targets(&conn, &uid, t)?;
            validate_targets(&conn, &uid, t)?;
            set_targets(&conn, &id, t)?;
        }
        if let Some(a) = &access {
            conn.execute(
                "UPDATE drive_mounts SET access = ?2 WHERE id = ?1",
                params![id, a],
            )?;
        }
        conn.execute(
            "UPDATE drive_mounts SET updated_at = ?2 WHERE id = ?1",
            params![id, now()],
        )?;
        let mount = get_mount(&conn, Some(&uid), &id)?.ok_or_else(|| ApiErr::not_found("mount"))?;
        conn.commit()?;
        Ok(Json(mount))
    })
    .await
}

async fn delete_route(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiErr> {
    let db = state.db.clone();
    let data_dir = state.data_dir.clone();
    let uid = local_owner(&user.user_id)?;
    blocking(move || {
        let lifetime = mount_lifetime(&id);
        let _lease = lifetime.lock().unwrap_or_else(|e| e.into_inner());
        let mut connection = db.connect()?;
        let conn =
            connection.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        if get_mount(&conn, Some(&uid), &id)?.is_none() {
            return Err(ApiErr::not_found("mount"));
        }
        conn.execute(
            "DELETE FROM drive_mount_targets WHERE mount_id = ?1",
            params![id],
        )?;
        conn.execute("DELETE FROM drive_mounts WHERE id = ?1", params![id])?;
        // Unmounting never touches the Drive files, only our index of them.
        index(&data_dir)?.forget(&id)?;
        conn.commit()?;
        Ok(Json(json!({ "id": id, "deleted": true })))
    })
    .await
}

#[derive(Debug, Deserialize)]
struct PageQuery {
    limit: Option<usize>,
    offset: Option<usize>,
}

async fn files_route(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    Path(id): Path<String>,
    Query(q): Query<PageQuery>,
) -> Result<Json<Value>, ApiErr> {
    let db = state.db.clone();
    let data_dir = state.data_dir.clone();
    let uid = local_owner(&user.user_id)?;
    blocking(move || {
        let conn = db.connect()?;
        let m = get_mount(&conn, Some(&uid), &id)?.ok_or_else(|| ApiErr::not_found("mount"))?;
        let dir = current_dir(&conn, &m)?;
        let idx = index(&data_dir)?;
        let files: Vec<_> = idx
            .list(
                &m.id,
                q.limit.unwrap_or(200).clamp(1, 1000),
                q.offset.unwrap_or(0).min(i64::MAX as usize),
            )?
            .into_iter()
            .filter(|f| idx.is_current(&m.id, &f.file_id, &dir).unwrap_or(false))
            .collect();
        Ok(Json(json!({ "files": files, "total": m.files })))
    })
    .await
}

#[derive(Debug, Deserialize)]
struct SearchBody {
    query: String,
    #[serde(default)]
    limit: Option<usize>,
}

async fn search_route(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    Path(id): Path<String>,
    Json(body): Json<SearchBody>,
) -> Result<Json<Vec<index::Hit>>, ApiErr> {
    let query = check_query(&body.query)?;
    let db = state.db.clone();
    let data_dir = state.data_dir.clone();
    let uid = local_owner(&user.user_id)?;
    blocking(move || {
        let conn = db.connect()?;
        let m = get_mount(&conn, Some(&uid), &id)?.ok_or_else(|| ApiErr::not_found("mount"))?;
        let hits = fresh_search(&conn, &data_dir, &[m], &query, body.limit.unwrap_or(10))?;
        Ok(Json(hits.into_iter().map(|(_, h)| h).collect()))
    })
    .await
}

fn check_query(q: &str) -> Result<String, ApiErr> {
    let q = q.trim();
    if q.is_empty() {
        return Err(ApiErr::bad("Say what to search for."));
    }
    Ok(q.chars().take(MAX_QUERY_CHARS).collect())
}

async fn text_route(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    Path((id, file_id)): Path<(String, String)>,
) -> Result<Json<index::FileText>, ApiErr> {
    let db = state.db.clone();
    let data_dir = state.data_dir.clone();
    let uid = local_owner(&user.user_id)?;
    blocking(move || {
        let conn = db.connect()?;
        let m = get_mount(&conn, Some(&uid), &id)?.ok_or_else(|| ApiErr::not_found("mount"))?;
        read_file(&conn, &data_dir, &m, &file_id).map(Json)
    })
    .await
}

fn current_dir(conn: &Connection, m: &Mount) -> Result<PathBuf, ApiErr> {
    let source: (String, String) = conn.query_row(
        "SELECT path, computer_id FROM drive_sources WHERE id = ?1 AND kind = 'gdrive_local'",
        params![m.source_id],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    if source.1 != this_computer()
        || !discover::discover()
            .iter()
            .any(|f| f.id == m.source_id && f.path == FsPath::new(&source.0))
    {
        return Err(ApiErr::not_found("Drive source on this computer"));
    }
    mount_dir(&source.0, &m.path)
        .filter(|d| d.is_dir())
        .ok_or_else(|| ApiErr::not_found("Drive folder"))
}

/// FTS bodies are cached; validate each hit against the live file signature
/// before returning even its snippet. Deleted, moved and changed files never
/// leak their previous text between periodic passes.
fn fresh_search(
    conn: &Connection,
    data_dir: &FsPath,
    mounts: &[Mount],
    query: &str,
    limit: usize,
) -> Result<Vec<(String, index::Hit)>, ApiErr> {
    let idx = index(data_dir)?;
    let mut out = Vec::new();
    // Query and revalidation share a lease. Otherwise a scan could replace the
    // saved signature between reading an old snippet and validating its row.
    for m in mounts {
        let lifetime = mount_lifetime(&m.id);
        let _lease = lifetime.lock().unwrap_or_else(|e| e.into_inner());
        if !mount_exists(conn, &m.id)? {
            continue;
        }
        let Ok(dir) = current_dir(conn, m) else {
            continue;
        };
        for (id, hit) in idx.search(&[m.id.clone()], query, limit)? {
            if idx.is_current(&id, &hit.file_id, &dir).unwrap_or(false) {
                out.push((id, hit));
            }
        }
    }
    out.sort_by(|a, b| b.1.score.total_cmp(&a.1.score));
    out.truncate(limit.clamp(1, 50));
    Ok(out)
}

/// The text of one file of a mount, read fresh from disk.
fn read_file(
    conn: &Connection,
    data_dir: &FsPath,
    m: &Mount,
    file_id: &str,
) -> Result<index::FileText, ApiErr> {
    let lifetime = mount_lifetime(&m.id);
    let _lease = lifetime.lock().unwrap_or_else(|e| e.into_inner());
    if !mount_exists(conn, &m.id)? {
        return Err(ApiErr::not_found("mount"));
    }
    let row = index(data_dir)?
        .file(&m.id, file_id.trim())?
        .ok_or_else(|| ApiErr::not_found("file in this mount"))?;
    if m.source_kind != "gdrive_local" {
        return Err(ApiErr::new(
            StatusCode::NOT_IMPLEMENTED,
            "not_configured",
            "Picked Google Drive files can't be read yet.",
        ));
    }
    let dir = current_dir(conn, m)?;
    let path =
        index::safe_join(&dir, &row.path).ok_or_else(|| ApiErr::not_found("file in this mount"))?;
    if !path.is_file() {
        return Err(ApiErr::new(
            StatusCode::NOT_FOUND,
            "not_found",
            format!("\"{}\" isn't in Google Drive on this computer any more (moved, deleted or signed out).", row.name),
        ));
    }
    index::read_current(&dir, &row).ok_or_else(|| ApiErr::not_found("readable file in this mount"))
}

/// A citation names the original runtime and exact returned text, not a Files
/// engine item or mutable filesystem path. Clients compare the text digest
/// before showing cited lines; changed content must be labelled as changed.
fn drive_citation_ref(mount: &Mount, file_id: &str, text: &str) -> String {
    format!(
        "file:gdrive:{}:{}:{}:{:x}",
        this_computer(),
        mount.id,
        file_id.trim(),
        Sha256::digest(text.as_bytes())
    )
}

// ─── HTTP: agent routes (gizzi drive_search / drive_read) ─────────────────────

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SessionBody {
    session_id: String,
    #[serde(default)]
    query: Option<String>,
    #[serde(default)]
    mount_id: Option<String>,
    #[serde(default)]
    file_id: Option<String>,
    #[serde(default)]
    limit: Option<usize>,
}

/// Who the session belongs to and the places it works in: its project
/// (project page threads, bot threads in a project), its bot, or an explicit
/// context mount bound to this session. Space mounts remain unavailable.
/// Stored session ownership is required even on an unpaired local runtime.
fn session_scope(
    db: &DbHandle,
    caller: &str,
    session_id: &str,
) -> Result<(Option<String>, Vec<Target>), ApiErr> {
    let paired = crate::relay_auth::process_secret().paired_owner();
    let owner = crate::agent_user_tools::resolve_owner(db, caller, session_id, paired.as_deref())
        .map_err(|(status, code, msg)| ApiErr::new(status, code, msg))?;
    let uid = if owner.user_id == "local" {
        "local-dev-user"
    } else {
        &owner.user_id
    };
    let user = Some(local_owner(uid)?);
    crate::trash::ensure_session_live(db, session_id)
        .map_err(|_| ApiErr::not_found("live owned session"))?;
    let conn = db.connect()?;
    crate::project_session_routes::owned_session(&conn, user.as_deref().unwrap_or(""), session_id)
        .map_err(|(status, msg)| ApiErr::new(status, "not_your_session", msg))?;
    let mut targets: Vec<Target> = Vec::new();
    let mut add = |kind: &str, id: Option<String>| {
        if let Some(id) = id.map(|s| s.trim().to_string()).filter(|s| !s.is_empty()) {
            let t = Target {
                kind: kind.into(),
                id,
            };
            if !targets.contains(&t) {
                targets.push(t);
            }
        }
    };
    // The session id is verified above, never taken from editable metadata.
    // Explicit context mounts stay scoped to this session, including standalone chats.
    add("session", Some(session_id.to_string()));
    if let Some(bot) = &owner.bot {
        add("bot", Some(bot.bot_id.clone()));
    }
    let member: Option<Option<String>> = conn.query_row(
        "SELECT project_id FROM project_session_memberships WHERE session_id = ?1 AND user_id = ?2",
        params![session_id, user], |r| r.get(0)).optional()?;
    if let Some(project) = member {
        // Even NULL is authoritative: a detached session must not regain a
        // previous project's mounts through old session metadata.
        add("project", project);
    } else {
        if let Some(bot) = &owner.bot {
            add("project", bot.project_id.clone());
        }
        if let Ok(Some(bag)) = db.get_session_metadata(session_id) {
            add(
                "project",
                bag["projectId"]
                    .as_str()
                    .or(bag["project_id"].as_str())
                    .map(str::to_string),
            );
        }
    }
    for t in targets.iter_mut().filter(|t| t.kind == "project") {
        if let Ok(id) = crate::project_session_routes::canonical_project(
            &conn,
            user.as_deref().unwrap_or(""),
            &t.id,
        ) {
            t.id = id;
        }
    }
    targets.retain(|t| {
        validate_targets(
            &conn,
            user.as_deref().unwrap_or(""),
            std::slice::from_ref(t),
        )
        .is_ok()
    });
    Ok((user, targets))
}

async fn session_mounts_route(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    Json(body): Json<SessionBody>,
) -> Response {
    let db = state.db.clone();
    let r = blocking(move || {
        let (owner, targets) = session_scope(&db, &user.user_id, &body.session_id)?;
        let conn = db.connect()?;
        Ok(mounts_for_targets(&conn, owner.as_deref(), &targets)?)
    })
    .await;
    match r {
        Ok(mounts) => Json(json!({ "mounts": mounts })).into_response(),
        Err(e) => tool_err(e),
    }
}

/// The session's mounts, or the one it asked for when that is among them.
fn session_mounts(
    db: &DbHandle,
    caller: &str,
    session_id: &str,
    only: Option<&str>,
) -> Result<Vec<Mount>, ApiErr> {
    let (owner, targets) = session_scope(db, caller, session_id)?;
    let conn = db.connect()?;
    let mounts = mounts_for_targets(&conn, owner.as_deref(), &targets)?;
    if mounts.is_empty() {
        return Err(ApiErr::new(
            StatusCode::NOT_FOUND,
            "no_mounts",
            "No Google Drive folder is mounted where this chat works.",
        ));
    }
    match only.map(str::trim).filter(|m| !m.is_empty()) {
        Some(id) => {
            let m: Vec<Mount> = mounts.into_iter().filter(|m| m.id == id).collect();
            if m.is_empty() {
                return Err(ApiErr::new(
                    StatusCode::NOT_FOUND,
                    "not_found",
                    "That mount isn't available in this chat. Call drive_search without mount_id.",
                ));
            }
            Ok(m)
        }
        None => Ok(mounts),
    }
}

async fn session_search_route(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    Json(body): Json<SessionBody>,
) -> Response {
    let db = state.db.clone();
    let data_dir = state.data_dir.clone();
    let r = blocking(move || {
        let query = check_query(body.query.as_deref().unwrap_or(""))?;
        let mounts = session_mounts(&db, &user.user_id, &body.session_id, body.mount_id.as_deref())?;
        let conn = db.connect()?;
        let hits = fresh_search(&conn, &data_dir, &mounts, &query, body.limit.unwrap_or(10))?;
        let hits: Vec<Value> = hits
            .into_iter()
            .map(|(mount_id, h)| {
                let label = mounts.iter().find(|m| m.id == mount_id).map(|m| m.label.clone()).unwrap_or_default();
                json!({ "mount_id": mount_id, "mount_label": label, "file_id": h.file_id, "name": h.name, "path": h.path,
                        "snippet": h.snippet, "score": h.score, "modified_at": h.modified_at })
            })
            .collect();
        let mounts: Vec<Value> = mounts
            .iter()
            .map(|m| json!({ "id": m.id, "label": m.label, "status": m.status, "files": m.files, "indexed": m.indexed, "access": m.access }))
            .collect();
        Ok(json!({ "hits": hits, "mounts": mounts }))
    })
    .await;
    match r {
        Ok(v) => Json(v).into_response(),
        Err(e) => tool_err(e),
    }
}

async fn session_read_route(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    Json(body): Json<SessionBody>,
) -> Response {
    let db = state.db.clone();
    let data_dir = state.data_dir.clone();
    let r = blocking(move || {
        let mount_id = body.mount_id.as_deref().map(str::trim).filter(|m| !m.is_empty()).ok_or_else(|| ApiErr::bad("mountId is required"))?;
        let file_id = body.file_id.as_deref().map(str::trim).filter(|f| !f.is_empty()).ok_or_else(|| ApiErr::bad("fileId is required"))?;
        let m = session_mounts(&db, &user.user_id, &body.session_id, Some(mount_id))?.remove(0);
        let conn = db.connect()?;
        let text = read_file(&conn, &data_dir, &m, file_id)?;
        let path = index(&data_dir)?.file(&m.id, file_id)?.map(|f| f.path).unwrap_or_default();
        let citation_ref = drive_citation_ref(&m, file_id, &text.text);
        Ok(json!({ "mount_id": m.id, "mount_label": m.label, "file_id": file_id, "path": path, "name": text.name, "citation_ref": citation_ref,
                   "mime": text.mime, "text": text.text, "modified_at": text.modified_at, "truncated": text.truncated }))
    })
    .await;
    match r {
        Ok(v) => Json(v).into_response(),
        Err(e) => tool_err(e),
    }
}

// ─── sync worker ──────────────────────────────────────────────────────────────

/// One pass over every local mount. Returns true while some mount still has
/// files waiting for extraction.
pub fn sync_once(db: &DbHandle, data_dir: &FsPath) -> Result<bool, ApiErr> {
    let idx = index(data_dir)?;
    let conn = db.connect()?;
    sweep_orphaned_mounts(&conn, &idx)?;
    let owner = crate::relay_auth::process_secret()
        .paired_owner()
        .unwrap_or_else(|| "local-dev-user".into());
    let found = discover::discover();
    let mounts: Vec<(String, String, String, String)> = {
        let mut s = conn.prepare(
            "SELECT m.id, m.path, s.id, s.path FROM drive_mounts m JOIN drive_sources s ON s.id = m.source_id
             WHERE s.kind = 'gdrive_local' AND s.path IS NOT NULL AND s.user_id = ?1 AND m.user_id = ?1 AND s.computer_id = ?2 LIMIT 20",
        )?;
        let rows = s.query_map(params![owner, this_computer()], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
        })?;
        rows.collect::<Result<_, _>>()?
    };
    let mut pending = false;
    for (mount_id, rel, source_id, source_path) in mounts {
        let lifetime = mount_lifetime(&mount_id);
        let _lease = lifetime.lock().unwrap_or_else(|e| e.into_inner());
        // The scan list can predate unmount; check only after taking its lease.
        if !mount_exists(&conn, &mount_id)? {
            idx.forget(&mount_id)?;
            continue;
        }
        let at = now();
        if !found
            .iter()
            .any(|f| f.id == source_id && f.path == FsPath::new(&source_path))
        {
            idx.forget(&mount_id)?;
            // Signed out of Drive for desktop, the app quit, or the drive letter is gone.
            conn.execute(
                "UPDATE drive_sources SET status = 'signed_out', updated_at = ?2 WHERE id = ?1",
                params![source_id, at],
            )?;
            conn.execute("UPDATE drive_mounts SET status = 'signed_out', error = NULL, files = 0, indexed = 0 WHERE id = ?1", params![mount_id])?;
            continue;
        }
        let Some(dir) = mount_dir(&source_path, &rel) else {
            idx.forget(&mount_id)?;
            conn.execute("UPDATE drive_mounts SET status = 'error', error = ?2, files = 0, indexed = 0 WHERE id = ?1", params![mount_id, "The folder path is not valid."])?;
            continue;
        };
        match idx.pass(&mount_id, &dir) {
            Ok(c) => {
                let status = if c.indexed < c.files {
                    "syncing"
                } else {
                    "ready"
                };
                pending |= c.indexed < c.files;
                let note = c.capped.then(|| format!("Scan capped at {} files, 20,000 entries, depth 24 or 5 seconds. Results may be incomplete.", index::MAX_FILES));
                conn.execute(
                    "UPDATE drive_mounts SET status = ?2, files = ?3, indexed = ?4, last_sync_at = ?5, error = ?6 WHERE id = ?1",
                    params![mount_id, status, c.files, c.indexed, at, note],
                )?;
                conn.execute(
                    "UPDATE drive_sources SET status = 'ready', error = NULL, last_sync_at = ?2, updated_at = ?2 WHERE id = ?1",
                    params![source_id, at],
                )?;
            }
            Err(e) => {
                idx.forget(&mount_id)?;
                let msg = if e.kind() == std::io::ErrorKind::NotFound {
                    "The folder was moved or deleted in Google Drive.".to_string()
                } else {
                    format!("Couldn't read the folder: {e}")
                };
                conn.execute("UPDATE drive_mounts SET status = 'error', error = ?2, files = 0, indexed = 0 WHERE id = ?1", params![mount_id, msg])?;
            }
        }
    }
    Ok(pending)
}

/// The scan loop: every minute, every few seconds while extracting, and at
/// once when a mount is created. Runs only while this runtime runs anyway.
pub fn spawn(state: Arc<AppState>) {
    let notify = wake();
    tokio::spawn(async move {
        // Let startup finish first.
        tokio::time::sleep(Duration::from_secs(10)).await;
        loop {
            let (db, dir) = (state.db.clone(), state.data_dir.clone());
            let pending = match tokio::task::spawn_blocking(move || sync_once(&db, &dir)).await {
                Ok(Ok(p)) => p,
                Ok(Err(e)) => {
                    tracing::warn!(error = %e.message, "drive mounts: sync pass failed");
                    false
                }
                Err(e) => {
                    tracing::warn!(error = %e, "drive mounts: sync pass panicked");
                    false
                }
            };
            let wait = if pending {
                PASS_WHILE_EXTRACTING
            } else {
                PASS_EVERY
            };
            tokio::select! {
                _ = tokio::time::sleep(wait) => {}
                _ = notify.notified() => {}
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seed(db: &DbHandle, user: &str, dir: &FsPath) -> String {
        let conn = db.connect().unwrap();
        let found = vec![discover::Found {
            id: discover::source_id(dir),
            label: "Google Drive".into(),
            path: dir.into(),
            account_email: None,
        }];
        refresh_local_sources(&conn, user, &found).unwrap();
        found[0].id.clone()
    }

    fn mount(
        db: &DbHandle,
        user: &str,
        source: &str,
        rel: &str,
        targets: &[(&str, &str)],
    ) -> String {
        let conn = db.connect().unwrap();
        let id = format!("dm_{}", uuid::Uuid::new_v4().simple());
        conn.execute(
            "INSERT INTO drive_mounts(id, user_id, source_id, label, path, access, status, created_at, updated_at) VALUES (?1, ?2, ?3, 'L', ?4, 'read', 'syncing', 'x', 'x')",
            params![id, user, source, rel],
        )
        .unwrap();
        let t: Vec<Target> = targets
            .iter()
            .map(|(k, i)| Target {
                kind: (*k).into(),
                id: (*i).into(),
            })
            .collect();
        set_targets(&conn, &id, &t).unwrap();
        id
    }

    #[test]
    fn a_session_sees_only_its_targets_and_rejects_undiscovered_source_paths() {
        let db = DbHandle::new_memory().unwrap();
        let uid = crate::relay_auth::process_secret()
            .paired_owner()
            .unwrap_or_else(|| "local-dev-user".into());
        let data_temp = tempfile::tempdir().unwrap();
        let data = std::fs::canonicalize(data_temp.path()).unwrap();
        let drive = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(drive.path().join("My Drive/Launch")).unwrap();
        std::fs::create_dir_all(drive.path().join("My Drive/Private")).unwrap();
        std::fs::write(
            drive.path().join("My Drive/Launch/budget.md"),
            "Paid ads get 18000 in Q1.",
        )
        .unwrap();
        std::fs::write(
            drive.path().join("My Drive/Private/notes.md"),
            "Paid ads are a secret.",
        )
        .unwrap();
        let source = seed(&db, &uid, drive.path());
        let launch = mount(&db, &uid, &source, "My Drive/Launch", &[("project", "p1")]);
        mount(&db, &uid, &source, "My Drive/Private", &[("project", "p2")]);
        // Another user's mount on the same project id is never visible.
        mount(&db, "u2", &source, "My Drive/Private", &[("project", "p1")]);
        assert!(!sync_once(&db, &data).unwrap());

        let conn = db.connect().unwrap();
        conn.execute("INSERT INTO cowork_projects(id, user_id, title) VALUES ('p1', ?1, 'Launch'), ('p2', ?1, 'Private')", params![uid]).unwrap();
        conn.execute("INSERT INTO project_session_memberships(session_id, user_id, project_id) VALUES ('s1', ?1, 'p1'), ('s-none', ?1, NULL)", params![uid]).unwrap();
        drop(conn);

        let mounts = session_mounts(&db, &uid, "s1", None).unwrap();
        assert_eq!(
            mounts.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(),
            vec![launch.as_str()]
        );
        assert_eq!(mounts[0].status, "signed_out");
        // A persisted arbitrary source path must not become readable.
        let root = std::fs::canonicalize(drive.path().join("My Drive/Launch")).unwrap();
        index(&data).unwrap().pass(&launch, &root).unwrap();

        let hits = index(&data)
            .unwrap()
            .search(&[launch.clone()], "paid ads", 10)
            .unwrap();
        assert_eq!(hits.len(), 1);
        let conn = db.connect().unwrap();
        assert_eq!(
            read_file(&conn, &data, &mounts[0], &hits[0].1.file_id)
                .unwrap_err()
                .code,
            "not_found"
        );

        // A session with no project has no mounts, so gizzi hides the tools.
        assert_eq!(
            session_mounts(&db, &uid, "s-none", None).unwrap_err().code,
            "no_mounts"
        );
    }

    #[test]
    fn explicit_context_mount_is_bound_to_one_owned_session() {
        let db = DbHandle::new_memory().unwrap();
        let uid = crate::relay_auth::process_secret()
            .paired_owner()
            .unwrap_or_else(|| "local-dev-user".into());
        let drive = tempfile::tempdir().unwrap();
        let source = seed(&db, &uid, drive.path());
        let conn = db.connect().unwrap();
        conn.execute("INSERT INTO project_session_memberships(session_id, user_id, project_id) VALUES ('context-one', ?1, NULL), ('context-two', ?1, NULL), ('context-other', 'other-owner', NULL)", params![uid]).unwrap();
        let target = Target {
            kind: "session".into(),
            id: "context-one".into(),
        };
        assert!(validate_targets(&conn, &uid, std::slice::from_ref(&target)).is_ok());
        assert!(validate_targets(
            &conn,
            &uid,
            &[Target {
                kind: "session".into(),
                id: "context-other".into()
            }]
        )
        .is_err());
        assert!(validate_targets(
            &conn,
            &uid,
            &[Target {
                kind: "session".into(),
                id: "missing-session".into()
            }]
        )
        .is_err());
        drop(conn);
        let id = mount(&db, &uid, &source, "", &[("session", "context-one")]);
        assert_eq!(
            session_mounts(&db, &uid, "context-one", None)
                .unwrap()
                .iter()
                .map(|m| m.id.as_str())
                .collect::<Vec<_>>(),
            vec![id.as_str()]
        );
        assert_eq!(
            session_mounts(&db, &uid, "context-two", Some(&id))
                .unwrap_err()
                .code,
            "no_mounts"
        );
    }

    #[test]
    fn a_signed_out_drive_marks_its_source_and_mounts_signed_out() {
        let db = DbHandle::new_memory().unwrap();
        let uid = crate::relay_auth::process_secret()
            .paired_owner()
            .unwrap_or_else(|| "local-dev-user".into());
        let data_temp = tempfile::tempdir().unwrap();
        let data = std::fs::canonicalize(data_temp.path()).unwrap();
        let drive = tempfile::tempdir().unwrap();
        let gone = drive.path().join("GoogleDrive-you@gmail.com");
        std::fs::create_dir_all(gone.join("My Drive")).unwrap();
        let source = seed(&db, &uid, &gone);
        let m = mount(&db, &uid, &source, "My Drive", &[("library", "library")]);
        std::fs::remove_dir_all(&gone).unwrap();
        sync_once(&db, &data).unwrap();
        let conn = db.connect().unwrap();
        assert_eq!(
            get_mount(&conn, Some(&uid), &m).unwrap().unwrap().status,
            "signed_out"
        );
        assert_eq!(
            list_sources(&conn, Some(&uid)).unwrap()[0].status,
            "signed_out"
        );
    }
    #[test]
    #[cfg(unix)]
    fn deletion_lease_and_orphan_sweep_remove_cached_plaintext() {
        let db = DbHandle::new_memory().unwrap();
        let temp = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(temp.path()).unwrap();
        let source = root.join("source");
        std::fs::create_dir(&source).unwrap();
        std::fs::write(source.join("note.txt"), "private phrase").unwrap();
        let idx = Index::open(&root.join("index.sqlite")).unwrap();
        idx.pass("deleted-mount", &source).unwrap();
        assert_eq!(
            idx.search(&["deleted-mount".into()], "private", 10)
                .unwrap()
                .len(),
            1
        );
        // Models a crash after metadata deletion, before index cleanup.
        sweep_orphaned_mounts(&db.connect().unwrap(), &idx).unwrap();
        assert!(idx.mounts().unwrap().is_empty());
        assert!(idx
            .search(&["deleted-mount".into()], "private", 10)
            .unwrap()
            .is_empty());
    }
}
