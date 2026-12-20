//! Install AllternitOS onto an internal disk from the live medium (plan step 144a, D8/D10).
//! The work is done by `allternit-install` (os/install, step 142); these routes list its target
//! disks and start one install for the onboarding "Install AllternitOS" step (144b).
//!
//! | Route | Answer |
//! |---|---|
//! | `GET  /api/v1/os/install/disks` | 200 `{ "disks": [{ name, size_bytes, model, removable }] }` |
//! | `POST /api/v1/os/install` `{ target, passphrase }` | 200 `{ ok: true, target, receipt_id, log }` |
//!
//! Both answer 501 `unsupported` when the installer binary is missing (path from
//! `ALLTERNIT_INSTALL_BIN`, default `/usr/bin/allternit-install`) and 409 `not_live` unless the
//! kernel command line has `allternit.live=1`. Errors use the `{ "error": { code, message } }`
//! shape of the other `/api/v1/os/*` routes; refusals by the person gate or the kernel use the
//! kernel refusal shape (`{ code, error, message, receipt_id, ... }`).
//!
//! **POST is human-only (class `irreversible`), and runs as root through PID 1 (D10).** allternit-api
//! runs as uid 903 and cannot write disks; os/authority is the kernel for system actions. In order:
//! 1. **Person.** The caller must be a person ([`crate::authority::routes::caller_and_proof`]) and
//!    send `x-allternit-presence-proof: <v1 HMAC>~<osp1>` minted by Electron main for this install
//!    after the device passcode prompt. Both halves are bound to [`presence_bound`]
//!    (`os.install:<bare disk name>`, e.g. `os.install:nvme0n1`): the HMAC half with method `POST`
//!    and path [`INSTALL_PATH`] ([`presence::verify_bound_person_in`]), the osp1 half signed by
//!    os/authority with a `bound:` line. AllternitOS image only. No proof, or a machine caller: 403
//!    `person_required`; a proof that does not verify: 403 `presence_invalid`. Either refusal
//!    writes a signed check receipt (decision `denied`) first and carries its `receipt_id`.
//! 2. **One at a time.** A second install while one runs: 409 `busy` (PID 1 also refuses a second).
//! 3. **Target.** It must be one of the disks `allternit-install list` gives right now: 400
//!    `target_not_listed` (the installer also refuses the live medium itself).
//! 4. **Receipt.** A signed check receipt (decision `forwarded`, rule `human_only`) records that
//!    this person's request went on to os/authority; its id is the answer's `receipt_id`. There is
//!    no approval-token step here: os/authority admits or refuses (D10).
//! 5. **Run.** The init.sock `install` verb (os/init `control.rs`): one line
//!    `install <disk> <osp1>` with the passphrase as a pipe fd over SCM_RIGHTS (never in argv, the
//!    environment or a log). PID 1 runs `allternit-install` as root; the installer asks
//!    os/authority to `admit` `os.install:<disk>`, which needs that proof fresh (at most 60 s old),
//!    bound to this disk and never used before, and writes its own receipt. `exit 0` with
//!    `install: done target=/dev/<name>` is 200; an authority refusal is 403 `authority_refused`;
//!    anything else is 500 `install_failed` with the installer's `install: FAIL` line. PID 1
//!    answering `busy` is 409, no installer or no init.sock is 501 `unsupported`.
//!
//! The run happens in its own task, so a dropped request never interrupts a disk write and the
//! busy flag is held until PID 1 reports the installer's exit; PID 1 keeps the installer running
//! even when this side goes away.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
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
use serde_json::json;

use crate::auth::AuthUser;
use crate::authority::audit::{append, ReceiptInput};
use crate::authority::check::CHECK_SCHEMA_ID;
use crate::authority::presence::{self, OsMode};
use crate::db::DbHandle;
use crate::enterprise_auth::CredentialContext;
use crate::AppState;

/// Env override for the installer path.
pub const INSTALL_BIN_ENV: &str = "ALLTERNIT_INSTALL_BIN";
pub const DEFAULT_INSTALL_BIN: &str = "/usr/bin/allternit-install";
/// Env override for PID 1's control socket.
pub const INIT_SOCK_ENV: &str = "ALLTERNIT_INIT_SOCK";
pub const DEFAULT_INIT_SOCK: &str = "/run/allternit/init.sock";
/// The kernel command line token of a live (not yet installed) boot.
pub const LIVE_TOKEN: &str = "allternit.live=1";
/// The route the presence proof is bound to (Electron main signs the same path).
pub const INSTALL_PATH: &str = "/api/v1/os/install";
pub const INSTALL_METHOD: &str = "POST";
/// The kernel tool name of an install.
pub const TOOL: &str = "os.install";
/// What `allternit-install install` prints last on success.
const DONE_PREFIX: &str = "install: done target=";
const FAIL_PREFIX: &str = "install: FAIL ";
/// The installer reads at most 4096 bytes and wants at least 8.
const MIN_PASSPHRASE: usize = 8;
const MAX_PASSPHRASE: usize = 1024;
const LIST_TIMEOUT: Duration = Duration::from_secs(30);
/// Longest wait for the next line from PID 1 while the installer copies (it is quiet for minutes).
#[cfg(target_os = "linux")]
const INIT_READ_TIMEOUT: Duration = Duration::from_secs(2 * 60 * 60);
const MAX_LOG_LINES: usize = 200;

