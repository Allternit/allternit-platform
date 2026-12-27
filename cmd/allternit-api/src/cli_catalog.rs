//! The one list of coding CLIs Allternit supports, plus the ones a user adds.
//!
//! - **Catalog**: `cmd/gizzi-code/src/runtime/providers/discovery/cli-catalog.json`
//!   is the single source of truth. gizzi's subprocess discovery builds its
//!   brains from it, and this runtime builds the CLI provider rows, sign-in
//!   metadata and catalog endpoint from the same file (embedded below). A tool
//!   the Factory harness installs points at its `harness.json` key, so the
//!   version pin and licence live in one place; other tools carry their own
//!   pinned install recipe here.
//! - **Custom tools** (`POST /api/v1/cli-tools/custom`): stored per user in
//!   `custom_cli_tools` and mirrored to `<harness home>/custom-clis.json`,
//!   which gizzi's subprocess discovery reads like the catalog, so a custom
//!   tool runs as a brain through the same channel. Every command is argv —
//!   a bare program name or absolute path plus an array of arguments; the
//!   prompt is exactly one argv element; nothing goes through a shell.

use std::path::PathBuf;
use std::sync::Arc;

use axum::{
    extract::{Path, State},
    http::{header, HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{delete, get, post},
    Json, Router,
};
use once_cell::sync::Lazy;
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use crate::auth::get_user;
use crate::AppState;

pub fn router() -> Router<Arc<AppState>> {
    Router::new()
        .route("/cli-tools/catalog", get(get_catalog))
        .route("/cli-tools/custom", post(create_custom))
        .route("/cli-tools/custom/:custom_id", delete(delete_custom))
        // POST/GET/DELETE /api/v1/runtimes/:id/live (owner only).
        .merge(crate::runtime_live::router())
}

/// `GET /api/v1/runtimes`: the runtime registry. Public (no sign-in), so it
/// is mounted on the public router in `main.rs`, outside `auth_middleware`.
/// The handler checks owner auth itself before it adds `installed`.
pub fn runtimes_public_router() -> Router<Arc<AppState>> {
    Router::new().route("/api/v1/runtimes", get(get_runtimes))
}

// ─── Catalog ─────────────────────────────────────────────────────────────────

const CATALOG_JSON: &str =
    include_str!("../../gizzi-code/src/runtime/providers/discovery/cli-catalog.json");

#[derive(Debug, Clone, Deserialize)]
pub(crate) struct CatalogModel {
    pub id: String,
    /// Display name ("Claude Sonnet 5.5"); absent for `default` placeholders.
    #[serde(default)]
    pub name: Option<String>,
    /// The tool's default model (at most one per tool; catalog v2).
    #[serde(default)]
    pub default: bool,
    /// Context window in tokens (picker catalog).
    #[serde(default)]
    pub context: Option<u64>,
    /// Max output tokens (picker catalog).
    #[serde(default)]
    pub output: Option<u64>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Headless {
    pub args: Vec<String>,
    #[serde(default)]
    pub model_args: Vec<String>,
}

/// Where a CLI keeps its sign-in: any listed file under `$HOME` or env var.
#[derive(Debug, Clone, Default, Deserialize)]
pub(crate) struct AuthCheck {
    #[serde(default)]
    pub files: Vec<Vec<String>>,
    #[serde(default)]
    pub env: Vec<String>,
}

/// `{harness}` = the Factory installs it (pin + licence in harness.json);
/// otherwise `{method: npm|uv|brew|script, package|url, pinnedVersion}`.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct InstallRecipe {
    #[serde(default)]
    pub harness: Option<String>,
    #[serde(default)]
    pub method: Option<String>,
    #[serde(default)]
    pub package: Option<String>,
    #[serde(default)]
    pub pinned_version: Option<String>,
    #[serde(default)]
    pub url: Option<String>,
    /// brew: a cask, not a formula.
    #[serde(default)]
    pub cask: bool,
    /// Extra installer flags before the package (`--python 3.12` for uv).
    #[serde(default)]
    pub extra_args: Vec<String>,
}

/// The catalog's `account` block. `homeEnvCandidate` and `usage` are gizzi's.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct AccountRules {
    /// `verified` (a separate sign-in folder was proved to work) |
    /// `unverified` | `none`.
    pub isolation: String,
    /// The sign-in file(s), as paths under the account's folder.
    pub login_file: Vec<String>,
    /// Env vars removed when the CLI runs on a chosen account: an API key in
    /// the environment would win over the account's sign-in.
    pub clear_env: Vec<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CliTool {
    pub id: String,
    #[serde(default)]
    pub aliases: Vec<String>,
    pub name: String,
    pub vendor: String,
    #[serde(default)]
    pub homepage: Option<String>,
    #[serde(default)]
    pub logo: Option<String>,
    pub bin: String,
    /// `builtin` (gizzi has a protocol adapter), `text` (one-shot argv from
    /// `headless`), or `unsupported` (listed, not runnable as a brain yet).
    pub adapter: String,
    #[serde(default)]
    pub headless: Option<Headless>,
    /// In the vendor's order (best/newest first).
    #[serde(default)]
    pub models: Vec<CatalogModel>,
    /// Lower = preferred as the automatic default CLI brain (mirrors Desktop's
    /// `CLI_DEFAULT_ORDER`). Absent = never picked automatically.
    #[serde(default)]
    pub default_rank: Option<u32>,
    /// Old model id → current id, so saved choices keep working.
    #[serde(default)]
    pub retired: std::collections::BTreeMap<String, String>,
    /// `subscription` | `api_key` | `none`.
    pub sign_in: String,
    #[serde(default)]
    pub login: Vec<String>,
    /// Headless / device-code sign-in argv for a remote computer (no browser on
    /// the machine running the CLI). Absent = `login` is used everywhere.
    #[serde(default)]
    pub login_remote: Vec<String>,
    /// Shown beside the remote sign-in (e.g. a vendor setting to turn on first).
    #[serde(default)]
    pub login_remote_hint: Option<String>,
    /// Env set on the remote sign-in only, for CLIs that go headless by env
    /// (`NO_BROWSER=1`, `NO_OPEN_BROWSER=1`) rather than by a flag.
    #[serde(default)]
    pub login_remote_env: std::collections::BTreeMap<String, String>,
    #[serde(default)]
    pub sign_in_page: Option<String>,
    #[serde(default)]
    pub auth: Option<AuthCheck>,
    /// Env var that points the CLI at its own config/sign-in dir, which is how
    /// a second account gets its own sign-in (`CLAUDE_CONFIG_DIR`, `CODEX_HOME`).
    /// Absent = the CLI stays single-account.
    #[serde(default)]
    pub account_home_env: Option<String>,
    /// How a second sign-in works (catalog v4). Absent in an older catalog,
    /// where `account_home_env` alone marks a multi-account CLI.
    #[serde(default)]
    pub account: Option<AccountRules>,
    #[serde(default)]
    pub install: Option<InstallRecipe>,
    #[serde(default)]
    pub license: Option<String>,
    #[serde(default)]
    pub terms_url: Option<String>,
}

impl CliTool {
    /// The env var that puts this CLI on another account's folder, only when
    /// separate folders are proved to work. `None` = one account.
    pub fn account_env(&self) -> Option<&str> {
        let verified = self.account.as_ref().is_none_or(|a| a.isolation == "verified");
        self.account_home_env.as_deref().filter(|_| verified)
    }

    pub fn login_files(&self) -> &[String] {
        self.account.as_ref().map(|a| a.login_file.as_slice()).unwrap_or_default()
    }

    pub fn clear_env(&self) -> &[String] {
        self.account.as_ref().map(|a| a.clear_env.as_slice()).unwrap_or_default()
    }

    /// The CLI's default model: the one flagged `default`, else the first in
    /// vendor order, else "default" (a tool that lists none).
    pub fn default_model(&self) -> &str {
        self.models
            .iter()
            .find(|m| m.default)
            .or_else(|| self.models.first())
            .map(|m| m.id.as_str())
            .unwrap_or("default")
    }

    pub fn model_ids(&self) -> Vec<&str> {
        self.models.iter().map(|m| m.id.as_str()).collect()
    }

    /// The current id for `model_id`: its `retired` replacement when it was
    /// renamed, else `model_id` unchanged. Saved choices keep working.
    pub fn current_model_id<'a>(&'a self, model_id: &'a str) -> &'a str {
        self.retired.get(model_id).map(String::as_str).unwrap_or(model_id)
    }

    /// `model_id`'s position in vendor order (0 = best/newest), after mapping
    /// a retired id to its replacement. `None` when the catalog doesn't list it.
    pub fn model_rank(&self, model_id: &str) -> Option<usize> {
        let id = self.current_model_id(model_id);
        self.models.iter().position(|m| m.id == id)
    }

    /// Whether `model_id` (after retired-id mapping) is this tool's default.
    pub fn is_default_model(&self, model_id: &str) -> bool {
        let id = self.current_model_id(model_id);
        self.models.iter().any(|m| m.default && m.id == id)
    }
}

#[derive(Deserialize)]
struct Catalog {
    tools: Vec<CliTool>,
}

fn parse_catalog(text: &str) -> Vec<CliTool> {
    serde_json::from_str::<Catalog>(text)
        .map(|c| c.tools)
        .unwrap_or_default()
}

static CATALOG: Lazy<Vec<CliTool>> = Lazy::new(|| parse_catalog(CATALOG_JSON));

/// Every supported CLI, in catalog order.
pub(crate) fn tools() -> &'static [CliTool] {
    &CATALOG
}

