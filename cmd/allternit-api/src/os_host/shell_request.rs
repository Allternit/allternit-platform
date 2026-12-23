//! Desktop-only shell request (plan step 157): the OS boot shell asks the Desktop to open a view.
//!
//! Two ways in, one allowlist:
//! * `POST /api/v1/shell/request` on the normal API (the Desktop's own access token), and
//! * `/run/allternit/shell/request.sock` (override `ALLTERNIT_SHELL_SOCK`), served only when
//!   `ALLTERNIT_OS_HOST=1`, for the boot shell (uid 902), which has no token and must never get a
//!   cloud one. init creates the directory at boot (owner 903, group 902, mode 0750) and the
//!   socket is mode 0660, so only this service and the shell group can reach it. The server also
//!   checks SO_PEERCRED and answers only uid 902 (the shell service) or root. It speaks plain
//!   HTTP/1.1 and serves one route.
//!
//! Both forward `{action, view_id|instance_id}` to gizzi's `POST /v1/shell/request`, which builds
//! the ShellCommandV1, publishes `shell.command.requested` and waits for the Desktop's reply.
//! The allowlist (open, focus; plain ids; no protected screens) is enforced here and again in gizzi.

use serde_json::{json, Value};

/// Uid of the shell service in the image (os/desktop/init.desktop.toml).
pub const SHELL_UID: u32 = 902;

fn id_ok(s: &str) -> bool {
    let b = s.as_bytes();
    !b.is_empty()
        && b.len() <= 64
        && b[0].is_ascii_alphanumeric()
        && b.iter().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'.' | b':' | b'-'))
}

/// Same rule as gizzi's PROTECTED regex (tools/builtins/shell.ts): screens the kernel raises.
fn protected(view: &str) -> bool {
    let v = view.to_ascii_lowercase();
    ["approval", "login", "evidence", "protected"].iter().any(|p| {
        v == *p || (v.starts_with(p) && matches!(v.as_bytes()[p.len()], b':' | b'/' | b'_' | b'-'))
    }) || {
        let rest = v.strip_prefix("emergency").unwrap_or("");
        let rest = rest.strip_prefix(['-', '_', ' ']).unwrap_or(rest);
        v.starts_with("emergency")
            && rest.strip_prefix("stop").is_some_and(|t| t.is_empty() || matches!(t.as_bytes()[0], b':' | b'/' | b'_' | b'-'))
    }
}

/// The sanitised body to forward, or `(status, error)`. Anything but open/focus is refused.
pub fn allow(body: &Value) -> Result<Value, (u16, &'static str)> {
    let action = body.get("action").and_then(Value::as_str).ok_or((400, "bad_request"))?;
    match action {
        "open" => {
            let v = body.get("view_id").and_then(Value::as_str).ok_or((400, "bad_request"))?;
            if protected(v) {
                return Err((403, "forbidden"));
            }
            if !id_ok(v) {
                return Err((400, "bad_request"));
            }
            Ok(json!({ "action": "open", "view_id": v }))
        }
        "focus" => {
            let i = body.get("instance_id").and_then(Value::as_str).filter(|v| id_ok(v)).ok_or((400, "bad_request"))?;
            Ok(json!({ "action": "focus", "instance_id": i }))
        }
        _ => Err((400, "bad_request")),
    }
}

/// Run one request end to end: allowlist, then gizzi. Returns (status, JSON body).
pub async fn run(body: &Value) -> (u16, Value) {
    let clean = match allow(body) {
        Ok(c) => c,
        Err((s, e)) => return (s, json!({ "ok": false, "error": e })),
    };
    let client = crate::agent_session_routes::gizzi_client(&axum::http::HeaderMap::new());
    let url = format!("{}/v1/shell/request", crate::agent_session_routes::gizzi_base());
    // gizzi waits up to 30 s for the Desktop; allow a little more.
    match client.post(&url).json(&clean).timeout(std::time::Duration::from_secs(35)).send().await {
        Ok(r) => {
            let status = r.status().as_u16();
            let v = r.json::<Value>().await.unwrap_or_else(|_| json!({ "ok": false, "error": "bad_gizzi_reply" }));
            (status, v)
        }
        Err(e) => (502, json!({ "ok": false, "error": format!("gizzi: {e}") })),
    }
}

/// Parse one HTTP/1.1 request: (method, path, body). None if malformed or over 16 KiB.
pub fn parse_request(raw: &[u8]) -> Option<(String, String, Vec<u8>)> {
    let end = raw.windows(4).position(|w| w == b"\r\n\r\n")?;
    let head = std::str::from_utf8(&raw[..end]).ok()?;
    let mut lines = head.split("\r\n");
    let mut first = lines.next()?.split(' ');
    let (method, path) = (first.next()?.to_string(), first.next()?.to_string());
    let len = lines
        .filter_map(|l| l.split_once(':'))
        .find(|(k, _)| k.eq_ignore_ascii_case("content-length"))
        .and_then(|(_, v)| v.trim().parse::<usize>().ok())
        .unwrap_or(0);
    let body = raw.get(end + 4..end + 4 + len)?.to_vec();
    Some((method, path, body))
}

