//! AllternitOS device-account person proof (`osp1`, PLAN-2026-12-19 D8, step 126).
//!
//! In the AllternitOS image (`ALLTERNIT_OS_HOST=1`) there is no Touch ID or Windows Hello. The
//! in-image authority (`os/authority`, uid 900) checks the device passcode and returns a 60 s
//! Ed25519 person proof (schema: `spec/Contracts/os/v1/schemas/device-account.schema.json`,
//! `PersonProof`):
//!
//! ```text
//! osp1.<account_id>.<issued_at>.<expires_at>.<nonce>.<signature>
//! message   = "allternit.os.person.v1\n<account_id>\n<issued_at>\n<expires_at>\n<nonce>"
//! signature = Ed25519 (128 lowercase hex), checked with verify_strict
//! key       = /run/allternit/authority.pub (64 lowercase hex = the raw 32-byte key, newline)
//! ```
//!
//! Time rules (same order as [`super::presence`]'s `live_parts`): `issued_at <= now <=
//! expires_at`, `expires_at - issued_at <= 60`, `expires_at <= now + MAX_TTL_SECS (120)`.
//!
//! How it reaches the API: Electron main in OS host runs its presence check as "os_passcode" (the
//! person types the device passcode in the lock UI, main gets the proof from the authority socket)
//! and sends `x-allternit-presence-proof: <v1 HMAC proof>~<osp1 proof>`. The HMAC half stays
//! bound to the one request (approval id, or method + path + level / machine-consent value); the
//! osp1 half says a person unlocked a device account in the last 60 s. [`super::presence`] checks
//! both in OS host and refuses either half alone; off OS host any `~osp1` half is refused.
//!
//! **Bound proofs (D10).** For one irreversible system action the authority signs one more line,
//! `bound:<value>` (today only `os.install:<bare disk name>`), when `account.verify` is called with
//! `bound`. [`verify_bound`] checks such a proof; a bound proof never passes [`verify`] and a plain
//! proof never passes [`verify_bound`]. os/authority redeems it once (`admit`); this side only
//! checks it before handing it to PID 1.

use ed25519_dalek::{Signature, VerifyingKey};

/// The one OS host switch (PLAN D7), inherited from Electron main's environment.
pub const OS_HOST_ENV: &str = "ALLTERNIT_OS_HOST";
/// Where the authority writes its public key at start.
pub const AUTHORITY_PUB_PATH: &str = "/run/allternit/authority.pub";
/// Separates the HMAC half and the osp1 half inside the presence header.
pub const SEPARATOR: char = '~';
/// The authority mints 60 s proofs; anything claiming a longer life is refused.
pub const MAX_PROOF_LIFE_SECS: i64 = 60;
const TAG: &str = "osp1";
const DOMAIN: &str = "allternit.os.person.v1";

/// A verified osp1 proof.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OsPerson {
    pub account_id: String,
    pub issued_at: i64,
    pub expires_at: i64,
    pub nonce: String,
}

/// True when this process runs inside the AllternitOS image.
pub fn os_host() -> bool {
    std::env::var(OS_HOST_ENV).map(|v| v.trim() == "1").unwrap_or(false)
}

