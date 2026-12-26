//! Texts, calls and replies through the real routes, engine, driver and database. Two stand-ins, both
//! where something would leave this computer: Allternit's servers (which reach the carrier) and the
//! app on the person's phone.

use crate::channel_phone::{phone_key, resolve_thread_async, upsert_number};
use crate::channel_transports::{HttpReq, HttpResp, HttpSend};
use crate::flow::effects_tests::states;
use crate::flow::outside_tests::{ONE_PHONE, PHONE};
use crate::flow::routes_tests::{bench, Bench};
use crate::phone_app::{self, AppPlatform, TestControl};
use crate::phone_messages::{mirror_phone_grants, Grant, GrantSource};
use crate::thread_routes::ThreadRuntime;
use chrono::{Duration, Utc};
use rusqlite::params;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration as Wait;

const BOT: &str = "bot_scout01";
const LINE: &str = "+14155550100";
const ANA: &str = "+14155550123";
const BO: &str = "+14155550124";

// ─── Allternit's servers ───────────────────────────────────────────────────

/// What one test's server was asked, and what it says. Without an answer of its own it agrees.
#[derive(Default)]
struct Server {
    asked: Mutex<Vec<HttpReq>>,
    says: Mutex<HashMap<&'static str, Vec<Result<(u16, Value), String>>>>,
}

/// Every test has a server at an address of its own.
static SERVERS: Mutex<Vec<(String, Arc<Server>)>> = Mutex::new(Vec::new());

pub(super) struct Cloud;

#[async_trait::async_trait]
impl HttpSend for Cloud {
    async fn post_json(&self, req: HttpReq) -> Result<HttpResp, String> {
        let server = {
            let all = SERVERS.lock().unwrap();
            let own = all.iter().find(|(base, _)| req.url.starts_with(base));
            own.expect("a test's own server").1.clone()
        };
        let path = req.url.clone();
        server.asked.lock().unwrap().push(req);
        let mut says = server.says.lock().unwrap();
        let next = says
            .iter_mut()
            .find(|(end, left)| path.ends_with(**end) && !left.is_empty())
            .map(|(_, left)| left.remove(0));
        let count = server.asked.lock().unwrap().len();
        let (status, body) = next.unwrap_or_else(|| {
            Ok(if path.ends_with(DIAL) {
                (
                    200,
                    json!({ "room": format!("room-{count}"), "dialing": true }),
                )
            } else {
                (
                    200,
                    json!({ "ok": true, "messageId": format!("sms-{count}") }),
                )
            })
        })?;
        Ok(HttpResp { status, body })
    }
}

const TEXT: &str = "/channels/sms/send";
const DIAL: &str = "/phone/calls/outbound";
const CHECK: &str = "/check";
const CONTROL: &str = "/control";

impl Server {
    fn says(&self, end: &'static str, answer: Result<(u16, Value), String>) {
        let mut says = self.says.lock().unwrap();
        says.entry(end).or_default().push(answer);
    }

    fn refuses(&self, end: &'static str, code: &str) {
        self.says(end, Ok((403, json!({ "error": code }))));
    }

    fn asked(&self, end: &str) -> Vec<HttpReq> {
        let asked = self.asked.lock().unwrap();
        let mine = asked.iter().filter(|r| r.url.ends_with(end));
        mine.cloned().collect()
    }
}

// ─── A bot with a number ───────────────────────────────────────────────────

/// Only makes the session of a new thread; nothing is said in it.
struct Sessions;

impl ThreadRuntime for Sessions {
    async fn create_session(
        &self,
        _bot: &str,
        _name: &str,
        _title: &str,
        _canonical: bool,
        thread: &str,
    ) -> Result<String, String> {
        Ok(format!("ses-{thread}"))
    }
    async fn seed(&self, _session: &str, _text: &str) -> Result<(), String> {
        Ok(())
    }
    async fn handoff(
        &self,
        _session: &str,
        _reason: &str,
        _continuation: &str,
        _baton: Option<Value>,
    ) -> Result<(String, Value), String> {
        Err("not here".into())
    }
}

