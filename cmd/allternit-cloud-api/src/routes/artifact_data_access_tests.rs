//! Tests for "Who can reach this": the report has counts and names but no
//! values, only the owner sees it, only a person changes the rule, and
//! `owner` shuts everyone else out of shared storage on the page runtime and
//! the MCP edge.

use super::*;
use crate::routes::mcp_edge_apps::{
    AppsStore, ExportedApp, PgAppsStore, Relation, StorageOp, Tier,
};
use crate::routes::test_support::{test_state, MockGateway};
use axum::body::Body;
use axum::http::Request;
use http_body_util::BodyExt;
use tower::ServiceExt;

async fn setup() -> (Router, Arc<ApiState>) {
    let state = test_state(Arc::new(MockGateway::new(None, vec![]))).await;
    for sql in [
        include_str!("../../migrations_pg/085_artifacts_v2.sql"),
        include_str!("../../migrations_pg/161_apps_mcp_2026.sql"),
        "SELECT set_config('search_path',current_schema() || ',public',false)",
        include_str!("../../migrations_pg/184_delivery.sql"),
        "SELECT set_config('search_path',current_schema(),false)",
        include_str!("../../migrations_pg/192_hosted_app_updates.sql"),
        include_str!("../../migrations_pg/194_hosted_app_forms.sql"),
        include_str!("../../migrations_pg/195_service_requests.sql"),
        include_str!("../../migrations_pg/200_hosted_sites.sql"),
        include_str!("../../migrations_pg/210_artifact_data_rules.sql"),
    ] {
        sqlx::raw_sql(sql)
            .execute(&state.db)
            .await
            .expect("migration applies");
    }
    (super::super::routes().with_state(state.clone()), state)
}

