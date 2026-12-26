//! Kept messages and room posts arriving from the cloud (contracts/agent-rooms).
//!
//! `POST /bot-routing/deliver-batch` (cloud only) brings up to [`BATCH_MAX_ITEMS`]
//! items or [`BATCH_MAX_BYTES`] of text for one session or app bot. One batch is one
//! `agent_hops` row and one delivery:
//!
//! 1. **Dedupe** on (target, item id), `message_items`: an item that already landed,
//!    in this batch or an earlier one, is answered from its hop and not sent again. An
//!    item whose hop died at `stored` is sent again.
//! 2. **Loop guard**: a full pair answers 429 with `Retry-After` and records nothing, so
//!    the cloud sends the same batch later. It is delayed, never dropped.
//! 3. **Deliver**: a live session gets one `live_delivery::batch_envelope` in which every
//!    item keeps its author, trust, fence and rules. An app bot runs a turn through
//!    `bot_routing::route_traced`; when its hop reaches `answered` the reply is posted to
//!    the room ([`post_answers`]), except "(pass)".
//! 4. **Receipts**: later states (`delivered`, `read`, …) go up with the heartbeat
//!    ([`pending_receipts`], [`mark_reported`]).
//!
//! `trust: "owner"` holds only when the author is the owner of this computer; the runtime
//! checks it again and labels everyone else `team`.

use std::future::Future;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use axum::{
    body::Bytes,
    extract::{Extension, State},
    http::{header::RETRY_AFTER, StatusCode},
    response::{IntoResponse, Response},
    routing::post,
    Json, Router,
};
use allternit_factory_engine::agents::live_delivery::{self as live, BatchIn, BatchItemIn, BatchRoomIn, LiveSession};
use allternit_factory_engine::send::{Delivery, SendRequest};
use chrono::{SecondsFormat, Utc};
use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::agent_rooms_proxy::{HttpRooms, RoomCloud};
use crate::auth::{AuthUser, INTERNAL_SERVICE_USER_ID};
use crate::bot_routing::{self, Caller, GizziRouter, HopCtx, LiveTarget, RosterBot, RouteError, RouteRuntime, SESSION_NOT_HERE};
use crate::db::DbHandle;
use crate::netops::hops::{self, Admit, BatchAdmit, HopIn};
use crate::netops::provenance::{self, Trust};
use crate::thread_routes::ThreadRuntime;
use crate::AppState;

/// What this runtime tells the cloud it can do (heartbeat `features`).
pub const FEATURES: [&str; 1] = ["batch_v1"];
pub const BATCH_MAX_ITEMS: usize = 20;
/// Item text only; JSON and fences are extra.
pub const BATCH_MAX_BYTES: usize = live::MAX_BODY;
/// An app bot's reply that is not posted to the room.
const PASS: &str = "(pass)";
/// Seconds the cloud waits before it tries a bot that is still on its last turn.
const BUSY_RETRY_SECS: i64 = 60;
/// Items are remembered longer than the cloud can keep a message.
const ITEM_MEMORY_DAYS: i64 = 30;
/// Tries at posting a bot's answer, at most 15 min apart (about a day).
const ANSWER_MAX_ATTEMPTS: i64 = 100;
const RECEIPTS_PER_BEAT: usize = 100;
/// The heartbeat holds 64 KiB in all; receipts past this wait for the next one.
const RECEIPT_BYTES_PER_BEAT: usize = 16 * 1024;

pub fn room_delivery_router() -> Router<Arc<AppState>> {
    Router::new().route("/bot-routing/deliver-batch", post(deliver_batch_route))
}

