//! One controller per computer (ACI P4 control lease).
//!
//! Whoever holds a computer's lease may send it input (mouse, keyboard,
//! shell); everyone else watches. The lease lives in
//! `computer_control_leases` (V189) and expires unless renewed, so a closed
//! phone or a crashed agent can't lock a computer.
//!
//! Compatibility: with no live lease, input is allowed as before. The rule
//! only bites once someone takes control.
//!
//! Preemption: a person (`user`) can take control from an agent, a session,
//! a bot, or their own other device — that's "Take over". Nobody but the
//! holder can take it from a person, and agents never preempt each other.
//!
//! Hand-offs (V190): anyone who can't take control asks for it (a
//! `request` to the holder), and a holder can hand control to someone (an
//! `offer`). The other side accepts or declines; accepting moves the lease.
//!
//! Consent grants (V346, Control plan section 3, D2): a person who is not
//! the owner (or an agent the owner's `agents_may_use` switch doesn't cover)
//! asks the owner, or an org computer's place admins, with a reason, a
//! duration and scopes. Allow writes a grant with a hard `ends_at` and gives
//! the asker the lease; lease renewal is capped at `ends_at`, so the time
//! limit holds on the server. [`gate_control`] is the input gate: the owner
//! and the owner's own agents keep the old "no live lease means input is
//! allowed" rule (agents only while `agents_may_use` is on, the default);
//! everyone else needs a live grant that covers the action's scope.

use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

/// How long a lease lasts without a renew.
pub const LEASE_TTL_SECS: i64 = 120;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HolderKind {
    User,
    Agent,
    Session,
    Bot,
}

impl HolderKind {
    pub fn as_str(self) -> &'static str {
        match self {
            HolderKind::User => "user",
            HolderKind::Agent => "agent",
            HolderKind::Session => "session",
            HolderKind::Bot => "bot",
        }
    }

    fn parse(value: &str) -> Option<Self> {
        match value {
            "user" => Some(HolderKind::User),
            "agent" => Some(HolderKind::Agent),
            "session" => Some(HolderKind::Session),
            "bot" => Some(HolderKind::Bot),
            _ => None,
        }
    }
}

/// Who is asking to control a computer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Holder {
    pub kind: HolderKind,
    pub id: String,
    pub label: Option<String>,
    /// For a person: the device they control from.
    pub device_id: Option<String>,
}

impl Holder {
    fn same_as(&self, other: &Holder) -> bool {
        self.kind == other.kind && self.id == other.id && self.device_id == other.device_id
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Lease {
    pub computer_id: String,
    pub holder: Holder,
    pub acquired_at: String,
    pub expires_at: String,
}

#[derive(Debug, PartialEq, Eq)]
pub enum TakeError {
    /// Someone else holds it and the caller may not preempt them.
    Held(Lease),
    Db(String),
}

fn now_secs() -> i64 {
    chrono::Utc::now().timestamp()
}

fn iso(secs: i64) -> String {
    chrono::DateTime::<chrono::Utc>::from_timestamp(secs, 0)
        .map(|dt| dt.to_rfc3339())
        .unwrap_or_default()
}

fn parse_secs(value: &str) -> i64 {
    chrono::DateTime::parse_from_rfc3339(value)
        .map(|dt| dt.timestamp())
        .unwrap_or(0)
}

/// The live lease on a computer, if any (expired leases count as none).
pub fn current(conn: &Connection, computer_id: &str, now: i64) -> rusqlite::Result<Option<Lease>> {
    let row = conn
        .query_row(
            "SELECT holder_kind, holder_id, holder_label, device_id, acquired_at, expires_at
             FROM computer_control_leases WHERE computer_id = ?1",
            params![computer_id],
            |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, Option<String>>(2)?,
                    r.get::<_, Option<String>>(3)?,
                    r.get::<_, String>(4)?,
                    r.get::<_, String>(5)?,
                ))
            },
        )
        .optional()?;
    Ok(row.and_then(|(kind, id, label, device_id, acquired_at, expires_at)| {
        if parse_secs(&expires_at) <= now {
            return None;
        }
        Some(Lease {
            computer_id: computer_id.to_string(),
            holder: Holder { kind: HolderKind::parse(&kind)?, id, label, device_id },
            acquired_at,
            expires_at,
        })
    }))
}

/// Whether `taker` may take control while `holder` has it.
pub fn may_preempt(taker: &Holder, holder: &Holder) -> bool {
    if taker.same_as(holder) {
        return true;
    }
    match (taker.kind, holder.kind) {
        // A person takes over from an agent, session or bot, or moves
        // control between their own devices.
        (HolderKind::User, HolderKind::User) => taker.id == holder.id,
        (HolderKind::User, _) => true,
        // Nobody else takes control away from a person or another agent.
        _ => false,
    }
}

/// A heartbeat can extend only the lease that started its timer.
pub(crate) fn renew(conn: &mut Connection, computer_id: &str, taker: &Holder, acquired: &str, now: i64) -> Result<Option<Lease>, TakeError> {
    let db_error = |e: rusqlite::Error| TakeError::Db(e.to_string());
    let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate).map_err(db_error)?;
    let Some(active) = current(&tx, computer_id, now).map_err(db_error)? else { return Ok(None) };
    if !active.holder.same_as(taker) || active.acquired_at != acquired {
        return Ok(None);
    }
    let renewed = take(&tx, computer_id, taker, now)?;
    tx.commit().map_err(db_error)?;
    Ok(Some(renewed))
}

/// Take (or renew) control. Fails with the current lease when it's held by
/// someone the caller may not preempt.
pub fn take(conn: &Connection, computer_id: &str, taker: &Holder, now: i64) -> Result<Lease, TakeError> {
    let existing = current(conn, computer_id, now).map_err(|e| TakeError::Db(e.to_string()))?;
    if let Some(lease) = &existing {
        if !may_preempt(taker, &lease.holder) {
            return Err(TakeError::Held(lease.clone()));
        }
    }
    let acquired_at = match &existing {
        Some(lease) if lease.holder.same_as(taker) => lease.acquired_at.clone(),
        _ => iso(now),
    };
    // A grantee's lease never outlives their grant (D2): renewal is capped
    // at `ends_at`, so control ends on the server when the time is up.
    let mut expires = now + LEASE_TTL_SECS;
    if let Some(grant) = live_grant(conn, computer_id, taker, now).map_err(|e| TakeError::Db(e.to_string()))? {
        expires = expires.min(parse_secs(&grant.ends_at));
    }
    let expires_at = iso(expires);
    conn.execute(
        "INSERT INTO computer_control_leases (computer_id, holder_kind, holder_id, holder_label, device_id, acquired_at, expires_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
         ON CONFLICT(computer_id) DO UPDATE SET
            holder_kind = excluded.holder_kind, holder_id = excluded.holder_id,
            holder_label = excluded.holder_label, device_id = excluded.device_id,
            acquired_at = excluded.acquired_at, expires_at = excluded.expires_at",
        params![
            computer_id,
            taker.kind.as_str(),
            taker.id,
            taker.label,
            taker.device_id,
            acquired_at,
            expires_at
        ],
    )
    .map_err(|e| TakeError::Db(e.to_string()))?;
    Ok(Lease { computer_id: computer_id.to_string(), holder: taker.clone(), acquired_at, expires_at })
}

