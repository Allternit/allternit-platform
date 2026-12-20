//! allternit-loops: AllternitOS self-maintenance loops. Linux only at run time.
//!
//!   allternit-loops [run]                   the service: read events.sock, run the heal loop
//!   allternit-loops clear-cache [--root DIR] [--dry-run]
//!                                           run by PID 1 as root for `heal-clear-cache`
//!
//! The service runs as uid/gid 904 with supplementary group 903 (to connect to the root:903
//! 0660 sockets). It reads `/run/allternit/events.sock`, decides in heal.rs, and asks PID 1 to
//! act over `/run/allternit/init.sock` (`heal-desktop-fallback`, `heal-clear-cache`,
//! `pack-switch <slot>`); it never acts as root itself. It writes a receipt per action to
//! `/state/loops/receipts.jsonl` and inbox items to `/state/inbox/` (PID 1 makes both dirs).
//!
//! Step 159 (improve.rs) and step 160 (learn.rs) are one-shot verbs, not part of `run`:
//!
//!   allternit-loops improve --fake-engine [--candidate better|worse|flaky] [--shadow N]
//!                                           prints `improve: rejected` or `improve: promoted`
//!   allternit-loops learn --dry-run         prints `learn: dry-run plan ok`
//!
//! Both act through the same [`init_request`] and [`Receipts`] as heal.

mod heal;
mod improve;
mod learn;

use allternit_init::control;
use allternit_init::events::{self, Envelope};
use heal::{Action, CacheKind, Heal};
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// PID 1's control socket (linux.rs `CONTROL_SOCK`).
const CONTROL_SOCK: &str = "/run/allternit/init.sock";
const RECEIPTS: &str = "/state/loops/receipts.jsonl";
/// os/authority's socket; its `receipt` call (uid 904 only) signs our records into its ledger.
const AUTHORITY_SOCK: &str = "/run/allternit/authority.sock";
const INBOX: &str = "/state/inbox";
const MODELS: &str = "/state/models";
/// How often the pack slot is checked without a model crash.
const PACK_CHECK: Duration = Duration::from_secs(300);

fn now_secs() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

fn main() {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    let code = match argv.first().map(String::as_str) {
        None | Some("run") => run(),
        Some("clear-cache") => clear_cache(argv.get(1..).unwrap_or(&[])),
        Some("improve") => improve::cli(argv.get(1..).unwrap_or(&[])),
        Some("learn") => learn::cli(argv.get(1..).unwrap_or(&[])),
        _ => {
            eprintln!(
                "usage: allternit-loops [run] | clear-cache [--root DIR] [--dry-run]\n       \
                 allternit-loops improve --fake-engine [--candidate better|worse|flaky] [--shadow N] [--suite F] [--receipts F]\n       \
                 allternit-loops learn --dry-run [--traces DIR] [--out DIR] [--receipts F]"
            );
            2
        }
    };
    std::process::exit(code);
}

// --- the service ---------------------------------------------------------------------------

fn run() -> i32 {
    println!("heal: loop started");
    let mut heal = Heal::new();
    let mut receipts = Receipts::open(Path::new(RECEIPTS));
    let mut last_pack_check: Option<Instant> = None;
    loop {
        let stream = match UnixStream::connect(events::EVENTS_SOCK) {
            Ok(s) => s,
            Err(_) => {
                std::thread::sleep(Duration::from_secs(2));
                continue;
            }
        };
        let _ = stream.set_read_timeout(Some(Duration::from_secs(30)));
        let mut reader = BufReader::new(stream);
        let mut line = String::new();
        loop {
            match reader.read_line(&mut line) {
                Ok(0) => break,
                Ok(_) if line.ends_with('\n') => {
                    if let Some(env) = Envelope::parse(&line) {
                        if let Some(a) = heal.on_event(&env) {
                            act(&mut heal, &mut receipts, a);
                        }
                    }
                    line.clear();
                }
                Ok(_) => {}
                Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => {}
                Err(_) => break,
            }
            if heal.model_failing() || last_pack_check.map_or(true, |t| t.elapsed() >= PACK_CHECK) {
                last_pack_check = Some(Instant::now());
                if let Some(a) = pack_check(&mut heal) {
                    act(&mut heal, &mut receipts, a);
                }
            }
        }
        // PID 1 closed the stream (it never should): reconnect; replayed history is deduped by seq.
        std::thread::sleep(Duration::from_secs(1));
    }
}

