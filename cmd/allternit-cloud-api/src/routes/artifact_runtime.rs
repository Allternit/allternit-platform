//! Page runtime API: storage, consents and AI for `page` / `card` artifacts,
//! plus the org admin's "Shared outside" list. Child module of
//! `artifacts_v2` so it reuses that file's caller resolution and access
//! checks (`load_with_access`): every route authenticates the caller, then
//! needs at least `view` access to the artifact (404 otherwise, so existence
//! isn't revealed). Rules live in `artifacts::runtime`.
//!
//! * `GET  /api/v2/artifact-runtime/:id/context`
//! * `GET  /api/v2/artifact-runtime/:id/storage?scope&prefix`
//! * `GET|PUT|DELETE /api/v2/artifact-runtime/:id/storage/:key?scope`
//! * `GET|PUT /api/v2/artifact-runtime/:id/consents`
//! * `POST /api/v2/artifact-runtime/:id/ai` (billed to the viewer)
//! * `GET  /api/v2/org/artifact-shared-outside` (org admins)
//!
//! Shared storage also follows the owner's rule (`artifact_data_access`): when
//! it says `owner`, anyone else gets 403 `data_owner_only` `{ action }`.
//!
//! Connector calls run in the app with the viewer's own credentials (the MCP
//! Apps bridge); the server stores the viewer's approval and per-tool "off"
//! list and says whether connectors are allowed at all.
//!
//! Apps (plan v3 lane 8, E7 / D24 / D27). When the artifact is an app
//! (`app_permission_tier` set), every storage, AI and connector call first
//! passes [`app_gate`]:
//! * The app runs at `min(app tier, max_tier)`. [`max_tier`] is `full` only for
//!   the viewer's own app or their org's; everyone else, and every vendor app,
//!   gets at most `app`. Below the method's tier ([`AppMethod::min_tier`]:
//!   storage, AI = `app`; viewer connectors, Tasks, Event wake, skill install =
//!   `full`) -> 403 `tier_too_low` `{ tier, required_tier }`.
//! * The method's capability must be in the app's published snapshot -> else
//!   409 `capability_not_declared`.
//! * Anyone but the owner needs an `app_installs` grant that covers the app:
//!   `granted_tier` >= the app's tier for them and every snapshot capability
//!   in `granted_capabilities`. When the app grew past the grant (tier or
//!   capability) -> 403 `consent_required` `{ requested_tier, added_capabilities }`.
//!   The same snapshot never asks again. The grant is the consent, so an
//!   installed viewer isn't asked again per capability (`artifact_consents`).
//!
//! Capability names (`added_capabilities`): `storage`, `ai`, `tasks`,
//! `events`, `skill`, and `connector:<connector>/<tool>` per connector tool.

use std::collections::{BTreeSet, HashMap, VecDeque};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use axum::{
    extract::{DefaultBodyLimit, Path, Query, State},
    http::{HeaderMap, StatusCode},
    routing::get,
    routing::post,
    Json, Router,
};
use bytes::Bytes;
use serde::Deserialize;
use serde_json::{json, Value};
use sqlx::PgPool;

use super::artifact_data_access::{shared_data_open, DataAction, OWNER_ONLY};
use super::{caller, load_with_access, org_settings, parse_json, ts, ArtifactRow, Result};
use crate::artifacts::access::{Access, Caller};
use crate::artifacts::error::ArtifactError;
use crate::artifacts::runtime::{self as rules, Allowed, Denied, RuntimeSubject, Scope};
use crate::artifacts::sharing::OrgSettings;
use crate::model_router::{ChatCompletionRequest, Message};
use crate::services::{inference_pool, inference_settlement, user_files, voice_usage};
use crate::{ApiError, ApiState};

#[path="app_captures.rs"]
mod app_captures;

pub fn routes() -> Router<Arc<ApiState>> {
    Router::new()
        .route("/api/v2/app-captures",get(app_captures::destinations))
        .route("/api/v2/artifact-runtime/:id/capture",post(app_captures::receive).layer(DefaultBodyLimit::max(15*1024*1024)))
        .route("/api/v2/artifact-runtime/:id/context", get(get_context))
        .route(
            "/api/v2/artifact-runtime/:id/storage",
            get(list_storage),
        )
        .route(
            "/api/v2/artifact-runtime/:id/storage/:key",
            get(get_storage)
                .put(put_storage)
                .patch(put_storage)
                .delete(delete_storage)
                .layer(DefaultBodyLimit::max(rules::MAX_STORAGE_REQUEST_BYTES)),
        )
        .route(
            "/api/v2/artifact-runtime/:id/consents",
            get(get_consents).put(put_consent).patch(disable_tool),
        )
        .route(
            "/api/v2/artifact-runtime/:id/ai",
            post(complete_ai).layer(DefaultBodyLimit::max(1024 * 1024)),
        )
        .route("/api/v2/org/artifact-shared-outside", get(shared_outside))
}

// ---------------------------------------------------------------------------
// Shared pieces
// ---------------------------------------------------------------------------

struct Ctx {
    row: ArtifactRow,
    caller: Caller,
    access: Access,
    settings: Option<OrgSettings>,
}

impl Ctx {
    fn allowed(&self) -> Allowed {
        let subject = RuntimeSubject {
            kind: &self.row.kind,
            runtime_version: self.row.runtime_version,
            capabilities: &self.row.capabilities,
            artifact_org: self.row.org_id.as_deref(),
            owner_id: &self.row.owner_id,
            viewer_id: &self.caller.id,
            viewer_org: self.caller.org_id.as_deref(),
        };
        rules::allowed(&subject, self.settings.as_ref())
    }
}

async fn ctx(state: &ApiState, headers: &HeaderMap, id: &str) -> Result<Ctx> {
    // D15: an app origin signs in with its app session, good for this one
    // artifact only; everyone else is the normal workspace caller.
    let who = match super::app_handoff::app_session_caller(&state.db, headers, id).await? {
        Some(who) => who,
        None => caller(state, headers).await?,
    };
    let (row, access) = load_with_access(&state.db, id, &who).await?;
    // An app runs with what its owner approved; a waiting draft changes nothing.
    let row = super::with_live_capabilities(&state.db, row).await?;
    // The artifact's org decides the switches, not the viewer's.
    let settings = match row.org_id.as_deref() {
        Some(org) => Some(org_settings(&state.db, org).await?),
        None => None,
    };
    Ok(Ctx { row, caller: who, access, settings })
}

