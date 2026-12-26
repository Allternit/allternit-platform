//! iPhone steps, replays, plans and drafts through the real routes, engine and database. Stand-ins
//! only at the edges: the phone's app, the Desktop window and the program that talks to the model.

use super::effects_tests::states;
use super::routes_tests::{bench, code, Bench};
use crate::phone_app::{self, TestControl};
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};
use std::time::Duration;

fn task(step: Value) -> Value {
    json!({
        "format": 1, "name": "Evening", "enabled": true, "runsOn": null, "brain": null,
        "start": { "kind": "ask" }, "inputs": [],
        "limits": { "maxRunsPerDay": 20, "maxStepsPerRun": 100 }, "steps": [step]
    })
}

impl Bench {
    /// Save a task of one step, `do`, and start it. Returns the run's id.
    async fn begin(&self, step: Value) -> String {
        let id = self.save(task(step)).await;
        let path = format!("/automation/flows/{id}/run");
        let key = [("idempotency-key", id.as_str())];
        let body = json!({ "source": "hand" });
        let (status, run) = self.call("me", "POST", &path, body, &key).await;
        assert_eq!(status, 201, "{run}");
        run["run"]["id"].as_str().unwrap().to_string()
    }

    /// The step's time to look again has come.
    fn look_again(&self, run: &str) {
        self.sql(
            "UPDATE flow_steps SET wake_at = '2020-01-01T00:00:00.000Z' WHERE run_id = ?1",
            [run],
        );
        self.engine.tick();
    }

    async fn approve(&self, run: &str) -> Value {
        self.until(run, "needs_you").await;
        let approval = self.pending(run).await;
        let (status, answer) = self.say(&approval, "approve").await;
        assert_eq!(status, 200, "{answer}");
        approval
    }
}

// ─── iPhone ────────────────────────────────────────────────────────────────

/// Only one test at a time holds this account's phone.
static ONE_PHONE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
const PHONE: &str = "7d0f4c1e-0b5a-4f57-9a3e-2f1b8c6d5e40";

struct Phone {
    /// Every shortcut it was told to run.
    ran: Arc<Mutex<Vec<Value>>>,
    control: TestControl,
}

impl Phone {
    fn times(&self) -> usize {
        self.ran.lock().unwrap().len()
    }
}

/// The iPhone's app: it says what it can do, and `says` answers a shortcut.
async fn phone(says: impl Fn(&Value) -> Value + Send + 'static) -> Phone {
    let ran: Arc<Mutex<Vec<Value>>> = Arc::default();
    let seen = ran.clone();
    let control = phone_app::test_iphone("me", PHONE, move |method, params| {
        if method == "device.describe" {
            return json!({ "ok": true, "detail": { "foreground": true, "catalog": {
                "actions_shortcut": { "name": "Allternit Actions", "action_list": [
                    { "id": "reminders.create", "kind": "create" },
                    { "id": "reminders.list", "kind": "read" },
                ] },
                "apps": [],
            } } });
        }
        seen.lock().unwrap().push(params.clone());
        says(params)
    })
    .await;
    Phone { ran, control }
}

fn did(output: &str) -> Value {
    json!({ "ok": true, "verified": true, "detail": { "output": output } })
}

fn did_not(error: &str) -> Value {
    json!({ "ok": false, "verified": false, "detail": { "error": error, "message": "No." } })
}

fn remind() -> Value {
    json!({ "id": "do", "kind": "iphone", "title": "Remind me", "after": [], "app": "allternit",
            "action": "reminders.create", "params": { "title": "Milk" } })
}

#[tokio::test]
async fn an_iphone_write_waits_for_a_yes_and_happens_once() {
    let _one = ONE_PHONE.lock().await;
    let (b, phone) = (bench().await, phone(|_| did("Added")).await);
    let run = b.begin(remind()).await;
    b.until(&run, "needs_you").await;
    assert_eq!(phone.times(), 0);
    let approval = b.pending(&run).await;
    let action = &approval["items"][0]["action"];
    assert_eq!(
        (&action["tool"], &action["args"]["params"]["title"]),
        (&json!("reminders.create"), &json!("Milk"))
    );
    b.approve(&run).await;
    let done = b.until(&run, "done").await;
    assert_eq!(
        done["steps"][0]["result"],
        json!({ "output": "Added" }),
        "{done}"
    );
    b.restart();
    assert_eq!(phone.times(), 1);
    let told = phone.ran.lock().unwrap()[0].clone();
    assert_eq!(told["name"], "Allternit Actions");
    let input = json!({ "action": "reminders.create", "params": { "title": "Milk" } });
    assert_eq!(told["input"], input);
    phone.control.release().await;
}

