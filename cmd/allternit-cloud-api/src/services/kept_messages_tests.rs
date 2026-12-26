//! Real Postgres (schema per test) with migrations 096 and 208. Only the
//! network is a stand-in: [`FakeEdge`] plays the computers and Clerk.

use super::*;
use crate::routes::test_support::{seed_runtime_device, test_pool};
use std::collections::VecDeque;

/// Plays the computers (answers in order, then "delivered") and Clerk.
#[derive(Default)]
pub(crate) struct FakeEdge {
    pub answers: Mutex<VecDeque<RelayResult>>,
    /// `(runtime id, path, body)` of every request.
    pub seen: Mutex<Vec<(String, String, Value)>>,
    /// Person → organizations. Someone missing here = Clerk could not answer.
    pub orgs: Mutex<HashMap<String, Vec<String>>>,
}

impl FakeEdge {
    pub fn new(people: &[(&str, &[&str])]) -> Self {
        let orgs = people.iter().map(|(p, o)| (p.to_string(), o.iter().map(|x| x.to_string()).collect())).collect();
        Self { orgs: Mutex::new(orgs), ..Default::default() }
    }
    pub fn answer(&self, r: RelayResult) {
        self.answers.lock().unwrap().push_back(r);
    }
    pub fn requests(&self) -> Vec<(String, String, Value)> {
        self.seen.lock().unwrap().clone()
    }
}

#[async_trait]
impl Edge for FakeEdge {
    async fn post(&self, _owner: &str, runtime_id: &str, path: &str, body: &Value, _wake: bool) -> RelayResult {
        self.seen.lock().unwrap().push((runtime_id.into(), path.into(), body.clone()));
        self.answers.lock().unwrap().pop_front().unwrap_or_else(|| ok(json!({ "hopId": "hop_1", "state": "delivered", "tier": "push" })))
    }
    async fn orgs(&self, user_id: &str) -> Option<Vec<String>> {
        self.orgs.lock().unwrap().get(user_id).cloned()
    }
}

pub(crate) fn ok(body: Value) -> RelayResult {
    RelayResult::Answer { status: 200, body }
}

/// Eoj's Mac `rt_mac` and Sam's `rt_studio` (session `sam/api-codex`), both on `batch_v1`.
pub(crate) async fn world() -> PgPool {
    let db = test_pool().await;
    sqlx::raw_sql("ALTER TABLE runtime_devices ADD COLUMN last_heartbeat_at timestamptz").execute(&db).await.unwrap();
    for sql in [include_str!("../../migrations_pg/096_team_sessions.sql"), include_str!("../../migrations_pg/208_agent_messages.sql")] {
        sqlx::raw_sql(&sql.replace("public.", "")).execute(&db).await.unwrap();
    }
    for (rt, user, address, session) in [("rt_mac", "eoj", "eoj/web-claude", "ses_e"), ("rt_studio", "sam", "sam/api-codex", "ses_s")] {
        seed_runtime_device(&db, rt, user).await;
        sqlx::query("UPDATE runtime_devices SET delivery_features = '{batch_v1}' WHERE id = $1").bind(rt).execute(&db).await.unwrap();
        report(&db, rt, user, &[(address, session)]).await;
    }
    db
}

/// What a heartbeat's session list leaves behind.
pub(crate) async fn report(db: &PgPool, runtime_id: &str, user: &str, sessions: &[(&str, &str)]) {
    let list: Vec<Value> = sessions.iter().map(|(a, s)| json!({ "address": a, "harness": a.rsplit('-').next().unwrap(), "sessionId": s })).collect();
    crate::routes::team::store_sessions(db, user, runtime_id, &json!({ "sessions": list })).await.unwrap();
}

pub(crate) fn cipher() -> CredentialCipher {
    CredentialCipher::new("test key material")
}

fn to_sam(text: &str) -> NewMessage {
    NewMessage {
        sender: "eoj".into(),
        display: "Eoj".into(),
        owner: "sam".into(),
        runtime_id: "rt_studio".into(),
        address: "sam/api-codex".into(),
        session_id: "ses_s".into(),
        text: text.into(),
        ..Default::default()
    }
}