/// Where the installer and the kernel command line are, and whether an install is running.
#[derive(Clone)]
pub struct InstallHost {
    pub bin: PathBuf,
    pub cmdline: PathBuf,
    /// PID 1's control socket; the install itself goes through it (D10).
    pub init_sock: PathBuf,
    busy: Arc<AtomicBool>,
}

impl InstallHost {
    pub fn new(bin: PathBuf, cmdline: PathBuf) -> Self {
        let init_sock = std::env::var_os(INIT_SOCK_ENV).filter(|v| !v.is_empty()).map_or_else(|| PathBuf::from(DEFAULT_INIT_SOCK), PathBuf::from);
        Self { bin, cmdline, init_sock, busy: Arc::new(AtomicBool::new(false)) }
    }

    /// The image's installer (or `ALLTERNIT_INSTALL_BIN`), `/proc/cmdline` and init.sock (or
    /// `ALLTERNIT_INIT_SOCK`).
    pub fn system() -> Self {
        let bin = std::env::var_os(INSTALL_BIN_ENV).filter(|v| !v.is_empty()).map_or_else(|| PathBuf::from(DEFAULT_INSTALL_BIN), PathBuf::from);
        Self::new(bin, PathBuf::from("/proc/cmdline"))
    }

    /// Take the one install slot; `None` while another install runs.
    fn try_busy(&self) -> Option<BusyGuard> {
        self.busy.compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire).ok().map(|_| BusyGuard(self.busy.clone()))
    }
}

/// Frees the install slot when dropped.
struct BusyGuard(Arc<AtomicBool>);

impl Drop for BusyGuard {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

/// The install routes, for [`super::router`].
pub fn router(host: InstallHost) -> Router<Arc<AppState>> {
    Router::new()
        .route("/api/v1/os/install/disks", get(get_disks))
        .route(INSTALL_PATH, post(post_install))
        .layer(Extension(host))
}

// ---- pure logic ------------------------------------------------------------------------

/// One disk `allternit-install list` offers.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Disk {
    pub name: String,
    pub size_bytes: u64,
    pub model: String,
    pub removable: bool,
}

/// A kernel block device name: letters, digits, `_` and `-`, nothing that walks a path.
fn valid_disk_name(name: &str) -> bool {
    !name.is_empty() && name.len() <= 64 && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

/// One `list` line: `<name> size=<bytes> model="<model>" removable=<0|1>` (os/install
/// `disk::list_line`; the model has `"` replaced by `'`). Anything else is `None`.
pub fn parse_list_line(line: &str) -> Option<Disk> {
    let line = line.trim();
    let (name, rest) = line.split_once(' ')?;
    if !valid_disk_name(name) {
        return None;
    }
    let rest = rest.trim_start().strip_prefix("size=")?;
    let (size, rest) = rest.split_once(' ')?;
    let size_bytes = size.parse::<u64>().ok()?;
    let rest = rest.trim_start().strip_prefix("model=\"")?;
    let (model, removable) = rest.rsplit_once("\" removable=")?;
    let removable = match removable.trim() {
        "0" => false,
        "1" => true,
        _ => return None,
    };
    Some(Disk { name: name.to_string(), size_bytes, model: model.to_string(), removable })
}

/// Every disk in `list` output, skipping lines that are not disk lines.
pub fn parse_list(out: &str) -> Vec<Disk> {
    out.lines().filter_map(parse_list_line).collect()
}

/// True when the kernel command line marks a live boot.
pub fn is_live(cmdline: &str) -> bool {
    cmdline.split_whitespace().any(|t| t == LIVE_TOKEN)
}

/// The disk name of a request target: `nvme0n1` or `/dev/nvme0n1`.
pub fn target_name(target: &str) -> Option<&str> {
    let t = target.trim();
    let name = t.strip_prefix("/dev/").unwrap_or(t);
    valid_disk_name(name).then_some(name)
}

/// The value the presence proof is bound to, so a proof for one disk never installs onto another.
pub fn presence_bound(name: &str) -> String {
    format!("{TOOL}:{name}")
}

/// The person gate. `Ok` is the osp1 half (bound to this disk) to hand to PID 1; `Err` carries
/// the refusal code (`person_required` or `presence_invalid`).
pub fn person_gate(human: bool, proof: Option<&str>, secret: Option<&str>, mode: &OsMode, name: &str, now: i64) -> Result<String, &'static str> {
    let proof = proof.map(str::trim).unwrap_or("");
    if !human || proof.is_empty() {
        return Err("person_required");
    }
    let Some(secret) = secret else {
        return Err("presence_invalid");
    };
    presence::verify_bound_person_in(mode, secret, proof, INSTALL_METHOD, INSTALL_PATH, &presence_bound(name), now).ok_or("presence_invalid")
}

