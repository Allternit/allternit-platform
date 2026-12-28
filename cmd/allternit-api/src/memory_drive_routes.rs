//! Memory Drive API (`/api/v1/memory/drive/*`), mounted once behind the
//! normal auth middleware. Contract: docs/MEMORY_DRIVE_CONTRACT.md.
//! Every handler resolves the caller from `AuthUser` and checks drive access
//! server-side; personal drives are indexed for recall, shared drives are
//! read from git.
use std::sync::Arc;

use axum::{
    extract::{DefaultBodyLimit, Path, Query, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{delete, get, patch, post},
    Extension, Json, Router,
};
use rusqlite::params;
use serde::Deserialize;
use serde_json::{json, Value};

use crate::auth::AuthUser;
use crate::memory_drive::{DriveError, Entry, Operation};
use crate::memory_drive_scopes::{self as scopes, DriveRef};
use crate::memory_drive_service::{self as service, DriveRecord, ServiceError};
use crate::memory_dream::{self as dream, UndoError};
use crate::AppState;

pub fn memory_drive_router() -> Router<Arc<AppState>> {
    Router::new()
        .route("/memory/drive/mounts", get(mounts))
        .route("/memory/drive/info", get(info))
        .route("/memory/drive/tree", get(tree))
        .route("/memory/drive/file", get(file))
        .route("/memory/drive/history", get(history))
        .route("/memory/drive/diff", get(diff))
        .route("/memory/drive/write", post(write))
        .route("/memory/drive/remember", post(remember))
        .route("/memory/drive/reindex", post(reindex))
        .route("/memory/drive/health", get(health))
        .route("/memory/drive/import", post(import))
        .route("/memory/drive/import-text", post(import_text))
        .route("/memory/drive/import-agents", get(list_agent_imports).post(import_agents))
        .route("/memory/drive/find-memories", get(find_memories_info).post(find_memories))
        .route("/memory/drive/import-chats", post(import_chats))
        .route("/memory/drive/capture", get(get_capture).put(put_capture))
        .route("/memory/drive/capture/turn", post(capture_turn))
        .route("/memory/drive/forget-source", post(forget_source))
        .route("/memory/drive/activity", get(list_activity).post(report_activity))
        .route("/memory/drive/vendors/run", post(run_vendor_reads))
        .route("/memory/drive/ledger", get(ledger_info))
        .route("/memory/drive/ledger/file", get(ledger_file).put(ledger_edit).delete(ledger_delete))
        .route("/memory/drive/ledger/snapshot", post(ledger_snapshot))
        .route("/memory/drive/ledger/download", get(ledger_download))
        .route("/memory/drive/copies", get(get_copies).put(put_copies))
        .route("/memory/drive/copies/run", post(run_copies))
        .route("/memory/drive/purge", post(purge))
        .route("/memory/drive/entries/:id", patch(edit_entry_route).delete(forget_entry_route))
        .route("/memory/drive/peers", get(list_peers))
        .route("/memory/drive/peers/:peer_id", axum::routing::put(save_peer))
        .route("/memory/drive/tokens", get(list_tokens).post(mint_token))
        .route("/memory/drive/tokens/:id", delete(revoke_token))
        .route("/memory/drive/settings", get(get_settings).put(put_settings))
        .route("/memory/drive/dreams", get(list_dreams))
        .route("/memory/drive/dreams/run", post(run_dream))
        .route("/memory/drive/dreams/:id/undo", post(undo_dream))
        .route("/memory/drive/questions", get(list_questions).post(ask_question))
        .route("/memory/drive/questions/:id/answer", post(answer_question))
        .route("/memory/drive/questions/:id/resolve", post(resolve_question))
        .layer(DefaultBodyLimit::max(3 * 1024 * 1024))
        // A whole ledger in one request: bigger than the other drive routes.
        .merge(Router::new().route("/memory/drive/ledger/restore", post(ledger_restore)).layer(DefaultBodyLimit::max(40 * 1024 * 1024)))
}

fn err(status: StatusCode, message: impl Into<String>) -> Response {
    (status, Json(json!({ "error": message.into() }))).into_response()
}

fn error(e: ServiceError) -> Response {
    match &e {
        ServiceError::NotFound | ServiceError::Drive(DriveError::NotFound(_)) => err(StatusCode::NOT_FOUND, e.to_string()),
        ServiceError::Forbidden => err(StatusCode::FORBIDDEN, e.to_string()),
        ServiceError::PersonRequired => crate::autonomy::person_required("ledger edit of a bot"),
        ServiceError::Drive(DriveError::Conflict { expected, actual }) => (
            StatusCode::CONFLICT,
            Json(json!({
                "error": "Memory changed since you opened it. Reload and try again.",
                "expected_revision": expected, "actual_revision": actual,
            })),
        )
            .into_response(),
        ServiceError::IndexPending { revision } => (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({ "error": e.to_string(), "committed": true, "revision": revision, "index_dirty": true })),
        )
            .into_response(),
        ServiceError::Database(inner) => {
            tracing::warn!("memory drive db error: {inner}");
            err(StatusCode::INTERNAL_SERVER_ERROR, "Memory storage is unavailable. Retry later.")
        }
        ServiceError::Drive(DriveError::Io(inner)) => {
            tracing::warn!("memory drive io error: {inner}");
            err(StatusCode::INTERNAL_SERVER_ERROR, "Memory storage is unavailable. Retry later.")
        }
        ServiceError::Drive(DriveError::Git { .. }) => {
            tracing::warn!("memory drive git error: {e}");
            err(StatusCode::INTERNAL_SERVER_ERROR, "Memory storage is unavailable. Retry later.")
        }
        ServiceError::Drive(DriveError::OwnerMismatch) => err(StatusCode::NOT_FOUND, "Memory drive not found."),
        // These messages are written for people; show them without the error-kind prefix.
        ServiceError::Provenance(message) => err(StatusCode::BAD_REQUEST, message),
        _ => err(StatusCode::BAD_REQUEST, e.to_string()),
    }
}

type Ctx = (Arc<AppState>, AuthUser);

/// Run blocking drive work for an authenticated user.
async fn run(state: Arc<AppState>, user: AuthUser, f: impl FnOnce(&Ctx) -> service::Result<Value> + Send + 'static) -> Response {
    if user.user_id.is_empty() {
        return err(StatusCode::UNAUTHORIZED, "Sign in to use your memory drive.");
    }
    match tokio::task::spawn_blocking(move || f(&(state, user))).await {
        Ok(Ok(v)) => Json(v).into_response(),
        Ok(Err(e)) => error(e),
        Err(_) => err(StatusCode::INTERNAL_SERVER_ERROR, "Memory request failed. Retry later."),
    }
}

fn open(ctx: &Ctx, drive: Option<&str>, write: bool) -> service::Result<(DriveRef, DriveRecord)> {
    let r = DriveRef::parse(drive, &ctx.1.user_id)?;
    let root = crate::memory_drive_writer::root_or(&ctx.0.db, &ctx.0.config.brains_dir())?;
    let d = scopes::open(&ctx.0.db, &root, &ctx.1.user_id, &r, write)?;
    Ok((r, d))
}

fn author(user: &AuthUser) -> String {
    user.name.clone().or_else(|| user.email.clone()).unwrap_or_else(|| "member".into())
}

#[derive(Default, Deserialize)]
struct DriveQuery {
    drive: Option<String>,
    revision: Option<String>,
    path: Option<String>,
    limit: Option<usize>,
    from: Option<String>,
    to: Option<String>,
}

async fn mounts(State(state): State<Arc<AppState>>, Extension(user): Extension<AuthUser>) -> Response {
    run(state, user, |(s, u)| Ok(json!({ "mounts": scopes::mounts(&s.db, &u.user_id)? }))).await
}

