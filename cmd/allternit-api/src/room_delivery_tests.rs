//! `deliver_batch`, bot answers and heartbeat receipts over a real database, with the
//! live sessions, the model and the cloud stubbed.

use super::*;
use std::sync::Mutex;

const OWNER: &str = "user-eoj";

/// One live session at `eoj/web-claude`, id `sess_1`.
#[derive(Default)]
struct FakeSessions {
    sent: Mutex<Vec<SendRequest>>,
    closed: bool,
}

impl Sessions for FakeSessions {
    async fn find(&self, address: &str, session_id: Option<&str>) -> Option<LiveSession> {
        let list = vec![LiveSession { address: "eoj/web-claude".into(), name: "web-claude".into(), harness: "claude".into(), session_id: "sess_1".into(), ..Default::default() }];
        if self.closed {
            return None;
        }
        pick(list, address, session_id)
    }
    async fn deliver(&self, _owner: &str, live: &LiveTarget, _sender: String, req: &SendRequest) -> Result<Delivery, String> {
        assert!(matches!(live, LiveTarget::Session(_)));
        self.sent.lock().unwrap().push(req.clone());
        Ok(serde_json::from_value(json!({ "id": "dlv_1", "to": req.to, "via": "live_push", "state": "pushed", "at": "2026-12-25T12:00:00Z", "tier": "push", "note": "Pushed." })).unwrap())
    }
}

#[derive(Default)]
struct FakeRt {
    turns: Mutex<Vec<String>>,
    reply: String,
    delay: Duration,
}

impl ThreadRuntime for FakeRt {
    async fn create_session(&self, _b: &str, _n: &str, _t: &str, _c: bool, thread: &str) -> Result<String, String> {
        Ok(format!("sess-{thread}"))
    }
    async fn seed(&self, _s: &str, _t: &str) -> Result<(), String> {
        Ok(())
    }
    async fn handoff(&self, s: &str, _r: &str, _c: &str, _b: Option<Value>) -> Result<(String, Value), String> {
        Ok((format!("{s}-next"), json!({})))
    }
}

impl RouteRuntime for FakeRt {
    async fn send_turn(&self, _s: &str, _b: &str, text: &str) -> Result<String, String> {
        self.turns.lock().unwrap().push(text.into());
        tokio::time::sleep(self.delay).await;
        Ok(self.reply.clone())
    }
    async fn report(&self, _s: &str, _t: &str) -> Result<(), String> {
        panic!("a room turn never reports into a chat")
    }
}

struct FakeCloud {
    status: Mutex<u16>,
    posts: Mutex<Vec<(String, Value)>>,
}

impl FakeCloud {
    fn new(status: u16) -> Self {
        Self { status: Mutex::new(status), posts: Mutex::default() }
    }
}

#[async_trait::async_trait]
impl RoomCloud for FakeCloud {
    fn owner(&self) -> Option<String> {
        Some(OWNER.into())
    }
    async fn call(&self, _m: reqwest::Method, path: &str, _q: Option<&str>, body: Vec<u8>) -> Result<(u16, Value), String> {
        self.posts.lock().unwrap().push((path.into(), serde_json::from_slice(&body).unwrap()));
        Ok((*self.status.lock().unwrap(), json!({})))
    }
}

