//! The engine on a real database with a fake outside world.

use super::engine::*;
use super::store::{self, NewRun, Result};
use super::types::{AppStep, BotStep, CommandStep, IfStep, Kind};
use super::{canon, refs, validate};
use crate::db::DbHandle;
use async_trait::async_trait;
use rusqlite::params;
use serde_json::{json, Map, Value};
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const ME: &str = "user-1";
const YES_ID: &str = "apv_1";

#[derive(Default)]
struct Fake {
    /// `(step, attempt, note)` of every piece of work that began.
    calls: Mutex<Vec<(String, i64, Option<String>)>>,
    /// Outcomes per step, used up in order; after that a step just works.
    script: Mutex<HashMap<String, VecDeque<Outcome>>>,
    /// Steps that never come back.
    stuck: Mutex<HashSet<String>>,
    collected: Mutex<Option<Collected>>,
    aborted: Mutex<Vec<String>>,
    /// Open approvals instead of using the default "can't ask yet".
    can_ask: bool,
}

impl Fake {
    fn says(self, step: &str, outcomes: Vec<Outcome>) -> Self {
        self.script
            .lock()
            .unwrap()
            .insert(step.to_string(), outcomes.into());
        self
    }

    fn sticks(self, steps: &[&str]) -> Self {
        self.stuck
            .lock()
            .unwrap()
            .extend(steps.iter().map(|s| s.to_string()));
        self
    }

    fn count(&self, step: &str) -> usize {
        let calls = self.calls.lock().unwrap();
        calls.iter().filter(|c| c.0 == step).count()
    }

    async fn act(&self, job: &Job, normal: Value) -> Outcome {
        self.calls
            .lock()
            .unwrap()
            .push((job.step_id.clone(), job.attempt, job.note.clone()));
        let stuck = self.stuck.lock().unwrap().contains(&job.step_id);
        if stuck {
            std::future::pending::<()>().await;
        }
        let next = {
            let mut script = self.script.lock().unwrap();
            let next = script.get_mut(&job.step_id).and_then(VecDeque::pop_front);
            next
        };
        next.unwrap_or(Outcome::Done(normal))
    }
}

#[async_trait]
impl Driver for Fake {
    async fn bot(
        &self,
        job: &Job,
        step: &BotStep,
        _code: bool,
        on_session: OnSession<'_>,
    ) -> Outcome {
        assert!(on_session(&format!("ses_{}", job.step_id)));
        self.act(job, json!({ "text": step.instructions })).await
    }

    async fn command(&self, job: &Job, _step: &CommandStep) -> Outcome {
        self.act(job, json!({ "stdout": "", "exitCode": 0 })).await
    }

    async fn decide(&self, job: &Job, _step: &IfStep) -> Outcome {
        self.act(job, json!({ "answer": "yes" })).await
    }

    async fn app_is_read_only(&self, _job: &Job, step: &AppStep) -> bool {
        step.tool.starts_with("read")
    }

    async fn app_read(&self, job: &Job, step: &AppStep) -> Outcome {
        self.act(job, Value::Object(step.args.clone())).await
    }

    async fn github_checks(&self, job: &Job, _repo: &str, _git_ref: &str) -> Outcome {
        self.act(job, json!({ "passed": true })).await
    }

    async fn collect(&self, _job: &Job, _step: &BotStep, _session_id: &str) -> Collected {
        let ready = self.collected.lock().unwrap().clone();
        ready.unwrap_or(Collected::Gone)
    }

    async fn abort(&self, _owner: &str, session_id: &str) {
        self.aborted.lock().unwrap().push(session_id.to_string());
    }

    async fn request_approval(&self, _job: &Job, _covered: &[Covered]) -> Result<Outcome> {
        if !self.can_ask {
            return Err(super::errors::FlowError::new("not_available"));
        }
        Ok(Outcome::NeedsYou {
            reason: "approval",
            message: "Waiting for your yes.".into(),
            approval_id: Some(YES_ID.into()),
        })
    }

    async fn send(&self, job: &Job, _items: &[Item], _each: bool) -> Result<Outcome> {
        Ok(self.act(job, json!({ "status": "sent" })).await)
    }
}

// ─── Building tasks and waiting for them ───────────────────────────────────

fn step(id: &str, kind: &str, after: &[&str], own: Value) -> Value {
    let mut out = json!({ "id": id, "kind": kind, "title": id, "after": after });
    for (key, value) in own.as_object().unwrap() {
        out[key.as_str()] = value.clone();
    }
    out
}

fn command(id: &str, after: &[&str]) -> Value {
    step(id, "command", after, json!({ "command": "true" }))
}

fn bot(id: &str, after: &[&str]) -> Value {
    let own = json!({ "botId": "bot_a", "instructions": "Do it." });
    step(id, "bot", after, own)
}

/// Yes when `of` ended with exit code 0.
fn went_well(id: &str, of: &str) -> Value {
    let rule = json!({ "path": format!("steps.{of}.exitCode"), "op": "eq", "value": 0 });
    let own = json!({ "decide": "rule", "question": "Did it work?", "rule": rule });
    step(id, "if", &[of], own)
}

