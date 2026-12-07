//! D2-15d-cloud: the cloud kernel's stored autonomy level. Real Postgres (schema-per-test,
//! `routes::test_support`) with migrations 171 and 178; the route is driven through its router.

use super::*;
use crate::kernel::tests::{receipts_schema, test_key};
use crate::kernel::{check_in, Mode, Tool};
use crate::routes::test_support::{test_state, MockGateway};
use axum::body::Body;
use axum::http::Request;
use tower::ServiceExt;

const USER: &str = "user_owner";

async fn setup() -> Arc<ApiState> {
    let state = test_state(Arc::new(MockGateway::new(None, vec![]))).await;
    receipts_schema(&state.db).await;
    sqlx::raw_sql(include_str!("../migrations_pg/178_kernel_autonomy.sql")).execute(&state.db).await.unwrap();
    state
}

fn t0() -> DateTime<Utc> {
    DateTime::parse_from_rfc3339("2026-12-05T12:00:00Z").unwrap().with_timezone(&Utc)
}

fn change(level: AutonomyLevel) -> Change<'static> {
    Change { user_id: USER, level, person_proof: "session", presence_proof: false }
}

async fn rows(state: &ApiState) -> i64 {
    sqlx::query_scalar("SELECT COUNT(*) FROM kernel_autonomy").fetch_one(&state.db).await.unwrap()
}

async fn receipts(state: &ApiState) -> i64 {
    sqlx::query_scalar("SELECT COUNT(*) FROM kernel_receipts WHERE principal = $1").bind(USER).fetch_one(&state.db).await.unwrap()
}

async fn call(state: &Arc<ApiState>, method: &str, headers: &[(&'static str, &'static str)], body: Option<Value>) -> (StatusCode, Value) {
    let mut r = Request::builder().method(method).uri(PATH).header("content-type", "application/json");
    for (k, v) in headers {
        r = r.header(*k, *v);
    }
    let b = body.map(|b| Body::from(b.to_string())).unwrap_or_else(Body::empty);
    let resp = routes().with_state(state.clone()).oneshot(r.body(b).unwrap()).await.unwrap();
    let status = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), 1 << 20).await.unwrap();
    (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
}

const PERSON: (&str, &str) = ("x-test-session-user", USER);

#[tokio::test]
async fn get_answers_ask_first_with_nulls_when_nothing_is_stored() {
    let state = setup().await;
    assert_eq!(level_for(&state.db, USER).await, AutonomyLevel::AskFirst);
    let (s, v) = call(&state, "GET", &[PERSON], None).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!((v["ok"].as_bool(), v["level"].as_str()), (Some(true), Some("ask_first")));
    assert!(v["set_at"].is_null() && v["consent_receipt_id"].is_null(), "{v}");
}

#[tokio::test]
async fn a_level_change_writes_a_consent_receipt_and_the_row_together() {
    let state = setup().await;
    let s = set_with_consent(&state.db, &test_key(), change(AutonomyLevel::Full), t0()).await.unwrap();
    assert_eq!((s.level, s.set_at.as_deref()), ("full", Some("2026-12-05T12:00:00Z")));
    let rid = s.consent_receipt_id.clone().expect("the change names its consent receipt");
    let (kind, decision, schema, payload): (String, String, String, String) =
        sqlx::query_as("SELECT kind, decision, schema_id, payload FROM kernel_receipts WHERE receipt_id = $1")
            .bind(&rid)
            .fetch_one(&state.db)
            .await
            .unwrap();
    assert_eq!((kind.as_str(), decision.as_str(), schema.as_str()), ("approval", "consent", CONSENT_SCHEMA_ID));
    let p: Value = serde_json::from_str(&payload).unwrap();
    assert_eq!((p["event"].as_str(), p["from"].as_str(), p["to"].as_str()), (Some("consent"), Some("ask_first"), Some("full")));
    assert!(p["human_only_classes"].as_array().unwrap().iter().any(|c| c == "deploy"));
    assert_eq!(read(&state.db, USER).await.unwrap(), Some(s));
    assert_eq!(level_for(&state.db, USER).await, AutonomyLevel::Full);
    // A second change records where it came from.
    let back = set_with_consent(&state.db, &test_key(), change(AutonomyLevel::AskRisky), t0()).await.unwrap();
    let p: String = sqlx::query_scalar("SELECT payload FROM kernel_receipts WHERE receipt_id = $1")
        .bind(back.consent_receipt_id.as_deref().unwrap())
        .fetch_one(&state.db)
        .await
        .unwrap();
    let p: Value = serde_json::from_str(&p).unwrap();
    assert_eq!((p["from"].as_str(), p["to"].as_str()), (Some("full"), Some("ask_risky")));
    // Another account is untouched.
    assert_eq!(level_for(&state.db, "someone_else").await, AutonomyLevel::AskFirst);
    assert_eq!(rows(&state).await, 1);
}

#[tokio::test]
async fn no_row_without_its_receipt_and_no_receipt_without_its_row() {
    let state = setup().await;
    // The row write fails after the receipt was appended: both roll back.
    sqlx::raw_sql(
        "CREATE FUNCTION ka_refuse() RETURNS trigger AS $$ BEGIN RAISE EXCEPTION 'refused'; END $$ LANGUAGE plpgsql;
         CREATE TRIGGER ka_refuse BEFORE INSERT OR UPDATE ON kernel_autonomy FOR EACH ROW EXECUTE FUNCTION ka_refuse();",
    )
    .execute(&state.db)
    .await
    .unwrap();
    assert!(set_with_consent(&state.db, &test_key(), change(AutonomyLevel::Full), t0()).await.is_err());
    assert_eq!((rows(&state).await, receipts(&state).await), (0, 0));
    assert_eq!(level_for(&state.db, USER).await, AutonomyLevel::AskFirst);
}

