use axum::{
    body::Body,
    extract::{Extension, Query, State},
    http::{HeaderMap, StatusCode},
    response::{
        sse::{Event, KeepAlive, Sse},
        IntoResponse, Response,
    },
    routing::{any, get, post},
    Json, Router,
};
use futures::StreamExt;
use once_cell::sync::Lazy;
use rusqlite::{params, OptionalExtension};
use serde::Deserialize;
use serde_json::json;
use std::{collections::HashMap, convert::Infallible, sync::Arc, sync::Mutex};
use tracing::{info, warn};
use uuid::Uuid;

use crate::agent_preferences_routes::{load_preferences_row, user_profile_block, UserProfile};
use crate::answer_shapes::{answer_shapes_block, has_answer_shapes};
use crate::agent_session_routes::gizzi_client;
use crate::agent_workspace_paths::workspace_dir_for;
use crate::auth::AuthUser;
use crate::config::build_gizzi_harness_for_provider;
use crate::gizzi_chat_stream::{
    configure_harness_on_gizzi, cowork_turn_finish, cowork_turn_finish_frame, gizzi_error_text,
};
use crate::{default_model, AppState};

/// In-memory map from platform chatId → (Gizzi session ID, last applied
/// permission mode). Gizzi generates its own session IDs, so we cache the
/// mapping for the lifetime of the API process; the cached mode lets us skip
/// re-pushing an unchanged mode while guaranteeing every session runs under
/// the mode the client requested.
static GIZZI_CHAT_SESSIONS: Lazy<Mutex<HashMap<String, (String, String)>>> =
    Lazy::new(|| Mutex::new(HashMap::new()));

/// Normalize the client's requested permission mode. Only the modes the
/// allternit surfaces expose are accepted (Chat's Auto · Ask · Read-only pill
/// sends `auto`/`default`/`plan`; Code also sends `acceptEdits`); anything
/// absent or unrecognized falls back to "default" (gizzi's ask-before-write
/// behavior).
fn parse_permission_mode(body: &serde_json::Value) -> &'static str {
    match body
        .get("permissionMode")
        .or_else(|| body.get("codePermissionMode"))
        .and_then(|v| v.as_str())
    {
        Some("auto") => "auto",
        Some("default") => "default",
        Some("acceptEdits") => "acceptEdits",
        Some("plan") => "plan",
        _ => "default",
    }
}

/// Whether a turn gets the user's Cowork settings (instructions, files
/// folder, trusted folders). Cowork is folded into Chat, so every chat does:
/// new chats are stored as `chat`, older ones as `cowork`, and a chat whose
/// surface was never stored counts as chat. Code/design/browser sessions do
/// not. `bot_is_main` is `None` for a plain (non-bot) turn; a bot turn only
/// qualifies when it runs as the user's main bot (every chat does).
fn applies_cowork_prefs(origin_surface: Option<&str>, bot_is_main: Option<bool>) -> bool {
    matches!(origin_surface, None | Some("chat") | Some("cowork")) && bot_is_main.unwrap_or(true)
}

async fn create_gizzi_chat_session(
    client: &reqwest::Client,
    gizzi: &str,
    chat_id: &str,
    agent_id: Option<&str>,
    run_id: Option<&str>,
) -> Result<String, String> {
    {
        let lock = GIZZI_CHAT_SESSIONS.lock().map_err(|e| e.to_string())?;
        if let Some((id, _)) = lock.get(chat_id) {
            return Ok(id.clone());
        }
    }

    // Sessions created via /api/v1/agent-sessions already exist in Gizzi (that
    // router proxies creation there). If chat_id is such a session, use it
    // directly — forking a second Gizzi session here made streamed messages land
    // in a different session than the one GET /agent-sessions/:id/messages reads,
    // so threads looked empty and history vanished on reload.
    if chat_id.starts_with("ses") {
        if let Ok(resp) = client
            .get(format!("{}/session/{}", gizzi, chat_id))
            .send()
            .await
        {
            if resp.status().is_success() {
                let mut lock = GIZZI_CHAT_SESSIONS.lock().map_err(|e| e.to_string())?;
                lock.insert(chat_id.to_string(), (chat_id.to_string(), String::new()));
                return Ok(chat_id.to_string());
            }
        }
    }

    // The x-allternit-agent-id / x-allternit-run-id headers bind the new gizzi
    // session to its Allternit agent/run so gizzi's agent-event-bridge can
    // attribute permission/question events back to this agent (see
    // cmd/gizzi-code/src/runtime/services/agent-event-bridge.ts).
    let mut req = client
        .post(format!("{}/session", gizzi))
        // `surface` marks this as an app session in gizzi, so auto mode keeps
        // asking before deletes/payments/signing and question cards work
        // (gizzi `PermissionNext.isAppSession`).
        .json(&json!({ "title": format!("Allternit chat {}", chat_id), "surface": "chat" }));
    if let Some(agent_id) = agent_id {
        req = req.header("x-allternit-agent-id", agent_id);
    }
    if let Some(run_id) = run_id {
        req = req.header("x-allternit-run-id", run_id);
    }
    let resp = req
        .send()
        .await
        .map_err(|e| format!("failed to create gizzi session: {}", e))?;

    if !resp.status().is_success() {
        return Err(format!("gizzi session creation failed: {}", resp.status()));
    }

    let body = resp
        .json::<serde_json::Value>()
        .await
        .map_err(|e| format!("failed to parse gizzi session response: {}", e))?;
    body.get("id")
        .and_then(|v| v.as_str())
        .ok_or_else(|| "gizzi session response missing id".to_string())
        .map(str::to_string)
}

async fn get_or_create_gizzi_session(
    client: &reqwest::Client,
    gizzi: &str,
    chat_id: &str,
    permission_mode: &str,
    agent_id: Option<&str>,
    run_id: Option<&str>,
) -> Result<String, String> {
    let cached = {
        let lock = GIZZI_CHAT_SESSIONS.lock().map_err(|e| e.to_string())?;
        lock.get(chat_id).cloned()
    };

    let (session_id, cached_mode) = match cached {
        Some(entry) => entry,
        None => {
            // Sessions created via /api/v1/agent-sessions already exist in
            // Gizzi (that router proxies creation there). If chat_id is such
            // a session, use it directly — forking a second Gizzi session
            // here made streamed messages land in a different session than
            // the one GET /agent-sessions/:id/messages reads, so threads
            // looked empty and history vanished on reload.
            let id = if chat_id.starts_with("ses") {
                match client
                    .get(format!("{}/session/{}", gizzi, chat_id))
                    .send()
                    .await
                {
                    Ok(resp) if resp.status().is_success() => chat_id.to_string(),
                    _ => create_gizzi_chat_session(client, gizzi, chat_id, agent_id, run_id).await?,
                }
            } else {
                create_gizzi_chat_session(client, gizzi, chat_id, agent_id, run_id).await?
            };
            // An empty cached mode forces the mode sync below, so a session
            // we have never configured always gets its mode pushed once.
            (id, String::new())
        }
    };

    // Enforce the requested permission mode server-side BEFORE any message
    // streams. A runtime that rejects the mode endpoint is a runtime without
    // server-side permission enforcement — fail closed rather than stream
    // unguarded tool calls past the user's chosen mode.
    if cached_mode != permission_mode {
        match client
            .put(format!("{}/permission/mode/{}", gizzi, session_id))
            .json(&json!({ "mode": permission_mode }))
            .send()
            .await
        {
            Ok(resp) if resp.status().is_success() => {
                let mut lock = GIZZI_CHAT_SESSIONS.lock().map_err(|e| e.to_string())?;
                lock.insert(
                    chat_id.to_string(),
                    (session_id.clone(), permission_mode.to_string()),
                );
            }
            Ok(resp) => {
                let status = resp.status();
                warn!(status = %status, chat_id = %chat_id, "gizzi rejected permission-mode set");
                return Err(format!(
                    "gizzi runtime lacks permission-mode enforcement (mode set rejected with status {})",
                    status
                ));
            }
            Err(e) => {
                warn!(error = %e, chat_id = %chat_id, "failed to set gizzi permission mode");
                return Err(format!(
                    "failed to enforce permission mode on the agent runtime: {}",
                    e
                ));
            }
        }
    }

    Ok(session_id)
}

/// Store a coding-session permission ask (one `cowork_approvals` row, keyed by
/// the gizzi request id) and, the first time, ledger `approval.requested` for
/// the cloud. Idempotent: gizzi may re-publish the ask after an SSE replay.
/// The row shows in the Needs-you inbox as `permission:<id>`.
pub(crate) fn record_gizzi_permission_ask(conn: &rusqlite::Connection, user_id: &str, request_id: &str, content: &str) -> Result<bool, rusqlite::Error> {
    let fresh = conn.execute(
        "INSERT OR IGNORE INTO cowork_approvals (id, user_id, content, source) VALUES (?1, ?2, ?3, 'gizzi-permission')",
        params![request_id, user_id, content],
    )? == 1;
    if fresh {
        // Owner ledger → the cloud event backbone (approval.requested).
        let _ = crate::runtime_events::record_user_event(
            conn,
            user_id,
            "approval.requested",
            None,
            &serde_json::json!({ "approvalId": request_id, "source": "gizzi-permission" }),
            Some(&format!("approval:{request_id}:requested")),
        );
    }
    Ok(fresh)
}

/// Shape a gizzi `permission.asked` event's properties into the JSON payload
/// stored in `cowork_approvals.content`. Keys match what the ApprovalGate
/// poller reads (actionId, sessionId, riskLevel, summary, details) plus the
/// raw gizzi fields the decide route needs to relay the decision back to the
/// runtime (requestId) and the modal renders with (toolName, patterns,
/// always, messageId).
/// The `metadata` of the chat stream's `tool_permission` frame: what the
/// composer's approval card renders. Carries the ask's own card content
/// (subscription / projectSend / summary) and, for `run_code`, the script,
/// language and input files so the card shows what will run (the web's
/// ComposerPermissionInfoBar / RunCodeDetail).
pub(crate) fn tool_permission_frame_metadata(
    session_id: &str,
    request_id: &str,
    props: &serde_json::Value,
) -> serde_json::Value {
    let permission = props.get("permission").and_then(|v| v.as_str());
    let meta = |key: &str| {
        props
            .pointer(&format!("/metadata/{key}"))
            .cloned()
            .unwrap_or(serde_json::Value::Null)
    };
    let mut out = json!({
        "sessionId": session_id,
        "patterns": props.get("patterns").cloned().unwrap_or_else(|| json!([])),
        "requestId": request_id,
        "grantKey": permission.and_then(crate::task_grants::approval_grant_key),
        // D16 cards (send / provider question) render from this.
        "subscription": meta("subscription"),
        // Bot-to-project sends: the card shows the project and message.
        "projectSend": meta("projectSend"),
        "summary": meta("summary"),
    });
    if permission == Some("run_code") {
        for key in ["code", "language", "files", "code_truncated"] {
            let value = meta(key);
            if !value.is_null() {
                out[key] = value;
            }
        }
    }
    out
}

/// gizzi's ask before a saved login is filled in (`CREDENTIAL_PERMISSION` in its needs-you.ts).
pub(crate) const LOGIN_PERMISSION: &str = "computer.credential";

pub(crate) fn gizzi_permission_approval_content(props: &serde_json::Value) -> serde_json::Value {
    let permission = props
        .get("permission")
        .and_then(|v| v.as_str())
        .unwrap_or("tool_use");
    let request_id = props.get("id").and_then(|v| v.as_str()).unwrap_or("");
    let session_id = props.get("sessionID").and_then(|v| v.as_str()).unwrap_or("");
    let patterns: Vec<&str> = props
        .get("patterns")
        .and_then(|v| v.as_array())
        .map(|arr| arr.iter().filter_map(|p| p.as_str()).collect())
        .unwrap_or_default();
    let always: Vec<&str> = props
        .get("always")
        .and_then(|v| v.as_array())
        .map(|arr| arr.iter().filter_map(|p| p.as_str()).collect())
        .unwrap_or_default();
    let metadata = props.get("metadata").cloned().unwrap_or_else(|| json!({}));
    let tool_name = metadata
        .get("toolName")
        .or_else(|| metadata.get("tool"))
        .and_then(|v| v.as_str())
        .unwrap_or(permission)
        .to_string();
    let message_id = props
        .pointer("/tool/messageID")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();

    if permission == crate::subscription_routes::SUBSCRIPTION_PERMISSION {
        return subscription_approval_content(request_id, session_id, &patterns, &message_id, &metadata);
    }
    if permission == crate::project_send_tools::PROJECT_SEND_PERMISSION {
        return crate::project_send_tools::approval_content(request_id, session_id, &patterns, &message_id, &metadata);
    }

    // A login fill: the computer approval behind this ask, so the person's yes here covers it too
    // (`aci_routes::approve_login_behind_prompt`).
    let login_approval = (permission == LOGIN_PERMISSION).then(|| metadata.get("approval_id").cloned()).flatten();

    json!({
        "actionId": request_id,
        "sessionId": session_id,
        "riskLevel": "medium",
        "loginApprovalId": login_approval,
        "summary": format!("{} requested by {}", permission, tool_name),
        "details": {
            "actionType": permission,
            "target": patterns.join(", "),
            "consequence": "The agent is waiting on your approval to run this tool; the turn stays parked until you approve or reject.",
        },
        "toolName": tool_name,
        "patterns": patterns,
        "requestId": request_id,
        "always": always,
        "messageId": message_id,
        // One-task grant: the card offers "Allow for this task" when this class may be
        // granted (never subscription / mcp_app / payment / sign / delete).
        "grantKey": crate::task_grants::approval_grant_key(permission),
        "scopes": if crate::task_grants::approval_grant_key(permission).is_some() { json!(["once", "task"]) } else { json!(["once"]) },
    })
}

/// D16 card content for a gizzi `subscription` ask: a fabric task an agent,
/// tool or bot prepared (`kind: "send"`), or a provider question from a
/// running task (`kind: "question"`). Never offers "always": each one is
/// its own human act. `subscription` carries what the card shows.
fn subscription_approval_content(
    request_id: &str,
    session_id: &str,
    patterns: &[&str],
    message_id: &str,
    metadata: &serde_json::Value,
) -> serde_json::Value {
    let mut sub = metadata.get("subscription").cloned().unwrap_or_else(|| json!({}));
    // D16 task binding: approving binds the human action to `subscription.task`,
    // so what the card shows is derived from it — the provider and the prompt
    // preview are the task's, never a separate runtime-supplied copy.
    if let Some(task) = sub.get("task").cloned() {
        if let Some(provider) = task.get("provider").and_then(|v| v.as_str()) {
            if sub.get("provider").and_then(|v| v.as_str()) != Some(provider) {
                // A display name for another provider would misname it.
                if let Some(obj) = sub.as_object_mut() {
                    obj.remove("providerName");
                }
                sub["provider"] = json!(provider);
            }
        }
        if let Some(prompt) = task.get("prompt").and_then(|v| v.as_str()) {
            const PREVIEW_CHARS: usize = 4000;
            sub["prompt"] = json!(prompt.chars().take(PREVIEW_CHARS).collect::<String>());
            sub["truncated"] = json!(prompt.chars().count() > PREVIEW_CHARS);
        }
    }
    let text = |key: &str| sub.get(key).and_then(|v| v.as_str()).unwrap_or("").to_string();
    let provider = text("provider");
    let name = {
        let n = text("providerName");
        if n.is_empty() { if provider.is_empty() { "your".to_string() } else { provider.clone() } } else { n }
    };
    let question = text("kind") == "question";
    let (summary, consequence) = if question {
        let q = text("question");
        (
            if q.is_empty() { format!("{name} needs an answer") } else { format!("{name} asks: {q}") },
            format!("The {name} task is paused until you answer. Nothing is answered for you."),
        )
    } else {
        // A tool-belt task says what it does ("Create a presentation with
        // your ChatGPT subscription: …"); a plain send says where it goes.
        let summary = metadata
            .get("summary")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| format!("Send to your {name} subscription"));
        (
            summary,
            format!("An agent prepared this for your {name} subscription. It is only sent if you confirm."),
        )
    };
    json!({
        "actionId": request_id,
        "sessionId": session_id,
        "riskLevel": "high",
        "summary": summary,
        "details": {
            "actionType": crate::subscription_routes::SUBSCRIPTION_PERMISSION,
            "target": name,
            "consequence": consequence,
        },
        "toolName": crate::subscription_routes::SUBSCRIPTION_PERMISSION,
        "patterns": patterns,
        "requestId": request_id,
        "always": [],
        "messageId": message_id,
        "subscription": sub,
    })
}

pub(crate) fn gizzi_base() -> String {
    // Without a loaded app config (tests, tools) still honour
    // TERMINAL_SERVER_URL, the same override the config itself applies first.
    crate::APP_CONFIG
        .get()
        .map(|c| c.terminal_server_url())
        .or_else(|| std::env::var("TERMINAL_SERVER_URL").ok().filter(|s| !s.is_empty()))
        .unwrap_or_else(|| "http://127.0.0.1:4096".to_string())
        .trim_end_matches('/')
        .to_string()
}

/// Base URL of the optional off-gateway voice service (services/voice —
/// TTS/STT). Mirrors gizzi_base's pattern; the voice routes degrade
/// gracefully when nothing is listening there.
fn voice_base() -> String {
    crate::APP_CONFIG
        .get()
        .map(|c| c.voice_url())
        .unwrap_or_else(|| "http://127.0.0.1:8001".to_string())
        .trim_end_matches('/')
        .to_string()
}

pub fn v1_router() -> Router<Arc<AppState>> {
    Router::new()
        .route("/ai/chat", post(agent_chat_bridge))
        .route("/agent-chat/style-preview", get(style_preview_status))
        .route("/health", get(health))
        .route("/models", get(list_available_models))
        .route("/models/recommend", get(recommend_models))
        .route("/models/thinking", get(model_thinking_table))
        .route("/voice/voices", get(list_voice_presets))
        .route("/voice/tts/stream", post(proxy_voice_tts_stream))
        .route("/voice/stt/stream", post(proxy_voice_stt_stream))
        .route("/cli-tools", get(list_cli_tools_stub))
        .route("/cli-tools/installed", get(list_cli_tools_stub))
        // Island bar (`/api/v1/bar/*`, lane 15): apps, tools, intent, recents, review, job reads.
        .merge(crate::bar_routes::bar_router())
        .merge(crate::team_routes::team_router())
}

async fn health() -> impl IntoResponse {
    Json(json!({ "status": "ok" }))
}

/// GET /api/v1/models/thinking — the shared thinking table (model-thinking.json):
/// each vendor's word and level labels, and the levels and default per model
/// pattern. Pickers match a model id to it the same way the server does
/// (lowercase, '.' read as '-', provider prefix dropped, trailing '*' a prefix).
async fn model_thinking_table() -> impl IntoResponse {
    Json(crate::model_thinking::table_json())
}

/// GET /api/v1/models — flattened `{id, name, provider, description, tier,
/// supports_effort, thinking}` catalog for model pickers.
///
/// Live only: the list is the models of the providers gizzi-code reports as
/// `connected` in its `GET /provider` response (discovered CLI brains,
/// API-key providers, local providers and Allternit Cloud). There is no
/// hand-written fallback: if gizzi is unreachable or answers badly, this
/// returns 503 `models_unavailable` so clients show a retry, never a list of
/// models the user can't actually run.
async fn list_available_models(State(state): State<Arc<AppState>>) -> Response {
    match fetch_live_model_catalog(&state).await {
        Some(catalog) => Json(catalog).into_response(),
        None => models_unavailable(),
    }
}

/// 503 body shared by /models and /models/recommend when the live list
/// can't be read.
fn models_unavailable() -> Response {
    (
        StatusCode::SERVICE_UNAVAILABLE,
        Json(json!({
            "error": "models_unavailable",
            "message": "The model list is unavailable right now. Try again in a moment.",
        })),
    )
        .into_response()
}

/// Reads gizzi-code's live `GET {terminal_server_url}/provider` and maps it
/// with [`live_model_catalog`]. `None` when gizzi is unreachable, answers
/// non-2xx, or the body isn't the expected JSON shape.
async fn fetch_live_model_catalog(state: &AppState) -> Option<Vec<serde_json::Value>> {
    let base = state.config.terminal_server_url();
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(3))
        .build()
        .ok()?;
    let resp = match client
        .get(format!("{}/provider", base.trim_end_matches('/')))
        .send()
        .await
    {
        Ok(resp) => resp,
        Err(err) => {
            warn!(error = %err, "gizzi /provider unreachable; model list unavailable");
            return None;
        }
    };
    if !resp.status().is_success() {
        warn!(status = %resp.status(), "gizzi /provider returned an error; model list unavailable");
        return None;
    }
    let body: serde_json::Value = resp.json().await.ok()?;
    let catalog = live_model_catalog(&body);
    if catalog.is_none() {
        warn!("gizzi /provider body was not the expected shape; model list unavailable");
    }
    catalog
}

/// Providers that run on the user's own machine. Matched on the gizzi
/// provider id: these exact ids, or any id starting with `local`.
fn is_local_provider(provider_id: &str) -> bool {
    matches!(provider_id, "sidecar" | "ollama" | "lmstudio" | "omlx")
        || provider_id.starts_with("local")
}

/// Maps a gizzi `GET /provider` body
/// (`{all: [{id, name, models: {modelId: {name, ..}}}], connected: [ids]}`)
/// to the `/api/v1/models` catalog. Only providers listed in `connected` are
/// included. Returns `None` when `all` or `connected` isn't an array.
///
/// Tier rule: models of a local provider (see [`is_local_provider`]) are
/// always `local`; a remote provider's model takes its tier from
/// `model_metadata` when known, else `standard`. `description` comes from
/// `model_metadata` (or `null`), `thinking` from the shared thinking table.
///
/// `default` / `rank` (the vendor's default model and its 0-based vendor
/// order) come from gizzi's model entry when it sends them; an older gizzi
/// that doesn't gets them from the embedded CLI catalog for CLI providers
/// (retired ids mapped to their replacement), else `false` / `null`. They are
/// informational: nothing here selects a model for the user.
///
/// `hidden: true` (retired Allternit Cloud aliases) passes through only on
/// those rows: they stay listed so a saved choice keeps resolving, are never
/// `default`, and sort last in their provider.
///
/// Order: providers keep gizzi's `all` order; inside a provider visible rows
/// come first, sorted by `rank` ascending, rows without a rank after them in model-id
/// order (gizzi's `models` is a JSON object, read here as a sorted map since
/// serde_json `preserve_order` is off). Clients (iOS) keep this order.
fn live_model_catalog(body: &serde_json::Value) -> Option<Vec<serde_json::Value>> {
    let connected: std::collections::HashSet<&str> = body
        .get("connected")?
        .as_array()?
        .iter()
        .filter_map(|v| v.as_str())
        .collect();
    let all = body.get("all")?.as_array()?;

    let mut out = Vec::new();
    for provider in all {
        let Some(provider_id) = provider.get("id").and_then(|v| v.as_str()) else { continue };
        if !connected.contains(provider_id) {
            continue;
        }
        let provider_name = provider.get("name").and_then(|v| v.as_str()).unwrap_or(provider_id);
        let local = is_local_provider(provider_id);
        let Some(models) = provider.get("models").and_then(|v| v.as_object()) else { continue };
        let cli_tool = crate::cli_catalog::find(provider_id);
        let mut rows: Vec<(bool, Option<u64>, serde_json::Value)> = Vec::with_capacity(models.len());
        for (model_id, model) in models {
            let model_name = model.get("name").and_then(|v| v.as_str()).unwrap_or(model_id);
            let meta = crate::provider_routes::model_metadata(model_id);
            let tier = if local {
                "local"
            } else {
                meta.map(|(_, t, _)| t).unwrap_or("standard")
            };
            let thinking = crate::model_thinking::thinking_json(model_id);
            // Retired Allternit Cloud aliases: still listed so a saved choice
            // stays valid, but flagged, never a default, and sorted last.
            let hidden = model.get("hidden").and_then(|v| v.as_bool()).unwrap_or(false);
            let (is_default, rank) = model_default_and_rank(cli_tool, model_id, model);
            let mut row = json!({
                "id": format!("{}/{}", provider_id, model_id),
                "name": format!("{} ({})", model_name, provider_name),
                "provider": provider_id,
                "description": meta.map(|(d, _, _)| d),
                "tier": tier,
                "supports_effort": !thinking.is_null(),
                "thinking": thinking,
                "default": is_default && !hidden,
                "rank": rank,
            });
            if hidden {
                row["hidden"] = json!(true);
            }
            rows.push((hidden, rank, row));
        }
        // Stable: visible before hidden, then rank ascending; equal ranks and
        // the rankless tail keep model-id order.
        rows.sort_by_key(|(hidden, rank, _)| (*hidden, rank.is_none(), rank.unwrap_or(u64::MAX)));
        out.extend(rows.into_iter().map(|(_, _, row)| row));
    }
    Some(out)
}

