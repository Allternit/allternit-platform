//! Gateway driver for runtime cards: a vendor bot (Grok Bot, ChatGPT dots,
//! Claude Duet, Muse, …) as one live card in a chat (plan step 6, D2;
//! `handoffs/runtime-views-everywhere-2026-12-03/CONTRACT-vendor-bot-cards.md`
//! sections 4b and 4c).
//!
//! A catalog runtime with `adapter.kind: "gateway"` gets `driver: "gateway"`
//! instead of a gizzi child CLI. The card's record (in the host bag, as every
//! runtime card) carries the `gateway`, `window`, `avatar`, `pause` and `block`
//! blocks of 4b. This module owns them:
//!
//! * **Connect state.** Which provider account backs the card (asked for, or
//!   the one a Connect-kit bot on the same adapter already uses), where it runs
//!   (`this_device` or a cloud computer) and whether a vendor agent is picked.
//!   No account is `connect/not_connected`; an account that is not signed in is
//!   `connect/not_signed_in`; a many-agent vendor with none picked is
//!   `connect/pick_agent`.
//! * **Vendor bot, thread and child session.** The first send makes (or
//!   reuses) the vendor bot bound to the picked agent: a bot the Connect kit
//!   already bound to that agent is reused, otherwise
//!   `factory_bots::ensure_bot` makes one under the deterministic slug
//!   [`vendor_slug`] and `upsert_exec_binding` binds it with its adapter. Then a
//!   standing bot thread; its current session is the card's `sessionId`, so the
//!   events read the vendor transcript the gateway runner writes there.
//! * **Send and stop** go through `gateway_runner::run_turn` and
//!   `gateway_runner::cancel_vendor_turn`.
//! * **D6 error map** ([`map_error`]): every AAI error becomes card state.
//! * **Connect actions** (`POST …/connect`): `sign_in` (local gateway login
//!   window, or the cloud computer's browser through `gateway_vendor_host`),
//!   `check`, `pick_agent`, `relaunch_app`, `show_window`.
//! * **Window input** (`POST …/window/input`, contract 4c O5): forwarded to the
//!   lane's gateway (`v1/accounts/<gateway account>/window/input`, PR #3617),
//!   locally through `subscription_routes::forward` or through the cloud relay.
//!   The gateway enforces the event limits and refuses password fields and
//!   challenges; this side enforces them too, plus rule 6 (no input while the
//!   computer is missing or offline) and rule 2's 5 s read window, which only
//!   this side knows ([`mark_window_read`], set by the frame route of step 8).
//!   Only counts come back: no vendor text passes through this route.
//! * **Window frames** (`GET …/window?after=&wait=`, contract 4c, step 8b):
//!   [`window_frame`] asks the lane's gateway (`v1/accounts/<gateway
//!   account>/window/frame`, PR #3617) for the newest frame, starting the
//!   capture on the first read and capping the wait at 25 s. Every read marks
//!   [`WINDOW_READ_AT`] (rule 2); a frame keeps its `rev` (`windowRev`, the
//!   events envelope's `window.rev`) and the gateway's password-focus hint
//!   (`windowFocus`, rule 4). Frames are handed on, never stored or logged.
//!   [`window_stop`] stops the capture when the card leaves the Live window.
//! * **Respond (D5, human only).** `POST …/approvals/:approvalId/respond`
//!   answers an approval on the card's own thread through
//!   `gateway_runner::respond_approval` as `("user", owner)`. OAuth clients,
//!   API keys, bot keys and machine callers get 403 `human_only`
//!   ([`human_gate`]); a hand-off is never answered here. The inbox answers the
//!   same approval and calls [`approval_settled`] so the card follows.

use std::sync::Arc;

use async_trait::async_trait;
use axum::body::Bytes;
use axum::http::{header, HeaderMap, HeaderValue, Method, StatusCode};
use rusqlite::{params, OptionalExtension};
use serde::Deserialize;
use serde_json::{json, Value};
use tracing::warn;

use crate::agent_gateway_routes::{exec_next, one, s, set_exec_state, upsert_exec_binding, PutExec, EXEC_COLS};
use crate::auth::AuthUser;
use crate::cli_catalog::RuntimeEntry;
use crate::db::DbHandle;
use crate::gateway_runner::{AaiTransport, RunErr, TurnOpts, TurnReport};
use crate::gateway_vendor_host::{Auth, CloudRelay, HOST_CLOUD, HOST_THIS_DEVICE};
use crate::runtime_sessions::{fail, get_one, public_view, store_host_message, with_record, with_record_final, Failure};
use crate::thread_routes::ThreadRuntime;
use crate::AppState;

/// `driver` of a gateway card.
pub const DRIVER: &str = "gateway";

/// Hidden record key: epoch ms of the last window frame this card read.
/// Step 8's frame route sets it through [`mark_window_read`].
pub const WINDOW_READ_AT: &str = "windowLastReadAt";

/// Record keys the gateway driver keeps server-side (added to
/// `runtime_sessions` `INTERNAL_KEYS`).
pub const HIDDEN_KEYS: [&str; 10] = [
    "bindingToken",
    "laneHandle",
    WINDOW_READ_AT,
    // The lane's window capability (`{kind, input}`) before state is applied.
    "windowLane",
    // `"password"` while the lane reports a focused password field (step 8).
    "windowFocus",
    // Newest frame revision (step 8); the events envelope reports it.
    "windowRev",
    // `[[epoch ms, events], …]` of the last second of input.
    "inputTimes",
    // An ADAPTER_DRIFT gap report was written for the current block.
    "gapReported",
    // The catalog `connect.launch` links, kept for the error map.
    "gatewayLaunch",
    // The catalog `gateway.agents` (`one` | `many`).
    "gatewayAgents",
];

/// Longest wait a frame read holds (the MCP edge's 25 s per attempt, under the relay's 30 s).
pub const MAX_WINDOW_WAIT_MS: u64 = 25_000;
/// Rule 2: input needs a frame read this recently.
const INPUT_FRESH_MS: i64 = 5_000;
/// Rule 3 limits.
const MAX_EVENTS: usize = 64;
const MAX_TEXT_CHARS: usize = 2_000;
const MAX_EVENTS_PER_SEC: u64 = 120;
/// RATE_LIMITED with no retry hint pauses this long.
const DEFAULT_PAUSE_MS: u64 = 30_000;
/// Card states in which a turn may run or has run (window visible).
const RUNNING_STATES: [&str; 4] = ["idle", "live", "paused", "needs_approval"];
/// The cloud computer's own API prefix for its subscription gateway.
const CLOUD_GATEWAY_PREFIX: &str = "/api/v1/subscriptions/gateway";

// ─── Requests ────────────────────────────────────────────────────────────────

/// `POST /runtime-sessions` body `gateway` (contract 4c).
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GatewayBody {
    #[serde(default)]
    pub account_binding_id: Option<String>,
    #[serde(default)]
    pub external_agent_id: Option<String>,
    /// `chrome_profile` | `safari` (browser-session lanes only).
    #[serde(default)]
    pub browser: Option<String>,
}

/// `POST /runtime-sessions/:id/connect`.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ConnectBody {
    /// `sign_in` | `check` | `pick_agent` | `relaunch_app` | `show_window`.
    pub action: String,
    #[serde(default)]
    pub external_agent_id: Option<String>,
}

/// `POST /runtime-sessions/:id/window/input`.
/// `GET /runtime-sessions/:id/window?after=<rev>&wait=<ms>`.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct WindowQuery {
    /// The newest frame the card has; only a newer one comes back.
    #[serde(default)]
    pub after: Option<u64>,
    /// How long to hold for a newer frame (capped at [`MAX_WINDOW_WAIT_MS`]).
    #[serde(default, alias = "waitMs")]
    pub wait: Option<u64>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct WindowInputBody {
    /// The frame the person was looking at.
    pub rev: u64,
    #[serde(default)]
    pub interacting: bool,
    pub events: Vec<Value>,
}

// ─── Small helpers ───────────────────────────────────────────────────────────

fn now_iso() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

fn db_fail<E: std::fmt::Display>(e: E) -> Failure {
    warn!(error = %e, "runtime session gateway DB error");
    fail(StatusCode::INTERNAL_SERVER_ERROR, "store_failed", "Could not read or save the vendor bot.")
}

fn str_of<'a>(v: &'a Value, pointer: &str) -> Option<&'a str> {
    v.pointer(pointer).and_then(Value::as_str).filter(|s| !s.is_empty())
}

/// A card refusal that carries the card (`session`), as `runtime_needs_connect` does.
fn with_session(status: StatusCode, code: &str, message: &str, record: &Value) -> Failure {
    (status, json!({ "error": code, "message": message, "session": public_view(record) }))
}

fn needs_connect(record: &Value) -> Failure {
    let message = str_of(record, "/connect/message").unwrap_or("Connect this vendor bot first.");
    with_session(StatusCode::CONFLICT, "runtime_needs_connect", message, record)
}

fn launch_url(launch: &Value) -> Option<String> {
    ["web", "mac", "win", "ios", "android"]
        .iter()
        .find_map(|k| launch.get(*k).and_then(Value::as_str).map(str::to_string))
}

/// Whether a catalog runtime runs through the Agent Gateway.
pub(crate) fn is_gateway(entry: &RuntimeEntry) -> bool {
    entry.adapter.kind == "gateway"
}

/// Whether a card record is driven by the gateway.
pub fn is_gateway_record(record: &Value) -> bool {
    record["driver"] == DRIVER
}

// ─── Lane, window and state (pure) ───────────────────────────────────────────

/// The catalog profile the card runs on: the first that offers `browser`, else the first.
fn profile_of(entry: &RuntimeEntry, browser: Option<&str>) -> Value {
    let profiles = entry
        .extra
        .get("gateway")
        .and_then(|g| g.get("profiles"))
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    browser
        .and_then(|b| profiles.iter().find(|p| p["browsers"].as_array().is_some_and(|l| l.iter().any(|x| x == b))).cloned())
        .or_else(|| profiles.first().cloned())
        .unwrap_or(Value::Null)
}

/// `chrome_profile` | `safari` for a browser-session profile (the asked one when
/// offered), `app` for a native-app lane (no `browsers`).
fn lane_browser(profile: &Value, asked: Option<&str>) -> String {
    let browsers: Vec<&str> = profile["browsers"].as_array().map(|l| l.iter().filter_map(Value::as_str).collect()).unwrap_or_default();
    match browsers.first() {
        None => "app".into(),
        Some(first) => asked.filter(|b| browsers.contains(b)).unwrap_or(first).to_string(),
    }
}

/// What the lane's window can do (`{kind, input}`), before card state applies.
fn window_lane(profile: &Value, browser: &str) -> Value {
    let kind = if browser == "safari" { profile["windowSafari"].as_str().or_else(|| profile["window"].as_str()) } else { profile["window"].as_str() };
    let kind = match kind {
        Some(k @ ("cdp" | "capture")) => k,
        _ => "none",
    };
    let accepts = kind != "none" && profile["input"].as_bool().unwrap_or(false);
    let via = match (accepts, kind, browser) {
        (true, _, "safari") => "apple_events",
        (true, "cdp", _) => "cdp_input",
        _ => "none",
    };
    json!({ "kind": kind, "input": { "supported": via != "none", "via": via, "best_effort": via == "apple_events" } })
}

/// Recompute `window` and `looks` from the card state (fixtures, rule shared by
/// all: `window` is listed only while available; no window is `kind: none`).
pub(crate) fn refresh_window(record: &mut Value) {
    let lane = record["windowLane"].clone();
    let state = record["state"].as_str().unwrap_or("idle").to_string();
    let connect_reason = str_of(record, "/connect/reason").map(str::to_string);
    let reason: Value = match state.as_str() {
        "connect" => connect_reason.clone().map(Value::from).unwrap_or(Value::Null),
        "connecting" => json!("connecting"),
        "blocked" => json!("blocked"),
        _ => Value::Null,
    };
    let lane_kind = lane["kind"].as_str().unwrap_or("none");
    let no_window = lane_kind == "none" || matches!(connect_reason.as_deref(), Some("not_connected" | "no_plan")) && state == "connect";
    let available = !no_window && RUNNING_STATES.contains(&state.as_str());
    let input = if no_window { json!({ "supported": false, "via": "none", "best_effort": false }) } else { lane["input"].clone() };
    record["window"] = json!({
        "kind": if no_window { "none" } else { lane_kind },
        "available": available,
        "reason": reason,
        "input": input,
    });
    record["looks"] = if available { json!(["desktop", "window"]) } else { json!(["desktop"]) };
    if record["look"] != "desktop" && !(available && record["look"] == "window") {
        record["look"] = json!("desktop");
    }
}

/// Set the card state with its `connect` / `pause` / `block` blocks (each null
/// outside its state) and refresh the window.
pub(crate) fn set_state(record: &mut Value, state: &str, connect: Value, pause: Value, block: Value) {
    record["state"] = json!(state);
    record["connect"] = connect;
    record["pause"] = pause;
    record["block"] = block;
    refresh_window(record);
}

fn connect_block(record: &Value, reason: &str, message: String, action: Value) -> Value {
    let mut block = json!({ "reason": reason, "message": message, "action": action });
    let launch = &record["gatewayLaunch"];
    if launch.is_object() {
        block["launch"] = launch.clone();
    }
    block
}

fn block_of(reason: &str, message: String, kind: &str, url: Option<String>) -> Value {
    json!({ "reason": reason, "message": message, "action": { "kind": kind, "url": url } })
}

fn name_of(record: &Value) -> String {
    record["name"].as_str().unwrap_or("This bot").to_string()
}

fn is_app_lane(record: &Value) -> bool {
    record["gateway"]["lane"]["browser"] == "app"
}

fn on_cloud(record: &Value) -> bool {
    record["gateway"]["host"]["kind"] == HOST_CLOUD
}

/// The adapter a card on `entry` would use (for the account lookup before the record exists).
pub(crate) fn adapter_of(entry: &RuntimeEntry, body: Option<&GatewayBody>) -> String {
    profile_of(entry, body.and_then(|b| b.browser.as_deref()))["adapterId"].as_str().unwrap_or_default().to_string()
}

/// A new gateway card: the `gateway`, `window`, `avatar`, `pause` and `block`
/// blocks of 4b on top of the base record `new_record` built. State and
/// `connect` come from [`evaluate`] next.
pub(crate) fn decorate_new(record: &mut Value, entry: &RuntimeEntry, body: Option<&GatewayBody>) {
    let asked_browser = body.and_then(|b| b.browser.as_deref());
    let profile = profile_of(entry, asked_browser);
    let browser = lane_browser(&profile, asked_browser);
    let gateway = entry.extra.get("gateway").cloned().unwrap_or(Value::Null);
    let adapter = profile["adapterId"].as_str().unwrap_or_default().to_string();
    let setup = gateway["mcp"]["setup"].as_str().unwrap_or("none");
    let mut sources = vec!["lane"];
    if setup != "none" {
        sources.push("mcp");
    }
    record["driver"] = json!(DRIVER);
    record["resume"] = json!("none");
    record["resumable"] = json!(false);
    record["look"] = json!("desktop");
    record["avatar"] = json!({ "choice": "official", "badge": false });
    record["banner"]["plan"] = json!("Your account");
    record["gateway"] = json!({
        "pack": gateway["pack"],
        "profileId": profile["id"],
        "adapterId": adapter,
        "accountBindingId": body.and_then(|b| b.account_binding_id.clone()),
        "vendorBotId": null,
        "threadId": null,
        "externalAgentId": body.and_then(|b| b.external_agent_id.clone()),
        "agentName": null,
        "host": { "kind": HOST_THIS_DEVICE, "runtimeId": null, "online": true },
        "lane": {
            "browser": browser,
            "offscreen": true,
            "profile": if browser == "chrome_profile" { json!(adapter) } else { Value::Null },
        },
        "guarantee": profile["guarantee"].as_str().unwrap_or("best_effort"),
        "verified": profile["verified"],
        "sources": sources,
    });
    record["windowLane"] = window_lane(&profile, &browser);
    record["gatewayLaunch"] = entry.connect.as_ref().and_then(|c| c.get("launch")).cloned().unwrap_or(Value::Null);
    record["gatewayAgents"] = json!(gateway["agents"].as_str().unwrap_or("many"));
    record["pause"] = Value::Null;
    record["block"] = Value::Null;
    refresh_window(record);
}

// ─── Account facts (DB reads, done outside the record lock) ──────────────────

/// What the database says about the account behind a card.
#[derive(Debug, Clone, Default)]
pub(crate) struct AccountFacts {
    pub account_binding_id: Option<String>,
    /// `provider_account_bindings.vendor`.
    pub vendor: String,
    /// `provider_account_bindings.state` (CONNECTED, AUTHENTICATING, BLOCKED, …).
    pub state: String,
    pub host_kind: String,
    pub host_runtime_id: Option<String>,
    pub host_state: String,
    pub remote_account_id: Option<String>,
    /// A vendor bot already bound to an agent on this account (Connect kit or an earlier card).
    pub bound_agent: Option<(String, String, Option<String>)>,
}

/// The account for a card: the one asked for or already on the card (when the
/// caller owns it), else the account of the newest vendor binding on the same
/// adapter (what the Connect kit made). `None` fields = no account.
pub(crate) fn lookup_account(db: &DbHandle, owner: &str, adapter_id: &str, asked: Option<&str>, asked_agent: Option<&str>) -> AccountFacts {
    let mut facts = AccountFacts::default();
    let Ok(conn) = db.connect() else { return facts };
    let from_binding: Option<(String, Option<String>)> = conn
        .query_row(
            "SELECT account_binding_id, external_agent_id FROM bot_execution_bindings
              WHERE owner = ?1 AND adapter_id = ?2 AND type = 'vendor' AND account_binding_id IS NOT NULL
              ORDER BY updated_at DESC LIMIT 1",
            params![owner, adapter_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()
        .ok()
        .flatten();
    let aid = asked.map(str::to_string).or_else(|| from_binding.as_ref().map(|(a, _)| a.clone()));
    let Some(aid) = aid else { return facts };
    let Ok(Some(host)) = crate::gateway_vendor_host::load_host(db, owner, &aid) else { return facts };
    facts.account_binding_id = Some(aid.clone());
    facts.vendor = host.vendor;
    facts.state = host.state;
    facts.host_kind = host.kind;
    facts.host_runtime_id = host.runtime_id;
    facts.host_state = host.host_state;
    facts.remote_account_id = host.remote_account_id;
    let agent = asked_agent.map(str::to_string).or_else(|| from_binding.and_then(|(a, e)| (a == aid).then_some(e).flatten()));
    facts.bound_agent = agent.and_then(|ext| {
        conn.query_row(
            "SELECT b.bot_id, b.external_agent_id, b.external_agent_name FROM bot_execution_bindings b
              WHERE b.owner = ?1 AND b.account_binding_id = ?2 AND b.external_agent_id = ?3 AND b.type = 'vendor'
              ORDER BY b.updated_at DESC LIMIT 1",
            params![owner, aid, ext],
            |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, Option<String>>(2)?)),
        )
        .optional()
        .ok()
        .flatten()
        .or_else(|| Some((String::new(), ext.clone(), None)))
    });
    facts
}

/// The facts for a card already stored.
fn facts_for(db: &DbHandle, owner: &str, record: &Value) -> AccountFacts {
    lookup_account(
        db,
        owner,
        str_of(record, "/gateway/adapterId").unwrap_or_default(),
        str_of(record, "/gateway/accountBindingId"),
        str_of(record, "/gateway/externalAgentId"),
    )
}

