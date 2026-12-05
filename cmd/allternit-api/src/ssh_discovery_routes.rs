//! Finding SSH hosts from the user's own machine (Shell IA B2, 2026-12-04).
//!
//! - `GET /ssh-connections/config-hosts`: the hosts in the runtime user's
//!   `~/.ssh/config` (alias, HostName, User, Port and the IdentityFile *path*).
//!   Key files are never opened. Wildcard and negated `Host` patterns are not
//!   hosts and are skipped; their options still apply to the hosts they match,
//!   the way `ssh` reads them (first value wins). `Include` lines are followed
//!   (relative paths from `~/.ssh/`, `*` / `?` in the file name only, 4 levels
//!   deep); an Include that cannot be followed is listed in `skipped_includes`.
//! - `GET /computers/discover`: an mDNS browse for `_ssh._tcp` and
//!   `_sftp-ssh._tcp`, capped at [`DISCOVER_WINDOW`].
//!
//! Both answer only on a local Desktop runtime ([`local_runtime_allowed`]):
//! never on an Allternit cloud computer, and only for a request from this
//! machine or a runtime Desktop launched. Anywhere else they answer
//! `404 local_runtime_only`, so a cloud host's home directory is never read.

use axum::{
    extract::{ConnectInfo, Extension},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::get,
    Json, Router,
};
use serde::Serialize;
use serde_json::json;
use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use tracing::warn;

use crate::auth::AuthUser;

/// How long `/computers/discover` listens for answers.
const DISCOVER_WINDOW: Duration = Duration::from_secs(2);
/// mDNS service types browsed by `/computers/discover`. Allternit itself
/// advertises no service type of its own.
const DISCOVER_SERVICE_TYPES: [&str; 2] = ["_ssh._tcp.local.", "_sftp-ssh._tcp.local."];
/// How deep `Include` lines are followed.
const MAX_INCLUDE_DEPTH: usize = 4;
/// Default SSH port when the config names none.
const DEFAULT_PORT: u16 = 22;

pub fn ssh_discovery_router<S>() -> Router<S>
where
    S: Clone + Send + Sync + 'static,
{
    Router::new()
        .route("/ssh-connections/config-hosts", get(config_hosts))
        .route("/computers/discover", get(discover))
}

// ─── Local runtime gate ──────────────────────────────────────────────────────

/// Whether these routes may answer: never on an Allternit cloud computer; on
/// any other machine only for a request from this machine (loopback peer, no
/// forwarding, loopback Host/Origin) or when Desktop launched this runtime.
pub fn local_runtime_allowed(
    on_cloud_computer: bool,
    local_request: bool,
    desktop_handoff: bool,
) -> bool {
    !on_cloud_computer && (local_request || desktop_handoff)
}

fn gate(headers: &HeaderMap, peer: Option<SocketAddr>) -> Result<(), Response> {
    let allowed = local_runtime_allowed(
        crate::cloud_computer_peer::running_on_cloud_computer(),
        crate::auth::is_local_request(headers, peer),
        crate::authority::keystore::desktop_handoff(),
    );
    if allowed {
        Ok(())
    } else {
        Err((
            StatusCode::NOT_FOUND,
            Json(json!({
                "error": "local_runtime_only",
                "code": "local_runtime_only",
                "message": "Only the Allternit runtime on your own computer can read its SSH config or scan its network.",
            })),
        )
            .into_response())
    }
}

// ─── GET /ssh-connections/config-hosts ───────────────────────────────────────

/// One concrete host from the SSH config. Never carries key contents.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ConfigHost {
    /// The `Host` alias, e.g. `prod`.
    pub alias: String,
    /// `HostName`, or the alias when none is set.
    pub hostname: String,
    /// `User`, or `null` (the client's own user name).
    pub user: Option<String>,
    /// `Port`, or 22.
    pub port: u16,
    /// The first `IdentityFile` path as written (e.g. `~/.ssh/id_ed25519`).
    pub identity_file: Option<String>,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct ParsedConfig {
    pub hosts: Vec<ConfigHost>,
    /// `Include` targets that were not followed, with the reason.
    pub skipped_includes: Vec<String>,
}