fn deny(reason: Denied) -> ArtifactError {
    let status = match reason {
        Denied::NotDeclared | Denied::LegacyArtifact | Denied::NotAPage | Denied::NotStorageKind => StatusCode::CONFLICT,
        Denied::OrgOff | Denied::OutsideInvitee => StatusCode::FORBIDDEN,
    };
    let code = match reason {
        Denied::NotDeclared => "capability_not_declared",
        Denied::OrgOff => "org_disabled",
        Denied::OutsideInvitee => "outside_invitee",
        Denied::LegacyArtifact => "legacy_artifact",
        Denied::NotAPage => "not_a_page",
        Denied::NotStorageKind => "not_a_storage_kind",
    };
    ArtifactError::coded(status, code, reason.message())
}

fn parse_scope(raw: Option<&str>) -> Result<Scope> {
    Scope::parse(raw.unwrap_or("personal"))
        .ok_or_else(|| ArtifactError::bad_request("scope must be 'personal' or 'shared'"))
}

async fn consent_row(db: &PgPool, id: &str, user: &str, capability: &str) -> Result<Option<(bool, Vec<String>)>> {
    let row = sqlx::query_as::<_, (bool, Value)>(
        "SELECT granted, denied_tools FROM artifact_consents \
         WHERE artifact_id = $1 AND user_id = $2 AND capability = $3",
    )
    .bind(id)
    .bind(user)
    .bind(capability)
    .fetch_optional(db)
    .await?;
    Ok(row.map(|(granted, tools)| {
        let tools = tools
            .as_array()
            .map(|list| list.iter().filter_map(|t| t.as_str().map(str::to_string)).collect())
            .unwrap_or_default();
        (granted, tools)
    }))
}

fn consent_required(capability: &'static str) -> ArtifactError {
    ArtifactError::coded(
        StatusCode::FORBIDDEN,
        "consent_required",
        "The viewer hasn't approved this yet",
    )
    .with("capability", json!(capability))
}

async fn used_bytes(db: &PgPool, id: &str) -> Result<i64> {
    Ok(sqlx::query_scalar::<_, Option<i64>>(
        "SELECT SUM(bytes)::BIGINT FROM artifact_storage WHERE artifact_id = $1",
    )
    .bind(id)
    .fetch_one(db)
    .await?
    .unwrap_or(0))
}

fn allowed_json(result: std::result::Result<(), Denied>) -> Value {
    match result {
        Ok(()) => json!({ "ok": true }),
        Err(reason) => json!({ "ok": false, "reason": reason, "message": reason.message() }),
    }
}

// ---------------------------------------------------------------------------
// App tiers and growth-only consent (lane 8)
// ---------------------------------------------------------------------------

/// What an app may use; each tier includes the one before it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Tier {
    Browser,
    App,
    Full,
}

impl Tier {
    pub(crate) fn parse(raw: &str) -> Option<Tier> {
        match raw {
            "browser" => Some(Tier::Browser),
            "app" => Some(Tier::App),
            "full" => Some(Tier::Full),
            _ => None,
        }
    }

    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Tier::Browser => "browser",
            Tier::App => "app",
            Tier::Full => "full",
        }
    }
}

/// A runtime method an app calls, and the tier it needs. Tasks, Events and
/// Skill are gated by the lanes that add those calls (edge Tasks, Event wake,
/// skill install); they call [`app_gate`] with them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(dead_code)]
pub(crate) enum AppMethod {
    Storage,
    Ai,
    Connectors,
    Tasks,
    Events,
    Skill,
}

impl AppMethod {
    pub(crate) fn min_tier(self) -> Tier {
        match self {
            AppMethod::Storage | AppMethod::Ai => Tier::App,
            AppMethod::Connectors | AppMethod::Tasks | AppMethod::Events | AppMethod::Skill => Tier::Full,
        }
    }

    /// The snapshot key that declares it.
    fn key(self) -> &'static str {
        match self {
            AppMethod::Storage => "storage",
            AppMethod::Ai => "ai",
            AppMethod::Connectors => "connectors",
            AppMethod::Tasks => "tasks",
            AppMethod::Events => "events",
            AppMethod::Skill => "skill",
        }
    }
}

/// The tier a capability name needs (`connector:*` = viewer connectors).
fn capability_tier(name: &str) -> Tier {
    match name {
        "storage" | "ai" => Tier::App,
        _ => Tier::Full,
    }
}

/// The highest tier an app holds for a viewer. Vendor apps cap at `app`
/// (D27: we can't vouch for vendor code); `full` is only for the viewer's own
/// app or their org's (E7).
pub(crate) fn max_tier(
    app_kind: &str,
    owner_id: Option<&str>,
    app_org: Option<&str>,
    viewer_id: &str,
    viewer_org: Option<&str>,
) -> Tier {
    if app_kind != "artifact" {
        return Tier::App;
    }
    let own = owner_id.is_some_and(|o| o == viewer_id);
    let same_org = app_org.is_some() && viewer_org == app_org;
    if own || same_org {
        Tier::Full
    } else {
        Tier::App
    }
}

/// Every capability a snapshot (or grant) names, in the lane 13 shape
/// `{ storage?, ai?, connectors?: [{connector, tools}], tasks?, events?, skill? }`.
pub(crate) fn capability_set(snapshot: &Value) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    // An install grant stores the names themselves (an array); a snapshot is the object shape.
    if let Some(names) = snapshot.as_array() {
        out.extend(names.iter().filter_map(Value::as_str).map(str::to_string));
        return out;
    }
    for key in ["storage", "ai", "tasks", "events", "skill"] {
        if snapshot.get(key).and_then(Value::as_bool).unwrap_or(false) {
            out.insert(key.to_string());
        }
    }
    for entry in snapshot.get("connectors").and_then(Value::as_array).into_iter().flatten() {
        let Some(connector) = entry.get("connector").and_then(Value::as_str) else { continue };
        let tools: Vec<&str> = entry
            .get("tools")
            .and_then(Value::as_array)
            .map(|t| t.iter().filter_map(Value::as_str).collect())
            .unwrap_or_default();
        if tools.is_empty() {
            out.insert(format!("connector:{connector}/*"));
        }
        for tool in tools {
            out.insert(format!("connector:{connector}/{tool}"));
        }
    }
    out
}

