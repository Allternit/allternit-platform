//! The routes over a real database, engine and driver. The whole app router is put together inside
//! `main`, which a test can't call, so this one merges the routers that share these paths.

use super::approvals::{self, Answer, Applied, Decision, Queued};
use super::driver::RealDriver;
use super::effects_tests::states;
use super::engine::Engine;
use super::outside_tests::{ONE_PHONE, PHONE};
use super::{canon, routes};
use crate::auth::AuthUser;
use crate::phone_app::{self, TestControl};
use crate::phone_messages::{mirror_phone_grants, Grant, GrantSource};
use crate::routine_local_scheduler::{execute, get_routine, GizziDriver, Trigger};
use crate::AppState;
use axum::body::{to_bytes, Body};
use axum::http::Request;
use axum::{Extension, Router};
use chrono::Utc;
use rusqlite::params;
use serde_json::{json, Value};
use std::sync::Arc;
use tower::ServiceExt;

pub(super) const PROOF: &str = "x-allternit-human-proof";

pub(super) struct Bench {
    pub state: Arc<AppState>,
    pub engine: Engine,
    pub app: Router,
    pub dir: Arc<tempfile::TempDir>,
}

pub(super) async fn bench() -> Bench {
    let dir = tempfile::tempdir().unwrap();
    let state = crate::test_helpers::app_state(dir.path()).await;
    started(state, Arc::new(dir))
}

/// This computer's API as it is after a start, over whatever is in the store.
pub(super) fn started(state: Arc<AppState>, dir: Arc<tempfile::TempDir>) -> Bench {
    let engine = Engine::new(state.db.clone(), Arc::new(RealDriver::new(state.clone())));
    // A path that clashes panics here, as it would at boot.
    let routes = crate::automation_routes::automation_router()
        .merge(crate::inbox_routes::inbox_router().layer(Extension(engine.clone())))
        .merge(routes::router(engine.clone()));
    let app = Router::new()
        .nest("/api/v1", routes)
        .layer(axum::middleware::from_fn_with_state(
            state.clone(),
            crate::idempotency::idempotency_middleware,
        ))
        .with_state(state.clone());
    Bench {
        state,
        engine,
        app,
        dir,
    }
}

impl Bench {
    pub async fn call(
        &self,
        user: &str,
        method: &str,
        path: &str,
        body: Value,
        headers: &[(&str, &str)],
    ) -> (u16, Value) {
        let mut request = Request::builder()
            .method(method)
            .uri(format!("/api/v1{path}"))
            .header("content-type", "application/json")
            .header("x-allternit-user-id", user)
            .header("x-allternit-organization-id", "org-1");
        for (name, value) in headers {
            request = request.header(*name, *value);
        }
        let body = if body.is_null() {
            Body::empty()
        } else {
            Body::from(body.to_string())
        };
        let me = AuthUser {
            user_id: user.into(),
            email: None,
            name: None,
            avatar_url: None,
            tenant_id: None,
            organization_id: None,
            organization_role: None,
            organization_slug: None,
        };
        let app = self.app.clone().layer(Extension(me));
        let answer = app.oneshot(request.body(body).unwrap()).await.unwrap();
        let status = answer.status().as_u16();
        let bytes = to_bytes(answer.into_body(), 1 << 20).await.unwrap();
        (
            status,
            serde_json::from_slice(&bytes).unwrap_or(Value::Null),
        )
    }

    pub async fn get(&self, user: &str, path: &str) -> (u16, Value) {
        self.call(user, "GET", path, Value::Null, &[]).await
    }

    pub async fn save(&self, definition: Value) -> String {
        let body = json!({ "definition": definition });
        let (status, saved) = self
            .call("me", "POST", "/automation/flows", body, &[])
            .await;
        assert_eq!(status, 201, "{saved}");
        saved["definition"]["id"].as_str().unwrap().to_string()
    }

    async fn start(&self, id: &str, key: &str) -> (u16, Value) {
        let path = format!("/automation/flows/{id}/run");
        let body = json!({ "source": "hand" });
        self.call("me", "POST", &path, body, &[("idempotency-key", key)])
            .await
    }

    pub fn sql(&self, sql: &str, values: impl rusqlite::Params) {
        self.state
            .db
            .connect()
            .unwrap()
            .execute(sql, values)
            .unwrap();
    }
}

