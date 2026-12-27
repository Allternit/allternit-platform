//! Software update for AllternitOS (plan step 151a, decisions D10/D12). The work is done by
//! `allternit-update --fetch <channel>` (os/update, step 148): `latest.json` with an integer
//! version strictly greater than the running one, streamed sha256 parts, zstd straight into the
//! inactive slot, then the signed-manifest check and the boot-state switch. These routes check
//! for a release, start one apply and report its progress for the Settings "Software update"
//! screen (151b).
//!
//! | Route | Answer |
//! |---|---|
//! | `GET  /api/v1/os/update` | 200 `{ current_version, slot, confirmed, tries, channel, last_check, apply }` |
//! | `POST /api/v1/os/update/check` `{ channel? }` | 200 `{ channel, current_version, latest_version, update_available, checked_at }` |
//! | `POST /api/v1/os/update/apply` `{ version, channel? }` | 202 `{ accepted: true, version, channel, receipt_id }` |
//!
//! Errors use the `{ "error": { code, message } }` shape of the other `/api/v1/os/*` routes;
//! person-gate refusals use the kernel refusal shape (`{ code, error, message, receipt_id, ... }`).
//! `501 unsupported` when the update binary or init.sock is missing (check needs neither).
//!
//! **Check is read-only** and needs no person proof and no root: allternit-api fetches
//! `<base>/<channel>/latest.json` itself (https only, except with `allternit.ci=1` on the kernel
//! command line; `ALLTERNIT_UPDATE_BASE` overrides the base) and compares its integer version with
//! the running one (the active slot's installed manifest on the ESP, read-only). Nothing is
//! downloaded and nothing is written.
//!
//! **Apply is human-only (class `irreversible`) and runs as root through PID 1 (D10).**
//! allternit-api runs as uid 903 and cannot write slots. In order:
//! 1. **Person.** The caller must be a person and send `x-allternit-presence-proof:
//!    <v1 HMAC>~<osp1>` minted by Electron main for this apply after the device passcode prompt,
//!    both halves bound to [`presence_bound`] (`os.update:<version>`): the HMAC half with method
//!    `POST` and path [`APPLY_PATH`], the osp1 half signed by os/authority with a `bound:` line.
//!    No proof or a machine caller: 403 `person_required`; a proof that does not verify: 403
//!    `presence_invalid`. Each refusal writes a signed check receipt (decision `denied`) first.
//! 2. **Host.** 501 `unsupported` without the updater binary or init.sock.
//! 3. **One at a time.** A second apply while one runs: 409 `busy` (PID 1 also refuses a second;
//!    an install and an update share PID 1's one root job).
//! 4. **Newer.** A version that is not greater than the running one: 409 `not_newer` (receipt,
//!    decision `denied`).
//! 5. **Receipt.** A signed check receipt (decision `forwarded`) records that this person's
//!    request went on to os/authority.
//! 6. **Run.** The init.sock `update` verb (os/init `control.rs`): one line
//!    `update <channel> <version> <osp1>`. PID 1 runs `allternit-update --fetch <channel>
//!    --expect-version <version> --person-proof-fd N` as root; the updater asks os/authority to
//!    `admit` `os.update:<version>` (fresh, single-use, bound to this version) before anything is
//!    downloaded, refuses a release that is not exactly that version, and writes the slot.
//!
//! The POST answers as soon as PID 1 accepted the job (202); it does not wait for the download.
//! The run is its own task, so a dropped request never interrupts a slot write, and the busy
//! flag is held until PID 1 reports the updater's exit. Progress is `GET /api/v1/os/update`
//! `.apply`: `{ state: idle|running|done|failed, version, channel, started_at, finished_at, slot,
//! log: [..], error: { code, message } | null }`. A refusal after acceptance (os/authority said
//! no, the signed manifest or the version rule refused, the updater failed) ends `failed` with
//! `error.code` `authority_refused`, `update_refused` or `update_failed`, and the authority and
//! refusal each leave a receipt. On `done` the new slot is active and unconfirmed: restart with
//! `POST /api/v1/os/power/restart`; PID 1 falls back to the old slot if it fails to boot.
//!
//! State lives in this process: a restart of allternit-api forgets `last_check` and a finished
//! `apply`; a running apply is still tracked by PID 1 (a second apply answers `busy`).

use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use allternit_authority::{CallerKind, ReceiptKind};
use allternit_factory_engine::receipts::sign::ReceiptSigner;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Extension, Json, Router};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::auth::AuthUser;
use crate::authority::audit::{append, ReceiptInput};
use crate::authority::check::CHECK_SCHEMA_ID;
use crate::authority::presence::{self, OsMode};
use crate::db::DbHandle;
use crate::enterprise_auth::CredentialContext;
use crate::AppState;

/// Env override for the updater path.
pub const UPDATE_BIN_ENV: &str = "ALLTERNIT_UPDATE_BIN";
pub const DEFAULT_UPDATE_BIN: &str = "/usr/lib/allternit/allternit-update";
/// Env override for the channel base URL (`<base>/<channel>/latest.json`).
pub const UPDATE_BASE_ENV: &str = "ALLTERNIT_UPDATE_BASE";
pub const DEFAULT_BASE: &str = "https://github.com/Allternit/allternit-platform/releases/download";
/// Env override for the default channel.
pub const UPDATE_CHANNEL_ENV: &str = "ALLTERNIT_UPDATE_CHANNEL";
pub const DEFAULT_CHANNEL: &str = "stable";
/// Env override for the mounted ESP (boot state + installed manifests).
pub const ESP_ENV: &str = "ALLTERNIT_ESP";
pub const DEFAULT_ESP: &str = "/run/esp";
/// The route the presence proof is bound to (Electron main signs the same path).
pub const APPLY_PATH: &str = "/api/v1/os/update/apply";
pub const APPLY_METHOD: &str = "POST";
/// The kernel tool name of an update (also the authority's action prefix).
pub const TOOL: &str = "os.update";
const CI_TOKEN: &str = "allternit.ci=1";
const CHECK_TIMEOUT: Duration = Duration::from_secs(20);
const MAX_LATEST_BYTES: usize = 1 << 20;
/// Longest wait for the next line from PID 1 while the updater downloads.
const INIT_READ_TIMEOUT: Duration = Duration::from_secs(30 * 60);
const MAX_LOG_LINES: usize = 200;
const UPDATE_PREFIX: &str = "update: ";
const FAIL_PREFIX: &str = "update: FAIL ";

