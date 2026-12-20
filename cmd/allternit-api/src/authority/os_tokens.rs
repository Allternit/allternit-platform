//! AllternitOS device-passcode approval tokens inside allternit-api (PLAN-2026-12-19 D10, step 163).
//!
//! In the AllternitOS image (`ALLTERNIT_OS_HOST=1`) a person approves an `ask`-class action with
//! the device passcode, and os/authority (uid 900, `/run/allternit/authority.sock`) issues the
//! token. The sequence:
//!
//! 1. The tool call (or `/api/v1/os/*` route) runs without a token. In `enforce` mode [`super::check`]
//!    answers 403 `approval_required` (the usual refusal shape) plus `os_approval` from
//!    [`approval_hint`]: `action`, `action_class`, `subject`, `action_hash`, `uid` (903, the
//!    redeemer) and `bound` (= `action`).
//! 2. Electron main (uid 903) asks the person for the passcode and calls os/authority
//!    `account.verify {account_id, passcode, bound: <action>}`: a 60 s person proof bound to it.
//! 3. Electron main calls `token.mint {action, action_class, subject, uid: 903, action_hash,
//!    person_proof}`: a single-use `ost1.` token (TTL 300 s, at most 900 s), receipt in the
//!    os/authority ledger.
//! 4. The client retries the same call with `approval_token: "ost1...."`.
//! 5. [`super::check`] sees an `ost1.` token and calls [`redeem`] (`token.redeem`, from uid 903)
//!    inside the same check, right before it writes its own allow receipt. ALLOW runs the tool;
//!    any DENY reason (`token_replayed`, `token_expired`, `hash_mismatch`, ...) is a denial with a
//!    check receipt that names the os/authority receipt.
//!
//! **Why the redeem sits inside `check` and not in a separate call.** `check` is already the one
//! write-before-act point on every tool path (CONTRACT 2.1: a token is redeemed in the same call
//! that allows the action). Redeeming there leaves no window between spending the token and the
//! allow receipt, and every choke point gets it without new code. os/authority's own `check`
//! stays policy only (it does not redeem), so there is exactly one place a token is spent.
//!
//! Limits: only off the human-only classes. A passcode token never answers money, deploy,
//! client_message, secret_new_host or irreversible here; those keep the approval card with a
//! presence proof (and `admit` for install/update). Off the OS host an `ost1.` token is refused.

use std::path::PathBuf;

use allternit_authority::ErrorCode;
use serde_json::{json, Value};

/// The token profile os/authority mints (`os/authority/src/tokens.rs`).
pub const OS_TOKEN_PREFIX: &str = "ost1.";
/// Env override for the authority socket (the shell uses the same name).
pub const SOCKET_ENV: &str = "ALLTERNIT_AUTHORITY_SOCK";
pub const DEFAULT_SOCKET: &str = "/run/allternit/authority.sock";
/// The uid allternit-api runs as in the image (the Desktop's), so the uid every token is minted for.
pub const REDEEMER_UID: u32 = 903;
/// os/authority's default token life (CONTRACT 12.1).
pub const DEFAULT_TTL_SECS: u64 = 300;
#[cfg(unix)]
const IO_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(5);

/// A token from os/authority (not a SqlAuthority `ApprovalTokenV1`).
pub fn is_os_token(token: &str) -> bool {
    token.trim().starts_with(OS_TOKEN_PREFIX)
}

pub fn socket_path() -> PathBuf {
    std::env::var(SOCKET_ENV).ok().filter(|s| !s.trim().is_empty()).map_or_else(|| PathBuf::from(DEFAULT_SOCKET), PathBuf::from)
}

/// os/authority `accounts::valid_bound`: what a token's `action` (and the proof's `bound`) may be.
pub fn valid_action(a: &str) -> bool {
    !a.is_empty() && a.len() <= 96 && a.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'.' | b':' | b'-'))
}

/// os/authority `tokens::valid_subject`.
pub fn valid_subject(s: &str) -> bool {
    !s.is_empty() && s.len() <= 128 && s.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'.' | b':' | b'@' | b'/' | b'-'))
}