struct Line {
    b: Bench,
    server: Arc<Server>,
    /// The thread of each person who has texted the bot before.
    threads: HashMap<&'static str, String>,
}

async fn line() -> Line {
    let b = bench().await;
    let server = Arc::new(Server::default());
    let base = format!("https://{}.test", uuid::Uuid::new_v4());
    let own = (base.clone(), server.clone());
    SERVERS.lock().unwrap().push(own);
    b.sql(
        "INSERT INTO agents (id, user_id, name, model, provider, is_bot, config)
         VALUES (?1, 'me', 'Scout', 'm', 'p', 1, '{}')",
        [BOT],
    );
    number(&b, &base, "num-1", LINE);
    let mut threads = HashMap::new();
    for person in [ANA, BO] {
        let known = resolve_thread_async(&b.state.db, &Sessions, "num-1", person).await;
        threads.insert(person, known.unwrap().0);
    }
    Line { b, server, threads }
}

fn number(b: &Bench, base: &str, id: &str, e164: &str) {
    let db = &b.state.db;
    upsert_number(db, id, "me", BOT, e164, None).unwrap();
    let secret = json!({ "token": "tok", "numberId": id, "publicKey": "k", "cloudUrl": base });
    b.sql(
        "INSERT INTO provider_account_bindings
           (id, owner, vendor, auth_type, external_account_id, display_name, secret_ref,
            scopes_json, state, verified_at, created_at, updated_at)
         VALUES ('acct-' || ?1, 'me', 'sms', 'channel_oauth', ?1, ?2, ?3, '[]', 'CONNECTED',
                 't', 't', 't')",
        params![id, e164, crate::token_crypto::seal(&secret.to_string())],
    );
    b.sql(
        "UPDATE channel_phone_numbers SET account_id = 'acct-' || ?1 WHERE number_id = ?1",
        [id],
    );
}

fn asks_first(steps: Value) -> Value {
    let mut all = vec![json!({
        "id": "ask", "kind": "ask", "title": "You say yes", "after": [],
        "covers": ["do"], "ifNoAnswer": "wait"
    })];
    all.extend(steps.as_array().unwrap().iter().cloned());
    json!({
        "format": 1, "name": "Late orders", "enabled": true, "runsOn": null, "brain": null,
        "start": { "kind": "ask" }, "inputs": [],
        "limits": { "maxRunsPerDay": 20, "maxStepsPerRun": 100 }, "steps": all
    })
}

fn call_step() -> Value {
    json!([{ "id": "do", "kind": "call", "title": "Call Ana", "after": ["ask"], "fromBot": BOT,
             "to": ANA, "purpose": "Ask about the late order", "maxMinutes": 5, "tries": 2 }])
}

fn text_step(to: Value) -> Value {
    json!({ "id": "do", "kind": "text", "title": "Text them", "after": ["ask"],
            "from": "bot_number", "botId": BOT, "to": to, "body": "Your order is late" })
}

async fn begin(b: &Bench, steps: Value) -> String {
    let id = b.save(asks_first(steps)).await;
    start(b, &id).await
}

async fn start(b: &Bench, id: &str) -> String {
    let path = format!("/automation/flows/{id}/run");
    let key = [("idempotency-key", id)];
    let body = json!({ "source": "hand" });
    let (status, run) = b.call("me", "POST", &path, body, &key).await;
    assert_eq!(status, 201, "{run}");
    run["run"]["id"].as_str().unwrap().to_string()
}

async fn yes(b: &Bench, run: &str) -> Value {
    b.until(run, "needs_you").await;
    let approval = b.pending(run).await;
    let (status, answer) = b.say(&approval, "approve").await;
    assert_eq!(status, 200, "{answer}");
    approval
}

/// The step's time to look again has come.
fn look(b: &Bench, run: &str) {
    b.sql(
        "UPDATE flow_steps SET wake_at = '2020-01-01T00:00:00.000Z'
         WHERE run_id = ?1 AND state = 'waiting'",
        [run],
    );
    b.engine.tick();
}

