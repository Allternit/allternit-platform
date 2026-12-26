//! `/v1/automations`: a key starts the project owner's tasks and workflows and
//! reads their runs (contract section 10.2). It never creates, edits or
//! approves one: there is no route here for that, and the account and computer
//! routes that do refuse API keys.
//!
//! No answer carries approval detail, step results or a computer's free text:
//! every run is rebuilt field by field ([`public_run`]).

use std::sync::Arc;

use axum::{
    extract::{Path, State},
    http::{HeaderMap, StatusCode},
    routing::{get, post},
    Json,
};
use serde::Deserialize;
use serde_json::{json, Map, Value};

use super::{ApiJson, Page, PlatformCaller, PlatformError, RouteTable};
use crate::routes::account_automations::{relay, runs, Refusal};
use crate::ApiState;

pub const SCOPE: &str = "automations";
/// The most one person's account holds.
const MAX_TASKS: i64 = 200;
const MAX_TEXT: usize = 2000;

pub fn register(table: RouteTable) -> RouteTable {
    table
        .add("/v1/automations", &["GET"], get(list))
        .add("/v1/automations/:id/run", &["POST"], post(run))
        .add("/v1/automations/:id/runs", &["GET"], get(list_runs))
        .add("/v1/automations/runs/:runId", &["GET"], get(get_run))
}

/// Scope, then the binding: tasks belong to the project owner, so a key bound
/// to one end-customer account never reaches them.
fn gate(caller: &PlatformCaller) -> Result<(), PlatformError> {
    caller.require(SCOPE)?;
    if caller.account_id.is_some() {
        return Err(PlatformError::permission(
            "account_bound_key",
            "This API key is bound to one account. Automations belong to the project owner; use an unbound key.",
        ));
    }
    Ok(())
}

/// The same code and message as `/api/v1`, in the `/v1` envelope.
impl From<Refusal> for PlatformError {
    fn from(refusal: Refusal) -> Self {
        let mut error = PlatformError::api_error(refusal.code, refusal.message);
        error.status = refusal.status;
        error.kind = match refusal.status {
            StatusCode::FORBIDDEN => "permission_error",
            StatusCode::NOT_FOUND => "not_found_error",
            StatusCode::CONFLICT => "conflict_error",
            StatusCode::TOO_MANY_REQUESTS => "rate_limit_error",
            StatusCode::BAD_REQUEST | StatusCode::UNPROCESSABLE_ENTITY => "invalid_request_error",
            _ => "api_error",
        };
        error
    }
}

fn not_found() -> PlatformError {
    Refusal::new("not_found").into()
}