/// A model's `(default, rank)` for `/api/v1/models`: gizzi's own fields when
/// present, else the embedded CLI catalog's (`tool` is the provider's catalog
/// entry, `None` for non-CLI providers).
fn model_default_and_rank(
    tool: Option<&crate::cli_catalog::CliTool>,
    model_id: &str,
    model: &serde_json::Value,
) -> (bool, Option<u64>) {
    let is_default = model
        .get("default")
        .and_then(|v| v.as_bool())
        .unwrap_or_else(|| tool.is_some_and(|t| t.is_default_model(model_id)));
    let rank = model
        .get("rank")
        .and_then(|v| v.as_u64())
        .or_else(|| tool.and_then(|t| t.model_rank(model_id)).map(|r| r as u64));
    (is_default, rank)
}

/// GET /api/v1/models/recommend — ranks available models for a task + priority.
///
/// Query params:
/// - `task`: code | reasoning | knowledge | chat | balanced (default balanced)
/// - `priority`: quality | cost | latency (default quality)
///
/// Returns a ranked list of `{id, name, provider, tier, score, reason}`.
/// Scoring is heuristic: tier weight is adjusted by priority (quality keeps
/// flagship on top; cost/latency boost fast/local), and task keyword affinity
/// is pulled from the model id and description.
#[derive(Deserialize)]
struct RecommendQuery {
    task: Option<String>,
    priority: Option<String>,
}

async fn recommend_models(
    State(state): State<Arc<AppState>>,
    Query(query): Query<RecommendQuery>,
) -> Response {
    let task = query.task.as_deref().unwrap_or("balanced").to_lowercase();
    let priority = query.priority.as_deref().unwrap_or("quality").to_lowercase();

    let Some(catalog) = fetch_live_model_catalog(&state).await else {
        return models_unavailable();
    };

    let mut recommendations: Vec<serde_json::Value> = catalog
        .into_iter()
        // Hidden (retired) models stay valid for saved choices but are never offered.
        .filter(|model| model.get("hidden").and_then(|v| v.as_bool()) != Some(true))
        .map(|model| {
            let (score, reason) = score_model_for_task(&model, &task, &priority);
            let mut rec = model.clone();
            rec["score"] = json!(score);
            rec["reason"] = json!(reason);
            rec
        })
        .collect();

    recommendations.sort_by(|a, b| {
        let a_score = a.get("score").and_then(|v| v.as_f64()).unwrap_or(0.0);
        let b_score = b.get("score").and_then(|v| v.as_f64()).unwrap_or(0.0);
        b_score.partial_cmp(&a_score).unwrap_or(std::cmp::Ordering::Equal)
    });

    Json(json!({ "task": task, "priority": priority, "recommendations": recommendations })).into_response()
}

fn tier_base_weight(tier: &str) -> f64 {
    match tier {
        "flagship" => 1.0,
        "premium" => 0.9,
        "standard" => 0.75,
        "fast" => 0.55,
        "local" => 0.6,
        "legacy" => 0.4,
        _ => 0.65,
    }
}

fn priority_multiplier(tier: &str, priority: &str) -> f64 {
    match priority {
        "latency" => match tier {
            "fast" => 1.45,
            "local" => 1.25,
            "standard" => 0.95,
            "premium" => 0.85,
            "flagship" => 0.7,
            "legacy" => 0.5,
            _ => 0.9,
        },
        "cost" => match tier {
            "fast" => 1.35,
            "local" => 1.25,
            "standard" => 0.95,
            "premium" => 0.8,
            "flagship" => 0.65,
            "legacy" => 0.5,
            _ => 0.9,
        },
        _ => match tier {
            "flagship" => 1.05,
            "premium" => 1.0,
            "standard" => 0.95,
            "fast" => 0.85,
            "local" => 0.8,
            "legacy" => 0.7,
            _ => 0.9,
        },
    }
}

fn task_keyword_sets() -> Vec<(&'static str, Vec<&'static str>)> {
    vec![
        ("code", vec!["code", "coding", "codex", "dev", "program", "software", "engineer", "git", "debug", "qwen"]),
        ("reasoning", vec!["reasoning", "logic", "math", "science", "complex", "challenge", "opus", "pro"]),
        ("knowledge", vec!["knowledge", "facts", "answer", "research", "web", "grounded", "sonar"]),
        ("chat", vec!["chat", "conversation", "everyday", "writing", "assistant", "haiku", "nano"]),
    ]
}

fn task_affinity(model: &serde_json::Value, task: &str) -> f64 {
    if task == "balanced" {
        return 0.05;
    }
    let id = model.get("id").and_then(|v| v.as_str()).unwrap_or("").to_lowercase();
    let desc = model.get("description").and_then(|v| v.as_str()).unwrap_or("").to_lowercase();
    let name = model.get("name").and_then(|v| v.as_str()).unwrap_or("").to_lowercase();
    let haystack = format!("{} {} {}", id, name, desc);

    let sets = task_keyword_sets();
    let keywords: Vec<&str> = sets
        .iter()
        .find(|(t, _)| *t == task)
        .map(|(_, kws)| kws.clone())
        .unwrap_or_default();
    if keywords.is_empty() {
        return 0.0;
    }

    let hits = keywords.iter().filter(|kw| haystack.contains(*kw)).count();
    (hits as f64 / keywords.len() as f64).min(1.0) * 0.35
}

fn score_model_for_task(model: &serde_json::Value, task: &str, priority: &str) -> (f64, String) {
    let tier = model.get("tier").and_then(|v| v.as_str()).unwrap_or("standard");
    let id = model.get("id").and_then(|v| v.as_str()).unwrap_or("unknown");
    let provider = model.get("provider").and_then(|v| v.as_str()).unwrap_or("unknown");

    let base = tier_base_weight(tier);
    let mult = priority_multiplier(tier, priority);
    let affinity = task_affinity(model, task);
    let score = ((base * mult) + affinity).min(1.0);

    let reason = match priority {
        "latency" => format!("{} is tuned for low-latency {} responses via {}.", id, task, provider),
        "cost" => format!("{} is a cost-efficient {} choice on {}.", id, task, provider),
        _ => format!("{} is the highest-quality {} option available on {}.", id, task, provider),
    };
    (score, reason)
}

/// GET /api/v1/voice/voices — proxies the voice list from the optional
/// off-gateway voice service (services/voice GET /v1/voices → a bare array).
/// The service is optional: when it's unreachable the route keeps answering
/// the old empty-list stub so voice pickers degrade to on-device options
/// instead of erroring.
async fn list_voice_presets() -> Response {
    let stub = || Json(json!({ "voices": [] })).into_response();

    let client = match reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(3))
        .build()
    {
        Ok(client) => client,
        Err(_) => return stub(),
    };

    let resp = match client
        .get(format!("{}/v1/voices", voice_base()))
        .send()
        .await
    {
        Ok(resp) if resp.status().is_success() => resp,
        _ => return stub(),
    };

    match resp.json::<serde_json::Value>().await {
        // services/voice answers a bare array; wrap it in the {voices: []}
        // shape this route has always served.
        Ok(serde_json::Value::Array(voices)) => Json(json!({ "voices": voices })).into_response(),
        Ok(_) => {
            warn!("voice service returned an unexpected /v1/voices shape; serving stub");
            stub()
        }
        Err(_) => stub(),
    }
}

/// POST /api/v1/voice/tts/stream — byte pass-through to the voice service's
/// streaming TTS endpoint (services/voice POST /v1/tts/stream).
async fn proxy_voice_tts_stream(body: Body) -> Response {
    proxy_voice_stream("tts/stream", body).await
}

/// POST /api/v1/voice/stt/stream — byte pass-through to the voice service's
/// streaming STT endpoint (services/voice POST /v1/stt/stream).
async fn proxy_voice_stt_stream(body: Body) -> Response {
    proxy_voice_stream("stt/stream", body).await
}

/// Shared streaming pass-through: forwards the request body verbatim and
/// streams the upstream response back with its status and content-type.
/// Answers 503 with a JSON error when the voice service is down so clients
/// can fall back to on-device speech instead of hanging.
async fn proxy_voice_stream(service_path: &str, body: Body) -> Response {
    let body_bytes = match body_to_bytes(body).await {
        Ok(b) => b,
        Err(_) => {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({"error": "bad request body"})),
            )
                .into_response();
        }
    };

    // No overall timeout on purpose — these streams are long-lived (same
    // reasoning as the gizzi event-stream client above).
    let upstream = match crate::net_client::client()
        .post(format!("{}/v1/{}", voice_base(), service_path))
        .header("Content-Type", "application/json")
        .body(body_bytes)
        .send()
        .await
    {
        Ok(resp) => resp,
        Err(e) => {
            warn!(error = %e, path = %service_path, "voice service unavailable");
            return (
                StatusCode::SERVICE_UNAVAILABLE,
                Json(json!({"error": format!("voice service unavailable: {}", e)})),
            )
                .into_response();
        }
    };

    let status = StatusCode::from_u16(upstream.status().as_u16())
        .unwrap_or(StatusCode::BAD_GATEWAY);
    let content_type = upstream
        .headers()
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("application/octet-stream")
        .to_string();

    match Response::builder()
        .status(status)
        .header("content-type", content_type)
        .body(Body::from_stream(upstream.bytes_stream()))
    {
        Ok(response) => response,
        Err(_) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({"error": "failed to build voice proxy response"})),
        )
            .into_response(),
    }
}

/// GET /api/v1/cli-tools (+ /cli-tools/installed) — the unified backend does
/// not manage CLI tools yet; the desktop UI's filesystem scanner is the real
/// source and its client already falls back to it on 501. Answer 200 with the
/// same empty-list shape the fallback produces so the console stays quiet,
/// mirroring /voice/voices.
async fn list_cli_tools_stub() -> impl IntoResponse {
    Json(json!({ "tools": [], "total": 0 }))
}

/// Body of `GET /api/v1/agent-chat/style-preview`. Clients call it before
/// showing the preview card; an API without this route answers 404 and the
/// card stays hidden, so no tools-on turn is ever sent to an old server.
fn style_preview_status_body(remaining: usize) -> serde_json::Value {
    json!({
        "supported": true,
        "remaining": remaining,
        "limit": crate::rate_limit::STYLE_PREVIEW_PER_HOUR,
    })
}

async fn style_preview_status(Extension(user): Extension<AuthUser>) -> Response {
    Json(style_preview_status_body(crate::rate_limit::style_preview_remaining(&user.user_id))).into_response()
}

pub fn agent_chat_router() -> Router<Arc<AppState>> {
    Router::new().route("/agent-chat", any(agent_chat_bridge))
}

/// Per-agent context loaded for server-side system-instruction composition in
/// the agent-chat bridge.
#[derive(Default)]
struct AgentChatContext {
    system_prompt: Option<String>,
    provider: String,
    model: String,
    soul_md: Option<String>,
    style_md: Option<String>,
    instructions_md: Option<String>,
    /// The bot's Behavior from SOUL.md front matter (falls back to the
    /// front matter of a gizzi-synced `system_prompt`). Unset = inherit.
    behavior: crate::behavior_style::BehaviorStyle,
}

/// Read a workspace markdown file for composition. Missing files are normal
/// (agents are not required to have persona files); other read failures are
/// logged and skipped so they never fail the chat request. MEMORY.md is
/// deliberately never read this way — too large for every send.
/// The web serializer stores bot fields as JSON frontmatter at the top of
/// SOUL.md and AGENTS.md (`---\n{...}\n---\n`). That is data for the editors,
/// not instructions, so it never goes in the prompt.
fn strip_json_frontmatter(text: String) -> String {
    if text.starts_with("---\n{") {
        if let Some(end) = text[4..].find("\n---\n") {
            return text[4 + end + 5..].to_string();
        }
    }
    text
}

fn read_workspace_md(dir: &std::path::Path, name: &str) -> Option<String> {
    match std::fs::read_to_string(dir.join(name)) {
        Ok(text) => Some(strip_json_frontmatter(text)),
        Err(e) => {
            if e.kind() != std::io::ErrorKind::NotFound {
                warn!(
                    "agent-chat: failed to read {}: {}",
                    dir.join(name).display(),
                    e
                );
            }
            None
        }
    }
}

/// Canonical instruction files gizzi-code's context packer injects into
/// every agent prompt (cmd/gizzi-code/src/runtime/context/pack.ts), in its
/// exact order. The platform composer mirrors the list so a workspace's
/// AGENTS.md/CLAUDE.md is honored on the agent-chat path too.
const INSTRUCTION_FILES: [&str; 4] = ["AGENTS.md", "GIZZI.md", ".claude/CLAUDE.md", "SYSTEM_LAW.md"];

/// Read the canonical instruction files from a workspace root and compose
/// them into one layer, each wrapped in the same `--- <path> ---` header
/// pack.ts emits. Blank/missing files are skipped; returns None when no
/// file carries content.
fn read_instruction_files(dir: &std::path::Path) -> Option<String> {
    let parts: Vec<String> = INSTRUCTION_FILES
        .iter()
        .filter_map(|name| {
            read_workspace_md(dir, name)
                .map(|text| text.trim().to_string())
                .filter(|text| !text.is_empty())
                .map(|text| format!("--- {} ---\n{}", name, text))
        })
        .chain(
            // USER.md (the bot's notes about its user) rides after the
            // canonical files; it is not part of the pack.ts list.
            read_workspace_md(dir, "USER.md")
                .map(|text| text.trim().to_string())
                .filter(|text| !text.is_empty())
                .map(|text| format!("--- USER.md ---\n{}", text)),
        )
        .collect();
    if parts.is_empty() {
        None
    } else {
        Some(parts.join("\n\n"))
    }
}

/// The user-owned layers that sit after custom instructions: the "About the
/// user" profile, then "Writing as the user" (Write in my style). Blank
/// layers are skipped; None when both are empty.
fn user_layers(profile: Option<&str>, writing_style: Option<&str>) -> Option<String> {
    let parts: Vec<&str> = [profile, writing_style]
        .into_iter()
        .flatten()
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .collect();
    if parts.is_empty() {
        None
    } else {
        Some(parts.join("\n\n"))
    }
}

/// The `metadata` sent to gizzi for a turn, which gizzi stores on the user
/// message: only the composer's `metadata.tools`, never anything else from
/// the send body (in particular never `client_location`).
///
/// `metadata.tools` is forwarded whole on purpose: the gizzi runtime owns its
/// schema (`MobileTools` in cmd/gizzi-code/src/runtime/session/prompt.ts),
/// so new per-turn options need no change here. One of them is
/// `computer: true` (contracts/pet-offers `turnOptions.computer`), which turns
/// on the computer toolset for that turn only; the lease and confirm gates in
/// computer_toolset.rs / computer_safety.rs still decide every call.
///
/// Seven prompt hints also pass. Six only with their one allowed value
/// ([`VALUED_TURN_HINTS`]): `run_kind: "background_code"` (a code run nobody
/// watches) and `voice_tags: "on"` (spoken-tag style), plus
/// `form_factor: "phone"` and `reply_mode: "voice"`,
/// which the runtime reads to add its small-screen and spoken-reply prompt
/// blocks; `answer_cards: "widgets"` (sent by iOS and the Ink REPL), which adds
/// the short `writing` card manual; and `screen_context: "available"`, sent by
/// a client that answers `capture_screen_context` requests. The seventh is
/// `time_zone`, the client's IANA zone (see `turn_time_zone`), which the
/// runtime uses for the date in its environment section and the
/// `current_time` tool. Anything else is dropped.
fn stored_turn_metadata(body: &serde_json::Value) -> Option<serde_json::Value> {
    let meta = body.get("metadata")?;
    let mut out = serde_json::Map::new();
    if let Some(tools) = meta.get("tools").filter(|t| t.is_object()) {
        out.insert("tools".to_string(), tools.clone());
    }
    for (key, allowed) in VALUED_TURN_HINTS {
        if meta.get(key).and_then(|v| v.as_str()) == Some(allowed) {
            out.insert(key.to_string(), json!(allowed));
        }
    }
    if let Some(zone) = turn_time_zone(meta) {
        out.insert("time_zone".to_string(), json!(zone));
    }
    if out.is_empty() { None } else { Some(serde_json::Value::Object(out)) }
}

/// `stored_turn_metadata` plus the person-turn marker: the browser composer's
/// `metadata.turn: "person"` (only that value) rides through so Cloud serves
/// person-only models (gizzi adds `x-allternit-turn: person` from it). Never
/// set on a bot turn, whatever the body says.
fn gizzi_turn_metadata(body: &serde_json::Value, is_bot_turn: bool) -> Option<serde_json::Value> {
    let mut meta = stored_turn_metadata(body);
    if !is_bot_turn && body.pointer("/metadata/turn").and_then(|v| v.as_str()) == Some("person") {
        let obj = meta.get_or_insert_with(|| json!({}));
        obj["turn"] = json!("person");
        if let Some(prompt) = body.get("metadata").and_then(turn_image_prompt) {
            obj["image_prompt"] = json!(prompt);
        }
    }
    meta
}

/// One-turn style override from the Settings "Try this style" card
/// (`stylePreview` on the chat bridge body).
#[derive(Debug, Clone, PartialEq)]
struct StylePreview {
    response_style: String,
    custom_instructions: String,
}

/// Reads `stylePreview`. `Ok(None)` when the key is absent or null (the old
/// body shape); `Err` carries the 400 body for a bad value. The style must be
/// one of the five the agent-preferences PUT accepts; that PUT sets no length
/// limit on custom instructions, so neither does this.
fn parse_style_preview(body: &serde_json::Value) -> Result<Option<StylePreview>, serde_json::Value> {
    let Some(raw) = body.get("stylePreview").filter(|v| !v.is_null()) else {
        return Ok(None);
    };
    let style = raw
        .get("response_style")
        .and_then(|v| v.as_str())
        .filter(|s| crate::agent_preferences_routes::SUPPORTED_STYLES.contains(s));
    let Some(style) = style else {
        return Err(json!({
            "error": "invalid_response_style",
            "supported_styles": crate::agent_preferences_routes::SUPPORTED_STYLES,
        }));
    };
    let custom = match raw.get("custom_instructions") {
        None | Some(serde_json::Value::Null) => String::new(),
        Some(serde_json::Value::String(s)) => s.clone(),
        Some(_) => return Err(json!({ "error": "invalid_custom_instructions" })),
    };
    Ok(Some(StylePreview {
        response_style: style.to_string(),
        custom_instructions: custom,
    }))
}

/// The saved preferences row with a preview's two values in its place. The
/// profile stays the account's.
fn apply_style_preview(
    saved: (String, String, UserProfile),
    preview: Option<&StylePreview>,
) -> (String, String, UserProfile) {
    match preview {
        Some(p) => (p.response_style.clone(), p.custom_instructions.clone(), saved.2),
        None => saved,
    }
}

/// Turn metadata for a preview: no tools at all (`toolAccess: "none"`),
/// whatever the client sent in `metadata.tools`.
fn style_preview_metadata(meta: Option<serde_json::Value>) -> serde_json::Value {
    let mut meta = meta.unwrap_or_else(|| json!({}));
    meta["tools"] = json!({ "toolAccess": "none" });
    meta
}

/// Shown when a preview turn reaches a runtime that cannot keep tools off.
const STYLE_PREVIEW_OLD_RUNTIME: &str =
    "This computer's runtime is too old to preview a style. Update Allternit and try again.";

/// The strictest permission mode: every call that would ask is refused.
const STYLE_PREVIEW_PERMISSION_MODE: &str = "dontAsk";

/// Body that answers any `permission.asked` during a preview with reject.
fn style_preview_reject_body() -> serde_json::Value {
    json!({ "reply": "reject", "message": "Tools are off in a style preview." })
}

/// True when a gizzi message part is a tool call of this session: a preview
/// turn must have none, so an old runtime that ignored `toolAccess: "none"`
/// is caught here.
fn style_preview_tool_part(part: &serde_json::Value, session_id: &str) -> bool {
    part.get("type").and_then(|v| v.as_str()) == Some("tool")
        && part.get("sessionID").and_then(|v| v.as_str()) == Some(session_id)
}

/// The error frame and the finish frame that end a preview turn the runtime
/// could not keep tools off for.
fn style_preview_old_runtime_frames(msg_id: &str) -> [serde_json::Value; 2] {
    [
        json!({ "type": "error", "messageId": msg_id, "error": STYLE_PREVIEW_OLD_RUNTIME }),
        json!({
            "type": "finish",
            "messageId": msg_id,
            "status": "error",
            "metadata": { "status": "error", "error": STYLE_PREVIEW_OLD_RUNTIME },
        }),
    ]
}

/// The error text for a failed message POST. A preview whose message the
/// runtime refused outright (400/422: it rejects `toolAccess: "none"`) gets
/// the old-runtime text, never a tools-on turn.
fn style_preview_post_error(is_preview: bool, status: Option<u16>, fallback: String) -> String {
    if is_preview && matches!(status, Some(400) | Some(422)) {
        STYLE_PREVIEW_OLD_RUNTIME.to_string()
    } else {
        fallback
    }
}

fn style_preview_cap_response() -> Response {
    (
        StatusCode::TOO_MANY_REQUESTS,
        Json(json!({
            "error": "style_preview_rate_limited",
            "message": "You have tried the style preview too many times this hour. Try again later.",
        })),
    )
        .into_response()
}

/// Joins the turn to the session's DAG run and marks it running; `None` for a
/// style preview, which must not create a `cowork_sessions` row (that row is
/// what the chat list reads).
fn link_chat_turn(
    conn: &mut rusqlite::Connection,
    user_id: &str,
    chat_id: &str,
    style_preview: bool,
) -> Result<Option<crate::cowork::dag::SessionRunLink>, rusqlite::Error> {
    if style_preview {
        return Ok(None);
    }
    let link = crate::cowork::dag::ensure_session_run(conn, user_id, Some(chat_id), None)?;
    allternit_cowork_runtime::sqlite_store::update_run_state_record(conn, &link.run_id, "running", None)
        .map_err(|e| rusqlite::Error::ToSqlConversionFailure(Box::new(e)))?;
    Ok(Some(link))
}

/// Removes a style preview's throwaway Gizzi session when the stream ends
/// (finished, errored or dropped by the client).
struct StylePreviewCleanup {
    client: reqwest::Client,
    gizzi: String,
    chat_id: String,
    session_id: String,
}

impl Drop for StylePreviewCleanup {
    fn drop(&mut self) {
        if let Ok(mut lock) = GIZZI_CHAT_SESSIONS.lock() {
            lock.remove(&self.chat_id);
        }
        let Ok(handle) = tokio::runtime::Handle::try_current() else { return };
        let (client, url) = (self.client.clone(), format!("{}/session/{}", self.gizzi, self.session_id));
        handle.spawn(async move {
            if let Err(e) = client.delete(url).send().await {
                warn!(error = %e, "style preview: could not remove its gizzi session");
            }
        });
    }
}

