//! Guest (no account) access to a managed Interpret session, contract
//! 2026-12-10 (docs/INTERPRET_CONTRACT_V1.md "Guest (no account)").
//!
//! A controller makes a one-use, five-minute invite. Its secret exists only in
//! the URL fragment (`#g=<secret>&i=<inviteId>`), so it never reaches a server
//! log or a Referer header. The public join exchanges the invite for a
//! session-bound guest bearer that holds track b. Only SHA-256 hashes of the
//! invite secret and the guest token are stored (the same `hash` 183's
//! invites and tickets use).
//!
//! Enforcement (step 1.3b): an `igt_` bearer is accepted only for its own
//! session and only on [`guest_route_allowed`] routes (agency::session_gate,
//! store::caller_in). Each accepted turn counts against the invite's
//! maxTurns ([`admit_turn`]); each billed job on the guest's track adds its
//! reserved ceiling to spend_microusd ([`charge`], worker::prepare) and the
//! unused part comes back at settlement ([`GUEST_REFUND_SQL`], store::settle).
//! The reservation itself still goes through store::reserve, so the agency's
//! monthly cap and the sponsor's wallet carry guest spend like staff spend.
//! Guests exist only on agency-sponsored sessions.
use super::{
    agency,
    routes::{controller, reply, Body},
    store,
    types::*,
};
use crate::ApiState;
use axum::{
    extract::{ConnectInfo, Path, State},
    http::{HeaderMap, Method, StatusCode},
    response::{IntoResponse, Response},
};
use serde_json::{json, Value};
use sqlx::{PgPool, Postgres, Transaction};
use std::{
    net::SocketAddr,
    sync::{Arc, OnceLock},
};
use uuid::Uuid;

/// Contract LIMITS.guestMaxTurns / guestMaxSeconds / inviteTtlSeconds.
pub(crate) const GUEST_MAX_TURNS: i32 = 20;
pub(crate) const GUEST_MAX_SECONDS: i32 = 1800;
const INVITE_TTL_SECONDS: i64 = 300;
/// Guest bearers carry this prefix so 1.3b can tell them from account tokens.
pub(crate) const GUEST_TOKEN_PREFIX: &str = "igt_";
/// Guest participants hold track b as `guest:<guestId>`.
pub(crate) const GUEST_PRINCIPAL_PREFIX: &str = "guest:";
/// Join attempts per IP per minute; `INTERPRET_GUEST_JOIN_RPM` overrides.
const JOIN_RPM_DEFAULT: u32 = 10;

/// Contract `GuestError` codes, exactly.
pub(crate) const INVITE_EXPIRED: &str = "invite-expired";
pub(crate) const INVITE_USED: &str = "invite-used";
pub(crate) const GUESTS_DISABLED: &str = "guests-disabled";
pub(crate) const BUDGET_EXHAUSTED: &str = "budget-exhausted";
pub(crate) const RATE_LIMITED: &str = "rate-limited";
/// Not a join error: a live guest that used every turn its invite allows.
pub(crate) const GUEST_TURNS_EXHAUSTED: &str = "guest-turns-exhausted";

/// One-use claim. The predicate is what makes the invite single-use and
/// time-bound under concurrency: two joins race, one row changes.
pub(crate) const CLAIM_INVITE_SQL: &str = "UPDATE interpret_guest_invites SET used_at=now(), used_by=$2, consent_version=$3, max_spend_microusd=COALESCE($4, max_spend_microusd) WHERE id=$1 AND used_at IS NULL AND expires_at > clock_timestamp() RETURNING session_id";

const AUTH_GUEST_SQL: &str = "SELECT g.id,g.participant_id,g.principal_id,g.token_hash,g.language,g.expires_at,i.max_turns,i.max_seconds,i.max_spend_microusd,g.turns_used,g.spend_microusd FROM interpret_guests g JOIN interpret_guest_invites i ON i.id=g.invite_id JOIN interpret_participants p ON p.id=g.participant_id AND p.session_id=g.session_id AND p.user_id=g.principal_id AND p.track='b' AND p.active JOIN interpret_sessions s ON s.id=g.session_id AND s.deleted_at IS NULL AND s.expires_at>now() WHERE g.token_hash=$1 AND g.session_id=$2 AND g.revoked_at IS NULL AND g.expires_at>now()";

/// Sum of the agency's reserved and settled spend this period; the same
/// expression as `agency::budget`.
const AGENCY_USED_SQL: &str = "SELECT COALESCE(SUM(CASE WHEN r.state='reserved' THEN r.spend_micro ELSE COALESCE(r.actual_micro,0) END),0)::bigint FROM interpret_reservations r JOIN interpret_agency_sessions a ON a.session_id=r.session_id WHERE a.org_id=$1 AND r.period=$2";