async fn send(
    router: &Router,
    method: &str,
    path: &str,
    headers: &[(&str, &str)],
    body: Option<Value>,
) -> (StatusCode, Value) {
    let mut req = Request::builder()
        .method(method)
        .uri(path)
        .header("content-type", "application/json");
    for (name, value) in headers {
        req = req.header(*name, *value);
    }
    let body = body.map_or_else(Body::empty, |b| Body::from(b.to_string()));
    let response = router
        .clone()
        .oneshot(req.body(body).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

async fn as_user(
    router: &Router,
    user: &str,
    method: &str,
    path: &str,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let who = json!({ "id": user }).to_string();
    send(router, method, path, &[("x-test-caller", &who)], body).await
}

/// Alice's page with storage, shared with Bob.
async fn shared_page(router: &Router) -> String {
    let made = json!({ "kind": "page", "title": "Board", "body": "<h1>hi</h1>", "capabilities": { "storage": true } });
    let (status, body) = as_user(router, "alice", "POST", "/api/v2/artifacts", Some(made)).await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    let id = body["id"].as_str().unwrap().to_string();
    let sharing = json!({ "visibility": "people", "shares": [{ "principal_type": "user", "principal_id": "bob", "level": "edit" }] });
    let (status, body) = as_user(
        router,
        "alice",
        "PUT",
        &format!("/api/v2/artifacts/{id}/sharing"),
        Some(sharing),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    for user in ["alice", "bob"] {
        let consent = json!({ "capability": "storage_shared", "granted": true });
        let (status, _) = as_user(
            router,
            user,
            "PUT",
            &format!("/api/v2/artifact-runtime/{id}/consents"),
            Some(consent),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
    }
    id
}

fn access(id: &str) -> String {
    format!("/api/v2/artifacts/{id}/data-access")
}

async fn set(router: &Router, id: &str, action: &str, audience: &str) -> Value {
    let rule = json!({ "action": action, "audience": audience });
    let (status, body) = as_user(
        router,
        "alice",
        "PUT",
        &format!("{}/shared_data", access(id)),
        Some(rule),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    body
}

fn resource<'a>(report: &'a Value, id: &str) -> &'a Value {
    let list = report["resources"].as_array().unwrap();
    list.iter().find(|r| r["id"] == id).unwrap_or(&Value::Null)
}

#[tokio::test]
async fn the_report_has_counts_and_names_but_no_values() {
    let (router, _state) = setup().await;
    let id = shared_page(&router).await;
    for (user, key) in [
        ("alice", "board?scope=shared"),
        ("bob", "diary?scope=personal"),
    ] {
        let path = format!("/api/v2/artifact-runtime/{id}/storage/{key}");
        let (status, body) = as_user(
            &router,
            user,
            "PUT",
            &path,
            Some(json!({ "value": "s3cret-value" })),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
    }
    let (status, report) = as_user(&router, "alice", "GET", &access(&id), None).await;
    assert_eq!(status, StatusCode::OK, "{report}");
    assert_eq!(report["visibility"], "people");
    let shared = resource(&report, "shared_data");
    assert_eq!(
        (shared["read"].as_str(), shared["write"].as_str()),
        (Some("invited"), Some("invited"))
    );
    assert_eq!(
        (shared["entries"].as_i64(), shared["editable"].as_bool()),
        (Some(1), Some(true))
    );
    assert_eq!(shared["fields"], json!(["board"]));
    let personal = resource(&report, "personal_data");
    assert_eq!(
        (personal["read"].as_str(), personal["people"].as_i64()),
        (Some("self"), Some(1))
    );
    assert_eq!(
        personal["fields"],
        json!([]),
        "other people's key names stay theirs"
    );
    assert!(!report.to_string().contains("s3cret-value"));
    assert!(!report.to_string().contains("diary"));
    // No form and no site: no rows for them.
    assert_eq!(report["resources"].as_array().unwrap().len(), 2);
}

#[tokio::test]
async fn only_the_owner_sees_or_changes_it() {
    let (router, _state) = setup().await;
    let id = shared_page(&router).await;
    let rule = json!({ "action": "read", "audience": "invited" });
    let (_, missing) = as_user(&router, "bob", "GET", &access("art_missing"), None).await;
    for user in ["bob", "stranger"] {
        let (status, body) = as_user(&router, user, "GET", &access(&id), None).await;
        assert_eq!((status, &body), (StatusCode::NOT_FOUND, &missing), "{user}");
        let path = format!("{}/shared_data", access(&id));
        let (status, body) = as_user(&router, user, "PUT", &path, Some(rule.clone())).await;
        assert_eq!((status, &body), (StatusCode::NOT_FOUND, &missing), "{user}");
    }
    let (status, _) = send(&router, "GET", &access(&id), &[], None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn only_a_person_changes_the_rule() {
    let (router, _state) = setup().await;
    let id = shared_page(&router).await;
    let path = format!("{}/shared_data", access(&id));
    let rule = Some(json!({ "action": "read", "audience": "owner" }));
    let alice = json!({ "id": "alice" }).to_string();
    let agent = [
        ("x-test-caller", alice.as_str()),
        ("x-allternit-agent-id", "agent_1"),
    ];
    for headers in [
        &agent[..],
        &[("authorization", "Bearer alt_key")],
        &[("authorization", "Bearer allternit_runtime_x")],
    ] {
        let (status, body) = send(&router, "PUT", &path, headers, rule.clone()).await;
        assert_eq!(
            (status, body["code"].as_str()),
            (StatusCode::FORBIDDEN, Some("person_required")),
            "{headers:?}"
        );
    }
    let (status, _) = send(&router, "PUT", &path, &[], rule).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let (_, report) = as_user(&router, "alice", "GET", &access(&id), None).await;
    assert_eq!(
        resource(&report, "shared_data")["read"],
        "invited",
        "nothing changed"
    );
}

#[tokio::test]
async fn no_rule_opens_data_to_the_internet() {
    let (router, state) = setup().await;
    let id = shared_page(&router).await;
    for (resource, action, audience, code) in [
        ("shared_data", "read", "anyone", "invalid_rule"),
        ("shared_data", "read", "public", "invalid_rule"),
        ("shared_data", "admin", "owner", "invalid_rule"),
        ("personal_data", "read", "owner", "fixed_rule"),
        ("form_answers", "read", "invited", "fixed_rule"),
    ] {
        let body = json!({ "action": action, "audience": audience });
        let path = format!("{}/{resource}", access(&id));
        let (status, body) = as_user(&router, "alice", "PUT", &path, Some(body)).await;
        assert_eq!(
            (status, body["code"].as_str()),
            (StatusCode::UNPROCESSABLE_ENTITY, Some(code)),
            "{resource} {audience}"
        );
    }
    let direct = sqlx::query(
        "INSERT INTO artifact_data_rules (artifact_id, resource, action, audience) VALUES ($1, 'shared_data', 'read', 'anyone')",
    )
    .bind(&id)
    .execute(&state.db)
    .await;
    assert!(direct.is_err(), "the table refuses it too");
}

#[tokio::test]
async fn owner_only_shuts_the_page_runtime_for_invited_people() {
    let (router, _state) = setup().await;
    let id = shared_page(&router).await;
    let base = format!("/api/v2/artifact-runtime/{id}/storage");
    let key = format!("{base}/board?scope=shared");
    let value = |v: &str| Some(json!({ "value": v }));
    assert_eq!(
        as_user(&router, "bob", "PUT", &key, value("one")).await.0,
        StatusCode::OK,
        "no rule = as before"
    );

    set(&router, &id, "read", "owner").await;
    let report = set(&router, &id, "write", "owner").await;
    let shared = resource(&report, "shared_data");
    assert_eq!(
        (shared["read"].as_str(), shared["write"].as_str()),
        (Some("owner"), Some("owner"))
    );
    for (method, path, body, action) in [
        ("GET", key.clone(), None, "read"),
        ("GET", format!("{base}?scope=shared"), None, "read"),
        ("PUT", key.clone(), value("two"), "write"),
        ("DELETE", key.clone(), None, "write"),
    ] {
        let (status, body) = as_user(&router, "bob", method, &path, body).await;
        assert_eq!(
            (status, body["code"].as_str()),
            (StatusCode::FORBIDDEN, Some(OWNER_ONLY)),
            "{method} {path}"
        );
        assert_eq!(body["action"], action);
        assert!(!body.to_string().contains("one"));
    }
    // The owner still has it, unchanged, and Bob keeps his own keys.
    let (_, kept) = as_user(&router, "alice", "GET", &key, None).await;
    assert_eq!(kept["value"], "one");
    assert_eq!(
        as_user(&router, "alice", "PUT", &key, value("three"))
            .await
            .0,
        StatusCode::OK
    );
    let mine = format!("{base}/mine?scope=personal");
    assert_eq!(
        as_user(&router, "bob", "PUT", &mine, value("x")).await.0,
        StatusCode::OK
    );
    assert_eq!(
        as_user(&router, "bob", "GET", &mine, None).await.1["value"],
        "x"
    );
    assert_eq!(
        as_user(&router, "bob", "DELETE", &mine, None).await.0,
        StatusCode::NO_CONTENT
    );

    // Reading and writing are separate, and both can go back.
    set(&router, &id, "read", "invited").await;
    assert_eq!(
        as_user(&router, "bob", "GET", &key, None).await.1["value"],
        "three"
    );
    assert_eq!(
        as_user(&router, "bob", "PUT", &key, value("four")).await.0,
        StatusCode::FORBIDDEN
    );
    set(&router, &id, "write", "invited").await;
    assert_eq!(
        as_user(&router, "bob", "PUT", &key, value("four")).await.0,
        StatusCode::OK
    );
}

#[tokio::test]
async fn owner_only_shuts_the_mcp_edge_for_the_same_org() {
    let (router, state) = setup().await;
    let id = shared_page(&router).await;
    let store = PgAppsStore { state: &state };
    let app = |relation| ExportedApp {
        artifact_id: id.clone(),
        slug: "board".into(),
        name: "Board".into(),
        tier: Tier::App,
        snapshot: json!({ "storage": true, "export_mcp": true }),
        body_format: "text/html".into(),
        relation,
        grant: None,
    };
    let (scope, key) = (|| "shared".to_string(), || "board".to_string());
    let every = || {
        [
            StorageOp::Set {
                scope: scope(),
                key: key(),
                value: "one".into(),
            },
            StorageOp::Get {
                scope: scope(),
                key: key(),
            },
            StorageOp::List {
                scope: scope(),
                prefix: String::new(),
            },
            StorageOp::Delete {
                scope: scope(),
                key: key(),
            },
        ]
    };
    for op in every() {
        assert!(
            store
                .storage(&app(Relation::Org), "bob", op.clone())
                .await
                .is_ok(),
            "no rule = as before: {op:?}"
        );
    }
    set(&router, &id, "read", "owner").await;
    set(&router, &id, "write", "owner").await;
    for op in every() {
        assert!(
            store
                .storage(&app(Relation::Owner), "alice", op.clone())
                .await
                .is_ok(),
            "{op:?}"
        );
        for relation in [Relation::Org, Relation::Installed] {
            let refused = store
                .storage(&app(relation), "bob", op.clone())
                .await
                .unwrap_err();
            assert_eq!(refused.code, OWNER_ONLY, "{relation:?} {op:?}");
        }
    }
    let own = StorageOp::Set {
        scope: "user".into(),
        key: key(),
        value: "x".into(),
    };
    assert!(
        store.storage(&app(Relation::Org), "bob", own).await.is_ok(),
        "personal keys are unaffected"
    );
}

#[tokio::test]
async fn form_and_site_rows_say_who_can_send_and_read() {
    let (router, state) = setup().await;
    let id = shared_page(&router).await;
    let run = |sql: &'static str| {
        let (db, id) = (state.db.clone(), id.clone());
        async move { sqlx::query(sql).bind(id).execute(&db).await.unwrap() }
    };
    run("UPDATE artifacts SET app_slug = 'board', app_pinned_version = 1 WHERE id = $1").await;
    run(r#"INSERT INTO hosted_forms (artifact_id, handle, enabled, spec) VALUES ($1, 'board', true,
        '{"title":"T","intro":"I","forms":[{"key":"a","label":"Order","fields":[{"key":"n","label":"Name"},{"key":"p","label":"Phone"}]},
          {"key":"b","label":"Ask","fields":[{"key":"n","label":"Name"}]}]}')"#)
    .await;
    run(r#"INSERT INTO hosted_form_receipts (artifact_id, request_id, receipt, fingerprint, form_key, answers) VALUES
        ($1::text, '014a0278-fce6-40df-a2cc-7c0973779fb5', 'R1', 'f', 'a', '{"Name (n)":"Zelda"}'),
        ($1::text, '014a0278-fce6-40df-a2cc-7c0973779fb6', 'R2', 'f', 'a', NULL)"#)
    .await;
    run("INSERT INTO hosted_sites (artifact_id, owner_id, enabled, host) VALUES ($1, 'alice', true, 'site-abcdefghijklmnop')").await;

    let (_, report) = as_user(&router, "alice", "GET", &access(&id), None).await;
    let form = resource(&report, "form_answers");
    assert_eq!(
        (form["read"].as_str(), form["write"].as_str()),
        (Some("owner"), Some("anyone")),
        "{report}"
    );
    assert_eq!(
        (form["entries"].as_i64(), &form["fields"]),
        (Some(1), &json!(["Name", "Phone"]))
    );
    assert_eq!(form["editable"], false);
    assert!(!report.to_string().contains("Zelda"));
    // Shared with people, not by link: the site isn't really public.
    assert_eq!(resource(&report, "site")["read"], "owner");
    run("UPDATE artifacts SET visibility = 'link' WHERE id = $1").await;
    let (_, report) = as_user(&router, "alice", "GET", &access(&id), None).await;
    assert_eq!(resource(&report, "site")["read"], "anyone");
    run("UPDATE hosted_forms SET enabled = false WHERE artifact_id = $1").await;
    let (_, report) = as_user(&router, "alice", "GET", &access(&id), None).await;
    assert_eq!(resource(&report, "form_answers")["write"], "nobody");
}

/// A new file that touches app storage must be reviewed here first: ask
/// `shared_data_open` before any shared read or write, then add it.
#[test]
fn every_file_that_touches_app_storage_is_known() {
    fn walk(dir: &std::path::Path, found: &mut Vec<String>) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                walk(&path, found);
                continue;
            }
            let name = path.file_name().unwrap().to_string_lossy().to_string();
            if name.ends_with(".rs") && !name.ends_with("_tests.rs") {
                let source = std::fs::read_to_string(&path).unwrap();
                if source.contains("artifact_storage") {
                    found.push(name);
                }
            }
        }
    }
    let mut found = Vec::new();
    walk(
        &std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src"),
        &mut found,
    );
    found.sort();
    assert_eq!(
        found,
        [
            "account_erase.rs",        // deletes a leaving person's keys
            "app_captures.rs",         // the owner's personal keys
            "app_widgets.rs",          // the owner's personal keys
            "artifact_data_access.rs", // counts and key names, owner only
            "artifact_runtime.rs",     // asks the rule
            "mcp_edge_apps.rs",        // asks the rule
            "user_files.rs",           // byte counts
        ]
    );
    for personal in [
        include_str!("app_captures.rs"),
        include_str!("app_widgets.rs"),
    ] {
        assert!(
            !personal.contains("'shared'"),
            "shared storage needs the rule"
        );
    }
}
