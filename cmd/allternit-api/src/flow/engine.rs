//! Runs automation tasks (contract section 4).
//!
//! Every change goes through [`Engine::change`]: one transaction edits the run, then starts,
//! skips or ends whatever that makes possible. A step is claimed there (`running`, one more try)
//! before its work is spawned, and its result counts only while the step is still `running` on
//! that same try, so two ticks, a stop or a late answer can never run or finish a step twice.
//!
//! What a step does outside this file is behind [`Driver`]. B2b writes the real one; tests fake it.

use super::errors::{self, FlowError};
use super::refs::{self, Ctx, Missing};
use super::replay;
use super::store::{self, NewRun, Result, RunState, StepRow, StepState, Work};
use super::types::{
    AppStep, BotStep, CommandStep, Decide, Definition, DraftStep, FailAction, IfStep, IphoneStep,
    Kind, NoAnswer, Op, Pass, PlanStep, ReplayStep, Rule, Step, WaitStep,
};
use crate::db::DbHandle;
use async_trait::async_trait;
use chrono::{DateTime, Utc};
use futures::FutureExt;
use rusqlite::Transaction;
use serde_json::{json, Map, Value};
use std::collections::HashMap;
use std::panic::AssertUnwindSafe;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

/// Bot, code, command and plan steps working at the same time on this computer.
const HEAVY_AT_ONCE: usize = 4;
const TICK: Duration = Duration::from_secs(5);
const BUSY_RETRY: Duration = Duration::from_secs(5);
/// A look at what a `wait` waits for gets at least this long, also when its time is up.
const LOOK: Duration = Duration::from_secs(60);
/// After a start or a sleep: how long an unanswered question is kept open so that an answer given
/// on the account can arrive first (contract 6.5). `sync.rs` ends it early or makes it longer.
const ANSWERS_FIRST: Duration = Duration::from_secs(30);
/// A question is never kept open longer than an answer is valid.
const LONGEST_HOLD_HOURS: i64 = 24;
const BUSY: &str = "computer_busy";
const TIMER: &str = "timer";

// ─── The driver ────────────────────────────────────────────────────────────

/// How a step's work ended, or what it is held up by.
#[derive(Debug, Clone, PartialEq)]
pub enum Outcome {
    /// The step's result, `steps.<id>.*`.
    Done(Value),
    Failed {
        code: &'static str,
        message: String,
        /// `false`: trying again can't help, so `onFail: retry` is not used.
        retryable: bool,
    },
    /// Stop until the person does something. `reason` is one of contract 4.2.
    NeedsYou {
        reason: &'static str,
        message: String,
        approval_id: Option<String>,
    },
    /// Ask again after `check_after`. `computer_busy` gives the try back and has no time limit.
    Waiting {
        reason: &'static str,
        message: String,
        check_after: Duration,
        /// What is known so far; a `wait` that runs out of time ends with this.
        partial: Option<Value>,
    },
    /// It may have happened. Never tried again by itself.
    Unknown,
}

impl Outcome {
    /// A failure with the contract's own words for `code`.
    pub fn failed(code: &str, retryable: bool) -> Self {
        let error = FlowError::new(code);
        Self::Failed {
            code: error.code,
            message: error.message,
            retryable,
        }
    }

    fn question(message: String) -> Self {
        Self::NeedsYou {
            reason: "question",
            message,
            approval_id: None,
        }
    }
}

/// What every driver call knows about the step it works for.
#[derive(Debug, Clone)]
pub struct Job {
    pub owner: String,
    pub run_id: String,
    pub automation_id: String,
    pub automation_name: String,
    pub step_id: String,
    pub title: String,
    pub attempt: i64,
    /// A test run: nothing may be sent or written outside our own stores.
    pub test: bool,
    /// The step's own brain, else the definition's, else `None` for the computer's default.
    pub brain: Option<String>,
    /// Why this step runs again: the person's note, or what failed later on.
    pub note: Option<String>,
    pub deadline: DateTime<Utc>,
    /// For an `ask`: when its approval runs out (`ifNoAnswer: "stop"`), else `None`.
    pub expires_at: Option<DateTime<Utc>>,
    /// A person said yes to this step, through its `ask` step or its own question.
    pub approved: bool,
}

/// One go at a step with its references filled in; `value` is the `{{item}}` of a `forEach`.
#[derive(Debug, Clone)]
pub struct Item {
    pub value: Option<Value>,
    pub kind: Kind,
}

/// A step an approval is about, with everything it would do.
#[derive(Debug, Clone)]
pub struct Covered {
    pub step_id: String,
    pub title: String,
    pub items: Vec<Item>,
}

/// What became of a bot turn that was running when this computer stopped.
#[derive(Debug, Clone)]
pub enum Collected {
    Ended(Outcome),
    Busy,
    Gone,
}

/// Reports the session a step works in. `false`: the step was stopped meanwhile, end the session.
pub type OnSession<'a> = &'a (dyn Fn(&str) -> bool + Send + Sync);

/// The outside world. Futures may be dropped at any await when a step is stopped or runs out of
/// time, so a driver must not leave work behind that only the rest of its future would clean up.
#[async_trait]
pub trait Driver: Send + Sync + 'static {
    /// `bot`, or `code` when `code` is true. Done: `{text, <outputFields>…}`.
    async fn bot(
        &self,
        job: &Job,
        step: &BotStep,
        code: bool,
        on_session: OnSession<'_>,
    ) -> Outcome;
    /// Done: `{stdout, exitCode}`. A non-zero exit is `Failed`. Never called for a test run.
    async fn command(&self, job: &Job, step: &CommandStep) -> Outcome;
    /// `if` with `decide: "gizzi"`. Done: `{answer: "yes"|"no"}`.
    async fn decide(&self, job: &Job, step: &IfStep) -> Outcome;
    /// `true` only when this tool is known to change nothing.
    async fn app_is_read_only(&self, job: &Job, step: &AppStep) -> bool;
    /// Run a read-only tool. Done holds the bare output; the engine wraps it.
    async fn app_read(&self, job: &Job, step: &AppStep) -> Outcome;
    /// Done: `{passed}` once the checks have ended, `Waiting` until then.
    async fn github_checks(&self, job: &Job, repo: &str, git_ref: &str) -> Outcome;
    /// A turn left running by a restart: its result, still busy, or gone.
    async fn collect(&self, job: &Job, step: &BotStep, session_id: &str) -> Collected;
    /// End a session whose step was stopped.
    async fn abort(&self, owner: &str, session_id: &str);
    /// The run ended, or its step ran out of time, while something approved was going on: end a
    /// call and write down how each of them really ended.
    async fn left_going(&self, _owner: &str, _run_id: &str) {}

    // Later steps. The real driver passes these on to effects.rs, phone.rs, iphone.rs, replay.rs
    // and plan.rs. Until it does, each says honestly that it can't.

    /// Freeze what the covered steps would do and open one approval: `NeedsYou` with its id.
    async fn request_approval(&self, job: &Job, covered: &[Covered]) -> Result<Outcome> {
        let _ = (job, covered);
        Err(FlowError::new("not_available"))
    }
    /// Do what a person approved (`text`, `call`, `app`). `each`: the step has a `forEach`.
    async fn send(&self, job: &Job, items: &[Item], each: bool) -> Result<Outcome> {
        let _ = (job, items, each);
        Err(FlowError::new("not_available"))
    }
    /// Replies to the texts of `of_step`: Done, or `Waiting` with a `partial`.
    async fn replies(&self, job: &Job, of_step: &str) -> Result<Outcome> {
        let _ = (job, of_step);
        Err(FlowError::new("not_available"))
    }
    async fn iphone(&self, job: &Job, step: &IphoneStep) -> Result<Outcome> {
        let _ = (job, step);
        Err(FlowError::new("not_available"))
    }
    async fn replay(&self, job: &Job, step: &ReplayStep) -> Result<Outcome> {
        let _ = (job, step);
        Err(FlowError::new("not_available"))
    }
    async fn plan(&self, job: &Job, step: &PlanStep, on_session: OnSession<'_>) -> Result<Outcome> {
        let _ = (job, step, on_session);
        Err(FlowError::new("not_available"))
    }
}

// ─── The engine ────────────────────────────────────────────────────────────