pub(crate) fn guest_error(code: &'static str) -> Error {
    let (status, message) = match code {
        INVITE_EXPIRED => (410, "This guest link has expired. Ask for a new one."),
        INVITE_USED => (409, "This guest link was already used."),
        GUESTS_DISABLED => (403, "Guests are turned off for this agency."),
        BUDGET_EXHAUSTED => (
            402,
            "The agency's interpretation allowance has no room for a guest.",
        ),
        RATE_LIMITED => (429, "Too many join attempts. Try again in a minute."),
        GUEST_TURNS_EXHAUSTED => (
            403,
            "This guest link has used all of its turns. Ask for a new one.",
        ),
        _ => (400, "Guest request refused."),
    };
    let mut e = Error::new(status, code, message);
    e.retry = code == RATE_LIMITED;
    e.known_rejected = true;
    e
}

pub(crate) fn secret_hash(secret: &str) -> String {
    hash(secret.as_bytes())
}

/// Constant-time equality for equal-length digests. Length is not secret.
pub(crate) fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// The secret goes in the fragment, never the query string.
pub(crate) fn invite_url(origin: &str, secret: &str, invite_id: Uuid) -> String {
    format!(
        "{}/interpret/guest#g={secret}&i={invite_id}",
        origin.trim_end_matches('/')
    )
}

fn public_origin() -> String {
    std::env::var("ALLTERNIT_APP_URL")
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| "https://ai.allternit.com".to_string())
}

/// Same order as routes::phone_invites: Cloudflare, then the first
/// X-Forwarded-For hop, then the TCP peer.
pub(crate) fn client_ip(h: &HeaderMap, peer: Option<SocketAddr>) -> String {
    let text = |name: &str| {
        h.get(name)
            .and_then(|v| v.to_str().ok())
            .map(str::trim)
            .filter(|v| !v.is_empty())
    };
    text("cf-connecting-ip")
        .map(str::to_string)
        .or_else(|| {
            text("x-forwarded-for")
                .and_then(|v| v.split(',').next())
                .map(|v| v.trim().to_string())
        })
        .or_else(|| peer.map(|p| p.ip().to_string()))
        .unwrap_or_else(|| "unknown".to_string())
}

/// A dedicated per-IP limiter on the crate's token-window RateLimiter, so join
/// attempts get the contract's `rate-limited` code and a tighter limit than the
/// shared public limiter that already wraps every Interpret route.
fn join_limiter() -> &'static Arc<crate::RateLimiter> {
    static LIMITER: OnceLock<Arc<crate::RateLimiter>> = OnceLock::new();
    LIMITER.get_or_init(|| {
        let rpm = std::env::var("INTERPRET_GUEST_JOIN_RPM")
            .ok()
            .and_then(|v| v.trim().parse::<u32>().ok())
            .filter(|v| *v > 0)
            .unwrap_or(JOIN_RPM_DEFAULT);
        crate::create_rate_limiter(crate::RateLimitConfig {
            requests_per_minute: rpm,
            window: std::time::Duration::from_secs(60),
        })
    })
}

/// Per-guest spend ceiling: the agency's guestMaxSpendMicrousd, never more
/// than what is left of the agency's monthly cap.
pub(crate) fn guest_spend_cap(guest_max: Option<i64>, remaining: i64) -> i64 {
    guest_max.map_or(remaining, |g| g.min(remaining))
}

/// Guests are sponsored by an agency only (decision 2026-12-10).
fn personal_refused() -> Error {
    let mut e = Error::new(
        403,
        GUESTS_DISABLED,
        "Guests can join only agency-sponsored two-person conversations.",
    );
    e.known_rejected = true;
    e
}

fn guest_denied() -> Error {
    Error::new(401, "unauthorized", "This guest link is no longer valid.")
}

/// The bearer, when it is a guest token. Account tokens return None.
pub(crate) fn guest_bearer(h: &HeaderMap) -> Option<&str> {
    h.get("authorization")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .map(str::trim)
        .filter(|t| t.starts_with(GUEST_TOKEN_PREFIX))
}

/// The only routes a guest bearer reaches, all under its own
/// `/api/v1/interpret/sessions/:sid`: read the session, open a track
/// connection (its ticket then admits the `/stream` websocket), submit a turn,
/// and leave (remove its own participant). Everything else is refused.
pub(crate) fn guest_route_allowed(method: &Method, path: &str, sid: Uuid) -> bool {
    let base = format!("/api/v1/interpret/sessions/{sid}");
    let Some(rest) = path.strip_prefix(base.as_str()) else {
        return false;
    };
    let rest = rest.strip_suffix('/').unwrap_or(rest);
    match (method.as_str(), rest) {
        ("GET", "") | ("POST", "/connections") | ("POST", "/turns") | ("GET", "/stream") => true,
        ("DELETE", r) => r
            .strip_prefix("/participants/")
            .is_some_and(|p| p.parse::<Uuid>().is_ok()),
        _ => false,
    }
}

/// Turn admission decision, separate from storage so every case is testable.
pub(crate) fn turn_admission(live: bool, used: i32, max: i32) -> Result<()> {
    if !live {
        return Err(guest_denied());
    }
    if used >= max {
        return Err(guest_error(GUEST_TURNS_EXHAUSTED));
    }
    Ok(())
}

/// Spend admission: a guest without a recorded ceiling is refused (fail
/// closed); otherwise the reserved ceiling must fit what is left.
pub(crate) fn spend_admission(live: bool, spent: i64, money: i64, max: Option<i64>) -> Result<()> {
    if !live {
        return Err(guest_denied());
    }
    let fits = max.is_some_and(|max| {
        money >= 0 && spent.checked_add(money).is_some_and(|total| total <= max)
    });
    if !fits {
        return Err(guest_error(BUDGET_EXHAUSTED));
    }
    Ok(())
}