/// A delayed release must never delete a successor's lease. Match in the
/// DELETE itself so a handoff cannot interleave with a separate check.
pub(crate) fn release_matching(conn: &Connection, computer_id: &str, holder: &Holder, acquired: &str) -> rusqlite::Result<bool> {
    Ok(conn.execute(
        "DELETE FROM computer_control_leases WHERE computer_id = ?1 AND holder_kind = ?2
         AND holder_id = ?3 AND device_id IS ?4 AND acquired_at = ?5",
        params![computer_id, holder.kind.as_str(), holder.id, holder.device_id, acquired],
    )? > 0)
}

/// Hand control back. Only the holder (or a person who could take it over)
/// can release; returns whether a lease was removed.
pub fn release(conn: &Connection, computer_id: &str, releaser: &Holder, now: i64) -> rusqlite::Result<bool> {
    let Some(lease) = current(conn, computer_id, now)? else {
        conn.execute("DELETE FROM computer_control_leases WHERE computer_id = ?1", params![computer_id])?;
        return Ok(false);
    };
    if !may_preempt(releaser, &lease.holder) {
        return Ok(false);
    }
    Ok(conn.execute("DELETE FROM computer_control_leases WHERE computer_id = ?1", params![computer_id])? > 0)
}

/// Input gate: Ok when nobody holds control or `caller` does; otherwise the
/// lease that blocks them.
pub fn check_input(conn: &Connection, computer_id: &str, caller: &Holder, now: i64) -> rusqlite::Result<Result<(), Lease>> {
    Ok(match current(conn, computer_id, now)? {
        Some(lease) if !lease.holder.same_as(caller) => Err(lease),
        _ => Ok(()),
    })
}

/// What [`take_all_for_agent`] did.
#[derive(Debug, PartialEq, Eq)]
pub enum AgentTake {
    /// The agent holds (or renewed) the lease on every computer.
    Taken(Vec<Lease>),
    /// The owner turned `agents_may_use` off on one or more of them and the
    /// agent has no live grant there: it asked the owner, like a person
    /// would (D4), and waits for the answer. Nothing was taken.
    Asked(Vec<Handoff>),
}

/// Agent input on this Mac: the agent takes (or renews) the lease on every
/// one of `computer_ids` before it may send mouse or keyboard input, the same
/// rule a person follows. All-or-nothing: when someone it may not preempt (a
/// person who took over, or another agent) holds any of them, nothing is
/// taken and that lease is returned so the caller can answer 423.
///
/// Agents ask like people (D4): where the owner turned `agents_may_use` off
/// and the agent holds no live grant, it asks `owner` with `reason` (the
/// run's goal) instead, and nothing is taken.
pub fn take_all_for_agent(
    conn: &Connection,
    computer_ids: &[String],
    agent: &Holder,
    owner: &Holder,
    reason: &str,
    now: i64,
) -> Result<AgentTake, TakeError> {
    let db = |e: rusqlite::Error| TakeError::Db(e.to_string());
    let mut need_consent = Vec::new();
    for id in computer_ids {
        if !agents_may_use(conn, id).map_err(db)? && live_grant(conn, id, agent, now).map_err(db)?.is_none() {
            need_consent.push(id.clone());
        }
    }
    if !need_consent.is_empty() {
        let mut asked = Vec::new();
        for id in &need_consent {
            let ask = ConsentAsk {
                reason: reason.to_string(),
                duration_secs: DEFAULT_GRANT_SECS,
                scopes: vec![ControlScope::Input],
                shared: false,
                to_role: None,
            };
            asked.push(request_consent(conn, id, agent, owner, ask, now).map_err(|e| match e {
                HandoffError::Db(e) => TakeError::Db(e),
                other => TakeError::Db(format!("{other:?}")),
            })?);
        }
        return Ok(AgentTake::Asked(asked));
    }
    for id in computer_ids {
        if let Some(lease) = current(conn, id, now).map_err(db)? {
            if !may_preempt(agent, &lease.holder) {
                return Err(TakeError::Held(lease));
            }
        }
    }
    computer_ids.iter().map(|id| take(conn, id, agent, now)).collect::<Result<Vec<_>, _>>().map(AgentTake::Taken)
}

