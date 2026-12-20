//! Control socket logic (no syscalls): the line protocol and who may use it. The socket
//! itself (/run/allternit/init.sock) is in linux.rs.

/// Group that owns the socket and may connect: the desktop service's gid.
pub const DESKTOP_GID: u32 = 903;
/// The desktop service's uid, the only non-root peer allowed.
pub const DESKTOP_UID: u32 = 903;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Request {
    Poweroff,
    Reboot,
    Suspend,
}

/// Parse one request line. Surrounding whitespace is ignored; anything else is None.
pub fn parse_line(line: &str) -> Option<Request> {
    match line.trim() {
        "poweroff" => Some(Request::Poweroff),
        "reboot" => Some(Request::Reboot),
        "suspend" => Some(Request::Suspend),
        _ => None,
    }
}

/// Whether the peer (SO_PEERCRED uid) may send requests: the desktop uid and root only.
pub fn peer_allowed(uid: u32) -> bool {
    uid == 0 || uid == DESKTOP_UID
}

/// The reply line for a request line from a peer with `uid`. Returns the reply and the
/// action to take (only when the reply is `ok`).
pub fn answer(uid: u32, line: &str) -> (&'static str, Option<Request>) {
    if !peer_allowed(uid) {
        return ("denied", None);
    }
    match parse_line(line) {
        Some(r) => ("ok", Some(r)),
        None => ("unknown", None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_lines() {
        assert_eq!(parse_line("poweroff\n"), Some(Request::Poweroff));
        assert_eq!(parse_line("reboot"), Some(Request::Reboot));
        assert_eq!(parse_line("  suspend \r\n"), Some(Request::Suspend));
        assert_eq!(parse_line("Poweroff"), None);
        assert_eq!(parse_line("poweroff now"), None);
        assert_eq!(parse_line(""), None);
    }

    #[test]
    fn peer_check() {
        assert!(peer_allowed(0));
        assert!(peer_allowed(903));
        assert!(!peer_allowed(902));
        assert!(!peer_allowed(1000));
    }

    #[test]
    fn answers() {
        assert_eq!(answer(903, "reboot\n"), ("ok", Some(Request::Reboot)));
        assert_eq!(answer(0, "suspend"), ("ok", Some(Request::Suspend)));
        assert_eq!(answer(903, "halt"), ("unknown", None));
        // denied wins over unknown and never acts
        assert_eq!(answer(902, "poweroff"), ("denied", None));
        assert_eq!(answer(902, "halt"), ("denied", None));
    }
}
