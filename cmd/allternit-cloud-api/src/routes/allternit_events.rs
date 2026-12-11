//! The one Allternit event registry, and the user-scoped emitter.
//!
//! Every event name any sink can see lives in [`REGISTRY`]: its description,
//! the JSON Schemas MCP `events/list` publishes (`inputSchema` = the filter
//! arguments a subscription may pass, `payloadSchema` = the `data` it gets),
//! and who may see it:
//!
//! * **Platform API webhooks** (`platform`): what a project endpoint may
//!   subscribe to. [`PLATFORM_EVENTS`] is the 051 list plus the P3 `call.*` events, `usage.threshold`, `phone.*` and `mail.received`.
//! * **MCP agents server** (`agents`, scope `agents:read`, `/mcp`): agent,
//!   approval, thread, inbox, message, call, subscription and usage events.
//! * **MCP vendor-bot connector** (`bot`, scope `bots:act`, `/mcp/bots/:id`):
//!   that bot's thread, message and ticket events; `bot_id` is bound to the
//!   path's bot and never a caller-chosen argument.
//!
//! Names follow the runtime `bot_events` ledger where one exists; the ledger
//! aliases a runtime may forward are in [`EventType::runtime_aliases`] and
//! resolved by [`from_runtime`] (`routes::runtime_events`).
//!
//! Storage is the Platform API queue (`platform_v1::events`), generalised by
//! migration 057: [`emit_user_event`] stores a `subject = 'user'` event and
//! queues one delivery per matching live MCP subscription; the same worker
//! signs (Standard Webhooks) and retries it.

use chrono::{DateTime, Utc};
use serde_json::{json, Map, Value};
use sqlx::PgPool;

use super::platform_v1::new_id;

/// Who can see an event.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Audience {
    /// Platform API project webhooks.
    Platform,
    /// The MCP agents server (`agents:read`).
    Agents,
    /// The MCP vendor-bot connector (`bots:act`), bound to one bot.
    Bot,
}

/// One registered event.
#[derive(Debug)]
pub struct EventType {
    pub name: &'static str,
    /// Short plain-words label for people (Settings › Connected apps), e.g. "Approval requests".
    pub title: &'static str,
    pub description: &'static str,
    pub platform: bool,
    pub agents: bool,
    pub bot: bool,
    /// Optional string filters a subscription may pass; an event is delivered
    /// when its `data` carries every given key with the same value.
    pub filters: &'static [(&'static str, &'static str)],
    /// Fields `data` carries (all strings unless noted in the description).
    pub payload: &'static [(&'static str, &'static str)],
    /// Runtime `bot_events` types forwarded under this name.
    pub runtime_aliases: &'static [&'static str],
}

impl EventType {
    pub fn visible_to(&self, audience: Audience) -> bool {
        match audience {
            Audience::Platform => self.platform,
            Audience::Agents => self.agents,
            Audience::Bot => self.bot,
        }
    }

    /// `inputSchema` for `events/list`. The bot connector's `bot_id` is bound
    /// by the server, so it isn't offered there.
    pub fn input_schema(&self, audience: Audience) -> Value {
        let mut props = Map::new();
        for (key, desc) in self.filters {
            if audience == Audience::Bot && *key == "bot_id" {
                continue;
            }
            props.insert((*key).into(), json!({ "type": "string", "description": desc }));
        }
        json!({ "type": "object", "properties": props, "additionalProperties": false })
    }

    pub fn payload_schema(&self) -> Value {
        let mut props = Map::new();
        for (key, desc) in self.payload {
            props.insert((*key).into(), json!({ "description": desc }));
        }
        json!({ "type": "object", "properties": props, "additionalProperties": true })
    }

    pub fn filter_keys(&self, audience: Audience) -> impl Iterator<Item = &'static str> + '_ {
        self.filters.iter().map(|(k, _)| *k).filter(move |k| !(audience == Audience::Bot && *k == "bot_id"))
    }
}

const BOT: (&str, &str) = ("bot_id", "Only events for this bot (agent id).");
const THREAD: (&str, &str) = ("thread_id", "Only events in this thread.");

const COMPUTER: (&str, &str) = ("computer_id", "Only events for this computer.");
const STATUS: (&str, &str) = ("status", "Only events with this status.");

const P_BOT: (&str, &str) = ("bot_id", "The bot (agent) the event belongs to.");
const P_THREAD: (&str, &str) = ("thread_id", "The thread, when there is one.");