/// Fold account facts into the card and set its state: create, bring back,
/// and `check` all land here. A running card (`live`, `needs_approval`, a
/// pause not yet over) keeps its state.
pub(crate) fn evaluate(record: &mut Value, facts: &AccountFacts, now: chrono::DateTime<chrono::Utc>) {
    let name = name_of(record);
    let busy = matches!(record["state"].as_str(), Some("live" | "needs_approval"))
        || (record["state"] == "paused" && pause_active(record, now));
    let Some(aid) = facts.account_binding_id.clone() else {
        record["gateway"]["accountBindingId"] = Value::Null;
        let pack = str_of(record, "/gateway/pack").unwrap_or_default().to_string();
        let block = connect_block(
            record,
            "not_connected",
            format!("Connect your {name} account to use it here."),
            json!({ "kind": "connect_account", "url": format!("allternit://connect/{pack}") }),
        );
        set_state(record, "connect", block, Value::Null, Value::Null);
        return;
    };
    record["gateway"]["accountBindingId"] = json!(aid);
    let cloud = facts.host_kind == HOST_CLOUD && facts.host_runtime_id.is_some();
    record["gateway"]["host"] = json!({
        "kind": if cloud { HOST_CLOUD } else { HOST_THIS_DEVICE },
        "runtimeId": if cloud { json!(facts.host_runtime_id) } else { Value::Null },
        "online": facts.host_state != "offline",
    });
    if record["gateway"]["externalAgentId"].is_null() {
        if let Some((bot, ext, agent_name)) = &facts.bound_agent {
            record["gateway"]["externalAgentId"] = json!(ext);
            record["gateway"]["agentName"] = json!(agent_name);
            if !bot.is_empty() {
                record["gateway"]["vendorBotId"] = json!(bot);
            }
        }
    }
    if busy {
        refresh_window(record);
        return;
    }
    match facts.state.as_str() {
        "CONNECTED" | "DEGRADED" => {}
        "BLOCKED" => {
            let url = launch_url(&record["gatewayLaunch"]);
            let block = block_of("lane_blocked", format!("{name} asked for a check. Finish it in the {name} window, then try again."), "launch", url);
            set_state(record, "blocked", Value::Null, Value::Null, block);
            return;
        }
        _ => {
            let block = connect_block(record, "not_signed_in", format!("Sign in to {name} to use it here."), json!({ "kind": "sign_in" }));
            set_state(record, "connect", block, Value::Null, Value::Null);
            return;
        }
    }
    if record["gateway"]["externalAgentId"].is_null() && record["gatewayAgents"] != "one" {
        let block = pick_block(record, Vec::new());
        set_state(record, "connect", block, Value::Null, Value::Null);
        return;
    }
    set_state(record, "idle", Value::Null, Value::Null, Value::Null);
}

fn pick_block(record: &Value, choices: Vec<Value>) -> Value {
    let name = name_of(record);
    let message = match choices.len() {
        0 => format!("Pick which {name} bot to use."),
        n => format!("Your account has {n} bots. Pick one."),
    };
    let choices: Vec<Value> = choices
        .into_iter()
        .map(|c| json!({ "externalAgentId": c["externalAgentId"], "name": c["name"], "avatarUrl": c.get("avatarUrl").cloned().unwrap_or(Value::Null) }))
        .collect();
    let mut block = connect_block(record, "pick_agent", message, json!({ "kind": "pick_agent" }));
    block["choices"] = json!(choices);
    block
}

fn pause_active(record: &Value, now: chrono::DateTime<chrono::Utc>) -> bool {
    str_of(record, "/pause/retryAt")
        .and_then(|t| chrono::DateTime::parse_from_rfc3339(t).ok())
        .is_some_and(|t| t.with_timezone(&chrono::Utc) > now)
}

// ─── D6 error map ────────────────────────────────────────────────────────────

/// What an AAI error does to the card (D6).
#[derive(Debug, Clone, PartialEq)]
pub enum CardOutcome {
    /// `state: connect` with this `connect` block.
    Connect(Value),
    /// `state: paused` with this `pause` block.
    Paused(Value),
    /// `state: blocked` with this `block`; `gap` = write one gap report.
    Blocked { block: Value, gap: bool },
    /// `state: needs_approval` (an approval item is pending).
    NeedsApproval,
    /// Not a card state: the turn ends (`idle`) and the error stays server-side.
    Unmapped,
}

/// D6: the AAI error `code` (with its retry hint) as card state.
pub fn map_error(record: &Value, code: &str, retry_after_ms: Option<u64>, now: chrono::DateTime<chrono::Utc>) -> CardOutcome {
    let name = name_of(record);
    let launch = launch_url(&record["gatewayLaunch"]);
    match code {
        "AUTH_REQUIRED" | "AUTH_REVOKED" => {
            CardOutcome::Connect(connect_block(record, "not_signed_in", format!("Sign in to {name} again to keep going."), json!({ "kind": "sign_in" })))
        }
        "VENDOR_UNAVAILABLE" if is_app_lane(record) => CardOutcome::Connect(connect_block(
            record,
            "app_not_running",
            format!("{name} is closed. Allternit needs to reopen it with a debug port, which quits it first."),
            json!({ "kind": "relaunch_app" }),
        )),
        "VENDOR_UNAVAILABLE" => CardOutcome::Blocked {
            block: block_of("vendor_unavailable", format!("{name} is not available on this account right now."), "launch", launch),
            gap: false,
        },
        "GATEWAY_OFFLINE" | "GATEWAY_UNAVAILABLE" if on_cloud(record) => {
            CardOutcome::Connect(connect_block(record, "host_offline", "Your cloud computer is offline.".into(), json!({ "kind": "connect_computer" })))
        }
        "GATEWAY_OFFLINE" | "GATEWAY_UNAVAILABLE" => CardOutcome::Connect(connect_block(
            record,
            "no_computer",
            format!("The computer that runs {name} is not connected."),
            json!({ "kind": "connect_computer" }),
        )),
        "RATE_LIMITED" => {
            let ms = retry_after_ms.unwrap_or(DEFAULT_PAUSE_MS) as i64;
            let at = (now + chrono::Duration::milliseconds(ms)).to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
            CardOutcome::Paused(json!({ "reason": "rate_limited", "retryAt": at }))
        }
        // A challenge (Cloudflare, a captcha) is never solved: the person finishes it in the vendor's window.
        "LANE_BLOCKED" => CardOutcome::Blocked {
            block: block_of("lane_blocked", format!("{name} asked for a check. Allternit does not solve it. Open {name} to finish it."), "launch", launch),
            gap: false,
        },
        "ADAPTER_DRIFT" => CardOutcome::Blocked {
            block: block_of(
                "adapter_drift",
                format!("{name} changed and Allternit can no longer read it. One gap report was sent."),
                if is_app_lane(record) { "open_app" } else { "launch" },
                launch,
            ),
            gap: true,
        },
        // Not an AAI code: the `check` action's name for a gateway health
        // answer `{ plan: "none" }` (no adapter sends one yet).
        "NO_PLAN" => CardOutcome::Connect(connect_block(
            record,
            "no_plan",
            format!("{name} is not on this account's plan, or not in this region yet."),
            json!({ "kind": "none", "url": launch }),
        )),
        "APPROVAL_REQUIRED" => CardOutcome::NeedsApproval,
        "POLICY_DENIED" => CardOutcome::Blocked { block: block_of("refused", "Allternit's policy refused this request.".into(), "none", None), gap: false },
        _ => CardOutcome::Unmapped,
    }
}

/// Apply an outcome to the card. `error` is kept server-side (`lastError`).
pub fn apply_outcome(record: &mut Value, outcome: &CardOutcome, error: &str) {
    record["lastError"] = json!(error);
    match outcome {
        CardOutcome::Connect(block) => {
            if block["reason"] == "host_offline" {
                record["gateway"]["host"]["online"] = json!(false);
            }
            set_state(record, "connect", block.clone(), Value::Null, Value::Null);
        }
        CardOutcome::Paused(pause) => set_state(record, "paused", Value::Null, pause.clone(), Value::Null),
        CardOutcome::Blocked { block, .. } => set_state(record, "blocked", Value::Null, Value::Null, block.clone()),
        CardOutcome::NeedsApproval => set_state(record, "needs_approval", Value::Null, Value::Null, Value::Null),
        CardOutcome::Unmapped => {
            let state = if record["state"] == "live" { "idle" } else { record["state"].as_str().unwrap_or("idle") }.to_string();
            let (c, p, b) = (record["connect"].clone(), record["pause"].clone(), record["block"].clone());
            set_state(record, &state, c, p, b);
        }
    }
}

/// `BINDING_NOT_READY` names no cause; the binding's state does.
fn binding_code(exec_state: &str) -> &'static str {
    match exec_state {
        "DISABLED" => "LANE_BLOCKED",
        "DEGRADED" => "ADAPTER_DRIFT",
        "PAUSED" => "RATE_LIMITED",
        _ => "AUTH_REQUIRED",
    }
}

fn exec_state_of(db: &DbHandle, owner: &str, bot_id: &str) -> Option<String> {
    db.connect()
        .ok()?
        .query_row("SELECT state FROM bot_execution_bindings WHERE bot_id = ?1 AND owner = ?2", params![bot_id, owner], |r| r.get(0))
        .optional()
        .ok()
        .flatten()
}

/// ADAPTER_DRIFT: one `vendor_pack_gaps` report per block (surface `card`).
fn record_gap_once(db: &DbHandle, owner: &str, id: &str) {
    let first = with_record(db, owner, id, |_, r| {
        if r["gapReported"] == true {
            return Ok(None);
        }
        r["gapReported"] = json!(true);
        Ok(Some((str_of(r, "/gateway/pack").unwrap_or("unknown").to_string(), str_of(r, "/gateway/adapterId").unwrap_or("unknown").to_string())))
    });
    let Ok(Some((pack, adapter))) = first else { return };
    let Ok(conn) = db.connect() else { return };
    let capability = format!("lane.{adapter}");
    let t = now_iso();
    let updated = conn
        .execute(
            "UPDATE vendor_pack_gaps SET occurrences = occurrences + 1, last_seen_at = ?1,
                status = CASE WHEN status = 'resolved' THEN 'open' ELSE status END
              WHERE owner = ?2 AND vendor = ?3 AND capability = ?4 AND surface = 'card'",
            params![t, owner, pack, capability],
        )
        .unwrap_or(0);
    if updated == 0 {
        let gid = format!("gap_{}", uuid::Uuid::new_v4().simple());
        if let Err(e) = conn.execute(
            "INSERT INTO vendor_pack_gaps (id, owner, vendor, capability, surface, fallback_used, severity, status,
                first_seen_at, last_seen_at, occurrences, sample_ref)
             VALUES (?1, ?2, ?3, ?4, 'card', 1, 'functional', 'open', ?5, ?5, 1, ?6)",
            params![gid, owner, pack, capability, t, id],
        ) {
            warn!(error = %e, runtime_session = %id, "could not record the vendor gap");
        }
    }
}

// ─── Vendor bot, thread, child session ───────────────────────────────────────

/// Deterministic Factory slug of a card's vendor bot:
/// `vendor-<runtimeId>-<fnv1a64(accountBindingId|externalAgentId)>`, at most 64
/// characters of `[a-z0-9_-]` (`factory_bots::valid_slug`).
pub fn vendor_slug(runtime_id: &str, account_binding_id: &str, external_agent_id: &str) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for b in format!("{account_binding_id}|{external_agent_id}").bytes() {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    let runtime: String = runtime_id
        .to_lowercase()
        .chars()
        .map(|c| if c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_' { c } else { '-' })
        .take(40)
        .collect();
    format!("vendor-{runtime}-{hash:016x}")
}

/// Move the vendor bot's binding to READY where the state machine allows it
/// (`walk_off` also brings back a DISABLED or FAILED binding through BOUND:
/// the person asked to check again).
fn make_ready(db: &DbHandle, owner: &str, bot_id: &str, cause: &str, walk_off: bool) -> Result<(), Failure> {
    let conn = db.connect().map_err(db_fail)?;
    let load = || one(&conn, &format!("SELECT {EXEC_COLS} FROM bot_execution_bindings WHERE bot_id = ?1 AND owner = ?2"), &[&bot_id, &owner]);
    let Some(mut row) = load().map_err(db_fail)? else { return Ok(()) };
    let from = s(&row, "state");
    if walk_off && matches!(from.as_str(), "DISABLED" | "FAILED") {
        set_exec_state(db, &conn, owner, &row, "BOUND", cause).map_err(db_fail)?;
        row = load().map_err(db_fail)?.unwrap_or(row);
    }
    let from = s(&row, "state");
    if from != "READY" && exec_next(&from).contains(&"READY") {
        set_exec_state(db, &conn, owner, &row, "READY", cause).map_err(db_fail)?;
    }
    Ok(())
}

/// The card's vendor bot: a bot already bound to the picked agent on this
/// account (Connect kit, an earlier card) is reused; otherwise one is made under
/// [`vendor_slug`] and bound with the lane's adapter. Its binding ends READY when
/// the state machine allows. Returns the bot id (also stored as `vendorBotId`).
pub fn ensure_vendor_bot(db: &DbHandle, owner: &str, id: &str) -> Result<String, Failure> {
    let record = get_one(db, owner, id)?;
    let (Some(aid), Some(ext)) = (str_of(&record, "/gateway/accountBindingId"), str_of(&record, "/gateway/externalAgentId")) else {
        return Err(needs_connect(&record));
    };
    let adapter = str_of(&record, "/gateway/adapterId").unwrap_or_default().to_string();
    let agent_name = str_of(&record, "/gateway/agentName").map(str::to_string);
    let conn = db.connect().map_err(db_fail)?;
    let existing: Option<String> = conn
        .query_row(
            "SELECT bot_id FROM bot_execution_bindings WHERE owner = ?1 AND account_binding_id = ?2 AND external_agent_id = ?3 AND type = 'vendor'
              ORDER BY updated_at DESC LIMIT 1",
            params![owner, aid, ext],
            |r| r.get(0),
        )
        .optional()
        .map_err(db_fail)?;
    let bot_id = match existing {
        Some(bot) => bot,
        None => {
            let vendor: String = conn
                .query_row("SELECT vendor FROM provider_account_bindings WHERE id = ?1 AND owner = ?2", params![aid, owner], |r| r.get(0))
                .optional()
                .map_err(db_fail)?
                .ok_or_else(|| needs_connect(&record))?;
            let runtime_id = record["runtimeId"].as_str().unwrap_or_default();
            let name: String = match &agent_name {
                Some(agent) if agent != &name_of(&record) => format!("{agent} ({})", name_of(&record)),
                _ => name_of(&record),
            }
            .chars()
            .take(120)
            .collect();
            let body = crate::factory_bots::CreateBotBody {
                slug: vendor_slug(runtime_id, aid, ext),
                name,
                role: None,
                binding: crate::factory_bots::BindingBody {
                    kind: Some("vendor".into()),
                    mode: Some("linked".into()),
                    vendor: Some(vendor.clone()),
                    lane: Some("ui_bridge".into()),
                    account_binding_id: Some(aid.to_string()),
                    external_agent_id: Some(ext.to_string()),
                    ..Default::default()
                },
                idempotency_key: None,
            };
            let (_, made) = crate::factory_bots::ensure_bot(db, owner, &body).map_err(|(status, message)| fail(status, "vendor_bot_failed", &message))?;
            let bot = made["bot"]["id"]
                .as_str()
                .map(str::to_string)
                .ok_or_else(|| fail(StatusCode::INTERNAL_SERVER_ERROR, "vendor_bot_failed", "The vendor bot was not made."))?;
            // `BindingBody` has no adapter: bind the lane's adapter and the agent's name now.
            let put = PutExec {
                r#type: Some("vendor".into()),
                mode: Some("linked".into()),
                vendor: Some(vendor),
                adapter_id: Some(adapter.clone()).filter(|a| !a.is_empty()),
                account_binding_id: Some(aid.to_string()),
                preferred_lane: Some("ui_bridge".into()),
                external_agent_id: Some(ext.to_string()),
                external_agent_name: agent_name.clone(),
                ..Default::default()
            };
            upsert_exec_binding(db, &conn, owner, &bot, &put).map_err(|e| {
                let (status, body) = e.into_parts();
                fail(status, "vendor_bot_failed", body["error"].as_str().unwrap_or("The vendor bot could not be bound."))
            })?;
            bot
        }
    };
    drop(conn);
    make_ready(db, owner, &bot_id, "runtime card: vendor bot in use", false)?;
    with_record(db, owner, id, |_, r| {
        r["gateway"]["vendorBotId"] = json!(bot_id);
        Ok(())
    })?;
    Ok(bot_id)
}

/// The card's standing thread on the vendor bot and its current session (the
/// card's `sessionId`). Made on first use; a later generation's session is
/// picked up from the thread.
pub async fn ensure_thread<R: ThreadRuntime>(db: &DbHandle, rt: &R, owner: &str, id: &str, bot_id: &str) -> Result<String, Failure> {
    let record = get_one(db, owner, id)?;
    if let Some(thread) = str_of(&record, "/gateway/threadId") {
        let current: Option<Option<String>> = db
            .connect()
            .map_err(db_fail)?
            .query_row(
                "SELECT current_session_id FROM bot_threads WHERE id = ?1 AND user_id = ?2 AND bot_id = ?3",
                params![thread, owner, bot_id],
                |r| r.get(0),
            )
            .optional()
            .map_err(db_fail)?;
        if let Some(Some(session)) = current {
            if record["sessionId"].as_str() != Some(session.as_str()) {
                with_record(db, owner, id, |_, r| {
                    r["sessionId"] = json!(session);
                    Ok(())
                })?;
            }
            return Ok(session);
        }
    }
    let title = match str_of(&record, "/gateway/agentName") {
        Some(agent) => format!("{agent} ({})", name_of(&record)),
        None => name_of(&record),
    };
    let body: crate::thread_routes::CreateThreadBody = serde_json::from_value(json!({
        "botId": bot_id,
        "title": title,
        "kind": "standing",
        "createdBy": "user",
        "origin": { "kind": "runtime_session", "runtimeSessionId": id, "hostSessionId": record["host"]["sessionId"] },
    }))
    .map_err(|e| fail(StatusCode::INTERNAL_SERVER_ERROR, "thread_not_started", &e.to_string()))?;
    let view = crate::thread_routes::create(db, rt, owner, body)
        .await
        .map_err(|e| fail(StatusCode::BAD_GATEWAY, "thread_not_started", &format!("The vendor bot's thread did not start: {e}")))?;
    let session = view
        .current_session_id
        .clone()
        .ok_or_else(|| fail(StatusCode::BAD_GATEWAY, "thread_not_started", "The vendor bot's thread has no session."))?;
    let thread_id = view.id.clone();
    with_record(db, owner, id, |_, r| {
        r["gateway"]["threadId"] = json!(thread_id);
        r["sessionId"] = json!(session);
        Ok(())
    })?;
    Ok(session)
}

/// The account binding as AAI calls carry it.
fn aai_binding(record: &Value, facts: &AccountFacts) -> Value {
    json!({
        "type": "vendor",
        "vendor": facts.vendor,
        "adapterId": record["gateway"]["adapterId"],
        "accountBindingId": facts.account_binding_id,
    })
}

/// Fill `externalAgentId` when the vendor has one agent (or one is found);
/// otherwise the card asks the person to pick.
async fn ensure_agent(db: &DbHandle, tx: &dyn AaiTransport, owner: &str, id: &str) -> Result<(), Failure> {
    let record = get_one(db, owner, id)?;
    if str_of(&record, "/gateway/externalAgentId").is_some() {
        return Ok(());
    }
    let Some(aid) = str_of(&record, "/gateway/accountBindingId").map(str::to_string) else {
        return Err(needs_connect(&record));
    };
    match crate::agent_gateway_routes::discover_agents(db, tx, owner, &aid).await {
        Ok(list) if list.len() == 1 || (record["gatewayAgents"] == "one" && !list.is_empty()) => {
            let agent = list[0].clone();
            with_record(db, owner, id, |_, r| {
                r["gateway"]["externalAgentId"] = agent["externalAgentId"].clone();
                r["gateway"]["agentName"] = agent["name"].clone();
                Ok(())
            })
        }
        Ok(list) => {
            let (_, after) = with_record_final(db, owner, id, |_, r| {
                let block = pick_block(r, list);
                set_state(r, "connect", block, Value::Null, Value::Null);
                Ok(())
            })?;
            Err(needs_connect(&after))
        }
        Err((_, code, message)) => {
            let (_, after) = with_record_final(db, owner, id, |_, r| {
                let outcome = map_error(r, &code, None, chrono::Utc::now());
                apply_outcome(r, &outcome, &message);
                Ok(())
            })?;
            Err(with_session(StatusCode::CONFLICT, "runtime_needs_connect", "The vendor bot could not be reached.", &after))
        }
    }
}

// ─── Send and stop ───────────────────────────────────────────────────────────

/// Refuse a send the card cannot take now.
fn refuse_unready(record: &Value, now: chrono::DateTime<chrono::Utc>) -> Result<(), Failure> {
    match record["state"].as_str() {
        Some("connect" | "connecting") => Err(needs_connect(record)),
        Some("blocked") => {
            let message = str_of(record, "/block/message").unwrap_or("This vendor bot is blocked.");
            Err(with_session(StatusCode::CONFLICT, "runtime_blocked", message, record))
        }
        Some("paused") if pause_active(record, now) => {
            let mut failure = with_session(StatusCode::TOO_MANY_REQUESTS, "rate_limited", "The vendor asked Allternit to wait. It tries again at retryAt.", record);
            failure.1["retryAt"] = record["pause"]["retryAt"].clone();
            Err(failure)
        }
        _ => Ok(()),
    }
}

/// Send on a gateway card: the vendor bot, its thread, the host user message,
/// state live; the vendor turn runs in the background and [`finish_turn`]
/// lands its outcome. Returns (record, userMessageId).
#[allow(clippy::too_many_arguments)]
pub async fn send<R: ThreadRuntime + 'static>(
    db: &DbHandle,
    tx: Arc<dyn AaiTransport>,
    rt: R,
    owner: &str,
    id: &str,
    text: &str,
    base: &str,
) -> Result<(Value, String), Failure> {
    if text.trim().is_empty() {
        return Err(fail(StatusCode::BAD_REQUEST, "empty_text", "Nothing to send."));
    }
    let record = get_one(db, owner, id)?;
    if !is_gateway_record(&record) {
        return Err(fail(StatusCode::CONFLICT, "not_gateway", "This card is not a vendor bot."));
    }
    refuse_unready(&record, chrono::Utc::now())?;
    ensure_agent(db, tx.as_ref(), owner, id).await?;
    let bot_id = ensure_vendor_bot(db, owner, id)?;
    let session = ensure_thread(db, &rt, owner, id, &bot_id).await?;
    let host = record["host"]["sessionId"].as_str().unwrap_or_default().to_string();
    let user_message_id = store_host_message(base, &host, text, id).await?;
    let (_, live) = with_record_final(db, owner, id, |_, r| {
        refuse_unready(r, chrono::Utc::now())?;
        set_state(r, "live", Value::Null, Value::Null, Value::Null);
        r["lastActiveAt"] = json!(now_iso());
        Ok(())
    })?;
    let opts = TurnOpts { correlation_id: Some(format!("rs:{id}:{user_message_id}")), ..Default::default() };
    let (db, owner, id, text) = (db.clone(), owner.to_string(), id.to_string(), text.to_string());
    tokio::spawn(async move {
        let result = crate::gateway_runner::run_turn(&db, tx.as_ref(), &rt, &session, &text, opts).await;
        if let Err(e) = &result {
            warn!(runtime_session = %id, code = %e.code, "vendor turn failed");
            whatsapp_fallback_after_failure(&db, &owner, &id, &e.code, &text).await;
        }
        finish_turn(&db, &owner, &id, result);
    });
    Ok((live, user_message_id))
}

