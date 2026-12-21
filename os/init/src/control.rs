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
//!
//! Update verb (step 151a): allternit-api cannot write slots either, so PID 1 runs
//! allternit-update as root for it.
//!
//! ```text
//! request  one sendmsg: data "update <channel> <version> <osp1 person proof>\n"   (no fd)
//! reply    first line: ok | denied | unknown | busy | unsupported | failed <reason>
//!          after ok:   "log <updater stdout line>" per line, then "exit <code>" | "exit signal <n>"
//! ```
//!
//! `<channel>` is `[a-z0-9._-]{1,32}` and `<version>` the release's integer version (decimal
//! digits); the proof is bound to `os.update:<version>`. PID 1 hands the proof to the updater on
//! its own pipe (`--person-proof-fd`) and the updater asks os/authority to `admit` it before it
//! writes anything. An update and an install share one slot: only one root job at a time (`busy`).
//!
//! Heal verbs (step 158): the allternit-loops service (uid 904) asks PID 1 to act; it never
//! acts as root itself. Only uid 904 and root may send them (the desktop uid gets `denied`), and
//! the loops uid may send nothing else.
//!
//! ```text
//! heal-desktop-fallback\n   stop the `desktop` service (held: not restarted until reboot), then
//!                           start the manual `recovery-tui` service (the Gizzi TUI on its tty)
//!   reply: ok | already | nodesktop | notui | denied | unknown | failed <reason>
//! heal-clear-cache\n        run `allternit-loops clear-cache` as root (shared root-job slot)
//! pack-switch <a|b>\n       run `allternit-pack switch --slot <slot>` as root (shared slot, no
//!                           proof: it only re-activates a slot whose signed manifest was admitted
//!                           at install and whose signature and sizes `switch` checks again)
//!   reply (both): ok | busy | unsupported | denied | unknown | failed <reason>
//!   after ok:     "log <stdout line>" per line, then "exit <code>" | "exit signal <n>"
//! ```

/// Group that owns the socket and may connect: the desktop service's gid.
pub const DESKTOP_GID: u32 = 903;
/// The desktop service's uid, the only non-root peer allowed.
pub const DESKTOP_UID: u32 = 903;
/// uid (and gid) of the allternit-loops service (step 158). It also carries supplementary group
/// 903 so it can connect to init.sock and events.sock; the uid checks here are the real gate.
pub const LOOPS_UID: u32 = 904;
/// The loops binary; PID 1 runs its `clear-cache` subcommand as root for `heal-clear-cache`.
pub const LOOPS_BIN: &str = "/usr/lib/allternit/allternit-loops";
/// The service `heal-desktop-fallback` stops.
pub const DESKTOP_SERVICE: &str = "desktop";
/// The manual service `heal-desktop-fallback` starts (the Gizzi TUI on a tty).
pub const RECOVERY_SERVICE: &str = "recovery-tui";
/// The installer PID 1 runs for the install verb.
pub const INSTALL_BIN: &str = "/usr/bin/allternit-install";
/// The updater PID 1 runs for the update verb (it lives in the slot image).
pub const UPDATE_BIN: &str = "/usr/lib/allternit/allternit-update";
/// The model pack tool PID 1 runs for the pack verb (it lives in the slot image).
pub const PACK_BIN: &str = "/usr/lib/allternit/allternit-pack";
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
    /// Fetch release `version` of `channel` into the inactive slot (no fd).
    Update { channel: String, version: String, proof: String },
    /// Fetch and switch to the model pack with manifest `digest` (no fd).
    Pack { digest: String, proof: String, optional: bool, accept_gated: bool },
    /// Stop the running pack job (SIGTERM); the download resumes with a new `pack`.
    PackPause,
    /// Heal (step 158): stop the desktop service and start the recovery TUI.
    HealDesktopFallback,
    /// Heal: clear known cache paths (root job).
    HealClearCache,
    /// Heal: point the model pack registry back at `slot` (root job, no proof).
    PackSwitch { slot: String },
}

impl Request {
    /// Verbs only the loops service (and root) may send.
    pub fn is_heal(&self) -> bool {
        matches!(self, Request::HealDesktopFallback | Request::HealClearCache | Request::PackSwitch { .. })
    }
}

/// A manifest digest: 64 lowercase hex.
pub fn valid_digest(d: &str) -> bool {
    d.len() == 64 && d.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// A release channel name: `[a-z0-9._-]`, 1-32 bytes, not starting with `.` or `-`.
pub fn valid_channel(c: &str) -> bool {
    !c.is_empty()
        && c.len() <= 32
        && !c.starts_with(['.', '-'])
        && c.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'.' | b'_' | b'-'))
}

