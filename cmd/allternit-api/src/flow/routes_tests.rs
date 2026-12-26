//! The routes over a real database, engine and driver. The whole app router is put together inside
//! `main`, which a test can't call, so this one merges the routers that share these paths.

use super::driver::RealDriver;
use super::engine::Engine;
use super::routes;
use crate::auth::AuthUser;
use crate::routine_local_scheduler::{execute, get_routine, GizziDriver, Trigger};
use crate::AppState;
use axum::body::{to_bytes, Body};
use axum::http::Request;
use axum::{Extension, Router};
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
