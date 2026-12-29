//! Approval tokens, the loops `receipt` call and chain `verify` (PLAN-2026-12-19 step 162,
//! CONTRACT.md 3.2 and 12.1).
//!
//! An approval token is minted only after an ask-class (or human-only) approval carrying a fresh
//! person proof, and it is good for one act: the service that acts redeems it first, and a
//! second redeem is refused, also after a restart (the spent ids come back from the receipts).
//!
//! Token (`ost1`, os/authority's profile of `ApprovalTokenV1`):
//!
//! ```text
//! ost1.<base64url(JSON of the fields below plus "signature")>
//! fields: schema_id "allternit.os.ApprovalTokenV1", schema_version "1.0.0",
//!         token_id "ost_<32 hex>", request_id, action_class, action, action_hash (sha256:..|null),
//!         subject, uid, approved_by (account id), issued_at, expires_at (unix secs),
//!         single_use true, key_id "ed25519:<16 hex>"
//! signature = base64url(Ed25519 over "allternit.os.token.v1\n" + JSON of the fields)
//! ```
//!
//! JSON is serde_json with sorted keys, compact, strings and integers only, so it is canonical.
//! The signing key is the authority's one key (`<state>/signing.key`); the domain line keeps a
//! token signature from ever verifying as a receipt or a person proof, and the other way round.
//!
//! A token is bound to `action` + `action_class` + `subject` (CONTRACT `principal`) + optional
//! `action_hash` + the redeemer's `uid`. Redeem must present the same values from that uid.
//!
//! TTL (CONTRACT.md 12.1): [`DEFAULT_TTL_SECS`] unless the mint asks for `ttl_secs`, clamped to
//! 1..=[`MAX_TTL_SECS`], for every class. A token claiming a longer life is invalid.
//!
//! Calls (framed protocol, each judged on the SO_PEERCRED uid, see peercred.rs):
//!  * `token.mint` {action, action_class, [autonomy_level], subject, uid, [ttl_secs],
//!    [action_hash], [request_id], person_proof (bound to `action`)}
//!    -> {decision, reason, receipt_id[, token, token_id, request_id, expires_at, key_id]}
//!  * `token.redeem` {token, action, action_class, subject, [action_hash]}
//!    -> {decision, reason, receipt_id[, token_id, request_id, approved_by]}
//!  * `receipt` {source "os.loops.*", action, record (string, at most 8 KiB), [ok]}
//!    -> {decision, reason, receipt_id}
//!  * `verify` {} -> {decision "ALLOW", ok, lines, first_bad: null|{line, seq, reason}, key_id}
//!
//! Every mint, redeem and receipt decision, ALLOW or DENY, is a receipt first (receipts.rs); the
//! token or the ALLOW goes back only after the line is on disk. DENY reasons for redeem are the
//! contract error codes: `token_invalid`, `token_expired`, `token_replayed`, `hash_mismatch`
//! (any binding differs), plus `token_wrong_peer` and `peer_not_allowed`.

use crate::accounts::{hex, key_id, random, valid_bound, verify_bound_proof, Account, Accounts, Claims, OpError};
use crate::peercred;
use crate::receipts::{verify_chain, Ledger};
use allternit_authority::policy::{class_rule, Rule};
use allternit_authority::{ActionClass, AutonomyLevel};
use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};
use serde_json::{json, Map, Value};

pub const TOKEN_VERSION: &str = "ost1";
/// Domain of the signed message; never equal to the receipt or person-proof domains.
pub const TOKEN_DOMAIN: &str = "allternit.os.token.v1";
pub const TOKEN_SCHEMA_ID: &str = "allternit.os.ApprovalTokenV1";
pub const TOKEN_SCHEMA_VERSION: &str = "1.0.0";
/// CONTRACT.md 12.1.
pub const DEFAULT_TTL_SECS: u64 = 300;
/// CONTRACT.md 12.1: hard cap, whatever the mint asks for.
pub const MAX_TTL_SECS: u64 = 900;
/// Longest `subject` / `request_id`.
pub const SUBJECT_MAX: usize = 128;
/// Longest `record` text in a loops receipt.
pub const RECORD_MAX: usize = 8192;
/// The only sources the `receipt` call takes.
pub const LOOPS_SOURCE_PREFIX: &str = "os.loops.";

