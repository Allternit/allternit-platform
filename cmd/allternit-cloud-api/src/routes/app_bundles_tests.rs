//! App bundle routes against a test schema (migrations 042, 085, 201, 203, 204). The dev
//! token is the caller (DEV_USER). Upload, commit and copy are covered against the
//! store in `services/app_bundles_tests.rs`; these check what the HTTP caller gets.

use axum::http::StatusCode;
use http_body_util::BodyExt;
use tower::ServiceExt;

use super::*;
use crate::routes::test_support::{authed_request, test_state, MockGateway, DEV_USER};

async fn setup() -> Arc<ApiState> {
    let state = test_state(Arc::new(MockGateway::new(None, vec![]))).await;
    for sql in [
        include_str!("../../migrations_pg/042_user_files.sql"),
        include_str!("../../migrations_pg/085_artifacts_v2.sql"),
        include_str!("../../migrations_pg/201_app_bundles.sql"),
        include_str!("../../migrations_pg/203_private_app_runtime.sql"),
        include_str!("../../migrations_pg/204_app_release_controls.sql"),
    ] {
        sqlx::raw_sql(&sql.replace("public.", ""))
            .execute(&state.db)
            .await
            .expect("migration applies");
    }
    state
}

struct DevTokenGuard {
    _lock: std::sync::MutexGuard<'static, ()>,
    prior: Option<std::ffi::OsString>,
}

impl Drop for DevTokenGuard {
    fn drop(&mut self) {
        use crate::auth::dev_token::ALLOW_DEV_TOKEN_ENV;
        match self.prior.take() {
            Some(value) => std::env::set_var(ALLOW_DEV_TOKEN_ENV, value),
            None => std::env::remove_var(ALLOW_DEV_TOKEN_ENV),
        }
    }
}

fn dev_token_on() -> DevTokenGuard {
    use crate::auth::dev_token::{ALLOW_DEV_TOKEN_ENV, DEV_TOKEN_ENV_LOCK};
    let g = DEV_TOKEN_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let prior = std::env::var_os(ALLOW_DEV_TOKEN_ENV);
    std::env::set_var(ALLOW_DEV_TOKEN_ENV, "true");
    DevTokenGuard { _lock: g, prior }
}

async fn call(state: &Arc<ApiState>, method: &str, path: &str, body: Value) -> (StatusCode, Value) {
    let body = if body.is_null() { String::new() } else { body.to_string() };
    let res = routes()
        .with_state(state.clone())
        .oneshot(authed_request(method, path, &body))
        .await
        .unwrap();
    let status = res.status();
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
}

/// An open bundle with one file, owned by `owner`.
async fn seed_bundle(db: &sqlx::PgPool, owner: &str) -> String {
    let id = app_bundles::new_bundle_id();
    let sha = "d".repeat(64);
    sqlx::raw_sql(&format!(
        "INSERT INTO app_blobs (sha256, size_bytes, r2_key) VALUES ('{sha}', 5, 'bundles/sha256/{sha}') ON CONFLICT DO NOTHING;
         INSERT INTO app_bundles (id, owner_id, entry, total_bytes, file_count, expires_at) VALUES ('{id}', '{owner}', 'index.html', 5, 1, now() + interval '1 hour');
         INSERT INTO app_bundle_files (bundle_id, path, sha256, size_bytes, mime) VALUES ('{id}', 'index.html', '{sha}', 5, 'text/html');"
    ))
    .execute(db)
    .await
    .unwrap();
    id
}

#[tokio::test]
#[serial_test::serial]
async fn another_accounts_bundle_answers_404_and_the_owner_reads_it() {
    let _g = dev_token_on();
    let state = setup().await;
    let theirs = seed_bundle(&state.db, "someone-else").await;
    let mine = seed_bundle(&state.db, DEV_USER).await;

    // Another account's bundle: 404 not_found on read and on commit, never 403.
    let (status, body) = call(&state, "GET", &format!("/api/v1/app-bundles/{theirs}"), Value::Null).await;
    assert_eq!(
        (status, body["error"].as_str()),
        (StatusCode::NOT_FOUND, Some("not_found")),
        "{body}"
    );
    let (status, body) = call(
        &state,
        "POST",
        &format!("/api/v1/app-bundles/{theirs}/commit"),
        json!({ "manifest": {} }),
    )
    .await;
    assert_eq!(
        (status, body["error"].as_str()),
        (StatusCode::NOT_FOUND, Some("not_found")),
        "{body}"
    );
    let (status, _) = call(&state, "GET", "/api/v1/app-bundles/bnd_0000000000000000", Value::Null).await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    // The owner reads their open bundle (no manifest yet).
    let (status, body) = call(&state, "GET", &format!("/api/v1/app-bundles/{mine}"), Value::Null).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        (body["id"].as_str(), body["state"].as_str(), body["file_count"].as_i64()),
        (Some(mine.as_str()), Some("open"), Some(1))
    );
    assert!(body["manifest"].is_null());

    // An expired open bundle is gone, for its owner too.
    sqlx::query("UPDATE app_bundles SET expires_at = now() - interval '1 minute' WHERE id = $1")
        .bind(&mine)
        .execute(&state.db)
        .await
        .unwrap();
    let (status, _) = call(&state, "GET", &format!("/api/v1/app-bundles/{mine}"), Value::Null).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
