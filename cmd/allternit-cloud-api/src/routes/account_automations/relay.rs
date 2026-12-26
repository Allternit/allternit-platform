//! Starting a task on the computer it runs on, and reading one run from it
//! (contract section 10). Used by the person's route here and by
//! `/v1/automations`.

use std::collections::HashMap;
use std::sync::Arc;

use axum::{
    body::to_bytes,
    extract::{Path, State},
    http::{HeaderMap, StatusCode},
};
use base64::{engine::general_purpose::STANDARD, Engine as _};
use serde_json::{Map, Value};

use super::{answer, bytes, parse, path_id, person, runs, Answer, Body, Refusal};
use crate::error::ApiError;
use crate::routes::runtime_relay::{
    relay_request_no_wake, relay_signed_request_to_runtime_with, required_capability, NoWakeRelay,
    RelayRequest,
};
use crate::ApiState;

const MAX_ANSWER: usize = 4 * 1024 * 1024;
const MAX_KEY: usize = 128;

/// The computer a task runs on: `None` when this person has no such task,
/// `Some(None)` when no computer has been chosen for it.
pub(crate) async fn computer_of(
    db: &sqlx::PgPool,
    user: &str,
    id: &str,
) -> Result<Option<Option<String>>, sqlx::Error> {
    let found: Option<Option<String>> = sqlx::query_scalar(
        "SELECT definition->>'runsOn' FROM account_automations \
         WHERE id = $1 AND user_id = $2 AND deleted_at IS NULL",
    )
    .bind(id)
    .bind(user)
    .fetch_optional(db)
    .await?;
    Ok(found.map(|runs_on| runs_on.filter(|c| !c.is_empty())))
}

pub(crate) fn idempotency_key(headers: &HeaderMap) -> Result<&str, Refusal> {
    headers
        .get("idempotency-key")
        .and_then(|v| v.to_str().ok())
        .filter(|k| !k.is_empty() && k.len() <= MAX_KEY)
        .ok_or_else(|| Refusal::usage("an Idempotency-Key header of 1 to 128 characters is needed"))
}

/// Whether an API key may send this through the computer relay: it starts tasks
/// and reads them, and opens no terminal (contract section 10). It has to be
/// decided here, because the relay client on the computer signs every request in
/// with the computer's own token, so allternit-api no longer sees that it was a
/// key.
pub(crate) fn key_may_relay(method: &str, path: &str) -> bool {
    // Read as the computer will: its fetch resolves `/./`, `%2e%2e` and `\`, and
    // gizzi's router also reads `%70ty` as `pty`.
    let Ok(url) = url::Url::parse(&format!("http://computer{path}")) else {
        return false;
    };
    let Ok(route) = urlencoding::decode(url.path()) else {
        return false;
    };
    let route = route.to_ascii_lowercase();
    if opens_terminal(&route) {
        return false;
    }
    let reads = method.eq_ignore_ascii_case("GET");
    let posts = method.eq_ignore_ascii_case("POST");
    let parts: Vec<&str> = route.split('/').filter(|part| !part.is_empty()).collect();
    // The same routes answer with and without the prefix.
    let parts = match parts.as_slice() {
        ["api", "v1", rest @ ..] | ["api", rest @ ..] | ["v1", rest @ ..] => rest,
        rest => rest,
    };
    match parts {
        // Clicks and typing in a bot's live window are the person's own.
        [.., "window", "input"] => false,
        ["automation", "flows", _, "run"] if posts => true,
        // `automations` and `cron` are gizzi's own routes to the same routines.
        ["automation" | "automations", "routines" | "loops" | "goals", _, "run"]
        | ["cron", "jobs", _, "run"]
            if posts =>
        {
            true
        }
        ["account-automations", ..]
        | ["automation", "items" | "flows" | "runs" | "approvals" | "replay-jobs", ..]
        | ["automation" | "automations", "routines" | "loops" | "goals", ..]
        | ["cron", ..] => reads,
        _ => true,
    }
}

/// The same two things asked for as an MCP tool, where the path doesn't show it:
/// `/mcp/runtimes` and the app bridge. The computer refuses them to a key it can
/// see; through the relay it takes the call for the person's own.
pub(crate) fn key_may_call(path: &str, body: &[u8]) -> bool {
    const TOOLS: [&str; 2] = ["runtime_session_terminal", "runtime_session_window_input"];
    fn names_one(value: &Value) -> bool {
        match value {
            Value::Array(items) => items.iter().any(names_one),
            Value::Object(fields) => {
                let named = fields.get("name").and_then(Value::as_str);
                named.is_some_and(|name| TOOLS.contains(&name)) || fields.values().any(names_one)
            }
            _ => false,
        }
    }
    let to_mcp =
        urlencoding::decode(path).is_ok_and(|path| path.to_ascii_lowercase().contains("mcp"));
    !to_mcp || !serde_json::from_slice::<Value>(body).is_ok_and(|call| names_one(&call))
}

