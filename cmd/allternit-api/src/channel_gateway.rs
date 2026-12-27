//! Channel Packs on the gateway tables (spec channel-packs.md, "Mapping and
//! sync contract"): one Thread <-> one `channel_conversation_bindings` row per
//! external conversation, an append-only `channel_message_log` for stable
//! remote ids / correlation ids / dedupe, and `bot_events` carrying
//! `channel.*` events tagged with the thread.
//!
//! Every platform sits behind [`ChannelTransport`] (inbound verify+normalize,
//! outbound post, identity, cursor fetch). Slack is the first implementation;
//! Teams / Discord / WhatsApp live in `channel_transports.rs`.
//!
//! Outbound goes through: binding read-only check -> channel_tools policy
//! (`channel.send` / `<provider>.send`: deny / ask) -> Allternit approval for
//! consequential posts -> transport -> stored remote id as
//! `last_outbound_cursor`. An uncertain delivery (timeout, 5xx) is stored as
//! `unconfirmed` and never re-posted blindly; the inbound echo or a resume
//! confirms it.

use std::sync::Arc;

use async_trait::async_trait;
use axum::extract::{Extension, Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post, put};
use axum::{Json, Router};
use rusqlite::{params, OptionalExtension};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::agent_gateway_routes::{id, now};
use crate::auth::AuthUser;
use crate::db::DbHandle;
use crate::gateway_runner::{create_approval, led, Cx};
use crate::AppState;

// ---------------------------------------------------------------- transport contract

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InboundKind {
    Message,
    ReactionUpdated,
    Edited,
    Deleted,
    /// Delivery receipt for one of our posts (WhatsApp statuses).
    Delivery,
}

impl InboundKind {
    pub fn event_type(self) -> &'static str {
        match self {
            InboundKind::Message => "channel.message.received",
            InboundKind::ReactionUpdated => "channel.reaction.updated",
            InboundKind::Edited => "channel.message.edited",
            InboundKind::Deleted => "channel.message.deleted",
            InboundKind::Delivery => "channel.message.delivery",
        }
    }
    fn as_str(self) -> &'static str {
        match self {
            InboundKind::Message => "message",
            InboundKind::ReactionUpdated => "reaction",
            InboundKind::Edited => "edited",
            InboundKind::Deleted => "deleted",
            InboundKind::Delivery => "delivery",
        }
    }
}

/// A normalized inbound platform event.
#[derive(Debug, Clone, PartialEq)]
pub struct Inbound {
    pub kind: InboundKind,
    pub workspace: Option<String>,
    pub channel: String,
    /// Stable external conversation key, e.g. `slack:<channel>:<root ts>`.
    pub conversation: String,
    /// The platform's own thread id inside the conversation (Slack root ts).
    pub thread: Option<String>,
    /// Stable id for dedupe: unique per (message | edit version | reaction change).
    pub remote_id: String,
    /// Id of the message the event is about (reactions/edits/deletes point at one).
    pub message_id: String,
    pub text: Option<String>,
    pub user: Option<String>,
    pub reaction: Option<String>,
    pub added: Option<bool>,
    /// Monotonic per-conversation cursor (Slack ts, Discord snowflake, WA timestamp...).
    pub cursor: Option<String>,
    /// Authored by our own bot/app: an echo of an outbound post, not user input.
    pub own: bool,
}

#[derive(Debug, Clone)]
pub struct Outbound {
    pub workspace: Option<String>,
    pub channel: String,
    pub thread: Option<String>,
    pub text: String,
    pub identity: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Receipt {
    pub remote_id: String,
    /// Posted by the app on the bot's behalf rather than as the exact identity.
    pub relayed: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub enum PostError {
    /// The platform said no (definite: nothing was posted).
    Rejected(String),
    /// Timeout / transport failure / 5xx: the message may or may not exist.
    Uncertain(String),
    /// The platform throttled the post (definite: nothing was posted). Safe to
    /// retry after `retry_after_secs` when the platform said how long.
    RateLimited { retry_after_secs: Option<u64>, detail: String },
}

impl PostError {
    /// A 429 reply: the wait the platform asked for, from the JSON body
    /// (Discord `retry_after`, Telegram `parameters.retry_after`, the cloud
    /// relays' `retryAfter`). Slack sends it only as a header, so it may be absent.
    pub fn rate_limited(body: &Value) -> PostError {
        let secs = ["/retry_after", "/parameters/retry_after", "/retryAfter"]
            .iter()
            .find_map(|p| body.pointer(p).and_then(|v| v.as_f64().or_else(|| v.as_str().and_then(|s| s.parse().ok()))))
            .filter(|s| s.is_finite() && *s >= 0.0)
            .map(|s| s.ceil() as u64);
        PostError::RateLimited { retry_after_secs: secs, detail: "rate limited".into() }
    }
}

/// What a provider can do, from its adapter's code (not a promise about the
/// platform at large). `history: false` means the adapter cannot replay missed
/// messages, which is different from a conversation with no new messages.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Capabilities {
    pub text: bool,
    /// Replies can stay inside a platform thread.
    pub threads: bool,
    /// `fetch_since` can replay messages missed while disconnected.
    pub history: bool,
    pub files_out: bool,
    pub files_in: bool,
    /// Reaction changes arrive as events.
    pub reactions: bool,
    /// Edits and deletes arrive as events.
    pub edits: bool,
    /// The platform reports delivered/read for our posts. Without it, "sent"
    /// only means the platform accepted the post.
    pub delivery_receipts: bool,
    /// Each bot can post under its own name (otherwise posts are prefixed "Name: ").
    pub per_bot_identity: bool,
}

impl Capabilities {
    pub const TEXT_ONLY: Capabilities =
        Capabilities { text: true, threads: false, history: false, files_out: false, files_in: false, reactions: false, edits: false, delivery_receipts: false, per_bot_identity: false };
}

#[derive(Debug, Clone, PartialEq)]
pub struct Identity {
    pub id: Option<String>,
    /// The platform lets us post as exactly this identity.
    pub exact: bool,
}

#[async_trait]
pub trait ChannelTransport: Send + Sync {
    async fn voice_clip(&self, _channel: &str, _file_id: &str) -> Option<Vec<u8>> { None }
    async fn post_voice(&self, _out: &Outbound, _clip: &crate::channel_files::ChannelFile) -> Result<Receipt, PostError> {
        Err(PostError::Rejected("voice notes unavailable".into()))
    }
    fn provider(&self) -> &'static str;
    /// What this adapter supports. Default: plain text only.
    fn capabilities(&self) -> Capabilities {
        Capabilities::TEXT_ONLY
    }
    /// Verify the platform signature/token on an inbound webhook.
    fn verify(&self, secret: &str, headers: &HeaderMap, body: &[u8]) -> Result<(), String>;
    /// Payload -> zero or more normalized events (unknown shapes yield none).
    fn normalize(&self, payload: &Value) -> Vec<Inbound>;
    fn identity(&self, requested: Option<&str>) -> Identity;
    async fn post(&self, out: &Outbound) -> Result<Receipt, PostError>;
    /// Post `out.text` together with files. Platforms that take no bot attachments keep this default.
    async fn post_files(&self, _out: &Outbound, _files: &[crate::channel_files::ChannelFile]) -> Result<Receipt, PostError> {
        Err(PostError::Rejected("attachments_unsupported".into()))
    }
    /// Events after `cursor` for a conversation (reconnect). Adapters without
    /// replay keep this default, which says so instead of returning an empty
    /// list that would read as "nothing was missed".
    async fn fetch_since(&self, _channel: &str, _thread: Option<&str>, _cursor: Option<&str>) -> Result<Vec<Inbound>, String> {
        Err(HISTORY_UNSUPPORTED.into())
    }
    /// Card capability (OpenUI channels, `channel_cards`). Default: none, so a reply that
    /// holds an answer card goes out as text and gizzi is never spawned. An adapter that
    /// returns `post: true` must implement [`ChannelTransport::post_card`]; `edit: true`
    /// also [`ChannelTransport::update_card`].
    fn card_support(&self) -> crate::channel_cards::CardSupport {
        crate::channel_cards::CardSupport::NONE
    }
    /// Post a compiled card. `card.render.output` is the provider payload (Block Kit,
    /// Components V2, Adaptive Card, Telegram message, WhatsApp interactive), `card.prose`
    /// the reply's text outside the card, and `out.text` the whole reply as plain text
    /// (notification / fallback text). Default: post the text.
    async fn post_card(
        &self,
        out: &Outbound,
        _card: &crate::channel_cards::ChannelCard,
    ) -> Result<Receipt, PostError> {
        self.post(out).await
    }
    /// Replace the posted card `message_id` with a re-render. Called only when
    /// `card_support().edit` and the provider edits messages (never WhatsApp); otherwise
    /// the gateway posts the re-render as a follow-up with `post_card`.
    async fn update_card(
        &self,
        _out: &Outbound,
        _message_id: &str,
        _card: &crate::channel_cards::ChannelCard,
    ) -> Result<Receipt, PostError> {
        Err(PostError::Rejected("card_update_unsupported".into()))
    }
}

/// Post a card; a definite refusal of the card payload falls back to the plain text
/// (nothing was posted, so that is safe). `Ok(true)` = the card itself went out.
async fn post_card_or_text(
    tx: &dyn ChannelTransport,
    out: &Outbound,
    card: &crate::channel_cards::ChannelCard,
) -> Result<(Receipt, bool), PostError> {
    match tx.post_card(out, card).await {
        Ok(r) => Ok((r, true)),
        Err(PostError::Rejected(why)) => {
            tracing::warn!(provider = tx.provider(), reason = %why, "channel card refused; sending text");
            tx.post(out).await.map(|r| (r, false))
        }
        Err(e) => Err(e),
    }
}

/// The card to send for this reply, or None for text (no adapter support, no envelope,
/// the owner's pref is `text`, WhatsApp outside 24 h, or the compiler failed).
async fn card_for(
    db: &DbHandle,
    tx: &dyn ChannelTransport,
    b: &BindingRow,
    text: &str,
) -> Option<crate::channel_cards::ChannelCard> {
    let plan =
        crate::channel_cards::plan_card(db, &b.owner, &b.id, &b.provider, tx.card_support(), text)?;
    crate::channel_cards::build_card(plan).await
}

/// How a re-rendered card was shown.
#[derive(Debug, Clone, PartialEq)]
pub struct CardDelivery {
    pub mode: crate::channel_cards::CardUpdateMode,
    pub receipt: Receipt,
}

/// Show a re-rendered card (press flow, CONTRACT.md §4 steps 4 and 6–7). Edits the
/// posted message when the provider and adapter can; otherwise (WhatsApp, or an adapter
/// without edit) posts the re-render as a follow-up message. The card row keeps its
/// original message id either way and gets the new `$state` and Lang source.
pub async fn deliver_card_update(
    db: &DbHandle,
    tx: &dyn ChannelTransport,
    b: &BindingRow,
    card: &crate::channel_cards::ChannelCard,
    message_id: &str,
) -> Result<CardDelivery, PostError> {
    let mode = crate::channel_cards::update_mode(card.provider, tx.card_support());
    let out = Outbound {
        workspace: b.workspace.clone(),
        channel: b.channel.clone().unwrap_or_default(),
        thread: b.external_thread.clone(),
        text: card.render.text.clone(),
        identity: None,
    };
    let receipt = match mode {
        crate::channel_cards::CardUpdateMode::Edit => {
            tx.update_card(&out, message_id, card).await?
        }
        crate::channel_cards::CardUpdateMode::FollowUp => {
            let follow = crate::channel_cards::ChannelCard {
                follow_up: true,
                ..card.clone()
            };
            post_card_or_text(tx, &out, &follow).await?.0
        }
    };
    if let Ok(conn) = db.connect() {
        let _ = crate::channel_cards::save_render(&conn, &card.card_id, &card.render);
    }
    Ok(CardDelivery { mode, receipt })
}

// ---------------------------------------------------------------- bindings

#[derive(Debug, Clone)]
pub struct BindingRow {
    pub id: String,
    pub owner: String,
    pub thread_id: String,
    pub provider: String,
    pub channel: Option<String>,
    pub workspace: Option<String>,
    pub conversation: String,
    pub external_thread: Option<String>,
    pub last_inbound: Option<String>,
    pub read_only: bool,
    pub bidirectional: bool,
    pub posting_identity: Option<String>,
    pub account: Option<String>,
}

const B_COLS: &str = "id, owner, thread_id, provider, external_channel_id, external_workspace_id, external_conversation_id, external_thread_id, last_inbound_cursor, read_only, bidirectional, posting_identity_id, account_binding_id";

fn b_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<BindingRow> {
    Ok(BindingRow {
        id: r.get(0)?,
        owner: r.get(1)?,
        thread_id: r.get(2)?,
        provider: r.get(3)?,
        channel: r.get(4)?,
        workspace: r.get(5)?,
        conversation: r.get(6)?,
        external_thread: r.get(7)?,
        last_inbound: r.get(8)?,
        read_only: r.get::<_, i64>(9)? != 0,
        bidirectional: r.get::<_, i64>(10)? != 0,
        posting_identity: r.get(11)?,
        account: r.get(12)?,
    })
}

/// Returned by `fetch_since` when the adapter has no replay.
pub const HISTORY_UNSUPPORTED: &str = "history_unsupported";

pub fn binding_by_id(db: &DbHandle, id: &str) -> Option<BindingRow> {
    let conn = db.connect().ok()?;
    conn.query_row(&format!("SELECT {B_COLS} FROM channel_conversation_bindings WHERE id = ?1"), params![id], b_row).ok()
}

/// The binding for an external conversation as one owner's connection sees it.
///
/// Conversation keys are not unique across owners or connections: a Telegram
/// private chat is keyed by the person's user id, so the same person messaging
/// two owners' bots (or two bots of one owner) produces the same key. Lookups
/// for inbound routing and sends must use this, never [`find_binding`].
/// `account: None` matches any of the owner's connections; bindings made
/// before connections were recorded (no account) match any connection.
pub fn find_binding_for(db: &DbHandle, owner: &str, account: Option<&str>, provider: &str, conversation: &str) -> Option<BindingRow> {
    let conn = db.connect().ok()?;
    conn.query_row(
        &format!(
            "SELECT {B_COLS} FROM channel_conversation_bindings
             WHERE owner = ?1 AND provider = ?2 AND external_conversation_id = ?3
               AND (?4 IS NULL OR account_binding_id IS NULL OR account_binding_id = ?4)
             ORDER BY (account_binding_id IS NOT NULL AND account_binding_id = ?4) DESC, created_at LIMIT 1"
        ),
        params![owner, provider, conversation, account],
        b_row,
    )
    .ok()
}

/// The binding for a conversation inside one platform workspace (Discord
/// server, Slack team), for adapter code that has the workspace but no owner
/// in hand. `None` workspace falls back to [`find_binding`].
pub fn find_binding_in_workspace(db: &DbHandle, provider: &str, conversation: &str, workspace: Option<&str>) -> Option<BindingRow> {
    let Some(ws) = workspace else { return find_binding(db, provider, conversation) };
    let conn = db.connect().ok()?;
    conn.query_row(
        &format!("SELECT {B_COLS} FROM channel_conversation_bindings WHERE provider = ?1 AND external_conversation_id = ?2 AND external_workspace_id = ?3 ORDER BY created_at LIMIT 1"),
        params![provider, conversation, ws],
        b_row,
    )
    .ok()
}

/// Unscoped lookup by provider + conversation key. Only for single-tenant
/// legacy paths with no owner in hand (the env-token Slack install); see
/// [`find_binding_for`].
pub fn find_binding(db: &DbHandle, provider: &str, conversation: &str) -> Option<BindingRow> {
    let conn = db.connect().ok()?;
    conn.query_row(
        &format!("SELECT {B_COLS} FROM channel_conversation_bindings WHERE provider = ?1 AND external_conversation_id = ?2 ORDER BY created_at LIMIT 1"),
        params![provider, conversation],
        b_row,
    )
    .ok()
}

pub fn binding_for_thread(db: &DbHandle, owner: &str, thread_id: &str) -> Option<BindingRow> {
    let conn = db.connect().ok()?;
    conn.query_row(
        &format!("SELECT {B_COLS} FROM channel_conversation_bindings WHERE owner = ?1 AND thread_id = ?2 ORDER BY created_at DESC LIMIT 1"),
        params![owner, thread_id],
        b_row,
    )
    .ok()
}

/// Find the binding a message/reaction belongs to inside a channel: the
/// conversation key of any of `message_ids`' roots, or a logged message id.
pub fn find_binding_by_message(db: &DbHandle, provider: &str, channel: &str, message_id: &str) -> Option<BindingRow> {
    let conn = db.connect().ok()?;
    conn.query_row(
        &format!(
            "SELECT {} FROM channel_conversation_bindings b WHERE b.provider = ?1 AND b.external_channel_id = ?2 AND
               (b.external_thread_id = ?3 OR EXISTS (SELECT 1 FROM channel_message_log l WHERE l.binding_id = b.id AND l.remote_id LIKE ?4))
             ORDER BY b.created_at LIMIT 1",
            B_COLS.split(", ").map(|c| format!("b.{c}")).collect::<Vec<_>>().join(", ")
        ),
        params![provider, channel, message_id, format!("%{message_id}%")],
        b_row,
    )
    .ok()
}

pub fn ensure_binding(db: &DbHandle, owner: &str, thread_id: &str, provider: &str, ev: &Inbound) -> rusqlite::Result<BindingRow> {
    ensure_binding_on(db, owner, thread_id, provider, ev, None)
}

/// [`ensure_binding`] for a message that arrived on a known connection: the
/// binding replies through that connection, not the owner's first one of the
/// same platform.
pub fn ensure_binding_on(db: &DbHandle, owner: &str, thread_id: &str, provider: &str, ev: &Inbound, account: Option<&str>) -> rusqlite::Result<BindingRow> {
    let conn = db.connect()?;
    if let Some(b) = find_binding_for(db, owner, account, provider, &ev.conversation) {
        // A binding from before connections were recorded adopts the one the message came in on.
        if let (None, Some(a)) = (&b.account, account) {
            conn.execute("UPDATE channel_conversation_bindings SET account_binding_id = ?1, updated_at = ?2 WHERE id = ?3 AND account_binding_id IS NULL", params![a, now(), b.id])?;
            return binding_by_id(db, &b.id).ok_or(rusqlite::Error::QueryReturnedNoRows);
        }
        return Ok(b);
    }
    let account: Option<String> = match account {
        Some(a) => Some(a.to_string()),
        None => conn
            .query_row("SELECT id FROM provider_account_bindings WHERE owner = ?1 AND vendor = ?2 ORDER BY created_at LIMIT 1", params![owner, provider], |r| r.get(0))
            .optional()?,
    };
    let bid = id("ccb");
    conn.execute(
        "INSERT INTO channel_conversation_bindings (id, owner, thread_id, provider, account_binding_id, external_workspace_id, external_channel_id,
            external_conversation_id, external_thread_id, bidirectional, read_only, sync_state, created_at, updated_at)
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,1,0,'LIVE',?10,?10)",
        params![bid, owner, thread_id, provider, account, ev.workspace, ev.channel, ev.conversation, ev.thread, now()],
    )?;
    binding_by_id(db, &bid).ok_or(rusqlite::Error::QueryReturnedNoRows)
}