/// Look until the run is as it should be.
async fn come_to(b: &Bench, run: &str, done: impl Fn(&Value) -> bool) -> Value {
    for _ in 0..200 {
        let now = b.run_now(run).await;
        if done(&now) {
            return now;
        }
        look(b, run);
        tokio::time::sleep(Wait::from_millis(50)).await;
    }
    panic!("never came to it: {}", b.run_now(run).await);
}

fn step<'a>(run: &'a Value, id: &str) -> &'a Value {
    let steps = run["steps"].as_array().unwrap();
    steps.iter().find(|s| s["stepId"] == *id).unwrap()
}

/// Give wrong second tries and repeats a chance to show up.
async fn settle_down(b: &Bench, run: &str) {
    for _ in 0..5 {
        look(b, run);
        tokio::time::sleep(Wait::from_millis(60)).await;
    }
}

impl Line {
    /// What the call worker reports of the latest call: that it is there, then `events`, which
    /// happened `ago`.
    fn hear(&self, call: &str, ago: Duration, events: &[(&str, Value)]) {
        let room = self.server.asked(DIAL).len();
        assert!(room > 0, "nobody was called");
        let thread = &self.threads[ANA];
        self.b.sql(
            "INSERT OR IGNORE INTO voice_calls (call_id, owner_id, bot_id, number_id, thread_id,
               session_id, from_e164, to_e164, direction, room, started_at)
             VALUES (?1, 'me', ?2, 'num-1', ?3, 'ses', ?4, ?5, 'outbound', ?6, 't')",
            params![call, BOT, thread, LINE, ANA, self.room()],
        );
        for (n, (kind, payload)) in events.iter().enumerate() {
            let mut payload = payload.clone();
            payload["callId"] = json!(call);
            payload["occurredAt"] = json!((Utc::now() - ago).to_rfc3339());
            let key = format!("call:{call}:{kind}:{n}");
            let by = ("bot", BOT);
            let db = &self.b.state.db;
            assert!(crate::gateway_runner::led(
                db,
                BOT,
                thread,
                None,
                kind,
                by,
                payload,
                Some(key)
            ));
        }
    }

    /// The room of the latest call, as the server named it.
    fn room(&self) -> String {
        let asked = self.server.asked.lock().unwrap();
        let last = asked.iter().rposition(|r| r.url.ends_with(DIAL)).unwrap();
        format!("room-{}", last + 1)
    }

    fn calls(&self) -> usize {
        self.server.asked(DIAL).len()
    }

    /// Nothing asked a second time, in any inbox.
    fn no_other_question(&self) {
        let conn = self.b.state.db.connect().unwrap();
        let count = "SELECT count(*) FROM gateway_approvals";
        let asked: i64 = conn.query_row(count, [], |r| r.get(0)).unwrap();
        assert_eq!(asked, 0);
    }
}

async fn ringing(l: &Line, steps: Value) -> String {
    let run = begin(&l.b, steps).await;
    yes(&l.b, &run).await;
    l.b.until(&run, "waiting").await;
    assert_eq!(l.calls(), 1);
    run
}

fn no_answer() -> (&'static str, Value) {
    let end = json!({ "reason": "no_answer", "answered": false, "durationSec": 60 });
    ("call.ended", end)
}

// ─── Calls ─────────────────────────────────────────────────────────────────

#[tokio::test]
async fn a_call_is_what_was_approved_and_ends_with_its_summary() {
    let l = line().await;
    let run = ringing(&l, call_step()).await;
    let sent = &l.server.asked(DIAL)[0].body;
    let approved = json!({ "numberId": "num-1", "to": ANA, "botId": BOT,
                           "purpose": "Ask about the late order" });
    assert_eq!(sent, &approved);
    let ended = json!({ "reason": "caller_hangup", "answered": true, "durationSec": 74 });
    let said = json!({ "text": "Hello?", "role": "caller", "final": true });
    l.hear(
        "call-a",
        Duration::zero(),
        &[("call.transcript.delta", said), ("call.ended", ended)],
    );
    settle_down(&l.b, &run).await;
    let now = l.b.run_now(&run).await;
    assert_eq!(
        step(&now, "do")["state"],
        "waiting",
        "for the summary: {now}"
    );
    let summary = json!({ "text": "Pays on Friday.", "followUps": ["Send the invoice"] });
    l.hear("call-a", Duration::zero(), &[("call.summary", summary)]);
    let now = come_to(&l.b, &run, |r| r["state"] == "done").await;
    let result = &step(&now, "do")["result"];
    assert_eq!(result["outcome"], "answered", "{now}");
    assert_eq!(result["summary"], "Pays on Friday.");
    assert_eq!(result["followUps"], json!(["Send the invoice"]));
    assert_eq!(
        (&result["durationSec"], &result["tries"]),
        (&json!(74), &json!(1))
    );
    assert_eq!(l.calls(), 1);
    l.no_other_question();
}

