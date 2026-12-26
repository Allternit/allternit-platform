//! Room posts on their way to each agent (contracts/agent-rooms).
//!
//! `agent_room_receipts` is both the receipt and the queue: one row per post
//! and member. A member that must be woken gets everything it has not had yet
//! as one `deliver-batch`, at most once a minute per room. Runs after the kept
//! messages in the same drain ([`super::kept_messages::drain_runtime`]) and
//! follows the same rule: what may have arrived is only retried as the very
//! same batch, and later each time it fails.
//!
//! [`move_receipt`] and [`end_receipts`] are the only writers of a receipt's
//! state; each adds a trace row with every change and never edits one.

use allternit_cloud_core::CredentialCipher;
use chrono::{DateTime, Duration, Utc};
use serde_json::{json, Value};
use sqlx::{PgPool, Postgres, Transaction};
use uuid::Uuid;

use super::kept_messages::{
    default_note, forward_sql, live_sessions, lock_runtime, log_batch, may_reach, no_answer, progress, read_answer, retry_wait_sql, takes_batches, ts, within_limits, Author, Edge, Permit, Reading,
    Receipt, RelayResult, ASIDE, BATCH_MAX_BYTES, BATCH_MAX_ITEMS, BATCH_PATH, CLAIM_LEASE_SECS, KEPT_TTL_DAYS, NOTE_BUSY, NOTE_KEPT, NOTE_NOT_PERMITTED, NOTE_UNCONFIRMED, RECEIPT_TTL_DAYS,
    RETRY_SECS,
};

/// How long room posts are kept. DEFAULT WAITING FOR EOJ.
pub const ROOM_HISTORY_DAYS: i64 = 30;
pub const ROOM_HISTORY_POSTS: i64 = 2000;
/// At most one batch per member per room in this time.
pub const MEMBER_BATCH_SECS: i64 = 60;
/// What a member that fell behind gets, plus a count of what is older.
pub const CATCHUP_POSTS: usize = 20;
pub const CATCHUP_BYTES: i64 = 32 * 1024;
const NOTE_SKIPPED: &str = "Skipped while catching up. It is in the room history.";

// ------------------------------------------------------------ receipt states

/// A new state for one receipt.
pub struct Change<'a> {
    pub state: &'a str,
    pub stage: &'a str,
    pub tier: Option<&'a str>,
    pub note: &'a str,
    pub hop_id: Option<&'a str>,
    pub at: DateTime<Utc>,
}

/// Move one receipt forward and add the step to its trace. A step back or a
/// repeat changes nothing. Confirmed delivery moves the member's position.
pub async fn move_receipt(tx: &mut Transaction<'_, Postgres>, post_id: &str, member_id: &str, c: &Change<'_>) -> Result<bool, sqlx::Error> {
    let moved = sqlx::query(&format!(
        "WITH moved AS ( \
             UPDATE agent_room_receipts SET state = $3, stage = $4, tier = COALESCE($5, tier), note = $6, hop_id = COALESCE($7, hop_id), progress = $8, at = GREATEST(at, $9) \
             WHERE post_id = $1 AND member_id = $2 AND {} RETURNING post_id, member_id, state, stage, note, at) \
         INSERT INTO agent_room_receipt_trace (post_id, member_id, state, stage, note, at) SELECT post_id, member_id, state, stage, left(note, 140), at FROM moved",
        forward_sql(8)
    ))
    .bind(post_id)
    .bind(member_id)
    .bind(c.state)
    .bind(c.stage)
    .bind(c.tier)
    .bind(c.note)
    .bind(c.hop_id)
    .bind(progress(c.state, c.stage))
    .bind(c.at)
    .execute(&mut **tx)
    .await?
    .rows_affected()
        > 0;
    if moved && matches!(c.state, "delivered" | "read") {
        sqlx::query("UPDATE agent_room_members SET delivered_seq = GREATEST(delivered_seq, (SELECT seq FROM agent_room_posts WHERE id = $2)) WHERE id = $1")
            .bind(member_id)
            .bind(post_id)
            .execute(&mut **tx)
            .await?;
    }
    Ok(moved)
}

