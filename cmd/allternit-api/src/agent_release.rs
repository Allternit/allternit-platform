//! The Allternit agent's own version and the newest one published (Control
//! plan D13: "Update available", and the `agent.update` host action).
//!
//! The agent on a computer is this runtime package (allternit-api, Gizzi and
//! the screens), which Allternit Desktop installs from the signed runtime
//! feed (`surfaces/allternit-desktop/src/main/runtime-package.ts`):
//!
//! - `https://runtime.allternit.com/stable/<platform>/latest.json` and
//!   `latest.json.sig` (Ed25519 over the exact bytes, base64), written by
//!   `surfaces/allternit-desktop/scripts/runtime-package.cjs pack`. The entry
//!   carries `version` and `build`; a higher `build` is newer ("higher wins"),
//!   the same rule Desktop applies before it stages a package.
//! - The running package: `versions/<version>/manifest.json` beside this
//!   binary's `bin/` (an updated package), else the app's bundled
//!   `resources/runtime.json` (the runtime the app shipped with). Both carry
//!   `version` and `build`.
//!
//! `ALLTERNIT_RUNTIME_FEED` overrides the feed (`off` turns it off), the same
//! variable Desktop reads. Nothing here installs anything: the update itself
//! is Desktop's own path, reached through the `agent.update` host action
//! (`host_probe::agent_update`).

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

/// Desktop's `DEFAULT_RUNTIME_FEED`.
pub const DEFAULT_RUNTIME_FEED: &str = "https://runtime.allternit.com";
/// Desktop's `RUNTIME_PUBLIC_KEY` (SPKI DER of the Ed25519 key, base64).
const RUNTIME_PUBLIC_KEY_SPKI_B64: &str = "MCowBQYDK2VwAyEAfFzE4gMEyDUK/Tb40TsLV5hXAYcD0Lro6gqWijht7ZU=";
/// How long one read of the feed is reused.
const LATEST_TTL: Duration = Duration::from_secs(30 * 60);
/// After a failed read, try again sooner.
const LATEST_RETRY: Duration = Duration::from_secs(5 * 60);

/// One runtime package version: the name people see and the build number
/// that orders them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentBuild {
    pub version: String,
    pub build: Option<u64>,
}

impl AgentBuild {
    fn from_json(v: &Value) -> Option<Self> {
        let version = v.get("version")?.as_str()?.trim().to_string();
        if version.is_empty() || version.len() > 128 {
            return None;
        }
        let build = v.get("build").and_then(|b| b.as_u64().or_else(|| b.as_str().and_then(|s| s.trim().parse().ok())));
        Some(AgentBuild { version, build })
    }
}

/// The feed's platform directory for this binary, as Desktop names it
/// (`${process.platform}-${process.arch}`).
pub fn platform() -> Option<String> {
    let os = match std::env::consts::OS {
        "macos" => "darwin",
        "windows" => "win32",
        "linux" => "linux",
        _ => return None,
    };
    let arch = match std::env::consts::ARCH {
        "aarch64" => "arm64",
        "x86_64" => "x64",
        _ => return None,
    };
    Some(format!("{os}-{arch}"))
}

/// The feed root, or `None` when updates are off (`ALLTERNIT_RUNTIME_FEED=off`).
pub fn feed_root() -> Option<String> {
    let raw = std::env::var("ALLTERNIT_RUNTIME_FEED").ok().map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
    match raw.as_deref() {
        Some("off") => None,
        Some(feed) => Some(feed.trim_end_matches('/').to_string()),
        None => Some(DEFAULT_RUNTIME_FEED.to_string()),
    }
}

/// The package a binary at `exe` belongs to: `<pkg>/bin/<exe>` with
/// `<pkg>/manifest.json` (an installed update) or `<pkg>/runtime.json` (the
/// app's bundled runtime).
pub fn package_of(exe: &Path) -> Option<AgentBuild> {
    let pkg = exe.parent()?.parent()?;
    for name in ["manifest.json", "runtime.json"] {
        if let Ok(raw) = std::fs::read(pkg.join(name)) {
            if let Some(found) = serde_json::from_slice::<Value>(&raw).ok().as_ref().and_then(AgentBuild::from_json) {
                return Some(found);
            }
        }
    }
    None
}

