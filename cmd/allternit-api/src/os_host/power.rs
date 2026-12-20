//! Power: shutdown/restart/suspend through the init control socket (PR #3959), and the battery and
//! AC state from `/sys/class/power_supply` (plan step 139).
//!
//! The init socket is a unix stream at `/run/allternit/init.sock`. One line in (`poweroff`,
//! `reboot` or `suspend`), one line out (`ok`, `denied` or `unknown`). Init only accepts uid 903
//! (this process) and uid 0.

use std::path::Path;

use async_trait::async_trait;
use axum::http::StatusCode;
use serde::Serialize;

pub const INIT_SOCKET: &str = "/run/allternit/init.sock";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PowerAction {
    Shutdown,
    Restart,
    Suspend,
}

impl PowerAction {
    /// The command line init expects.
    pub fn command(self) -> &'static str {
        match self {
            PowerAction::Shutdown => "poweroff",
            PowerAction::Restart => "reboot",
            PowerAction::Suspend => "suspend",
        }
    }

    /// The tool name the authority kernel checks.
    pub fn tool(self) -> &'static str {
        match self {
            PowerAction::Shutdown => "os.power.shutdown",
            PowerAction::Restart => "os.power.restart",
            PowerAction::Suspend => "os.power.suspend",
        }
    }
}

#[derive(Debug, PartialEq)]
pub enum PowerError {
    /// The socket is missing or refused the connection (init without the control socket, or a Mac).
    Unavailable,
    /// Init answered `denied`.
    Denied,
    /// Init answered `unknown`, or something that is not a reply.
    Rejected(String),
    Io(String),
}

/// One request/response exchange with init.
#[async_trait]
pub trait InitSock: Send + Sync {
    async fn send(&self, command: &str) -> Result<String, PowerError>;
}

/// Maps init's one-line reply to a result.
pub fn parse_reply(reply: &str) -> Result<(), PowerError> {
    match reply.trim() {
        "ok" => Ok(()),
        "denied" => Err(PowerError::Denied),
        "unknown" => Err(PowerError::Rejected("unknown".into())),
        other => Err(PowerError::Rejected(other.chars().take(32).collect())),
    }
}

pub async fn request(sock: &dyn InitSock, action: PowerAction) -> Result<(), PowerError> {
    parse_reply(&sock.send(action.command()).await?)
}

pub fn http_error(e: &PowerError) -> (StatusCode, &'static str, String) {
    match e {
        PowerError::Unavailable => (StatusCode::SERVICE_UNAVAILABLE, "power_unavailable", "The init control socket is not available.".into()),
        PowerError::Denied => (StatusCode::FORBIDDEN, "power_denied", "Init refused this caller.".into()),
        PowerError::Rejected(r) => (StatusCode::BAD_GATEWAY, "power_rejected", format!("Init did not accept the command ({r}).")),
        PowerError::Io(m) => (StatusCode::BAD_GATEWAY, "power_error", format!("Could not talk to init: {m}")),
    }
}

pub struct UnixInit {
    pub path: String,
}

impl UnixInit {
    pub fn system() -> Self {
        Self { path: INIT_SOCKET.into() }
    }
}

#[cfg(unix)]
#[async_trait]
impl InitSock for UnixInit {
    async fn send(&self, command: &str) -> Result<String, PowerError> {
        use std::io::ErrorKind;
        use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
        use tokio::net::UnixStream;
        let work = async {
            let mut stream = UnixStream::connect(&self.path).await?;
            stream.write_all(format!("{command}\n").as_bytes()).await?;
            let mut line = String::new();
            BufReader::new(stream).read_line(&mut line).await?;
            Ok::<String, std::io::Error>(line)
        };
        match tokio::time::timeout(std::time::Duration::from_secs(5), work).await {
            Err(_) => Err(PowerError::Io("timed out".into())),
            Ok(Ok(line)) => Ok(line),
            Ok(Err(e)) if matches!(e.kind(), ErrorKind::NotFound | ErrorKind::ConnectionRefused) => Err(PowerError::Unavailable),
            Ok(Err(e)) => Err(PowerError::Io(e.to_string())),
        }
    }
}

#[cfg(not(unix))]
#[async_trait]
impl InitSock for UnixInit {
    async fn send(&self, _command: &str) -> Result<String, PowerError> {
        Err(PowerError::Unavailable)
    }
}

// ── battery and AC ──────────────────────────────────────────────────────────

#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub struct Battery {
    pub name: String,
    pub percent: u8,
    /// `charging`, `discharging`, `full`, `not_charging` or `unknown`.
    pub status: String,
}

#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub struct PowerReport {
    pub batteries: Vec<Battery>,
    /// `None` when no mains supply is listed.
    pub ac_online: Option<bool>,
}

fn read_trim(p: &Path) -> Option<String> {
    std::fs::read_to_string(p).ok().map(|s| s.trim().to_string())
}

fn normalize_status(s: &str) -> String {
    match s.trim().to_ascii_lowercase().as_str() {
        "charging" => "charging",
        "discharging" => "discharging",
        "full" => "full",
        "not charging" => "not_charging",
        _ => "unknown",
    }
    .into()
}