/// A task that starts and then stays where it is.
fn waits(start: Value) -> Value {
    json!({
        "format": 1, "name": "Wait a while", "enabled": true, "runsOn": null, "brain": null,
        "start": start, "inputs": [], "limits": { "maxRunsPerDay": 20, "maxStepsPerRun": 100 },
        "steps": [{ "id": "wait", "kind": "wait", "title": "Wait", "after": [], "forSeconds": 3600 }]
    })
}

fn asks() -> Value {
    waits(json!({ "kind": "ask" }))
}

pub(super) fn code(answer: &Value) -> &str {
    answer["error"]["code"].as_str().unwrap_or_default()
}

#[tokio::test]
async fn another_owner_finds_nothing() {
    let b = bench().await;
    let id = b.save(asks()).await;
    let (_, started) = b.start(&id, "k1").await;
    let run = started["run"]["id"].as_str().unwrap();
    let whole = json!({ "definition": asks() });
    for (method, path, body) in [
        ("GET", format!("/automation/flows/{id}"), Value::Null),
        ("GET", format!("/account-automations/{id}"), Value::Null),
        ("PUT", format!("/automation/flows/{id}"), whole),
        (
            "DELETE",
            format!("/automation/flows/{id}?version=1"),
            Value::Null,
        ),
        ("GET", format!("/automation/flows/{id}/runs"), Value::Null),
        ("GET", format!("/automation/runs/{run}"), Value::Null),
        ("POST", format!("/automation/runs/{run}/stop"), Value::Null),
    ] {
        let (status, answer) = b.call("other", method, &path, body, &[]).await;
        assert_eq!(
            (status, code(&answer)),
            (404, "not_found"),
            "{method} {path}"
        );
    }
    let (_, runs) = b.get("other", "/automation/runs").await;
    assert_eq!(runs["runs"], json!([]));
    let (_, run) = b.get("me", &format!("/automation/runs/{run}")).await;
    assert_eq!(run["run"]["state"], "waiting");
}

#[tokio::test]
async fn a_key_starts_one_run_of_each_task() {
    let b = bench().await;
    let iphone = json!({ "kind": "event", "source": "iphone", "event": "arrived" });
    let (first, second) = (b.save(asks()).await, b.save(waits(iphone)).await);
    let (status, one) = b.start(&first, "k1").await;
    assert_eq!((status, &one["run"]["start"]["kind"]), (201, &json!("ask")));
    let (status, again) = b.start(&first, "k1").await;
    assert_eq!(status, 200);
    assert_eq!(again["run"]["id"], one["run"]["id"]);

    // The same key for another task is another run.
    let path = format!("/automation/flows/{second}/run");
    let body = json!({ "source": "shortcuts", "text": "Hi" });
    let (status, other) = b
        .call(
            "me",
            "POST",
            &path,
            body.clone(),
            &[("idempotency-key", "k1")],
        )
        .await;
    assert_eq!(status, 201, "{other}");
    assert_eq!(
        other["run"]["start"],
        json!({ "kind": "event", "source": "iphone" })
    );
    assert_eq!(other["run"]["inputs"], json!({ "text": "Hi" }));

    let (status, answer) = b.call("me", "POST", &path, body, &[]).await;
    assert_eq!((status, code(&answer)), (400, "usage"));
}

