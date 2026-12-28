//! Nothing leaves without a yes, and nothing goes out twice: the real routes, engine, driver and
//! database. Only the connector service, where an email would leave this computer, is a stand-in.

use super::approvals::{self, Answer, Applied, Decision, Queued};
use super::errors::FlowError;
use super::routes_tests::{bench, code, started, Bench, PROOF};
use crate::enterprise_auth::CredentialContext;
use axum::extract::Path;
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Extension, Json, Router};
use chrono::{Duration, Utc};
use rusqlite::params;
use serde_json::{json, Value};
use std::sync::{mpsc, Mutex, Once};
use std::time::Duration as Wait;

/// Every address the service was asked to email. Each test uses its own.
static ASKED: Mutex<Vec<String>> = Mutex::new(Vec::new());
const SLOW: Wait = Wait::from_secs(2);

pub(super) fn times(address: &str) -> usize {
    ASKED
        .lock()
        .unwrap()
        .iter()
        .filter(|a| *a == address)
        .count()
}

/// Saved drafts and threads in the person's mail: its id and who it goes to now.
static MAILBOX: Mutex<Vec<(String, String)>> = Mutex::new(Vec::new());

fn put(id: &str, to: Option<&str>) {
    let mut all = MAILBOX.lock().unwrap();
    all.retain(|(known, _)| known != id);
    all.extend(to.map(|to| (id.to_string(), to.to_string())));
}

/// Gmail with one saved draft or thread per id. A draft that was sent is gone, and an answered
/// thread has another last message.
fn gmail(action: &str, input: &Value) -> (StatusCode, Json<Value>) {
    let id = [&input["draftId"], &input["threadId"]]
        .iter()
        .find_map(|v| v.as_str())
        .unwrap()
        .to_string();
    let to = MAILBOX
        .lock()
        .unwrap()
        .iter()
        .find(|(known, _)| *known == id)
        .map(|(_, to)| to.clone());
    let Some(to) = to else {
        let gone = json!({ "success": false, "message": "socket hang up" });
        return (StatusCode::INTERNAL_SERVER_ERROR, Json(gone));
    };
    let reply = json!({
        "to": [{ "address": to, "name": "Ana" }], "cc": [], "bcc": [], "subject": "Re: Order 7",
        "inReplyToFrom": { "address": to }, "replyToDiffers": false, "messageId": format!("of {id}"),
    });
    let data = match action {
        "get_draft" => {
            let engine = &base64::engine::general_purpose::URL_SAFE_NO_PAD;
            let words = "<p>It is <a href=\"https://shop.test/7\">on its way</a></p>";
            let words = base64::Engine::encode(engine, words);
            json!({ "id": id, "message": {
                "messageId": "m1", "threadId": "t1", "subject": "Re: Order 7", "attachmentList": [],
                "payload": {
                    "mimeType": "text/html", "filename": "", "body": { "size": 60, "data": words },
                    "headers": [{ "name": "To", "value": format!("\"Ana, shop\" <{to}>") }],
                },
            }})
        }
        "resolve_reply" => reply,
        "reply_to_thread" if input["approvedReply"] != reply => {
            let no = json!({ "success": false, "message": "not the approved reply" });
            return (StatusCode::CONFLICT, Json(no));
        }
        "send_draft" | "reply_to_thread" => {
            ASKED.lock().unwrap().push(id.clone());
            put(&id, None);
            json!({ "id": "sent" })
        }
        other => panic!("{other}"),
    };
    let done = json!({ "success": true, "data": data });
    (StatusCode::OK, Json(done))
}