/// Which waiting receipts [`end_receipts`] ends.
pub enum Which<'a> {
    /// Everything still waiting for these members (they left the room).
    Members(&'a [String]),
    /// What one member skipped: its waiting posts before `seq`, except a batch
    /// that failed and is still being retried.
    Before(&'a str, i64),
    /// One post for one member, only while no computer can have seen it.
    One(&'a str, &'a str),
    /// Everything that has waited since before this time.
    OlderThan(DateTime<Utc>),
}

/// End waiting receipts, with their trace. Returns how many ended.
pub async fn end_receipts(tx: &mut Transaction<'_, Postgres>, which: Which<'_>, state: &str, note: &str) -> Result<u64, sqlx::Error> {
    type Filter = (Option<Vec<String>>, Option<i64>, Option<DateTime<Utc>>, Option<String>);
    let (members, before, older, post): Filter = match which {
        Which::Members(ids) => (Some(ids.to_vec()), None, None, None),
        Which::Before(id, seq) => (Some(vec![id.to_string()]), Some(seq), None, None),
        Which::One(post, id) => (Some(vec![id.to_string()]), None, None, Some(post.to_string())),
        Which::OlderThan(t) => (None, None, Some(t), None),
    };
    let ended = sqlx::query(
        "WITH ended AS ( \
             UPDATE agent_room_receipts SET state = $1, note = $2, progress = 9, pending = FALSE, claim_id = NULL, claimed_until = NULL, at = GREATEST(at, now()) \
             WHERE pending AND ($3::text[] IS NULL OR member_id = ANY($3)) AND ($4::bigint IS NULL OR (seq < $4 AND batch_key IS NULL)) \
               AND ($5::timestamptz IS NULL OR (created_at < $5 AND (claimed_until IS NULL OR claimed_until <= now()))) \
               AND ($6::text IS NULL OR (post_id = $6 AND claim_id IS NULL AND NOT unconfirmed)) \
             RETURNING post_id, member_id, state, stage, note, at) \
         INSERT INTO agent_room_receipt_trace (post_id, member_id, state, stage, note, at) SELECT post_id, member_id, state, stage, left(note, 140), at FROM ended",
    )
    .bind(state)
    .bind(note)
    .bind(members)
    .bind(before)
    .bind(older)
    .bind(post)
    .execute(&mut **tx)
    .await?;
    Ok(ended.rows_affected())
}

/// Apply one heartbeat receipt from `runtime_id` to a room post. `false` when
/// it is not a post for an agent on that computer.
pub async fn apply_receipt(db: &PgPool, runtime_id: &str, r: &Receipt<'_>) -> Result<bool, sqlx::Error> {
    let mut tx = db.begin().await?;
    let member: Option<String> = sqlx::query_scalar(
        "SELECT m.id FROM agent_room_receipts x JOIN agent_room_members m ON m.id = x.member_id \
         WHERE x.post_id = $1 AND m.runtime_id = $2 AND m.address_key = lower($3)",
    )
    .bind(r.id)
    .bind(runtime_id)
    .bind(r.target)
    .fetch_optional(&mut *tx)
    .await?;
    let Some(member) = member else { return Ok(false) };
    let note = r.note.as_deref().unwrap_or_else(|| default_note(r.state, r.stage));
    let change = Change { state: r.state, stage: r.stage, tier: r.tier, note, hop_id: r.hop_id, at: r.at };
    let moved = move_receipt(&mut tx, r.id, &member, &change).await?;
    // A stored hop of an unconfirmed batch still needs the retry that makes the computer deliver it.
    if moved && (r.state != "queued" || r.stage == "session") {
        sqlx::query("UPDATE agent_room_receipts SET pending = FALSE WHERE post_id = $1 AND member_id = $2").bind(r.id).bind(&member).execute(&mut *tx).await?;
    }
    tx.commit().await?;
    Ok(moved)
}

// --------------------------------------------------------------------- drain

#[derive(Debug, sqlx::FromRow)]
struct Due {
    id: String,
    room_id: String,
    owner_user_id: String,
    address: String,
    room_name: String,
    room_owner: String,
}

#[derive(Debug, Clone, sqlx::FromRow)]
struct Post {
    id: String,
    seq: i64,
    author_kind: String,
    author_user_id: String,
    author_display: String,
    author_member_id: Option<String>,
    author_address: Option<String>,
    body_cipher: String,
    body_bytes: i32,
    reply_to: Option<String>,
    depth: i32,
    created_at: DateTime<Utc>,
    wake: bool,
    batch_key: Option<String>,
}

struct Claim {
    id: String,
    key: String,
    member: Due,
    session_id: String,
    posts: Vec<Post>,
    older: i64,
}

/// All that waits when it fits one batch, else the newest that fit a catch-up
/// (always at least one). `posts` is oldest first, and so is the result.
fn pick(posts: Vec<Post>) -> Vec<Post> {
    // An unconfirmed batch goes again exactly as it was.
    if let Some(key) = posts.iter().find_map(|p| p.batch_key.clone()) {
        return posts.into_iter().filter(|p| p.batch_key.as_ref() == Some(&key)).collect();
    }
    let total: i64 = posts.iter().map(|p| i64::from(p.body_bytes)).sum();
    if posts.len() <= BATCH_MAX_ITEMS && total <= BATCH_MAX_BYTES {
        return posts;
    }
    let mut bytes = 0;
    let mut from = posts.len();
    for (i, p) in posts.iter().enumerate().rev().take(CATCHUP_POSTS) {
        bytes += i64::from(p.body_bytes);
        if bytes > CATCHUP_BYTES && from < posts.len() {
            break;
        }
        from = i;
    }
    posts.into_iter().skip(from).collect()
}

/// Claim the next member on this computer that must be woken and may be now.
async fn claim_next(db: &PgPool, owner: &str, runtime_id: &str) -> Result<Option<Claim>, sqlx::Error> {
    let mut tx = db.begin().await?;
    lock_runtime(&mut tx, runtime_id).await?;
    // While a room is paused, only a person's post wakes anyone. A new post
    // waits for an unconfirmed batch, until that has failed often enough.
    let due: Vec<Due> = sqlx::query_as(&format!(
        "SELECT m.id, m.room_id, m.owner_user_id, m.address, r.name AS room_name, r.owner_user_id AS room_owner \
         FROM agent_room_members m JOIN agent_rooms r ON r.id = m.room_id \
         WHERE m.runtime_id = $1 AND (m.last_batch_at IS NULL OR m.last_batch_at <= now() - make_interval(secs => $2)) \
           AND NOT EXISTS (SELECT 1 FROM agent_room_receipts x WHERE x.member_id = m.id AND x.pending AND x.claimed_until > now()) \
           AND NOT EXISTS (SELECT 1 FROM agent_room_receipts x WHERE x.member_id = m.id AND x.pending AND x.batch_key IS NOT NULL AND x.next_attempt_at > now() AND NOT {ASIDE}) \
           AND EXISTS (SELECT 1 FROM agent_room_receipts x WHERE x.member_id = m.id AND x.pending AND x.next_attempt_at <= now() \
                         AND (x.batch_key IS NOT NULL OR (x.wake AND (r.paused_at IS NULL OR NOT x.agent_wake)))) \
         ORDER BY m.last_batch_at NULLS FIRST, m.id",
    ))
    .bind(runtime_id)
    .bind(MEMBER_BATCH_SECS as f64)
    .fetch_all(&mut *tx)
    .await?;
    if due.is_empty() {
        return Ok(None);
    }
    let live = live_sessions(&mut tx, runtime_id).await?;
    for member in due {
        let Some((_, session_id)) = live.iter().find(|(a, _)| a.eq_ignore_ascii_case(&member.address)).cloned() else { continue };
        let waiting: Vec<Post> = sqlx::query_as(&format!(
            "SELECT p.id, p.seq, p.author_kind, p.author_user_id, p.author_display, p.author_member_id, p.author_address, p.body_cipher, p.body_bytes, p.reply_to, p.depth, p.created_at, \
                 x.wake, x.batch_key \
             FROM agent_room_receipts x JOIN agent_room_posts p ON p.id = x.post_id WHERE x.member_id = $1 AND x.pending AND NOT {ASIDE} ORDER BY x.seq",
        ))
        .bind(&member.id)
        .fetch_all(&mut *tx)
        .await?;
        let posts = pick(waiting);
        let Some(first) = posts.first() else { continue };
        // One author: from them. Several: from the room.
        let key_of = |p: &Post| p.author_address.clone().unwrap_or_else(|| p.author_user_id.clone());
        let (author_key, author_user) = if posts.iter().all(|p| key_of(p) == key_of(first)) {
            (key_of(first), first.author_user_id.clone())
        } else {
            (member.room_id.clone(), member.room_id.clone())
        };
        let from = Author { key: &author_key, user_id: &author_user };
        if !within_limits(&mut tx, runtime_id, &from, &member.address).await? {
            continue;
        }
        let older: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM agent_room_posts p JOIN agent_room_members m ON m.id = $1 \
             WHERE p.room_id = m.room_id AND p.seq > GREATEST(m.joined_seq, m.delivered_seq) AND p.seq < $2 AND p.author_key <> m.id \
               AND NOT EXISTS (SELECT 1 FROM agent_room_receipts x WHERE x.post_id = p.id AND x.member_id = m.id AND (x.stage <> 'cloud' OR x.state = 'cancelled'))",
        )
        .bind(&member.id)
        .bind(first.seq)
        .fetch_one(&mut *tx)
        .await?;
        let key = first.batch_key.clone().unwrap_or_else(|| format!("batch_{}", Uuid::new_v4().simple()));
        let id = Uuid::new_v4().to_string();
        let ids: Vec<String> = posts.iter().map(|p| p.id.clone()).collect();
        // A claim that lapsed was cut off mid-send, so it may have arrived.
        // Only what is claimed is sent: a cancel may have won since the read above.
        let claimed: Vec<String> = sqlx::query_scalar(
            "UPDATE agent_room_receipts SET claim_id = $3, claimed_until = now() + make_interval(secs => $4), batch_key = $5, unconfirmed = unconfirmed OR claim_id IS NOT NULL \
             WHERE member_id = $1 AND post_id = ANY($2) AND pending RETURNING post_id",
        )
        .bind(&member.id)
        .bind(&ids)
        .bind(&id)
        .bind(CLAIM_LEASE_SECS as f64)
        .bind(&key)
        .fetch_all(&mut *tx)
        .await?;
        let posts: Vec<Post> = posts.into_iter().filter(|p| claimed.contains(&p.id)).collect();
        if posts.is_empty() {
            continue;
        }
        sqlx::query("UPDATE agent_room_members SET last_batch_at = now() WHERE id = $1").bind(&member.id).execute(&mut *tx).await?;
        log_batch(&mut tx, runtime_id, owner, &from, &member.address).await?;
        tx.commit().await?;
        return Ok(Some(Claim { id, key, member, session_id, posts, older }));
    }
    Ok(None)
}