/// The registry. Order is the order `events/list` shows.
pub static REGISTRY: &[EventType] = &[
    EventType {
        name: "approval.requested",
        title: "Approval requests",
        description: "An agent is waiting for the owner to approve an action (a tool call, an outbound message, a payment).",
        platform: true,
        agents: true,
        bot: false,
        filters: &[BOT, THREAD],
        payload: &[P_BOT, P_THREAD, ("approval_id", "Approval id in the source system (the runtime's approval id, or a computer's grant id)."), ("summary", "What the agent wants to do."), ("run_id", "The run waiting on it, when there is one."), ("source", "Platform: twin or computer."), ("status", "Platform: pending."), ("account_id", "Platform: the account, when there is one."), ("computer_id", "Platform, computer source: the computer."), ("approval", "Platform: the approval object (id `apr_…` for GET/POST /v1/approvals/{id}, kind, proposed_action, conversation_id and response_id when known, expires_at: twin default 24 h).")],
        runtime_aliases: &["approval.requested", "agent.approval.requested"],
    },
    EventType {
        name: "approval.resolved",
        title: "Approval decisions",
        description: "An approval was granted or denied (through POST /v1/approvals/{id}, an older approve route, or the owner in the Allternit app).",
        platform: true,
        agents: true,
        bot: false,
        filters: &[BOT, THREAD],
        payload: &[P_BOT, P_THREAD, ("approval_id", "Approval id in the source system."), ("decision", "approved | denied."), ("source", "Platform: twin or computer."), ("status", "Platform: approved | denied."), ("account_id", "Platform: the account, when there is one."), ("reason", "Platform: the reason sent with the decision, when one was."), ("approval", "Platform: the approval object (id `apr_…`; resolved_by = the API key id, console:<user> for the owner in the console, runtime when decided in the Allternit app).")],
        runtime_aliases: &["approval.resolved", "agent.run.approval_resolved"],
    },
    EventType {
        name: "approval.expired",
        title: "Expired approvals",
        description: "A held action waited past its expires_at with no decision; it will not run.",
        platform: true,
        agents: false,
        bot: false,
        filters: &[],
        payload: &[("approval_id", "Approval id in the source system."), ("source", "twin or computer."), ("status", "expired."), ("account_id", "The account, when there is one."), ("approval", "The approval object (id `apr_…`, kind, expires_at = the deadline it passed).")],
        runtime_aliases: &[],
    },
    EventType {
        name: "agent.run.completed",
        title: "Finished agent runs",
        description: "An agent run finished. Pushed by default only for a failed run or one that ran 2 minutes or longer.",
        platform: false,
        agents: true,
        bot: false,
        filters: &[BOT],
        payload: &[P_BOT, P_THREAD, ("run_id", "Run id."), ("status", "completed | failed | cancelled.")],
        runtime_aliases: &["agent.run.completed", "run.completed"],
    },
    EventType {
        name: "routine.failed",
        title: "Failed routines",
        description: "A routine run failed. The routine keeps its schedule until it fails five times in a row (then routine.paused).",
        platform: false,
        agents: true,
        bot: false,
        filters: &[BOT],
        payload: &[P_BOT, ("routineId", "The routine."), ("title", "The routine's name."), ("trigger", "What started the run: schedule, manual or event."), ("error", "Why it failed."), ("output", "Output the run produced before it failed, cut to 1 KB."), ("durationMs", "How long the run took, in milliseconds (number)."), ("event", "For an event-triggered run, the event it answered.")],
        runtime_aliases: &["routine.failed"],
    },
    EventType {
        name: "routine.paused",
        title: "Paused routines",
        description: "A routine was paused after repeated failures and will not run until the owner resumes it.",
        platform: false,
        agents: true,
        bot: false,
        filters: &[BOT],
        payload: &[P_BOT, ("routineId", "The routine."), ("title", "The routine's name."), ("auto", "true when the system paused it (boolean)."), ("consecutiveFailures", "Failures in a row that caused the pause (number)."), ("reason", "Plain-words reason."), ("error", "The last error.")],
        runtime_aliases: &["routine.paused"],
    },
    EventType {
        name: "computer.alert",
        title: "Computer alerts",
        description: "A computer crossed one of the owner's alert rules (offline, high CPU or a full disk).",
        platform: false,
        agents: true,
        bot: false,
        filters: &[("computerId", "Only this computer.")],
        payload: &[("computerId", "The computer."), ("rule", "Which rule fired (offline, cpu or disk)."), ("value", "The reading that fired it, rounded (number)."), ("title", "Short alert title."), ("summary", "One-line description."), ("actionUrl", "Where the owner sees it in the app."), ("level", "needs_you.")],
        runtime_aliases: &[],
    },
    EventType {
        name: "thread.needs_user",
        title: "Threads that need you",
        description: "A bot's thread needs the owner (a question, a held outbound email, a blocked task).",
        platform: false,
        agents: true,
        bot: true,
        filters: &[BOT, THREAD],
        payload: &[P_BOT, P_THREAD, ("reason", "Why the owner is needed.")],
        runtime_aliases: &["thread.needs_user"],
    },
    EventType {
        name: "message.received",
        title: "New messages",
        description: "A message arrived. Platform API: an inbound text on a project number, or a message to one of an account's agents on a connected channel. Agents and bots: a new inbound message on one of the bot's channels.",
        platform: true,
        agents: true,
        bot: true,
        filters: &[BOT, THREAD, ("channel", "Only this channel (e.g. sms, email, telegram).")],
        payload: &[P_BOT, P_THREAD, ("channel", "Channel the message came in on."), ("from", "Sender, as the channel names them."), ("text", "Message text (may be truncated).")],
        runtime_aliases: &["message.received", "channel.message.received"],
    },
    EventType {
        name: "agent.message.sent",
        title: "Messages from your agents",
        description: "An agent sent its owner a message and asked for a push (send_user_message): a result, a file, an update. Any session the owner runs: a bot's chat, a chat, a Gizzi Code session. Quiet hours apply.",
        platform: false,
        agents: true,
        bot: false,
        filters: &[BOT, THREAD],
        payload: &[P_BOT, P_THREAD, ("sessionId", "The agent session that sent it."), ("sessionTitle", "The session's name when it has no bot."), ("kind", "message or question."), ("text", "Preview of the message (at most 200 characters)."), ("ref", "What the message points at, when given (a file id, a page).")],
        runtime_aliases: &["agent.message.sent"],
    },
    EventType {
        name: "factory.node.updated",
        title: "Factory node changes",
        description: "A node of a Factory run changed status (started, checking, done, failed). One event per change.",
        platform: false,
        agents: true,
        bot: false,
        filters: &[],
        payload: &[("dagId", "The run (DAG) id."), ("nodeId", "The node id."), ("status", "The node's new status."), ("cause", "The ledger event that changed it."), ("eventId", "That ledger event's id.")],
        runtime_aliases: &["factory.node.updated"],
    },
    EventType {
        name: "factory.run.completed",
        title: "Factory runs finished",
        description: "Every node of a Factory run ended. Sent once per run.",
        platform: false,
        agents: true,
        bot: false,
        filters: &[],
        payload: &[("dagId", "The run (DAG) id."), ("status", "done, or failed when any node failed."), ("nodes", "Number of nodes (number)."), ("failed", "Number that failed (number).")],
        runtime_aliases: &["factory.run.completed"],
    },
    EventType {
        name: "intention.due",
        title: "Reminders that come due",
        description: "A reminder with a due time came due. Sent once per reminder, without a new agent turn.",
        platform: false,
        agents: true,
        bot: false,
        filters: &[],
        payload: &[("intentionId", "The reminder's id."), ("title", "The reminder text."), ("dueAt", "When it was due (UTC).")],
        runtime_aliases: &["intention.due"],
    },
    EventType {
        name: "message.status",
        title: "Text delivery updates",
        description: "Platform API: an outbound text changed delivery status.",
        platform: true,
        agents: false,
        bot: false,
        filters: &[],
        payload: &[("id", "Message id."), ("status", "New status.")],
        runtime_aliases: &[],
    },
    EventType {
        name: "registration.updated",
        title: "Number registration changes",
        description: "Platform API: a number's 10DLC / toll-free registration changed state.",
        platform: true,
        agents: false,
        bot: false,
        filters: &[],
        payload: &[("number_id", "Number id."), ("state", "New registration state.")],
        runtime_aliases: &[],
    },
    EventType {
        name: "call.started",
        title: "Started calls",
        description: "Platform API: a call with a project's agent started (phone in or out, or a realtime session). data.call is the call.",
        platform: true,
        agents: false,
        bot: false,
        filters: &[],
        payload: &[("call", "The call object (object).")],
        runtime_aliases: &[],
    },
    EventType {
        name: "call.ended",
        title: "Ended calls",
        description: "A phone or in-app call with a bot ended. Platform API: data.call is the call, with status, duration_seconds and end_reason.",
        platform: true,
        agents: true,
        bot: false,
        filters: &[BOT],
        payload: &[P_BOT, P_THREAD, ("call_id", "Call id."), ("missed", "true when nobody answered (boolean)."), ("duration_s", "Seconds (number).")],
        runtime_aliases: &["call.ended"],
    },
    EventType {
        name: "call.transcript.ready",
        title: "Call transcripts",
        description: "Platform API: a call's transcript is complete (sent right after call.ended). data.transcript has every line.",
        platform: true,
        agents: false,
        bot: false,
        filters: &[],
        payload: &[("call_id", "Call id."), ("lines", "Number of lines (number)."), ("transcript", "The transcript object (object).")],
        runtime_aliases: &[],
    },
    EventType {
        name: "inbox.item.created",
        title: "New inbox items",
        description: "A new item landed in the owner's Allternit inbox.",
        platform: true,
        agents: true,
        bot: false,
        filters: &[BOT],
        payload: &[P_BOT, P_THREAD, ("item_id", "Inbox item id."), ("kind", "Item kind."), ("title", "Short title.")],
        runtime_aliases: &["inbox.item.created"],
    },
    EventType {
        name: "vendor.ticket.created",
        title: "New vendor tickets",
        description: "A ticket was opened for a vendor bot to work on (call get_ticket, do the work, then post_result).",
        platform: false,
        agents: false,
        bot: true,
        filters: &[BOT, THREAD],
        payload: &[P_BOT, P_THREAD, ("ticket_id", "Ticket id (for get_ticket)."), ("deadline_at", "RFC 3339 deadline.")],
        runtime_aliases: &["vendor.ticket.created"],
    },
    EventType {
        name: "subscription.login_needed",
        title: "AI subscription needs sign-in",
        description: "A connected AI subscription (e.g. ChatGPT, Claude) needs the owner to sign in again.",
        platform: false,
        agents: true,
        bot: false,
        filters: &[("provider", "Only this provider.")],
        payload: &[("provider", "Provider id."), ("account", "Account label, when known.")],
        runtime_aliases: &["subscription.login_needed"],
    },
    EventType {
        name: "subscription.signed_in",
        title: "AI subscription signed in again",
        description: "A connected AI subscription is signed in again.",
        platform: false,
        agents: true,
        bot: false,
        filters: &[("provider", "Only this provider.")],
        payload: &[("provider", "Provider id."), ("account", "Account label, when known.")],
        runtime_aliases: &["subscription.signed_in"],
    },
    EventType {
        name: "attention.opened",
        title: "Something needs fixing",
        description: "A routine failed or was missed, a bot has no one to run it, or another problem needs you. Sent again until it is fixed.",
        platform: false,
        agents: true,
        bot: false,
        filters: &[("kind", "Only this kind of problem."), ("severity", "Only this severity (info, warn, critical).")],
        payload: &[("attention_id", "Attention item id."), ("kind", "routine_failed, routine_missed, routine_needs_bot, dead_letter, lane_down, ..."), ("severity", "info, warn or critical."), ("summary", "One plain sentence."), ("action_url", "Where to fix it."), ("bot_name", "The bot, when there is one.")],
        runtime_aliases: &["attention.opened"],
    },
    EventType {
        name: "attention.resolved",
        title: "Problem fixed",
        description: "A problem that needed fixing is resolved.",
        platform: false,
        agents: true,
        bot: false,
        filters: &[("kind", "Only this kind of problem.")],
        payload: &[("attention_id", "Attention item id."), ("kind", "Kind of problem."), ("summary", "One plain sentence.")],
        runtime_aliases: &["attention.resolved"],
    },
    EventType {
        name: "usage.threshold",
        title: "Usage alerts",
        description: "Usage crossed a threshold (e.g. 80% or 100% of included minutes or credits). Platform API: the project's spend reached 50, 80 or 100% of its monthly spend cap (`meter` = `spend`, once each per month).",
        platform: true,
        agents: true,
        bot: false,
        filters: &[("meter", "Only this meter.")],
        payload: &[("meter", "Meter name (`cloud_spend` = the monthly cloud budget, `spend` = a Platform API project's spend against its cap; both in USD)."), ("percent", "Threshold crossed (number)."), ("used", "Amount used (number)."), ("limit", "Plan amount or spend cap (number)."), ("period", "Billing period, e.g. 2026-10.")],
        runtime_aliases: &["usage.threshold"],
    },
    EventType {
        name: "phone.step",
        title: "Phone steps",
        description: "One phone tool call on one of your linked phones finished (a tap, a read, a sent text...), from a bot, a phone skill, a phone task or the Platform API (/v1/phones). Never carries screenshots, screen text or what was typed.",
        platform: true,
        agents: false,
        bot: false,
        filters: &[],
        payload: &[("step_id", "Step id."), ("run_id", "The run the step belongs to (task-, skill- or api- prefix)."), ("serial", "Phone serial."), ("tool", "Phone tool, e.g. phone.tap."), ("label", "Short label, e.g. \"tap Sign in\"."), ("ok", "Whether it worked (boolean)."), ("error", "Why it failed, when it failed."), ("duration_ms", "Milliseconds (number)."), ("source", "bot, skill, task, routine or api."), ("snapshot", "Whether Desktop kept a frame for it (boolean).")],
        runtime_aliases: &["phone.step"],
    },
    EventType {
        name: "phone.run.completed",
        title: "Phone runs finished",
        description: "A phone task or a phone skill replay ended, successfully or not. Its steps are in GET /v1/phones/{serial}/history?run_id=.",
        platform: true,
        agents: false,
        bot: false,
        filters: &[],
        payload: &[("run_id", "Run id."), ("serial", "Phone serial, when one was named."), ("ok", "Whether it reached its goal (boolean)."), ("status", "Task: done, failed, max_steps or timeout. Skill: succeeded, diverged or failed. Either: denied, approval_timeout or phone_locked."), ("skill", "Skill name, for a skill run."), ("source", "task, skill or routine."), ("steps", "Steps run (number)."), ("failed", "Steps that failed (number)."), ("model_calls", "Model calls made (number)."), ("duration_ms", "Milliseconds, not counting time spent waiting on a hold (number)."), ("held_ms", "Milliseconds spent waiting on holds (number)."), ("holds", "The run's holds: [{approval_id, effect, state}].")],
        runtime_aliases: &["phone.run.completed"],
    },
    EventType {
        name: "phone.fleet_run.completed",
        title: "Phone fleet runs finished",
        description: "Every run of a fleet run (POST /v1/phones/runs) ended, or none could start. Each run's own end is phone.run.completed; the whole fleet run is GET /v1/phones/runs/{id}.",
        platform: true,
        agents: false,
        bot: false,
        filters: &[],
        payload: &[("fleet_run_id", "Fleet run id (pfr_)."), ("kind", "task or skill."), ("runs", "Runs started (number)."), ("succeeded", "Runs that reached their goal (number)."), ("failed", "Runs that ended without it (number)."), ("not_started", "Phones whose run could not start (number).")],
        runtime_aliases: &[],
    },
    EventType {
        name: "phone.approval.requested",
        title: "Phone action needs approval",
        description: "A sensitive action on one of your linked phones (pay, delete, send, call, a credential, a money app, a security setting) is held until the owner approves it in the Allternit app. API keys can't approve. Never carries screenshots or screen text.",
        platform: true,
        agents: false,
        bot: false,
        filters: &[],
        payload: &[("approval_id", "The hold's approval id (hold_id on the retry)."), ("run_id", "The run the action belongs to, when there is one."), ("serial", "Phone serial."), ("effect", "pay, delete, send, call, credential, money_app or security_setting."), ("tool", "Phone tool, e.g. phone.tap."), ("state", "requested.")],
        runtime_aliases: &["phone.approval.requested"],
    },
    EventType {
        name: "phone.approval.resolved",
        title: "Phone approval resolved",
        description: "A held phone action was approved, denied, expired or changed (approved, but the screen no longer matched). Never carries screenshots or screen text.",
        platform: true,
        agents: false,
        bot: false,
        filters: &[],
        payload: &[("approval_id", "The hold's approval id."), ("run_id", "The run the action belongs to, when there is one."), ("serial", "Phone serial."), ("effect", "The hold's effect."), ("tool", "Phone tool, e.g. phone.tap."), ("state", "approved, denied, expired or changed.")],
        runtime_aliases: &["phone.approval.resolved"],
    },
    EventType {
        name: "phone.messages.imported",
        title: "Messages synced from your phone",
        description: "Your phone shared a batch of conversations with Allternit (a sync you asked for, or chats you added on the phone). Metadata only: counts and ids, never message text, phone numbers or names.",
        platform: false,
        agents: true,
        bot: false,
        filters: &[],
        payload: &[("phone_id", "The phone."), ("conversations", "Conversations in the batch (number)."), ("messages", "Messages in the batch (number)."), ("principal", "Who asked, e.g. bot:<id>."), ("code", "ok, stale_data or the error code.")],
        runtime_aliases: &["phone.messages.imported"],
    },
    EventType {
        name: "phone.messages.send.requested",
        title: "Text message waiting for approval",
        description: "A bot or app asked to send a text from your phone and it is held until you approve it. Metadata only: ids, never the text, number or contact name.",
        platform: false,
        agents: true,
        bot: false,
        filters: &[],
        payload: &[("job_id", "The send job."), ("approval_id", "The hold in the inbox."), ("phone_id", "The phone."), ("principal", "Who asked, e.g. bot:<id>."), ("is_group", "Whether the chat is a group (boolean)."), ("expires_at", "When the hold expires (30 minutes).")],
        runtime_aliases: &["phone.messages.send.requested"],
    },
    EventType {
        name: "phone.messages.send.updated",
        title: "Text message status",
        description: "A held text changed state: approved, sent, failed, denied, cancelled, expired or unknown (the phone may or may not have sent it). Metadata only.",
        platform: false,
        agents: true,
        bot: false,
        filters: &[],
        payload: &[("job_id", "The send job."), ("phone_id", "The phone."), ("principal", "Who asked."), ("state", "approved, sent, failed, denied, cancelled, expired or unknown."), ("code", "The error code, when it did not send.")],
        runtime_aliases: &["phone.messages.send.updated"],
    },
    EventType {
        name: "phone.messages.access.changed",
        title: "Messages access changed",
        description: "Who may read or send your phone messages changed: a chat was added or removed on the phone, or access was narrowed or revoked. Metadata only: a principal and counts, never chat names.",
        platform: false,
        agents: true,
        bot: false,
        filters: &[],
        payload: &[("phone_id", "The phone."), ("principal", "Whose access changed."), ("change", "granted, reduced or revoked."), ("conversations", "Chats shared with that principal after the change (number).")],
        runtime_aliases: &["phone.messages.access.changed"],
    },
    EventType {
        name: "files.share.accessed",
        title: "Files share access",
        description: "A guest opened, listed, downloaded from, uploaded to, commented on or woke the computer through a Files drive share, or was denied. One event per audit row (contracts/files-drive/schema/events.json, ShareAccessed). Guests only ever see the folder they were given; names are not in the event.",
        platform: false,
        agents: true,
        bot: false,
        filters: &[("computer_id", "Only shares on this computer.")],
        payload: &[("computer_id", "The runtime device id the shared folder lives on."), ("access", "The audit row: share_id, guest_id, action (redeem, list, download, upload, comment, wake), item_id when there is one, result (allowed or denied), error code when denied, at.")],
        runtime_aliases: &[],
    },
    EventType {
        name: "mail.received",
        title: "Mail received",
        description: "An email arrived at one of the project's mailboxes (/v1/mailboxes). Carries any one-time codes and sign-in links found in it; the full body is in GET /v1/mailboxes/{id}/messages/{message_id}.",
        platform: true,
        agents: false,
        bot: false,
        filters: &[],
        payload: &[("message", "The mail message object (id, mailbox_id, from, to, subject, snippet, codes, links, is_verification, received_at).")],
        runtime_aliases: &[],
    },
    // Files drive (contracts/files-drive SPEC section 14), from the owner's own computers.
    EventType {
        name: "files.inbox.dropped",
        title: "Files dropped in Inbox",
        description: "A file landed in the Inbox folder of one of your computers. Its task waits for your approval (task_state needs_approval) unless a folder rule you saved pre-approved it (approved_by_rule). The file is untrusted data; never its content.",
        platform: false,
        agents: true,
        bot: false,
        filters: &[],
        payload: &[("computer_id", "The computer."), ("root_id", "The folder (root) id."), ("item_id", "The file's id."), ("name", "File name."), ("size", "Bytes (number)."), ("dropped_by", "Who dropped it: {kind, id, display_name}."), ("untrusted", "Always true (boolean)."), ("task_id", "The Inbox task."), ("task_state", "needs_approval or approved_by_rule."), ("rule_id", "The folder rule, when one approved it.")],
        runtime_aliases: &["files.inbox.dropped"],
    },
    EventType {
        name: "files.task.result",
        title: "Inbox task results",
        description: "An approved Inbox or folder-rule task finished, failed, or was rejected by the owner. A result is saved next to the file (or in Agent Output) with a provenance sidecar.",
        platform: false,
        agents: true,
        bot: false,
        filters: &[],
        payload: &[("computer_id", "The computer."), ("task_id", "The Inbox task."), ("input_item_id", "The dropped file's id."), ("status", "succeeded, failed or rejected."), ("result_item_ids", "The result file and its sidecar."), ("agent_id", "The agent identity that ran it."), ("error", "Why it failed, when it failed.")],
        runtime_aliases: &["files.task.result"],
    },
    EventType {
        name: "files.conflict",
        title: "File conflicts",
        description: "A write to the Files drive found a newer version and was kept as a conflict copy beside it (nothing was overwritten).",
        platform: false,
        agents: true,
        bot: false,
        filters: &[],
        payload: &[("computer_id", "The computer."), ("conflict", "The ConflictInfo: original_item_id, base_rev, current_rev, conflict_item, conflict_name.")],
        runtime_aliases: &["files.conflict"],
    },
    EventType {
        name: "task.updated",
        title: "Background task updates",
        description: "A background tool call (an MCP task) changed state: it needs input, resumed, finished, failed or was cancelled. Progress ticks while it keeps working are not events.",
        platform: false,
        agents: true,
        bot: false,
        filters: &[STATUS],
        payload: &[("task_id", "The task id (taskId in tasks/get)."), ("tool", "The tool the task runs."), ("status", "working, input_required, completed, failed or cancelled."), ("client", "The connected app the call came from."), ("error", "Why it failed, when it failed.")],
        runtime_aliases: &[],
    },
    EventType {
        name: "computer.status.changed",
        title: "Computer status changes",
        description: "A cloud computer started running or stopped (stopped by you, by a plan or credit limit, by the provider, or removed).",
        platform: false,
        agents: true,
        bot: false,
        filters: &[COMPUTER, STATUS],
        payload: &[("computer_id", "The computer."), ("status", "running or stopped."), ("reason", "Why it stopped (user_stopped, credits_exhausted, provider_stopped, deleted ...); absent when it started.")],
        runtime_aliases: &[],
    },    // Delivery crew (CONTRACT-delivery-2026-12-11 section 10): ids, statuses and codes only.
    EventType {
        name: "delivery.order.created",
        title: "Delivery order created",
        description: "A delivery order was created (photo intake, typed by the crew, or by an agent). Ids only: never customer names, numbers or addresses.",
        platform: false,
        agents: true,
        bot: false,
        filters: &[],
        payload: &[("workspace_id", "The delivery workspace."), ("order_id", "The order."), ("order_no", "The store's order number."), ("type", "delivery, delivery_removal, removal_only or transfer."), ("source", "intake, manual or agent.")],
        runtime_aliases: &[],
    },
    EventType {
        name: "delivery.order.updated",
        title: "Delivery order status",
        description: "A delivery order changed status. Ids and statuses only.",
        platform: false,
        agents: true,
        bot: false,
        filters: &[],
        payload: &[("workspace_id", "The delivery workspace."), ("order_id", "The order."), ("order_no", "The store's order number."), ("status", "draft, received, booked, picked_up, en_route, delivered or cancelled."), ("previous_status", "The status before.")],
        runtime_aliases: &[],
    },
    EventType {
        name: "delivery.route.updated",
        title: "Delivery route changes",
        description: "A truck's route for a day was optimized, edited, published, started or finished.",
        platform: false,
        agents: true,
        bot: false,
        filters: &[],
        payload: &[("workspace_id", "The delivery workspace."), ("route_id", "The route."), ("date", "The local date (YYYY-MM-DD)."), ("truck_id", "The truck."), ("revision", "Route revision (number)."), ("status", "draft, published, started, done or cancelled.")],
        runtime_aliases: &[],
    },
    EventType {
        name: "delivery.stop.updated",
        title: "Delivery stop changes",
        description: "A stop on a route changed: started, arrived, done, skipped. Drivers get it for their own routes.",
        platform: false,
        agents: true,
        bot: false,
        filters: &[],
        payload: &[("workspace_id", "The delivery workspace."), ("route_id", "The route."), ("stop_id", "The stop."), ("order_id", "The order."), ("kind", "pickup, delivery, removal or dump."), ("status", "pending, en_route, arrived, done or skipped.")],
        runtime_aliases: &[],
    },
    EventType {
        name: "delivery.text.held",
        title: "Delivery text waiting for approval",
        description: "A customer or rep text is held until a crew member approves the exact text. Ids only: never the text or the number.",
        platform: false,
        agents: true,
        bot: false,
        filters: &[],
        payload: &[("workspace_id", "The delivery workspace."), ("message_id", "The held text."), ("order_id", "The order."), ("kind", "received, booked, picked_up, on_the_way, delivered, rep_confirm or update."), ("expires_at", "When the hold expires (30 minutes).")],
        runtime_aliases: &[],
    },
    EventType {
        name: "delivery.text.updated",
        title: "Delivery text status",
        description: "A delivery text changed state: queued, submitted, failed, expired, denied or unknown. Ids and codes only.",
        platform: false,
        agents: true,
        bot: false,
        filters: &[],
        payload: &[("workspace_id", "The delivery workspace."), ("message_id", "The text."), ("order_id", "The order."), ("kind", "The text kind."), ("status", "queued, submitted, failed, expired, denied or unknown."), ("code", "The error code, when there is one.")],
        runtime_aliases: &[],
    },
    EventType {
        name: "delivery.payment.updated",
        title: "Delivery payment",
        description: "A Square payment link for an order was created, paid or refunded.",
        platform: false,
        agents: true,
        bot: false,
        filters: &[],
        payload: &[("workspace_id", "The delivery workspace."), ("order_id", "The order."), ("payment_status", "none, link_sent, paid or refunded.")],
        runtime_aliases: &[],
    },
    EventType {
        name: "delivery.customer.request",
        title: "Delivery customer request",
        description: "A customer asked to reschedule or for a call from the tracking page.",
        platform: false,
        agents: true,
        bot: false,
        filters: &[],
        payload: &[("workspace_id", "The delivery workspace."), ("order_id", "The order."), ("request_id", "The request."), ("kind", "reschedule or call.")],
        runtime_aliases: &[],
    },
    EventType {
        name: "delivery.customer.optout",
        title: "Delivery text opt-out",
        description: "A customer replied STOP; texts to that number are off for the workspace. No number in the event.",
        platform: false,
        agents: true,
        bot: false,
        filters: &[],
        payload: &[("workspace_id", "The delivery workspace."), ("matched_orders", "Orders with that number (number).")],
        runtime_aliases: &[],
    },
    EventType {
        name: "delivery.intake.ready",
        title: "Delivery photo read",
        description: "A photographed order sheet was read into a draft order for the crew to check.",
        platform: false,
        agents: true,
        bot: false,
        filters: &[],
        payload: &[("workspace_id", "The delivery workspace."), ("order_id", "The draft order."), ("low_confidence_count", "Fields to check (number).")],
        runtime_aliases: &[],
    },
];

