//! `allternit-update --fetch <channel> [--base URL]` (plan step 148, decision D12).
//!
//! Reads `<base>/<channel>/latest.json`, refuses a version that is not newer than the running
//! one, downloads the signed manifest and the zstd image parts, hashes each part while it
//! streams, decompresses on the fly straight into the inactive slot, then goes through the same
//! manifest check, image check and boot-state code as the file form (main.rs).
//!
//! latest.json (the part of D12's static channel this reads):
//!
//! ```json
//! { "version": 7,
//!   "manifest_url": "manifest-b.json", "sig_url": "manifest-b.sig",
//!   "parts": [ { "url": "system-b.img.zst.000", "sha256": "<64 hex>", "size": 1234 } ],
//!   "slots": { "a": { "manifest_url": "..", "sig_url": "..", "parts": [..] } } }
//! ```
//!
//! `slots.<a|b>`, when present, overrides the top-level fields for that slot (each slot has
//! its own manifest). URLs may be relative to `<base>/<channel>/`. The parts, joined in order,
//! are one zstd stream of the raw slot image. Each part is at most 2 GiB.
//!
//! Version rule (D12): the version is a monotonic integer (`7` or `"v7"`). The update is
//! refused (`update: refused reason=rollback`) unless it is greater than the running version,
//! checked on latest.json before anything is downloaded and again on the signed manifest. The
//! running version is the integer in the active slot's installed manifest on the ESP. The TPM
//! NV counter of step 146 is not read yet: this is the ESP-stored fallback D12 names for
//! machines without a TPM.
//!
//! Transport: https only, except with `allternit.ci=1` on the kernel command line (CI serves
//! the channel at http://10.0.2.2 in step 149).

use crate::{admit, check_manifest, finish_install, write_stream, Args};
use allternit_init::slot::{self, BootState};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::io::{self, Read};
use std::path::Path;
use std::time::Duration;

