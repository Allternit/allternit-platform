//! Durable copy of MCP watches (MCP Events contract C4, table `mcp_watches`,
//! migration V320).
//!
//! The live view of a watch is the in-memory map in
//! [`crate::mcp_events_client`]; this table is what survives a restart. A row
//! is written when a watch starts, its cursor after every poll batch that
//! returns one (a null cursor is never stored, and never replaces a stored
//! one), its `lease_until` when the lease is renewed, and its `state` when it
//! stops (`ended`), lapses (`lapsed`) or is resumed (`active`). On start the
//! client resumes each `active` row whose lease is still valid from its stored
//! cursor; every other `active` row becomes `lapsed`.

use std::time::Duration;

use chrono::{DateTime, SecondsFormat, Utc};
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};

use crate::db::DbHandle;

/// Longest `maxAgeMs` a resumed poll asks for.
pub const MAX_RESUME_AGE_MS: u64 = 24 * 60 * 60 * 1000;

pub const ACTIVE: &str = "active";
pub const PAUSED: &str = "paused";
pub const LAPSED: &str = "lapsed";
pub const ENDED: &str = "ended";

/// Why a watch lapsed.
pub const LEASE_EXPIRED: &str = "lease_expired";
pub const RESTART: &str = "restart";
/// This runtime is not on the owner's own computer (P16).
pub const NO_COMPUTER: &str = "compute_required";
/// Why a watch ended.
pub const STOPPED: &str = "stopped";

#[derive(Debug, Clone, PartialEq)]
pub struct WatchRow {
    pub id: String,
    pub user_id: String,
    pub connector_id: String,
    pub event: String,
    pub arguments: Value,
    pub session_id: String,
    pub bot_id: Option<String>,
    /// `"poll"` (polls, or streams with `events/stream` when the server
    /// pushes and the connector's shared session has a free stream slot) or
    /// `"webhook"`. An empty `session_id` is a watch with no chat open.
    pub delivery: String,
    /// The events subscription a webhook watch created (C4).
    pub subscription_id: Option<String>,
    pub cursor: Option<String>,
    pub cursor_at: Option<String>,
    pub lease_until: String,
    pub state: String,
    pub state_reason: Option<String>,
    pub instruction: Option<String>,
    pub when_json: Option<String>,
    /// C8 digest window in seconds: 0 (off) or 300 to 86400.
    pub digest_window_seconds: u32,
    pub created_at: String,
    pub updated_at: String,
}

const COLS: &str = "id, user_id, connector_id, event, arguments_json, session_id, bot_id, delivery, subscription_id, cursor, cursor_at, lease_until, state, state_reason, instruction, when_json, created_at, updated_at, digest_window_seconds";

fn read_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<WatchRow> {
    let args: String = r.get(4)?;
    Ok(WatchRow {
        id: r.get(0)?,
        user_id: r.get(1)?,
        connector_id: r.get(2)?,
        event: r.get(3)?,
        arguments: serde_json::from_str(&args).unwrap_or_else(|_| json!({})),
        session_id: r.get(5)?,
        bot_id: r.get(6)?,
        delivery: r.get(7)?,
        subscription_id: r.get(8)?,
        cursor: r.get(9)?,
        cursor_at: r.get(10)?,
        lease_until: r.get(11)?,
        state: r.get(12)?,
        state_reason: r.get(13)?,
        instruction: r.get(14)?,
        when_json: r.get(15)?,
        created_at: r.get(16)?,
        updated_at: r.get(17)?,
        digest_window_seconds: r.get::<_, i64>(18)?.max(0) as u32,
    })
}

fn now() -> String {
    stamp(Utc::now())
}

/// `at` as RFC 3339 with a fixed width (microseconds, `Z`), so stored times
/// also compare correctly as strings in SQL.
pub fn stamp(at: DateTime<Utc>) -> String {
    at.to_rfc3339_opts(SecondsFormat::Micros, true)
}

fn parse(at: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(at).ok().map(|t| t.with_timezone(&Utc))
}

