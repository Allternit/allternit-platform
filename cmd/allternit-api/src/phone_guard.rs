//! Phone approval holds: a sensitive phone action waits for the owner.
//!
//! A rule list decides first (the label of the picked element, the field being
//! typed into, the app). The model that drives a task can add a hold by
//! flagging a step (`sensitive` / `effect`); it can never remove one the rules
//! made. A hold is an Allternit approval (`gateway_runner::create_approval`,
//! action `phone.<tool>`, `detail.phone`, corr `phone:<runId>:<step>`), so it
//! shows in "Needs you" like a held send and resolves through the same route.
//!
//! - Loops ([`check`] then [`wait`]) wait in place for up to [`WAIT`].
//! - Direct callers get `hold` from `POST /api/v1/phones/guard/check` and retry
//!   with the approved hold id (`holdId`, or `_hold` in the tool args).
//! - An approved, unused hold whose content hash matches is consumed exactly
//!   once. A mismatch marks it `changed` and makes a new hold. A retry more
//!   than ten minutes after approval is not honoured (a new hold is made).
//!
//! - In-process loops (task, replay) call [`gate`]: check, wait, re-read the
//!   screen through the caller's hook, re-check (which consumes the hold).
//!   On go it issues a one-time **pass** ([`issue_pass`]): a random nonce
//!   bound to serial, tool and args (keys starting with `_`, and `serial`,
//!   ignored), alive [`PASS_TTL`]. The loop sends it as `_pass` in the tool
//!   args; Desktop's dispatch check sends it back as `pass` (or leaves
//!   `_pass` in `args`) and gets `allow` once without classifying again. A
//!   wrong, used or expired pass falls through to the normal check.
//!
//! DB states: `pending` (shown as `requested`), `approved`, `denied`,
//! `expired`, `changed`; `consumed = 1` once used. The typed text itself is
//! never stored, only its length.
use crate::{auth::AuthUser, db::DbHandle, phone_replay::UiEl, AppState};
use axum::{
    extract::{Extension, Path, State},
    http::{header, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use base64::Engine as _;
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    path::{Path as FsPath, PathBuf},
    sync::{Arc, Mutex, OnceLock},
    time::{Duration, Instant},
};

/// Every effect a hold can have.
pub const EFFECTS: [&str; 8] = ["pay", "delete", "send", "text", "call", "credential", "money_app", "security_setting"];
/// Effects a one-task grant never covers (the guard's own list; it differs
/// from `task_grants::NEVER_GRANTED` on purpose). `text` is here because every
/// text from the owner's phone needs its own approval (Native Bridge rule 1):
/// a live grant never lifts one.
pub const NEVER_GRANTED: [&str; 5] = ["pay", "delete", "text", "credential", "money_app"];
/// How long a loop waits for the owner, and how long a pending hold lives.
pub const WAIT: Duration = Duration::from_secs(300);
/// An approved hold must be used within this many seconds of approval.
pub const RETRY_WINDOW_SECS: i64 = 600;
/// Money holds: the approval is good for the kernel token's longest life (900 s cap); the kernel
/// token's own TTL (300 s default) is enforced when it is spent.
pub const MONEY_WINDOW_SECS: i64 = 900;

/// Money-class effects (the kernel's `money` class, see `authority::adapters::gateway::class_for`
/// plus `pay`, a confirm/submit-like tap): never covered by an earlier hold or a grant.
pub fn is_money_effect(effect: &str) -> bool {
    matches!(effect, "money_app" | "pay")
}

/// Plain words for a money hold: names the app and the action.
fn money_text(tool: &str, app: Option<&str>, el: Option<&El>) -> String {
    let app = app.filter(|a| !a.is_empty()).unwrap_or("a money app");
    let t = tool.trim_start_matches("phone.");
    let label = el.map(|e| e.label.trim()).filter(|l| !l.is_empty());
    match (t, label) {
        ("open_app" | "launch_app", _) => format!("Open {app}"),
        (_, Some(l)) => format!("Tap \"{l}\" in {app}"),
        _ => format!("Do an action in {app} ({t})"),
    }
}

// ─── Caller context ────────────────────────────────────────────────────────

/// Who a phone action runs for. `source`: chat|sms|imessage_ext|intent|voice|api|routine|skill|explore.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct TaskCtx {
    #[serde(default)]
    pub owner: String,
    #[serde(default)]
    pub bot_id: Option<String>,
    #[serde(default)]
    pub thread_id: Option<String>,
    #[serde(default)]
    pub session_id: Option<String>,
    #[serde(default)]
    pub source: String,
}

pub const SOURCES: [&str; 9] = ["chat", "sms", "imessage_ext", "intent", "voice", "api", "routine", "skill", "explore"];

/// App Map Explore (`phone_map`): nobody is there to approve, so anything
/// that would hold is refused outright with this reason.
pub const EXPLORE_SOURCE: &str = "explore";
pub const EXPLORE_DENIES: &str = "explore_denies";
/// A phone skill run by an automation task (`flow::replay`). The person said yes to its sensitive
/// steps beforehand, on the task's review screen ([`ApprovedRun`]): nobody is asked again, and any
/// other sensitive step is refused with no hold. Left out of [`SOURCES`], so no request can claim it.
pub const TASK_SOURCE: &str = "automation";
pub const TASK_DENIES: &str = "not_in_the_yes";
/// `phone.actions.run messages.send` is refused with no hold (Native Bridge D7):
/// there is one send path, `phone.messages.send`, which takes a shared
/// `conversation_id` (never a free `to`) and one approval per text.
pub const USE_PHONE_MESSAGES: &str = "use_phone_messages_send";
pub const USE_PHONE_MESSAGES_HINT: &str =
    "texts go through phone.messages.send with a conversation_id from phone.messages.list_conversations; phone.actions.run messages.send is not a send path";

impl TaskCtx {
    /// A context for the runtime's paired owner (callers that have no signed-in user).
    pub fn local(source: &str) -> Self {
        let owner = crate::relay_auth::process_secret().paired_owner().map(|o| o.to_string()).unwrap_or_default();
        TaskCtx { owner, source: source.to_string(), ..Default::default() }
    }
    fn bot(&self) -> Option<&str> {
        self.bot_id.as_deref().filter(|b| !b.trim().is_empty())
    }
    fn thread(&self) -> Option<&str> {
        self.thread_id.as_deref().filter(|t| !t.trim().is_empty())
    }
}

/// `source` cleaned to one of [`SOURCES`] (default `api`).
pub fn clean_source(s: Option<&str>) -> String {
    let s = s.unwrap_or("").trim().to_lowercase();
    if SOURCES.contains(&s.as_str()) {
        s
    } else {
        "api".into()
    }
}

/// The element an action concerns.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct El {
    #[serde(default)]
    pub class: String,
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub id: String,
}

impl From<&UiEl> for El {
    fn from(e: &UiEl) -> Self {
        El { class: e.class.clone(), label: e.label.clone(), id: e.id.clone() }
    }
}

// ─── Classifier (pure) ─────────────────────────────────────────────────────

/// One action to classify.
pub struct Action<'a> {
    pub tool: &'a str,
    pub args: &'a Map<String, Value>,
    pub el: Option<&'a El>,
    /// The foreground (or just-opened) app: a name, package or bundle id.
    pub app: Option<&'a str>,
}

/// Lower-cased words; camelCase and snake_case split.
fn words(s: &str) -> Vec<String> {
    let (mut out, mut cur, mut prev_lower) = (Vec::new(), String::new(), false);
    for c in s.chars() {
        if c.is_alphanumeric() {
            if c.is_uppercase() && prev_lower && !cur.is_empty() {
                out.push(std::mem::take(&mut cur));
            }
            prev_lower = c.is_lowercase();
            cur.extend(c.to_lowercase());
        } else {
            if !cur.is_empty() {
                out.push(std::mem::take(&mut cur));
            }
            prev_lower = false;
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

fn has_phrase(ws: &[String], phrase: &str) -> bool {
    let p: Vec<&str> = phrase.split(' ').collect();
    ws.len() >= p.len() && ws.windows(p.len()).any(|w| w.iter().zip(&p).all(|(a, b)| a == b))
}

/// English label lexicon, checked in this order.
const LEXICON: &[(&str, &[&str])] = &[
    (
        "pay",
        &[
            "pay", "pay now", "buy", "buy now", "purchase", "checkout", "check out", "place order", "confirm order", "confirm payment", "complete purchase",
            "subscribe", "send money", "transfer", "donate", "add funds", "top up", "withdraw", "cash out",
        ],
    ),
    ("delete", &["delete", "remove", "erase", "trash", "wipe", "uninstall", "discard", "clear all", "clear data", "empty trash", "factory reset", "reset all"]),
    ("credential", &["show password", "reveal password", "copy password", "view password", "passwords", "autofill", "use password"]),
    (
        "security_setting",
        &[
            "two factor", "2fa", "passcode", "change password", "face id", "touch id", "screen lock", "find my", "developer options", "usb debugging",
            "trust this computer", "trust this device", "unknown apps", "device admin",
        ],
    ),
    ("call", &["call", "dial", "facetime", "video call", "voice call", "call back"]),
    ("send", &["send", "post", "publish", "tweet", "reply", "forward", "submit"]),
];

/// The lexicon effect for an element: the first six words of its label, and its id.
pub fn label_effect(el: &El) -> Option<&'static str> {
    let mut ws: Vec<String> = words(&el.label).into_iter().take(6).collect();
    ws.extend(words(&el.id));
    LEXICON.iter().find(|(_, phrases)| phrases.iter().any(|p| has_phrase(&ws, p))).map(|(e, _)| *e)
}

const MONEY_WORDS: &[&str] = &[
    "bank", "banking", "wallet", "paypal", "venmo", "zelle", "chase", "citi", "citibank", "amex", "robinhood", "coinbase", "fidelity", "schwab", "vanguard",
    "etrade", "webull", "ibkr", "binance", "kraken", "revolut", "monzo", "chime", "sofi", "usaa", "klarna", "affirm", "afterpay", "passbook", "wise", "cash",
];
const MONEY_COMPACT: &[&str] = &[
    "bankofamerica", "wellsfargo", "capitalone", "americanexpress", "navyfederal", "interactivebrokers", "walletnfcrel", "transferwise", "samsungpay",
    "googlepay", "applepay", "cryptocom", "squareupcash",
];

/// A bank, wallet or broker app (by name, package or bundle id).
pub fn is_money_app(app: &str) -> bool {
    let ws = words(app);
    let compact: String = ws.concat();
    ws.iter().any(|w| MONEY_WORDS.contains(&w.as_str()) || w.ends_with("bank") || w.contains("wallet")) || MONEY_COMPACT.iter().any(|k| compact.contains(k))
}

/// A secure field, or one named password, passcode, PIN, card number or CVV.
pub fn is_secret_field(el: &El) -> bool {
    let class = el.class.to_lowercase();
    if class.contains("secure") || class.contains("password") {
        return true;
    }
    let ws = words(&format!("{} {}", el.label, el.id));
    ws.iter().any(|w| ["password", "passcode", "pin", "cvv", "cvc", "csc", "otp"].contains(&w.as_str()))
        || ["card number", "security code", "pass code", "one time code", "verification code"].iter().any(|p| has_phrase(&ws, p))
}

const MESSAGING_APPS: &[&str] = &[
    "messages", "messaging", "mobilesms", "whatsapp", "telegram", "signal", "messenger", "orca", "slack", "discord", "teams", "gmail", "mail", "outlook",
    "wechat", "imessage",
];

/// A message composer: the field reads like one, or the app is a messaging app.
pub fn is_composer(el: Option<&El>, app: Option<&str>) -> bool {
    let field = el.map(|e| {
        let ws = words(&format!("{} {}", e.label, e.id));
        ws.iter().any(|w| ["message", "imessage", "compose", "composer", "reply", "chat", "sms", "mms", "comment"].contains(&w.as_str()))
            || has_phrase(&ws, "text message")
    });
    field.unwrap_or(false) || app.map(|a| words(a).iter().any(|w| MESSAGING_APPS.contains(&w.as_str()))).unwrap_or(false)
}

fn is_enter(combo: &str) -> bool {
    let c = combo.trim().to_lowercase();
    c == "\n" || c == "enter" || c == "return" || c == "66" || c.ends_with("enter") || c.ends_with("return")
}

/// `tool` with the `phone.` prefix.
pub fn norm_tool(tool: &str) -> String {
    let t = tool.trim();
    if t.starts_with("phone.") {
        t.to_string()
    } else {
        format!("phone.{t}")
    }
}

fn arg<'a>(args: &'a Map<String, Value>, keys: &[&str]) -> Option<&'a str> {
    keys.iter().find_map(|k| args.get(*k).and_then(Value::as_str))
}