pub const DEFAULT_BASE: &str = "https://github.com/Allternit/allternit-platform/releases/download";
/// With the default base the channel is a moving pointer release tagged `os-<channel>` (it holds
/// only latest.json, whose URLs point at the versioned release `os-<channel>-<version>`; step 150,
/// os-release.yml). An explicit `--base` keeps `<base>/<channel>/` as before (the CI channel).
const DEFAULT_CHANNEL_PREFIX: &str = "os-";
pub const MAX_PART_BYTES: u64 = 2 * 1024 * 1024 * 1024;
const MAX_PARTS: usize = 256;
const MAX_LATEST_BYTES: u64 = 1 << 20;
const MAX_MANIFEST_BYTES: u64 = 64 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Part {
    pub url: String,
    pub sha256: String,
    pub size: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Latest {
    pub version: u64,
    pub manifest_url: String,
    pub sig_url: String,
    pub parts: Vec<Part>,
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// `7`, `"7"` or `"v7"` -> 7.
pub fn parse_version(s: &str) -> Result<u64, String> {
    let t = s.strip_prefix('v').unwrap_or(s);
    if t.is_empty() || !t.bytes().all(|b| b.is_ascii_digit()) {
        return Err(format!("version \"{s}\" is not a monotonic integer"));
    }
    t.parse::<u64>().map_err(|_| format!("version \"{s}\" is out of range"))
}

/// New version must be strictly greater than the running one.
pub fn check_newer(new: u64, running: u64) -> Result<(), String> {
    if new <= running {
        return Err(format!("version {new} is not newer than the running version {running}"));
    }
    Ok(())
}

/// https always; http only in CI (`allternit.ci=1` on the kernel command line).
pub fn check_url(url: &str, cmdline: &str) -> Result<(), String> {
    if url.starts_with("https://") {
        return Ok(());
    }
    if url.starts_with("http://") {
        if cmdline.split_whitespace().any(|w| w == "allternit.ci=1") {
            return Ok(());
        }
        return Err(format!("refusing plain http outside CI (allternit.ci=1): {url}"));
    }
    Err(format!("unsupported URL (want https): {url}"))
}

fn join(dir: &str, url: &str) -> String {
    if url.contains("://") {
        url.to_string()
    } else {
        format!("{dir}{}", url.trim_start_matches('/'))
    }
}

fn str_field(v: &Value, key: &str) -> Result<String, String> {
    v[key].as_str().filter(|s| !s.is_empty()).map(str::to_string).ok_or_else(|| format!("latest.json has no \"{key}\""))
}

/// Parse latest.json for `slot`; `dir` is `<base>/<channel>/` (with trailing slash).
pub fn parse_latest(body: &[u8], slot: &str, dir: &str) -> Result<Latest, String> {
    let v: Value = serde_json::from_slice(body).map_err(|e| format!("latest.json: {e}"))?;
    let version = match &v["version"] {
        Value::Number(n) => n.as_u64().ok_or("latest.json \"version\" is not a non-negative integer")?,
        Value::String(s) => parse_version(s)?,
        _ => return Err("latest.json has no \"version\"".into()),
    };
    let src = if v["slots"][slot].is_object() { &v["slots"][slot] } else { &v };
    let pick = |key: &str| -> Result<String, String> {
        str_field(src, key).or_else(|e| str_field(&v, key).map_err(|_| e))
    };
    let manifest_url = join(dir, &pick("manifest_url")?);
    let sig_url = join(dir, &pick("sig_url")?);
    let list = if src["parts"].is_array() { &src["parts"] } else { &v["parts"] };
    let list = list.as_array().ok_or("latest.json has no \"parts\"")?;
    if list.is_empty() || list.len() > MAX_PARTS {
        return Err(format!("latest.json lists {} parts, want 1..={MAX_PARTS}", list.len()));
    }
    let mut parts = Vec::new();
    for (i, p) in list.iter().enumerate() {
        let sha256 = str_field(p, "sha256")?.to_ascii_lowercase();
        if sha256.len() != 64 || !sha256.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(format!("part {i}: sha256 is not 64 hex digits"));
        }
        let size = p["size"].as_u64().filter(|n| *n > 0).ok_or_else(|| format!("part {i}: size is not a positive number"))?;
        if size > MAX_PART_BYTES {
            return Err(format!("part {i}: {size} bytes is over the 2 GiB limit"));
        }
        parts.push(Part { url: join(dir, &str_field(p, "url")?), sha256, size });
    }
    Ok(Latest { version, manifest_url, sig_url, parts })
}

struct Current {
    body: Box<dyn Read>,
    hash: Sha256,
    got: u64,
}

/// The parts joined in order as one stream; each part's size and SHA-256 are checked as soon as
/// its last byte is read, and a mismatch is a read error (so nothing after it is accepted).
pub struct PartsReader<'a, F> {
    parts: &'a [Part],
    idx: usize,
    cur: Option<Current>,
    open: F,
}

impl<'a, F: FnMut(&Part) -> Result<Box<dyn Read>, String>> PartsReader<'a, F> {
    pub fn new(parts: &'a [Part], open: F) -> Self {
        PartsReader { parts, idx: 0, cur: None, open }
    }
}

fn refuse(msg: String) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, msg)
}

impl<F: FnMut(&Part) -> Result<Box<dyn Read>, String>> Read for PartsReader<'_, F> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        loop {
            if self.cur.is_none() {
                let Some(part) = self.parts.get(self.idx) else { return Ok(0) };
                let body = (self.open)(part).map_err(|e| io::Error::new(io::ErrorKind::Other, e))?;
                self.cur = Some(Current { body, hash: Sha256::new(), got: 0 });
            }
            let part = &self.parts[self.idx];
            let Some(cur) = self.cur.as_mut() else { continue };
            let n = cur.body.read(buf)?;
            if n > 0 {
                cur.got += n as u64;
                if cur.got > part.size {
                    return Err(refuse(format!("part {} is longer than the {} bytes in latest.json", self.idx, part.size)));
                }
                cur.hash.update(&buf[..n]);
                return Ok(n);
            }
            if cur.got != part.size {
                return Err(refuse(format!("part {} ended at {} of {} bytes", self.idx, cur.got, part.size)));
            }
            let sum = hex(&cur.hash.clone().finalize());
            if sum != part.sha256 {
                return Err(refuse(format!("part {} sha256 {sum} does not match latest.json ({}): refused", self.idx, part.sha256)));
            }
            self.cur = None;
            self.idx += 1;
        }
    }
}

