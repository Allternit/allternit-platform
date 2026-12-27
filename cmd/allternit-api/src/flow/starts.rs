//! Automatic starts (contract section 2.2): times and events.
//!
//! Nothing here needs the engine. A start is a queued run in the store, made with a key that
//! belongs to the moment or the event itself, so the same time or event never starts two runs,
//! not after a crash and not from two callers at once. The engine's next look picks the run up.
//! Only tasks that are on, and whose `runsOn` is this computer, start here; while all bots are
//! paused, times and events pass by, as they do for routines.
//!
//! What an event says is untrusted. It goes into the run as `start.data`, which only `{{start.*}}`
//! reads and `refs.rs` marks as data in everything a model sees.

use super::engine::Engine;
use super::store::{self, NewRun, Result, RunRow};
use super::types::{self, Start};
use crate::db::DbHandle;
use crate::netops::alerts;
use crate::routine_local_scheduler::{next_run, MIN_GRACE_SECS, ONE_SHOT_LATE_LIMIT_SECS};
use chrono::{DateTime, Duration, Utc};
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};
use std::panic::AssertUnwindSafe;

const TICK: std::time::Duration = std::time::Duration::from_secs(5);
/// An event bigger than this goes in without its content.
const MAX_DATA: usize = 256 * 1024;
const MAX_TEXT: usize = 8000;
const LEDGER_BATCH: i64 = 200;
const CURSOR: &str = "starts.ledger";
/// Before the task and the key of a webhook's event that started it. Old runs are cleared away;
/// a copy of a signed delivery stays good for ever, so the mark stays too.
const SEEN: &str = "starts.seen";
/// Except for a message that nothing tells from a copy of it: the same words may well be meant
/// again, so its mark counts this long.
const SAME_MESSAGE_HOURS: i64 = 24;
/// The ledger row of a failed run, for tasks that start on `task.failed`. It stays local.
const RUN_FAILED: &str = "automation.run.failed";

// Notices about a task, in the same list as those about routines.
pub(super) const FAILED: &str = "automation_failed";
pub(super) const MOVED: &str = "automation_moved";
const MISSED: &str = "automation_missed";
const NOT_STARTED: &str = "automation_not_started";

/// This computer's id in the account; `None` until it is paired. Tasks without a computer run
/// here only while it is not.
pub fn here() -> Option<String> {
    super::routes::this_computer()
}

/// Look for due times and new events every few seconds. Call once, at boot, after the engine.
pub fn spawn(engine: Engine) {
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(TICK).await;
            let once = || {
                let here = here();
                let done = look(engine.db(), here.as_deref(), Utc::now());
                if let Err(e) = done {
                    tracing::warn!(code = e.code, "could not look for automation starts");
                }
            };
            if std::panic::catch_unwind(AssertUnwindSafe(once)).is_err() {
                tracing::error!("looking for automation starts panicked");
            }
        }
    });
}

/// One look. Returns the ids of the runs it started.
pub fn look(db: &DbHandle, here: Option<&str>, now: DateTime<Utc>) -> Result<Vec<String>> {
    // Trouble in one of them must not hold up the next.
    let armed = arm(db, here, now);
    let due = fire_due(db, here, now);
    let heard = read_ledger(db, here);
    armed?;
    let mut started = due?;
    started.extend(heard?);
    Ok(started)
}

// ─── Times ─────────────────────────────────────────────────────────────────

