//! Mail and calendar accounts for apps and agents: one bridge, one gate.
//!
//! Gmail, Outlook, other mail (IMAP/SMTP) and Google Calendar live in the
//! open-connector sidecar, not in `mcp_connectors`. Three paths run their
//! actions, and each calls [`authorize`] first:
//! - `POST /api/mcp/apps` with `connectorId` = one of [`SERVICES`] (an app page,
//!   through its host): [`app_bridge`];
//! - `/connectors/mcp` and `/internal/connectors/mcp` (agents):
//!   `connector_routes::proxy_mcp_value`;
//! - `POST /connectors/:id/execute`: `connector_routes::execute_sidecar`.
//!
//! The gate, in order:
//! 1. **Class.** The server sorts every action into read, reversible or send
//!    ([`classify`]). An action it does not know is a send.
//! 2. **Level.** What agents may do with this account
//!    (`connector_account_access`, V349): off, read, draft, ask. No row = ask.
//!    A request that carries the person's own proof has no level check.
//! 3. **Approval.** Every send, whoever asks, and every call a team rule
//!    matches (`approval_rules`), needs an approved `cowork_approvals` row made
//!    for exactly this account, action and contents. It is used once, and the
//!    person's own approval lasts [`APPROVAL_TTL_MINUTES`].
//!
//! **Nobody approves their own send.** The ask names its approver in
//! `approver_user_id`, so `POST /cowork/approvals` accepts an approval only with
//! that person's session proof (`cowork_routes::routed_decider`); an agent's
//! credentials are refused there. An app page has no route to that endpoint: the
//! bridge offers it connector actions only. An approval opened for an app is
//! spent only by a request that carries the person's proof and names it, so an
//! agent cannot use it during the app's Undo window.
//!
//! The approval is spent *before* the provider is called. It is given back only
//! when the provider clearly refused ([`Permit::settle`]); after a timeout it
//! stays spent, because the message may have gone out. An agent that repeats a
//! send that ran is refused for a day ([`already_ran`]): it cannot tell a lost
//! answer from a failure.
//!
//! **An answer is final** ([`decide_again`]), except that a yes can be taken back
//! until it is spent. Spending it and taking it back are each one conditional
//! update of the same row, so exactly one wins.
//!
//! **Attachments** are approved by name, type, size and SHA-256 ([`shown_args`]);
//! the approval covers the bytes, but they are never stored or shown.
//!
//! **Replies** name only the message they answer. [`read_reply`] asks the provider who gets the
//! reply; that is shown, covered by the approval, and handed back with the send
//! ([`Permit::pin`]), which the provider refuses when it would go to anyone else.
//!
//! **Automation tasks** ask on their own review (`flow/approvals.rs`) and use this file for the
//! account, its level and what a reply or stored draft would send ([`task_access`], [`task_lookup`]).
//!
//! A person who sends an agent's draft themself closes its ask
//! ([`close_ask_route`]), and the agent is told not to send it again.

use axum::{
    extract::{Extension, Path, State},
    http::{header, HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use rusqlite::{params, Connection, OptionalExtension};
use serde::Deserialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::sync::Arc;
use std::time::Duration;
use tracing::warn;

use crate::connector_routes::{load_accounts, pick_account, AccountRow};
use crate::db::DbHandle;
use crate::mcp_apps::AppsError;
use crate::open_connector_proxy as sidecar;
use crate::team_store::{self, AppKind, ApprovalRouting, NewRoutedApproval};
use crate::AppState;

/// How long the person's own approval of a send can be used.
pub(crate) const APPROVAL_TTL_MINUTES: i64 = 5;
/// `cowork_approvals.source` of the asks opened here.
pub(crate) const ASK_SOURCE: &str = "mail-send";
/// Most asks one user can have waiting, so a looping agent cannot flood them.
const MAX_WAITING: i64 = 25;
/// Files on one message, together, before base64. The lowest limit the providers document
/// (Gmail and Outlook.com accounts: 25 MB); the providers check it again.
pub(crate) const MAX_ATTACHMENT_BYTES: usize = 25 * 1024 * 1024;
const MAX_ATTACHMENTS: usize = 20;
/// Body limit of `POST /api/mcp/apps`: the largest attachments as base64, plus the message.
pub(crate) const MAX_APP_REQUEST_BYTES: usize = MAX_ATTACHMENT_BYTES / 3 * 4 + 2 * 1024 * 1024;
/// A provider call that carries files needs longer than the proxy's usual 30 seconds. So does every
/// send: giving up early leaves nobody knowing whether it went out.
const FILE_CALL_TIMEOUT: Duration = Duration::from_secs(180);
const EVENT_READ_TIMEOUT: Duration = Duration::from_secs(30);
/// Contents larger than this cannot be shown in full, so they cannot be approved.
pub(crate) const MAX_REVIEW_BYTES: usize = 512 * 1024;
/// `:conn_id` in the access route for the connector-wide default.
const DEFAULT_ACCOUNT: &str = "default";

// ── Services and actions ─────────────────────────────────────────────────────

/// `(id, name)`; the id is the sidecar's service id.
const SERVICES: [(&str, &str); 4] =
    [("gmail", "Gmail"), ("outlook", "Outlook"), ("generic_email", "Other mail"), ("googlecalendar", "Google Calendar")];

/// The gated service a connector id names, in either spelling
/// (`generic-email` in the catalog, `generic_email` in the sidecar).
pub(crate) fn service(connector_id: &str) -> Option<&'static str> {
    let id = sidecar::sidecar_id(connector_id);
    SERVICES.iter().map(|(s, _)| *s).find(|s| *s == id)
}

pub(crate) fn service_name(service: &str) -> &'static str {
    SERVICES.iter().find(|(s, _)| *s == service).map_or("Mail", |(_, n)| n)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Class {
    Read,
    /// Changes something the person can put back, and nobody else sees it.
    Reversible,
    /// Reaches someone else, cannot be undone, or is not known here.
    Send,
}

impl Class {
    fn as_str(self) -> &'static str {
        match self {
            Class::Read => "read",
            Class::Reversible => "reversible",
            Class::Send => "send",
        }
    }
}

const READS: &[(&str, &[&str])] = &[
    (
        "gmail",
        &[
            "search_threads", "list_threads", "fetch_emails", "get_message", "fetch_message_by_message_id",
            "fetch_message_by_thread_id", "get_profile", "list_drafts", "get_draft", "list_labels", "get_label",
            "list_history", "list_filters", "get_filter", "get_language_settings", "get_vacation_settings",
            "get_auto_forwarding", "list_forwarding_addresses", "settings_get_imap", "settings_get_pop", "get_attachment",
            "resolve_reply",
        ],
    ),
    (
        "outlook",
        &[
            "get_profile", "list_mail_folders", "list_messages", "get_message", "list_attachments", "get_attachment",
            "get_mailbox_settings", "list_events_all_calendars", "get_event", "resolve_reply",
        ],
    ),
    ("generic_email", &["list_folders", "list_messages", "get_message", "search_messages", "get_attachment", "resolve_reply"]),
    (
        "googlecalendar",
        &[
            "list_calendars", "get_calendar_list_entry", "get_calendar", "list_events", "list_events_all_calendars",
            "get_event", "list_event_instances", "sync_events", "free_busy_query", "find_free_slots", "find_event",
            "list_settings", "get_setting", "list_acl", "get_acl_rule",
        ],
    ),
];

const REVERSIBLE: &[(&str, &[&str])] = &[
    (
        "gmail",
        &[
            "create_draft", "create_email_draft", "update_draft", "create_label", "patch_label", "update_label",
            "add_label_to_email", "batch_modify_messages", "modify_thread_labels", "move_to_trash", "untrash_message",
            "move_thread_to_trash", "untrash_thread",
        ],
    ),
    ("outlook", &["create_draft", "update_draft", "move_message", "set_message_state", "create_event", "patch_event", "delete_event"]),
    ("generic_email", &["move_message", "set_message_state"]),
    ("googlecalendar", &["create_event", "update_event", "patch_event", "delete_event", "move_event"]),
];

/// Replies, with the arguments that decide who gets them (the input of `resolve_reply`).
const REPLIES: &[(&str, &str, &[&str])] = &[
    ("gmail", "reply_email", &["threadId", "messageId"]),
    ("gmail", "reply_to_thread", &["threadId", "to", "recipientEmail", "extraRecipients", "cc", "bcc"]),
    ("outlook", "reply_email", &["messageId", "toRecipients", "ccRecipients", "bccRecipients"]),
    ("generic_email", "reply_to_message", &["folder", "id", "replyAll"]),
];

/// The argument that carries the approved reply to the provider. Set here, never by a caller.
pub(crate) const APPROVED_REPLY: &str = "approvedReply";

fn reply_fields(service: &str, action: &str) -> Option<&'static [&'static str]> {
    REPLIES.iter().find(|(s, a, _)| *s == service && *a == action).map(|(_, _, fields)| *fields)
}

/// A send whose arguments only point at what goes out: a reply or a stored draft.
pub(crate) fn sends_by_reference(service: &str, action: &str) -> bool {
    action == "send_draft" || reply_fields(service, action).is_some()
}

/// Event changes that touch an event that may already have guests.
const EVENT_EDITS: [&str; 4] = ["update_event", "patch_event", "delete_event", "move_event"];

fn listed(table: &[(&str, &[&str])], service: &str, action: &str) -> bool {
    table.iter().any(|(s, names)| *s == service && names.contains(&action))
}

/// Whether these event arguments invite anyone. A value of an unexpected shape counts as guests.
fn names_guests(args: &Value) -> bool {
    [args, &args["event"]].iter().any(|v| {
        ["attendees", "attendeesToAdd"].iter().any(|k| match &v[*k] {
            Value::Null => false,
            Value::Array(list) => !list.is_empty(),
            _ => true,
        })
    })
}

/// The class of one action. `existing_guests`: for an edit, whether the stored event has guests
/// (`None` = not looked up).
pub(crate) fn classify(service: &str, action: &str, args: &Value, existing_guests: Option<bool>) -> Class {
    if listed(READS, service, action) {
        return Class::Read;
    }
    if !listed(REVERSIBLE, service, action) || names_guests(args) || existing_guests == Some(true) {
        return Class::Send;
    }
    Class::Reversible
}