// ---- host --------------------------------------------------------------------------------

/// What the last `check` found.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct LastCheck {
    pub channel: String,
    pub checked_at: String,
    pub latest_version: Option<u64>,
    pub update_available: Option<bool>,
    pub error: Option<String>,
}

/// An apply that ended badly: `authority_refused`, `update_refused` or `update_failed`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ApplyError {
    pub code: &'static str,
    pub message: String,
}

/// The progress of the one apply, as `GET /api/v1/os/update` shows it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ApplyState {
    /// `idle`, `running`, `done` or `failed`.
    pub state: &'static str,
    pub version: Option<u64>,
    pub channel: Option<String>,
    pub started_at: Option<String>,
    pub finished_at: Option<String>,
    /// The slot the update was written to (`a` or `b`), once the updater said so.
    pub slot: Option<String>,
    pub log: Vec<String>,
    pub error: Option<ApplyError>,
}

impl ApplyState {
    pub fn idle() -> Self {
        Self { state: "idle", version: None, channel: None, started_at: None, finished_at: None, slot: None, log: Vec::new(), error: None }
    }

    fn start(version: u64, channel: &str, now: DateTime<Utc>) -> Self {
        Self {
            state: "running",
            version: Some(version),
            channel: Some(channel.to_string()),
            started_at: Some(now.to_rfc3339()),
            ..Self::idle()
        }
    }

    /// One `log <line>` from PID 1 (without the `log ` prefix).
    pub fn push_line(&mut self, line: &str) {
        let line = line.trim_end();
        if line.trim().is_empty() {
            return;
        }
        if let Some(slot) = slot_of(line) {
            self.slot = Some(slot);
        }
        if self.log.len() >= MAX_LOG_LINES {
            self.log.remove(0);
        }
        self.log.push(line.chars().take(500).collect());
    }

    /// PID 1's last line (`exit <code>`, `exit signal <n>`) or none when the connection ended.
    pub fn finish(&mut self, exit: Option<&str>, now: DateTime<Utc>) {
        self.finished_at = Some(now.to_rfc3339());
        match classify(&self.log, exit) {
            Ok(slot) => {
                self.state = "done";
                self.slot = slot.or(self.slot.take());
            }
            Err(e) => {
                self.state = "failed";
                self.error = Some(e);
            }
        }
    }
}

/// `a` or `b` from the updater's `update: active=<slot> confirmed=0 tries=N ...` line.
pub fn slot_of(line: &str) -> Option<String> {
    let rest = line.trim().strip_prefix(UPDATE_PREFIX)?.strip_prefix("active=")?;
    let slot = rest.split_whitespace().next()?;
    matches!(slot, "a" | "b").then(|| slot.to_string())
}

/// How one finished apply ended: the new slot (`Ok(Some("b"))`) or a coded error.
pub fn classify(log: &[String], exit: Option<&str>) -> Result<Option<String>, ApplyError> {
    let Some(exit) = exit else {
        return Err(ApplyError { code: "update_failed", message: "the connection to PID 1 ended before the updater did".into() });
    };
    let slot = log.iter().rev().find_map(|l| slot_of(l));
    if exit == "exit 0" && slot.is_some() {
        return Ok(slot);
    }
    let reason: String = log
        .iter()
        .rev()
        .find_map(|l| l.trim().strip_prefix(FAIL_PREFIX))
        .or_else(|| log.iter().rev().find(|l| l.contains("refused reason=")).map(String::as_str))
        .unwrap_or("allternit-update exited without a result")
        .chars()
        .take(500)
        .collect();
    let code = if authority_refused(&reason) {
        "authority_refused"
    } else if update_refused(&reason) {
        "update_refused"
    } else {
        "update_failed"
    };
    Err(ApplyError { code, message: reason })
}

/// The updater stopped because os/authority did not admit this update.
pub fn authority_refused(reason: &str) -> bool {
    reason.starts_with("authority ")
}

/// The updater refused the release itself: signature, slot, size, rollback or version rule.
pub fn update_refused(reason: &str) -> bool {
    reason.starts_with("refusing the update") || reason.contains("refused reason=")
}

/// Where the updater, init.sock, the ESP and the channel are, and whether an apply runs.
#[derive(Clone)]
pub struct UpdateHost {
    pub bin: PathBuf,
    pub init_sock: PathBuf,
    pub esp: PathBuf,
    pub cmdline: PathBuf,
    pub base: String,
    pub channel: String,
    busy: Arc<AtomicBool>,
    apply: Arc<Mutex<ApplyState>>,
    last_check: Arc<Mutex<Option<LastCheck>>>,
}

impl UpdateHost {
    pub fn new(bin: PathBuf, init_sock: PathBuf, esp: PathBuf, cmdline: PathBuf, base: String, channel: String) -> Self {
        Self {
            bin,
            init_sock,
            esp,
            cmdline,
            base,
            channel,
            busy: Arc::new(AtomicBool::new(false)),
            apply: Arc::new(Mutex::new(ApplyState::idle())),
            last_check: Arc::new(Mutex::new(None)),
        }
    }

    /// The image's updater, init.sock, ESP, `/proc/cmdline` and channel (each env-overridable).
    pub fn system() -> Self {
        let env = |k: &str| std::env::var(k).ok().filter(|v| !v.is_empty());
        Self::new(
            env(UPDATE_BIN_ENV).map_or_else(|| PathBuf::from(DEFAULT_UPDATE_BIN), PathBuf::from),
            env(super::install::INIT_SOCK_ENV).map_or_else(|| PathBuf::from(super::install::DEFAULT_INIT_SOCK), PathBuf::from),
            env(ESP_ENV).map_or_else(|| PathBuf::from(DEFAULT_ESP), PathBuf::from),
            PathBuf::from("/proc/cmdline"),
            env(UPDATE_BASE_ENV).unwrap_or_else(|| DEFAULT_BASE.to_string()),
            env(UPDATE_CHANNEL_ENV).filter(|c| valid_channel(c)).unwrap_or_else(|| DEFAULT_CHANNEL.to_string()),
        )
    }

    /// Take the one apply slot; `None` while another apply runs.
    fn try_busy(&self) -> Option<BusyGuard> {
        self.busy.compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire).ok().map(|_| BusyGuard(self.busy.clone()))
    }

    fn apply_state(&self) -> ApplyState {
        self.apply.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    fn with_apply<R>(&self, f: impl FnOnce(&mut ApplyState) -> R) -> R {
        f(&mut self.apply.lock().unwrap_or_else(|e| e.into_inner()))
    }
}