/// Counts one accepted turn for a guest caller; account callers pass through.
/// Runs inside the caller's transaction, so a refused turn counts nothing.
pub(crate) async fn admit_turn(
    tx: &mut Transaction<'_, Postgres>,
    sid: Uuid,
    user: &str,
) -> Result<()> {
    if !user.starts_with(GUEST_PRINCIPAL_PREFIX) {
        return Ok(());
    }
    let row: Option<(Uuid, i32, i32, bool)> = sqlx::query_as("SELECT g.id,g.turns_used,i.max_turns,(g.revoked_at IS NULL AND g.expires_at>now()) FROM interpret_guests g JOIN interpret_guest_invites i ON i.id=g.invite_id WHERE g.principal_id=$1 AND g.session_id=$2 FOR UPDATE OF g")
        .bind(user)
        .bind(sid)
        .fetch_optional(&mut **tx)
        .await?;
    let (gid, used, max, live) = row.ok_or_else(guest_denied)?;
    turn_admission(live, used, max)?;
    sqlx::query("UPDATE interpret_guests SET turns_used=turns_used+1 WHERE id=$1")
        .bind(gid)
        .execute(&mut **tx)
        .await?;
    Ok(())
}

/// When a guest holds `track`, charges the job's reserved ceiling to the
/// guest and returns its id (stored on the job so settlement can refund the
/// unused part). Called by worker::prepare in the reservation transaction.
pub(crate) async fn charge(
    tx: &mut Transaction<'_, Postgres>,
    sid: Uuid,
    track: &str,
    money: i64,
) -> Result<Option<Uuid>> {
    let row: Option<(Uuid, i64, Option<i64>, bool)> = sqlx::query_as("SELECT g.id,g.spend_microusd,i.max_spend_microusd,(g.revoked_at IS NULL AND g.expires_at>now()) FROM interpret_participants p JOIN interpret_guests g ON g.participant_id=p.id AND g.principal_id=p.user_id AND g.session_id=p.session_id JOIN interpret_guest_invites i ON i.id=g.invite_id WHERE p.session_id=$1 AND p.track=$2 AND p.active AND p.user_id LIKE 'guest:%' FOR UPDATE OF g")
        .bind(sid)
        .bind(track)
        .fetch_optional(&mut **tx)
        .await?;
    let Some((gid, spent, max, live)) = row else {
        return Ok(None);
    };
    spend_admission(live, spent, money, max)?;
    sqlx::query("UPDATE interpret_guests SET spend_microusd=spend_microusd+$2 WHERE id=$1")
        .bind(gid)
        .bind(money)
        .execute(&mut **tx)
        .await?;
    Ok(Some(gid))
}

/// Settlement gives the guest back the unused part of a reservation
/// ($1 reservation id, $2 refund in micro-USD).
pub(crate) const GUEST_REFUND_SQL: &str = "UPDATE interpret_guests SET spend_microusd=GREATEST(spend_microusd-$2,0) WHERE id IN (SELECT (request->>'guestId')::uuid FROM interpret_provider_jobs WHERE reservation_id=$1 AND request->>'guestId' IS NOT NULL)";

async fn agency_of(tx: &mut Transaction<'_, Postgres>, sid: Uuid) -> Result<Option<String>> {
    Ok(
        sqlx::query_scalar("SELECT a.org_id FROM interpret_agency_sessions a JOIN interpret_sessions s ON s.id=a.session_id WHERE a.session_id=$1 AND s.data->>'mode'='two_person'")
            .bind(sid)
            .fetch_optional(&mut **tx)
            .await?,
    )
}

/// Agency gate for guests: allowGuests, then the agency's own budget check,
/// then the headroom left for one guest. Locks the agency row for the tx.
async fn guest_headroom(tx: &mut Transaction<'_, Postgres>, sid: Uuid, org: &str) -> Result<i64> {
    let policy: Value =
        sqlx::query_scalar("SELECT policy FROM interpret_agencies WHERE org_id=$1 FOR UPDATE")
            .bind(org)
            .fetch_optional(&mut **tx)
            .await?
            .ok_or_else(missing)?;
    // An unreadable policy fails closed.
    let settings: agency::Settings =
        serde_json::from_value(policy).map_err(|_| guest_error(GUESTS_DISABLED))?;
    if !settings.allow_guests {
        return Err(guest_error(GUESTS_DISABLED));
    }
    agency::budget(tx, sid, 1).await.map_err(|e| {
        if e.status == 402 {
            guest_error(BUDGET_EXHAUSTED)
        } else {
            e
        }
    })?;
    let used: i64 = sqlx::query_scalar(AGENCY_USED_SQL)
        .bind(org)
        .bind(store::period())
        .fetch_one(&mut **tx)
        .await?;
    let remaining = settings.monthly_cap_microusd.saturating_sub(used);
    let cap = guest_spend_cap(settings.guest_max_spend_microusd, remaining);
    if cap <= 0 {
        return Err(guest_error(BUDGET_EXHAUSTED));
    }
    Ok(cap)
}