fn pack_check(heal: &mut Heal) -> Option<Action> {
    let view = std::fs::read(Path::new(MODELS).join("registry.json")).ok().and_then(|b| heal::parse_registry(&b));
    let complete = view.as_ref().map_or(false, |v| Path::new(MODELS).join(&v.active).join("complete.json").is_file());
    heal.check_pack(view.as_ref(), &|p| std::fs::metadata(p).ok().map(|m| m.len()), complete)
}

fn act(heal: &mut Heal, receipts: &mut Receipts, a: Action) {
    match &a {
        Action::DesktopFallback { crashes } => {
            println!("heal: desktop crashed {crashes} times in 5 min, asking init for the recovery console");
            let r = init_request("heal-desktop-fallback");
            let ok = r.first == "ok";
            receipts.write(a.name(), &format!("crashes={crashes}"), &r.summary(), ok);
            if ok {
                write_inbox(
                    "heal.desktop_fallback",
                    "The desktop stopped and the recovery console started",
                    &format!(
                        "The desktop crashed {crashes} times in 5 minutes, so AllternitOS stopped it and started the \
                         Gizzi terminal on tty1. Restart the computer to try the desktop again."
                    ),
                );
            } else {
                println!("heal: desktop fallback refused ({})", r.first);
                heal.action_failed(&a);
            }
        }
        Action::ClearCache { free_bytes, free_pct } => {
            println!("heal: /state low ({free_pct:.1}% free, {free_bytes} bytes), clearing caches");
            let r = init_request("heal-clear-cache");
            let ok = r.first == "ok" && r.exit.as_deref() == Some("exit 0");
            let freed = r.logs.iter().find(|l| l.starts_with("heal: cache freed")).cloned().unwrap_or_default();
            receipts.write(a.name(), &format!("free_bytes={free_bytes} free_pct={free_pct:.1} {freed}"), &r.summary(), ok);
            if !ok {
                println!("heal: cache clear did not finish ({})", r.summary());
            }
        }
        Action::PackRollback { from, to, reason } => {
            println!("heal: pack rollback slot={to} from={from} reason={reason}");
            let r = init_request(&format!("pack-switch {to}"));
            let ok = r.first == "ok" && r.exit.as_deref() == Some("exit 0");
            receipts.write(a.name(), &format!("from={from} to={to} reason={reason}"), &r.summary(), ok);
            if ok {
                println!("heal: pack rollback ok slot={to}");
                write_inbox(
                    "heal.pack_rollback",
                    "Models went back to the previous pack",
                    &format!("The active model pack (slot {from}) failed ({reason}), so AllternitOS switched back to slot {to}."),
                );
            } else {
                println!("heal: pack rollback FAIL slot={to} ({})", r.summary());
            }
        }
    }
}

/// PID 1's answer: the first line, the `log` lines, and the `exit` line of a root job.
struct Reply {
    first: String,
    logs: Vec<String>,
    exit: Option<String>,
}

impl Reply {
    fn summary(&self) -> String {
        match &self.exit {
            Some(e) => format!("{} / {e}", self.first),
            None => self.first.clone(),
        }
    }
}