#[tokio::test]
async fn a_put_with_a_machine_credential_is_forbidden_and_changes_nothing() {
    let state = setup().await;
    crate::kernel::set_test_kernel(Some(Mode::Shadow));
    let machine: [&[(&'static str, &'static str)]; 6] = [
        &[PERSON, ("x-allternit-run-id", "run_1")],
        &[PERSON, ("x-allternit-agent-id", "agent_1")],
        &[PERSON, ("x-allternit-internal-token", "t")],
        &[PERSON, ("x-allternit-mcp-client", "c")],
        &[PERSON, ("x-allternit-runtime-id", "rt_1")],
        // A presence header does not rescue a machine credential (the model's shell case).
        &[PERSON, ("x-allternit-runtime-sig", "sig"), ("x-allternit-presence-proof", "p")],
    ];
    for h in machine {
        let (s, v) = call(&state, "PUT", h, Some(json!({ "level": "full" }))).await;
        assert_eq!(s, StatusCode::FORBIDDEN, "{h:?}");
        assert_eq!((v["ok"].as_bool(), v["error"].as_str()), (Some(false), Some("person_required")));
    }
    assert_eq!((rows(&state).await, receipts(&state).await), (0, 0));
    assert_eq!(level_for(&state.db, USER).await, AutonomyLevel::AskFirst);
    crate::kernel::set_test_kernel(None);
}

#[tokio::test]
async fn a_persons_put_sets_the_level_and_get_reads_it_back() {
    let state = setup().await;
    crate::kernel::set_test_kernel(Some(Mode::Shadow));
    for bad in [json!({ "level": "hands_off" }), json!({ "level": "FULL" }), json!({})] {
        let (s, v) = call(&state, "PUT", &[PERSON], Some(bad)).await;
        assert_eq!((s, v["error"].as_str()), (StatusCode::BAD_REQUEST, Some("invalid_body")));
    }
    let (s, v) = call(&state, "PUT", &[PERSON, ("x-allternit-presence-proof", "proof")], Some(json!({ "level": "ask_risky" }))).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!((v["ok"].as_bool(), v["level"].as_str()), (Some(true), Some("ask_risky")));
    let rid = v["consent_receipt_id"].as_str().unwrap().to_string();
    let presence: bool = sqlx::query_scalar("SELECT presence_proof FROM kernel_autonomy WHERE owner_user_id = $1").bind(USER).fetch_one(&state.db).await.unwrap();
    assert!(presence, "the presence header is recorded on the row");
    let (s, got) = call(&state, "GET", &[PERSON], None).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!((got["level"].as_str(), got["consent_receipt_id"].as_str()), (Some("ask_risky"), Some(rid.as_str())));
    assert_eq!(got["set_at"], v["set_at"]);
    crate::kernel::set_test_kernel(None);
}

fn tool<'a>(name: &'a str, args: &'a Value, class: ActionClass) -> Tool<'a> {
    Tool { surface: "test", name, args, class, known: true, approved_by: None, ask_to: None, token: None }
}

async fn last_autonomy(state: &ApiState) -> String {
    let p: String = sqlx::query_scalar("SELECT payload FROM kernel_receipts WHERE principal = $1 AND kind = 'check' ORDER BY idx DESC LIMIT 1")
        .bind(USER)
        .fetch_one(&state.db)
        .await
        .unwrap();
    serde_json::from_str::<Value>(&p).unwrap()["autonomy_level"].as_str().unwrap().to_string()
}

#[tokio::test]
async fn check_reads_the_stored_level_and_full_still_refuses_every_human_only_class() {
    let state = setup().await;
    let a = json!({});
    let ws = tool("web_search", &a, ActionClass::Read);
    let _ = check_in(&state.db, Ok(test_key()), Mode::Shadow, USER, "chat_1", &ws).await;
    assert_eq!(last_autonomy(&state).await, "ask_first", "no row is ask_first");
    set_with_consent(&state.db, &test_key(), change(AutonomyLevel::Full), t0()).await.unwrap();
    for class in [ActionClass::Deploy, ActionClass::Money, ActionClass::ClientMessage, ActionClass::SecretNewHost, ActionClass::Irreversible] {
        let t = tool("site_deploy", &a, class);
        let c = check_in(&state.db, Ok(test_key()), Mode::Enforce, USER, "chat_1", &t).await;
        assert_eq!((c.decision, c.proceed), ("human_only", false), "{class:?} at full");
        assert_eq!(last_autonomy(&state).await, "full", "check read the stored level");
    }
    // The cloud kernel knows no profile scope or trusted host, so a write still asks at full.
    let w = tool("file_write", &a, ActionClass::FileWrite);
    assert_eq!(check_in(&state.db, Ok(test_key()), Mode::Enforce, USER, "chat_1", &w).await.decision, "ask");
}

#[tokio::test]
async fn a_missing_table_reads_as_ask_first() {
    // Migration 178 not applied (only 171): the check still answers, at ask_first.
    let state = test_state(Arc::new(MockGateway::new(None, vec![]))).await;
    receipts_schema(&state.db).await;
    assert_eq!(level_for(&state.db, USER).await, AutonomyLevel::AskFirst);
}