/// Stream `parts` through zstd into the slot. Returns SHA-256 and length of the decompressed
/// image. Every part is read to its end, so every part hash is checked even if the zstd frame
/// ends early.
fn stream_into_slot<F: FnMut(&Part) -> Result<Box<dyn Read>, String>>(
    parts: &[Part],
    open: F,
    device: &str,
    offset: u64,
    room: Option<u64>,
    limit: u64,
) -> Result<(String, u64), String> {
    let mut joined = PartsReader::new(parts, open);
    let out = {
        let mut dec = zstd::stream::read::Decoder::new(&mut joined).map_err(|e| format!("zstd: {e}"))?;
        write_stream(&mut dec, "decompressed image", device, offset, room, limit)?
    };
    io::copy(&mut joined, &mut io::sink()).map_err(|e| format!("{e}"))?;
    Ok(out)
}

/// The running version: the integer in the active slot's installed manifest on the ESP.
fn running_version(state: &str, active: &str) -> Result<u64, String> {
    let dir = Path::new(state).parent().unwrap_or(Path::new("."));
    let path = dir.join(format!("manifest-{active}.json"));
    let json = std::fs::read(&path).map_err(|e| format!("read running manifest {}: {e}", path.display()))?;
    let m = allternit_init::manifest::parse(&json)?;
    parse_version(&m.version)
}

fn http_agent() -> ureq::Agent {
    ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(20))
        .timeout_read(Duration::from_secs(60))
        .user_agent("allternit-update")
        .build()
}

fn http_open(agent: &ureq::Agent, url: &str) -> Result<Box<dyn Read>, String> {
    let r = agent.get(url).call().map_err(|e| format!("GET {url}: {e}"))?;
    Ok(Box::new(r.into_reader()))
}

fn http_bytes(agent: &ureq::Agent, url: &str, max: u64) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    http_open(agent, url)?.take(max + 1).read_to_end(&mut out).map_err(|e| format!("GET {url}: {e}"))?;
    if out.len() as u64 > max {
        return Err(format!("GET {url}: more than {max} bytes"));
    }
    Ok(out)
}

fn rollback(e: String) -> String {
    println!("update: refused reason=rollback");
    format!("refusing the update: {e}")
}