// ─── Request ────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AuthorKind {
    Person,
    Agent,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Author {
    pub kind: AuthorKind,
    pub user_id: String,
    pub display: String,
    /// The live session it came from: the agent's own, or the one a person's message was
    /// sent from (the cloud checked it is theirs). It never changes the trust.
    #[serde(default)]
    pub address: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SentTrust {
    Owner,
    Team,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BatchItem {
    /// Message id or post id.
    pub id: String,
    pub author: Author,
    pub trust: SentTrust,
    pub text: String,
    pub created_at: String,
    #[serde(default)]
    pub reply_to: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RoomRef {
    pub room_id: String,
    pub name: String,
    /// The receiving member.
    pub member_id: String,
    #[serde(default)]
    pub older_count: u64,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BatchBody {
    pub idempotency_key: String,
    pub target: String,
    /// The session it was written to; another one at the same address is second choice.
    #[serde(default)]
    pub session_id: Option<String>,
    #[serde(default)]
    pub room: Option<RoomRef>,
    pub items: Vec<BatchItem>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct BatchError {
    pub status: StatusCode,
    pub message: String,
    pub retry_after: Option<i64>,
}

impl BatchError {
    fn bad(message: &str) -> Self {
        Self { status: StatusCode::BAD_REQUEST, message: message.into(), retry_after: None }
    }
    fn wait(message: &str, secs: i64) -> Self {
        Self { status: StatusCode::TOO_MANY_REQUESTS, message: message.into(), retry_after: Some(secs) }
    }
    fn failed(message: String) -> Self {
        Self { status: StatusCode::BAD_GATEWAY, message, retry_after: None }
    }
}

impl IntoResponse for BatchError {
    fn into_response(self) -> Response {
        let mut r = (self.status, Json(json!({ "error": self.message }))).into_response();
        if let Some(secs) = self.retry_after {
            r.headers_mut().insert(RETRY_AFTER, secs.into());
        }
        r
    }
}

fn check(body: &BatchBody) -> Result<(), BatchError> {
    let id_ok = |s: &str| !s.trim().is_empty() && s.len() <= 200;
    if !id_ok(&body.idempotency_key) || body.items.iter().any(|i| !id_ok(&i.id)) {
        return Err(BatchError::bad("A batch and each of its items need an id of 1 to 200 characters."));
    }
    if !body.target.contains('/') {
        return Err(BatchError::bad("`target` must be person/session."));
    }
    if body.items.is_empty() || body.items.iter().any(|i| i.text.trim().is_empty()) {
        return Err(BatchError::bad("A batch needs at least one item, and every item needs text."));
    }
    if body.items.len() > BATCH_MAX_ITEMS || body.items.iter().map(|i| i.text.len()).sum::<usize>() > BATCH_MAX_BYTES {
        return Err(BatchError::bad("A batch holds at most 20 items or 64 KiB."));
    }
    Ok(())
}

/// `owner` only when the author owns this computer, whatever the sender claims.
fn trust_of(owner: &str, item: &BatchItem) -> Trust {
    if item.trust == SentTrust::Owner && item.author.user_id == owner {
        Trust::Owner
    } else {
        Trust::Team
    }
}

// ─── Items ──────────────────────────────────────────────────────────────────

/// Remember that `item_id` went to `target` (lowercase) on `hop_id`.
pub fn note_item(conn: &Connection, owner: &str, target: &str, item_id: &str, hop_id: &str) {
    let _ = conn.execute(
        "INSERT INTO message_items (owner, target, item_id, hop_id, created_at) VALUES (?1, ?2, ?3, ?4, ?5)
         ON CONFLICT (owner, target, item_id) DO UPDATE SET
             reported_rank = CASE WHEN hop_id = excluded.hop_id THEN reported_rank ELSE 0 END,
             hop_id = excluded.hop_id",
        params![owner, target, item_id, hop_id, now_ts()],
    );
}

fn now_ts() -> String {
    Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true)
}

/// `(hop id, hop state)` of an item seen before.
fn item_hop(conn: &Connection, owner: &str, target: &str, item_id: &str) -> Option<(String, String)> {
    conn.query_row(
        "SELECT h.id, h.state FROM message_items i JOIN agent_hops h ON h.id = i.hop_id WHERE i.owner = ?1 AND i.target = ?2 AND i.item_id = ?3",
        params![owner, target, item_id],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )
    .optional()
    .ok()
    .flatten()
}

/// The item landed, or is landing right now: don't send it again.
fn settled(conn: &Connection, owner: &str, target: &str, item_id: &str) -> bool {
    item_hop(conn, owner, target, item_id).is_some_and(|(hop, state)| !matches!(state.as_str(), "failed" | "refused" | "held") && !hops::stalled(conn, &hop))
}

/// A hop state in the contract's words.
fn wire_state(hop_state: &str) -> &str {
    match hop_state {
        "stored" => "queued",
        "answered" => "read",
        s => s,
    }
}

fn default_note(state: &str) -> &'static str {
    match state {
        "queued" => "Lands when the session next checks in.",
        "pushed" => "Waiting for the session to confirm.",
        "delivered" => "Delivered.",
        "read" => "Read.",
        "held" => "Held on that computer.",
        "refused" => "Refused on that computer.",
        _ => "Could not be delivered.",
    }
}

/// `DeliverBatchResponse`, read back from the hops. `sent` is the hop this call
/// delivered on; without one the whole answer is a replay.
fn answer(conn: &Connection, owner: &str, target: &str, body: &BatchBody, sent: Option<&str>) -> Value {
    let facts = |hop: &str| -> (String, String, String) {
        conn.query_row("SELECT state, tier, COALESCE(state_reason, '') FROM agent_hops WHERE id = ?1", params![hop], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?))
        })
        .map(|(state, tier, note)| {
            let state = wire_state(&state).to_string();
            let note = if note.is_empty() { default_note(&state).to_string() } else { note };
            (state, tier, note)
        })
        .unwrap_or_else(|_| ("failed".into(), "pull".into(), default_note("failed").into()))
    };
    let mut last_hop = None;
    let items: Vec<Value> = body
        .items
        .iter()
        .map(|i| {
            let hop = item_hop(conn, owner, target, &i.id).map(|(h, _)| h).unwrap_or_default();
            let (state, tier, note) = facts(&hop);
            let mut v = json!({ "id": i.id, "state": state, "tier": tier, "note": note });
            if sent != Some(hop.as_str()) {
                v["replayed"] = json!(true);
            }
            last_hop = Some(hop);
            v
        })
        .collect();
    let hop = sent.map(str::to_string).or(last_hop).unwrap_or_default();
    let (state, tier, note) = facts(&hop);
    let mut out = json!({ "hopId": hop, "state": state, "tier": tier, "note": note, "items": items });
    if sent.is_none() {
        out["replayed"] = json!(true);
    }
    out
}

