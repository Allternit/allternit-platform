//! Device accounts (PLAN-2026-12-19 D8): an argon2id passcode per account on the LUKS state
//! partition, and a short-lived Ed25519 person proof for a correct passcode.
//!
//! Files, all owned by the authority uid (900):
//!  * `<state>/accounts`     JSON `{"v":1,"accounts":[{account_id,name,passcode_hash,created_at}]}`,
//!                           0600. `passcode_hash` is an argon2id PHC string with a random salt.
//!  * `<state>/signing.key`  the Ed25519 seed, 64 hex chars, 0600, made on first start.
//!  * `/run/allternit/authority.pub` (written by main) the public key, 64 hex chars.
//!
//! Person proof (spec/Contracts/os/v1/schemas/device-account.schema.json, `PersonProof`):
//!
//! ```text
//! osp1.<account_id>.<issued_at>.<expires_at>.<nonce: 32 hex>.<signature: 128 hex>
//! signed message = "allternit.os.person.v1\n<account_id>\n<issued_at>\n<expires_at>\n<nonce>"
//! ```
//!
//! A proof for one system action (D10, `os.install:<disk>`) is *bound*: `account.verify` with a
//! `bound` value signs one more line, so it never verifies as a plain proof or for another value:
//!
//! ```text
//! signed message = "allternit.os.person.v1\n<account_id>\n<issued_at>\n<expires_at>\n<nonce>\nbound:<bound>"
//! ```
//!
//! The proof string has the same six fields; the verifier supplies the bound value it expects.
//!
//! It lives [`PROOF_TTL_SECS`]. Wrong passcodes back off per account ([`backoff_secs`]), kept in
//! memory, so the proof can't be reached by guessing. Everything here takes `now` as an argument
//! so it tests without a clock or a socket.

use crate::peercred;
use crate::receipts::Ledger;
use argon2::password_hash::{PasswordHash, PasswordHasher, PasswordVerifier, SaltString};
use argon2::{Algorithm, Argon2, Params, Version};
use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};
use serde_json::{json, Map, Value};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

/// A person proof is good for this long after it is issued.
pub const PROOF_TTL_SECS: u64 = 60;
/// Version tag, the first `.`-separated field of a proof.
pub const PROOF_VERSION: &str = "osp1";
/// Domain of the signed message; never equal to a presence-proof domain.
pub const PROOF_DOMAIN: &str = "allternit.os.person.v1";
/// Passcode length in bytes.
pub const PASSCODE_MIN: usize = 4;
pub const PASSCODE_MAX: usize = 256;
/// Display name length in characters.
pub const NAME_MAX: usize = 64;
/// Longest bound value (`os.install:<disk>`).
pub const BOUND_MAX: usize = 96;
/// Longest wait between two guesses for one account.
pub const BACKOFF_CAP_SECS: u64 = 900;

const ACCOUNTS_FILE: &str = "accounts";
const KEY_FILE: &str = "signing.key";

/// Seconds an account stays locked after its `fails`-th wrong passcode in a row: two free typos,
/// then 2, 4, 8 ... seconds, capped at [`BACKOFF_CAP_SECS`].
pub fn backoff_secs(fails: u32) -> u64 {
    if fails < 3 {
        return 0;
    }
    (1u64 << (fails - 2).min(16)).min(BACKOFF_CAP_SECS)
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn unhex(s: &str) -> Option<Vec<u8>> {
    if s.len() % 2 != 0 || !s.bytes().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).ok()).collect()
}

/// Kernel randomness. The authority never runs without it, so a failure is an error, not a fallback.
pub fn random<const N: usize>() -> std::io::Result<[u8; N]> {
    let mut buf = [0u8; N];
    std::fs::File::open("/dev/urandom")?.read_exact(&mut buf)?;
    Ok(buf)
}

/// `ed25519:<first 8 bytes of the public key, hex>`.
pub fn key_id(vk: &VerifyingKey) -> String {
    format!("ed25519:{}", hex(&vk.to_bytes()[..8]))
}

/// What a valid proof says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Claims {
    pub account_id: String,
    pub issued_at: u64,
    pub expires_at: u64,
    pub nonce: String,
}

fn proof_message(account_id: &str, issued_at: u64, expires_at: u64, nonce: &str, bound: Option<&str>) -> String {
    match bound {
        None => format!("{PROOF_DOMAIN}\n{account_id}\n{issued_at}\n{expires_at}\n{nonce}"),
        Some(b) => format!("{PROOF_DOMAIN}\n{account_id}\n{issued_at}\n{expires_at}\n{nonce}\nbound:{b}"),
    }
}