/// TTL from the mint, default 300 s, clamped to 1..=900 s.
pub fn clamp_ttl(requested: Option<u64>) -> u64 {
    requested.unwrap_or(DEFAULT_TTL_SECS).clamp(1, MAX_TTL_SECS)
}

const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";

/// base64url, no padding.
pub fn b64url(data: &[u8]) -> String {
    let mut out = String::with_capacity(data.len() * 4 / 3 + 4);
    for chunk in data.chunks(3) {
        let n = chunk.iter().enumerate().fold(0u32, |acc, (i, b)| acc | (u32::from(*b) << (16 - 8 * i)));
        for i in 0..=chunk.len() {
            out.push(B64[((n >> (18 - 6 * i)) & 63) as usize] as char);
        }
    }
    out
}

/// Strict base64url decode: no padding, and only the one canonical encoding of the bytes.
pub fn unb64url(s: &str) -> Option<Vec<u8>> {
    if s.len() % 4 == 1 {
        return None;
    }
    let mut out = Vec::with_capacity(s.len() * 3 / 4);
    for chunk in s.as_bytes().chunks(4) {
        let mut n = 0u32;
        for (i, c) in chunk.iter().enumerate() {
            let v = B64.iter().position(|x| x == c)? as u32;
            n |= v << (18 - 6 * i);
        }
        for i in 0..chunk.len() - 1 {
            out.push((n >> (16 - 8 * i)) as u8);
        }
    }
    (b64url(&out) == s).then_some(out)
}

/// `sha256:` + 64 lowercase hex (CONTRACT.md 11.3).
pub fn is_content_hash(s: &str) -> bool {
    s.strip_prefix("sha256:").is_some_and(|h| h.len() == 64 && h.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)))
}

/// 1-[`SUBJECT_MAX`] bytes of `[A-Za-z0-9_.:@/-]`.
pub fn valid_subject(s: &str) -> bool {
    !s.is_empty() && s.len() <= SUBJECT_MAX && s.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'.' | b':' | b'@' | b'/' | b'-'))
}

fn class_name(class: ActionClass) -> String {
    serde_json::to_value(class).ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default()
}

/// What a token binds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TokenClaims {
    pub token_id: String,
    pub request_id: String,
    pub action_class: String,
    pub action: String,
    pub action_hash: Option<String>,
    pub subject: String,
    pub uid: u32,
    pub approved_by: String,
    pub issued_at: u64,
    pub expires_at: u64,
}

fn token_fields(c: &TokenClaims, kid: &str) -> Map<String, Value> {
    let v = json!({
        "schema_id": TOKEN_SCHEMA_ID,
        "schema_version": TOKEN_SCHEMA_VERSION,
        "token_id": c.token_id,
        "request_id": c.request_id,
        "action_class": c.action_class,
        "action": c.action,
        "action_hash": c.action_hash,
        "subject": c.subject,
        "uid": c.uid,
        "approved_by": c.approved_by,
        "issued_at": c.issued_at,
        "expires_at": c.expires_at,
        "single_use": true,
        "key_id": kid,
    });
    match v {
        Value::Object(m) => m,
        _ => Map::new(),
    }
}

fn token_message(fields: &Map<String, Value>) -> String {
    format!("{TOKEN_DOMAIN}\n{}", Value::Object(fields.clone()))
}

/// Sign `claims` into an `ost1.` token.
pub fn mint_token(key: &SigningKey, claims: &TokenClaims) -> String {
    let mut f = token_fields(claims, &key_id(&key.verifying_key()));
    let sig = key.sign(token_message(&f).as_bytes());
    f.insert("signature".into(), b64url(&sig.to_bytes()).into());
    format!("{TOKEN_VERSION}.{}", b64url(Value::Object(f).to_string().as_bytes()))
}

