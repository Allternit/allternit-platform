//! Run summaries a computer reports (or a start answers with), so the list
//! reads when it is off.

use std::collections::BTreeSet;
use std::sync::Arc;

use axum::{
    extract::{Path, State},
    http::{HeaderMap, Method, StatusCode, Uri},
    response::IntoResponse,
};
use chrono::{DateTime, Utc};
use serde::Deserialize;
use serde_json::{json, Map, Value};
use sqlx::{Postgres, Transaction};

use super::{answer, bytes, device, parse, path_id, person, time, valid_id, Answer, Body, Refusal};
use crate::ApiState;

const MAX_REPORT: usize = 100;
pub(crate) const KEEP: i64 = 50;
const STATES: [&str; 8] = [
    "queued",
    "running",
    "waiting",
    "needs_you",
    "done",
    "failed",
    "out_of_tries",
    "stopped",
];

pub(super) async fn list(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Answer {
    let user = person(&state, &headers).await?;
    path_id(&id, "atm_")?;
    let known: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM account_automations WHERE id = $1 AND user_id = $2 AND deleted_at IS NULL)",
    )
    .bind(&id)
    .bind(&user)
    .fetch_one(&state.db)
    .await?;
    if !known {
        return Err(Refusal::new("not_found"));
    }
    let runs: Vec<Value> = sqlx::query_scalar(
        "SELECT summary FROM account_automation_runs WHERE automation_id = $1 AND user_id = $2 \
         ORDER BY created_at DESC, run_id DESC LIMIT $3",
    )
    .bind(&id)
    .bind(&user)
    .bind(KEEP)
    .fetch_all(&state.db)
    .await?;
    Ok(answer(StatusCode::OK, json!({ "runs": runs })))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Report {
    runs: Vec<Value>,
}

pub(crate) struct Summary {
    pub(crate) run_id: String,
    pub(crate) automation_id: String,
    created_at: DateTime<Utc>,
    pub(crate) json: Value,
}

fn clip(value: &Value, max: usize) -> Value {
    match value.as_str() {
        Some(s) => Value::String(s.chars().filter(|c| *c != '\0').take(max).collect()),
        None => Value::Null,
    }
}

/// Keep only `fields` of an object, as short strings.
fn pick(value: &Value, fields: &[&str]) -> Value {
    let Some(from) = value.as_object() else {
        return Value::Null;
    };
    let mut out = Map::new();
    for field in fields {
        if let Some(v) = from.get(*field).filter(|v| v.is_string()) {
            out.insert((*field).to_string(), clip(v, 300));
        }
    }
    Value::Object(out)
}

/// Rebuilt from an allow-list: inputs, step results and message texts never
/// reach the account, even if a computer sends them.
pub(crate) fn summary(raw: &Value) -> Option<Summary> {
    let run_id = raw["id"].as_str().filter(|id| valid_id(id, "run_"))?;
    let automation_id = raw["automationId"]
        .as_str()
        .filter(|id| valid_id(id, "atm_"))?;
    let state = raw["state"].as_str().filter(|s| STATES.contains(s))?;
    let created_at = time(&raw["createdAt"])?;
    let when = |key: &str| {
        if time(&raw[key]).is_some() {
            raw[key].clone()
        } else {
            Value::Null
        }
    };
    let mut json = json!({
        "id": run_id,
        "automationId": automation_id,
        "automationName": clip(&raw["automationName"], 80),
        "definitionVersion": raw["definitionVersion"].as_i64()?,
        "state": state,
        "test": raw["test"].as_bool().unwrap_or(false),
        "start": pick(&raw["start"], &["kind", "source"]),
        "runsOn": clip(&raw["runsOn"], 128),
        "createdAt": when("createdAt"),
        "startedAt": when("startedAt"),
        "endedAt": when("endedAt"),
    });
    let optional: [(&str, &[&str]); 3] = [
        ("needsYou", &["reason", "stepId", "approvalId", "message"]),
        ("waiting", &["reason", "stepId", "until", "message"]),
        ("error", &["code", "message"]),
    ];
    for (key, fields) in optional {
        if raw[key].is_object() {
            json[key] = pick(&raw[key], fields);
        }
    }
    Some(Summary {
        run_id: run_id.to_string(),
        automation_id: automation_id.to_string(),
        created_at,
        json,
    })
}

async fn store(
    tx: &mut Transaction<'_, Postgres>,
    user: &str,
    runtime: &str,
    run: &Summary,
) -> Result<(), sqlx::Error> {
    // A run of a task this person doesn't have on the account is skipped,
    // and a run id another computer reported is left alone.
    sqlx::query(
        "INSERT INTO account_automation_runs (run_id, automation_id, user_id, runtime_id, summary, created_at) \
         SELECT $1::text, $2::text, $3::text, $4::text, $5::jsonb, $6::timestamptz \
         WHERE EXISTS (SELECT 1 FROM account_automations WHERE id = $2::text AND user_id = $3::text) \
         ON CONFLICT (run_id) DO UPDATE SET summary = EXCLUDED.summary \
         WHERE account_automation_runs.user_id = EXCLUDED.user_id \
           AND account_automation_runs.runtime_id = EXCLUDED.runtime_id \
           AND account_automation_runs.automation_id = EXCLUDED.automation_id",
    )
    .bind(&run.run_id)
    .bind(&run.automation_id)
    .bind(user)
    .bind(runtime)
    .bind(&run.json)
    .bind(run.created_at)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// Keep the newest [`KEEP`] runs of a task.
async fn trim(
    tx: &mut Transaction<'_, Postgres>,
    user: &str,
    automation_id: &str,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "DELETE FROM account_automation_runs WHERE automation_id = $1 AND user_id = $2 AND run_id NOT IN (\
           SELECT run_id FROM account_automation_runs WHERE automation_id = $1 AND user_id = $2 \
           ORDER BY created_at DESC, run_id DESC LIMIT $3)",
    )
    .bind(automation_id)
    .bind(user)
    .bind(KEEP)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// Store one run that a computer just answered with.
pub(crate) async fn remember(
    db: &sqlx::PgPool,
    user: &str,
    runtime: &str,
    run: &Summary,
) -> Result<(), sqlx::Error> {
    let mut tx = db.begin().await?;
    store(&mut tx, user, runtime, run).await?;
    trim(&mut tx, user, &run.automation_id).await?;
    tx.commit().await
}

pub(super) async fn report(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    method: Method,
    uri: Uri,
    body: Body,
) -> Answer {
    let body = bytes(body)?;
    let from = device(&state, &headers, &method, &uri, &body).await?;
    let report: Report = parse(&body)?;
    if report.runs.len() > MAX_REPORT {
        return Err(Refusal::usage("at most 100 runs in one report"));
    }
    let mut runs = Vec::with_capacity(report.runs.len());
    for (index, raw) in report.runs.iter().enumerate() {
        runs.push(
            summary(raw)
                .ok_or_else(|| Refusal::usage(&format!("runs[{index}] is not a run summary")))?,
        );
    }
    let mut tx = state.db.begin().await?;
    let mut touched = BTreeSet::new();
    for run in &runs {
        store(&mut tx, &from.user, &from.runtime, run).await?;
        touched.insert(run.automation_id.as_str());
    }
    for automation_id in touched {
        trim(&mut tx, &from.user, automation_id).await?;
    }
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT.into_response())
}
