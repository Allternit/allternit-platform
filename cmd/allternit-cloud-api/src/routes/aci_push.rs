//! Agent-browser pushes: `POST /push/notify/:runtime_id`, the receiver for what allternit-api
//! forwards (`internal_routes.rs` `notify_push`) when a browser run needs the person.
//!
//! Three kinds, each a short title and body plus data the app opens the run with:
//!
//! * `aci_approval`: `{kind, run_id, computer_id, approval_id, approval_kind: "action"|"credential"|"batch",
//!   credential?: {name, domain}, count? (batch: how many calls), message}`. APNs category `ACI_APPROVAL` (APPROVE needs auth, DENY is destructive).
//! * `aci_human`: `{kind, run_id, computer_id, reason, secret, ask_id?, app_name?}`. Category `ACI_HUMAN` (CONTINUE, STOP).
//!   With `app_name` the title is "<App> needs you", else "<Bot> needs you". Both are left out of a secret ask.
//! * `aci_blocked`: `{kind, run_id, computer_id, domain, block_kind, rerun_targets}`. Category `ACI_BLOCKED` (OPEN).
//!
//! MCP Events (C6) adds three more through the same route and `build`:
//!
//! * `mcp_event`: `{kind, watch_id, connector, event, line, thread_id?, bot_id?}` (line clipped to 160). Category `MCP_EVENT` (OPEN).
//! * `mcp_event_approval`: `{kind, run_id, subscription_id, rule_id, connector, summary, thread_id?, bot_id?}`. Category `MCP_EVENT_APPROVAL`
//!   (APPROVE needs auth, DENY is destructive).
//! * `mcp_watch_attention`: `{kind, watch_id, reason: reauth|lapsed|budget, thread_id?, bot_id?}`. Category `MCP_WATCH` (OPEN).
//!
//! Control (step A3) adds one more:
//!
//! * `control_request`: `{kind, computer_id, handoff_id, requester_name, computer_name, reason, duration_secs}`, a
//!   person or agent asking to control a computer. Category `CONTROL_REQUEST` (ALLOW needs auth, DECLINE is
//!   destructive); iOS registers the category with its own Allow/Decline buttons and reads `computer_id` and
//!   `handoff_id` from `data`. FCM carries those seven keys as top-level strings. The runtime also sends
//!   `recipients` (the people who answer the ask: owner, org admins, place admins) and `org_id`; this route
//!   alerts the runtime's owner when listed, and anyone else only when Clerk confirms that they and the owner
//!   are both in `org_id` ([`control_recipients`]). Tap target `/computers/<computer_id>?control=<handoff_id>`.
//!
//! The tap target of all three is the watch's or approval's chat thread, `/?allternit_thread=<thread_id>&bot=<bot_id>`
//! (the same link as a thread push), or `/?allternit_open=inbox` when the runtime sent no thread.
//!
//! The data is rebuilt from an allowlist, so a credential value (`value`, `password`, a token, anything
//! unlisted) never reaches a device even when the runtime sends one. Web push and FCM carry the same
//! action ids in `data.actions`. Auth is the runtime relay signature (see `runtime_events`), and the
//! owner is the runtime's paired user.

use std::sync::Arc;