/// Work out the next time of every task that has none yet: new, changed, or just turned on. It
/// counts from the save or the last time dealt with, whichever is later, so a task made on the
/// phone while this computer was off still gets the time it missed, once.
pub fn arm(db: &DbHandle, here: Option<&str>, now: DateTime<Utc>) -> Result<()> {
    let conn = db.connect()?;
    let rows = {
        let mut query = conn.prepare(
            "SELECT id, owner, version, definition, updated_at, last_slot_at FROM flow_definitions
             WHERE enabled AND deleted_at IS NULL AND next_run_at IS NULL AND runs_on IS ?1
               AND json_extract(definition, '$.start.kind') = 'time'",
        )?;
        let rows = query
            .query_map([here], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, i64>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, String>(4)?,
                    r.get::<_, Option<String>>(5)?,
                ))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        rows
    };
    for (id, owner, version, definition, saved, last) in rows {
        alone(&id, || {
            let Some(times) = times(&definition) else {
                return Ok(());
            };
            let last = last.as_deref().and_then(store::read_stamp);
            // A clock that was set back must not bring old times round again; one that ran ahead
            // when the task was saved must not hold it up.
            let saved = store::read_stamp(&saved).unwrap_or(now).min(now);
            let after = last.map_or(saved, |t| t.max(saved));
            let next = match times.kind.as_str() {
                "once" => store::read_stamp(&times.expression).filter(|at| *at > after),
                kind => next_run(
                    kind,
                    &times.expression,
                    after,
                    false,
                    Some(times.timezone.as_str()),
                ),
            };
            if let Some(next) = next {
                conn.execute(
                    "UPDATE flow_definitions SET next_run_at = ?4
                     WHERE id = ?1 AND owner = ?2 AND version = ?3 AND next_run_at IS NULL
                       AND deleted_at IS NULL",
                    params![id, owner, version, store::stamp(next)],
                )?;
            }
            Ok(())
        });
    }
    Ok(())
}

/// Look at one timed task. Whatever goes wrong with it, the others still get their turn.
fn alone(id: &str, look: impl FnOnce() -> Result<()>) {
    match std::panic::catch_unwind(AssertUnwindSafe(look)) {
        Ok(Ok(())) => {}
        Ok(Err(e)) => {
            tracing::warn!(automation = %id, code = e.code, "could not look at a timed task")
        }
        Err(_) => tracing::error!(automation = %id, "looking at a timed task panicked"),
    }
}

fn times(definition: &str) -> Option<types::Schedule> {
    let value: Value = serde_json::from_str(definition).ok()?;
    match types::parse(&value).ok()?.start {
        Start::Time(times) => Some(times),
        _ => None,
    }
}

/// Start the timed tasks whose time has come. After a sleep one run stands for all the times that
/// passed; a one-time task more than 12 hours late does not run. Both rules, and the notice, are
/// those of routines.
pub fn fire_due(db: &DbHandle, here: Option<&str>, now: DateTime<Utc>) -> Result<Vec<String>> {
    let conn = db.connect()?;
    let due = {
        let mut query = conn.prepare(
            "SELECT id, owner, definition, next_run_at FROM flow_definitions
             WHERE enabled AND deleted_at IS NULL AND runs_on IS ?1 AND next_run_at <= ?2
             ORDER BY next_run_at",
        )?;
        let rows = query
            .query_map(params![here, store::stamp(now)], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                ))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        rows
    };
    let mut started = Vec::new();
    for (id, owner, definition, slot) in due {
        alone(&id, || {
            let times = times(&definition);
            let next = times.as_ref().and_then(|t| {
                next_run(
                    &t.kind,
                    &t.expression,
                    now,
                    false,
                    Some(t.timezone.as_str()),
                )
            });
            if let (Some(times), Some(at)) = (&times, store::read_stamp(&slot)) {
                let late = now - at;
                let name = name_in(&definition);
                if crate::bots_pause::is_paused(&conn, &owner) {
                    tracing::info!(automation = %id, "a time passed while all bots are paused");
                } else if times.kind == "once" && late > Duration::seconds(ONE_SHOT_LATE_LIMIT_SECS)
                {
                    let line = format!("\"{name}\" didn't run: it was due more than 12 hours ago, while this computer was off or asleep.");
                    notice(&conn, &owner, MISSED, &id, "warn", &line);
                } else {
                    let run = NewRun {
                        owner: owner.clone(),
                        automation_id: id.clone(),
                        start: json!({ "kind": "time", "data": { "scheduledAt": slot } }),
                        inputs: Map::new(),
                        idempotency_key: format!("time:{slot}"),
                        test: false,
                    };
                    match store::create_run(db, &run) {
                        Ok((run_id, new)) => {
                            if new {
                                started.push(run_id);
                            }
                            let gap = next_run(
                                &times.kind,
                                &times.expression,
                                at,
                                false,
                                Some(times.timezone.as_str()),
                            )
                            .map_or(0, |t| (t - at).num_seconds());
                            if late > Duration::seconds(MIN_GRACE_SECS.max(gap / 10)) {
                                let line = format!("\"{name}\" ran late: this computer was off or asleep when it was due.");
                                notice(&conn, &owner, MISSED, &id, "warn", &line);
                            } else {
                                alerts::resolve_source(&conn, &owner, MISSED, &id, "fixed");
                            }
                            alerts::resolve_source(&conn, &owner, NOT_STARTED, &id, "fixed");
                        }
                        // The time stays due and is tried again at the next look.
                        Err(e) if e.code == "internal" => return Ok(()),
                        Err(e) => not_started(&conn, &owner, &id, &name, &e.message),
                    }
                }
            }
            // Only now: a crash before this line meets the same key again.
            conn.execute(
                "UPDATE flow_definitions SET next_run_at = ?4, last_slot_at = ?3
                 WHERE id = ?1 AND owner = ?2 AND next_run_at = ?3",
                params![id, owner, slot, next.map(store::stamp)],
            )?;
            Ok(())
        });
    }
    Ok(started)
}

