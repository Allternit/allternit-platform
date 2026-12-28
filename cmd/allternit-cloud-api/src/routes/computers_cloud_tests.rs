//! The erase route (`/api/v1/computers/:id/rebuild`): who may call it (the
//! same rule guards move and restore), whose computer it is and the typed name. No provider is ever reached: the only
//! computer is in `error`, which the service refuses. The erase itself is
//! tested on a fake Orgo in `services::provisioning`.

use super::*;
use crate::routes::test_support::{authed_request, test_state, MockGateway, DEV_USER};
use axum::{body::Body, http::Request};
use serde_json::{json, Value};
use tower::ServiceExt;

const APP_ORIGIN: &str = "https://abcdefgh12345678.allternitusercontent.com";

async fn setup() -> Arc<ApiState> {
    let state = test_state(Arc::new(MockGateway::new(None, vec![]))).await;
    sqlx::raw_sql(
        "ALTER TABLE runtime_devices ADD COLUMN IF NOT EXISTS organization_id TEXT;
         ALTER TABLE runtime_devices ADD COLUMN IF NOT EXISTS runtime_type TEXT;
         ALTER TABLE runtime_devices ADD COLUMN IF NOT EXISTS hostname TEXT;
         ALTER TABLE runtime_devices ADD COLUMN IF NOT EXISTS platform TEXT;
         ALTER TABLE runtime_devices ADD COLUMN IF NOT EXISTS tailnet_ip TEXT;
         CREATE TABLE provisioned_hosts (id TEXT PRIMARY KEY, name TEXT NOT NULL, incus_endpoint TEXT NOT NULL, region TEXT);
         CREATE TABLE provisioned_instances (
             id TEXT PRIMARY KEY, user_id TEXT NOT NULL, subscription_id TEXT, host_id TEXT, incus_name TEXT NOT NULL,
             status TEXT NOT NULL, device_id TEXT, cpu_cores INTEGER NOT NULL DEFAULT 2, memory_mb BIGINT NOT NULL DEFAULT 4096,
             disk_gb BIGINT NOT NULL DEFAULT 20, error_message TEXT, last_started_at TIMESTAMPTZ, last_stopped_at TIMESTAMPTZ,
             created_at TIMESTAMPTZ NOT NULL DEFAULT now(), updated_at TIMESTAMPTZ NOT NULL DEFAULT now(), plan_id TEXT,
             cancelled_at TIMESTAMPTZ, delete_after TIMESTAMPTZ, snapshot_image TEXT, snapshot_expires_at TIMESTAMPTZ,
             tier TEXT NOT NULL DEFAULT 'paid', last_activity_at TIMESTAMPTZ, last_owner_activity_at TIMESTAMPTZ,
             next_wake_at TIMESTAMPTZ, replaced_by TEXT);
         CREATE TABLE paired_computers (
             id TEXT PRIMARY KEY, user_id TEXT NOT NULL, name TEXT NOT NULL, os TEXT, secret_hash TEXT NOT NULL,
             mesh_ip TEXT, vnc_ready BOOLEAN NOT NULL DEFAULT false, created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
             last_seen_at TIMESTAMPTZ, organization_id TEXT, provisioned_instance_id TEXT);",
    )
    .execute(&state.db)
    .await
    .unwrap();
    for sql in [
        include_str!("../../migrations_pg/153_computers_console.sql"),
        include_str!("../../migrations_pg/154_computer_metrics.sql"),
        include_str!("../../migrations_pg/159_computer_machine_identity.sql"),
        include_str!("../../migrations_pg/160_computer_whole_disk.sql"),
    ] {
        sqlx::raw_sql(&sql.replace("public.", ""))
            .execute(&state.db)
            .await
            .expect("migration");
    }
    sqlx::raw_sql(
        "INSERT INTO provisioned_hosts (id, name, incus_endpoint) VALUES ('h1', 'orgo', 'orgo://ws');
         INSERT INTO provisioned_instances (id, user_id, host_id, incus_name, status) VALUES ('pi_1', 'user_1', 'h1', 'c-1', 'error');
         INSERT INTO computer_machine_names (user_id, machine_key, name) VALUES ('user_1', 'cloud:pi_1', 'Build Box');",
    )
    .execute(&state.db)
    .await
    .unwrap();
    state
}

async fn erase(
    state: &Arc<ApiState>,
    id: &str,
    credential: &[(&str, &str)],
    body: Value,
) -> (u16, Value) {
    call(state, "POST", &format!("{id}/rebuild"), credential, body).await
}