/// The claims of a token signed by `vk`, issued at or before `now`, living at most
/// [`MAX_TTL_SECS`] and not expired. Errors are contract codes: `token_invalid`, `token_expired`.
/// Spend and binding are [`redeem`]'s job.
pub fn verify_token(vk: &VerifyingKey, token: &str, now: u64) -> Result<TokenClaims, &'static str> {
    const INVALID: &str = "token_invalid";
    let body = token.trim().strip_prefix(TOKEN_VERSION).and_then(|t| t.strip_prefix('.')).ok_or(INVALID)?;
    let raw = unb64url(body).ok_or(INVALID)?;
    let Ok(Value::Object(mut f)) = serde_json::from_slice::<Value>(&raw) else {
        return Err(INVALID);
    };
    let sig = f.remove("signature").and_then(|v| v.as_str().and_then(unb64url)).ok_or(INVALID)?;
    let sig: [u8; 64] = sig.try_into().map_err(|_| INVALID)?;
    let fixed = [
        ("schema_id", Value::from(TOKEN_SCHEMA_ID)),
        ("schema_version", Value::from(TOKEN_SCHEMA_VERSION)),
        ("single_use", Value::from(true)),
        ("key_id", Value::from(key_id(vk))),
    ];
    if fixed.iter().any(|(k, v)| f.get(*k) != Some(v)) {
        return Err(INVALID);
    }
    vk.verify_strict(token_message(&f).as_bytes(), &Signature::from_bytes(&sig)).map_err(|_| INVALID)?;
    let s = |k: &str| f.get(k).and_then(Value::as_str).map(str::to_string).ok_or(INVALID);
    let n = |k: &str| f.get(k).and_then(Value::as_u64).ok_or(INVALID);
    let action_hash = match f.get("action_hash") {
        Some(Value::Null) => None,
        Some(Value::String(h)) => Some(h.clone()),
        _ => return Err(INVALID),
    };
    let c = TokenClaims {
        token_id: s("token_id")?,
        request_id: s("request_id")?,
        action_class: s("action_class")?,
        action: s("action")?,
        action_hash,
        subject: s("subject")?,
        uid: u32::try_from(n("uid")?).map_err(|_| INVALID)?,
        approved_by: s("approved_by")?,
        issued_at: n("issued_at")?,
        expires_at: n("expires_at")?,
    };
    if c.issued_at > now || c.expires_at <= c.issued_at || c.expires_at - c.issued_at > MAX_TTL_SECS {
        return Err(INVALID);
    }
    if now > c.expires_at {
        return Err("token_expired");
    }
    Ok(c)
}

/// Append `rec` with its decision; the answer body carries the receipt id. When the write fails
/// the caller gets `Storage` (kernel_unavailable) and nothing is allowed.
fn decide(key: &SigningKey, ledger: &mut Ledger, mut rec: Map<String, Value>, decision: &str, reason: &str, peer: Option<u32>, now: u64) -> Result<Map<String, Value>, OpError> {
    rec.insert("decision".into(), decision.into());
    rec.insert("reason".into(), reason.into());
    rec.insert("peer".into(), peer.map_or(Value::Null, Value::from));
    let receipt_id = ledger.append(key, rec, now)?;
    let mut m = Map::new();
    m.insert("decision".into(), decision.into());
    m.insert("reason".into(), reason.into());
    m.insert("receipt_id".into(), receipt_id.into());
    Ok(m)
}

fn text<'a>(b: &'a Map<String, Value>, k: &str) -> Option<&'a str> {
    b.get(k).and_then(Value::as_str)
}

fn bad(m: &str) -> OpError {
    OpError::BadRequest(m.into())
}

fn parse_class(b: &Map<String, Value>) -> Result<ActionClass, OpError> {
    let v = b.get("action_class").ok_or_else(|| bad("action_class is required"))?;
    serde_json::from_value(v.clone()).map_err(|_| bad("unknown action_class"))
}

fn parse_hash(b: &Map<String, Value>) -> Result<Option<String>, OpError> {
    match b.get("action_hash") {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(h)) if is_content_hash(h) => Ok(Some(h.clone())),
        _ => Err(bad("action_hash must be sha256:<64 lowercase hex>")),
    }
}

/// The mint body after shape checks.
struct MintBody {
    action: String,
    class: ActionClass,
    autonomy: AutonomyLevel,
    subject: String,
    uid: u32,
    ttl: u64,
    action_hash: Option<String>,
    request_id: Option<String>,
    proof: Option<String>,
}