/// How long a hand-off request or offer stays open.
pub const HANDOFF_TTL_SECS: i64 = 600;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HandoffDirection {
    /// Asking the current holder for control.
    Request,
    /// The holder handing control to someone.
    Offer,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Handoff {
    pub id: String,
    pub computer_id: String,
    pub direction: HandoffDirection,
    pub from: Holder,
    pub to: Holder,
    pub note: Option<String>,
    pub created_at: String,
    pub expires_at: String,
    /// Control asks (V346): why, for how long, and what. `duration_secs` is
    /// set exactly on consent asks ([`request_consent`]); a plain request to
    /// the current holder leaves these empty.
    pub reason: Option<String>,
    pub duration_secs: Option<i64>,
    pub scopes: Vec<ControlScope>,
    pub shared: bool,
    /// Set when the ask goes to a role (org computers: `place_admin`).
    pub to_role: Option<String>,
}

impl Handoff {
    /// A consent ask: answered by the owner or place admins, and Allow
    /// writes a grant.
    pub fn is_consent(&self) -> bool {
        self.duration_secs.is_some()
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum HandoffError {
    /// Nobody holds control: take it directly instead.
    NotHeld,
    /// Only the current holder can offer control.
    NotHolder,
    /// No such pending hand-off (or it expired).
    NotFound,
    /// Only the side it was sent to can accept or decline.
    NotRecipient,
    /// The lease changed hands since the hand-off was made.
    Stale,
    Db(String),
}

fn db_err(e: rusqlite::Error) -> HandoffError {
    HandoffError::Db(e.to_string())
}

fn row_to_handoff(r: &rusqlite::Row<'_>) -> rusqlite::Result<Option<Handoff>> {
    let direction = match r.get::<_, String>(2)?.as_str() {
        "request" => HandoffDirection::Request,
        "offer" => HandoffDirection::Offer,
        _ => return Ok(None),
    };
    let holder = |kind: String, id: String, label: Option<String>, device_id: Option<String>| {
        HolderKind::parse(&kind).map(|kind| Holder { kind, id, label, device_id })
    };
    let (Some(from), Some(to)) = (
        holder(r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?),
        holder(r.get(7)?, r.get(8)?, r.get(9)?, r.get(10)?),
    ) else {
        return Ok(None);
    };
    let (scopes, shared) = parse_scopes(r.get::<_, Option<String>>(16)?.as_deref());
    Ok(Some(Handoff {
        id: r.get(0)?,
        computer_id: r.get(1)?,
        direction,
        from,
        to,
        note: r.get(11)?,
        created_at: r.get(12)?,
        expires_at: r.get(13)?,
        reason: r.get(14)?,
        duration_secs: r.get(15)?,
        scopes,
        shared,
        to_role: r.get(17)?,
    }))
}

const HANDOFF_COLUMNS: &str = "id, computer_id, direction, from_kind, from_id, from_label, from_device_id,
     to_kind, to_id, to_label, to_device_id, note, created_at, expires_at, reason, duration_secs, scopes, to_role";

/// Open hand-offs on a computer (expired ones are marked and left out).
pub fn pending_handoffs(conn: &Connection, computer_id: &str, now: i64) -> rusqlite::Result<Vec<Handoff>> {
    conn.execute(
        "UPDATE computer_control_handoffs SET status = 'expired', resolved_at = ?2
         WHERE computer_id = ?1 AND status = 'pending' AND expires_at <= ?2",
        params![computer_id, iso(now)],
    )?;
    let mut stmt = conn.prepare(&format!(
        "SELECT {HANDOFF_COLUMNS} FROM computer_control_handoffs
         WHERE computer_id = ?1 AND status = 'pending' ORDER BY created_at"
    ))?;
    let rows = stmt.query_map(params![computer_id], row_to_handoff)?;
    Ok(rows.filter_map(|r| r.ok().flatten()).collect())
}

fn insert_handoff(conn: &Connection, h: &Handoff) -> rusqlite::Result<()> {
    conn.execute(
        &format!(
            "INSERT INTO computer_control_handoffs ({HANDOFF_COLUMNS}, status)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, 'pending')"
        ),
        params![
            h.id,
            h.computer_id,
            match h.direction { HandoffDirection::Request => "request", HandoffDirection::Offer => "offer" },
            h.from.kind.as_str(),
            h.from.id,
            h.from.label,
            h.from.device_id,
            h.to.kind.as_str(),
            h.to.id,
            h.to.label,
            h.to.device_id,
            h.note,
            h.created_at,
            h.expires_at,
            h.reason,
            h.duration_secs,
            h.duration_secs.map(|_| scopes_json(&h.scopes, h.shared)),
            h.to_role
        ],
    )?;
    Ok(())
}

/// Ask whoever holds control for it. One open request per asker; asking
/// again refreshes it.
pub fn request_control(conn: &Connection, computer_id: &str, asker: &Holder, note: Option<String>, now: i64) -> Result<Handoff, HandoffError> {
    let lease = current(conn, computer_id, now).map_err(db_err)?.ok_or(HandoffError::NotHeld)?;
    conn.execute(
        "UPDATE computer_control_handoffs SET status = 'cancelled', resolved_at = ?5
         WHERE computer_id = ?1 AND status = 'pending' AND direction = 'request'
           AND from_kind = ?2 AND from_id = ?3 AND IFNULL(from_device_id, '') = IFNULL(?4, '')",
        params![computer_id, asker.kind.as_str(), asker.id, asker.device_id, iso(now)],
    )
    .map_err(db_err)?;
    let handoff = Handoff {
        id: format!("handoff_{}", uuid::Uuid::new_v4().simple()),
        computer_id: computer_id.to_string(),
        direction: HandoffDirection::Request,
        from: asker.clone(),
        to: lease.holder,
        note,
        created_at: iso(now),
        expires_at: iso(now + HANDOFF_TTL_SECS),
        reason: None,
        duration_secs: None,
        scopes: Vec::new(),
        shared: false,
        to_role: None,
    };
    insert_handoff(conn, &handoff).map_err(db_err)?;
    Ok(handoff)
}

/// The holder hands control to `recipient`, who accepts or declines.
pub fn offer_control(conn: &Connection, computer_id: &str, holder: &Holder, recipient: &Holder, note: Option<String>, now: i64) -> Result<Handoff, HandoffError> {
    let lease = current(conn, computer_id, now).map_err(db_err)?.ok_or(HandoffError::NotHeld)?;
    if !lease.holder.same_as(holder) {
        return Err(HandoffError::NotHolder);
    }
    let handoff = Handoff {
        id: format!("handoff_{}", uuid::Uuid::new_v4().simple()),
        computer_id: computer_id.to_string(),
        direction: HandoffDirection::Offer,
        from: holder.clone(),
        to: recipient.clone(),
        note,
        created_at: iso(now),
        expires_at: iso(now + HANDOFF_TTL_SECS),
        reason: None,
        duration_secs: None,
        scopes: Vec::new(),
        shared: false,
        to_role: None,
    };
    insert_handoff(conn, &handoff).map_err(db_err)?;
    Ok(handoff)
}

fn is_recipient(handoff: &Handoff, who: &Holder) -> bool {
    // A person answers from any of their devices.
    if handoff.to.kind == HolderKind::User && who.kind == HolderKind::User {
        return handoff.to.id == who.id;
    }
    handoff.to.same_as(who)
}

/// Accept or decline a hand-off addressed to `who`. Accepting a request
/// gives control to the asker; accepting an offer gives it to `who`.
pub fn answer_handoff(conn: &Connection, computer_id: &str, handoff_id: &str, who: &Holder, accept: bool, now: i64) -> Result<Option<Lease>, HandoffError> {
    let handoff = pending_handoffs(conn, computer_id, now)
        .map_err(db_err)?
        .into_iter()
        .find(|h| h.id == handoff_id)
        .ok_or(HandoffError::NotFound)?;
    if !is_recipient(&handoff, who) {
        return Err(HandoffError::NotRecipient);
    }
    let resolve = |status: &str| {
        conn.execute(
            "UPDATE computer_control_handoffs SET status = ?2, resolved_at = ?3 WHERE id = ?1",
            params![handoff.id, status, iso(now)],
        )
        .map_err(db_err)
    };
    if !accept {
        resolve("declined")?;
        return Ok(None);
    }
    // The hand-off only holds while the person who made it (request: the
    // holder it went to; offer: the holder who made it) still has control.
    let giver = match handoff.direction {
        HandoffDirection::Request => &handoff.to,
        HandoffDirection::Offer => &handoff.from,
    };
    let lease = current(conn, computer_id, now).map_err(db_err)?;
    if !lease.as_ref().is_some_and(|l| l.holder.id == giver.id && l.holder.kind == giver.kind) {
        resolve("expired")?;
        return Err(HandoffError::Stale);
    }
    let mut taker = match handoff.direction {
        HandoffDirection::Request => handoff.from.clone(),
        HandoffDirection::Offer => handoff.to.clone(),
    };
    // A person accepting an offer takes control on the device they accepted from.
    if handoff.direction == HandoffDirection::Offer && who.kind == HolderKind::User {
        taker.device_id = who.device_id.clone();
    }
    conn.execute("DELETE FROM computer_control_leases WHERE computer_id = ?1", params![computer_id]).map_err(db_err)?;
    let lease = take(conn, computer_id, &taker, now).map_err(|e| match e {
        TakeError::Db(e) => HandoffError::Db(e),
        TakeError::Held(_) => HandoffError::Stale,
    })?;
    resolve("accepted")?;
    Ok(Some(lease))
}

// ---------------------------------------------------------------------------
// Consent grants (V346): Control plan section 3, D2-D4.
// ---------------------------------------------------------------------------

/// What a control grant covers. Mouse and keyboard are `input`, shell is
/// `terminal`, upload and download are `files`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ControlScope {
    Input,
    Terminal,
    Files,
}

impl ControlScope {
    pub fn as_str(self) -> &'static str {
        match self {
            ControlScope::Input => "input",
            ControlScope::Terminal => "terminal",
            ControlScope::Files => "files",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "input" => Some(ControlScope::Input),
            "terminal" => Some(ControlScope::Terminal),
            "files" => Some(ControlScope::Files),
            _ => None,
        }
    }
}

/// The durations a person can pick (15 min, 30 min, 1 h, 2 h).
pub const GRANT_DURATIONS: [i64; 4] = [900, 1800, 3600, 7200];
/// The duration when an ask names none (agents always use it).
pub const DEFAULT_GRANT_SECS: i64 = 1800;

/// Stored form of a scope list: a JSON list, with `shared` in it when the
/// owner's own remote devices keep API input alongside the grantee (D3).
fn scopes_json(scopes: &[ControlScope], shared: bool) -> String {
    let mut list: Vec<&str> = scopes.iter().map(|s| s.as_str()).collect();
    if shared {
        list.push("shared");
    }
    serde_json::to_string(&list).unwrap_or_else(|_| "[]".into())
}

pub(crate) fn parse_scopes(stored: Option<&str>) -> (Vec<ControlScope>, bool) {
    let list: Vec<String> = stored.and_then(|s| serde_json::from_str(s).ok()).unwrap_or_default();
    let shared = list.iter().any(|s| s == "shared");
    let mut scopes: Vec<ControlScope> = list.iter().filter_map(|s| ControlScope::parse(s)).collect();
    scopes.dedup();
    (scopes, shared)
}

/// One Allow: consent with a hard end. The lease is the 120 s lock under it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Grant {
    pub id: String,
    pub computer_id: String,
    pub grantee_kind: HolderKind,
    pub grantee_id: String,
    pub grantee_label: Option<String>,
    pub granted_by: String,
    pub handoff_id: Option<String>,
    pub reason: String,
    pub scopes: Vec<ControlScope>,
    pub shared: bool,
    pub starts_at: String,
    pub ends_at: String,
    pub revoked_at: Option<String>,
    pub revoked_by: Option<String>,
}

