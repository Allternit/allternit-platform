//! Kept messages (contracts/agent-rooms, "Team messages").
//!
//! `POST /api/v1/team/send` writes one `team_messages` row, tries the computer
//! once, and keeps the sealed text only when the relay says the computer never
//! saw it ([`RelayResult::NotSent`]) or may have ([`RelayResult::Unknown`]).
//! A heartbeat drains what waits ([`kick`] → [`drain_runtime`]), kept messages
//! first, then room posts ([`super::room_outbox`]).
//!
//! Never twice: the message id is the key the computer dedupes on. Once a
//! message may have arrived it is only ever retried with the same key, target
//! and route (`batch_key`, `sent_target`, `sent_via`), and can no longer be
//! cancelled. A claim (`claim_id`, 2 minutes) keeps two drains apart.
//!
//! A 5xx is not an answer (a busy database, or nothing listening behind the
//! relay): it counts as "may have arrived" and is retried until it expires,
//! with a growing wait ([`retry_wait_sql`]), so that one failing message
//! neither uses up the computer's limits nor holds up the rest ([`ASIDE`]).

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, OnceLock};

use allternit_cloud_core::CredentialCipher;
use async_trait::async_trait;
use base64::{engine::general_purpose::STANDARD, Engine as _};
use chrono::{DateTime, Duration, SecondsFormat, Utc};
use serde_json::{json, Value};
use sqlx::{PgPool, Postgres, Transaction};
use uuid::Uuid;

use crate::routes::runtime_relay::{self, NoWakeRelay, RelayRequest};
use crate::{ApiError, ApiState};

/// How long an undelivered message is kept. DEFAULT WAITING FOR EOJ.
pub const KEPT_TTL_DAYS: i64 = 7;
/// How long a receipt stays after its final state.
pub const RECEIPT_TTL_DAYS: i64 = 7;
pub const ADDRESS_MEMORY_DAYS: i64 = 30;
pub const MESSAGE_MAX_BYTES: usize = 64 * 1024;
pub const KEPT_PER_SENDER_ADDRESS: i64 = 50;
pub const KEPT_PER_SENDER: i64 = 200;
pub const KEPT_PER_SENDER_BYTES: i64 = 5 * 1024 * 1024;
pub const KEPT_PER_COMPUTER: i64 = 500;
pub const KEPT_PER_COMPUTER_BYTES: i64 = 10 * 1024 * 1024;
pub const BATCH_MAX_ITEMS: usize = 20;
/// Item text only; JSON and fence text are extra.
pub const BATCH_MAX_BYTES: i64 = 64 * 1024;
/// Batches one sender may cause to one target in [`PAIR_WINDOW_MINS`]. The
/// computer's loop guard holds the 13th; the rest is room for live messages.
pub const PAIR_BATCHES: i64 = 10;
pub const PAIR_WINDOW_MINS: i64 = 10;
pub const COMPUTER_BATCHES_PER_MIN: i64 = 30;
/// Kept messages per [`PAIR_WINDOW_MINS`] to a runtime without `batch_v1`.
pub const LEGACY_DRAIN_RATE: i64 = 10;
/// Longer than one relay round trip (90 s head + 20 s body).
pub const CLAIM_LEASE_SECS: i64 = 120;
/// A first send may also wait for a cloud computer to wake.
const DIRECT_LEASE_SECS: i64 = 300;
/// Before the next try of a message that may have arrived. The runtime
/// delivers a replayed hop again once it has been `stored` for 60 s.
pub const RETRY_SECS: i64 = 60;
/// SQL: failed five times in a row and not due yet. What waits behind it may go first.
pub const ASIDE: &str = "(fails >= 5 AND next_attempt_at > now())";
const LIST_MAX: i64 = 200;

pub const BATCH_FEATURE: &str = "batch_v1";
pub const BATCH_PATH: &str = "/api/v1/bot-routing/deliver-batch";
const MESSAGE_PATH: &str = "/api/v1/bot-routing/message";
/// What a runtime without `code` says when the session is gone.
const LEGACY_NOT_HERE: &str = "That session isn't running on this computer any more.";
const EARLIER_SESSION: &str = "Sent to an earlier session in this folder.";
pub const NOTE_KEPT: &str = "Kept until their computer is back.";
pub const NOTE_BUSY: &str = "Their computer is busy. It goes in a moment.";
pub const NOTE_UNCONFIRMED: &str = "Sent, but not confirmed. It will be retried.";
pub const NOTE_NOT_PERMITTED: &str = "Permission was removed, so it was not delivered.";

// ------------------------------------------------------------------ the edge

/// What one request to a computer came to.
#[derive(Debug)]
pub enum RelayResult {
    /// The relay had no live connection: the computer never saw it.
    NotSent,
    /// It was sent and no full answer came back: it may have been delivered.
    Unknown,
    /// The runtime itself answered, whatever the status.
    Answer { status: u16, body: Value },
    /// Revoked, not paired or not allowed: it will never work.
    Denied,
    /// The cloud could not try (no capacity, token or database problem).
    Unavailable,
}

/// The two things outside this database that delivery needs. A trait so tests
/// can stand in for the computers and for Clerk.
#[async_trait]
pub trait Edge: Send + Sync {
    /// POST `body` to a runtime. `wake` may start a sleeping cloud computer.
    async fn post(&self, owner: &str, runtime_id: &str, path: &str, body: &Value, wake: bool) -> RelayResult;
    /// The person's organizations, or `None` when Clerk could not answer.
    async fn orgs(&self, user_id: &str) -> Option<Vec<String>>;
}

/// The real edge: the signed relay and Clerk.
pub struct CloudEdge(pub Arc<ApiState>);

#[async_trait]
impl Edge for CloudEdge {
    async fn post(&self, owner: &str, runtime_id: &str, path: &str, body: &Value, wake: bool) -> RelayResult {
        let state = &self.0;
        let jwt = match crate::auth::dataplane_jwt::mint(owner, runtime_id, "runtime:execute") {
            Ok(jwt) => jwt,
            Err(e) => {
                tracing::error!("kept messages: data-plane token unavailable: {e}");
                return RelayResult::Unavailable;
            }
        };
        let trusted = HashMap::from([("authorization".to_string(), format!("Bearer {jwt}"))]);
        let request = RelayRequest {
            method: "POST".into(),
            path: path.into(),
            headers: HashMap::new(),
            body: STANDARD.encode(body.to_string()),
            body_encoding: "base64".into(),
        };
        let answer = if wake {
            runtime_relay::relay_signed_request_to_runtime_with(
                &state.db,
                &state.contabo_runtime_service,
                &state.quota_service,
                &state.provisioning_service,
                owner,
                runtime_id,
                request,
                &[],
                trusted,
            )
            .await
        } else {
            match runtime_relay::relay_request_no_wake(&state.db, owner, runtime_id, request, trusted).await {
                Ok(NoWakeRelay::Response(response)) => Ok(response),
                Ok(NoWakeRelay::Offline) => return RelayResult::NotSent,
                Err(e) => Err(e),
            }
        };
        runtime_relay::read_relay_answer(answer).await
    }