/// Nothing is recorded, so the cloud can send the same batch again until it expires.
fn not_here(body: &BatchBody) -> Value {
    let items: Vec<Value> =
        body.items.iter().map(|i| json!({ "id": i.id, "state": "refused", "tier": "pull", "note": SESSION_NOT_HERE, "code": "session_not_here" })).collect();
    json!({ "hopId": null, "state": "refused", "tier": "pull", "note": SESSION_NOT_HERE, "code": "session_not_here", "items": items })
}

// ─── Target ─────────────────────────────────────────────────────────────────

/// The live sessions of this computer and the way into them. Production is [`EngineSessions`].
pub trait Sessions: Send + Sync {
    /// The session with this id, else the one at `address` (lowercase).
    fn find(&self, address: &str, session_id: Option<&str>) -> impl Future<Output = Option<LiveSession>> + Send;
    fn deliver(&self, owner: &str, live: &LiveTarget, sender: String, req: &SendRequest) -> impl Future<Output = Result<Delivery, String>> + Send;
}

pub struct EngineSessions {
    pub root: PathBuf,
}

/// Same session id first, then the same address.
fn pick(list: Vec<LiveSession>, address: &str, session_id: Option<&str>) -> Option<LiveSession> {
    let same = |s: &LiveSession| session_id.is_some_and(|id| !id.is_empty() && s.session_id == id);
    let at = list.iter().position(same).or_else(|| list.iter().position(|s| s.address.to_lowercase() == address))?;
    list.into_iter().nth(at)
}

impl Sessions for EngineSessions {
    async fn find(&self, address: &str, session_id: Option<&str>) -> Option<LiveSession> {
        let (address, id) = (address.to_string(), session_id.map(str::to_string));
        // Discovery reads session files and the process table.
        tokio::task::spawn_blocking(move || pick(live::lookup()?.list(), &address, id.as_deref())).await.ok().flatten()
    }
    async fn deliver(&self, owner: &str, live: &LiveTarget, sender: String, req: &SendRequest) -> Result<Delivery, String> {
        bot_routing::send_to_live(&self.root, owner, live, sender, req).await
    }
}