fn lower_hex(s: &str, len: usize) -> bool {
    s.len() == len && s.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn unix_secs(s: &str) -> Option<i64> {
    if s.is_empty() || s.len() > 18 || !s.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    s.parse().ok()
}

/// The authority's public key from the text of `authority.pub` (64 lowercase hex, optional
/// trailing newline). Anything else is `None`.
pub fn parse_public_key(text: &str) -> Option<VerifyingKey> {
    let t = text.trim_end_matches(['\n', '\r']);
    if !lower_hex(t, 64) {
        return None;
    }
    let bytes: [u8; 32] = hex::decode(t).ok()?.try_into().ok()?;
    VerifyingKey::from_bytes(&bytes).ok()
}

/// [`parse_public_key`] of the file at `path`; `None` when it is missing or malformed (fail closed).
pub fn read_public_key(path: &str) -> Option<VerifyingKey> {
    std::fs::read_to_string(path).ok().and_then(|t| parse_public_key(&t))
}

/// The signed message for these parts.
pub fn message(account_id: &str, issued_at: i64, expires_at: i64, nonce: &str) -> String {
    format!("{DOMAIN}\n{account_id}\n{issued_at}\n{expires_at}\n{nonce}")
}

/// The signed message of a proof bound to `bound` (os/authority `accounts::proof_message`).
pub fn message_bound(account_id: &str, issued_at: i64, expires_at: i64, nonce: &str, bound: &str) -> String {
    format!("{}\nbound:{bound}", message(account_id, issued_at, expires_at, nonce))
}

/// A bound value: 1-96 bytes of `[A-Za-z0-9_.:-]` (os/authority `accounts::valid_bound`).
pub fn valid_bound(b: &str) -> bool {
    !b.is_empty() && b.len() <= 96 && b.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'.' | b':' | b'-'))
}

/// The proof when `proof` is a well-formed osp1 string, live at `now` under the time rules, and
/// signed by `key` (verify_strict). Anything else is `None`.
pub fn verify(proof: &str, key: &VerifyingKey, now: i64) -> Option<OsPerson> {
    verify_with(proof, key, now, None)
}

/// [`verify`] for a proof bound to exactly `bound`.
pub fn verify_bound(proof: &str, key: &VerifyingKey, now: i64, bound: &str) -> Option<OsPerson> {
    if !valid_bound(bound) {
        return None;
    }
    verify_with(proof, key, now, Some(bound))
}

