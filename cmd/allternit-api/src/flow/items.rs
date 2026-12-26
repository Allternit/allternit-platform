//! `GET /automation/items` (contract section 9): tasks, workflows, routines, loops and goals in
//! one list.
//!
//! The order is fixed: by source, then by id. A cursor is the last item's id, so a page never
//! repeats or skips an item that was there the whole time, even when others come and go.

use super::store::{self, Result};
use crate::automation_routes::parse_interval_seconds;
use crate::db::DbHandle;
use crate::routine_local_scheduler::{live_run, NOT_MOVED};
use chrono::{DateTime, NaiveDate, NaiveDateTime, Utc};
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};

pub const DEFAULT_LIMIT: i64 = 200;
pub const MAX_LIMIT: i64 = 500;

const SOURCES: [&str; 4] = ["flow", "routine", "loop", "goal"];

/// Where the next page begins: after this source's `id`.
pub struct Cursor {
    source: usize,
    id: String,
}

impl Cursor {
    pub fn read(text: &str) -> Option<Self> {
        let (source, id) = text.split_once(':')?;
        Some(Self {
            source: SOURCES.iter().position(|s| *s == source)?,
            id: id.to_string(),
        })
    }
}

pub fn page(db: &DbHandle, owner: &str, after: Option<Cursor>, limit: i64) -> Result<Value> {
    let conn = db.connect()?;
    let (first, mut from) = after.map_or((0, String::new()), |c| (c.source, c.id));
    let want = limit as usize;
    let mut items: Vec<Value> = Vec::new();
    for source in &SOURCES[first..] {
        // One more than the page holds, to know whether there is another page.
        let left = (want + 1 - items.len()) as i64;
        items.extend(match *source {
            "flow" => flows(db, &conn, owner, &from, left)?,
            "routine" => old_ones(&conn, Old::Routine, owner, &from, left)?,
            "loop" => old_ones(&conn, Old::Loop, owner, &from, left)?,
            _ => goals(&conn, owner, &from, left)?,
        });
        if items.len() > want {
            break;
        }
        from.clear();
    }
    let more = items.len() > want;
    items.truncate(want);
    let next = items.last().filter(|_| more).map(|i| i["id"].clone());
    Ok(json!({ "items": items, "nextCursor": next }))
}

// ─── Tasks and workflows ───────────────────────────────────────────────────

