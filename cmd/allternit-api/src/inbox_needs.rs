//! The owner-level "Needs you" inbox: one list of everything across all of the
//! caller's bots, channels and vendor bots that is waiting on a person.
//!
//! Nothing is copied into an inbox table. Each source already holds its own
//! state, so the list is derived live and cannot drift from it:
//!
//! | kind          | source                                                    | inline action          |
//! |---------------|-----------------------------------------------------------|------------------------|
//! | `email_draft` | `agent_email_outbound` pending approval                   | review, then approve / deny |
//! | `approval`    | `gateway_approvals` pending (tools, vendor gates)         | approve / deny         |
//! | `held_send`   | the same, when the approval holds a channel post (the     | approve = send         |
//! |               | text is sent as soon as it is approved)                   |                        |
//! | `thread`      | `bot_threads` in `needs_you` / `review` with no approval  | open                   |
//! | `suggestion`  | `bot_threads` in `proposed` (a bot's suggested task)      | approve = go ahead / deny = not now |
//! | `missed_call` | `call.ended` events that were missed                      | call back (client)     |
//! | `unanswered`  | latest inbound channel message nobody answered in N min   | reply (client)         |
//! | `failed_send` | `channel_message_log` outbound `failed` / `unconfirmed`   | open                   |
//! | `vendor_result` | `vendor_tickets` finished / failed / expired            | review (open)          |
//! | `draft`       | `inbox_items` `autonomy.draft` cards (autonomy level kept a draft) | review (open) |
//! | `factory_approval` | `factory_approvals` pending (a Factory node waiting on you) | approve / reject |
//! | `gizzi_permission` | `cowork_approvals` from a coding session's permission ask (`source = gizzi-permission`) | approve / deny |
//! | `approval` (`subkind = mail_send`, id `mail:`) | `cowork_approvals` from an agent's held mail (`source = mail-send`) | review (open) / deny; approve answers 409 |
//! | `attention`   | `attention_items` unresolved (failed or missed routine, no bot, lost run record …) | retry / dismiss |
//! | `kernel_approval` | `approval_requests` open + unexpired, assigned to the caller (AllternitOS kernel) | snooze only; decide via `POST /kernel/approvals/resolve` |
//! | `memory_import` | active `memory_facts` not yet in the Memory Drive (no import yet) | open Settings → Memory |
//! | `ready_action` | `inbox_items` `ready_action` rows a ready scan drafted (Ready for you) | approve / deny (contentHash) |
//! | `messages_access` | `phone_message_activity` `access.requested`, open 30 min (an outside MCP app asks for Messages) | open on the iPhone / dismiss |
//!
//! `inbox_state` (V232) only remembers dismissals and snoozes. Routes live in
//! `inbox_routes::inbox_router` (`GET /inbox` carries `needsYou`).
//! Every action emits `inbox.changed` on the item's bot so other devices refresh.
//!
//! Approvable kinds ([`APPROVAL_KINDS`]) also carry `contentHash` (a stable hash
//! over what the owner approves: recipient, full text, attachment ids, or the
//! tool call), `full {to, toName, text}`, `approveInline`, `senderKind` and,
//! when known, `trust`. Items on a bot thread carry `sessionId`. An approve
//! that sends a `contentHash` that no longer matches answers 409
//! `{"error":"changed"}` and approves nothing.
//!
//! A `kernel_approval` row (id `kernel:<request_id>`) carries `kernel {requestId, runId, assignee,
//! actionClass, actionSummary, actionHash, deadline, humanOnly}` (CONTRACT 6.4). Approve and
//! dismiss on it answer 409 `USE_KERNEL_ROUTE`: only `/api/v1/kernel/approvals/resolve`
//! decides it (human session + presence). Snooze hides it; its deadline still applies.
//!
//! Ready for you (CONTRACT §7): a `ready_action` row (id `ready:<inbox_items.id>`) carries
//! `ready: true`, `readySeq` (monotonic per owner, never reused below the seen marker) and,
//! when the scan drew one, `card` (answer envelope v1, checked by `answer_contract::validate`
//! on write). [`insert_ready_action`] is the only writer. `GET /inbox?scope=ready` answers
//! [`ready_response`]; `POST /inbox/ready/seen {seq}` moves `inbox_ready_seen` (V314) forward
//! only. Approve runs through the same handler and `contentHash` check as every other kind;
//! a draft whose write is staged as a gateway approval (`approvalId`) decides that approval.
//! An outside client's `runtime_start` request (`mcp_runtimes`) starts its runtime session
//! on approve ([`crate::mcp_runtimes::start_approved`]); the answer carries `runtimeStart`.
//!
//! A held text from the phone (`gateway_approvals.action` = `phone_messages::ACTION`) is an
//! `approval` with `subkind: "text_send"`, `payloadHash`, `expiresAt`, `approveFrom` and
//! `detail.textSend` (exact recipient, group label, text). Its summary carries no text or
//! name, and it is never approved inline. Approve runs `phone_messages::text_approval_gate`
//! with the request's `surface` and `payloadHash` first: any surface outside the full review
//! list answers 409 `review_required`, a hold past `expires_at` answers 409 `expired`, an
//! edited text 409 `changed`. The decision itself goes through `respond_reviewed_text` (kernel
//! receipt and token), then `phone_messages::finish_approved` queues the job and
//! `phone_messages::after_approved` sends it (or nudges, content-free, to open the app). Deny works from
//! any surface (`finish_denied`). A row in state `expired`, or still `pending` past its
//! `expires_at`, is not listed; approving or denying it answers 409 `expired`.
//!
//! A held Mac device write (`device_mac_holds::ACTION`) is an `approval` with `subkind:
//! "device_write"`, `payloadHash`, `expiresAt`, `approveFrom` and `detail.deviceWrite` (method and
//! full params). Never inline; approve runs `device_mac_holds::approve_gate` (409 `expired`,
//! `review_required` off a full review surface, `changed` for another `payloadHash`), then
//! `respond_reviewed_text`. Deny works from any surface. Desktop then claims it once
//! (`POST /device-mac/holds/:id/claim`).
//!
//! Every held email, text and call (`docs/contracts/CONTRACT-need-you.md`) carries `review`:
//! all recipients, the full text, the attachment names (`send_review`). It is never approved
//! inline: approve needs a full review surface and the `contentHash` it showed, else 409
//! `review_required` or `changed`; an email held before the whole message was kept answers 409
//! `full_text_missing` and can only be denied. Every other approve path for a text or call
//! (`gateway_runner::respond_approval`, the kernel resolve route) answers 409
//! `review_required`; `POST /factory/mail/decide` follows the same rule for an email.
//! Approving any held send, a Slack or Discord post included, needs the person's own proof in
//! every kernel mode (403 `person_required`); deny never does. Approve answers 200 only when it
//! went out, else 502 `send_failed` (`waiting: true` when nothing was decided) or
//! `send_unconfirmed`. A late answer to an email is 409 `already_decided`.
//!
//! "Grant messages access" (`messages_access`, id `messages_access:<activity id>`, Native Bridge B3):
//! an outside app on `mcp.allternit.com/mcp/phone` with no grant yet. It carries `expiresAt`,
//! `approveInline: false`, `approveFrom: ["ios_sheet"]` and `detail.messagesAccess {principal, client,
//! phoneId, scopes, expiresAt}`. Access is widened only on the iPhone (D4): approve here answers 409
//! `widen_on_phone`; deny and dismiss close the item. It drops out after 30 minutes or once the phone
//! answered (a grant row for that app).
//!
//! Ready v2 (`GET /inbox?scope=ready&v=2`, [`ready_response_v2`]) carries every open item of
//! [`READY_V2_KINDS`], each with `ready: true`, `readySeq` and `readyAnswer`
//! ([`ready_answer`]), plus `kinds`. Items other than `ready_action` take their seq from the
//! `inbox_ready_seq` ledger (V317): the owner's next seq the first time a v2 read sees them
//! open, pruned once closed, so an item that opens again gets a higher seq. Both counters
//! share one next-seq rule, and the seen marker clamps to the highest seq of either.

use axum::extract::{Extension, Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use chrono::{DateTime, Duration, NaiveDateTime, Utc};
use rusqlite::{params, Connection, OptionalExtension};
use serde::Deserialize;
use serde_json::{json, Value};
use std::sync::Arc;

use crate::answer_contract::{ReadyCounts, ReadySeenRequest};
use crate::auth::AuthUser;
use crate::AppState;

pub const DEFAULT_UNANSWERED_MINUTES: i64 = 30;
const WINDOW_DAYS: i64 = 7;
const TICKET_WINDOW_DAYS: i64 = 3;
const PER_SOURCE: i64 = 50;
/// Longest text a notification may approve inline (the owner must see all of it).
pub const INLINE_MAX: usize = 300;
/// Kinds the owner approves from a notification; each carries `contentHash`.
pub const APPROVAL_KINDS: &[&str] = &["approval", "held_send", "email_draft", "factory_approval", "gizzi_permission"];
/// Ready for you drafts: the inbox kind and the `inbox_items.type` they are stored under.
pub const READY_KIND: &str = "ready_action";
const READY_ID_PREFIX: &str = "ready:";
const MAIL_ID_PREFIX: &str = "mail:";

/// Stable hash over exactly what the owner approves. `parts` are joined with
/// NUL, so ("ab","c") and ("a","bc") differ. 32 hex characters.
pub fn content_hash(kind: &str, parts: &[&str]) -> String {
    use sha2::{Digest, Sha256};
    let mut h = Sha256::new();
    h.update(b"inbox-content-v1\0");
    h.update(kind.as_bytes());
    for p in parts {
        h.update([0u8]);
        h.update(p.as_bytes());
    }
    hex::encode(h.finalize())[..32].to_string()
}

/// The fields a notification needs to approve an item. `fits` is false when
/// the owner can't see everything from the notification (attachments, a cut
/// text, high risk); text longer than [`INLINE_MAX`] never fits.
fn approvable(it: &mut Value, hash: String, to: Option<&str>, to_name: Option<&str>, text: &str, fits: bool) {
    let trust = it["provenance"]["trust"].as_str().map(str::to_string);
    let stranger = trust.as_deref() == Some("stranger");
    it["contentHash"] = json!(hash);
    it["full"] = json!({ "to": to, "toName": to_name, "text": text });
    it["approveInline"] = json!(fits && !stranger && text.chars().count() <= INLINE_MAX);
    it["senderKind"] = json!("bot");
    if let Some(t) = trust {
        it["trust"] = json!(t);
    }
}

/// The keys an approval event and the status snapshot copy from an inbox item.
pub fn notify_keys(it: &Value) -> serde_json::Map<String, Value> {
    let mut m = serde_json::Map::new();
    m.insert("inboxId".into(), it["id"].clone());
    m.insert("inboxKind".into(), it["kind"].clone());
    for k in ["sessionId", "contentHash", "approveInline", "senderKind", "trust"] {
        if let Some(v) = it.get(k).filter(|v| !v.is_null()) {
            m.insert(k.into(), v.clone());
        }
    }
    if let Some(v) = it["full"]["to"].as_str() {
        m.insert("to".into(), json!(v));
    }
    if let Some(v) = it["full"]["toName"].as_str() {
        m.insert("toName".into(), json!(v));
    }
    m.insert("private".into(), json!(is_private(it)));
    m
}

/// Text addressed to another person must not travel in plain pushes.
pub fn is_private(it: &Value) -> bool {
    it["private"].as_bool() == Some(true) || it["full"]["to"].as_str().is_some_and(|t| !t.is_empty())
}

/// The inbox item an `approval.requested` ledger payload is about, if it is still open.
pub fn item_for_approval<'a>(items: &'a [Value], payload: &Value) -> Option<&'a Value> {
    let mut ids = vec![];
    if let Some(a) = payload["approvalId"].as_str().filter(|a| !a.is_empty()) {
        ids.extend([format!("approval:{a}"), format!("permission:{a}"), format!("email:{a}"), format!("factory:{a}")]);
    }
    if let (Some(a), true) = (payload["id"].as_str(), payload.get("dagId").is_some()) {
        ids.push(format!("factory:{a}"));
    }
    items.iter().find(|i| i["id"].as_str().is_some_and(|id| ids.iter().any(|c| c == id)))
}

/// Ledger an email held for the owner's OK (`approval.requested` on the bot's
/// ledger), so the cloud gets one event for it like every other approval.
pub fn record_email_draft(db: &crate::db::DbHandle, bot_id: &str, outbound_id: &str) -> bool {
    crate::gateway_runner::led(db, bot_id, "", None, "approval.requested", ("system", "email"), json!({ "approvalId": outbound_id, "source": "email" }), Some(format!("email:approval.requested:{outbound_id}")))
}

pub fn needs_router() -> Router<Arc<AppState>> {
    Router::new()
        .route("/inbox/:id", get(one))
        .route("/inbox/:id/approve", post(approve))
        .route("/inbox/:id/dismiss", post(dismiss))
        .route("/inbox/:id/snooze", post(snooze))
        .route("/inbox/ready/seen", post(ready_seen))
}