fn verify_with(proof: &str, key: &VerifyingKey, now: i64, bound: Option<&str>) -> Option<OsPerson> {
    let parts: Vec<&str> = proof.trim().split('.').collect();
    let [tag, account_id, issued, expires, nonce, sig] = parts.as_slice() else {
        return None;
    };
    if *tag != TAG {
        return None;
    }
    let acct_hex = account_id.strip_prefix("acct_")?;
    if !lower_hex(acct_hex, 16) || !lower_hex(nonce, 32) || !lower_hex(sig, 128) {
        return None;
    }
    let (issued_at, expires_at) = (unix_secs(issued)?, unix_secs(expires)?);
    if issued_at > now || now > expires_at {
        return None;
    }
    if expires_at - issued_at > MAX_PROOF_LIFE_SECS || expires_at > now + super::presence::MAX_TTL_SECS {
        return None;
    }
    let sig: [u8; 64] = hex::decode(sig).ok()?.try_into().ok()?;
    let msg = match bound {
        None => message(account_id, issued_at, expires_at, nonce),
        Some(b) => message_bound(account_id, issued_at, expires_at, nonce, b),
    };
    key.verify_strict(msg.as_bytes(), &Signature::from_bytes(&sig)).ok()?;
    Some(OsPerson { account_id: account_id.to_string(), issued_at, expires_at, nonce: nonce.to_string() })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use ed25519_dalek::{Signer, SigningKey};

    pub(crate) const NOW: i64 = 1_800_000_000;
    pub(crate) const ACCT: &str = "acct_0123456789abcdef";
    pub(crate) const NONCE: &str = "00112233445566778899aabbccddeeff";

    pub(crate) fn key(seed: u8) -> SigningKey {
        SigningKey::from_bytes(&[seed; 32])
    }

    /// An osp1 string the way os/authority mints it.
    pub(crate) fn mint(sk: &SigningKey, issued_at: i64, expires_at: i64) -> String {
        let sig = sk.sign(message(ACCT, issued_at, expires_at, NONCE).as_bytes());
        format!("{TAG}.{ACCT}.{issued_at}.{expires_at}.{NONCE}.{}", hex::encode(sig.to_bytes()))
    }

    /// A bound osp1 string the way os/authority mints it for `account.verify` with `bound`.
    pub(crate) fn mint_bound(sk: &SigningKey, issued_at: i64, expires_at: i64, bound: &str) -> String {
        let sig = sk.sign(message_bound(ACCT, issued_at, expires_at, NONCE, bound).as_bytes());
        format!("{TAG}.{ACCT}.{issued_at}.{expires_at}.{NONCE}.{}", hex::encode(sig.to_bytes()))
    }

    #[test]
    fn a_bound_proof_verifies_only_for_its_value() {
        let sk = key(7);
        let vk = sk.verifying_key();
        let b = mint_bound(&sk, NOW, NOW + 60, "os.install:nvme0n1");
        assert!(verify_bound(&b, &vk, NOW + 1, "os.install:nvme0n1").is_some());
        assert!(verify_bound(&b, &vk, NOW + 1, "os.install:sdb").is_none());
        assert!(verify(&b, &vk, NOW + 1).is_none(), "bound is not plain");
        assert!(verify_bound(&mint(&sk, NOW, NOW + 60), &vk, NOW + 1, "os.install:nvme0n1").is_none(), "plain is not bound");
        assert!(verify_bound(&b, &vk, NOW + 61, "os.install:nvme0n1").is_none(), "expired");
    }

    #[test]
    fn a_good_proof_verifies_and_names_its_account() {
        let sk = key(7);
        let p = verify(&mint(&sk, NOW, NOW + 60), &sk.verifying_key(), NOW + 10).expect("good proof");
        assert_eq!(p, OsPerson { account_id: ACCT.into(), issued_at: NOW, expires_at: NOW + 60, nonce: NONCE.into() });
        // The pub file text the authority writes.
        let text = format!("{}\n", hex::encode(sk.verifying_key().to_bytes()));
        assert_eq!(parse_public_key(&text), Some(sk.verifying_key()));
    }

    #[test]
    fn expired_not_yet_valid_and_too_long_lived_are_refused() {
        let sk = key(7);
        let vk = sk.verifying_key();
        assert!(verify(&mint(&sk, NOW, NOW + 60), &vk, NOW + 61).is_none(), "expired");
        assert!(verify(&mint(&sk, NOW + 5, NOW + 60), &vk, NOW).is_none(), "issued in the future");
        assert!(verify(&mint(&sk, NOW, NOW + 61), &vk, NOW).is_none(), "life over 60 s");
        assert!(verify(&mint(&sk, NOW + 100, NOW + 130), &vk, NOW + 5).is_none(), "not yet live");
    }

    #[test]
    fn a_proof_from_another_key_is_refused() {
        let proof = mint(&key(7), NOW, NOW + 60);
        assert!(verify(&proof, &key(8).verifying_key(), NOW).is_none());
    }

    #[test]
    fn malformed_proofs_and_keys_are_refused() {
        let sk = key(7);
        let vk = sk.verifying_key();
        let good = mint(&sk, NOW, NOW + 60);
        let bad = [
            String::new(),
            good.replacen("osp1", "osp2", 1),
            good.replacen("acct_", "acct-", 1),
            good.replacen(ACCT, "acct_0123456789ABCDEF", 1),
            good.replacen(NONCE, "0011", 1),
            format!("{good}.extra"),
            good.rsplit_once('.').unwrap().0.to_string(),
            good.replacen(&NOW.to_string(), "+1800000000", 1),
            // Tampered account id: the signature no longer matches.
            good.replacen(ACCT, "acct_fedcba9876543210", 1),
        ];
        for p in &bad {
            assert!(verify(p, &vk, NOW).is_none(), "{p}");
        }
        assert!(parse_public_key("").is_none());
        assert!(parse_public_key(&"AB".repeat(32)).is_none(), "uppercase");
        assert!(parse_public_key(&"ab".repeat(31)).is_none(), "short");
        assert!(read_public_key("/nonexistent/authority.pub").is_none());
    }
}