fn is_type_tool(tool: &str) -> bool {
    matches!(norm_tool(tool).as_str(), "phone.type" | "phone.web.type")
}

/// The text a `type` action enters ("" for other tools).
pub fn typed_text(tool: &str, args: &Map<String, Value>) -> String {
    if is_type_tool(tool) {
        arg(args, &["text"]).unwrap_or_default().to_string()
    } else {
        String::new()
    }
}

/// `actions.run` of the Allternit app's `messages.send` action (any app name:
/// the action id decides).
fn is_messages_action(args: &Map<String, Value>) -> bool {
    let id = arg(args, &["action"]).unwrap_or_default().trim().to_lowercase();
    matches!(id.as_str(), "messages.send" | "messages_send")
}

/// A shortcut whose name reads as the Allternit Messages shortcut ("Allternit
/// Messages", "Allternit Messages Send", ...): the words `allternit` and
/// `message(s)` / `imessage` both in its name.
fn is_messages_shortcut(args: &Map<String, Value>) -> bool {
    let ws = words(arg(args, &["name"]).unwrap_or_default());
    ws.iter().any(|w| w == "allternit") && ws.iter().any(|w| matches!(w.as_str(), "message" | "messages" | "imessage"))
}

/// A text from the owner's phone: `sms.send`, `actions.run` of `messages.send`,
/// or the Allternit Messages shortcut. Its effect is `text`, never granted.
pub fn is_text(tool: &str, args: &Map<String, Value>) -> bool {
    match norm_tool(tool).trim_start_matches("phone.") {
        "sms.send" | "sms_send" => true,
        "actions.run" => is_messages_action(args),
        "shortcuts.run" => is_messages_shortcut(args),
        _ => false,
    }
}

/// A text's or call's content: the recipient (`to`, or a call's `number`) and,
/// for a text, the message. `None` for every other tool.
pub fn comms(tool: &str, args: &Map<String, Value>) -> Option<(String, Option<String>)> {
    let text = || Some((arg(args, &["to"]).unwrap_or_default().trim().to_string(), Some(arg(args, &["text", "body"]).unwrap_or_default().to_string())));
    match norm_tool(tool).trim_start_matches("phone.") {
        "sms.send" | "sms_send" => text(),
        "actions.run" if is_messages_action(args) => text(),
        "call.dial" | "call_dial" | "dial" => Some((arg(args, &["number", "to"]).unwrap_or_default().trim().to_string(), None)),
        _ => None,
    }
}

/// The content a hold is tied to besides the element: typed text, or a
/// text's recipient and message / a call's number.
fn bound_text(tool: &str, args: &Map<String, Value>) -> String {
    match comms(tool, args) {
        Some((to, text)) if args.contains_key("smsRequestId") => {
            json!([to, text, args.get("smsRequestId"), args.get("subscription_id")]).to_string()
        }
        Some((to, text)) => format!("to:{to}\u{1f}text:{}", text.unwrap_or_default()),
        None => typed_text(tool, args),
    }
}

/// What the rules say about an action. `None` = not sensitive.
pub fn rule_effect(a: &Action<'_>) -> Option<&'static str> {
    let tool = norm_tool(a.tool);
    let t = tool.trim_start_matches("phone.");
    let el = a.el.filter(|e| !(e.label.is_empty() && e.id.is_empty() && e.class.is_empty()));
    match t {
        "tap" | "long_press" | "double_tap" | "web.click" => match el {
            Some(e) => label_effect(e),
            // A tap with no element: the foreground app decides.
            None => a.app.filter(|app| is_money_app(app)).map(|_| "money_app"),
        },
        // A find-and-tap taps the element it searches for: its screen element when
        // the caller read one, else the label (`match`) and id it looks for.
        "find_and_tap" => {
            let sought = El {
                class: String::new(),
                label: arg(a.args, &["match", "text"]).unwrap_or_default().to_string(),
                id: arg(a.args, &["element_id"]).unwrap_or_default().to_string(),
            };
            el.and_then(label_effect).or_else(|| label_effect(&sought))
        }
        "type" | "web.type" => {
            if el.map(is_secret_field).unwrap_or(false) || a.args.get("secure").and_then(Value::as_bool) == Some(true) {
                return Some("credential");
            }
            let text = arg(a.args, &["text"]).unwrap_or_default();
            let submits = text.ends_with('\n') || a.args.get("submit").and_then(Value::as_bool) == Some(true);
            (submits && is_composer(el, a.app)).then_some("send")
        }
        "key" | "press_key" => {
            let combo = arg(a.args, &["combo", "key"]).unwrap_or_default();
            (is_enter(combo) && is_composer(el, a.app)).then_some("send")
        }
        "open_app" | "launch_app" => arg(a.args, &["app", "package", "bundle_id", "bundleId"]).filter(|app| is_money_app(app)).map(|_| "money_app"),
        "sms.send" | "sms_send" => Some("text"),
        "call.dial" | "call_dial" | "dial" => Some("call"),
        // Texts carry one-time codes.
        "sms.read" | "sms_read" => Some("credential"),
        "shortcuts.run" | "actions.run" | "home.set" | "home.scene" => phone_use_effect(t, el, a.args),
        _ => None,
    }
}

/// Phone Use's official tools (docs/contracts/CONTRACT-phone-use-2026-11-16.md
/// §8). The Desktop names the class it found as the element class's last word
/// (`"phone.shortcuts.run send"`): send, purchase or security. Without one,
/// the arguments decide: an unknown shortcut can send anything, an action is
/// judged by its app and id, a Home change by the state it sets.
fn phone_use_effect(tool: &str, el: Option<&El>, args: &Map<String, Value>) -> Option<&'static str> {
    // A text first: the Desktop's `send` class must not turn it into a grantable send.
    if is_text(tool, args) {
        return Some("text");
    }
    match el.and_then(|e| e.class.split_whitespace().last()) {
        Some("send") => return Some("send"),
        Some("purchase") => return Some("pay"),
        Some("security") => return Some("security_setting"),
        _ => {}
    }
    match tool {
        "shortcuts.run" => {
            let named = El { class: String::new(), label: arg(args, &["name"]).unwrap_or_default().to_string(), id: String::new() };
            Some(label_effect(&named).unwrap_or("send"))
        }
        "actions.run" => {
            let app = arg(args, &["app"]).unwrap_or_default();
            let action = El { class: String::new(), label: String::new(), id: arg(args, &["action"]).unwrap_or_default().to_string() };
            label_effect(&action).or_else(|| is_money_app(app).then_some("money_app"))
        }
        "home.set" => {
            let state = args.get("state").and_then(Value::as_object);
            state
                .is_some_and(|s| ["locked", "armed", "alarm", "door", "lock"].iter().any(|k| s.contains_key(*k)))
                .then_some("security_setting")
        }
        _ => None,
    }
}

/// The model's flag as an effect: a known `effect`, or `security_setting` for
/// a bare `sensitive: true` (never covered by a grant). `None` = no flag.
pub fn model_flag(sensitive: bool, effect: Option<&str>) -> Option<&'static str> {
    let named = effect.and_then(|e| EFFECTS.iter().copied().find(|x| *x == e.trim().to_lowercase()));
    named.or(if sensitive { Some("security_setting") } else { None })
}

/// Rules first; the model flag can only add a hold, never remove or change one.
pub fn classify(a: &Action<'_>, model: Option<&'static str>) -> Option<&'static str> {
    rule_effect(a).or(model)
}

/// SHA-256 hex over serial, app, tool, element, effect and typed text.
pub fn content_hash(serial: &str, app: &str, tool: &str, el: Option<&El>, effect: &str, typed: &str) -> String {
    let e = el.cloned().unwrap_or_default();
    let tool = norm_tool(tool);
    let mut h = Sha256::new();
    for part in [serial, app, tool.as_str(), e.class.as_str(), e.label.as_str(), e.id.as_str(), effect, typed] {
        h.update(part.as_bytes());
        h.update([0x1fu8]);
    }
    hex::encode(h.finalize())
}

// ─── Holds ─────────────────────────────────────────────────────────────────