/// Frees the apply slot when dropped.
struct BusyGuard(Arc<AtomicBool>);

impl Drop for BusyGuard {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

/// The update routes, for [`super::router`].
pub fn router(host: UpdateHost) -> Router<Arc<AppState>> {
    Router::new()
        .route("/api/v1/os/update", get(get_update))
        .route("/api/v1/os/update/check", post(post_check))
        .route(APPLY_PATH, post(post_apply))
        .layer(Extension(host))
}

// ---- pure logic --------------------------------------------------------------------------

/// A release channel name: `[a-z0-9._-]`, 1-32 bytes, not starting with `.` or `-` (the same rule
/// PID 1 applies to the `update` verb).
pub fn valid_channel(c: &str) -> bool {
    !c.is_empty()
        && c.len() <= 32
        && !c.starts_with(['.', '-'])
        && c.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'.' | b'_' | b'-'))
}

/// The monotonic integer version: `7` or `"v7"` (decimal digits, at most 18).
pub fn parse_version(s: &str) -> Option<u64> {
    let t = s.trim();
    let d = t.strip_prefix('v').unwrap_or(t);
    (!d.is_empty() && d.len() <= 18 && d.bytes().all(|b| b.is_ascii_digit())).then(|| d.parse().ok()).flatten()
}

/// The `version` of a `latest.json` body (a JSON integer or `"v7"`), nothing else is read.
pub fn parse_latest(body: &[u8]) -> Result<u64, String> {
    let v: Value = serde_json::from_slice(body).map_err(|e| format!("latest.json is not JSON: {e}"))?;
    match v.get("version") {
        Some(Value::Number(n)) => n.as_u64().ok_or_else(|| "latest.json version is not a non-negative integer".to_string()),
        Some(Value::String(s)) => parse_version(s).ok_or_else(|| "latest.json version is not an integer".to_string()),
        _ => Err("latest.json has no version".into()),
    }
}

/// `<base>/<channel>/latest.json`.
pub fn latest_url(base: &str, channel: &str) -> String {
    format!("{}/{channel}/latest.json", base.trim_end_matches('/'))
}

/// https only, except on a CI boot.
pub fn transport_ok(url: &str, ci: bool) -> bool {
    url.starts_with("https://") || (ci && url.starts_with("http://"))
}

/// True when the kernel command line marks a CI boot.
pub fn is_ci(cmdline: &str) -> bool {
    cmdline.split_whitespace().any(|t| t == CI_TOKEN)
}

/// The running system: the active slot, its tries left and whether it is confirmed, from the
/// boot state file (`active=a|b`, `tries=N`, `confirmed=0|1`).
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct Running {
    pub slot: Option<String>,
    pub tries: Option<u32>,
    pub confirmed: Option<bool>,
    pub version: Option<u64>,
}

pub fn parse_bootstate(text: &str) -> Running {
    let mut r = Running::default();
    for l in text.lines().map(str::trim).filter(|l| !l.starts_with('#')) {
        match l.split_once('=') {
            Some(("active", v)) if matches!(v.trim(), "a" | "b") => r.slot = Some(v.trim().to_string()),
            Some(("tries", v)) => r.tries = v.trim().parse().ok(),
            Some(("confirmed", v)) => r.confirmed = match v.trim() {
                "0" => Some(false),
                "1" => Some(true),
                _ => None,
            },
            _ => {}
        }
    }
    r
}

/// The `version` string of an installed `manifest-<slot>.json`.
pub fn manifest_version(json: &[u8]) -> Option<u64> {
    let v: Value = serde_json::from_slice(json).ok()?;
    match v.get("version")? {
        Value::String(s) => parse_version(s),
        Value::Number(n) => n.as_u64(),
        _ => None,
    }
}

/// Read the running slot and its version from the ESP (read-only). Fields stay `None` when the
/// files are not readable by this process.
pub fn read_running(esp: &Path) -> Running {
    let dir = esp.join("allternit");
    let mut r = std::fs::read_to_string(dir.join("bootstate")).map(|t| parse_bootstate(&t)).unwrap_or_default();
    if let Some(slot) = &r.slot {
        r.version = std::fs::read(dir.join(format!("manifest-{slot}.json"))).ok().and_then(|b| manifest_version(&b));
    }
    r
}

/// An update goes on only to a version greater than the running one (D12); unknown running
/// version: the updater's own rule decides.
pub fn newer(version: u64, current: Option<u64>) -> bool {
    current.is_none_or(|c| version > c)
}

/// The value the presence proof is bound to, so a proof for one version never applies another.
pub fn presence_bound(version: u64) -> String {
    format!("{TOOL}:{version}")
}

/// The person gate. `Ok` is the osp1 half (bound to this version) to hand to PID 1; `Err` carries
/// the refusal code (`person_required` or `presence_invalid`).
pub fn person_gate(human: bool, proof: Option<&str>, secret: Option<&str>, mode: &OsMode, version: u64, now: i64) -> Result<String, &'static str> {
    let proof = proof.map(str::trim).unwrap_or("");
    if !human || proof.is_empty() {
        return Err("person_required");
    }
    let Some(secret) = secret else {
        return Err("presence_invalid");
    };
    presence::verify_bound_person_in(mode, secret, proof, APPLY_METHOD, APPLY_PATH, &presence_bound(version), now).ok_or("presence_invalid")
}

/// The init.sock request line (os/init `control.rs`): `update <channel> <version> <osp1>`.
pub fn init_request_line(channel: &str, version: u64, osp1: &str) -> String {
    format!("update {channel} {version} {osp1}\n")
}

/// PID 1 did not start the updater: its first reply line (`busy`, `unsupported`, `denied`,
/// `unknown`, `failed ...`, or `no answer`).
#[derive(Debug, PartialEq, Eq)]
pub struct InitRefusal(pub String);

/// The first reply line: `Ok` for `ok`, else the refusal.
pub fn parse_first_line(line: &str) -> Result<(), InitRefusal> {
    match line.trim() {
        "ok" => Ok(()),
        "" => Err(InitRefusal("no answer".into())),
        other => Err(InitRefusal(other.chars().take(200).collect())),
    }
}