/// Event types a Platform API webhook can subscribe to: the 051 list, the P3
/// `call.*` events, `usage.threshold` (P5 spend caps), the approvals lifecycle
/// (`approval.requested`, plus `approval.resolved` / `approval.expired` from
/// `/v1/approvals`), P4's `approval.requested`
/// and `inbox.item.created` (from the project's hosted runtime, per account),
/// `phone.*` (the project owner's own phones, from their Desktop), and
/// `mail.received` (the project's mailboxes).
pub const PLATFORM_EVENTS: [&str; 17] = ["approval.requested", "approval.resolved", "approval.expired", "message.received", "message.status", "registration.updated", "call.started", "call.ended", "call.transcript.ready", "inbox.item.created", "usage.threshold", "phone.step", "phone.run.completed", "phone.fleet_run.completed", "phone.approval.requested", "phone.approval.resolved", "mail.received"];

pub fn find(name: &str) -> Option<&'static EventType> {
    REGISTRY.iter().find(|e| e.name == name)
}

/// Every registered event the audience may see.
pub fn visible(audience: Audience) -> impl Iterator<Item = &'static EventType> {
    REGISTRY.iter().filter(move |e| e.visible_to(audience))
}

/// `events/list` entries for an audience. Every event is offered by webhook
/// (`events/subscribe`), poll (`events/poll`) and push (`events/stream`):
/// all three read the same user backbone (`mcp_events`, `mcp_events::stream`).
pub fn mcp_list(audience: Audience) -> Vec<mcp_protocol::events::EventDef> {
    use mcp_protocol::events::DeliveryMode;
    visible(audience)
        .filter(|e| e.agents || e.bot)
        .map(|e| mcp_protocol::events::EventDef {
            name: e.name,
            description: e.description,
            delivery: vec![DeliveryMode::Webhook, DeliveryMode::Poll, DeliveryMode::Push],
            input_schema: e.input_schema(audience),
            payload_schema: e.payload_schema(),
        })
        .collect()
}