/// What a client needs to get a passcode token for this exact action, or `None` when the tool
/// name or the account id cannot be bound (then only the approval card applies).
pub fn approval_hint(action: &str, action_class: &str, subject: &str, action_hash: &str) -> Option<Value> {
    if !valid_action(action) || !valid_subject(subject) {
        return None;
    }
    Some(json!({
        "authority": "os",
        "action": action,
        "action_class": action_class,
        "subject": subject,
        "action_hash": action_hash,
        "uid": REDEEMER_UID,
        "bound": action,
        "ttl_secs": DEFAULT_TTL_SECS,
        "steps": [
            "account.verify {account_id, passcode, bound}",
            "token.mint {action, action_class, subject, uid, action_hash, person_proof}",
            "retry the same call with approval_token"
        ],
    }))
}

/// One redeem: the token and the binding the action has now.
pub struct RedeemBody<'a> {
    pub token: &'a str,
    pub action: &'a str,
    pub action_class: &'a str,
    pub subject: &'a str,
    pub action_hash: &'a str,
}

/// os/authority's answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Redeemed {
    Allow { receipt_id: String, token_id: String, approved_by: String },
    Deny { reason: String, receipt_id: Option<String> },
}

/// The framed `token.redeem` request.
pub fn redeem_request(b: &RedeemBody) -> Value {
    json!({
        "v": 1, "id": "redeem", "call": "token.redeem",
        "caller": {"kind": "service", "principal": "allternit-api"},
        "body": {"token": b.token.trim(), "action": b.action, "action_class": b.action_class,
                 "subject": b.subject, "action_hash": b.action_hash},
    })
}

/// The response envelope to a [`Redeemed`]; `Err` for a protocol error (treated as kernel
/// unavailable by the caller, so fail closed in enforce mode).
pub fn parse_redeem_answer(r: &Value) -> Result<Redeemed, String> {
    if r.get("ok") != Some(&json!(true)) {
        return Err(format!("os authority error: {}", r.get("error").cloned().unwrap_or(Value::Null)));
    }
    let body = r.get("body").ok_or("os authority answer has no body")?;
    let text = |k: &str| body.get(k).and_then(Value::as_str).map(str::to_string);
    match text("decision").as_deref() {
        Some("ALLOW") if text("reason").as_deref() == Some("redeemed") => Ok(Redeemed::Allow {
            receipt_id: text("receipt_id").ok_or("redeem ALLOW without a receipt")?,
            token_id: text("token_id").unwrap_or_default(),
            approved_by: text("approved_by").unwrap_or_default(),
        }),
        Some("DENY") => Ok(Redeemed::Deny { reason: text("reason").unwrap_or_else(|| "token_invalid".into()), receipt_id: text("receipt_id") }),
        _ => Err(format!("unexpected redeem answer: {body}")),
    }
}

/// `token.redeem` over the authority socket. Blocking (the check runs on a blocking thread).
#[cfg(unix)]
pub fn redeem(socket: &std::path::Path, b: &RedeemBody) -> Result<Redeemed, String> {
    use allternit_authority::framing::{read_frame, write_frame};
    let mut s = std::os::unix::net::UnixStream::connect(socket).map_err(|e| format!("connect {}: {e}", socket.display()))?;
    let _ = s.set_read_timeout(Some(IO_TIMEOUT));
    let _ = s.set_write_timeout(Some(IO_TIMEOUT));
    write_frame(&mut s, &redeem_request(b)).map_err(|e| format!("token.redeem write: {e:?}"))?;
    let r: Value = read_frame(&mut s).map_err(|e| format!("token.redeem read: {e:?}"))?;
    parse_redeem_answer(&r)
}

/// No AllternitOS authority off Unix (Windows Desktop): every `ost1.` token fails closed.
#[cfg(not(unix))]
pub fn redeem(_socket: &std::path::Path, _b: &RedeemBody) -> Result<Redeemed, String> {
    Err("the AllternitOS authority socket exists only on Unix".into())
}