async fn act(Path(action): Path<String>, Json(sent): Json<Value>) -> (StatusCode, Json<Value>) {
    if let Some(action) = action.strip_prefix("gmail.") {
        return gmail(action, &sent["input"]);
    }
    let to = sent["input"]["to"].as_str().unwrap().to_string();
    ASKED.lock().unwrap().push(to.clone());
    if to.starts_with("slow") {
        tokio::time::sleep(SLOW).await;
    }
    if to.starts_with("bad") {
        let no = json!({ "success": false, "message": "No such mailbox", "errorCode": "invalid" });
        return (StatusCode::BAD_REQUEST, Json(no));
    }
    if to.starts_with("lost") {
        let gone = json!({ "success": false, "message": "socket hang up" });
        return (StatusCode::INTERNAL_SERVER_ERROR, Json(gone));
    }
    let done = json!({ "success": true, "data": { "id": format!("mail for {to}") } });
    (StatusCode::OK, Json(done))
}

/// The service runs on its own thread: it outlives the runtime of the test that needed it first.
fn service() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        let (ready, port) = mpsc::channel();
        std::thread::spawn(move || {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap();
            runtime.block_on(async move {
                let provider = json!({ "actions": [
                    { "id": "testmail.send_email", "name": "send_email" },
                    { "id": "gmail.send_draft", "name": "send_draft" },
                    { "id": "gmail.reply_to_thread", "name": "reply_to_thread" }
                ]});
                let app = Router::new()
                    .route(
                        "/api/providers/:id",
                        get(move || async move { Json(provider) }),
                    )
                    .route("/v1/actions/:id", post(act))
                    // A kept connection would belong to a runtime that is gone in the next test.
                    .layer(axum::middleware::map_response(
                        |mut answer: axum::response::Response| async move {
                            let close = axum::http::HeaderValue::from_static("close");
                            answer.headers_mut().insert("connection", close);
                            answer
                        },
                    ));
                let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
                ready.send(listener.local_addr().unwrap()).unwrap();
                axum::serve(listener, app).await.unwrap();
            });
        });
        let url = format!("http://{}", port.recv().unwrap());
        std::env::set_var("ALLTERNIT_CONNECTOR_SIDECAR_URL", url);
    });
}

fn emails() -> Value {
    json!({
        "format": 1, "name": "Late orders", "enabled": true, "runsOn": null, "brain": null,
        "start": { "kind": "ask" }, "inputs": [{ "name": "people", "required": true }],
        "limits": { "maxRunsPerDay": 20, "maxStepsPerRun": 100 },
        "steps": [
            { "id": "ask", "kind": "ask", "title": "You say yes", "after": [],
              "covers": ["send"], "ifNoAnswer": "wait" },
            { "id": "send", "kind": "app", "title": "Email the customers", "after": ["ask"],
              "connectorId": "testmail", "tool": "send_email",
              "args": { "to": "{{item}}", "body": "Your secret order is late" },
              "forEach": "{{inputs.people}}" }
        ]
    })
}

/// A started run of [`emails`] and the approval it waits for.
pub(super) struct Asked {
    pub run: String,
    pub approval: Value,
}

impl Bench {
    pub(super) async fn ask(&self, people: &[&str]) -> Asked {
        service();
        let id = self.save(emails()).await;
        let path = format!("/automation/flows/{id}/run");
        let body = json!({ "source": "hand", "inputs": { "people": people } });
        let key = [("idempotency-key", id.as_str())];
        let (status, run) = self.call("me", "POST", &path, body, &key).await;
        assert_eq!(status, 201, "{run}");
        let run = run["run"]["id"].as_str().unwrap().to_string();
        self.until(&run, "needs_you").await;
        let approval = self.pending(&run).await;
        Asked { run, approval }
    }

