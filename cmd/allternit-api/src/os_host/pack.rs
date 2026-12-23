//! Model pack for AllternitOS (plan step 156a, decision D13). The work is done by
//! `allternit-pack` (os/pack, step 154): signed manifest, resumable sha256-checked downloads into
//! `/state/models/{a,b}/`, the A/B registry. These routes show the pack to the person (the
//! onboarding Models step 156b and Control Center), start one install and pause it.
//!
//! | Route | Answer |
//! |---|---|
//! | `GET  /api/v1/os/pack` | 200 `{ supported, manifest, manifest_error, active, target_slot, slots, progress, job }` |
//! | `POST /api/v1/os/pack/start` `{ digest, optional?, accept_gated? }` | 202 `{ accepted: true, digest, optional, receipt_id }` |
//! | `POST /api/v1/os/pack/pause` | 200 `{ paused: true }` |
//!
//! Errors use the `{ "error": { code, message } }` shape of the other `/api/v1/os/*` routes;
//! person-gate refusals use the kernel refusal shape (`{ code, error, message, receipt_id, ... }`).
//!
//! **GET is read-only and needs no proof and no root.** The manifest comes from
//! `allternit-pack verify --json` (it reads `/etc/allternit/pack/base.toml` and its signature, which
//! uid 903 may read; the signature is checked there). Progress and the registry are read straight
//! from `/state/models` (init makes the root 0755; allternit-pack makes its slot directories 0755 and
//! its files world-readable, so uid 903 reads them without root). Nothing is written.
//!
//! **Start is human-only and runs as root through PID 1 (D10).** In order:
//! 1. **Person.** The caller must be a person and send `x-allternit-presence-proof:
//!    <v1 HMAC>~<osp1>` minted by Electron main for this start after the device passcode prompt,
//!    both halves bound to [`presence_bound`] (`os.pack.install:<digest>`, the digest from the
//!    request body): the HMAC half with method `POST` and path [`START_PATH`], the osp1 half signed
//!    by os/authority with a `bound:` line. No proof or a machine caller: 403 `person_required`; a
//!    proof that does not verify: 403 `presence_invalid`. Each refusal writes a signed check
//!    receipt (decision `denied`) first.
//! 2. **Host.** 501 `unsupported` without the pack binary or init.sock.
//! 3. **One at a time.** 409 `busy` while a job runs (this one, an install or an update: PID 1
//!    has one root job slot). Refusal receipt.
//! 4. **Receipt** (decision `forwarded`), then the init.sock `pack` verb (os/init `control.rs`):
//!    `pack <digest> <osp1> [optional] [gated]`. PID 1 runs `allternit-pack install --expect-digest
//!    <digest> --person-proof-fd N [--optional] [--accept-gated]` as root; os/authority admits
//!    `os.pack.install:<digest>` (fresh, single use) before anything is downloaded, and the tool
//!    refuses a manifest whose digest is not exactly the approved one.
//!
//! The POST answers 202 as soon as PID 1 accepted the job; poll `GET`. The run is its own task: a
//! dropped request never interrupts a download, and the busy flag is held until PID 1 reports the
//! tool's exit.
//!
//! **Pause** sends init.sock `pack-pause`: PID 1 SIGTERMs the pack job (only a pack job). The job
//! then reads `paused` (not `failed`); the `.part` files stay. **Resume = POST start again**
//! (a new passcode proof, as every start needs one); the download continues from the partial
//! files with HTTP Range. Pause with nothing running: 409 `not_running`.
//!
//! `job` is `{ state: idle|running|paused|done|failed, digest, optional, started_at, finished_at,
//! log: [..], error: { code, message } | null }`. A failure ends `failed` with `error.code`
//! `authority_refused`, `insufficient_disk`, `pack_refused` (signature, unverified or gated model,
//! digest, hash or version rule) or `pack_failed`. Job state lives in this process: a restart of
//! allternit-api forgets a finished job, while a running job is still tracked by PID 1 (a second
//! start answers `busy`) and its progress still shows from the files.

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
use serde_json::{json, Map, Value};

use super::update::{parse_first_line, parse_line, InitRefusal, Line, Started};
use crate::auth::AuthUser;
use crate::authority::audit::{append, ReceiptInput};
use crate::authority::check::CHECK_SCHEMA_ID;
use crate::authority::presence::{self, OsMode};
use crate::db::DbHandle;
use crate::enterprise_auth::CredentialContext;
use crate::AppState;

/// Env override for the pack tool path.
pub const PACK_BIN_ENV: &str = "ALLTERNIT_PACK_BIN";
pub const DEFAULT_PACK_BIN: &str = "/usr/lib/allternit/allternit-pack";
/// Env override for the model root.
pub const MODELS_ENV: &str = "ALLTERNIT_MODELS_ROOT";
pub const DEFAULT_MODELS: &str = "/state/models";
/// The route the presence proof is bound to (Electron main signs the same path).
pub const START_PATH: &str = "/api/v1/os/pack/start";
pub const START_METHOD: &str = "POST";
/// The kernel tool name of a pack install (also the authority's action prefix).
pub const TOOL: &str = "os.pack.install";
const INIT_READ_TIMEOUT: Duration = Duration::from_secs(30 * 60);
const MAX_LOG_LINES: usize = 200;
const FAIL_PREFIX: &str = "pack: FAIL ";
const ACTIVE_PREFIX: &str = "pack: active=";
/// What the pack tool exits with when PID 1 stopped it with SIGTERM (`pack-pause`).
const PAUSED_EXIT: &str = "exit signal 15";

// ---- job state ---------------------------------------------------------------------------

/// A job that ended badly.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct JobError {
    pub code: &'static str,
    pub message: String,
}