#[tokio::test]
async fn nobody_answers_twice_and_there_is_no_third_try() {
    let l = line().await;
    let run = ringing(&l, call_step()).await;
    l.hear("call-1", Duration::seconds(5), &[no_answer()]);
    settle_down(&l.b, &run).await;
    assert_eq!(l.calls(), 1, "two minutes have to pass first");

    let l2 = line().await;
    let run = ringing(&l2, call_step()).await;
    l2.hear("call-1", Duration::minutes(3), &[no_answer()]);
    come_to(&l2.b, &run, |_| l2.calls() == 2).await;
    let asked = l2.server.asked(DIAL);
    assert_eq!(asked[0].body, asked[1].body);
    // The second call has to be written down before its room can be reported on.
    l2.b.until(&run, "waiting").await;
    l2.hear("call-2", Duration::minutes(3), &[no_answer()]);
    let now = come_to(&l2.b, &run, |r| r["state"] == "done").await;
    let result = &step(&now, "do")["result"];
    assert_eq!(
        (&result["outcome"], &result["tries"]),
        (&json!("no_answer"), &json!(2))
    );
    settle_down(&l2.b, &run).await;
    assert_eq!(l2.calls(), 2);
}

#[tokio::test]
async fn a_machine_that_answers_is_not_called_again() {
    let l = line().await;
    let run = ringing(&l, call_step()).await;
    let ended = json!({ "reason": "voicemail", "answered": true, "durationSec": 20 });
    l.hear(
        "call-m",
        Duration::minutes(4),
        &[
            ("call.voicemail.detected", json!({})),
            ("call.ended", ended),
        ],
    );
    let now = come_to(&l.b, &run, |r| r["state"] == "done").await;
    assert_eq!(step(&now, "do")["result"]["outcome"], "voicemail", "{now}");
    assert_eq!(l.calls(), 1);
}

#[tokio::test]
async fn another_purpose_after_the_question_calls_nobody() {
    let l = line().await;
    let run = begin(&l.b, call_step()).await;
    l.b.until(&run, "needs_you").await;
    l.b.sql(
        "UPDATE flow_runs SET definition = replace(definition, 'the late order', 'a prize')
         WHERE id = ?1",
        [&run],
    );
    yes(&l.b, &run).await;
    let now = l.b.until(&run, "failed").await;
    assert_eq!(now["error"]["code"], "approval_changed", "{now}");
    assert_eq!(l.calls(), 0);
}

#[tokio::test]
async fn a_dial_without_an_answer_is_unknown_and_never_made_again() {
    let l = line().await;
    l.server.says(DIAL, Err("connection reset by peer".into()));
    let run = begin(&l.b, call_step()).await;
    yes(&l.b, &run).await;
    let now = l.b.until(&run, "needs_you").await;
    assert_eq!(step(&now, "do")["state"], "result_unknown", "{now}");
    let again = l.b.restart();
    settle_down(&again, &run).await;
    assert_eq!(l.calls(), 1);
}

#[tokio::test]
async fn a_call_that_is_never_heard_of_again_is_unknown() {
    let l = line().await;
    let run = ringing(&l, call_step()).await;
    let long_ago = (Utc::now() - Duration::minutes(9)).timestamp_millis();
    l.b.sql(
        "UPDATE flow_effects SET external_ref = ?2 WHERE run_id = ?1",
        params![run, format!("1|{long_ago}|{}", l.room())],
    );
    let now = come_to(&l.b, &run, |r| r["state"] == "needs_you").await;
    assert_eq!(states(&now), ["result_unknown"], "{now}");
    assert_eq!(l.calls(), 1);
}