async fn announce(tx: &mut Transaction<'_, Postgres>, sid: Uuid) -> Result<()> {
    sqlx::query("UPDATE interpret_sessions SET revision=revision+1 WHERE id=$1")
        .bind(sid)
        .execute(&mut **tx)
        .await?;
    let session = store::snapshot_tx(tx, sid).await?;
    store::event(
        tx,
        sid,
        None,
        None,
        json!({"type":"session.updated","session":session}),
    )
    .await?;
    Ok(())
}

/// POST /api/v1/interpret/sessions/:sid/guest-invites (controller only).
/// No idempotency replay on purpose: a stored reply would hold the secret.
pub(super) async fn create_invite(
    State(s): State<Arc<ApiState>>,
    Path(sid): Path<Uuid>,
    h: HeaderMap,
) -> Result<Response> {
    let user = store::caller(&s.db, &h).await?;
    controller(&s.db, sid, &user).await?;
    let mut tx = s.db.begin().await?;
    store::lock_session(&mut tx, sid, true).await?;
    let org = agency_of(&mut tx, sid)
        .await?
        .ok_or_else(personal_refused)?;
    let max_spend = guest_headroom(&mut tx, sid, &org).await?;
    let iid = Uuid::new_v4();
    let invite_secret = secret();
    let expires = chrono::Utc::now() + chrono::Duration::seconds(INVITE_TTL_SECONDS);
    sqlx::query("INSERT INTO interpret_guest_invites(id,session_id,secret_hash,expires_at,agency_id,created_by,max_turns,max_seconds,max_spend_microusd) VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9)")
        .bind(iid)
        .bind(sid)
        .bind(secret_hash(&invite_secret))
        .bind(expires)
        .bind(&org)
        .bind(&user)
        .bind(GUEST_MAX_TURNS)
        .bind(GUEST_MAX_SECONDS)
        .bind(max_spend)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(reply(
        201,
        json!({"inviteId":iid,"url":invite_url(&public_origin(),&invite_secret,iid),"expiresAt":expires.to_rfc3339()}),
    ))
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct GuestJoinRequest {
    invite_id: Uuid,
    secret: String,
    client_nonce: Uuid,
    consent_version: String,
    language: String,
}

/// POST /api/v1/interpret/guest/join (public, rate-limited per IP).
pub(super) async fn join(
    State(s): State<Arc<ApiState>>,
    peer: Option<ConnectInfo<SocketAddr>>,
    h: HeaderMap,
    Body(b): Body<GuestJoinRequest>,
) -> Result<Response> {
    let ip = client_ip(&h, peer.map(|ConnectInfo(a)| a));
    if join_limiter()
        .check(&format!("interpret-guest-join:{ip}"))
        .await
        .is_err()
    {
        return Err(guest_error(RATE_LIMITED));
    }
    lang(&b.language)?;
    let consent = b.consent_version.trim();
    if consent.is_empty() || consent.chars().count() > 64 {
        return Err(bad("Invalid consentVersion."));
    }
    // An unknown invite and a wrong secret look the same as an expired one,
    // so the endpoint is not an oracle for invite ids.
    if b.secret.len() != 64 {
        return Err(guest_error(INVITE_EXPIRED));
    }
    let row: Option<(Uuid, String, bool, bool, i32, i32, Option<i64>)> = sqlx::query_as("SELECT session_id,secret_hash,used_at IS NOT NULL,expires_at>now(),max_turns,max_seconds,max_spend_microusd FROM interpret_guest_invites WHERE id=$1")
        .bind(b.invite_id)
        .fetch_optional(&s.db)
        .await?;
    let Some((sid, stored, used, live, max_turns, max_seconds, invite_spend)) = row else {
        return Err(guest_error(INVITE_EXPIRED));
    };
    if !ct_eq(secret_hash(&b.secret).as_bytes(), stored.as_bytes()) {
        return Err(guest_error(INVITE_EXPIRED));
    }
    if used {
        return Err(guest_error(INVITE_USED));
    }
    if !live {
        return Err(guest_error(INVITE_EXPIRED));
    }
    let mut tx = s.db.begin().await?;
    store::lock_session(&mut tx, sid, true).await.map_err(|e| {
        if e.status == 404 {
            guest_error(INVITE_EXPIRED)
        } else {
            e
        }
    })?;
    // Re-check the agency at join: policy or budget may have changed since
    // the invite was made.
    let org = agency_of(&mut tx, sid)
        .await?
        .ok_or_else(personal_refused)?;
    let room = guest_headroom(&mut tx, sid, &org).await?;
    let max_spend: i64 = invite_spend.map_or(room, |v| v.min(room));
    let gid = Uuid::new_v4();
    let claimed: Option<Uuid> = sqlx::query_scalar(CLAIM_INVITE_SQL)
        .bind(b.invite_id)
        .bind(gid)
        .bind(consent)
        .bind(max_spend)
        .fetch_optional(&mut *tx)
        .await?;
    if claimed.is_none() {
        return Err(guest_error(INVITE_USED));
    }
    let seat: Option<(Uuid, bool)> = sqlx::query_as(
        "SELECT id,active FROM interpret_participants WHERE session_id=$1 AND track='b' FOR UPDATE",
    )
    .bind(sid)
    .fetch_optional(&mut *tx)
    .await?;
    if let Some((old, active)) = seat {
        // An expired guest cannot leave via its bearer. Reclaim only
        // that stale seat, never an active account or another live guest.
        let expired: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM interpret_guests WHERE session_id=$1 AND participant_id=$2 AND (revoked_at IS NOT NULL OR expires_at<=now()))")
            .bind(sid).bind(old).fetch_one(&mut *tx).await?;
        if active && !expired {
            // Dropping tx rolls back the claim: the invite stays usable.
            return Err(Error::new(
                409,
                "track-in-use",
                "The second seat is already occupied.",
            ));
        }
        sqlx::query("DELETE FROM interpret_connections WHERE participant_id=$1")
            .bind(old)
            .execute(&mut *tx)
            .await?;
    }
    let principal = format!("guest:{gid}");
    let pid = Uuid::new_v4();
    sqlx::query("INSERT INTO interpret_participants(id,session_id,user_id,track) VALUES($1,$2,$3,'b') ON CONFLICT(session_id,track) DO UPDATE SET id=EXCLUDED.id,user_id=EXCLUDED.user_id,active=true,epoch=interpret_participants.epoch+1")
        .bind(pid)
        .bind(sid)
        .bind(&principal)
        .execute(&mut *tx)
        .await?;
    let token = format!("{GUEST_TOKEN_PREFIX}{}", secret());
    let expires = chrono::Utc::now() + chrono::Duration::seconds(i64::from(max_seconds));
    sqlx::query("INSERT INTO interpret_guests(id,session_id,participant_id,principal_id,token_hash,nonce,invite_id,expires_at,consent_version,consent_at,language,turns_used,spend_microusd) VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,now(),$10,0,0)")
        .bind(gid)
        .bind(sid)
        .bind(pid)
        .bind(&principal)
        .bind(secret_hash(&token))
        .bind(b.client_nonce)
        .bind(b.invite_id)
        .bind(expires)
        .bind(consent)
        .bind(&b.language)
        .execute(&mut *tx)
        .await?;
    announce(&mut tx, sid).await?;
    tx.commit().await?;
    Ok(reply(
        200,
        json!({"guestToken":token,"sessionId":sid,"track":"b","expiresAt":expires.to_rfc3339(),"limits":{"maxTurns":max_turns,"maxSeconds":max_seconds,"maxSpendMicrousd":max_spend}}),
    ))
}