impl Grant {
    pub fn covers(&self, scope: ControlScope) -> bool {
        self.scopes.contains(&scope)
    }

    fn is_for(&self, who: &Holder) -> bool {
        self.grantee_kind == who.kind && self.grantee_id == who.id
    }
}

const GRANT_COLUMNS: &str = "id, computer_id, grantee_kind, grantee_id, grantee_label, granted_by, handoff_id,
     reason, scopes, shared, starts_at, ends_at, revoked_at, revoked_by";

fn row_to_grant(r: &rusqlite::Row<'_>) -> rusqlite::Result<Option<Grant>> {
    let Some(grantee_kind) = HolderKind::parse(&r.get::<_, String>(2)?) else {
        return Ok(None);
    };
    let (scopes, _) = parse_scopes(r.get::<_, Option<String>>(8)?.as_deref());
    Ok(Some(Grant {
        id: r.get(0)?,
        computer_id: r.get(1)?,
        grantee_kind,
        grantee_id: r.get(3)?,
        grantee_label: r.get(4)?,
        granted_by: r.get(5)?,
        handoff_id: r.get(6)?,
        reason: r.get(7)?,
        scopes,
        shared: r.get::<_, i64>(9)? != 0,
        starts_at: r.get(10)?,
        ends_at: r.get(11)?,
        revoked_at: r.get(12)?,
        revoked_by: r.get(13)?,
    }))
}

/// The live (not revoked, not ended) grant `who` holds on a computer, if
/// any. A person's grant covers every device they use.
pub fn live_grant(conn: &Connection, computer_id: &str, who: &Holder, now: i64) -> rusqlite::Result<Option<Grant>> {
    let row = conn
        .query_row(
            &format!(
                "SELECT {GRANT_COLUMNS} FROM computer_control_grants
                 WHERE computer_id = ?1 AND grantee_kind = ?2 AND grantee_id = ?3
                   AND revoked_at IS NULL AND ends_at > ?4
                 ORDER BY ends_at DESC LIMIT 1"
            ),
            params![computer_id, who.kind.as_str(), who.id, iso(now)],
            row_to_grant,
        )
        .optional()?;
    Ok(row.flatten())
}