#[tokio::test]
async fn only_a_proven_person_answers_and_a_run_makes_nothing() {
    let b = bench().await;
    let id = b.save(asks()).await;
    let (_, started) = b.start(&id, "k1").await;
    let run = started["run"]["id"].as_str().unwrap();
    b.sql(
        "INSERT INTO flow_approvals (id, owner, run_id, step_id, state, hash, detail, created_at)
         VALUES ('apv_1', 'me', ?1, 'wait', 'pending', 'sha256:x',
                 '{\"title\":\"Send 1 text\",\"items\":[{\"kind\":\"text\"}]}', '2026-12-25T00:00:00Z')",
        [run],
    );
    let proof = crate::subscription_routes::test_desktop_proof();
    let person = (PROOF, proof.as_str());
    let agent = ("x-allternit-agent-id", "bot_a");
    let in_run = ("x-allternit-run-id", "run_1");
    let yes = json!({ "answer": "yes" });
    let decision = json!({ "decision": "approve", "hash": "sha256:x" });
    for (method, path, body) in [
        (
            "GET",
            "/automation/approvals/apv_1".to_string(),
            Value::Null,
        ),
        (
            "POST",
            "/automation/approvals/apv_1/prepare".into(),
            Value::Null,
        ),
        (
            "POST",
            "/automation/approvals/apv_1/decision".into(),
            decision,
        ),
        (
            "POST",
            format!("/automation/runs/{run}/steps/wait/answer"),
            yes,
        ),
        (
            "POST",
            format!("/automation/runs/{run}/steps/wait/resolve-unknown"),
            json!({ "wentOut": true }),
        ),
        (
            "POST",
            "/automation/flows/draft".into(),
            json!({ "words": "Text Bo" }),
        ),
    ] {
        for headers in [vec![], vec![person, agent], vec![person, in_run]] {
            let (status, answer) = b.call("me", method, &path, body.clone(), &headers).await;
            let seen = (status, code(&answer));
            assert_eq!(
                seen,
                (403, "forbidden_caller"),
                "{method} {path} {headers:?}"
            );
        }
    }
    let path = "/automation/approvals/apv_1";
    let (status, seen) = b.call("me", "GET", path, Value::Null, &[person]).await;
    assert_eq!(
        (status, &seen["approval"]["hash"]),
        (200, &json!("sha256:x"))
    );
    let (status, _) = b.call("other", "GET", path, Value::Null, &[person]).await;
    assert_eq!(status, 404);
    let (_, listed) = b.get("me", "/automation/approvals?state=pending").await;
    assert_eq!(listed["approvals"][0]["counts"], json!({ "text": 1 }));
    assert!(listed["approvals"][0].get("hash").is_none());

    // The turn of a step names its session, and so do the tools it calls.
    b.sql(
        "UPDATE flow_steps SET session_id = 'ses_step' WHERE run_id = ?1",
        [run],
    );
    let whole = json!({ "definition": asks() });
    for headers in [
        vec![("x-allternit-session-id", "ses_step"), agent],
        vec![agent],
        vec![in_run],
    ] {
        for (method, path) in [
            ("POST", "/automation/flows".to_string()),
            ("PUT", format!("/automation/flows/{id}")),
            ("DELETE", format!("/automation/flows/{id}?version=1")),
            ("POST", format!("/automation/flows/{id}/run")),
            ("POST", "/automation/flows/from-routine/r1".into()),
            ("POST", format!("/automation/runs/{run}/steps/wait/retry")),
        ] {
            let (status, answer) = b.call("me", method, &path, whole.clone(), &headers).await;
            assert_eq!(
                (status, code(&answer)),
                (403, "not_from_a_run"),
                "{method} {path}"
            );
        }
    }
}

#[tokio::test]
async fn a_save_checks_whose_bot_it_is() {
    let b = bench().await;
    b.sql(
        "INSERT INTO agents (id, user_id, name, model, provider, is_bot, config)
         VALUES ('bot_other', 'other', 'Theirs', 'm', 'p', 1, '{}')",
        [],
    );
    let mut task = asks();
    task["steps"] = json!([{ "id": "a", "kind": "bot", "title": "A", "after": [],
                             "botId": "bot_other", "instructions": "Go" }]);
    let body = json!({ "definition": task });
    let (status, answer) = b
        .call("me", "POST", "/automation/flows", body.clone(), &[])
        .await;
    assert_eq!((status, code(&answer)), (422, "invalid_definition"));
    assert_eq!(answer["error"]["details"]["problems"][0]["stepId"], "a");
    let (status, answer) = b
        .call("me", "POST", "/automation/flows/validate", body, &[])
        .await;
    assert_eq!((status, &answer["ok"]), (200, &json!(false)));
}