async fn info(State(state): State<Arc<AppState>>, Extension(user): Extension<AuthUser>, headers: HeaderMap, Query(q): Query<DriveQuery>) -> Response {
    run(state, user, move |ctx| {
        let (r, d) = open(ctx, q.drive.as_deref(), false)?;
        if d.kind == "personal" {
            service::repair_index(&ctx.0.db, &d.user_id)?;
        }
        let d = if d.kind == "personal" { service::resolve(&ctx.0.db, &d.user_id)? } else { d };
        let conn = ctx.0.db.connect()?;
        let pending = crate::memory_drive_writer::pending_count(&conn, &ctx.1.user_id)?;
        let tree = d.storage()?.snapshot(None)?;
        let bytes: usize = tree.files.values().map(String::len).sum();
        let usage = json!({ "bytes": bytes, "files": tree.files.len(),
            "max_bytes": crate::memory_drive::MAX_DRIVE_BYTES, "max_files": crate::memory_drive::MAX_FILES });
        if bytes * 10 >= crate::memory_drive::MAX_DRIVE_BYTES * 8 || tree.files.len() * 10 >= crate::memory_drive::MAX_FILES * 8 {
            crate::metrics::inc_memory_drive_event("near_limit");
        }
        Ok(json!({
            "usage": usage,
            "purged_ids": d.storage()?.purged_ids()?,
            "ref": r.label(), "kind": d.kind, "name": d.name, "brain_id": d.brain_id, "branch": d.branch,
            "revision": d.storage()?.head()?, "indexed_revision": d.indexed_revision,
            "index_dirty": d.kind == "personal" && d.dirty_revision.is_some(),
            "imported_at": d.imported_at, "pending_writes": pending,
            "clone_url": crate::brain_routes::clone_url_for(&headers, &d.brain_id),
            "access": scopes::access(&conn, &ctx.1.user_id, &d.kind, &d.scope_id)?,
        }))
    })
    .await
}

async fn tree(State(state): State<Arc<AppState>>, Extension(user): Extension<AuthUser>, Query(q): Query<DriveQuery>) -> Response {
    run(state, user, move |ctx| {
        let (_, d) = open(ctx, q.drive.as_deref(), false)?;
        let snapshot = d.storage()?.snapshot(q.revision.as_deref())?;
        let files: Vec<_> = snapshot.files.iter().map(|(p, c)| json!({ "path": p, "bytes": c.len() })).collect();
        Ok(json!({ "revision": snapshot.revision, "files": files }))
    })
    .await
}

async fn file(State(state): State<Arc<AppState>>, Extension(user): Extension<AuthUser>, Query(q): Query<DriveQuery>) -> Response {
    run(state, user, move |ctx| {
        let path = q.path.clone().ok_or_else(|| ServiceError::Provenance("path is required".into()))?;
        crate::memory_drive::validate_path(&path)?;
        let (_, d) = open(ctx, q.drive.as_deref(), false)?;
        let mut snapshot = d.storage()?.snapshot(q.revision.as_deref())?;
        let content = snapshot.files.remove(&path).ok_or_else(|| DriveError::NotFound(path.clone()))?;
        Ok(json!({ "revision": snapshot.revision, "path": path, "content": content }))
    })
    .await
}

async fn history(State(state): State<Arc<AppState>>, Extension(user): Extension<AuthUser>, Query(q): Query<DriveQuery>) -> Response {
    run(state, user, move |ctx| {
        let (_, d) = open(ctx, q.drive.as_deref(), false)?;
        let commits = d.storage()?.history(q.path.as_deref(), q.limit.unwrap_or(25))?;
        Ok(json!({ "commits": commits }))
    })
    .await
}

async fn diff(State(state): State<Arc<AppState>>, Extension(user): Extension<AuthUser>, Query(q): Query<DriveQuery>) -> Response {
    run(state, user, move |ctx| {
        let (Some(from), Some(to)) = (q.from.clone(), q.to.clone()) else {
            return Err(ServiceError::Provenance("from and to are required".into()));
        };
        let (_, d) = open(ctx, q.drive.as_deref(), false)?;
        let patch = d.storage()?.diff(&from, &to, q.path.as_deref())?;
        Ok(json!({ "from": from, "to": to, "path": q.path, "diff": patch }))
    })
    .await
}

#[derive(Deserialize)]
struct WriteBody {
    drive: Option<String>,
    expected_revision: String,
    #[serde(default)]
    message: Option<String>,
    operations: Vec<Operation>,
}

async fn write(State(state): State<Arc<AppState>>, Extension(user): Extension<AuthUser>, Json(b): Json<WriteBody>) -> Response {
    run(state, user, move |ctx| {
        let (_, d) = open(ctx, b.drive.as_deref(), true)?;
        let message = b.message.as_deref().map(str::trim).filter(|m| !m.is_empty() && m.len() <= 200 && !m.contains('\n')).unwrap_or("Edit memory");
        let r = scopes::apply_for(&ctx.0.db, &ctx.1.user_id, &d, &b.expected_revision, &b.operations, message)?;
        Ok(json!({ "revision": r.revision, "changed": r.changed }))
    })
    .await
}

#[derive(Deserialize)]
struct RememberBody {
    drive: Option<String>,
    text: String,
    source: Option<String>,
    session: Option<String>,
    memory_type: Option<String>,
    path: Option<String>,
}