enum Found {
    Live { to: LiveTarget, to_id: String, note: Option<&'static str> },
    Bot(RosterBot),
}

/// A live session, else one of the owner's bots at `person/<id, handle or name>`.
async fn resolve<S: Sessions>(db: &DbHandle, sessions: &S, owner: &str, target: &str, session_id: Option<&str>) -> Option<Found> {
    if let Some(s) = sessions.find(target, session_id).await {
        let moved = session_id.is_some_and(|id| !id.is_empty() && id != s.session_id);
        let to_id = s.address.clone();
        return Some(Found::Live { to: LiveTarget::Session(s), to_id, note: moved.then_some("sent to an earlier session in this folder") });
    }
    let want = target.rsplit('/').next()?;
    let slug = |s: &str| s.trim().trim_start_matches('@').to_lowercase().replace(' ', "-");
    let bot = bot_routing::roster(db, owner, "")
        .into_iter()
        .find(|b| b.id.to_lowercase() == want || b.handle.as_deref().is_some_and(|h| slug(h) == want) || slug(&b.name) == want)?;
    Some(match bot_routing::terminal_agent(db, owner, &bot.id) {
        Some(agent) => Found::Live { to_id: bot.id.clone(), to: LiveTarget::Terminal { bot_id: bot.id, name: bot.name, agent }, note: None },
        None => Found::Bot(bot),
    })
}

// ─── Delivery ───────────────────────────────────────────────────────────────

/// The other end of the pair the loop guard counts: the one author, else the room.
fn from_id(body: &BatchBody, items: &[&BatchItem]) -> String {
    let id = |a: &Author| a.address.clone().filter(|_| a.kind == AuthorKind::Agent).map_or_else(|| a.user_id.clone(), |a| a.to_lowercase());
    let first = id(&items[0].author);
    if items.iter().all(|i| id(&i.author) == first) {
        return first;
    }
    body.room.as_ref().map_or_else(|| "team".into(), |r| format!("room:{}", r.room_id))
}

enum Plan {
    /// Everything landed before; answer from the records.
    Replay,
    Wait(i64),
    Go(String),
}

/// Admit the batch and remember its items in one write, so a crash after it leaves a
/// hop the next retry can take up.
fn plan(db: &DbHandle, hop: &HopIn, target: &str, items: &[&BatchItem]) -> Result<Plan, String> {
    let mut conn = db.connect().map_err(|e| e.to_string())?;
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate).map_err(|e| e.to_string())?;
    // Another request may have taken them since the first look.
    if items.iter().all(|i| settled(&tx, &hop.owner, target, &i.id)) {
        return Ok(Plan::Replay);
    }
    let (hop_id, go) = match hops::admit_batch(&tx, hop) {
        BatchAdmit::Wait(secs) => return Ok(Plan::Wait(secs)),
        BatchAdmit::Hop(Admit::Go { hop_id, .. }) => (hop_id, true),
        BatchAdmit::Hop(Admit::Replay { hop_id, .. }) => {
            let again = hops::reclaim(&tx, &hop_id);
            (hop_id, again)
        }
        BatchAdmit::Hop(Admit::Held { hop_id, .. }) => (hop_id, false),
    };
    for i in items {
        note_item(&tx, &hop.owner, target, &i.id, &hop_id);
    }
    tx.commit().map_err(|e| e.to_string())?;
    Ok(if go { Plan::Go(hop_id) } else { Plan::Replay })
}

