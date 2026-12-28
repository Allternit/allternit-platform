//! `/v1/automations` against a real Postgres: what a key can't do.

use axum::{
    body::Body,
    http::{Request, StatusCode},
    Router,
};
use http_body_util::BodyExt;
use serde_json::{json, Value};
use std::sync::Arc;
use tower::ServiceExt;

use super::{
    projects::{self, Principal},
    router_gated, Gate, ProjectEnv,
};
use crate::{
    routes::test_support::{platform_schema, test_state, MockGateway},
    services::api_keys::{self, CreateProjectKeyInput},
    ApiState,
};

const TASK: &str = "atm_abcdefgh";
const RUN: &str = "run_abcdefgh";

async fn setup() -> (Arc<ApiState>, Router) {
    let state = test_state(Arc::new(MockGateway::new(None, vec![]))).await;
    platform_schema(&state.db).await;
    sqlx::raw_sql(include_str!(
        "../../../migrations_pg/209_account_automations.sql"
    ))
    .execute(&state.db)
    .await
    .unwrap();
    let app = router_gated(&state, Gate::Forced(true))
        .merge(crate::routes::account_automations::routes())
        .with_state(state.clone());
    (state, app)
}

/// A new project of `owner` and one key with `scope`.
async fn key(state: &ApiState, owner: &str, scope: &str) -> String {
    let who = Principal {
        user_id: owner.into(),
        org_id: None,
        org_admin: false,
    };
    let project = projects::create_project(&state.db, &who, "Automations", ProjectEnv::Sandbox)
        .await
        .unwrap();
    super::project_billing::put_test_card(&state.db, &project.id).await;
    api_keys::create_project_key(
        &state.db,
        CreateProjectKeyInput {
            user_id: project.owner_user_id.clone(),
            organization_id: None,
            project_id: project.id.clone(),
            account_id: None,
            env: ProjectEnv::Sandbox,
            name: "k".into(),
            scopes: vec![scope.into()],
        },
    )
    .await
    .unwrap()
    .token
}

/// One task of `user_a` with one reported run that waits for a yes.
async fn seed(state: &ApiState) {
    sqlx::query("INSERT INTO account_automations (id, user_id, version, definition) VALUES ($1, 'user_a', 1, $2)")
        .bind(TASK)
        .bind(json!({ "name": "Chase invoices", "enabled": true, "runsOn": "rt_a" }))
        .execute(&state.db)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO account_automation_runs (run_id, automation_id, user_id, runtime_id, summary, created_at) \
         VALUES ($1, $2, 'user_a', 'rt_a', $3, now())",
    )
    .bind(RUN)
    .bind(TASK)
    .bind(json!({
        "id": RUN, "automationId": TASK, "state": "needs_you",
        "needsYou": { "reason": "approval", "approvalId": "apv_abcdefgh", "message": "SECRET" },
    }))
    .execute(&state.db)
    .await
    .unwrap();
}

async fn call(app: &Router, method: &str, path: &str, token: &str) -> (StatusCode, Value) {
    let request = Request::builder()
        .method(method)
        .uri(path)
        .header("authorization", format!("Bearer {token}"))
        .header("content-type", "application/json")
        .header("idempotency-key", format!("{method}-{path}"))
        .body(Body::from("{}"))
        .unwrap();
    let response = app.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

#[tokio::test]
async fn a_key_needs_the_scope_and_only_sees_its_own_owner() {
    let (state, app) = setup().await;
    seed(&state).await;
    let reads = [
        ("GET", "/v1/automations".to_string()),
        ("GET", format!("/v1/automations/{TASK}/runs")),
        ("GET", format!("/v1/automations/runs/{RUN}")),
        ("POST", format!("/v1/automations/{TASK}/run")),
    ];

    let without = key(&state, "user_a", "agents").await;
    for (method, path) in &reads {
        let (status, body) = call(&app, method, path, &without).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{method} {path} {body}");
        assert_eq!(body["error"]["code"], "insufficient_scope");
    }

    let other = key(&state, "user_b", "automations").await;
    let (status, body) = call(&app, "GET", "/v1/automations", &other).await;
    assert_eq!((status, &body["data"]), (StatusCode::OK, &json!([])));
    for (method, path) in &reads[1..] {
        let (status, body) = call(&app, method, path, &other).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{method} {path} {body}");
        assert_eq!(body["error"]["code"], "not_found");
    }

    let own = key(&state, "user_a", "automations").await;
    let (status, body) = call(&app, "GET", &reads[2].1, &own).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(!body.to_string().contains("SECRET"), "{body}");

    // Approvals are the person's: the key is refused before any lookup.
    for (method, path) in [
        ("GET", "/api/v1/account-automations/approvals"),
        (
            "POST",
            "/api/v1/account-automations/approvals/apv_abcdefgh/decision",
        ),
    ] {
        let (status, body) = call(&app, method, path, &own).await;
        assert!(
            matches!(status, StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN),
            "{path} {status} {body}"
        );
    }
}