fn parse_ts(s: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(s)
        .map(|d| d.with_timezone(&Utc))
        .ok()
        .or_else(|| NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M:%S").ok().map(|n| n.and_utc()))
}

fn snippet(s: &str, n: usize) -> String {
    let one: String = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if one.chars().count() <= n {
        one
    } else {
        format!("{}…", one.chars().take(n).collect::<String>())
    }
}

#[allow(clippy::too_many_arguments)]
fn item(id: String, kind: &str, source: &str, bot_id: &str, bot_name: &str, thread_id: Option<&str>, person: Option<String>, summary: String, at: &str, primary: (&str, &str), approvable: bool) -> Value {
    let at = parse_ts(at).map(|d| d.to_rfc3339()).unwrap_or_else(|| at.to_string());
    let mut actions = vec!["dismiss", "snooze"];
    if approvable {
        actions.insert(0, "approve");
    }
    json!({
        "id": id,
        "kind": kind,
        "source": source,
        "botId": bot_id,
        "botName": bot_name,
        "threadId": thread_id,
        "person": person,
        "summary": summary,
        "at": at,
        "primary": { "action": primary.0, "label": primary.1 },
        "actions": actions,
    })
}

/// Pass `detail.provenance` (contract C4: who the input came from) through to the card.
fn with_provenance(it: &mut Value, detail: &Value) {
    if let Some(p) = detail.get("provenance").filter(|p| p.is_object()) {
        it["provenance"] = p.clone();
    }
}

/// Mark `it` as a send the owner reviews in full before approving (CONTRACT-need-you §2).
fn needs_review(it: &mut Value, review: Value) {
    it["review"] = review;
    it["approveInline"] = json!(false);
    it["approveFrom"] = json!(crate::phone_messages::FULL_REVIEW_SURFACES);
}

/// A held text from the phone (`subkind: "text_send"`). The summary names no one and quotes
/// nothing (`private`, never inline); the review screen reads `detail.textSend`.
fn text_send_item(id: &str, bot: &str, bot_name: &str, detail: &Value, at: &str) -> Value {
    let is_group = detail["isGroup"].as_bool().unwrap_or(true);
    let who = if bot_name.is_empty() { "An agent".to_string() } else { bot_name.to_string() };
    let what = if is_group { "a text to a group chat" } else { "a text" };
    let mut it = item(format!("approval:{id}"), "approval", detail["channel"].as_str().unwrap_or("imessage"), bot, bot_name, None, None, format!("{who} wants to send {what}. Open it to review."), at, ("approve", "Review"), true);
    with_provenance(&mut it, detail);
    let payload = detail["payloadHash"].as_str().unwrap_or("");
    it["subkind"] = json!("text_send");
    it["contentHash"] = json!(content_hash("text_send", &[id, payload]));
    it["payloadHash"] = json!(payload);
    it["expiresAt"] = detail["expiresAt"].clone();
    it["approveFrom"] = detail["approveFrom"].clone();
    it["approveInline"] = json!(false);
    it["private"] = json!(true);
    it["senderKind"] = json!("bot");
    if let Some(t) = it["provenance"]["trust"].as_str().map(str::to_string) {
        it["trust"] = json!(t);
    }
    let group_label = if is_group { json!("Group chat") } else { Value::Null };
    it["detail"] = json!({ "textSend": {
        "jobId": detail["jobId"], "phoneId": detail["phoneId"], "principal": detail["principal"],
        "conversationId": detail["conversationId"], "conversationTitle": detail["conversationTitle"],
        "isGroup": is_group, "groupLabel": group_label,
        "channel": detail["channel"], "text": detail["text"], "payloadHash": payload, "expiresAt": detail["expiresAt"],
    } });
    it
}

/// A held Mac device write (`device_mac_holds::ACTION`, subkind `device_write`): never inline,
/// approved only on a full review screen with its `payloadHash`. The summary names no title or
/// time (the push is content-free); `detail.deviceWrite` carries the full params for review.
fn device_write_item(id: &str, bot: &str, bot_name: &str, detail: &Value, at: &str) -> Value {
    let who = if bot_name.is_empty() { "An agent".to_string() } else { bot_name.to_string() };
    let device = detail["deviceName"].as_str().filter(|s| !s.is_empty()).unwrap_or("your Mac");
    let mut it = item(format!("approval:{id}"), "approval", "device", bot, bot_name, None, None, format!("{who} wants to change something on {device}. Open it to review."), at, ("approve", "Review"), true);
    with_provenance(&mut it, detail);
    let payload = detail["payloadHash"].as_str().unwrap_or("");
    it["subkind"] = json!(crate::device_mac_holds::SUBKIND);
    it["contentHash"] = json!(content_hash(crate::device_mac_holds::SUBKIND, &[id, payload]));
    it["payloadHash"] = json!(payload);
    it["expiresAt"] = detail["expiresAt"].clone();
    it["approveFrom"] = detail["approveFrom"].clone();
    it["approveInline"] = json!(false);
    it["private"] = json!(true);
    it["senderKind"] = json!("bot");
    if let Some(t) = it["provenance"]["trust"].as_str().map(str::to_string) {
        it["trust"] = json!(t);
    }
    it["detail"] = json!({ "deviceWrite": {
        "kind": detail["kind"], "deviceSerial": detail["deviceSerial"], "deviceName": detail["deviceName"], "principal": detail["principal"],
        "method": detail["method"], "params": detail["params"], "summary": detail["summary"], "payloadHash": payload, "expiresAt": detail["expiresAt"],
    } });
    it
}

/// "Grant messages access": an outside app asks for Messages on the phone. Only the iPhone
/// widens access (D4), so it is never approved here; the card opens the app on the phone.
pub const MESSAGES_ACCESS_KIND: &str = "messages_access";

fn messages_access_item(r: &Value) -> Value {
    let client = r["client"].as_str().unwrap_or("an app");
    let mut it = item(
        format!("{MESSAGES_ACCESS_KIND}:{}", r["id"].as_str().unwrap_or("")), MESSAGES_ACCESS_KIND, "phone", "", "", None, None,
        format!("Grant messages access: an app outside Allternit ({client}) asks to use your Messages. Open the Allternit app on your iPhone to pick chats and allow it."),
        r["at"].as_str().unwrap_or(""), ("open", "Open on iPhone"), false,
    );
    it["title"] = json!("Grant messages access");
    it["subkind"] = json!(MESSAGES_ACCESS_KIND);
    it["expiresAt"] = r["expires_at"].clone();
    it["approveInline"] = json!(false);
    it["approveFrom"] = json!(["ios_sheet"]);
    it["actions"] = json!(["dismiss"]);
    it["detail"] = json!({ "messagesAccess": {
        "principal": r["principal"], "client": client, "phoneId": r["phone_id"], "scopes": r["scopes"], "expiresAt": r["expires_at"],
    } });
    it
}

/// One open `ready_action` row as an inbox item. `meta` is the row's `metadata`
/// (`readySeq`, `card`, `source`, `threadId`, `person`, `approvalId`, `provenance`).
fn ready_item(
    id: &str,
    bot: &str,
    bot_name: &str,
    title: &str,
    body: &str,
    meta: &Value,
    at: &str,
) -> Value {
    let seq = meta["readySeq"].as_i64().unwrap_or(0);
    let card = meta.get("card").filter(|c| c.is_object()).cloned();
    let label = card
        .as_ref()
        .and_then(|c| c["actions"].as_array())
        .and_then(|a| a.iter().find(|x| x["role"] == "primary"))
        .and_then(|x| x["label"].as_str())
        .unwrap_or("Approve")
        .to_string();
    let summary = if body.trim().is_empty() {
        title.to_string()
    } else {
        format!("{title}: {}", snippet(body, 120))
    };
    let source = meta["source"]
        .as_str()
        .filter(|s| !s.is_empty())
        .unwrap_or("ready");
    let mut it = item(
        format!("{READY_ID_PREFIX}{id}"),
        READY_KIND,
        source,
        bot,
        bot_name,
        meta["threadId"].as_str(),
        meta["person"].as_str().map(str::to_string),
        summary,
        at,
        ("approve", label.as_str()),
        true,
    );
    with_provenance(&mut it, meta);
    it["title"] = json!(title);
    it["ready"] = json!(true);
    it["readySeq"] = json!(seq);
    let approval = meta["approvalId"].as_str().unwrap_or("");
    if !approval.is_empty() {
        it["approvalId"] = json!(approval);
    }
    let card_s = card.as_ref().map(Value::to_string).unwrap_or_default();
    if let Some(c) = card {
        it["card"] = c;
    }
    // The owner approves what the card shows: never inline from a notification.
    let text = if body.is_empty() {
        title.to_string()
    } else {
        format!("{title}\n\n{body}")
    };
    approvable(
        &mut it,
        content_hash(
            READY_KIND,
            &[id, &seq.to_string(), title, body, &card_s, approval],
        ),
        None,
        None,
        &text,
        false,
    );
    it
}

// The task projection is owner-scoped. An assignee string alone is never a read grant.
// Only the task ID identifies this reminder, even when the task has several origins.
fn assigned_tasks(conn: &Connection, owner: &str) -> rusqlite::Result<Vec<Value>> {
    let mut stmt = conn.prepare(
        "SELECT id, title, updated_at, due_date FROM tasks
         WHERE user_id=?1 AND assignee_id=?1 AND COALESCE(assignee_type,'human') IN ('human','')
         AND lower(status) IN ('todo','pending','open','in-progress','in_progress','in-review','in_review','ready','backlog')"
    )?;
    let rows = stmt.query_map([owner], |row| {
        let id: String = row.get(0)?;
        let title: String = row.get(1)?;
        let at: String = row.get(2)?;
        let mut task = item(format!("task:{id}"), "assigned_task", "tasks", "", "", None, None,
            title.clone(), &at, ("open", "Open tasks"), false);
        task["taskId"] = json!(id);
        task["action_summary"] = json!(title);
        task["action_class"] = json!("assigned_task");
        task["urgency"] = json!("normal");
        task["deadline"] = json!(row.get::<_, Option<String>>(3)?.filter(|s| !s.is_empty()).unwrap_or_else(|| "unscheduled".into()));
        Ok(task)
    })?;
    rows.collect()
}

/// Every open item for `user_id`, newest first, with dismissed and snoozed ones removed.
/// `unanswered_min` is how long an inbound message may sit before it counts.
pub fn collect(conn: &Connection, user_id: &str, unanswered_min: i64) -> rusqlite::Result<Vec<Value>> {
    collect_items(conn, user_id, unanswered_min, false)
}

/// [`collect`]. With `hidden`, every item still waiting: no cap per source, and the dismissed and
/// snoozed ones too, because hiding an item from the list decides nothing.
fn collect_items(conn: &Connection, user_id: &str, unanswered_min: i64, hidden: bool) -> rusqlite::Result<Vec<Value>> {
    let per_source = if hidden { i64::MAX } else { PER_SOURCE };
    let now = Utc::now();
    let mut out: Vec<Value> = Vec::new();

    match assigned_tasks(conn, user_id) {
        Ok(tasks) => out.extend(tasks),
        Err(e) => tracing::warn!("assigned tasks unavailable: {e}"),
    }

    // Kernel approval requests (AllternitOS): pending and unexpired only. Expired ones drop out
    // here and get their `expired` receipt from `authority::routes::sweep_expired`.
    for k in crate::authority::approvals::pending_requests(conn, user_id, now)? {
        let summary = k["actionSummary"].as_str().unwrap_or("").to_string();
        let mut it = item(
            format!("kernel:{}", k["requestId"].as_str().unwrap_or("")), "kernel_approval", "kernel", "", "", None, None,
            summary.clone(), k["createdAt"].as_str().unwrap_or(""), ("open", "Review"), false,
        );
        it["title"] = json!(summary);
        it["actions"] = json!(["snooze"]);
        it["attentionId"] = k["attentionId"].clone();
        it["kernel"] = json!({
            "requestId": k["requestId"], "runId": k["runId"], "assignee": k["assignee"], "actionClass": k["actionClass"],
            "actionSummary": k["actionSummary"], "actionHash": k["actionHash"], "deadline": k["deadline"], "humanOnly": k["humanOnly"],
        });
        if let Some(host) = k["trustHost"].as_str() { it["kernel"]["trustHost"] = json!(host); }
        out.push(it);
    }

    // Automation tasks: a no is given here, a yes only on their own review screen.
    out.extend(crate::flow::needs::collect(conn, user_id)?);

    // Held outbound email.
    let mut st = conn.prepare(
        "SELECT o.id, o.agent_id, o.thread_id, o.to_address, o.subject, o.snippet, o.created_at, COALESCE(a.name, ''), o.idempotency_key, o.message_json
         FROM agent_email_outbound o LEFT JOIN agents a ON a.id = o.agent_id
         WHERE o.user_id = ?1 AND o.status = 'pending_approval' ORDER BY o.created_at DESC LIMIT ?2",
    )?;
    for r in st.query_map(params![user_id, per_source], |r| {
        Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get::<_, String>(3)?, r.get::<_, Option<String>>(4)?, r.get::<_, Option<String>>(5)?, r.get::<_, Option<String>>(6)?, r.get::<_, String>(7)?, r.get::<_, String>(8)?, r.get::<_, Option<String>>(9)?))
    })? {
        let (id, bot, _thread, to, subject, snip, at, bot_name, key, message) = r?;
        let what = subject.clone().filter(|s| !s.is_empty()).or(snip.clone()).unwrap_or_default();
        let mut it = item(format!("email:{id}"), "email_draft", "email", &bot, &bot_name, None, Some(to.clone()), format!("Email to {to} is waiting for your OK: {}", snippet(&what, 120)), at.as_deref().unwrap_or(""), ("approve", "Review"), true);
        // Never inline: approved only from a screen that shows the whole `review`.
        let (subject, snip) = (subject.unwrap_or_default(), snip.unwrap_or_default());
        let text = if subject.is_empty() { snip.clone() } else { format!("{subject}\n\n{snip}") };
        let stored = message.as_deref().and_then(|m| serde_json::from_str::<Value>(m).ok().map(|v| (m, v)));
        let hash = match &stored {
            Some((m, _)) => crate::agent_email_routes::held_content_hash(&id, m),
            None => content_hash("email_draft", &[&id, &to, &subject, &snip, &key]),
        };
        approvable(&mut it, hash, Some(&to), None, &text, false);
        match stored {
            Some((_, m)) => needs_review(&mut it, crate::send_review::email(&bot_name, &m)),
            // Held before the whole message was kept: there is nothing to review, so only Deny.
            None => {
                it["review"] = Value::Null;
                it["reviewUnavailable"] = crate::send_review::unavailable();
                it["approveFrom"] = json!([]);
                it["primary"] = json!({ "action": "open", "label": "Review" });
                it["actions"] = json!(["deny", "dismiss", "snooze"]);
            }
        }
        out.push(it);
    }

    // Approval gates (tools, vendor approvals, held channel posts).
    let mut st = conn.prepare(
        "SELECT g.id, g.bot_id, g.thread_id, g.authority, g.action, g.detail_json, g.created_at, COALESCE(a.name, ''), t.title,
                (SELECT b.provider FROM channel_conversation_bindings b WHERE b.thread_id = g.thread_id AND b.owner = g.owner ORDER BY b.created_at DESC LIMIT 1),
                CASE WHEN json_valid(t.origin) THEN
                    CASE WHEN json_extract(t.origin, '$.kind') = 'runtime_session' THEN json_extract(t.origin, '$.runtimeSessionId') END
                END
         FROM gateway_approvals g LEFT JOIN agents a ON a.id = g.bot_id LEFT JOIN bot_threads t ON t.id = g.thread_id
         WHERE g.owner = ?1 AND g.state = 'pending' AND (g.expires_at IS NULL OR g.expires_at > ?3) ORDER BY g.created_at DESC LIMIT ?2",
    )?;
    // A pending row past its deadline is expired, even before the sweep marks it.
    let now_ts = crate::phone_messages::ts(Utc::now());
    for r in st.query_map(params![user_id, per_source, now_ts], |r| {
        Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get::<_, String>(3)?, r.get::<_, String>(4)?, r.get::<_, String>(5)?, r.get::<_, String>(6)?, r.get::<_, String>(7)?, r.get::<_, Option<String>>(8)?, r.get::<_, Option<String>>(9)?, r.get::<_, Option<String>>(10)?))
    })? {
        let (id, bot, thread, authority, action, detail, at, bot_name, title, provider, runtime_session) = r?;
        let detail: Value = serde_json::from_str(&detail).unwrap_or(Value::Null);
        let held = authority == "allternit" && action.starts_with("post to ") && detail["text"].is_string();
        let review = crate::send_review::of_approval(&authority, &action, &detail);
        if authority == "allternit" && action == crate::phone_messages::ACTION && detail["kind"] == "text_send" {
            let mut it = text_send_item(&id, &bot, &bot_name, &detail, &at);
            it["review"] = review.unwrap_or(Value::Null);
            out.push(it);
        } else if authority == "allternit" && action == crate::device_mac_holds::ACTION && detail["subkind"] == crate::device_mac_holds::SUBKIND {
            out.push(device_write_item(&id, &bot, &bot_name, &detail, &at));
        } else if authority == "allternit" && action == crate::messages_mac::ACTION && detail["text"].is_string() {
            // A held iMessage from Messages on the Mac: the full recipient and text, sent only on approve.
            let (to, text) = (detail["to"].as_str().unwrap_or(""), detail["text"].as_str().unwrap_or(""));
            let to_name = detail["toName"].as_str().filter(|n| !n.is_empty()).map(str::to_string);
            let thread = (thread != "messages-mac").then_some(thread.as_str());
            let who = if bot_name.is_empty() { "Messages".to_string() } else { bot_name.clone() };
            let mut it = item(format!("approval:{id}"), "held_send", "imessage", &bot, &bot_name, thread, Some(to_name.clone().unwrap_or_else(|| to.to_string())), format!("{who} wants to send a message to {}: {}", to_name.as_deref().unwrap_or(to), snippet(text, 120)), &at, ("approve", "Review"), true);
            with_provenance(&mut it, &detail);
            // Never inline: a text is approved only on a screen that shows it in full (C3b).
            approvable(&mut it, content_hash("held_send", &[&id, "imessage", to, text]), Some(to), to_name.as_deref(), text, false);
            if let Some(r) = review {
                needs_review(&mut it, r);
            }
            if let Some(e) = detail["expiresAt"].as_str() {
                it["expiresAt"] = json!(e);
            }
            out.push(it);
        } else if held {
            let provider = provider.unwrap_or_else(|| action.trim_start_matches("post to ").to_string());
            let mut it = item(format!("approval:{id}"), "held_send", &provider, &bot, &bot_name, Some(&thread), title.clone(), format!("{bot_name} wants to post on {provider}: {}", snippet(detail["text"].as_str().unwrap_or(""), 120)), &at, ("approve", "Send"), true);
            with_provenance(&mut it, &detail);
            let text = detail["text"].as_str().unwrap_or("");
            let files = detail.get("files").filter(|f| f.as_array().is_some_and(|a| !a.is_empty()));
            let files_s = files.map(|f| f.to_string()).unwrap_or_default();
            approvable(&mut it, content_hash("held_send", &[&id, &provider, &thread, detail["channel"].as_str().unwrap_or(""), text, &files_s]), Some(&provider), title.as_deref(), text, files.is_none());
            // A text to a person (SMS, WhatsApp); a Slack or Discord post keeps its approve on the row.
            if let Some(mut r) = review {
                if r["recipients"][0]["name"].is_null() {
                    r["recipients"][0]["name"] = json!(title);
                }
                it["primary"]["label"] = json!("Review");
                needs_review(&mut it, r);
            }
            out.push(it);
        } else {
            let mut it = item(format!("approval:{id}"), "approval", if authority == "vendor" { "vendor" } else { "tool" }, &bot, &bot_name, Some(&thread), title.clone(), format!("{bot_name} needs approval: {}", snippet(&action, 120)), &at, ("approve", "Approve"), true);
            with_provenance(&mut it, &detail);
            approvable(&mut it, content_hash("approval", &[&id, &authority, &action, &detail.to_string()]), None, None, &action, true);
            // The thread of a vendor bot card (its origin, `runtime_session_gateway::ensure_thread`): the card
            // answers the same approval, so the item names the card.
            if let Some(rs) = runtime_session.as_deref().filter(|rs| !rs.is_empty()) {
                it["runtimeSessionId"] = json!(rs);
                it["subkind"] = json!("vendor_runtime");
            }
            // A phone approval hold: Review only (the owner sees the screen crop first), never in push text.
            if authority == "allternit" && action.starts_with("phone.") && detail["phone"].is_object() {
                let p = &detail["phone"];
                let who = if bot_name.is_empty() || p["botless"].as_bool() == Some(true) { "A phone task".to_string() } else { bot_name.clone() };
                // A text or call reads as what it does; the message body stays in the detail.
                let comms = p["to"].as_str().filter(|s| !s.is_empty()).map(|to| if action == "phone.call.dial" { format!("Call {to}") } else { format!("Send a text to {to}") });
                let what = comms.as_deref().or(p["intent"].as_str().filter(|s| !s.is_empty())).unwrap_or(action.as_str());
                let phone = p["phoneName"].as_str().filter(|s| !s.is_empty()).unwrap_or("your phone");
                it["summary"] = json!(format!("{who} needs approval on {phone}: {}", snippet(what, 120)));
                it["subkind"] = json!("phone_action");
                it["detail"] = json!({ "phone": p });
                it["approveInline"] = json!(false);
                it["private"] = json!(true);
            }
            // A text or call by the bot's own number, or on a phone it drives.
            if let Some(r) = review {
                it["private"] = json!(true);
                it["primary"]["label"] = json!("Review");
                needs_review(&mut it, r);
            }
            out.push(it);
        }
    }

    // Tasks a bot suggested, waiting for a go-ahead.
    let mut st = conn.prepare(
        "SELECT t.id, t.bot_id, t.title, t.status_line, t.created_at, COALESCE(json_extract(a.config, '$.botProfile.displayName'), a.name, '')
         FROM bot_threads t LEFT JOIN agents a ON a.id = t.bot_id
         WHERE t.user_id = ?1 AND t.status = 'proposed' AND t.incognito = 0
         ORDER BY t.created_at DESC LIMIT ?2",
    )?;
    for r in st.query_map(params![user_id, per_source], |r| {
        Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get::<_, Option<String>>(3)?, r.get::<_, String>(4)?, r.get::<_, String>(5)?))
    })? {
        let (id, bot, title, why, at, bot_name) = r?;
        let summary = match why.filter(|w| !w.is_empty()) {
            Some(w) => format!("{bot_name} suggests: {title} ({})", snippet(&w, 100)),
            None => format!("{bot_name} suggests: {title}"),
        };
        out.push(item(format!("suggestion:{id}"), "suggestion", "thread", &bot, &bot_name, Some(&id), None, summary, &at, ("approve", "Go ahead"), true));
    }

    // Threads waiting on the owner that have no approval card of their own.
    let mut st = conn.prepare(
        "SELECT t.id, t.bot_id, t.title, t.status, t.status_line, t.last_activity_at, COALESCE(a.name, '')
         FROM bot_threads t LEFT JOIN agents a ON a.id = t.bot_id
         WHERE t.user_id = ?1 AND t.status IN ('needs_you', 'review') AND t.incognito = 0
           -- Work a bot gave another bot goes back to that bot (thread_routes::enrich).
           AND NOT (t.status = 'review' AND t.created_by = 'bot' AND COALESCE(json_extract(t.origin, '$.channel'), '') = 'bot')
           AND NOT EXISTS (SELECT 1 FROM gateway_approvals g WHERE g.thread_id = t.id AND g.state = 'pending' AND (g.expires_at IS NULL OR g.expires_at > ?3))
         ORDER BY t.last_activity_at DESC LIMIT ?2",
    )?;
    for r in st.query_map(params![user_id, per_source, now_ts], |r| {
        Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get::<_, String>(3)?, r.get::<_, Option<String>>(4)?, r.get::<_, String>(5)?, r.get::<_, String>(6)?))
    })? {
        let (id, bot, title, status, line, at, bot_name) = r?;
        let why = line.filter(|l| !l.is_empty()).unwrap_or_else(|| if status == "review" { "ready for your review".into() } else { "needs you".into() });
        out.push(item(format!("thread:{id}"), "thread", "thread", &bot, &bot_name, Some(&id), None, format!("{title}: {}", snippet(&why, 120)), &at, ("open", if status == "review" { "Review" } else { "Open" }), false));
    }

    // Missed calls.
    let cutoff = now - Duration::days(WINDOW_DAYS);
    let mut st = conn.prepare(
        "SELECT e.id, e.bot_id, e.thread_id, e.payload, e.occurred_at, COALESCE(a.name, '')
         FROM bot_events e JOIN agents a ON a.id = e.bot_id
         WHERE a.user_id = ?1 AND e.event_type = 'call.ended'
         ORDER BY e.rowid DESC LIMIT 400",
    )?;
    let mut missed = 0;
    for r in st.query_map(params![user_id], |r| {
        Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, Option<String>>(2)?, r.get::<_, String>(3)?, r.get::<_, String>(4)?, r.get::<_, String>(5)?))
    })? {
        let (id, bot, thread, payload, at, bot_name) = r?;
        let p: Value = serde_json::from_str(&payload).unwrap_or(Value::Null);
        let is_missed = p["missed"].as_bool() == Some(true) || p["answered"].as_bool() == Some(false) || matches!(p["reason"].as_str(), Some("missed" | "no_answer" | "voicemail"));
        if !is_missed || parse_ts(&at).is_some_and(|d| d < cutoff) {
            continue;
        }
        let who = p["from"].as_str().or_else(|| p["caller"].as_str()).or_else(|| p["number"].as_str()).map(str::to_string);
        let voicemail = p["reason"].as_str() == Some("voicemail") || p["voicemail"].as_bool() == Some(true);
        let label = who.clone().unwrap_or_else(|| "Someone".into());
        let summary = if voicemail { format!("{label} left a voicemail for {bot_name}") } else { format!("Missed call from {label} to {bot_name}") };
        out.push(item(format!("call:{id}"), "missed_call", "call", &bot, &bot_name, thread.as_deref(), who, summary, &at, ("callback", "Call back"), false));
        missed += 1;
        if missed >= per_source {
            break;
        }
    }

    // Latest inbound message per thread that no one answered.
    let mut st = conn.prepare(
        "SELECT e.id, e.bot_id, e.thread_id, e.payload, e.occurred_at, COALESCE(a.name, ''), t.title
         FROM bot_events e JOIN agents a ON a.id = e.bot_id LEFT JOIN bot_threads t ON t.id = e.thread_id
         WHERE a.user_id = ?1 AND e.event_type = 'channel.message.received' AND e.thread_id IS NOT NULL
           AND e.payload NOT LIKE '%\"own\":true%'
           AND e.rowid = (SELECT MAX(x.rowid) FROM bot_events x WHERE x.thread_id = e.thread_id AND x.event_type = 'channel.message.received' AND x.payload NOT LIKE '%\"own\":true%')
           AND NOT EXISTS (SELECT 1 FROM bot_events r WHERE r.thread_id = e.thread_id AND r.rowid > e.rowid
                           AND (r.event_type = 'channel.message.sent' OR (r.event_type = 'channel.message.received' AND r.payload LIKE '%\"own\":true%')))
         ORDER BY e.rowid DESC LIMIT 200",
    )?;
    let mut unanswered = 0;
    for r in st.query_map(params![user_id], |r| {
        Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get::<_, String>(3)?, r.get::<_, String>(4)?, r.get::<_, String>(5)?, r.get::<_, Option<String>>(6)?))
    })? {
        let (_msg, bot, thread, payload, at, bot_name, title) = r?;
        let when = parse_ts(&at);
        if when.is_some_and(|d| d < cutoff || now - d < Duration::minutes(unanswered_min)) {
            continue;
        }
        let p: Value = serde_json::from_str(&payload).unwrap_or(Value::Null);
        let who = p["from"].as_str().or_else(|| p["user"].as_str()).map(str::to_string).or(title);
        let provider = p["provider"].as_str().or_else(|| p["channel"].as_str()).unwrap_or("channel");
        let text = snippet(p["text"].as_str().unwrap_or(""), 100);
        let label = who.clone().unwrap_or_else(|| "Someone".into());
        out.push(item(format!("reply:{thread}"), "unanswered", provider, &bot, &bot_name, Some(&thread), who, format!("{label} on {provider} is waiting for a reply: {text}"), &at, ("reply", "Reply"), false));
        unanswered += 1;
        if unanswered >= per_source {
            break;
        }
    }

    // Failed or unconfirmed deliveries.
    let mut st = conn.prepare(
        "SELECT l.id, l.thread_id, l.state, l.detail_json, l.updated_at, t.bot_id, COALESCE(a.name, ''), b.provider, t.title
         FROM channel_message_log l
         JOIN bot_threads t ON t.id = l.thread_id
         LEFT JOIN agents a ON a.id = t.bot_id
         LEFT JOIN channel_conversation_bindings b ON b.id = l.binding_id
         WHERE l.owner = ?1 AND l.direction = 'outbound' AND l.state IN ('failed', 'unconfirmed')
         ORDER BY l.updated_at DESC LIMIT ?2",
    )?;
    for r in st.query_map(params![user_id, per_source], |r| {
        Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get::<_, String>(3)?, r.get::<_, String>(4)?, r.get::<_, String>(5)?, r.get::<_, String>(6)?, r.get::<_, Option<String>>(7)?, r.get::<_, Option<String>>(8)?))
    })? {
        let (id, thread, state, detail, at, bot, bot_name, provider, title) = r?;
        if parse_ts(&at).is_some_and(|d| d < cutoff) {
            continue;
        }
        let d: Value = serde_json::from_str(&detail).unwrap_or(Value::Null);
        let provider = provider.unwrap_or_else(|| "channel".into());
        let verb = if state == "failed" { "did not go through" } else { "may not have gone through" };
        out.push(item(format!("failed:{id}"), "failed_send", &provider, &bot, &bot_name, Some(&thread), title, format!("A message from {bot_name} on {provider} {verb}: {}", snippet(d["text"].as_str().unwrap_or(""), 100)), &at, ("open", "Open"), false));
    }

    // Vendor ticket results.
    let mut st = conn.prepare(
        "SELECT v.id, v.vendor_bot_id, v.thread_id, v.status, v.instructions, v.result_json, v.error, v.updated_at, COALESCE(a.name, '')
         FROM vendor_tickets v LEFT JOIN agents a ON a.id = v.vendor_bot_id
         WHERE v.owner = ?1 AND v.status IN ('done', 'failed', 'expired')
         ORDER BY v.updated_at DESC LIMIT ?2",
    )?;
    let ticket_cutoff = now - Duration::days(TICKET_WINDOW_DAYS);
    for r in st.query_map(params![user_id, per_source], |r| {
        Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get::<_, String>(3)?, r.get::<_, String>(4)?, r.get::<_, Option<String>>(5)?, r.get::<_, Option<String>>(6)?, r.get::<_, String>(7)?, r.get::<_, String>(8)?))
    })? {
        let (id, bot, thread, status, instr, result, error, at, bot_name) = r?;
        if parse_ts(&at).is_some_and(|d| d < ticket_cutoff) {
            continue;
        }
        let result: Value = result.and_then(|s| serde_json::from_str(&s).ok()).unwrap_or(Value::Null);
        let summary = match status.as_str() {
            "done" => format!("{bot_name} finished {id}: {}", snippet(result["summary"].as_str().unwrap_or(&instr), 120)),
            "failed" => format!("{bot_name} could not finish {id}: {}", snippet(error.as_deref().unwrap_or("it failed"), 120)),
            _ => format!("{bot_name} did not answer {id} in time"),
        };
        out.push(item(format!("ticket:{id}"), "vendor_result", "vendor", &bot, &bot_name, Some(&thread), None, summary, &at, ("open", "Review"), false));
    }

    // Drafts a bot's autonomy level kept instead of sending (`autonomy.draft` cards).
    let mut st = conn.prepare(
        "SELECT i.id, COALESCE(i.agent_id, ''), COALESCE(i.title, ''), COALESCE(i.body, ''), i.metadata, COALESCE(i.created_at, ''), COALESCE(a.name, '')
         FROM inbox_items i LEFT JOIN agents a ON a.id = i.agent_id
         WHERE i.user_id = ?1 AND i.type = 'autonomy.draft' AND i.status = 'unread'
         ORDER BY i.created_at DESC LIMIT ?2",
    )?;
    let draft_cutoff = now - Duration::days(WINDOW_DAYS);
    for r in st.query_map(params![user_id, per_source], |r| {
        Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get::<_, String>(3)?, r.get::<_, Option<String>>(4)?, r.get::<_, String>(5)?, r.get::<_, String>(6)?))
    })? {
        let (id, bot, title, body, meta, at, bot_name) = r?;
        if parse_ts(&at).is_some_and(|d| d < draft_cutoff) {
            continue;
        }
        let meta: Value = meta.and_then(|m| serde_json::from_str(&m).ok()).unwrap_or(Value::Null);
        let source = meta["channel"].as_str().unwrap_or("autonomy").to_string();
        let person = meta["to"].as_str().map(str::to_string);
        // The card body is "<reason>\n\n<preview>"; the preview is what the person would get.
        let preview = body.rsplit("\n\n").next().unwrap_or(&body);
        let summary = if preview.trim().is_empty() { title } else { format!("{title}: {}", snippet(preview, 120)) };
        out.push(item(format!("draft:{id}"), "draft", &source, &bot, &bot_name, meta["threadId"].as_str(), person, summary, &at, ("open", "Review"), false));
    }

    // Ready for you: actions a ready scan drafted from the owner's connected apps.
    let mut st = conn.prepare(
        "SELECT i.id, COALESCE(i.agent_id, ''), COALESCE(i.title, ''), COALESCE(i.body, ''), i.metadata, COALESCE(i.created_at, ''), COALESCE(a.name, '')
         FROM inbox_items i LEFT JOIN agents a ON a.id = i.agent_id
         WHERE i.user_id = ?1 AND i.type = ?2 AND i.status = 'unread'
         ORDER BY i.created_at DESC LIMIT ?3",
    )?;
    let mut staged: Vec<String> = vec![];
    for r in st.query_map(params![user_id, READY_KIND, per_source], |r| {
        Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get::<_, String>(3)?, r.get::<_, Option<String>>(4)?, r.get::<_, String>(5)?, r.get::<_, String>(6)?))
    })? {
        let (id, bot, title, body, meta, at, bot_name) = r?;
        if parse_ts(&at).is_some_and(|d| d < draft_cutoff) {
            continue;
        }
        let meta: Value = meta.and_then(|m| serde_json::from_str(&m).ok()).unwrap_or(Value::Null);
        if let Some(a) = meta["approvalId"].as_str().filter(|a| !a.is_empty()) {
            staged.push(format!("approval:{a}"));
            // Its kernel mirror (every gateway approval opens one) is the same decision too.
            if let Ok(Some(rid)) = conn
                .query_row("SELECT kernel_request_id FROM gateway_approvals WHERE id = ?1 AND owner = ?2", params![a, user_id], |r| r.get::<_, Option<String>>(0))
                .optional()
                .map(Option::flatten)
            {
                staged.push(format!("{KERNEL_ID_PREFIX}{rid}"));
            }
        }
        out.push(ready_item(&id, &bot, &bot_name, &title, &body, &meta, &at));
    }
    // A gateway approval that stages a ready draft's write shows once, as the draft (not also as
    // its `approval` row or its `kernel_approval` mirror).
    if !staged.is_empty() {
        out.retain(|i| i["kind"] == READY_KIND || !staged.iter().any(|s| i["id"] == s.as_str()));
    }

    // Factory nodes waiting on the owner (wait-gates and judge NEEDS_HUMAN).
    for a in crate::factory_approvals::inbox_items(conn, user_id)? {
        let bot = a.bot_id.clone().unwrap_or_default();
        let bot_name: String = if bot.is_empty() { String::new() } else { conn.query_row("SELECT COALESCE(name, '') FROM agents WHERE id = ?1", params![bot], |r| r.get(0)).optional()?.unwrap_or_default() };
        let summary = if a.summary.is_empty() { format!("Factory: {} needs your OK", a.title) } else { format!("Factory: {} needs your OK: {}", a.title, snippet(&a.summary, 120)) };
        let mut it = item(format!("factory:{}", a.id), "factory_approval", "factory", &bot, &bot_name, None, None, summary, &a.created_at, ("approve", "Approve"), true);
        it["approval"] = a.to_json();
        let text = if a.summary.is_empty() { a.title.clone() } else { format!("{}: {}", a.title, a.summary) };
        approvable(&mut it, content_hash("factory_approval", &[&a.id, &a.title, &a.summary, a.evidence_ref.as_deref().unwrap_or("")]), None, None, &text, !a.is_high_risk());
        out.push(it);
    }

    // Coding-session permission asks (a tool call parked on the owner's OK).
    // Approve/deny goes through the same decision as the ApprovalGate card.
    let mut st = conn.prepare(
        "SELECT id, content, created_at FROM cowork_approvals
         WHERE user_id = ?1 AND source = 'gizzi-permission' AND dismissed = 0 AND created_at >= datetime('now', ?2)
         ORDER BY created_at DESC LIMIT ?3",
    )?;
    for r in st.query_map(params![user_id, format!("-{WINDOW_DAYS} days"), per_source], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?)))? {
        let (id, content, at) = r?;
        let c: Value = serde_json::from_str(&content).unwrap_or(Value::Null);
        let session = c["sessionId"].as_str().unwrap_or("").to_string();
        let (thread, bot, bot_name): (Option<String>, String, String) = if session.is_empty() {
            (None, String::new(), String::new())
        } else {
            conn.query_row(
                "SELECT t.id, t.bot_id, COALESCE(json_extract(a.config, '$.botProfile.displayName'), a.name, '') FROM bot_thread_sessions s JOIN bot_threads t ON t.id = s.thread_id LEFT JOIN agents a ON a.id = t.bot_id
                 WHERE s.session_id = ?1 AND t.user_id = ?2 ORDER BY s.generation DESC LIMIT 1",
                params![session, user_id],
                |r| Ok((Some(r.get::<_, String>(0)?), r.get::<_, String>(1)?, r.get::<_, String>(2)?)),
            )
            .optional()?
            .unwrap_or((None, String::new(), String::new()))
        };
        let tool = c["toolName"].as_str().unwrap_or("tool");
        let summary = c["summary"].as_str().map(str::to_string).unwrap_or_else(|| format!("{tool} needs your OK"));
        let target = c["details"]["target"].as_str().unwrap_or("");
        let text = if target.is_empty() { summary.clone() } else { format!("{summary}: {target}") };
        let mut it = item(format!("permission:{id}"), "gizzi_permission", "tool", &bot, &bot_name, thread.as_deref(), None, snippet(&text, 160), &at, ("approve", "Allow"), true);
        if !session.is_empty() {
            it["sessionId"] = json!(session);
        }
        let action_type = c["details"]["actionType"].as_str().unwrap_or("");
        // Subscription cards need a person's session proof (and some an answer): open them in the app.
        let card = crate::subscription_routes::is_subscription_card(&c) || action_type == crate::subscription_routes::SUBSCRIPTION_PERMISSION;
        let fits = !card && c["riskLevel"].as_str() != Some("high");
        approvable(&mut it, content_hash("gizzi_permission", &[&id, tool, action_type, target, &summary]), None, None, &text, fits);
        out.push(it);
    }

    // Agents' mail sends waiting for the owner. Never the contents: the review reads those from
    // `GET /connectors/mail-asks`, with the person's proof.
    for ask in crate::mail_connector_bridge::list_asks(conn, user_id)? {
        let (id, bot) = (ask["id"].as_str().unwrap_or(""), ask["botId"].as_str().unwrap_or(""));
        let bot_name: String = conn
            .query_row("SELECT COALESCE(json_extract(config, '$.botProfile.displayName'), name, '') FROM agents WHERE id = ?1", params![bot], |r| r.get(0))
            .optional()?
            .unwrap_or_default();
        let who = if bot_name.is_empty() { "An agent" } else { bot_name.as_str() };
        let connector = ask["connector"].as_str().unwrap_or("");
        let summary = format!("{who} needs your OK in {}. Open it to review.", crate::mail_connector_bridge::service_name(connector));
        let mut it = item(format!("{MAIL_ID_PREFIX}{id}"), "approval", connector, bot, &bot_name, None, None, summary, ask["createdAt"].as_str().unwrap_or(""), ("open", "Review"), false);
        it["subkind"] = json!("mail_send");
        it["contentHash"] = json!(content_hash("mail_send", &[id]));
        it["approveInline"] = json!(false);
        it["private"] = json!(true);
        it["senderKind"] = json!("bot");
        out.push(it);
    }

    // Attention items: something failed or needs fixing (`netops::alerts`). Dismiss resolves them.
    let mut st = conn.prepare(
        "SELECT i.id, i.kind, i.severity, COALESCE(i.bot_id, ''), COALESCE(a.name, ''), i.thread_id, i.summary, i.opened_at,
                i.retry_json IS NOT NULL, i.provenance_json, i.attempts, i.detail_json
         FROM attention_items i LEFT JOIN agents a ON a.id = i.bot_id
         WHERE i.owner = ?1 AND i.resolved_at IS NULL AND i.kind != 'digest' ORDER BY i.opened_at DESC LIMIT ?2",
    )?;
    for r in st.query_map(params![user_id, per_source], |r| {
        Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get::<_, String>(3)?, r.get::<_, String>(4)?, r.get::<_, Option<String>>(5)?, r.get::<_, String>(6)?, r.get::<_, String>(7)?, r.get::<_, bool>(8)?, r.get::<_, Option<String>>(9)?, r.get::<_, i64>(10)?, r.get::<_, Option<String>>(11)?))
    })? {
        let (id, kind, severity, bot, bot_name, thread, summary, at, retryable, prov, attempts, detail) = r?;
        let mut it = item(format!("attention:{id}"), "attention", &kind, &bot, &bot_name, thread.as_deref(), None, summary, &at, if retryable { ("retry", if kind == "tool_changed" { "Approve tool" } else { "Retry" }) } else { ("open", "Open") }, false);
        if kind == "tool_changed" {
            // The tool and a one-line "what changed" (old vs new description, 200 chars each).
            let d: Value = detail.as_deref().and_then(|d| serde_json::from_str(d).ok()).unwrap_or(Value::Null);
            it["tool"] = d["tool"].clone();
            it["serverId"] = d["serverId"].clone();
            // Named when read, so items opened before the connector had a name still read right.
            let server_id = d["serverId"].as_str().unwrap_or_default();
            let connector = crate::mcp_server_routes::server_connector(conn, user_id, server_id);
            it["summary"] = json!(crate::mcp_server_routes::tool_held_summary(
                &crate::mcp_server_routes::server_label(connector.as_ref(), server_id),
                d["tool"].as_str().unwrap_or_default(),
                d["reason"].as_str().unwrap_or("changed"),
            ));
            it["connector"] = connector.unwrap_or(Value::Null);
            let cut = |v: &Value| v.as_str().map(|s| s.chars().take(200).collect::<String>());
            it["change"] = json!({ "reason": d["reason"], "old": cut(&d["oldDescription"]), "new": cut(&d["newDescription"]) });
        }
        if kind == "peer_held" {
            // A message from an outside agent waiting for the owner: approve delivers it, dismiss refuses it.
            let d: Value = detail.as_deref().and_then(|d| serde_json::from_str(d).ok()).unwrap_or(Value::Null);
            it["peer"] = json!({ "id": d["peer"], "name": d["peerName"], "class": d["peerClass"] });
            it["text"] = json!(snippet(d["text"].as_str().unwrap_or_default(), 600));
            it["primary"] = json!({ "action": "approve", "label": "Approve" });
        }
        it["severity"] = json!(severity);
        it["attentionKind"] = json!(kind);
        it["attempts"] = json!(attempts);
        it["actions"] = if kind == "peer_held" { json!(["approve", "dismiss"]) } else if retryable { json!(["retry", "dismiss"]) } else { json!(["dismiss"]) };
        if let Some(p) = prov.and_then(|p| serde_json::from_str::<Value>(&p).ok()) {
            it["provenance"] = p;
        }
        out.push(it);
    }

    // Outside MCP apps asking for Messages on the phone: the owner allows them on the iPhone only.
    for r in crate::phone_messages::open_access_requests(conn, user_id, now).unwrap_or_default() {
        out.push(messages_access_item(&r));
    }

    // The coding session behind each bot thread: Reply posts to /agent-sessions/:id/messages.
    let mut st = conn.prepare("SELECT session_id FROM bot_thread_sessions WHERE thread_id = ?1 ORDER BY generation DESC LIMIT 1")?;
    for it in out.iter_mut().filter(|i| i.get("sessionId").is_none()) {
        if let Some(t) = it["threadId"].as_str().filter(|t| !t.is_empty()).map(str::to_string) {
            if let Some(s) = st.query_row(params![t], |r| r.get::<_, String>(0)).optional()? {
                it["sessionId"] = json!(s);
            }
        }
    }

    // Drop what the owner already handled (unless the item changed since).
    let mut st = conn.prepare("SELECT item_id, state, until, item_at FROM inbox_state WHERE owner = ?1")?;
    // Memories saved before the Memory Drive, not yet moved into it.
    let legacy: (i64, Option<String>) = conn
        .query_row(
            "SELECT COUNT(*), MIN(f.valid_from) FROM memory_facts f
             WHERE f.user_id = ?1 AND f.valid_until IS NULL
               AND NOT EXISTS (SELECT 1 FROM memory_drive_entries e WHERE e.fact_id = f.id)
               AND NOT EXISTS (SELECT 1 FROM memory_drives d WHERE d.kind = 'personal' AND d.scope_id = ?1 AND d.imported_at IS NOT NULL)",
            params![user_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap_or((0, None));
    if legacy.0 > 0 {
        let n = legacy.0;
        out.push(item(
            "memory_import:personal".into(), "memory_import", "memory", "", "", None, None,
            format!("You have {n} saved {} from before the Memory Drive. Review and move {} into your drive.", if n == 1 { "memory" } else { "memories" }, if n == 1 { "it" } else { "them" }),
            legacy.1.as_deref().unwrap_or(""), ("open", "Review"), false,
        ));
    }

    let handled: std::collections::HashMap<String, (String, Option<String>, String)> = st
        .query_map(params![user_id], |r| Ok((r.get::<_, String>(0)?, (r.get::<_, String>(1)?, r.get::<_, Option<String>>(2)?, r.get::<_, String>(3)?))))?
        .filter_map(Result::ok)
        .collect();
    out.retain(|it| {
        // Denying a request for messages access is kept as a dismissal: that one is decided.
        if hidden && it["kind"] != MESSAGES_ACCESS_KIND {
            return true;
        }
        let Some((state, until, item_at)) = handled.get(it["id"].as_str().unwrap_or("")) else { return true };
        let cur = parse_ts(it["at"].as_str().unwrap_or(""));
        let seen = parse_ts(item_at);
        let changed = matches!((cur, seen), (Some(c), Some(s)) if c > s);
        if changed {
            return true;
        }
        match state.as_str() {
            "snoozed" => until.as_deref().and_then(parse_ts).is_some_and(|u| u <= now),
            _ => false,
        }
    });
    out.sort_by(|a, b| b["at"].as_str().cmp(&a["at"].as_str()));
    Ok(out)
}

const KERNEL_ID_PREFIX: &str = "kernel:";

/// A kernel row is decided only by `POST /api/v1/kernel/approvals/resolve` (human session,
/// presence, action hash). The legacy verbs never touch it.
fn use_kernel_route(id: &str) -> Response {
    (
        StatusCode::CONFLICT,
        Json(json!({
            "error": "This is a kernel approval. Decide it with POST /api/v1/kernel/approvals/resolve; the inbox approve and dismiss verbs cannot resolve it.",
            "code": "USE_KERNEL_ROUTE", "id": id, "route": "/api/v1/kernel/approvals/resolve",
        })),
    )
        .into_response()
}

fn err(status: StatusCode, code: &str, msg: &str) -> Response {
    (status, Json(json!({ "error": msg, "code": code }))).into_response()
}

fn find(state: &AppState, user_id: &str, id: &str) -> Result<Value, Response> {
    find_in(state, user_id, id, false)
}

/// One item still waiting. With `hidden`, also when it was dismissed or snoozed.
fn find_in(state: &AppState, user_id: &str, id: &str, hidden: bool) -> Result<Value, Response> {
    let conn = state.db.connect().map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, "DB_ERROR", &e.to_string()))?;
    let all = collect_items(&conn, user_id, DEFAULT_UNANSWERED_MINUTES, hidden).map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, "DB_ERROR", &e.to_string()))?;
    all.into_iter().find(|i| i["id"] == id).ok_or_else(|| err(StatusCode::NOT_FOUND, "NOT_FOUND", "this item is already resolved"))
}