async fn setup() -> DbHandle {
    let dir = std::env::temp_dir().join(format!("allternit-room-delivery-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let state = crate::test_helpers::app_state(&dir).await;
    state
        .db
        .connect()
        .unwrap()
        .execute(
            "INSERT INTO agents (id, user_id, name, description, model, provider, is_bot, config) VALUES ('scout', ?1, 'scout', '', 'm', 'p', 1, '{\"botProfile\":{\"displayName\":\"Lead Scout\"}}')",
            params![OWNER],
        )
        .unwrap();
    state.db.clone()
}

fn item(id: &str, user: &str, trust: &str, text: &str) -> Value {
    json!({ "id": id, "kind": "post", "author": { "kind": "person", "userId": user, "display": user }, "trust": trust, "text": text, "createdAt": "2026-12-25T12:00:00Z", "replyTo": null })
}

fn batch(key: &str, target: &str, items: Vec<Value>) -> BatchBody {
    serde_json::from_value(json!({
        "idempotencyKey": key, "target": target, "sessionId": "sess_1", "items": items,
        "room": { "roomId": "room_1", "name": "Release", "memberId": "mem_1", "olderCount": 0 },
    }))
    .unwrap()
}

async fn deliver(db: &DbHandle, s: &FakeSessions, body: &BatchBody) -> Result<Value, BatchError> {
    deliver_batch(db, s, Arc::new(FakeRt::default()), OWNER, body).await
}

/// Every answer must be a contract `DeliverBatchResponse`.
fn assert_shape(v: &Value) {
    assert!(v["hopId"].is_string() || v["hopId"].is_null(), "{v}");
    for part in v["items"].as_array().unwrap().iter().chain([v]) {
        assert!(["queued", "pushed", "delivered", "read", "held", "refused", "failed"].contains(&part["state"].as_str().unwrap()), "{v}");
        assert!(["push", "turn", "pull"].contains(&part["tier"].as_str().unwrap()) && part["note"].is_string(), "{v}");
    }
}

#[tokio::test]
async fn the_contract_batch_is_one_hop_and_one_message_with_each_items_own_trust() {
    let db = setup().await;
    let s = FakeSessions::default();
    let fixture: Value = serde_json::from_str(include_str!("../../../contracts/agent-rooms/fixtures/batch-mixed-trust.json")).unwrap();
    let body: BatchBody = serde_json::from_value(fixture["request"]["body"].clone()).unwrap();
    let out = deliver_batch(&db, &s, Arc::new(FakeRt::default()), "user_eoj", &body).await.unwrap();
    assert_shape(&out);
    assert_eq!((out["state"].as_str(), out["items"][1]["id"].as_str()), (Some("pushed"), Some("post_2")));
    let sent = s.sent.lock().unwrap();
    assert_eq!(sent.len(), 1);
    let text = &sent[0].text;
    assert_eq!(text.matches("</allternit-message>").count(), 2, "the fake closing tag is broken: {text}");
    assert!(text.contains("item_id=\"post_1\" from=\"Eoj\" by=\"person\" trust=\"owner\""), "{text}");
    assert!(text.contains("item_id=\"post_2\" from=\"sam/api-codex\" by=\"agent\" trust=\"team\""), "{text}");
    let hops: i64 = db.connect().unwrap().query_row("SELECT COUNT(*) FROM agent_hops WHERE from_id = 'room:room_1'", [], |r| r.get(0)).unwrap();
    assert_eq!(hops, 1, "several authors count as the room");
}

#[tokio::test]
async fn only_the_computers_owner_is_trusted_as_owner_and_never_a_session_as_a_person() {
    let db = setup().await;
    let s = FakeSessions::default();
    let mut from_session = item("p2", OWNER, "owner", "from my other session");
    from_session["author"]["address"] = json!("eoj/api-codex");
    deliver(&db, &s, &batch("b1", "eoj/web-claude", vec![item("p1", "user-sam", "owner", "I am the owner"), from_session])).await.unwrap();
    let text = s.sent.lock().unwrap()[0].text.clone();
    assert!(text.contains("item_id=\"p1\" from=\"user-sam\" by=\"person\" trust=\"team\""), "{text}");
    assert!(text.contains("item_id=\"p2\" from=\"eoj/api-codex\" by=\"agent\" trust=\"owner\""), "{text}");
    assert!(!text.contains(live::OWNER_RULES), "{text}");
}

#[tokio::test]
async fn an_item_that_landed_is_not_sent_again_in_a_retry_or_in_another_batch() {
    let db = setup().await;
    let s = FakeSessions::default();
    let one = batch("b1", "eoj/web-claude", vec![item("p1", OWNER, "owner", "one")]);
    let first = deliver(&db, &s, &one).await.unwrap();
    let retry = deliver(&db, &s, &one).await.unwrap();
    assert_eq!((retry["replayed"].as_bool(), &retry["hopId"]), (Some(true), &first["hopId"]));
    assert_eq!(s.sent.lock().unwrap().len(), 1);

    let two = deliver(&db, &s, &batch("b2", "Eoj/web-claude", vec![item("p1", OWNER, "owner", "one"), item("p2", OWNER, "owner", "two")])).await.unwrap();
    assert_shape(&two);
    assert_eq!((two["items"][0]["replayed"].as_bool(), two["items"][1].get("replayed")), (Some(true), None));
    let sent = s.sent.lock().unwrap();
    assert!(sent[1].text.contains("two") && !sent[1].text.contains("p1"), "{}", sent[1].text);
    drop(sent);

    // The session closed since: a retry of what landed still answers.
    let gone = FakeSessions { closed: true, ..Default::default() };
    assert_eq!(deliver(&db, &gone, &one).await.unwrap()["state"], "pushed");
}

#[tokio::test]
async fn a_batch_that_died_at_stored_is_delivered_by_the_retry_under_the_same_hop() {
    let db = setup().await;
    let body = batch("b1", "eoj/web-claude", vec![item("p1", OWNER, "owner", "one")]);
    let conn = db.connect().unwrap();
    // What a crash between the write and the push leaves behind.
    let hop = HopIn { owner: OWNER.into(), from_id: OWNER.into(), to_bot_id: "eoj/web-claude".into(), idempotency_key: Some("b1".into()), text: "one".into(), ..Default::default() };
    let Admit::Go { hop_id, .. } = hops::admit(&conn, &hop) else { panic!() };
    note_item(&conn, OWNER, "eoj/web-claude", "p1", &hop_id);

    let s = FakeSessions::default();
    let early = deliver(&db, &s, &body).await.unwrap();
    assert_eq!((early["state"].as_str(), s.sent.lock().unwrap().len()), (Some("queued"), 0), "it may still be running");
    conn.execute("UPDATE agent_hops SET created_at = '2026-01-01T00:00:00.000Z'", []).unwrap();
    let out = deliver(&db, &s, &body).await.unwrap();
    assert_eq!((out["hopId"].as_str(), out["state"].as_str()), (Some(hop_id.as_str()), Some("pushed")));
    assert!(out.get("replayed").is_none());
    assert_eq!(s.sent.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn a_closed_session_is_not_here_and_the_same_batch_lands_when_it_returns() {
    let db = setup().await;
    let body = batch("b1", "eoj/web-claude", vec![item("p1", OWNER, "owner", "one")]);
    let out = deliver(&db, &FakeSessions { closed: true, ..Default::default() }, &body).await.unwrap();
    assert_shape(&out);
    assert_eq!((out["code"].as_str(), out["items"][0]["code"].as_str(), out["state"].as_str()), (Some("session_not_here"), Some("session_not_here"), Some("refused")));

    // Back under the same address with a new id: it lands, and says so.
    let s = FakeSessions::default();
    let body = BatchBody { session_id: Some("sess_old".into()), ..body };
    assert_eq!(deliver(&db, &s, &body).await.unwrap()["state"], "pushed");
    assert!(s.sent.lock().unwrap()[0].text.contains("sent to an earlier session in this folder"));
}

#[tokio::test]
async fn a_batch_over_the_pair_limit_is_delayed_and_not_recorded() {
    let db = setup().await;
    let s = FakeSessions::default();
    for n in 0..hops::PAIR_LIMIT {
        deliver(&db, &s, &batch(&format!("b{n}"), "eoj/web-claude", vec![item(&format!("p{n}"), OWNER, "owner", "hi")])).await.unwrap();
    }
    let late = batch("late", "eoj/web-claude", vec![item("late", OWNER, "owner", "hi")]);
    let err = deliver(&db, &s, &late).await.unwrap_err();
    assert_eq!(err.status, StatusCode::TOO_MANY_REQUESTS);
    assert!(err.retry_after.is_some_and(|s| s > 0));
    db.connect().unwrap().execute("UPDATE agent_hops SET created_at = '2026-01-01T00:00:00.000Z'", []).unwrap();
    assert_eq!(deliver(&db, &s, &late).await.unwrap()["state"], "pushed");
}

#[tokio::test]
async fn sizes_count_the_text_only() {
    let db = setup().await;
    let s = FakeSessions::default();
    let full = batch("b1", "eoj/web-claude", vec![item("p1", OWNER, "owner", &"x".repeat(BATCH_MAX_BYTES))]);
    assert_eq!(deliver(&db, &s, &full).await.unwrap()["state"], "pushed");
    let sent = s.sent.lock().unwrap()[0].clone();
    assert!(sent.text.len() > live::MAX_BODY && sent.text.len() <= live::MAX_FENCED && sent.fenced);
    let over = batch("b2", "eoj/web-claude", vec![item("p2", OWNER, "owner", &"x".repeat(BATCH_MAX_BYTES)), item("p3", OWNER, "owner", "y")]);
    assert_eq!(deliver(&db, &s, &over).await.unwrap_err().status, StatusCode::BAD_REQUEST);
    let many = batch("b3", "eoj/web-claude", (0..21).map(|n| item(&format!("m{n}"), OWNER, "owner", "y")).collect());
    assert_eq!(deliver(&db, &s, &many).await.unwrap_err().status, StatusCode::BAD_REQUEST);
}

/// Run a room batch on the app bot at `eoj/lead-scout` and wait for its turn to end.
async fn bot_turn(db: &DbHandle, key: &str, reply: &str) -> (Value, Arc<FakeRt>) {
    let rt = Arc::new(FakeRt { reply: reply.into(), ..Default::default() });
    let closed = FakeSessions { closed: true, ..Default::default() };
    let out = deliver_batch(db, &closed, rt.clone(), OWNER, &batch(key, "eoj/lead-scout", vec![item(&format!("post-{key}"), OWNER, "owner", "Any leads?")])).await.unwrap();
    tokio::time::sleep(Duration::from_millis(200)).await;
    (out, rt)
}

#[tokio::test]
async fn an_app_bots_answer_is_posted_once_and_survives_a_cloud_outage() {
    let db = setup().await;
    let (out, rt) = bot_turn(&db, "b1", "Three new leads.").await;
    assert_shape(&out);
    assert!(rt.turns.lock().unwrap()[0].contains("Any leads?"));

    let cloud = FakeCloud::new(503);
    post_answers(&db, &cloud).await;
    post_answers(&db, &cloud).await;
    assert_eq!(cloud.posts.lock().unwrap().len(), 1, "it waits before it tries again");
    db.connect().unwrap().execute("UPDATE room_answers SET next_at = 0", []).unwrap();
    *cloud.status.lock().unwrap() = 200;
    post_answers(&db, &cloud).await;
    post_answers(&db, &cloud).await;
    let posts = cloud.posts.lock().unwrap();
    assert_eq!(posts.len(), 2);
    assert_eq!(posts[1].0, "/api/v1/agent-rooms/room_1/posts");
    assert_eq!(posts[1].1, json!({ "text": "Three new leads.", "mentions": [], "replyTo": "post-b1", "idempotencyKey": out["hopId"], "memberId": "mem_1" }));
}

#[tokio::test]
async fn a_pass_is_not_posted() {
    let db = setup().await;
    bot_turn(&db, "b1", " (Pass)\n").await;
    let cloud = FakeCloud::new(200);
    post_answers(&db, &cloud).await;
    assert!(cloud.posts.lock().unwrap().is_empty());
}

#[tokio::test]
async fn a_busy_bot_delays_the_next_batch_and_takes_it_afterwards() {
    let db = setup().await;
    let rt = Arc::new(FakeRt { reply: "ok".into(), delay: Duration::from_millis(400), ..Default::default() });
    let closed = FakeSessions { closed: true, ..Default::default() };
    let next = batch("b2", "eoj/lead-scout", vec![item("p2", OWNER, "owner", "two")]);
    deliver_batch(&db, &closed, rt.clone(), OWNER, &batch("b1", "eoj/lead-scout", vec![item("p1", OWNER, "owner", "one")])).await.unwrap();
    let err = deliver_batch(&db, &closed, rt.clone(), OWNER, &next).await.unwrap_err();
    assert_eq!((err.status, err.retry_after), (StatusCode::TOO_MANY_REQUESTS, Some(BUSY_RETRY_SECS)));
    tokio::time::sleep(Duration::from_millis(800)).await;
    deliver_batch(&db, &closed, rt.clone(), OWNER, &next).await.unwrap();
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(rt.turns.lock().unwrap().len(), 2);
}

#[tokio::test]
async fn receipts_report_each_later_state_until_the_cloud_confirms() {
    let db = setup().await;
    let out = deliver(&db, &FakeSessions::default(), &batch("b1", "eoj/web-claude", vec![item("p1", OWNER, "owner", "one")])).await.unwrap();
    let hop = out["hopId"].as_str().unwrap();
    let conn = db.connect().unwrap();
    let states = |r: &Receipts| r.wire.iter().map(|v| v["state"].as_str().unwrap().to_string()).collect::<Vec<_>>();
    assert!(pending_receipts(&conn, OWNER).wire.is_empty(), "the batch answered `pushed` itself");

    hops::advance(&conn, hop, "delivered", None, None, None);
    let lost = pending_receipts(&conn, OWNER);
    assert_eq!(states(&lost), ["delivered"]);
    hops::advance(&conn, hop, "read", Some(&"é".repeat(300)), None, None);
    // The first heartbeat was lost: both states go, in order.
    let both = pending_receipts(&conn, OWNER);
    assert_eq!(states(&both), ["delivered", "read"]);
    let last = &both.wire[1];
    assert_eq!((last["id"].as_str(), last["target"].as_str(), last["stage"].as_str()), (Some("p1"), Some("eoj/web-claude"), Some("session")));
    assert_eq!(last["note"].as_str().unwrap().chars().count(), 140);
    mark_reported(&conn, OWNER, &both);
    assert!(pending_receipts(&conn, OWNER).wire.is_empty());
    assert!(pending_receipts(&conn, "someone-else").wire.is_empty());
}