/// The target as a listed disk, else `None` (400 `target_not_listed`).
pub fn pick_target<'a>(name: &str, disks: &'a [Disk]) -> Option<&'a Disk> {
    disks.iter().find(|d| d.name == name)
}

/// The installer's `done` line names this device.
pub fn install_succeeded(stdout: &str, dev: &str) -> bool {
    stdout.lines().any(|l| l.trim().strip_prefix(DONE_PREFIX) == Some(dev))
}

/// The installer's reason, from its last `install: FAIL` line.
fn fail_reason(stdout: &str, stderr: &str) -> String {
    stdout
        .lines()
        .rev()
        .find_map(|l| l.trim().strip_prefix(FAIL_PREFIX))
        .or_else(|| stderr.lines().rev().map(str::trim).find(|l| !l.is_empty()))
        .unwrap_or("allternit-install exited without a result")
        .chars()
        .take(500)
        .collect()
}

fn valid_passphrase(p: &str) -> bool {
    (MIN_PASSPHRASE..=MAX_PASSPHRASE).contains(&p.len()) && !p.bytes().any(|b| b == 0 || b == b'\n' || b == b'\r')
}

// ---- PID 1's install verb ----------------------------------------------------------------

/// The init.sock request line (os/init `control.rs`): `install <disk> <osp1>`. The passphrase is
/// not in it; it travels as a pipe fd beside the line.
pub fn init_request_line(name: &str, osp1: &str) -> String {
    format!("install {name} {osp1}\n")
}

/// PID 1 did not start the installer: its first reply line (`busy`, `unsupported`, `denied`,
/// `unknown`, `nofd`, `failed ...`).
#[derive(Debug, PartialEq, Eq)]
pub struct InitRefusal(pub String);

/// The whole init.sock reply after `ok`: `log <line>`s, then `exit <code>`.
pub fn parse_init_reply(text: &str, dev: &str) -> Result<RunOutcome, InitRefusal> {
    let mut lines = text.lines();
    let first = lines.next().unwrap_or("").trim();
    if first != "ok" {
        return Err(InitRefusal(if first.is_empty() { "no answer".into() } else { first.chars().take(200).collect() }));
    }
    let mut stdout = String::new();
    let mut exit: Option<String> = None;
    for l in lines {
        if let Some(rest) = l.strip_prefix("log ") {
            stdout.push_str(rest);
            stdout.push('\n');
        } else if let Some(rest) = l.strip_prefix("exit ") {
            exit = Some(rest.trim().to_string());
        }
    }
    let ok = exit.as_deref() == Some("0") && install_succeeded(&stdout, dev);
    let reason = if ok {
        String::new()
    } else if exit.is_none() {
        "the connection to PID 1 ended before the installer did".into()
    } else {
        fail_reason(&stdout, "")
    };
    let log = stdout.lines().filter(|l| !l.trim().is_empty()).take(MAX_LOG_LINES).map(str::to_string).collect();
    Ok(RunOutcome { ok, reason, log })
}

/// True when the installer stopped because os/authority did not admit the install.
pub fn authority_refused(reason: &str) -> bool {
    reason.starts_with("authority ")
}

/// Send `line` with one fd attached (SCM_RIGHTS) in one sendmsg; the rest of the line, if the
/// kernel took only part, follows as plain data.
#[cfg(target_os = "linux")]
fn send_with_fd(sock: &std::os::unix::net::UnixStream, line: &[u8], fd: std::os::fd::RawFd) -> std::io::Result<()> {
    use std::io::Write;
    use std::os::fd::AsRawFd;
    let space = unsafe { libc::CMSG_SPACE(std::mem::size_of::<libc::c_int>() as u32) } as usize;
    let mut cbuf = vec![0u64; space.div_ceil(8)];
    let mut iov = libc::iovec { iov_base: line.as_ptr() as *mut libc::c_void, iov_len: line.len() };
    // SAFETY: msghdr is plain data; every pointer set below outlives the sendmsg call.
    let mut msg: libc::msghdr = unsafe { std::mem::zeroed() };
    msg.msg_iov = &mut iov;
    msg.msg_iovlen = 1;
    msg.msg_control = cbuf.as_mut_ptr() as *mut libc::c_void;
    msg.msg_controllen = space as _;
    // SAFETY: the control buffer has CMSG_SPACE(4) bytes, so the first header and its data fit.
    let n = unsafe {
        let c = libc::CMSG_FIRSTHDR(&msg);
        (*c).cmsg_level = libc::SOL_SOCKET;
        (*c).cmsg_type = libc::SCM_RIGHTS;
        (*c).cmsg_len = libc::CMSG_LEN(std::mem::size_of::<libc::c_int>() as u32) as _;
        std::ptr::write_unaligned(libc::CMSG_DATA(c) as *mut libc::c_int, fd);
        libc::sendmsg(sock.as_raw_fd(), &msg, libc::MSG_NOSIGNAL)
    };
    if n < 0 {
        return Err(std::io::Error::last_os_error());
    }
    let mut w = sock;
    w.write_all(&line[n as usize..])
}

