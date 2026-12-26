//! `POST /flows/from-routine/:id` (contract section 8): a routine that gets a second step becomes
//! an automation task. The task is created and the routine paused with `metadata.movedTo` in one
//! transaction, so there is never a moment when both run or neither exists. The scheduler, run-now,
//! resume and edit paths all refuse a routine with `movedTo` (`routine_local_scheduler::moved_to`).

use super::errors::FlowError;
use super::items::{local_zone, name_of};
use super::routes::ready;
use super::store::{self, Result};
use super::types::{Problem, Reads};
use super::validate;
use crate::db::DbHandle;
use crate::routine_local_scheduler::{moved_to, next_run};
use chrono::{Duration, Utc};
use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};
use serde_json::{json, Map, Value};

const MOST_RUNS_A_DAY: usize = 500;

struct Routine {
    agent_id: Option<String>,
    name: String,
    description: Option<String>,
    status: String,
    schedule_type: String,
    expression: String,
    timezone: Option<String>,
    domain: String,
    config: Value,
    daemon_job: Option<String>,
    max_runs: Option<i64>,
    timeout_seconds: Option<i64>,
}

/// Returns the task, and whether this call made it.
pub fn convert(db: &DbHandle, owner: &str, routine_id: &str) -> Result<(Value, bool)> {
    let mut conn = db.connect()?;
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let routine = load(&tx, owner, routine_id)?;
    if let Some(task) = moved_to(&tx, routine_id)? {
        // Asked twice (a lost answer): the same task, never a second one.
        return Ok((store::get_in(&tx, owner, &task)?.definition, false));
    }
    let fields = definition(&routine)?;
    let task = ready(db, &tx, owner, fields)?;
    let saved = store::create_in(&tx, owner, &task, Some(&format!("routine:{routine_id}")))?;
    let rows = tx.execute(
        "UPDATE routines
         SET status = 'paused', next_run_at = NULL, updated_at = ?4,
             metadata = json_set(CASE WHEN json_valid(metadata) THEN metadata ELSE '{}' END,
                                 '$.movedTo', ?3)
         WHERE id = ?1 AND user_id = ?2",
        params![
            routine_id,
            owner,
            saved["id"].as_str(),
            Utc::now().to_rfc3339()
        ],
    )?;
    if rows != 1 {
        return Err(FlowError::new("internal"));
    }
    tx.commit()?;
    store::changed(owner, &saved, false);
    Ok((saved, true))
}

fn load(conn: &Connection, owner: &str, id: &str) -> Result<Routine> {
    conn.query_row(
        "SELECT agent_id, name, description, status, schedule_type, schedule_expression, timezone,
                execution_domain, config, gizzi_job_id, max_runs, timeout_seconds
         FROM routines WHERE id = ?1 AND user_id = ?2",
        params![id, owner],
        |r| {
            let config: String = r.get(8)?;
            Ok(Routine {
                agent_id: r.get(0)?,
                name: r.get(1)?,
                description: r.get(2)?,
                status: r.get(3)?,
                schedule_type: r.get(4)?,
                expression: r.get(5)?,
                timezone: r.get(6)?,
                domain: r.get(7)?,
                config: serde_json::from_str(&config).unwrap_or(Value::Null),
                daemon_job: r.get(9)?,
                max_runs: r.get(10)?,
                timeout_seconds: r.get(11)?,
            })
        },
    )
    .optional()?
    .ok_or_else(|| FlowError::new("not_found"))
}

fn cannot(field: &str, why: &str) -> FlowError {
    validate::refuse(&[Problem::new(None, field, why)])
}

/// Words that say the work is on the web, and words that say it is in the person's own things.
const ON_THE_WEB: &str =
    "web website websites webpage internet online google search research browse news headline \
    headlines http https www url weather";
const IN_THEIR_APPS: &str =
    "app apps mail mails email emails inbox gmail outlook message messages calendar meeting \
    meetings event events schedule agenda contact contacts file files folder folders drive \
    dropbox onedrive document documents doc docs sheet sheets spreadsheet slack teams \
    discord notion airtable github gitlab linear jira asana trello hubspot salesforce stripe \
    shopify invoice invoices order orders ticket tickets issue issues crm task tasks";

/// What a bot's step reads when nobody chose it: the web only when its words are clearly about the
/// web and nothing else. A step without the web says so; one that quietly lost the person's mail
/// would look like there was none.
pub(super) fn reads_for(words: &str) -> Reads {
    let words = words.to_lowercase();
    let names = |list: &str| {
        let mut all = words.split(|c: char| !c.is_alphanumeric());
        all.any(|word| !word.is_empty() && list.split(' ').any(|one| one == word))
    };
    if names(ON_THE_WEB) && !names(IN_THEIR_APPS) {
        Reads::Web
    } else {
        Reads::Apps
    }
}

