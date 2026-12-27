//! AllternitOS authority service. PID 1 starts it under its own uid; clients ask `check` over a
//! unix socket. Decisions come from the `allternit-authority` crate's policy table
//! (`policy::class_rule`, CONTRACT.md 4.2), not from a local rule list.
//!
//! It serves `check` (a human-only class is DENY on this path, never ALLOW; an `ask` row is ASK),
//! the device account calls below, `admit`, approval tokens (`token.mint` / `token.redeem`), the
//! loops `receipt` call and `verify` (tokens.rs); every other call fails closed with
//! `kernel_unavailable`. Every op is judged on the SO_PEERCRED uid (peercred.rs has the table);
//! a refused peer gets `{"decision":"DENY","reason":"peer_not_allowed"}` (with a receipt for
//! `admit`, `token.*` and `receipt`).
//!
//! Approval tokens (step 162, tokens.rs): `token.mint` (uid 0/903) turns an approval with a fresh
//! person proof bound to the action into a single-use Ed25519 token (TTL 300 s, at most 900 s)
//! bound to action, class, subject and the redeeming uid; `token.redeem` (that uid) spends it
//! right before the act. Replays are refused across restarts. `receipt` (uid 904 only, source
//! `os.loops.*`) puts os/loops' records in the signed ledger; `verify` walks the ledger and names
//! the first bad line.
//!
//! Mode (step 163, PLAN-2026-12-19 D14): `--enforce` (the desktop image's init table passes it)
//! makes every framed `check` answer a signed receipt first: `receipt_id` is the ledger line
//! (CONTRACT 2.1) and with no state, or a failed write, the answer is `kernel_unavailable` (fail
//! closed). Without the flag (the code default, shadow) `check` answers the same decisions with
//! `receipt_id: null`, as before. The decisions themselves never change with the mode: a
//! human-only class (money, deploy, ...) is DENY, an `ask` row is ASK. `check` does not redeem
//! tokens; the service that acts calls `token.redeem` right before it acts (allternit-api does so
//! inside its own check, `cmd/allternit-api/src/authority/os_tokens.rs`).
//!
//! CI only: `authority ci-enforce-probe` (probe.rs) drives the step 163 sequence from inside the
//! guest on a CI image that carries the CI seed; on any other image it prints
//! `enforce-probe: off` and exits.
//!
//! The signing key is `<state>/signing.key` (0600, made on first start). On an installed disk
//! `/state` is the LUKS partition, so the key, the receipts and the spent tokens persist; on a
//! live boot with `/state` on tmpfs they are ephemeral (a reboot makes a new key, so older
//! tokens, proofs and receipts no longer verify against `/run/allternit/authority.pub`).
//!
//! `admit` (D10, `accounts::Accounts::admit`), framed protocol only, root peers only:
//!   body {"action":"os.install:<disk>","person_proof":"osp1..."}
//!   -> {"decision":"ALLOW"|"DENY","reason":..,"receipt_id":"osr_..."[,"account_id"]}
//! The one irreversible system action it admits is an install onto `<disk>` (bare kernel name),
//! on a person proof from `account.verify` with `"bound":"os.install:<disk>"`, at most 60 s old
//! and used once. Every decision is a signed, chained receipt in `<state>/receipts`
//! (`receipts.rs`). allternit-install asks it after PID 1 started it from the init.sock
//! `install` verb.
//!
//! Device accounts (PLAN-2026-12-19 D8, `accounts.rs`), framed protocol only:
//!   `account.list`, `account.create`, `account.verify`
//! (spec/Contracts/os/v1/schemas/device-account.schema.json). The peer uid comes from SO_PEERCRED
//! (`peercred.rs`); only uid 903 (desktop) and 0 may call them, anyone else gets
//! `{"decision":"DENY","reason":"peer_not_allowed"}`. `check` stays open to every local caller.
//!
//! Two protocols on one socket, told apart by the first byte:
//!  * Line protocol (init's self-check), first byte `{`. One JSON object per line.
//!    request:  {"op":"check","class":"read"[,"autonomy_level":"ask_first"]}
//!    response: {"decision":"allow"|"deny","reason":"...","rule":"allow"|"ask"|"human_only"}
//!    An `ask` row is "deny" here: nothing on this path can answer an approval.
//!  * Framed protocol (contract section 2.0), anything else: a 4-byte big-endian length, then the
//!    envelope {"v":1,"id","call":"check","caller","body"}. The class is
//!    body.extensions["x-os-v1"].action_class (the legacy key "os.v1" is still read). A missing
//!    autonomy_level means ask_first, the strictest.