#[derive(Clone)]
pub struct Engine {
    db: DbHandle,
    driver: Arc<dyn Driver>,
    heavy: Arc<Semaphore>,
    live: Arc<Mutex<HashMap<u64, Live>>>,
    next: Arc<AtomicU64>,
    /// Until this moment (Unix ms) no unanswered question runs out.
    hold_until: Arc<AtomicI64>,
}

/// Work going on in this process.
struct Live {
    run_id: String,
    step_id: String,
    task: tokio::task::AbortHandle,
    /// Something may be going out right now: let it finish and be recorded.
    sending: Arc<AtomicBool>,
}

enum Task {
    Items { items: Vec<Item>, each: bool },
    Approval(Vec<Covered>),
    Collect { step: BotStep, session_id: String },
}

struct Launch {
    job: Job,
    task: Task,
    permit: Option<OwnedSemaphorePermit>,
}

struct Halt {
    step_id: String,
    session_id: Option<String>,
}

/// What to do once the transaction is in: end old work first, then start new work.
#[derive(Default)]
struct Moves {
    halt: Vec<Halt>,
    launch: Vec<Launch>,
    /// Something approved is still going on and nobody waits for it any more.
    left_going: bool,
}

/// A claimed step either ends on the spot or needs work done.
enum Next {
    Now(Outcome),
    Start(Task),
}

impl Engine {
    pub fn new(db: DbHandle, driver: Arc<dyn Driver>) -> Self {
        Self {
            db,
            driver,
            heavy: Arc::new(Semaphore::new(HEAVY_AT_ONCE)),
            live: Arc::default(),
            next: Arc::default(),
            hold_until: Arc::default(),
        }
    }

    pub fn db(&self) -> &DbHandle {
        &self.db
    }

    /// Pick up what a restart left behind, then look every few seconds for steps whose time has
    /// come. Call once, at boot.
    pub fn start(&self) -> tokio::task::JoinHandle<()> {
        // A yes may be waiting on the account: only questions running out wait for it, not the rest.
        self.hold_questions(ANSWERS_FIRST);
        // Before this returns, so no request can start a step that then looks cut off.
        self.recover();
        let engine = self.clone();
        tokio::spawn(async move {
            let mut last = Utc::now();
            loop {
                tokio::time::sleep(TICK).await;
                let now = Utc::now();
                // The computer slept: the same as a start.
                if now - last > chrono_of(TICK * 6) {
                    engine.hold_questions(ANSWERS_FIRST);
                }
                last = now;
                if std::panic::catch_unwind(AssertUnwindSafe(|| engine.tick())).is_err() {
                    tracing::error!("an automation tick panicked");
                }
            }
        })
    }

    /// Keep unanswered questions open this much longer. Never shortens a hold.
    pub fn hold_questions(&self, by: Duration) {
        let until = (Utc::now() + chrono_of(by)).timestamp_millis();
        self.hold_until.fetch_max(until, Ordering::SeqCst);
    }

    /// The account's answers are in: a question may run out again.
    pub fn release_questions(&self) {
        self.hold_until.store(0, Ordering::SeqCst);
    }

    fn held_open(&self, row: &StepRow, now: DateTime<Utc>) -> bool {
        let longest = chrono::Duration::hours(LONGEST_HOLD_HOURS);
        now.timestamp_millis() < self.hold_until.load(Ordering::SeqCst)
            && row
                .wake_at
                .as_deref()
                .and_then(store::read_stamp)
                .is_some_and(|due| now < due + longest)
    }

    /// Move on every run that has something due. Safe to call from two places at once.
    pub fn tick(&self) {
        let now = store::stamp(Utc::now());
        for (owner, run_id) in self.unfinished(Some(&now)) {
            if let Err(e) = self.advance(&owner, &run_id) {
                tracing::warn!(%run_id, code = e.code, "could not move an automation run on");
            }
        }
    }

    fn unfinished(&self, due: Option<&str>) -> Vec<(String, String)> {
        store::unfinished(&self.db, due).unwrap_or_default()
    }

    fn advance(&self, owner: &str, run_id: &str) -> Result<()> {
        self.change(owner, run_id, |_, _, _| Ok(()))
    }

    // ── What people and starts do ──

    /// Start a run. `false`: this key was used before and its run is returned as it is now.
    pub fn start_run(&self, new: &NewRun) -> Result<(Value, bool)> {
        let (run_id, created) = store::create_run(&self.db, new)?;
        if created {
            self.advance(&new.owner, &run_id)?;
        }
        Ok((store::run_json(&self.db, &new.owner, &run_id)?, created))
    }

    /// Stop a run. An ended run is returned unchanged.
    pub fn stop(&self, owner: &str, run_id: &str) -> Result<Value> {
        self.change(owner, run_id, |tx, w, m| {
            if w.run.state.is_final() {
                return Ok(());
            }
            self.end(tx, w, RunState::Stopped, None, m)
        })?;
        store::run_json(&self.db, owner, run_id)
    }

    /// Delete a definition and stop the runs that were waiting for a yes nobody can give now.
    pub fn delete(&self, owner: &str, id: &str, version: i64) -> Result<()> {
        for run_id in store::delete(&self.db, owner, id, version)? {
            self.stop(owner, &run_id)?;
        }
        Ok(())
    }

    /// Try a held-up step again after the person fixed what was in the way.
    pub fn retry(&self, owner: &str, run_id: &str, step_id: &str) -> Result<Value> {
        self.change(owner, run_id, |tx, w, m| {
            let i = w.index(step_id)?;
            let row = &w.steps[i];
            let asks = matches!(reason(row), Some("approval" | "question"));
            if w.run.state.is_final()
                || row.state != StepState::NeedsYou
                || (asks && row.error.is_none())
            {
                return Err(FlowError::new("not_retryable"));
            }
            self.try_again(tx, w, i, m)
        })?;
        store::run_json(&self.db, owner, run_id)
    }

    /// Answer an `if` with `decide: "me"`, a plain question, or a failed step with `onFail: "ask"`
    /// (yes = try again, no = the run failed).
    pub fn answer(
        &self,
        owner: &str,
        run_id: &str,
        step_id: &str,
        yes: bool,
        note: Option<&str>,
    ) -> Result<Value> {
        self.change(owner, run_id, |tx, w, m| {
            let i = w.index(step_id)?;
            if w.run.state.is_final() || w.steps[i].state != StepState::NeedsYou {
                return Err(FlowError::new("already_resolved"));
            }
            if let Some(error) = w.steps[i].error.clone() {
                if yes {
                    return self.try_again(tx, w, i, m);
                }
                close(&mut w.steps[i], StepState::Failed);
                return self.end(tx, w, RunState::Failed, Some(error), m);
            }
            let result = match &w.def.steps[i].kind {
                Kind::If(s) if s.decide == Decide::Me => {
                    json!({ "answer": if yes { "yes" } else { "no" } })
                }
                Kind::Ask(a) if a.covers.is_empty() && yes => match note {
                    Some(note) => json!({ "answer": "approved", "note": note }),
                    None => json!({ "answer": "approved" }),
                },
                Kind::Ask(a) if a.covers.is_empty() => {
                    return self.end(tx, w, RunState::Stopped, None, m)
                }
                // An approval is answered on its review screen, never here.
                _ => return Err(FlowError::new("usage")),
            };
            finish(&mut w.steps[i], result);
            Ok(())
        })?;
        store::run_json(&self.db, owner, run_id)
    }