/// The one install job, as `GET /api/v1/os/pack` shows it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct JobState {
    /// `idle`, `running`, `paused`, `done` or `failed`.
    pub state: &'static str,
    pub digest: Option<String>,
    pub optional: bool,
    pub started_at: Option<String>,
    pub finished_at: Option<String>,
    pub log: Vec<String>,
    pub error: Option<JobError>,
}

impl JobState {
    pub fn idle() -> Self {
        Self { state: "idle", digest: None, optional: false, started_at: None, finished_at: None, log: Vec::new(), error: None }
    }

    fn start(digest: &str, optional: bool, now: DateTime<Utc>) -> Self {
        Self { state: "running", digest: Some(digest.to_string()), optional, started_at: Some(now.to_rfc3339()), ..Self::idle() }
    }

    /// One `log <line>` from PID 1 (without the `log ` prefix).
    pub fn push_line(&mut self, line: &str) {
        let line = line.trim_end();
        if line.trim().is_empty() {
            return;
        }
        if self.log.len() >= MAX_LOG_LINES {
            self.log.remove(0);
        }
        self.log.push(line.chars().take(500).collect());
    }

    /// PID 1's last line (`exit <code>`, `exit signal <n>`) or none when the connection ended.
    /// `pause_requested`: a `pack-pause` was sent for this job.
    pub fn finish(&mut self, exit: Option<&str>, pause_requested: bool, now: DateTime<Utc>) {
        self.finished_at = Some(now.to_rfc3339());
        if pause_requested && exit == Some(PAUSED_EXIT) {
            self.state = "paused";
            return;
        }
        match classify(&self.log, exit) {
            Ok(()) => self.state = "done",
            Err(e) => {
                self.state = "failed";
                self.error = Some(e);
            }
        }
    }
}

/// How one finished job ended: `Ok` when the pack is installed and active, else a coded error.
pub fn classify(log: &[String], exit: Option<&str>) -> Result<(), JobError> {
    let Some(exit) = exit else {
        return Err(JobError { code: "pack_failed", message: "the connection to PID 1 ended before the pack tool did".into() });
    };
    if exit == "exit 0" && log.iter().any(|l| l.trim().starts_with(ACTIVE_PREFIX)) {
        return Ok(());
    }
    let reason: String = log
        .iter()
        .rev()
        .find_map(|l| l.trim().strip_prefix(FAIL_PREFIX))
        .unwrap_or("allternit-pack exited without a result")
        .chars()
        .take(500)
        .collect();
    let code = if reason.starts_with("authority ") {
        "authority_refused"
    } else if reason.contains("not enough disk") {
        "insufficient_disk"
    } else if reason.starts_with("refusing") || reason.contains("refused") || reason.contains("does not match the signed manifest") || reason.contains("unverified") || reason.contains("signature") {
        "pack_refused"
    } else {
        "pack_failed"
    };
    Err(JobError { code, message: reason })
}

// ---- host --------------------------------------------------------------------------------

/// Where the pack tool, init.sock and the model root are, and whether a job runs.
#[derive(Clone)]
pub struct PackHost {
    pub bin: PathBuf,
    pub init_sock: PathBuf,
    pub root: PathBuf,
    busy: Arc<AtomicBool>,
    pause_requested: Arc<AtomicBool>,
    job: Arc<Mutex<JobState>>,
}

impl PackHost {
    pub fn new(bin: PathBuf, init_sock: PathBuf, root: PathBuf) -> Self {
        Self {
            bin,
            init_sock,
            root,
            busy: Arc::new(AtomicBool::new(false)),
            pause_requested: Arc::new(AtomicBool::new(false)),
            job: Arc::new(Mutex::new(JobState::idle())),
        }
    }

    /// The image's pack tool, init.sock and `/state/models` (each env-overridable).
    pub fn system() -> Self {
        let env = |k: &str| std::env::var(k).ok().filter(|v| !v.is_empty());
        Self::new(
            env(PACK_BIN_ENV).map_or_else(|| PathBuf::from(DEFAULT_PACK_BIN), PathBuf::from),
            env(super::install::INIT_SOCK_ENV).map_or_else(|| PathBuf::from(super::install::DEFAULT_INIT_SOCK), PathBuf::from),
            env(MODELS_ENV).map_or_else(|| PathBuf::from(DEFAULT_MODELS), PathBuf::from),
        )
    }

    fn try_busy(&self) -> Option<BusyGuard> {
        self.busy.compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire).ok().map(|_| BusyGuard(self.busy.clone()))
    }

    fn job_state(&self) -> JobState {
        self.job.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    fn with_job<R>(&self, f: impl FnOnce(&mut JobState) -> R) -> R {
        f(&mut self.job.lock().unwrap_or_else(|e| e.into_inner()))
    }
}

struct BusyGuard(Arc<AtomicBool>);