/// One line after `ok`: a `log` line, the `exit` line, or neither.
#[derive(Debug, PartialEq, Eq)]
pub enum Line<'a> {
    Log(&'a str),
    Exit(&'a str),
    Other,
}

pub fn parse_line(line: &str) -> Line<'_> {
    let line = line.trim_end_matches(['\r', '\n']);
    if let Some(rest) = line.strip_prefix("log ") {
        Line::Log(rest)
    } else if line.starts_with("exit ") {
        Line::Exit(line.trim())
    } else {
        Line::Other
    }
}

/// The `{ "error": ... }` mapping of a PID 1 refusal: (status, code, message).
pub fn refusal_error(line: &str) -> (StatusCode, &'static str, String) {
    match line {
        "busy" => (StatusCode::CONFLICT, "busy", "an update or an install is already running".into()),
        "unsupported" => (StatusCode::NOT_IMPLEMENTED, "unsupported", "allternit-update is not installed on this system".into()),
        other => (StatusCode::INTERNAL_SERVER_ERROR, "update_failed", format!("PID 1 did not start the updater: {other}")),
    }
}

// ---- talking to PID 1 --------------------------------------------------------------------

/// Which way the start of one run went, sent back to the request while the run goes on.
#[derive(Debug)]
pub enum Started {
    Running,
    Refused(InitRefusal),
    Io(std::io::ErrorKind, String),
}

/// Send the `update` line to PID 1, report the first reply on `started`, then stream every
/// `log` line into `apply` until the `exit` line (or the connection ends). Blocking. Returns the
/// exit line, `None` when the connection ended without one.
#[cfg(unix)]
pub fn run_update_via_init(sock: &Path, line: &str, apply: &Mutex<ApplyState>, started: tokio::sync::oneshot::Sender<Started>) -> Option<String> {
    let stream = match std::os::unix::net::UnixStream::connect(sock) {
        Ok(s) => s,
        Err(e) => {
            let _ = started.send(Started::Io(e.kind(), format!("init.sock: {e}")));
            return None;
        }
    };
    let _ = stream.set_read_timeout(Some(INIT_READ_TIMEOUT));
    if let Err(e) = (&stream).write_all(line.as_bytes()) {
        let _ = started.send(Started::Io(e.kind(), format!("init.sock: {e}")));
        return None;
    }
    let mut reader = BufReader::new(&stream);
    let mut first = String::new();
    let _ = reader.read_line(&mut first);
    if let Err(r) = parse_first_line(&first) {
        let _ = started.send(Started::Refused(r));
        return None;
    }
    let _ = started.send(Started::Running);
    let mut exit = None;
    let mut buf = String::new();
    loop {
        buf.clear();
        match reader.read_line(&mut buf) {
            Ok(0) | Err(_) => break,
            Ok(_) => match parse_line(&buf) {
                Line::Log(l) => apply.lock().unwrap_or_else(|e| e.into_inner()).push_line(l),
                Line::Exit(e) => {
                    exit = Some(e.to_string());
                    break;
                }
                Line::Other => {}
            },
        }
    }
    exit
}

// ---- receipts and answers ----------------------------------------------------------------

/// Write the signed check receipt of a refusal or a forward. `None` when it could not be written;
/// the call is refused (or goes on) either way.
#[allow(clippy::too_many_arguments)]
pub fn write_receipt(db: &DbHandle, signer: &ReceiptSigner, principal: &str, tenant: &str, decision: &str, code: &str, reason: &str, target: &str, now: DateTime<Utc>) -> Option<String> {
    let payload = json!({
        "event": "check", "tool": TOOL, "surface": "tool", "action_class": "irreversible",
        "classified_by": "host_override", "rule": "human_only", "code": code, "target": target,
        "reason": reason, "admitted_by": "os/authority",
    });
    let mut conn = db.connect().ok()?;
    let input = ReceiptInput {
        run_id: "os:update",
        principal,
        tenant,
        kind: ReceiptKind::Check,
        schema_id: CHECK_SCHEMA_ID,
        decision,
        payload,
        idempotency_key: None,
    };
    match append(&mut conn, signer, input, now) {
        Ok(id) => Some(id),
        Err(e) => {
            tracing::warn!(code = ?e.code, error = %e.message, decision, "os update: could not write the receipt");
            None
        }
    }
}

fn refusal_message(code: &str) -> &'static str {
    match code {
        "presence_invalid" => "Updating replaces the system: the device passcode check did not verify. Enter the passcode again.",
        "not_newer" => "That version is not newer than the one running now.",
        _ => "Updating replaces the system, so only a person at this device can start it, with the device passcode.",
    }
}

/// The kernel refusal shape (as `Decision::Deny`), 403 (409 for `not_newer`).
fn refusal(status: StatusCode, code: &str, receipt_id: Option<String>) -> Response {
    let body = json!({
        "code": code, "error": "denied by the authority kernel", "message": refusal_message(code),
        "receipt_id": receipt_id, "action_class": "irreversible",
    });
    (status, Json(body)).into_response()
}

fn err(status: StatusCode, code: &str, message: impl Into<String>) -> Response {
    (status, Json(json!({ "error": { "code": code, "message": message.into() } }))).into_response()
}

/// The `GET /api/v1/os/update` body.
pub fn status_body(host: &UpdateHost, running: &Running, last: Option<&LastCheck>, apply: &ApplyState) -> Value {
    json!({
        "current_version": running.version, "slot": running.slot, "confirmed": running.confirmed, "tries": running.tries,
        "channel": host.channel, "last_check": last, "apply": apply,
    })
}

// ---- handlers ----------------------------------------------------------------------------

async fn get_update(Extension(h): Extension<UpdateHost>) -> Response {
    let esp = h.esp.clone();
    let running = tokio::task::spawn_blocking(move || read_running(&esp)).await.unwrap_or_default();
    let last = h.last_check.lock().unwrap_or_else(|e| e.into_inner()).clone();
    Json(status_body(&h, &running, last.as_ref(), &h.apply_state())).into_response()
}

#[derive(Deserialize, Default)]
struct CheckBody {
    channel: Option<String>,
}