// ── Levels ───────────────────────────────────────────────────────────────────

/// What agents may do with one account. There is no level that sends alone.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Level {
    Off,
    Read,
    /// Read, organise and write drafts.
    Draft,
    /// Draft, plus sends the person approves one by one.
    Ask,
}

impl Level {
    fn as_str(self) -> &'static str {
        match self {
            Level::Off => "off",
            Level::Read => "read",
            Level::Draft => "draft",
            Level::Ask => "ask",
        }
    }

    fn allows(self, class: Class) -> bool {
        match class {
            Class::Read => self >= Level::Read,
            Class::Reversible => self >= Level::Draft,
            Class::Send => self == Level::Ask,
        }
    }
}

/// The account's own level, else the connector-wide default, else [`Level::Ask`].
/// A stored value that cannot be read is `Off`.
fn level_for(conn: &Connection, user_id: &str, service: &str, connection_id: &str) -> rusqlite::Result<Level> {
    let stored: Option<String> = conn
        .query_row(
            "SELECT level FROM connector_account_access
             WHERE user_id = ?1 AND connector_id = ?2 AND connection_id IN (?3, '')
             ORDER BY connection_id DESC LIMIT 1",
            params![user_id, service, connection_id],
            |r| r.get(0),
        )
        .optional()?;
    Ok(match stored.as_deref() {
        None | Some("ask") => Level::Ask,
        Some("draft") => Level::Draft,
        Some("read") => Level::Read,
        Some(_) => Level::Off,
    })
}

/// Drop an account's level with the account.
pub(crate) fn forget_access(conn: &Connection, user_id: &str, connector_id: &str, connection_id: &str) -> rusqlite::Result<()> {
    if let Some(service) = service(connector_id) {
        conn.execute(
            "DELETE FROM connector_account_access WHERE user_id = ?1 AND connector_id = ?2 AND connection_id = ?3",
            params![user_id, service, connection_id],
        )?;
    }
    Ok(())
}

/// Add each account's `access` level to an accounts answer, and `access_default` for accounts
/// without a level of their own. Connectors without levels are left as they are.
pub(crate) fn add_access(conn: &Connection, user_id: &str, connector_id: &str, body: &mut Value) -> rusqlite::Result<()> {
    let Some(service) = service(connector_id) else { return Ok(()) };
    body["access_default"] = json!(level_for(conn, user_id, service, "")?.as_str());
    if let Some(accounts) = body.get_mut("accounts").and_then(Value::as_array_mut) {
        for account in accounts {
            let id = account["id"].as_str().unwrap_or_default().to_string();
            account["access"] = json!(level_for(conn, user_id, service, &id)?.as_str());
        }
    }
    Ok(())
}

// ── Who is asking ────────────────────────────────────────────────────────────

/// The path a call came in on. An approval works only on the path it was opened for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Surface {
    App,
    Agent,
    Api,
}

impl Surface {
    fn as_str(self) -> &'static str {
        match self {
            Surface::App => "app",
            Surface::Agent => "agent",
            Surface::Api => "api",
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) struct Actor {
    pub user_id: String,
    pub surface: Surface,
    /// The request carries this user's own session proof ([`person_at`]).
    pub person: bool,
    /// `agents.id` of the acting bot, when known: its team rules apply too.
    pub bot_id: Option<String>,
}

/// Whether the person `user_id` made this request themself: no machine
/// credential, not an outside client, not a sandboxed page (`Origin: null`), and
/// a valid session or Desktop window proof.
pub(crate) async fn person_at(state: &AppState, headers: &HeaderMap, api_credential: bool, outside_client: bool, user_id: &str) -> bool {
    let sandboxed = headers.get(header::ORIGIN).is_some_and(|o| o.as_bytes() == b"null");
    if outside_client || sandboxed || crate::authority::routes::machine_marker(headers, api_credential, user_id).is_some() {
        return false;
    }
    crate::subscription_routes::person_proof(state, headers, user_id).await.is_ok()
}

/// The acting bot a trusted runtime names on its request.
pub(crate) fn bot_header(headers: &HeaderMap) -> Option<String> {
    let id = headers.get("x-allternit-agent-id")?.to_str().ok()?.trim();
    (!id.is_empty()).then(|| id.to_string())
}

// ── Accounts ─────────────────────────────────────────────────────────────────

/// Which account a call wants. An explicit choice that matches nothing is an error.
#[derive(Debug, Clone, Default)]
pub(crate) struct Pick {
    pub connection_id: Option<String>,
    pub account: Option<String>,
    /// The bot's bound connection; ignored when it belongs to another connector.
    pub bound: Option<String>,
}

#[derive(Debug, Clone)]
pub(crate) struct Account {
    pub service: &'static str,
    /// `connector_connections.id`; "" for a sign-in with no account row.
    pub connection_id: String,
    /// The sidecar connection name the action runs under.
    pub alias: String,
    pub label: String,
}

/// The user's account rows for a service, under whichever spelling they were stored.
fn account_rows(conn: &Connection, user_id: &str, service: &str) -> rusqlite::Result<Vec<AccountRow>> {
    let mut rows = load_accounts(conn, service, user_id)?;
    if let Some(catalog) = sidecar::allternit_id(service).filter(|c| c != service) {
        rows.extend(load_accounts(conn, &catalog, user_id)?);
    }
    Ok(rows)
}

fn resolve_account(conn: &Connection, user_id: &str, service: &'static str, pick: &Pick) -> rusqlite::Result<Result<Account, Refusal>> {
    let rows = account_rows(conn, user_id, service)?;
    let bound = pick.bound.as_deref().filter(|b| pick.account.is_none() && rows.iter().any(|r| r.id == *b));
    let Ok(row) = pick_account(&rows, pick.connection_id.as_deref().or(bound), pick.account.as_deref()) else {
        let names: Vec<String> = rows.iter().map(AccountRow::display).collect();
        let connected = if names.is_empty() { "none".to_string() } else { names.join(", ") };
        let mut refusal = Refusal::new(
            StatusCode::NOT_FOUND,
            "account_not_found",
            format!("No {} account matches. Connected: {connected}.", service_name(service)),
        );
        refusal.accounts = Some(names);
        return Ok(Err(refusal));
    };
    let Some(row) = row else {
        return Ok(Ok(Account { service, connection_id: String::new(), alias: user_id.to_string(), label: service_name(service).to_string() }));
    };
    let auth: String = conn.query_row("SELECT auth_type FROM connector_connections WHERE id = ?1", params![row.id], |r| r.get(0))?;
    if matches!(auth.as_str(), "managed" | "official_mcp") {
        return Ok(Err(Refusal::new(
            StatusCode::CONFLICT,
            "managed_use_mcp",
            format!("{} is signed in through its own MCP server, which this action can't use. Add the account again in Connections.", row.display()),
        )));
    }
    Ok(Ok(Account { service, connection_id: row.id.clone(), alias: row.sidecar_name(user_id), label: row.display() }))
}

// ── Refusals ─────────────────────────────────────────────────────────────────

/// One approval a refused call is waiting for.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Ask {
    pub id: String,
    pub approver_user_id: String,
    /// The team rule that asks, as a sentence. `None` for the person's own approval of a send.
    pub rule_text: Option<String>,
}

#[derive(Debug, Clone)]
pub(crate) struct Refusal {
    pub status: StatusCode,
    pub code: &'static str,
    pub message: String,
    pub asks: Vec<Ask>,
    /// For an app's host: what the person must see before approving.
    review: Option<Value>,
    /// With `account_not_found`: the names that would have matched.
    accounts: Option<Vec<String>>,
    /// With `ask_closed`: how it was closed, and whether a send has used it.
    closed: Option<(&'static str, bool)>,
}

impl Refusal {
    fn new(status: StatusCode, code: &'static str, message: impl Into<String>) -> Self {
        Refusal { status, code, message: message.into(), asks: Vec::new(), review: None, accounts: None, closed: None }
    }

    fn store(e: impl std::fmt::Display) -> Self {
        warn!(error = %e, "mail gate: the store could not be read; call refused");
        Refusal::new(StatusCode::SERVICE_UNAVAILABLE, "mail_gate_unavailable", "Mail access could not be checked. Try again.")
    }

    pub(crate) fn to_json(&self) -> Value {
        let mut v = json!({ "error": self.code, "code": self.code, "message": self.message });
        if let Some(first) = self.asks.first() {
            v["approvalId"] = json!(first.id);
            v["approvals"] = self
                .asks
                .iter()
                .map(|a| json!({ "id": a.id, "approverUserId": a.approver_user_id, "ruleText": a.rule_text }))
                .collect();
        }
        if let Some(accounts) = &self.accounts {
            v["accounts"] = json!(accounts);
        }
        if let Some(review) = &self.review {
            v["review"] = review.clone();
        }
        if let Some((decision, used)) = self.closed {
            v["decision"] = json!(decision);
            v["used"] = json!(used);
        }
        v
    }

    /// As an MCP tool result.
    pub(crate) fn to_tool_result(&self) -> Value {
        json!({ "content": [{ "type": "text", "text": self.message }], "structuredContent": self.to_json(), "isError": true })
    }
}

// ── The gate ─────────────────────────────────────────────────────────────────

/// One mail or calendar action, as the gate sees it.
pub(crate) struct MailCall<'a> {
    pub actor: &'a Actor,
    pub account: &'a Account,
    pub action: &'a str,
    pub class: Class,
    pub args: &'a Value,
    /// `args` as reviewed and stored ([`shown_args`]).
    pub shown: &'a Value,
    /// What the arguments only point at, as the provider has it right now. It is part of what is
    /// approved.
    pub resolved: Option<&'a Resolved>,
    pub approval_ids: &'a [String],
}

#[derive(Debug, Clone)]
pub(crate) enum Resolved {
    /// What `send_draft` sends.
    Draft(Value),
    /// Who a reply goes to, and its subject.
    Reply(Value),
}