/// The lane could not be reached (LANE_BLOCKED, AUTH_REQUIRED, GATEWAY_OFFLINE)
/// and the catalog flag `gateway.whatsappFallback` is true: send the message
/// once over the WhatsApp channel and put a notice on the card's thread. With
/// the flag false (or any other error) nothing happens and the card behaves as
/// before.
async fn whatsapp_fallback_after_failure(db: &DbHandle, owner: &str, id: &str, code: &str, text: &str) {
    let Ok(record) = get_one(db, owner, id) else { return };
    let bot = str_of(&record, "/gateway/vendorBotId").unwrap_or_default().to_string();
    let thread = str_of(&record, "/gateway/threadId").unwrap_or_default().to_string();
    // The code as the card sees it: a binding that is not ready maps to its own code.
    let code = if code == "BINDING_NOT_READY" { binding_code(&exec_state_of(db, owner, &bot).unwrap_or_default()).to_string() } else { code.to_string() };
    let gateway = crate::cli_catalog::runtime_registry()
        .get(record["runtimeId"].as_str().unwrap_or_default())
        .and_then(|entry| entry.extra.get("gateway").cloned())
        .unwrap_or(Value::Null);
    let starter = crate::mcp_vendor_bots::registered_channel_starter();
    let vendor = name_of(&record);
    let Some(event) = crate::runtime_session_gateway_items::whatsapp_on_lane_failure(starter.as_deref(), &gateway, &code, owner, &bot, &json!({}), text, &vendor).await else { return };
    if !bot.is_empty() && !thread.is_empty() {
        crate::gateway_runner::led(db, &bot, &thread, record["sessionId"].as_str(), "lane.fallback", ("system", "gateway"), event, None);
    }
}

/// A vendor turn ended: back to idle (or `needs_approval` while an approval
/// on the thread waits), or the D6 card state for its error. A card stopped
/// meanwhile keeps the state stop gave it.
pub(crate) fn finish_turn(db: &DbHandle, owner: &str, id: &str, result: Result<Option<TurnReport>, RunErr>) {
    let Ok(record) = get_one(db, owner, id) else { return };
    if record["state"] != "live" {
        return;
    }
    let thread = str_of(&record, "/gateway/threadId").unwrap_or_default().to_string();
    match result {
        Ok(report) => {
            let pending = crate::gateway_runner::list_approvals(db, owner, &thread, Some("pending")).map(|l| !l.is_empty()).unwrap_or(false);
            let _ = with_record(db, owner, id, |_, r| {
                if r["state"] != "live" {
                    return Ok(());
                }
                set_state(r, if pending { "needs_approval" } else { "idle" }, Value::Null, Value::Null, Value::Null);
                r["gapReported"] = json!(false);
                r["lastError"] = if report.is_some() { Value::Null } else { json!("the card's thread is not bound to a vendor") };
                r["lastActiveAt"] = json!(now_iso());
                Ok(())
            });
        }
        Err(e) => {
            let code = if e.code == "BINDING_NOT_READY" {
                let bot = str_of(&record, "/gateway/vendorBotId").unwrap_or_default();
                binding_code(&exec_state_of(db, owner, bot).unwrap_or_default()).to_string()
            } else {
                e.code.clone()
            };
            let mut gap = false;
            let _ = with_record(db, owner, id, |_, r| {
                if r["state"] != "live" {
                    return Ok(());
                }
                let outcome = map_error(r, &code, e.retry_after_ms, chrono::Utc::now());
                gap = matches!(outcome, CardOutcome::Blocked { gap: true, .. });
                apply_outcome(r, &outcome, &e.message);
                r["lastActiveAt"] = json!(now_iso());
                Ok(())
            });
            if gap {
                record_gap_once(db, owner, id);
            }
        }
    }
}

/// Stop: the vendor's running turn is cancelled; the card goes idle. An
/// approval still waiting keeps `needs_approval`.
pub async fn stop(db: &DbHandle, tx: &dyn AaiTransport, owner: &str, id: &str) -> Result<Value, Failure> {
    let record = get_one(db, owner, id)?;
    if record["state"] == "live" {
        if let Some(session) = record["sessionId"].as_str() {
            if let Err(e) = crate::gateway_runner::cancel_vendor_turn(db, tx, session).await {
                warn!(runtime_session = %id, code = %e.code, "vendor stop: {}", e.message);
            }
        }
    }
    with_record_final(db, owner, id, |_, r| {
        if r["state"] == "live" {
            set_state(r, "idle", Value::Null, Value::Null, Value::Null);
        }
        r["lastActiveAt"] = json!(now_iso());
        Ok(())
    })
    .map(|(_, r)| json!({ "session": public_view(&r) }))
}

// ─── Connect actions ─────────────────────────────────────────────────────────

/// The subscription gateway on this computer (or its bound Sessions computer):
/// production is [`ForwardGateway`]; tests fake it.
#[async_trait]
pub trait LocalGateway: Send + Sync {
    /// One call; non-2xx comes back as `(status, body)`. `path` may carry a
    /// `?query`. A 2xx with no body (204) is `Ok(Value::Null)`.
    async fn call(&self, method: Method, path: &str, body: Option<Value>) -> Result<Value, (u16, Value)>;
}

/// [`LocalGateway`] through `subscription_routes::forward`, as the caller.
pub struct ForwardGateway {
    pub state: Arc<AppState>,
    pub user: AuthUser,
}

#[async_trait]
impl LocalGateway for ForwardGateway {
    async fn call(&self, method: Method, path: &str, body: Option<Value>) -> Result<Value, (u16, Value)> {
        let mut headers = HeaderMap::new();
        headers.insert(header::CONTENT_TYPE, HeaderValue::from_static("application/json"));
        let bytes = body.map(|b| Bytes::from(b.to_string())).unwrap_or_default();
        // `path?query` (the frame read's `after` and `wait`).
        let (path, query) = match path.split_once('?') {
            Some((p, q)) => (p, Some(q)),
            None => (path, None),
        };
        let resp = crate::subscription_routes::forward(&self.state, &self.user, path, method, &headers, query, bytes).await;
        let status = resp.status();
        let raw = axum::body::to_bytes(resp.into_body(), 4 * 1024 * 1024).await.unwrap_or_default();
        let v: Value = serde_json::from_slice(&raw).unwrap_or(Value::Null);
        if status.is_success() {
            Ok(v)
        } else {
            Err((status.as_u16(), v))
        }
    }
}

/// The gateway login linked to a provider account (`external_account_id` = `subsfab:<id>`).
fn linked_login(db: &DbHandle, owner: &str, aid: &str) -> Option<String> {
    let ext: Option<String> = db
        .connect()
        .ok()?
        .query_row("SELECT external_account_id FROM provider_account_bindings WHERE id = ?1 AND owner = ?2", params![aid, owner], |r| r.get(0))
        .optional()
        .ok()??;
    ext.and_then(|e| e.strip_prefix("subsfab:").map(str::to_string))
}

/// What a local login looks like after [`local_sign_in`].
enum LocalLogin {
    Ready,
    Challenge,
    /// The login window is open; carries the gateway's account id for it.
    WindowOpen(String),
}

/// Open (or find) the gateway login window on this computer for the account,
/// as the Connect kit does. The person signs in there; no password or cookie
/// passes through Allternit.
async fn local_sign_in(gw: &dyn LocalGateway, db: &DbHandle, owner: &str, facts: &AccountFacts, label: &str) -> Result<LocalLogin, (u16, Value)> {
    let aid = facts.account_binding_id.clone().unwrap_or_default();
    let provider = crate::gateway_vendor_host::gateway_provider(&facts.vendor);
    let linked = linked_login(db, owner, &aid);
    let accounts = gw.call(Method::GET, "v1/accounts", None).await?;
    let list = accounts.as_array().cloned().unwrap_or_default();
    let found = list
        .iter()
        .find(|a| linked.as_deref().is_some() && linked.as_deref() == a["account_id"].as_str())
        .or_else(|| list.iter().find(|a| a["provider"].as_str() == Some(provider.as_str()) && a["enabled"].as_bool() != Some(false)))
        .cloned();
    let (login, created) = match found {
        Some(l) => (l, false),
        None => (gw.call(Method::POST, "v1/accounts", Some(json!({ "provider": provider, "label": label, "login": true }))).await?, true),
    };
    let login_id = s(&login, "account_id");
    if !login_id.is_empty() && linked.as_deref() != Some(login_id.as_str()) {
        if let Ok(conn) = db.connect() {
            let _ = conn.execute(
                "UPDATE provider_account_bindings SET external_account_id = ?1, updated_at = ?2 WHERE id = ?3 AND owner = ?4",
                params![format!("subsfab:{login_id}"), now_iso(), aid, owner],
            );
        }
    }
    match login["session_health"].as_str() {
        Some("ready" | "degraded") => return Ok(LocalLogin::Ready),
        Some("challenge_presented") => return Ok(LocalLogin::Challenge),
        _ => {}
    }
    if !created {
        let path = format!("v1/accounts/{}/login", urlencoding::encode(&login_id));
        let open = gw.call(Method::GET, &path, None).await.ok();
        if open.as_ref().and_then(|v| v["state"].as_str()) != Some("waiting") {
            gw.call(Method::POST, &path, Some(json!({}))).await?;
        }
    }
    Ok(LocalLogin::WindowOpen(login_id))
}

/// The session health of the local gateway login (`None`: never signed in here).
async fn local_health(gw: &dyn LocalGateway, db: &DbHandle, owner: &str, aid: &str) -> Result<Option<String>, (u16, Value)> {
    let Some(login) = linked_login(db, owner, aid) else { return Ok(None) };
    match gw.call(Method::GET, &format!("v1/accounts/{}/status", urlencoding::encode(&login)), None).await {
        Ok(v) => Ok(Some(v["session_health"].as_str().unwrap_or("unknown").to_string())),
        Err((404, _)) => Ok(None),
        Err(e) => Err(e),
    }
}

/// Map an outcome onto the card and answer with it.
fn land(db: &DbHandle, owner: &str, id: &str, code: &str, message: &str, retry_after_ms: Option<u64>) -> Result<Value, Failure> {
    let mut gap = false;
    let (_, after) = with_record_final(db, owner, id, |_, r| {
        let outcome = map_error(r, code, retry_after_ms, chrono::Utc::now());
        gap = matches!(outcome, CardOutcome::Blocked { gap: true, .. });
        apply_outcome(r, &outcome, message);
        Ok(())
    })?;
    if gap {
        record_gap_once(db, owner, id);
    }
    Ok(json!({ "session": public_view(&after) }))
}

/// Set one state on the card and answer with it.
fn land_state(db: &DbHandle, owner: &str, id: &str, f: impl FnOnce(&mut Value)) -> Result<Value, Failure> {
    let (_, after) = with_record_final(db, owner, id, |_, r| {
        f(r);
        Ok(())
    })?;
    Ok(json!({ "session": public_view(&after) }))
}

/// The account is usable: the agent next (pick it when needed), then idle.
async fn ready_next(db: &DbHandle, tx: &dyn AaiTransport, owner: &str, id: &str) -> Result<Value, Failure> {
    let record = get_one(db, owner, id)?;
    if let Some(bot) = str_of(&record, "/gateway/vendorBotId") {
        make_ready(db, owner, bot, "runtime card: checked", true)?;
    }
    if str_of(&record, "/gateway/externalAgentId").is_none() {
        return match ensure_agent(db, tx, owner, id).await {
            Ok(()) => land_state(db, owner, id, |r| set_state(r, "idle", Value::Null, Value::Null, Value::Null)),
            // The pick (or the error) is on the card now.
            Err(_) => Ok(json!({ "session": public_view(&get_one(db, owner, id)?) })),
        };
    }
    let out = land_state(db, owner, id, |r| {
        r["gapReported"] = json!(false);
        set_state(r, "idle", Value::Null, Value::Null, Value::Null);
    })?;
    // D14: a tag that found this lane unreachable fires now, on connect-to-live.
    fire_pending_wakes(db, owner, id).await;
    Ok(out)
}

/// `POST /runtime-sessions/:id/connect` (contract 4c). `relayed` = the request
/// came from another device, so a this-device login window is finished on the
/// computer. Returns `{ session, opened?, viewer? }`.
#[allow(clippy::too_many_arguments)]
pub async fn connect(
    db: &DbHandle,
    tx: &dyn AaiTransport,
    relay: &dyn CloudRelay,
    local: &dyn LocalGateway,
    auth: &Auth,
    owner: &str,
    id: &str,
    relayed: bool,
    body: ConnectBody,
) -> Result<Value, Failure> {
    let record = get_one(db, owner, id)?;
    if !is_gateway_record(&record) {
        return Err(fail(StatusCode::CONFLICT, "not_gateway", "This card is not a vendor bot."));
    }
    if !matches!(body.action.as_str(), "sign_in" | "check" | "pick_agent" | "relaunch_app" | "show_window") {
        return Err(fail(StatusCode::BAD_REQUEST, "unknown_action", "action is sign_in, check, pick_agent, relaunch_app or show_window."));
    }
    // The account may have been connected in the Connect kit since: look again.
    let facts = facts_for(db, owner, &record);
    let (_, record) = with_record_final(db, owner, id, |_, r| {
        if facts.account_binding_id.is_none() || r["gateway"]["accountBindingId"].is_null() {
            evaluate(r, &facts, chrono::Utc::now());
        }
        Ok(())
    })?;
    let Some(aid) = facts.account_binding_id.clone() else {
        return Ok(json!({ "session": public_view(&record) }));
    };
    let cloud = on_cloud(&record);
    let name = name_of(&record);
    match body.action.as_str() {
        "sign_in" if cloud => match crate::gateway_vendor_host::sign_in(db, relay, auth, owner, &aid).await {
            Ok(v) => {
                let mut out = land_state(db, owner, id, |r| set_state(r, "connecting", Value::Null, Value::Null, Value::Null))?;
                out["opened"] = json!("cloud_viewer");
                out["viewer"] = v["viewer"].clone();
                Ok(out)
            }
            Err(e) => {
                let (status, err) = e.into_parts();
                if status == StatusCode::SERVICE_UNAVAILABLE || status == StatusCode::BAD_GATEWAY {
                    land(db, owner, id, "GATEWAY_OFFLINE", err["error"].as_str().unwrap_or("cloud computer offline"), None)
                } else {
                    Err(with_session(status, "sign_in_failed", err["error"].as_str().unwrap_or("Sign-in could not start."), &record))
                }
            }
        },
        "sign_in" => match local_sign_in(local, db, owner, &facts, &name).await {
            Ok(LocalLogin::Ready) => ready_next(db, tx, owner, id).await,
            Ok(LocalLogin::Challenge) => land(db, owner, id, "LANE_BLOCKED", "the vendor is showing a verification check", None),
            Ok(LocalLogin::WindowOpen(login_id)) => {
                // Bring the gateway's login window forward (PR #3632). An older gateway answers 404.
                let shown = match local.call(Method::POST, &format!("v1/accounts/{}/window/show", urlencoding::encode(&login_id)), Some(json!({}))).await {
                    Ok(_) => "shown",
                    Err(_) => "not_shown",
                };
                let mut out = land_state(db, owner, id, |r| set_state(r, "connecting", Value::Null, Value::Null, Value::Null))?;
                out["opened"] = json!(if relayed { "finish_on_computer" } else { HOST_THIS_DEVICE });
                out["window"] = json!(shown);
                out["gatewayAccountId"] = json!(login_id);
                Ok(out)
            }
            Err((status, v)) => {
                let e = crate::gateway_runner::forward_error(StatusCode::from_u16(status).unwrap_or(StatusCode::BAD_GATEWAY), &v);
                land(db, owner, id, &e.code, &e.human_message, None)
            }
        },
        "check" => {
            let health = if cloud {
                match crate::gateway_vendor_host::check(db, relay, auth, owner, &aid).await {
                    Ok(v) => v["sessionHealth"].as_str().map(str::to_string),
                    Err(e) => {
                        let (status, err) = e.into_parts();
                        let message = err["error"].as_str().unwrap_or("cloud computer unreachable").to_string();
                        return if status == StatusCode::SERVICE_UNAVAILABLE || status == StatusCode::BAD_GATEWAY {
                            land(db, owner, id, "GATEWAY_OFFLINE", &message, None)
                        } else {
                            Err(with_session(status, "check_failed", &message, &record))
                        };
                    }
                }
            } else {
                match local_health(local, db, owner, &aid).await {
                    Ok(h) => h,
                    Err((status, v)) => {
                        let e = crate::gateway_runner::forward_error(StatusCode::from_u16(status).unwrap_or(StatusCode::BAD_GATEWAY), &v);
                        return land(db, owner, id, &e.code, &e.human_message, None);
                    }
                }
            };
            match health.as_deref() {
                // An app lane (Grok Bot) has no gateway login: its health is the adapter's.
                Some("ready" | "degraded") => {
                    // Signed in: put the login window away (best effort; the viewer covers cloud computers).
                    if !cloud {
                        if let Some(login) = linked_login(db, owner, &aid) {
                            let _ = local.call(Method::POST, &format!("v1/accounts/{}/window/hide", urlencoding::encode(&login)), Some(json!({}))).await;
                        }
                    }
                }
                None if is_app_lane(&record) => {}
                Some("challenge_presented") => return land(db, owner, id, "LANE_BLOCKED", "the vendor is showing a verification check", None),
                _ => return land(db, owner, id, "AUTH_REQUIRED", "not signed in", None),
            }
            let binding = aai_binding(&record, &facts);
            let agent = record["gateway"]["externalAgentId"].clone();
            match crate::gateway_runner::vcall(db, tx, owner, "agent.health", &binding, json!({ "agentId": agent })).await {
                // No plan (or region) for this vendor bot: nothing to sign in to.
                Ok(v) if v["plan"] == "none" => land(db, owner, id, "NO_PLAN", v["detail"].as_str().unwrap_or("no plan"), None),
                Ok(v) if v["status"] == "down" => land(db, owner, id, "VENDOR_UNAVAILABLE", v["detail"].as_str().unwrap_or("vendor down"), None),
                Ok(_) => ready_next(db, tx, owner, id).await,
                Err(e) if e.code == "UNSUPPORTED" => ready_next(db, tx, owner, id).await,
                Err(e) => land(db, owner, id, &e.code, &e.human_message, e.retry_after_ms),
            }
        }
        "pick_agent" => {
            let agents = match crate::agent_gateway_routes::discover_agents(db, tx, owner, &aid).await {
                Ok(list) => list,
                Err((_, code, message)) => return land(db, owner, id, &code, &message, None),
            };
            let chosen = match body.external_agent_id.as_deref().filter(|e| !e.is_empty()) {
                Some(ext) => Some(
                    agents
                        .iter()
                        .find(|a| a["externalAgentId"].as_str() == Some(ext))
                        .cloned()
                        .ok_or_else(|| with_session(StatusCode::UNPROCESSABLE_ENTITY, "agent_not_found", "That bot is not on this account.", &record))?,
                ),
                None if agents.len() == 1 => agents.first().cloned(),
                None => None,
            };
            match chosen {
                None => land_state(db, owner, id, |r| {
                    let block = pick_block(r, agents);
                    set_state(r, "connect", block, Value::Null, Value::Null);
                }),
                Some(agent) => land_state(db, owner, id, |r| {
                    if r["gateway"]["externalAgentId"] != agent["externalAgentId"] {
                        // Another agent is another vendor bot and another thread.
                        r["gateway"]["vendorBotId"] = Value::Null;
                        r["gateway"]["threadId"] = Value::Null;
                        r["sessionId"] = Value::Null;
                    }
                    r["gateway"]["externalAgentId"] = agent["externalAgentId"].clone();
                    r["gateway"]["agentName"] = agent["name"].clone();
                    set_state(r, "idle", Value::Null, Value::Null, Value::Null);
                }),
            }
        }
        // `show_window`: bring a minimized lane window (Safari cannot capture one) onto the
        // screen, then start the capture. A human click on the owner's own card (first party).
        "show_window" => {
            for action in ["show", "start"] {
                let path = window_path(db, owner, &record, &facts, action);
                lane_call(relay, local, auth, &record, &facts, Method::POST, &path, Some(json!({}))).await.map_err(|e| window_failure(id, e))?;
            }
            Ok(json!({ "session": public_view(&record), "window": "shown" }))
        }
        // `relaunch_app`: a human click on the owner's own card (the route is first party).
        _ => {
            if !is_app_lane(&record) {
                return Err(with_session(StatusCode::CONFLICT, "not_an_app_lane", "Only a vendor app can be reopened.", &record));
            }
            let binding = aai_binding(&record, &facts);
            match crate::gateway_runner::vcall(db, tx, owner, "app.relaunch", &binding, json!({ "consent": true })).await {
                Ok(_) => land_state(db, owner, id, |r| set_state(r, "connecting", Value::Null, Value::Null, Value::Null)),
                Err(e) if e.code == "UNSUPPORTED" => Err(with_session(
                    StatusCode::NOT_IMPLEMENTED,
                    "relaunch_unsupported",
                    &format!("Allternit cannot reopen {name} yet. Quit it and open it again, then check."),
                    &record,
                )),
                Err(e) => land(db, owner, id, &e.code, &e.human_message, e.retry_after_ms),
            }
        }
    }
}

