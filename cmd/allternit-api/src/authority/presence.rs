//! User presence for Desktop approvals (CONTRACT.md section 12.3, G0 answer 3).
//!
//! On Desktop the model's shell runs as the same OS user as the window, so the D16 human proof
//! (the per-launch `desktop:<secret>`) says the request came through the app window, not that a
//! person was at the keyboard. Approving therefore also needs an OS user-presence check, which
//! Electron main runs before it forwards the call (`presence.ts`: Touch ID on macOS, Windows Hello
//! on Windows; refused where neither exists). Main then attaches:
//!
//! ```text
//! x-allternit-presence-proof: v1.<expires unix secs>.<hex HMAC-SHA256>
//! HMAC key  = the per-launch human-proof secret (stdin, shared by Electron main and this process only)
//! HMAC data = "allternit.presence.v1\n<request_id>\napprove\n<expires unix secs>"
//! ```
//!
//! The proof is bound to one approval request, lives at most [`MAX_TTL_SECS`], and the request
//! itself resolves once, so a proof cannot be reused. Deny needs no presence. Clerk-session
//! approvals (web, phone) keep their own auth and are not checked here.
//!
//! **Autonomy level changes (D2-15e).** `PUT /api/v1/kernel/autonomy` from the Desktop window gets
//! its own proof, minted by Electron main after a Touch ID / Windows Hello prompt that names the
//! new level. Same header, format, key and lifetime; a different domain and data, so an approval
//! proof never verifies as an autonomy proof and the other way round:
//!
//! ```text
//! HMAC data = "allternit.presence.autonomy.v1\n<METHOD>\n<path>\n<level>\n<expires unix secs>"
//! ```
//!
//! The proof is bound to the method, the route path and the level asked for, so a proof for
//! `ask_risky` cannot set `full`. See [`verify_autonomy`] and `autonomy.rs` (verified / absent /
//! refused).
//!
//! **AllternitOS host (PLAN-2026-12-19 D8, step 126).** With `ALLTERNIT_OS_HOST=1` there is no
//! Touch ID / Hello: Electron main asks for the device passcode instead and appends the in-image
//! authority's Ed25519 person proof, `<v1 proof>~<osp1 proof>` (see [`super::os_person`]). In OS
//! host both halves must verify (the osp1 half against `/run/allternit/authority.pub`; a missing
//! or malformed key file fails closed), so a proof without the passcode half is refused. Off OS
//! host a proof carrying an osp1 half is refused.

use super::os_person::{self, SEPARATOR};
use ed25519_dalek::VerifyingKey;
use hmac::{Hmac, Mac};
use sha2::Sha256;

pub const PRESENCE_PROOF_HEADER: &str = "x-allternit-presence-proof";
/// Electron main mints proofs for 60 s; anything claiming a longer life is refused.
pub const MAX_TTL_SECS: i64 = 120;
const DOMAIN: &str = "allternit.presence.v1";
/// Domain of an autonomy level change proof (D2-15e); never equal to [`DOMAIN`].
const AUTONOMY_DOMAIN: &str = "allternit.presence.autonomy.v1";

fn hmac_hex(secret: &str, data: &str) -> String {
    let mut mac = Hmac::<Sha256>::new_from_slice(secret.as_bytes()).expect("HMAC takes any key length");
    mac.update(data.as_bytes());
    hex::encode(mac.finalize().into_bytes())
}

fn mac_hex(secret: &str, request_id: &str, expires: i64) -> String {
    hmac_hex(secret, &format!("{DOMAIN}\n{request_id}\napprove\n{expires}"))
}

fn autonomy_mac_hex(secret: &str, method: &str, path: &str, level: &str, expires: i64) -> String {
    hmac_hex(secret, &format!("{AUTONOMY_DOMAIN}\n{method}\n{path}\n{level}\n{expires}"))
}