/// A bound value: 1-[`BOUND_MAX`] bytes of `[A-Za-z0-9_.:-]` (no newline, so it cannot forge lines).
pub fn valid_bound(b: &str) -> bool {
    !b.is_empty() && b.len() <= BOUND_MAX && b.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'.' | b':' | b'-'))
}

fn valid_account_id(id: &str) -> bool {
    id.len() == 21 && id.starts_with("acct_") && id[5..].bytes().all(|c| matches!(c, b'0'..=b'9' | b'a'..=b'f'))
}

/// Sign a proof for `account_id`, issued `now`, expiring [`PROOF_TTL_SECS`] later.
pub fn mint_proof(key: &SigningKey, account_id: &str, now: u64, nonce: [u8; 16]) -> (String, Claims) {
    mint_bound_proof(key, account_id, now, nonce, None)
}

/// [`mint_proof`], bound to `bound` when given (the caller checked [`valid_bound`]).
pub fn mint_bound_proof(key: &SigningKey, account_id: &str, now: u64, nonce: [u8; 16], bound: Option<&str>) -> (String, Claims) {
    let claims = Claims {
        account_id: account_id.to_string(),
        issued_at: now,
        expires_at: now + PROOF_TTL_SECS,
        nonce: hex(&nonce),
    };
    let msg = proof_message(&claims.account_id, claims.issued_at, claims.expires_at, &claims.nonce, bound);
    let sig = key.sign(msg.as_bytes());
    let proof = format!(
        "{PROOF_VERSION}.{}.{}.{}.{}.{}",
        claims.account_id,
        claims.issued_at,
        claims.expires_at,
        claims.nonce,
        hex(&sig.to_bytes())
    );
    (proof, claims)
}

/// The claims of `proof` when it is well formed, signed by `vk`, issued at or before `now`, not
/// past its expiry and not claiming a life longer than [`PROOF_TTL_SECS`]. Anything else is `None`.
pub fn verify_proof(vk: &VerifyingKey, proof: &str, now: u64) -> Option<Claims> {
    verify_bound_proof(vk, proof, now, None)
}

/// [`verify_proof`] for a proof bound to `bound` (`None` = a plain proof). A bound proof never
/// verifies as plain, nor for any other bound value, and the other way round.
pub fn verify_bound_proof(vk: &VerifyingKey, proof: &str, now: u64, bound: Option<&str>) -> Option<Claims> {
    if bound.is_some_and(|b| !valid_bound(b)) {
        return None;
    }
    let parts: Vec<&str> = proof.trim().split('.').collect();
    let [ver, account_id, issued, expires, nonce, sig] = parts.as_slice() else {
        return None;
    };
    if *ver != PROOF_VERSION || !valid_account_id(account_id) || nonce.len() != 32 || unhex(nonce).is_none() {
        return None;
    }
    let issued_at: u64 = issued.parse().ok()?;
    let expires_at: u64 = expires.parse().ok()?;
    if issued_at > now || now > expires_at || expires_at <= issued_at || expires_at - issued_at > PROOF_TTL_SECS {
        return None;
    }
    let sig: [u8; 64] = unhex(sig)?.try_into().ok()?;
    let msg = proof_message(account_id, issued_at, expires_at, nonce, bound);
    vk.verify_strict(msg.as_bytes(), &Signature::from_bytes(&sig)).ok()?;
    Some(Claims { account_id: account_id.to_string(), issued_at, expires_at, nonce: nonce.to_string() })
}

#[derive(Clone, Debug)]
pub struct Account {
    pub id: String,
    pub name: String,
    pub passcode_hash: String,
    pub created_at: u64,
}

/// The answer to an account call: ALLOW with result fields, or DENY with a reason.
#[derive(Debug, PartialEq)]
pub enum Outcome {
    Allow(Map<String, Value>),
    Deny { reason: &'static str, retry_after_secs: Option<u64> },
}

impl Outcome {
    fn deny(reason: &'static str) -> Self {
        Outcome::Deny { reason, retry_after_secs: None }
    }