mod accounts;
mod peercred;
mod probe;
mod receipts;
mod tokens;

use accounts::{Accounts, OpError};
use allternit_authority::calls::KernelResponse;
use allternit_authority::framing::{read_frame, write_frame, FrameError};
use allternit_authority::policy::{class_rule, Rule};
use allternit_authority::{
    ActionClass, AuthorityError, AutonomyLevel, ErrorCode, Response, OS_EXTENSION_KEY, PROTOCOL_VERSION,
};
use serde_json::{json, Map, Value};
use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

/// `--enforce`: every framed `check` answer is a receipt first (see the module docs). Off (shadow)
/// unless main() sees the flag; tests call [`decide_check`] with the mode they want.
static ENFORCE: AtomicBool = AtomicBool::new(false);

fn enforce_on() -> bool {
    ENFORCE.load(Ordering::Relaxed)
}

/// Extension key the first boot shell sent, before the contract fixed it as `x-os-v1`.
const LEGACY_EXTENSION_KEY: &str = "os.v1";

/// Policy for one (class, autonomy) pair. Unknown class or autonomy value is an error (deny).
fn rule_for(class: Option<&Value>, autonomy: Option<&Value>) -> Result<(ActionClass, Rule), String> {
    let class = class.ok_or("missing class")?;
    let class: ActionClass =
        serde_json::from_value(class.clone()).map_err(|_| format!("unknown action class {class}"))?;
    let autonomy = match autonomy {
        None | Some(Value::Null) => AutonomyLevel::AskFirst,
        Some(v) => serde_json::from_value(v.clone()).map_err(|_| format!("unknown autonomy level {v}"))?,
    };
    Ok((class, class_rule(class, autonomy)))
}

fn class_name(class: ActionClass) -> String {
    serde_json::to_value(class).ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default()
}

fn rule_name(rule: Rule) -> &'static str {
    match rule {
        Rule::Allow => "allow",
        Rule::Ask => "ask",
        Rule::HumanOnly => "human_only",
    }
}

fn reason(class: ActionClass, rule: Rule) -> String {
    let c = class_name(class);
    match rule {
        Rule::Allow => format!("class {c} is allowed by policy"),
        Rule::Ask => format!("class {c} needs an approval"),
        Rule::HumanOnly => format!("class {c} needs human approval"),
    }
}

/// The line protocol for a peer: `check` only, from the uids [`peercred::may_check`] allows.
fn decide_line(line: &str, peer: Option<u32>, own: u32) -> Value {
    if !peercred::may_check(peer, own) {
        return json!({"decision":"deny","reason":peercred::PEER_NOT_ALLOWED,"rule":"human_only"});
    }
    decide(line)
}

fn decide(line: &str) -> Value {
    let deny = |why: &str| json!({"decision":"deny","reason":why,"rule":"human_only"});
    let req: Value = match serde_json::from_str(line) {
        Ok(v) => v,
        Err(_) => return deny("malformed request"),
    };
    if req.get("op").and_then(Value::as_str) != Some("check") {
        return deny("unsupported op");
    }
    match rule_for(req.get("class"), req.get("autonomy_level")) {
        Ok((class, rule)) => {
            let decision = if rule == Rule::Allow { "allow" } else { "deny" };
            json!({"decision":decision,"reason":reason(class, rule),"rule":rule_name(rule)})
        }
        Err(why) => deny(&why),
    }
}

fn to_value(r: KernelResponse) -> Value {
    serde_json::to_value(r).unwrap_or(Value::Null)
}

fn error_frame(id: String, error: AuthorityError) -> Value {
    to_value(KernelResponse::from_result(id, Err(error)))
}

fn bad(id: String, code: ErrorCode, message: &str) -> Value {
    error_frame(id, AuthorityError::without_receipt(code, message))
}

