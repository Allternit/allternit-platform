//! Install AllternitOS onto an internal disk from the live medium (plan step 144a, D8/D10).
//! The work is done by `allternit-install` (os/install, step 142); these routes list its target
//! disks and start one install for the onboarding "Install AllternitOS" step (144b).
//!
//! | Route | Answer |
//! |---|---|
//! | `GET  /api/v1/os/install/disks` | 200 `{ "disks": [{ name, size_bytes, model, removable }] }` |
//! | `POST /api/v1/os/install` `{ target, passphrase, approval_token? }` | 200 `{ ok: true, target, receipt_id, log }` |
//!
//! Both answer 501 `unsupported` when the installer binary is missing (path from
//! `ALLTERNIT_INSTALL_BIN`, default `/usr/bin/allternit-install`) and 409 `not_live` unless the
//! kernel command line has `allternit.live=1`. Errors use the `{ "error": { code, message } }`
//! shape of the other `/api/v1/os/*` routes; refusals by the person gate or the kernel use the
//! kernel refusal shape (`{ code, error, message, receipt_id, ... }`).
//!
//! **POST is human-only (class `irreversible`).** In order:
//! 1. **Person.** The caller must be a person ([`crate::authority::routes::caller_and_proof`]) and
//!    send `x-allternit-presence-proof` minted by Electron main for this install:
//!    [`presence::verify_autonomy`] with method `POST`, path [`INSTALL_PATH`] and the bound value
//!    [`presence_bound`] (`os.install:<disk name>`). In the OS host that goes through the same
//!    `os_gate` as approvals, so the proof is `<v1 HMAC>~<osp1 person proof>` and both halves
//!    must verify (the device passcode). No proof, or a machine caller: 403 `person_required`;
//!    a proof that does not verify: 403 `presence_invalid`. Either refusal writes a signed check
//!    receipt (decision `denied`) first and carries its `receipt_id`.
//! 2. **One at a time.** A second install while one runs: 409 `busy`.
//! 3. **Target.** It must be one of the disks `allternit-install list` gives right now: 400
//!    `target_not_listed` (the installer also refuses the live medium itself).
//! 4. **Kernel.** `check` with source `native`, tool `os.install`, class `irreversible` (host
//!    override; arguments `{ target }` only). Enforce mode without an `approval_token` for this
//!    exact action: 403 `approval_required` with the request to approve.
//! 5. **Run.** `allternit-install install --target /dev/<name> --passphrase-fd <N>`. The
//!    passphrase is written into a pipe whose read end the child inherits as fd N; it never goes
//!    into argv, the environment or a log. `install: done target=/dev/<name>` with exit 0 is
//!    200; anything else is 500 `install_failed` with the installer's `install: FAIL` line.
//!    The installer itself also asks os/authority (D10) before it writes.
//!
//! The run happens in its own task, so a dropped request never interrupts a disk write and the
//! busy flag is held until the installer exits.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use allternit_authority::{ActionClass, CallerKind, ReceiptKind};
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
use crate::authority::check::{check, Action, CheckCtx, Source, CHECK_SCHEMA_ID};
use crate::authority::presence::{self, OsMode};
use crate::db::DbHandle;
use crate::enterprise_auth::CredentialContext;
use crate::AppState;

/// Env override for the installer path.
pub const INSTALL_BIN_ENV: &str = "ALLTERNIT_INSTALL_BIN";
pub const DEFAULT_INSTALL_BIN: &str = "/usr/bin/allternit-install";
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
const MAX_LOG_LINES: usize = 200;

/// Where the installer and the kernel command line are, and whether an install is running.
#[derive(Clone)]
pub struct InstallHost {
    pub bin: PathBuf,
    pub cmdline: PathBuf,
    busy: Arc<AtomicBool>,
}

impl InstallHost {
    pub fn new(bin: PathBuf, cmdline: PathBuf) -> Self {
        Self { bin, cmdline, busy: Arc::new(AtomicBool::new(false)) }
    }