fn parse_mint(b: &Map<String, Value>) -> Result<MintBody, OpError> {
    let action = text(b, "action").filter(|a| valid_bound(a)).ok_or_else(|| bad("action must be 1-96 characters of A-Z a-z 0-9 _ . : -"))?;
    let class = parse_class(b)?;
    let autonomy = match b.get("autonomy_level") {
        None | Some(Value::Null) => AutonomyLevel::AskFirst,
        Some(v) => serde_json::from_value(v.clone()).map_err(|_| bad("unknown autonomy_level"))?,
    };
    let subject = text(b, "subject").filter(|s| valid_subject(s)).ok_or_else(|| bad("subject must be 1-128 characters of A-Z a-z 0-9 _ . : @ / -"))?;
    let uid = b
        .get("uid")
        .and_then(Value::as_u64)
        .and_then(|u| u32::try_from(u).ok())
        .filter(|u| peercred::redeemer_uid(*u))
        .ok_or_else(|| bad("uid must be the redeeming service: 0, 902, 903 or 904"))?;
    let ttl = match b.get("ttl_secs") {
        None | Some(Value::Null) => clamp_ttl(None),
        Some(v) => clamp_ttl(Some(v.as_u64().ok_or_else(|| bad("ttl_secs must be a whole number"))?)),
    };
    let request_id = match b.get("request_id") {
        None | Some(Value::Null) => None,
        Some(Value::String(r)) if valid_subject(r) => Some(r.clone()),
        _ => return Err(bad("request_id must be 1-128 characters of A-Z a-z 0-9 _ . : @ / -")),
    };
    Ok(MintBody {
        action: action.into(),
        class,
        autonomy,
        subject: subject.into(),
        uid,
        ttl,
        action_hash: parse_hash(b)?,
        request_id,
        proof: text(b, "person_proof").map(str::to_string),
    })
}

/// The approval behind a mint: an ask or human-only class and a fresh, unused person proof bound
/// to exactly this action from a known account. On refusal, the reason and any verified claims.
fn judge_mint(vk: &VerifyingKey, ledger: &mut Ledger, accounts: &[Account], m: &MintBody, now: u64) -> Result<Claims, (&'static str, Option<Claims>)> {
    if class_rule(m.class, m.autonomy) == Rule::Allow {
        return Err(("not_ask_class", None));
    }
    let Some(proof) = m.proof.as_deref().map(str::trim).filter(|p| !p.is_empty()) else {
        return Err(("person_proof_required", None));
    };
    let Some(c) = verify_bound_proof(vk, proof, now, Some(&m.action)) else {
        return Err(("person_proof_invalid", None));
    };
    if !accounts.iter().any(|a| a.id == c.account_id) {
        return Err(("unknown_account", Some(c)));
    }
    if ledger.is_used(&c.nonce, now) {
        return Err(("person_proof_used", Some(c)));
    }
    Ok(c)
}

/// `token.mint`.
pub fn mint(store: &mut Accounts, body: Option<&Map<String, Value>>, peer: Option<u32>, now: u64) -> Result<Map<String, Value>, OpError> {
    let (key, ledger, accounts) = store.parts();
    let mut rec = Map::new();
    rec.insert("call".into(), "token.mint".into());
    if !peercred::may_mint(peer) {
        return decide(key, ledger, rec, "DENY", peercred::PEER_NOT_ALLOWED, peer, now);
    }
    let m = parse_mint(body.ok_or_else(|| bad("missing body"))?)?;
    rec.insert("action".into(), m.action.clone().into());
    rec.insert("action_class".into(), class_name(m.class).into());
    rec.insert("subject".into(), m.subject.clone().into());
    rec.insert("uid".into(), m.uid.into());
    rec.insert("ttl_secs".into(), m.ttl.into());
    let vk = key.verifying_key();
    let c = match judge_mint(&vk, ledger, accounts, &m, now) {
        Ok(c) => c,
        Err((reason, claims)) => {
            if let Some(c) = claims {
                rec.insert("account_id".into(), c.account_id.into());
            }
            return decide(key, ledger, rec, "DENY", reason, peer, now);
        }
    };
    let token_id = format!("ost_{}", hex(&random::<16>().map_err(|e| OpError::Storage(e.to_string()))?));
    let claims = TokenClaims {
        token_id: token_id.clone(),
        request_id: m.request_id.clone().unwrap_or_else(|| token_id.clone()),
        action_class: class_name(m.class),
        action: m.action.clone(),
        action_hash: m.action_hash.clone(),
        subject: m.subject.clone(),
        uid: m.uid,
        approved_by: c.account_id.clone(),
        issued_at: now,
        expires_at: now + m.ttl,
    };
    let token = mint_token(key, &claims);
    // `nonce` + `expires_at` (the proof's) let a restart see the proof as used (receipts.rs).
    rec.insert("account_id".into(), c.account_id.clone().into());
    rec.insert("nonce".into(), c.nonce.clone().into());
    rec.insert("expires_at".into(), c.expires_at.into());
    rec.insert("token_id".into(), token_id.clone().into());
    rec.insert("request_id".into(), claims.request_id.clone().into());
    rec.insert("token_expires_at".into(), claims.expires_at.into());
    let mut out = decide(key, ledger, rec, "ALLOW", "approved", peer, now)?;
    ledger.mark_used(&c.nonce, c.expires_at);
    out.insert("token".into(), token.into());
    out.insert("token_id".into(), token_id.into());
    out.insert("request_id".into(), claims.request_id.into());
    out.insert("expires_at".into(), claims.expires_at.into());
    out.insert("key_id".into(), key_id(&vk).into());
    Ok(out)
}

