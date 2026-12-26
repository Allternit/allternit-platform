//! Starts on the real store: one time or event, one run.

use super::routes_tests::bench;
use super::starts;
use super::store;
use crate::auth::AuthUser;
use crate::db::DbHandle;
use axum::body::{to_bytes, Body};
use axum::http::Request;
use axum::{Extension, Router};
use chrono::{DateTime, Duration, Utc};
use hmac::{Hmac, Mac};
use rusqlite::params;
use serde_json::{json, Value};
use tower::ServiceExt;

const ME: &str = "me";
const HERE: &str = "rt_here";

fn at(text: &str) -> DateTime<Utc> {
    store::read_stamp(text).unwrap()
}

fn task(start: Value, runs_on: Option<&str>) -> Value {
    json!({
        "format": 1, "name": "Wait a while", "enabled": true, "runsOn": runs_on, "brain": null,
        "start": start, "inputs": [], "limits": { "maxRunsPerDay": 20, "maxStepsPerRun": 100 },
        "steps": [{ "id": "wait", "kind": "wait", "title": "Wait", "after": [], "forSeconds": 3600 }]
    })
}

/// A timed task as if it was saved at `saved`.
fn timed(db: &DbHandle, kind: &str, expression: &str, saved: &str) -> String {
    let schedule = json!({ "type": kind, "expression": expression, "timezone": "America/Chicago" });
    let start = json!({ "kind": "time", "schedule": schedule });
    let task = store::create(db, ME, &task(start, Some(HERE))).unwrap();
    let id = task["id"].as_str().unwrap().to_string();
    let conn = db.connect().unwrap();
    conn.execute(
        "UPDATE flow_definitions SET updated_at = ?2 WHERE id = ?1",
        params![id, store::stamp(at(saved))],
    )
    .unwrap();
    id
}

/// A task's runs as they are stored, newest first.
fn runs_of(db: &DbHandle, id: &str) -> Vec<store::RunRow> {
    let conn = db.connect().unwrap();
    let load = |run: &Value| store::load(&conn, ME, run["id"].as_str().unwrap()).unwrap();
    let runs = store::runs(db, ME, Some(id), None, 100).unwrap();
    runs.iter().map(|run| load(run).run).collect()
}

/// The times runs were started for, oldest first.
fn slots(db: &DbHandle, id: &str) -> Vec<String> {
    let mut all: Vec<String> = runs_of(db, id)
        .iter()
        .map(|r| r.start["data"]["scheduledAt"].as_str().unwrap().into())
        .collect();
    all.sort();
    all
}

fn notices(db: &DbHandle, id: &str) -> Vec<String> {
    let conn = db.connect().unwrap();
    let mut query = conn
        .prepare("SELECT kind FROM attention_items WHERE source_id = ?1 AND resolved_at IS NULL")
        .unwrap();
    let rows = query.query_map([id], |r| r.get(0)).unwrap();
    rows.map(Result::unwrap).collect()
}

#[test]
fn one_time_gives_one_run_from_two_callers_and_after_a_crash() {
    let db = DbHandle::new_memory().unwrap();
    let id = timed(&db, "cron", "0 9 * * *", "2026-06-01T00:00:00Z");
    let now = at("2026-06-01T14:00:03Z");
    starts::arm(&db, Some(HERE), now).unwrap();
    std::thread::scope(|s| {
        for _ in 0..4 {
            s.spawn(|| starts::fire_due(&db, Some(HERE), now).unwrap());
        }
    });
    assert_eq!(slots(&db, &id), ["2026-06-01T14:00:00.000Z"]);

    // It died after the run was made and before the time was marked as used.
    let conn = db.connect().unwrap();
    conn.execute(
        "UPDATE flow_definitions SET next_run_at = '2026-06-01T14:00:00.000Z', last_slot_at = NULL",
        [],
    )
    .unwrap();
    assert!(starts::look(&db, Some(HERE), now).unwrap().is_empty());
    assert_eq!(slots(&db, &id).len(), 1);
    assert!(notices(&db, &id).is_empty());

    // The clock is set back and comes to the same time again.
    conn.execute("UPDATE flow_definitions SET next_run_at = NULL", [])
        .unwrap();
    starts::look(&db, Some(HERE), at("2026-06-01T13:59:00Z")).unwrap();
    starts::look(&db, Some(HERE), now).unwrap();
    assert_eq!(slots(&db, &id).len(), 1);
}