fn flows(
    db: &DbHandle,
    conn: &Connection,
    owner: &str,
    from: &str,
    limit: i64,
) -> Result<Vec<Value>> {
    let ids = conn
        .prepare(
            "SELECT id FROM flow_definitions
             WHERE owner = ?1 AND id > ?2 AND deleted_at IS NULL ORDER BY id LIMIT ?3",
        )?
        .query_map(params![owner, from, limit], |r| r.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut out = Vec::with_capacity(ids.len());
    for id in ids {
        let flow = store::get_in(conn, owner, &id)?;
        let def = &flow.definition;
        let steps = def["steps"].as_array().map_or(0, |steps| {
            steps.iter().filter(|s| s["kind"] != "ask").count()
        });
        // The one that needs the person comes first; a queued run is about to run.
        let open: Option<String> = conn
            .query_row(
                "SELECT state FROM flow_runs
                 WHERE owner = ?1 AND automation_id = ?2
                   AND state IN ('queued', 'running', 'waiting', 'needs_you')
                 ORDER BY CASE state WHEN 'needs_you' THEN 0 WHEN 'waiting' THEN 2 ELSE 1 END
                 LIMIT 1",
                params![owner, id],
                |r| r.get(0),
            )
            .optional()?;
        let schedule = &def["start"]["schedule"];
        let over = schedule["type"] == "once"
            && schedule["expression"]
                .as_str()
                .and_then(store::read_stamp)
                .is_some_and(|at| at <= Utc::now());
        let status = match open.as_deref() {
            Some("queued" | "running") => "running",
            Some("waiting") => "waiting",
            Some(_) => "needs_you",
            None if over => "done",
            None if flow.enabled => "on",
            None => "off",
        };
        let next = flow.next_run_at.as_deref().filter(|_| flow.enabled);
        out.push(json!({
            "id": format!("flow:{id}"),
            "source": "flow",
            "kind": if steps > 1 { "workflow" } else { "task" },
            "subtype": null,
            "name": def["name"],
            "summary": summary(&def["start"]),
            "start": def["start"],
            "repeats": schedule["type"].as_str().is_some_and(|t| t != "once"),
            "nextRunAt": next,
            "dueDate": null,
            "progress": null,
            "enabled": flow.enabled,
            "status": status,
            "lastRun": super::routes::last_run(db, owner, &id)?,
            "runsOn": def["runsOn"],
            "brain": def["brain"],
            "stepCount": steps,
        }));
    }
    Ok(out)
}

// ─── Routines and loops ────────────────────────────────────────────────────

#[derive(Clone, Copy, PartialEq, Eq)]
enum Old {
    Routine,
    Loop,
}

struct OldRow {
    id: String,
    name: String,
    status: String,
    schedule_type: String,
    expression: String,
    timezone: Option<String>,
    domain: String,
    config: Value,
    metadata: Value,
    next_run_at: Option<String>,
}

fn old_ones(
    conn: &Connection,
    which: Old,
    owner: &str,
    from: &str,
    limit: i64,
) -> Result<Vec<Value>> {
    let (table, runs, source, keep) = match which {
        Old::Routine => ("routines", "routine_runs", "routine", NOT_MOVED),
        Old::Loop => ("loops", "loop_runs", "loop", "1"),
    };
    let rows = conn
        .prepare(&format!(
            "SELECT id, name, status, schedule_type, schedule_expression, timezone,
                    execution_domain, config, metadata, next_run_at
             FROM {table} WHERE user_id = ?1 AND id > ?2 AND {keep} ORDER BY id LIMIT ?3"
        ))?
        .query_map(params![owner, from, limit], |r| {
            let object = |text: Option<String>| {
                text.and_then(|t| serde_json::from_str(&t).ok())
                    .unwrap_or(Value::Null)
            };
            Ok(OldRow {
                id: r.get(0)?,
                name: r.get(1)?,
                status: r.get(2)?,
                schedule_type: r.get(3)?,
                expression: r.get(4)?,
                timezone: r.get(5)?,
                domain: r.get(6)?,
                config: object(r.get(7)?),
                metadata: object(r.get(8)?),
                next_run_at: r.get(9)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let here = super::routes::this_computer();
    let mut out = Vec::with_capacity(rows.len());
    for row in rows {
        let enabled = row.status == "active";
        let running = live_run(&row.id).map(|(run, _)| run);
        let last = last_old_run(conn, runs, &row, running.as_deref())?;
        let finished = row.status == "completed" || !row.metadata["expiredAt"].is_null();
        let status = if running.is_some() || last.as_ref().is_some_and(|l| l["state"] == "running")
        {
            "running"
        } else if finished {
            "done"
        } else if !enabled {
            "off"
        } else if row.metadata["needsAgent"] == true {
            // It can't run until the person picks a bot.
            "needs_you"
        } else {
            "on"
        };
        let start = old_start(&row);
        let next = row.next_run_at.as_deref().filter(|_| enabled).and_then(utc);
        let heartbeat = row.config["kind"] == "heartbeat";
        let brain = row.config["model"]
            .as_str()
            .filter(|m| which == Old::Loop && m.contains('/'));
        out.push(json!({
            "id": format!("{source}:{}", row.id),
            "source": source,
            "kind": "task",
            "subtype": heartbeat.then_some("heartbeat"),
            "name": row.name,
            "summary": summary(&start),
            "start": start,
            "repeats": matches!(row.schedule_type.as_str(), "cron" | "interval"),
            "nextRunAt": next,
            "dueDate": null,
            "progress": null,
            "enabled": enabled,
            "status": status,
            "lastRun": last,
            "runsOn": here.as_deref().filter(|_| row.domain == "local"),
            "brain": brain,
            "stepCount": 1,
        }));
    }
    Ok(out)
}

fn old_start(row: &OldRow) -> Value {
    if matches!(row.schedule_type.as_str(), "cron" | "interval" | "once") {
        let zone = row.timezone.clone().or_else(local_zone);
        return json!({
            "kind": "time",
            "schedule": {
                "type": row.schedule_type,
                "expression": row.expression,
                "timezone": zone.as_deref().unwrap_or("UTC"),
            },
        });
    }
    match row.config["trigger"].as_str().filter(|t| !t.is_empty()) {
        Some(event) => {
            let github = ["pull_request", "issue", "push", "check", "workflow"]
                .iter()
                .any(|p| event.starts_with(p));
            let source = if github { "github" } else { "allternit" };
            json!({ "kind": "event", "source": source, "event": event })
        }
        None => json!({ "kind": "ask" }),
    }
}

/// The newest run in the states of contract 4.1. A time that was missed or passed over is no run.
fn last_old_run(
    conn: &Connection,
    runs: &str,
    row: &OldRow,
    running: Option<&str>,
) -> Result<Option<Value>> {
    let last: Option<(String, String, String)> = conn
        .query_row(
            &format!(
                "SELECT id, status, COALESCE(started_at, scheduled_at) FROM {runs}
                 WHERE routine_id = ?1
                   AND (status != 'skipped' OR COALESCE(outcome_reason, '') = 'quiet')
                 ORDER BY scheduled_at DESC, rowid DESC LIMIT 1"
            ),
            [&row.id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?;
    Ok(last.map(|(run, status, at)| {
        let state = match status.as_str() {
            // Left behind by a computer that went off in the middle: it is not running now.
            "running" if row.domain == "local" && running != Some(run.as_str()) => "failed",
            "running" => "running",
            "cancelled" => "stopped",
            "failed" | "error" => "failed",
            _ => "done",
        };
        json!({ "id": run, "state": state, "at": utc(&at) })
    }))
}

// ─── Goals ─────────────────────────────────────────────────────────────────

fn goals(conn: &Connection, owner: &str, from: &str, limit: i64) -> Result<Vec<Value>> {
    let rows = conn
        .prepare(
            "SELECT id, title, status, target_date, progress FROM goals
             WHERE user_id = ?1 AND id > ?2 ORDER BY id LIMIT ?3",
        )?
        .query_map(params![owner, from, limit], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, Option<String>>(3)?,
                r.get::<_, i64>(4)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows
        .into_iter()
        .map(|(id, title, status, target, progress)| {
            let due = target
                .as_deref()
                .and_then(|t| t.get(..10))
                .and_then(|day| NaiveDate::parse_from_str(day, "%Y-%m-%d").ok());
            json!({
                "id": format!("goal:{id}"),
                "source": "goal",
                "kind": "goal",
                "subtype": null,
                "name": title,
                "summary": due.map_or_else(|| "No due date".to_string(),
                                           |d| format!("Due {}", d.format("%b %-d"))),
                "start": null,
                "repeats": false,
                "nextRunAt": null,
                "dueDate": due.map(|d| d.format("%Y-%m-%d").to_string()),
                "progress": progress.clamp(0, 100),
                "enabled": status == "active",
                "status": match status.as_str() {
                    "active" => "on",
                    "completed" => "done",
                    _ => "off",
                },
                "lastRun": null,
                "runsOn": null,
                "brain": null,
                "stepCount": 0,
            })
        })
        .collect())
}

// ─── Words and times ───────────────────────────────────────────────────────

/// Old tables hold RFC 3339 and SQLite's own format; the list has one.
fn utc(text: &str) -> Option<String> {
    let at = store::read_stamp(text).or_else(|| {
        NaiveDateTime::parse_from_str(text, "%Y-%m-%d %H:%M:%S")
            .ok()
            .map(|t| t.and_utc())
    })?;
    Some(store::stamp(at))
}

/// This computer's zone by its IANA name.
pub(super) fn local_zone() -> Option<String> {
    let named = std::env::var("TZ")
        .ok()
        .map(|z| z.trim_start_matches(':').to_string());
    let linked = || {
        let target = std::fs::read_link("/etc/localtime").ok()?;
        let target = target.to_str()?;
        Some(target.split_once("zoneinfo/")?.1.to_string())
    };
    let written = || {
        std::fs::read_to_string("/etc/timezone")
            .ok()
            .map(|z| z.trim().to_string())
    };
    let known = |z: &String| z.parse::<chrono_tz::Tz>().is_ok();
    named
        .filter(known)
        .or_else(|| linked().filter(known))
        .or_else(|| written().filter(known))
}

/// A name that can't be read as a reference.
pub(super) fn name_of(name: &str) -> String {
    let mut name = name.trim().to_string();
    while name.contains("{{") {
        name = name.replace("{{", "{ {");
    }
    if name.is_empty() {
        "Task".into()
    } else {
        name
    }
}

fn summary(start: &Value) -> String {
    let text = |key: &str| start[key].as_str().unwrap_or_default();
    match (text("kind"), text("source")) {
        ("time", _) => schedule_words(&start["schedule"]),
        ("event", "iphone") => iphone_words(text("event"), text("detail")),
        ("event", "github") => github_words(text("event"), text("label")),
        ("event", "webhook") => "When a webhook arrives".into(),
        ("event", "app") => format!("When {} happens in {}", text("event"), text("connectorId")),
        ("event", _) => match text("event") {
            "call.ended" => "When a call ends",
            "bot.needs_you" => "When a bot needs you",
            "bot.message_received" => "When a bot gets a message",
            "bot.run_completed" => "When a bot finishes",
            "task.failed" => "When a task fails",
            "computer.offline" => "When a computer goes offline",
            "spend.alert" => "When spending passes your limit",
            "reminder.due" => "When a reminder is due",
            "startup" => "When this computer starts",
            _ => "When something happens",
        }
        .into(),
        _ => "When you ask".into(),
    }
}

fn iphone_words(event: &str, detail: &str) -> String {
    // "Work" and "Home" are places in a sentence here, not names.
    let place = match detail {
        "Work" | "Home" => detail.to_lowercase(),
        "" => "a place".into(),
        other => other.to_string(),
    };
    match event {
        "left" => format!("When your iPhone leaves {place}"),
        "arrived" if place == "home" => "When your iPhone gets home".into(),
        "arrived" => format!("When your iPhone gets to {place}"),
        "alarm_stopped" => "When you stop your alarm".into(),
        "focus_on" if detail.is_empty() => "When a Focus turns on".into(),
        "focus_on" => format!("When {detail} Focus turns on"),
        "message_received" => "When your iPhone gets a message".into(),
        "app_opened" if detail.is_empty() => "When you open an app".into(),
        "app_opened" => format!("When you open {detail}"),
        "nfc_tag" => "When you tap an NFC tag".into(),
        "carplay_connected" => "When CarPlay connects".into(),
        "charging" => "When your iPhone starts charging".into(),
        _ => "When something happens on your iPhone".into(),
    }
}

fn github_words(event: &str, label: &str) -> String {
    match event {
        "issues.labeled" if label.eq_ignore_ascii_case("bug") => "When a bug is reported".into(),
        "issues.labeled" if !label.is_empty() => format!("When an issue is labeled {label}"),
        "issues.labeled" => "When an issue is labeled".into(),
        "issues.opened" => "When an issue is opened".into(),
        "issues.closed" => "When an issue is closed".into(),
        "pull_request.opened" => "When a pull request is opened".into(),
        "pull_request.merged" => "When a pull request is merged".into(),
        "pull_request.closed" => "When a pull request is closed".into(),
        "push" => "When code is pushed".into(),
        _ => "When something happens on GitHub".into(),
    }
}

fn schedule_words(schedule: &Value) -> String {
    let expression = schedule["expression"].as_str().unwrap_or_default().trim();
    let words = match schedule["type"].as_str() {
        Some("interval") => parse_interval_seconds(expression).and_then(every),
        Some("cron") => cron_words(expression),
        Some("once") => store::read_stamp(expression).map(|at| {
            let zone = schedule["timezone"].as_str().and_then(|z| z.parse().ok());
            once_words(at, zone.unwrap_or(chrono_tz::UTC))
        }),
        _ => None,
    };
    words.unwrap_or_else(|| "On a schedule".into())
}

fn once_words(at: DateTime<Utc>, zone: chrono_tz::Tz) -> String {
    at.with_timezone(&zone)
        .format("%b %-d at %-I:%M %p")
        .to_string()
}

/// "Every hour", "Every 30 minutes"
fn every(seconds: i64) -> Option<String> {
    let (size, unit) = [
        (86400, "day"),
        (3600, "hour"),
        (60, "minute"),
        (1, "second"),
    ]
    .into_iter()
    .find(|(size, _)| seconds > 0 && seconds % size == 0)?;
    Some(match seconds / size {
        1 => format!("Every {unit}"),
        n => format!("Every {n} {unit}s"),
    })
}

/// The shapes our own forms write; anything else is "On a schedule".
fn cron_words(expression: &str) -> Option<String> {
    let fields: Vec<&str> = expression.split_whitespace().collect();
    let [minute, hour, day, month, weekday] = fields.as_slice() else {
        return None;
    };
    if *month != "*" {
        return None;
    }
    if [*hour, *day, *weekday] == ["*"; 3] {
        return match minute.strip_prefix("*/") {
            Some(n) => every(n.parse::<i64>().ok()? * 60),
            None if *minute == "*" => every(60),
            None => minute.parse::<u32>().ok().map(|_| "Every hour".into()),
        };
    }
    let (minute, hour): (u32, u32) = (minute.parse().ok()?, hour.parse().ok()?);
    let time = chrono::NaiveTime::from_hms_opt(hour, minute, 0)?.format("%-I:%M %p");
    if *day != "*" {
        let day: u32 = day.parse().ok()?;
        return (*weekday == "*").then(|| format!("Monthly on day {day} at {time}"));
    }
    let days = match *weekday {
        "*" | "0-6" | "1-7" => "Every day".to_string(),
        "1-5" => "Weekdays".to_string(),
        "0,6" | "6,0" | "6,7" => "Weekends".to_string(),
        list => list
            .split(',')
            .map(|d| {
                Some(match d {
                    "0" | "7" => "Sundays",
                    "1" => "Mondays",
                    "2" => "Tuesdays",
                    "3" => "Wednesdays",
                    "4" => "Thursdays",
                    "5" => "Fridays",
                    "6" => "Saturdays",
                    _ => return None,
                })
            })
            .collect::<Option<Vec<_>>>()?
            .join(", "),
    };
    Some(format!("{days} at {time}"))
}