/// The registry name a runtime ledger type is forwarded as, or `None` when
/// it isn't an event any sink carries (it is then ignored, not an error).
/// Platform-only events with a runtime alias (`phone.*`) are forwarded too:
/// [`crate::routes::runtime_events::platform_fan_out`] sends them to the
/// owner's projects.
/// Our own echoes (`channel.message.received` with `own: true`) are dropped.
pub fn from_runtime(ledger_type: &str, data: &Value) -> Option<&'static str> {
    if ledger_type == "channel.message.received" && data["own"].as_bool() == Some(true) {
        return None;
    }
    REGISTRY
        .iter()
        .find(|e| (e.agents || e.bot || e.platform) && e.runtime_aliases.contains(&ledger_type))
        .map(|e| e.name)
}

/// Store a user-scoped event and queue it for every live, verified MCP
/// subscription of that user whose name matches and whose arguments the
/// event's `data` contains. `source`/`source_id` make the call idempotent:
/// `Ok(None)` = already stored under that pair.
pub async fn emit_user_event(
    db: &PgPool,
    user_id: &str,
    name: &str,
    data: &Value,
    occurred_at: Option<DateTime<Utc>>,
    source: &str,
    source_id: Option<&str>,
) -> Result<Option<String>, sqlx::Error> {
    let id = new_id("evt_");
    let mut tx = db.begin().await?;
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1,0))").bind(user_id).execute(&mut *tx).await?;
    let stored: Option<String> = sqlx::query_scalar(
        "INSERT INTO platform_events (id, project_id, subject, user_id, type, data, source, source_id, occurred_at) \
         VALUES ($1, NULL, 'user', $2, $3, $4, $5, $6, $7) \
         ON CONFLICT (source, source_id) WHERE source_id IS NOT NULL DO NOTHING RETURNING id",
    )
    .bind(&id)
    .bind(user_id)
    .bind(name)
    .bind(data)
    .bind(source)
    .bind(source_id)
    .bind(occurred_at)
    .fetch_optional(&mut *tx)
    .await?;
    if stored.is_none() {
        tx.rollback().await?;
        return Ok(None);
    }
    sqlx::query(
        "INSERT INTO platform_webhook_deliveries (id, webhook_id, event_id) \
         SELECT 'whd_' || replace(gen_random_uuid()::text, '-', ''), w.id, $2 FROM platform_webhooks w \
         WHERE w.kind = 'mcp_subscription' AND w.deleted_at IS NULL AND w.user_id = $1 AND $3 = ANY(w.events) \
           AND w.verified_at IS NOT NULL AND (w.refresh_before IS NULL OR w.refresh_before > now()) \
           AND $4::jsonb @> w.arguments \
         ON CONFLICT DO NOTHING",
    )
    .bind(user_id)
    .bind(&id)
    .bind(name)
    .bind(data)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(Some(id))
}