/// One text for the whole batch.
fn render(db: &DbHandle, owner: &str, hop_id: &str, body: &BatchBody, items: &[&BatchItem], note: Option<&str>, closing: &str) -> String {
    let source = if body.room.is_some() { "room" } else { "team" };
    let conn = db.connect().ok();
    let fenced: Vec<(Trust, String)> = items
        .iter()
        .map(|i| {
            let (trust, text) = (trust_of(owner, i), i.text.trim());
            match &conn {
                Some(c) => {
                    let label = provenance::label(c, &format!("hop:{hop_id}"), trust, source, &i.author.user_id, text);
                    (label.trust, provenance::fence(text, &label))
                }
                None => (trust, text.to_string()),
            }
        })
        .collect();
    let parts: Vec<BatchItemIn> = items
        .iter()
        .zip(&fenced)
        .map(|(i, (trust, text))| BatchItemIn {
            id: &i.id,
            display: &i.author.display,
            address: i.author.address.as_deref(),
            // Sent from their session: the session wrote it, so it never reads as typed by them.
            person: i.author.kind == AuthorKind::Person && i.author.address.is_none(),
            trust: trust.as_str(),
            reply_to: i.reply_to.as_deref(),
            at: &i.created_at,
            body: text,
        })
        .collect();
    live::batch_envelope(&BatchIn {
        hop_id,
        room: body.room.as_ref().map(|r| BatchRoomIn { id: &r.room_id, name: &r.name, member_id: &r.member_id, older: r.older_count }),
        note,
        items: &parts,
        closing,
    })
}

/// A room turn's late reply goes to the room ([`post_answers`]), not to a caller's chat.
struct NoReport<R>(Arc<R>);

impl<R: RouteRuntime> ThreadRuntime for NoReport<R> {
    async fn create_session(&self, bot_id: &str, bot_name: &str, title: &str, canonical: bool, thread_id: &str) -> Result<String, String> {
        self.0.create_session(bot_id, bot_name, title, canonical, thread_id).await
    }
    async fn seed(&self, session_id: &str, text: &str) -> Result<(), String> {
        self.0.seed(session_id, text).await
    }
    async fn restrict(&self, session_id: &str, rules: Value) -> Result<(), String> {
        self.0.restrict(session_id, rules).await
    }
    async fn handoff(&self, session_id: &str, reason: &str, context: &str, baton: Option<Value>) -> Result<(String, Value), String> {
        self.0.handoff(session_id, reason, context, baton).await
    }
}

impl<R: RouteRuntime> RouteRuntime for NoReport<R> {
    async fn send_turn(&self, session_id: &str, bot_id: &str, text: &str) -> Result<String, String> {
        self.0.send_turn(session_id, bot_id, text).await
    }
    async fn report(&self, _session_id: &str, _text: &str) -> Result<(), String> {
        Ok(())
    }
}

