//! App shelf, installs and vendor records (plan v3 lane 9) against a test
//! schema with migrations 085 and 161. The dev token is the caller (DEV_USER).

use axum::http::StatusCode;
use http_body_util::BodyExt;
use tower::ServiceExt;

use super::*;
use crate::routes::test_support::{authed_request, test_state, MockGateway, DEV_USER};

async fn setup() -> Arc<ApiState> {
    let state = test_state(Arc::new(MockGateway::new(None, vec![]))).await;
    // pg_trgm may already live in public on a shared test database.
    // Only migration setup can see it. Route queries stay schema-isolated.
    let mut setup_tx = state.db.begin().await.unwrap();
    sqlx::query("SELECT set_config('search_path', quote_ident(current_schema()) || ', public', true)")
        .execute(&mut *setup_tx).await.unwrap();
    for sql in [
        include_str!("../../migrations_pg/085_artifacts_v2.sql"),
        include_str!("../../migrations_pg/145_account_prefs.sql"),
        include_str!("../../migrations_pg/161_apps_mcp_2026.sql"),
        include_str!("../../migrations_pg/184_delivery.sql"),
        include_str!("../../migrations_pg/191_private_app_releases.sql"),
    ] {
        sqlx::raw_sql(sql).execute(&mut *setup_tx).await.expect("migration");
    }
    setup_tx.commit().await.unwrap();
    sqlx::query("DELETE FROM app_installs WHERE user_id = $1").bind(DEV_USER).execute(&state.db).await.unwrap();
    sqlx::query("DELETE FROM vendor_apps WHERE owner_user_id = $1").bind(DEV_USER).execute(&state.db).await.unwrap();
    state
}

fn dev_token_on() -> std::sync::MutexGuard<'static, ()> {
    use crate::auth::dev_token::{ALLOW_DEV_TOKEN_ENV, DEV_TOKEN_ENV_LOCK};
    let g = DEV_TOKEN_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    std::env::set_var(ALLOW_DEV_TOKEN_ENV, "true");
    g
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

async fn seed_app(db: &sqlx::PgPool, snapshot: Value) -> String {
    let id = format!("art_{}", uuid::Uuid::new_v4().simple());
    sqlx::query(
        "INSERT INTO artifacts (id, owner_id, kind, title, app_name, app_slug, app_permission_tier, \
                                app_install_scope, app_capability_snapshot, app_pinned_version) \
         VALUES ($1, $2, 'page', 'Demo', 'Demo app', $3, 'app', 'private', $4, 1)",
    )
    .bind(&id)
    .bind(DEV_USER)
    .bind(crate::routes::share_links::mint_label(16))
    .bind(snapshot)
    .execute(db)
    .await
    .unwrap();
    id
}

