//! MCP Events poll and push at the `mcp.allternit.com` edge (contract C7):
//! `events/poll` and `events/stream`, answered by the edge itself (never
//! relayed), after the same token and approval checks as `events/subscribe`.
//!
//! Both read the user's event backbone (`platform_events`, `subject = 'user'`,
//! written by [`allternit_events::emit_user_event`]) directly. There is no
//! subscription row: a poll carries its whole subscription (name, arguments,
//! cursor), and a stream's state lives only as long as its request.
//!
//! * **Cursor**: `mcp1:<scope>:<sequence>`, where `<scope>` is derived from the
//!   principal, the event name and the bound arguments, so a cursor only works
//!   for the subscription that issued it. Poll and stream share the scope, so a
//!   client may switch between them. `cursor: null` = start from now.
//! * **Retention**: seven days, as for webhook replay. When the cursor (or
//!   `maxAgeMs`, whichever is later) skips a matching event, the first answer
//!   carries `truncated: true` and the skipped events are not sent.
//! * **Poll** answers `{resultType, events, cursor, truncated, hasMore,
//!   nextPollMs}`: at most `maxEvents` (default [`DEFAULT_MAX_EVENTS`], up to
//!   [`MAX_EVENTS`]); `nextPollMs` is [`IDLE_POLL_MS`], or [`BUSY_POLL_MS`] when
//!   `hasMore`.
//! * **Stream** (POST → SSE): `notifications/events/active {cursor, truncated,
//!   heartbeatMs}` first, then `notifications/events/event` per event and
//!   `notifications/events/heartbeat {cursor}` whenever `heartbeatMs` passes
//!   with nothing else sent (30 s default, clamped to 10–60 s). A failed read is
//!   `notifications/events/error` (once per failure streak; the stream keeps
//!   going). When the owner revokes the app's approval or key
//!   ([`super::terminate_principal`]) the stream gets
//!   `notifications/events/terminated` (Forbidden, `data.reason`) and closes.
//!   Every message carries the request id in
//!   `_meta["io.modelcontextprotocol/subscriptionId"]`. A stream is closed
//!   after [`MAX_STREAM_LIFETIME`] without a terminated message, so the client
//!   reconnects with its cursor and its token is checked again.
//! * **Limits**: streams are long-lived requests and take no request slot; a
//!   user holds at most [`MAX_STREAMS_PER_USER`] at once (counted per cloud-api
//!   process), the next one is refused with ResourceExhausted
//!   `data: {limit: "streams", max}`.

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use chrono::{DateTime, Duration as ChronoDuration, Utc};
use futures::stream::BoxStream;
use serde::Deserialize;
use serde_json::{json, Value};
use sqlx::PgPool;
use tokio::sync::watch;
use tokio::time::Instant;

use mcp_protocol::events::{self as ev, codes_for, Dialect};

use super::{bind_arguments, err, invalid, make_cursor, parse_cursor, store_failed, Principal};
use crate::routes::allternit_events;

/// `nextPollMs` when the poll drained everything.
pub const IDLE_POLL_MS: u64 = 15_000;
/// `nextPollMs` when `hasMore` (the client polls again at once anyway).
pub const BUSY_POLL_MS: u64 = 1_000;
pub const DEFAULT_MAX_EVENTS: usize = 50;
pub const MAX_EVENTS: usize = 100;
/// Matching events older than this are gone for poll and stream (same as webhook replay).
pub const RETENTION: ChronoDuration = ChronoDuration::days(7);
pub const DEFAULT_HEARTBEAT_MS: u64 = 30_000;
pub const MIN_HEARTBEAT_MS: u64 = 10_000;
pub const MAX_HEARTBEAT_MS: u64 = 60_000;
/// Concurrent `events/stream` requests one user may hold.
pub const MAX_STREAMS_PER_USER: usize = 8;
/// How often an open stream reads the backbone for new events.
pub const STREAM_TICK: Duration = Duration::from_secs(2);
/// A stream is closed after this long (no terminated message): the client
/// reconnects with its cursor and the edge checks its token again.
pub const MAX_STREAM_LIFETIME: Duration = Duration::from_secs(60 * 60);
/// The correlation key every `notifications/events/*` message carries.
pub const META_SUBSCRIPTION_ID: &str = "io.modelcontextprotocol/subscriptionId";