/// The `expires` of a well-formed `v1.<expires>.<mac>` proof that is live at `now` (not past, not
/// claiming more than [`MAX_TTL_SECS`]), with its mac. Anything else is `None`.
fn live_parts(proof: &str, now: i64) -> Option<(i64, &str)> {
    let mut parts = proof.trim().splitn(3, '.');
    let (Some("v1"), Some(exp), Some(mac)) = (parts.next(), parts.next(), parts.next()) else {
        return None;
    };
    let expires = exp.parse::<i64>().ok()?;
    if expires < now || expires > now + MAX_TTL_SECS {
        return None;
    }
    Some((expires, mac))
}

/// Whether the osp1 half of a presence proof is required, and the key that checks it.
pub enum OsMode {
    /// Not the AllternitOS image: a plain `v1.<expires>.<mac>` proof only.
    Off,
    /// AllternitOS image: `<v1 proof>~<osp1 proof>` with both halves valid. `None` = the
    /// authority's public key could not be read (every proof is refused).
    On(Option<VerifyingKey>),
}

/// The mode of this process: [`os_person::os_host`] decides, the key is read per check.
pub fn os_mode() -> OsMode {
    if os_person::os_host() {
        OsMode::On(os_person::read_public_key(os_person::AUTHORITY_PUB_PATH))
    } else {
        OsMode::Off
    }
}

/// The HMAC half of `proof` when the OS host rules allow checking it, else `None`.
fn os_gate<'a>(mode: &OsMode, proof: &'a str, now: i64) -> Option<&'a str> {
    let proof = proof.trim();
    let (hmac, person) = match proof.split_once(SEPARATOR) {
        Some((h, p)) => (h, Some(p)),
        None => (proof, None),
    };
    match (mode, person) {
        (OsMode::Off, None) => Some(hmac),
        (OsMode::On(Some(key)), Some(p)) => os_person::verify(p, key, now).map(|_| hmac),
        _ => None,
    }
}

/// The header value for `request_id` (Electron main computes the same thing; used by tests).
pub fn mint(secret: &str, request_id: &str, expires: i64) -> String {
    format!("v1.{expires}.{}", mac_hex(secret, request_id, expires))
}

/// True when `proof` is a live presence proof for approving `request_id` under `secret` (and, in
/// the AllternitOS image, carries a valid osp1 person proof).
pub fn verify(secret: &str, proof: &str, request_id: &str, now: i64) -> bool {
    verify_in(&os_mode(), secret, proof, request_id, now)
}

/// [`verify`] under an explicit [`OsMode`].
pub fn verify_in(mode: &OsMode, secret: &str, proof: &str, request_id: &str, now: i64) -> bool {
    let Some(proof) = os_gate(mode, proof, now) else {
        return false;
    };
    let Some((expires, mac)) = live_parts(proof, now) else {
        return false;
    };
    crate::auth::constant_time_eq(mac, &mac_hex(secret, request_id, expires))
}

/// The autonomy-change header value (Electron main computes the same thing; used by tests).
pub fn mint_autonomy(secret: &str, method: &str, path: &str, level: &str, expires: i64) -> String {
    format!("v1.{expires}.{}", autonomy_mac_hex(secret, method, path, level, expires))
}

/// True when `proof` is a live presence proof for `method` on `path` setting `level` under
/// `secret`. An approval proof (other domain) never passes. In the AllternitOS image the proof
/// must also carry a valid osp1 person proof.
pub fn verify_autonomy(secret: &str, proof: &str, method: &str, path: &str, level: &str, now: i64) -> bool {
    verify_autonomy_in(&os_mode(), secret, proof, method, path, level, now)
}

/// [`verify_autonomy`] under an explicit [`OsMode`].
pub fn verify_autonomy_in(mode: &OsMode, secret: &str, proof: &str, method: &str, path: &str, level: &str, now: i64) -> bool {
    let Some(proof) = os_gate(mode, proof, now) else {
        return false;
    };
    let Some((expires, mac)) = live_parts(proof, now) else {
        return false;
    };
    crate::auth::constant_time_eq(mac, &autonomy_mac_hex(secret, method, path, level, expires))
}