/// Reads `<sys_root>/class/power_supply/*`. Batteries sorted by name.
pub fn read_power(sys_root: &Path) -> PowerReport {
    let dir = sys_root.join("class/power_supply");
    let mut batteries = Vec::new();
    let mut ac_online: Option<bool> = None;
    if let Ok(rd) = std::fs::read_dir(&dir) {
        for e in rd.flatten() {
            let p = e.path();
            let name = e.file_name().to_string_lossy().into_owned();
            match read_trim(&p.join("type")).as_deref() {
                Some("Battery") => {
                    // Skip peripheral batteries (mice, headsets): scope is "Device".
                    if read_trim(&p.join("scope")).as_deref() == Some("Device") {
                        continue;
                    }
                    let Some(cap) = read_trim(&p.join("capacity")).and_then(|c| c.parse::<u32>().ok()) else { continue };
                    let status = read_trim(&p.join("status")).map(|s| normalize_status(&s)).unwrap_or_else(|| "unknown".into());
                    batteries.push(Battery { name, percent: cap.min(100) as u8, status });
                }
                Some("Mains") | Some("USB") => {
                    if let Some(on) = read_trim(&p.join("online")).map(|v| v == "1") {
                        ac_online = Some(ac_online.unwrap_or(false) || on);
                    }
                }
                _ => {}
            }
        }
    }
    batteries.sort_by(|a, b| a.name.cmp(&b.name));
    PowerReport { batteries, ac_online }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    fn supply(root: &Path, name: &str, files: &[(&str, &str)]) {
        let d = root.join("class/power_supply").join(name);
        std::fs::create_dir_all(&d).unwrap();
        for (f, v) in files {
            std::fs::write(d.join(f), format!("{v}\n")).unwrap();
        }
    }

    struct FakeInit {
        reply: Result<String, PowerError>,
        seen: Mutex<Vec<String>>,
    }

    #[async_trait]
    impl InitSock for FakeInit {
        async fn send(&self, command: &str) -> Result<String, PowerError> {
            self.seen.lock().unwrap().push(command.into());
            match &self.reply {
                Ok(s) => Ok(s.clone()),
                Err(PowerError::Unavailable) => Err(PowerError::Unavailable),
                Err(_) => Err(PowerError::Io("x".into())),
            }
        }
    }

    #[test]
    fn init_replies_map() {
        assert_eq!(parse_reply("ok\n"), Ok(()));
        assert_eq!(parse_reply("denied"), Err(PowerError::Denied));
        assert_eq!(parse_reply("unknown\n"), Err(PowerError::Rejected("unknown".into())));
        assert!(matches!(parse_reply(""), Err(PowerError::Rejected(_))));
        assert_eq!(http_error(&PowerError::Denied).0, StatusCode::FORBIDDEN);
        assert_eq!(http_error(&PowerError::Unavailable).1, "power_unavailable");
    }

    #[tokio::test]
    async fn actions_send_the_init_commands() {
        let f = FakeInit { reply: Ok("ok\n".into()), seen: Mutex::new(vec![]) };
        for a in [PowerAction::Shutdown, PowerAction::Restart, PowerAction::Suspend] {
            request(&f, a).await.unwrap();
        }
        assert_eq!(*f.seen.lock().unwrap(), vec!["poweroff", "reboot", "suspend"]);
        let down = FakeInit { reply: Err(PowerError::Unavailable), seen: Mutex::new(vec![]) };
        assert_eq!(request(&down, PowerAction::Suspend).await, Err(PowerError::Unavailable));
        let denied = FakeInit { reply: Ok("denied".into()), seen: Mutex::new(vec![]) };
        assert_eq!(request(&denied, PowerAction::Shutdown).await, Err(PowerError::Denied));
    }

    #[test]
    fn battery_and_ac_parse_from_a_fake_sysfs() {
        let t = tempfile::tempdir().unwrap();
        supply(t.path(), "BAT0", &[("type", "Battery"), ("capacity", "87"), ("status", "Not charging")]);
        supply(t.path(), "BAT1", &[("type", "Battery"), ("capacity", "140"), ("status", "Charging")]);
        supply(t.path(), "hid-mouse", &[("type", "Battery"), ("scope", "Device"), ("capacity", "10"), ("status", "Full")]);
        supply(t.path(), "broken", &[("type", "Battery"), ("capacity", "n/a")]);
        supply(t.path(), "AC", &[("type", "Mains"), ("online", "1")]);
        let r = read_power(t.path());
        assert_eq!(
            r.batteries,
            vec![
                Battery { name: "BAT0".into(), percent: 87, status: "not_charging".into() },
                Battery { name: "BAT1".into(), percent: 100, status: "charging".into() },
            ]
        );
        assert_eq!(r.ac_online, Some(true));
    }

    #[test]
    fn no_supplies_is_empty_not_an_error() {
        let t = tempfile::tempdir().unwrap();
        let r = read_power(t.path());
        assert!(r.batteries.is_empty());
        assert_eq!(r.ac_online, None);
    }
}