pub(super) fn widget_storage_enabled(snapshot: &Value) -> bool {
    declares(snapshot, AppMethod::Storage)
}

fn declares(snapshot: &Value, method: AppMethod) -> bool {
    match method {
        AppMethod::Connectors => capability_set(snapshot).iter().any(|c| c.starts_with("connector:")),
        other => capability_set(snapshot).contains(other.key()),
    }
}

/// What a consent sheet must show: the tier asked for and what's new.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ConsentAsk {
    pub(crate) requested_tier: Tier,
    pub(crate) added_capabilities: Vec<String>,
}

/// D24, growth-only consent. `None` when the grant covers the app as it is
/// now (same snapshot never asks again); otherwise what to ask. Only
/// capabilities the viewer's tier can reach count (`effective`).
pub(crate) fn growth(effective: Tier, snapshot: &Value, grant: Option<(Tier, &Value)>) -> Option<ConsentAsk> {
    let wanted: BTreeSet<String> =
        capability_set(snapshot).into_iter().filter(|c| capability_tier(c) <= effective).collect();
    let (granted_tier, granted) = match grant {
        Some((tier, caps)) => (Some(tier), capability_set(caps)),
        None => (None, BTreeSet::new()),
    };
    let added: Vec<String> = wanted.difference(&granted).cloned().collect();
    let tier_rose = granted_tier.map_or(true, |g| g < effective);
    (tier_rose || !added.is_empty()).then_some(ConsentAsk { requested_tier: effective, added_capabilities: added })
}

/// How an app call was let through.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Gate {
    /// Not an app: the page rules and `artifact_consents` apply as before.
    NotAnApp,
    /// The owner runs their own app (tier still applies, no install needed).
    Owner,
    /// The viewer's install grant covers it (that grant is their consent).
    Installed,
}

async fn app_gate(db: &PgPool, c: &Ctx, method: AppMethod) -> Result<Gate> {
    let app = sqlx::query_as::<_, (Option<String>, Option<Value>)>(
        "SELECT app_permission_tier, app_capability_snapshot FROM artifacts WHERE id = $1",
    )
    .bind(&c.row.id)
    .fetch_optional(db)
    .await?;
    let Some((Some(tier), snapshot)) = app else {
        return Ok(Gate::NotAnApp);
    };
    let snapshot = snapshot.unwrap_or_else(|| json!({}));
    let app_tier = Tier::parse(&tier).unwrap_or(Tier::Browser);
    let cap = max_tier(
        "artifact",
        Some(&c.row.owner_id),
        c.row.org_id.as_deref(),
        &c.caller.id,
        c.caller.org_id.as_deref(),
    );
    let effective = app_tier.min(cap);
    if effective < method.min_tier() {
        return Err(ArtifactError::coded(
            StatusCode::FORBIDDEN,
            "tier_too_low",
            format!("This app runs at {} level here; that needs {} level", effective.as_str(), method.min_tier().as_str()),
        )
        .with("tier", json!(effective.as_str()))
        .with("required_tier", json!(method.min_tier().as_str())));
    }
    if !declares(&snapshot, method) {
        return Err(ArtifactError::coded(
            StatusCode::CONFLICT,
            "capability_not_declared",
            "The app's published version doesn't use this",
        ));
    }
    if c.row.owner_id == c.caller.id {
        return Ok(Gate::Owner);
    }
    let grant = sqlx::query_as::<_, (String, Value)>(
        "SELECT granted_tier, granted_capabilities FROM app_installs \
         WHERE user_id = $1 AND app_kind = 'artifact' AND app_ref = $2",
    )
    .bind(&c.caller.id)
    .bind(&c.row.id)
    .fetch_optional(db)
    .await?;
    let grant = grant.as_ref().map(|(t, caps)| (Tier::parse(t).unwrap_or(Tier::Browser), caps));
    match growth(effective, &snapshot, grant) {
        None => Ok(Gate::Installed),
        Some(ask) => Err(ArtifactError::coded(
            StatusCode::FORBIDDEN,
            "consent_required",
            "The viewer hasn't approved this version of the app yet",
        )
        .with("requested_tier", json!(ask.requested_tier.as_str()))
        .with("added_capabilities", json!(ask.added_capabilities))),
    }
}

/// The app's state for this viewer, for the context call (`null` when the
/// artifact isn't an app).
async fn app_context(db: &PgPool, c: &Ctx) -> Result<Value> {
    let app = sqlx::query_as::<_, (Option<String>, Option<Value>)>(
        "SELECT app_permission_tier, app_capability_snapshot FROM artifacts WHERE id = $1",
    )
    .bind(&c.row.id)
    .fetch_optional(db)
    .await?;
    let Some((Some(tier), snapshot)) = app else {
        return Ok(Value::Null);
    };
    let snapshot = snapshot.unwrap_or_else(|| json!({}));
    let cap = max_tier("artifact", Some(&c.row.owner_id), c.row.org_id.as_deref(), &c.caller.id, c.caller.org_id.as_deref());
    let effective = Tier::parse(&tier).unwrap_or(Tier::Browser).min(cap);
    let owner = c.row.owner_id == c.caller.id;
    let grant = sqlx::query_as::<_, (String, Value)>(
        "SELECT granted_tier, granted_capabilities FROM app_installs \
         WHERE user_id = $1 AND app_kind = 'artifact' AND app_ref = $2",
    )
    .bind(&c.caller.id)
    .bind(&c.row.id)
    .fetch_optional(db)
    .await?;
    let ask = if owner {
        None
    } else {
        growth(effective, &snapshot, grant.as_ref().map(|(t, caps)| (Tier::parse(t).unwrap_or(Tier::Browser), caps)))
    };
    Ok(json!({
        "tier": effective.as_str(),
        "granted_tier": grant.as_ref().map(|(t, _)| t.clone()),
        "needs_consent": ask.is_some(),
        "requested_tier": ask.as_ref().map(|a| a.requested_tier.as_str()),
        "added_capabilities": ask.map(|a| a.added_capabilities).unwrap_or_default(),
    }))
}