async fn remember(State(state): State<Arc<AppState>>, Extension(user): Extension<AuthUser>, Json(b): Json<RememberBody>) -> Response {
    run(state, user, move |ctx| {
        let (_, d) = open(ctx, b.drive.as_deref(), true)?;
        if let Some(p) = &b.path {
            crate::memory_drive::validate_path(p)?;
        }
        if d.kind == "personal" {
            let fact = crate::memory_drive_writer::NewFact {
                text: b.text.clone(),
                memory_type: b.memory_type.clone(),
                session: b.session.clone(),
                source: b.source.clone(),
                path: b.path.clone(),
                ..Default::default()
            };
            let out = crate::memory_drive_writer::commit_facts(&ctx.0.db, &ctx.1.user_id, &[fact], &[], "Remember")?
                .ok_or(ServiceError::NotFound)?;
            let Some(Some(fact_id)) = out.fact_ids.first().cloned() else {
                return Err(ServiceError::Provenance("Nothing saved: it is empty, already remembered, or looks like a credential.".into()));
            };
            let conn = ctx.0.db.connect()?;
            let (path, entry_id): (String, String) = conn.query_row(
                "SELECT file_path,entry_id FROM memory_drive_entries WHERE fact_id=?1",
                params![fact_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?;
            return Ok(json!({ "revision": out.revision, "fact_id": fact_id, "path": path, "entry_id": entry_id }));
        }
        // Shared drive: a plain spec entry, no personal index.
        let mut entry = Entry {
            id: crate::memory_drive_writer::new_entry_id(),
            text: b.text.split_whitespace().collect::<Vec<_>>().join(" "),
            source: b.source.clone().unwrap_or_else(|| match &b.session {
                Some(s) => format!("/?session={s}"),
                None => format!("allternit:drive/{}", d.id),
            }),
            added: chrono::Utc::now().format("%Y-%m-%d").to_string(),
            metadata: Default::default(),
        };
        if let Some(t) = &b.memory_type {
            entry.metadata.insert("memory_type".into(), t.clone());
        }
        entry.metadata.insert("author".into(), author(&ctx.1).replace([';', '[', ']', '\\'], ""));
        entry.render()?;
        let path = b.path.clone().unwrap_or_else(|| crate::memory_drive_writer::topic_for(b.memory_type.as_deref()).into());
        let head = d.storage()?.head()?.ok_or(DriveError::Uninitialized)?;
        let r = scopes::apply_for(&ctx.0.db, &ctx.1.user_id, &d, &head, &[Operation::UpsertEntry { path: path.clone(), entry: entry.clone() }], "Remember")?;
        Ok(json!({ "revision": r.revision, "path": path, "entry_id": entry.id }))
    })
    .await
}

async fn reindex(State(state): State<Arc<AppState>>, Extension(user): Extension<AuthUser>) -> Response {
    run(state, user, |ctx| {
        open(ctx, None, true)?;
        crate::memory_drive_writer::retry_pending(&ctx.0.db, &ctx.1.user_id);
        let d = service::reindex(&ctx.0.db, &ctx.1.user_id)?;
        Ok(json!({ "indexed_revision": d.indexed_revision, "index_dirty": d.dirty_revision.is_some() }))
    })
    .await
}

async fn health(State(state): State<Arc<AppState>>, Extension(user): Extension<AuthUser>) -> Response {
    run(state, user, |ctx| {
        let (_, d) = open(ctx, None, false)?;
        crate::memory_drive_writer::retry_pending(&ctx.0.db, &ctx.1.user_id);
        service::repair_index(&ctx.0.db, &ctx.1.user_id)?;
        let d = service::resolve(&ctx.0.db, &d.user_id)?;
        let pending = crate::memory_drive_writer::pending_count(&ctx.0.db.connect()?, &ctx.1.user_id)?;
        Ok(json!({
            "revision": d.storage()?.head()?, "indexed_revision": d.indexed_revision,
            "index_dirty": d.dirty_revision.is_some(), "imported_at": d.imported_at, "pending_writes": pending,
        }))
    })
    .await
}

#[derive(Default, Deserialize)]
struct ImportBody {
    #[serde(default)]
    apply: bool,
    expected_revision: Option<String>,
}

async fn import(State(state): State<Arc<AppState>>, Extension(user): Extension<AuthUser>, body: Option<Json<ImportBody>>) -> Response {
    let body = body.map(|Json(b)| b).unwrap_or_default();
    run(state, user, move |ctx| {
        let owner = &ctx.1.user_id;
        if !body.apply {
            // Dry run: no provisioning, no writes.
            return Ok(json!({ "dry_run": true, "plan": service::import_plan(&ctx.0.db, owner)? }));
        }
        open(ctx, None, true)?;
        let expected = body.expected_revision.ok_or_else(|| ServiceError::Provenance("apply requires expected_revision from drive info".into()))?;
        let r = service::import_apply(&ctx.0.db, owner, &expected)?;
        Ok(json!({ "dry_run": false, "revision": r.revision, "changed": r.changed }))
    })
    .await
}

// ─── Tokens ─────────────────────────────────────────────────────────────────

#[derive(Deserialize)]
struct MintBody {
    drive: Option<String>,
    label: Option<String>,
    access: Option<String>,
}

async fn list_tokens(State(state): State<Arc<AppState>>, Extension(user): Extension<AuthUser>, Query(q): Query<DriveQuery>) -> Response {
    run(state, user, move |ctx| {
        let (_, d) = open(ctx, q.drive.as_deref(), false)?;
        let conn = ctx.0.db.connect()?;
        let mut stmt = conn.prepare(
            "SELECT id,name,access,created_at,last_used_at FROM git_tokens WHERE user_id=?1 AND brain_id=?2 ORDER BY created_at DESC",
        )?;
        let tokens = stmt
            .query_map(params![ctx.1.user_id, d.brain_id], |r| {
                Ok(json!({
                    "id": r.get::<_, String>(0)?, "label": r.get::<_, Option<String>>(1)?, "access": r.get::<_, String>(2)?,
                    "created_at": r.get::<_, Option<String>>(3)?, "last_used_at": r.get::<_, Option<String>>(4)?,
                }))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(json!({ "tokens": tokens }))
    })
    .await
}

async fn mint_token(State(state): State<Arc<AppState>>, Extension(user): Extension<AuthUser>, headers: HeaderMap, Json(b): Json<MintBody>) -> Response {
    run(state, user, move |ctx| {
        let access = match b.access.as_deref().unwrap_or("read") {
            "read" => "read",
            "write" => "write",
            _ => return Err(ServiceError::Provenance("access must be read or write".into())),
        };
        let (_, d) = open(ctx, b.drive.as_deref(), access == "write")?;
        let label = b
            .label
            .as_deref()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .map(|l| l.chars().filter(|c| !c.is_control()).take(80).collect::<String>())
            .unwrap_or_else(|| format!("Memory Drive {access}"));
        let conn = ctx.0.db.connect()?;
        let (id, token) = crate::brain_routes::create_scoped_git_token(&conn, &ctx.1.user_id, Some(&label), &d.brain_id, access)?;
        Ok(json!({
            "id": id, "token": token, "username": "x-access-token", "access": access, "label": label,
            "clone_url": crate::brain_routes::clone_url_for(&headers, &d.brain_id),
            "note": "Copy this token now. It is not shown again.",
        }))
    })
    .await
}

async fn revoke_token(State(state): State<Arc<AppState>>, Extension(user): Extension<AuthUser>, Path(id): Path<String>) -> Response {
    run(state, user, move |ctx| {
        let n = ctx.0.db.connect()?.execute(
            "DELETE FROM git_tokens WHERE id=?1 AND user_id=?2 AND brain_id IS NOT NULL AND brain_id IN (SELECT brain_id FROM memory_drives)",
            params![id, ctx.1.user_id],
        )?;
        if n == 0 {
            return Err(ServiceError::NotFound);
        }
        Ok(json!({ "revoked": true }))
    })
    .await
}

// ─── Dreams ─────────────────────────────────────────────────────────────────

async fn get_settings(State(state): State<Arc<AppState>>, Extension(user): Extension<AuthUser>) -> Response {
    run(state, user, |ctx| {
        open(ctx, None, false)?;
        let conn = ctx.0.db.connect()?;
        Ok(json!({ "dreaming_enabled": dream::dreaming_enabled(&conn, &ctx.1.user_id)?, "timezone": dream::timezone(&conn, &ctx.1.user_id)?, "auto_manage": dream::auto_manage(&conn, &ctx.1.user_id)? }))
    })
    .await
}

#[derive(Deserialize)]
struct SettingsBody {
    dreaming_enabled: Option<bool>,
    timezone: Option<String>,
    auto_manage: Option<bool>,
}

async fn put_settings(State(state): State<Arc<AppState>>, Extension(user): Extension<AuthUser>, Json(b): Json<SettingsBody>) -> Response {
    run(state, user, move |ctx| {
        open(ctx, None, true)?;
        if let Some(on) = b.dreaming_enabled {
            dream::set_dreaming(&ctx.0.db, &ctx.1.user_id, on)?;
        }
        if let Some(on) = b.auto_manage {
            dream::set_auto_manage(&ctx.0.db, &ctx.1.user_id, on)?;
        }
        if let Some(tz) = b.timezone.as_deref().filter(|t| !t.is_empty()) {
            dream::set_timezone(&ctx.0.db, &ctx.1.user_id, tz)?;
        }
        let conn = ctx.0.db.connect()?;
        Ok(json!({ "dreaming_enabled": dream::dreaming_enabled(&conn, &ctx.1.user_id)?, "timezone": dream::timezone(&conn, &ctx.1.user_id)?, "auto_manage": dream::auto_manage(&conn, &ctx.1.user_id)? }))
    })
    .await
}

async fn list_dreams(State(state): State<Arc<AppState>>, Extension(user): Extension<AuthUser>, Query(q): Query<DriveQuery>) -> Response {
    run(state, user, move |ctx| Ok(json!({ "dreams": dream::list(&ctx.0.db, &ctx.1.user_id, q.limit.unwrap_or(30))? }))).await
}

async fn run_dream(State(state): State<Arc<AppState>>, Extension(user): Extension<AuthUser>) -> Response {
    if user.user_id.is_empty() {
        return err(StatusCode::UNAUTHORIZED, "Sign in to use your memory drive.");
    }
    let owner = user.user_id.clone();
    let db = state.db.clone();
    let fallback = state.config.brains_dir();
    let provisioned = tokio::task::spawn_blocking({
        let (db, owner) = (db.clone(), owner.clone());
        move || {
            let root = crate::memory_drive_writer::root_or(&db, &fallback)?;
            scopes::open(&db, &root, &owner, &DriveRef::personal(&owner), true)
        }
    })
    .await;
    match provisioned {
        Ok(Ok(_)) => {}
        Ok(Err(e)) => return error(e),
        Err(_) => return err(StatusCode::INTERNAL_SERVER_ERROR, "Memory request failed. Retry later."),
    }
    let tz = db.connect().ok().and_then(|c| dream::timezone(&c, &owner).ok().flatten());
    let now = chrono::Utc::now();
    let today = match tz.as_deref().and_then(|t| t.parse::<chrono_tz::Tz>().ok()) {
        Some(z) => now.with_timezone(&z).date_naive(),
        None => chrono::Local::now().date_naive(),
    };
    match dream::run(db.clone(), owner.clone(), today, dream::gizzi_completer(owner.clone())).await {
        Ok(Some(row)) => Json(row).into_response(),
        Ok(None) => {
            // Already ran today (or running): return today's row.
            let date = today.format("%Y-%m-%d").to_string();
            match dream::list(&db, &owner, 30) {
                Ok(rows) => match rows.into_iter().find(|r| r.date == date) {
                    Some(r) => Json(r).into_response(),
                    None => err(StatusCode::CONFLICT, "A Dream is already running. Try again in a few minutes."),
                },
                Err(e) => error(e),
            }
        }
        Err(e) => error(e),
    }
}

async fn undo_dream(State(state): State<Arc<AppState>>, Extension(user): Extension<AuthUser>, Path(id): Path<String>) -> Response {
    if user.user_id.is_empty() {
        return err(StatusCode::UNAUTHORIZED, "Sign in to use your memory drive.");
    }
    let db = state.db.clone();
    match tokio::task::spawn_blocking(move || dream::undo(&db, &user.user_id, &id)).await {
        Ok(Ok(row)) => Json(json!({ "undone": true, "revision": row.undo_revision, "dream": row })).into_response(),
        Ok(Err(UndoError::Conflict(paths))) => (
            StatusCode::CONFLICT,
            Json(json!({ "error": "Some lines this Dream changed were edited later. Undo them by hand in these files.", "conflicts": paths })),
        )
            .into_response(),
        Ok(Err(UndoError::NotUndoable(m))) => err(StatusCode::BAD_REQUEST, m),
        Ok(Err(UndoError::Service(e))) => error(e),
        Err(_) => err(StatusCode::INTERNAL_SERVER_ERROR, "Memory request failed. Retry later."),
    }
}

// ─── Questions board ────────────────────────────────────────────────────────

#[derive(Deserialize)]
struct QuestionBody {
    drive: Option<String>,
    text: Option<String>,
    source: Option<String>,
}

async fn list_questions(State(state): State<Arc<AppState>>, Extension(user): Extension<AuthUser>, Query(q): Query<DriveQuery>) -> Response {
    run(state, user, move |ctx| {
        let (_, d) = open(ctx, q.drive.as_deref(), false)?;
        let (revision, questions) = scopes::questions(&d)?;
        Ok(json!({ "revision": revision, "questions": questions }))
    })
    .await
}

fn text_of(b: &QuestionBody) -> service::Result<String> {
    b.text
        .as_deref()
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .map(str::to_string)
        .ok_or_else(|| ServiceError::Provenance("text is required".into()))
}

async fn ask_question(State(state): State<Arc<AppState>>, Extension(user): Extension<AuthUser>, Json(b): Json<QuestionBody>) -> Response {
    run(state, user, move |ctx| {
        let (_, d) = open(ctx, b.drive.as_deref(), true)?;
        let (revision, entry) = scopes::ask(&ctx.0.db, &ctx.1.user_id, &author(&ctx.1), &d, &text_of(&b)?, b.source.as_deref())?;
        Ok(json!({ "revision": revision, "question": entry }))
    })
    .await
}

async fn answer_question(State(state): State<Arc<AppState>>, Extension(user): Extension<AuthUser>, Path(id): Path<String>, Json(b): Json<QuestionBody>) -> Response {
    run(state, user, move |ctx| {
        let (_, d) = open(ctx, b.drive.as_deref(), true)?;
        let (revision, entry) = scopes::answer(&ctx.0.db, &ctx.1.user_id, &author(&ctx.1), &d, &id, &text_of(&b)?, b.source.as_deref())?;
        Ok(json!({ "revision": revision, "answer": entry }))
    })
    .await
}

async fn resolve_question(State(state): State<Arc<AppState>>, Extension(user): Extension<AuthUser>, Path(id): Path<String>, Json(b): Json<QuestionBody>) -> Response {
    run(state, user, move |ctx| {
        let (_, d) = open(ctx, b.drive.as_deref(), true)?;
        Ok(json!({ "revision": scopes::resolve(&ctx.0.db, &ctx.1.user_id, &d, &id)? }))
    })
    .await
}

#[derive(Deserialize)]
struct TextImportBody {
    text: String,
    from: String,
    #[serde(default)]
    apply: bool,
    /// Import only these previewed memories. All of them when absent.
    selected: Option<Vec<String>>,
}

/// Import memories pasted or uploaded from another assistant. Dry run
/// unless `apply` is true; apply is one commit.
async fn import_text(State(state): State<Arc<AppState>>, Extension(user): Extension<AuthUser>, Json(b): Json<TextImportBody>) -> Response {
    run(state, user, move |ctx| {
        if b.text.len() > 512 * 1024 {
            return Err(ServiceError::Provenance("That file is too large. Import up to 512 KB at a time.".into()));
        }
        open(ctx, None, b.apply)?;
        if !b.apply {
            let plan = crate::memory_drive_text_import::plan(&ctx.0.db, &ctx.1.user_id, &b.text, &b.from)?;
            return Ok(json!({ "dry_run": true, "plan": plan }));
        }
        let (revision, imported) =
            crate::memory_drive_text_import::apply(&ctx.0.db, &ctx.1.user_id, &b.text, &b.from, b.selected.as_deref())?;
        Ok(json!({ "dry_run": false, "revision": revision, "imported": imported }))
    })
    .await
}

fn agent_import_home() -> Result<std::path::PathBuf, ServiceError> {
    crate::memory_drive_agent_import::home().ok_or_else(|| ServiceError::Provenance("This computer has no home folder to read.".into()))
}

/// Agents on this computer (Claude Code, Codex, Hermes, OpenClaw) whose
/// memory files can be imported, with counts.
async fn list_agent_imports(State(state): State<Arc<AppState>>, Extension(user): Extension<AuthUser>) -> Response {
    run(state, user, move |ctx| {
        open(ctx, None, false)?;
        Ok(json!({ "sources": crate::memory_drive_agent_import::detect(&agent_import_home()?) }))
    })
    .await
}

#[derive(Deserialize)]
struct AgentImportBody {
    source: String,
    #[serde(default)]
    apply: bool,
    selected: Option<Vec<String>>,
}

/// Import another agent's memory files from this computer. Dry run unless
/// `apply` is true; apply is one commit.
async fn import_agents(State(state): State<Arc<AppState>>, Extension(user): Extension<AuthUser>, Json(b): Json<AgentImportBody>) -> Response {
    run(state, user, move |ctx| {
        open(ctx, None, b.apply)?;
        let home = agent_import_home()?;
        if !b.apply {
            let plan = crate::memory_drive_agent_import::plan(&ctx.0.db, &ctx.1.user_id, &home, &b.source)?;
            return Ok(json!({ "dry_run": true, "plan": plan }));
        }
        let (revision, imported) =
            crate::memory_drive_agent_import::apply(&ctx.0.db, &ctx.1.user_id, &home, &b.source, b.selected.as_deref())?;
        Ok(json!({ "dry_run": false, "revision": revision, "imported": imported }))
    })
    .await
}

#[derive(Deserialize)]
struct PurgeBody {
    drive: Option<String>,
    expected_revision: String,
    entry_ids: Vec<String>,
    /// Must be exactly "delete forever".
    confirm: String,
}

/// Permanently delete entries from the drive and its whole history.
async fn purge(State(state): State<Arc<AppState>>, Extension(user): Extension<AuthUser>, Json(b): Json<PurgeBody>) -> Response {
    run(state, user, move |ctx| {
        if b.confirm != "delete forever" {
            return Err(ServiceError::Provenance("Confirm with \"delete forever\" to remove memories from history.".into()));
        }
        if b.entry_ids.is_empty() || b.entry_ids.len() > 200 {
            return Err(ServiceError::Provenance("Choose 1 to 200 memories to delete.".into()));
        }
        let (_, d) = open(ctx, b.drive.as_deref(), true)?;
        let revision = scopes::purge(&ctx.0.db, &ctx.1.user_id, &d, &b.expected_revision, &b.entry_ids)?;
        Ok(json!({ "revision": revision, "purged": b.entry_ids.len() }))
    })
    .await
}

// ─── One entry: edit in place / forget ─────────────────────────────────────

#[derive(Default, Deserialize)]
pub(crate) struct EntryEdit {
    text: Option<String>,
    #[serde(rename = "type")]
    memory_type: Option<String>,
    topic: Option<String>,
    /// The entry version the caller read: first 12 hex of SHA-256 of its stored line.
    if_version: Option<String>,
}

#[derive(Default, Deserialize)]
struct EntryDriveQuery {
    drive: Option<String>,
}

/// Version of one entry (see "Versions and conflict copies" in the docs).
pub(crate) fn entry_version(entry: &Entry) -> service::Result<String> {
    use sha2::{Digest, Sha256};
    let line = entry.render()?;
    Ok(hex::encode(Sha256::digest(line.as_bytes()))[..12].to_string())
}

fn find_entry(drive: &DriveRecord, id: &str) -> service::Result<(String, String, Entry)> {
    crate::memory_drive::validate_identifier(id, "entry id")?;
    let head = drive.storage()?.head()?.ok_or(DriveError::Uninitialized)?;
    let snapshot = drive.storage()?.snapshot(Some(&head))?;
    let (path, entry) = service::entries(&snapshot)?.into_iter().find(|(_, e)| e.id == id).ok_or(ServiceError::NotFound)?;
    Ok((head, path, entry))
}

/// One activity row for a single-entry edit or forget: the entry id and topic
/// file only, never the memory text. Best effort, like every activity row.
fn log_entry_change(db: &crate::db::DbHandle, user: &str, kind: &'static str, title: &str, id: &str, path: &str, revision: &str) {
    crate::memory_activity::record_db(
        db,
        user,
        crate::memory_activity::Activity {
            kind,
            title: title.to_string(),
            extra: Some(json!({ "entry_id": id, "topic": path.strip_suffix(".md").unwrap_or(path), "path": path, "revision": revision })),
            ..Default::default()
        },
    );
}

/// Rewrite one entry in place by id. 404 when missing, 409 when `if_version` is stale.
pub(crate) fn edit_entry(db: &crate::db::DbHandle, user: &str, drive: &DriveRecord, id: &str, edit: &EntryEdit) -> service::Result<Value> {
    for attempt in 0..=4 {
        let (head, path, mut entry) = find_entry(drive, id)?;
        let current = entry_version(&entry)?;
        if let Some(v) = &edit.if_version {
            if v != &current {
                return Err(ServiceError::Drive(DriveError::Conflict { expected: Some(v.clone()), actual: Some(current) }));
            }
        }
        let mut new_path = path.clone();
        if let Some(t) = &edit.text {
            let text = t.split_whitespace().collect::<Vec<_>>().join(" ");
            if text.is_empty() {
                return Err(ServiceError::Provenance("Memory text cannot be empty.".into()));
            }
            entry.text = text;
        }
        if let Some(t) = &edit.memory_type {
            entry.metadata.insert("memory_type".into(), t.clone());
        }
        if let Some(topic) = &edit.topic {
            let file = if topic.ends_with(".md") { topic.clone() } else { format!("{topic}.md") };
            crate::memory_drive::validate_path(&file)?;
            new_path = file;
        }
        let op = Operation::UpsertEntry { path: new_path.clone(), entry: entry.clone() };
        match scopes::apply_for(db, user, drive, &head, &[op], "Edit memory") {
            Ok(r) => {
                log_entry_change(db, user, "saved", "Edited a memory", id, &new_path, &r.revision);
                return Ok(json!({ "revision": r.revision, "entry_id": entry.id, "path": new_path, "version": entry_version(&entry)? }));
            }
            Err(ServiceError::Drive(DriveError::Conflict { .. })) if attempt < 4 => continue,
            Err(e) => return Err(e),
        }
    }
    Err(ServiceError::NotFound)
}

/// Forget one entry by id. History is kept (use purge to erase it).
pub(crate) fn forget_entry(db: &crate::db::DbHandle, user: &str, drive: &DriveRecord, id: &str) -> service::Result<Value> {
    for attempt in 0..=4 {
        let (head, path, _) = find_entry(drive, id)?;
        match scopes::apply_for(db, user, drive, &head, &[Operation::DeleteEntry { id: id.to_string() }], "Forget memory") {
            Ok(r) => {
                log_entry_change(db, user, "forgot", "Forgot a memory", id, &path, &r.revision);
                return Ok(json!({ "revision": r.revision, "entry_id": id, "forgotten": true }));
            }
            Err(ServiceError::Drive(DriveError::Conflict { .. })) if attempt < 4 => continue,
            Err(e) => return Err(e),
        }
    }
    Err(ServiceError::NotFound)
}

async fn edit_entry_route(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    Path(id): Path<String>,
    Query(q): Query<EntryDriveQuery>,
    Json(b): Json<EntryEdit>,
) -> Response {
    run(state, user, move |ctx| {
        let (_, d) = open(ctx, q.drive.as_deref(), true)?;
        edit_entry(&ctx.0.db, &ctx.1.user_id, &d, &id, &b)
    })
    .await
}

async fn forget_entry_route(State(state): State<Arc<AppState>>, Extension(user): Extension<AuthUser>, Path(id): Path<String>, Query(q): Query<EntryDriveQuery>) -> Response {
    run(state, user, move |ctx| {
        let (_, d) = open(ctx, q.drive.as_deref(), true)?;
        forget_entry(&ctx.0.db, &ctx.1.user_id, &d, &id)
    })
    .await
}

/// Sync state with the owner's other computers (personal drive).
async fn list_peers(State(state): State<Arc<AppState>>, Extension(user): Extension<AuthUser>) -> Response {
    run(state, user, |ctx| {
        let (_, d) = open(ctx, None, false)?;
        let conn = ctx.0.db.connect()?;
        let mut st = conn.prepare(
            "SELECT peer_id,peer_name,local_revision,peer_revision,last_sync_at,last_error FROM memory_drive_peers WHERE drive_id=?1 ORDER BY peer_id",
        )?;
        let peers = st
            .query_map(params![d.id], |r| {
                Ok(json!({ "peer_id": r.get::<_, String>(0)?, "peer_name": r.get::<_, Option<String>>(1)?,
                    "local_revision": r.get::<_, Option<String>>(2)?, "peer_revision": r.get::<_, Option<String>>(3)?,
                    "last_sync_at": r.get::<_, Option<String>>(4)?, "last_error": r.get::<_, Option<String>>(5)? }))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(json!({ "peers": peers }))
    })
    .await
}

#[derive(Deserialize)]
struct PeerBody {
    peer_name: Option<String>,
    local_revision: Option<String>,
    peer_revision: Option<String>,
    last_error: Option<String>,
}

async fn save_peer(State(state): State<Arc<AppState>>, Extension(user): Extension<AuthUser>, Path(peer_id): Path<String>, Json(b): Json<PeerBody>) -> Response {
    run(state, user, move |ctx| {
        if peer_id.is_empty() || peer_id.len() > 128 || !peer_id.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_') {
            return Err(ServiceError::Provenance("invalid computer id".into()));
        }
        for rev in [&b.local_revision, &b.peer_revision].into_iter().flatten() {
            crate::memory_drive::validate_oid(rev)?;
        }
        let (_, d) = open(ctx, None, true)?;
        let name: Option<String> = b.peer_name.as_deref().map(|n| n.chars().filter(|c| !c.is_control()).take(80).collect());
        let err: Option<String> = b.last_error.as_deref().map(|n| n.chars().filter(|c| !c.is_control()).take(300).collect());
        let synced = b.last_error.is_none() && b.local_revision.is_some() && b.peer_revision.is_some();
        ctx.0.db.connect()?.execute(
            "INSERT INTO memory_drive_peers(drive_id,peer_id,peer_name,local_revision,peer_revision,last_sync_at,last_error)
             VALUES(?1,?2,?3,?4,?5,CASE WHEN ?7 THEN CURRENT_TIMESTAMP END,?6)
             ON CONFLICT(drive_id,peer_id) DO UPDATE SET peer_name=COALESCE(excluded.peer_name,peer_name),
               local_revision=CASE WHEN ?7 THEN excluded.local_revision ELSE local_revision END,
               peer_revision=CASE WHEN ?7 THEN excluded.peer_revision ELSE peer_revision END,
               last_sync_at=CASE WHEN ?7 THEN CURRENT_TIMESTAMP ELSE last_sync_at END,
               last_error=excluded.last_error",
            params![d.id, peer_id, name, b.local_revision, b.peer_revision, err, synced],
        )?;
        Ok(json!({ "saved": true }))
    })
    .await
}

/// The model that reads exported chats, and the request limits.
async fn find_memories_info(State(state): State<Arc<AppState>>, Extension(user): Extension<AuthUser>) -> Response {
    use crate::memory_drive_chat_import as chats;
    run(state, user, move |ctx| {
        open(ctx, None, false)?;
        // null = no brain chosen yet; finding memories answers 409 no_brain.
        let model = crate::memory_extraction::extraction_model().map(|(provider, model)| format!("{provider}/{model}"));
        Ok(json!({
            "model": model,
            "max_conversations": chats::MAX_CONVERSATIONS,
            "max_conversation_chars": chats::MAX_CONVERSATION_CHARS,
            "max_batch_chars": chats::MAX_BATCH_CHARS,
        }))
    })
    .await
}

#[derive(Deserialize)]
struct FindMemoriesBody {
    from: String,
    conversations: Vec<crate::memory_drive_chat_import::Conversation>,
}

fn find_memories_slots() -> &'static tokio::sync::Semaphore {
    static SLOTS: std::sync::OnceLock<tokio::sync::Semaphore> = std::sync::OnceLock::new();
    SLOTS.get_or_init(|| tokio::sync::Semaphore::new(2))
}

/// Read a few exported conversations with the memory model and return the
/// facts found, each tied to its conversation. Saves nothing.
async fn find_memories(State(state): State<Arc<AppState>>, Extension(user): Extension<AuthUser>, Json(b): Json<FindMemoriesBody>) -> Response {
    use crate::memory_drive_chat_import as chats;
    if user.user_id.is_empty() {
        return err(StatusCode::UNAUTHORIZED, "Sign in to use your memory drive.");
    }
    if let Err(e) = crate::memory_drive_text_import::scheme(&b.from).and_then(|_| chats::validate(&b.conversations)) {
        return error(e);
    }
    let owner = user.user_id.clone();
    let (db, fallback) = (state.db.clone(), state.config.brains_dir());
    let provisioned = tokio::task::spawn_blocking({
        let (db, owner) = (db.clone(), owner.clone());
        move || {
            let root = crate::memory_drive_writer::root_or(&db, &fallback)?;
            scopes::open(&db, &root, &owner, &DriveRef::personal(&owner), true)
        }
    })
    .await;
    match provisioned {
        Ok(Ok(_)) => {}
        Ok(Err(e)) => return error(e),
        Err(_) => return err(StatusCode::INTERNAL_SERVER_ERROR, "Memory request failed. Retry later."),
    }
    let _slot = find_memories_slots().acquire().await;
    let Some(model) = crate::memory_extraction::extraction_model() else {
        return crate::config::no_brain_error().into_response();
    };
    let reply = crate::usage_ledger::scope(
        crate::usage_ledger::LedgerCtx::surface("memory").tenant(None, Some(&owner)),
        crate::gizzi_completion::complete_ephemeral_structured(
            &chats::build_prompt(&b.conversations),
            Some(chats::SYSTEM_PROMPT),
            Some(&model),
            &chats::reply_schema(),
        ),
    )
    .await;
    match reply.as_deref().and_then(|r| chats::parse_reply(r, &b.conversations)) {
        Some(memories) => Json(json!({ "memories": memories })).into_response(),
        None => err(
            StatusCode::SERVICE_UNAVAILABLE,
            "The memory model didn't answer. Check that a model is set up on the computer that holds your drive, then try again.",
        ),
    }
}

#[derive(Deserialize)]
struct ChatImportBody {
    from: String,
    found: Vec<crate::memory_drive_chat_import::Found>,
    #[serde(default)]
    apply: bool,
    selected: Option<Vec<String>>,
}

/// Preview or import facts found in exported chats. Dry run unless `apply`.
async fn import_chats(State(state): State<Arc<AppState>>, Extension(user): Extension<AuthUser>, Json(b): Json<ChatImportBody>) -> Response {
    use crate::memory_drive_chat_import as chats;
    run(state, user, move |ctx| {
        open(ctx, None, b.apply)?;
        if !b.apply {
            return Ok(json!({ "dry_run": true, "plan": chats::plan(&ctx.0.db, &ctx.1.user_id, &b.from, b.found)? }));
        }
        let (revision, imported) = chats::apply(&ctx.0.db, &ctx.1.user_id, &b.from, b.found, b.selected.as_deref())?;
        Ok(json!({ "dry_run": false, "revision": revision, "imported": imported }))
    })
    .await
}

/// Where memories come from: the capture switches and how many memories each
/// labelled source added to the personal drive.
async fn get_capture(State(state): State<Arc<AppState>>, Extension(user): Extension<AuthUser>) -> Response {
    run(state, user, move |ctx| {
        open(ctx, None, false)?;
        let conn = ctx.0.db.connect()?;
        Ok(json!({
            "settings": crate::memory_capture::settings(&conn, &ctx.1.user_id),
            "counts": crate::memory_capture::counts(&conn, &ctx.1.user_id)?,
            "agents": crate::memory_drive_agent_import::home().map(|h| crate::memory_drive_agent_import::detect(&h)).unwrap_or_default(),
            // Channel capture only counts messages from a verified owner identity.
            "verified_channels": crate::memory_capture::verified_channels(&conn, &ctx.1.user_id),
            // The last read of each assistant login (Read now / every 6 h).
            "vendor_reads": crate::vendor_memory::last_reads(&conn, &ctx.1.user_id),
        }))
    })
    .await
}

#[derive(Deserialize)]
struct CaptureBody {
    channels: Option<bool>,
    gizzi: Option<bool>,
    agent_folders: Option<bool>,
    vendors: Option<bool>,
}

/// Change capture switches. Turning on agent folders imports what's new right away.
async fn put_capture(State(state): State<Arc<AppState>>, Extension(user): Extension<AuthUser>, Json(b): Json<CaptureBody>) -> Response {
    run(state, user, move |ctx| {
        open(ctx, None, true)?;
        let conn = ctx.0.db.connect()?;
        let before = crate::memory_capture::settings(&conn, &ctx.1.user_id);
        let after = crate::memory_capture::Settings {
            channels: b.channels.unwrap_or(before.channels),
            gizzi: b.gizzi.unwrap_or(before.gizzi),
            agent_folders: b.agent_folders.unwrap_or(before.agent_folders),
            vendors: b.vendors.unwrap_or(before.vendors),
        };
        crate::memory_capture::save(&conn, &ctx.1.user_id, &after)?;
        drop(conn);
        let imported = match (before.agent_folders, after.agent_folders, crate::memory_drive_agent_import::home()) {
            (false, true, Some(home)) => crate::memory_capture::sync_agent_folders(&ctx.0.db, &ctx.1.user_id, &home),
            _ => 0,
        };
        Ok(json!({ "settings": after, "imported": imported }))
    })
    .await
}

#[derive(Deserialize)]
struct CaptureTurnBody {
    /// Only "gizzi" today; channels are captured where they arrive.
    source: String,
    /// Provenance label, e.g. `gizzi:session/abc`.
    label: String,
    /// Missing (older clients) or `user`; `assistant` and `tool` rows are
    /// recorded only for people who turned Allternit Sleep on.
    #[serde(default)]
    role: Option<String>,
    #[serde(default)]
    text: String,
    /// Tool rows: the tool's name, its input (JSON text) and its output.
    #[serde(default)]
    tool_name: Option<String>,
    #[serde(default)]
    tool_input: Option<String>,
    #[serde(default)]
    tool_output: Option<String>,
    /// Stable id of the turn from the client (message uuid). Accepted and
    /// reserved: rows repeated within ten minutes are dropped by content.
    #[serde(default)]
    #[allow(dead_code)]
    turn_id: Option<String>,
}

/// Record a turn the person typed somewhere Allternit doesn't see directly
/// (the Gizzi CLI), so the nightly Dream can learn from it. No extraction:
/// Gizzi saves memories itself.
async fn capture_turn(State(state): State<Arc<AppState>>, Extension(user): Extension<AuthUser>, Json(b): Json<CaptureTurnBody>) -> Response {
    run(state, user, move |ctx| {
        if b.source != "gizzi" || !b.label.starts_with("gizzi:") {
            return Err(ServiceError::Provenance("source must be gizzi with a gizzi: label".into()));
        }
        open(ctx, None, true)?;
        let Some(role) = crate::memory_capture::Role::parse(b.role.as_deref()) else {
            return Err(ServiceError::Provenance("role must be user, assistant or tool".into()));
        };
        let r = crate::memory_capture::record_row(
            &ctx.0.db,
            &ctx.1.user_id,
            crate::memory_capture::Source::Gizzi,
            &b.label,
            role,
            &b.text,
            b.tool_name.as_deref(),
            b.tool_input.as_deref().unwrap_or(""),
            b.tool_output.as_deref().unwrap_or(""),
        )?;
        Ok(match r {
            crate::memory_capture::Capture::Recorded(_) => json!({ "recorded": true }),
            crate::memory_capture::Capture::Skipped(why) => json!({ "recorded": false, "reason": why }),
        })
    })
    .await
}

#[derive(Deserialize)]
struct ForgetSourceBody {
    scheme: String,
}

/// Remove every memory that came from one source (as one change; the lines
/// stay in the drive's history).
async fn forget_source(State(state): State<Arc<AppState>>, Extension(user): Extension<AuthUser>, Json(b): Json<ForgetSourceBody>) -> Response {
    run(state, user, move |ctx| {
        open(ctx, None, true)?;
        let (revision, removed) = crate::memory_capture::forget_source(&ctx.0.db, &ctx.1.user_id, &b.scheme)?;
        Ok(json!({ "revision": revision, "removed": removed, "more": removed >= crate::memory_capture::MAX_FORGET }))
    })
    .await
}

/// "Read now": read every eligible assistant login of the caller and
/// return what each read did. Read-only on the logins.
async fn run_vendor_reads(State(state): State<Arc<AppState>>, Extension(user): Extension<AuthUser>) -> Response {
    if user.user_id.is_empty() {
        return err(StatusCode::UNAUTHORIZED, "Sign in to use your memory drive.");
    }
    let opened = {
        let (state, user) = (state.clone(), user.clone());
        tokio::task::spawn_blocking(move || open(&(state, user), None, true).map(|_| ())).await
    };
    match opened {
        Ok(Ok(())) => {}
        Ok(Err(e)) => return error(e),
        Err(_) => return err(StatusCode::INTERNAL_SERVER_ERROR, "Memory request failed. Retry later."),
    }
    let _slot = find_memories_slots().acquire().await;
    let reads = crate::vendor_memory::run_owner(&state, &user.user_id).await;
    Json(json!({ "reads": reads })).into_response()
}

#[derive(Deserialize)]
struct ActivityQuery {
    after: Option<i64>,
    before: Option<i64>,
    session: Option<String>,
    run: Option<String>,
    kind: Option<String>,
    limit: Option<i64>,
}

/// What touched this person's memory: saves, recalls, forgets, imports,
/// Dream steps and vendor reads. `after` follows new rows (oldest first);
/// otherwise newest first, paged with `before`.
async fn list_activity(State(state): State<Arc<AppState>>, Extension(user): Extension<AuthUser>, Query(q): Query<ActivityQuery>) -> Response {
    run(state, user, move |ctx| {
        open(ctx, None, false)?;
        let conn = ctx.0.db.connect()?;
        let f = crate::memory_activity::Filter { after: q.after, before: q.before, session: q.session, run: q.run, kind: q.kind, limit: q.limit };
        let items = crate::memory_activity::list(&conn, &ctx.1.user_id, &f)?;
        let cursor = items.iter().map(|r| r.id).max().or(q.after);
        Ok(json!({ "items": items, "cursor": cursor }))
    })
    .await
}

#[derive(Deserialize)]
struct ReportActivityBody {
    kind: String,
    title: String,
    #[serde(default)]
    items: Vec<ReportedItem>,
    source: Option<String>,
    session: Option<String>,
}

#[derive(Deserialize)]
struct ReportedItem {
    text: String,
    #[serde(default)]
    source: String,
}

/// An agent working on the person's own drive (Gizzi's memory_recall and
/// memory_write) reports what it did. Only recall, save and forget.
async fn report_activity(State(state): State<Arc<AppState>>, Extension(user): Extension<AuthUser>, Json(b): Json<ReportActivityBody>) -> Response {
    run(state, user, move |ctx| {
        if !crate::memory_activity::AGENT_KINDS.contains(&b.kind.as_str()) {
            return Err(ServiceError::Provenance("kind must be saved, recalled or forgot".into()));
        }
        if b.title.trim().is_empty() || b.items.len() > 50 {
            return Err(ServiceError::Provenance("Give a title and at most 50 items.".into()));
        }
        if let Some(src) = &b.source {
            crate::memory_drive::validate_source(src).map_err(|_| ServiceError::Provenance("source must be a scheme:value label".into()))?;
        }
        open(ctx, None, false)?;
        let conn = ctx.0.db.connect()?;
        let id = crate::memory_activity::record(
            &conn,
            &ctx.1.user_id,
            crate::memory_activity::Activity {
                kind: crate::memory_activity::AGENT_KINDS.iter().find(|k| **k == b.kind).copied().unwrap_or("recalled"),
                title: b.title,
                items: b.items.into_iter().map(|i| (i.text, i.source)).collect(),
                extra: None,
                source: b.source,
                session: b.session.filter(|s| !s.is_empty() && s.len() <= 128),
                run: None,
            },
        );
        Ok(json!({ "recorded": id.is_some(), "id": id }))
    })
    .await
}

fn ledger_err(e: crate::ledger_repo::LedgerRepoError) -> ServiceError {
    ServiceError::Provenance(e.to_string())
}

/// The ledger: its files, recent history and what each change touched.
async fn ledger_info(State(state): State<Arc<AppState>>, Extension(user): Extension<AuthUser>) -> Response {
    run(state, user, move |ctx| {
        open(ctx, None, false)?;
        let repo = crate::ledger::repo_for(&ctx.0.db, &ctx.1.user_id)?;
        let history: Vec<Value> = repo
            .history(20)
            .map_err(ledger_err)?
            .into_iter()
            .map(|c| {
                let changed = repo.changed(&c.revision).unwrap_or_default();
                json!({ "revision": c.revision, "timestamp": c.timestamp, "message": c.message, "changed": changed.len(), "paths": changed.into_iter().take(20).collect::<Vec<_>>() })
            })
            .collect();
        Ok(json!({ "revision": repo.head(), "files": repo.files(None).map_err(ledger_err)?, "history": history }))
    })
    .await
}

#[derive(Deserialize)]
struct LedgerFileQuery {
    path: String,
    revision: Option<String>,
}

async fn ledger_file(State(state): State<Arc<AppState>>, Extension(user): Extension<AuthUser>, Query(q): Query<LedgerFileQuery>) -> Response {
    run(state, user, move |ctx| {
        open(ctx, None, false)?;
        if let Some(r) = q.revision.as_deref() {
            crate::memory_drive::validate_oid(r).map_err(|e| ServiceError::Provenance(e.to_string()))?;
        }
        let repo = crate::ledger::repo_for(&ctx.0.db, &ctx.1.user_id)?;
        let bytes = repo.read(&q.path, q.revision.as_deref()).map_err(ledger_err)?.ok_or(ServiceError::NotFound)?;
        Ok(json!({ "path": q.path, "content": String::from_utf8_lossy(&bytes) }))
    })
    .await
}

/// Save a snapshot now (it also runs every hour).
async fn ledger_snapshot(State(state): State<Arc<AppState>>, Extension(user): Extension<AuthUser>) -> Response {
    run(state, user, move |ctx| {
        open(ctx, None, true)?;
        let revision = crate::ledger::snapshot(&ctx.0.db, &ctx.1.user_id, "Save ledger")?;
        Ok(json!({ "changed": revision.is_some(), "revision": revision }))
    })
    .await
}

/// The ledger as a zip (`ledger/…`), latest or at `revision`.
async fn ledger_download(State(state): State<Arc<AppState>>, Extension(user): Extension<AuthUser>, Query(q): Query<DriveQuery>) -> Response {
    if user.user_id.is_empty() {
        return err(StatusCode::UNAUTHORIZED, "Sign in to use your memory drive.");
    }
    let rev = q.revision.clone();
    let result = tokio::task::spawn_blocking(move || -> service::Result<Option<Vec<u8>>> {
        if let Some(r) = rev.as_deref() {
            crate::memory_drive::validate_oid(r).map_err(|e| ServiceError::Provenance(e.to_string()))?;
        }
        let repo = crate::ledger::repo_for(&state.db, &user.user_id)?;
        if repo.head().is_none() {
            crate::ledger::snapshot(&state.db, &user.user_id, "Save ledger")?;
        }
        repo.zip(rev.as_deref()).map_err(ledger_err)
    })
    .await;
    match result {
        Ok(Ok(Some(bytes))) => (
            StatusCode::OK,
            [
                (axum::http::header::CONTENT_TYPE, "application/zip"),
                (axum::http::header::CONTENT_DISPOSITION, "attachment; filename=\"allternit-ledger.zip\""),
            ],
            bytes,
        )
            .into_response(),
        Ok(Ok(None)) => err(StatusCode::NOT_FOUND, "Your ledger is empty."),
        Ok(Err(e)) => error(e),
        Err(_) => err(StatusCode::INTERNAL_SERVER_ERROR, "Memory request failed. Retry later."),
    }
}

/// Where copies of the drive and ledger are kept (the token is never returned).
async fn get_copies(State(state): State<Arc<AppState>>, Extension(user): Extension<AuthUser>) -> Response {
    run(state, user, move |ctx| {
        open(ctx, None, false)?;
        Ok(crate::memory_copies::load(&ctx.0.db.connect()?, &ctx.1.user_id).public())
    })
    .await
}

#[derive(Deserialize)]
struct CopiesBody {
    /// A folder path; "" stops the folder copy.
    folder_path: Option<String>,
    /// An HTTPS git remote; "" stops the git copy.
    git_url: Option<String>,
    /// A new access token; "" removes the saved one; absent keeps it.
    git_token: Option<String>,
}

/// Change where copies go, then copy once right away.
async fn put_copies(State(state): State<Arc<AppState>>, Extension(user): Extension<AuthUser>, Json(b): Json<CopiesBody>) -> Response {
    use crate::memory_copies as copies;
    run(state, user, move |ctx| {
        open(ctx, None, true)?;
        let conn = ctx.0.db.connect()?;
        let mut c = copies::load(&conn, &ctx.1.user_id);
        if let Some(path) = b.folder_path {
            c.folder = if path.trim().is_empty() {
                None
            } else {
                let p = copies::check_folder(&path)?;
                Some(copies::FolderCopy { path: p.to_string_lossy().into_owned(), status: Default::default() })
            };
        }
        if let Some(url) = b.git_url {
            c.git = if url.trim().is_empty() {
                None
            } else {
                let url = copies::check_remote(&url)?;
                // Same repository: keep the token and what was last pushed, so
                // changes made there since still come back instead of being overwritten.
                let same = c.git.as_ref().filter(|g| g.url == url);
                Some(copies::GitCopy {
                    url: url.clone(),
                    token: same.map(|g| g.token.clone()).unwrap_or_default(),
                    last_memory: same.and_then(|g| g.last_memory.clone()),
                    last_ledger: same.and_then(|g| g.last_ledger.clone()),
                    ..Default::default()
                })
            };
        }
        if let (Some(token), Some(g)) = (b.git_token, c.git.as_mut()) {
            g.token = copies::seal_token(token.trim())?;
        }
        copies::store(&conn, &ctx.1.user_id, &c)?;
        drop(conn);
        crate::ledger::snapshot(&ctx.0.db, &ctx.1.user_id, "Save ledger")?;
        Ok(copies::run(&ctx.0.db, &ctx.1.user_id)?.public())
    })
    .await
}

/// Copy now (it also happens every hour).
async fn run_copies(State(state): State<Arc<AppState>>, Extension(user): Extension<AuthUser>) -> Response {
    run(state, user, move |ctx| {
        open(ctx, None, true)?;
        crate::ledger::snapshot(&ctx.0.db, &ctx.1.user_id, "Save ledger")?;
        Ok(crate::memory_copies::run(&ctx.0.db, &ctx.1.user_id)?.public())
    })
    .await
}

#[derive(Deserialize)]
struct LedgerRestoreBody {
    /// Ledger-relative path → text, as read from the zip or a copy.
    files: std::collections::BTreeMap<String, String>,
    #[serde(default)]
    apply: bool,
}

/// Preview or restore a ledger into this account on this computer.
async fn ledger_restore(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    credential: Option<Extension<crate::enterprise_auth::CredentialContext>>,
    headers: HeaderMap,
    Json(b): Json<LedgerRestoreBody>,
) -> Response {
    let by_person = b.apply && crate::autonomy::by_person(&state, &headers, credential.is_some(), &user.user_id).await;
    run(state, user, move |ctx| {
        open(ctx, None, b.apply)?;
        let plan = crate::ledger_restore::restore_for(&ctx.0.db, &ctx.1.user_id, &b.files, b.apply, by_person)?;
        if b.apply {
            // The ledger shows what's here now.
            let _ = crate::ledger::snapshot(&ctx.0.db, &ctx.1.user_id, "Restore from a ledger");
        }
        Ok(json!({ "dry_run": !b.apply, "plan": plan }))
    })
    .await
}

#[derive(Deserialize)]
struct LedgerEditBody {
    path: String,
    content: String,
}

/// Edit a ledger file: the bot, routine, workflow or file it describes
/// changes, then the ledger records the change.
async fn ledger_edit(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    credential: Option<Extension<crate::enterprise_auth::CredentialContext>>,
    headers: HeaderMap,
    Json(b): Json<LedgerEditBody>,
) -> Response {
    let by_person = crate::ledger_edit::edits_a_bot(&b.path)
        && crate::autonomy::by_person(&state, &headers, credential.is_some(), &user.user_id).await;
    run(state, user, move |ctx| {
        open(ctx, None, true)?;
        let repo = crate::ledger::repo_for(&ctx.0.db, &ctx.1.user_id)?;
        let skills = crate::ledger::skill_dirs().into_iter().next();
        let summary = crate::ledger_edit::edit_as(
            &ctx.0.db.connect()?,
            &ctx.1.user_id,
            &repo,
            &b.path,
            &b.content,
            skills.as_deref(),
            crate::agent_workspace_paths::workspace_dir_for,
            by_person,
        )?;
        let revision = crate::ledger::snapshot(&ctx.0.db, &ctx.1.user_id, &format!("Edit {}", b.path))?;
        Ok(json!({ "summary": summary, "revision": revision }))
    })
    .await
}


#[derive(Deserialize)]
struct LedgerDeleteQuery {
    path: String,
}

/// Delete what a ledger file describes (bots are archived), then record it.
async fn ledger_delete(State(state): State<Arc<AppState>>, Extension(user): Extension<AuthUser>, Query(q): Query<LedgerDeleteQuery>) -> Response {
    run(state, user, move |ctx| {
        open(ctx, None, true)?;
        let repo = crate::ledger::repo_for(&ctx.0.db, &ctx.1.user_id)?;
        let skills = crate::ledger::skill_dirs().into_iter().next();
        let summary = crate::ledger_edit::delete(
            &ctx.0.db.connect()?,
            &ctx.1.user_id,
            &repo,
            &q.path,
            skills.as_deref(),
            crate::agent_workspace_paths::workspace_dir_for,
        )?;
        let revision = crate::ledger::snapshot(&ctx.0.db, &ctx.1.user_id, &format!("Delete {}", q.path))?;
        Ok(json!({ "summary": summary, "revision": revision }))
    })
    .await
}