/// The person-turn hint `metadata.image_prompt`: the raw composer text for an
/// image request, a string of 1-16000 UTF-16 code units. Empty, non-string or
/// longer values are dropped. Callers pass it only on a person turn.
pub(crate) fn turn_image_prompt(meta: &serde_json::Value) -> Option<String> {
    let prompt = meta.get("image_prompt")?.as_str()?;
    if prompt.is_empty() || prompt.encode_utf16().count() > 16000 {
        return None;
    }
    Some(prompt.to_string())
}

/// Turn hints that pass only with their one allowed value (the other hint,
/// `time_zone`, is checked by [`turn_time_zone`]). Shared by this route and
/// agent_session_routes' message send.
pub(crate) const VALUED_TURN_HINTS: [(&str, &str); 6] = [
    ("form_factor", "phone"),
    ("reply_mode", "voice"),
    ("answer_cards", "widgets"),
    ("screen_context", "available"),
    ("run_kind", "background_code"),
    ("voice_tags", "on"),
];

/// The turn hint `metadata.time_zone`: the client's IANA zone name, at most
/// 64 characters, kept only when it parses as a `chrono_tz::Tz` (trimmed, in
/// the spelling chrono_tz names it). Separate from the opt-in `client_location`.
pub(crate) fn turn_time_zone(meta: &serde_json::Value) -> Option<String> {
    let zone = meta.get("time_zone")?.as_str()?.trim();
    if zone.is_empty() || zone.len() > 64 {
        return None;
    }
    zone.parse::<chrono_tz::Tz>().ok().map(|tz| tz.name().to_string())
}

/// Compose the final system-instructions block for an agent-chat request.
/// Layer order: SOUL.md → STYLE.md (only when no prefs row exists — it is
/// generated from that row, so including both would state the style
/// twice) → canonical instruction files (AGENTS.md → GIZZI.md →
/// .claude/CLAUDE.md → SYSTEM_LAW.md, mirroring pack.ts) → agent
/// system_prompt → answer shapes (rules + named templates + the
/// Response Style's length rule; skipped when the client prompt already
/// carries them, crate::answer_shapes) → custom
/// instructions → "About the user" profile → "Writing as the user" (via
/// `user_layers`) → client-sent systemPrompt. The opt-in location layer
/// (`client_location`) is deliberately NOT composed here: this block is
/// stored on the gizzi user message, so the location rides the turn-only
/// `turnSystem` field instead and gizzi appends it after this block for
/// that turn (crate::client_location). Blank layers
/// are skipped and layers are joined with "\n\n". The answer-shape layer
/// means there is always a block, so every brain gets the same shapes.
fn compose_system_instructions(
    soul_md: Option<&str>,
    style_md: Option<&str>,
    instructions_md: Option<&str>,
    agent_prompt: Option<&str>,
    response_style: &str,
    custom_instructions: &str,
    user_profile: Option<&str>,
    client_prompt: Option<&str>,
) -> Option<String> {
    let mut parts: Vec<String> = Vec::new();
    for layer in [soul_md, style_md, instructions_md, agent_prompt] {
        if let Some(text) = layer.map(str::trim).filter(|t| !t.is_empty()) {
            parts.push(text.to_string());
        }
    }
    if !has_answer_shapes(client_prompt) {
        parts.push(answer_shapes_block(response_style));
    }
    if !custom_instructions.trim().is_empty() {
        parts.push(format!(
            "Custom instructions from the user:\n{}",
            custom_instructions
        ));
    }
    if let Some(text) = user_profile.map(str::trim).filter(|t| !t.is_empty()) {
        parts.push(text.to_string());
    }
    if let Some(text) = client_prompt.map(str::trim).filter(|t| !t.is_empty()) {
        parts.push(text.to_string());
    }
    if parts.is_empty() {
        None
    } else {
        Some(parts.join("\n\n"))
    }
}

/// The turn-only `turnSystem` text: the answer-template line, then the
/// shared location. None when both are absent.
fn turn_layers(template_line: Option<&str>, location: Option<&str>) -> Option<String> {
    let parts: Vec<&str> = [template_line, location]
        .into_iter()
        .flatten()
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .collect();
    (!parts.is_empty()).then(|| parts.join("\n\n"))
}

/// Agent-runs row for a bridge chat carrying an agent_id. Settled exactly
/// once when the stream reaches a terminal finish (or the pre-stream session
/// setup fails).
struct ChatRunRecord {
    agent_id: String,
    db: crate::db::DbHandle,
    run_id: String,
    started: std::time::Instant,
}

/// Settle a bridge chat's agent_runs row. No-op for chats without an
/// agent_id; best-effort, like all run recording.
async fn settle_chat_run(record: &Option<ChatRunRecord>, success: bool, error: Option<&str>) {
    let Some(record) = record else { return };
    crate::agent_routes::record_run_finish(
        &record.db,
        &record.run_id,
        if success { "completed" } else { "failed" },
        None,
        error,
        record.started.elapsed().as_millis() as i64,
    )
    .await;
}

/// A `content_block_delta` frame: reasoning as a thinking delta (the client's
/// thought stream), anything else as reply text.
fn delta_frame(msg_id: &str, part_id: &str, text: &str, reasoning: bool) -> serde_json::Value {
    let delta = if reasoning {
        json!({ "type": "thinking_delta", "thinking": text })
    } else {
        json!({ "type": "text_delta", "text": text })
    };
    json!({ "type": "content_block_delta", "messageId": msg_id, "partId": part_id, "delta": delta })
}

/// Run usage for the finish frame from gizzi's assistant message info:
/// input/output always when present, plus cached/reasoning tokens and cost
/// only when the provider reported them (absent ≠ zero for the client).
fn usage_from_message_info(info: &serde_json::Value) -> Option<serde_json::Value> {
    let tokens = &info["tokens"];
    let input = tokens.get("input").and_then(|v| v.as_u64());
    let output = tokens.get("output").and_then(|v| v.as_u64());
    if input.is_none() && output.is_none() {
        return None;
    }
    let mut usage = json!({
        "inputTokens": input.unwrap_or(0),
        "outputTokens": output.unwrap_or(0),
    });
    if let Some(read) = tokens.pointer("/cache/read").and_then(|v| v.as_u64()).filter(|n| *n > 0) {
        usage["cacheReadTokens"] = json!(read);
    }
    if let Some(write) = tokens.pointer("/cache/write").and_then(|v| v.as_u64()).filter(|n| *n > 0) {
        usage["cacheWriteTokens"] = json!(write);
    }
    if let Some(reasoning) = tokens.get("reasoning").and_then(|v| v.as_u64()).filter(|n| *n > 0) {
        usage["reasoningTokens"] = json!(reasoning);
    }
    if let Some(cost) = info.get("cost").and_then(|v| v.as_f64()).filter(|c| *c > 0.0) {
        usage["cost"] = json!(cost);
    }
    // Preserve the native runtime's request-TTL estimate through both bridges.
    if let (Some(ttl), Some(at)) = (
        tokens.pointer("/cache/ttlSeconds").and_then(|v| v.as_f64()),
        tokens.pointer("/cache/refreshedAt").and_then(|v| v.as_f64()),
    ) {
        if ttl.is_finite() && ttl > 0.0 && at.is_finite() && at > 0.0 {
            usage["cacheTtlSeconds"] = json!(ttl);
            usage["cacheExpiresAt"] = json!(at + ttl * 1000.0);
            let total = ["inputTokens", "cacheReadTokens", "cacheWriteTokens"].iter()
                .filter_map(|key| usage.get(*key).and_then(|v| v.as_f64())).sum::<f64>();
            usage["cacheRecacheTokens"] = json!(total);
        }
    }
    Some(usage)
}

/// What woke the agent-chat bridge: a chunk from gizzi's event stream, or the
/// concurrently running prompt request finishing.
enum BridgeNext<C, P> {
    Event(Option<C>),
    Prompt(P),
}

/// Which frames of a tool call have already been forwarded to the client.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum ToolFrameState {
    Started,
    Ended,
}

/// Tools whose settled `tool_result` frame carries the part's `state.metadata`
/// (send_user_message: text + files + push; automation: the saved automation;
/// lookup: the validated answer card the client draws in place of a
/// model-written one; media_generate: ok, size, engine and the result code
/// the card's sign-in action reads).
const METADATA_CARD_TOOLS: &[&str] = &["media_generate", "send_user_message", "automation", "lookup", "agent_batch", "sleep", "connector_suggest", "settings", "second_opinion", "pr_comments", "status_update", "feedback_note", "user_location", "voice_control", "end_conversation", "worktree_enter", "worktree_exit"];

/// SSE frames for a gizzi `tool` part: an Anthropic-style
/// `content_block_start` (tool_use) when the call starts, then `tool_result`
/// or `tool_error` when it settles — the wire the workspace client parses.
/// Provider-agnostic: SDK-executed and CLI-observed tools are both `tool`
/// parts. `sent` de-duplicates repeated part updates.
fn tool_frames_for_part(
    part: &serde_json::Value,
    msg_id: &str,
    sent: &mut HashMap<String, ToolFrameState>,
    progress_sent: &mut HashMap<String, String>,
) -> Vec<serde_json::Value> {
    let Some(call_id) = part.get("callID").and_then(|v| v.as_str()).filter(|s| !s.is_empty()) else {
        return Vec::new();
    };
    if sent.get(call_id) == Some(&ToolFrameState::Ended) {
        return Vec::new();
    }
    let status = part.pointer("/state/status").and_then(|v| v.as_str()).unwrap_or("");
    let tool_name = part.get("tool").and_then(|v| v.as_str()).unwrap_or("tool");
    let settled = status == "completed" || status == "error";
    // G4 label: the tool part's `metadata.label` (stripped from the args by
    // Tool.define, saved on the part), passed through unchanged on every frame.
    let label = part
        .pointer("/metadata/label")
        .or_else(|| part.pointer("/state/metadata/label"))
        .filter(|v| v.is_string())
        .cloned();
    let mut frames = Vec::new();
    if !sent.contains_key(call_id) && (settled || status == "pending" || status == "running") {
        let mut start = json!({
            "type": "content_block_start",
            "messageId": msg_id,
            "content_block": {
                "type": "tool_use",
                "id": call_id,
                "name": tool_name,
                "input": part.pointer("/state/input").cloned().unwrap_or_else(|| json!({})),
            },
        });
        if let Some(label) = &label {
            start["label"] = label.clone();
            start["content_block"]["label"] = label.clone();
        }
        frames.push(start);
        sent.insert(call_id.to_string(), ToolFrameState::Started);
    }
    // Live progress: a running part that carries `progress_detail` (today only
    // media_generate) gets one `tool_progress` frame per distinct value.
    if status == "running" {
        let meta = [part.pointer("/metadata"), part.pointer("/state/metadata")]
            .into_iter()
            .flatten()
            .find(|m| m.get("progress_detail").is_some());
        if let Some(meta) = meta {
            let detail = &meta["progress_detail"];
            let key = detail.to_string();
            if progress_sent.get(call_id) != Some(&key) {
                let mut out = serde_json::Map::new();
                if let Some(p) = meta.get("progress") {
                    out.insert("progress".into(), p.clone());
                }
                out.insert("progress_detail".into(), detail.clone());
                if let Some(poster) = meta.get("poster") {
                    out.insert("poster".into(), poster.clone());
                }
                frames.push(json!({
                    "type": "tool_progress",
                    "messageId": msg_id,
                    "toolCallId": call_id,
                    "toolName": tool_name,
                    "metadata": out,
                }));
                progress_sent.insert(call_id.to_string(), key);
            }
        }
    }
    if settled {
        progress_sent.remove(call_id);
        frames.push(if status == "completed" {
            // run_code's `files[]` + `run` are added by the caller off the
            // async stream (gizzi_chat_stream::run_code_payload_async).
            let mut frame = json!({
                "type": "tool_result",
                "messageId": msg_id,
                "toolCallId": call_id,
                "toolName": tool_name,
                "result": part.pointer("/state/output").cloned().unwrap_or_else(|| json!("")),
            });
            // Tools whose client card reads the part's metadata (send_user_message:
            // text + files + push) get it on the live frame too, so the card shows
            // while the reply streams, not only after a reload.
            if METADATA_CARD_TOOLS.contains(&tool_name) {
                if let Some(meta) = part.pointer("/state/metadata").filter(|m| m.is_object()) {
                    frame["metadata"] = meta.clone();
                }
            }
            if let Some(label) = &label {
                frame["label"] = label.clone();
            }
            frame
        } else {
            let mut frame = json!({
                "type": "tool_error",
                "messageId": msg_id,
                "toolCallId": call_id,
                "toolName": tool_name,
                "error": part.pointer("/state/error").and_then(|v| v.as_str()).unwrap_or("Tool execution failed"),
            });
            if let Some(label) = &label {
                frame["label"] = label.clone();
            }
            frame
        });
        sent.insert(call_id.to_string(), ToolFrameState::Ended);
    }
    frames
}


/// Response-parts contract: `source` frames for the real citations / search
/// results gizzi stored on a part — a text part's `metadata.sources`
/// (provider citations) or a completed tool part's `state.metadata.sources`.
/// Additive: older clients ignore the extra fields. `sent` dedupes by url per
/// turn. Mirrors `sourceFramesForPart` in gizzi's session/response-parts.ts.
fn source_frames_for_part(
    part: &serde_json::Value,
    msg_id: &str,
    sent: &mut std::collections::HashSet<String>,
) -> Vec<serde_json::Value> {
    let part_type = part.get("type").and_then(|v| v.as_str()).unwrap_or("");
    let list = match part_type {
        "text" => part.pointer("/metadata/sources"),
        "tool" if part.pointer("/state/status").and_then(|v| v.as_str()) == Some("completed") => {
            part.pointer("/state/metadata/sources")
        }
        _ => None,
    };
    let Some(list) = list.and_then(|v| v.as_array()) else {
        return Vec::new();
    };
    let mut frames = Vec::new();
    for source in list {
        let Some(url) = source
            .get("url")
            .and_then(|v| v.as_str())
            .filter(|u| u.starts_with("http://") || u.starts_with("https://"))
        else {
            continue;
        };
        if !sent.insert(url.to_string()) {
            continue;
        }
        let mut frame = json!({
            "type": "source",
            "messageId": msg_id,
            "sourceId": source.get("id").and_then(|v| v.as_str()).unwrap_or(url),
            "url": url,
            "title": source.get("title").and_then(|v| v.as_str()).unwrap_or(url),
            "origin": source.get("origin").and_then(|v| v.as_str()).unwrap_or("provider"),
        });
        for key in ["host", "snippet"] {
            if let Some(value) = source.get(key).and_then(|v| v.as_str()) {
                frame[key] = json!(value);
            }
        }
        if part_type == "tool" {
            if let Some(call_id) = part.get("callID").and_then(|v| v.as_str()) {
                frame["toolCallId"] = json!(call_id);
            }
        }
        frames.push(frame);
    }
    frames
}

/// Response-parts contract: gizzi's `todo.updated` (todowrite, Claude Code
/// TodoWrite, Codex / ACP plans) as one normalized `plan` frame — `steps` for
/// older clients, `items` for the contract. Mirrors `planFrameForTodos`.
fn plan_frame_for_todos(todos: &[serde_json::Value], msg_id: &str) -> serde_json::Value {
    let mut items = Vec::new();
    let mut steps = Vec::new();
    for (i, todo) in todos.iter().enumerate() {
        let content = todo.get("content").and_then(|v| v.as_str()).unwrap_or("").trim();
        if content.is_empty() {
            continue;
        }
        let raw = todo
            .get("status")
            .and_then(|v| v.as_str())
            .unwrap_or("pending")
            .to_ascii_lowercase()
            .replace('-', "_").replace(' ', "_");
        let (status, legacy) = match raw.as_str() {
            "completed" | "complete" | "done" => ("completed", "complete"),
            "in_progress" | "inprogress" | "running" | "active" => ("in_progress", "in-progress"),
            "cancelled" | "canceled" | "failed" | "error" => ("failed", "error"),
            _ => ("pending", "pending"),
        };
        let id = format!("todo-{i}");
        items.push(json!({ "id": id, "content": content, "status": status }));
        steps.push(json!({ "id": id, "description": content, "status": legacy }));
    }
    json!({
        "type": "plan",
        "messageId": msg_id,
        "planId": "todos",
        "title": "Plan",
        "origin": "todowrite",
        "items": items,
        "steps": steps,
    })
}

/// A client re-attaching to a turn that is still running (its stream dropped
/// during a long reply): `resume: {cursor, messageId?}` in the agent-chat
/// body. `cursor` is the last SSE id the client received — gizzi's durable
/// session-trace sequence.
#[derive(Clone, Debug, PartialEq, Eq)]
struct ResumeRequest {
    cursor: u64,
    message_id: Option<String>,
}

fn parse_resume(body: &serde_json::Value) -> Option<ResumeRequest> {
    let resume = body.get("resume")?;
    let cursor = resume.get("cursor").and_then(|v| v.as_u64())?;
    let message_id = resume
        .get("messageId")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    Some(ResumeRequest { cursor, message_id })
}

/// An SSE frame stamped with the resume cursor (omitted before one is known).
/// `handoff: {from, to}` on a gizzi assistant message (open-lane refusal
/// handoff), as the chat client's `handoff` frame carries it.
fn handoff_from_message_info(info: &serde_json::Value) -> Option<serde_json::Value> {
    let handoff = info.get("handoff")?;
    let from = handoff.get("from")?.as_str().filter(|s| !s.is_empty())?;
    let to = handoff.get("to")?.as_str().filter(|s| !s.is_empty())?;
    Some(json!({ "from": from, "to": to }))
}

fn sse_frame(cursor: u64) -> Event {
    if cursor > 0 {
        Event::default().id(cursor.to_string())
    } else {
        Event::default()
    }
}

/// A live delta the resume replay already delivered (the live subscription
/// opens before the replay is read, so the two overlap by design).
fn skip_live_delta(trace_seq: u64, replayed: bool, replayed_through: u64) -> bool {
    !replayed && trace_seq > 0 && trace_seq <= replayed_through
}

/// Artifact kind the chat renders for a generated file's media type.
/// Mirrors `artifactKindForMime` in gizzi's agent-compat route.
fn artifact_kind_for_mime(mime: &str) -> &'static str {
    let m = mime.to_ascii_lowercase();
    if m.starts_with("image/") {
        "image"
    } else if m.starts_with("audio/") {
        "audio"
    } else if m.starts_with("video/") {
        "video"
    } else if m == "text/html" {
        "html"
    } else if m.contains("presentationml") || m.contains("powerpoint") {
        "slides"
    } else if m.contains("spreadsheetml") || m.contains("ms-excel") || m == "text/csv" {
        "sheet"
    } else {
        "document"
    }
}

/// The `artifact` frame for a file part the model generated (image, deck,
/// document). Keyed by the part id, so the client updates one card per file.
fn artifact_frame_for_file_part(part: &serde_json::Value, msg_id: &str) -> Option<serde_json::Value> {
    if part.get("type").and_then(|v| v.as_str()) != Some("file") {
        return None;
    }
    let id = part.get("id").and_then(|v| v.as_str()).filter(|s| !s.is_empty())?;
    let url = part.get("url").and_then(|v| v.as_str()).filter(|s| !s.is_empty())?;
    let mime = part
        .get("mime")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("application/octet-stream");
    let filename = part.get("filename").and_then(|v| v.as_str()).filter(|s| !s.is_empty());
    let source_title = part
        .pointer("/source/text/value")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let mut frame = json!({
        "type": "artifact",
        "messageId": msg_id,
        "artifactId": id,
        "kind": artifact_kind_for_mime(mime),
        "url": url,
        "mimeType": mime,
    });
    if let Some(title) = source_title.or(filename) {
        frame["title"] = json!(title);
    }
    if let Some(filename) = filename {
        frame["filename"] = json!(filename);
    }
    if let Some(uri) = part.pointer("/source/uri").and_then(|v| v.as_str()) {
        frame["sourceUri"] = json!(uri);
    }
    Some(frame)
}

/// One gizzi session-trace entry → the bus event it records, as an SSE block
/// the bridge's event loop reads like a live one (marked `replayed`).
fn replay_block(entry: &serde_json::Value) -> Option<String> {
    let kind = entry.get("kind").and_then(|v| v.as_str())?;
    let seq = entry.get("sequence").and_then(|v| v.as_u64()).unwrap_or(0);
    let data = entry.get("data")?;
    let event = match kind {
        "part.updated" => json!({ "type": "message.part.updated", "properties": { "part": data, "replayed": true } }),
        "part.delta" => {
            let mut props = data.clone();
            if !props.is_object() {
                return None;
            }
            props["traceSeq"] = json!(seq);
            props["replayed"] = json!(true);
            json!({ "type": "message.part.delta", "properties": props })
        }
        "message.updated" => json!({ "type": "message.updated", "properties": { "info": data, "replayed": true } }),
        _ => return None,
    };
    Some(format!("data: {}\n\n", event))
}

/// The gizzi session a resume re-attaches to — never a new one: a chat whose
/// session this process no longer knows cannot be resumed.
async fn resumable_gizzi_session(client: &reqwest::Client, gizzi: &str, chat_id: &str) -> Option<String> {
    let cached = GIZZI_CHAT_SESSIONS
        .lock()
        .ok()
        .and_then(|lock| lock.get(chat_id).map(|(id, _)| id.clone()));
    if cached.is_some() {
        return cached;
    }
    if chat_id.starts_with("ses") {
        let ok = client
            .get(format!("{}/session/{}", gizzi, chat_id))
            .send()
            .await
            .is_ok_and(|r| r.status().is_success());
        if ok {
            return Some(chat_id.to_string());
        }
    }
    None
}

/// The session trace's newest sequence: the cursor a fresh turn starts from.
async fn fetch_trace_head(client: &reqwest::Client, gizzi: &str, session_id: &str) -> Option<u64> {
    let resp = client
        .get(format!("{}/session/{}/replay?after=0&limit=1&snapshot=false", gizzi, session_id))
        .send()
        .await
        .ok()?;
    if !resp.status().is_success() {
        return None;
    }
    resp.json::<serde_json::Value>().await.ok()?.get("head")?.as_u64()
}

/// What a resumed stream needs before reading live events: the types of the
/// parts already declared (so their later deltas route correctly), this
/// session's assistant messages, the missed trace entries as SSE blocks, and
/// whether the turn is still running.
#[derive(Default)]
struct ResumeSeed {
    part_types: Vec<(String, String)>,
    assistant_messages: Vec<String>,
    blocks: String,
    replayed_through: u64,
    busy: bool,
}

async fn fetch_resume_seed(client: &reqwest::Client, gizzi: &str, session_id: &str, cursor: u64) -> ResumeSeed {
    let mut seed = ResumeSeed { replayed_through: cursor, ..Default::default() };
    if let Ok(resp) = client
        .get(format!("{}/session/{}/messages?limit=4", gizzi, session_id))
        .send()
        .await
    {
        if let Ok(serde_json::Value::Array(messages)) = resp.json::<serde_json::Value>().await {
            for message in &messages {
                if message.pointer("/info/role").and_then(|v| v.as_str()) == Some("assistant") {
                    if let Some(id) = message.pointer("/info/id").and_then(|v| v.as_str()) {
                        seed.assistant_messages.push(id.to_string());
                    }
                }
                for part in message.get("parts").and_then(|v| v.as_array()).into_iter().flatten() {
                    if let (Some(id), Some(kind)) = (
                        part.get("id").and_then(|v| v.as_str()),
                        part.get("type").and_then(|v| v.as_str()),
                    ) {
                        seed.part_types.push((id.to_string(), kind.to_string()));
                    }
                }
            }
        }
    }
    let mut after = cursor;
    for _ in 0..50 {
        let Ok(resp) = client
            .get(format!("{}/session/{}/replay?after={}&limit=2000&snapshot=false", gizzi, session_id, after))
            .send()
            .await
        else {
            break;
        };
        let Ok(page) = resp.json::<serde_json::Value>().await else { break };
        for entry in page.get("entries").and_then(|v| v.as_array()).into_iter().flatten() {
            if let Some(block) = replay_block(entry) {
                seed.blocks.push_str(&block);
            }
            if let Some(seq) = entry.get("sequence").and_then(|v| v.as_u64()) {
                seed.replayed_through = seed.replayed_through.max(seq);
            }
        }
        let next = page.get("cursor").and_then(|v| v.as_u64()).unwrap_or(after);
        if page.get("hasMore").and_then(|v| v.as_bool()) != Some(true) || next <= after {
            break;
        }
        after = next;
    }
    seed.busy = match client.get(format!("{}/session/status", gizzi)).send().await {
        Ok(resp) => resp
            .json::<serde_json::Value>()
            .await
            .map(|all| all.get(session_id).is_some())
            // Unknown: keep the stream open; the live idle event ends it.
            .unwrap_or(true),
        Err(_) => true,
    };
    seed
}