impl Resolved {
    /// Its key in the review and in the stored ask.
    fn entry(&self) -> (&'static str, &Value) {
        match self {
            Resolved::Draft(v) => ("draft", v),
            Resolved::Reply(v) => ("reply", v),
        }
    }
}

/// The parts of a stored ask that hold message contents or addresses, as SQL paths.
const CONTENTS: &str = "'$.arguments', '$.draft', '$.reply'";
const CONTENT_KEYS: [&str; 3] = ["arguments", "draft", "reply"];

/// What an approval covers.
fn call_hash(call: &MailCall<'_>, resolved: Option<&Resolved>) -> String {
    let mut covered = json!({ "connection": call.account.connection_id, "alias": call.account.alias, "args": call.args });
    if let Some((key, value)) = resolved.map(Resolved::entry) {
        covered[key] = value.clone();
    }
    crate::team_rules::args_hash(AppKind::Connector, call.account.service, call.action, &covered)
}

/// The same request by the caller, whoever a reply would go to by now: once the person has answered
/// a thread themself, its last message is theirs and the agent's reply would resolve differently.
fn request_hash(call: &MailCall<'_>) -> String {
    call_hash(call, call.resolved.filter(|r| matches!(r, Resolved::Draft(_))))
}

#[derive(Debug)]
pub(crate) enum Verdict {
    /// Run. The approvals listed are spent by this call.
    Allow(Vec<String>),
    Refuse(Refusal),
}

/// Someone who must approve this call.
struct Need {
    approver: String,
    /// `(rule id, sentence)`; `None` = the person's own approval.
    rule: Option<(String, String)>,
}

fn level_refusal(level: Level, class: Class, account: &Account) -> Option<Refusal> {
    if level.allows(class) {
        return None;
    }
    let label = &account.label;
    let (code, message) = match level {
        Level::Off => ("mail_access_off", format!("Agent access to {label} is off.")),
        Level::Read => ("mail_access_read_only", format!("Agents can only read {label}.")),
        _ => ("mail_access_no_send", format!("Agents can read and draft in {label}, not send or delete.")),
    };
    Some(Refusal::new(StatusCode::FORBIDDEN, code, format!("{message} The account's owner can change this in Connections.")))
}

/// The arguments as the person reviews them: each file by name, type, size and SHA-256 instead of
/// its bytes. A file this cannot describe exactly is refused, so nothing unseen is approved.
fn shown_args(service: &str, args: &Value) -> Result<Value, Refusal> {
    let files = match (service, &args["attachments"]) {
        ("googlecalendar", _) | (_, Value::Null) => return Ok(args.clone()),
        (_, files) => files,
    };
    let invalid = |why: &str| Refusal::new(StatusCode::BAD_REQUEST, "attachments_invalid", format!("Attachments: {why} Nothing was sent."));
    let files = files.as_array().ok_or_else(|| invalid("expected a list."))?;
    if files.len() > MAX_ATTACHMENTS {
        return Err(invalid(&format!("at most {MAX_ATTACHMENTS} files.")));
    }
    let mut total = 0usize;
    let mut shown = Vec::with_capacity(files.len());
    for file in files {
        let fields = file.as_object().ok_or_else(|| invalid("each file must be an object."))?;
        if let Some(extra) = fields.keys().find(|k| !matches!(k.as_str(), "filename" | "contentType" | "contentBase64")) {
            return Err(invalid(&format!("unknown field '{}'.", extra.chars().take(40).collect::<String>())));
        }
        let filename = fields.get("filename").and_then(Value::as_str).filter(|n| !n.trim().is_empty()).ok_or_else(|| invalid("a file has no filename."))?;
        let content_type = match fields.get("contentType") {
            None => "application/octet-stream",
            Some(v) => v.as_str().ok_or_else(|| invalid("contentType must be text."))?,
        };
        let encoded = fields.get("contentBase64").and_then(Value::as_str).filter(|c| !c.is_empty()).ok_or_else(|| invalid("a file has no contentBase64."))?;
        // Before decoding, so an oversized list is not decoded in full.
        if total + encoded.len() / 4 * 3 > MAX_ATTACHMENT_BYTES + 2 {
            return Err(too_large());
        }
        let bytes = base64::Engine::decode(&base64::engine::general_purpose::STANDARD, encoded).map_err(|_| invalid("contentBase64 is not valid base64."))?;
        total += bytes.len();
        if total > MAX_ATTACHMENT_BYTES {
            return Err(too_large());
        }
        shown.push(file_line(filename, content_type, &bytes));
    }
    let mut out = serde_json::Map::new();
    for (key, value) in args.as_object().into_iter().flatten() {
        out.insert(key.clone(), if key == "attachments" { json!(shown) } else { value.clone() });
    }
    Ok(Value::Object(out))
}

fn too_large() -> Refusal {
    Refusal::new(
        StatusCode::PAYLOAD_TOO_LARGE,
        "attachments_too_large",
        format!("Attachments can be {} MB together. Nothing was sent.", MAX_ATTACHMENT_BYTES / (1024 * 1024)),
    )
}

fn file_line(filename: &str, content_type: &str, bytes: &[u8]) -> Value {
    json!({ "filename": filename, "contentType": content_type, "size": bytes.len(), "sha256": hex::encode(Sha256::digest(bytes)) })
}

/// The gate. `conn` must not be inside a transaction: finding and spending approvals happen in one.
pub(crate) fn gate_mail_call(conn: &Connection, call: &MailCall<'_>) -> rusqlite::Result<Verdict> {
    let (actor, account) = (call.actor, call.account);
    let user = actor.user_id.as_str();
    if !actor.person {
        let level = level_for(conn, user, account.service, &account.connection_id)?;
        if let Some(refusal) = level_refusal(level, call.class, account) {
            return Ok(Verdict::Refuse(refusal));
        }
    }

    // Team rules. Only the matches are used: `preview_call` also reports a missing
    // `bot_app_grants` row, which must not close mail for bots that never had one.
    let bot = actor.bot_id.as_deref();
    let rules = crate::team_rules::preview_call(
        conn, user, bot, AppKind::Connector, account.service, call.action, call.class == Class::Read, call.args,
    )?
    .matches;
    let mut needs: Vec<Need> = Vec::new();
    let mut own = call.class == Class::Send;
    for (rule, approver) in rules {
        if approver == user {
            own = true;
        } else {
            let text = crate::team_rules::rule_text(conn, &rule, service_name(account.service), Some(&approver))?;
            needs.push(Need { approver, rule: Some((rule.id, text)) });
        }
    }
    if own {
        needs.push(Need { approver: user.to_string(), rule: None });
    }
    if needs.is_empty() {
        return Ok(Verdict::Allow(Vec::new()));
    }

    if actor.surface == Surface::App && !call.approval_ids.is_empty() && !actor.person {
        return Ok(Verdict::Refuse(Refusal::new(
            StatusCode::FORBIDDEN,
            "person_required",
            "Only a person signed in to Allternit can send from an app.",
        )));
    }
    let hash = call_hash(call, call.resolved);

    conn.execute_batch("BEGIN IMMEDIATE")?;
    match settle_needs(conn, call, &needs, &hash) {
        Ok(verdict) => {
            conn.execute_batch("COMMIT")?;
            Ok(verdict)
        }
        Err(e) => {
            let _ = conn.execute_batch("ROLLBACK");
            Err(e)
        }
    }
}

/// Spend an approval for every need, or open the missing asks and spend nothing.
fn settle_needs(conn: &Connection, call: &MailCall<'_>, needs: &[Need], hash: &str) -> rusqlite::Result<Verdict> {
    drop_old_contents(conn, &call.actor.user_id)?;
    if call.actor.surface != Surface::App {
        // Before any approval is used: the person already sent this agent's message themself.
        if recently_sent_by_person(conn, call)? {
            return Ok(Verdict::Refuse(Refusal::new(
                StatusCode::CONFLICT,
                "sent_by_person",
                "The person already sent this themself. Don't send it again.",
            )));
        }
        if let Some(refusal) = already_ran(conn, call)? {
            return Ok(Verdict::Refuse(refusal));
        }
    }
    let mut approved = Vec::with_capacity(needs.len());
    let mut missing = Vec::new();
    for need in needs {
        match find_approved(conn, call, need, hash)? {
            Some(id) => approved.push(id),
            None => missing.push(need),
        }
    }
    if missing.is_empty() {
        for id in &approved {
            let spent = conn.execute(
                &format!("UPDATE cowork_approvals SET content = json_remove(json_set(content, '$.usedAt', datetime('now')), {CONTENTS}) WHERE id = ?1 AND {UNSPENT}"),
                params![id],
            )?;
            if spent != 1 {
                return Err(rusqlite::Error::StatementChangedRows(spent));
            }
        }
        return Ok(Verdict::Allow(approved));
    }

    // An agent that was told no gets the same no, not a second card.
    if call.actor.surface != Surface::App && recently_rejected(conn, call, hash)? {
        return Ok(Verdict::Refuse(Refusal::new(StatusCode::FORBIDDEN, "approval_denied", "This was declined. Don't try it again unless the person asks.")));
    }
    let size = call.shown.to_string().len() + call.resolved.map_or(0, |r| r.entry().1.to_string().len());
    if size > MAX_REVIEW_BYTES {
        return Ok(Verdict::Refuse(Refusal::new(
            StatusCode::PAYLOAD_TOO_LARGE,
            "too_large_to_review",
            "This is too large to show in full for approval.",
        )));
    }
    let mut asks = Vec::with_capacity(missing.len());
    for need in missing {
        let Some(id) = open_ask(conn, call, need, hash)? else {
            return Ok(Verdict::Refuse(Refusal::new(
                StatusCode::TOO_MANY_REQUESTS,
                "too_many_waiting",
                "Too many approvals are already waiting. Decide those first.",
            )));
        };
        asks.push(Ask { id, approver_user_id: need.approver.clone(), rule_text: need.rule.as_ref().map(|(_, text)| text.clone()) });
    }
    let account = call.account;
    let ids: Vec<&str> = asks.iter().map(|a| a.id.as_str()).collect();
    let mut refusal = Refusal::new(
        StatusCode::FORBIDDEN,
        "approval_required",
        format!(
            "'{}' from {} needs a person's approval first ({}). Nothing was sent. Once it is approved in Allternit, make the same call again.",
            call.action,
            account.label,
            ids.join(", ")
        ),
    );
    refusal.asks = asks;
    if call.actor.surface == Surface::App {
        let mut review = json!({
            "connector": account.service,
            "action": call.action,
            "account": { "connectionId": account.connection_id, "label": account.label },
            "arguments": call.shown,
            "approvalMinutes": APPROVAL_TTL_MINUTES,
        });
        if let Some((key, value)) = call.resolved.map(Resolved::entry) {
            review[key] = value.clone();
        }
        refusal.review = Some(review);
    }
    Ok(Verdict::Refuse(refusal))
}