fn name_in(definition: &str) -> String {
    serde_json::from_str::<Value>(definition)
        .ok()
        .and_then(|d| d["name"].as_str().map(str::to_string))
        .unwrap_or_else(|| "A task".into())
}

// ─── Events ────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Default)]
pub struct Happened {
    pub owner: String,
    /// `allternit`, `app`, `github` or `webhook`. An iPhone starts tasks through the run route.
    pub source: &'static str,
    /// Where exactly: the connector, the repository or the webhook trigger.
    pub from: String,
    /// Every name it answers to, most specific first.
    pub names: Vec<String>,
    /// The sender's id for this one event, the same when it is delivered again.
    pub event_id: String,
    /// For a sender without ids or a signature, whose event is known by its content for a few minutes: the id it
    /// had in the minutes before. A run under that id is a run of the same event.
    pub event_id_before: Option<String>,
    /// The sender signed neither an id nor a time, so the same content is the same event for
    /// [`SAME_MESSAGE_HOURS`] only.
    pub no_mark: bool,
    /// Untrusted; `{{start.*}}` reads it.
    pub data: Value,
    pub labels: Vec<String>,
    /// The whole event as an app start's `filter` sees it (`{data: …}`).
    pub payload: Value,
    /// The task a webhook trigger was made for.
    pub task: Option<String>,
}

#[derive(Debug, Default)]
pub struct Fired {
    /// Runs this delivery started.
    pub started: Vec<String>,
    /// Runs an earlier delivery of the same event had started.
    pub before: usize,
    /// Tasks that listen for it but could not start.
    pub refused: usize,
    /// All bots are paused: the event passed by.
    pub paused: bool,
}