async fn seed_vendor(state: &Arc<ApiState>) -> String {
    let (status, v) = call(
        state,
        "POST",
        "/api/v1/vendor-apps",
        json!({ "connector_id": "conn1", "server_url": "https://mcp.example.com", "ui_resource": "ui://chart", "name": "Chart" }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{v}");
    v["id"].as_str().unwrap().to_string()
}

#[tokio::test]
#[serial_test::serial]
async fn shelf_returns_yours_and_servers() {
    let _g = dev_token_on();
    let state = setup().await;
    let art = seed_app(&state.db, json!({ "storage": true })).await;
    let vendor = seed_vendor(&state).await;

    let (status, shelf) = call(&state, "GET", "/api/v1/apps", Value::Null).await;
    assert_eq!(status, StatusCode::OK, "{shelf}");
    assert!(!shelf["servers"].as_array().unwrap().iter().any(|v|v["ref"]=="delivery"));
    let (status,_) = call(&state,"POST","/api/v1/apps/vendor/delivery/install",json!({"granted_tier":"app"})).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let mine = shelf["yours"].as_array().unwrap().iter().find(|r| r["ref"] == art).expect("own app on the shelf");
    assert_eq!(mine["kind"], "artifact");
    assert_eq!(mine["provenance"], "you");
    assert_eq!(mine["tier"], "app");
    assert_eq!(mine["installed"], false);
    let server = shelf["servers"].as_array().unwrap().iter().find(|r| r["ref"] == vendor).expect("vendor app listed");
    assert_eq!(server["provenance"], "server");

    let (_, listed) = call(&state, "GET", "/api/v1/vendor-apps", Value::Null).await;
    assert!(listed["apps"].as_array().unwrap().iter().any(|a| a["id"] == vendor));
}

#[tokio::test]
#[serial_test::serial]
async fn shelf_rows_carry_the_installers_granted_tier() {
    let _g = dev_token_on();
    let state = setup().await;
    let installed = seed_app(&state.db, json!({ "storage": true })).await;
    let loose = seed_app(&state.db, json!({ "storage": true })).await;
    let path = format!("/api/v1/apps/artifact/{installed}/install");
    let (status, _) = call(&state, "POST", &path, json!({ "granted_tier": "browser" })).await;
    assert_eq!(status, StatusCode::OK);

    let (_, shelf) = call(&state, "GET", "/api/v1/apps", Value::Null).await;
    let rows = shelf["yours"].as_array().unwrap();
    let on = rows.iter().find(|r| r["ref"] == installed).unwrap();
    assert_eq!(on["granted_tier"], "browser");
    let off = rows.iter().find(|r| r["ref"] == loose).unwrap();
    assert!(off["granted_tier"].is_null(), "{off}");
}

#[tokio::test]
#[serial_test::serial]
async fn vendor_install_at_full_is_refused() {
    let _g = dev_token_on();
    let state = setup().await;
    let vendor = seed_vendor(&state).await;
    let path = format!("/api/v1/apps/vendor/{vendor}/install");

    let (status, body) = call(&state, "POST", &path, json!({ "granted_tier": "full" })).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert_eq!(body["error"], "tier_not_allowed");

    let (status, ok) = call(&state, "POST", &path, json!({ "granted_tier": "app", "pinned": true })).await;
    assert_eq!(status, StatusCode::OK, "{ok}");
    assert_eq!(ok["needs_consent"], false);
    assert_eq!(ok["install"]["granted_tier"], "app");
    assert_eq!(ok["install"]["pinned"], true);
}

#[tokio::test]
#[serial_test::serial]
async fn reinstall_with_the_same_snapshot_needs_no_consent() {
    let _g = dev_token_on();
    let state = setup().await;
    let art = seed_app(&state.db, json!({ "storage": true })).await;
    let path = format!("/api/v1/apps/artifact/{art}/install");

    let (_, first) = call(&state, "POST", &path, json!({ "granted_tier": "app" })).await;
    assert_eq!(first["needs_consent"], false, "{first}");
    let (status, again) = call(&state, "POST", &path, json!({ "granted_tier": "app" })).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(again["needs_consent"], false, "{again}");
    assert_eq!(again["install"]["id"], first["install"]["id"]);

    // The app grows a capability: the reinstall asks again and writes nothing.
    sqlx::query("UPDATE artifacts SET app_capability_snapshot = $2 WHERE id = $1")
        .bind(&art)
        .bind(json!({ "storage": true, "ai": true }))
        .execute(&state.db)
        .await
        .unwrap();
    let (_, grown) = call(&state, "POST", &path, json!({ "granted_tier": "app" })).await;
    assert_eq!(grown["needs_consent"], true, "{grown}");
    assert_eq!(grown["added_capabilities"], json!(["ai"]));
    assert!(grown["install"].is_null());

    let (_, accepted) = call(&state, "POST", &path, json!({ "granted_tier": "app", "consent": true })).await;
    assert_eq!(accepted["needs_consent"], false, "{accepted}");

    let (status, _) = call(&state, "DELETE", &path, Value::Null).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
}

#[tokio::test]
#[serial_test::serial]
async fn shelf_rows_carry_slug_and_shared_provenance() {
    let _g = dev_token_on();
    let state = setup().await;
    let mine = seed_app(&state.db, json!({})).await;
    // Someone else's link app the caller installed.
    let other = format!("art_{}", uuid::Uuid::new_v4().simple());
    sqlx::query(
        "INSERT INTO artifacts (id, owner_id, kind, title, app_name, app_slug, app_permission_tier, \
                                app_install_scope, app_capability_snapshot, app_pinned_version, visibility) \
         VALUES ($1, 'someone_else', 'page', 'Theirs', 'Theirs', $2, 'browser', 'link', '{}', 1, 'link')",
    )
    .bind(&other)
    .bind(crate::routes::share_links::mint_label(16))
    .execute(&state.db)
    .await
    .unwrap();
    let path = format!("/api/v1/apps/artifact/{other}/install");
    let (status, body) = call(&state, "POST", &path, json!({ "granted_tier": "browser" })).await;
    assert_eq!(status, StatusCode::OK, "{body}");

    let (_, shelf) = call(&state, "GET", "/api/v1/apps", Value::Null).await;
    let rows = shelf["yours"].as_array().unwrap();
    let own = rows.iter().find(|r| r["ref"] == mine).unwrap();
    let theirs = rows.iter().find(|r| r["ref"] == other).unwrap();
    assert_eq!(own["provenance"], "you");
    assert_eq!(theirs["provenance"], "shared");
    assert_eq!(theirs["link"], format!("/app/{}", theirs["slug"].as_str().unwrap()));
    assert_eq!(own["slug"].as_str().unwrap().len(), 16);
    sqlx::query("DELETE FROM artifacts WHERE id = $1").bind(&other).execute(&state.db).await.unwrap();
}

#[tokio::test]
#[serial_test::serial]
async fn install_writes_granted_capabilities_as_an_array_of_names() {
    let _g = dev_token_on();
    let state = setup().await;
    let art = seed_app(
        &state.db,
        json!({ "storage": true, "ai": false, "connectors": [{ "connector": "gh", "tools": ["list"] }], "export_mcp": true }),
    )
    .await;
    let path = format!("/api/v1/apps/artifact/{art}/install");
    let (_, first) = call(&state, "POST", &path, json!({ "granted_tier": "app" })).await;
    assert_eq!(first["install"]["granted_capabilities"], json!(["connector:gh/list", "storage"]), "{first}");
    // The stored array covers the same snapshot: no second consent.
    let (_, again) = call(&state, "POST", &path, json!({ "granted_tier": "app" })).await;
    assert_eq!(again["needs_consent"], false, "{again}");
}

#[test]
fn crew_name_requires_one_unambiguous_active_workspace() {
    assert_eq!(crew_shelf_name(&["  North Depot ".into()]), "North Depot");
    assert_eq!(crew_shelf_name(&[" ".into()]), "Delivery crew");
    assert_eq!(crew_shelf_name(&["North".into(), "South".into()]), "Delivery crew");
}

#[tokio::test]
#[serial_test::serial]
async fn navigation_pin_never_changes_grants_or_version_lock() {
    let _g = dev_token_on();
    let state = setup().await;
    let vendor = seed_vendor(&state).await;
    let path = format!("/api/v1/apps/vendor/{vendor}");
    let nav = format!("{path}/navigation");
    let install = format!("{path}/install");
    assert_eq!(call(&state, "POST", &nav, json!({"pinned":true})).await.0, StatusCode::NOT_FOUND);
    assert_eq!(call(&state, "POST", &install, json!({"granted_tier":"browser","pinned":false})).await.0, StatusCode::OK);
    for pinned in [true, false, true] {
        assert_eq!(call(&state, "POST", &nav, json!({"pinned":pinned})).await.0, StatusCode::OK);
        let (_, shelf) = call(&state, "GET", "/api/v1/apps", Value::Null).await;
        let row = shelf["servers"].as_array().unwrap().iter().find(|r| r["ref"] == vendor).unwrap();
        assert_eq!(row["navigation_pinned"], pinned);
        assert_eq!(row["pinned"], false);
        assert_eq!(row["granted_tier"], "browser");
    }
    assert_eq!(call(&state, "DELETE", &install, Value::Null).await.0, StatusCode::NO_CONTENT);
    let (_, shelf) = call(&state, "GET", "/api/v1/apps", Value::Null).await;
    assert!(shelf["servers"].as_array().unwrap().iter().all(|r| r["navigation_pinned"] == false));
}

#[tokio::test]
#[serial_test::serial]
async fn owned_artifact_shortcut_does_not_install_the_app() {
    let _g = dev_token_on();
    let state = setup().await;
    let id = seed_app(&state.db, json!({ "storage": true })).await;
    let path = format!("/api/v1/apps/artifact/{id}/navigation");
    let (status, _) = call(&state, "POST", &path, json!({"pinned":true})).await;
    assert_eq!(status, StatusCode::OK);
    let (_, shelf) = call(&state, "GET", "/api/v1/apps", Value::Null).await;
    let row = shelf["yours"].as_array().unwrap().iter().find(|r| r["ref"] == id).unwrap();
    assert_eq!(row["navigation_pinned"], true);
    assert_eq!(row["installed"], false);
}

#[tokio::test]
async fn direct_grants_discover_without_install_and_expire_without_leaking() {
    let _g = dev_token_on();
    let state = setup().await;
    let id = seed_app(&state.db, json!({})).await;
    sqlx::query("UPDATE artifacts SET owner_id='other', visibility='people', app_install_scope='people', org_id='team' WHERE id=$1")
        .bind(&id).execute(&state.db).await.unwrap();
    let viewer = Caller { user_id: DEV_USER.into(), organization_id: Some("team".into()) };
    let rows = |email: Option<&'static str>| shelf_artifacts(&state, &viewer, email);
    assert!(!rows(None).await.unwrap().iter().any(|r| r.id == id));
    assert!(resolve(&state, &viewer, None, "artifact", &id).await.unwrap().is_none());
    sqlx::query("INSERT INTO artifact_shares (artifact_id, principal_type, principal_id, level, invited_by)
                 VALUES ($1,'email','viewer@example.com','view','other')")
        .bind(&id).execute(&state.db).await.unwrap();
    assert!(!rows(None).await.unwrap().iter().any(|r| r.id == id));
    let email = Some("viewer@example.com");
    assert!(rows(email).await.unwrap().iter().any(|r| r.id == id && !r.installed));
    sqlx::query("UPDATE artifact_shares SET expires_at=now()-interval '1 minute' WHERE artifact_id=$1")
        .bind(&id).execute(&state.db).await.unwrap();
    assert!(!rows(email).await.unwrap().iter().any(|r| r.id == id));
    sqlx::query("UPDATE artifact_shares SET accepted_at=now() WHERE artifact_id=$1")
        .bind(&id).execute(&state.db).await.unwrap();
    assert!(rows(email).await.unwrap().iter().any(|r| r.id == id));
    sqlx::query("INSERT INTO artifact_shares (artifact_id, principal_type, principal_id, level, invited_by)
                 VALUES ($1,'group','team','view','other')")
        .bind(&id).execute(&state.db).await.unwrap();
    assert!(rows(None).await.unwrap().iter().any(|r| r.id == id));
    sqlx::query("INSERT INTO artifact_shares (artifact_id, principal_type, principal_id, level, invited_by)
                 VALUES ($1,'user',$2,'view','other')")
        .bind(&id).bind(DEV_USER).execute(&state.db).await.unwrap();
    assert_eq!(rows(email).await.unwrap().iter().filter(|r| r.id == id).count(), 1);
    let (status, body) = call(&state, "GET", "/api/v1/apps", Value::Null).await;
    assert_eq!(status, StatusCode::OK);
    let row = body["yours"].as_array().unwrap().iter().find(|r| r["ref"] == id).unwrap();
    assert_eq!(row["provenance"], "shared");
    assert_eq!(row["installed"], false);
    let path = format!("/api/v1/apps/artifact/{id}/install");
    assert_eq!(call(&state, "POST", &path, json!({"granted_tier":"app"})).await.0, StatusCode::OK);
    sqlx::query("UPDATE artifacts SET visibility='private' WHERE id=$1").bind(&id).execute(&state.db).await.unwrap();
    assert!(!rows(email).await.unwrap().iter().any(|r| r.id == id));
    assert!(resolve(&state, &viewer, email, "artifact", &id).await.unwrap().is_none());
    sqlx::query("UPDATE artifacts SET visibility='people' WHERE id=$1").bind(&id).execute(&state.db).await.unwrap();
    sqlx::query("DELETE FROM artifact_shares WHERE artifact_id=$1").bind(&id).execute(&state.db).await.unwrap();
    assert!(!rows(email).await.unwrap().iter().any(|r| r.id == id));
    assert_eq!(call(&state, "POST", &path, json!({"granted_tier":"app"})).await.0, StatusCode::NOT_FOUND);
}