/// One framed request envelope to one response envelope.
fn decide_framed(req: &Value) -> Value {
    let id = req.get("id").and_then(Value::as_str).unwrap_or("").to_string();
    if req.get("v") != Some(&json!(PROTOCOL_VERSION)) {
        return bad(id, ErrorCode::UnsupportedVersion, "only protocol v1 is served");
    }
    match req.get("call").and_then(Value::as_str) {
        Some("check") => {}
        Some(other) => {
            let msg = format!("call {other} is not served by the boot authority (check only)");
            return error_frame(id, AuthorityError::kernel_unavailable(msg));
        }
        None => return bad(id, ErrorCode::BadRequest, "missing call"),
    }
    let exts = req.pointer("/body/extensions");
    let ext = [OS_EXTENSION_KEY, LEGACY_EXTENSION_KEY].iter().find_map(|k| exts.and_then(|e| e.get(*k)));
    let Some(ext) = ext else {
        return bad(id, ErrorCode::BadRequest, "missing os.v1 check extension");
    };
    match rule_for(ext.get("action_class"), ext.get("autonomy_level")) {
        Ok((class, rule)) => {
            let decision = match rule {
                Rule::Allow => "ALLOW",
                Rule::Ask => "ASK",
                // No token store here, so a human-only class can never be redeemed: DENY.
                Rule::HumanOnly => "DENY",
            };
            let mut body = Map::new();
            body.insert("decision".into(), decision.into());
            body.insert("reason".into(), reason(class, rule).into());
            body.insert("receipt_id".into(), Value::Null);
            to_value(KernelResponse::from_result(id, Ok(Response::Check(body))))
        }
        Err(why) => bad(id, ErrorCode::BadRequest, &why),
    }
}

fn ok_frame(id: String, body: Map<String, Value>) -> Value {
    to_value(KernelResponse { v: PROTOCOL_VERSION, id, ok: true, body: Some(body), error: None })
}

fn now_secs() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// Device accounts behind a lock: one guess at a time, so the backoff can't be raced.
type Store = Arc<Mutex<Accounts>>;

/// One `account.*` request from a peer with uid `peer` to one response envelope.
fn decide_account(req: &Value, call: &str, peer: Option<u32>, store: Option<&Store>, now: u64) -> Value {
    let id = req.get("id").and_then(Value::as_str).unwrap_or("").to_string();
    if !peercred::may_use_accounts(peer) {
        let mut body = Map::new();
        body.insert("decision".into(), "DENY".into());
        body.insert("reason".into(), peercred::PEER_NOT_ALLOWED.into());
        return ok_frame(id, body);
    }
    let Some(store) = store else {
        return error_frame(id, AuthorityError::kernel_unavailable("device accounts are off: no state directory"));
    };
    let Some(body) = req.get("body").and_then(Value::as_object) else {
        return bad(id, ErrorCode::BadRequest, "missing body");
    };
    let text = |k: &str| body.get(k).and_then(Value::as_str);
    let mut accounts = match store.lock() {
        Ok(a) => a,
        Err(_) => return error_frame(id, AuthorityError::kernel_unavailable("account store poisoned")),
    };
    let result = match call {
        "account.list" => Ok(accounts.list()),
        "account.create" => match (text("name"), text("passcode")) {
            (Some(name), Some(passcode)) => accounts.create(name, passcode, text("person_proof"), now),
            _ => Err(OpError::BadRequest("account.create needs name and passcode".into())),
        },
        "account.verify" => match (text("account_id"), text("passcode")) {
            (Some(account), Some(passcode)) => accounts.verify_for(account, passcode, text("bound"), now),
            _ => Err(OpError::BadRequest("account.verify needs account_id and passcode".into())),
        },
        other => Err(OpError::BadRequest(format!("unknown account call {other}"))),
    };
    match result {
        Ok(outcome) => ok_frame(id, outcome.into_body()),
        Err(OpError::BadRequest(m)) => bad(id, ErrorCode::BadRequest, &m),
        Err(OpError::Storage(m)) => error_frame(id, AuthorityError::kernel_unavailable(m)),
    }
}

/// One `admit` request (D10). The peer check is inside `Accounts::admit`, so a refused peer gets
/// a receipt too.
fn decide_admit(req: &Value, peer: Option<u32>, store: Option<&Store>, now: u64) -> Value {
    let id = req.get("id").and_then(Value::as_str).unwrap_or("").to_string();
    let Some(store) = store else {
        return error_frame(id, AuthorityError::kernel_unavailable("admissions are off: no state directory"));
    };
    let body = req.get("body").and_then(Value::as_object);
    let text = |k: &str| body.and_then(|b| b.get(k)).and_then(Value::as_str);
    let Some(action) = text("action") else {
        return bad(id, ErrorCode::BadRequest, "admit needs body.action");
    };
    let mut accounts = match store.lock() {
        Ok(a) => a,
        Err(_) => return error_frame(id, AuthorityError::kernel_unavailable("account store poisoned")),
    };
    match accounts.admit(action, text("person_proof"), peer, now) {
        Ok(body) => {
            eprintln!(
                "authority: admit {action} {} ({}) receipt {}",
                body["decision"].as_str().unwrap_or(""),
                body["reason"].as_str().unwrap_or(""),
                body["receipt_id"].as_str().unwrap_or("")
            );
            ok_frame(id, body)
        }
        Err(OpError::BadRequest(m)) => bad(id, ErrorCode::BadRequest, &m),
        Err(OpError::Storage(m)) => error_frame(id, AuthorityError::kernel_unavailable(m)),
    }
}

