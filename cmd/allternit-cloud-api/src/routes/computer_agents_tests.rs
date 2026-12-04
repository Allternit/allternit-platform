//! Agents wall B5: cross-runtime Stop all and the merged list. Real Postgres
//! (schema-per-test, `routes::test_support`) with migration 175; each runtime
//! on the other end of the relay is a test connection that answers like
//! allternit-api's `/api/v1/computer-agents[/stop-all]` (the network is the edge).

use super::*;
use crate::routes::runtime_relay::{answer_test_request, register_test_connection, sign_runtime_request, CloudMessage};
use crate::routes::test_support::{seed_runtime_device, test_state, MockGateway};
use axum::http::HeaderValue;

/// `(runtime_id, method, path, body)` of every request a test runtime got.
type Seen = Arc<tokio::sync::Mutex<Vec<(String, String, String, Value)>>>;

async fn setup() -> Arc<ApiState> {
    let state = test_state(Arc::new(MockGateway::new(None, vec![]))).await;
    sqlx::raw_sql(include_str!("../../migrations_pg/175_computer_stop_epochs.sql")).execute(&state.db).await.unwrap();
    state
}

fn rt(tag: &str) -> String {
    format!("ca-{tag}-{}", uuid::Uuid::new_v4().simple())
}

/// Connect `runtime_id` to the relay and answer every request the way its
/// allternit-api would: stop-all stops one run (`<runtime>-run`), the list
/// returns `list`.
async fn online(runtime_id: &str, seen: &Seen, list: Value) {
    let (connection, mut outgoing) = register_test_connection(runtime_id).await;
    let (seen, rid) = (seen.clone(), runtime_id.to_string());
    tokio::spawn(async move {
        while let Some(message) = outgoing.recv().await {
            if let CloudMessage::Request { request_id, method, path, body, .. } = message {
                let parsed: Value = serde_json::from_str(&body).unwrap_or(Value::Null);
                seen.lock().await.push((rid.clone(), method.clone(), path.clone(), parsed));
                let answer = if method == "POST" {
                    json!({ "stopped": 1, "run_ids": [format!("{rid}-run")], "epoch": 3 })
                } else {
                    list.clone()
                };
                answer_test_request(&connection, &request_id, 200, &answer.to_string()).await;
            }
        }
    });
}

fn session(user: &str) -> HeaderMap {
    let mut h = HeaderMap::new();
    h.insert("x-test-session-user", HeaderValue::from_str(user).unwrap());
    h
}

async fn read(resp: Response) -> (StatusCode, Value) {
    let code = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), 1 << 20).await.unwrap();
    (code, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
}

async fn requests_to(seen: &Seen, runtime_id: &str) -> Vec<(String, String, Value)> {
    seen.lock().await.iter().filter(|r| r.0 == runtime_id).map(|r| (r.1.clone(), r.2.clone(), r.3.clone())).collect()
}