/// Whether this decoded, lower-case path leads to a shell on the computer.
fn opens_terminal(route: &str) -> bool {
    // A file or an app here may be called "terminal"; none of these opens one.
    // `/session-start` only names the folder a session begins in.
    let named = [
        "files/v2",
        "computer-files",
        "drive",
        "trash",
        "bot-routing/drive",
        "bar/apps",
        "session-start",
    ];
    let inside = |rest: &str| {
        named.iter().any(|name| {
            rest.strip_prefix(name)
                .is_some_and(|after| after.is_empty() || after.starts_with('/'))
        })
    };
    if route.strip_prefix("/api/v1/").is_some_and(inside) {
        return false;
    }
    // By segment too: `required_capability` looks for "provider" first.
    required_capability(route, "POST") == "runtime:terminal"
        || route
            .split('/')
            .any(|part| matches!(part, "terminal" | "pty" | "panes"))
}

/// The computer's refusal, or the relay's own when it never answered.
fn failure(status: StatusCode, body: &Value) -> Refusal {
    if let Some(code) = body["error"]["code"].as_str() {
        let refusal = Refusal::new(Refusal::known(code));
        return match body["error"].get("details") {
            Some(details) => refusal.details(details.clone()),
            None => refusal,
        };
    }
    Refusal::new(match status.as_u16() {
        502 | 504 => "computer_timeout",
        503 => "computer_offline",
        // No route there: that computer's Allternit predates tasks (section 14).
        404 | 405 => "not_available",
        _ => "internal",
    })
}

/// Relay one run request to the task's computer. Answers with the computer's
/// own status and `{run}`. The same `key` again returns the first run.
pub(crate) async fn start(
    state: &ApiState,
    user: &str,
    id: &str,
    key: &str,
    body: &[u8],
) -> Result<(StatusCode, Value), Refusal> {
    path_id(id, "atm_")?;
    let Some(computer) = computer_of(&state.db, user, id).await? else {
        return Err(Refusal::new("not_found"));
    };
    let Some(computer) = computer else {
        return Err(Refusal::new("computer_offline"));
    };
    let request = RelayRequest {
        method: "POST".to_string(),
        path: format!("/api/v1/automation/flows/{id}/run"),
        headers: HashMap::from([
            ("content-type".to_string(), "application/json".to_string()),
            ("idempotency-key".to_string(), key.to_string()),
        ]),
        body: STANDARD.encode(body),
        body_encoding: "base64".to_string(),
    };
    let response = relay_signed_request_to_runtime_with(
        &state.db,
        &state.contabo_runtime_service,
        &state.quota_service,
        &state.provisioning_service,
        user,
        &computer,
        request,
        &["content-type"],
        HashMap::new(),
    )
    .await
    .map_err(|error| match error {
        ApiError::DatabaseError(error) => Refusal::from(error),
        error => {
            tracing::warn!(%error, "account automations: the run could not be relayed");
            Refusal::new("computer_offline")
        }
    })?;
    let status = response.status();
    let answered = to_bytes(response.into_body(), MAX_ANSWER)
        .await
        .map_err(|_| Refusal::new("computer_timeout"))?;
    let answered: Value = serde_json::from_slice(&answered).unwrap_or(Value::Null);
    if !status.is_success() {
        return Err(failure(status, &answered));
    }
    // An answer without a run: we can't say whether it started.
    let Some(run) = runs::summary(&answered["run"]).filter(|run| run.automation_id == id) else {
        return Err(Refusal::new("computer_timeout"));
    };
    // Kept at once so the run can be read before the computer's next report.
    // The run has started, so a store error here is not the caller's failure.
    if let Err(error) = runs::remember(&state.db, user, &computer, &run).await {
        tracing::warn!(%error, "account automations: a started run was not recorded");
    }
    Ok((status, answered))
}

/// One run as its computer has it now, or `None` when it can't be asked.
/// Reading never wakes a computer.
pub(crate) async fn live_run(
    state: &ApiState,
    user: &str,
    computer: &str,
    run_id: &str,
) -> Option<Value> {
    let request = RelayRequest {
        method: "GET".to_string(),
        path: format!("/api/v1/automation/runs/{run_id}"),
        headers: HashMap::new(),
        body: String::new(),
        body_encoding: "base64".to_string(),
    };
    let relayed = relay_request_no_wake(&state.db, user, computer, request, HashMap::new()).await;
    let response = match relayed {
        Ok(NoWakeRelay::Response(response)) if response.status().is_success() => response,
        _ => return None,
    };
    let answered = to_bytes(response.into_body(), MAX_ANSWER).await.ok()?;
    let mut answered: Value = serde_json::from_slice(&answered).ok()?;
    Some(answered.get_mut("run")?.take())
}

/// `POST /api/v1/account-automations/:id/run`: the person's own start.
pub(super) async fn run(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
    body: Body,
) -> Answer {
    let user = person(&state, &headers).await?;
    let key = idempotency_key(&headers)?;
    let body = bytes(body)?;
    // The computer checks the fields.
    let _: Map<String, Value> = parse(&body)?;
    let (status, run) = start(&state, &user, &id, key, &body).await?;
    Ok(answer(status, run))
}