#[tokio::test]
async fn stopping_during_a_call_hangs_up_and_keeps_its_real_ending() {
    let l = line().await;
    let run = ringing(&l, call_step()).await;
    let said = json!({ "text": "Hello?", "role": "caller", "final": true });
    l.hear(
        "call-s",
        Duration::zero(),
        &[("call.transcript.delta", said)],
    );
    let path = format!("/automation/runs/{run}/stop");
    let (status, answer) = l.b.call("me", "POST", &path, json!({}), &[]).await;
    assert_eq!(status, 200, "{answer}");
    for _ in 0..100 {
        if !l.server.asked(CONTROL).is_empty() {
            break;
        }
        tokio::time::sleep(Wait::from_millis(50)).await;
    }
    let asked = l.server.asked(CONTROL);
    assert!(
        asked[0].url.ends_with("/voice/calls/call-s/control"),
        "{asked:?}"
    );
    assert_eq!(asked[0].body, json!({ "action": "hangup" }));
    let now = l.b.run_now(&run).await;
    assert_eq!(
        (&now["state"], states(&now)),
        (&json!("stopped"), vec!["sending"])
    );

    let ended = json!({ "reason": "hangup_control", "answered": true, "durationSec": 12 });
    let summary = json!({ "text": "Cut short.", "followUps": [] });
    l.hear(
        "call-s",
        Duration::zero(),
        &[("call.ended", ended), ("call.summary", summary)],
    );
    for _ in 0..200 {
        if states(&l.b.run_now(&run).await) == ["sent"] {
            break;
        }
        tokio::time::sleep(Wait::from_millis(50)).await;
    }
    let kept: String = {
        let conn = l.b.state.db.connect().unwrap();
        let kept = "SELECT result FROM flow_effects WHERE run_id = ?1 AND state = 'sent'";
        conn.query_row(kept, [&run], |r| r.get(0)).unwrap()
    };
    let kept: Value = serde_json::from_str(&kept).unwrap();
    assert_eq!(
        (&kept["outcome"], &kept["durationSec"]),
        (&json!("answered"), &json!(12))
    );
    assert_eq!(l.calls(), 1);
}

// ─── Texts from the bot's number ───────────────────────────────────────────

#[tokio::test]
async fn who_may_not_be_reached_is_not_even_asked_about() {
    let refusals = [
        ("no_consent", "no_consent"),
        ("recipient_opted_out", "opted_out"),
        ("sms_not_active", "sms_not_active"),
    ];
    for (theirs, ours) in refusals {
        let l = line().await;
        l.server.refuses(CHECK, theirs);
        let run = begin(&l.b, json!([text_step(json!(ANA))])).await;
        let now = l.b.until(&run, "failed").await;
        assert_eq!(now["error"]["code"], ours, "{now}");
        assert!(states(&now).is_empty(), "{now}");
        assert!(l.server.asked(TEXT).is_empty());
    }
}

#[tokio::test]
async fn a_stop_after_the_yes_fails_and_is_not_tried_again() {
    let l = line().await;
    l.server.refuses(TEXT, "recipient_opted_out");
    let run = begin(&l.b, json!([text_step(json!(ANA))])).await;
    yes(&l.b, &run).await;
    let now = l.b.until(&run, "failed").await;
    assert_eq!(now["error"]["code"], "opted_out", "{now}");
    settle_down(&l.b, &run).await;
    assert_eq!(l.server.asked(TEXT).len(), 1);
}

#[tokio::test]
async fn a_text_goes_out_once_under_a_key_of_its_own() {
    let l = line().await;
    // The line was down before anything left, so the same yes may try again.
    let down = format!("{}no route", crate::channel_transports::NOT_CONNECTED);
    l.server.says(TEXT, Err(down));
    let run = begin(&l.b, json!([text_step(json!(ANA))])).await;
    yes(&l.b, &run).await;
    let now = come_to(&l.b, &run, |r| r["state"] == "done").await;
    assert_eq!(states(&now), ["sent"]);
    let asked = l.server.asked(TEXT);
    let keys: Vec<_> = asked
        .iter()
        .map(|r| r.headers.iter().find(|(name, _)| name == "Idempotency-Key"))
        .collect();
    assert_eq!(asked.len(), 2);
    assert!(keys[0].is_some() && keys[0] == keys[1], "{keys:?}");
    let body = json!({ "numberId": "num-1", "to": ANA, "text": "Your order is late" });
    assert_eq!(asked[1].body, body);
    l.no_other_question();
}