    async fn orgs(&self, user_id: &str) -> Option<Vec<String>> {
        let list = super::user_trust::clerk_org_memberships_checked(user_id).await?;
        Some(list.into_iter().map(|m| m.id).collect())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Permit {
    Yes,
    No,
    /// Clerk could not answer: wait, never deliver on a guess.
    Unsure,
}

/// The same person, or two people who share an organization right now.
pub async fn may_reach(edge: &dyn Edge, a: &str, b: &str) -> Permit {
    if a == b {
        return Permit::Yes;
    }
    let (Some(x), Some(y)) = (edge.orgs(a).await, edge.orgs(b).await) else { return Permit::Unsure };
    if x.iter().any(|o| y.contains(o)) {
        Permit::Yes
    } else {
        Permit::No
    }
}

// ------------------------------------------------------------------- answers

/// How far a state is. States only move to a higher number; see [`FORWARD`].
pub fn progress(state: &str, stage: &str) -> i16 {
    match (state, stage) {
        ("queued", "cloud") => 0,
        ("queued", "computer") => 1,
        ("queued", _) => 2,
        ("pushed", _) => 3,
        ("delivered", _) => 4,
        ("read", _) => 5,
        _ => 9,
    }
}

/// SQL: may a row at `progress` move to `$n`? Forward only, and a delivered
/// message can only become read.
pub fn forward_sql(n: usize) -> String {
    format!("(${n}::smallint > progress AND NOT (progress >= 4 AND ${n}::smallint = 9))")
}

#[derive(Debug, Clone, PartialEq)]
pub struct Outcome {
    pub state: &'static str,
    pub stage: &'static str,
    pub tier: &'static str,
    pub note: String,
    pub hop_id: Option<String>,
    /// A replay of a hop the computer has stored but not delivered. It
    /// delivers it when asked once more after [`RETRY_SECS`].
    pub again: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Reading {
    Done(Outcome),
    /// The session is not on that computer. A kept message waits for it.
    NotHere,
    /// The runtime rejected the call itself (401): nothing was read.
    NotRead,
    /// `deliver-batch` said 429: a full pair or a busy bot. It recorded
    /// nothing, so the same items go again later.
    Wait,
    /// A 5xx, see [`no_answer`].
    Retry,
}

/// A 5xx says nothing about the message: it may even have arrived before the
/// error. It goes again with the same key, which the computer dedupes on.
pub fn no_answer(status: u16) -> bool {
    status >= 500
}

/// SQL: the wait before the next try, from the `fails` before this one:
/// 1, 2, 4 … 32 minutes, then every hour.
pub fn retry_wait_sql() -> String {
    format!("make_interval(secs => LEAST({RETRY_SECS} * power(2, LEAST(fails, 6)), 3600))")
}

pub fn clip(s: &str, max: usize) -> String {
    s.chars().take(max).collect()
}

/// Read a runtime's answer for one item: from `deliver-batch` (`batch`), or
/// from today's `message`, whose 429 has already recorded the message as held.
pub fn read_answer(status: u16, body: &Value, item_id: &str, batch: bool) -> Reading {
    if status == 401 {
        return Reading::NotRead;
    }
    if status == 429 && batch {
        return Reading::Wait;
    }
    if no_answer(status) {
        return Reading::Retry;
    }
    let hop_id = body["hopId"].as_str().or_else(|| body["hop_id"].as_str()).map(str::to_string);
    let error = body["error"].as_str().map(|e| clip(e, 300));
    let done = |state, stage, tier, note: String, again| Reading::Done(Outcome { state, stage, tier, note, hop_id: hop_id.clone(), again });
    if status == 429 {
        return done("held", "computer", "pull", error.unwrap_or_else(|| "Held: possible loop.".into()), false);
    }
    if !(200..300).contains(&status) {
        return done("failed", "computer", "pull", error.unwrap_or_else(|| "Could not be delivered.".into()), false);
    }
    let item = body["items"].as_array().and_then(|a| a.iter().find(|i| i["id"] == item_id)).unwrap_or(body);
    let said = item["state"].as_str().unwrap_or("queued");
    let gone = |v: &Value| v["code"] == "session_not_here";
    if gone(item) || gone(body) || (said == "refused" && item["note"] == LEGACY_NOT_HERE) {
        return Reading::NotHere;
    }
    let (state, stage, note) = match said {
        "stored" => ("queued", "computer", "On their computer, not yet in the session."),
        "pushed" => ("pushed", "session", "Pushed; waiting for the session to confirm."),
        "delivered" | "answered" => ("delivered", "session", "Delivered."),
        "read" => ("read", "session", "The session read it."),
        "held" => ("held", "computer", "Held for their approval."),
        "refused" => ("refused", "computer", "Their agent refused the message."),
        "failed" => ("failed", "computer", "Could not be delivered."),
        _ => ("queued", "session", "Queued; it lands when their session next checks in."),
    };
    let tier = match item["tier"].as_str() {
        Some("push") => "push",
        Some("turn") => "turn",
        _ => "pull",
    };
    let replayed = item["replayed"] == true || body["replayed"] == true;
    let note = item["note"].as_str().filter(|n| !n.is_empty()).map_or_else(|| note.to_string(), |n| clip(n, 300));
    done(state, stage, tier, note, replayed && state == "queued")
}

pub fn ts(t: DateTime<Utc>) -> String {
    t.to_rfc3339_opts(SecondsFormat::Millis, true)
}

// ------------------------------------------------- addresses, features, log

/// Remember what a heartbeat reported for [`ADDRESS_MEMORY_DAYS`].
pub async fn remember_addresses(db: &PgPool, user_id: &str, runtime_id: &str, org: &str, sessions: &[(String, Value)]) -> Result<(), sqlx::Error> {
    for (address, p) in sessions {
        sqlx::query(
            "INSERT INTO team_addresses (runtime_id, address_key, user_id, org_id, address, session_id, harness, name, bot_id, last_seen) \
             VALUES ($1, lower($2), $3, $4, $2, $5, $6, $7, $8, now()) \
             ON CONFLICT (runtime_id, address_key) DO UPDATE SET user_id = $3, org_id = $4, address = $2, session_id = $5, harness = $6, name = $7, bot_id = $8, last_seen = now()",
        )
        .bind(runtime_id)
        .bind(address)
        .bind(user_id)
        .bind(org)
        .bind(p["sessionId"].as_str().unwrap_or_default())
        .bind(p["harness"].as_str().unwrap_or_default())
        .bind(p["name"].as_str().unwrap_or_default())
        .bind(p["botId"].as_str().filter(|b| !b.is_empty()))
        .execute(db)
        .await?;
    }
    Ok(())
}

/// Store the features a heartbeat reported; none from an older runtime.
pub async fn store_features(db: &PgPool, runtime_id: &str, parsed: &Value) -> Result<(), sqlx::Error> {
    let features: Vec<String> = parsed["features"]
        .as_array()
        .map(|a| a.iter().filter_map(Value::as_str).filter(|f| f.len() <= 64).take(32).map(str::to_string).collect())
        .unwrap_or_default();
    sqlx::query("UPDATE runtime_devices SET delivery_features = $2 WHERE id = $1 AND delivery_features IS DISTINCT FROM $2")
        .bind(runtime_id)
        .bind(features)
        .execute(db)
        .await?;
    Ok(())
}

pub async fn takes_batches(db: &PgPool, runtime_id: &str) -> Result<bool, sqlx::Error> {
    let yes: Option<bool> = sqlx::query_scalar("SELECT $2 = ANY(delivery_features) FROM runtime_devices WHERE id = $1").bind(runtime_id).bind(BATCH_FEATURE).fetch_optional(db).await?;
    Ok(yes.unwrap_or(false))
}

/// `(address, session id)` of every session the computer reported last.
pub async fn live_sessions(tx: &mut Transaction<'_, Postgres>, runtime_id: &str) -> Result<Vec<(String, String)>, sqlx::Error> {
    sqlx::query_as("SELECT address, COALESCE(payload->>'sessionId', '') FROM team_sessions WHERE runtime_id = $1").bind(runtime_id).fetch_all(&mut **tx).await
}

/// One queue at a time per computer, across cloud processes. Held to the end of the transaction.
pub async fn lock_runtime(tx: &mut Transaction<'_, Postgres>, runtime_id: &str) -> Result<(), sqlx::Error> {
    sqlx::query("SELECT pg_advisory_xact_lock(208, hashtext($1))").bind(runtime_id).execute(&mut **tx).await?;
    Ok(())
}

/// Who a batch comes from, as the computer's loop guard counts it.
pub struct Author<'a> {
    /// An address, a user id, or a room id for a batch with several authors.
    pub key: &'a str,
    pub user_id: &'a str,
}

/// Is there room for one more batch from this sender to `target`? Over the
/// limit the batch waits; it is never dropped. Both directions count, as they
/// do in the computer's guard.
pub async fn within_limits(tx: &mut Transaction<'_, Postgres>, runtime_id: &str, from: &Author<'_>, target: &str) -> Result<bool, sqlx::Error> {
    let (pair, minute): (i64, i64) = sqlx::query_as(
        "SELECT count(*) FILTER (WHERE (target_key = lower($2) AND (from_key = lower($3) OR from_user_id = $4)) OR (target_key = lower($3) AND from_key = lower($2))), \
                count(*) FILTER (WHERE sent_at > now() - interval '1 minute') \
         FROM agent_delivery_log WHERE runtime_id = $1 AND sent_at > now() - make_interval(mins => $5::int)",
    )
    .bind(runtime_id)
    .bind(target)
    .bind(from.key)
    .bind(from.user_id)
    .bind(PAIR_WINDOW_MINS as i32)
    .fetch_one(&mut **tx)
    .await?;
    Ok(pair < PAIR_BATCHES && minute < COMPUTER_BATCHES_PER_MIN)
}

pub async fn log_batch(tx: &mut Transaction<'_, Postgres>, runtime_id: &str, owner: &str, from: &Author<'_>, target: &str) -> Result<(), sqlx::Error> {
    sqlx::query("INSERT INTO agent_delivery_log (runtime_id, owner_user_id, target_key, from_key, from_user_id) VALUES ($1, $2, lower($3), lower($4), $5)")
        .bind(runtime_id)
        .bind(owner)
        .bind(target)
        .bind(from.key)
        .bind(from.user_id)
        .execute(&mut **tx)
        .await?;
    Ok(())
}

/// A session or remembered address of `user_id` on a computer that is still
/// theirs: `(address as reported, runtime id)`. The newest one when an address
/// exists on two computers and `runtime_id` does not pick.
pub async fn own_address(db: &PgPool, user_id: &str, address: &str, runtime_id: Option<&str>) -> Result<Option<(String, String)>, sqlx::Error> {
    sqlx::query_as(
        "SELECT a.address, a.runtime_id FROM ( \
             SELECT address, runtime_id, user_id, updated_at AS seen FROM team_sessions WHERE lower(address) = lower($2) \
             UNION ALL SELECT address, runtime_id, user_id, last_seen FROM team_addresses WHERE address_key = lower($2)) a \
         JOIN runtime_devices d ON d.id = a.runtime_id AND d.user_id = a.user_id AND d.revoked_at IS NULL \
         WHERE a.user_id = $1 AND ($3::text IS NULL OR a.runtime_id = $3) ORDER BY a.seen DESC LIMIT 1",
    )
    .bind(user_id)
    .bind(address)
    .bind(runtime_id)
    .fetch_optional(db)
    .await
}

// ------------------------------------------------------------------- sending

/// One accepted `team/send`, already resolved to a computer.
#[derive(Debug, Clone, Default)]
pub struct NewMessage {
    pub sender: String,
    pub display: String,
    pub owner: String,
    pub runtime_id: String,
    pub address: String,
    pub session_id: String,
    pub text: String,
    pub reply_to: Option<String>,
    /// The sending session and its computer, checked with [`own_address`].
    pub from: Option<(String, String)>,
    pub idempotency_key: Option<String>,
}

#[derive(Debug, sqlx::FromRow)]
struct Row {
    id: String,
    address: String,
    from_address: Option<String>,
    state: String,
    stage: String,
    tier: String,
    note: String,
    code: Option<String>,
    hop_id: Option<String>,
    pending: bool,
    created_at: DateTime<Utc>,
    expires_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
}

const ROW: &str = "id, address, from_address, state, stage, tier, note, code, hop_id, pending, created_at, expires_at, updated_at";

impl Row {
    /// `TeamSendResponse`: only the five states older apps know.
    fn sent(&self) -> Value {
        let state = match self.state.as_str() {
            "pushed" => "queued",
            "read" => "delivered",
            "expired" | "cancelled" => "failed",
            s => s,
        };
        let mut v = json!({
            "hopId": self.hop_id, "state": state, "tier": self.tier, "note": self.note,
            "kept": self.pending, "messageId": self.id, "expiresAt": ts(self.expires_at), "stage": self.stage,
        });
        if let Some(code) = &self.code {
            v["code"] = json!(code);
        }
        v
    }

    /// `TeamMessage`: the receipt, without the text.
    fn message(&self) -> Value {
        let mut v = json!({
            "messageId": self.id, "to": self.address, "state": self.state, "stage": self.stage, "tier": self.tier, "note": self.note,
            "createdAt": ts(self.created_at), "expiresAt": ts(self.expires_at), "updatedAt": ts(self.updated_at),
        });
        if let Some(code) = &self.code {
            v["code"] = json!(code);
        }
        if let Some(from) = &self.from_address {
            v["fromAddress"] = json!(from);
        }
        v
    }
}

/// A send that ends here: nothing is kept.
pub fn send_failed(code: &str, note: &str) -> Value {
    json!({ "hopId": null, "state": "failed", "tier": "pull", "note": note, "code": code })
}

/// The result of an earlier send with this key, if any.
pub async fn replayed_send(db: &PgPool, sender: &str, key: &str) -> Result<Option<Value>, sqlx::Error> {
    let row: Option<Row> = sqlx::query_as(&format!("SELECT {ROW} FROM team_messages WHERE sender_user_id = $1 AND idempotency_key = $2")).bind(sender).bind(key).fetch_optional(db).await?;
    Ok(row.map(|r| r.sent()))
}

async fn view(db: &PgPool, id: &str) -> Result<Value, sqlx::Error> {
    let row: Row = sqlx::query_as(&format!("SELECT {ROW} FROM team_messages WHERE id = $1")).bind(id).fetch_one(db).await?;
    Ok(row.sent())
}

/// The cap one more kept message would break, as `(code, note)`.
async fn over_cap(tx: &mut Transaction<'_, Postgres>, m: &NewMessage) -> Result<Option<(&'static str, &'static str)>, sqlx::Error> {
    let bytes = m.text.len() as i64;
    let (to_address, mine, my_bytes): (i64, i64, i64) = sqlx::query_as(
        "SELECT count(*) FILTER (WHERE runtime_id = $2 AND lower(address) = lower($3)), count(*), COALESCE(sum(body_bytes), 0)::bigint \
         FROM team_messages WHERE sender_user_id = $1 AND pending AND kept",
    )
    .bind(&m.sender)
    .bind(&m.runtime_id)
    .bind(&m.address)
    .fetch_one(&mut **tx)
    .await?;
    let (theirs, their_bytes): (i64, i64) = sqlx::query_as("SELECT count(*), COALESCE(sum(body_bytes), 0)::bigint FROM team_messages WHERE runtime_id = $1 AND pending AND kept")
        .bind(&m.runtime_id)
        .fetch_one(&mut **tx)
        .await?;
    Ok(if to_address >= KEPT_PER_SENDER_ADDRESS {
        Some(("over_cap_address", "50 messages are already waiting for that address. Cancel one or wait."))
    } else if mine >= KEPT_PER_SENDER || my_bytes + bytes > KEPT_PER_SENDER_BYTES {
        Some(("over_cap_sender", "You have 200 messages (or 5 MB) waiting. Cancel some or wait."))
    } else if theirs >= KEPT_PER_COMPUTER || their_bytes + bytes > KEPT_PER_COMPUTER_BYTES {
        Some(("over_cap_computer", "That computer has 500 messages (or 10 MB) waiting."))
    } else {
        None
    })
}

/// Sender first, then computer: every caller takes the two locks in this order.
async fn lock_send(tx: &mut Transaction<'_, Postgres>, m: &NewMessage) -> Result<(), sqlx::Error> {
    sqlx::query("SELECT pg_advisory_xact_lock(207, hashtext($1))").bind(&m.sender).execute(&mut **tx).await?;
    lock_runtime(tx, &m.runtime_id).await
}

fn trust(author: &str, owner: &str) -> &'static str {
    if author == owner {
        "owner"
    } else {
        "team"
    }
}

/// One waiting message as the computer gets it.
struct Item<'a> {
    id: &'a str,
    sender: &'a str,
    display: &'a str,
    from_address: Option<&'a str>,
    text: &'a str,
    reply_to: Option<&'a str>,
    created_at: DateTime<Utc>,
}