    /// Start a task that does one thing in Gmail, which asks for itself.
    async fn gmail(&self, tool: &str, args: Value) -> String {
        service();
        let id = self
            .save(json!({
                "format": 1, "name": "Order 7", "enabled": true, "runsOn": null, "brain": null,
                "start": { "kind": "ask" }, "inputs": [],
                "limits": { "maxRunsPerDay": 20, "maxStepsPerRun": 100 },
                "steps": [{ "id": "send", "kind": "app", "title": "Answer Ana", "after": [],
                            "connectorId": "gmail", "tool": tool, "args": args }]
            }))
            .await;
        let path = format!("/automation/flows/{id}/run");
        let key = [("idempotency-key", id.as_str())];
        let body = json!({ "source": "hand" });
        let (status, run) = self.call("me", "POST", &path, body, &key).await;
        assert_eq!(status, 201, "{run}");
        run["run"]["id"].as_str().unwrap().to_string()
    }

    pub(super) async fn as_me(&self, method: &str, path: &str, body: Value) -> (u16, Value) {
        let proof = crate::subscription_routes::test_desktop_proof();
        self.call("me", method, path, body, &[(PROOF, proof.as_str())])
            .await
    }

    /// The run's one open approval, as the review screen gets it.
    pub(super) async fn pending(&self, run: &str) -> Value {
        let (_, all) = self.get("me", "/automation/approvals?state=pending").await;
        let all = all["approvals"].as_array().unwrap();
        let mine: Vec<&Value> = all.iter().filter(|a| a["runId"] == *run).collect();
        assert_eq!(mine.len(), 1, "{all:?}");
        let path = format!("/automation/approvals/{}", mine[0]["id"].as_str().unwrap());
        let (status, full) = self.as_me("GET", &path, Value::Null).await;
        assert_eq!(status, 200, "{full}");
        full["approval"].clone()
    }

    pub(super) async fn say(&self, approval: &Value, decision: &str) -> (u16, Value) {
        let id = approval["id"].as_str().unwrap();
        let path = format!("/automation/approvals/{id}/decision");
        let body = json!({ "decision": decision, "hash": approval["hash"] });
        self.as_me("POST", &path, body).await
    }

    pub(super) async fn run_now(&self, run: &str) -> Value {
        let (_, found) = self.get("me", &format!("/automation/runs/{run}")).await;
        found["run"].clone()
    }

    pub(super) async fn until(&self, run: &str, state: &str) -> Value {
        for _ in 0..200 {
            let now = self.run_now(run).await;
            if now["state"] == *state {
                return now;
            }
            tokio::time::sleep(Wait::from_millis(50)).await;
        }
        panic!("never {state}: {}", self.run_now(run).await);
    }

    /// The approval is stored and this computer dies before the next thing happens: the work that
    /// would follow needs a runtime, and this thread has none.
    pub(super) fn yes_then_die(&self, approval: &Value) {
        let (db, engine) = (self.state.db.clone(), self.engine.clone());
        let (id, answer) = (approval["id"].as_str().unwrap().to_string(), yes(approval));
        let died = std::thread::spawn(move || {
            approvals::decide(&db, &engine, "me", &id, &answer).map(|_| ())
        })
        .join();
        assert!(died.is_err());
    }

    /// The same computer after a restart.
    pub(super) fn restart(&self) -> Bench {
        let again = started(self.state.clone(), self.dir.clone());
        again.engine.recover();
        again.engine.tick();
        again
    }
}

fn yes(approval: &Value) -> Answer {
    Answer {
        decision: Decision::Approve,
        hash: approval["hash"].as_str().unwrap().into(),
        note: None,
    }
}

pub(super) fn states(run: &Value) -> Vec<&str> {
    let effects = run["effects"].as_array().unwrap();
    effects
        .iter()
        .map(|e| e["state"].as_str().unwrap())
        .collect()
}

async fn reached(address: &str) {
    for _ in 0..200 {
        if times(address) > 0 {
            return;
        }
        tokio::time::sleep(Wait::from_millis(50)).await;
    }
    panic!("{address} was never asked for");
}