/// A grant by id (live or not).
pub fn grant_by_id(conn: &Connection, computer_id: &str, grant_id: &str) -> rusqlite::Result<Option<Grant>> {
    let row = conn
        .query_row(
            &format!("SELECT {GRANT_COLUMNS} FROM computer_control_grants WHERE id = ?1 AND computer_id = ?2"),
            params![grant_id, computer_id],
            row_to_grant,
        )
        .optional()?;
    Ok(row.flatten())
}

/// End a grant now (Stop) and release the lease when its grantee holds it.
/// Returns the grant as stored after the change; `None` when there is no
/// such grant. Stopping an ended or revoked grant changes nothing.
pub fn stop_grant(conn: &Connection, computer_id: &str, grant_id: &str, stopped_by: &str, now: i64) -> rusqlite::Result<Option<Grant>> {
    let Some(grant) = grant_by_id(conn, computer_id, grant_id)? else {
        return Ok(None);
    };
    conn.execute(
        "UPDATE computer_control_grants SET revoked_at = ?3, revoked_by = ?4
         WHERE id = ?1 AND computer_id = ?2 AND revoked_at IS NULL",
        params![grant_id, computer_id, iso(now), stopped_by],
    )?;
    conn.execute(
        "DELETE FROM computer_control_leases WHERE computer_id = ?1 AND holder_kind = ?2 AND holder_id = ?3",
        params![computer_id, grant.grantee_kind.as_str(), grant.grantee_id],
    )?;
    grant_by_id(conn, computer_id, grant_id)
}

/// The owner's `agents_may_use` switch (menu bar). No row means on, so
/// today's agent runs keep working.
pub fn agents_may_use(conn: &Connection, computer_id: &str) -> rusqlite::Result<bool> {
    let enabled: Option<i64> = conn
        .query_row(
            "SELECT enabled FROM computer_standing_permissions
             WHERE computer_id = ?1 AND subject_kind = 'owner' AND subject_id = '' AND kind = 'agents_may_use'",
            params![computer_id],
            |r| r.get(0),
        )
        .optional()?;
    Ok(enabled.is_none_or(|v| v != 0))
}

/// A control ask (`POST /computers/{id}/control/request`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConsentAsk {
    pub reason: String,
    pub duration_secs: i64,
    pub scopes: Vec<ControlScope>,
    pub shared: bool,
    /// `place_admin` when the ask goes to an org computer's place admins.
    pub to_role: Option<String>,
}

/// Ask for control with consent: the ask goes to `answer_to` (the owner, or
/// for an org computer the org as a role), whoever holds the lease. A person
/// asking again replaces their open ask; an agent that already has an open
/// ask gets it back, so a run that retries each step asks once.
pub fn request_consent(
    conn: &Connection,
    computer_id: &str,
    asker: &Holder,
    answer_to: &Holder,
    ask: ConsentAsk,
    now: i64,
) -> Result<Handoff, HandoffError> {
    let mine = |h: &Handoff| h.is_consent() && h.from.kind == asker.kind && h.from.id == asker.id;
    if asker.kind != HolderKind::User {
        if let Some(open) = pending_handoffs(conn, computer_id, now).map_err(db_err)?.into_iter().find(|h| mine(h)) {
            return Ok(open);
        }
    }
    conn.execute(
        "UPDATE computer_control_handoffs SET status = 'cancelled', resolved_at = ?4
         WHERE computer_id = ?1 AND status = 'pending' AND direction = 'request'
           AND from_kind = ?2 AND from_id = ?3 AND duration_secs IS NOT NULL",
        params![computer_id, asker.kind.as_str(), asker.id, iso(now)],
    )
    .map_err(db_err)?;
    let mut scopes = ask.scopes;
    scopes.dedup();
    let handoff = Handoff {
        id: format!("handoff_{}", uuid::Uuid::new_v4().simple()),
        computer_id: computer_id.to_string(),
        direction: HandoffDirection::Request,
        from: asker.clone(),
        to: answer_to.clone(),
        // Older clients show `note`.
        note: Some(ask.reason.clone()),
        created_at: iso(now),
        expires_at: iso(now + HANDOFF_TTL_SECS),
        reason: Some(ask.reason),
        duration_secs: Some(ask.duration_secs),
        scopes,
        shared: ask.shared,
        to_role: ask.to_role,
    };
    insert_handoff(conn, &handoff).map_err(db_err)?;
    Ok(handoff)
}

/// An open hand-off by id (expired ones are marked and not found).
pub fn pending_handoff(conn: &Connection, computer_id: &str, handoff_id: &str, now: i64) -> Result<Handoff, HandoffError> {
    pending_handoffs(conn, computer_id, now)
        .map_err(db_err)?
        .into_iter()
        .find(|h| h.id == handoff_id)
        .ok_or(HandoffError::NotFound)
}

/// What answering a consent ask did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConsentAnswer {
    pub handoff: Handoff,
    pub grant: Option<Grant>,
    pub lease: Option<Lease>,
}

/// Allow or Decline a consent ask. The caller has already checked that
/// `answerer` may answer it (`computer_routes::control_answerers`). First
/// answer wins: a second answer finds the ask closed (`NotFound`). Allow
/// writes a grant ending `duration_secs` from now and gives the asker the
/// lease, capped at the grant's end.
pub fn answer_consent(
    conn: &Connection,
    computer_id: &str,
    handoff_id: &str,
    answerer: &Holder,
    accept: bool,
    now: i64,
) -> Result<ConsentAnswer, HandoffError> {
    let handoff = pending_handoff(conn, computer_id, handoff_id, now)?;
    let Some(duration) = handoff.duration_secs else {
        return Err(HandoffError::NotFound);
    };
    let closed = conn
        .execute(
            "UPDATE computer_control_handoffs SET status = ?2, resolved_at = ?3 WHERE id = ?1 AND status = 'pending'",
            params![handoff.id, if accept { "accepted" } else { "declined" }, iso(now)],
        )
        .map_err(db_err)?;
    if closed == 0 {
        return Err(HandoffError::NotFound);
    }
    if !accept {
        return Ok(ConsentAnswer { handoff, grant: None, lease: None });
    }
    let grant = Grant {
        id: format!("grant_{}", uuid::Uuid::new_v4().simple()),
        computer_id: computer_id.to_string(),
        grantee_kind: handoff.from.kind,
        grantee_id: handoff.from.id.clone(),
        grantee_label: handoff.from.label.clone(),
        granted_by: answerer.id.clone(),
        handoff_id: Some(handoff.id.clone()),
        reason: handoff.reason.clone().unwrap_or_default(),
        scopes: handoff.scopes.clone(),
        shared: handoff.shared,
        starts_at: iso(now),
        ends_at: iso(now + duration),
        revoked_at: None,
        revoked_by: None,
    };
    conn.execute(
        &format!("INSERT INTO computer_control_grants ({GRANT_COLUMNS}) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, NULL, NULL)"),
        params![
            grant.id,
            grant.computer_id,
            grant.grantee_kind.as_str(),
            grant.grantee_id,
            grant.grantee_label,
            grant.granted_by,
            grant.handoff_id,
            grant.reason,
            scopes_json(&grant.scopes, false),
            grant.shared as i64,
            grant.starts_at,
            grant.ends_at
        ],
    )
    .map_err(db_err)?;
    // The answerer consents for the computer: whoever held the lease (the
    // owner's own session or agent) hands it over.
    conn.execute("DELETE FROM computer_control_leases WHERE computer_id = ?1", params![computer_id]).map_err(db_err)?;
    let lease = take(conn, computer_id, &handoff.from, now).map_err(|e| match e {
        TakeError::Db(e) => HandoffError::Db(e),
        TakeError::Held(_) => HandoffError::Stale,
    })?;
    Ok(ConsentAnswer { handoff, grant: Some(grant), lease: Some(lease) })
}