/// DELETE /api/v1/interpret/sessions/:sid/guests/:gid (controller only).
/// `gid` is the guest id or the guest's track-b participantId from the
/// session snapshot. Revoking frees the seat and ends live connections.
pub(super) async fn revoke(
    State(s): State<Arc<ApiState>>,
    Path((sid, gid)): Path<(Uuid, Uuid)>,
    h: HeaderMap,
) -> Result<Response> {
    let user = store::caller(&s.db, &h).await?;
    controller(&s.db, sid, &user).await?;
    let mut tx = s.db.begin().await?;
    store::lock_session(&mut tx, sid, false).await?;
    // Hosts may still have just the invite id. Serialize cancellation
    // with join so either the unused link expires or its guest is revoked.
    if sqlx::query("UPDATE interpret_guest_invites SET expires_at='-infinity' WHERE session_id=$1 AND id=$2 AND used_at IS NULL")
        .bind(sid).bind(gid).execute(&mut *tx).await?.rows_affected() > 0 {
        tx.commit().await?;
        return Ok(StatusCode::NO_CONTENT.into_response());
    }
    let row: Option<(Uuid, Uuid, String)> = sqlx::query_as("SELECT id,participant_id,principal_id FROM interpret_guests WHERE session_id=$1 AND (id=$2 OR participant_id=$2 OR invite_id=$2) ORDER BY created_at DESC LIMIT 1 FOR UPDATE")
        .bind(sid)
        .bind(gid)
        .fetch_optional(&mut *tx)
        .await?;
    let (guest, pid, principal) = row.ok_or_else(missing)?;
    sqlx::query("UPDATE interpret_guests SET revoked_at=COALESCE(revoked_at,now()) WHERE id=$1")
        .bind(guest)
        .execute(&mut *tx)
        .await?;
    let freed = sqlx::query("UPDATE interpret_participants SET active=false,epoch=epoch+1 WHERE id=$1 AND session_id=$2 AND user_id=$3 AND track='b' AND active")
        .bind(pid)
        .bind(sid)
        .bind(&principal)
        .execute(&mut *tx)
        .await?
        .rows_affected();
    if freed > 0 {
        sqlx::query(
            "UPDATE interpret_connections SET active_until=now(),consumed=true WHERE participant_id=$1",
        )
        .bind(pid)
        .execute(&mut *tx)
        .await?;
        announce(&mut tx, sid).await?;
    }
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT.into_response())
}