/// A catalog CLI by provider id or alias (`claude` → `claude-cli`).
pub(crate) fn find(id: &str) -> Option<&'static CliTool> {
    CATALOG
        .iter()
        .find(|t| t.id == id || t.aliases.iter().any(|a| a == id))
}

// ─── Runtime registry (catalog v3 `runtimes[]`) ───────────────────────────────
//
// Contract: CONTRACT-harness-bots-2.md, "Registry entry". The typed fields are
// the ones the server reads (ids, aliases, adapter kind, legacy ids); the rest
// stay `Value` so look tokens and any field added later pass through as-is.

#[derive(Debug, Clone, Deserialize, Serialize)]
pub(crate) struct RuntimeAdapter {
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub argv: Option<Vec<String>>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

#[derive(Debug, Clone, Default, Deserialize, Serialize)]
pub(crate) struct RuntimeLegacy {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub harness: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub uhp: Option<Vec<String>>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

#[derive(Debug, Clone, Default, Deserialize, Serialize)]
pub(crate) struct RuntimeTerminal {
    #[serde(default)]
    pub argv: Vec<String>,
    /// `null` = the CLI cannot resume by id.
    #[serde(default)]
    pub resume: Option<Vec<String>>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RuntimeEntry {
    pub id: String,
    pub name: String,
    pub vendor: String,
    pub category: String,
    /// The `tools[].id` this runtime runs; null for the native Allternit runtime.
    #[serde(default)]
    pub tool: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub aliases: Option<Vec<String>>,
    pub adapter: RuntimeAdapter,
    /// `"any"` or a list of provider ids.
    pub brains: Value,
    #[serde(default)]
    pub access: Vec<String>,
    /// Subscription providers (`claude`, `chatgpt`, `kimi`, `gemini`,
    /// `copilot`) whose plan this runtime may use (`bot_brain::allowed`).
    #[serde(default)]
    pub plans: Vec<String>,
    #[serde(default)]
    pub more: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<Value>,
    pub system_layer: Value,
    /// Look tokens (data only). Never read by the server; served unchanged.
    pub look: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub live_ui: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub legacy: Option<RuntimeLegacy>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub docs: Option<String>,
    /// How a card connects (`kind`, `launch`, `channel`, `note`). Optional until the catalog has it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub connect: Option<Value>,
    /// `{argv, resume}`: the real CLI and its resume command (`{id}` slot).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub terminal: Option<RuntimeTerminal>,
    /// `{has, name, platforms, source, checked}`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub desktop_app: Option<Value>,
    /// Fields this server does not know yet, kept so they reach clients.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl RuntimeEntry {
    pub(crate) fn legacy_harness(&self) -> Option<&str> {
        self.legacy.as_ref().and_then(|l| l.harness.as_deref())
    }

    pub(crate) fn legacy_uhp(&self) -> &[String] {
        self.legacy
            .as_ref()
            .and_then(|l| l.uhp.as_deref())
            .unwrap_or(&[])
    }
}

/// The parsed v3 registry: `{version, runtimes, choices}`.
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
pub(crate) struct RuntimeRegistry {
    pub version: u32,
    #[serde(default)]
    pub runtimes: Vec<RuntimeEntry>,
    /// `choices[]` (cloud, plan:<p>, cli:<runtime>) passed through as-is.
    #[serde(default)]
    pub choices: Vec<Value>,
}

impl RuntimeRegistry {
    /// A runtime by id or alias, case-insensitive (id match wins), like
    /// `getRuntime` in gizzi's `runtime-registry.ts`.
    pub(crate) fn get(&self, id_or_alias: &str) -> Option<&RuntimeEntry> {
        if id_or_alias.is_empty() {
            return None;
        }
        let key = id_or_alias.to_lowercase();
        self.runtimes
            .iter()
            .find(|r| r.id.to_lowercase() == key)
            .or_else(|| {
                self.runtimes.iter().find(|r| {
                    r.aliases
                        .as_deref()
                        .unwrap_or(&[])
                        .iter()
                        .any(|a| a.to_lowercase() == key)
                })
            })
    }
}

pub(crate) fn parse_runtime_registry(text: &str) -> RuntimeRegistry {
    match serde_json::from_str::<RuntimeRegistry>(text) {
        Ok(registry) => registry,
        Err(error) => {
            tracing::warn!(%error, "cli-catalog.json runtimes[] did not parse");
            RuntimeRegistry::default()
        }
    }
}

static RUNTIME_REGISTRY: Lazy<RuntimeRegistry> = Lazy::new(|| parse_runtime_registry(CATALOG_JSON));

/// The runtime registry embedded in this binary.
pub(crate) fn runtime_registry() -> &'static RuntimeRegistry {
    &RUNTIME_REGISTRY
}

/// `{version, runtimes, choices}` as served, built once. Byte-identical on
/// allternit-api and cloud-api because both serialize the same structs' shape
/// from the same file.
static RUNTIMES_BODY: Lazy<Value> = Lazy::new(|| {
    let registry = runtime_registry();
    json!({ "version": registry.version, "runtimes": registry.runtimes, "choices": registry.choices })
});

/// Strong ETag: the first 16 bytes of SHA-256 over the embedded catalog JSON,
/// so it changes exactly when the file changes (same value on cloud-api).
static RUNTIMES_ETAG: Lazy<String> = Lazy::new(|| runtimes_etag(CATALOG_JSON));

pub(crate) fn runtimes_etag(catalog_json: &str) -> String {
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(catalog_json.as_bytes());
    format!("\"rt-{}\"", hex::encode(&digest[..16]))
}

/// True when an `If-None-Match` header names `etag` (or is `*`).
pub(crate) fn etag_matches(headers: &HeaderMap, etag: &str) -> bool {
    headers
        .get_all(header::IF_NONE_MATCH)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(','))
        .map(|v| v.trim().trim_start_matches("W/"))
        .any(|v| v == "*" || v == etag)
}

/// The caller owns this gateway: the runtime belongs to one person (Desktop
/// sidecar or self-hosted, the same test custom tools use) and the request
/// proves it — the Desktop spawn secret, this Mac's own paired device token
/// (what Electron main stamps on every renderer request), or a verified Clerk
/// session of the paired owner. See [`caller_is_owner_with`].
pub(crate) async fn caller_is_owner(state: &AppState, headers: &HeaderMap) -> bool {
    let secret = crate::relay_auth::process_secret();
    caller_is_owner_with(
        custom_tools_allowed(state),
        crate::auth::verify_desktop_access_token(headers, &state.config),
        headers,
        secret.as_ref(),
        // The same introspection the protected-route middleware uses
        // (auth.rs step 4): 5-minute cache first, then cloud-api, then the
        // last verified identity when the cloud is down. Fails closed.
        move |token: String| async move {
            crate::connector_routes::verify_runtime_device_token(state, &token)
                .await
                .ok()
                .map(|identity| identity.user_id)
        },
        move |token: String| async move {
            crate::auth::verify_token(&state.jwks, &token, &state.auth_config)
                .await
                .ok()
                .map(|user| user.user_id)
        },
    )
    .await
}

/// [`caller_is_owner`] with every outside input passed in, so each rule is
/// testable without process env or the network.
///
/// - `gateway_is_personal`: [`custom_tools_allowed`]. False on a shared cloud
///   gateway, which never has an owner.
/// - `spawn_secret_ok`: `auth::verify_desktop_access_token` (spawn secret only).
/// - `secret`: this runtime's pairing (`relay_auth::process_secret`).
/// - `verify_device`: a runtime-device token → the owner the cloud says it
///   belongs to. Called only for this Mac's own token.
/// - `verify_clerk`: a Clerk JWT → its subject.
///
/// The paired device token counts only when the request is not relayed (the
/// relay stamps the owner's token on guests' and other devices' requests),
/// it equals this runtime's own token (constant time), and the cloud says it
/// belongs to this runtime's paired owner. A Clerk session counts only for
/// the paired owner when one is known; an unpaired runtime (self-hosted
/// without pairing) keeps accepting any verified Clerk user, as before.
/// Identity headers (`x-allternit-user-id` …) are never read.
pub(crate) async fn caller_is_owner_with<D, DF, C, CF>(
    gateway_is_personal: bool,
    spawn_secret_ok: bool,
    headers: &HeaderMap,
    secret: &dyn crate::relay_auth::RelaySecret,
    verify_device: D,
    verify_clerk: C,
) -> bool
where
    D: FnOnce(String) -> DF,
    DF: std::future::Future<Output = Option<String>>,
    C: FnOnce(String) -> CF,
    CF: std::future::Future<Output = Option<String>>,
{
    if !gateway_is_personal {
        return false;
    }
    if spawn_secret_ok {
        return true;
    }
    if let Some(token) = crate::connector_routes::device_token_from_headers(headers) {
        if headers
            .get(crate::cowork_devices_routes::RELAYED_HEADER)
            .is_some()
        {
            return false;
        }
        let (Some(own), Some(owner)) = (secret.device_token(), secret.paired_owner()) else {
            return false;
        };
        if !crate::auth::constant_time_eq(token, &own) {
            return false;
        }
        return verify_device(token.to_string()).await.as_deref() == Some(owner.as_str());
    }
    let Some(token) = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
    else {
        return false;
    };
    let Some(subject) = verify_clerk(token.to_string()).await else {
        return false;
    };
    match secret.paired_owner() {
        Some(owner) => subject == owner,
        None => true,
    }
}

/// `installed: {id: {installed, signedIn, version}}` from the same CLI
/// detection the provider rows and `/cli-tools/catalog` use
/// (`provider_routes::cli_status_by_id`). That detection reads no version, so
/// `version` is null here; [`installed_map_with_versions`] fills it.
pub(crate) fn installed_map(status: &std::collections::HashMap<String, (bool, bool)>) -> Value {
    installed_map_with_versions(status, &std::collections::HashMap::new())
}

/// [`installed_map`] with `version` from `provider_routes::cli_versions_by_id`
/// (tool id -> version); null for a runtime whose tool has none.
pub(crate) fn installed_map_with_versions(
    status: &std::collections::HashMap<String, (bool, bool)>,
    versions: &std::collections::HashMap<String, String>,
) -> Value {
    let mut out = Map::new();
    for runtime in &runtime_registry().runtimes {
        let (installed, signed_in) = runtime_install_state(runtime, status);
        let version = runtime
            .tool
            .as_deref()
            .and_then(|t| versions.get(t))
            .map_or(Value::Null, |v| Value::String(v.clone()));
        out.insert(
            runtime.id.clone(),
            json!({ "installed": installed, "signedIn": signed_in, "version": version }),
        );
    }
    Value::Object(out)
}

/// `(installed, signedIn)` for one runtime from [`owner_cli_status`]. The
/// native runtime ships with Allternit and its caller is signed in; a CLI
/// counts as signed in only when it is installed.
pub(crate) fn runtime_install_state(
    runtime: &RuntimeEntry,
    status: &std::collections::HashMap<String, (bool, bool)>,
) -> (bool, bool) {
    match runtime.tool.as_deref() {
        None => (true, true),
        Some(tool) => {
            let (installed, signed_in) = status.get(tool).copied().unwrap_or((false, false));
            (installed, installed && signed_in)
        }
    }
}

/// This computer's CLI detection by tool id: `(installed, signed in)`, the
/// same rows `/cli-tools/catalog` and the provider list use.
pub(crate) async fn owner_cli_status() -> std::collections::HashMap<String, (bool, bool)> {
    let connected = crate::gizzi_provider_auth::connected_provider_ids().await;
    tokio::task::spawn_blocking(move || crate::provider_routes::cli_status_by_id(&connected))
        .await
        .unwrap_or_default()
}

async fn get_runtimes(State(state): State<Arc<AppState>>, headers: HeaderMap) -> Response {
    let vary = (header::VARY, "Authorization, x-allternit-desktop-access-token");
    if caller_is_owner(&state, &headers).await {
        // Per-machine and per-owner: never a shared cache, never a 304.
        let status = owner_cli_status().await;
        let probe = status.clone();
        let versions = tokio::task::spawn_blocking(move || crate::provider_routes::cli_versions_by_id(&probe))
            .await
            .unwrap_or_default();
        let mut body = RUNTIMES_BODY.clone();
        body["installed"] = installed_map_with_versions(&status, &versions);
        return (
            [(header::CACHE_CONTROL, "private, no-cache"), vary],
            Json(body),
        )
            .into_response();
    }
    let etag = RUNTIMES_ETAG.as_str();
    if etag_matches(&headers, etag) {
        return (
            StatusCode::NOT_MODIFIED,
            [
                (header::ETAG, etag),
                (header::CACHE_CONTROL, "public, max-age=3600"),
                vary,
            ],
        )
            .into_response();
    }
    (
        [
            (header::ETAG, etag),
            (header::CACHE_CONTROL, "public, max-age=3600"),
            vary,
        ],
        Json(RUNTIMES_BODY.clone()),
    )
        .into_response()
}

pub(crate) fn license_requires_terms(license: &str) -> bool {
    !matches!(license, "apache" | "mit" | "bsd")
}

/// How this runtime installs a catalog CLI the Factory harness doesn't.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum DirectInstall {
    /// argv run as-is (npm into the harness prefix, uv/brew).
    Argv {
        program: String,
        args: Vec<String>,
        env: Vec<(String, String)>,
    },
    /// `curl -fsSL <url>` piped into `bash` (two processes, no shell string).
    Script { url: String },
}

