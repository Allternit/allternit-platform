//! Calls from the bot's number.
//!
//! A call goes on for minutes, so it is `Going` from the moment the line rings, and its
//! `external_ref` holds all that is needed to find it again: which try, when and in which room.
//! What became of it is read from the call's own events; asking never dials.

use super::{failed, http, number, refused, stopped_by_rules, Sent};
use crate::db::DbHandle;
use crate::flow::effects;
use crate::flow::engine::Job;
use crate::flow::store::{self, Result};
use crate::phone_outbound::{self, Dial};
use crate::voice_calls::{self, Progress};
use crate::AppState;
use chrono::{DateTime, TimeDelta, Utc};
use rusqlite::{params, OptionalExtension};
use serde_json::{json, Value};
use std::sync::Arc;
use std::time::Duration;

const LOOK_AGAIN: Duration = Duration::from_secs(5);
/// The call worker lets it ring this long, then hangs up and says `no_answer`.
const RING: TimeDelta = TimeDelta::seconds(60);
const BEFORE_SECOND_TRY: TimeDelta = TimeDelta::minutes(2);
const FOR_SUMMARY: TimeDelta = TimeDelta::minutes(3);
/// With no word of an end this long after the longest call it could be, the result is unknown.
const GIVE_UP: TimeDelta = TimeDelta::minutes(3);

/// What `external_ref` says: `<try>|<when, Unix ms>|<room>`. No room yet: this try is being
/// dialed, and only the work that dials it knows more.
#[derive(Debug, Clone, PartialEq)]
struct Dialed {
    number: i64,
    at: DateTime<Utc>,
    room: String,
}

impl Dialed {
    fn new(number: i64, room: String, at: DateTime<Utc>) -> Self {
        Self { number, at, room }
    }

    fn read(text: &str) -> Option<Self> {
        let mut parts = text.splitn(3, '|');
        Some(Self {
            number: parts.next()?.parse().ok()?,
            at: DateTime::from_timestamp_millis(parts.next()?.parse().ok()?)?,
            room: parts.next()?.to_string(),
        })
    }

    fn write(&self) -> String {
        let at = self.at.timestamp_millis();
        format!("{}|{at}|{}", self.number, self.room)
    }

    fn going(&self, check_after: Duration) -> Sent {
        Sent::Going {
            external_ref: self.write(),
            check_after,
        }
    }
}

pub(super) async fn act(
    state: &Arc<AppState>,
    job: &Job,
    effect_id: &str,
    action: &Value,
    external_ref: Option<&str>,
) -> Result<Sent> {
    match external_ref {
        None => Ok(ring(state, &job.owner, action, 1).await),
        Some(going) => look(state, &job.owner, effect_id, action, going, false).await,
    }
}

/// Whether this call's line is still being asked for.
pub(super) fn dialing(external_ref: &str) -> bool {
    Dialed::read(external_ref).is_some_and(|d| d.room.is_empty())
}

/// Ring the approved person once, for the approved purpose.
async fn ring(state: &Arc<AppState>, owner: &str, action: &Value, count: i64) -> Sent {
    let db = &state.db;
    let (to, purpose) = (text(action, "to"), text(action, "purpose"));
    let from = match number(db, owner, action) {
        Ok(from) => from,
        Err(e) => return refused(&e),
    };
    if let Some(end) = stopped_by_rules(db, &from, "call", to, purpose) {
        return end;
    }
    let at = Utc::now();
    let runtime = phone_outbound::runtime(state);
    match phone_outbound::call_approved(db, &runtime, http(), &from, to, purpose).await {
        Dial::Ringing { room } => Dialed::new(count, room, at).going(LOOK_AGAIN),
        Dial::NotReached(_) => Sent::NotStarted { reason: "event" },
        Dial::Refused(e) => refused(&e),
        Dial::Unknown(_) => Sent::Unknown,
    }
}