fn ts_key(s: &str) -> (u64, u64, String) {
    let (a, b) = s.split_once('.').unwrap_or((s, ""));
    (a.parse().unwrap_or(0), b.parse().unwrap_or(0), s.to_string())
}

/// True when cursor `a` is strictly after `b` (numeric-aware; falls back to text).
pub fn cursor_after(a: &str, b: &str) -> bool {
    match (a.parse::<u128>(), b.parse::<u128>()) {
        (Ok(x), Ok(y)) => x > y,
        _ => ts_key(a) > ts_key(b),
    }
}

// ---------------------------------------------------------------- inbound

#[derive(Debug, Clone, PartialEq)]
pub enum Recorded {
    New,
    /// Already seen (a replay or a Slack retry): nothing was emitted.
    Duplicate,
    /// Our own message coming back; confirmed a pending/unconfirmed post.
    Echo,
}

fn bot_of_thread(db: &DbHandle, thread_id: &str) -> Option<String> {
    db.connect().ok()?.query_row("SELECT bot_id FROM bot_threads WHERE id = ?1", params![thread_id], |r| r.get(0)).ok()
}

/// Record an inbound event once: stable remote id, correlation id, cursor
/// advance, and the `channel.*` ledger event.
pub fn record_inbound(db: &DbHandle, b: &BindingRow, ev: &Inbound) -> Result<Recorded, String> {
    let conn = db.connect().map_err(|e| e.to_string())?;
    if ev.own {
        // Our own post coming back: confirm an unconfirmed outbound with the same text.
        let n = conn
            .execute(
                "UPDATE channel_message_log SET state = 'confirmed', remote_id = ?3, updated_at = ?4
                 WHERE id = (SELECT id FROM channel_message_log WHERE binding_id = ?1 AND direction = 'outbound' AND state IN ('pending','unconfirmed')
                             AND json_extract(detail_json, '$.text') = ?2 ORDER BY created_at LIMIT 1)",
                params![b.id, ev.text.clone().unwrap_or_default(), ev.message_id, now()],
            )
            .map_err(|e| e.to_string())?;
        if n > 0 {
            advance(&conn, &b.id, "last_outbound_cursor", &ev.message_id);
        }
        return Ok(Recorded::Echo);
    }
    let corr = format!("{}:{}", b.provider, ev.remote_id);
    // Files the cloud kept for this message (`channel_attachments`), shown as downloads in the thread.
    let kept_files = crate::channel_attachments::take_kept(&b.provider, &ev.remote_id).unwrap_or_default();
    let inserted = conn
        .execute(
            "INSERT OR IGNORE INTO channel_message_log (id, owner, binding_id, thread_id, direction, kind, remote_id, correlation_id, state, detail_json, created_at, updated_at)
             VALUES (?1,?2,?3,?4,'inbound',?5,?6,?7,'confirmed',?8,?9,?9)",
            params![
                id("cml"),
                b.owner,
                b.id,
                b.thread_id,
                ev.kind.as_str(),
                ev.remote_id,
                corr,
                json!({ "text": ev.text, "user": ev.user, "reaction": ev.reaction, "added": ev.added, "messageId": ev.message_id, "files": kept_files }).to_string(),
                now()
            ],
        )
        .map_err(|e| e.to_string())?;
    if inserted == 0 {
        return Ok(Recorded::Duplicate);
    }
    // Delivery contract (`channel.message.delivery`): `messageId` is the platform id of
    // our outbound post, `state` the outbound log state it moved to (confirmed|failed),
    // `delivery` the raw platform status (sent|delivered|read|failed).
    let delivery_state = (ev.kind == InboundKind::Delivery).then(|| if ev.text.as_deref() == Some("failed") { "failed" } else { "confirmed" });
    if let Some(to) = delivery_state {
        let status = ev.text.clone().unwrap_or_default();
        let _ = conn.execute(
            "UPDATE channel_message_log SET state = ?1, updated_at = ?2, detail_json = json_set(detail_json, '$.delivery', ?3)
             WHERE binding_id = ?4 AND direction = 'outbound' AND remote_id = ?5",
            params![to, now(), status, b.id, ev.message_id],
        );
    }
    if ev.kind == InboundKind::Message {
        if let Some(c) = &ev.cursor {
            if b.last_inbound.as_deref().map_or(true, |l| cursor_after(c, l)) {
                advance(&conn, &b.id, "last_inbound_cursor", c);
            }
        }
    }
    // Provenance: who sent it. The owner's own handle is `owner`, a person the twin knows is
    // `contact`, anyone else is a `stranger`. The scanner flags and down-ranks; the floor drops.
    if ev.kind == InboundKind::Message {
        if let Some(text) = ev.text.as_deref().filter(|t| !t.is_empty()) {
            let who = ev.user.as_deref().unwrap_or("");
            let trust = crate::netops::provenance::sender_trust(&conn, &b.owner, who);
            let before = crate::netops::provenance::trust_floor(&conn, &b.thread_id);
            let label = crate::netops::provenance::label(&conn, &b.thread_id, trust, &b.provider, who, text);
            if label.trust.tainted() && !before.is_some_and(|f| f.tainted()) {
                crate::thread_routes::enforce_envelope_bg(db, &b.thread_id);
            }
        }
    }
    if let Some(bot) = bot_of_thread(db, &b.thread_id) {
        led(
            db,
            &bot,
            &b.thread_id,
            None,
            ev.kind.event_type(),
            ("user", ev.user.as_deref().unwrap_or("unknown")),
            {
                let mut p = json!({
                    "provider": b.provider, "bindingId": b.id, "conversation": b.conversation, "remoteId": ev.remote_id,
                    "messageId": ev.message_id, "correlationId": corr, "text": ev.text, "reaction": ev.reaction, "added": ev.added,
                });
                if let Some(to) = delivery_state {
                    p["state"] = json!(to);
                    p["delivery"] = json!(ev.text);
                }
                if !kept_files.is_empty() {
                    p["files"] = json!(kept_files);
                }
                p
            },
            Some(format!("chan:{}:in:{}", b.id, ev.remote_id)),
        );
    }
    Ok(Recorded::New)
}

fn advance(conn: &rusqlite::Connection, binding: &str, col: &str, value: &str) {
    let _ = conn.execute(&format!("UPDATE channel_conversation_bindings SET {col} = ?1, updated_at = ?2 WHERE id = ?3"), params![value, now(), binding]);
}

/// Reconnect: pull everything after `lastInboundCursor` and record it. Replays
/// of what we already have are no-ops. Returns the number of new events.
pub async fn resume(db: &DbHandle, tx: &dyn ChannelTransport, b: &BindingRow) -> Result<usize, String> {
    if !tx.capabilities().history {
        return Err(HISTORY_UNSUPPORTED.into());
    }
    let fresh = binding_by_id(db, &b.id).unwrap_or_else(|| b.clone());
    let mut events = tx.fetch_since(fresh.channel.as_deref().unwrap_or_default(), fresh.external_thread.as_deref(), fresh.last_inbound.as_deref()).await?;
    events.sort_by(|a, b| match (&a.cursor, &b.cursor) {
        (Some(x), Some(y)) if cursor_after(x, y) => std::cmp::Ordering::Greater,
        (Some(x), Some(y)) if cursor_after(y, x) => std::cmp::Ordering::Less,
        _ => std::cmp::Ordering::Equal,
    });
    let mut n = 0;
    for ev in events {
        let cur = binding_by_id(db, &b.id).unwrap_or_else(|| b.clone());
        if record_inbound(db, &cur, &ev)? == Recorded::New {
            n += 1;
        }
    }
    Ok(n)
}

/// Check a binding's `unconfirmed` posts against the platform's history: our
/// own messages found there confirm the matching post (same text). Only our
/// own messages are taken; missed user messages are left to normal ingress, so
/// nothing here starts or skips a bot turn. Returns how many posts it confirmed.
pub async fn reconcile_binding(db: &DbHandle, tx: &dyn ChannelTransport, b: &BindingRow) -> Result<usize, String> {
    if !tx.capabilities().history {
        return Err(HISTORY_UNSUPPORTED.into());
    }
    let count = |db: &DbHandle| -> i64 {
        db.connect()
            .ok()
            .and_then(|c| c.query_row("SELECT COUNT(*) FROM channel_message_log WHERE binding_id = ?1 AND direction = 'outbound' AND state = 'unconfirmed'", params![b.id], |r| r.get(0)).ok())
            .unwrap_or(0)
    };
    let before = count(db);
    if before == 0 {
        return Ok(0);
    }
    let events = tx.fetch_since(b.channel.as_deref().unwrap_or_default(), b.external_thread.as_deref(), None).await?;
    for ev in events.into_iter().filter(|e| e.own && e.kind == InboundKind::Message) {
        record_inbound(db, b, &ev)?;
    }
    Ok((before - count(db)).max(0) as usize)
}