/// `GET /inbox/:id`: `{ "item": Item }` for anything of the caller's still waiting, also when it was
/// dismissed or snoozed, with its `review`. 404 once it is decided.
async fn one(State(state): State<Arc<AppState>>, Extension(user): Extension<AuthUser>, Path(id): Path<String>) -> Response {
    match find_in(&state, &user.user_id, &id, true) {
        Ok(it) => Json(json!({ "item": it })).into_response(),
        Err(r) => r,
    }
}

fn changed(state: &AppState, it: &Value, action: &str) {
    changed_from(state, it, action, None)
}

/// `surface` names where the owner acted (`notification`, `live_activity`, `widget`, …).
fn changed_from(state: &AppState, it: &Value, action: &str, surface: Option<&str>) {
    let (Some(bot), Some(id)) = (it["botId"].as_str().filter(|b| !b.is_empty()), it["id"].as_str()) else { return };
    let mut p = json!({ "itemId": id, "action": action });
    if let Some(s) = surface {
        p["surface"] = json!(s);
    }
    crate::gateway_runner::led(&state.db, bot, it["threadId"].as_str().unwrap_or(""), None, "inbox.changed", ("user", "owner"), p, None);
}

fn remember(state: &AppState, user_id: &str, it: &Value, st: &str, until: Option<String>) -> rusqlite::Result<()> {
    let conn = state.db.connect()?;
    conn.execute(
        "INSERT INTO inbox_state (owner, item_id, state, until, item_at, updated_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6)
         ON CONFLICT(owner, item_id) DO UPDATE SET state = ?3, until = ?4, item_at = ?5, updated_at = ?6",
        params![user_id, it["id"].as_str().unwrap_or(""), st, until, it["at"].as_str().unwrap_or(""), Utc::now().to_rfc3339()],
    )?;
    Ok(())
}

#[derive(Deserialize, Default)]
struct ActBody {
    /// `approve` (default) or `deny`.
    decision: Option<String>,
    /// Snooze length; default 60.
    minutes: Option<i64>,
    /// The `contentHash` the owner saw. A mismatch answers 409 `changed`.
    #[serde(rename = "contentHash")]
    content_hash: Option<String>,
    /// Where the owner acted (logged on `inbox.changed`). A text, call or email approves only
    /// from a full review surface (`phone_messages::FULL_REVIEW_SURFACES`).
    surface: Option<String>,
    /// A text's `payloadHash` the review screen showed. A different one answers 409 `changed`.
    #[serde(rename = "payloadHash")]
    payload_hash: Option<String>,
}

fn body(b: Option<Json<ActBody>>) -> ActBody {
    b.map(|Json(b)| b).unwrap_or_default()
}