#[tokio::test]
async fn emails_wait_for_one_yes_to_exactly_what_was_shown() {
    let b = bench().await;
    let asked = b.ask(&["ana@one", "bo@one"]).await;
    let a = &asked.approval;
    assert_eq!(a["items"].as_array().unwrap().len(), 2);
    assert_eq!(a["items"][1]["action"]["args"]["to"], "bo@one");
    assert_eq!(
        a["items"][1]["display"]["recipients"],
        json!([{ "address": "bo@one" }])
    );
    // What drives the push says nothing about the message.
    let conn = b.state.db.connect().unwrap();
    let ledger = |kind: &str| -> Vec<String> {
        let mut found = conn
            .prepare("SELECT payload FROM runtime_user_events WHERE event_type = ?1")
            .unwrap();
        let rows = found.query_map([kind], |r| r.get(0)).unwrap();
        rows.map(Result::unwrap).collect()
    };
    let told = ledger("approval.requested");
    assert_eq!(told.len(), 1);
    assert!(told[0].contains(a["id"].as_str().unwrap()), "{told:?}");
    assert!(!told[0].contains("secret"), "{told:?}");

    let mut other = a.clone();
    other["hash"] = json!("sha256:other");
    let (status, answer) = b.say(&other, "approve").await;
    assert_eq!((status, code(&answer)), (409, "approval_changed"));
    // Somebody changed the text behind the screen.
    let change = |body: &str| {
        b.sql(
            "UPDATE flow_effects SET action = json_set(action, '$.args.body', ?1) WHERE run_id = ?2
             AND item_index = 1",
            params![body, asked.run],
        )
    };
    change("Send money");
    let (status, answer) = b.say(a, "approve").await;
    assert_eq!((status, code(&answer)), (409, "approval_changed"));
    assert_eq!(states(&b.run_now(&asked.run).await), ["frozen", "frozen"]);
    assert_eq!((times("ana@one"), times("bo@one")), (0, 0));

    change("Your secret order is late");
    let (status, answer) = b.say(a, "approve").await;
    assert_eq!(
        (status, &answer["approval"]["state"]),
        (200, &json!("approved")),
        "{answer}"
    );
    let done = b.until(&asked.run, "done").await;
    assert_eq!(
        done["steps"][1]["result"]["items"][1],
        json!({ "item": "bo@one", "output": { "id": "mail for bo@one" } })
    );
    // The same answer again is fine, another one is too late, and neither sends.
    assert_eq!(b.say(a, "approve").await.0, 200);
    let (status, answer) = b.say(a, "reject").await;
    assert_eq!((status, code(&answer)), (409, "already_resolved"));
    assert_eq!((times("ana@one"), times("bo@one")), (1, 1));
    assert_eq!(ledger("approval.resolved").len(), 1);
}

#[tokio::test]
async fn a_crash_while_sending_never_sends_again() {
    let b = bench().await;
    let asked = b.ask(&["slow@crash", "next@crash"]).await;
    assert_eq!(b.say(&asked.approval, "approve").await.0, 200);
    reached("slow@crash").await;

    let after = b.restart();
    let run = after.run_now(&asked.run).await;
    assert_eq!(run["steps"][1]["state"], "result_unknown", "{run}");
    // Even once the first go comes back.
    tokio::time::sleep(SLOW + Wait::from_millis(500)).await;
    after.engine.tick();
    assert_eq!((times("slow@crash"), times("next@crash")), (1, 0));

    let path = format!("/automation/runs/{}/steps/send/resolve-unknown", asked.run);
    let (status, answer) = after.as_me("POST", &path, json!({ "wentOut": true })).await;
    assert_eq!(status, 200, "{answer}");
    let done = after.until(&asked.run, "done").await;
    assert_eq!(done["steps"][1]["result"]["items"][0]["confirmed"], true);
    assert_eq!((times("slow@crash"), times("next@crash")), (1, 1));
}