impl Drop for BusyGuard {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

/// The pack routes, for [`super::router`].
pub fn router(host: PackHost) -> Router<Arc<AppState>> {
    Router::new()
        .route("/api/v1/os/pack", get(get_pack))
        .route(START_PATH, post(post_start))
        .route("/api/v1/os/pack/pause", post(post_pause))
        .layer(Extension(host))
}

// ---- pure logic --------------------------------------------------------------------------

/// A manifest digest: 64 lowercase hex.
pub fn valid_digest(d: &str) -> bool {
    d.len() == 64 && d.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// The value the presence proof is bound to, so a proof for one manifest never installs another.
pub fn presence_bound(digest: &str) -> String {
    format!("{TOOL}:{digest}")
}

/// The person gate. `Ok` is the osp1 half (bound to this digest) to hand to PID 1; `Err` carries
/// the refusal code (`person_required` or `presence_invalid`).
pub fn person_gate(human: bool, proof: Option<&str>, secret: Option<&str>, mode: &OsMode, digest: &str, now: i64) -> Result<String, &'static str> {
    let proof = proof.map(str::trim).unwrap_or("");
    if !human || proof.is_empty() {
        return Err("person_required");
    }
    let Some(secret) = secret else {
        return Err("presence_invalid");
    };
    presence::verify_bound_person_in(mode, secret, proof, START_METHOD, START_PATH, &presence_bound(digest), now).ok_or("presence_invalid")
}

/// The init.sock request line (os/init `control.rs`): `pack <digest> <osp1> [optional] [gated]`.
pub fn init_request_line(digest: &str, osp1: &str, optional: bool, accept_gated: bool) -> String {
    let mut l = format!("pack {digest} {osp1}");
    if optional {
        l.push_str(" optional");
    }
    if accept_gated {
        l.push_str(" gated");
    }
    l.push('\n');
    l
}

/// The `{ "error": ... }` mapping of a PID 1 refusal: (status, code, message).
pub fn refusal_error(line: &str) -> (StatusCode, &'static str, String) {
    match line {
        "busy" => (StatusCode::CONFLICT, "busy", "an install, an update or a model download is already running".into()),
        "unsupported" => (StatusCode::NOT_IMPLEMENTED, "unsupported", "allternit-pack is not installed on this system".into()),
        other => (StatusCode::INTERNAL_SERVER_ERROR, "pack_failed", format!("PID 1 did not start the pack tool: {other}")),
    }
}

/// Parse the stdout of `allternit-pack verify --json`: the manifest as the person sees it.
pub fn parse_verify(stdout: &[u8]) -> Result<Value, String> {
    let v: Value = serde_json::from_slice(stdout).map_err(|e| format!("allternit-pack verify --json: {e}"))?;
    if v.get("digest").and_then(Value::as_str).is_some_and(valid_digest) && v.get("models").is_some_and(Value::is_array) {
        Ok(v)
    } else {
        Err("allternit-pack verify --json: not a manifest".into())
    }
}

/// The reason from a failed `verify`: its `pack: FAIL <reason>` stdout line.
pub fn verify_failure(stdout: &str) -> String {
    stdout.lines().rev().find_map(|l| l.trim().strip_prefix(FAIL_PREFIX)).unwrap_or("the model pack manifest could not be verified").chars().take(500).collect()
}

fn read_json(path: &Path) -> Option<Value> {
    std::fs::read(path).ok().and_then(|b| serde_json::from_slice(&b).ok())
}

/// The inactive slot, the one the next `fetch` writes (`a` with no registry).
pub fn target_slot(active: Option<&str>) -> &'static str {
    if active == Some("a") {
        "b"
    } else {
        "a"
    }
}

/// What `/state/models` holds, read-only.
#[derive(Clone, Debug, PartialEq)]
pub struct Disk {
    pub registry: Option<Value>,
    pub slots: Value,
}

pub fn read_disk(root: &Path) -> Disk {
    let slot = |s: &str| {
        let dir = root.join(s);
        json!({ "complete": read_json(&dir.join("complete.json")), "fetching": read_json(&dir.join("fetching.json")) })
    };
    Disk { registry: read_json(&root.join("registry.json")), slots: json!({ "a": slot("a"), "b": slot("b") }) }
}

/// Per model of the manifest: how much of it is in the target slot. Partials only count when the
/// slot's `fetching.json` (or `complete.json`) names this manifest's digest.
pub fn model_progress(root: &Path, slot: &str, digest: &str, disk: &Disk, model: &Value) -> (u64, &'static str) {
    let slot_digest = |k: &str| disk.slots[slot][k]["digest"].as_str().map(str::to_string);
    if slot_digest("fetching").as_deref() != Some(digest) && slot_digest("complete").as_deref() != Some(digest) {
        return (0, "missing");
    }
    let (Some(file), Some(size)) = (model["file"].as_str(), model["size"].as_u64()) else {
        return (0, "missing");
    };
    let dir = root.join(slot);
    if std::fs::metadata(dir.join(file)).is_ok_and(|m| m.is_file() && m.len() == size) {
        return (size, "ready");
    }
    match std::fs::metadata(dir.join(format!("{file}.part"))) {
        Ok(m) if m.is_file() && m.len() > 0 => (m.len().min(size), "partial"),
        _ => (0, "missing"),
    }
}

/// The `GET /api/v1/os/pack` body. `manifest` is the parsed `verify --json` (None: see `manifest_error`).
pub fn status_body(supported: bool, root: &Path, manifest: Result<Value, String>, disk: &Disk, job: &JobState) -> Value {
    let active = disk.registry.as_ref().and_then(|r| r["active"].as_str()).map(str::to_string);
    let target = target_slot(active.as_deref());
    let (manifest_v, manifest_error) = match manifest {
        Ok(v) => (Some(v), None),
        Err(e) => (None, Some(e)),
    };
    let mut progress = json!({ "total_bytes": 0, "downloaded_bytes": 0 });
    let mut manifest_out = Value::Null;
    if let Some(mut m) = manifest_v {
        let digest = m["digest"].as_str().unwrap_or_default().to_string();
        let (mut total, mut have) = (0u64, 0u64);
        if let Some(models) = m["models"].as_array_mut() {
            for model in models.iter_mut() {
                let (bytes, state) = model_progress(root, target, &digest, disk, model);
                // The job's choice counts; with no job the required models only.
                let counted = !model["optional"].as_bool().unwrap_or(false) || job.optional;
                if counted {
                    total += model["size"].as_u64().unwrap_or(0);
                    have += bytes;
                }
                if let Some(o) = model.as_object_mut() {
                    o.insert("downloaded_bytes".into(), json!(bytes));
                    o.insert("state".into(), json!(state));
                }
            }
        }
        progress = json!({ "total_bytes": total, "downloaded_bytes": have });
        let installed = disk.registry.as_ref().and_then(|r| r["pack"]["digest"].as_str()) == Some(digest.as_str());
        if let Some(o) = m.as_object_mut() {
            o.insert("installed".into(), json!(installed));
        }
        manifest_out = m;
    }
    let active_out = disk.registry.as_ref().map_or(Value::Null, |r| {
        let mut o = Map::new();
        for k in ["active", "previous", "switched_at", "pack"] {
            o.insert(k.into(), r.get(k).cloned().unwrap_or(Value::Null));
        }
        Value::Object(o)
    });
    json!({
        "supported": supported, "manifest": manifest_out, "manifest_error": manifest_error,
        "active": active_out, "target_slot": target, "slots": disk.slots, "progress": progress, "job": job,
    })
}

