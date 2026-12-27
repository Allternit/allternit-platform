use super::*;
use axum::body::Body;
use axum::http::Request;
use std::sync::Mutex;
use tower::ServiceExt;

async fn setup(tag: &str) -> Arc<AppState> {
    let dir = std::env::temp_dir().join(format!("allternit-seatcap-{tag}-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let st = crate::test_helpers::app_state(&dir).await;
    let conn = st.db.connect().unwrap();
    for (bot, owner) in [("bot-1", "user-a"), ("bot-2", "user-a"), ("bot-x", "user-b")] {
        conn.execute("INSERT INTO agents (id, user_id, name, model, provider, is_bot, config) VALUES (?1,?2,?1,'m','p',1,'{}')", params![bot, owner]).unwrap();
    }
    st
}

fn owner() -> AuthUser {
    AuthUser { user_id: "user-a".into(), email: None, name: None, avatar_url: None, tenant_id: None, organization_id: None, organization_role: None, organization_slug: None }
}

/// One request through the real router. `person`: with the app window's proof; otherwise the
/// `gizzi login` device token, which signs in as the owner but proves no person.
async fn call(st: &Arc<AppState>, method: &str, path: &str, body: Value, person: bool) -> (StatusCode, Value) {
    let mut req = Request::builder()
        .method(method)
        .uri(path)
        .header("content-type", "application/json")
        .header("authorization", "Bearer allternit_runtime_test")
        .extension(owner());
    if person {
        req = req.header(crate::subscription_routes::HUMAN_PROOF_HEADER, crate::subscription_routes::test_desktop_proof());
    }
    let res = seat_caps_router().with_state(st.clone()).oneshot(req.body(Body::from(body.to_string())).unwrap()).await.unwrap();
    let status = res.status();
    let bytes = axum::body::to_bytes(res.into_body(), usize::MAX).await.unwrap();
    (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
}

fn ask(version: Value) -> Value {
    json!({ "mode": "ask", "perItemCents": null, "perDayCents": null, "seatId": "s1", "org": "personal", "version": version })
}

fn limit(item: Value, day: Value, version: Value) -> Value {
    json!({ "mode": "limit", "perItemCents": item, "perDayCents": day, "seatId": "s1", "org": "org_1", "version": version })
}

const BOT: &str = "/office/seat-caps/bot-1";

fn cap_row(st: &Arc<AppState>, bot: &str, mode: &str, item: Option<i64>, day: Option<i64>) {
    st.db
        .connect()
        .unwrap()
        .execute(
            "INSERT OR REPLACE INTO bot_seat_caps (bot_id, owner, mode, per_item_cents, per_day_cents, version, created_at, updated_at) VALUES (?1,'user-a',?2,?3,?4,1,'t','t')",
            params![bot, mode, item, day],
        )
        .unwrap();
}

#[tokio::test]
async fn the_owners_token_tightens_and_only_a_person_loosens() {
    let st = setup("person").await;
    let (status, cap) = call(&st, "PUT", BOT, limit(json!(5000), json!(null), json!(null)), false).await;
    assert_eq!(status, StatusCode::OK, "{cap}");
    assert_eq!((cap["version"].as_i64(), cap["perItemCents"].as_i64(), &cap["perDayCents"]), (Some(1), Some(5000), &Value::Null));
    // Tighter: a daily amount, a smaller item, then ask.
    assert_eq!(call(&st, "PUT", BOT, limit(json!(5000), json!(9000), json!(1)), false).await.0, StatusCode::OK);
    // Looser in every way there is.
    for (looser, what) in [
        (limit(json!(5001), json!(9000), json!(2)), "a higher item"),
        (limit(json!(5000), json!(9001), json!(2)), "a higher day"),
        (limit(json!(100), json!(null), json!(2)), "no day amount"),
        (json!({ "mode": "none", "perItemCents": null, "perDayCents": null, "seatId": null, "org": "org_1", "version": 2 }), "none"),
    ] {
        let (status, body) = call(&st, "PUT", BOT, looser, false).await;
        assert_eq!((status, body["error"].as_str()), (StatusCode::FORBIDDEN, Some("person_required")), "{what}");
    }
    assert_eq!(call(&st, "PUT", BOT, ask(json!(2)), false).await.0, StatusCode::OK);
    assert_eq!(call(&st, "PUT", BOT, limit(json!(1), json!(1), json!(3)), false).await.0, StatusCode::FORBIDDEN, "ask to limit");
    assert_eq!(effective_of(&st.db, "bot-1").unwrap().rule, Some(Rule::Ask), "nothing refused was written");

    assert_eq!(call(&st, "PUT", BOT, limit(json!(1), json!(1), json!(3)), true).await.0, StatusCode::OK);
    let (status, gone) = call(&st, "PUT", BOT, json!({ "mode": "none", "perItemCents": null, "perDayCents": null, "seatId": null, "org": "org_1", "version": 4 }), true).await;
    assert_eq!((status, gone["mode"].as_str(), gone["version"].as_i64()), (StatusCode::OK, Some("none"), Some(5)), "{gone}");
    assert!(effective_of(&st.db, "bot-1").is_none());
    assert_eq!(call(&st, "GET", "/office/seat-caps", json!(null), false).await.1["caps"], json!([]));
}

#[tokio::test]
async fn a_stale_version_is_409() {
    let st = setup("version").await;
    assert_eq!(call(&st, "PUT", BOT, ask(json!(3)), false).await.0, StatusCode::CONFLICT, "there is no cap 3");
    assert_eq!(call(&st, "PUT", BOT, ask(json!(null)), false).await.0, StatusCode::OK);
    for stale in [json!(null), json!(0), json!(2)] {
        // Even for a person, and even when the change would tighten.
        let (status, body) = call(&st, "PUT", BOT, ask(stale.clone()), true).await;
        assert_eq!((status, body["error"].as_str()), (StatusCode::CONFLICT, Some("version_conflict")), "{stale}");
        assert_eq!((body["cap"]["mode"].as_str(), body["cap"]["version"].as_i64()), (Some("ask"), Some(1)));
    }
    // After a lift the client knows of no cap, and an old version stays stale.
    assert_eq!(call(&st, "PUT", BOT, json!({ "mode": "none", "version": 1 }), true).await.0, StatusCode::OK);
    assert_eq!(call(&st, "PUT", BOT, ask(json!(1)), false).await.0, StatusCode::CONFLICT);
    let (status, cap) = call(&st, "PUT", BOT, ask(json!(null)), false).await;
    assert_eq!((status, cap["version"].as_i64()), (StatusCode::OK, Some(3)), "versions never start over");
}

#[tokio::test]
async fn a_bot_that_is_not_yours_is_bot_not_found() {
    let st = setup("owner").await;
    for bot in ["bot-x", "nope"] {
        let (status, body) = call(&st, "PUT", &format!("/office/seat-caps/{bot}"), ask(json!(null)), true).await;
        assert_eq!((status, body["error"].as_str()), (StatusCode::NOT_FOUND, Some("bot_not_found")), "{bot}");
    }
    cap_row(&st, "bot-x", "ask", None, None);
    assert_eq!(call(&st, "GET", "/office/seat-caps", json!(null), true).await.1["caps"], json!([]));
    for bad in [json!({ "mode": "yes" }), limit(json!(-1), json!(null), json!(null)), limit(json!(1), json!(-1), json!(null))] {
        assert_eq!(call(&st, "PUT", BOT, bad, true).await.0, StatusCode::BAD_REQUEST);
    }
}

#[tokio::test]
async fn the_list_has_the_contracts_shape() {
    let st = setup("shape").await;
    call(&st, "PUT", BOT, limit(json!(1000), json!(5000), json!(null)), false).await;
    seat_money::reserve(&st.db.connect().unwrap(), "user-a", "bot-1", "x", "pay", 700).unwrap().unwrap();
    let (status, body) = call(&st, "GET", "/office/seat-caps", json!(null), false).await;
    assert_eq!(status, StatusCode::OK);
    let mut cap = body["caps"][0].clone();
    assert!(cap["updatedAt"].as_str().is_some_and(|t| !t.is_empty()));
    cap.as_object_mut().unwrap().remove("updatedAt");
    assert_eq!(
        cap,
        json!({ "botId": "bot-1", "mode": "limit", "perItemCents": 1000, "perDayCents": 5000, "spentTodayCents": 700, "seatId": "s1", "org": "org_1", "version": 1 })
    );
    assert_eq!(body["moneyTools"], json!([]));
}

/// What the clients read back: the bare cap, a number for every `limit`, and nothing after a removal.
#[tokio::test]
async fn a_limit_with_no_item_amount_reads_as_zero_and_a_removed_cap_starts_over_from_null() {
    let st = setup("client").await;
    let (status, cap) = call(&st, "PUT", BOT, limit(json!(null), json!(null), json!(null)), false).await;
    assert_eq!((status, cap["botId"].as_str(), cap["mode"].as_str(), cap["perItemCents"].as_i64()), (StatusCode::OK, Some("bot-1"), Some("limit"), Some(0)), "{cap}");
    assert_eq!(call(&st, "GET", "/office/seat-caps", json!(null), false).await.1["caps"], json!([cap]), "the same shape as a row of the list");
    assert!(seat_money::reserve(&st.db.connect().unwrap(), "user-a", "bot-1", "x", "pay", 1).unwrap().is_none(), "no amount is never unlimited");
    assert_eq!(effective_of(&st.db, "bot-1").unwrap().rule, Some(Rule::Limit { item: 0, day: None }));
    // A NULL stored some other way reads as 0 too.
    st.db.connect().unwrap().execute("UPDATE bot_seat_caps SET per_item_cents = NULL WHERE bot_id = 'bot-1'", []).unwrap();
    assert_eq!(call(&st, "GET", "/office/seat-caps", json!(null), false).await.1["caps"][0]["perItemCents"], json!(0));
    // Sending back the 0 that was read changes nothing, so it needs no person; a cent more does.
    assert_eq!(call(&st, "PUT", BOT, limit(json!(0), json!(null), json!(1)), false).await.0, StatusCode::OK);
    assert_eq!(call(&st, "PUT", BOT, limit(json!(1), json!(null), json!(2)), false).await.0, StatusCode::FORBIDDEN);

    let (status, gone) = call(&st, "PUT", BOT, json!({ "mode": "none", "perItemCents": null, "perDayCents": null, "seatId": null, "org": "personal", "version": 2 }), true).await;
    assert_eq!((status, gone["botId"].as_str(), gone["mode"].as_str()), (StatusCode::OK, Some("bot-1"), Some("none")));
    assert_eq!(call(&st, "GET", "/office/seat-caps", json!(null), false).await.1["caps"], json!([]));
    assert_eq!(call(&st, "PUT", BOT, ask(json!(null)), false).await.0, StatusCode::OK);
}

#[tokio::test]
async fn a_cap_nobody_can_read_asks() {
    let st = setup("unreadable").await;
    cap_row(&st, "bot-1", "limit", Some(5), None);
    let conn = st.db.connect().unwrap();
    for broken in ["per_item_cents = 'lots'", "per_item_cents = -1", "per_item_cents = 5, per_day_cents = 'x'", "per_day_cents = NULL, mode = 'free'"] {
        conn.execute(&format!("UPDATE bot_seat_caps SET {broken} WHERE bot_id = 'bot-1'"), []).unwrap();
        assert_eq!(effective(&conn, "bot-1").unwrap().rule, Some(Rule::Ask), "{broken}");
    }
    conn.execute("DROP TABLE bot_seat_caps", []).unwrap();
    assert_eq!(effective(&conn, "bot-1").unwrap().rule, Some(Rule::Ask));
}

#[tokio::test]
async fn a_capped_bots_sends_ask_and_its_own_setting_still_reads_as_saved() {
    use crate::autonomy::{envelope_of, evaluate, own_envelope_of, Action, Verdict};
    let st = setup("sends").await;
    let act = |bot: &'static str, action: &'static str| Action { owner: "user-a", bot_id: bot, channel: "sms", persons: vec!["+1".into()], action, amount_cents: 0 };
    let before = evaluate(&st.db, &act("bot-1", "message"), false).unwrap().verdict;
    assert_eq!(before, Verdict::Send { tell: true });
    for (mode, item) in [("ask", None), ("limit", Some(100_000))] {
        cap_row(&st, "bot-1", mode, item, None);
        assert!(matches!(evaluate(&st.db, &act("bot-1", "message"), false).unwrap().verdict, Verdict::Hold { .. }), "{mode}");
        assert!(matches!(evaluate(&st.db, &act("bot-1", "payment"), false).unwrap().verdict, Verdict::Hold { .. }), "{mode}");
        assert_eq!((envelope_of(&st.db, "bot-1").as_str(), own_envelope_of(&st.db, "bot-1").as_str()), ("act_after_approval", "act_within_scope"));
    }
    // A bot's own tighter setting wins over the cap.
    st.db.connect().unwrap().execute(r#"UPDATE agents SET config = '{"envelope":"read_only"}' WHERE id = 'bot-1'"#, []).unwrap();
    assert!(matches!(evaluate(&st.db, &act("bot-1", "message"), false).unwrap().verdict, Verdict::Block { .. }));
    assert_eq!(envelope_of(&st.db, "bot-1"), "read_only");
    // The other bot is as it was.
    assert_eq!(evaluate(&st.db, &act("bot-2", "message"), false).unwrap().verdict, before);
}

fn rule(permission: &str, action: &str, pattern: &str) -> Value {
    json!({ "permission": permission, "action": action, "pattern": pattern })
}

/// The runtime's answer for one call: the last rule that matches.
fn answer(rules: &[Value], permission: &str, pattern: &str) -> String {
    let hit = |glob: &Value, text: &str| covers(glob.as_str().unwrap().as_bytes(), text.as_bytes());
    rules.iter().rev().find(|r| hit(&r["permission"], permission) && hit(&r["pattern"], pattern)).map_or("default".into(), |r| r["action"].as_str().unwrap().into())
}

#[test]
fn a_caps_rules_only_tighten_and_come_off_whole() {
    for base in [
        vec![],
        vec![rule("bash", "deny", "rm *")],
        vec![rule("*", "deny", "*"), rule("read", "allow", "*"), rule("bash", "allow", "ls *")],
        vec![rule("channel_post", "deny", "*"), rule("channel_*", "allow", "*")],
        vec![rule("channel_secret", "deny", "*"), rule("channel_post", "allow", "*")],
        vec![rule("bash", "ask", "*"), rule("write", "deny", "*")],
    ] {
        let capped = with_cap(&base);
        assert_eq!(with_cap(&capped), capped, "twice is once");
        assert_eq!(without_cap(&capped), base, "and it comes off whole");
        for (tool, pattern) in [("bash", "rm x"), ("bash", "ls x"), ("bash", "make"), ("write", "a"), ("channel_post", "a"), ("channel_secret", "a"), ("read", "a"), ("task", "a")] {
            let (was, is) = (answer(&base, tool, pattern), answer(&capped, tool, pattern));
            let want = match (was.as_str(), tool) {
                ("deny", _) => "deny",
                (w, "read") => w,
                _ => "ask",
            };
            assert_eq!(is, want, "{base:?} {tool} {pattern}");
        }
    }
    // Rules written after the cap's stay when it comes off.
    let mut later = with_cap(&[rule("read", "allow", "*")]);
    later.push(rule("webfetch", "deny", "*"));
    let off = without_cap(&later);
    assert_eq!((answer(&off, "webfetch", "a").as_str(), answer(&off, "bash", "a").as_str()), ("deny", "default"));
}

/// A stand-in for the gizzi runtime over HTTP: one rule list and mode per session, and what was
/// asked of it, in order.
#[derive(Default)]
struct Engine {
    permission: Vec<Value>,
    mode: String,
    refuse: bool,
    calls: Vec<String>,
}

type Shared = Arc<Mutex<Engine>>;

async fn engine() -> Shared {
    use axum::routing::{get, post};
    let shared: Shared = Arc::new(Mutex::new(Engine { mode: "default".into(), ..Default::default() }));
    let app = Router::new()
        .route(
            "/v1/session/:id",
            get(|State(e): State<Shared>, Path(id): Path<String>| async move {
                // `child…` is a sub-agent of `room`.
                let parent = id.starts_with("child").then_some("room");
                Json(json!({ "id": id, "parentID": parent, "permission": e.lock().unwrap().permission }))
            })
            .patch(|State(e): State<Shared>, Path(id): Path<String>, Json(b): Json<Value>| async move {
                let mut e = e.lock().unwrap();
                if e.refuse {
                    return (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({})));
                }
                e.permission = b["permission"].as_array().cloned().unwrap_or_default();
                e.calls.push("rules".into());
                (StatusCode::OK, Json(json!({ "id": id })))
            }),
        )
        .route(
            "/permission/mode/:id",
            get(|State(e): State<Shared>| async move { Json(json!({ "mode": e.lock().unwrap().mode })) }).put(|State(e): State<Shared>, Json(b): Json<Value>| async move {
                e.lock().unwrap().mode = b["mode"].as_str().unwrap().into();
                Json(json!({}))
            }),
        )
        .route(
            "/v1/session/:id/message",
            post(|State(e): State<Shared>, Path(id): Path<String>| async move {
                e.lock().unwrap().calls.push("turn".into());
                Json(json!({ "info": { "id": "m1", "sessionID": id, "role": "assistant" }, "parts": [{ "id": "p1", "type": "text", "text": "ok" }] }))
            }),
        )
        .with_state(shared.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    std::env::set_var("TERMINAL_SERVER_URL", format!("http://{}", listener.local_addr().unwrap()));
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    shared
}

async fn say(st: &Arc<AppState>, session: &str) -> (StatusCode, Value) {
    let req = Request::builder()
        .method("POST")
        .uri(format!("/agent-sessions/{session}/messages"))
        .header("content-type", "application/json")
        .body(Body::from(json!({ "text": "hello", "metadata": { "model": { "providerID": "p", "modelID": "m" } } }).to_string()))
        .unwrap();
    let res = crate::agent_session_routes::agent_session_router().with_state(st.clone()).oneshot(req).await.unwrap();
    let status = res.status();
    let bytes = axum::body::to_bytes(res.into_body(), usize::MAX).await.unwrap();
    (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
}

fn room(st: &Arc<AppState>) {
    st.db.set_session_metadata("room", &json!({ "isBot": true, "isGroupChat": true, "groupId": "g1", "agentId": "bot-2", "botIds": ["bot-2", "bot-1"] })).unwrap();
}

/// The room's own bot is not capped, but the member that asked for the new bot may be.
#[tokio::test]
async fn a_bot_added_from_a_room_with_a_capped_member_is_added_by_nobody_known() {
    let st = setup("room-add").await;
    room(&st);
    assert_eq!(adder_in_session(&st.db, "room", "bot-2"), AddedBy::Bot("bot-2".into()));
    cap_row(&st, "bot-1", "ask", None, None);
    assert_eq!(adder_in_session(&st.db, "room", "bot-2"), AddedBy::Unknown);
    // Its own chat is not the room: another bot's cap means nothing there.
    st.db.set_session_metadata("own", &json!({ "isBot": true, "agentId": "bot-2" })).unwrap();
    assert_eq!(adder_in_session(&st.db, "own", "bot-2"), AddedBy::Bot("bot-2".into()));
}

#[tokio::test]
async fn a_room_with_a_capped_bot_is_restricted_before_its_turn() {
    let _guard = crate::test_helpers::terminal_url_env_lock();
    let engine = engine().await;
    let st = setup("room").await;
    room(&st);
    // Nobody is capped: the turn runs and the session is left alone.
    assert_eq!(say(&st, "room").await.0, StatusCode::OK);
    assert_eq!(engine.lock().unwrap().calls, ["turn"]);

    // One member (not the room's first bot) is capped.
    cap_row(&st, "bot-1", "ask", None, None);
    {
        let mut e = engine.lock().unwrap();
        e.calls.clear();
        e.mode = "bypassPermissions".into();
        e.permission = vec![rule("bash", "deny", "rm *")];
    }
    assert_eq!(say(&st, "room").await.0, StatusCode::OK);
    {
        let e = engine.lock().unwrap();
        assert_eq!(e.calls, ["rules", "turn"], "restricted first");
        assert_eq!(e.mode, "default", "a mode that skips asks is not kept");
        assert_eq!((answer(&e.permission, "bash", "make").as_str(), answer(&e.permission, "bash", "rm x").as_str()), ("ask", "deny"));
        assert!(e.permission.iter().filter(|r| r["action"] == "ask").all(|r| r["source"] == "session"), "auto mode honours only tagged asks");
    }
    // The next turn finds it in place.
    assert_eq!(say(&st, "room").await.0, StatusCode::OK);
    assert_eq!(engine.lock().unwrap().calls, ["rules", "turn", "turn"]);

    // Lifted: the next turn gives the session its own rules back.
    cap_row(&st, "bot-1", "none", None, None);
    assert_eq!(say(&st, "room").await.0, StatusCode::OK);
    assert_eq!(engine.lock().unwrap().permission, [rule("bash", "deny", "rm *")]);

    // The runtime won't take the rules: no turn.
    cap_row(&st, "bot-1", "ask", None, None);
    {
        let mut e = engine.lock().unwrap();
        e.calls.clear();
        e.refuse = true;
    }
    let (status, body) = say(&st, "room").await;
    assert_eq!((status, body["error"]["code"].as_str()), (StatusCode::CONFLICT, Some("seat_cap_not_applied")));
    assert!(engine.lock().unwrap().calls.is_empty());
}

#[tokio::test]
async fn an_uncapped_bot_works_exactly_as_before() {
    let _guard = crate::test_helpers::terminal_url_env_lock();
    // Nothing may be asked of a runtime.
    std::env::set_var("TERMINAL_SERVER_URL", "http://127.0.0.1:9");
    let st = setup("uncapped").await;
    cap_row(&st, "bot-2", "ask", None, None);
    st.db.set_session_metadata("s1", &json!({ "isBot": true, "agentId": "bot-1" })).unwrap();
    assert_eq!(hold_turn(&st.db, "s1", "s1", Some("bot-1")).await, Ok(()));
    assert_eq!(crate::thread_routes::session_rules(&st.db, "bot-1", "user", false), None);
    assert_eq!(crate::autonomy::envelope_of(&st.db, "bot-1"), "act_within_scope");
    let tainted = crate::thread_routes::session_rules(&st.db, "bot-1", "user", true).unwrap();
    assert!(tainted.as_array().unwrap().iter().all(|r| r.get("source").is_none()), "{tainted}");
    let body = json!({ "method": "tools/call", "params": { "name": "execute_action", "arguments": { "actionId": "gmail.send_email" }, "_meta": { "allternit/session": "s1" } } });
    assert!(matches!(connector_gate(&st.db, "user-a", &body).await, Gate::Open(_)));
    // The capped one: its thread starts with asks, and its turn is refused with no runtime to hold it.
    let rules = crate::thread_routes::session_rules(&st.db, "bot-2", "user", false).unwrap();
    assert_eq!(answer(rules.as_array().unwrap(), "bash", "ls"), "ask");
    assert!(hold_turn(&st.db, "s2", "s2", Some("bot-2")).await.is_err());
}

#[tokio::test]
async fn setting_and_lifting_a_cap_reaches_the_bots_live_thread() {
    let _guard = crate::test_helpers::terminal_url_env_lock();
    let engine = engine().await;
    let st = setup("live").await;
    st.db
        .connect()
        .unwrap()
        .execute(
            "INSERT INTO bot_threads (id, user_id, bot_id, title, status, current_session_id, last_activity_at, created_at, updated_at) VALUES ('th-1','user-a','bot-1','Hi','working','s-live','t','t','t')",
            [],
        )
        .unwrap();
    cap_row(&st, "bot-1", "ask", None, None);
    refresh_sessions(&st.db, "bot-1").await;
    assert_eq!(answer(&engine.lock().unwrap().permission, "write", "a"), "ask");
    cap_row(&st, "bot-1", "none", None, None);
    refresh_sessions(&st.db, "bot-1").await;
    assert!(engine.lock().unwrap().permission.is_empty());
}

#[tokio::test]
async fn a_capped_bots_catalog_write_runs_once_per_approval() {
    let _guard = crate::test_helpers::terminal_url_env_lock();
    let _engine = engine().await;
    let st = setup("catalog").await;
    room(&st);
    cap_row(&st, "bot-1", "limit", Some(100_000), None);
    let request = |session: &str, name: &str, args: Value| json!({ "id": 1, "method": "tools/call", "params": { "name": name, "arguments": args, "_meta": { "allternit/session": session } } });
    let link = json!({ "actionId": "square.create_payment_link", "input": { "amount_cents": 100, "currency": "USD" } });
    // Asked by a sub-agent of the room, too.
    let mut approval = String::new();
    for session in ["room", "child-1"] {
        let Gate::Refused(answer) = connector_gate(&st.db, "user-a", &request(session, "execute_action", link.clone())).await else { panic!("a write must ask") };
        let said: Value = serde_json::from_str(answer["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!((said["error"].as_str(), answer["result"]["isError"].as_bool()), (Some("owner_approval_required"), Some(true)));
        let id = said["approval_id"].as_str().unwrap().to_string();
        assert!(approval.is_empty() || approval == id, "the same call is one ask");
        approval = id;
    }
    // Reads, and a tool with its own ask, pass; mail in another bot's name does not.
    for (name, args) in [("read_action", link.clone()), ("search_actions", json!({})), ("meetings__get_recap", json!({})), ("allternit_mail.send", json!({ "agent_id": "bot-1" }))] {
        assert!(matches!(connector_gate(&st.db, "user-a", &request("room", name, args)).await, Gate::Open(_)), "{name}");
    }
    for (name, args) in [("allternit_mail.send", json!({ "agent_id": "bot-2" })), ("meetings__join_meeting", json!({}))] {
        assert!(matches!(connector_gate(&st.db, "user-a", &request("room", name, args)).await, Gate::Refused(_)), "{name}");
    }

    // The decide route's write.
    st.db.connect().unwrap().execute("UPDATE cowork_approvals SET dismissed = 1, decision = 'approved' WHERE id = ?1", params![approval]).unwrap();
    let mut other = link.clone();
    other["input"]["amount_cents"] = json!(101);
    assert!(matches!(connector_gate(&st.db, "user-a", &request("room", "execute_action", other)).await, Gate::Refused(_)), "a yes is for one exact call");
    let Gate::Open(held) = connector_gate(&st.db, "user-a", &request("room", "execute_action", link.clone())).await else { panic!("approved") };
    assert_eq!(held.approvals, [approval.clone()]);
    assert!(matches!(connector_gate(&st.db, "user-a", &request("room", "execute_action", link.clone())).await, Gate::Refused(_)), "one call at a time");
    // It never ran, so the yes is still good; then it may have run, so the yes is used up.
    held.settle(&st.db, seat_money::Outcome::Failed).await;
    let Gate::Open(held) = connector_gate(&st.db, "user-a", &request("room", "execute_action", link.clone())).await else { panic!("given back") };
    held.settle(&st.db, seat_money::Outcome::Unknown).await;
    assert!(matches!(connector_gate(&st.db, "user-a", &request("room", "execute_action", link)).await, Gate::Refused(_)));
}

#[test]
fn only_a_call_that_never_ran_counts_as_failed() {
    use seat_money::Outcome;
    assert_eq!(outcome_of(Some(&json!({ "result": { "content": [] } }))), Outcome::Done);
    assert_eq!(outcome_of(Some(&json!({ "error": { "code": -32602 } }))), Outcome::Failed);
    assert_eq!(outcome_of(Some(&json!({ "result": { "isError": true } }))), Outcome::Unknown);
    assert_eq!(outcome_of(None), Outcome::Unknown);
}