    /// The person says whether an unknown send went out.
    pub fn resolve_unknown(
        &self,
        owner: &str,
        run_id: &str,
        step_id: &str,
        went_out: bool,
    ) -> Result<Value> {
        self.change(owner, run_id, |tx, w, m| {
            let i = w.index(step_id)?;
            if w.run.state.is_final() || w.steps[i].state != StepState::ResultUnknown {
                return Err(FlowError::new("already_resolved"));
            }
            store::settle_unknown(tx, run_id, step_id, went_out)?;
            let kind = &w.def.steps[i].kind;
            let sends = matches!(
                kind,
                Kind::App(_) | Kind::Text(_) | Kind::Call(_) | Kind::Iphone(_) | Kind::Replay(_)
            );
            if went_out && (sends || store::has_approved(tx, run_id, step_id)?) {
                // `send` skips what is sent, goes on with the rest of the set under its yes, and
                // builds the result from all of it.
                give_back(&mut w.steps[i]);
                return Ok(());
            }
            if went_out {
                finish(
                    &mut w.steps[i],
                    json!({ "status": "sent", "confirmed": true }),
                );
                return Ok(());
            }
            let message = match kind {
                // Part of it may be done, and the person must know before saying yes again.
                Kind::Replay(_) => {
                    let so_far = replay::so_far(tx, run_id, step_id, w.steps[i].tries)?;
                    format!("You said this didn't all go through. {so_far}")
                }
                _ => "You said this didn't go out.".into(),
            };
            let outcome = Outcome::Failed {
                code: "step_failed",
                message,
                retryable: false,
            };
            self.apply(tx, w, i, outcome, m)
        })?;
        store::run_json(&self.db, owner, run_id)
    }

