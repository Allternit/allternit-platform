//! allternit-pack (plan step 154, decision D13): the signed model pack manager.
//!
//!   allternit-pack verify  [--manifest F] [--sig F] [--pubkey F] [--json]
//!   allternit-pack plan    [common] [--only ROLE,..] [--optional]
//!   allternit-pack fetch   [common] [--only ROLE,..] [--optional] [--accept-gated] [--slot a|b]
//!                          (--expect-digest D --person-proof-fd N | --no-admit)
//!   allternit-pack install (same flags as fetch)        = fetch, then switch
//!   allternit-pack switch  [--root DIR] [--pubkey F] [--slot a|b]
//!   allternit-pack status  [--root DIR]
//!
//! common: --manifest F (default /etc/allternit/pack/base.toml), --sig F (default <manifest>.sig),
//! --pubkey F (default /etc/allternit/update-pub.key, the system update key), --root DIR
//! (default /state/models), --fallback F (default /state/model/model.gguf).
//!
//! On-disk layout (root = /state/models, on the LUKS state partition):
//!
//! ```text
//! /state/models/registry.json      the active slot's role -> file map (manifest.rs `registry`),
//!                                  replaced atomically; read by the model service (step 155)
//! /state/models/a/                 slot a
//!     pack.toml, pack.toml.sig     the signed manifest this slot was installed from
//!     <file>.gguf                  finished, hash-checked model files
//!     <file>.gguf.part             a download in progress (resumed with an HTTP Range request)
//!     fetching.json                {"digest"}: the manifest the .part files belong to
//!     complete.json                {"digest","name","version","models","completed_at"},
//!                                  written last; a slot without it is never switched to
//! /state/models/b/                 slot b, same layout
//! ```
//!
//! `fetch` writes only into the INACTIVE slot (the one registry.json does not name; slot a when
//! there is no registry), so the running models are never touched. `switch` points the registry
//! at a complete slot; the previous slot stays on disk as the rollback (`switch` again).
//!
//! Admission (D10): `fetch`/`install` ask os/authority to `admit` `os.pack.install:<digest>`
//! with the person proof on `--person-proof-fd` before anything is downloaded, and refuse a
//! manifest whose digest is not `--expect-digest`. PID 1 always passes both. `--no-admit` is for
//! CI and image builds only and prints `pack: no authority admission`; with neither, the command
//! is refused. See os/README.md "Model pack (step 154)" for why a person proof is required.

mod manifest;