/// One `Host` (or `Match`) block: its patterns and the options under it.
#[derive(Debug, Default)]
struct Block {
    /// `None` for a `Match` block, which this parser never applies.
    patterns: Option<Vec<String>>,
    hostname: Option<String>,
    user: Option<String>,
    port: Option<String>,
    identity_file: Option<String>,
}

/// Reads include files for the parser; a trait so tests run without a disk.
pub trait IncludeSource {
    /// Expand an `Include` argument into file contents, or the reason it was skipped.
    fn read_include(&self, arg: &str) -> Result<Vec<(String, String)>, String>;
}

/// No includes (tests and configs read from a string).
pub struct NoIncludes;

impl IncludeSource for NoIncludes {
    fn read_include(&self, arg: &str) -> Result<Vec<(String, String)>, String> {
        Err(format!("{arg}: includes not read here"))
    }
}

/// Includes from disk, relative to the user's `~/.ssh/`.
pub struct DiskIncludes {
    pub home: PathBuf,
}

impl IncludeSource for DiskIncludes {
    fn read_include(&self, arg: &str) -> Result<Vec<(String, String)>, String> {
        let path = expand_include_path(arg, &self.home);
        let (dir, name) = match (path.parent(), path.file_name().and_then(|n| n.to_str())) {
            (Some(dir), Some(name)) => (dir.to_path_buf(), name.to_string()),
            _ => return Err(format!("{arg}: not a file path")),
        };
        if has_glob(&dir.to_string_lossy()) {
            return Err(format!("{arg}: wildcards in folder names are not followed"));
        }
        let mut files: Vec<PathBuf> = if has_glob(&name) {
            let entries =
                std::fs::read_dir(&dir).map_err(|_| format!("{arg}: folder not found"))?;
            let mut matched: Vec<PathBuf> = entries
                .filter_map(|e| e.ok())
                .filter(|e| e.file_type().map(|t| t.is_file()).unwrap_or(false))
                .filter(|e| {
                    e.file_name()
                        .to_str()
                        .is_some_and(|n| wildcard_match(&name, n))
                })
                .map(|e| e.path())
                .collect();
            matched.sort();
            matched
        } else {
            vec![path.clone()]
        };
        files.retain(|p| p.is_file());
        if files.is_empty() {
            return Err(format!("{arg}: no file found"));
        }
        Ok(files
            .into_iter()
            .filter_map(|p| {
                std::fs::read_to_string(&p)
                    .ok()
                    .map(|text| (p.to_string_lossy().into_owned(), text))
            })
            .collect())
    }
}

/// `~/x` → home/x; relative → home/.ssh/x (ssh_config(5) for the user config).
fn expand_include_path(arg: &str, home: &Path) -> PathBuf {
    if let Some(rest) = arg.strip_prefix("~/").or_else(|| arg.strip_prefix("~\\")) {
        return home.join(rest);
    }
    let p = Path::new(arg);
    if p.is_absolute() {
        p.to_path_buf()
    } else {
        home.join(".ssh").join(p)
    }
}

fn has_glob(s: &str) -> bool {
    s.contains('*') || s.contains('?')
}