/// Start every task that listens for this event. An error means that nothing is certain and the
/// same event should be delivered again; what did start then will not start twice.
pub fn fire_event(db: &DbHandle, here: Option<&str>, event: &Happened) -> Result<Fired> {
    let mut fired = Fired::default();
    let conn = db.connect()?;
    let listening = {
        let mut query = conn.prepare(
            "SELECT id, definition FROM flow_definitions
             WHERE owner = ?1 AND enabled AND deleted_at IS NULL AND runs_on IS ?2
               AND json_extract(definition, '$.start.source') = ?3
             ORDER BY id",
        )?;
        let rows = query
            .query_map(params![event.owner, here, event.source], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        rows
    };
    let listening: Vec<_> = listening
        .into_iter()
        .filter(|(id, definition)| listens(id, definition, event))
        .collect();
    if listening.is_empty() {
        return Ok(fired);
    }
    if crate::bots_pause::is_paused(&conn, &event.owner) {
        fired.paused = true;
        return Ok(fired);
    }
    let mut data = event.data.clone();
    if data.to_string().len() > MAX_DATA {
        data = json!({ "event": event.names.first(), "tooBig": true });
    }
    let key_of = |id: &str| {
        let whole = format!("{}\n{}\n{id}", event.source, event.from);
        format!("event:{}", hex::encode(Sha256::digest(whole.as_bytes())))
    };
    let key = key_of(&event.event_id);
    let before = event.event_id_before.as_deref().map(key_of);
    let from_a_webhook = matches!(event.source, "webhook" | "github");
    for (id, definition) in listening {
        let mark = format!("{SEEN}:{id}:{key}");
        let mut run_key = key.clone();
        if from_a_webhook {
            if let Some(at) = seen_at(&conn, &event.owner, &mark)? {
                let counts = !event.no_mark
                    || store::read_stamp(&at)
                        .is_none_or(|at| Utc::now() - at < Duration::hours(SAME_MESSAGE_HOURS));
                if counts {
                    fired.before += 1;
                    continue;
                }
                // Every copy that still finds this old mark makes the same key, so together, or
                // after a crash before the new mark, they start one run.
                run_key = format!("{key}:{at}");
            }
        }
        if let Some(before) = &before {
            let ran: bool = conn.query_row(
                "SELECT EXISTS (SELECT 1 FROM flow_runs
                                WHERE owner = ?1 AND automation_id = ?2 AND idempotency_key = ?3)",
                params![event.owner, id, before],
                |r| r.get(0),
            )?;
            if ran {
                fired.before += 1;
                continue;
            }
        }
        let run = NewRun {
            owner: event.owner.clone(),
            automation_id: id.clone(),
            start: json!({ "kind": "event", "source": event.source, "data": data }),
            inputs: Map::new(),
            idempotency_key: run_key,
            test: false,
        };
        match store::create_run(db, &run) {
            Ok((run_id, new)) => {
                if from_a_webhook {
                    keep_seen(&conn, &event.owner, &mark, &run_id)?;
                }
                if new {
                    alerts::resolve_source(&conn, &event.owner, NOT_STARTED, &id, "fixed");
                    fired.started.push(run_id);
                } else {
                    fired.before += 1;
                }
            }
            Err(e) if e.code == "internal" => return Err(e),
            Err(e) => {
                fired.refused += 1;
                // Turned off or deleted a moment ago is no problem to report.
                if !matches!(e.code, "task_off" | "not_found") {
                    not_started(&conn, &event.owner, &id, &name_in(&definition), &e.message);
                }
            }
        }
    }
    Ok(fired)
}

/// When the event of this mark last started its task.
fn seen_at(conn: &Connection, owner: &str, mark: &str) -> Result<Option<String>> {
    Ok(conn
        .query_row(
            "SELECT updated_at FROM flow_cache WHERE owner = ?1 AND key = ?2",
            params![owner, mark],
            |r| r.get(0),
        )
        .optional()?)
}

fn keep_seen(conn: &Connection, owner: &str, mark: &str, run_id: &str) -> Result<()> {
    conn.execute(
        "INSERT INTO flow_cache (owner, key, value, updated_at) VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT(owner, key) DO UPDATE SET value = excluded.value,
                                               updated_at = excluded.updated_at",
        params![owner, mark, run_id, store::stamp(Utc::now())],
    )?;
    Ok(())
}

