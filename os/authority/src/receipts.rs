//! The authority's own receipts (PLAN-2026-12-19 D10): one signed, chained line per decision,
//! ALLOW or DENY, on the state partition. Calls that write here: `admit`, `token.mint`,
//! `token.redeem` (tokens.rs) and `receipt` (os/loops' heal/improve/learn records, uid 904 only).
//!
//! `<state>/receipts` (0600, authority uid), JSON lines:
//!
//! ```text
//! {"v":1,"seq":<n>,"at":<unix secs>,"prev":"<sig of line n-1, or 128 zeros>",
//!  "call":"admit"|"token.mint"|"token.redeem"|"receipt","decision":"ALLOW"|"DENY","reason":..,
//!  "peer":<uid|null>, ...call fields...,
//!  "receipt_id":"osr_<first 32 hex of sig>","sig":"<128 hex>"}
//! signed message = "allternit.os.receipt.v1\n" + the JSON of the line without receipt_id and sig
//! ```
//!
//! The chain: each line signs the previous line's signature (`prev`), and Ed25519 signatures are
//! deterministic over the whole line, so a removed, reordered or edited line breaks every check
//! after it. [`verify_chain`] walks the file and reports the first bad line; [`Ledger::open`]
//! runs it and refuses to open (so nothing more is appended) when the chain is broken
//! (CONTRACT.md 5.3: a kernel refuses to extend a chain that fails verification).
//!
//! Lines hold only strings, integers, booleans and null (no floats), so re-serialising a parsed
//! line (serde_json, sorted keys, compact) gives back exactly the signed bytes.
//!
//! State read back at open, so a restart cannot make a used credential good again:
//!  * nonces of person proofs that were admitted or spent on a token and are not expired yet;
//!  * every token id that was redeemed (`token.redeem` ALLOW), kept forever (a clock moved back
//!    cannot revive a spent token).
//!
//! allternit-api lists these read-only (a later step); nothing here reads the file except
//! [`Ledger::open`] and [`Ledger::raw`] (the `verify` call).

use crate::accounts::{hex, OpError};
use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};
use serde_json::{Map, Value};
use std::collections::{HashMap, HashSet};
use std::io::Write;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

pub const RECEIPTS_FILE: &str = "receipts";
/// Domain of the signed message; never equal to a person-proof domain.
pub const RECEIPT_DOMAIN: &str = "allternit.os.receipt.v1";
const GENESIS_PREV: &str = "00000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000";

pub struct Ledger {
    /// `None` keeps receipts in memory only (tests).
    path: Option<PathBuf>,
    seq: u64,
    prev: String,
    /// Nonces of admitted proofs -> their expiry.
    used: HashMap<String, u64>,
    /// Ids of redeemed approval tokens (single use), for the life of the ledger.
    spent: HashSet<String>,
    #[cfg(test)]
    pub lines: Vec<Value>,
}

impl Ledger {
    pub fn memory() -> Self {
        Self {
            path: None,
            seq: 0,
            prev: GENESIS_PREV.into(),
            used: HashMap::new(),
            spent: HashSet::new(),
            #[cfg(test)]
            lines: Vec::new(),
        }
    }