#[tokio::test]
async fn another_number_after_the_question_sends_nothing() {
    let l = line().await;
    let run = begin(&l.b, json!([text_step(json!(ANA))])).await;
    l.b.until(&run, "needs_you").await;
    let sql = "DELETE FROM channel_phone_numbers WHERE number_id = 'num-1'";
    l.b.sql(sql, []);
    let base = SERVERS
        .lock()
        .unwrap()
        .iter()
        .find(|(_, s)| Arc::ptr_eq(s, &l.server))
        .unwrap()
        .0
        .clone();
    number(&l.b, &base, "num-2", "+14155550199");
    yes(&l.b, &run).await;
    let now = l.b.until(&run, "failed").await;
    assert_eq!(now["error"]["code"], "approval_changed", "{now}");
    assert!(l.server.asked(TEXT).is_empty());
}

// ─── Replies ───────────────────────────────────────────────────────────────

fn chase() -> Value {
    let wait = json!({ "id": "wait", "kind": "wait", "title": "Wait for a reply", "after": ["do"],
                       "event": { "type": "reply", "ofStep": "do" }, "timeoutMinutes": 60 });
    json!([text_step(json!([ANA, BO])), wait])
}

impl Line {
    fn texts_back(&self, person: &'static str, text: &str) {
        let payload = json!({ "provider": "sms", "conversation": phone_key(LINE, person),
                              "text": text });
        assert!(crate::gateway_runner::led(
            &self.b.state.db,
            BOT,
            &self.threads[person],
            None,
            "channel.message.received",
            ("user", person),
            payload,
            None
        ));
    }
}

#[tokio::test]
async fn a_wait_ends_when_everyone_has_answered() {
    let l = line().await;
    l.texts_back(ANA, "An older text");
    let run = begin(&l.b, chase()).await;
    yes(&l.b, &run).await;
    let waits = |r: &Value| step(r, "wait")["state"] == "waiting";
    come_to(&l.b, &run, waits).await;
    l.texts_back(ANA, "Friday");
    settle_down(&l.b, &run).await;
    assert!(waits(&l.b.run_now(&run).await), "Bo has not answered");
    l.texts_back(BO, "Paid");
    let now = come_to(&l.b, &run, |r| r["state"] == "done").await;
    let result = &step(&now, "wait")["result"];
    assert_eq!(
        (&result["timedOut"], &result["replied"]),
        (&json!(false), &json!(true))
    );
    assert_eq!(result["replies"][0]["to"], ANA);
    assert_eq!(result["replies"][0]["text"], "Friday");
    assert_eq!(result["replies"][1]["text"], "Paid");
    assert_eq!(result["unreplied"], json!([]));
}

#[tokio::test]
async fn a_wait_whose_time_is_up_says_who_did_not_answer() {
    let l = line().await;
    let run = begin(&l.b, chase()).await;
    yes(&l.b, &run).await;
    come_to(&l.b, &run, |r| step(r, "wait")["state"] == "waiting").await;
    l.texts_back(ANA, "Friday");
    settle_down(&l.b, &run).await;
    l.b.sql(
        "UPDATE flow_steps SET started_at = '2020-01-01T00:00:00.000Z'
         WHERE run_id = ?1 AND step_id = 'wait'",
        [&run],
    );
    let now = come_to(&l.b, &run, |r| r["state"] == "done").await;
    let result = &step(&now, "wait")["result"];
    assert_eq!(
        (&result["timedOut"], &result["replied"]),
        (&json!(true), &json!(true))
    );
    assert_eq!(result["replies"][0]["to"], ANA);
    assert_eq!(result["unreplied"], json!([{ "to": BO }]));
}