/// Bridge /api/agent-chat → gizzi session/event architecture.
///
/// 1. Parse chatId and message from the request body.
/// 2. Compose the system instructions server-side: agent persona (SOUL.md,
///    STYLE.md), canonical workspace instruction files (AGENTS.md → GIZZI.md →
///    .claude/CLAUDE.md → SYSTEM_LAW.md), system_prompt, plus the caller's
///    response-style preferences, sent to gizzi via the message's "system"
///    field (kept separate from the user's message text).
/// 3. Subscribe to gizzi's SSE event stream.
/// 4. POST the message to gizzi /v1/session/:id/message.
/// Where a streamed part delta goes, by the part's declared type.
#[derive(Debug, PartialEq, Eq)]
enum DeltaRoute {
    Text,
    Thinking,
    Drop,
}

fn delta_route(part_type: &str) -> DeltaRoute {
    match part_type {
        "text" => DeltaRoute::Text,
        "reasoning" => DeltaRoute::Thinking,
        _ => DeltaRoute::Drop,
    }
}

/// The `chat.send` human action for a send to a subscription (`subs-*`)
/// model, or `None`. Only a person's session is a person pressing send
/// ([`crate::subscription_routes::person_acted`]); from anything else —
/// gizzi's own runtime-device token, an access token, the service token —
/// nothing is minted, and gizzi puts the task on a subscription card for a
/// person to confirm (D16).
pub(crate) async fn chat_send_human_action(
    state: &AppState,
    headers: &HeaderMap,
    provider_id: &str,
    user_id: &str,
) -> Option<String> {
    if !provider_id.starts_with("subs-") {
        return None;
    }
    if let Err(reason) = crate::subscription_routes::person_acted(state, headers, user_id).await {
        warn!(reason, "subscription send without a person's session; no human action minted");
        return None;
    }
    let db = state.db.clone();
    let uid = user_id.to_string();
    match tokio::task::spawn_blocking(move || {
        crate::subscription_routes::mint_human_action(&db, &uid, "chat.send")
    })
    .await
    {
        Ok(Ok((action_id, _))) => Some(action_id),
        other => {
            warn!(?other, "failed to mint a subscription human action");
            None
        }
    }
}

/// The turn's card checks, per gizzi message, in the order its parts arrived.
fn card_checks_by_message(card_texts: &std::collections::BTreeMap<String, (String, String)>) -> Vec<(String, Vec<serde_json::Value>)> {
    let mut out: Vec<(String, Vec<serde_json::Value>)> = Vec::new();
    for (message_id, text) in card_texts.values() {
        let checks: Vec<serde_json::Value> = crate::openui_text::check_reply(text)
            .iter()
            .map(|c| crate::card_meta::check_json(c, &crate::card_meta::card_key(&c.code)))
            .collect();
        if checks.is_empty() {
            continue;
        }
        match out.iter_mut().find(|(m, _)| m == message_id) {
            Some((_, all)) => all.extend(checks),
            None => out.push((message_id.clone(), checks)),
        }
    }
    out
}