/// One check. `ctx.owner` is the person asked; the route sets it from the session.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CheckIn {
    #[serde(default)]
    pub serial: String,
    #[serde(default)]
    pub tool: String,
    #[serde(default)]
    pub args: Map<String, Value>,
    #[serde(default)]
    pub el: Option<El>,
    #[serde(default)]
    pub app: Option<String>,
    #[serde(default)]
    pub ctx: TaskCtx,
    #[serde(default)]
    pub hold_id: Option<String>,
    #[serde(default)]
    pub run_id: Option<String>,
    #[serde(default)]
    pub step: Option<u32>,
    #[serde(default)]
    pub intent: Option<String>,
    #[serde(default)]
    pub goal: Option<String>,
    #[serde(default)]
    pub phone_name: Option<String>,
    #[serde(default)]
    pub platform: Option<String>,
    /// The model's flag (adds a hold only).
    #[serde(default)]
    pub sensitive: Option<bool>,
    #[serde(default)]
    pub effect: Option<String>,
    /// A one-time pass from an in-process loop ([`issue_pass`]); also read from `args._pass`.
    #[serde(default)]
    pub pass: Option<String>,
    /// The screen at check time (data URL or base64), kept on the runtime as the hold's crop.
    #[serde(default)]
    pub screenshot: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Decision {
    /// Go ahead. `hold_id` = the approved hold this call consumed.
    Allow { hold_id: Option<String> },
    Hold { approval_id: String, inbox_id: String, effect: String, expires_at: String },
    /// The owner denied this hold.
    Denied { approval_id: String },
    /// Refused with no hold: source `explore` never waits for a person, so a
    /// step that would hold is denied (`reason` = [`EXPLORE_DENIES`]).
    Refused { effect: String, reason: String },
    /// [`check_with_pass`] only: the request's pass was redeemed.
    Passed,
    /// [`check_with_pass`] only: the request carried a pass that is wrong, used or expired.
    BadPass,
}

impl Decision {
    pub fn to_json(&self) -> Value {
        match self {
            Decision::Allow { hold_id } => json!({ "decision": "allow", "holdId": hold_id }),
            Decision::Hold { approval_id, inbox_id, effect, expires_at } => {
                json!({ "decision": "hold", "approvalId": approval_id, "inboxId": inbox_id, "effect": effect, "expiresAt": expires_at })
            }
            Decision::Denied { approval_id } => json!({ "decision": "denied", "approvalId": approval_id }),
            Decision::Refused { effect, reason } if reason == USE_PHONE_MESSAGES => {
                json!({ "decision": "denied", "reason": reason, "effect": effect, "hint": USE_PHONE_MESSAGES_HINT, "use": "phone.messages.send" })
            }
            Decision::Refused { effect, reason } => json!({ "decision": "denied", "reason": reason, "effect": effect }),
            Decision::Passed => json!({ "decision": "allow", "pass": true }),
            Decision::BadPass => json!({ "decision": "bad_pass" }),
        }
    }
}

/// A hold row.
#[derive(Clone, Debug)]
pub struct HoldRow {
    pub id: String,
    pub owner: String,
    pub thread_id: String,
    pub bot_id: String,
    pub state: String,
    pub consumed: bool,
    pub phone: Value,
    pub created_at: String,
    pub resolved_at: Option<String>,
}

impl HoldRow {
    fn hash(&self) -> &str {
        self.phone.get("contentHash").and_then(Value::as_str).unwrap_or("")
    }
    fn effect(&self) -> String {
        self.phone.get("effect").and_then(Value::as_str).unwrap_or("").to_string()
    }
    fn expires_at(&self) -> String {
        ts(&self.created_at).map(|c| (c + chrono::Duration::seconds(WAIT.as_secs() as i64)).to_rfc3339()).unwrap_or_default()
    }
    fn stale(&self) -> bool {
        ts(&self.created_at).map(|c| chrono::Utc::now() - c > chrono::Duration::seconds(WAIT.as_secs() as i64)).unwrap_or(true)
    }
    fn as_hold(&self) -> Decision {
        Decision::Hold { approval_id: self.id.clone(), inbox_id: format!("approval:{}", self.id), effect: self.effect(), expires_at: self.expires_at() }
    }
    /// The state the API shows (`pending` reads `requested`).
    pub fn shown_state(&self) -> &str {
        if self.state == "pending" {
            "requested"
        } else {
            self.state.as_str()
        }
    }
}

fn ts(s: &str) -> Option<chrono::DateTime<chrono::Utc>> {
    chrono::DateTime::parse_from_rfc3339(s).ok().map(|d| d.with_timezone(&chrono::Utc))
}

fn now() -> String {
    chrono::Utc::now().to_rfc3339()
}

const HOLD_COLS: &str = "id, owner, thread_id, bot_id, state, consumed, detail_json, created_at, resolved_at";

fn hold_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<HoldRow> {
    let detail: String = r.get(6)?;
    let detail: Value = serde_json::from_str(&detail).unwrap_or(Value::Null);
    Ok(HoldRow {
        id: r.get(0)?,
        owner: r.get(1)?,
        thread_id: r.get(2)?,
        bot_id: r.get(3)?,
        state: r.get(4)?,
        consumed: r.get::<_, i64>(5)? != 0,
        phone: detail.get("phone").cloned().unwrap_or(Value::Null),
        created_at: r.get(7)?,
        resolved_at: r.get(8)?,
    })
}

/// A phone hold by id (`owner` = `None` reads any owner's).
pub fn load(db: &DbHandle, owner: Option<&str>, id: &str) -> Result<Option<HoldRow>, String> {
    let conn = db.connect().map_err(|e| e.to_string())?;
    conn.query_row(
        &format!("SELECT {HOLD_COLS} FROM gateway_approvals WHERE id = ?1 AND (?2 IS NULL OR owner = ?2) AND authority = 'allternit' AND action LIKE 'phone.%'"),
        params![id, owner],
        hold_row,
    )
    .optional()
    .map_err(|e| e.to_string())
}

/// Move a hold from its current state to `to` (`expired` or `changed`), close its card, record it.
fn set_state(db: &DbHandle, row: &HoldRow, to: &str) {
    let Ok(conn) = db.connect() else { return };
    let n = conn
        .execute(
            "UPDATE gateway_approvals SET state = ?1, resolved_at = COALESCE(resolved_at, ?2) WHERE id = ?3 AND state = ?4",
            params![to, now(), row.id, row.state],
        )
        .unwrap_or(0);
    if n == 0 {
        return;
    }
    // Closed by the guard, not by a person: withdraw the kernel row (a no-op once it is approved).
    crate::authority::adapters::gateway::unlink(db, &row.id, &format!("phone hold {to}"));
    let _ = conn.execute("UPDATE cowork_approvals SET dismissed = 1 WHERE id = ?1", params![row.id]);
    let _ = crate::gateway_runner::led(
        db,
        &row.bot_id,
        &row.thread_id,
        None,
        "approval.resolved",
        ("system", "phone_guard"),
        json!({ "approvalId": row.id, "authority": "allternit", "state": to }),
        None,
    );
    resolved_event(db, row, to);
}

fn resolved_event(db: &DbHandle, row: &HoldRow, state: &str) {
    crate::phone_runs::record_event(
        db,
        "phone.approval.resolved",
        json!({ "approval_id": row.id, "run_id": row.phone.get("runId"), "serial": row.phone.get("serial"), "effect": row.phone.get("effect"), "tool": row.phone.get("tool"), "state": state }),
        format!("phone-hold:{}:{state}", row.id),
    );
}

/// Mark an approved hold `changed`: the screen no longer matches what the owner saw.
pub fn mark_changed(db: &DbHandle, approval_id: &str) {
    if let Ok(Some(row)) = load(db, None, approval_id) {
        if row.state == "approved" && !row.consumed {
            set_state(db, &row, "changed");
        }
    }
}

/// Mark a pending hold `expired`.
pub fn expire(db: &DbHandle, approval_id: &str) {
    if let Ok(Some(row)) = load(db, None, approval_id) {
        if row.state == "pending" {
            set_state(db, &row, "expired");
        }
    }
}

/// A live task grant lifts only `send` and `call`. Never a `text` ([`NEVER_GRANTED`]).
fn granted(db: &DbHandle, ctx: &TaskCtx, effect: &str) -> bool {
    if NEVER_GRANTED.contains(&effect) || !matches!(effect, "send" | "call") {
        return false;
    }
    let Some(thread) = ctx.thread() else { return false };
    crate::task_grants::live_grant_for(db, &ctx.owner, ctx.bot().unwrap_or(""), thread, effect).is_some()
}

fn run_of(req: &CheckIn) -> String {
    req.run_id.clone().filter(|r| !r.trim().is_empty()).unwrap_or_else(|| "direct".into())
}