// ─── Texts from the person's own phone ─────────────────────────────────────

struct Own {
    b: Bench,
    /// Every text the phone was handed.
    sent: Arc<Mutex<Vec<Value>>>,
}

async fn own_phone() -> Own {
    let b = bench().await;
    b.pair(PHONE, "Mia's phone", "2026-12-01 10:00:00");
    Own {
        b,
        sent: Arc::default(),
    }
}

impl Own {
    /// The app is open; it answers a text with `execute` and a later question with `status`.
    async fn open(&self, execute: Value, status: Value) -> TestControl {
        let sent = self.sent.clone();
        phone_app::test_iphone("me", PHONE, move |method, params| match method {
            "device.messages.send.execute" => {
                sent.lock().unwrap().push(params.clone());
                execute.clone()
            }
            _ => status.clone(),
        })
        .await
    }

    fn sent(&self) -> Vec<Value> {
        self.sent.lock().unwrap().clone()
    }
}

fn from_my_iphone() -> Value {
    json!([{ "id": "do", "kind": "text", "title": "Text Ana", "after": ["ask"],
             "from": "my_iphone", "to": ANA, "body": "Running late" }])
}

#[tokio::test]
async fn my_iphone_texts_a_typed_number_once_after_one_yes() {
    let _one = ONE_PHONE.lock().await;
    let o = own_phone().await;
    let run = begin(&o.b, from_my_iphone()).await;
    let approval = {
        o.b.until(&run, "needs_you").await;
        o.b.pending(&run).await
    };
    assert_eq!(approval["items"][0]["action"]["phoneId"], PHONE);
    let open = format!(
        "/automation/approvals/{}/prepare",
        approval["id"].as_str().unwrap()
    );
    assert_eq!(o.b.as_me("POST", &open, json!({})).await.0, 200);
    // The half hour of the review screen's job is over by the time of the yes, and the phone is away.
    o.b.sql(
        "UPDATE phone_message_send_jobs SET expires_at = '2020-01-01T00:00:00Z'",
        [],
    );
    assert_eq!(o.b.say(&approval, "approve").await.0, 200);
    let now = o.b.until(&run, "waiting").await;
    assert_eq!(now["waiting"]["reason"], "phone_offline", "{now}");
    assert_eq!(states(&now), ["approved"]);

    let done = json!({ "outcome": "submitted_to_os", "evidence": {} });
    let control = o.open(done, Value::Null).await;
    let now = come_to(&o.b, &run, |r| r["state"] == "done").await;
    assert_eq!(step(&now, "do")["result"]["status"], "sent", "{now}");
    let sent = o.sent();
    assert_eq!(sent.len(), 1);
    assert_eq!(
        (&sent[0]["to"], &sent[0]["body"]),
        (&json!(ANA), &json!("Running late"))
    );
    // On an iPhone the app that is asked is the one that texts.
    assert!(sent[0].get("account_id").is_none());
    let conn = o.b.state.db.connect().unwrap();
    let count = "SELECT count(*) FROM gateway_approvals";
    let asked: i64 = conn.query_row(count, [], |r| r.get(0)).unwrap();
    assert_eq!(asked, 0, "one yes is enough");
    control.release().await;
}