#[tokio::test]
async fn a_restart_between_the_yes_and_the_send_sends_once() {
    let b = bench().await;
    let asked = b.ask(&["ana@restart"]).await;
    b.yes_then_die(&asked.approval);
    assert_eq!(times("ana@restart"), 0);
    let after = b.restart();
    after.until(&asked.run, "done").await;
    after.restart();
    tokio::time::sleep(Wait::from_millis(300)).await;
    assert_eq!(times("ana@restart"), 1);
}

#[tokio::test]
async fn arguments_that_changed_after_the_yes_are_not_sent() {
    let b = bench().await;
    let asked = b.ask(&["ana@changed", "bo@changed"]).await;
    b.yes_then_die(&asked.approval);
    b.sql(
        "UPDATE flow_runs SET inputs = '{\"people\":[\"ana@changed\",\"eve@changed\"]}' WHERE id = ?1",
        [&asked.run],
    );
    let after = b.restart();
    let run = after.until(&asked.run, "failed").await;
    assert_eq!(run["error"]["code"], "approval_changed", "{run}");
    assert_eq!(states(&run), ["cancelled", "cancelled"]);
    for who in ["ana@changed", "bo@changed", "eve@changed"] {
        assert_eq!(times(who), 0, "{who}");
    }
}

/// The two ways to send something that the arguments only point at.
fn by_reference(name: &str) -> [(&'static str, String, Value); 2] {
    let (draft, thread) = (format!("draft-{name}"), format!("thread-{name}"));
    let saved = json!({ "draftId": draft });
    let reply = json!({ "threadId": thread, "messageBody": "It is on its way" });
    [
        ("send_draft", draft, saved),
        ("reply_to_thread", thread, reply),
    ]
}

#[tokio::test]
async fn a_reply_and_a_saved_draft_show_who_gets_them_and_go_out_once() {
    let b = bench().await;
    for (tool, id, args) in by_reference("shown") {
        put(&id, Some("ana@shop.test"));
        let run = b.gmail(tool, args).await;
        b.until(&run, "needs_you").await;
        let approval = b.pending(&run).await;
        let item = &approval["items"][0];
        assert_eq!(item["display"]["recipients"][0]["address"], "ana@shop.test");
        let shown = &item["action"]["args"]["approvedReply"];
        assert_eq!(shown["to"][0]["address"], "ana@shop.test", "{shown}");
        assert_eq!((&shown["cc"], &shown["bcc"]), (&json!([]), &json!([])));
        assert_eq!(shown["subject"], "Re: Order 7");
        assert_eq!(shown["files"], json!([]));
        let body = shown["body"].as_str().unwrap();
        assert!(body.contains("on its way"), "{body}");
        if tool == "send_draft" {
            assert_eq!(shown["to"][0]["name"], "Ana, shop");
            assert!(body.contains("https://shop.test/7"), "{body}");
        }
        assert_eq!(times(&id), 0);
        assert_eq!(b.say(&approval, "approve").await.0, 200);
        // After the send the draft is gone, and the run still ends with this one send.
        let done = b.until(&run, "done").await;
        assert_eq!(states(&done), ["sent"]);
        assert_eq!(times(&id), 1);
    }
}

#[tokio::test]
async fn a_reply_or_draft_that_changed_after_the_yes_is_not_sent() {
    for (tool, id, args) in by_reference("changed") {
        let b = bench().await;
        put(&id, Some("ana@shop.test"));
        let run = b.gmail(tool, args).await;
        b.until(&run, "needs_you").await;
        b.yes_then_die(&b.pending(&run).await);
        put(&id, Some("eve@shop.test"));
        let after = b.restart().until(&run, "failed").await;
        assert_eq!(after["error"]["code"], "approval_changed", "{after}");
        assert_eq!(times(&id), 0);
    }
}

#[tokio::test]
async fn a_reply_or_draft_that_cannot_be_read_is_not_asked_about_or_sent() {
    let b = bench().await;
    for (tool, id, args) in by_reference("unread") {
        // Not there, and then with an answer that a step made up.
        let run = b.gmail(tool, args.clone()).await;
        let failed = b.until(&run, "failed").await;
        assert_eq!(states(&failed), Vec::<&str>::new());
        put(&id, Some("ana@shop.test"));
        let mut made_up = args;
        made_up["approvedReply"] = json!({ "to": [{ "address": "ana@shop.test" }] });
        let run = b.gmail(tool, made_up).await;
        b.until(&run, "failed").await;
        assert_eq!(times(&id), 0);
    }
}

#[tokio::test]
async fn a_reply_waits_when_mail_cannot_be_reached_right_before_the_send() {
    let b = bench().await;
    let [_, (tool, id, args)] = by_reference("away");
    put(&id, Some("ana@shop.test"));
    let run = b.gmail(tool, args).await;
    b.until(&run, "needs_you").await;
    b.yes_then_die(&b.pending(&run).await);
    put(&id, None);
    let after = b.restart();
    after.until(&run, "waiting").await;
    assert_eq!(times(&id), 0);
    put(&id, Some("ana@shop.test"));
    b.sql(
        "UPDATE flow_steps SET wake_at = '2020-01-01T00:00:00.000Z' WHERE run_id = ?1",
        [&run],
    );
    after.engine.tick();
    let done = after.until(&run, "done").await;
    assert_eq!(states(&done), ["sent"]);
    assert_eq!(times(&id), 1);
}

#[tokio::test]
async fn another_default_account_after_the_yes_sends_nothing() {
    let b = bench().await;
    let account = |id: &str, email: &str, is_default: bool| {
        b.sql(
            "INSERT INTO connector_connections (id, connector_id, user_id, auth_type, status,
                                                account, account_key, is_default)
             VALUES (?1, 'testmail', 'me', 'oauth2', 'connected', ?2, ?2, ?3)",
            params![id, email, is_default],
        )
    };
    account("work", "mia@work", true);
    account("home", "mia@home", false);
    let asked = b.ask(&["ana@account"]).await;
    let item = &asked.approval["items"][0];
    assert_eq!(item["action"]["account"]["name"], "mia@work");
    b.yes_then_die(&asked.approval);
    b.sql(
        "UPDATE connector_connections SET is_default = (id = 'home') WHERE connector_id = 'testmail'",
        [],
    );
    let run = b.restart().until(&asked.run, "failed").await;
    assert_eq!(run["error"]["code"], "approval_changed", "{run}");
    assert_eq!(times("ana@account"), 0);
}