// ---------------------------------------------------------------------------
// Context
// ---------------------------------------------------------------------------

async fn get_context(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Json<Value>> {
    let c = ctx(&state, &headers, &id).await?;
    let allowed = c.allowed();
    let mut consents = serde_json::Map::new();
    for capability in rules::CONSENT_CAPABILITIES {
        let row = consent_row(&state.db, &c.row.id, &c.caller.id, capability).await?;
        consents.insert(
            (*capability).to_string(),
            json!({
                "granted": row.as_ref().is_some_and(|(g, _)| *g),
                "decided": row.is_some(),
                "denied_tools": row.map(|(_, t)| t).unwrap_or_default(),
            }),
        );
    }
    let app = app_context(&state.db, &c).await?;
    let mut storage = json!({"used_bytes":used_bytes(&state.db,&c.row.id).await?, "limit_bytes":rules::MAX_STORAGE_BYTES});
    // A billing outage should not blank pages or hide their existing data.
    if !app.is_null() {
        if let Ok(plan) = voice_usage::plan_for_user(&state.db,&c.caller.id).await {
            if let Ok(used) = user_files::used_bytes(&state.db,&c.caller.id).await {
                storage["account_used_bytes"]=json!(used);
                storage["account_limit_bytes"]=json!(user_files::caps_for_plan(&plan).total_bytes);
            }
        }
    }
    Ok(Json(json!({
        "artifact_id": c.row.id,
        "kind": c.row.kind,
        "access": c.access.as_str(),
        "capabilities": c.row.capabilities,
        "allowed": {
            "storage": allowed_json(allowed.storage),
            "ai": allowed_json(allowed.ai),
            "connectors": allowed_json(allowed.connectors),
        },
        "consents": consents,
        "storage": storage,
        "app": app,
    })))
}

// ---------------------------------------------------------------------------
// Storage
// ---------------------------------------------------------------------------

#[derive(Deserialize)]
struct ScopeQuery {
    scope: Option<String>,
    prefix: Option<String>,
}

async fn list_storage(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Query(q): Query<ScopeQuery>,
) -> Result<Json<Value>> {
    let c = ctx(&state, &headers, &id).await?;
    c.allowed().storage.map_err(deny)?;
    app_gate(&state.db, &c, AppMethod::Storage).await?;
    let scope = parse_scope(q.scope.as_deref())?;
    require_shared_audience(&state.db, &c, scope, DataAction::Read).await?;
    let prefix = q.prefix.unwrap_or_default();
    if !rules::valid_prefix(&prefix) {
        return Err(ArtifactError::bad_request("invalid prefix"));
    }
    let rows = sqlx::query_as::<_, (String, i32)>(
        "SELECT key, bytes FROM artifact_storage \
         WHERE artifact_id = $1 AND scope = $2 AND user_id = $3 AND key LIKE $4 ESCAPE '\\' \
         ORDER BY key LIMIT $5",
    )
    .bind(&c.row.id)
    .bind(scope.as_str())
    .bind(scope.owner_column(&c.caller.id))
    .bind(rules::prefix_pattern(&prefix))
    .bind(rules::MAX_LIST_KEYS)
    .fetch_all(&state.db)
    .await?;
    Ok(Json(json!({
        "scope": scope.as_str(),
        "keys": rows.iter().map(|(k, _)| k).collect::<Vec<_>>(),
        "truncated": rows.len() as i64 >= rules::MAX_LIST_KEYS,
    })))
}

fn check_key(key: &str) -> Result<()> {
    if rules::valid_key(key) {
        Ok(())
    } else {
        Err(ArtifactError::bad_request("key must be 1-200 printable characters"))
    }
}

async fn get_storage(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    Path((id, key)): Path<(String, String)>,
    Query(q): Query<ScopeQuery>,
) -> Result<Json<Value>> {
    let c = ctx(&state, &headers, &id).await?;
    c.allowed().storage.map_err(deny)?;
    app_gate(&state.db, &c, AppMethod::Storage).await?;
    check_key(&key)?;
    let scope = parse_scope(q.scope.as_deref())?;
    require_shared_audience(&state.db, &c, scope, DataAction::Read).await?;
    let entry = sqlx::query_as::<_, (String, String)>(
        "SELECT value, (extract(epoch FROM updated_at)*1000000)::bigint::text FROM artifact_storage \
         WHERE artifact_id = $1 AND scope = $2 AND user_id = $3 AND key = $4",
    )
    .bind(&c.row.id)
    .bind(scope.as_str())
    .bind(scope.owner_column(&c.caller.id))
    .bind(&key)
    .fetch_optional(&state.db)
    .await?;
    let (value, revision) = match entry {
        Some((value, revision)) => (Some(value), revision),
        None => (None, "missing".to_owned()),
    };
    Ok(Json(json!({ "key": key, "scope": scope.as_str(), "value": value,
        "revision": revision, "artifact_version": c.row.current_version })))
}

/// The owner's rule on shared storage (`artifact_data_access`). Personal keys
/// are always the viewer's own. Writers ask again under the artifact lock.
async fn require_shared_audience<'e>(
    db: impl sqlx::PgExecutor<'e>,
    c: &Ctx,
    scope: Scope,
    action: DataAction,
) -> Result<()> {
    if scope == Scope::Personal || shared_data_open(db, &c.row.id, c.access == Access::Owner, action).await? {
        return Ok(());
    }
    Err(ArtifactError::coded(StatusCode::FORBIDDEN, OWNER_ONLY, action.refusal())
        .with("action", json!(action.as_str())))
}