// ---- talking to PID 1 --------------------------------------------------------------------

/// Send the `pack` line to PID 1, report the first reply on `started`, then stream every `log`
/// line into `job` until the `exit` line (or the connection ends). Blocking. Returns the exit
/// line, `None` when the connection ended without one.
#[cfg(unix)]
pub fn run_pack_via_init(sock: &Path, line: &str, job: &Mutex<JobState>, started: tokio::sync::oneshot::Sender<Started>) -> Option<String> {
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
                Line::Log(l) => job.lock().unwrap_or_else(|e| e.into_inner()).push_line(l),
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

/// Send `pack-pause` and read PID 1's one reply line (`ok`, `idle`, `denied`, ...). Blocking.
#[cfg(unix)]
pub fn pause_via_init(sock: &Path) -> Result<String, String> {
    let stream = std::os::unix::net::UnixStream::connect(sock).map_err(|e| format!("init.sock: {e}"))?;
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    (&stream).write_all(b"pack-pause\n").map_err(|e| format!("init.sock: {e}"))?;
    let mut line = String::new();
    BufReader::new(&stream).read_line(&mut line).map_err(|e| format!("init.sock: {e}"))?;
    Ok(line.trim().to_string())
}

// ---- receipts and answers ----------------------------------------------------------------

/// Write the signed check receipt of a refusal or a forward. `None` when it could not be written.
#[allow(clippy::too_many_arguments)]
pub fn write_receipt(db: &DbHandle, signer: &ReceiptSigner, principal: &str, tenant: &str, decision: &str, code: &str, reason: &str, target: &str, now: DateTime<Utc>) -> Option<String> {
    let payload = json!({
        "event": "check", "tool": TOOL, "surface": "tool", "action_class": "irreversible",
        "classified_by": "host_override", "rule": "human_only", "code": code, "target": target,
        "reason": reason, "admitted_by": "os/authority",
    });
    let mut conn = db.connect().ok()?;
    let input = ReceiptInput {
        run_id: "os:pack",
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
            tracing::warn!(code = ?e.code, error = %e.message, decision, "os pack: could not write the receipt");
            None
        }
    }
}

fn refusal_message(code: &str) -> &'static str {
    match code {
        "presence_invalid" => "Downloading the model pack changes which models run the system: the device passcode check did not verify. Enter the passcode again.",
        "busy" => "An install, an update or a model download is already running.",
        _ => "Downloading the model pack uses your disk and network and changes which models run the system, so only a person at this device can start it, with the device passcode.",
    }
}

/// The kernel refusal shape (as `Decision::Deny`), 403 (409 for `busy`).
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

// ---- handlers ----------------------------------------------------------------------------

fn read_manifest(bin: &Path) -> Result<Value, String> {
    let out = std::process::Command::new(bin).args(["verify", "--json"]).env_clear().output().map_err(|e| format!("{}: {e}", bin.display()))?;
    if out.status.success() {
        parse_verify(&out.stdout)
    } else {
        Err(verify_failure(&String::from_utf8_lossy(&out.stdout)))
    }
}

async fn get_pack(Extension(h): Extension<PackHost>) -> Response {
    let (bin, root) = (h.bin.clone(), h.root.clone());
    let supported = bin.is_file();
    let (manifest, disk) = tokio::task::spawn_blocking(move || {
        let manifest = if bin.is_file() { read_manifest(&bin) } else { Err(format!("{} is not installed on this system", bin.display())) };
        (manifest, read_disk(&root))
    })
    .await
    .unwrap_or_else(|_| (Err("the status task failed".into()), Disk { registry: None, slots: json!({}) }));
    Json(status_body(supported, &h.root, manifest, &disk, &h.job_state())).into_response()
}

#[derive(Deserialize)]
struct StartBody {
    digest: String,
    #[serde(default)]
    optional: bool,
    #[serde(default)]
    accept_gated: bool,
}

async fn post_start(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    Extension(h): Extension<PackHost>,
    credential: Option<Extension<CredentialContext>>,
    headers: HeaderMap,
    Json(body): Json<StartBody>,
) -> Response {
    start(&state, &user, &h, credential.is_some(), &headers, body).await
}

async fn post_pause(Extension(h): Extension<PackHost>) -> Response {
    if !h.init_sock.exists() {
        return err(StatusCode::NOT_IMPLEMENTED, "unsupported", format!("{} is not there: the model pack runs through PID 1 in the AllternitOS image", h.init_sock.display()));
    }
    if h.job_state().state != "running" {
        return err(StatusCode::CONFLICT, "not_running", "no model download is running");
    }
    h.pause_requested.store(true, Ordering::SeqCst);
    let sock = h.init_sock.clone();
    match tokio::task::spawn_blocking(move || pause_via_init(&sock)).await {
        Ok(Ok(l)) if l == "ok" => Json(json!({ "paused": true })).into_response(),
        Ok(Ok(l)) if l == "idle" => {
            h.pause_requested.store(false, Ordering::SeqCst);
            err(StatusCode::CONFLICT, "not_running", "no model download is running")
        }
        Ok(Ok(l)) => {
            h.pause_requested.store(false, Ordering::SeqCst);
            err(StatusCode::INTERNAL_SERVER_ERROR, "pack_failed", format!("PID 1 did not pause the download: {l}"))
        }
        Ok(Err(m)) => {
            h.pause_requested.store(false, Ordering::SeqCst);
            err(StatusCode::INTERNAL_SERVER_ERROR, "pack_failed", m)
        }
        Err(_) => err(StatusCode::INTERNAL_SERVER_ERROR, "pack_failed", "the pause task ended early"),
    }
}