/// `task.updated` data. `owner_id` is `mcp_tasks.owner_id` (`user|client|target`);
/// returns the user it belongs to and the payload.
pub fn task_updated_data(owner_id: &str, task_id: &str, tool: &str, status: &str, error: Option<&str>) -> (String, Value) {
    let mut parts = owner_id.splitn(3, '|');
    let user = parts.next().unwrap_or_default().to_string();
    let client = parts.next().unwrap_or_default();
    let mut data = json!({ "task_id": task_id, "tool": tool, "status": status, "client": client });
    if let Some(e) = error {
        data["error"] = json!(e);
    }
    (user, data)
}

/// Put a task state change on the backbone. `stamp` (the row's update time)
/// keeps one change to one event, even when the call is repeated. A failure is
/// logged, never returned: the task already moved.
pub async fn emit_task_updated(db: &PgPool, owner_id: &str, task_id: &str, tool: &str, status: &str, error: Option<&str>, stamp: i64) {
    let (user, data) = task_updated_data(owner_id, task_id, tool, status, error);
    if user.is_empty() {
        return;
    }
    let source_id = format!("{task_id}:{status}:{stamp}");
    if let Err(e) = emit_user_event(db, &user, "task.updated", &data, None, "mcp-task", Some(&source_id)).await {
        tracing::warn!("task.updated event: {e}");
    }
}

