//! `authority ci-enforce-probe`: the step 163 enforce sequence, run inside the guest (CI only).
//!
//! The desktop image runs this as the `enforce-probe` service (uid 903, the same uid as the
//! Desktop and its allternit-api, so the peer allow-lists are the real ones). It does anything only
//! when all three hold, else it prints `enforce-probe: off` and exits 0:
//!  * `/proc/cmdline` has `allternit.ci=1` (mkimage `--ci`; never a `--release` UKI),
//!  * there is no release marker (`/etc/allternit/release`, written by mkimage `--release`),
//!  * the CI seed `/run/esp/allternit/ci-enforce` exists (`passcode=<4-256 printable bytes>`),
//!    which only `qemu-boot.sh --enforce` writes, onto a throwaway copy of the CI disk.
//!
//! Why a probe and not the Desktop's own approval card: the image installs a released Desktop
//! (os/desktop/DESKTOP, v1.1.32), whose allternit-api predates the OS host routes and the `ost1`
//! token glue. Until a Desktop release carries them, this probe stands in for the Desktop: it
//! is uid 903 like Electron main (which calls `account.verify` and `token.mint`) and like
//! allternit-api (the redeemer). The calls and their order are the ones the Desktop makes.
//!
//! Sequence and the serial lines `qemu-boot.sh --enforce` gates on, in order:
//!  1. `check` money (autonomy full)              -> `enforce: money DENY receipt osr_...`
//!  2. `check` file_write for [`ACTION`]          -> `enforce: approval_required action=... receipt osr_...`
//!     then `enforce: approval card waiting (N s)` (the runner takes the report-only screendump)
//!  3. `account.list` / `account.create` (seed)   -> `enforce: ci account acct_...`
//!  4. `account.verify` bound=[`ACTION`]          -> `enforce: passcode ok, proof bound ...`
//!  5. `token.mint` (uid 903)                     -> `enforce: token minted ost_... receipt osr_...`
//!  6. `token.redeem`, then the action            -> `enforce: action ran ... receipt osr_...`
//!  7. `token.redeem` again                       -> `enforce: replay DENY token_replayed receipt osr_...`
//!  8. `verify`                                   -> `enforce: verify ok lines N`
//!  9. report only: the env allternit-api runs with -> `enforce: allternit-api ALLTERNIT_KERNEL_CHECK=...`
//! Then `enforce: done ok`, or `enforce: FAILED <why>` and `enforce: done FAILED` (exit 1).
//! The passcode and the token are never printed.

use allternit_authority::framing::{read_frame, write_frame};
use allternit_authority::OS_EXTENSION_KEY;
use serde_json::{json, Map, Value};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::time::Duration;

pub const SEED_PATH: &str = "/run/esp/allternit/ci-enforce";
pub const RELEASE_MARKER: &str = "/etc/allternit/release";
pub const SOCKET: &str = "/run/allternit/authority.sock";
/// The ask-class action the probe gets approved and then runs (class `file_write`).
pub const ACTION: &str = "ci.enforce.write";
pub const ACTION_CLASS: &str = "file_write";
pub const SUBJECT: &str = "ci-enforce-probe";
pub const ACCOUNT_NAME: &str = "CI";
/// The redeeming service: allternit-api's uid (and this probe's).
pub const REDEEMER_UID: u32 = 903;
/// How long the probe holds after the approval_required line, so the runner can take the
/// screendump of the D2 screen (report only).
pub const CARD_WAIT_SECS: u64 = 10;
/// How long to wait for the authority socket and for the allternit-api process.
const SOCKET_WAIT_SECS: u64 = 60;
/// With `allternit.ci.suspend=1` init suspends once, 10 s after READY. The probe waits this long
/// (awake time: the sleep clock stops while suspended) so the 60 s person proof and the steps are
/// not cut by the suspend.
pub const SUSPEND_SETTLE_SECS: u64 = 30;
const API_WAIT_SECS: u64 = 90;

/// The seed passcode: the first `passcode=` line, 4-256 printable ASCII bytes.
pub fn parse_seed(text: &str) -> Option<String> {
    let p = text.lines().find_map(|l| l.trim().strip_prefix("passcode="))?.trim();
    ((4..=256).contains(&p.len()) && p.bytes().all(|b| b.is_ascii_graphic())).then(|| p.to_string())
}