/// The contract error code for an os/authority redeem DENY reason.
pub fn deny_code(reason: &str) -> ErrorCode {
    match reason {
        "token_expired" => ErrorCode::TokenExpired,
        "token_replayed" => ErrorCode::TokenReplayed,
        "hash_mismatch" => ErrorCode::HashMismatch,
        "peer_not_allowed" | "token_wrong_peer" => ErrorCode::ForbiddenCaller,
        _ => ErrorCode::TokenInvalid,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HASH: &str = "sha256:0000000000000000000000000000000000000000000000000000000000000000";

    #[test]
    fn only_ost1_tokens_go_to_the_os_authority() {
        assert!(is_os_token("ost1.abc"));
        assert!(is_os_token("  ost1.abc"));
        assert!(!is_os_token("atk1.abc"));
        assert!(!is_os_token(""));
    }

    #[test]
    fn the_hint_binds_the_action_and_refuses_unbindable_names() {
        let h = approval_hint("os.network.wifi.forget", "file_write", "user_owner", HASH).unwrap();
        assert_eq!((h["bound"].as_str(), h["uid"].as_u64()), (Some("os.network.wifi.forget"), Some(903)));
        assert_eq!(h["action_hash"], HASH);
        assert!(approval_hint("srv tool", "file_write", "user_owner", HASH).is_none(), "space in the tool name");
        assert!(approval_hint(&"a".repeat(97), "file_write", "user_owner", HASH).is_none());
        assert!(approval_hint("file.write", "file_write", "owner name", HASH).is_none(), "space in the subject");
    }

    #[test]
    fn deny_reasons_map_to_contract_codes() {
        assert_eq!(deny_code("token_replayed"), ErrorCode::TokenReplayed);
        assert_eq!(deny_code("token_expired"), ErrorCode::TokenExpired);
        assert_eq!(deny_code("hash_mismatch"), ErrorCode::HashMismatch);
        assert_eq!(deny_code("token_wrong_peer"), ErrorCode::ForbiddenCaller);
        assert_eq!(deny_code("whatever"), ErrorCode::TokenInvalid);
    }

    #[test]
    fn answers_are_parsed_strictly() {
        let allow = json!({"v":1,"id":"redeem","ok":true,"body":{"decision":"ALLOW","reason":"redeemed","receipt_id":"osr_1","token_id":"ost_1","approved_by":"acct_1"}});
        assert_eq!(
            parse_redeem_answer(&allow),
            Ok(Redeemed::Allow { receipt_id: "osr_1".into(), token_id: "ost_1".into(), approved_by: "acct_1".into() })
        );
        let deny = json!({"ok":true,"body":{"decision":"DENY","reason":"token_replayed","receipt_id":"osr_2"}});
        assert_eq!(parse_redeem_answer(&deny), Ok(Redeemed::Deny { reason: "token_replayed".into(), receipt_id: Some("osr_2".into()) }));
        assert!(parse_redeem_answer(&json!({"ok":true,"body":{"decision":"ALLOW","reason":"approved","receipt_id":"osr_3"}})).is_err(), "ALLOW must say redeemed");
        assert!(parse_redeem_answer(&json!({"ok":true,"body":{"decision":"ALLOW","reason":"redeemed"}})).is_err(), "no receipt, no allow");
        assert!(parse_redeem_answer(&json!({"ok":false,"error":{"code":"kernel_unavailable"}})).is_err());
    }

    /// The real framing over a real socket, against a stand-in authority that records the request.
    #[cfg(unix)]
    #[test]
    fn redeem_speaks_the_framed_protocol() {
        use allternit_authority::framing::{read_frame, write_frame};
        use std::os::unix::net::UnixListener;
        let dir = std::env::temp_dir().join(format!("os-tokens-{}-{}", std::process::id(), line!()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let sock = dir.join("authority.sock");
        let listener = UnixListener::bind(&sock).unwrap();
        let server = std::thread::spawn(move || {
            let (mut c, _) = listener.accept().unwrap();
            let req: Value = read_frame(&mut c).unwrap();
            let answer = json!({"v":1,"id":"redeem","ok":true,"body":{"decision":"DENY","reason":"hash_mismatch","receipt_id":"osr_9"}});
            write_frame(&mut c, &answer).unwrap();
            req
        });
        let body = RedeemBody { token: "ost1.x", action: "os.network.wifi.forget", action_class: "file_write", subject: "user_owner", action_hash: HASH };
        let got = redeem(&sock, &body).unwrap();
        assert_eq!(got, Redeemed::Deny { reason: "hash_mismatch".into(), receipt_id: Some("osr_9".into()) });
        let req = server.join().unwrap();
        assert_eq!((req["call"].as_str(), req["body"]["action"].as_str()), (Some("token.redeem"), Some("os.network.wifi.forget")));
        assert_eq!(req["body"]["action_hash"], HASH);
        // No authority: an error, which check treats as kernel_unavailable.
        assert!(redeem(&dir.join("missing.sock"), &body).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
