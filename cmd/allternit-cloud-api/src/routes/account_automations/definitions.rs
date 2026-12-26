//! The account copy of a person's tasks and workflows: list, create, read,
//! save with a version check, delete.
//!
//! The checks here only refuse garbage. allternit-api's validator is the full
//! one and runs again before every run.

use std::collections::BTreeSet;
use std::sync::Arc;

use axum::{
    extract::{Path, Query, State},
    http::{HeaderMap, Method, StatusCode, Uri},
    response::IntoResponse,
};
use chrono::{DateTime, Utc};
use serde::Deserialize;
use serde_json::{json, Map, Value};
use sqlx::PgConnection;

use super::{
    answer, bytes, caller, has_nul, new_id, parse, path_id, rfc3339, valid_id, Answer, Body,
    Refusal,
};
use crate::routes::runtime_events::RUNTIME_ID_HEADER;
use crate::ApiState;

const MAX_BYTES: usize = 256 * 1024;
const MAX_PER_PERSON: i64 = 200;
const KEEP_VERSIONS: i64 = 50;
/// `id` and `version` are taken out first: see [`Draft`].
const FIELDS: [&str; 10] = [
    "format",
    "name",
    "enabled",
    "runsOn",
    "brain",
    "start",
    "inputs",
    "limits",
    "steps",
    "migratedFrom",
];
const KINDS: [&str; 14] = [
    "bot", "code", "app", "command", "if", "all", "wait", "ask", "text", "draft", "call", "iphone",
    "replay", "plan",
];
/// Longest text per step field, in characters.
const TEXT_LIMITS: [(&str, usize); 9] = [
    ("instructions", 8000),
    ("command", 4000),
    ("question", 500),
    ("body", 8000),
    ("purpose", 500),
    ("goal", 2000),
    ("subject", 200),
    ("shortcut", 80),
    ("brain", 200),
];

/// A definition without the two fields the server assigns.
struct Draft {
    id: Option<String>,
    version: Option<i64>,
    fields: Map<String, Value>,
}