pub(crate) fn direct_install(tool: &CliTool) -> Option<DirectInstall> {
    let recipe = tool.install.as_ref()?;
    if recipe.harness.is_some() {
        return None;
    }
    let root = allternit_factory_engine::registry::harness_root();
    let bin = allternit_factory_engine::registry::harness_bin_dir();
    match recipe.method.as_deref()? {
        "npm" => {
            let package = recipe.package.as_ref()?;
            let spec = match &recipe.pinned_version {
                Some(pin) => format!("{package}@{pin}"),
                None => package.clone(),
            };
            let mut args: Vec<String> = vec![
                "install".into(),
                "-g".into(),
                "--prefix".into(),
                root.display().to_string(),
                "--no-audit".into(),
                "--no-fund".into(),
            ];
            args.extend(recipe.extra_args.iter().cloned());
            args.push(spec);
            Some(DirectInstall::Argv {
                program: "npm".into(),
                args,
                env: Vec::new(),
            })
        }
        "uv" => {
            let package = recipe.package.as_ref()?;
            let spec = match &recipe.pinned_version {
                Some(pin) => format!("{package}=={pin}"),
                None => package.clone(),
            };
            let mut args: Vec<String> = vec!["tool".into(), "install".into(), "--force".into()];
            args.extend(recipe.extra_args.iter().cloned());
            args.push(spec);
            Some(DirectInstall::Argv {
                program: "uv".into(),
                args,
                env: vec![("UV_TOOL_BIN_DIR".into(), bin.display().to_string())],
            })
        }
        "brew" => {
            let mut args: Vec<String> = vec!["install".into()];
            if recipe.cask {
                args.push("--cask".into());
            }
            args.extend(recipe.extra_args.iter().cloned());
            args.push(recipe.package.clone()?);
            Some(DirectInstall::Argv {
                program: "brew".into(),
                args,
                env: Vec::new(),
            })
        }
        "script" => recipe
            .url
            .as_ref()
            .filter(|u| u.starts_with("https://"))
            .map(|url| DirectInstall::Script { url: url.clone() }),
        _ => None,
    }
}

fn direct_install_available(plan: &DirectInstall) -> bool {
    let on_path = |p: &str| crate::cli_tools::resolve_binary(p).is_some();
    match plan {
        DirectInstall::Argv { program, .. } => on_path(program),
        DirectInstall::Script { .. } => !cfg!(windows) && on_path("curl") && on_path("bash"),
    }
}