async fn approve(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    credential: Option<Extension<crate::enterprise_auth::CredentialContext>>,
    Path(id): Path<String>,
    headers: axum::http::HeaderMap,
    found: axum::http::Extensions,
    b: Option<Json<ActBody>>,
) -> Response {
    if id.starts_with(KERNEL_ID_PREFIX) {
        return use_kernel_route(&id);
    }
    let b = body(b);
    let approve = match b.decision.as_deref() {
        None | Some("approve") => true,
        Some("deny") => false,
        _ => return err(StatusCode::BAD_REQUEST, "BAD_DECISION", "decision must be approve or deny"),
    };
    if let Some(r) = id.strip_prefix("approval:").and_then(|aid| expired_hold(&state, &user.user_id, aid)) {
        return r;
    }
    if let Some(r) = id.strip_prefix("email:").and_then(|oid| decided_email(&state, &user.user_id, oid)) {
        return r;
    }
    // A dismissed or snoozed item is still waiting, and its review can be open.
    let it = match find_in(&state, &user.user_id, &id, true) {
        Ok(i) => i,
        Err(r) => return r,
    };
    if it["kind"] == "assigned_task" {
        return err(StatusCode::CONFLICT, "REMINDER_ONLY", "A task reminder can only be cleared or snoozed.");
    }
    // A send is approved only by the signed-in person, whatever mode the kernel runs in.
    if approve && is_send(&it) {
        if let Some(r) = person_missing(&state, &headers, &user, credential.is_some(), &id).await {
            return r;
        }
    }
    // The owner approved what they saw: if it changed since, approve nothing.
    if let Some(h) = b.content_hash.as_deref() {
        if it["contentHash"].as_str() != Some(h) {
            return (StatusCode::CONFLICT, Json(json!({ "error": "changed", "code": "CHANGED", "id": id, "contentHash": it["contentHash"] }))).into_response();
        }
    }
    if it["subkind"] == crate::flow::needs::SUBKIND {
        return crate::flow::needs::answer(&state, &found, &headers, &user, &it, approve).await;
    }
    // "Grant messages access": widened only on the iPhone (D4). Deny closes it from anywhere.
    if it["kind"] == MESSAGES_ACCESS_KIND {
        if approve {
            return (StatusCode::CONFLICT, Json(json!({ "error": "widen_on_phone", "code": "WIDEN_ON_PHONE", "message": "Allow this app on your iPhone, in the Allternit app. That is where you pick the chats it may use.", "id": id }))).into_response();
        }
        if let Err(e) = remember(&state, &user.user_id, &it, "dismissed", None) {
            return err(StatusCode::INTERNAL_SERVER_ERROR, "DB_ERROR", &e.to_string());
        }
        changed_from(&state, &it, "dismiss", b.surface.as_deref());
        return Json(json!({ "id": id, "result": { "state": "denied" } })).into_response();
    }
    // An agent's mail: this route can't show it, so it can't approve it. Deny works from anywhere.
    if let Some(aid) = id.strip_prefix(MAIL_ID_PREFIX) {
        if approve {
            return (StatusCode::CONFLICT, Json(json!({ "error": "review_required", "code": "REVIEW_REQUIRED", "message": "Open the mail in Allternit to read it before you approve it. You can deny it from here.", "id": id }))).into_response();
        }
        return match crate::cowork_routes::decide_from_inbox(&state, &user, credential.clone(), &headers, aid, false).await {
            Ok(v) => {
                changed_from(&state, &it, "approve", b.surface.as_deref());
                Json(json!({ "id": id, "result": v })).into_response()
            }
            Err(r) => r,
        };
    }
    // A held text: the gate first (surface, payload hash, deadline), then the shared decide.
    if it["subkind"] == "text_send" {
        let aid = id.trim_start_matches("approval:");
        let surface = crate::phone_messages::ApprovalSurface::parse(b.surface.as_deref().unwrap_or(""));
        let shown = shown_payload(&b, &it);
        let done = if approve {
            approve_text(&state, &headers, &user, credential.is_some(), aid, surface, shown.unwrap_or("")).await
        } else {
            deny_text(&state, &headers, &user, credential.is_some(), aid, surface).await
        };
        return match done {
            Ok(v) => {
                changed_from(&state, &it, "approve", b.surface.as_deref());
                Json(json!({ "id": id, "result": v })).into_response()
            }
            Err(r) => r,
        };
    }
    // A held Mac device write: the gate (deadline, full review surface, the payloadHash shown),
    // then the reviewed decide. Deny works from any surface and takes the shared path below.
    if approve && it["subkind"] == crate::device_mac_holds::SUBKIND {
        let aid = id.trim_start_matches("approval:");
        if let Err((s, v)) = crate::device_mac_holds::approve_gate(&state.db, &user.user_id, aid, b.surface.as_deref(), shown_payload(&b, &it)) {
            return (s, Json(v)).into_response();
        }
        return match decide_reviewed_text(&state, &headers, &user, credential.is_some(), aid).await {
            Ok(v) => {
                changed_from(&state, &it, "approve", b.surface.as_deref());
                Json(json!({ "id": id, "result": { "state": "approved", "approval": v } })).into_response()
            }
            Err(r) => r,
        };
    }
    // Any other held text or call (a Mac iMessage, an SMS or WhatsApp post, a bot number's text
    // or call, a call on a phone the bot drives): approved only from a full review surface with
    // the hash it showed, then through the reviewed decide (any other approve path answers 409
    // review_required). Deny works from any surface and takes the shared path below.
    if approve && it["kind"] != "email_draft" && it["review"].is_object() {
        let aid = id.trim_start_matches("approval:");
        if let Err(refusal) = crate::send_review::gate(b.surface.as_deref(), b.content_hash.as_deref(), it["contentHash"].as_str().unwrap_or("")) {
            return refusal.into_response_for(&id);
        }
        if let Some(r) = held_blocked(&state, &user.user_id, &it, aid) {
            return r;
        }
        let done = match decide_reviewed_text(&state, &headers, &user, credential.is_some(), aid).await {
            Ok(v) if it["kind"] == "held_send" => finish_held(&state, &user.user_id, &it, aid, b.surface.as_deref(), v).await,
            done => done,
        };
        return match done {
            Ok(v) => {
                changed_from(&state, &it, "approve", b.surface.as_deref());
                Json(json!({ "id": id, "result": v })).into_response()
            }
            Err(r) => r,
        };
    }
    // A flow step can hold several texts, calls and app actions, so the yes is given only on the
    // flow's own review screen, through its own route. Deny works from the list.
    if approve && it["subkind"] == "flow_step" {
        return (StatusCode::CONFLICT, Json(json!({ "error": "review_required", "code": "REVIEW_REQUIRED", "id": id, "message": "Open this workflow approval to review everything in it. If you can't open it, update Allternit." }))).into_response();
    }
    // A phone hold is approved only where the owner sees the screen it is about:
    // never from a notification, a Live Activity, a widget or Siri. Deny is always allowed.
    if approve && it["subkind"] == "phone_action" && matches!(b.surface.as_deref(), Some("notification" | "live_activity" | "widget" | "control" | "intent" | "siri" | "shortcut")) {
        return (StatusCode::CONFLICT, Json(json!({ "error": "review_required", "code": "REVIEW_REQUIRED", "id": id }))).into_response();
    }
    let result: Result<Value, Response> = match it["kind"].as_str().unwrap_or("") {
        "email_draft" => {
            let oid = id.trim_start_matches("email:");
            let thread: Option<String> = state.db.connect().ok().and_then(|c| c.query_row("SELECT thread_id FROM agent_email_outbound WHERE id = ?1 AND user_id = ?2", params![oid, user.user_id], |r| r.get(0)).optional().ok().flatten());
            match thread {
                None => Err(err(StatusCode::NOT_FOUND, "NOT_FOUND", "this email is already handled")),
                Some(t) => {
                    let decision = if approve {
                        crate::agent_email_routes::EmailDecision::Approve { surface: b.surface.as_deref(), content_hash: b.content_hash.as_deref() }
                    } else {
                        crate::agent_email_routes::EmailDecision::Deny
                    };
                    let outcome = crate::agent_email_routes::decide_outbound_for_thread(&state, &t, decision).await;
                    if matches!(outcome, crate::agent_email_routes::EmailDecisionOutcome::Unconfirmed) {
                        // Closed, although the answer is an error: the other devices drop it too.
                        changed_from(&state, &it, "approve", b.surface.as_deref());
                    }
                    match outcome.into_refusal(&id, approve) {
                        None => Ok(json!({ "state": if approve { "sent" } else { "rejected" } })),
                        Some(r) => Err(r),
                    }
                }
            }
        }
        "approval" | "held_send" => {
            let aid = id.trim_start_matches("approval:").to_string();
            if approve && it["kind"] == "held_send" {
                if let Some(r) = held_blocked(&state, &user.user_id, &it, &aid) {
                    return r;
                }
            }
            let decided = decide_gateway(&state, &headers, &user, credential.is_some(), &aid, approve).await;
            // A vendor bot card waiting on this approval follows the inbox's answer.
            if let (Ok(_), Some(rs)) = (&decided, it["runtimeSessionId"].as_str()) {
                if let Err((status, e)) = crate::runtime_session_gateway::approval_settled(&state.db, &user.user_id, rs) {
                    tracing::warn!(runtime_session = %rs, %status, error = %e, "card did not settle after an inbox approval");
                }
            }
            match decided {
                Err(e) => Err(e),
                Ok(v) if approve && it["kind"] == "held_send" => finish_held(&state, &user.user_id, &it, &aid, b.surface.as_deref(), v).await,
                Ok(v) => Ok(v),
            }
        }
        "attention" if id.starts_with("attention:peer_held:") => {
            if !approve {
                return err(StatusCode::BAD_REQUEST, "BAD_DECISION", "dismiss the item to refuse the message");
            }
            deliver_peer_held(&state, &user.user_id, &id).await
        }
        "suggestion" => {
            let tid = id.trim_start_matches("suggestion:").to_string();
            let done = if approve {
                let rt = Arc::new(crate::bot_routing::GizziRouter { db: state.db.clone() });
                crate::bot_suggestions::approve(&state.db, rt, &user.user_id, &tid).await
            } else {
                crate::bot_suggestions::decline(&state.db, &user.user_id, &tid)
            };
            match done {
                Ok(t) => Ok(json!({ "state": if approve { "approved" } else { "declined" }, "thread": t })),
                Err((status, e)) => Err(err(status, "SUGGESTION", &e)),
            }
        }
        "factory_approval" => {
            let aid = id.trim_start_matches("factory:");
            let gate = crate::authority::adapters::gate(&state, &headers, &user, credential.is_some()).await;
            match crate::factory_approvals::resolve(&state, aid, approve, &user.user_id, &gate, crate::factory_approvals::Provenance::app(), None).await {
                Ok(a) => Ok(json!({ "state": a.state, "approval": a.to_json() })),
                Err(e) => Err(e.into_response()),
            }
        }
        "gizzi_permission" => {
            let rid = id.trim_start_matches("permission:");
            crate::cowork_routes::decide_from_inbox(&state, &user, credential.clone(), &headers, rid, approve).await
        }
        READY_KIND => {
            // A staged write is decided as the gateway approval it is; the draft then closes.
            let staged = match it["approvalId"].as_str().filter(|a| !a.is_empty()) {
                Some(aid) => match decide_gateway(&state, &headers, &user, credential.is_some(), aid, approve).await {
                    Ok(v) => Some(v),
                    Err(r) => return r,
                },
                None => None,
            };
            let rid = id.trim_start_matches(READY_ID_PREFIX);
            match close_ready(&state, &user.user_id, rid, if approve { "approved" } else { "denied" }) {
                Ok(true) => {
                    // The staged write's one-line result: clients show it as the card's answer line.
                    let line = staged
                        .as_ref()
                        .and_then(|v| v["run"].get("answerLine"))
                        .cloned();
                    let decided = if approve { "approved" } else { "denied" };
                    // An outside client's `runtime_start` request starts its session now
                    // (once); a denied one stays denied and starts nothing.
                    let runtime_start = if approve {
                        crate::mcp_runtimes::start_approved(&state, &user.user_id, rid).await
                    } else {
                        None
                    };
                    Ok(json!({ "state": decided, "approval": staged, "answerLine": line, "runtimeStart": runtime_start }))
                }
                Ok(false) => Err(err(StatusCode::NOT_FOUND, "NOT_FOUND", "this item is already resolved")),
                Err(e) => Err(err(StatusCode::INTERNAL_SERVER_ERROR, "DB_ERROR", &e.to_string())),
            }
        }
        _ => Err(err(StatusCode::BAD_REQUEST, "NOT_APPROVABLE", "open this item to deal with it, or dismiss it")),
    };
    match result {
        Ok(v) => {
            changed_from(&state, &it, "approve", b.surface.as_deref());
            Json(json!({ "id": id, "result": v })).into_response()
        }
        Err(r) => r,
    }
}

/// Approve or deny a pending gateway approval as the signed-in person (the `approval`,
/// `held_send` and staged `ready_action` paths share it).
async fn decide_gateway(
    state: &Arc<AppState>,
    headers: &axum::http::HeaderMap,
    user: &AuthUser,
    api_credential: bool,
    approval_id: &str,
    approve: bool,
) -> Result<Value, Response> {
    let gate = crate::gateway_runner::gate_for(state, headers, user, api_credential, approval_id, approve).await?;
    // A write the ready scan staged runs now, once, inside the shared decide function
    // (`respond_approval_and_run`); deny runs nothing.
    crate::gateway_runner::respond_approval_and_run(
        state,
        &user.user_id,
        approval_id,
        if approve { "approve" } else { "deny" },
        ("user", &user.user_id),
        &gate,
    )
    .await
    .map_err(|e| e.into_response())
}

/// Does approving this item send something in the person's name (an email, a text, a call, a post
/// on any channel) or write to their Mac?
fn is_send(it: &Value) -> bool {
    matches!(it["kind"].as_str(), Some("email_draft" | "held_send"))
        || it["review"].is_object()
        || it["subkind"] == "text_send"
        || it["subkind"] == crate::device_mac_holds::SUBKIND
}

/// 403 `PERSON_REQUIRED` unless this request carries the signed-in person's own proof
/// (`Gate::Person`: no machine marker, and `subscription_routes::person_proof` passed). The same in
/// every kernel mode: an agent can hold the account's token, and it never approves its own send.
pub(crate) async fn person_missing(state: &Arc<AppState>, headers: &axum::http::HeaderMap, user: &AuthUser, api_credential: bool, id: &str) -> Option<Response> {
    let gate = crate::authority::adapters::gate(state, headers, user, api_credential).await;
    (gate != crate::authority::adapters::Gate::Person).then(|| crate::send_review::person_required(id))
}

/// 409 for an email that was decided before ([`crate::send_review::already_decided`]). `None` while
/// it waits, and for an id that is not the owner's.
fn decided_email(state: &AppState, owner: &str, outbound_id: &str) -> Option<Response> {
    let status = state.db.connect().and_then(|c| crate::agent_email_routes::email_status(&c, owner, outbound_id)).ok().flatten()?;
    (status != "pending_approval").then(|| crate::send_review::already_decided(&format!("email:{outbound_id}"), &status))
}

/// The `payloadHash` a review screen showed for a phone text or a Mac device write: the one
/// sent, or the item's own when the caller sent its `contentHash` (already matched), which
/// covers it.
fn shown_payload<'a>(b: &'a ActBody, it: &'a Value) -> Option<&'a str> {
    b.payload_hash.as_deref().or_else(|| b.content_hash.as_ref().and(it["payloadHash"].as_str()))
}

/// [`decide_gateway`] for an approve of a held text the caller already checked (the text gate,
/// or `send_review::gate`): the only approve path `gateway_runner` accepts for a text.
async fn decide_reviewed_text(state: &Arc<AppState>, headers: &axum::http::HeaderMap, user: &AuthUser, api_credential: bool, approval_id: &str) -> Result<Value, Response> {
    let gate = crate::authority::adapters::gate(state, headers, user, api_credential).await;
    let tx = crate::gateway_runner::transport(state);
    crate::gateway_runner::respond_reviewed_text(&state.db, tx.as_ref(), &user.user_id, approval_id, ("user", &user.user_id), &gate).await.map_err(|e| e.into_response())
}

/// 409 `expired` when this approval row is `expired`, or still `pending` past its
/// `expires_at` (the sweep runs now and closes it). `None` = not expired.
fn expired_hold(state: &AppState, owner: &str, approval_id: &str) -> Option<Response> {
    let conn = state.db.connect().ok()?;
    let (st, expires_at): (String, Option<String>) = conn
        .query_row("SELECT state, expires_at FROM gateway_approvals WHERE id = ?1 AND owner = ?2", params![approval_id, owner], |r| Ok((r.get(0)?, r.get(1)?)))
        .optional()
        .ok()
        .flatten()?;
    drop(conn);
    let now = Utc::now();
    let past = expires_at.as_deref().and_then(parse_ts).is_some_and(|t| t <= now);
    match st.as_str() {
        "expired" => {}
        "pending" if past => {
            if let Err(e) = crate::phone_messages::expire_due(&state.db, now) {
                return Some(err(StatusCode::INTERNAL_SERVER_ERROR, "DB_ERROR", &e.message));
            }
        }
        _ => return None,
    }
    Some((StatusCode::CONFLICT, Json(json!({ "error": "expired", "code": "EXPIRED", "message": "This hold expired. Ask again if it is still needed.", "id": format!("approval:{approval_id}") }))).into_response())
}

/// A text gate refusal as the inbox answers it: `{"error": "<code>", "code": "<CODE>", "message"}`.
fn text_err(e: &crate::phone_messages::ToolError, approval_id: &str) -> Response {
    (e.status(), Json(json!({ "error": e.code, "code": e.code.to_uppercase(), "message": e.message, "id": format!("approval:{approval_id}") }))).into_response()
}

/// Approve a held text: [`crate::phone_messages::text_approval_gate`] (person, full review
/// surface, the payload hash shown, before the deadline), then the shared decide (kernel
/// receipt and token; the row is never written here), then the job is queued.
async fn approve_text(
    state: &Arc<AppState>,
    headers: &axum::http::HeaderMap,
    user: &AuthUser,
    api_credential: bool,
    approval_id: &str,
    surface: crate::phone_messages::ApprovalSurface,
    payload_hash: &str,
) -> Result<Value, Response> {
    use crate::phone_messages as pm;
    let refused = {
        let mut conn = state.db.connect().map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, "DB_ERROR", &e.to_string()))?;
        let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate).map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, "DB_ERROR", &e.to_string()))?;
        let input = pm::ApprovalInput { surface, via: pm::ApprovalVia::Person, payload_hash, actor: &user.user_id };
        match pm::text_approval_gate(&tx, &user.user_id, approval_id, &input, Utc::now()) {
            Ok(_) => None,
            Err(e) => {
                // The gate marked the job and hold expired: keep that write.
                if e.code == "expired" && tx.commit().is_ok() {
                    pm::expiry_changed();
                }
                Some(e)
            }
        }
    };
    if let Some(e) = refused {
        if e.code == "expired" {
            pm::closed_by_expiry(&state.db, &[approval_id.to_string()]);
        }
        return Err(text_err(&e, approval_id));
    }
    let approval = decide_reviewed_text(state, headers, user, api_credential, approval_id).await?;
    match pm::finish_approved(&state.db, &user.user_id, approval_id, surface, Utc::now()) {
        Ok(job) => {
            // Send now if the app is open, else a content-free "ready to send" nudge; the job
            // also goes out when the app next reports Messages on (`phone_messages::phone_ready`).
            pm::after_approved(&state.db, &user.user_id, &job);
            Ok(json!({ "state": "approved", "job": job.to_json(), "approval": approval }))
        }
        Err(e) => {
            if e.code == "expired" {
                pm::expiry_changed();
                pm::closed_by_expiry(&state.db, &[approval_id.to_string()]);
            }
            Err(text_err(&e, approval_id))
        }
    }
}

/// Deny a held text, from any surface: the shared decide, then the job is cancelled.
async fn deny_text(
    state: &Arc<AppState>,
    headers: &axum::http::HeaderMap,
    user: &AuthUser,
    api_credential: bool,
    approval_id: &str,
    surface: crate::phone_messages::ApprovalSurface,
) -> Result<Value, Response> {
    let approval = decide_gateway(state, headers, user, api_credential, approval_id, false).await?;
    let job = crate::phone_messages::finish_denied(&state.db, &user.user_id, approval_id, surface, Utc::now()).map_err(|e| text_err(&e, approval_id))?;
    Ok(json!({ "state": "denied", "job": job.to_json(), "approval": approval }))
}

/// Approve a `peer_held` item: the held A2A message goes to the bot as a stranger-trust turn
/// (fenced like any outside text), then the item is resolved.
async fn deliver_peer_held(state: &Arc<AppState>, owner: &str, inbox_id: &str) -> Result<Value, Response> {
    let aid = inbox_id.trim_start_matches("attention:");
    let row: Option<(Option<String>, String)> = state.db.connect().ok().and_then(|c| {
        c.query_row("SELECT bot_id, detail_json FROM attention_items WHERE id = ?1 AND owner = ?2 AND resolved_at IS NULL", params![aid, owner], |r| Ok((r.get(0)?, r.get(1)?))).optional().ok().flatten()
    });
    let Some((Some(bot), detail)) = row else { return Err(err(StatusCode::NOT_FOUND, "NOT_FOUND", "this message is already handled")) };
    let d: Value = serde_json::from_str(&detail).unwrap_or(Value::Null);
    let (peer, text, mid) = (d["peer"].as_str().unwrap_or("a2a-peer").to_string(), d["text"].as_str().unwrap_or_default().to_string(), d["messageId"].as_str().unwrap_or_default().to_string());
    let r = crate::aai_facade::send(
        state,
        owner,
        crate::aai_facade::SendIn {
            bot_id: &bot,
            thread_id: None,
            text: &text,
            correlation_id: None,
            consequential: false,
            allternit_approval_id: None,
            via: "a2a",
            traceparent: None,
            idempotency_key: Some(crate::netops::hops::derive_key(&["a2a", &bot, &peer, &mid])),
            from_kind: "stranger",
            from_id: &peer,
        },
    )
    .await;
    match r {
        Ok(v) => {
            if let Ok(c) = state.db.connect() {
                crate::netops::alerts::resolve(&c, owner, aid, "approved");
            }
            Ok(json!({ "state": "delivered", "threadId": v["threadId"] }))
        }
        Err(e) => Err(err(StatusCode::BAD_GATEWAY, &e.code, &e.message)),
    }
}

/// A held channel post, ready to go out: its thread, the thread's channel and the message.
type HeldPost = (String, Arc<dyn crate::channel_gateway::ChannelTransport>, crate::channel_gateway::SendReq);

/// The post an approval holds, or why it can't go out as a `send` block (`state`, `reason`, and a
/// sentence in `error` when there is one). `unconfirmed`: not a channel post, so its own sender ran.
fn held_post(state: &Arc<AppState>, owner: &str, approval_id: &str) -> Result<HeldPost, Value> {
    let not_sent = |reason: &str, error: Option<&str>| json!({ "state": "not_sent", "reason": reason, "error": error });
    let row: Option<(String, String, Option<String>, String)> = state.db.connect().ok().and_then(|c| {
        c.query_row("SELECT action, thread_id, correlation_id, detail_json FROM gateway_approvals WHERE id = ?1 AND owner = ?2", params![approval_id, owner], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))).optional().ok().flatten()
    });
    let Some((action, thread, corr, detail)) = row else { return Err(not_sent("unknown", None)) };
    if !action.starts_with("post to ") {
        return Err(json!({ "state": "unconfirmed" }));
    }
    let detail = serde_json::from_str::<Value>(&detail).unwrap_or(Value::Null);
    let text = detail["text"].as_str().unwrap_or_default().to_string();
    let Some(binding) = crate::channel_gateway::binding_for_thread(&state.db, owner, &thread) else {
        return Err(not_sent("no_binding", Some("This conversation is not connected to a channel any more")));
    };
    // The thread now talks to someone else: what was approved named the old recipient.
    if detail["channel"].is_string() && detail["channel"] != json!(binding.channel) {
        return Err(not_sent("recipient_changed", Some("This conversation was connected to someone else after the message was held")));
    }
    let Some(tx) = crate::channel_transports::transport_for(state, &binding) else { return Err(not_sent("channel_offline", None)) };
    let req = crate::channel_gateway::SendReq { text, posting_identity_id: None, correlation_id: corr, consequential: Some(true), allternit_approval_id: Some(approval_id.to_string()), files: vec![], calling_session: None, approved_effect: None };
    Ok((thread, tx, req))
}

/// 502 `SEND_FAILED`, checked before anything is decided, when a held channel post could not go
/// out right now: the item stays for another try.
fn held_blocked(state: &Arc<AppState>, owner: &str, it: &Value, approval_id: &str) -> Option<Response> {
    let send = held_post(state, owner, approval_id).err().filter(|s| s["state"] == "not_sent")?;
    Some(held_refusal(it, true, &send))
}