/// `events/poll` and `events/stream` params (`heartbeatMs` is stream only).
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct PullParams {
    name: String,
    #[serde(default = "empty_object")]
    arguments: Value,
    #[serde(default)]
    cursor: Option<String>,
    #[serde(default)]
    max_age_ms: Option<u64>,
    #[serde(default)]
    max_events: Option<u64>,
    #[serde(default)]
    heartbeat_ms: Option<u64>,
}

fn empty_object() -> Value {
    json!({})
}

/// One stored user event.
#[derive(Debug, Clone, PartialEq)]
pub struct StoredEvent {
    pub id: String,
    pub sequence: i64,
    /// Row time; retention is measured on it.
    pub created_at: DateTime<Utc>,
    /// `occurred_at` when the producer gave one, else `created_at` (the envelope's `timestamp`).
    pub timestamp: DateTime<Utc>,
    pub data: Value,
}

/// Read side of the user event backbone, so the protocol logic is tested
/// without Postgres.
#[async_trait::async_trait]
pub trait EventLog: Send + Sync {
    /// The user's highest committed event sequence (0 = none yet). Every event
    /// of the user at or below it is committed.
    async fn head(&self, user_id: &str) -> Result<i64, String>;
    /// Events named `name` whose `data` contains `arguments`, with
    /// `after < sequence <= upto` and `created_at >= since`, oldest first, at
    /// most `limit`.
    async fn read(&self, user_id: &str, name: &str, arguments: &Value, after: i64, upto: i64, since: DateTime<Utc>, limit: usize) -> Result<Vec<StoredEvent>, String>;
    /// `true` = some matching event with `after < sequence <= upto` was created
    /// before `before` (it falls outside retention or `maxAgeMs`).
    async fn skipped(&self, user_id: &str, name: &str, arguments: &Value, after: i64, upto: i64, before: DateTime<Utc>) -> Result<bool, String>;
}

/// What a valid poll or stream request resolves to.
struct Pull {
    name: &'static str,
    arguments: Value,
    scope: String,
    head: i64,
    /// The position delivery starts after.
    start: i64,
    /// Events created before this are not sent.
    since: DateTime<Utc>,
    truncated: bool,
    limit: usize,
    heartbeat_ms: u64,
    /// `false` = `cursor: null` (start from now, nothing to replay).
    resumed: bool,
}

/// The heartbeat a stream gets for the client's suggestion.
pub fn grant_heartbeat_ms(requested: Option<u64>) -> u64 {
    requested.unwrap_or(DEFAULT_HEARTBEAT_MS).clamp(MIN_HEARTBEAT_MS, MAX_HEARTBEAT_MS)
}

/// The cursor scope of a poll/stream subscription: one per principal, event and bound arguments.
fn pull_scope(principal: &Principal, name: &str, arguments: &Value) -> String {
    ev::subscription_id(&principal.key(), "pull", name, arguments)
}

async fn resolve(log: &dyn EventLog, principal: &Principal, id: &Value, method: &str, params: &Value, now: DateTime<Utc>, dialect: Dialect) -> Result<Pull, Value> {
    let c = codes_for(dialect);
    let p: PullParams = serde_json::from_value(params.clone()).map_err(|e| invalid(id, &format!("invalid {method} params: {e}")))?;
    let Some(event) = allternit_events::find(&p.name).filter(|e| e.visible_to(principal.audience())) else {
        return Err(err(id, c.not_found, json!({ "kind": "event", "name": p.name })));
    };
    let arguments = match bind_arguments(principal, event, &p.arguments, &c) {
        Ok(a) => a,
        Err((code, msg)) if code == c.forbidden => return Err(err(id, code, json!({ "reason": msg }))),
        Err((_, msg)) => return Err(invalid(id, &msg)),
    };
    let scope = pull_scope(principal, event.name, &arguments);
    // Absent and null are the same (start from now).
    let requested = match p.cursor.as_deref() {
        Some(c) => Some(parse_cursor(c, &scope).map_err(|e| invalid(id, &e))?),
        None => None,
    };
    let head = log.head(&principal.user_id).await.map_err(|e| store_failed(id, e))?;
    let retained = now - RETENTION;
    let since = match p.max_age_ms {
        // Anything past retention is gone anyway; the clamp also keeps the subtraction in range.
        Some(ms) => retained.max(now - ChronoDuration::milliseconds(ms.min(RETENTION.num_milliseconds() as u64) as i64)),
        None => retained,
    };
    let limit = p.max_events.map(|n| (n as usize).clamp(1, MAX_EVENTS)).unwrap_or(DEFAULT_MAX_EVENTS);
    let heartbeat_ms = grant_heartbeat_ms(p.heartbeat_ms);
    let (start, truncated) = match requested {
        None => (head, false),
        Some(after) if after > head => return Err(invalid(id, "cursor is ahead of this account's history")),
        Some(after) => (after, log.skipped(&principal.user_id, event.name, &arguments, after, head, since).await.map_err(|e| store_failed(id, e))?),
    };
    Ok(Pull { name: event.name, arguments, scope, head, start, since, truncated, limit, heartbeat_ms, resumed: requested.is_some() })
}