/// The install offer for a catalog CLI the harness doesn't install.
pub(crate) fn direct_install_json(tool: &CliTool) -> Value {
    let Some(plan) = direct_install(tool) else {
        return Value::Null;
    };
    let license = tool.license.clone().unwrap_or_else(|| "undeclared".into());
    json!({
        "available": direct_install_available(&plan),
        "requiresTerms": license_requires_terms(&license),
        "license": license,
        "termsUrl": tool.terms_url,
        "pin": tool.install.as_ref().and_then(|i| i.pinned_version.clone()),
    })
}

// ─── Custom tools ────────────────────────────────────────────────────────────

#[derive(Debug, Clone, PartialEq, Deserialize, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CustomTool {
    pub id: String,
    #[serde(default)]
    pub user_id: String,
    pub name: String,
    pub command: String,
    pub prompt_args: Vec<String>,
    #[serde(default)]
    pub model_args: Vec<String>,
    #[serde(default)]
    pub version_args: Vec<String>,
    #[serde(default)]
    pub auth_check_args: Vec<String>,
    #[serde(default)]
    pub install_command: Option<String>,
    #[serde(default)]
    pub homepage: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CustomToolBody {
    pub name: String,
    pub command: String,
    pub prompt_args: Vec<String>,
    #[serde(default)]
    pub model_args: Option<Vec<String>>,
    #[serde(default)]
    pub version_args: Option<Vec<String>>,
    #[serde(default)]
    pub auth_check_args: Option<Vec<String>>,
    #[serde(default)]
    pub install_command: Option<String>,
    #[serde(default)]
    pub homepage: Option<String>,
}

/// Characters a shell would treat specially. None of them may appear in a
/// custom command or install command (they never reach a shell, but a value
/// that needs them is not a plain program invocation).
const SHELL_META: &[char] = &[
    ';', '&', '|', '$', '`', '<', '>', '(', ')', '{', '}', '[', ']', '*', '?', '!', '~', '\'', '"',
    '\\', '#', '\n', '\r', '\t', '\0',
];

/// Package managers a custom tool's install command may run.
const INSTALL_PROGRAMS: &[&str] = &[
    "npm", "pnpm", "bun", "yarn", "brew", "pip", "pip3", "pipx", "uv", "cargo", "go", "gem",
];

fn valid_program(command: &str) -> bool {
    if command.is_empty()
        || command.len() > 512
        || command.contains(SHELL_META)
        || command.starts_with('-')
    {
        return false;
    }
    let absolute = std::path::Path::new(command).is_absolute();
    if absolute {
        // An absolute path: no parent-directory hops, no trailing slash.
        !command.split(['/', '\\']).any(|part| part == "..") && !command.ends_with('/')
    } else {
        command
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | '+'))
    }
}

fn valid_arg_list(args: &[String], max: usize) -> bool {
    args.len() <= max
        && args
            .iter()
            .all(|a| a.len() <= 512 && !a.contains(['\0', '\n', '\r']))
}

/// The argv of a custom tool's install command (`npm install -g foo@1.2`),
/// or why it can't run.
pub(crate) fn parse_install_command(cmd: &str) -> Result<Vec<String>, &'static str> {
    let cmd = cmd.trim();
    if cmd.is_empty() || cmd.len() > 512 {
        return Err("installCommand must be 1–512 characters");
    }
    if cmd.contains(SHELL_META) {
        return Err(
            "installCommand must be one plain command — no shell operators, quotes or variables",
        );
    }
    let argv: Vec<String> = cmd.split_whitespace().map(str::to_string).collect();
    if !INSTALL_PROGRAMS.contains(&argv[0].as_str()) {
        return Err("installCommand must run a package manager (npm, pnpm, bun, yarn, brew, pip, pip3, pipx, uv, cargo, go, gem)");
    }
    Ok(argv)
}

fn slug(name: &str) -> String {
    let mut out = String::new();
    for c in name.to_lowercase().chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c);
        } else if !out.ends_with('-') && !out.is_empty() {
            out.push('-');
        }
    }
    let out = out.trim_end_matches('-').to_string();
    out.chars()
        .take(32)
        .collect::<String>()
        .trim_end_matches('-')
        .to_string()
}

/// Check a request body and build the tool to store.
pub(crate) fn validate_custom(body: CustomToolBody, user_id: &str) -> Result<CustomTool, String> {
    let name = body.name.trim().to_string();
    if name.is_empty() || name.chars().count() > 60 || name.chars().any(char::is_control) {
        return Err("name must be 1–60 characters".into());
    }
    let command = body.command.trim().to_string();
    if !valid_program(&command) {
        return Err("command must be a program name (like `mytool`) or an absolute path, with no shell characters".into());
    }
    if body.prompt_args.is_empty() || !valid_arg_list(&body.prompt_args, 32) {
        return Err("promptArgs must be 1–32 arguments".into());
    }
    let prompt_slots = body
        .prompt_args
        .iter()
        .filter(|a| a.as_str() == "{prompt}")
        .count();
    let prompt_mentions = body
        .prompt_args
        .iter()
        .filter(|a| a.contains("{prompt}"))
        .count();
    if prompt_slots != 1 || prompt_mentions != 1 {
        return Err(
            "promptArgs must contain exactly one argument that is exactly \"{prompt}\"".into(),
        );
    }
    let model_args = body.model_args.unwrap_or_default();
    if !valid_arg_list(&model_args, 8)
        || model_args.iter().any(|a| a.contains("{prompt}"))
        || (!model_args.is_empty() && !model_args.iter().any(|a| a.contains("{model}")))
    {
        return Err(
            "modelArgs must be up to 8 arguments containing \"{model}\" (and not \"{prompt}\")"
                .into(),
        );
    }
    let version_args = body.version_args.unwrap_or_default();
    let auth_check_args = body.auth_check_args.unwrap_or_default();
    for (label, list) in [
        ("versionArgs", &version_args),
        ("authCheckArgs", &auth_check_args),
    ] {
        if !valid_arg_list(list, 8)
            || list
                .iter()
                .any(|a| a.contains("{prompt}") || a.contains("{model}"))
        {
            return Err(format!("{label} must be up to 8 plain arguments"));
        }
    }
    let install_command = body
        .install_command
        .map(|c| c.trim().to_string())
        .filter(|c| !c.is_empty());
    if let Some(cmd) = &install_command {
        parse_install_command(cmd).map_err(str::to_string)?;
    }
    let homepage = body
        .homepage
        .map(|h| h.trim().to_string())
        .filter(|h| !h.is_empty());
    if let Some(url) = &homepage {
        if !url.starts_with("https://") || url.len() > 300 || url.contains(char::is_whitespace) {
            return Err("homepage must be an https:// link".into());
        }
    }
    let base = match slug(&name) {
        s if s.is_empty() => "tool".to_string(),
        s => s,
    };
    let suffix: String = uuid::Uuid::new_v4()
        .simple()
        .to_string()
        .chars()
        .take(6)
        .collect();
    Ok(CustomTool {
        id: format!("custom-{base}-{suffix}"),
        user_id: user_id.to_string(),
        name,
        command,
        prompt_args: body.prompt_args,
        model_args,
        version_args,
        auth_check_args,
        install_command,
        homepage,
    })
}

fn json_list(list: &[String]) -> Option<String> {
    (!list.is_empty()).then(|| serde_json::to_string(list).unwrap_or_default())
}