/// The read end of a close-on-exec pipe that already holds `data` (write end closed).
#[cfg(target_os = "linux")]
fn passphrase_pipe(data: &[u8]) -> std::io::Result<std::os::fd::OwnedFd> {
    use std::io::Write;
    use std::os::fd::{FromRawFd, OwnedFd};
    let mut fds = [0 as libc::c_int; 2];
    // SAFETY: fds is a valid two-int buffer.
    if unsafe { libc::pipe2(fds.as_mut_ptr(), libc::O_CLOEXEC) } != 0 {
        return Err(std::io::Error::last_os_error());
    }
    // SAFETY: pipe2 just returned these two descriptors and nothing else owns them.
    let (r, w) = unsafe { (OwnedFd::from_raw_fd(fds[0]), OwnedFd::from_raw_fd(fds[1])) };
    // At most MAX_PASSPHRASE bytes: fits the pipe buffer, so this never blocks.
    std::fs::File::from(w).write_all(data)?;
    Ok(r)
}

/// Ask PID 1 to install onto `/dev/<name>`. Blocks until PID 1 reports the installer's exit (or
/// refuses up front). The passphrase goes only into the pipe whose fd is passed.
#[cfg(target_os = "linux")]
pub fn run_install_via_init(sock: &Path, name: &str, osp1: &str, passphrase: &[u8]) -> std::io::Result<Result<RunOutcome, InitRefusal>> {
    use std::io::Read;
    use std::os::fd::AsRawFd;
    let stream = std::os::unix::net::UnixStream::connect(sock)?;
    stream.set_read_timeout(Some(INIT_READ_TIMEOUT))?;
    let read = passphrase_pipe(passphrase)?;
    let sent = send_with_fd(&stream, init_request_line(name, osp1).as_bytes(), read.as_raw_fd());
    // PID 1 has its own copy now (or never will); ours must not linger.
    drop(read);
    sent?;
    let mut raw = Vec::new();
    (&stream).take(4 << 20).read_to_end(&mut raw)?;
    Ok(parse_init_reply(&String::from_utf8_lossy(&raw), &format!("/dev/{name}")))
}

#[cfg(not(target_os = "linux"))]
pub fn run_install_via_init(_sock: &Path, _name: &str, _osp1: &str, _passphrase: &[u8]) -> std::io::Result<Result<RunOutcome, InitRefusal>> {
    Err(std::io::Error::new(std::io::ErrorKind::Unsupported, "installing runs through PID 1 in the AllternitOS image only"))
}

// ---- running the installer -------------------------------------------------------------

enum ListError {
    Missing,
    Failed(String),
}

async fn run_list(bin: &Path) -> Result<Vec<Disk>, ListError> {
    let mut cmd = tokio::process::Command::new(bin);
    cmd.arg("list").stdin(std::process::Stdio::null()).kill_on_drop(true);
    let out = match tokio::time::timeout(LIST_TIMEOUT, cmd.output()).await {
        Err(_) => return Err(ListError::Failed("allternit-install list timed out".into())),
        Ok(Err(e)) if e.kind() == std::io::ErrorKind::NotFound => return Err(ListError::Missing),
        Ok(Err(e)) => return Err(ListError::Failed(format!("allternit-install list: {e}"))),
        Ok(Ok(o)) => o,
    };
    let stdout = String::from_utf8_lossy(&out.stdout);
    if !out.status.success() {
        return Err(ListError::Failed(fail_reason(&stdout, &String::from_utf8_lossy(&out.stderr))));
    }
    Ok(parse_list(&stdout))
}

/// What one install run ended with.
#[derive(Debug)]
pub struct RunOutcome {
    pub ok: bool,
    pub reason: String,
    pub log: Vec<String>,
}

// ---- receipts and answers --------------------------------------------------------------

/// Write the signed check receipt of a person-gate refusal (no arguments, no passphrase).
/// `None` when it could not be written; the call is refused either way.
pub fn write_refusal(db: &DbHandle, signer: &ReceiptSigner, principal: &str, tenant: &str, code: &str, target: &str, now: DateTime<Utc>) -> Option<String> {
    write_receipt(db, signer, principal, tenant, "denied", code, refusal_message(code), target, now)
}

/// The receipt of a request that passed the person gate and goes on to os/authority (D10).
pub fn write_forwarded(db: &DbHandle, signer: &ReceiptSigner, principal: &str, tenant: &str, target: &str, now: DateTime<Utc>) -> Option<String> {
    let why = "A person at this device confirmed with the device passcode; os/authority admits or refuses the install.";
    write_receipt(db, signer, principal, tenant, "forwarded", "forwarded_to_os_authority", why, target, now)
}