use manifest::{Model, Pack};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::fs::{File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

pub const DEFAULT_MANIFEST: &str = "/etc/allternit/pack/base.toml";
pub const DEFAULT_ROOT: &str = "/state/models";
pub const DEFAULT_FALLBACK: &str = "/state/model/model.gguf";
const REGISTRY: &str = "registry.json";
const COMPLETE: &str = "complete.json";
const FETCHING: &str = "fetching.json";

#[derive(Debug, Clone)]
pub struct Args {
    pub cmd: String,
    pub manifest: String,
    pub sig: Option<String>,
    pub pubkey: String,
    pub root: String,
    pub fallback: String,
    pub only: Vec<String>,
    pub optional: bool,
    pub accept_gated: bool,
    pub slot: Option<String>,
    pub expect_digest: Option<String>,
    pub person_proof_fd: Option<i32>,
    pub no_admit: bool,
    pub json: bool,
}

impl Args {
    fn new(cmd: &str) -> Self {
        Args {
            cmd: cmd.to_string(),
            manifest: DEFAULT_MANIFEST.to_string(),
            sig: None,
            pubkey: allternit_init::manifest::PUBKEY_PATH.to_string(),
            root: DEFAULT_ROOT.to_string(),
            fallback: DEFAULT_FALLBACK.to_string(),
            only: Vec::new(),
            optional: false,
            accept_gated: false,
            slot: None,
            expect_digest: None,
            person_proof_fd: None,
            no_admit: false,
            json: false,
        }
    }

    fn sig_path(&self) -> String {
        self.sig.clone().unwrap_or_else(|| format!("{}.sig", self.manifest))
    }
}

fn usage() -> ! {
    eprintln!(
        "usage: allternit-pack verify|plan|fetch|install|switch|status [--manifest F] [--sig F] [--pubkey F]\n\
         \x20      [--root DIR] [--fallback F] [--only ROLE,..] [--optional] [--accept-gated] [--slot a|b]\n\
         \x20      [--expect-digest D --person-proof-fd N | --no-admit] [--json]"
    );
    std::process::exit(2)
}

fn parse_args(argv: &[String]) -> Result<Args, String> {
    let cmd = argv.first().map(String::as_str).unwrap_or("");
    if !matches!(cmd, "verify" | "plan" | "fetch" | "install" | "switch" | "status") {
        usage();
    }
    let mut a = Args::new(cmd);
    let mut it = argv[1..].iter();
    while let Some(flag) = it.next() {
        match flag.as_str() {
            "-h" | "--help" => usage(),
            "--optional" => a.optional = true,
            "--accept-gated" => a.accept_gated = true,
            "--no-admit" => a.no_admit = true,
            "--json" => a.json = true,
            _ => {
                let val = it.next().ok_or_else(|| format!("{flag} needs a value"))?.clone();
                match flag.as_str() {
                    "--manifest" => a.manifest = val,
                    "--sig" => a.sig = Some(val),
                    "--pubkey" => a.pubkey = val,
                    "--root" => a.root = val,
                    "--fallback" => a.fallback = val,
                    "--only" => {
                        a.only = val.split(',').filter(|s| !s.is_empty()).map(str::to_string).collect();
                        if a.only.iter().any(|r| !manifest::ident(r, 32)) {
                            return Err("--only takes role names [a-z0-9._-] separated by commas".into());
                        }
                    }
                    "--slot" => {
                        if !manifest::valid_slot(&val) {
                            return Err("--slot takes a or b".into());
                        }
                        a.slot = Some(val);
                    }
                    "--expect-digest" => {
                        if !manifest::valid_digest(&val) {
                            return Err("--expect-digest takes the manifest's sha256 (64 lowercase hex)".into());
                        }
                        a.expect_digest = Some(val);
                    }
                    "--person-proof-fd" => {
                        a.person_proof_fd = Some(val.parse::<i32>().map_err(|_| format!("{flag}: not a number: {val}"))?)
                    }
                    _ => return Err(format!("unknown flag {flag}")),
                }
            }
        }
    }
    if a.expect_digest.is_some() != a.person_proof_fd.is_some() {
        return Err("--expect-digest and --person-proof-fd go together: os/authority admits a pack only for a person's proof of that manifest".into());
    }
    if matches!(cmd, "fetch" | "install") && a.person_proof_fd.is_none() && !a.no_admit {
        return Err("refusing: a pack install needs os/authority admission (--expect-digest + --person-proof-fd, as PID 1 passes them)".into());
    }
    if a.no_admit && a.person_proof_fd.is_some() {
        return Err("--no-admit and --person-proof-fd exclude each other".into());
    }
    Ok(a)
}

// ---------------------------------------------------------------------------------------------
// Files

/// Replace `path` with `data`: temp file, fsync, rename, fsync the directory.
fn replace_file(path: &Path, data: &[u8]) -> Result<(), String> {
    let tmp = path.with_extension("new");
    let mut f = File::create(&tmp).map_err(|e| format!("create {}: {e}", tmp.display()))?;
    f.write_all(data).and_then(|_| f.sync_all()).map_err(|e| format!("write {}: {e}", tmp.display()))?;
    drop(f);
    std::fs::rename(&tmp, path).map_err(|e| format!("rename {} -> {}: {e}", tmp.display(), path.display()))?;
    sync_dir(path);
    Ok(())
}

fn sync_dir(path: &Path) {
    if let Some(d) = path.parent().and_then(|d| File::open(d).ok()) {
        let _ = d.sync_all();
    }
}

fn read_opt(path: &Path) -> Result<Option<Vec<u8>>, String> {
    match std::fs::read(path) {
        Ok(b) => Ok(Some(b)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("read {}: {e}", path.display())),
    }
}

/// SHA-256 and length of the first `limit` bytes of a file.
fn hash_prefix(path: &Path, limit: u64) -> Result<(Sha256, u64), String> {
    let f = File::open(path).map_err(|e| format!("open {}: {e}", path.display()))?;
    let mut h = Sha256::new();
    let mut r = f.take(limit);
    let mut buf = vec![0u8; 1 << 20];
    let mut n_total = 0u64;
    loop {
        let n = r.read(&mut buf).map_err(|e| format!("read {}: {e}", path.display()))?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
        n_total += n as u64;
    }
    Ok((h, n_total))
}

fn file_len(path: &Path) -> u64 {
    std::fs::metadata(path).map(|m| m.len()).unwrap_or(0)
}

/// Free bytes for an unprivileged writer on the filesystem holding `path` (or its nearest
/// existing parent).
pub fn free_bytes(path: &Path) -> Result<u64, String> {
    let mut p = path.to_path_buf();
    while !p.exists() {
        if !p.pop() {
            return Err(format!("no existing parent of {}", path.display()));
        }
    }
    let c = std::ffi::CString::new(p.as_os_str().to_string_lossy().as_bytes()).map_err(|_| "path has a NUL".to_string())?;
    // SAFETY: statvfs writes into the zeroed struct we own; the path is NUL-terminated.
    let mut st: libc::statvfs = unsafe { std::mem::zeroed() };
    if unsafe { libc::statvfs(c.as_ptr(), &mut st) } != 0 {
        return Err(format!("statvfs {}: {}", p.display(), std::io::Error::last_os_error()));
    }
    Ok((st.f_bavail as u64).saturating_mul(st.f_frsize as u64))
}

fn now_secs() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

// ---------------------------------------------------------------------------------------------
// Download

/// Where model bytes come from. `open(url, offset)` returns the body and the offset it really
/// starts at: `offset` when the server honoured the Range request, 0 when it sent the whole file.
pub trait Source {
    fn open(&self, url: &str, offset: u64) -> Result<(Box<dyn Read>, u64), String>;
}

/// https always; http only with `allternit.ci=1` on the kernel command line (os/update's rule).
pub fn check_url(url: &str, cmdline: &str) -> Result<(), String> {
    if url.starts_with("https://") {
        return Ok(());
    }
    if url.starts_with("http://") && cmdline.split_whitespace().any(|w| w == "allternit.ci=1") {
        return Ok(());
    }
    Err(format!("refusing {url}: https only (plain http only in CI, allternit.ci=1)"))
}

pub struct Http {
    agent: ureq::Agent,
    cmdline: String,
}

impl Http {
    fn new() -> Self {
        Http {
            agent: ureq::AgentBuilder::new()
                .timeout_connect(Duration::from_secs(20))
                .timeout_read(Duration::from_secs(60))
                .user_agent("allternit-pack")
                .build(),
            cmdline: std::fs::read_to_string("/proc/cmdline").unwrap_or_default(),
        }
    }
}

/// `Content-Range: bytes <start>-<end>/<total>` -> start.
pub fn content_range_start(h: &str) -> Option<u64> {
    h.trim().strip_prefix("bytes ")?.split('-').next()?.trim().parse().ok()
}

impl Source for Http {
    fn open(&self, url: &str, offset: u64) -> Result<(Box<dyn Read>, u64), String> {
        check_url(url, &self.cmdline)?;
        let mut req = self.agent.get(url);
        if offset > 0 {
            req = req.set("Range", &format!("bytes={offset}-"));
        }
        let r = req.call().map_err(|e| format!("GET {url}: {e}"))?;
        let start = match r.status() {
            206 => {
                let s = r.header("Content-Range").and_then(content_range_start);
                if s != Some(offset) {
                    return Err(format!("GET {url}: 206 for the wrong range ({s:?}, asked {offset})"));
                }
                offset
            }
            200 => 0,
            s => return Err(format!("GET {url}: status {s}")),
        };
        Ok((Box::new(r.into_reader()), start))
    }
}

/// Download one model into `dir/<file>`, resuming `dir/<file>.part`. The bytes are hashed as
/// they stream (an existing partial is hashed from disk first); the file is renamed into place
/// only when size and SHA-256 match the signed manifest. A wrong hash deletes the partial.
/// Returns the bytes downloaded by this call.
pub fn fetch_file(src: &dyn Source, m: &Model, dir: &Path) -> Result<u64, String> {
    let fin = dir.join(&m.file);
    let part = dir.join(format!("{}.part", m.file));
    if fin.exists() {
        if file_len(&fin) == m.size && manifest::hex(&hash_prefix(&fin, m.size)?.0.finalize()) == m.sha256 {
            println!("pack: have {} ({} bytes, sha256 ok)", m.name, m.size);
            return Ok(0);
        }
        std::fs::remove_file(&fin).map_err(|e| format!("remove {}: {e}", fin.display()))?;
    }
    let mut have = file_len(&part);
    if have > m.size {
        let _ = std::fs::remove_file(&part);
        have = 0;
    }
    let (mut hash, hashed) = if have > 0 { hash_prefix(&part, have)? } else { (Sha256::new(), 0) };
    if hashed != have {
        return Err(format!("{} changed while it was read", part.display()));
    }
    let mut got = 0u64;
    if have < m.size {
        let (mut body, start) = src.open(&m.source, have)?;
        if start != have {
            // The server sent the whole file: start over.
            println!("pack: {} server ignored the range, restarting from 0", m.name);
            have = 0;
            hash = Sha256::new();
        } else if have > 0 {
            println!("pack: resume {} at {have} of {} bytes", m.name, m.size);
        }
        let mut out = OpenOptions::new()
            .create(true)
            .write(true)
            .append(have > 0)
            .truncate(have == 0)
            .open(&part)
            .map_err(|e| format!("open {}: {e}", part.display()))?;
        let mut buf = vec![0u8; 1 << 20];
        loop {
            let n = body.read(&mut buf).map_err(|e| format!("download {}: {e} (run again to resume at {have})", m.name))?;
            if n == 0 {
                break;
            }
            if have + n as u64 > m.size {
                drop(out);
                let _ = std::fs::remove_file(&part);
                return Err(format!("{} is longer than the {} bytes in the signed manifest: refused", m.name, m.size));
            }
            out.write_all(&buf[..n]).map_err(|e| format!("write {}: {e}", part.display()))?;
            hash.update(&buf[..n]);
            have += n as u64;
            got += n as u64;
        }
        out.sync_all().map_err(|e| format!("sync {}: {e}", part.display()))?;
    }
    if have != m.size {
        return Err(format!("{} stopped at {have} of {} bytes (run again to resume)", m.name, m.size));
    }
    let sum = manifest::hex(&hash.finalize());
    if sum != m.sha256 {
        let _ = std::fs::remove_file(&part);
        return Err(format!("{} sha256 {sum} does not match the signed manifest ({}): refused, partial deleted", m.name, m.sha256));
    }
    std::fs::rename(&part, &fin).map_err(|e| format!("rename {} -> {}: {e}", part.display(), fin.display()))?;
    sync_dir(&fin);
    println!("pack: ok {} sha256={sum} bytes={}", m.name, m.size);
    Ok(got)
}

// ---------------------------------------------------------------------------------------------
// Admission (D10): the same os/authority `admit` call allternit-update makes (os/update/admit.rs).

pub fn admit_request(id: &str, digest: &str, person_proof: &str) -> Value {
    json!({
        "v": 1, "id": id, "call": "admit",
        "caller": {"kind": "service", "principal": "allternit-pack"},
        "body": {"action": manifest::action(digest), "person_proof": person_proof}
    })
}

/// One `osp1.` line, at most 512 bytes, `[a-z0-9_.]` only.
pub fn parse_person_proof(buf: &[u8]) -> Result<String, String> {
    let p = buf.strip_suffix(b"\n").unwrap_or(buf);
    let p = p.strip_suffix(b"\r").unwrap_or(p);
    let ok = p.starts_with(b"osp1.")
        && p.len() <= 512
        && p.iter().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'_' || *b == b'.');
    if !ok {
        return Err("the person proof on --person-proof-fd is not an osp1 proof".into());
    }
    Ok(String::from_utf8_lossy(p).into_owned())
}