fn friends() -> FakeEdge {
    FakeEdge::new(&[("eoj", &["org_1"][..]), ("sam", &["org_1"][..])])
}

async fn put(db: &PgPool, edge: &FakeEdge, m: &NewMessage) -> Value {
    send(db, Some(&cipher()), edge, m).await.unwrap()
}

/// Keep `n` messages while Sam's computer is off, then forget the requests.
async fn keep(db: &PgPool, edge: &FakeEdge, n: usize) -> Vec<String> {
    edge.answer(RelayResult::NotSent);
    let mut ids = Vec::new();
    for i in 0..n {
        let v = put(db, edge, &to_sam(&format!("m{i}"))).await;
        assert_eq!((v["state"].as_str(), v["kept"].as_bool()), (Some("queued"), Some(true)), "{v}");
        ids.push(v["messageId"].as_str().unwrap().to_string());
    }
    edge.seen.lock().unwrap().clear();
    ids
}

async fn drain(db: &PgPool, edge: &FakeEdge) {
    drain_runtime(db, Some(&cipher()), edge, "sam", "rt_studio").await.unwrap();
}

/// Let the retry waits and the claims run out.
async fn later(db: &PgPool) {
    sqlx::raw_sql("UPDATE team_messages SET next_attempt_at = now() - interval '1 second', claimed_until = now() - interval '1 second' WHERE pending").execute(db).await.unwrap();
}

async fn state_of(db: &PgPool, id: &str) -> (String, String, Option<String>) {
    sqlx::query_as("SELECT state, stage, code FROM team_messages WHERE id = $1").bind(id).fetch_one(db).await.unwrap()
}

async fn bodies_left(db: &PgPool) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM team_messages WHERE body_cipher IS NOT NULL").fetch_one(db).await.unwrap()
}

fn texts(body: &Value) -> Vec<&str> {
    body["items"].as_array().unwrap().iter().map(|i| i["text"].as_str().unwrap()).collect()
}

#[tokio::test]
async fn an_offline_computer_gets_its_messages_in_order_when_it_is_back() {
    let (db, edge) = (world().await, friends());
    let ids = keep(&db, &edge, 3).await;
    let stored: String = sqlx::query_scalar("SELECT body_cipher FROM team_messages WHERE id = $1").bind(&ids[0]).fetch_one(&db).await.unwrap();
    assert!(stored.starts_with("v1:"), "the text is sealed at rest");

    drain(&db, &edge).await;
    let seen = edge.requests();
    assert_eq!(seen.len(), 1, "one batch is one hop");
    assert_eq!(seen[0].1, BATCH_PATH);
    assert_eq!(texts(&seen[0].2), ["m0", "m1", "m2"]);
    assert_eq!(seen[0].2["items"][0]["id"], ids[0].as_str());
    assert_eq!(seen[0].2["items"][0]["trust"], "team");
    for id in &ids {
        assert_eq!(state_of(&db, id).await.0, "delivered");
    }
    assert_eq!(bodies_left(&db).await, 0, "the text is wiped once delivered");
    drain(&db, &edge).await;
    assert_eq!(edge.requests().len(), 1, "nothing is sent twice");
}

#[tokio::test]
async fn a_timeout_is_retried_with_the_same_id_and_target_and_cannot_be_cancelled() {
    let (db, edge) = (world().await, friends());
    edge.answer(RelayResult::Unknown);
    let v = put(&db, &edge, &to_sam("once")).await;
    let id = v["messageId"].as_str().unwrap().to_string();
    assert_eq!((v["note"].as_str(), v["stage"].as_str()), (Some(NOTE_UNCONFIRMED), Some("cloud")));
    assert!(matches!(cancel(&db, "eoj", &id).await, Err(ApiError::Conflict(_))), "it may already be there");
    drain(&db, &edge).await;
    assert_eq!(edge.requests().len(), 1, "not before the retry wait is over");

    // The session moved to a new address: the retry must not follow it, the computer dedupes on (target, id).
    report(&db, "rt_studio", "sam", &[("sam/other-codex", "ses_s")]).await;
    later(&db).await;
    drain(&db, &edge).await;
    assert_eq!(edge.requests().len(), 1);

    report(&db, "rt_studio", "sam", &[("sam/api-codex", "ses_s")]).await;
    edge.answer(RelayResult::NotSent);
    drain(&db, &edge).await;
    drain(&db, &edge).await;
    let seen = edge.requests();
    assert_eq!(seen.len(), 3);
    for (_, _, body) in &seen {
        assert_eq!((body["idempotencyKey"].as_str(), body["target"].as_str()), (Some(id.as_str()), Some("sam/api-codex")));
    }
    assert_eq!(state_of(&db, &id).await.0, "delivered");
}

