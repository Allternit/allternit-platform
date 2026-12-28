//! `plan` steps: one Gizzi Code session plans, helpers do the parts, and the session puts their
//! answers together (contract section 2.3).
//!
//! The helpers are started from here and not by the session itself: a helper that a session starts
//! gets none of the limits of that session. So every one of these sessions has the same rules
//! before its first turn: it reads, and it can't send, change an app, start an agent, or make,
//! change or run a task. What a plan finds out goes into a text, call or app step, which asks.
//!
//! Both limits hold whatever the plan says. When the time is up, or the step is stopped, this
//! future is dropped and with it every helper; the engine ends the session it was told about.

use super::driver::{
    failed, model_ref, read_answer, reads_note, tool_rules, turn_failed, turn_marker, with_reads,
    Loose, RealDriver,
};
use super::engine::{Job, OnSession, Outcome};
use super::refs;
use super::store::Result;
use super::types::{PlanStep, Reads};
use crate::agent_session_routes as sessions;
use crate::AppState;
use chrono::{Duration as Span, Utc};
use serde_json::{json, Value};
use std::sync::Arc;

/// Helpers at work at the same time.
const AT_ONCE: usize = 3;
const TITLE_MAX: usize = 120;
/// How much of one helper's answer is passed on and kept.
const ANSWER_MAX: usize = 12_000;

type Either<T> = std::result::Result<T, Outcome>;

/// Done: `{plan: […], result, reads}`. One entry of `plan` is `{title, ok, answer}`.
pub async fn run(
    state: &Arc<AppState>,
    job: &Job,
    step: &PlanStep,
    on_session: OnSession<'_>,
) -> Result<Outcome> {
    let end = job
        .deadline
        .min(Utc::now() + Span::minutes(step.max_minutes));
    let left = (end - Utc::now()).to_std().unwrap_or_default();
    let reads = match RealDriver::new(state.clone()).reads(job) {
        Ok(reads) => reads,
        Err(gone) => return Ok(gone),
    };
    let work = plan(state, job, step, reads, on_session);
    Ok(match tokio::time::timeout(left, work).await {
        Ok(Ok(outcome) | Err(outcome)) => with_reads(outcome, reads),
        Err(_) => Outcome::failed("timed_out", true),
    })
}

/// What every session of this step works with.
struct Work<'a> {
    state: &'a Arc<AppState>,
    job: &'a Job,
    brain: String,
    reads: Reads,
    rules: Value,
}

struct Part {
    title: String,
    task: String,
}

async fn plan(
    state: &Arc<AppState>,
    job: &Job,
    step: &PlanStep,
    reads: Reads,
    on_session: OnSession<'_>,
) -> Either<Outcome> {
    let driver = RealDriver::new(state.clone());
    let bot = step.bot_id.as_deref().filter(|b| !b.is_empty());
    let name = match bot {
        Some(bot) => Some(driver.usable_bot(&job.owner, bot)?),
        None => None,
    };
    let brain = driver.brain(job, || match bot {
        Some(bot) => driver.bot_brain(bot),
        None => {
            let (provider, model) = crate::default_model();
            Some(format!("{provider}/{model}"))
        }
    })?;
    if let Some(wait) = driver.held_up(&job.owner).await {
        return Err(wait);
    }
    let work = Work {
        state,
        job,
        brain,
        reads,
        rules: tool_rules(
            false,
            false,
            reads,
            &driver.app_tools_for(&job.owner, reads).await,
        ),
    };
    let main = work.open(bot.zip(name.as_deref()), &job.title).await?;
    if !on_session(main.id()) {
        return Err(failed("This step was stopped.", false));
    }
    let main = main.keep();

    let most = usize::try_from(step.max_helpers).unwrap_or(1).max(1);
    let answer = work
        .turn(&main, bot, &plan_prompt(job, step, reads, most))
        .await?;
    let parts = read_plan(&answer, most).map_err(|why| failed(why, true))?;

    let mut done: Vec<Either<String>> = Vec::with_capacity(parts.len());
    for some in parts.chunks(AT_ONCE) {
        let mut helpers = Vec::with_capacity(some.len());
        for part in some {
            helpers.push(work.helper(part));
        }
        done.extend(futures::future::join_all(helpers).await);
    }
    if done.iter().all(|d| d.is_err()) {
        if let Some(Err(why)) = done.into_iter().next() {
            return Err(why);
        }
        return Err(Outcome::failed("step_failed", true));
    }
    let entries: Vec<Value> = parts
        .iter()
        .zip(&done)
        .map(|(part, end)| {
            let (ok, answer) = match end {
                Ok(answer) => (true, answer.as_str()),
                Err(Outcome::Failed { message, .. } | Outcome::NeedsYou { message, .. }) => {
                    (false, message.as_str())
                }
                Err(_) => (false, "It didn't finish."),
            };
            json!({ "title": part.title, "ok": ok, "answer": answer })
        })
        .collect();
    let result = work.turn(&main, bot, &sum_prompt(&entries)).await?;
    Ok(Outcome::Done(
        json!({ "plan": entries, "result": result.trim() }),
    ))
}