/// Only an `ok` reply for this request with decision exactly ALLOW admits.
pub fn admits(resp: &Value, id: &str) -> Result<(), String> {
    if resp["ok"] != json!(true) || resp["id"] != json!(id) {
        let msg = resp.pointer("/error/message").and_then(Value::as_str).unwrap_or("error reply");
        return Err(format!("authority refused the pack install: {msg}"));
    }
    match resp.pointer("/body/decision").and_then(Value::as_str) {
        Some("ALLOW") => Ok(()),
        Some(d) => {
            let why = resp.pointer("/body/reason").and_then(Value::as_str).unwrap_or("");
            Err(format!("authority decision {d} for os.pack.install ({why}); a pack install needs a fresh device passcode proof for this manifest"))
        }
        None => Err("authority reply has no decision".into()),
    }
}

#[cfg(unix)]
fn ask_authority(digest: &str, fd: i32) -> Result<(), String> {
    use std::os::fd::FromRawFd;
    use std::os::unix::net::UnixStream;
    if fd < 0 {
        return Err(format!("bad --person-proof-fd {fd}"));
    }
    // SAFETY: PID 1 handed us this descriptor for the proof; we own it from here.
    let f = unsafe { File::from_raw_fd(fd) };
    let mut buf = Vec::new();
    f.take(1024).read_to_end(&mut buf).map_err(|e| format!("read person proof fd {fd}: {e}"))?;
    let proof = parse_person_proof(&buf)?;
    let sock = std::env::var("ALLTERNIT_AUTHORITY_SOCK").unwrap_or_else(|_| "/run/allternit/authority.sock".into());
    let id = format!("pack-{}", std::process::id());
    let req = admit_request(&id, digest, &proof).to_string().into_bytes();
    let mut s = UnixStream::connect(&sock).map_err(|e| format!("authority {sock}: {e}; refusing"))?;
    s.set_read_timeout(Some(Duration::from_secs(30))).ok();
    s.write_all(&(req.len() as u32).to_be_bytes()).and_then(|_| s.write_all(&req)).map_err(|e| format!("authority write: {e}; refusing"))?;
    let mut len = [0u8; 4];
    s.read_exact(&mut len).map_err(|e| format!("authority read: {e}; refusing"))?;
    let n = u32::from_be_bytes(len) as usize;
    if n > 1 << 20 {
        return Err("authority frame too large; refusing".into());
    }
    let mut body = vec![0u8; n];
    s.read_exact(&mut body).map_err(|e| format!("authority read: {e}; refusing"))?;
    let resp: Value = serde_json::from_slice(&body).map_err(|e| format!("authority reply: {e}; refusing"))?;
    admits(&resp, &id)?;
    println!("pack: authority ALLOW action={}", manifest::action(digest));
    Ok(())
}