use axum::{
    body::Bytes,
    extract::{Path, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::post,
    Json, Router,
};
use chrono::Utc;
use serde_json::{json, Value};

use super::notifications::{self, Level};
use super::web_push::{self, PushMessage, Vapid};
use crate::ApiState;
use super::{apns, fcm};

pub const EVENT: &str = "aci.attention";
pub const MCP_EVENT: &str = "mcp.event";
/// `data.event` of a control ask (it is delivered at the `needs_you` level under [`EVENT`]'s preferences).
pub const CONTROL_EVENT: &str = "control.request";
pub const CONTROL_KIND: &str = "control_request";
/// The most people one control ask may alert.
pub const MAX_CONTROL_RECIPIENTS: usize = 20;
pub const MAX_BODY_BYTES: usize = 16 * 1024;

pub fn routes() -> Router<Arc<ApiState>> {
    Router::new().route("/push/notify/:runtime_id", post(notify_route))
}

fn clip(v: Option<&Value>, n: usize) -> String {
    v.and_then(Value::as_str).unwrap_or("").trim().chars().take(n).collect()
}

fn one_of(v: Option<&Value>, allowed: &[&str], default: &str) -> String {
    let s = v.and_then(Value::as_str).unwrap_or("");
    if allowed.contains(&s) { s.to_string() } else { default.to_string() }
}

/// Category id and action list for a kind. `auth` = the action needs device authentication,
/// `destructive` = it is shown as destructive and needs none.
pub fn category(kind: &str) -> Option<(&'static str, Value)> {
    match kind {
        "aci_approval" => Some(("ACI_APPROVAL", json!([
            { "id": "APPROVE", "auth": true, "destructive": false },
            { "id": "DENY", "auth": false, "destructive": true },
        ]))),
        "aci_human" => Some(("ACI_HUMAN", json!([
            { "id": "CONTINUE", "auth": false, "destructive": false },
            { "id": "STOP", "auth": false, "destructive": false },
        ]))),
        "aci_blocked" => Some(("ACI_BLOCKED", json!([{ "id": "OPEN", "auth": false, "destructive": false }]))),
        "mcp_event" => Some(("MCP_EVENT", json!([{ "id": "OPEN", "auth": false, "destructive": false }]))),
        "mcp_event_approval" => Some(("MCP_EVENT_APPROVAL", json!([
            { "id": "APPROVE", "auth": true, "destructive": false },
            { "id": "DENY", "auth": false, "destructive": true },
        ]))),
        "mcp_watch_attention" => Some(("MCP_WATCH", json!([{ "id": "OPEN", "auth": false, "destructive": false }]))),
        CONTROL_KIND => Some(("CONTROL_REQUEST", json!([
            { "id": "ALLOW", "auth": true, "destructive": false },
            { "id": "DECLINE", "auth": false, "destructive": true },
        ]))),
        _ => None,
    }
}

fn static_kind(kind: &str) -> Option<&'static str> {
    match kind {
        "aci_approval" => Some("aci_approval"),
        "aci_human" => Some("aci_human"),
        "aci_blocked" => Some("aci_blocked"),
        "mcp_event" => Some("mcp_event"),
        "mcp_event_approval" => Some("mcp_event_approval"),
        "mcp_watch_attention" => Some("mcp_watch_attention"),
        CONTROL_KIND => Some(CONTROL_KIND),
        _ => None,
    }
}

/// The MCP Events kinds (C6): same allowlist rule, no computer. `None` when the id the app opens is missing.
fn build_mcp(kind: &'static str, raw: &Value) -> Option<PushMessage> {
    let (cat, actions) = category(kind)?;
    let connector = clip(raw.get("connector"), 80);
    // The chat thread the push opens (`?allternit_thread=<t>&bot=<b>`), else the Needs-you inbox.
    let id_ok = |s: &str| !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | ':' | '.'));
    let (thread_id, bot_id) = (clip(raw.get("thread_id"), 128), clip(raw.get("bot_id"), 128));
    let threaded = id_ok(&thread_id) && id_ok(&bot_id);
    let target = if threaded { format!("/?allternit_thread={thread_id}&bot={bot_id}") } else { "/?allternit_open=inbox".to_string() };
    let (title, body, mut data, tag, url, level) = match kind {
        "mcp_event" => {
            let (watch_id, event) = (clip(raw.get("watch_id"), 128), clip(raw.get("event"), 120));
            if watch_id.is_empty() {
                return None;
            }
            let line = clip(raw.get("line"), 160);
            (
                if connector.is_empty() { "Watch update".to_string() } else { connector.clone() },
                line.clone(),
                json!({ "kind": kind, "watch_id": watch_id, "connector": connector, "event": event, "line": line }),
                format!("mcp-event-{watch_id}"),
                target.clone(),
                "normal",
            )
        }
        "mcp_event_approval" => {
            let (run_id, rule_id) = (clip(raw.get("run_id"), 128), clip(raw.get("rule_id"), 128));
            let subscription_id = clip(raw.get("subscription_id"), 128);
            if run_id.is_empty() || subscription_id.is_empty() {
                return None;
            }
            let summary = clip(raw.get("summary"), 300);
            (
                "A bot needs your OK".to_string(),
                summary.clone(),
                json!({ "kind": kind, "run_id": run_id, "subscription_id": subscription_id, "rule_id": rule_id, "connector": connector, "summary": summary }),
                format!("mcp-approval-{run_id}"),
                target.clone(),
                "needs_you",
            )
        }
        _ => {
            let watch_id = clip(raw.get("watch_id"), 128);
            if watch_id.is_empty() {
                return None;
            }
            let reason = one_of(raw.get("reason"), &["reauth", "lapsed", "budget"], "lapsed");
            let body = match reason.as_str() {
                "reauth" => "Sign in again to keep it watching.",
                "budget" => "It hit its daily limit and paused.",
                _ => "It stopped watching.",
            };
            (
                "A watch needs you".to_string(),
                body.to_string(),
                json!({ "kind": kind, "watch_id": watch_id, "reason": reason }),
                format!("mcp-watch-{watch_id}"),
                target.clone(),
                "needs_you",
            )
        }
    };
    if threaded {
        data["thread_id"] = json!(thread_id);
        data["bot_id"] = json!(bot_id);
    }
    data["type"] = json!(kind);
    data["category"] = json!(cat);
    data["actions"] = actions;
    data["event"] = json!(MCP_EVENT);
    data["level"] = json!(level);
    Some(PushMessage { kind, title, body, url, tag, data, ttl_secs: 3600, high_urgency: level == "needs_you" })
}

