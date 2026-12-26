//! Approvals of automation steps in the Needs you list (contract section 11).
//!
//! The list can say no and can point to the review screen. It never says yes: one approval can
//! hold several texts, calls and app actions, and only `POST /automation/approvals/:id/decision`
//! takes a yes, after a proven person has seen all of it.

use super::approvals;
use super::engine::Engine;
use super::errors::FlowError;
use super::store;
use crate::auth::{AuthUser, OAuthAccessToken};
use crate::authority::adapters::{gate, Gate};
use crate::enterprise_auth::CredentialContext;
use crate::AppState;
use axum::http::{Extensions, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use chrono::Utc;
use rusqlite::{params, Connection};
use serde_json::{json, Value};
use std::sync::Arc;

pub const SUBKIND: &str = "flow_step";

/// One row for each approval that waits for this person.
pub fn collect(conn: &Connection, owner: &str) -> rusqlite::Result<Vec<Value>> {
    let mut query = conn.prepare(
        "SELECT a.id, a.run_id, a.step_id, a.hash, a.created_at, a.expires_at,
                COALESCE(json_extract(a.detail, '$.title'), ''),
                COALESCE(json_extract(r.definition, '$.name'), '')
         FROM flow_approvals a JOIN flow_runs r ON r.id = a.run_id AND r.owner = a.owner
         WHERE a.owner = ?1 AND a.state = 'pending'
           AND (a.expires_at IS NULL OR a.expires_at > ?2)",
    )?;
    let rows = query.query_map(params![owner, store::stamp(Utc::now())], |r| {
        let text = |i: usize| r.get::<_, String>(i);
        let (id, title, name) = (text(0)?, text(6)?, text(7)?);
        let at = text(4)?;
        let at = store::read_stamp(&at).map_or(at, |t| t.to_rfc3339());
        Ok(json!({
            "id": format!("approval:{id}"),
            "kind": "approval",
            "subkind": SUBKIND,
            "source": "automation",
            "botId": "",
            "botName": "",
            "threadId": null,
            "person": null,
            "title": title,
            "summary": format!("{name}: {title}"),
            "at": at,
            "expiresAt": r.get::<_, Option<String>>(5)?,
            "primary": { "action": "open", "label": "Review" },
            "actions": ["approve", "deny"],
            "approveInline": false,
            "contentHash": text(3)?,
            "detail": { "flow": {
                "runId": text(1)?, "stepId": text(2)?, "name": name, "approvalId": id,
            }},
        }))
    })?;
    rows.collect()
}

/// `POST /inbox/:id/approve` for one of these rows. `approve` is always refused.
pub async fn answer(
    state: &Arc<AppState>,
    found: &Extensions,
    headers: &HeaderMap,
    user: &AuthUser,
    item: &Value,
    approve: bool,
) -> Response {
    if approve {
        let refusal = json!({
            "error": "review_required", "code": "REVIEW_REQUIRED", "id": item["id"],
            "message": "Open this workflow approval to review everything in it. If you can't open \
                        it, update Allternit.",
        });
        return (StatusCode::CONFLICT, Json(refusal)).into_response();
    }
    // A bot, a run or a key can't answer for the person, not even with a no.
    let key = found.get::<CredentialContext>().is_some();
    if found.get::<OAuthAccessToken>().is_some()
        || matches!(gate(state, headers, user, key).await, Gate::Refuse(_))
    {
        return FlowError::new("forbidden_caller").into_response();
    }
    let Some(engine) = found.get::<Engine>() else {
        return FlowError::new("internal").into_response();
    };
    let id = item["detail"]["flow"]["approvalId"].as_str();
    match approvals::turn_down(&state.db, engine, &user.user_id, id.unwrap_or_default()) {
        Ok(()) => {
            Json(json!({ "id": item["id"], "result": { "state": "rejected" } })).into_response()
        }
        Err(e) => e.into_response(),
    }
}