    /// Open `<dir>/receipts`: verify the whole chain under `vk`, then read the chain head, the
    /// still-live used nonces and the spent token ids. A broken chain or a line that is not JSON
    /// is an error (fail closed: the authority then serves no accounts, admissions or tokens).
    pub fn open(dir: &Path, now: u64, vk: &VerifyingKey) -> std::io::Result<Self> {
        let path = dir.join(RECEIPTS_FILE);
        let mut l = Self { path: Some(path.clone()), ..Self::memory() };
        let raw = match std::fs::read_to_string(&path) {
            Ok(s) => s,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(l),
            Err(e) => return Err(e),
        };
        if let Err(bad) = verify_chain(vk, &raw) {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!("receipts: chain broken at line {} ({}); refusing to extend it", bad.line, bad.reason),
            ));
        }
        for line in raw.lines().filter(|s| !s.trim().is_empty()) {
            let v: Value = serde_json::from_str(line)
                .map_err(|_| std::io::Error::new(std::io::ErrorKind::InvalidData, "receipts: a line is not json"))?;
            l.seq = v.get("seq").and_then(Value::as_u64).unwrap_or(l.seq);
            if let Some(sig) = v.get("sig").and_then(Value::as_str) {
                l.prev = sig.to_string();
            }
            let allowed = v.get("decision").and_then(Value::as_str) == Some("ALLOW");
            if let (true, Some(n), Some(exp)) = (allowed, v.get("nonce").and_then(Value::as_str), v.get("expires_at").and_then(Value::as_u64)) {
                if exp >= now {
                    l.used.insert(n.to_string(), exp);
                }
            }
            let redeemed = allowed && v.get("call").and_then(Value::as_str) == Some("token.redeem");
            if let (true, Some(t)) = (redeemed, v.get("token_id").and_then(Value::as_str)) {
                l.spent.insert(t.to_string());
            }
        }
        Ok(l)
    }

    /// True when this approval token was already redeemed.
    pub fn is_spent(&self, token_id: &str) -> bool {
        self.spent.contains(token_id)
    }

    /// Remember a redeemed token (after its ALLOW receipt is on disk).
    pub fn mark_spent(&mut self, token_id: &str) {
        self.spent.insert(token_id.to_string());
    }

    /// The ledger as written, for `verify`. In memory (tests) it is the lines appended so far.
    pub fn raw(&self) -> std::io::Result<String> {
        match &self.path {
            Some(p) => match std::fs::read_to_string(p) {
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
                r => r,
            },
            #[cfg(test)]
            None => Ok(self.lines.iter().map(|v| format!("{v}\n")).collect()),
            #[cfg(not(test))]
            None => Ok(String::new()),
        }
    }

    /// True when a proof with this nonce was already admitted (and could still be live).
    pub fn is_used(&mut self, nonce: &str, now: u64) -> bool {
        self.used.retain(|_, exp| *exp >= now);
        self.used.contains_key(nonce)
    }

    /// Remember an admitted proof's nonce until it expires.
    pub fn mark_used(&mut self, nonce: &str, expires_at: u64) {
        self.used.insert(nonce.to_string(), expires_at);
    }

    /// Sign and append one receipt; its `receipt_id`. Written and synced before the caller acts;
    /// on any error nothing is admitted (the caller fails closed).
    pub fn append(&mut self, key: &SigningKey, mut rec: Map<String, Value>, now: u64) -> Result<String, OpError> {
        let seq = self.seq + 1;
        rec.insert("v".into(), 1.into());
        rec.insert("seq".into(), seq.into());
        rec.insert("at".into(), now.into());
        rec.insert("prev".into(), self.prev.clone().into());
        let body = Value::Object(rec.clone()).to_string();
        let sig = hex(&key.sign(format!("{RECEIPT_DOMAIN}\n{body}").as_bytes()).to_bytes());
        let receipt_id = format!("osr_{}", &sig[..32]);
        rec.insert("receipt_id".into(), receipt_id.clone().into());
        rec.insert("sig".into(), sig.clone().into());
        let line = format!("{}\n", Value::Object(rec.clone()));
        if let Some(path) = &self.path {
            let storage = |e: std::io::Error| OpError::Storage(format!("cannot write receipts: {e}"));
            let mut f = std::fs::OpenOptions::new().create(true).append(true).mode(0o600).open(path).map_err(storage)?;
            f.write_all(line.as_bytes()).map_err(storage)?;
            f.sync_data().map_err(storage)?;
            let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
        }
        #[cfg(test)]
        self.lines.push(Value::Object(rec));
        self.seq = seq;
        self.prev = sig;
        Ok(receipt_id)
    }
}

/// The first line of a ledger that fails [`verify_chain`]: its 1-based line number in the file,
/// its `seq` when it had one, and why.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BadLine {
    pub line: usize,
    pub seq: Option<u64>,
    pub reason: &'static str,
}