/// Shared writes need the viewer's consent first (their first write asks).
/// Installation supplies initial consent only until an explicit decision.
async fn require_shared_consent(db: &PgPool, c: &Ctx, scope: Scope, gate: Gate) -> Result<()> {
    if scope == Scope::Shared {
        let granted = consent_row(db, &c.row.id, &c.caller.id, rules::CAP_STORAGE_SHARED)
            .await?
            .map_or(gate == Gate::Installed, |(g, _)| g);
        if !granted {
            return Err(consent_required(rules::CAP_STORAGE_SHARED));
        }
    }
    Ok(())
}

async fn put_storage(
    method: axum::http::Method,
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    Path((id, key)): Path<(String, String)>,
    Query(q): Query<ScopeQuery>,
    body: Bytes,
) -> Result<Json<Value>> {
    let c = ctx(&state, &headers, &id).await?;
    c.allowed().storage.map_err(deny)?;
    let gate = app_gate(&state.db, &c, AppMethod::Storage).await?;
    check_key(&key)?;
    let scope = parse_scope(q.scope.as_deref())?;
    let payload: Value = parse_json(&body)?;
    let Some(value) = payload.get("value").and_then(Value::as_str) else {
        return Err(ArtifactError::bad_request("body must be {\"value\": string}"));
    };
    if value.len() > rules::MAX_VALUE_BYTES {
        return Err(ArtifactError::coded(
            StatusCode::PAYLOAD_TOO_LARGE,
            "value_too_large",
            "A stored value can be at most 5 MB",
        ));
    }
    require_shared_audience(&state.db, &c, scope, DataAction::Write).await?;
    require_shared_consent(&state.db, &c, scope, gate).await?;
    let owner = scope.owner_column(&c.caller.id);
    let new_bytes = rules::entry_bytes(&key, value);

    // Personal app data shares the viewer's plan quota with Files and bundles.
    // Shared state and standalone artifacts retain an independent app budget.
    let account_app = gate != Gate::NotAnApp;
    let account_limit = if account_app && scope == Scope::Personal {
        #[cfg(test)]
        let has_files=sqlx::query_scalar::<_, bool>("SELECT to_regclass('user_files') IS NOT NULL AND to_regclass('billing_subscriptions') IS NOT NULL").fetch_one(&state.db).await?;
        #[cfg(not(test))]
        let has_files=true;
        if has_files {
            let plan=voice_usage::plan_for_user(&state.db,&c.caller.id).await?;
            Some(user_files::caps_for_plan(&plan).total_bytes)
        } else { None }
    } else { None };
    let mut tx = state.db.begin().await?;
    sqlx::query("SELECT pg_advisory_xact_lock(hashtext($1))")
        .bind(&c.row.id)
        .execute(&mut *tx)
        .await?;
    require_shared_audience(&mut *tx, &c, scope, DataAction::Write).await?;
    // A reconnect is a conditional personal write. Never substitute the newly
    // signed-in viewer, or reuse a previous grant for shared data.
    if method == axum::http::Method::PATCH {
        let retry = payload.get("recovery").ok_or_else(|| ArtifactError::bad_request("Missing recovery information"))?;
        if scope != Scope::Personal
            || retry.get("viewer").and_then(Value::as_str) != Some(c.caller.id.as_str())
            || retry.get("organization") != Some(&json!(c.caller.org_id))
            || retry.get("version").and_then(Value::as_i64) != Some(i64::from(c.row.current_version))
        {
            return Err(ArtifactError::coded(StatusCode::CONFLICT, "recovery_context_changed",
                "Sign-in or app version changed. Review the pending save."));
        }
        let entry = sqlx::query_as::<_, (String, String)>(
            "SELECT value, (extract(epoch FROM updated_at)*1000000)::bigint::text FROM artifact_storage \
             WHERE artifact_id=$1 AND scope=$2 AND user_id=$3 AND key=$4 FOR UPDATE",
        )
        .bind(&c.row.id).bind(scope.as_str()).bind(&owner).bind(&key)
        .fetch_optional(&mut *tx).await?;
        let revision = entry.as_ref().map_or("missing", |(_, rev)| rev.as_str());
        if entry.as_ref().is_some_and(|(old, _)| old == value) {
            return Ok(Json(json!({"key":key,"scope":scope.as_str(),"bytes":new_bytes,
                "revision":revision,"artifact_version":c.row.current_version})));
        }
        if retry.get("revision").and_then(Value::as_str) != Some(revision) {
            return Err(ArtifactError::coded(StatusCode::CONFLICT, "storage_changed",
                "A newer save is available. Review before replacing it."));
        }
    }
    let (others,limit) = if let Some(limit)=account_limit {
        let used=user_files::locked_usage(&mut tx,&c.caller.id).await?;
        let old:Option<i32>=sqlx::query_scalar(
            "SELECT bytes FROM artifact_storage WHERE artifact_id=$1 AND scope='personal' AND user_id=$2 AND key=$3"
        ).bind(&c.row.id).bind(&owner).bind(&key).fetch_optional(&mut *tx).await?;
        (used.saturating_sub(old.unwrap_or_default().max(0) as u64),limit)
    } else {
        let prior:i64=sqlx::query_scalar(
            "SELECT COALESCE(SUM(bytes),0)::bigint FROM artifact_storage WHERE artifact_id=$1
             AND NOT (scope=$2 AND user_id=$3 AND key=$4) AND (NOT $5 OR scope='shared')"
        ).bind(&c.row.id).bind(scope.as_str()).bind(&owner).bind(&key)
         .bind(account_app && scope == Scope::Shared).fetch_one(&mut *tx).await?;
        (prior.max(0) as u64,rules::MAX_STORAGE_BYTES as u64)
    };
    if others.saturating_add(new_bytes as u64)>limit {
        return Err(ArtifactError::coded(StatusCode::PAYLOAD_TOO_LARGE,"storage_full","Storage quota reached. Free space and retry.")
            .with("used_bytes",json!(others)).with("limit_bytes",json!(limit)));
    }
    let revision: String = sqlx::query_scalar(
        "INSERT INTO artifact_storage (artifact_id, scope, user_id, key, value, bytes, updated_at) \
         VALUES ($1, $2, $3, $4, $5, $6, now()) \
         ON CONFLICT (artifact_id, scope, user_id, key) \
         DO UPDATE SET value = EXCLUDED.value, bytes = EXCLUDED.bytes, updated_at = clock_timestamp() \
         RETURNING (extract(epoch FROM updated_at)*1000000)::bigint::text",
    )
    .bind(&c.row.id)
    .bind(scope.as_str())
    .bind(&owner)
    .bind(&key)
    .bind(value)
    .bind(new_bytes as i32)
    .fetch_one(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(Json(json!({ "key": key, "scope": scope.as_str(), "bytes": new_bytes, "revision": revision, "artifact_version": c.row.current_version })))
}

async fn delete_storage(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    Path((id, key)): Path<(String, String)>,
    Query(q): Query<ScopeQuery>,
) -> Result<StatusCode> {
    let c = ctx(&state, &headers, &id).await?;
    c.allowed().storage.map_err(deny)?;
    let gate = app_gate(&state.db, &c, AppMethod::Storage).await?;
    check_key(&key)?;
    let scope = parse_scope(q.scope.as_deref())?;
    require_shared_audience(&state.db, &c, scope, DataAction::Write).await?;
    require_shared_consent(&state.db, &c, scope, gate).await?;
    let mut tx = state.db.begin().await?;
    sqlx::query("SELECT pg_advisory_xact_lock(hashtext($1))")
        .bind(&c.row.id)
        .execute(&mut *tx)
        .await?;
    require_shared_audience(&mut *tx, &c, scope, DataAction::Write).await?;
    sqlx::query(
        "DELETE FROM artifact_storage WHERE artifact_id = $1 AND scope = $2 AND user_id = $3 AND key = $4",
    )
    .bind(&c.row.id)
    .bind(scope.as_str())
    .bind(scope.owner_column(&c.caller.id))
    .bind(&key)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}

// ---------------------------------------------------------------------------
// Consents
// ---------------------------------------------------------------------------

async fn get_consents(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Json<Value>> {
    let c = ctx(&state, &headers, &id).await?;
    let rows = sqlx::query_as::<_, (String, bool, Value)>(
        "SELECT capability, granted, denied_tools FROM artifact_consents WHERE artifact_id = $1 AND user_id = $2",
    )
    .bind(&c.row.id)
    .bind(&c.caller.id)
    .fetch_all(&state.db)
    .await?;
    Ok(Json(json!({
        "items": rows.into_iter().map(|(capability, granted, denied_tools)| json!({
            "capability": capability, "granted": granted, "denied_tools": denied_tools,
        })).collect::<Vec<_>>(),
    })))
}

/// Removing one tool cannot restore a concurrently revoked connector grant.
async fn disable_tool(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
    body: Bytes,
) -> Result<Json<Value>> {
    let c = ctx(&state, &headers, &id).await?;
    let payload: Value = parse_json(&body)?;
    let tool = payload.get("disable_tool").and_then(Value::as_str)
        .filter(|name| !name.is_empty() && name.len() <= 200 && !name.contains('\0'))
        .ok_or_else(|| ArtifactError::bad_request("Choose a connector tool."))?;
    let removed = sqlx::query(
        "UPDATE artifact_consents SET denied_tools = denied_tools || jsonb_build_array($3::text), updated_at = now()
         WHERE artifact_id = $1 AND user_id = $2 AND capability = 'connectors' AND granted
         AND NOT (denied_tools ? $3) AND jsonb_array_length(denied_tools) < 200",
    )
    .bind(&c.row.id).bind(&c.caller.id).bind(tool).execute(&state.db).await?;
    if removed.rows_affected() != 1 {
        return Err(ArtifactError::bad_request("Access changed or the list is full. Reload settings."));
    }
    Ok(Json(json!({"disabled": tool})))
}

async fn put_consent(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
    body: Bytes,
) -> Result<Json<Value>> {
    let c = ctx(&state, &headers, &id).await?;
    let payload: Value = parse_json(&body)?;
    let capability = payload.get("capability").and_then(Value::as_str).unwrap_or_default();
    let Some(capability) = rules::CONSENT_CAPABILITIES.iter().copied().find(|k| *k == capability) else {
        return Err(ArtifactError::unprocessable(
            "invalid_consent",
            "capability must be storage_shared, ai or connectors",
        ));
    };
    let Some(granted) = payload.get("granted").and_then(Value::as_bool) else {
        return Err(ArtifactError::unprocessable("invalid_consent", "granted must be a boolean"));
    };
    let denied: Vec<String> = match payload.get("denied_tools") {
        None | Some(Value::Null) => Vec::new(),
        Some(list) => list
            .as_array()
            .filter(|a| a.len() <= 200)
            .and_then(|a| a.iter().map(|t| t.as_str().filter(|s| s.len() <= 200).map(str::to_string)).collect())
            .ok_or_else(|| ArtifactError::unprocessable("invalid_consent", "denied_tools must be a list of tool names"))?,
    };
    // A viewer can only approve what the page declared and the org allows.
    if granted {
        let allowed = c.allowed();
        let (gate, method) = match capability {
            rules::CAP_STORAGE_SHARED => (allowed.storage, AppMethod::Storage),
            rules::CAP_AI => (allowed.ai, AppMethod::Ai),
            _ => (allowed.connectors, AppMethod::Connectors),
        };
        gate.map_err(deny)?;
        // An app only gets what its tier reaches for this viewer (connectors = full).
        app_gate(&state.db, &c, method).await?;
    }
    sqlx::query(
        "INSERT INTO artifact_consents (artifact_id, user_id, capability, granted, denied_tools, updated_at) \
         VALUES ($1, $2, $3, $4, $5, now()) \
         ON CONFLICT (artifact_id, user_id, capability) \
         DO UPDATE SET granted = EXCLUDED.granted, denied_tools = EXCLUDED.denied_tools, updated_at = now()",
    )
    .bind(&c.row.id)
    .bind(&c.caller.id)
    .bind(capability)
    .bind(granted)
    .bind(json!(denied))
    .execute(&state.db)
    .await?;
    Ok(Json(json!({ "capability": capability, "granted": granted, "denied_tools": denied })))
}

// ---------------------------------------------------------------------------
// AI (billed to the viewer)
// ---------------------------------------------------------------------------

fn ai_calls() -> &'static Mutex<HashMap<String, VecDeque<Instant>>> {
    static CALLS: OnceLock<Mutex<HashMap<String, VecDeque<Instant>>>> = OnceLock::new();
    CALLS.get_or_init(|| Mutex::new(HashMap::new()))
}

/// At most `AI_CALLS_PER_MINUTE` per viewer and artifact.
fn ai_rate_ok(viewer: &str, artifact: &str) -> bool {
    let now = Instant::now();
    let mut map = ai_calls().lock().unwrap_or_else(|e| e.into_inner());
    let window = map.entry(format!("{viewer}:{artifact}")).or_default();
    while window.front().is_some_and(|t| now.duration_since(*t) > Duration::from_secs(60)) {
        window.pop_front();
    }
    if window.len() >= rules::AI_CALLS_PER_MINUTE {
        return false;
    }
    window.push_back(now);
    if map.len() > 10_000 {
        map.retain(|_, w| w.back().is_some_and(|t| now.duration_since(*t) <= Duration::from_secs(60)));
    }
    true
}

fn ai_model() -> String {
    std::env::var("ARTIFACT_RUNTIME_MODEL")
        .ok()
        .map(|m| m.trim().to_string())
        .filter(|m| !m.is_empty())
        .unwrap_or_else(|| "llama-3.1-8b".to_string())
}

async fn complete_ai(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
    body: Bytes,
) -> Result<Json<Value>> {
    let c = ctx(&state, &headers, &id).await?;
    c.allowed().ai.map_err(deny)?;
    let gate = app_gate(&state.db, &c, AppMethod::Ai).await?;
    let consented = consent_row(&state.db, &c.row.id, &c.caller.id, rules::CAP_AI)
        .await?
        .map_or(gate == Gate::Installed, |(g, _)| g);
    if !consented {
        return Err(consent_required(rules::CAP_AI));
    }
    let payload: Value = parse_json(&body)?;
    // One bounded JPEG contact sheet, only from an explicitly granted private release.
    // Never accept remote image URLs or carry an image into a saved conversation.
    let image = if let Some(value) = payload.get("image") {
        use base64::{Engine, engine::general_purpose::STANDARD};
        let data=value.as_str().and_then(|s|s.strip_prefix("data:image/jpeg;base64,"))
            .filter(|s|s.len()<=900_000).ok_or_else(||ArtifactError::bad_request("Expected a JPEG preview."))?;
        let bytes=STANDARD.decode(data).map_err(|_|ArtifactError::bad_request("Invalid preview."))?;
        if !bytes.starts_with(&[255,216,255]) || !bytes.ends_with(&[255,217]) || c.access!=Access::Owner {
            return Err(ArtifactError::bad_request("Invalid preview."));
        }
        let allowed:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM private_app_releases p
            JOIN artifacts a ON a.id=p.artifact_id AND a.owner_id=p.owner_id
            WHERE a.id=$1 AND p.owner_id=$2 AND a.visibility='private' AND a.app_install_scope='private'
            AND a.app_permission_tier='full' AND p.grants ? 'ai' AND p.grants ? 'context'
            AND COALESCE((SELECT i.pinned_version FROM app_installs i WHERE i.app_kind='artifact' AND i.app_ref=a.id AND i.user_id=p.owner_id AND i.pinned),a.app_pinned_version)=p.version)")
            .bind(&id).bind(&c.caller.id).fetch_one(&state.db).await?;
        if !allowed {return Err(ArtifactError::forbidden("This release cannot read previews."));}
        Some(format!("data:image/jpeg;base64,{data}"))
    } else {None};
    let mut messages: Vec<(String, String)> = Vec::new();
    if let Some(prompt) = payload.get("prompt").and_then(Value::as_str) {
        if let Some(system) = payload.get("system").and_then(Value::as_str) {
            messages.push(("system".into(), system.to_string()));
        }
        messages.push(("user".into(), prompt.to_string()));
    } else if let Some(list) = payload.get("messages").and_then(Value::as_array) {
        for m in list {
            let (Some(role), Some(content)) =
                (m.get("role").and_then(Value::as_str), m.get("content").and_then(Value::as_str))
            else {
                return Err(ArtifactError::bad_request("each message needs a text role and content"));
            };
            messages.push((role.to_string(), content.to_string()));
        }
    }
    let max_tokens = payload.get("max_tokens").and_then(Value::as_u64).map(|n| n.min(u32::MAX as u64) as u32);
    let shape: Vec<(String, usize)> = messages.iter().map(|(r, t)| (r.clone(), t.chars().count())).collect();
    let max_tokens = rules::check_ai_request(&shape, max_tokens)
        .map_err(|why| ArtifactError::unprocessable("invalid_ai_request", why))?;
    let temperature = payload
        .get("temperature")
        .and_then(Value::as_f64)
        .map(|t| t.clamp(0.0, 1.5) as f32);

    if !ai_rate_ok(&c.caller.id, &c.row.id) {
        return Err(ArtifactError::Api(ApiError::TooManyRequests(
            "This page is making too many AI calls. Wait a minute.".to_string(),
        )));
    }
    let viewer = c.caller.id.clone();
    if image.is_some() && messages.last().map(|m|m.0.as_str())!=Some("user") {
        return Err(ArtifactError::bad_request("An image requires a user question."));
    }
    let out = completion_with_preview(&state, &viewer, messages, max_tokens, temperature,image).await?;
    Ok(Json(out))
}