/// 5. Filter message.part.delta events for this session and convert to
///    the content_block_delta SSE format the frontend expects.
/// 6. Close the stream when session.status becomes idle.
async fn agent_chat_bridge(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    headers: HeaderMap,
    body: Body,
) -> Response {
    let body_bytes = match body_to_bytes(body).await {
        Ok(b) => b,
        Err(_) => {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({"error": "bad request body"})),
            )
                .into_response();
        }
    };

    let body_json: serde_json::Value =
        serde_json::from_slice(&body_bytes).unwrap_or(serde_json::Value::Null);

    // Style preview: a one-turn override that is never kept (see
    // `parse_style_preview`). Capped per user per hour.
    let style_preview = match parse_style_preview(&body_json) {
        Ok(v) => v,
        Err(err) => return (StatusCode::BAD_REQUEST, Json(err)).into_response(),
    };
    if style_preview.is_some() && !crate::rate_limit::style_preview_allowed(&user.user_id) {
        return style_preview_cap_response();
    }
    let is_preview = style_preview.is_some();

    // A preview never uses a client chat id: its session is a fresh throwaway.
    let chat_id = if is_preview {
        format!("style-preview-{}", Uuid::new_v4().simple())
    } else {
        body_json
            .get("chatId")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string()
    };
    let message = body_json
        .get("message")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let client_system_prompt = body_json
        .get("systemPrompt")
        .and_then(|v| v.as_str())
        .map(str::to_string);
    // A preview ignores agent_id: the default assistant answers.
    let agent_id = body_json
        .get("agent_id")
        .or_else(|| body_json.get("agentId"))
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty() && !is_preview)
        .map(str::to_string);
    // Per-request provider routing pin (Hermes-style provider object) from
    // Agent Hub pins; forwarded to gizzi as the top-level `provider` body key
    // (same path the LLM gateway proxy uses).
    let provider_routing_pin = body_json
        .get("providerRouting")
        .filter(|v| v.is_object())
        .cloned();

    // Opt-in location (Settings → Privacy → "Share my location with bots",
    // off by default): checked and rounded here, then sent to gizzi as the
    // turn-only `turnSystem` layer (prose for the model) and the turn-only
    // `turnLocation` value (structured, for lookup's "here") — never in
    // `system` or `metadata` (gizzi stores both on the user message), never
    // stored, never logged. Invalid → ignored.
    let shared_location = crate::client_location::from_body(&body_json, chrono::Utc::now());
    let location_layer = shared_location
        .as_ref()
        .map(crate::client_location::location_layer);
    let turn_location = shared_location
        .as_ref()
        .map(crate::client_location::turn_value);

    // A resume re-attaches to a turn already running on this chat (the
    // client's stream dropped mid-reply): nothing new is sent to the model.
    let resume = if is_preview { None } else { parse_resume(&body_json) };
    if chat_id.is_empty() || (message.is_empty() && resume.is_none()) {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({"error": "chatId and message are required"})),
        )
            .into_response();
    }

    // ── Server-side system-instruction context ─────────────────────────────
    // Load the caller's response-style preferences (every request) and, when
    // an agent_id is given, the agent row plus its workspace persona files.
    let db = state.db.clone();
    let user_id = user.user_id;
    let user_id_for_record = user_id.clone();
    // `/` pick (mcp_skills): unknown/disabled id → 422; else a one-turn directive.
    let skill_directive = match crate::mcp_skills::turn_directive(&state, &user_id, &body_json).await {
        Ok(d) => d,
        Err(code) => return (StatusCode::UNPROCESSABLE_ENTITY, Json(json!({ "error": code }))).into_response(),
    };
    let agent_id_for_task = agent_id.clone();
    let preview_for_task = style_preview.clone();
    let gathered = tokio::task::spawn_blocking(move || {
        let conn = db.connect()?;

        let prefs_row = load_preferences_row(&conn, &user_id)?;
        let (response_style, custom_instructions, profile) = apply_style_preview(
            prefs_row
                .clone()
                .unwrap_or(("balanced".to_string(), String::new(), UserProfile::default())),
            preview_for_task.as_ref(),
        );
        let writing = crate::agent_preferences_routes::load_writing_style(&conn, &user_id)?;
        let user_behavior = crate::behavior_style::load_user_style(&conn, &user_id);

        let agent = match agent_id_for_task {
            Some(ref agent_id) => {
                let row = conn
                    .query_row(
                        "SELECT system_prompt, provider, model FROM agents
                         WHERE id = ?1 AND user_id = ?2",
                        params![agent_id, user_id],
                        |row| {
                            Ok((
                                row.get::<_, Option<String>>(0)?,
                                row.get::<_, String>(1)?,
                                row.get::<_, String>(2)?,
                            ))
                        },
                    )
                    .optional()?;
                row.map(|(system_prompt, provider, model)| {
                    use crate::behavior_style::{soul_body, soul_style};
                    let dir = workspace_dir_for(agent_id);
                    // Legacy `.allternit/bot/<file>` copies move to the root
                    // first; a failure never fails the chat.
                    crate::agent_workspace_routes::unify_legacy_files(&dir);
                    // Behavior front matter is settings, not prose: parse it
                    // and inject only the SOUL body.
                    let soul_raw = read_workspace_md(&dir, "SOUL.md");
                    let behavior = soul_raw
                        .as_deref()
                        .map(soul_style)
                        .filter(|b| !b.is_empty())
                        .or_else(|| system_prompt.as_deref().map(soul_style))
                        .unwrap_or_default();
                    let system_prompt = system_prompt.map(|p| soul_body(&p).to_string());
                    AgentChatContext {
                        system_prompt,
                        provider,
                        model,
                        behavior,
                        soul_md: soul_raw.map(|s| soul_body(&s).to_string()),
                        // STYLE.md is GENERATED from the prefs row — reading
                        // it on top of the row's own directive/instruction
                        // layers would state the style twice. The row wins;
                        // STYLE.md is only a fallback for workspaces synced
                        // before this rule (no prefs row on record).
                        style_md: if prefs_row.is_some() {
                            None
                        } else {
                            read_workspace_md(&dir, "STYLE.md")
                        },
                        instructions_md: read_instruction_files(&dir),
                    }
                })
            }
            None => None,
        };

        Ok::<_, rusqlite::Error>((response_style, custom_instructions, profile, writing, user_behavior, agent))
    })
    .await;

    let (response_style, custom_instructions, profile, writing, user_behavior, agent) = match gathered {
        Ok(Ok(v)) => v,
        Ok(Err(e)) => {
            warn!("DB error composing agent-chat context: {}", e);
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({"error": e.to_string()})),
            )
                .into_response();
        }
        Err(e) => {
            warn!("DB task panicked: {}", e);
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({"error": "internal error"})),
            )
                .into_response();
        }
    };

    if agent_id.is_some() && agent.is_none() {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({"error": "Agent not found"})),
        )
            .into_response();
    }
    let agent = agent.unwrap_or_default();

    // Record the chat as an agent_runs row when it runs under an agent. Rows
    // only — no Rails ledger events (a ledger event per chat message would
    // flood the agent events feed) and no agent_metrics samples (chat sends
    // would skew the per-run counters; discrete run_agent executions remain
    // the unit there). Best-effort like all run recording: a recording
    // failure must never affect the chat.
    let chat_run = agent_id.as_ref().filter(|_| resume.is_none()).map(|aid| ChatRunRecord {
        agent_id: aid.clone(),
        db: state.db.clone(),
        run_id: Uuid::new_v4().to_string(),
        started: std::time::Instant::now(),
    });
    if let Some(record) = &chat_run {
        crate::agent_routes::record_run_start(
            &record.db,
            &record.run_id,
            &record.agent_id,
            &user_id_for_record,
        )
        .await;
    }

    // Behavior (behavior_style.rs): the bot's set fields override the user's;
    // unset fields inherit. Default stops add nothing.
    let behavior_block = crate::behavior_style::style_block(&agent.behavior.over(&user_behavior));

    // Composition order: SOUL.md → STYLE.md → canonical instruction files
    // (AGENTS.md → GIZZI.md → .claude/CLAUDE.md → SYSTEM_LAW.md) → agent
    // system_prompt → answer shapes → custom instructions → About the
    // user → Writing as the user → Behavior → client-sent systemPrompt.
    let system_prompt = compose_system_instructions(
        agent.soul_md.as_deref(),
        agent.style_md.as_deref(),
        agent.instructions_md.as_deref(),
        agent.system_prompt.as_deref(),
        &response_style,
        &custom_instructions,
        user_layers(
            user_layers(
                user_profile_block(&profile).as_deref(),
                crate::agent_preferences_routes::writing_style_block(&writing).as_deref(),
            )
            .as_deref(),
            behavior_block.as_deref(),
        )
        .as_deref(),
        client_system_prompt.as_deref(),
    )
    .unwrap_or_default();

    // A bot's chat runs as the bot in gizzi: its persona leads, the user's
    // personal instruction files and skills stay out, and a Claude CLI brain
    // gets settings isolation + the bot's tool policy (`bot_turn_marker`).
    let bot_marker = agent_id
        .as_deref()
        .and_then(|aid| crate::agent_session_routes::bot_turn_marker(&state.db, aid, Some(&chat_id)))
        .or_else(|| crate::agent_session_routes::session_bot_marker(&state.db, &chat_id));

    // Chat sessions (Cowork folded into Chat) also get the user's Cowork
    // settings: their global instructions and the folder to save files in
    // (created here, and allowed without an outside-directory prompt).
    // A bot other than the user's main bot keeps its own persona only.
    let origin_surface = state.db.get_session_origin_surface(&chat_id).ok().flatten();
    let bot_is_main = bot_marker.as_ref().map(|marker| {
        marker["id"]
            .as_str()
            .map_or(false, |id| crate::agent_session_routes::is_main_bot(&state.db, id))
    });
    let is_chat_task = !is_preview && applies_cowork_prefs(origin_surface.as_deref(), bot_is_main);
    let system_prompt = if is_chat_task {
        let db = state.db.clone();
        let uid = user_id_for_record.clone();
        let prefs = tokio::task::spawn_blocking(move || {
            db.connect()
                .ok()
                .map(|conn| crate::cowork_preferences_routes::load_prefs(&conn, &uid))
        })
        .await
        .ok()
        .flatten();
        match prefs {
            Some(prefs) => {
                if let Some(folder) = prefs.effective_files_location() {
                    if let Err(e) = std::fs::create_dir_all(&folder) {
                        warn!(folder = %folder, error = %e, "couldn't create the Cowork files folder");
                    }
                }
                crate::cowork_preferences_routes::ensure_folder_permissions_synced(&user_id_for_record, &prefs);
                match prefs.session_context() {
                    Some(context) if system_prompt.trim().is_empty() => context,
                    Some(context) => format!("{system_prompt}\n\n{context}"),
                    None => system_prompt,
                }
            }
            None => system_prompt,
        }
    } else {
        system_prompt
    };

    // Parse model from runtimeModelId or modelId — strip provider prefix if present.
    // Client-sent model ids always win; without one, fall back to the agent's
    // provider/model, then to the explicit default (env or the user's saved
    // pick). No choice anywhere → 409 no_brain; the apps ask the user to pick.
    let (default_provider, default_model_id) = default_model();
    let default_label = (!crate::config::is_no_brain(&default_provider, &default_model_id))
        .then(|| format!("{}/{}", default_provider, default_model_id));
    let agent_model_label = if agent.provider.trim().is_empty() || agent.model.trim().is_empty() {
        None
    } else {
        Some(format!("{}/{}", agent.provider, agent.model))
    };
    // A plain chat on a runtime: its stored brain (or the runtime CLI's
    // default) before the agent/default fallbacks.
    let runtime_label = crate::agent_session_routes::plain_runtime_turn_model(&state.db, &chat_id, None, None)
        .map(|(p, m)| format!("{p}/{m}"));
    let Some(raw_model) = body_json
        .get("runtimeModelId")
        .or_else(|| body_json.get("modelId"))
        .and_then(|v| v.as_str())
        .filter(|v| !v.trim().is_empty())
        .or(runtime_label.as_deref())
        .or(agent_model_label.as_deref())
        .or(default_label.as_deref())
        // Frontend model ids use the `provider::model` convention; the runtime
        // expects `provider/model`. Normalize so both forms route.
        .map(|raw| raw.replace("::", "/"))
    else {
        return crate::config::no_brain_error().into_response();
    };

    let (provider_id, model_id) = if let Some((p, m)) = raw_model.split_once('/') {
        (p.to_string(), m.to_string())
    } else {
        (default_provider, raw_model.clone())
    };
    // A saved choice of a retired CLI model id (`claude-cli/claude-fable-5-1`)
    // keeps working: it runs as the catalog's replacement. Only renames the
    // user's own choice; never picks one.
    let model_id = match crate::cli_catalog::find(&provider_id) {
        Some(tool) => tool.current_model_id(&model_id).to_string(),
        None => model_id,
    };
    // A plain chat created on a runtime (`metadata.botBrain` / `runtime`,
    // Harness & Bots 2.0) runs every turn on that runtime's CLI. A model the
    // client sent is kept when that CLI runs it; with none sent, the session's
    // stored brain wins over the agent/default fallback above.
    let client_sent_model = body_json
        .get("runtimeModelId")
        .or_else(|| body_json.get("modelId"))
        .and_then(|v| v.as_str())
        .is_some_and(|v| !v.trim().is_empty());
    let (provider_id, model_id) = match crate::agent_session_routes::plain_runtime_turn_model(
        &state.db,
        &chat_id,
        client_sent_model.then_some(provider_id.as_str()),
        client_sent_model.then_some(model_id.as_str()),
    ) {
        Some(pair) => pair,
        None => (provider_id, model_id),
    };

    let gizzi = gizzi_base();
    let assistant_message_id = resume
        .as_ref()
        .and_then(|r| r.message_id.clone())
        .unwrap_or_else(|| format!("msg_{}", Uuid::new_v4().simple()));
    let model_label = format!("{}/{}", provider_id, model_id);

    // D16 — a send to a subscription (fabric) model is the human act behind
    // its task: mint the single-use action here, where the person pressed
    // send. gizzi hands it to the forwarder; nothing else can start the task.
    // A resume re-attaches to a send already approved; it mints nothing new.
    let subscription_action = if resume.is_none() {
        chat_send_human_action(&state, &headers, &provider_id, &user_id_for_record).await
    } else {
        None
    };

    // Auth-aware client: password-protected Gizzi daemons expect Basic auth
    // (GIZZI_PASSWORD/GIZZI_SERVER_PASSWORD env, or a Basic header forwarded by
    // the desktop shell). Sharing agent_session_routes::gizzi_client keeps the
    // auth boundary rules in one place. Note it carries no overall timeout on
    // purpose — the /event SSE stream below is long-lived.
    let client = gizzi_client(&headers);

    // For non-cloud harness modes (subprocess, local, BYOK), push credentials
    // and config to Gizzi before creating the session so the chosen brain is
    // authenticated. This is what makes Claude CLI / local brains work through
    // the /api/agent-chat bridge.
    let harness = build_gizzi_harness_for_provider(&provider_id);
    let model_ref = json!({ "providerID": provider_id, "modelID": model_id });
    if resume.is_none() {
        configure_harness_on_gizzi(&client, &gizzi, harness.as_ref(), &model_ref).await;
    }

    let resumed_session = match &resume {
        Some(_) => match resumable_gizzi_session(&client, &gizzi, &chat_id).await {
            Some(id) => Some(id),
            None => {
                return (
                    StatusCode::CONFLICT,
                    Json(json!({ "error": "resume_unavailable" })),
                )
                    .into_response();
            }
        },
        None => None,
    };
    let resolved_session = match resumed_session {
        Some(id) => Ok(id),
        None => {
            get_or_create_gizzi_session(
                &client,
                &gizzi,
                &chat_id,
                if is_preview { STYLE_PREVIEW_PERMISSION_MODE } else { parse_permission_mode(&body_json) },
                agent_id.as_deref(),
                chat_run.as_ref().map(|r| r.run_id.as_str()),
            )
            .await
        }
    };
    let gizzi_session_id = match resolved_session {
        Ok(id) => id,
        Err(err) if is_preview => {
            // The runtime would not take the strictest mode: it cannot keep
            // tools off, so no preview runs on it.
            warn!(error = %err, "style preview: runtime refused the strict permission mode");
            return (
                StatusCode::CONFLICT,
                Json(json!({ "error": "style_preview_runtime_too_old", "message": STYLE_PREVIEW_OLD_RUNTIME })),
            )
                .into_response();
        }
        Err(err) => {
            warn!(error = %err, "Failed to get or create Gizzi session");
            settle_chat_run(&chat_run, false, Some(&err)).await;
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({ "error": err })),
            )
                .into_response();
        }
    };

    // A capped bot, or a room with one, asks before it writes. No such turn runs with open tools.
    if resume.is_none() && !is_preview {
        let acting = bot_marker.as_ref().and_then(|marker| marker["id"].as_str());
        if let Err(message) = crate::seat_caps::hold_turn(&state.db, &chat_id, &gizzi_session_id, acting).await {
            settle_chat_run(&chat_run, false, Some(&message)).await;
            return (StatusCode::CONFLICT, Json(json!({ "error": "seat_cap_not_applied", "message": message }))).into_response();
        }
    }

    info!(session_id = %chat_id, gizzi_session_id = %gizzi_session_id, model = %model_label, "agent-chat bridge → gizzi");

    // A preview's session is removed when the stream ends.
    let preview_cleanup = is_preview.then(|| StylePreviewCleanup {
        client: client.clone(),
        gizzi: gizzi.clone(),
        chat_id: chat_id.clone(),
        session_id: gizzi_session_id.clone(),
    });

    // Re-sent on every message POST: the session-create above only runs once
    // per chatId (cached in GIZZI_CHAT_SESSIONS), while the agent-event-bridge
    // binding in gizzi needs the current run id each turn.
    let agent_id_for_messages = agent_id.clone();
    let run_id_for_messages = chat_run.as_ref().map(|r| r.run_id.clone());

    // A:// §7/§16: this chat turn participates in the canonical DAG. Resolve
    // (or lazily create) the session's run through the native chat id and
    // mark it running for the duration of the turn. Best-effort: streaming
    // must work even if the DAG write fails.
    let permission_mode = parse_permission_mode(&body_json).to_string();
    let session_dag = tokio::task::spawn_blocking({
        let db = state.db.clone();
        let user_id = user_id_for_record.clone();
        let chat_id = chat_id.clone();
        move || {
            let mut conn = db.connect()?;
            link_chat_turn(&mut conn, &user_id, &chat_id, is_preview)
        }
    })
    .await;
    let session_link = match session_dag {
        Ok(Ok(link)) => link,
        Ok(Err(e)) => {
            warn!("session DAG ensure failed: {}", e);
            None
        }
        Err(e) => {
            warn!("session DAG task panicked: {}", e);
            None
        }
    };

    // Card repair (card_repair.rs): a broken card's check from this chat's
    // last turn rides along with this send, once; a new failure is queued
    // for the next send unless this turn was already the retry.
    let repair_user = user_id_for_record.clone();
    let repair_chat = chat_id.clone();
    let skill_chat_id = chat_id.clone();
    let skill_agent_id = agent_id.clone();
    let repair_note = if resume.is_none() && !is_preview && crate::card_repair::enabled() {
        crate::card_repair::take(&repair_user, &repair_chat)
    } else {
        None
    };

    let stream = async_stream::stream! {
        let _preview_cleanup = preview_cleanup;
        let msg_id = assistant_message_id.clone();
        let session_id = gizzi_session_id.clone();
        let dag_link = session_link.clone();
        // Tool callID → gizzi permission request id, so a tool job can carry
        // the approval row it was gated on (A:// §12 binding analog).
        let mut approval_by_call: std::collections::HashMap<String, String> = std::collections::HashMap::new();
        // Visible reply text, capped, for the turn's memory entry.
        let mut reply_text = String::new();
        let resuming = resume.is_some();
        // Resume cursor: the newest gizzi session-trace sequence whose effects
        // this stream has delivered. Every frame carries it as its SSE id; a
        // client whose stream drops re-attaches with it and gets exactly what
        // it missed (see `resume` / `fetch_resume_seed`).
        let mut trace_cursor: u64 = match &resume {
            Some(r) => r.cursor,
            None => fetch_trace_head(&client, &gizzi, &session_id).await.unwrap_or(0),
        };

        if !resuming {
            let mut start_frame = json!({
                "type": "message_start",
                "messageId": msg_id,
                "modelId": model_label,
                "runtimeModelId": model_label,
                "cursor": trace_cursor,
            });
            // Lets a client tell a runtime that honours `stylePreview` from
            // an old one that ignored the key.
            if is_preview {
                start_frame["stylePreview"] = json!(true);
            }
            yield Ok::<Event, Infallible>(sse_frame(trace_cursor).data(start_frame.to_string()));
        }

        // Subscribe to the gizzi event stream BEFORE sending the message so we
        // don't miss any events that fire immediately after the POST.
        let event_resp = match client
            .get(format!("{}/event", gizzi))
            .header("Accept", "text/event-stream")
            .send()
            .await
        {
            Ok(r) => r,
            Err(e) => {
                warn!("Failed to connect to gizzi event stream: {}", e);
                settle_chat_run(&chat_run, false, Some(&format!("gizzi event stream unavailable: {}", e))).await;
                yield Ok(sse_frame(trace_cursor).data(json!({
                    "type": "finish",
                    "messageId": msg_id,
                    "status": "error",
                    "metadata": { "status": "error", "error": format!("gizzi event stream unavailable: {}", e) },
                }).to_string()));
                return;
            }
        };

        // POST message to gizzi. `effort` is the picker's thinking level. It is
        // kept only when the model takes it (model-thinking.json) and goes to
        // gizzi as the turn's `variant`, which gizzi turns into the vendor's
        // own setting (Claude effort, OpenAI reasoning effort, Gemini thinking
        // level) or the CLI's flag. gizzi ignores a bare `effort` field.
        let effort = body_json
            .get("effort")
            .and_then(|v| v.as_str())
            .and_then(|level| crate::model_thinking::checked_level(&model_id, level));

        // Composer attachments: `attachments: [{url?, dataBase64?, mediaType,
        // name?}]` — uploaded refs (POST /api/v1/uploads) or inline data URLs.
        // Each becomes a gizzi file part alongside the text part.
        let mut parts = vec![json!({ "type": "text", "text": message })];
        parts.extend(crate::gizzi_chat_stream::attachment_file_parts(
            body_json.get("attachments"),
        ));

        let mut gizzi_payload = json!({
            "parts": parts,
            "model": { "providerID": provider_id, "modelID": model_id },
        });
        if let Some(pin) = &provider_routing_pin {
            gizzi_payload["provider"] = pin.clone();
        }
        if let Some(effort) = &effort {
            gizzi_payload["effort"] = json!(effort);
            gizzi_payload["variant"] = json!(effort);
        }
        // The session's working folder (its project's folder): gizzi runs
        // the turn's tools and CLI agents there. "" clears it.
        if let Some(workdir) = body_json.get("workdir").and_then(|v| v.as_str()) {
            gizzi_payload["workdir"] = json!(workdir.trim());
        }
        // "+" prefix: APPEND to gizzi's default assembled system prompt
        // rather than replace it.
        if !system_prompt.trim().is_empty() {
            gizzi_payload["system"] = json!(format!("+{}", system_prompt.trim()));
        }
        if let Some(bot) = &bot_marker {
            gizzi_payload["bot"] = bot.clone();
        }
        // The bot's keys for its own tool processes, only when the signed-in user owns that bot and
        // the Vault rules let this turn have them. Nothing the client sends (`runtimeEnv`, key
        // values) is read. Looked up here, once gizzi is reachable and the turn is about to run: the
        // lookup spends the owner's one yes, and a turn that never starts must not use it up.
        // Top-level like `mcpProxy`: gizzi keeps it in memory for the turn.
        let key_bot = bot_marker.as_ref().and_then(|marker| marker["id"].as_str()).filter(|_| !is_preview && !resuming);
        if let Some(bot) = key_bot {
            let keys = crate::photon_routes::bot_tool_secrets(&state.db, &user_id_for_record, bot, &chat_id);
            crate::photon_routes::add_turn_keys(&mut gizzi_payload, &keys, bot, &chat_id);
        }
        // Turn-only layers: this turn's answer template (the deterministic
        // picker, crate::answer_shapes), the shared location, then a card
        // repair note when the last reply's cards failed the check
        // (crate::card_repair). Top-level and separate from `system`/`metadata`
        // (both are stored on the gizzi user message); gizzi holds them in
        // memory for the turn.
        if location_layer.is_some() {
            tracing::debug!(session_id = %session_id, "agent-chat: location layer added");
        }
        if repair_note.is_some() {
            tracing::debug!(session_id = %session_id, "agent-chat: card repair note added");
        }
        let template_line = crate::answer_shapes::turn_template_line(&message, client_system_prompt.as_deref());
        if let Some(layers) = turn_layers(template_line.as_deref(), location_layer.as_deref())
            .into_iter()
            .chain(repair_note.clone())
            .chain(skill_directive.clone())
            .reduce(|a, b| format!("{a}\n\n{}", b.trim()))
        {
            gizzi_payload["turnSystem"] = json!(layers);
        }
        // The same location, structured, for tools (lookup "here"): turn-only
        // like `turnSystem`, so gizzi never parses the layer's wording.
        if let Some(value) = &turn_location {
            gizzi_payload["turnLocation"] = value.clone();
        }

        // Composer tool options (the + menu / mobile "+" sheet):
        // `metadata.tools` carries {webSearch, research, toolAccess:
        // "auto"|"on_demand"|"always", disabledConnectors: [app ids]}. gizzi
        // applies them to this turn only (SessionPrompt.resolveTools).
        if is_preview {
            gizzi_payload["metadata"] =
                style_preview_metadata(gizzi_turn_metadata(&body_json, false));
        } else if let Some(metadata) = gizzi_turn_metadata(&body_json, bot_marker.is_some()) {
            gizzi_payload["metadata"] = metadata;
        }
        if let Some(action_id) = &subscription_action {
            if !gizzi_payload["metadata"].is_object() {
                gizzi_payload["metadata"] = json!({});
            }
            gizzi_payload["metadata"]["subscription"] = json!({ "action_id": action_id });
        }
        // Fast (the picker's tile): the account's priority tier, only for a
        // model whose account offers one (model-thinking.json `fast`, Codex).
        // gizzi sends it as the turn's service tier.
        if body_json.get("fast").and_then(|v| v.as_bool()) == Some(true)
            && crate::model_thinking::offers_fast(&model_id)
        {
            if !gizzi_payload["metadata"].is_object() {
                gizzi_payload["metadata"] = json!({});
            }
            gizzi_payload["metadata"]["service_tier"] = json!("priority");
        }

        // The user's MCP connectors reach gizzi only through the per-user proxy:
        // one turn-scoped server entry with a short-lived token bound to this
        // user and session. Connector credentials never leave allternit-api.
        // Top-level, not `metadata`: gizzi stores metadata on the user message,
        // and this token must stay in memory.
        // The token names who acts (its `isb`/`bot` claims): the bot this turn
        // runs as (`bot_marker`, decided above from the server's agents table
        // and gizzi's `bot` field), so the team rule gate never has to trust
        // session metadata or a client-sent agent id later.
        let acting_bot = bot_marker.as_ref().and_then(|marker| marker["id"].as_str());
        if let Some(proxy) = if is_preview {
            None
        } else {
            crate::mcp_user_proxy::proxy_registration(&state, &user_id_for_record, &session_id, acting_bot).await
        } {
            gizzi_payload["mcpProxy"] = proxy;
        }

        let mut message_req = client
            .post(format!("{}/session/{}/message", gizzi, session_id))
            .json(&gizzi_payload);
        if let Some(agent_id) = agent_id_for_messages.as_deref() {
            message_req = message_req.header("x-allternit-agent-id", agent_id);
        }
        if let Some(run_id) = run_id_for_messages.as_deref() {
            message_req = message_req.header("x-allternit-run-id", run_id);
        }
        // gizzi's message endpoint only returns once the whole turn has run.
        // Awaiting it before reading the event stream made every provider's
        // thinking, tool calls and text arrive in one burst at the end, so
        // it runs concurrently: events are relayed live below while the
        // prompt is in flight, and a failed prompt still ends the stream
        // with the runtime's error.
        // This task outlives the stream, so a job a person gave a bot is settled
        // here even when they close the app before the turn ends.
        let job_db = state.db.clone();
        let job_session = (!resuming && !is_preview).then(|| session_id.clone());
        let mut message_task = tokio::spawn(async move {
            if resuming {
                // Re-attaching to a running turn: nothing to send.
                return Ok(());
            }
            let job = job_session.and_then(|sid| crate::agent_session_routes::job_turn_started(&job_db, &sid));
            let settle = |finished: bool| {
                if let Some(job) = &job {
                    crate::agent_session_routes::job_turn_ended(&job_db, job, finished);
                }
            };
            match message_req.send().await {
                Ok(r) if r.status().is_success() => {
                    if job.is_some() {
                        // A turn that ended in an error answers 200 with the error on its message.
                        let reply = r.json::<serde_json::Value>().await.unwrap_or_default();
                        settle(reply.pointer("/info/error").is_none_or(serde_json::Value::is_null));
                    }
                    Ok(())
                }
                Ok(r) => {
                    settle(false);
                    let status = r.status();
                    let body = r.text().await.unwrap_or_default();
                    Err((Some(status), body))
                }
                Err(e) => {
                    settle(false);
                    Err((None, e.to_string()))
                }
            }
        });
        let mut message_done = resuming;

        // If the message endpoint returned a body with an agent response, ignore
        // it; we rely on the event stream for streaming replies.

        // Stream events from gizzi, forwarding text deltas for our session.
        //
        // Parked-turn behavior: when gizzi's tool guard asks for approval
        // (permission.asked below), the tool call blocks on a pending promise
        // and the session stays busy — no session.status idle arrives — so
        // this loop correctly keeps the SSE stream open until the user
        // replies (modal → POST /api/v1/cowork/approvals → decide route →
        // gizzi reply relay) and the turn completes. Do NOT add an idle
        // timeout that ends the stream while a turn is parked on approval.
        let mut buf = String::new();
        let mut byte_stream = event_resp.bytes_stream();
        // A resumed stream joins a turn already running (idle then ends it).
        let mut was_busy = resuming;
        let mut saw_text = false;
        let mut saw_tool = false;
        let mut turn_error: Option<String> = None;
        // partID → type tracking: `message.part.updated` carries the part's
        // type ("text" | "reasoning" | "tool" | …) while the deltas don't,
        // so reasoning streams can be forwarded as thinking deltas instead
        // of being flattened into the visible reply text.
        let mut reasoning_parts = std::collections::HashSet::<String>::new();
        // Parts whose type has been declared by a `message.part.updated`.
        // Deltas for an undeclared part are held here (in order) until its
        // declaration arrives, so an early reasoning delta can never leak
        // into the reply as text.
        let mut known_parts = std::collections::HashSet::<String>::new();
        // Parts whose deltas are visible reply text. Tool parts also stream
        // deltas (the model's tool-call input); those are not reply text.
        let mut text_parts = std::collections::HashSet::<String>::new();
        let mut pending_deltas: Vec<(String, String)> = Vec::new();
        // callID → whether its tool_use start / final frame went out, so each
        // tool call reaches the client as exactly one start and one end.
        let mut tool_frames_sent: HashMap<String, ToolFrameState> = HashMap::new();
        // callID → last `progress_detail` forwarded as a `tool_progress` frame.
        let mut tool_progress_sent: HashMap<String, String> = HashMap::new();
        // Newest assistant usage seen on the bus (message.updated carries the
        // full message info incl. tokens) — attached to the finish frame.
        let mut last_usage: Option<serde_json::Value> = None;
        // Memory entries the turn's memory tools touched (gizzi `memory_refs`),
        // attached to the finish frame's metadata for the "Used memory" chip.
        let mut last_memory_refs: Option<serde_json::Value> = None;
        // Assistant messages whose open-lane handoff frame went out.
        let mut handoffs_sent = std::collections::HashSet::<String>::new();
        // Latest context report (session.context.updated) and whether the
        // turn's token counts were estimated — folded into the finish usage.
        let mut last_context: Option<serde_json::Value> = None;
        let mut usage_estimated = false;
        // This session's assistant messages: only their file parts are files
        // the model generated (the user's attachments are file parts too).
        let mut assistant_messages = std::collections::HashSet::<String>::new();
        // Final text of this turn's assistant text parts that hold a card
        // (part id → gizzi message id, text): checked at the end of the turn.
        let mut card_texts = std::collections::BTreeMap::<String, (String, String)>::new();
        // File parts already framed (a replay and the live stream can overlap).
        let mut file_frames_sent = std::collections::HashSet::<String>::new();
        // Response-parts contract: source urls already framed this turn.
        let mut sources_sent = std::collections::HashSet::<String>::new();
        // Resume: deltas up to this trace sequence came from the replay; the
        // live stream's copies of them are skipped.
        let mut replayed_through: u64 = 0;
        if let Some(resume) = &resume {
            let seed = fetch_resume_seed(&client, &gizzi, &session_id, resume.cursor).await;
            for (part_id, part_type) in seed.part_types {
                match part_type.as_str() {
                    "text" => {
                        text_parts.insert(part_id.clone());
                    }
                    "reasoning" => {
                        reasoning_parts.insert(part_id.clone());
                    }
                    _ => {}
                }
                known_parts.insert(part_id);
            }
            assistant_messages.extend(seed.assistant_messages);
            replayed_through = seed.replayed_through;
            // Read before the first live block (gizzi sends server.connected
            // at once, so the loop wakes immediately).
            buf.push_str(&seed.blocks);
            if !seed.busy {
                buf.push_str(&format!(
                    "data: {}\n\n",
                    json!({ "type": "session.status", "properties": { "sessionID": session_id, "status": { "type": "idle" } } })
                ));
            }
        }

        'event_loop: loop {
            // Events first (biased): the prompt task finishing must not
            // pre-empt frames already waiting on the event stream.
            let next = tokio::select! {
                biased;
                chunk = byte_stream.next() => BridgeNext::Event(chunk),
                joined = &mut message_task, if !message_done => BridgeNext::Prompt(joined),
            };
            let chunk_result = match next {
                BridgeNext::Event(Some(chunk)) => chunk,
                BridgeNext::Event(None) => break 'event_loop,
                BridgeNext::Prompt(joined) => {
                    message_done = true;
                    let failure = match joined {
                        Ok(Ok(())) => None,
                        Ok(Err(failure)) => Some(failure),
                        Err(e) => Some((None, format!("prompt task failed: {}", e))),
                    };
                    let Some((status, body)) = failure else { continue 'event_loop };
                    let error = match status {
                        Some(status) => {
                            warn!(status = %status, body = %body, "Gizzi message endpoint failed");
                            format!("gizzi message failed ({}): {}", status, body)
                        }
                        None => {
                            warn!("Failed to send message to gizzi session: {}", body);
                            format!("gizzi unavailable: {}", body)
                        }
                    };
                    let error = style_preview_post_error(is_preview, status.map(|s| s.as_u16()), error);
                    // Pass the runtime's structured error through so clients
                    // can render targeted UI (e.g. a model picker on
                    // ProviderModelNotFoundError) instead of parsing a string.
                    let details = serde_json::from_str::<serde_json::Value>(&body).ok();
                    if let Some(link) = dag_link.clone() {
                        let db = state.db.clone();
                        let uid = user_id_for_record.clone();
                        let _ = tokio::task::spawn_blocking(move || {
                            let mut conn = db.connect()?;
                            crate::cowork::dag::settle_running_tool_jobs(&mut conn, &link.run_id, &uid, false)
                        })
                        .await;
                    }
                    settle_chat_run(&chat_run, false, Some(&error)).await;
                    yield Ok(sse_frame(trace_cursor).data(json!({
                        "type": "finish",
                        "messageId": msg_id,
                        "status": "error",
                        "metadata": { "status": "error", "error": error, "errorDetails": details },
                    }).to_string()));
                    return;
                }
            };
            let chunk = match chunk_result {
                Ok(b) => b,
                Err(e) => { warn!("Gizzi stream read error: {}", e); break; }
            };

            buf.push_str(&String::from_utf8_lossy(&chunk));

            // SSE blocks are separated by double newlines
            loop {
                let Some(block_end) = buf.find("\n\n") else { break };
                let block = buf[..block_end].to_string();
                buf = buf[block_end + 2..].to_string();

                // Extract the data line from the SSE block
                let data = block.lines()
                    .find(|l| l.starts_with("data:"))
                    .and_then(|l| l.strip_prefix("data:"))
                    .map(str::trim)
                    .unwrap_or("");

                if data.is_empty() { continue; }

                let Ok(event) = serde_json::from_str::<serde_json::Value>(data) else { continue };
                let event_type = event.get("type").and_then(|t| t.as_str()).unwrap_or("");
                let props = &event["properties"];

                let evt_session = props.get("sessionID").and_then(|v| v.as_str()).unwrap_or("");
                if !evt_session.is_empty() && evt_session != session_id {
                    continue; // different session — ignore
                }

                match event_type {
                    "message.updated" => {
                        // message.updated carries the full message info;
                        // keep the newest assistant usage so the finish frame
                        // can report real tokens (exact tok/s client-side).
                        let info = &props["info"];
                        let role = info.get("role").and_then(|v| v.as_str()).unwrap_or("");
                        let info_session = info.get("sessionID").and_then(|v| v.as_str()).unwrap_or("");
                        if role == "assistant" && info_session == session_id {
                            if let Some(id) = info.get("id").and_then(|v| v.as_str()) {
                                assistant_messages.insert(id.to_string());
                            }
                            if let Some(usage) = usage_from_message_info(info) {
                                last_usage = Some(usage);
                            }
                            if let Some(refs) = info.get("memory_refs").filter(|r| r.as_array().is_some_and(|a| !a.is_empty())) {
                                last_memory_refs = Some(refs.clone());
                            }
                            // Open lane: a refused turn answered by an open
                            // model (gizzi sets `handoff` on the message).
                            if let Some(handoff) = handoff_from_message_info(info) {
                                let id = info.get("id").and_then(|v| v.as_str()).unwrap_or("").to_string();
                                if handoffs_sent.insert(id) {
                                    yield Ok(sse_frame(trace_cursor).data(json!({
                                        "type": "handoff",
                                        "messageId": msg_id,
                                        "handoff": handoff,
                                    }).to_string()));
                                }
                            }
                            if turn_error.is_none() {
                                if let Some(err) = info.get("error") {
                                    let msg = gizzi_error_text(err);
                                    if msg != "Gizzi session error" {
                                        turn_error = Some(msg);
                                    }
                                }
                            }
                        }
                    }
                    "message.part.updated" => {
                        let part = &props["part"];
                        let part_type = part.get("type").and_then(|t| t.as_str()).unwrap_or("");
                        let part_id = part.get("id").and_then(|v| v.as_str()).unwrap_or("");
                        if part_type == "reasoning" && !part_id.is_empty() {
                            reasoning_parts.insert(part_id.to_string());
                        }
                        if part_type == "text" && !part_id.is_empty() {
                            text_parts.insert(part_id.to_string());
                        }
                        if !part_id.is_empty() && known_parts.insert(part_id.to_string()) {
                            let is_reasoning = part_type == "reasoning";
                            let (ready, held): (Vec<_>, Vec<_>) =
                                pending_deltas.drain(..).partition(|(id, _)| id == part_id);
                            pending_deltas = held;
                            for (_, delta_text) in ready {
                                if delta_route(part_type) == DeltaRoute::Drop {
                                    continue;
                                }
                                if !is_reasoning {
                                    saw_text = true;
                                    reply_text.push_str(&delta_text);
                                    if reply_text.len() > 2000 {
                                        reply_text.truncate(2000);
                                    }
                                }
                                yield Ok(sse_frame(trace_cursor).data(delta_frame(&msg_id, part_id, &delta_text, is_reasoning).to_string()));
                            }
                        }
                        // A:// §7: gizzi tool executions become lightweight
                        // DAG jobs on the session run (see cowork::dag).
                        if part_type == "text" {
                            if part
                                .get("text")
                                .and_then(|v| v.as_str())
                                .is_some_and(|t| !t.is_empty())
                            {
                                saw_text = true;
                            }
                            // Interactive answers: keep the latest full text of a
                            // part with a card; it's checked when the turn ends.
                            let text = part.get("text").and_then(|v| v.as_str()).unwrap_or("");
                            let message_id = part.get("messageID").and_then(|v| v.as_str()).unwrap_or("");
                            if !part_id.is_empty()
                                && !message_id.is_empty()
                                && part.get("sessionID").and_then(|v| v.as_str()) == Some(session_id.as_str())
                                && crate::openui_text::has_fence(text)
                            {
                                card_texts.insert(part_id.to_string(), (message_id.to_string(), text.to_string()));
                            }
                        }
                        // A file the model generated → an artifact card.
                        if part_type == "file"
                            && part.get("sessionID").and_then(|v| v.as_str()) == Some(session_id.as_str())
                            && part
                                .get("messageID")
                                .and_then(|v| v.as_str())
                                .is_some_and(|m| assistant_messages.contains(m))
                            && !part_id.is_empty()
                            && !file_frames_sent.contains(part_id)
                        {
                            if let Some(frame) = artifact_frame_for_file_part(part, &msg_id) {
                                file_frames_sent.insert(part_id.to_string());
                                yield Ok(sse_frame(trace_cursor).data(frame.to_string()));
                            }
                        }
                        if is_preview && style_preview_tool_part(part, &session_id) {
                            // A tool call in a preview: the runtime did not keep
                            // tools off. Stop the turn and say so.
                            let _ = client.post(format!("{}/session/{}/abort", gizzi, session_id)).send().await;
                            for frame in style_preview_old_runtime_frames(&msg_id) {
                                yield Ok(sse_frame(trace_cursor).data(frame.to_string()));
                            }
                            return;
                        }
                        if part_type == "tool"
                            && part.get("sessionID").and_then(|v| v.as_str()) == Some(session_id.as_str())
                        {
                            for mut frame in tool_frames_for_part(part, &msg_id, &mut tool_frames_sent, &mut tool_progress_sent) {
                                let settled_ok = frame["type"] == "tool_result";
                                // run_code: produced files → uploads (once per call, via
                                // its manifest), `files[]` + `run` on the frame. The file
                                // I/O runs on the blocking pool, not this stream.
                                if settled_ok && frame["toolName"] == "run_code" {
                                    if let Some(payload) = crate::gizzi_chat_stream::run_code_payload_async(
                                        part.clone(),
                                        Some(session_id.to_string()),
                                    )
                                    .await
                                    {
                                        crate::gizzi_chat_stream::merge_run_code_payload(&mut frame, payload);
                                    }
                                }
                                yield Ok(sse_frame(trace_cursor).data(frame.to_string()));
                                // MCP Apps: a completed tool whose connector declares a
                                // ui:// resource also yields an `mcp_app` frame.
                                if settled_ok {
                                    if let Some(app) = crate::mcp_apps::app_frame_for_tool_part(
                                        &state,
                                        &user_id_for_record,
                                        &msg_id,
                                        part,
                                    )
                                    .await
                                    {
                                        yield Ok(sse_frame(trace_cursor).data(app.to_string()));
                                    }
                                }
                            }
                        }
                        // Real citations / search results stored on the part
                        // (after its tool_result) → additive `source` frames.
                        if (part_type == "text" || part_type == "tool")
                            && part.get("sessionID").and_then(|v| v.as_str()) == Some(session_id.as_str())
                        {
                            for frame in source_frames_for_part(part, &msg_id, &mut sources_sent) {
                                yield Ok(sse_frame(trace_cursor).data(frame.to_string()));
                            }
                        }
                        if part_type == "tool" {
                            saw_tool = true;
                            if let (Some(tool), Some(call_id)) = (
                                part.get("tool").and_then(|v| v.as_str()),
                                part.get("callID").and_then(|v| v.as_str()),
                            ) {
                                let status = part
                                    .pointer("/state/status")
                                    .and_then(|v| v.as_str())
                                    .unwrap_or("");
                                // Only a skill that loaded counts: a refused one ends in `error`.
                                if status == "completed" {
                                    crate::skill_use::record_from_part(
                                        &state.db,
                                        &user_id_for_record,
                                        skill_agent_id.as_deref(),
                                        &skill_chat_id,
                                        call_id,
                                        part,
                                    )
                                    .await;
                                }
                                if status == "running" {
                                    if let Some(link) = dag_link.clone() {
                                        let db = state.db.clone();
                                        let uid = user_id_for_record.clone();
                                        let tool = tool.to_string();
                                        let call_id = call_id.to_string();
                                        let message_id = props
                                            .get("messageID")
                                            .and_then(|v| v.as_str())
                                            .unwrap_or("")
                                            .to_string();
                                        let approval = approval_by_call.get(&call_id).cloned();
                                        let _ = tokio::task::spawn_blocking(move || {
                                            let mut conn = db.connect()?;
                                            crate::cowork::dag::record_tool_job(
                                                &mut conn,
                                                &link.run_id,
                                                &uid,
                                                &tool,
                                                &call_id,
                                                &message_id,
                                                approval.as_deref(),
                                            )
                                        })
                                        .await;
                                    }
                                } else if status == "completed" || status == "error" {
                                    if let Some(link) = dag_link.clone() {
                                        let db = state.db.clone();
                                        let uid = user_id_for_record.clone();
                                        let call_id = call_id.to_string();
                                        let success = status == "completed";
                                        let error = part
                                            .pointer("/state/error")
                                            .and_then(|v| v.as_str())
                                            .map(str::to_string);
                                        let _ = tokio::task::spawn_blocking(move || {
                                            let mut conn = db.connect()?;
                                            crate::cowork::dag::complete_tool_job(
                                                &mut conn,
                                                &link.run_id,
                                                &uid,
                                                &call_id,
                                                success,
                                                error.as_deref(),
                                            )
                                        })
                                        .await;
                                    }
                                }
                            }
                        }
                    }
                    "message.part.delta" => {
                        let delta_text = props.get("delta").and_then(|v| v.as_str()).unwrap_or("");
                        let part_id = props.get("partID").and_then(|v| v.as_str()).unwrap_or("text-1");
                        let trace_seq = props.get("traceSeq").and_then(|v| v.as_u64()).unwrap_or(0);
                        let replayed = props.get("replayed").and_then(|v| v.as_bool()).unwrap_or(false);
                        if skip_live_delta(trace_seq, replayed, replayed_through) {
                            continue;
                        }
                        trace_cursor = trace_cursor.max(trace_seq);

                        if delta_text.is_empty() {
                        } else if !known_parts.contains(part_id) {
                            // Type not declared yet — hold until it is.
                            pending_deltas.push((part_id.to_string(), delta_text.to_string()));
                        } else if reasoning_parts.contains(part_id) {
                            // Reasoning part → thinking delta (the frontend's
                            // thought stream), not visible reply text.
                            yield Ok(sse_frame(trace_cursor).data(delta_frame(&msg_id, part_id, delta_text, true).to_string()));
                        } else if !text_parts.contains(part_id) {
                            // A tool (or other non-text) part's delta, e.g. the
                            // model's streamed tool-call input: shown through
                            // the tool frames, never as reply text.
                        } else {
                            saw_text = true;
                            reply_text.push_str(&delta_text);
                            if reply_text.len() > 2000 {
                                reply_text.truncate(2000);
                            }
                            yield Ok(sse_frame(trace_cursor).data(delta_frame(&msg_id, part_id, delta_text, false).to_string()));
                        }
                    }
                    "session.status" => {
                        let status_type = props.get("status")
                            .and_then(|s| s.get("type"))
                            .and_then(|t| t.as_str())
                            .unwrap_or("");

                        // G4: status_update's `phase` + `note` ride the status
                        // object; forward it whole so they pass unchanged.
                        if let Some(status) = props.get("status").filter(|s| s.get("phase").is_some() || s.get("note").is_some()) {
                            yield Ok(sse_frame(trace_cursor).data(json!({
                                "type": "session_status",
                                "messageId": msg_id,
                                "status": status,
                            }).to_string()));
                        }

                        if status_type == "busy" {
                            was_busy = true;
                        } else if status_type == "idle" && was_busy {
                            break 'event_loop;
                        }
                    }
                    "session.error" => {
                        let error = props.get("error").cloned().unwrap_or(json!({"message": "Unknown Gizzi error"}));
                        let error_text = gizzi_error_text(&error);
                        turn_error = Some(error_text.clone());
                        yield Ok(sse_frame(trace_cursor).data(json!({
                            "type": "error",
                            "messageId": msg_id,
                            "error": error_text,
                        }).to_string()));
                        break 'event_loop;
                    }
                    "session.context.updated" => {
                        if props.get("usageEstimated").and_then(|v| v.as_bool()) == Some(true) {
                            usage_estimated = true;
                        }
                        if let Some(used) = props.get("used").and_then(|v| v.as_u64()) {
                            let context = json!({
                                "used": used,
                                "window": props.get("window").cloned().unwrap_or(serde_json::Value::Null),
                                "basis": props.get("basis").and_then(|v| v.as_str()).unwrap_or("estimated"),
                            });
                            yield Ok(sse_frame(trace_cursor).data(json!({
                                "type": "context_usage",
                                "messageId": msg_id,
                                "context": context.clone(),
                            }).to_string()));
                            last_context = Some(context);
                        }
                    }
                    "todo.updated" => {
                        // The session's plan changed → one normalized `plan` frame.
                        if let Some(todos) = props.get("todos").and_then(|v| v.as_array()) {
                            yield Ok(sse_frame(trace_cursor).data(plan_frame_for_todos(todos, &msg_id).to_string()));
                        }
                    }
                    "session.model_switch" => {
                        // A terminal-held session's model switch (gizzi TerminalLive.ModelSwitch):
                        // forward it whole, the same frame gizzi's agent-compat route sends.
                        if let Some(sw) = props.as_object() {
                            let mut frame = serde_json::Map::new();
                            frame.insert("type".into(), json!("model_switch"));
                            frame.insert("messageId".into(), json!(msg_id));
                            for (k, v) in sw {
                                frame.insert(k.clone(), v.clone());
                            }
                            yield Ok(sse_frame(trace_cursor).data(serde_json::Value::Object(frame).to_string()));
                        }
                    }
                    "session.compacted" => {
                        // Context compaction ran on this session mid-turn —
                        // forward it so the chat can render a divider instead
                        // of going silent (mirrors gizzi's agent-compat route).
                        yield Ok(sse_frame(trace_cursor).data(json!({
                            "type": "context_compacted",
                            "messageId": msg_id,
                        }).to_string()));
                    }
                    "permission.asked" if is_preview => {
                        // A preview has no tools: refuse whatever asks. The
                        // tool part that follows ends the turn.
                        if let Some(request_id) = props.get("id").and_then(|v| v.as_str()).filter(|s| !s.is_empty()) {
                            let _ = client
                                .post(format!("{}/permission/{}/reply", gizzi, request_id))
                                .json(&style_preview_reject_body())
                                .send()
                                .await;
                        }
                    }
                    "permission.asked" => {
                        // The tool guard parked the turn on this approval.
                        // Surface it twice: a cowork_approvals row for the
                        // ApprovalGate poller, and a tool_permission SSE
                        // event so the client's permission modal fires
                        // instantly. toolCallId is the gizzi request id — the
                        // same key the row is stored under — so a modal reply
                        // POSTs actionId=<that id> to /api/v1/cowork/approvals
                        // and the decide route relays it to the runtime.
                        if let Some(request_id) = props
                            .get("id")
                            .and_then(|v| v.as_str())
                            .filter(|s| !s.is_empty())
                        {
                            // Remember which tool call this ask gates so the
                            // tool's DAG job can carry the approval binding.
                            if let Some(call_id) = props
                                .pointer("/tool/callID")
                                .and_then(|v| v.as_str())
                                .filter(|s| !s.is_empty())
                            {
                                approval_by_call.insert(call_id.to_string(), request_id.to_string());
                            }
                            let content = gizzi_permission_approval_content(props).to_string();
                            let db = state.db.clone();
                            let uid = user_id_for_record.clone();
                            let rid = request_id.to_string();
                            // INSERT OR IGNORE: gizzi may re-publish the ask
                            // (e.g. after an SSE reconnect replay); the row is
                            // keyed by the request id so it stays idempotent.
                            let (ap_db, ap_uid, ap_rid, ap_content) = (db.clone(), uid.clone(), rid.clone(), content.clone());
                            let fresh = tokio::task::spawn_blocking(
                                move || -> Result<bool, rusqlite::Error> {
                                    let fresh = record_gizzi_permission_ask(&db.connect()?, &uid, &rid, &content)?;
                                    if fresh {
                                        // Plan step 11a: the ask is also a kernel approval request.
                                        crate::authority::adapters::cowork::link_row(&db, &rid);
                                    }
                                    Ok(fresh)
                                },
                            )
                            .await;
                            // Autopilot (floor_autopilot_eval): a fresh ask from a bot thread may be
                            // approved once by the main bot under the user's rules. Never blocks the stream.
                            if matches!(fresh, Ok(Ok(true))) {
                                tokio::spawn(crate::floor_autopilot_eval::after_permission_ask(ap_db, ap_uid, ap_rid, ap_content));
                            }

                            yield Ok(sse_frame(trace_cursor).data(json!({
                                "type": "tool_permission",
                                "toolCallId": request_id,
                                "toolName": props
                                    .get("permission")
                                    .and_then(|v| v.as_str())
                                    .unwrap_or("tool_use"),
                                "messageId": props
                                    .pointer("/tool/messageID")
                                    .and_then(|v| v.as_str())
                                    .unwrap_or(""),
                                "metadata": tool_permission_frame_metadata(&session_id, &request_id, &props),
                            }).to_string()));
                        }
                    }
                    // "permission.replied" is the runtime confirming a reply
                    // our decide route already relayed — the stream consumer
                    // needs no separate signal, so it is deliberately ignored.
                    "permission.replied" => {}
                    _ => {}
                }
            }
        }

        // Finish usage carries the context report and the estimated flag so a
        // provider that reports nothing still yields honest telemetry.
        if last_context.is_some() || usage_estimated {
            let mut usage = last_usage.take().unwrap_or_else(|| json!({}));
            if let Some(context) = &last_context {
                usage["contextUsed"] = context["used"].clone();
                if !context["window"].is_null() {
                    usage["contextWindow"] = context["window"].clone();
                }
                usage["contextBasis"] = context["basis"].clone();
            }
            if usage_estimated {
                usage["estimated"] = json!(true);
            }
            last_usage = Some(usage);
        }

        // Deltas whose part was never declared can only be reply text.
        for (part_id, delta_text) in pending_deltas.drain(..) {
            saw_text = true;
            reply_text.push_str(&delta_text);
            yield Ok(sse_frame(trace_cursor).data(delta_frame(&msg_id, &part_id, &delta_text, false).to_string()));
        }

        // Turn end: typed Result on the session run + the A-T2 memory grant.
        // Idle with no text and no tools is an error (quota 403s used to
        // look like a successful empty complete). Idempotent on the
        // assistant message id, so an SSE replay does not duplicate them.
        // A resumed stream's reply started before it attached: an empty tail
        // is not "no model output".
        let finish = cowork_turn_finish(saw_text || resuming, saw_tool, turn_error);
        if finish.status == "error" {
            if let Some(err) = &finish.error {
                yield Ok(sse_frame(trace_cursor).data(json!({
                    "type": "error",
                    "messageId": msg_id,
                    "error": err,
                }).to_string()));
            }
        }
        if let Some(link) = dag_link {
            let db = state.db.clone();
            let uid = user_id_for_record.clone();
            let msg_id_for_dag = msg_id.clone();
            let usage = last_usage.clone().unwrap_or_else(|| json!({}));
            let mode = permission_mode.clone();
            let turn_status = finish.status.to_string();
            let summary = if finish.status == "error" {
                format!(
                    "cowork turn {msg_id} failed: {}",
                    finish.error.as_deref().unwrap_or("no model output")
                )
            } else if reply_text.trim().is_empty() {
                format!("cowork turn {msg_id} (no text output)")
            } else {
                format!("cowork turn: {}", reply_text.trim())
            };
            let session_row_id = link.session_id.clone();
            let run_id = link.run_id.clone();
            let settle_ok = finish.status != "error";
            let _ = tokio::task::spawn_blocking(move || {
                let mut conn = db.connect()?;
                // The loop stops reading at idle, so a tool whose final
                // update lands later would leave its job running forever.
                crate::cowork::dag::settle_running_tool_jobs(&mut conn, &run_id, &uid, settle_ok)?;
                crate::cowork::dag::record_turn_result(
                    &mut conn,
                    &run_id,
                    &uid,
                    &msg_id_for_dag,
                    &turn_status,
                    usage,
                    &mode,
                )?;
                crate::cowork::dag::record_turn_memory(
                    &mut conn,
                    &uid,
                    &run_id,
                    &session_row_id,
                    &summary,
                )?;
                Ok::<_, rusqlite::Error>(())
            })
            .await;
        }

        settle_chat_run(
            &chat_run,
            finish.status == "complete",
            finish.error.as_deref(),
        )
        .await;
        // Interactive answers: check every card this turn wrote against the
        // catalog, tell the app (diagnostics + text fallback per card) and
        // keep the result with the message so a reload shows the same.
        for (message_id, checks) in card_checks_by_message(&card_texts).into_iter().filter(|_| !is_preview) {
            yield Ok(sse_frame(trace_cursor).data(json!({
                "type": "card_check",
                "messageId": msg_id,
                "gizziMessageId": message_id,
                "cards": checks,
            }).to_string()));
            let db = state.db.clone();
            let uid = user_id_for_record.clone();
            let sid = session_id.clone();
            let _ = tokio::task::spawn_blocking(move || {
                let conn = db.connect()?;
                crate::card_meta::record_checks(&conn, &uid, &sid, &message_id, &checks)
            })
            .await;
        }
        // Card repair: failed cards go back to the model with the next send
        // (bounded to one retry — a turn that carried a note never queues one).
        if finish.status != "error" && !is_preview && crate::card_repair::enabled() {
            let note = crate::card_repair::repair_note(card_texts.values().map(|(_, text)| text.as_str()));
            if crate::card_repair::should_queue(repair_note.is_some(), &note) {
                if let Some(note) = note {
                    crate::card_repair::queue(&repair_user, &repair_chat, note);
                }
            }
        }
        let mut finish_frame = cowork_turn_finish_frame(&msg_id, &finish, last_usage.as_ref());
        if let Some(refs) = last_memory_refs.take() {
            finish_frame["metadata"]["memoryRefs"] = refs;
        }
        yield Ok(sse_frame(trace_cursor).data(finish_frame.to_string()));
    };

    Sse::new(stream)
        .keep_alive(KeepAlive::default())
        .into_response()
}