/// This runtime's own package, read once. `None` for a binary that is not
/// inside a runtime package (a dev build, a server install).
pub fn current() -> Option<AgentBuild> {
    static CURRENT: once_cell::sync::OnceCell<Option<AgentBuild>> = once_cell::sync::OnceCell::new();
    CURRENT
        .get_or_init(|| {
            let exe: PathBuf = std::env::current_exe().ok()?;
            let exe = std::fs::canonicalize(&exe).unwrap_or(exe);
            package_of(&exe)
        })
        .clone()
}

/// What `agent_version` shows: the package version, else the crate version.
pub fn current_version() -> String {
    current().map(|c| c.version).unwrap_or_else(|| env!("CARGO_PKG_VERSION").to_string())
}

/// Whether `agent.update` can run on this computer: Desktop launched this
/// runtime and gave it its local bridge (`host_probe::agent_update`).
pub fn updatable() -> bool {
    host_probe::agent_update::available()
}

/// This computer's agent facts for its heartbeat sample (`hostSample.agent`),
/// so other runtimes can show its version (`GET /api/v1/computers/paired`).
pub fn heartbeat_json() -> Value {
    let c = current();
    json!({
        "version": c.as_ref().map(|c| c.version.clone()).unwrap_or_else(|| env!("CARGO_PKG_VERSION").to_string()),
        "build": c.and_then(|c| c.build),
        "updatable": updatable(),
    })
}

/// Whether `latest` is newer than `current`. Builds decide ("higher wins",
/// as Desktop stages packages); with a build missing on either side, the
/// same version string means no, a different one can't be ordered (`None`).
/// `None` too when either side is unknown.
pub fn update_available(current: Option<&AgentBuild>, latest: Option<&AgentBuild>) -> Option<bool> {
    let (current, latest) = (current?, latest?);
    match (current.build, latest.build) {
        (Some(c), Some(l)) => Some(l > c),
        _ if current.version == latest.version => Some(false),
        _ => None,
    }
}

fn runtime_key() -> Option<ed25519_dalek::VerifyingKey> {
    use base64::Engine;
    let der = base64::engine::general_purpose::STANDARD.decode(RUNTIME_PUBLIC_KEY_SPKI_B64).ok()?;
    // SPKI for Ed25519 is a 12-byte header followed by the 32-byte key.
    let raw: [u8; 32] = der.get(der.len().checked_sub(32)?..)?.try_into().ok()?;
    ed25519_dalek::VerifyingKey::from_bytes(&raw).ok()
}

/// A feed `latest.json` whose signature checks against the runtime key.
pub fn verified_entry(body: &[u8], signature_b64: &str, key: &ed25519_dalek::VerifyingKey) -> Option<AgentBuild> {
    use base64::Engine;
    use ed25519_dalek::Verifier;
    let sig = base64::engine::general_purpose::STANDARD.decode(signature_b64.trim()).ok()?;
    let sig = ed25519_dalek::Signature::from_slice(&sig).ok()?;
    key.verify(body, &sig).ok()?;
    AgentBuild::from_json(&serde_json::from_slice(body).ok()?)
}

static LATEST: Mutex<Option<(Instant, Option<AgentBuild>)>> = Mutex::new(None);

async fn fetch_latest() -> Option<AgentBuild> {
    let base = format!("{}/stable/{}", feed_root()?, platform()?);
    let get = |url: String| async move {
        let res = crate::net_client::client().get(url).timeout(Duration::from_secs(6)).send().await.ok()?;
        if !res.status().is_success() {
            return None;
        }
        res.bytes().await.ok()
    };
    let key = runtime_key()?;
    // latest.json and its .sig are uploaded one after the other: a read that
    // lands between them sees a mismatched pair, so read the pair twice.
    for attempt in 0..2 {
        if attempt > 0 {
            tokio::time::sleep(Duration::from_secs(3)).await;
        }
        let body = get(format!("{base}/latest.json")).await?;
        let sig = get(format!("{base}/latest.json.sig")).await?;
        if let Some(entry) = verified_entry(&body, &String::from_utf8_lossy(&sig), &key) {
            return Some(entry);
        }
    }
    tracing::warn!("runtime feed: latest.json signature did not check");
    None
}