/// The columns that tie an ask to one caller and one exact call.
const SAME_CALL: &str = "source = ?1 AND user_id = ?2 AND approver_user_id = ?3 AND rule_id IS ?4 AND bot_id IS ?5
     AND json_extract(content, '$.argsHash') = ?6 AND json_extract(content, '$.origin') = ?7";

/// A yes that no send has used and nobody took back.
const UNSPENT: &str = "dismissed = 1 AND decision = 'approved' AND json_extract(content, '$.usedAt') IS NULL AND json_extract(content, '$.closedAs') IS NULL";

/// An unspent approval for this need. An app must name it; an agent finds its own by making the
/// same call again, because its tool calls have nowhere to put an id.
fn find_approved(conn: &Connection, call: &MailCall<'_>, need: &Need, hash: &str) -> rusqlite::Result<Option<String>> {
    // The person's own approval is short and must be theirs, not an org admin's.
    // A rule's approver decides in their own time, as for every other rule.
    // An ask too old to show is too old to approve: its contents are gone.
    let mut window = format!("created_at >= datetime('now', '-{} hours')", crate::team_rules::ASK_TTL_HOURS);
    if need.rule.is_none() {
        window.push_str(&format!(" AND decided_at >= datetime('now', '-{APPROVAL_TTL_MINUTES} minutes') AND json_extract(content, '$.decidedBy') = ?3"));
    } else {
        // Written last: without it the decision can still be undone (`cowork_routes::reopen_approval`).
        window.push_str(" AND json_extract(content, '$.decidedBy') IS NOT NULL");
    }
    if call.actor.surface != Surface::App {
        // Two bots can ask for the same call. The person's last word counts for both.
        window.push_str(
            " AND NOT EXISTS (SELECT 1 FROM cowork_approvals declined
                 WHERE declined.source = ?1 AND declined.user_id = ?2 AND declined.decision = 'rejected'
                   AND json_extract(declined.content, '$.argsHash') = ?6 AND json_extract(declined.content, '$.origin') = ?7
                   AND declined.decided_at >= cowork_approvals.decided_at)",
        );
    }
    let mut stmt = conn.prepare(&format!(
        "SELECT id FROM cowork_approvals WHERE {SAME_CALL} AND {UNSPENT} AND {window}
         ORDER BY decided_at DESC"
    ))?;
    let ids = stmt
        .query_map(
            params![
                ASK_SOURCE, call.actor.user_id, need.approver, need.rule.as_ref().map(|(id, _)| id), call.actor.bot_id, hash,
                call.actor.surface.as_str()
            ],
            |r| r.get::<_, String>(0),
        )?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(ids.into_iter().find(|id| call.actor.surface != Surface::App || call.approval_ids.contains(id)))
}

fn recently_rejected(conn: &Connection, call: &MailCall<'_>, hash: &str) -> rusqlite::Result<bool> {
    conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM cowork_approvals
                       WHERE source = ?1 AND user_id = ?2 AND decision = 'rejected' AND json_extract(content, '$.argsHash') = ?3
                         AND json_extract(content, '$.origin') = ?4 AND decided_at >= datetime('now', '-1 day'))",
        params![ASK_SOURCE, call.actor.user_id, hash, call.actor.surface.as_str()],
        |r| r.get(0),
    )
}

fn recently_sent_by_person(conn: &Connection, call: &MailCall<'_>) -> rusqlite::Result<bool> {
    conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM cowork_approvals
                       WHERE source = ?1 AND user_id = ?2 AND json_extract(content, '$.closedAs') = ?3
                         AND json_extract(content, '$.requestHash') = ?4 AND decided_at >= datetime('now', '-1 day'))",
        params![ASK_SOURCE, call.actor.user_id, SENT_BY_PERSON, request_hash(call)],
        |r| r.get(0),
    )
}

/// Why an agent may not repeat this send: the same one ran within a day, from any app or bot, and
/// went out or may have. Changes to an event are left alone, because repeating one sends no second
/// message of its own.
fn already_ran(conn: &Connection, call: &MailCall<'_>) -> rusqlite::Result<Option<Refusal>> {
    if call.class != Class::Send || EVENT_EDITS.contains(&call.action) {
        return Ok(None);
    }
    let sent: Option<bool> = conn.query_row(
        "SELECT MAX(json_extract(content, '$.sentAt') IS NOT NULL) FROM cowork_approvals
         WHERE source = ?1 AND user_id = ?2 AND json_extract(content, '$.requestHash') = ?3
           AND json_extract(content, '$.usedAt') >= datetime('now', '-1 day')",
        params![ASK_SOURCE, call.actor.user_id, request_hash(call)],
        |r| r.get(0),
    )?;
    Ok(sent.map(|sent| {
        if sent {
            Refusal::new(StatusCode::CONFLICT, "already_sent", "This exact request already went through. Don't send it again.")
        } else {
            Refusal::new(StatusCode::CONFLICT, SEND_UNCONFIRMED, AGENT_UNCONFIRMED)
        }
    }))
}

/// Open the ask, or return the one already waiting for the same call. `None` = too many waiting.
fn open_ask(conn: &Connection, call: &MailCall<'_>, need: &Need, hash: &str) -> rusqlite::Result<Option<String>> {
    let (actor, account) = (call.actor, call.account);
    let rule_id = need.rule.as_ref().map(|(id, _)| id.clone());
    let waiting: Option<String> = conn
        .query_row(
            &format!("SELECT id FROM cowork_approvals WHERE {SAME_CALL} AND dismissed = 0 ORDER BY created_at DESC LIMIT 1"),
            params![ASK_SOURCE, actor.user_id, need.approver, rule_id, actor.bot_id, hash, actor.surface.as_str()],
            |r| r.get(0),
        )
        .optional()?;
    if waiting.is_some() {
        return Ok(waiting);
    }
    // Counted per path, so a looping agent cannot use up the person's own sends.
    let count: i64 = conn.query_row(
        "SELECT COUNT(*) FROM cowork_approvals
         WHERE source = ?1 AND user_id = ?2 AND dismissed = 0 AND json_extract(content, '$.origin') = ?3",
        params![ASK_SOURCE, actor.user_id, actor.surface.as_str()],
        |r| r.get(0),
    )?;
    if count >= MAX_WAITING {
        if actor.surface != Surface::App {
            return Ok(None);
        }
        // Reviews left open in an app: the oldest makes room.
        conn.execute(
            "UPDATE cowork_approvals SET dismissed = 1 WHERE id IN (
                 SELECT id FROM cowork_approvals
                 WHERE source = ?1 AND user_id = ?2 AND dismissed = 0 AND json_extract(content, '$.origin') = ?3
                 ORDER BY created_at, rowid LIMIT ?4)",
            params![ASK_SOURCE, actor.user_id, actor.surface.as_str(), count - MAX_WAITING + 1],
        )?;
    }
    let id = format!("apr_mail_{}", uuid::Uuid::new_v4().simple());
    let app = service_name(account.service);
    let mut content = json!({
        "kind": "mail_send",
        "title": format!("{app}: {}", call.action.replace('_', " ")),
        "description": need.rule.as_ref().map_or_else(|| format!("From {}. Check the contents before you approve.", account.label), |(_, text)| text.clone()),
        "app": { "kind": AppKind::Connector.as_str(), "ref": account.service, "name": app },
        "tool": call.action,
        "account": { "connectionId": account.connection_id, "label": account.label },
        "arguments": call.shown,
        "argsHash": hash,
        "requestHash": request_hash(call),
        "origin": actor.surface.as_str(),
        "botId": actor.bot_id,
        "requesterUserId": actor.user_id,
        "approverUserId": need.approver,
        "ruleId": rule_id,
        "ruleText": need.rule.as_ref().map(|(_, text)| text),
    });
    if let Some((key, value)) = call.resolved.map(Resolved::entry) {
        content[key] = value.clone();
    }
    team_store::insert_routed_approval(
        conn,
        &NewRoutedApproval {
            id: &id,
            user_id: Some(&actor.user_id),
            content: &content.to_string(),
            source: ASK_SOURCE,
            routing: &ApprovalRouting { approver_user_id: Some(need.approver.clone()), rule_id, bot_id: actor.bot_id.clone(), job_id: None },
        },
    )?;
    Ok(Some(id))
}

/// Message text stays only while someone can still approve it: close asks older than a day, and
/// drop the contents of closed ones.
fn drop_old_contents(conn: &Connection, user_id: &str) -> rusqlite::Result<()> {
    conn.execute(
        &format!(
            "UPDATE cowork_approvals SET dismissed = 1 WHERE source = ?1 AND user_id = ?2 AND dismissed = 0
               AND created_at < datetime('now', '-{} hours')",
            crate::team_rules::ASK_TTL_HOURS
        ),
        params![ASK_SOURCE, user_id],
    )?;
    conn.execute(
        &format!(
            "UPDATE cowork_approvals SET content = json_remove(content, {CONTENTS})
             WHERE source = ?1 AND user_id = ?2 AND dismissed = 1 AND content <> json_remove(content, {CONTENTS})"
        ),
        params![ASK_SOURCE, user_id],
    )?;
    Ok(())
}

// ── Authorize and settle ─────────────────────────────────────────────────────

/// Leave to run one action, on the account it names.
#[derive(Debug)]
pub(crate) struct Permit {
    pub alias: String,
    /// How long the provider call may take.
    pub timeout: Duration,
    send: bool,
    spent: Vec<String>,
    reply: Option<Value>,
}

