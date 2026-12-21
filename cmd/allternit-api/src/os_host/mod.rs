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
//! | `POST /api/v1/os/power/{shutdown,restart,suspend}` | the init control socket; body `{approval_token?}` optional |
//! | `GET  /api/v1/os/power` | batteries and AC from `/sys/class/power_supply` |
//! | `GET/PUT /api/v1/os/display/brightness` | `/sys/class/backlight`, `{percent}` |
//! | `GET/PUT /api/v1/os/audio/volume` | ALSA mixer through `amixer` (else `unsupported`); `{percent?, muted?}` |
//! | `GET  /api/v1/os/bluetooth` | adapter state and devices from bluez |
//! | `POST /api/v1/os/bluetooth/{scan,pair,remove}` | `pair` and `remove` take `{address}` |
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
//!
//! Step 139 adds the device routes above. Their mutating calls run the same check with tools
//! `os.power.{shutdown,restart,suspend}`, `os.display.brightness.set`, `os.audio.volume.set` and
//! `os.bluetooth.{scan,pair,remove}`. Missing hardware or services answer 501 `unsupported`
//! (Bluetooth `GET` answers 200 with `available: false`).
//! Install is the exception: it is class `irreversible` (human-only) and needs a person's
//! presence proof first; see [`install`].

pub mod bluetooth;
pub mod devices;
pub mod install;
pub mod network;
pub mod pack;
pub mod power;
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
use bluetooth::BluezBus;
use devices::Mixer;
use network::{IwdBus, WifiError};
use power::{InitSock, PowerAction};

/// True when this process runs inside the Allternit OS image.
pub fn enabled() -> bool {
    std::env::var("ALLTERNIT_OS_HOST").as_deref() == Ok("1")
}

#[derive(Clone)]
struct HostCtx {
    bus: Arc<dyn IwdBus>,
    sys_root: PathBuf,
    init: Arc<dyn InitSock>,
    mixer: Arc<dyn Mixer>,
    bluez: Arc<dyn BluezBus>,
}

/// The routes, or an empty router off the OS image.
pub fn router() -> Router<Arc<AppState>> {
    if !enabled() {
        return Router::new();
    }
    // Step 157: the boot shell's local request socket (uid 902 only), next to the HTTP route.
    #[cfg(unix)]
    shell_request::sock::spawn();
    router_with(HostCtx {
        bus: network::system_bus(),
        sys_root: PathBuf::from("/sys"),
        init: Arc::new(power::UnixInit::system()),
        mixer: Arc::new(devices::AmixerBinary),
        bluez: bluetooth::system_bus(),
    })
        .merge(install::router(install::InstallHost::system()))
        .merge(update::router(update::UpdateHost::system()))
        .merge(pack::router(pack::PackHost::system()))
}

