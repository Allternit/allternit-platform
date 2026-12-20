//! AllternitOS authority service. PID 1 starts it under its own uid; clients ask `check` over a
//! unix socket. Decisions come from the `allternit-authority` crate's policy table
//! (`policy::class_rule`, CONTRACT.md 4.2), not from a local rule list.
//!
//! This service has no approval-token store yet. It serves `check` (a human-only class is DENY,
//! never ALLOW without a redeemed token; an `ask` row is ASK), the device account calls below and
//! `admit`; every other call fails closed with `kernel_unavailable`.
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
mod receipts;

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
use std::sync::{Arc, Mutex};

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

/// Route one framed request: `account.*` and `admit` (protocol v1) to the account store,
/// everything else to the unchanged `check` path.
fn handle_framed(req: &Value, peer: Option<u32>, store: Option<&Store>, now: u64) -> Value {
    match req.get("call").and_then(Value::as_str) {
        Some("admit") if req.get("v") == Some(&json!(PROTOCOL_VERSION)) => decide_admit(req, peer, store, now),
        Some(call) if call.starts_with("account.") && req.get("v") == Some(&json!(PROTOCOL_VERSION)) => {
            decide_account(req, call, peer, store, now)
        }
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
    for line in reader.lines() {
        let Ok(line) = line else { return };
        if writeln!(out, "{}", decide(&line)).is_err() {
            return;
        }
    }
}

fn main() {
    let mut path = "/run/allternit/authority.sock".to_string();
    let mut state_dir = "/state/authority".to_string();
    let mut pub_path = "/run/allternit/authority.pub".to_string();
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        let slot = match a.as_str() {
            "--socket" => &mut path,
            "--state" => &mut state_dir,
            "--pub" => &mut pub_path,
            _ => continue,
        };
        if let Some(p) = args.next() {
            *slot = p;
        }
    }
    eprintln!("authority: peercred on");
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
    // Clients (shell uid 902, init, desktop 903) must connect, so the socket stays 0666. Account
    // calls are gated per connection by the SO_PEERCRED uid, not by the socket mode.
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