/// How a call to the provider ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Ended {
    Done,
    /// Clearly refused, so nothing happened.
    Refused,
    /// No answer, or one that does not say. It may have run.
    Unclear,
}

impl Ended {
    /// A sidecar `POST /v1/actions/:id`. A failed action answers `{message, errorCode, data: details}`.
    pub(crate) fn of<T>(outcome: &Result<T, sidecar::ProxyError>) -> Self {
        match outcome {
            Ok(_) => Ended::Done,
            Err(e) if !e.unreachable && (400..500).contains(&e.status) && e.status != 408 => {
                let body = error_body(e);
                Ended::failed(body["errorCode"].as_str().unwrap_or_default(), &body["data"])
            }
            Err(_) => Ended::Unclear,
        }
    }

    /// `details.status`: the provider's own status, when it answered. `invalid_input` without details
    /// is a value the action could not read, which can be the provider's answer to a send.
    fn failed(code: &str, details: &Value) -> Self {
        let unread = code == "invalid_input" && details.is_null();
        if matches!(code, "provider_error" | "execution_failed") || unread || details["status"] == 408 {
            Ended::Unclear
        } else {
            Ended::Refused
        }
    }

    /// The same for a `tools/call` on its MCP endpoint, which reports a failed action inside a
    /// result: `{ok: false, error: {code, message, details}}`.
    pub(crate) fn of_mcp(outcome: &Result<Value, sidecar::ProxyError>) -> Self {
        let Ok(answer) = outcome else { return Ended::of(outcome) };
        if !answer["error"].is_null() {
            // Not a request the server could run.
            let refused = matches!(answer["error"]["code"].as_i64(), Some(-32602..=-32600));
            return if refused { Ended::Refused } else { Ended::Unclear };
        }
        if answer["result"]["isError"] != true {
            return Ended::Done;
        }
        let error = &answer["result"]["structuredContent"]["error"];
        error["code"].as_str().map_or(Ended::Unclear, |code| Ended::failed(code, &error["details"]))
    }
}

/// The answer to a send when nobody knows whether it went out.
const SEND_UNCONFIRMED: &str = "send_unconfirmed";
const UNCONFIRMED: &str = "This may have gone out. Check Sent before you send it again.";
const AGENT_UNCONFIRMED: &str = "This may already have been sent. Don't send it again. Tell the person to check Sent.";

/// [`SEND_UNCONFIRMED`] as an agent gets it.
pub(crate) fn unconfirmed() -> Refusal {
    Refusal::new(StatusCode::BAD_GATEWAY, SEND_UNCONFIRMED, AGENT_UNCONFIRMED)
}

impl Permit {
    /// Hand the approved reply to the provider with the call. It works the recipients out again as
    /// it sends, and sends nothing when they are not these. Every caller of [`authorize`] that runs
    /// a send does this.
    pub(crate) fn pin(&self, input: &mut Value) {
        if let (Some(reply), Some(map)) = (&self.reply, input.as_object_mut()) {
            map.insert(APPROVED_REPLY.into(), reply.clone());
        }
    }

    /// [`Permit::pin`] for a sidecar `tools/call`.
    pub(crate) fn pin_mcp(&self, body: &mut Value) {
        let wrapped = body["params"]["name"] == "execute_action";
        if let Some(input) = body.pointer_mut(if wrapped { "/params/arguments/input" } else { "/params/arguments" }) {
            self.pin(input);
        }
    }

    /// Record how the call ended. Approvals are given back when the provider clearly refused, so the
    /// person need not approve the same message twice, unless they took it back meanwhile. Anything
    /// unclear keeps them spent. `true`: this was a send that may have gone out, and the caller
    /// must say so.
    pub(crate) async fn settle(self, db: &DbHandle, ended: Ended) -> bool {
        let unclear = self.send && ended == Ended::Unclear;
        let update = match ended {
            Ended::Done => "UPDATE cowork_approvals SET content = json_set(content, '$.sentAt', datetime('now')) WHERE id = ?1",
            Ended::Refused => {
                "UPDATE cowork_approvals SET content = json_remove(content, '$.usedAt'),
                     decision = CASE WHEN json_extract(content, '$.takenBack') THEN 'rejected' ELSE decision END WHERE id = ?1"
            }
            Ended::Unclear => return unclear,
        };
        let spent = self.spent;
        if spent.is_empty() {
            return unclear;
        }
        let recorded = blocking(db, move |conn| {
            for id in &spent {
                conn.execute(update, params![id])?;
            }
            Ok(())
        })
        .await;
        if let Err(e) = recorded {
            warn!(code = e.code, "mail gate: how a call ended was not recorded");
        }
        unclear
    }
}

async fn blocking<T: Send + 'static>(db: &DbHandle, f: impl FnOnce(&Connection) -> rusqlite::Result<T> + Send + 'static) -> Result<T, Refusal> {
    let db = db.clone();
    tokio::task::spawn_blocking(move || f(&db.connect()?))
        .await
        .map_err(Refusal::store)?
        .map_err(Refusal::store)
}

/// Check one action before it runs. `read_only`: the call goes through the sidecar's
/// `read_action`, which refuses every request that is not a read.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn authorize(
    db: &DbHandle,
    actor: Actor,
    service: &'static str,
    action: &str,
    args: &Value,
    pick: Pick,
    approval_ids: Vec<String>,
    read_only: bool,
) -> Result<Permit, Refusal> {
    if !args[APPROVED_REPLY].is_null() {
        return Err(reserved());
    }
    // The account and the level first: an account that is off is not even read below.
    let first_class = if read_only { Class::Read } else { classify(service, action, args, None) };
    let who = actor.clone();
    let account = blocking(db, move |conn| {
        let account = match resolve_account(conn, &who.user_id, service, &pick)? {
            Ok(account) => account,
            Err(refusal) => return Ok(Err(refusal)),
        };
        if !who.person {
            let level = level_for(conn, &who.user_id, service, &account.connection_id)?;
            if let Some(refusal) = level_refusal(level, first_class, &account) {
                return Ok(Err(refusal));
            }
        }
        Ok(Ok(account))
    })
    .await??;

    let shown = shown_args(service, args)?;
    let mut class = first_class;
    let mut resolved = None;
    if class == Class::Reversible && EVENT_EDITS.contains(&action) {
        // An event that can't be read is treated as one with guests.
        let guests = match read_event(service, &account.alias, args).await {
            Some(event) => names_guests(&event),
            None => true,
        };
        class = classify(service, action, args, Some(guests));
    }
    if class == Class::Send {
        // Don't use up an approval on a sidecar that is down.
        if !sidecar::is_reachable().await {
            return Err(Refusal::new(StatusCode::BAD_GATEWAY, "sidecar_unavailable", "The connector service on this computer is not running. Try again shortly."));
        }
        if action == "send_draft" {
            let draft = read_draft(service, &account.alias, args).await.map_err(|_| {
                Refusal::new(StatusCode::BAD_GATEWAY, "draft_unreadable", "The draft could not be read, so it can't be approved or sent.")
            })?;
            resolved = Some(Resolved::Draft(draft));
        }
        if let Some(fields) = reply_fields(service, action) {
            resolved = Some(Resolved::Reply(read_reply(service, &account.alias, args, fields).await?));
        }
    }

    let reply = match &resolved {
        Some(Resolved::Reply(reply)) => Some(reply.clone()),
        _ => None,
    };
    let has_files = action == "get_attachment" || !args["attachments"].is_null();
    let (action, args, alias) = (action.to_string(), args.clone(), account.alias.clone());
    let verdict = blocking(db, move |conn| {
        gate_mail_call(
            conn,
            &MailCall { actor: &actor, account: &account, action: &action, class, args: &args, shown: &shown, resolved: resolved.as_ref(), approval_ids: &approval_ids },
        )
    })
    .await?;
    match verdict {
        Verdict::Allow(spent) => {
            let send = class == Class::Send;
            Ok(Permit { alias, timeout: if send || has_files { FILE_CALL_TIMEOUT } else { sidecar::CALL_TIMEOUT }, send, spent, reply })
        }
        Verdict::Refuse(refusal) => Err(refusal),
    }
}

/// Whether a runtime job may read this account for the person (the morning brief, the Ready for
/// you scan): the sidecar connection to read, or why not. Jobs count as agents, so an account
/// that is off is not read. They read the default account, as they name none.
pub(crate) async fn background_reader(db: &DbHandle, user_id: &str, service: &'static str) -> Result<String, Refusal> {
    let user = user_id.to_string();
    blocking(db, move |conn| {
        let account = match resolve_account(conn, &user, service, &Pick::default())? {
            Ok(account) => account,
            Err(refusal) => return Ok(Err(refusal)),
        };
        let level = level_for(conn, &user, service, &account.connection_id)?;
        Ok(match level_refusal(level, Class::Read, &account) {
            Some(refusal) => Err(refusal),
            None => Ok(account.alias),
        })
    })
    .await?
}

/// Whether an automation task may run this action: the sidecar connection to use and how long to
/// wait, or why not. The caller asks the person about every change on the task's own review. A reply
/// or a stored draft may run only with what that review showed: the `approvedReply` that
/// `flow::app_write::freeze` put into the approved action. `connection_id`: the account that was
/// approved; `None` = the default.
pub(crate) async fn task_access(
    db: &DbHandle,
    user_id: &str,
    service: &'static str,
    action: &str,
    args: &Value,
    connection_id: Option<&str>,
    read_only: bool,
) -> Result<(String, Duration), Refusal> {
    let by_reference = !read_only && sends_by_reference(service, action);
    if !by_reference && !args[APPROVED_REPLY].is_null() {
        return Err(reserved());
    }
    if by_reference && !args[APPROVED_REPLY].is_object() {
        return Err(not_shown_in_full());
    }
    task_account(db, user_id, service, action, args, connection_id, read_only).await
}

pub(crate) fn reserved() -> Refusal {
    Refusal::new(StatusCode::BAD_REQUEST, "approved_reply_reserved", format!("'{APPROVED_REPLY}' is set by Allternit. Leave it out."))
}