fn router_with(ctx: HostCtx) -> Router<Arc<AppState>> {
    Router::new()
        .route("/api/v1/os/network", get(get_network))
        .route("/api/v1/os/network/wifi/scan", post(wifi_scan))
        .route("/api/v1/os/network/wifi/networks", get(wifi_networks))
        .route("/api/v1/os/network/wifi/connect", post(wifi_connect))
        .route("/api/v1/os/network/wifi/forget", post(wifi_forget))
        .route("/api/v1/os/power", get(get_power))
        .route("/api/v1/os/power/shutdown", post(power_shutdown))
        .route("/api/v1/os/power/restart", post(power_restart))
        .route("/api/v1/os/power/suspend", post(power_suspend))
        .route("/api/v1/os/display/brightness", get(get_brightness).put(put_brightness))
        .route("/api/v1/os/audio/volume", get(get_volume).put(put_volume))
        .route("/api/v1/os/bluetooth", get(get_bluetooth))
        .route("/api/v1/os/bluetooth/scan", post(bt_scan))
        .route("/api/v1/os/bluetooth/pair", post(bt_pair))
        .route("/api/v1/os/bluetooth/remove", post(bt_remove))
        .layer(Extension(ctx))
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

// ── power, display, audio, Bluetooth (plan step 139) ────────────────────────

fn coded(status: StatusCode, code: &str, message: &str) -> Response {
    (status, Json(json!({ "error": { "code": code, "message": message } }))).into_response()
}

fn tuple_err((status, code, message): (StatusCode, &'static str, String)) -> Response {
    coded(status, code, &message)
}

/// The kernel decision for a device change (no secrets in `args`). `Some(response)` means refuse.
async fn gate_args(state: &AppState, user: &AuthUser, tool: &str, args: Value, token: Option<String>) -> Option<Response> {
    let ctx = CheckCtx::for_user(state.db.clone(), user).with_token(token);
    let decision = check(&ctx, &Action::new(Source::Native, tool, &args)).await;
    decision.refusal().map(|body: Value| (StatusCode::FORBIDDEN, Json(body)).into_response())
}

/// An optional JSON body that only carries `approval_token`. An empty body is fine.
#[derive(Deserialize, Default)]
struct TokenBody {
    #[serde(default)]
    approval_token: Option<String>,
}

fn token_from(bytes: &axum::body::Bytes) -> Result<Option<String>, Response> {
    if bytes.iter().all(|b| b.is_ascii_whitespace()) {
        return Ok(None);
    }
    serde_json::from_slice::<TokenBody>(bytes)
        .map(|b| b.approval_token)
        .map_err(|_| coded(StatusCode::UNPROCESSABLE_ENTITY, "invalid_body", "body must be JSON"))
}

async fn power_action(state: Arc<AppState>, user: AuthUser, h: HostCtx, body: axum::body::Bytes, action: PowerAction) -> Response {
    let token = match token_from(&body) {
        Ok(t) => t,
        Err(r) => return r,
    };
    if let Some(refusal) = gate_args(&state, &user, action.tool(), json!({}), token).await {
        return refusal;
    }
    match power::request(h.init.as_ref(), action).await {
        Ok(()) => (StatusCode::ACCEPTED, Json(json!({ "accepted": true, "action": action.command() }))).into_response(),
        Err(e) => tuple_err(power::http_error(&e)),
    }
}

async fn power_shutdown(State(s): State<Arc<AppState>>, Extension(u): Extension<AuthUser>, Extension(h): Extension<HostCtx>, body: axum::body::Bytes) -> Response {
    power_action(s, u, h, body, PowerAction::Shutdown).await
}

async fn power_restart(State(s): State<Arc<AppState>>, Extension(u): Extension<AuthUser>, Extension(h): Extension<HostCtx>, body: axum::body::Bytes) -> Response {
    power_action(s, u, h, body, PowerAction::Restart).await
}

async fn power_suspend(State(s): State<Arc<AppState>>, Extension(u): Extension<AuthUser>, Extension(h): Extension<HostCtx>, body: axum::body::Bytes) -> Response {
    power_action(s, u, h, body, PowerAction::Suspend).await
}

async fn get_power(Extension(h): Extension<HostCtx>) -> Response {
    let root = h.sys_root.clone();
    match tokio::task::spawn_blocking(move || power::read_power(&root)).await {
        Ok(r) => Json(r).into_response(),
        Err(_) => coded(StatusCode::INTERNAL_SERVER_ERROR, "power_error", "Could not read power state."),
    }
}

#[derive(Deserialize)]
struct BrightnessBody {
    percent: u8,
    #[serde(default)]
    approval_token: Option<String>,
}

async fn get_brightness(Extension(h): Extension<HostCtx>) -> Response {
    match devices::get_brightness(&h.sys_root) {
        Ok(b) => Json(b).into_response(),
        Err(e) => tuple_err(devices::http_error(&e)),
    }
}

async fn put_brightness(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    Extension(h): Extension<HostCtx>,
    Json(body): Json<BrightnessBody>,
) -> Response {
    if let Some(r) = gate_args(&state, &user, "os.display.brightness.set", json!({ "percent": body.percent }), body.approval_token.clone()).await {
        return r;
    }
    match devices::set_brightness(&h.sys_root, body.percent) {
        Ok(b) => Json(b).into_response(),
        Err(e) => tuple_err(devices::http_error(&e)),
    }
}

#[derive(Deserialize)]
struct VolumeBody {
    #[serde(default)]
    percent: Option<u8>,
    #[serde(default)]
    muted: Option<bool>,
    #[serde(default)]
    approval_token: Option<String>,
}

async fn get_volume(Extension(h): Extension<HostCtx>) -> Response {
    match devices::get_volume(h.mixer.as_ref()).await {
        Ok(v) => Json(v).into_response(),
        Err(e) => tuple_err(devices::http_error(&e)),
    }
}

async fn put_volume(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    Extension(h): Extension<HostCtx>,
    Json(body): Json<VolumeBody>,
) -> Response {
    let args = json!({ "percent": body.percent, "muted": body.muted });
    if let Some(r) = gate_args(&state, &user, "os.audio.volume.set", args, body.approval_token.clone()).await {
        return r;
    }
    match devices::set_volume(h.mixer.as_ref(), body.percent, body.muted).await {
        Ok(v) => Json(v).into_response(),
        Err(e) => tuple_err(devices::http_error(&e)),
    }
}

async fn get_bluetooth(Extension(h): Extension<HostCtx>) -> Response {
    match bluetooth::state(h.bluez.as_ref()).await {
        Ok(s) => Json(json!({ "available": true, "powered": s.powered, "discovering": s.discovering, "devices": s.devices })).into_response(),
        // Missing bluez is a normal state on an image without it: 200 so the UI can hide the section.
        Err(e) if bluetooth::is_unsupported(&e) => Json(json!({ "available": false, "reason": "unsupported" })).into_response(),
        Err(e) => tuple_err(bluetooth::http_error(&e)),
    }
}

#[derive(Deserialize)]
struct BtAddressBody {
    address: String,
    #[serde(default)]
    approval_token: Option<String>,
}

const BT_SCAN_SECS: u64 = 15;
const BT_PAIR_SECS: u64 = 40;

async fn bt_scan(State(state): State<Arc<AppState>>, Extension(user): Extension<AuthUser>, Extension(h): Extension<HostCtx>, body: axum::body::Bytes) -> Response {
    let token = match token_from(&body) {
        Ok(t) => t,
        Err(r) => return r,
    };
    if let Some(r) = gate_args(&state, &user, "os.bluetooth.scan", json!({}), token).await {
        return r;
    }
    match bluetooth::scan(h.bluez.clone(), std::time::Duration::from_secs(BT_SCAN_SECS)).await {
        Ok(()) => (StatusCode::ACCEPTED, Json(json!({ "scanning": true }))).into_response(),
        Err(e) => tuple_err(bluetooth::http_error(&e)),
    }
}

async fn bt_pair(State(state): State<Arc<AppState>>, Extension(user): Extension<AuthUser>, Extension(h): Extension<HostCtx>, Json(body): Json<BtAddressBody>) -> Response {
    if !bluetooth::valid_address(&body.address) {
        return tuple_err(bluetooth::http_error(&bluetooth::BtError::InvalidAddress));
    }
    if let Some(r) = gate_args(&state, &user, "os.bluetooth.pair", json!({ "address": body.address }), body.approval_token.clone()).await {
        return r;
    }
    match bluetooth::pair(h.bluez.as_ref(), &body.address, std::time::Duration::from_secs(BT_PAIR_SECS)).await {
        Ok(()) => Json(json!({ "paired": true, "address": body.address })).into_response(),
        Err(e) => tuple_err(bluetooth::http_error(&e)),
    }
}

async fn bt_remove(State(state): State<Arc<AppState>>, Extension(user): Extension<AuthUser>, Extension(h): Extension<HostCtx>, Json(body): Json<BtAddressBody>) -> Response {
    if !bluetooth::valid_address(&body.address) {
        return tuple_err(bluetooth::http_error(&bluetooth::BtError::InvalidAddress));
    }
    if let Some(r) = gate_args(&state, &user, "os.bluetooth.remove", json!({ "address": body.address }), body.approval_token.clone()).await {
        return r;
    }
    match bluetooth::remove(h.bluez.as_ref(), &body.address).await {
        Ok(()) => Json(json!({ "removed": true, "address": body.address })).into_response(),
        Err(e) => tuple_err(bluetooth::http_error(&e)),
    }
}