/// How the caller relates to the computer, for [`gate_control`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Relation {
    /// The owner (for an org computer: one of the people who answer its
    /// control asks).
    Owner,
    /// An agent run by the owner.
    OwnersAgent,
    /// Anyone else: needs a live grant.
    Other,
}

#[derive(Debug, PartialEq, Eq)]
pub enum ControlRefusal {
    /// No live grant (never asked, ended or stopped): ask first.
    AskRequired,
    /// The live grant doesn't cover this kind of action.
    ScopeMissing(ControlScope),
    /// Someone else holds control.
    Held(Lease),
    Db(String),
}

/// The input gate for one action (Control plan section 3).
///
/// * The owner: allowed unless someone else holds the lease; a grantee whose
///   grant is `shared` doesn't block the owner's own remote devices (D3).
/// * The owner's own agents while `agents_may_use` is on (the default): the
///   legacy rule, no live lease (or their own) means allowed.
/// * Everyone else, and the owner's agents with the switch off: a live grant
///   that covers `scope`. They then take (or renew) the lease, capped at the
///   grant's end; someone they may not preempt holding it refuses.
///
/// `files` (upload, download) never needed the screen, so it checks consent
/// only and leaves the lease alone, as before Control.
pub fn gate_control(
    conn: &Connection,
    computer_id: &str,
    caller: &Holder,
    relation: Relation,
    scope: ControlScope,
    now: i64,
) -> Result<(), ControlRefusal> {
    let db = |e: rusqlite::Error| ControlRefusal::Db(e.to_string());
    let relation = match relation {
        Relation::OwnersAgent if !agents_may_use(conn, computer_id).map_err(db)? => Relation::Other,
        other => other,
    };
    if scope == ControlScope::Files {
        return match relation {
            Relation::Owner | Relation::OwnersAgent => Ok(()),
            Relation::Other => match live_grant(conn, computer_id, caller, now).map_err(db)? {
                Some(grant) if grant.covers(scope) => Ok(()),
                Some(_) => Err(ControlRefusal::ScopeMissing(scope)),
                None => Err(ControlRefusal::AskRequired),
            },
        };
    }
    match relation {
        Relation::Owner => match current(conn, computer_id, now).map_err(db)? {
            Some(lease) if !lease.holder.same_as(caller) => {
                let shared = caller.kind == HolderKind::User
                    && live_grant(conn, computer_id, &lease.holder, now).map_err(db)?.is_some_and(|g| g.shared);
                if shared {
                    Ok(())
                } else {
                    Err(ControlRefusal::Held(lease))
                }
            }
            _ => Ok(()),
        },
        Relation::OwnersAgent => match current(conn, computer_id, now).map_err(db)? {
            Some(lease) if !lease.holder.same_as(caller) => Err(ControlRefusal::Held(lease)),
            _ => Ok(()),
        },
        Relation::Other => {
            let grant = live_grant(conn, computer_id, caller, now).map_err(db)?.ok_or(ControlRefusal::AskRequired)?;
            if !grant.covers(scope) {
                return Err(ControlRefusal::ScopeMissing(scope));
            }
            debug_assert!(grant.is_for(caller));
            match current(conn, computer_id, now).map_err(db)? {
                Some(lease) if lease.holder.same_as(caller) => Ok(()),
                Some(lease) if !may_preempt(caller, &lease.holder) => Err(ControlRefusal::Held(lease)),
                _ => take(conn, computer_id, caller, now).map(|_| ()).map_err(|e| match e {
                    TakeError::Held(lease) => ControlRefusal::Held(lease),
                    TakeError::Db(e) => ControlRefusal::Db(e),
                }),
            }
        }
    }
}