/// Deliver what is due to the agents on one connected computer. An older
/// runtime without `batch_v1` gets no room posts; its members show "Update
/// Allternit on this computer".
pub async fn drain_runtime(db: &PgPool, cipher: Option<&CredentialCipher>, edge: &dyn Edge, owner: &str, runtime_id: &str) -> Result<(), sqlx::Error> {
    let Some(cipher) = cipher else { return Ok(()) };
    if !takes_batches(db, runtime_id).await? {
        return Ok(());
    }
    while let Some(claim) = claim_next(db, owner, runtime_id).await? {
        if !deliver(db, cipher, edge, owner, runtime_id, claim).await? {
            break;
        }
    }
    Ok(())
}

/// Back in the queue: this attempt did not reach the session.
async fn release(db: &PgPool, claim: &Claim, note: &str, wait_secs: i64) -> Result<(), sqlx::Error> {
    sqlx::query(
        "UPDATE agent_room_receipts SET fails = 0, claim_id = NULL, claimed_until = NULL, next_attempt_at = now() + make_interval(secs => $4), \
             note = CASE WHEN unconfirmed THEN note ELSE $3 END, batch_key = CASE WHEN unconfirmed THEN batch_key END \
         WHERE member_id = $1 AND claim_id = $2 AND pending",
    )
    .bind(&claim.member.id)
    .bind(&claim.id)
    .bind(note)
    .bind(wait_secs as f64)
    .execute(db)
    .await?;
    Ok(())
}