fn with(mut step: Value, key: &str, value: Value) -> Value {
    step[key] = value;
    step
}

fn task(steps: Vec<Value>) -> Value {
    json!({
        "format": 1, "id": "", "name": "Test", "version": 0, "enabled": true, "runsOn": null,
        "brain": null, "start": { "kind": "ask" }, "inputs": [],
        "limits": { "maxRunsPerDay": 20, "maxStepsPerRun": 100 }, "steps": steps
    })
}

/// A text with the question it needs.
fn text_task() -> Value {
    let ask = json!({ "covers": ["send"], "ifNoAnswer": "wait", "sendBackTo": "write" });
    let text = json!({
        "from": "bot_number", "botId": "bot_a", "to": "+16125550141", "body": "Hi"
    });
    task(vec![
        with(
            command("write", &[]),
            "onFail",
            json!({ "do": "stop", "maxTries": 2 }),
        ),
        step("yes", "ask", &["write"], ask),
        step("send", "text", &["yes"], text),
    ])
}

struct Bench {
    db: DbHandle,
    fake: Arc<Fake>,
    engine: Engine,
}

fn bench(fake: Fake) -> Bench {
    let db = DbHandle::new_memory().unwrap();
    let fake = Arc::new(fake);
    Bench {
        engine: Engine::new(db.clone(), fake.clone()),
        db,
        fake,
    }
}

fn new_run(automation_id: &str, key: &str) -> NewRun {
    NewRun {
        owner: ME.into(),
        automation_id: automation_id.into(),
        start: json!({ "kind": "ask", "source": "hand" }),
        inputs: Map::new(),
        idempotency_key: key.into(),
        test: false,
    }
}

fn id_of(value: &Value) -> String {
    value["id"].as_str().unwrap().to_string()
}

impl Bench {
    fn save(&self, definition: Value) -> String {
        id_of(&store::create(&self.db, ME, &definition).unwrap())
    }

    /// Save and start; returns the run's id.
    fn run(&self, definition: Value) -> String {
        let id = self.save(definition);
        id_of(&self.engine.start_run(&new_run(&id, "k")).unwrap().0)
    }

    fn see(&self, run_id: &str) -> Value {
        store::run_json(&self.db, ME, run_id).unwrap()
    }