/// D10 install gate: in the AllternitOS image only, `<v1 HMAC>~<osp1>` where the HMAC half is
/// bound to `method` + `path` + `bound` (same MAC as [`verify_autonomy_in`]) and the osp1 half is
/// a person proof bound to the same `bound` value ([`os_person::verify_bound`]). Returns the osp1
/// half, which the caller hands on to os/authority (through PID 1) to be redeemed once.
pub fn verify_bound_person_in(mode: &OsMode, secret: &str, proof: &str, method: &str, path: &str, bound: &str, now: i64) -> Option<String> {
    let OsMode::On(Some(key)) = mode else {
        return None;
    };
    let (hmac, person) = proof.trim().split_once(SEPARATOR)?;
    os_person::verify_bound(person, key, now, bound)?;
    let (expires, mac) = live_parts(hmac, now)?;
    crate::auth::constant_time_eq(mac, &autonomy_mac_hex(secret, method, path, bound, expires)).then(|| person.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    const SECRET: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

    #[test]
    fn a_proof_is_bound_to_its_request_secret_and_time() {
        let now = 1_800_000_000;
        let proof = mint(SECRET, "apr_1", now + 60);
        assert!(verify(SECRET, &proof, "apr_1", now));
        assert!(!verify(SECRET, &proof, "apr_2", now), "other request");
        assert!(!verify("another-secret-of-enough-length-000000", &proof, "apr_1", now), "other launch");
        assert!(!verify(SECRET, &proof, "apr_1", now + 61), "expired");
        assert!(!verify(SECRET, &mint(SECRET, "apr_1", now + 3600), "apr_1", now), "too long-lived");
        assert!(!verify(SECRET, "", "apr_1", now));
        assert!(!verify(SECRET, "v1.notanumber.00", "apr_1", now));
    }

    #[test]
    fn matches_the_desktop_main_process_vector() {
        // Same vector as surfaces/allternit-desktop/src/main/presence.test.ts.
        assert_eq!(
            mint(SECRET, "apr_1", 1_800_000_060),
            "v1.1800000060.f92933da31497666592fd04d78854e07ae0cc0951d689671ae0ee62650baabcb"
        );
    }

    const AUTONOMY_PATH: &str = "/api/v1/kernel/autonomy";

    #[test]
    fn matches_the_desktop_autonomy_vector() {
        // Same vector as the D2-15e suite in surfaces/allternit-desktop/src/main/presence.test.ts
        // (platform #3791).
        let vector = "v1.1800000060.a233a2b1113c0f4dabd818eeba2e30bde2cb627d8e7775b33838aadef50365d6";
        assert_eq!(mint_autonomy(SECRET, "PUT", AUTONOMY_PATH, "full", 1_800_000_060), vector);
        assert!(verify_autonomy(SECRET, vector, "PUT", AUTONOMY_PATH, "full", 1_800_000_000));
    }

    #[test]
    fn an_autonomy_proof_is_bound_to_its_level_method_path_and_time() {
        let now = 1_800_000_000;
        let proof = mint_autonomy(SECRET, "PUT", AUTONOMY_PATH, "ask_risky", now + 60);
        assert!(verify_autonomy(SECRET, &proof, "PUT", AUTONOMY_PATH, "ask_risky", now));
        assert!(!verify_autonomy(SECRET, &proof, "PUT", AUTONOMY_PATH, "full", now), "other level");
        assert!(!verify_autonomy(SECRET, &proof, "PUT", AUTONOMY_PATH, "ask_first", now), "other level");
        assert!(!verify_autonomy(SECRET, &proof, "POST", AUTONOMY_PATH, "ask_risky", now), "other method");
        assert!(!verify_autonomy(SECRET, &proof, "PUT", "/api/v1/kernel/other", "ask_risky", now), "other path");
        assert!(!verify_autonomy("another-secret-of-enough-length-000000", &proof, "PUT", AUTONOMY_PATH, "ask_risky", now), "other launch");
        assert!(!verify_autonomy(SECRET, &proof, "PUT", AUTONOMY_PATH, "ask_risky", now + 61), "expired");
        let long = mint_autonomy(SECRET, "PUT", AUTONOMY_PATH, "ask_risky", now + 3600);
        assert!(!verify_autonomy(SECRET, &long, "PUT", AUTONOMY_PATH, "ask_risky", now), "too long-lived");
        assert!(!verify_autonomy(SECRET, "", "PUT", AUTONOMY_PATH, "ask_risky", now));
    }

    #[test]
    fn approval_and_autonomy_proofs_never_verify_as_each_other() {
        let now = 1_800_000_000;
        // An approval proof whose request id happens to look like a level does not set it.
        for id in ["full", "PUT", AUTONOMY_PATH] {
            let approval = mint(SECRET, id, now + 60);
            assert!(!verify_autonomy(SECRET, &approval, "PUT", AUTONOMY_PATH, "full", now), "{id}");
        }
        let autonomy = mint_autonomy(SECRET, "PUT", AUTONOMY_PATH, "full", now + 60);
        assert!(!verify(SECRET, &autonomy, "full", now));
        assert!(!verify(SECRET, &autonomy, "apr_1", now));
    }

    // ---- step 126: osp1 person proof in the AllternitOS host ----

    use crate::authority::os_person::tests::{key, mint as mint_osp1, NOW};

    #[test]
    fn os_host_needs_both_halves_and_off_host_refuses_an_osp1_half() {
        let sk = key(9);
        let on = OsMode::On(Some(sk.verifying_key()));
        let hmac = mint(SECRET, "apr_1", NOW + 60);
        let osp1 = mint_osp1(&sk, NOW, NOW + 60);
        let both = format!("{hmac}~{osp1}");
        assert!(verify_in(&on, SECRET, &both, "apr_1", NOW + 1), "good proof");
        assert!(!verify_in(&on, SECRET, &both, "apr_2", NOW + 1), "HMAC half still bound to the request");
        assert!(!verify_in(&on, SECRET, &hmac, "apr_1", NOW + 1), "no passcode half in OS host");
        assert!(!verify_in(&on, SECRET, &format!("{hmac}~{}", mint_osp1(&sk, NOW - 100, NOW - 40)), "apr_1", NOW), "expired osp1");
        assert!(!verify_in(&OsMode::On(Some(key(10).verifying_key())), SECRET, &both, "apr_1", NOW + 1), "wrong key");
        assert!(!verify_in(&OsMode::On(None), SECRET, &both, "apr_1", NOW + 1), "no authority.pub");
        assert!(!verify_in(&on, SECRET, &format!("{hmac}~osp1.garbage"), "apr_1", NOW + 1), "malformed");
        assert!(!verify_in(&OsMode::Off, SECRET, &both, "apr_1", NOW + 1), "osp1 half off OS host");
        assert!(verify_in(&OsMode::Off, SECRET, &hmac, "apr_1", NOW + 1), "today's Desktop proof");
    }

    #[test]
    fn os_host_machine_consent_proof_binds_the_value() {
        let sk = key(9);
        let on = OsMode::On(Some(sk.verifying_key()));
        let bound = "machine_control:consent:mach_1";
        let hmac = mint_autonomy(SECRET, "PUT", AUTONOMY_PATH, bound, NOW + 60);
        let both = format!("{hmac}~{}", mint_osp1(&sk, NOW, NOW + 60));
        assert!(verify_autonomy_in(&on, SECRET, &both, "PUT", AUTONOMY_PATH, bound, NOW));
        assert!(!verify_autonomy_in(&on, SECRET, &both, "PUT", AUTONOMY_PATH, "machine_control:revoke:mach_1", NOW));
        assert!(!verify_autonomy_in(&on, SECRET, &hmac, "PUT", AUTONOMY_PATH, bound, NOW));
    }
}