/// It may have arrived: the same batch goes again, later each time.
async fn unconfirmed(db: &PgPool, claim: &Claim) -> Result<(), sqlx::Error> {
    sqlx::query(&format!(
        "UPDATE agent_room_receipts SET unconfirmed = TRUE, claim_id = NULL, claimed_until = NULL, note = $3, next_attempt_at = now() + {}, fails = LEAST(fails + 1, 100) \
         WHERE member_id = $1 AND claim_id = $2 AND pending",
        retry_wait_sql()
    ))
    .bind(&claim.member.id)
    .bind(&claim.id)
    .bind(NOTE_UNCONFIRMED)
    .execute(db)
    .await?;
    Ok(())
}

/// `false` when the computer stopped answering.
async fn deliver(db: &PgPool, cipher: &CredentialCipher, edge: &dyn Edge, owner: &str, runtime_id: &str, claim: Claim) -> Result<bool, sqlx::Error> {
    // Checked again now: the agent's owner must still own this computer and
    // share an organization with the room's owner.
    let permit = if claim.member.owner_user_id == owner { may_reach(edge, owner, &claim.member.room_owner).await } else { Permit::No };
    match permit {
        Permit::Yes => {}
        Permit::Unsure => {
            release(db, &claim, "Waiting to check that this agent may still be in the room.", RETRY_SECS).await?;
            return Ok(true);
        }
        Permit::No => {
            finish(db, &claim, "refused", NOTE_NOT_PERMITTED).await?;
            return Ok(true);
        }
    }
    let mut items = Vec::new();
    for p in &claim.posts {
        let text = match cipher.decrypt(&p.body_cipher) {
            Ok(text) => text,
            Err(e) => {
                tracing::error!(post = %p.id, "agent rooms: cannot open the stored text: {e}");
                "[This post could not be read.]".to_string()
            }
        };
        let mut author = json!({ "kind": p.author_kind, "userId": p.author_user_id, "display": p.author_display });
        if let (Some(member), Some(address)) = (&p.author_member_id, &p.author_address) {
            author["memberId"] = json!(member);
            author["address"] = json!(address);
        }
        let trust = if p.author_user_id == owner { "owner" } else { "team" };
        items.push(json!({ "id": p.id, "kind": "post", "author": author, "trust": trust, "text": text, "createdAt": ts(p.created_at), "replyTo": p.reply_to }));
    }
    let mut body = json!({
        "idempotencyKey": claim.key, "target": claim.member.address, "items": items,
        "room": { "roomId": claim.member.room_id, "name": claim.member.room_name, "memberId": claim.member.id, "olderCount": claim.older },
    });
    if !claim.session_id.is_empty() {
        body["sessionId"] = json!(claim.session_id);
    }
    match edge.post(owner, runtime_id, BATCH_PATH, &body, false).await {
        // This batch failed, the computer did not go away: the other agents get their turn.
        RelayResult::Answer { status, .. } if no_answer(status) => {
            unconfirmed(db, &claim).await?;
            Ok(true)
        }
        RelayResult::Answer { status, body } => {
            settle(db, &claim, status, &body).await?;
            Ok(true)
        }
        RelayResult::NotSent => {
            release(db, &claim, NOTE_KEPT, 0).await?;
            // Nothing was sent, so the minute between batches does not count.
            sqlx::query("UPDATE agent_room_members SET last_batch_at = NULL WHERE id = $1").bind(&claim.member.id).execute(db).await?;
            Ok(false)
        }
        RelayResult::Unknown => {
            unconfirmed(db, &claim).await?;
            Ok(false)
        }
        RelayResult::Denied => {
            finish(db, &claim, "failed", "Its computer was removed.").await?;
            Ok(true)
        }
        RelayResult::Unavailable => {
            release(db, &claim, NOTE_KEPT, RETRY_SECS).await?;
            Ok(false)
        }
    }
}