impl Item<'_> {
    /// `BatchItem`. The sending session rides as the author's address; it
    /// never changes `trust`, which is only about who owns the computer.
    fn batch(&self, owner: &str) -> Value {
        let mut author = json!({ "kind": "person", "userId": self.sender, "display": self.display });
        if let Some(a) = self.from_address {
            author["address"] = json!(a);
        }
        json!({
            "id": self.id, "kind": "message", "author": author, "trust": trust(self.sender, owner),
            "text": self.text, "createdAt": ts(self.created_at), "replyTo": self.reply_to,
        })
    }

    /// `LegacyMessageRequest`, for a runtime without `batch_v1`.
    fn legacy(&self, target: &str) -> Value {
        let mut from = json!({ "userId": self.sender, "display": self.display });
        if let Some(a) = self.from_address {
            from["address"] = json!(a);
        }
        json!({
            "from_kind": "team", "trust": "team", "from": from, "target": target,
            "message": self.text, "replyTo": self.reply_to, "idempotencyKey": self.id,
        })
    }
}

fn batch_body(key: &str, target: &str, session_id: &str, items: Vec<Value>) -> Value {
    let mut body = json!({ "idempotencyKey": key, "target": target, "items": items });
    if !session_id.is_empty() {
        body["sessionId"] = json!(session_id);
    }
    body
}