#[cfg(not(unix))]
fn ask_authority(_digest: &str, _fd: i32) -> Result<(), String> {
    Err("admitting a pack needs os/authority (Linux only)".into())
}

// ---------------------------------------------------------------------------------------------
// Commands

fn load_pack(a: &Args) -> Result<(Pack, Vec<u8>, Vec<u8>), String> {
    let bytes = std::fs::read(&a.manifest).map_err(|e| format!("read pack manifest {}: {e}", a.manifest))?;
    let pubkey = std::fs::read(&a.pubkey).map_err(|e| format!("read public key {}: {e}", a.pubkey))?;
    let sig = read_opt(Path::new(&a.sig_path()))?;
    let pack = manifest::verified(&bytes, sig.as_deref(), &pubkey)?;
    Ok((pack, bytes, sig.unwrap_or_default()))
}

/// Active slot and pack version from `<root>/registry.json`, if any.
fn active(root: &Path) -> Result<Option<(String, u64)>, String> {
    match read_opt(&root.join(REGISTRY))? {
        None => Ok(None),
        Some(b) => manifest::registry_active(&b).map(Some).ok_or_else(|| format!("{} is malformed", root.join(REGISTRY).display())),
    }
}

/// The slot `fetch` writes: `--slot`, else the one the registry does not name, never the active.
fn target_slot(a: &Args, act: &Option<(String, u64)>) -> Result<String, String> {
    let t = match (&a.slot, act) {
        (Some(s), _) => s.clone(),
        (None, Some((s, _))) => manifest::other_slot(s).to_string(),
        (None, None) => "a".to_string(),
    };
    if act.as_ref().is_some_and(|(s, _)| *s == t) {
        return Err(format!("refusing to write slot {t}: it is the active slot"));
    }
    Ok(t)
}

/// Bytes of the selected models already in `dir` (finished files at their size, partials).
fn present_bytes(dir: &Path, sel: &[&Model]) -> u64 {
    sel.iter()
        .map(|m| {
            let f = file_len(&dir.join(&m.file));
            if f == m.size {
                f
            } else {
                file_len(&dir.join(format!("{}.part", m.file))).min(m.size)
            }
        })
        .sum()
}

/// Entries of `dir` no selected model or slot file owns (an older pack's weights).
fn stale_entries(dir: &Path, sel: &[&Model]) -> Vec<(PathBuf, u64)> {
    let Ok(rd) = std::fs::read_dir(dir) else { return Vec::new() };
    rd.filter_map(Result::ok)
        .filter(|e| {
            let n = e.file_name().to_string_lossy().into_owned();
            !manifest::RESERVED.contains(&n.as_str())
                && !sel.iter().any(|m| n == m.file || n == format!("{}.part", m.file))
        })
        .map(|e| {
            let len = e.metadata().map(|m| m.len()).unwrap_or(0);
            (e.path(), len)
        })
        .collect()
}