/// One init.sock request (one line per connection). Root jobs stream `log` lines, then `exit`.
fn init_request(line: &str) -> Reply {
    let mut r = Reply { first: String::new(), logs: Vec::new(), exit: None };
    let mut s = match UnixStream::connect(CONTROL_SOCK) {
        Ok(s) => s,
        Err(e) => {
            r.first = format!("failed connect {CONTROL_SOCK}: {e}");
            return r;
        }
    };
    let _ = s.set_read_timeout(Some(Duration::from_secs(120)));
    if let Err(e) = s.write_all(format!("{line}\n").as_bytes()) {
        r.first = format!("failed write: {e}");
        return r;
    }
    let end = Instant::now() + Duration::from_secs(900);
    for l in BufReader::new(s).lines() {
        let Ok(l) = l else { break };
        if r.first.is_empty() {
            r.first = l;
            if r.first != "ok" {
                break;
            }
        } else if let Some(rest) = l.strip_prefix("log ") {
            r.logs.push(rest.to_string());
        } else if l.starts_with("exit") {
            r.exit = Some(l);
            break;
        }
        if Instant::now() > end {
            break;
        }
    }
    if r.first.is_empty() {
        r.first = "failed no reply".into();
    }
    r
}

/// The heal receipt chain (heal.rs `receipt_line`).
/// Heal / improve / learn receipts. The default ledger ([`RECEIPTS`]) goes to os/authority's
/// signed, chained ledger through its `receipt` call (step 162); when the authority socket is
/// down or refuses, the line goes to the local hash-chained file as before. An explicit
/// `--receipts FILE` (tests, CI) stays local only.
struct Receipts {
    path: PathBuf,
    seq: u64,
    prev: String,
    authority: bool,
}

impl Receipts {
    fn open(path: &Path) -> Receipts {
        let text = std::fs::read_to_string(path).unwrap_or_default();
        let last = text.lines().rev().find(|l| !l.trim().is_empty());
        let seq = last
            .and_then(|l| serde_json::from_str::<serde_json::Value>(l).ok())
            .and_then(|v| v.get("seq").and_then(serde_json::Value::as_u64))
            .unwrap_or(0);
        let prev = last.map(heal::line_hash).unwrap_or_else(|| heal::GENESIS.to_string());
        Receipts { path: path.to_path_buf(), seq, prev, authority: path == Path::new(RECEIPTS) }
    }

    fn write(&mut self, action: &str, detail: &str, result: &str, ok: bool) {
        let seq = self.seq + 1;
        let line = heal::receipt_line(seq, now_secs(), &self.prev, action, detail, result, ok);
        if self.authority {
            match authority_receipt(receipt_source(action), action, &line, ok) {
                Ok(id) => {
                    println!("loops: receipt {action} signed {id}");
                    return;
                }
                Err(e) => println!("loops: authority receipt failed ({e}); writing the local file"),
            }
        }
        let written = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .mode(0o600)
            .open(&self.path)
            .and_then(|mut f| f.write_all(format!("{line}\n").as_bytes()));
        match written {
            Ok(()) => {
                self.seq = seq;
                self.prev = heal::line_hash(&line);
            }
            // No /state (state=none boots): the console line is the only record.
            Err(e) => println!("heal: receipt not written ({e}): {line}"),
        }
    }
}

/// The authority `source` for a loops action: `os.loops.improve`, `os.loops.learn` or
/// `os.loops.heal`.
fn receipt_source(action: &str) -> &'static str {
    if action.starts_with("improve-") {
        "os.loops.improve"
    } else if action.starts_with("learn-") {
        "os.loops.learn"
    } else {
        "os.loops.heal"
    }
}