/// Keep a first send that no session got. `Some` = a cap is full, so it was
/// not kept; the same key may try again.
async fn keep_unsent(db: &PgPool, m: &NewMessage, id: &str, claim: &str, note: &str, wait_secs: i64) -> Result<Option<Value>, sqlx::Error> {
    let mut tx = db.begin().await?;
    lock_send(&mut tx, m).await?;
    let full = over_cap(&mut tx, m).await?;
    if full.is_some() {
        sqlx::query("DELETE FROM team_messages WHERE id = $1 AND claim_id = $2 AND pending").bind(id).bind(claim).execute(&mut *tx).await?;
    } else {
        release(&mut *tx, &[id.to_string()], claim, note, wait_secs).await?;
    }
    tx.commit().await?;
    Ok(full.map(|(code, note)| send_failed(code, note)))
}

/// A first send that may have arrived. Not capped: only a retry can tell.
async fn maybe_sent(db: &PgPool, id: &str, claim: &str, sealed: bool) -> Result<(), sqlx::Error> {
    if sealed {
        return unconfirmed(db, &[id.to_string()], claim).await;
    }
    finish(db, id, claim, "failed", "cloud", Some("not_kept"), "Sent, but not confirmed, and this server can't retry it.").await
}

/// Send now, or keep it. Returns `TeamSendResponse`.
pub async fn send(db: &PgPool, cipher: Option<&CredentialCipher>, edge: &dyn Edge, m: &NewMessage) -> Result<Value, sqlx::Error> {
    if let Some(key) = &m.idempotency_key {
        if let Some(earlier) = replayed_send(db, &m.sender, key).await? {
            return Ok(earlier);
        }
    }
    let id = format!("msg_{}", Uuid::new_v4().simple());
    let claim = Uuid::new_v4().to_string();
    let now = Utc::now();
    let sealed = cipher.and_then(|c| c.encrypt(&m.text).map_err(|e| tracing::error!("kept messages: seal failed: {e}")).ok());
    let via = if takes_batches(db, &m.runtime_id).await? { "batch" } else { "message" };

    let mut tx = db.begin().await?;
    lock_send(&mut tx, m).await?;
    let older_waits: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM team_messages WHERE runtime_id = $1 AND lower(address) = lower($2) AND pending AND kept)")
        .bind(&m.runtime_id)
        .bind(&m.address)
        .fetch_one(&mut *tx)
        .await?;
    if older_waits {
        if sealed.is_none() {
            return Ok(send_failed("not_kept", "Older messages are waiting and this server can't keep more."));
        }
        if let Some((code, note)) = over_cap(&mut tx, m).await? {
            return Ok(send_failed(code, note));
        }
    }
    let direct = !older_waits;
    let inserted = sqlx::query(
        "INSERT INTO team_messages (id, sender_user_id, sender_display, idempotency_key, owner_user_id, runtime_id, address, session_id, reply_to, \
             from_address, from_runtime_id, body_cipher, body_bytes, note, kept, batch_key, sent_target, sent_via, claim_id, claimed_until, created_at, updated_at, expires_at) \
         VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14,$15,$16,$17,$18,$19,$20,$21,$21,$22) \
         ON CONFLICT (sender_user_id, idempotency_key) DO NOTHING",
    )
    .bind(&id)
    .bind(&m.sender)
    .bind(&m.display)
    .bind(&m.idempotency_key)
    .bind(&m.owner)
    .bind(&m.runtime_id)
    .bind(&m.address)
    .bind(&m.session_id)
    .bind(&m.reply_to)
    .bind(m.from.as_ref().map(|f| &f.0))
    .bind(m.from.as_ref().map(|f| &f.1))
    .bind(&sealed)
    .bind(m.text.len() as i32)
    .bind(if direct { "Being delivered." } else { "Waiting behind older messages to that address." })
    .bind(older_waits)
    .bind(direct.then_some(&id))
    .bind(direct.then_some(&m.address))
    .bind(direct.then_some(via))
    .bind(direct.then_some(&claim))
    .bind(direct.then(|| now + Duration::seconds(DIRECT_LEASE_SECS)))
    .bind(now)
    .bind(now + Duration::days(KEPT_TTL_DAYS))
    .execute(&mut *tx)
    .await?
    .rows_affected();
    if inserted == 0 {
        // The same key, sent twice at once: the other request owns it.
        drop(tx);
        let earlier = replayed_send(db, &m.sender, m.idempotency_key.as_deref().unwrap_or_default()).await?;
        return Ok(earlier.unwrap_or_else(|| send_failed("not_kept", "Could not be sent. Try again.")));
    }
    if direct {
        let from = Author { key: m.from.as_ref().map_or(m.sender.as_str(), |f| f.0.as_str()), user_id: &m.sender };
        log_batch(&mut tx, &m.runtime_id, &m.owner, &from, &m.address).await?;
    }
    tx.commit().await?;
    if !direct {
        return view(db, &id).await;
    }

    let item = Item {
        id: &id,
        sender: &m.sender,
        display: &m.display,
        from_address: m.from.as_ref().map(|f| f.0.as_str()),
        text: &m.text,
        reply_to: m.reply_to.as_deref(),
        created_at: now,
    };
    let result = if via == "batch" {
        edge.post(&m.owner, &m.runtime_id, BATCH_PATH, &batch_body(&id, &m.address, &m.session_id, vec![item.batch(&m.owner)]), true).await
    } else {
        edge.post(&m.owner, &m.runtime_id, MESSAGE_PATH, &item.legacy(&m.address), true).await
    };
    match result {
        RelayResult::Answer { status, body } => match read_answer(status, &body, &id, via == "batch") {
            Reading::Done(o) => settle(db, &id, &claim, &o, None).await?,
            Reading::NotHere => finish(db, &id, &claim, "failed", "computer", Some("session_ended"), "That session has ended. Their computer is on, so nothing was kept.").await?,
            Reading::NotRead => finish(db, &id, &claim, "failed", "computer", Some("not_kept"), "Their computer did not accept the message.").await?,
            Reading::Wait if sealed.is_none() => finish(db, &id, &claim, "failed", "computer", Some("not_kept"), "Their computer is busy and this server can't keep messages.").await?,
            Reading::Wait => {
                if let Some(full) = keep_unsent(db, m, &id, &claim, NOTE_BUSY, RETRY_SECS).await? {
                    return Ok(full);
                }
            }
            Reading::Retry => maybe_sent(db, &id, &claim, sealed.is_some()).await?,
        },
        RelayResult::NotSent if sealed.is_none() => finish(db, &id, &claim, "failed", "cloud", Some("not_kept"), "Their computer is off and this server can't keep messages.").await?,
        RelayResult::NotSent => {
            if let Some(full) = keep_unsent(db, m, &id, &claim, NOTE_KEPT, 0).await? {
                return Ok(full);
            }
        }
        RelayResult::Unknown => maybe_sent(db, &id, &claim, sealed.is_some()).await?,
        RelayResult::Denied => finish(db, &id, &claim, "failed", "cloud", Some("not_permitted"), "You can't send to that computer any more.").await?,
        RelayResult::Unavailable => finish(db, &id, &claim, "failed", "cloud", Some("not_kept"), "Their computer is not reachable, so nothing was sent.").await?,
    }
    view(db, &id).await
}