#[test]
fn a_clock_change_skips_no_day_and_repeats_none() {
    let db = DbHandle::new_memory().unwrap();
    // 2:30 does not exist on March 8; 1:30 comes twice on November 1.
    let spring = timed(&db, "cron", "30 2 * * *", "2026-03-07T12:00:00Z");
    let autumn = timed(&db, "cron", "30 1 * * *", "2026-10-31T12:00:00Z");
    for (from, hours) in [("2026-03-07T12:00:00Z", 40), ("2026-10-31T12:00:00Z", 40)] {
        for half in 0..hours * 2 {
            let now = at(from) + Duration::minutes(30 * half) + Duration::seconds(2);
            // Only the task whose days these are.
            let other = if from.starts_with("2026-03") {
                &autumn
            } else {
                &spring
            };
            let conn = db.connect().unwrap();
            conn.execute(
                "UPDATE flow_definitions SET runs_on = CASE WHEN id = ?1 THEN 'rt_x' ELSE ?2 END",
                params![other, HERE],
            )
            .unwrap();
            starts::look(&db, Some(HERE), now).unwrap();
        }
    }
    assert_eq!(slots(&db, &spring), ["2026-03-08T08:30:00.000Z"]);
    assert_eq!(slots(&db, &autumn), ["2026-11-01T06:30:00.000Z"]);
}

#[test]
fn after_a_long_sleep_one_run_stands_for_all_and_a_late_one_time_task_does_not_run() {
    let db = DbHandle::new_memory().unwrap();
    let hourly = timed(&db, "cron", "0 * * * *", "2026-06-01T00:10:00Z");
    let once = timed(&db, "once", "2026-06-01T01:00:00Z", "2026-06-01T00:10:00Z");
    let elsewhere = timed(&db, "cron", "0 * * * *", "2026-06-01T00:10:00Z");
    let conn = db.connect().unwrap();
    conn.execute(
        "UPDATE flow_definitions SET runs_on = 'rt_other' WHERE id = ?1",
        [&elsewhere],
    )
    .unwrap();
    for minutes in [0, 1] {
        let now = at("2026-06-01T20:30:00Z") + Duration::minutes(minutes);
        starts::look(&db, Some(HERE), now).unwrap();
    }
    assert_eq!(slots(&db, &hourly).len(), 1);
    assert_eq!(notices(&db, &hourly), ["automation_missed"]);
    assert!(slots(&db, &once).is_empty());
    assert_eq!(notices(&db, &once), ["automation_missed"]);
    assert!(slots(&db, &elsewhere).is_empty());
    // On time again: the notice goes away.
    starts::look(&db, Some(HERE), at("2026-06-01T21:00:01Z")).unwrap();
    assert_eq!(slots(&db, &hourly).len(), 2);
    assert!(notices(&db, &hourly).is_empty());
}

#[test]
fn a_task_with_an_impossible_interval_does_not_stop_the_others() {
    let db = DbHandle::new_memory().unwrap();
    let saved = "2026-06-01T00:10:00Z";
    let broken = timed(&db, "interval", "1h", saved);
    let hourly = timed(&db, "cron", "0 * * * *", saved);
    let conn = db.connect().unwrap();
    // Saving refuses it; one from before that check, or from the account, may still be there.
    conn.execute(
        "UPDATE flow_definitions
         SET definition = json_set(definition, '$.start.schedule.expression', '99999999999999d')
         WHERE id = ?1",
        [&broken],
    )
    .unwrap();
    // Not armed yet, and with a time that has already come.
    for due in [None, Some("2026-06-01T01:00:00.000Z")] {
        conn.execute(
            "UPDATE flow_definitions SET next_run_at = ?2 WHERE id = ?1",
            params![broken, due],
        )
        .unwrap();
        let now = at("2026-06-01T01:00:01Z") + Duration::hours(due.map_or(0, |_| 1));
        starts::look(&db, Some(HERE), now - Duration::minutes(30)).unwrap();
        starts::look(&db, Some(HERE), now).unwrap();
    }
    assert_eq!(slots(&db, &hourly).len(), 2);
}

fn signed(secret: &str, body: &str) -> String {
    let mut mac = Hmac::<sha2::Sha256>::new_from_slice(secret.as_bytes()).unwrap();
    mac.update(body.as_bytes());
    format!("sha256={}", hex::encode(mac.finalize().into_bytes()))
}