fn occurrence(name: &str, scope: &str, e: &StoredEvent) -> Value {
    ev::event_envelope(&e.id, name, &e.timestamp.to_rfc3339_opts(chrono::SecondsFormat::Secs, true), e.data.clone(), Some(make_cursor(scope, e.sequence).as_str()))
}

/// Answer one `events/poll`. The caller decorates the result for the
/// request's era (`mcp_protocol::finish`).
pub async fn poll(log: &dyn EventLog, principal: &Principal, id: &Value, params: &Value, now: DateTime<Utc>, dialect: Dialect) -> Value {
    let pull = match resolve(log, principal, id, "events/poll", params, now, dialect).await {
        Ok(p) => p,
        Err(reply) => return reply,
    };
    let mut rows = if pull.resumed {
        match log.read(&principal.user_id, pull.name, &pull.arguments, pull.start, pull.head, pull.since, pull.limit + 1).await {
            Ok(r) => r,
            Err(e) => return store_failed(id, e),
        }
    } else {
        Vec::new()
    };
    let has_more = rows.len() > pull.limit;
    rows.truncate(pull.limit);
    let position = match rows.last() {
        Some(last) if has_more => last.sequence,
        _ => pull.head,
    };
    mcp_protocol::rpc_ok(
        id,
        json!({
            "resultType": "complete",
            "events": rows.iter().map(|e| occurrence(pull.name, &pull.scope, e)).collect::<Vec<_>>(),
            "cursor": make_cursor(&pull.scope, position),
            "truncated": pull.truncated,
            "hasMore": has_more,
            "nextPollMs": if has_more { BUSY_POLL_MS } else { IDLE_POLL_MS },
        }),
    )
}

// ─── stream slots ────────────────────────────────────────────────────────────

struct Slot {
    id: u64,
    principal_key: String,
    end: watch::Sender<Option<&'static str>>,
}

#[derive(Default)]
struct Slots {
    next_id: u64,
    by_user: HashMap<String, Vec<Slot>>,
}

fn slots() -> &'static Mutex<Slots> {
    static S: OnceLock<Mutex<Slots>> = OnceLock::new();
    S.get_or_init(Default::default)
}

/// One of a user's [`MAX_STREAMS_PER_USER`] stream places; given back on drop
/// (the client closed the request, or the stream ended).
pub struct StreamSlot {
    user_id: String,
    id: u64,
}

impl StreamSlot {
    /// `None` = the user already holds every place.
    fn take(principal: &Principal) -> Option<(Self, watch::Receiver<Option<&'static str>>)> {
        let mut s = slots().lock().unwrap_or_else(|e| e.into_inner());
        if s.by_user.get(&principal.user_id).map_or(0, Vec::len) >= MAX_STREAMS_PER_USER {
            return None;
        }
        s.next_id += 1;
        let id = s.next_id;
        let (tx, rx) = watch::channel(None);
        s.by_user.entry(principal.user_id.clone()).or_default().push(Slot { id, principal_key: principal.key(), end: tx });
        Some((Self { user_id: principal.user_id.clone(), id }, rx))
    }
}

impl Drop for StreamSlot {
    fn drop(&mut self) {
        let mut s = slots().lock().unwrap_or_else(|e| e.into_inner());
        if let Some(list) = s.by_user.get_mut(&self.user_id) {
            list.retain(|slot| slot.id != self.id);
            if list.is_empty() {
                s.by_user.remove(&self.user_id);
            }
        }
    }
}

/// Open streams the user holds in this process.
pub fn open_streams(user_id: &str) -> usize {
    slots().lock().unwrap_or_else(|e| e.into_inner()).by_user.get(user_id).map_or(0, Vec::len)
}