// ------------------------------------------------------------------ settling

/// Store what the computer said. The text goes as soon as the computer has the
/// message for sure; a stored hop is asked about once more.
async fn settle(db: &PgPool, id: &str, claim: &str, o: &Outcome, note: Option<&str>) -> Result<(), sqlx::Error> {
    sqlx::query(
        "UPDATE team_messages SET state = $3, stage = $4, tier = $5, note = $6, hop_id = COALESCE($7, hop_id), progress = $8, code = NULL, \
             pending = $9 AND replays < 1, body_cipher = CASE WHEN $9 AND replays < 1 THEN body_cipher END, \
             unconfirmed = $9 AND replays < 1, replays = replays + CASE WHEN $9 THEN 1 ELSE 0 END, kept = TRUE, \
             claim_id = NULL, claimed_until = NULL, next_attempt_at = now() + make_interval(secs => $10), updated_at = now() \
         WHERE id = $1 AND claim_id = $2 AND pending",
    )
    .bind(id)
    .bind(claim)
    .bind(o.state)
    .bind(o.stage)
    .bind(o.tier)
    .bind(note.unwrap_or(&o.note))
    .bind(&o.hop_id)
    .bind(progress(o.state, o.stage))
    .bind(o.again)
    .bind(RETRY_SECS as f64)
    .execute(db)
    .await?;
    Ok(())
}

/// End a message here and wipe its text.
async fn finish(db: &PgPool, id: &str, claim: &str, state: &str, stage: &str, code: Option<&str>, note: &str) -> Result<(), sqlx::Error> {
    sqlx::query(
        "UPDATE team_messages SET state = $3, stage = $4, tier = 'pull', code = $5, note = $6, progress = 9, pending = FALSE, body_cipher = NULL, \
             claim_id = NULL, claimed_until = NULL, updated_at = now() WHERE id = $1 AND claim_id = $2 AND pending",
    )
    .bind(id)
    .bind(claim)
    .bind(state)
    .bind(stage)
    .bind(code)
    .bind(note)
    .execute(db)
    .await?;
    Ok(())
}

/// Back in the queue: this attempt did not reach the session. An earlier
/// unconfirmed attempt keeps its key, target and route.
async fn release<'e, X: sqlx::Executor<'e, Database = Postgres>>(db: X, ids: &[String], claim: &str, note: &str, wait_secs: i64) -> Result<(), sqlx::Error> {
    sqlx::query(
        "UPDATE team_messages SET kept = TRUE, fails = 0, claim_id = NULL, claimed_until = NULL, next_attempt_at = now() + make_interval(secs => $4), \
             note = CASE WHEN unconfirmed THEN note ELSE $3 END, updated_at = now(), \
             batch_key = CASE WHEN unconfirmed THEN batch_key END, sent_target = CASE WHEN unconfirmed THEN sent_target END, sent_via = CASE WHEN unconfirmed THEN sent_via END \
         WHERE id = ANY($1) AND claim_id = $2 AND pending",
    )
    .bind(ids)
    .bind(claim)
    .bind(note)
    .bind(wait_secs as f64)
    .execute(db)
    .await?;
    Ok(())
}