pub fn run_fetch(a: &Args, channel: &str) -> Result<(), String> {
    if channel.is_empty() || !channel.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-' || b == b'_') {
        return Err(format!("channel \"{channel}\" must be letters, digits, '.', '-' or '_'"));
    }
    let cmdline = std::fs::read_to_string("/proc/cmdline").unwrap_or_default();
    let base = a.base.as_deref().unwrap_or(DEFAULT_BASE).trim_end_matches('/');
    let prefix = if a.base.is_some() { "" } else { DEFAULT_CHANNEL_PREFIX };
    let dir = format!("{base}/{prefix}{channel}/");
    let latest_url = format!("{dir}latest.json");
    check_url(&latest_url, &cmdline)?;

    let text = std::fs::read_to_string(&a.state).map_err(|e| format!("read boot state {}: {e}", a.state))?;
    let st = BootState::parse(&text).map_err(|e| format!("{}: {e}", a.state))?;
    let target = slot::update_target(st, a.slot)?;
    let running = running_version(&a.state, st.active.name())?;

    let agent = http_agent();
    let latest = parse_latest(&http_bytes(&agent, &latest_url, MAX_LATEST_BYTES)?, target.name(), &dir)?;
    println!("update: latest version={} running={running}", latest.version);
    check_newer(latest.version, running).map_err(rollback)?;
    for url in std::iter::once(&latest.manifest_url).chain(std::iter::once(&latest.sig_url)).chain(latest.parts.iter().map(|p| &p.url)) {
        check_url(url, &cmdline)?;
    }

    let man_json = http_bytes(&agent, &latest.manifest_url, MAX_MANIFEST_BYTES)?;
    let man_sig = http_bytes(&agent, &latest.sig_url, 4096)?;
    let man = check_manifest(&a.pubkey, &man_json, &man_sig, target)?;
    if let Some(v) = &a.expect_version {
        if !admit::version_matches(&man.version, v) {
            return Err(format!("refusing the update: the release is version {} but the person approved version {v}", man.version));
        }
    }
    let signed = parse_version(&man.version).map_err(|e| format!("refusing the update: manifest {e}"))?;
    if signed != latest.version {
        return Err(format!("refusing the update: latest.json says version {} but the signed manifest says {signed}", latest.version));
    }
    check_newer(signed, running).map_err(rollback)?;
    println!("update: manifest ok slot={} version={}", man.slot, man.version);

    let device = a.device.clone().unwrap_or_else(|| target.device().to_string());
    let mut open = |p: &Part| http_open(&agent, &p.url);
    let (sum, bytes) = stream_into_slot(&latest.parts, &mut open, &device, a.offset, a.slot_bytes, man.image_bytes)?;
    man.check_image(&sum, bytes).map_err(|e| format!("refusing the update: {e}"))?;
    println!("update: wrote slot={} bytes={bytes} to {device}", target.name());
    finish_install(a, st, target, &man, &man_json, &man_sig)?;
    println!("update: fetched version={}", latest.version);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hash(b: &[u8]) -> String {
        hex(&Sha256::digest(b))
    }

    fn part(data: &[u8]) -> Part {
        Part { url: "mem".into(), sha256: hash(data), size: data.len() as u64 }
    }

    #[test]
    fn rollback_refused() {
        assert!(check_newer(8, 7).is_ok());
        assert!(check_newer(7, 7).unwrap_err().contains("not newer"));
        assert!(check_newer(6, 7).is_err());
        assert_eq!(parse_version("v12"), Ok(12));
        assert_eq!(parse_version("3"), Ok(3));
        assert!(parse_version("1.2.3").is_err());
        assert!(parse_version("v").is_err());
    }

    #[test]
    fn http_refused_outside_ci() {
        assert!(check_url("https://example.com/x", "quiet").is_ok());
        assert!(check_url("http://10.0.2.2/stable/latest.json", "quiet").unwrap_err().contains("plain http"));
        assert!(check_url("http://10.0.2.2/stable/latest.json", "quiet allternit.ci=1 ro").is_ok());
        assert!(check_url("http://10.0.2.2/x", "allternit.ci=10").is_err());
        assert!(check_url("ftp://host/x", "allternit.ci=1").is_err());
    }

    #[test]
    fn latest_json_parses() {
        let h = "ab".repeat(32);
        let body = format!(
            r#"{{"version":7,"manifest_url":"manifest-b.json","sig_url":"https://h/manifest-b.sig",
               "parts":[{{"url":"p0","sha256":"{h}","size":10}},{{"url":"p1","sha256":"{h}","size":20}}]}}"#
        );
        let l = parse_latest(body.as_bytes(), "b", "https://h/stable/").unwrap();
        assert_eq!(l.version, 7);
        assert_eq!(l.manifest_url, "https://h/stable/manifest-b.json");
        assert_eq!(l.sig_url, "https://h/manifest-b.sig");
        assert_eq!(l.parts.len(), 2);
        assert_eq!(l.parts[1], Part { url: "https://h/stable/p1".into(), sha256: h.clone(), size: 20 });
        // string version, per-slot override
        let body = format!(
            r#"{{"version":"v8","slots":{{"a":{{"manifest_url":"ma","sig_url":"sa","parts":[{{"url":"pa","sha256":"{h}","size":1}}]}}}}}}"#
        );
        let l = parse_latest(body.as_bytes(), "a", "https://h/c/").unwrap();
        assert_eq!((l.version, l.manifest_url.as_str()), (8, "https://h/c/ma"));
        assert!(parse_latest(body.as_bytes(), "b", "https://h/c/").is_err());
        // bad input
        assert!(parse_latest(b"{}", "a", "https://h/c/").is_err());
        let big = format!(
            r#"{{"version":1,"manifest_url":"m","sig_url":"s","parts":[{{"url":"p","sha256":"{h}","size":{}}}]}}"#,
            MAX_PART_BYTES + 1
        );
        assert!(parse_latest(big.as_bytes(), "a", "https://h/c/").unwrap_err().contains("2 GiB"));
        let short = r#"{"version":1,"manifest_url":"m","sig_url":"s","parts":[{"url":"p","sha256":"zz","size":1}]}"#;
        assert!(parse_latest(short.as_bytes(), "a", "https://h/c/").is_err());
    }

    fn read_all(parts: &[Part], bodies: Vec<Vec<u8>>) -> io::Result<Vec<u8>> {
        let mut it = bodies.into_iter();
        let mut open = move |_: &Part| -> Result<Box<dyn Read>, String> {
            Ok(Box::new(io::Cursor::new(it.next().expect("body"))))
        };
        let mut r = PartsReader::new(parts, &mut open);
        let mut out = Vec::new();
        r.read_to_end(&mut out).map(|_| out)
    }

    #[test]
    fn parts_join_when_hashes_match() {
        let (a, b) = (b"hello ".to_vec(), b"world".to_vec());
        let parts = [part(&a), part(&b)];
        assert_eq!(read_all(&parts, vec![a, b]).unwrap(), b"hello world");
    }

    #[test]
    fn part_hash_mismatch_refused() {
        let good = b"hello ".to_vec();
        let parts = [part(&good), part(b"world")];
        let err = read_all(&parts, vec![good, b"w0rld".to_vec()]).unwrap_err();
        assert!(err.to_string().contains("does not match latest.json"), "{err}");
    }

    #[test]
    fn part_length_mismatch_refused() {
        let parts = [part(b"hello")];
        assert!(read_all(&parts, vec![b"hell".to_vec()]).unwrap_err().to_string().contains("ended at 4 of 5"));
        assert!(read_all(&parts, vec![b"hello!".to_vec()]).unwrap_err().to_string().contains("longer than"));
    }

    #[test]
    fn stream_decompresses_into_the_slot_and_refuses_a_bad_part() {
        let image: Vec<u8> = (0..200_000u32).map(|i| (i % 251) as u8).collect();
        let z = zstd::stream::encode_all(&image[..], 3).unwrap();
        let cut = z.len() / 2;
        let (p0, p1) = (z[..cut].to_vec(), z[cut..].to_vec());
        let parts = [part(&p0), part(&p1)];
        let dev = std::env::temp_dir().join(format!("allternit-update-fetch-test-{}", std::process::id()));
        std::fs::write(&dev, vec![0u8; 300_000]).unwrap();
        let dev_s = dev.to_string_lossy().to_string();

        let mut bodies = vec![p0.clone(), p1.clone()].into_iter();
        let mut open = |_: &Part| -> Result<Box<dyn Read>, String> { Ok(Box::new(io::Cursor::new(bodies.next().unwrap()))) };
        let (sum, n) = stream_into_slot(&parts, &mut open, &dev_s, 0, None, image.len() as u64).unwrap();
        assert_eq!((sum, n), (hash(&image), image.len() as u64));
        assert_eq!(&std::fs::read(&dev).unwrap()[..image.len()], &image[..]);

        let mut bad = p1.clone();
        let last = bad.len() - 1;
        bad[last] ^= 1;
        let mut bodies = vec![p0, bad].into_iter();
        let mut open = |_: &Part| -> Result<Box<dyn Read>, String> { Ok(Box::new(io::Cursor::new(bodies.next().unwrap()))) };
        let err = stream_into_slot(&parts, &mut open, &dev_s, 0, None, image.len() as u64).unwrap_err();
        // A damaged frame may be rejected by zstd before it asks for the part EOF.
        // The separate part_hash_mismatch_refused test checks the digest error.
        assert!(
            err.contains("sha256")
                || err.contains("refused")
                || err.starts_with("read decompressed image: Data corruption detected"),
            "{err}"
        );
        let _ = std::fs::remove_file(&dev);
    }
}