/// The passcode when the probe may run: a CI command line, no release marker, a valid seed.
pub fn enabled(cmdline: &str, release: bool, seed: Option<&str>) -> Option<String> {
    if release || !cmdline.split_whitespace().any(|w| w == "allternit.ci=1") {
        return None;
    }
    parse_seed(seed?)
}

/// `KEY=value` from a `/proc/<pid>/environ` blob (NUL-separated).
pub fn environ_value(environ: &[u8], key: &str) -> Option<String> {
    environ.split(|b| *b == 0).find_map(|kv| {
        let kv = std::str::from_utf8(kv).ok()?;
        let (k, v) = kv.split_once('=')?;
        (k == key).then(|| v.to_string())
    })
}

/// The framed check body for one class (with the probe's action name).
pub fn check_body(class: &str, autonomy: &str) -> Value {
    let mut exts = Map::new();
    exts.insert(
        OS_EXTENSION_KEY.into(),
        json!({"action_class": class, "autonomy_level": autonomy, "action": ACTION, "action_hash": null, "approval_token": null}),
    );
    json!({ "extensions": exts })
}

fn call(name: &str, body: Value) -> Result<Value, String> {
    let mut s = UnixStream::connect(SOCKET).map_err(|e| format!("{name}: connect {SOCKET}: {e}"))?;
    let _ = s.set_read_timeout(Some(Duration::from_secs(15)));
    let _ = s.set_write_timeout(Some(Duration::from_secs(15)));
    let req = json!({"v":1,"id":name,"call":name,"caller":{"kind":"service","principal":SUBJECT},"body":body});
    write_frame(&mut s, &req).map_err(|e| format!("{name}: write: {e:?}"))?;
    let r: Value = read_frame(&mut s).map_err(|e| format!("{name}: read: {e:?}"))?;
    if r.get("ok") != Some(&json!(true)) {
        return Err(format!("{name}: error {}", r.get("error").cloned().unwrap_or(Value::Null)));
    }
    Ok(r.get("body").cloned().unwrap_or(Value::Null))
}

fn s<'a>(v: &'a Value, k: &str) -> &'a str {
    v.get(k).and_then(Value::as_str).unwrap_or("")
}

/// `decision` and `reason` must be these; the receipt id comes back.
fn expect(step: &str, body: &Value, decision: &str, reason: Option<&str>) -> Result<String, String> {
    let rid = s(body, "receipt_id");
    if s(body, "decision") != decision || reason.is_some_and(|r| s(body, "reason") != r) || !rid.starts_with("osr_") {
        return Err(format!("{step}: expected {decision}{} with a receipt, got {body}", reason.map(|r| format!(" ({r})")).unwrap_or_default()));
    }
    Ok(rid.to_string())
}

fn wait_for_socket() -> Result<(), String> {
    for _ in 0..SOCKET_WAIT_SECS {
        if UnixStream::connect(SOCKET).is_ok() {
            return Ok(());
        }
        std::thread::sleep(Duration::from_secs(1));
    }
    Err(format!("no authority socket at {SOCKET} after {SOCKET_WAIT_SECS} s"))
}

fn account_id(passcode: &str) -> Result<String, String> {
    let list = call("account.list", json!({}))?;
    let rows = list.get("accounts").and_then(Value::as_array).cloned().unwrap_or_default();
    if let Some(row) = rows.iter().find(|r| s(r, "name") == ACCOUNT_NAME) {
        return Ok(s(row, "account_id").to_string());
    }
    if !rows.is_empty() {
        // A later account needs a person proof from an existing one; the CI disk copy is fresh.
        return Err(format!("{} device account(s) already exist and none is {ACCOUNT_NAME}", rows.len()));
    }
    let made = call("account.create", json!({"name": ACCOUNT_NAME, "passcode": passcode}))?;
    if s(&made, "decision") != "ALLOW" {
        return Err(format!("account.create: {made}"));
    }
    Ok(s(&made, "account_id").to_string())
}