#[tokio::test]
async fn a_send_cut_off_mid_way_counts_as_maybe_delivered() {
    let (db, edge) = (world().await, friends());
    let ids = keep(&db, &edge, 1).await;
    // The cloud process died after claiming it.
    claim_next(&db, "sam", "rt_studio", true).await.unwrap().unwrap();
    later(&db).await;
    edge.answer(RelayResult::NotSent);
    drain(&db, &edge).await;
    assert!(matches!(cancel(&db, "eoj", &ids[0]).await, Err(ApiError::Conflict(_))));
}

#[tokio::test]
async fn a_stored_hop_is_asked_about_once_more_before_the_text_goes() {
    let (db, edge) = (world().await, friends());
    edge.answer(RelayResult::Unknown);
    let id = put(&db, &edge, &to_sam("crash")).await["messageId"].as_str().unwrap().to_string();
    for left in [1, 0] {
        later(&db).await;
        edge.answer(ok(json!({ "hopId": "h", "state": "stored", "tier": "pull", "replayed": true })));
        drain(&db, &edge).await;
        assert_eq!(bodies_left(&db).await, left);
        assert_eq!(state_of(&db, &id).await.1, "computer");
    }
}

#[tokio::test]
async fn a_new_message_waits_behind_older_ones() {
    let (db, edge) = (world().await, friends());
    keep(&db, &edge, 1).await;
    let v = put(&db, &edge, &to_sam("second")).await;
    assert_eq!(v["kept"], true);
    assert!(edge.requests().is_empty(), "it did not overtake");
    drain(&db, &edge).await;
    assert_eq!(texts(&edge.requests()[0].2), ["m0", "second"]);
}

#[tokio::test]
async fn over_the_address_cap_the_send_fails_and_nothing_old_is_dropped() {
    let (db, edge) = (world().await, friends());
    keep(&db, &edge, KEPT_PER_SENDER_ADDRESS as usize).await;
    let v = put(&db, &edge, &to_sam("51st")).await;
    assert_eq!((v["state"].as_str(), v["code"].as_str()), (Some("failed"), Some("over_cap_address")));
    let waiting: i64 = sqlx::query_scalar("SELECT count(*) FROM team_messages WHERE pending").fetch_one(&db).await.unwrap();
    assert_eq!(waiting, KEPT_PER_SENDER_ADDRESS);

    sqlx::query("UPDATE team_messages SET address = 'sam/x' || (seq % 10), body_bytes = 200000").execute(&db).await.unwrap();
    edge.answer(RelayResult::NotSent);
    assert_eq!(put(&db, &edge, &to_sam("over 5 MB")).await["code"], "over_cap_sender");
    sqlx::query("UPDATE team_messages SET sender_user_id = 'ana', body_bytes = 250000").execute(&db).await.unwrap();
    edge.answer(RelayResult::NotSent);
    assert_eq!(put(&db, &edge, &to_sam("over 10 MB")).await["code"], "over_cap_computer");
}

