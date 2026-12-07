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

/// The header value for `request_id` (Electron main computes the same thing; used by tests).
pub fn mint(secret: &str, request_id: &str, expires: i64) -> String {
    format!("v1.{expires}.{}", mac_hex(secret, request_id, expires))
}

/// True when `proof` is a live presence proof for approving `request_id` under `secret`.
pub fn verify(secret: &str, proof: &str, request_id: &str, now: i64) -> bool {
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
/// `secret`. An approval proof (other domain) never passes.
pub fn verify_autonomy(secret: &str, proof: &str, method: &str, path: &str, level: &str, now: i64) -> bool {
    let Some((expires, mac)) = live_parts(proof, now) else {
        return false;
    };
    crate::auth::constant_time_eq(mac, &autonomy_mac_hex(secret, method, path, level, expires))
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
}