    /// The frame body: `{"decision":"ALLOW",...}` or `{"decision":"DENY","reason":..}`.
    pub fn into_body(self) -> Map<String, Value> {
        match self {
            Outcome::Allow(mut m) => {
                m.insert("decision".into(), "ALLOW".into());
                m
            }
            Outcome::Deny { reason, retry_after_secs } => {
                let mut m = Map::new();
                m.insert("decision".into(), "DENY".into());
                m.insert("reason".into(), reason.into());
                if let Some(s) = retry_after_secs {
                    m.insert("retry_after_secs".into(), s.into());
                }
                m
            }
        }
    }
}

/// An account call that could not be judged: bad input (`bad_request`) or the state partition
/// failed (`kernel_unavailable`, fail closed).
#[derive(Debug, PartialEq)]
pub enum OpError {
    BadRequest(String),
    Storage(String),
}

#[derive(Default)]
struct Fails {
    count: u32,
    locked_until: u64,
}

pub struct Accounts {
    /// `None` keeps everything in memory (tests).
    dir: Option<PathBuf>,
    params: Params,
    key: SigningKey,
    accounts: Vec<Account>,
    fails: HashMap<String, Fails>,
    /// Receipts of `admit` decisions and the used-nonce set (D10).
    ledger: Ledger,
}

/// The system actions `admit` serves: installing onto a whole disk (`os.install:<disk>`),
/// writing a software update into the inactive slot (`os.update:<version>`) and installing a
/// signed model pack into the inactive model slot (`os.pack.install:<manifest sha256>`, step 154).
pub const INSTALL_ACTION_PREFIX: &str = "os.install:";
pub const UPDATE_ACTION_PREFIX: &str = "os.update:";
pub const PACK_ACTION_PREFIX: &str = "os.pack.install:";

/// `os.install:<disk>` with a bare kernel disk name (`nvme0n1`, never `/dev/...`) or
/// `os.update:<version>` with the release's integer version (decimal digits, at most 18, no
/// sign and no `v`) or `os.pack.install:<digest>` with the pack manifest's SHA-256 (64 lowercase
/// hex): the same forms allternit-api binds and allternit-install / allternit-update /
/// allternit-pack send.
pub fn admissible_action(action: &str) -> bool {
    if let Some(d) = action.strip_prefix(PACK_ACTION_PREFIX) {
        return d.len() == 64 && d.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
    }
    if let Some(v) = action.strip_prefix(UPDATE_ACTION_PREFIX) {
        return !v.is_empty() && v.len() <= 18 && v.bytes().all(|b| b.is_ascii_digit());
    }
    action.strip_prefix(INSTALL_ACTION_PREFIX).is_some_and(|d| {
        !d.is_empty() && d.len() <= 64 && d.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    })
}

fn write_private(path: &Path, data: &[u8]) -> std::io::Result<()> {
    let tmp = path.with_extension("tmp");
    let _ = std::fs::remove_file(&tmp);
    let mut f = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&tmp)?;
    f.write_all(data)?;
    f.sync_all()?;
    drop(f);
    std::fs::rename(&tmp, path)?;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))
}

fn load_key(path: &Path) -> std::io::Result<SigningKey> {
    let bad = || std::io::Error::new(std::io::ErrorKind::InvalidData, "signing.key is not 64 hex chars");
    match std::fs::read_to_string(path) {
        Ok(s) => {
            let seed: [u8; 32] = unhex(s.trim()).ok_or_else(bad)?.try_into().map_err(|_| bad())?;
            Ok(SigningKey::from_bytes(&seed))
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            let seed = random::<32>()?;
            write_private(path, format!("{}\n", hex(&seed)).as_bytes())?;
            Ok(SigningKey::from_bytes(&seed))
        }
        Err(e) => Err(e),
    }
}

fn load_accounts(path: &Path) -> std::io::Result<Vec<Account>> {
    let raw = match std::fs::read_to_string(path) {
        Ok(s) => s,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e),
    };
    let bad = |m: &str| std::io::Error::new(std::io::ErrorKind::InvalidData, format!("accounts: {m}"));
    let v: Value = serde_json::from_str(&raw).map_err(|_| bad("not json"))?;
    let rows = v.get("accounts").and_then(Value::as_array).ok_or_else(|| bad("no accounts array"))?;
    rows.iter()
        .map(|r| {
            let s = |k: &str| r.get(k).and_then(Value::as_str).map(str::to_string).ok_or_else(|| bad(k));
            Ok(Account {
                id: s("account_id")?,
                name: s("name")?,
                passcode_hash: s("passcode_hash")?,
                created_at: r.get("created_at").and_then(Value::as_u64).ok_or_else(|| bad("created_at"))?,
            })
        })
        .collect()
}