/// `token.redeem`: called by the service that is about to act, right before it acts.
pub fn redeem(store: &mut Accounts, body: Option<&Map<String, Value>>, peer: Option<u32>, now: u64) -> Result<Map<String, Value>, OpError> {
    let (key, ledger, _) = store.parts();
    let mut rec = Map::new();
    rec.insert("call".into(), "token.redeem".into());
    if !peercred::may_redeem(peer) {
        return decide(key, ledger, rec, "DENY", peercred::PEER_NOT_ALLOWED, peer, now);
    }
    let b = body.ok_or_else(|| bad("missing body"))?;
    let token = text(b, "token").ok_or_else(|| bad("token is required"))?;
    let action = text(b, "action").ok_or_else(|| bad("action is required"))?;
    let class = class_name(parse_class(b)?);
    let subject = text(b, "subject").ok_or_else(|| bad("subject is required"))?;
    let action_hash = parse_hash(b)?;
    rec.insert("action".into(), action.chars().take(128).collect::<String>().into());
    rec.insert("action_class".into(), class.clone().into());
    let c = match verify_token(&key.verifying_key(), token, now) {
        Ok(c) => c,
        Err(reason) => return decide(key, ledger, rec, "DENY", reason, peer, now),
    };
    rec.insert("token_id".into(), c.token_id.clone().into());
    rec.insert("request_id".into(), c.request_id.clone().into());
    rec.insert("approved_by".into(), c.approved_by.clone().into());
    rec.insert("token_expires_at".into(), c.expires_at.into());
    let reason = if peer != Some(c.uid) {
        "token_wrong_peer"
    } else if ledger.is_spent(&c.token_id) {
        "token_replayed"
    } else if c.action != action || c.action_class != class || c.subject != subject || c.action_hash != action_hash {
        "hash_mismatch"
    } else {
        "redeemed"
    };
    let decision = if reason == "redeemed" { "ALLOW" } else { "DENY" };
    let mut out = decide(key, ledger, rec, decision, reason, peer, now)?;
    if decision == "ALLOW" {
        ledger.mark_spent(&c.token_id);
        out.insert("token_id".into(), c.token_id.into());
        out.insert("request_id".into(), c.request_id.into());
        out.insert("approved_by".into(), c.approved_by.into());
    }
    Ok(out)
}