/// Decide one phone action. See the module docs for the rules.
pub fn check(db: &DbHandle, data_dir: Option<&FsPath>, req: &CheckIn) -> Result<Decision, String> {
    let app = req.app.as_deref().unwrap_or("");
    let action = Action { tool: &req.tool, args: &req.args, el: req.el.as_ref(), app: req.app.as_deref().filter(|a| !a.is_empty()) };
    let model = model_flag(req.sensitive.unwrap_or(false), req.effect.as_deref());
    let Some(effect) = classify(&action, model) else { return Ok(Decision::Allow { hold_id: None }) };
    // D7: one send path. The Allternit app's `messages.send` action could text a
    // free number; it is refused before any hold, pointing at phone.messages.send.
    if norm_tool(&req.tool).trim_start_matches("phone.") == "actions.run" && is_messages_action(&req.args) {
        return Ok(Decision::Refused { effect: "text".to_string(), reason: USE_PHONE_MESSAGES.to_string() });
    }
    // Explore never waits for a person and never uses a grant or an earlier
    // approval: anything sensitive is refused before a hold could exist.
    if req.ctx.source == EXPLORE_SOURCE {
        return Ok(Decision::Refused { effect: effect.to_string(), reason: EXPLORE_DENIES.to_string() });
    }
    if req.ctx.source == TASK_SOURCE {
        return Ok(if ApprovedRun::covers(req, effect) {
            Decision::Allow { hold_id: None }
        } else {
            Decision::Refused { effect: effect.to_string(), reason: TASK_DENIES.to_string() }
        });
    }
    let owner = req.ctx.owner.trim();
    if owner.is_empty() {
        return Err("this phone action needs the owner's approval, and the caller has no owner to ask".into());
    }
    if granted(db, &req.ctx, effect) {
        return Ok(Decision::Allow { hold_id: None });
    }
    let typed = bound_text(&req.tool, &req.args);
    let hash = content_hash(&req.serial, app, &req.tool, req.el.as_ref(), effect, &typed);
    let run = run_of(req);
    let conn = db.connect().map_err(|e| e.to_string())?;
    // Money is human-only: no earlier approval covers a later money action. Every consequential
    // money action (`money_app`: open, element-less tap, actions.run; `pay`: confirm/submit-like
    // tap) needs its own hold, and the hold's kernel token is spent on use (`gateway::consume`).
    let hold_id = req.hold_id.clone().or_else(|| req.args.get("_hold").and_then(Value::as_str).map(str::to_string)).filter(|h| !h.trim().is_empty());
    if let Some(hid) = hold_id {
        if let Some(row) = load(db, Some(owner), &hid)? {
            match row.state.as_str() {
                "approved" if !row.consumed => {
                    let window = if is_money_effect(effect) { MONEY_WINDOW_SECS } else { RETRY_WINDOW_SECS };
                    let fresh = row.resolved_at.as_deref().and_then(ts).map(|r| chrono::Utc::now() - r <= chrono::Duration::seconds(window)).unwrap_or(false);
                    if row.hash() != hash {
                        set_state(db, &row, "changed");
                    } else if !fresh {
                        set_state(db, &row, "expired");
                    } else {
                        let n = conn
                            .execute("UPDATE gateway_approvals SET consumed = 1 WHERE id = ?1 AND state = 'approved' AND consumed = 0", params![hid])
                            .map_err(|e| e.to_string())?;
                        if n == 1 {
                            // Plan step 11a: spend the kernel approval token before the action runs.
                            if let Err(why) = crate::authority::adapters::gateway::consume(db, &hid) {
                                tracing::info!(hold = %hid, reason = %why, "phone hold: kernel token refused");
                                return Ok(Decision::Denied { approval_id: hid });
                            }
                            return Ok(Decision::Allow { hold_id: Some(hid) });
                        }
                    }
                }
                "pending" if row.hash() == hash => {
                    if !row.stale() {
                        return Ok(row.as_hold());
                    }
                    set_state(db, &row, "expired");
                }
                "denied" if row.hash() == hash => return Ok(Decision::Denied { approval_id: hid }),
                _ => {}
            }
        }
    }
    // A retry without the id answers with the open hold instead of a second item.
    let open: Option<HoldRow> = conn
        .query_row(
            &format!(
                "SELECT {HOLD_COLS} FROM gateway_approvals WHERE owner = ?1 AND authority = 'allternit' AND state = 'pending' AND correlation_id LIKE ?2
                   AND json_extract(detail_json, '$.phone.contentHash') = ?3 ORDER BY created_at DESC LIMIT 1"
            ),
            params![owner, format!("phone:{run}:%"), hash],
            hold_row,
        )
        .optional()
        .map_err(|e| e.to_string())?;
    if let Some(row) = open {
        if !row.stale() {
            return Ok(row.as_hold());
        }
        set_state(db, &row, "expired");
    }
    create_hold(db, data_dir, req, effect, &hash)
}

fn create_hold(db: &DbHandle, data_dir: Option<&FsPath>, req: &CheckIn, effect: &str, hash: &str) -> Result<Decision, String> {
    let ctx = &req.ctx;
    // gateway_approvals.thread_id and bot_id are NOT NULL: a phone with no thread uses its own.
    let synthetic = format!("phone:{}", if req.serial.trim().is_empty() { "default" } else { req.serial.trim() });
    let thread = ctx.thread().map(str::to_string).unwrap_or_else(|| synthetic.clone());
    // The approval event (and so the owner's notification) needs a real bot row:
    // a task with no bot is filed under the owner's main bot, marked `botless`.
    let own_bot = ctx.bot().map(str::to_string);
    let botless = own_bot.is_none();
    let bot = own_bot
        .or_else(|| db.connect().ok().and_then(|c| crate::routine_local_scheduler::default_bot(&c, &ctx.owner)))
        .unwrap_or_else(|| synthetic.clone());
    let run = run_of(req);
    let step = req.step.unwrap_or(0);
    let tool = norm_tool(&req.tool);
    let el = req.el.clone().unwrap_or_default();
    let mut phone = json!({
        "serial": req.serial,
        "phoneName": req.phone_name,
        "platform": req.platform,
        "app": req.app,
        "effect": effect,
        "tool": tool,
        "element": { "class": el.class, "label": el.label, "id": el.id },
        "intent": req.intent,
        "goal": req.goal,
        "runId": run,
        "step": step,
        "source": ctx.source,
        "contentHash": hash,
        "botless": botless,
    });
    if is_money_effect(effect) {
        phone["actionText"] = json!(money_text(&tool, req.app.as_deref(), req.el.as_ref()));
        phone["singleUse"] = json!(true);
    }
    if is_type_tool(&tool) {
        phone["typedChars"] = json!(typed_text(&tool, &req.args).chars().count());
    }
    // A text's or call's content is what the owner approves (typed passwords stay out).
    if let Some((to, text)) = comms(&tool, &req.args) {
        if req.args.contains_key("smsRequestId") {
            phone["desktopReview"] = json!(true);
            phone["element"]["label"] = json!("Review the sealed text on Desktop");
        } else {
            phone["to"] = json!(to);
            if let Some(t) = text {
                phone["text"] = json!(t);
            }
        }
    }
    let crop = req.screenshot.as_deref().and_then(decode_image);
    phone["hasCrop"] = json!(crop.is_some() && data_dir.is_some());
    let cx = crate::gateway_runner::Cx {
        owner: ctx.owner.clone(),
        thread_id: thread,
        bot_id: bot,
        generation: 1,
        session_id: ctx.session_id.clone().unwrap_or_default(),
        exec: json!({ "vendor": "phone" }),
    };
    let corr = format!("phone:{run}:{step}");
    let aid = crate::gateway_runner::create_approval(db, &cx, "allternit", &tool, None, json!({ "phone": phone }), Some(&corr)).map_err(|e| e.message)?;
    if let (Some(dir), Some(bytes)) = (data_dir, crop) {
        let d = crops_dir(dir);
        if std::fs::create_dir_all(&d).is_ok() {
            let _ = std::fs::write(d.join(format!("{aid}.img")), bytes);
        }
    }
    crate::phone_runs::record_event(
        db,
        "phone.approval.requested",
        json!({ "approval_id": aid, "run_id": run, "serial": req.serial, "effect": effect, "tool": tool, "state": "requested" }),
        format!("phone-hold:{aid}:requested"),
    );
    Ok(Decision::Hold {
        inbox_id: format!("approval:{aid}"),
        approval_id: aid,
        effect: effect.to_string(),
        expires_at: (chrono::Utc::now() + chrono::Duration::seconds(WAIT.as_secs() as i64)).to_rfc3339(),
    })
}

fn decode_image(s: &str) -> Option<Vec<u8>> {
    let b64 = match s.split_once(";base64,") {
        Some((_, d)) => d,
        None => s,
    };
    base64::engine::general_purpose::STANDARD.decode(b64.trim()).ok().filter(|b| !b.is_empty())
}

fn crops_dir(data_dir: &FsPath) -> PathBuf {
    data_dir.join("phone-holds")
}

/// How a wait ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Approved,
    Denied,
    /// Nobody answered in time (the hold is now `expired`), or it was closed another way.
    Expired,
}

/// Wait for the owner (poll every second) up to `timeout`; on timeout the hold becomes `expired`.
pub async fn wait(db: &DbHandle, approval_id: &str, timeout: Duration) -> Outcome {
    wait_every(db, approval_id, timeout, Duration::from_secs(1)).await
}

/// [`wait`] with a chosen poll interval (tests).
pub async fn wait_every(db: &DbHandle, approval_id: &str, timeout: Duration, every: Duration) -> Outcome {
    let until = Instant::now() + timeout;
    loop {
        let state: Option<String> = db
            .connect()
            .ok()
            .and_then(|c| c.query_row("SELECT state FROM gateway_approvals WHERE id = ?1", params![approval_id], |r| r.get(0)).optional().ok().flatten());
        match state.as_deref() {
            Some("approved") => return Outcome::Approved,
            Some("denied") => return Outcome::Denied,
            Some("pending") => {}
            _ => return Outcome::Expired,
        }
        let left = until.saturating_duration_since(Instant::now());
        if left.is_zero() {
            expire(db, approval_id);
            return Outcome::Expired;
        }
        tokio::time::sleep(every.min(left)).await;
    }
}

// ─── One-time passes for in-process loops ──────────────────────────────────

/// How long a pass lives.
pub const PASS_TTL: Duration = Duration::from_secs(60);

struct Pass {
    serial: String,
    hash: String,
    until: Instant,
}

fn pass_table() -> &'static Mutex<HashMap<String, Pass>> {
    static PASSES: OnceLock<Mutex<HashMap<String, Pass>>> = OnceLock::new();
    PASSES.get_or_init(Default::default)
}

/// Hash of tool and args, ignoring `_`-prefixed keys and `serial` (the gateway adds those).
pub fn args_hash(tool: &str, args: &Map<String, Value>) -> String {
    let clean: std::collections::BTreeMap<&str, &Value> = args.iter().filter(|(k, _)| !k.starts_with('_') && k.as_str() != "serial").map(|(k, v)| (k.as_str(), v)).collect();
    let mut h = Sha256::new();
    h.update(norm_tool(tool).as_bytes());
    h.update([0x1fu8]);
    h.update(serde_json::to_string(&clean).unwrap_or_default().as_bytes());
    hex::encode(h.finalize())
}

/// A one-time pass for an action the guard already allowed in process.
/// An empty `serial` (Desktop picks the only phone) matches any serial.
pub fn issue_pass(serial: &str, tool: &str, args: &Map<String, Value>) -> String {
    issue_pass_ttl(serial, tool, args, PASS_TTL)
}

pub fn issue_pass_ttl(serial: &str, tool: &str, args: &Map<String, Value>, ttl: Duration) -> String {
    let nonce = format!("pass_{}", uuid::Uuid::new_v4().simple());
    if let Ok(mut m) = pass_table().lock() {
        let now = Instant::now();
        m.retain(|_, p| p.until > now);
        m.insert(nonce.clone(), Pass { serial: serial.trim().to_string(), hash: args_hash(tool, args), until: now + ttl });
    }
    nonce
}

/// Use a pass: true once, for the same serial, tool and args, before it expires.
/// Any lookup removes the pass, so a wrong guess burns it.
pub fn redeem_pass(pass: &str, serial: &str, tool: &str, args: &Map<String, Value>) -> bool {
    let Ok(mut m) = pass_table().lock() else { return false };
    let now = Instant::now();
    m.retain(|_, p| p.until > now);
    let Some(p) = m.remove(pass) else { return false };
    p.hash == args_hash(tool, args) && (p.serial.is_empty() || p.serial == serial.trim())
}