impl Accounts {
    /// Open (or start) the store in `dir`: made 0700 if missing, signing key made on first start.
    pub fn open(dir: &Path, params: Params) -> std::io::Result<Self> {
        std::fs::create_dir_all(dir)?;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
        let key = load_key(&dir.join(KEY_FILE))?;
        let accounts = load_accounts(&dir.join(ACCOUNTS_FILE))?;
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
        let ledger = Ledger::open(dir, now, &key.verifying_key())?;
        Ok(Self { dir: Some(dir.to_path_buf()), params, key, accounts, fails: HashMap::new(), ledger })
    }

    /// A store with no files (tests).
    #[cfg(test)]
    pub fn in_memory(key: SigningKey, params: Params) -> Self {
        Self { dir: None, params, key, accounts: Vec::new(), fails: HashMap::new(), ledger: Ledger::memory() }
    }

    pub fn verifying_key(&self) -> VerifyingKey {
        self.key.verifying_key()
    }

    /// The signing key, the receipt ledger and the accounts, for the token and receipt calls
    /// (tokens.rs). Same key, same ledger and same used-nonce set as `admit`.
    pub(crate) fn parts(&mut self) -> (&SigningKey, &mut Ledger, &[Account]) {
        (&self.key, &mut self.ledger, &self.accounts)
    }

    fn save(&self) -> Result<(), OpError> {
        let Some(dir) = &self.dir else { return Ok(()) };
        let rows: Vec<Value> = self
            .accounts
            .iter()
            .map(|a| {
                json!({"account_id": a.id, "name": a.name, "passcode_hash": a.passcode_hash,
                       "created_at": a.created_at})
            })
            .collect();
        let doc = json!({"v": 1, "accounts": rows});
        write_private(&dir.join(ACCOUNTS_FILE), format!("{doc}\n").as_bytes())
            .map_err(|e| OpError::Storage(format!("cannot write accounts: {e}")))
    }

    /// `account.list`: ids and names only, never a hash.
    pub fn list(&self) -> Outcome {
        let rows: Vec<Value> = self
            .accounts
            .iter()
            .map(|a| json!({"account_id": a.id, "name": a.name, "created_at": a.created_at}))
            .collect();
        let mut m = Map::new();
        m.insert("accounts".into(), rows.into());
        Outcome::Allow(m)
    }

    /// `account.create`: the first account needs nothing; any later one needs a live person proof
    /// from an existing account.
    pub fn create(&mut self, name: &str, passcode: &str, person_proof: Option<&str>, now: u64) -> Result<Outcome, OpError> {
        let name = name.trim();
        if name.is_empty() || name.chars().count() > NAME_MAX || name.chars().any(char::is_control) {
            return Err(OpError::BadRequest(format!("name must be 1-{NAME_MAX} characters, no control characters")));
        }
        if passcode.len() < PASSCODE_MIN || passcode.len() > PASSCODE_MAX {
            return Err(OpError::BadRequest(format!("passcode must be {PASSCODE_MIN}-{PASSCODE_MAX} bytes")));
        }
        if !self.accounts.is_empty() {
            let Some(proof) = person_proof else {
                return Ok(Outcome::deny("person_proof_required"));
            };
            let known = verify_proof(&self.verifying_key(), proof, now)
                .is_some_and(|c| self.accounts.iter().any(|a| a.id == c.account_id));
            if !known {
                return Ok(Outcome::deny("person_proof_invalid"));
            }
        }
        let storage = |e: std::io::Error| OpError::Storage(e.to_string());
        let salt = SaltString::encode_b64(&random::<16>().map_err(storage)?)
            .map_err(|e| OpError::Storage(format!("salt: {e}")))?;
        let argon = Argon2::new(Algorithm::Argon2id, Version::V0x13, self.params.clone());
        let passcode_hash = argon
            .hash_password(passcode.as_bytes(), &salt)
            .map_err(|e| OpError::Storage(format!("argon2: {e}")))?
            .to_string();
        let id = loop {
            let id = format!("acct_{}", hex(&random::<8>().map_err(storage)?));
            if !self.accounts.iter().any(|a| a.id == id) {
                break id;
            }
        };
        self.accounts.push(Account { id: id.clone(), name: name.to_string(), passcode_hash, created_at: now });
        if let Err(e) = self.save() {
            self.accounts.pop();
            return Err(e);
        }
        let mut m = Map::new();
        m.insert("account_id".into(), id.into());
        m.insert("name".into(), name.into());
        m.insert("created_at".into(), now.into());
        Ok(Outcome::Allow(m))
    }