/// It may have arrived: retry later, with the same id, and later each time.
async fn unconfirmed(db: &PgPool, ids: &[String], claim: &str) -> Result<(), sqlx::Error> {
    sqlx::query(&format!(
        "UPDATE team_messages SET kept = TRUE, unconfirmed = TRUE, claim_id = NULL, claimed_until = NULL, note = $3, \
             next_attempt_at = now() + {}, fails = LEAST(fails + 1, 100), updated_at = now() WHERE id = ANY($1) AND claim_id = $2 AND pending",
        retry_wait_sql()
    ))
    .bind(ids)
    .bind(claim)
    .bind(NOTE_UNCONFIRMED)
    .execute(db)
    .await?;
    Ok(())
}

// ---------------------------------------------------------- list and cancel

pub const STATES: [&str; 9] = ["queued", "pushed", "delivered", "read", "held", "refused", "failed", "expired", "cancelled"];

/// The person's own sent messages, newest first.
pub async fn list(db: &PgPool, sender: &str, state: Option<&str>) -> Result<Value, ApiError> {
    if state.is_some_and(|s| !STATES.contains(&s)) {
        return Err(ApiError::BadRequest("Unknown state".into()));
    }
    let rows: Vec<Row> = sqlx::query_as(&format!("SELECT {ROW} FROM team_messages WHERE sender_user_id = $1 AND ($2::text IS NULL OR state = $2) ORDER BY seq DESC LIMIT {LIST_MAX}"))
        .bind(sender)
        .bind(state)
        .fetch_all(db)
        .await?;
    Ok(json!({ "messages": rows.iter().map(Row::message).collect::<Vec<_>>() }))
}

/// Cancel a message no computer can have seen. One statement, so it either
/// wins against a drain's claim or loses to it.
pub async fn cancel(db: &PgPool, sender: &str, id: &str) -> Result<Value, ApiError> {
    let row: Option<Row> = sqlx::query_as(&format!(
        "UPDATE team_messages SET state = 'cancelled', note = 'You cancelled it.', progress = 9, pending = FALSE, body_cipher = NULL, updated_at = now() \
         WHERE id = $1 AND sender_user_id = $2 AND pending AND claim_id IS NULL AND NOT unconfirmed RETURNING {ROW}"
    ))
    .bind(id)
    .bind(sender)
    .fetch_optional(db)
    .await?;
    if let Some(row) = row {
        return Ok(row.message());
    }
    let pending: Option<bool> = sqlx::query_scalar("SELECT pending FROM team_messages WHERE id = $1 AND sender_user_id = $2").bind(id).bind(sender).fetch_optional(db).await?;
    Err(match pending {
        None => ApiError::NotFound("No such message.".into()),
        Some(true) => ApiError::Conflict("It is already being delivered, so it can't be cancelled.".into()),
        Some(false) => ApiError::Conflict("It is already finished, so it can't be cancelled.".into()),
    })
}

// --------------------------------------------------------------------- drain

/// Drain a computer in the background: after its heartbeat, or when something
/// new waits for it. Never blocks or fails the caller. A second kick while one
/// runs makes it go round once more.
pub fn kick(state: &Arc<ApiState>, runtime_id: &str) {
    static RUNNING: OnceLock<Mutex<HashMap<String, bool>>> = OnceLock::new();
    let running = || RUNNING.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner());
    {
        let mut map = running();
        if let Some(again) = map.get_mut(runtime_id) {
            *again = true;
            return;
        }
        map.insert(runtime_id.to_string(), false);
    }
    let (state, runtime_id) = (state.clone(), runtime_id.to_string());
    tokio::spawn(async move {
        loop {
            let (s, r) = (state.clone(), runtime_id.clone());
            // Its own task, so that a panic cannot leave the computer marked as draining.
            match tokio::spawn(async move { drain_connected(s, &r).await }).await {
                Ok(Ok(())) => {}
                Ok(Err(e)) => tracing::warn!(%runtime_id, "kept messages: drain failed: {e}"),
                Err(e) => tracing::error!(%runtime_id, "kept messages: drain stopped: {e}"),
            }
            let mut map = running();
            if map.insert(runtime_id.clone(), false) != Some(true) {
                map.remove(&runtime_id);
                return;
            }
        }
    });
}

async fn drain_connected(state: Arc<ApiState>, runtime_id: &str) -> Result<(), sqlx::Error> {
    if !runtime_relay::runtime_is_connected(runtime_id).await {
        return Ok(());
    }
    let owner: Option<String> = sqlx::query_scalar("SELECT user_id FROM runtime_devices WHERE id = $1 AND user_id IS NOT NULL AND revoked_at IS NULL").bind(runtime_id).fetch_optional(&state.db).await?;
    let Some(owner) = owner else { return Ok(()) };
    drain_runtime(&state.db, state.credential_cipher.as_deref(), &CloudEdge(state.clone()), &owner, runtime_id).await
}

#[derive(Debug, sqlx::FromRow)]
struct Waiting {
    id: String,
    sender_user_id: String,
    owner_user_id: String,
    address: String,
    session_id: String,
    from_address: Option<String>,
    body_bytes: i32,
    batch_key: Option<String>,
    sent_target: Option<String>,
    sent_via: Option<String>,
    claimed: bool,
    due: bool,
}

#[derive(Debug, sqlx::FromRow)]
struct Claimed {
    id: String,
    seq: i64,
    sender_display: String,
    reply_to: Option<String>,
    from_address: Option<String>,
    from_runtime_id: Option<String>,
    body_cipher: Option<String>,
    created_at: DateTime<Utc>,
}

struct Claim {
    id: String,
    key: String,
    sender: String,
    /// The computer's owner when the message was accepted.
    owner: String,
    session_id: String,
    target: String,
    /// The address now belongs to a later session than the one written to.
    earlier: bool,
    batch: bool,
    rows: Vec<Claimed>,
}

/// Where a waiting message goes now: the session it was written to, else the
/// same address. Once it may have been delivered, only the same target.
fn resolve(w: &Waiting, live: &[(String, String)]) -> Option<(String, bool)> {
    let at = |a: &str| live.iter().find(|(x, _)| x.eq_ignore_ascii_case(a));
    if let Some(sent) = &w.sent_target {
        return at(sent).map(|_| (sent.clone(), false));
    }
    if !w.session_id.is_empty() {
        if let Some((address, _)) = live.iter().find(|(_, s)| s == &w.session_id) {
            return Some((address.clone(), false));
        }
    }
    at(&w.address).map(|(address, s)| (address.clone(), !w.session_id.is_empty() && !s.is_empty()))
}