/// Put a cloud computer's status change on the backbone. `change_id` is the
/// usage session id plus the direction, so one change is one event. A failure
/// is logged, never returned.
pub async fn emit_computer_status(db: &PgPool, user_id: &str, computer_id: &str, status: &str, reason: Option<&str>, change_id: &str) {
    let mut data = json!({ "computer_id": computer_id, "status": status });
    if let Some(r) = reason {
        data["reason"] = json!(r);
    }
    if let Err(e) = emit_user_event(db, user_id, "computer.status.changed", &data, None, "computer-status", Some(change_id)).await {
        tracing::warn!("computer.status.changed event: {e}");
    }
}

/// The servers that offer an event, as `GET /api/v1/events/catalog` names them:
/// `agents` (the MCP agents server, `/mcp`), `bot` (a vendor-bot connector,
/// `/mcp/bots/:id`), `platform` (Platform API project webhooks).
pub fn servers(e: &EventType) -> Vec<&'static str> {
    [(e.agents, "agents"), (e.bot, "bot"), (e.platform, "platform")].into_iter().filter(|(on, _)| *on).map(|(_, s)| s).collect()
}

/// The registry as people see it (Settings › Connected apps).
pub fn catalog() -> Value {
    json!({
        "events": REGISTRY.iter().map(|e| json!({
            "name": e.name,
            "title": e.title,
            "description": e.description,
            "servers": servers(e),
        })).collect::<Vec<_>>()
    })
}