/// End every open stream of this principal with `notifications/events/terminated`
/// (Forbidden, `data.reason`). Returns how many were told.
pub fn end_streams(principal: &Principal, reason: &'static str) -> usize {
    let key = principal.key();
    let s = slots().lock().unwrap_or_else(|e| e.into_inner());
    s.by_user
        .get(&principal.user_id)
        .map(|list| list.iter().filter(|slot| slot.principal_key == key).filter(|slot| slot.end.send(Some(reason)).is_ok()).count())
        .unwrap_or(0)
}

// ─── the stream ──────────────────────────────────────────────────────────────

/// The JSON-RPC messages of one open stream, in order (each is one SSE `data:` frame).
pub type Messages = BoxStream<'static, Value>;

fn notification(method: &str, mut params: Value, rpc_id: &Value) -> Value {
    if let Some(obj) = params.as_object_mut() {
        obj.insert("_meta".into(), json!({ META_SUBSCRIPTION_ID: rpc_id }));
    }
    json!({ "jsonrpc": "2.0", "method": method, "params": params })
}

struct Live {
    log: Arc<dyn EventLog>,
    user_id: String,
    name: &'static str,
    arguments: Value,
    scope: String,
    rpc_id: Value,
    position: i64,
    since: DateTime<Utc>,
    heartbeat: Duration,
    opened: Instant,
    last_sent: Instant,
    queue: VecDeque<Value>,
    failing: bool,
    done: bool,
    dialect: Dialect,
    end: watch::Receiver<Option<&'static str>>,
    _slot: StreamSlot,
}

impl Live {
    /// Read what's new since `position` into the queue.
    async fn fetch(&mut self) {
        let read = async {
            let head = self.log.head(&self.user_id).await?;
            let rows = self.log.read(&self.user_id, self.name, &self.arguments, self.position, head, self.since, MAX_EVENTS).await?;
            Ok::<_, String>((head, rows))
        };
        match read.await {
            Ok((head, rows)) => {
                self.failing = false;
                // A full page means more may wait: carry on from the last one sent.
                self.position = match rows.last() {
                    Some(last) if rows.len() >= MAX_EVENTS => last.sequence,
                    _ => head.max(self.position),
                };
                for e in &rows {
                    self.queue.push_back(notification("notifications/events/event", occurrence(self.name, &self.scope, e), &self.rpc_id));
                }
            }
            Err(e) if !self.failing => {
                tracing::warn!("mcp events stream read: {e}");
                self.failing = true;
                let error = json!({ "error": { "code": -32603, "message": "InternalError", "data": { "reason": "event_store_unavailable" } } });
                self.queue.push_back(notification("notifications/events/error", error, &self.rpc_id));
            }
            Err(e) => tracing::debug!("mcp events stream read (still failing): {e}"),
        }
    }

    fn ended_by_owner(&mut self) -> Option<&'static str> {
        *self.end.borrow_and_update()
    }

    async fn next(mut self) -> Option<(Value, Self)> {
        loop {
            if self.done {
                return None;
            }
            if let Some(reason) = self.ended_by_owner() {
                self.done = true;
                let forbidden = codes_for(self.dialect).forbidden;
                let error = json!({ "error": { "code": forbidden, "message": "Forbidden", "data": { "reason": reason } } });
                return Some((notification("notifications/events/terminated", error, &self.rpc_id), self));
            }
            if let Some(msg) = self.queue.pop_front() {
                self.last_sent = Instant::now();
                return Some((msg, self));
            }
            if self.opened.elapsed() >= MAX_STREAM_LIFETIME {
                return None;
            }
            self.fetch().await;
            if !self.queue.is_empty() {
                continue;
            }
            let quiet = self.last_sent.elapsed();
            if quiet >= self.heartbeat {
                let params = json!({ "cursor": make_cursor(&self.scope, self.position) });
                self.queue.push_back(notification("notifications/events/heartbeat", params, &self.rpc_id));
                continue;
            }
            let wait = STREAM_TICK.min(self.heartbeat - quiet);
            tokio::select! {
                _ = tokio::time::sleep(wait) => {}
                // A revocation (or the slot table going away) wakes the stream at once.
                _ = self.end.changed() => {}
            }
        }
    }
}

