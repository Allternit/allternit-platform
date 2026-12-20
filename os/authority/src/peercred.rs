//! Peer identity on the authority socket (CONTRACT.md 2.0: "Peer identity comes from
//! `SO_PEERCRED`, never from the message body").
//!
//! [`peer_uid`] reads the connecting process's uid from the kernel; every op has its own
//! allow-list below (step 162: SO_PEERCRED on every op). An unknown peer (no credentials) is
//! refused everywhere.
//!
//! | op | allowed peer uids |
//! |---|---|
//! | `check` (line and framed) | 0, 900, 902, 903, 904, and the authority's own uid |
//! | `account.list` / `account.create` / `account.verify` | 0, 903 |
//! | `admit` | 0 |
//! | `token.mint` | 0, 903 |
//! | `token.redeem` | 0, 902, 903, 904, and only the uid the token was minted for |
//! | `receipt` | 904, and only for a `source` starting `os.loops.` |
//! | `verify` | 0, 903, and the authority's own uid |
//!
//! The own-uid rows let a developer run the binary as themselves and still check; in the image
//! the authority is uid 900.

use std::os::unix::io::AsRawFd;
use std::os::unix::net::UnixStream;

/// uid of the desktop service (Electron main in OS host mode, PLAN D8).
pub const DESKTOP_UID: u32 = 903;

/// uid of the authority itself (README "Accounts").
pub const AUTHORITY_UID: u32 = 900;
/// uid of the text shell.
pub const SHELL_UID: u32 = 902;
/// uid of os/loops (heal, improve, learn).
pub const LOOPS_UID: u32 = 904;

/// The `reason` a refused call carries.
pub const PEER_NOT_ALLOWED: &str = "peer_not_allowed";

/// The uid this process runs as.
pub fn own_uid() -> u32 {
    // SAFETY: getuid has no preconditions.
    unsafe { libc::getuid() }
}

/// `check`, both protocols: the system services and the authority's own uid.
pub fn may_check(uid: Option<u32>, own: u32) -> bool {
    matches!(uid, Some(0 | AUTHORITY_UID | SHELL_UID | DESKTOP_UID | LOOPS_UID)) || uid == Some(own)
}

/// `token.mint`: the human session (desktop, where the passcode is typed) and root.
pub fn may_mint(uid: Option<u32>) -> bool {
    may_use_accounts(uid)
}

/// `token.redeem`: the services that act. The token's own `uid` is checked on top of this.
pub fn may_redeem(uid: Option<u32>) -> bool {
    matches!(uid, Some(0 | SHELL_UID | DESKTOP_UID | LOOPS_UID))
}

/// A uid a token may be minted for: the same set as [`may_redeem`].
pub fn redeemer_uid(uid: u32) -> bool {
    may_redeem(Some(uid))
}

/// `receipt`: os/loops only.
pub fn may_record(uid: Option<u32>) -> bool {
    uid == Some(LOOPS_UID)
}

/// `verify`: root, the desktop (allternit-api lists receipts) and the authority's own uid.
pub fn may_verify(uid: Option<u32>, own: u32) -> bool {
    matches!(uid, Some(0 | DESKTOP_UID)) || uid == Some(own)
}

/// True when a peer with this uid may call `account.*`. An unknown peer (no credentials) is refused.
/// Who may ask for an `admit` (D10): root only, i.e. allternit-install started by PID 1 through
/// init.sock. The desktop uid gets a bound proof from `account.verify` but can never redeem it.
pub fn may_admit(uid: Option<u32>) -> bool {
    uid == Some(0)
}

pub fn may_use_accounts(uid: Option<u32>) -> bool {
    matches!(uid, Some(0) | Some(DESKTOP_UID))
}

/// The uid of the process on the other end of `stream`, from the kernel. `None` when it can't be read.
#[cfg(any(target_os = "linux", target_os = "android"))]
pub fn peer_uid(stream: &UnixStream) -> Option<u32> {
    let mut cred = libc::ucred { pid: 0, uid: 0, gid: 0 };
    let mut len = std::mem::size_of::<libc::ucred>() as libc::socklen_t;
    // SAFETY: `cred` and `len` are valid for writes and sized for SO_PEERCRED's `struct ucred`.
    let rc = unsafe {
        libc::getsockopt(
            stream.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_PEERCRED,
            (&mut cred as *mut libc::ucred).cast(),
            &mut len,
        )
    };
    (rc == 0 && len as usize == std::mem::size_of::<libc::ucred>()).then_some(cred.uid)
}

/// BSD and macOS (developer machines): `getpeereid` gives the same uid.
#[cfg(any(target_os = "macos", target_os = "ios", target_os = "freebsd", target_os = "openbsd", target_os = "netbsd"))]
pub fn peer_uid(stream: &UnixStream) -> Option<u32> {
    let (mut uid, mut gid): (libc::uid_t, libc::gid_t) = (0, 0);
    // SAFETY: both out-pointers are valid for writes.
    let rc = unsafe { libc::getpeereid(stream.as_raw_fd(), &mut uid, &mut gid) };
    (rc == 0).then_some(uid)
}

/// Anywhere else the uid is unknown, so account calls are refused.
#[cfg(not(any(
    target_os = "linux",
    target_os = "android",
    target_os = "macos",
    target_os = "ios",
    target_os = "freebsd",
    target_os = "openbsd",
    target_os = "netbsd"
)))]
pub fn peer_uid(_stream: &UnixStream) -> Option<u32> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_desktop_and_root_may_use_accounts() {
        assert!(may_use_accounts(Some(0)));
        assert!(may_use_accounts(Some(DESKTOP_UID)));
        for other in [900, 901, 902, 1000, 65534] {
            assert!(!may_use_accounts(Some(other)), "uid {other}");
        }
        assert!(!may_use_accounts(None));
    }

    #[test]
    fn every_op_has_its_allow_list() {
        let own = 4242;
        for u in [0, 900, 902, 903, 904, own] {
            assert!(may_check(Some(u), own), "check {u}");
        }
        for u in [901, 1000, 65534] {
            assert!(!may_check(Some(u), own), "check {u}");
        }
        assert!(!may_check(None, own));
        assert!(may_mint(Some(903)) && may_mint(Some(0)));
        assert!(!may_mint(Some(902)) && !may_mint(Some(904)) && !may_mint(None));
        for u in [0, 902, 903, 904] {
            assert!(may_redeem(Some(u)), "redeem {u}");
        }
        assert!(!may_redeem(Some(900)) && !may_redeem(Some(901)) && !may_redeem(None));
        assert!(may_record(Some(904)));
        for u in [0, 903, 902, 900] {
            assert!(!may_record(Some(u)), "record {u}");
        }
        assert!(may_verify(Some(0), own) && may_verify(Some(903), own) && may_verify(Some(own), own));
        assert!(!may_verify(Some(904), own) && !may_verify(None, own));
        assert!(may_admit(Some(0)) && !may_admit(Some(903)));
    }

    #[test]
    fn reads_our_own_uid_over_a_socket_pair() {
        let (a, _b) = UnixStream::pair().unwrap();
        // SAFETY: getuid has no preconditions.
        let me = unsafe { libc::getuid() };
        assert_eq!(peer_uid(&a), Some(me));
    }
}