fn listens(id: &str, definition: &str, event: &Happened) -> bool {
    let Ok(definition) = serde_json::from_str::<Value>(definition) else {
        return false;
    };
    let start = &definition["start"];
    let wanted = start["event"].as_str().unwrap_or("");
    let named = || event.names.iter().any(|n| n == wanted);
    match event.source {
        "allternit" => named(),
        "app" => {
            start["connectorId"] == event.from.as_str()
                && named()
                && (start["filter"].is_null()
                    || crate::mcp_wake::when_passes(
                        Some(&start["filter"].to_string()),
                        &event.payload,
                    ))
        }
        "github" => {
            let repo = start["repo"].as_str().unwrap_or("");
            let label = start["label"].as_str().map(str::trim).unwrap_or("");
            // `issues` stands for `issues.opened` and the rest.
            repo.eq_ignore_ascii_case(&event.from)
                && event.names.iter().any(|n| {
                    n.eq_ignore_ascii_case(wanted)
                        || n.split('.')
                            .next()
                            .is_some_and(|base| base.eq_ignore_ascii_case(wanted))
                })
                && (label.is_empty() || event.labels.iter().any(|l| l.eq_ignore_ascii_case(label)))
        }
        "webhook" => start["triggerId"] == event.from.as_str() || event.task.as_deref() == Some(id),
        _ => false,
    }
}

/// A signed GitHub delivery. `None`: it names no repository, so no task can listen for it.
pub fn github(
    owner: &str,
    names: &[String],
    payload: &Value,
    event_id: String,
) -> Option<Happened> {
    let repo = payload.pointer("/repository/full_name")?.as_str()?;
    let null = Value::Null;
    let about = ["pull_request", "issue", "release", "discussion"]
        .into_iter()
        .map(|key| &payload[key])
        .find(|about| about.is_object())
        .unwrap_or(&null);
    let label_names = |of: &Value| -> Vec<String> {
        of.as_array()
            .into_iter()
            .flatten()
            .filter_map(|l| l["name"].as_str())
            .map(str::to_string)
            .collect()
    };
    let mut labels = label_names(&about["labels"]);
    if let Some(label) = payload.pointer("/label/name").and_then(Value::as_str) {
        if !labels.iter().any(|l| l == label) {
            labels.push(label.to_string());
        }
    }
    let first = |of: [&Value; 3]| -> Value {
        of.into_iter()
            .find(|v| !v.is_null())
            .map(|v| match v.as_str() {
                Some(text) => json!(text.chars().take(MAX_TEXT).collect::<String>()),
                None => v.clone(),
            })
            .unwrap_or(Value::Null)
    };
    let none = &null;
    let data = json!({
        "event": names.first(),
        "repo": repo,
        "number": first([&about["number"], &payload["number"], none]),
        "title": first([&about["title"], &about["name"], none]),
        "body": first([&about["body"], none, none]),
        "url": first([&about["html_url"], &payload["compare"], none]),
        "author": first([&about["user"]["login"], &payload["sender"]["login"], none]),
        "comment": first([&payload["comment"]["body"], &payload["review"]["body"], none]),
        "branch": first([&about["head"]["ref"], &payload["ref"], none]),
        "labels": labels,
    });
    Some(Happened {
        owner: owner.into(),
        source: "github",
        from: repo.to_ascii_lowercase(),
        names: names.to_vec(),
        event_id,
        data,
        labels,
        ..Happened::default()
    })
}

/// A connector's event as `mcp_event_automations` receives it. Events this computer caused itself
/// start nothing, so a task can't wake itself up.
pub fn app(
    db: &DbHandle,
    owner: &str,
    connector: &str,
    event_id: &str,
    payload: &Value,
) -> Result<Fired> {
    if payload.pointer("/data/own") == Some(&json!(true)) {
        return Ok(Fired::default());
    }
    let mut data = match &payload["data"] {
        Value::Object(fields) => fields.clone(),
        Value::Null => Map::new(),
        other => Map::from_iter([("value".to_string(), other.clone())]),
    };
    let name = payload["name"].as_str().unwrap_or("");
    data.entry("event").or_insert(json!(name));
    let event = Happened {
        owner: owner.into(),
        source: "app",
        from: connector.into(),
        names: vec![name.into()],
        event_id: event_id.into(),
        data: Value::Object(data),
        payload: payload.clone(),
        ..Happened::default()
    };
    fire_event(db, here().as_deref(), &event)
}