/// `receipt`: os/loops (uid 904) appends one heal / improve / learn record to the signed ledger.
pub fn record(store: &mut Accounts, body: Option<&Map<String, Value>>, peer: Option<u32>, now: u64) -> Result<Map<String, Value>, OpError> {
    let (key, ledger, _) = store.parts();
    let mut rec = Map::new();
    rec.insert("call".into(), "receipt".into());
    let source = body.and_then(|b| text(b, "source")).filter(|s| valid_bound(s));
    if let Some(s) = source {
        rec.insert("source".into(), s.into());
    }
    if !peercred::may_record(peer) {
        return decide(key, ledger, rec, "DENY", peercred::PEER_NOT_ALLOWED, peer, now);
    }
    let b = body.ok_or_else(|| bad("missing body"))?;
    if !source.is_some_and(|s| s.starts_with(LOOPS_SOURCE_PREFIX)) {
        return decide(key, ledger, rec, "DENY", "source_not_allowed", peer, now);
    }
    let action = text(b, "action").filter(|a| valid_bound(a)).ok_or_else(|| bad("action must be 1-96 characters of A-Z a-z 0-9 _ . : -"))?;
    let record = text(b, "record").unwrap_or("");
    if record.len() > RECORD_MAX {
        return Err(bad("record is longer than 8192 bytes"));
    }
    rec.insert("action".into(), action.into());
    rec.insert("record".into(), record.into());
    if let Some(ok) = b.get("ok").and_then(Value::as_bool) {
        rec.insert("ok".into(), ok.into());
    }
    decide(key, ledger, rec, "ALLOW", "recorded", peer, now)
}