#[serial_test::serial]
async fn a_malformed_begin_is_a_bad_request() {
    let _g = dev_token_on();
    let state = setup().await;
    let (status, body) = call(&state, "POST", "/api/v1/app-bundles/begin", json!({ "files": "nope" })).await;
    assert_eq!(
        (status, body["error"].as_str()),
        (StatusCode::BAD_REQUEST, Some("bad_request")),
        "{body}"
    );
}

#[tokio::test]
#[serial_test::serial]
async fn app_origin_cannot_use_workspace_credentials_for_bundles() {
    let _guard = dev_token_on();
    let state = setup().await;
    for (method, path) in [
        ("GET", "/api/v1/app-bundles/bnd_missing"),
        ("POST", "/api/v1/app-bundles/begin"),
        ("POST", "/api/v1/app-bundles/bnd_missing/commit"),
    ] {
        let mut request = authed_request(method, path, "{}");
        request
            .headers_mut()
            .insert("origin", "https://demo.allternitusercontent.com".parse().unwrap());
        let response = routes().with_state(state.clone()).oneshot(request).await.unwrap();
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
        let body = response.into_body().collect().await.unwrap().to_bytes();
        assert!(String::from_utf8_lossy(&body).contains("app_session_required"));
    }
}

#[tokio::test]
#[serial_test::serial]
async fn private_install_does_not_disclose_other_owners_or_leave_revoked_leases() {
    let _g = dev_token_on();
    let state = setup().await;
    let bundle = seed_bundle(&state.db, "someone-else").await;
    sqlx::raw_sql("ALTER TABLE artifacts ADD COLUMN IF NOT EXISTS app_slug TEXT,
        ADD COLUMN IF NOT EXISTS app_permission_tier TEXT,
        ADD COLUMN IF NOT EXISTS app_install_scope TEXT;
        INSERT INTO artifacts(id,owner_id,kind,title,app_slug,app_permission_tier,app_install_scope)
        VALUES ('art_private','someone-else','page','Private','private','app','private');")
        .execute(&state.db).await.unwrap();
    let (status, _) = call(&state, "POST", "/api/v2/artifacts/art_private/bundle-private",
        json!({"bundle_id":bundle, "reviewed_code":true, "expected_version":1})).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    sqlx::query("INSERT INTO private_app_releases(artifact_id,owner_id,version,bundle_id) VALUES ('art_private','someone-else',1,$1)")
        .bind(bundle).execute(&state.db).await.unwrap();
    sqlx::raw_sql("INSERT INTO private_app_leases VALUES (repeat('a',32),repeat('b',64),'art_private',1,now());
        INSERT INTO private_app_releases(artifact_id,owner_id,version,bundle_id)
        SELECT artifact_id,owner_id,2,bundle_id FROM private_app_releases WHERE artifact_id='art_private';
        DELETE FROM private_app_releases WHERE artifact_id='art_private' AND version=2;")
        .execute(&state.db).await.unwrap();
    assert_eq!(sqlx::query_scalar::<_,i64>("SELECT count(*) FROM private_app_leases")
        .fetch_one(&state.db).await.unwrap(), 1);
    sqlx::query("DELETE FROM private_app_releases WHERE artifact_id='art_private'").execute(&state.db).await.unwrap();
    assert_eq!(sqlx::query_scalar::<_,i64>("SELECT count(*) FROM private_app_leases")
        .fetch_one(&state.db).await.unwrap(), 0);
}

/// The dev token is an API token, so it owns the app but is not a person.
#[tokio::test]
#[serial_test::serial]
async fn tokens_cannot_publish_or_revoke_an_apps_bundle() {
    let _g = dev_token_on();
    let state = setup().await;
    sqlx::raw_sql("ALTER TABLE artifacts ADD COLUMN IF NOT EXISTS app_slug TEXT,
        ADD COLUMN IF NOT EXISTS app_permission_tier TEXT,
        ADD COLUMN IF NOT EXISTS app_install_scope TEXT")
        .execute(&state.db).await.unwrap();
    sqlx::query("INSERT INTO artifacts(id,owner_id,kind,title,app_slug,app_permission_tier,app_install_scope)
        VALUES ('art_mine',$1,'page','Mine','mine','app','private')")
        .bind(DEV_USER).execute(&state.db).await.unwrap();
    for (method, path, body) in [
        ("POST", "bundle", json!({"bundle_id":"bnd_x","expected_version":1,"public_files":true})),
        ("DELETE", "bundle", Value::Null),
        ("POST", "bundle-private", json!({"bundle_id":"bnd_x","expected_version":1,"reviewed_code":true})),
    ] {
        let (status, got) = call(&state, method, &format!("/api/v2/artifacts/art_mine/{path}"), body).await;
        assert_eq!((status, got["code"].as_str()), (StatusCode::FORBIDDEN, Some("session_required")), "{method} {path}: {got}");
    }
}