fn parse_list(text: Option<String>) -> Vec<String> {
    text.and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

fn row_to_custom(row: &rusqlite::Row) -> rusqlite::Result<CustomTool> {
    Ok(CustomTool {
        id: row.get(0)?,
        user_id: row.get(1)?,
        name: row.get(2)?,
        command: row.get(3)?,
        prompt_args: parse_list(row.get(4)?),
        model_args: parse_list(row.get(5)?),
        version_args: parse_list(row.get(6)?),
        auth_check_args: parse_list(row.get(7)?),
        install_command: row.get(8)?,
        homepage: row.get(9)?,
    })
}

const CUSTOM_COLUMNS: &str =
    "id, user_id, name, command, prompt_args, model_args, version_args, auth_check_args, install_command, homepage";

pub(crate) fn insert_custom(conn: &Connection, tool: &CustomTool) -> rusqlite::Result<()> {
    conn.execute(
        &format!("INSERT INTO custom_cli_tools ({CUSTOM_COLUMNS}, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)"),
        params![
            tool.id,
            tool.user_id,
            tool.name,
            tool.command,
            serde_json::to_string(&tool.prompt_args).unwrap_or_default(),
            json_list(&tool.model_args),
            json_list(&tool.version_args),
            json_list(&tool.auth_check_args),
            tool.install_command,
            tool.homepage,
            chrono::Utc::now().to_rfc3339(),
        ],
    )?;
    Ok(())
}

/// The user's custom tools, oldest first; `None` = every user's (the mirror).
pub(crate) fn list_custom(
    conn: &Connection,
    user_id: Option<&str>,
) -> rusqlite::Result<Vec<CustomTool>> {
    let sql = match user_id {
        Some(_) => format!("SELECT {CUSTOM_COLUMNS} FROM custom_cli_tools WHERE user_id = ?1 ORDER BY created_at, id"),
        None => format!("SELECT {CUSTOM_COLUMNS} FROM custom_cli_tools ORDER BY created_at, id"),
    };
    let mut stmt = conn.prepare(&sql)?;
    let rows = match user_id {
        Some(user) => stmt
            .query_map(params![user], row_to_custom)?
            .collect::<Result<Vec<_>, _>>()?,
        None => stmt
            .query_map([], row_to_custom)?
            .collect::<Result<Vec<_>, _>>()?,
    };
    Ok(rows)
}

pub(crate) fn get_custom(
    conn: &Connection,
    user_id: &str,
    id: &str,
) -> rusqlite::Result<Option<CustomTool>> {
    conn.query_row(
        &format!("SELECT {CUSTOM_COLUMNS} FROM custom_cli_tools WHERE user_id = ?1 AND id = ?2"),
        params![user_id, id],
        row_to_custom,
    )
    .optional()
}

pub(crate) fn delete_custom_row(
    conn: &Connection,
    user_id: &str,
    id: &str,
) -> rusqlite::Result<bool> {
    Ok(conn.execute(
        "DELETE FROM custom_cli_tools WHERE user_id = ?1 AND id = ?2",
        params![user_id, id],
    )? > 0)
}

/// `<harness home>/custom-clis.json`, which gizzi's subprocess discovery reads
/// (`customCliFile()` in subprocess.ts).
pub(crate) fn mirror_path() -> PathBuf {
    allternit_factory_engine::registry::harness_root().join("custom-clis.json")
}

/// The mirror's JSON: catalog-shaped entries gizzi turns into brains.
pub(crate) fn mirror_json(tools: &[CustomTool]) -> Value {
    json!({
        "version": 1,
        "tools": tools.iter().map(|t| json!({
            "id": t.id,
            "userId": t.user_id,
            "name": t.name,
            "vendor": "Custom",
            "bin": t.command,
            "adapter": "text",
            "custom": true,
            "headless": {"args": t.prompt_args, "modelArgs": t.model_args},
            "verifyArgs": t.version_args,
            "signIn": "none",
        })).collect::<Vec<_>>(),
    })
}

/// Rewrite the mirror from the store (every user's tools on this runtime).
pub(crate) fn write_mirror(conn: &Connection) -> std::io::Result<()> {
    let tools = list_custom(conn, None).map_err(std::io::Error::other)?;
    let path = mirror_path();
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("json.tmp");
    std::fs::write(
        &tmp,
        serde_json::to_vec_pretty(&mirror_json(&tools)).unwrap_or_default(),
    )?;
    std::fs::rename(&tmp, &path)
}

/// A custom tool from the mirror (for status rows that have no DB handle).
pub(crate) fn mirrored_custom(user_id: Option<&str>) -> Vec<CustomTool> {
    let Ok(text) = std::fs::read_to_string(mirror_path()) else {
        return Vec::new();
    };
    let Ok(value) = serde_json::from_str::<Value>(&text) else {
        return Vec::new();
    };
    value
        .get("tools")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|t| {
            let list = |v: Option<&Value>| -> Vec<String> {
                v.and_then(Value::as_array)
                    .map(|a| {
                        a.iter()
                            .filter_map(|s| s.as_str().map(str::to_string))
                            .collect()
                    })
                    .unwrap_or_default()
            };
            Some(CustomTool {
                id: t.get("id")?.as_str()?.to_string(),
                user_id: t
                    .get("userId")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string(),
                name: t.get("name")?.as_str()?.to_string(),
                command: t.get("bin")?.as_str()?.to_string(),
                prompt_args: list(t.get("headless").and_then(|h| h.get("args"))),
                model_args: list(t.get("headless").and_then(|h| h.get("modelArgs"))),
                version_args: list(t.get("verifyArgs")),
                auth_check_args: Vec::new(),
                install_command: None,
                homepage: None,
            })
        })
        .filter(|t| user_id.map_or(true, |u| t.user_id == u))
        .collect()
}

/// A custom tool's executable, if present on this computer.
pub(crate) fn resolve_custom(tool: &CustomTool) -> Option<PathBuf> {
    let path = std::path::Path::new(&tool.command);
    if path.is_absolute() {
        return path.is_file().then(|| path.to_path_buf());
    }
    crate::cli_tools::resolve_binary(&tool.command)
}

/// Signed in, by the tool's own check (exit 0); without one, an installed
/// custom tool is taken as ready — the user brought it configured.
pub(crate) fn custom_authenticated(tool: &CustomTool, path: &std::path::Path) -> bool {
    if tool.auth_check_args.is_empty() {
        return true;
    }
    run_quiet(path, &tool.auth_check_args)
}

fn run_quiet(path: &std::path::Path, args: &[String]) -> bool {
    let child = std::process::Command::new(path)
        .args(args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn();
    let Ok(mut child) = child else { return false };
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return status.success(),
            Ok(None) if std::time::Instant::now() < deadline => {
                std::thread::sleep(std::time::Duration::from_millis(50))
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return false;
            }
        }
    }
}

pub(crate) fn custom_install_json(tool: &CustomTool) -> Value {
    let Some(cmd) = &tool.install_command else {
        return Value::Null;
    };
    let available = parse_install_command(cmd)
        .ok()
        .is_some_and(|argv| crate::cli_tools::resolve_binary(&argv[0]).is_some());
    json!({
        "available": available,
        "requiresTerms": true,
        "license": "custom",
        "termsUrl": tool.homepage,
        "pin": Value::Null,
    })
}

// ─── Endpoint rows ───────────────────────────────────────────────────────────

fn catalog_row(tool: &CliTool, installed: bool, authenticated: bool) -> Value {
    let status = match (installed, authenticated) {
        (false, _) => "not_installed",
        (true, true) => "ok",
        (true, false) => "missing",
    };
    let install = crate::cli_tools::install_json(&tool.id, &tool.bin);
    json!({
        "id": tool.id,
        "name": tool.name,
        "vendor": tool.vendor,
        "homepage": tool.homepage,
        "logo": tool.logo,
        "installed": installed,
        "authenticated": installed && authenticated,
        "status": status,
        "install": install,
        "signIn": tool.sign_in,
        "custom": false,
        "runnable": tool.adapter != "unsupported",
        "defaultRank": tool.default_rank,
        "defaultModel": tool.default_model(),
        "retired": tool.retired,
    })
}

pub(crate) fn custom_row(tool: &CustomTool) -> Value {
    let path = resolve_custom(tool);
    let installed = path.is_some();
    let authenticated = path
        .as_deref()
        .is_some_and(|p| custom_authenticated(tool, p));
    let status = match (installed, authenticated, tool.auth_check_args.is_empty()) {
        (false, ..) => "not_installed",
        (true, true, true) => "unknown",
        (true, true, false) => "ok",
        (true, false, _) => "missing",
    };
    json!({
        "id": tool.id,
        "name": tool.name,
        "vendor": "Custom",
        "homepage": tool.homepage,
        "logo": Value::Null,
        "installed": installed,
        "authenticated": authenticated,
        "status": status,
        "install": custom_install_json(tool),
        "signIn": "none",
        "custom": true,
        "runnable": true,
        "command": tool.command,
        "promptArgs": tool.prompt_args,
        "modelArgs": tool.model_args,
    })
}

fn json_error(status: StatusCode, error: &str, message: impl Into<String>) -> Response {
    (
        status,
        Json(json!({"error": error, "message": message.into()})),
    )
        .into_response()
}

/// Custom tools run an arbitrary program on this machine, so they are offered
/// only where the runtime belongs to one person: the Desktop sidecar (it has a
/// desktop access token) or a self-hosted install. A shared hosted API never
/// accepts or runs them.
pub(crate) fn custom_tools_allowed(state: &AppState) -> bool {
    state.config.desktop_access_token().is_some() || state.config.self_hosted()
}