// ─── PATCH avatar ────────────────────────────────────────────────────────────

/// `<packId>/<spriteId>`, each 1-64 of `[a-z0-9_-]`.
fn sprite_ref(v: &str) -> bool {
    let ok = |p: &str| !p.is_empty() && p.len() <= 64 && p.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_');
    matches!(v.split_once('/'), Some((pack, sprite)) if ok(pack) && ok(sprite))
}

/// Whether `choice` is an avatar the runtime offers (catalog `look.avatar.options`;
/// with no list: `official`, `fighter` and any `<packId>/<spriteId>`).
pub(crate) fn avatar_allowed(entry: Option<&RuntimeEntry>, choice: &str) -> bool {
    let options: Option<Vec<String>> = entry
        .and_then(|e| e.look.get("avatar"))
        .and_then(|a| a.get("options"))
        .and_then(Value::as_array)
        .map(|l| l.iter().filter_map(Value::as_str).map(str::to_string).collect());
    let options = options.unwrap_or_else(|| vec!["official".into(), "fighter".into(), "<packId>/<spriteId>".into()]);
    options.iter().any(|o| o == choice) || (options.iter().any(|o| o == "<packId>/<spriteId>") && sprite_ref(choice))
}

/// Set a gateway card's avatar (`badge` whenever it is not `official`), or
/// 422 `avatar_not_available` for one the card does not offer.
pub(crate) fn apply_avatar(record: &mut Value, entry: Option<&RuntimeEntry>, choice: &str) -> Result<(), Failure> {
    if !is_gateway_record(record) || !avatar_allowed(entry, choice) {
        return Err(fail(StatusCode::UNPROCESSABLE_ENTITY, "avatar_not_available", "This bot has no such avatar."));
    }
    record["avatar"] = json!({ "choice": choice, "badge": choice != "official" });
    Ok(())
}

/// PATCH `avatar` (422 `avatar_not_available` for one the card does not offer).
pub fn set_avatar(db: &DbHandle, owner: &str, id: &str, choice: &str) -> Result<Value, Failure> {
    with_record_final(db, owner, id, |_, r| {
        let entry = crate::cli_catalog::runtime_registry().get(r["runtimeId"].as_str().unwrap_or_default());
        apply_avatar(r, entry, choice)
    })
    .map(|(_, r)| json!({ "session": public_view(&r) }))
}

// ─── Window input ────────────────────────────────────────────────────────────

/// Rule 1 (first party): API keys and bot tokens (`CredentialContext`) and
/// machine callers (`authority` `machine_marker`: internal tokens, the MCP
/// client and run headers, agent ids, `at-` / `atok_` bearers) get 403. Outside
/// OAuth clients are already refused by the router's layer. The owner's own
/// session, Desktop and phone device tokens pass.
pub async fn first_party_refusal(state: &AppState, headers: &HeaderMap, user: &AuthUser, api_credential: bool) -> Option<Failure> {
    if api_credential {
        return Some(fail(StatusCode::FORBIDDEN, "first_party_only", "Only the card in an Allternit app can drive the window."));
    }
    if let crate::authority::adapters::Gate::Refuse(why) = crate::authority::adapters::gate_in(state, headers, user, false, gate_mode()).await {
        return Some(fail(StatusCode::FORBIDDEN, "first_party_only", why));
    }
    None
}

#[cfg(test)]
tokio::task_local! {
    /// Tests: the authority mode [`human_gate`] and [`first_party_refusal`]
    /// decide in (the process env otherwise), so an enforce test does not
    /// change the mode for tests running beside it.
    pub(crate) static GATE_MODE: crate::authority::check::Mode;
}

/// The authority mode the card's person checks run in (`ALLTERNIT_KERNEL_CHECK`).
fn gate_mode() -> crate::authority::check::Mode {
    #[cfg(test)]
    {
        if let Ok(mode) = GATE_MODE.try_with(|m| *m) {
            return mode;
        }
    }
    crate::authority::adapters::mode()
}

/// Text characters an event carries, or `None` for a malformed event (unknown
/// type, an extra key, a value out of range).
fn event_text_chars(event: &Value) -> Option<usize> {
    let o = event.as_object()?;
    let kind = o.get("type")?.as_str()?;
    let allowed: &[&str] = match kind {
        "mouse" => &["type", "action", "x", "y", "button", "deltaX", "deltaY", "modifiers"],
        "key" => &["type", "action", "key", "code", "modifiers"],
        "text" => &["type", "text"],
        _ => return None,
    };
    if o.keys().any(|k| !allowed.contains(&k.as_str())) {
        return None;
    }
    if let Some(mods) = o.get("modifiers") {
        let ok = mods.as_array().is_some_and(|l| l.len() <= 4 && l.iter().all(|m| matches!(m.as_str(), Some("shift" | "ctrl" | "alt" | "meta"))));
        if !ok {
            return None;
        }
    }
    let unit = |k: &str| o.get(k).and_then(Value::as_f64).is_some_and(|v| (0.0..=1.0).contains(&v));
    let delta = |k: &str| o.get(k).map_or(true, |v| v.as_f64().is_some_and(|d| d.is_finite() && d.abs() <= 10_000.0));
    let short = |k: &str, need: bool| o.get(k).map_or(!need, |v| v.as_str().is_some_and(|s| !s.is_empty() && s.chars().count() <= 32));
    match kind {
        "mouse" => {
            let action = matches!(o.get("action")?.as_str()?, "move" | "down" | "up" | "click" | "dblclick" | "wheel");
            let button = o.get("button").map_or(true, |b| matches!(b.as_str(), Some("left" | "right" | "middle")));
            (action && unit("x") && unit("y") && button && delta("deltaX") && delta("deltaY")).then_some(0)
        }
        "key" => (matches!(o.get("action")?.as_str()?, "down" | "up") && short("key", true) && short("code", false)).then_some(0),
        _ => o.get("text")?.as_str().map(|t| t.chars().count()),
    }
}

/// Window input rules 2, 3, 4 and 6 against the card (rule 1 is the caller,
/// rule 5 is what comes back). `now_ms` is epoch ms.
pub fn check_window_input(record: &Value, body: &WindowInputBody, now_ms: i64) -> Result<(), Failure> {
    if !is_gateway_record(record) {
        return Err(fail(StatusCode::NOT_FOUND, "window_not_available", "This card has no live window."));
    }
    let state = record["state"].as_str().unwrap_or_default();
    // Rule 6: no computer to send it to.
    if state == "connect" && matches!(str_of(record, "/connect/reason"), Some("no_computer" | "host_offline")) {
        return Err(with_session(StatusCode::CONFLICT, "host_offline", "The computer that runs this bot is offline.", record));
    }
    // Rule 4: never into a password field or a verification challenge.
    let challenge = state == "blocked" && record["block"]["reason"] == "lane_blocked";
    if challenge || record["windowFocus"] == "password" {
        return Err((
            StatusCode::CONFLICT,
            json!({
                "error": "sign_in_elsewhere",
                "message": "Finish this in the bot's own window on the computer. Passwords and checks never pass through Allternit.",
                "connect": { "reason": "not_signed_in", "action": { "kind": "sign_in" } },
                "session": public_view(record),
            }),
        ));
    }
    // Rule 2: only while the person is looking at a fresh frame.
    let read_at = record[WINDOW_READ_AT].as_i64().unwrap_or(i64::MIN);
    if !body.interacting || now_ms.saturating_sub(read_at) >= INPUT_FRESH_MS {
        return Err(fail(StatusCode::CONFLICT, "not_interacting", "Input is sent only while the Live window is open and in focus."));
    }
    if record["window"]["available"] != true || record["window"]["input"]["supported"] != true {
        return Err(fail(StatusCode::CONFLICT, "window_not_available", "This bot's window does not take input now."));
    }
    // Rule 3: shape and limits.
    if body.events.is_empty() {
        return Err(fail(StatusCode::BAD_REQUEST, "bad_input", "Send at least one event."));
    }
    if body.events.len() > MAX_EVENTS {
        return Err(fail(StatusCode::TOO_MANY_REQUESTS, "rate_limited", "At most 64 events per call."));
    }
    let mut chars = 0usize;
    for event in &body.events {
        chars += event_text_chars(event).ok_or_else(|| fail(StatusCode::BAD_REQUEST, "bad_input", "An event has an unknown type, key or value."))?;
    }
    if chars > MAX_TEXT_CHARS {
        return Err(fail(StatusCode::TOO_MANY_REQUESTS, "rate_limited", "At most 2000 characters of text per call."));
    }
    if recent_events(record, now_ms) + body.events.len() as u64 > MAX_EVENTS_PER_SEC {
        return Err(fail(StatusCode::TOO_MANY_REQUESTS, "rate_limited", "At most 120 events per second."));
    }
    Ok(())
}

/// Events sent in the second before `now_ms`.
fn recent_events(record: &Value, now_ms: i64) -> u64 {
    record["inputTimes"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|pair| pair[0].as_i64().is_some_and(|at| now_ms - at < 1_000))
        .filter_map(|pair| pair[1].as_u64())
        .sum()
}

/// Count accepted input toward the per-second limit (only the last second is kept).
fn note_input(record: &mut Value, events: usize, now_ms: i64) {
    let mut kept: Vec<Value> = record["inputTimes"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .into_iter()
        .filter(|pair| pair[0].as_i64().is_some_and(|at| now_ms - at < 1_000))
        .collect();
    kept.push(json!([now_ms, events]));
    record["inputTimes"] = json!(kept);
}

/// [`window_frame`] calls this on every answered read (rule 2).
pub fn mark_window_read(db: &DbHandle, owner: &str, id: &str) -> Result<(), Failure> {
    let now_ms = chrono::Utc::now().timestamp_millis();
    with_record(db, owner, id, |_, r| {
        r[WINDOW_READ_AT] = json!(now_ms);
        Ok(())
    })
}

/// The lane's account id inside its gateway (`:id` of the gateway's
/// `v1/accounts/:id/window/*`, PR #3617): the cloud computer's copy of the
/// account, the linked local login, or for an app lane the adapter (`grok-bot`).
fn gateway_account_id(db: &DbHandle, owner: &str, record: &Value, facts: &AccountFacts) -> String {
    let aid = facts.account_binding_id.clone().unwrap_or_default();
    if on_cloud(record) {
        return facts.remote_account_id.clone().unwrap_or(aid);
    }
    if let Some(login) = linked_login(db, owner, &aid) {
        return login;
    }
    if is_app_lane(record) {
        if let Some(adapter) = str_of(record, "/gateway/adapterId") {
            return adapter.to_string();
        }
    }
    aid
}

/// `POST /runtime-sessions/:id/window/input` after rule 1: rules 2-4 and 6 on
/// this side, then the lane's gateway. Only `{accepted, rejected, rev}` comes
/// back (rule 5: no vendor text passes here).
#[allow(clippy::too_many_arguments)]
pub async fn window_input(
    db: &DbHandle,
    relay: &dyn CloudRelay,
    local: &dyn LocalGateway,
    auth: &Auth,
    owner: &str,
    id: &str,
    body: WindowInputBody,
    now_ms: i64,
) -> Result<Value, Failure> {
    let record = with_record(db, owner, id, |_, r| {
        check_window_input(r, &body, now_ms)?;
        note_input(r, body.events.len(), now_ms);
        Ok(r.clone())
    })?;
    let facts = facts_for(db, owner, &record);
    if facts.account_binding_id.is_none() {
        return Err(needs_connect(&record));
    }
    let path = window_path(db, owner, &record, &facts, "input");
    let payload = json!({ "rev": body.rev, "interacting": true, "events": body.events });
    match lane_call(relay, local, auth, &record, &facts, Method::POST, &path, Some(payload)).await {
        Ok(v) => Ok(json!({
            "accepted": v["accepted"].as_u64().unwrap_or(0),
            "rejected": v["rejected"].as_u64().unwrap_or(0),
            "rev": v["rev"].as_u64().unwrap_or(body.rev),
        })),
        Err((status, v)) if matches!(v["error"].as_str(), Some("sign_in_elsewhere" | "password_field" | "challenge")) || (status == 409 && v["error"] == "sign_in_elsewhere") => {
            Err((
                StatusCode::CONFLICT,
                json!({
                    "error": "sign_in_elsewhere",
                    "message": "Finish this in the bot's own window on the computer. Passwords and checks never pass through Allternit.",
                    "connect": { "reason": "not_signed_in", "action": { "kind": "sign_in" } },
                }),
            ))
        }
        Err((429, _)) => Err(fail(StatusCode::TOO_MANY_REQUESTS, "rate_limited", "The window took too much input; slow down.")),
        Err((status, v)) if status == 503 || v["error"] == "runtime_offline" || v["error"] == "runtime_warming" => {
            Err(fail(StatusCode::SERVICE_UNAVAILABLE, "host_offline", "The computer that runs this bot is offline."))
        }
        Err((status, _)) => {
            warn!(runtime_session = %id, status, "window input was not delivered");
            Err(fail(StatusCode::BAD_GATEWAY, "window_input_failed", "The bot's window did not take the input."))
        }
    }
}

/// `v1/accounts/<gateway account>/window/<action>` for the card's lane.
fn window_path(db: &DbHandle, owner: &str, record: &Value, facts: &AccountFacts, action: &str) -> String {
    format!("v1/accounts/{}/window/{action}", urlencoding::encode(&gateway_account_id(db, owner, record, facts)))
}

/// One call to the lane's gateway: this computer's (`subscription_routes::forward`)
/// or, for a cloud-hosted account, the cloud computer's through the relay.
/// `path` may carry a `?query`. Non-2xx is `(status, body)`; an unreachable
/// cloud computer is `503 runtime_offline`.
#[allow(clippy::too_many_arguments)]
async fn lane_call(
    relay: &dyn CloudRelay,
    local: &dyn LocalGateway,
    auth: &Auth,
    record: &Value,
    facts: &AccountFacts,
    method: Method,
    path: &str,
    body: Option<Value>,
) -> Result<Value, (u16, Value)> {
    if !on_cloud(record) {
        return local.call(method, path, body).await;
    }
    let rid = facts.host_runtime_id.clone().unwrap_or_default();
    match relay.proxy(auth, &rid, method.as_str(), &format!("{CLOUD_GATEWAY_PREFIX}/{path}"), body).await {
        Ok(reply) if (200..300).contains(&reply.status) => Ok(reply.body),
        Ok(reply) => Err((reply.status, reply.body)),
        Err(_) => Err((503, json!({ "error": "runtime_offline" }))),
    }
}

/// The gateway says the window cannot be captured right now (`error` or `reason`
/// is `frames_unavailable`): the Safari lane's window is parked minimized.
fn frames_unavailable(v: &Value) -> bool {
    v["error"] == "frames_unavailable" || v["reason"] == "frames_unavailable"
}

/// A gateway refusal of a frame read or start as the card's answer.
fn window_failure(id: &str, (status, v): (u16, Value)) -> Failure {
    if status == 503 || v["error"] == "runtime_offline" || v["error"] == "runtime_warming" {
        return fail(StatusCode::SERVICE_UNAVAILABLE, "host_offline", "The computer that runs this bot is offline.");
    }
    if status == 404 || v["error"] == "window_unavailable" {
        return fail(StatusCode::CONFLICT, "window_not_available", "This bot's window is not open on its computer right now.");
    }
    warn!(runtime_session = %id, status, "window frame was not read");
    fail(StatusCode::BAD_GATEWAY, "window_failed", "The bot's window could not be read.")
}

/// The gateway's hint that the focused element is a password field (rule 4):
/// `focus: "password"`, `input.focus: "password"` or `passwordFocused: true`.
/// PR #3617's frames carry none yet, so this is `null` until a lane sends one.
fn focus_hint(frame: &Value) -> Value {
    let password = frame["focus"] == "password" || frame["input"]["focus"] == "password" || frame["passwordFocused"] == true;
    if password {
        json!("password")
    } else {
        Value::Null
    }
}

/// The frame the card gets (contract 4c "Window frame"): only these keys.
fn frame_view(frame: &Value, rev: u64) -> Value {
    let input = &frame["input"];
    json!({
        "rev": rev,
        "mime": frame["mime"].as_str().unwrap_or("image/jpeg"),
        "data": frame["data"],
        "width": frame["width"],
        "height": frame["height"],
        "at": frame["at"],
        "input": {
            "supported": input["supported"].as_bool().unwrap_or(false),
            "via": input["via"].as_str().unwrap_or("none"),
            "scale": input["scale"].as_f64().unwrap_or(1.0),
        },
    })
}

/// `GET /runtime-sessions/:id/window?after=&wait=` (contract 4c), after the
/// first-party check: the owner's gateway card only (404 for anyone else's
/// or a missing one), only while its window is available. The first read
/// (no `windowRev` yet) starts the capture. `Ok(None)` = nothing newer than
/// `after` (204). Every answered read marks [`WINDOW_READ_AT`]; a frame
/// stores its `rev` and the focus hint. The image itself is never stored.
#[allow(clippy::too_many_arguments)]
pub async fn window_frame(
    db: &DbHandle,
    relay: &dyn CloudRelay,
    local: &dyn LocalGateway,
    auth: &Auth,
    owner: &str,
    id: &str,
    after: u64,
    wait_ms: u64,
) -> Result<Option<Value>, Failure> {
    let record = get_one(db, owner, id)?;
    if !is_gateway_record(&record) || record["window"]["available"] != true {
        return Err(fail(StatusCode::NOT_FOUND, "window_not_available", "This card has no live window now."));
    }
    let facts = facts_for(db, owner, &record);
    if facts.account_binding_id.is_none() {
        return Err(needs_connect(&record));
    }
    // The gateway's frame counter restarts at 0 on every start: a fresh start, or an
    // `after` ahead of the counter (a card's old cursor), reads from 0.
    let fresh = record["windowRev"].is_null();
    let after = if fresh || after > record["windowRev"].as_u64().unwrap_or(0) { 0 } else { after };
    if fresh {
        let path = window_path(db, owner, &record, &facts, "start");
        lane_call(relay, local, auth, &record, &facts, Method::POST, &path, Some(json!({}))).await.map_err(|e| window_failure(id, e))?;
    }
    let wait = wait_ms.min(MAX_WINDOW_WAIT_MS);
    let path = format!("{}?after={after}&wait={wait}", window_path(db, owner, &record, &facts, "frame"));
    let answer = match lane_call(relay, local, auth, &record, &facts, Method::GET, &path, None).await {
        Ok(a) => a,
        // A minimized window cannot be captured (Safari lane): a normal state, never an error.
        Err((_, v)) if frames_unavailable(&v) => {
            mark_window_read(db, owner, id)?;
            with_record(db, owner, id, |_, r| {
                if r["windowRev"].is_null() {
                    r["windowRev"] = json!(after);
                }
                Ok(())
            })?;
            return Ok(Some(json!({ "frame": null, "rev": after, "unavailable": "frames_unavailable", "hint": "show_window" })));
        }
        Err(e) => return Err(window_failure(id, e)),
    };
    mark_window_read(db, owner, id)?;
    let frame = answer.is_object() && answer["data"].is_string();
    let rev = if frame { answer["rev"].as_u64().unwrap_or(after) } else { after };
    with_record(db, owner, id, |_, r| {
        if frame {
            r["windowRev"] = json!(rev);
            r["windowFocus"] = focus_hint(&answer);
        } else if r["windowRev"].is_null() {
            // Started, nothing newer yet: the next read does not start it again.
            r["windowRev"] = json!(after);
        }
        Ok(())
    })?;
    Ok(frame.then(|| frame_view(&answer, rev)))
}

/// The card left the Live window: stop the lane's capture (the gateway also
/// stops 30 s after the last reader) and forget the frame state, so the next
/// read starts it again. Best effort: a refusal is logged, never the card's error.
pub async fn window_stop(db: &DbHandle, relay: &dyn CloudRelay, local: &dyn LocalGateway, auth: &Auth, owner: &str, id: &str) -> Result<(), Failure> {
    let record = with_record(db, owner, id, |_, r| {
        r["windowRev"] = Value::Null;
        r["windowFocus"] = Value::Null;
        Ok(r.clone())
    })?;
    if !is_gateway_record(&record) {
        return Ok(());
    }
    let facts = facts_for(db, owner, &record);
    if facts.account_binding_id.is_none() {
        return Ok(());
    }
    let path = window_path(db, owner, &record, &facts, "stop");
    if let Err((status, _)) = lane_call(relay, local, auth, &record, &facts, Method::POST, &path, Some(json!({}))).await {
        warn!(runtime_session = %id, status, "window stop was not delivered");
    }
    Ok(())
}

/// Envelope `window` for events (4b "Events envelope"): `{available, rev}`, null off gateway cards.
pub fn envelope_window(record: &Value) -> Value {
    if !is_gateway_record(record) {
        return Value::Null;
    }
    json!({ "available": record["window"]["available"].as_bool().unwrap_or(false), "rev": record["windowRev"].as_u64().unwrap_or(0) })
}

// ─── Respond (human only, D5) ────────────────────────────────────────────────

/// `POST /runtime-sessions/:id/approvals/:approvalId/respond`.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RespondBody {
    /// The approval item's option (4d): `allow_once`, `allow_always`, `deny` or `opt_<n>`.
    pub option_id: String,
}