#[tokio::test]
async fn what_the_computer_or_the_relay_refuses_is_not_kept() {
    let (db, edge) = (world().await, friends());
    let say = |state: &str| json!({ "state": state, "tier": "pull", "hopId": "h" });
    for (answer, state, code) in [
        (RelayResult::Denied, "failed", Some("not_permitted")),
        (RelayResult::Unavailable, "failed", Some("not_kept")),
        (ok(json!({ "state": "refused", "code": "session_not_here" })), "failed", Some("session_ended")),
        (ok(json!({ "state": "refused", "note": LEGACY_NOT_HERE })), "failed", Some("session_ended")),
        (ok(say("held")), "held", None),
        (ok(say("refused")), "refused", None),
        (RelayResult::Answer { status: 400, body: json!({ "error": "bad" }) }, "failed", None),
    ] {
        edge.answer(answer);
        let v = put(&db, &edge, &to_sam("x")).await;
        assert_eq!((v["state"].as_str(), v["code"].as_str(), v["kept"].as_bool()), (Some(state), code, Some(false)), "{v}");
    }
    assert_eq!(bodies_left(&db).await, 0);

    edge.answer(RelayResult::NotSent);
    let v = send(&db, None, &edge, &to_sam("no cipher")).await.unwrap();
    assert_eq!((v["state"].as_str(), v["code"].as_str()), (Some("failed"), Some("not_kept")));
}

#[tokio::test]
async fn a_busy_computer_delays_a_message_and_never_ends_it() {
    let (db, edge) = (world().await, friends());
    let busy = || RelayResult::Answer { status: 429, body: json!({ "error": "Held: this pair is at its message limit." }) };
    edge.answer(busy());
    let v = put(&db, &edge, &to_sam("wait")).await;
    assert_eq!((v["state"].as_str(), v["kept"].as_bool(), v["note"].as_str()), (Some("queued"), Some(true), Some(NOTE_BUSY)), "{v}");
    drain(&db, &edge).await;
    assert_eq!(edge.requests().len(), 1, "not before the retry wait is over");
    later(&db).await;
    edge.answer(busy());
    drain(&db, &edge).await;
    assert_eq!(bodies_left(&db).await, 1, "still kept after a second 429");
    later(&db).await;
    drain(&db, &edge).await;
    assert_eq!(state_of(&db, v["messageId"].as_str().unwrap()).await.0, "delivered");

    // The older `message` route has recorded it as held by then: that is final.
    store_features(&db, "rt_studio", &json!({})).await.unwrap();
    edge.answer(busy());
    assert_eq!(put(&db, &edge, &to_sam("old")).await["state"], "held");
}

fn broken(status: u16) -> RelayResult {
    RelayResult::Answer { status, body: json!({ "error": "database is locked" }) }
}

/// Seconds until the next try, rounded to a minute.
async fn wait_of(db: &PgPool, id: &str) -> i64 {
    let secs: f64 = sqlx::query_scalar("SELECT extract(epoch FROM next_attempt_at - now())::float8 FROM team_messages WHERE id = $1").bind(id).fetch_one(db).await.unwrap();
    (secs / 60.0).round() as i64
}

#[tokio::test]
async fn a_5xx_keeps_the_message_and_retries_it_with_the_same_key_ever_later() {
    // Both routes: `deliver-batch`, and the older `message`, whose computer dedupes on the key alone.
    for features in [json!({ "features": ["batch_v1"] }), json!({})] {
        let (db, edge) = (world().await, friends());
        store_features(&db, "rt_studio", &features).await.unwrap();
        edge.answer(broken(502));
        let v = put(&db, &edge, &to_sam("keep me")).await;
        assert_eq!((v["state"].as_str(), v["kept"].as_bool(), v["note"].as_str()), (Some("queued"), Some(true), Some(NOTE_UNCONFIRMED)), "{v}");
        let id = v["messageId"].as_str().unwrap().to_string();
        assert!(matches!(cancel(&db, "eoj", &id).await, Err(ApiError::Conflict(_))), "the error may have come after it landed");
        drain(&db, &edge).await;
        assert_eq!(edge.requests().len(), 1, "not before the wait is over");
        assert_eq!(wait_of(&db, &id).await, 1);
        for (status, wait) in [(500, 2), (503, 4), (502, 8), (504, 16), (502, 32), (502, 60), (502, 60)] {
            later(&db).await;
            sqlx::query("DELETE FROM agent_delivery_log").execute(&db).await.unwrap();
            edge.answer(broken(status));
            drain(&db, &edge).await;
            assert_eq!((state_of(&db, &id).await.0.as_str(), wait_of(&db, &id).await), ("queued", wait));
            assert_eq!(bodies_left(&db).await, 1);
        }
        later(&db).await;
        drain(&db, &edge).await;
        assert_eq!((state_of(&db, &id).await.0.as_str(), bodies_left(&db).await), ("delivered", 0));
        let seen = edge.requests();
        assert_eq!(seen.len(), 9);
        assert!(seen.iter().all(|(_, path, body)| *path == seen[0].1 && body["idempotencyKey"] == id.as_str() && body["target"] == "sam/api-codex"), "one key, one target, one route: {seen:?}");
    }
}