fn steps(passcode: &str) -> Result<(), String> {
    wait_for_socket()?;

    // 1. Money: human-only, DENY on the check path, and a receipt in enforce mode.
    let money = call("check", check_body("money", "full"))?;
    let rid = expect("money check", &money, "DENY", None)?;
    eprintln!("enforce: money DENY receipt {rid}");

    // 2. An ask-class action without a token: ASK (approval_required), with a receipt.
    let ask = call("check", check_body(ACTION_CLASS, "ask_first"))?;
    let rid = expect("ask check", &ask, "ASK", None)?;
    eprintln!("enforce: approval_required action={ACTION} class={ACTION_CLASS} receipt {rid}");
    eprintln!("enforce: approval card waiting ({CARD_WAIT_SECS} s)");
    std::thread::sleep(Duration::from_secs(CARD_WAIT_SECS));

    // 3-4. The person: the CI device account and its passcode, bound to exactly this action.
    let account = account_id(passcode)?;
    eprintln!("enforce: ci account {account}");
    let v = call("account.verify", json!({"account_id": account, "passcode": passcode, "bound": ACTION}))?;
    let proof = v.pointer("/person_proof/proof").and_then(Value::as_str).ok_or_else(|| format!("account.verify: no proof ({})", s(&v, "reason")))?;
    if v.pointer("/person_proof/bound").and_then(Value::as_str) != Some(ACTION) {
        return Err("account.verify: the proof is not bound to the action".into());
    }
    eprintln!("enforce: passcode ok, proof bound {ACTION}");

    // 5. Mint: single use, for the redeeming uid.
    let mint = call(
        "token.mint",
        json!({"action": ACTION, "action_class": ACTION_CLASS, "subject": SUBJECT, "uid": REDEEMER_UID, "person_proof": proof}),
    )?;
    let rid = expect("token.mint", &mint, "ALLOW", Some("approved"))?;
    let token = s(&mint, "token").to_string();
    if !token.starts_with("ost1.") {
        return Err("token.mint: no ost1 token in the answer".into());
    }
    eprintln!("enforce: token minted {} (expires_at {}) receipt {rid}", s(&mint, "token_id"), mint["expires_at"]);

    // 6. Redeem right before acting, then act.
    let redeem = json!({"token": token, "action": ACTION, "action_class": ACTION_CLASS, "subject": SUBJECT});
    let r = call("token.redeem", redeem.clone())?;
    let rid = expect("token.redeem", &r, "ALLOW", Some("redeemed"))?;
    let home = std::env::var("HOME").unwrap_or_else(|_| "/tmp".into());
    let marker = Path::new(&home).join("ci-enforce-acted");
    std::fs::write(&marker, format!("{ACTION} {rid}\n")).map_err(|e| format!("action: write {}: {e}", marker.display()))?;
    eprintln!("enforce: action ran {ACTION} (redeemed, approved_by {}) receipt {rid}", s(&r, "approved_by"));

    // 7. The same token again: refused, with a receipt.
    let again = call("token.redeem", redeem)?;
    let rid = expect("replay", &again, "DENY", Some("token_replayed"))?;
    eprintln!("enforce: replay DENY token_replayed receipt {rid}");

    // 8. The whole ledger verifies.
    let ver = call("verify", json!({}))?;
    if ver.get("ok") != Some(&json!(true)) {
        return Err(format!("verify: chain broken: {}", ver.get("first_bad").cloned().unwrap_or(Value::Null)));
    }
    eprintln!("enforce: verify ok lines {} key {}", ver["lines"], s(&ver, "key_id"));
    Ok(())
}

/// Report only: the mode the running allternit-api got from the image's init table (through the
/// Desktop's environment). Same uid, so its environ is readable.
fn report_api_mode() {
    for _ in 0..API_WAIT_SECS {
        if let Ok(dir) = std::fs::read_dir("/proc") {
            for e in dir.flatten() {
                let p = e.path();
                let Ok(cmd) = std::fs::read(p.join("cmdline")) else { continue };
                let argv0 = cmd.split(|b| *b == 0).next().unwrap_or_default();
                if !String::from_utf8_lossy(argv0).ends_with("allternit-api") {
                    continue;
                }
                let mode = std::fs::read(p.join("environ")).ok().and_then(|env| environ_value(&env, "ALLTERNIT_KERNEL_CHECK"));
                eprintln!(
                    "enforce: allternit-api ALLTERNIT_KERNEL_CHECK={} pid {} (report only)",
                    mode.as_deref().unwrap_or("unset"),
                    e.file_name().to_string_lossy()
                );
                return;
            }
        }
        std::thread::sleep(Duration::from_secs(1));
    }
    eprintln!("enforce: allternit-api not seen in {API_WAIT_SECS} s (report only)");
}

