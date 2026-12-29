//! Step 151a: os/authority admits a software update (D10), the same way it admits an install.
//!
//! PID 1 starts `allternit-update --fetch <channel> --expect-version <v> --person-proof-fd N`
//! from the init.sock `update` verb. Before anything is downloaded or written the updater asks
//! os/authority to `admit` the action `os.update:<v>` with the person proof on fd N: a proof from
//! `account.verify` with `"bound":"os.update:<v>"`, at most 60 s old, used once. Anything but an
//! ALLOW reply refuses the update (fail closed, also when the authority cannot be reached). The
//! authority writes its own signed receipt for every decision.

use serde_json::{json, Value};

/// The action the proof is bound to.
pub fn action(version: &str) -> String {
    format!("os.update:{version}")
}

/// A release version as the monotonic integer: `7` or `v7`.
pub fn parse_version(v: &str) -> Option<u64> {
    let digits = v.trim().strip_prefix('v').unwrap_or(v.trim());
    (!digits.is_empty() && digits.len() <= 18 && digits.bytes().all(|b| b.is_ascii_digit())).then(|| digits.parse().ok()).flatten()
}

/// `--expect-version` value: decimal digits only (it is part of the admitted action string).
pub fn valid_expect(v: &str) -> bool {
    !v.is_empty() && v.len() <= 18 && v.bytes().all(|b| b.is_ascii_digit())
}

/// The release being installed is exactly the version the person approved.
pub fn version_matches(release_version: &str, expect: &str) -> bool {
    matches!((parse_version(release_version), parse_version(expect)), (Some(a), Some(b)) if a == b)
}

/// The os/authority `admit` request for updating to `version`.
pub fn request(id: &str, version: &str, person_proof: &str) -> Value {
    json!({
        "v": 1, "id": id, "call": "admit",
        "caller": {"kind": "service", "principal": "allternit-update"},
        "body": {"action": action(version), "person_proof": person_proof}
    })
}

/// A person proof read from a descriptor: one `osp1.` line, at most 512 bytes, `[a-z0-9_.]` only.
pub fn parse_person_proof(buf: &[u8]) -> Result<String, String> {
    let p = buf.strip_suffix(b"\n").unwrap_or(buf);
    let p = p.strip_suffix(b"\r").unwrap_or(p);
    let ok = p.starts_with(b"osp1.")
        && p.len() <= 512
        && p.iter().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'_' || *b == b'.');
    if !ok {
        return Err("the person proof on --person-proof-fd is not an osp1 proof".into());
    }
    Ok(String::from_utf8_lossy(p).into_owned())
}

/// Only an `ok` reply for this request with decision exactly ALLOW admits the update.
pub fn admits(resp: &Value, id: &str) -> Result<(), String> {
    if resp["ok"] != json!(true) || resp["id"] != json!(id) {
        let msg = resp.pointer("/error/message").and_then(Value::as_str).unwrap_or("error reply");
        return Err(format!("authority refused the update: {msg}"));
    }
    match resp.pointer("/body/decision").and_then(Value::as_str) {
        Some("ALLOW") => Ok(()),
        Some(d) => {
            let why = resp.pointer("/body/reason").and_then(Value::as_str).unwrap_or("");
            Err(format!("authority decision {d} for os.update ({why}); the update needs a fresh device passcode proof for this version"))
        }
        None => Err("authority reply has no decision".into()),
    }
}