/// End every post of a claim here, before it left the cloud.
async fn finish(db: &PgPool, claim: &Claim, state: &str, note: &str) -> Result<(), sqlx::Error> {
    let mut tx = db.begin().await?;
    for p in &claim.posts {
        if close(&mut tx, claim, p, false).await? {
            move_receipt(&mut tx, &p.id, &claim.member.id, &Change { state, stage: "cloud", tier: None, note, hop_id: None, at: Utc::now() }).await?;
        }
    }
    tx.commit().await
}

/// Take a post out of the queue, or leave it in for one more ask when the
/// computer has it `stored` only. `false` when this claim no longer holds it.
async fn close(tx: &mut Transaction<'_, Postgres>, claim: &Claim, p: &Post, again: bool) -> Result<bool, sqlx::Error> {
    let done = sqlx::query(
        "UPDATE agent_room_receipts SET pending = $4 AND replays < 1, unconfirmed = $4 AND replays < 1, replays = replays + CASE WHEN $4 THEN 1 ELSE 0 END, \
             claim_id = NULL, claimed_until = NULL, next_attempt_at = now() + make_interval(secs => $5) \
         WHERE post_id = $1 AND member_id = $2 AND claim_id = $3 AND pending",
    )
    .bind(&p.id)
    .bind(&claim.member.id)
    .bind(&claim.id)
    .bind(again)
    .bind(RETRY_SECS as f64)
    .execute(&mut **tx)
    .await?;
    Ok(done.rows_affected() > 0)
}