pub(crate) fn not_shown_in_full() -> Refusal {
    Refusal::new(
        StatusCode::FORBIDDEN,
        "not_shown_in_full",
        "Who gets this reply or draft, and all it says, can't be shown to you right now, so a task can't send it. Nothing was sent. Try again, or use a new message instead.",
    )
}

/// The account a task's action uses, if the person lets agents do this much with it. A task counts
/// as an agent. This alone doesn't allow a send: that is [`task_access`].
pub(crate) async fn task_account(
    db: &DbHandle,
    user_id: &str,
    service: &'static str,
    action: &str,
    args: &Value,
    connection_id: Option<&str>,
    read_only: bool,
) -> Result<(String, Duration), Refusal> {
    // An event that is changed may have guests, who would hear of it.
    let class = if read_only { Class::Read } else { classify(service, action, args, Some(EVENT_EDITS.contains(&action))) };
    let timeout = if class == Class::Send { FILE_CALL_TIMEOUT } else { sidecar::CALL_TIMEOUT };
    let user = user_id.to_string();
    let pick = Pick { connection_id: connection_id.map(str::to_string), ..Pick::default() };
    blocking(db, move |conn| {
        let account = match resolve_account(conn, &user, service, &pick)? {
            Ok(account) => account,
            Err(refusal) => return Ok(Err(refusal)),
        };
        let level = level_for(conn, &user, service, &account.connection_id)?;
        Ok(match level_refusal(level, class, &account) {
            Some(refusal) => Err(refusal),
            None => Ok((account.alias, timeout)),
        })
    })
    .await?
}

/// The provider answered, but not with all of it. As a 4xx: asking again gives the same.
pub(crate) fn unreadable() -> sidecar::ProxyError {
    sidecar::ProxyError { status: 422, message: "the message could not be read in full".into(), unreachable: false }
}

/// What a task's reply or stored draft would send, as the provider has it now: the resolved reply,
/// or the draft with its files. Only a read, so whatever the error is, nothing was sent.
pub(crate) async fn task_lookup(service: &str, action: &str, alias: &str, args: &Value) -> Result<Value, sidecar::ProxyError> {
    let Some(fields) = reply_fields(service, action) else {
        return read_draft(service, alias, args).await;
    };
    let reply = read_data(&format!("{service}.resolve_reply"), alias, pick_fields(args, fields), FILE_CALL_TIMEOUT).await?;
    checked_reply(Some(reply)).map_err(|_| unreadable())
}

/// The files in an action's own arguments, each by name, type, size and SHA-256.
pub(crate) fn attached(service: &str, args: &Value) -> Result<Vec<Value>, Refusal> {
    Ok(shown_args(service, args)?["attachments"].as_array().cloned().unwrap_or_default())
}

async fn read_data(action_id: &str, alias: &str, input: Value, timeout: Duration) -> Result<Value, sidecar::ProxyError> {
    let answer = sidecar::execute_within(action_id, alias, input, timeout).await?;
    answer.get("data").filter(|data| data.is_object()).cloned().ok_or_else(unreadable)
}

async fn read_event(service: &str, alias: &str, args: &Value) -> Option<Value> {
    read_data(&format!("{service}.get_event"), alias, pick_fields(args, &["calendarId", "eventId"]), EVENT_READ_TIMEOUT).await.ok()
}

/// The draft with its files under `files`, each by name, type, size and SHA-256. An error when any
/// part can't be read: what the person can't see, they can't approve.
async fn read_draft(service: &str, alias: &str, args: &Value) -> Result<Value, sidecar::ProxyError> {
    let (mut draft, message_id, listed) = match service {
        "gmail" => {
            let mut input = pick_fields(args, &["draftId"]);
            input["format"] = json!("full");
            let draft = read_data("gmail.get_draft", alias, input, FILE_CALL_TIMEOUT).await?;
            let (id, listed) = (draft["message"]["messageId"].clone(), draft["message"]["attachmentList"].clone());
            (draft, id, listed)
        }
        "outlook" => {
            let input = pick_fields(args, &["messageId"]);
            let draft = read_data("outlook.get_message", alias, input.clone(), FILE_CALL_TIMEOUT).await?;
            // Always listed: `hasAttachments` leaves out inline files.
            let listed = read_data("outlook.list_attachments", alias, input, FILE_CALL_TIMEOUT).await?["attachments"].clone();
            (draft, args["messageId"].clone(), listed)
        }
        _ => return Err(unreadable()),
    };
    let listed = listed.as_array().filter(|l| l.len() <= MAX_ATTACHMENTS).ok_or_else(unreadable)?;
    let mut files = Vec::with_capacity(listed.len());
    for file in listed {
        let input = json!({ "messageId": message_id, "attachmentId": file["attachmentId"] });
        let got = read_data(&format!("{service}.get_attachment"), alias, input, FILE_CALL_TIMEOUT).await?;
        files.push(read_file(&got).ok_or_else(unreadable)?);
    }
    drop_download_tokens(&mut draft);
    draft["files"] = json!(files);
    Ok(draft)
}

fn read_file(got: &Value) -> Option<Value> {
    let bytes = base64::Engine::decode(&base64::engine::general_purpose::STANDARD, got["contentBase64"].as_str()?).ok()?;
    Some(file_line(got["filename"].as_str()?, got["contentType"].as_str()?, &bytes))
}

/// Who a reply goes to and its subject, from the provider code that also sends it.
async fn read_reply(service: &str, alias: &str, args: &Value, fields: &[&str]) -> Result<Value, Refusal> {
    let reply = read_data(&format!("{service}.resolve_reply"), alias, pick_fields(args, fields), FILE_CALL_TIMEOUT).await;
    checked_reply(reply.ok())
}

/// Refuse a reply whose recipients are not all there: what the person can't see, they can't approve.
fn checked_reply(reply: Option<Value>) -> Result<Value, Refusal> {
    let addressed = |list: &Value| list.as_array().is_some_and(|l| l.iter().all(|a| a["address"].as_str().is_some_and(|a| a.contains('@'))));
    reply
        .filter(|r| {
            ["to", "cc", "bcc"].iter().all(|k| addressed(&r[*k]))
                && ["to", "cc"].iter().any(|k| r[*k].as_array().is_some_and(|l| !l.is_empty()))
                && r["subject"].is_string()
                && r["replyToDiffers"].is_boolean()
        })
        .ok_or_else(|| {
            Refusal::new(
                StatusCode::BAD_GATEWAY,
                "reply_unreadable",
                "Who this reply would go to could not be read, so it can't be approved or sent.",
            )
        })
}

/// Gmail gives a part a new download token (`body.attachmentId`) on every read. Left in, a draft
/// with files would never match its own approval. The files are compared by hash instead.
fn drop_download_tokens(value: &mut Value) {
    match value {
        Value::Object(map) => {
            if let Some(body) = map.get_mut("body").and_then(Value::as_object_mut) {
                body.remove("attachmentId");
            }
            map.values_mut().for_each(drop_download_tokens);
        }
        Value::Array(list) => list.iter_mut().for_each(drop_download_tokens),
        _ => {}
    }
}

fn pick_fields(args: &Value, names: &[&str]) -> Value {
    Value::Object(names.iter().filter_map(|n| Some((n.to_string(), args.get(*n)?.clone()))).collect())
}

// ── MCP (`/connectors/mcp`) ──────────────────────────────────────────────────

/// A mail or calendar action inside a sidecar `tools/call`.
#[derive(Debug, PartialEq)]
pub(crate) struct McpCall {
    pub service: &'static str,
    pub action: String,
    pub args: Value,
    pub read_only: bool,
}

/// The connector and action a sidecar `tools/call` runs: `execute_action` / `read_action` name it
/// in `actionId`, any other tool in its own name. `None` for the catalogue tools.
pub(crate) fn mcp_action_id(body: &Value) -> Option<&str> {
    if body["method"] != "tools/call" {
        return None;
    }
    let name = body["params"]["name"].as_str()?;
    let id = match name {
        "execute_action" | "read_action" => body["params"]["arguments"]["actionId"].as_str()?,
        other => other,
    };
    id.contains('.').then_some(id)
}

/// The gated action in `body`, or `None` when the call is not mail or calendar.
pub(crate) fn mcp_call(body: &Value) -> Option<McpCall> {
    let (connector, action) = mcp_action_id(body)?.split_once('.')?;
    let service = service(connector)?;
    let name = &body["params"]["name"];
    let arguments = &body["params"]["arguments"];
    let mut args = if name == "execute_action" || name == "read_action" { arguments["input"].clone() } else { arguments.clone() };
    if name != "execute_action" && name != "read_action" {
        if let Some(map) = args.as_object_mut() {
            map.remove("account");
        }
    }
    if args.is_null() {
        args = json!({});
    }
    Some(McpCall { service, action: action.to_string(), args, read_only: name == "read_action" })
}

// ── App bridge (`POST /api/mcp/apps`) ────────────────────────────────────────

/// A bridge request for a mail or calendar connector, already parsed by `mcp_apps`.
pub(crate) enum AppRequest {
    ListTools,
    CallTool { name: String, arguments: Value, approval_ids: Vec<String> },
}

pub(crate) async fn app_bridge(state: &Arc<AppState>, actor: Actor, service: &'static str, request: AppRequest) -> Result<Value, AppsError> {
    match request {
        AppRequest::ListTools => list_tools(state, &actor.user_id, service).await,
        AppRequest::CallTool { name, arguments, approval_ids } => call_tool(state, actor, service, &name, arguments, approval_ids).await,
    }
}

async fn list_tools(state: &Arc<AppState>, user_id: &str, service: &'static str) -> Result<Value, AppsError> {
    let user = user_id.to_string();
    let has_row = blocking(&state.db, move |conn| Ok(account_rows(conn, &user, service)?.iter().any(|r| r.status == "connected")))
        .await
        .map_err(|r| AppsError::new(r.status, r.code, r.message))?;
    if !has_row {
        // A sign-in finished in the sidecar can be ahead of the index row.
        let live = sidecar::list_user_connections_all(user_id).await.map_err(|e| provider_error(service, &e))?;
        if !live.iter().any(|(id, _, _)| self::service(id) == Some(service)) {
            return Err(not_connected(service));
        }
    }
    let provider = sidecar::get_provider(service).await.map_err(|e| provider_error(service, &e))?;
    Ok(json!({ "tools": tools_of(service, &provider) }))
}

