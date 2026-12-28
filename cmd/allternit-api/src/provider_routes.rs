//! Provider API routes — LLM provider discovery and management.

use axum::extract::Extension;
use axum::{
    extract::{Path, Query, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, patch, post},
    Json, Router,
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::{collections::HashSet, sync::Arc};
use tracing::warn;

use crate::agent_session_routes::{not_personal_runtime, personal_runtime};
use crate::auth::get_user;
use crate::auth::AuthUser;
use crate::cli_accounts::{self, SignIn, Support};
use crate::config::gizzi_user_config_path;
use crate::AppState;

fn unauthorized() -> axum::response::Response {
    (
        StatusCode::UNAUTHORIZED,
        Json(json!({"error": "Unauthorized"})),
    )
        .into_response()
}

fn db_error(e: impl std::fmt::Display) -> axum::response::Response {
    (
        StatusCode::INTERNAL_SERVER_ERROR,
        Json(json!({"error": "Database error", "details": e.to_string()})),
    )
        .into_response()
}

pub fn provider_router() -> Router<Arc<AppState>> {
    Router::new()
        .route("/providers", get(list_providers))
        // Static segment: the router prefers it over `:id` below.
        .route("/providers/accounts", get(list_all_accounts))
        .route("/providers/:id", get(get_provider))
        .route("/providers/:id/auth/status", get(get_provider_auth_status))
        .route("/providers/:id/quota", get(get_provider_quota))
        .route("/providers/:id/models", get(discover_provider_models))
        .route("/providers/:id/connect", post(connect_provider))
        .route(
            "/providers/:id/connect/status",
            get(connect_provider_status),
        )
        .route(
            "/providers/:id/connect/confirm",
            post(confirm_provider_connect),
        )
        .route("/providers/:id/connect/code", post(submit_provider_connect_code))
        .route(
            "/providers/:id/accounts",
            get(list_cli_accounts).post(add_cli_account),
        )
        .route(
            "/providers/:id/accounts/:acc",
            patch(update_cli_account).delete(delete_cli_account),
        )
        .route(
            "/providers/:id/accounts/:acc/status",
            get(cli_account_status),
        )
        .route("/providers/:id/accounts/:acc/connect", post(reconnect_cli_account))
        .route(
            "/providers/:id/accounts/:acc/connect/code",
            post(submit_cli_account_code),
        )
        .route("/providers/auth/status", get(list_provider_auth_status))
        .route("/providers/video/generate", post(generate_video))
        .merge(crate::cli_tools::router())
        .route("/media/catalog", get(crate::media::handlers::get_media_catalog))
        .route(
            "/media/video/jobs",
            post(crate::media::handlers::submit_video_job),
        )
        .route(
            "/media/video/jobs/:job_id",
            get(crate::media::handlers::get_video_job),
        )
        .route(
            "/media/video/jobs/:job_id/download",
            get(crate::media::handlers::download_video_job),
        )
        .route(
            "/media/image/generate",
            post(crate::media::handlers::generate_image).layer(
                axum::extract::DefaultBodyLimit::max(
                    crate::media::handlers::MAX_IMAGE_GENERATE_BODY_BYTES,
                ),
            ),
        )
        .route(
            "/media/artifacts",
            post(crate::media::handlers::upload_media_artifact).layer(
                axum::extract::DefaultBodyLimit::max(crate::media::handlers::MAX_UPLOAD_BYTES),
            ),
        )
        .route(
            "/media/artifacts/:artifact_id",
            get(crate::media::handlers::get_media_artifact),
        )
        .route("/media/providers", get(list_media_providers))
        .route("/media/:mode/providers", get(list_media_providers_for_mode))
        .route("/media/:mode/generate", post(generate_media))
        .route("/provider/ollama/status", get(ollama_live_status))
        .route("/provider/ollama/models", get(list_ollama_models))
        .route("/provider/huggingface/search", get(search_huggingface))
}

async fn generate_video(headers: HeaderMap, Json(payload): Json<serde_json::Value>) -> Response {
    let _user = match get_user(&headers) {
        Some(user) => user,
        None => return unauthorized(),
    };
    match crate::gizzi_provider_auth::generate_video(payload).await {
        Ok((status, payload)) => (
            StatusCode::from_u16(status).unwrap_or(StatusCode::BAD_GATEWAY),
            Json(payload),
        )
            .into_response(),
        Err(error) => (
            StatusCode::BAD_GATEWAY,
            Json(json!({ "error": "gizzi_provider_error", "message": error })),
        )
            .into_response(),
    }
}

async fn list_media_providers(headers: HeaderMap) -> Response {
    let _user = match get_user(&headers) {
        Some(user) => user,
        None => return unauthorized(),
    };
    match crate::gizzi_provider_auth::list_media_providers().await {
        Ok(payload) => Json(payload).into_response(),
        Err(error) => (
            StatusCode::BAD_GATEWAY,
            Json(json!({ "error": "gizzi_provider_error", "message": error })),
        )
            .into_response(),
    }
}

async fn list_media_providers_for_mode(
    headers: HeaderMap,
    Path(mode): Path<String>,
) -> Response {
    let _user = match get_user(&headers) {
        Some(user) => user,
        None => return unauthorized(),
    };
    match crate::gizzi_provider_auth::list_media_providers_for_mode(mode).await {
        Ok(payload) => Json(payload).into_response(),
        Err(error) => (
            StatusCode::BAD_GATEWAY,
            Json(json!({ "error": "gizzi_provider_error", "message": error })),
        )
            .into_response(),
    }
}

async fn generate_media(
    headers: HeaderMap,
    Path(mode): Path<String>,
    Json(payload): Json<serde_json::Value>,
) -> Response {
    let _user = match get_user(&headers) {
        Some(user) => user,
        None => return unauthorized(),
    };
    match crate::gizzi_provider_auth::generate_media(mode, payload).await {
        Ok((status, payload)) => (
            StatusCode::from_u16(status).unwrap_or(StatusCode::BAD_GATEWAY),
            Json(payload),
        )
            .into_response(),
        Err(error) => (
            StatusCode::BAD_GATEWAY,
            Json(json!({ "error": "gizzi_provider_error", "message": error })),
        )
            .into_response(),
    }
}

/// Probe Ollama live on the blocking thread pool and return the live status.
async fn ollama_live_status(State(state): State<Arc<AppState>>, headers: HeaderMap) -> Response {
    let _user = match get_user(&headers) {
        Some(u) => u,
        None => return unauthorized(),
    };

    let url = state.config.ollama_url();
    let probe = tokio::task::spawn_blocking(move || {
        let client = match reqwest::blocking::Client::builder()
            .timeout(std::time::Duration::from_secs(4))
            .build()
        {
            Ok(c) => c,
            Err(_) => return (false, Vec::<String>::new()),
        };
        let probe = client
            .get(format!("{}/api/tags", url.trim_end_matches('/')))
            .send();
        match probe {
            Ok(res) if res.status().is_success() => {
                let models = res
                    .json::<serde_json::Value>()
                    .ok()
                    .and_then(|b| b.get("models").and_then(|m| m.as_array()).cloned())
                    .map(|arr| {
                        arr.iter()
                            .filter_map(|m| {
                                m.get("name")
                                    .and_then(|v| v.as_str())
                                    .map(|s| s.to_string())
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                (true, models)
            }
            _ => (false, vec![]),
        }
    })
    .await;

    match probe {
        Ok((running, models)) => Json(json!({
            "running": running,
            "models": models,
        }))
        .into_response(),
        Err(_) => Json(json!({ "running": false, "models": Vec::<String>::new() })).into_response(),
    }
}

/// Probe a local OpenAI-compatible brain (Ollama/LM Studio/Local Engine) for
/// reachability and its installed models. Cheap local GET with a short timeout;
/// never throws. Tries the Ollama `/api/tags` endpoint first, then falls back
/// to the OpenAI-compatible `/v1/models` endpoint.
async fn probe_local_brain(url: &str) -> (bool, Vec<String>) {
    let url = url.trim_end_matches('/').to_string();
    tokio::task::spawn_blocking(move || {
        let client = match reqwest::blocking::Client::builder()
            .timeout(std::time::Duration::from_secs(4))
            .build()
        {
            Ok(c) => c,
            Err(_) => return (false, Vec::<String>::new()),
        };

        // Ollama-style endpoint.
        if let Ok(res) = client.get(format!("{}/api/tags", url)).send() {
            if res.status().is_success() {
                let models = res
                    .json::<serde_json::Value>()
                    .ok()
                    .and_then(|b| b.get("models").and_then(|m| m.as_array()).cloned())
                    .map(|arr| {
                        arr.iter()
                            .filter_map(|m| {
                                m.get("name")
                                    .and_then(|v| v.as_str())
                                    .map(|s| s.to_string())
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                return (true, models);
            }
        }

        // OpenAI-compatible endpoint (Local Engine, LM Studio, vLLM, etc.).
        if let Ok(res) = client.get(format!("{}/v1/models", url)).send() {
            if res.status().is_success() {
                let models = res
                    .json::<serde_json::Value>()
                    .ok()
                    .and_then(|b| b.get("data").and_then(|d| d.as_array()).cloned())
                    .map(|arr| {
                        arr.iter()
                            .filter_map(|m| {
                                m.get("id")
                                    .and_then(|v| v.as_str())
                                    .map(|s| s.to_string())
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                return (true, models);
            }
        }

        (false, vec![])
    })
    .await
    .unwrap_or((false, vec![]))
}

// ─── Data models ──────────────────────────────────────────────────────────────

#[derive(Serialize, Clone)]
struct ProviderRow {
    id: String,
    name: String,
    provider_type: String,
    base_url: Option<String>,
    api_key_set: bool,
    models: Vec<String>,
    status: String,
}

/// Frontend-facing provider shape returned by `GET /api/v1/providers`.
#[derive(Serialize, Clone)]
struct ProviderInfo {
    id: String,
    name: String,
    provider_type: String,
    base_url: Option<String>,
    api_key_set: bool,
    models: Vec<ModelInfo>,
    status: String,
}

/// Frontend-facing model shape returned by `GET /api/v1/providers`.
#[derive(Serialize, Clone)]
struct ModelInfo {
    id: String,
    name: String,
    /// Context window in tokens; omitted when unknown.
    #[serde(skip_serializing_if = "Option::is_none")]
    context_window: Option<u64>,
    /// List price in USD per 1M input tokens; omitted when unknown.
    #[serde(skip_serializing_if = "Option::is_none")]
    input_per_1m_usd: Option<f64>,
    /// List price in USD per 1M output tokens; omitted when unknown.
    #[serde(skip_serializing_if = "Option::is_none")]
    output_per_1m_usd: Option<f64>,
}

/// Context window and list prices of one Gizzi model (`limit.context`,
/// `cost.input`, `cost.output`; USD per 1M tokens). Gizzi writes 0 for
/// "unknown", so zeros are left out. Allternit Cloud rows carry none of the
/// three: clients read Cloud context and retail prices from `/v1/models`, and
/// no upstream cost may leave through this route.
fn model_facts(
    provider_id: &str,
    model: &serde_json::Value,
) -> (Option<u64>, Option<f64>, Option<f64>) {
    if provider_id == "allternit" {
        return (None, None, None);
    }
    let context = model
        .pointer("/limit/context")
        .and_then(|v| v.as_u64())
        // `context_assumed`: Gizzi's stand-in for a model that reports no context.
        .filter(|&context| {
            context > 0 && model.get("context_assumed").and_then(|v| v.as_bool()) != Some(true)
        });
    let input = model.pointer("/cost/input").and_then(|v| v.as_f64());
    let output = model.pointer("/cost/output").and_then(|v| v.as_f64());
    match (input, output) {
        (Some(input), Some(output)) if input > 0.0 || output > 0.0 => {
            (context, Some(input), Some(output))
        }
        _ => (context, None, None),
    }
}

/// Static specs for ENV-key providers: (id, display name, api-key env var, models).
/// Shared by env_provider_rows() and available_model_catalog() so the two never drift.
static ENV_PROVIDER_SPECS: &[(&str, &str, &str, &[&str])] = &[
    (
        "openai",
        "OpenAI",
        "OPENAI_API_KEY",
        &["gpt-5", "gpt-5-mini", "gpt-4o", "dall-e-3"],
    ),
    (
        "anthropic",
        "Anthropic",
        "ANTHROPIC_API_KEY",
        &["claude-sonnet-5-5", "claude-opus-5-5"],
    ),
    (
        "google",
        "Google AI",
        "GOOGLE_GENERATIVE_AI_API_KEY",
        &["gemini-2.5-pro", "gemini-2.5-flash"],
    ),
    ("alibaba", "Alibaba", "ALIBABA_API_KEY", &["qwen-max", "qwen-plus"]),
    (
        "amazon-bedrock",
        "Amazon Bedrock",
        "AWS_SECRET_ACCESS_KEY",
        &["nova-pro"],
    ),
    ("groq", "Groq", "GROQ_API_KEY", &["llama-3-70b"]),
    ("mistral", "Mistral", "MISTRAL_API_KEY", &["mistral-large"]),
    ("cohere", "Cohere", "COHERE_API_KEY", &["command-r-plus"]),
    (
        "deepseek",
        "DeepSeek",
        "DEEPSEEK_API_KEY",
        &["deepseek-chat"],
    ),
    ("xai", "xAI", "XAI_API_KEY", &["grok-3"]),
    (
        "togetherai",
        "Together AI",
        "TOGETHER_API_KEY",
        &["llama-3-70b"],
    ),
    (
        "perplexity",
        "Perplexity",
        "PERPLEXITY_API_KEY",
        &["sonar-pro"],
    ),
];

/// CLI/subprocess brains come from the shared catalog
/// (`cmd/gizzi-code/src/runtime/providers/discovery/cli-catalog.json`, see
/// `crate::cli_catalog`) — the same file gizzi builds its subprocess brains
/// from, so ids, binaries and default models can't drift. The user brings
/// their own installed + authenticated CLI tool, and Allternit routes to it.
fn cli_models_for(tool: &crate::cli_catalog::CliTool) -> Vec<&str> {
    tool.model_ids()
}

/// Per-model display metadata: (model id, description, tier, unused). Thinking
/// levels live in `model_thinking` (model-thinking.json).
/// Tier is flagship | standard | fast | legacy and drives picker grouping on
/// clients (the Claude-app sheet layout). Unknown models default to
/// (no description, "standard", false).
static MODEL_METADATA: &[(&str, &str, &str, bool)] = &[
    ("claude-fable-5-2", "Deepest reasoning for the hardest work", "flagship", true),
    ("claude-opus-5-5", "For your toughest challenges", "flagship", true),
    ("claude-sonnet-5-5", "Most efficient for everyday tasks", "standard", true),
    ("claude-haiku-5-5", "Fastest for quick answers", "fast", true),
    ("gpt-5", "Latest GPT reasoning", "flagship", false),
    ("gpt-5-mini", "Fast GPT mini", "fast", false),
    ("gpt-4o", "Prior-generation flagship", "legacy", true),
    ("gpt-6.1-sol", "Sol — complex open-ended work", "flagship", false),
    ("gpt-6-astra", "Astra — strongest Codex agent", "flagship", false),
    ("gpt-6.1-terra", "Terra — everyday coding", "standard", false),
    ("gpt-6-sol", "Sol — complex open-ended work", "flagship", false),
    ("gpt-6-luna", "Luna — fast high-volume tasks", "fast", false),
    ("gpt-5.6-sol", "Sol — complex open-ended work", "flagship", false),
    ("gpt-5.6-terra", "Terra — everyday coding", "standard", false),
    ("gpt-5.6-luna", "Luna — fast high-volume tasks", "fast", false),
    ("gemini-2.5-pro", "Long-context reasoning", "flagship", false),
    ("gemini-2.5-flash", "Fastest for quick answers", "fast", false),
    ("gemini-3.8-flash-high", "Gemini Flash, deepest thinking", "standard", false),
    ("gemini-3.8-flash-medium", "Gemini Flash, balanced thinking", "standard", false),
    ("gemini-3.8-flash-low", "Gemini Flash, quickest thinking", "fast", false),
    ("grok-4.6", "Latest Grok", "flagship", false),
    ("grok-4.5", "Prior Grok", "standard", false),
    ("sonar-pro", "Web-grounded answers", "standard", false),
    ("kimi-k3", "Kimi K3 reasoning", "flagship", false),
    ("kimi-for-coding", "Kimi coding specialist", "standard", false),
    ("qwen-max", "Qwen Max", "flagship", false),
    ("qwen-plus", "Qwen Plus", "standard", false),
];

pub(crate) fn model_metadata(model: &str) -> Option<(&'static str, &'static str, bool)> {
    let lookup = |model: &str| {
        MODEL_METADATA
            .iter()
            .find(|(id, _, _, _)| *id == model)
            .map(|(_, desc, tier, effort)| (*desc, *tier, *effort))
    };
    // A retired CLI model id (an older gizzi, a saved choice) reads its
    // replacement's metadata.
    lookup(model).or_else(|| {
        crate::cli_catalog::tools()
            .iter()
            .find_map(|t| t.retired.get(model))
            .and_then(|current| lookup(current.as_str()))
    })
}

/// Flattened `{id, name, provider, description?, tier, supports_effort}`
/// catalog for the agent-creation wizard's model picker (GET /api/v1/models).
/// Derived from the same provider specs used by the /providers endpoints so
/// both stay in sync. `id` uses the `provider/model` convention the runtime
/// harness resolves.
pub fn available_model_catalog() -> Vec<serde_json::Value> {
    let mut out = Vec::new();
    let mut push = |id: &str, name: String, provider: &str, model: &str| {
        let (description, tier, _) = model_metadata(model)
            .map(|(d, t, e)| (Some(d), t, e))
            .unwrap_or((None, "standard", false));
        // Levels come from the shared thinking table; `supports_effort` stays for older clients.
        let thinking = crate::model_thinking::thinking_json(model);
        out.push(json!({
            "id": id,
            "name": name,
            "provider": provider,
            "description": description,
            "tier": tier,
            "supports_effort": !thinking.is_null(),
            "thinking": thinking,
        }));
    };
    for tool in crate::cli_catalog::tools().iter().filter(|t| t.adapter != "unsupported") {
        for model_id in cli_models_for(tool) {
            push(
                &format!("{}/{}", tool.id, model_id),
                format!("{} ({})", model_id, tool.name),
                &tool.id,
                model_id,
            );
        }
    }
    for &(id, name, _env, models) in ENV_PROVIDER_SPECS {
        for model in models {
            push(&format!("{}/{}", id, model), format!("{} ({})", model, name), id, model);
        }
    }
    out
}

#[derive(Serialize)]
struct ProviderAuthStatusRow {
    provider_id: String,
    status: String,
    authenticated: bool,
    auth_required: bool,
    auth_profile_id: Option<String>,
    chat_profile_ids: Vec<String>,
    details: Option<serde_json::Value>,
    /// One-click install (crate::cli_tools) for CLI rows, else omitted.
    #[serde(skip_serializing_if = "serde_json::Value::is_null")]
    install: serde_json::Value,
}

/// Attach the one-click install offer to every CLI row (catalog and custom).
fn with_install(mut rows: Vec<ProviderAuthStatusRow>, custom: &[crate::cli_catalog::CustomTool]) -> Vec<ProviderAuthStatusRow> {
    for row in &mut rows {
        if let Some(binary) = cli_binary_for(&row.provider_id) {
            row.install = crate::cli_tools::install_json(&row.provider_id, binary);
        } else if let Some(tool) = custom.iter().find(|t| t.id == row.provider_id) {
            row.install = crate::cli_catalog::custom_install_json(tool);
        }
    }
    rows
}

/// The CLI binary this runtime runs for a provider id (`claude`, `claude-cli`,
/// `grok`, ...), if it is a CLI brain.
pub(crate) fn cli_binary_for(id: &str) -> Option<&'static str> {
    if let Some((binary, meta)) = subscription_provider(id) {
        if !meta.api_key_only {
            return Some(binary);
        }
        return None;
    }
    crate::cli_catalog::find(id).map(|tool| tool.bin.as_str())
}

fn compute_provider_status(provider_type: &str, api_key_env_var: Option<&str>) -> String {
    let key_set = api_key_env_var.map_or(false, |var| std::env::var(var).is_ok());
    if key_set {
        "active".to_string()
    } else if provider_type == "local" {
        "unknown".to_string()
    } else {
        "unconfigured".to_string()
    }
}

/// Best-effort check of whether a command exists on PATH.
pub(crate) fn command_on_path(cmd: &str) -> Option<std::path::PathBuf> {
    let path_env = std::env::var("PATH").unwrap_or_default();
    for dir in path_env.split(':') {
        let candidate = std::path::Path::new(dir).join(cmd);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

/// Read providers that the user has configured through the Gizzi runtime config
/// (the same file the chat harness reads). This keeps the UI in sync with
/// whatever brain the runtime will actually use.
fn read_gizzi_providers(connected: &HashSet<String>) -> Vec<ProviderRow> {
    let path = gizzi_user_config_path();
    let text = match std::fs::read_to_string(&path) {
        Ok(t) => t,
        Err(_) => return Vec::new(),
    };
    let value: serde_json::Value = match serde_json::from_str(&text) {
        Ok(v) => v,
        Err(_) => return Vec::new(),
    };
    let providers = match value.get("provider").and_then(|v| v.as_object()) {
        Some(p) => p,
        None => return Vec::new(),
    };

    providers
        .iter()
        .map(|(id, config)| {
            let name = config
                .get("name")
                .and_then(|v| v.as_str())
                .unwrap_or(id)
                .to_string();
            let auth_type = config
                .get("auth_type")
                .and_then(|v| v.as_str())
                .unwrap_or("api_key");
            let provider_type =
                if config.get("subprocess_cmd").is_some() || auth_type == "subprocess" {
                    "subprocess"
                } else if config
                    .get("options")
                    .and_then(|o| o.get("baseURL"))
                    .is_some()
                    || auth_type == "local"
                {
                    "local"
                } else {
                    "api"
                }
                .to_string();

            let base_url = config
                .get("options")
                .and_then(|o| o.get("baseURL"))
                .and_then(|v| v.as_str())
                .map(|s| s.to_string());

            let models: Vec<String> = config
                .get("models")
                .and_then(|m| m.as_object())
                .map(|m| m.keys().map(|k| k.to_string()).collect())
                .unwrap_or_default();

            let env_var = format!("{}_API_KEY", id.to_uppercase().replace('-', "_"));
            let api_key_set = connected.contains(id) || std::env::var(&env_var).is_ok();

            let status = if provider_type == "subprocess" {
                if let Some(cmd) = config.get("subprocess_cmd").and_then(|v| v.as_str()) {
                    let program = cmd.split_whitespace().next().unwrap_or(cmd);
                    if command_on_path(program).is_some() {
                        if api_key_set {
                            "active".to_string()
                        } else {
                            "missing_key".to_string()
                        }
                    } else {
                        "offline".to_string()
                    }
                } else {
                    "unconfigured".to_string()
                }
            } else if provider_type == "local" {
                "unknown".to_string()
            } else if api_key_set {
                "active".to_string()
            } else {
                "unconfigured".to_string()
            };

            ProviderRow {
                id: id.clone(),
                name,
                provider_type,
                base_url,
                api_key_set,
                models,
                status,
            }
        })
        .collect()
}

/// Providers that are automatically registered when their API key env var is
/// present. This lets users add a brain by setting a single env var and having
/// it route through the Gizzi harness without touching a database.
fn env_provider_rows() -> Vec<ProviderRow> {
    ENV_PROVIDER_SPECS
        .iter()
        .map(|(id, name, env_var, models)| {
            let key_set = std::env::var(env_var).is_ok();
            ProviderRow {
                id: id.to_string(),
                name: name.to_string(),
                provider_type: "api".to_string(),
                base_url: None,
                api_key_set: key_set,
                models: models.iter().map(|m| m.to_string()).collect(),
                status: if key_set {
                    "active".to_string()
                } else {
                    "unconfigured".to_string()
                },
            }
        })
        .collect()
}

/// A virtual provider entry for Ollama. The frontend probes Ollama's actual
/// availability via the dedicated `/api/local-brain` endpoint, so this entry is
/// just a static marker that the local brain exists in the provider list.
fn ollama_provider_row(ollama_url: String) -> ProviderRow {
    ProviderRow {
        id: "ollama".to_string(),
        name: "Ollama".to_string(),
        provider_type: "local".to_string(),
        base_url: Some(ollama_url),
        api_key_set: false,
        models: vec![],
        status: "ready".to_string(),
    }
}

/// Virtual providers for common CLI subprocess brains. Status reflects whether
/// the binary and its provider-owned authentication are available.
fn subprocess_provider_rows(connected: &HashSet<String>) -> Vec<ProviderRow> {
    let mut rows = Vec::new();

    // CLI/subprocess brains authenticated via subscription OAuth (the CLI holds
    // the token itself) or, for Claude/Codex, a stored API key. We reuse the same
    // detection as the one-click connect flow so the merged status never reports a
    // signed-in CLI as "missing key" (root-cause correctness, not a fallback).
    for tool in crate::cli_catalog::tools() {
        let (id, binary) = (tool.id.as_str(), tool.bin.as_str());
        let available = command_on_path(binary).is_some();
        // Gizzi's `connected` list is "binary on PATH", not a live OAuth
        // session. Claude's `auth status` exits 0 even when loggedIn is
        // false — only subscription_auth_check parses that.
        let authed = available
            && match id {
                "claude-cli" => subscription_auth_check(id, binary),
                "codex-cli" => {
                    connected.contains(id)
                        || subscription_auth_check(id, binary)
                        || std::env::var("OPENAI_API_KEY").is_ok()
                }
                // Gizzi lists any CLI it finds on PATH as connected, so a
                // signed-out Grok or Kimi showed Ready. Ask the CLI's own
                // sign-in check (it falls back to "runs" for CLIs without one).
                _ => subscription_auth_check(id, binary),
            };
        rows.push(ProviderRow {
            id: id.to_string(),
            name: tool.name.clone(),
            provider_type: "subprocess".to_string(),
            base_url: None,
            api_key_set: authed,
            models: cli_models_for(tool).into_iter().map(str::to_string).collect(),
            status: if available {
                if authed {
                    "active"
                } else {
                    "missing_key"
                }
            } else {
                "offline"
            }
            .to_string(),
        });
    }

    // Z.ai (GLM Coding Plan) is API-key based — no public OAuth yet.
    let zai_authed = connected.contains("zai") || subscription_auth_check("zai", "zai");
    rows.push(ProviderRow {
        id: "zai".to_string(),
        name: "Z.ai".to_string(),
        provider_type: "api".to_string(),
        base_url: Some("https://api.z.ai/api/coding/paas/v4".to_string()),
        api_key_set: zai_authed,
        models: vec!["glm-4.6".to_string()],
        status: if zai_authed { "active" } else { "missing_key" }.to_string(),
    });

    rows
}

/// `(installed, authenticated)` per catalog CLI id, from the same check the
/// provider rows use (`GET /cli-tools/catalog`).
pub(crate) fn cli_status_by_id(connected: &HashSet<String>) -> std::collections::HashMap<String, (bool, bool)> {
    subprocess_provider_rows(connected)
        .into_iter()
        .filter(|row| row.provider_type == "subprocess")
        .map(|row| (row.id, (row.status != "offline", row.status == "active")))
        .collect()
}

/// First dotted number in a `--version` line ("2.1.4 (Claude Code)" -> "2.1.4").
pub(crate) fn parse_version_line(text: &str) -> Option<String> {
    for line in text.lines() {
        for word in line.split(|c: char| c.is_whitespace() || c == ',' || c == '(' || c == ')') {
            let w = word.trim_start_matches(|c| c == 'v' || c == 'V');
            let mut parts = w.split('.');
            let first = parts.next().unwrap_or("");
            let second = parts.next().unwrap_or("");
            if !first.is_empty()
                && !second.is_empty()
                && first.chars().all(|c| c.is_ascii_digit())
                && second.chars().next().is_some_and(|c| c.is_ascii_digit())
                && w.len() <= 40
            {
                return Some(w.to_string());
            }
        }
    }
    None
}

/// Run `<bin> --version` with a 2 second limit; `None` when it fails, hangs or prints no version.
fn probe_cli_version(path: &std::path::Path) -> Option<String> {
    use std::io::Read;
    use std::process::{Command, Stdio};
    let mut child = Command::new(path)
        .arg("--version")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .ok()?;
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if std::time::Instant::now() < deadline => {
                std::thread::sleep(std::time::Duration::from_millis(25))
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
    let mut text = String::new();
    if let Some(out) = child.stdout.take() {
        let _ = out.take(4096).read_to_string(&mut text);
    }
    if let Some(err) = child.stderr.take() {
        let _ = err.take(4096).read_to_string(&mut text);
    }
    parse_version_line(&text)
}

/// Version string per installed catalog CLI id (`GET /runtimes` `installed[id].version`).
/// Each probe is cached for 10 minutes (misses too), so repeated polls spawn nothing.
/// Blocking: call from `spawn_blocking`. [`cli_status_by_id`] is unchanged.
pub(crate) fn cli_versions_by_id(
    status: &std::collections::HashMap<String, (bool, bool)>,
) -> std::collections::HashMap<String, String> {
    use std::sync::Mutex;
    use std::time::{Duration, Instant};
    static CACHE: once_cell::sync::Lazy<Mutex<std::collections::HashMap<String, (Instant, Option<String>)>>> =
        once_cell::sync::Lazy::new(Default::default);
    let mut out = std::collections::HashMap::new();
    for tool in crate::cli_catalog::tools() {
        if !status.get(&tool.id).is_some_and(|(installed, _)| *installed) {
            continue;
        }
        let cached = CACHE
            .lock()
            .ok()
            .and_then(|c| c.get(&tool.id).filter(|(at, _)| at.elapsed() < Duration::from_secs(600)).cloned());
        let version = match cached {
            Some((_, v)) => v,
            None => {
                let v = command_on_path(&tool.bin).and_then(|p| probe_cli_version(&p));
                if let Ok(mut c) = CACHE.lock() {
                    c.insert(tool.id.clone(), (Instant::now(), v.clone()));
                }
                v
            }
        };
        if let Some(v) = version {
            out.insert(tool.id.clone(), v);
        }
    }
    out
}

/// The user's own CLIs (`crate::cli_catalog` custom tools) as provider rows.
fn custom_provider_rows(tools: &[crate::cli_catalog::CustomTool]) -> Vec<ProviderRow> {
    tools
        .iter()
        .map(|tool| {
            let path = crate::cli_catalog::resolve_custom(tool);
            let authed = path.as_deref().is_some_and(|p| crate::cli_catalog::custom_authenticated(tool, p));
            ProviderRow {
                id: tool.id.clone(),
                name: tool.name.clone(),
                provider_type: "subprocess".to_string(),
                base_url: None,
                api_key_set: authed,
                models: vec!["default".to_string()],
                status: match (path.is_some(), authed) {
                    (false, _) => "offline",
                    (true, true) => "active",
                    (true, false) => "missing_key",
                }
                .to_string(),
            }
        })
        .collect()
}

fn row_to_provider(row: &rusqlite::Row) -> Result<ProviderRow, rusqlite::Error> {
    let id: String = row.get(0)?;
    let name: String = row.get(1)?;
    let provider_type: String = row.get(2)?;
    let base_url: Option<String> = row.get(3)?;
    let api_key_env_var: Option<String> = row.get(4)?;
    let models_json: Option<String> = row.get(5)?;

    let models: Vec<String> = models_json
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default();

    let api_key_set = api_key_env_var
        .as_deref()
        .map_or(false, |var| std::env::var(var).is_ok());
    let status = compute_provider_status(&provider_type, api_key_env_var.as_deref());

    Ok(ProviderRow {
        id,
        name,
        provider_type,
        base_url,
        api_key_set,
        models,
        status,
    })
}

/// Merge multiple provider sources. Later sources override earlier ones by ID.
fn merge_provider_sources(sources: Vec<Vec<ProviderRow>>) -> Vec<ProviderRow> {
    let mut map = std::collections::HashMap::new();
    for source in sources {
        for row in source {
            // Merge model lists when overriding so we don't drop statically-known models.
            map.entry(row.id.clone())
                .and_modify(|existing: &mut ProviderRow| {
                    existing.name = row.name.clone();
                    existing.provider_type = row.provider_type.clone();
                    if row.base_url.is_some() {
                        existing.base_url = row.base_url.clone();
                    }
                    if row.api_key_set {
                        existing.api_key_set = true;
                    }
                    let mut merged_models: std::collections::HashSet<String> =
                        existing.models.iter().cloned().collect();
                    merged_models.extend(row.models.iter().cloned());
                    existing.models = merged_models.into_iter().collect();
                    // Keep the most optimistic status.
                    if row.status == "active" || existing.status == "unconfigured" {
                        existing.status = row.status.clone();
                    }
                })
                .or_insert(row);
        }
    }
    map.into_values().collect()
}

/// Parse the `connected` array from a Gizzi `/provider` response.
fn parse_connected(payload: &serde_json::Value) -> HashSet<String> {
    payload
        .get("connected")
        .and_then(|value| value.as_array())
        .into_iter()
        .flatten()
        .filter_map(|value| value.as_str().map(str::to_owned))
        .collect()
}

/// Transform one Gizzi provider object into the frontend `ProviderInfo` shape.
fn provider_info_from_gizzi(
    provider: &serde_json::Value,
    connected: &HashSet<String>,
) -> Option<ProviderInfo> {
    let id = provider.get("id")?.as_str()?.to_owned();
    let name = provider
        .get("name")
        .and_then(|v| v.as_str())
        .unwrap_or(&id)
        .to_owned();
    let auth_type = provider
        .get("auth_type")
        .and_then(|v| v.as_str())
        .unwrap_or("api_key");

    let provider_type = if auth_type == "subprocess" || provider.get("subprocess_cmd").is_some() {
        "subprocess"
    } else if auth_type == "none" {
        "local"
    } else {
        "api"
    }
    .to_owned();

    let base_url = provider
        .get("options")
        .and_then(|o| o.get("baseURL"))
        .and_then(|v| v.as_str())
        .map(|s| s.to_owned());

    let api_key_set = connected.contains(&id) || auth_type == "none";

    let models: Vec<ModelInfo> = provider
        .get("models")
        .and_then(|m| m.as_object())
        .map(|m| {
            m.values()
                .filter_map(|model| {
                    let obj = model.as_object()?;
                    let model_id = obj.get("id")?.as_str()?.to_owned();
                    let model_name = obj
                        .get("name")
                        .and_then(|v| v.as_str())
                        .unwrap_or(&model_id)
                        .to_owned();
                    let (context_window, input_per_1m_usd, output_per_1m_usd) =
                        model_facts(&id, model);
                    Some(ModelInfo {
                        id: model_id,
                        name: model_name,
                        context_window,
                        input_per_1m_usd,
                        output_per_1m_usd,
                    })
                })
                .collect()
        })
        .unwrap_or_default();

    let status = if connected.contains(&id) || auth_type == "none" {
        "active"
    } else {
        "unconfigured"
    }
    .to_owned();

    Some(ProviderInfo {
        id,
        name,
        provider_type,
        base_url,
        api_key_set,
        models,
        status,
    })
}

/// Convert a legacy merged `ProviderRow` into the frontend `ProviderInfo` shape.
fn provider_info_from_row(row: &ProviderRow) -> ProviderInfo {
    let status = match row.status.as_str() {
        "active" => "active",
        "offline" => "offline",
        "unknown" => "unknown",
        "ready" | "ready_no_models" => "active",
        _ => "unconfigured",
    }
    .to_owned();

    ProviderInfo {
        id: row.id.clone(),
        name: row.name.clone(),
        provider_type: row.provider_type.clone(),
        base_url: row.base_url.clone(),
        api_key_set: row.api_key_set,
        models: row
            .models
            .iter()
            .map(|m| ModelInfo {
                id: m.clone(),
                name: m.clone(),
                context_window: None,
                input_per_1m_usd: None,
                output_per_1m_usd: None,
            })
            .collect(),
        status,
    }
}

// ─── List providers ───────────────────────────────────────────────────────────

async fn list_providers(State(state): State<Arc<AppState>>, headers: HeaderMap) -> Response {
    let _user = match get_user(&headers) {
        Some(u) => u,
        None => return unauthorized(),
    };

    // Prefer live Gizzi-discovered providers; fall back to the static merge if
    // the runtime is unreachable so the UI never renders an empty list.
    match crate::gizzi_provider_auth::discover_providers().await {
        Ok(payload) => {
            let connected = parse_connected(&payload);
            let providers: Vec<ProviderInfo> = payload
                .get("all")
                .and_then(|value| value.as_array())
                .into_iter()
                .flatten()
                .filter_map(|provider| provider_info_from_gizzi(provider, &connected))
                .collect();
            return Json(json!({ "providers": providers, "all": providers })).into_response();
        }
        Err(error) => {
            warn!("Gizzi provider discovery failed, falling back to static providers: {}", error);
        }
    }

    // Scoped so the !Send rusqlite handles drop before any `.await` below.
    let db_providers: Vec<ProviderRow> = {
        let conn = match state.db.connect() {
            Ok(c) => c,
            Err(e) => return db_error(e),
        };
        let mut stmt = match conn.prepare(
            "SELECT id, name, provider_type, base_url, api_key_env_var, models FROM providers ORDER BY name"
        ) {
            Ok(s) => s,
            Err(e) => return db_error(e),
        };
        let rows = match stmt.query_map([], row_to_provider) {
            Ok(r) => r,
            Err(e) => return db_error(e),
        };
        match rows.collect::<Result<Vec<_>, _>>() {
            Ok(p) => p,
            Err(e) => return db_error(e),
        }
    };

    let connected = crate::gizzi_provider_auth::connected_provider_ids().await;
    let ollama_row = ollama_provider_row(state.config.ollama_url());

    let mut providers = merge_provider_sources(vec![
        db_providers,
        env_provider_rows(),
        read_gizzi_providers(&connected),
        subprocess_provider_rows(&connected),
        vec![ollama_row],
    ]);

    // Tell the truth about local brains: probe reachability instead of reporting
    // the static "unknown" marker. Only hits local providers (Ollama/LM Studio).
    for p in providers.iter_mut() {
        if p.provider_type == "local" {
            if let Some(url) = p.base_url.clone() {
                let (running, models) = probe_local_brain(&url).await;
                p.status = if running {
                    "active".to_string()
                } else {
                    "offline".to_string()
                };
                if running && p.models.is_empty() {
                    p.models = models;
                }
            }
        }
    }

    let providers: Vec<ProviderInfo> = providers
        .iter()
        .map(provider_info_from_row)
        .collect();
    Json(json!({ "providers": providers, "all": providers })).into_response()
}

// ─── Get provider ─────────────────────────────────────────────────────────────

async fn get_provider(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    Extension(_user): Extension<AuthUser>,
    headers: HeaderMap,
) -> Response {
    let _user = match get_user(&headers) {
        Some(u) => u,
        None => return unauthorized(),
    };
    let connected = crate::gizzi_provider_auth::connected_provider_ids().await;

    // Try DB first, then fall back to merged virtual providers.
    let conn = match state.db.connect() {
        Ok(c) => c,
        Err(e) => return db_error(e),
    };

    let db_provider: Option<ProviderRow> = match conn.query_row(
        "SELECT id, name, provider_type, base_url, api_key_env_var, models FROM providers WHERE id = ?1",
        rusqlite::params![id],
        row_to_provider,
    ) {
        Ok(p) => Some(p),
        Err(rusqlite::Error::QueryReturnedNoRows) => None,
        Err(e) => return db_error(e),
    };

    let provider = if let Some(p) = db_provider {
        p
    } else {
        let ollama_row = ollama_provider_row(state.config.ollama_url());
        let all = merge_provider_sources(vec![
            env_provider_rows(),
            read_gizzi_providers(&connected),
            subprocess_provider_rows(&connected),
            vec![ollama_row],
        ]);
        match all.into_iter().find(|p| p.id == id) {
            Some(p) => p,
            None => {
                return (StatusCode::NOT_FOUND, Json(json!({"error": "not_found"}))).into_response()
            }
        }
    };

    Json(json!({ "provider": provider })).into_response()
}

// ─── List Ollama models ───────────────────────────────────────────────────────

#[derive(Serialize)]
struct OllamaModel {
    name: String,
    size: Option<u64>,
    parameter_size: Option<String>,
    quantization_level: Option<String>,
    digest: Option<String>,
    modified_at: Option<String>,
}

async fn list_ollama_models(
    State(state): State<Arc<AppState>>,
    Extension(_user): Extension<AuthUser>,
    headers: HeaderMap,
) -> Response {
    let _user = match get_user(&headers) {
        Some(u) => u,
        None => return unauthorized(),
    };

    let ollama_url = state.config.ollama_url();

    let client = crate::net_client::client();
    match client
        .get(format!("{}/api/tags", ollama_url.trim_end_matches('/')))
        .timeout(std::time::Duration::from_secs(5))
        .send()
        .await
    {
        Ok(res) => {
            if let Ok(body) = res.json::<serde_json::Value>().await {
                // Ollama returns { models: [...] }
                let models: Vec<OllamaModel> = body
                    .get("models")
                    .and_then(|m| m.as_array())
                    .map(|arr| {
                        arr.iter()
                            .filter_map(|m| {
                                Some(OllamaModel {
                                    name: m.get("name")?.as_str()?.to_string(),
                                    size: m.get("size").and_then(|v| v.as_u64()),
                                    parameter_size: m
                                        .get("details")
                                        .and_then(|d| d.get("parameter_size"))
                                        .and_then(|v| v.as_str())
                                        .map(|s| s.to_string()),
                                    quantization_level: m
                                        .get("details")
                                        .and_then(|d| d.get("quantization_level"))
                                        .and_then(|v| v.as_str())
                                        .map(|s| s.to_string()),
                                    digest: m
                                        .get("digest")
                                        .and_then(|v| v.as_str())
                                        .map(|s| s.to_string()),
                                    modified_at: m
                                        .get("modified_at")
                                        .and_then(|v| v.as_str())
                                        .map(|s| s.to_string()),
                                })
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                Json(json!({ "models": models })).into_response()
            } else {
                Json(json!({"models": [], "note": "Failed to parse Ollama response"}))
                    .into_response()
            }
        }
        Err(e) => {
            warn!("Ollama discovery failed: {}", e);
            Json(json!({
                "models": [],
                "note": "Ollama not reachable",
                "url": ollama_url,
            }))
            .into_response()
        }
    }
}

// ─── Provider authentication status ───────────────────────────────────────────

// Single API-side source of truth for provider capabilities + limits.
// The Gizzi runtime keeps its own models.dev registry for actual routing; this
// is what the platform UI consumes via /api/v1/providers/* so the frontend and
// any future fallback logic read from one place instead of scattered constants.
fn provider_capabilities(id: &str) -> serde_json::Value {
    let (tool_call, vision, context, output, default_model): (bool, bool, u64, u64, &str) = match id
    {
        "anthropic" => (true, true, 200_000, 32_000, "claude-sonnet-5-5"),
        "openai" => (true, true, 128_000, 16_384, "gpt-5"),
        "google" => (true, true, 1_000_000, 65_536, "gemini-2.5-pro"),
        "ollama" | "lmstudio" => (true, false, 128_000, 16_384, "llama3.2:3b"),
        "claude-cli" | "claude" => (true, true, 200_000, 32_000, ""),
        "codex-cli" | "codex" => (true, false, 1_050_000, 128_000, ""),
        "qwen" | "qwen-cli" => (true, false, 128_000, 16_384, ""),
        "kimi" | "kimi-cli" => (true, false, 128_000, 16_384, ""),
        "antigravity" | "agy" => (true, true, 1_000_000, 65_536, ""),
        "zai" | "z.ai" | "glm" => (true, false, 200_000, 16_384, "glm-4.6"),
        _ => (true, false, 128_000, 16_384, ""),
    };
    // CLI brains report the shared catalog's default (`crate::cli_catalog`)
    // so this never names a model gizzi no longer registers. Informational
    // only: nothing selects it for the user.
    let default_model = crate::cli_catalog::find(id)
        .filter(|t| !t.models.is_empty())
        .map(|t| t.default_model())
        .unwrap_or(default_model);
    json!({
        "tool_call": tool_call,
        "vision": vision,
        "limits": { "context": context, "output": output },
        "default_model": default_model,
    })
}

fn auth_status_from_row(row: &ProviderRow) -> ProviderAuthStatusRow {
    let is_local = row.provider_type == "local";
    let is_subprocess = row.provider_type == "subprocess";
    let auth_required = !is_local;

    let status = match row.status.as_str() {
        "active" => "ok",
        "missing_key" => "missing",
        // A CLI brain whose binary isn't on this computer (one-click Install).
        "offline" if row.provider_type == "subprocess" => "not_installed",
        "offline" => "unknown",
        "ready_no_models" => "not_required",
        _ if is_local => "not_required",
        _ if row.api_key_set => "ok",
        _ => "missing",
    }
    .to_string();

    let authenticated = status == "ok" || status == "not_required";

    ProviderAuthStatusRow {
        provider_id: row.id.clone(),
        status,
        authenticated,
        auth_required,
        auth_profile_id: auth_required.then(|| format!("{}-auth", row.id)),
        chat_profile_ids: if is_local || is_subprocess || row.api_key_set {
            vec![format!("{}-default", row.id)]
        } else {
            Vec::new()
        },
        install: serde_json::Value::Null,
        details: Some(json!({
            "provider_type": row.provider_type,
            "base_url": row.base_url,
            "api_key_set": row.api_key_set,
            "model_count": row.models.len(),
            "capabilities": provider_capabilities(&row.id),
        })),
    }
}

/// Transform a Gizzi provider object into the frontend auth-status row shape.
fn auth_status_from_gizzi_provider(
    provider: &serde_json::Value,
    connected: &HashSet<String>,
) -> Option<ProviderAuthStatusRow> {
    let id = provider.get("id")?.as_str()?.to_owned();
    let auth_type = provider
        .get("auth_type")
        .and_then(|v| v.as_str())
        .unwrap_or("api_key");

    let provider_type = if auth_type == "subprocess" || provider.get("subprocess_cmd").is_some() {
        "subprocess"
    } else if auth_type == "none" {
        "local"
    } else {
        "api"
    }
    .to_owned();

    let model_count = provider
        .get("models")
        .and_then(|m| m.as_object())
        .map(|m| m.len())
        .unwrap_or(0);

    let auth_required = auth_type != "none";
    let authenticated = connected.contains(&id)
        || auth_type == "none"
        || (auth_type == "subprocess" && provider.get("subprocess_cmd").is_some());

    let status = if !auth_required {
        "not_required"
    } else if authenticated {
        "ok"
    } else {
        "missing"
    }
    .to_owned();

    Some(ProviderAuthStatusRow {
        provider_id: id,
        status,
        authenticated,
        auth_required,
        auth_profile_id: None,
        chat_profile_ids: Vec::new(),
        install: serde_json::Value::Null,
        details: Some(json!({
            "provider_type": provider_type,
            "model_count": model_count,
        })),
    })
}

/// Convert a legacy merged `ProviderRow` into the live auth-status row shape.
fn auth_status_live_from_row(row: &ProviderRow) -> ProviderAuthStatusRow {
    let is_local = row.provider_type == "local";
    let auth_required = !is_local;

    let status = match row.status.as_str() {
        "active" => "ok",
        "missing_key" => "missing",
        // A CLI brain whose binary isn't on this computer (one-click Install).
        "offline" if row.provider_type == "subprocess" => "not_installed",
        "offline" => "unknown",
        "ready_no_models" => "not_required",
        _ if is_local => "not_required",
        _ if row.api_key_set => "ok",
        _ => "missing",
    }
    .to_string();

    let authenticated = status == "ok" || status == "not_required";

    ProviderAuthStatusRow {
        provider_id: row.id.clone(),
        status,
        authenticated,
        auth_required,
        auth_profile_id: None,
        chat_profile_ids: Vec::new(),
        install: serde_json::Value::Null,
        details: Some(json!({
            "provider_type": row.provider_type.clone(),
            "model_count": row.models.len(),
        })),
    }
}

/// `?kind=cli|api|local` on `GET /providers/auth/status`: only rows of that
/// `details.provider_type` (`cli` = `subprocess`). Absent = every row.
#[derive(Debug, Default, Deserialize)]
struct AuthStatusQuery {
    kind: Option<String>,
}

/// The `details.provider_type` a `kind` selects; `None` for an unknown kind.
fn provider_type_for_kind(kind: &str) -> Option<&'static str> {
    match kind {
        "cli" => Some("subprocess"),
        "api" => Some("api"),
        "local" => Some("local"),
        _ => None,
    }
}

fn row_provider_type(row: &ProviderAuthStatusRow) -> Option<&str> {
    row.details.as_ref()?.get("provider_type")?.as_str()
}

/// Keep only the rows of one provider type (no filter when `want` is None).
fn filter_by_provider_type(rows: Vec<ProviderAuthStatusRow>, want: Option<&str>) -> Vec<ProviderAuthStatusRow> {
    match want {
        Some(t) => rows.into_iter().filter(|r| row_provider_type(r) == Some(t)).collect(),
        None => rows,
    }
}

async fn list_provider_auth_status(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    axum::extract::Query(query): axum::extract::Query<AuthStatusQuery>,
) -> Response {
    let user = match get_user(&headers) {
        Some(u) => u,
        None => return unauthorized(),
    };
    // The user's own CLIs ride along with the catalog ones (single-owner runtimes only).
    let custom_tools = if crate::cli_catalog::custom_tools_allowed(&state) {
        state
            .db
            .connect()
            .ok()
            .and_then(|conn| crate::cli_catalog::list_custom(&conn, Some(&user.user_id)).ok())
            .unwrap_or_else(|| crate::cli_catalog::mirrored_custom(Some(&user.user_id)))
    } else {
        Vec::new()
    };
    let want: Option<&'static str> = match query.kind.as_deref() {
        None | Some("") => None,
        Some(k) => match provider_type_for_kind(k) {
            Some(t) => Some(t),
            None => {
                return (
                    StatusCode::BAD_REQUEST,
                    Json(json!({ "error": "invalid_kind", "kind": k, "allowed": ["cli", "api", "local"] })),
                )
                    .into_response()
            }
        },
    };
    let cli_only = want == Some("subprocess");

    // Prefer live Gizzi auth metadata; fall back to the static merge if either
    // Gizzi call fails so the auth-status panel never goes blank. With
    // kind=cli the auth-methods call is skipped (its payload only gates this
    // branch) and the ~300 catalog rows are never built: only the payload's
    // `connected` list and its subprocess rows feed the CLI rows, so their
    // authenticated state matches the unfiltered response.
    let auth_methods = if cli_only {
        Ok(serde_json::Value::Null)
    } else {
        crate::gizzi_provider_auth::provider_auth_methods().await
    };
    match (crate::gizzi_provider_auth::discover_providers().await, auth_methods) {
        (Ok(providers_payload), Ok(_auth_methods_payload)) => {
            let connected = parse_connected(&providers_payload);
            let mut providers: Vec<ProviderAuthStatusRow> = providers_payload
                .get("all")
                .and_then(|value| value.as_array())
                .into_iter()
                .flatten()
                .filter(|provider| !cli_only || is_gizzi_subprocess(provider))
                .filter_map(|provider| auth_status_from_gizzi_provider(provider, &connected))
                // gizzi lists every custom CLI on this runtime; show only this user's.
                .filter(|row| {
                    !row.provider_id.starts_with("custom-")
                        || custom_tools.iter().any(|t| t.id == row.provider_id)
                })
                .collect();
            // Gizzi's catalog is often unauthenticated cloud rows. Union the
            // CLIs actually on PATH and the local brains on this machine so
            // Connect can default to a CLI runtime and still list Ollama.
            let mut extra_rows = subprocess_provider_rows(&connected);
            extra_rows.extend(custom_provider_rows(&custom_tools));
            if !cli_only {
                extra_rows.push(ollama_provider_row(state.config.ollama_url()));
                extra_rows.push(ProviderRow {
                    id: "allternit-sidecar".to_string(),
                    name: "Sidecar".to_string(),
                    provider_type: "local".to_string(),
                    base_url: None,
                    api_key_set: false,
                    models: vec![],
                    status: "ready".to_string(),
                });
            }
            for row in extra_rows {
                let live = auth_status_live_from_row(&row);
                if let Some(existing) = providers.iter_mut().find(|p| p.provider_id == row.id) {
                    // Local PATH + `claude auth status` is the truth for
                    // subprocess CLIs. Gizzi's catalog often marks them
                    // authenticated just because the binary exists.
                    if row.provider_type == "subprocess" || (live.authenticated && !existing.authenticated) {
                        *existing = live;
                    }
                } else {
                    providers.push(live);
                }
            }
            let providers = filter_by_provider_type(providers, want);
            return Json(json!({ "providers": with_install(providers, &custom_tools) })).into_response();
        }
        (discover_result, auth_result) => {
            if let Err(error) = discover_result {
                warn!(
                    "Gizzi provider discovery failed, falling back to static auth status: {}",
                    error
                );
            }
            if let Err(error) = auth_result {
                warn!(
                    "Gizzi provider auth methods failed, falling back to static auth status: {}",
                    error
                );
            }
        }
    }

    let connected = crate::gizzi_provider_auth::connected_provider_ids().await;

    let conn = match state.db.connect() {
        Ok(c) => c,
        Err(e) => return db_error(e),
    };

    let mut stmt = match conn.prepare(
        "SELECT id, name, provider_type, base_url, api_key_env_var, models FROM providers ORDER BY name"
    ) {
        Ok(s) => s,
        Err(e) => return db_error(e),
    };

    let rows = match stmt.query_map([], row_to_provider) {
        Ok(r) => r,
        Err(e) => return db_error(e),
    };

    let db_providers: Vec<ProviderRow> = match rows.collect::<Result<Vec<_>, _>>() {
        Ok(p) => p,
        Err(e) => return db_error(e),
    };

    let all = merge_provider_sources(vec![
        db_providers,
        env_provider_rows(),
        read_gizzi_providers(&connected),
        subprocess_provider_rows(&connected),
        custom_provider_rows(&custom_tools),
        vec![ollama_provider_row(state.config.ollama_url())],
    ]);

    let providers: Vec<ProviderAuthStatusRow> = all.iter().map(auth_status_live_from_row).collect();
    let providers = filter_by_provider_type(providers, want);

    Json(json!({ "providers": with_install(providers, &custom_tools) })).into_response()
}

/// A Gizzi catalog entry that `auth_status_from_gizzi_provider` types as
/// `subprocess` (kept in step with that function).
fn is_gizzi_subprocess(provider: &serde_json::Value) -> bool {
    provider.get("auth_type").and_then(|v| v.as_str()) == Some("subprocess") || provider.get("subprocess_cmd").is_some()
}

/// GET /providers/:id/quota — plan usage windows (5-hour, weekly, …) for a
/// subscription provider, relayed from the gizzi runtime, which reads them
/// with the provider CLI's own sign-in. Always 200 with a `status` so the
/// client can show "signed out" / "unsupported" instead of an error.
/// `?account=<id>` reads one account instead of the default login.
async fn get_provider_quota(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    Query(query): Query<QuotaQuery>,
    Extension(user): Extension<AuthUser>,
    human: Option<Extension<crate::auth::InteractiveOwner>>,
    relay: Option<Extension<crate::auth::VerifiedDataPlane>>,
    headers: HeaderMap,
) -> Response {
    let mut url = format!(
        "{}/provider/{}/quota",
        crate::agent_session_routes::gizzi_base(),
        urlencoding::encode(&id)
    );
    if let Some(account) = query.account.as_deref().filter(|a| !a.is_empty() && *a != "default") {
        if !personal_runtime(&state, &headers, human.is_some() || relay.is_some()) {
            return not_personal_runtime();
        }
        if account.starts_with("ca_") {
            let tool = subscription_provider(&id).map_or(id.as_str(), |(_, meta)| meta.id);
            let row = match state.db.connect() {
                Ok(conn) => cli_account_row(&conn, &user.user_id, tool, account),
                Err(e) => return db_error(e),
            };
            match row {
                Ok(Some(_)) => {}
                Ok(None) => return account_not_found(),
                Err(e) => return db_error(e),
            }
        }
        // An older gizzi ignores `account` and would answer for the default login.
        match cli_accounts::support(&headers).await {
            Support::Yes => {}
            Support::No => return Json(json!({"status": "unsupported"})).into_response(),
            Support::Unknown => {
                return Json(json!({"status": "error", "message": "runtime unreachable"})).into_response()
            }
        }
        url.push_str(&format!("?account={}", urlencoding::encode(account)));
    }
    match crate::agent_session_routes::gizzi_client(&headers)
        .get(url)
        .timeout(std::time::Duration::from_secs(12))
        .send()
        .await
    {
        Ok(res) if res.status().is_success() => match res.json::<serde_json::Value>().await {
            Ok(body) => Json(body).into_response(),
            Err(e) => Json(json!({"status": "error", "message": format!("bad quota response: {e}")})).into_response(),
        },
        Ok(res) => Json(json!({"status": "error", "message": format!("runtime returned {}", res.status())})).into_response(),
        Err(e) => Json(json!({"status": "error", "message": format!("runtime unreachable: {e}")})).into_response(),
    }
}

#[derive(Debug, Deserialize)]
struct QuotaQuery {
    #[serde(default)]
    account: Option<String>,
}

async fn get_provider_auth_status(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    Extension(_user): Extension<AuthUser>,
    headers: HeaderMap,
) -> Response {
    let _user = match get_user(&headers) {
        Some(u) => u,
        None => return unauthorized(),
    };
    let connected = crate::gizzi_provider_auth::connected_provider_ids().await;

    let conn = match state.db.connect() {
        Ok(c) => c,
        Err(e) => return db_error(e),
    };

    let db_provider: Option<ProviderRow> = match conn.query_row(
        "SELECT id, name, provider_type, base_url, api_key_env_var, models FROM providers WHERE id = ?1",
        rusqlite::params![id],
        row_to_provider,
    ) {
        Ok(p) => Some(p),
        Err(rusqlite::Error::QueryReturnedNoRows) => None,
        Err(e) => return db_error(e),
    };

    let provider = if let Some(p) = db_provider {
        p
    } else {
        let ollama_row = ollama_provider_row(state.config.ollama_url());
        let all = merge_provider_sources(vec![
            env_provider_rows(),
            read_gizzi_providers(&connected),
            subprocess_provider_rows(&connected),
            vec![ollama_row],
        ]);
        match all.into_iter().find(|p| p.id == id) {
            Some(p) => p,
            None => {
                return (StatusCode::NOT_FOUND, Json(json!({"error": "not_found"}))).into_response()
            }
        }
    };

    Json(json!({ "provider": auth_status_from_row(&provider) })).into_response()
}

// ─── Discover provider models ─────────────────────────────────────────────────

async fn discover_provider_models(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    Extension(_user): Extension<AuthUser>,
    headers: HeaderMap,
) -> Response {
    let _user = match get_user(&headers) {
        Some(u) => u,
        None => return unauthorized(),
    };

    // Normalize chat-profile ids (e.g. "omlx-default") back to provider ids.
    let normalized_id = id
        .trim_end_matches("-default")
        .trim_end_matches("-auth")
        .to_string();

    if normalized_id == "ollama" {
        return list_ollama_models(State(state), Extension(_user), headers)
            .await
            .into_response();
    }

    let connected = crate::gizzi_provider_auth::connected_provider_ids().await;

    // For env-driven API providers, return the static model list.
    let env = env_provider_rows();
    if let Some(row) = env.into_iter().find(|p| p.id == normalized_id) {
        return Json(json!({
            "supported": true,
            "models": row.models.iter().map(|m| json!({ "id": m, "name": m })).collect::<Vec<_>>(),
            "default_model_id": row.models.first(),
            "allow_freeform": true,
        }))
        .into_response();
    }

    // For Gizzi-configured providers, return the configured models.
    let gizzi = read_gizzi_providers(&connected);
    if let Some(row) = gizzi.into_iter().find(|p| p.id == normalized_id) {
        return Json(json!({
            "supported": true,
            "models": row.models.iter().map(|m| json!({ "id": m, "name": m })).collect::<Vec<_>>(),
            "default_model_id": row.models.first(),
            "allow_freeform": true,
        }))
        .into_response();
    }

    // For subprocess providers, the runtime owns model discovery.
    let subprocess = subprocess_provider_rows(&connected);
    if let Some(row) = subprocess.into_iter().find(|p| p.id == normalized_id) {
        return Json(json!({
            "supported": false,
            "models": row.models.iter().map(|m| json!({ "id": m, "name": m })).collect::<Vec<_>>(),
            "allow_freeform": true,
            "freeform_hint": "Subprocess brains choose models internally; pass any model string the CLI supports.",
        }))
        .into_response();
    }

    Json(json!({
        "supported": false,
        "models": [],
        "allow_freeform": true,
        "freeform_hint": "Provider not recognized.",
    }))
    .into_response()
}

// ─── Subscription (OAuth) connect ─────────────────────────────────────────────
//
// One-click "Connect" for subscription-based CLI providers (Claude, Codex, Qwen,
// Kimi, Antigravity) plus API-key-only Z.ai. The connect endpoint triggers the
// provider's own sign-in flow (browser OAuth or a console page); the status
// endpoint reports whether sign-in completed. We never fabricate a successful
// sign-in: auto-detection is conservative, and the user can confirm explicitly.

struct SubscriptionProvider {
    /// Canonical gizzi provider id (must match the gizzi runtime registry).
    id: &'static str,
    label: &'static str,
    /// Default model id the gizzi runtime registers for this brain.
    model: &'static str,
    /// argv passed to the binary to start sign-in (empty => no CLI flow).
    login: &'static [String],
    /// Fallback page the frontend opens when there is no automatic browser flow.
    page: &'static str,
    /// true => API-key only (no OAuth); false => OAuth/subscription CLI.
    api_key_only: bool,
}

static NO_LOGIN: Vec<String> = Vec::new();

/// Sign-in metadata for a CLI brain: every catalog CLI (`crate::cli_catalog`,
/// by id, alias or binary name) plus API-key-only Z.ai.
fn subscription_provider(id: &str) -> Option<(&'static str, SubscriptionProvider)> {
    let tool = crate::cli_catalog::find(id)
        .or_else(|| crate::cli_catalog::tools().iter().find(|t| t.bin == id));
    if let Some(tool) = tool {
        return Some((
            tool.bin.as_str(),
            SubscriptionProvider {
                id: tool.id.as_str(),
                label: tool.name.as_str(),
                model: tool.default_model(),
                login: &tool.login,
                page: tool
                    .sign_in_page
                    .as_deref()
                    .or(tool.homepage.as_deref())
                    .unwrap_or(""),
                api_key_only: false,
            },
        ));
    }
    match id {
        // Z.ai sells the GLM Coding Plan subscription, but today it has no public
        // OAuth/device-flow for third parties (Z.ai/ZCode OAuth is in progress).
        // The standard path is a console-created API key, so we treat it as key-based.
        "zai" | "z.ai" | "glm" => Some((
            "zai",
            SubscriptionProvider {
                id: "zai",
                label: "Z.ai",
                model: "glm-4.6",
                login: &NO_LOGIN,
                page: "https://z.ai/subscribe",
                api_key_only: true,
            },
        )),
        _ => None,
    }
}

/// What a chat's vendor-connect card needs for `id` (catalog id, alias or
/// binary, or a key-only provider): (canonical id, label, `signIn`).
pub(crate) fn connect_card_meta(id: &str) -> Option<(String, String, String)> {
    let id = id.trim();
    if let Some(tool) = crate::cli_catalog::find(id).or_else(|| crate::cli_catalog::tools().iter().find(|t| t.bin == id)) {
        return Some((tool.id.clone(), tool.name.clone(), tool.sign_in.clone()));
    }
    subscription_provider(id).map(|(_, p)| {
        let sign_in = if p.api_key_only { "api_key" } else { "subscription" };
        (p.id.to_string(), p.label.to_string(), sign_in.to_string())
    })
}

pub(crate) fn home_file(parts: &[&str]) -> std::path::PathBuf {
    let mut p = std::path::PathBuf::from(std::env::var("HOME").unwrap_or_else(|_| ".".to_string()));
    for part in parts {
        p.push(part);
    }
    p
}

/// Conservative, read-only check for whether a subscription provider is already
/// signed in. Never returns a false positive — when we cannot tell, it returns
/// false and the frontend falls back to an explicit user confirm.
///
/// For CLI providers we now require BOTH (a) the binary actually runs
/// (`--version` exit 0, mirroring gizzi's own liveness probe in
/// cmd/gizzi-code/.../subprocess.ts) AND (b) the provider's auth artifact is
/// present. This kills the stale-cred / removed-binary false positives that the
/// old file-exists-only check produced. Claude keeps its real `auth status`.
fn cli_alive(binary: &str, args: &[&str], expect: Option<&str>) -> bool {
    let out = std::process::Command::new(binary)
        .args(args)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .output();
    match out {
        Ok(o) if o.status.success() => match expect {
            Some(exp) => String::from_utf8_lossy(&o.stdout)
                .to_lowercase()
                .contains(exp),
            None => true,
        },
        _ => false,
    }
}

/// `claude auth status` exits 0 even when `loggedIn` is false (no subscription
/// / expired OAuth). Parse the JSON so Home does not default to a dead Claude.
fn claude_cli_logged_in(binary: &str) -> bool {
    claude_cli_status(binary, None).0
}

/// `(logged in, email)` from `claude auth status`. `home` points the CLI at an
/// added account's config dir (`CLAUDE_CONFIG_DIR`); `None` is the stock home.
pub(crate) fn claude_cli_status(binary: &str, home: Option<&std::path::Path>) -> (bool, Option<String>) {
    let mut cmd = std::process::Command::new(binary);
    cmd.args(["auth", "status"])
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null());
    if let Some(home) = home {
        cmd.env("CLAUDE_CONFIG_DIR", home);
    }
    let Ok(output) = cmd.output() else {
        return (false, None);
    };
    if !output.status.success() {
        return (false, None);
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    if let Ok(value) = serde_json::from_str::<serde_json::Value>(&stdout) {
        let logged_in = value
            .get("loggedIn")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let email = value
            .get("email")
            .and_then(|v| v.as_str())
            .filter(|e| !e.is_empty())
            .map(str::to_string);
        return (logged_in, email);
    }
    let lower = stdout.to_lowercase();
    let logged_in = !lower.contains("\"loggedin\": false")
        && !lower.contains("not logged")
        && !lower.contains("logged out");
    (logged_in, None)
}

/// The catalog's sign-in locations for a CLI, when it lists any.
fn catalog_auth(id: &str) -> Option<&'static crate::cli_catalog::AuthCheck> {
    crate::cli_catalog::find(id)
        .and_then(|tool| tool.auth.as_ref())
        .filter(|auth| !auth.files.is_empty() || !auth.env.is_empty())
}

/// Qwen Code with an auth type chosen in `~/.qwen/settings.json`
/// (`security.auth.selectedType`, e.g. an API-key provider).
fn qwen_auth_selected(settings: &std::path::Path) -> bool {
    std::fs::read_to_string(settings)
        .ok()
        .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
        .and_then(|value| {
            value
                .pointer("/security/auth/selectedType")
                .and_then(|v| v.as_str())
                .map(|s| !s.is_empty())
        })
        .unwrap_or(false)
}

/// agy's macOS Keychain item (service "gemini", account "antigravity").
/// Reading an item's attributes shows no unlock prompt.
fn antigravity_keychain_signed_in() -> bool {
    if !cfg!(target_os = "macos") {
        return false;
    }
    std::process::Command::new("/usr/bin/security")
        .args(["find-generic-password", "-s", "gemini", "-a", "antigravity"])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .map(|status| status.success())
        .unwrap_or(false)
}

pub(crate) fn subscription_auth_check(id: &str, binary: &str) -> bool {
    match id {
        "claude" | "claude-cli" => claude_cli_logged_in(binary),
        "codex" | "codex-cli" => {
            cli_alive(binary, &["--version"], Some("codex"))
                && home_file(&[".codex", "auth.json"]).exists()
        }
        "qwen" | "qwen-cli" => {
            cli_alive(binary, &["--version"], None)
                && (home_file(&[".qwen", "oauth_creds.json"]).exists()
                    || home_file(&[".config", "qwen", "oauth_creds.json"]).exists()
                    // An API-key setup picked in Qwen's own settings leaves no
                    // oauth_creds.json.
                    || qwen_auth_selected(&home_file(&[".qwen", "settings.json"])))
        }
        "kimi" | "kimi-cli" => {
            cli_alive(binary, &["--version"], Some("kimi"))
                && (home_file(&[".kimi-code", "auth.json"]).exists()
                    || home_file(&[".kimi-code", "config.json"]).exists()
                    // Kimi Code 1.x keeps its OAuth token here.
                    || home_file(&[".kimi-code", "credentials", "kimi-code.json"]).exists()
                    || home_file(&[".kimi", "credentials", "kimi-code.json"]).exists())
        }
        "antigravity" | "agy" => {
            // agy (Antigravity CLI) stores its Google OAuth token at
            // ~/.gemini/oauth_creds.json (shared gemini-cli lineage). The
            // antigravity-cli dir holds per-install metadata, not the token.
            cli_alive(binary, &["--version"], None)
                && (home_file(&[".gemini", "oauth_creds.json"]).exists()
                    || home_file(&[".gemini", "antigravity-cli", "credentials.enc"]).exists()
                    || home_file(&[".config", "antigravity", "auth.json"]).exists()
                    // On macOS agy keeps its sign-in in the Keychain, not a file.
                    || antigravity_keychain_signed_in())
        }
        "zai" | "z.ai" | "glm" => {
            std::env::var("ZAI_API_KEY").is_ok() || std::env::var("ZHIPU_API_KEY").is_ok()
        }
        // `grok --version` runs signed out too; `grok login` saves ~/.grok/auth.json.
        "grok" => {
            cli_alive(binary, &["--version"], None)
                && (home_file(&[".grok", "auth.json"]).exists() || std::env::var("XAI_API_KEY").is_ok())
        }
        // A catalog CLI that says where its sign-in lives (a credentials
        // file, or an API key env var): the binary runs AND one is present.
        _ if catalog_auth(id).is_some() => {
            let auth = catalog_auth(id).expect("checked above");
            cli_alive(binary, &["--version"], None)
                && (auth.files.iter().any(|parts| {
                    home_file(&parts.iter().map(String::as_str).collect::<Vec<_>>()).exists()
                }) || auth.env.iter().any(|var| std::env::var(var).is_ok_and(|v| !v.is_empty())))
        }
        // Generic agent-runtime CLI: if the binary is on PATH and answers a
        // version/help probe, assume the user has already installed and
        // authenticated it locally. This matches the Multica model where users
        // bring their own CLI tools.
        _ => cli_alive(binary, &["--version"], None)
            || cli_alive(binary, &["-v"], None)
            || cli_alive(binary, &["--help"], None),
    }
}

#[derive(Debug, Default, Deserialize)]
struct ConnectBody {
    /// The user isn't at this computer (the request came through the relay):
    /// prefer a device-code sign-in they can finish on any device.
    #[serde(default)]
    remote: bool,
}

/// How to run a provider's sign-in: argv, a hint shown beside it, and env.
pub(crate) struct LoginCmd {
    pub(crate) argv: Vec<&'static str>,
    pub(crate) hint: Option<String>,
    pub(crate) env: Vec<(&'static str, &'static std::ffi::OsStr)>,
}

/// The sign-in for a provider: the catalog's headless variant when the user is
/// remote and the CLI has one (`loginRemote` + `loginRemoteEnv`); Claude's own
/// flow already works remotely (link, then paste the code the page shows).
pub(crate) fn login_argv(provider: &str, default: &'static [String], remote: bool) -> LoginCmd {
    // A remote computer has no browser next to the CLI: use the catalog's
    // headless / device-code sign-in (`loginRemote`) when the tool has one.
    if remote {
        if let Some(tool) = crate::cli_catalog::find(provider).filter(|t| !t.login_remote.is_empty()) {
            return LoginCmd {
                argv: tool.login_remote.iter().map(String::as_str).collect(),
                hint: tool.login_remote_hint.clone(),
                env: tool.login_remote_env.iter().map(|(k, v)| (k.as_str(), std::ffi::OsStr::new(v.as_str()))).collect(),
            };
        }
    }
    LoginCmd { argv: default.iter().map(String::as_str).collect(), hint: None, env: Vec::new() }
}

async fn connect_provider(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    headers: HeaderMap,
    body: Option<Json<ConnectBody>>,
) -> Response {
    let remote = body.map(|Json(b)| b.remote).unwrap_or(false);
    if get_user(&headers).is_none() {
        return unauthorized();
    }

    let (binary, meta) = match subscription_provider(&id) {
        Some(v) => v,
        None => {
            return (
                StatusCode::NOT_FOUND,
                Json(json!({"error": "unknown_provider"})),
            )
                .into_response()
        }
    };

    if meta.api_key_only {
        // Z.ai (GLM) is key-based but routes through gizzi as an OpenAI-compatible
        // provider (gizzi handles providerID "zai" in adapters/transform.ts). If a
        // key is already available, persist a real routing entry + make it the
        // default; otherwise return an actionable setup hint (not a dead stub).
        let gizzi_connected = crate::gizzi_provider_auth::connected_provider_ids().await;
        let key = std::env::var("ZAI_API_KEY")
            .ok()
            .filter(|s| !s.is_empty())
            .or_else(|| {
                std::env::var("ZHIPU_API_KEY")
                    .ok()
                    .filter(|s| !s.is_empty())
            });
        if gizzi_connected.contains(meta.id) {
            crate::onboarding_routes::persist_apikey_default(
                &state,
                meta.id,
                meta.label,
                meta.model,
                "@ai-sdk/openai-compatible",
                "https://api.z.ai/api/paas/v4",
                "GLM-4.6",
                200_000,
                131_072,
                true,
            );
            return Json(json!({
                "status": "already_connected",
                "provider": id,
                "label": meta.label,
                "routable": true,
            }))
            .into_response();
        }
        match key {
            Some(k) => {
                if let Err(error) = crate::gizzi_provider_auth::store_api_key(meta.id, &k).await {
                    return (
                        StatusCode::BAD_GATEWAY,
                        Json(json!({ "error": "provider_credential_store_failed", "message": error })),
                    )
                        .into_response();
                }
                crate::onboarding_routes::persist_apikey_default(
                    &state,
                    meta.id,
                    meta.label,
                    meta.model,
                    "@ai-sdk/openai-compatible",
                    "https://api.z.ai/api/paas/v4",
                    "GLM-4.6",
                    200_000,
                    131_072,
                    true,
                );
                return Json(json!({
                    "status": "connected",
                    "provider": id,
                    "label": meta.label,
                    "routable": true,
                }))
                .into_response();
            }
            None => {
                return Json(json!({
                    "status": "needs_api_key",
                    "provider": id,
                    "label": meta.label,
                    "page": meta.page,
                    "routable": false,
                    "key_setup": {
                        "env": "ZAI_API_KEY",
                        "hint": "Create a GLM API key at z.ai, then connect it in Allternit. The selected Gizzi runtime stores it locally.",
                    },
                }))
                .into_response();
            }
        }
    }

    if subscription_auth_check(&id, binary) {
        // Already authenticated: make it the default brain immediately so a click
        // in Settings is enough to route agents through it.
        crate::onboarding_routes::persist_cli_default(
            &state, meta.id, meta.label, binary, meta.model,
        );
        return Json(json!({
            "status": "already_connected",
            "provider": id,
            "label": meta.label,
        }))
        .into_response();
    }

    start_default_login(&id, binary, &meta, remote, None).await
}

/// Start the CLI's own sign-in on its stock login. Never touches the default
/// brain: `/providers/:id/connect` does that for onboarding.
/// `account` is added to the reply for the account routes.
async fn start_default_login(
    id: &str,
    binary: &str,
    meta: &SubscriptionProvider,
    remote: bool,
    account: Option<serde_json::Value>,
) -> Response {
    let Some(binary_path) = crate::cli_tools::resolve_binary(binary) else {
        return not_installed(id, binary, meta);
    };
    let mut reply = json!({
        "status": "started",
        "provider": id,
        "label": meta.label,
        "page": meta.page,
    });
    if let Some(account) = account {
        reply["account"] = account;
    }
    // No CLI sign-in command: the user signs in by the vendor's own means.
    if !meta.login.is_empty() {
        // Keep the CLI's own sign-in running with its output captured, so the
        // link / device code / paste prompt reach the UI on any device.
        let login = login_argv(meta.id, meta.login, remote);
        match crate::cli_tools::start_login_with_env(meta.id, &binary_path, &login.argv, login.hint, &login.env).await {
            Ok(login) => reply["login"] = login,
            Err(e) => return spawn_failed(meta, e),
        }
    }
    Json(reply).into_response()
}

fn not_installed(id: &str, binary: &str, meta: &SubscriptionProvider) -> Response {
    Json(json!({
        "status": "not_installed",
        "provider": id,
        "label": meta.label,
        "binary": binary,
        "page": meta.page,
        "install": crate::cli_tools::install_json(id, binary),
    }))
    .into_response()
}

/// Where the sign-in waiting under `key` has got to.
async fn login_progress(id: &str, meta: &SubscriptionProvider, key: &str, connected: bool) -> serde_json::Value {
    if connected {
        crate::cli_tools::note_signed_in(key).await;
    }
    let login = crate::cli_tools::login_view(key).await;
    // A sign-in that ended without the CLI reporting signed in failed.
    let failed = !connected && matches!(login, Some((_, true, _)));
    json!({
        "status": if connected { "success" } else if failed { "failed" } else { "pending" },
        "provider": id,
        "label": meta.label,
        "login": login.map(|(view, ..)| view),
    })
}

#[derive(Debug, Deserialize)]
struct ConnectCodeBody {
    code: String,
}

/// Paste the code a sign-in page showed the user into the waiting CLI (Claude).
async fn submit_provider_connect_code(
    Path(id): Path<String>,
    headers: HeaderMap,
    Json(body): Json<ConnectCodeBody>,
) -> Response {
    if get_user(&headers).is_none() {
        return unauthorized();
    }
    let Some((_, meta)) = subscription_provider(&id) else {
        return (StatusCode::NOT_FOUND, Json(json!({"error": "unknown_provider"}))).into_response();
    };
    if body.code.trim().is_empty() || body.code.len() > 4096 {
        return (StatusCode::BAD_REQUEST, Json(json!({"error": "invalid_code"}))).into_response();
    }
    match crate::cli_tools::submit_code(meta.id, &body.code).await {
        Ok(()) => Json(json!({"ok": true})).into_response(),
        Err(error) => (StatusCode::CONFLICT, Json(json!({"error": error}))).into_response(),
    }
}

async fn connect_provider_status(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    if get_user(&headers).is_none() {
        return unauthorized();
    }
    let (binary, meta) = match subscription_provider(&id) {
        Some(v) => v,
        None => {
            return (
                StatusCode::NOT_FOUND,
                Json(json!({"error": "unknown_provider"})),
            )
                .into_response()
        }
    };
    let connected = subscription_auth_check(&id, binary);
    if connected {
        // Auto-detected completion of an interactive sign-in: promote to default.
        crate::onboarding_routes::persist_cli_default(
            &state, meta.id, meta.label, binary, meta.model,
        );
    }
    Json(login_progress(&id, &meta, meta.id, connected).await).into_response()
}

async fn confirm_provider_connect(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    if get_user(&headers).is_none() {
        return unauthorized();
    }
    let (binary, meta) = match subscription_provider(&id) {
        Some(v) => v,
        None => {
            return (
                StatusCode::NOT_FOUND,
                Json(json!({"error": "unknown_provider"})),
            )
                .into_response()
        }
    };
    // User-attested completion of an interactive sign-in we could not auto-detect.
    // Promote to default so the one-click flow actually routes agents to it.
    crate::onboarding_routes::persist_cli_default(&state, meta.id, meta.label, binary, meta.model);
    Json(json!({ "status": "success", "provider": id, "confirmed": true })).into_response()
}

// ─── Coding CLI accounts ──────────────────────────────────────────────────────
//
// More than one signed-in account per coding CLI. The default account is the
// CLI's stock home (no row); every other account is a `cli_accounts` row with
// its own home, which gizzi points the CLI at with the catalog's
// `accountHomeEnv`. `cli_accounts.rs` has the store: homes we make, sign-in
// folders adopted where they are, and the files gizzi reads. A CLI without a
// proved separate home stays single-account (`tier: "single"`).

/// The catalog CLI for `id` when it can hold more than one account.
fn multi_account_tool(id: &str) -> Option<&'static crate::cli_catalog::CliTool> {
    crate::cli_catalog::find(id)
        .or_else(|| crate::cli_catalog::tools().iter().find(|t| t.bin == id))
        .filter(|t| t.account_env().is_some())
}

struct CliAccountRow {
    id: String,
    label: String,
    home_dir: String,
    identity: Option<String>,
    is_default: bool,
}

fn cli_account_rows(
    conn: &rusqlite::Connection,
    user_id: &str,
    tool_id: &str,
) -> rusqlite::Result<Vec<CliAccountRow>> {
    let mut stmt = conn.prepare(
        "SELECT id, label, home_dir, identity, is_default FROM cli_accounts
         WHERE user_id = ?1 AND tool_id = ?2 AND hidden = 0 ORDER BY created_at, rowid",
    )?;
    let rows = stmt.query_map(rusqlite::params![user_id, tool_id], |r| {
        Ok(CliAccountRow {
            id: r.get(0)?,
            label: r.get(1)?,
            home_dir: r.get(2)?,
            identity: r.get(3)?,
            is_default: r.get::<_, i64>(4)? != 0,
        })
    })?;
    rows.collect()
}

fn cli_account_row(
    conn: &rusqlite::Connection,
    user_id: &str,
    tool_id: &str,
    acc: &str,
) -> rusqlite::Result<Option<CliAccountRow>> {
    Ok(cli_account_rows(conn, user_id, tool_id)?
        .into_iter()
        .find(|r| r.id == acc))
}

fn cli_account_json(row: &CliAccountRow, state: SignIn, usage: Option<(serde_json::Value, serde_json::Value)>) -> serde_json::Value {
    let identity = state.identity.clone().or_else(|| row.identity.clone());
    account_json(&row.id, &row.label, identity, row.is_default, state, usage)
}

/// The contract's Account. gizzi's reading wins for the plan; no reading is
/// said as such, never guessed.
fn account_json(
    id: &str,
    label: &str,
    identity: Option<String>,
    is_default: bool,
    state: SignIn,
    usage: Option<(serde_json::Value, serde_json::Value)>,
) -> serde_json::Value {
    let (plan, usage) = usage.unwrap_or_default();
    json!({
        "id": id,
        "label": label,
        "identity": identity,
        "authenticated": state.signed_in,
        "is_default": is_default,
        "plan": if plan.is_null() { json!(state.plan) } else { plan },
        "usage": if usage.is_null() { cli_accounts::no_usage("unavailable") } else { usage },
    })
}

fn account_not_found() -> Response {
    (StatusCode::NOT_FOUND, Json(json!({"error": "account_not_found"}))).into_response()
}

/// `GET /providers/accounts`: every subscription provider and its accounts,
/// from gizzi's `GET /v1/accounts`. 404 when this gizzi has no such route.
async fn list_all_accounts(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    human: Option<Extension<crate::auth::InteractiveOwner>>,
    relay: Option<Extension<crate::auth::VerifiedDataPlane>>,
    headers: HeaderMap,
) -> Response {
    if !personal_runtime(&state, &headers, human.is_some() || relay.is_some()) {
        return not_personal_runtime();
    }
    let overview = match cli_accounts::adopt(&state.db, &user.user_id, &headers).await {
        Support::Yes => cli_accounts::overview(&headers).await,
        other => Err(other),
    };
    let mut body = match overview {
        Ok(body) => body,
        Err(support) => return accounts_unavailable(support),
    };
    let own = match cli_accounts::own_ids(&state.db, &user.user_id).await {
        Ok(own) => own,
        Err(e) => return db_error(e),
    };
    for group in body.get_mut("groups").and_then(|g| g.as_array_mut()).into_iter().flatten() {
        cli_accounts::keep_own(group.get_mut("accounts"), &own);
    }
    ([(axum::http::header::CACHE_CONTROL, "no-store")], Json(body)).into_response()
}

/// gizzi has no accounts route (404, so clients fall back to the older
/// routes), or could not be asked (502).
pub(crate) fn accounts_unavailable(support: Support) -> Response {
    if support == Support::No {
        return (StatusCode::NOT_FOUND, Json(json!({"error": "accounts_not_supported"}))).into_response();
    }
    (StatusCode::BAD_GATEWAY, Json(json!({"error": "runtime_unreachable"}))).into_response()
}

/// The stock login's state.
async fn default_sign_in(id: &str, binary: &'static str, tool: Option<&'static crate::cli_catalog::CliTool>) -> SignIn {
    if let Some(tool) = tool {
        // Kimi has no status command: its login file says it.
        let home = (tool.id == "kimi-cli").then(|| home_file(&[".kimi-code"]));
        return cli_accounts::sign_in(tool, home.as_deref()).await;
    }
    let id = id.to_string();
    let signed_in = tokio::task::spawn_blocking(move || subscription_auth_check(&id, binary)).await.unwrap_or(false);
    SignIn { signed_in, ..SignIn::default() }
}

/// `{"accounts":[Account], "multi":bool, "tier":"multi"|"single", "can_add":bool}`:
/// the implicit default account first, then the user's own. On the owner's
/// computer their existing sign-in folders are adopted first and gizzi's usage
/// readings are added.
async fn list_cli_accounts(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    human: Option<Extension<crate::auth::InteractiveOwner>>,
    relay: Option<Extension<crate::auth::VerifiedDataPlane>>,
    headers: HeaderMap,
) -> Response {
    let Some(user) = get_user(&headers) else {
        return unauthorized();
    };
    let Some((binary, meta)) = subscription_provider(&id) else {
        return (StatusCode::NOT_FOUND, Json(json!({"error": "unknown_provider"}))).into_response();
    };
    let tool = multi_account_tool(meta.id);
    let support = if personal_runtime(&state, &headers, human.is_some() || relay.is_some()) {
        cli_accounts::adopt(&state.db, &user.user_id, &headers).await
    } else {
        Support::No
    };
    let mut rows = match (&tool, state.db.connect()) {
        (Some(_), Ok(conn)) => match cli_account_rows(&conn, &user.user_id, meta.id) {
            Ok(rows) => rows,
            Err(e) => return db_error(e),
        },
        (Some(_), Err(e)) => return db_error(e),
        (None, _) => Vec::new(),
    };
    if support != Support::Yes {
        // This gizzi would run an adopted account on the default login.
        rows.retain(|r| !cli_accounts::is_adopted(&r.home_dir));
    }
    let homes: Vec<std::path::PathBuf> = rows.iter().map(|r| r.home_dir.clone().into()).collect();
    let states = futures::future::join_all(homes.iter().map(|home| async move {
        match tool {
            Some(tool) => cli_accounts::sign_in(tool, Some(home.as_path())).await,
            None => SignIn::default(),
        }
    }));
    let overview = async {
        match support {
            Support::Yes => cli_accounts::overview(&headers).await,
            other => Err(other),
        }
    };
    let (default_state, states, overview) = tokio::join!(default_sign_in(&id, binary, tool), states, overview);
    let usage = |account: &str| match &overview {
        Ok(body) => cli_accounts::plan_and_usage(body, meta.id, binary, account),
        Err(Support::Unknown) => Some((serde_json::Value::Null, cli_accounts::no_usage("error"))),
        Err(_) => None,
    };
    let mut accounts = vec![account_json(
        "default",
        "Default",
        default_state.identity.clone(),
        !rows.iter().any(|r| r.is_default),
        default_state,
        usage("default"),
    )];
    accounts.extend(rows.iter().zip(states).map(|(row, state)| cli_account_json(row, state, usage(&row.id))));
    Json(json!({
        "accounts": accounts,
        "multi": tool.is_some(),
        "tier": if tool.is_some() { "multi" } else { "single" },
        "can_add": tool.is_some(),
    }))
    .into_response()
}

#[derive(Debug, Deserialize)]
struct AddAccountBody {
    label: String,
    /// Same meaning as on `/providers/:id/connect`.
    #[serde(default)]
    remote: bool,
}

/// Create an account (row + home dir) and start the CLI's own sign-in in it.
/// Same response shape as `/providers/:id/connect`, plus `account:{id,label}`;
/// poll `GET /providers/:id/accounts/:acc/status`.
async fn add_cli_account(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    headers: HeaderMap,
    Json(body): Json<AddAccountBody>,
) -> Response {
    let Some(user) = get_user(&headers) else {
        return unauthorized();
    };
    let Some((binary, meta)) = subscription_provider(&id) else {
        return (StatusCode::NOT_FOUND, Json(json!({"error": "unknown_provider"}))).into_response();
    };
    let Some(tool) = multi_account_tool(meta.id) else {
        return (StatusCode::BAD_REQUEST, Json(json!({"error": "single_account_only"}))).into_response();
    };
    let label = body.label.trim().to_string();
    if label.is_empty() || label.chars().count() > 60 || label.eq_ignore_ascii_case("default") {
        return (StatusCode::BAD_REQUEST, Json(json!({"error": "invalid_label"}))).into_response();
    }
    let Some(binary_path) = crate::cli_tools::resolve_binary(binary) else {
        return not_installed(&id, binary, &meta);
    };

    let acc_id = cli_accounts::new_id();
    let home = cli_accounts::homes_root().join(&acc_id);
    let conn = match state.db.connect() {
        Ok(c) => c,
        Err(e) => return db_error(e),
    };
    let now = chrono::Utc::now().to_rfc3339();
    if let Err(e) = conn.execute(
        "INSERT INTO cli_accounts (id, user_id, tool_id, label, home_dir, is_default, created_at, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, 0, ?6, ?6)",
        rusqlite::params![acc_id, user.user_id, meta.id, label, home.to_string_lossy(), now],
    ) {
        return match e {
            rusqlite::Error::SqliteFailure(f, _) if f.code == rusqlite::ErrorCode::ConstraintViolation => {
                (StatusCode::CONFLICT, Json(json!({"error": "label_taken"}))).into_response()
            }
            e => db_error(e),
        };
    }
    let rollback = |conn: &rusqlite::Connection| {
        let _ = conn.execute("DELETE FROM cli_accounts WHERE id = ?1", rusqlite::params![acc_id]);
        let _ = std::fs::remove_dir_all(&home);
        cli_accounts::rows_changed(conn);
    };
    if let Err(e) = cli_accounts::make_home(&home, meta.id) {
        rollback(&conn);
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({"error": "home_create_failed", "details": e.to_string()})),
        )
            .into_response();
    }
    cli_accounts::rows_changed(&conn);

    match start_account_login(&id, &meta, tool, &binary_path, (&acc_id, &label), &home, body.remote).await {
        Ok(started) => Json(started).into_response(),
        Err(e) => {
            rollback(&conn);
            spawn_failed(&meta, e)
        }
    }
}

fn spawn_failed(meta: &SubscriptionProvider, error: String) -> Response {
    (
        StatusCode::INTERNAL_SERVER_ERROR,
        Json(json!({"error": "spawn_failed", "details": error, "page": meta.page})),
    )
        .into_response()
}

/// Start the CLI's own sign-in in an account's folder. The reply is
/// `/providers/:id/connect`'s, plus `account:{id,label}`.
async fn start_account_login(
    id: &str,
    meta: &SubscriptionProvider,
    tool: &crate::cli_catalog::CliTool,
    binary: &std::path::Path,
    (acc_id, label): (&str, &str),
    home: &std::path::Path,
    remote: bool,
) -> Result<serde_json::Value, String> {
    let mut reply = json!({
        "status": "started",
        "provider": id,
        "label": meta.label,
        "page": meta.page,
        "account": {"id": acc_id, "label": label},
    });
    if !meta.login.is_empty() {
        let login = login_argv(meta.id, meta.login, remote);
        let mut env: Vec<(&str, &std::ffi::OsStr)> = login.env;
        env.push((tool.account_env().ok_or("single_account_only")?, home.as_os_str()));
        let key = format!("{}:{acc_id}", meta.id);
        reply["login"] =
            crate::cli_tools::start_login_isolated(&key, binary, &login.argv, login.hint, &env, tool.clear_env()).await?;
    }
    Ok(reply)
}

/// `POST /providers/:id/accounts/:acc/connect {remote?}`: sign in again to an
/// account that is signed out, in its own folder (an adopted folder stays where
/// it is and is never replaced). Then `/status` and `/connect/code`. `default`
/// is the stock login, on single-account CLIs too: unlike
/// `/providers/:id/connect`, this never changes the default brain.
async fn reconnect_cli_account(
    State(state): State<Arc<AppState>>,
    Path((id, acc)): Path<(String, String)>,
    headers: HeaderMap,
    body: Option<Json<ConnectBody>>,
) -> Response {
    let Some(user) = get_user(&headers) else {
        return unauthorized();
    };
    let Some((binary, meta)) = subscription_provider(&id) else {
        return (StatusCode::NOT_FOUND, Json(json!({"error": "unknown_provider"}))).into_response();
    };
    let remote = body.map(|Json(b)| b.remote).unwrap_or(false);
    if acc == "default" {
        if meta.api_key_only {
            return (StatusCode::BAD_REQUEST, Json(json!({"error": "api_key_only"}))).into_response();
        }
        if default_sign_in(&id, binary, multi_account_tool(meta.id)).await.signed_in {
            return already_signed_in();
        }
        let account = json!({"id": "default", "label": "Default"});
        return start_default_login(&id, binary, &meta, remote, Some(account)).await;
    }
    let Some(tool) = multi_account_tool(meta.id) else {
        return (StatusCode::BAD_REQUEST, Json(json!({"error": "single_account_only"}))).into_response();
    };
    let row = match state.db.connect() {
        Ok(conn) => cli_account_row(&conn, &user.user_id, meta.id, &acc),
        Err(e) => return db_error(e),
    };
    let row = match row {
        Ok(Some(row)) => row,
        Ok(None) => return account_not_found(),
        Err(e) => return db_error(e),
    };
    let home = std::path::PathBuf::from(&row.home_dir);
    if cli_accounts::is_adopted(&row.home_dir) {
        if cli_accounts::support(&headers).await != Support::Yes {
            return (StatusCode::CONFLICT, Json(json!({"error": "gizzi_update_needed"}))).into_response();
        }
    } else if std::fs::symlink_metadata(&home).is_err() {
        // Our own folder is gone: a sign-in can start in a new one.
        if let Err(e) = cli_accounts::make_home(&home, meta.id) {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({"error": "home_create_failed", "details": e.to_string()})),
            )
                .into_response();
        }
    }
    if !cli_accounts::private_dir(&home) {
        // Missing, a link, or open to other users: no credentials go in there.
        return (StatusCode::CONFLICT, Json(json!({"error": "account_unavailable"}))).into_response();
    }
    let Some(binary_path) = crate::cli_tools::resolve_binary(binary) else {
        return not_installed(&id, binary, &meta);
    };
    if cli_accounts::sign_in(tool, Some(&home)).await.signed_in {
        return already_signed_in();
    }
    match start_account_login(&id, &meta, tool, &binary_path, (&row.id, &row.label), &home, remote).await {
        Ok(started) => Json(started).into_response(),
        Err(e) => spawn_failed(&meta, e),
    }
}

fn already_signed_in() -> Response {
    (StatusCode::CONFLICT, Json(json!({"error": "already_signed_in"}))).into_response()
}

/// Same shape as `/providers/:id/connect/status` plus `account`, for one
/// account's sign-in. `default` is the stock login; the default brain stays.
async fn cli_account_status(
    State(state): State<Arc<AppState>>,
    Path((id, acc)): Path<(String, String)>,
    headers: HeaderMap,
) -> Response {
    let Some(user) = get_user(&headers) else {
        return unauthorized();
    };
    let Some((binary, meta)) = subscription_provider(&id) else {
        return (StatusCode::NOT_FOUND, Json(json!({"error": "unknown_provider"}))).into_response();
    };
    if acc == "default" {
        let tool = multi_account_tool(meta.id);
        let sign_in = default_sign_in(&id, binary, tool).await;
        let rows = match state.db.connect() {
            Ok(conn) => cli_account_rows(&conn, &user.user_id, meta.id),
            Err(e) => return db_error(e),
        };
        let is_default = match rows {
            Ok(rows) => !rows.iter().any(|r| r.is_default),
            Err(e) => return db_error(e),
        };
        let mut reply = login_progress(&id, &meta, meta.id, sign_in.signed_in).await;
        reply["account"] = account_json("default", "Default", sign_in.identity.clone(), is_default, sign_in, None);
        return Json(reply).into_response();
    }
    let Some(tool) = multi_account_tool(meta.id) else {
        return (StatusCode::BAD_REQUEST, Json(json!({"error": "single_account_only"}))).into_response();
    };
    let conn = match state.db.connect() {
        Ok(c) => c,
        Err(e) => return db_error(e),
    };
    let row = match cli_account_row(&conn, &user.user_id, meta.id, &acc) {
        Ok(Some(row)) => row,
        Ok(None) => return account_not_found(),
        Err(e) => return db_error(e),
    };
    let sign_in = cli_accounts::sign_in(tool, Some(std::path::Path::new(&row.home_dir))).await;
    let connected = sign_in.signed_in;
    let key = format!("{}:{}", meta.id, row.id);
    if connected {
        if let Some(who) = sign_in.identity.as_deref().filter(|w| row.identity.as_deref() != Some(*w)) {
            let _ = conn.execute(
                "UPDATE cli_accounts SET identity = ?1, updated_at = ?2 WHERE id = ?3 AND user_id = ?4",
                rusqlite::params![who, chrono::Utc::now().to_rfc3339(), row.id, user.user_id],
            );
        }
    }
    let mut reply = login_progress(&id, &meta, &key, connected).await;
    reply["account"] = cli_account_json(&row, sign_in, None);
    Json(reply).into_response()
}

/// Paste the sign-in code into an account's waiting CLI (Claude).
async fn submit_cli_account_code(
    State(state): State<Arc<AppState>>,
    Path((id, acc)): Path<(String, String)>,
    headers: HeaderMap,
    Json(body): Json<ConnectCodeBody>,
) -> Response {
    let Some(user) = get_user(&headers) else {
        return unauthorized();
    };
    let Some((_, meta)) = subscription_provider(&id) else {
        return (StatusCode::NOT_FOUND, Json(json!({"error": "unknown_provider"}))).into_response();
    };
    if body.code.trim().is_empty() || body.code.len() > 4096 {
        return (StatusCode::BAD_REQUEST, Json(json!({"error": "invalid_code"}))).into_response();
    }
    let key = if acc == "default" {
        meta.id.to_string()
    } else {
        let row = match state.db.connect() {
            Ok(conn) => cli_account_row(&conn, &user.user_id, meta.id, &acc),
            Err(e) => return db_error(e),
        };
        match row {
            Ok(Some(row)) => format!("{}:{}", meta.id, row.id),
            Ok(None) => return account_not_found(),
            Err(e) => return db_error(e),
        }
    };
    match crate::cli_tools::submit_code(&key, &body.code).await {
        Ok(()) => Json(json!({"ok": true})).into_response(),
        Err(error) => (StatusCode::CONFLICT, Json(json!({"error": error}))).into_response(),
    }
}

#[derive(Debug, Deserialize)]
struct UpdateAccountBody {
    /// true = make this the user's default for the CLI (`default` = the stock home).
    #[serde(default)]
    default: Option<bool>,
    #[serde(default)]
    label: Option<String>,
}

/// `PATCH {default?:bool, label?:string}` on an added account, or
/// `{default:true}` on `default` (back to the stock home). Answers `{"ok":true}`.
async fn update_cli_account(
    State(state): State<Arc<AppState>>,
    Path((id, acc)): Path<(String, String)>,
    headers: HeaderMap,
    Json(body): Json<UpdateAccountBody>,
) -> Response {
    let Some(user) = get_user(&headers) else {
        return unauthorized();
    };
    let Some((_, meta)) = subscription_provider(&id) else {
        return (StatusCode::NOT_FOUND, Json(json!({"error": "unknown_provider"}))).into_response();
    };
    if multi_account_tool(meta.id).is_none() {
        return (StatusCode::BAD_REQUEST, Json(json!({"error": "single_account_only"}))).into_response();
    }
    let conn = match state.db.connect() {
        Ok(c) => c,
        Err(e) => return db_error(e),
    };
    let now = chrono::Utc::now().to_rfc3339();
    if acc == "default" {
        if body.label.is_some() || body.default != Some(true) {
            return (StatusCode::BAD_REQUEST, Json(json!({"error": "default_account_fixed"}))).into_response();
        }
        if let Err(e) = conn.execute(
            "UPDATE cli_accounts SET is_default = 0, updated_at = ?3 WHERE user_id = ?1 AND tool_id = ?2",
            rusqlite::params![user.user_id, meta.id, now],
        ) {
            return db_error(e);
        }
        cli_accounts::rows_changed(&conn);
        return Json(json!({"ok": true})).into_response();
    }
    let row = cli_account_row(&conn, &user.user_id, meta.id, &acc);
    match row {
        Ok(Some(row)) => {
            if body.default == Some(true)
                && cli_accounts::is_adopted(&row.home_dir)
                && cli_accounts::support(&headers).await != Support::Yes
            {
                return (StatusCode::CONFLICT, Json(json!({"error": "gizzi_update_needed"}))).into_response();
            }
        }
        Ok(None) => return account_not_found(),
        Err(e) => return db_error(e),
    }
    if let Some(label) = &body.label {
        let label = label.trim();
        if label.is_empty() || label.chars().count() > 60 || label.eq_ignore_ascii_case("default") {
            return (StatusCode::BAD_REQUEST, Json(json!({"error": "invalid_label"}))).into_response();
        }
        if let Err(e) = conn.execute(
            "UPDATE cli_accounts SET label = ?1, updated_at = ?2 WHERE id = ?3 AND user_id = ?4",
            rusqlite::params![label, now, acc, user.user_id],
        ) {
            return match e {
                rusqlite::Error::SqliteFailure(f, _) if f.code == rusqlite::ErrorCode::ConstraintViolation => {
                    (StatusCode::CONFLICT, Json(json!({"error": "label_taken"}))).into_response()
                }
                e => db_error(e),
            };
        }
    }
    if let Some(make_default) = body.default {
        // One default per user + CLI.
        let result = conn
            .execute(
                "UPDATE cli_accounts SET is_default = 0, updated_at = ?3 WHERE user_id = ?1 AND tool_id = ?2",
                rusqlite::params![user.user_id, meta.id, now],
            )
            .and_then(|_| {
                if make_default {
                    conn.execute(
                        "UPDATE cli_accounts SET is_default = 1 WHERE id = ?1 AND user_id = ?2",
                        rusqlite::params![acc, user.user_id],
                    )
                } else {
                    Ok(0)
                }
            });
        if let Err(e) = result {
            return db_error(e);
        }
    }
    cli_accounts::rows_changed(&conn);
    Json(json!({"ok": true})).into_response()
}

/// Remove an account. One we made goes with its home dir (so its sign-in goes
/// too); an adopted one is only hidden, and its folder stays as it is. Bots
/// that had it saved go back to the user's default. The default account cannot
/// be removed.
async fn delete_cli_account(
    State(state): State<Arc<AppState>>,
    Path((id, acc)): Path<(String, String)>,
    headers: HeaderMap,
) -> Response {
    let Some(user) = get_user(&headers) else {
        return unauthorized();
    };
    let Some((_, meta)) = subscription_provider(&id) else {
        return (StatusCode::NOT_FOUND, Json(json!({"error": "unknown_provider"}))).into_response();
    };
    if acc == "default" {
        return (StatusCode::BAD_REQUEST, Json(json!({"error": "cannot_delete_default"}))).into_response();
    }
    if multi_account_tool(meta.id).is_none() {
        return (StatusCode::BAD_REQUEST, Json(json!({"error": "single_account_only"}))).into_response();
    }
    let conn = match state.db.connect() {
        Ok(c) => c,
        Err(e) => return db_error(e),
    };
    let row = match cli_account_row(&conn, &user.user_id, meta.id, &acc) {
        Ok(Some(row)) => row,
        Ok(None) => return account_not_found(),
        Err(e) => return db_error(e),
    };
    // A sign-in still waiting in the folder must not write to it afterwards.
    crate::cli_tools::stop_login(&format!("{}:{}", meta.id, row.id)).await;
    if let Err(e) = cli_accounts::remove(&conn, &user.user_id, &row.id, &row.home_dir) {
        return db_error(e);
    }
    Json(json!({"ok": true})).into_response()
}

// ─── Hugging Face GGUF search (PocketPal-style local model discovery) ────────

#[derive(Deserialize)]
struct HuggingFaceSearchQuery {
    q: Option<String>,
    limit: Option<u32>,
}

#[derive(Serialize)]
struct HuggingFaceModelResult {
    #[serde(rename = "repoId")]
    repo_id: String,
    downloads: u64,
    likes: u64,
    /// Whether the Freeweights catalog lists the repo. `null` when the
    /// catalog could not be reached (unknown, not "not listed").
    freeweights: Option<freeweights::Listing>,
}

/// Freeweights catalog lookups for allternit-api (search annotations and the
/// Ollama pull verification in local_brain_routes). The catalog is
/// `{ALLTERNIT_FREEWEIGHTS_URL or https://freeweights.allternit.com}/api/catalog`
/// (base URL from `allternit-model-source`), cached in memory for 5 minutes.
pub(crate) mod freeweights {
    use serde::{Deserialize, Serialize};
    use std::collections::HashMap;
    use std::sync::{Arc, OnceLock};
    use std::time::{Duration, Instant};
    use tokio::sync::Mutex;

    const TTL: Duration = Duration::from_secs(5 * 60);
    /// After a failed fetch, wait this long before trying again.
    const RETRY_AFTER: Duration = Duration::from_secs(30);

    /// `freeweights` annotation on a search row.
    #[derive(Debug, Clone, Serialize, PartialEq, Eq)]
    pub struct Listing {
        pub listed: bool,
        /// SPDX id (or LicenseRef) from the catalog.
        pub license: Option<String>,
        /// Catalog section, e.g. `alt.freeweights.qwen`.
        pub section: Option<String>,
        /// Freeweights page for the repo.
        pub detail_url: Option<String>,
    }

    #[derive(Deserialize)]
    struct Row {
        id: String,
        #[serde(default)]
        license_id: Option<String>,
        #[serde(default)]
        section: Option<String>,
    }

    #[derive(Deserialize)]
    struct Catalog {
        models: Vec<Row>,
    }

    type Index = Arc<HashMap<String, Listing>>;

    struct Cached {
        at: Instant,
        /// `None` = the last fetch failed and nothing good was cached before.
        index: Option<Index>,
    }

    fn cache() -> &'static Mutex<Option<Cached>> {
        static CACHE: OnceLock<Mutex<Option<Cached>>> = OnceLock::new();
        CACHE.get_or_init(|| Mutex::new(None))
    }

    pub fn base_url() -> String {
        allternit_model_source::Client::new()
            .map(|c| c.base_url().to_string())
            .unwrap_or_else(|_| allternit_model_source::DEFAULT_BASE_URL.to_string())
    }

    fn build_index(base: &str, rows: Vec<Row>) -> Index {
        Arc::new(
            rows.into_iter()
                .map(|r| {
                    let detail_url = r.section.as_ref().map(|s| format!("{base}/{s}/{}/", r.id));
                    (
                        r.id,
                        Listing {
                            listed: true,
                            license: r.license_id,
                            section: r.section,
                            detail_url,
                        },
                    )
                })
                .collect(),
        )
    }

    async fn fetch(base: &str) -> Result<Index, String> {
        let res = crate::net_client::client()
            .get(format!("{base}/api/catalog"))
            .timeout(allternit_model_source::NETWORK_TIMEOUT)
            .send()
            .await
            .map_err(|e| e.to_string())?;
        if !res.status().is_success() {
            return Err(format!("HTTP {}", res.status()));
        }
        let c: Catalog = res.json().await.map_err(|e| e.to_string())?;
        Ok(build_index(base, c.models))
    }

    /// The catalog index, or `None` when it cannot be reached and nothing is
    /// cached. A stale index is served when a refresh fails.
    pub async fn index() -> Option<Index> {
        let mut guard = cache().lock().await;
        if let Some(c) = guard.as_ref() {
            let ttl = if c.index.is_some() { TTL } else { RETRY_AFTER };
            if c.at.elapsed() < ttl {
                return c.index.clone();
            }
        }
        let base = base_url();
        let index = match fetch(&base).await {
            Ok(index) => Some(index),
            Err(err) => {
                tracing::warn!("Freeweights catalog unreachable: {err}");
                guard.as_ref().and_then(|c| c.index.clone())
            }
        };
        *guard = Some(Cached {
            at: Instant::now(),
            index: index.clone(),
        });
        index
    }

    /// Annotation for `repo` against an index (`None` index = unknown).
    pub fn listing(index: Option<&Index>, repo: &str) -> Option<Listing> {
        let index = index?;
        Some(index.get(repo).cloned().unwrap_or(Listing {
            listed: false,
            license: None,
            section: None,
            detail_url: None,
        }))
    }
}

/// Searches HuggingFace's public model API for GGUF-tagged repos, so the
/// Models settings panel can offer any GGUF (not just a fixed catalog) the
/// same way PocketPal's model picker does. No auth needed for public repos.
/// Installing a result reuses Ollama's own `hf.co/<repo>` pull support via
/// `POST /api/local-brain/pull-custom`.
async fn search_huggingface(
    Extension(_user): Extension<AuthUser>,
    headers: HeaderMap,
    axum::extract::Query(query): axum::extract::Query<HuggingFaceSearchQuery>,
) -> Response {
    if get_user(&headers).is_none() {
        return unauthorized();
    }

    let search_term = query.q.unwrap_or_default();
    let limit = query.limit.unwrap_or(20).min(50);

    let client = crate::net_client::client();
    let response = client
        .get("https://huggingface.co/api/models")
        .query(&[
            ("search", search_term.as_str()),
            ("filter", "gguf"),
            ("sort", "downloads"),
            ("direction", "-1"),
            ("limit", &limit.to_string()),
        ])
        .timeout(std::time::Duration::from_secs(8))
        .send()
        .await;

    let response = match response {
        Ok(res) if res.status().is_success() => res,
        Ok(res) => {
            return (
                StatusCode::BAD_GATEWAY,
                Json(json!({ "error": "huggingface_error", "status": res.status().as_u16() })),
            )
                .into_response();
        }
        Err(err) => {
            warn!("huggingface search request failed: {}", err);
            return (
                StatusCode::BAD_GATEWAY,
                Json(json!({ "error": "huggingface_unreachable", "message": err.to_string() })),
            )
                .into_response();
        }
    };

    let body = match response.json::<serde_json::Value>().await {
        Ok(value) => value,
        Err(err) => {
            return (
                StatusCode::BAD_GATEWAY,
                Json(json!({ "error": "huggingface_parse_error", "message": err.to_string() })),
            )
                .into_response();
        }
    };

    let fw_index = freeweights::index().await;
    let results: Vec<HuggingFaceModelResult> = body
        .as_array()
        .map(|arr| {
            arr.iter()
                .filter_map(|m| {
                    let repo_id = m
                        .get("id")
                        .or_else(|| m.get("modelId"))
                        .and_then(|v| v.as_str())?
                        .to_string();
                    Some(HuggingFaceModelResult {
                        freeweights: freeweights::listing(fw_index.as_ref(), &repo_id),
                        repo_id,
                        downloads: m.get("downloads").and_then(|v| v.as_u64()).unwrap_or(0),
                        likes: m.get("likes").and_then(|v| v.as_u64()).unwrap_or(0),
                    })
                })
                .collect()
        })
        .unwrap_or_default();

    Json(json!({
        "models": results,
        "freeweights_catalog": if fw_index.is_some() { "ok" } else { "unreachable" },
    }))
    .into_response()
}

#[cfg(test)]
mod auth_status_kind_tests {
    use super::*;

    fn row(id: &str, provider_type: &str) -> ProviderAuthStatusRow {
        ProviderAuthStatusRow {
            provider_id: id.to_string(),
            status: "ok".to_string(),
            authenticated: true,
            auth_required: true,
            auth_profile_id: None,
            chat_profile_ids: Vec::new(),
            details: Some(json!({ "provider_type": provider_type, "model_count": 0 })),
            install: serde_json::Value::Null,
        }
    }

    #[test]
    fn kind_maps_to_provider_type() {
        assert_eq!(provider_type_for_kind("cli"), Some("subprocess"));
        assert_eq!(provider_type_for_kind("api"), Some("api"));
        assert_eq!(provider_type_for_kind("local"), Some("local"));
        assert_eq!(provider_type_for_kind("subprocess"), None);
    }

    #[test]
    fn filter_keeps_only_the_kind() {
        let rows = || vec![row("claude", "subprocess"), row("openai", "api"), row("ollama", "local")];
        let ids = |v: Vec<ProviderAuthStatusRow>| v.into_iter().map(|r| r.provider_id).collect::<Vec<_>>();
        assert_eq!(ids(filter_by_provider_type(rows(), Some("subprocess"))), vec!["claude"]);
        assert_eq!(ids(filter_by_provider_type(rows(), Some("local"))), vec!["ollama"]);
        assert_eq!(ids(filter_by_provider_type(rows(), None)).len(), 3);
    }

    #[test]
    fn gizzi_subprocess_detection_matches_row_typing() {
        let cli = json!({ "id": "x", "auth_type": "subprocess" });
        let cmd = json!({ "id": "y", "auth_type": "api_key", "subprocess_cmd": "y" });
        let api = json!({ "id": "z", "auth_type": "api_key" });
        assert!(is_gizzi_subprocess(&cli) && is_gizzi_subprocess(&cmd) && !is_gizzi_subprocess(&api));
        for p in [cli, cmd] {
            let r = auth_status_from_gizzi_provider(&p, &HashSet::new()).unwrap();
            assert_eq!(row_provider_type(&r), Some("subprocess"));
        }
    }

    #[test]
    fn cli_brains_come_from_the_shared_catalog() {
        // Sign-in metadata, binaries and models all read the one catalog.
        let (binary, meta) = subscription_provider("claude").expect("claude");
        assert_eq!(binary, "claude");
        assert_eq!(meta.id, "claude-cli");
        assert_eq!(meta.login, ["auth".to_string(), "login".to_string()]);
        assert_eq!(subscription_provider("agy").map(|(b, m)| (b, m.id)), Some(("agy", "antigravity")));
        assert!(subscription_provider("zai").is_some_and(|(_, m)| m.api_key_only));
        assert!(subscription_provider("nope").is_none());

        assert_eq!(cli_binary_for("gemini-cli"), Some("gemini"));
        assert_eq!(cli_binary_for("copilot"), Some("copilot"));
        assert_eq!(cli_binary_for("zai"), None);

        let ids: Vec<String> = available_model_catalog()
            .iter()
            .filter_map(|m| m.get("id").and_then(|v| v.as_str()).map(str::to_string))
            .collect();
        assert!(ids.contains(&"antigravity/gemini-3.8-flash-high".to_string()));
        assert!(ids.contains(&"claude-cli/claude-sonnet-5-5".to_string()));
        assert!(!ids.contains(&"claude-cli/claude-fable-5-1".to_string()), "retired ids aren't offered");
        assert!(ids.contains(&"codex-cli/gpt-5.6-luna".to_string()));
        assert!(ids.contains(&"aider/default".to_string()));
        assert!(!ids.iter().any(|id| id.starts_with("dsh/")), "unsupported CLIs aren't offered as brains");
    }

    #[test]
    fn remote_sign_in_prefers_device_codes() {
        let (_, codex) = subscription_provider("codex-cli").unwrap();
        assert_eq!(login_argv("codex-cli", codex.login, true).argv, vec!["login", "--device-auth"]);
        assert_eq!(login_argv("codex-cli", codex.login, false).argv, vec!["login"]);
        assert!(login_argv("codex-cli", codex.login, true).hint.is_some(), "codex keeps its device-code hint");
        let (_, grok) = subscription_provider("grok").unwrap();
        assert_eq!(login_argv("grok", grok.login, true).argv, vec!["login", "--device-auth"]);
        let (_, copilot) = subscription_provider("copilot").unwrap();
        assert_eq!(login_argv("copilot", copilot.login, true).argv, vec!["login", "--device-code"]);
        // Env-driven headless sign-in applies only when remote.
        let (_, qoder) = subscription_provider("qodercli").unwrap();
        assert_eq!(login_argv("qodercli", qoder.login, true).env, vec![("NO_BROWSER", std::ffi::OsStr::new("1"))]);
        assert!(login_argv("qodercli", qoder.login, false).env.is_empty());
        // Cline and Kilo sign in by device code everywhere, so `login` is enough.
        let (_, cline) = subscription_provider("cline").unwrap();
        assert_eq!(login_argv("cline", cline.login, true).argv, vec!["auth", "cline"]);
        let (_, kilo) = subscription_provider("kilo").unwrap();
        assert_eq!(login_argv("kilo", kilo.login, true).argv, vec!["auth", "login", "-p", "kilo"]);
    }

    #[test]
    fn custom_tools_become_subprocess_rows() {
        let tool = crate::cli_catalog::CustomTool {
            id: "custom-x-123456".into(),
            user_id: "u".into(),
            name: "X".into(),
            command: "/definitely/not/here/x".into(),
            prompt_args: vec!["{prompt}".into()],
            model_args: vec![],
            version_args: vec![],
            auth_check_args: vec![],
            install_command: None,
            homepage: None,
        };
        let rows = custom_provider_rows(&[tool]);
        assert_eq!(rows[0].provider_type, "subprocess");
        assert_eq!(rows[0].status, "offline");
        assert_eq!(auth_status_live_from_row(&rows[0]).status, "not_installed");
    }
}