async fn call(
    state: &Arc<ApiState>,
    method: &str,
    path: &str,
    credential: &[(&str, &str)],
    body: Value,
) -> (u16, Value) {
    let mut request = Request::builder()
        .method(method)
        .uri(format!("/api/v1/computers/{path}"))
        .header("content-type", "application/json");
    for (name, value) in credential {
        request = request.header(*name, *value);
    }
    let response = routes()
        .with_state(state.clone())
        .oneshot(request.body(Body::from(body.to_string())).unwrap())
        .await
        .unwrap();
    let status = response.status().as_u16();
    let bytes = http_body_util::BodyExt::collect(response.into_body())
        .await
        .unwrap()
        .to_bytes();
    (status, serde_json::from_slice(&bytes).unwrap_or_default())
}

#[tokio::test]
async fn only_a_persons_own_session_may_erase() {
    let state = setup().await;
    let good = json!({ "confirm": true, "name": "Build Box" });
    for token in [
        "Bearer allternit_0123456789abcdef0123456789abcdef",
        "Bearer allternit_runtime_0123456789abcdef0123456789",
        "Bearer alt_live_0123456789abcdef",
        "Bearer alt_oat_0123456789abcdef",
        "Bearer dev-api-token",
    ] {
        let (status, body) = erase(&state, "pi_1", &[("authorization", token)], good.clone()).await;
        assert_eq!(
            (status, body["error"].as_str()),
            (403, Some("person_required")),
            "{token}"
        );
    }
    // An agent or runtime marker is refused even beside a person's session.
    for marker in ["x-allternit-agent-id", "x-allternit-runtime-id"] {
        let credential = [("x-test-session-user", "user_1"), (marker, "a1")];
        let (status, body) = erase(&state, "pi_1", &credential, good.clone()).await;
        assert_eq!(
            (status, body["error"].as_str()),
            (403, Some("person_required")),
            "{marker}"
        );
    }
    assert_eq!(erase(&state, "pi_1", &[], good).await.0, 401);
}

#[tokio::test]
async fn move_and_restore_need_a_persons_own_session_too() {
    let state = setup().await;
    for (path, good) in [
        ("pi_1/move", json!({ "location": "syd", "confirm": true })),
        (
            "pi_1/backups/restore",
            json!({ "backupId": "b1", "confirm": true }),
        ),
    ] {
        for credential in [
            vec![(
                "authorization",
                "Bearer allternit_0123456789abcdef0123456789abcdef",
            )],
            vec![(
                "authorization",
                "Bearer allternit_runtime_0123456789abcdef0123456789",
            )],
            vec![
                ("x-test-session-user", "user_1"),
                ("x-allternit-agent-id", "a1"),
            ],
        ] {
            let (status, body) = call(&state, "POST", path, &credential, good.clone()).await;
            assert_eq!(
                (status, body["error"].as_str()),
                (403, Some("person_required")),
                "{path} {credential:?}"
            );
        }
        assert_eq!(
            call(&state, "POST", path, &[], good.clone()).await.0,
            401,
            "{path}"
        );
        // The owner gets past the route with no typed name. The service then
        // refuses: `busy`, or 503 for restore without a provider key.
        let owner = [("x-test-session-user", "user_1")];
        let (status, body) = call(&state, "POST", path, &owner, good).await;
        assert!([409, 503].contains(&status), "{path} {status} {body}");
    }
}

#[tokio::test]
async fn an_app_page_never_wipes_a_computer() {
    let state = setup().await;
    let credential = [("x-test-session-user", "user_1"), ("origin", APP_ORIGIN)];
    for path in ["pi_1/rebuild", "pi_1/move", "pi_1/backups/restore"] {
        let (status, body) = call(&state, "POST", path, &credential, json!({})).await;
        assert_eq!(
            (status, body["error"].as_str()),
            (401, Some("app_session_required")),
            "{path}"
        );
    }
}

