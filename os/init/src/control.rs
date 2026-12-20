//! Control socket logic (no syscalls): the line protocol and who may use it. The socket
//! itself (/run/allternit/init.sock) is in linux.rs.
//!
//! Power verbs: one line `poweroff` | `reboot` | `suspend`; reply one line `ok` | `denied` |
//! `unknown`.
//!
//! Install verb (PLAN-2026-12-19 D10): allternit-api (uid 903) cannot write disks, so PID 1 runs
//! allternit-install as root for it.
//!
//! ```text
//! request  one sendmsg: data "install <disk> <osp1 person proof>\n"
//!          + SCM_RIGHTS with exactly one fd: the read end of a pipe that holds the recovery
//!            passphrase (write end already closed, at most 4096 bytes)
//! reply    first line: ok | denied | unknown | nofd | busy | unsupported | failed <reason>
//!          after ok:   "log <installer stdout line>" per line, then "exit <code>" or
//!                      "exit signal <n>" when the installer ends
//! ```
//!
//! `<disk>` is the bare kernel name (`nvme0n1`, never `/dev/...`), the same string the proof is
//! bound to (`os.install:<disk>`). PID 1 does not judge the proof: it hands it to the installer on
//! its own pipe (`--person-proof-fd`) and the installer asks os/authority to `admit` it. The
//! passphrase never touches argv, the environment or a log. One install at a time; the installer
//! keeps running when the client goes away.

/// Group that owns the socket and may connect: the desktop service's gid.
pub const DESKTOP_GID: u32 = 903;
/// The desktop service's uid, the only non-root peer allowed.
pub const DESKTOP_UID: u32 = 903;
/// The installer PID 1 runs for the install verb.
pub const INSTALL_BIN: &str = "/usr/bin/allternit-install";
/// Longest request line (the proof is about 230 bytes).
pub const MAX_LINE: usize = 1024;
const MAX_PROOF: usize = 512;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Request {
    Poweroff,
    Reboot,
    Suspend,
    /// Install onto `/dev/<disk>`; the passphrase fd travels beside the line.
    Install { disk: String, proof: String },
}

/// A kernel whole-disk name: letters, digits, `_` and `-`, nothing that walks a path.
pub fn valid_disk(name: &str) -> bool {
    !name.is_empty() && name.len() <= 64 && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

/// The shape of an osp1 proof (the authority checks the signature): `osp1.` then `[a-z0-9_.]`.
pub fn valid_proof(p: &str) -> bool {
    p.starts_with("osp1.")
        && p.len() <= MAX_PROOF
        && p.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'.')
}

/// Parse one request line. Surrounding whitespace is ignored; anything else is None.
pub fn parse_line(line: &str) -> Option<Request> {
    let line = line.trim();
    match line {
        "poweroff" => return Some(Request::Poweroff),
        "reboot" => return Some(Request::Reboot),
        "suspend" => return Some(Request::Suspend),
        _ => {}
    }
    let mut it = line.split(' ');
    match (it.next(), it.next(), it.next(), it.next()) {
        (Some("install"), Some(disk), Some(proof), None) if valid_disk(disk) && valid_proof(proof) => {
            Some(Request::Install { disk: disk.to_string(), proof: proof.to_string() })
        }
        _ => None,
    }
}

/// Whether the peer (SO_PEERCRED uid) may send requests: the desktop uid and root only.
pub fn peer_allowed(uid: u32) -> bool {
    uid == 0 || uid == DESKTOP_UID
}

/// The reply line for a request line from a peer with `uid`. Returns the reply and the
/// action to take (only when the reply is `ok`). For `install` the caller still checks the
/// passphrase fd, the busy flag and the installer before it answers `ok` itself.
pub fn answer(uid: u32, line: &str) -> (&'static str, Option<Request>) {
    if !peer_allowed(uid) {
        return ("denied", None);
    }
    match parse_line(line) {
        Some(r) => ("ok", Some(r)),
        None => ("unknown", None),
    }
}

/// The installer's argv after the binary: the descriptors are numbers, never the secrets.
pub fn install_args(disk: &str, passphrase_fd: i32, proof_fd: i32) -> Vec<String> {
    vec![
        "install".into(),
        "--target".into(),
        format!("/dev/{disk}"),
        "--passphrase-fd".into(),
        passphrase_fd.to_string(),
        "--person-proof-fd".into(),
        proof_fd.to_string(),
    ]
}

/// The last reply line for an installer that exited with `code`, or was killed by `signal`.
pub fn exit_line(code: Option<i32>, signal: Option<i32>) -> String {
    match (code, signal) {
        (Some(c), _) => format!("exit {c}"),
        (None, Some(s)) => format!("exit signal {s}"),
        (None, None) => "exit unknown".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PROOF: &str = "osp1.acct_0123456789abcdef.1800000000.1800000060.00112233445566778899aabbccddeeff.ab12";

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
    fn parses_install() {
        assert_eq!(
            parse_line(&format!("install nvme0n1 {PROOF}\n")),
            Some(Request::Install { disk: "nvme0n1".into(), proof: PROOF.into() })
        );
        for bad in [
            format!("install /dev/nvme0n1 {PROOF}"),
            format!("install ../sda {PROOF}"),
            format!("install sda {PROOF} extra"),
            format!("install sda  {PROOF}"),
            "install sda v1.1800000060.abcd".to_string(),
            "install sda".to_string(),
            format!("install sda {}", PROOF.to_uppercase()),
            format!("install sda osp1.{}", "a".repeat(600)),
        ] {
            assert_eq!(parse_line(&bad), None, "{bad}");
        }
    }

    #[test]
    fn install_args_carry_fds_not_secrets() {
        assert_eq!(
            install_args("nvme0n1", 5, 6),
            ["install", "--target", "/dev/nvme0n1", "--passphrase-fd", "5", "--person-proof-fd", "6"]
        );
        assert_eq!(exit_line(Some(0), None), "exit 0");
        assert_eq!(exit_line(None, Some(9)), "exit signal 9");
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
        assert_eq!(answer(902, &format!("install sda {PROOF}")), ("denied", None));
    }
}
