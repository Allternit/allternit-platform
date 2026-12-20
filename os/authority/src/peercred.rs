//! Peer identity on the authority socket (CONTRACT.md 2.0: "Peer identity comes from
//! `SO_PEERCRED`, never from the message body").
//!
//! [`peer_uid`] reads the connecting process's uid from the kernel. [`may_use_accounts`] is the
//! allow-list for the device account calls (PLAN D8): only the desktop service (uid 903) and root
//! may create or verify a device passcode. `check` stays open to every local caller, as before.

use std::os::unix::io::AsRawFd;
use std::os::unix::net::UnixStream;

/// uid of the desktop service (Electron main in OS host mode, PLAN D8).
pub const DESKTOP_UID: u32 = 903;

/// The `reason` a refused account call carries.
pub const PEER_NOT_ALLOWED: &str = "peer_not_allowed";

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
    fn reads_our_own_uid_over_a_socket_pair() {
        let (a, _b) = UnixStream::pair().unwrap();
        // SAFETY: getuid has no preconditions.
        let me = unsafe { libc::getuid() };
        assert_eq!(peer_uid(&a), Some(me));
    }
}