    /// `account.verify`: a correct passcode returns a person proof; a wrong one counts toward the
    /// account's backoff. While locked, the passcode is not even checked.
    pub fn verify(&mut self, account_id: &str, passcode: &str, now: u64) -> Result<Outcome, OpError> {
        self.verify_for(account_id, passcode, None, now)
    }

    /// `account.verify` with an optional `bound` value: the proof is then bound to it (D10:
    /// `os.install:<disk>`), good only for that one action.
    pub fn verify_for(&mut self, account_id: &str, passcode: &str, bound: Option<&str>, now: u64) -> Result<Outcome, OpError> {
        if bound.is_some_and(|b| !valid_bound(b)) {
            return Err(OpError::BadRequest(format!("bound must be 1-{BOUND_MAX} characters of A-Z a-z 0-9 _ . : -")));
        }
        let Some(account) = self.accounts.iter().find(|a| a.id == account_id) else {
            return Ok(Outcome::deny("unknown_account"));
        };
        if let Some(f) = self.fails.get(account_id) {
            if now < f.locked_until {
                return Ok(Outcome::Deny { reason: "backoff", retry_after_secs: Some(f.locked_until - now) });
            }
        }
        let hash = PasswordHash::new(&account.passcode_hash)
            .map_err(|e| OpError::Storage(format!("stored hash for {account_id}: {e}")))?;
        if Argon2::default().verify_password(passcode.as_bytes(), &hash).is_err() {
            let f = self.fails.entry(account_id.to_string()).or_default();
            f.count = f.count.saturating_add(1);
            let wait = backoff_secs(f.count);
            f.locked_until = now + wait;
            return Ok(Outcome::Deny { reason: "wrong_passcode", retry_after_secs: (wait > 0).then_some(wait) });
        }
        self.fails.remove(account_id);
        let nonce = random::<16>().map_err(|e| OpError::Storage(e.to_string()))?;
        let (proof, claims) = mint_bound_proof(&self.key, account_id, now, nonce, bound);
        let mut m = Map::new();
        m.insert("account_id".into(), claims.account_id.clone().into());
        let mut pp = json!({"proof": proof, "account_id": claims.account_id, "issued_at": claims.issued_at,
                            "expires_at": claims.expires_at, "nonce": claims.nonce,
                            "key_id": key_id(&self.verifying_key())});
        if let Some(b) = bound {
            pp["bound"] = b.into();
        }
        m.insert("person_proof".into(), pp);
        Ok(Outcome::Allow(m))
    }

    /// The decision on one `admit`, before any receipt: (decision, reason, verified claims).
    fn judge_admit(&mut self, action: &str, proof: Option<&str>, peer: Option<u32>, now: u64) -> (&'static str, &'static str, Option<Claims>) {
        if !peercred::may_admit(peer) {
            return ("DENY", peercred::PEER_NOT_ALLOWED, None);
        }
        if !admissible_action(action) {
            return ("DENY", "action_not_admissible", None);
        }
        let Some(proof) = proof.map(str::trim).filter(|p| !p.is_empty()) else {
            return ("DENY", "person_proof_required", None);
        };
        // Fresh (at most PROOF_TTL_SECS old, not expired), signed by this authority, bound to
        // exactly this action.
        let Some(c) = verify_bound_proof(&self.verifying_key(), proof, now, Some(action)) else {
            return ("DENY", "person_proof_invalid", None);
        };
        if !self.accounts.iter().any(|a| a.id == c.account_id) {
            return ("DENY", "unknown_account", Some(c));
        }
        if self.ledger.is_used(&c.nonce, now) {
            return ("DENY", "person_proof_used", Some(c));
        }
        ("ALLOW", "admitted", Some(c))
    }