#[tokio::test]
async fn a_5xx_ends_only_when_the_seven_days_do() {
    let (db, edge) = (world().await, friends());
    edge.answer(broken(502));
    let id = put(&db, &edge, &to_sam("x")).await["messageId"].as_str().unwrap().to_string();
    sweep(&db, Utc::now() + Duration::days(KEPT_TTL_DAYS) - Duration::minutes(5)).await.unwrap();
    assert_eq!(state_of(&db, &id).await.0, "queued");
    sweep(&db, Utc::now() + Duration::days(KEPT_TTL_DAYS) + Duration::minutes(1)).await.unwrap();
    assert_eq!((state_of(&db, &id).await.0.as_str(), bodies_left(&db).await), ("expired", 0));

    // Nothing to retry with.
    edge.answer(broken(502));
    let v = send(&db, None, &edge, &to_sam("no cipher")).await.unwrap();
    assert_eq!((v["state"].as_str(), v["code"].as_str()), (Some("failed"), Some("not_kept")));
}

#[tokio::test]
async fn a_failing_message_does_not_hold_up_the_rest() {
    let (db, edge) = (world().await, friends());
    report(&db, "rt_studio", "sam", &[("sam/api-codex", "ses_s"), ("sam/web-claude", "ses_w")]).await;
    let bad = keep(&db, &edge, 1).await.remove(0);
    let other = NewMessage { address: "sam/web-claude".into(), session_id: "ses_w".into(), ..to_sam("elsewhere") };
    edge.answer(RelayResult::NotSent);
    let other = put(&db, &edge, &other).await["messageId"].as_str().unwrap().to_string();
    edge.answer(broken(502));
    drain(&db, &edge).await;
    assert_eq!((state_of(&db, &bad).await.0.as_str(), state_of(&db, &other).await.0.as_str()), ("queued", "delivered"), "the other address, in the same drain");

    // Behind it at the same address: in order at first, past it once it has failed five times.
    let next = put(&db, &edge, &to_sam("next")).await["messageId"].as_str().unwrap().to_string();
    for _ in 0..4 {
        drain(&db, &edge).await;
        assert_eq!(state_of(&db, &next).await.0, "queued");
        later(&db).await;
        edge.answer(broken(502));
        drain(&db, &edge).await;
    }
    drain(&db, &edge).await;
    assert_eq!((state_of(&db, &bad).await.0.as_str(), state_of(&db, &next).await.0.as_str()), ("queued", "delivered"));
    later(&db).await;
    drain(&db, &edge).await;
    assert_eq!(state_of(&db, &bad).await.0, "delivered", "it still gets its own turns");
}

#[tokio::test]
async fn the_same_key_is_one_message() {
    let (db, edge) = (world().await, friends());
    let m = NewMessage { idempotency_key: Some("k1".into()), ..to_sam("hi") };
    let first = put(&db, &edge, &m).await;
    assert_eq!(put(&db, &edge, &m).await, first);
    assert_eq!(edge.requests().len(), 1);
}