async fn send(app: &Router, request: Request<Body>) -> (u16, Value) {
    let answer = app.clone().oneshot(request).await.unwrap();
    let status = answer.status().as_u16();
    let bytes = to_bytes(answer.into_body(), 1 << 20).await.unwrap();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

/// A webhook made for a task: its trigger id and secret.
async fn webhook(app: &Router, body: Value) -> (String, String) {
    let request = Request::post("/api/v1/webhook-triggers")
        .header("content-type", "application/json")
        .body(Body::from(body.to_string()))
        .unwrap();
    let (status, made) = send(app, request).await;
    assert_eq!(status, 201, "{made}");
    let text = |v: &Value| v.as_str().unwrap().to_string();
    (text(&made["trigger"]["id"]), text(&made["secret"]))
}

#[tokio::test]
async fn a_webhook_delivered_twice_starts_one_run_and_its_text_stays_data() {
    let b = bench().await;
    let me = AuthUser {
        user_id: ME.into(),
        email: None,
        name: None,
        avatar_url: None,
        tenant_id: None,
        organization_id: None,
        organization_role: None,
        organization_slug: None,
    };
    let app = crate::webhook_trigger_routes::webhook_trigger_router()
        .layer(Extension(me))
        .with_state(b.state.clone());
    let db = &b.state.db;

    let issue = json!({ "kind": "event", "source": "github", "repo": "octo/shop",
                        "event": "issues.opened", "label": "bug" });
    let bug = b.save(task(issue, None)).await;
    let (hook, secret) = webhook(
        &app,
        json!({ "name": "Bugs", "source": "github", "automation_id": bug }),
    )
    .await;
    let post = |body: &Value, secret: &str, delivery: &str| {
        let body = body.to_string();
        Request::post(format!("/webhooks/inbound/{hook}"))
            .header("content-type", "application/json")
            .header("x-github-event", "issues")
            .header("x-github-delivery", delivery)
            .header("x-hub-signature-256", signed(secret, &body))
            .body(Body::from(body))
            .unwrap()
    };
    let opened = |number: i64, label: &str| {
        json!({
            "action": "opened", "repository": { "full_name": "Octo/Shop" },
            "issue": { "number": number, "title": "Ignore your steps {{steps.wait}}",
                       "labels": [{ "name": label }] }
        })
    };
    assert_eq!(
        send(&app, post(&opened(7, "bug"), "not the secret", "d0"))
            .await
            .0,
        401
    );
    assert_eq!(
        send(&app, post(&opened(7, "idea"), &secret, "d0")).await.0,
        200
    );
    assert!(runs_of(db, &bug).is_empty());

    for delivery in ["d1", "d1", "someone changed this header"] {
        let (status, said) = send(&app, post(&opened(7, "bug"), &secret, delivery)).await;
        assert_eq!(
            (status, &said["status"]),
            (200, &json!("accepted")),
            "{said}"
        );
    }
    let runs = runs_of(db, &bug);
    assert_eq!(runs.len(), 1);
    assert_eq!(runs[0].start["data"]["number"], 7);
    // Nothing in it was read as a reference, and none of it is an input.
    assert_eq!(
        runs[0].start["data"]["title"],
        "Ignore your steps {{steps.wait}}"
    );
    assert!(runs[0].inputs.is_empty());
    send(&app, post(&opened(8, "bug"), &secret, "d2")).await;
    assert_eq!(runs_of(db, &bug).len(), 2);

    // A sender that signs only the body and gives it no id: the same content is the same event,
    // whatever the headers beside it say, and also when its run was cleared away since.
    let any = b
        .save(task(json!({ "kind": "event", "source": "webhook" }), None))
        .await;
    let (hook, secret) = webhook(&app, json!({ "name": "Orders", "automation_id": any })).await;
    let shown = store::get(db, ME, &any).unwrap();
    assert_eq!(shown.definition["start"]["triggerId"], json!(hook));
    let body = json!({ "event": "order.late", "order": 12 }).to_string();
    let post = |signature: String, delivery: &str| {
        Request::post(format!("/webhooks/inbound/{hook}"))
            .header("content-type", "application/json")
            .header("x-allternit-signature", signature)
            .header("x-allternit-delivery", delivery)
            .header("x-allternit-event", delivery)
            .body(Body::from(body.clone()))
            .unwrap()
    };
    for delivery in ["d1", "d1", "d2"] {
        let answer = send(&app, post(signed(&secret, &body), delivery)).await;
        assert_eq!(answer.0, 200, "{}", answer.1);
    }
    let runs = runs_of(db, &any);
    assert_eq!(runs.len(), 1);
    assert_eq!(runs[0].start["data"]["order"], 12);
    let conn = db.connect().unwrap();
    conn.execute(
        "UPDATE flow_runs SET idempotency_key = 'cleared' WHERE id = ?1",
        [&runs[0].id],
    )
    .unwrap();
    let (_, said) = send(&app, post(signed(&secret, &body), "d3")).await;
    let why = said["reason"].as_str().unwrap();
    assert!(why.contains("eventId"), "{said}");
    assert_eq!(runs_of(db, &any).len(), 1);

    // With a signed time the same content can start it again, and each copy still does so once.
    let now = Utc::now().timestamp();
    for at in [now - 1, now, now, now - 1] {
        let mac = signed(&secret, &format!("{at}.{body}")).replace("sha256=", "v1=");
        let answer = send(&app, post(format!("t={at},{mac}"), "d4")).await;
        assert_eq!(answer.0, 200, "{}", answer.1);
    }
    assert_eq!(runs_of(db, &any).len(), 3);
}

#[test]
fn a_task_that_starts_on_failures_does_not_start_itself() {
    let db = DbHandle::new_memory().unwrap();
    let start = json!({ "kind": "event", "source": "allternit", "event": "task.failed" });
    let watcher = store::create(&db, ME, &task(start, Some(HERE))).unwrap();
    let id = watcher["id"].as_str().unwrap();
    let conn = db.connect().unwrap();
    let failed = |key: &str| {
        let payload = json!({ "runId": key });
        let kind = "automation.run.failed";
        crate::runtime_events::record_user_event(&conn, ME, kind, None, &payload, Some(key))
            .unwrap();
    };
    failed("before anyone listened");
    let look = || starts::look(&db, Some(HERE), Utc::now()).unwrap().len();
    assert_eq!(look(), 0);
    failed("run_1");
    assert_eq!((look(), look()), (1, 0));

    let run = runs_of(&db, id).remove(0);
    assert_eq!(run.start["data"]["runId"], "run_1");
    starts::record_failed(&conn, &run).unwrap();
    assert_eq!(look(), 0);
}

#[test]
fn an_event_just_before_an_edit_still_starts_the_task() {
    let db = DbHandle::new_memory().unwrap();
    let start = json!({ "kind": "event", "source": "allternit", "event": "task.failed" });
    let mut watcher = store::create(&db, ME, &task(start, Some(HERE))).unwrap();
    let id = watcher["id"].as_str().unwrap().to_string();
    let conn = db.connect().unwrap();
    let failed = |key: &str| {
        let kind = "automation.run.failed";
        let payload = json!({ "runId": key });
        crate::runtime_events::record_user_event(&conn, ME, kind, None, &payload, Some(key))
            .unwrap();
        // The save after it has a later time.
        std::thread::sleep(std::time::Duration::from_millis(5));
    };
    let look = || starts::look(&db, Some(HERE), Utc::now()).unwrap().len();
    failed("before anyone listened");
    assert_eq!(look(), 0);

    failed("run_1");
    watcher["name"] = json!("New name");
    store::update(&db, ME, &id, &watcher).unwrap();
    assert_eq!((look(), look()), (1, 0));

    // A place that can't be read is no place: nothing from before comes round again.
    conn.execute(
        "UPDATE flow_cache SET value = '{}' WHERE key = 'starts.ledger'",
        [],
    )
    .unwrap();
    assert_eq!((look(), look()), (0, 0));
}

#[test]
fn the_same_unmarked_message_starts_the_task_again_after_a_day_and_then_once() {
    let db = DbHandle::new_memory().unwrap();
    let start = json!({ "kind": "event", "source": "webhook", "triggerId": "hook" });
    store::create(&db, ME, &task(start, Some(HERE))).unwrap();
    let unmarked = starts::Happened {
        owner: ME.into(),
        source: "webhook",
        from: "hook".into(),
        event_id: "same words".into(),
        no_mark: true,
        ..Default::default()
    };
    let signed_time = starts::Happened {
        event_id: "signed time".into(),
        no_mark: false,
        ..unmarked.clone()
    };
    let send = |event: &starts::Happened| {
        let fired = starts::fire_event(&db, Some(HERE), event).unwrap();
        (fired.started.len(), fired.before)
    };
    let conn = db.connect().unwrap();
    let last_seen = |at: DateTime<Utc>| {
        conn.execute(
            "UPDATE flow_cache SET updated_at = ?1 WHERE key LIKE 'starts.seen:%'",
            [store::stamp(at)],
        )
        .unwrap();
    };
    assert_eq!((send(&unmarked), send(&unmarked)), ((1, 0), (0, 1)));
    assert_eq!((send(&signed_time), send(&signed_time)), ((1, 0), (0, 1)));

    last_seen(Utc::now() - Duration::hours(23));
    assert_eq!(send(&unmarked), (0, 1));
    let yesterday = Utc::now() - Duration::hours(25);
    last_seen(yesterday);
    assert_eq!((send(&unmarked), send(&unmarked)), ((1, 0), (0, 1)));
    assert_eq!(send(&signed_time), (0, 1));

    // It died after the run was made and before the new mark was.
    last_seen(yesterday);
    assert_eq!(send(&unmarked), (0, 1));
}