/// The one answer for every caller that is not the person (D5).
pub const HUMAN_ONLY: &str = "human_only";
pub const HUMAN_ONLY_MESSAGE: &str = "Only you can answer an approval, from an Allternit app. Outside apps, API keys and bots cannot.";

fn human_only() -> Failure {
    fail(StatusCode::FORBIDDEN, HUMAN_ONLY, HUMAN_ONLY_MESSAGE)
}

/// D5: a card option as the runner's decision. `allow_once`, `allow_always`
/// and `opt_<n>` (several approve choices, Claude Duet) approve; `deny` denies.
/// Anything else (a `handoff` item has no options) is `None`.
pub fn decision_for(option_id: &str) -> Option<&'static str> {
    let choice = |rest: &str| !rest.is_empty() && rest.len() <= 60 && rest.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
    match option_id {
        "allow_once" | "allow_always" => Some("approve"),
        "deny" => Some("deny"),
        o if o.strip_prefix("opt_").is_some_and(choice) => Some("approve"),
        _ => None,
    }
}

/// Who may answer (D5): an outside client's OAuth token, an API key or a bot
/// key (`CredentialContext`, `vendor-bot:<id>` keys included) and every
/// machine caller the authority gate refuses (internal tokens, the MCP client
/// and run headers, agent ids, `at-` / `atok_` bearers) get 403 `human_only`.
/// The owner's own session, Desktop and the phone relay's `allternit_runtime_`
/// device tokens and DP JWTs pass. Returns the gate for `respond_approval`.
pub async fn human_gate(
    state: &AppState,
    headers: &HeaderMap,
    user: &AuthUser,
    oauth_client: bool,
    api_credential: bool,
) -> Result<crate::authority::adapters::Gate, Failure> {
    if oauth_client || api_credential {
        return Err(human_only());
    }
    match crate::authority::adapters::gate_in(state, headers, user, false, gate_mode()).await {
        crate::authority::adapters::Gate::Refuse(_) => Err(human_only()),
        gate => Ok(gate),
    }
}

/// Whether a gateway approval is a hand-off (passwords, payments, checks):
/// never answered in the card (4d `variant: handoff`).
fn is_handoff(detail: &Value) -> bool {
    detail["variant"] == "handoff" || detail["kind"] == "handoff" || detail["handoff"] == true
}

/// Everything a respond checks before anything is answered: the card is the
/// caller's gateway card, the approval is on the card's own thread (404
/// otherwise, the same answer as a missing one), it is not a hand-off, and the
/// option is one the card offers. Returns the runner's decision.
pub fn check_respond(db: &DbHandle, owner: &str, id: &str, approval_id: &str, option_id: &str) -> Result<&'static str, Failure> {
    let record = get_one(db, owner, id)?;
    if !is_gateway_record(&record) {
        return Err(fail(StatusCode::CONFLICT, "not_gateway", "This card is not a vendor bot."));
    }
    let not_found = || fail(StatusCode::NOT_FOUND, "approval_not_found", "No such approval on this card.");
    let thread = str_of(&record, "/gateway/threadId").ok_or_else(not_found)?;
    let row: Option<(String, String)> = db
        .connect()
        .map_err(db_fail)?
        .query_row("SELECT thread_id, detail_json FROM gateway_approvals WHERE id = ?1 AND owner = ?2", params![approval_id, owner], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })
        .optional()
        .map_err(db_fail)?;
    let (approval_thread, detail) = row.ok_or_else(not_found)?;
    if approval_thread != thread {
        return Err(not_found());
    }
    let detail: Value = serde_json::from_str(&detail).unwrap_or(Value::Null);
    if option_id == "handoff" || is_handoff(&detail) {
        let name = name_of(&record);
        let mut failure = with_session(StatusCode::CONFLICT, "hand_off", &format!("Finish this in {name}. Allternit never answers it for you."), &record);
        failure.1["action"] = json!({ "kind": if is_app_lane(&record) { "open_app" } else { "launch" }, "url": launch_url(&record["gatewayLaunch"]) });
        return Err(failure);
    }
    decision_for(option_id).ok_or_else(|| fail(StatusCode::BAD_REQUEST, "unknown_option", "optionId is allow_once, allow_always, deny or opt_<n>."))
}

/// A runner refusal as a card answer: a non-person actor is `human_only`.
fn respond_failure(e: RunErr) -> Failure {
    match (e.status, e.code.as_str()) {
        (403, _) => human_only(),
        (404, _) => fail(StatusCode::NOT_FOUND, "approval_not_found", "No such approval on this card."),
        (409, "ALREADY_RESOLVED") => fail(StatusCode::CONFLICT, "already_resolved", "This approval is already answered."),
        (status, code) => fail(StatusCode::from_u16(status).unwrap_or(StatusCode::BAD_GATEWAY), &code.to_ascii_lowercase(), &e.message),
    }
}

/// An approval on the card's thread was answered (here or in the inbox): a
/// card in `needs_approval` goes to `idle` once none is left pending (no turn
/// runs while it waits: the turn ended when it asked); a `live` card stays
/// `live`. Returns `{ session }`.
pub fn approval_settled(db: &DbHandle, owner: &str, id: &str) -> Result<Value, Failure> {
    let record = get_one(db, owner, id)?;
    let thread = str_of(&record, "/gateway/threadId").unwrap_or_default().to_string();
    let pending = !thread.is_empty() && crate::gateway_runner::list_approvals(db, owner, &thread, Some("pending")).map(|l| !l.is_empty()).unwrap_or(false);
    with_record_final(db, owner, id, |_, r| {
        if r["state"] == "needs_approval" && !pending {
            set_state(r, "idle", Value::Null, Value::Null, Value::Null);
            r["lastActiveAt"] = json!(now_iso());
        }
        Ok(())
    })
    .map(|(_, r)| json!({ "session": public_view(&r) }))
}

/// Answer an approval from the card, after [`human_gate`]: [`check_respond`],
/// then `gateway_runner::respond_approval` (through `respond_approval_and_run`,
/// so a staged write runs as it does from the inbox) with actor `("user",
/// owner)`, then [`approval_settled`]. Returns `{ session, approval: {approvalId, state} }`.
pub async fn respond(
    state: &Arc<AppState>,
    gate: &crate::authority::adapters::Gate,
    owner: &str,
    id: &str,
    approval_id: &str,
    option_id: &str,
) -> Result<Value, Failure> {
    let decision = check_respond(&state.db, owner, id, approval_id, option_id)?;
    let answered = crate::gateway_runner::respond_approval_and_run(state, owner, approval_id, decision, ("user", owner), gate)
        .await
        .map_err(respond_failure)?;
    let mut out = approval_settled(&state.db, owner, id)?;
    out["approval"] = json!({ "approvalId": answered["approvalId"], "state": answered["state"] });
    // Gap 5: "Always allow" on the owner's own card is a standing allow for
    // (owner, vendor bot, tool, target), unless it is a money or send-as-you action.
    if option_id == "allow_always" && answered["state"] == "approved" {
        let allow = crate::gateway_runner::create_standing_allow(&state.db, owner, approval_id, Some(id)).map_err(respond_failure)?;
        if allow.is_none() {
            out["allowNote"] = json!("Allowed once. Money and send-as-you actions always ask.");
        }
        out["allow"] = allow.unwrap_or(Value::Null);
    }
    Ok(out)
}

// ─── Standing allows (gap 5; owner and person only, the same gate as respond) ──

/// The card's vendor bot and thread, for the owner only (404 for anyone else).
fn allow_card(db: &DbHandle, owner: &str, id: &str) -> Result<(String, String), Failure> {
    let record = get_one(db, owner, id)?;
    if !is_gateway_record(&record) {
        return Err(fail(StatusCode::CONFLICT, "not_gateway", "This card is not a vendor bot."));
    }
    let bot = str_of(&record, "/gateway/vendorBotId").unwrap_or_default().to_string();
    let thread = str_of(&record, "/gateway/threadId").unwrap_or_default().to_string();
    Ok((bot, thread))
}

/// `GET /runtime-sessions/:id/allows` → `{ allows: [{ id, botId, tool, target, createdAt, uses }] }`.
pub fn list_allows(db: &DbHandle, owner: &str, id: &str) -> Result<Value, Failure> {
    let (bot, _) = allow_card(db, owner, id)?;
    if bot.is_empty() {
        return Ok(json!({ "allows": [] }));
    }
    let allows = crate::gateway_runner::list_standing_allows(db, owner, &bot).map_err(db_fail)?;
    Ok(json!({ "allows": allows }))
}

/// `DELETE /runtime-sessions/:id/allows/:allowId` → `{ revoked: true, allows }`; 404 when not active.
pub fn revoke_allow(db: &DbHandle, owner: &str, id: &str, allow_id: &str) -> Result<Value, Failure> {
    let (bot, thread) = allow_card(db, owner, id)?;
    if bot.is_empty() || !crate::gateway_runner::revoke_standing_allow(db, owner, &bot, allow_id, Some(&thread)).map_err(db_fail)? {
        return Err(fail(StatusCode::NOT_FOUND, "allow_not_found", "No such standing allow on this card."));
    }
    let mut out = list_allows(db, owner, id)?;
    out["revoked"] = json!(true);
    Ok(out)
}

fn answer(result: Result<Value, Failure>) -> axum::response::Response {
    use axum::response::IntoResponse;
    match result {
        Ok(body) => (StatusCode::OK, axum::Json(body)).into_response(),
        Err((status, body)) => (status, axum::Json(body)).into_response(),
    }
}

/// Route: list the card's standing allows (owner, person only).
pub async fn allows_list_route(
    axum::extract::State(state): axum::extract::State<Arc<AppState>>,
    axum::extract::Extension(user): axum::extract::Extension<AuthUser>,
    oauth: Option<axum::extract::Extension<crate::auth::OAuthAccessToken>>,
    credential: Option<axum::extract::Extension<crate::enterprise_auth::CredentialContext>>,
    headers: HeaderMap,
    axum::extract::Path(id): axum::extract::Path<String>,
) -> axum::response::Response {
    if let Err(refused) = human_gate(&state, &headers, &user, oauth.is_some(), credential.is_some()).await {
        return answer(Err(refused));
    }
    answer(list_allows(&state.db, &user.user_id, &id))
}

/// Route: revoke one standing allow (owner, person only).
pub async fn allows_revoke_route(
    axum::extract::State(state): axum::extract::State<Arc<AppState>>,
    axum::extract::Extension(user): axum::extract::Extension<AuthUser>,
    oauth: Option<axum::extract::Extension<crate::auth::OAuthAccessToken>>,
    credential: Option<axum::extract::Extension<crate::enterprise_auth::CredentialContext>>,
    headers: HeaderMap,
    axum::extract::Path((id, allow_id)): axum::extract::Path<(String, String)>,
) -> axum::response::Response {
    if let Err(refused) = human_gate(&state, &headers, &user, oauth.is_some(), credential.is_some()).await {
        return answer(Err(refused));
    }
    answer(revoke_allow(&state.db, &user.user_id, &id, &allow_id))
}

// ─── Handoff links (`runtimeLinks`, D9) and wakes (D14) ──────────────────────

/// Host bag key: the bot-to-bot strips, `{ "<linkId>": link }` (same store as
/// `runtimeCards`, no migration). Server owned.
pub const BAG_LINKS: &str = "runtimeLinks";

/// Record one receipt on handoff link `link_id`, starting the link from `seed`
/// when it is new (`{ from, to, via, traceId, taskId, direction }`). Receipts
/// are ordered and a repeated state is not added twice. The same receipt goes
/// to the card's thread as a `handoff.<state>` ledger row, so the card's items
/// show the strip with its `traceId`. `flagged` is the injection screen's count.
pub fn link_receipt(db: &DbHandle, owner: &str, card_id: &str, link_id: &str, seed: &Value, state: &str, flagged: u64) -> Result<Value, Failure> {
    let at = now_iso();
    let (link, record) = with_record_final(db, owner, card_id, |bag, record| {
        let rid = record["id"].clone();
        // The record changes too, so the bag is written and the long poll wakes.
        record["lastLinkAt"] = json!(at);
        let links = bag.entry(BAG_LINKS.to_string()).or_insert_with(|| json!({}));
        if !links.is_object() {
            *links = json!({});
        }
        let link = links.as_object_mut().expect("object").entry(link_id.to_string()).or_insert_with(|| {
            let mut l = seed.clone();
            l["linkId"] = json!(link_id);
            l["receipts"] = json!([]);
            l["screened"] = json!({ "flagged": 0 });
            l["fromRuntimeSessionId"] = rid.clone();
            l
        });
        let receipts = link["receipts"].as_array_mut().expect("array");
        if receipts.last().map(|r| r["state"] != state).unwrap_or(true) {
            receipts.push(json!({ "state": state, "at": at }));
        }
        if flagged > link["screened"]["flagged"].as_u64().unwrap_or(0) {
            link["screened"]["flagged"] = json!(flagged);
        }
        Ok(link.clone())
    })?;
    if let (Some(bot), Some(thread)) = (str_of(&record, "/gateway/vendorBotId"), str_of(&record, "/gateway/threadId")) {
        let ev = if flagged > 0 && state == "failed" { "handoff.held".to_string() } else { format!("handoff.{state}") };
        crate::gateway_runner::led(
            db,
            bot,
            thread,
            None,
            &ev,
            ("system", "handoff"),
            json!({ "link_id": link_id, "direction": link["direction"], "via": link["via"], "trace_id": link["traceId"], "task_id": link["taskId"],
                    "peer_name": link["to"]["name"], "peer_runtime_session": link["to"]["runtimeSessionId"], "flagged": flagged, "at": at }),
            Some(format!("handoff:{link_id}:{state}")),
        );
    }
    Ok(link)
}

/// A wake that could not reach the lane now: kept on the target card until its
/// next connect-to-live change (no poller, no scheduled job).
pub fn queue_wake(db: &DbHandle, owner: &str, card_id: &str, wake: Value) -> Result<(), Failure> {
    with_record(db, owner, card_id, |_, r| {
        if !r["pendingWakes"].is_array() {
            r["pendingWakes"] = json!([]);
        }
        let list = r["pendingWakes"].as_array_mut().expect("array");
        if !list.iter().any(|w| w["linkId"] == wake["linkId"]) {
            list.push(wake);
        }
        Ok(())
    })
}

/// Pause chain: drop every pending wake of `chain_id` on this card. Returns how many.
pub fn drop_chain_wakes(db: &DbHandle, owner: &str, card_id: &str, chain_id: &str) -> Result<usize, Failure> {
    with_record(db, owner, card_id, |_, r| {
        let Some(list) = r["pendingWakes"].as_array_mut() else { return Ok(0) };
        let before = list.len();
        list.retain(|w| w["chainId"] != chain_id);
        Ok(before - list.len())
    })
}

fn take_wakes(db: &DbHandle, owner: &str, card_id: &str) -> Vec<Value> {
    with_record(db, owner, card_id, |_, r| Ok(r.get_mut("pendingWakes").map(Value::take).and_then(|v| v.as_array().cloned()).unwrap_or_default())).unwrap_or_default()
}