/// One framed `receipt` call to os/authority (4-byte big-endian length, then JSON). The record
/// is our receipt line as a string. The authority's `receipt_id`, or why not.
fn authority_receipt(source: &str, action: &str, record: &str, ok: bool) -> Result<String, String> {
    let sock = std::env::var("ALLTERNIT_AUTHORITY_SOCK").unwrap_or_else(|_| AUTHORITY_SOCK.into());
    let mut s = UnixStream::connect(&sock).map_err(|e| format!("{sock}: {e}"))?;
    let _ = s.set_read_timeout(Some(Duration::from_secs(3)));
    let _ = s.set_write_timeout(Some(Duration::from_secs(3)));
    let req = serde_json::json!({"v": 1, "id": "loops", "call": "receipt",
        "caller": {"kind": "service", "principal": "os.loops"},
        "body": {"source": source, "action": action, "record": record, "ok": ok}})
    .to_string();
    let len = u32::try_from(req.len()).map_err(|_| "record too large".to_string())?;
    s.write_all(&len.to_be_bytes()).and_then(|_| s.write_all(req.as_bytes())).map_err(|e| e.to_string())?;
    let mut head = [0u8; 4];
    s.read_exact(&mut head).map_err(|e| e.to_string())?;
    let n = u32::from_be_bytes(head) as usize;
    if n > 1 << 20 {
        return Err("reply frame too large".into());
    }
    let mut buf = vec![0u8; n];
    s.read_exact(&mut buf).map_err(|e| e.to_string())?;
    let v: serde_json::Value = serde_json::from_slice(&buf).map_err(|e| e.to_string())?;
    let body = &v["body"];
    match (body["decision"].as_str(), body["receipt_id"].as_str()) {
        (Some("ALLOW"), Some(id)) => Ok(id.to_string()),
        _ => Err(body["reason"].as_str().or(v["error"]["code"].as_str()).unwrap_or("no answer").to_string()),
    }
}

/// One inbox item: `/state/inbox/<unix secs>-<kind>.json`, written to a temp name then renamed,
/// mode 0640 (group 903 reads it).
fn write_inbox(kind: &str, title: &str, body: &str) {
    let at = now_secs();
    let id = format!("{at}-{kind}");
    let item = heal::inbox_item(&id, at, kind, title, body);
    let dir = Path::new(INBOX);
    let tmp = dir.join(format!(".{id}.tmp"));
    let dst = dir.join(format!("{id}.json"));
    let res = std::fs::OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(true)
        .mode(0o640)
        .open(&tmp)
        .and_then(|mut f| f.write_all(item.to_string().as_bytes()).and_then(|_| f.sync_all()))
        .and_then(|_| std::fs::rename(&tmp, &dst));
    if let Err(e) = res {
        println!("heal: inbox item not written ({e})");
    }
}

// --- clear-cache (root, through PID 1) ------------------------------------------------------

#[derive(Default)]
struct Tally {
    bytes: u64,
    files: u64,
    models: u64,
    desktop: u64,
    tmp: u64,
}

/// Bytes and files under `p`, never following a link, at most 64 levels deep.
fn tree_size(p: &Path, depth: u32) -> (u64, u64) {
    let Ok(m) = std::fs::symlink_metadata(p) else { return (0, 0) };
    if !m.is_dir() || depth > 64 {
        return (m.len(), 1);
    }
    let mut total = (0, 0);
    if let Ok(rd) = std::fs::read_dir(p) {
        for e in rd.flatten() {
            let (b, f) = tree_size(&e.path(), depth + 1);
            total = (total.0 + b, total.1 + f);
        }
    }
    total
}

/// Every component of `rel` under `root` is a real directory (no symlink anywhere), so a
/// planted link cannot point the delete at another tree.
fn real_dirs(root: &Path, rel: &Path) -> bool {
    let mut p = root.to_path_buf();
    if !std::fs::symlink_metadata(&p).map_or(false, |m| m.is_dir()) {
        return false;
    }
    for c in rel.components() {
        p.push(c);
        match std::fs::symlink_metadata(&p) {
            Ok(m) if m.is_dir() && !m.file_type().is_symlink() => {}
            _ => return false,
        }
    }
    true
}

