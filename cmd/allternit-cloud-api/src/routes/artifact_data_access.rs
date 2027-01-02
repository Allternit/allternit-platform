//! "Who can reach this": what data an app keeps, how much, and who may read
//! or write it. Child module of `artifacts_v2`.
//!
//! * `GET /api/v2/artifacts/:id/data-access` (the owner, any credential):
//!   resources, counts, field names and rules. Never a stored value.
//! * `PUT /api/v2/artifacts/:id/data-access/shared_data`
//!   `{action: "read"|"write", audience: "invited"|"owner"}` (the owner, in
//!   person: a signed-in session, not an API key, a device or an agent).
//!
//! Only shared storage has a rule to change, and it only gets tighter than
//! "everyone the app is shared with"; no audience opens it to the internet.
//! No `artifact_data_rules` row means `invited`. Personal storage is always
//! each person's own.
//!
//! Every read and write of shared storage asks [`shared_data_open`]: the page
//! runtime (`artifact_runtime`) and the MCP edge (`mcp_edge_apps`). Widgets
//! and captures touch only the owner's personal keys. A test lists every file
//! that names the storage table, so a new path can't skip this unnoticed.

use std::sync::Arc;

use axum::{
    extract::{DefaultBodyLimit, Path, State},
    http::{HeaderMap, StatusCode},
    routing::{get, put},
    Json, Router,
};
use bytes::Bytes;
use serde::Deserialize;
use serde_json::{json, Value};

use super::{caller, fetch_row, parse_json, policy, settings_for, ArtifactRow, Result};
use crate::artifacts::error::ArtifactError;
use crate::routes::kernel_relay::machine_marker;
use crate::routes::sign_requests::{interactive_signer, Fail};
use crate::ApiState;

const SHARED_DATA: &str = "shared_data";
/// Field names returned per resource.
const MAX_FIELDS: usize = 200;

pub(super) fn routes() -> Router<Arc<ApiState>> {
    Router::new()
        .route("/api/v2/artifacts/:id/data-access", get(read))
        .route(
            "/api/v2/artifacts/:id/data-access/:resource",
            put(set_rule).layer(DefaultBodyLimit::max(1024)),
        )
}

// ---------------------------------------------------------------------------
// The rule
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DataAction {
    /// Get a value or list keys.
    Read,
    /// Set or delete a value.
    Write,
}

impl DataAction {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            DataAction::Read => "read",
            DataAction::Write => "write",
        }
    }

    /// What a refused person sees.
    pub(crate) fn refusal(self) -> &'static str {
        match self {
            DataAction::Read => "Only the owner can read this app's shared data",
            DataAction::Write => "Only the owner can change this app's shared data",
        }
    }
}

/// The error code of a call the rule refuses, on every route.
pub(crate) const OWNER_ONLY: &str = "data_owner_only";

/// Whether someone who can already open the app may do `action` on its shared
/// storage. The owner always may; a database error refuses.
pub(crate) async fn shared_data_open<'e>(
    db: impl sqlx::PgExecutor<'e>,
    artifact_id: &str,
    is_owner: bool,
    action: DataAction,
) -> std::result::Result<bool, sqlx::Error> {
    if is_owner {
        return Ok(true);
    }
    sqlx::query_scalar(
        "SELECT NOT EXISTS(SELECT 1 FROM artifact_data_rules \
         WHERE artifact_id = $1 AND resource = 'shared_data' AND action = $2 AND audience <> 'invited')",
    )
    .bind(artifact_id)
    .bind(action.as_str())
    .fetch_one(db)
    .await
}

// ---------------------------------------------------------------------------
// GET
// ---------------------------------------------------------------------------

/// The artifact, only for its owner; the same 404 as a missing one otherwise.
async fn owned(state: &ApiState, id: &str, user_id: &str) -> Result<ArtifactRow> {
    fetch_row(&state.db, id)
        .await?
        .filter(|row| row.owner_id == user_id)
        .ok_or_else(ArtifactError::not_found)
}

