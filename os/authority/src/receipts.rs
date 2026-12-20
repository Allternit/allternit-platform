//! The authority's own receipts (PLAN-2026-12-19 D10): one signed, chained line per `admit`
//! decision, ALLOW or DENY, on the state partition.
//!
//! `<state>/receipts` (0600, authority uid), JSON lines:
//!
//! ```text
//! {"v":1,"seq":<n>,"at":<unix secs>,"prev":"<sig of line n-1, or 128 zeros>",
//!  "call":"admit","action":..,"decision":"ALLOW"|"DENY","reason":..,"peer":<uid|null>,
//!  "account_id":..,"nonce":..,"expires_at":..,            (only when a proof verified)
//!  "receipt_id":"osr_<first 32 hex of sig>","sig":"<128 hex>"}
//! signed message = "allternit.os.receipt.v1\n" + the JSON of the line without receipt_id and sig
//! ```
//!
//! Each line signs the previous line's signature, so a removed or edited line breaks the chain.
//! The nonces of admitted proofs that have not expired yet are read back at start, so a restart
//! of the authority cannot make a used proof good again. allternit-api lists these read-only (a
//! later step); nothing here reads the file except [`Ledger::open`].

use crate::accounts::{hex, OpError};
use ed25519_dalek::{Signer, SigningKey};
use serde_json::{Map, Value};
use std::collections::HashMap;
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
            #[cfg(test)]
            lines: Vec::new(),
        }
    }

    /// Open `<dir>/receipts`: the chain head and the still-live used nonces. A line that is not
    /// JSON is an error (fail closed: the authority then serves no accounts or admissions).
    pub fn open(dir: &Path, now: u64) -> std::io::Result<Self> {
        let path = dir.join(RECEIPTS_FILE);
        let mut l = Self { path: Some(path.clone()), ..Self::memory() };
        let raw = match std::fs::read_to_string(&path) {
            Ok(s) => s,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(l),
            Err(e) => return Err(e),
        };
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
        }
        Ok(l)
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
        let mut l = Ledger::open(&dir, 100).unwrap();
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
        assert!(Ledger::open(&dir, 150).unwrap().is_used("n1", 150));
        assert!(!Ledger::open(&dir, 161).unwrap().is_used("n1", 161));
        let mut again = Ledger::open(&dir, 150).unwrap();
        assert_eq!(again.seq, 2);
        let mut e = Map::new();
        e.insert("decision".into(), "DENY".into());
        again.append(&key, e, 151).unwrap();
        let raw = std::fs::read_to_string(dir.join(RECEIPTS_FILE)).unwrap();
        let last: Value = serde_json::from_str(raw.lines().last().unwrap()).unwrap();
        assert_eq!((last["seq"].as_u64(), &last["prev"]), (Some(3), &lines[1]["sig"]));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