/// `verify`: walk the ledger file as it is on disk now. Read-only, no receipt.
pub fn verify(store: &mut Accounts, peer: Option<u32>, own: u32) -> Result<Map<String, Value>, OpError> {
    let mut m = Map::new();
    if !peercred::may_verify(peer, own) {
        m.insert("decision".into(), "DENY".into());
        m.insert("reason".into(), peercred::PEER_NOT_ALLOWED.into());
        return Ok(m);
    }
    let (key, ledger, _) = store.parts();
    let raw = ledger.raw().map_err(|e| OpError::Storage(format!("cannot read receipts: {e}")))?;
    let vk = key.verifying_key();
    m.insert("decision".into(), "ALLOW".into());
    m.insert("key_id".into(), key_id(&vk).into());
    match verify_chain(&vk, &raw) {
        Ok(n) => {
            m.insert("ok".into(), true.into());
            m.insert("lines".into(), n.into());
            m.insert("first_bad".into(), Value::Null);
        }
        Err(b) => {
            m.insert("ok".into(), false.into());
            m.insert("lines".into(), raw.lines().filter(|l| !l.trim().is_empty()).count().into());
            m.insert("first_bad".into(), json!({"line": b.line, "seq": b.seq, "reason": b.reason}));
        }
    }
    Ok(m)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::accounts::tests::{first, store, NOW};
    use crate::accounts::Outcome;

    const ACTION: &str = "os.update:42";

    fn proof(s: &mut Accounts, id: &str, action: &str) -> String {
        match s.verify_for(id, "2468", Some(action), NOW).unwrap() {
            Outcome::Allow(m) => m["person_proof"]["proof"].as_str().unwrap().to_string(),
            o => panic!("{o:?}"),
        }
    }

    fn obj(v: Value) -> Map<String, Value> {
        v.as_object().unwrap().clone()
    }

    fn mint_body(class: &str, proof: &str, ttl: Option<u64>) -> Map<String, Value> {
        let mut b = obj(json!({"action": ACTION, "action_class": class, "subject": "desktop", "uid": 902, "person_proof": proof}));
        if let Some(t) = ttl {
            b.insert("ttl_secs".into(), t.into());
        }
        b
    }

    fn redeem_body(token: &str, action: &str) -> Map<String, Value> {
        obj(json!({"token": token, "action": action, "action_class": "irreversible", "subject": "desktop"}))
    }

    /// A store with one account and a token for ACTION (irreversible, redeemer uid 902).
    fn minted(ttl: Option<u64>) -> (Accounts, String) {
        let mut s = store();
        let id = first(&mut s);
        let p = proof(&mut s, &id, ACTION);
        let out = mint(&mut s, Some(&mint_body("irreversible", &p, ttl)), Some(903), NOW).unwrap();
        assert_eq!((out["decision"].as_str(), out["reason"].as_str()), (Some("ALLOW"), Some("approved")), "{out:?}");
        assert!(out["receipt_id"].as_str().unwrap().starts_with("osr_"));
        (s, out["token"].as_str().unwrap().to_string())
    }

    fn reason(m: &Map<String, Value>) -> &str {
        m["reason"].as_str().unwrap()
    }

    #[test]
    fn base64url_round_trips_and_is_strict() {
        for n in 0..10 {
            let data: Vec<u8> = (0..n).map(|i| (i * 37 + 250) as u8).collect();
            assert_eq!(unb64url(&b64url(&data)).unwrap(), data);
        }
        assert_eq!(b64url(b"\xfb\xff"), "-_8");
        assert!(unb64url("A").is_none() && unb64url("AB=").is_none() && unb64url("-_9").is_none());
    }

    #[test]
    fn a_minted_token_verifies_with_its_bindings_and_default_ttl() {
        let (s, token) = minted(None);
        let c = verify_token(&s.verifying_key(), &token, NOW).unwrap();
        assert_eq!((c.action.as_str(), c.action_class.as_str(), c.subject.as_str(), c.uid), (ACTION, "irreversible", "desktop", 902));
        assert_eq!(c.expires_at - c.issued_at, DEFAULT_TTL_SECS);
        assert!(c.token_id.starts_with("ost_") && c.token_id.len() == 36);
        assert_eq!(clamp_ttl(Some(10_000)), MAX_TTL_SECS);
        assert_eq!(clamp_ttl(Some(0)), 1);
    }

    #[test]
    fn redeem_once_then_replay_is_refused() {
        let (mut s, token) = minted(None);
        let ok = redeem(&mut s, Some(&redeem_body(&token, ACTION)), Some(902), NOW + 1).unwrap();
        assert_eq!((ok["decision"].as_str(), reason(&ok)), (Some("ALLOW"), "redeemed"));
        let again = redeem(&mut s, Some(&redeem_body(&token, ACTION)), Some(902), NOW + 2).unwrap();
        assert_eq!((again["decision"].as_str(), reason(&again)), (Some("DENY"), "token_replayed"));
        assert!(again["receipt_id"].as_str().is_some(), "a refusal has a receipt");
    }

    #[test]
    fn wrong_uid_is_refused() {
        let (mut s, token) = minted(None);
        // A uid outside the redeem list never gets near the token.
        for peer in [Some(900), Some(901), Some(1000), None] {
            let r = redeem(&mut s, Some(&redeem_body(&token, ACTION)), peer, NOW).unwrap();
            assert_eq!(reason(&r), "peer_not_allowed", "{peer:?}");
        }
        // A redeeming service that is not the one the token was minted for.
        let r = redeem(&mut s, Some(&redeem_body(&token, ACTION)), Some(903), NOW).unwrap();
        assert_eq!(reason(&r), "token_wrong_peer");
        // Minting from a non-human uid is refused before the body is read.
        let m = mint(&mut s, Some(&mint_body("irreversible", "x", None)), Some(902), NOW).unwrap();
        assert_eq!((m["decision"].as_str(), reason(&m)), (Some("DENY"), "peer_not_allowed"));
        // The refusals spent nothing: the right uid still redeems.
        let ok = redeem(&mut s, Some(&redeem_body(&token, ACTION)), Some(902), NOW).unwrap();
        assert_eq!(reason(&ok), "redeemed");
    }

    #[test]
    fn expired_token_is_refused() {
        let (mut s, token) = minted(Some(5));
        let late = redeem(&mut s, Some(&redeem_body(&token, ACTION)), Some(902), NOW + 6).unwrap();
        assert_eq!(reason(&late), "token_expired");
        let ok = redeem(&mut s, Some(&redeem_body(&token, ACTION)), Some(902), NOW + 5).unwrap();
        assert_eq!(reason(&ok), "redeemed", "good through expires_at");
    }

    #[test]
    fn token_for_another_action_is_refused() {
        let (mut s, token) = minted(None);
        let other = redeem(&mut s, Some(&redeem_body(&token, "os.update:43")), Some(902), NOW).unwrap();
        assert_eq!(reason(&other), "hash_mismatch");
        let mut wrong_class = redeem_body(&token, ACTION);
        wrong_class.insert("action_class".into(), "money".into());
        assert_eq!(reason(&redeem(&mut s, Some(&wrong_class), Some(902), NOW).unwrap()), "hash_mismatch");
        let mut wrong_subject = redeem_body(&token, ACTION);
        wrong_subject.insert("subject".into(), "run_1".into());
        assert_eq!(reason(&redeem(&mut s, Some(&wrong_subject), Some(902), NOW).unwrap()), "hash_mismatch");
        // A mismatch does not spend it.
        assert_eq!(reason(&redeem(&mut s, Some(&redeem_body(&token, ACTION)), Some(902), NOW).unwrap()), "redeemed");
    }

    #[test]
    fn tampered_or_foreign_tokens_are_invalid() {
        let (mut s, token) = minted(None);
        let vk = s.verifying_key();
        // Re-encode with a longer life but the old signature.
        let raw = unb64url(token.strip_prefix("ost1.").unwrap()).unwrap();
        let mut f: Map<String, Value> = serde_json::from_slice(&raw).unwrap();
        f.insert("expires_at".into(), (NOW + 800).into());
        let forged = format!("ost1.{}", b64url(Value::Object(f).to_string().as_bytes()));
        assert_eq!(verify_token(&vk, &forged, NOW), Err("token_invalid"));
        let other = SigningKey::from_bytes(&[8u8; 32]).verifying_key();
        assert_eq!(verify_token(&other, &token, NOW), Err("token_invalid"));
        assert_eq!(verify_token(&vk, "ost1.!!", NOW), Err("token_invalid"));
        let r = redeem(&mut s, Some(&redeem_body(&forged, ACTION)), Some(902), NOW).unwrap();
        assert_eq!(reason(&r), "token_invalid");
    }

    #[test]
    fn mint_needs_an_ask_class_and_a_fresh_bound_unused_proof() {
        let mut s = store();
        let id = first(&mut s);
        let p = proof(&mut s, &id, ACTION);
        // An allow-class action needs no token.
        let r = mint(&mut s, Some(&mint_body("read", &p, None)), Some(903), NOW).unwrap();
        assert_eq!(reason(&r), "not_ask_class");
        // A proof bound to another action, or a plain one, is not an approval of this one.
        let other = proof(&mut s, &id, "os.update:43");
        assert_eq!(reason(&mint(&mut s, Some(&mint_body("file_write", &other, None)), Some(903), NOW).unwrap()), "person_proof_invalid");
        assert_eq!(reason(&mint(&mut s, Some(&mint_body("file_write", "", None)), Some(903), NOW).unwrap()), "person_proof_required");
        // A stale proof (older than 60 s).
        assert_eq!(reason(&mint(&mut s, Some(&mint_body("file_write", &p, None)), Some(903), NOW + 61).unwrap()), "person_proof_invalid");
        // Ask class (file_write at ask_first) is approved once; the same proof again is used.
        assert_eq!(reason(&mint(&mut s, Some(&mint_body("file_write", &p, None)), Some(903), NOW).unwrap()), "approved");
        assert_eq!(reason(&mint(&mut s, Some(&mint_body("file_write", &p, None)), Some(903), NOW).unwrap()), "person_proof_used");
        // Bad shape is bad_request, not a decision.
        let mut no_uid = mint_body("file_write", &p, None);
        no_uid.insert("uid".into(), 1000.into());
        assert!(matches!(mint(&mut s, Some(&no_uid), Some(903), NOW), Err(OpError::BadRequest(_))));
    }

    #[test]
    fn loops_receipt_is_accepted_from_904_and_refused_from_903() {
        let mut s = store();
        let body = obj(json!({"source": "os.loops.heal", "action": "heal-clear-cache", "record": "{\"v\":1,\"seq\":3}", "ok": true}));
        let ok = record(&mut s, Some(&body), Some(904), NOW).unwrap();
        assert_eq!((ok["decision"].as_str(), reason(&ok)), (Some("ALLOW"), "recorded"));
        let no = record(&mut s, Some(&body), Some(903), NOW).unwrap();
        assert_eq!((no["decision"].as_str(), reason(&no)), (Some("DENY"), "peer_not_allowed"));
        let mut other = body.clone();
        other.insert("source".into(), "os.update".into());
        assert_eq!(reason(&record(&mut s, Some(&other), Some(904), NOW).unwrap()), "source_not_allowed");
        // The ledger holds all three decisions, chained, and verifies.
        let v = verify(&mut s, Some(903), 4242).unwrap();
        assert_eq!((v["ok"].as_bool(), v["lines"].as_u64()), (Some(true), Some(3)));
        assert_eq!(verify(&mut s, Some(904), 4242).unwrap()["reason"], "peer_not_allowed");
    }
}