impl WatchRow {
    /// A new `active` row (no cursor yet).
    #[allow(clippy::too_many_arguments)]
    pub fn new(id: &str, user_id: &str, connector_id: &str, event: &str, arguments: &Value, session_id: &str, bot_id: Option<&str>, delivery: &str, instruction: Option<&str>, lease_until: DateTime<Utc>) -> Self {
        let at = now();
        WatchRow {
            id: id.to_string(),
            user_id: user_id.to_string(),
            connector_id: connector_id.to_string(),
            event: event.to_string(),
            arguments: arguments.clone(),
            session_id: session_id.to_string(),
            bot_id: bot_id.map(String::from),
            delivery: delivery.to_string(),
            subscription_id: None,
            cursor: None,
            cursor_at: None,
            lease_until: stamp(lease_until),
            state: ACTIVE.to_string(),
            state_reason: None,
            instruction: instruction.map(String::from),
            when_json: None,
            digest_window_seconds: 0,
            created_at: at.clone(),
            updated_at: at,
        }
    }

    /// Whether the lease is still valid at `at`.
    pub fn lease_valid(&self, at: DateTime<Utc>) -> bool {
        parse(&self.lease_until).is_some_and(|l| l > at)
    }

    /// How long the lease has left at `at` (zero when it is past).
    pub fn lease_left(&self, at: DateTime<Utc>) -> Duration {
        parse(&self.lease_until).and_then(|l| (l - at).to_std().ok()).unwrap_or(Duration::ZERO)
    }

    /// `maxAgeMs` for a resumed poll: the age of the stored cursor, at most
    /// 24 h. `None` when there is no cursor (the poll starts "from now").
    pub fn resume_max_age_ms(&self, at: DateTime<Utc>) -> Option<u64> {
        self.cursor.as_ref()?;
        let since = self.cursor_at.as_deref().and_then(parse)?;
        let age = (at - since).num_milliseconds().max(0) as u64;
        Some(age.min(MAX_RESUME_AGE_MS))
    }

    /// Lapsed and paused watches can be started again from their cursor.
    pub fn resumable(&self) -> bool {
        self.state == LAPSED || self.state == PAUSED
    }

    /// The watch view (same keys as a live watch) for a watch that is not
    /// running: no lines, no counts.
    pub fn view(&self) -> Value {
        json!({
            "watchId": self.id,
            "server": self.connector_id,
            "event": self.event,
            "arguments": self.arguments,
            "sessionId": self.session_id,
            "startedAt": self.created_at,
            "eventCount": 0,
            "lastEventAt": null,
            "mode": self.delivery,
            "pollMs": null,
            "tail": [],
            "lineCount": 0,
            "lastWokeAt": null,
            "tooLargeCount": 0,
            "lastWakeError": null,
            "budgetReached": null,
            "lastWakeCount": null,
            "wakeLimit": null,
            "wakesToday": 0,
            "state": self.state,
            "stateReason": self.state_reason,
            // When the row last changed state (stopped, paused, resumed): the
            // "· 3 h ago" on a stopped row.
            "stateAt": self.updated_at,
            "truncated": false,
            "resumable": self.resumable(),
        })
    }
}

/// Store a new row. A plain INSERT: an existing row (and its cursor) is never
/// replaced.
pub fn insert(c: &Connection, row: &WatchRow) -> rusqlite::Result<()> {
    c.execute(
        &format!("INSERT INTO mcp_watches ({COLS}) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19)"),
        params![
            row.id,
            row.user_id,
            row.connector_id,
            row.event,
            row.arguments.to_string(),
            row.session_id,
            row.bot_id,
            row.delivery,
            row.subscription_id,
            row.cursor,
            row.cursor_at,
            row.lease_until,
            row.state,
            row.state_reason,
            row.instruction,
            row.when_json,
            row.created_at,
            row.updated_at,
            row.digest_window_seconds
        ],
    )?;
    Ok(())
}

pub fn get(c: &Connection, id: &str) -> rusqlite::Result<Option<WatchRow>> {
    c.query_row(&format!("SELECT {COLS} FROM mcp_watches WHERE id = ?1"), params![id], read_row).optional()
}