/// One non-streamed model call billed to `payer`: the same credit gate, free-tier
/// limit, pool checks and settlement as /v1/chat/completions. Returns
/// `{text, model, usage, finish_reason}`. Used by page artifacts (the viewer
/// pays) and by @gizzi comment replies (the commenter pays).
pub(crate) async fn billed_completion(
    state: &Arc<ApiState>,
    payer: &str,
    messages: Vec<(String, String)>,
    max_tokens: u32,
    temperature: Option<f32>,
) -> Result<Value> {
    completion_with_preview(state,payer,messages,max_tokens,temperature,None).await
}

async fn completion_with_preview(
    state: &Arc<ApiState>,
    payer: &str,
    messages: Vec<(String, String)>,
    max_tokens: u32,
    temperature: Option<f32>,
    image:Option<String>,
) -> Result<Value> {
    if !state.model_router.is_enabled() {
        return Err(ArtifactError::Api(ApiError::ServiceUnavailable(
            "AI isn't available right now".to_string(),
        )));
    }

    let viewer = payer.to_string();
    let alias = if image.is_some(){
        std::env::var("ARTIFACT_RUNTIME_VISION_MODEL").ok().filter(|v| !v.trim().is_empty())
            .ok_or_else(||ArtifactError::coded(StatusCode::SERVICE_UNAVAILABLE,"vision_unavailable","Image extraction is not configured."))?
    }else{ai_model()};
    // A plan model is person-sent chat only (CONTRACT-connections 9.3).
    if crate::routes::model_router::is_person_only_model(&alias) {
        return Err(ArtifactError::Api(ApiError::Forbidden(format!(
            "plan_person_only: {}",
            crate::routes::model_router::PLAN_PERSON_ONLY_MESSAGE
        ))));
    }
    // Artifacts never run on open models (CONTRACT-open-tier D17): this path
    // has no open-lane terms, entitlement or hard-line moderation gate, the
    // same as Platform keys (items_bridge).
    if state.model_router.is_open_lane_alias(&alias) {
        return Err(ArtifactError::coded(
            StatusCode::FORBIDDEN,
            "model_not_available",
            "Open-lane models aren't available to artifacts.",
        ));
    }
    let balance = inference_settlement::credit_balance_row(&state.db, &viewer).await?;
    // Billed to the viewer: the same usage windows (429) and Cloud credits gate (402) as chat.
    crate::routes::me_usage::check_usage_windows(&state.db, &viewer, balance).await?;
    inference_settlement::check_inference_allowed(balance)?;
    let prompt_chars: usize = messages.iter().map(|(_, t)| t.chars().count()).sum();
    let prices = state.model_router.retail_prices(&alias).await.map_err(ApiError::from)?;
    let pool = match state.model_router.provider_for_alias(&alias) {
        Some(provider) => state.inference_pool_service.pool_for_provider(provider).await?,
        None => None,
    };
    if let Some(pool) = pool.as_ref() {
        state.inference_pool_service.check_pool_available(pool).await?;
    }
    inference_pool::check_free_tier_pool(inference_pool::free_tier_pool_policy(), balance.is_none(), pool.as_ref())?;
    let pool_id = pool.map(|p| p.id);

    let mut messages:Vec<Message>=messages.into_iter().map(|(role,text)|Message::text(role,text)).collect();
    if let (Some(data),Some(last))=(image,messages.last_mut()){
        last.content=json!([{"type":"text","text":last.content},{"type":"image_url","image_url":{"url":data}}]);
    }
    let request = ChatCompletionRequest {
        model: alias.clone(),
        messages,
        temperature,
        max_tokens: Some(max_tokens),
        stream: Some(false),
        top_p: None,
        extra: Default::default(),
    };
    let response = state.model_router.chat_completions(request).await.map_err(ApiError::from)?;
    let response = inference_settlement::meter_json_response(
        &state.db, &viewer, &alias, pool_id.as_deref(), true, &prices, prompt_chars, response,
        &inference_settlement::InferenceAttribution::default(),
    )
    .await?;
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), 8 * 1024 * 1024)
        .await
        .map_err(|e| ApiError::Internal(format!("AI response unreadable: {e}")))?;
    let upstream: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    if !status.is_success() {
        return Err(ArtifactError::coded(StatusCode::BAD_GATEWAY, "ai_failed", "The model couldn't answer"));
    }
    let text = upstream
        .pointer("/choices/0/message/content")
        .and_then(Value::as_str)
        .unwrap_or_default();
    Ok(json!({
        "text": text,
        "model": alias,
        "usage": upstream.get("usage").cloned().unwrap_or(Value::Null),
        "finish_reason": upstream.pointer("/choices/0/finish_reason").cloned().unwrap_or(Value::Null),
    }))
}