fn cmd_verify(a: &Args) -> Result<(), String> {
    let (pack, _, _) = load_pack(a)?;
    if a.json {
        println!("{}", manifest::describe(&pack));
        return Ok(());
    }
    for m in &pack.models {
        println!(
            "pack: model {} roles={} licence={} gated={} size={} sha256={} source={} resident={} optional={} verified={}",
            m.name, m.roles.join(","), m.licence, m.gated, m.size, m.sha256, m.source, m.resident, m.optional, m.verified
        );
    }
    let unverified = pack.models.iter().filter(|m| !m.verified).count();
    println!("pack: verify ok name={} version={} digest={} models={} unverified={unverified}", pack.name, pack.version, pack.digest, pack.models.len());
    Ok(())
}

fn cmd_plan(a: &Args, free_fn: &dyn Fn(&Path) -> Result<u64, String>) -> Result<(), String> {
    let (pack, _, _) = load_pack(a)?;
    let sel = pack.select(&a.only, a.optional)?;
    manifest::check_installable(&sel, a.accept_gated)?;
    let root = Path::new(&a.root);
    let act = active(root)?;
    let slot = target_slot(a, &act)?;
    let dir = root.join(&slot);
    let stale: u64 = stale_entries(&dir, &sel).iter().map(|e| e.1).sum();
    let p = manifest::plan_disk(manifest::total_bytes(&sel), present_bytes(&dir, &sel), free_fn(root)?.saturating_add(stale))?;
    println!(
        "pack: plan ok slot={slot} models={} total={} present={} needed={} free={} margin={}",
        sel.len(),
        p.total,
        p.present,
        p.needed,
        p.free,
        p.margin
    );
    Ok(())
}

/// `fetch`: admission, signed manifest, disk rule, then every selected model into the inactive
/// slot, then `complete.json`. Returns the slot written.
pub fn stage(a: &Args, src: &dyn Source, free_fn: &dyn Fn(&Path) -> Result<u64, String>) -> Result<String, String> {
    // Nothing is read from the network before os/authority admits this exact manifest.
    let (pack, bytes, sig) = load_pack(a)?;
    match (&a.expect_digest, a.person_proof_fd) {
        (Some(d), Some(fd)) => {
            if *d != pack.digest {
                return Err(format!("refusing: the manifest digest is {} but the person approved {d}", pack.digest));
            }
            ask_authority(d, fd)?;
        }
        _ if a.no_admit => println!("pack: no authority admission (--no-admit: CI or image build only)"),
        _ => return Err("refusing: a pack install needs os/authority admission".into()),
    }
    let sel = pack.select(&a.only, a.optional)?;
    manifest::check_installable(&sel, a.accept_gated)?;
    let root = PathBuf::from(&a.root);
    let act = active(&root)?;
    if let Some((s, v)) = &act {
        if pack.version < *v {
            return Err(format!("refusing pack version {} below the active slot {s}'s version {v} (switch back to the old slot instead)", pack.version));
        }
    }
    let slot = target_slot(a, &act)?;
    let dir = root.join(&slot);
    std::fs::create_dir_all(&dir).map_err(|e| format!("create {}: {e}", dir.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        // The model service (uid 901) reads the weights; they are not secret (LUKS protects /state).
        for d in [&root, &dir] {
            let _ = std::fs::set_permissions(d, std::fs::Permissions::from_mode(0o755));
        }
    }
    // From here the slot is incomplete: it can never be switched to until complete.json is back.
    match std::fs::remove_file(dir.join(COMPLETE)) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(format!("remove {}: {e}", dir.join(COMPLETE).display())),
        _ => {}
    }
    // Partials of another manifest cannot be resumed against this one.
    let prev = read_opt(&dir.join(FETCHING))?.and_then(|b| serde_json::from_slice::<Value>(&b).ok());
    if prev.as_ref().and_then(|v| v["digest"].as_str()) != Some(pack.digest.as_str()) {
        for m in &pack.models {
            let _ = std::fs::remove_file(dir.join(format!("{}.part", m.file)));
        }
    }
    replace_file(&dir.join(FETCHING), json!({"digest": pack.digest}).to_string().as_bytes())?;
    let stale = stale_entries(&dir, &sel);
    let stale_bytes: u64 = stale.iter().map(|e| e.1).sum();
    let p = manifest::plan_disk(manifest::total_bytes(&sel), present_bytes(&dir, &sel), free_fn(&root)?.saturating_add(stale_bytes))?;
    println!("pack: plan ok slot={slot} total={} present={} needed={} free={} margin={}", p.total, p.present, p.needed, p.free, p.margin);
    for (path, _) in &stale {
        let r = if path.is_dir() { std::fs::remove_dir_all(path) } else { std::fs::remove_file(path) };
        r.map_err(|e| format!("remove stale {}: {e}", path.display()))?;
    }
    replace_file(&dir.join("pack.toml"), &bytes)?;
    replace_file(&dir.join("pack.toml.sig"), &sig)?;
    for m in &sel {
        println!("pack: fetch {} licence={} size={} sha256={} source={}", m.name, m.licence, m.size, m.sha256, m.source);
        fetch_file(src, m, &dir)?;
    }
    let names: Vec<&str> = sel.iter().map(|m| m.name.as_str()).collect();
    let done = json!({"digest": pack.digest, "name": pack.name, "version": pack.version, "models": names, "completed_at": now_secs()});
    replace_file(&dir.join(COMPLETE), done.to_string().as_bytes())?;
    let _ = std::fs::remove_file(dir.join(FETCHING));
    println!("pack: slot {slot} complete name={} version={} digest={}", pack.name, pack.version, pack.digest);
    Ok(slot)
}

