//! Real Postgres; the computers and Clerk are the stand-in from the kept-message tests.

use super::*;
use crate::services::kept_messages::tests::{cipher, ok, report, world, FakeEdge};
use crate::services::kept_messages::{apply_receipts, drain_runtime, RelayResult, BATCH_PATH, KEPT_TTL_DAYS, PAIR_BATCHES};
use crate::services::room_outbox::{sweep, CATCHUP_POSTS};

struct Test {
    db: PgPool,
    edge: FakeEdge,
    cipher: CredentialCipher,
    room: String,
}

fn person(user: &str) -> Actor {
    Actor { user: user.into(), display: user.into(), runtime: None, session: true }
}

/// The same account through an API key, which an agent can read.
fn key_of(user: &str) -> Actor {
    Actor { session: false, ..person(user) }
}

fn computer(user: &str, runtime: &str) -> Actor {
    Actor { user: user.into(), display: String::new(), runtime: Some(runtime.into()), session: false }
}

fn says(text: &str, key: &str) -> PostBody {
    PostBody { text: text.into(), idempotency_key: key.into(), ..Default::default() }
}

impl Test {
    /// A room of Eoj's, with Sam in it. Both computers are on.
    async fn new() -> Self {
        let db = world().await;
        sqlx::query("UPDATE runtime_devices SET last_heartbeat_at = now()").execute(&db).await.unwrap();
        let edge = FakeEdge::new(&[("eoj", &["org_1"][..]), ("sam", &["org_1"][..])]);
        let mut t = Self { db, edge, cipher: cipher(), room: String::new() };
        let room = t.rooms().create(&person("eoj"), " Release ").await.unwrap();
        assert_eq!((room["name"].as_str(), room["people"][0]["role"].as_str()), (Some("Release"), Some("owner")));
        t.room = room["roomId"].as_str().unwrap().to_string();
        t.rooms().invite(&person("eoj"), &t.room, "sam").await.unwrap();
        t.rooms().accept(&person("sam"), &t.room).await.unwrap();
        t
    }

    fn rooms(&self) -> Rooms<'_> {
        Rooms { db: &self.db, cipher: Some(&self.cipher), edge: &self.edge }
    }

    async fn join(&self, who: &Actor, address: &str) -> String {
        let body = MemberBody { address: address.into(), runtime_id: None };
        self.rooms().add_member(who, &self.room, &body).await.unwrap()["member"]["memberId"].as_str().unwrap().to_string()
    }

    async fn post(&self, who: &Actor, body: PostBody) -> Value {
        self.rooms().post(who, &self.room, &body).await.unwrap().answer
    }

    async fn drain(&self, owner: &str, runtime: &str) {
        drain_runtime(&self.db, Some(&self.cipher), &self.edge, owner, runtime).await.unwrap();
    }

    /// The waits between batches and retries are over.
    async fn later(&self) {
        sqlx::raw_sql(
            "UPDATE agent_room_members SET last_batch_at = NULL; \
             UPDATE agent_room_receipts SET next_attempt_at = now() - interval '1 second', claimed_until = now() - interval '1 second' WHERE pending",
        )
        .execute(&self.db)
        .await
        .unwrap();
    }

    async fn receipts_of(&self, member: &str) -> Vec<String> {
        sqlx::query_scalar("SELECT state FROM agent_room_receipts WHERE member_id = $1 ORDER BY seq").bind(member).fetch_all(&self.db).await.unwrap()
    }
}

/// The HTTP routes with a signed-in person, an API key for `eoj` and `ana`, and Eoj's computers.
mod http {
    use super::*;
    use crate::routes::runtime_events::TS_HEADER;
    use crate::routes::runtime_pairing::sha256_hex;
    use crate::routes::test_support::{seed_runtime_device, test_state, MockGateway};
    use axum::{body::Body, http::StatusCode};
    use tower::ServiceExt;