#[tokio::test]
async fn a_phone_that_is_away_is_waited_for_and_a_read_needs_no_yes() {
    let _one = ONE_PHONE.lock().await;
    let b = bench().await;
    let mut step = remind();
    step["action"] = json!("reminders.list");
    let run = b.begin(step).await;
    let waits = b.until(&run, "waiting").await;
    assert_eq!(waits["waiting"]["reason"], "phone_offline", "{waits}");
    let phone = phone(|_| did("Milk")).await;
    b.look_again(&run);
    let done = b.until(&run, "done").await;
    assert_eq!(done["steps"][0]["result"]["output"], "Milk");
    assert_eq!((states(&done).len(), phone.times()), (0, 1));
    phone.control.release().await;
}

#[tokio::test]
async fn a_missing_shortcut_can_be_added_under_the_same_yes() {
    let _one = ONE_PHONE.lock().await;
    let b = bench().await;
    let added = Arc::new(Mutex::new(false));
    let there = added.clone();
    let phone = phone(move |_| match *there.lock().unwrap() {
        true => did("Watered"),
        false => did_not("shortcut_not_installed"),
    })
    .await;
    let step = json!({ "id": "do", "kind": "iphone", "title": "Water the plants", "after": [],
                       "app": "shortcuts", "shortcut": "Water plants" });
    let run = b.begin(step).await;
    b.approve(&run).await;
    let mut now = Value::Null;
    for _ in 0..100 {
        now = b.run_now(&run).await;
        if now["needsYou"]["reason"] == "shortcut_missing" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(now["needsYou"]["reason"], "shortcut_missing", "{now}");
    assert_eq!(states(&now), ["approved"]);
    *added.lock().unwrap() = true;
    let path = format!("/automation/runs/{run}/steps/do/retry");
    let (status, answer) = b.as_me("POST", &path, json!({})).await;
    assert_eq!(status, 200, "{answer}");
    let done = b.until(&run, "done").await;
    assert_eq!(done["steps"][0]["result"]["output"], "Watered");
    assert_eq!(phone.times(), 2);
    phone.control.release().await;
}

#[tokio::test]
async fn an_iphone_write_without_an_answer_is_unknown_and_never_repeated() {
    let _one = ONE_PHONE.lock().await;
    let (b, phone) = (bench().await, phone(|_| did_not("timeout")).await);
    let run = b.begin(remind()).await;
    b.approve(&run).await;
    for _ in 0..100 {
        if b.run_now(&run).await["steps"][0]["state"] == "result_unknown" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let now = b.run_now(&run).await;
    assert_eq!(states(&now), ["result_unknown"], "{now}");
    let again = b.restart();
    again.look_again(&run);
    let path = format!("/automation/runs/{run}/steps/do/retry");
    let (status, answer) = again.as_me("POST", &path, json!({})).await;
    assert_eq!((status, code(&answer)), (409, "not_retryable"));
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(phone.times(), 1);
    phone.control.release().await;
}

#[tokio::test]
async fn an_iphone_step_never_sends_a_message() {
    let _one = ONE_PHONE.lock().await;
    let (b, phone) = (bench().await, phone(|_| did("Sent")).await);
    let mut mail = remind();
    mail["action"] = json!("mail.send");
    let body = json!({ "definition": task(mail) });
    let (status, answer) = b.call("me", "POST", "/automation/flows", body, &[]).await;
    assert_eq!((status, code(&answer)), (422, "send_type_not_allowed"));
    // The same through Allternit's own shortcut, named as if it were the person's.
    let step = json!({ "id": "do", "kind": "iphone", "title": "Send", "after": [],
                       "app": "shortcuts", "shortcut": "Allternit Actions" });
    let run = b.begin(step).await;
    let failed = b.until(&run, "failed").await;
    assert_eq!(failed["error"]["code"], "send_type_not_allowed", "{failed}");
    assert_eq!((states(&failed).len(), phone.times()), (0, 0));
    phone.control.release().await;
}