/// A person's Stop all reaches both online runtimes of the owner, adds up
/// what they stopped, stores epoch 1, and names the offline one unreachable.
/// Another user's runtime gets nothing.
#[tokio::test]
async fn routes_computer_agents_stop_all_forwards_to_two_runtimes() {
    let state = setup().await;
    let (a, b, off, theirs) = (rt("a"), rt("b"), rt("off"), rt("x"));
    for id in [&a, &b, &off] {
        seed_runtime_device(&state.db, id, "owner_1").await;
    }
    seed_runtime_device(&state.db, &theirs, "someone_else").await;
    let seen: Seen = Default::default();
    for id in [&a, &b, &theirs] {
        online(id, &seen, json!({})).await;
    }

    let resp = stop_all_route(State(state.clone()), session("owner_1"), Bytes::from_static(br#"{"reason":"Stop all","source":"person"}"#)).await;
    let (code, out) = read(resp).await;
    assert_eq!(code, StatusCode::OK, "{out}");
    assert_eq!(out["stopped"], 2);
    assert_eq!(out["epoch"], 1);
    assert_eq!(out["runtimes"].as_array().unwrap().len(), 2);
    assert_eq!(out["unreachable"], json!([off]));
    let mut ids: Vec<String> = out["run_ids"].as_array().unwrap().iter().map(|v| v.as_str().unwrap().to_string()).collect();
    ids.sort();
    let mut want = vec![format!("{a}-run"), format!("{b}-run")];
    want.sort();
    assert_eq!(ids, want);

    for id in [&a, &b] {
        let got = requests_to(&seen, id).await;
        assert_eq!(got.len(), 1, "{id} got one forward");
        let (method, path, body) = &got[0];
        assert_eq!((method.as_str(), path.as_str()), ("POST", "/api/v1/computer-agents/stop-all"));
        // `source: cloud` is what keeps the runtime from notifying cloud back.
        assert_eq!((body["source"].as_str(), body["epoch"].as_i64(), body["reason"].as_str()), (Some("cloud"), Some(1), Some("Stop all")));
    }
    assert!(requests_to(&seen, &theirs).await.is_empty(), "another user's runtime is never reached");

    let stored: (i64, String, Option<String>) = sqlx::query_as("SELECT epoch, source, origin_runtime_id FROM computer_stop_epochs WHERE owner_user_id = 'owner_1'")
        .fetch_one(&state.db)
        .await
        .unwrap();
    assert_eq!(stored, (1, "person".to_string(), None));
}

/// A runtime's own Stop all (runtime signature) is not sent back to it: it
/// already stopped its runs. The owner's other online runtime gets it.
#[tokio::test]
async fn routes_computer_agents_runtime_signed_stop_all_skips_the_sender() {
    let state = setup().await;
    let (me, other) = (rt("me"), rt("other"));
    seed_runtime_device(&state.db, &me, "owner_2").await;
    seed_runtime_device(&state.db, &other, "owner_2").await;
    let seen: Seen = Default::default();
    online(&me, &seen, json!({})).await;
    online(&other, &seen, json!({})).await;

    let body = br#"{"reason":"hotkey","source":"hotkey"}"#;
    let key = crate::routes::runtime_pairing::sha256_hex(format!("token-of-{me}").as_bytes());
    let ts = Utc::now().timestamp();
    let mut h = HeaderMap::new();
    h.insert(super::super::runtime_events::RUNTIME_ID_HEADER, HeaderValue::from_str(&me).unwrap());
    h.insert("x-allternit-runtime-ts", HeaderValue::from_str(&ts.to_string()).unwrap());
    h.insert("x-allternit-runtime-sig", HeaderValue::from_str(&sign_runtime_request(&key, ts, "POST", STOP_ALL_PATH, body)).unwrap());
    let (code, out) = read(stop_all_route(State(state.clone()), h.clone(), Bytes::from_static(body)).await).await;
    assert_eq!(code, StatusCode::OK, "{out}");
    assert_eq!(out["stopped"], 1);
    assert!(requests_to(&seen, &me).await.is_empty(), "the sender is not asked again");
    assert_eq!(requests_to(&seen, &other).await.len(), 1);
    let origin: Option<String> = sqlx::query_scalar("SELECT origin_runtime_id FROM computer_stop_epochs WHERE owner_user_id = 'owner_2'").fetch_one(&state.db).await.unwrap();
    assert_eq!(origin.as_deref(), Some(me.as_str()));

    // A tampered body fails the signature.
    let (code, _) = read(stop_all_route(State(state.clone()), h, Bytes::from_static(br#"{"reason":"x"}"#)).await).await;
    assert_eq!(code, StatusCode::UNAUTHORIZED);
}

/// An offline runtime misses the forward; when its relay connects it gets
/// the newest epoch with `before` = the epoch's time (allternit-api stops
/// only runs started before it: `computer_agents_cloud_epoch_*` there). A
/// runtime whose owner never pressed Stop all is sent nothing.
#[tokio::test]
async fn routes_computer_agents_offline_runtime_gets_the_epoch_on_connect() {
    let state = setup().await;
    let (live, asleep, fresh) = (rt("live"), rt("asleep"), rt("fresh"));
    seed_runtime_device(&state.db, &live, "owner_3").await;
    seed_runtime_device(&state.db, &asleep, "owner_3").await;
    seed_runtime_device(&state.db, &fresh, "never_stopped").await;
    let seen: Seen = Default::default();
    online(&live, &seen, json!({})).await;

    let out = stop_all(&state.db, "owner_3", Some("from the phone"), "person", None).await.unwrap();
    assert_eq!(out["unreachable"], json!([asleep]));
    let epoch = latest_epoch(&state.db, "owner_3").await.unwrap().unwrap();
    assert_eq!(epoch.epoch, 1);

    online(&asleep, &seen, json!({})).await;
    let answer = on_runtime_connected(&state.db, &asleep).await.expect("an epoch is sent");
    assert_eq!(answer.unwrap().0, 200);
    let got = requests_to(&seen, &asleep).await;
    assert_eq!(got.len(), 1);
    let (_, path, body) = &got[0];
    assert_eq!(path, "/api/v1/computer-agents/stop-all");
    assert_eq!((body["source"].as_str(), body["epoch"].as_i64()), (Some("cloud"), Some(1)));
    let before = DateTime::parse_from_rfc3339(body["before"].as_str().unwrap()).unwrap().with_timezone(&Utc);
    assert!((before - epoch.created_at).num_milliseconds().abs() <= 1, "before is the epoch's time");

    online(&fresh, &seen, json!({})).await;
    assert!(on_runtime_connected(&state.db, &fresh).await.is_none());
    assert!(requests_to(&seen, &fresh).await.is_empty());
}

/// A second user gets nothing: not the first user's epochs, not their list.
#[tokio::test]
async fn routes_computer_agents_second_user_gets_nothing() {
    let state = setup().await;
    let (mine, theirs) = (rt("mine"), rt("theirs"));
    seed_runtime_device(&state.db, &mine, "owner_4").await;
    seed_runtime_device(&state.db, &theirs, "intruder_4").await;
    let seen: Seen = Default::default();
    let list = json!({ "agents": [{ "run_id": "r1", "updated_at": "2026-12-04T10:00:00.000Z" }], "breaker": { "state": "closed" }, "counts": { "active": 1 } });
    online(&mine, &seen, list).await;
    online(&theirs, &seen, json!({ "agents": [], "breaker": { "state": "closed" }, "counts": { "active": 0 } })).await;
    stop_all(&state.db, "owner_4", None, "person", None).await.unwrap();

    // The intruder's list holds only their own (empty) runtime.
    let (code, out) = read(list_route(State(state.clone()), session("intruder_4"), RawQuery(Some("status=active".into()))).await).await;
    assert_eq!(code, StatusCode::OK);
    assert_eq!(out["agents"], json!([]));
    assert!(latest_epoch(&state.db, "intruder_4").await.unwrap().is_none());
    // And the owner sees their run, tagged with its runtime; the filter went through.
    let (_, out) = read(list_route(State(state.clone()), session("owner_4"), RawQuery(Some("status=active&evil=1".into()))).await).await;
    assert_eq!(out["agents"][0]["run_id"], "r1");
    assert_eq!(out["agents"][0]["runtime_id"], json!(mine));
    let gets: Vec<String> = requests_to(&seen, &mine).await.into_iter().filter(|r| r.0 == "GET").map(|r| r.1).collect();
    assert_eq!(gets, vec!["/api/v1/computer-agents?status=active".to_string()]);
    // A machine credential cannot read the list.
    let mut h = session("owner_4");
    h.insert("x-allternit-agent-id", HeaderValue::from_static("bot-1"));
    assert_eq!(list_route(State(state.clone()), h, RawQuery(None)).await.status(), StatusCode::FORBIDDEN);
}

/// The merge: rows tagged and newest first, counts added, worst breaker wins.
#[test]
fn routes_computer_agents_merge_takes_the_worst_breaker() {
    let out = merge_lists(vec![
        ("rt-1".into(), json!({ "agents": [{ "run_id": "old", "updated_at": "2026-12-04T09:00:00.000Z" }], "breaker": { "state": "paused", "reason": "person input" }, "counts": { "active": 1, "working": 1 } })),
        ("rt-2".into(), json!({ "agents": [{ "run_id": "new", "updated_at": "2026-12-04T11:00:00.000Z" }], "breaker": { "state": "tripped", "reason": "over 60 actions in a minute" }, "counts": { "active": 2, "paused": 2 } })),
        ("rt-3".into(), json!({ "agents": [], "breaker": { "state": "closed" }, "counts": { "active": 0 } })),
    ]);
    assert_eq!(out["agents"][0]["run_id"], "new");
    assert_eq!(out["agents"][0]["runtime_id"], "rt-2");
    assert_eq!(out["agents"][1]["runtime_id"], "rt-1");
    assert_eq!(out["counts"], json!({ "active": 3, "working": 1, "paused": 2 }));
    assert_eq!((out["breaker"]["state"].as_str(), out["breaker"]["runtime_id"].as_str()), (Some("tripped"), Some("rt-2")));
    // Paused beats closed when nothing is tripped.
    let out = merge_lists(vec![("a".into(), json!({ "breaker": { "state": "closed" } })), ("b".into(), json!({ "breaker": { "state": "paused" } }))]);
    assert_eq!(out["breaker"]["state"], "paused");
}