#[allow(clippy::too_many_arguments)]
fn write_receipt(db: &DbHandle, signer: &ReceiptSigner, principal: &str, tenant: &str, decision: &str, code: &str, reason: &str, target: &str, now: DateTime<Utc>) -> Option<String> {
    let payload = json!({
        "event": "check", "tool": TOOL, "surface": "tool", "action_class": "irreversible",
        "classified_by": "host_override", "rule": "human_only", "code": code, "target": target,
        "reason": reason, "admitted_by": "os/authority",
    });
    let mut conn = db.connect().ok()?;
    let input = ReceiptInput {
        run_id: "os:install",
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
            tracing::warn!(code = ?e.code, error = %e.message, decision, "os install: could not write the receipt");
            None
        }
    }
}

fn refusal_message(code: &str) -> &'static str {
    match code {
        "presence_invalid" => "Installing erases the disk: the device passcode check did not verify. Enter the passcode again.",
        _ => "Installing erases the disk, so only a person at this device can start it, with the device passcode.",
    }
}

/// The kernel refusal shape (as `Decision::Deny`), 403.
fn refusal(code: &str, receipt_id: Option<String>) -> Response {
    let body = json!({
        "code": code, "error": "denied by the authority kernel", "message": refusal_message(code),
        "receipt_id": receipt_id, "action_class": "irreversible",
    });
    (StatusCode::FORBIDDEN, Json(body)).into_response()
}

fn err(status: StatusCode, code: &str, message: impl Into<String>) -> Response {
    (status, Json(json!({ "error": { "code": code, "message": message.into() } }))).into_response()
}

/// 501 without the installer, 409 off a live boot, else `None`.
fn host_refusal(h: &InstallHost) -> Option<Response> {
    if !h.bin.is_file() {
        return Some(err(StatusCode::NOT_IMPLEMENTED, "unsupported", format!("{} is not installed on this system", h.bin.display())));
    }
    let cmdline = std::fs::read_to_string(&h.cmdline).unwrap_or_default();
    if !is_live(&cmdline) {
        return Some(err(StatusCode::CONFLICT, "not_live", "AllternitOS is already installed: this is not a live boot"));
    }
    None
}

fn list_refusal(e: ListError) -> Response {
    match e {
        ListError::Missing => err(StatusCode::NOT_IMPLEMENTED, "unsupported", "allternit-install is not installed on this system"),
        ListError::Failed(m) => err(StatusCode::INTERNAL_SERVER_ERROR, "list_failed", m),
    }
}

/// The `GET /disks` answer for `h`.
pub async fn disks_response(h: &InstallHost) -> Response {
    if let Some(r) = host_refusal(h) {
        return r;
    }
    match run_list(&h.bin).await {
        Ok(disks) => Json(json!({ "disks": disks })).into_response(),
        Err(e) => list_refusal(e),
    }
}

// ---- handlers --------------------------------------------------------------------------

async fn get_disks(Extension(h): Extension<InstallHost>) -> Response {
    disks_response(&h).await
}

/// No `Debug`: the passphrase must never reach a log line.
#[derive(Deserialize)]
struct InstallBody {
    target: String,
    passphrase: String,
}

async fn post_install(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    Extension(h): Extension<InstallHost>,
    credential: Option<Extension<CredentialContext>>,
    headers: HeaderMap,
    Json(body): Json<InstallBody>,
) -> Response {
    let InstallBody { target, passphrase } = body;
    let mut passphrase = passphrase.into_bytes();
    let out = install(&state, &user, &h, credential.is_some(), &headers, &target, &passphrase).await;
    passphrase.fill(0);
    out
}