/// Deliver one batch for `owner`. `Ok` is a `DeliverBatchResponse` for every outcome,
/// refusals included; `Err` is a request that could not be tried, or must wait.
pub async fn deliver_batch<S: Sessions, R: RouteRuntime>(db: &DbHandle, sessions: &S, rt: Arc<R>, owner: &str, body: &BatchBody) -> Result<Value, BatchError> {
    check(body)?;
    let db_err = |e: rusqlite::Error| BatchError::failed(e.to_string());
    let target = body.target.trim().to_lowercase();
    let reply = |sent: Option<&str>| db.connect().map(|c| answer(&c, owner, &target, body, sent)).map_err(db_err);
    let fresh: Vec<&BatchItem> = {
        let conn = db.connect().map_err(db_err)?;
        body.items.iter().filter(|i| !settled(&conn, owner, &target, &i.id)).collect()
    };
    // Before looking for the session: a retry of what landed is answered even if it closed since.
    if fresh.is_empty() {
        return reply(None);
    }
    let Some(found) = resolve(db, sessions, owner, &target, body.session_id.as_deref()).await else {
        return Ok(not_here(body));
    };
    let from = from_id(body, &fresh);
    let caller = Caller {
        bot_id: from.clone(),
        user_id: owner.to_string(),
        name: body.room.as_ref().map_or_else(|| fresh[0].author.display.clone(), |r| format!("the room \"{}\"", r.name)),
        // One thread per room, or per author, for each app bot.
        session_id: body.room.as_ref().map_or_else(|| format!("team:{from}"), |r| format!("room:{}", r.room_id)),
        thread_id: None,
        project_id: None,
    };
    if let Found::Bot(bot) = &found {
        if bot_routing::is_busy(db, &caller, &bot.id) {
            return Err(BatchError::wait(&format!("{} is still working on the last batch.", bot.name), BUSY_RETRY_SECS));
        }
    }
    let hop = HopIn {
        owner: owner.to_string(),
        via: if body.room.is_some() { "room".into() } else { "team_batch".into() },
        from_kind: "team".into(),
        from_id: from.clone(),
        to_bot_id: match &found {
            Found::Live { to_id, .. } => to_id.clone(),
            Found::Bot(b) => b.id.clone(),
        },
        thread_id: None,
        idempotency_key: Some(body.idempotency_key.clone()),
        traceparent: None,
        text: fresh.iter().map(|i| i.text.as_str()).collect::<Vec<_>>().join("\n"),
    };
    let hop_id = match plan(db, &hop, &target, &fresh).map_err(BatchError::failed)? {
        Plan::Replay => return reply(None),
        Plan::Wait(secs) => return Err(BatchError::wait("Held: this pair is at its message limit. Send it again later.", secs)),
        Plan::Go(id) => id,
    };
    let _running = hops::InFlight::new(&hop_id);
    match found {
        Found::Live { to, note, .. } => {
            let closing = if body.room.is_some() {
                "Answer in the room with post_to_room if you have something to add. Otherwise post nothing."
            } else {
                ""
            };
            let shown = body.room.as_ref().map_or_else(|| fresh[0].author.display.clone(), |r| r.name.clone());
            let req = SendRequest {
                to: match &to {
                    LiveTarget::Session(s) => s.address.clone(),
                    LiveTarget::Terminal { agent, .. } => agent.clone(),
                },
                text: render(db, owner, &hop_id, body, &fresh, note, closing),
                hop_id: Some(hop_id.clone()),
                from_address: Some(shown.clone()),
                from_person: Some(shown),
                fenced: true,
                framed: true,
                ..Default::default()
            };
            let sent = sessions.deliver(owner, &to, format!("team:{from}"), &req).await;
            bot_routing::finish_live(db, &hop_id, sent).map_err(BatchError::failed)?;
        }
        Found::Bot(bot) => {
            let closing = match &body.room {
                Some(_) => format!("Your reply is posted in the room. If you have nothing to add, reply with exactly {PASS}."),
                None => String::new(),
            };
            let text = render(db, owner, &hop_id, body, &fresh, None, &closing);
            if let Some(room) = &body.room {
                // Before the turn, so its answer is posted even if this process restarts.
                db.connect()
                    .and_then(|c| {
                        c.execute(
                            "INSERT OR IGNORE INTO room_answers (hop_id, owner, room_id, member_id, reply_to, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                            params![hop_id, owner, room.room_id, room.member_id, fresh.last().map(|i| i.id.clone()), now_ts()],
                        )
                    })
                    .map_err(db_err)?;
            }
            let ctx = HopCtx { admitted_hop: Some(hop_id.clone()), ..Default::default() };
            match bot_routing::route_traced(db, Arc::new(NoReport(rt)), &caller, &bot.id, &text, Duration::ZERO, &ctx).await {
                Ok(_) => {}
                Err(e) => {
                    let conn = db.connect().map_err(db_err)?;
                    hops::advance(&conn, &hop_id, "failed", Some(&e.message()), None, None);
                    if let RouteError::Busy(m) = &e {
                        hops::release_key(&conn, &hop_id);
                        return Err(BatchError::wait(m, BUSY_RETRY_SECS));
                    }
                    return Err(BatchError::failed(e.message()));
                }
            }
        }
    }
    reply(Some(&hop_id))
}

async fn deliver_batch_route(State(state): State<Arc<AppState>>, Extension(user): Extension<AuthUser>, body: Bytes) -> Response {
    // The cloud acts for the owner; a local service token has no owner to check trust against.
    if user.user_id == INTERNAL_SERVICE_USER_ID {
        return (StatusCode::UNAUTHORIZED, Json(json!({ "error": "Only the cloud can deliver a batch." }))).into_response();
    }
    let body: BatchBody = match serde_json::from_slice(&body) {
        Ok(b) => b,
        Err(e) => return BatchError::bad(&format!("invalid body: {e}")).into_response(),
    };
    let sessions = EngineSessions { root: state.rails.root_dir.clone() };
    match deliver_batch(&state.db, &sessions, Arc::new(GizziRouter { db: state.db.clone() }), &user.user_id, &body).await {
        Ok(v) => Json(v).into_response(),
        Err(e) => e.into_response(),
    }
}

// ─── App bots' answers ──────────────────────────────────────────────────────