/// "For 30 minutes", "For 2 hours".
fn for_how_long(secs: i64) -> Option<String> {
    let minutes = secs / 60;
    match minutes {
        m if m <= 0 => None,
        m if m >= 60 && m % 60 == 0 => Some(match m / 60 {
            1 => "For 1 hour".to_string(),
            h => format!("For {h} hours"),
        }),
        m => Some(format!("For {m} minutes")),
    }
}

/// A control ask (Control step A3). `None` without a computer and hand-off id. Only the contract keys are
/// copied: `kind, computer_id, handoff_id, requester_name, computer_name, reason, duration_secs`.
fn build_control(raw: &Value) -> Option<PushMessage> {
    let (cat, actions) = category(CONTROL_KIND)?;
    let computer_id = clip(raw.get("computer_id"), 128);
    let handoff_id = clip(raw.get("handoff_id"), 128);
    if computer_id.is_empty() || handoff_id.is_empty() {
        return None;
    }
    let requester = clip(raw.get("requester_name"), 80);
    let computer_name = clip(raw.get("computer_name"), 80);
    let reason = clip(raw.get("reason"), 300);
    let duration = raw.get("duration_secs").and_then(Value::as_i64).filter(|d| (60..=86_400).contains(d));
    let who = if requester.is_empty() { "Someone" } else { requester.as_str() };
    let what = if computer_name.is_empty() { "your computer" } else { computer_name.as_str() };
    let body = [duration.and_then(for_how_long), Some(reason.clone()).filter(|r| !r.is_empty())]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" · ");
    let mut data = json!({
        "kind": CONTROL_KIND,
        "computer_id": computer_id,
        "handoff_id": handoff_id,
        "requester_name": requester,
        "computer_name": computer_name,
        "reason": reason,
        "duration_secs": duration,
    });
    data["type"] = json!(CONTROL_KIND);
    data["category"] = json!(cat);
    data["actions"] = actions;
    data["event"] = json!(CONTROL_EVENT);
    data["level"] = json!("needs_you");
    data["computerId"] = json!(computer_id);
    Some(PushMessage {
        kind: CONTROL_KIND,
        title: format!("{who} asks to control {what}"),
        body: if body.is_empty() { "Allow or decline.".to_string() } else { body },
        url: format!("/computers/{computer_id}?control={handoff_id}"),
        tag: format!("control-{handoff_id}"),
        data,
        // An ask stays open for 10 minutes on the runtime.
        ttl_secs: 600,
        high_urgency: true,
    })
}

/// Who a control ask may alert, from the runtime's `recipients` and `org_id`: whether the runtime's owner is
/// one of them, and the others (deduplicated, at most [`MAX_CONTROL_RECIPIENTS`]). The others are only
/// candidates: [`notify_route`] alerts each one only after Clerk confirms that they and the owner are both
/// members of `org_id`, so a runtime can never reach an account outside its owner's organization.
pub fn control_recipients(owner: &str, raw: &Value) -> (bool, Vec<String>, Option<String>) {
    let org = raw.get("org_id").and_then(Value::as_str).map(str::trim).filter(|o| !o.is_empty() && o.len() <= 128).map(str::to_string);
    let mut owner_listed = false;
    let mut others: Vec<String> = Vec::new();
    for id in raw.get("recipients").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).map(str::trim) {
        if id.is_empty() || id.len() > 128 {
            continue;
        }
        if id == owner {
            owner_listed = true;
        } else if !others.iter().any(|o| o == id) && others.len() < MAX_CONTROL_RECIPIENTS {
            others.push(id.to_string());
        }
    }
    if org.is_none() {
        others.clear();
    }
    (owner_listed, others, org)
}