#[allow(clippy::too_many_arguments)]
async fn install(
    state: &Arc<AppState>,
    user: &AuthUser,
    h: &InstallHost,
    api_credential: bool,
    headers: &HeaderMap,
    target: &str,
    passphrase: &[u8],
) -> Response {
    if let Some(r) = host_refusal(h) {
        return r;
    }
    let Some(name) = target_name(target).map(str::to_string) else {
        return err(StatusCode::BAD_REQUEST, "invalid_target", "target must be a whole-disk name such as nvme0n1 or /dev/nvme0n1");
    };
    if !std::str::from_utf8(passphrase).is_ok_and(valid_passphrase) {
        return err(StatusCode::BAD_REQUEST, "invalid_passphrase", format!("the passphrase must be {MIN_PASSPHRASE} to {MAX_PASSPHRASE} bytes on one line"));
    }

    // 1. A person at this device, with a presence proof for this disk.
    let (caller, _) = crate::authority::routes::caller_and_proof(state, headers, user, api_credential).await;
    let proof = headers.get(presence::PRESENCE_PROOF_HEADER).and_then(|v| v.to_str().ok());
    let secret = crate::subscription_routes::desktop_proof_secret();
    let gate = person_gate(caller.kind == CallerKind::Human, proof, secret, &presence::os_mode(), &name, Utc::now().timestamp());
    let osp1 = match gate {
        Ok(p) => p,
        Err(code) => {
            tracing::warn!(code, kind = ?caller.kind, "os install: refused without a person's presence proof");
            let data_dir = state.db.path().parent().map(Path::to_path_buf).unwrap_or_else(|| PathBuf::from("."));
            let (db, principal, tenant) = (state.db.clone(), user.user_id.clone(), crate::authority::kernel_scope(user));
            let receipt = match crate::authority::tokens::kernel_signer(&data_dir) {
                Ok(signer) => tokio::task::spawn_blocking(move || write_refusal(&db, &signer, &principal, &tenant, code, &name, Utc::now())).await.ok().flatten(),
                Err(_) => None,
            };
            return refusal(code, receipt);
        }
    };
    if !h.init_sock.exists() {
        return err(StatusCode::NOT_IMPLEMENTED, "unsupported", format!("{} is not there: installing runs through PID 1 in the AllternitOS image", h.init_sock.display()));
    }

    // 2. One install at a time.
    let Some(guard) = h.try_busy() else {
        return err(StatusCode::CONFLICT, "busy", "an install is already running");
    };

    // 3. The target is a disk the installer offers right now.
    let disks = match run_list(&h.bin).await {
        Ok(d) => d,
        Err(e) => return list_refusal(e),
    };
    if pick_target(&name, &disks).is_none() {
        return err(StatusCode::BAD_REQUEST, "target_not_listed", format!("{name} is not one of the disks allternit-install offers"));
    }
    let dev = format!("/dev/{name}");

    // 4. Receipt: this person's request goes on to os/authority, the kernel for install (D10).
    let data_dir = state.db.path().parent().map(Path::to_path_buf).unwrap_or_else(|| PathBuf::from("."));
    let receipt_id = match crate::authority::tokens::kernel_signer(&data_dir) {
        Ok(signer) => {
            let (db, principal, tenant, t) = (state.db.clone(), user.user_id.clone(), crate::authority::kernel_scope(user), name.clone());
            tokio::task::spawn_blocking(move || write_forwarded(&db, &signer, &principal, &tenant, &t, Utc::now())).await.ok().flatten()
        }
        Err(_) => None,
    };

    // 5. Run it through PID 1 in its own task: the task owns the busy guard until PID 1 reports
    //    the installer's exit, and a dropped request does not stop it.
    let (sock, run_name) = (h.init_sock.clone(), name.clone());
    let mut pass = passphrase.to_vec();
    let task = tokio::task::spawn_blocking(move || {
        let _guard = guard;
        let r = run_install_via_init(&sock, &run_name, &osp1, &pass);
        pass.fill(0);
        r
    });
    match task.await {
        Ok(Ok(Ok(o))) if o.ok => Json(json!({ "ok": true, "target": dev, "receipt_id": receipt_id, "log": o.log })).into_response(),
        Ok(Ok(Ok(o))) if authority_refused(&o.reason) => {
            tracing::warn!(disk = %dev, reason = %o.reason, "os install: os/authority did not admit the install");
            (StatusCode::FORBIDDEN, Json(json!({ "error": { "code": "authority_refused", "message": o.reason }, "target": dev, "receipt_id": receipt_id, "log": o.log }))).into_response()
        }
        Ok(Ok(Ok(o))) => {
            tracing::warn!(disk = %dev, reason = %o.reason, "os install: allternit-install failed");
            (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({ "error": { "code": "install_failed", "message": o.reason }, "target": dev, "receipt_id": receipt_id, "log": o.log }))).into_response()
        }
        Ok(Ok(Err(InitRefusal(line)))) => match line.as_str() {
            "busy" => err(StatusCode::CONFLICT, "busy", "an install is already running"),
            "unsupported" => err(StatusCode::NOT_IMPLEMENTED, "unsupported", "allternit-install is not installed on this system"),
            other => err(StatusCode::INTERNAL_SERVER_ERROR, "install_failed", format!("PID 1 did not start the installer: {other}")),
        },
        Ok(Err(e)) if matches!(e.kind(), std::io::ErrorKind::NotFound | std::io::ErrorKind::Unsupported) => {
            err(StatusCode::NOT_IMPLEMENTED, "unsupported", format!("init.sock: {e}"))
        }
        Ok(Err(e)) => err(StatusCode::INTERNAL_SERVER_ERROR, "install_failed", format!("init.sock: {e}")),
        Err(e) => err(StatusCode::INTERNAL_SERVER_ERROR, "install_failed", format!("install task: {e}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::authority::os_person::tests::{key, mint as mint_osp1, mint_bound, NOW};
    use serde_json::Value;

    const SECRET: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
    const LIST: &str = "nvme0n1 size=512110190592 model=\"Samsung SSD 980 PRO 'X'\" removable=0\n\
                        sdb size=32010928128 model=\"\" removable=1\n\
                        install: FAIL something unrelated\n";

    fn proof_for(name: &str, sk: &ed25519_dalek::SigningKey) -> String {
        let hmac = presence::mint_autonomy(SECRET, INSTALL_METHOD, INSTALL_PATH, &presence_bound(name), NOW + 60);
        format!("{hmac}~{}", mint_bound(sk, NOW, NOW + 60, &presence_bound(name)))
    }

    #[test]
    fn list_output_parses_into_disks() {
        let disks = parse_list(LIST);
        assert_eq!(
            disks,
            vec![
                Disk { name: "nvme0n1".into(), size_bytes: 512_110_190_592, model: "Samsung SSD 980 PRO 'X'".into(), removable: false },
                Disk { name: "sdb".into(), size_bytes: 32_010_928_128, model: String::new(), removable: true },
            ]
        );
        for bad in ["", "../etc size=1 model=\"x\" removable=0", "sda size=big model=\"x\" removable=0", "sda size=1 model=\"x\" removable=2", "sda size=1 model=x removable=0"] {
            assert_eq!(parse_list_line(bad), None, "{bad:?}");
        }
        // A model that itself contains the word removable= still parses from the right.
        let odd = parse_list_line("vda size=10 model=\"a removable=1 b\" removable=0").unwrap();
        assert_eq!((odd.model.as_str(), odd.removable), ("a removable=1 b", false));
    }

    #[test]
    fn live_only_on_the_live_token() {
        assert!(is_live("BOOT_IMAGE=/vmlinuz quiet allternit.live=1 console=ttyS0"));
        assert!(!is_live("quiet allternit.live=0"));
        assert!(!is_live("quiet xallternit.live=1"));
        assert!(!is_live(""));
    }

    #[test]
    fn target_names_and_listing() {
        assert_eq!(target_name("/dev/nvme0n1"), Some("nvme0n1"));
        assert_eq!(target_name("sdb"), Some("sdb"));
        assert_eq!(target_name("/dev/../sda"), None);
        assert_eq!(target_name("/dev/sda/1"), None);
        assert_eq!(target_name(""), None);
        let disks = parse_list(LIST);
        assert!(pick_target("nvme0n1", &disks).is_some());
        assert!(pick_target("sda", &disks).is_none(), "a disk the installer did not offer (e.g. the live medium) is refused");
    }

    #[test]
    fn no_proof_or_a_bad_proof_is_refused_and_a_good_one_passes() {
        let sk = key(9);
        let on = OsMode::On(Some(sk.verifying_key()));
        let good = proof_for("nvme0n1", &sk);
        assert_eq!(person_gate(true, None, Some(SECRET), &on, "nvme0n1", NOW + 1), Err("person_required"));
        assert_eq!(person_gate(true, Some("  "), Some(SECRET), &on, "nvme0n1", NOW + 1), Err("person_required"));
        assert_eq!(person_gate(false, Some(&good), Some(SECRET), &on, "nvme0n1", NOW + 1), Err("person_required"), "a machine caller");
        let osp1 = good.split('~').nth(1).unwrap().to_string();
        assert_eq!(person_gate(true, Some(&good), Some(SECRET), &on, "nvme0n1", NOW + 1), Ok(osp1), "the bound osp1 half goes on to PID 1");
        // Both halves must be bound to this disk: a plain (unbound) osp1 half is refused.
        let plain = format!("{}~{}", good.split('~').next().unwrap(), mint_osp1(&sk, NOW, NOW + 60));
        assert_eq!(person_gate(true, Some(&plain), Some(SECRET), &on, "nvme0n1", NOW + 1), Err("presence_invalid"), "unbound osp1");
        let other_disk = format!("{}~{}", good.split('~').next().unwrap(), mint_bound(&sk, NOW, NOW + 60, &presence_bound("sdb")));
        assert_eq!(person_gate(true, Some(&other_disk), Some(SECRET), &on, "nvme0n1", NOW + 1), Err("presence_invalid"), "osp1 for another disk");
        assert_eq!(person_gate(true, Some(&good), Some(SECRET), &OsMode::Off, "nvme0n1", NOW + 1), Err("presence_invalid"), "OS host only");
        assert_eq!(person_gate(true, Some(&good), Some(SECRET), &on, "sdb", NOW + 1), Err("presence_invalid"), "bound to its disk");
        assert_eq!(person_gate(true, Some(&good), None, &on, "nvme0n1", NOW + 1), Err("presence_invalid"), "no Desktop secret");
        let hmac_only = good.split('~').next().unwrap();
        assert_eq!(person_gate(true, Some(hmac_only), Some(SECRET), &on, "nvme0n1", NOW + 1), Err("presence_invalid"), "no passcode half in OS host");
        assert_eq!(person_gate(true, Some(&good), Some(SECRET), &on, "nvme0n1", NOW + 120), Err("presence_invalid"), "expired");
        // An autonomy proof (other path) never installs.
        let other = format!(
            "{}~{}",
            presence::mint_autonomy(SECRET, "PUT", "/api/v1/kernel/autonomy", &presence_bound("nvme0n1"), NOW + 60),
            mint_bound(&sk, NOW, NOW + 60, &presence_bound("nvme0n1"))
        );
        assert_eq!(person_gate(true, Some(&other), Some(SECRET), &on, "nvme0n1", NOW + 1), Err("presence_invalid"));
    }

    #[test]
    fn a_refusal_writes_a_signed_receipt_and_carries_it() {
        let db = DbHandle::new_memory().unwrap();
        let signer = ReceiptSigner::from_seed([7u8; 32]);
        let now = crate::authority::tokens::parse_ts("2026-12-20T12:00:00Z").unwrap();
        let id = write_refusal(&db, &signer, "user_owner", "default", "person_required", "nvme0n1", now).expect("receipt written");
        let (decision, payload): (String, String) = db
            .connect()
            .unwrap()
            .query_row("SELECT decision, payload FROM kernel_receipts WHERE kind = 'check' ORDER BY idx DESC LIMIT 1", [], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap();
        assert_eq!(decision, "denied");
        let payload: Value = serde_json::from_str(&payload).unwrap();
        assert_eq!(payload["tool"], TOOL);
        assert_eq!(payload["code"], "person_required");
        assert_eq!(payload["action_class"], "irreversible");

        let r = refusal("person_required", Some(id.clone()));
        assert_eq!(r.status(), StatusCode::FORBIDDEN);
    }

    #[test]
    fn the_init_request_carries_the_bare_disk_and_proof_never_the_passphrase() {
        let line = init_request_line("nvme0n1", "osp1.acct_0123456789abcdef.1.2.ab.cd");
        assert_eq!(line, "install nvme0n1 osp1.acct_0123456789abcdef.1.2.ab.cd\n");
        assert!(!line.contains("/dev/"), "bare name, the same string the proof is bound to");
    }

    #[test]
    fn init_replies_parse() {
        let ok = "ok\nlog install: authority ALLOW action=os.install:nvme0n1\nlog install: done target=/dev/nvme0n1\nexit 0\n";
        let o = parse_init_reply(ok, "/dev/nvme0n1").unwrap();
        assert!(o.ok);
        assert_eq!(o.log.len(), 2);
        let refused = "ok\nlog install: FAIL authority decision DENY for os.install (person_proof_used); the install needs a fresh device passcode proof for this disk\nexit 1\n";
        let r = parse_init_reply(refused, "/dev/nvme0n1").unwrap();
        assert!(!r.ok && authority_refused(&r.reason), "{}", r.reason);
        let failed = parse_init_reply("ok\nlog install: FAIL mkfs.ext4 not found\nexit 1\n", "/dev/nvme0n1").unwrap();
        assert!(!failed.ok && !authority_refused(&failed.reason));
        // exit 0 without the done line for this disk is not a success; a cut connection neither.
        assert!(!parse_init_reply("ok\nlog install: done target=/dev/sdb\nexit 0\n", "/dev/nvme0n1").unwrap().ok);
        let cut = parse_init_reply("ok\nlog install: writing\n", "/dev/nvme0n1").unwrap();
        assert!(!cut.ok && cut.reason.contains("PID 1"));
        assert_eq!(parse_init_reply("busy\n", "/dev/nvme0n1").unwrap_err(), InitRefusal("busy".into()));
        assert_eq!(parse_init_reply("", "/dev/nvme0n1").unwrap_err(), InitRefusal("no answer".into()));
    }

    #[test]
    fn done_line_must_name_the_target() {
        let out = "install: authority ALLOW action=os.install:nvme0n1\ninstall: done target=/dev/nvme0n1\n";
        assert!(install_succeeded(out, "/dev/nvme0n1"));
        assert!(!install_succeeded(out, "/dev/sdb"));
        assert!(!install_succeeded("install: FAIL nope\n", "/dev/nvme0n1"));
        assert_eq!(fail_reason("install: writing\ninstall: FAIL the passphrase must be at least 8 bytes\n", ""), "the passphrase must be at least 8 bytes");
    }

    fn host_with(bin_exists: bool, cmdline: &str) -> (tempfile::TempDir, InstallHost) {
        let d = tempfile::tempdir().unwrap();
        let bin = d.path().join("allternit-install");
        if bin_exists {
            std::fs::write(&bin, "").unwrap();
        }
        let cl = d.path().join("cmdline");
        std::fs::write(&cl, cmdline).unwrap();
        (d, InstallHost::new(bin, cl))
    }

    #[tokio::test]
    async fn not_live_is_409_and_a_missing_installer_is_501() {
        let (_d, h) = host_with(true, "quiet console=ttyS0\n");
        let r = disks_response(&h).await;
        assert_eq!(r.status(), StatusCode::CONFLICT);
        let (_d2, h2) = host_with(false, "quiet allternit.live=1\n");
        assert_eq!(disks_response(&h2).await.status(), StatusCode::NOT_IMPLEMENTED);
        assert!(host_refusal(&host_with(true, "allternit.live=1").1).is_none());
    }

    #[test]
    fn one_install_at_a_time() {
        let (_d, h) = host_with(true, "allternit.live=1");
        let g = h.try_busy().expect("free");
        assert!(h.try_busy().is_none(), "a second install is busy");
        assert!(h.clone().try_busy().is_none(), "clones share the slot");
        drop(g);
        assert!(h.try_busy().is_some(), "freed when the first ends");
    }

    #[test]
    fn passphrase_rules() {
        assert!(valid_passphrase("12345678"));
        assert!(!valid_passphrase("1234567"));
        assert!(!valid_passphrase("12345678\nmore"));
        assert!(!valid_passphrase(&"x".repeat(MAX_PASSPHRASE + 1)));
    }
}