/// A slot is switchable when its manifest verifies, `complete.json` names that manifest, and
/// every model it lists is on disk at its signed size. Returns the pack and installed models.
fn complete_slot(root: &Path, slot: &str, pubkey: &[u8]) -> Result<(Pack, Vec<String>), String> {
    let dir = root.join(slot);
    let bytes = std::fs::read(dir.join("pack.toml")).map_err(|e| format!("slot {slot} has no pack.toml ({e}): not installed"))?;
    let sig = read_opt(&dir.join("pack.toml.sig"))?;
    let pack = manifest::verified(&bytes, sig.as_deref(), pubkey).map_err(|e| format!("slot {slot}: {e}"))?;
    let done = read_opt(&dir.join(COMPLETE))?.ok_or_else(|| format!("refusing slot {slot}: its download is not complete"))?;
    let done: Value = serde_json::from_slice(&done).map_err(|e| format!("slot {slot} complete.json: {e}"))?;
    if done["digest"].as_str() != Some(pack.digest.as_str()) {
        return Err(format!("refusing slot {slot}: complete.json is for another manifest"));
    }
    let names: Vec<String> = done["models"].as_array().map(|l| l.iter().filter_map(|v| v.as_str().map(str::to_string)).collect()).unwrap_or_default();
    if names.is_empty() {
        return Err(format!("refusing slot {slot}: complete.json lists no models"));
    }
    for n in &names {
        let m = pack.by_name(n).ok_or_else(|| format!("refusing slot {slot}: model {n} is not in its manifest"))?;
        if file_len(&dir.join(&m.file)) != m.size {
            return Err(format!("refusing slot {slot}: {} is missing or not {} bytes", m.file, m.size));
        }
    }
    Ok((pack, names))
}

/// Point the registry at `--slot` (default: the other slot). Atomic: the model service sees the
/// old registry or the new one, never a mix.
pub fn switch(a: &Args, now: u64) -> Result<String, String> {
    let root = PathBuf::from(&a.root);
    let pubkey = std::fs::read(&a.pubkey).map_err(|e| format!("read public key {}: {e}", a.pubkey))?;
    let act = active(&root)?;
    let slot = match (&a.slot, &act) {
        (Some(s), _) => s.clone(),
        (None, Some((s, _))) => manifest::other_slot(s).to_string(),
        (None, None) => "a".to_string(),
    };
    let (pack, names) = complete_slot(&root, &slot, &pubkey)?;
    let installed: Vec<&Model> = names.iter().filter_map(|n| pack.by_name(n)).collect();
    let previous = act.as_ref().map(|(s, _)| s.as_str()).filter(|s| *s != slot);
    let reg = manifest::registry(&a.root, &slot, previous, &pack, &installed, &a.fallback, now);
    replace_file(&root.join(REGISTRY), serde_json::to_string_pretty(&reg).unwrap_or_default().as_bytes())?;
    println!("pack: active={slot} name={} version={} digest={} roles={}", pack.name, pack.version, pack.digest, reg["roles"].as_object().map_or(0, |r| r.len()));
    Ok(slot)
}

fn cmd_status(a: &Args) -> Result<(), String> {
    let root = Path::new(&a.root);
    let reg = read_opt(&root.join(REGISTRY))?.and_then(|b| serde_json::from_slice::<Value>(&b).ok());
    let slot = |s: &str| -> Value {
        let dir = root.join(s);
        let complete = read_opt(&dir.join(COMPLETE)).ok().flatten().and_then(|b| serde_json::from_slice::<Value>(&b).ok());
        let fetching = read_opt(&dir.join(FETCHING)).ok().flatten().and_then(|b| serde_json::from_slice::<Value>(&b).ok());
        json!({"complete": complete, "fetching": fetching})
    };
    println!("{}", json!({"root": a.root, "registry": reg, "slots": {"a": slot("a"), "b": slot("b")}}));
    Ok(())
}

fn run(argv: &[String]) -> Result<(), String> {
    let a = parse_args(argv)?;
    match a.cmd.as_str() {
        "verify" => cmd_verify(&a),
        "plan" => cmd_plan(&a, &free_bytes),
        "fetch" => stage(&a, &Http::new(), &free_bytes).map(|_| ()),
        "install" => {
            let slot = stage(&a, &Http::new(), &free_bytes)?;
            let mut s = a.clone();
            s.slot = Some(slot);
            switch(&s, now_secs()).map(|_| ())
        }
        "switch" => switch(&a, now_secs()).map(|_| ()),
        "status" => cmd_status(&a),
        _ => usage(),
    }
}