#[tokio::test]
async fn a_moved_routine_never_runs_again() {
    let b = bench().await;
    b.sql(
        "INSERT INTO agents (id, user_id, name, model, provider, is_bot, config)
         VALUES ('bot_a', 'me', 'Mine', 'm', 'p', 1, '{}')",
        [],
    );
    b.sql(
        "INSERT INTO routines (id, user_id, agent_id, name, status, schedule_type,
                               schedule_expression, timezone, execution_domain, config, next_run_at)
         VALUES ('r1', 'me', 'bot_a', 'Morning', 'active', 'cron', '0 9 * * 1-5',
                 'America/Chicago', 'local', ?1, '2026-01-01T00:00:00+00:00')",
        params![json!({ "jobType": "agent", "prompt": "Sum up" }).to_string()],
    );
    let ids = |list: &Value| -> Vec<String> {
        let items = list["items"].as_array().unwrap();
        items
            .iter()
            .map(|i| i["id"].as_str().unwrap().to_string())
            .collect()
    };
    let (_, before) = b.get("me", "/automation/items").await;
    assert_eq!(ids(&before), ["routine:r1"]);
    assert_eq!(before["items"][0]["summary"], "Weekdays at 9:00 AM");

    let path = "/automation/flows/from-routine/r1";
    let (status, _) = b.call("other", "POST", path, json!({}), &[]).await;
    assert_eq!(status, 404);
    let (status, made) = b.call("me", "POST", path, json!({}), &[]).await;
    assert_eq!(status, 201, "{made}");
    let task = made["definition"]["id"].as_str().unwrap();
    assert_eq!(made["definition"]["migratedFrom"], "routine:r1");
    let (status, again) = b.call("me", "POST", path, json!({}), &[]).await;
    assert_eq!((status, &again["definition"]["id"]), (200, &json!(task)));

    let (_, after) = b.get("me", "/automation/items").await;
    assert_eq!(ids(&after), [format!("flow:{task}")]);

    let resume = json!({ "status": "active" });
    let (status, _) = b
        .call("me", "PUT", "/automation/routines/r1", resume, &[])
        .await;
    assert_eq!(status, 409);
    let (status, _) = b
        .call(
            "me",
            "POST",
            "/automation/routines/r1/run",
            Value::Null,
            &[],
        )
        .await;
    assert_eq!(status, 409);

    // Whatever turns it back on, the one place every local run goes through says no.
    b.sql("UPDATE routines SET status = 'active' WHERE id = 'r1'", []);
    let routine = get_routine(&b.state.db, "r1").unwrap().unwrap();
    let driver = GizziDriver {
        state: b.state.clone(),
    };
    let by_hand = Trigger::Manual {
        user_id: "me".into(),
    };
    let outcome = execute(&b.state.db, &driver, &routine, by_hand).await;
    assert_eq!(outcome.status, "cancelled");
    let runs: i64 = b
        .state
        .db
        .connect()
        .unwrap()
        .query_row("SELECT COUNT(*) FROM routine_runs", [], |r| r.get(0))
        .unwrap();
    assert_eq!(runs, 0);
}

#[tokio::test]
async fn pages_of_items_meet_without_a_gap() {
    let b = bench().await;
    for _ in 0..3 {
        b.save(asks()).await;
    }
    b.sql(
        "INSERT INTO goals (id, user_id, title, target_date, progress)
         VALUES ('g1', 'me', 'Launch', '2027-01-15', 40)",
        [],
    );
    let (_, all) = b.get("me", "/automation/items").await;
    assert_eq!(all["items"][3]["dueDate"], "2027-01-15");
    assert_eq!(all["items"][3]["summary"], "Due Jan 15");
    let mut seen = Vec::new();
    let mut path = "/automation/items?limit=2".to_string();
    loop {
        let (status, page) = b.get("me", &path).await;
        assert_eq!(status, 200, "{page}");
        seen.extend(page["items"].as_array().unwrap().clone());
        match page["nextCursor"].as_str() {
            Some(next) => path = format!("/automation/items?limit=2&cursor={next}"),
            None => break,
        }
    }
    assert_eq!(json!(seen), all["items"]);
}

// ─── A chat that only the phone can name ───────────────────────────────────

/// A task that texts chat `c1` from the person's iPhone, run up to its question.
async fn asks_about_a_chat(b: &Bench) -> (String, Value) {
    let mut task = asks();
    task["steps"] = json!([
        { "id": "ask", "kind": "ask", "title": "You say yes", "after": [], "covers": ["do"],
          "ifNoAnswer": "wait" },
        { "id": "do", "kind": "text", "title": "Text Maria", "after": ["ask"],
          "from": "my_iphone", "chatId": "c1", "body": "Running late" }
    ]);
    let id = b.save(task).await;
    // The person shared this chat with this task, on the phone.
    let shared = Grant::from_phone(&json!({
        "principal": format!("workflow:{id}"), "can_read": true, "can_send": true,
        "conversation_ids": ["c1"], "updated_at": "2026-12-01T10:00:00Z",
    }));
    let (db, from) = (&b.state.db, GrantSource::Iphone);
    mirror_phone_grants(db, "me", PHONE, from, &[shared.unwrap()], None, Utc::now()).unwrap();
    let (status, started) = b.start(&id, "k1").await;
    assert_eq!(status, 201, "{started}");
    let run = started["run"]["id"].as_str().unwrap().to_string();
    b.until(&run, "needs_you").await;
    let approval = b.pending(&run).await;
    (run, approval)
}