    /// For effects.rs only: a person said yes. `record` stores that (approval, effects, and the
    /// `jti` of a queued decision) in the same transaction, so a crash can't leave an answered
    /// approval beside a run that still asks. The stored approval is checked again here, so
    /// nothing gets past a question without a `flow_approvals` row that says `approved` for
    /// exactly the approval this step shows.
    pub fn approved(
        &self,
        owner: &str,
        run_id: &str,
        step_id: &str,
        note: Option<&str>,
        record: impl FnOnce(&Transaction<'_>) -> Result<()>,
    ) -> Result<()> {
        self.change(owner, run_id, |tx, w, _| {
            let i = w.index(step_id)?;
            // Rejection can finish the run and clear the approval before this turn gets the lock.
            if w.run.state.is_final() || w.steps[i].state != StepState::NeedsYou {
                return Err(FlowError::new("already_resolved"));
            }
            let approval = approval_of(&w.steps[i]).ok_or_else(|| FlowError::new("usage"))?;
            record(tx)?;
            if !store::is_approved(tx, w, &approval)? {
                return Err(FlowError::new("forbidden_caller"));
            }
            if w.def.steps[i].kind.is_ask() {
                let mut result = json!({ "answer": "approved" });
                if let Some(note) = note {
                    result["note"] = json!(note);
                }
                finish(&mut w.steps[i], result);
            } else {
                // The step asked for itself: the same try goes on, now with its yes.
                give_back(&mut w.steps[i]);
                w.steps[i].detail = Some(json!({ "approvalId": approval, "approved": true }));
            }
            Ok(())
        })
    }

    /// For effects.rs only: a person said no. `record` as in [`Engine::approved`].
    pub fn reject(
        &self,
        owner: &str,
        run_id: &str,
        step_id: &str,
        record: impl FnOnce(&Transaction<'_>) -> Result<()>,
    ) -> Result<()> {
        self.change(owner, run_id, |tx, w, m| {
            let i = w.index(step_id)?;
            if w.run.state.is_final() || w.steps[i].state != StepState::NeedsYou {
                return Err(FlowError::new("already_resolved"));
            }
            record(tx)?;
            self.end(tx, w, RunState::Stopped, None, m)
        })
    }

    /// For effects.rs only: the person sent the work back with a note. Uses one try of the step
    /// it goes back to. `record` as in [`Engine::approved`].
    pub fn send_back(
        &self,
        owner: &str,
        run_id: &str,
        step_id: &str,
        note: &str,
        record: impl FnOnce(&Transaction<'_>) -> Result<()>,
    ) -> Result<()> {
        self.change(owner, run_id, |tx, w, m| {
            let i = w.index(step_id)?;
            if w.run.state.is_final() || w.steps[i].state != StepState::NeedsYou {
                return Err(FlowError::new("already_resolved"));
            }
            let target = match &w.def.steps[i].kind {
                Kind::Ask(a) => a.send_back_to.clone(),
                _ => None,
            }
            .ok_or_else(|| FlowError::new("usage"))?;
            let t = w.index(&target)?;
            record(tx)?;
            if w.steps[t].tries >= w.def.steps[t].on_fail.max_tries {
                return self.end(tx, w, RunState::OutOfTries, Some(no_tries_left()), m);
            }
            if self.go_back(tx, w, &target, note, m)? {
                Ok(())
            } else {
                Err(FlowError::new("result_unknown"))
            }
        })
    }

    // ── One change to one run ──

    fn change<T>(
        &self,
        owner: &str,
        run_id: &str,
        edit: impl FnOnce(&Transaction<'_>, &mut Work, &mut Moves) -> Result<T>,
    ) -> Result<T> {
        let mut moves = Moves::default();
        let out = store::with_run(&self.db, owner, run_id, |tx, w| {
            let out = edit(tx, w, &mut moves)?;
            self.evaluate(tx, w, &mut moves)?;
            Ok(out)
        })?;
        self.carry_out(owner, run_id, moves);
        Ok(out)
    }

    /// Start, skip, wake and end steps until nothing changes any more.
    fn evaluate(&self, tx: &Transaction<'_>, w: &mut Work, m: &mut Moves) -> Result<()> {
        let now = Utc::now();
        let mut moved = true;
        while moved && !w.run.state.is_final() {
            moved = false;
            for i in 0..w.steps.len() {
                if w.run.state.is_final() {
                    break;
                }
                let due = w.steps[i]
                    .wake_at
                    .as_deref()
                    .and_then(store::read_stamp)
                    .is_some_and(|t| t <= now);
                let state = w.steps[i].state;
                match state {
                    StepState::Pending => match ready(w, i) {
                        Some(true) => self.begin(tx, w, i, m)?,
                        Some(false) => close(&mut w.steps[i], StepState::Skipped),
                        None => continue,
                    },
                    StepState::Waiting if due => self.wake(tx, w, i, m)?,
                    // An unanswered question that says "stop".
                    StepState::NeedsYou if due && !self.held_open(&w.steps[i], now) => {
                        store::cancel_unsent(tx, &w.run.id, None, "expired")?;
                        self.end(tx, w, RunState::Stopped, None, m)?;
                    }
                    _ => continue,
                }
                moved = true;
            }
        }
        if w.run.state.is_final() {
            return Ok(());
        }
        if w.steps
            .iter()
            .all(|s| matches!(s.state, StepState::Done | StepState::Skipped))
        {
            return self.end(tx, w, RunState::Done, None, m);
        }
        show(w);
        Ok(())
    }

    /// Claim a pending step: one more try.
    fn begin(&self, tx: &Transaction<'_>, w: &mut Work, i: usize, m: &mut Moves) -> Result<()> {
        let used: i64 = w.steps.iter().map(|s| s.tries).sum();
        if used >= w.def.limits.max_steps_per_run {
            return self.end(tx, w, RunState::OutOfTries, Some(no_tries_left()), m);
        }
        let Some(permit) = self.permit(&w.def.steps[i].kind) else {
            hold(&mut w.steps[i]);
            return Ok(());
        };
        let row = &mut w.steps[i];
        row.tries += 1;
        row.started_at = Some(store::stamp(Utc::now()));
        self.go(tx, w, i, permit, m)
    }

    /// Look again at a waiting step whose time has come. The try stays the same.
    fn wake(&self, tx: &Transaction<'_>, w: &mut Work, i: usize, m: &mut Moves) -> Result<()> {
        // It never began: the computer was busy.
        if w.steps[i].started_at.is_none() {
            return self.begin(tx, w, i, m);
        }
        if reason(&w.steps[i]) == Some(TIMER) {
            finish(&mut w.steps[i], json!({ "timedOut": false }));
            return Ok(());
        }
        if Utc::now() >= deadline(&w.def.steps[i], &w.steps[i]) {
            // What it waits for may have come in time, while this computer was asleep or between
            // two looks. `apply` ends the step after this look, whatever it finds.
            if waits_for_event(&w.def.steps[i].kind) {
                let detail = w.steps[i].detail.get_or_insert_with(|| json!({}));
                detail["last"] = json!(true);
                return self.go(tx, w, i, None, m);
            }
            // Something handed over and never heard of again, like a call, did not simply fail.
            m.left_going |= store::has_sending(tx, &w.run.id)?;
            if store::lose_sending(tx, &w.run.id, &w.steps[i].step_id)? {
                return self.apply(tx, w, i, Outcome::Unknown, m);
            }
            // Nobody can say how far a replay got.
            let again = !matches!(w.def.steps[i].kind, Kind::Replay(_));
            return self.apply(tx, w, i, Outcome::failed("timed_out", again), m);
        }
        let Some(permit) = self.permit(&w.def.steps[i].kind) else {
            w.steps[i].wake_at = Some(after(BUSY_RETRY));
            return Ok(());
        };
        self.go(tx, w, i, permit, m)
    }

    /// `None`: a heavy step, and this computer has enough of them. `Some(None)`: a light step.
    fn permit(&self, kind: &Kind) -> Option<Option<OwnedSemaphorePermit>> {
        if !kind.heavy() {
            return Some(None);
        }
        self.heavy.clone().try_acquire_owned().ok().map(Some)
    }

    /// The step is claimed: mark it running and end it on the spot or line its work up.
    fn go(
        &self,
        tx: &Transaction<'_>,
        w: &mut Work,
        i: usize,
        permit: Option<OwnedSemaphorePermit>,
        m: &mut Moves,
    ) -> Result<()> {
        let row = &mut w.steps[i];
        row.state = StepState::Running;
        row.error = None;
        row.wake_at = None;
        row.ended_at = None;
        match next(w, i) {
            Ok(Next::Start(task)) => {
                m.launch.push(Launch {
                    job: job(w, i),
                    task,
                    permit,
                });
                Ok(())
            }
            Ok(Next::Now(outcome)) | Err(outcome) => self.apply(tx, w, i, outcome, m),
        }
    }

    /// Put an outcome on a step.
    fn apply(
        &self,
        tx: &Transaction<'_>,
        w: &mut Work,
        i: usize,
        outcome: Outcome,
        m: &mut Moves,
    ) -> Result<()> {
        let step = w.def.steps[i].clone();
        let row = &mut w.steps[i];
        let outcome = match outcome {
            Outcome::Done(result) => Outcome::Done(result),
            // The last look found no end: the time is up, with whatever is known by now.
            other if last_look(row) => {
                if let Outcome::Waiting {
                    partial: Some(partial),
                    ..
                } = other
                {
                    row.detail = Some(json!({ "partial": partial }));
                }
                Outcome::failed("timed_out", false)
            }
            other => other,
        };
        match outcome {
            Outcome::Done(result) => finish(row, result),
            Outcome::Failed {
                code: "timed_out", ..
            } if matches!(step.kind, Kind::Wait(_)) => {
                let result = out_of_time(&step.kind, row.detail.as_ref());
                finish(row, result);
            }
            Outcome::Failed {
                code,
                message,
                retryable,
            } => return self.fail(tx, w, i, &step, code, message, retryable, m),
            Outcome::NeedsYou {
                reason,
                message,
                approval_id,
            } => {
                let mut detail = json!({ "reason": reason, "message": message });
                if let Some(id) = approval_id {
                    detail["approvalId"] = json!(id);
                } else {
                    keep_yes(row, &mut detail);
                }
                row.wake_at = expiry(&step, row).map(store::stamp);
                row.state = StepState::NeedsYou;
                row.detail = Some(detail);
            }
            Outcome::Waiting {
                reason,
                message,
                check_after,
                partial,
            } => {
                let mut wake = Utc::now() + chrono_of(check_after);
                let mut detail = json!({ "reason": reason, "message": message });
                if reason == TIMER {
                    detail["until"] = json!(store::stamp(wake));
                } else if reason != BUSY {
                    let end = deadline(&step, row);
                    detail["until"] = json!(store::stamp(end));
                    wake = wake.min(end);
                }
                if let Some(partial) = partial {
                    detail["partial"] = partial;
                }
                keep_yes(row, &mut detail);
                if reason == BUSY {
                    give_back(row);
                }
                row.state = StepState::Waiting;
                row.detail = Some(detail);
                row.wake_at = Some(store::stamp(wake));
            }
            Outcome::Unknown => {
                store::lose_sending(tx, &w.run.id, &step.id)?;
                let mut detail = json!({});
                keep_yes(row, &mut detail);
                row.detail = has_yes(row).then_some(detail);
                row.state = StepState::ResultUnknown;
                let mut message = errors::message("result_unknown").to_string();
                if matches!(step.kind, Kind::Replay(_)) {
                    let so_far = replay::so_far(tx, &w.run.id, &step.id, row.tries)?;
                    message = format!("{message} {so_far}");
                }
                row.error = Some(json!({ "code": "result_unknown", "message": message }));
            }
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn fail(
        &self,
        tx: &Transaction<'_>,
        w: &mut Work,
        i: usize,
        step: &Step,
        code: &str,
        message: String,
        retryable: bool,
        m: &mut Moves,
    ) -> Result<()> {
        let error = json!({ "code": code, "message": message });
        let row = &mut w.steps[i];
        if row.session_id.is_some() {
            m.halt.push(Halt {
                step_id: step.id.clone(),
                session_id: row.session_id.take(),
            });
        }
        row.error = Some(error.clone());
        match step.on_fail.action {
            FailAction::Retry if retryable => {
                if row.tries >= step.on_fail.max_tries {
                    close(row, StepState::Failed);
                    return self.end(tx, w, RunState::OutOfTries, Some(error), m);
                }
                let target = step.on_fail.go_to.as_deref().unwrap_or(&step.id);
                let note = format!("\"{}\" didn't work: {message}", step.title);
                if self.go_back(tx, w, target, &note, m)? {
                    return Ok(());
                }
            }
            FailAction::Ask => {
                row.state = StepState::NeedsYou;
                row.wake_at = None;
                row.detail = Some(json!({
                    "reason": "question",
                    "message": format!("{message} Try again?"),
                }));
                return Ok(());
            }
            _ => {}
        }
        close(&mut w.steps[i], StepState::Failed);
        self.end(tx, w, RunState::Failed, Some(error), m)
    }

    /// The person wants another go. After a failed send the old yes is used up, so the step that
    /// asked asks again.
    fn try_again(&self, tx: &Transaction<'_>, w: &mut Work, i: usize, m: &mut Moves) -> Result<()> {
        let step = &w.def.steps[i];
        if w.steps[i].error.is_some() {
            let target = step.id.clone();
            return if self.go_back(tx, w, &target, "", m)? {
                Ok(())
            } else {
                Err(FlowError::new("not_retryable"))
            };
        }
        let yes = has_yes(&w.steps[i]).then(|| w.steps[i].detail.clone());
        reset(&mut w.steps[i]);
        w.steps[i].detail = yes.flatten();
        Ok(())
    }

    /// Run `target` and everything after it again. If one of them needed a yes, the step that
    /// asked for it runs again too: a yes is never used twice. `false`, with nothing changed: one
    /// of them is sending or may have sent something.
    fn go_back(
        &self,
        tx: &Transaction<'_>,
        w: &mut Work,
        target: &str,
        note: &str,
        m: &mut Moves,
    ) -> Result<bool> {
        let mut ids = w.def.with_descendants(target);
        loop {
            let asker = ids
                .iter()
                .filter_map(|id| w.def.asker_of(id))
                .map(|a| a.id.clone())
                .find(|a| !ids.contains(a));
            let Some(asker) = asker else { break };
            for id in w.def.with_descendants(&asker) {
                if !ids.contains(&id) {
                    ids.push(id);
                }
            }
        }
        let unknown = w
            .steps
            .iter()
            .any(|s| s.state == StepState::ResultUnknown && ids.contains(&s.step_id));
        if unknown || store::unsettled(tx, &w.run.id, &ids)? {
            return Ok(false);
        }
        store::cancel_unsent(tx, &w.run.id, Some(&ids), "cancelled")?;
        for row in w.steps.iter_mut().filter(|s| ids.contains(&s.step_id)) {
            halt(row, m);
            reset(row);
            if row.step_id == target && !note.is_empty() {
                row.note = Some(note.to_string());
            }
        }
        Ok(true)
    }

    /// End the run. Steps still at work are stopped; one that may have sent something stays
    /// `result_unknown`, because that is still true.
    fn end(
        &self,
        tx: &Transaction<'_>,
        w: &mut Work,
        state: RunState,
        error: Option<Value>,
        m: &mut Moves,
    ) -> Result<()> {
        store::cancel_unsent(tx, &w.run.id, None, "cancelled")?;
        for row in &mut w.steps {
            match row.state {
                StepState::Running | StepState::Waiting | StepState::NeedsYou => {
                    halt(row, m);
                    close(row, StepState::Stopped);
                }
                StepState::Pending if state == RunState::Stopped => {
                    close(row, StepState::Stopped);
                }
                _ => {}
            }
        }
        // Nothing lined up in this same change may start any more.
        m.launch.clear();
        m.left_going |= store::has_sending(tx, &w.run.id)?;
        let now = store::stamp(Utc::now());
        w.run.state = state;
        w.run.needs_you = None;
        w.run.waiting = None;
        w.run.error = error;
        w.run.started_at.get_or_insert_with(|| now.clone());
        w.run.ended_at = Some(now);
        store::count_result(tx, w)
    }

    // ── Work outside the transaction ──

    fn live(&self) -> MutexGuard<'_, HashMap<u64, Live>> {
        self.live.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn carry_out(&self, owner: &str, run_id: &str, moves: Moves) {
        for old in moves.halt {
            self.live().retain(|_, l| {
                let this = l.run_id == run_id && l.step_id == old.step_id;
                if this && !l.sending.load(Ordering::SeqCst) {
                    l.task.abort();
                }
                !this
            });
            if let Some(session) = old.session_id {
                let (driver, owner) = (self.driver.clone(), owner.to_string());
                tokio::spawn(async move { driver.abort(&owner, &session).await });
            }
        }
        if moves.left_going {
            let driver = self.driver.clone();
            let (owner, run_id) = (owner.to_string(), run_id.to_string());
            tokio::spawn(async move { driver.left_going(&owner, &run_id).await });
        }
        for launch in moves.launch {
            let id = self.next.fetch_add(1, Ordering::Relaxed);
            let sending = Arc::new(AtomicBool::new(false));
            let step_id = launch.job.step_id.clone();
            // Held while spawning, so the work can't end before it is listed.
            let mut live = self.live();
            let task = tokio::spawn(self.clone().work(launch, id, sending.clone()));
            live.insert(
                id,
                Live {
                    run_id: run_id.to_string(),
                    step_id,
                    task: task.abort_handle(),
                    sending,
                },
            );
        }
    }

    /// Do one step's work and hand in the result.
    async fn work(self, launch: Launch, id: u64, sending: Arc<AtomicBool>) {
        let Launch { job, task, permit } = launch;
        let work = AssertUnwindSafe(self.perform(&job, &task, &sending)).catch_unwind();
        let ended = if matches!(task, Task::Collect { .. }) {
            // Finished work is collected before any time limit counts.
            Some(work.await)
        } else {
            let mut left = (job.deadline - Utc::now()).to_std().unwrap_or_default();
            if matches!(&task, Task::Items { items, .. }
                if items.iter().any(|i| waits_for_event(&i.kind)))
            {
                left = left.max(LOOK);
            }
            tokio::time::timeout(left, work).await.ok()
        };
        let maybe_sent = sending.load(Ordering::SeqCst);
        let outcome = match ended {
            Some(Ok(outcome)) => outcome,
            _ if maybe_sent => Outcome::Unknown,
            Some(Err(_)) => {
                tracing::error!(run_id = %job.run_id, "an automation step panicked");
                Outcome::failed("internal", true)
            }
            None => {
                let replay = matches!(&task, Task::Items { items, .. }
                    if items.iter().any(|i| matches!(i.kind, Kind::Replay(_))));
                Outcome::failed("timed_out", !replay)
            }
        };
        drop(permit);
        self.live().remove(&id);
        for pause in [1, 5, 30, 0] {
            match self.settle(&job, outcome.clone()) {
                Ok(()) => break,
                Err(e) => {
                    tracing::warn!(
                        run_id = %job.run_id,
                        code = e.code,
                        "could not save a step result"
                    )
                }
            }
            tokio::time::sleep(Duration::from_secs(pause)).await;
        }
    }

    /// Save a result, unless the step was stopped or started over in the meantime.
    fn settle(&self, job: &Job, outcome: Outcome) -> Result<()> {
        self.change(&job.owner, &job.run_id, |tx, w, m| {
            let i = w.index(&job.step_id)?;
            let row = &w.steps[i];
            if row.state != StepState::Running || row.tries != job.attempt {
                // Stopped meanwhile. What was going out is still unknown.
                if outcome == Outcome::Unknown {
                    store::lose_sending(tx, &job.run_id, &job.step_id)?;
                }
                return Ok(());
            }
            self.apply(tx, w, i, outcome, m)
        })
    }

    async fn perform(&self, job: &Job, task: &Task, sending: &AtomicBool) -> Outcome {
        let (items, each) = match task {
            Task::Items { items, each } => (items, *each),
            Task::Approval(covered) => return self.ask_for_yes(job, covered).await,
            Task::Collect { step, session_id } => return self.collect(job, step, session_id).await,
        };
        let on_session = |session: &str| {
            store::set_session(
                &self.db,
                &job.owner,
                &job.run_id,
                &job.step_id,
                job.attempt,
                session,
            )
            .unwrap_or(false)
        };
        let Some(first) = items.first() else {
            return Outcome::Done(json!({ "items": [] }));
        };
        let answer = match &first.kind {
            Kind::Bot(s) => return self.driver.bot(job, s, false, &on_session).await,
            Kind::Code(s) => return self.driver.bot(job, s, true, &on_session).await,
            Kind::Command(s) => return self.driver.command(job, s).await,
            Kind::If(s) => return self.driver.decide(job, s).await,
            Kind::App(s) => return self.app(job, s, items, each, sending).await,
            Kind::Draft(_) => self.drafts(job, items, each),
            Kind::Wait(w) => match w.event.as_ref().map(|e| (e, e.kind.as_str())) {
                Some((e, "github_checks")) => {
                    return self
                        .driver
                        .github_checks(
                            job,
                            e.repo.as_deref().unwrap_or_default(),
                            e.git_ref.as_deref().unwrap_or_default(),
                        )
                        .await
                }
                Some((e, _)) => {
                    self.driver
                        .replies(job, e.of_step.as_deref().unwrap_or_default())
                        .await
                }
                None => Err(FlowError::new("internal")),
            },
            Kind::Text(_) | Kind::Call(_) if !job.approved => Err(FlowError::new("internal")),
            Kind::Text(_) | Kind::Call(_) => {
                sending.store(true, Ordering::SeqCst);
                self.driver.send(job, items, each).await
            }
            Kind::Iphone(s) => {
                // Without a yes it only reads, opens or asks.
                sending.store(job.approved, Ordering::SeqCst);
                self.driver.iphone(job, s).await
            }
            Kind::Replay(s) => {
                sending.store(job.approved, Ordering::SeqCst);
                self.driver.replay(job, s).await
            }
            Kind::Plan(s) => self.driver.plan(job, s, &on_session).await,
            Kind::All(_) | Kind::Ask(_) => Err(FlowError::new("internal")),
        };
        or_failed(answer)
    }

    /// Reads run one after the other; the first that doesn't end well decides for the step.
    /// Everything else is a write and needs a yes first.
    async fn app(
        &self,
        job: &Job,
        step: &AppStep,
        items: &[Item],
        each: bool,
        sending: &AtomicBool,
    ) -> Outcome {
        if !self.driver.app_is_read_only(job, step).await {
            if job.approved {
                sending.store(true, Ordering::SeqCst);
                return match or_failed(self.driver.send(job, items, each).await) {
                    // `onFail: retry` is for reads. A write goes again only when a person says so.
                    Outcome::Failed { code, message, .. } => Outcome::Failed {
                        code,
                        message,
                        retryable: false,
                    },
                    other => other,
                };
            }
            let covered = Covered {
                step_id: job.step_id.clone(),
                title: job.title.clone(),
                items: items.to_vec(),
            };
            return self.ask_for_yes(job, &[covered]).await;
        }
        let mut outputs = Vec::with_capacity(items.len());
        for item in items {
            let Kind::App(s) = &item.kind else { continue };
            match self.driver.app_read(job, s).await {
                Outcome::Done(output) if each => {
                    outputs.push(json!({ "item": item.value, "output": output }))
                }
                Outcome::Done(output) => return Outcome::Done(json!({ "output": output })),
                other => return other,
            }
        }
        Outcome::Done(json!({ "items": outputs }))
    }

    /// Without a way to ask, the step still stops here and nothing goes out.
    async fn ask_for_yes(&self, job: &Job, covered: &[Covered]) -> Outcome {
        match self.driver.request_approval(job, covered).await {
            Ok(outcome) => outcome,
            Err(e) if e.code == "not_available" => Outcome::NeedsYou {
                reason: "approval",
                message: "This needs your yes, and Allternit on this computer can't ask for it \
                          yet. Nothing was sent."
                    .into(),
                approval_id: None,
            },
            Err(e) => or_failed(Err(e)),
        }
    }

    /// Drafts stay in our own store, so test runs keep them too.
    fn drafts(&self, job: &Job, items: &[Item], each: bool) -> Result<Outcome> {
        let drafts: Vec<DraftStep> = items
            .iter()
            .filter_map(|i| match &i.kind {
                Kind::Draft(d) => Some(d.clone()),
                _ => None,
            })
            .collect();
        let ids = store::save_drafts(&self.db, &job.owner, &job.run_id, &job.step_id, &drafts)?;
        if !each {
            let id = ids.first();
            let text = drafts.first().map(|d| &d.body);
            return Ok(Outcome::Done(json!({ "draftId": id, "text": text })));
        }
        let rows: Vec<Value> = items
            .iter()
            .zip(&drafts)
            .zip(&ids)
            .map(|((item, d), id)| {
                json!({ "item": item.value, "draftId": id, "to": d.to, "text": d.body })
            })
            .collect();
        Ok(Outcome::Done(json!({ "items": rows })))
    }

    async fn collect(&self, job: &Job, step: &BotStep, session_id: &str) -> Outcome {
        loop {
            let look = self.driver.collect(job, step, session_id);
            match tokio::time::timeout(Duration::from_secs(60), look).await {
                Ok(Collected::Ended(outcome)) => return outcome,
                Ok(Collected::Gone) => return interrupted(),
                Ok(Collected::Busy) | Err(_) if Utc::now() >= job.deadline => {
                    return Outcome::failed("timed_out", true)
                }
                Ok(Collected::Busy) | Err(_) => tokio::time::sleep(TICK).await,
            }
        }
    }

    // ── After a restart ──

    /// Nothing is running yet, so every `running` step was cut off (contract 4.4). Call before the
    /// first [`Engine::tick`], and only then.
    pub fn recover(&self) {
        if let Err(e) = store::lose_ended_sending(&self.db) {
            tracing::warn!(
                code = e.code,
                "could not settle sends of ended automation runs"
            );
        }
        for (owner, run_id) in self.unfinished(None) {
            let done = self.change(&owner, &run_id, |tx, w, m| {
                // Its task was deleted, and this computer stopped before `delete` got to the run.
                let mut called_off = false;
                for row in w.steps.iter().filter(|s| s.state == StepState::NeedsYou) {
                    if let Some(id) = approval_of(row) {
                        called_off |= store::is_called_off(tx, w, &id)?;
                    }
                }
                for i in 0..w.steps.len() {
                    if w.steps[i].state == StepState::Running {
                        self.recover_step(tx, w, i, m)?;
                    }
                }
                if called_off && !w.run.state.is_final() {
                    return self.end(tx, w, RunState::Stopped, None, m);
                }
                Ok(())
            });
            if let Err(e) = done {
                tracing::warn!(%run_id, code = e.code, "could not reopen an automation run");
            }
        }
    }

    fn recover_step(
        &self,
        tx: &Transaction<'_>,
        w: &mut Work,
        i: usize,
        m: &mut Moves,
    ) -> Result<()> {
        if store::lose_sending(tx, &w.run.id, &w.steps[i].step_id)? {
            return self.apply(tx, w, i, Outcome::Unknown, m);
        }
        let kind = w.def.steps[i].kind.clone();
        if !job(w, i).approved {
            // It may have been about to ask; the next go asks afresh.
            let mut ids = vec![w.steps[i].step_id.clone()];
            if let Kind::Ask(ask) = &kind {
                ids.extend(ask.covers.iter().cloned());
            }
            store::cancel_unsent(tx, &w.run.id, Some(&ids), "cancelled")?;
        }
        let session = w.steps[i].session_id.clone();
        match (&kind, session) {
            (Kind::Bot(step) | Kind::Code(step), Some(session_id)) => {
                let step = step.clone();
                m.launch.push(Launch {
                    job: job(w, i),
                    task: Task::Collect { step, session_id },
                    permit: None,
                });
            }
            // Only the look was cut off. Its time began before it and goes on.
            (Kind::Wait(_), _) => {
                let row = &mut w.steps[i];
                row.state = StepState::Waiting;
                row.wake_at = Some(store::stamp(Utc::now()));
            }
            // Nothing outside changed, or the effect rows say it never began: once more.
            (
                Kind::If(_)
                | Kind::All(_)
                | Kind::Ask(_)
                | Kind::Draft(_)
                | Kind::App(_)
                | Kind::Text(_)
                | Kind::Call(_)
                | Kind::Iphone(_),
                _,
            ) => give_back(&mut w.steps[i]),
            _ => return self.apply(tx, w, i, interrupted(), m),
        }
        Ok(())
    }
}

// ─── Small moves on one step ───────────────────────────────────────────────

fn reason(row: &StepRow) -> Option<&str> {
    row.detail.as_ref()?.get("reason")?.as_str()
}

fn approval_of(row: &StepRow) -> Option<String> {
    let id = row.detail.as_ref()?.get("approvalId")?.as_str()?;
    Some(id.to_string())
}

/// The step asked for itself and a person said yes ([`Engine::approved`] writes this).
fn has_yes(row: &StepRow) -> bool {
    row.detail.as_ref().is_some_and(|d| d["approved"] == true)
}

fn keep_yes(row: &StepRow, detail: &mut Value) {
    if has_yes(row) {
        detail["approvalId"] = json!(approval_of(row));
        detail["approved"] = json!(true);
    }
}

/// This go at a `wait` began after its time was up ([`Engine::wake`] writes this).
fn last_look(row: &StepRow) -> bool {
    row.detail.as_ref().is_some_and(|d| d["last"] == true)
}

fn waits_for_event(kind: &Kind) -> bool {
    matches!(kind, Kind::Wait(WaitStep { event: Some(_), .. }))
}

fn close(row: &mut StepRow, state: StepState) {
    row.state = state;
    row.detail = None;
    row.wake_at = None;
    row.ended_at = Some(store::stamp(Utc::now()));
}

fn finish(row: &mut StepRow, result: Value) {
    close(row, StepState::Done);
    row.result = Some(result);
    row.error = None;
}

/// Back to the start; only the number of tries is kept.
fn reset(row: &mut StepRow) {
    *row = StepRow {
        step_id: std::mem::take(&mut row.step_id),
        state: StepState::Pending,
        tries: row.tries,
        result: None,
        error: None,
        detail: None,
        wake_at: None,
        session_id: None,
        note: None,
        started_at: None,
        ended_at: None,
    };
}

/// Pending again as if this try had not begun. A yes it already has is kept.
fn give_back(row: &mut StepRow) {
    let (note, detail) = (row.note.take(), has_yes(row).then(|| row.detail.take()));
    reset(row);
    row.note = note;
    row.detail = detail.flatten();
    row.tries = (row.tries - 1).max(0);
}

/// Not begun: this computer has enough to do.
fn hold(row: &mut StepRow) {
    let message = "Your computer is busy. This starts soon.";
    row.state = StepState::Waiting;
    row.detail = Some(json!({ "reason": BUSY, "message": message }));
    row.wake_at = Some(after(BUSY_RETRY));
}

/// List a step's work to be ended, if it has any.
fn halt(row: &mut StepRow, m: &mut Moves) {
    if row.state == StepState::Running || row.session_id.is_some() {
        // It may have been lined up in this same change.
        m.launch.retain(|l| l.job.step_id != row.step_id);
        // A finished step's session has nothing left to end.
        let session = row.session_id.take();
        m.halt.push(Halt {
            step_id: row.step_id.clone(),
            session_id: session.filter(|_| row.state != StepState::Done),
        });
    }
}

fn chrono_of(d: Duration) -> chrono::Duration {
    chrono::Duration::from_std(d).unwrap_or_else(|_| chrono::Duration::days(7))
}

fn after(d: Duration) -> String {
    store::stamp(Utc::now() + chrono_of(d))
}

fn began(row: &StepRow) -> DateTime<Utc> {
    row.started_at
        .as_deref()
        .and_then(store::read_stamp)
        .unwrap_or_else(Utc::now)
}

fn deadline(step: &Step, row: &StepRow) -> DateTime<Utc> {
    began(row) + step.timeout()
}

/// When an unanswered `ask` stops the run.
fn expiry(step: &Step, row: &StepRow) -> Option<DateTime<Utc>> {
    match &step.kind {
        Kind::Ask(a) if a.if_no_answer == NoAnswer::Stop => {
            Some(began(row) + chrono::Duration::hours(a.stop_after_hours))
        }
        _ => None,
    }
}

fn no_tries_left() -> Value {
    json!({ "code": "step_failed", "message": "This ran as many steps as it may." })
}

fn interrupted() -> Outcome {
    Outcome::NeedsYou {
        reason: "interrupted",
        message: "Your computer stopped during this step. Check it, then try again.".into(),
        approval_id: None,
    }
}

fn or_failed(answer: Result<Outcome>) -> Outcome {
    answer.unwrap_or_else(|e| Outcome::Failed {
        code: e.code,
        message: e.message,
        retryable: false,
    })
}

/// How a `wait` for something that didn't come ends.
fn out_of_time(kind: &Kind, detail: Option<&Value>) -> Value {
    let reply = matches!(kind, Kind::Wait(WaitStep { event: Some(e), .. }) if e.kind == "reply");
    let mut result = match detail.and_then(|d| d.get("partial")) {
        Some(Value::Object(partial)) => partial.clone(),
        _ if reply => {
            let mut none = Map::new();
            none.insert("replied".into(), json!(false));
            none.insert("replies".into(), json!([]));
            none.insert("unreplied".into(), json!([]));
            none
        }
        _ => Map::new(),
    };
    result.insert("timedOut".into(), json!(true));
    Value::Object(result)
}

// ─── Reading the run ───────────────────────────────────────────────────────

fn row_of<'w>(w: &'w Work, id: &str) -> Option<&'w StepRow> {
    w.steps.iter().find(|s| s.step_id == id)
}

/// `Some(true)`: run it. `Some(false)`: skip it. `None`: not yet.
fn ready(w: &Work, i: usize) -> Option<bool> {
    let step = &w.def.steps[i];
    if step.after.is_empty() {
        return Some(true);
    }
    let mut finished = false;
    for id in &step.after {
        match row_of(w, id)?.state {
            StepState::Done => finished = true,
            StepState::Skipped => {}
            _ => return None,
        }
    }
    // Nobody was asked about this text or call, so it can't go out.
    let not_asked = step.kind.sends()
        && w.def
            .asker_of(&step.id)
            .and_then(|a| row_of(w, &a.id))
            .is_some_and(|a| a.state == StepState::Skipped);
    let taken = step.branch.as_ref().is_none_or(|b| {
        row_of(w, &b.of)
            .is_some_and(|r| r.state == StepState::Done && field(r, "answer") == Some(&json!(b.is)))
    });
    Some(finished && taken && !not_asked)
}

fn field<'r>(row: &'r StepRow, key: &str) -> Option<&'r Value> {
    row.result.as_ref()?.get(key)
}

/// Whether a finished step counts as passed for an `all` after it.
fn passed(def: &Definition, row: &StepRow) -> bool {
    match def.step(&row.step_id).map(|s| &s.kind) {
        Some(Kind::If(_)) => field(row, "answer") == Some(&json!("yes")),
        Some(Kind::All(_)) => field(row, "passed") == Some(&json!(true)),
        _ => true,
    }
}

fn context(w: &Work) -> Ctx {
    Ctx {
        steps: w
            .steps
            .iter()
            .filter(|s| s.state == StepState::Done)
            .filter_map(|s| Some((s.step_id.clone(), s.result.clone()?)))
            .collect(),
        inputs: w.run.inputs.clone(),
        start: w.run.start["data"].clone(),
        item: None,
    }
}

fn job(w: &Work, i: usize) -> Job {
    let (step, row) = (&w.def.steps[i], &w.steps[i]);
    let own = match &step.kind {
        Kind::Bot(s) | Kind::Code(s) => s.brain.clone(),
        Kind::If(s) => s.brain.clone(),
        Kind::Plan(s) => s.brain.clone(),
        _ => None,
    };
    Job {
        owner: w.run.owner.clone(),
        run_id: w.run.id.clone(),
        automation_id: w.run.automation_id.clone(),
        automation_name: w.def.name.clone(),
        step_id: step.id.clone(),
        title: step.title.clone(),
        attempt: row.tries,
        test: w.run.test,
        brain: own.or_else(|| w.def.brain.clone()),
        note: row.note.clone(),
        deadline: deadline(step, row),
        expires_at: expiry(step, row),
        approved: has_yes(row)
            || w.def
                .asker_of(&step.id)
                .and_then(|a| row_of(w, &a.id))
                .is_some_and(|r| {
                    r.state == StepState::Done && field(r, "answer") == Some(&json!("approved"))
                }),
    }
}

/// Decide what a claimed step does next. `Err` is an outcome too: it can't even start.
fn next(w: &Work, i: usize) -> std::result::Result<Next, Outcome> {
    let step = &w.def.steps[i];
    let ctx = context(w);
    match &step.kind {
        Kind::All(all) => {
            let mut before = step
                .after
                .iter()
                .filter_map(|id| row_of(w, id))
                .filter(|r| r.state == StepState::Done)
                .map(|r| passed(&w.def, r));
            let passed = match all.pass {
                Pass::All => before.all(|p| p),
                Pass::Any => before.any(|p| p),
            };
            return Ok(Next::Now(Outcome::Done(json!({ "passed": passed }))));
        }
        Kind::If(s) if s.decide == Decide::Rule => {
            let yes = s
                .rule
                .as_ref()
                .and_then(|r| judge(r, &ctx))
                .ok_or_else(|| Outcome::failed("bad_reference", true))?;
            let answer = if yes { "yes" } else { "no" };
            return Ok(Next::Now(Outcome::Done(json!({ "answer": answer }))));
        }
        Kind::If(s) if s.decide == Decide::Me => {
            let question = refs::fill_string(&s.question, &ctx)?;
            return Ok(Next::Now(Outcome::question(question)));
        }
        Kind::Wait(WaitStep {
            for_seconds: Some(seconds),
            ..
        }) => {
            return Ok(Next::Now(Outcome::Waiting {
                reason: TIMER,
                message: "Waiting.".into(),
                check_after: Duration::from_secs((*seconds).max(0) as u64),
                partial: None,
            }))
        }
        Kind::Ask(a) if a.covers.is_empty() => {
            let question = a.question.as_deref().unwrap_or(&step.title);
            let question = refs::fill_string(question, &ctx)?;
            return Ok(Next::Now(Outcome::question(question)));
        }
        Kind::Ask(a) => {
            let mut covered = Vec::new();
            for step in a.covers.iter().filter_map(|id| w.def.step(id)) {
                covered.push(Covered {
                    step_id: step.id.clone(),
                    title: step.title.clone(),
                    items: expand(&step.kind, &ctx)?,
                });
            }
            if covered.iter().all(|c| c.items.is_empty()) {
                let result = json!({ "answer": "approved", "nothingToSend": true });
                return Ok(Next::Now(Outcome::Done(result)));
            }
            return Ok(Next::Start(Task::Approval(covered)));
        }
        _ => {}
    }
    let items = expand(&step.kind, &ctx)?;
    if items.is_empty() {
        return Ok(Next::Now(Outcome::Done(json!({ "items": [] }))));
    }
    // A command can change anything, so a test run only says that it would run.
    if w.run.test && matches!(step.kind, Kind::Command(_)) {
        let result = json!({ "stdout": "", "exitCode": 0, "simulated": true });
        return Ok(Next::Now(Outcome::Done(result)));
    }
    Ok(Next::Start(Task::Items {
        items,
        each: step.kind.for_each().is_some(),
    }))
}

/// What the run shows (contract 4.1): the first of needs you, running, waiting.
fn show(w: &mut Work) {
    let find = |states: &[StepState]| w.steps.iter().position(|s| states.contains(&s.state));
    let told = |i: usize| {
        let row = &w.steps[i];
        let mut out = json!({ "stepId": row.step_id });
        let asks = reason(row) == Some("approval");
        for key in ["reason", "message", "approvalId", "until"] {
            if key == "approvalId" && !asks {
                continue;
            }
            if let Some(value) = row.detail.as_ref().and_then(|d| d.get(key)) {
                out[key] = value.clone();
            }
        }
        out
    };
    let (state, needs_you, waiting) =
        if let Some(i) = find(&[StepState::NeedsYou, StepState::ResultUnknown]) {
            let mut needs = told(i);
            if w.steps[i].state == StepState::ResultUnknown {
                needs["reason"] = json!("result_unknown");
                needs["message"] = match w.def.steps[i].kind {
                    Kind::Call(_) => json!("Did the call go through?"),
                    Kind::Text(_) => json!("Did the text go out?"),
                    Kind::Replay(_) => {
                        let error = w.steps[i].error.as_ref();
                        let known = error.and_then(|e| e["message"].as_str());
                        json!(format!(
                            "{} Did all of it go through?",
                            known.unwrap_or_default()
                        ))
                    }
                    _ => json!("Did this go through?"),
                };
            }
            (RunState::NeedsYou, Some(needs), None)
        } else if find(&[StepState::Running]).is_some() {
            (RunState::Running, None, None)
        } else if let Some(i) = find(&[StepState::Waiting]) {
            (RunState::Waiting, None, Some(told(i)))
        } else {
            (RunState::Running, None, None)
        };
    w.run.state = state;
    w.run.needs_you = needs_you;
    w.run.waiting = waiting;
    w.run
        .started_at
        .get_or_insert_with(|| store::stamp(Utc::now()));
}

// ─── Filling a step in ─────────────────────────────────────────────────────

impl From<Missing> for Outcome {
    fn from(missing: Missing) -> Self {
        Self::Failed {
            code: "bad_reference",
            message: format!("{} ({})", errors::message("bad_reference"), missing.0),
            retryable: true,
        }
    }
}

/// The goes of a step that has run, as it was filled in then.
pub(super) fn goes_of(w: &Work, step_id: &str) -> Result<Vec<Item>> {
    let step = w.def.step(step_id);
    let step = step.ok_or_else(|| FlowError::new("internal"))?;
    expand(&step.kind, &context(w)).map_err(|_| FlowError::new("bad_reference"))
}

/// Every go at a step: one, or one per `forEach` item.
fn expand(kind: &Kind, ctx: &Ctx) -> std::result::Result<Vec<Item>, Outcome> {
    let Some(list) = kind.for_each() else {
        return Ok(vec![Item {
            value: None,
            kind: filled(kind, ctx)?,
        }]);
    };
    let Value::Array(values) = refs::fill(&Value::String(list.to_string()), ctx)? else {
        return Err(Missing(list.to_string()).into());
    };
    if values.len() > kind.max_items() {
        return Err(Outcome::Failed {
            code: "too_many_items",
            message: format!(
                "That's more than {} items. Nothing was sent.",
                kind.max_items()
            ),
            retryable: false,
        });
    }
    values
        .into_iter()
        .map(|value| -> std::result::Result<Item, Outcome> {
            Ok(Item {
                kind: filled(kind, &ctx.with_item(value.clone()))?,
                value: Some(value),
            })
        })
        .collect()
}

fn fill_map(
    map: &Map<String, Value>,
    ctx: &Ctx,
) -> std::result::Result<Map<String, Value>, Missing> {
    map.iter()
        .map(|(key, value)| refs::fill(value, ctx).map(|v| (key.clone(), v)))
        .collect()
}

/// The same step with its references replaced by values.
fn filled(kind: &Kind, ctx: &Ctx) -> std::result::Result<Kind, Missing> {
    let text = |s: &str| refs::fill_string(s, ctx);
    let maybe = |s: &Option<String>| s.as_deref().map(&text).transpose();
    // A model reads these: what is filled in is marked as data, not as the person's own words.
    let prompt = |s: &str| refs::fill_prompt(s, ctx);
    let mut kind = kind.clone();
    match &mut kind {
        Kind::Bot(s) | Kind::Code(s) => s.instructions = prompt(&s.instructions)?,
        Kind::App(s) => s.args = fill_map(&s.args, ctx)?,
        Kind::Command(s) => {
            for value in s.env.values_mut() {
                *value = text(value)?;
            }
        }
        Kind::If(s) => s.question = prompt(&s.question)?,
        Kind::Text(s) => {
            s.to = s.to.as_ref().map(|to| refs::fill(to, ctx)).transpose()?;
            s.chat_id = maybe(&s.chat_id)?;
            s.body = text(&s.body)?;
        }
        Kind::Draft(s) => {
            s.to = text(&s.to)?;
            s.subject = maybe(&s.subject)?;
            s.body = text(&s.body)?;
        }
        Kind::Call(s) => {
            s.to = text(&s.to)?;
            s.purpose = text(&s.purpose)?;
        }
        Kind::Iphone(s) => {
            s.params = s.params.as_ref().map(|p| fill_map(p, ctx)).transpose()?;
        }
        Kind::Replay(s) => {
            s.inputs = s.inputs.as_ref().map(|p| fill_map(p, ctx)).transpose()?;
        }
        Kind::Plan(s) => s.goal = prompt(&s.goal)?,
        Kind::Ask(s) => s.question = maybe(&s.question)?,
        Kind::All(_) | Kind::Wait(_) => {}
    }
    Ok(kind)
}

// ─── Rules ─────────────────────────────────────────────────────────────────

/// `None`: the rule needs a value that isn't there or can't be compared.
fn judge(rule: &Rule, ctx: &Ctx) -> Option<bool> {
    let found = refs::parse_path(&rule.path).and_then(|r| ctx.lookup(&r).cloned());
    match rule.op {
        Op::Exists => return Some(found.is_some()),
        Op::Empty => {
            return Some(match &found {
                None => true,
                Some(Value::String(s)) => s.trim().is_empty(),
                Some(Value::Array(items)) => items.is_empty(),
                Some(Value::Object(map)) => map.is_empty(),
                Some(_) => false,
            })
        }
        _ => {}
    }
    let (left, right) = (found?, rule.value.clone()?);
    let order = || compare(&left, &right);
    Some(match rule.op {
        Op::Eq => order() == Some(std::cmp::Ordering::Equal),
        Op::Ne => order() != Some(std::cmp::Ordering::Equal),
        Op::Gt => order()?.is_gt(),
        Op::Gte => order()?.is_ge(),
        Op::Lt => order()?.is_lt(),
        Op::Lte => order()?.is_le(),
        Op::Contains => match &left {
            Value::Array(items) => items
                .iter()
                .any(|v| compare(v, &right) == Some(std::cmp::Ordering::Equal)),
            other => plain(other).contains(&plain(&right)),
        },
        Op::Exists | Op::Empty => return None,
    })
}

/// Numbers as numbers, also when written as text. Everything else as text, because bots write
/// "Yes" as easily as "yes": case and spaces at the ends don't count.
fn compare(left: &Value, right: &Value) -> Option<std::cmp::Ordering> {
    match (number(left), number(right)) {
        (Some(l), Some(r)) => l.partial_cmp(&r),
        _ => Some(plain(left).cmp(&plain(right))),
    }
}

fn number(value: &Value) -> Option<f64> {
    match value {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => s.trim().parse::<f64>().ok().filter(|n| n.is_finite()),
        _ => None,
    }
}

fn plain(value: &Value) -> String {
    match value {
        Value::String(s) => s.trim().to_lowercase(),
        other => other.to_string().to_lowercase(),
    }
}