#[tokio::test]
async fn a_paired_runtime_may_check_but_never_erase() {
    let state = setup().await;
    let token = "allternit_runtime_0123456789abcdef0123456789";
    sqlx::query(
        "INSERT INTO runtime_devices (id, user_id, name, status, credential_expires_at, credential_hash)
         VALUES ('rt_1', 'user_1', 'laptop', 'online', '2999-01-01', $1)",
    )
    .bind(crate::routes::runtime_pairing::sha256_hex(token.as_bytes()))
    .execute(&state.db)
    .await
    .unwrap();
    let bearer = format!("Bearer {token}");
    let credential = [("authorization", bearer.as_str())];
    let (status, body) = call(&state, "GET", "pi_1/rebuild", &credential, Value::Null).await;
    assert_eq!(
        (status, body["name"].as_str(), body["code"].as_str()),
        (200, Some("Build Box"), Some("busy"))
    );
    let good = json!({ "confirm": true, "name": "Build Box" });
    let (status, body) = erase(&state, "pi_1", &credential, good).await;
    assert_eq!(
        (status, body["error"].as_str()),
        (403, Some("person_required"))
    );
}

#[tokio::test]
async fn an_erase_needs_the_owner_and_the_exact_name() {
    let state = setup().await;
    let owner = [("x-test-session-user", "user_1")];
    let good = json!({ "confirm": true, "name": "Build Box" });

    // Someone else's computer answers exactly like one that doesn't exist.
    let theirs = erase(
        &state,
        "pi_1",
        &[("x-test-session-user", "user_2")],
        good.clone(),
    )
    .await;
    let missing = erase(&state, "pi_none", &owner, good.clone()).await;
    assert_eq!(theirs, missing);
    assert_eq!(
        (theirs.0, theirs.1["error"].as_str()),
        (404, Some("not_a_cloud_computer"))
    );

    for (body, code) in [
        (json!({ "name": "Build Box" }), "confirm_required"),
        (json!({ "confirm": true }), "name_required"),
        (json!({ "confirm": true, "name": "" }), "name_mismatch"),
        (
            json!({ "confirm": true, "name": "build box" }),
            "name_mismatch",
        ),
        (
            json!({ "confirm": true, "name": "Cloud computer" }),
            "name_mismatch",
        ),
    ] {
        let (status, answer) = erase(&state, "pi_1", &owner, body.clone()).await;
        assert_eq!(
            (status, answer["error"].as_str()),
            (400, Some(code)),
            "{body}"
        );
        assert!(answer["message"].is_string());
    }

    // The right name gets past the route; this computer is in error, so the
    // service refuses and says which state it is in.
    let (status, body) = erase(&state, "pi_1", &owner, good).await;
    assert_eq!(
        (status, body["error"].as_str(), body["status"].as_str()),
        (409, Some("busy"), Some("error"))
    );
    let row: String =
        sqlx::query_scalar("SELECT status FROM provisioned_instances WHERE id = 'pi_1'")
            .fetch_one(&state.db)
            .await
            .unwrap();
    assert_eq!(row, "error", "nothing was changed");
}

#[tokio::test]
#[serial_test::serial]
async fn the_check_says_why_and_gives_the_name_to_type() {
    use crate::auth::dev_token::{ALLOW_DEV_TOKEN_ENV, DEV_TOKEN_ENV_LOCK};
    let _guard = DEV_TOKEN_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    std::env::set_var(ALLOW_DEV_TOKEN_ENV, "true");
    let state = setup().await;
    sqlx::query("INSERT INTO provisioned_instances (id, user_id, host_id, incus_name, status) VALUES ('pi_dev', $1, 'h1', 'c-2', 'suspended')")
        .bind(DEV_USER)
        .execute(&state.db)
        .await
        .unwrap();
    let mut answers = Vec::new();
    for id in ["pi_dev", "pi_1"] {
        let path = format!("/api/v1/computers/{id}/rebuild");
        let response = routes()
            .with_state(state.clone())
            .oneshot(authed_request("GET", &path, ""))
            .await
            .unwrap();
        let status = response.status().as_u16();
        let bytes = http_body_util::BodyExt::collect(response.into_body())
            .await
            .unwrap()
            .to_bytes();
        answers.push((status, serde_json::from_slice::<Value>(&bytes).unwrap()));
    }
    std::env::remove_var(ALLOW_DEV_TOKEN_ENV);
    let (status, body) = &answers[0];
    assert_eq!(*status, 200, "{body}");
    assert_eq!(
        (&body["allowed"], &body["code"]),
        (&json!(false), &json!("busy"))
    );
    assert!(body["reason"].as_str().unwrap().contains("suspended"));
    assert_eq!(
        (&body["name"], &body["lastBackupAt"]),
        (&json!("Cloud computer"), &Value::Null)
    );
    // Someone else's computer: the same 404 as a missing one.
    assert_eq!(
        (answers[1].0, &answers[1].1["error"]),
        (404, &json!("not_a_cloud_computer"))
    );
}