/// One `token.mint`, `token.redeem`, `receipt` or `verify` request (tokens.rs). The peer checks
/// are inside, so a refused mint, redeem or receipt has a receipt too.
fn decide_token(req: &Value, call: &str, peer: Option<u32>, store: Option<&Store>, now: u64) -> Value {
    let id = req.get("id").and_then(Value::as_str).unwrap_or("").to_string();
    let Some(store) = store else {
        return error_frame(id, AuthorityError::kernel_unavailable("tokens and receipts are off: no state directory"));
    };
    let body = req.get("body").and_then(Value::as_object);
    let mut s = match store.lock() {
        Ok(a) => a,
        Err(_) => return error_frame(id, AuthorityError::kernel_unavailable("account store poisoned")),
    };
    let result = match call {
        "token.mint" => tokens::mint(&mut s, body, peer, now),
        "token.redeem" => tokens::redeem(&mut s, body, peer, now),
        "receipt" => tokens::record(&mut s, body, peer, now),
        _ => tokens::verify(&mut s, peer, peercred::own_uid()),
    };
    match result {
        Ok(body) => {
            // Never log the token itself.
            eprintln!(
                "authority: {call} {} ({}) peer {} receipt {}",
                body["decision"].as_str().unwrap_or(""),
                body.get("reason").and_then(Value::as_str).unwrap_or(""),
                peer.map_or("none".to_string(), |u| u.to_string()),
                body.get("receipt_id").and_then(Value::as_str).unwrap_or("-")
            );
            ok_frame(id, body)
        }
        Err(OpError::BadRequest(m)) => bad(id, ErrorCode::BadRequest, &m),
        Err(OpError::Storage(m)) => error_frame(id, AuthorityError::kernel_unavailable(m)),
    }
}

/// The `x-os-v1` (or legacy `os.v1`) extension of a framed check.
fn check_ext(req: &Value) -> Option<&Value> {
    let exts = req.pointer("/body/extensions");
    [OS_EXTENSION_KEY, LEGACY_EXTENSION_KEY].iter().find_map(|k| exts.and_then(|e| e.get(*k)))
}

/// A framed `check` from an allowed peer. Shadow: the policy answer as is. Enforce: the same
/// answer, written to the signed ledger first, with that line's id as `receipt_id`; no state or a
/// failed write is `kernel_unavailable` (fail closed). Errors that carry no receipt in the
/// contract (`bad_request`, `unsupported_version`) go back unchanged.
fn decide_check(req: &Value, peer: Option<u32>, store: Option<&Store>, now: u64, enforce: bool) -> Value {
    let mut answer = decide_framed(req);
    if !enforce || answer.get("ok") != Some(&json!(true)) {
        return answer;
    }
    let id = req.get("id").and_then(Value::as_str).unwrap_or("").to_string();
    let Some(store) = store else {
        return error_frame(id, AuthorityError::kernel_unavailable("enforce: check receipts need the state directory"));
    };
    let mut s = match store.lock() {
        Ok(a) => a,
        Err(_) => return error_frame(id, AuthorityError::kernel_unavailable("account store poisoned")),
    };
    let ext = check_ext(req);
    let field = |k: &str| ext.and_then(|e| e.get(k)).and_then(Value::as_str);
    let mut rec = Map::new();
    rec.insert("call".into(), "check".into());
    rec.insert("action_class".into(), field("action_class").unwrap_or("").into());
    rec.insert("autonomy_level".into(), field("autonomy_level").unwrap_or("ask_first").into());
    if let Some(a) = field("action").filter(|a| accounts::valid_bound(a)) {
        rec.insert("action".into(), a.into());
    }
    if let Some(h) = field("action_hash").filter(|h| tokens::is_content_hash(h)) {
        rec.insert("action_hash".into(), h.into());
    }
    let decision = answer.pointer("/body/decision").and_then(Value::as_str).unwrap_or("DENY").to_string();
    rec.insert("decision".into(), decision.into());
    rec.insert("reason".into(), answer.pointer("/body/reason").cloned().unwrap_or(Value::Null));
    rec.insert("peer".into(), peer.map_or(Value::Null, Value::from));
    rec.insert("mode".into(), "enforce".into());
    let (key, ledger, _) = s.parts();
    match ledger.append(key, rec, now) {
        Ok(receipt_id) => {
            answer["body"]["receipt_id"] = receipt_id.into();
            answer
        }
        Err(OpError::BadRequest(m)) | Err(OpError::Storage(m)) => {
            error_frame(id, AuthorityError::kernel_unavailable(format!("enforce: check receipt not written: {m}")))
        }
    }
}