/// Test schema: the lease tables plus V346 (with a bare `computers` table so
/// its ALTERs apply). Shared by every test that takes a lease, since `take`
/// reads grants.
#[cfg(test)]
pub(crate) fn test_schema(conn: &Connection) {
    conn.execute_batch(include_str!("../migrations/V189__computer_control_leases.sql")).unwrap();
    conn.execute_batch(include_str!("../migrations/V190__computer_control_handoffs.sql")).unwrap();
    conn.execute_batch("CREATE TABLE IF NOT EXISTS computers (id TEXT PRIMARY KEY);").unwrap();
    // Org computers resolve place admins through rbac roles (control_rights).
    conn.execute_batch(include_str!("../migrations/V45__rbac_roles_and_groups.sql")).unwrap();
    conn.execute_batch(include_str!("../migrations/V346__control_consent_places_rights.sql")).unwrap();
    conn.execute_batch(include_str!("../migrations/V347__control_grant_expiry_and_health.sql")).unwrap();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn db() -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        test_schema(&conn);
        conn
    }

    fn user(id: &str, device: &str) -> Holder {
        Holder { kind: HolderKind::User, id: id.into(), label: None, device_id: Some(device.into()) }
    }

    fn agent(id: &str) -> Holder {
        Holder { kind: HolderKind::Agent, id: id.into(), label: Some("Researcher".into()), device_id: None }
    }

    #[test]
    fn heartbeat_cannot_reclaim_a_transferred_or_expired_lease() {
        let mut conn = db();
        let first = user("u1", "laptop");
        let next = user("u1", "phone");
        let lease = take(&conn, "c1", &first, 1000).unwrap();
        assert!(renew(&mut conn, "c1", &first, &lease.acquired_at, 1001).unwrap().is_some());
        let moved = take(&conn, "c1", &next, 1002).unwrap();
        assert!(renew(&mut conn, "c1", &first, &lease.acquired_at, 1003).unwrap().is_none());
        assert_eq!(current(&conn, "c1", 1004).unwrap().unwrap().holder, next);
        assert!(renew(&mut conn, "c1", &next, &moved.acquired_at, 1003 + LEASE_TTL_SECS).unwrap().is_none());
    }

    #[test]
    fn delayed_release_preserves_the_new_controller() {
        let conn = db();
        let phone = user("u1", "phone");
        let mac = user("u1", "mac");
        let old = take(&conn, "c1", &phone, 1000).unwrap();
        let moved = take(&conn, "c1", &mac, 1001).unwrap();
        assert!(!release_matching(&conn, "c1", &phone, &moved.acquired_at).unwrap());
        let new = take(&conn, "c1", &phone, 1002).unwrap();
        assert!(!release_matching(&conn, "c1", &phone, &old.acquired_at).unwrap());
        assert!(release_matching(&conn, "c1", &phone, &new.acquired_at).unwrap());
    }

    #[test]
    fn free_computer_accepts_input_from_anyone() {
        let conn = db();
        assert_eq!(check_input(&conn, "c1", &agent("a1"), 1_000).unwrap(), Ok(()));
    }

    #[test]
    fn an_agent_needs_the_lease_on_this_mac_and_a_person_takes_over() {
        let conn = db();
        let ids = vec!["mac".to_string()];
        let owner = user("u1", "laptop");
        // Free: the agent takes it.
        let Ok(AgentTake::Taken(taken)) = take_all_for_agent(&conn, &ids, &agent("a1"), &owner, "goal", 1_000) else {
            panic!("a free computer is taken");
        };
        assert_eq!(taken[0].holder.id, "a1");
        // The same agent renews it on its next step.
        assert!(take_all_for_agent(&conn, &ids, &agent("a1"), &owner, "goal", 1_010).is_ok());
        // The person takes over; the agent is then locked out (423).
        take(&conn, "mac", &user("u1", "laptop"), 1_020).unwrap();
        let Err(TakeError::Held(lease)) = take_all_for_agent(&conn, &ids, &agent("a1"), &owner, "goal", 1_030) else {
            panic!("a person holding control must block the agent");
        };
        assert_eq!(lease.holder.kind, HolderKind::User);
        // All-or-nothing: a blocked row means nothing else is taken.
        let two = vec!["free".to_string(), "mac".to_string()];
        assert!(take_all_for_agent(&conn, &two, &agent("a1"), &owner, "goal", 1_030).is_err());
        assert!(current(&conn, "free", 1_030).unwrap().is_none());
    }

    #[test]
    fn one_controller_at_a_time() {
        let conn = db();
        take(&conn, "c1", &agent("a1"), 1_000).unwrap();
        assert!(check_input(&conn, "c1", &agent("a1"), 1_010).unwrap().is_ok());
        let blocked = check_input(&conn, "c1", &user("u1", "phone"), 1_010).unwrap().unwrap_err();
        assert_eq!(blocked.holder.id, "a1");
        // Another agent can't grab it.
        assert!(matches!(take(&conn, "c1", &agent("a2"), 1_010), Err(TakeError::Held(_))));
    }

    #[test]
    fn a_person_takes_over_from_an_agent_and_hands_back() {
        let conn = db();
        take(&conn, "c1", &agent("a1"), 1_000).unwrap();
        let lease = take(&conn, "c1", &user("u1", "phone"), 1_005).unwrap();
        assert_eq!(lease.holder.kind, HolderKind::User);
        assert!(check_input(&conn, "c1", &agent("a1"), 1_006).unwrap().is_err());
        // The agent can't take it back from a person.
        assert!(matches!(take(&conn, "c1", &agent("a1"), 1_006), Err(TakeError::Held(_))));
        assert!(release(&conn, "c1", &user("u1", "phone"), 1_007).unwrap());
        assert!(check_input(&conn, "c1", &agent("a1"), 1_008).unwrap().is_ok());
    }

    #[test]
    fn control_moves_between_your_own_devices_but_not_to_other_people() {
        let conn = db();
        take(&conn, "c1", &user("u1", "mac"), 1_000).unwrap();
        assert!(take(&conn, "c1", &user("u1", "phone"), 1_001).is_ok());
        assert!(matches!(take(&conn, "c1", &user("u2", "laptop"), 1_002), Err(TakeError::Held(_))));
        assert!(!release(&conn, "c1", &user("u2", "laptop"), 1_003).unwrap());
    }

    #[test]
    fn leases_expire_and_renewing_keeps_the_start_time() {
        let conn = db();
        let first = take(&conn, "c1", &agent("a1"), 1_000).unwrap();
        let renewed = take(&conn, "c1", &agent("a1"), 1_100).unwrap();
        assert_eq!(renewed.acquired_at, first.acquired_at);
        assert!(current(&conn, "c1", 1_100 + LEASE_TTL_SECS - 1).unwrap().is_some());
        assert!(current(&conn, "c1", 1_100 + LEASE_TTL_SECS).unwrap().is_none());
        // Expired: anyone may send input and take control.
        assert!(take(&conn, "c1", &agent("a2"), 1_100 + LEASE_TTL_SECS + 1).is_ok());
    }

    #[test]
    fn an_agent_asks_a_person_for_control_and_gets_it_when_accepted() {
        let conn = db();
        take(&conn, "c1", &user("u1", "mac"), 1_000).unwrap();
        let ask = request_control(&conn, "c1", &agent("a1"), Some("need to finish the form".into()), 1_001).unwrap();
        assert_eq!(ask.to.id, "u1");
        assert_eq!(pending_handoffs(&conn, "c1", 1_002).unwrap().len(), 1);
        // The person answers from their phone.
        let lease = answer_handoff(&conn, "c1", &ask.id, &user("u1", "phone"), true, 1_003).unwrap().unwrap();
        assert_eq!(lease.holder.id, "a1");
        assert!(pending_handoffs(&conn, "c1", 1_004).unwrap().is_empty());
        assert!(check_input(&conn, "c1", &agent("a1"), 1_004).unwrap().is_ok());
    }

    #[test]
    fn declining_keeps_control_and_only_the_recipient_can_answer() {
        let conn = db();
        take(&conn, "c1", &user("u1", "mac"), 1_000).unwrap();
        let ask = request_control(&conn, "c1", &agent("a1"), None, 1_001).unwrap();
        assert_eq!(answer_handoff(&conn, "c1", &ask.id, &agent("a2"), true, 1_002), Err(HandoffError::NotRecipient));
        assert_eq!(answer_handoff(&conn, "c1", &ask.id, &user("u1", "mac"), false, 1_002), Ok(None));
        assert_eq!(current(&conn, "c1", 1_003).unwrap().unwrap().holder.id, "u1");
    }

    #[test]
    fn a_holder_offers_control_and_the_recipient_accepts() {
        let conn = db();
        take(&conn, "c1", &user("u1", "mac"), 1_000).unwrap();
        assert_eq!(offer_control(&conn, "c1", &agent("a1"), &user("u1", "mac"), None, 1_001), Err(HandoffError::NotHolder));
        let offer = offer_control(&conn, "c1", &user("u1", "mac"), &agent("a1"), None, 1_001).unwrap();
        let lease = answer_handoff(&conn, "c1", &offer.id, &agent("a1"), true, 1_002).unwrap().unwrap();
        assert_eq!(lease.holder.kind, HolderKind::Agent);
    }

    #[test]
    fn hand_offs_go_stale_or_expire() {
        let conn = db();
        take(&conn, "c1", &user("u1", "mac"), 1_000).unwrap();
        let ask = request_control(&conn, "c1", &agent("a1"), None, 1_001).unwrap();
        // Control changed hands before the answer: the request is stale.
        release(&conn, "c1", &user("u1", "mac"), 1_002).unwrap();
        take(&conn, "c1", &agent("a2"), 1_003).unwrap();
        assert_eq!(answer_handoff(&conn, "c1", &ask.id, &user("u1", "mac"), true, 1_004), Err(HandoffError::Stale));
        let old = request_control(&conn, "c1", &agent("a3"), None, 1_005).unwrap();
        assert!(pending_handoffs(&conn, "c1", 1_005 + HANDOFF_TTL_SECS).unwrap().iter().all(|h| h.id != old.id));
        assert_eq!(request_control(&conn, "c2", &agent("a1"), None, 1_006), Err(HandoffError::NotHeld));
    }

    fn ask(scopes: Vec<ControlScope>, secs: i64) -> ConsentAsk {
        ConsentAsk { reason: "Fix the printer driver".into(), duration_secs: secs, scopes, shared: false, to_role: None }
    }

    /// Asks, is allowed, and returns the grant (Control plan section 3).
    fn allowed(conn: &Connection, asker: &Holder, scopes: Vec<ControlScope>, secs: i64, now: i64) -> Grant {
        let owner = user("owner", "mac");
        let h = request_consent(conn, "c1", asker, &owner, ask(scopes, secs), now).unwrap();
        answer_consent(conn, "c1", &h.id, &owner, true, now).unwrap().grant.unwrap()
    }

    #[test]
    fn lease_renewal_is_capped_at_the_grant_end() {
        let conn = db();
        let sam = user("sam", "laptop");
        // A 15-minute grant: the lease never runs past its end, however
        // often Sam renews.
        let grant = allowed(&conn, &sam, vec![ControlScope::Input], 900, 10_000);
        assert_eq!(parse_secs(&grant.ends_at), 10_900);
        // Far from the end, a renewal is the normal 120 s.
        let early = take(&conn, "c1", &sam, 10_100).unwrap();
        assert_eq!(parse_secs(&early.expires_at), 10_100 + LEASE_TTL_SECS);
        let near_end = take(&conn, "c1", &sam, 10_850).unwrap();
        assert_eq!(parse_secs(&near_end.expires_at), 10_900, "renewal is capped at ends_at, not now + 120 s");
        assert!(current(&conn, "c1", 10_899).unwrap().is_some());
        assert!(current(&conn, "c1", 10_900).unwrap().is_none(), "control ends with the grant");
    }

    #[test]
    fn an_expired_grant_refuses_input() {
        let conn = db();
        let sam = user("sam", "laptop");
        allowed(&conn, &sam, vec![ControlScope::Input], 900, 10_000);
        assert_eq!(gate_control(&conn, "c1", &sam, Relation::Other, ControlScope::Input, 10_500), Ok(()));
        // Time is up: no "no lease means allowed" for someone who isn't the owner.
        assert_eq!(gate_control(&conn, "c1", &sam, Relation::Other, ControlScope::Input, 10_900), Err(ControlRefusal::AskRequired));
        assert_eq!(gate_control(&conn, "c1", &sam, Relation::Other, ControlScope::Input, 20_000), Err(ControlRefusal::AskRequired));
        // Stopped early: refused too, and the lease is gone.
        let grant = allowed(&conn, &sam, vec![ControlScope::Input], 900, 30_000);
        assert!(stop_grant(&conn, "c1", &grant.id, "owner", 30_010).unwrap().unwrap().revoked_at.is_some());
        assert!(current(&conn, "c1", 30_011).unwrap().is_none());
        assert_eq!(gate_control(&conn, "c1", &sam, Relation::Other, ControlScope::Input, 30_011), Err(ControlRefusal::AskRequired));
        // The owner keeps the legacy rule: nobody holds it, so input is allowed.
        assert_eq!(gate_control(&conn, "c1", &user("owner", "mac"), Relation::Owner, ControlScope::Input, 30_012), Ok(()));
    }

    #[test]
    fn a_scope_miss_refuses_shell() {
        let conn = db();
        let sam = user("sam", "laptop");
        allowed(&conn, &sam, vec![ControlScope::Input, ControlScope::Files], 1800, 10_000);
        assert_eq!(gate_control(&conn, "c1", &sam, Relation::Other, ControlScope::Input, 10_001), Ok(()));
        assert_eq!(gate_control(&conn, "c1", &sam, Relation::Other, ControlScope::Files, 10_002), Ok(()));
        assert_eq!(
            gate_control(&conn, "c1", &sam, Relation::Other, ControlScope::Terminal, 10_003),
            Err(ControlRefusal::ScopeMissing(ControlScope::Terminal))
        );
    }
}