/// Claim the next batch for this computer: the oldest messages of the first
/// address that is free, due, live and within the limits.
async fn claim_next(db: &PgPool, owner: &str, runtime_id: &str, batches: bool) -> Result<Option<Claim>, sqlx::Error> {
    let mut tx = db.begin().await?;
    lock_runtime(&mut tx, runtime_id).await?;
    let waiting: Vec<Waiting> = sqlx::query_as(&format!(
        "SELECT id, sender_user_id, owner_user_id, address, session_id, from_address, body_bytes, batch_key, sent_target, sent_via, \
             COALESCE(claimed_until > now(), FALSE) AS claimed, next_attempt_at <= now() AS due \
         FROM team_messages WHERE runtime_id = $1 AND pending AND body_cipher IS NOT NULL AND expires_at > now() AND NOT {ASIDE} ORDER BY seq LIMIT 1000",
    ))
    .bind(runtime_id)
    .fetch_all(&mut *tx)
    .await?;
    if waiting.is_empty() {
        return Ok(None);
    }
    let live = live_sessions(&mut tx, runtime_id).await?;
    if !batches {
        let recent: i64 = sqlx::query_scalar("SELECT count(*) FROM agent_delivery_log WHERE runtime_id = $1 AND sent_at > now() - make_interval(mins => $2::int)")
            .bind(runtime_id)
            .bind(PAIR_WINDOW_MINS as i32)
            .fetch_one(&mut *tx)
            .await?;
        if recent >= LEGACY_DRAIN_RATE {
            return Ok(None);
        }
    }
    let mut seen = HashSet::new();
    for head in &waiting {
        let address = head.address.to_lowercase();
        if !seen.insert(address.clone()) {
            continue;
        }
        let queue: Vec<&Waiting> = waiting.iter().filter(|w| w.address.to_lowercase() == address).collect();
        if queue.iter().any(|w| w.claimed) || !head.due {
            continue;
        }
        let Some((target, earlier)) = resolve(head, &live) else { continue };
        let via = head.sent_via.clone().unwrap_or_else(|| if batches { "batch" } else { "message" }.to_string());
        let picked: Vec<&Waiting> = if head.batch_key.is_some() {
            // The same batch again, so that the computer can recognise it.
            queue.iter().copied().filter(|w| w.batch_key == head.batch_key).collect()
        } else if via == "message" {
            vec![head]
        } else {
            let mut bytes = 0;
            queue
                .iter()
                .copied()
                .take_while(|w| {
                    bytes += i64::from(w.body_bytes);
                    w.batch_key.is_none()
                        && w.due
                        && w.sender_user_id == head.sender_user_id
                        && w.owner_user_id == head.owner_user_id
                        && w.session_id == head.session_id
                        && w.from_address == head.from_address
                        && (bytes <= BATCH_MAX_BYTES || w.id == head.id)
                })
                .take(BATCH_MAX_ITEMS)
                .collect()
        };
        let from = Author { key: head.from_address.as_deref().unwrap_or(head.sender_user_id.as_str()), user_id: &head.sender_user_id };
        if !within_limits(&mut tx, runtime_id, &from, &target).await? {
            continue;
        }
        let key = head.batch_key.clone().unwrap_or_else(|| if picked.len() == 1 { head.id.clone() } else { format!("batch_{}", Uuid::new_v4().simple()) });
        let claim = Uuid::new_v4().to_string();
        let ids: Vec<String> = picked.iter().map(|w| w.id.clone()).collect();
        // Re-checked here: a cancel or a receipt may have won since the read above.
        // A claim that lapsed was cut off mid-send, so it may have arrived.
        let mut rows: Vec<Claimed> = sqlx::query_as(
            "UPDATE team_messages SET claim_id = $2, claimed_until = now() + make_interval(secs => $3), batch_key = $4, sent_target = $5, sent_via = $6, \
                 unconfirmed = unconfirmed OR claim_id IS NOT NULL \
             WHERE id = ANY($1) AND pending AND body_cipher IS NOT NULL AND (claimed_until IS NULL OR claimed_until <= now()) \
             RETURNING id, seq, sender_display, reply_to, from_address, from_runtime_id, body_cipher, created_at",
        )
        .bind(&ids)
        .bind(&claim)
        .bind(CLAIM_LEASE_SECS as f64)
        .bind(&key)
        .bind(&target)
        .bind(&via)
        .fetch_all(&mut *tx)
        .await?;
        if rows.is_empty() {
            continue;
        }
        rows.sort_by_key(|r| r.seq);
        log_batch(&mut tx, runtime_id, owner, &from, &target).await?;
        let out = Claim {
            id: claim,
            key,
            sender: head.sender_user_id.clone(),
            owner: head.owner_user_id.clone(),
            session_id: head.session_id.clone(),
            target,
            earlier,
            batch: via == "batch",
            rows,
        };
        tx.commit().await?;
        return Ok(Some(out));
    }
    Ok(None)
}

/// Deliver everything that is due on one connected computer. Stops at the
/// first sign that it is gone again; the next heartbeat goes on from there.
pub async fn drain_runtime(db: &PgPool, cipher: Option<&CredentialCipher>, edge: &dyn Edge, owner: &str, runtime_id: &str) -> Result<(), sqlx::Error> {
    if let Some(cipher) = cipher {
        let batches = takes_batches(db, runtime_id).await?;
        while let Some(claim) = claim_next(db, owner, runtime_id, batches).await? {
            if !deliver(db, cipher, edge, owner, runtime_id, claim).await? {
                return Ok(());
            }
        }
    }
    super::room_outbox::drain_runtime(db, cipher, edge, owner, runtime_id).await
}

/// `false` when the computer stopped answering.
async fn deliver(db: &PgPool, cipher: &CredentialCipher, edge: &dyn Edge, owner: &str, runtime_id: &str, claim: Claim) -> Result<bool, sqlx::Error> {
    // Checked again now, not only when it was accepted (D8).
    let mut permit = if claim.owner == owner { may_reach(edge, &claim.sender, owner).await } else { Permit::No };
    if let (Permit::Yes, Some(row)) = (permit, claim.rows.first()) {
        if let Some(from) = &row.from_address {
            if own_address(db, &claim.sender, from, row.from_runtime_id.as_deref()).await?.is_none() {
                permit = Permit::No;
            }
        }
    }
    let ids: Vec<String> = claim.rows.iter().map(|r| r.id.clone()).collect();
    match permit {
        Permit::Yes => {}
        Permit::Unsure => {
            release(db, &ids, &claim.id, "Waiting to check that you may still send there.", RETRY_SECS).await?;
            return Ok(true);
        }
        Permit::No => {
            for id in &ids {
                finish(db, id, &claim.id, "refused", "cloud", Some("not_permitted"), NOTE_NOT_PERMITTED).await?;
            }
            return Ok(true);
        }
    }
    let mut texts = Vec::new();
    for row in &claim.rows {
        match cipher.decrypt(row.body_cipher.as_deref().unwrap_or_default()) {
            Ok(text) => texts.push((row, text)),
            Err(e) => {
                tracing::error!(message = %row.id, "kept messages: cannot open the stored text: {e}");
                finish(db, &row.id, &claim.id, "failed", "cloud", None, "The kept text could not be read.").await?;
            }
        }
    }
    let items: Vec<Item> = texts
        .iter()
        .map(|(row, text)| Item {
            id: &row.id,
            sender: &claim.sender,
            display: &row.sender_display,
            from_address: row.from_address.as_deref(),
            text,
            reply_to: row.reply_to.as_deref(),
            created_at: row.created_at,
        })
        .collect();
    let Some(first) = items.first() else { return Ok(true) };
    let result = if claim.batch {
        let body = batch_body(&claim.key, &claim.target, &claim.session_id, items.iter().map(|i| i.batch(owner)).collect());
        edge.post(owner, runtime_id, BATCH_PATH, &body, false).await
    } else {
        edge.post(owner, runtime_id, MESSAGE_PATH, &first.legacy(&claim.target), false).await
    };
    let ids: Vec<String> = items.iter().map(|i| i.id.to_string()).collect();
    match result {
        RelayResult::Answer { status, body } => {
            for id in &ids {
                match read_answer(status, &body, id, claim.batch) {
                    Reading::Done(o) => {
                        let note = (claim.earlier && o.stage == "session").then_some(EARLIER_SESSION);
                        settle(db, id, &claim.id, &o, note).await?;
                    }
                    Reading::NotHere => release(db, &[id.clone()], &claim.id, "Their computer is on. Waiting for that session.", RETRY_SECS).await?,
                    Reading::NotRead => release(db, &[id.clone()], &claim.id, NOTE_KEPT, RETRY_SECS).await?,
                    Reading::Wait => release(db, &[id.clone()], &claim.id, NOTE_BUSY, RETRY_SECS).await?,
                    Reading::Retry => unconfirmed(db, &[id.clone()], &claim.id).await?,
                }
            }
            // Also after a 5xx: the computer did not go away, so the other addresses get their turn.
            Ok(true)
        }
        RelayResult::NotSent => {
            release(db, &ids, &claim.id, NOTE_KEPT, 0).await?;
            Ok(false)
        }
        RelayResult::Unknown => {
            unconfirmed(db, &ids, &claim.id).await?;
            Ok(false)
        }
        RelayResult::Denied => {
            for id in &ids {
                finish(db, id, &claim.id, "failed", "cloud", Some("not_permitted"), "Their computer was removed.").await?;
            }
            Ok(true)
        }
        RelayResult::Unavailable => {
            release(db, &ids, &claim.id, NOTE_KEPT, RETRY_SECS).await?;
            Ok(false)
        }
    }
}