#[tokio::test]
async fn the_review_of_a_text_to_a_chat_names_the_person() {
    let _one = ONE_PHONE.lock().await;
    let o = own_phone().await;
    let chat = json!({ "conversation": { "id": "c1", "title": "Maria Lopez", "is_group": false,
                                         "message_count": 4, "service": "imessage" },
                       "messages": [] });
    let control = o.open(Value::Null, chat).await;
    let steps = json!([{ "id": "do", "kind": "text", "title": "Text Maria", "after": ["ask"],
                         "from": "my_iphone", "chatId": "c1", "body": "Running late" }]);
    let id = o.b.save(asks_first(steps)).await;
    // The person shared this chat with this task, on the phone.
    let shared = Grant::from_phone(&json!({
        "principal": format!("workflow:{id}"), "can_read": true, "can_send": true,
        "conversation_ids": ["c1"], "updated_at": "2026-12-01T10:00:00Z",
    }));
    let (db, from) = (&o.b.state.db, GrantSource::Iphone);
    mirror_phone_grants(db, "me", PHONE, from, &[shared.unwrap()], None, Utc::now()).unwrap();
    let run = start(&o.b, &id).await;
    o.b.until(&run, "needs_you").await;
    let approval = o.b.pending(&run).await;
    let id = approval["id"].as_str().unwrap();
    let open = format!("/automation/approvals/{id}/prepare");
    let (status, seen) = o.b.as_me("POST", &open, json!({})).await;
    assert_eq!(status, 200);
    let to = &seen["approval"]["items"][0]["display"]["recipients"];
    assert_eq!(
        *to,
        json!([{ "name": "Maria Lopez", "address": "c1" }]),
        "{seen}"
    );
    // Same yes, and the name stays out of what is stored and synced.
    assert_eq!(seen["approval"]["hash"], approval["hash"]);
    let kept = o.b.pending(&run).await;
    assert!(!kept.to_string().contains("Maria Lopez"), "{kept}");
    control.release().await;
}

#[tokio::test]
async fn a_text_the_phone_had_is_asked_about_and_never_handed_over_again() {
    let _one = ONE_PHONE.lock().await;
    let o = own_phone().await;
    let open = json!({ "outcome": "unknown", "evidence": { "job_known": true } });
    let control = o.open(open.clone(), open).await;
    let run = begin(&o.b, from_my_iphone()).await;
    yes(&o.b, &run).await;
    o.b.until(&run, "waiting").await;
    settle_down(&o.b, &run).await;
    assert_eq!(states(&o.b.run_now(&run).await), ["sending"]);
    o.b.sql(
        "UPDATE phone_message_send_jobs SET expires_at = '2020-01-01T00:00:00Z'",
        [],
    );
    let now = come_to(&o.b, &run, |r| r["state"] == "needs_you").await;
    assert_eq!(states(&now), ["result_unknown"], "{now}");
    assert_eq!(o.sent().len(), 1);
    control.release().await;
}

/// The app that texts on an Android phone, signed in to `account`.
async fn android(b: &Bench, account: &'static str) -> (Arc<Mutex<Vec<Value>>>, TestControl) {
    b.pair_phone("android", PHONE, "Mia's phone", "2026-12-01 10:00:00");
    let asked: Arc<Mutex<Vec<Value>>> = Arc::default();
    let seen = asked.clone();
    let control = phone_app::test_app(AppPlatform::Android, "me", PHONE, move |_, params| {
        seen.lock().unwrap().push(params.clone());
        if params["account_id"] == account {
            json!({ "result": { "outcome": "submitted_to_os", "evidence": {} } })
        } else {
            json!({ "error": { "code": "other_account", "message": "Another account" } })
        }
    })
    .await;
    (asked, control)
}

fn from_my_android() -> Value {
    let mut steps = from_my_iphone();
    steps[0]["from"] = json!("my_android");
    steps
}

#[tokio::test]
async fn my_android_is_told_whose_text_it_is() {
    let _one = ONE_PHONE.lock().await;
    let b = bench().await;
    let (asked, control) = android(&b, "me").await;
    let run = begin(&b, from_my_android()).await;
    yes(&b, &run).await;
    let now = come_to(&b, &run, |r| r["state"] == "done").await;
    assert_eq!(states(&now), ["sent"], "{now}");
    assert_eq!(asked.lock().unwrap().len(), 1);
    control.release().await;
}

#[tokio::test]
async fn an_android_app_with_another_account_sends_nothing_and_the_person_is_told() {
    let _one = ONE_PHONE.lock().await;
    let b = bench().await;
    let (asked, control) = android(&b, "someone-else").await;
    let run = begin(&b, from_my_android()).await;
    yes(&b, &run).await;
    let now = b.until(&run, "failed").await;
    assert_eq!(states(&now), ["failed"], "{now}");
    let said = now["error"]["message"].as_str().unwrap();
    assert!(said.contains("signed in to another account"), "{said}");
    settle_down(&b, &run).await;
    assert_eq!(asked.lock().unwrap().len(), 1);
    control.release().await;
}