    /// `admit` (D10): an irreversible system action (`os.install:<disk>`) is admitted only for a
    /// fresh, single-use person proof bound to exactly that action, asked by root (allternit-install
    /// run by PID 1). Every ALLOW and DENY is a signed receipt first; when the receipt cannot be
    /// written nothing is admitted (`Storage`, kernel_unavailable).
    pub fn admit(&mut self, action: &str, proof: Option<&str>, peer: Option<u32>, now: u64) -> Result<Map<String, Value>, OpError> {
        let (decision, reason, claims) = self.judge_admit(action, proof, peer, now);
        let mut rec = Map::new();
        rec.insert("call".into(), "admit".into());
        rec.insert("action".into(), action.chars().take(128).collect::<String>().into());
        rec.insert("decision".into(), decision.into());
        rec.insert("reason".into(), reason.into());
        rec.insert("peer".into(), peer.map_or(Value::Null, Value::from));
        if let Some(c) = &claims {
            rec.insert("account_id".into(), c.account_id.clone().into());
            rec.insert("nonce".into(), c.nonce.clone().into());
            rec.insert("expires_at".into(), c.expires_at.into());
        }
        let receipt_id = self.ledger.append(&self.key, rec, now)?;
        let mut m = Map::new();
        m.insert("decision".into(), decision.into());
        m.insert("reason".into(), reason.into());
        m.insert("receipt_id".into(), receipt_id.into());
        if let (true, Some(c)) = (decision == "ALLOW", &claims) {
            self.ledger.mark_used(&c.nonce, c.expires_at);
            m.insert("account_id".into(), c.account_id.clone().into());
        }
        Ok(m)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) const NOW: u64 = 1_800_000_000;

    /// Smallest legal argon2 cost, so the tests stay fast in debug builds.
    pub(crate) fn store() -> Accounts {
        Accounts::in_memory(SigningKey::from_bytes(&[7u8; 32]), Params::new(8, 1, 1, None).unwrap())
    }

    pub(crate) fn first(s: &mut Accounts) -> String {
        match s.create("Eoj", "2468", None, NOW).unwrap() {
            Outcome::Allow(m) => m["account_id"].as_str().unwrap().to_string(),
            other => panic!("{other:?}"),
        }
    }