// ---------------------------------------------------------------- outbound

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SendReq {
    pub text: String,
    pub posting_identity_id: Option<String>,
    pub correlation_id: Option<String>,
    pub consequential: Option<bool>,
    pub allternit_approval_id: Option<String>,
    /// Files to send with the message, already decoded and size-checked (`channel_files::parse`).
    #[serde(skip)]
    pub files: Vec<crate::channel_files::ChannelFile>,
    /// The agent session whose turn asked for this send (a `phone_text` tool call).
    /// A held send's `approval.requested` names it so the cloud can tie the approval
    /// to that turn's Platform API response. Never from the HTTP body.
    #[serde(skip)]
    pub calling_session: Option<String>,
    /// The automation effect a person approved on its review screen (`flow::effects` claimed it).
    /// It stands in for the hold below and for nothing else: a deny rule, a block, a draft-only
    /// bot and the platform's own refusals still count. Never from the HTTP body.
    #[serde(skip)]
    pub approved_effect: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum SendOutcome {
    Sent { remote_id: String, relayed: bool, correlation_id: String },
    /// Delivery uncertain: shown as Pending/Unconfirmed, not re-posted.
    Unconfirmed { correlation_id: String },
    ApprovalRequired { approval_id: String },
    Denied(String),
    ReadOnly,
    NoBinding,
    Rejected(String),
    /// Throttled by the platform; nothing was posted. Retrying with the same
    /// correlation id after `retry_after_secs` is safe.
    RateLimited { retry_after_secs: Option<u64>, correlation_id: String },
    /// Same correlation id as an earlier send; that send's state.
    Replay { state: String, remote_id: Option<String> },
}

/// Every id the other party is known by on this binding (for per-person autonomy).
fn binding_persons(b: &BindingRow) -> Vec<String> {
    let mut v: Vec<String> = [b.external_thread.clone(), b.channel.clone(), Some(b.conversation.clone())].into_iter().flatten().filter(|s| !s.is_empty()).collect();
    if let Some(last) = b.conversation.rsplit(':').next().filter(|s| !s.is_empty()) {
        v.push(last.to_string());
    }
    v
}

/// `Some("deny" | "ask")` for this bot's `channel.send` rule on the provider.
fn send_policy(db: &DbHandle, bot_id: &str, provider: &str) -> Option<String> {
    let rules = crate::channel_tools::channel_rules(db, bot_id, provider)?;
    let mut ask = false;
    for r in rules.as_array()? {
        let perm = r["permission"].as_str().unwrap_or_default();
        if perm == "channel.send" || perm == format!("{provider}.send") {
            match r["action"].as_str() {
                Some("deny") => return Some("deny".into()),
                Some("ask") => ask = true,
                _ => {}
            }
        }
    }
    ask.then(|| "ask".to_string())
}

/// Every outbound attempt that does not post is still on the record: one
/// `channel_message_log` row in `state` and one `channel.message.sent` event whose
/// `delivery` tells the transcript it did not go out (never a silent drop).
#[allow(clippy::too_many_arguments)]
fn log_unposted(conn: &rusqlite::Connection, db: &DbHandle, owner: &str, b: &BindingRow, bot_id: &str, thread_id: &str, corr: &str, text: &str, state: &str, delivery: &str, reason: &str) {
    let _ = conn.execute(
        "INSERT OR REPLACE INTO channel_message_log (id, owner, binding_id, thread_id, direction, kind, remote_id, correlation_id, state, detail_json, created_at, updated_at)
         VALUES (?1,?2,?3,?4,'outbound','message',NULL,?5,?6,?7,?8,?8)",
        params![id("cml"), owner, b.id, thread_id, corr, state, json!({ "text": text, "reason": reason }).to_string(), now()],
    );
    led(
        db,
        bot_id,
        thread_id,
        None,
        "channel.message.sent",
        ("bot", bot_id),
        json!({ "provider": b.provider, "bindingId": b.id, "correlationId": corr, "text": text, "state": state, "delivery": delivery, "reason": reason }),
        Some(format!("chan:{}:{state}:{corr}", b.id)),
    );
}

pub async fn send(db: &DbHandle, tx: &dyn ChannelTransport, owner: &str, thread_id: &str, req: &SendReq) -> Result<SendOutcome, String> {
    let (bot_id, generation, session_id): (String, i64, String) = {
        let conn = db.connect().map_err(|e| e.to_string())?;
        let Some(bot) = conn
            .query_row("SELECT bot_id FROM bot_threads WHERE id = ?1 AND user_id = ?2", params![thread_id, owner], |r| r.get::<_, String>(0))
            .optional()
            .map_err(|e| e.to_string())?
        else {
            return Err("thread not found".into());
        };
        let (g, sid) = conn
            .query_row("SELECT generation, session_id FROM bot_thread_sessions WHERE thread_id = ?1 ORDER BY generation DESC LIMIT 1", params![thread_id], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap_or((1, String::new()));
        (bot, g, sid)
    };
    let Some(b) = binding_for_thread(db, owner, thread_id).filter(|b| b.provider == tx.provider()) else { return Ok(SendOutcome::NoBinding) };
    if b.read_only || !b.bidirectional {
        return Ok(SendOutcome::ReadOnly);
    }
    // Channels can't draw interactive cards: ```openui fences go out as text.
    let converted = crate::openui_text::to_plain_text(req.text.trim());
    let text = converted.as_str();
    if text.is_empty() {
        return Err("text is required".into());
    }
    let corr = req.correlation_id.clone().unwrap_or_else(|| id("out"));
    let conn = db.connect().map_err(|e| e.to_string())?;
    // Replay of an earlier send: report it, never post twice.
    let prior: Option<(String, Option<String>)> = conn
        .query_row("SELECT state, remote_id FROM channel_message_log WHERE binding_id = ?1 AND direction = 'outbound' AND correlation_id = ?2", params![b.id, corr], |r| Ok((r.get(0)?, r.get(1)?)))
        .optional()
        .map_err(|e| e.to_string())?;
    if let Some((state, remote_id)) = prior {
        // Held or refused sends are re-evaluated (policy may have changed, approval may have landed).
        if !matches!(state.as_str(), "awaiting_approval" | "denied" | "drafted" | "rate_limited") {
            return Ok(SendOutcome::Replay { state, remote_id });
        }
    }

    // Policy, then Allternit approval for consequential posts.
    let policy = send_policy(db, &bot_id, &b.provider);
    if policy.as_deref() == Some("deny") {
        let why = format!("this bot may not post to {} (channel policy)", b.provider);
        log_unposted(&conn, db, owner, &b, &bot_id, thread_id, &corr, text, "denied", "failed", &why);
        return Ok(SendOutcome::Denied(why));
    }
    // Autonomy: the owner's level for this bot x channel x person (draft / ask / tell / limits).
    let act = crate::autonomy::Action { owner, bot_id: &bot_id, channel: &b.provider, persons: binding_persons(&b), action: "message", amount_cents: 0 };
    let aut = crate::autonomy::evaluate_ctx(db, &act, false, &crate::autonomy::Ctx { thread_id: Some(thread_id), text, destination: "" });
    if let Some(crate::autonomy::Eval { verdict: crate::autonomy::Verdict::Block { reason }, .. }) = &aut {
        log_unposted(&conn, db, owner, &b, &bot_id, thread_id, &corr, text, "denied", "failed", reason);
        crate::autonomy::record(db, &act, aut.as_ref().map(|e| e.level.as_str()).unwrap_or("default"), "blocked", reason);
        return Ok(SendOutcome::Denied(reason.clone()));
    }
    if let Some(crate::autonomy::Eval { verdict: crate::autonomy::Verdict::Draft { reason }, .. }) = &aut {
        log_unposted(&conn, db, owner, &b, &bot_id, thread_id, &corr, text, "drafted", "pending", reason);
        crate::autonomy::finish(db, &act, aut.as_ref(), "drafted", &corr, text, reason, Some(thread_id), json!({ "correlationId": corr, "text": text }));
        return Ok(SendOutcome::Denied(format!("{reason} It's saved in the owner's Inbox.")));
    }
    let aut_hold = aut.as_ref().and_then(|e| match &e.verdict {
        crate::autonomy::Verdict::Hold { reason } => Some(reason.clone()),
        _ => None,
    });
    let needs_approval = req.approved_effect.is_none() && (policy.as_deref() == Some("ask") || req.consequential.unwrap_or(false) || aut_hold.is_some());
    let mut consume: Option<String> = None;
    if needs_approval {
        let ok = match &req.allternit_approval_id {
            Some(a) => conn
                .query_row(
                    "SELECT COUNT(*) FROM gateway_approvals WHERE id = ?1 AND owner = ?2 AND thread_id = ?3 AND authority = 'allternit' AND state = 'approved' AND consumed = 0",
                    params![a, owner, thread_id],
                    |r| r.get::<_, i64>(0),
                )
                .map_err(|e| e.to_string())?
                > 0,
            None => false,
        };
        // A live one-task grant stands in for the consumed-once approval row, but only when
        // autonomy itself isn't holding (a guard such as the taint floor or PII still asks).
        // Posting files also needs `upload`.
        let granted = !ok
            && aut_hold.is_none()
            && crate::task_grants::live_grant_for(db, owner, &bot_id, thread_id, "send").is_some()
            && (req.files.is_empty() || crate::task_grants::live_grant_for(db, owner, &bot_id, thread_id, "upload").is_some());
        let ok = ok || granted;
        if !ok {
            let pending: Option<String> = conn
                .query_row(
                    "SELECT id FROM gateway_approvals WHERE owner = ?1 AND thread_id = ?2 AND authority = 'allternit' AND state = 'pending' AND correlation_id = ?3",
                    params![owner, thread_id, corr],
                    |r| r.get(0),
                )
                .optional()
                .map_err(|e| e.to_string())?;
            let aid = match pending {
                Some(a) => a,
                None => {
                    let cx = Cx { owner: owner.into(), thread_id: thread_id.into(), bot_id: bot_id.clone(), generation, session_id, exec: json!({ "vendor": b.provider }) };
                    let made = create_approval(db, &cx, "allternit", &format!("post to {}", b.provider), None, {
                        let mut d = json!({ "text": text, "channel": b.channel, "provenance": crate::netops::provenance::latest_tainted(&conn, thread_id) });
                        if let Some(sid) = req.calling_session.as_deref().filter(|s| !s.is_empty()) {
                            d["callingSession"] = json!(sid);
                        }
                        d
                    }, Some(&corr)).map_err(|e| e.message)?;
                    if let Some(why) = &aut_hold {
                        crate::autonomy::finish(db, &act, aut.as_ref(), "held", &corr, text, why, Some(thread_id), json!({ "correlationId": corr, "approvalId": made, "text": text }));
                    }
                    made
                }
            };
            log_unposted(&conn, db, owner, &b, &bot_id, thread_id, &corr, text, "awaiting_approval", "pending", &format!("waiting for approval {aid}"));
            return Ok(SendOutcome::ApprovalRequired { approval_id: aid });
        }
        consume = req.allternit_approval_id.clone();
    }

    let identity = tx.identity(req.posting_identity_id.as_deref().or(b.posting_identity.as_deref()));
    // An answer card goes out as the provider's own card when the adapter, the owner's
    // card pref and the compiler allow; otherwise as text. Compiled before the pending
    // row so a slow compiler never leaves a send looking interrupted.
    let card = if req.files.is_empty() { card_for(db, tx, &b, req.text.trim()).await } else { None };
    conn.execute(
        "INSERT OR REPLACE INTO channel_message_log (id, owner, binding_id, thread_id, direction, kind, remote_id, correlation_id, state, detail_json, created_at, updated_at)
         VALUES (?1,?2,?3,?4,'outbound','message',NULL,?5,'pending',?6,?7,?7)",
        params![id("cml"), owner, b.id, thread_id, corr, json!({ "text": text, "identity": identity.id, "attachments": crate::channel_files::names(&req.files) }).to_string(), now()],
    )
    .map_err(|e| e.to_string())?;
    let out = Outbound { workspace: b.workspace.clone(), channel: b.channel.clone().unwrap_or_default(), thread: b.external_thread.clone(), text: text.to_string(), identity: identity.id.clone() };
    let mut carded = false;
    let result = match &card {
        Some(c) => post_card_or_text(tx, &out, c).await.map(|(r, posted)| {
            carded = posted;
            r
        }),
        None if req.files.is_empty() => tx.post(&out).await,
        None => tx.post_files(&out, &req.files).await,
    };
    let card = card.filter(|_| carded);
    // Kept before `set` borrows the connection: nothing non-Send may live across this await.
    let kept = if result.is_ok() { crate::channel_attachments::sent_entries_prod(&req.files).await } else { vec![] };
    let set = |state: &str, remote: Option<&str>| {
        let _ = conn.execute(
            "UPDATE channel_message_log SET state = ?1, remote_id = COALESCE(?2, remote_id), updated_at = ?3 WHERE binding_id = ?4 AND direction = 'outbound' AND correlation_id = ?5",
            params![state, remote, now(), b.id, corr],
        );
    };
    match result {
        Ok(r) => {
            set("confirmed", Some(&r.remote_id));
            advance(&conn, &b.id, "last_outbound_cursor", &r.remote_id);
            if let Some(c) = &card {
                if let Err(e) = crate::channel_cards::insert_card(&conn, &b.id, &b.conversation, Some(&r.remote_id), c) {
                    tracing::warn!(card_id = %c.card_id, error = %e, "channel card posted but not stored");
                }
            }
            crate::autonomy::finish(db, &act, aut.as_ref(), "sent", &corr, text, "", Some(thread_id), json!({ "correlationId": corr, "remoteId": r.remote_id }));
            if let Some(a) = consume {
                let _ = conn.execute("UPDATE gateway_approvals SET consumed = 1 WHERE id = ?1", params![a]);
            }
            led(
                db,
                &bot_id,
                thread_id,
                None,
                "channel.message.sent",
                ("bot", &bot_id),
                json!({ "provider": b.provider, "bindingId": b.id, "remoteId": r.remote_id, "correlationId": corr, "text": text, "state": "confirmed", "delivery": "sent", "relayed": r.relayed, "postingIdentityId": identity.id, "attachments": crate::channel_files::names(&req.files), "files": kept, "cardId": card.as_ref().map(|c| c.card_id.as_str()) }),
                Some(format!("chan:{}:out:{corr}", b.id)),
            );
            Ok(SendOutcome::Sent { remote_id: r.remote_id, relayed: r.relayed, correlation_id: corr })
        }
        Err(PostError::Rejected(why)) => {
            set("failed", None);
            led(
                db,
                &bot_id,
                thread_id,
                None,
                "channel.message.sent",
                ("bot", &bot_id),
                json!({ "provider": b.provider, "bindingId": b.id, "correlationId": corr, "text": text, "state": "failed", "delivery": "failed", "reason": why }),
                Some(format!("chan:{}:failed:{corr}", b.id)),
            );
            Ok(SendOutcome::Rejected(why))
        }
        Err(PostError::RateLimited { retry_after_secs, detail }) => {
            set("rate_limited", None);
            led(
                db,
                &bot_id,
                thread_id,
                None,
                "channel.message.sent",
                ("bot", &bot_id),
                json!({ "provider": b.provider, "bindingId": b.id, "correlationId": corr, "text": text, "state": "rate_limited", "delivery": "failed", "reason": detail, "retryAfterSecs": retry_after_secs }),
                Some(format!("chan:{}:rate_limited:{corr}", b.id)),
            );
            Ok(SendOutcome::RateLimited { retry_after_secs, correlation_id: corr })
        }
        Err(PostError::Uncertain(why)) => {
            set("unconfirmed", None);
            crate::autonomy::record(db, &act, aut.as_ref().map(|e| e.level.as_str()).unwrap_or("default"), "sent", "delivery unconfirmed");
            led(
                db,
                &bot_id,
                thread_id,
                None,
                "channel.message.pending",
                ("bot", &bot_id),
                json!({ "provider": b.provider, "bindingId": b.id, "correlationId": corr, "text": text, "state": "unconfirmed", "reason": why }),
                Some(format!("chan:{}:pending:{corr}", b.id)),
            );
            Ok(SendOutcome::Unconfirmed { correlation_id: corr })
        }
    }
}

/// Restart recovery for outbound posts. A row still `pending` was recorded
/// before its post call and the process died before the outcome came back:
/// the message may or may not exist on the platform. Each becomes
/// `unconfirmed` (shown as Pending, never re-posted blindly; an echo or a
/// delivery receipt can still confirm it) with a `channel.message.pending`
/// event, so the thread says so instead of waiting forever. Call once at
/// startup, before anything sends. Returns how many were moved.
pub fn recover_interrupted_sends(db: &DbHandle) -> usize {
    let Ok(conn) = db.connect() else { return 0 };
    let rows: Vec<(String, String, String, Option<String>, String, String)> = conn
        .prepare(
            "SELECT l.id, l.binding_id, l.thread_id, l.correlation_id, l.detail_json, b.provider
             FROM channel_message_log l JOIN channel_conversation_bindings b ON b.id = l.binding_id
             WHERE l.direction = 'outbound' AND l.state = 'pending'",
        )
        .and_then(|mut q| q.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?)))?.collect())
        .unwrap_or_default();
    let mut moved = 0;
    for (row, binding, thread, corr, detail, provider) in rows {
        let n = conn
            .execute("UPDATE channel_message_log SET state = 'unconfirmed', updated_at = ?2 WHERE id = ?1 AND state = 'pending'", params![row, now()])
            .unwrap_or(0);
        if n == 0 {
            continue;
        }
        moved += 1;
        let corr = corr.unwrap_or_default();
        if let Some(bot) = bot_of_thread(db, &thread) {
            let text = serde_json::from_str::<Value>(&detail).ok().and_then(|d| d["text"].as_str().map(str::to_string));
            led(
                db,
                &bot,
                &thread,
                None,
                "channel.message.pending",
                ("bot", &bot),
                json!({ "provider": provider, "bindingId": binding, "correlationId": corr, "text": text, "state": "unconfirmed", "reason": "interrupted by a restart; it may not have been delivered" }),
                Some(format!("chan:{binding}:pending:{corr}")),
            );
        }
    }
    moved
}