/// The task a new webhook trigger is for: the owner's own, waiting for a webhook or for GitHub.
pub fn takes_webhook(db: &DbHandle, owner: &str, automation_id: &str) -> Result<bool> {
    let task = store::get(db, owner, automation_id)?;
    Ok(matches!(
        task.definition["start"]["source"].as_str(),
        Some("webhook" | "github")
    ))
}

/// Write the trigger's id into its task's start (contract 2.2: the server assigns it).
pub fn link_webhook(
    db: &DbHandle,
    owner: &str,
    automation_id: &str,
    trigger_id: &str,
) -> Result<()> {
    // Someone may save the task in the same moment.
    for _ in 0..3 {
        let mut definition = store::get(db, owner, automation_id)?.definition;
        if definition["start"]["source"] != "webhook" {
            return Ok(());
        }
        definition["start"]["triggerId"] = json!(trigger_id);
        match store::update(db, owner, automation_id, &definition) {
            Err(e) if e.code == "stale_version" => continue,
            other => return other.map(|_| ()),
        }
    }
    Err(super::errors::FlowError::new("stale_version"))
}

// ─── Allternit's own events, from the ledger ───────────────────────────────

/// The contract's name for a ledger row (`bot_events` or `runtime_user_events`).
fn own_event(kind: &str, payload: &Value) -> Option<&'static str> {
    Some(match kind {
        "call.ended" => "call.ended",
        "thread.needs_user" | "subscription.task.needs_user" => "bot.needs_you",
        "channel.message.received" if payload["own"] != true => "bot.message_received",
        "run.completed" | "routine.completed" => "bot.run_completed",
        "routine.failed" | RUN_FAILED => "task.failed",
        "computer.status.changed"
            if ["offline", "stopped", "asleep"]
                .iter()
                .any(|s| payload["status"] == *s || payload["state"] == *s) =>
        {
            "computer.offline"
        }
        "usage.threshold" => "spend.alert",
        "intention.due" => "reminder.due",
        _ => return None,
    })
}

struct LedgerRow {
    seq: i64,
    id: String,
    kind: String,
    payload: Value,
    at: String,
    thread: Option<String>,
    bot: Option<String>,
    session: Option<String>,
    private: bool,
}