fn main() {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    if let Err(e) = run(&argv) {
        // stdout too: PID 1 streams stdout back to allternit-api as `log` lines (as allternit-update).
        println!("pack: FAIL {e}");
        eprintln!("allternit-pack: {e}");
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use manifest::tests::{keypair, model_toml, pack_toml, sign};
    use std::cell::RefCell;
    use std::collections::HashMap;

    /// In-memory source; records every (url, offset) asked. `ranges` false = a server that
    /// ignores Range and always sends the whole file.
    struct Mem {
        files: HashMap<String, Vec<u8>>,
        ranges: bool,
        asked: RefCell<Vec<(String, u64)>>,
    }

    impl Source for Mem {
        fn open(&self, url: &str, offset: u64) -> Result<(Box<dyn Read>, u64), String> {
            self.asked.borrow_mut().push((url.to_string(), offset));
            let body = self.files.get(url).ok_or_else(|| format!("404 {url}"))?.clone();
            let start = if self.ranges { offset.min(body.len() as u64) } else { 0 };
            Ok((Box::new(std::io::Cursor::new(body[start as usize..].to_vec())), start))
        }
    }

    fn mem(files: &[(&str, &[u8])]) -> Mem {
        Mem {
            files: files.iter().map(|(u, b)| (format!("https://example.invalid/{u}"), b.to_vec())).collect(),
            ranges: true,
            asked: RefCell::new(Vec::new()),
        }
    }

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("allternit-pack-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn sha(b: &[u8]) -> String {
        manifest::hex(&Sha256::digest(b))
    }

    fn model(file: &str, body: &[u8]) -> Model {
        Model {
            name: file.into(),
            roles: vec!["router".into()],
            file: file.into(),
            licence: "Apache-2.0".into(),
            gated: false,
            source: format!("https://example.invalid/{file}"),
            sha256: sha(body),
            size: body.len() as u64,
            resident: true,
            optional: false,
            verified: true,
        }
    }

    fn plenty(_: &Path) -> Result<u64, String> {
        Ok(1 << 50)
    }

    fn small(_: &Path) -> Result<u64, String> {
        Ok(1 << 20)
    }

    /// A signed two-model pack in `dir`; returns Args for it rooted at `dir/models`.
    fn signed_pack(dir: &Path, version: u64, r: &[u8], e: &[u8]) -> Args {
        let body = pack_toml(
            version,
            &(model_toml("router", "\"router\", \"judge\"", "router.gguf", &sha(r), r.len() as u64, true)
                + &model_toml("emb", "\"embedder\"", "emb.gguf", &sha(e), e.len() as u64, true)),
        );
        let man = dir.join(format!("base-{version}.toml"));
        std::fs::write(&man, &body).unwrap();
        std::fs::write(dir.join(format!("base-{version}.toml.sig")), sign(body.as_bytes())).unwrap();
        std::fs::write(dir.join("pub.key"), &keypair().pk[..]).unwrap();
        let mut a = Args::new("fetch");
        a.manifest = man.to_string_lossy().into_owned();
        a.pubkey = dir.join("pub.key").to_string_lossy().into_owned();
        a.root = dir.join("models").to_string_lossy().into_owned();
        a.no_admit = true;
        a
    }

    #[test]
    fn a_bad_hash_is_refused_and_the_partial_deleted() {
        let d = tmp("badhash");
        let m = model("router.gguf", b"the real weights");
        let src = mem(&[("router.gguf", b"evil weights 123")]); // same length, other bytes
        let err = fetch_file(&src, &m, &d).unwrap_err();
        assert!(err.contains("does not match the signed manifest"), "{err}");
        assert!(!d.join("router.gguf").exists() && !d.join("router.gguf.part").exists());
        // Longer than signed: refused while streaming.
        let src = mem(&[("router.gguf", b"the real weights plus more")]);
        assert!(fetch_file(&src, &m, &d).unwrap_err().contains("longer than"));
        assert!(!d.join("router.gguf.part").exists());
    }

    #[test]
    fn a_download_resumes_from_the_partial_file() {
        let d = tmp("resume");
        let body = b"0123456789abcdefghij".to_vec();
        let m = model("router.gguf", &body);
        std::fs::write(d.join("router.gguf.part"), &body[..8]).unwrap();
        let src = mem(&[("router.gguf", &body)]);
        assert_eq!(fetch_file(&src, &m, &d).unwrap(), 12, "only the missing bytes");
        assert_eq!(src.asked.borrow()[0].1, 8, "Range from the partial's length");
        assert_eq!(std::fs::read(d.join("router.gguf")).unwrap(), body);
        assert!(!d.join("router.gguf.part").exists());
        // A finished file is not fetched again.
        assert_eq!(fetch_file(&src, &m, &d).unwrap(), 0);
        assert_eq!(src.asked.borrow().len(), 1);
        // A server that ignores Range: start over, still the right file.
        let d2 = tmp("resume-norange");
        std::fs::write(d2.join("router.gguf.part"), &body[..8]).unwrap();
        let mut src2 = mem(&[("router.gguf", &body)]);
        src2.ranges = false;
        assert_eq!(fetch_file(&src2, &m, &d2).unwrap(), 20);
        assert_eq!(std::fs::read(d2.join("router.gguf")).unwrap(), body);
        // A corrupted partial fails the final hash and is deleted, so the next run starts clean.
        let d3 = tmp("resume-corrupt");
        std::fs::write(d3.join("router.gguf.part"), b"XXXXXXXX").unwrap();
        assert!(fetch_file(&src, &m, &d3).is_err());
        assert!(!d3.join("router.gguf.part").exists());
    }

    #[test]
    fn unsigned_or_tampered_manifests_never_download() {
        let d = tmp("unsigned");
        let a = signed_pack(&d, 1, b"rrrr", b"eeee");
        let src = mem(&[("router.gguf", b"rrrr"), ("emb.gguf", b"eeee")]);
        std::fs::remove_file(a.sig_path()).unwrap();
        assert!(stage(&a, &src, &plenty).unwrap_err().contains("unsigned"));
        let a = signed_pack(&d, 1, b"rrrr", b"eeee");
        let text = std::fs::read_to_string(&a.manifest).unwrap().replace("size = 4", "size = 5");
        std::fs::write(&a.manifest, text).unwrap();
        assert!(stage(&a, &src, &plenty).unwrap_err().contains("signature does not match"));
        assert!(src.asked.borrow().is_empty(), "nothing fetched");
        assert!(!Path::new(&a.root).exists(), "nothing written");
    }

    #[test]
    fn insufficient_disk_is_refused_before_download() {
        let d = tmp("disk");
        let a = signed_pack(&d, 1, b"rrrr", b"eeee");
        let src = mem(&[("router.gguf", b"rrrr"), ("emb.gguf", b"eeee")]);
        assert!(stage(&a, &src, &small).unwrap_err().contains("not enough disk"));
        assert!(src.asked.borrow().is_empty());
    }

    #[test]
    fn a_wrong_digest_or_missing_admission_is_refused() {
        let d = tmp("admit");
        let a = signed_pack(&d, 1, b"rrrr", b"eeee");
        let argv = |extra: &[&str]| -> Vec<String> {
            ["fetch", "--manifest", a.manifest.as_str(), "--pubkey", a.pubkey.as_str()].iter().chain(extra.iter()).map(|s| s.to_string()).collect()
        };
        assert!(parse_args(&argv(&[])).unwrap_err().contains("needs os/authority admission"));
        assert!(parse_args(&argv(&["--person-proof-fd", "5"])).is_err(), "fd without digest");
        let ok = parse_args(&argv(&["--expect-digest", &"0".repeat(64), "--person-proof-fd", "5"])).unwrap();
        // The digest check comes before the authority is asked, so this never reads fd 5.
        let src = mem(&[]);
        assert!(stage(&ok, &src, &plenty).unwrap_err().contains("the person approved"));
        let r = admit_request("pack-1", &"ab".repeat(32), "osp1.x");
        assert_eq!(r["body"]["action"], format!("os.pack.install:{}", "ab".repeat(32)));
        assert_eq!(r["caller"]["principal"], "allternit-pack");
        let allow = json!({"ok": true, "id": "p", "body": {"decision": "ALLOW"}});
        assert!(admits(&allow, "p").is_ok() && admits(&allow, "q").is_err());
        assert!(admits(&json!({"ok": true, "id": "p", "body": {"decision": "DENY", "reason": "person_proof_used"}}), "p").is_err());
    }

    #[test]
    fn ab_install_and_switch() {
        let d = tmp("ab");
        let a1 = signed_pack(&d, 1, b"router-v1", b"emb-v1");
        let src1 = mem(&[("router.gguf", b"router-v1"), ("emb.gguf", b"emb-v1")]);
        assert_eq!(stage(&a1, &src1, &plenty).unwrap(), "a", "first install goes to slot a");
        assert_eq!(switch(&a1, 10).unwrap(), "a");
        let root = PathBuf::from(&a1.root);
        let reg: Value = serde_json::from_slice(&std::fs::read(root.join("registry.json")).unwrap()).unwrap();
        assert_eq!(reg["active"], "a");
        assert_eq!(reg["roles"]["judge"]["path"], format!("{}/a/router.gguf", a1.root));
        assert_eq!(reg["fallback"], DEFAULT_FALLBACK);

        // Version 2 goes into slot b while a keeps serving.
        let a2 = signed_pack(&d, 2, b"router-v2!", b"emb-v2!");
        let src2 = mem(&[("router.gguf", b"router-v2!"), ("emb.gguf", b"emb-v2!")]);
        assert_eq!(stage(&a2, &src2, &plenty).unwrap(), "b");
        assert_eq!(std::fs::read(root.join("a/router.gguf")).unwrap(), b"router-v1", "active slot untouched");
        assert_eq!(switch(&a2, 20).unwrap(), "b");
        let reg: Value = serde_json::from_slice(&std::fs::read(root.join("registry.json")).unwrap()).unwrap();
        assert_eq!((reg["active"].as_str(), reg["previous"].as_str(), reg["pack"]["version"].as_u64()), (Some("b"), Some("a"), Some(2)));

        // Rollback: switch with no slot goes back to a.
        assert_eq!(switch(&a2, 30).unwrap(), "a");
        // The active slot is never a fetch target, and an older version is refused.
        let mut onto_active = a2.clone();
        onto_active.slot = Some("a".into());
        assert!(stage(&onto_active, &src2, &plenty).unwrap_err().contains("active slot"));
        assert_eq!(switch(&a2, 40).unwrap(), "b");
        assert!(stage(&a1, &src1, &plenty).unwrap_err().contains("below the active"));

        // An incomplete slot is never switched to.
        std::fs::remove_file(root.join("a/complete.json")).unwrap();
        assert!(switch(&a2, 50).unwrap_err().contains("not complete"));
        let reg: Value = serde_json::from_slice(&std::fs::read(root.join("registry.json")).unwrap()).unwrap();
        assert_eq!(reg["active"], "b", "registry unchanged after a refused switch");
    }

    #[test]
    fn urls_and_ranges() {
        assert!(check_url("https://huggingface.co/x", "").is_ok());
        assert!(check_url("http://10.0.2.2/x", "quiet").is_err());
        assert!(check_url("http://10.0.2.2/x", "quiet allternit.ci=1").is_ok());
        assert!(check_url("file:///etc/passwd", "allternit.ci=1").is_err());
        assert_eq!(content_range_start("bytes 100-199/200"), Some(100));
        assert_eq!(content_range_start("items 1-2/3"), None);
        assert!(parse_person_proof(b"osp1.acct_01.1.2.ab.cd\n").is_ok());
        assert!(parse_person_proof(b"osp1.UPPER").is_err());
    }
}