/// The routine as a one-step task. Anything a task would quietly do differently is refused, so
/// the routine stays as it is.
fn definition(r: &Routine) -> Result<Map<String, Value>> {
    if r.domain != "local" || r.daemon_job.is_some() {
        // Its schedule lives with the always-on scheduler, which this transaction can't pause.
        return Err(cannot(
            "runsOn",
            "This routine runs on the always-on scheduler. Move it to this computer first.",
        ));
    }
    let set = |key: &str| r.config.get(key).is_some_and(|v| !v.is_null());
    let text = |key: &str| {
        r.config
            .get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|t| !t.is_empty())
    };
    let plain = matches!(text("jobType"), None | Some("agent"))
        && matches!(text("kind"), None | Some("message"))
        && !["monitor", "replay", "delivery", "metric", "trigger"]
            .iter()
            .any(|key| set(key));
    if !plain {
        return Err(cannot(
            "steps",
            "This routine does more than one bot step, so it stays a routine.",
        ));
    }
    if r.max_runs.is_some() || set("until") {
        return Err(cannot(
            "start.schedule",
            "This routine stops after a while. Take that limit off first.",
        ));
    }
    let bot = r
        .agent_id
        .as_deref()
        .map(str::trim)
        .filter(|b| !b.is_empty())
        .ok_or_else(|| cannot("botId", "Pick a bot for this routine first."))?;
    let instructions = ["prompt", "instruction", "message"]
        .iter()
        .find_map(|key| text(key))
        .or_else(|| {
            r.description
                .as_deref()
                .map(str::trim)
                .filter(|d| !d.is_empty())
        })
        .unwrap_or(&r.name);
    let title: String = name_of(&r.name).chars().take(80).collect();

    let (start, runs_a_day) = match r.schedule_type.as_str() {
        "manual" => (json!({ "kind": "ask" }), 0),
        kind => {
            // A routine without a zone goes by this computer's clock.
            let zone = r
                .timezone
                .clone()
                .filter(|z| !z.trim().is_empty())
                .or_else(local_zone)
                .ok_or_else(|| {
                    cannot("start.schedule.timezone", "Pick a time zone for it first.")
                })?;
            let runs = runs_a_day(kind, &r.expression, &zone);
            if runs > MOST_RUNS_A_DAY {
                return Err(cannot(
                    "start.schedule",
                    "A task runs at most 500 times a day. Make this routine run less often first.",
                ));
            }
            let schedule = json!({ "type": kind, "expression": r.expression, "timezone": zone });
            (json!({ "kind": "time", "schedule": schedule }), runs)
        }
    };
    // Room for all it does today and a few runs by hand.
    let most = (runs_a_day + 10).clamp(20, MOST_RUNS_A_DAY);

    let mut step = json!({
        "id": "bot",
        "kind": "bot",
        "title": title,
        "after": [],
        "botId": bot,
        "instructions": instructions,
        "reads": reads_for(instructions).as_str(),
    });
    if let Some(seconds) = r.timeout_seconds.filter(|s| *s > 0) {
        step["timeoutMinutes"] = json!(((seconds + 59) / 60).clamp(1, 10080));
    }
    let whole = json!({
        "format": 1,
        "name": title,
        "enabled": r.status == "active",
        "runsOn": null,
        "brain": text("model").filter(|m| m.contains('/')),
        "start": start,
        "inputs": [],
        "limits": { "maxRunsPerDay": most, "maxStepsPerRun": 100 },
        "steps": [step],
    });
    match whole {
        Value::Object(fields) => Ok(fields),
        _ => Err(FlowError::new("internal")),
    }
}

/// How often a schedule comes up in the day after its next time; stops counting past the most a
/// task may do.
fn runs_a_day(kind: &str, expression: &str, zone: &str) -> usize {
    if kind == "once" {
        return 1;
    }
    let Some(first) = next_run(kind, expression, Utc::now(), false, Some(zone)) else {
        return 0;
    };
    let end = first + Duration::hours(24);
    let mut at = first;
    let mut count = 1;
    while count <= MOST_RUNS_A_DAY {
        match next_run(kind, expression, at, false, Some(zone)) {
            Some(next) if next > at && next < end => at = next,
            _ => break,
        }
        count += 1;
    }
    count
}