impl Draft {
    fn stored(mut self, id: &str, version: i64) -> Value {
        self.fields.insert("id".to_string(), json!(id));
        self.fields.insert("version".to_string(), json!(version));
        Value::Object(self.fields)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Save {
    definition: Map<String, Value>,
}

/// Read `{definition}`, fill the fields that have a default, and check it.
fn draft(body: &[u8]) -> Result<Draft, Refusal> {
    let Save {
        definition: mut fields,
    } = parse(body)?;
    let id = match fields.remove("id") {
        None | Some(Value::Null) => None,
        Some(Value::String(id)) if valid_id(&id, "atm_") => Some(id),
        Some(_) => return Err(Refusal::usage("definition.id is not a task id")),
    };
    let version = match fields.remove("version") {
        None | Some(Value::Null) => None,
        Some(v) => match v.as_i64().filter(|v| (1..=1_000_000_000).contains(v)) {
            Some(v) => Some(v),
            None => return Err(Refusal::usage("definition.version is not a version")),
        },
    };
    for (key, value) in [
        ("enabled", json!(true)),
        ("runsOn", Value::Null),
        ("brain", Value::Null),
        ("inputs", json!([])),
        ("limits", json!({})),
        ("migratedFrom", Value::Null),
    ] {
        fields.entry(key).or_insert(value);
    }
    if let Some(limits) = fields.get_mut("limits").and_then(Value::as_object_mut) {
        limits.entry("maxRunsPerDay").or_insert(json!(20));
        limits.entry("maxStepsPerRun").or_insert(json!(100));
    }
    let (problems, unasked) = problems(&fields);
    if !problems.is_empty() {
        return Err(Refusal::new("invalid_definition").details(json!({ "problems": problems })));
    }
    if !unasked.is_empty() {
        return Err(Refusal::new("approval_step_missing").details(json!({ "problems": unasked })));
    }
    Ok(Draft {
        id,
        version,
        fields,
    })
}

fn problem(step: Option<&str>, field: &str, message: &str) -> Value {
    match step {
        Some(id) => json!({ "stepId": id, "field": field, "message": message }),
        None => json!({ "field": field, "message": message }),
    }
}

/// `^[a-z][a-z0-9_]{0,31}$`
fn short_name(id: &str) -> bool {
    id.len() <= 32
        && id.starts_with(|c: char| c.is_ascii_lowercase())
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}

fn chars(value: &Value, min: usize, max: usize) -> bool {
    value
        .as_str()
        .is_some_and(|s| s.trim().chars().count() >= min && s.chars().count() <= max)
}

fn null_or_text(value: &Value, max: usize) -> bool {
    value.is_null() || chars(value, 1, max)
}

fn within(value: &Value, min: i64, max: i64) -> bool {
    value.as_i64().is_some_and(|n| (min..=max).contains(&n))
}

fn strings(value: &Value) -> Vec<&str> {
    value
        .as_array()
        .map(|items| items.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default()
}

/// What is wrong with a definition, and the texts and calls nobody is asked about.
fn problems(fields: &Map<String, Value>) -> (Vec<Value>, Vec<Value>) {
    let whole = Value::Object(fields.clone());
    let mut out = Vec::new();
    if whole.to_string().len() > MAX_BYTES {
        out.push(problem(
            None,
            "definition",
            "This is over 256 KB. Shorten some steps.",
        ));
        return (out, Vec::new());
    }
    if has_nul(&whole) {
        out.push(problem(
            None,
            "definition",
            "This holds a character that can't be saved.",
        ));
    }
    if fields.keys().any(|k| !FIELDS.contains(&k.as_str())) {
        out.push(problem(
            None,
            "definition",
            "There is a field that isn't known.",
        ));
    }
    let mut check = |ok: bool, field: &str, message: &str| {
        if !ok {
            out.push(problem(None, field, message));
        }
    };
    check(whole["format"] == json!(1), "format", "format must be 1.");
    check(
        chars(&whole["name"], 1, 80),
        "name",
        "The name must be 1 to 80 characters.",
    );
    check(
        whole["enabled"].is_boolean(),
        "enabled",
        "enabled must be true or false.",
    );
    check(
        null_or_text(&whole["runsOn"], 128),
        "runsOn",
        "That computer isn't known.",
    );
    check(
        null_or_text(&whole["brain"], 200),
        "brain",
        "That brain isn't known.",
    );
    check(
        null_or_text(&whole["migratedFrom"], 200),
        "migratedFrom",
        "migratedFrom must be text.",
    );
    check(
        within(&whole["limits"]["maxRunsPerDay"], 1, 500),
        "limits.maxRunsPerDay",
        "Runs per day must be 1 to 500.",
    );
    check(
        within(&whole["limits"]["maxStepsPerRun"], 1, 200),
        "limits.maxStepsPerRun",
        "Steps per run must be 1 to 200.",
    );
    check(
        start_ok(&whole["start"]),
        "start",
        "That start can't be read.",
    );
    let inputs_ok = whole["inputs"].as_array().is_some_and(|inputs| {
        let names: BTreeSet<&str> = inputs.iter().filter_map(|i| i["name"].as_str()).collect();
        inputs.len() <= 10 && names.len() == inputs.len() && names.iter().all(|n| short_name(n))
    });
    check(
        inputs_ok,
        "inputs",
        "There can be at most 10 inputs, each with its own short lowercase name.",
    );
    let empty = Vec::new();
    let steps = whole["steps"].as_array().unwrap_or(&empty);
    check(
        (1..=50).contains(&steps.len()),
        "steps",
        "There must be 1 to 50 steps.",
    );
    let ids: BTreeSet<&str> = steps.iter().filter_map(|s| s["id"].as_str()).collect();
    check(
        ids.len() == steps.len() && ids.iter().all(|id| short_name(id)),
        "steps",
        "Every step needs its own short lowercase id.",
    );
    for step in steps {
        step_problems(step, &ids, &mut out);
    }
    let covered: Vec<&str> = steps
        .iter()
        .filter(|s| s["kind"] == "ask")
        .flat_map(|s| strings(&s["covers"]))
        .collect();
    let mut unasked = Vec::new();
    for step in steps {
        if step["kind"] == "text" || step["kind"] == "call" {
            let id = step["id"].as_str().unwrap_or_default();
            if covered.iter().filter(|c| **c == id).count() != 1 {
                unasked.push(problem(
                    Some(id),
                    "covers",
                    "A text or call needs a \"You say yes\" step before it.",
                ));
            }
        }
    }
    (out, unasked)
}

fn start_ok(start: &Value) -> bool {
    match start["kind"].as_str() {
        Some("time") => {
            let schedule = &start["schedule"];
            matches!(
                schedule["type"].as_str(),
                Some("once" | "interval" | "cron")
            ) && chars(&schedule["expression"], 1, 120)
                && chars(&schedule["timezone"], 1, 64)
        }
        Some("event") => matches!(
            start["source"].as_str(),
            Some("allternit" | "app" | "github" | "webhook" | "iphone")
        ),
        Some("ask") => true,
        _ => false,
    }
}

fn step_problems(step: &Value, ids: &BTreeSet<&str>, out: &mut Vec<Value>) {
    let id = step["id"].as_str();
    let mut check = |ok: bool, field: &str, message: &str| {
        if !ok {
            out.push(problem(id, field, message));
        }
    };
    check(
        step["kind"].as_str().is_some_and(|k| KINDS.contains(&k)),
        "kind",
        "That kind of step isn't known.",
    );
    check(
        chars(&step["title"], 1, 80),
        "title",
        "The title must be 1 to 80 characters.",
    );
    let after = strings(&step["after"]);
    check(
        step["after"]
            .as_array()
            .is_some_and(|a| a.len() == after.len())
            && after.iter().all(|a| ids.contains(a) && Some(*a) != id),
        "after",
        "This step comes after a step that isn't there.",
    );
    check(
        step["timeoutMinutes"].is_null() || within(&step["timeoutMinutes"], 1, 10080),
        "timeoutMinutes",
        "The time limit must be 1 to 10080 minutes.",
    );
    for (field, max) in TEXT_LIMITS {
        // A bot number text is shorter than one from the person's own phone.
        let max = match (field, step["kind"].as_str(), step["from"].as_str()) {
            ("body", Some("text"), Some("my_iphone" | "my_android")) => 4000,
            ("body", Some("text"), _) => 1600,
            _ => max,
        };
        check(
            step[field].is_null() || chars(&step[field], 0, max),
            field,
            "This is too long, or it isn't text.",
        );
    }
    check(
        step["args"].is_null() || step["args"].to_string().len() <= 32 * 1024,
        "args",
        "This is over 32 KB.",
    );
    check(
        step["reads"].is_null()
            || (matches!(step["reads"].as_str(), Some("web" | "apps"))
                && matches!(step["kind"].as_str(), Some("bot" | "code" | "plan"))),
        "reads",
        "A step can use the web or your apps, and only a bot, code or plan step.",
    );
}

/// A computer creates and changes only its own tasks: whoever controls one must
/// not give work to another (contract section 10.2). `caller` has verified the
/// signature for the id in this header.
fn own_task(device: bool, headers: &HeaderMap, runs_on: &[&Value]) -> Result<(), Refusal> {
    if !device {
        return Ok(());
    }
    let me = headers
        .get(RUNTIME_ID_HEADER)
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .unwrap_or_default();
    if runs_on.iter().all(|on| on.is_null() || **on == me) {
        return Ok(());
    }
    Err(Refusal {
        status: StatusCode::FORBIDDEN,
        code: "needs_person",
        message: "Make this change yourself in the Allternit app.",
        details: None,
    })
}

/// Lock and read a live definition.
async fn locked(
    db: &mut PgConnection,
    id: &str,
    user: &str,
) -> Result<Option<(i64, Value)>, Refusal> {
    Ok(sqlx::query_as(
        "SELECT version, definition FROM account_automations \
         WHERE id = $1 AND user_id = $2 AND deleted_at IS NULL FOR UPDATE",
    )
    .bind(id)
    .bind(user)
    .fetch_optional(db)
    .await?)
}

fn stale(current: Value) -> Refusal {
    Refusal::new("stale_version").details(json!({ "current": current }))
}

async fn remember_version(
    db: &mut PgConnection,
    id: &str,
    version: i64,
    definition: &Value,
) -> Result<(), Refusal> {
    sqlx::query(
        "INSERT INTO account_automation_versions (automation_id, version, definition) VALUES ($1, $2, $3)",
    )
    .bind(id)
    .bind(version)
    .bind(definition)
    .execute(&mut *db)
    .await?;
    sqlx::query(
        "DELETE FROM account_automation_versions WHERE automation_id = $1 AND version <= $2",
    )
    .bind(id)
    .bind(version - KEEP_VERSIONS)
    .execute(&mut *db)
    .await?;
    Ok(())
}

pub(super) async fn list(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    method: Method,
    uri: Uri,
) -> Answer {
    let who = caller(&state, &headers, &method, &uri, b"").await?;
    let rows: Vec<(Value, DateTime<Utc>)> = sqlx::query_as(
        "SELECT definition, updated_at FROM account_automations \
         WHERE user_id = $1 AND deleted_at IS NULL ORDER BY updated_at DESC, id",
    )
    .bind(&who.user)
    .fetch_all(&state.db)
    .await?;
    let automations: Vec<Value> = rows
        .into_iter()
        .map(|(definition, at)| json!({ "definition": definition, "updatedAt": rfc3339(at) }))
        .collect();
    Ok(answer(
        StatusCode::OK,
        json!({ "automations": automations }),
    ))
}

/// A person's new task gets its id here. A computer may send the id and version
/// its own allternit-api already assigned (made offline or signed out); sending
/// the same id again returns the stored task, and a deleted one stays deleted.
pub(super) async fn create(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    method: Method,
    uri: Uri,
    body: Body,
) -> Answer {
    let body = bytes(body)?;
    let who = caller(&state, &headers, &method, &uri, &body).await?;
    let draft = draft(&body)?;
    let (id, version) = match (who.device, &draft.id, draft.version) {
        (true, Some(id), version) => (id.clone(), version.unwrap_or(1)),
        (_, None, None) => (new_id("atm_"), 1),
        _ => return Err(Refusal::usage("a new task has no id or version")),
    };
    own_task(who.device, &headers, &[&draft.fields["runsOn"]])?;
    let definition = draft.stored(&id, version);
    let mut tx = state.db.begin().await?;
    let others: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM account_automations WHERE user_id = $1 AND deleted_at IS NULL AND id <> $2",
    )
    .bind(&who.user)
    .bind(&id)
    .fetch_one(&mut *tx)
    .await?;
    if others >= MAX_PER_PERSON {
        return Err(Refusal::usage("an account holds at most 200 tasks"));
    }
    let added = sqlx::query(
        "INSERT INTO account_automations (id, user_id, version, definition) VALUES ($1, $2, $3, $4) \
         ON CONFLICT (id) DO NOTHING",
    )
    .bind(&id)
    .bind(&who.user)
    .bind(version)
    .bind(&definition)
    .execute(&mut *tx)
    .await?
    .rows_affected();
    if added == 0 {
        let Some((_, stored)) = locked(&mut tx, &id, &who.user).await? else {
            return Err(Refusal::new("not_found"));
        };
        return Ok(answer(StatusCode::OK, json!({ "definition": stored })));
    }
    remember_version(&mut tx, &id, version, &definition).await?;
    tx.commit().await?;
    Ok(answer(
        StatusCode::CREATED,
        json!({ "definition": definition }),
    ))
}

pub(super) async fn fetch(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    method: Method,
    uri: Uri,
    Path(id): Path<String>,
) -> Answer {
    let who = caller(&state, &headers, &method, &uri, b"").await?;
    path_id(&id, "atm_")?;
    let row: Option<(Value, DateTime<Utc>)> = sqlx::query_as(
        "SELECT definition, updated_at FROM account_automations \
         WHERE id = $1 AND user_id = $2 AND deleted_at IS NULL",
    )
    .bind(&id)
    .bind(&who.user)
    .fetch_optional(&state.db)
    .await?;
    let Some((definition, at)) = row else {
        return Err(Refusal::new("not_found"));
    };
    let last: Option<(String, Value)> = sqlx::query_as(
        "SELECT run_id, summary FROM account_automation_runs \
         WHERE automation_id = $1 AND user_id = $2 ORDER BY created_at DESC, run_id DESC LIMIT 1",
    )
    .bind(&id)
    .bind(&who.user)
    .fetch_optional(&state.db)
    .await?;
    let last = last
        .map(|(run, summary)| json!({ "id": run, "state": summary["state"], "at": summary["createdAt"] }));
    Ok(answer(
        StatusCode::OK,
        json!({ "definition": definition, "updatedAt": rfc3339(at), "lastRun": last }),
    ))
}

pub(super) async fn update(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    method: Method,
    uri: Uri,
    Path(id): Path<String>,
    body: Body,
) -> Answer {
    let body = bytes(body)?;
    let who = caller(&state, &headers, &method, &uri, &body).await?;
    path_id(&id, "atm_")?;
    let draft = draft(&body)?;
    if draft.id.as_ref().is_some_and(|sent| *sent != id) {
        return Err(Refusal::usage("definition.id is another task"));
    }
    let Some(read) = draft.version else {
        return Err(Refusal::usage("definition.version is the version you read"));
    };
    let mut tx = state.db.begin().await?;
    let Some((version, current)) = locked(&mut tx, &id, &who.user).await? else {
        return Err(Refusal::new("not_found"));
    };
    if version != read {
        return Err(stale(current));
    }
    own_task(
        who.device,
        &headers,
        &[&current["runsOn"], &draft.fields["runsOn"]],
    )?;
    let definition = draft.stored(&id, version + 1);
    sqlx::query(
        "UPDATE account_automations SET version = $2, definition = $3, updated_at = now() WHERE id = $1",
    )
    .bind(&id)
    .bind(version + 1)
    .bind(&definition)
    .execute(&mut *tx)
    .await?;
    remember_version(&mut tx, &id, version + 1, &definition).await?;
    tx.commit().await?;
    Ok(answer(StatusCode::OK, json!({ "definition": definition })))
}

#[derive(Deserialize)]
pub(super) struct Remove {
    version: Option<i64>,
}

/// Deleting also ends every approval and waiting yes of the task: those
/// queries skip a deleted one (`approvals::LIVE`).
pub(super) async fn remove(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    method: Method,
    uri: Uri,
    Path(id): Path<String>,
    query: Option<Query<Remove>>,
) -> Answer {
    let who = caller(&state, &headers, &method, &uri, b"").await?;
    path_id(&id, "atm_")?;
    let Some(read) = query.and_then(|q| q.0.version) else {
        return Err(Refusal::usage("version is the version you read"));
    };
    let mut tx = state.db.begin().await?;
    let Some((version, current)) = locked(&mut tx, &id, &who.user).await? else {
        return Err(Refusal::new("not_found"));
    };
    if version != read {
        return Err(stale(current));
    }
    sqlx::query(
        "UPDATE account_automations SET deleted_at = now(), updated_at = now() WHERE id = $1",
    )
    .bind(&id)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT.into_response())
}