#[tokio::test]
async fn cancel_works_until_a_drain_claims_the_message() {
    let (db, edge) = (world().await, friends());
    let ids = keep(&db, &edge, 2).await;
    assert!(matches!(cancel(&db, "sam", &ids[0]).await, Err(ApiError::NotFound(_))), "only the sender's own");
    assert_eq!(cancel(&db, "eoj", &ids[0]).await.unwrap()["state"], "cancelled");
    let claim = claim_next(&db, "sam", "rt_studio", true).await.unwrap().unwrap();
    assert_eq!(claim.rows.len(), 1, "a cancelled message is not delivered");
    for id in &ids {
        assert!(matches!(cancel(&db, "eoj", id).await, Err(ApiError::Conflict(_))));
    }
    let listed = list(&db, "eoj", Some("cancelled")).await.unwrap();
    assert_eq!(listed["messages"][0]["messageId"], ids[0].as_str());
    assert!(matches!(list(&db, "eoj", Some("nope")).await, Err(ApiError::BadRequest(_))));
}

#[tokio::test]
async fn permission_is_checked_again_at_delivery() {
    let (db, edge) = (world().await, friends());
    let ids = keep(&db, &edge, 1).await;
    edge.orgs.lock().unwrap().remove("eoj");
    drain(&db, &edge).await;
    assert_eq!(state_of(&db, &ids[0]).await.0, "queued", "Clerk gave no answer: wait");
    assert!(edge.requests().is_empty());

    edge.orgs.lock().unwrap().insert("eoj".into(), vec!["org_2".into()]);
    later(&db).await;
    drain(&db, &edge).await;
    assert_eq!(state_of(&db, &ids[0]).await, ("refused".into(), "cloud".into(), Some("not_permitted".into())));
    assert!(edge.requests().is_empty(), "nothing left the cloud");
    assert_eq!(bodies_left(&db).await, 0);
}

#[tokio::test]
async fn a_computer_with_a_new_owner_gets_nothing_from_before() {
    let (db, edge) = (world().await, friends());
    let ids = keep(&db, &edge, 1).await;
    edge.orgs.lock().unwrap().insert("ana".into(), vec!["org_1".into()]);
    drain_runtime(&db, Some(&cipher()), &edge, "ana", "rt_studio").await.unwrap();
    assert_eq!(state_of(&db, &ids[0]).await.0, "refused");
    assert!(edge.requests().is_empty());
}

#[tokio::test]
async fn expired_messages_and_removed_computers_end_the_wait() {
    let (db, edge) = (world().await, friends());
    let ids = keep(&db, &edge, 1).await;
    sweep(&db, Utc::now() + Duration::days(KEPT_TTL_DAYS) + Duration::minutes(1)).await.unwrap();
    assert_eq!(state_of(&db, &ids[0]).await.0, "expired");

    let ids = keep(&db, &edge, 1).await;
    sqlx::query("UPDATE runtime_devices SET revoked_at = now() WHERE id = 'rt_studio'").execute(&db).await.unwrap();
    sweep(&db, Utc::now()).await.unwrap();
    assert_eq!(state_of(&db, &ids[0]).await.0, "failed");
    assert_eq!(bodies_left(&db).await, 0);
}

#[tokio::test]
async fn a_message_follows_its_session_then_its_folder() {
    let (db, edge) = (world().await, friends());
    let ids = keep(&db, &edge, 1).await;
    report(&db, "rt_studio", "sam", &[]).await;
    drain(&db, &edge).await;
    assert!(edge.requests().is_empty(), "no such session yet: it waits");
    report(&db, "rt_studio", "sam", &[("sam/api-codex", "ses_new"), ("sam/api-codex-2", "ses_s")]).await;
    drain(&db, &edge).await;
    assert_eq!(edge.requests()[0].2["target"], "sam/api-codex-2", "the same session, at its new address");
    assert_eq!(state_of(&db, &ids[0]).await.0, "delivered");

    let ids = keep(&db, &edge, 1).await;
    report(&db, "rt_studio", "sam", &[("sam/api-codex", "ses_new")]).await;
    drain(&db, &edge).await;
    let note: String = sqlx::query_scalar("SELECT note FROM team_messages WHERE id = $1").bind(&ids[0]).fetch_one(&db).await.unwrap();
    assert_eq!(note, EARLIER_SESSION);
}

