//! What automation tasks keep in SQLite (contract sections 3, 4 and 12).
//!
//! Every query is scoped to an owner; someone else's id is `not_found`. A run changes only inside
//! [`with_run`]: one IMMEDIATE transaction that loads the run, lets the caller edit the copy, and
//! writes back what changed with `WHERE state = <old> AND tries = <old>`. Events go out after the
//! commit. Nothing here awaits, so a connection never crosses an await point.

use super::errors::FlowError;
use super::types::{self, Definition, DraftStep};
use super::{events, validate};
use crate::db::DbHandle;
use chrono::{DateTime, SecondsFormat, TimeZone, Utc};
use rusqlite::types::{FromSql, FromSqlError, FromSqlResult, ToSql, ToSqlOutput, ValueRef};
use rusqlite::{params, Connection, OptionalExtension, Row, Transaction, TransactionBehavior};
use serde_json::{json, Map, Value};

pub type Result<T> = std::result::Result<T, FlowError>;

pub const KEEP_RUNS: i64 = 200;
const FAILURES_TO_TURN_OFF: i64 = 3;

macro_rules! states {
    ($(#[$doc:meta])* $name:ident { $($var:ident = $text:literal),+ $(,)? }) => {
        $(#[$doc])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub enum $name { $($var),+ }

        impl $name {
            pub fn as_str(self) -> &'static str {
                match self { $(Self::$var => $text),+ }
            }

            pub fn read(text: &str) -> Option<Self> {
                match text { $($text => Some(Self::$var),)+ _ => None }
            }
        }

        impl FromSql for $name {
            fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
                Self::read(value.as_str()?).ok_or(FromSqlError::InvalidType)
            }
        }

        impl ToSql for $name {
            fn to_sql(&self) -> rusqlite::Result<ToSqlOutput<'_>> {
                Ok(ToSqlOutput::from(self.as_str()))
            }
        }
    };
}

states!(
    /// Contract 4.1. The last four are final.
    RunState {
        Queued = "queued",
        Running = "running",
        Waiting = "waiting",
        NeedsYou = "needs_you",
        Done = "done",
        Failed = "failed",
        OutOfTries = "out_of_tries",
        Stopped = "stopped",
    }
);

states!(
    /// Contract 4.2.
    StepState {
        Pending = "pending",
        Running = "running",
        Waiting = "waiting",
        NeedsYou = "needs_you",
        Done = "done",
        Failed = "failed",
        Skipped = "skipped",
        Stopped = "stopped",
        ResultUnknown = "result_unknown",
    }
);

impl RunState {
    pub fn is_final(self) -> bool {
        matches!(
            self,
            Self::Done | Self::Failed | Self::OutOfTries | Self::Stopped
        )
    }
}

/// The one time format in these tables, so text order is time order.
pub fn stamp(at: DateTime<Utc>) -> String {
    at.to_rfc3339_opts(SecondsFormat::Millis, true)
}

pub fn read_stamp(text: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(text)
        .ok()
        .map(|t| t.with_timezone(&Utc))
}

pub fn new_id(prefix: &str) -> String {
    format!("{prefix}_{}", uuid::Uuid::new_v4().simple())
}

pub(super) fn begin(conn: &mut Connection) -> rusqlite::Result<Transaction<'_>> {
    conn.transaction_with_behavior(TransactionBehavior::Immediate)
}

fn json_in(text: Option<String>) -> Option<Value> {
    text.and_then(|t| serde_json::from_str(&t).ok())
}

fn json_out(value: &Option<Value>) -> Option<String> {
    value.as_ref().map(Value::to_string)
}

fn object(value: &Value) -> Result<Map<String, Value>> {
    value
        .as_object()
        .cloned()
        .ok_or_else(|| FlowError::new("usage"))
}

// ─── Definitions ───────────────────────────────────────────────────────────

#[derive(Debug, Clone)]
pub struct Stored {
    /// As saved, with the server's `id`, `version` and `migratedFrom`.
    pub definition: Value,
    pub version: i64,
    pub enabled: bool,
    /// `failures` when three failed runs in a row turned it off.
    pub paused_reason: Option<String>,
    pub next_run_at: Option<String>,
    pub updated_at: String,
}

const STORED: &str = "definition, version, enabled, paused_reason, next_run_at, updated_at";

fn stored(row: &Row<'_>) -> rusqlite::Result<Stored> {
    Ok(Stored {
        definition: json_in(row.get(0)?).unwrap_or(Value::Null),
        version: row.get(1)?,
        enabled: row.get(2)?,
        paused_reason: row.get(3)?,
        next_run_at: row.get(4)?,
        updated_at: row.get(5)?,
    })
}

pub fn get_in(conn: &Connection, owner: &str, id: &str) -> Result<Stored> {
    conn.query_row(
        &format!(
            "SELECT {STORED} FROM flow_definitions
             WHERE id = ?1 AND owner = ?2 AND deleted_at IS NULL"
        ),
        params![id, owner],
        stored,
    )
    .optional()?
    .ok_or_else(|| FlowError::new("not_found"))
}