/// Ask os/authority to admit `os.update:<version>` with the proof on `fd`. Prints
/// `update: authority ALLOW action=...` on success.
#[cfg(unix)]
pub fn ask_authority(version: &str, fd: i32) -> Result<(), String> {
    use std::io::{Read, Write};
    use std::os::fd::FromRawFd;
    use std::os::unix::net::UnixStream;
    use std::time::Duration;
    if fd < 0 {
        return Err(format!("bad --person-proof-fd {fd}"));
    }
    // SAFETY: PID 1 handed us this descriptor for the proof; we own it from here.
    let f = unsafe { std::fs::File::from_raw_fd(fd) };
    let mut buf = Vec::new();
    f.take(1024).read_to_end(&mut buf).map_err(|e| format!("read person proof fd {fd}: {e}"))?;
    let proof = parse_person_proof(&buf)?;
    let sock = std::env::var("ALLTERNIT_AUTHORITY_SOCK").unwrap_or_else(|_| "/run/allternit/authority.sock".into());
    let id = format!("update-{}", std::process::id());
    let req = request(&id, version, &proof).to_string().into_bytes();
    let mut s = UnixStream::connect(&sock).map_err(|e| format!("authority {sock}: {e}; refusing"))?;
    s.set_read_timeout(Some(Duration::from_secs(30))).ok();
    s.write_all(&(req.len() as u32).to_be_bytes()).and_then(|_| s.write_all(&req)).map_err(|e| format!("authority write: {e}; refusing"))?;
    let mut len = [0u8; 4];
    s.read_exact(&mut len).map_err(|e| format!("authority read: {e}; refusing"))?;
    let n = u32::from_be_bytes(len) as usize;
    if n > 1 << 20 {
        return Err("authority frame too large; refusing".into());
    }
    let mut body = vec![0u8; n];
    s.read_exact(&mut body).map_err(|e| format!("authority read: {e}; refusing"))?;
    let resp: Value = serde_json::from_slice(&body).map_err(|e| format!("authority reply: {e}; refusing"))?;
    admits(&resp, &id)?;
    println!("update: authority ALLOW action={}", action(version));
    Ok(())
}

#[cfg(not(unix))]
pub fn ask_authority(_version: &str, _fd: i32) -> Result<(), String> {
    Err("admitting an update needs os/authority (Linux only)".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_request_binds_the_version() {
        let r = request("update-1", "7", "osp1.acct_0123456789abcdef.1.2.ab.cd");
        assert_eq!(r["call"], "admit");
        assert_eq!(r["body"]["action"], "os.update:7");
        assert_eq!(r["body"]["person_proof"], "osp1.acct_0123456789abcdef.1.2.ab.cd");
        assert_eq!(r["caller"]["principal"], "allternit-update");
    }

    #[test]
    fn only_allow_for_this_request_admits() {
        let ok = json!({"ok": true, "id": "u", "body": {"decision": "ALLOW", "reason": "admitted"}});
        assert!(admits(&ok, "u").is_ok());
        assert!(admits(&ok, "other").is_err(), "a reply for another request");
        let deny = json!({"ok": true, "id": "u", "body": {"decision": "DENY", "reason": "person_proof_used"}});
        assert!(admits(&deny, "u").unwrap_err().contains("person_proof_used"));
        let err = json!({"ok": false, "id": "u", "error": {"message": "kernel_unavailable"}});
        assert!(admits(&err, "u").unwrap_err().contains("kernel_unavailable"));
        assert!(admits(&json!({"ok": true, "id": "u", "body": {}}), "u").is_err(), "no decision");
        assert!(admits(&json!({"ok": true, "id": "u", "body": {"decision": "ask"}}), "u").is_err(), "not exactly ALLOW");
    }

    #[test]
    fn proofs_and_versions_are_strict() {
        assert_eq!(parse_person_proof(b"osp1.acct_01.1.2.ab.cd\n").unwrap(), "osp1.acct_01.1.2.ab.cd");
        for bad in [&b"v1.1.abcd"[..], b"osp1.UPPER", b"osp1.a b", b"", b"osp1.a\nosp1.b"] {
            assert!(parse_person_proof(bad).is_err(), "{bad:?}");
        }
        assert!(parse_person_proof(&[b'o', b's', b'p', b'1', b'.'].iter().chain([b'a'; 600].iter()).copied().collect::<Vec<u8>>()).is_err());
        assert!(valid_expect("7") && valid_expect("1800000000"));
        assert!(!valid_expect("") && !valid_expect("v7") && !valid_expect("7.1") && !valid_expect("-1") && !valid_expect(&"9".repeat(19)));
        assert_eq!(action("7"), "os.update:7");
    }

    #[test]
    fn the_release_must_be_the_approved_version() {
        assert!(version_matches("7", "7"));
        assert!(version_matches("v7", "7"), "a manifest may write v7");
        assert!(!version_matches("8", "7"), "a newer release than the person approved");
        assert!(!version_matches("7.1", "7"));
        assert!(!version_matches("", "7"));
    }
}