/// The service entry point. 0 when off or when every step passed.
pub fn run() -> i32 {
    let cmdline = std::fs::read_to_string("/proc/cmdline").unwrap_or_default();
    let release = Path::new(RELEASE_MARKER).exists();
    let seed = std::fs::read_to_string(SEED_PATH).ok();
    let Some(passcode) = enabled(&cmdline, release, seed.as_deref()) else {
        eprintln!("enforce-probe: off");
        return 0;
    };
    eprintln!("enforce: probe start (uid {})", peer_uid_self());
    if cmdline.split_whitespace().any(|w| w == "allternit.ci.suspend=1") {
        eprintln!("enforce: waiting {SUSPEND_SETTLE_SECS} s for the CI suspend to pass");
        std::thread::sleep(Duration::from_secs(SUSPEND_SETTLE_SECS));
    }
    let result = steps(&passcode);
    report_api_mode();
    match result {
        Ok(()) => {
            eprintln!("enforce: done ok");
            0
        }
        Err(e) => {
            eprintln!("enforce: FAILED {e}");
            eprintln!("enforce: done FAILED");
            1
        }
    }
}

fn peer_uid_self() -> u32 {
    // SAFETY: getuid has no preconditions.
    unsafe { libc::getuid() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn runs_only_on_a_ci_image_with_the_seed() {
        let ci = "BOOT_IMAGE=x allternit.ci=1 allternit.ci.suspend=1";
        assert_eq!(enabled(ci, false, Some("passcode=246813\n")), Some("246813".into()));
        assert_eq!(enabled(ci, true, Some("passcode=246813")), None, "release image");
        assert_eq!(enabled("allternit.ci=10", false, Some("passcode=246813")), None, "no allternit.ci=1");
        assert_eq!(enabled("quiet", false, Some("passcode=246813")), None);
        assert_eq!(enabled(ci, false, None), None, "no seed");
    }

    #[test]
    fn seed_passcode_rules() {
        assert_eq!(parse_seed("# ci\npasscode=2468\n"), Some("2468".into()));
        assert_eq!(parse_seed("passcode=246"), None, "too short");
        assert_eq!(parse_seed("passcode=24 68"), None, "space");
        assert_eq!(parse_seed(&format!("passcode={}", "9".repeat(257))), None, "too long");
        assert_eq!(parse_seed("pin=2468"), None);
    }

    #[test]
    fn environ_values_are_read_exactly() {
        let env = b"HOME=/state/desktop\0ALLTERNIT_KERNEL_CHECK=enforce\0ALLTERNIT_KERNEL_CHECK_X=no\0";
        assert_eq!(environ_value(env, "ALLTERNIT_KERNEL_CHECK"), Some("enforce".into()));
        assert_eq!(environ_value(env, "HOME"), Some("/state/desktop".into()));
        assert_eq!(environ_value(env, "MISSING"), None);
    }

    #[test]
    fn check_body_carries_the_class_and_the_action() {
        let b = check_body("money", "full");
        assert_eq!(b["extensions"][OS_EXTENSION_KEY]["action_class"], "money");
        assert_eq!(b["extensions"][OS_EXTENSION_KEY]["action"], ACTION);
        // The authority's check reads exactly this shape.
        let req = json!({"v":1,"id":"c","call":"check","body":b});
        assert_eq!(crate::decide_framed(&req)["body"]["decision"], "DENY");
        let ask = json!({"v":1,"id":"c","call":"check","body":check_body(ACTION_CLASS, "ask_first")});
        assert_eq!(crate::decide_framed(&ask)["body"]["decision"], "ASK");
    }

    #[test]
    fn expect_needs_the_decision_the_reason_and_a_receipt() {
        let ok = json!({"decision":"DENY","reason":"token_replayed","receipt_id":"osr_1"});
        assert_eq!(expect("x", &ok, "DENY", Some("token_replayed")), Ok("osr_1".into()));
        assert!(expect("x", &ok, "DENY", Some("token_expired")).is_err());
        assert!(expect("x", &ok, "ALLOW", None).is_err());
        assert!(expect("x", &json!({"decision":"DENY","receipt_id":null}), "DENY", None).is_err(), "shadow answers have no receipt");
    }
}