async fn post_check(Extension(h): Extension<UpdateHost>, body: Option<Json<CheckBody>>) -> Response {
    let channel = body.and_then(|Json(b)| b.channel).unwrap_or_else(|| h.channel.clone());
    if !valid_channel(&channel) {
        return err(StatusCode::BAD_REQUEST, "invalid_channel", "the channel must be 1 to 32 characters of a-z, 0-9, '.', '_' or '-'");
    }
    let ci = is_ci(&std::fs::read_to_string(&h.cmdline).unwrap_or_default());
    let url = latest_url(&h.base, &channel);
    if !transport_ok(&url, ci) {
        return err(StatusCode::INTERNAL_SERVER_ERROR, "check_failed", "the update channel must be served over https");
    }
    let esp = h.esp.clone();
    let running = tokio::task::spawn_blocking(move || read_running(&esp)).await.unwrap_or_default();
    let now = Utc::now();
    let fetched = fetch_latest(&url).await;
    let last = match &fetched {
        Ok(latest) => LastCheck {
            channel: channel.clone(),
            checked_at: now.to_rfc3339(),
            latest_version: Some(*latest),
            update_available: Some(newer(*latest, running.version)),
            error: None,
        },
        Err(e) => LastCheck { channel: channel.clone(), checked_at: now.to_rfc3339(), latest_version: None, update_available: None, error: Some(e.clone()) },
    };
    *h.last_check.lock().unwrap_or_else(|e| e.into_inner()) = Some(last.clone());
    match fetched {
        Ok(latest) => Json(json!({
            "channel": channel, "current_version": running.version, "latest_version": latest,
            "update_available": last.update_available, "checked_at": last.checked_at,
        }))
        .into_response(),
        Err(e) => err(StatusCode::BAD_GATEWAY, "check_failed", e),
    }
}

