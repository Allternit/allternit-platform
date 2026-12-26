//! Waiting for an answer to the texts of an earlier step.
//!
//! The wait is over when everyone who was texted has answered, or when its time is up; then the
//! engine ends it with what is known. Someone the text never reached is not waited for.

use super::{own, BOT_NUMBER};
use crate::channel_phone::{self, phone_key};
use crate::db::DbHandle;
use crate::flow::engine::{self, Item, Job, Outcome};
use crate::flow::store::{self, Result, Work};
use crate::flow::types::Kind;
use crate::AppState;
use chrono::{DateTime, Utc};
use rusqlite::params;
use serde_json::{json, Value};
use std::sync::Arc;
use std::time::Duration;

const LOOK_AGAIN: Duration = Duration::from_secs(10);
const ASK_PHONE: Duration = Duration::from_secs(60);

struct Text {
    action: Value,
    sent_at: DateTime<Utc>,
}

impl Text {
    fn address(&self) -> &str {
        let to = self.action["to"].as_str();
        to.or(self.action["chatId"].as_str()).unwrap_or_default()
    }
}

pub(super) async fn look(state: &Arc<AppState>, job: &Job, of_step: &str) -> Result<Outcome> {
    let (work, texts) = {
        let conn = state.db.connect()?;
        let work = store::load(&conn, &job.owner, &job.run_id)?;
        (work, sent(&state.db, &job.run_id, of_step)?)
    };
    let (mut replies, mut quiet) = (Vec::new(), Vec::new());
    let mut every = LOOK_AGAIN;
    for text in &texts {
        let to = text.address();
        let reply = if text.action["from"] == BOT_NUMBER {
            to_bot(&state.db, text)?
        } else {
            every = ASK_PHONE;
            own::reply(job, &text.action, text.sent_at).await
        };
        match reply {
            Some((said, at)) => replies.push(json!({ "to": to, "text": said, "at": at })),
            None => quiet.push(to),
        }
    }
    let result = json!({
        "timedOut": false, "replied": !replies.is_empty(), "replies": replies,
        "unreplied": unreplied(&work, of_step, &quiet)?,
    });
    if quiet.is_empty() {
        return Ok(Outcome::Done(result));
    }
    Ok(Outcome::Waiting {
        reason: "event",
        message: "Waiting for a reply.".into(),
        check_after: every,
        partial: Some(result),
    })
}

/// What went out, once for each person: from the first text to them on, an answer counts.
fn sent(db: &DbHandle, run_id: &str, step_id: &str) -> Result<Vec<Text>> {
    let conn = db.connect()?;
    let rows = conn
        .prepare(
            "SELECT action, result, updated_at FROM flow_effects
             WHERE run_id = ?1 AND step_id = ?2 AND state = 'sent' ORDER BY rowid",
        )?
        .query_map(params![run_id, step_id], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, Option<String>>(1)?,
                r.get::<_, String>(2)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut texts: Vec<Text> = Vec::new();
    for (action, result, updated_at) in rows {
        let read = |text: &str| serde_json::from_str::<Value>(text).unwrap_or(Value::Null);
        let result = result.as_deref().map(read).unwrap_or(Value::Null);
        // A person who said that it went out left no time of sending.
        let at = result["sentAt"].as_str().unwrap_or(&updated_at);
        let text = Text {
            action: read(&action),
            sent_at: store::read_stamp(at).unwrap_or_else(Utc::now),
        };
        match texts.iter().position(|t| t.address() == text.address()) {
            Some(at) => texts[at].sent_at = texts[at].sent_at.min(text.sent_at),
            None => texts.push(text),
        }
    }
    Ok(texts)
}

/// The first text from this person to the bot's number since `text` went out.
fn to_bot(db: &DbHandle, text: &Text) -> Result<Option<(String, String)>> {
    let id = text.action["numberId"].as_str().unwrap_or_default();
    let Some(number) = channel_phone::number(db, id) else {
        return Ok(None);
    };
    let conn = db.connect()?;
    let rows = conn
        .prepare(
            "SELECT payload, occurred_at FROM bot_events
             WHERE bot_id = ?1 AND event_type = 'channel.message.received'
               AND json_extract(payload, '$.conversation') = ?2 ORDER BY seq",
        )?
        .query_map(
            params![number.bot_id, phone_key(&number.e164, text.address())],
            |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
        )?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows.into_iter().find_map(|(payload, at)| {
        let at = store::read_stamp(&at).filter(|at| *at > text.sent_at)?;
        let payload: Value = serde_json::from_str(&payload).ok()?;
        let said = payload["text"].as_str().unwrap_or_default().to_string();
        Some((said, store::stamp(at)))
    }))
}

/// The `forEach` items whose person said nothing, for a later step's `forEach`; without a `forEach`
/// one `{to}` for each.
fn unreplied(work: &Work, step_id: &str, quiet: &[&str]) -> Result<Vec<Value>> {
    if quiet.is_empty() {
        return Ok(Vec::new());
    }
    let mut out = Vec::new();
    for Item { value, kind } in engine::goes_of(work, step_id)? {
        let Kind::Text(step) = kind else { continue };
        let to: Vec<&str> = match (&step.to, &step.chat_id) {
            (Some(Value::Array(all)), _) => all.iter().filter_map(Value::as_str).collect(),
            (Some(to), _) => to.as_str().into_iter().collect(),
            (None, chat) => chat.as_deref().into_iter().collect(),
        };
        let mut missing = to.into_iter().filter(|to| quiet.contains(to));
        match value {
            Some(value) => out.extend(missing.next().map(|_| value)),
            None => out.extend(missing.map(|to| json!({ "to": to }))),
        }
    }
    Ok(out)
}