/// A framed `check` from a peer [`peercred::may_check`] refuses.
fn refused_check(req: &Value) -> Value {
    let id = req.get("id").and_then(Value::as_str).unwrap_or("").to_string();
    let mut body = Map::new();
    body.insert("decision".into(), "DENY".into());
    body.insert("reason".into(), peercred::PEER_NOT_ALLOWED.into());
    body.insert("receipt_id".into(), Value::Null);
    ok_frame(id, body)
}

/// Route one framed request: `account.*`, `admit`, `token.*`, `receipt` and `verify` (protocol
/// v1) to the account store, `check` to the policy path (peer-gated), anything else fails closed.
fn handle_framed(req: &Value, peer: Option<u32>, store: Option<&Store>, now: u64) -> Value {
    let v1 = req.get("v") == Some(&json!(PROTOCOL_VERSION));
    match req.get("call").and_then(Value::as_str) {
        Some("admit") if v1 => decide_admit(req, peer, store, now),
        Some(call) if call.starts_with("account.") && v1 => decide_account(req, call, peer, store, now),
        Some(call @ ("token.mint" | "token.redeem" | "receipt" | "verify")) if v1 => decide_token(req, call, peer, store, now),
        Some("check") if !peercred::may_check(peer, peercred::own_uid()) => refused_check(req),
        Some("check") => decide_check(req, peer, store, now, enforce_on()),
        _ => decide_framed(req),
    }
}

fn serve_framed(mut reader: BufReader<UnixStream>, out: &mut UnixStream, peer: Option<u32>, store: Option<&Store>) {
    loop {
        let reply = match read_frame::<_, Value>(&mut reader) {
            Ok(req) => handle_framed(&req, peer, store, now_secs()),
            Err(FrameError::Json(_)) => bad(String::new(), ErrorCode::BadRequest, "not json"),
            Err(FrameError::TooLarge(_)) => {
                let _ = write_frame(out, &bad(String::new(), ErrorCode::FrameTooLarge, "max frame 1 MiB"));
                return;
            }
            Err(_) => return,
        };
        if write_frame(out, &reply).is_err() {
            return;
        }
    }
}

/// A first byte of `{` is the line protocol (init's self-check); anything else is a length frame.
fn serve(stream: UnixStream, store: Option<Store>) {
    let peer = peercred::peer_uid(&stream);
    let mut out = match stream.try_clone() {
        Ok(s) => s,
        Err(_) => return,
    };
    let mut reader = BufReader::new(stream);
    let first = match reader.fill_buf() {
        Ok(b) if !b.is_empty() => b[0],
        _ => return,
    };
    if first != b'{' {
        return serve_framed(reader, &mut out, peer, store.as_ref());
    }
    let own = peercred::own_uid();
    for line in reader.lines() {
        let Ok(line) = line else { return };
        if writeln!(out, "{}", decide_line(&line, peer, own)).is_err() {
            return;
        }
    }
}