#[tokio::test]
async fn a_yes_older_than_a_day_sends_nothing_and_asks_again() {
    let b = bench().await;
    let asked = b.ask(&["ana@late"]).await;
    b.yes_then_die(&asked.approval);
    b.sql(
        "UPDATE flow_approvals SET valid_until = '2020-01-01T00:00:00.000Z' WHERE run_id = ?1",
        [&asked.run],
    );
    let after = b.restart();
    after.until(&asked.run, "needs_you").await;
    let again = after.pending(&asked.run).await;
    assert_ne!(again["id"], asked.approval["id"]);
    assert_eq!(times("ana@late"), 0);
    assert_eq!(after.say(&again, "approve").await.0, 200);
    after.until(&asked.run, "done").await;
    assert_eq!(times("ana@late"), 1);
}

#[tokio::test]
async fn one_refused_email_does_not_stop_the_others() {
    let b = bench().await;
    let asked = b.ask(&["ana@some", "bad@some", "bo@some"]).await;
    assert_eq!(b.say(&asked.approval, "approve").await.0, 200);
    let run = b.until(&asked.run, "failed").await;
    assert_eq!(states(&run), ["sent", "failed", "sent"]);
    let message = run["error"]["message"].as_str().unwrap();
    assert!(message.contains("2 of 3 went out"), "{message}");
    assert!(message.contains("bad@some"), "{message}");
    assert!(message.contains("No such mailbox"), "{message}");
    for who in ["ana@some", "bad@some", "bo@some"] {
        assert_eq!(times(who), 1, "{who}");
    }
}