/// `*` and `?` matching, as ssh uses for Host patterns (case-insensitive).
fn wildcard_match(pattern: &str, text: &str) -> bool {
    let p: Vec<char> = pattern.to_lowercase().chars().collect();
    let t: Vec<char> = text.to_lowercase().chars().collect();
    let (mut pi, mut ti, mut star, mut mark) = (0usize, 0usize, None::<usize>, 0usize);
    while ti < t.len() {
        if pi < p.len() && p[pi] == '*' {
            star = Some(pi);
            mark = ti;
            pi += 1;
        } else if pi < p.len() && (p[pi] == '?' || p[pi] == t[ti]) {
            pi += 1;
            ti += 1;
        } else if let Some(s) = star {
            pi = s + 1;
            mark += 1;
            ti = mark;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}

/// Whether a `Host` pattern list applies to `alias` (negations win).
fn block_matches(patterns: &[String], alias: &str) -> bool {
    let mut matched = false;
    for pat in patterns {
        if let Some(neg) = pat.strip_prefix('!') {
            if wildcard_match(neg, alias) {
                return false;
            }
        } else if wildcard_match(pat, alias) {
            matched = true;
        }
    }
    matched
}

fn is_concrete(pattern: &str) -> bool {
    !pattern.is_empty() && !pattern.starts_with('!') && !has_glob(pattern)
}

/// Split one config line into `(keyword, args)`: `Key value`, `Key=value`,
/// `Key = value`; double quotes group words. Comments and blanks give `None`.
fn split_line(line: &str) -> Option<(String, Vec<String>)> {
    let line = line.trim();
    if line.is_empty() || line.starts_with('#') {
        return None;
    }
    let key_end = line
        .find(|c: char| c.is_whitespace() || c == '=')
        .unwrap_or(line.len());
    let key = line[..key_end].to_ascii_lowercase();
    let mut rest = line[key_end..].trim_start();
    if let Some(r) = rest.strip_prefix('=') {
        rest = r.trim_start();
    }
    let mut args = Vec::new();
    let mut cur = String::new();
    let mut in_quotes = false;
    let mut has_token = false;
    for c in rest.chars() {
        match c {
            '"' => {
                in_quotes = !in_quotes;
                has_token = true;
            }
            '#' if !in_quotes && !has_token => break,
            c if c.is_whitespace() && !in_quotes => {
                if has_token {
                    args.push(std::mem::take(&mut cur));
                    has_token = false;
                }
            }
            c => {
                cur.push(c);
                has_token = true;
            }
        }
    }
    if has_token {
        args.push(cur);
    }
    Some((key, args))
}

fn collect_blocks(
    text: &str,
    includes: &dyn IncludeSource,
    depth: usize,
    blocks: &mut Vec<Block>,
    skipped: &mut Vec<String>,
) {
    for raw in text.lines() {
        let Some((key, args)) = split_line(raw) else {
            continue;
        };
        match key.as_str() {
            "host" => blocks.push(Block {
                patterns: Some(args),
                ..Block::default()
            }),
            "match" => blocks.push(Block {
                patterns: None,
                ..Block::default()
            }),
            "include" => {
                // Lines after the Include belong to the block it sat in again.
                let enclosing = blocks
                    .last()
                    .map_or_else(|| Some(vec!["*".to_string()]), |b| b.patterns.clone());
                for arg in args {
                    if depth >= MAX_INCLUDE_DEPTH {
                        skipped.push(format!("{arg}: includes nested too deep"));
                        continue;
                    }
                    match includes.read_include(&arg) {
                        Ok(files) => {
                            for (_path, body) in files {
                                // An included file starts in an implicit `Host *`
                                // and its blocks end where it ends.
                                blocks.push(Block {
                                    patterns: Some(vec!["*".into()]),
                                    ..Block::default()
                                });
                                collect_blocks(&body, includes, depth + 1, blocks, skipped);
                            }
                        }
                        Err(reason) => skipped.push(reason),
                    }
                }
                blocks.push(Block {
                    patterns: enclosing,
                    ..Block::default()
                });
            }
            "hostname" | "user" | "port" | "identityfile" => {
                if blocks.is_empty() {
                    // Options before any Host line apply to every host.
                    blocks.push(Block {
                        patterns: Some(vec!["*".into()]),
                        ..Block::default()
                    });
                }
                let Some(value) = args.into_iter().next() else {
                    continue;
                };
                let block = blocks.last_mut().expect("pushed above");
                let slot = match key.as_str() {
                    "hostname" => &mut block.hostname,
                    "user" => &mut block.user,
                    "port" => &mut block.port,
                    _ => &mut block.identity_file,
                };
                if slot.is_none() {
                    *slot = Some(value);
                }
            }
            _ => {}
        }
    }
}

/// Parse an SSH client config into its concrete hosts.
pub fn parse_ssh_config(text: &str, includes: &dyn IncludeSource) -> ParsedConfig {
    let mut blocks = Vec::new();
    let mut skipped_includes = Vec::new();
    collect_blocks(text, includes, 0, &mut blocks, &mut skipped_includes);

    let mut aliases: Vec<String> = Vec::new();
    for block in &blocks {
        for pat in block.patterns.iter().flatten() {
            if is_concrete(pat) && !aliases.iter().any(|a| a == pat) {
                aliases.push(pat.clone());
            }
        }
    }

    let hosts = aliases
        .into_iter()
        .map(|alias| {
            let (mut hostname, mut user, mut port, mut identity_file) = (None, None, None, None);
            for block in &blocks {
                let Some(patterns) = &block.patterns else {
                    continue;
                };
                if !block_matches(patterns, &alias) {
                    continue;
                }
                hostname = hostname.or_else(|| block.hostname.clone());
                user = user.or_else(|| block.user.clone());
                port = port.or_else(|| block.port.clone());
                identity_file = identity_file.or_else(|| block.identity_file.clone());
            }
            let hostname = hostname
                .map(|h: String| h.replace("%h", &alias).replace("%%", "%"))
                .unwrap_or_else(|| alias.clone());
            ConfigHost {
                port: port
                    .and_then(|p: String| p.parse::<u16>().ok())
                    .filter(|p| *p != 0)
                    .unwrap_or(DEFAULT_PORT),
                alias,
                hostname,
                user,
                identity_file,
            }
        })
        .collect();

    ParsedConfig {
        hosts,
        skipped_includes,
    }
}

async fn config_hosts(
    Extension(_user): Extension<AuthUser>,
    peer: Option<ConnectInfo<SocketAddr>>,
    headers: HeaderMap,
) -> Response {
    if let Err(denied) = gate(&headers, peer.map(|ConnectInfo(addr)| addr)) {
        return denied;
    }
    let Some(home) = dirs::home_dir() else {
        return Json(json!({ "hosts": [], "skipped_includes": [], "found": false }))
            .into_response();
    };
    let result = tokio::task::spawn_blocking(move || {
        let path = home.join(".ssh").join("config");
        let text = std::fs::read_to_string(&path).ok()?;
        Some(parse_ssh_config(&text, &DiskIncludes { home }))
    })
    .await;
    match result {
        Ok(Some(parsed)) => Json(json!({
            "hosts": parsed.hosts,
            "skipped_includes": parsed.skipped_includes,
            "found": true,
        }))
        .into_response(),
        Ok(None) => {
            Json(json!({ "hosts": [], "skipped_includes": [], "found": false })).into_response()
        }
        Err(e) => {
            warn!("ssh config read failed: {e}");
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({ "error": "internal_error", "message": "Something went wrong on this runtime." })),
            )
                .into_response()
        }
    }
}