/// Open one `events/stream`. `Err` is the JSON-RPC error to answer instead of
/// a stream (bad params, unknown event, foreign bot, stale-ahead cursor, or
/// ResourceExhausted when the user already holds [`MAX_STREAMS_PER_USER`]).
pub async fn open(log: Arc<dyn EventLog>, principal: &Principal, id: &Value, params: &Value, now: DateTime<Utc>, dialect: Dialect) -> Result<Messages, Value> {
    let pull = resolve(log.as_ref(), principal, id, "events/stream", params, now, dialect).await?;
    let Some((slot, end)) = StreamSlot::take(principal) else {
        return Err(err(id, codes_for(dialect).resource_exhausted, json!({ "limit": "streams", "max": MAX_STREAMS_PER_USER })));
    };
    let active = notification(
        "notifications/events/active",
        json!({ "cursor": make_cursor(&pull.scope, pull.start), "truncated": pull.truncated, "heartbeatMs": pull.heartbeat_ms }),
        id,
    );
    let started = Instant::now();
    let live = Live {
        log,
        user_id: principal.user_id.clone(),
        name: pull.name,
        arguments: pull.arguments,
        scope: pull.scope,
        rpc_id: id.clone(),
        position: pull.start,
        since: pull.since,
        heartbeat: Duration::from_millis(pull.heartbeat_ms),
        opened: started,
        last_sent: started,
        queue: VecDeque::from([active]),
        failing: false,
        done: false,
        dialect,
        end,
        _slot: slot,
    };
    Ok(Box::pin(futures::stream::unfold(live, Live::next)))
}

// ─── production log ──────────────────────────────────────────────────────────

/// `platform_events` (`subject = 'user'`), read through the
/// `platform_events_mcp_replay (user_id, mcp_sequence)` index.
#[derive(Clone)]
pub struct PgEventLog {
    pub db: PgPool,
}