#[tokio::test]
async fn an_unknown_one_stops_the_rest_until_a_person_looked() {
    let b = bench().await;
    let asked = b.ask(&["ana@gone", "lost@gone", "bo@gone"]).await;
    assert_eq!(b.say(&asked.approval, "approve").await.0, 200);
    let run = b.until(&asked.run, "needs_you").await;
    assert_eq!(run["steps"][1]["state"], "result_unknown", "{run}");
    assert_eq!(states(&run), ["sent", "result_unknown", "approved"]);
    assert_eq!(times("bo@gone"), 0);
    let path = format!("/automation/runs/{}/steps/send/resolve-unknown", asked.run);
    let (status, answer) = b.as_me("POST", &path, json!({ "wentOut": true })).await;
    assert_eq!(status, 200, "{answer}");
    b.until(&asked.run, "done").await;
    for who in ["ana@gone", "lost@gone", "bo@gone"] {
        assert_eq!(times(who), 1, "{who}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn two_answers_at_once_are_one_answer() {
    let b = bench().await;
    for round in 0..5 {
        let who = format!("ana@race{round}");
        let asked = b.ask(&[who.as_str()]).await;
        let answers = [Decision::Approve, Decision::Reject].map(|decision| {
            let (db, engine) = (b.state.db.clone(), b.engine.clone());
            let id = asked.approval["id"].as_str().unwrap().to_string();
            let answer = Answer {
                decision,
                ..yes(&asked.approval)
            };
            tokio::task::spawn_blocking(move || approvals::decide(&db, &engine, "me", &id, &answer))
        });
        let [approve, reject] = answers;
        let (approve, reject) = (approve.await.unwrap(), reject.await.unwrap());
        let late = |e: Option<FlowError>| assert_eq!(e.unwrap().code, "already_resolved");
        if approve.is_ok() {
            late(reject.err());
            b.until(&asked.run, "done").await;
            assert_eq!(times(&who), 1);
        } else {
            late(approve.err());
            assert!(reject.is_ok());
            b.until(&asked.run, "stopped").await;
            assert_eq!(times(&who), 0);
        }
    }
}

#[tokio::test]
async fn needs_you_can_only_say_no() {
    let b = bench().await;
    let asked = b.ask(&["ana@inbox"]).await;
    let mine = || {
        let conn = b.state.db.connect().unwrap();
        let all = crate::inbox_needs::collect(&conn, "me", 30).unwrap();
        all.into_iter().find(|i| i["subkind"] == "flow_step")
    };
    let item = mine().unwrap();
    assert_eq!(item["detail"]["flow"]["approvalId"], asked.approval["id"]);
    assert_eq!(item["contentHash"], asked.approval["hash"]);
    let path = format!("/inbox/{}/approve", item["id"].as_str().unwrap());
    let hash = &asked.approval["hash"];

    let approve = json!({ "decision": "approve", "contentHash": hash });
    let (status, answer) = b.as_me("POST", &path, approve).await;
    assert_eq!(
        (status, &answer["error"]),
        (409, &json!("review_required")),
        "{answer}"
    );
    let deny = json!({ "decision": "deny", "contentHash": hash });
    let bot = [("x-allternit-agent-id", "bot_a")];
    let (status, _) = b.call("me", "POST", &path, deny.clone(), &bot).await;
    assert_eq!(status, 403);
    assert_eq!(b.run_now(&asked.run).await["state"], "needs_you");

    let (status, answer) = b.as_me("POST", &path, deny).await;
    assert_eq!(status, 200, "{answer}");
    let run = b.until(&asked.run, "stopped").await;
    assert_eq!(states(&run), ["cancelled"]);
    assert!(mine().is_none());
    assert_eq!(times("ana@inbox"), 0);
}

#[tokio::test]
async fn a_queued_yes_is_used_once() {
    let b = bench().await;
    let queued = |asked: &Asked, jti: &str| Queued {
        jti: jti.into(),
        approval_id: asked.approval["id"].as_str().unwrap().into(),
        run_id: asked.run.clone(),
        answer: yes(&asked.approval),
        iat: Utc::now() - Duration::hours(3),
    };
    let apply = |q: &Queued| approvals::decide_queued(&b.state.db, &b.engine, "me", q).unwrap();

    let asked = b.ask(&["ana@queued"]).await;
    let mut old = queued(&asked, "jti-old");
    old.iat = Utc::now() - Duration::hours(25);
    assert_eq!(apply(&old), Applied::Expired);
    let mut wrong = queued(&asked, "jti-wrong");
    wrong.answer.hash = "sha256:other".into();
    assert_eq!(apply(&wrong), Applied::RefusedHash);
    // A refused one stays refused.
    wrong.answer = yes(&asked.approval);
    assert_eq!(apply(&wrong), Applied::RefusedHash);

    let good = queued(&asked, "jti-good");
    assert_eq!(apply(&good), Applied::Applied);
    assert_eq!(apply(&good), Applied::Applied);
    assert_eq!(apply(&queued(&asked, "jti-late")), Applied::RefusedState);
    b.until(&asked.run, "done").await;
    assert_eq!(times("ana@queued"), 1);

    // The 24 hours count from when the person said it.
    let path = format!(
        "/automation/approvals/{}",
        asked.approval["id"].as_str().unwrap()
    );
    let (_, full) = b.as_me("GET", &path, Value::Null).await;
    let until = super::store::read_stamp(full["approval"]["validUntil"].as_str().unwrap()).unwrap();
    let left = until - Utc::now();
    assert!(
        left > Duration::hours(20) && left < Duration::hours(22),
        "{left}"
    );
}

#[tokio::test]
async fn an_api_key_starts_a_task_and_nothing_else() {
    let b = bench().await;
    let asked = b.ask(&["ana@key"]).await;
    let keyed = Bench {
        state: b.state.clone(),
        engine: b.engine.clone(),
        dir: b.dir.clone(),
        app: b.app.clone().layer(Extension(CredentialContext {
            credential_id: "key_1".into(),
            kind: "api_key",
            scopes: vec!["*".into()],
        })),
    };
    let (status, answer) = keyed.say(&asked.approval, "approve").await;
    assert_eq!((status, code(&answer)), (403, "forbidden_caller"));
    let (_, flows) = b.get("me", "/automation/flows").await;
    let flow = flows["automations"][0]["definition"]["id"]
        .as_str()
        .unwrap();
    let run = &asked.run;
    let whole = json!({ "definition": emails() });
    for (method, path, body) in [
        ("POST", "/automation/flows".to_string(), whole.clone()),
        ("PUT", format!("/automation/flows/{flow}"), whole),
        (
            "DELETE",
            format!("/automation/flows/{flow}?version=1"),
            Value::Null,
        ),
        ("POST", format!("/automation/runs/{run}/stop"), Value::Null),
        (
            "POST",
            format!("/automation/runs/{run}/steps/send/retry"),
            Value::Null,
        ),
    ] {
        let (status, answer) = keyed.as_me(method, &path, body).await;
        assert_eq!(
            (status, code(&answer)),
            (403, "forbidden_caller"),
            "{method} {path}"
        );
    }
    let path = format!("/automation/flows/{flow}/run");
    let body = json!({ "source": "api", "inputs": { "people": ["bo@key"] } });
    let key = [("idempotency-key", "by-key")];
    let (status, started) = keyed.call("me", "POST", &path, body, &key).await;
    assert_eq!(status, 201, "{started}");
    assert_eq!((times("ana@key"), times("bo@key")), (0, 0));
}