// ─── GET /computers/discover ─────────────────────────────────────────────────

/// One machine found on the local network.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DiscoveredHost {
    /// The advertised instance name, e.g. `Joe's Mac mini`.
    pub name: String,
    /// The `.local` host name without the trailing dot.
    pub host: String,
    pub port: u16,
    pub addresses: Vec<String>,
    /// `ssh` and/or `sftp-ssh`.
    pub services: Vec<String>,
}

fn service_label(ty_domain: &str) -> String {
    ty_domain
        .trim_end_matches('.')
        .trim_end_matches(".local")
        .trim_end_matches("._tcp")
        .trim_start_matches('_')
        .to_string()
}

fn browse_blocking(window: Duration) -> Result<Vec<DiscoveredHost>, String> {
    let daemon = mdns_sd::ServiceDaemon::new().map_err(|e| e.to_string())?;
    let mut receivers = Vec::new();
    for ty in DISCOVER_SERVICE_TYPES {
        match daemon.browse(ty) {
            Ok(rx) => receivers.push(rx),
            Err(e) => warn!("mDNS browse {ty} failed: {e}"),
        }
    }
    let mut found: BTreeMap<(String, u16), DiscoveredHost> = BTreeMap::new();
    let deadline = Instant::now() + window;
    while Instant::now() < deadline {
        for rx in &receivers {
            while let Ok(event) = rx.try_recv() {
                if let mdns_sd::ServiceEvent::ServiceResolved(svc) = event {
                    let host = svc.host.trim_end_matches('.').to_string();
                    let label = service_label(&svc.ty_domain);
                    let entry =
                        found
                            .entry((host.clone(), svc.port))
                            .or_insert_with(|| DiscoveredHost {
                                name: mdns_sd::instance_name_unescaped(&svc.fullname),
                                host,
                                port: svc.port,
                                addresses: Vec::new(),
                                services: Vec::new(),
                            });
                    for addr in &svc.addresses {
                        let text = addr.to_string();
                        if !entry.addresses.contains(&text) {
                            entry.addresses.push(text);
                        }
                    }
                    if !entry.services.contains(&label) {
                        entry.services.push(label);
                    }
                }
            }
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    for ty in DISCOVER_SERVICE_TYPES {
        let _ = daemon.stop_browse(ty);
    }
    let _ = daemon.shutdown();
    let mut hosts: Vec<DiscoveredHost> = found.into_values().collect();
    for h in &mut hosts {
        h.addresses.sort();
    }
    hosts.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    Ok(hosts)
}

async fn discover(
    Extension(_user): Extension<AuthUser>,
    peer: Option<ConnectInfo<SocketAddr>>,
    headers: HeaderMap,
) -> Response {
    if let Err(denied) = gate(&headers, peer.map(|ConnectInfo(addr)| addr)) {
        return denied;
    }
    let started = Instant::now();
    match tokio::task::spawn_blocking(|| browse_blocking(DISCOVER_WINDOW)).await {
        Ok(Ok(hosts)) => Json(json!({
            "computers": hosts,
            "duration_ms": started.elapsed().as_millis() as u64,
        }))
        .into_response(),
        Ok(Err(e)) => {
            warn!("mDNS discover unavailable: {e}");
            (
                StatusCode::SERVICE_UNAVAILABLE,
                Json(json!({ "error": "discovery_unavailable", "message": "This computer could not scan its local network." })),
            )
                .into_response()
        }
        Err(e) => {
            warn!("mDNS discover task failed: {e}");
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({ "error": "internal_error", "message": "Something went wrong on this runtime." })),
            )
                .into_response()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use axum::http::Request;
    use tower::ServiceExt;

    fn parse(text: &str) -> ParsedConfig {
        parse_ssh_config(text, &NoIncludes)
    }

    fn host(
        alias: &str,
        hostname: &str,
        user: Option<&str>,
        port: u16,
        key: Option<&str>,
    ) -> ConfigHost {
        ConfigHost {
            alias: alias.into(),
            hostname: hostname.into(),
            user: user.map(Into::into),
            port,
            identity_file: key.map(Into::into),
        }
    }

    #[test]
    fn config_hosts_parses_multiple_hosts_with_defaults() {
        let parsed = parse(
            "# my servers\n\
             Host prod\n  HostName 203.0.113.10\n  User deploy\n  Port 2222\n  IdentityFile ~/.ssh/id_prod\n\
             \n\
             Host box\n  HostName box.example.com\n",
        );
        assert_eq!(
            parsed.hosts,
            vec![
                host(
                    "prod",
                    "203.0.113.10",
                    Some("deploy"),
                    2222,
                    Some("~/.ssh/id_prod")
                ),
                host("box", "box.example.com", None, 22, None),
            ]
        );
    }

    #[test]
    fn config_hosts_skips_wildcards_but_applies_their_options() {
        let parsed = parse(
            "Host web\n  HostName web.example.com\n\
             Host *.internal !secret.internal\n  User ops\n\
             Host *\n  User fallback\n  IdentityFile ~/.ssh/id_ed25519\n  Port 2200\n",
        );
        assert_eq!(
            parsed.hosts,
            vec![host(
                "web",
                "web.example.com",
                Some("fallback"),
                2200,
                Some("~/.ssh/id_ed25519")
            )]
        );
    }

    #[test]
    fn config_hosts_first_value_wins_and_negation_excludes() {
        let parsed = parse(
            "Host a b\n  User first\n  User second\n\
             Host * !b\n  Port 2022\n",
        );
        assert_eq!(
            parsed.hosts,
            vec![
                host("a", "a", Some("first"), 2022, None),
                host("b", "b", Some("first"), 22, None)
            ]
        );
    }

    #[test]
    fn config_hosts_handles_equals_quotes_comments_and_case() {
        let parsed = parse(
            "HOST=\"my box\"\n\
             \thostname = 10.0.0.5 # office\n\
             \tIdentityFile \"~/My Keys/id_rsa\"\n\
             \tPort notanumber\n",
        );
        assert_eq!(
            parsed.hosts,
            vec![host(
                "my box",
                "10.0.0.5",
                None,
                22,
                Some("~/My Keys/id_rsa")
            )]
        );
    }

    #[test]
    fn config_hosts_keeps_identity_path_only_and_expands_percent_h() {
        let parsed = parse("IdentityFile ~/.ssh/global\nHost pi\n  HostName %h.local\n");
        assert_eq!(
            parsed.hosts,
            vec![host("pi", "pi.local", None, 22, Some("~/.ssh/global"))]
        );
    }

    #[test]
    fn config_hosts_ignores_match_blocks_and_lists_skipped_includes() {
        let parsed = parse(
            "Include config.d/*\n\
             Host dev\n  HostName dev.example.com\n\
             Match host dev exec \"true\"\n  User nobody\n",
        );
        assert_eq!(
            parsed.hosts,
            vec![host("dev", "dev.example.com", None, 22, None)]
        );
        assert_eq!(parsed.skipped_includes.len(), 1);
    }

    struct FakeIncludes;
    impl IncludeSource for FakeIncludes {
        fn read_include(&self, arg: &str) -> Result<Vec<(String, String)>, String> {
            match arg {
                "extra" => Ok(vec![(
                    "extra".into(),
                    "Host inc\n  HostName inc.example.com\n  User me\n".into(),
                )]),
                "loop" => Ok(vec![("loop".into(), "Include loop\n".into())]),
                _ => Err(format!("{arg}: no file found")),
            }
        }
    }

    #[test]
    fn config_hosts_follows_includes_with_a_depth_cap() {
        let parsed = parse_ssh_config("Host top\nInclude extra loop missing\n", &FakeIncludes);
        assert_eq!(
            parsed.hosts,
            vec![
                host("top", "top", None, 22, None),
                host("inc", "inc.example.com", Some("me"), 22, None)
            ]
        );
        assert!(parsed
            .skipped_includes
            .iter()
            .any(|s| s.contains("too deep")));
        assert!(parsed
            .skipped_includes
            .iter()
            .any(|s| s.starts_with("missing")));
    }

    #[test]
    fn include_paths_resolve_from_home_and_dot_ssh() {
        let home = Path::new("/home/u");
        assert_eq!(expand_include_path("~/x/conf", home), home.join("x/conf"));
        assert_eq!(
            expand_include_path("config.d/a", home),
            home.join(".ssh").join("config.d/a")
        );
    }

    #[test]
    fn wildcard_match_vectors() {
        assert!(wildcard_match("*.example.com", "a.example.com"));
        assert!(wildcard_match("web?", "WEB1"));
        assert!(!wildcard_match("web?", "web12"));
        assert!(wildcard_match("*", "anything"));
    }

    #[test]
    fn local_runtime_gate_vectors() {
        assert!(local_runtime_allowed(false, true, false));
        assert!(local_runtime_allowed(false, false, true));
        assert!(!local_runtime_allowed(false, false, false));
        assert!(!local_runtime_allowed(true, true, true));
    }

    #[test]
    fn service_labels() {
        assert_eq!(service_label("_ssh._tcp.local."), "ssh");
        assert_eq!(service_label("_sftp-ssh._tcp.local."), "sftp-ssh");
    }

    fn test_user() -> AuthUser {
        AuthUser {
            user_id: "u1".into(),
            email: None,
            name: None,
            avatar_url: None,
            tenant_id: None,
            organization_id: None,
            organization_role: None,
            organization_slug: None,
        }
    }

    /// A request that is not from this machine (no loopback peer) and a
    /// runtime Desktop did not launch: both routes answer 404 local_runtime_only.
    #[tokio::test]
    async fn routes_refuse_requests_that_are_not_local() {
        if crate::authority::keystore::desktop_handoff() {
            return; // the test process itself was told it is a Desktop runtime
        }
        for path in ["/ssh-connections/config-hosts", "/computers/discover"] {
            let app = ssh_discovery_router::<()>().layer(Extension(test_user()));
            let res = app
                .oneshot(
                    Request::get(path)
                        .header("host", "api.allternit.com")
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(res.status(), StatusCode::NOT_FOUND, "{path}");
            let body = axum::body::to_bytes(res.into_body(), 64 * 1024)
                .await
                .unwrap();
            let v: serde_json::Value = serde_json::from_slice(&body).unwrap();
            assert_eq!(v["code"], "local_runtime_only");
        }
    }
}