/// The provider's runnable actions as MCP tools, labelled with the server's own class.
fn tools_of(service: &str, provider: &Value) -> Vec<Value> {
    let actions = provider["actions"].as_array().map(Vec::as_slice).unwrap_or_default();
    actions
        .iter()
        .filter(|a| a["execution"]["locallyExecutable"] != false)
        .filter_map(|a| {
            let name = a["name"].as_str()?;
            let class = classify(service, name, &Value::Null, None);
            let mut schema = if a["inputSchema"].is_object() { a["inputSchema"].clone() } else { json!({ "type": "object" }) };
            if !schema["properties"].is_object() {
                schema["properties"] = json!({});
            }
            if let Some(properties) = schema["properties"].as_object_mut() {
                properties.remove(APPROVED_REPLY);
            }
            schema["properties"]["account"] = json!({
                "type": "string",
                "description": "Which connected account to use: its id, email or name. Omit for the default.",
            });
            Some(json!({
                "name": name,
                "description": a["description"],
                "inputSchema": schema,
                "annotations": { "readOnlyHint": class == Class::Read, "destructiveHint": class == Class::Send, "openWorldHint": true },
                "_meta": { "allternit/actionClass": class.as_str() },
            }))
        })
        .collect()
}

async fn call_tool(
    state: &Arc<AppState>,
    actor: Actor,
    service: &'static str,
    name: &str,
    mut arguments: Value,
    approval_ids: Vec<String>,
) -> Result<Value, AppsError> {
    let action = name.strip_prefix(&format!("{service}.")).unwrap_or(name);
    if !action.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_') {
        return Err(AppsError::new(StatusCode::NOT_FOUND, "tool_not_found", format!("{} has no tool called '{name}'", service_name(service))));
    }
    let account = arguments.as_object_mut().and_then(|m| m.remove("account")).and_then(|v| v.as_str().map(str::to_string));
    let pick = pick_by_name_or_id(&state.db, &actor.user_id, service, account).await.map_err(|r| AppsError::new(r.status, r.code, r.message))?;
    let permit = match authorize(&state.db, actor, service, action, &arguments, pick, approval_ids, false).await {
        Ok(permit) => permit,
        // The host needs the ask, not only a sentence.
        Err(refusal) if !refusal.asks.is_empty() => return Ok(refusal.to_tool_result()),
        Err(refusal) => return Err(AppsError::new(refusal.status, refusal.code, refusal.message)),
    };
    permit.pin(&mut arguments);
    let action_id = format!("{service}.{action}");
    let outcome = sidecar::execute_within(&action_id, &permit.alias, arguments, permit.timeout).await;
    if permit.settle(&state.db, Ended::of(&outcome)).await {
        return Err(AppsError::new(StatusCode::BAD_GATEWAY, SEND_UNCONFIRMED, UNCONFIRMED));
    }
    let data = outcome.map_err(|e| provider_error(service, &e))?.get("data").cloned().unwrap_or(Value::Null);
    let structured = if data.is_object() { data } else { json!({ "result": data }) };
    // A file is sent once, not again as text.
    let text = if action == "get_attachment" { "The file is in structuredContent.".to_string() } else { structured.to_string() };
    Ok(json!({ "content": [{ "type": "text", "text": text }], "structuredContent": structured }))
}

/// An app's one `account` value is a connection id or an email/name.
async fn pick_by_name_or_id(db: &DbHandle, user_id: &str, service: &'static str, account: Option<String>) -> Result<Pick, Refusal> {
    let Some(account) = account.filter(|a| !a.trim().is_empty()) else { return Ok(Pick::default()) };
    let user = user_id.to_string();
    blocking(db, move |conn| {
        let is_id = account_rows(conn, &user, service)?.iter().any(|r| r.id == account);
        Ok(if is_id { Pick { connection_id: Some(account), ..Pick::default() } } else { Pick { account: Some(account), ..Pick::default() } })
    })
    .await
}

fn not_connected(service: &str) -> AppsError {
    AppsError::new(StatusCode::CONFLICT, "connector_not_connected", format!("{} isn't connected. Connect it in Connections.", service_name(service)))
}

/// The sidecar's own error answer, or null.
fn error_body(e: &sidecar::ProxyError) -> Value {
    e.message.find('{').and_then(|i| serde_json::from_str(&e.message[i..]).ok()).unwrap_or(Value::Null)
}

/// A sidecar failure as the bridge reports it. The sidecar answers `{message, errorCode}`. A send
/// that may have gone out never gets here ([`Permit::settle`]).
fn provider_error(service: &str, e: &sidecar::ProxyError) -> AppsError {
    if e.unreachable {
        return AppsError::new(StatusCode::BAD_GATEWAY, "connector_unreachable", "The connector service did not answer. Try again shortly.");
    }
    let body = error_body(e);
    match (body["errorCode"].as_str().unwrap_or_default(), e.status) {
        ("connection_not_found", _) => not_connected(service),
        ("authorization_failed" | "oauth_token_expired" | "oauth_refresh_unavailable", _) | (_, 401 | 403) => AppsError::new(
            StatusCode::BAD_GATEWAY,
            "connector_unauthorized",
            format!("{} needs you to reconnect it.", service_name(service)),
        ),
        ("rate_limited", _) | (_, 429) => {
            AppsError::new(StatusCode::TOO_MANY_REQUESTS, "connector_rate_limited", format!("{} is busy. Try again in a minute.", service_name(service)))
        }
        _ => AppsError::new(
            StatusCode::BAD_GATEWAY,
            "connector_error",
            body["message"].as_str().map_or_else(|| format!("{} returned an error.", service_name(service)), str::to_string),
        ),
    }
}

// ── Agents' asks ─────────────────────────────────────────────────────────────

/// How a person can close an agent's ask without approving or declining it.
#[derive(Debug, Deserialize)]
pub(crate) struct CloseBody {
    #[serde(rename = "as")]
    outcome: CloseAs,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
enum CloseAs {
    SentByPerson,
}

const SENT_BY_PERSON: &str = "sent_by_person";

/// Asks by agents that this person decides. An app's own reviews are not among them.
const MY_ASKS: &str = "source = ?1 AND user_id = ?2 AND approver_user_id = ?2 AND rule_id IS NULL AND json_extract(content, '$.origin') <> 'app'";

pub(crate) fn person_only() -> Refusal {
    Refusal::new(StatusCode::FORBIDDEN, "person_required", "Only you can do this, signed in to Allternit.")
}

/// A stored mail ask without its contents, for a caller that is not the person
/// (`GET /cowork/approvals`). Other rows are returned as they are.
pub(crate) fn without_contents(source: &str, content: String) -> String {
    if source != ASK_SOURCE {
        return content;
    }
    let mut parsed: Value = serde_json::from_str(&content).unwrap_or_else(|_| json!({}));
    if let Some(map) = parsed.as_object_mut() {
        for key in CONTENT_KEYS {
            map.remove(key);
        }
        map.insert("contentsHidden".into(), json!(true));
    }
    parsed.to_string()
}

/// `GET /connectors/mail-asks`: the agents' sends waiting for this person, newest first.
pub(crate) async fn list_asks_route(
    State(state): State<Arc<AppState>>,
    credential: Option<Extension<crate::enterprise_auth::CredentialContext>>,
    oauth: Option<Extension<crate::auth::OAuthAccessToken>>,
    headers: HeaderMap,
) -> Response {
    let user_id = crate::connector_routes::caller(&headers);
    if !person_at(&state, &headers, credential.is_some(), oauth.is_some(), &user_id).await {
        return refuse(person_only());
    }
    match blocking(&state.db, move |conn| list_asks(conn, &user_id)).await {
        Ok(asks) => Json(json!({ "asks": asks })).into_response(),
        Err(refusal) => refuse(refusal),
    }
}

/// SQLite's `datetime('now')` as RFC 3339. Without a zone a browser reads it as local time.
fn utc(stored: &str) -> String {
    chrono::NaiveDateTime::parse_from_str(stored, "%Y-%m-%d %H:%M:%S")
        .map_or_else(|_| stored.to_string(), |t| t.and_utc().to_rfc3339_opts(chrono::SecondsFormat::Secs, true))
}

pub(crate) fn list_asks(conn: &Connection, user_id: &str) -> rusqlite::Result<Vec<Value>> {
    let mut stmt = conn.prepare(&format!(
        "SELECT id, created_at, content FROM cowork_approvals
         WHERE {MY_ASKS} AND dismissed = 0 AND created_at >= datetime('now', '-{} hours')
         ORDER BY created_at DESC, rowid DESC",
        crate::team_rules::ASK_TTL_HOURS
    ))?;
    let rows = stmt.query_map(params![ASK_SOURCE, user_id], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?)))?;
    let mut asks = Vec::new();
    for row in rows {
        let (id, created_at, content) = row?;
        let content: Value = serde_json::from_str(&content).unwrap_or(Value::Null);
        let mut ask = json!({
            "id": id,
            "createdAt": utc(&created_at),
            "connector": content["app"]["ref"],
            "action": content["tool"],
            "account": content["account"],
            "arguments": content["arguments"],
            "botId": content["botId"],
            "origin": content["origin"],
        });
        for key in ["draft", "reply"] {
            if content[key].is_object() {
                ask[key] = content[key].clone();
            }
        }
        asks.push(ask);
    }
    Ok(asks)
}