    /// The image's installer (or `ALLTERNIT_INSTALL_BIN`) and `/proc/cmdline`.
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

/// The person gate. `Err` carries the refusal code (`person_required` or `presence_invalid`).
pub fn person_gate(human: bool, proof: Option<&str>, secret: Option<&str>, mode: &OsMode, name: &str, now: i64) -> Result<(), &'static str> {
    let proof = proof.map(str::trim).unwrap_or("");
    if !human || proof.is_empty() {
        return Err("person_required");
    }
    let Some(secret) = secret else {
        return Err("presence_invalid");
    };
    if presence::verify_autonomy_in(mode, secret, proof, INSTALL_METHOD, INSTALL_PATH, &presence_bound(name), now) {
        Ok(())
    } else {
        Err("presence_invalid")
    }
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

/// `allternit-install install --target <dev> --passphrase-fd <fd>`. The passphrase is not an
/// argument: it waits in the pipe behind `fd`.
pub fn install_command(bin: &Path, dev: &str, fd: i32) -> std::process::Command {
    let mut cmd = std::process::Command::new(bin);
    cmd.arg("install").arg("--target").arg(dev).arg("--passphrase-fd").arg(fd.to_string());
    cmd.stdin(std::process::Stdio::null()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped());
    cmd
}

fn valid_passphrase(p: &str) -> bool {
    (MIN_PASSPHRASE..=MAX_PASSPHRASE).contains(&p.len()) && !p.bytes().any(|b| b == 0 || b == b'\n' || b == b'\r')
}

// ---- the passphrase pipe ---------------------------------------------------------------

/// The read end of a pipe that already holds the passphrase (write end closed), and the command
/// that will read it.
#[cfg(unix)]
pub struct Prepared {
    pub cmd: std::process::Command,
    pub read: std::os::fd::OwnedFd,
}

/// Build the install command and its passphrase pipe. Both ends are close-on-exec, so no other
/// child spawned meanwhile inherits them; this child's `pre_exec` clears the flag on the read
/// end only. The passphrase (at most [`MAX_PASSPHRASE`] bytes) fits the pipe buffer, so it is
/// written and the write end closed before the child starts: the child reads it, then EOF.
#[cfg(unix)]
pub fn prepare_install(bin: &Path, dev: &str, passphrase: &[u8]) -> std::io::Result<Prepared> {
    use std::io::Write;
    use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
    use std::os::unix::process::CommandExt;

    let mut fds = [0 as libc::c_int; 2];
    // SAFETY: fds is a valid two-int buffer.
    if unsafe { libc::pipe(fds.as_mut_ptr()) } != 0 {
        return Err(std::io::Error::last_os_error());
    }
    // SAFETY: pipe() just returned these two descriptors and nothing else owns them.
    let (read, write) = unsafe { (OwnedFd::from_raw_fd(fds[0]), OwnedFd::from_raw_fd(fds[1])) };
    for fd in [read.as_raw_fd(), write.as_raw_fd()] {
        // SAFETY: fcntl on a descriptor we own.
        if unsafe { libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC) } != 0 {
            return Err(std::io::Error::last_os_error());
        }
    }
    let mut w = std::fs::File::from(write);
    w.write_all(passphrase)?;
    drop(w);
    let rfd = read.as_raw_fd();
    let mut cmd = install_command(bin, dev, rfd);
    // SAFETY: only async-signal-safe calls (fcntl) between fork and exec.
    unsafe {
        cmd.pre_exec(move || {
            let flags = libc::fcntl(rfd, libc::F_GETFD);
            if flags < 0 || libc::fcntl(rfd, libc::F_SETFD, flags & !libc::FD_CLOEXEC) < 0 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    Ok(Prepared { cmd, read })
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
pub struct RunOutcome {
    pub ok: bool,
    pub reason: String,
    pub log: Vec<String>,
}

/// Run the installer for `dev` with the passphrase on a pipe. Blocks until it exits.
#[cfg(unix)]
pub async fn run_install(bin: &Path, dev: &str, passphrase: &[u8]) -> std::io::Result<RunOutcome> {
    let Prepared { cmd, read } = prepare_install(bin, dev, passphrase)?;
    let mut cmd = tokio::process::Command::from(cmd);
    // A dropped request must not stop a disk write halfway.
    cmd.kill_on_drop(false);
    let child = cmd.spawn();
    // The child has its copy (or failed to start); ours must not linger.
    drop(read);
    let out = child?.wait_with_output().await?;
    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    let ok = out.status.success() && install_succeeded(&stdout, dev);
    let reason = if ok { String::new() } else { fail_reason(&stdout, &String::from_utf8_lossy(&out.stderr)) };
    let log = stdout.lines().filter(|l| !l.trim().is_empty()).take(MAX_LOG_LINES).map(str::to_string).collect();
    Ok(RunOutcome { ok, reason, log })
}

#[cfg(not(unix))]
pub async fn run_install(_bin: &Path, _dev: &str, _passphrase: &[u8]) -> std::io::Result<RunOutcome> {
    Err(std::io::Error::new(std::io::ErrorKind::Unsupported, "allternit-install runs on Linux only"))
}

// ---- receipts and answers --------------------------------------------------------------

/// Write the signed check receipt of a person-gate refusal (no arguments, no passphrase).
/// `None` when it could not be written; the call is refused either way.
pub fn write_refusal(db: &DbHandle, signer: &ReceiptSigner, principal: &str, tenant: &str, code: &str, target: &str, now: DateTime<Utc>) -> Option<String> {
    let payload = json!({
        "event": "check", "tool": TOOL, "surface": "tool", "action_class": "irreversible",
        "classified_by": "host_override", "rule": "human_only", "code": code, "target": target,
        "reason": refusal_message(code),
    });
    let mut conn = db.connect().ok()?;
    let input = ReceiptInput {
        run_id: "os:install",
        principal,
        tenant,
        kind: ReceiptKind::Check,
        schema_id: CHECK_SCHEMA_ID,
        decision: "denied",
        payload,
        idempotency_key: None,
    };
    match append(&mut conn, signer, input, now) {
        Ok(id) => Some(id),
        Err(e) => {
            tracing::warn!(code = ?e.code, error = %e.message, "os install: could not write the refusal receipt");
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
    #[serde(default)]
    approval_token: Option<String>,
}

async fn post_install(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    Extension(h): Extension<InstallHost>,
    credential: Option<Extension<CredentialContext>>,
    headers: HeaderMap,
    Json(body): Json<InstallBody>,
) -> Response {
    let InstallBody { target, passphrase, approval_token } = body;
    let mut passphrase = passphrase.into_bytes();
    let out = install(&state, &user, &h, credential.is_some(), &headers, &target, &passphrase, approval_token).await;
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
    approval_token: Option<String>,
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
    if let Err(code) = gate {
        tracing::warn!(code, kind = ?caller.kind, "os install: refused without a person's presence proof");
        let data_dir = state.db.path().parent().map(Path::to_path_buf).unwrap_or_else(|| PathBuf::from("."));
        let (db, principal, tenant) = (state.db.clone(), user.user_id.clone(), crate::authority::kernel_scope(user));
        let receipt = match crate::authority::tokens::kernel_signer(&data_dir) {
            Ok(signer) => tokio::task::spawn_blocking(move || write_refusal(&db, &signer, &principal, &tenant, code, &name, Utc::now())).await.ok().flatten(),
            Err(_) => None,
        };
        return refusal(code, receipt);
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

    // 4. The kernel: irreversible, human-only.
    let mut ctx = CheckCtx::for_user(state.db.clone(), user).with_token(approval_token);
    ctx.class_override = Some((ActionClass::Irreversible, "os.install erases the target disk"));
    let decision = check(&ctx, &Action::new(Source::Native, TOOL, &json!({ "target": dev }))).await;
    if let Some(body) = decision.refusal() {
        return (StatusCode::FORBIDDEN, Json::<Value>(body)).into_response();
    }
    let receipt_id = match &decision {
        crate::authority::check::Decision::Allow { receipt_id, .. } => receipt_id.clone(),
        _ => None,
    };

    // 5. Run it in its own task: it owns the busy guard until the installer exits.
    let (bin, run_dev) = (h.bin.clone(), dev.clone());
    let mut pass = passphrase.to_vec();
    let task = tokio::spawn(async move {
        let _guard = guard;
        let r = run_install(&bin, &run_dev, &pass).await;
        pass.fill(0);
        r
    });
    match task.await {
        Ok(Ok(o)) if o.ok => Json(json!({ "ok": true, "target": dev, "receipt_id": receipt_id, "log": o.log })).into_response(),
        Ok(Ok(o)) => {
            tracing::warn!(disk = %dev, reason = %o.reason, "os install: allternit-install failed");
            (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({ "error": { "code": "install_failed", "message": o.reason }, "target": dev, "receipt_id": receipt_id, "log": o.log }))).into_response()
        }
        Ok(Err(e)) if e.kind() == std::io::ErrorKind::NotFound => list_refusal(ListError::Missing),
        Ok(Err(e)) => err(StatusCode::INTERNAL_SERVER_ERROR, "install_failed", format!("allternit-install: {e}")),
        Err(e) => err(StatusCode::INTERNAL_SERVER_ERROR, "install_failed", format!("install task: {e}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::authority::os_person::tests::{key, mint as mint_osp1, NOW};

    const SECRET: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
    const LIST: &str = "nvme0n1 size=512110190592 model=\"Samsung SSD 980 PRO 'X'\" removable=0\n\
                        sdb size=32010928128 model=\"\" removable=1\n\
                        install: FAIL something unrelated\n";

    fn proof_for(name: &str, sk: &ed25519_dalek::SigningKey) -> String {
        let hmac = presence::mint_autonomy(SECRET, INSTALL_METHOD, INSTALL_PATH, &presence_bound(name), NOW + 60);
        format!("{hmac}~{}", mint_osp1(sk, NOW, NOW + 60))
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
        assert_eq!(person_gate(true, Some(&good), Some(SECRET), &on, "nvme0n1", NOW + 1), Ok(()));
        assert_eq!(person_gate(true, Some(&good), Some(SECRET), &on, "sdb", NOW + 1), Err("presence_invalid"), "bound to its disk");
        assert_eq!(person_gate(true, Some(&good), None, &on, "nvme0n1", NOW + 1), Err("presence_invalid"), "no Desktop secret");
        let hmac_only = good.split('~').next().unwrap();
        assert_eq!(person_gate(true, Some(hmac_only), Some(SECRET), &on, "nvme0n1", NOW + 1), Err("presence_invalid"), "no passcode half in OS host");
        assert_eq!(person_gate(true, Some(&good), Some(SECRET), &on, "nvme0n1", NOW + 120), Err("presence_invalid"), "expired");
        // An autonomy proof (other path) never installs.
        let other = format!(
            "{}~{}",
            presence::mint_autonomy(SECRET, "PUT", "/api/v1/kernel/autonomy", &presence_bound("nvme0n1"), NOW + 60),
            mint_osp1(&sk, NOW, NOW + 60)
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
    fn the_passphrase_is_never_in_the_built_command() {
        let pass = "correct horse battery staple";
        let cmd = install_command(Path::new("/usr/bin/allternit-install"), "/dev/nvme0n1", 7);
        let args: Vec<String> = cmd.get_args().map(|a| a.to_string_lossy().into_owned()).collect();
        assert_eq!(args, ["install", "--target", "/dev/nvme0n1", "--passphrase-fd", "7"]);
        assert!(cmd.get_envs().all(|(k, v)| !k.to_string_lossy().contains(pass) && !v.is_some_and(|v| v.to_string_lossy().contains(pass))));
    }

    #[cfg(unix)]
    #[test]
    fn prepare_puts_the_passphrase_in_the_pipe_not_in_argv_or_env() {
        use std::io::Read;
        use std::os::fd::AsRawFd;
        let pass = b"correct horse battery staple";
        let p = prepare_install(Path::new("/usr/bin/allternit-install"), "/dev/nvme0n1", pass).unwrap();
        let fd = p.read.as_raw_fd().to_string();
        let args: Vec<String> = p.cmd.get_args().map(|a| a.to_string_lossy().into_owned()).collect();
        assert_eq!(args, ["install", "--target", "/dev/nvme0n1", "--passphrase-fd", fd.as_str()]);
        let text = String::from_utf8_lossy(pass);
        assert!(args.iter().all(|a| !a.contains(text.as_ref())));
        assert!(p.cmd.get_envs().all(|(_, v)| !v.is_some_and(|v| v.to_string_lossy().contains(text.as_ref()))));
        let mut got = Vec::new();
        std::fs::File::from(p.read).read_to_end(&mut got).unwrap();
        assert_eq!(got, pass, "the pipe holds the passphrase, then EOF");
    }

    #[test]
    fn done_line_must_name_the_target() {
        let out = "install: authority ALLOW class=irreversible\ninstall: done target=/dev/nvme0n1\n";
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