async fn phone_that_knows_maria() -> TestControl {
    phone_app::test_iphone("me", PHONE, |method, _| match method {
        "device.messages.send.execute" => json!({ "outcome": "submitted_to_os", "evidence": {} }),
        _ => json!({ "conversation": { "id": "c1", "title": "Maria Lopez", "is_group": false,
                                       "message_count": 4, "service": "imessage" },
                     "messages": [] }),
    })
    .await
}

#[tokio::test]
async fn a_chat_nobody_can_name_gets_no_yes_and_can_still_be_turned_down() {
    let _one = ONE_PHONE.lock().await;
    let b = bench().await;
    b.pair(PHONE, "Mia's phone", "2026-12-01 10:00:00");
    let (run, approval) = asks_about_a_chat(&b).await;
    // The phone is away.
    let (status, answer) = b.say(&approval, "approve").await;
    assert_eq!((status, code(&answer)), (409, "recipient_unnamed"));
    // The account took a yes for it before it knew better.
    let queued = Queued {
        jti: "dec_1".into(),
        approval_id: approval["id"].as_str().unwrap().into(),
        run_id: run.clone(),
        answer: Answer {
            decision: Decision::Approve,
            hash: approval["hash"].as_str().unwrap().into(),
            note: None,
        },
        iat: Utc::now(),
    };
    let result = approvals::decide_queued(&b.state.db, &b.engine, "me", &queued).unwrap();
    assert_eq!(result, Applied::RefusedState);
    let now = b.run_now(&run).await;
    assert_eq!(now["state"], "needs_you", "{now}");
    assert_eq!(states(&now), ["frozen"]);

    // The phone is back and says who it is: the same question can have its yes.
    let phone = phone_that_knows_maria().await;
    let (status, answer) = b.say(&approval, "approve").await;
    assert_eq!(status, 200, "{answer}");
    phone.release().await;

    let (run, approval) = asks_about_a_chat(&b).await;
    let (status, answer) = b.say(&approval, "reject").await;
    assert_eq!(status, 200, "{answer}");
    assert_eq!(states(&b.run_now(&run).await), ["cancelled"]);
}

// ─── A recording that uses the business profile ────────────────────────────

impl Bench {
    fn shop(&self, value: &str) {
        let profile = json!({ "values": { "shop": { "value": value } }, "updated_at": "now" });
        self.sql(
            "INSERT OR REPLACE INTO teach_profiles (user_id, body_json, updated_at)
             VALUES ('me', ?1, 'now')",
            [profile.to_string()],
        );
    }

    /// A task that replays a recording with `{{ profile.shop }}` in it and one unsafe step.
    async fn save_order(&self) -> String {
        let skill = json!({
            "id": "order", "title": "Order lunch", "steps": [], "inputs": [],
            "workflow": { "version": 1, "steps": [
                { "id": "s1", "kind": "goto", "url": "https://{{ profile.shop }}/new" },
                { "id": "s2", "kind": "click", "target": { "text": "Order" }, "note": "Press Order",
                  "unsafe_to_repeat": true }
            ] }
        });
        self.sql(
            "INSERT INTO teach_skills (id, user_id, body_json, created_at, updated_at)
             VALUES ('order', 'me', ?1, 'now', 'now')",
            [skill.to_string()],
        );
        let mut task = asks();
        task["steps"] = json!([{ "id": "do", "kind": "replay", "title": "Order lunch", "after": [],
                                 "source": "teach", "skillId": "order" }]);
        self.save(task).await
    }

    async fn order(&self, id: &str, key: &str) -> String {
        let (status, started) = self.start(id, key).await;
        assert_eq!(status, 201, "{started}");
        started["run"]["id"].as_str().unwrap().to_string()
    }

