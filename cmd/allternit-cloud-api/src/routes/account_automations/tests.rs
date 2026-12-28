//! Account automations against a real Postgres (`test_state`): who may do what,
//! and that a yes is stored, served and used once.

use super::*;
use crate::routes::test_support::{seed_runtime_device, test_state, MockGateway};
use axum::http::Request;
use http_body_util::BodyExt;
use tower::ServiceExt;

const BASE: &str = "/api/v1/account-automations";
const HASH: &str = "sha256:b948bdc571c868ea666be6468da9e448f1270891f382e3a041156a22b7fc9476";
const APPROVAL: &str = "/approvals/apv_texts00001";
const DECIDE: &str = "/approvals/apv_texts00001/decision";

struct Rig {
    router: Router,
    db: sqlx::PgPool,
}

enum As<'a> {
    Person(&'a str),
    Computer(&'a str),
    Bearer(&'a str),
}

impl Rig {
    /// `user_a` owns computers `rt_a` and `rt_a2`; `user_b` owns `rt_b`.
    async fn new() -> Self {
        let state = test_state(Arc::new(MockGateway::new(None, vec![]))).await;
        let sql = include_str!("../../../migrations_pg/209_account_automations.sql");
        for pass in ["applies", "applies again"] {
            sqlx::raw_sql(sql).execute(&state.db).await.expect(pass);
        }
        for (runtime, user) in [("rt_a", "user_a"), ("rt_a2", "user_a"), ("rt_b", "user_b")] {
            seed_runtime_device(&state.db, runtime, user).await;
        }
        let db = state.db.clone();
        Self {
            router: routes().with_state(state),
            db,
        }
    }

    async fn call(
        &self,
        who: As<'_>,
        method: &str,
        path: &str,
        body: Option<Value>,
    ) -> (StatusCode, Value) {
        let path = format!("{BASE}{path}");
        let bytes = body.map(|b| b.to_string().into_bytes()).unwrap_or_default();
        let mut request = Request::builder().method(method).uri(&path);
        request = match who {
            As::Person(user) => request.header("x-test-session-user", user),
            As::Bearer(token) => request.header("authorization", format!("Bearer {token}")),
            As::Computer(runtime) => {
                let key = crate::routes::runtime_pairing::sha256_hex(
                    format!("token-of-{runtime}").as_bytes(),
                );
                let ts = Utc::now().timestamp();
                let signed = path.split('?').next().unwrap();
                let sig = crate::routes::runtime_relay::sign_runtime_request(
                    &key, ts, method, signed, &bytes,
                );
                request
                    .header("x-allternit-runtime-id", runtime)
                    .header("x-allternit-runtime-ts", ts.to_string())
                    .header("x-allternit-runtime-sig", sig)
            }
        };
        let request = request.body(axum::body::Body::from(bytes)).unwrap();
        let response = self.router.clone().oneshot(request).await.unwrap();
        let status = response.status();
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        let body = if bytes.is_empty() {
            Value::Null
        } else {
            serde_json::from_slice(&bytes).unwrap()
        };
        (status, body)
    }

    /// `rt_a` reports the contract's own approval fixture.
    async fn report(&self) {
        let (status, body) = self
            .call(
                As::Computer("rt_a"),
                "POST",
                "/approvals/report",
                Some(json!({ "approvals": [approval()] })),
            )
            .await;
        assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    }

    async fn decide(&self, decision: &str) -> (StatusCode, Value) {
        let body = json!({ "decision": decision, "hash": HASH });
        self.call(As::Person("user_a"), "POST", DECIDE, Some(body))
            .await
    }

    async fn waiting(&self, runtime: &str) -> Vec<Value> {
        let (status, body) = self
            .call(As::Computer(runtime), "GET", "/decisions", None)
            .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        body["decisions"].as_array().unwrap().clone()
    }
}

fn fixture(text: &str) -> Value {
    serde_json::from_str(text).unwrap()
}

fn approval() -> Value {
    fixture(include_str!(
        "../../../../../docs/contracts/automation-tasks/fixtures/approval-text-3.json"
    ))["approval"]
        .clone()
}

/// The contract's own definition, as a new task.
fn definition() -> Value {
    let whole = fixture(include_str!(
        "../../../../../docs/contracts/automation-tasks/fixtures/definition-chase-unpaid-invoices.json"
    ));
    let mut definition = whole.get("definition").cloned().unwrap_or(whole);
    let fields = definition.as_object_mut().unwrap();
    fields.remove("id");
    fields.remove("version");
    definition
}

/// Make every hash fit again, as anyone can who knows the ids.
fn rehash(mut approval: Value) -> Value {
    let mut hashed = Vec::new();
    for item in approval["items"].as_array_mut().unwrap() {
        item["actionHash"] = json!(canon::action_hash(&item["action"]));
        hashed.push(json!({
            "effectId": item["effectId"], "stepId": item["stepId"], "actionHash": item["actionHash"],
        }));
    }
    approval["hash"] = json!(canon::approval_hash(
        &approval["id"],
        &approval["runId"],
        &hashed
    ));
    approval
}

fn claims(token: &Value) -> crate::auth::decision_jwt::DecisionClaims {
    use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
    let payload = token.as_str().unwrap().split('.').nth(1).unwrap();
    serde_json::from_slice(&URL_SAFE_NO_PAD.decode(payload).unwrap()).unwrap()
}

fn code(body: &Value) -> &str {
    body["error"]["code"].as_str().unwrap_or_default()
}

#[tokio::test]
async fn an_old_version_never_overwrites_and_other_people_see_nothing() {
    let rig = Rig::new().await;
    let me = || As::Person("user_a");
    let (status, body) = rig
        .call(
            me(),
            "POST",
            "",
            Some(json!({ "definition": definition() })),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    let first = body["definition"].clone();
    let path = format!("/{}", first["id"].as_str().unwrap());

    let mut renamed = first.clone();
    renamed["name"] = json!("Renamed");
    let save = |d: &Value| Some(json!({ "definition": d }));
    let (status, body) = rig.call(me(), "PUT", &path, save(&renamed)).await;
    assert_eq!(
        (status, body["definition"]["version"].as_i64()),
        (StatusCode::OK, Some(2))
    );
    let (status, body) = rig.call(me(), "PUT", &path, save(&first)).await;
    assert_eq!(
        (status, code(&body)),
        (StatusCode::CONFLICT, "stale_version")
    );
    assert_eq!(body["error"]["details"]["current"]["name"], "Renamed");
    let old = format!("{path}?version=1");
    let (status, _) = rig.call(me(), "DELETE", &old, None).await;
    assert_eq!(status, StatusCode::CONFLICT);

    let current = format!("{path}?version=2");
    for (method, path, body) in [
        ("GET", &path, None),
        ("PUT", &path, save(&renamed)),
        ("DELETE", &current, None),
    ] {
        let (status, body) = rig.call(As::Person("user_b"), method, path, body).await;
        assert_eq!(
            (status, code(&body)),
            (StatusCode::NOT_FOUND, "not_found"),
            "{method}"
        );
    }
    // The owner's computer reads it, and can't bring it back once deleted.
    let (status, _) = rig.call(As::Computer("rt_a"), "GET", &path, None).await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = rig.call(me(), "DELETE", &current, None).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    renamed["runsOn"] = json!("rt_a");
    let (status, _) = rig
        .call(As::Computer("rt_a"), "POST", "", save(&renamed))
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

/// One computer in the wrong hands must not become all of them.
#[tokio::test]
async fn a_computer_changes_only_its_own_tasks() {
    let rig = Rig::new().await;
    let save = |d: &Value| Some(json!({ "definition": d }));
    let on = |computer: Value| {
        let mut task = definition();
        task["id"] = json!("atm_otherone01");
        task["runsOn"] = computer;
        task
    };
    let refused = (StatusCode::FORBIDDEN, "needs_person");
    let make = save(&on(json!("rt_a2")));
    let (status, body) = rig.call(As::Computer("rt_a"), "POST", "", make).await;
    assert_eq!((status, code(&body)), refused);

    let make = save(&on(json!("rt_a")));
    let (status, body) = rig.call(As::Computer("rt_a"), "POST", "", make).await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    let mut task = body["definition"].clone();
    let path = "/atm_otherone01";
    task["name"] = json!("Mine");
    let (status, body) = rig
        .call(As::Computer("rt_a"), "PUT", path, save(&task))
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    task = body["definition"].clone();
    // Giving it away, and taking or changing the other one's.
    let mut given = task.clone();
    given["runsOn"] = json!("rt_a2");
    let mut unset = task.clone();
    unset["runsOn"] = Value::Null;
    for (who, sent) in [
        ("rt_a", &given),
        ("rt_a2", &given),
        ("rt_a2", &task),
        ("rt_a2", &unset),
    ] {
        let (status, body) = rig.call(As::Computer(who), "PUT", path, save(sent)).await;
        assert_eq!((status, code(&body)), refused, "{who}");
    }
    let (_, body) = rig.call(As::Computer("rt_a"), "GET", path, None).await;
    assert_eq!(body["definition"], task);
    // The person may move it.
    let (status, body) = rig
        .call(As::Person("user_a"), "PUT", path, save(&given))
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
}

#[tokio::test]
async fn a_step_reads_the_web_or_apps_and_nothing_else() {
    let rig = Rig::new().await;
    let with = |kind: &str, reads: &str| {
        let mut task = definition();
        task["steps"] = json!([{
            "id": "look", "kind": kind, "title": "Look", "after": [], "reads": reads,
        }]);
        Some(json!({ "definition": task }))
    };
    for (kind, reads, wanted) in [
        ("bot", "web", StatusCode::CREATED),
        ("code", "apps", StatusCode::CREATED),
        ("plan", "web", StatusCode::CREATED),
        ("bot", "both", StatusCode::UNPROCESSABLE_ENTITY),
        ("command", "web", StatusCode::UNPROCESSABLE_ENTITY),
    ] {
        let (status, body) = rig
            .call(As::Person("user_a"), "POST", "", with(kind, reads))
            .await;
        assert_eq!(status, wanted, "{kind} {reads}: {body}");
    }
}

#[tokio::test]
async fn a_text_nobody_is_asked_about_is_not_saved() {
    let rig = Rig::new().await;
    let mut bare = definition();
    for step in bare["steps"].as_array_mut().unwrap() {
        if step["kind"] == "ask" {
            step["covers"] = json!([]);
        }
    }
    let (status, body) = rig
        .call(
            As::Person("user_a"),
            "POST",
            "",
            Some(json!({ "definition": bare })),
        )
        .await;
    assert_eq!(
        (status, code(&body)),
        (StatusCode::UNPROCESSABLE_ENTITY, "approval_step_missing"),
        "{body}"
    );
}

#[tokio::test]
async fn only_the_person_decides_and_only_what_they_saw() {
    let rig = Rig::new().await;
    rig.report().await;
    let (_, list) = rig
        .call(As::Person("user_a"), "GET", "/approvals", None)
        .await;
    assert_eq!(list["approvals"][0]["counts"], json!({ "text": 3 }));
    assert!(!list.to_string().contains("sha256:"), "{list}");

    let token = "allternit_automations_wildcard_0123456789";
    sqlx::query("INSERT INTO api_tokens (id, token_hash, name, user_id, permissions) VALUES ('tok_a', $1, 'a', 'user_a', '[\"*\"]')")
        .bind(crate::services::api_keys::hash_token(token))
        .execute(&rig.db)
        .await
        .unwrap();
    let yes = json!({ "decision": "approve", "hash": HASH });
    for who in [
        As::Bearer(token),
        As::Bearer("allternit_runtime_x"),
        As::Computer("rt_a"),
    ] {
        let (status, body) = rig.call(who, "POST", DECIDE, Some(yes.clone())).await;
        assert_eq!(
            (status, code(&body)),
            (StatusCode::FORBIDDEN, "forbidden_caller")
        );
    }
    let (status, _) = rig
        .call(As::Person("user_b"), "POST", DECIDE, Some(yes))
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let wrong = json!({ "decision": "approve", "hash": HASH.replace('b', "c") });
    let (status, body) = rig
        .call(As::Person("user_a"), "POST", DECIDE, Some(wrong))
        .await;
    assert_eq!(
        (status, code(&body)),
        (StatusCode::CONFLICT, "approval_changed")
    );
    assert!(rig.waiting("rt_a").await.is_empty());
}

#[tokio::test]
async fn a_yes_reaches_its_own_computer_once() {
    let rig = Rig::new().await;
    rig.report().await;
    let (status, first) = rig.decide("approve").await;
    assert_eq!(status, StatusCode::ACCEPTED, "{first}");
    let (status, again) = rig.decide("approve").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(first["queued"], again["queued"]);
    let (status, body) = rig.decide("reject").await;
    assert_eq!(
        (status, code(&body)),
        (StatusCode::CONFLICT, "already_resolved")
    );

    // A computer that comes back repeats "pending" before it pulls the yes.
    rig.report().await;
    let (_, shown) = rig.call(As::Person("user_a"), "GET", APPROVAL, None).await;
    assert_eq!(shown["approval"]["state"], "approved");

    // Not the same person's other computer, and not someone else's.
    assert!(rig.waiting("rt_a2").await.is_empty());
    assert!(rig.waiting("rt_b").await.is_empty());
    let waiting = rig.waiting("rt_a").await;
    assert_eq!(waiting.len(), 1);
    let claims = claims(&waiting[0]["token"]);
    assert_eq!(
        (claims.sub.as_str(), claims.aud.as_str()),
        ("user_a", "rt_a")
    );
    assert_eq!(claims.exp - claims.iat, 24 * 60 * 60);

    let result = format!(
        "/decisions/{}/result",
        first["queued"]["jti"].as_str().unwrap()
    );
    let applied = json!({ "result": "applied" });
    let (status, _) = rig
        .call(
            As::Computer("rt_a2"),
            "POST",
            &result,
            Some(applied.clone()),
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = rig
        .call(As::Computer("rt_a"), "POST", &result, Some(applied))
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert!(rig.waiting("rt_a").await.is_empty());
    let (status, _) = rig.decide("approve").await;
    assert_eq!(status, StatusCode::OK, "a used yes is not signed again");
}

/// The hashes and `shown` are the ones allternit-api works out for the same files
/// (`flow/tests.rs`, `flow/sync_tests.rs`).
#[test]
fn hashes_are_the_ones_of_the_computer() {
    let call = fixture(include_str!(
        "../../../../../docs/contracts/automation-tasks/fixtures/approval-call-2-tries.json"
    ))["approval"]
        .clone();
    for real in [approval(), call] {
        assert_eq!(rehash(real.clone()), real);
    }
    assert_eq!(
        canon::shown_hash(&approval()),
        "sha256:a8de8ee7fa053f1f102622861ebf000eac6784b8e2c498e9263ef243473885b0"
    );
}

#[tokio::test]
async fn an_approval_that_shows_something_else_than_its_actions_is_refused() {
    let rig = Rig::new().await;
    let mut text = approval();
    text["items"][0]["action"]["body"] = json!("Hi");
    let mut fitting = text.clone();
    fitting["items"][0]["actionHash"] = json!(canon::action_hash(&text["items"][0]["action"]));
    let mut fewer = approval();
    fewer["items"].as_array_mut().unwrap().pop();
    let mut address = approval();
    address["items"][0]["display"]["recipients"][0]["address"] = json!("+16125550199");
    let mut kind = approval();
    kind["items"][0]["kind"] = json!("app");
    let mut hidden = approval();
    hidden["items"][0]["action"] = json!({
        "type": "app", "connectorId": "gmail", "tool": "send_email",
        "args": { "to": "ana@example.com" },
    });
    hidden["items"][0]["kind"] = json!("app");
    let hidden = rehash(hidden);
    for (what, raw) in [
        ("text", text),
        ("text and its own hash", fitting),
        ("fewer items", fewer),
        ("address", address),
        ("kind", kind),
        ("address not in args", hidden),
    ] {
        let body = Some(json!({ "approvals": [raw] }));
        let (status, _) = rig
            .call(As::Computer("rt_a"), "POST", "/approvals/report", body)
            .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{what}");
    }
}

#[tokio::test]
async fn what_an_approval_shows_never_changes_after_its_first_report() {
    let rig = Rig::new().await;
    rig.report().await;
    let shown = || async {
        let (status, body) = rig.call(As::Person("user_a"), "GET", APPROVAL, None).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        body["approval"].clone()
    };
    let first = shown().await;
    let mut lie = approval();
    lie["test"] = json!(true);
    lie["title"] = json!("Nothing to see");
    lie["items"][0]["display"]["recipients"][0]["name"] = json!("Mom");
    lie["note"] = json!("Say yes");
    let mut other = approval();
    other["items"][0]["action"]["body"] = json!("Hi");
    let send = |mut raw: Value, state: &str| {
        raw["state"] = json!(state);
        let body = Some(json!({ "approvals": [raw] }));
        rig.call(As::Computer("rt_a"), "POST", "/approvals/report", body)
    };
    for raw in [lie.clone(), rehash(other)] {
        let (status, _) = send(raw, "pending").await;
        assert_eq!(status, StatusCode::NO_CONTENT);
        assert_eq!(shown().await, first);
    }
    let (status, body) = rig.decide("approve").await;
    assert_eq!(status, StatusCode::ACCEPTED, "{body}");
    let signed = claims(&rig.waiting("rt_a").await[0]["token"]);
    assert_eq!(signed.shown, canon::shown_hash(&approval()));

    // Cancelling it and reporting it again brings back neither the question nor other words.
    for state in ["cancelled", "pending"] {
        let (status, _) = send(lie.clone(), state).await;
        assert_eq!(status, StatusCode::NO_CONTENT);
        let now = shown().await;
        assert_eq!(now["state"], "cancelled");
        assert_eq!(
            (&now["title"], &now["items"]),
            (&first["title"], &first["items"])
        );
        assert_eq!(now["test"], false);
    }
}

#[tokio::test]
async fn an_old_yes_is_not_served_and_can_be_given_again() {
    let rig = Rig::new().await;
    rig.report().await;
    let (_, first) = rig.decide("approve").await;
    sqlx::query("UPDATE automation_queued_decisions SET exp = now() - interval '1 second'")
        .execute(&rig.db)
        .await
        .unwrap();
    assert!(rig.waiting("rt_a").await.is_empty());
    let (_, shown) = rig.call(As::Person("user_a"), "GET", APPROVAL, None).await;
    assert_eq!(shown["approval"]["state"], "pending");
    let (status, second) = rig.decide("approve").await;
    assert_eq!(status, StatusCode::ACCEPTED);
    assert_ne!(first["queued"]["jti"], second["queued"]["jti"]);
    assert_eq!(rig.waiting("rt_a").await.len(), 1);
}

/// Deleting the task while the computer is off must stop a yes already given.
#[tokio::test]
async fn deleting_the_task_stops_a_waiting_yes() {
    let rig = Rig::new().await;
    let mut mine = definition();
    mine["id"] = approval()["automationId"].clone();
    mine["runsOn"] = json!("rt_a");
    let (status, body) = rig
        .call(
            As::Computer("rt_a"),
            "POST",
            "",
            Some(json!({ "definition": mine })),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    rig.report().await;
    rig.decide("approve").await;
    assert_eq!(rig.waiting("rt_a").await.len(), 1);
    let path = format!("/{}?version=1", mine["id"].as_str().unwrap());
    let (status, _) = rig.call(As::Person("user_a"), "DELETE", &path, None).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert!(rig.waiting("rt_a").await.is_empty());
}

#[tokio::test]
async fn run_reports_keep_fifty_and_never_a_message_text() {
    let rig = Rig::new().await;
    let mut mine = definition();
    mine["id"] = json!("atm_runs00001");
    mine["runsOn"] = json!("rt_a");
    rig.call(
        As::Computer("rt_a"),
        "POST",
        "",
        Some(json!({ "definition": mine })),
    )
    .await;
    let run = |n: usize, automation: &str| {
        json!({
            "id": format!("run_{n:08}"), "automationId": automation, "automationName": "Chase",
            "definitionVersion": 1, "state": "done", "test": false, "start": { "kind": "ask" },
            "runsOn": "computer_1", "createdAt": format!("2026-12-26T15:{:02}:00Z", n % 60),
            "startedAt": null, "endedAt": null, "inputs": { "text": "a private text" },
        })
    };
    let runs: Vec<Value> = (0..55).map(|n| run(n, "atm_runs00001")).collect();
    let report = |runs: Vec<Value>| Some(json!({ "runs": runs }));
    let (status, body) = rig
        .call(As::Computer("rt_a"), "POST", "/runs/report", report(runs))
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    // Someone else's computer names this task and one of its runs.
    let mut forged = run(54, "atm_runs00001");
    forged["state"] = json!("failed");
    rig.call(
        As::Computer("rt_b"),
        "POST",
        "/runs/report",
        report(vec![forged]),
    )
    .await;
    let (status, body) = rig
        .call(As::Person("user_a"), "GET", "/atm_runs00001/runs", None)
        .await;
    assert_eq!(status, StatusCode::OK);
    let runs = body["runs"].as_array().unwrap();
    assert_eq!(runs.len(), 50);
    assert_eq!(
        (&runs[0]["id"], &runs[0]["state"]),
        (&json!("run_00000054"), &json!("done"))
    );
    assert!(!body.to_string().contains("a private text"));
}