pub fn with_state(c: &Connection, state: &str) -> rusqlite::Result<Vec<WatchRow>> {
    let mut stmt = c.prepare(&format!("SELECT {COLS} FROM mcp_watches WHERE state = ?1 ORDER BY created_at, id"))?;
    let rows = stmt.query_map(params![state], read_row)?.collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

/// A user's watches that are not running but can be resumed (lapsed or paused).
pub fn resumable_for(c: &Connection, user_id: &str, session_id: Option<&str>) -> rusqlite::Result<Vec<WatchRow>> {
    let mut stmt = c.prepare(&format!("SELECT {COLS} FROM mcp_watches WHERE user_id = ?1 AND state IN ('lapsed', 'paused') AND (?2 IS NULL OR session_id = ?2) ORDER BY created_at, id"))?;
    let rows = stmt.query_map(params![user_id, session_id], read_row)?.collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

/// Store the cursor a poll batch returned. Never called with a null cursor,
/// so a stored cursor is only ever replaced by a newer one.
pub fn set_cursor(c: &Connection, id: &str, cursor: &str) -> rusqlite::Result<()> {
    let at = now();
    c.execute("UPDATE mcp_watches SET cursor = ?2, cursor_at = ?3, updated_at = ?3 WHERE id = ?1", params![id, cursor, at])?;
    Ok(())
}

/// The subscription a webhook watch now owns (a resume that made a new one).
pub fn set_subscription(c: &Connection, id: &str, subscription_id: Option<&str>) -> rusqlite::Result<()> {
    c.execute("UPDATE mcp_watches SET subscription_id = ?2, updated_at = ?3 WHERE id = ?1", params![id, subscription_id, now()])?;
    Ok(())
}

pub fn set_lease(c: &Connection, id: &str, lease_until: DateTime<Utc>) -> rusqlite::Result<()> {
    c.execute("UPDATE mcp_watches SET lease_until = ?2, updated_at = ?3 WHERE id = ?1", params![id, stamp(lease_until), now()])?;
    Ok(())
}

pub fn set_state(c: &Connection, id: &str, state: &str, reason: Option<&str>) -> rusqlite::Result<()> {
    c.execute("UPDATE mcp_watches SET state = ?2, state_reason = ?3, updated_at = ?4 WHERE id = ?1", params![id, state, reason, now()])?;
    Ok(())
}

/// `lapsed` (lease_expired), only if the row is still `active` and its lease
/// really is past at `at`: a resume that renewed the lease first wins.
pub fn lapse_if_expired(c: &Connection, id: &str, at: DateTime<Utc>) -> rusqlite::Result<()> {
    c.execute(
        "UPDATE mcp_watches SET state = 'lapsed', state_reason = ?2, updated_at = ?3 WHERE id = ?1 AND state = 'active' AND lease_until <= ?3",
        params![id, LEASE_EXPIRED, stamp(at)],
    )?;
    Ok(())
}

/// The start pass (C4): every `active` row with a valid lease at `at` is
/// returned, to be resumed from its cursor; every other `active` row becomes
/// `lapsed` (lease_expired). Paused, lapsed and ended rows are left as they are.
pub fn start_pass(c: &Connection, at: DateTime<Utc>) -> rusqlite::Result<Vec<WatchRow>> {
    let mut resume = Vec::new();
    for row in with_state(c, ACTIVE)? {
        if row.lease_valid(at) {
            resume.push(row);
        } else {
            set_state(c, &row.id, LAPSED, Some(LEASE_EXPIRED))?;
        }
    }
    Ok(resume)
}

/// Every `active` row becomes `lapsed` with `reason` (a runtime that may not
/// run watches, P16).
pub fn lapse_all_active(c: &Connection, reason: &str) -> rusqlite::Result<usize> {
    c.execute("UPDATE mcp_watches SET state = 'lapsed', state_reason = ?1, updated_at = ?2 WHERE state = 'active'", params![reason, now()])
}

/// Back to `active` with a fresh lease (the resume route).
pub fn reactivate(c: &Connection, id: &str, lease_until: DateTime<Utc>) -> rusqlite::Result<()> {
    c.execute("UPDATE mcp_watches SET state = 'active', state_reason = NULL, lease_until = ?2, updated_at = ?3 WHERE id = ?1", params![id, stamp(lease_until), now()])?;
    Ok(())
}

/// Run a store write off the async runtime; failures are logged, never fatal
/// (the in-memory watch keeps running).
pub fn spawn_write(db: &DbHandle, what: &'static str, f: impl FnOnce(&Connection) -> rusqlite::Result<()> + Send + 'static) {
    let db = db.clone();
    let job = move || {
        if let Err(e) = db.connect().and_then(|c| f(&c)) {
            tracing::warn!(error = %e, "mcp watch store: {what} failed");
        }
    };
    match tokio::runtime::Handle::try_current() {
        Ok(h) => {
            h.spawn_blocking(job);
        }
        Err(_) => job(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(id: &str) -> WatchRow {
        WatchRow::new(id, "u", "conn", "ev", &json!({ "a": 1 }), "s", Some("bot"), "poll", None, Utc::now() + chrono::Duration::hours(2))
    }

    #[test]
    fn when_and_digest_window_are_stored_on_the_row() {
        let db = DbHandle::new_memory().unwrap();
        let c = db.connect().unwrap();
        let mut r = row("w-c8");
        r.when_json = Some(r#"[{"path":"a","op":"exists"}]"#.into());
        r.digest_window_seconds = 900;
        insert(&c, &r).unwrap();
        let got = get(&c, "w-c8").unwrap().unwrap();
        assert_eq!((got.when_json.as_deref(), got.digest_window_seconds), (Some(r#"[{"path":"a","op":"exists"}]"#), 900));
        insert(&c, &row("w-plain")).unwrap();
        assert_eq!(get(&c, "w-plain").unwrap().unwrap().digest_window_seconds, 0);
    }

    #[test]
    fn a_row_round_trips_and_keeps_no_cursor_until_one_is_set() {
        let db = DbHandle::new_memory().unwrap();
        let c = db.connect().unwrap();
        insert(&c, &row("w1")).unwrap();
        let got = get(&c, "w1").unwrap().unwrap();
        assert_eq!(got.arguments, json!({ "a": 1 }));
        assert_eq!((got.cursor.as_deref(), got.state.as_str()), (None, ACTIVE));
        assert_eq!(got.resume_max_age_ms(Utc::now()), None, "no cursor = no maxAgeMs");
        set_cursor(&c, "w1", "c1").unwrap();
        let got = get(&c, "w1").unwrap().unwrap();
        assert_eq!(got.cursor.as_deref(), Some("c1"));
        assert!(got.resume_max_age_ms(Utc::now()).unwrap() < 60_000);
    }

    #[test]
    fn a_lease_past_its_time_gives_lapsed() {
        let db = DbHandle::new_memory().unwrap();
        let c = db.connect().unwrap();
        let mut old = row("w-old");
        old.lease_until = stamp(Utc::now() - chrono::Duration::minutes(1));
        insert(&c, &old).unwrap();
        insert(&c, &row("w-live")).unwrap();
        let mut ended = row("w-ended");
        ended.state = ENDED.into();
        insert(&c, &ended).unwrap();

        let resume = start_pass(&c, Utc::now()).unwrap();
        assert_eq!(resume.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(), vec!["w-live"], "only the valid lease resumes");
        let old = get(&c, "w-old").unwrap().unwrap();
        assert_eq!((old.state.as_str(), old.state_reason.as_deref()), (LAPSED, Some(LEASE_EXPIRED)));
        assert!(old.view()["resumable"].as_bool().unwrap());
        assert_eq!(old.view()["stateAt"].as_str(), Some(old.updated_at.as_str()), "a stopped row says when it stopped");
        assert_eq!(old.view()["state"], "lapsed");
        assert_eq!(get(&c, "w-ended").unwrap().unwrap().state, ENDED, "an ended row stays ended");

        // The poll loop's own lapse write does not undo a resume that renewed the lease.
        reactivate(&c, "w-old", Utc::now() + chrono::Duration::hours(2)).unwrap();
        lapse_if_expired(&c, "w-old", Utc::now()).unwrap();
        assert_eq!(get(&c, "w-old").unwrap().unwrap().state, ACTIVE);
    }

    #[test]
    fn a_stored_cursor_is_never_replaced_by_a_null_one() {
        let db = DbHandle::new_memory().unwrap();
        let c = db.connect().unwrap();
        insert(&c, &row("w3")).unwrap();
        set_cursor(&c, "w3", "c1").unwrap();
        // Writing the row again (cursor None) is refused, not a reset.
        assert!(insert(&c, &row("w3")).is_err());
        assert_eq!(get(&c, "w3").unwrap().unwrap().cursor.as_deref(), Some("c1"));
    }

    #[test]
    fn resume_age_is_capped_at_a_day() {
        let mut r = row("w2");
        r.cursor = Some("c".into());
        r.cursor_at = Some(stamp(Utc::now() - chrono::Duration::days(3)));
        assert_eq!(r.resume_max_age_ms(Utc::now()), Some(MAX_RESUME_AGE_MS));
    }
}