/// Post a held channel message now that its approval is granted, as a `send` block. The same
/// correlation id and the approval id go back through `channel_gateway::send`, so it is posted
/// once and the approval is consumed.
async fn send_held(state: &Arc<AppState>, owner: &str, approval_id: &str) -> Value {
    use crate::channel_gateway::SendOutcome as Out;
    let (thread, tx, req) = match held_post(state, owner, approval_id) {
        Ok(post) => post,
        Err(send) => return send,
    };
    let not_sent = |reason: &str, error: Option<String>| json!({ "state": "not_sent", "reason": reason, "error": error });
    match crate::channel_gateway::send(&state.db, tx.as_ref(), owner, &thread, &req).await {
        Ok(Out::Sent { .. }) => json!({ "state": "sent" }),
        Ok(Out::Unconfirmed { .. }) => json!({ "state": "unconfirmed" }),
        // An earlier send under the same correlation id: what became of that one.
        Ok(Out::Replay { state, .. }) => match state.as_str() {
            "confirmed" => json!({ "state": "sent" }),
            "failed" => not_sent("rejected", None),
            _ => json!({ "state": "unconfirmed" }),
        },
        Ok(Out::Rejected(m)) => not_sent("rejected", Some(m)),
        Ok(Out::RateLimited { retry_after_secs, .. }) => json!({ "state": "not_sent", "reason": "rate_limited", "retryAfterSecs": retry_after_secs }),
        Ok(Out::Denied(m)) => not_sent("rejected", Some(m)),
        Ok(Out::ReadOnly) => not_sent("rejected", Some("This conversation is read-only".into())),
        Ok(Out::NoBinding) => not_sent("no_binding", Some("This conversation is not connected to a channel any more".into())),
        Ok(Out::ApprovalRequired { .. }) => not_sent("error", None),
        Err(e) => not_sent("error", Some(e)),
    }
}

/// How the send behind a just approved `held_send` went. `Ok` only when it went out; else 502 with
/// the item closed (the approval is spent), so the other devices drop it as well. A held iMessage
/// already ran its send inside the decide (`approval.send`).
async fn finish_held(state: &Arc<AppState>, owner: &str, it: &Value, approval_id: &str, surface: Option<&str>, approval: Value) -> Result<Value, Response> {
    let send = match approval.get("send") {
        Some(sent) => send_block(sent),
        None => send_held(state, owner, approval_id).await,
    };
    if send["state"] == "sent" {
        return Ok(json!({ "state": "approved", "send": send, "approval": approval }));
    }
    changed_from(state, it, "approve", surface);
    Err(held_refusal(it, false, &send))
}

/// `messages_mac::send_approved`'s answer as a `send` block: `sent`, `not_sent` with the old state
/// as its `reason`, or `unconfirmed`. A hold whose send already ran is not known to have failed.
fn send_block(sent: &Value) -> Value {
    match sent["state"].as_str().unwrap_or("unknown") {
        "sent" => json!({ "state": "sent" }),
        "unconfirmed" | "already_sent" => json!({ "state": "unconfirmed" }),
        reason => json!({ "state": "not_sent", "reason": reason, "error": sent["error"] }),
    }
}

/// 502 for a held send that did not go out, or may have. `waiting`: nothing was decided.
fn held_refusal(it: &Value, waiting: bool, send: &Value) -> Response {
    let id = it["id"].as_str().unwrap_or("");
    if send["state"] == "unconfirmed" {
        return crate::send_review::send_unconfirmed(id);
    }
    let channel = match it["source"].as_str().unwrap_or("") {
        "" => "The channel".to_string(),
        "imessage" => "iMessage".to_string(),
        "sms" => "SMS".to_string(),
        "whatsapp" | "whatsapp-personal" => "WhatsApp".to_string(),
        p => p[..1].to_uppercase() + &p[1..],
    };
    let why = match (send["reason"].as_str(), send["error"].as_str()) {
        (Some("channel_offline"), _) => format!("{channel} is offline"),
        (Some("rate_limited"), _) => format!("{channel} is limiting messages right now"),
        (Some("expired"), _) => "This hold expired".to_string(),
        (_, Some(e)) if !e.trim().is_empty() => e.trim().trim_end_matches('.').to_string(),
        _ => format!("{channel} did not take it"),
    };
    let next = if waiting { "It is still waiting for you." } else { "Ask the bot to send it again." };
    crate::send_review::send_failed(id, &format!("Not sent. {why}. {next}"), waiting, send.clone())
}

async fn dismiss(State(state): State<Arc<AppState>>, Extension(user): Extension<AuthUser>, Path(id): Path<String>) -> Response {
    if id.starts_with(KERNEL_ID_PREFIX) {
        return use_kernel_route(&id);
    }
    let it = match find(&state, &user.user_id, &id) {
        Ok(i) => i,
        Err(r) => return r,
    };
    // A problem is closed for good (and told to the other devices) instead of hidden.
    if let Some(attention_id) = id.strip_prefix("attention:") {
        if let Ok(conn) = state.db.connect() {
            crate::netops::alerts::resolve(&conn, &user.user_id, attention_id, "dismissed");
        }
        changed(&state, &it, "dismiss");
        return Json(json!({ "id": id, "state": "dismissed" })).into_response();
    }
    if let Some(rid) = id.strip_prefix(READY_ID_PREFIX) {
        if let Err(e) = close_ready(&state, &user.user_id, rid, "dismissed") {
            return err(StatusCode::INTERNAL_SERVER_ERROR, "DB_ERROR", &e.to_string());
        }
    }
    if let Err(e) = remember(&state, &user.user_id, &it, "dismissed", None) {
        return err(StatusCode::INTERNAL_SERVER_ERROR, "DB_ERROR", &e.to_string());
    }
    changed(&state, &it, "dismiss");
    Json(json!({ "id": id, "state": "dismissed" })).into_response()
}

async fn snooze(State(state): State<Arc<AppState>>, Extension(user): Extension<AuthUser>, Path(id): Path<String>, b: Option<Json<ActBody>>) -> Response {
    let minutes = body(b).minutes.unwrap_or(60).clamp(1, 60 * 24 * 14);
    let it = match find(&state, &user.user_id, &id) {
        Ok(i) => i,
        Err(r) => return r,
    };
    let until = (Utc::now() + Duration::minutes(minutes)).to_rfc3339();
    if let Err(e) = remember(&state, &user.user_id, &it, "snoozed", Some(until.clone())) {
        return err(StatusCode::INTERNAL_SERVER_ERROR, "DB_ERROR", &e.to_string());
    }
    changed(&state, &it, "snooze");
    Json(json!({ "id": id, "state": "snoozed", "until": until })).into_response()
}

/// A Ready for you draft, as the ready scan (step 13) writes it.
#[derive(Debug, Clone, Copy, Default)]
pub struct ReadyDraft<'a> {
    pub bot_id: Option<&'a str>,
    pub title: &'a str,
    /// What the draft would do, in plain words.
    pub body: &'a str,
    /// The connected app or channel it came from (the item's `source`).
    pub source: &'a str,
    pub thread_id: Option<&'a str>,
    pub person: Option<&'a str>,
    /// Answer envelope v1 JSON; refused unless `answer_contract::validate` accepts it.
    pub card: Option<&'a str>,
    /// A pending gateway approval that stages the draft's write; approving the item decides it.
    pub approval_id: Option<&'a str>,
}

/// Store a `ready_action` row and give it the owner's next `readySeq`: one past both the
/// highest seq ever given and the seen marker, so a new draft always shows. Answers `(id, seq)`;
/// the inbox id is `ready:<id>`.
pub fn insert_ready_action(
    conn: &Connection,
    owner: &str,
    d: &ReadyDraft,
) -> Result<(String, i64), String> {
    let card = d.card.map(crate::answer_contract::validate).transpose()?;
    let id = uuid::Uuid::new_v4().simple().to_string();
    let meta = json!({ "source": d.source, "threadId": d.thread_id, "person": d.person, "card": card, "approvalId": d.approval_id });
    let now = Utc::now().to_rfc3339();
    // One statement, so two writers cannot take the same seq.
    let sql = format!(
        "INSERT INTO inbox_items (id, user_id, agent_id, type, title, body, severity, status, metadata, created_at, updated_at)
         SELECT ?1, ?2, ?3, ?4, ?5, ?6, 'info', 'unread', json_set(?7, '$.readySeq', {}), ?8, ?8",
        next_ready_seq_sql("?2")
    );
    conn.execute(
        &sql,
        params![
            id,
            owner,
            d.bot_id,
            READY_KIND,
            d.title,
            d.body,
            meta.to_string(),
            now
        ],
    )
    .map_err(|e| e.to_string())?;
    let seq: i64 = conn
        .query_row("SELECT CAST(json_extract(metadata, '$.readySeq') AS INTEGER) FROM inbox_items WHERE id = ?1", params![id], |r| r.get(0))
        .map_err(|e| e.to_string())?;
    Ok((id, seq))
}

/// The owner's seen marker (0 before the first skip or all-answered).
pub fn ready_seen_seq(conn: &Connection, owner: &str) -> rusqlite::Result<i64> {
    Ok(conn
        .query_row(
            "SELECT seen_seq FROM inbox_ready_seen WHERE owner = ?1",
            params![owner],
            |r| r.get(0),
        )
        .optional()?
        .unwrap_or(0))
}

/// Move the seen marker forward to `seq` (never back, never past the highest seq given by
/// either counter: `ready_action` rows or the v2 ledger). Answers the stored marker.
pub fn mark_ready_seen(conn: &Connection, owner: &str, seq: i64) -> rusqlite::Result<i64> {
    let newest: i64 = conn.query_row(
        &format!("SELECT {}", highest_ready_seq_sql("?1")),
        params![owner],
        |r| r.get(0),
    )?;
    conn.execute(
        "INSERT INTO inbox_ready_seen (owner, seen_seq, updated_at) VALUES (?1, ?2, ?3)
         ON CONFLICT(owner) DO UPDATE SET seen_seq = MAX(inbox_ready_seen.seen_seq, excluded.seen_seq), updated_at = excluded.updated_at",
        params![owner, seq.min(newest).max(0), Utc::now().to_rfc3339()],
    )?;
    ready_seen_seq(conn, owner)
}

/// The counts for `items` (already the owner's open inbox) against the seen marker.
pub fn ready_counts(
    conn: &Connection,
    owner: &str,
    items: &[Value],
) -> rusqlite::Result<ReadyCounts> {
    let ready: Vec<&Value> = items.iter().filter(|i| i["kind"] == READY_KIND).collect();
    Ok(ReadyCounts {
        count: ready.len() as u32,
        newest_seq: ready
            .iter()
            .filter_map(|i| i["readySeq"].as_i64())
            .max()
            .unwrap_or(0),
        seen_seq: ready_seen_seq(conn, owner)?,
    })
}

/// `GET /inbox?scope=ready`: the open `ready_action` items from `all` (the owner's
/// [`collect`] output) and `ready {count, newestSeq, seenSeq}` (`ReadyInboxResponse`).
pub fn ready_response(conn: &Connection, owner: &str, all: Vec<Value>) -> rusqlite::Result<Value> {
    let items: Vec<Value> = all
        .into_iter()
        .filter(|i| i["kind"] == READY_KIND)
        .collect();
    let ready = ready_counts(conn, owner, &items)?;
    Ok(json!({ "items": items, "ready": ready }))
}

/// The kinds `GET /inbox?scope=ready&v=2` carries (Eoj's O4 defaults, 2026-12-03).
pub const READY_V2_KINDS: &[&str] = &[
    "ready_action",
    "email_draft",
    "approval",
    "held_send",
    "suggestion",
    "factory_approval",
    "gizzi_permission",
    "kernel_approval",
    "thread",
];

/// The `inbox_ready_seq` row that keeps the owner's highest ledger seq, so pruning closed
/// items never lets a seq be given twice. No inbox id has this shape.
const READY_SEQ_HIGH: &str = "#high";

/// How a Ready card answers an item of `kind` in place: `approve` (the approve route, with
/// `contentHash`), `reply` (a bot thread question), `resolve` (the kernel route) or `open`.
pub fn ready_answer(kind: &str) -> &'static str {
    match kind {
        "ready_action" | "email_draft" | "approval" | "held_send" | "suggestion"
        | "factory_approval" | "gizzi_permission" => "approve",
        "thread" => "reply",
        "kernel_approval" => "resolve",
        _ => "open",
    }
}

/// The highest seq either counter gave `owner` (`ready_action` rows and the v2 ledger), as
/// one SQL expression; `owner` is a placeholder such as `?1`.
fn highest_ready_seq_sql(owner: &str) -> String {
    format!(
        "MAX(COALESCE((SELECT MAX(CAST(json_extract(x.metadata, '$.readySeq') AS INTEGER)) FROM inbox_items x
                       WHERE x.user_id = {owner} AND x.type = '{READY_KIND}'), 0),
             COALESCE((SELECT MAX(q.seq) FROM inbox_ready_seq q WHERE q.owner = {owner}), 0))"
    )
}

/// The owner's next ready seq as one SQL expression: one past the highest seq of both
/// counters and the seen marker. The only rule that hands out seqs: `insert_ready_action`
/// and the v2 ledger both embed it in their insert, so a new item always shows.
fn next_ready_seq_sql(owner: &str) -> String {
    format!(
        "1 + MAX({}, COALESCE((SELECT s.seen_seq FROM inbox_ready_seen s WHERE s.owner = {owner}), 0))",
        highest_ready_seq_sql(owner)
    )
}

/// The seq the owner's next new Ready item would get (see [`next_ready_seq_sql`]).
pub fn next_ready_seq(conn: &Connection, owner: &str) -> rusqlite::Result<i64> {
    conn.query_row(
        &format!("SELECT {}", next_ready_seq_sql("?1")),
        params![owner],
        |r| r.get(0),
    )
}

/// Give every open item in `items` its ledger seq (`readySeq`). An item gets the owner's next
/// seq the first time it is seen open; rows of items no longer open are pruned, so an item
/// that opens again gets a higher seq. `ready_action` items keep the seq stored on their row.
fn assign_ready_seqs(conn: &Connection, owner: &str, items: &mut [Value]) -> rusqlite::Result<()> {
    let open: Vec<String> = items
        .iter()
        .filter(|i| i["kind"] != READY_KIND)
        .filter_map(|i| i["id"].as_str().map(str::to_string))
        .collect();
    // Fast path for polling clients: when every open item already has its seq and no stored
    // row belongs to a closed item, nothing changes, so read only and take no write lock.
    {
        let stored: std::collections::HashMap<String, i64> = {
            let mut st =
                conn.prepare("SELECT item_id, seq FROM inbox_ready_seq WHERE owner = ?1")?;
            let rows = st.query_map(params![owner], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))
            })?;
            rows.collect::<rusqlite::Result<_>>()?
        };
        let all_assigned = open.iter().all(|id| stored.contains_key(id));
        let none_closed = stored
            .keys()
            .all(|id| id == READY_SEQ_HIGH || open.contains(id));
        if all_assigned && none_closed {
            for it in items.iter_mut().filter(|i| i["kind"] != READY_KIND) {
                if let Some(seq) = it["id"].as_str().and_then(|id| stored.get(id)) {
                    it["readySeq"] = json!(seq);
                }
            }
            return Ok(());
        }
    }
    let tx = rusqlite::Transaction::new_unchecked(conn, rusqlite::TransactionBehavior::Immediate)?;
    let now = Utc::now().to_rfc3339();
    {
        // Oldest first (collect() sorts newest first), so later items get higher seqs.
        let mut add = tx.prepare(&format!(
            "INSERT OR IGNORE INTO inbox_ready_seq (owner, item_id, seq, created_at) SELECT ?1, ?2, {}, ?3",
            next_ready_seq_sql("?1")
        ))?;
        for id in open.iter().rev() {
            add.execute(params![owner, id, now])?;
        }
    }
    tx.execute(
        "INSERT INTO inbox_ready_seq (owner, item_id, seq, created_at)
         SELECT ?1, ?2, COALESCE(MAX(seq), 0), ?3 FROM inbox_ready_seq WHERE owner = ?1
         ON CONFLICT(owner, item_id) DO UPDATE SET seq = MAX(inbox_ready_seq.seq, excluded.seq)",
        params![owner, READY_SEQ_HIGH, now],
    )?;
    let seqs = {
        let mut st = tx.prepare("SELECT item_id, seq FROM inbox_ready_seq WHERE owner = ?1")?;
        let rows = st.query_map(params![owner], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))
        })?;
        rows.collect::<rusqlite::Result<std::collections::HashMap<String, i64>>>()?
    };
    {
        let mut prune =
            tx.prepare("DELETE FROM inbox_ready_seq WHERE owner = ?1 AND item_id = ?2")?;
        for id in seqs.keys() {
            if id != READY_SEQ_HIGH && !open.contains(id) {
                prune.execute(params![owner, id])?;
            }
        }
    }
    tx.commit()?;
    for it in items.iter_mut().filter(|i| i["kind"] != READY_KIND) {
        if let Some(seq) = it["id"].as_str().and_then(|id| seqs.get(id)) {
            it["readySeq"] = json!(seq);
        }
    }
    Ok(())
}

/// `GET /inbox?scope=ready&v=2`: every open item of [`READY_V2_KINDS`] from `all` (the
/// owner's [`collect`] output), each with `ready: true`, `readySeq` and `readyAnswer`, the
/// counts over all of them against the seen marker, and the `kinds` it covers.
pub fn ready_response_v2(
    conn: &Connection,
    owner: &str,
    all: Vec<Value>,
) -> rusqlite::Result<Value> {
    let mut items: Vec<Value> = all
        .into_iter()
        .filter(|i| {
            i["kind"]
                .as_str()
                .is_some_and(|k| READY_V2_KINDS.contains(&k))
        })
        .collect();
    assign_ready_seqs(conn, owner, &mut items)?;
    for it in items.iter_mut() {
        let answer = ready_answer(it["kind"].as_str().unwrap_or(""));
        it["ready"] = json!(true);
        it["readyAnswer"] = json!(answer);
    }
    let ready = ReadyCounts {
        count: items.len() as u32,
        newest_seq: items
            .iter()
            .filter_map(|i| i["readySeq"].as_i64())
            .max()
            .unwrap_or(0),
        seen_seq: ready_seen_seq(conn, owner)?,
    };
    Ok(json!({ "items": items, "ready": ready, "kinds": READY_V2_KINDS }))
}

/// Close an open ready draft (`approved`, `denied` or `dismissed`). False when it was already closed.
/// A dismissed draft with a staged write stops hiding that approval, so the write is never left
/// pending out of sight.
fn close_ready(
    state: &AppState,
    owner: &str,
    row_id: &str,
    status: &str,
) -> rusqlite::Result<bool> {
    let conn = state.db.connect()?;
    let n = conn.execute(
        "UPDATE inbox_items SET status = ?1, updated_at = ?2 WHERE id = ?3 AND user_id = ?4 AND type = ?5 AND status = 'unread'",
        params![status, Utc::now().to_rfc3339(), row_id, owner, READY_KIND],
    )?;
    Ok(n > 0)
}