/// `GET /api/v1/events/catalog` (signed-in users): every registered event with
/// a plain-words title, its description and which servers offer it.
pub fn routes() -> axum::Router<std::sync::Arc<crate::ApiState>> {
    axum::Router::new().route("/api/v1/events/catalog", axum::routing::get(catalog_route))
}

async fn catalog_route(axum::extract::State(state): axum::extract::State<std::sync::Arc<crate::ApiState>>, headers: axum::http::HeaderMap) -> axum::response::Response {
    use axum::response::IntoResponse;
    if let Err(e) = crate::auth::resolve_user(&state.db, &headers).await {
        return e.into_response();
    }
    axum::Json(catalog()).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_unique_and_platform_list_matches_the_registry() {
        let mut names: Vec<_> = REGISTRY.iter().map(|e| e.name).collect();
        names.sort();
        names.dedup();
        assert_eq!(names.len(), REGISTRY.len());
        let platform: Vec<_> = visible(Audience::Platform).map(|e| e.name).collect();
        assert_eq!(platform, PLATFORM_EVENTS.to_vec());
        assert_eq!(super::super::platform_v1::events::EVENT_TYPES, PLATFORM_EVENTS);
    }

    #[test]
    fn routine_and_computer_alert_events_are_on_the_agents_server_only() {
        let agents: Vec<_> = mcp_list(Audience::Agents).into_iter().map(|e| e.name).collect();
        let bot: Vec<_> = mcp_list(Audience::Bot).into_iter().map(|e| e.name).collect();
        for n in ["routine.failed", "routine.paused", "computer.alert"] {
            assert!(agents.contains(&n) && !bot.contains(&n), "{n}");
            assert!(!visible(Audience::Platform).any(|e| e.name == n), "{n} is not a platform webhook event");
        }
        assert_eq!(from_runtime("routine.failed", &json!({})), Some("routine.failed"));
        assert_eq!(from_runtime("routine.paused", &json!({})), Some("routine.paused"));
    }

    #[test]
    fn scopes_split_agents_and_bot() {
        let agents: Vec<_> = mcp_list(Audience::Agents).into_iter().map(|e| e.name).collect();
        let bot: Vec<_> = mcp_list(Audience::Bot).into_iter().map(|e| e.name).collect();
        assert!(agents.contains(&"approval.requested") && agents.contains(&"subscription.login_needed"));
        assert!(!agents.contains(&"vendor.ticket.created") && !agents.contains(&"message.status"));
        assert_eq!(bot, vec!["thread.needs_user", "message.received", "vendor.ticket.created"]);
        // The bot connector never offers a bot_id argument: it is bound to the path.
        for e in mcp_list(Audience::Bot) {
            assert!(e.input_schema["properties"].get("bot_id").is_none(), "{}", e.name);
        }
        let a = mcp_list(Audience::Agents).into_iter().find(|e| e.name == "approval.requested").unwrap();
        assert_eq!(a.input_schema["properties"]["bot_id"]["type"], "string");
        assert_eq!(a.input_schema["additionalProperties"], false);
    }

    #[test]
    fn runtime_ledger_names_map_onto_the_registry() {
        assert_eq!(from_runtime("channel.message.received", &json!({ "own": false })), Some("message.received"));
        assert_eq!(from_runtime("channel.message.received", &json!({ "own": true })), None);
        assert_eq!(from_runtime("agent.approval.requested", &json!({})), Some("approval.requested"));
        assert_eq!(from_runtime("run.completed", &json!({})), Some("agent.run.completed"));
        assert_eq!(from_runtime("call.ended", &json!({})), Some("call.ended"));
        assert_eq!(from_runtime("phone.step", &json!({})), Some("phone.step"));
        assert_eq!(from_runtime("phone.run.completed", &json!({})), Some("phone.run.completed"));
        assert_eq!(from_runtime("phone.approval.requested", &json!({})), Some("phone.approval.requested"));
        assert_eq!(from_runtime("phone.approval.resolved", &json!({})), Some("phone.approval.resolved"));
        assert_eq!(from_runtime("inbox.changed", &json!({})), None);
        // Files drive: drops, task results and conflicts reach agents; plain changes stay on the computer.
        assert_eq!(from_runtime("files.inbox.dropped", &json!({ "untrusted": true })), Some("files.inbox.dropped"));
        assert_eq!(from_runtime("files.task.result", &json!({})), Some("files.task.result"));
        assert_eq!(from_runtime("files.conflict", &json!({})), Some("files.conflict"));
        assert_eq!(from_runtime("files.changed", &json!({})), None);
        // An agent's message to its owner (send_user_message).
        assert_eq!(from_runtime("agent.message.sent", &json!({ "kind": "message" })), Some("agent.message.sent"));
        assert_eq!(from_runtime("approval.resolved", &json!({})), Some("approval.resolved"));
        // Platform-only events can't be injected by a runtime.
        assert_eq!(from_runtime("approval.expired", &json!({})), None);
        assert_eq!(from_runtime("message.status", &json!({})), None);
        assert_eq!(from_runtime("registration.updated", &json!({})), None);
    }

    #[test]
    fn catalog_has_a_title_and_servers_for_every_event() {
        let c = catalog();
        let events = c["events"].as_array().unwrap();
        assert_eq!(events.len(), REGISTRY.len());
        for e in events {
            let title = e["title"].as_str().unwrap();
            assert!(!title.is_empty() && !title.contains('.'), "{e}");
            assert!(!e["servers"].as_array().unwrap().is_empty(), "{e}");
        }
        let approval = events.iter().find(|e| e["name"] == "approval.requested").unwrap();
        assert_eq!(approval["servers"], json!(["agents", "platform"]));
        let resolved = events.iter().find(|e| e["name"] == "approval.resolved").unwrap();
        assert_eq!(resolved["servers"], json!(["agents", "platform"]));
        let expired = events.iter().find(|e| e["name"] == "approval.expired").unwrap();
        assert_eq!(expired["servers"], json!(["platform"]));
        let msg = events.iter().find(|e| e["name"] == "message.received").unwrap();
        assert_eq!(msg["servers"], json!(["agents", "bot", "platform"]));
    }

    #[test]
    fn registry_lists_task_updated_and_computer_status_changed() {
        let agents: Vec<_> = mcp_list(Audience::Agents).into_iter().map(|e| e.name).collect();
        assert!(agents.contains(&"task.updated") && agents.contains(&"computer.status.changed"));
        let c = catalog();
        let names: Vec<_> = c["events"].as_array().unwrap().iter().map(|e| e["name"].as_str().unwrap()).collect();
        assert!(names.contains(&"task.updated") && names.contains(&"computer.status.changed"));
    }

    #[test]
    fn task_updated_payload_names_task_status_and_owner() {
        let (user, data) = task_updated_data("user_a|claude|agents", "t1", "run_code", "failed", Some("boom"));
        assert_eq!(user, "user_a");
        assert_eq!(data, json!({ "task_id": "t1", "tool": "run_code", "status": "failed", "client": "claude", "error": "boom" }));
    }

    #[tokio::test]
    async fn a_task_state_change_emits_one_event_and_a_repeat_adds_none() {
        let db = crate::routes::test_support::test_pool().await;
        crate::routes::test_support::events_backbone_schema(&db).await;
        emit_task_updated(&db, "user_a|claude|agents", "t1", "run_code", "completed", None, 100).await;
        emit_task_updated(&db, "user_a|claude|agents", "t1", "run_code", "completed", None, 100).await;
        let rows: Vec<(String, Value)> = sqlx::query_as("SELECT type, data FROM platform_events WHERE subject = 'user' AND user_id = 'user_a'").fetch_all(&db).await.unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].0, "task.updated");
        assert_eq!(rows[0].1["task_id"], "t1");
        assert_eq!(rows[0].1["status"], "completed");
    }

    #[tokio::test]
    async fn a_computer_status_change_emits_one_event_with_the_reason() {
        let db = crate::routes::test_support::test_pool().await;
        crate::routes::test_support::events_backbone_schema(&db).await;
        emit_computer_status(&db, "user_a", "pi_1", "stopped", Some("credits_exhausted"), "pus_1:stopped").await;
        emit_computer_status(&db, "user_a", "pi_1", "stopped", Some("credits_exhausted"), "pus_1:stopped").await;
        let rows: Vec<(String, Value)> = sqlx::query_as("SELECT type, data FROM platform_events WHERE subject = 'user' AND user_id = 'user_a'").fetch_all(&db).await.unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].0, "computer.status.changed");
        assert_eq!(rows[0].1, json!({ "computer_id": "pi_1", "status": "stopped", "reason": "credits_exhausted" }));
    }
}