#[tokio::test]
async fn an_older_runtime_gets_one_at_a_time_and_ten_in_ten_minutes() {
    let (db, edge) = (world().await, friends());
    store_features(&db, "rt_studio", &json!({ "sessions": [] })).await.unwrap();
    keep(&db, &edge, 13).await;
    sqlx::query("DELETE FROM agent_delivery_log").execute(&db).await.unwrap();
    drain(&db, &edge).await;
    let seen = edge.requests();
    assert_eq!(seen.len(), LEGACY_DRAIN_RATE as usize);
    assert!(seen.iter().all(|(_, path, body)| path == MESSAGE_PATH && body["from_kind"] == "team" && body["idempotencyKey"].is_string()));
    assert_eq!(seen[0].2["message"], "m0");
    let waiting: i64 = sqlx::query_scalar("SELECT count(*) FROM team_messages WHERE pending").fetch_one(&db).await.unwrap();
    assert_eq!(waiting, 3, "the rest is delayed, not dropped");
}

#[tokio::test]
async fn receipts_only_move_forward_and_only_from_the_right_computer() {
    let (db, edge) = (world().await, friends());
    edge.answer(ok(json!({ "hopId": "h", "state": "pushed", "tier": "push" })));
    let v = put(&db, &edge, &to_sam("x")).await;
    assert_eq!((v["state"].as_str(), v["stage"].as_str()), (Some("queued"), Some("session")), "older apps know no `pushed`");
    let id = v["messageId"].as_str().unwrap();
    let beat = |state: &str| json!({ "messageReceipts": [{ "id": id, "target": "sam/api-codex", "hopId": "h", "state": state, "stage": "session", "at": "2026-12-25T12:00:00Z" }] });
    apply_receipts(&db, "rt_mac", &beat("read")).await.unwrap();
    assert_eq!(state_of(&db, id).await.0, "pushed", "another computer's word does not count");
    for (said, now) in [("delivered", "delivered"), ("failed", "delivered"), ("read", "read"), ("delivered", "read")] {
        apply_receipts(&db, "rt_studio", &beat(said)).await.unwrap();
        assert_eq!(state_of(&db, id).await.0, now, "after {said}");
    }
}

#[tokio::test]
async fn the_sending_session_is_checked_carried_and_never_changes_trust() {
    let (db, edge) = (world().await, friends());
    assert_eq!(own_address(&db, "eoj", "EOJ/web-claude", None).await.unwrap(), Some(("eoj/web-claude".into(), "rt_mac".into())));
    assert_eq!(own_address(&db, "eoj", "sam/api-codex", None).await.unwrap(), None, "a teammate's address is not mine");
    assert_eq!(own_address(&db, "eoj", "eoj/web-claude", Some("rt_studio")).await.unwrap(), None);
    report(&db, "rt_mac", "eoj", &[]).await;
    let from = own_address(&db, "eoj", "eoj/web-claude", None).await.unwrap();
    assert!(from.is_some(), "a closed session is remembered");

    edge.answer(RelayResult::NotSent);
    let m = NewMessage { from, ..to_sam("answer me") };
    let id = put(&db, &edge, &m).await["messageId"].as_str().unwrap().to_string();
    assert_eq!(list(&db, "eoj", None).await.unwrap()["messages"][0]["fromAddress"], "eoj/web-claude");
    drain(&db, &edge).await;
    let item = edge.requests().last().unwrap().2["items"][0].clone();
    assert_eq!((item["author"]["address"].as_str(), item["author"]["userId"].as_str(), item["trust"].as_str()), (Some("eoj/web-claude"), Some("eoj"), Some("team")));
    assert_eq!(state_of(&db, &id).await.0, "delivered");

    // Kept, then the sender's computer is removed: the address is no longer theirs.
    edge.answer(RelayResult::NotSent);
    let id = put(&db, &edge, &m).await["messageId"].as_str().unwrap().to_string();
    sqlx::query("UPDATE runtime_devices SET revoked_at = now() WHERE id = 'rt_mac'").execute(&db).await.unwrap();
    let before = edge.requests().len();
    drain(&db, &edge).await;
    assert_eq!(edge.requests().len(), before);
    assert_eq!(state_of(&db, &id).await.2.as_deref(), Some("not_permitted"));
}