pub fn get(db: &DbHandle, owner: &str, id: &str) -> Result<Stored> {
    get_in(&db.connect()?, owner, id)
}

pub fn list(db: &DbHandle, owner: &str) -> Result<Vec<Stored>> {
    let conn = db.connect()?;
    let mut query = conn.prepare(&format!(
        "SELECT {STORED} FROM flow_definitions
         WHERE owner = ?1 AND deleted_at IS NULL ORDER BY updated_at DESC, id"
    ))?;
    let rows = query
        .query_map([owner], stored)?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

/// Save a new definition inside the caller's transaction. The server sets `id`, `version` and
/// `migratedFrom`; whatever the client sent for them is replaced. The caller emits
/// `automation.changed` after its commit (see [`changed`]).
pub fn create_in(
    conn: &Connection,
    owner: &str,
    definition: &Value,
    migrated_from: Option<&str>,
) -> Result<Value> {
    let mut fields = object(definition)?;
    let id = new_id("atm");
    fields.insert("id".into(), json!(id));
    fields.insert("version".into(), json!(1));
    fields.insert("migratedFrom".into(), json!(migrated_from));
    let value = Value::Object(fields);
    let def = validate::check(&value)?;
    conn.execute(
        "INSERT INTO flow_definitions (id, owner, version, definition, enabled, runs_on, updated_at)
         VALUES (?1, ?2, 1, ?3, ?4, ?5, ?6)",
        params![
            id,
            owner,
            value.to_string(),
            def.enabled,
            def.runs_on,
            stamp(Utc::now())
        ],
    )?;
    Ok(value)
}

pub fn create(db: &DbHandle, owner: &str, definition: &Value) -> Result<Value> {
    let mut conn = db.connect()?;
    let tx = begin(&mut conn)?;
    let saved = create_in(&tx, owner, definition, None)?;
    tx.commit()?;
    changed(owner, &saved, false);
    Ok(saved)
}

pub fn changed(owner: &str, definition: &Value, deleted: bool) {
    events::emit(
        owner,
        events::AUTOMATION_CHANGED,
        json!({ "id": definition["id"], "version": definition["version"], "deleted": deleted }),
    );
}

pub fn stale(current: &Stored) -> FlowError {
    FlowError::new("stale_version").details(json!({ "current": current.definition }))
}

/// Replace a definition. The `version` in it must be the stored one. Turning it on again clears
/// the failure count. `next_run_at` stays when the start did not change, so an edit never loses a
/// time that has just come; otherwise it is cleared and `starts::arm` fills it in.
pub fn update(db: &DbHandle, owner: &str, id: &str, definition: &Value) -> Result<Value> {
    let mut fields = object(definition)?;
    let sent = fields
        .get("version")
        .and_then(Value::as_i64)
        .ok_or_else(|| FlowError::new("usage"))?;
    let mut conn = db.connect()?;
    let tx = begin(&mut conn)?;
    let current = get_in(&tx, owner, id)?;
    if current.version != sent {
        return Err(stale(&current));
    }
    fields.insert("id".into(), json!(id));
    fields.insert("version".into(), json!(sent + 1));
    fields.insert(
        "migratedFrom".into(),
        current.definition["migratedFrom"].clone(),
    );
    let value = Value::Object(fields);
    let def = validate::check(&value)?;
    let rows = tx.execute(
        "UPDATE flow_definitions
         SET version = version + 1, definition = ?4, runs_on = ?6,
             next_run_at = CASE WHEN ?8 THEN next_run_at END,
             consecutive_failures = CASE WHEN ?5 AND NOT enabled THEN 0 ELSE consecutive_failures END,
             paused_reason = CASE WHEN ?5 THEN NULL ELSE paused_reason END,
             enabled = ?5, updated_at = ?7
         WHERE id = ?1 AND owner = ?2 AND version = ?3 AND deleted_at IS NULL",
        params![
            id,
            owner,
            sent,
            value.to_string(),
            def.enabled,
            def.runs_on,
            stamp(Utc::now()),
            same_times(&current, &value)
        ],
    )?;
    if rows != 1 {
        return Err(stale(&current));
    }
    if def.enabled {
        super::starts::good_again(&tx, owner, id);
    }
    tx.commit()?;
    changed(owner, &value, false);
    Ok(value)
}

/// Whether an edit leaves the times this computer starts the task at as they were.
pub(super) fn same_times(current: &Stored, new: &Value) -> bool {
    current.enabled
        && new["enabled"] == true
        && current.definition["start"] == new["start"]
        && current.definition["runsOn"] == new["runsOn"]
}

/// Delete a definition and cancel what its active runs have not sent. Returns the runs that were
/// asking for a yes on those: nothing can answer them any more, so the engine stops them.
pub fn delete(db: &DbHandle, owner: &str, id: &str, version: i64) -> Result<Vec<String>> {
    let mut conn = db.connect()?;
    let tx = begin(&mut conn)?;
    let current = get_in(&tx, owner, id)?;
    if current.version != version {
        return Err(stale(&current));
    }
    let now = stamp(Utc::now());
    let rows = tx.execute(
        "UPDATE flow_definitions SET deleted_at = ?4, updated_at = ?4, next_run_at = NULL
         WHERE id = ?1 AND owner = ?2 AND version = ?3 AND deleted_at IS NULL",
        params![id, owner, version, now],
    )?;
    if rows != 1 {
        return Err(stale(&current));
    }
    let asking = {
        let mut query = tx.prepare(
            "SELECT id FROM flow_runs r
             WHERE owner = ?1 AND automation_id = ?2
               AND state IN ('queued', 'running', 'waiting', 'needs_you')
               AND (EXISTS (SELECT 1 FROM flow_approvals a
                            WHERE a.run_id = r.id AND a.state = 'pending')
                    OR EXISTS (SELECT 1 FROM flow_effects e
                               WHERE e.run_id = r.id AND e.state IN ('frozen', 'approved')))",
        )?;
        let rows = query
            .query_map(params![owner, id], |r| r.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        rows
    };
    let mut news = Vec::new();
    for run in &asking {
        let open = open_approvals(&tx, run)?;
        cancel_unsent(&tx, run, None, "cancelled")?;
        news.extend(record_resolved(&tx, owner, run, &open)?);
    }
    tx.commit()?;
    changed(owner, &current.definition, true);
    for (name, data) in news {
        events::emit(owner, name, data);
    }
    Ok(asking)
}

// ─── Runs and steps ────────────────────────────────────────────────────────

#[derive(Debug, Clone, PartialEq)]
pub struct RunRow {
    pub id: String,
    pub owner: String,
    pub automation_id: String,
    pub definition_version: i64,
    /// The full copy this run follows.
    pub definition: Value,
    pub state: RunState,
    pub test: bool,
    /// `{kind, source?, data?}`
    pub start: Value,
    pub inputs: Map<String, Value>,
    pub needs_you: Option<Value>,
    pub waiting: Option<Value>,
    pub error: Option<Value>,
    pub created_at: String,
    pub started_at: Option<String>,
    pub ended_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct StepRow {
    pub step_id: String,
    pub state: StepState,
    pub tries: i64,
    pub result: Option<Value>,
    pub error: Option<Value>,
    /// `{reason, message, approvalId?, until?, partial?}` while it waits or needs the person, and
    /// `last: true` while a `wait` looks one last time after its time was up.
    pub detail: Option<Value>,
    pub wake_at: Option<String>,
    pub session_id: Option<String>,
    pub note: Option<String>,
    /// When the current try began; a step that waits for a free computer has none.
    pub started_at: Option<String>,
    pub ended_at: Option<String>,
}

/// A run as [`with_run`] hands it out. `steps` is in the definition's order.
#[derive(Debug, Clone)]
pub struct Work {
    pub run: RunRow,
    pub def: Definition,
    pub steps: Vec<StepRow>,
    /// Set by [`count_result`] when this run turned its automation off.
    turned_off: Option<Value>,
}

impl Work {
    pub fn index(&self, step_id: &str) -> Result<usize> {
        self.steps
            .iter()
            .position(|s| s.step_id == step_id)
            .ok_or_else(|| FlowError::new("not_found"))
    }
}

const RUN: &str = "id, owner, automation_id, definition_version, definition, state, test, start,
                   inputs, needs_you, waiting, error, created_at, started_at, ended_at";

fn run_row(row: &Row<'_>) -> rusqlite::Result<RunRow> {
    Ok(RunRow {
        id: row.get(0)?,
        owner: row.get(1)?,
        automation_id: row.get(2)?,
        definition_version: row.get(3)?,
        definition: json_in(row.get(4)?).unwrap_or(Value::Null),
        state: row.get(5)?,
        test: row.get(6)?,
        start: json_in(row.get(7)?).unwrap_or(Value::Null),
        inputs: match json_in(row.get(8)?) {
            Some(Value::Object(map)) => map,
            _ => Map::new(),
        },
        needs_you: json_in(row.get(9)?),
        waiting: json_in(row.get(10)?),
        error: json_in(row.get(11)?),
        created_at: row.get(12)?,
        started_at: row.get(13)?,
        ended_at: row.get(14)?,
    })
}

fn step_row(row: &Row<'_>) -> rusqlite::Result<StepRow> {
    Ok(StepRow {
        step_id: row.get(0)?,
        state: row.get(1)?,
        tries: row.get(2)?,
        result: json_in(row.get(3)?),
        error: json_in(row.get(4)?),
        detail: json_in(row.get(5)?),
        wake_at: row.get(6)?,
        session_id: row.get(7)?,
        note: row.get(8)?,
        started_at: row.get(9)?,
        ended_at: row.get(10)?,
    })
}

pub(super) fn load(conn: &Connection, owner: &str, run_id: &str) -> Result<Work> {
    let run = conn
        .query_row(
            &format!("SELECT {RUN} FROM flow_runs WHERE id = ?1 AND owner = ?2"),
            params![run_id, owner],
            run_row,
        )
        .optional()?
        .ok_or_else(|| FlowError::new("not_found"))?;
    let def = types::parse(&run.definition).map_err(|p| validate::refuse(&p))?;
    let mut query = conn.prepare(
        "SELECT step_id, state, tries, result, error, detail, wake_at, session_id, note,
                started_at, ended_at
         FROM flow_steps WHERE run_id = ?1",
    )?;
    let mut rows = query
        .query_map([run_id], step_row)?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut steps = Vec::with_capacity(def.steps.len());
    for step in &def.steps {
        let at = rows
            .iter()
            .position(|r| r.step_id == step.id)
            .ok_or_else(|| FlowError::new("internal"))?;
        steps.push(rows.swap_remove(at));
    }
    Ok(Work {
        run,
        def,
        steps,
        turned_off: None,
    })
}

/// Change one run. If `edit` fails, or a row is no longer what was loaded, nothing is saved.
pub fn with_run<T>(
    db: &DbHandle,
    owner: &str,
    run_id: &str,
    edit: impl FnOnce(&Transaction<'_>, &mut Work) -> Result<T>,
) -> Result<T> {
    let mut conn = db.connect()?;
    let tx = begin(&mut conn)?;
    let before = load(&tx, owner, run_id)?;
    let open = open_approvals(&tx, run_id)?;
    let mut work = before.clone();
    let out = edit(&tx, &mut work)?;
    let mut news = record_resolved(&tx, owner, run_id, &open)?;
    for (old, new) in before.steps.iter().zip(&work.steps) {
        if old != new {
            save_step(&tx, run_id, old, new)?;
            news.push((
                events::STEP_CHANGED,
                json!({ "runId": run_id, "step": step_json(new) }),
            ));
        }
    }
    if before.run != work.run {
        save_run(&tx, &before.run, &work.run)?;
        news.push((
            events::RUN_CHANGED,
            json!({ "run": run_summary(&work.run) }),
        ));
    }
    tx.commit()?;
    for (name, data) in news {
        events::emit(owner, name, data);
    }
    if let Some(definition) = &work.turned_off {
        changed(owner, definition, false);
    }
    Ok(out)
}

fn save_step(tx: &Transaction<'_>, run_id: &str, old: &StepRow, new: &StepRow) -> Result<()> {
    let rows = tx.execute(
        "UPDATE flow_steps
         SET state = ?5, tries = ?6, result = ?7, error = ?8, detail = ?9, wake_at = ?10,
             session_id = ?11, note = ?12, started_at = ?13, ended_at = ?14
         WHERE run_id = ?1 AND step_id = ?2 AND state = ?3 AND tries = ?4",
        params![
            run_id,
            old.step_id,
            old.state,
            old.tries,
            new.state,
            new.tries,
            json_out(&new.result),
            json_out(&new.error),
            json_out(&new.detail),
            new.wake_at,
            new.session_id,
            new.note,
            new.started_at,
            new.ended_at
        ],
    )?;
    if rows == 1 {
        Ok(())
    } else {
        Err(FlowError::new("internal"))
    }
}

fn save_run(tx: &Transaction<'_>, old: &RunRow, new: &RunRow) -> Result<()> {
    let rows = tx.execute(
        "UPDATE flow_runs
         SET state = ?4, needs_you = ?5, waiting = ?6, error = ?7, started_at = ?8, ended_at = ?9
         WHERE id = ?1 AND owner = ?2 AND state = ?3",
        params![
            old.id,
            old.owner,
            old.state,
            new.state,
            json_out(&new.needs_you),
            json_out(&new.waiting),
            json_out(&new.error),
            new.started_at,
            new.ended_at
        ],
    )?;
    if rows == 1 {
        Ok(())
    } else {
        Err(FlowError::new("internal"))
    }
}

pub struct NewRun {
    pub owner: String,
    pub automation_id: String,
    /// `{kind, source?, data?}`; `data` is what `{{start.*}}` reads.
    pub start: Value,
    pub inputs: Map<String, Value>,
    /// The caller's `Idempotency-Key`, or the event's own id for an automatic start.
    pub idempotency_key: String,
    pub test: bool,
}

fn run_inputs(def: &Definition, given: &Map<String, Value>) -> Result<Map<String, Value>> {
    let wrong = |name: &str, why: &str| {
        FlowError::new("usage").details(json!({
            "problems": [{ "field": format!("inputs.{name}"), "message": why }]
        }))
    };
    if let Some(name) = given
        .keys()
        .find(|k| *k != "text" && !def.inputs.iter().any(|i| i.name == **k))
    {
        return Err(wrong(name, "This task has no such input."));
    }
    let mut out = Map::new();
    // `text` needs no setting up: Siri and "run with text" fill it in.
    if let Some(text) = given.get("text").filter(|v| !v.is_null()) {
        out.insert("text".into(), text.clone());
    }
    for input in &def.inputs {
        let value = given
            .get(&input.name)
            .filter(|v| !v.is_null())
            .or(input.default.as_ref())
            .filter(|v| !v.is_null());
        match value {
            Some(value) => {
                out.insert(input.name.clone(), value.clone());
            }
            None if input.required => return Err(wrong(&input.name, "This one is needed.")),
            None => {}
        }
    }
    Ok(out)
}

/// Today's start in this computer's own time zone.
fn local_midnight() -> DateTime<Utc> {
    let midnight = chrono::Local::now()
        .date_naive()
        .and_time(chrono::NaiveTime::MIN);
    chrono::Local
        .from_local_datetime(&midnight)
        .earliest()
        .map(|t| t.with_timezone(&Utc))
        // Some zones change their clocks at midnight.
        .unwrap_or_else(|| Utc::now() - chrono::Duration::hours(24))
}

/// Queue a run and return its id. `false` means the key was seen before and that run came back.
pub fn create_run(db: &DbHandle, new: &NewRun) -> Result<(String, bool)> {
    let mut conn = db.connect()?;
    let tx = begin(&mut conn)?;
    let seen: Option<String> = tx
        .query_row(
            "SELECT id FROM flow_runs
             WHERE owner = ?1 AND automation_id = ?2 AND idempotency_key = ?3",
            params![new.owner, new.automation_id, new.idempotency_key],
            |r| r.get(0),
        )
        .optional()?;
    if let Some(id) = seen {
        return Ok((id, false));
    }
    let current = get_in(&tx, &new.owner, &new.automation_id)?;
    // Off means that nothing but a person starts it, an iPhone automation included.
    if !current.enabled && !new.test && new.start["kind"] != "ask" {
        return Err(FlowError::new("task_off"));
    }
    let def = validate::check(&current.definition)?;
    let inputs = run_inputs(&def, &new.inputs)?;
    let midnight = stamp(local_midnight());
    if !new.test {
        let today: i64 = tx.query_row(
            "SELECT COUNT(*) FROM flow_runs
             WHERE owner = ?1 AND automation_id = ?2 AND test = 0 AND created_at >= ?3",
            params![new.owner, new.automation_id, midnight],
            |r| r.get(0),
        )?;
        if today >= def.limits.max_runs_per_day {
            return Err(FlowError::new("daily_limit"));
        }
    }
    let id = new_id("run");
    tx.execute(
        "INSERT INTO flow_runs (id, owner, automation_id, definition_version, definition, state,
                                test, start, inputs, idempotency_key, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5, 'queued', ?6, ?7, ?8, ?9, ?10)",
        params![
            id,
            new.owner,
            new.automation_id,
            current.version,
            current.definition.to_string(),
            new.test,
            new.start.to_string(),
            Value::Object(inputs).to_string(),
            new.idempotency_key,
            stamp(Utc::now())
        ],
    )?;
    for step in &def.steps {
        tx.execute(
            "INSERT INTO flow_steps (run_id, step_id, state) VALUES (?1, ?2, 'pending')",
            params![id, step.id],
        )?;
    }
    prune(&tx, &new.owner, &new.automation_id, &midnight)?;
    tx.commit()?;
    Ok((id, true))
}

/// Keep the newest runs. Today's stay whatever their number, because the daily limit counts them.
/// Drafts outlive their run: the person may still need them.
fn prune(tx: &Transaction<'_>, owner: &str, automation_id: &str, midnight: &str) -> Result<()> {
    let old = {
        let mut query = tx.prepare(
            "SELECT id FROM flow_runs
             WHERE owner = ?1 AND automation_id = ?2 AND ended_at IS NOT NULL AND created_at < ?3
               AND id NOT IN (SELECT id FROM flow_runs WHERE owner = ?1 AND automation_id = ?2
                              ORDER BY created_at DESC, rowid DESC LIMIT ?4)",
        )?;
        let rows = query
            .query_map(params![owner, automation_id, midnight, KEEP_RUNS], |r| {
                r.get::<_, String>(0)
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        rows
    };
    for id in &old {
        for table in [
            "flow_steps",
            "flow_effects",
            "flow_approvals",
            "flow_replay_jobs",
        ] {
            tx.execute(&format!("DELETE FROM {table} WHERE run_id = ?1"), [id])?;
        }
        tx.execute(
            "DELETE FROM flow_runs WHERE id = ?1 AND owner = ?2",
            params![id, owner],
        )?;
    }
    Ok(())
}

/// `(owner, run)` of every unfinished run, for the engine's own loop (never for a request). With
/// `due`, only those that have something to do at that time.
pub fn unfinished(db: &DbHandle, due: Option<&str>) -> Result<Vec<(String, String)>> {
    let conn = db.connect()?;
    let mut query = conn.prepare(
        "SELECT owner, id FROM flow_runs r
         WHERE state IN ('queued', 'running', 'waiting', 'needs_you')
           AND (?1 IS NULL OR state = 'queued'
                OR EXISTS (SELECT 1 FROM flow_steps s
                           WHERE s.run_id = r.id AND s.state IN ('waiting', 'needs_you')
                             AND s.wake_at <= ?1))
         ORDER BY created_at",
    )?;
    let rows = query
        .query_map([due], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

/// Remember the session doing a step's work. `false`: the step was stopped or moved on, so the
/// session must be ended.
pub fn set_session(
    db: &DbHandle,
    owner: &str,
    run_id: &str,
    step_id: &str,
    attempt: i64,
    session_id: &str,
) -> Result<bool> {
    let rows = db.connect()?.execute(
        "UPDATE flow_steps SET session_id = ?5
         WHERE run_id = (SELECT id FROM flow_runs WHERE id = ?1 AND owner = ?2)
           AND step_id = ?3 AND state = 'running' AND tries = ?4",
        params![run_id, owner, step_id, attempt, session_id],
    )?;
    Ok(rows == 1)
}

/// Count an ended run, inside its own transaction. Three failures in a row turn the automation
/// off; stopped and test runs count for nothing.
pub fn count_result(tx: &Transaction<'_>, work: &mut Work) -> Result<()> {
    let (owner, id) = (work.run.owner.clone(), work.run.automation_id.clone());
    if work.run.test {
        return Ok(());
    }
    match work.run.state {
        RunState::Done => {
            tx.execute(
                "UPDATE flow_definitions SET consecutive_failures = 0 WHERE id = ?1 AND owner = ?2",
                params![id, owner],
            )?;
        }
        RunState::Failed | RunState::OutOfTries => {
            super::starts::record_failed(tx, &work.run)?;
            tx.execute(
                "UPDATE flow_definitions SET consecutive_failures = consecutive_failures + 1
                 WHERE id = ?1 AND owner = ?2",
                params![id, owner],
            )?;
            let failures: Option<i64> = tx
                .query_row(
                    "SELECT consecutive_failures FROM flow_definitions
                     WHERE id = ?1 AND owner = ?2 AND enabled AND deleted_at IS NULL",
                    params![id, owner],
                    |r| r.get(0),
                )
                .optional()?;
            if failures.is_some_and(|n| n >= FAILURES_TO_TURN_OFF) {
                let current = get_in(tx, &owner, &id)?;
                let mut fields = object(&current.definition)?;
                fields.insert("enabled".into(), json!(false));
                fields.insert("version".into(), json!(current.version + 1));
                let value = Value::Object(fields);
                tx.execute(
                    "UPDATE flow_definitions
                     SET enabled = 0, version = version + 1, definition = ?4,
                         paused_reason = 'failures', next_run_at = NULL, updated_at = ?5
                     WHERE id = ?1 AND owner = ?2 AND version = ?3",
                    params![
                        id,
                        owner,
                        current.version,
                        value.to_string(),
                        stamp(Utc::now())
                    ],
                )?;
                super::starts::notice(
                    tx,
                    &owner,
                    super::starts::FAILED,
                    &id,
                    "critical",
                    &format!(
                        "\"{}\" was turned off after {FAILURES_TO_TURN_OFF} failed runs in a row. Fix it, then turn it on again.",
                        value["name"].as_str().unwrap_or("A task")
                    ),
                );
                work.turned_off = Some(value);
            }
        }
        _ => {}
    }
    Ok(())
}

// ─── What the API returns ──────────────────────────────────────────────────

/// `RunSummary` of contract section 10.1. The trigger's data stays out of it.
pub fn run_summary(run: &RunRow) -> Value {
    let mut start = json!({ "kind": run.start["kind"] });
    if !run.start["source"].is_null() {
        start["source"] = run.start["source"].clone();
    }
    let mut out = json!({
        "id": run.id,
        "automationId": run.automation_id,
        "automationName": run.definition["name"],
        "definitionVersion": run.definition_version,
        "state": run.state.as_str(),
        "test": run.test,
        "start": start,
        "runsOn": run.definition["runsOn"],
        "createdAt": run.created_at,
        "startedAt": run.started_at,
        "endedAt": run.ended_at,
    });
    for (key, value) in [
        ("needsYou", &run.needs_you),
        ("waiting", &run.waiting),
        ("error", &run.error),
    ] {
        if let Some(value) = value {
            out[key] = value.clone();
        }
    }
    out
}

pub fn step_json(step: &StepRow) -> Value {
    json!({
        "stepId": step.step_id,
        "state": step.state.as_str(),
        "tries": step.tries,
        "startedAt": step.started_at,
        "endedAt": step.ended_at,
        "result": step.result,
        "error": step.error,
    })
}

/// The full `run` of contract section 10.1.
pub fn run_json(db: &DbHandle, owner: &str, run_id: &str) -> Result<Value> {
    let conn = db.connect()?;
    let work = load(&conn, owner, run_id)?;
    let mut query = conn.prepare(
        "SELECT id, step_id, state FROM flow_effects WHERE run_id = ?1
         ORDER BY step_id, item_index, rowid",
    )?;
    let effects = query
        .query_map([run_id], |r| {
            Ok(json!({
                "effectId": r.get::<_, String>(0)?,
                "stepId": r.get::<_, String>(1)?,
                "state": r.get::<_, String>(2)?,
            }))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut out = run_summary(&work.run);
    out["definition"] = work.run.definition.clone();
    out["inputs"] = Value::Object(work.run.inputs.clone());
    out["steps"] = Value::Array(work.steps.iter().map(step_json).collect());
    out["effects"] = Value::Array(effects);
    Ok(out)
}

/// Newest first, as `RunSummary`.
pub fn runs(
    db: &DbHandle,
    owner: &str,
    automation_id: Option<&str>,
    state: Option<RunState>,
    limit: i64,
) -> Result<Vec<Value>> {
    let conn = db.connect()?;
    let mut query = conn.prepare(&format!(
        "SELECT {RUN} FROM flow_runs
         WHERE owner = ?1 AND (?2 IS NULL OR automation_id = ?2) AND (?3 IS NULL OR state = ?3)
         ORDER BY created_at DESC, rowid DESC LIMIT ?4"
    ))?;
    let rows = query
        .query_map(
            params![owner, automation_id, state, limit.clamp(1, KEEP_RUNS)],
            run_row,
        )?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows.iter().map(run_summary).collect())
}

// ─── Effects, approvals and drafts: only what the engine itself needs ──────

/// End what has not gone out, and the questions about it, for some steps or the whole run.
/// Something already `sending` is left alone: it finishes and is recorded. `to` is `cancelled` or
/// `expired`.
pub fn cancel_unsent(
    tx: &Transaction<'_>,
    run_id: &str,
    steps: Option<&[String]>,
    to: &str,
) -> Result<()> {
    let now = stamp(Utc::now());
    let run = |step: Option<&str>| -> rusqlite::Result<()> {
        tx.execute(
            "UPDATE flow_effects SET state = ?4, updated_at = ?3
             WHERE run_id = ?1 AND (?2 IS NULL OR step_id = ?2) AND state IN ('frozen', 'approved')",
            params![run_id, step, now, to],
        )?;
        tx.execute(
            "UPDATE flow_approvals SET state = ?4, decided_at = ?3
             WHERE run_id = ?1 AND (?2 IS NULL OR step_id = ?2) AND state = 'pending'",
            params![run_id, step, now, to],
        )?;
        Ok(())
    };
    match steps {
        None => run(None)?,
        Some(steps) => {
            for step in steps {
                run(Some(step.as_str()))?;
            }
        }
    }
    Ok(())
}

/// A run's approvals that still wait for an answer.
pub fn open_approvals(tx: &Transaction<'_>, run_id: &str) -> Result<Vec<String>> {
    let mut query =
        tx.prepare("SELECT id FROM flow_approvals WHERE run_id = ?1 AND state = 'pending'")?;
    let ids = query
        .query_map([run_id], |r| r.get(0))?
        .collect::<rusqlite::Result<Vec<String>>>()?;
    Ok(ids)
}

/// Whichever of `open` got an answer or was called off in this transaction: write the ledger row
/// that takes its notification away, and return the live events to send after the commit.
pub fn record_resolved(
    tx: &Transaction<'_>,
    owner: &str,
    run_id: &str,
    open: &[String],
) -> Result<Vec<(&'static str, Value)>> {
    let mut news = Vec::new();
    for id in open {
        let state: String = tx.query_row(
            "SELECT state FROM flow_approvals WHERE id = ?1",
            [id],
            |r| r.get(0),
        )?;
        if state == "pending" {
            continue;
        }
        crate::runtime_events::record_user_event(
            tx,
            owner,
            "approval.resolved",
            None,
            &json!({ "approvalId": id, "state": state, "source": "automation" }),
            Some(&format!("flow:approval.resolved:{id}")),
        )?;
        news.push((
            events::APPROVAL_RESOLVED,
            json!({ "approvalId": id, "runId": run_id, "state": state }),
        ));
    }
    Ok(news)
}

/// Whether one of these steps is sending right now, or may have sent something.
pub fn unsettled(tx: &Transaction<'_>, run_id: &str, steps: &[String]) -> Result<bool> {
    for step in steps {
        let found: bool = tx.query_row(
            "SELECT EXISTS (SELECT 1 FROM flow_effects WHERE run_id = ?1 AND step_id = ?2
                            AND state IN ('sending', 'result_unknown'))",
            params![run_id, step],
            |r| r.get(0),
        )?;
        if found {
            return Ok(true);
        }
    }
    Ok(false)
}

/// After a restart nobody knows how a `sending` effect ended. Returns whether there was one.
pub fn lose_sending(tx: &Transaction<'_>, run_id: &str, step_id: &str) -> Result<bool> {
    let rows = tx.execute(
        "UPDATE flow_effects SET state = 'result_unknown', updated_at = ?3
         WHERE run_id = ?1 AND step_id = ?2 AND state = 'sending'",
        params![run_id, step_id, stamp(Utc::now())],
    )?;
    Ok(rows > 0)
}

/// Whether something of this run is going out or going on.
pub fn has_sending(tx: &Transaction<'_>, run_id: &str) -> Result<bool> {
    Ok(tx.query_row(
        "SELECT EXISTS (SELECT 1 FROM flow_effects WHERE run_id = ?1 AND state = 'sending')",
        [run_id],
        |r| r.get(0),
    )?)
}

/// The same for runs that ended while something was going out. For the engine's restart only.
pub fn lose_ended_sending(db: &DbHandle) -> Result<()> {
    db.connect()?.execute(
        "UPDATE flow_effects SET state = 'result_unknown', updated_at = ?1
         WHERE state = 'sending'
           AND run_id IN (SELECT id FROM flow_runs WHERE ended_at IS NOT NULL)",
        [stamp(Utc::now())],
    )?;
    Ok(())
}

/// Whether a step still has something a person said yes to that has not gone out.
pub fn has_approved(tx: &Transaction<'_>, run_id: &str, step_id: &str) -> Result<bool> {
    Ok(tx.query_row(
        "SELECT EXISTS (SELECT 1 FROM flow_effects
                        WHERE run_id = ?1 AND step_id = ?2 AND state = 'approved')",
        params![run_id, step_id],
        |r| r.get(0),
    )?)
}

/// The person said whether an unknown effect went out.
pub fn settle_unknown(
    tx: &Transaction<'_>,
    run_id: &str,
    step_id: &str,
    went_out: bool,
) -> Result<()> {
    tx.execute(
        "UPDATE flow_effects SET state = ?3, updated_at = ?4
         WHERE run_id = ?1 AND step_id = ?2 AND state = 'result_unknown'",
        params![
            run_id,
            step_id,
            if went_out { "sent" } else { "failed" },
            stamp(Utc::now())
        ],
    )?;
    Ok(())
}

/// Whether a person said yes to exactly this approval.
pub fn is_approved(tx: &Transaction<'_>, work: &Work, approval_id: &str) -> Result<bool> {
    Ok(tx.query_row(
        "SELECT EXISTS (SELECT 1 FROM flow_approvals
                        WHERE id = ?1 AND run_id = ?2 AND owner = ?3 AND state = 'approved')",
        params![approval_id, work.run.id, work.run.owner],
        |r| r.get(0),
    )?)
}

/// Whether exactly this approval was called off, so that nobody can answer it any more.
pub fn is_called_off(tx: &Transaction<'_>, work: &Work, approval_id: &str) -> Result<bool> {
    Ok(tx.query_row(
        "SELECT EXISTS (SELECT 1 FROM flow_approvals
                        WHERE id = ?1 AND run_id = ?2 AND owner = ?3 AND state = 'cancelled')",
        params![approval_id, work.run.id, work.run.owner],
        |r| r.get(0),
    )?)
}

/// Keep a step's drafts and return their ids in order. A second go at the same step in the same
/// run replaces the first one's.
pub fn save_drafts(
    db: &DbHandle,
    owner: &str,
    run_id: &str,
    step_id: &str,
    drafts: &[DraftStep],
) -> Result<Vec<String>> {
    let mut conn = db.connect()?;
    let tx = begin(&mut conn)?;
    tx.execute(
        "DELETE FROM flow_drafts WHERE owner = ?1 AND run_id = ?2 AND step_id = ?3",
        params![owner, run_id, step_id],
    )?;
    let now = stamp(Utc::now());
    let mut ids = Vec::with_capacity(drafts.len());
    for draft in drafts {
        let id = new_id("drf");
        tx.execute(
            "INSERT INTO flow_drafts (id, owner, run_id, step_id, kind, recipient, subject, body,
                                      created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![
                id,
                owner,
                run_id,
                step_id,
                draft.target,
                draft.to,
                draft.subject,
                draft.body,
                now
            ],
        )?;
        ids.push(id);
    }
    tx.commit()?;
    Ok(ids)
}