/// Rows since the last look, per owner who has a task that listens. The place reached is stored
/// after the runs, so a crash reads some rows again and their keys stop a second run.
fn read_ledger(db: &DbHandle, here: Option<&str>) -> Result<Vec<String>> {
    let conn = db.connect()?;
    let owners = {
        let mut query = conn.prepare(
            "SELECT owner, MIN(updated_at) FROM flow_definitions
             WHERE enabled AND deleted_at IS NULL AND runs_on IS ?1
               AND json_extract(definition, '$.start.source') = 'allternit'
             GROUP BY owner",
        )?;
        let rows = query
            .query_map([here], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        rows
    };
    // Nobody listens any more: start from the newest row next time, not from an old place.
    let old: Vec<String> = {
        let mut query = conn.prepare("SELECT owner FROM flow_cache WHERE key = ?1")?;
        let rows = query
            .query_map([CURSOR], |r| r.get(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        rows
    };
    for owner in old
        .iter()
        .filter(|o| !owners.iter().any(|(own, _)| own == *o))
    {
        conn.execute(
            "DELETE FROM flow_cache WHERE owner = ?1 AND key = ?2",
            params![owner, CURSOR],
        )?;
    }
    let mut started = Vec::new();
    for (owner, since) in owners {
        let place: Option<String> = conn
            .query_row(
                "SELECT value FROM flow_cache WHERE owner = ?1 AND key = ?2",
                params![owner, CURSOR],
                |r| r.get(0),
            )
            .optional()?;
        let place = place
            .and_then(|v| serde_json::from_str::<Value>(&v).ok())
            .and_then(|p| Some((p["user"].as_i64()?, p["bot"].as_i64()?)));
        let first = place.is_none();
        let (mut user, mut bot) = match place {
            Some(place) => place,
            None => {
                let ends = ledger_ends(&conn, &owner)?;
                keep_place(&conn, &owner, ends)?;
                ends
            }
        };
        let before = (user, bot);
        for row in ledger_rows(&conn, &owner, user, bot)? {
            if row.bot.is_some() {
                bot = bot.max(row.seq);
            } else {
                user = user.max(row.seq);
            }
            let Some(name) = own_event(&row.kind, &row.payload) else {
                continue;
            };
            let at = store::read_stamp(&row.at);
            // Only the first look goes by the time of the save. After that the place says what is
            // new: an edit also moves that time, past events nobody has looked at yet.
            let old = first
                && at
                    .zip(store::read_stamp(&since))
                    .is_some_and(|(at, since)| at < since);
            if row.private || old || ours(&conn, &owner, name, &row, at)? {
                continue;
            }
            let mut data = match row.payload {
                Value::Object(fields) => fields,
                _ => Map::new(),
            };
            data.insert("event".into(), json!(name));
            data.insert("at".into(), json!(row.at));
            data.insert("botId".into(), json!(row.bot));
            data.insert("threadId".into(), json!(row.thread));
            let event = Happened {
                owner: owner.clone(),
                source: "allternit",
                names: vec![name.into()],
                event_id: row.id,
                data: Value::Object(data),
                ..Happened::default()
            };
            started.extend(fire_event(db, here, &event)?.started);
        }
        if before != (user, bot) {
            keep_place(&conn, &owner, (user, bot))?;
        }
    }
    Ok(started)
}

/// What a task's own work wrote must not start tasks in a circle: a bot step's session, and, for
/// events that a run itself can cause, whatever happened during a run that such an event started.
fn ours(
    conn: &Connection,
    owner: &str,
    name: &str,
    row: &LedgerRow,
    at: Option<DateTime<Utc>>,
) -> Result<bool> {
    if let Some(session) = &row.session {
        let step: bool = conn.query_row(
            "SELECT EXISTS (SELECT 1 FROM flow_steps WHERE session_id = ?1)",
            [session],
            |r| r.get(0),
        )?;
        if step {
            return Ok(true);
        }
    }
    if !matches!(name, "bot.run_completed" | "bot.needs_you") {
        return Ok(false);
    }
    let at = at.unwrap_or_else(Utc::now);
    Ok(conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM flow_runs
                        WHERE owner = ?1 AND json_extract(start, '$.source') = 'allternit'
                          AND created_at <= ?2 AND (ended_at IS NULL OR ended_at >= ?3))",
        params![
            owner,
            store::stamp(at),
            // The last turn may be written down just after its run ended.
            store::stamp(at - Duration::seconds(10))
        ],
        |r| r.get(0),
    )?)
}

fn ledger_ends(conn: &Connection, owner: &str) -> Result<(i64, i64)> {
    let user = conn.query_row(
        "SELECT COALESCE(MAX(seq), 0) FROM runtime_user_events WHERE user_id = ?1",
        [owner],
        |r| r.get(0),
    )?;
    let bot = conn.query_row(
        "SELECT COALESCE(MAX(e.rowid), 0) FROM bot_events e JOIN agents a ON a.id = e.bot_id
         WHERE a.user_id = ?1",
        [owner],
        |r| r.get(0),
    )?;
    Ok((user, bot))
}

fn keep_place(conn: &Connection, owner: &str, (user, bot): (i64, i64)) -> Result<()> {
    conn.execute(
        "INSERT INTO flow_cache (owner, key, value, updated_at) VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT(owner, key) DO UPDATE SET value = excluded.value,
                                               updated_at = excluded.updated_at",
        params![
            owner,
            CURSOR,
            json!({ "user": user, "bot": bot }).to_string(),
            store::stamp(Utc::now())
        ],
    )?;
    Ok(())
}

fn ledger_rows(conn: &Connection, owner: &str, user: i64, bot: i64) -> Result<Vec<LedgerRow>> {
    let mut out = Vec::new();
    for (sql, after) in [
        (
            "SELECT seq, id, event_type, payload, occurred_at, thread_id, NULL, NULL, 0
             FROM runtime_user_events WHERE user_id = ?1 AND seq > ?2 ORDER BY seq LIMIT ?3",
            user,
        ),
        (
            "SELECT e.rowid, e.id, e.event_type, e.payload, e.occurred_at, e.thread_id, e.bot_id,
                    e.session_id, COALESCE(t.incognito, 0)
             FROM bot_events e JOIN agents a ON a.id = e.bot_id
             LEFT JOIN bot_threads t ON t.id = e.thread_id
             WHERE a.user_id = ?1 AND e.rowid > ?2 ORDER BY e.rowid LIMIT ?3",
            bot,
        ),
    ] {
        let mut query = conn.prepare(sql)?;
        let rows = query.query_map(params![owner, after, LEDGER_BATCH], |r| {
            let payload: String = r.get(3)?;
            Ok(LedgerRow {
                seq: r.get(0)?,
                id: r.get(1)?,
                kind: r.get(2)?,
                payload: serde_json::from_str(&payload).unwrap_or(Value::Null),
                at: r.get(4)?,
                thread: r.get(5)?,
                bot: r.get(6)?,
                session: r.get(7)?,
                private: r.get::<_, i64>(8)? != 0,
            })
        })?;
        for row in rows {
            out.push(row?);
        }
    }
    Ok(out)
}

/// A run failed: tasks that start on `task.failed` hear of it. A run that an Allternit event
/// started says nothing, or two such tasks could start each other for ever.
pub(super) fn record_failed(conn: &Connection, run: &RunRow) -> Result<()> {
    if run.start["source"] == "allternit" {
        return Ok(());
    }
    crate::runtime_events::record_user_event(
        conn,
        &run.owner,
        RUN_FAILED,
        None,
        &json!({
            "runId": run.id,
            "automationId": run.automation_id,
            "name": run.definition["name"],
            "code": run.error.as_ref().map(|e| e["code"].clone()),
        }),
        Some(&format!("flow:run.failed:{}", run.id)),
    )?;
    Ok(())
}

// ─── Telling the person ────────────────────────────────────────────────────

/// One open notice per task and kind; saying it again only updates it.
pub(super) fn notice(
    conn: &Connection,
    owner: &str,
    kind: &str,
    automation_id: &str,
    severity: &str,
    line: &str,
) {
    alerts::open(
        conn,
        &alerts::Item {
            owner: owner.into(),
            kind: kind.into(),
            severity: severity.into(),
            source: "automation".into(),
            source_id: automation_id.into(),
            summary: line.into(),
            detail: json!({ "automationId": automation_id }),
            ..Default::default()
        },
    );
}

fn not_started(conn: &Connection, owner: &str, id: &str, name: &str, why: &str) {
    let line = format!("\"{name}\" didn't start: {why}");
    notice(conn, owner, NOT_STARTED, id, "warn", &line);
}

/// The person saved the task turned on: what was wrong with it is behind them.
pub(super) fn good_again(conn: &Connection, owner: &str, id: &str) {
    for kind in [FAILED, NOT_STARTED, MOVED] {
        alerts::resolve_source(conn, owner, kind, id, "fixed");
    }
}