#[async_trait::async_trait]
impl EventLog for PgEventLog {
    async fn head(&self, user_id: &str) -> Result<i64, String> {
        let mut tx = self.db.begin().await.map_err(|e| e.to_string())?;
        // Same lock as emit_user_event: once we hold it, every event of this
        // user up to the max is committed, so the head never skips one.
        sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1, 0))").bind(user_id).execute(&mut *tx).await.map_err(|e| e.to_string())?;
        let head: i64 = sqlx::query_scalar("SELECT COALESCE(max(mcp_sequence), 0) FROM platform_events WHERE subject = 'user' AND user_id = $1")
            .bind(user_id)
            .fetch_one(&mut *tx)
            .await
            .map_err(|e| e.to_string())?;
        tx.commit().await.map_err(|e| e.to_string())?;
        Ok(head)
    }

    async fn read(&self, user_id: &str, name: &str, arguments: &Value, after: i64, upto: i64, since: DateTime<Utc>, limit: usize) -> Result<Vec<StoredEvent>, String> {
        if upto <= after {
            return Ok(Vec::new());
        }
        let rows: Vec<(String, i64, DateTime<Utc>, Option<DateTime<Utc>>, Value)> = sqlx::query_as(
            "SELECT id, mcp_sequence, created_at, occurred_at, data FROM platform_events \
             WHERE subject = 'user' AND user_id = $1 AND type = $2 AND data @> $3::jsonb \
               AND mcp_sequence > $4 AND mcp_sequence <= $5 AND created_at >= $6 \
             ORDER BY mcp_sequence LIMIT $7",
        )
        .bind(user_id)
        .bind(name)
        .bind(arguments)
        .bind(after)
        .bind(upto)
        .bind(since)
        .bind(limit as i64)
        .fetch_all(&self.db)
        .await
        .map_err(|e| e.to_string())?;
        Ok(rows.into_iter().map(|(id, sequence, created_at, occurred_at, data)| StoredEvent { id, sequence, created_at, timestamp: occurred_at.unwrap_or(created_at), data }).collect())
    }

    async fn skipped(&self, user_id: &str, name: &str, arguments: &Value, after: i64, upto: i64, before: DateTime<Utc>) -> Result<bool, String> {
        if upto <= after {
            return Ok(false);
        }
        sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM platform_events WHERE subject = 'user' AND user_id = $1 AND type = $2 AND data @> $3::jsonb \
               AND mcp_sequence > $4 AND mcp_sequence <= $5 AND created_at < $6)",
        )
        .bind(user_id)
        .bind(name)
        .bind(arguments)
        .bind(after)
        .bind(upto)
        .bind(before)
        .fetch_one(&self.db)
        .await
        .map_err(|e| e.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures::StreamExt;
    use mcp_protocol::events::codes;

    /// In-memory backbone: (user, name, event).
    #[derive(Default)]
    struct MemLog {
        events: Mutex<Vec<(String, String, StoredEvent)>>,
    }

    impl MemLog {
        fn push(&self, user: &str, name: &str, sequence: i64, created_at: DateTime<Utc>, data: Value) {
            let e = StoredEvent { id: format!("evt_{sequence}"), sequence, created_at, timestamp: created_at, data };
            self.events.lock().unwrap().push((user.into(), name.into(), e));
        }
        fn matching<'a>(&'a self, user: &'a str, name: &'a str, arguments: &'a Value, after: i64, upto: i64) -> Vec<StoredEvent> {
            let mut out: Vec<StoredEvent> = self
                .events
                .lock()
                .unwrap()
                .iter()
                .filter(|(u, n, e)| u == user && n == name && e.sequence > after && e.sequence <= upto)
                .filter(|(_, _, e)| arguments.as_object().unwrap().iter().all(|(k, v)| e.data.get(k) == Some(v)))
                .map(|(_, _, e)| e.clone())
                .collect();
            out.sort_by_key(|e| e.sequence);
            out
        }
    }

    #[async_trait::async_trait]
    impl EventLog for MemLog {
        async fn head(&self, user_id: &str) -> Result<i64, String> {
            Ok(self.events.lock().unwrap().iter().filter(|(u, _, _)| u == user_id).map(|(_, _, e)| e.sequence).max().unwrap_or(0))
        }
        async fn read(&self, user_id: &str, name: &str, arguments: &Value, after: i64, upto: i64, since: DateTime<Utc>, limit: usize) -> Result<Vec<StoredEvent>, String> {
            Ok(self.matching(user_id, name, arguments, after, upto).into_iter().filter(|e| e.created_at >= since).take(limit).collect())
        }
        async fn skipped(&self, user_id: &str, name: &str, arguments: &Value, after: i64, upto: i64, before: DateTime<Utc>) -> Result<bool, String> {
            Ok(self.matching(user_id, name, arguments, after, upto).iter().any(|e| e.created_at < before))
        }
    }

    fn agents(user: &str) -> Principal {
        Principal { user_id: user.into(), client: "chatgpt".into(), target: "agents".into() }
    }

    fn now() -> DateTime<Utc> {
        Utc::now()
    }

    #[tokio::test]
    async fn poll_from_a_cursor_returns_what_came_after_it() {
        let log = MemLog::default();
        let p = agents("poll_user");
        let t = now();
        log.push("poll_user", "approval.requested", 3, t - ChronoDuration::minutes(5), json!({ "bot_id": "b1", "approval_id": "a1" }));
        // Start from now: no events, a cursor at the head.
        let first = poll(&log, &p, &json!(1), &json!({ "name": "approval.requested", "cursor": null }), t, Dialect::Legacy).await;
        let r = &first["result"];
        assert_eq!(r["events"], json!([]));
        assert_eq!((r["truncated"].as_bool(), r["hasMore"].as_bool(), r["nextPollMs"].as_u64()), (Some(false), Some(false), Some(IDLE_POLL_MS)));
        let cursor = r["cursor"].as_str().unwrap().to_string();
        // Two new events, one for another bot and one of another user: only the matching one comes back.
        log.push("poll_user", "approval.requested", 7, t, json!({ "bot_id": "b1", "approval_id": "a2" }));
        log.push("poll_user", "approval.requested", 8, t, json!({ "bot_id": "b2", "approval_id": "a3" }));
        log.push("someone_else", "approval.requested", 9, t, json!({ "bot_id": "b1", "approval_id": "a4" }));
        let next = poll(&log, &p, &json!(2), &json!({ "name": "approval.requested", "arguments": { "bot_id": "b1" }, "cursor": cursor }), t, Dialect::Legacy).await;
        // The cursor belongs to the unfiltered subscription: with different arguments it is refused.
        assert_eq!(next["error"]["code"], mcp_protocol::codes::INVALID_PARAMS);
        let next = poll(&log, &p, &json!(2), &json!({ "name": "approval.requested", "cursor": cursor }), t, Dialect::Legacy).await;
        let r = &next["result"];
        let ids: Vec<_> = r["events"].as_array().unwrap().iter().map(|e| e["eventId"].as_str().unwrap()).collect();
        assert_eq!(ids, ["evt_7", "evt_8"]);
        assert_eq!(r["events"][0]["data"]["approval_id"], "a2");
        assert_eq!(r["truncated"], false);
        // Polling again from the returned cursor gives nothing new.
        let again = poll(&log, &p, &json!(3), &json!({ "name": "approval.requested", "cursor": r["cursor"] }), t, Dialect::Legacy).await;
        assert_eq!(again["result"]["events"], json!([]));
        // maxEvents pages the backlog: hasMore, a fast nextPollMs, and a cursor that resumes after the page.
        let paged = poll(&log, &p, &json!(4), &json!({ "name": "approval.requested", "cursor": cursor, "maxEvents": 1 }), t, Dialect::Legacy).await;
        let r = &paged["result"];
        assert_eq!((r["events"].as_array().unwrap().len(), r["hasMore"].as_bool(), r["nextPollMs"].as_u64()), (1, Some(true), Some(BUSY_POLL_MS)));
        let rest = poll(&log, &p, &json!(5), &json!({ "name": "approval.requested", "cursor": r["cursor"] }), t, Dialect::Legacy).await;
        assert_eq!(rest["result"]["events"][0]["eventId"], "evt_8");
    }

    #[tokio::test]
    async fn a_stale_cursor_returns_truncated_and_skips_what_is_gone() {
        let log = MemLog::default();
        let p = agents("stale_user");
        let t = now();
        let cursor = poll(&log, &p, &json!(1), &json!({ "name": "approval.requested" }), t, Dialect::Legacy).await["result"]["cursor"].as_str().unwrap().to_string();
        log.push("stale_user", "approval.requested", 4, t - ChronoDuration::days(8), json!({ "approval_id": "old" }));
        log.push("stale_user", "approval.requested", 5, t - ChronoDuration::hours(1), json!({ "approval_id": "new" }));
        let r = poll(&log, &p, &json!(2), &json!({ "name": "approval.requested", "cursor": cursor }), t, Dialect::Legacy).await;
        assert_eq!(r["result"]["truncated"], true, "an event past retention was skipped");
        let ids: Vec<_> = r["result"]["events"].as_array().unwrap().iter().map(|e| e["eventId"].as_str().unwrap()).collect();
        assert_eq!(ids, ["evt_5"]);
        // maxAgeMs moves the floor past the cursor: the hour-old event is skipped too.
        let r = poll(&log, &p, &json!(3), &json!({ "name": "approval.requested", "cursor": cursor, "maxAgeMs": 60_000 }), t, Dialect::Legacy).await;
        assert_eq!((r["result"]["truncated"].as_bool(), r["result"]["events"].as_array().unwrap().len()), (Some(true), 0));
        // A fresh cursor is not truncated.
        let r2 = poll(&log, &p, &json!(4), &json!({ "name": "approval.requested", "cursor": r["result"]["cursor"] }), t, Dialect::Legacy).await;
        assert_eq!(r2["result"]["truncated"], false);
        // A cursor ahead of the history is refused, not silently reset.
        let ahead = make_cursor(&pull_scope(&p, "approval.requested", &json!({})), 999);
        let r3 = poll(&log, &p, &json!(5), &json!({ "name": "approval.requested", "cursor": ahead }), t, Dialect::Legacy).await;
        assert_eq!(r3["error"]["code"], mcp_protocol::codes::INVALID_PARAMS);
    }

    #[tokio::test(start_paused = true)]
    async fn a_stream_sends_active_then_heartbeats() {
        let log = Arc::new(MemLog::default());
        let p = agents("stream_user");
        let mut s = open(log.clone(), &p, &json!("s1"), &json!({ "name": "approval.requested", "heartbeatMs": 1 }), now(), Dialect::Legacy).await.expect("stream opens");
        let active = s.next().await.unwrap();
        assert_eq!(active["method"], "notifications/events/active");
        assert_eq!(active["params"]["truncated"], false);
        assert_eq!(active["params"]["heartbeatMs"], MIN_HEARTBEAT_MS, "1 ms is clamped up to 10 s");
        assert_eq!(active["params"]["_meta"][META_SUBSCRIPTION_ID], "s1");
        let cursor = active["params"]["cursor"].clone();
        let started = Instant::now();
        let beat = s.next().await.unwrap();
        assert_eq!(beat["method"], "notifications/events/heartbeat");
        assert_eq!(beat["params"]["cursor"], cursor, "nothing happened, the position holds");
        assert_eq!(beat["params"]["_meta"][META_SUBSCRIPTION_ID], "s1");
        assert!(started.elapsed() >= Duration::from_millis(MIN_HEARTBEAT_MS), "heartbeat waits out the granted interval");
        // A new event is delivered as an event, with a cursor past the heartbeat's.
        log.push("stream_user", "approval.requested", 12, now(), json!({ "approval_id": "a9" }));
        let event = s.next().await.unwrap();
        assert_eq!(event["method"], "notifications/events/event");
        assert_eq!(event["params"]["eventId"], "evt_12");
        assert_ne!(event["params"]["cursor"], cursor);
        // Revoking the app ends the stream with terminated, then it closes.
        assert_eq!(end_streams(&p, "approval_revoked"), 1);
        let ended = s.next().await.unwrap();
        assert_eq!(ended["method"], "notifications/events/terminated");
        assert_eq!(ended["params"]["error"]["data"]["reason"], "approval_revoked");
        assert!(s.next().await.is_none());
        drop(s);
        assert_eq!(open_streams("stream_user"), 0);
    }

    #[tokio::test]
    async fn the_ninth_stream_is_refused() {
        let log: Arc<dyn EventLog> = Arc::new(MemLog::default());
        let p = agents("nine_streams_user");
        let params = json!({ "name": "approval.requested" });
        let mut open_ones = Vec::new();
        for i in 0..MAX_STREAMS_PER_USER {
            open_ones.push(open(log.clone(), &p, &json!(i), &params, now(), Dialect::Legacy).await.expect("within the limit"));
        }
        let ninth = open(log.clone(), &p, &json!(99), &params, now(), Dialect::Legacy).await.err().expect("the 9th is refused");
        assert_eq!(ninth["error"]["code"], codes::RESOURCE_EXHAUSTED);
        assert_eq!(ninth["error"]["data"], json!({ "limit": "streams", "max": MAX_STREAMS_PER_USER }));
        // Another user is not affected.
        assert!(open(log.clone(), &agents("nine_streams_other"), &json!(1), &params, now(), Dialect::Legacy).await.is_ok());
        // Closing one frees a place.
        open_ones.pop();
        assert!(open(log.clone(), &p, &json!(100), &params, now(), Dialect::Legacy).await.is_ok());
    }

    #[tokio::test]
    async fn bad_requests_get_an_error_not_a_stream() {
        let log: Arc<dyn EventLog> = Arc::new(MemLog::default());
        let unknown = open(log.clone(), &agents("bad_user"), &json!(1), &json!({ "name": "no.such.event" }), now(), Dialect::Legacy).await.err().unwrap();
        assert_eq!(unknown["error"]["code"], codes::NOT_FOUND);
        let bot = Principal { user_id: "bad_user".into(), client: "chatgpt".into(), target: "bot:b1".into() };
        let foreign = poll(log.as_ref(), &bot, &json!(2), &json!({ "name": "vendor.ticket.created", "arguments": { "bot_id": "b2" } }), now(), Dialect::Legacy).await;
        assert_eq!(foreign["error"]["code"], codes::FORBIDDEN);
        assert_eq!(open_streams("bad_user"), 0, "a refused request holds no place");
    }

    #[tokio::test]
    async fn poll_and_stream_errors_follow_the_dialect() {
        let log: Arc<dyn EventLog> = Arc::new(MemLog::default());
        let o = codes_for(Dialect::Official);
        let unknown = poll(log.as_ref(), &agents("dialect_user"), &json!(1), &json!({ "name": "no.such.event" }), now(), Dialect::Official).await;
        assert_eq!(unknown["error"]["code"], o.not_found);
        assert_eq!(unknown["error"]["message"], "NotFound");
        let bot = Principal { user_id: "dialect_user".into(), client: "chatgpt".into(), target: "bot:b1".into() };
        let foreign = open(log.clone(), &bot, &json!(2), &json!({ "name": "vendor.ticket.created", "arguments": { "bot_id": "b2" } }), now(), Dialect::Official).await.err().unwrap();
        assert_eq!(foreign["error"]["code"], o.forbidden);
    }
}