async fn get_catalog(State(state): State<Arc<AppState>>, headers: HeaderMap) -> Response {
    let Some(user) = get_user(&headers) else {
        return json_error(StatusCode::UNAUTHORIZED, "Unauthorized", "Sign in first");
    };
    let connected = crate::gizzi_provider_auth::connected_provider_ids().await;
    let custom_allowed = custom_tools_allowed(&state);
    let db = state.db.clone();
    let result = tokio::task::spawn_blocking(move || -> Result<Vec<Value>, String> {
        let rows = crate::provider_routes::cli_status_by_id(&connected);
        let mut tools: Vec<Value> = tools()
            .iter()
            .map(|tool| {
                let (installed, authed) = rows
                    .get(tool.id.as_str())
                    .copied()
                    .unwrap_or((false, false));
                catalog_row(tool, installed, authed)
            })
            .collect();
        if custom_allowed {
            let conn = db.connect().map_err(|e| e.to_string())?;
            let custom = list_custom(&conn, Some(&user.user_id)).map_err(|e| e.to_string())?;
            // Keep gizzi's copy current (a lost or stale mirror heals here).
            if let Err(error) = write_mirror(&conn) {
                tracing::warn!(%error, "could not write the custom CLI mirror");
            }
            tools.extend(custom.iter().map(custom_row));
        }
        Ok(tools)
    })
    .await;
    match result {
        Ok(Ok(tools)) => Json(json!({ "tools": tools, "customAllowed": custom_allowed })).into_response(),
        Ok(Err(error)) => json_error(StatusCode::INTERNAL_SERVER_ERROR, "store_error", error),
        Err(error) => json_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "store_error",
            error.to_string(),
        ),
    }
}

async fn create_custom(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    body: Result<Json<CustomToolBody>, axum::extract::rejection::JsonRejection>,
) -> Response {
    let Some(user) = get_user(&headers) else {
        return json_error(StatusCode::UNAUTHORIZED, "Unauthorized", "Sign in first");
    };
    if !custom_tools_allowed(&state) {
        return json_error(
            StatusCode::FORBIDDEN,
            "custom_tools_disabled",
            "Custom coding tools can only be added on your own computer.",
        );
    }
    let Ok(Json(body)) = body else {
        return json_error(
            StatusCode::BAD_REQUEST,
            "invalid_body",
            "Expected {name, command, promptArgs[]}",
        );
    };
    let tool = match validate_custom(body, &user.user_id) {
        Ok(tool) => tool,
        Err(message) => return json_error(StatusCode::BAD_REQUEST, "invalid_tool", message),
    };
    // A custom tool can't take a catalog CLI's place.
    if find(&tool.command).is_some() || tools().iter().any(|t| t.bin == tool.command) {
        return json_error(
            StatusCode::CONFLICT,
            "already_supported",
            format!(
                "{} is already in the list — use it from there",
                tool.command
            ),
        );
    }
    let db = state.db.clone();
    let result = tokio::task::spawn_blocking(move || -> Result<Value, String> {
        let conn = db.connect().map_err(|e| e.to_string())?;
        let existing = list_custom(&conn, Some(&tool.user_id)).map_err(|e| e.to_string())?;
        if existing.len() >= 50 {
            return Err("limit".into());
        }
        insert_custom(&conn, &tool).map_err(|e| e.to_string())?;
        write_mirror(&conn).map_err(|e| e.to_string())?;
        Ok(custom_row(&tool))
    })
    .await;
    match result {
        Ok(Ok(row)) => {
            crate::cli_tools::reload_gizzi().await;
            (StatusCode::CREATED, Json(json!({ "tool": row }))).into_response()
        }
        Ok(Err(e)) if e == "limit" => json_error(
            StatusCode::CONFLICT,
            "too_many_tools",
            "Up to 50 custom tools",
        ),
        Ok(Err(error)) => json_error(StatusCode::INTERNAL_SERVER_ERROR, "store_error", error),
        Err(error) => json_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "store_error",
            error.to_string(),
        ),
    }
}

async fn delete_custom(
    State(state): State<Arc<AppState>>,
    Path(custom_id): Path<String>,
    headers: HeaderMap,
) -> Response {
    let Some(user) = get_user(&headers) else {
        return json_error(StatusCode::UNAUTHORIZED, "Unauthorized", "Sign in first");
    };
    let db = state.db.clone();
    let result = tokio::task::spawn_blocking(move || -> Result<bool, String> {
        let conn = db.connect().map_err(|e| e.to_string())?;
        let removed =
            delete_custom_row(&conn, &user.user_id, &custom_id).map_err(|e| e.to_string())?;
        if removed {
            write_mirror(&conn).map_err(|e| e.to_string())?;
        }
        Ok(removed)
    })
    .await;
    match result {
        Ok(Ok(true)) => {
            crate::cli_tools::reload_gizzi().await;
            Json(json!({ "ok": true })).into_response()
        }
        Ok(Ok(false)) => json_error(StatusCode::NOT_FOUND, "not_found", "No such custom tool"),
        Ok(Err(error)) => json_error(StatusCode::INTERNAL_SERVER_ERROR, "store_error", error),
        Err(error) => json_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "store_error",
            error.to_string(),
        ),
    }
}