async fn list(
    State(state): State<Arc<ApiState>>,
    caller: PlatformCaller,
) -> Result<Json<Page<Value>>, PlatformError> {
    gate(&caller)?;
    let rows: Vec<(String, Value)> = sqlx::query_as(
        "SELECT id, definition FROM account_automations WHERE user_id = $1 AND deleted_at IS NULL \
         ORDER BY updated_at DESC, id LIMIT $2",
    )
    .bind(&caller.owner_user_id)
    .bind(MAX_TASKS)
    .fetch_all(&state.db)
    .await?;
    let data = rows
        .into_iter()
        .map(|(id, definition)| {
            json!({
                "id": id,
                "name": definition["name"],
                "enabled": definition["enabled"].as_bool().unwrap_or(true),
            })
        })
        .collect();
    Ok(Json(Page {
        data,
        has_more: false,
        next_cursor: None,
    }))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RunBody {
    inputs: Option<Map<String, Value>>,
    text: Option<String>,
}

async fn run(
    State(state): State<Arc<ApiState>>,
    caller: PlatformCaller,
    headers: HeaderMap,
    Path(id): Path<String>,
    ApiJson(body): ApiJson<RunBody>,
) -> Result<(StatusCode, Json<Value>), PlatformError> {
    gate(&caller)?;
    let key = relay::idempotency_key(&headers)
        .map_err(|refusal| PlatformError::from(refusal).with_param("Idempotency-Key"))?;
    let mut relayed = json!({ "source": "api" });
    if let Some(inputs) = body.inputs {
        relayed["inputs"] = Value::Object(inputs);
    }
    if let Some(text) = body.text {
        if text.chars().count() > MAX_TEXT {
            return Err(PlatformError::invalid_request(
                "usage",
                "text is at most 2000 characters.",
            )
            .with_param("text"));
        }
        relayed["text"] = Value::String(text);
    }
    let (_, answered) = relay::start(
        &state,
        &caller.owner_user_id,
        &id,
        key,
        relayed.to_string().as_bytes(),
    )
    .await?;
    let run = &answered["run"];
    Ok((
        StatusCode::ACCEPTED,
        Json(json!({ "id": run["id"], "state": run["state"] })),
    ))
}

/// A `RunSummary` for a key: ids, states, times and codes. `steps` is `null`
/// when the computer couldn't be asked.
fn public_run(summary: &Value, steps: Option<&Value>) -> Value {
    let mut out = Map::new();
    for field in [
        "id",
        "automationId",
        "automationName",
        "definitionVersion",
        "state",
        "test",
        "start",
        "runsOn",
        "createdAt",
        "startedAt",
        "endedAt",
    ] {
        out.insert(field.to_string(), summary[field].clone());
    }
    for (field, keep) in [
        ("needsYou", &["reason", "stepId"][..]),
        ("waiting", &["reason", "stepId", "until"][..]),
        ("error", &["code"][..]),
    ] {
        if summary[field].is_object() {
            out.insert(field.to_string(), only(&summary[field], keep));
        }
    }
    let steps = steps.and_then(Value::as_array).map(|steps| {
        steps
            .iter()
            .map(|step| {
                let mut kept = only(step, &["stepId", "state", "tries", "startedAt", "endedAt"]);
                if step["error"].is_object() {
                    kept["error"] = only(&step["error"], &["code"]);
                }
                kept
            })
            .collect::<Vec<_>>()
    });
    out.insert("steps".to_string(), json!(steps));
    Value::Object(out)
}

/// The named fields that are short strings or numbers.
fn only(from: &Value, fields: &[&str]) -> Value {
    let kept: Map<String, Value> = fields
        .iter()
        .filter_map(|field| {
            let value = &from[*field];
            let short = value.as_str().is_some_and(|s| s.len() <= 128) || value.is_number();
            short.then(|| (field.to_string(), value.clone()))
        })
        .collect();
    Value::Object(kept)
}

async fn list_runs(
    State(state): State<Arc<ApiState>>,
    caller: PlatformCaller,
    Path(id): Path<String>,
) -> Result<Json<Page<Value>>, PlatformError> {
    gate(&caller)?;
    if relay::computer_of(&state.db, &caller.owner_user_id, &id)
        .await?
        .is_none()
    {
        return Err(not_found());
    }
    let summaries: Vec<Value> = sqlx::query_scalar(
        "SELECT summary FROM account_automation_runs WHERE automation_id = $1 AND user_id = $2 \
         ORDER BY created_at DESC, run_id DESC LIMIT $3",
    )
    .bind(&id)
    .bind(&caller.owner_user_id)
    .bind(runs::KEEP)
    .fetch_all(&state.db)
    .await?;
    // The account keeps summaries only; step states come from one run at a time.
    let data = summaries
        .iter()
        .map(|summary| {
            let mut run = public_run(summary, None);
            if let Some(fields) = run.as_object_mut() {
                fields.remove("steps");
            }
            run
        })
        .collect();
    Ok(Json(Page {
        data,
        has_more: false,
        next_cursor: None,
    }))
}

async fn get_run(
    State(state): State<Arc<ApiState>>,
    caller: PlatformCaller,
    Path(run_id): Path<String>,
) -> Result<Json<Value>, PlatformError> {
    gate(&caller)?;
    // Only a run the account knows, of this owner's task: that also fixes which
    // computer to ask, and keeps the id safe to put in a path.
    let found: Option<(String, Value)> = sqlx::query_as(
        "SELECT r.runtime_id, r.summary FROM account_automation_runs r \
         JOIN account_automations a ON a.id = r.automation_id \
         WHERE r.run_id = $1 AND r.user_id = $2 AND a.user_id = $2 AND a.deleted_at IS NULL",
    )
    .bind(&run_id)
    .bind(&caller.owner_user_id)
    .fetch_optional(&state.db)
    .await?;
    let Some((computer, stored)) = found else {
        return Err(not_found());
    };
    let live = relay::live_run(&state, &caller.owner_user_id, &computer, &run_id).await;
    if let Some(live) = &live {
        if let Some(now) = runs::summary(live).filter(|now| now.run_id == run_id) {
            return Ok(Json(public_run(&now.json, live.get("steps"))));
        }
    }
    Ok(Json(public_run(&stored, None)))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A computer's whole `run` holds every text it sends.
    #[test]
    fn a_run_answer_carries_no_message_text() {
        let whole = json!({
            "id": "run_abcdefgh", "automationId": "atm_abcdefgh", "automationName": "Chase invoices",
            "definitionVersion": 1, "state": "needs_you", "createdAt": "2026-12-28T14:00:00Z",
            "needsYou": { "reason": "approval", "stepId": "ask", "approvalId": "apv_abcdefgh", "message": "SECRET" },
            "error": { "code": "step_failed", "message": "SECRET" },
            "inputs": { "text": "SECRET" },
            "definition": { "steps": [{ "body": "SECRET" }] },
            "steps": [{ "stepId": "send", "state": "failed", "tries": 1, "result": { "body": "SECRET" },
                        "detail": "SECRET", "error": { "code": "opted_out", "message": "SECRET" } }],
            "effects": [{ "effectId": "eff_abcdefgh", "stepId": "send", "state": "sent", "action": "SECRET" }],
        });
        let out = public_run(&whole, whole.get("steps"));
        assert!(!out.to_string().contains("SECRET"), "{out}");
        assert!(
            out.get("needsYou")
                .is_some_and(|n| n.get("approvalId").is_none()),
            "{out}"
        );
        assert_eq!(out["steps"][0]["error"], json!({ "code": "opted_out" }));
    }
}