#[cfg(unix)]
pub mod sock {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::{UnixListener, UnixStream};

    pub fn path() -> String {
        std::env::var("ALLTERNIT_SHELL_SOCK").unwrap_or_else(|_| "/run/allternit/shell/request.sock".into())
    }

    /// The uid this process runs as, read from /proc/self (no libc call needed).
    fn own_uid() -> u32 {
        use std::os::unix::fs::MetadataExt;
        std::fs::metadata("/proc/self").map(|m| m.uid()).unwrap_or(u32::MAX)
    }

    /// Bind and serve in the background. Failure to bind is logged and leaves the API running.
    pub fn spawn() {
        let p = path();
        // A leftover socket from a previous run is removed only if it is a socket we own.
        // Anything else at the path (a file, a link, someone else's socket) is left alone.
        if let Ok(m) = std::fs::symlink_metadata(&p) {
            use std::os::unix::fs::{FileTypeExt, MetadataExt};
            let ours = m.file_type().is_socket() && m.uid() == own_uid();
            if !ours {
                tracing::warn!("shell request socket {p}: path exists and is not our socket; not binding");
                return;
            }
            let _ = std::fs::remove_file(&p);
        }
        let listener = match UnixListener::bind(&p) {
            Ok(l) => l,
            Err(e) => {
                tracing::warn!("shell request socket {p}: {e}");
                return;
            }
        };
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o660));
        }
        tracing::info!("shell request socket {p} (uid {SHELL_UID} and root only)");
        tokio::spawn(async move {
            loop {
                if let Ok((s, _)) = listener.accept().await {
                    tokio::spawn(serve(s));
                }
            }
        });
    }

    async fn reply(s: &mut UnixStream, status: u16, v: &Value) {
        let b = v.to_string();
        let msg = format!(
            "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{b}",
            b.len()
        );
        let _ = s.write_all(msg.as_bytes()).await;
    }

    async fn serve(mut s: UnixStream) {
        let uid = s.peer_cred().map(|c| c.uid()).unwrap_or(u32::MAX);
        if uid != SHELL_UID && uid != 0 {
            return reply(&mut s, 403, &json!({ "ok": false, "error": "forbidden" })).await;
        }
        let mut raw = Vec::new();
        let mut buf = [0u8; 2048];
        let parsed = loop {
            if let Some(p) = parse_request(&raw) {
                break Some(p);
            }
            if raw.len() > 16 * 1024 {
                break None;
            }
            match tokio::time::timeout(std::time::Duration::from_secs(5), s.read(&mut buf)).await {
                Ok(Ok(n)) if n > 0 => raw.extend_from_slice(&buf[..n]),
                _ => break None,
            }
        };
        let Some((method, path, body)) = parsed else {
            return reply(&mut s, 400, &json!({ "ok": false, "error": "bad_request" })).await;
        };
        if method != "POST" || path != "/api/v1/shell/request" {
            return reply(&mut s, 404, &json!({ "ok": false, "error": "not_found" })).await;
        }
        let v: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
        let (status, out) = run(&v).await;
        reply(&mut s, status, &out).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn open_and_focus_only() {
        assert_eq!(allow(&json!({"action":"open","view_id":"chat","params":{"x":1},"task":{}})).unwrap(), json!({"action":"open","view_id":"chat"}));
        assert_eq!(allow(&json!({"action":"focus","instance_id":"win-1"})).unwrap(), json!({"action":"focus","instance_id":"win-1"}));
        for a in ["close", "arrange", "start_run", "stop_run", "install_app", "fork_app", "get_state", "exec", ""] {
            assert_eq!(allow(&json!({"action":a,"view_id":"chat","instance_id":"w"})), Err((400, "bad_request")), "{a}");
        }
        assert_eq!(allow(&json!({})), Err((400, "bad_request")));
    }

    #[test]
    fn protected_screens_and_odd_ids_refused() {
        for v in ["approval", "Login:x", "evidence", "emergency-stop", "emergency_stop/1", "protected/z"] {
            assert_eq!(allow(&json!({"action":"open","view_id":v})), Err((403, "forbidden")), "{v}");
        }
        for v in ["", "../etc", "a b", "-x"] {
            assert_eq!(allow(&json!({"action":"open","view_id":v})), Err((400, "bad_request")), "{v}");
        }
        assert_eq!(allow(&json!({"action":"focus","instance_id":"../invalid"})), Err((400, "bad_request")));
        assert!(allow(&json!({"action":"open","view_id":"approvals-list"})).is_ok());
        assert!(allow(&json!({"action":"open","view_id":"x".repeat(65)})).is_err());
    }

    #[test]
    fn parses_a_request() {
        let r = b"POST /api/v1/shell/request HTTP/1.1\r\nHost: x\r\nContent-Length: 2\r\n\r\n{}";
        assert_eq!(parse_request(r), Some(("POST".into(), "/api/v1/shell/request".into(), b"{}".to_vec())));
        assert_eq!(parse_request(b"POST / HTTP/1.1\r\nContent-Length: 5\r\n\r\n{}"), None);
    }
}