    fn proof_of(o: Outcome) -> String {
        match o {
            Outcome::Allow(m) => m["person_proof"]["proof"].as_str().unwrap().to_string(),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn verify_ok_returns_a_proof_that_verifies() {
        let mut s = store();
        let id = first(&mut s);
        let proof = proof_of(s.verify(&id, "2468", NOW).unwrap());
        let c = verify_proof(&s.verifying_key(), &proof, NOW).expect("valid proof");
        assert_eq!((c.account_id.as_str(), c.issued_at, c.expires_at), (id.as_str(), NOW, NOW + 60));
        let other = SigningKey::from_bytes(&[8u8; 32]).verifying_key();
        assert!(verify_proof(&other, &proof, NOW).is_none(), "other key");
        let tampered = proof.replacen(&id, "acct_0000000000000000", 1);
        assert!(verify_proof(&s.verifying_key(), &tampered, NOW).is_none(), "other account");
    }

    #[test]
    fn wrong_passcode_is_denied_without_a_proof() {
        let mut s = store();
        let id = first(&mut s);
        let o = s.verify(&id, "1357", NOW).unwrap();
        assert_eq!(o, Outcome::Deny { reason: "wrong_passcode", retry_after_secs: None });
        assert_eq!(s.verify("acct_ffffffffffffffff", "2468", NOW).unwrap(), Outcome::deny("unknown_account"));
    }

    #[test]
    fn proof_expires_after_60_seconds_and_rejects_a_stretched_life() {
        let key = SigningKey::from_bytes(&[7u8; 32]);
        let vk = key.verifying_key();
        let (proof, _) = mint_proof(&key, "acct_0123456789abcdef", NOW, [1u8; 16]);
        assert!(verify_proof(&vk, &proof, NOW + 60).is_some(), "valid through expires_at");
        assert!(verify_proof(&vk, &proof, NOW + 61).is_none(), "expired");
        assert!(verify_proof(&vk, &proof, NOW - 1).is_none(), "issued in the future");
        // Re-signing a longer life with the real key is still refused by the TTL check.
        let msg = proof_message("acct_0123456789abcdef", NOW, NOW + 3600, &hex(&[1u8; 16]), None);
        let long = format!(
            "osp1.acct_0123456789abcdef.{NOW}.{}.{}.{}",
            NOW + 3600,
            hex(&[1u8; 16]),
            hex(&key.sign(msg.as_bytes()).to_bytes())
        );
        assert!(verify_proof(&vk, &long, NOW + 10).is_none(), "longer than 60 s");
        assert!(verify_proof(&vk, "", NOW).is_none());
        assert!(verify_proof(&vk, "osp1.acct_0123456789abcdef.x.y.z.w", NOW).is_none());
    }

    #[test]
    fn a_bound_proof_verifies_only_for_its_value() {
        let mut s = store();
        let id = first(&mut s);
        let vk = s.verifying_key();
        let bound = proof_of(s.verify_for(&id, "2468", Some("os.install:nvme0n1"), NOW).unwrap());
        assert!(verify_bound_proof(&vk, &bound, NOW, Some("os.install:nvme0n1")).is_some());
        assert!(verify_bound_proof(&vk, &bound, NOW, Some("os.install:sdb")).is_none(), "other disk");
        assert!(verify_proof(&vk, &bound, NOW).is_none(), "a bound proof is not a plain proof");
        let plain = proof_of(s.verify(&id, "2468", NOW).unwrap());
        assert!(verify_bound_proof(&vk, &plain, NOW, Some("os.install:nvme0n1")).is_none(), "a plain proof is not bound");
        assert!(matches!(s.verify_for(&id, "2468", Some("os.install:a\nb"), NOW), Err(OpError::BadRequest(_))));
    }

    #[test]
    fn admit_needs_root_a_fresh_bound_proof_and_uses_it_once() {
        let mut s = store();
        let id = first(&mut s);
        let act = "os.install:nvme0n1";
        let p = proof_of(s.verify_for(&id, "2468", Some(act), NOW).unwrap());
        let d = |m: Map<String, Value>| (m["decision"].as_str().unwrap().to_string(), m["reason"].as_str().unwrap().to_string());
        assert_eq!(d(s.admit(act, Some(&p), Some(903), NOW + 1).unwrap()), ("DENY".into(), "peer_not_allowed".into()));
        assert_eq!(d(s.admit(act, None, Some(0), NOW + 1).unwrap()), ("DENY".into(), "person_proof_required".into()));
        assert_eq!(d(s.admit("os.install:/dev/nvme0n1", Some(&p), Some(0), NOW + 1).unwrap()).1, "action_not_admissible");
        assert_eq!(d(s.admit("os.update:a", Some(&p), Some(0), NOW + 1).unwrap()).1, "action_not_admissible");
        assert_eq!(d(s.admit("os.update:v7", Some(&p), Some(0), NOW + 1).unwrap()).1, "action_not_admissible");
        assert_eq!(d(s.admit("os.update:", Some(&p), Some(0), NOW + 1).unwrap()).1, "action_not_admissible");
        assert_eq!(d(s.admit("os.install:sdb", Some(&p), Some(0), NOW + 1).unwrap()).1, "person_proof_invalid", "other disk");
        assert_eq!(d(s.admit(act, Some(&p), Some(0), NOW + 61).unwrap()).1, "person_proof_invalid", "older than 60 s");
        let plain = proof_of(s.verify(&id, "2468", NOW).unwrap());
        assert_eq!(d(s.admit(act, Some(&plain), Some(0), NOW + 1).unwrap()).1, "person_proof_invalid", "unbound proof");
        let ok = s.admit(act, Some(&p), Some(0), NOW + 2).unwrap();
        assert_eq!(d(ok.clone()), ("ALLOW".into(), "admitted".into()));
        assert_eq!(ok["account_id"], id.as_str());
        assert_eq!(d(s.admit(act, Some(&p), Some(0), NOW + 3).unwrap()).1, "person_proof_used", "single use");
        // Every decision above left a receipt, refusals included.
        assert_eq!(s.ledger.lines.len(), 11);
        assert!(s.ledger.lines.iter().all(|l| l["receipt_id"].as_str().is_some_and(|r| r.starts_with("osr_"))));
        assert_eq!(s.ledger.lines.iter().filter(|l| l["decision"] == "ALLOW").count(), 1);
    }

    #[test]
    fn admit_serves_os_update_for_its_version_only() {
        assert!(admissible_action("os.update:7"));
        assert!(admissible_action("os.update:1800000000"));
        for bad in ["os.update:", "os.update:v7", "os.update:7.1", "os.update:-1", "os.update:1234567890123456789", "os.update:7\n"] {
            assert!(!admissible_action(bad), "{bad:?}");
        }
        let mut s = store();
        let id = first(&mut s);
        let p = proof_of(s.verify_for(&id, "2468", Some("os.update:7"), NOW).unwrap());
        let d = |m: Map<String, Value>| (m["decision"].as_str().unwrap().to_string(), m["reason"].as_str().unwrap().to_string());
        assert_eq!(d(s.admit("os.update:8", Some(&p), Some(903), NOW + 1).unwrap()).1, "peer_not_allowed");
        assert_eq!(d(s.admit("os.update:8", Some(&p), Some(0), NOW + 1).unwrap()).1, "person_proof_invalid", "another version");
        assert_eq!(d(s.admit("os.install:nvme0n1", Some(&p), Some(0), NOW + 1).unwrap()).1, "person_proof_invalid", "an update proof never installs");
        assert_eq!(d(s.admit("os.update:7", Some(&p), Some(0), NOW + 2).unwrap()), ("ALLOW".into(), "admitted".into()));
        assert_eq!(d(s.admit("os.update:7", Some(&p), Some(0), NOW + 3).unwrap()).1, "person_proof_used");
    }

    #[test]
    fn admit_serves_os_pack_install_for_its_manifest_only() {
        let d = "ab".repeat(32);
        let act = format!("os.pack.install:{d}");
        assert!(act.len() <= BOUND_MAX && valid_bound(&act));
        assert!(admissible_action(&act));
        for bad in [
            "os.pack.install:".to_string(),
            format!("os.pack.install:{}", "AB".repeat(32)),
            format!("os.pack.install:{}", "ab".repeat(31)),
            format!("os.pack.install:{d}0"),
            format!("os.pack.install:{d}\n"),
            format!("os.pack.install:{}", "zz".repeat(32)),
        ] {
            assert!(!admissible_action(&bad), "{bad:?}");
        }
        let mut s = store();
        let id = first(&mut s);
        let p = proof_of(s.verify_for(&id, "2468", Some(act.as_str()), NOW).unwrap());
        let d2 = |m: Map<String, Value>| (m["decision"].as_str().unwrap().to_string(), m["reason"].as_str().unwrap().to_string());
        let other = format!("os.pack.install:{}", "cd".repeat(32));
        assert_eq!(d2(s.admit(&act, Some(&p), Some(903), NOW + 1).unwrap()).1, "peer_not_allowed");
        assert_eq!(d2(s.admit(&other, Some(&p), Some(0), NOW + 1).unwrap()).1, "person_proof_invalid", "another manifest");
        assert_eq!(d2(s.admit("os.update:7", Some(&p), Some(0), NOW + 1).unwrap()).1, "person_proof_invalid", "a pack proof never updates");
        assert_eq!(d2(s.admit(&act, Some(&p), Some(0), NOW + 2).unwrap()), ("ALLOW".into(), "admitted".into()));
        assert_eq!(d2(s.admit(&act, Some(&p), Some(0), NOW + 3).unwrap()).1, "person_proof_used");
    }

    #[test]
    fn backoff_grows_locks_without_checking_and_resets_on_success() {
        assert_eq!([1, 2, 3, 4, 5, 12, 40].map(backoff_secs), [0, 0, 2, 4, 8, 900, 900]);
        let mut s = store();
        let id = first(&mut s);
        for _ in 0..2 {
            assert!(matches!(s.verify(&id, "0000", NOW).unwrap(), Outcome::Deny { reason: "wrong_passcode", .. }));
        }
        assert_eq!(
            s.verify(&id, "0000", NOW).unwrap(),
            Outcome::Deny { reason: "wrong_passcode", retry_after_secs: Some(2) }
        );
        // Locked: even the right passcode is refused until the wait is over.
        assert_eq!(s.verify(&id, "2468", NOW + 1).unwrap(), Outcome::Deny { reason: "backoff", retry_after_secs: Some(1) });
        assert!(matches!(s.verify(&id, "2468", NOW + 2).unwrap(), Outcome::Allow(_)));
        // Success cleared the count: the next typo is free again.
        assert_eq!(s.verify(&id, "0000", NOW + 3).unwrap(), Outcome::Deny { reason: "wrong_passcode", retry_after_secs: None });
    }

    #[test]
    fn second_account_needs_a_live_person_proof_from_an_existing_account() {
        let mut s = store();
        let id = first(&mut s);
        assert_eq!(s.create("Guest", "9999", None, NOW).unwrap(), Outcome::deny("person_proof_required"));
        let proof = proof_of(s.verify(&id, "2468", NOW).unwrap());
        assert_eq!(s.create("Guest", "9999", Some(&proof), NOW + 61).unwrap(), Outcome::deny("person_proof_invalid"));
        let foreign = mint_proof(&SigningKey::from_bytes(&[8u8; 32]), &id, NOW, [2u8; 16]).0;
        assert_eq!(s.create("Guest", "9999", Some(&foreign), NOW).unwrap(), Outcome::deny("person_proof_invalid"));
        assert!(matches!(s.create("Guest", "9999", Some(&proof), NOW + 5).unwrap(), Outcome::Allow(_)));
        assert!(matches!(s.create("x", "12", None, NOW), Err(OpError::BadRequest(_))));
    }
}