/// Walk a ledger: every line must be JSON, carry `seq` = previous + 1 (from 1), `prev` = the
/// previous line's `sig` (128 zeros for the first), `receipt_id` = `osr_` + the first 32 hex of
/// its `sig`, and a `sig` that verifies under `vk` over the line without `receipt_id` and `sig`.
/// Blank lines are skipped. The count of good lines, or the first bad one.
pub fn verify_chain(vk: &VerifyingKey, raw: &str) -> Result<u64, BadLine> {
    let mut seq = 0u64;
    let mut prev = GENESIS_PREV.to_string();
    for (i, text) in raw.lines().enumerate() {
        if text.trim().is_empty() {
            continue;
        }
        let line = i + 1;
        let bad = |s: Option<u64>, reason| Err(BadLine { line, seq: s, reason });
        let Ok(Value::Object(mut m)) = serde_json::from_str::<Value>(text) else {
            return bad(None, "not_json");
        };
        let this = m.get("seq").and_then(Value::as_u64);
        let sig_hex = match m.remove("sig") {
            Some(Value::String(s)) if s.len() == 128 && s.bytes().all(|b| b.is_ascii_hexdigit()) => s,
            _ => return bad(this, "no_signature"),
        };
        if m.remove("receipt_id").and_then(|v| v.as_str().map(str::to_string)) != Some(format!("osr_{}", &sig_hex[..32])) {
            return bad(this, "receipt_id_mismatch");
        }
        if this != Some(seq + 1) {
            return bad(this, "seq_gap");
        }
        if m.get("prev").and_then(Value::as_str) != Some(prev.as_str()) {
            return bad(this, "chain_broken");
        }
        let sig: [u8; 64] = match (0..64).map(|j| u8::from_str_radix(&sig_hex[j * 2..j * 2 + 2], 16)).collect::<Result<Vec<_>, _>>() {
            Ok(b) => b.try_into().unwrap_or([0u8; 64]),
            Err(_) => return bad(this, "no_signature"),
        };
        let msg = format!("{RECEIPT_DOMAIN}\n{}", Value::Object(m));
        if vk.verify_strict(msg.as_bytes(), &Signature::from_bytes(&sig)).is_err() {
            return bad(this, "bad_signature");
        }
        seq += 1;
        prev = sig_hex;
    }
    Ok(seq)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ed25519_dalek::{Signature, VerifyingKey};

    fn verify_line(vk: &VerifyingKey, line: &Value) -> bool {
        let mut m = line.as_object().unwrap().clone();
        let sig = m.remove("sig").unwrap();
        m.remove("receipt_id");
        let sig: [u8; 64] = (0..64).map(|i| u8::from_str_radix(&sig.as_str().unwrap()[i * 2..i * 2 + 2], 16).unwrap()).collect::<Vec<_>>().try_into().unwrap();
        let msg = format!("{RECEIPT_DOMAIN}\n{}", Value::Object(m));
        vk.verify_strict(msg.as_bytes(), &Signature::from_bytes(&sig)).is_ok()
    }

    #[test]
    fn lines_are_signed_and_chained_and_used_nonces_survive_a_reopen() {
        let dir = std::env::temp_dir().join(format!("osr-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let key = SigningKey::from_bytes(&[3u8; 32]);
        let vk = key.verifying_key();
        let mut l = Ledger::open(&dir, 100, &vk).unwrap();
        let mut a = Map::new();
        a.insert("decision".into(), "ALLOW".into());
        a.insert("nonce".into(), "n1".into());
        a.insert("expires_at".into(), 160.into());
        let id1 = l.append(&key, a, 100).unwrap();
        let mut d = Map::new();
        d.insert("decision".into(), "DENY".into());
        l.append(&key, d, 101).unwrap();
        assert!(id1.starts_with("osr_") && id1.len() == 36);
        let raw = std::fs::read_to_string(dir.join(RECEIPTS_FILE)).unwrap();
        let lines: Vec<Value> = raw.lines().map(|s| serde_json::from_str(s).unwrap()).collect();
        assert_eq!(lines.len(), 2);
        assert!(lines.iter().all(|x| verify_line(&key.verifying_key(), x)));
        assert_eq!(lines[1]["prev"], lines[0]["sig"], "chained");
        assert_eq!(lines[0]["prev"].as_str().unwrap(), GENESIS_PREV);
        // Reopened before the proof expires: the nonce is still used; after: forgotten.
        assert!(Ledger::open(&dir, 150, &vk).unwrap().is_used("n1", 150));
        assert!(!Ledger::open(&dir, 161, &vk).unwrap().is_used("n1", 161));
        let mut again = Ledger::open(&dir, 150, &vk).unwrap();
        assert_eq!(again.seq, 2);
        let mut e = Map::new();
        e.insert("decision".into(), "DENY".into());
        again.append(&key, e, 151).unwrap();
        let raw = std::fs::read_to_string(dir.join(RECEIPTS_FILE)).unwrap();
        let last: Value = serde_json::from_str(raw.lines().last().unwrap()).unwrap();
        assert_eq!((last["seq"].as_u64(), &last["prev"]), (Some(3), &lines[1]["sig"]));
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn rec(decision: &str) -> Map<String, Value> {
        let mut m = Map::new();
        m.insert("call".into(), "receipt".into());
        m.insert("decision".into(), decision.into());
        m.insert("record".into(), "{\"a\":\"x\\ny \u{e9}\"}".into());
        m
    }

    fn temp_ledger(tag: &str, key: &SigningKey) -> (PathBuf, Ledger) {
        let dir = std::env::temp_dir().join(format!("osr-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let l = Ledger::open(&dir, 100, &key.verifying_key()).unwrap();
        (dir, l)
    }

    #[test]
    fn verify_walks_a_good_chain() {
        let key = SigningKey::from_bytes(&[4u8; 32]);
        let (dir, mut l) = temp_ledger("good", &key);
        for i in 0..5 {
            l.append(&key, rec(if i % 2 == 0 { "ALLOW" } else { "DENY" }), 100 + i).unwrap();
        }
        assert_eq!(verify_chain(&key.verifying_key(), &l.raw().unwrap()), Ok(5));
        assert_eq!(verify_chain(&key.verifying_key(), ""), Ok(0));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_edited_receipt_fails_verify_at_that_line_and_the_ledger_will_not_open() {
        let key = SigningKey::from_bytes(&[5u8; 32]);
        let vk = key.verifying_key();
        let (dir, mut l) = temp_ledger("edit", &key);
        for _ in 0..4 {
            l.append(&key, rec("DENY"), 100).unwrap();
        }
        let path = dir.join(RECEIPTS_FILE);
        let raw = std::fs::read_to_string(&path).unwrap();
        // Flip line 3 from DENY to ALLOW, keeping its signature.
        let edited: String = raw
            .lines()
            .enumerate()
            .map(|(i, x)| (if i == 2 { x.replacen("\"DENY\"", "\"ALLOW\"", 1) } else { x.to_string() }) + "\n")
            .collect();
        let bad = verify_chain(&vk, &edited).unwrap_err();
        assert_eq!((bad.line, bad.seq, bad.reason), (3, Some(3), "bad_signature"));
        std::fs::write(&path, &edited).unwrap();
        assert!(Ledger::open(&dir, 100, &vk).is_err(), "a broken chain is never extended");
        // A removed line breaks the chain at the line after it.
        let dropped: String = raw.lines().enumerate().filter(|(i, _)| *i != 1).map(|(_, x)| format!("{x}\n")).collect();
        assert_eq!(verify_chain(&vk, &dropped).unwrap_err().reason, "seq_gap");
        // Another key's ledger does not verify.
        let other = SigningKey::from_bytes(&[6u8; 32]).verifying_key();
        assert_eq!(verify_chain(&other, &raw).unwrap_err(), BadLine { line: 1, seq: Some(1), reason: "bad_signature" });
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn spent_tokens_survive_a_reopen() {
        let key = SigningKey::from_bytes(&[9u8; 32]);
        let (dir, mut l) = temp_ledger("spent", &key);
        let mut m = Map::new();
        m.insert("call".into(), "token.redeem".into());
        m.insert("decision".into(), "ALLOW".into());
        m.insert("token_id".into(), "ost_1".into());
        l.append(&key, m, 100).unwrap();
        let mut d = Map::new();
        d.insert("call".into(), "token.redeem".into());
        d.insert("decision".into(), "DENY".into());
        d.insert("token_id".into(), "ost_2".into());
        l.append(&key, d, 100).unwrap();
        let again = Ledger::open(&dir, 99_999, &key.verifying_key()).unwrap();
        assert!(again.is_spent("ost_1"));
        assert!(!again.is_spent("ost_2"), "a refused redeem spends nothing");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