/// Delete `root/rel` when the allowlist says so.
fn consider(root: &Path, rel: &Path, active: Option<&str>, now: u64, dry: bool, t: &mut Tally) {
    let p = root.join(rel);
    let Ok(m) = std::fs::symlink_metadata(&p) else { return };
    let age = now.saturating_sub(u64::try_from(m.mtime()).unwrap_or(u64::MAX));
    let Some(kind) = heal::clearable(rel, active, age) else { return };
    let (bytes, files) = tree_size(&p, 0);
    if !dry {
        let res = if m.is_dir() { std::fs::remove_dir_all(&p) } else { std::fs::remove_file(&p) };
        if let Err(e) = res {
            println!("heal: cache keep {} ({e})", rel.display());
            return;
        }
    }
    t.bytes += bytes;
    t.files += files;
    match kind {
        CacheKind::ModelPart => t.models += bytes,
        CacheKind::Desktop => t.desktop += bytes,
        CacheKind::Tmp => t.tmp += bytes,
    }
}

/// Consider every entry of `root/rel_dir` (only when the whole chain is real directories).
fn consider_dir(root: &Path, rel_dir: &str, active: Option<&str>, now: u64, dry: bool, t: &mut Tally) {
    let rel_dir = Path::new(rel_dir);
    if !real_dirs(root, rel_dir) {
        return;
    }
    let Ok(rd) = std::fs::read_dir(root.join(rel_dir)) else { return };
    for e in rd.flatten() {
        consider(root, &rel_dir.join(e.file_name()), active, now, dry, t);
    }
}

/// Drop to `uid`/`gid` with no supplementary groups. Irreversible; true when it took.
fn drop_to(uid: u32, gid: u32) -> bool {
    // SAFETY: plain credential syscalls on this single-threaded process.
    unsafe { libc::setgroups(0, std::ptr::null()) == 0 && libc::setgid(gid) == 0 && libc::setuid(uid) == 0 && libc::getuid() == uid }
}

fn clear_cache(args: &[String]) -> i32 {
    let mut root = PathBuf::from("/state");
    let mut dry = false;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--dry-run" => dry = true,
            "--root" => match it.next() {
                Some(r) => root = PathBuf::from(r),
                None => {
                    println!("heal: cache FAIL --root needs a value");
                    return 2;
                }
            },
            other => {
                println!("heal: cache FAIL unknown argument {other}");
                return 2;
            }
        }
    }
    let active = std::fs::read(root.join("models/registry.json")).ok().and_then(|b| heal::parse_registry(&b)).map(|v| v.active);
    let now = now_secs();
    let mut t = Tally::default();
    // Phase 1, as root: .part files of a non-active pack slot (a root-owned tree).
    for slot in ["models/a", "models/b"] {
        consider_dir(&root, slot, active.as_deref(), now, dry, &mut t);
    }
    // Phase 2, as the desktop uid: trees uid 903 can write are never deleted as root.
    // SAFETY: geteuid has no preconditions.
    if unsafe { libc::geteuid() } == 0 && !drop_to(control::DESKTOP_UID, control::DESKTOP_GID) {
        println!("heal: cache could not drop to uid {}: desktop and tmp caches skipped", control::DESKTOP_UID);
    } else {
        consider_dir(&root, "desktop/.cache", active.as_deref(), now, dry, &mut t);
        if real_dirs(&root, Path::new("desktop/.config")) {
            if let Ok(rd) = std::fs::read_dir(root.join("desktop/.config")) {
                for app in rd.flatten() {
                    let app_rel = Path::new("desktop/.config").join(app.file_name());
                    if !real_dirs(&root, &app_rel) {
                        continue;
                    }
                    for name in heal::DESKTOP_CACHE_DIRS {
                        consider(&root, &app_rel.join(name), active.as_deref(), now, dry, &mut t);
                    }
                }
            }
        }
        consider_dir(&root, "tmp", active.as_deref(), now, dry, &mut t);
    }
    println!(
        "heal: cache freed bytes={} files={} models={} desktop={} tmp={}{}",
        t.bytes,
        t.files,
        t.models,
        t.desktop,
        t.tmp,
        if dry { " (dry run)" } else { "" }
    );
    0
}