/// Write a receipt off the async workers; `None` when it could not be written.
async fn receipt(state: &Arc<AppState>, user: &AuthUser, decision: &'static str, code: &'static str, target: String) -> Option<String> {
    let data_dir = state.db.path().parent().map(Path::to_path_buf).unwrap_or_else(|| PathBuf::from("."));
    let signer = crate::authority::tokens::kernel_signer(&data_dir).ok()?;
    let (db, principal, tenant) = (state.db.clone(), user.user_id.clone(), crate::authority::kernel_scope(user));
    let why = if decision == "forwarded" {
        "A person at this device confirmed with the device passcode; os/authority admits or refuses the model pack."
    } else {
        refusal_message(code)
    };
    tokio::task::spawn_blocking(move || write_receipt(&db, &signer, &principal, &tenant, decision, code, why, &target, Utc::now())).await.ok().flatten()
}

async fn start(state: &Arc<AppState>, user: &AuthUser, h: &PackHost, api_credential: bool, headers: &HeaderMap, body: StartBody) -> Response {
    let digest = body.digest;
    if !valid_digest(&digest) {
        return err(StatusCode::BAD_REQUEST, "invalid_digest", "digest must be the manifest's sha256 (64 lowercase hex characters)");
    }
    let target = presence_bound(&digest);

    // 1. A person at this device, with a presence proof for this manifest.
    let (caller, _) = crate::authority::routes::caller_and_proof(state, headers, user, api_credential).await;
    let proof = headers.get(presence::PRESENCE_PROOF_HEADER).and_then(|v| v.to_str().ok());
    let secret = crate::subscription_routes::desktop_proof_secret();
    let gate = person_gate(caller.kind == CallerKind::Human, proof, secret, &presence::os_mode(), &digest, Utc::now().timestamp());
    let osp1 = match gate {
        Ok(p) => p,
        Err(code) => {
            tracing::warn!(code, kind = ?caller.kind, "os pack: refused without a person's presence proof");
            let id = receipt(state, user, "denied", code, target).await;
            return refusal(StatusCode::FORBIDDEN, code, id);
        }
    };

    // 2. The pack tool and PID 1 are there.
    if !h.bin.is_file() {
        return err(StatusCode::NOT_IMPLEMENTED, "unsupported", format!("{} is not installed on this system", h.bin.display()));
    }
    if !h.init_sock.exists() {
        return err(StatusCode::NOT_IMPLEMENTED, "unsupported", format!("{} is not there: the model pack runs through PID 1 in the AllternitOS image", h.init_sock.display()));
    }

    // 3. One job at a time.
    let Some(guard) = h.try_busy() else {
        let id = receipt(state, user, "denied", "busy", target).await;
        return (StatusCode::CONFLICT, Json(json!({ "error": { "code": "busy", "message": "a model download is already running" }, "receipt_id": id }))).into_response();
    };

    // 4. Receipt: this person's request goes on to os/authority (D10), then run it through PID 1
    //    in its own task that owns the busy guard until PID 1 reports the tool's exit.
    let receipt_id = receipt(state, user, "forwarded", "forwarded_to_os_authority", target.clone()).await;
    h.pause_requested.store(false, Ordering::SeqCst);
    h.with_job(|j| *j = JobState::start(&digest, body.optional, Utc::now()));
    let (tx, rx) = tokio::sync::oneshot::channel();
    let (sock, line, shared) = (h.init_sock.clone(), init_request_line(&digest, &osp1, body.optional, body.accept_gated), h.job.clone());
    let (st, usr, tgt) = (state.clone(), user.clone(), target);
    let host = h.clone();
    tokio::spawn(async move {
        let _guard = guard;
        let exit = tokio::task::spawn_blocking(move || run_pack_via_init(&sock, &line, &shared, tx)).await.ok().flatten();
        let paused = host.pause_requested.swap(false, Ordering::SeqCst);
        let ended = host.with_job(|j| {
            if j.state != "running" {
                return None;
            }
            j.finish(exit.as_deref(), paused, Utc::now());
            j.error.clone()
        });
        if let Some(e) = ended {
            tracing::warn!(code = e.code, reason = %e.message, "os pack: the install did not finish");
            if matches!(e.code, "authority_refused" | "pack_refused") {
                let code: &'static str = e.code;
                receipt(&st, &usr, "denied", code, tgt).await;
            }
        }
    });
    match rx.await {
        Ok(Started::Running) => (StatusCode::ACCEPTED, Json(json!({ "accepted": true, "digest": digest, "optional": body.optional, "receipt_id": receipt_id }))).into_response(),
        Ok(Started::Refused(InitRefusal(line))) => {
            h.with_job(|j| *j = JobState::idle());
            let (status, code, message) = refusal_error(&line);
            err(status, code, message)
        }
        Ok(Started::Io(kind, m)) => {
            h.with_job(|j| *j = JobState::idle());
            if matches!(kind, std::io::ErrorKind::NotFound | std::io::ErrorKind::Unsupported) {
                err(StatusCode::NOT_IMPLEMENTED, "unsupported", m)
            } else {
                err(StatusCode::INTERNAL_SERVER_ERROR, "pack_failed", m)
            }
        }
        Err(_) => {
            h.with_job(|j| *j = JobState::idle());
            err(StatusCode::INTERNAL_SERVER_ERROR, "pack_failed", "the install task ended before PID 1 answered")
        }
    }
}