async fn fetch_latest(url: &str) -> Result<u64, String> {
    let client = reqwest::Client::builder().timeout(CHECK_TIMEOUT).build().map_err(|e| format!("http client: {e}"))?;
    let resp = client.get(url).send().await.map_err(|e| format!("could not reach the update channel: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("the update channel answered {}", resp.status()));
    }
    let bytes = resp.bytes().await.map_err(|e| format!("could not read latest.json: {e}"))?;
    if bytes.len() > MAX_LATEST_BYTES {
        return Err("latest.json is too large".into());
    }
    parse_latest(&bytes)
}

#[derive(Deserialize)]
struct ApplyBody {
    version: u64,
    channel: Option<String>,
}

async fn post_apply(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    Extension(h): Extension<UpdateHost>,
    credential: Option<Extension<CredentialContext>>,
    headers: HeaderMap,
    Json(body): Json<ApplyBody>,
) -> Response {
    apply(&state, &user, &h, credential.is_some(), &headers, body).await
}

/// Write a refusal receipt off the async workers; `None` when it could not be written.
async fn receipt(state: &Arc<AppState>, user: &AuthUser, decision: &'static str, code: &'static str, target: String) -> Option<String> {
    let data_dir = state.db.path().parent().map(Path::to_path_buf).unwrap_or_else(|| PathBuf::from("."));
    let signer = crate::authority::tokens::kernel_signer(&data_dir).ok()?;
    let (db, principal, tenant) = (state.db.clone(), user.user_id.clone(), crate::authority::kernel_scope(user));
    let why = if decision == "forwarded" {
        "A person at this device confirmed with the device passcode; os/authority admits or refuses the update."
    } else {
        refusal_message(code)
    };
    tokio::task::spawn_blocking(move || write_receipt(&db, &signer, &principal, &tenant, decision, code, why, &target, Utc::now())).await.ok().flatten()
}

async fn apply(state: &Arc<AppState>, user: &AuthUser, h: &UpdateHost, api_credential: bool, headers: &HeaderMap, body: ApplyBody) -> Response {
    let version = body.version;
    let target = presence_bound(version);
    let channel = body.channel.unwrap_or_else(|| h.channel.clone());
    if !valid_channel(&channel) {
        return err(StatusCode::BAD_REQUEST, "invalid_channel", "the channel must be 1 to 32 characters of a-z, 0-9, '.', '_' or '-'");
    }
    if version == 0 || version > 999_999_999_999_999_999 {
        return err(StatusCode::BAD_REQUEST, "invalid_version", "version must be the release's integer version");
    }

    // 1. A person at this device, with a presence proof for this version.
    let (caller, _) = crate::authority::routes::caller_and_proof(state, headers, user, api_credential).await;
    let proof = headers.get(presence::PRESENCE_PROOF_HEADER).and_then(|v| v.to_str().ok());
    let secret = crate::subscription_routes::desktop_proof_secret();
    let gate = person_gate(caller.kind == CallerKind::Human, proof, secret, &presence::os_mode(), version, Utc::now().timestamp());
    let osp1 = match gate {
        Ok(p) => p,
        Err(code) => {
            tracing::warn!(code, kind = ?caller.kind, "os update: refused without a person's presence proof");
            let id = receipt(state, user, "denied", code, target).await;
            return refusal(StatusCode::FORBIDDEN, code, id);
        }
    };

    // 2. The updater and PID 1 are there.
    if !h.bin.is_file() {
        return err(StatusCode::NOT_IMPLEMENTED, "unsupported", format!("{} is not installed on this system", h.bin.display()));
    }
    if !h.init_sock.exists() {
        return err(StatusCode::NOT_IMPLEMENTED, "unsupported", format!("{} is not there: updating runs through PID 1 in the AllternitOS image", h.init_sock.display()));
    }

    // 3. One apply at a time.
    let Some(guard) = h.try_busy() else {
        let id = receipt(state, user, "denied", "busy", target).await;
        let mut r = err(StatusCode::CONFLICT, "busy", "an update is already running");
        if let Some(id) = id {
            // The refusal receipt rides in the body next to the error.
            r = (StatusCode::CONFLICT, Json(json!({ "error": { "code": "busy", "message": "an update is already running" }, "receipt_id": id }))).into_response();
        }
        return r;
    };

    // 4. Newer than what runs now.
    let esp = h.esp.clone();
    let running = tokio::task::spawn_blocking(move || read_running(&esp)).await.unwrap_or_default();
    if !newer(version, running.version) {
        let id = receipt(state, user, "denied", "not_newer", target).await;
        return refusal(StatusCode::CONFLICT, "not_newer", id);
    }

    // 5. Receipt: this person's request goes on to os/authority, the kernel for updates (D10).
    let receipt_id = receipt(state, user, "forwarded", "forwarded_to_os_authority", target.clone()).await;

    // 6. Run it through PID 1 in its own task: the task owns the busy guard until PID 1 reports
    //    the updater's exit, and a dropped request does not stop it.
    h.with_apply(|a| *a = ApplyState::start(version, &channel, Utc::now()));
    let (tx, rx) = tokio::sync::oneshot::channel();
    let (sock, line, shared) = (h.init_sock.clone(), init_request_line(&channel, version, &osp1), h.apply.clone());
    let (st, usr, tgt) = (state.clone(), user.clone(), target);
    let host = h.clone();
    tokio::spawn(async move {
        let _guard = guard;
        let exit = tokio::task::spawn_blocking(move || run_update_via_init(&sock, &line, &shared, tx)).await.ok().flatten();
        let ended = host.with_apply(|a| {
            if a.state != "running" {
                return None;
            }
            a.finish(exit.as_deref(), Utc::now());
            a.error.clone()
        });
        if let Some(e) = ended {
            tracing::warn!(code = e.code, reason = %e.message, "os update: the update did not finish");
            if matches!(e.code, "authority_refused" | "update_refused") {
                let code: &'static str = e.code;
                receipt(&st, &usr, "denied", code, tgt).await;
            }
        }
    });
    match rx.await {
        Ok(Started::Running) => (StatusCode::ACCEPTED, Json(json!({ "accepted": true, "version": version, "channel": channel, "receipt_id": receipt_id }))).into_response(),
        Ok(Started::Refused(InitRefusal(line))) => {
            h.with_apply(|a| *a = ApplyState::idle());
            let (status, code, message) = refusal_error(&line);
            err(status, code, message)
        }
        Ok(Started::Io(kind, m)) => {
            h.with_apply(|a| *a = ApplyState::idle());
            if matches!(kind, std::io::ErrorKind::NotFound | std::io::ErrorKind::Unsupported) {
                err(StatusCode::NOT_IMPLEMENTED, "unsupported", m)
            } else {
                err(StatusCode::INTERNAL_SERVER_ERROR, "update_failed", m)
            }
        }
        Err(_) => {
            h.with_apply(|a| *a = ApplyState::idle());
            err(StatusCode::INTERNAL_SERVER_ERROR, "update_failed", "the update task ended before PID 1 answered")
        }
    }
}

#[cfg(not(unix))]
pub fn run_update_via_init(_sock: &Path, _line: &str, _apply: &Mutex<ApplyState>, started: tokio::sync::oneshot::Sender<Started>) -> Option<String> {
    let _ = started.send(Started::Io(std::io::ErrorKind::Unsupported, "AllternitOS requires a Unix host".into()));
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::authority::os_person::tests::{key, mint as mint_osp1, mint_bound, NOW};

    const SECRET: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
    const OSP1: &str = "osp1.acct_0123456789abcdef.1.2.ab.cd";

    fn proof_for(version: u64, sk: &ed25519_dalek::SigningKey) -> String {
        let hmac = presence::mint_autonomy(SECRET, APPLY_METHOD, APPLY_PATH, &presence_bound(version), NOW + 60);
        format!("{hmac}~{}", mint_bound(sk, NOW, NOW + 60, &presence_bound(version)))
    }

    fn host() -> UpdateHost {
        UpdateHost::new("/nonexistent/allternit-update".into(), "/nonexistent/init.sock".into(), "/nonexistent/esp".into(), "/nonexistent/cmdline".into(), DEFAULT_BASE.into(), "stable".into())
    }

    fn lines(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn channels_versions_and_urls() {
        for ok in ["stable", "beta", "nightly-2", "a.b_c"] {
            assert!(valid_channel(ok), "{ok}");
        }
        for bad in ["", "Stable", "../x", "-x", ".x", "a b", "a/b", &"x".repeat(33)] {
            assert!(!valid_channel(bad), "{bad:?}");
        }
        assert_eq!(parse_version("7"), Some(7));
        assert_eq!(parse_version("v7"), Some(7));
        assert_eq!(parse_version(" 12 "), Some(12));
        for bad in ["", "v", "7.1", "-1", "vv7", "1234567890123456789"] {
            assert_eq!(parse_version(bad), None, "{bad:?}");
        }
        assert_eq!(latest_url("https://x.test/rel/", "stable"), "https://x.test/rel/stable/latest.json");
        assert!(transport_ok("https://x.test/a", false));
        assert!(!transport_ok("http://10.0.2.2/a", false), "http only on a CI boot");
        assert!(transport_ok("http://10.0.2.2/a", true));
        assert!(!transport_ok("ftp://x", true));
        assert!(is_ci("quiet allternit.ci=1 x") && !is_ci("quiet xallternit.ci=1") && !is_ci(""));
    }

    #[test]
    fn latest_json_gives_its_integer_version() {
        assert_eq!(parse_latest(br#"{"version": 7, "parts": []}"#), Ok(7));
        assert_eq!(parse_latest(br#"{"version": "v8"}"#), Ok(8));
        for bad in [&br#"{"version": -1}"#[..], br#"{"version": 1.5}"#, br#"{"version": "x"}"#, br#"{}"#, b"not json", br#"{"version": null}"#] {
            assert!(parse_latest(bad).is_err(), "{}", String::from_utf8_lossy(bad));
        }
    }

    #[test]
    fn the_running_system_comes_from_the_esp_files() {
        let r = parse_bootstate("# AllternitOS A/B boot state\nactive=b\ntries=2\nconfirmed=0\n");
        assert_eq!(r, Running { slot: Some("b".into()), tries: Some(2), confirmed: Some(false), version: None });
        assert_eq!(parse_bootstate("active=c\nconfirmed=7\n"), Running::default());
        assert_eq!(manifest_version(br#"{"version":"7","slot":"b"}"#), Some(7));
        assert_eq!(manifest_version(br#"{"version":7}"#), Some(7));
        assert_eq!(manifest_version(br#"{"version":"seven"}"#), None);

        let d = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(d.path().join("allternit")).unwrap();
        std::fs::write(d.path().join("allternit/bootstate"), "active=a\ntries=3\nconfirmed=1\n").unwrap();
        std::fs::write(d.path().join("allternit/manifest-a.json"), r#"{"version":"v5"}"#).unwrap();
        let r = read_running(d.path());
        assert_eq!((r.slot.as_deref(), r.version, r.confirmed, r.tries), (Some("a"), Some(5), Some(true), Some(3)));
        assert_eq!(read_running(Path::new("/nonexistent/esp")), Running::default(), "unreadable: unknown, not an error");
    }

    #[test]
    fn only_a_greater_version_goes_on() {
        assert!(newer(6, Some(5)));
        assert!(!newer(5, Some(5)));
        assert!(!newer(4, Some(5)));
        assert!(newer(1, None), "unknown running version: the updater's own rule decides");
    }

    #[test]
    fn no_proof_or_a_bad_proof_is_refused_and_a_good_one_passes() {
        let sk = key(9);
        let on = OsMode::On(Some(sk.verifying_key()));
        let good = proof_for(7, &sk);
        assert_eq!(person_gate(true, None, Some(SECRET), &on, 7, NOW + 1), Err("person_required"));
        assert_eq!(person_gate(true, Some("  "), Some(SECRET), &on, 7, NOW + 1), Err("person_required"));
        assert_eq!(person_gate(false, Some(&good), Some(SECRET), &on, 7, NOW + 1), Err("person_required"), "a machine caller");
        let osp1 = good.split('~').nth(1).unwrap().to_string();
        assert_eq!(person_gate(true, Some(&good), Some(SECRET), &on, 7, NOW + 1), Ok(osp1), "the bound osp1 half goes on to PID 1");
        let plain = format!("{}~{}", good.split('~').next().unwrap(), mint_osp1(&sk, NOW, NOW + 60));
        assert_eq!(person_gate(true, Some(&plain), Some(SECRET), &on, 7, NOW + 1), Err("presence_invalid"), "unbound osp1");
        let other = format!("{}~{}", good.split('~').next().unwrap(), mint_bound(&sk, NOW, NOW + 60, &presence_bound(8)));
        assert_eq!(person_gate(true, Some(&other), Some(SECRET), &on, 7, NOW + 1), Err("presence_invalid"), "osp1 for another version");
        assert_eq!(person_gate(true, Some(&good), Some(SECRET), &on, 8, NOW + 1), Err("presence_invalid"), "bound to its version");
        assert_eq!(person_gate(true, Some(&good), Some(SECRET), &OsMode::Off, 7, NOW + 1), Err("presence_invalid"), "OS host only");
        assert_eq!(person_gate(true, Some(&good), None, &on, 7, NOW + 1), Err("presence_invalid"), "no Desktop secret");
        assert_eq!(person_gate(true, Some(good.split('~').next().unwrap()), Some(SECRET), &on, 7, NOW + 1), Err("presence_invalid"), "no passcode half in OS host");
        assert_eq!(person_gate(true, Some(&good), Some(SECRET), &on, 7, NOW + 120), Err("presence_invalid"), "expired");
        // An install proof (other path, other bound) never updates.
        let install = format!(
            "{}~{}",
            presence::mint_autonomy(SECRET, "POST", super::super::install::INSTALL_PATH, "os.install:nvme0n1", NOW + 60),
            mint_bound(&sk, NOW, NOW + 60, "os.install:nvme0n1")
        );
        assert_eq!(person_gate(true, Some(&install), Some(SECRET), &on, 7, NOW + 1), Err("presence_invalid"));
    }

    #[test]
    fn a_refusal_writes_a_signed_receipt_and_carries_it() {
        let db = DbHandle::new_memory().unwrap();
        let signer = ReceiptSigner::from_seed([7u8; 32]);
        let now = crate::authority::tokens::parse_ts("2026-12-20T12:00:00Z").unwrap();
        let id = write_receipt(&db, &signer, "user_owner", "default", "denied", "person_required", refusal_message("person_required"), "os.update:7", now).expect("receipt written");
        let (decision, payload): (String, String) = db
            .connect()
            .unwrap()
            .query_row("SELECT decision, payload FROM kernel_receipts WHERE kind = 'check' ORDER BY idx DESC LIMIT 1", [], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap();
        assert_eq!(decision, "denied");
        let payload: Value = serde_json::from_str(&payload).unwrap();
        assert_eq!((payload["tool"].as_str(), payload["code"].as_str(), payload["target"].as_str()), (Some("os.update"), Some("person_required"), Some("os.update:7")));
        assert_eq!(payload["action_class"], "irreversible");
        assert_eq!(refusal(StatusCode::FORBIDDEN, "person_required", Some(id)).status(), StatusCode::FORBIDDEN);
        assert_eq!(refusal(StatusCode::CONFLICT, "not_newer", None).status(), StatusCode::CONFLICT);
    }

    #[test]
    fn the_init_request_carries_channel_version_and_proof_only() {
        assert_eq!(init_request_line("stable", 7, OSP1), format!("update stable 7 {OSP1}\n"));
        assert_eq!(init_request_line("beta", 12, OSP1).lines().count(), 1);
    }

    #[test]
    fn init_replies_parse_line_by_line() {
        assert_eq!(parse_first_line("ok\n"), Ok(()));
        assert_eq!(parse_first_line("busy\n"), Err(InitRefusal("busy".into())));
        assert_eq!(parse_first_line(""), Err(InitRefusal("no answer".into())));
        assert_eq!(parse_first_line("denied"), Err(InitRefusal("denied".into())));
        assert_eq!(parse_line("log update: manifest ok slot=b version=7\n"), Line::Log("update: manifest ok slot=b version=7"));
        assert_eq!(parse_line("exit 0\n"), Line::Exit("exit 0"));
        assert_eq!(parse_line("exit signal 9"), Line::Exit("exit signal 9"));
        assert_eq!(parse_line("noise"), Line::Other);
        assert_eq!(refusal_error("busy").0, StatusCode::CONFLICT);
        assert_eq!(refusal_error("unsupported").0, StatusCode::NOT_IMPLEMENTED);
        assert_eq!(refusal_error("failed spawn").1, "update_failed");
    }

    #[test]
    fn an_apply_ends_done_or_failed_by_the_updaters_lines() {
        let ok = lines(&[
            "update: authority ALLOW action=os.update:7",
            "update: manifest ok slot=b version=7",
            "update: wrote slot=b bytes=100 to /dev/vda3",
            "update: active=b confirmed=0 tries=3 (reboot to try it; falls back to slot a if it fails)",
        ]);
        assert_eq!(classify(&ok, Some("exit 0")), Ok(Some("b".into())));
        assert_eq!(slot_of("update: active=a confirmed=0 tries=3"), Some("a".into()));
        assert_eq!(slot_of("update: active=z"), None);
        assert!(classify(&ok, Some("exit 1")).is_err(), "a done line with a bad exit is not a success");
        assert!(classify(&ok[..3], Some("exit 0")).is_err(), "exit 0 without the active line is not a success");
        assert_eq!(classify(&ok, None).unwrap_err().code, "update_failed");

        let denied = lines(&["update: FAIL authority decision DENY for os.update (person_proof_used); the update needs a fresh device passcode proof for this version"]);
        assert_eq!(classify(&denied, Some("exit 1")).unwrap_err().code, "authority_refused");
        let rollback = lines(&["update: refused reason=rollback latest=5 running=5"]);
        assert_eq!(classify(&rollback, Some("exit 1")).unwrap_err().code, "update_refused");
        let sig = lines(&["update: FAIL refusing the update: manifest signature does not verify"]);
        let e = classify(&sig, Some("exit 1")).unwrap_err();
        assert_eq!((e.code, e.message.as_str()), ("update_refused", "refusing the update: manifest signature does not verify"));
        let other = lines(&["update: FAIL write /dev/vda3 at 0: No space left on device"]);
        assert_eq!(classify(&other, Some("exit 1")).unwrap_err().code, "update_failed");
        assert_eq!(classify(&[], Some("exit 1")).unwrap_err().message, "allternit-update exited without a result");
    }

    #[test]
    fn progress_accumulates_and_finishes() {
        let now = crate::authority::tokens::parse_ts("2026-12-20T12:00:00Z").unwrap();
        let mut a = ApplyState::start(7, "stable", now);
        assert_eq!((a.state, a.version, a.channel.as_deref()), ("running", Some(7), Some("stable")));
        a.push_line("update: manifest ok slot=b version=7");
        a.push_line("   ");
        a.push_line("update: active=b confirmed=0 tries=3");
        assert_eq!((a.log.len(), a.slot.as_deref()), (2, Some("b")));
        a.finish(Some("exit 0"), now);
        assert_eq!((a.state, a.slot.as_deref(), a.error.is_none()), ("done", Some("b"), true));
        assert!(a.finished_at.is_some());

        let mut f = ApplyState::start(7, "stable", now);
        f.push_line("update: FAIL authority decision DENY for os.update (person_proof_used)");
        f.finish(Some("exit 1"), now);
        assert_eq!((f.state, f.error.as_ref().map(|e| e.code)), ("failed", Some("authority_refused")));

        let mut long = ApplyState::idle();
        for i in 0..(MAX_LOG_LINES + 25) {
            long.push_line(&format!("line {i}"));
        }
        assert_eq!(long.log.len(), MAX_LOG_LINES);
        assert_eq!(long.log.last().map(String::as_str), Some("line 224"), "the newest lines are kept");
    }

    #[test]
    fn one_apply_at_a_time() {
        let h = host();
        let g = h.try_busy().expect("free");
        assert!(h.try_busy().is_none(), "a second apply is busy");
        assert!(h.clone().try_busy().is_none(), "clones share the slot");
        drop(g);
        assert!(h.try_busy().is_some(), "freed when the first ends");
    }

    #[test]
    fn the_status_body_has_the_shape_the_settings_screen_reads() {
        let h = host();
        let running = Running { slot: Some("a".into()), tries: Some(3), confirmed: Some(true), version: Some(5) };
        let last = LastCheck { channel: "stable".into(), checked_at: "2026-12-20T12:00:00+00:00".into(), latest_version: Some(7), update_available: Some(true), error: None };
        let b = status_body(&h, &running, Some(&last), &ApplyState::idle());
        assert_eq!((b["current_version"].as_u64(), b["slot"].as_str(), b["channel"].as_str()), (Some(5), Some("a"), Some("stable")));
        assert_eq!((b["last_check"]["latest_version"].as_u64(), b["last_check"]["update_available"].as_bool()), (Some(7), Some(true)));
        assert_eq!(b["apply"]["state"], "idle");
        assert!(b["apply"]["error"].is_null() && b["apply"]["log"].as_array().unwrap().is_empty());
        let none = status_body(&h, &Running::default(), None, &ApplyState::idle());
        assert!(none["current_version"].is_null() && none["last_check"].is_null(), "unknown, not an error");
    }

    #[cfg(unix)]
    #[test]
    fn a_run_through_a_fake_pid_1_streams_log_lines_and_the_exit() {
        use std::io::{Read, Write as _};
        let d = tempfile::tempdir().unwrap();
        let sock = d.path().join("init.sock");
        let l = std::os::unix::net::UnixListener::bind(&sock).unwrap();
        let t = std::thread::spawn(move || {
            let (mut s, _) = l.accept().unwrap();
            let mut got = [0u8; 256];
            let n = s.read(&mut got).unwrap();
            s.write_all(b"ok\nlog update: manifest ok slot=b version=7\nlog update: active=b confirmed=0 tries=3\nexit 0\n").unwrap();
            String::from_utf8_lossy(&got[..n]).into_owned()
        });
        let apply = Mutex::new(ApplyState::start(7, "stable", Utc::now()));
        let (tx, rx) = tokio::sync::oneshot::channel();
        let exit = run_update_via_init(&sock, &init_request_line("stable", 7, OSP1), &apply, tx);
        assert_eq!(exit.as_deref(), Some("exit 0"));
        assert!(matches!(rx.blocking_recv(), Ok(Started::Running)));
        assert_eq!(t.join().unwrap(), format!("update stable 7 {OSP1}\n"));
        let mut a = apply.into_inner().unwrap();
        a.finish(exit.as_deref(), Utc::now());
        assert_eq!((a.state, a.slot.as_deref(), a.log.len()), ("done", Some("b"), 2));
    }

    #[cfg(unix)]
    #[test]
    fn a_fake_pid_1_that_says_busy_is_a_refusal_and_a_missing_socket_is_an_io_error() {
        use std::io::Write as _;
        let d = tempfile::tempdir().unwrap();
        let sock = d.path().join("init.sock");
        let l = std::os::unix::net::UnixListener::bind(&sock).unwrap();
        let t = std::thread::spawn(move || {
            let (mut s, _) = l.accept().unwrap();
            s.write_all(b"busy\n").unwrap();
        });
        let apply = Mutex::new(ApplyState::idle());
        let (tx, rx) = tokio::sync::oneshot::channel();
        assert_eq!(run_update_via_init(&sock, "update stable 7 x\n", &apply, tx), None);
        assert!(matches!(rx.blocking_recv(), Ok(Started::Refused(InitRefusal(l))) if l == "busy"));
        t.join().unwrap();
        let (tx, rx) = tokio::sync::oneshot::channel();
        assert_eq!(run_update_via_init(&d.path().join("none.sock"), "x\n", &apply, tx), None);
        assert!(matches!(rx.blocking_recv(), Ok(Started::Io(std::io::ErrorKind::NotFound, _))));
    }
}