/// `POST /inbox/ready/seen {seq}`: skip and all-answered both send the newest seq shown.
async fn ready_seen(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    Json(b): Json<ReadySeenRequest>,
) -> Response {
    let seen = state
        .db
        .connect()
        .and_then(|c| mark_ready_seen(&c, &user.user_id, b.seq));
    match seen {
        Ok(seen) => Json(json!({ "seenSeq": seen })).into_response(),
        Err(e) => err(
            StatusCode::INTERNAL_SERVER_ERROR,
            "DB_ERROR",
            &e.to_string(),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{body::Body, http::Request};
    use tower::ServiceExt;

    async fn setup() -> Arc<AppState> {
        let dir = std::env::temp_dir().join(format!("allternit-inbox-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let state = crate::test_helpers::app_state(&dir).await;
        let c = state.db.connect().unwrap();
        for (id, u, n) in [("bot-a", "user-a", "Ledger"), ("bot-b", "user-b", "Other")] {
            c.execute("INSERT INTO agents (id, user_id, name, model, provider, is_bot, config) VALUES (?1, ?2, ?3, 'm', 'p', 1, '{}')", params![id, u, n]).unwrap();
        }
        state
    }

    fn user(id: &str) -> AuthUser {
        AuthUser { user_id: id.into(), email: None, name: None, avatar_url: None, tenant_id: None, organization_id: None, organization_role: None, organization_slug: None }
    }

    fn ago(min: i64) -> String {
        (Utc::now() - Duration::minutes(min)).to_rfc3339()
    }

    fn thread(c: &Connection, id: &str, bot: &str, user: &str, status: &str, line: &str) {
        let t = ago(1);
        c.execute("INSERT INTO bot_threads (id, user_id, bot_id, title, status, status_line, last_activity_at, created_at, updated_at) VALUES (?1,?2,?3,?4,?5,?6,?7,?7,?7)", params![id, user, bot, format!("Thread {id}"), status, line, t]).unwrap();
    }

    fn ev(c: &Connection, bot: &str, seq: i64, thread: &str, ty: &str, payload: Value, at: &str) {
        c.execute(
            "INSERT INTO bot_events (id, bot_id, seq, event_type, actor_type, actor_id, payload, occurred_at, thread_id) VALUES (?1, ?2, ?3, ?4, 'user', 'x', ?5, ?6, ?7)",
            params![format!("e{bot}{seq}"), bot, seq, ty, payload.to_string(), at, thread],
        )
        .unwrap();
    }

    async fn call(app: &Router, user_id: &str, path: &str, body: Value) -> (StatusCode, Value) {
        let resp = app
            .clone()
            .oneshot(Request::builder().method("POST").uri(path).header("content-type", "application/json").extension(user(user_id)).body(Body::from(body.to_string())).unwrap())
            .await
            .unwrap();
        let status = resp.status();
        let bytes = axum::body::to_bytes(resp.into_body(), 1 << 20).await.unwrap();
        (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
    }

    fn kinds(items: &[Value]) -> Vec<String> {
        let mut k: Vec<String> = items.iter().map(|i| i["kind"].as_str().unwrap().to_string()).collect();
        k.sort();
        k
    }

    #[tokio::test]
    async fn collects_every_source_scoped_to_the_owner() {
        let st = setup().await;
        let c = st.db.connect().unwrap();
        thread(&c, "t-wait", "bot-a", "user-a", "needs_you", "pick a date");
        thread(&c, "t-appr", "bot-a", "user-a", "needs_you", "Approval needed");
        thread(&c, "t-msg", "bot-a", "user-a", "idle", "");
        thread(&c, "t-other", "bot-b", "user-b", "needs_you", "not yours");
        c.execute("INSERT INTO gateway_approvals (id, owner, thread_id, bot_id, authority, action, detail_json, state, created_at) VALUES ('ap1','user-a','t-appr','bot-a','allternit','run shell','{}','pending',?1)", params![ago(5)]).unwrap();
        c.execute("INSERT INTO agent_email_outbound (id, agent_id, user_id, thread_id, idempotency_key, to_address, subject, status) VALUES ('o1','bot-a','user-a','mail:email-out-o1','k1','sam@example.com','Quote','pending_approval')", []).unwrap();
        ev(&c, "bot-a", 1, "t-msg", "call.ended", json!({ "reason": "no_answer", "from": "+15550001" }), &ago(10));
        ev(&c, "bot-a", 2, "t-msg", "call.ended", json!({ "reason": "hangup" }), &ago(10));
        ev(&c, "bot-a", 3, "t-msg", "channel.message.received", json!({ "text": "are you there?", "from": "Sam", "provider": "telegram" }), &ago(45));
        ev(&c, "bot-b", 1, "t-other", "channel.message.received", json!({ "text": "x" }), &ago(45));
        c.execute("INSERT INTO vendor_tickets (owner, id, n, vendor_bot_id, thread_id, instructions, status, deadline_at, created_at, updated_at) VALUES ('user-a','T-1',1,'bot-a','t-msg','do it','done','x',?1,?1)", params![ago(20)]).unwrap();
        c.execute("INSERT INTO inbox_items (id, user_id, agent_id, type, title, body, severity, status, metadata, created_at) VALUES ('d1','user-a','bot-a','autonomy.draft','Ada drafted a text for Sam','Draft only on this channel\n\nOn my way','info','unread',?1,?2)",
            params![json!({ "channel": "telegram", "to": "Sam", "threadId": "t-msg" }).to_string(), ago(15)]).unwrap();
        c.execute("INSERT INTO inbox_items (id, user_id, agent_id, type, title, status, created_at) VALUES ('d2','user-a','bot-a','autonomy.digest','sent','unread',?1)", params![ago(15)]).unwrap();
        let items = collect(&c, "user-a", 30).unwrap();
        assert_eq!(kinds(&items), ["approval", "draft", "email_draft", "missed_call", "thread", "unanswered", "vendor_result"]);
        let d = items.iter().find(|i| i["kind"] == "draft").unwrap();
        assert_eq!((d["source"].as_str(), d["person"].as_str(), d["threadId"].as_str()), (Some("telegram"), Some("Sam"), Some("t-msg")));
        assert_eq!(d["summary"], "Ada drafted a text for Sam: On my way");
        let un = items.iter().find(|i| i["kind"] == "unanswered").unwrap();
        assert_eq!(un["person"], "Sam");
        assert_eq!(un["primary"]["action"], "reply");
        assert!(kinds(&collect(&c, "user-b", 30).unwrap()).contains(&"thread".to_string()));
        assert_eq!(collect(&c, "user-b", 30).unwrap().len(), 2);
        // Newest first.
        let ats: Vec<_> = items.iter().map(|i| i["at"].as_str().unwrap().to_string()).collect();
        let mut sorted = ats.clone();
        sorted.sort_by(|a, b| b.cmp(a));
        assert_eq!(ats, sorted);
    }

    /// An outside app asking for Messages (Native Bridge B3) is a "grant messages access" item:
    /// never approved here (only the iPhone widens access), deny closes it, it lasts 30 minutes.
    #[tokio::test]
    async fn a_messages_access_request_opens_on_the_phone_only_and_expires() {
        let st = setup().await;
        let c = st.db.connect().unwrap();
        let scopes = [crate::phone_messages::Scope::Read];
        assert!(crate::phone_messages::record_access_request(&c, "user-a", Some("ph1"), "mcp:claude-desktop", &scopes, Utc::now() - Duration::minutes(5)).unwrap());
        assert!(crate::phone_messages::record_access_request(&c, "user-a", None, "mcp:old-app", &scopes, Utc::now() - Duration::minutes(31)).unwrap());
        let items = collect(&c, "user-a", 30).unwrap();
        assert_eq!(kinds(&items), ["messages_access"], "the 31-minute-old request expired");
        let it = &items[0];
        assert_eq!(it["detail"]["messagesAccess"]["client"], "claude-desktop");
        assert_eq!(it["detail"]["messagesAccess"]["scopes"], json!(["messages:read"]));
        assert_eq!((it["approveInline"].as_bool(), it["actions"].clone()), (Some(false), json!(["dismiss"])));
        assert!(collect(&c, "user-b", 30).unwrap().is_empty());
        let id = it["id"].as_str().unwrap().to_string();
        let app = needs_router().with_state(st.clone());
        let (s, v) = call(&app, "user-a", &format!("/inbox/{id}/approve"), json!({ "surface": "web_inbox" })).await;
        assert_eq!((s, v["error"].as_str()), (StatusCode::CONFLICT, Some("widen_on_phone")));
        assert_eq!(collect(&c, "user-a", 30).unwrap().len(), 1, "approve changed nothing");
        let (s, v) = call(&app, "user-a", &format!("/inbox/{id}/approve"), json!({ "decision": "deny", "surface": "notification" })).await;
        assert_eq!((s, v["result"]["state"].as_str()), (StatusCode::OK, Some("denied")));
        assert!(collect(&c, "user-a", 30).unwrap().is_empty());
    }

    #[tokio::test]
    async fn a_message_is_not_unanswered_when_young_or_replied_to() {
        let st = setup().await;
        let c = st.db.connect().unwrap();
        thread(&c, "t1", "bot-a", "user-a", "idle", "");
        thread(&c, "t2", "bot-a", "user-a", "idle", "");
        ev(&c, "bot-a", 1, "t1", "channel.message.received", json!({ "text": "fresh" }), &ago(5));
        ev(&c, "bot-a", 2, "t2", "channel.message.received", json!({ "text": "old but answered" }), &ago(90));
        ev(&c, "bot-a", 3, "t2", "channel.message.sent", json!({ "text": "reply" }), &ago(80));
        assert!(collect(&c, "user-a", 30).unwrap().is_empty());
        // A shorter threshold counts the fresh one.
        assert_eq!(collect(&c, "user-a", 1).unwrap().len(), 1);
    }

    #[tokio::test]
    async fn held_channel_post_and_failed_delivery_and_ticket_failure() {
        let st = setup().await;
        let c = st.db.connect().unwrap();
        thread(&c, "t1", "bot-a", "user-a", "needs_you", "Approval needed (allternit): post to slack");
        c.execute("INSERT INTO gateway_approvals (id, owner, thread_id, bot_id, authority, action, detail_json, correlation_id, state, created_at) VALUES ('ap1','user-a','t1','bot-a','allternit','post to slack','{\"text\":\"ship it\"}','c1','pending',?1)", params![ago(2)]).unwrap();
        c.execute("INSERT INTO channel_message_log (id, owner, binding_id, thread_id, direction, kind, state, detail_json, created_at, updated_at) VALUES ('l1','user-a','b1','t1','outbound','message','failed','{\"text\":\"hello\"}',?1,?1)", params![ago(3)]).unwrap();
        c.execute("INSERT INTO vendor_tickets (owner, id, n, vendor_bot_id, thread_id, instructions, status, error, deadline_at, created_at, updated_at) VALUES ('user-a','T-2',2,'bot-a','t1','do it','failed','vendor said no','x',?1,?1)", params![ago(3)]).unwrap();
        let items = collect(&c, "user-a", 30).unwrap();
        assert_eq!(kinds(&items), ["failed_send", "held_send", "vendor_result"]);
        let held = items.iter().find(|i| i["kind"] == "held_send").unwrap();
        assert!(held["summary"].as_str().unwrap().contains("ship it"));
        assert_eq!(held["primary"]["label"], "Send");
        let failed = items.iter().find(|i| i["kind"] == "failed_send").unwrap();
        assert!(failed["summary"].as_str().unwrap().contains("did not go through"));
    }

    #[tokio::test]
    async fn task_reminders_require_ownership_and_dismiss_without_completing() {
        let st = setup().await;
        let c = st.db.connect().unwrap();
        c.execute_batch("INSERT INTO tasks(id,user_id,assignee_id,title,status,assignee_type) VALUES
            ('mine','user-a','user-a','Check layout','todo','human'),
            ('theirs','user-b','user-a','Foreign','todo','human'),
            ('agent','user-a','user-a','Agent','todo','agent'),
            ('done','user-a','user-a','Done','done','human');").unwrap();
        let visible = collect(&c, "user-a", 30).unwrap();
        assert_eq!(kinds(&visible), ["assigned_task"]);
        assert_eq!(visible[0]["actions"], json!(["dismiss","snooze"]));
        let app = needs_router().with_state(st);
        assert_eq!(call(&app, "user-a", "/inbox/task:mine/dismiss", json!({})).await.0, StatusCode::OK);
        assert!(collect(&c, "user-a", 30).unwrap().is_empty());
        assert_eq!(c.query_row("SELECT status FROM tasks WHERE id='mine'", [], |r| r.get::<_,String>(0)).unwrap(), "todo");
        c.execute("UPDATE tasks SET updated_at=datetime('now','+1 minute') WHERE id='mine'", []).unwrap();
        assert_eq!(kinds(&collect(&c, "user-a", 30).unwrap()), ["assigned_task"]);
    }

    #[tokio::test]
    async fn dismiss_and_snooze_hide_until_the_item_changes() {
        let st = setup().await;
        {
            let c = st.db.connect().unwrap();
            thread(&c, "t1", "bot-a", "user-a", "needs_you", "decide");
            thread(&c, "t2", "bot-a", "user-a", "review", "check");
        }
        let app = needs_router().with_state(st.clone());
        let (s, v) = call(&app, "user-a", "/inbox/thread:t1/dismiss", json!({})).await;
        assert_eq!((s, v["state"].as_str()), (StatusCode::OK, Some("dismissed")));
        let (s, v) = call(&app, "user-a", "/inbox/thread:t2/snooze", json!({ "minutes": 30 })).await;
        assert_eq!((s, v["state"].as_str()), (StatusCode::OK, Some("snoozed")));
        let c = st.db.connect().unwrap();
        assert!(collect(&c, "user-a", 30).unwrap().is_empty());
        // The inbox change reached the events ledger for the item's bot.
        let n: i64 = c.query_row("SELECT COUNT(*) FROM bot_events WHERE event_type = 'inbox.changed' AND bot_id = 'bot-a'", [], |r| r.get(0)).unwrap();
        assert_eq!(n, 2);
        // The thread asks for the owner again later: it comes back.
        c.execute("UPDATE bot_threads SET last_activity_at = ?1 WHERE id = 't1'", params![(Utc::now() + Duration::minutes(5)).to_rfc3339()]).unwrap();
        let back: Vec<_> = collect(&c, "user-a", 30).unwrap().iter().map(|i| i["id"].as_str().unwrap().to_string()).collect();
        assert_eq!(back, ["thread:t1"]);
        // An expired snooze also comes back.
        c.execute("UPDATE inbox_state SET until = ?1 WHERE item_id = 'thread:t2'", params![ago(1)]).unwrap();
        assert_eq!(collect(&c, "user-a", 30).unwrap().len(), 2);
        // Another user's item is not reachable.
        let (s, _) = call(&app, "user-b", "/inbox/thread:t1/dismiss", json!({})).await;
        assert_eq!(s, StatusCode::NOT_FOUND);
    }

    /// A vendor bot card's approval (its thread's origin is the card): the item
    /// names the card, and an answer from the inbox settles the card as well.
    #[tokio::test]
    async fn vendor_runtime_approval_names_its_card_and_the_card_follows_the_inbox() {
        let st = setup().await;
        crate::project_session_routes::register_owner(&st.db, "ses_card", "user-a").unwrap();
        let body: crate::runtime_sessions::CreateBody =
            serde_json::from_value(json!({ "runtimeId": "grok-bot", "host": { "sessionId": "ses_card", "kind": "chat" } })).unwrap();
        let created = crate::runtime_sessions::create_or_resume(&st.db, "user-a", &body, &crate::runtime_session_gateway::fixtures::registry(), |_| true).unwrap();
        let rs = created["session"]["id"].as_str().unwrap().to_string();
        crate::runtime_sessions::with_record(&st.db, "user-a", &rs, |_, r| {
            r["gateway"]["threadId"] = json!("t-card");
            crate::runtime_session_gateway::set_state(r, "needs_approval", Value::Null, Value::Null, Value::Null);
            Ok(())
        })
        .unwrap();
        {
            let c = st.db.connect().unwrap();
            thread(&c, "t-card", "bot-a", "user-a", "needs_you", "Approval needed");
            thread(&c, "t-plain", "bot-a", "user-a", "needs_you", "Approval needed");
            let origin = json!({ "kind": "runtime_session", "runtimeSessionId": rs, "hostSessionId": "ses_card" }).to_string();
            c.execute("UPDATE bot_threads SET origin = ?1 WHERE id = 't-card'", params![origin]).unwrap();
            c.execute("UPDATE bot_threads SET origin = 'not json' WHERE id = 't-plain'", []).unwrap();
            for (id, t) in [("ap-card", "t-card"), ("ap-plain", "t-plain")] {
                c.execute("INSERT INTO gateway_approvals (id, owner, thread_id, bot_id, authority, action, detail_json, state, created_at) VALUES (?1,'user-a',?2,'bot-a','allternit','delete the report','{}','pending',?3)", params![id, t, ago(2)]).unwrap();
            }
        }
        {
            let c = st.db.connect().unwrap();
            let items = collect(&c, "user-a", 30).unwrap();
            let card = items.iter().find(|i| i["id"] == "approval:ap-card").unwrap();
            assert_eq!((card["runtimeSessionId"].as_str(), card["subkind"].as_str()), (Some(rs.as_str()), Some("vendor_runtime")), "{card}");
            let plain = items.iter().find(|i| i["id"] == "approval:ap-plain").unwrap();
            assert!(plain.get("runtimeSessionId").is_none() && plain["subkind"] != "vendor_runtime", "{plain}");
        }
        // The inbox answers it (a person); the card leaves needs_approval.
        let app = needs_router().with_state(st.clone());
        let (s, v) = call(&app, "user-a", "/inbox/approval:ap-card/approve", json!({ "decision": "deny" })).await;
        assert_eq!(s, StatusCode::OK, "{v}");
        assert_eq!(crate::runtime_sessions::get_one(&st.db, "user-a", &rs).unwrap()["state"], "idle");
    }

    #[tokio::test]
    async fn approve_gates_and_resolves_a_gateway_approval() {
        let st = setup().await;
        {
            let c = st.db.connect().unwrap();
            thread(&c, "t1", "bot-a", "user-a", "needs_you", "Approval needed");
            thread(&c, "t2", "bot-a", "user-a", "needs_you", "just waiting");
            c.execute("INSERT INTO gateway_approvals (id, owner, thread_id, bot_id, authority, action, detail_json, state, created_at) VALUES ('ap1','user-a','t1','bot-a','allternit','delete files','{}','pending',?1)", params![ago(2)]).unwrap();
        }
        let app = needs_router().with_state(st.clone());
        // A plain waiting thread cannot be approved from the inbox.
        let (s, v) = call(&app, "user-a", "/inbox/thread:t2/approve", json!({})).await;
        assert_eq!((s, v["code"].as_str()), (StatusCode::BAD_REQUEST, Some("NOT_APPROVABLE")));
        // Someone else's approval is invisible.
        let (s, _) = call(&app, "user-b", "/inbox/approval:ap1/approve", json!({})).await;
        assert_eq!(s, StatusCode::NOT_FOUND);
        let (s, v) = call(&app, "user-a", "/inbox/approval:ap1/approve", json!({ "decision": "maybe" })).await;
        assert_eq!((s, v["code"].as_str()), (StatusCode::BAD_REQUEST, Some("BAD_DECISION")));
        let (s, v) = call(&app, "user-a", "/inbox/approval:ap1/approve", json!({})).await;
        assert_eq!(s, StatusCode::OK, "{v}");
        assert_eq!(v["result"]["state"], "approved");
        let c = st.db.connect().unwrap();
        let state: String = c.query_row("SELECT state FROM gateway_approvals WHERE id = 'ap1'", [], |r| r.get(0)).unwrap();
        assert_eq!(state, "approved");
        let ids: Vec<_> = collect(&c, "user-a", 30).unwrap().iter().map(|i| i["id"].as_str().unwrap().to_string()).collect();
        assert_eq!(ids, ["thread:t2"]);
        // Already resolved: a second tap is a clean 404, not a double send.
        let (s, _) = call(&app, "user-a", "/inbox/approval:ap1/approve", json!({})).await;
        assert_eq!(s, StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn a_text_approve_from_a_notification_is_review_required() {
        use crate::phone_messages as pm;
        let st = setup().await;
        let principal = pm::Principal::parse("bot:b1").unwrap();
        // The phone allowed bot:b1 to send in chat c1: `create_send_job` refuses a send with no grant.
        let grant = pm::Grant {
            principal: "bot:b1".into(),
            can_read: true,
            can_send: true,
            can_attachments: false,
            conversation_ids: vec!["c1".into()],
            updated_at: pm::ts(Utc::now() - chrono::Duration::hours(1)),
            revoked: false,
        };
        pm::mirror_phone_grants(&st.db, "user-a", "phone-1", pm::GrantSource::Iphone, &[grant], None, Utc::now()).unwrap();
        let thread = pm::ThreadFacts { shared: true, has_history: true, is_group: false, title: Some("Sam".into()), channel: "imessage".into() };
        let new = pm::NewSend {
            owner: "user-a",
            phone_id: "phone-1",
            principal: &principal,
            draft_id: None,
            conversation_id: "c1",
            body: "on my way",
            idempotency_key: "inbox-test-key-1",
            thread,
            hold: pm::HoldContext::default(),
            provenance: None,
        };
        let job = pm::create_send_job(&st.db, &new, Utc::now()).unwrap().job;
        let aid = job.approval_id.clone().unwrap();
        let id = format!("approval:{aid}");
        let c = st.db.connect().unwrap();
        let items = collect(&c, "user-a", 30).unwrap();
        let it = items.iter().find(|i| i["id"] == json!(id)).expect("the text is in Needs you");
        assert_eq!((it["subkind"].as_str(), it["approveInline"].as_bool(), it["private"].as_bool()), (Some("text_send"), Some(false), Some(true)));
        assert!(!it["summary"].as_str().unwrap().contains("on my way") && !it["summary"].as_str().unwrap().contains("Sam"), "the summary is content-free");
        assert_eq!(it["detail"]["textSend"]["text"], "on my way");
        assert_eq!(it["payloadHash"].as_str(), Some(job.payload_hash.as_str()));
        let app = needs_router().with_state(st.clone());
        let path = format!("/inbox/{id}/approve");
        // Even a full review approves nothing without the person's proof.
        let (s, v) = call(&app, "user-a", &path, json!({ "surface": "ios_sheet", "payloadHash": job.payload_hash })).await;
        assert_eq!((s, v["code"].as_str()), (StatusCode::FORBIDDEN, Some("PERSON_REQUIRED")), "{v}");
        for surface in ["notification", "widget", "live_activity", "siri", "shortcut"] {
            let (s, v) = call_with(&app, "user-a", &path, json!({ "surface": surface, "payloadHash": job.payload_hash }), &[proof()]).await;
            assert_eq!((s, v["error"].as_str()), (StatusCode::CONFLICT, Some("review_required")), "{surface}: {v}");
        }
        let state: String = c.query_row("SELECT state FROM gateway_approvals WHERE id = ?1", params![aid], |r| r.get(0)).unwrap();
        assert_eq!(state, "pending", "nothing was approved");
        assert_eq!(pm::load_job(&c, "user-a", &job.id).unwrap().unwrap().state, pm::JobState::AwaitingApproval);
        // Deny works from the same notification.
        let (s, v) = call(&app, "user-a", &path, json!({ "decision": "deny", "surface": "notification" })).await;
        assert_eq!(s, StatusCode::OK, "{v}");
        assert_eq!(pm::load_job(&c, "user-a", &job.id).unwrap().unwrap().state, pm::JobState::Cancelled);
    }

    #[tokio::test]
    async fn deny_rejects_the_approval() {
        let st = setup().await;
        {
            let c = st.db.connect().unwrap();
            thread(&c, "t1", "bot-a", "user-a", "needs_you", "Approval needed");
            c.execute("INSERT INTO gateway_approvals (id, owner, thread_id, bot_id, authority, action, detail_json, state, created_at) VALUES ('ap1','user-a','t1','bot-a','allternit','wire money','{}','pending',?1)", params![ago(2)]).unwrap();
        }
        let app = needs_router().with_state(st.clone());
        let (s, _) = call(&app, "user-a", "/inbox/approval:ap1/approve", json!({ "decision": "deny" })).await;
        assert_eq!(s, StatusCode::OK);
        let c = st.db.connect().unwrap();
        let state: String = c.query_row("SELECT state FROM gateway_approvals WHERE id = 'ap1'", [], |r| r.get(0)).unwrap();
        assert_eq!(state, "denied");
    }

    #[tokio::test]
    async fn collect_lists_attention_items_with_actions_and_provenance_and_dismiss_resolves() {
        let st = setup().await;
        {
            let c = st.db.connect().unwrap();
            let mut it = crate::netops::alerts::Item { owner: "user-a".into(), kind: "routine_failed".into(), severity: "critical".into(), bot_id: Some("bot-a".into()), source: "routine".into(), source_id: "r1".into(), summary: "Briefing failed".into(), retry: Some(json!({ "routineId": "r1" })), ..Default::default() };
            crate::netops::alerts::open(&c, &it);
            it.kind = "dead_letter".into();
            it.retry = None;
            it.bot_id = None;
            it.provenance = Some(json!({ "trust": "web", "sourceKind": "email" }));
            crate::netops::alerts::open(&c, &it);
            crate::netops::alerts::open(&c, &crate::netops::alerts::Item { owner: "user-b".into(), kind: "routine_failed".into(), source: "routine".into(), source_id: "x".into(), summary: "Not yours".into(), ..Default::default() });
            thread(&c, "t2", "bot-a", "user-a", "needs_you", "waiting");
            c.execute("INSERT INTO gateway_approvals (id, owner, thread_id, bot_id, authority, action, detail_json, state, created_at) VALUES ('ap1','user-a','t2','bot-a','allternit','send','{\"provenance\":{\"trust\":\"stranger\"}}','pending',?1)", params![ago(2)]).unwrap();
        }
        let c = st.db.connect().unwrap();
        let all = collect(&c, "user-a", 30).unwrap();
        let a = all.iter().find(|i| i["id"] == "attention:routine_failed:r1").expect("attention row");
        assert_eq!((a["kind"].as_str(), a["severity"].as_str(), a["botName"].as_str()), (Some("attention"), Some("critical"), Some("Ledger")));
        assert_eq!(a["actions"], json!(["retry", "dismiss"]));
        assert_eq!(a["primary"]["action"], "retry");
        let d = all.iter().find(|i| i["id"] == "attention:dead_letter:r1").unwrap();
        assert_eq!((d["actions"].clone(), d["provenance"]["trust"].as_str()), (json!(["dismiss"]), Some("web")));
        assert!(!all.iter().any(|i| i["summary"] == "Not yours"));
        let ap = all.iter().find(|i| i["id"] == "approval:ap1").unwrap();
        assert_eq!(ap["provenance"]["trust"], "stranger");
        let app = needs_router().with_state(st.clone());
        let (s, v) = call(&app, "user-a", "/inbox/attention:routine_failed:r1/dismiss", json!({})).await;
        assert_eq!((s, v["state"].as_str()), (StatusCode::OK, Some("dismissed")));
        assert!(!collect(&c, "user-a", 30).unwrap().iter().any(|i| i["id"] == "attention:routine_failed:r1"));
        let how: String = c.query_row("SELECT resolution FROM attention_items WHERE id = 'routine_failed:r1'", [], |r| r.get(0)).unwrap();
        assert_eq!(how, "dismissed");
    }

    // ---- iPhone system surfaces: one forwarded event per approvable kind

    fn session(c: &Connection, thread: &str, sid: &str) {
        c.execute("INSERT INTO bot_thread_sessions (thread_id, generation, session_id, started_at) VALUES (?1, 0, ?2, '2026-01-01T00:00:00Z')", params![thread, sid]).unwrap();
    }

    fn cx(thread: &str) -> crate::gateway_runner::Cx {
        crate::gateway_runner::Cx { owner: "user-a".into(), thread_id: thread.into(), bot_id: "bot-a".into(), generation: 0, session_id: "s1".into(), exec: json!({ "vendor": "acme" }) }
    }

    #[tokio::test]
    async fn each_approvable_kind_forwards_one_event_with_its_inbox_keys() {
        use crate::runtime_events::testing::{approvals, Cloud};
        let st = setup().await;
        let c = st.db.connect().unwrap();
        thread(&c, "t1", "bot-a", "user-a", "working", "");
        thread(&c, "t2", "bot-a", "user-a", "working", "");
        session(&c, "t1", "s1");
        session(&c, "t2", "s2");
        c.execute("UPDATE agents SET avatar = 'https://cdn.example.com/ledger.png' WHERE id = 'bot-a'", []).unwrap();
        let cloud = Cloud::default();
        assert!(approvals(&st.db, &cloud).await.is_empty()); // first pass: cursor at the end

        // approval (vendor gate) and held_send (a channel post), through the real gateway write.
        let ap = crate::gateway_runner::create_approval(&st.db, &cx("t1"), "vendor", "refund $20", None, json!({}), None).unwrap_or_else(|_| panic!("create_approval"));
        let hs = crate::gateway_runner::create_approval(&st.db, &cx("t2"), "allternit", "post to slack", None, json!({ "text": "Hi Sam, the invoice is attached." }), None).unwrap_or_else(|_| panic!("create_approval"));
        // email_draft
        c.execute("INSERT INTO agent_email_outbound (id, agent_id, user_id, thread_id, idempotency_key, to_address, subject, snippet, status) VALUES ('o1','bot-a','user-a','mail:email-out-o1','k1','pat@example.com','Invoice','Hi Pat','pending_approval')", []).unwrap();
        assert!(record_email_draft(&st.db, "bot-a", "o1"));
        // gizzi_permission, published twice (an SSE replay): still one row, one event.
        let content = json!({ "actionId": "per_1", "sessionId": "s1", "summary": "bash requested by bash", "toolName": "bash", "riskLevel": "medium", "details": { "actionType": "bash", "target": "rm -rf build" } }).to_string();
        assert!(crate::v1_routes::record_gizzi_permission_ask(&c, "user-a", "per_1", &content).unwrap());
        assert!(!crate::v1_routes::record_gizzi_permission_ask(&c, "user-a", "per_1", &content).unwrap());

        let evs = approvals(&st.db, &cloud).await;
        let by = |inbox: &str| -> Value {
            let m: Vec<&Value> = evs.iter().filter(|e| e["data"]["inboxId"] == inbox).collect();
            assert_eq!(m.len(), 1, "exactly one event for {inbox}: {evs:#?}");
            m[0]["data"].clone()
        };
        assert_eq!(evs.len(), 4, "{evs:#?}");

        let d = by(&format!("approval:{ap}"));
        assert_eq!((d["inboxKind"].as_str(), d["sessionId"].as_str(), d["approveInline"].as_bool(), d["senderKind"].as_str()), (Some("approval"), Some("s1"), Some(true), Some("bot")));
        assert_eq!(d["contentHash"].as_str().map(str::len), Some(32));

        let d = by(&format!("approval:{hs}"));
        assert_eq!((d["inboxKind"].as_str(), d["sessionId"].as_str(), d["to"].as_str(), d["toName"].as_str()), (Some("held_send"), Some("s2"), Some("slack"), Some("Thread t2")));
        assert_eq!((d["approveInline"].as_bool(), d["private"].as_bool(), d["text"].as_str()), (Some(true), Some(true), Some("Hi Sam, the invoice is attached.")));

        let d = by("email:o1");
        assert_eq!((d["inboxKind"].as_str(), d["to"].as_str(), d["approveInline"].as_bool()), (Some("email_draft"), Some("pat@example.com"), Some(false)));
        assert!(d.get("sessionId").is_none(), "an email thread has no coding session");

        let d = by("permission:per_1");
        assert_eq!((d["inboxKind"].as_str(), d["sessionId"].as_str(), d["approveInline"].as_bool()), (Some("gizzi_permission"), Some("s1"), Some(true)));
        // An owner-ledger ask still names its bot (through the session's thread).
        assert_eq!((d["botId"].as_str(), d["botName"].as_str(), d["threadId"].as_str()), (Some("bot-a"), Some("Ledger"), Some("t1")));
        assert_eq!((d["private"].as_bool(), d["senderKind"].as_str()), (Some(false), Some("bot")));
        // Every kind carries the bot's https avatar and its id.
        for e in &evs {
            assert_eq!((e["data"]["botId"].as_str(), e["data"]["botAvatar"].as_str()), (Some("bot-a"), Some("https://cdn.example.com/ledger.png")), "{e:#}");
        }

        // The inbox lists the same items with the same hash; the gateway's own
        // cowork card is not a second gizzi_permission item.
        let items = collect(&c, "user-a", 30).unwrap();
        let perm: Vec<&Value> = items.iter().filter(|i| i["kind"] == "gizzi_permission").collect();
        assert_eq!(perm.len(), 1);
        assert_eq!(perm[0]["botId"], "bot-a", "found through the session's thread");
        assert_eq!(perm[0]["contentHash"], by("permission:per_1")["contentHash"]);
        assert_eq!(perm[0]["full"]["text"], "bash requested by bash: rm -rf build");
    }

    #[tokio::test]
    async fn approve_with_a_stale_hash_answers_409_and_approves_nothing() {
        let st = setup().await;
        let c = st.db.connect().unwrap();
        thread(&c, "t1", "bot-a", "user-a", "working", "");
        let aid = crate::gateway_runner::create_approval(&st.db, &cx("t1"), "allternit", "post to slack", None, json!({ "text": "Hi Sam" }), None).unwrap_or_else(|_| panic!("create_approval"));
        let app = Router::new().merge(needs_router()).with_state(st.clone());
        let id = format!("approval:{aid}");
        let hash = collect(&c, "user-a", 30).unwrap().into_iter().find(|i| i["id"] == id.as_str()).unwrap()["contentHash"].as_str().unwrap().to_string();

        // The bot revised the text after the notification went out.
        c.execute("UPDATE gateway_approvals SET detail_json = ?2 WHERE id = ?1", params![aid, json!({ "text": "Hi Sam, call me" }).to_string()]).unwrap();
        let (s, v) = call_with(&app, "user-a", &format!("/inbox/{id}/approve"), json!({ "contentHash": hash, "surface": "notification" }), &[proof()]).await;
        assert_eq!(s, StatusCode::CONFLICT);
        assert_eq!(v["error"], "changed");
        let state: String = c.query_row("SELECT state FROM gateway_approvals WHERE id = ?1", params![aid], |r| r.get(0)).unwrap();
        assert_eq!(state, "pending");

        // The current hash without the person's proof approves nothing.
        let (s, v) = call(&app, "user-a", &format!("/inbox/{id}/approve"), json!({})).await;
        assert_eq!((s, v["code"].as_str(), v["id"].as_str()), (StatusCode::FORBIDDEN, Some("PERSON_REQUIRED"), Some(id.as_str())), "{v}");
        // With it, the post has nowhere to go (no channel on this thread): 502, and it still waits.
        let fresh = collect(&c, "user-a", 30).unwrap().into_iter().find(|i| i["id"] == id.as_str()).unwrap()["contentHash"].clone();
        assert_ne!(fresh.as_str(), Some(hash.as_str()));
        let (s, v) = call_with(&app, "user-a", &format!("/inbox/{id}/approve"), json!({ "contentHash": fresh }), &[proof()]).await;
        assert_eq!((s, v["code"].as_str(), v["waiting"].as_bool()), (StatusCode::BAD_GATEWAY, Some("SEND_FAILED"), Some(true)), "{v}");
        assert_eq!((v["send"]["state"].as_str(), v["send"]["reason"].as_str()), (Some("not_sent"), Some("no_binding")), "{v}");
        let state = || -> String { c.query_row("SELECT state FROM gateway_approvals WHERE id = ?1", params![aid], |r| r.get(0)).unwrap() };
        assert_eq!(state(), "pending");
        assert!(collect(&c, "user-a", 30).unwrap().iter().any(|i| i["id"] == id.as_str()), "still in the list");
        // Deny needs no proof.
        let (s, v) = call(&app, "user-a", &format!("/inbox/{id}/approve"), json!({ "decision": "deny" })).await;
        assert_eq!(s, StatusCode::OK, "{v}");
        assert_eq!(state(), "denied");
    }

    fn proof() -> (&'static str, String) {
        (crate::subscription_routes::HUMAN_PROOF_HEADER, crate::subscription_routes::test_desktop_proof())
    }

    async fn get_one(app: &Router, user_id: &str, id: &str) -> (StatusCode, Value) {
        let resp = app.clone().oneshot(Request::builder().uri(format!("/inbox/{id}")).extension(user(user_id)).body(Body::empty()).unwrap()).await.unwrap();
        let status = resp.status();
        let bytes = axum::body::to_bytes(resp.into_body(), 1 << 20).await.unwrap();
        (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
    }

    /// Dismissing or snoozing a held email hides it from the list and decides nothing: its review
    /// is still served, to its owner only, until it is decided. A late answer gets the real state.
    #[tokio::test]
    async fn one_item_is_served_while_it_waits_and_a_late_answer_is_409() {
        let st = setup().await;
        let c = st.db.connect().unwrap();
        let message = json!({ "from": "bot@x.test", "to": "pat@x.test", "cc": null, "bcc": null, "subject": "Invoice", "text": "Hi Pat", "html": null, "headers": {}, "attachments": [] }).to_string();
        c.execute("INSERT INTO agent_email_outbound (id, agent_id, user_id, thread_id, idempotency_key, to_address, subject, snippet, status, message_json) VALUES ('o1','bot-a','user-a','mail:email-out-o1','k1','pat@x.test','Invoice','Hi Pat','pending_approval',?1)", params![message]).unwrap();
        let app = needs_router().with_state(st.clone());
        for verb in ["dismiss", "snooze"] {
            c.execute("DELETE FROM inbox_state", []).unwrap();
            let (s, v) = call(&app, "user-a", &format!("/inbox/email:o1/{verb}"), json!({})).await;
            assert_eq!(s, StatusCode::OK, "{v}");
            assert!(collect(&c, "user-a", 30).unwrap().is_empty());
            let (s, v) = get_one(&app, "user-a", "email:o1").await;
            assert_eq!((s, v["item"]["review"]["body"].as_str()), (StatusCode::OK, Some("Hi Pat")), "{verb}: {v}");
        }
        assert_eq!(get_one(&app, "user-b", "email:o1").await.0, StatusCode::NOT_FOUND);
        // Nothing sends it without the person's proof, from a full review too.
        let hash = get_one(&app, "user-a", "email:o1").await.1["item"]["contentHash"].clone();
        let (s, v) = call(&app, "user-a", "/inbox/email:o1/approve", json!({ "surface": "web_inbox", "contentHash": hash })).await;
        assert_eq!((s, v["code"].as_str()), (StatusCode::FORBIDDEN, Some("PERSON_REQUIRED")), "{v}");

        for state in ["sent", "rejected", "sending", "unconfirmed"] {
            c.execute("UPDATE agent_email_outbound SET status = ?1, updated_at = CURRENT_TIMESTAMP", params![state]).unwrap();
            assert_eq!(get_one(&app, "user-a", "email:o1").await.0, StatusCode::NOT_FOUND);
            for decision in ["approve", "deny"] {
                let (s, v) = call(&app, "user-a", "/inbox/email:o1/approve", json!({ "decision": decision })).await;
                assert_eq!((s, v["code"].as_str(), v["state"].as_str()), (StatusCode::CONFLICT, Some("ALREADY_DECIDED"), Some(state)), "{decision}: {v}");
            }
            assert_eq!(call(&app, "user-b", "/inbox/email:o1/approve", json!({ "decision": "deny" })).await.0, StatusCode::NOT_FOUND);
        }
    }

    #[test]
    fn only_a_send_that_went_out_reads_as_sent() {
        let block = |state: &str| send_block(&json!({ "state": state }));
        assert_eq!(block("sent"), json!({ "state": "sent" }));
        assert_eq!(block("unconfirmed"), json!({ "state": "unconfirmed" }));
        assert_eq!(block("already_sent"), json!({ "state": "unconfirmed" }));
        for old in ["error", "expired", "not_approved"] {
            assert_eq!((block(old)["state"].as_str(), block(old)["reason"].as_str()), (Some("not_sent"), Some(old)));
        }
    }

    #[tokio::test]
    async fn a_phone_hold_is_not_approved_from_a_notification() {
        let st = setup().await;
        let c = st.db.connect().unwrap();
        let req: crate::phone_guard::CheckIn = serde_json::from_value(json!({
            "serial": "link:1", "tool": "phone.tap", "app": "Shop", "run_id": "task-9", "step": 2, "intent": "tap Pay now",
            "el": { "class": "Button", "label": "Pay now", "id": "btn_pay" },
            "ctx": { "owner": "user-a", "bot_id": "bot-a", "source": "api" },
        }))
        .unwrap();
        let aid = match crate::phone_guard::check(&st.db, None, &req).unwrap() {
            crate::phone_guard::Decision::Hold { approval_id, .. } => approval_id,
            other => panic!("expected a hold, got {other:?}"),
        };
        let id = format!("approval:{aid}");
        let it = collect(&c, "user-a", 30).unwrap().into_iter().find(|i| i["id"] == id.as_str()).unwrap();
        // Review only: no inline Approve, no text in the push, and a hash like every approvable item.
        assert_eq!((it["subkind"].as_str(), it["approveInline"].as_bool(), is_private(&it)), (Some("phone_action"), Some(false), true));
        assert_eq!(notify_keys(&it)["private"], true);
        assert_eq!(it["contentHash"].as_str().map(str::len), Some(32));
        let state = |c: &Connection| -> String { c.query_row("SELECT state FROM gateway_approvals WHERE id = ?1", params![aid], |r| r.get(0)).unwrap() };

        let app = Router::new().merge(needs_router()).with_state(st.clone());
        for surface in ["notification", "live_activity", "widget", "siri"] {
            let (s, v) = call(&app, "user-a", &format!("/inbox/{id}/approve"), json!({ "surface": surface })).await;
            assert_eq!((s, v["error"].as_str()), (StatusCode::CONFLICT, Some("review_required")), "{surface}");
        }
        assert_eq!(state(&c), "pending");
        // Opened in the app (no such surface), the owner approves it.
        let (s, v) = call(&app, "user-a", &format!("/inbox/{id}/approve"), json!({ "contentHash": it["contentHash"] })).await;
        assert_eq!(s, StatusCode::OK, "{v}");
        assert_eq!(state(&c), "approved");
    }

    #[tokio::test]
    async fn a_phone_hold_is_denied_from_a_notification() {
        let st = setup().await;
        let c = st.db.connect().unwrap();
        let req: crate::phone_guard::CheckIn = serde_json::from_value(json!({
            "serial": "link:1", "tool": "phone.tap", "app": "Shop", "run_id": "task-8", "step": 1,
            "el": { "class": "Button", "label": "Pay now", "id": "btn_pay" },
            "ctx": { "owner": "user-a", "bot_id": "bot-a", "source": "api" },
        }))
        .unwrap();
        let aid = match crate::phone_guard::check(&st.db, None, &req).unwrap() {
            crate::phone_guard::Decision::Hold { approval_id, .. } => approval_id,
            other => panic!("expected a hold, got {other:?}"),
        };
        let app = Router::new().merge(needs_router()).with_state(st.clone());
        let (s, v) = call(&app, "user-a", &format!("/inbox/approval:{aid}/approve"), json!({ "decision": "deny", "surface": "notification" })).await;
        assert_eq!(s, StatusCode::OK, "{v}");
        let state: String = c.query_row("SELECT state FROM gateway_approvals WHERE id = ?1", params![aid], |r| r.get(0)).unwrap();
        assert_eq!(state, "denied");
    }

    #[tokio::test]
    async fn approving_a_permission_ask_closes_the_same_cowork_row() {
        let st = setup().await;
        let c = st.db.connect().unwrap();
        let content = json!({ "actionId": "per_9", "sessionId": "", "summary": "edit requested by edit", "toolName": "edit", "requestId": "per_9", "details": { "actionType": "edit", "target": "src/a.rs" } }).to_string();
        crate::v1_routes::record_gizzi_permission_ask(&c, "user-a", "per_9", &content).unwrap();
        let app = Router::new().merge(needs_router()).with_state(st.clone());
        // Another owner can't see or decide it.
        let (s, _) = call(&app, "user-b", "/inbox/permission:per_9/approve", json!({})).await;
        assert_eq!(s, StatusCode::NOT_FOUND);
        // The real outcome: the row is decided whatever happens to the relay, and a relay
        // that failed (no gizzi in the test, or gizzi doesn't know per_9) is reported.
        let (s, v) = call(&app, "user-a", "/inbox/permission:per_9/approve", json!({ "decision": "deny" })).await;
        if s == StatusCode::OK {
            let r = &v["result"];
            assert_eq!((r["ok"].as_bool(), r["decision"].as_str()), (Some(true), Some("rejected")), "{v}");
            match r["relayed"].as_bool() {
                Some(true) => {}
                Some(false) => assert!(r["relayError"].as_str().is_some_and(|e| !e.is_empty()), "a failed relay names why: {v}"),
                None => panic!("a permission ask with a request id reports whether it reached the session: {v}"),
            }
        } else {
            assert_eq!(s, StatusCode::BAD_GATEWAY, "{v}");
            assert_eq!((v["decided"].as_bool(), v["relayed"].as_bool()), (Some(true), Some(false)), "{v}");
            assert!(v["error"].as_str().is_some_and(|e| e.contains("rejected")), "{v}");
        }
        let (dismissed, decision): (i64, Option<String>) = c.query_row("SELECT dismissed, decision FROM cowork_approvals WHERE id = 'per_9'", [], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
        assert_eq!((dismissed, decision.as_deref()), (1, Some("rejected")));
        assert!(collect(&c, "user-a", 30).unwrap().iter().all(|i| i["id"] != "permission:per_9"));
    }

    fn kernel_req(c: &Connection, id: &str, owner: &str, class: &str, assignee: &str, deadline_in_min: i64) {
        let dl = (Utc::now() + Duration::minutes(deadline_in_min)).to_rfc3339();
        c.execute(
            "INSERT INTO approval_requests (request_id, owner_user_id, caller_kind, source_store, run_id, principal, assignee, action_class,
                 action_summary, action_payload, action_hash, deadline, on_expiry, attention_id, check_id, status, token_ttl_secs, created_at)
             VALUES (?1, ?2, 'run', 'kernel', 'run_1', 'agent_1', ?3, ?4, 'Send invoice in_1 for $40.00', '{}', 'sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa', ?5, 'reject', ?6, 'chk_1', 'open', 300, ?7)",
            params![id, owner, assignee, class, dl, format!("att_{id}"), ago(1)],
        )
        .unwrap();
    }

    #[tokio::test]
    async fn kernel_request_is_in_the_feed_with_its_kernel_object() {
        let st = setup().await;
        let c = st.db.connect().unwrap();
        kernel_req(&c, "apr_1", "user-a", "money", "owner", 30);
        kernel_req(&c, "apr_2", "user-a", "file_write", "user-a", 30);
        kernel_req(&c, "apr_other", "user-b", "money", "owner", 30);
        kernel_req(&c, "apr_elsewhere", "user-a", "money", "someone-else", 30);
        let items = collect(&c, "user-a", 30).unwrap();
        let rows: Vec<&Value> = items.iter().filter(|i| i["kind"] == "kernel_approval").collect();
        assert_eq!(rows.len(), 2, "own pending requests only: {items:?}");
        let m = rows.iter().find(|i| i["id"] == "kernel:apr_1").unwrap();
        assert_eq!(m["title"], "Send invoice in_1 for $40.00");
        assert_eq!(m["attentionId"], "att_apr_1");
        assert_eq!(m["actions"], json!(["snooze"]));
        let k = &m["kernel"];
        assert_eq!((k["requestId"].as_str(), k["runId"].as_str(), k["assignee"].as_str(), k["actionClass"].as_str()), (Some("apr_1"), Some("run_1"), Some("owner"), Some("money")));
        assert_eq!((k["actionSummary"].as_str(), k["actionHash"].as_str(), k["humanOnly"].as_bool()), (Some("Send invoice in_1 for $40.00"), Some("sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"), Some(true)));
        assert!(k["deadline"].as_str().is_some());
        let f = rows.iter().find(|i| i["id"] == "kernel:apr_2").unwrap();
        assert_eq!(f["kernel"]["humanOnly"], false);
    }

    #[tokio::test]
    async fn approve_and_dismiss_on_a_kernel_row_answer_409_and_resolve_nothing() {
        let st = setup().await;
        let c = st.db.connect().unwrap();
        kernel_req(&c, "apr_1", "user-a", "money", "owner", 30);
        let app = Router::new().merge(needs_router()).with_state(st.clone());
        for verb in ["approve", "dismiss"] {
            let (s, v) = call(&app, "user-a", &format!("/inbox/kernel:apr_1/{verb}"), json!({})).await;
            assert_eq!(s, StatusCode::CONFLICT, "{verb}: {v}");
            assert_eq!(v["code"], "USE_KERNEL_ROUTE");
            assert_eq!(v["route"], "/api/v1/kernel/approvals/resolve");
        }
        let (s, _) = call(&app, "user-a", "/inbox/kernel:apr_1/approve", json!({ "decision": "deny" })).await;
        assert_eq!(s, StatusCode::CONFLICT);
        let status: String = c.query_row("SELECT status FROM approval_requests WHERE request_id = 'apr_1'", [], |r| r.get(0)).unwrap();
        assert_eq!(status, "open");
        assert!(collect(&c, "user-a", 30).unwrap().iter().any(|i| i["id"] == "kernel:apr_1"), "still in the feed");
        // Snooze is allowed and hides it.
        let (s, _) = call(&app, "user-a", "/inbox/kernel:apr_1/snooze", json!({ "minutes": 10 })).await;
        assert_eq!(s, StatusCode::OK);
        assert!(collect(&c, "user-a", 30).unwrap().iter().all(|i| i["id"] != "kernel:apr_1"));
    }

    #[tokio::test]
    async fn expired_kernel_request_is_not_in_the_feed() {
        let st = setup().await;
        let c = st.db.connect().unwrap();
        kernel_req(&c, "apr_old", "user-a", "money", "owner", -5);
        kernel_req(&c, "apr_new", "user-a", "money", "owner", 30);
        let ids: Vec<String> = collect(&c, "user-a", 30).unwrap().iter().filter(|i| i["kind"] == "kernel_approval").map(|i| i["id"].as_str().unwrap().to_string()).collect();
        assert_eq!(ids, ["kernel:apr_new"]);
        // The direct list agrees with the feed.
        let list = crate::authority::approvals::pending_requests(&c, "user-a", Utc::now()).unwrap();
        assert_eq!(list.len(), 1);
    }

    // ---- plan step 11a: cowork_approvals through the authority kernel

    async fn call_with(app: &Router, user_id: &str, path: &str, body: Value, headers: &[(&str, String)]) -> (StatusCode, Value) {
        let mut req = Request::builder().method("POST").uri(path).header("content-type", "application/json").extension(user(user_id));
        for (k, v) in headers {
            req = req.header(*k, v.as_str());
        }
        let resp = app.clone().oneshot(req.body(Body::from(body.to_string())).unwrap()).await.unwrap();
        let status = resp.status();
        let bytes = axum::body::to_bytes(resp.into_body(), 1 << 20).await.unwrap();
        (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
    }

    const CW_KERNEL_ROWS: &str = "SELECT COUNT(*) FROM approval_requests WHERE source_store = 'cowork' AND source_ref = ?1";
    const CW_KERNEL_APPROVED: &str = "SELECT COUNT(*) FROM approval_requests WHERE source_store = 'cowork' AND source_ref = ?1 AND status = 'approved'";
    const CW_APPROVE_RECEIPTS: &str = "SELECT COUNT(*) FROM kernel_receipts WHERE kind = 'approval' AND decision = 'approve' AND json_extract(payload, '$.request_id') IN (SELECT request_id FROM approval_requests WHERE source_store = 'cowork' AND source_ref = ?1)";

    fn cw_count(c: &Connection, sql: &str, id: &str) -> i64 {
        c.query_row(sql, params![id], |r| r.get(0)).unwrap()
    }

    fn permission_ask(st: &Arc<AppState>, id: &str) {
        let c = st.db.connect().unwrap();
        let content = json!({ "actionId": id, "sessionId": "", "summary": "edit requested by edit", "toolName": "edit", "requestId": id, "details": { "actionType": "edit", "target": "src/a.rs" } }).to_string();
        crate::v1_routes::record_gizzi_permission_ask(&c, "user-a", id, &content).unwrap();
        crate::authority::adapters::cowork::link_row(&st.db, id);
    }

    /// A person approving a coding-session ask from the inbox resolves its kernel row: one
    /// `approval_requests` row, one approve receipt (whatever happens to the gizzi relay).
    #[tokio::test]
    async fn cowork_inbox_approve_writes_one_kernel_row_and_one_receipt() {
        let st = setup().await;
        permission_ask(&st, "per_k1");
        let c = st.db.connect().unwrap();
        assert_eq!(cw_count(&c, CW_KERNEL_ROWS, "per_k1"), 1, "create opened one kernel request");
        let app = Router::new().merge(needs_router()).with_state(st.clone());
        let proof = crate::subscription_routes::test_desktop_proof();
        let (s, v) = call_with(&app, "user-a", "/inbox/permission:per_k1/approve", json!({}), &[("x-allternit-human-proof", proof)]).await;
        assert!(s == StatusCode::OK || s == StatusCode::BAD_GATEWAY, "{s} {v}");
        assert_eq!(cw_count(&c, CW_KERNEL_ROWS, "per_k1"), 1);
        assert_eq!(cw_count(&c, CW_KERNEL_APPROVED, "per_k1"), 1);
        assert_eq!(cw_count(&c, CW_APPROVE_RECEIPTS, "per_k1"), 1);
    }

    /// An agent credential deciding a cowork card is refused with 403; the card stays open and
    /// the kernel row unresolved.
    #[tokio::test]
    async fn cowork_inbox_refuses_agent_credentials() {
        let st = setup().await;
        permission_ask(&st, "per_k2");
        let app = Router::new().merge(needs_router()).with_state(st.clone());
        let (s, v) = call_with(&app, "user-a", "/inbox/permission:per_k2/approve", json!({}), &[("x-allternit-agent-id", "agent_1".into())]).await;
        assert_eq!(s, StatusCode::FORBIDDEN, "{v}");
        let c = st.db.connect().unwrap();
        let dismissed: i64 = c.query_row("SELECT dismissed FROM cowork_approvals WHERE id = 'per_k2'", [], |r| r.get(0)).unwrap();
        assert_eq!(dismissed, 0);
        assert_eq!(cw_count(&c, CW_KERNEL_APPROVED, "per_k2"), 0);
        assert_eq!(cw_count(&c, CW_APPROVE_RECEIPTS, "per_k2"), 0);
    }

    /// The gateway `approval` item in the inbox: a machine credential is refused before the
    /// gateway row or its kernel row move.
    #[tokio::test]
    async fn gateway_inbox_item_refuses_agent_credentials() {
        let st = setup().await;
        let c = st.db.connect().unwrap();
        thread(&c, "t-k", "bot-a", "user-a", "needs_you", "");
        let cx = crate::gateway_runner::Cx { owner: "user-a".into(), thread_id: "t-k".into(), bot_id: "bot-a".into(), generation: 1, session_id: String::new(), exec: json!({}) };
        let aid = crate::gateway_runner::create_approval(&st.db, &cx, "allternit", "post to slack", None, json!({ "text": "hi" }), None).unwrap_or_else(|_| panic!("create_approval"));
        let app = Router::new().merge(needs_router()).with_state(st.clone());
        let (s, v) = call_with(&app, "user-a", &format!("/inbox/approval:{aid}/approve"), json!({}), &[("x-allternit-agent-id", "agent_1".into())]).await;
        assert_eq!(s, StatusCode::FORBIDDEN, "{v}");
        let state: String = c.query_row("SELECT state FROM gateway_approvals WHERE id = ?1", params![aid], |r| r.get(0)).unwrap();
        assert_eq!(state, "pending");
        let approved: i64 = c.query_row("SELECT COUNT(*) FROM approval_requests WHERE source_store = 'gateway' AND source_ref = ?1 AND status = 'approved'", params![aid], |r| r.get(0)).unwrap();
        assert_eq!(approved, 0);
    }

    fn ready_card() -> String {
        json!({"version":1,"template":"quick-answer","title":"ALT-218","data":{"text":"Needs an owner."},
            "answerLine":"Assign Dana and set Thursday?",
            "actions":[
                {"id":"apply","label":"Apply changes","role":"primary","kind":"mutation","serverId":"linear","tool":"update_issue","args":{"id":"ALT-218"}},
                {"id":"later","label":"Later","role":"later","kind":"inbox"}
            ]})
        .to_string()
    }

    fn draft<'a>(title: &'a str, card: Option<&'a str>) -> ReadyDraft<'a> {
        ReadyDraft {
            bot_id: Some("bot-a"),
            title,
            body: "Assign Dana",
            source: "linear",
            card,
            ..Default::default()
        }
    }

    #[tokio::test]
    async fn ready_seq_is_monotonic_per_owner_and_past_the_seen_marker() {
        let st = setup().await;
        let c = st.db.connect().unwrap();
        let seqs: Vec<i64> = (0..3)
            .map(|n| {
                insert_ready_action(&c, "user-a", &draft(&format!("d{n}"), None))
                    .unwrap()
                    .1
            })
            .collect();
        assert_eq!(seqs, [1, 2, 3]);
        // Another owner counts on its own.
        assert_eq!(
            insert_ready_action(&c, "user-b", &draft("b", None))
                .unwrap()
                .1,
            1
        );
        // A closed draft keeps its seq taken.
        c.execute("UPDATE inbox_items SET status = 'approved' WHERE type = 'ready_action' AND user_id = 'user-a'", []).unwrap();
        assert_eq!(
            insert_ready_action(&c, "user-a", &draft("d3", None))
                .unwrap()
                .1,
            4
        );
        // Even with the rows gone, a new draft lands past the seen marker.
        mark_ready_seen(&c, "user-a", 4).unwrap();
        c.execute(
            "DELETE FROM inbox_items WHERE type = 'ready_action' AND user_id = 'user-a'",
            [],
        )
        .unwrap();
        assert_eq!(
            insert_ready_action(&c, "user-a", &draft("d4", None))
                .unwrap()
                .1,
            5
        );
    }

    #[tokio::test]
    async fn seen_marker_never_moves_back() {
        let st = setup().await;
        let c = st.db.connect().unwrap();
        assert_eq!(ready_seen_seq(&c, "user-a").unwrap(), 0);
        for n in 0..3 {
            insert_ready_action(&c, "user-a", &draft(&format!("d{n}"), None)).unwrap();
        }
        assert_eq!(mark_ready_seen(&c, "user-a", 2).unwrap(), 2);
        assert_eq!(mark_ready_seen(&c, "user-a", 1).unwrap(), 2);
        assert_eq!(mark_ready_seen(&c, "user-a", -5).unwrap(), 2);
        // Never past the highest seq given (a bogus seq cannot hide later drafts).
        assert_eq!(mark_ready_seen(&c, "user-a", i64::MAX).unwrap(), 3);
        assert_eq!(ready_seen_seq(&c, "user-b").unwrap(), 0);
        // The route answers the stored marker.
        let app = needs_router().with_state(st.clone());
        let (s, v) = call(&app, "user-a", "/inbox/ready/seen", json!({ "seq": 1 })).await;
        assert_eq!((s, v["seenSeq"].as_i64()), (StatusCode::OK, Some(3)));
    }

    #[tokio::test]
    async fn ready_shows_only_when_something_new_arrived() {
        let st = setup().await;
        let c = st.db.connect().unwrap();
        let counts =
            |c: &Connection| ready_counts(c, "user-a", &collect(c, "user-a", 30).unwrap()).unwrap();
        assert!(!counts(&c).should_show());
        insert_ready_action(&c, "user-a", &draft("d1", None)).unwrap();
        insert_ready_action(&c, "user-a", &draft("d2", None)).unwrap();
        assert_eq!(
            counts(&c),
            ReadyCounts {
                count: 2,
                newest_seq: 2,
                seen_seq: 0
            }
        );
        assert!(counts(&c).should_show());
        // Skip: seen moves to the newest shown, the sequence hides with items still open.
        mark_ready_seen(&c, "user-a", 2).unwrap();
        assert_eq!(counts(&c).count, 2);
        assert!(!counts(&c).should_show());
        // Something new arrives: it shows again.
        insert_ready_action(&c, "user-a", &draft("d3", None)).unwrap();
        assert!(counts(&c).should_show());
        // All answered: nothing open, nothing shows even below the marker.
        mark_ready_seen(&c, "user-a", 3).unwrap();
        c.execute(
            "UPDATE inbox_items SET status = 'approved' WHERE type = 'ready_action'",
            [],
        )
        .unwrap();
        assert_eq!(
            counts(&c),
            ReadyCounts {
                count: 0,
                newest_seq: 0,
                seen_seq: 3
            }
        );
        assert!(!counts(&c).should_show());
    }

    #[tokio::test]
    async fn scope_ready_keeps_only_ready_items_with_card_and_seq() {
        let st = setup().await;
        let c = st.db.connect().unwrap();
        thread(&c, "t1", "bot-a", "user-a", "needs_you", "decide");
        let card = ready_card();
        let (rid, seq) =
            insert_ready_action(&c, "user-a", &draft("Assign ALT-218", Some(&card))).unwrap();
        let all = collect(&c, "user-a", 30).unwrap();
        assert_eq!(kinds(&all), ["ready_action", "thread"]);
        let v = ready_response(&c, "user-a", all).unwrap();
        let items = v["items"].as_array().unwrap();
        assert_eq!(items.len(), 1);
        let it = &items[0];
        assert_eq!(it["id"], format!("ready:{rid}"));
        assert_eq!(
            (it["ready"].as_bool(), it["readySeq"].as_i64()),
            (Some(true), Some(seq))
        );
        assert_eq!(it["card"]["actions"][0]["tool"], "update_issue");
        assert_eq!(it["primary"]["label"], "Apply changes");
        assert_eq!(it["approveInline"], false);
        assert!(it["contentHash"].as_str().is_some_and(|h| h.len() == 32));
        assert_eq!(
            v["ready"],
            json!({ "count": 1, "newestSeq": seq, "seenSeq": 0 })
        );
        // The whole inbox still lists it (older clients see one more kind, nothing else changes).
        assert!(collect(&c, "user-b", 30)
            .unwrap()
            .iter()
            .all(|i| i["kind"] != READY_KIND));
    }

    #[tokio::test]
    async fn a_card_the_contract_refuses_is_not_stored() {
        let st = setup().await;
        let c = st.db.connect().unwrap();
        assert!(insert_ready_action(&c, "user-a", &draft("bad", Some("{\"version\":9}"))).is_err());
        assert!(insert_ready_action(&c, "user-a", &draft("bad", Some("not json"))).is_err());
        let n: i64 = c
            .query_row(
                "SELECT COUNT(*) FROM inbox_items WHERE type = 'ready_action'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(n, 0);
    }

    #[tokio::test]
    async fn approve_ready_checks_the_content_hash_and_closes_it() {
        let st = setup().await;
        let card = ready_card();
        let (rid, hash) = {
            let c = st.db.connect().unwrap();
            let (rid, _) =
                insert_ready_action(&c, "user-a", &draft("Assign ALT-218", Some(&card))).unwrap();
            let h = collect(&c, "user-a", 30).unwrap()[0]["contentHash"]
                .as_str()
                .unwrap()
                .to_string();
            (rid, h)
        };
        let app = needs_router().with_state(st.clone());
        let path = format!("/inbox/ready:{rid}/approve");
        let (s, v) = call(&app, "user-b", &path, json!({ "contentHash": hash })).await;
        assert_eq!(s, StatusCode::NOT_FOUND, "{v}");
        let (s, v) = call(&app, "user-a", &path, json!({ "contentHash": "stale" })).await;
        assert_eq!(
            (s, v["code"].as_str()),
            (StatusCode::CONFLICT, Some("CHANGED"))
        );
        let (s, v) = call(&app, "user-a", &path, json!({ "contentHash": hash })).await;
        assert_eq!(s, StatusCode::OK, "{v}");
        assert_eq!(v["result"]["state"], "approved");
        let c = st.db.connect().unwrap();
        let status: String = c
            .query_row(
                "SELECT status FROM inbox_items WHERE id = ?1",
                params![rid],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(status, "approved");
        assert!(collect(&c, "user-a", 30).unwrap().is_empty());
        let (s, _) = call(&app, "user-a", &path, json!({})).await;
        assert_eq!(s, StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn a_staged_write_shows_once_and_comes_back_when_the_draft_is_dismissed() {
        let st = setup().await;
        let rid = {
            let c = st.db.connect().unwrap();
            thread(&c, "t1", "bot-a", "user-a", "idle", "");
            c.execute("INSERT INTO gateway_approvals (id, owner, thread_id, bot_id, authority, action, detail_json, state, created_at) VALUES ('ap1','user-a','t1','bot-a','allternit','update_issue','{}','pending',?1)", params![ago(2)]).unwrap();
            let d = ReadyDraft {
                approval_id: Some("ap1"),
                ..draft("Assign ALT-218", None)
            };
            let (rid, _) = insert_ready_action(&c, "user-a", &d).unwrap();
            let ids: Vec<_> = collect(&c, "user-a", 30)
                .unwrap()
                .iter()
                .map(|i| i["id"].as_str().unwrap().to_string())
                .collect();
            assert_eq!(ids, [format!("ready:{rid}")]);
            rid
        };
        let app = needs_router().with_state(st.clone());
        let (s, _) = call(
            &app,
            "user-a",
            &format!("/inbox/ready:{rid}/dismiss"),
            json!({}),
        )
        .await;
        assert_eq!(s, StatusCode::OK);
        let c = st.db.connect().unwrap();
        let ids: Vec<_> = collect(&c, "user-a", 30)
            .unwrap()
            .iter()
            .map(|i| i["id"].as_str().unwrap().to_string())
            .collect();
        assert_eq!(ids, ["approval:ap1"]);
    }

    fn v2(c: &Connection) -> Value {
        ready_response_v2(c, "user-a", collect(c, "user-a", 30).unwrap()).unwrap()
    }

    fn seq_of(v: &Value, id: &str) -> Option<i64> {
        v["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|i| i["id"] == id)
            .and_then(|i| i["readySeq"].as_i64())
    }

    #[tokio::test]
    async fn ready_v2_gives_each_item_exactly_one_seq() {
        let st = setup().await;
        let c = st.db.connect().unwrap();
        let (rid, rseq) = insert_ready_action(&c, "user-a", &draft("d1", None)).unwrap();
        thread(&c, "t1", "bot-a", "user-a", "needs_you", "decide");
        thread(&c, "t2", "bot-a", "user-a", "review", "");
        let first = v2(&c);
        let items = first["items"].as_array().unwrap();
        assert_eq!(kinds(items), ["ready_action", "thread", "thread"]);
        assert_eq!(first["kinds"].as_array().unwrap().len(), 9);
        let ready_id = format!("ready:{rid}");
        assert_eq!(seq_of(&first, &ready_id), Some(rseq));
        let mut seqs: Vec<i64> = items
            .iter()
            .map(|i| i["readySeq"].as_i64().unwrap())
            .collect();
        seqs.sort();
        assert_eq!(seqs, [1, 2, 3]);
        for it in items {
            let want = if it["kind"] == "thread" {
                "reply"
            } else {
                "approve"
            };
            assert_eq!(
                (it["ready"].as_bool(), it["readyAnswer"].as_str()),
                (Some(true), Some(want)),
                "{it}"
            );
        }
        assert_eq!(
            first["ready"],
            json!({ "count": 3, "newestSeq": 3, "seenSeq": 0 })
        );
        // A second read gives the same seqs: no item takes a second one.
        let again = v2(&c);
        for id in [ready_id.as_str(), "thread:t1", "thread:t2"] {
            assert_eq!(seq_of(&again, id), seq_of(&first, id), "{id}");
        }
        let rows: i64 = c
            .query_row("SELECT COUNT(*) FROM inbox_ready_seq WHERE owner = 'user-a' AND item_id LIKE 'thread:%'", [], |r| r.get(0))
            .unwrap();
        assert_eq!(rows, 2);
        assert_eq!(ready_answer("kernel_approval"), "resolve");
        assert_eq!(ready_answer("memory_import"), "open");
    }

    #[tokio::test]
    async fn ready_v2_reopened_item_gets_a_higher_seq() {
        let st = setup().await;
        let c = st.db.connect().unwrap();
        thread(&c, "t1", "bot-a", "user-a", "needs_you", "decide");
        assert_eq!(seq_of(&v2(&c), "thread:t1"), Some(1));
        thread(&c, "t2", "bot-a", "user-a", "needs_you", "decide");
        assert_eq!(seq_of(&v2(&c), "thread:t2"), Some(2));
        // t2 (the highest seq) closes: its ledger row goes.
        c.execute("UPDATE bot_threads SET status = 'idle' WHERE id = 't2'", [])
            .unwrap();
        assert_eq!(seq_of(&v2(&c), "thread:t2"), None);
        // It opens again: a new seq above every seq given, not its old 2 again.
        c.execute(
            "UPDATE bot_threads SET status = 'needs_you' WHERE id = 't2'",
            [],
        )
        .unwrap();
        let v = v2(&c);
        assert_eq!(
            (seq_of(&v, "thread:t1"), seq_of(&v, "thread:t2")),
            (Some(1), Some(3))
        );
    }

    #[tokio::test]
    async fn ready_v2_item_opened_after_the_seen_marker_still_shows() {
        let st = setup().await;
        let c = st.db.connect().unwrap();
        insert_ready_action(&c, "user-a", &draft("d1", None)).unwrap();
        insert_ready_action(&c, "user-a", &draft("d2", None)).unwrap();
        let shows = |v: &Value| {
            serde_json::from_value::<ReadyCounts>(v["ready"].clone())
                .unwrap()
                .should_show()
        };
        assert!(shows(&v2(&c)));
        // Skip: the marker moves to the newest shown, the sequence hides.
        assert_eq!(mark_ready_seen(&c, "user-a", 2).unwrap(), 2);
        assert!(!shows(&v2(&c)));
        // A bot thread starts waiting on the owner: it lands past the marker and shows.
        thread(&c, "t1", "bot-a", "user-a", "needs_you", "decide");
        let v = v2(&c);
        assert_eq!(seq_of(&v, "thread:t1"), Some(3));
        assert_eq!(
            v["ready"],
            json!({ "count": 3, "newestSeq": 3, "seenSeq": 2 })
        );
        assert!(shows(&v));
    }

    #[tokio::test]
    async fn ready_seen_marker_covers_both_counters() {
        let st = setup().await;
        let c = st.db.connect().unwrap();
        thread(&c, "t1", "bot-a", "user-a", "needs_you", "decide");
        thread(&c, "t2", "bot-a", "user-a", "needs_you", "decide");
        v2(&c);
        // Only ledger seqs exist: the marker still moves to them.
        assert_eq!(mark_ready_seen(&c, "user-a", 2).unwrap(), 2);
        // One counter: a ready draft lands past the ledger seqs and the marker.
        assert_eq!(
            insert_ready_action(&c, "user-a", &draft("d1", None))
                .unwrap()
                .1,
            3
        );
        assert_eq!(next_ready_seq(&c, "user-a").unwrap(), 4);
        thread(&c, "t3", "bot-a", "user-a", "needs_you", "decide");
        assert_eq!(seq_of(&v2(&c), "thread:t3"), Some(4));
        // The clamp is the highest seq of either counter (ledger 4 > ready_action 3).
        assert_eq!(mark_ready_seen(&c, "user-a", i64::MAX).unwrap(), 4);
        assert!(
            !serde_json::from_value::<ReadyCounts>(v2(&c)["ready"].clone())
                .unwrap()
                .should_show()
        );
    }
}