/// Whether Clerk says `user` is a member of `org` (fails closed when Clerk can't answer).
async fn in_org(user: &str, org: &str) -> bool {
    crate::services::user_trust::clerk_org_memberships_for(user, org)
        .await
        .is_some_and(|list| list.iter().any(|m| m.id == org))
}

/// Build the push for `raw` (the request's `data`; `bot` names the bot). `None` for an unknown kind or a
/// payload without a run and computer. Only allowlisted fields are copied.
pub fn build(raw: &Value, bot: &str) -> Option<PushMessage> {
    let kind_str = raw.get("kind").and_then(Value::as_str)?;
    let kind = static_kind(kind_str)?;
    if kind.starts_with("mcp_") {
        return build_mcp(kind, raw);
    }
    if kind == CONTROL_KIND {
        return build_control(raw);
    }
    let (cat, actions) = category(kind)?;
    let run_id = clip(raw.get("run_id"), 128);
    let computer_id = clip(raw.get("computer_id"), 128);
    if run_id.is_empty() || computer_id.is_empty() {
        return None;
    }
    let bot = { let b = bot.trim(); if b.is_empty() { "Your bot".to_string() } else { b.chars().take(60).collect() } };
    let (title, body, mut data, tag) = match kind {
        "aci_approval" => {
            let approval_id = clip(raw.get("approval_id"), 128);
            if approval_id.is_empty() {
                return None;
            }
            let approval_kind = one_of(raw.get("approval_kind"), &["action", "credential", "batch"], "action");
            let message = clip(raw.get("message"), 300);
            let mut data = json!({ "kind": kind, "run_id": run_id, "computer_id": computer_id, "approval_id": approval_id, "approval_kind": approval_kind, "message": message });
            // A grouped approval (Agents wall B3): how many calls it covers. The body is
            // its server-written title, e.g. "Ada wants to delete 10 items in Reminders".
            if approval_kind == "batch" {
                if let Some(n) = raw.get("count").and_then(Value::as_u64).filter(|n| (1..=10_000).contains(n)) {
                    data["count"] = json!(n);
                }
            }
            let mut body = message;
            if approval_kind == "credential" {
                let (name, domain) = (clip(raw.pointer("/credential/name"), 80), clip(raw.pointer("/credential/domain"), 120));
                if !name.is_empty() || !domain.is_empty() {
                    body = format!("Fill your {name} login on {domain}?");
                    data["credential"] = json!({ "name": name, "domain": domain });
                }
            }
            (format!("{bot} needs your OK"), body, data, format!("aci-approval-{approval_id}"))
        }
        "aci_human" => {
            let reason = clip(raw.get("reason"), 300);
            let secret = raw.get("secret").and_then(Value::as_bool).unwrap_or(false);
            let mut data = json!({ "kind": kind, "run_id": run_id, "computer_id": computer_id, "reason": reason, "secret": secret });
            let mut who = bot;
            if !secret {
                let (ask_id, app_name) = (clip(raw.get("ask_id"), 128), clip(raw.get("app_name"), 60));
                if !ask_id.is_empty() {
                    data["ask_id"] = json!(ask_id);
                }
                if !app_name.is_empty() {
                    data["app_name"] = json!(app_name);
                    who = app_name;
                }
            }
            (format!("{who} needs you"), reason, data, format!("aci-human-{run_id}"))
        }
        _ => {
            let domain = clip(raw.get("domain"), 120);
            let block_kind = one_of(raw.get("block_kind"), &["login", "two_factor", "captcha", "block_page", "rate_limited"], "block_page");
            let targets: Vec<Value> = raw.get("rerun_targets").and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_str).filter(|s| !s.is_empty()).take(10).map(|s| json!(s.chars().take(128).collect::<String>())).collect()).unwrap_or_default();
            (
                format!("{domain} blocked {bot}"),
                "Open to continue, stop or run it on your Mac".to_string(),
                json!({ "kind": kind, "run_id": run_id, "computer_id": computer_id, "domain": domain, "block_kind": block_kind, "rerun_targets": targets }),
                format!("aci-blocked-{run_id}"),
            )
        }
    };
    data["type"] = json!(kind);
    data["category"] = json!(cat);
    data["actions"] = actions;
    data["event"] = json!(EVENT);
    data["level"] = json!("needs_you");
    data["computerId"] = json!(computer_id);
    Some(PushMessage { kind, title, body, url: format!("/computers/{computer_id}?run={run_id}"), tag, data, ttl_secs: 3600, high_urgency: true })
}