/// Wake a vendor card now: one `send` of `text` on its session. `Ok(true)` when
/// the turn started; `Ok(false)` when the lane cannot be reached now (signed
/// out, blocked, paused, no transport): the caller queues the wake.
pub async fn wake_card(db: &DbHandle, owner: &str, card_id: &str, text: &str) -> Result<bool, Failure> {
    let Some(tx) = crate::gateway_runner::installed_transport() else { return Ok(false) };
    let rt = crate::thread_routes::GizziRuntime { db: db.clone() };
    let base = crate::agent_session_routes::gizzi_base();
    match send(db, tx, rt, owner, card_id, text, &base).await {
        Ok(_) => Ok(true),
        Err((status, _)) if matches!(status, StatusCode::CONFLICT | StatusCode::TOO_MANY_REQUESTS) => Ok(false),
        Err(e) => Err(e),
    }
}

/// Connect-to-live: the card just became usable, so the wakes that waited for
/// it fire now, in this request. A wake that still cannot reach the lane goes
/// back on the card. Pause dropped a paused chain's wakes already.
pub async fn fire_pending_wakes(db: &DbHandle, owner: &str, card_id: &str) -> usize {
    let mut fired = 0;
    for w in take_wakes(db, owner, card_id) {
        let text = w["text"].as_str().unwrap_or_default().to_string();
        let link = w["linkId"].as_str().unwrap_or_default().to_string();
        match wake_card(db, owner, card_id, &text).await {
            Ok(true) => {
                fired += 1;
                if let Some(from) = w["fromCard"].as_str() {
                    let _ = link_receipt(db, owner, from, &link, &Value::Null, "delivered", 0);
                }
            }
            _ => {
                let _ = queue_wake(db, owner, card_id, w);
            }
        }
    }
    fired
}

// ─── Tests ───────────────────────────────────────────────────────────────────

/// The four vendor-session fixtures of the handoff (copied to
/// `tests/fixtures/vendor-session/`), shared with the `runtime_sessions` and
/// `inbox_needs` tests.
#[cfg(test)]
pub(crate) mod fixtures {
    use crate::cli_catalog::{parse_runtime_registry, RuntimeRegistry};
    use serde_json::{json, Value};

    pub const GROK_BOT: &str = include_str!("../tests/fixtures/vendor-session/vendor-session.grok-bot.json");
    pub const CHATGPT_DOTS: &str = include_str!("../tests/fixtures/vendor-session/vendor-session.chatgpt-dots.json");
    pub const CLAUDE_DUET: &str = include_str!("../tests/fixtures/vendor-session/vendor-session.claude-duet.json");
    pub const META_MUSE: &str = include_str!("../tests/fixtures/vendor-session/vendor-session.meta-muse.json");

    pub fn load(text: &str) -> Value {
        serde_json::from_str(text).expect("fixture parses")
    }

