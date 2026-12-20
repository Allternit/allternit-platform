//! `agent.update`: update this computer's Allternit agent (the runtime
//! package: allternit-api, Gizzi and the screens) through the path Allternit
//! Desktop already uses for it (Control plan D13).
//!
//! Desktop owns runtime updates (`surfaces/allternit-desktop/src/main/
//! runtime-package.ts`): it checks the signed runtime feed, stages a newer
//! package, and applies it on the next start. This module only asks Desktop
//! to do that now, over the loopback bridge Desktop already gives the runtime
//! it launches (`ALLTERNIT_MESH_BRIDGE_URL`, `mesh-bridge-server.ts`),
//! authenticated with the runtime's spawn-time desktop secret
//! (`ALLTERNIT_DESKTOP_ACCESS_TOKEN`, header `x-allternit-desktop-access-token`):
//!
//! `POST /runtime/update` → `202 {"started": true, "pending": <bool>}` or
//! `409 {"started": false, "reason": "updates_off"}`.
//!
//! Desktop answers at once and works in the background: it checks the feed
//! now (`checkRuntimeNow`), and once a package is staged it restarts to apply
//! it as soon as no Gizzi session is running (the same idle apply cloud
//! computers use). A runtime that Desktop did not launch (a server install,
//! the ao shim) has no bridge, so the action is not offered there
//! ([`available`] is false and the engine answers 501).
//!
//! Plain HTTP/1.0 over a loopback `TcpStream`: no HTTP client dependency, and
//! the bridge address must be `http://127.0.0.1:<port>`.

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::time::Duration;

use serde_json::Value;

pub const BRIDGE_URL_ENV: &str = "ALLTERNIT_MESH_BRIDGE_URL";
pub const BRIDGE_SECRET_ENV: &str = "ALLTERNIT_DESKTOP_ACCESS_TOKEN";
pub const BRIDGE_SECRET_HEADER: &str = "x-allternit-desktop-access-token";
pub const UPDATE_PATH: &str = "/runtime/update";
const TIMEOUT: Duration = Duration::from_secs(15);
const MAX_REPLY: usize = 16 * 1024;

/// The bridge's loopback address, from `http://127.0.0.1:<port>`. Anything
/// else (another host, https, a path) is refused.
pub fn loopback_addr(url: &str) -> Option<SocketAddr> {
    let rest = url.trim().strip_prefix("http://")?.trim_end_matches('/');
    let addr: SocketAddr = rest.parse().ok()?;
    addr.ip().is_loopback().then_some(addr)
}

fn bridge() -> Option<(SocketAddr, String)> {
    let addr = std::env::var(BRIDGE_URL_ENV).ok().and_then(|u| loopback_addr(&u))?;
    let secret = std::env::var(BRIDGE_SECRET_ENV).ok().filter(|s| !s.trim().is_empty())?;
    Some((addr, secret))
}

/// Whether this runtime can update itself: Desktop launched it with its
/// bridge and secret.
pub fn available() -> bool {
    bridge().is_some()
}

/// Split a raw HTTP reply into its status code and JSON body.
pub fn parse_reply(raw: &[u8]) -> Option<(u16, Value)> {
    let text = std::str::from_utf8(raw).ok()?;
    let (head, body) = text.split_once("\r\n\r\n")?;
    let status: u16 = head.split_whitespace().nth(1)?.parse().ok()?;
    let body = serde_json::from_str(body.trim()).unwrap_or(Value::Null);
    Some((status, body))
}

/// What the change record says when Desktop took the request.
pub fn started_note(body: &Value) -> String {
    if body.get("pending").and_then(Value::as_bool) == Some(true) {
        "Update downloaded. The agent restarts to install it as soon as no agent session is running.".into()
    } else {
        "Checking for an update now. If one is found, the agent installs it and restarts as soon as no agent session is running.".into()
    }
}

/// Ask Desktop to update the runtime now. `Ok` is the line for the change
/// record; `Err` says why not, in plain words.
pub fn request_update() -> Result<String, String> {
    let (addr, secret) = bridge().ok_or("This computer's agent can't update itself remotely. Update it from the Allternit app.")?;
    let mut stream = TcpStream::connect_timeout(&addr, TIMEOUT).map_err(|e| format!("Allternit Desktop didn't answer: {e}"))?;
    let _ = stream.set_read_timeout(Some(TIMEOUT));
    let _ = stream.set_write_timeout(Some(TIMEOUT));
    let request = format!(
        "POST {UPDATE_PATH} HTTP/1.0\r\nHost: {addr}\r\n{BRIDGE_SECRET_HEADER}: {secret}\r\ncontent-type: application/json\r\ncontent-length: 2\r\nconnection: close\r\n\r\n{{}}"
    );
    stream.write_all(request.as_bytes()).map_err(|e| format!("Allternit Desktop didn't answer: {e}"))?;
    let mut raw = Vec::new();
    stream.take(MAX_REPLY as u64).read_to_end(&mut raw).map_err(|e| format!("Allternit Desktop didn't answer: {e}"))?;
    let (status, body) = parse_reply(&raw).ok_or("Allternit Desktop gave an answer that couldn't be read.")?;
    match status {
        200..=299 if body.get("started").and_then(Value::as_bool) != Some(false) => Ok(started_note(&body)),
        _ => Err(match body.get("reason").and_then(Value::as_str) {
            Some("updates_off") => "Updates are turned off in this copy of Allternit (a development build, or ALLTERNIT_RUNTIME_FEED=off).".into(),
            _ => format!("Allternit Desktop refused the update ({status})."),
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_loopback_bridge_is_used() {
        assert_eq!(loopback_addr("http://127.0.0.1:53211"), Some("127.0.0.1:53211".parse().unwrap()));
        assert_eq!(loopback_addr("http://127.0.0.1:53211/"), Some("127.0.0.1:53211".parse().unwrap()));
        assert_eq!(loopback_addr("http://10.0.0.4:53211"), None);
        assert_eq!(loopback_addr("https://127.0.0.1:53211"), None);
        assert_eq!(loopback_addr("http://127.0.0.1:53211/mesh"), None);
    }

    #[test]
    fn the_bridge_reply_is_read() {
        let (status, body) = parse_reply(b"HTTP/1.1 202 Accepted\r\ncontent-type: application/json\r\n\r\n{\"started\":true,\"pending\":true}").unwrap();
        assert_eq!(status, 202);
        assert!(started_note(&body).starts_with("Update downloaded"));
        let (status, body) = parse_reply(b"HTTP/1.1 409 Conflict\r\n\r\n{\"started\":false,\"reason\":\"updates_off\"}").unwrap();
        assert_eq!((status, body["reason"].as_str()), (409, Some("updates_off")));
        assert!(parse_reply(b"garbage").is_none());
    }
}