    async fn app() -> (Router, PgPool) {
        let state = test_state(Arc::new(MockGateway::new(None, vec![]))).await;
        let db = state.db.clone();
        sqlx::raw_sql("ALTER TABLE runtime_devices ADD COLUMN last_heartbeat_at timestamptz").execute(&db).await.unwrap();
        for sql in [include_str!("../../migrations_pg/096_team_sessions.sql"), include_str!("../../migrations_pg/208_agent_messages.sql")] {
            sqlx::raw_sql(&sql.replace("public.", "")).execute(&db).await.unwrap();
        }
        for user in ["eoj", "ana"] {
            sqlx::query("INSERT INTO api_tokens (id, token_hash, name, user_id, permissions) VALUES ($1, $2, 't', $1, '[\"*\"]')")
                .bind(user)
                .bind(crate::services::api_keys::hash_token(&format!("allternit_{user}")))
                .execute(&db)
                .await
                .unwrap();
        }
        for (rt, address) in [("rt_mac", "eoj/web-claude"), ("rt_mini", "eoj/home-codex")] {
            seed_runtime_device(&db, rt, "eoj").await;
            report(&db, rt, "eoj", &[(address, "s")]).await;
        }
        (routes().with_state(state), db)
    }

    async fn send(app: &Router, request: axum::http::request::Builder, body: &Value) -> (StatusCode, Value) {
        let resp = app.clone().oneshot(request.body(Body::from(body.to_string())).unwrap()).await.unwrap();
        let status = resp.status();
        let bytes = axum::body::to_bytes(resp.into_body(), 1 << 20).await.unwrap();
        (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
    }

    async fn by_token(app: &Router, user: &str, method: &str, path: &str, body: Value) -> (StatusCode, Value) {
        send(app, axum::http::Request::builder().method(method).uri(path).header("authorization", format!("Bearer allternit_{user}")), &body).await
    }

    async fn by_person(app: &Router, user: &str, method: &str, path: &str, body: Value) -> (StatusCode, Value) {
        send(app, axum::http::Request::builder().method(method).uri(path).header("x-test-session-user", user), &body).await
    }

    async fn by_computer(app: &Router, runtime: &str, method: &str, path: &str, body: Value) -> (StatusCode, Value) {
        let now = Utc::now().timestamp();
        let key = sha256_hex(format!("token-of-{runtime}").as_bytes());
        let signed_path = path.split('?').next().unwrap();
        let sig = crate::routes::runtime_relay::sign_runtime_request(&key, now, method, signed_path, body.to_string().as_bytes());
        let request = axum::http::Request::builder().method(method).uri(path).header(RUNTIME_ID_HEADER, runtime).header(TS_HEADER, now.to_string()).header(SIG_HEADER, sig);
        send(app, request, &body).await
    }

    #[tokio::test]
    async fn a_room_you_are_not_in_does_not_exist() {
        let (app, _db) = app().await;
        let (status, room) = by_person(&app, "eoj", "POST", "/api/v1/agent-rooms", json!({ "name": "Release" })).await;
        assert_eq!(status, StatusCode::OK, "{room}");
        let path = format!("/api/v1/agent-rooms/{}", room["roomId"].as_str().unwrap());
        for (method, path) in [("GET", path.clone()), ("DELETE", path.clone()), ("GET", format!("{path}/posts")), ("POST", format!("{path}/accept"))] {
            let (status, v) = by_person(&app, "ana", method, &path, json!({})).await;
            assert_eq!((status, v["message"].as_str()), (StatusCode::NOT_FOUND, Some("No such room.")), "{method} {path}");
        }
        assert_eq!(by_token(&app, "ana", "GET", &path, json!({})).await.0, StatusCode::NOT_FOUND);
        assert_eq!(by_token(&app, "ana", "GET", "/api/v1/agent-rooms", json!({})).await.1, json!({ "rooms": [] }));
        let (status, _) = send(&app, axum::http::Request::get(&path), &json!({})).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
    }

    #[tokio::test]
    async fn a_computer_adds_and_speaks_for_its_own_sessions_only() {
        let (app, _db) = app().await;
        let (_, room) = by_person(&app, "eoj", "POST", "/api/v1/agent-rooms", json!({ "name": "Release" })).await;
        let path = format!("/api/v1/agent-rooms/{}", room["roomId"].as_str().unwrap());
        let members = format!("{path}/members");
        // Same owner, but the session runs on the other computer.
        for body in [json!({ "address": "eoj/home-codex" }), json!({ "address": "eoj/home-codex", "runtimeId": "rt_mini" }), json!({ "address": "sam/api-codex" })] {
            assert_eq!(by_computer(&app, "rt_mac", "POST", &members, body).await.0, StatusCode::FORBIDDEN);
        }
        let (status, v) = by_computer(&app, "rt_mac", "POST", &members, json!({ "address": "eoj/web-claude" })).await;
        assert_eq!((status, v["member"]["display"].as_str()), (StatusCode::OK, Some("web-claude")), "{v}");
        let mem = v["member"]["memberId"].as_str().unwrap();
        // The query is not part of the signature. Another computer may not read as this agent.
        let posts = format!("{path}/posts?after=0&memberId={mem}");
        assert_eq!(by_computer(&app, "rt_mac", "GET", &posts, json!({})).await.0, StatusCode::OK);
        assert_eq!(by_computer(&app, "rt_mini", "GET", &posts, json!({})).await.0, StatusCode::FORBIDDEN);
        assert_eq!(by_computer(&app, "rt_mac", "DELETE", &path, json!({})).await.0, StatusCode::FORBIDDEN, "deleting a room is for people");
    }

    #[tokio::test]
    async fn only_the_signed_in_person_acts_as_the_person() {
        let (app, db) = app().await;
        let rooms = "/api/v1/agent-rooms";
        let (_, room) = by_person(&app, "eoj", "POST", rooms, json!({ "name": "Release" })).await;
        let path = format!("{rooms}/{}", room["roomId"].as_str().unwrap());
        let post = json!({ "text": "hi", "mentions": [], "idempotencyKey": "k" });
        let person_only = [
            ("POST", rooms.to_string(), json!({ "name": "Mine" })),
            ("PATCH", path.clone(), json!({ "name": "Mine" })),
            ("DELETE", path.clone(), json!({})),
            ("POST", format!("{path}/people"), json!({ "userId": "ana" })),
            ("DELETE", format!("{path}/people/ana"), json!({})),
            ("POST", format!("{path}/accept"), json!({})),
            ("POST", format!("{path}/resume"), json!({})),
            ("POST", format!("{path}/posts"), post.clone()),
            ("DELETE", format!("{path}/posts/post_1"), json!({})),
            ("DELETE", format!("{path}/posts/post_1/receipts/mem_1"), json!({})),
        ];
        let refused = (StatusCode::FORBIDDEN, Some("person_required"));
        for (method, path, body) in person_only {
            let (status, v) = by_token(&app, "eoj", method, &path, body.clone()).await;
            assert_eq!((status, v["code"].as_str()), refused, "key: {method} {path}");
            if !path.ends_with("/posts") {
                let (status, v) = by_computer(&app, "rt_mac", method, &path, body.clone()).await;
                assert_eq!((status, v["code"].as_str()), refused, "computer: {method} {path}");
            }
            // A session token does not help an agent's own request, or a page of an app.
            for (header, value) in [("x-allternit-agent-id", "bot_1"), ("origin", "https://demo.allternitusercontent.com")] {
                let request = axum::http::Request::builder().method(method).uri(&path).header("x-test-session-user", "eoj").header(header, value);
                let (status, v) = send(&app, request, &body).await;
                assert_eq!((status, v["code"].as_str()), refused, "{header}: {method} {path}");
            }
        }
        // A computer posts only as a named agent.
        assert_eq!(by_computer(&app, "rt_mac", "POST", &format!("{path}/posts"), post).await.0, StatusCode::BAD_REQUEST);
        let posts: i64 = sqlx::query_scalar("SELECT count(*) FROM agent_room_posts").fetch_one(&db).await.unwrap();
        assert_eq!(posts, 0);

        for path in [rooms.to_string(), path.clone(), format!("{path}/posts")] {
            assert_eq!(by_token(&app, "eoj", "GET", &path, json!({})).await.0, StatusCode::OK, "a key still reads {path}");
        }
    }
}

#[tokio::test]
async fn a_key_can_leave_and_take_out_its_own_agents_only() {
    let t = Test::new().await;
    let a = t.join(&computer("eoj", "rt_mac"), "eoj/web-claude").await;
    let b = t.join(&computer("sam", "rt_studio"), "sam/api-codex").await;
    let rooms = t.rooms();
    assert!(matches!(rooms.remove_member(&key_of("eoj"), &t.room, &b).await, Err(ApiError::PersonRequired(_))), "the room owner, but not in person");
    assert!(matches!(rooms.remove_person(&key_of("eoj"), &t.room, "sam").await, Err(ApiError::PersonRequired(_))));
    rooms.remove_member(&key_of("eoj"), &t.room, &a).await.unwrap();
    rooms.remove_person(&key_of("sam"), &t.room, "sam").await.unwrap();
    assert!(matches!(rooms.get(&person("sam"), &t.room).await, Err(ApiError::NotFound(_))));
}

#[tokio::test]
async fn one_post_reaches_twenty_agents_with_a_receipt_and_a_trace_each() {
    let t = Test::new().await;
    let names: Vec<String> = (0..21).map(|i| format!("eoj/w{i}-claude")).collect();
    let sessions: Vec<(&str, &str)> = names.iter().map(|n| (n.as_str(), n.as_str())).collect();
    report(&t.db, "rt_mac", "eoj", &sessions).await;
    let eoj = person("eoj");
    for name in &names[..20] {
        t.join(&eoj, name).await;
    }
    let again = t.join(&eoj, &names[0]).await;
    assert_eq!(t.rooms().get(&eoj, &t.room).await.unwrap()["members"].as_array().unwrap().len(), 20, "adding {again} twice is one member");
    let full = t.rooms().add_member(&eoj, &t.room, &MemberBody { address: names[20].clone(), runtime_id: None }).await;
    assert!(matches!(full, Err(ApiError::Conflict(_))));

    let v = t.post(&eoj, says("Status, everyone?", "k1")).await;
    assert_eq!(v["receipts"].as_array().unwrap().len(), 20);
    assert!(v["receipts"].as_array().unwrap().iter().all(|r| r["note"] == "Will be woken."));
    assert_eq!(t.post(&eoj, says("Status, everyone?", "k1")).await["post"]["postId"], v["post"]["postId"], "the same key is one post");

    t.drain("eoj", "rt_mac").await;
    let seen = t.edge.requests();
    assert_eq!(seen.len(), 20);
    assert!(seen.iter().all(|(_, path, b)| path == BATCH_PATH && b["items"][0]["trust"] == "owner" && b["items"][0]["kind"] == "post" && b["room"]["olderCount"] == 0));
    let page = t.rooms().posts(&eoj, &t.room, 0, None).await.unwrap();
    for r in page["posts"][0]["receipts"].as_array().unwrap() {
        let steps: Vec<&str> = r["trace"].as_array().unwrap().iter().map(|s| s["state"].as_str().unwrap()).collect();
        assert_eq!((r["state"].as_str(), steps), (Some("delivered"), vec!["queued", "delivered"]));
    }
}

#[tokio::test]
async fn an_agents_post_wakes_only_who_it_names_and_everyone_once() {
    let t = Test::new().await;
    let (mac, studio) = (computer("eoj", "rt_mac"), computer("sam", "rt_studio"));
    let (a, b) = (t.join(&mac, "eoj/web-claude").await, t.join(&studio, "sam/api-codex").await);
    t.post(&mac, PostBody { member_id: Some(a.clone()), ..says("just noting", "1") }).await;
    t.drain("sam", "rt_studio").await;
    assert!(t.edge.requests().is_empty(), "unread, not woken");

    t.post(&mac, PostBody { member_id: Some(a.clone()), mentions: vec![b.clone()], ..says("please review", "2") }).await;
    t.drain("sam", "rt_studio").await;
    let seen = t.edge.requests();
    assert_eq!(seen.len(), 1);
    let items = seen[0].2["items"].as_array().unwrap();
    assert_eq!(items.iter().map(|i| i["text"].as_str().unwrap()).collect::<Vec<_>>(), ["just noting", "please review"], "it gets the unread post too");
    assert_eq!((items[0]["trust"].as_str(), items[0]["author"]["address"].as_str()), (Some("team"), Some("eoj/web-claude")));

    let all = |key: &str| PostBody { member_id: Some(a.clone()), mentions: vec![EVERYONE.into()], ..says("all", key) };
    t.post(&mac, all("3")).await;
    assert!(matches!(t.rooms().post(&mac, &t.room, &all("4")).await, Err(ApiError::TooManyRequests(_))));
    // It may not speak as someone else's agent, and a person's token may not speak as an agent.
    let as_b = PostBody { member_id: Some(b.clone()), ..says("x", "5") };
    assert!(matches!(t.rooms().post(&mac, &t.room, &as_b).await, Err(ApiError::Forbidden(_))));
    assert!(matches!(t.rooms().post(&person("sam"), &t.room, &as_b).await, Err(ApiError::BadRequest(_))));
}

#[tokio::test]
async fn two_agents_answering_each_other_end_in_a_pause_until_a_person_resumes() {
    let t = Test::new().await;
    let (mac, studio) = (computer("eoj", "rt_mac"), computer("sam", "rt_studio"));
    let (a, b) = (t.join(&mac, "eoj/web-claude").await, t.join(&studio, "sam/api-codex").await);
    let start = t.post(&person("eoj"), says("discuss", "p")).await["post"]["postId"].as_str().unwrap().to_string();
    // The worst case: each answer goes back to the person's post, so the depth never grows.
    let turn = |i: usize| {
        let (who, me, other) = if i % 2 == 0 { (&mac, &a, &b) } else { (&studio, &b, &a) };
        (who, PostBody { member_id: Some(me.clone()), mentions: vec![other.clone()], reply_to: Some(start.clone()), ..says("and?", &format!("t{i}")) })
    };
    let is_paused = || async { !t.rooms().get(&person("eoj"), &t.room).await.unwrap()["paused"].is_null() };
    for i in 0..ROOM_AGENT_WAKES as usize {
        let (who, body) = turn(i);
        assert_eq!(t.post(who, body).await["receipts"][0]["note"], "Will be woken.");
    }
    assert!(!is_paused().await);
    let (who, body) = turn(40);
    let v = t.post(who, body).await;
    assert_eq!(v["receipts"][0]["note"], "Not woken: the room is paused.", "stored, but it wakes nobody");
    assert!(is_paused().await);
    t.post(&person("sam"), says("a person still gets through", "q")).await;
    t.drain("sam", "rt_studio").await;
    assert_eq!(t.edge.requests().len(), 1);

    let (room, _) = t.rooms().resume(&person("sam"), &t.room).await.unwrap();
    assert!(room["paused"].is_null());
    let (who, body) = turn(41);
    assert_eq!(t.post(who, body).await["receipts"][0]["note"], "Will be woken.");
}

#[tokio::test]
async fn a_long_chain_of_agent_replies_stops_waking() {
    let t = Test::new().await;
    let (mac, studio) = (computer("eoj", "rt_mac"), computer("sam", "rt_studio"));
    let (a, b) = (t.join(&mac, "eoj/web-claude").await, t.join(&studio, "sam/api-codex").await);
    let mut last = t.post(&person("eoj"), says("go", "p")).await["post"]["postId"].as_str().unwrap().to_string();
    for i in 1..=5 {
        let (who, me, other) = if i % 2 == 0 { (&mac, &a, &b) } else { (&studio, &b, &a) };
        let v = t.post(who, PostBody { member_id: Some(me.clone()), mentions: vec![other.clone()], reply_to: Some(last), ..says("re", &format!("{i}")) }).await;
        assert_eq!(v["post"]["depth"], i);
        assert_eq!(v["receipts"][0]["note"] == "Will be woken.", i <= AGENT_DEPTH_WAKE_MAX, "{v}");
        last = v["post"]["postId"].as_str().unwrap().to_string();
    }
}

#[tokio::test]
async fn a_member_that_was_away_gets_the_newest_twenty_and_a_count() {
    let t = Test::new().await;
    let b = t.join(&computer("sam", "rt_studio"), "sam/api-codex").await;
    for i in 1..=25 {
        t.post(&person("eoj"), says(&format!("p{i}"), &format!("{i}"))).await;
    }
    t.edge.answer(RelayResult::NotSent);
    t.drain("sam", "rt_studio").await;
    assert!(t.receipts_of(&b).await.iter().all(|s| s == "queued"), "nothing is given up before it arrives");

    t.drain("sam", "rt_studio").await;
    let batch = t.edge.requests().last().unwrap().2.clone();
    let items = batch["items"].as_array().unwrap();
    assert_eq!((items.len(), items[0]["text"].as_str(), batch["room"]["olderCount"].as_i64()), (CATCHUP_POSTS, Some("p6"), Some(5)));
    let states = t.receipts_of(&b).await;
    assert!(states[..5].iter().all(|s| s == "expired") && states[5..].iter().all(|s| s == "delivered"), "{states:?}");
    let sent = t.edge.requests().len();
    t.later().await;
    t.drain("sam", "rt_studio").await;
    assert_eq!(t.edge.requests().len(), sent, "nothing is left to send");
}

#[tokio::test]
async fn an_unconfirmed_batch_goes_again_exactly_as_it_was() {
    let t = Test::new().await;
    let b = t.join(&computer("sam", "rt_studio"), "sam/api-codex").await;
    t.post(&person("eoj"), says("one", "1")).await;
    t.edge.answer(RelayResult::Unknown);
    t.drain("sam", "rt_studio").await;
    t.post(&person("eoj"), says("two", "2")).await;
    t.later().await;
    t.edge.answer(ok(json!({ "hopId": "h", "state": "delivered", "tier": "push", "replayed": true })));
    t.drain("sam", "rt_studio").await;
    t.later().await;
    t.drain("sam", "rt_studio").await;
    let seen = t.edge.requests();
    assert_eq!(seen.len(), 3);
    assert_eq!((&seen[0].2["idempotencyKey"], &seen[0].2["items"]), (&seen[1].2["idempotencyKey"], &seen[1].2["items"]));
    assert_eq!(seen[2].2["items"][0]["text"], "two");
    assert_eq!(t.receipts_of(&b).await, ["delivered", "delivered"]);
}

#[tokio::test]
async fn a_busy_computer_delays_a_post_and_never_ends_it() {
    let t = Test::new().await;
    let mem = t.join(&person("sam"), "sam/api-codex").await;
    t.post(&person("eoj"), says("status?", "k1")).await;
    t.edge.answer(RelayResult::Answer { status: 429, body: json!({ "error": "Scout is still working on the last batch." }) });
    t.drain("sam", "rt_studio").await;
    assert_eq!(t.receipts_of(&mem).await, ["queued"]);
    t.later().await;
    t.drain("sam", "rt_studio").await;
    assert_eq!(t.receipts_of(&mem).await, ["delivered"]);
    assert_eq!(t.edge.requests().len(), 2);
}

#[tokio::test]
async fn a_5xx_keeps_a_post_and_after_five_it_no_longer_holds_up_the_next() {
    let t = Test::new().await;
    let b = t.join(&computer("sam", "rt_studio"), "sam/api-codex").await;
    let broken = || RelayResult::Answer { status: 502, body: json!({ "error": "database is locked" }) };
    t.post(&person("eoj"), says("one", "1")).await;
    t.edge.answer(broken());
    t.drain("sam", "rt_studio").await;
    t.post(&person("eoj"), says("two", "2")).await;
    sqlx::query("UPDATE agent_room_members SET last_batch_at = NULL").execute(&t.db).await.unwrap();
    t.drain("sam", "rt_studio").await;
    assert_eq!(t.edge.requests().len(), 1, "a new post does not cut the wait short");
    for _ in 0..4 {
        t.later().await;
        t.edge.answer(broken());
        t.drain("sam", "rt_studio").await;
    }
    assert_eq!(t.receipts_of(&b).await, ["queued", "queued"]);
    let seen = t.edge.requests();
    assert_eq!(seen.len(), 5);
    assert!(seen.iter().all(|r| (&r.2["idempotencyKey"], &r.2["items"]) == (&seen[0].2["idempotencyKey"], &seen[0].2["items"])), "always the same batch");

    sqlx::query("UPDATE agent_room_members SET last_batch_at = NULL").execute(&t.db).await.unwrap();
    t.drain("sam", "rt_studio").await;
    assert_eq!(t.receipts_of(&b).await, ["queued", "delivered"], "the first is still retried, not skipped");
    t.later().await;
    t.drain("sam", "rt_studio").await;
    assert_eq!(t.receipts_of(&b).await, ["delivered", "delivered"]);
}

#[tokio::test]
async fn a_pair_over_its_limit_waits_and_loses_nothing() {
    let t = Test::new().await;
    let b = t.join(&computer("sam", "rt_studio"), "sam/api-codex").await;
    for i in 0..=PAIR_BATCHES {
        t.post(&person("eoj"), says("x", &format!("{i}"))).await;
        t.later().await;
        t.drain("sam", "rt_studio").await;
    }
    assert_eq!(t.edge.requests().len(), PAIR_BATCHES as usize);
    assert_eq!(t.receipts_of(&b).await.last().unwrap(), "queued");
    sqlx::query("UPDATE agent_delivery_log SET sent_at = sent_at - interval '11 minutes'").execute(&t.db).await.unwrap();
    t.drain("sam", "rt_studio").await;
    assert_eq!(t.receipts_of(&b).await.last().unwrap(), "delivered");
}

#[tokio::test]
async fn leaving_the_room_or_the_organization_ends_access() {
    let t = Test::new().await;
    let studio = computer("sam", "rt_studio");
    t.post(&person("eoj"), says("before", "0")).await;
    let b = t.join(&studio, "sam/api-codex").await;
    t.post(&person("eoj"), says("after", "1")).await;
    let seen = t.rooms().posts(&studio, &t.room, 0, Some(&b)).await.unwrap();
    assert_eq!((seen["posts"].as_array().unwrap().len(), seen["posts"][0]["text"].as_str()), (1, Some("after")), "an agent reads from when it joined");

    t.edge.orgs.lock().unwrap().insert("sam".into(), vec!["org_2".into()]);
    assert!(matches!(t.rooms().get(&person("sam"), &t.room).await, Err(ApiError::NotFound(_))));
    assert_eq!(t.rooms().list(&person("sam")).await.unwrap(), json!({ "rooms": [] }));
    t.drain("sam", "rt_studio").await;
    assert!(t.edge.requests().is_empty());
    assert_eq!(t.receipts_of(&b).await, ["refused"]);

    t.edge.orgs.lock().unwrap().insert("sam".into(), vec!["org_1".into()]);
    t.post(&person("eoj"), says("bye", "2")).await;
    assert!(matches!(t.rooms().remove_person(&person("eoj"), &t.room, "eoj").await, Err(ApiError::Forbidden(_))));
    t.rooms().remove_person(&person("eoj"), &t.room, "sam").await.unwrap();
    assert_eq!(t.receipts_of(&b).await, ["refused", "cancelled"], "their agent went too");
    assert!(matches!(t.rooms().get(&studio, &t.room).await, Err(ApiError::NotFound(_))));
}

#[tokio::test]
async fn people_outside_the_organization_cannot_be_invited() {
    let t = Test::new().await;
    t.edge.orgs.lock().unwrap().insert("ana".into(), vec!["org_9".into()]);
    assert!(matches!(t.rooms().invite(&person("eoj"), &t.room, "ana").await, Err(ApiError::Forbidden(_))));
    assert!(matches!(t.rooms().invite(&person("eoj"), &t.room, "nobody").await, Err(ApiError::ServiceUnavailable(_))), "no answer from Clerk is not a yes");
    assert!(matches!(t.rooms().invite(&person("sam"), &t.room, "ana").await, Err(ApiError::Forbidden(_))));
}

#[tokio::test]
async fn only_a_person_naming_an_agent_starts_its_computer() {
    let t = Test::new().await;
    let mac = computer("eoj", "rt_mac");
    let (a, b) = (t.join(&mac, "eoj/web-claude").await, t.join(&computer("sam", "rt_studio"), "sam/api-codex").await);
    sqlx::query("UPDATE runtime_devices SET last_heartbeat_at = now() - interval '1 hour' WHERE id = 'rt_studio'").execute(&t.db).await.unwrap();
    let start = |who: Actor, body: PostBody| {
        let (rooms, room) = (t.rooms(), t.room.clone());
        async move { rooms.post(&who, &room, &body).await.unwrap().start }
    };
    assert!(start(person("eoj"), says("anyone?", "1")).await.is_empty());
    assert!(start(mac, PostBody { member_id: Some(a), mentions: vec![b.clone()], ..says("hey", "2") }).await.is_empty());
    let named = start(person("eoj"), PostBody { mentions: vec![b], ..says("you", "3") }).await;
    assert_eq!(named.into_iter().collect::<Vec<_>>(), ["rt_studio"]);
}

#[tokio::test]
async fn later_receipts_extend_the_trace_and_old_posts_expire() {
    let t = Test::new().await;
    let b = t.join(&computer("sam", "rt_studio"), "sam/api-codex").await;
    let id = t.post(&person("eoj"), says("x", "1")).await["post"]["postId"].as_str().unwrap().to_string();
    t.edge.answer(ok(json!({ "hopId": "h", "state": "pushed", "tier": "push" })));
    t.drain("sam", "rt_studio").await;
    for state in ["read", "delivered", "read"] {
        let beat = json!({ "messageReceipts": [{ "id": id, "target": "sam/api-codex", "hopId": "h", "state": state, "stage": "session", "at": Utc::now().to_rfc3339() }] });
        apply_receipts(&t.db, "rt_studio", &beat).await.unwrap();
    }
    let page = t.rooms().posts(&person("sam"), &t.room, 0, None).await.unwrap();
    let steps: Vec<&str> = page["posts"][0]["receipts"][0]["trace"].as_array().unwrap().iter().map(|s| s["state"].as_str().unwrap()).collect();
    assert_eq!(steps, ["queued", "pushed", "read"], "forward only, each step once");

    t.post(&person("eoj"), says("never delivered", "2")).await;
    sweep(&t.db, Utc::now() + Duration::days(KEPT_TTL_DAYS) + Duration::minutes(1)).await.unwrap();
    assert_eq!(t.receipts_of(&b).await.last().unwrap(), "expired");
    sweep(&t.db, Utc::now() + Duration::days(31)).await.unwrap();
    let left: i64 = sqlx::query_scalar("SELECT count(*) FROM agent_room_posts").fetch_one(&t.db).await.unwrap();
    assert_eq!(left, 0);
}

#[tokio::test]
async fn one_members_kept_copy_can_be_cancelled_until_it_may_have_arrived() {
    let t = Test::new().await;
    let (eoj, sam) = (person("eoj"), person("sam"));
    let (a, b) = (t.join(&computer("eoj", "rt_mac"), "eoj/web-claude").await, t.join(&computer("sam", "rt_studio"), "sam/api-codex").await);
    let id = t.post(&eoj, says("never mind", "1")).await["post"]["postId"].as_str().unwrap().to_string();
    let cancel = |who: Actor, member: String| {
        let (rooms, room, id) = (t.rooms(), t.room.clone(), id.clone());
        async move { rooms.cancel_receipt(&who, &room, &id, &member).await }
    };
    assert!(matches!(cancel(sam, b.clone()).await, Err(ApiError::Forbidden(_))), "neither the author nor the room owner");
    assert!(matches!(cancel(person("ana"), b.clone()).await, Err(ApiError::NotFound(_))));
    assert!(matches!(cancel(eoj.clone(), "mem_x".into()).await, Err(ApiError::NotFound(_))));

    let receipt = cancel(eoj.clone(), b.clone()).await.unwrap();
    assert_eq!((receipt["memberId"].as_str(), receipt["state"].as_str()), (Some(b.as_str()), Some("cancelled")));
    assert_eq!(receipt["trace"].as_array().unwrap().len(), 2);
    assert!(matches!(cancel(eoj.clone(), b.clone()).await, Err(ApiError::Conflict(_))), "it is final");
    t.drain("sam", "rt_studio").await;
    assert!(t.edge.requests().is_empty(), "a cancelled copy is not sent");

    t.edge.answer(RelayResult::Unknown);
    t.drain("eoj", "rt_mac").await;
    assert_eq!(t.edge.requests().len(), 1, "the other agent still gets it");
    assert!(matches!(cancel(eoj, a).await, Err(ApiError::Conflict(_))), "it may already be there");
}
