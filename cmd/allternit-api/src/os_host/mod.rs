//! AllternitOS host routes (plan step 129, decisions D5/D6/D7). Mounted only when the process
//! environment has `ALLTERNIT_OS_HOST=1`, which the Desktop sets for the image; everywhere else
//! the router is empty and these paths answer 404.
//!
//! | Route | What |
//! |---|---|
//! | `GET  /api/v1/os/network` | interfaces (sysfs + getifaddrs) and the current Wi-Fi state from iwd |
//! | `POST /api/v1/os/network/wifi/scan` | ask iwd to scan |
//! | `GET  /api/v1/os/network/wifi/networks` | scan results, strongest first |
//! | `POST /api/v1/os/network/wifi/connect` | `{ssid, passphrase?, approval_token?}` |
//! | `POST /api/v1/os/network/wifi/forget` | `{ssid, approval_token?}` |
//! | `GET  /api/v1/os/install/disks` | target disks from `allternit-install list` (live boot only) |
//! | `POST /api/v1/os/install` | `{target, passphrase, approval_token?}`: human-only, see [`install`] |
//!
//! **Auth.** The routes are merged into the protected router in `main.rs`, so they use the same
//! `auth_middleware` as `/api/v1/kernel/*`: the Desktop's access token (or any credential that
//! produces an [`AuthUser`]). They are not human-only. Connect and forget run the authority
//! kernel `check` first (source `native`, tools `os.network.wifi.connect` and
//! `os.network.wifi.forget`; the passphrase is not part of the checked arguments). Those names are
//! not in the native action table yet, so the kernel classifies them `ask`: in `shadow` mode (the
//! default) that writes a receipt and runs, in `enforce` mode the call needs an approval token.
//! Install is the exception: it is class `irreversible` (human-only) and needs a person's
//! presence proof first; see [`install`].

pub mod install;
pub mod network;
pub mod pack;
pub mod shell_request;
pub mod update;

use std::path::PathBuf;
use std::sync::Arc;

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Extension, Json, Router};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::auth::AuthUser;
use crate::authority::check::{check, Action, CheckCtx, Source};
use crate::AppState;
use network::{IwdBus, WifiError};

/// True when this process runs inside the Allternit OS image.
pub fn enabled() -> bool {
    std::env::var("ALLTERNIT_OS_HOST").as_deref() == Ok("1")
}

#[derive(Clone)]
struct HostCtx {
    bus: Arc<dyn IwdBus>,
    sys_root: PathBuf,
}

/// The routes, or an empty router off the OS image.
pub fn router() -> Router<Arc<AppState>> {
    if !enabled() {
        return Router::new();
    }
    // Step 157: the boot shell's local request socket (uid 902 only), next to the HTTP route.
    #[cfg(unix)]
    shell_request::sock::spawn();
    router_with(network::system_bus(), PathBuf::from("/sys")).merge(install::router(install::InstallHost::system()))
        .merge(update::router(update::UpdateHost::system()))
        .merge(pack::router(pack::PackHost::system()))
}

fn router_with(bus: Arc<dyn IwdBus>, sys_root: PathBuf) -> Router<Arc<AppState>> {
    Router::new()
        .route("/api/v1/os/network", get(get_network))
        .route("/api/v1/os/network/wifi/scan", post(wifi_scan))
        .route("/api/v1/os/network/wifi/networks", get(wifi_networks))
        .route("/api/v1/os/network/wifi/connect", post(wifi_connect))
        .route("/api/v1/os/network/wifi/forget", post(wifi_forget))
        .layer(Extension(HostCtx { bus, sys_root }))
}

fn err(e: &WifiError) -> Response {
    let (status, code, message) = network::http_error(e);
    (status, Json(json!({ "error": { "code": code, "message": message } }))).into_response()
}

async fn get_network(Extension(h): Extension<HostCtx>) -> Response {
    // getifaddrs is a quick syscall but blocking; keep it off the async workers.
    let addrs = tokio::task::spawn_blocking(network::system_addrs).await.unwrap_or_default();
    Json(network::network_report(&h.sys_root, &addrs, h.bus.as_ref()).await).into_response()
}

async fn wifi_scan(Extension(h): Extension<HostCtx>) -> Response {
    match network::wifi_scan(h.bus.as_ref()).await {
        Ok(()) => (StatusCode::ACCEPTED, Json(json!({ "scanning": true }))).into_response(),
        Err(e) => err(&e),
    }
}

async fn wifi_networks(Extension(h): Extension<HostCtx>) -> Response {
    match network::wifi_networks(h.bus.as_ref()).await {
        Ok(n) => Json(json!({ "networks": n })).into_response(),
        Err(e) => err(&e),
    }
}

#[derive(Deserialize)]
struct ConnectBody {
    ssid: String,
    #[serde(default)]
    passphrase: Option<String>,
    #[serde(default)]
    approval_token: Option<String>,
}

#[derive(Deserialize)]
struct ForgetBody {
    ssid: String,
    #[serde(default)]
    approval_token: Option<String>,
}

fn valid_ssid(s: &str) -> bool {
    !s.is_empty() && s.len() <= 32
}

/// The kernel decision for a Wi-Fi change. `Some(response)` means refuse.
async fn gate(state: &AppState, user: &AuthUser, tool: &str, ssid: &str, token: Option<String>) -> Option<Response> {
    let ctx = CheckCtx::for_user(state.db.clone(), user).with_token(token);
    let decision = check(&ctx, &Action::new(Source::Native, tool, &json!({ "ssid": ssid }))).await;
    decision.refusal().map(|body: Value| (StatusCode::FORBIDDEN, Json(body)).into_response())
}

fn bad_ssid() -> Response {
    (
        StatusCode::UNPROCESSABLE_ENTITY,
        Json(json!({ "error": { "code": "invalid_ssid", "message": "ssid must be 1 to 32 bytes" } })),
    )
        .into_response()
}

async fn wifi_connect(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    Extension(h): Extension<HostCtx>,
    Json(body): Json<ConnectBody>,
) -> Response {
    if !valid_ssid(&body.ssid) {
        return bad_ssid();
    }
    if let Some(refusal) = gate(&state, &user, "os.network.wifi.connect", &body.ssid, body.approval_token.clone()).await {
        return refusal;
    }
    match network::wifi_connect(h.bus.as_ref(), &body.ssid, body.passphrase.as_deref()).await {
        Ok(()) => Json(json!({ "connecting": true, "ssid": body.ssid })).into_response(),
        Err(e) => err(&e),
    }
}

async fn wifi_forget(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    Extension(h): Extension<HostCtx>,
    Json(body): Json<ForgetBody>,
) -> Response {
    if !valid_ssid(&body.ssid) {
        return bad_ssid();
    }
    if let Some(refusal) = gate(&state, &user, "os.network.wifi.forget", &body.ssid, body.approval_token.clone()).await {
        return refusal;
    }
    match network::wifi_forget(h.bus.as_ref(), &body.ssid).await {
        Ok(()) => Json(json!({ "forgotten": true, "ssid": body.ssid })).into_response(),
        Err(e) => err(&e),
    }
}