/// The newest published package for this platform, cached for 30 minutes
/// (5 after a failed read). `None` when updates are off, the platform has no
/// feed, or the feed can't be read and verified.
pub async fn latest() -> Option<AgentBuild> {
    {
        let cached = LATEST.lock().unwrap_or_else(|p| p.into_inner());
        if let Some((at, value)) = cached.as_ref() {
            let ttl = if value.is_some() { LATEST_TTL } else { LATEST_RETRY };
            if at.elapsed() < ttl {
                return value.clone();
            }
        }
    }
    let value = fetch_latest().await;
    *LATEST.lock().unwrap_or_else(|p| p.into_inner()) = Some((Instant::now(), value.clone()));
    value
}

#[cfg(test)]
mod tests {
    use super::*;

    fn b(version: &str, build: Option<u64>) -> AgentBuild {
        AgentBuild { version: version.into(), build }
    }

    #[test]
    fn update_available_orders_by_build_and_never_guesses() {
        let old = b("r20261201.0900-aaaaaaa-1", Some(1_764_579_600_001));
        let new = b("r20261216.1430-bbbbbbb-2", Some(1_765_895_400_002));
        assert_eq!(update_available(Some(&old), Some(&new)), Some(true));
        assert_eq!(update_available(Some(&new), Some(&old)), Some(false), "an older feed is never an update");
        assert_eq!(update_available(Some(&new), Some(&new)), Some(false));
        // No build on one side: the same name is up to date, a different one can't be ordered.
        assert_eq!(update_available(Some(&b("0.1.0", None)), Some(&b("0.1.0", Some(5)))), Some(false));
        assert_eq!(update_available(Some(&b("0.1.0", None)), Some(&new)), None);
        assert_eq!(update_available(None, Some(&new)), None);
        assert_eq!(update_available(Some(&old), None), None);
    }

    #[test]
    fn the_feed_entry_needs_the_runtime_signature() {
        use base64::Engine;
        use ed25519_dalek::{Signer, SigningKey};
        let signer = SigningKey::from_bytes(&[7u8; 32]);
        let body = br#"{"format":2,"version":"r20261216.1430-bbbbbbb-2","build":1765895400002,"shellApi":1}"#;
        let sig = base64::engine::general_purpose::STANDARD.encode(signer.sign(body).to_bytes());
        let key = signer.verifying_key();
        assert_eq!(verified_entry(body, &sig, &key), Some(b("r20261216.1430-bbbbbbb-2", Some(1_765_895_400_002))));
        let mut tampered = body.to_vec();
        tampered[30] ^= 1;
        assert_eq!(verified_entry(&tampered, &sig, &key), None);
        // The real runtime key parses (the SPKI header is stripped).
        assert!(runtime_key().is_some());
    }

    #[test]
    fn the_running_package_is_read_from_beside_bin() {
        let dir = std::env::temp_dir().join(format!("agent-release-{}", uuid::Uuid::new_v4().simple()));
        let updated = dir.join("versions/r2/bin");
        std::fs::create_dir_all(&updated).unwrap();
        std::fs::write(dir.join("versions/r2/manifest.json"), r#"{"version":"r2","build":20,"platform":"darwin-arm64"}"#).unwrap();
        assert_eq!(package_of(&updated.join("allternit-api")), Some(b("r2", Some(20))));
        let bundled = dir.join("Resources/bin");
        std::fs::create_dir_all(&bundled).unwrap();
        std::fs::write(dir.join("Resources/runtime.json"), r#"{"version":"r1","build":10}"#).unwrap();
        assert_eq!(package_of(&bundled.join("allternit-api")), Some(b("r1", Some(10))));
        assert_eq!(package_of(&dir.join("elsewhere/allternit-api")), None);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