    /// Say yes to this run's replay, let `then` happen, and have a window claim it.
    async fn claimed_after(&self, run: &str, then: impl FnOnce()) -> (Value, u16, Value) {
        self.until(run, "needs_you").await;
        let approval = self.pending(run).await;
        let (status, answer) = self.say(&approval, "approve").await;
        assert_eq!(status, 200, "{answer}");
        self.until(run, "waiting").await;
        let (_, all) = self
            .get("me", "/automation/replay-jobs?state=pending")
            .await;
        let jobs = all["jobs"].as_array().unwrap();
        let job = jobs.iter().find(|j| j["runId"] == *run).unwrap();
        then();
        let path = format!(
            "/automation/replay-jobs/{}/claim",
            job["id"].as_str().unwrap()
        );
        let device = json!({ "deviceId": "one" });
        let (status, answer) = self.as_me("POST", &path, device).await;
        (approval, status, answer)
    }
}

#[tokio::test]
async fn a_replay_uses_the_profile_values_that_were_approved() {
    let b = bench().await;
    let id = b.save_order().await;

    // Not filled in: it says so, before it asks and before a window gets anything.
    b.shop("");
    let run = b.order(&id, "k1").await;
    let failed = b.until(&run, "failed").await;
    let said = failed["error"]["message"].as_str().unwrap();
    assert!(
        said.contains("\"shop\"") && said.contains("isn't filled in"),
        "{said}"
    );
    assert!(states(&failed).is_empty(), "{failed}");

    b.shop("soup.example");
    let run = b.order(&id, "k2").await;
    let (_, status, answer) = b.claimed_after(&run, || b.shop("other.example")).await;
    assert_eq!((status, code(&answer)), (409, "approval_changed"));

    // Without the secret of this computer nobody can tell what was approved.
    let run = b.order(&id, "k3").await;
    let lost = || b.sql("DELETE FROM flow_cache WHERE key LIKE 'replay.%'", []);
    let (_, status, answer) = b.claimed_after(&run, lost).await;
    assert_eq!((status, code(&answer)), (409, "approval_changed"));

    let run = b.order(&id, "k4").await;
    let (_, status, answer) = b.claimed_after(&run, || {}).await;
    assert_eq!(status, 200, "{answer}");
    assert_eq!(answer["job"]["profile"], json!({ "shop": "other.example" }));
}

#[tokio::test]
async fn only_the_open_review_shows_a_profile_value() {
    let b = bench().await;
    let id = b.save_order().await;
    b.shop("soup.example");
    let run = b.order(&id, "k1").await;
    b.until(&run, "needs_you").await;
    let approval = b.pending(&run).await;
    let path = format!(
        "/automation/approvals/{}/prepare",
        approval["id"].as_str().unwrap()
    );
    let open = || b.as_me("POST", &path, json!({}));

    let (status, opened) = open().await;
    assert_eq!(status, 200, "{opened}");
    let item = &opened["approval"]["items"][0];
    let shown = json!([{ "name": "shop", "value": "soup.example" }]);
    assert_eq!(item["display"]["profile"], shown, "{opened}");
    let sealed = item["action"]["args"]["profile"]["shop"].as_str().unwrap();
    assert!(sealed.starts_with("hmac-sha256:"), "{sealed}");

    // It changed: the value isn't shown and there is no yes, but the question stays.
    b.shop("other.example");
    let (_, opened) = open().await;
    let shown = &opened["approval"]["items"][0]["display"]["profile"];
    assert_eq!(*shown, json!([{ "name": "shop" }]), "{opened}");
    let (status, answer) = b.say(&approval, "approve").await;
    assert_eq!((status, code(&answer)), (409, "approval_changed"));
    b.shop("soup.example");
    let (status, answer) = b.say(&approval, "approve").await;
    assert_eq!(status, 200, "{answer}");

    // `full` is what the account gets (`approvals_to_send` in `sync.rs`).
    let id = approval["id"].as_str().unwrap();
    let synced = approvals::full(&b.state.db, "me", id).unwrap().to_string();
    let conn = b.state.db.connect().unwrap();
    let stored: String = conn
        .query_row(
            "SELECT a.detail || group_concat(e.action) FROM flow_approvals a
             JOIN flow_effects e ON e.approval_id = a.id WHERE a.id = ?1",
            [id],
            |r| r.get(0),
        )
        .unwrap();
    let secret: String = conn
        .query_row(
            "SELECT value FROM flow_cache WHERE owner = 'me' AND key = 'replay.profile_secret'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    for kept in [synced, stored] {
        assert!(kept.contains(sealed), "{kept}");
        assert!(!kept.contains("soup.example"), "{kept}");
        assert!(!kept.contains(&canon::sha256("soup.example")), "{kept}");
        assert!(!kept.contains(&secret), "{kept}");
    }
}