/// A live guest bearer, resolved for one session.
#[allow(dead_code)] // limits are read from the row again under lock
#[derive(Debug, Clone)]
pub(crate) struct GuestCtx {
    pub guest_id: Uuid,
    pub session_id: Uuid,
    pub participant_id: Uuid,
    pub principal_id: String,
    pub language: Option<String>,
    pub expires_at: chrono::DateTime<chrono::Utc>,
    pub max_turns: i32,
    pub max_seconds: i32,
    pub max_spend_microusd: Option<i64>,
    pub turns_used: i32,
    pub spend_microusd: i64,
}

/// Resolves a guest bearer for one session. Fails closed: wrong session,
/// revoked, expired, seat lost, or session gone all return 401.
pub(crate) async fn authenticate_guest(
    db: &PgPool,
    token: &str,
    session_id: Uuid,
) -> Result<GuestCtx> {
    let denied = guest_denied;
    if !token.starts_with(GUEST_TOKEN_PREFIX) || token.len() != GUEST_TOKEN_PREFIX.len() + 64 {
        return Err(denied());
    }
    let digest = secret_hash(token);
    #[allow(clippy::type_complexity)]
    let row: Option<(
        Uuid,
        Uuid,
        String,
        String,
        Option<String>,
        chrono::DateTime<chrono::Utc>,
        i32,
        i32,
        Option<i64>,
        i32,
        i64,
    )> = sqlx::query_as(AUTH_GUEST_SQL)
        .bind(&digest)
        .bind(session_id)
        .fetch_optional(db)
        .await?;
    let Some((
        guest_id,
        participant_id,
        principal_id,
        stored,
        language,
        expires_at,
        max_turns,
        max_seconds,
        max_spend_microusd,
        turns_used,
        spend_microusd,
    )) = row
    else {
        return Err(denied());
    };
    if !ct_eq(digest.as_bytes(), stored.as_bytes()) {
        return Err(denied());
    }
    Ok(GuestCtx {
        guest_id,
        session_id,
        participant_id,
        principal_id,
        language,
        expires_at,
        max_turns,
        max_seconds,
        max_spend_microusd,
        turns_used,
        spend_microusd,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secret_hash_round_trips_and_never_equals_the_secret() {
        let s = secret();
        assert_eq!(s.len(), 64);
        let h = secret_hash(&s);
        assert_eq!(h.len(), 64);
        assert_ne!(h, s);
        assert!(ct_eq(h.as_bytes(), secret_hash(&s).as_bytes()));
        assert!(!ct_eq(h.as_bytes(), secret_hash(&secret()).as_bytes()));
    }

    #[test]
    fn constant_time_compare() {
        assert!(ct_eq(b"abcd", b"abcd"));
        assert!(!ct_eq(b"abcd", b"abce"));
        assert!(!ct_eq(b"abcd", b"zbcd"));
        assert!(!ct_eq(b"abc", b"abcd"));
        assert!(ct_eq(b"", b""));
    }

    #[test]
    fn invite_url_keeps_the_secret_in_the_fragment() {
        let iid = Uuid::new_v4();
        let url = invite_url("https://ai.allternit.com/", "s3cret", iid);
        assert_eq!(
            url,
            format!("https://ai.allternit.com/interpret/guest#g=s3cret&i={iid}")
        );
        assert!(!url.contains('?'));
        let (before, after) = url.split_once('#').unwrap();
        assert!(!before.contains("s3cret"));
        assert!(after.starts_with("g=s3cret&i="));
    }

    #[test]
    fn guest_error_codes_match_the_contract() {
        for (code, status) in [
            ("invite-expired", 410),
            ("invite-used", 409),
            ("guests-disabled", 403),
            ("budget-exhausted", 402),
            ("rate-limited", 429),
        ] {
            let e = guest_error(match code {
                "invite-expired" => INVITE_EXPIRED,
                "invite-used" => INVITE_USED,
                "guests-disabled" => GUESTS_DISABLED,
                "budget-exhausted" => BUDGET_EXHAUSTED,
                _ => RATE_LIMITED,
            });
            assert_eq!(e.code, code);
            assert_eq!(e.status, status);
            assert_eq!(e.value()["code"], code);
        }
        assert!(guest_error(RATE_LIMITED).retry);
        assert!(!guest_error(INVITE_USED).retry);
    }

    #[test]
    fn one_use_claim_is_atomic_and_time_bound() {
        assert!(CLAIM_INVITE_SQL.starts_with("UPDATE interpret_guest_invites SET used_at=now()"));
        assert!(CLAIM_INVITE_SQL.contains("used_at IS NULL AND expires_at > clock_timestamp()"));
        assert!(CLAIM_INVITE_SQL.contains("RETURNING"));
        assert!(AUTH_GUEST_SQL.contains("g.revoked_at IS NULL AND g.expires_at>now()"));
        assert!(AUTH_GUEST_SQL.contains("g.session_id=$2"));
    }

    #[test]
    fn spend_cap_never_exceeds_remaining_budget() {
        assert_eq!(guest_spend_cap(Some(500), 2000), 500);
        assert_eq!(guest_spend_cap(Some(5000), 2000), 2000);
        assert_eq!(guest_spend_cap(None, 2000), 2000);
        assert!(guest_spend_cap(Some(500), -1) <= 0);
    }

    #[test]
    fn admission_is_bounded_and_session_specific() {
        assert!(turn_admission(true, 19, 20).is_ok());
        assert_eq!(
            turn_admission(true, 20, 20).unwrap_err().code,
            GUEST_TURNS_EXHAUSTED
        );
        assert_eq!(turn_admission(false, 0, 20).unwrap_err().status, 401);
        assert!(spend_admission(true, 400, 100, Some(500)).is_ok());
        assert!(spend_admission(true, 400, 101, Some(500)).is_err());
        assert!(spend_admission(true, i64::MAX, 1, Some(i64::MAX)).is_err());
        assert!(spend_admission(true, 0, 1, None).is_err());
        assert!(spend_admission(false, 0, 1, Some(500)).is_err());
        let sid = Uuid::new_v4();
        let path = format!("/api/v1/interpret/sessions/{sid}");
        assert!(guest_route_allowed(
            &Method::POST,
            &format!("{path}/turns"),
            sid
        ));
        assert!(!guest_route_allowed(&Method::GET, &path, Uuid::new_v4()));
        assert!(!guest_route_allowed(&Method::DELETE, &path, sid));
        assert!(!guest_route_allowed(
            &Method::POST,
            &format!("{path}/guest-invites"),
            sid
        ));
    }

    #[test]
    fn client_ip_prefers_cloudflare_then_forwarded_then_peer() {
        let peer: SocketAddr = "10.0.0.1:443".parse().unwrap();
        let mut h = HeaderMap::new();
        assert_eq!(client_ip(&h, Some(peer)), "10.0.0.1");
        h.insert("x-forwarded-for", "1.1.1.1, 2.2.2.2".parse().unwrap());
        assert_eq!(client_ip(&h, Some(peer)), "1.1.1.1");
        h.insert("cf-connecting-ip", "3.3.3.3".parse().unwrap());
        assert_eq!(client_ip(&h, Some(peer)), "3.3.3.3");
        assert_eq!(client_ip(&HeaderMap::new(), None), "unknown");
    }

    async fn fixture() -> (Arc<ApiState>, axum::Router) {
        use crate::routes::test_support::{test_state, MockGateway};
        let state = test_state(Arc::new(MockGateway::new(None, vec![]))).await;
        sqlx::raw_sql("CREATE TABLE users(id text PRIMARY KEY,status text); CREATE TABLE user_credits(user_id text PRIMARY KEY,balance_usd double precision); CREATE TABLE credit_transactions(id text PRIMARY KEY,user_id text,amount_usd double precision,transaction_id text UNIQUE,source text,created_at timestamptz)").execute(&state.db).await.unwrap();
        for sql in [
            include_str!("../../migrations_pg/183_interpret_managed_contract.sql"),
            include_str!("../../migrations_pg/188_interpret_profiles_guests.sql"),
        ] {
            sqlx::raw_sql(sql).execute(&state.db).await.unwrap();
        }
        for user in ["owner", "other"] {
            let token = format!("allternit_interpret_guest_{user}");
            sqlx::query("INSERT INTO api_tokens(id,token_hash,name,user_id,permissions) VALUES($1,$2,'guest',$1,'[\"inference\"]')").bind(user).bind(hash(token.as_bytes())).execute(&state.db).await.unwrap();
        }
        let app = super::super::routes(state.clone()).with_state(state.clone());
        (state, app)
    }

    async fn call(
        app: &axum::Router,
        user: Option<&str>,
        method: &str,
        path: String,
        body: Value,
    ) -> (u16, Value) {
        use tower::ServiceExt;
        let mut req = axum::http::Request::builder()
            .method(method)
            .uri(path)
            .header("idempotency-key", Uuid::new_v4().to_string())
            .header("content-type", "application/json")
            .header("cf-connecting-ip", "203.0.113.9");
        if let Some(user) = user {
            req = req.header(
                "authorization",
                format!("Bearer allternit_interpret_guest_{user}"),
            );
        }
        let response = app
            .clone()
            .oneshot(req.body(axum::body::Body::from(body.to_string())).unwrap())
            .await
            .unwrap();
        let status = response.status().as_u16();
        let bytes = axum::body::to_bytes(response.into_body(), 65536)
            .await
            .unwrap();
        let v = if bytes.is_empty() {
            Value::Null
        } else {
            serde_json::from_slice(&bytes).unwrap()
        };
        (status, v)
    }

    /// Invite → join → replay refused → wrong secret refused → token bound to
    /// the session → revoke ends it. Uses the same DB fixture as tests.rs.
    #[tokio::test]
    async fn guest_invite_join_and_revoke() {
        let (state, app) = fixture().await;
        let (status, session) = call(&app, Some("owner"), "POST", "/api/v1/interpret/sessions".into(), json!({"mode":"two_person","preferredLanguage":"so","tracks":[{"track":"a","sourceLanguage":"so","targetLanguage":"en"},{"track":"b","sourceLanguage":"en","targetLanguage":"so"}]})).await;
        assert_eq!(status, 201);
        let sid = id(&session, "id").unwrap();

        let path = format!("/api/v1/interpret/sessions/{sid}/guest-invites");
        let (status, _) = call(&app, Some("other"), "POST", path.clone(), Value::Null).await;
        assert_ne!(status, 201, "only the controller may invite");
        let (status, refusal) = call(&app, Some("owner"), "POST", path.clone(), Value::Null).await;
        assert_eq!(status, 403);
        assert_eq!(refusal["code"], GUESTS_DISABLED);

        // The test API token cannot represent a Clerk org member. Seed
        // funding and invoke controller handlers directly, keeping the
        // routed checks for sponsor denial and public join.
        let policy = json!({"enabled":true,"allowGuests":true,"displayName":"Test","directoryListed":false,"retentionDays":1,"monthlyCapMicrousd":5000,"guestMaxSpendMicrousd":500,"terminology":[]});
        sqlx::query("INSERT INTO interpret_agencies(org_id,sponsor_user_id,policy) VALUES('org','other',$1)").bind(policy).execute(&state.db).await.unwrap();
        sqlx::query("UPDATE interpret_sessions SET owner_user_id='other' WHERE id=$1")
            .bind(sid)
            .execute(&state.db)
            .await
            .unwrap();
        sqlx::query("INSERT INTO interpret_agency_sessions(session_id,org_id,controller_user_id,sponsor_user_id,review_consent) VALUES($1,'org','owner','other',false)").bind(sid).execute(&state.db).await.unwrap();
        let (status, _) = call(
            &app,
            Some("other"),
            "GET",
            format!("/api/v1/interpret/sessions/{sid}"),
            Value::Null,
        )
        .await;
        assert_eq!(status, 404);
        let mut headers = HeaderMap::new();
        headers.insert(
            "authorization",
            "Bearer allternit_interpret_guest_owner".parse().unwrap(),
        );
        let response = create_invite(State(state.clone()), Path(sid), headers.clone())
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::CREATED);
        let invite: Value = serde_json::from_slice(
            &axum::body::to_bytes(response.into_body(), 65536)
                .await
                .unwrap(),
        )
        .unwrap();
        let iid = id(&invite, "inviteId").unwrap();
        let url = invite["url"].as_str().unwrap();
        let fragment = url.split_once('#').unwrap().1;
        let secret = fragment
            .split('&')
            .find_map(|p| p.strip_prefix("g="))
            .unwrap()
            .to_string();
        let stored: String =
            sqlx::query_scalar("SELECT secret_hash FROM interpret_guest_invites WHERE id=$1")
                .bind(iid)
                .fetch_one(&state.db)
                .await
                .unwrap();
        assert_eq!(stored, secret_hash(&secret));
        let created_by: Option<String> =
            sqlx::query_scalar("SELECT created_by FROM interpret_guest_invites WHERE id=$1")
                .bind(iid)
                .fetch_one(&state.db)
                .await
                .unwrap();
        assert_eq!(created_by.as_deref(), Some("owner"));

        let join = |secret: String| json!({"inviteId":iid,"secret":secret,"clientNonce":Uuid::new_v4(),"consentVersion":"2026-12-10","language":"en"});
        let wrong = "0".repeat(64);
        let (status, err) = call(
            &app,
            None,
            "POST",
            "/api/v1/interpret/guest/join".into(),
            join(wrong),
        )
        .await;
        assert_eq!(
            (status, err["code"].as_str()),
            (410, Some("invite-expired"))
        );

        let (status, joined) = call(
            &app,
            None,
            "POST",
            "/api/v1/interpret/guest/join".into(),
            join(secret.clone()),
        )
        .await;
        assert_eq!(status, 200, "{joined}");
        assert_eq!(joined["track"], "b");
        assert_eq!(joined["limits"]["maxTurns"], 20);
        assert_eq!(joined["limits"]["maxSeconds"], 1800);
        let token = joined["guestToken"].as_str().unwrap().to_string();

        let (status, err) = call(
            &app,
            None,
            "POST",
            "/api/v1/interpret/guest/join".into(),
            join(secret),
        )
        .await;
        assert_eq!((status, err["code"].as_str()), (409, Some("invite-used")));

        let ctx = authenticate_guest(&state.db, &token, sid).await.unwrap();
        assert!(authenticate_guest(&state.db, &token, Uuid::new_v4())
            .await
            .is_err());
        assert!(authenticate_guest(&state.db, "igt_nope", sid)
            .await
            .is_err());

        assert_eq!(joined["limits"]["maxSpendMicrousd"], 500);
        assert!(store::participant(&state.db, sid, &ctx.principal_id, "a")
            .await
            .is_err());
        let mut tx = state.db.begin().await.unwrap();
        admit_turn(&mut tx, sid, &ctx.principal_id).await.unwrap();
        assert_eq!(
            charge(&mut tx, sid, "b", 500).await.unwrap(),
            Some(ctx.guest_id)
        );
        assert!(charge(&mut tx, sid, "b", 1).await.is_err());
        tx.rollback().await.unwrap();
        let after = authenticate_guest(&state.db, &token, sid).await.unwrap();
        assert_eq!((after.turns_used, after.spend_microusd), (0, 0));
        let response = revoke(State(state.clone()), Path((sid, iid)), headers)
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::NO_CONTENT);
        assert!(authenticate_guest(&state.db, &token, sid).await.is_err());
    }
}