fn main() {
    // CI only (step 163): the in-guest probe. Off unless the image is a CI image with the seed.
    if std::env::args().nth(1).as_deref() == Some("ci-enforce-probe") {
        std::process::exit(probe::run());
    }
    let mut path = "/run/allternit/authority.sock".to_string();
    let mut state_dir = "/state/authority".to_string();
    let mut pub_path = "/run/allternit/authority.pub".to_string();
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        let slot = match a.as_str() {
            "--socket" => &mut path,
            "--state" => &mut state_dir,
            "--pub" => &mut pub_path,
            "--enforce" => {
                ENFORCE.store(true, Ordering::Relaxed);
                continue;
            }
            _ => continue,
        };
        if let Some(p) = args.next() {
            *slot = p;
        }
    }
    eprintln!("authority: peercred on");
    if enforce_on() {
        eprintln!("authority: mode enforce (check receipts on, fail closed without state)");
    } else {
        eprintln!("authority: mode shadow (check answers without receipts)");
    }
    // Device accounts need the state partition. Without it they stay off (calls fail closed with
    // kernel_unavailable) and `check` is served as before.
    let store: Option<Store> = match Accounts::open(Path::new(&state_dir), argon2::Params::default()) {
        Ok(a) => {
            let vk = a.verifying_key();
            let pub_hex = format!("{}\n", accounts::hex(&vk.to_bytes()));
            match std::fs::write(&pub_path, pub_hex) {
                Ok(()) => {
                    let _ = std::fs::set_permissions(&pub_path, std::fs::Permissions::from_mode(0o644));
                    eprintln!("authority: device accounts on, key {} in {pub_path}", accounts::key_id(&vk));
                    eprintln!(
                        "authority: tokens on (ttl {} s, max {} s), receipts chain ok in {state_dir}",
                        tokens::DEFAULT_TTL_SECS,
                        tokens::MAX_TTL_SECS
                    );
                }
                Err(e) => eprintln!("authority: cannot write {pub_path}: {e}"),
            }
            Some(Arc::new(Mutex::new(a)))
        }
        Err(e) => {
            eprintln!("authority: device accounts off: {state_dir}: {e}");
            None
        }
    };
    let _ = std::fs::remove_file(&path);
    let listener = match UnixListener::bind(&path) {
        Ok(l) => l,
        Err(e) => {
            eprintln!("authority: cannot bind {path}: {e}");
            std::process::exit(1);
        }
    };
    // Clients (shell uid 902, init, desktop 903, loops 904) must connect, so the socket stays
    // 0666. Every op is gated per connection by the SO_PEERCRED uid, not by the socket mode.
    let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o666));
    eprintln!("authority: policy from allternit-authority, listening on {path}");
    for conn in listener.incoming() {
        if let Ok(c) = conn {
            let store = store.clone();
            std::thread::spawn(move || serve(c, store));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(s: &str) -> String {
        decide(s)["decision"].as_str().unwrap().to_string()
    }

    fn f(class: &str, level: Option<&str>) -> Value {
        let mut ext = json!({"action_class": class, "action_hash": null, "approval_token": null});
        if let Some(l) = level {
            ext["autonomy_level"] = json!(l);
        }
        let mut exts = Map::new();
        exts.insert(OS_EXTENSION_KEY.into(), ext);
        decide_framed(&json!({"v":1,"id":"1","call":"check","caller":{"kind":"service","principal":"s"},
            "body":{"extensions":exts}}))
    }

    #[test]
    fn line_allows_read_and_denies_human_only() {
        assert_eq!(d(r#"{"op":"check","class":"read"}"#), "allow");
        for c in ["money", "deploy", "client_message", "secret_new_host", "irreversible"] {
            assert_eq!(d(&format!(r#"{{"op":"check","class":"{c}"}}"#)), "deny");
        }
    }

    #[test]
    fn line_ask_rows_deny_and_app_install_asks_at_every_level() {
        assert_eq!(d(r#"{"op":"check","class":"file_write"}"#), "deny");
        for l in ["ask_first", "ask_risky", "full"] {
            let r = decide(&format!(r#"{{"op":"check","class":"app_install","autonomy_level":"{l}"}}"#));
            assert_eq!((r["decision"].as_str(), r["rule"].as_str()), (Some("deny"), Some("ask")));
        }
    }

    #[test]
    fn line_denies_malformed_and_unknown() {
        assert_eq!(d("nope"), "deny");
        assert_eq!(d(r#"{"op":"lease"}"#), "deny");
        assert_eq!(d(r#"{"op":"check"}"#), "deny");
        assert_eq!(d(r#"{"op":"check","class":"made_up"}"#), "deny");
    }

    #[test]
    fn framed_ui_layout_allow_money_deny_install_ask() {
        assert_eq!(f("ui_layout", Some("ask_first"))["body"]["decision"], "ALLOW");
        assert_eq!(f("money", Some("full"))["body"]["decision"], "DENY");
        assert_eq!(f("app_install", Some("full"))["body"]["decision"], "ASK");
        assert_eq!(f("ui_layout", None)["ok"], true);
    }

    fn acct(call: &str, body: Value, peer: Option<u32>, store: &Store) -> Value {
        let req = json!({"v":1,"id":"a1","call":call,"caller":{"kind":"service","principal":"desktop"},"body":body});
        handle_framed(&req, peer, Some(store), accounts::tests::NOW)
    }

    #[test]
    fn account_calls_from_other_uids_are_refused() {
        let store: Store = Arc::new(Mutex::new(accounts::tests::store()));
        for peer in [Some(902), Some(900), Some(1000), None] {
            let r = acct("account.create", json!({"name":"x","passcode":"2468"}), peer, &store);
            assert_eq!((r["ok"].as_bool(), r["body"]["decision"].as_str()), (Some(true), Some("DENY")), "{peer:?}");
            assert_eq!(r["body"]["reason"], "peer_not_allowed");
        }
        assert_eq!(acct("account.list", json!({}), Some(902), &store)["body"]["reason"], "peer_not_allowed");
        // Nothing was created by the refused calls; desktop and root get through.
        let list = acct("account.list", json!({}), Some(903), &store);
        assert_eq!(list["body"]["accounts"], json!([]));
        let made = acct("account.create", json!({"name":"Eoj","passcode":"2468"}), Some(0), &store);
        assert_eq!(made["body"]["decision"], "ALLOW");
        let id = made["body"]["account_id"].as_str().unwrap();
        let ok = acct("account.verify", json!({"account_id":id,"passcode":"2468"}), Some(903), &store);
        assert_eq!(ok["body"]["person_proof"]["account_id"], id);
        // `check` is unchanged for any peer.
        let check = handle_framed(&json!({"v":1,"id":"c","call":"check",
            "body":{"extensions":{"x-os-v1":{"action_class":"ui_layout"}}}}), Some(902), Some(&store), 0);
        assert_eq!(check["body"]["decision"], "ALLOW");
    }

    #[test]
    fn admit_goes_to_the_store_and_only_root_is_admitted() {
        let store: Store = Arc::new(Mutex::new(accounts::tests::store()));
        let made = acct("account.create", json!({"name":"Eoj","passcode":"2468"}), Some(903), &store);
        let id = made["body"]["account_id"].as_str().unwrap().to_string();
        let v = acct("account.verify", json!({"account_id":id,"passcode":"2468","bound":"os.install:nvme0n1"}), Some(903), &store);
        assert_eq!(v["body"]["person_proof"]["bound"], "os.install:nvme0n1");
        let proof = v["body"]["person_proof"]["proof"].as_str().unwrap().to_string();
        let body = json!({"action":"os.install:nvme0n1","person_proof":proof});
        let desk = acct("admit", body.clone(), Some(903), &store);
        assert_eq!((desk["body"]["decision"].as_str(), desk["body"]["reason"].as_str()), (Some("DENY"), Some("peer_not_allowed")));
        assert!(desk["body"]["receipt_id"].as_str().is_some(), "a refusal has a receipt");
        let root = acct("admit", body.clone(), Some(0), &store);
        assert_eq!(root["body"]["decision"], "ALLOW");
        assert_eq!(acct("admit", body, Some(0), &store)["body"]["reason"], "person_proof_used");
        // No state: fail closed.
        let off = handle_framed(&json!({"v":1,"id":"x","call":"admit","body":{"action":"os.install:sda"}}), Some(0), None, 0);
        assert_eq!(off["error"]["code"], "kernel_unavailable");
    }

    #[test]
    fn check_is_refused_for_unknown_uids_on_both_protocols() {
        let own = peercred::own_uid();
        let line = r#"{"op":"check","class":"read"}"#;
        assert_eq!(decide_line(line, Some(902), own)["decision"], "allow");
        assert_eq!(decide_line(line, Some(0), own)["decision"], "allow");
        for peer in [Some(4242), Some(901), None] {
            if peer == Some(own) {
                continue;
            }
            assert_eq!(decide_line(line, peer, own)["reason"], "peer_not_allowed", "{peer:?}");
            let r = handle_framed(&json!({"v":1,"id":"c","call":"check",
                "body":{"extensions":{"x-os-v1":{"action_class":"read"}}}}), peer, None, 0);
            assert_eq!((r["body"]["decision"].as_str(), r["body"]["reason"].as_str()), (Some("DENY"), Some("peer_not_allowed")));
        }
    }

    #[test]
    fn token_calls_route_to_the_store_and_fail_closed_without_state() {
        let store: Store = Arc::new(Mutex::new(accounts::tests::store()));
        let made = acct("account.create", json!({"name":"Eoj","passcode":"2468"}), Some(903), &store);
        let id = made["body"]["account_id"].as_str().unwrap().to_string();
        let v = acct("account.verify", json!({"account_id":id,"passcode":"2468","bound":"os.update:7"}), Some(903), &store);
        let proof = v["body"]["person_proof"]["proof"].as_str().unwrap().to_string();
        let mint = acct("token.mint", json!({"action":"os.update:7","action_class":"irreversible","subject":"desktop",
            "uid":903,"person_proof":proof}), Some(903), &store);
        assert_eq!(mint["body"]["decision"], "ALLOW", "{mint}");
        let token = mint["body"]["token"].as_str().unwrap().to_string();
        let rb = json!({"token":token,"action":"os.update:7","action_class":"irreversible","subject":"desktop"});
        assert_eq!(acct("token.redeem", rb.clone(), Some(903), &store)["body"]["reason"], "redeemed");
        assert_eq!(acct("token.redeem", rb, Some(903), &store)["body"]["reason"], "token_replayed");
        let loops = json!({"source":"os.loops.heal","action":"heal-desktop-fallback","record":"{}"});
        assert_eq!(acct("receipt", loops.clone(), Some(904), &store)["body"]["decision"], "ALLOW");
        assert_eq!(acct("receipt", loops, Some(903), &store)["body"]["reason"], "peer_not_allowed");
        let ver = acct("verify", json!({}), Some(903), &store);
        assert_eq!((ver["body"]["ok"].as_bool(), ver["body"]["lines"].as_u64()), (Some(true), Some(5)));
        let off = handle_framed(&json!({"v":1,"id":"x","call":"token.redeem","body":{}}), Some(903), None, 0);
        assert_eq!(off["error"]["code"], "kernel_unavailable");
    }

    fn chk(class: &str, level: &str) -> Value {
        json!({"v":1,"id":"c1","call":"check","caller":{"kind":"service","principal":"ci"},
            "body":{"extensions":{"x-os-v1":{"action_class":class,"autonomy_level":level,"action":"ci.enforce.write"}}}})
    }

    #[test]
    fn enforce_writes_a_receipt_for_every_check_and_keeps_the_decisions() {
        let store: Store = Arc::new(Mutex::new(accounts::tests::store()));
        let now = accounts::tests::NOW;
        let money = decide_check(&chk("money", "full"), Some(903), Some(&store), now, true);
        assert_eq!(money["body"]["decision"], "DENY", "{money}");
        assert!(money["body"]["receipt_id"].as_str().is_some_and(|r| r.starts_with("osr_")), "{money}");
        let ask = decide_check(&chk("file_write", "ask_first"), Some(903), Some(&store), now, true);
        assert_eq!(ask["body"]["decision"], "ASK");
        assert!(ask["body"]["receipt_id"].as_str().is_some());
        let read = decide_check(&chk("read", "ask_first"), Some(902), Some(&store), now, true);
        assert_eq!(read["body"]["decision"], "ALLOW");
        // Three check lines, and the chain still verifies.
        let ver = acct("verify", json!({}), Some(903), &store);
        assert_eq!((ver["body"]["ok"].as_bool(), ver["body"]["lines"].as_u64()), (Some(true), Some(3)), "{ver}");
        // A bad request has no receipt and is answered as before.
        let bad_req = decide_check(&chk("made_up", "full"), Some(903), Some(&store), now, true);
        assert_eq!(bad_req["error"]["code"], "bad_request");
        assert_eq!(acct("verify", json!({}), Some(903), &store)["body"]["lines"], 3);
    }

    #[test]
    fn enforce_fails_closed_without_state_and_shadow_answers_without_a_receipt() {
        let off = decide_check(&chk("read", "ask_first"), Some(903), None, 0, true);
        assert_eq!((off["ok"].as_bool(), off["error"]["code"].as_str()), (Some(false), Some("kernel_unavailable")));
        let shadow = decide_check(&chk("money", "full"), Some(903), None, 0, false);
        assert_eq!(shadow["body"]["decision"], "DENY");
        assert_eq!(shadow["body"]["receipt_id"], Value::Null);
        // The default (no --enforce) is shadow, and handle_framed follows it.
        assert!(!enforce_on());
        let routed = handle_framed(&chk("money", "full"), Some(903), None, 0);
        assert_eq!(routed["body"]["receipt_id"], Value::Null);
    }

    #[test]
    fn framed_reads_the_legacy_key_and_fails_closed() {
        let legacy = decide_framed(&json!({"v":1,"id":"1","call":"check",
            "body":{"extensions":{"os.v1":{"action_class":"ui_layout","autonomy_level":"ask_first"}}}}));
        assert_eq!(legacy["body"]["decision"], "ALLOW");
        let other = decide_framed(&json!({"v":1,"id":"2","call":"lease.acquire","body":{}}));
        assert_eq!(other["ok"], false);
        assert_eq!(other["error"]["code"], "kernel_unavailable");
        assert_eq!(decide_framed(&json!({"v":2,"id":"3","call":"check"}))["error"]["code"], "unsupported_version");
        assert_eq!(f("made_up", None)["error"]["code"], "bad_request");
    }
}