/// One outbound post's delivery state, as recorded. `state` is one of
/// pending | confirmed | unconfirmed | failed | rate_limited |
/// awaiting_approval | denied | drafted. `confirmed` means the platform
/// accepted the post; `delivery` carries a receipt (delivered/read) only when
/// the platform sent one (see [`Capabilities::delivery_receipts`]).
pub fn delivery_status(db: &DbHandle, owner: &str, thread_id: &str, correlation_id: &str) -> Option<Value> {
    let conn = db.connect().ok()?;
    let (state, remote_id, detail, updated_at, provider): (String, Option<String>, String, String, String) = conn
        .query_row(
            "SELECT l.state, l.remote_id, l.detail_json, l.updated_at, b.provider
             FROM channel_message_log l JOIN channel_conversation_bindings b ON b.id = l.binding_id
             WHERE l.owner = ?1 AND l.thread_id = ?2 AND l.direction = 'outbound' AND l.correlation_id = ?3",
            params![owner, thread_id, correlation_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
        )
        .optional()
        .ok()??;
    let d: Value = serde_json::from_str(&detail).unwrap_or(Value::Null);
    Some(json!({
        "correlationId": correlation_id, "provider": provider, "state": state, "remoteId": remote_id,
        "delivery": d.get("delivery").cloned().unwrap_or(Value::Null), "reason": d.get("reason").cloned().unwrap_or(Value::Null), "updatedAt": updated_at,
    }))
}

// ---------------------------------------------------------------- HTTP

pub fn channel_gateway_router() -> Router<Arc<AppState>> {
    Router::new()
        .route("/gateway/threads/:thread_id/channel-send", post(channel_send_h).layer(axum::extract::DefaultBodyLimit::max(crate::channel_files::MAX_REQUEST_BYTES)))
        .route("/gateway/threads/:thread_id/channel", get(channel_info_h))
        .route("/gateway/threads/:thread_id/channel-messages/:correlation_id", get(channel_message_h))
        .route("/gateway/channel-accounts/:id/telegram-webhook", post(telegram_webhook_h))
        .route("/gateway/channel-accounts/telegram", post(telegram_connect_h))
        .route("/gateway/channel-accounts/telegram/managed/available", get(telegram_managed_available_h))
        .route("/gateway/channel-accounts/:id/conversations", get(conversations_h))
        .route("/gateway/bots/:bot_id/channels", get(bot_channels_h))
        .route("/gateway/bots/:bot_id/channels/:account_id", put(set_bot_channel_h))
}

/// The managed onboarding token delivery. Merged on the PUBLIC router (not
/// behind the Clerk middleware): cloud-api reaches it through the runtime
/// relay, and the handler authenticates the cloud's data-plane JWT itself —
/// nothing else (no Clerk session, no device token) can present one.
pub fn telegram_managed_public_router() -> Router<Arc<AppState>> {
    telegram_managed_public_router_with(crate::relay_auth::process_secret())
}

/// The delivery must carry cloud-api's relay signature ([`RelayedAuth`], keyed
/// with the device token) as well as its data-plane JWT, and both must name
/// the same owner.
pub fn telegram_managed_public_router_with(secret: Arc<dyn crate::relay_auth::RelaySecret>) -> Router<Arc<AppState>> {
    Router::new()
        .route("/api/v1/gateway/channel-accounts/telegram/managed", post(telegram_managed_connect_h))
        .layer(crate::relay_auth::secret_layer(secret))
}

// ---------------------------------------------------------------- messaging connectors

/// Platforms connected once and switched on per bot (Slack uses the Allternit Slack app).
const MESSAGING: [&str; 6] = ["slack", "telegram", "discord", "whatsapp", "teams", "whatsapp-personal"];

fn api_err(status: StatusCode, msg: impl Into<String>) -> Response {
    (status, Json(json!({ "error": msg.into() }))).into_response()
}

fn owns_bot(conn: &rusqlite::Connection, owner: &str, bot: &str) -> bool {
    conn.query_row("SELECT 1 FROM agents WHERE id = ?1 AND user_id = ?2", params![bot, owner], |_| Ok(())).is_ok()
}

/// A connection still restricted to one bot (set up before sharing) becomes
/// that bot's membership, so switching others on never drops it.
fn adopt_restricted(conn: &rusqlite::Connection, owner: &str, account: &str) -> rusqlite::Result<()> {
    let restricted: Option<String> = conn
        .query_row("SELECT restricted_bot_id FROM provider_account_bindings WHERE id = ?1 AND owner = ?2", params![account, owner], |r| r.get(0))
        .optional()?
        .flatten();
    if let Some(bot) = restricted.filter(|b| !b.is_empty()) {
        let n: i64 = conn.query_row("SELECT COUNT(*) FROM channel_account_bots WHERE account_id = ?1", params![account], |r| r.get(0))?;
        if n == 0 {
            conn.execute("INSERT OR IGNORE INTO channel_account_bots (account_id, bot_id, owner, is_default) VALUES (?1, ?2, ?3, 1)", params![account, bot, owner])?;
        }
        conn.execute("UPDATE provider_account_bindings SET restricted_bot_id = NULL, updated_at = ?3 WHERE id = ?1 AND owner = ?2", params![account, owner, now()])?;
    }
    Ok(())
}

/// The owner's messaging connections, each with whether `bot` answers on it.
fn bot_channels(conn: &rusqlite::Connection, owner: &str, bot: &str) -> rusqlite::Result<Vec<Value>> {
    let mut q = conn.prepare(
        "SELECT p.id, p.vendor, p.display_name, p.external_account_id, p.state, p.restricted_bot_id,
                (SELECT is_default FROM channel_account_bots m WHERE m.account_id = p.id AND m.bot_id = ?2),
                (SELECT COUNT(*) FROM channel_account_bots m WHERE m.account_id = p.id),
                (SELECT COALESCE(NULLIF(a.name, ''), a.id) FROM channel_account_bots m JOIN agents a ON a.id = m.bot_id WHERE m.account_id = p.id AND m.is_default = 1 LIMIT 1)
         FROM provider_account_bindings p
         WHERE p.owner = ?1 AND p.auth_type = 'channel_oauth' AND p.vendor IN ('slack', 'telegram', 'discord', 'whatsapp', 'teams')
         ORDER BY p.created_at",
    )?;
    let rows = q.query_map(params![owner, bot], |r| {
        let restricted: Option<String> = r.get(5)?;
        let mine: Option<i64> = r.get(6)?;
        let members: i64 = r.get(7)?;
        let legacy = members == 0 && restricted.as_deref() == Some(bot);
        Ok(json!({
            "accountId": r.get::<_, String>(0)?,
            "provider": r.get::<_, String>(1)?,
            "displayName": r.get::<_, Option<String>>(2)?,
            "handle": r.get::<_, Option<String>>(3)?,
            "state": r.get::<_, String>(4)?,
            "enabled": mine.is_some() || legacy,
            "isDefault": mine == Some(1) || legacy,
            "botCount": if legacy { 1 } else { members },
            "defaultBotName": r.get::<_, Option<String>>(8)?,
        }))
    })?;
    rows.collect()
}

async fn bot_channels_h(State(state): State<Arc<AppState>>, Extension(user): Extension<AuthUser>, Path(bot_id): Path<String>) -> Response {
    let Ok(conn) = state.db.connect() else { return api_err(StatusCode::SERVICE_UNAVAILABLE, "database unavailable") };
    if !owns_bot(&conn, &user.user_id, &bot_id) {
        return api_err(StatusCode::NOT_FOUND, "bot not found");
    }
    match bot_channels(&conn, &user.user_id, &bot_id) {
        Ok(channels) => Json(json!({ "channels": channels })).into_response(),
        Err(e) => api_err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct BotChannelBody {
    enabled: bool,
    is_default: Option<bool>,
}

/// Switch a messaging connection on or off for one bot. The first bot switched
/// on is the default (it answers new conversations); switching the default off
/// hands that role to the next bot.
async fn set_bot_channel_h(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    Path((bot_id, account_id)): Path<(String, String)>,
    Json(b): Json<BotChannelBody>,
) -> Response {
    let Ok(conn) = state.db.connect() else { return api_err(StatusCode::SERVICE_UNAVAILABLE, "database unavailable") };
    match set_bot_channel(&conn, &user.user_id, &bot_id, &account_id, b.enabled, b.is_default == Some(true)) {
        Ok(channels) => Json(json!({ "channels": channels })).into_response(),
        Err((status, msg)) => api_err(status, msg),
    }
}

pub(crate) fn set_bot_channel(conn: &rusqlite::Connection, owner: &str, bot_id: &str, account_id: &str, enabled: bool, make_default: bool) -> Result<Vec<Value>, (StatusCode, String)> {
    if !owns_bot(conn, owner, bot_id) {
        return Err((StatusCode::NOT_FOUND, "bot not found".into()));
    }
    let vendor: Option<String> = conn
        .query_row("SELECT vendor FROM provider_account_bindings WHERE id = ?1 AND owner = ?2 AND auth_type = 'channel_oauth'", params![account_id, owner], |r| r.get(0))
        .optional()
        .ok()
        .flatten();
    if !vendor.as_deref().is_some_and(|v| MESSAGING.contains(&v)) {
        return Err((StatusCode::NOT_FOUND, "messaging connection not found".into()));
    }
    let internal = |e: rusqlite::Error| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string());
    adopt_restricted(conn, owner, account_id).map_err(internal)?;
    if enabled {
        conn.execute("INSERT OR IGNORE INTO channel_account_bots (account_id, bot_id, owner, is_default, created_at) VALUES (?1, ?2, ?3, 0, ?4)", params![account_id, bot_id, owner, now()]).map_err(internal)?;
    } else {
        conn.execute("DELETE FROM channel_account_bots WHERE account_id = ?1 AND bot_id = ?2", params![account_id, bot_id]).map_err(internal)?;
    }
    let has_default: i64 = conn.query_row("SELECT COUNT(*) FROM channel_account_bots WHERE account_id = ?1 AND is_default = 1", params![account_id], |r| r.get(0)).map_err(internal)?;
    if enabled && make_default {
        conn.execute("UPDATE channel_account_bots SET is_default = (bot_id = ?2) WHERE account_id = ?1", params![account_id, bot_id]).map_err(internal)?;
    } else if has_default == 0 {
        conn.execute(
            "UPDATE channel_account_bots SET is_default = 1 WHERE rowid = (SELECT rowid FROM channel_account_bots WHERE account_id = ?1 ORDER BY created_at, bot_id LIMIT 1)",
            params![account_id],
        )
        .map_err(internal)?;
    }
    bot_channels(conn, owner, bot_id).map_err(internal)
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TelegramConnectBody {
    pub(crate) bot_token: String,
    pub(crate) display_name: Option<String>,
}

/// Customize → Connectors → Telegram: the bot token is all a person enters.
/// Telegram confirms the token (getMe gives the bot's @username), the webhook
/// secret is generated, and the connection is CONNECTED. Connecting the same
/// Telegram bot again replaces its token instead of adding a second connection.
async fn telegram_connect_h(State(state): State<Arc<AppState>>, Extension(user): Extension<AuthUser>, Json(b): Json<TelegramConnectBody>) -> Response {
    telegram_connect(&state, &user.user_id, b, &crate::channel_transports::ReqwestSend).await
}

pub(crate) async fn telegram_connect(state: &Arc<AppState>, owner: &str, b: TelegramConnectBody, http: &dyn crate::channel_transports::HttpSend) -> Response {
    match telegram_connect_account(state, owner, &b.bot_token, b.display_name, http).await {
        Ok(account) => Json(json!({ "account": account })).into_response(),
        Err(response) => response,
    }
}

/// The account upsert behind both the paste-a-token form and the managed
/// onboarding delivery: validate the token with Telegram, seal it, and insert
/// or replace the owner's telegram connection. Returns the account JSON (or
/// the error response to hand back unchanged).
pub(crate) async fn telegram_connect_account(
    state: &Arc<AppState>,
    owner: &str,
    bot_token: &str,
    display_name: Option<String>,
    http: &dyn crate::channel_transports::HttpSend,
) -> Result<Value, Response> {
    let token = bot_token.trim().to_string();
    if token.is_empty() || token.contains('/') || token.chars().any(char::is_whitespace) {
        return Err(api_err(StatusCode::BAD_REQUEST, "Paste the bot token from @BotFather (it looks like 123456:ABC-DEF…)."));
    }
    let me = match http.get_json(&format!("https://api.telegram.org/bot{token}/getMe")).await {
        Ok(r) if r.status == 200 && r.body["ok"].as_bool() == Some(true) => r.body["result"].clone(),
        Ok(_) => return Err(api_err(StatusCode::BAD_REQUEST, "Telegram didn't accept that token. Copy it again from @BotFather.")),
        Err(e) => return Err(api_err(StatusCode::BAD_GATEWAY, format!("Couldn't reach Telegram: {e}"))),
    };
    let username = me["username"].as_str().unwrap_or_default().to_string();
    let name = display_name.map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).or_else(|| me["first_name"].as_str().map(str::to_string)).unwrap_or_else(|| format!("@{username}"));
    let Ok(conn) = state.db.connect() else { return Err(api_err(StatusCode::SERVICE_UNAVAILABLE, "database unavailable")) };
    let existing: Option<(String, String)> = conn
        .query_row(
            "SELECT id, secret_ref FROM provider_account_bindings WHERE owner = ?1 AND vendor = 'telegram' AND auth_type = 'channel_oauth' AND external_account_id = ?2 ORDER BY created_at LIMIT 1",
            params![owner, username],
            |r| Ok((r.get(0)?, r.get::<_, Option<String>>(1)?.unwrap_or_default())),
        )
        .optional()
        .ok()
        .flatten();
    // Keep the webhook secret across a token change, so the address Telegram already calls keeps working.
    let prior_secret = existing.as_ref().map(|(_, sealed)| crate::channel_transports::pick(&crate::token_crypto::open(sealed), "webhookSecret")).filter(|s| !s.is_empty());
    let webhook_secret = prior_secret.unwrap_or_else(|| uuid::Uuid::new_v4().simple().to_string());
    let keys = json!({ "botToken": token, "botUsername": username, "webhookSecret": webhook_secret }).to_string();
    let Some(sealed) = crate::agent_gateway_routes::seal_strict(&keys) else {
        return Err(api_err(StatusCode::SERVICE_UNAVAILABLE, "no encryption key is configured; the token was not stored"));
    };
    let t = now();
    let res = match &existing {
        Some((aid, _)) => conn
            .execute(
                "UPDATE provider_account_bindings SET secret_ref = ?1, display_name = ?2, state = 'CONNECTED', verified_at = ?3, updated_at = ?3 WHERE id = ?4 AND owner = ?5",
                params![sealed, name, t, aid, owner],
            )
            .map(|_| aid.clone()),
        None => {
            let aid = id("acct");
            conn.execute(
                "INSERT INTO provider_account_bindings (id, owner, vendor, auth_type, external_account_id, display_name, secret_ref, scopes_json, state, verified_at, created_at, updated_at)
                 VALUES (?1, ?2, 'telegram', 'channel_oauth', ?3, ?4, ?5, '[\"messages\"]', 'CONNECTED', ?6, ?6, ?6)",
                params![aid, owner, username, name, sealed, t],
            )
            .map(|_| aid)
        }
    };
    match res {
        Ok(aid) => Ok(json!({ "id": aid, "vendor": "telegram", "displayName": name, "handle": username, "state": "CONNECTED", "replaced": existing.is_some() })),
        Err(e) => Err(api_err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string())),
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ManagedConnectBody {
    pub(crate) bot_token: String,
    pub(crate) allternit_bot_id: String,
    pub(crate) pair_nonce: String,
    pub(crate) onboarding_id: String,
}

/// Managed Bots onboarding delivery: cloud-api ran the manager-bot wizard,
/// fetched the child bot's token with `getManagedBotToken`, and relays it
/// here signed as the owner with a short-lived data-plane JWT. This handler
/// accepts ONLY that JWT — no Clerk session, no runtime-device token — so
/// the child token lands on the owner's runtime exclusively through the
/// relay's authenticated path. The pairing nonce is sealed into the account
/// row and consumed by the first `/start <nonce>` on the child bot
/// ([`crate::channel_transports::pair_telegram_start]).
async fn telegram_managed_connect_h(State(state): State<Arc<AppState>>, headers: HeaderMap, auth: crate::relay_auth::RelayedAuth) -> Response {
    let b: ManagedConnectBody = match auth.json() {
        Ok(b) => b,
        Err(r) => return r,
    };
    let Some(token) = headers
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .filter(|t| !t.starts_with("at-") && !t.starts_with("allternit_"))
    else {
        return api_err(StatusCode::UNAUTHORIZED, "data-plane token required");
    };
    let Some(claims) = state.dp_jwks.authenticate(token).await else {
        return api_err(StatusCode::UNAUTHORIZED, "invalid data-plane token");
    };
    if claims.sub != auth.owner {
        return api_err(StatusCode::FORBIDDEN, "token owner does not match the signed owner");
    }
    let user = AuthUser {
        user_id: claims.sub,
        email: None,
        name: None,
        avatar_url: None,
        tenant_id: None,
        organization_id: None,
        organization_role: None,
        organization_slug: None,
    };
    if let Err(e) = crate::auth::ensure_user_in_db(&state.db, &user) {
        return e.into_response();
    }
    telegram_managed_connect(&state, &user.user_id, b, &crate::channel_transports::ReqwestSend).await
}

/// The body of the delivery once the caller is authenticated (the http seam
/// keeps tests off api.telegram.org).
pub(crate) async fn telegram_managed_connect(
    state: &Arc<AppState>,
    owner: &str,
    b: ManagedConnectBody,
    http: &dyn crate::channel_transports::HttpSend,
) -> Response {
    if b.allternit_bot_id.trim().is_empty() || b.pair_nonce.trim().is_empty() {
        return api_err(StatusCode::BAD_REQUEST, "allternitBotId and pairNonce are required");
    }
    let account = match telegram_connect_account(state, owner, &b.bot_token, None, http).await {
        Ok(account) => account,
        Err(response) => return response,
    };
    let account_id = account["id"].as_str().unwrap_or_default().to_string();
    let Ok(conn) = state.db.connect() else { return api_err(StatusCode::SERVICE_UNAVAILABLE, "database unavailable") };
    if let Err(e) = conn.execute(
        "UPDATE provider_account_bindings SET pair_nonce = ?2, pair_onboarding_id = ?3, updated_at = ?4 WHERE id = ?1 AND owner = ?5",
        params![account_id, b.pair_nonce, b.onboarding_id, now(), owner],
    ) {
        return api_err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string());
    }
    // The wizard picked which Allternit bot answers this Telegram account:
    // switch it on and make it the default.
    match set_bot_channel(&conn, owner, &b.allternit_bot_id, &account_id, true, true) {
        Ok(_) => Json(json!({ "ok": true, "account": account })).into_response(),
        Err((status, msg)) => api_err(status, msg),
    }
}

/// Whether cloud-api offers managed Telegram onboarding, proxied so the UI
/// can offer "open Telegram" vs "paste a token". Any failure — no cloud
/// configured, unreachable, non-2xx — reads as unavailable.
async fn telegram_managed_available_h(State(state): State<Arc<AppState>>) -> Response {
    let available = match state.config.cloud_api_url() {
        Some(base) => {
            let url = format!("{}/api/v1/channel-onboarding/telegram/available", base.trim_end_matches('/'));
            match crate::net_client::client().get(&url).timeout(std::time::Duration::from_secs(5)).send().await {
                Ok(response) if response.status().is_success() => {
                    response.json::<Value>().await.ok().and_then(|v| v["available"].as_bool()).unwrap_or(false)
                }
                _ => false,
            }
        }
        None => false,
    };
    Json(json!({ "available": available })).into_response()
}

/// Conversations seen on a connection, newest first: "Link a channel" picks
/// from these instead of asking for a raw chat id.
async fn conversations_h(State(state): State<Arc<AppState>>, Extension(user): Extension<AuthUser>, Path(account): Path<String>) -> Response {
    let Ok(conn) = state.db.connect() else { return api_err(StatusCode::SERVICE_UNAVAILABLE, "database unavailable") };
    let rows = conn
        .prepare(
            "SELECT b.external_conversation_id, COALESCE(b.channel_name, t.title), b.thread_id, b.updated_at,
                    (SELECT json_extract(l.detail_json, '$.text') FROM channel_message_log l WHERE l.binding_id = b.id AND l.direction = 'inbound' ORDER BY l.created_at DESC LIMIT 1),
                    (SELECT COALESCE(p.merged_into, p.id) FROM person_threads pt JOIN people p ON p.id = pt.person_id WHERE pt.thread_id = b.thread_id)
             FROM channel_conversation_bindings b LEFT JOIN bot_threads t ON t.id = b.thread_id
             WHERE b.owner = ?1 AND b.account_binding_id = ?2
             ORDER BY b.updated_at DESC LIMIT 50",
        )
        .and_then(|mut q| {
            q.query_map(params![user.user_id, account], |r| {
                let conversation: String = r.get(0)?;
                Ok(json!({
                    "conversationId": conversation.split_once(':').map(|(_, c)| c.to_string()).unwrap_or(conversation.clone()),
                    "conversation": conversation,
                    "name": r.get::<_, Option<String>>(1)?,
                    "threadId": r.get::<_, String>(2)?,
                    "updatedAt": r.get::<_, Option<String>>(3)?,
                    "lastText": r.get::<_, Option<String>>(4)?,
                    // The person this chat belongs to (src/people.rs); Messages groups by it.
                    "personId": r.get::<_, Option<String>>(5)?,
                }))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()
        });
    match rows {
        Ok(mut conversations) => {
            for c in conversations.iter_mut() {
                if let Some(person) = c["personId"].as_str().and_then(|p| crate::people::get_person(&state.db, &user.user_id, p)) {
                    c["personId"] = json!(person.id);
                    c["name"] = json!(person.display_name);
                    c["avatar"] = json!(person.avatar);
                }
            }
            Json(json!({ "conversations": conversations })).into_response()
        }
        Err(e) => api_err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

#[derive(Debug, Deserialize)]
struct WebhookBody {
    url: String,
}

/// Settings → Channels: after cloud-api issues this connection's public
/// address, point the Telegram bot at it (the person's own connection only).
async fn telegram_webhook_h(State(state): State<Arc<AppState>>, Extension(user): Extension<AuthUser>, Path(id): Path<String>, Json(b): Json<WebhookBody>) -> Response {
    let Some(acct) = crate::channel_transports::accounts(&state.db, "telegram", Some(&id)).into_iter().find(|a| a.owner == user.user_id) else {
        return (StatusCode::NOT_FOUND, Json(json!({ "error": "Telegram connection not found" }))).into_response();
    };
    let token = crate::channel_transports::pick(&acct.secret, "botToken");
    let secret = crate::channel_transports::pick(&acct.secret, "webhookSecret");
    match crate::channel_transports::telegram_set_webhook(&crate::channel_transports::ReqwestSend, &token, &b.url, &secret).await {
        Ok(()) => Json(json!({ "ok": true })).into_response(),
        Err(error) => (StatusCode::BAD_GATEWAY, Json(json!({ "error": error }))).into_response(),
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SendBody {
    text: String,
    #[serde(alias = "postingIdentityId")]
    posting_identity_id: Option<String>,
    correlation_id: Option<String>,
    consequential: Option<bool>,
    allternit_approval_id: Option<String>,
    /// `{ filename, mimeType, dataBase64 }` each; see `channel_files`.
    #[serde(default)]
    attachments: Option<Vec<Value>>,
}

/// The transport for a thread's binding (production: real platform clients).
fn transport_for(state: &Arc<AppState>, b: &BindingRow) -> Option<Arc<dyn ChannelTransport>> {
    crate::channel_transports::transport_for(state, b)
}

async fn channel_send_h(State(state): State<Arc<AppState>>, Extension(user): Extension<AuthUser>, Path(thread_id): Path<String>, Json(b): Json<SendBody>) -> Response {
    let Some(binding) = binding_for_thread(&state.db, &user.user_id, &thread_id) else {
        return (StatusCode::NOT_FOUND, Json(json!({ "error": "this thread has no channel binding", "code": "NO_BINDING" }))).into_response();
    };
    let Some(tx) = transport_for(&state, &binding) else {
        return (StatusCode::SERVICE_UNAVAILABLE, Json(json!({ "error": format!("{} is not configured", binding.provider), "code": "CHANNEL_OFFLINE" }))).into_response();
    };
    let files = match crate::channel_files::parse(&binding.provider, b.attachments.as_deref().unwrap_or_default()) {
        Ok(f) => f,
        Err(e) => return (StatusCode::BAD_REQUEST, Json(json!({ "error": e.sentence(&binding.provider), "code": e.code().to_uppercase() }))).into_response(),
    };
    let req = SendReq { text: b.text, posting_identity_id: b.posting_identity_id, correlation_id: b.correlation_id, consequential: b.consequential, allternit_approval_id: b.allternit_approval_id, files, calling_session: None, approved_effect: None };
    outcome_response(send(&state.db, tx.as_ref(), &user.user_id, &thread_id, &req).await)
}

/// The thread's channel: provider, whether it can be written, and what the
/// provider supports. `online: false` means no transport could be built (the
/// connection is gone or not configured), not that the platform is down.
async fn channel_info_h(State(state): State<Arc<AppState>>, Extension(user): Extension<AuthUser>, Path(thread_id): Path<String>) -> Response {
    let Some(b) = binding_for_thread(&state.db, &user.user_id, &thread_id) else {
        return (StatusCode::NOT_FOUND, Json(json!({ "error": "this thread has no channel binding", "code": "NO_BINDING" }))).into_response();
    };
    let tx = transport_for(&state, &b);
    Json(json!({
        "bindingId": b.id, "provider": b.provider, "accountId": b.account, "conversation": b.conversation,
        "readOnly": b.read_only || !b.bidirectional, "online": tx.is_some(), "capabilities": tx.map(|t| t.capabilities()),
    }))
    .into_response()
}

async fn channel_message_h(State(state): State<Arc<AppState>>, Extension(user): Extension<AuthUser>, Path((thread_id, correlation_id)): Path<(String, String)>) -> Response {
    match delivery_status(&state.db, &user.user_id, &thread_id, &correlation_id) {
        Some(v) => Json(v).into_response(),
        None => (StatusCode::NOT_FOUND, Json(json!({ "error": "no outbound message with that correlation id on this thread", "code": "NOT_FOUND" }))).into_response(),
    }
}

fn outcome_response(r: Result<SendOutcome, String>) -> Response {
    match r {
        Ok(SendOutcome::Sent { remote_id, relayed, correlation_id }) => Json(json!({ "state": "sent", "remoteId": remote_id, "relayed": relayed, "correlationId": correlation_id })).into_response(),
        Ok(SendOutcome::Unconfirmed { correlation_id }) => (StatusCode::ACCEPTED, Json(json!({ "state": "unconfirmed", "label": "Pending", "correlationId": correlation_id }))).into_response(),
        Ok(SendOutcome::ApprovalRequired { approval_id }) => (StatusCode::PRECONDITION_REQUIRED, Json(json!({ "error": "this post needs your approval first", "code": "APPROVAL_REQUIRED", "approvalId": approval_id }))).into_response(),
        Ok(SendOutcome::Denied(m)) => (StatusCode::FORBIDDEN, Json(json!({ "error": m, "code": "CHANNEL_POLICY" }))).into_response(),
        Ok(SendOutcome::ReadOnly) => (StatusCode::FORBIDDEN, Json(json!({ "error": "this conversation is read-only", "code": "READ_ONLY" }))).into_response(),
        Ok(SendOutcome::NoBinding) => (StatusCode::NOT_FOUND, Json(json!({ "error": "this thread has no channel binding", "code": "NO_BINDING" }))).into_response(),
        Ok(SendOutcome::Rejected(m)) => (StatusCode::BAD_GATEWAY, Json(json!({ "error": m, "code": "CHANNEL_REJECTED" }))).into_response(),
        Ok(SendOutcome::RateLimited { retry_after_secs, correlation_id }) => {
            let mut resp = (
                StatusCode::TOO_MANY_REQUESTS,
                Json(json!({ "error": "the platform is rate limiting posts; nothing was sent", "code": "RATE_LIMITED", "retryAfterSecs": retry_after_secs, "correlationId": correlation_id })),
            )
                .into_response();
            if let Some(v) = retry_after_secs.and_then(|s| axum::http::HeaderValue::from_str(&s.to_string()).ok()) {
                resp.headers_mut().insert(axum::http::header::RETRY_AFTER, v);
            }
            resp
        }
        Ok(SendOutcome::Replay { state, remote_id }) => Json(json!({ "state": state, "remoteId": remote_id, "replay": true })).into_response(),
        Err(e) => (StatusCode::BAD_REQUEST, Json(json!({ "error": e }))).into_response(),
    }
}

// ---------------------------------------------------------------- Slack

pub struct SlackTransport {
    pub token: Option<String>,
    /// The Slack bot user id the app posts as.
    pub own_identity: Option<String>,
}

impl SlackTransport {
    pub fn from_env() -> Self {
        let cfg = crate::config::AppConfig::load();
        SlackTransport { token: cfg.slack_bot_token(), own_identity: std::env::var("ALLTERNIT_SLACK_BOT_USER_ID").ok().filter(|s| !s.is_empty()) }
    }
}

fn slack_one(ev: &Value, own: bool) -> Option<Inbound> {
    let team = ev.get("team").and_then(Value::as_str).map(str::to_string);
    let s = |v: &Value, k: &str| v.get(k).and_then(Value::as_str).map(str::to_string);
    match ev.get("type").and_then(Value::as_str)? {
        "message" => {
            let channel = s(ev, "channel")?;
            match ev.get("subtype").and_then(Value::as_str) {
                // `file_share`: a message that carries files (kept by `channel_attachments`).
                None | Some("bot_message") | Some("thread_broadcast") | Some("file_share") => {
                    let ts = s(ev, "ts")?;
                    let root = s(ev, "thread_ts").unwrap_or_else(|| ts.clone());
                    Some(Inbound {
                        kind: InboundKind::Message, workspace: team, conversation: format!("slack:{channel}:{root}"), channel, thread: Some(root),
                        remote_id: ts.clone(), message_id: ts.clone(), text: s(ev, "text"), user: s(ev, "user").or_else(|| s(ev, "bot_id")),
                        reaction: None, added: None, cursor: Some(ts), own: own || ev.get("bot_id").is_some(),
                    })
                }
                Some("message_changed") => {
                    let m = ev.get("message")?;
                    let ts = s(m, "ts")?;
                    let root = s(m, "thread_ts").unwrap_or_else(|| ts.clone());
                    let version = m.pointer("/edited/ts").and_then(Value::as_str).unwrap_or(&ts).to_string();
                    Some(Inbound {
                        kind: InboundKind::Edited, workspace: team, conversation: format!("slack:{channel}:{root}"), channel, thread: Some(root),
                        remote_id: format!("edit:{ts}:{version}"), message_id: ts, text: s(m, "text"), user: s(m, "user"), reaction: None, added: None,
                        cursor: None, own: false,
                    })
                }
                Some("message_deleted") => {
                    let ts = s(ev, "deleted_ts")?;
                    let root = ev.pointer("/previous_message/thread_ts").and_then(Value::as_str).unwrap_or(&ts).to_string();
                    Some(Inbound {
                        kind: InboundKind::Deleted, workspace: team, conversation: format!("slack:{channel}:{root}"), channel, thread: Some(root),
                        remote_id: format!("del:{ts}"), message_id: ts, text: None, user: None, reaction: None, added: None, cursor: None, own: false,
                    })
                }
                _ => None,
            }
        }
        t @ ("reaction_added" | "reaction_removed") => {
            let item = ev.get("item")?;
            let channel = s(item, "channel")?;
            let ts = s(item, "ts")?;
            let reaction = s(ev, "reaction")?;
            let user = s(ev, "user");
            let event_ts = s(ev, "event_ts").unwrap_or_default();
            // Reactions don't say which thread; the caller resolves the binding by message id.
            Some(Inbound {
                kind: InboundKind::ReactionUpdated, workspace: team, conversation: format!("slack:{channel}:{ts}"), channel, thread: None,
                remote_id: format!("react:{ts}:{}:{reaction}:{t}:{event_ts}", user.clone().unwrap_or_default()), message_id: ts, text: None, user,
                reaction: Some(reaction), added: Some(t == "reaction_added"), cursor: None, own: false,
            })
        }
        _ => None,
    }
}

#[async_trait]
impl ChannelTransport for SlackTransport {
    fn provider(&self) -> &'static str {
        "slack"
    }
    /// Legacy env-token install: replays thread history; posts as the app (other bots are prefixed).
    fn capabilities(&self) -> Capabilities {
        Capabilities { text: true, threads: true, history: true, files_out: false, files_in: true, reactions: true, edits: true, delivery_receipts: false, per_bot_identity: false }
    }
    fn verify(&self, secret: &str, headers: &HeaderMap, body: &[u8]) -> Result<(), String> {
        crate::slack_webhook_routes::verify_slack_signature(secret, headers, body)
    }
    fn normalize(&self, payload: &Value) -> Vec<Inbound> {
        let ev = payload.get("event").unwrap_or(payload);
        let own = self.own_identity.as_deref().is_some_and(|me| ev.get("user").and_then(Value::as_str) == Some(me));
        slack_one(ev, own).into_iter().collect()
    }
    fn identity(&self, requested: Option<&str>) -> Identity {
        // The Slack app only ever posts as itself.
        let exact = match (requested, self.own_identity.as_deref()) {
            (None, _) => true,
            (Some(r), Some(me)) => r == me,
            (Some(_), None) => false,
        };
        Identity { id: requested.map(str::to_string), exact }
    }
    async fn post(&self, out: &Outbound) -> Result<Receipt, PostError> {
        let token = self.token.clone().ok_or_else(|| PostError::Rejected("ALLTERNIT_SLACK_BOT_TOKEN is not configured".into()))?;
        let relayed = !self.identity(out.identity.as_deref()).exact;
        let text = match (&out.identity, relayed) {
            (Some(who), true) => format!("*{who}:* {}", out.text),
            _ => out.text.clone(),
        };
        let mut body = json!({ "channel": out.channel, "text": text });
        if let Some(t) = &out.thread {
            body["thread_ts"] = json!(t);
        }
        let resp = crate::net_client::client()
            .post("https://slack.com/api/chat.postMessage")
            .bearer_auth(token)
            .timeout(std::time::Duration::from_secs(15))
            .json(&body)
            .send()
            .await
            .map_err(|e| PostError::Uncertain(format!("chat.postMessage request failed: {e}")))?;
        if resp.status().as_u16() == 429 {
            let secs = crate::channel_transports::retry_after_header(resp.headers());
            return Err(PostError::rate_limited(&crate::channel_transports::with_retry_after(429, Value::Null, secs)));
        }
        if resp.status().is_server_error() {
            return Err(PostError::Uncertain(format!("chat.postMessage returned {}", resp.status())));
        }
        let v: Value = resp.json().await.map_err(|e| PostError::Uncertain(format!("chat.postMessage response unreadable: {e}")))?;
        match (v.get("ok").and_then(Value::as_bool), v.get("ts").and_then(Value::as_str)) {
            (Some(true), Some(ts)) => Ok(Receipt { remote_id: ts.to_string(), relayed }),
            _ => Err(PostError::Rejected(format!("chat.postMessage failed: {}", v.get("error").and_then(Value::as_str).unwrap_or("unknown")))),
        }
    }
    async fn fetch_since(&self, channel: &str, thread: Option<&str>, cursor: Option<&str>) -> Result<Vec<Inbound>, String> {
        let token = self.token.clone().ok_or("ALLTERNIT_SLACK_BOT_TOKEN is not configured")?;
        let ts = thread.ok_or("no thread to resume")?;
        let mut q = vec![("channel", channel.to_string()), ("ts", ts.to_string())];
        if let Some(c) = cursor {
            q.push(("oldest", c.to_string()));
        }
        let v: Value = crate::net_client::client()
            .get("https://slack.com/api/conversations.replies")
            .bearer_auth(token)
            .query(&q)
            .send()
            .await
            .map_err(|e| e.to_string())?
            .json()
            .await
            .map_err(|e| e.to_string())?;
        if v.get("ok").and_then(Value::as_bool) != Some(true) {
            return Err(format!("conversations.replies failed: {}", v.get("error").and_then(Value::as_str).unwrap_or("unknown")));
        }
        Ok(v.get("messages")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|m| {
                let mut m = m.clone();
                m["type"] = json!("message");
                m["channel"] = json!(channel);
                slack_one(&m, false)
            })
            .collect())
    }
}

/// Slack Events API entry: edits, deletes, reactions and our own echoes.
/// (Plain user messages take the turn path in `slack_webhook_routes`.)
pub fn ingest_slack_side_event(db: &DbHandle, tx: &dyn ChannelTransport, event: &Value) -> Result<Recorded, String> {
    let Some(ev) = tx.normalize(event).into_iter().next() else { return Ok(Recorded::Duplicate) };
    let binding = match ev.kind {
        InboundKind::ReactionUpdated => find_binding_by_message(db, "slack", &ev.channel, &ev.message_id),
        _ => find_binding(db, "slack", &ev.conversation).or_else(|| find_binding_by_message(db, "slack", &ev.channel, &ev.message_id)),
    };
    let Some(b) = binding else { return Ok(Recorded::Duplicate) };
    record_inbound(db, &b, &ev)
}

/// The bound-bot turn path: find or create the binding for this Slack thread
/// and record the inbound message. `None` = the session has no thread (fall
/// back to the plain path).
pub fn bind_slack_turn(db: &DbHandle, tx: &dyn ChannelTransport, session_id: &str, event: &Value) -> Result<Option<(BindingRow, Recorded)>, String> {
    let conn = db.connect().map_err(|e| e.to_string())?;
    let row: Option<(String, String)> = conn
        .query_row("SELECT t.id, t.user_id FROM bot_thread_sessions s JOIN bot_threads t ON t.id = s.thread_id WHERE s.session_id = ?1", params![session_id], |r| Ok((r.get(0)?, r.get(1)?)))
        .optional()
        .map_err(|e| e.to_string())?;
    let Some((thread_id, owner)) = row else { return Ok(None) };
    let Some(ev) = tx.normalize(event).into_iter().next().filter(|e| e.kind == InboundKind::Message) else { return Ok(None) };
    let b = ensure_binding(db, &owner, &thread_id, tx.provider(), &ev).map_err(|e| e.to_string())?;
    let rec = record_inbound(db, &b, &ev)?;
    Ok(Some((b, rec)))
}

/// Post a bot reply into the bound Slack thread and record it as an outbound
/// (idempotent per inbound message: correlation `reply:<thread ts>:<n>`).
pub async fn post_reply(db: &DbHandle, tx: &dyn ChannelTransport, b: &BindingRow, thread_ts: &str, reply: &str) -> Result<(), String> {
    post_speech_reply(db, tx, b, thread_ts, reply, false).await
}

pub(crate) async fn post_speech_reply(db: &DbHandle, tx: &dyn ChannelTransport, b: &BindingRow, thread_ts: &str, reply: &str, speak: bool) -> Result<(), String> {
    // An answer card goes out as the provider's card when it can (`card_for`); the
    // text below (```openui fences as text) is its fallback and notification text.
    let card = card_for(db, tx, b, reply).await;
    let converted = crate::openui_text::to_plain_text(reply);
    let reply = converted.as_str();
    let out = Outbound { workspace: b.workspace.clone(), channel: b.channel.clone().unwrap_or_default(), thread: Some(thread_ts.to_string()), text: reply.to_string(), identity: None };
    let corr = id("reply");
    let conn = db.connect().map_err(|e| e.to_string())?;
    let _ = conn.execute(
        "INSERT INTO channel_message_log (id, owner, binding_id, thread_id, direction, kind, remote_id, correlation_id, state, detail_json, created_at, updated_at)
         VALUES (?1,?2,?3,?4,'outbound','message',NULL,?5,'pending',?6,?7,?7)",
        params![id("cml"), b.owner, b.id, b.thread_id, corr, json!({ "text": reply }).to_string(), now()],
    );
    let posted = match &card {
        Some(c) => post_card_or_text(tx, &out, c).await,
        None if speak && tx.provider() == b.provider.as_str() => {
            match crate::channel_speech::synthesize(reply).await {
                Some(file) => match tx.post_voice(&out, &file).await {
                    Err(PostError::Rejected(_)) => tx.post(&out).await,
                    result => result,
                },
                None => tx.post(&out).await,
            }.map(|r| (r, false))
        }
        None => tx.post(&out).await.map(|r| (r, false)),
    };
    match posted {
        Ok((r, carded)) => {
            let _ = conn.execute("UPDATE channel_message_log SET state='confirmed', remote_id=?1, updated_at=?2 WHERE binding_id=?3 AND direction='outbound' AND correlation_id=?4", params![r.remote_id, now(), b.id, corr]);
            advance(&conn, &b.id, "last_outbound_cursor", &r.remote_id);
            let card = card.filter(|_| carded);
            if let Some(c) = &card {
                if let Err(e) = crate::channel_cards::insert_card(&conn, &b.id, &b.conversation, Some(&r.remote_id), c) {
                    tracing::warn!(card_id = %c.card_id, error = %e, "channel card posted but not stored");
                }
            }
            if let Some(bot) = bot_of_thread(db, &b.thread_id) {
                led(db, &bot, &b.thread_id, None, "channel.message.sent", ("bot", &bot), json!({ "provider": b.provider, "bindingId": b.id, "remoteId": r.remote_id, "correlationId": corr, "text": reply, "state": "confirmed", "delivery": "sent", "relayed": r.relayed, "cardId": card.as_ref().map(|c| c.card_id.as_str()) }), Some(format!("chan:{}:out:{corr}", b.id)));
            }
            Ok(())
        }
        Err(PostError::Uncertain(why)) => {
            let _ = conn.execute("UPDATE channel_message_log SET state='unconfirmed', updated_at=?1 WHERE binding_id=?2 AND direction='outbound' AND correlation_id=?3", params![now(), b.id, corr]);
            if let Some(bot) = bot_of_thread(db, &b.thread_id) {
                led(db, &bot, &b.thread_id, None, "channel.message.pending", ("bot", &bot), json!({ "provider": b.provider, "bindingId": b.id, "correlationId": corr, "text": reply, "state": "unconfirmed", "reason": why }), Some(format!("chan:{}:pending:{corr}", b.id)));
            }
            Err(format!("reply delivery unconfirmed: {why}"))
        }
        Err(e @ (PostError::Rejected(_) | PostError::RateLimited { .. })) => {
            let (state, why) = match e {
                PostError::RateLimited { detail, .. } => ("rate_limited", detail),
                PostError::Rejected(why) | PostError::Uncertain(why) => ("failed", why),
            };
            let _ = conn.execute("UPDATE channel_message_log SET state=?1, updated_at=?2 WHERE binding_id=?3 AND direction='outbound' AND correlation_id=?4", params![state, now(), b.id, corr]);
            if let Some(bot) = bot_of_thread(db, &b.thread_id) {
                led(db, &bot, &b.thread_id, None, "channel.message.sent", ("bot", &bot), json!({ "provider": b.provider, "bindingId": b.id, "correlationId": corr, "text": reply, "state": state, "delivery": "failed", "reason": why }), Some(format!("chan:{}:{state}:{corr}", b.id)));
            }
            Err(why)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    #[derive(Default)]
    pub(crate) struct Fake {
        pub posted: Mutex<Vec<Outbound>>,
        /// "ok" | "reject" | "uncertain"
        pub mode: Mutex<&'static str>,
        pub history: Mutex<Vec<Inbound>>,
        pub own: Option<String>,
        /// Card capability; default none (text only).
        pub cards: crate::channel_cards::CardSupport,
    }

    #[async_trait]
    impl ChannelTransport for Fake {
        fn provider(&self) -> &'static str {
            "slack"
        }
        fn capabilities(&self) -> Capabilities {
            Capabilities { history: true, ..Capabilities::TEXT_ONLY }
        }
        fn card_support(&self) -> crate::channel_cards::CardSupport {
            self.cards
        }
        fn verify(&self, _s: &str, _h: &HeaderMap, _b: &[u8]) -> Result<(), String> {
            Ok(())
        }
        fn normalize(&self, payload: &Value) -> Vec<Inbound> {
            SlackTransport { token: None, own_identity: self.own.clone() }.normalize(payload)
        }
        fn identity(&self, requested: Option<&str>) -> Identity {
            Identity { id: requested.map(str::to_string), exact: requested.is_none() || requested == self.own.as_deref() }
        }
        async fn post(&self, out: &Outbound) -> Result<Receipt, PostError> {
            let mode = *self.mode.lock().unwrap();
            self.posted.lock().unwrap().push(out.clone());
            let n = self.posted.lock().unwrap().len();
            match mode {
                "reject" => Err(PostError::Rejected("channel_not_found".into())),
                "uncertain" => Err(PostError::Uncertain("timeout".into())),
                "ratelimit" => Err(PostError::RateLimited { retry_after_secs: Some(3), detail: "rate limited".into() }),
                _ => Ok(Receipt { remote_id: format!("1700000100.{n:06}"), relayed: !self.identity(out.identity.as_deref()).exact }),
            }
        }
        async fn fetch_since(&self, _c: &str, _t: Option<&str>, cursor: Option<&str>) -> Result<Vec<Inbound>, String> {
            // A platform replays from `oldest` inclusive.
            Ok(self.history.lock().unwrap().iter().filter(|e| cursor.map_or(true, |c| e.cursor.as_deref().map_or(true, |x| x == c || cursor_after(x, c)))).cloned().collect())
        }
    }

    async fn setup(tag: &str) -> Arc<AppState> {
        let dir = std::env::temp_dir().join(format!("allternit-chan-{tag}-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let st = crate::test_helpers::app_state(&dir).await;
        let c = st.db.connect().unwrap();
        c.execute("INSERT INTO agents (id, user_id, name, model, provider, is_bot, config) VALUES ('bot-1','user-a','b','m','p',1,'{}')", []).unwrap();
        c.execute("INSERT INTO bot_threads (id, user_id, bot_id, title, status, last_activity_at, created_at, updated_at) VALUES ('th-1','user-a','bot-1','T','working','2026-01-01T00:00:00Z','2026-01-01T00:00:00Z','2026-01-01T00:00:00Z')", []).unwrap();
        c.execute("INSERT INTO bot_thread_sessions (thread_id, generation, session_id, started_at) VALUES ('th-1',1,'s-th-1','2026-01-01T00:00:00Z')", []).unwrap();
        st
    }

    fn msg(ts: &str, thread: Option<&str>, text: &str) -> Value {
        let mut e = json!({ "type": "message", "channel": "C1", "user": "U9", "text": text, "ts": ts, "team": "T1" });
        if let Some(t) = thread {
            e["thread_ts"] = json!(t);
        }
        json!({ "type": "event_callback", "event": e })
    }
    fn ev(f: &Fake, p: &Value) -> Inbound {
        f.normalize(p).remove(0)
    }
    fn events(st: &Arc<AppState>, ty: &str) -> i64 {
        st.db.connect().unwrap().query_row("SELECT COUNT(*) FROM bot_events WHERE thread_id='th-1' AND event_type=?1", params![ty], |r| r.get(0)).unwrap()
    }
    fn bound(st: &Arc<AppState>, f: &Fake) -> BindingRow {
        ensure_binding(&st.db, "user-a", "th-1", "slack", &ev(f, &msg("1700000000.000100", None, "hi"))).unwrap()
    }
    fn set_policy(st: &Arc<AppState>, rules: Value) {
        st.db.connect().unwrap().execute("UPDATE agents SET config = ?1 WHERE id='bot-1'", params![json!({ "channelTools": { "slack": rules } }).to_string()]).unwrap();
    }

    #[tokio::test]
    async fn one_binding_per_slack_thread_dedupes_replays_and_advances_the_cursor() {
        let st = setup("in").await;
        let f = Fake::default();
        let first = ev(&f, &msg("1700000000.000100", None, "hi"));
        assert_eq!(first.conversation, "slack:C1:1700000000.000100");
        let b = ensure_binding(&st.db, "user-a", "th-1", "slack", &first).unwrap();
        // A reply in the same Slack thread finds the same binding.
        let reply = ev(&f, &msg("1700000005.000200", Some("1700000000.000100"), "more"));
        assert_eq!(ensure_binding(&st.db, "user-a", "th-1", "slack", &reply).unwrap().id, b.id);
        assert_eq!(record_inbound(&st.db, &b, &first).unwrap(), Recorded::New);
        assert_eq!(record_inbound(&st.db, &b, &first).unwrap(), Recorded::Duplicate);
        let b2 = find_binding(&st.db, "slack", &b.conversation).unwrap();
        assert_eq!(record_inbound(&st.db, &b2, &reply).unwrap(), Recorded::New);
        // An older message arriving late never moves the cursor back.
        let late = ev(&f, &msg("1700000001.000100", Some("1700000000.000100"), "late"));
        assert_eq!(record_inbound(&st.db, &find_binding(&st.db, "slack", &b.conversation).unwrap(), &late).unwrap(), Recorded::New);
        assert_eq!(find_binding(&st.db, "slack", &b.conversation).unwrap().last_inbound.as_deref(), Some("1700000005.000200"));
        assert_eq!(events(&st, "channel.message.received"), 3);
        let n: i64 = st.db.connect().unwrap().query_row("SELECT COUNT(*) FROM channel_conversation_bindings", [], |r| r.get(0)).unwrap();
        assert_eq!(n, 1);
    }

    #[tokio::test]
    async fn edits_deletes_and_reactions_become_events_on_the_thread() {
        let st = setup("side").await;
        let f = Fake::default();
        let b = bound(&st, &f);
        let ts = "1700000000.000100";
        record_inbound(&st.db, &b, &ev(&f, &msg(ts, None, "hi"))).unwrap();
        let edited = json!({ "type": "event_callback", "event": { "type": "message", "subtype": "message_changed", "channel": "C1", "message": { "ts": ts, "text": "hi!", "user": "U9", "edited": { "ts": "1700000009.000000" } } } });
        let deleted = json!({ "type": "event_callback", "event": { "type": "message", "subtype": "message_deleted", "channel": "C1", "deleted_ts": ts } });
        let react = json!({ "type": "event_callback", "event": { "type": "reaction_added", "user": "U9", "reaction": "eyes", "item": { "type": "message", "channel": "C1", "ts": ts }, "event_ts": "1700000010.000000" } });
        for p in [&edited, &deleted, &react] {
            assert_eq!(ingest_slack_side_event(&st.db, &f, p).unwrap(), Recorded::New);
            assert_eq!(ingest_slack_side_event(&st.db, &f, p).unwrap(), Recorded::Duplicate);
        }
        assert_eq!(events(&st, "channel.message.edited"), 1);
        assert_eq!(events(&st, "channel.message.deleted"), 1);
        assert_eq!(events(&st, "channel.reaction.updated"), 1);
    }

    const CARD_REPLY: &str = "Done.\n```openui\n{\"version\":1,\"template\":\"plan\",\"title\":\"ALT-218 needs an owner\",\"data\":{\"items\":[\"Assign Dana Kim\"]}}\n```\n";

    fn card_rows(st: &Arc<AppState>) -> i64 {
        st.db
            .connect()
            .unwrap()
            .query_row("SELECT COUNT(*) FROM channel_cards", [], |r| r.get(0))
            .unwrap()
    }

    #[tokio::test]
    async fn a_text_only_adapter_sends_an_answer_card_as_text_and_stores_no_card() {
        let st = setup("card-text").await;
        let f = Fake {
            own: Some("UBOT".into()),
            ..Default::default()
        };
        bound(&st, &f);
        let r = send(
            &st.db,
            &f,
            "user-a",
            "th-1",
            &SendReq {
                text: CARD_REPLY.into(),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        assert!(matches!(r, SendOutcome::Sent { .. }), "{r:?}");
        let posted = f.posted.lock().unwrap()[0].text.clone();
        assert_eq!(posted, crate::openui_text::to_plain_text(CARD_REPLY.trim()));
        assert!(
            posted.contains("ALT-218 needs an owner") && !posted.contains("```"),
            "{posted}"
        );
        assert_eq!(card_rows(&st), 0);
    }

    #[tokio::test]
    async fn a_whatsapp_card_update_is_a_follow_up_message_never_an_edit() {
        let st = setup("card-follow").await;
        // The adapter can edit, but WhatsApp messages can't be edited: the gateway must not call update_card
        // (its default refuses, which would fail this delivery).
        let f = Fake {
            own: Some("UBOT".into()),
            cards: crate::channel_cards::CardSupport {
                post: true,
                edit: true,
            },
            ..Default::default()
        };
        let b = bound(&st, &f);
        let card = crate::channel_cards::ChannelCard {
            card_id: crate::channel_cards::new_card_id(),
            provider: crate::answer_contract::ChannelProvider::Whatsapp,
            envelope: json!({}),
            render: crate::answer_contract::ChannelCardRenderOutput {
                output: json!({}),
                text: "Applied: ALT-218 now belongs to Dana Kim.".into(),
                action_map: Default::default(),
                charts: vec![],
                forms: Default::default(),
                state: Default::default(),
                lang_source: String::new(),
            },
            prose: String::new(),
            follow_up: false,
        };
        let d = deliver_card_update(&st.db, &f, &b, &card, "wamid.1")
            .await
            .unwrap();
        assert_eq!(d.mode, crate::channel_cards::CardUpdateMode::FollowUp);
        assert_eq!(
            f.posted.lock().unwrap()[0].text,
            "Applied: ALT-218 now belongs to Dana Kim."
        );
        // Slack with an editing adapter edits (the Fake keeps update_card's default refusal).
        let slack = crate::channel_cards::ChannelCard {
            provider: crate::answer_contract::ChannelProvider::Slack,
            ..card
        };
        assert_eq!(
            deliver_card_update(&st.db, &f, &b, &slack, "1700000100.000001").await,
            Err(PostError::Rejected("card_update_unsupported".into()))
        );
    }

    #[tokio::test]
    async fn send_posts_to_the_bound_thread_stores_the_cursor_and_flags_relays() {
        let st = setup("send").await;
        let f = Fake { own: Some("UBOT".into()), ..Default::default() };
        let b = bound(&st, &f);
        let r = send(&st.db, &f, "user-a", "th-1", &SendReq { text: "hello".into(), ..Default::default() }).await.unwrap();
        let SendOutcome::Sent { remote_id, relayed, .. } = r else { panic!("{r:?}") };
        assert!(!relayed);
        assert_eq!(f.posted.lock().unwrap()[0].thread.as_deref(), Some("1700000000.000100"));
        assert_eq!(f.posted.lock().unwrap()[0].channel, "C1");
        let cur: Option<String> = st.db.connect().unwrap().query_row("SELECT last_outbound_cursor FROM channel_conversation_bindings WHERE id=?1", params![b.id], |r| r.get(0)).unwrap();
        assert_eq!(cur.as_deref(), Some(remote_id.as_str()));
        let r = send(&st.db, &f, "user-a", "th-1", &SendReq { text: "as gizzi".into(), posting_identity_id: Some("bot-gizzi".into()), ..Default::default() }).await.unwrap();
        assert!(matches!(r, SendOutcome::Sent { relayed: true, .. }));
        assert_eq!(events(&st, "channel.message.sent"), 2);
        let payload: String = st.db.connect().unwrap().query_row("SELECT payload FROM bot_events WHERE event_type='channel.message.sent' ORDER BY seq DESC LIMIT 1", [], |r| r.get(0)).unwrap();
        assert!(payload.contains("\"relayed\":true"));
        // Another user's thread, or one with no binding, cannot be posted to.
        assert!(send(&st.db, &f, "user-b", "th-1", &SendReq { text: "x".into(), ..Default::default() }).await.is_err());
    }

    fn autonomy(st: &Arc<AppState>, level: &str, limits: Value) {
        let c = st.db.connect().unwrap();
        c.execute("DELETE FROM autonomy_policies", []).unwrap();
        c.execute(
            "INSERT INTO autonomy_policies (id, owner, bot_id, channel, person, level, limits_json, created_at, updated_at) VALUES ('p1','user-a','bot-1','slack','',?1,?2,'t','t')",
            params![level, limits.to_string()],
        )
        .unwrap();
    }
    fn cards(st: &Arc<AppState>, ty: &str) -> i64 {
        st.db.connect().unwrap().query_row("SELECT COUNT(*) FROM inbox_items WHERE user_id='user-a' AND type=?1", params![ty], |r| r.get(0)).unwrap()
    }

    /// Autonomy levels: every level changes what `send` does, and the Inbox hears about it.
    #[tokio::test]
    async fn autonomy_levels_govern_every_send() {
        let st = setup("autonomy").await;
        let f = Fake::default();
        bound(&st, &f);
        let req = |t: &str| SendReq { text: t.into(), correlation_id: Some(format!("c-{t}")), ..Default::default() };

        // Draft only: nothing posts, the draft is in the Inbox, and a retry doesn't repeat it.
        autonomy(&st, "draft", json!({}));
        assert!(matches!(send(&st.db, &f, "user-a", "th-1", &req("d1")).await.unwrap(), SendOutcome::Denied(m) if m.contains("Draft only")));
        assert!(matches!(send(&st.db, &f, "user-a", "th-1", &req("d1")).await.unwrap(), SendOutcome::Denied(_)));
        assert!(f.posted.lock().unwrap().is_empty());
        assert_eq!(cards(&st, "autonomy.draft"), 1);

        // Ask first: holds behind the existing approval, one Inbox card, then the approval releases it once.
        autonomy(&st, "ask", json!({}));
        let SendOutcome::ApprovalRequired { approval_id } = send(&st.db, &f, "user-a", "th-1", &req("a1")).await.unwrap() else { panic!("ask holds") };
        assert!(matches!(send(&st.db, &f, "user-a", "th-1", &req("a1")).await.unwrap(), SendOutcome::ApprovalRequired { .. }));
        assert_eq!(cards(&st, "autonomy.ask"), 1);
        assert!(f.posted.lock().unwrap().is_empty());
        st.db.connect().unwrap().execute("UPDATE gateway_approvals SET state='approved' WHERE id=?1", params![approval_id]).unwrap();
        let ok = SendReq { allternit_approval_id: Some(approval_id), ..req("a1") };
        assert!(matches!(send(&st.db, &f, "user-a", "th-1", &ok).await.unwrap(), SendOutcome::Sent { .. }));

        // Send and tell me: posts, plus one digest line.
        autonomy(&st, "tell", json!({}));
        assert!(matches!(send(&st.db, &f, "user-a", "th-1", &req("t1")).await.unwrap(), SendOutcome::Sent { .. }));
        assert_eq!(cards(&st, "autonomy.digest"), 1);

        // Act within limits: silent while inside the cap, then back to asking.
        autonomy(&st, "limits", json!({ "maxMessagesPerDay": 3 }));
        let before = cards(&st, "autonomy.digest");
        assert!(matches!(send(&st.db, &f, "user-a", "th-1", &req("l1")).await.unwrap(), SendOutcome::Sent { .. }));
        assert_eq!(cards(&st, "autonomy.digest"), before, "no digest inside limits");
        assert!(matches!(send(&st.db, &f, "user-a", "th-1", &req("l2")).await.unwrap(), SendOutcome::ApprovalRequired { .. }), "3 sent today (a1, t1, l1)");
        assert_eq!(f.posted.lock().unwrap().len(), 3);
    }

    #[tokio::test]
    async fn policy_denies_or_asks_and_an_approval_is_single_use() {
        let st = setup("policy").await;
        let f = Fake::default();
        bound(&st, &f);
        set_policy(&st, json!({ "deny": ["channel.send"], "ask": [] }));
        assert!(matches!(send(&st.db, &f, "user-a", "th-1", &SendReq { text: "x".into(), ..Default::default() }).await.unwrap(), SendOutcome::Denied(_)));
        set_policy(&st, json!({ "deny": [], "ask": ["channel.send"] }));
        let req = SendReq { text: "ship it".into(), correlation_id: Some("c-1".into()), ..Default::default() };
        let SendOutcome::ApprovalRequired { approval_id } = send(&st.db, &f, "user-a", "th-1", &req).await.unwrap() else { panic!() };
        // The same request reuses its pending approval; nothing was posted.
        assert_eq!(send(&st.db, &f, "user-a", "th-1", &req).await.unwrap(), SendOutcome::ApprovalRequired { approval_id: approval_id.clone() });
        assert!(f.posted.lock().unwrap().is_empty());
        st.db.connect().unwrap().execute("UPDATE gateway_approvals SET state='approved' WHERE id=?1", params![approval_id]).unwrap();
        let ok = SendReq { allternit_approval_id: Some(approval_id.clone()), ..req.clone() };
        assert!(matches!(send(&st.db, &f, "user-a", "th-1", &ok).await.unwrap(), SendOutcome::Sent { .. }));
        // Consumed: a different post can't reuse it.
        let again = SendReq { text: "other".into(), correlation_id: Some("c-2".into()), allternit_approval_id: Some(approval_id), ..Default::default() };
        assert!(matches!(send(&st.db, &f, "user-a", "th-1", &again).await.unwrap(), SendOutcome::ApprovalRequired { .. }));
        // Explicitly consequential posts need approval even with no rule.
        set_policy(&st, json!({}));
        let c = SendReq { text: "wire it".into(), consequential: Some(true), ..Default::default() };
        assert!(matches!(send(&st.db, &f, "user-a", "th-1", &c).await.unwrap(), SendOutcome::ApprovalRequired { .. }));
    }

    /// Handoff step 1b: every outbound outcome — sent, denied, approval-pending, rejected,
    /// unconfirmed, and the Slack reply path — leaves one log row and one ledger event.
    #[tokio::test]
    async fn every_outbound_outcome_writes_a_log_row_and_a_ledger_event() {
        let st = setup("outlog").await;
        let f = Fake::default();
        let b = bound(&st, &f);
        let row = |corr: &str| -> (String, i64) {
            st.db.connect().unwrap()
                .query_row("SELECT state, COUNT(*) FROM channel_message_log WHERE direction='outbound' AND correlation_id=?1", params![corr], |r| Ok((r.get(0)?, r.get(1)?)))
                .unwrap()
        };
        let ev_for = |corr: &str| -> Vec<(String, Value)> {
            let c = st.db.connect().unwrap();
            let mut q = c.prepare("SELECT event_type, payload FROM bot_events WHERE thread_id='th-1' AND json_extract(payload,'$.correlationId')=?1 ORDER BY seq").unwrap();
            q.query_map(params![corr], |r| Ok((r.get::<_, String>(0)?, serde_json::from_str(&r.get::<_, String>(1)?).unwrap()))).unwrap().map(Result::unwrap).collect()
        };
        let req = |c: &str| SendReq { text: format!("t-{c}"), correlation_id: Some(c.into()), ..Default::default() };

        // sent
        assert!(matches!(send(&st.db, &f, "user-a", "th-1", &req("ok")).await.unwrap(), SendOutcome::Sent { .. }));
        assert_eq!(row("ok"), ("confirmed".into(), 1));
        let e = ev_for("ok");
        assert_eq!((e.len(), e[0].0.as_str(), e[0].1["delivery"].as_str()), (1, "channel.message.sent", Some("sent")));

        // denied: nothing posted, still on the record; a later retry is re-evaluated, not replayed
        set_policy(&st, json!({ "deny": ["channel.send"], "ask": [] }));
        assert!(matches!(send(&st.db, &f, "user-a", "th-1", &req("den")).await.unwrap(), SendOutcome::Denied(_)));
        assert_eq!(row("den"), ("denied".into(), 1));
        let e = ev_for("den");
        assert_eq!((e[0].0.as_str(), e[0].1["state"].as_str(), e[0].1["delivery"].as_str()), ("channel.message.sent", Some("denied"), Some("failed")));
        set_policy(&st, json!({}));
        assert!(matches!(send(&st.db, &f, "user-a", "th-1", &req("den")).await.unwrap(), SendOutcome::Sent { .. }));
        assert_eq!(row("den"), ("confirmed".into(), 1));

        // approval-pending, asked twice: one row, one event
        set_policy(&st, json!({ "deny": [], "ask": ["channel.send"] }));
        assert!(matches!(send(&st.db, &f, "user-a", "th-1", &req("ask")).await.unwrap(), SendOutcome::ApprovalRequired { .. }));
        assert!(matches!(send(&st.db, &f, "user-a", "th-1", &req("ask")).await.unwrap(), SendOutcome::ApprovalRequired { .. }));
        assert_eq!(row("ask"), ("awaiting_approval".into(), 1));
        let e = ev_for("ask");
        assert_eq!((e.len(), e[0].1["state"].as_str(), e[0].1["delivery"].as_str()), (1, Some("awaiting_approval"), Some("pending")));
        set_policy(&st, json!({}));

        // rejected by the platform
        *f.mode.lock().unwrap() = "reject";
        assert!(matches!(send(&st.db, &f, "user-a", "th-1", &req("rej")).await.unwrap(), SendOutcome::Rejected(_)));
        assert_eq!(row("rej"), ("failed".into(), 1));
        assert_eq!(ev_for("rej")[0].1["delivery"], "failed");

        // unconfirmed
        *f.mode.lock().unwrap() = "uncertain";
        assert!(matches!(send(&st.db, &f, "user-a", "th-1", &req("unc")).await.unwrap(), SendOutcome::Unconfirmed { .. }));
        assert_eq!(row("unc"), ("unconfirmed".into(), 1));
        assert_eq!(ev_for("unc")[0].0, "channel.message.pending");

        // Slack reply path: success and failure both land on the ledger with the text
        let replies = |st_: &str| -> i64 {
            st.db.connect().unwrap().query_row("SELECT COUNT(*) FROM channel_message_log WHERE direction='outbound' AND correlation_id LIKE 'reply%' AND state=?1", params![st_], |r| r.get(0)).unwrap()
        };
        *f.mode.lock().unwrap() = "ok";
        post_reply(&st.db, &f, &b, "1700000000.000100", "answer").await.unwrap();
        *f.mode.lock().unwrap() = "reject";
        assert!(post_reply(&st.db, &f, &b, "1700000000.000100", "answer 2").await.is_err());
        *f.mode.lock().unwrap() = "uncertain";
        assert!(post_reply(&st.db, &f, &b, "1700000000.000100", "answer 3").await.is_err());
        assert_eq!((replies("confirmed"), replies("failed"), replies("unconfirmed")), (1, 1, 1));
        let texts: i64 = st.db.connect().unwrap().query_row(
            "SELECT COUNT(*) FROM bot_events WHERE thread_id='th-1' AND json_extract(payload,'$.correlationId') LIKE 'reply%' AND json_extract(payload,'$.text') LIKE 'answer%'",
            [], |r| r.get(0)).unwrap();
        assert_eq!(texts, 3);
    }

    #[tokio::test]
    async fn uncertain_delivery_is_unconfirmed_never_reposted_and_the_echo_confirms_it() {
        let st = setup("uncertain").await;
        let f = Fake { own: Some("UBOT".into()), ..Default::default() };
        let b = bound(&st, &f);
        *f.mode.lock().unwrap() = "uncertain";
        let req = SendReq { text: "did it land".into(), correlation_id: Some("c-9".into()), ..Default::default() };
        assert_eq!(send(&st.db, &f, "user-a", "th-1", &req).await.unwrap(), SendOutcome::Unconfirmed { correlation_id: "c-9".into() });
        assert_eq!(events(&st, "channel.message.pending"), 1);
        // A retry with the same correlation id reports state instead of posting twice.
        *f.mode.lock().unwrap() = "ok";
        assert_eq!(send(&st.db, &f, "user-a", "th-1", &req).await.unwrap(), SendOutcome::Replay { state: "unconfirmed".into(), remote_id: None });
        assert_eq!(f.posted.lock().unwrap().len(), 1);
        // Slack echoes our own message back.
        let echo = json!({ "type": "event_callback", "event": { "type": "message", "channel": "C1", "bot_id": "B1", "user": "UBOT", "text": "did it land", "ts": "1700000050.000300", "thread_ts": "1700000000.000100" } });
        assert_eq!(ingest_slack_side_event(&st.db, &f, &echo).unwrap(), Recorded::Echo);
        let (state, remote): (String, Option<String>) = st.db.connect().unwrap().query_row("SELECT state, remote_id FROM channel_message_log WHERE binding_id=?1 AND direction='outbound'", params![b.id], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
        assert_eq!((state.as_str(), remote.as_deref()), ("confirmed", Some("1700000050.000300")));
        // A definite rejection is reported as such.
        *f.mode.lock().unwrap() = "reject";
        let r = send(&st.db, &f, "user-a", "th-1", &SendReq { text: "no".into(), ..Default::default() }).await.unwrap();
        assert!(matches!(r, SendOutcome::Rejected(_)));
    }

    #[tokio::test]
    async fn reconnect_resumes_from_the_cursor_without_duplicates() {
        let st = setup("resume").await;
        let f = Fake::default();
        let b = bound(&st, &f);
        let first = ev(&f, &msg("1700000000.000100", None, "hi"));
        record_inbound(&st.db, &b, &first).unwrap();
        let second = ev(&f, &msg("1700000007.000200", Some("1700000000.000100"), "while offline"));
        let third = ev(&f, &msg("1700000009.000300", Some("1700000000.000100"), "also offline"));
        *f.history.lock().unwrap() = vec![first, second, third];
        assert_eq!(resume(&st.db, &f, &b).await.unwrap(), 2);
        assert_eq!(resume(&st.db, &f, &b).await.unwrap(), 0);
        assert_eq!(events(&st, "channel.message.received"), 3);
        assert_eq!(find_binding(&st.db, "slack", &b.conversation).unwrap().last_inbound.as_deref(), Some("1700000009.000300"));
    }

    #[tokio::test]
    async fn read_only_bindings_and_missing_bindings_refuse_to_post() {
        let st = setup("ro").await;
        let f = Fake::default();
        let req = SendReq { text: "x".into(), ..Default::default() };
        assert_eq!(send(&st.db, &f, "user-a", "th-1", &req).await.unwrap(), SendOutcome::NoBinding);
        let b = bound(&st, &f);
        st.db.connect().unwrap().execute("UPDATE channel_conversation_bindings SET read_only=1 WHERE id=?1", params![b.id]).unwrap();
        assert_eq!(send(&st.db, &f, "user-a", "th-1", &req).await.unwrap(), SendOutcome::ReadOnly);
    }

    // ---- Telegram Managed Bots onboarding (phase 1 backend)

    use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
    use ed25519_dalek::{Signature, Signer, SigningKey};
    use sha2::Digest as _;
    use tower::ServiceExt as _;

    /// Answers every HTTP call with a canned body — the managed delivery only
    /// makes the getMe confirmation call through this seam.
    struct JsonHttp(crate::channel_transports::HttpResp);

    #[async_trait]
    impl crate::channel_transports::HttpSend for JsonHttp {
        async fn post_json(&self, _req: crate::channel_transports::HttpReq) -> Result<crate::channel_transports::HttpResp, String> {
            Ok(self.0.clone())
        }
        async fn get_json(&self, _url: &str) -> Result<crate::channel_transports::HttpResp, String> {
            Ok(self.0.clone())
        }
    }

    fn telegram_me_http() -> JsonHttp {
        JsonHttp(crate::channel_transports::HttpResp {
            status: 200,
            body: json!({ "ok": true, "result": { "id": 555123, "is_bot": true, "first_name": "Acme Support", "username": "acme_support_bot" } }),
        })
    }

    /// Stands in for cloud-api's `GET /api/v1/auth/dp-jwks`.
    struct DpJwksServer {
        url: String,
    }

    fn dp_kid(signing: &SigningKey) -> String {
        URL_SAFE_NO_PAD.encode(sha2::Sha256::digest(signing.verifying_key().to_bytes()))
    }

    fn dp_jwks_server(signing: &SigningKey) -> DpJwksServer {
        let body = json!({
            "keys": [{
                "kty": "OKP",
                "use": "sig",
                "alg": "EdDSA",
                "crv": "Ed25519",
                "kid": dp_kid(signing),
                "x": URL_SAFE_NO_PAD.encode(signing.verifying_key().to_bytes()),
            }],
        })
        .to_string();
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let listener = tokio::net::TcpListener::from_std(listener).unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move {
            let app = axum::Router::new().route(
                "/api/v1/auth/dp-jwks",
                axum::routing::get(move || {
                    let body = body.clone();
                    async move { axum::Json(serde_json::from_str::<Value>(&body).unwrap()) }
                }),
            );
            let _ = axum::serve(listener, app).await;
        });
        DpJwksServer { url }
    }

    /// Mint a data-plane JWT the way allternit-cloud-api does.
    fn dp_mint(signing: &SigningKey, user_id: &str) -> String {
        let header = URL_SAFE_NO_PAD.encode(
            serde_json::to_string(&json!({ "alg": "EdDSA", "typ": "JWT", "kid": dp_kid(signing) })).unwrap(),
        );
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs();
        let payload = URL_SAFE_NO_PAD.encode(
            serde_json::to_string(&crate::auth_dp_jwt::DataPlaneClaims {
                iss: "allternit-cloud-api".into(),
                sub: user_id.into(),
                aud: "rt_node_1".into(),
                iat: now,
                nbf: now,
                exp: now + 600,
                scope: "runtime:execute".into(),
                jti: uuid::Uuid::new_v4().to_string(),
            })
            .unwrap(),
        );
        let signature: Signature = signing.sign(format!("{header}.{payload}").as_bytes());
        format!("{header}.{payload}.{}", URL_SAFE_NO_PAD.encode(signature.to_bytes()))
    }

    async fn managed_state(tag: &str, server: &DpJwksServer) -> Arc<AppState> {
        let dir = std::env::temp_dir().join(format!("allternit-chan-{tag}-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let base = crate::test_helpers::app_state(&dir).await;
        let base = Arc::into_inner(base).expect("fresh app_state has one owner");
        Arc::new(AppState {
            dp_jwks: crate::auth_dp_jwt::DataPlaneJwks::new(
                format!("{}/api/v1/auth/dp-jwks", server.url),
                "allternit-cloud-api".into(),
                None,
            ),
            ..base
        })
    }

    #[tokio::test]
    async fn managed_delivery_connects_the_account_and_switches_the_bot_on() {
        let signing = SigningKey::from_bytes(&[7u8; 32]);
        let server = dp_jwks_server(&signing);
        let st = managed_state("managed", &server).await;
        st.db.connect().unwrap().execute(
            "INSERT INTO agents (id, user_id, name, model, provider, is_bot, config) VALUES ('bot-1','user_123','assistant','m','p',1,'{}')",
            [],
        ).unwrap();

        let response = telegram_managed_connect(
            &st,
            "user_123",
            ManagedConnectBody {
                bot_token: "555123:AAHchild".into(),
                allternit_bot_id: "bot-1".into(),
                pair_nonce: "nonce-1".into(),
                onboarding_id: "onb-9".into(),
            },
            &telegram_me_http(),
        )
        .await;
        assert_eq!(response.status(), StatusCode::OK);
        let body = response.into_body();
        let bytes = http_body_util::BodyExt::collect(body).await.unwrap().to_bytes();
        let body: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(body["ok"], true);
        assert_eq!(body["account"]["handle"], "acme_support_bot");

        let c = st.db.connect().unwrap();
        let (aid, nonce, onboarding, state): (String, String, String, String) = c
            .query_row(
                "SELECT id, COALESCE(pair_nonce,''), COALESCE(pair_onboarding_id,''), state FROM provider_account_bindings WHERE owner='user_123' AND vendor='telegram'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .unwrap();
        assert!(!aid.is_empty());
        assert_eq!((nonce.as_str(), onboarding.as_str(), state.as_str()), ("nonce-1", "onb-9", "CONNECTED"));
        let (bot, is_default): (String, i64) = c
            .query_row("SELECT bot_id, is_default FROM channel_account_bots WHERE account_id=?1", params![aid], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap();
        assert_eq!((bot.as_str(), is_default), ("bot-1", 1), "the wizard's bot is the default on the new connection");
    }

    #[tokio::test]
    async fn managed_delivery_requires_the_callers_bot() {
        let signing = SigningKey::from_bytes(&[7u8; 32]);
        let server = dp_jwks_server(&signing);
        let st = managed_state("managed-other", &server).await;
        // bot-1 belongs to someone else — the delivery must not switch it on.
        st.db.connect().unwrap().execute(
            "INSERT INTO agents (id, user_id, name, model, provider, is_bot, config) VALUES ('bot-1','someone-else','assistant','m','p',1,'{}')",
            [],
        ).unwrap();
        let response = telegram_managed_connect(
            &st,
            "user_123",
            ManagedConnectBody {
                bot_token: "555123:AAHchild".into(),
                allternit_bot_id: "bot-1".into(),
                pair_nonce: "nonce-1".into(),
                onboarding_id: "onb-9".into(),
            },
            &telegram_me_http(),
        )
        .await;
        assert_eq!(response.status(), StatusCode::NOT_FOUND);
        let n: i64 = st.db.connect().unwrap().query_row("SELECT COUNT(*) FROM channel_account_bots", [], |r| r.get(0)).unwrap();
        assert_eq!(n, 0);
    }

    const MANAGED_PATH: &str = "/api/v1/gateway/channel-accounts/telegram/managed";
    const RELAY_TOKEN: &str = "runtime-device-token";

    fn relay_secret() -> Arc<dyn crate::relay_auth::RelaySecret> {
        Arc::new(crate::relay_auth::StaticRelaySecret { token: RELAY_TOKEN.into(), owner: "user_123".into() })
    }

    #[tokio::test]
    async fn managed_public_route_accepts_only_valid_dp_jwts() {
        let signing = SigningKey::from_bytes(&[7u8; 32]);
        let server = dp_jwks_server(&signing);
        let st = managed_state("managed-auth", &server).await;
        let app = telegram_managed_public_router_with(relay_secret()).with_state(st);
        let body = r#"{"botToken":"555123:AAHchild","allternitBotId":"bot-1","pairNonce":"nonce-1","onboardingId":"onb-9"}"#;

        let send = |authz: Option<String>| {
            let app = app.clone();
            let body = body.to_string();
            async move {
                let mut builder = axum::http::Request::builder()
                    .method("POST")
                    .uri(MANAGED_PATH)
                    .header("content-type", "application/json");
                if let Some(authz) = authz {
                    builder = builder.header("authorization", authz);
                }
                for (k, v) in crate::relay_auth::signed_headers(RELAY_TOKEN, "user_123", "POST", MANAGED_PATH, body.as_bytes()) {
                    builder = builder.header(k, v);
                }
                app.oneshot(builder.body(axum::body::Body::from(body)).unwrap()).await.unwrap()
            }
        };

        // No header / garbage / a Clerk-shaped prefix: all refused before any
        // Telegram or DB work.
        assert_eq!(send(None).await.status(), StatusCode::UNAUTHORIZED);
        assert_eq!(send(Some("Bearer garbage".into())).await.status(), StatusCode::UNAUTHORIZED);
        assert_eq!(send(Some("Bearer at-clerk-token".into())).await.status(), StatusCode::UNAUTHORIZED);
        // Signed by an unknown key: refused.
        let other = SigningKey::from_bytes(&[9u8; 32]);
        assert_eq!(send(Some(format!("Bearer {}", dp_mint(&other, "user_123")))).await.status(), StatusCode::UNAUTHORIZED);
        // A valid JWT for a different user than the signed owner: refused.
        let wrong_owner = dp_mint(&signing, "user_999");
        assert_eq!(send(Some(format!("Bearer {wrong_owner}"))).await.status(), StatusCode::FORBIDDEN);
    }

    #[tokio::test]
    async fn managed_public_route_requires_the_relay_signature() {
        let signing = SigningKey::from_bytes(&[7u8; 32]);
        let server = dp_jwks_server(&signing);
        let st = managed_state("managed-sig", &server).await;
        let app = telegram_managed_public_router_with(relay_secret()).with_state(st);
        let body: &'static str = r#"{"botToken":"555123:AAHchild","allternitBotId":"bot-1","pairNonce":"nonce-1"}"#;
        let jwt = format!("Bearer {}", dp_mint(&signing, "user_123"));
        let post = |sign_as: Option<(&'static str, &'static str)>, body: &'static str| {
            let app = app.clone();
            let (jwt, body) = (jwt.clone(), body.to_string());
            async move {
                let mut b = axum::http::Request::builder().method("POST").uri(MANAGED_PATH).header("authorization", jwt);
                if let Some((token, owner)) = sign_as {
                    for (k, v) in crate::relay_auth::signed_headers(token, owner, "POST", MANAGED_PATH, body.as_bytes()) {
                        b = b.header(k, v);
                    }
                }
                app.oneshot(b.body(axum::body::Body::from(body)).unwrap()).await.unwrap().status()
            }
        };
        // A valid data-plane JWT alone is not enough: unsigned, wrong key and
        // wrong owner are all 401 before any Telegram or DB work.
        assert_eq!(post(None, body).await, StatusCode::UNAUTHORIZED);
        assert_eq!(post(Some(("another-token", "user_123")), body).await, StatusCode::UNAUTHORIZED);
        assert_eq!(post(Some((RELAY_TOKEN, "user_999")), body).await, StatusCode::UNAUTHORIZED);
        // Unconfigured runtime: signed requests answer 503.
        let none = telegram_managed_public_router_with(Arc::new(crate::relay_auth::UnconfiguredRelaySecret)).with_state(managed_state("managed-sig2", &server).await);
        let (k, v) = (crate::relay_auth::signed_headers(RELAY_TOKEN, "user_123", "POST", MANAGED_PATH, body.as_bytes()), jwt.clone());
        let mut b = axum::http::Request::builder().method("POST").uri(MANAGED_PATH).header("authorization", v);
        for (name, value) in k {
            b = b.header(name, value);
        }
        assert_eq!(none.oneshot(b.body(axum::body::Body::from(body.to_string())).unwrap()).await.unwrap().status(), StatusCode::SERVICE_UNAVAILABLE);
    }

    #[tokio::test]
    async fn managed_public_route_authenticates_before_touching_telegram() {
        let signing = SigningKey::from_bytes(&[7u8; 32]);
        let server = dp_jwks_server(&signing);
        let st = managed_state("managed-relay", &server).await;
        st.db.connect().unwrap().execute(
            "INSERT INTO agents (id, user_id, name, model, provider, is_bot, config) VALUES ('bot-1','user_123','assistant','m','p',1,'{}')",
            [],
        ).unwrap();
        let app = telegram_managed_public_router_with(relay_secret()).with_state(st);
        let token = dp_mint(&signing, "user_123");
        // A syntactically invalid token fails validation BEFORE any Telegram
        // call, so this route-level test stays offline; combined with the
        // JsonHttp test above it pins the whole chain: route → DP-JWT auth →
        // user provisioning → account connect.
        let body = r#"{"botToken":"not a token","allternitBotId":"bot-1","pairNonce":"nonce-1","onboardingId":"onb-9"}"#;
        let mut request = axum::http::Request::builder()
            .method("POST")
            .uri(MANAGED_PATH)
            .header("content-type", "application/json")
            .header("authorization", format!("Bearer {token}"));
        for (k, v) in crate::relay_auth::signed_headers(RELAY_TOKEN, "user_123", "POST", MANAGED_PATH, body.as_bytes()) {
            request = request.header(k, v);
        }
        let response = app.oneshot(request.body(axum::body::Body::from(body)).unwrap()).await.unwrap();
        assert_eq!(response.status(), StatusCode::BAD_REQUEST, "authenticated, then refused the malformed token offline");
    }

    #[tokio::test]
    async fn managed_available_is_false_without_a_configured_cloud() {
        let _cloud_url = crate::test_helpers::cloud_url_env(None);
        let st = setup("avail").await;
        let response = telegram_managed_available_h(State(st)).await;
        let bytes = http_body_util::BodyExt::collect(response.into_body()).await.unwrap().to_bytes();
        assert_eq!(serde_json::from_slice::<Value>(&bytes).unwrap(), json!({ "available": false }));
    }

    // ------------------------------------------------ unified channel API (spec allternit-unified-channel-api)

    fn add_thread(st: &Arc<AppState>, owner: &str, bot: &str, thread: &str) {
        let c = st.db.connect().unwrap();
        c.execute("INSERT OR IGNORE INTO agents (id, user_id, name, model, provider, is_bot, config) VALUES (?1,?2,'b','m','p',1,'{}')", params![bot, owner]).unwrap();
        c.execute(
            "INSERT INTO bot_threads (id, user_id, bot_id, title, status, last_activity_at, created_at, updated_at) VALUES (?1,?2,?3,'T','working','2026-01-01T00:00:00Z','2026-01-01T00:00:00Z','2026-01-01T00:00:00Z')",
            params![thread, owner, bot],
        )
        .unwrap();
    }

    fn tg(chat: &str) -> Inbound {
        Inbound {
            kind: InboundKind::Message, workspace: None, channel: chat.into(), conversation: format!("telegram:{chat}"), thread: None, remote_id: format!("{chat}:1"),
            message_id: "1".into(), text: Some("hi".into()), user: Some(chat.into()), reaction: None, added: None, cursor: Some("1".into()), own: false,
        }
    }

    #[tokio::test]
    async fn the_same_conversation_key_never_routes_to_another_owner_or_connection() {
        let st = setup("scope").await;
        add_thread(&st, "user-b", "bot-b", "th-b");
        add_thread(&st, "user-a", "bot-2", "th-a2");
        // One Telegram person DMs two owners' bots: both chats are keyed by the person's id.
        let e = tg("4242");
        let a = ensure_binding_on(&st.db, "user-a", "th-1", "telegram", &e, Some("acct-a")).unwrap();
        let b = ensure_binding_on(&st.db, "user-b", "th-b", "telegram", &e, Some("acct-b")).unwrap();
        assert_ne!(a.id, b.id);
        assert_eq!((b.owner.as_str(), b.thread_id.as_str()), ("user-b", "th-b"));
        assert_eq!(find_binding_for(&st.db, "user-b", Some("acct-b"), "telegram", &e.conversation).unwrap().id, b.id);
        assert!(find_binding_for(&st.db, "user-c", None, "telegram", &e.conversation).is_none());
        // Owner B's message is recorded on B's thread only.
        assert_eq!(record_inbound(&st.db, &b, &e).unwrap(), Recorded::New);
        let on_a: i64 = st.db.connect().unwrap().query_row("SELECT COUNT(*) FROM channel_message_log WHERE binding_id = ?1", params![a.id], |r| r.get(0)).unwrap();
        assert_eq!(on_a, 0);
        // Two connections of one owner (two Telegram bots) keep separate conversations.
        let a2 = ensure_binding_on(&st.db, "user-a", "th-a2", "telegram", &e, Some("acct-a2")).unwrap();
        assert_ne!(a2.id, a.id);
        assert_eq!(ensure_binding_on(&st.db, "user-a", "th-1", "telegram", &e, Some("acct-a")).unwrap().id, a.id);
    }

    #[tokio::test]
    async fn a_binding_made_before_connections_were_recorded_adopts_the_connection_it_hears_from() {
        let st = setup("adopt").await;
        let e = tg("77");
        st.db
            .connect()
            .unwrap()
            .execute(
                "INSERT INTO channel_conversation_bindings (id, owner, thread_id, provider, external_channel_id, external_conversation_id, created_at, updated_at) VALUES ('ccb-old','user-a','th-1','telegram','77','telegram:77','2026-01-01','2026-01-01')",
                [],
            )
            .unwrap();
        let b = ensure_binding_on(&st.db, "user-a", "th-1", "telegram", &e, Some("acct-a")).unwrap();
        assert_eq!((b.id.as_str(), b.account.as_deref()), ("ccb-old", Some("acct-a")));
        let n: i64 = st.db.connect().unwrap().query_row("SELECT COUNT(*) FROM channel_conversation_bindings", [], |r| r.get(0)).unwrap();
        assert_eq!(n, 1, "no duplicate conversation");
    }

    #[tokio::test]
    async fn a_rate_limited_send_posts_nothing_and_the_same_correlation_id_can_retry() {
        let st = setup("rl").await;
        let f = Fake::default();
        bound(&st, &f);
        *f.mode.lock().unwrap() = "ratelimit";
        let req = SendReq { text: "hello".into(), correlation_id: Some("c-rl".into()), ..Default::default() };
        assert_eq!(send(&st.db, &f, "user-a", "th-1", &req).await.unwrap(), SendOutcome::RateLimited { retry_after_secs: Some(3), correlation_id: "c-rl".into() });
        assert_eq!(delivery_status(&st.db, "user-a", "th-1", "c-rl").unwrap()["state"], "rate_limited");
        *f.mode.lock().unwrap() = "ok";
        assert!(matches!(send(&st.db, &f, "user-a", "th-1", &req).await.unwrap(), SendOutcome::Sent { .. }));
        let st_now = delivery_status(&st.db, "user-a", "th-1", "c-rl").unwrap();
        assert_eq!(st_now["state"], "confirmed");
        assert!(st_now["delivery"].is_null(), "accepted is not a delivery receipt");
        // Another owner can't read it.
        assert!(delivery_status(&st.db, "user-b", "th-1", "c-rl").is_none());
    }

    #[tokio::test]
    async fn sends_cut_off_by_a_restart_become_unconfirmed_once() {
        let st = setup("recover").await;
        let f = Fake::default();
        let b = bound(&st, &f);
        st.db
            .connect()
            .unwrap()
            .execute(
                "INSERT INTO channel_message_log (id, owner, binding_id, thread_id, direction, kind, correlation_id, state, detail_json, created_at, updated_at) VALUES ('cml-x','user-a',?1,'th-1','outbound','message','c-x','pending','{\"text\":\"hi\"}','t','t')",
                params![b.id],
            )
            .unwrap();
        assert_eq!(recover_interrupted_sends(&st.db), 1);
        assert_eq!(recover_interrupted_sends(&st.db), 0);
        assert_eq!(delivery_status(&st.db, "user-a", "th-1", "c-x").unwrap()["state"], "unconfirmed");
        assert_eq!(events(&st, "channel.message.pending"), 1);
        // A retry with that correlation id reports it; it is never re-posted.
        let r = send(&st.db, &f, "user-a", "th-1", &SendReq { text: "hi".into(), correlation_id: Some("c-x".into()), ..Default::default() }).await.unwrap();
        assert!(matches!(r, SendOutcome::Replay { ref state, .. } if state == "unconfirmed"));
        assert!(f.posted.lock().unwrap().is_empty());
    }

    #[test]
    fn rate_limit_waits_are_read_from_each_platforms_body() {
        let secs = |v: Value| match PostError::rate_limited(&v) {
            PostError::RateLimited { retry_after_secs, .. } => retry_after_secs,
            other => panic!("{other:?}"),
        };
        assert_eq!(secs(json!({ "retry_after": 1.2 })), Some(2)); // Discord
        assert_eq!(secs(json!({ "parameters": { "retry_after": 30 } })), Some(30)); // Telegram
        assert_eq!(secs(json!({ "retryAfter": "5" })), Some(5));
        assert_eq!(secs(json!({ "error": "ratelimited" })), None); // Slack: header only
    }

    #[tokio::test]
    async fn an_adapter_without_replay_says_so_instead_of_reporting_nothing_missed() {
        struct NoReplay;
        #[async_trait]
        impl ChannelTransport for NoReplay {
            fn provider(&self) -> &'static str {
                "slack"
            }
            fn verify(&self, _s: &str, _h: &HeaderMap, _b: &[u8]) -> Result<(), String> {
                Ok(())
            }
            fn normalize(&self, _p: &Value) -> Vec<Inbound> {
                vec![]
            }
            fn identity(&self, r: Option<&str>) -> Identity {
                Identity { id: r.map(str::to_string), exact: true }
            }
            async fn post(&self, _o: &Outbound) -> Result<Receipt, PostError> {
                Err(PostError::Rejected("no".into()))
            }
        }
        let st = setup("noreplay").await;
        let b = bound(&st, &Fake::default());
        assert!(!NoReplay.capabilities().history);
        assert_eq!(resume(&st.db, &NoReplay, &b).await.unwrap_err(), HISTORY_UNSUPPORTED);
        assert_eq!(NoReplay.fetch_since("C1", None, None).await.unwrap_err(), HISTORY_UNSUPPORTED);
    }
}