/// `POST /connectors/mail-asks/:ask_id/close` `{"as":"sent_by_person"}`: the person sent this
/// agent's message themself. The ask closes without an approval, and the same call by an agent is
/// refused for a day.
pub(crate) async fn close_ask_route(
    State(state): State<Arc<AppState>>,
    credential: Option<Extension<crate::enterprise_auth::CredentialContext>>,
    oauth: Option<Extension<crate::auth::OAuthAccessToken>>,
    headers: HeaderMap,
    Path(ask_id): Path<String>,
    Json(body): Json<CloseBody>,
) -> Response {
    let CloseAs::SentByPerson = body.outcome;
    let user_id = crate::connector_routes::caller(&headers);
    if !person_at(&state, &headers, credential.is_some(), oauth.is_some(), &user_id).await {
        return refuse(person_only());
    }
    let (db, id) = (state.db.clone(), ask_id.clone());
    let closed = blocking(&state.db, move |conn| {
        let closed = close_ask(conn, &user_id, &id)?;
        for id in closed.iter().flatten() {
            // A yes that was withdrawn has its kernel receipt already; this leaves it as it is.
            crate::authority::adapters::cowork::unlink(&db, id, "sent by the person");
        }
        Ok(closed)
    });
    match closed.await {
        Ok(Ok(_)) => Json(json!({ "id": ask_id, "closed": SENT_BY_PERSON })).into_response(),
        Ok(Err(refusal)) | Err(refusal) => refuse(refusal),
    }
}

/// Run `f` as one change: nobody decides, spends or gives back an ask halfway through it.
fn at_once<T>(conn: &Connection, f: impl FnOnce() -> rusqlite::Result<T>) -> rusqlite::Result<T> {
    conn.execute_batch("BEGIN IMMEDIATE")?;
    let done = f().and_then(|v| conn.execute_batch("COMMIT").map(|()| v));
    if done.is_err() {
        let _ = conn.execute_batch("ROLLBACK");
    }
    done
}

/// How a closed ask stands: `approved`, `rejected`, `sent_by_person` or `closed` (nobody answered),
/// and whether a send has used it.
fn standing(conn: &Connection, id: &str) -> rusqlite::Result<(&'static str, bool)> {
    conn.query_row(
        "SELECT json_extract(content, '$.closedAs'), decision, json_extract(content, '$.usedAt') IS NOT NULL FROM cowork_approvals WHERE id = ?1",
        params![id],
        |r| {
            let (closed_as, decision): (Option<String>, Option<String>) = (r.get(0)?, r.get(1)?);
            let decision = match (closed_as.as_deref(), decision.as_deref()) {
                (Some(_), _) => SENT_BY_PERSON,
                (_, Some("approved")) => "approved",
                (_, Some("rejected")) => "rejected",
                _ => "closed",
            };
            Ok((decision, r.get(2)?))
        },
    )
}

fn ask_closed(decision: &'static str, used: bool) -> Refusal {
    let message = if used { "This was already approved and used. It may have been sent." } else { "This request was already answered." };
    let mut refusal = Refusal::new(StatusCode::CONFLICT, "ask_closed", message);
    refusal.closed = Some((decision, used));
    refusal
}

/// The person wants a send stopped that has started. If the provider turns out to refuse it, the
/// approval is not given back ([`Permit::settle`]).
const TAKE_BACK_USED: &str = "UPDATE cowork_approvals SET content = json_set(content, '$.takenBack', json('true'))
     WHERE source = ?1 AND json_extract(content, '$.usedAt') IS NOT NULL AND json_extract(content, '$.sentAt') IS NULL";

/// A decision on an ask that is already closed. A yes can be taken back until a send uses it, and
/// saying the same thing twice is harmless: it changes nothing, so a yes never lasts longer for it.
/// Everything else is refused. `decision`: `approved`, `rejected`, or `closed` for a dismissal.
pub(crate) fn decide_again(conn: &Connection, id: &str, decider: &str, decision: &str) -> rusqlite::Result<Result<(), Refusal>> {
    at_once(conn, || {
        if decision == "rejected" {
            let taken_back = conn.execute(
                &format!(
                    "UPDATE cowork_approvals SET decision = 'rejected', decided_at = CURRENT_TIMESTAMP,
                         content = json_remove(json_set(content, '$.decidedBy', ?3), {CONTENTS})
                     WHERE source = ?1 AND id = ?2 AND {UNSPENT}"
                ),
                params![ASK_SOURCE, id, decider],
            )?;
            if taken_back > 0 {
                return Ok(Ok(()));
            }
            conn.execute(&format!("{TAKE_BACK_USED} AND id = ?2"), params![ASK_SOURCE, id])?;
        }
        let (stands, used) = standing(conn, id)?;
        // Someone else's yes is not this person's: they are told, not left thinking theirs counts.
        let theirs = || {
            conn.query_row("SELECT json_extract(content, '$.decidedBy') IS ?2 FROM cowork_approvals WHERE id = ?1", params![id, decider], |r| r.get::<_, bool>(0))
        };
        let same = stands == decision && !used && (decision != "approved" || theirs()?);
        Ok(if same { Ok(()) } else { Err(ask_closed(stands, used)) })
    })
}

/// Close the ask and every other one for the same call (a team rule's, another bot's) that is open
/// or holds an approval no send has used: the agent's copy would be a second message.
fn close_ask(conn: &Connection, user_id: &str, ask_id: &str) -> rusqlite::Result<Result<Vec<String>, Refusal>> {
    at_once(conn, || {
        let hash: Option<String> = conn
            .query_row(
                &format!("SELECT json_extract(content, '$.requestHash') FROM cowork_approvals WHERE {MY_ASKS} AND id = ?3"),
                params![ASK_SOURCE, user_id, ask_id],
                |r| r.get(0),
            )
            .optional()?;
        let Some(hash) = hash else {
            return Ok(Err(Refusal::new(StatusCode::NOT_FOUND, "ask_not_found", "No such request.")));
        };
        const SAME_REQUEST: &str = "user_id = ?2 AND json_extract(content, '$.requestHash') = ?3 AND json_extract(content, '$.origin') <> 'app'";
        // The person has sent it, whatever this ask turns out to be: no other copy may follow.
        conn.execute(
            &format!("{TAKE_BACK_USED} AND {SAME_REQUEST}"),
            params![ASK_SOURCE, user_id, hash],
        )?;
        let mut stmt = conn.prepare(&format!(
            "SELECT id, dismissed FROM cowork_approvals WHERE source = ?1 AND {SAME_REQUEST} AND (dismissed = 0 OR ({UNSPENT}))"
        ))?;
        let live = stmt
            .query_map(params![ASK_SOURCE, user_id, hash], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)? == 0)))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let answered = !live.iter().any(|(id, _)| id == ask_id);
        let mut closed = Vec::with_capacity(live.len());
        for (id, open) in live {
            if open {
                crate::cowork_routes::withdraw_routed_ask(conn, &id, user_id)?;
            }
            conn.execute(
                &format!(
                    "UPDATE cowork_approvals SET decision = NULL, decided_at = CURRENT_TIMESTAMP,
                         content = json_remove(json_set(content, '$.closedAs', ?2, '$.decidedBy', ?3), {CONTENTS}) WHERE id = ?1"
                ),
                params![id, SENT_BY_PERSON, user_id],
            )?;
            closed.push(id);
        }
        if answered {
            let (stands, used) = standing(conn, ask_id)?;
            return Ok(Err(ask_closed(stands, used)));
        }
        Ok(Ok(closed))
    })
}

// ── Access route ─────────────────────────────────────────────────────────────

#[derive(Deserialize)]
pub(crate) struct AccessBody {
    level: Level,
}

/// `PUT /connectors/:id/accounts/:conn_id/access` `{"level":"off|read|draft|ask"}`. `:conn_id` =
/// `default` sets the connector-wide default. Anyone signed in may lower a level; giving agents
/// more takes the person's own session, so an agent cannot raise its own.
pub(crate) async fn set_access_route(
    State(state): State<Arc<AppState>>,
    credential: Option<Extension<crate::enterprise_auth::CredentialContext>>,
    oauth: Option<Extension<crate::auth::OAuthAccessToken>>,
    headers: HeaderMap,
    Path((id, conn_id)): Path<(String, String)>,
    Json(body): Json<AccessBody>,
) -> Response {
    let user_id = crate::connector_routes::caller(&headers);
    let Some(service) = service(&id) else {
        return refuse(Refusal::new(StatusCode::NOT_FOUND, "no_access_levels", "This connector has no agent access levels."));
    };
    let person = person_at(&state, &headers, credential.is_some(), oauth.is_some(), &user_id).await;
    let set = blocking(&state.db, move |conn| set_access(conn, &user_id, service, &conn_id, body.level, person)).await;
    match set {
        Ok(Ok(connection_id)) => {
            let shown = if connection_id.is_empty() { DEFAULT_ACCOUNT } else { &connection_id };
            Json(json!({ "connector": service, "connection_id": shown, "access": body.level.as_str() })).into_response()
        }
        Ok(Err(refusal)) | Err(refusal) => refuse(refusal),
    }
}

fn refuse(refusal: Refusal) -> Response {
    (refusal.status, Json(refusal.to_json())).into_response()
}

fn set_access(conn: &Connection, user_id: &str, service: &str, conn_id: &str, level: Level, person: bool) -> rusqlite::Result<Result<String, Refusal>> {
    let connection_id = if conn_id == DEFAULT_ACCOUNT { "" } else { conn_id };
    if !connection_id.is_empty() && !account_rows(conn, user_id, service)?.iter().any(|r| r.id == connection_id) {
        return Ok(Err(Refusal::new(StatusCode::NOT_FOUND, "account_not_found", "No such account.")));
    }
    let current = level_for(conn, user_id, service, connection_id)?;
    if !person && level >= current {
        if level == current {
            return Ok(Ok(connection_id.to_string()));
        }
        return Ok(Err(Refusal::new(StatusCode::FORBIDDEN, "person_required", "Only you can give agents more access. Change it in Connections, signed in to Allternit.")));
    }
    conn.execute(
        "INSERT INTO connector_account_access (user_id, connector_id, connection_id, level) VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT(user_id, connector_id, connection_id) DO UPDATE SET level = excluded.level, updated_at = CURRENT_TIMESTAMP",
        params![user_id, service, connection_id, level.as_str()],
    )?;
    Ok(Ok(connection_id.to_string()))
}

#[cfg(test)]
#[path = "mail_connector_bridge_tests.rs"]
mod tests;