    /// A registry of the fixtures' `runtime` blocks (`grok-bot`, `dots`,
    /// `claude-duet`, `muse`). The blocks carry no `brains` / `systemLayer`
    /// (the server's required registry fields), so those are filled in.
    pub fn registry() -> RuntimeRegistry {
        let runtimes: Vec<Value> = [GROK_BOT, CHATGPT_DOTS, CLAUDE_DUET, META_MUSE]
            .iter()
            .map(|t| {
                let mut runtime = load(t)["runtime"].clone();
                runtime["brains"] = json!("any");
                runtime["systemLayer"] = json!({});
                runtime
            })
            .collect();
        let registry = parse_runtime_registry(&json!({ "version": 3, "runtimes": runtimes, "choices": [] }).to_string());
        assert_eq!(registry.runtimes.len(), 4, "fixture runtimes parse");
        registry
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cli_catalog::{parse_runtime_registry, RuntimeRegistry};

    /// A registry with the four fixture runtimes' gateway blocks (catalog
    /// generation is step 4; these follow fixtures/vendor-session.*.json).
    fn gateway_registry() -> RuntimeRegistry {
        let entry = |id: &str, name: &str, pack: &str, agents: &str, profile: Value, launch: &str| {
            json!({
                "id": id, "name": name, "vendor": "v", "category": "personal", "tool": null, "more": false,
                "adapter": { "kind": "gateway" }, "brains": "any", "systemLayer": {},
                "gateway": { "pack": pack, "agents": agents, "mcp": { "setup": "connector" }, "profiles": [profile] },
                "connect": { "kind": "gateway", "launch": { "web": launch } },
                "look": { "default": "desktop", "desktop": { "kind": "app" },
                          "avatar": { "default": "official", "options": ["official", "fighter", "<packId>/<spriteId>"] } }
            })
        };
        let text = json!({
            "version": 3,
            "runtimes": [
                entry("grok-bot", "Grok Bot", "xai", "many",
                      json!({ "id": "xai-browser", "adapterId": "grok-bot", "authType": "browser_session", "hosts": ["this_device"],
                              "window": "cdp", "input": true, "guarantee": "best_effort", "verified": null }),
                      "https://grok.com/product/bot"),
                entry("dots", "dots", "openai", "many",
                      json!({ "id": "openai-browser", "adapterId": "chatgpt-dots", "authType": "browser_session",
                              "hosts": ["this_device", "cloud_computer"], "browsers": ["chrome_profile", "safari"],
                              "window": "cdp", "windowSafari": "capture", "input": true, "guarantee": "best_effort", "verified": "2026-12-04" }),
                      "https://chatgpt.com/dots"),
                entry("claude-duet", "Claude Duet", "claude-duet", "one",
                      json!({ "id": "claude-duet-browser", "adapterId": "claude-duet-subscription", "authType": "browser_session",
                              "hosts": ["this_device", "cloud_computer"], "browsers": ["chrome_profile", "safari"],
                              "window": "cdp", "windowSafari": "capture", "input": true, "guarantee": "best_effort", "verified": "2026-12-04" }),
                      "https://claude.ai/duet"),
            ],
            "choices": []
        });
        let registry = parse_runtime_registry(&text.to_string());
        assert_eq!(registry.runtimes.len(), 3, "test registry parses");
        registry
    }

    /// A gateway card as `new_record` + `decorate_new` make it, then `evaluate`.
    fn card(runtime: &str, browser: Option<&str>, facts: AccountFacts) -> Value {
        let registry = gateway_registry();
        let entry = registry.get(runtime).unwrap();
        let mut record = json!({ "id": "rs_test", "runtimeId": entry.id, "name": entry.name, "state": "idle", "connect": null,
                                 "look": "desktop", "banner": { "plan": "" } });
        let body = GatewayBody { browser: browser.map(str::to_string), ..Default::default() };
        decorate_new(&mut record, entry, Some(&body));
        evaluate(&mut record, &facts, chrono::Utc::now());
        record
    }

    fn connected(host_kind: &str, agent: Option<&str>) -> AccountFacts {
        AccountFacts {
            account_binding_id: Some("pab_1".into()),
            vendor: "openai".into(),
            state: "CONNECTED".into(),
            host_kind: host_kind.into(),
            host_runtime_id: (host_kind == HOST_CLOUD).then(|| "rt_cloud".to_string()),
            host_state: "ready".into(),
            remote_account_id: None,
            bound_agent: agent.map(|a| ("bot_1".to_string(), a.to_string(), Some("Scout".to_string()))),
        }
    }

    fn now() -> chrono::DateTime<chrono::Utc> {
        chrono::DateTime::parse_from_rfc3339("2026-12-04T15:00:00Z").unwrap().with_timezone(&chrono::Utc)
    }

    fn applied(mut record: Value, code: &str, retry: Option<u64>) -> (Value, CardOutcome) {
        record["state"] = json!("live");
        let outcome = map_error(&record, code, retry, now());
        apply_outcome(&mut record, &outcome, "x");
        (record, outcome)
    }

    // ─── Connect state and window (fixture rules) ───

    #[test]
    fn runtime_session_gateway_no_account_is_not_connected_with_no_window() {
        let r = card("grok-bot", None, AccountFacts::default());
        assert_eq!(r["driver"], "gateway");
        assert_eq!(r["state"], "connect");
        assert_eq!(r["connect"]["reason"], "not_connected");
        assert_eq!(r["connect"]["action"]["kind"], "connect_account");
        assert_eq!(r["connect"]["action"]["url"], "allternit://connect/xai");
        assert_eq!(r["connect"]["launch"]["web"], "https://grok.com/product/bot");
        assert_eq!(r["window"]["kind"], "none");
        assert_eq!(r["window"]["available"], false);
        assert_eq!(r["window"]["reason"], "not_connected");
        assert_eq!(r["window"]["input"]["via"], "none");
        assert_eq!(r["looks"], json!(["desktop"]));
        assert_eq!(r["resume"], "none");
    }

    #[test]
    fn runtime_session_gateway_many_agents_unpicked_is_pick_agent() {
        let r = card("grok-bot", None, connected(HOST_THIS_DEVICE, None));
        assert_eq!((r["state"].as_str(), r["connect"]["reason"].as_str()), (Some("connect"), Some("pick_agent")));
        assert_eq!(r["connect"]["action"]["kind"], "pick_agent");
        assert_eq!(r["window"]["kind"], "cdp");
        assert_eq!(r["window"]["available"], false);
        assert_eq!(r["window"]["reason"], "pick_agent");
        assert_eq!(r["gateway"]["lane"]["browser"], "app");
    }

    #[test]
    fn runtime_session_gateway_idle_card_lists_window_look() {
        let r = card("dots", Some("chrome_profile"), connected(HOST_THIS_DEVICE, Some("dot:1")));
        assert_eq!(r["state"], "idle");
        assert_eq!(r["looks"], json!(["desktop", "window"]));
        assert_eq!(r["window"], json!({ "kind": "cdp", "available": true, "reason": null,
                                         "input": { "supported": true, "via": "cdp_input", "best_effort": false } }));
        assert_eq!(r["gateway"]["externalAgentId"], "dot:1");
        assert_eq!(r["gateway"]["vendorBotId"], "bot_1");
        assert!(!r["looks"].as_array().unwrap().iter().any(|l| l == "terminal"), "a gateway card never has a terminal look");
    }

    #[test]
    fn runtime_session_gateway_safari_lane_is_capture_via_apple_events() {
        let r = card("dots", Some("safari"), connected(HOST_THIS_DEVICE, Some("dot:1")));
        assert_eq!(r["gateway"]["lane"]["browser"], "safari");
        assert_eq!(r["window"]["kind"], "capture");
        assert_eq!(r["window"]["input"], json!({ "supported": true, "via": "apple_events", "best_effort": true }));
    }

    #[test]
    fn runtime_session_gateway_one_agent_vendor_needs_no_pick() {
        let r = card("claude-duet", None, connected(HOST_THIS_DEVICE, None));
        assert_eq!(r["state"], "idle");
    }

    #[test]
    fn runtime_session_gateway_account_not_signed_in_is_connect_sign_in() {
        let mut facts = connected(HOST_THIS_DEVICE, Some("a"));
        facts.state = "AUTHENTICATING".into();
        let r = card("claude-duet", None, facts);
        assert_eq!((r["connect"]["reason"].as_str(), r["connect"]["action"]["kind"].as_str()), (Some("not_signed_in"), Some("sign_in")));
        assert_eq!(r["window"]["reason"], "not_signed_in");
    }

    // ─── D6 error map: one test per row ───

    #[test]
    fn runtime_session_gateway_error_auth_required_and_revoked_are_not_signed_in() {
        for code in ["AUTH_REQUIRED", "AUTH_REVOKED"] {
            let (r, _) = applied(card("claude-duet", None, connected(HOST_THIS_DEVICE, Some("a"))), code, None);
            assert_eq!(r["state"], "connect", "{code}");
            assert_eq!(r["connect"]["reason"], "not_signed_in", "{code}");
            assert_eq!(r["connect"]["action"]["kind"], "sign_in", "{code}");
            assert_eq!(r["connect"]["launch"]["web"], "https://claude.ai/duet", "{code}: the launch link stays");
        }
    }

    #[test]
    fn runtime_session_gateway_error_vendor_unavailable_app_lane_is_app_not_running() {
        let (r, _) = applied(card("grok-bot", None, connected(HOST_THIS_DEVICE, Some("grok-bot:Scout"))), "VENDOR_UNAVAILABLE", None);
        assert_eq!((r["state"].as_str(), r["connect"]["reason"].as_str()), (Some("connect"), Some("app_not_running")));
        assert_eq!(r["connect"]["action"]["kind"], "relaunch_app");
    }

    #[test]
    fn runtime_session_gateway_error_vendor_unavailable_browser_lane_is_blocked() {
        let (r, _) = applied(card("claude-duet", None, connected(HOST_THIS_DEVICE, Some("a"))), "VENDOR_UNAVAILABLE", None);
        assert_eq!((r["state"].as_str(), r["block"]["reason"].as_str()), (Some("blocked"), Some("vendor_unavailable")));
        assert_eq!(r["block"]["action"], json!({ "kind": "launch", "url": "https://claude.ai/duet" }));
        assert_eq!(r["window"]["available"], false);
        assert_eq!(r["window"]["reason"], "blocked");
    }

    #[test]
    fn runtime_session_gateway_error_gateway_offline_cloud_is_host_offline() {
        for code in ["GATEWAY_OFFLINE", "GATEWAY_UNAVAILABLE"] {
            let (r, _) = applied(card("dots", Some("chrome_profile"), connected(HOST_CLOUD, Some("dot:1"))), code, None);
            assert_eq!((r["state"].as_str(), r["connect"]["reason"].as_str()), (Some("connect"), Some("host_offline")), "{code}");
            assert_eq!(r["connect"]["action"]["kind"], "connect_computer");
            assert_eq!(r["gateway"]["host"]["online"], false);
            assert_eq!(r["gateway"]["host"]["kind"], "cloud_computer");
        }
    }

    #[test]
    fn runtime_session_gateway_error_gateway_offline_this_device_is_no_computer() {
        let (r, _) = applied(card("dots", Some("chrome_profile"), connected(HOST_THIS_DEVICE, Some("dot:1"))), "GATEWAY_OFFLINE", None);
        assert_eq!((r["state"].as_str(), r["connect"]["reason"].as_str()), (Some("connect"), Some("no_computer")));
        assert_eq!(r["connect"]["action"]["kind"], "connect_computer");
    }

    #[test]
    fn runtime_session_gateway_error_rate_limited_pauses_until_retry() {
        let (r, _) = applied(card("claude-duet", None, connected(HOST_THIS_DEVICE, Some("a"))), "RATE_LIMITED", Some(90_000));
        assert_eq!(r["state"], "paused");
        assert_eq!(r["pause"], json!({ "reason": "rate_limited", "retryAt": "2026-12-04T15:01:30Z" }));
        assert_eq!(r["window"]["available"], true, "a paused card keeps its window");
        let (r, _) = applied(card("claude-duet", None, connected(HOST_THIS_DEVICE, Some("a"))), "RATE_LIMITED", None);
        assert_eq!(r["pause"]["retryAt"], "2026-12-04T15:00:30Z", "no hint waits 30 s");
    }

    #[test]
    fn runtime_session_gateway_error_lane_blocked_is_blocked_never_solved() {
        let (r, outcome) = applied(card("dots", Some("safari"), connected(HOST_THIS_DEVICE, Some("dot:1"))), "LANE_BLOCKED", None);
        assert_eq!((r["state"].as_str(), r["block"]["reason"].as_str()), (Some("blocked"), Some("lane_blocked")));
        assert_eq!(r["block"]["action"]["kind"], "launch");
        assert!(matches!(outcome, CardOutcome::Blocked { gap: false, .. }));
    }

    #[test]
    fn runtime_session_gateway_error_adapter_drift_blocks_with_launch_and_one_gap() {
        let (r, outcome) = applied(card("grok-bot", None, connected(HOST_THIS_DEVICE, Some("grok-bot:Scout"))), "ADAPTER_DRIFT", None);
        assert_eq!((r["state"].as_str(), r["block"]["reason"].as_str()), (Some("blocked"), Some("adapter_drift")));
        assert_eq!(r["block"]["action"], json!({ "kind": "open_app", "url": "https://grok.com/product/bot" }));
        assert!(matches!(outcome, CardOutcome::Blocked { gap: true, .. }));
        let (r, _) = applied(card("claude-duet", None, connected(HOST_THIS_DEVICE, Some("a"))), "ADAPTER_DRIFT", None);
        assert_eq!(r["block"]["action"]["kind"], "launch", "a browser lane links to the vendor site");
    }

    #[test]
    fn runtime_session_gateway_error_approval_required_is_needs_approval() {
        let (r, outcome) = applied(card("claude-duet", None, connected(HOST_THIS_DEVICE, Some("a"))), "APPROVAL_REQUIRED", None);
        assert_eq!(outcome, CardOutcome::NeedsApproval);
        assert_eq!(r["state"], "needs_approval");
        assert_eq!(r["window"]["available"], true);
    }

    #[test]
    fn runtime_session_gateway_error_policy_denied_is_refused() {
        let (r, _) = applied(card("claude-duet", None, connected(HOST_THIS_DEVICE, Some("a"))), "POLICY_DENIED", None);
        assert_eq!((r["state"].as_str(), r["block"]["reason"].as_str()), (Some("blocked"), Some("refused")));
        assert_eq!(r["block"]["action"], json!({ "kind": "none", "url": null }));
    }

    #[test]
    fn runtime_session_gateway_error_unknown_ends_the_turn_idle() {
        let (r, outcome) = applied(card("claude-duet", None, connected(HOST_THIS_DEVICE, Some("a"))), "CONTEXT_BUSY", None);
        assert_eq!(outcome, CardOutcome::Unmapped);
        assert_eq!(r["state"], "idle");
        assert_eq!(r["lastError"], "x");
    }

    #[test]
    fn runtime_session_gateway_binding_not_ready_reads_the_binding_state() {
        assert_eq!(binding_code("NEEDS_AUTH"), "AUTH_REQUIRED");
        assert_eq!(binding_code("DISABLED"), "LANE_BLOCKED");
        assert_eq!(binding_code("DEGRADED"), "ADAPTER_DRIFT");
        assert_eq!(binding_code("PAUSED"), "RATE_LIMITED");
    }

    // ─── Window input rules ───

    fn input(interacting: bool, events: Vec<Value>) -> WindowInputBody {
        WindowInputBody { rev: 3, interacting, events }
    }

    fn click() -> Value {
        json!({ "type": "mouse", "action": "click", "x": 0.4, "y": 0.2, "button": "left" })
    }

    fn live_window(read_ms_ago: i64) -> (Value, i64) {
        let mut r = card("claude-duet", None, connected(HOST_THIS_DEVICE, Some("a")));
        let now_ms = 1_800_000_000_000;
        r[WINDOW_READ_AT] = json!(now_ms - read_ms_ago);
        (r, now_ms)
    }

    fn code(result: Result<(), Failure>) -> (StatusCode, String) {
        let (status, body) = result.unwrap_err();
        (status, body["error"].as_str().unwrap_or_default().to_string())
    }

    #[test]
    fn runtime_session_gateway_window_input_needs_interacting_and_a_fresh_frame() {
        let (r, now_ms) = live_window(1_000);
        assert!(check_window_input(&r, &input(true, vec![click()]), now_ms).is_ok());
        assert_eq!(code(check_window_input(&r, &input(false, vec![click()]), now_ms)), (StatusCode::CONFLICT, "not_interacting".into()));
        let (stale, now_ms) = live_window(5_000);
        assert_eq!(code(check_window_input(&stale, &input(true, vec![click()]), now_ms)), (StatusCode::CONFLICT, "not_interacting".into()));
        let mut never = stale.clone();
        never.as_object_mut().unwrap().remove(WINDOW_READ_AT);
        assert_eq!(code(check_window_input(&never, &input(true, vec![click()]), now_ms)).1, "not_interacting");
    }

    #[test]
    fn runtime_session_gateway_window_input_limits_are_429() {
        let (r, now_ms) = live_window(100);
        assert_eq!(code(check_window_input(&r, &input(true, vec![click(); 65]), now_ms)), (StatusCode::TOO_MANY_REQUESTS, "rate_limited".into()));
        let long = json!({ "type": "text", "text": "a".repeat(2_001) });
        assert_eq!(code(check_window_input(&r, &input(true, vec![long]), now_ms)).1, "rate_limited");
        let mut busy = r.clone();
        busy["inputTimes"] = json!([[now_ms - 200, 60], [now_ms - 900, 40], [now_ms - 1_500, 64]]);
        assert!(check_window_input(&busy, &input(true, vec![click(); 20]), now_ms).is_ok(), "100 in the last second + 20 = 120");
        assert_eq!(code(check_window_input(&busy, &input(true, vec![click(); 21]), now_ms)).1, "rate_limited");
    }

    #[test]
    fn runtime_session_gateway_window_input_rejects_unknown_keys_and_values() {
        let (r, now_ms) = live_window(100);
        for bad in [
            json!({ "type": "mouse", "action": "click", "x": 0.4, "y": 0.2, "script": "x" }),
            json!({ "type": "mouse", "action": "click", "x": 1.4, "y": 0.2 }),
            json!({ "type": "key", "action": "press", "key": "Enter" }),
            json!({ "type": "clipboard", "text": "x" }),
            json!({ "type": "key", "action": "down", "key": "a", "modifiers": ["hyper"] }),
        ] {
            assert_eq!(code(check_window_input(&r, &input(true, vec![bad.clone()]), now_ms)), (StatusCode::BAD_REQUEST, "bad_input".into()), "{bad}");
        }
        let fine = vec![
            json!({ "type": "key", "action": "down", "key": "Enter", "code": "Enter", "modifiers": [] }),
            json!({ "type": "text", "text": "Hi Joe" }),
            json!({ "type": "mouse", "action": "wheel", "x": 0.5, "y": 0.5, "deltaX": 0, "deltaY": 120, "modifiers": ["shift"] }),
        ];
        assert!(check_window_input(&r, &input(true, fine), now_ms).is_ok());
    }

    #[test]
    fn runtime_session_gateway_window_input_password_or_challenge_is_sign_in_elsewhere() {
        let (mut r, now_ms) = live_window(100);
        r["windowFocus"] = json!("password");
        let (status, body) = check_window_input(&r, &input(true, vec![click()]), now_ms).unwrap_err();
        assert_eq!((status, body["error"].as_str()), (StatusCode::CONFLICT, Some("sign_in_elsewhere")));
        assert_eq!(body["connect"]["action"]["kind"], "sign_in");
        let (blocked, _) = applied(card("dots", Some("safari"), connected(HOST_THIS_DEVICE, Some("dot:1"))), "LANE_BLOCKED", None);
        let mut blocked = blocked;
        blocked[WINDOW_READ_AT] = json!(now_ms - 100);
        assert_eq!(code(check_window_input(&blocked, &input(true, vec![click()]), now_ms)).1, "sign_in_elsewhere");
    }

    #[test]
    fn runtime_session_gateway_window_input_refused_without_a_computer() {
        for (host, reason) in [(HOST_CLOUD, "host_offline"), (HOST_THIS_DEVICE, "no_computer")] {
            let (mut r, _) = applied(card("dots", Some("chrome_profile"), connected(host, Some("dot:1"))), "GATEWAY_OFFLINE", None);
            assert_eq!(r["connect"]["reason"], reason);
            let now_ms = 1_800_000_000_000;
            r[WINDOW_READ_AT] = json!(now_ms - 100);
            assert_eq!(code(check_window_input(&r, &input(true, vec![click()]), now_ms)), (StatusCode::CONFLICT, "host_offline".into()), "{reason}");
        }
    }

    #[test]
    fn runtime_session_gateway_note_input_keeps_only_the_last_second() {
        let mut r = json!({ "inputTimes": [[0, 50]] });
        note_input(&mut r, 3, 5_000);
        note_input(&mut r, 2, 5_400);
        assert_eq!(r["inputTimes"], json!([[5_000, 3], [5_400, 2]]));
        assert_eq!(recent_events(&r, 5_900), 5);
        assert_eq!(recent_events(&r, 6_100), 2);
    }

    // ─── Slug and avatar ───

    #[test]
    fn runtime_session_gateway_vendor_slug_is_stable_and_valid() {
        let a = vendor_slug("grok-bot", "pab_1", "grok-bot:Scout");
        assert_eq!(a, vendor_slug("grok-bot", "pab_1", "grok-bot:Scout"));
        assert_ne!(a, vendor_slug("grok-bot", "pab_1", "grok-bot:Nova"));
        assert!(crate::factory_bots::valid_slug(&a), "{a}");
        let long = vendor_slug(&"Very Long Runtime Name ".repeat(5), "pab", "x");
        assert!(crate::factory_bots::valid_slug(&long) && long.len() <= 64, "{long}");
    }

    #[test]
    fn runtime_session_gateway_avatar_choices() {
        let registry = gateway_registry();
        let entry = registry.get("grok-bot");
        for ok in ["official", "fighter", "gizzi/sprite-2"] {
            assert!(avatar_allowed(entry, ok), "{ok}");
        }
        for bad in ["terminal", "Gizzi/Sprite", "a/b/c", "", "pack/"] {
            assert!(!avatar_allowed(entry, bad), "{bad}");
        }
    }

    // ─── Through the store ───

    #[test]
    fn runtime_session_gateway_create_stores_a_gateway_card_with_hidden_keys() {
        let db = DbHandle::new_memory().unwrap();
        crate::project_session_routes::register_owner(&db, "ses_gw", "u1").unwrap();
        let registry = gateway_registry();
        let body = crate::runtime_sessions::CreateBody {
            runtime_id: "grok-bot".into(),
            host: crate::runtime_sessions::HostRef { session_id: "ses_gw".into(), kind: "chat".into() },
            cwd: None,
            driver: None,
            terminal_id: None,
            gateway: None,
        };
        let out = crate::runtime_sessions::create_or_resume(&db, "u1", &body, &registry, |_| false).unwrap();
        let session = &out["session"];
        assert_eq!(session["driver"], "gateway");
        assert_eq!(session["connect"]["reason"], "not_connected");
        for key in HIDDEN_KEYS {
            assert!(session.get(key).is_none(), "{key} is server-side");
        }
        let id = session["id"].as_str().unwrap();
        mark_window_read(&db, "u1", id).unwrap();
        assert!(get_one(&db, "u1", id).unwrap()[WINDOW_READ_AT].is_i64());
        assert_eq!(set_avatar(&db, "u1", id, "terminal").unwrap_err().1["error"], "avatar_not_available");
    }

    // ─── Window frames (step 8b) ───

    /// The lane's gateway on this computer: records every call, answers a
    /// frame read with the next queued frame (none queued = 204).
    #[derive(Default)]
    struct FakeLane {
        calls: std::sync::Mutex<Vec<String>>,
        frames: std::sync::Mutex<std::collections::VecDeque<Value>>,
        /// When set, every frame read is refused with this `(status, body)`.
        frame_error: std::sync::Mutex<Option<(u16, Value)>>,
    }

    #[async_trait]
    impl LocalGateway for FakeLane {
        async fn call(&self, method: Method, path: &str, _body: Option<Value>) -> Result<Value, (u16, Value)> {
            self.calls.lock().unwrap().push(format!("{method} {path}"));
            if path.contains("/window/frame") {
                if let Some(e) = self.frame_error.lock().unwrap().clone() {
                    return Err(e);
                }
                return Ok(self.frames.lock().unwrap().pop_front().unwrap_or(Value::Null));
            }
            Ok(json!({ "available": true }))
        }
    }

    /// An idle Claude Duet card (one agent, Chrome lane, cdp window) on a
    /// connected this-device account `pab_w`.
    fn window_card(db: &DbHandle) -> String {
        crate::project_session_routes::register_owner(db, "ses_win", "u1").unwrap();
        db.connect()
            .unwrap()
            .execute(
                "INSERT INTO provider_account_bindings (id, owner, vendor, auth_type, state, created_at, updated_at) VALUES ('pab_w', 'u1', 'claude-duet', 'browser_session', 'CONNECTED', 't', 't')",
                [],
            )
            .unwrap();
        let body = crate::runtime_sessions::CreateBody {
            runtime_id: "claude-duet".into(),
            host: crate::runtime_sessions::HostRef { session_id: "ses_win".into(), kind: "chat".into() },
            cwd: None,
            driver: None,
            terminal_id: None,
            gateway: Some(GatewayBody { account_binding_id: Some("pab_w".into()), ..Default::default() }),
        };
        let out = crate::runtime_sessions::create_or_resume(db, "u1", &body, &gateway_registry(), |_| false).unwrap();
        assert_eq!(out["session"]["window"]["available"], true, "{}", out["session"]);
        out["session"]["id"].as_str().unwrap().to_string()
    }

    fn jpeg(rev: u64, extra: Value) -> Value {
        let mut f = json!({ "rev": rev, "mime": "image/jpeg", "data": "AAAA", "width": 1280, "height": 800, "at": "2026-12-04T15:00:00Z",
                            "input": { "supported": true, "via": "cdp_input", "scale": 1 } });
        for (k, v) in extra.as_object().cloned().unwrap_or_default() {
            f[k] = v;
        }
        f
    }

    #[tokio::test]
    async fn runtime_session_gateway_window_frame_starts_once_marks_reads_and_keeps_rev_and_focus() {
        let db = DbHandle::new_memory().unwrap();
        let id = window_card(&db);
        let lane = FakeLane::default();
        let relay = crate::gateway_vendor_host::HttpCloudRelay::from_env();
        let auth = Auth::from_headers(&HeaderMap::new());
        lane.frames.lock().unwrap().push_back(jpeg(3, json!({ "focus": "password", "secret": "x" })));
        // First read: start, then the frame; the wait is capped at 25 s.
        let frame = window_frame(&db, &relay, &lane, &auth, "u1", &id, 0, 60_000).await.unwrap().unwrap();
        assert_eq!(*lane.calls.lock().unwrap(), ["POST v1/accounts/pab_w/window/start", "GET v1/accounts/pab_w/window/frame?after=0&wait=25000"]);
        assert_eq!(frame["rev"], 3);
        assert_eq!(frame["input"]["via"], "cdp_input");
        assert!(frame.get("focus").is_none() && frame.get("secret").is_none(), "only the contract's keys: {frame}");
        let r = get_one(&db, "u1", &id).unwrap();
        assert!(r[WINDOW_READ_AT].is_i64());
        assert_eq!((r["windowRev"].as_u64(), r["windowFocus"].as_str()), (Some(3), Some("password")));
        assert_eq!(envelope_window(&r), json!({ "available": true, "rev": 3 }));
        // Rule 4 now holds on this side too.
        let body = WindowInputBody { rev: 3, interacting: true, events: vec![json!({ "type": "text", "text": "hi" })] };
        let now_ms = chrono::Utc::now().timestamp_millis();
        assert_eq!(check_window_input(&r, &body, now_ms).unwrap_err().1["error"], "sign_in_elsewhere");
        // Nothing newer: 204 (None), no second start, the read still counts.
        assert!(window_frame(&db, &relay, &lane, &auth, "u1", &id, 3, 1_000).await.unwrap().is_none());
        assert_eq!(lane.calls.lock().unwrap().iter().filter(|c| c.ends_with("/start")).count(), 1);
        assert!(get_one(&db, "u1", &id).unwrap()[WINDOW_READ_AT].as_i64() >= r[WINDOW_READ_AT].as_i64());
        // A frame with no focus hint clears it; input is allowed again.
        lane.frames.lock().unwrap().push_back(jpeg(4, json!({})));
        assert_eq!(window_frame(&db, &relay, &lane, &auth, "u1", &id, 3, 0).await.unwrap().unwrap()["rev"], 4);
        let r = get_one(&db, "u1", &id).unwrap();
        assert!(r["windowFocus"].is_null());
        assert!(check_window_input(&r, &body, chrono::Utc::now().timestamp_millis()).is_ok());
        // Leaving the Live window stops the capture; the next read starts it again.
        window_stop(&db, &relay, &lane, &auth, "u1", &id).await.unwrap();
        assert!(lane.calls.lock().unwrap().last().unwrap().ends_with("pab_w/window/stop"));
        assert!(get_one(&db, "u1", &id).unwrap()["windowRev"].is_null());
        window_frame(&db, &relay, &lane, &auth, "u1", &id, 0, 0).await.unwrap();
        assert_eq!(lane.calls.lock().unwrap().iter().filter(|c| c.ends_with("/start")).count(), 2);
    }

    #[tokio::test]
    async fn runtime_session_gateway_window_frame_counter_resets_after_stop_and_stale_after() {
        let db = DbHandle::new_memory().unwrap();
        let id = window_card(&db);
        let lane = FakeLane::default();
        let relay = crate::gateway_vendor_host::HttpCloudRelay::from_env();
        let auth = Auth::from_headers(&HeaderMap::new());
        lane.frames.lock().unwrap().push_back(jpeg(7, json!({})));
        window_frame(&db, &relay, &lane, &auth, "u1", &id, 0, 0).await.unwrap();
        window_stop(&db, &relay, &lane, &auth, "u1", &id).await.unwrap();
        assert!(get_one(&db, "u1", &id).unwrap()["windowRev"].is_null());
        // The card still holds after=7; the restarted gateway counts from 0.
        lane.calls.lock().unwrap().clear();
        lane.frames.lock().unwrap().push_back(jpeg(1, json!({})));
        let frame = window_frame(&db, &relay, &lane, &auth, "u1", &id, 7, 0).await.unwrap().unwrap();
        assert_eq!(frame["rev"], 1);
        assert_eq!(*lane.calls.lock().unwrap(), ["POST v1/accounts/pab_w/window/start", "GET v1/accounts/pab_w/window/frame?after=0&wait=0"]);
        assert_eq!(get_one(&db, "u1", &id).unwrap()["windowRev"], 1);
        // An `after` ahead of the counter reads from 0, with no second start.
        lane.calls.lock().unwrap().clear();
        window_frame(&db, &relay, &lane, &auth, "u1", &id, 9, 0).await.unwrap();
        assert_eq!(*lane.calls.lock().unwrap(), ["GET v1/accounts/pab_w/window/frame?after=0&wait=0"]);
    }

    /// This computer's gateway for the sign-in window tests: no accounts yet,
    /// `window/show` answers `show_status`, status says ready.
    struct SignInGw {
        calls: std::sync::Mutex<Vec<String>>,
        show_status: u16,
    }

    #[async_trait]
    impl LocalGateway for SignInGw {
        async fn call(&self, method: Method, path: &str, _body: Option<Value>) -> Result<Value, (u16, Value)> {
            self.calls.lock().unwrap().push(format!("{method} {path}"));
            if path.ends_with("/window/show") && self.show_status != 200 {
                return Err((self.show_status, json!({ "error": "not found" })));
            }
            Ok(match (method.as_str(), path) {
                ("GET", "v1/accounts") => json!([]),
                ("POST", "v1/accounts") => json!({ "account_id": "gw_1", "session_health": "none" }),
                ("GET", p) if p.ends_with("/status") => json!({ "session_health": "ready" }),
                _ => json!({}),
            })
        }
    }

    struct NoTx;

    #[async_trait]
    impl crate::gateway_runner::AaiTransport for NoTx {
        async fn call(&self, _owner: &str, _op: &str, _binding: &Value, _input: Value) -> Result<Value, crate::gateway_runner::AaiError> {
            Err(crate::gateway_runner::AaiError::new("UNSUPPORTED", "not in this test"))
        }
    }

    async fn run_connect(db: &DbHandle, gw: &SignInGw, id: &str, action: &str) -> Result<Value, Failure> {
        let relay = crate::gateway_vendor_host::HttpCloudRelay::from_env();
        let auth = Auth::from_headers(&HeaderMap::new());
        let body = ConnectBody { action: action.into(), external_agent_id: None };
        connect(db, &NoTx, &relay, gw, &auth, "u1", id, false, body).await
    }

    #[tokio::test]
    async fn runtime_session_gateway_sign_in_shows_the_window_on_the_login_id_and_check_hides_it() {
        let db = DbHandle::new_memory().unwrap();
        let id = window_card(&db);
        let gw = SignInGw { calls: Default::default(), show_status: 200 };
        let out = run_connect(&db, &gw, &id, "sign_in").await.unwrap();
        assert_eq!((out["gatewayAccountId"].as_str(), out["window"].as_str()), (Some("gw_1"), Some("shown")));
        let calls = gw.calls.lock().unwrap().clone();
        let login = calls.iter().position(|c| c == "POST v1/accounts").expect("login created");
        assert_eq!(calls[login + 1..].iter().filter(|c| c.as_str() == "POST v1/accounts/gw_1/window/show").count(), 1, "{calls:?}");
        // Signed in: the check puts the window away on the same id.
        let _ = run_connect(&db, &gw, &id, "check").await;
        assert!(gw.calls.lock().unwrap().iter().any(|c| c == "POST v1/accounts/gw_1/window/hide"));
    }

    #[tokio::test]
    async fn runtime_session_gateway_sign_in_still_answers_when_window_show_is_404() {
        let db = DbHandle::new_memory().unwrap();
        let id = window_card(&db);
        let gw = SignInGw { calls: Default::default(), show_status: 404 };
        let out = run_connect(&db, &gw, &id, "sign_in").await.unwrap();
        assert_eq!((out["window"].as_str(), out["gatewayAccountId"].as_str(), out["opened"].as_str()), (Some("not_shown"), Some("gw_1"), Some(HOST_THIS_DEVICE)));
    }

    #[tokio::test]
    async fn runtime_session_gateway_window_frame_is_owner_only_and_needs_a_window() {
        let db = DbHandle::new_memory().unwrap();
        let id = window_card(&db);
        let lane = FakeLane::default();
        let relay = crate::gateway_vendor_host::HttpCloudRelay::from_env();
        let auth = Auth::from_headers(&HeaderMap::new());
        let err = window_frame(&db, &relay, &lane, &auth, "u2", &id, 0, 0).await.unwrap_err();
        assert_eq!(err.0, StatusCode::NOT_FOUND, "someone else's card is not found");
        // No window while the card is blocked (a challenge).
        with_record(&db, "u1", &id, |_, r| {
            set_state(r, "blocked", Value::Null, Value::Null, block_of("lane_blocked", "check".into(), "launch", None));
            Ok(())
        })
        .unwrap();
        let err = window_frame(&db, &relay, &lane, &auth, "u1", &id, 0, 0).await.unwrap_err();
        assert_eq!((err.0, err.1["error"].as_str()), (StatusCode::NOT_FOUND, Some("window_not_available")));
        assert!(lane.calls.lock().unwrap().is_empty(), "nothing reached the gateway");
    }

    #[tokio::test]
    async fn runtime_session_gateway_frames_unavailable_is_a_200_state_not_an_error() {
        let db = DbHandle::new_memory().unwrap();
        let id = window_card(&db);
        let lane = FakeLane::default();
        *lane.frame_error.lock().unwrap() = Some((409, json!({ "error": "frames_unavailable" })));
        let relay = crate::gateway_vendor_host::HttpCloudRelay::from_env();
        let auth = Auth::from_headers(&HeaderMap::new());
        let out = window_frame(&db, &relay, &lane, &auth, "u1", &id, 0, 0).await.unwrap().unwrap();
        assert_eq!(out, json!({ "frame": null, "rev": 0, "unavailable": "frames_unavailable", "hint": "show_window" }));
        // Still a read (the card is watching) and not started a second time.
        assert!(get_one(&db, "u1", &id).unwrap()[WINDOW_READ_AT].is_i64());
        window_frame(&db, &relay, &lane, &auth, "u1", &id, 0, 0).await.unwrap().unwrap();
        assert_eq!(lane.calls.lock().unwrap().iter().filter(|c| c.ends_with("/window/start")).count(), 1);
        // Any other refusal is still an error: a closed window is 409 (`window_failure`), a lane fault 502.
        *lane.frame_error.lock().unwrap() = Some((502, json!({ "error": "window_unavailable" })));
        assert_eq!(window_frame(&db, &relay, &lane, &auth, "u1", &id, 0, 0).await.unwrap_err().0, StatusCode::CONFLICT);
        *lane.frame_error.lock().unwrap() = Some((502, json!({ "error": "lane_crashed" })));
        assert_eq!(window_frame(&db, &relay, &lane, &auth, "u1", &id, 0, 0).await.unwrap_err().0, StatusCode::BAD_GATEWAY);
    }

    #[tokio::test]
    async fn runtime_session_gateway_show_window_shows_then_starts_and_is_owner_only() {
        let db = DbHandle::new_memory().unwrap();
        let id = window_card(&db);
        let lane = FakeLane::default();
        let relay = crate::gateway_vendor_host::HttpCloudRelay::from_env();
        let auth = Auth::from_headers(&HeaderMap::new());
        let body = || ConnectBody { action: "show_window".into(), external_agent_id: None };
        let out = connect(&db, &NoTx, &relay, &lane, &auth, "u1", &id, false, body()).await.unwrap();
        assert_eq!(out["window"], "shown");
        assert_eq!(*lane.calls.lock().unwrap(), ["POST v1/accounts/pab_w/window/show", "POST v1/accounts/pab_w/window/start"]);
        let err = connect(&db, &NoTx, &relay, &lane, &auth, "u2", &id, false, body()).await.unwrap_err();
        assert_eq!(err.0, StatusCode::NOT_FOUND);
        assert_eq!(lane.calls.lock().unwrap().len(), 2, "the other owner reached nothing");
    }

    #[test]
    fn runtime_session_gateway_health_plan_none_is_connect_no_plan_with_no_window() {
        let (r, outcome) = applied(card("dots", None, connected(HOST_THIS_DEVICE, Some("dots:Ann"))), "NO_PLAN", None);
        assert!(matches!(outcome, CardOutcome::Connect(_)));
        assert_eq!((r["state"].as_str(), r["connect"]["reason"].as_str()), (Some("connect"), Some("no_plan")));
        assert_eq!(r["connect"]["action"]["kind"], "none");
        assert_eq!(r["connect"]["action"]["url"], "https://chatgpt.com/dots");
        assert_eq!((r["window"]["kind"].as_str(), r["window"]["available"].as_bool()), (Some("none"), Some(false)));
        assert_eq!(r["looks"], json!(["desktop"]));
    }

    // ─── Fixtures (handoff vendor-session.*.json, one test per stateExamples key) ───
    //
    // Each test builds the example's card with the functions the driver runs
    // (`decorate_new`, `evaluate`, `set_state`, `map_error` + `apply_outcome`,
    // `refresh_window`, `apply_avatar`) and compares what the contract fixes:
    // state, connect, pause, block, window, looks, avatar, lane and host. The
    // fixtures' sentences (`message`) are illustrations and are not compared.

    fn fx(text: &str, key: &str) -> Value {
        let f = fixtures::load(text);
        let want = if key == "session" { f["session"].clone() } else { f["stateExamples"][key].clone() };
        assert!(want.is_object(), "fixture has {key}");
        want
    }

    /// A new card on the example's runtime and lane, evaluated against the
    /// account the example shows (`account_state` = `provider_account_bindings.state`).
    fn fx_card(want: &Value, account_state: &str) -> Value {
        let registry = fixtures::registry();
        let entry = registry.get(want["runtimeId"].as_str().unwrap()).unwrap();
        let mut record = json!({ "id": want["id"], "runtimeId": entry.id, "name": entry.name, "state": "idle", "connect": null,
                                 "look": "desktop", "banner": { "plan": "" } });
        let browser = want["gateway"]["lane"]["browser"].as_str().filter(|b| *b != "app").map(str::to_string);
        decorate_new(&mut record, entry, Some(&GatewayBody { browser, ..Default::default() }));
        let gw = &want["gateway"];
        let facts = match gw["accountBindingId"].as_str() {
            None => AccountFacts::default(),
            Some(aid) => {
                let host_kind = gw["host"]["kind"].as_str().unwrap().to_string();
                AccountFacts {
                    account_binding_id: Some(aid.into()),
                    vendor: gw["pack"].as_str().unwrap_or_default().into(),
                    state: account_state.into(),
                    host_runtime_id: (host_kind == HOST_CLOUD).then(|| "rt_cloud".to_string()),
                    host_kind,
                    host_state: "ready".into(),
                    remote_account_id: None,
                    bound_agent: gw["externalAgentId"].as_str().map(|ext| {
                        (gw["vendorBotId"].as_str().unwrap_or_default().to_string(), ext.to_string(), gw["agentName"].as_str().map(str::to_string))
                    }),
                }
            }
        };
        evaluate(&mut record, &facts, now());
        record
    }

    /// A turn running on the card ends in the AAI error `code`.
    fn fx_error(mut record: Value, code: &str, retry_after_ms: Option<u64>) -> Value {
        set_state(&mut record, "live", Value::Null, Value::Null, Value::Null);
        let outcome = map_error(&record, code, retry_after_ms, now());
        apply_outcome(&mut record, &outcome, code);
        record
    }

    /// Milliseconds from the test clock to the example's `pause.retryAt`.
    fn retry_ms(want: &Value) -> Option<u64> {
        let at = chrono::DateTime::parse_from_rfc3339(want["pause"]["retryAt"].as_str().unwrap()).unwrap().with_timezone(&chrono::Utc);
        Some((at - now()).num_milliseconds() as u64)
    }

    /// `got` (as a client reads it) matches the fixture on every field the
    /// contract fixes, plus the rules every fixture shares. Tolerated
    /// differences, each named here: `window.input.best_effort` is compared
    /// only where the fixture states it (the record always carries it, most
    /// examples leave it out); `connect.launch` and `connect.choices` only where
    /// the fixture has them (the contract keeps the launch link on every
    /// connect state, two examples omit it); `block.action.url` unless
    /// `check_block_url` is false (see `fixture_claude_duet_blocked_vendor_unavailable`).
    fn assert_fixture(record: &Value, want: &Value, check_block_url: bool) {
        let label = want["id"].as_str().unwrap_or("?").to_string();
        let got = &crate::runtime_sessions::public_view(record);
        for key in HIDDEN_KEYS {
            assert!(got.get(key).is_none(), "{label}: {key} is server-side");
        }
        assert_eq!(got["driver"], "gateway", "{label}");
        assert_eq!(got["state"], want["state"], "{label} state");
        assert_eq!(got["looks"], want["looks"], "{label} looks");
        assert_eq!(got["look"], want["look"], "{label} look");
        assert_eq!(got["avatar"], want["avatar"], "{label} avatar");
        assert_eq!(got["resume"], "none", "{label}");
        assert_eq!(got["gateway"]["lane"]["browser"], want["gateway"]["lane"]["browser"], "{label} lane");
        assert_eq!(got["gateway"]["host"]["kind"], want["gateway"]["host"]["kind"], "{label} host");
        assert_eq!(got["gateway"]["host"]["online"], want["gateway"]["host"]["online"], "{label} host online");
        // connect
        let (gc, wc) = (&got["connect"], &want["connect"]);
        if wc.is_null() {
            assert!(gc.is_null(), "{label}: connect {gc}");
        } else {
            assert_eq!(gc["reason"], wc["reason"], "{label} connect.reason");
            for (k, v) in wc["action"].as_object().unwrap() {
                assert_eq!(&gc["action"][k], v, "{label} connect.action.{k}");
            }
            for k in ["launch", "choices"] {
                if let Some(v) = wc.get(k) {
                    assert_eq!(&gc[k], v, "{label} connect.{k}");
                }
            }
        }
        assert_eq!(got["pause"], want["pause"], "{label} pause");
        // block
        let (gb, wb) = (&got["block"], &want["block"]);
        if wb.is_null() {
            assert!(gb.is_null(), "{label}: block {gb}");
        } else {
            assert_eq!(gb["reason"], wb["reason"], "{label} block.reason");
            assert_eq!(gb["action"]["kind"], wb["action"]["kind"], "{label} block.action.kind");
            if check_block_url {
                assert_eq!(gb["action"]["url"], wb["action"]["url"], "{label} block.action.url");
            }
        }
        // window
        let (gw, ww) = (&got["window"], &want["window"]);
        for k in ["kind", "available", "reason"] {
            assert_eq!(gw[k], ww[k], "{label} window.{k}");
        }
        for k in ["supported", "via"] {
            assert_eq!(gw["input"][k], ww["input"][k], "{label} window.input.{k}");
        }
        if let Some(v) = ww["input"].get("best_effort") {
            assert_eq!(&gw["input"]["best_effort"], v, "{label} window.input.best_effort");
        }
        // Rules every fixture shares.
        let available = gw["available"].as_bool().unwrap();
        assert_eq!(got["looks"], if available { json!(["desktop", "window"]) } else { json!(["desktop"]) }, "{label}: window look only while available");
        assert!(!got["looks"].as_array().unwrap().contains(&json!("terminal")), "{label}: a gateway card has no terminal look");
        if gw["kind"] == "none" {
            assert!(!available && gw["input"]["supported"] == false, "{label}: no window means kind none, nothing to show or type into");
        }
        assert_eq!(gw["input"]["best_effort"], json!(gw["input"]["via"] == "apple_events"), "{label}: only Safari input is best effort");
    }

    // grok-bot: the desktop app lane (CDP), many agents.

    #[test]
    fn fixture_grok_bot_session_needs_approval() {
        let want = fx(fixtures::GROK_BOT, "session");
        assert_fixture(&fx_error(fx_card(&want, "CONNECTED"), "APPROVAL_REQUIRED", None), &want, true);
    }

    #[test]
    fn fixture_grok_bot_connect_not_connected() {
        let want = fx(fixtures::GROK_BOT, "connect_not_connected");
        assert_fixture(&fx_card(&want, "CONNECTED"), &want, true);
    }

    #[test]
    fn fixture_grok_bot_connect_pick_agent() {
        let want = fx(fixtures::GROK_BOT, "connect_pick_agent");
        let mut record = fx_card(&want, "CONNECTED");
        assert_eq!(record["connect"]["reason"], "pick_agent", "no agent picked on a many-agent vendor");
        // The connect `check` action lists the account's agents (`discover_agents`).
        let choices = vec![json!({ "externalAgentId": "grok-bot:Scout", "name": "Scout" }), json!({ "externalAgentId": "grok-bot:Nova", "name": "Nova" })];
        let block = pick_block(&record, choices);
        set_state(&mut record, "connect", block, Value::Null, Value::Null);
        assert_fixture(&record, &want, true);
    }

    #[test]
    fn fixture_grok_bot_connect_app_not_running() {
        let want = fx(fixtures::GROK_BOT, "connect_app_not_running");
        assert_fixture(&fx_error(fx_card(&want, "CONNECTED"), "VENDOR_UNAVAILABLE", None), &want, true);
    }

    #[test]
    fn fixture_grok_bot_connecting() {
        let want = fx(fixtures::GROK_BOT, "connecting");
        let mut record = fx_card(&want, "CONNECTED");
        // What `connect` sets while a sign-in runs.
        set_state(&mut record, "connecting", Value::Null, Value::Null, Value::Null);
        assert_fixture(&record, &want, true);
    }

    #[test]
    fn fixture_grok_bot_paused() {
        let want = fx(fixtures::GROK_BOT, "paused");
        assert_fixture(&fx_error(fx_card(&want, "CONNECTED"), "RATE_LIMITED", retry_ms(&want)), &want, true);
    }

    #[test]
    fn fixture_grok_bot_blocked_adapter_drift() {
        let want = fx(fixtures::GROK_BOT, "blocked_adapter_drift");
        assert_fixture(&fx_error(fx_card(&want, "CONNECTED"), "ADAPTER_DRIFT", None), &want, true);
    }

    #[test]
    fn fixture_grok_bot_idle_fighter_avatar() {
        let want = fx(fixtures::GROK_BOT, "idle_fighter_avatar");
        let registry = fixtures::registry();
        let mut record = fx_card(&want, "CONNECTED");
        apply_avatar(&mut record, registry.get("grok-bot"), "fighter").unwrap();
        assert_fixture(&record, &want, true);
    }

    // chatgpt-dots: the Safari lane (window capture, Apple Events input, best effort).

    #[test]
    fn fixture_chatgpt_dots_session_needs_approval() {
        let want = fx(fixtures::CHATGPT_DOTS, "session");
        assert_eq!(want["window"]["input"]["best_effort"], true, "the primary session states best_effort");
        assert_fixture(&fx_error(fx_card(&want, "CONNECTED"), "APPROVAL_REQUIRED", None), &want, true);
    }

    #[test]
    fn fixture_chatgpt_dots_connect_not_signed_in() {
        let want = fx(fixtures::CHATGPT_DOTS, "connect_not_signed_in");
        assert_fixture(&fx_card(&want, "AUTHENTICATING"), &want, true);
    }

    #[test]
    fn fixture_chatgpt_dots_connect_no_plan() {
        let want = fx(fixtures::CHATGPT_DOTS, "connect_no_plan");
        let mut record = fx_card(&want, "CONNECTED");
        // No AAI error or account state maps to no_plan yet (D6 has no row); this
        // checks the card shape the contract gives it: no window at all.
        let block = connect_block(&record, "no_plan", "dots is not on this ChatGPT plan yet.".into(), json!({ "kind": "none", "url": "https://openai.com/index/introducing-dots/" }));
        set_state(&mut record, "connect", block, Value::Null, Value::Null);
        assert_fixture(&record, &want, true);
    }

    #[test]
    fn fixture_chatgpt_dots_live_chrome_profile_lane() {
        let want = fx(fixtures::CHATGPT_DOTS, "live_chrome_profile_lane");
        let mut record = fx_card(&want, "CONNECTED");
        assert_eq!(record["gateway"]["lane"]["profile"], "chatgpt-dots", "the lane's own Chrome profile");
        // What `send` sets.
        set_state(&mut record, "live", Value::Null, Value::Null, Value::Null);
        assert_fixture(&record, &want, true);
    }

    #[test]
    fn fixture_chatgpt_dots_blocked_lane_blocked() {
        let want = fx(fixtures::CHATGPT_DOTS, "blocked_lane_blocked");
        // The account itself is BLOCKED (a check the person must finish).
        assert_fixture(&fx_card(&want, "BLOCKED"), &want, true);
    }

    #[test]
    fn fixture_chatgpt_dots_host_offline_cloud() {
        let want = fx(fixtures::CHATGPT_DOTS, "host_offline_cloud");
        assert_fixture(&fx_error(fx_card(&want, "CONNECTED"), "GATEWAY_OFFLINE", None), &want, true);
    }

    // claude-duet: the Chrome profile lane, one agent.

    #[test]
    fn fixture_claude_duet_session_needs_approval() {
        let want = fx(fixtures::CLAUDE_DUET, "session");
        assert_fixture(&fx_error(fx_card(&want, "CONNECTED"), "APPROVAL_REQUIRED", None), &want, true);
    }

    #[test]
    fn fixture_claude_duet_live() {
        let want = fx(fixtures::CLAUDE_DUET, "live");
        let mut record = fx_card(&want, "CONNECTED");
        set_state(&mut record, "live", Value::Null, Value::Null, Value::Null);
        assert_fixture(&record, &want, true);
    }

    #[test]
    fn fixture_claude_duet_blocked_lane_blocked() {
        let want = fx(fixtures::CLAUDE_DUET, "blocked_lane_blocked");
        assert_fixture(&fx_error(fx_card(&want, "CONNECTED"), "LANE_BLOCKED", None), &want, true);
    }

    /// The fixture links vendor_unavailable to the product page
    /// (claude.com/product/claude-duet), which no catalog field carries; the
    /// driver links the catalog's launch link (claude.ai/duet). Reported.
    #[test]
    fn fixture_claude_duet_blocked_vendor_unavailable() {
        let want = fx(fixtures::CLAUDE_DUET, "blocked_vendor_unavailable");
        let record = fx_error(fx_card(&want, "CONNECTED"), "VENDOR_UNAVAILABLE", None);
        assert_fixture(&record, &want, false);
        assert_eq!(record["block"]["action"]["url"], "https://claude.ai/duet");
    }

    #[test]
    fn fixture_claude_duet_connect_not_signed_in() {
        let want = fx(fixtures::CLAUDE_DUET, "connect_not_signed_in");
        assert_fixture(&fx_error(fx_card(&want, "CONNECTED"), "AUTH_REVOKED", None), &want, true);
    }

    #[test]
    fn fixture_claude_duet_blocked_refused() {
        let want = fx(fixtures::CLAUDE_DUET, "blocked_refused");
        assert_fixture(&fx_error(fx_card(&want, "CONNECTED"), "POLICY_DENIED", None), &want, true);
    }

    // meta-muse: not checked live; Chrome profile lane, one agent.

    #[test]
    fn fixture_meta_muse_session_needs_approval() {
        let want = fx(fixtures::META_MUSE, "session");
        assert_fixture(&fx_error(fx_card(&want, "CONNECTED"), "APPROVAL_REQUIRED", None), &want, true);
    }

    #[test]
    fn fixture_meta_muse_connect_no_plan() {
        let want = fx(fixtures::META_MUSE, "connect_no_plan");
        let mut record = fx_card(&want, "CONNECTED");
        let block = connect_block(&record, "no_plan", "Muse is not available for this account or region yet.".into(), json!({ "kind": "none", "url": "https://ai.meta.com/muse/" }));
        set_state(&mut record, "connect", block, Value::Null, Value::Null);
        assert_fixture(&record, &want, true);
    }

    #[test]
    fn fixture_meta_muse_connecting() {
        let want = fx(fixtures::META_MUSE, "connecting");
        let mut record = fx_card(&want, "CONNECTED");
        set_state(&mut record, "connecting", Value::Null, Value::Null, Value::Null);
        assert_fixture(&record, &want, true);
    }

    #[test]
    fn fixture_meta_muse_idle() {
        let want = fx(fixtures::META_MUSE, "idle");
        assert_fixture(&fx_card(&want, "CONNECTED"), &want, true);
    }

    #[test]
    fn fixture_meta_muse_paused() {
        let want = fx(fixtures::META_MUSE, "paused");
        assert_fixture(&fx_error(fx_card(&want, "CONNECTED"), "RATE_LIMITED", retry_ms(&want)), &want, true);
    }

    #[test]
    fn fixture_meta_muse_blocked_adapter_drift() {
        let want = fx(fixtures::META_MUSE, "blocked_adapter_drift");
        assert_fixture(&fx_error(fx_card(&want, "CONNECTED"), "ADAPTER_DRIFT", None), &want, true);
    }

    /// Every stateExamples key has its own test above (a new key fails here).
    #[test]
    fn fixture_every_state_example_has_a_test() {
        let covered: [(&str, &[&str]); 4] = [
            (fixtures::GROK_BOT, &["connect_not_connected", "connect_pick_agent", "connect_app_not_running", "connecting", "paused", "blocked_adapter_drift", "idle_fighter_avatar"]),
            (fixtures::CHATGPT_DOTS, &["connect_not_signed_in", "connect_no_plan", "live_chrome_profile_lane", "blocked_lane_blocked", "host_offline_cloud"]),
            (fixtures::CLAUDE_DUET, &["live", "blocked_lane_blocked", "blocked_vendor_unavailable", "connect_not_signed_in", "blocked_refused"]),
            (fixtures::META_MUSE, &["connect_no_plan", "connecting", "idle", "paused", "blocked_adapter_drift"]),
        ];
        for (text, keys) in covered {
            let f = fixtures::load(text);
            let mut have: Vec<&str> = f["stateExamples"].as_object().unwrap().keys().map(String::as_str).collect();
            let mut want: Vec<&str> = keys.to_vec();
            have.sort();
            want.sort();
            assert_eq!(have, want, "{}", f["session"]["runtimeId"]);
        }
    }

    // ─── Respond (D5) ───

    #[test]
    fn runtime_session_gateway_respond_options_map_to_decisions() {
        for (option, decision) in [("allow_once", Some("approve")), ("allow_always", Some("approve")), ("opt_2", Some("approve")), ("deny", Some("deny"))] {
            assert_eq!(decision_for(option), decision, "{option}");
        }
        for option in ["handoff", "opt_", "approve", "", "opt_a/b", "ALLOW_ONCE"] {
            assert_eq!(decision_for(option), None, "{option}");
        }
    }
}