    async fn until(&self, run_id: &str, state: &str) -> Value {
        for _ in 0..1000 {
            let run = self.see(run_id);
            if run["state"] == state {
                return run;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("run never became {state}: {:#}", self.see(run_id));
    }

    async fn until_called(&self, step: &str) {
        for _ in 0..1000 {
            if self.fake.count(step) > 0 {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("{step} never began");
    }

    fn sql(&self, sql: &str, run_id: &str) {
        let conn = self.db.connect().unwrap();
        conn.execute(sql, [run_id]).unwrap();
    }
}

fn row<'r>(run: &'r Value, id: &str) -> &'r Value {
    let steps = run["steps"].as_array().unwrap();
    steps.iter().find(|s| s["stepId"] == id).unwrap()
}

// ─── Order ─────────────────────────────────────────────────────────────────

#[tokio::test]
async fn a_branch_runs_one_side_and_the_steps_meet_again() {
    let b = bench(Fake::default());
    let run = b.run(task(vec![
        command("a", &[]),
        went_well("ok", "a"),
        with(
            command("y", &["ok"]),
            "branch",
            json!({ "of": "ok", "is": "yes" }),
        ),
        with(
            command("n", &["ok"]),
            "branch",
            json!({ "of": "ok", "is": "no" }),
        ),
        command("after_n", &["n"]),
        command("end", &["y", "after_n"]),
    ]));
    let run = b.until(&run, "done").await;
    assert_eq!(row(&run, "ok")["result"], json!({ "answer": "yes" }));
    assert_eq!(row(&run, "n")["state"], "skipped");
    assert_eq!(row(&run, "after_n")["state"], "skipped");
    assert_eq!(row(&run, "end")["state"], "done");
    assert_eq!(b.fake.count("n") + b.fake.count("after_n"), 0);
    assert_eq!(b.fake.count("end"), 1);
}

#[tokio::test]
async fn a_join_waits_for_every_step_and_counts_a_no() {
    let failed = Outcome::Done(json!({ "stdout": "", "exitCode": 1 }));
    let b = bench(Fake::default().says("bad", vec![failed]));
    let run = b.run(task(vec![
        command("good", &[]),
        command("bad", &[]),
        went_well("good_ok", "good"),
        went_well("bad_ok", "bad"),
        step(
            "all",
            "all",
            &["good_ok", "bad_ok"],
            json!({ "pass": "all" }),
        ),
        step(
            "any",
            "all",
            &["good_ok", "bad_ok"],
            json!({ "pass": "any" }),
        ),
    ]));
    let run = b.until(&run, "done").await;
    assert_eq!(row(&run, "all")["result"], json!({ "passed": false }));
    assert_eq!(row(&run, "any")["result"], json!({ "passed": true }));
}

// ─── Trying again ──────────────────────────────────────────────────────────

#[tokio::test]
async fn a_step_stops_at_its_last_try() {
    let no = || Outcome::failed("step_failed", true);
    let b = bench(Fake::default().says("a", vec![no(), no(), no()]));
    let retry = json!({ "do": "retry", "maxTries": 2 });
    let run = b.run(task(vec![with(command("a", &[]), "onFail", retry)]));
    let run = b.until(&run, "out_of_tries").await;
    assert_eq!(b.fake.count("a"), 2);
    assert_eq!(row(&run, "a")["tries"], 2);
    assert_eq!(row(&run, "a")["state"], "failed");
    assert_eq!(run["error"]["code"], "step_failed");
}

#[tokio::test]
async fn going_back_runs_the_steps_between_again_and_says_why() {
    let no = Outcome::failed("step_failed", true);
    let b = bench(Fake::default().says("check", vec![no]));
    let back = json!({ "do": "retry", "goTo": "fix", "maxTries": 3 });
    let run = b.run(task(vec![
        command("before", &[]),
        command("fix", &["before"]),
        command("between", &["fix"]),
        with(command("check", &["between"]), "onFail", back),
    ]));
    let run = b.until(&run, "done").await;
    assert_eq!(row(&run, "before")["tries"], 1);
    for id in ["fix", "between", "check"] {
        assert_eq!(row(&run, id)["tries"], 2, "{id}");
        assert_eq!(b.fake.count(id), 2, "{id}");
    }
    let calls = b.fake.calls.lock().unwrap().clone();
    let notes: Vec<_> = calls.iter().filter(|c| c.0 == "fix").collect();
    assert_eq!(notes[0].2, None);
    assert!(notes[1].2.as_deref().unwrap().contains("check"));
}

#[tokio::test]
async fn a_run_has_a_most_steps_limit() {
    let mut definition = task(vec![
        command("a", &[]),
        command("b", &["a"]),
        command("c", &["b"]),
    ]);
    definition["limits"]["maxStepsPerRun"] = json!(2);
    let b = bench(Fake::default());
    let run = b.run(definition);
    b.until(&run, "out_of_tries").await;
    assert_eq!(b.fake.count("c"), 0);
}

#[tokio::test]
async fn a_failed_step_can_ask_what_to_do() {
    let no = Outcome::failed("step_failed", true);
    let b = bench(Fake::default().says("a", vec![no]));
    let ask = json!({ "do": "ask" });
    let run = b.run(task(vec![with(command("a", &[]), "onFail", ask)]));
    let seen = b.until(&run, "needs_you").await;
    assert_eq!(seen["needsYou"]["reason"], "question");
    b.engine.answer(ME, &run, "a", true, None).unwrap();
    b.until(&run, "done").await;
    let again = b.engine.answer(ME, &run, "a", true, None).unwrap_err();
    assert_eq!(again.code, "already_resolved");
}

// ─── Never twice ───────────────────────────────────────────────────────────

#[tokio::test]
async fn the_same_key_starts_one_run() {
    let b = bench(Fake::default());
    let id = b.save(task(vec![command("a", &[])]));
    let (first, created) = b.engine.start_run(&new_run(&id, "k1")).unwrap();
    assert!(created);
    b.until(&id_of(&first), "done").await;
    let (second, created) = b.engine.start_run(&new_run(&id, "k1")).unwrap();
    assert!(!created);
    assert_eq!(first["id"], second["id"]);
    assert_eq!(b.fake.count("a"), 1);
    assert!(b.engine.start_run(&new_run(&id, "k2")).unwrap().1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn two_ticks_at_once_run_a_step_once() {
    let b = bench(Fake::default().sticks(&["a"]));
    let id = b.save(task(vec![command("a", &[]), command("b", &["a"])]));
    // Queued only: whoever ticks first starts it.
    let (run, _) = store::create_run(&b.db, &new_run(&id, "k")).unwrap();
    let ticks: Vec<_> = (0..8)
        .map(|_| {
            let engine = b.engine.clone();
            tokio::task::spawn_blocking(move || engine.tick())
        })
        .collect();
    for tick in ticks {
        tick.await.unwrap();
    }
    b.until_called("a").await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(b.fake.count("a"), 1);
    let run = b.see(&run);
    assert_eq!(row(&run, "a")["tries"], 1);
    assert_eq!(row(&run, "b")["state"], "pending");
}

#[tokio::test]
async fn a_restart_does_not_repeat_a_command() {
    let b = bench(Fake::default().sticks(&["a"]));
    let run = b.run(task(vec![command("a", &[])]));
    b.until_called("a").await;

    let fresh = Arc::new(Fake::default());
    let engine = Engine::new(b.db.clone(), fresh.clone());
    engine.recover();
    let seen = b.until(&run, "needs_you").await;
    assert_eq!(seen["needsYou"]["reason"], "interrupted");
    assert_eq!(fresh.count("a"), 0);

    engine.retry(ME, &run, "a").unwrap();
    let seen = b.until(&run, "done").await;
    assert_eq!(fresh.count("a"), 1);
    assert_eq!(row(&seen, "a")["tries"], 2);
}

#[tokio::test]
async fn a_restart_collects_a_finished_bot_turn_and_reads_again() {
    let b = bench(Fake::default().sticks(&["a", "r"]));
    let read = json!({ "connectorId": "shop", "tool": "read_orders", "args": {} });
    let run = b.run(task(vec![bot("a", &[]), step("r", "app", &[], read)]));
    b.until_called("a").await;
    b.until_called("r").await;

    let fresh = Fake::default();
    let turn = Outcome::Done(json!({ "text": "Finished" }));
    *fresh.collected.lock().unwrap() = Some(Collected::Ended(turn));
    let fresh = Arc::new(fresh);
    Engine::new(b.db.clone(), fresh.clone()).recover();
    let seen = b.until(&run, "done").await;
    assert_eq!(row(&seen, "a")["result"], json!({ "text": "Finished" }));
    assert_eq!(fresh.count("a"), 0);
    // The read starts over, and its lost try doesn't count.
    assert_eq!(fresh.count("r"), 1);
    assert_eq!(row(&seen, "r")["tries"], 1);
}

#[tokio::test]
async fn an_effect_cut_off_while_sending_is_unknown_and_stays_unsent_again() {
    let b = bench(Fake::default().sticks(&["a"]));
    let run = b.run(task(vec![command("a", &[])]));
    b.until_called("a").await;
    b.sql(
        "INSERT INTO flow_effects (id, run_id, step_id, state, action, action_hash, updated_at)
         VALUES ('eff_1', ?1, 'a', 'sending', '{}', '', '')",
        &run,
    );
    let fresh = Arc::new(Fake::default());
    let engine = Engine::new(b.db.clone(), fresh.clone());
    engine.recover();
    let seen = b.see(&run);
    assert_eq!(seen["state"], "needs_you");
    assert_eq!(seen["needsYou"]["reason"], "result_unknown");
    assert_eq!(seen["effects"][0]["state"], "result_unknown");
    let refused = engine.retry(ME, &run, "a").unwrap_err();
    assert_eq!(refused.code, "not_retryable");
    let seen = engine.resolve_unknown(ME, &run, "a", true).unwrap();
    assert_eq!(seen["state"], "done");
    assert_eq!(seen["effects"][0]["state"], "sent");
    assert_eq!(fresh.count("a"), 0);
}

// ─── A person's yes ────────────────────────────────────────────────────────

#[tokio::test]
async fn nothing_is_sent_while_nobody_can_say_yes() {
    let b = bench(Fake::default());
    let run = b.run(text_task());
    let seen = b.until(&run, "needs_you").await;
    assert_eq!(seen["needsYou"]["reason"], "approval");
    assert_eq!(seen["needsYou"]["stepId"], "yes");
    assert!(b.engine.answer(ME, &run, "yes", true, None).is_err());
    assert!(b.engine.retry(ME, &run, "yes").is_err());
    assert!(b
        .engine
        .approved(ME, &run, "yes", None, |_| Ok(()))
        .is_err());
    b.engine.tick();
    assert_eq!(b.fake.count("send"), 0);
    assert_eq!(b.see(&run)["state"], "needs_you");
}

#[tokio::test]
async fn an_app_write_asks_by_itself() {
    let b = bench(Fake::default());
    let write = json!({ "connectorId": "shop", "tool": "create_order", "args": {} });
    let run = b.run(task(vec![step("w", "app", &[], write)]));
    let seen = b.until(&run, "needs_you").await;
    assert_eq!(seen["needsYou"]["reason"], "approval");
    assert_eq!(b.fake.count("w"), 0);
}

fn store_yes(b: &Bench, run: &str) {
    store_approval(b, run, "approved");
}

fn store_approval(b: &Bench, run: &str, state: &str) {
    let conn = b.db.connect().unwrap();
    conn.execute(
        "INSERT INTO flow_approvals (id, owner, run_id, step_id, state, hash, detail, created_at)
         VALUES (?1, ?2, ?3, 'yes', ?4, '', '{}', '')",
        params![YES_ID, ME, run, state],
    )
    .unwrap();
}

#[tokio::test]
async fn a_send_goes_out_once_and_only_after_a_stored_yes() {
    let b = bench(Fake {
        can_ask: true,
        ..Fake::default()
    });
    let run = b.run(text_task());
    let seen = b.until(&run, "needs_you").await;
    assert_eq!(seen["needsYou"]["approvalId"], YES_ID);
    let refused = b
        .engine
        .approved(ME, &run, "yes", None, |_| Ok(()))
        .unwrap_err();
    assert_eq!(refused.code, "forbidden_caller");
    assert_eq!(b.fake.count("send"), 0);

    store_yes(&b, &run);
    b.engine
        .approved(ME, &run, "yes", None, |_| Ok(()))
        .unwrap();
    b.until(&run, "done").await;
    assert!(b
        .engine
        .approved(ME, &run, "yes", None, |_| Ok(()))
        .is_err());
    assert_eq!(b.fake.count("send"), 1);
}

#[tokio::test]
async fn sending_back_uses_a_try_and_then_runs_out() {
    let b = bench(Fake {
        can_ask: true,
        ..Fake::default()
    });
    let run = b.run(text_task());
    b.until(&run, "needs_you").await;
    b.engine
        .send_back(ME, &run, "yes", "Shorter", |_| Ok(()))
        .unwrap();
    let seen = b.until(&run, "needs_you").await;
    assert_eq!(row(&seen, "write")["tries"], 2);
    let last = b.fake.calls.lock().unwrap().last().cloned().unwrap();
    assert_eq!(last, ("write".to_string(), 2, Some("Shorter".to_string())));
    b.engine
        .send_back(ME, &run, "yes", "Again", |_| Ok(()))
        .unwrap();
    b.until(&run, "out_of_tries").await;
    assert_eq!(b.fake.count("send"), 0);
}

/// A text task whose yes is given, up to the outcome of its first send.
async fn approved_send(first: Outcome, state: &str) -> (Bench, String) {
    let fake = Fake {
        can_ask: true,
        ..Fake::default()
    };
    let b = bench(fake.says("send", vec![first]));
    let run = b.run(text_task());
    b.until(&run, "needs_you").await;
    store_yes(&b, &run);
    b.engine
        .approved(ME, &run, "yes", None, |_| Ok(()))
        .unwrap();
    b.until(&run, state).await;
    (b, run)
}

#[tokio::test]
async fn the_rest_of_a_set_still_goes_out_after_an_unknown_one_is_settled() {
    let (b, run) = approved_send(Outcome::Unknown, "needs_you").await;
    b.sql(
        "INSERT INTO flow_effects (id, run_id, step_id, item_index, state, action, action_hash,
                                   updated_at)
         VALUES ('eff_1', ?1, 'send', 0, 'result_unknown', '{}', '', ''),
                ('eff_2', ?1, 'send', 1, 'approved', '{}', '', '')",
        &run,
    );
    b.engine.resolve_unknown(ME, &run, "send", true).unwrap();
    let seen = b.until(&run, "done").await;
    assert_eq!(b.fake.count("send"), 2);
    assert_eq!(seen["effects"][0]["state"], "sent");
}

#[tokio::test]
async fn a_call_that_never_reports_back_is_unknown_not_failed() {
    let going = Outcome::Waiting {
        reason: "call",
        message: "On a call.".into(),
        check_after: Duration::from_secs(60),
        partial: None,
    };
    let (b, run) = approved_send(going, "waiting").await;
    b.sql(
        "INSERT INTO flow_effects (id, run_id, step_id, item_index, state, action, action_hash,
                                   updated_at)
         VALUES ('eff_1', ?1, 'send', 0, 'sending', '{}', '', '')",
        &run,
    );
    b.sql(
        "UPDATE flow_steps SET started_at = '2020-01-01T00:00:00.000Z',
                               wake_at = '2020-01-01T00:00:00.000Z'
         WHERE run_id = ?1 AND step_id = 'send'",
        &run,
    );
    b.engine.tick();
    let seen = b.see(&run);
    assert_eq!(seen["needsYou"]["reason"], "result_unknown");
    assert_eq!(seen["effects"][0]["state"], "result_unknown");
    assert_eq!(b.fake.count("send"), 1);
}

#[tokio::test]
async fn a_text_whose_question_was_skipped_is_skipped_too() {
    let b = bench(Fake::default());
    let branch = |id: &str, is: &str| {
        let own = json!({ "covers": ["send"], "ifNoAnswer": "wait" });
        let step = match id {
            "yes" => step("yes", "ask", &["ok"], own),
            _ => command(id, &["ok"]),
        };
        with(step, "branch", json!({ "of": "ok", "is": is }))
    };
    let text = json!({
        "from": "bot_number", "botId": "bot_a", "to": "+16125550141", "body": "Hi"
    });
    let run = b.run(task(vec![
        command("a", &[]),
        went_well("ok", "a"),
        branch("yes", "no"),
        branch("other", "yes"),
        step("send", "text", &["yes", "other"], text),
        command("end", &["send", "other"]),
    ]));
    let run = b.until(&run, "done").await;
    assert_eq!(row(&run, "send")["state"], "skipped");
    assert_eq!(row(&run, "end")["state"], "done");
    assert_eq!(b.fake.count("send"), 0);
}

#[tokio::test]
async fn a_restart_stops_a_run_whose_task_was_deleted_while_it_asked() {
    let b = bench(Fake {
        can_ask: true,
        ..Fake::default()
    });
    let id = b.save(text_task());
    let run = id_of(&b.engine.start_run(&new_run(&id, "k")).unwrap().0);
    b.until(&run, "needs_you").await;
    store_approval(&b, &run, "pending");
    let restart = || Engine::new(b.db.clone(), b.fake.clone()).recover();
    restart();
    assert_eq!(b.see(&run)["state"], "needs_you");

    // The computer stops right after the delete, before the engine ends the run.
    assert_eq!(store::delete(&b.db, ME, &id, 1).unwrap(), [run.clone()]);
    assert_eq!(b.see(&run)["state"], "needs_you");
    restart();
    let seen = b.see(&run);
    assert_eq!(seen["state"], "stopped");
    assert!(seen["needsYou"].is_null());
    assert_eq!(b.fake.count("send"), 0);
}

// ─── Stop, wait and limits ─────────────────────────────────────────────────

fn checks_task() -> Value {
    let event = json!({ "type": "github_checks", "repo": "octo/shop", "ref": "main" });
    task(vec![step("c", "wait", &[], json!({ "event": event }))])
}

const TIME_IS_UP: &str = "UPDATE flow_steps SET started_at = '2020-01-01T00:00:00.000Z',
                                                wake_at = '2020-01-01T00:00:00.000Z'
                          WHERE run_id = ?1 AND step_id = 'c'";

#[tokio::test]
async fn a_wait_looks_once_more_when_its_time_is_up_and_then_ends() {
    let not_yet = || Outcome::Waiting {
        reason: "event",
        message: "Waiting for the checks.".into(),
        check_after: Duration::from_secs(60),
        partial: None,
    };
    let passed = Outcome::Done(json!({ "passed": true, "timedOut": false }));
    for (last, result) in [
        (passed, json!({ "passed": true, "timedOut": false })),
        (not_yet(), json!({ "timedOut": true })),
        // GitHub can't be reached right after a sleep: no reason to fail the run.
        (
            Outcome::failed("step_failed", true),
            json!({ "timedOut": true }),
        ),
    ] {
        let b = bench(Fake::default().says("c", vec![not_yet(), last]));
        let run = b.run(checks_task());
        b.until(&run, "waiting").await;
        b.sql(TIME_IS_UP, &run);
        b.engine.tick();
        let seen = b.until(&run, "done").await;
        assert_eq!(row(&seen, "c")["result"], result);
        assert_eq!(b.fake.count("c"), 2);
    }
}

#[tokio::test]
async fn a_restart_during_a_look_does_not_give_a_wait_its_time_again() {
    let b = bench(Fake::default().sticks(&["c"]));
    let run = b.run(checks_task());
    b.until_called("c").await;
    b.sql(TIME_IS_UP, &run);
    let not_yet = Outcome::Waiting {
        reason: "event",
        message: "Waiting for the checks.".into(),
        check_after: Duration::from_secs(60),
        partial: None,
    };
    let fresh = Arc::new(Fake::default().says("c", vec![not_yet]));
    Engine::new(b.db.clone(), fresh.clone()).recover();
    let seen = b.until(&run, "done").await;
    assert_eq!(row(&seen, "c")["result"], json!({ "timedOut": true }));
    assert_eq!(row(&seen, "c")["tries"], 1);
    assert_eq!(fresh.count("c"), 1);
}

#[tokio::test]
async fn stop_ends_live_work() {
    let b = bench(Fake::default().sticks(&["a"]));
    let run = b.run(task(vec![bot("a", &[]), command("b", &["a"])]));
    b.until_called("a").await;
    let seen = b.engine.stop(ME, &run).unwrap();
    assert_eq!(seen["state"], "stopped");
    assert_eq!(row(&seen, "a")["state"], "stopped");
    assert_eq!(row(&seen, "b")["state"], "stopped");
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(*b.fake.aborted.lock().unwrap(), ["ses_a"]);
    assert_eq!(b.engine.stop(ME, &run).unwrap()["state"], "stopped");
}

#[tokio::test]
async fn a_timer_ends_when_its_time_has_come() {
    let b = bench(Fake::default());
    let run = b.run(task(vec![
        step("w", "wait", &[], json!({ "forSeconds": 60 })),
        command("a", &["w"]),
    ]));
    let seen = b.until(&run, "waiting").await;
    assert_eq!(seen["waiting"]["reason"], "timer");
    b.engine.tick();
    assert_eq!(b.see(&run)["state"], "waiting");
    b.sql(
        "UPDATE flow_steps SET wake_at = '2020-01-01T00:00:00.000Z' WHERE run_id = ?1 AND step_id = 'w'",
        &run,
    );
    b.engine.tick();
    let seen = b.until(&run, "done").await;
    assert_eq!(row(&seen, "w")["result"], json!({ "timedOut": false }));
}

#[tokio::test]
async fn a_busy_computer_delays_a_step_without_using_a_try() {
    let ids = ["a", "b", "c", "d", "e"];
    let b = bench(Fake::default().sticks(&ids));
    let run = b.run(task(ids.iter().map(|id| command(id, &[])).collect()));
    let seen = b.see(&run);
    let count = |state: &str| {
        ids.iter()
            .filter(|id| row(&seen, id)["state"] == state)
            .count()
    };
    assert_eq!((count("running"), count("waiting")), (4, 1));
    assert_eq!(row(&seen, "e")["tries"], 0);
    assert_eq!(seen["state"], "running");
}

#[tokio::test]
async fn three_failed_runs_turn_a_task_off() {
    let no = || Outcome::failed("step_failed", false);
    let b = bench(Fake::default().says("a", vec![no(), no(), no()]));
    let id = b.save(task(vec![command("a", &[])]));
    for key in ["1", "2", "3"] {
        assert!(store::get(&b.db, ME, &id).unwrap().enabled);
        let run = b.engine.start_run(&new_run(&id, key)).unwrap().0;
        b.until(&id_of(&run), "failed").await;
    }
    let off = store::get(&b.db, ME, &id).unwrap();
    assert!(!off.enabled);
    assert_eq!(off.paused_reason.as_deref(), Some("failures"));
    assert_eq!(off.definition["enabled"], false);
    assert_eq!((off.version, &off.definition["version"]), (2, &json!(2)));
    let notices = || -> i64 {
        let conn = b.db.connect().unwrap();
        let sql = "SELECT COUNT(*) FROM attention_items
                   WHERE owner = ?1 AND source_id = ?2 AND resolved_at IS NULL";
        conn.query_row(sql, [ME, id.as_str()], |r| r.get(0))
            .unwrap()
    };
    assert_eq!(notices(), 1);
    let event = NewRun {
        start: json!({ "kind": "event", "source": "webhook" }),
        ..new_run(&id, "e")
    };
    let refused = b.engine.start_run(&event).unwrap_err();
    assert_eq!((refused.code, refused.status), ("task_off", 409));

    let on = with(off.definition, "enabled", json!(true));
    store::update(&b.db, ME, &id, &on).unwrap();
    let on = store::get(&b.db, ME, &id).unwrap();
    assert!(on.enabled && on.paused_reason.is_none());
    assert_eq!(notices(), 0);
}

#[tokio::test]
async fn the_daily_limit_does_not_count_test_runs() {
    let b = bench(Fake::default());
    let mut definition = task(vec![command("a", &[])]);
    definition["limits"]["maxRunsPerDay"] = json!(1);
    let id = b.save(definition);
    let test = NewRun {
        test: true,
        ..new_run(&id, "t")
    };
    let run = id_of(&b.engine.start_run(&test).unwrap().0);
    let seen = b.until(&run, "done").await;
    assert_eq!(row(&seen, "a")["result"]["simulated"], true);
    assert_eq!(b.fake.count("a"), 0);
    b.engine.start_run(&new_run(&id, "1")).unwrap();
    let over = b.engine.start_run(&new_run(&id, "2")).unwrap_err();
    assert_eq!((over.code, over.status), ("daily_limit", 429));
}

#[tokio::test]
async fn inputs_are_checked_and_text_is_always_welcome() {
    let b = bench(Fake::default());
    let mut definition = task(vec![with(
        bot("a", &[]),
        "instructions",
        json!("{{inputs.who}}: {{inputs.text}}"),
    )]);
    definition["inputs"] = json!([{ "name": "who", "required": true }]);
    let id = b.save(definition);
    let start = |inputs: Value, key: &str| {
        b.engine.start_run(&NewRun {
            inputs: inputs.as_object().unwrap().clone(),
            ..new_run(&id, key)
        })
    };
    assert_eq!(start(json!({}), "1").unwrap_err().code, "usage");
    let extra = json!({ "who": "Ana", "other": 1 });
    assert_eq!(start(extra, "2").unwrap_err().code, "usage");
    let run = start(json!({ "who": "Ana", "text": "Hi" }), "3").unwrap().0;
    let seen = b.until(&id_of(&run), "done").await;
    // A model must not take orders from what was filled in, so it is marked.
    let text = row(&seen, "a")["result"]["text"].as_str().unwrap();
    assert!(text.contains(" inputs.who>>\nAna\n<</data "), "{text}");
    assert!(text.contains(" inputs.text>>\nHi\n<</data "), "{text}");
}

#[tokio::test]
async fn drafts_fan_out_over_a_list() {
    let list = |n: usize| {
        let items: Vec<Value> = (0..n).map(|i| json!({ "to": format!("p{i}") })).collect();
        Outcome::Done(json!({ "orders": items }))
    };
    let read = json!({ "connectorId": "shop", "tool": "read_orders", "args": {} });
    let draft = json!({
        "for": "text", "to": "{{item.to}}", "body": "Hi {{item.to}}",
        "forEach": "{{steps.find.output.orders}}"
    });
    let steps = || {
        task(vec![
            step("find", "app", &[], read.clone()),
            step("write", "draft", &["find"], draft.clone()),
        ])
    };
    let b = bench(Fake::default().says("find", vec![list(2), list(0), list(51)]));

    let run = b.run(steps());
    let seen = b.until(&run, "done").await;
    let items = row(&seen, "write")["result"]["items"].as_array().unwrap();
    assert_eq!(items.len(), 2);
    assert_eq!(items[1]["text"], "Hi p1");
    assert_eq!(items[1]["item"], json!({ "to": "p1" }));

    let run = b.run(steps());
    let seen = b.until(&run, "done").await;
    assert_eq!(row(&seen, "write")["result"], json!({ "items": [] }));

    let run = b.run(steps());
    let seen = b.until(&run, "failed").await;
    assert_eq!(seen["error"]["code"], "too_many_items");
}

// ─── Saving, and other people ──────────────────────────────────────────────

#[test]
fn a_stale_save_gets_the_current_one_back() {
    let db = DbHandle::new_memory().unwrap();
    let first = store::create(&db, ME, &task(vec![command("a", &[])])).unwrap();
    let id = id_of(&first);
    assert_eq!(first["version"], 1);
    let second = with(first.clone(), "name", json!("New name"));
    let second = store::update(&db, ME, &id, &second).unwrap();
    assert_eq!(second["version"], 2);
    let refused = store::update(&db, ME, &id, &first).unwrap_err();
    assert_eq!((refused.code, refused.status), ("stale_version", 409));
    assert_eq!(refused.details.unwrap()["current"], second);
    let refused = store::delete(&db, ME, &id, 1).unwrap_err();
    assert_eq!(refused.code, "stale_version");
    store::delete(&db, ME, &id, 2).unwrap();
    assert_eq!(store::get(&db, ME, &id).unwrap_err().code, "not_found");
}

#[tokio::test]
async fn another_owner_finds_nothing() {
    let b = bench(Fake::default().sticks(&["a"]));
    let id = b.save(task(vec![command("a", &[])]));
    let run = id_of(&b.engine.start_run(&new_run(&id, "k")).unwrap().0);
    let saved = store::get(&b.db, ME, &id).unwrap().definition;
    let other = "user-2";
    let theirs = NewRun {
        owner: other.into(),
        ..new_run(&id, "k")
    };
    let codes = [
        store::get(&b.db, other, &id).unwrap_err().code,
        store::update(&b.db, other, &id, &saved).unwrap_err().code,
        store::delete(&b.db, other, &id, 1).unwrap_err().code,
        store::run_json(&b.db, other, &run).unwrap_err().code,
        b.engine.start_run(&theirs).unwrap_err().code,
        b.engine.stop(other, &run).unwrap_err().code,
        b.engine.retry(other, &run, "a").unwrap_err().code,
    ];
    assert_eq!(codes, ["not_found"; 7]);
    assert!(store::list(&b.db, other).unwrap().is_empty());
    assert!(store::runs(&b.db, other, None, None, 50)
        .unwrap()
        .is_empty());
    assert_eq!(b.see(&run)["state"], "running");
}

// ─── Fixtures of the contract ──────────────────────────────────────────────

macro_rules! fixture {
    ($name:literal) => {
        serde_json::from_str::<Value>(include_str!(concat!(
            "../../../../docs/contracts/automation-tasks/fixtures/",
            $name,
            ".json"
        )))
        .unwrap()
    };
}

#[test]
fn hashes_match_the_fixtures() {
    for file in [
        fixture!("approval-text-3"),
        fixture!("approval-call-2-tries"),
    ] {
        let approval = &file["approval"];
        let text = |v: &Value| v.as_str().unwrap().to_string();
        let mut items = Vec::new();
        for item in approval["items"].as_array().unwrap() {
            let hash = canon::action_hash(&item["action"]);
            assert_eq!(item["actionHash"], json!(hash));
            items.push((text(&item["effectId"]), text(&item["stepId"]), hash));
        }
        let hash = canon::approval_hash(&text(&approval["id"]), &text(&approval["runId"]), &items);
        assert_eq!(approval["hash"], json!(hash));
    }
}

#[test]
fn canonical_json_sorts_and_escapes() {
    let value = json!({ "b": [1, 1.5, 1e21, null], "a": "é/\"\n", "A": true });
    assert_eq!(
        canon::canonical(&value),
        "{\"A\":true,\"a\":\"é/\\\"\\n\",\"b\":[1,1.5,1e+21,null]}"
    );
}

#[test]
fn definition_fixtures_are_valid_and_their_references_fill_in() {
    for file in [
        fixture!("definition-chase-unpaid-invoices"),
        fixture!("definition-fix-a-bug"),
        fixture!("definition-morning-iphone"),
    ] {
        if let Err(e) = validate::check(&file) {
            panic!("{}: {:?}", file["name"], e.details);
        }
    }
    let def = validate::check(&fixture!("definition-fix-a-bug")).unwrap();
    let mut ctx = refs::Ctx {
        start: json!({ "number": 7 }),
        ..Default::default()
    };
    let Kind::App(app) = &def.step("more_detail").unwrap().kind else {
        panic!("more_detail is an app step");
    };
    let args = refs::fill(&Value::Object(app.args.clone()), &ctx).unwrap();
    assert_eq!(args["number"], json!(7), "a lone reference keeps its type");
    let Kind::App(app) = &def.step("open_pr").unwrap().kind else {
        panic!("open_pr is an app step");
    };
    let args = Value::Object(app.args.clone());
    let missing = refs::fill(&args, &ctx).unwrap_err();
    assert!(missing.0.contains("steps.fix."));
    // A value that looks like a reference stays text.
    let fix = json!({ "branch": "{{start.number}}", "notes": "Done" });
    ctx.steps.insert("fix".into(), fix);
    let args = refs::fill(&args, &ctx).unwrap();
    assert_eq!(args["head"], "{{start.number}}");
}

#[tokio::test]
async fn a_run_has_the_fields_of_the_fixture() {
    let b = bench(Fake::default());
    let run = b.run(task(vec![command("a", &[])]));
    let seen = b.until(&run, "done").await;
    let keys = |v: &Value| -> HashSet<String> { v.as_object().unwrap().keys().cloned().collect() };
    let fixture = fixture!("run-done");
    assert_eq!(keys(&seen), keys(&fixture["run"]));
    assert_eq!(keys(&seen["steps"][0]), keys(&fixture["run"]["steps"][0]));
}