#[cfg(not(unix))]
pub fn run_pack_via_init(_sock: &Path, _line: &str, _job: &Mutex<JobState>, started: tokio::sync::oneshot::Sender<Started>) -> Option<String> {
    let _ = started.send(Started::Io(std::io::ErrorKind::Unsupported, "AllternitOS requires a Unix host".into()));
    None
}

#[cfg(not(unix))]
pub fn pause_via_init(_sock: &Path) -> Result<String, String> {
    Err("AllternitOS requires a Unix host".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::authority::os_person::tests::{key, mint as mint_osp1, mint_bound, NOW};

    const SECRET: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
    const OSP1: &str = "osp1.acct_0123456789abcdef.1.2.ab.cd";
    const D1: &str = "1111111111111111111111111111111111111111111111111111111111111111";
    const D2: &str = "2222222222222222222222222222222222222222222222222222222222222222";

    fn proof_for(digest: &str, sk: &ed25519_dalek::SigningKey) -> String {
        let hmac = presence::mint_autonomy(SECRET, START_METHOD, START_PATH, &presence_bound(digest), NOW + 60);
        format!("{hmac}~{}", mint_bound(sk, NOW, NOW + 60, &presence_bound(digest)))
    }

    fn host(root: &Path) -> PackHost {
        PackHost::new("/nonexistent/allternit-pack".into(), "/nonexistent/init.sock".into(), root.to_path_buf())
    }

    fn lines(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    fn manifest_json() -> Value {
        json!({
            "name": "base", "version": 1, "digest": D1, "action": presence_bound(D1),
            "models": [
                { "name": "router", "roles": ["router", "judge"], "file": "router.gguf", "licence": "Apache-2.0", "gated": false, "source": "https://x.test/r", "sha256": "aa", "size": 100, "resident": true, "optional": false, "verified": true },
                { "name": "asr", "roles": ["asr"], "file": "asr.gguf", "licence": "MIT", "gated": false, "source": "https://x.test/a", "sha256": "bb", "size": 50, "resident": false, "optional": true, "verified": true },
            ],
        })
    }

    #[test]
    fn digests_and_the_bound_value() {
        assert!(valid_digest(D1));
        for bad in ["", "ab", &"A".repeat(64), &"g".repeat(64), &"1".repeat(63), &"1".repeat(65)] {
            assert!(!valid_digest(bad), "{bad:?}");
        }
        assert_eq!(presence_bound(D1), format!("os.pack.install:{D1}"));
    }

    #[test]
    fn no_proof_or_a_bad_proof_is_refused_and_a_good_one_passes() {
        let sk = key(9);
        let on = OsMode::On(Some(sk.verifying_key()));
        let good = proof_for(D1, &sk);
        assert_eq!(person_gate(true, None, Some(SECRET), &on, D1, NOW + 1), Err("person_required"));
        assert_eq!(person_gate(true, Some("  "), Some(SECRET), &on, D1, NOW + 1), Err("person_required"));
        assert_eq!(person_gate(false, Some(&good), Some(SECRET), &on, D1, NOW + 1), Err("person_required"), "a machine caller");
        let osp1 = good.split('~').nth(1).unwrap().to_string();
        assert_eq!(person_gate(true, Some(&good), Some(SECRET), &on, D1, NOW + 1), Ok(osp1), "the bound osp1 half goes on to PID 1");
        let plain = format!("{}~{}", good.split('~').next().unwrap(), mint_osp1(&sk, NOW, NOW + 60));
        assert_eq!(person_gate(true, Some(&plain), Some(SECRET), &on, D1, NOW + 1), Err("presence_invalid"), "unbound osp1");
        let other = format!("{}~{}", good.split('~').next().unwrap(), mint_bound(&sk, NOW, NOW + 60, &presence_bound(D2)));
        assert_eq!(person_gate(true, Some(&other), Some(SECRET), &on, D1, NOW + 1), Err("presence_invalid"), "osp1 for another manifest");
        assert_eq!(person_gate(true, Some(&good), Some(SECRET), &on, D2, NOW + 1), Err("presence_invalid"), "bound to its digest");
        assert_eq!(person_gate(true, Some(&good), Some(SECRET), &OsMode::Off, D1, NOW + 1), Err("presence_invalid"), "OS host only");
        assert_eq!(person_gate(true, Some(&good), None, &on, D1, NOW + 1), Err("presence_invalid"), "no Desktop secret");
        assert_eq!(person_gate(true, Some(&good), Some(SECRET), &on, D1, NOW + 120), Err("presence_invalid"), "expired");
        // An update proof (other path, other bound) never installs a pack.
        let update = format!(
            "{}~{}",
            presence::mint_autonomy(SECRET, "POST", super::super::update::APPLY_PATH, "os.update:7", NOW + 60),
            mint_bound(&sk, NOW, NOW + 60, "os.update:7")
        );
        assert_eq!(person_gate(true, Some(&update), Some(SECRET), &on, D1, NOW + 1), Err("presence_invalid"));
    }

    #[test]
    fn a_refusal_writes_a_signed_receipt_and_carries_it() {
        let db = DbHandle::new_memory().unwrap();
        let signer = ReceiptSigner::from_seed([7u8; 32]);
        let now = crate::authority::tokens::parse_ts("2026-12-20T12:00:00Z").unwrap();
        let target = presence_bound(D1);
        let id = write_receipt(&db, &signer, "user_owner", "default", "denied", "person_required", refusal_message("person_required"), &target, now).expect("receipt written");
        let (decision, payload): (String, String) = db
            .connect()
            .unwrap()
            .query_row("SELECT decision, payload FROM kernel_receipts WHERE kind = 'check' ORDER BY idx DESC LIMIT 1", [], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap();
        assert_eq!(decision, "denied");
        let payload: Value = serde_json::from_str(&payload).unwrap();
        assert_eq!((payload["tool"].as_str(), payload["code"].as_str(), payload["target"].as_str()), (Some("os.pack.install"), Some("person_required"), Some(target.as_str())));
        assert_eq!(refusal(StatusCode::FORBIDDEN, "person_required", Some(id)).status(), StatusCode::FORBIDDEN);
        assert_eq!(refusal(StatusCode::CONFLICT, "busy", None).status(), StatusCode::CONFLICT);
    }

    #[test]
    fn the_init_request_carries_digest_proof_and_flags_only() {
        assert_eq!(init_request_line(D1, OSP1, false, false), format!("pack {D1} {OSP1}\n"));
        assert_eq!(init_request_line(D1, OSP1, true, true), format!("pack {D1} {OSP1} optional gated\n"));
        assert_eq!(init_request_line(D1, OSP1, true, false).lines().count(), 1);
        assert_eq!(refusal_error("busy").0, StatusCode::CONFLICT);
        assert_eq!(refusal_error("unsupported").0, StatusCode::NOT_IMPLEMENTED);
        assert_eq!(refusal_error("failed spawn").1, "pack_failed");
    }

    #[test]
    fn a_job_ends_done_failed_or_paused_by_the_tools_lines() {
        let ok = lines(&["pack: slot a complete name=base version=1 digest=x", "pack: active=a name=base version=1 digest=x roles=3"]);
        assert_eq!(classify(&ok, Some("exit 0")), Ok(()));
        assert!(classify(&ok, Some("exit 1")).is_err(), "a done line with a bad exit is not a success");
        assert!(classify(&ok[..1], Some("exit 0")).is_err(), "exit 0 without the active line is not a success");
        assert_eq!(classify(&ok, None).unwrap_err().code, "pack_failed");

        let denied = lines(&["pack: FAIL authority decision DENY for os.pack.install (person_proof_used); a pack install needs a fresh device passcode proof for this manifest"]);
        assert_eq!(classify(&denied, Some("exit 1")).unwrap_err().code, "authority_refused");
        let refused = lines(&["pack: FAIL authority refused the pack install: bad request"]);
        assert_eq!(classify(&refused, Some("exit 1")).unwrap_err().code, "authority_refused");
        let disk = lines(&["pack: FAIL not enough disk: 9000 bytes to download + 1000 margin, 100 free: refusing"]);
        assert_eq!(classify(&disk, Some("exit 1")).unwrap_err().code, "insufficient_disk");
        let digest = lines(&["pack: FAIL refusing: the manifest digest is aa but the person approved bb"]);
        assert_eq!(classify(&digest, Some("exit 1")).unwrap_err().code, "pack_refused");
        let hash = lines(&["pack: FAIL router sha256 ab does not match the signed manifest (cd): refused, partial deleted"]);
        assert_eq!(classify(&hash, Some("exit 1")).unwrap_err().code, "pack_refused");
        let net = lines(&["pack: FAIL download https://x.test/r: connection reset"]);
        assert_eq!(classify(&net, Some("exit 1")).unwrap_err().code, "pack_failed");
        assert_eq!(classify(&[], Some("exit 1")).unwrap_err().message, "allternit-pack exited without a result");

        let now = crate::authority::tokens::parse_ts("2026-12-20T12:00:00Z").unwrap();
        let mut p = JobState::start(D1, false, now);
        p.push_line("pack: resume router at 10 of 100 bytes");
        p.finish(Some("exit signal 15"), true, now);
        assert_eq!((p.state, p.error.is_none()), ("paused", true));
        let mut k = JobState::start(D1, false, now);
        k.finish(Some("exit signal 15"), false, now);
        assert_eq!((k.state, k.error.as_ref().map(|e| e.code)), ("failed", Some("pack_failed")), "a kill nobody asked for is a failure");
        let mut d = JobState::start(D1, true, now);
        d.push_line("pack: active=a name=base version=1 digest=x roles=3");
        d.finish(Some("exit 0"), false, now);
        assert_eq!(d.state, "done");
        assert!(d.finished_at.is_some());
    }

    #[test]
    fn the_log_keeps_the_newest_lines() {
        let mut long = JobState::idle();
        for i in 0..(MAX_LOG_LINES + 25) {
            long.push_line(&format!("line {i}"));
        }
        long.push_line("   ");
        assert_eq!(long.log.len(), MAX_LOG_LINES);
        assert_eq!(long.log.last().map(String::as_str), Some("line 224"));
    }

    #[test]
    fn one_job_at_a_time() {
        let h = host(Path::new("/nonexistent"));
        let g = h.try_busy().expect("free");
        assert!(h.try_busy().is_none());
        assert!(h.clone().try_busy().is_none(), "clones share the slot");
        drop(g);
        assert!(h.try_busy().is_some());
    }

    #[test]
    fn verify_json_parses_and_a_failure_gives_its_reason() {
        let m = parse_verify(manifest_json().to_string().as_bytes()).unwrap();
        assert_eq!(m["models"].as_array().unwrap().len(), 2);
        assert!(parse_verify(b"not json").is_err());
        assert!(parse_verify(br#"{"name":"base","digest":"xyz","models":[]}"#).is_err());
        assert_eq!(verify_failure("pack: FAIL manifest is unsigned\n"), "manifest is unsigned");
        assert_eq!(verify_failure(""), "the model pack manifest could not be verified");
    }

    #[test]
    fn the_status_reads_progress_from_the_slot_files() {
        let d = tempfile::tempdir().unwrap();
        let root = d.path();
        // Nothing on disk: slot a is the target, every model missing, job idle.
        let disk = read_disk(root);
        let b = status_body(true, root, Ok(manifest_json()), &disk, &JobState::idle());
        assert_eq!((b["target_slot"].as_str(), b["manifest"]["installed"].as_bool(), b["active"].is_null()), (Some("a"), Some(false), true));
        assert_eq!((b["progress"]["total_bytes"].as_u64(), b["progress"]["downloaded_bytes"].as_u64()), (Some(100), Some(0)), "optional left out with no job");
        assert_eq!(b["manifest"]["models"][0]["state"], "missing");
        assert_eq!(b["job"]["state"], "idle");

        // A partial download for this manifest in slot a.
        std::fs::create_dir_all(root.join("a")).unwrap();
        std::fs::write(root.join("a/fetching.json"), json!({ "digest": D1 }).to_string()).unwrap();
        std::fs::write(root.join("a/router.gguf.part"), vec![0u8; 40]).unwrap();
        let mut job = JobState::idle();
        job.optional = true;
        let b = status_body(true, root, Ok(manifest_json()), &read_disk(root), &job);
        assert_eq!((b["manifest"]["models"][0]["state"].as_str(), b["manifest"]["models"][0]["downloaded_bytes"].as_u64()), (Some("partial"), Some(40)));
        assert_eq!((b["progress"]["total_bytes"].as_u64(), b["progress"]["downloaded_bytes"].as_u64()), (Some(150), Some(40)), "optional counted when the job asked");

        // A partial that belongs to another manifest does not count.
        std::fs::write(root.join("a/fetching.json"), json!({ "digest": D2 }).to_string()).unwrap();
        let b = status_body(true, root, Ok(manifest_json()), &read_disk(root), &JobState::idle());
        assert_eq!(b["manifest"]["models"][0]["state"], "missing");

        // Installed: registry names slot a and this digest; the next target is b.
        std::fs::write(root.join("a/complete.json"), json!({ "digest": D1 }).to_string()).unwrap();
        std::fs::write(root.join("a/router.gguf"), vec![0u8; 100]).unwrap();
        std::fs::write(root.join("registry.json"), json!({ "schema": 1, "active": "a", "previous": null, "switched_at": 5, "pack": { "name": "base", "version": 1, "digest": D1 } }).to_string()).unwrap();
        let b = status_body(true, root, Ok(manifest_json()), &read_disk(root), &JobState::idle());
        assert_eq!((b["target_slot"].as_str(), b["manifest"]["installed"].as_bool(), b["active"]["active"].as_str()), (Some("b"), Some(true), Some("a")));
        assert_eq!(b["slots"]["a"]["complete"]["digest"], D1);

        // No manifest: the reason shows and nothing else breaks.
        let b = status_body(false, root, Err("no pack here".into()), &read_disk(root), &JobState::idle());
        assert!(b["manifest"].is_null());
        assert_eq!((b["manifest_error"].as_str(), b["supported"].as_bool()), (Some("no pack here"), Some(false)));
    }

    #[cfg(unix)]
    #[test]
    fn a_run_through_a_fake_pid_1_streams_log_lines_and_the_exit() {
        use std::io::Read;
        let d = tempfile::tempdir().unwrap();
        let sock = d.path().join("init.sock");
        let l = std::os::unix::net::UnixListener::bind(&sock).unwrap();
        let t = std::thread::spawn(move || {
            let (mut s, _) = l.accept().unwrap();
            let mut got = [0u8; 512];
            let n = s.read(&mut got).unwrap();
            s.write_all(b"ok\nlog pack: ok router sha256=aa bytes=100\nlog pack: active=a name=base version=1 digest=x roles=3\nexit 0\n").unwrap();
            String::from_utf8_lossy(&got[..n]).into_owned()
        });
        let job = Mutex::new(JobState::start(D1, false, Utc::now()));
        let (tx, rx) = tokio::sync::oneshot::channel();
        let exit = run_pack_via_init(&sock, &init_request_line(D1, OSP1, false, false), &job, tx);
        assert_eq!(exit.as_deref(), Some("exit 0"));
        assert!(matches!(rx.blocking_recv(), Ok(Started::Running)));
        assert_eq!(t.join().unwrap(), format!("pack {D1} {OSP1}\n"));
        let mut j = job.into_inner().unwrap();
        j.finish(exit.as_deref(), false, Utc::now());
        assert_eq!((j.state, j.log.len()), ("done", 2));
    }

    #[cfg(unix)]
    #[test]
    fn a_fake_pid_1_can_refuse_or_pause() {
        use std::io::Read;
        let d = tempfile::tempdir().unwrap();
        let sock = d.path().join("init.sock");
        let l = std::os::unix::net::UnixListener::bind(&sock).unwrap();
        let t = std::thread::spawn(move || {
            let (mut s, _) = l.accept().unwrap();
            s.write_all(b"busy\n").unwrap();
            let (mut s, _) = l.accept().unwrap();
            let mut got = [0u8; 64];
            let n = s.read(&mut got).unwrap();
            s.write_all(b"ok\n").unwrap();
            String::from_utf8_lossy(&got[..n]).into_owned()
        });
        let job = Mutex::new(JobState::idle());
        let (tx, rx) = tokio::sync::oneshot::channel();
        assert_eq!(run_pack_via_init(&sock, "pack x y\n", &job, tx), None);
        assert!(matches!(rx.blocking_recv(), Ok(Started::Refused(InitRefusal(l))) if l == "busy"));
        assert_eq!(pause_via_init(&sock), Ok("ok".to_string()));
        assert_eq!(t.join().unwrap(), "pack-pause\n");
        let (tx, rx) = tokio::sync::oneshot::channel();
        assert_eq!(run_pack_via_init(&d.path().join("none.sock"), "x\n", &job, tx), None);
        assert!(matches!(rx.blocking_recv(), Ok(Started::Io(std::io::ErrorKind::NotFound, _))));
        assert!(pause_via_init(&d.path().join("none.sock")).is_err());
    }
}