async fn read(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Json<Value>> {
    let who = caller(&state, &headers).await?;
    let row = owned(&state, &id, &who.id).await?;
    Ok(Json(report(&state, &row).await?))
}

/// One row of the screen. Every resource has the same keys.
struct Resource {
    id: &'static str,
    enabled: bool,
    editable: bool,
    read: &'static str,
    write: &'static str,
    entries: Option<i64>,
    bytes: Option<i64>,
    people: Option<i64>,
    fields: Vec<String>,
}

impl Resource {
    fn json(mut self) -> Value {
        let truncated = self.fields.len() > MAX_FIELDS;
        self.fields.truncate(MAX_FIELDS);
        json!({
            "id": self.id,
            "enabled": self.enabled,
            "editable": self.editable,
            "read": self.read,
            "write": self.write,
            "entries": self.entries,
            "bytes": self.bytes,
            "people": self.people,
            "fields": self.fields,
            "fields_truncated": truncated,
        })
    }
}

async fn report(state: &ApiState, row: &ArtifactRow) -> Result<Value> {
    let db = &state.db;
    // The screen shows the live app, not what a waiting draft asks for.
    let row = &super::with_live_capabilities(db, row.clone()).await?;
    let (shared, shared_bytes, personal, personal_bytes, people) =
        sqlx::query_as::<_, (i64, i64, i64, i64, i64)>(
            "SELECT count(*) FILTER (WHERE scope = 'shared'), \
                    COALESCE(SUM(bytes) FILTER (WHERE scope = 'shared'), 0)::BIGINT, \
                    count(*) FILTER (WHERE scope = 'personal'), \
                    COALESCE(SUM(bytes) FILTER (WHERE scope = 'personal'), 0)::BIGINT, \
                    count(DISTINCT user_id) FILTER (WHERE scope = 'personal') \
             FROM artifact_storage WHERE artifact_id = $1",
        )
        .bind(&row.id)
        .fetch_one(db)
        .await?;
    let keys: Vec<String> = sqlx::query_scalar(
        "SELECT key FROM artifact_storage WHERE artifact_id = $1 AND scope = 'shared' ORDER BY key LIMIT $2",
    )
    .bind(&row.id)
    .bind(MAX_FIELDS as i64 + 1)
    .fetch_all(db)
    .await?;
    let mut rules = Vec::new();
    for action in [DataAction::Read, DataAction::Write] {
        let open = shared_data_open(db, &row.id, false, action).await?;
        rules.push(if open { "invited" } else { "owner" });
    }
    let stores = row
        .capabilities
        .get("storage")
        .and_then(Value::as_bool)
        .unwrap_or(false);

    let mut resources = vec![
        Resource {
            id: SHARED_DATA,
            enabled: stores,
            editable: true,
            read: rules[0],
            write: rules[1],
            entries: Some(shared),
            bytes: Some(shared_bytes),
            people: None,
            fields: keys,
        },
        // Other people's key names stay theirs: the owner gets counts only.
        Resource {
            id: "personal_data",
            enabled: stores,
            editable: false,
            read: "self",
            write: "self",
            entries: Some(personal),
            bytes: Some(personal_bytes),
            people: Some(people),
            fields: Vec::new(),
        },
    ];

    let settings = settings_for(db, row.org_id.as_deref()).await?;
    // The public routes' own gate: org on, links allowed, not taken down.
    let public_ok = settings.as_ref().map_or(true, |s| s.enabled)
        && policy(&row.subject(), settings.as_ref()).link_allowed
        && !crate::routes::share_links::subject_killed(db, Some(&row.id), None).await?;
    if let Some(form) = form(state, row, public_ok).await? {
        resources.push(form);
    }
    if let Some(site) = site(state, row, public_ok).await? {
        resources.push(site);
    }
    Ok(json!({
        "artifact_id": row.id,
        "visibility": row.visibility,
        "resources": resources.into_iter().map(Resource::json).collect::<Vec<_>>(),
    }))
}

/// Form answers. Anyone may send one while the form is on; nobody signed out
/// can read one. Answers sent on to a business workspace are read there.
async fn form(state: &ApiState, row: &ArtifactRow, public_ok: bool) -> Result<Option<Resource>> {
    let found = sqlx::query_as::<_, (bool, bool, Value, i64)>(
        "SELECT f.enabled AND (f.managed OR COALESCE(a.app_slug = f.handle AND a.app_pinned_version IS NOT NULL, false)), \
                f.destination IS NOT NULL OR EXISTS(SELECT 1 FROM svc_config s WHERE s.artifact_id = f.artifact_id), \
                f.spec, \
                (SELECT count(*) FROM hosted_form_receipts r WHERE r.artifact_id = f.artifact_id \
                   AND (r.answers IS NOT NULL OR f.destination IS NOT NULL)) \
                + (SELECT count(*) FROM svc_requests q WHERE q.artifact_id = f.artifact_id) \
         FROM hosted_forms f JOIN artifacts a ON a.id = f.artifact_id WHERE f.artifact_id = $1",
    )
    .bind(&row.id)
    .fetch_optional(&state.db)
    .await?;
    let Some((published, to_workspace, spec, answers)) = found else {
        return Ok(None);
    };
    let mut fields: Vec<String> = Vec::new();
    let forms = spec
        .get("forms")
        .and_then(Value::as_array)
        .into_iter()
        .flatten();
    for field in forms.filter_map(|f| f.get("fields")?.as_array()).flatten() {
        let Some(label) = field.get("label").and_then(Value::as_str) else {
            continue;
        };
        if !fields.iter().any(|known| known == label) {
            fields.push(label.to_string());
        }
    }
    let on = published && public_ok;
    Ok(Some(Resource {
        id: "form_answers",
        enabled: on,
        editable: false,
        read: if to_workspace { "workspace" } else { "owner" },
        write: if on { "anyone" } else { "nobody" },
        entries: Some(answers),
        bytes: None,
        people: None,
        fields,
    }))
}

/// The app's public website: its page, never its stored data.
async fn site(state: &ApiState, row: &ArtifactRow, public_ok: bool) -> Result<Option<Resource>> {
    let enabled: Option<bool> = sqlx::query_scalar(
        "SELECT s.enabled AND a.visibility = 'link' AND a.app_pinned_version IS NOT NULL \
         FROM hosted_sites s JOIN artifacts a ON a.id = s.artifact_id WHERE s.artifact_id = $1",
    )
    .bind(&row.id)
    .fetch_optional(&state.db)
    .await?;
    Ok(enabled.map(|enabled| {
        let on = enabled && public_ok;
        Resource {
            id: "site",
            enabled: on,
            editable: false,
            read: if on { "anyone" } else { "owner" },
            write: "owner",
            entries: None,
            bytes: None,
            people: None,
            fields: Vec::new(),
        }
    }))
}

// ---------------------------------------------------------------------------
// PUT
// ---------------------------------------------------------------------------

/// The user id of a person at a signed-in client. API keys, paired devices,
/// OAuth clients and agent calls are refused, as for erasing a computer: an
/// agent must not change who can read the data it works with.
async fn person(headers: &HeaderMap) -> Result<String> {
    let refused = || {
        ArtifactError::coded(
            StatusCode::FORBIDDEN,
            "person_required",
            "Sign in to Allternit yourself to change who can reach this data",
        )
    };
    super::app_handoff::refuse_app_origin(headers)?;
    if machine_marker(headers).is_some() {
        return Err(refused());
    }
    #[cfg(test)]
    if let Some(raw) = headers.get("x-test-caller").and_then(|v| v.to_str().ok()) {
        let who: Value = serde_json::from_str(raw).expect("x-test-caller is JSON");
        return Ok(who["id"].as_str().expect("x-test-caller.id").to_string());
    }
    match interactive_signer(headers).await {
        Ok(signer) => Ok(signer.id),
        Err(Fail::Refused(_)) => Err(refused()),
        Err(Fail::Api(error)) => Err(error.into()),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Rule {
    action: String,
    audience: String,
}

async fn set_rule(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    Path((id, resource)): Path<(String, String)>,
    body: Bytes,
) -> Result<Json<Value>> {
    let who = person(&headers).await?;
    let row = owned(&state, &id, &who).await?;
    if resource != SHARED_DATA {
        return Err(ArtifactError::unprocessable(
            "fixed_rule",
            "Only shared_data has a rule to change here",
        ));
    }
    let rule: Rule = parse_json(&body)?;
    if !matches!(rule.action.as_str(), "read" | "write")
        || !matches!(rule.audience.as_str(), "invited" | "owner")
    {
        return Err(ArtifactError::unprocessable(
            "invalid_rule",
            "action must be read or write, and audience must be invited or owner",
        ));
    }
    // The storage writers' lock: once this returns, no write that was let
    // through under the old rule is still on its way.
    let mut tx = state.db.begin().await?;
    sqlx::query("SELECT pg_advisory_xact_lock(hashtext($1))")
        .bind(&row.id)
        .execute(&mut *tx)
        .await?;
    sqlx::query(
        "INSERT INTO artifact_data_rules (artifact_id, resource, action, audience) \
         VALUES ($1, 'shared_data', $2, $3) \
         ON CONFLICT (artifact_id, resource, action) \
         DO UPDATE SET audience = EXCLUDED.audience, updated_at = now()",
    )
    .bind(&row.id)
    .bind(&rule.action)
    .bind(&rule.audience)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(Json(report(&state, &row).await?))
}

#[cfg(test)]
#[path = "artifact_data_access_tests.rs"]
mod tests;