// ---------------------------------------------------------------------------
// Org admin: "Shared outside" review list
// ---------------------------------------------------------------------------

async fn shared_outside(State(state): State<Arc<ApiState>>, headers: HeaderMap) -> Result<Json<Value>> {
    let who = caller(&state, &headers).await?;
    let Some(org_id) = who.org_id.clone() else {
        return Err(ArtifactError::forbidden("Shared-outside review belongs to an organization"));
    };
    if !who.is_org_admin() {
        return Err(ArtifactError::forbidden("Only organization admins can review shared artifacts"));
    }
    let settings = org_settings(&state.db, &org_id).await?;
    let rows = sqlx::query_as::<_, (String, String, String, String, String, i64, chrono::DateTime<chrono::Utc>)>(
        "SELECT a.id, a.title, a.kind, a.owner_id, a.visibility, \
                (SELECT COUNT(*) FROM artifact_shares s WHERE s.artifact_id = a.id AND s.principal_type = 'email'), \
                a.updated_at \
         FROM artifacts a \
         WHERE a.org_id = $1 AND (a.visibility = 'link' OR EXISTS ( \
               SELECT 1 FROM artifact_shares s WHERE s.artifact_id = a.id AND s.principal_type = 'email')) \
         ORDER BY a.updated_at DESC LIMIT 200",
    )
    .bind(&org_id)
    .fetch_all(&state.db)
    .await?;
    let owners: Vec<String> = rows.iter().map(|r| r.3.clone()).collect();
    let names = super::profiles(&state.db, &owners).await;
    Ok(Json(json!({
        "items": rows.into_iter().map(|(id, title, kind, owner_id, visibility, invites, updated)| json!({
            "id": id,
            "title": title,
            "kind": kind,
            "owner_id": owner_id,
            "owner_name": names.get(&owner_id).and_then(|(n, _)| n.clone()),
            "by_link": visibility == "link",
            "outside_invites": invites,
            "allowed": settings.allowed_external.contains(&id),
            "updated_at": ts(updated),
        })).collect::<Vec<_>>(),
    })))
}

#[cfg(test)]
#[path = "artifact_runtime_tests.rs"]
mod tests;