/// A release version: the monotonic integer, decimal digits only, at most 18.
pub fn valid_version(v: &str) -> bool {
    !v.is_empty() && v.len() <= 18 && v.bytes().all(|b| b.is_ascii_digit())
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
        "pack-pause" => return Some(Request::PackPause),
        "heal-desktop-fallback" => return Some(Request::HealDesktopFallback),
        "heal-clear-cache" => return Some(Request::HealClearCache),
        "pack-switch a" => return Some(Request::PackSwitch { slot: "a".into() }),
        "pack-switch b" => return Some(Request::PackSwitch { slot: "b".into() }),
        _ => {}
    }
    if let Some(rest) = line.strip_prefix("pack ") {
        let parts: Vec<&str> = rest.split(' ').collect();
        let (digest, proof, flags) = match parts.as_slice() {
            [d, p, flags @ ..] if flags.len() <= 2 => (*d, *p, flags),
            _ => return None,
        };
        if !valid_digest(digest) || !valid_proof(proof) {
            return None;
        }
        let (mut optional, mut accept_gated) = (false, false);
        for f in flags {
            match *f {
                "optional" if !optional => optional = true,
                "gated" if !accept_gated => accept_gated = true,
                _ => return None,
            }
        }
        return Some(Request::Pack { digest: digest.to_string(), proof: proof.to_string(), optional, accept_gated });
    }
    let mut it = line.split(' ');
    match (it.next(), it.next(), it.next(), it.next(), it.next()) {
        (Some("install"), Some(disk), Some(proof), None, None) if valid_disk(disk) && valid_proof(proof) => {
            Some(Request::Install { disk: disk.to_string(), proof: proof.to_string() })
        }
        (Some("update"), Some(channel), Some(version), Some(proof), None)
            if valid_channel(channel) && valid_version(version) && valid_proof(proof) =>
        {
            Some(Request::Update { channel: channel.to_string(), version: version.to_string(), proof: proof.to_string() })
        }
        _ => None,
    }
}

/// Whether the peer (SO_PEERCRED uid) may send any request: root, the desktop uid and the
/// loops uid. [`verb_allowed`] then decides per verb.
pub fn peer_allowed(uid: u32) -> bool {
    uid == 0 || uid == DESKTOP_UID || uid == LOOPS_UID
}

/// Per verb: heal verbs for root and the loops uid; every other verb for root and the desktop uid.
pub fn verb_allowed(uid: u32, r: &Request) -> bool {
    match uid {
        0 => true,
        LOOPS_UID => r.is_heal(),
        DESKTOP_UID => !r.is_heal(),
        _ => false,
    }
}

/// The reply line for a request line from a peer with `uid`. Returns the reply and the
/// action to take (only when the reply is `ok`). For `install` the caller still checks the
/// passphrase fd, the busy flag and the installer before it answers `ok` itself.
pub fn answer(uid: u32, line: &str) -> (&'static str, Option<Request>) {
    if !peer_allowed(uid) {
        return ("denied", None);
    }
    match parse_line(line) {
        Some(r) if verb_allowed(uid, &r) => ("ok", Some(r)),
        Some(_) => ("denied", None),
        None => ("unknown", None),
    }
}

/// `allternit-loops clear-cache` argv after the binary (PID 1 runs it as root).
pub fn clear_cache_args() -> Vec<String> {
    vec!["clear-cache".into()]
}

/// `allternit-pack switch` argv after the binary.
pub fn pack_switch_args(slot: &str) -> Vec<String> {
    vec!["switch".into(), "--slot".into(), slot.into()]
}