/// At most `max` bytes, cut on a character.
fn clip(s: &str, max: usize) -> String {
    if s.len() <= max {
        return s.to_string();
    }
    let mut end = max - '…'.len_utf8();
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}…", &s[..end])
}

struct Answer {
    hop_id: String,
    room_id: String,
    member_id: String,
    reply_to: Option<String>,
    attempts: i64,
    hop_state: String,
    reply: String,
}

fn due_answers(conn: &Connection) -> rusqlite::Result<Vec<Answer>> {
    let mut st = conn.prepare(
        "SELECT a.hop_id, a.room_id, a.member_id, a.reply_to, a.attempts, h.state, h.result_json
         FROM room_answers a JOIN agent_hops h ON h.id = a.hop_id
         WHERE a.state = 'waiting' AND a.next_at <= ?1 AND h.state IN ('answered', 'failed', 'refused', 'held')
         ORDER BY a.created_at LIMIT 20",
    )?;
    let rows = st.query_map(params![Utc::now().timestamp()], |r| {
        let result: Option<String> = r.get(6)?;
        let result: Value = result.and_then(|s| serde_json::from_str(&s).ok()).unwrap_or(Value::Null);
        Ok(Answer {
            hop_id: r.get(0)?,
            room_id: r.get(1)?,
            member_id: r.get(2)?,
            reply_to: r.get(3)?,
            attempts: r.get(4)?,
            hop_state: r.get(5)?,
            reply: result["reply"].as_str().unwrap_or_default().trim().to_string(),
        })
    })?;
    rows.collect()
}

/// Post every finished app-bot answer to its room, once each: the hop id is the post's
/// idempotency key, so a retry after a lost reply posts nothing new.
pub async fn post_answers(db: &DbHandle, cloud: &dyn RoomCloud) {
    let due = db.connect().and_then(|c| due_answers(&c)).unwrap_or_default();
    for a in due {
        let done = if a.hop_state != "answered" {
            Some("failed")
        } else if a.reply.is_empty() || a.reply.eq_ignore_ascii_case(PASS) {
            Some("passed")
        } else {
            let body = json!({ "text": clip(&a.reply, BATCH_MAX_BYTES), "mentions": [], "replyTo": a.reply_to, "idempotencyKey": a.hop_id, "memberId": a.member_id });
            let path = format!("{}/{}/posts", crate::agent_rooms_proxy::ROOMS_PATH, urlencoding::encode(&a.room_id));
            match cloud.call(reqwest::Method::POST, &path, None, serde_json::to_vec(&body).unwrap_or_default()).await {
                Ok((200..=299, _)) => Some("posted"),
                // Signed out, slow down, or the cloud is unwell: try again.
                Ok((401 | 408 | 429 | 500.., _)) | Err(_) if a.attempts < ANSWER_MAX_ATTEMPTS => None,
                other => {
                    tracing::warn!(hop = %a.hop_id, room = %a.room_id, "a bot's answer was not posted to its room: {other:?}");
                    Some("failed")
                }
            }
        };
        let Ok(conn) = db.connect() else { return };
        let _ = match done {
            Some(state) => conn.execute("UPDATE room_answers SET state = ?2 WHERE hop_id = ?1", params![a.hop_id, state]),
            None => {
                let wait = (15i64 << a.attempts.min(6)).min(900);
                conn.execute("UPDATE room_answers SET attempts = attempts + 1, next_at = ?2 WHERE hop_id = ?1", params![a.hop_id, Utc::now().timestamp() + wait])
            }
        };
    }
}

fn prune(conn: &Connection) {
    let before = (Utc::now() - chrono::Duration::days(ITEM_MEMORY_DAYS)).to_rfc3339_opts(SecondsFormat::Millis, true);
    let _ = conn.execute("DELETE FROM message_items WHERE created_at < ?1", params![before]);
    let _ = conn.execute("DELETE FROM room_answers WHERE created_at < ?1", params![before]);
}