/// A user's custom tool by id, for the install endpoint.
pub(crate) fn load_custom(state: &AppState, user_id: &str, id: &str) -> Option<CustomTool> {
    let conn = state.db.connect().ok()?;
    get_custom(&conn, user_id, id).ok().flatten()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn body(command: &str, prompt_args: &[&str]) -> CustomToolBody {
        CustomToolBody {
            name: "My Tool".into(),
            command: command.into(),
            prompt_args: prompt_args.iter().map(|s| s.to_string()).collect(),
            ..Default::default()
        }
    }

    #[test]
    fn cli_catalog_terminal_resume_matches_harness_table() {
        use allternit_factory_engine::agents::harness_table::{harness_for_runtime, move_argv};
        let mut checked = 0;
        for rt in &runtime_registry().runtimes {
            let Some(term) = rt.terminal.as_ref() else { continue };
            let Some(h) = harness_for_runtime(&rt.id) else { continue };
            let want = move_argv(h.id, "SID", &[]).map(|v| {
                v.into_iter().map(|a| if a == "SID" { "{id}".to_string() } else { a }).collect::<Vec<_>>()
            });
            assert_eq!(term.resume, want, "{}: catalog terminal.resume differs from harness_table move_argv", rt.id);
            checked += 1;
        }
        eprintln!("cli_catalog terminal.resume checked for {checked} runtimes");
    }

    #[test]
    fn cli_catalog_version_line_parses() {
        use crate::provider_routes::parse_version_line;
        assert_eq!(parse_version_line("2.1.4 (Claude Code)").as_deref(), Some("2.1.4"));
        assert_eq!(parse_version_line("codex-cli 0.46.0").as_deref(), Some("0.46.0"));
        assert_eq!(parse_version_line("v1.2.3-beta\n").as_deref(), Some("1.2.3-beta"));
        assert_eq!(parse_version_line("no version here"), None);
    }

    #[test]
    fn catalog_parses_and_ids_are_unique() {
        let tools = tools();
        assert!(tools.len() >= 30, "catalog has {} tools", tools.len());
        let mut seen = std::collections::HashSet::new();
        for tool in tools {
            assert!(seen.insert(tool.id.as_str()), "duplicate id {}", tool.id);
            for alias in &tool.aliases {
                assert!(seen.insert(alias.as_str()), "alias {alias} collides");
            }
            assert!(
                matches!(tool.adapter.as_str(), "builtin" | "text" | "unsupported"),
                "{}: adapter",
                tool.id
            );
            assert!(
                matches!(tool.sign_in.as_str(), "subscription" | "api_key" | "none"),
                "{}: signIn",
                tool.id
            );
            assert!(valid_program(&tool.bin), "{}: bin", tool.id);
            if tool.adapter == "text" {
                let h = tool
                    .headless
                    .as_ref()
                    .unwrap_or_else(|| panic!("{}: text adapter needs headless", tool.id));
                assert_eq!(
                    h.args.iter().filter(|a| a.as_str() == "{prompt}").count(),
                    1,
                    "{}: one {{prompt}}",
                    tool.id
                );
                assert!(
                    h.args
                        .iter()
                        .all(|a| a == "{prompt}" || !a.contains("{prompt}")),
                    "{}",
                    tool.id
                );
            }
            if let Some(logo) = &tool.logo {
                assert!(
                    ["/assets/runtime-logos/", "/assets/logos-apps/", "/assets/vendors/", "/app-icons/"]
                        .iter()
                        .any(|prefix| logo.starts_with(prefix)),
                    "{}",
                    tool.id
                );
            }
        }
    }

    #[test]
    fn harness_tools_resolve_to_the_install_manifest_and_others_carry_a_recipe() {
        for tool in tools() {
            let Some(recipe) = &tool.install else {
                continue;
            };
            if let Some(key) = &recipe.harness {
                assert!(
                    crate::cli_tools::tool_info(&tool.id, &tool.bin)
                        .is_some_and(|info| &info.key == key),
                    "{}: harness key {key} must install the same binary",
                    tool.id
                );
            } else {
                assert!(
                    direct_install(tool).is_some(),
                    "{}: install recipe must be complete",
                    tool.id
                );
                assert!(
                    tool.license.is_some(),
                    "{}: direct installs declare a licence",
                    tool.id
                );
            }
        }
    }

    #[test]
    fn each_tool_has_at_most_one_default_model() {
        for tool in tools() {
            let defaults = tool.models.iter().filter(|m| m.default).count();
            assert!(defaults <= 1, "{}: {defaults} default models", tool.id);
            for (old, current) in &tool.retired {
                assert!(
                    tool.models.iter().any(|m| &m.id == current),
                    "{}: retired {old} points at unlisted {current}",
                    tool.id
                );
            }
        }
        assert_eq!(find("claude-cli").map(|t| t.default_model()), Some("claude-sonnet-5-5"));
        assert_eq!(find("grok").map(|t| t.default_model()), Some("grok-4.6"));
        assert_eq!(find("claude-cli").and_then(|t| t.default_rank), Some(1));
    }

    #[test]
    fn aliases_find_catalog_tools() {
        assert_eq!(find("claude").map(|t| t.id.as_str()), Some("claude-cli"));
        assert_eq!(find("codex-cli").map(|t| t.bin.as_str()), Some("codex"));
        assert!(find("not-a-cli").is_none());
    }

    #[test]
    fn npm_recipes_install_pinned_into_the_harness_prefix() {
        let tool: CliTool = serde_json::from_value(json!({
            "id": "x", "name": "X", "vendor": "V", "bin": "x", "adapter": "text", "signIn": "none",
            "headless": {"args": ["-p", "{prompt}"]},
            "install": {"method": "npm", "package": "@v/x", "pinnedVersion": "1.2.3"}, "license": "mit"
        }))
        .unwrap();
        match direct_install(&tool) {
            Some(DirectInstall::Argv { program, args, .. }) => {
                assert_eq!(program, "npm");
                assert_eq!(args.last().map(String::as_str), Some("@v/x@1.2.3"));
                assert!(args.contains(&"--prefix".to_string()));
            }
            other => panic!("unexpected {other:?}"),
        }
        let script: CliTool = serde_json::from_value(json!({
            "id": "y", "name": "Y", "vendor": "V", "bin": "y", "adapter": "text", "signIn": "none",
            "install": {"method": "script", "url": "http://insecure.example/install.sh"}
        }))
        .unwrap();
        assert_eq!(
            direct_install(&script),
            None,
            "plain-http scripts are refused"
        );
    }

    #[test]
    fn custom_tools_validate_strictly() {
        let ok =
            validate_custom(body("mytool", &["run", "--print", "{prompt}"]), "u1").expect("valid");
        assert!(ok.id.starts_with("custom-my-tool-"));
        assert_eq!(ok.user_id, "u1");
        assert!(validate_custom(body("/opt/My Tools/bin/agent", &["{prompt}"]), "u1").is_ok());

        for bad in [
            "my tool",
            "rm;ls",
            "$(evil)",
            "a|b",
            "`x`",
            "-x",
            "../bin/x",
            "/opt/../x",
            "~/bin/x",
            "",
        ] {
            assert!(
                validate_custom(body(bad, &["{prompt}"]), "u1").is_err(),
                "command {bad:?} must be refused"
            );
        }
        assert!(
            validate_custom(body("t", &["-p"]), "u1").is_err(),
            "needs {{prompt}}"
        );
        assert!(
            validate_custom(body("t", &["{prompt}", "{prompt}"]), "u1").is_err(),
            "only one prompt"
        );
        assert!(
            validate_custom(body("t", &["--q={prompt}"]), "u1").is_err(),
            "prompt is its own argv element"
        );

        let mut with_model = body("t", &["{prompt}"]);
        with_model.model_args = Some(vec!["--model".into()]);
        assert!(
            validate_custom(with_model, "u1").is_err(),
            "modelArgs need {{model}}"
        );
        let mut with_model = body("t", &["{prompt}"]);
        with_model.model_args = Some(vec!["--model={model}".into()]);
        assert!(validate_custom(with_model, "u1").is_ok());

        let mut install = body("t", &["{prompt}"]);
        install.install_command = Some("npm install -g t@1.0.0".into());
        assert!(validate_custom(install, "u1").is_ok());
        for bad in [
            "curl https://x | sh",
            "npm i x && rm -rf /",
            "bash install.sh",
            "npm i $X",
        ] {
            let mut install = body("t", &["{prompt}"]);
            install.install_command = Some(bad.into());
            assert!(
                validate_custom(install, "u1").is_err(),
                "install {bad:?} must be refused"
            );
        }
        let mut home = body("t", &["{prompt}"]);
        home.homepage = Some("javascript:alert(1)".into());
        assert!(validate_custom(home, "u1").is_err());
    }

    #[test]
    fn custom_tools_persist_per_user_and_mirror_for_gizzi() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(include_str!("../migrations/V269__custom_cli_tools.sql"))
            .unwrap();
        let mut a = validate_custom(body("toola", &["-p", "{prompt}"]), "alice").unwrap();
        a.model_args = vec!["-m".into(), "{model}".into()];
        let b = validate_custom(body("toolb", &["{prompt}"]), "bob").unwrap();
        insert_custom(&conn, &a).unwrap();
        insert_custom(&conn, &b).unwrap();

        assert_eq!(list_custom(&conn, Some("alice")).unwrap(), vec![a.clone()]);
        assert_eq!(list_custom(&conn, None).unwrap().len(), 2);
        assert!(
            get_custom(&conn, "bob", &a.id).unwrap().is_none(),
            "users can't see each other's tools"
        );
        assert!(
            !delete_custom_row(&conn, "bob", &a.id).unwrap(),
            "or delete them"
        );

        let mirror = mirror_json(&list_custom(&conn, None).unwrap());
        let first = &mirror["tools"][0];
        assert_eq!(first["bin"], "toola");
        assert_eq!(first["adapter"], "text");
        assert_eq!(first["headless"]["args"], json!(["-p", "{prompt}"]));
        assert_eq!(first["headless"]["modelArgs"], json!(["-m", "{model}"]));

        assert!(delete_custom_row(&conn, "alice", &a.id).unwrap());
        assert!(list_custom(&conn, Some("alice")).unwrap().is_empty());
    }

    #[test]
    fn custom_rows_report_install_state() {
        let tool = validate_custom(body("/definitely/not/here/agent", &["{prompt}"]), "u").unwrap();
        let row = custom_row(&tool);
        assert_eq!(row["installed"], false);
        assert_eq!(row["status"], "not_installed");
        assert_eq!(row["custom"], true);
        assert_eq!(row["install"], Value::Null);
    }

    #[test]
    fn runtime_registry_parses_and_points_at_real_tools() {
        let registry = runtime_registry();
        assert!(registry.version >= 3, "catalog version {}", registry.version);
        assert!(registry.runtimes.len() >= 30, "{} runtimes", registry.runtimes.len());
        let mut seen = std::collections::HashSet::new();
        for runtime in &registry.runtimes {
            assert!(seen.insert(runtime.id.clone()), "duplicate runtime {}", runtime.id);
            if let Some(tool) = runtime.tool.as_deref() {
                assert!(find(tool).is_some(), "runtime {} points at unknown tool {tool}", runtime.id);
            }
        }
        assert_eq!(registry.get("allternit").and_then(|r| r.tool.clone()), None);
        assert_eq!(registry.get("AGY").map(|r| r.id.as_str()), Some("antigravity"));
    }

    #[test]
    fn runtimes_body_passes_look_tokens_through_unchanged() {
        let raw: Value = serde_json::from_str(CATALOG_JSON).unwrap();
        assert_eq!(RUNTIMES_BODY["version"], raw["version"]);
        assert_eq!(RUNTIMES_BODY["runtimes"], raw["runtimes"], "served runtimes differ from cli-catalog.json");
        assert!(RUNTIMES_BODY.get("installed").is_none());
    }

    #[test]
    fn runtimes_body_passes_choices_through_one_cli_per_tool_runtime() {
        let raw: Value = serde_json::from_str(CATALOG_JSON).unwrap();
        assert_eq!(RUNTIMES_BODY["choices"], raw["choices"], "served choices differ from cli-catalog.json");
        let choices = RUNTIMES_BODY["choices"].as_array().expect("choices[]");
        let cli = choices.iter().filter(|c| c["kind"] == "cli").count();
        let with_tool = runtime_registry().runtimes.iter().filter(|r| r.tool.is_some()).count();
        assert_eq!(cli, with_tool, "one cli choice per runtime with a tool");
        assert_eq!(choices.iter().filter(|c| c["kind"] == "cloud").count(), 1);
        assert!(choices.iter().any(|c| c["id"] == "plan:claude"));
    }

    #[test]
    fn runtimes_etag_tracks_the_file_and_if_none_match() {
        assert_eq!(runtimes_etag("a"), runtimes_etag("a"));
        assert_ne!(runtimes_etag("a"), runtimes_etag("b"));
        let etag = runtimes_etag(CATALOG_JSON);
        let mut headers = HeaderMap::new();
        assert!(!etag_matches(&headers, &etag));
        headers.insert(header::IF_NONE_MATCH, format!("\"other\", W/{etag}").parse().unwrap());
        assert!(etag_matches(&headers, &etag));
    }

    #[tokio::test]
    async fn runtimes_route_is_public_cached_and_has_no_installed() {
        use axum::body::Body;
        use axum::http::Request;
        use http_body_util::BodyExt;
        use tower::ServiceExt;

        let temp = crate::beta_session_routes::tests::temp_dir("runtimes-route");
        let state = crate::beta_session_routes::tests::test_app_state(&temp).await;
        let router = runtimes_public_router().with_state(state);

        let response = router
            .clone()
            .oneshot(Request::get("/api/v1/runtimes").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let etag = response.headers()[header::ETAG].to_str().unwrap().to_string();
        assert_eq!(response.headers()[header::CACHE_CONTROL], "public, max-age=3600");
        let body: Value =
            serde_json::from_slice(&response.into_body().collect().await.unwrap().to_bytes()).unwrap();
        assert!(body["runtimes"].as_array().is_some_and(|r| r.len() >= 30));
        assert!(body.get("installed").is_none(), "anonymous callers never see installed");

        let response = router
            .oneshot(
                Request::get("/api/v1/runtimes")
                    .header(header::IF_NONE_MATCH, etag)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::NOT_MODIFIED);
    }

    // ── caller_is_owner: the paired device token and the paired owner (D14) ──
    // Every outside input is passed in: no process env, no network.

    use crate::relay_auth::{StaticRelaySecret, UnconfiguredRelaySecret};
    use std::sync::atomic::{AtomicBool, Ordering};

    const OWN: &str = "allternit_runtime_own";

    fn paired() -> StaticRelaySecret {
        StaticRelaySecret { token: OWN.into(), owner: "user-a".into() }
    }

    /// What Electron main stamps on a renderer request: the token in
    /// `Authorization` and in the desktop header (and the relay adds
    /// `x-allternit-relayed`).
    fn sent(token: &str, relayed: bool) -> HeaderMap {
        let mut headers = HeaderMap::new();
        headers.insert(header::AUTHORIZATION, format!("Bearer {token}").parse().unwrap());
        headers.insert("x-allternit-desktop-access-token", token.parse().unwrap());
        if relayed {
            headers.insert(crate::cowork_devices_routes::RELAYED_HEADER, "1".parse().unwrap());
        }
        headers
    }

    /// `device` / `clerk`: what the cloud introspection / Clerk verify return.
    async fn owner(
        personal: bool,
        spawn_secret_ok: bool,
        headers: &HeaderMap,
        secret: &dyn crate::relay_auth::RelaySecret,
        device: Option<&str>,
        clerk: Option<&str>,
    ) -> bool {
        let device = device.map(str::to_string);
        let clerk = clerk.map(str::to_string);
        caller_is_owner_with(
            personal,
            spawn_secret_ok,
            headers,
            secret,
            move |_| async move { device },
            move |_| async move { clerk },
        )
        .await
    }

    /// The device check with a flag that records whether the cloud was asked.
    async fn owner_device_asked(headers: &HeaderMap, secret: &dyn crate::relay_auth::RelaySecret) -> (bool, bool) {
        let asked = AtomicBool::new(false);
        let result = caller_is_owner_with(
            true,
            false,
            headers,
            secret,
            |_| {
                asked.store(true, Ordering::SeqCst);
                async { Some("user-a".to_string()) }
            },
            |_| async { None },
        )
        .await;
        (result, asked.load(Ordering::SeqCst))
    }

    // 1. The bug: the installed Desktop's own paired token is the owner.
    #[tokio::test]
    async fn owner_device_token_is_owner() {
        assert!(owner(true, false, &sent(OWN, false), &paired(), Some("user-a"), None).await);
    }

    // 2. No credential: public (the router side is
    // `runtimes_route_is_public_cached_and_has_no_installed`).
    #[tokio::test]
    async fn anonymous_is_not_owner() {
        assert!(!owner(true, false, &HeaderMap::new(), &paired(), Some("user-a"), Some("user-a")).await);
    }

    // 3. Any other runtime's token, even one the cloud says is user-a's, and
    // the cloud is never asked about it.
    #[tokio::test]
    async fn other_device_token_refused_without_asking_the_cloud() {
        let (result, asked) = owner_device_asked(&sent("allternit_runtime_other", false), &paired()).await;
        assert!(!result);
        assert!(!asked);
    }

    // 4. Our token, but the cloud says it now belongs to someone else.
    #[tokio::test]
    async fn owner_mismatch_refused() {
        assert!(!owner(true, false, &sent(OWN, false), &paired(), Some("user-b"), None).await);
    }

    // 5. The relay stamps the owner's token on guests' requests.
    #[tokio::test]
    async fn relayed_refused() {
        let (result, asked) = owner_device_asked(&sent(OWN, true), &paired()).await;
        assert!(!result);
        assert!(!asked);
    }

    // 6. Cloud down with no cached or offline identity.
    #[tokio::test]
    async fn verify_error_fails_closed() {
        assert!(!owner(true, false, &sent(OWN, false), &paired(), None, None).await);
    }

    // 7. A shared cloud gateway has no owner, whatever the caller holds.
    #[tokio::test]
    async fn cloud_gateway_never_owner() {
        assert!(!owner(false, false, &sent(OWN, false), &paired(), Some("user-a"), Some("user-a")).await);
        assert!(!owner(false, true, &HeaderMap::new(), &paired(), None, None).await);
    }

    // 8. Regression: the spawn secret (Electron main) is still the owner,
    // paired or not.
    #[tokio::test]
    async fn spawn_secret_still_owner() {
        assert!(owner(true, true, &HeaderMap::new(), &paired(), None, None).await);
        assert!(owner(true, true, &HeaderMap::new(), &UnconfiguredRelaySecret, None, None).await);
    }

    // 9. The `/runtimes/:id/live` request shape (runtime_live.rs :515/:744/:766):
    // identity headers never decide, only the token and the cloud do. An
    // unpaired runtime has no own token, so no device token is the owner.
    #[tokio::test]
    async fn live_request_ignores_identity_headers() {
        let mut headers = sent(OWN, false);
        headers.insert("x-allternit-user-id", "user-b".parse().unwrap());
        assert!(owner(true, false, &headers, &paired(), Some("user-a"), None).await);

        let mut headers = sent("allternit_runtime_other", false);
        headers.insert("x-allternit-user-id", "user-a".parse().unwrap());
        assert!(!owner(true, false, &headers, &paired(), Some("user-a"), None).await);

        assert!(!owner(true, false, &sent(OWN, false), &UnconfiguredRelaySecret, Some("user-a"), None).await);
    }

    // 10. The Clerk hole D14 found: on a paired runtime only the paired
    // owner's session counts.
    #[tokio::test]
    async fn another_accounts_jwt_refused_when_owner_known() {
        let mut headers = HeaderMap::new();
        headers.insert(header::AUTHORIZATION, "Bearer eyJ.clerk.jwt".parse().unwrap());
        assert!(!owner(true, false, &headers, &paired(), None, Some("user-b")).await);
        assert!(owner(true, false, &headers, &paired(), None, Some("user-a")).await);
        assert!(!owner(true, false, &headers, &paired(), None, None).await, "unverified JWT");
        // Unpaired (self-hosted without pairing): no owner id to bind to, so
        // any verified session counts, as before.
        assert!(owner(true, false, &headers, &UnconfiguredRelaySecret, None, Some("user-b")).await);
    }
}