/// The console word for a recovery tty: `/dev/tty1` -> `tty1`, none -> `console`.
pub fn tty_word(tty: Option<&str>) -> &str {
    match tty {
        Some(t) => t.rsplit('/').next().filter(|w| !w.is_empty()).unwrap_or("console"),
        None => "console",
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

/// The updater's argv after the binary: the proof is a descriptor number, never the secret.
pub fn update_args(channel: &str, version: &str, proof_fd: i32) -> Vec<String> {
    vec![
        "--fetch".into(),
        channel.into(),
        "--expect-version".into(),
        version.into(),
        "--person-proof-fd".into(),
        proof_fd.to_string(),
    ]
}

/// The pack tool's argv after the binary: the proof is a descriptor number, never the secret.
pub fn pack_args(digest: &str, optional: bool, accept_gated: bool, proof_fd: i32) -> Vec<String> {
    let mut v: Vec<String> = vec!["install".into(), "--expect-digest".into(), digest.into(), "--person-proof-fd".into(), proof_fd.to_string()];
    if optional {
        v.push("--optional".into());
    }
    if accept_gated {
        v.push("--accept-gated".into());
    }
    v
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
    fn parses_update() {
        assert_eq!(
            parse_line(&format!("update stable 7 {PROOF}\n")),
            Some(Request::Update { channel: "stable".into(), version: "7".into(), proof: PROOF.into() })
        );
        for bad in [
            format!("update Stable 7 {PROOF}"),
            format!("update ../x 7 {PROOF}"),
            format!("update stable v7 {PROOF}"),
            format!("update stable 7.1 {PROOF}"),
            format!("update stable  7 {PROOF}"),
            format!("update stable 7 {PROOF} extra"),
            format!("update stable {PROOF}"),
            format!("update stable 1234567890123456789 {PROOF}"),
            "update stable 7 v1.1800000060.abcd".to_string(),
            "update stable 7".to_string(),
            format!("update -x 7 {PROOF}"),
        ] {
            assert_eq!(parse_line(&bad), None, "{bad}");
        }
        assert_eq!(answer(902, &format!("update stable 7 {PROOF}")), ("denied", None));
        assert_eq!(update_args("stable", "7", 5), ["--fetch", "stable", "--expect-version", "7", "--person-proof-fd", "5"]);
    }

    #[test]
    fn parses_pack_and_pause() {
        let d = "ab".repeat(32);
        let want = |optional, accept_gated| Some(Request::Pack { digest: d.clone(), proof: PROOF.into(), optional, accept_gated });
        assert_eq!(parse_line(&format!("pack {d} {PROOF}\n")), want(false, false));
        assert_eq!(parse_line(&format!("pack {d} {PROOF} optional")), want(true, false));
        assert_eq!(parse_line(&format!("pack {d} {PROOF} gated optional")), want(true, true));
        assert_eq!(parse_line("pack-pause\n"), Some(Request::PackPause));
        for bad in [
            format!("pack {} {PROOF}", "AB".repeat(32)),
            format!("pack {} {PROOF}", "ab".repeat(31)),
            format!("pack {d}"),
            format!("pack {d} {PROOF} extra"),
            format!("pack {d} {PROOF} optional optional"),
            format!("pack {d} {PROOF} optional gated gated"),
            format!("pack {d}  {PROOF}"),
            format!("pack {d} v1.1800000060.abcd"),
            "pack-pause now".to_string(),
            "pack".to_string(),
        ] {
            assert_eq!(parse_line(&bad), None, "{bad}");
        }
        assert_eq!(answer(902, "pack-pause"), ("denied", None));
        assert_eq!(answer(902, &format!("pack {d} {PROOF}")), ("denied", None));
        assert_eq!(pack_args(&d, false, false, 5), ["install", "--expect-digest", d.as_str(), "--person-proof-fd", "5"]);
        assert_eq!(pack_args(&d, true, true, 6)[5..], ["--optional", "--accept-gated"]);
    }

    #[test]
    fn peer_check() {
        assert!(peer_allowed(0));
        assert!(peer_allowed(903));
        assert!(peer_allowed(904));
        assert!(!peer_allowed(902));
        assert!(!peer_allowed(1000));
    }

    #[test]
    fn heal_verbs_only_for_loops_and_root() {
        assert_eq!(parse_line("heal-desktop-fallback\n"), Some(Request::HealDesktopFallback));
        assert_eq!(parse_line("heal-clear-cache"), Some(Request::HealClearCache));
        assert_eq!(parse_line("pack-switch a"), Some(Request::PackSwitch { slot: "a".into() }));
        assert_eq!(parse_line(" pack-switch b \r\n"), Some(Request::PackSwitch { slot: "b".into() }));
        for bad in ["pack-switch", "pack-switch c", "pack-switch ../a", "pack-switch a b", "pack-switch  a", "heal-desktop-fallback now", "heal"] {
            assert_eq!(parse_line(bad), None, "{bad}");
        }
        assert_eq!(answer(904, "heal-desktop-fallback"), ("ok", Some(Request::HealDesktopFallback)));
        assert_eq!(answer(0, "pack-switch a"), ("ok", Some(Request::PackSwitch { slot: "a".into() })));
        // The desktop uid may not drive heal; the loops uid may not power off or install.
        assert_eq!(answer(903, "heal-clear-cache"), ("denied", None));
        assert_eq!(answer(903, "pack-switch a"), ("denied", None));
        assert_eq!(answer(904, "reboot"), ("denied", None));
        assert_eq!(answer(904, &format!("install sda {PROOF}")), ("denied", None));
        assert_eq!(answer(904, "pack-pause"), ("denied", None));
        assert_eq!(answer(904, "halt"), ("unknown", None));
        assert_eq!(answer(902, "heal-clear-cache"), ("denied", None));
        assert_eq!(clear_cache_args(), ["clear-cache"]);
        assert_eq!(pack_switch_args("a"), ["switch", "--slot", "a"]);
        assert_eq!((tty_word(Some("/dev/tty1")), tty_word(None), tty_word(Some("/dev/"))), ("tty1", "console", "console"));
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