/// Post finished answers every 5 s; forget old items once an hour.
pub fn spawn(state: Arc<AppState>) {
    tokio::spawn(async move {
        let cloud = HttpRooms::from_process();
        for tick in 0u64.. {
            tokio::time::sleep(Duration::from_secs(5)).await;
            post_answers(&state.db, &cloud).await;
            if tick % 720 == 0 {
                if let Ok(conn) = state.db.connect() {
                    prune(&conn);
                }
            }
        }
    });
}

// ─── Heartbeat receipts ─────────────────────────────────────────────────────

/// `messageReceipts` of one heartbeat, and what to mark once the cloud has them.
#[derive(Debug, Default)]
pub struct Receipts {
    pub wire: Vec<Value>,
    /// `(target, item id, hop id, rank)`.
    marks: Vec<(String, String, String, i64)>,
}

/// States the cloud has not confirmed yet, oldest hop first. `stored` and `pushed` are
/// left out: the batch's own answer carried them.
pub fn pending_receipts(conn: &Connection, owner: &str) -> Receipts {
    type Row = (String, String, String, i64, String, Option<String>, String, Option<String>, Option<String>, Option<String>, String);
    let rows: Vec<Row> = conn
        .prepare(
            "SELECT i.target, i.item_id, i.hop_id, i.reported_rank, h.state, h.state_reason, h.tier, h.delivered_at, h.read_at, h.answered_at, h.created_at
             FROM message_items i JOIN agent_hops h ON h.id = i.hop_id
             WHERE i.owner = ?1 AND h.state NOT IN ('stored', 'pushed')
               AND i.reported_rank < CASE h.state WHEN 'delivered' THEN 3 WHEN 'read' THEN 4 ELSE 5 END
             ORDER BY h.created_at, h.rowid LIMIT ?2",
        )
        .and_then(|mut st| {
            st.query_map(params![owner, RECEIPTS_PER_BEAT as i64], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?, r.get(7)?, r.get(8)?, r.get(9)?, r.get(10)?))
            })
            .map(|rows| rows.flatten().collect())
        })
        .unwrap_or_default();
    let mut out = Receipts::default();
    let mut bytes = 0;
    for (target, item, hop, reported, state, reason, tier, delivered, read, ended, created) in rows {
        // Every state it went through that has a time, then where it stopped.
        let mut steps: Vec<(&str, String)> = vec![];
        if let Some(at) = delivered.filter(|_| reported < 3) {
            steps.push(("delivered", at));
        }
        if let Some(at) = read.filter(|_| reported < 4) {
            steps.push(("read", at));
        }
        let rank = match state.as_str() {
            "delivered" => 3,
            "read" => 4,
            "answered" => {
                if steps.is_empty() && reported < 4 {
                    steps.push(("read", ended.unwrap_or(created)));
                }
                5
            }
            end => {
                steps.push((end, ended.unwrap_or(created)));
                5
            }
        };
        let last = steps.len().saturating_sub(1);
        let wire: Vec<Value> = steps
            .iter()
            .enumerate()
            .map(|(n, (state, at))| {
                let mut v = json!({ "id": item, "target": target, "hopId": hop, "state": state, "stage": if matches!(*state, "delivered" | "read") { "session" } else { "computer" }, "at": at, "tier": tier });
                if let Some(note) = reason.as_deref().filter(|r| n == last && !r.is_empty()) {
                    v["note"] = json!(note.chars().take(140).collect::<String>());
                }
                v
            })
            .collect();
        bytes += wire.iter().map(|v| v.to_string().len()).sum::<usize>();
        if out.wire.len() + wire.len() > RECEIPTS_PER_BEAT || (bytes > RECEIPT_BYTES_PER_BEAT && !out.wire.is_empty()) {
            break;
        }
        out.wire.extend(wire);
        out.marks.push((target, item, hop, rank));
    }
    out
}

/// The cloud answered 200 to the heartbeat that carried these.
pub fn mark_reported(conn: &Connection, owner: &str, receipts: &Receipts) {
    for (target, item, hop, rank) in &receipts.marks {
        let _ = conn.execute(
            "UPDATE message_items SET reported_rank = MAX(reported_rank, ?5) WHERE owner = ?1 AND target = ?2 AND item_id = ?3 AND hop_id = ?4",
            params![owner, target, item, hop, rank],
        );
    }
}

#[cfg(test)]
#[path = "room_delivery_tests.rs"]
mod tests;