impl Work<'_> {
    /// A session that already has its limits.
    async fn open(&self, bot: Option<(&str, &str)>, title: &str) -> Either<Loose> {
        let db = &self.state.db;
        let title = format!("{}: {title}", self.job.automation_name);
        let made = {
            let db = db.clone();
            let bot = bot.map(|(id, name)| (id.to_string(), name.to_string()));
            let dir = bot
                .as_ref()
                .and_then(|(id, _)| RealDriver::new(self.state.clone()).bot_folder(id));
            async move {
                match bot {
                    Some((id, name)) => {
                        sessions::create_bot_thread_session_in(
                            &db,
                            &id,
                            &name,
                            &title,
                            false,
                            None,
                            dir.as_deref(),
                        )
                        .await
                    }
                    None => sessions::create_plain_session(&db, &title, None, None).await,
                }
            }
        };
        let session = Loose::open(db, made).await.map_err(|e| failed(e, true))?;
        if crate::gateway_runner::is_vendor_session(db, session.id()) {
            return Err(failed(
                "This bot works in another company's app, so it can't plan here. Pick another bot.",
                false,
            ));
        }
        sessions::restrict_session(session.id(), self.rules.clone())
            .await
            .map_err(|e| failed(e, true))?;
        Ok(session)
    }

    async fn turn(&self, session: &str, bot: Option<&str>, text: &str) -> Either<String> {
        let db = &self.state.db;
        let brain = self.brain.as_str();
        let marker = turn_marker(self.job, brain);
        let answer = match bot {
            Some(bot) => {
                sessions::send_bot_turn_marked(db, session, bot, text, Some(brain), &marker).await
            }
            None => sessions::send_session_turn(db, session, text, &marker, model_ref(brain)).await,
        };
        answer.map_err(|e| turn_failed(&e))
    }

    /// One part, in a session of its own that ends with it.
    async fn helper(&self, part: &Part) -> Either<String> {
        let session = self.open(None, &part.title).await?;
        let text = format!(
            "You are a helper with one part of a bigger piece of work. Nobody is there to answer \
             questions. You can read files, but not send or change anything, and you can't make \
             or run tasks. {}\n{}\n\nYour part: {}\n\nEnd with everything you found out that the \
             others need. They see only your answer.",
            reads_note(self.reads),
            refs::DATA_NOTE,
            part.task
        );
        let answer = self.turn(session.id(), None, &text).await?;
        Ok(answer.trim().chars().take(ANSWER_MAX).collect())
    }
}

fn plan_prompt(job: &Job, step: &PlanStep, reads: Reads, most: usize) -> String {
    let mut text = format!(
        "[routine: {}]\nYou are planning the step \"{}\" of an automatic task. Nobody is there to \
         answer questions. You and your helpers can read files, but not send or change anything, \
         and you can't make or run tasks. If something has to be sent, prepare its words: a later \
         step sends it after your person says yes. This is true for all of you: {}\n{}\n\nThe \
         goal: {}",
        job.automation_name.replace([']', '\n'], " "),
        job.title,
        reads_note(reads),
        refs::DATA_NOTE,
        step.goal
    );
    if let Some(note) = &job.note {
        text.push_str("\n\nThis runs again. This is why:\n");
        text.push_str(&refs::as_data("why", note));
    }
    text.push_str(&format!(
        "\n\nSplit it into parts that can be done side by side, 1 to {most} of them, and no more \
         than it needs. One helper does each part and sees only what you write for it. Don't start \
         the work yet. End your answer with one JSON object and write nothing after it:\n\
         {{\"plan\": [{{\"title\": \"a few words\", \"task\": \"everything the helper has to \
         know\"}}]}}"
    ));
    text
}

fn sum_prompt(entries: &[Value]) -> String {
    let mut text = String::from(
        "Your helpers are done. Put their answers together into the result of this step. Say what \
         is missing if one of them didn't finish. Answer with the result only.",
    );
    text.push_str("\n\n");
    text.push_str(refs::DATA_NOTE);
    for entry in entries {
        let from = if entry["ok"] == true {
            "helper"
        } else {
            "helper that didn't finish"
        };
        let said = format!(
            "{}\n\n{}",
            entry["title"].as_str().unwrap_or_default(),
            entry["answer"].as_str().unwrap_or_default()
        );
        text.push_str("\n\n");
        text.push_str(&refs::as_data(from, &said));
    }
    text
}

/// The parts, never more than `most`: what is over goes to the last helper.
fn read_plan(answer: &str, most: usize) -> std::result::Result<Vec<Part>, String> {
    let found = read_answer(answer, &["plan".to_string()])?;
    let mut parts: Vec<Part> = Vec::new();
    for one in found["plan"].as_array().into_iter().flatten() {
        let task = one["task"].as_str().unwrap_or_default().trim();
        if task.is_empty() {
            continue;
        }
        if parts.len() == most {
            if let Some(last) = parts.last_mut() {
                last.task.push_str("\n\nAlso: ");
                last.task.push_str(task);
            }
            continue;
        }
        let title = one["title"].as_str().unwrap_or(task).trim();
        parts.push(Part {
            title: title.chars().take(TITLE_MAX).collect(),
            task: task.to_string(),
        });
    }
    if parts.is_empty() {
        return Err("The plan had no parts to do.".into());
    }
    Ok(parts)
}