/// Send `msg` to `user` through web push, APNs and FCM (the same fan-out as computer alerts). Quiet hours hold it
/// unless it is urgent; these always need the person, so they follow the `needs_you` level.
pub async fn deliver(db: &sqlx::PgPool, user: &str, msg: &PushMessage) {
    let (event, level) = match msg.data.get("event").and_then(Value::as_str) {
        Some(MCP_EVENT) if msg.data.get("level").and_then(Value::as_str) == Some("normal") => (MCP_EVENT, Level::Normal),
        Some(MCP_EVENT) => (MCP_EVENT, Level::NeedsYou),
        _ => (EVENT, Level::NeedsYou),
    };
    if notifications::hold_if_quiet(db, user, event, msg, level, None, None).await {
        return;
    }
    match Vapid::from_env() {
        Some(v) => {
            web_push::send_to_user(db, web_push::default_transport().as_ref(), &v, user, msg).await;
        }
        None => {
            apns::send_to_user(db, user, msg).await;
            fcm::send_to_user(db, user, msg).await;
        }
    }
}

fn err(status: StatusCode, e: &str) -> Response {
    (status, Json(json!({ "error": e }))).into_response()
}

async fn notify_route(State(state): State<Arc<ApiState>>, Path(runtime_id): Path<String>, headers: HeaderMap, body: Bytes) -> Response {
    if body.len() > MAX_BODY_BYTES {
        return err(StatusCode::PAYLOAD_TOO_LARGE, "body_too_large");
    }
    let path = format!("/push/notify/{runtime_id}");
    let (user, signed) = match super::runtime_events::authenticate_runtime(&state.db, &headers, "POST", &path, &body, Utc::now().timestamp()).await {
        Ok(v) => v,
        Err(resp) => return resp,
    };
    if signed != runtime_id {
        return err(StatusCode::UNAUTHORIZED, "invalid_runtime");
    }
    let Ok(req) = serde_json::from_slice::<Value>(&body) else { return err(StatusCode::BAD_REQUEST, "invalid_body") };
    let data = req.get("data").unwrap_or(&Value::Null);
    let bot = req.pointer("/data/bot_name").or_else(|| req.get("bot_name")).and_then(Value::as_str).unwrap_or("");
    let Some(msg) = build(data, bot) else { return err(StatusCode::UNPROCESSABLE_ENTITY, "unknown_kind") };
    if msg.kind == CONTROL_KIND {
        // Control asks go to the people who answer them, not only to the runtime's owner.
        let (owner_listed, others, org) = control_recipients(&user, data);
        let mut delivered = 0;
        if owner_listed {
            deliver(&state.db, &user, &msg).await;
            delivered += 1;
        }
        if let Some(org) = org.as_deref().filter(|_| !others.is_empty()) {
            if in_org(&user, org).await {
                for other in &others {
                    if in_org(other, org).await {
                        deliver(&state.db, other, &msg).await;
                        delivered += 1;
                    }
                }
            }
        }
        return Json(json!({ "ok": true, "kind": msg.kind, "recipients": delivered })).into_response();
    }
    deliver(&state.db, &user, &msg).await;
    Json(json!({ "ok": true, "kind": msg.kind })).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_kind_maps_to_its_category_and_actions() {
        let a = build(&json!({ "kind": "aci_approval", "run_id": "r", "computer_id": "c", "approval_id": "a1", "approval_kind": "action", "message": "Send the form?" }), "Scout").unwrap();
        assert_eq!((a.kind, a.data["category"].as_str(), a.title.as_str(), a.body.as_str()), ("aci_approval", Some("ACI_APPROVAL"), "Scout needs your OK", "Send the form?"));
        assert_eq!(a.data["actions"], json!([{ "id": "APPROVE", "auth": true, "destructive": false }, { "id": "DENY", "auth": false, "destructive": true }]));
        let h = build(&json!({ "kind": "aci_human", "run_id": "r", "computer_id": "c", "reason": "Enter the code", "secret": true }), "Scout").unwrap();
        assert_eq!((h.data["category"].as_str(), h.title.as_str(), h.body.as_str(), h.data["secret"].as_bool()), (Some("ACI_HUMAN"), "Scout needs you", "Enter the code", Some(true)));
        let ids: Vec<&str> = h.data["actions"].as_array().unwrap().iter().filter_map(|x| x["id"].as_str()).collect();
        assert_eq!(ids, ["CONTINUE", "STOP"]);
        let b = build(&json!({ "kind": "aci_blocked", "run_id": "r", "computer_id": "c", "domain": "bank.example", "block_kind": "captcha", "rerun_targets": ["mac-1"] }), "Scout").unwrap();
        assert_eq!((b.data["category"].as_str(), b.title.as_str(), b.data["block_kind"].as_str()), (Some("ACI_BLOCKED"), "bank.example blocked Scout", Some("captcha")));
        assert_eq!(b.data["actions"], json!([{ "id": "OPEN", "auth": false, "destructive": false }]));
        assert!(build(&json!({ "kind": "message", "run_id": "r", "computer_id": "c" }), "Scout").is_none());
    }

    fn mcp_all(raw: &Value) -> PushMessage {
        build(raw, "Scout").unwrap()
    }

    #[test]
    fn mcp_kinds_drop_fields_not_on_the_allowlist() {
        let secret = "tok-secret-123";
        for raw in [
            json!({ "kind": "mcp_event", "watch_id": "w1", "connector": "github", "event": "pr.opened", "line": "x", "token": secret, "payload": { "t": secret } }),
            json!({ "kind": "mcp_event_approval", "run_id": "r1", "subscription_id": "s1", "rule_id": "u1", "connector": "gmail", "summary": "Send reply?", "access_token": secret, "body": secret }),
            json!({ "kind": "mcp_watch_attention", "watch_id": "w1", "reason": "reauth", "password": secret, "connector": "x" }),
        ] {
            let m = mcp_all(&raw);
            let all = serde_json::to_string(&m.data).unwrap() + &m.title + &m.body;
            assert!(!all.contains(secret), "{all}");
            assert!(!fcm::message(&m, "tok").to_string().contains(secret));
        }
        // subscription_id passes through; an unknown field is dropped.
        let ap = mcp_all(&json!({ "kind": "mcp_event_approval", "run_id": "r1", "subscription_id": "s1", "summary": "x", "extra": "y" }));
        assert_eq!(ap.data["subscription_id"], "s1");
        assert!(ap.data.get("extra").is_none());
        // subscription_id is required alongside run_id.
        assert!(build(&json!({ "kind": "mcp_event_approval", "run_id": "r1", "summary": "x" }), "").is_none());
        // An unknown reason falls back; a missing id is refused.
        assert_eq!(mcp_all(&json!({ "kind": "mcp_watch_attention", "watch_id": "w", "reason": "<script>" })).data["reason"], "lapsed");
        assert!(build(&json!({ "kind": "mcp_event", "connector": "github" }), "").is_none());
        assert!(build(&json!({ "kind": "mcp_event_approval", "summary": "x" }), "").is_none());
    }

    #[test]
    fn mcp_category_ids_and_actions_match_across_apns_fcm_and_web_push() {
        let cases = [
            (json!({ "kind": "mcp_event", "watch_id": "w", "connector": "c", "event": "e", "line": "l" }), "MCP_EVENT", vec!["OPEN"]),
            (json!({ "kind": "mcp_event_approval", "run_id": "r", "subscription_id": "s", "rule_id": "u", "connector": "c", "summary": "s" }), "MCP_EVENT_APPROVAL", vec!["APPROVE", "DENY"]),
            (json!({ "kind": "mcp_watch_attention", "watch_id": "w", "reason": "budget" }), "MCP_WATCH", vec!["OPEN"]),
        ];
        for (raw, cat, ids) in cases {
            let m = mcp_all(&raw);
            assert_eq!(m.data["category"], cat);
            let got: Vec<&str> = m.data["actions"].as_array().unwrap().iter().filter_map(|x| x["id"].as_str()).collect();
            assert_eq!(got, ids);
            // FCM carries `category` as a data key and the full data (with actions) as JSON; web push sends msg.data as is.
            let f = fcm::message(&m, "tok");
            assert_eq!(f["message"]["data"]["category"], cat);
            let full: Value = serde_json::from_str(f["message"]["data"]["data"].as_str().unwrap()).unwrap();
            assert_eq!(full["actions"], m.data["actions"]);
            assert_eq!(category(m.kind).unwrap().0, cat);
        }
        let a = category("mcp_event_approval").unwrap().1;
        assert_eq!(a, json!([{ "id": "APPROVE", "auth": true, "destructive": false }, { "id": "DENY", "auth": false, "destructive": true }]));
    }

    #[test]
    fn mcp_event_line_is_clipped_to_160() {
        let long = "é".repeat(400);
        let m = mcp_all(&json!({ "kind": "mcp_event", "watch_id": "w", "connector": "c", "event": "e", "line": long }));
        assert_eq!(m.data["line"].as_str().unwrap().chars().count(), 160);
        assert_eq!(m.body.chars().count(), 160);
    }

    #[test]
    fn a_credential_approval_names_the_login_and_never_carries_a_value() {
        let raw = json!({
            "kind": "aci_approval", "run_id": "r", "computer_id": "c", "approval_id": "a1", "approval_kind": "credential",
            "credential": { "name": "Acme", "domain": "acme.test", "value": "hunter2-secret", "password": "hunter2-secret" },
            "value": "hunter2-secret", "password": "hunter2-secret", "message": "Fill it?"
        });
        let m = build(&raw, "Scout").unwrap();
        assert_eq!(m.body, "Fill your Acme login on acme.test?");
        assert_eq!(m.data["credential"], json!({ "name": "Acme", "domain": "acme.test" }));
        let all = serde_json::to_string(&m.data).unwrap() + &m.title + &m.body;
        assert!(!all.contains("hunter2-secret") && m.data.get("value").is_none() && m.data.get("password").is_none());
        // The FCM and APNs bodies are built from this same data.
        assert!(!fcm::message(&m, "tok").to_string().contains("hunter2-secret"));
    }

    /// Needs you, one app: the app names the push; a push from an older runtime, or for a masked box, is unchanged.
    #[test]
    fn a_human_ask_names_its_app_and_an_older_one_builds_as_before() {
        let old = json!({ "kind": "aci_human", "run_id": "r", "computer_id": "c", "reason": "Enter the code", "secret": false });
        let m = build(&old, "Scout").unwrap();
        assert_eq!((m.title.as_str(), m.body.as_str(), m.tag.as_str()), ("Scout needs you", "Enter the code", "aci-human-r"));
        assert!(m.data.get("ask_id").is_none() && m.data.get("app_name").is_none());

        let mut new = old.clone();
        new["ask_id"] = json!("ask_1");
        new["app_name"] = json!("Safari");
        new["text"] = json!("hunter2");
        let m = build(&new, "Scout").unwrap();
        assert_eq!((m.title.as_str(), &m.data["ask_id"], &m.data["app_name"]), ("Safari needs you", &json!("ask_1"), &json!("Safari")));
        assert!(m.data.get("text").is_none(), "only allowlisted fields reach a phone");

        new["secret"] = json!(true);
        let m = build(&new, "Scout").unwrap();
        assert_eq!(m.title, "Scout needs you");
        assert!(m.data.get("ask_id").is_none() && m.data.get("app_name").is_none());
    }

    /// A grouped approval (B3 sends `approval_kind: "batch"` + `count`, the title in
    /// `message`) keeps both, so the phone says what the batch does.
    #[test]
    fn routes_computer_agents_push_allowlist_keeps_batch_and_count() {
        let raw = json!({
            "kind": "aci_approval", "run_id": "r", "computer_id": "c", "approval_id": "a1",
            "approval_kind": "batch", "count": 10, "message": "Ada wants to delete 10 items in Reminders", "items": ["secret label"]
        });
        let m = build(&raw, "Ada").unwrap();
        assert_eq!((m.data["approval_kind"].as_str(), m.data["count"].as_u64()), (Some("batch"), Some(10)));
        assert_eq!((m.title.as_str(), m.body.as_str()), ("Ada needs your OK", "Ada wants to delete 10 items in Reminders"));
        assert!(m.data.get("items").is_none(), "only allowlisted fields reach a phone");
        // A count on a single action is dropped; an unknown kind still reads as action.
        let one = build(&json!({ "kind": "aci_approval", "run_id": "r", "computer_id": "c", "approval_id": "a2", "approval_kind": "action", "count": 3 }), "Ada").unwrap();
        assert!(one.data.get("count").is_none());
        let odd = build(&json!({ "kind": "aci_approval", "run_id": "r", "computer_id": "c", "approval_id": "a3", "approval_kind": "everything" }), "Ada").unwrap();
        assert_eq!(odd.data["approval_kind"], "action");
    }

    /// The control ask's keys are read by Android (#3916) and iOS (#3919) as they are named here; a rename
    /// silently drops the Allow/Decline buttons on a phone.
    #[test]
    fn control_request_carries_the_contract_keys_on_every_channel() {
        let raw = json!({
            "kind": "control_request", "computer_id": "c1", "handoff_id": "handoff_1", "requester_name": "Sam",
            "computer_name": "Studio Mac", "reason": "Fix the printer", "duration_secs": 1800,
            "recipients": ["u1"], "org_id": "org_1", "token": "never-sent",
        });
        let m = build(&raw, "").unwrap();
        assert_eq!((m.kind, m.title.as_str(), m.body.as_str()), ("control_request", "Sam asks to control Studio Mac", "For 30 minutes · Fix the printer"));
        assert_eq!((m.url.as_str(), m.tag.as_str()), ("/computers/c1?control=handoff_1", "control-handoff_1"));
        for (key, want) in [("kind", json!("control_request")), ("computer_id", json!("c1")), ("handoff_id", json!("handoff_1")), ("requester_name", json!("Sam")), ("computer_name", json!("Studio Mac")), ("reason", json!("Fix the printer")), ("duration_secs", json!(1800))] {
            assert_eq!(m.data[key], want, "data.{key}");
        }
        assert_eq!(m.data["category"], "CONTROL_REQUEST");
        let ids: Vec<&str> = m.data["actions"].as_array().unwrap().iter().filter_map(|a| a["id"].as_str()).collect();
        assert_eq!(ids, ["ALLOW", "DECLINE"]);
        assert!(m.data.get("token").is_none() && m.data.get("recipients").is_none(), "only allowlisted keys reach a device");

        // FCM: data-only, top-level strings.
        let fcm = crate::routes::fcm::message(&m, "tok");
        let d = &fcm["message"]["data"];
        for (key, want) in [("kind", "control_request"), ("type", "control_request"), ("category", "CONTROL_REQUEST"), ("computer_id", "c1"), ("handoff_id", "handoff_1"), ("requester_name", "Sam"), ("computer_name", "Studio Mac"), ("reason", "Fix the printer"), ("duration_secs", "1800")] {
            assert_eq!(d[key], want, "fcm data.{key}");
        }

        // APNs: the category even without the `actions` capability, and the ids in `data` and at the top.
        let target = crate::routes::apns::PushTarget {
            table: crate::routes::apns::TokenTable::Device,
            id: "d1".into(),
            user_id: "u1".into(),
            device_id: "phone".into(),
            token: "t".into(),
            environment: "sandbox".into(),
            capabilities: vec![],
            kind: None,
            attributes_type: None,
            activity_key: None,
            focus: None,
        };
        let p = crate::routes::apns::payload(&m, &target);
        assert_eq!(p["aps"]["category"], "CONTROL_REQUEST");
        assert_eq!((p["data"]["computer_id"].as_str(), p["data"]["handoff_id"].as_str()), (Some("c1"), Some("handoff_1")));
        assert_eq!((p["computer_id"].as_str(), p["handoff_id"].as_str()), (Some("c1"), Some("handoff_1")));

        assert!(build(&json!({ "kind": "control_request", "computer_id": "c1" }), "").is_none(), "no hand-off id, no push");
    }

    #[test]
    fn control_recipients_need_an_org_for_anyone_but_the_owner() {
        let raw = json!({ "recipients": ["owner", "a", "a", "", "b"], "org_id": "org_1" });
        assert_eq!(control_recipients("owner", &raw), (true, vec!["a".to_string(), "b".to_string()], Some("org_1".to_string())));
        // No org: only the runtime's own owner can be alerted.
        assert_eq!(control_recipients("owner", &json!({ "recipients": ["a", "owner"] })), (true, vec![], None));
        assert_eq!(control_recipients("owner", &json!({ "recipients": ["a"], "org_id": "o" })).0, false);
    }

}