/// Store the computer's answer for each post, then close what the batch skipped.
async fn settle(db: &PgPool, claim: &Claim, status: u16, body: &Value) -> Result<(), sqlx::Error> {
    let mut tx = db.begin().await?;
    let mut accepted = false;
    for p in &claim.posts {
        let Reading::Done(o) = read_answer(status, body, &p.id, true) else { continue };
        if !close(&mut tx, claim, p, o.again).await? {
            continue;
        }
        accepted |= progress(o.state, o.stage) < 9;
        let change = Change { state: o.state, stage: o.stage, tier: Some(o.tier), note: &o.note, hop_id: o.hop_id.as_deref(), at: Utc::now() };
        move_receipt(&mut tx, &p.id, &claim.member.id, &change).await?;
    }
    if accepted {
        if let Some(first) = claim.posts.first() {
            end_receipts(&mut tx, Which::Before(&claim.member.id, first.seq), "expired", NOTE_SKIPPED).await?;
        }
        // What woke it, for the depth of an answer that names no replyTo.
        if let Some(depth) = claim.posts.iter().filter(|p| p.wake).map(|p| p.depth).min() {
            sqlx::query("UPDATE agent_room_members SET cause_depth = $2, cause_at = now() WHERE id = $1").bind(&claim.member.id).bind(depth).execute(&mut *tx).await?;
        }
    }
    tx.commit().await?;
    // Whatever the claim still holds was not taken: busy, or the session is not there.
    let note = if status == 429 { NOTE_BUSY } else { "Its computer is on. Waiting for that session." };
    release(db, claim, note, RETRY_SECS).await
}

/// Once a minute: expire old receipts and drop history past its limits.
pub async fn sweep(db: &PgPool, now: DateTime<Utc>) -> Result<(), sqlx::Error> {
    let mut tx = db.begin().await?;
    end_receipts(&mut tx, Which::OlderThan(now - Duration::days(KEPT_TTL_DAYS)), "expired", &format!("Not delivered within {KEPT_TTL_DAYS} days.")).await?;
    tx.commit().await?;
    // Final receipts, and ones a computer never reported on again. The trace goes with them.
    sqlx::query("DELETE FROM agent_room_receipts WHERE NOT pending AND ((progress >= 4 AND at < $1) OR created_at < $2)")
        .bind(now - Duration::days(RECEIPT_TTL_DAYS))
        .bind(now - Duration::days(RECEIPT_TTL_DAYS + KEPT_TTL_DAYS))
        .execute(db)
        .await?;
    sqlx::query("DELETE FROM agent_room_posts WHERE created_at < $1").bind(now - Duration::days(ROOM_HISTORY_DAYS)).execute(db).await?;
    sqlx::query("DELETE FROM agent_room_posts p USING agent_rooms r WHERE r.id = p.room_id AND p.seq <= r.last_seq - $1").bind(ROOM_HISTORY_POSTS).execute(db).await?;
    sqlx::query("DELETE FROM agent_room_wakes WHERE at < $1").bind(now - Duration::hours(1)).execute(db).await?;
    Ok(())
}