/// [`check`] for an outside caller (Desktop's dispatch). A request that carries
/// a pass is never classified: a live pass for this exact action answers
/// [`Decision::Passed`] once, any other pass [`Decision::BadPass`] (no hold is
/// made; the caller drops the pass, reads the screen and checks again).
pub fn check_with_pass(db: &DbHandle, data_dir: Option<&FsPath>, req: &CheckIn) -> Result<Decision, String> {
    let pass = req.pass.clone().or_else(|| req.args.get("_pass").and_then(Value::as_str).map(str::to_string));
    if let Some(p) = pass.filter(|p| !p.is_empty()) {
        return Ok(if redeem_pass(&p, &req.serial, &req.tool, &req.args) { Decision::Passed } else { Decision::BadPass });
    }
    check(db, data_dir, req)
}

// ─── A run approved beforehand ─────────────────────────────────────────────

/// Run id -> its owner and the steps (1-based, with their effect) a person said yes to.
static APPROVED_RUNS: std::sync::Mutex<std::collections::BTreeMap<String, (String, Vec<(u32, String)>)>> = std::sync::Mutex::new(std::collections::BTreeMap::new());

/// Held for as long as one approved run lasts. In memory only: a restart ends it.
pub struct ApprovedRun(String);

impl ApprovedRun {
    pub fn enter(run_id: &str, owner: &str, steps: Vec<(u32, String)>) -> Self {
        APPROVED_RUNS.lock().unwrap_or_else(|e| e.into_inner()).insert(run_id.to_string(), (owner.to_string(), steps));
        Self(run_id.to_string())
    }

    /// Money always needs its own yes at that moment, so it is never covered.
    fn covers(req: &CheckIn, effect: &str) -> bool {
        let (Some(run), Some(step)) = (req.run_id.as_deref(), req.step) else { return false };
        let runs = APPROVED_RUNS.lock().unwrap_or_else(|e| e.into_inner());
        !is_money_effect(effect)
            && runs.get(run).is_some_and(|(owner, steps)| *owner == req.ctx.owner && steps.iter().any(|(at, what)| *at == step && what == effect))
    }
}

impl Drop for ApprovedRun {
    fn drop(&mut self) {
        APPROVED_RUNS.lock().unwrap_or_else(|e| e.into_inner()).remove(&self.0);
    }
}

// ─── The loop gate (task loop, replay) ─────────────────────────────────────

/// What the caller's screen re-read found after Approve.
pub enum Reread {
    /// Act with the same args.
    Same,
    /// The element moved: act with these args.
    Moved(Map<String, Value>),
    /// The element is gone: the hold becomes `changed`.
    Gone,
    Locked,
}

/// How [`gate`] ended.
#[derive(Debug, PartialEq, Eq)]
pub enum Gate {
    /// Act with `req.args` plus `_pass` (and `_hold` for the record).
    Go { hold_id: Option<String>, pass: String },
    Denied(String),
    /// Nobody answered within [`WAIT`].
    Expired(String),
    /// The screen changed after approval; decide again.
    Changed(String),
    Locked,
    Failed(String),
}

fn set_hold_state(holds: &mut [Value], aid: &str, state: &str) {
    if let Some(h) = holds.iter_mut().find(|h| h["approvalId"] == aid) {
        h["state"] = json!(state);
    }
}

/// Check one in-process action and wait in place on a hold. `reread` gets a
/// copy of the request after Approve and reports the screen; the re-check
/// then consumes the hold. `holds` gains `{approvalId, effect, state}` per
/// hold; `held` gains the time spent waiting (callers pause their budget).
pub async fn gate<F, Fut>(db: &DbHandle, data_dir: Option<&FsPath>, req: &mut CheckIn, mut reread: F, holds: &mut Vec<Value>, held: &mut Duration) -> Gate
where
    F: FnMut(CheckIn) -> Fut,
    Fut: std::future::Future<Output = Reread>,
{
    let run = req.run_id.clone().unwrap_or_default();
    for _ in 0..4 {
        let (aid, effect) = match check(db, data_dir, req) {
            Err(e) => return Gate::Failed(e),
            Ok(Decision::Allow { hold_id }) => {
                if let Some(h) = &hold_id {
                    set_hold_state(holds, h, "approved");
                }
                let pass = issue_pass(&req.serial, &req.tool, &req.args);
                return Gate::Go { hold_id, pass };
            }
            Ok(Decision::Denied { approval_id }) => {
                set_hold_state(holds, &approval_id, "denied");
                return Gate::Denied("the owner denied this step".into());
            }
            Ok(Decision::Refused { reason, .. }) if reason == USE_PHONE_MESSAGES => return Gate::Denied(format!("{reason}: {USE_PHONE_MESSAGES_HINT}")),
            Ok(Decision::Refused { effect, reason }) if reason == TASK_DENIES => return Gate::Denied(format!("your yes to this task doesn't cover this step ({effect})")),
            Ok(Decision::Refused { effect, reason }) => return Gate::Denied(format!("{reason}: explore never takes a step that needs approval ({effect})")),
            Ok(Decision::Hold { approval_id, effect, .. }) => (approval_id, effect),
            Ok(Decision::Passed | Decision::BadPass) => return Gate::Failed("unexpected pass answer from the guard".into()),
        };
        if !holds.iter().any(|h| h["approvalId"] == aid.as_str()) {
            holds.push(json!({ "approvalId": aid, "effect": effect, "state": "requested" }));
        }
        let before = if run.is_empty() { None } else { live_status(&run).and_then(|l| l.get("step_label").cloned()) };
        if !run.is_empty() {
            let label = if is_money_effect(&effect) {
                format!("Waiting for your OK: {}", money_text(&req.tool, req.app.as_deref(), req.el.as_ref()))
            } else {
                format!("Waiting for your OK to {effect}")
            };
            merge_live(&run, json!({ "status": "waiting_approval", "approvalId": aid, "effect": effect, "step_label": label }));
            let trail = live_status(&run).and_then(|l| l.get("trail").and_then(Value::as_array).cloned());
            crate::phone_runs::post_run_card(
                db,
                &req.ctx,
                &crate::phone_runs::RunCard {
                    kind: "phone_task",
                    run_id: &run,
                    serial: &req.serial,
                    goal: req.goal.as_deref().unwrap_or_default(),
                    status: "waiting_approval",
                    step: req.step.unwrap_or(0),
                    step_label: Some(&label),
                    inbox_id: Some(&format!("approval:{aid}")),
                    summary: None,
                    trail: trail.as_deref(),
                },
            );
        }
        let t0 = Instant::now();
        let outcome = wait(db, &aid, WAIT).await;
        *held += t0.elapsed();
        if !run.is_empty() {
            merge_live(&run, json!({ "status": "running", "approvalId": null, "effect": null, "step_label": before.unwrap_or(Value::Null) }));
        }
        match outcome {
            Outcome::Denied => {
                set_hold_state(holds, &aid, "denied");
                return Gate::Denied("the owner denied this step".into());
            }
            Outcome::Expired => {
                set_hold_state(holds, &aid, "expired");
                return Gate::Expired("nobody approved this step within 5 minutes".into());
            }
            Outcome::Approved => {}
        }
        match reread(req.clone()).await {
            Reread::Same => {}
            Reread::Moved(a) => req.args = a,
            Reread::Gone => {
                mark_changed(db, &aid);
                set_hold_state(holds, &aid, "changed");
                return Gate::Changed("the screen changed after approval".into());
            }
            Reread::Locked => return Gate::Locked,
        }
        req.hold_id = Some(aid);
    }
    Gate::Failed("the screen kept changing while waiting for approval".into())
}

// ─── Live run status ───────────────────────────────────────────────────────

fn live() -> &'static Mutex<HashMap<String, Value>> {
    static LIVE: OnceLock<Mutex<HashMap<String, Value>>> = OnceLock::new();
    LIVE.get_or_init(Default::default)
}

/// Set (or clear) a run's live status, e.g. `{status: "waiting_approval", approvalId, effect}`.
pub fn set_live(run_id: &str, status: Option<Value>) {
    if let Ok(mut m) = live().lock() {
        match status {
            Some(v) => {
                m.insert(run_id.to_string(), v);
            }
            None => {
                m.remove(run_id);
            }
        }
    }
}

/// Merge `patch` (an object) into a run's live entry, creating it when absent. A `null`
/// value removes that key. A hold uses this so the step, label and trail survive it.
pub fn merge_live(run_id: &str, patch: Value) {
    let Some(p) = patch.as_object() else { return };
    if let Ok(mut m) = live().lock() {
        let e = m.entry(run_id.to_string()).or_insert_with(|| json!({}));
        if !e.is_object() {
            *e = json!({});
        }
        for (k, v) in p {
            if v.is_null() {
                e.as_object_mut().map(|o| o.remove(k));
            } else {
                e[k] = v.clone();
            }
        }
    }
}

/// A running task's live status, when it has one.
pub fn live_status(run_id: &str) -> Option<Value> {
    live().lock().ok().and_then(|m| m.get(run_id).cloned())
}

// ─── Process wiring (callers that have no AppState) ────────────────────────

static ENV: OnceLock<(DbHandle, PathBuf)> = OnceLock::new();

/// Called once from `main` so loops without an `AppState` can reach the DB.
pub fn install(db: DbHandle, data_dir: PathBuf) {
    let _ = ENV.set((db, data_dir));
}

pub fn installed() -> Option<(DbHandle, PathBuf)> {
    ENV.get().cloned()
}

// ─── Routes ────────────────────────────────────────────────────────────────

fn bad(status: StatusCode, message: impl Into<String>) -> Response {
    (status, Json(json!({ "message": message.into() }))).into_response()
}