/// How a call is. `over`: its run has ended, so it is hung up and not made again.
pub(super) async fn look(
    state: &Arc<AppState>,
    owner: &str,
    effect_id: &str,
    action: &Value,
    external_ref: &str,
    over: bool,
) -> Result<Sent> {
    let db = &state.db;
    let Some(call) = Dialed::read(external_ref).filter(|d| !d.room.is_empty()) else {
        // Cut off while it was dialing.
        return Ok(Sent::Unknown);
    };
    let longest = TimeDelta::minutes(action["maxMinutes"].as_i64().unwrap_or(1));
    let known = voice_calls::progress(db, owner, &call.room)?;
    let now = Utc::now();
    let Some((known, end)) = known
        .as_ref()
        .and_then(|k| k.ended.as_ref().map(|end| (k, end)))
    else {
        let answered = known.as_ref().and_then(|k| k.picked_up);
        let too_long = now >= answered.unwrap_or(call.at + RING) + longest;
        if let Some(known) = known.as_ref().filter(|_| over || too_long) {
            hang_up(state, owner, action, &known.call_id).await;
        }
        if now >= call.at + longest + GIVE_UP {
            return Ok(Sent::Unknown);
        }
        return Ok(call.going(LOOK_AGAIN));
    };

    let outcome = outcome(known);
    match outcome {
        "unknown" => return Ok(Sent::Unknown),
        "failed" => {
            let why = "The call broke off because of a fault on our side.";
            return Ok(failed("step_failed", why));
        }
        "no_answer" => {
            let tries = action["tries"].as_i64().unwrap_or(1);
            let again = !over && call.number < tries && still_wanted(db, effect_id)?;
            let wait = end.at + BEFORE_SECOND_TRY - now;
            if again && wait > TimeDelta::zero() {
                let wait = wait.to_std().unwrap_or_default();
                return Ok(call.going(wait.max(Duration::from_secs(1))));
            }
            if again {
                return second_try(state, owner, effect_id, action, &call, known).await;
            }
        }
        _ if known.spoke && known.summary.is_none() && now < end.at + FOR_SUMMARY => {
            return Ok(call.going(LOOK_AGAIN));
        }
        _ => {}
    }
    Ok(ended(&call, outcome, known, call.number))
}

fn outcome(known: &Progress) -> &'static str {
    let end = known.ended.as_ref();
    let reason = end.map_or("", |e| e.reason.as_str());
    if known.voicemail {
        "voicemail"
    } else if !end.is_some_and(|e| e.answered) {
        "no_answer"
    } else {
        match reason {
            "voice_engine_error" | "failed" => "failed",
            "lost" => "unknown",
            _ => "answered",
        }
    }
}

fn ended(call: &Dialed, outcome: &str, known: &Progress, tries: i64) -> Sent {
    let (summary, follow_ups) = known.summary.clone().unwrap_or_default();
    let follow_ups = if follow_ups.is_array() {
        follow_ups
    } else {
        json!([])
    };
    let seconds = known.ended.as_ref().map_or(0, |e| e.duration_sec);
    Sent::Sent {
        external_ref: Some(call.write()),
        result: json!({
            "outcome": outcome, "summary": summary, "followUps": follow_ups,
            "durationSec": seconds, "tries": tries,
        }),
    }
}

/// The first try wasn't answered. That it rings again is written down before it does, so being cut
/// off now can't lead to a third try.
async fn second_try(
    state: &Arc<AppState>,
    owner: &str,
    effect_id: &str,
    action: &Value,
    first: &Dialed,
    known: &Progress,
) -> Result<Sent> {
    let count = first.number + 1;
    let next = Dialed::new(count, String::new(), Utc::now());
    if !effects::settle(&state.db, effect_id, &next.going(LOOK_AGAIN))? {
        return Ok(Sent::Unknown);
    }
    Ok(match ring(state, owner, action, count).await {
        // Nobody was called this time, so the first try is what happened.
        Sent::NotStarted { .. } | Sent::Failed { .. } => {
            ended(first, "no_answer", known, first.number)
        }
        other => other,
    })
}

/// The run goes on, and the yes is not older than it may be.
fn still_wanted(db: &DbHandle, effect_id: &str) -> Result<bool> {
    let found: Option<bool> = db
        .connect()?
        .query_row(
            "SELECT r.ended_at IS NULL AND a.valid_until > ?2
             FROM flow_effects e
             JOIN flow_runs r ON r.id = e.run_id
             JOIN flow_approvals a ON a.id = e.approval_id
             WHERE e.id = ?1 AND e.state = 'sending'",
            params![effect_id, store::stamp(Utc::now())],
            |r| r.get(0),
        )
        .optional()?;
    Ok(found.unwrap_or(false))
}

/// Ask for the end of a call. The call's own events say when it ended.
async fn hang_up(state: &Arc<AppState>, owner: &str, action: &Value, call_id: &str) {
    let asked = match number(&state.db, owner, action) {
        Ok(from) => phone_outbound::hang_up(&state.db, http(), &from, call_id).await,
        Err(e) => Err(e),
    };
    if let Err(e) = asked {
        tracing::warn!(
            why = e.sentence(),
            "could not hang up an automation's call yet"
        );
    }
}

fn text<'a>(action: &'a Value, key: &str) -> &'a str {
    action[key].as_str().unwrap_or_default()
}