async fn body_to_bytes(
    body: Body,
) -> Result<axum::body::Bytes, Box<dyn std::error::Error + Send + Sync>> {
    use http_body_util::BodyExt;
    let collected = body.collect().await?;
    Ok(collected.to_bytes())
}


#[cfg(test)]
mod tests {
    #[test]
    fn prompt_files_lose_the_web_json_frontmatter_only() {
        use super::strip_json_frontmatter as strip;
        assert_eq!(strip("---\n{\n  \"a\": 1\n}\n---\n# SOUL\nHi".into()), "# SOUL\nHi");
        assert_eq!(strip("# SOUL\nHi\n---\nmore".into()), "# SOUL\nHi\n---\nmore");
        assert_eq!(strip("---\ntitle: x\n---\nbody".into()), "---\ntitle: x\n---\nbody");
        assert_eq!(strip("---\n{unclosed".into()), "---\n{unclosed");
    }


    use serde_json::json;

    fn prefs_conn() -> rusqlite::Connection {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE user_agent_preferences (
                user_id TEXT PRIMARY KEY, response_style TEXT, custom_instructions TEXT,
                full_name TEXT, preferred_name TEXT, occupation TEXT, personal_preferences TEXT,
                updated_at TEXT);
             INSERT INTO user_agent_preferences
                (user_id, response_style, custom_instructions, full_name, preferred_name, occupation, personal_preferences)
             VALUES ('u1', 'detailed', 'saved note', 'Full Name', 'Nick', 'Dev', 'Plain.');
             CREATE TABLE cowork_sessions (id TEXT PRIMARY KEY, user_id TEXT, title TEXT, status TEXT, mode TEXT, metadata TEXT);",
        )
        .unwrap();
        conn
    }

    #[test]
    fn style_preview_override_wins_and_saves_nothing() {
        let conn = prefs_conn();
        let saved = crate::agent_preferences_routes::load_preferences_row(&conn, "u1").unwrap().unwrap();
        let preview = super::parse_style_preview(&json!({
            "stylePreview": {"response_style": "concise", "custom_instructions": "preview note"}
        }))
        .unwrap();
        assert!(preview.is_some());
        let (style, instructions, profile) = super::apply_style_preview(saved.clone(), preview.as_ref());
        assert_eq!(style, "concise");
        assert_eq!(instructions, "preview note");
        // Profile still comes from the account.
        assert_eq!(profile.preferred_name, "Nick");
        // The saved row is untouched.
        let after = crate::agent_preferences_routes::load_preferences_row(&conn, "u1").unwrap().unwrap();
        assert_eq!(after.0, "detailed");
        assert_eq!(after.1, "saved note");
        // No preview: the saved row is used as is.
        let (style, instructions, _) = super::apply_style_preview(saved, None);
        assert_eq!((style.as_str(), instructions.as_str()), ("detailed", "saved note"));
    }

    #[test]
    fn style_preview_is_validated_like_the_preferences_put() {
        for style in ["concise", "balanced", "detailed", "learning", "custom"] {
            assert!(super::parse_style_preview(&json!({"stylePreview": {"response_style": style}}))
                .unwrap()
                .is_some());
        }
        let bad = super::parse_style_preview(&json!({"stylePreview": {"response_style": "wordy"}})).unwrap_err();
        assert_eq!(bad["error"], "invalid_response_style");
        assert!(super::parse_style_preview(&json!({"stylePreview": {}})).is_err());
        assert!(super::parse_style_preview(&json!({"stylePreview": {"response_style": "custom", "custom_instructions": 5}})).is_err());
    }

    #[test]
    fn bodies_without_style_preview_are_unchanged() {
        assert_eq!(super::parse_style_preview(&json!({"chatId": "c", "message": "hi"})), Ok(None));
        assert_eq!(super::parse_style_preview(&json!({"stylePreview": null})), Ok(None));
    }

    #[test]
    fn a_style_preview_turn_is_not_listed_as_a_chat() {
        let mut conn = prefs_conn();
        let link = super::link_chat_turn(&mut conn, "u1", "style-preview-abc", true).unwrap();
        assert!(link.is_none());
        let rows: i64 = conn
            .query_row("SELECT COUNT(*) FROM cowork_sessions", [], |r| r.get(0))
            .unwrap();
        assert_eq!(rows, 0);
    }

    #[test]
    fn a_style_preview_refuses_asks_and_stops_on_a_tool_call() {
        assert_eq!(super::style_preview_reject_body()["reply"], "reject");
        assert_eq!(super::STYLE_PREVIEW_PERMISSION_MODE, "dontAsk");
        let tool = json!({"type": "tool", "sessionID": "ses_1", "callID": "c1"});
        assert!(super::style_preview_tool_part(&tool, "ses_1"));
        assert!(!super::style_preview_tool_part(&tool, "ses_2"));
        assert!(!super::style_preview_tool_part(&json!({"type": "text", "sessionID": "ses_1"}), "ses_1"));
        let frames = super::style_preview_old_runtime_frames("m1");
        assert_eq!(frames[0]["type"], "error");
        assert_eq!(
            frames[0]["error"],
            "This computer's runtime is too old to preview a style. Update Allternit and try again."
        );
        assert_eq!(frames[1]["status"], "error");
    }

    #[test]
    fn a_runtime_that_rejects_tools_none_gets_the_old_runtime_error() {
        let fallback = || "gizzi message failed (400): bad tools".to_string();
        assert_eq!(super::style_preview_post_error(true, Some(400), fallback()), super::STYLE_PREVIEW_OLD_RUNTIME);
        assert_eq!(super::style_preview_post_error(true, Some(422), fallback()), super::STYLE_PREVIEW_OLD_RUNTIME);
        assert_eq!(super::style_preview_post_error(true, Some(500), fallback()), fallback());
        assert_eq!(super::style_preview_post_error(false, Some(400), fallback()), fallback());
    }

    #[test]
    fn the_style_preview_status_reports_the_remaining_count() {
        let user = format!("status-test-{}", uuid::Uuid::new_v4());
        let body = |u: &str| super::style_preview_status_body(crate::rate_limit::style_preview_remaining(u));
        assert_eq!(body(&user), json!({"supported": true, "remaining": 20, "limit": 20}));
        assert!(crate::rate_limit::style_preview_allowed(&user));
        assert!(crate::rate_limit::style_preview_allowed(&user));
        assert_eq!(body(&user)["remaining"], 18);
        // Asking does not spend a preview.
        assert_eq!(body(&user)["remaining"], 18);
    }

    #[test]
    fn a_style_preview_runs_with_no_tools() {
        let meta = super::style_preview_metadata(Some(json!({
            "tools": {"toolAccess": "always", "computer": true, "webSearch": true},
            "time_zone": "UTC"
        })));
        assert_eq!(meta["tools"], json!({"toolAccess": "none"}));
        assert_eq!(super::style_preview_metadata(None)["tools"]["toolAccess"], "none");
    }

    #[test]
    fn the_style_preview_cap_answers_429() {
        let user = format!("cap-test-{}", uuid::Uuid::new_v4());
        for _ in 0..crate::rate_limit::STYLE_PREVIEW_PER_HOUR {
            assert!(crate::rate_limit::style_preview_allowed(&user));
        }
        assert!(!crate::rate_limit::style_preview_allowed(&user));
        assert_eq!(super::style_preview_cap_response().status(), axum::http::StatusCode::TOO_MANY_REQUESTS);
    }

    #[test]
    fn resume_requests_need_a_cursor() {
        assert_eq!(super::parse_resume(&json!({"chatId": "c"})), None);
        assert_eq!(super::parse_resume(&json!({"resume": {}})), None);
        assert_eq!(
            super::parse_resume(&json!({"resume": {"cursor": 42, "messageId": "msg_1"}})),
            Some(super::ResumeRequest { cursor: 42, message_id: Some("msg_1".into()) })
        );
        assert_eq!(
            super::parse_resume(&json!({"resume": {"cursor": 0, "messageId": ""}})),
            Some(super::ResumeRequest { cursor: 0, message_id: None })
        );
    }

    #[test]
    fn live_deltas_the_replay_covered_are_skipped() {
        // Replay copies always pass; live copies at or below the replayed
        // sequence are duplicates; deltas without a trace sequence pass.
        assert!(!super::skip_live_delta(5, true, 10));
        assert!(super::skip_live_delta(5, false, 10));
        assert!(super::skip_live_delta(10, false, 10));
        assert!(!super::skip_live_delta(11, false, 10));
        assert!(!super::skip_live_delta(0, false, 10));
    }

    #[test]
    fn generated_file_parts_become_artifact_frames() {
        let part = json!({
            "id": "prt_1", "type": "file", "messageID": "m",
            "mime": "application/vnd.openxmlformats-officedocument.presentationml.presentation",
            "filename": "a1.pptx", "url": "data:application/octet-stream;base64,AA==",
            "source": {"type": "resource", "clientName": "generated", "uri": "fabric-artifact://a1",
                       "text": {"value": "Q3 deck", "start": 0, "end": 7}}
        });
        assert_eq!(
            super::artifact_frame_for_file_part(&part, "msg_1").unwrap(),
            json!({
                "type": "artifact", "messageId": "msg_1", "artifactId": "prt_1", "kind": "slides",
                "url": "data:application/octet-stream;base64,AA==",
                "mimeType": "application/vnd.openxmlformats-officedocument.presentationml.presentation",
                "title": "Q3 deck", "filename": "a1.pptx", "sourceUri": "fabric-artifact://a1"
            })
        );
        // No title from the source → the filename; images are images.
        let image = json!({"id": "p2", "type": "file", "mime": "image/png", "filename": "x.png", "url": "data:image/png;base64,AA=="});
        let frame = super::artifact_frame_for_file_part(&image, "m").unwrap();
        assert_eq!(frame["kind"], "image");
        assert_eq!(frame["title"], "x.png");
        // Not a file / no url → nothing.
        assert!(super::artifact_frame_for_file_part(&json!({"id": "p", "type": "text"}), "m").is_none());
        assert!(super::artifact_frame_for_file_part(&json!({"id": "p", "type": "file", "url": ""}), "m").is_none());
    }

    #[test]
    fn artifact_kinds_follow_the_media_type() {
        assert_eq!(super::artifact_kind_for_mime("image/webp"), "image");
        assert_eq!(super::artifact_kind_for_mime("application/vnd.ms-excel"), "sheet");
        assert_eq!(super::artifact_kind_for_mime("text/csv"), "sheet");
        assert_eq!(super::artifact_kind_for_mime("application/pdf"), "document");
        assert_eq!(super::artifact_kind_for_mime("video/mp4"), "video");
        assert_eq!(super::artifact_kind_for_mime("text/html"), "html");
    }

    #[test]
    fn trace_entries_replay_as_bus_events() {
        let delta = super::replay_block(&json!({
            "sequence": 7, "kind": "part.delta",
            "data": {"sessionID": "s", "messageID": "m", "partID": "p", "field": "text", "delta": "hi"}
        }))
        .unwrap();
        let event: serde_json::Value =
            serde_json::from_str(delta.strip_prefix("data: ").unwrap().trim_end()).unwrap();
        assert_eq!(event["type"], "message.part.delta");
        assert_eq!(event["properties"]["traceSeq"], 7);
        assert_eq!(event["properties"]["replayed"], true);
        assert_eq!(event["properties"]["delta"], "hi");
        assert!(delta.ends_with("\n\n"));

        let updated = super::replay_block(&json!({"sequence": 8, "kind": "part.updated", "data": {"id": "p", "type": "text"}})).unwrap();
        assert!(updated.contains("\"message.part.updated\""));
        assert!(super::replay_block(&json!({"sequence": 9, "kind": "scratchpad.read", "data": {}})).is_none());
    }

    /// A fake gizzi: two replay pages after the cursor, the newest messages,
    /// and a status map where the session is (or is not) busy.
    async fn fake_gizzi(busy: bool) -> String {
        use axum::{extract::Query, routing::get, Json, Router};
        use std::collections::HashMap;
        let app = Router::new()
            .route(
                "/session/ses_1/replay",
                get(|Query(q): Query<HashMap<String, String>>| async move {
                    let after: u64 = q.get("after").and_then(|v| v.parse().ok()).unwrap_or(0);
                    let delta = |seq: u64, text: &str| json!({"sequence": seq, "kind": "part.delta",
                        "data": {"sessionID": "ses_1", "messageID": "m2", "partID": "p_text", "field": "text", "delta": text}});
                    Json(match after {
                        10 => json!({"head": 12, "cursor": 11, "hasMore": true, "entries": [delta(11, " more")]}),
                        11 => json!({"head": 12, "cursor": 12, "hasMore": false, "entries": [
                            {"sequence": 12, "kind": "part.updated", "data": {"id": "p_file", "type": "file", "sessionID": "ses_1", "messageID": "m2"}}
                        ]}),
                        _ => json!({"head": 12, "cursor": after, "hasMore": false, "entries": []}),
                    })
                }),
            )
            .route(
                "/session/ses_1/messages",
                get(|| async {
                    Json(json!([
                        {"info": {"id": "m1", "role": "user"}, "parts": [{"id": "p_user", "type": "text"}]},
                        {"info": {"id": "m2", "role": "assistant"}, "parts": [
                            {"id": "p_think", "type": "reasoning"}, {"id": "p_text", "type": "text"}
                        ]}
                    ]))
                }),
            )
            .route(
                "/session/status",
                get(move || async move {
                    Json(if busy { json!({"ses_1": {"type": "busy"}}) } else { json!({}) })
                }),
            );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        format!("http://{addr}")
    }

    #[tokio::test]
    async fn resume_seed_replays_every_page_after_the_cursor() {
        let gizzi = fake_gizzi(true).await;
        let client = crate::net_client::client();
        let seed = super::fetch_resume_seed(&client, &gizzi, "ses_1", 10).await;
        assert_eq!(seed.replayed_through, 12);
        assert!(seed.busy);
        assert_eq!(seed.assistant_messages, vec!["m2".to_string()]);
        assert!(seed.part_types.contains(&("p_think".into(), "reasoning".into())));
        assert!(seed.part_types.contains(&("p_text".into(), "text".into())));
        // Both pages, in order, as SSE blocks.
        let blocks: Vec<&str> = seed.blocks.split("\n\n").filter(|b| !b.is_empty()).collect();
        assert_eq!(blocks.len(), 2);
        assert!(blocks[0].contains("\" more\"") && blocks[0].contains("\"traceSeq\":11"));
        assert!(blocks[1].contains("p_file"));

        assert_eq!(super::fetch_trace_head(&client, &gizzi, "ses_1").await, Some(12));
    }

    #[tokio::test]
    async fn resume_seed_reports_a_turn_that_already_ended() {
        let gizzi = fake_gizzi(false).await;
        let seed = super::fetch_resume_seed(&crate::net_client::client(), &gizzi, "ses_1", 12).await;
        assert!(!seed.busy);
        assert!(seed.blocks.is_empty());
        assert_eq!(seed.replayed_through, 12);
    }

    #[test]
    fn only_text_part_deltas_are_reply_text() {
        // Seen live: a Cloud model's streamed tool-call input rendered as
        // reply text ({"index":0,"id":"call_…","function":{…}}).
        assert_eq!(super::delta_route("text"), super::DeltaRoute::Text);
        assert_eq!(super::delta_route("reasoning"), super::DeltaRoute::Thinking);
        assert_eq!(super::delta_route("tool"), super::DeltaRoute::Drop);
        assert_eq!(super::delta_route("step-start"), super::DeltaRoute::Drop);
    }
    use super::*;

    #[test]
    fn tool_permission_frame_carries_the_run_code_script() {
        // Seen live 2026-11-12: the Chat approval card for run_code showed only
        // "python" because the frame dropped the ask's code/files.
        let props = json!({
            "permission": "run_code",
            "patterns": ["python"],
            "metadata": {
                "language": "python",
                "files": ["sales.csv"],
                "code": "import pandas as pd",
                "code_truncated": false
            }
        });
        let m = tool_permission_frame_metadata("ses_1", "per_1", &props);
        assert_eq!(m["code"], "import pandas as pd");
        assert_eq!(m["files"], json!(["sales.csv"]));
        assert_eq!(m["language"], "python");
        assert_eq!(m["code_truncated"], false);
        assert_eq!(m["patterns"], json!(["python"]));
        assert_eq!(m["requestId"], "per_1");
        // Other permissions do not copy arbitrary ask metadata.
        let bash = json!({ "permission": "bash", "patterns": ["ls"], "metadata": { "code": "x" } });
        assert!(tool_permission_frame_metadata("ses_1", "per_2", &bash).get("code").is_none());
    }

    #[test]
    fn handoff_frame_reads_the_message_handoff() {
        let info = json!({"id": "m", "role": "assistant", "handoff": {"from": "claude-cli/claude-sonnet", "to": "allternit/glm-5.3-flash-open"}});
        assert_eq!(
            handoff_from_message_info(&info),
            Some(json!({"from": "claude-cli/claude-sonnet", "to": "allternit/glm-5.3-flash-open"}))
        );
        assert_eq!(handoff_from_message_info(&json!({"id": "m"})), None);
        assert_eq!(handoff_from_message_info(&json!({"handoff": {"from": "", "to": "x"}})), None);
    }

    #[test]
    fn location_never_reaches_stored_message_fields() {
        let body = json!({
            "chatId": "c1",
            "message": "weather?",
            "systemPrompt": "client",
            "metadata": { "tools": { "webSearch": true }, "client_location": { "lat": 40.71 } },
            "client_location": {
                "lat": 40.71, "lon": -74.01, "accuracy_m": 30.0,
                "time_zone": "America/New_York", "at": chrono::Utc::now().to_rfc3339()
            }
        });
        // gizzi stores `metadata` and `system` on the user message: neither
        // may carry the location.
        let metadata = stored_turn_metadata(&body).unwrap();
        assert_eq!(metadata, json!({ "tools": { "webSearch": true } }));
        assert!(!metadata.to_string().contains("40.71"));
        let system = compose_system_instructions(
            None, None, None, None, "balanced", "", None,
            body.get("systemPrompt").and_then(|v| v.as_str()),
        )
        .unwrap();
        assert!(!system.contains("40.71") && !system.contains("Where the user is"));
        // The location rides the turn-only layer instead.
        let layer = crate::client_location::from_body(&body, chrono::Utc::now())
            .map(|loc| crate::client_location::location_layer(&loc))
            .unwrap();
        assert!(layer.starts_with("Where the user is (shared from their device just now, approximate): about 40.71, -74.01"));
    }

    #[test]
    fn turn_location_is_sent_only_when_location_sharing_is_on() {
        let at = chrono::Utc::now().to_rfc3339();
        // Sharing on: the client adds `client_location` to the send.
        let on = json!({
            "chatId": "c1",
            "message": "weather here?",
            "metadata": { "tools": { "webSearch": true } },
            "client_location": {
                "lat": 40.712_8, "lon": -74.006_1, "accuracy_m": 30.0,
                "time_zone": "America/New_York", "at": at
            }
        });
        let value = crate::client_location::from_body(&on, chrono::Utc::now())
            .map(|loc| crate::client_location::turn_value(&loc))
            .unwrap();
        assert_eq!(value["lat"], json!(40.71));
        assert_eq!(value["lon"], json!(-74.01));
        assert_eq!(value["accuracy_m"], json!(1000));
        assert_eq!(value["time_zone"], json!("America/New_York"));
        assert!(value["at"].as_str().is_some_and(|s| !s.is_empty()));
        // It never rides the stored metadata, and needs no turn hint.
        assert_eq!(stored_turn_metadata(&on).unwrap(), json!({ "tools": { "webSearch": true } }));
        // Sharing off (no `client_location`), or a location the server rejects: no value.
        let off = json!({ "chatId": "c1", "message": "weather here?", "metadata": { "client_location": { "lat": 40.71, "lon": -74.01 } } });
        assert_eq!(crate::client_location::from_body(&off, chrono::Utc::now()), None);
        let stale = json!({ "client_location": {
            "lat": 40.71, "lon": -74.01, "time_zone": "America/New_York", "at": "2020-01-01T00:00:00Z"
        } });
        assert_eq!(crate::client_location::from_body(&stale, chrono::Utc::now()), None);
    }

    #[test]
    fn agent_chat_forwards_person_turn() {
        let body = json!({ "metadata": { "turn": "person", "tools": { "webSearch": true } } });
        assert_eq!(
            gizzi_turn_metadata(&body, false).unwrap(),
            json!({ "tools": { "webSearch": true }, "turn": "person" })
        );
        assert_eq!(gizzi_turn_metadata(&json!({ "metadata": { "turn": "person" } }), false), Some(json!({ "turn": "person" })));
        // Only the exact value passes.
        assert_eq!(gizzi_turn_metadata(&json!({ "metadata": { "turn": "bot" } }), false), None);
        assert_eq!(gizzi_turn_metadata(&json!({ "metadata": { "turn": true } }), false), None);
    }

    #[test]
    fn image_prompt_passes_only_on_a_person_turn_within_limits() {
        let person = |p: serde_json::Value| gizzi_turn_metadata(&json!({ "metadata": { "turn": "person", "image_prompt": p } }), false);
        assert_eq!(person(json!("a blue mug")), Some(json!({ "turn": "person", "image_prompt": "a blue mug" })));
        // Empty, non-string and over-long values are dropped.
        assert_eq!(person(json!("")), Some(json!({ "turn": "person" })));
        assert_eq!(person(json!(5)), Some(json!({ "turn": "person" })));
        assert_eq!(person(json!("a".repeat(16001))), Some(json!({ "turn": "person" })));
        assert!(person(json!("a".repeat(16000))).unwrap().get("image_prompt").is_some());
        // 8001 astral chars = 16002 UTF-16 units.
        assert!(person(json!("\u{1F600}".repeat(8001))).unwrap().get("image_prompt").is_none());
        // No person marker, or a bot turn: never passed.
        assert_eq!(gizzi_turn_metadata(&json!({ "metadata": { "image_prompt": "x" } }), false), None);
        assert_eq!(gizzi_turn_metadata(&json!({ "metadata": { "turn": "person", "image_prompt": "x" } }), true), None);
    }

    #[test]
    fn bot_path_never_sets_person_turn() {
        let body = json!({ "metadata": { "turn": "person", "tools": { "webSearch": true } } });
        assert_eq!(gizzi_turn_metadata(&body, true).unwrap(), json!({ "tools": { "webSearch": true } }));
        assert_eq!(gizzi_turn_metadata(&json!({ "metadata": { "turn": "person" } }), true), None);
    }

    #[test]
    fn stored_turn_metadata_keeps_only_the_prompt_hints() {
        let body = json!({ "metadata": {
            "form_factor": "phone", "reply_mode": "voice", "answer_cards": "widgets",
            "time_zone": "America/Chicago", "screen_context": "available", "x": 1
        } });
        let kept = stored_turn_metadata(&body).unwrap();
        assert_eq!(
            kept,
            json!({
                "form_factor": "phone", "reply_mode": "voice", "answer_cards": "widgets",
                "time_zone": "America/Chicago", "screen_context": "available"
            })
        );
        assert_eq!(kept.as_object().unwrap().len(), 5);
        assert_eq!(super::VALUED_TURN_HINTS.len() + 1, 7, "six valued hints plus time_zone");
        let body = json!({ "metadata": { "form_factor": "tablet", "reply_mode": "loud", "answer_cards": "all", "screen_context": "yes" } });
        assert_eq!(stored_turn_metadata(&body), None);
        let body = json!({ "metadata": { "answer_cards": true } });
        assert_eq!(stored_turn_metadata(&body), None);
    }

    #[test]
    fn stored_turn_metadata_passes_only_a_valid_time_zone() {
        let zone = |value: serde_json::Value| stored_turn_metadata(&json!({ "metadata": { "time_zone": value } }));
        assert_eq!(zone(json!("Asia/Kolkata")), Some(json!({ "time_zone": "Asia/Kolkata" })));
        assert_eq!(zone(json!(" UTC ")), Some(json!({ "time_zone": "UTC" })));
        for bad in [json!("Mars/Olympus"), json!("+05:00"), json!(""), json!(7), json!("A".repeat(65))] {
            assert_eq!(zone(bad), None);
        }
    }

    #[test]
    fn stored_turn_metadata_passes_the_computer_option_through() {
        // Pet offers: a Desktop offer sends `metadata.tools.computer: true`;
        // gizzi turns the computer toolset on for that turn only if the key
        // arrives untouched next to the composer's other options.
        let body = json!({
            "chatId": "c1",
            "message": "Fix the build error",
            "metadata": { "tools": { "computer": true, "webSearch": false }, "client_location": { "lat": 1.0 } }
        });
        assert_eq!(
            stored_turn_metadata(&body),
            Some(json!({ "tools": { "computer": true, "webSearch": false } }))
        );
        // No tools object: nothing is stored, so the turn has no computer tools.
        assert_eq!(stored_turn_metadata(&json!({ "metadata": { "computer": true } })), None);
    }

    /// D16: a send to a `subs-*` model mints `chat.send` only for a person's
    /// session. The runtime-device token Desktop's UI and gizzi share, and
    /// every other machine credential, get nothing, so an agent calling the
    /// chat bridge can't start a subscription task.
    #[tokio::test]
    async fn chat_send_action_is_minted_only_for_people_on_subs_models() {
        let temp = tempfile::tempdir().unwrap();
        let state = crate::test_helpers::app_state(temp.path()).await;
        let headers = |pairs: &[(&'static str, String)]| {
            let mut h = HeaderMap::new();
            for (k, v) in pairs {
                h.insert(*k, axum::http::HeaderValue::from_str(v).unwrap());
            }
            h
        };
        let proof = crate::auth::test_clerk_token(&state.jwks, &state.auth_config.clerk_issuer, "u1", 60).await;
        let person = headers(&[
            ("authorization", "Bearer allternit_runtime_abc".into()),
            (crate::subscription_routes::HUMAN_PROOF_HEADER, proof.clone()),
        ]);
        let agent = headers(&[("authorization", "Bearer allternit_runtime_abc".into())]);
        let service = headers(&[("x-allternit-internal-token", "svc".into())]);

        assert!(chat_send_human_action(&state, &person, "anthropic", "u1").await.is_none());
        assert!(chat_send_human_action(&state, &agent, "subs-chatgpt", "u1").await.is_none());
        assert!(chat_send_human_action(&state, &service, "subs-chatgpt", "u1").await.is_none());
        assert!(chat_send_human_action(&state, &person, "subs-chatgpt", "someone-else").await.is_none());
        let action = chat_send_human_action(&state, &person, "subs-chatgpt", "u1").await;
        assert!(action.as_deref().is_some_and(|a| a.starts_with("ha_")), "{action:?}");
        let count: i64 = state
            .db
            .connect()
            .unwrap()
            .query_row("SELECT COUNT(*) FROM subs_human_actions", [], |r| r.get(0))
            .unwrap();
        assert_eq!(count, 1);
    }

    #[test]
    fn usage_reports_only_what_the_provider_gave() {
        let full = json!({"tokens": {"input": 1200, "output": 80, "reasoning": 40, "cache": {"read": 900, "write": 0}}, "cost": 0.0042});
        let u = usage_from_message_info(&full).unwrap();
        assert_eq!(u["inputTokens"], 1200);
        assert_eq!(u["cacheReadTokens"], 900);
        assert_eq!(u["reasoningTokens"], 40);
        assert_eq!(u["cost"], 0.0042);
        assert!(u.get("cacheWriteTokens").is_none());
        let bare = json!({"tokens": {"input": 0, "output": 0}, "cost": 0});
        let u = usage_from_message_info(&bare).unwrap();
        assert!(u.get("cost").is_none());
        assert!(usage_from_message_info(&json!({})).is_none());
    }

    #[test]
    fn tool_frames_one_start_one_end_per_call() {
        let mut sent = HashMap::new();
        let mut progress = HashMap::new();
        let running = json!({"type": "tool", "tool": "web_search", "callID": "c1",
            "state": {"status": "running", "input": {"query": "x"}}});
        let done = json!({"type": "tool", "tool": "web_search", "callID": "c1",
            "state": {"status": "completed", "input": {"query": "x"}, "output": "3 results"}});

        let start = tool_frames_for_part(&running, "m1", &mut sent, &mut progress);
        assert_eq!(start.len(), 1);
        assert_eq!(start[0]["type"], "content_block_start");
        assert_eq!(start[0]["content_block"]["type"], "tool_use");
        assert_eq!(start[0]["content_block"]["id"], "c1");
        assert!(tool_frames_for_part(&running, "m1", &mut sent, &mut progress).is_empty());

        let end = tool_frames_for_part(&done, "m1", &mut sent, &mut progress);
        assert_eq!(end.len(), 1);
        assert_eq!(end[0]["type"], "tool_result");
        assert_eq!(end[0]["result"], "3 results");
        assert!(tool_frames_for_part(&done, "m1", &mut sent, &mut progress).is_empty());
    }

    #[test]
    fn send_user_message_frames_carry_the_card_metadata() {
        let mut sent = HashMap::new();
        let mut progress = HashMap::new();
        let meta = json!({"text": "Report ready", "files": [{"name": "r.md", "size": 5, "display": "render"}], "push": "sent"});
        let done = json!({"type": "tool", "tool": "send_user_message", "callID": "c2",
            "state": {"status": "completed", "input": {}, "output": "Delivered", "metadata": meta}});
        let frames = tool_frames_for_part(&done, "m1", &mut sent, &mut progress);
        let end = frames.iter().find(|f| f["type"] == "tool_result").unwrap();
        assert_eq!(end["metadata"]["text"], "Report ready");
        assert_eq!(end["metadata"]["files"][0]["name"], "r.md");

        // The automation card (Cancel needs the routine id) shows live too.
        let mut sent = HashMap::new();
        let meta = json!({"action": "create", "status": "ok", "automation": {"id": "routine-1", "title": "Call the bank"}});
        let made = json!({"type": "tool", "tool": "automation", "callID": "c4",
            "state": {"status": "completed", "input": {}, "output": "Scheduled", "metadata": meta}});
        let frames = tool_frames_for_part(&made, "m1", &mut sent, &mut progress);
        let end = frames.iter().find(|f| f["type"] == "tool_result").unwrap();
        assert_eq!(end["metadata"]["automation"]["id"], "routine-1");

        // Other tools keep their frames unchanged (no metadata leak).
        let mut sent = HashMap::new();
        let other = json!({"type": "tool", "tool": "bash", "callID": "c3",
            "state": {"status": "completed", "input": {}, "output": "ok", "metadata": {"secret": 1}}});
        let frames = tool_frames_for_part(&other, "m1", &mut sent, &mut progress);
        assert!(frames.iter().find(|f| f["type"] == "tool_result").unwrap().get("metadata").is_none());
    }

    #[test]
    fn source_frames_from_text_citations_and_tool_results_dedupe_by_url() {
        let mut sent = std::collections::HashSet::new();
        let text = json!({"type": "text", "metadata": {"sources": [
            {"id": "s1", "url": "https://www.example.com/a", "title": "A", "host": "example.com", "origin": "openai-url-citation"},
            {"url": "ftp://nope"}
        ]}});
        let frames = source_frames_for_part(&text, "m1", &mut sent);
        assert_eq!(frames.len(), 1);
        assert_eq!(frames[0]["type"], "source");
        assert_eq!(frames[0]["sourceId"], "s1");
        assert_eq!(frames[0]["host"], "example.com");
        assert_eq!(frames[0]["origin"], "openai-url-citation");

        let running = json!({"type": "tool", "callID": "c1", "state": {"status": "running",
            "metadata": {"sources": [{"url": "https://b.dev"}]}}});
        assert!(source_frames_for_part(&running, "m1", &mut sent).is_empty());
        let done = json!({"type": "tool", "callID": "c1", "state": {"status": "completed",
            "metadata": {"sources": [{"url": "https://b.dev"}, {"url": "https://www.example.com/a"}]}}});
        let frames = source_frames_for_part(&done, "m1", &mut sent);
        assert_eq!(frames.len(), 1);
        assert_eq!(frames[0]["toolCallId"], "c1");
        assert_eq!(frames[0]["title"], "https://b.dev");
    }

    #[test]
    fn plan_frame_normalizes_todo_statuses() {
        let todos = vec![
            json!({"content": "Read", "status": "completed"}),
            json!({"content": "Write", "status": "in_progress"}),
            json!({"content": "Drop", "status": "cancelled"}),
            json!({"content": "", "status": "pending"}),
        ];
        let frame = plan_frame_for_todos(&todos, "m1");
        assert_eq!(frame["type"], "plan");
        assert_eq!(frame["items"].as_array().unwrap().len(), 3);
        assert_eq!(frame["items"][1]["status"], "in_progress");
        assert_eq!(frame["steps"][0]["status"], "complete");
        assert_eq!(frame["steps"][2]["status"], "error");
    }

    #[test]
    fn tool_progress_frame_once_per_distinct_progress_detail() {
        let mut sent = HashMap::new();
        let mut progress = HashMap::new();
        let part = |detail: serde_json::Value, status: &str| json!({"type": "tool", "tool": "media_generate", "callID": "g1",
            "state": {"status": status, "input": {}, "output": "done",
                "metadata": {"progress": "Rendering", "progress_detail": detail}}});
        let a = part(json!({"pct": 10}), "running");
        let first = tool_frames_for_part(&a, "m1", &mut sent, &mut progress);
        let types: Vec<_> = first.iter().map(|f| f["type"].as_str().unwrap()).collect();
        assert_eq!(types, ["content_block_start", "tool_progress"]);
        assert_eq!(first[1]["toolCallId"], "g1");
        assert_eq!(first[1]["metadata"]["progress"], "Rendering");
        assert_eq!(first[1]["metadata"]["progress_detail"]["pct"], 10);
        assert!(tool_frames_for_part(&a, "m1", &mut sent, &mut progress).is_empty());
        let b = part(json!({"pct": 20}), "running");
        let next = tool_frames_for_part(&b, "m1", &mut sent, &mut progress);
        assert_eq!(next.len(), 1);
        assert_eq!(next[0]["type"], "tool_progress");
        let done = part(json!({"pct": 100}), "completed");
        let end = tool_frames_for_part(&done, "m1", &mut sent, &mut progress);
        assert_eq!(end.len(), 1);
        assert_eq!(end[0]["type"], "tool_result");
    }

    #[test]
    fn tool_frames_settled_first_sight_gets_start_and_error() {
        let mut sent = HashMap::new();
        let mut progress = HashMap::new();
        let failed = json!({"type": "tool", "tool": "bash", "callID": "c2",
            "state": {"status": "error", "input": {}, "error": "exit 1"}});
        let frames = tool_frames_for_part(&failed, "m1", &mut sent, &mut progress);
        let types: Vec<_> = frames.iter().map(|f| f["type"].as_str().unwrap()).collect();
        assert_eq!(types, ["content_block_start", "tool_error"]);
        assert_eq!(frames[1]["error"], "exit 1");
    }

    #[test]
    fn compose_empty_is_just_the_answer_shapes() {
        assert_eq!(
            compose_system_instructions(None, None, None, None, "balanced", "", None, None),
            Some(answer_shapes_block("balanced"))
        );
    }

    #[test]
    fn compose_skips_blank_layers() {
        assert_eq!(
            compose_system_instructions(
                Some("  "),
                Some(""),
                Some(""),
                Some("\n"),
                "balanced",
                "   ",
                None,
                Some("\t")
            ),
            Some(answer_shapes_block("balanced"))
        );
    }

    #[test]
    fn compose_each_layer_alone() {
        let shapes = answer_shapes_block("balanced");
        let with = |layer: &str| format!("{layer}\n\n{shapes}");
        assert_eq!(
            compose_system_instructions(Some("soul"), None, None, None, "balanced", "", None, None),
            Some(with("soul"))
        );
        assert_eq!(
            compose_system_instructions(None, Some("style md"), None, None, "balanced", "", None, None),
            Some(with("style md"))
        );
        assert_eq!(
            compose_system_instructions(None, None, Some("--- AGENTS.md ---\nrules"), None, "balanced", "", None, None),
            Some(with("--- AGENTS.md ---\nrules"))
        );
        assert_eq!(
            compose_system_instructions(None, None, None, Some("agent prompt"), "balanced", "", None, None),
            Some(with("agent prompt"))
        );
        assert_eq!(
            compose_system_instructions(None, None, None, None, "balanced", "do x", None, None),
            Some(format!("{shapes}\n\nCustom instructions from the user:\ndo x"))
        );
        assert_eq!(
            compose_system_instructions(None, None, None, None, "balanced", "", None, Some("client")),
            Some(format!("{shapes}\n\nclient"))
        );
    }

    #[test]
    fn compose_full_ordering() {
        let out = compose_system_instructions(
            Some("SOUL"),
            Some("STYLE"),
            Some("INSTRUCTIONS"),
            Some("AGENT"),
            "detailed",
            "CUSTOM",
            None,
            Some("CLIENT"),)
        .unwrap();
        let expected = [
            "SOUL",
            "STYLE",
            "INSTRUCTIONS",
            "AGENT",
            &answer_shapes_block("detailed"),
            "Custom instructions from the user:\nCUSTOM",
            "CLIENT",
        ]
        .join("\n\n");
        assert_eq!(out, expected);
    }

    #[test]
    fn compose_sends_the_shapes_with_each_response_style() {
        for style in ["concise", "balanced", "detailed", "learning", "custom"] {
            let out = compose_system_instructions(None, None, None, None, style, "", None, None).unwrap();
            assert!(out.contains("## Answer shape\n"), "{style}");
            assert!(out.contains("Open with the bottom line"), "{style}");
            assert!(out.contains("- Comparison ("), "{style}");
            assert!(out.contains(crate::answer_shapes::length_rule(style)), "{style}");
        }
    }

    #[test]
    fn compose_keeps_one_copy_when_the_client_sends_the_shapes() {
        // allternit-ai sends the block itself: the bridge must not repeat it.
        let client = format!("Mode contract\n\n{}", answer_shapes_block("concise"));
        let out = compose_system_instructions(Some("SOUL"), None, None, None, "concise", "", None, Some(&client)).unwrap();
        assert_eq!(out.matches("## Answer shape\n").count(), 1);
        assert_eq!(out, format!("SOUL\n\n{client}"));
    }

    #[test]
    fn turn_layers_carry_the_template_line_before_the_location() {
        let line = crate::answer_shapes::turn_template_line("React vs Vue?", None).unwrap();
        assert!(line.starts_with("Use answer template: Comparison ("));
        assert_eq!(turn_layers(Some(&line), Some("Where the user is: x")), Some(format!("{line}\n\nWhere the user is: x")));
        assert_eq!(turn_layers(Some(&line), None), Some(line.clone()));
        assert_eq!(turn_layers(None, Some("loc")).as_deref(), Some("loc"));
        assert_eq!(turn_layers(None, None), None);
        // The template line never goes into the stored `system` block.
        let system = compose_system_instructions(None, None, None, None, "balanced", "", None, None).unwrap();
        assert!(!system.contains("Use answer template:"));
    }

    #[test]
    fn compose_includes_writing_style_layer_after_profile() {
        use crate::agent_preferences_routes::{writing_style_block, WritingStyle};
        let on = WritingStyle { enabled: true, profile: "- Sentences: short.".into(), learned_at: None };
        let layer = writing_style_block(&on).unwrap();
        assert_eq!(
            layer,
            "Writing as the user: when you write something the user will send as themselves (emails, messages, posts, replies, drafts), write it the way they write. Their style:\n- Sentences: short.\nDon't use this style for your own replies to them."
        );
        let users = user_layers(Some("About the user:\nCall them: Eoj"), Some(&layer));
        let out = compose_system_instructions(
            None, None, None, None, "balanced", "", users.as_deref(), Some("client"),
        )
        .unwrap();
        let profile_at = out.find("About the user:").unwrap();
        let writing_at = out.find("Writing as the user:").unwrap();
        let client_at = out.find("client").unwrap();
        assert!(profile_at < writing_at && writing_at < client_at);
    }

    #[test]
    fn compose_omits_writing_style_layer_when_off_or_empty() {
        use crate::agent_preferences_routes::{writing_style_block, WritingStyle};
        let off = WritingStyle { enabled: false, profile: "- Sentences: short.".into(), learned_at: None };
        assert_eq!(writing_style_block(&off), None);
        assert_eq!(writing_style_block(&WritingStyle::default()), None);
        assert_eq!(user_layers(None, None), None);
        assert_eq!(user_layers(Some("About the user:\nName: A"), None).as_deref(), Some("About the user:\nName: A"));
    }

    #[test]
    fn instruction_files_compose_in_pack_order_with_headers() {
        let dir = std::env::temp_dir().join(format!("allternit-test-{}", Uuid::new_v4()));
        std::fs::create_dir_all(dir.join(".claude")).unwrap();
        // GIZZI.md deliberately absent — missing files are skipped.
        std::fs::write(dir.join("AGENTS.md"), "agents rules").unwrap();
        std::fs::write(dir.join(".claude/CLAUDE.md"), "claude rules\n").unwrap();
        std::fs::write(dir.join("SYSTEM_LAW.md"), "  \n").unwrap(); // blank → skipped
        let out = read_instruction_files(&dir).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(
            out,
            "--- AGENTS.md ---\nagents rules\n\n--- .claude/CLAUDE.md ---\nclaude rules"
        );
    }

    #[test]
    fn instruction_files_none_when_no_file_has_content() {
        let dir = std::env::temp_dir().join(format!("allternit-test-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(read_instruction_files(&dir), None);
        std::fs::write(dir.join("GIZZI.md"), "\n").unwrap();
        assert_eq!(read_instruction_files(&dir), None);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn recommend_quality_prefers_flagship_for_reasoning() {
        let flagship = json!({"id": "anthropic/claude-3-opus-20240229", "name": "Claude 3 Opus", "provider": "anthropic", "description": "For your toughest challenges", "tier": "flagship", "supports_effort": true });
        let fast = json!({"id": "anthropic/claude-3-haiku-20240307", "name": "Claude 3 Haiku", "provider": "anthropic", "description": "Fastest for quick answers", "tier": "fast", "supports_effort": true });

        let (flagship_score, _) = score_model_for_task(&flagship, "reasoning", "quality");
        let (fast_score, _) = score_model_for_task(&fast, "reasoning", "quality");
        assert!(flagship_score > fast_score, "flagship should outrank fast for quality/reasoning");
    }

    #[test]
    fn recommend_latency_prefers_fast_for_code() {
        let flagship = json!({"id": "openai/gpt-4o", "name": "GPT-4o", "provider": "openai", "description": "Multimodal flagship", "tier": "flagship", "supports_effort": true });
        let fast = json!({"id": "openai/gpt-4o-mini", "name": "GPT-4o Mini", "provider": "openai", "description": "Fast and affordable", "tier": "standard", "supports_effort": false });

        let (standard_score, _) = score_model_for_task(&flagship, "code", "latency");
        let (fast_score, _) = score_model_for_task(&fast, "code", "latency");
        assert!(fast_score > standard_score, "fast tier should outrank standard for latency/code");
    }

    #[test]
    fn recommend_code_boosts_coding_models() {
        let code_model = json!({"id": "codex-cli/gpt-5.6-sol", "name": "GPT-5.6 Sol", "provider": "codex-cli", "description": "Latest Codex reasoning", "tier": "flagship", "supports_effort": false });
        let chat_model = json!({"id": "anthropic/claude-3-haiku-20240307", "name": "Claude 3 Haiku", "provider": "anthropic", "description": "Fastest for quick answers", "tier": "fast", "supports_effort": true });

        let (code_score, _) = score_model_for_task(&code_model, "code", "quality");
        let (chat_score, _) = score_model_for_task(&chat_model, "code", "quality");
        assert!(code_score > chat_score, "codex should outrank a chat-fast model for code");
    }

    #[test]
    fn cowork_prefs_apply_to_chat_and_legacy_cowork_sessions() {
        assert!(applies_cowork_prefs(Some("chat"), None));
        assert!(applies_cowork_prefs(Some("cowork"), None));
        assert!(applies_cowork_prefs(None, None));
        assert!(applies_cowork_prefs(Some("chat"), Some(true)));
        assert!(!applies_cowork_prefs(Some("chat"), Some(false)));
        assert!(!applies_cowork_prefs(Some("code"), None));
        assert!(!applies_cowork_prefs(Some("design"), None));
    }

    #[test]
    fn permission_mode_defaults_when_absent_or_invalid() {
        assert_eq!(parse_permission_mode(&json!({})), "default");
        assert_eq!(parse_permission_mode(&json!({ "permissionMode": "yolo" })), "default");
        assert_eq!(parse_permission_mode(&json!({ "permissionMode": "bypassPermissions" })), "default");
        assert_eq!(parse_permission_mode(&json!({ "permissionMode": 42 })), "default");
        assert_eq!(parse_permission_mode(&json!({ "codePermissionMode": null })), "default");
    }

    #[test]
    fn permission_mode_accepts_valid_values_and_alias() {
        assert_eq!(parse_permission_mode(&json!({ "permissionMode": "default" })), "default");
        assert_eq!(parse_permission_mode(&json!({ "permissionMode": "acceptEdits" })), "acceptEdits");
        assert_eq!(parse_permission_mode(&json!({ "permissionMode": "plan" })), "plan");
        assert_eq!(parse_permission_mode(&json!({ "permissionMode": "auto" })), "auto");
        // Modes are case-sensitive: gizzi's enum is, so "Auto" is not auto.
        assert_eq!(parse_permission_mode(&json!({ "permissionMode": "Auto" })), "default");
        assert_eq!(
            parse_permission_mode(&json!({ "codePermissionMode": "acceptEdits" })),
            "acceptEdits"
        );
        // The primary key wins over the alias when both are present.
        assert_eq!(
            parse_permission_mode(
                &json!({ "permissionMode": "plan", "codePermissionMode": "acceptEdits" })
            ),
            "plan"
        );
        // An invalid primary value does NOT fall through to a valid alias.
        assert_eq!(
            parse_permission_mode(
                &json!({ "permissionMode": "yolo", "codePermissionMode": "plan" })
            ),
            "default"
        );
    }

    #[test]
    fn gizzi_permission_content_carries_gate_and_relay_keys() {
        let props = json!({
            "id": "perm_123",
            "sessionID": "ses_9",
            "permission": "bash",
            "patterns": ["rm -rf tmp"],
            "metadata": { "toolName": "Bash" },
            "always": ["bash *"],
            "tool": { "messageID": "msg_1", "callID": "call_1" },
        });
        let content = gizzi_permission_approval_content(&props);
        assert_eq!(content["actionId"], "perm_123");
        assert_eq!(content["requestId"], "perm_123");
        assert_eq!(content["sessionId"], "ses_9");
        assert_eq!(content["riskLevel"], "medium");
        assert_eq!(content["summary"], "bash requested by Bash");
        assert_eq!(content["details"]["actionType"], "bash");
        assert_eq!(content["details"]["target"], "rm -rf tmp");
        assert!(content["details"]["consequence"].as_str().unwrap().contains("parked"));
        assert_eq!(content["toolName"], "Bash");
        assert_eq!(content["patterns"], json!(["rm -rf tmp"]));
        assert_eq!(content["always"], json!(["bash *"]));
        assert_eq!(content["messageId"], "msg_1");
    }

    #[test]
    fn gizzi_permission_content_for_a_subscription_task_is_plain_and_high_risk() {
        let content = gizzi_permission_approval_content(&json!({
            "id": "per_sub",
            "sessionID": "ses_1",
            "permission": "subscription",
            "patterns": ["chatgpt:presentation.create"],
            "metadata": {
                "toolName": "presentation.create",
                "summary": "Create a presentation with your ChatGPT subscription: \"Q3\"",
                "subscription": { "kind": "send", "provider": "chatgpt", "providerName": "ChatGPT" }
            }
        }));
        assert_eq!(content["summary"], "Create a presentation with your ChatGPT subscription: \"Q3\"");
        assert_eq!(content["riskLevel"], "high");
        assert_eq!(content["details"]["actionType"], "subscription");
        assert!(content["details"]["consequence"].as_str().unwrap().contains("ChatGPT subscription. It is only sent if you confirm"));
        assert_eq!(content["requestId"], "per_sub");
    }

    #[test]
    fn gizzi_permission_content_tolerates_missing_fields() {
        let content = gizzi_permission_approval_content(&json!({}));
        assert_eq!(content["actionId"], "");
        assert_eq!(content["sessionId"], "");
        assert_eq!(content["toolName"], "tool_use");
        assert_eq!(content["summary"], "tool_use requested by tool_use");
        assert_eq!(content["patterns"], json!([]));
        assert_eq!(content["always"], json!([]));
        assert_eq!(content["messageId"], "");
    }

    #[test]
    fn subscription_asks_become_d16_cards_without_always() {
        let send = gizzi_permission_approval_content(&json!({
            "id": "perm_s1",
            "sessionID": "ses_9",
            "permission": "subscription",
            "patterns": ["chatgpt"],
            // Even if a runtime offered "always", the card never does.
            "always": ["chatgpt"],
            "metadata": { "subscription": { "kind": "send", "provider": "chatgpt", "providerName": "ChatGPT", "prompt": "Draft a plan" } },
        }));
        assert_eq!(send["details"]["actionType"], "subscription");
        assert_eq!(send["riskLevel"], "high");
        assert_eq!(send["summary"], "Send to your ChatGPT subscription");
        assert_eq!(send["always"], json!([]));
        assert_eq!(send["subscription"]["prompt"], "Draft a plan");
        assert!(send["details"]["consequence"].as_str().unwrap().contains("only sent if you confirm"));

        let question = gizzi_permission_approval_content(&json!({
            "id": "perm_q1",
            "sessionID": "ses_9",
            "permission": "subscription",
            "patterns": ["chatgpt"],
            "metadata": { "subscription": { "kind": "question", "provider": "chatgpt", "providerName": "ChatGPT", "question": "Continue generating?" } },
        }));
        assert_eq!(question["summary"], "ChatGPT asks: Continue generating?");
        assert!(question["details"]["consequence"].as_str().unwrap().contains("Nothing is answered for you"));
        assert_eq!(question["requestId"], "perm_q1");
    }

    #[test]
    fn model_catalog_lists_only_connected_gizzi_providers() {
        let body = json!({
            "all": [
                { "id": "claude-cli", "name": "Claude Code", "source": "cli",
                  "models": { "claude-opus-5-5": { "name": "Claude Opus 5.5" } } },
                { "id": "allternit", "name": "Allternit Cloud", "source": "api",
                  "models": { "some-new-model": { "name": "Some New Model" } } },
                { "id": "sidecar", "name": "Sidecar", "source": "local",
                  "models": { "claude-opus-5-5": { "name": "Local Opus" }, "qwen-coder": {} } },
                { "id": "openai", "name": "OpenAI", "source": "env",
                  "models": { "gpt-5": { "name": "GPT-5" } } }
            ],
            "connected": ["claude-cli", "allternit", "sidecar"],
            "default": {}
        });
        let catalog = super::live_model_catalog(&body).expect("valid body");
        let ids: Vec<&str> = catalog.iter().filter_map(|m| m["id"].as_str()).collect();
        assert_eq!(ids.len(), 4);
        assert!(ids.contains(&"claude-cli/claude-opus-5-5"));
        assert!(ids.contains(&"allternit/some-new-model"));
        assert!(ids.contains(&"sidecar/qwen-coder"));
        assert!(!ids.iter().any(|id| id.starts_with("openai/")), "not connected, not listed");

        let find = |id: &str| catalog.iter().find(|m| m["id"] == id).unwrap().clone();
        let opus = find("claude-cli/claude-opus-5-5");
        assert_eq!(opus["name"], "Claude Opus 5.5 (Claude Code)");
        assert_eq!(opus["provider"], "claude-cli");
        assert_eq!(opus["tier"], "flagship", "known model keeps its metadata tier");
        assert_eq!(opus["description"], "For your toughest challenges");
        assert_eq!(opus["supports_effort"], json!(!opus["thinking"].is_null()));

        let unknown = find("allternit/some-new-model");
        assert_eq!(unknown["tier"], "standard", "unknown remote model defaults to standard");
        assert!(unknown["description"].is_null());

        assert_eq!(find("sidecar/claude-opus-5-5")["tier"], "local", "local providers are always local");
        let qwen = find("sidecar/qwen-coder");
        assert_eq!(qwen["name"], "qwen-coder (Sidecar)", "model id stands in for a missing name");
        assert_eq!(qwen["tier"], "local");
    }

    #[test]
    fn model_catalog_orders_by_rank_and_fills_default_from_catalog() {
        // Older gizzi: no `default`/`rank` on models, so CLI rows take them from
        // the embedded catalog; the JSON object's alphabetical order is not kept.
        let old = json!({
            "all": [
                { "id": "claude-cli", "name": "Claude Code", "models": {
                    "claude-haiku-5-5": {}, "claude-opus-5-5": {}, "claude-sonnet-5-5": {}, "zz-unlisted": {} } },
                { "id": "allternit", "name": "Allternit Cloud", "models": { "b": {}, "a": {} } }
            ],
            "connected": ["claude-cli", "allternit"]
        });
        let rows = super::live_model_catalog(&old).expect("valid body");
        let ids: Vec<&str> = rows.iter().filter_map(|m| m["id"].as_str()).collect();
        assert_eq!(
            ids,
            [
                "claude-cli/claude-opus-5-5",
                "claude-cli/claude-sonnet-5-5",
                "claude-cli/claude-haiku-5-5",
                "claude-cli/zz-unlisted",
                "allternit/a",
                "allternit/b",
            ],
            "providers keep gizzi order; rank first, rankless after"
        );
        let defaults: Vec<&str> = rows.iter().filter(|m| m["default"] == true).filter_map(|m| m["id"].as_str()).collect();
        assert_eq!(defaults, ["claude-cli/claude-sonnet-5-5"]);
        assert!(rows.iter().find(|m| m["id"] == "allternit/a").unwrap()["rank"].is_null());

        // Newer gizzi sends them: its values win over the catalog.
        let new = json!({
            "all": [{ "id": "allternit", "name": "Allternit Cloud", "models": {
                "a": { "rank": 1 }, "b": { "rank": 0, "default": true }, "c": {},
                "0-old": { "rank": 0, "hidden": true, "default": true } } }],
            "connected": ["allternit"]
        });
        let rows = super::live_model_catalog(&new).expect("valid body");
        let ids: Vec<&str> = rows.iter().filter_map(|m| m["id"].as_str()).collect();
        assert_eq!(ids, ["allternit/b", "allternit/a", "allternit/c", "allternit/0-old"]);
        assert_eq!(rows[0]["default"], true);
        assert_eq!(rows[0]["rank"], 0);
        assert_eq!(rows[1]["default"], false);
        assert!(rows[0].get("hidden").is_none(), "visible rows carry no hidden key");
        assert_eq!(rows[3]["hidden"], true, "hidden rows stay listed, flagged");
        assert_eq!(rows[3]["default"], false, "a hidden model is never a default");
    }

    #[test]
    fn model_catalog_rejects_bad_gizzi_bodies() {
        assert!(super::live_model_catalog(&json!({})).is_none());
        assert!(super::live_model_catalog(&json!({ "all": [] })).is_none());
        assert!(super::live_model_catalog(&json!({ "connected": [] })).is_none());
        assert!(super::live_model_catalog(&json!("nope")).is_none());
        assert_eq!(super::live_model_catalog(&json!({ "all": [], "connected": [] })), Some(vec![]));
    }

    #[test]
    fn local_provider_rule() {
        for id in ["sidecar", "ollama", "lmstudio", "omlx", "local-mlx", "localai"] {
            assert!(super::is_local_provider(id), "{id}");
        }
        for id in ["allternit", "claude-cli", "openai", "codex-cli"] {
            assert!(!super::is_local_provider(id), "{id}");
        }
    }
}