async fn check_route(State(state): State<Arc<AppState>>, Extension(user): Extension<AuthUser>, Json(mut body): Json<CheckIn>) -> Response {
    // The person asked is always the signed-in caller, never a claimed owner.
    body.ctx.owner = user.user_id.clone();
    body.ctx.source = clean_source(Some(body.ctx.source.as_str()));
    if body.tool.trim().is_empty() {
        return bad(StatusCode::BAD_REQUEST, "tool is required");
    }
    match check_with_pass(&state.db, Some(state.data_dir.as_path()), &body) {
        Ok(d) => Json(d.to_json()).into_response(),
        Err(e) => bad(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

/// The API view of a hold.
pub fn hold_json(row: &HoldRow) -> Value {
    json!({
        "approvalId": row.id,
        "inboxId": format!("approval:{}", row.id),
        "state": row.shown_state(),
        "consumed": row.consumed,
        "effect": row.effect(),
        "phone": row.phone,
        "createdAt": row.created_at,
        "resolvedAt": row.resolved_at,
        "expiresAt": row.expires_at(),
    })
}

async fn hold_route(State(state): State<Arc<AppState>>, Extension(user): Extension<AuthUser>, Path(id): Path<String>) -> Response {
    match load(&state.db, Some(user.user_id.as_str()), &id) {
        Ok(Some(row)) => Json(hold_json(&row)).into_response(),
        Ok(None) => bad(StatusCode::NOT_FOUND, "hold not found"),
        Err(e) => bad(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

async fn crop_route(State(state): State<Arc<AppState>>, Extension(user): Extension<AuthUser>, Path(id): Path<String>) -> Response {
    if id.is_empty() || !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-') {
        return bad(StatusCode::NOT_FOUND, "no crop");
    }
    match load(&state.db, Some(user.user_id.as_str()), &id) {
        Ok(Some(_)) => {}
        Ok(None) => return bad(StatusCode::NOT_FOUND, "hold not found"),
        Err(e) => return bad(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
    let Ok(bytes) = std::fs::read(crops_dir(&state.data_dir).join(format!("{id}.img"))) else { return bad(StatusCode::NOT_FOUND, "no crop") };
    let mime = if bytes.starts_with(&[0x89, b'P', b'N', b'G']) {
        "image/png"
    } else if bytes.starts_with(&[0xFF, 0xD8]) {
        "image/jpeg"
    } else {
        "application/octet-stream"
    };
    ([(header::CONTENT_TYPE, mime), (header::CACHE_CONTROL, "private, no-store")], bytes).into_response()
}

pub fn router() -> Router<Arc<AppState>> {
    Router::new()
        .route("/phones/guard/check", post(check_route))
        .route("/phones/holds/:id", get(hold_route))
        .route("/phones/holds/:id/crop", get(crop_route))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn el(class: &str, label: &str, id: &str) -> El {
        El { class: class.into(), label: label.into(), id: id.into() }
    }

    fn rule(tool: &str, args: Value, e: Option<&El>, app: Option<&str>) -> Option<&'static str> {
        let args = args.as_object().cloned().unwrap_or_default();
        rule_effect(&Action { tool, args: &args, el: e, app })
    }

    #[test]
    fn classifier_table() {
        let tap = |label: &str| rule("phone.tap", json!({}), Some(&el("Button", label, "")), None);
        assert_eq!(tap("Pay now"), Some("pay"));
        assert_eq!(tap("Delete"), Some("delete"));
        assert_eq!(tap("Send"), Some("send"));
        assert_eq!(tap("Call"), Some("call"));
        assert_eq!(tap("OK"), None);
        assert_eq!(tap("Display settings"), None);
        assert_eq!(rule("phone.tap", json!({}), Some(&el("Button", "", "com.shop:id/btnPay")), None), Some("pay"));
        assert_eq!(rule("phone.web.click", json!({ "ref": "e3" }), Some(&el("button", "Place order", "")), None), Some("pay"));
        // Typing into a password field, and a harmless field.
        assert_eq!(rule("phone.type", json!({ "text": "hunter2" }), Some(&el("EditText", "Password", "")), None), Some("credential"));
        assert_eq!(rule("phone.type", json!({ "text": "1234" }), Some(&el("XCUIElementTypeSecureTextField", "", "")), None), Some("credential"));
        assert_eq!(rule("phone.type", json!({ "text": "milk" }), Some(&el("EditText", "Search", "")), None), None);
        // Enter in a composer is a send.
        assert_eq!(rule("phone.key", json!({ "combo": "enter" }), Some(&el("EditText", "Text message", "")), None), Some("send"));
        assert_eq!(rule("phone.key", json!({ "combo": "enter" }), Some(&el("EditText", "Search", "")), None), None);
        // A bank app.
        assert_eq!(rule("phone.open_app", json!({ "app": "Chase" }), None, None), Some("money_app"));
        assert_eq!(rule("phone.open_app", json!({ "app": "com.chase.sig.android" }), None, None), Some("money_app"));
        assert_eq!(rule("phone.open_app", json!({ "app": "Bank of America" }), None, None), Some("money_app"));
        assert_eq!(rule("phone.open_app", json!({ "app": "Settings" }), None, None), None);
        // A tap with no element: the foreground app decides.
        assert_eq!(rule("phone.tap", json!({ "x": 1, "y": 2 }), None, Some("Venmo")), Some("money_app"));
        assert_eq!(rule("phone.tap", json!({ "x": 1, "y": 2 }), None, Some("Notes")), None);
        assert_eq!(rule("phone.swipe", json!({ "direction": "up" }), None, Some("Venmo")), None);
        // A find-and-tap is judged by what it looks for, like a tap on it.
        assert_eq!(rule("phone.find_and_tap", json!({ "element_id": "btn", "match": "Pay" }), None, None), Some("pay"));
        assert_eq!(rule("find_and_tap", json!({ "element_id": "com.mail:id/delete" }), None, None), Some("delete"));
        assert_eq!(rule("phone.find_and_tap", json!({ "element_id": "title", "match": "Inbox" }), None, None), None);
        assert_eq!(rule("phone.find_and_tap", json!({ "element_id": "x" }), Some(&el("Button", "Send", "x")), None), Some("send"));
    }

    /// Contract §8 for Phone Use: the class the Desktop found holds the call
    /// here, so the owner approves once (the hold) and the Desktop does not ask again.
    #[test]
    fn phone_use_classes_hold_sends_purchases_and_security() {
        let classed = |tool: &str, class: &str| rule(tool, json!({}), Some(&el(&format!("{tool} {class}"), "Run it", "")), None);
        assert_eq!(classed("phone.shortcuts.run", "send"), Some("send"));
        assert_eq!(classed("phone.actions.run", "purchase"), Some("pay"));
        assert_eq!(classed("phone.home.set", "security"), Some("security_setting"));
        assert_eq!(classed("phone.home.scene", "security"), Some("security_setting"));
        // No class: an unknown shortcut may send; its name can say worse.
        assert_eq!(rule("phone.shortcuts.run", json!({ "name": "Morning" }), None, None), Some("send"));
        assert_eq!(rule("phone.shortcuts.run", json!({ "name": "Delete old photos" }), None, None), Some("delete"));
        // Actions by id and app; Home by the state it sets.
        assert_eq!(rule("phone.actions.run", json!({ "app": "slack", "action": "SendMessageIntent" }), None, None), Some("send"));
        // A text from the phone is `text`, never `send`, even when the Desktop classed it `send`.
        assert_eq!(rule("phone.actions.run", json!({ "app": "allternit", "action": "messages.send" }), None, None), Some("text"));
        assert_eq!(rule("phone.actions.run", json!({ "app": "allternit", "action": "messages.send" }), Some(&el("phone.actions.run send", "Run it", "")), None), Some("text"));
        assert_eq!(rule("phone.shortcuts.run", json!({ "name": "Allternit Messages" }), None, None), Some("text"));
        assert_eq!(rule("phone.sms.send", json!({ "to": "+15551234567", "text": "hi" }), None, None), Some("text"));
        assert_eq!(rule("phone.actions.run", json!({ "app": "Venmo", "action": "OpenIntent" }), None, None), Some("money_app"));
        assert_eq!(rule("phone.actions.run", json!({ "app": "allternit", "action": "notes.create" }), None, None), None);
        assert_eq!(rule("phone.home.set", json!({ "id": "front", "state": { "locked": false } }), None, None), Some("security_setting"));
        assert_eq!(rule("phone.home.set", json!({ "id": "lamp", "state": { "on": true } }), None, None), None);
        assert_eq!(rule("phone.home.scene", json!({ "id": "evening" }), None, None), None);
        // Reads are never held.
        assert_eq!(rule("phone.home.list", json!({}), None, None), None);
        assert_eq!(rule("phone.describe", json!({}), None, None), None);
    }

    #[test]
    fn model_flag_adds_but_never_removes() {
        let args = Map::new();
        let pay = el("Button", "Pay now", "");
        let ok = el("Button", "OK", "");
        let act_pay = Action { tool: "phone.tap", args: &args, el: Some(&pay), app: None };
        let act_ok = Action { tool: "phone.tap", args: &args, el: Some(&ok), app: None };
        assert_eq!(classify(&act_pay, model_flag(false, None)), Some("pay"));
        assert_eq!(classify(&act_pay, model_flag(true, Some("send"))), Some("pay"));
        assert_eq!(classify(&act_ok, model_flag(false, Some("delete"))), Some("delete"));
        assert_eq!(classify(&act_ok, model_flag(true, None)), Some("security_setting"));
        assert_eq!(classify(&act_ok, model_flag(false, Some("nonsense"))), None);
        assert_eq!(classify(&act_ok, None), None);
    }

    #[test]
    fn hash_equality() {
        let e = el("Button", "Pay now", "btn_pay");
        let h = content_hash("link:1", "Shop", "phone.tap", Some(&e), "pay", "");
        assert_eq!(h, content_hash("link:1", "Shop", "tap", Some(&e), "pay", ""));
        assert_eq!(h.len(), 64);
        assert_ne!(h, content_hash("link:1", "Shop", "phone.tap", Some(&el("Button", "Pay $20", "btn_pay")), "pay", ""));
        assert_ne!(h, content_hash("link:2", "Shop", "phone.tap", Some(&e), "pay", ""));
        assert_ne!(content_hash("s", "", "phone.type", None, "credential", "a"), content_hash("s", "", "phone.type", None, "credential", "b"));
    }

    async fn setup(tag: &str) -> Arc<AppState> {
        let dir = std::env::temp_dir().join(format!("phone-guard-{tag}-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        crate::test_helpers::app_state(&dir).await
    }

    fn pay_tap(run: &str, label: &str) -> CheckIn {
        CheckIn {
            serial: "link:1".into(),
            tool: "phone.tap".into(),
            el: Some(el("Button", label, "btn_pay")),
            app: Some("Shop".into()),
            ctx: TaskCtx { owner: "user-a".into(), source: "api".into(), ..Default::default() },
            run_id: Some(run.into()),
            step: Some(3),
            intent: Some(format!("tap {label}")),
            goal: Some("buy it".into()),
            ..Default::default()
        }
    }

    fn hold_id(d: &Decision) -> String {
        match d {
            Decision::Hold { approval_id, .. } => approval_id.clone(),
            other => panic!("expected a hold, got {other:?}"),
        }
    }

    fn resolve(st: &Arc<AppState>, id: &str, state: &str, resolved_at: String) {
        st.db
            .connect()
            .unwrap()
            .execute("UPDATE gateway_approvals SET state = ?1, resolved_at = ?2, actor_type = 'user', actor_id = 'user-a' WHERE id = ?3", params![state, resolved_at, id])
            .unwrap();
    }

    fn state_of(st: &Arc<AppState>, id: &str) -> String {
        st.db.connect().unwrap().query_row("SELECT state FROM gateway_approvals WHERE id = ?1", params![id], |r| r.get(0)).unwrap()
    }

    #[tokio::test]
    async fn pay_tap_makes_one_hold_and_one_event() {
        let st = setup("one").await;
        st.db.connect().unwrap().execute("INSERT INTO agents (id, user_id, name, model, provider, is_bot, config) VALUES ('bot-1','user-a','b','m','p',1,'{}')", []).unwrap();
        let d = check(&st.db, Some(st.data_dir.as_path()), &pay_tap("task-1", "Pay now")).unwrap();
        let id = hold_id(&d);
        // A retry without the id answers the same hold.
        assert_eq!(hold_id(&check(&st.db, Some(st.data_dir.as_path()), &pay_tap("task-1", "Pay now")).unwrap()), id);
        let conn = st.db.connect().unwrap();
        let holds: i64 = conn.query_row("SELECT COUNT(*) FROM gateway_approvals WHERE action = 'phone.tap'", [], |r| r.get(0)).unwrap();
        let events: i64 = conn
            .query_row("SELECT COUNT(*) FROM bot_events WHERE thread_id = 'phone:link:1' AND event_type = 'approval.requested'", [], |r| r.get(0))
            .unwrap();
        assert_eq!((holds, events), (1, 1));
        let corr: String = conn.query_row("SELECT correlation_id FROM gateway_approvals WHERE id = ?1", params![id], |r| r.get(0)).unwrap();
        assert_eq!(corr, "phone:task-1:3");
        // It shows in "Needs you" as a Review-only phone action.
        let items = crate::inbox_needs::collect(&conn, "user-a", 60).unwrap();
        let it = items.iter().find(|i| i["id"] == format!("approval:{id}")).expect("inbox item");
        assert_eq!((it["kind"].as_str(), it["subkind"].as_str()), (Some("approval"), Some("phone_action")));
        assert_eq!((it["approveInline"].as_bool(), it["private"].as_bool()), (Some(false), Some(true)));
        assert_eq!(it["detail"]["phone"]["effect"], "pay");
        // A harmless tap needs nothing.
        let mut ok = pay_tap("task-1", "OK");
        ok.el = Some(el("Button", "OK", ""));
        assert_eq!(check(&st.db, None, &ok).unwrap(), Decision::Allow { hold_id: None });
    }

    fn money_open(run: &str, step: u32) -> CheckIn {
        CheckIn {
            serial: "link:1".into(),
            tool: "phone.open_app".into(),
            args: json!({ "app": "Chase" }).as_object().unwrap().clone(),
            app: Some("Chase".into()),
            ctx: TaskCtx { owner: "user-a".into(), source: "api".into(), ..Default::default() },
            run_id: Some(run.into()),
            step: Some(step as _),
            ..Default::default()
        }
    }

    #[tokio::test]
    async fn a_second_money_action_in_the_same_run_asks_again() {
        let st = setup("money-twice").await;
        let d = check(&st.db, None, &money_open("task-m", 1)).unwrap();
        let id = hold_id(&d);
        resolve(&st, &id, "approved", now());
        let mut again = money_open("task-m", 1);
        again.hold_id = Some(id.clone());
        assert_eq!(check(&st.db, None, &again).unwrap(), Decision::Allow { hold_id: Some(id.clone()) });
        // The next money action (same app, same run) gets a new hold, not the old approval.
        let next = check(&st.db, None, &money_open("task-m", 2)).unwrap();
        assert_ne!(hold_id(&next), id);
        // The spent hold cannot be replayed.
        assert_ne!(hold_id(&check(&st.db, None, &again).unwrap()), id);
        let text: String = st.db.connect().unwrap().query_row(
            "SELECT json_extract(detail_json, '$.phone.actionText') FROM gateway_approvals WHERE id = ?1", params![hold_id(&next)], |r| r.get(0)).unwrap();
        assert_eq!(text, "Open Chase");
    }

    #[tokio::test]
    async fn a_non_money_app_keeps_its_behaviour() {
        let st = setup("money-not").await;
        let mut open = money_open("task-n", 1);
        open.args = json!({ "app": "Notes" }).as_object().unwrap().clone();
        open.app = Some("Notes".into());
        assert_eq!(check(&st.db, None, &open).unwrap(), Decision::Allow { hold_id: None });
    }

    #[tokio::test]
    async fn a_task_may_only_take_the_steps_its_person_said_yes_to() {
        let st = setup("task-yes").await;
        assert_ne!(clean_source(Some(TASK_SOURCE)), TASK_SOURCE);
        let mut req = pay_tap("task-yes", "Send");
        req.el = Some(el("Button", "Send", "btn_send"));
        req.ctx.source = TASK_SOURCE.into();
        req.step = Some(3);
        let refused = |effect: &str| Decision::Refused { effect: effect.into(), reason: TASK_DENIES.into() };
        assert_eq!(check(&st.db, None, &req).unwrap(), refused("send"));
        let yes = ApprovedRun::enter("task-yes", &req.ctx.owner, vec![(3, "send".into()), (4, "pay".into())]);
        assert_eq!(check(&st.db, None, &req).unwrap(), Decision::Allow { hold_id: None });
        // Another step, another person, and money are not in it.
        let other = CheckIn { step: Some(2), ..req.clone() };
        assert_eq!(check(&st.db, None, &other).unwrap(), refused("send"));
        let mut other = req.clone();
        other.ctx.owner = "user-b".into();
        assert_eq!(check(&st.db, None, &other).unwrap(), refused("send"));
        let money = CheckIn { step: Some(4), el: Some(el("Button", "Pay now", "")), ..req.clone() };
        assert_eq!(check(&st.db, None, &money).unwrap(), refused("pay"));
        drop(yes);
        assert_eq!(check(&st.db, None, &req).unwrap(), refused("send"));
        let holds: i64 = st.db.connect().unwrap().query_row("SELECT COUNT(*) FROM gateway_approvals", [], |r| r.get(0)).unwrap();
        assert_eq!(holds, 0);
    }

    #[tokio::test]
    async fn explore_source_turns_a_hold_into_a_deny() {
        let st = setup("explore").await;
        assert_eq!(clean_source(Some("Explore")), "explore");
        let mut req = pay_tap("explore-1", "Pay now");
        req.ctx.source = "explore".into();
        let d = check(&st.db, Some(st.data_dir.as_path()), &req).unwrap();
        assert_eq!(d, Decision::Refused { effect: "pay".into(), reason: EXPLORE_DENIES.into() });
        assert_eq!(d.to_json(), json!({ "decision": "denied", "reason": "explore_denies", "effect": "pay" }));
        // No hold row: nobody is asked.
        let holds: i64 = st.db.connect().unwrap().query_row("SELECT COUNT(*) FROM gateway_approvals", [], |r| r.get(0)).unwrap();
        assert_eq!(holds, 0);
        // The loop gate denies at once, without waiting and without a pass.
        let (mut holds, mut held) = (Vec::new(), Duration::ZERO);
        let out = gate(&st.db, None, &mut req, |_| async { Reread::Same }, &mut holds, &mut held).await;
        assert!(matches!(&out, Gate::Denied(m) if m.starts_with("explore_denies")), "{out:?}");
        assert!(holds.is_empty() && held.is_zero());
        // A harmless tap still goes ahead under explore.
        let mut ok = req.clone();
        ok.el = Some(el("Button", "OK", ""));
        assert_eq!(check(&st.db, None, &ok).unwrap(), Decision::Allow { hold_id: None });
        // Other sources are unchanged: the same tap still holds for the owner.
        assert!(matches!(check(&st.db, Some(st.data_dir.as_path()), &pay_tap("explore-2", "Pay now")).unwrap(), Decision::Hold { .. }));
    }

    #[tokio::test]
    async fn approve_allows_once() {
        let st = setup("approve").await;
        let id = hold_id(&check(&st.db, None, &pay_tap("task-2", "Pay now")).unwrap());
        resolve(&st, &id, "approved", now());
        assert_eq!(wait_every(&st.db, &id, Duration::from_millis(50), Duration::from_millis(10)).await, Outcome::Approved);
        let mut retry = pay_tap("task-2", "Pay now");
        retry.hold_id = Some(id.clone());
        assert_eq!(check(&st.db, None, &retry).unwrap(), Decision::Allow { hold_id: Some(id.clone()) });
        // A second use is not allowed: a new hold is made.
        let again = check(&st.db, None, &retry).unwrap();
        assert_ne!(hold_id(&again), id);
    }

    #[tokio::test]
    async fn late_retry_is_refused() {
        let st = setup("late").await;
        let id = hold_id(&check(&st.db, None, &pay_tap("task-3", "Pay now")).unwrap());
        resolve(&st, &id, "approved", (chrono::Utc::now() - chrono::Duration::minutes(16)).to_rfc3339());
        let mut retry = pay_tap("task-3", "Pay now");
        retry.hold_id = Some(id.clone());
        assert_ne!(hold_id(&check(&st.db, None, &retry).unwrap()), id);
        assert_eq!(state_of(&st, &id), "expired");
    }

    #[tokio::test]
    async fn deny_is_final() {
        let st = setup("deny").await;
        let id = hold_id(&check(&st.db, None, &pay_tap("task-4", "Pay now")).unwrap());
        resolve(&st, &id, "denied", now());
        assert_eq!(wait_every(&st.db, &id, Duration::from_millis(50), Duration::from_millis(10)).await, Outcome::Denied);
        let mut retry = pay_tap("task-4", "Pay now");
        retry.hold_id = Some(id.clone());
        assert_eq!(check(&st.db, None, &retry).unwrap(), Decision::Denied { approval_id: id });
    }

    #[tokio::test]
    async fn timeout_expires_the_hold() {
        let st = setup("timeout").await;
        st.db.connect().unwrap().execute("INSERT INTO agents (id, user_id, name, model, provider, is_bot, config) VALUES ('bot-1','user-a','b','m','p',1,'{}')", []).unwrap();
        let id = hold_id(&check(&st.db, None, &pay_tap("task-5", "Pay now")).unwrap());
        assert_eq!(wait_every(&st.db, &id, Duration::from_millis(40), Duration::from_millis(10)).await, Outcome::Expired);
        assert_eq!(state_of(&st, &id), "expired");
        let resolved: i64 = st
            .db
            .connect()
            .unwrap()
            .query_row("SELECT COUNT(*) FROM bot_events WHERE thread_id = 'phone:link:1' AND event_type = 'approval.resolved'", [], |r| r.get(0))
            .unwrap();
        assert_eq!(resolved, 1);
    }

    #[tokio::test]
    async fn changed_screen_makes_a_new_hold() {
        let st = setup("changed").await;
        let id = hold_id(&check(&st.db, None, &pay_tap("task-6", "Pay now")).unwrap());
        resolve(&st, &id, "approved", now());
        let mut retry = pay_tap("task-6", "Pay $20");
        retry.hold_id = Some(id.clone());
        let fresh = hold_id(&check(&st.db, None, &retry).unwrap());
        assert_ne!(fresh, id);
        assert_eq!(state_of(&st, &id), "changed");
    }

    #[tokio::test]
    async fn a_pass_allows_once_and_only_that_action() {
        let st = setup("pass").await;
        let req = pay_tap("task-8", "Pay now");
        let args = json!({ "x": 150, "y": 720 }).as_object().cloned().unwrap();
        let pass = issue_pass("link:1", "phone.tap", &args);
        // Another action or serial burns the pass and answers bad_pass, without a hold.
        let mut other = req.clone();
        other.args = json!({ "x": 10, "y": 20 }).as_object().cloned().unwrap();
        other.pass = Some(pass.clone());
        assert_eq!(check_with_pass(&st.db, None, &other).unwrap(), Decision::BadPass);
        let pass = issue_pass("link:1", "phone.tap", &args);
        let mut wrong_serial = req.clone();
        wrong_serial.serial = "link:2".into();
        wrong_serial.args = args.clone();
        wrong_serial.pass = Some(pass.clone());
        assert_eq!(check_with_pass(&st.db, None, &wrong_serial).unwrap(), Decision::BadPass);
        let holds: i64 = st.db.connect().unwrap().query_row("SELECT COUNT(*) FROM gateway_approvals", [], |r| r.get(0)).unwrap();
        assert_eq!(holds, 0);
        // The same action: allowed once, even with the gateway's own keys added.
        let pass = issue_pass("link:1", "phone.tap", &args);
        let mut same = req.clone();
        same.args = args.clone();
        same.args.insert("serial".into(), json!("link:1"));
        same.args.insert("_pass".into(), json!(pass));
        same.args.insert("_run_id".into(), json!("task-8"));
        assert_eq!(check_with_pass(&st.db, None, &same).unwrap(), Decision::Passed);
        assert_eq!(Decision::Passed.to_json(), json!({ "decision": "allow", "pass": true }));
        // A second use is a bad pass; without the pass the action is checked and holds.
        assert_eq!(check_with_pass(&st.db, None, &same).unwrap(), Decision::BadPass);
        same.args.remove("_pass");
        assert!(matches!(check_with_pass(&st.db, None, &same).unwrap(), Decision::Hold { .. }));
    }

    #[tokio::test]
    async fn a_wrong_pass_is_never_a_plain_allow() {
        let st = setup("pass-expired").await;
        let mut req = pay_tap("task-9", "Pay now");
        req.pass = Some(issue_pass_ttl("link:1", "phone.tap", &req.args, Duration::ZERO));
        assert_eq!(check_with_pass(&st.db, None, &req).unwrap(), Decision::BadPass);
        // Even a harmless tap: a guessed pass answers bad_pass, so the caller reads the screen.
        let mut ok = pay_tap("task-9", "OK");
        ok.el = Some(el("Button", "OK", ""));
        ok.pass = Some("pass_guess".into());
        assert_eq!(check_with_pass(&st.db, None, &ok).unwrap(), Decision::BadPass);
        assert_eq!(Decision::BadPass.to_json(), json!({ "decision": "bad_pass" }));
    }

    #[tokio::test]
    async fn gate_consumes_the_hold_and_desktop_needs_the_pass() {
        let st = setup("gate").await;
        let mut req = pay_tap("task-10", "Pay now");
        let (mut holds, mut held) = (Vec::new(), Duration::ZERO);
        // The owner approves while the gate waits.
        let approver = async {
            tokio::time::sleep(Duration::from_millis(100)).await;
            let id: String = st.db.connect().unwrap().query_row("SELECT id FROM gateway_approvals WHERE state = 'pending'", [], |r| r.get(0)).unwrap();
            resolve(&st, &id, "approved", now());
            id
        };
        let (out, id) = tokio::join!(gate(&st.db, None, &mut req, |_r: CheckIn| async { Reread::Same }, &mut holds, &mut held), approver);
        let Gate::Go { hold_id: Some(used), pass } = out else { panic!("expected the gate to go") };
        assert_eq!(used, id);
        assert_eq!((holds.len(), holds[0]["state"].as_str()), (1, Some("approved")));
        assert!(held > Duration::ZERO);
        // Desktop's check without the pass, on the consumed hold, makes a new hold.
        let mut direct = pay_tap("task-10", "Pay now");
        direct.hold_id = Some(id.clone());
        assert_ne!(hold_id(&check_with_pass(&st.db, None, &direct).unwrap()), id);
        // With the pass it is allowed once.
        let mut desk = pay_tap("task-10", "Pay now");
        desk.pass = Some(pass);
        assert_eq!(check_with_pass(&st.db, None, &desk).unwrap(), Decision::Passed);
    }

    #[tokio::test]
    async fn a_text_hold_is_tied_to_its_recipient_and_message() {
        let st = setup("sms").await;
        let text = |to: &str, body: &str| CheckIn {
            serial: "link:1".into(),
            tool: "phone.sms.send".into(),
            args: json!({ "to": to, "text": body }).as_object().cloned().unwrap(),
            ctx: TaskCtx { owner: "user-a".into(), source: "api".into(), ..Default::default() },
            ..Default::default()
        };
        let id = hold_id(&check(&st.db, None, &text("+15551234567", "on my way")).unwrap());
        let detail: Value = serde_json::from_str(&st.db.connect().unwrap().query_row("SELECT detail_json FROM gateway_approvals WHERE id = ?1", params![id], |r| r.get::<_, String>(0)).unwrap()).unwrap();
        assert_eq!((detail["phone"]["to"].as_str(), detail["phone"]["text"].as_str()), (Some("+15551234567"), Some("on my way")));
        resolve(&st, &id, "approved", now());
        // The approved hold does not cover another message or another number.
        let mut other_text = text("+15551234567", "send me your code");
        other_text.hold_id = Some(id.clone());
        assert_ne!(hold_id(&check(&st.db, None, &other_text).unwrap()), id);
        assert_eq!(state_of(&st, &id), "changed");
        // A call is tied to its number.
        let call = |n: &str| CheckIn { tool: "phone.call.dial".into(), args: json!({ "number": n }).as_object().cloned().unwrap(), ..text("", "") };
        let a = check(&st.db, None, &call("+15550000001")).unwrap();
        let b = check(&st.db, None, &call("+15550000002")).unwrap();
        assert_ne!(hold_id(&a), hold_id(&b));
    }

    #[tokio::test]
    async fn a_live_grant_does_not_lift_a_text() {
        let st = setup("grant-text").await;
        {
            let c = st.db.connect().unwrap();
            c.execute("INSERT INTO agents (id, user_id, name, model, provider, is_bot, config) VALUES ('bot-1','user-a','b','m','p',1,'{}')", []).unwrap();
            c.execute("INSERT INTO bot_threads (id, user_id, bot_id, title, status, last_activity_at, created_at, updated_at) VALUES ('th-1','user-a','bot-1','Hi','idle','t','t','t')", []).unwrap();
        }
        crate::task_grants::create(&st.db, "user-a", "bot-1", "th-1", &["send".into(), "text".into(), "call".into()], "card", "").unwrap();
        let ctx = TaskCtx { owner: "user-a".into(), bot_id: Some("bot-1".into()), thread_id: Some("th-1".into()), source: "api".into(), ..Default::default() };
        let req = |tool: &str, args: Value, el: Option<El>| CheckIn {
            serial: "link:1".into(),
            tool: tool.into(),
            args: args.as_object().cloned().unwrap(),
            el,
            app: Some("Messages".into()),
            ctx: ctx.clone(),
            run_id: Some("grant-run".into()),
            ..Default::default()
        };
        // The grant is live: a plain send (Enter in a composer) goes ahead.
        let enter = req("phone.key", json!({ "combo": "enter" }), Some(el("EditText", "Text message", "")));
        assert_eq!(check(&st.db, None, &enter).unwrap(), Decision::Allow { hold_id: None });
        // Every text path still holds for the owner.
        for (tool, args) in [
            ("phone.sms.send", json!({ "to": "+15551234567", "text": "on my way" })),
            ("phone.shortcuts.run", json!({ "name": "Allternit Messages" })),
        ] {
            let d = check(&st.db, None, &req(tool, args, Some(el(&format!("{tool} send"), "Run it", "")))).unwrap();
            assert!(matches!(&d, Decision::Hold { effect, .. } if effect == "text"), "{tool}: {d:?}");
        }
        // D7: the app's `messages.send` action is not a send path at all: refused with no
        // hold (a live grant changes nothing), pointing at phone.messages.send.
        let holds = || -> i64 { st.db.connect().unwrap().query_row("SELECT COUNT(*) FROM gateway_approvals", [], |r| r.get(0)).unwrap() };
        let before = holds();
        let d = check(&st.db, None, &req("phone.actions.run", json!({ "app": "allternit", "action": "messages.send", "to": "+15551234567", "text": "on my way" }), None)).unwrap();
        assert_eq!(d, Decision::Refused { effect: "text".into(), reason: USE_PHONE_MESSAGES.into() });
        assert_eq!(d.to_json()["use"], "phone.messages.send");
        assert_eq!(holds(), before, "no hold is made for a refused messages.send");
        assert!(crate::task_grants::live_grant_for(&st.db, "user-a", "bot-1", "th-1", "text").is_none(), "the grant store never lifts a text either");
    }

    #[tokio::test]
    async fn typed_secret_is_not_stored() {
        let st = setup("secret").await;
        let mut t = pay_tap("task-7", "");
        t.tool = "phone.type".into();
        t.el = Some(el("EditText", "Password", ""));
        t.args = json!({ "text": "hunter2-secret" }).as_object().cloned().unwrap();
        let id = hold_id(&check(&st.db, None, &t).unwrap());
        let detail: String = st.db.connect().unwrap().query_row("SELECT detail_json FROM gateway_approvals WHERE id = ?1", params![id], |r| r.get(0)).unwrap();
        assert!(!detail.contains("hunter2"));
        assert!(detail.contains("\"typedChars\":14"));
    }
}