// ------------------------------------------------------- receipts and sweep

/// One heartbeat receipt, checked.
pub struct Receipt<'a> {
    pub id: &'a str,
    pub target: &'a str,
    pub hop_id: Option<&'a str>,
    pub state: &'a str,
    pub stage: &'a str,
    pub tier: Option<&'a str>,
    pub note: Option<String>,
    pub at: DateTime<Utc>,
}

pub fn parse_receipt(v: &Value) -> Option<Receipt<'_>> {
    let text = |k: &str| v[k].as_str().filter(|s| !s.is_empty() && s.len() <= 200);
    let state = text("state").filter(|s| ["queued", "pushed", "delivered", "read", "held", "refused", "failed"].contains(s))?;
    let now = Utc::now();
    Some(Receipt {
        id: text("id")?,
        target: text("target")?,
        hop_id: text("hopId"),
        state,
        // Only the cloud holds messages at stage `cloud`.
        stage: if v["stage"] == "session" { "session" } else { "computer" },
        tier: text("tier").filter(|t| ["push", "turn", "pull"].contains(t)),
        note: text("note").map(|n| clip(n, 140)),
        at: v["at"].as_str().and_then(|a| DateTime::parse_from_rfc3339(a).ok()).map_or(now, |a| a.with_timezone(&Utc)).min(now),
    })
}

/// Later changes a computer reports for what it was sent. Only its own, only
/// forward, and safe to repeat.
pub async fn apply_receipts(db: &PgPool, runtime_id: &str, parsed: &Value) -> Result<(), sqlx::Error> {
    for receipt in parsed["messageReceipts"].as_array().into_iter().flatten().take(100).filter_map(parse_receipt) {
        // A stored hop of an unconfirmed message still needs the retry that makes the computer deliver it.
        let landed = receipt.state != "queued" || receipt.stage == "session";
        let note = receipt.note.clone().unwrap_or_else(|| default_note(receipt.state, receipt.stage).to_string());
        let changed = sqlx::query(&format!(
            "UPDATE team_messages SET state = $4, stage = $5, tier = COALESCE($6, tier), note = $7, hop_id = COALESCE($8, hop_id), progress = $9, updated_at = GREATEST(created_at, $10), \
                 pending = pending AND NOT $11, body_cipher = CASE WHEN $11 THEN NULL ELSE body_cipher END \
             WHERE id = $1 AND runtime_id = $2 AND lower(COALESCE(sent_target, address)) = lower($3) AND {}",
            forward_sql(9)
        ))
        .bind(receipt.id)
        .bind(runtime_id)
        .bind(receipt.target)
        .bind(receipt.state)
        .bind(receipt.stage)
        .bind(receipt.tier)
        .bind(&note)
        .bind(receipt.hop_id)
        .bind(progress(receipt.state, receipt.stage))
        .bind(receipt.at)
        .bind(landed)
        .execute(db)
        .await?
        .rows_affected();
        if changed == 0 {
            super::room_outbox::apply_receipt(db, runtime_id, &receipt).await?;
        }
    }
    Ok(())
}

pub fn default_note(state: &str, stage: &str) -> &'static str {
    match (state, stage) {
        ("queued", "session") => "Lands when the session next checks in.",
        ("queued", _) => "On their computer, not yet in the session.",
        ("pushed", _) => "Waiting for the session to confirm.",
        ("delivered", _) => "Delivered.",
        ("read", _) => "The session read it.",
        ("held", _) => "Held for their approval.",
        ("refused", _) => "Their agent refused the message.",
        _ => "Could not be delivered.",
    }
}

/// Once a minute: end what can no longer be delivered, then drop old rows.
pub async fn sweep(db: &PgPool, now: DateTime<Utc>) -> Result<(), sqlx::Error> {
    const END: &str = "progress = 9, pending = FALSE, body_cipher = NULL, claim_id = NULL, claimed_until = NULL, updated_at = $1";
    const FREE: &str = "pending AND (claimed_until IS NULL OR claimed_until <= $1)";
    sqlx::query(&format!("UPDATE team_messages SET state = 'expired', stage = 'cloud', note = 'Not delivered within {KEPT_TTL_DAYS} days.', {END} WHERE {FREE} AND expires_at <= $1"))
        .bind(now)
        .execute(db)
        .await?;
    // No text to retry with: the server had no cipher and stopped mid-send.
    sqlx::query(&format!("UPDATE team_messages SET state = 'failed', code = 'not_kept', note = 'Could not be confirmed, and this server can''t retry it.', {END} WHERE {FREE} AND body_cipher IS NULL"))
        .bind(now)
        .execute(db)
        .await?;
    sqlx::query(&format!(
        "UPDATE team_messages m SET state = 'failed', code = 'not_permitted', note = 'Their computer was removed.', {END} \
         WHERE {FREE} AND NOT EXISTS (SELECT 1 FROM runtime_devices d WHERE d.id = m.runtime_id AND d.revoked_at IS NULL)"
    ))
    .bind(now)
    .execute(db)
    .await?;
    let receipts = now - Duration::days(RECEIPT_TTL_DAYS);
    // Final receipts, and ones an older computer never reported on again.
    sqlx::query("DELETE FROM team_messages WHERE NOT pending AND ((progress >= 4 AND updated_at < $1) OR expires_at < $1)").bind(receipts).execute(db).await?;
    sqlx::query("DELETE FROM team_addresses WHERE last_seen < $1").bind(now - Duration::days(ADDRESS_MEMORY_DAYS)).execute(db).await?;
    sqlx::query("DELETE FROM agent_delivery_log WHERE sent_at < $1").bind(now - Duration::hours(1)).execute(db).await?;
    super::room_outbox::sweep(db, now).await
}

#[cfg(test)]
#[path = "kept_messages_tests.rs"]
pub(crate) mod tests;
