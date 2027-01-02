//! Route tests for the artifacts v2 API (contract §3). Each test gets its
//! own Postgres schema (routes::test_support) with migrations 085, 109, 161,
//! 163, 166, 192 and 212 applied.
//! Clerk-session callers (org, role, email) are stood in for by the
//! test-only `x-test-caller` header; API-token and device-token callers go
//! through the real resolvers.

use super::*;
use crate::routes::test_support::{test_state, MockGateway};
use axum::body::Body;
use axum::http::Request;
use http_body_util::BodyExt;
use serde_json::json;
use tower::ServiceExt;

async fn setup() -> (Router, PgPool) {
    let state = test_state(Arc::new(MockGateway::new(None, vec![]))).await;
    sqlx::raw_sql(include_str!("../../migrations_pg/085_artifacts_v2.sql"))
        .execute(&state.db)
        .await
        .expect("085 applies");
    sqlx::raw_sql(include_str!("../../migrations_pg/109_artifact_library_archive.sql"))
        .execute(&state.db).await.expect("109 applies");
    sqlx::raw_sql(include_str!("../../migrations_pg/161_apps_mcp_2026.sql"))
        .execute(&state.db).await.expect("161 applies");
    sqlx::raw_sql(include_str!("../../migrations_pg/192_hosted_app_updates.sql")).execute(&state.db).await.unwrap();
    sqlx::raw_sql(include_str!("../../migrations_pg/212_app_update_mode.sql")).execute(&state.db).await.expect("212 applies");
    sqlx::raw_sql(include_str!("../../migrations_pg/166_plan_artifacts.sql"))
        .execute(&state.db).await.expect("166 applies");
    // cloud_skills: an app's skill_ref must name one of the publisher's skills.
    sqlx::raw_sql(&include_str!("../../migrations_pg/163_cloud_skills.sql").replace("public.", ""))
        .execute(&state.db).await.expect("163 applies");
    let db = state.db.clone();
    (routes().with_state(state), db)
}

/// A cloud skill `owner` owns, written straight into the table.
async fn seed_skill(db: &PgPool, owner: &str, name: &str, body: &str) {
    sqlx::query("INSERT INTO cloud_skills (id, owner_user_id, name, description, skill_md) VALUES ($1, $2, $3, $4, $5)")
        .bind(format!("skl_{owner}_{name}"))
        .bind(owner)
        .bind(name)
        .bind(format!("{name} skill"))
        .bind(format!("---\nname: {name}\ndescription: {name} skill\n---\n\n{body}\n"))
        .execute(db)
        .await
        .unwrap();
}

fn who(id: &str, org: Option<&str>, email: Option<&str>) -> Value {
    json!({ "id": id, "org_id": org, "email": email })
}

fn request(method: &str, path: &str, caller: Option<&Value>, body: Option<Value>) -> Request<Body> {
    let mut builder = Request::builder().method(method).uri(path);
    if let Some(caller) = caller {
        builder = builder.header("x-test-caller", caller.to_string());
    }
    match body {
        Some(body) => builder
            .header("content-type", "application/json")
            .body(Body::from(body.to_string()))
            .unwrap(),
        None => builder.body(Body::empty()).unwrap(),
    }
}

async fn send(router: &Router, req: Request<Body>) -> (StatusCode, Value) {
    let response = router.clone().oneshot(req).await.unwrap();
    let status = response.status();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    let body = if bytes.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&bytes).unwrap_or_else(|_| json!(String::from_utf8_lossy(&bytes)))
    };
    (status, body)
}

async fn call(router: &Router, method: &str, path: &str, caller: &Value, body: Option<Value>) -> (StatusCode, Value) {
    send(router, request(method, path, Some(caller), body)).await
}

async fn create(router: &Router, caller: &Value, kind: &str, title: &str) -> String {
    let (status, body) = call(
        router,
        "POST",
        "/api/v2/artifacts",
        caller,
        Some(json!({ "kind": kind, "title": title, "body": format!("{title} v1") })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    body["id"].as_str().unwrap().to_string()
}

async fn share(router: &Router, owner: &Value, id: &str, visibility: &str, shares: Value) -> (StatusCode, Value) {
    call(
        router,
        "PUT",
        &format!("/api/v2/artifacts/{id}/sharing"),
        owner,
        Some(json!({ "visibility": visibility, "shares": shares })),
    )
    .await
}

#[tokio::test]
async fn library_archive_is_per_viewer_and_preserves_access() {
    let (router, db) = setup().await;
    let owner = who("archive_owner", Some("org_archive"), None);
    let viewer = who("archive_viewer", Some("org_archive"), None);
    let outsider = who("archive_outsider", None, None);
    let id = create(&router, &owner, "doc", "Keep this document").await;
    let (status, _) = share(&router, &owner, &id, "org", json!([])).await;
    assert_eq!(status, StatusCode::OK);
    let library = format!("/api/v2/artifacts/{id}/library");
    for _ in 0..2 {
        let (status, _) = call(&router, "PUT", &library, &viewer, Some(json!({"archived": true}))).await;
        assert_eq!(status, StatusCode::NO_CONTENT, "archive is idempotent and available to viewers");
    }
    let (status, saved) = call(&router, "GET", "/api/v2/artifacts", &viewer, None).await;
    assert_eq!(status, StatusCode::OK);
    assert!(saved["items"].as_array().unwrap().is_empty());
    let (_, archived) = call(&router, "GET", "/api/v2/artifacts?archived=true&q=Keep&kind=doc", &viewer, None).await;
    assert_eq!(archived["items"][0]["id"], json!(id));
    assert_eq!(archived["archive_supported"], json!(true));
    let (_, owner_saved) = call(&router, "GET", "/api/v2/artifacts", &owner, None).await;
    assert_eq!(owner_saved["items"][0]["id"], json!(id));
    let (status, _) = call(&router, "GET", &format!("/api/v2/artifacts/{id}"), &viewer, None).await;
    assert_eq!(status, StatusCode::OK, "archiving does not revoke read access");
    let (status, _) = call(&router, "PUT", &library, &outsider, Some(json!({"archived": true}))).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = call(&router, "PUT", &library, &viewer, Some(json!({"archived": false}))).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (_, restored) = call(&router, "GET", "/api/v2/artifacts", &viewer, None).await;
    assert_eq!(restored["items"][0]["id"], json!(id));
    // Revoking the share also hides an archived copy; the archive is never an access grant.
    call(&router, "PUT", &library, &viewer, Some(json!({"archived": true}))).await;
    share(&router, &owner, &id, "private", json!([])).await;
    let (_, revoked) = call(&router, "GET", "/api/v2/artifacts?archived=true", &viewer, None).await;
    assert!(revoked["items"].as_array().unwrap().is_empty());
    call(&router, "DELETE", &format!("/api/v2/artifacts/{id}"), &owner, None).await;
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM artifact_library_archives WHERE artifact_id = $1")
        .bind(&id).fetch_one(&db).await.unwrap();
    assert_eq!(count, 0, "delete cascades to library metadata");
}

#[tokio::test]
async fn library_archive_authenticates_and_validates_the_request() {
    let (router, _) = setup().await;
    let owner = who("archive_owner", None, None);
    let id = create(&router, &owner, "doc", "Archive validation").await;
    let path = format!("/api/v2/artifacts/{id}/library");
    let (status, _) = send(&router, request("PUT", &path, None, Some(json!({"archived": true})))).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    for body in [json!({}), json!({"archived": "true"}), json!({"archived": true, "user_id": "someone_else"})] {
        let (status, _) = call(&router, "PUT", &path, &owner, Some(body)).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
    }
}

#[tokio::test]
async fn every_endpoint_requires_authentication() {
    let (router, _db) = setup().await;
    for (method, path) in [
        ("GET", "/api/v2/artifacts"),
        ("POST", "/api/v2/artifacts"),
        ("GET", "/api/v2/artifacts/art_x"),
        ("PATCH", "/api/v2/artifacts/art_x"),
        ("DELETE", "/api/v2/artifacts/art_x"),
        ("GET", "/api/v2/artifacts/art_x/versions"),
        ("POST", "/api/v2/artifacts/art_x/versions"),
        ("GET", "/api/v2/artifacts/art_x/versions/1"),
        ("GET", "/api/v2/artifacts/art_x/sharing"),
        ("PUT", "/api/v2/artifacts/art_x/sharing"),
        ("GET", "/api/v2/org/artifact-settings"),
        ("PUT", "/api/v2/org/artifact-settings"),
    ] {
        let body = (method != "GET" && method != "DELETE").then(|| json!({}));
        let (status, _) = send(&router, request(method, path, None, body)).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{method} {path} must require auth");
    }
}

#[tokio::test]
async fn create_get_list_and_idempotent_create() {
    let (router, _db) = setup().await;
    let alice = who("u_alice", None, Some("alice@example.com"));
    let bob = who("u_bob", None, None);

    let (status, created) = call(
        &router,
        "POST",
        "/api/v2/artifacts",
        &alice,
        Some(json!({
            "kind": "diagram", "title": "Flow", "icon": "chart",
            "body": "graph TD; A-->B", "origin": {"surface": "chat", "session_id": "s1"}
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    let id = created["id"].as_str().unwrap().to_string();
    assert!(id.starts_with("art_") && id.len() == 30, "{id}");
    assert_eq!(created["my_access"], "owner");
    assert_eq!(created["runtime_version"], 2);
    assert_eq!(created["visibility"], "private");
    assert_eq!(created["current_version"], 1);
    assert_eq!(created["version"]["body"], "graph TD; A-->B");
    assert_eq!(created["version"]["body_format"], "text/vnd.mermaid", "kind default");
    assert_eq!(created["version"]["author_id"], "u_alice");

    let (status, got) = call(&router, "GET", &format!("/api/v2/artifacts/{id}"), &alice, None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(got["title"], "Flow");
    assert_eq!(got["origin"]["session_id"], "s1", "owner sees the full origin");

    // Bob can't see it (404, not 403).
    let (status, _) = call(&router, "GET", &format!("/api/v2/artifacts/{id}"), &bob, None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    // List + filters + pagination.
    create(&router, &alice, "code", "Script").await;
    create(&router, &alice, "page", "Landing").await;
    create(&router, &bob, "page", "Bob's page").await;
    let (_, list) = call(&router, "GET", "/api/v2/artifacts", &alice, None).await;
    let titles: Vec<_> = list["items"].as_array().unwrap().iter().map(|i| i["title"].clone()).collect();
    assert_eq!(titles, [json!("Landing"), json!("Script"), json!("Flow")], "newest first, own only");
    let (_, list) = call(&router, "GET", "/api/v2/artifacts?kind=code", &alice, None).await;
    assert_eq!(list["items"].as_array().unwrap().len(), 1);
    let (_, list) = call(&router, "GET", "/api/v2/artifacts?q=flo", &alice, None).await;
    assert_eq!(list["items"][0]["id"], json!(id));
    let (_, list) = call(&router, "GET", "/api/v2/artifacts?origin=chat", &alice, None).await;
    assert_eq!(list["items"].as_array().unwrap().len(), 1);
    let (_, page1) = call(&router, "GET", "/api/v2/artifacts?limit=2", &alice, None).await;
    assert_eq!(page1["items"].as_array().unwrap().len(), 2);
    let cursor = page1["next_cursor"].as_str().unwrap();
    let (_, page2) = call(&router, "GET", &format!("/api/v2/artifacts?limit=2&cursor={cursor}"), &alice, None).await;
    assert_eq!(page2["items"].as_array().unwrap().len(), 1);
    assert_eq!(page2["items"][0]["title"], "Flow");
    assert!(page2["next_cursor"].is_null());
    let (status, _) = call(&router, "GET", "/api/v2/artifacts?scope=everyone", &alice, None).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    // Idempotent create with a client id; someone else's id is a conflict.
    let legacy = json!({
        "id": "art_legacy_canvas_42", "kind": "page", "title": "Old canvas", "body": "<p>hi</p>",
        "runtime_version": 1, "origin": {"legacy_source": "canvas", "legacy_id": "42"}
    });
    let (status, first) = call(&router, "POST", "/api/v2/artifacts", &alice, Some(legacy.clone())).await;
    assert_eq!(status, StatusCode::CREATED, "{first}");
    assert_eq!(first["runtime_version"], 1);
    let (status, again) = call(&router, "POST", "/api/v2/artifacts", &alice, Some(legacy.clone())).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(again["id"], "art_legacy_canvas_42");
    assert_eq!(again["current_version"], 1);
    let (status, body) = call(&router, "POST", "/api/v2/artifacts", &bob, Some(legacy)).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(body["code"], "id_conflict");

    // Legacy needs origin.legacy_source; bad ids are refused.
    let (status, body) = call(
        &router, "POST", "/api/v2/artifacts", &alice,
        Some(json!({"kind": "page", "title": "x", "body": "", "runtime_version": 1})),
    ).await;
    assert_eq!((status, body["code"].clone()), (StatusCode::UNPROCESSABLE_ENTITY, json!("legacy_source_required")));
    let (status, _) = call(
        &router, "POST", "/api/v2/artifacts", &alice,
        Some(json!({"id": "doc/../x", "kind": "page", "title": "x", "body": ""})),
    ).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
}

#[tokio::test]
async fn access_matrix_and_version_visibility() {
    let (router, _db) = setup().await;
    let owner = who("u_owner", Some("org_a"), Some("owner@a.com"));
    let editor = who("u_editor", Some("org_a"), None);
    let commenter = who("u_commenter", Some("org_a"), None);
    let viewer = who("u_viewer", Some("org_z"), Some("viewer@z.com"));
    let member = who("u_member", Some("org_a"), None);
    let stranger = who("u_stranger", Some("org_z"), None);
    let id = create(&router, &owner, "page", "Plan").await;
    let path = format!("/api/v2/artifacts/{id}");

    // Org allows outside invites so the email share is accepted.
    let admin = json!({"id": "u_owner", "org_id": "org_a", "org_role": "org:admin"});
    let (status, _) = call(&router, "PUT", "/api/v2/org/artifact-settings", &admin, Some(json!({"outside_invites": true}))).await;
    assert_eq!(status, StatusCode::OK);
    let (status, body) = share(
        &router, &owner, &id, "people",
        json!([
            {"principal_type": "user", "principal_id": "u_editor", "level": "edit"},
            {"principal_type": "user", "principal_id": "u_commenter", "level": "comment"},
            {"principal_type": "email", "principal_id": "Viewer@Z.com", "level": "view"},
        ]),
    ).await;
    assert_eq!(status, StatusCode::OK, "{body}");

    for (caller, expected) in [
        (&owner, Some("owner")),
        (&editor, Some("edit")),
        (&commenter, Some("comment")),
        (&viewer, Some("view")),
        (&member, None),
        (&stranger, None),
    ] {
        let (status, body) = call(&router, "GET", &path, caller, None).await;
        match expected {
            Some(level) => {
                assert_eq!(status, StatusCode::OK, "{caller}");
                assert_eq!(body["my_access"], level, "{caller}");
            }
            None => assert_eq!(status, StatusCode::NOT_FOUND, "{caller}"),
        }
    }

    // Edit actions.
    let (status, body) = call(&router, "PATCH", &path, &editor, Some(json!({"title": "Plan v2"}))).await;
    assert_eq!((status, body["title"].clone()), (StatusCode::OK, json!("Plan v2")));
    let (status, _) = call(&router, "PATCH", &path, &commenter, Some(json!({"title": "nope"}))).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = call(&router, "POST", &format!("{path}/versions"), &commenter, Some(json!({"base_version": 1, "body": "x"}))).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = call(&router, "PATCH", &path, &stranger, Some(json!({"title": "nope"}))).await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    // Owner-only actions are 403 for editors (rule 6).
    for (method, p, body) in [
        ("PATCH", path.clone(), Some(json!({"shared_version": 1}))),
        ("PATCH", path.clone(), Some(json!({"capabilities": {"storage": true}}))),
        ("DELETE", path.clone(), None),
        ("GET", format!("{path}/sharing"), None),
        ("PUT", format!("{path}/sharing"), Some(json!({"visibility": "private"}))),
    ] {
        let (status, _) = call(&router, method, &p, &editor, body).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{method} {p}");
    }

    // Versions: owner pins v1 as the shared version, then saves v2.
    let (status, _) = call(&router, "POST", &format!("{path}/versions"), &editor, Some(json!({"base_version": 1, "body": "Plan v2 body", "author": "assistant"}))).await;
    assert_eq!(status, StatusCode::CREATED);
    let (status, _) = call(&router, "PATCH", &path, &owner, Some(json!({"shared_version": 1}))).await;
    assert_eq!(status, StatusCode::OK);
    let (_, as_viewer) = call(&router, "GET", &path, &viewer, None).await;
    assert_eq!(as_viewer["version"]["version"], 1);
    let (_, as_editor) = call(&router, "GET", &path, &editor, None).await;
    assert_eq!(as_editor["version"]["version"], 2);
    assert_eq!(as_editor["version"]["author_id"], "assistant");
    let (_, versions) = call(&router, "GET", &format!("{path}/versions"), &viewer, None).await;
    assert_eq!(versions["items"].as_array().unwrap().len(), 1);
    let (_, versions) = call(&router, "GET", &format!("{path}/versions"), &editor, None).await;
    assert_eq!(versions["items"].as_array().unwrap().len(), 2);
    let (status, _) = call(&router, "GET", &format!("{path}/versions/2"), &viewer, None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, v1) = call(&router, "GET", &format!("{path}/versions/1"), &viewer, None).await;
    assert_eq!((status, v1["body"].clone()), (StatusCode::OK, json!("Plan v1")));
    let (status, _) = call(&router, "PATCH", &path, &owner, Some(json!({"shared_version": 9}))).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    // Non-owners see a trimmed origin.
    let (_, as_editor) = call(&router, "GET", &path, &editor, None).await;
    assert!(as_editor["origin"].as_object().unwrap().is_empty());

    // The outside invite was accepted on first open.
    let (_, sharing) = call(&router, "GET", &format!("{path}/sharing"), &owner, None).await;
    let email_row = sharing["shares"].as_array().unwrap().iter().find(|s| s["principal_type"] == "email").unwrap().clone();
    assert_eq!(email_row["principal_id"], "viewer@z.com");
    assert!(email_row["accepted_at"].is_string() && email_row["expires_at"].is_null(), "{email_row}");

    // Org visibility: same-org members get view; listed under scope=shared.
    let (status, _) = share(&router, &owner, &id, "org", json!([{"principal_type": "user", "principal_id": "u_editor", "level": "edit"}])).await;
    assert_eq!(status, StatusCode::OK);
    let (status, body) = call(&router, "GET", &path, &member, None).await;
    assert_eq!((status, body["my_access"].clone()), (StatusCode::OK, json!("view")));
    let (status, _) = call(&router, "GET", &path, &stranger, None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = call(&router, "GET", &path, &commenter, None).await;
    assert_eq!(status, StatusCode::OK, "commenter's row was dropped but org view remains");
    let (_, shared) = call(&router, "GET", "/api/v2/artifacts?scope=shared", &member, None).await;
    assert_eq!(shared["items"][0]["id"], json!(id));
    let (_, mine) = call(&router, "GET", "/api/v2/artifacts?scope=mine", &member, None).await;
    assert!(mine["items"].as_array().unwrap().is_empty());
    let (_, shared) = call(&router, "GET", "/api/v2/artifacts?scope=shared", &stranger, None).await;
    assert!(shared["items"].as_array().unwrap().is_empty());

    // Group share: the whole of another org.
    let (status, _) = share(&router, &owner, &id, "people", json!([{"principal_type": "group", "principal_id": "org_z", "level": "comment"}])).await;
    assert_eq!(status, StatusCode::OK);
    let (_, body) = call(&router, "GET", &path, &stranger, None).await;
    assert_eq!(body["my_access"], "comment");
    let (status, _) = call(&router, "GET", &path, &member, None).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "org view ended with visibility people");

    // Delete: owner only, permanent.
    let (status, _) = call(&router, "DELETE", &path, &owner, None).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, _) = call(&router, "GET", &path, &owner, None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn stale_append_is_409_with_current_version() {
    let (router, _db) = setup().await;
    let alice = who("u_alice", None, None);
    let id = create(&router, &alice, "code", "main.rs").await;
    let path = format!("/api/v2/artifacts/{id}/versions");
    let (status, body) = call(&router, "POST", &path, &alice, Some(json!({"base_version": 1, "body": "fn main() {}", "meta": {"language": "rust"}}))).await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    assert_eq!(body["current_version"], 2);
    assert_eq!(body["version"]["body_format"], "text/plain", "carried from v1");
    assert_eq!(body["version"]["meta"]["language"], "rust");
    let (status, body) = call(&router, "POST", &path, &alice, Some(json!({"base_version": 1, "body": "stale"}))).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(body["code"], "stale_version");
    assert_eq!(body["current_version"], 2);
    let (_, versions) = call(&router, "GET", &path, &alice, None).await;
    assert_eq!(versions["items"].as_array().unwrap().len(), 2);
}

#[tokio::test]
async fn body_over_16_mib_is_413() {
    let (router, _db) = setup().await;
    let alice = who("u_alice", None, None);
    let big = "x".repeat(MAX_BODY_BYTES + 1);
    let (status, body) = call(&router, "POST", "/api/v2/artifacts", &alice, Some(json!({"kind": "code", "title": "big", "body": big}))).await;
    assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE);
    assert_eq!(body["code"], "body_too_large");
}

#[tokio::test]
async fn link_sharing_and_public_route() {
    let (router, _db) = setup().await;
    let alice = who("u_alice", None, None);
    let id = create(&router, &alice, "page", "Public page").await;
    let public = format!("/api/v2/public/artifacts/{id}");

    let (status, _) = send(&router, request("GET", &public, None, None)).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "private until shared");
    let (status, sharing) = share(&router, &alice, &id, "link", json!([])).await;
    assert_eq!(status, StatusCode::OK, "{sharing}");
    assert!(sharing["link_url"].as_str().unwrap().ends_with(&id));
    assert_eq!(sharing["policy"]["link_allowed"], true);
    let (status, body) = send(&router, request("GET", &public, None, None)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["body"], "Public page v1");
    assert_eq!(body["kind"], "page");
    // A link doesn't give signed-in strangers access through the private API.
    let (status, _) = call(&router, "GET", &format!("/api/v2/artifacts/{id}"), &who("u_x", None, None), None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    // AI/connectors can't be turned on while link-shared ...
    let (status, body) = call(&router, "PATCH", &format!("/api/v2/artifacts/{id}"), &alice, Some(json!({"capabilities": {"ai": true}}))).await;
    assert_eq!((status, body["code"].clone()), (StatusCode::UNPROCESSABLE_ENTITY, json!("link_not_allowed")));
    // ... and an artifact that uses them can't be link-shared.
    let ai = create(&router, &alice, "page", "AI page").await;
    let (status, _) = call(&router, "PATCH", &format!("/api/v2/artifacts/{ai}"), &alice, Some(json!({"capabilities": {"ai": true}}))).await;
    assert_eq!(status, StatusCode::OK);
    let (status, body) = share(&router, &alice, &ai, "link", json!([])).await;
    assert_eq!((status, body["code"].clone()), (StatusCode::UNPROCESSABLE_ENTITY, json!("link_not_allowed")));
    let conn = create(&router, &alice, "page", "Connector page").await;
    call(&router, "PATCH", &format!("/api/v2/artifacts/{conn}"), &alice, Some(json!({"capabilities": {"connectors": [{"connector": "github", "tools": ["list_issues"]}]}}))).await;
    let (status, _) = share(&router, &alice, &conn, "link", json!([])).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);

    // Org artifact: link needs the org's external sharing (admin only).
    let member = who("u_m", Some("org_a"), None);
    let admin = json!({"id": "u_admin", "org_id": "org_a", "org_role": "admin"});
    let org_page = create(&router, &member, "page", "Org page").await;
    let (status, body) = share(&router, &member, &org_page, "link", json!([])).await;
    assert_eq!((status, body["code"].clone()), (StatusCode::UNPROCESSABLE_ENTITY, json!("link_not_allowed")));
    let (status, _) = call(&router, "PUT", "/api/v2/org/artifact-settings", &member, Some(json!({"external_sharing": true}))).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "members can't change org settings");
    let (status, settings) = call(&router, "PUT", "/api/v2/org/artifact-settings", &admin, Some(json!({"external_sharing": true}))).await;
    assert_eq!(status, StatusCode::OK, "{settings}");
    assert_eq!(settings["external_sharing"], true);
    assert_eq!(settings["updated_by"], "u_admin");
    let (status, _) = share(&router, &member, &org_page, "link", json!([])).await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = send(&router, request("GET", &format!("/api/v2/public/artifacts/{org_page}"), None, None)).await;
    assert_eq!(status, StatusCode::OK);
    // Turning external sharing off closes existing links at once.
    call(&router, "PUT", "/api/v2/org/artifact-settings", &admin, Some(json!({"external_sharing": false}))).await;
    let (status, _) = send(&router, request("GET", &format!("/api/v2/public/artifacts/{org_page}"), None, None)).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    // ... unless the artifact is individually allowed.
    call(&router, "PUT", "/api/v2/org/artifact-settings", &admin, Some(json!({"allowed_external": [org_page]}))).await;
    let (status, _) = send(&router, request("GET", &format!("/api/v2/public/artifacts/{org_page}"), None, None)).await;
    assert_eq!(status, StatusCode::OK);
    let (_, got) = call(&router, "GET", "/api/v2/org/artifact-settings", &member, None).await;
    assert_eq!(got["allowed_external"], json!([org_page]));
    assert_eq!(got["can_edit"], false);
}

#[tokio::test]
async fn sharing_rules() {
    let (router, _db) = setup().await;
    let alice = who("u_alice", None, None);
    let doc = create(&router, &alice, "doc", "Doc").await;
    let (status, body) = share(&router, &alice, &doc, "people", json!([{"principal_type": "user", "principal_id": "u_b", "level": "comment"}])).await;
    assert_eq!((status, body["code"].clone()), (StatusCode::UNPROCESSABLE_ENTITY, json!("doc_level_not_allowed")));
    let (status, body) = share(&router, &alice, &doc, "people", json!([{"principal_type": "email", "principal_id": "b@x.com", "level": "view"}])).await;
    assert_eq!((status, body["code"].clone()), (StatusCode::UNPROCESSABLE_ENTITY, json!("doc_email_not_allowed")));
    let (status, _) = share(&router, &alice, &doc, "people", json!([{"principal_type": "user", "principal_id": "u_b", "level": "edit"}])).await;
    assert_eq!(status, StatusCode::OK);

    let page = create(&router, &alice, "page", "Page").await;
    let fifty_one: Vec<Value> = (0..51)
        .map(|i| json!({"principal_type": "email", "principal_id": format!("p{i}@x.com"), "level": "view"}))
        .collect();
    let (status, body) = share(&router, &alice, &page, "people", json!(fifty_one)).await;
    assert_eq!((status, body["code"].clone()), (StatusCode::UNPROCESSABLE_ENTITY, json!("too_many_outside_invites")));
    let (status, body) = share(&router, &alice, &page, "people", json!(fifty_one[..50])).await;
    assert_eq!(status, StatusCode::OK);
    let expires = body["shares"][0]["expires_at"].as_str().expect("outside invite expires");
    let expires = DateTime::parse_from_rfc3339(expires).unwrap().with_timezone(&Utc);
    let days = (expires - Utc::now()).num_hours() as f64 / 24.0;
    assert!((29.9..=30.0).contains(&days), "expires in ~30 days, got {days}");
    let (status, body) = share(&router, &alice, &page, "private", json!([{"principal_type": "user", "principal_id": "u_b", "level": "view"}])).await;
    assert_eq!((status, body["code"].clone()), (StatusCode::UNPROCESSABLE_ENTITY, json!("private_has_no_shares")));
    let (status, body) = share(&router, &alice, &page, "org", json!([])).await;
    assert_eq!((status, body["code"].clone()), (StatusCode::UNPROCESSABLE_ENTITY, json!("org_required")));
    let (status, body) = share(&router, &alice, &page, "private", json!([])).await;
    assert_eq!(status, StatusCode::OK);
    assert!(body["shares"].as_array().unwrap().is_empty(), "private drops every share");

    // Orgs refuse outside invites unless the admin allows them.
    let member = who("u_m", Some("org_a"), None);
    let org_page = create(&router, &member, "page", "Org page").await;
    let (status, body) = share(&router, &member, &org_page, "people", json!([{"principal_type": "email", "principal_id": "b@x.com", "level": "view"}])).await;
    assert_eq!((status, body["code"].clone()), (StatusCode::UNPROCESSABLE_ENTITY, json!("outside_invites_not_allowed")));
    assert_eq!(body["code"], "outside_invites_not_allowed");
}

#[tokio::test]
async fn api_tokens_and_device_tokens_resolve_to_their_user() {
    let (router, db) = setup().await;
    for (token, user, perms) in [
        ("allternit_test_full", "u_token", r#"["*"]"#),
        ("allternit_test_inference", "u_token", r#"["inference"]"#),
    ] {
        sqlx::query("INSERT INTO api_tokens (id, token_hash, name, user_id, permissions) VALUES ($1, $2, 'test', $3, $4)")
            .bind(token)
            .bind(crate::auth::middleware::hash_api_token(token))
            .bind(user)
            .bind(perms)
            .execute(&db)
            .await
            .unwrap();
    }
    // The grace-window lookup reads these (migrations_pg/001 has them).
    sqlx::query("ALTER TABLE runtime_devices ADD COLUMN previous_credential_hash TEXT, ADD COLUMN previous_credential_expires_at TIMESTAMPTZ")
        .execute(&db)
        .await
        .unwrap();
    let device_token = "allternit_runtime_artifacts_test";
    sqlx::query(
        "INSERT INTO runtime_devices (id, user_id, name, status, credential_expires_at, credential_hash) \
         VALUES ('rt_art', 'u_device_owner', 'laptop', 'online', '2999-01-01', $1)",
    )
    .bind(crate::routes::runtime_pairing::sha256_hex(device_token.as_bytes()))
    .execute(&db)
    .await
    .unwrap();

    let bearer = |method: &str, path: &str, token: &str, body: Option<Value>| {
        let mut req = request(method, path, None, body);
        req.headers_mut().insert(header::AUTHORIZATION, HeaderValue::from_str(&format!("Bearer {token}")).unwrap());
        req
    };
    let new = json!({"kind": "code", "title": "t", "body": "x"});
    let (status, body) = send(&router, bearer("POST", "/api/v2/artifacts", "allternit_test_full", Some(new.clone()))).await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    assert_eq!(body["owner"]["id"], "u_token");
    let (status, _) = send(&router, bearer("GET", "/api/v2/artifacts", "allternit_test_inference", None)).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "tokens need the compute scope");

    let (status, body) = send(&router, bearer("POST", "/api/v2/artifacts", device_token, Some(new))).await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    assert_eq!(body["owner"]["id"], "u_device_owner");
    let id = body["id"].as_str().unwrap().to_string();
    let (status, body) = send(&router, bearer("GET", &format!("/api/v2/artifacts/{id}"), device_token, None)).await;
    assert_eq!((status, body["my_access"].clone()), (StatusCode::OK, json!("owner")));
    let (status, _) = send(&router, bearer("GET", "/api/v2/artifacts", "allternit_runtime_wrong", None)).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    sqlx::query("UPDATE runtime_devices SET revoked_at = now() WHERE id = 'rt_art'").execute(&db).await.unwrap();
    let (status, _) = send(&router, bearer("GET", "/api/v2/artifacts", device_token, None)).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "revoked devices lose access");
}

#[tokio::test]
async fn make_an_app_mints_the_slug_once_and_the_public_record_reads_it() {
    let (router, db) = setup().await;
    let owner = who("u_app_owner", None, None);
    seed_skill(&db, "u_app_owner", "tips", "Split the bill.").await;
    let id = create(&router, &owner, "page", "Tip calculator").await;
    let app_path = format!("/api/v2/artifacts/{id}/app");

    let (status, body) = call(&router, "GET", &app_path, &owner, None).await;
    assert_eq!((status, body["app"].clone()), (StatusCode::OK, Value::Null), "not an app yet");

    let (status, made) = call(
        &router, "PUT", &app_path, &owner,
        Some(json!({"name": " Tips ", "icon": "calculator", "tier": "browser", "skill_ref": "skill://tips"})),
    ).await;
    assert_eq!(status, StatusCode::OK, "{made}");
    let slug = made["app"]["slug"].as_str().unwrap().to_string();
    assert_eq!(slug.len(), 16);
    assert!(slug.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit()), "{slug} is DNS-safe");
    assert_eq!(made["app"]["name"], "Tips");
    assert_eq!(made["app"]["pinned_version"], 1);
    assert_eq!(made["app"]["install_scope"], "private", "defaults to the artifact's visibility");
    assert_eq!(made["app"]["capability_snapshot"], json!({}));

    // Re-publishing keeps the slug and re-takes the capability snapshot.
    sqlx::query("UPDATE artifacts SET capabilities = '{\"storage\": true}' WHERE id = $1")
        .bind(&id).execute(&db).await.unwrap();
    let (status, again) = call(&router, "PUT", &app_path, &owner, Some(json!({"name": "Tips", "tier": "app", "pinned_version": 1}))).await;
    assert_eq!(status, StatusCode::OK, "{again}");
    assert_eq!(again["app"]["slug"], json!(slug), "the slug is minted once");
    assert_eq!(again["app"]["tier"], "app");
    assert_eq!(again["app"]["capability_snapshot"], json!({"storage": true}));

    let public = format!("/api/v2/public/apps/{slug}");
    let (status, _) = send(&router, request("GET", &public, None, None)).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "a private artifact's app is not public");
    let friend = who("u_app_friend", None, None);
    let (status, _) = share(&router, &owner, &id, "people",
        json!([{"principal_type": "user", "principal_id": "u_app_friend", "level": "view"}])).await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = send(&router, request("GET", &public, None, None)).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "a people app is not public");
    let (status, record) = send(&router, request("GET", &public, Some(&friend), None)).await;
    assert_eq!(status, StatusCode::OK, "{record}");
    assert_eq!(record["slug"], json!(slug));
    assert_eq!(record["name"], "Tips");
    assert_eq!(record["tier"], "app");
    assert_eq!(record["install"], false, "only browser-tier apps install from the record");
    assert!(record.get("body").is_none(), "the record never carries the artifact body");
    call(&router, "PUT", &app_path, &owner, Some(json!({"name": "Tips", "tier": "browser"}))).await;
    let (_, record) = send(&router, request("GET", &public, Some(&friend), None)).await;
    assert_eq!(record["install"], true);

    let (status, _) = send(&router, request("GET", "/api/v2/public/apps/nosuchapp0000000", None, None)).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = send(&router, request("GET", "/api/v2/public/apps/Bad.Slug", None, None)).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn app_skill_ref_must_resolve_for_the_publisher() {
    let (router, db) = setup().await;
    let owner = who("u_ref_owner", None, None);
    seed_skill(&db, "u_ref_owner", "tips", "Split the bill.").await;
    seed_skill(&db, "u_ref_other", "secret", "Not yours.").await;
    let id = create(&router, &owner, "page", "Ref check").await;
    let app_path = format!("/api/v2/artifacts/{id}/app");
    for bad in ["skill://nope", "skill://user/secret", "skill://secret/SKILL.md", "skill://app/x/tips", "skill://user/../tips"] {
        let (status, got) = call(&router, "PUT", &app_path, &owner, Some(json!({"name": "X", "tier": "browser", "skill_ref": bad}))).await;
        assert_eq!((status, got["error"].as_str()), (StatusCode::UNPROCESSABLE_ENTITY, Some("skill_ref_not_found")), "{bad} -> {got}");
    }
    for good in ["skill://user/tips", "skill://tips", "skill://user/tips/SKILL.md"] {
        let (status, got) = call(&router, "PUT", &app_path, &owner, Some(json!({"name": "X", "tier": "browser", "skill_ref": good}))).await;
        assert_eq!(status, StatusCode::OK, "{good} -> {got}");
        assert_eq!(got["app"]["skill_ref"], good);
    }
}

/// B sees A's app skill only through a live install; uninstall removes it;
/// a share-link install starts switched off, the owner's own install on.
#[tokio::test]
async fn app_skills_follow_live_installs() {
    use crate::routes::cloud_skills::PgSkillStore;
    use crate::routes::mcp_edge_skills::{available, read, resources, SkillCaller};
    let (router, db) = setup().await;
    let a = who("u_appsk_a", None, None);
    seed_skill(&db, "u_appsk_a", "tips", "A's tip steps.").await;
    let id = create(&router, &a, "page", "Tips app").await;
    let app_path = format!("/api/v2/artifacts/{id}/app");
    let publish = |scope: &str| json!({"name": "Tips", "tier": "browser", "install_scope": scope, "skill_ref": "skill://user/tips"});
    let (status, made) = call(&router, "PUT", &app_path, &a, Some(publish("people"))).await;
    assert_eq!(status, StatusCode::OK, "{made}");
    let slug = made["app"]["slug"].as_str().unwrap().to_string();
    let uri = format!("skill://app/{slug}/tips/SKILL.md");

    let store = PgSkillStore { db: &db };
    let b = SkillCaller { user_id: "u_appsk_b", personal: true };
    let uris = |list: Vec<Value>| list.iter().map(|r| r["uri"].as_str().unwrap().to_string()).collect::<Vec<_>>();
    assert!(!uris(resources(&store, &b).await).contains(&uri), "no install, not listed");
    assert!(read(&store, &b, &uri).await.is_none(), "no install, not readable");
    assert!(read(&store, &b, "skill://user/tips/SKILL.md").await.is_none(), "B never reads A's user skill");

    let install = |user: &'static str| {
        sqlx::query("INSERT INTO app_installs (id, user_id, app_kind, app_ref, granted_tier) VALUES ($1, $2, 'artifact', $3, 'browser')")
            .bind(format!("ain_{user}"))
            .bind(user)
            .bind(id.clone())
    };
    install("u_appsk_b").execute(&db).await.unwrap();
    assert!(uris(resources(&store, &b).await).contains(&uri), "the MCP edge lists it for the installer");
    let text = read(&store, &b, &uri).await.expect("installer reads the app skill").1;
    assert!(text.contains("name: tips") && text.contains("A's tip steps."), "{text}");
    assert!(read(&store, &b, "skill://user/tips/SKILL.md").await.is_none(), "the install grants the app copy only");
    let item = |list: Vec<Value>| list.into_iter().find(|i| i["uri"] == json!(uri));
    let got = item(available(&store, &b).await).expect("in available");
    assert_eq!((got["source"].as_str(), got["from"].as_str(), got["defaultEnabled"].as_bool()), (Some("app"), Some("Tips"), Some(true)));

    let (status, _) = call(&router, "PUT", &app_path, &a, Some(publish("link"))).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(item(available(&store, &b).await).unwrap()["defaultEnabled"], false, "a share-link install starts off");
    install("u_appsk_a").execute(&db).await.unwrap();
    let mine = SkillCaller { user_id: "u_appsk_a", personal: true };
    assert_eq!(item(available(&store, &mine).await).unwrap()["defaultEnabled"], true, "the owner's own app stays on");

    sqlx::query("DELETE FROM app_installs WHERE user_id = 'u_appsk_b'").execute(&db).await.unwrap();
    assert!(item(available(&store, &b).await).is_none(), "uninstall removes it");
    assert!(read(&store, &b, &uri).await.is_none());
}

#[tokio::test]
async fn only_the_owner_makes_an_app_and_fields_are_checked() {
    let (router, _db) = setup().await;
    let owner = who("u_app_owner2", None, None);
    let editor = who("u_app_editor", None, None);
    let outsider = who("u_app_outsider", None, None);
    let id = create(&router, &owner, "page", "Owner only").await;
    share(&router, &owner, &id, "people", json!([{"principal_type": "user", "principal_id": "u_app_editor", "level": "edit"}])).await;
    let app_path = format!("/api/v2/artifacts/{id}/app");
    let good = json!({"name": "Mine", "tier": "browser"});

    let (status, _) = call(&router, "PUT", &app_path, &editor, Some(good.clone())).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = call(&router, "PUT", &app_path, &outsider, Some(good.clone())).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = call(&router, "GET", &app_path, &editor, None).await;
    assert_eq!(status, StatusCode::OK, "anyone who can see the artifact sees its app package");
    let (status, _) = send(&router, request("PUT", &app_path, None, Some(good))).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    for (body, code) in [
        (json!({"name": "", "tier": "browser"}), "invalid_app_name"),
        (json!({"name": "X", "tier": "admin"}), "invalid_tier"),
        (json!({"name": "X", "tier": "app", "install_scope": "world"}), "invalid_install_scope"),
        (json!({"name": "X", "tier": "app", "tools": {"a": 1}}), "invalid_tools"),
        (json!({"name": "X", "tier": "app", "skill_ref": "https://x"}), "invalid_skill_ref"),
        (json!({"name": "X", "tier": "app", "pinned_version": 2}), "invalid_pinned_version"),
    ] {
        let (status, got) = call(&router, "PUT", &app_path, &owner, Some(body.clone())).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body} -> {got}");
        assert_eq!(got["error"], code, "{got}");
    }
    let (status, _) = call(&router, "PUT", &app_path, &owner, Some(json!({"name": "X", "tier": "app", "owner": "me"}))).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "unknown fields are refused");
}

#[tokio::test]
async fn put_app_accepts_export_mcp_and_keeps_it_when_omitted() {
    let (router, db) = setup().await;
    let owner = who("u_app_export_mcp", None, None);
    let id = create(&router, &owner, "page", "Exports").await;
    let app_path = format!("/api/v2/artifacts/{id}/app");
    sqlx::query("UPDATE artifacts SET capabilities = '{\"storage\": true}' WHERE id = $1")
        .bind(&id).execute(&db).await.unwrap();

    let (status, made) = call(&router, "PUT", &app_path, &owner,
        Some(json!({"name": "Exports", "tier": "app", "export_mcp": true}))).await;
    assert_eq!(status, StatusCode::OK, "{made}");
    assert_eq!(made["app"]["capability_snapshot"], json!({"storage": true, "export_mcp": true}));

    let (_, kept) = call(&router, "PUT", &app_path, &owner, Some(json!({"name": "Exports", "tier": "app"}))).await;
    assert_eq!(kept["app"]["capability_snapshot"]["export_mcp"], json!(true), "omitted keeps it");

    let (_, off) = call(&router, "PUT", &app_path, &owner,
        Some(json!({"name": "Exports", "tier": "app", "export_mcp": false}))).await;
    assert_eq!(off["app"]["capability_snapshot"]["export_mcp"], json!(false));

    let (status, _) = call(&router, "PUT", &app_path, &owner,
        Some(json!({"name": "Exports", "tier": "app", "snapshot": {"export_mcp": true}}))).await;
    assert!(status.is_client_error(), "unknown fields stay refused");
}

async fn create_plan(router: &Router, caller: &Value, session: &str, body: &str) -> (StatusCode, Value) {
    call(
        router,
        "POST",
        "/api/v2/artifacts",
        caller,
        Some(json!({
            "id": format!("art_plan_{session}"),
            "kind": "plan",
            "title": "Q4 launch plan",
            "origin": {"surface": "gizzi", "session_id": session},
            "body": body,
        })),
    )
    .await
}

fn item_ids(list: &Value) -> Vec<String> {
    list["items"].as_array().unwrap().iter().map(|i| i["id"].as_str().unwrap().to_string()).collect()
}

#[tokio::test]
async fn plans_stay_out_of_the_default_list_and_keep_one_row_per_chat() {
    let (router, _db) = setup().await;
    let owner = who("u_plan_owner", Some("org_plan"), None);
    let doc = create(&router, &owner, "doc", "Q4 launch notes").await;

    let (status, plan) = create_plan(&router, &owner, "ses_1", "# Q4 launch\n\n1. Ship it").await;
    assert_eq!(status, StatusCode::CREATED, "{plan}");
    let plan_id = "art_plan_ses_1";
    assert_eq!(plan["id"], json!(plan_id));
    assert_eq!(plan["version"]["body_format"], json!("text/markdown"), "plans default to Markdown");
    assert_eq!(plan["plan"]["status"], json!("open"), "a new plan reads as open");

    // D11: the default list (and a title search, and an org member's list)
    // never shows a plan; kind=plan does.
    let (_, all) = call(&router, "GET", "/api/v2/artifacts", &owner, None).await;
    assert_eq!(item_ids(&all), vec![doc.clone()]);
    assert!(all["items"][0].get("plan").is_none(), "only plan rows carry plan: {all}");
    let (_, searched) = call(&router, "GET", "/api/v2/artifacts?q=Q4", &owner, None).await;
    assert_eq!(item_ids(&searched), vec![doc.clone()]);
    let (_, plans) = call(&router, "GET", "/api/v2/artifacts?kind=plan", &owner, None).await;
    assert_eq!(item_ids(&plans), vec![plan_id.to_string()]);
    assert_eq!(plans["items"][0]["plan"]["status"], json!("open"));

    // One plan per chat: a second create with the same id returns the first
    // row unchanged, and a revision is a new version of that row.
    let (status, again) = create_plan(&router, &owner, "ses_1", "# Q4 launch\n\n1. Ship it\n2. Tell people").await;
    assert_eq!(status, StatusCode::OK, "{again}");
    assert_eq!(again["id"], json!(plan_id));
    assert_eq!(again["current_version"], json!(1));
    let (status, _) = call(
        &router,
        "POST",
        &format!("/api/v2/artifacts/{plan_id}/versions"),
        &owner,
        Some(json!({"base_version": 1, "body": "# Q4 launch\n\n1. Ship it\n2. Tell people", "author": "assistant"})),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let (_, plans) = call(&router, "GET", "/api/v2/artifacts?kind=plan", &owner, None).await;
    assert_eq!(item_ids(&plans), vec![plan_id.to_string()], "a revision adds a version, not a row");
    assert_eq!(plans["items"][0]["current_version"], json!(2));
    let (_, all) = call(&router, "GET", "/api/v2/artifacts", &owner, None).await;
    assert_eq!(item_ids(&all), vec![doc], "a revised plan still stays out of the default list");

    // A plan is not installable as an app.
    let (status, got) = call(
        &router,
        "PUT",
        &format!("/api/v2/artifacts/{plan_id}/app"),
        &owner,
        Some(json!({"name": "Plan", "tier": "browser"})),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{got}");
    assert_eq!(got["error"], "kind_not_installable", "{got}");
}

#[tokio::test]
async fn plan_status_patch_is_owner_only_and_plan_only() {
    let (router, _db) = setup().await;
    let owner = who("u_plan_owner2", None, None);
    let editor = who("u_plan_editor", None, None);
    let outsider = who("u_plan_outsider", None, None);
    let (status, _) = create_plan(&router, &owner, "ses_2", "1. Do the thing").await;
    assert_eq!(status, StatusCode::CREATED);
    let plan_path = "/api/v2/artifacts/art_plan_ses_2";
    let (status, _) = share(&router, &owner, "art_plan_ses_2", "people", json!([{"principal_type": "user", "principal_id": "u_plan_editor", "level": "edit"}])).await;
    assert_eq!(status, StatusCode::OK);

    let approve = json!({"plan_status": "approved"});
    let (status, _) = call(&router, "PATCH", plan_path, &editor, Some(approve.clone())).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "only the owner sets a plan's status");
    let (status, _) = call(&router, "PATCH", plan_path, &outsider, Some(approve.clone())).await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    let (status, got) = call(&router, "PATCH", plan_path, &owner, Some(approve)).await;
    assert_eq!(status, StatusCode::OK, "{got}");
    assert_eq!(got["plan"]["status"], json!("approved"));
    assert_eq!(got["current_version"], json!(1), "a status change is not a new version");

    let (status, got) = call(&router, "PATCH", plan_path, &owner, Some(json!({"plan_status": "finished"}))).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{got}");
    assert_eq!(got["error"], "invalid_plan_status");
    let (status, got) = call(&router, "PATCH", plan_path, &owner, Some(json!({"plan_status": null}))).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{got}");

    let doc = create(&router, &owner, "doc", "Not a plan").await;
    let (status, got) = call(&router, "PATCH", &format!("/api/v2/artifacts/{doc}"), &owner, Some(json!({"plan_status": "done"}))).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{got}");
    assert_eq!(got["error"], "not_a_plan");

    let (status, got) = call(&router, "PATCH", plan_path, &owner, Some(json!({"plan_status": "done"}))).await;
    assert_eq!(status, StatusCode::OK, "{got}");
    let (_, plans) = call(&router, "GET", "/api/v2/artifacts?kind=plan", &owner, None).await;
    assert_eq!(plans["items"][0]["plan"]["status"], json!("done"));
    let (_, one) = call(&router, "GET", plan_path, &owner, None).await;
    assert_eq!(one["plan"]["status"], json!("done"));
}

#[tokio::test]
async fn artifacts_v2_counts_match_the_list_per_kind() {
    let (router, _db) = setup().await;
    let owner = who("counts_owner", Some("org_counts"), None);
    let viewer = who("counts_viewer", Some("org_counts"), None);
    create(&router, &owner, "doc", "First doc").await;
    create(&router, &owner, "doc", "Second doc").await;
    let shared = create(&router, &owner, "sheet", "Shared sheet").await;
    let (status, _) = share(&router, &owner, &shared, "org", json!([])).await;
    assert_eq!(status, StatusCode::OK);

    for (caller, scope) in [(&owner, "all"), (&owner, "mine"), (&viewer, "all"), (&viewer, "shared"), (&viewer, "mine")] {
        let (status, counts) = call(&router, "GET", &format!("/api/v1/artifacts/counts?scope={scope}"), caller, None).await;
        assert_eq!(status, StatusCode::OK, "{counts}");
        let (_, list) = call(&router, "GET", &format!("/api/v2/artifacts?scope={scope}&limit=100"), caller, None).await;
        let items = list["items"].as_array().unwrap();
        let mut by_kind: std::collections::BTreeMap<String, i64> = Default::default();
        for item in items {
            *by_kind.entry(item["kind"].as_str().unwrap().to_string()).or_default() += 1;
        }
        assert_eq!(counts["total"], json!(items.len()), "{scope}: {counts}");
        assert_eq!(counts["byKind"], json!(by_kind), "{scope}: {counts}");
    }
    let (_, viewer_counts) = call(&router, "GET", "/api/v1/artifacts/counts?scope=shared", &viewer, None).await;
    assert_eq!(viewer_counts, json!({ "total": 1, "byKind": { "sheet": 1 } }));
    let (status, _) = call(&router, "GET", "/api/v1/artifacts/counts?scope=everyone", &owner, None).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn hosted_owner_release_updates_and_restores_without_changing_slug_or_publishing_drafts() {
    let (router, _) = setup().await;
    let owner=who("release_owner",None,None);
    let other=who("outsider",None,None);
    let id=create(&router,&owner,"page","Hosted").await;
    let path=format!("/api/v2/artifacts/{id}/app");
    let (_,app)=call(&router,"PUT",&path,&owner,Some(json!({"name":"Hosted","tier":"browser"}))).await;
    let link=format!("/api/v2/public/apps/{}/content",app["app"]["slug"].as_str().unwrap());
    let release=json!({"expected_version":1,"version":1,"auto_publish":true});
    assert_eq!(call(&router,"GET",&link,&other,None).await.0,StatusCode::NOT_FOUND);
    assert_eq!(call(&router,"PATCH",&path,&other,Some(release.clone())).await.0,StatusCode::NOT_FOUND);
    assert_eq!(call(&router,"PATCH",&path,&owner,Some(release.clone())).await.0,StatusCode::OK);
    let versions=format!("/api/v2/artifacts/{id}/versions");
    call(&router,"POST",&versions,&owner,Some(json!({"base_version":1,"body":"version two"}))).await;
    assert_eq!(call(&router,"GET",&link,&owner,None).await.1["body"],"version two");
    assert_eq!(call(&router,"PATCH",&path,&owner,Some(release)).await.0,StatusCode::CONFLICT);
    let (_,restored)=call(&router,"PATCH",&path,&owner,
        Some(json!({"expected_version":2,"version":1,"auto_publish":false}))).await;
    assert_eq!(restored["app"]["slug"],app["app"]["slug"]);
    call(&router,"POST",&versions,&owner,Some(json!({"base_version":2,"body":"draft"}))).await;
    assert_eq!(call(&router,"GET",&link,&owner,None).await.1["version"],1);
}

#[tokio::test]
async fn hosted_forms_private_app_public_write_only_owner_inbox() {
    let (router, db) = setup().await;
    // Hosted intake checks for an enabled service before accepting a plain form.
    for sql in [
        "SELECT set_config('search_path',current_schema() || ',public',false)",
        include_str!("../../migrations_pg/184_delivery.sql"),
        "SELECT set_config('search_path',current_schema(),false)",
        include_str!("../../migrations_pg/194_hosted_app_forms.sql"),
        include_str!("../../migrations_pg/195_service_requests.sql"),
    ] {
        sqlx::raw_sql(sql).execute(&db).await.unwrap();
    }
    let alice = who("form_owner", None, None);
    let bob = who("other_owner", None, None);
    let id=create(&router,&alice,"page","Private inventory").await;
    let path=format!("/api/v2/artifacts/{id}/forms");
    let (_,app)=call(&router,"PUT",&format!("/api/v2/artifacts/{id}/app"),&alice,Some(json!({"name":"Private","tier":"browser","install_scope":"private"}))).await;
    let public=format!("/api/v2/public/forms/{}",app["app"]["slug"].as_str().unwrap());
    let mut config=json!({"revision":0,"enabled":true,"spec":{"title":"Requests","intro":"For review","forms":[{"key":"contact","label":"Contact","fields":[{"key":"message","label":"Message","kind":"text","required":true}]}]}});
    assert_eq!(send(&router,request("GET",&public,None,None)).await.0,StatusCode::NOT_FOUND);
    assert_eq!(call(&router,"PUT",&path,&alice,Some(config.clone())).await.0,StatusCode::OK);
    let mut data=json!({"revision":1,"form":"contact","request_id":"a42e810e-1a55-437d-9ee2-cd75e3d68f31","answers":{"message":"private answer"}});
    let (status,out)=send(&router,request("POST",&public,None,Some(data.clone()))).await;
    assert_eq!(status,StatusCode::CREATED,"{out}");
    assert_eq!(out.as_object().unwrap().len(),1);
    assert_eq!(send(&router,request("POST",&public,None,Some(data.clone()))).await.1,out);
    data["answers"]["workspace_id"]=json!("other");
    assert_eq!(send(&router,request("POST",&public,None,Some(data))).await.0,StatusCode::BAD_REQUEST);
    let (_,body)=send(&router,request("GET",&public,None,None)).await;
    assert!(!body.to_string().contains("private answer"));
    assert!(!body.to_string().contains("Private inventory"));
    assert!(!call(&router,"GET",&path,&bob,None).await.0.is_success());
    let (_,inbox)=call(&router,"GET",&path,&alice,None).await;
    assert_eq!(inbox["replies"].as_array().unwrap().len(),1);
    assert!(inbox.to_string().contains("private answer"));
    config["enabled"]=json!(false);
    config["revision"]=json!(1);
    assert_eq!(call(&router,"PUT",&path,&alice,Some(config)).await.0,StatusCode::OK);
    assert_eq!(send(&router,request("GET",&public,None,None)).await.0,StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn app_workspace_isolates_viewers_and_rejects_stale_and_non_owner_edits() {
    let (router, db) = setup().await;
    sqlx::raw_sql(include_str!("../../migrations_pg/145_account_prefs.sql"))
        .execute(&db).await.unwrap();
    let owner = who("u_owner", None, None);
    let viewer = who("u_viewer", None, None);
    let id = create(&router, &owner, "page", "Workspace").await;
    let path = format!("/api/v2/artifacts/{id}/workspace");
    assert_eq!(call(&router,"GET",&path,&owner,None).await.0, StatusCode::NOT_FOUND);
    let app = format!("/api/v2/artifacts/{id}/app");
    assert_eq!(call(&router,"PUT",&app,&owner,Some(json!({"name":"Workspace","tier":"browser"}))).await.0, StatusCode::OK);
    assert_eq!(call(&router,"GET",&path,&viewer,None).await.0, StatusCode::NOT_FOUND);
    let defaults = json!({"scope":"defaults","revision":0,"settings":{
        "chat":true,"browser":false,"computer":false,"dock":"right",
        "accent":"system","layout":"grid","spacing":"compact","corners":"square"}});
    assert_eq!(call(&router,"PUT",&path,&owner,Some(defaults.clone())).await.0, StatusCode::OK);
    assert_eq!(call(&router,"PUT",&path,&owner,Some(defaults.clone())).await.0, StatusCode::CONFLICT);
    let grants = json!([{"principal_type":"user","principal_id":"u_viewer","level":"view"}]);
    assert_eq!(share(&router,&owner,&id,"people",grants).await.0, StatusCode::OK);
    assert_eq!(call(&router,"PUT",&path,&viewer,Some(defaults)).await.0, StatusCode::FORBIDDEN);
    let prefs = json!({"scope":"preferences","revision":0,"settings":{"start":"chat","resume":true}});
    assert_eq!(call(&router,"PUT",&path,&viewer,Some(prefs)).await.0, StatusCode::OK);
    let (status, personal) = call(&router,"GET",&path,&viewer,None).await;
    assert_eq!(status,StatusCode::OK);
    assert_eq!(personal["preferences"]["settings"]["start"],"chat");
    assert_eq!(personal["defaults"]["settings"]["layout"],"grid");
    let (status, original) = call(&router,"GET",&path,&owner,None).await;
    assert_eq!(status,StatusCode::OK);
    assert!(original["preferences"].is_null());
}

#[tokio::test]
async fn app_widgets_isolate_accounts_and_device_retries() {
    let (router, db) = setup().await;
    sqlx::raw_sql(include_str!("../../migrations_pg/145_account_prefs.sql"))
        .execute(&db).await.unwrap();
    let owner = who("widget_owner", None, None);
    let viewer = who("other", None, None);
    let app = create(&router, &owner, "page", "Widgets").await;
    assert_eq!(call(&router,"PUT",&format!("/api/v2/artifacts/{app}/app"),&owner,
        Some(json!({"name":"Widgets","tier":"browser"}))).await.0,StatusCode::OK);
    let spec=json!({"schema":"allternit-widget/1","name":"Counter","families":["small"],
        "render":{"small":{"t":"text","s":"Count"}},"actions":{"change":{"type":"state","ops":[{"inc":"value","by":1}]}}});
    let (created,w)=call(&router,"POST","/api/v1/widgets",&owner,
        Some(json!({"app_artifact_id":app,"spec":spec}))).await;
    assert_eq!(created,StatusCode::CREATED);
    let path=format!("/api/v1/widgets/{}",w["id"].as_str().unwrap());
    assert_eq!(call(&router,"GET",&format!("{path}/snapshot"),&viewer,None).await.0,StatusCode::NOT_FOUND);
    let device="00000000-0000-4000-8000-000000000001";
    let (_,grant)=call(&router,"POST","/api/v1/widgets/tokens",&owner,
        Some(json!({"app_artifact_id":app,"device":device}))).await;
    let auth=format!("Bearer {}",grant["token"].as_str().unwrap());
    let tap=|nonce:&'static str| {
        let mut req=request("POST",&format!("{path}/actions/change"),None,Some(json!({"state_version":1})));
        req.headers_mut().insert("authorization",auth.parse().unwrap());
        req.headers_mut().insert("x-widget-device",device.parse().unwrap());
        req.headers_mut().insert("idempotency-key",nonce.parse().unwrap());
        req
    };
    for _ in 0..2 {
        let (status,reply)=send(&router,tap("same-tap")).await;
        assert_eq!(status,StatusCode::OK);
        assert_eq!(reply["snapshot"]["summary"]["value"],1);
    }
    assert_eq!(send(&router,tap("different-tap")).await.0,StatusCode::CONFLICT);
    let mut custom=spec.clone();
    custom["layout"]=json!({"lines":["{value} of {goal}"],"goal":10,"step":2,"button":"Add two"});
    let edit=json!({"spec":custom,"expected_version":2});
    assert_eq!(call(&router,"PUT",&path,&viewer,Some(edit.clone())).await.0,StatusCode::NOT_FOUND);
    let (status,updated)=call(&router,"PUT",&path,&owner,Some(edit.clone())).await;
    assert_eq!(status,StatusCode::OK);
    assert_eq!(updated["value"],1);
    assert_eq!(updated["lines"][0],"1 of 10");
    assert_eq!(call(&router,"PUT",&path,&owner,Some(edit)).await.0,StatusCode::CONFLICT);
    assert_eq!(call(&router,"DELETE",&format!("{path}/tokens"),&owner,None).await.0,StatusCode::OK);
    assert_eq!(send(&router,tap("revoked")).await.0,StatusCode::NOT_FOUND);
}

// Visibility gates on GET /api/v2/public/apps/:slug and /content. Regression:
// a 'people' or 'org' app used to open for anyone with the slug, signed out
// included, because only 'private' was checked.

/// A browser-tier app on a new page; returns (artifact id, app slug).
async fn browser_app(router: &Router, owner: &Value, title: &str) -> (String, String) {
    let id = create(router, owner, "page", title).await;
    let (status, made) =
        call(router, "PUT", &format!("/api/v2/artifacts/{id}/app"), owner, Some(json!({"name": title, "tier": "browser"}))).await;
    assert_eq!(status, StatusCode::OK, "{made}");
    (id, made["app"]["slug"].as_str().unwrap().to_string())
}

/// Status of the app's public record and of its content for `caller` (None = signed out).
async fn app_reads(router: &Router, slug: &str, caller: Option<&Value>) -> (StatusCode, StatusCode) {
    let record = send(router, request("GET", &format!("/api/v2/public/apps/{slug}"), caller, None)).await.0;
    let content = send(router, request("GET", &format!("/api/v2/public/apps/{slug}/content"), caller, None)).await.0;
    (record, content)
}

const OPEN: (StatusCode, StatusCode) = (StatusCode::OK, StatusCode::OK);
const HIDDEN: (StatusCode, StatusCode) = (StatusCode::NOT_FOUND, StatusCode::NOT_FOUND);

#[tokio::test]
async fn people_app_opens_only_for_the_people_it_is_shared_with() {
    let (router, db) = setup().await;
    let owner = who("u_pa_owner", None, None);
    let (id, slug) = browser_app(&router, &owner, "People app").await;
    let (status, body) = share(&router, &owner, &id, "people", json!([
        {"principal_type": "user", "principal_id": "u_pa_friend", "level": "view"},
        {"principal_type": "email", "principal_id": "guest@example.com", "level": "view"},
        {"principal_type": "email", "principal_id": "late@example.com", "level": "view"},
    ])).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    sqlx::query("UPDATE artifact_shares SET expires_at = now() - interval '1 day' WHERE artifact_id = $1 AND principal_id = 'late@example.com'")
        .bind(&id).execute(&db).await.unwrap();

    assert_eq!(app_reads(&router, &slug, None).await, HIDDEN, "signed out");
    assert_eq!(app_reads(&router, &slug, Some(&who("u_pa_stranger", None, Some("x@example.com")))).await, HIDDEN, "stranger");
    assert_eq!(app_reads(&router, &slug, Some(&who("u_pa_late", None, Some("late@example.com")))).await, HIDDEN,
        "expired, never accepted invite");
    assert_eq!(app_reads(&router, &slug, Some(&who("u_pa_friend", None, None))).await, OPEN, "user share");
    assert_eq!(app_reads(&router, &slug, Some(&who("u_pa_guest", None, Some("guest@example.com")))).await, OPEN, "email share");
    assert_eq!(app_reads(&router, &slug, Some(&owner)).await, OPEN, "owner");
    // A bad app session asks for sign-in again (401), and answers the same for
    // a slug that doesn't exist, so it reveals nothing about which slugs exist.
    sqlx::raw_sql(include_str!("../../migrations_pg/162_app_handoff.sql")).execute(&db).await.expect("162 applies");
    for path in [
        format!("/api/v2/public/apps/{slug}"),
        format!("/api/v2/public/apps/{slug}/content"),
        "/api/v2/public/apps/nosuchapp0000000".to_string(),
        "/api/v2/public/apps/nosuchapp0000000/content".to_string(),
    ] {
        let req = Request::builder().uri(&path).header("authorization", "Bearer aps_expired0000").body(Body::empty()).unwrap();
        let (status, body) = send(&router, req).await;
        assert_eq!((status, body["code"].as_str()), (StatusCode::UNAUTHORIZED, Some("app_session_invalid")), "{path}: {body}");
    }

    // A group share opens it for the members of that org only.
    let org_owner = who("u_pg_owner", Some("org_pg"), None);
    let (gid, gslug) = browser_app(&router, &org_owner, "Group app").await;
    let (status, body) =
        share(&router, &org_owner, &gid, "people", json!([{"principal_type": "group", "principal_id": "org_pg", "level": "view"}])).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(app_reads(&router, &gslug, Some(&who("u_pg_member", Some("org_pg"), None))).await, OPEN, "group member");
    assert_eq!(app_reads(&router, &gslug, Some(&who("u_pg_out", Some("org_other"), None))).await, HIDDEN, "other org");
    assert_eq!(app_reads(&router, &gslug, None).await, HIDDEN, "signed out");
}

#[tokio::test]
async fn org_app_opens_for_its_org_only() {
    let (router, _db) = setup().await;
    let owner = who("u_oa_owner", Some("org_oa"), None);
    let (id, slug) = browser_app(&router, &owner, "Org app").await;
    let (status, body) = share(&router, &owner, &id, "org", json!([])).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(app_reads(&router, &slug, Some(&who("u_oa_mate", Some("org_oa"), None))).await, OPEN, "same org");
    assert_eq!(app_reads(&router, &slug, Some(&who("u_oa_out", Some("org_ob"), None))).await, HIDDEN, "other org");
    assert_eq!(app_reads(&router, &slug, None).await, HIDDEN, "signed out");
}

#[tokio::test]
async fn private_app_opens_for_its_owner_only() {
    let (router, _db) = setup().await;
    let owner = who("u_pv_owner", None, None);
    let (_id, slug) = browser_app(&router, &owner, "Private app").await;
    assert_eq!(app_reads(&router, &slug, Some(&owner)).await, OPEN, "owner");
    assert_eq!(app_reads(&router, &slug, Some(&who("u_pv_other", None, None))).await, HIDDEN, "someone else");
    assert_eq!(app_reads(&router, &slug, None).await, HIDDEN, "signed out");
}

#[tokio::test]
async fn link_app_is_open_until_the_org_turns_link_sharing_off() {
    let (router, _db) = setup().await;
    let admin = json!({"id": "u_la_admin", "org_id": "org_la", "org_role": "admin"});
    let member = who("u_la_member", Some("org_la"), None);
    let (status, _) = call(&router, "PUT", "/api/v2/org/artifact-settings", &admin, Some(json!({"external_sharing": true}))).await;
    assert_eq!(status, StatusCode::OK);
    let id = create(&router, &member, "page", "Link app").await;
    let (status, body) = share(&router, &member, &id, "link", json!([])).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    // Made after the link share, so install_scope is 'link' and the content is public.
    let (status, made) =
        call(&router, "PUT", &format!("/api/v2/artifacts/{id}/app"), &member, Some(json!({"name": "Link app", "tier": "browser"}))).await;
    assert_eq!(status, StatusCode::OK, "{made}");
    let slug = made["app"]["slug"].as_str().unwrap().to_string();
    assert_eq!(app_reads(&router, &slug, None).await, OPEN, "signed out, link allowed");

    let (status, _) = call(&router, "PUT", "/api/v2/org/artifact-settings", &admin, Some(json!({"external_sharing": false}))).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(app_reads(&router, &slug, None).await, HIDDEN, "the org turned link sharing off");

}

#[tokio::test]
async fn app_identity_edits_keep_the_installed_release_and_reject_stale_clients() {
    let (router, _) = setup().await;
    let owner = who("identity_owner", None, None);
    let other = who("identity_other", None, None);
    let id = create(&router, &owner, "page", "Initial").await;
    let path = format!("/api/v2/artifacts/{id}/app");
    let png = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR4nGNgF1P4DwABogE9RfhUCgAAAABJRU5ErkJggg==";
    let (code, made) = call(&router, "PUT", &path, &owner,
        Some(json!({"name":"Initial","tier":"browser","icon":png}))).await;
    assert_eq!(code, StatusCode::OK, "{made}");
    call(&router, "POST", &format!("/api/v2/artifacts/{id}/versions"), &owner,
        Some(json!({"base_version":1,"body":"unpublished"}))).await;
    let edit = format!("{path}/identity");
    let change = json!({"name":"New","icon":null,"expected_name":"Initial",
        "expected_icon":made["app"]["icon"],"expected_version":1});
    assert_eq!(call(&router,"PUT",&edit,&other,Some(change.clone())).await.0, StatusCode::NOT_FOUND);
    let mut bad = change.clone();
    bad["icon"] = json!("data:image/png;base64,notapng");
    assert_eq!(call(&router,"PUT",&edit,&owner,Some(bad)).await.0, StatusCode::UNPROCESSABLE_ENTITY);
    let (code, updated) = call(&router,"PUT",&edit,&owner,Some(change.clone())).await;
    assert_eq!(code, StatusCode::OK, "{updated}");
    assert_eq!(updated["app"]["name"], "New");
    for key in ["slug", "tier", "install_scope", "capability_snapshot", "pinned_version"] {
        assert_eq!(updated["app"][key], made["app"][key]);
    }
    assert_eq!(call(&router,"PUT",&edit,&owner,Some(change)).await.0, StatusCode::CONFLICT);
}

// ---------------------------------------------------------------------------
// App update mode (migration 212)
// ---------------------------------------------------------------------------

/// The same account, signed in with a key or device instead of a session.
fn via(caller: &Value, via: &str) -> Value {
    let mut out = caller.clone();
    out["via"] = json!(via);
    out
}

async fn app_of(router: &Router, id: &str, caller: &Value) -> Value {
    let (status, body) = call(router, "GET", &format!("/api/v2/artifacts/{id}/app"), caller, None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    body["app"].clone()
}

async fn patch_app(router: &Router, id: &str, caller: &Value, body: Value) -> (StatusCode, Value) {
    call(router, "PATCH", &format!("/api/v2/artifacts/{id}/app"), caller, Some(body)).await
}

/// Saves the next version; returns the response's `app_release`.
async fn save(router: &Router, id: &str, caller: &Value, base: i64, author: Option<&str>) -> Value {
    let mut body = json!({"base_version": base, "body": format!("body {}", base + 1)});
    if let Some(author) = author {
        body["author"] = json!(author);
    }
    let (status, got) = call(router, "POST", &format!("/api/v2/artifacts/{id}/versions"), caller, Some(body)).await;
    assert_eq!(status, StatusCode::CREATED, "{got}");
    got["app_release"].clone()
}

fn refused(got: &(StatusCode, Value)) -> bool {
    got.0 == StatusCode::FORBIDDEN && got.1["code"] == "session_required"
}

#[tokio::test]
async fn update_mode_decides_which_saves_go_live() {
    let (router, _) = setup().await;
    let owner = who("um_owner", None, None);
    let editor = who("um_editor", None, None);
    let device = via(&owner, "device");
    let key = via(&owner, "api_token");
    let editor_key = via(&editor, "api_token");
    // (caller, author field, kind of save)
    let savers = [
        (&owner, None, "owner"),
        (&owner, Some("user"), "owner"),
        (&owner, Some("assistant"), "bot"),
        (&device, None, "bot"),
        (&device, Some("user"), "bot"),
        (&key, None, "bot"),
        (&editor, None, "member"),
        (&editor, Some("assistant"), "bot"),
        (&editor_key, None, "bot"),
    ];
    for mode in ["ask", "mine", "bots"] {
        for (saver, author, kind) in savers {
            for pending in [false, true] {
                let case = format!("{mode} {kind} {author:?} pending={pending} {saver}");
                let (id, _) = browser_app(&router, &owner, "Modes").await;
                let (status, _) = share(&router, &owner, &id, "people",
                    json!([{"principal_type": "user", "principal_id": "um_editor", "level": "edit"}])).await;
                assert_eq!(status, StatusCode::OK);
                let mut base = 1;
                if pending {
                    save(&router, &id, &owner, 1, None).await; // mode is still ask: waits
                    base = 2;
                }
                let (status, set) = patch_app(&router, &id, &owner, json!({"expected_version": 1, "update_mode": mode})).await;
                assert_eq!(status, StatusCode::OK, "{case}: {set}");
                assert_eq!(set["app"]["pinned_version"], 1, "{case}: a mode change publishes nothing");

                let release = save(&router, &id, saver, base, author).await;
                let goes_live = !pending && matches!((mode, kind), ("mine", "owner") | ("bots", "owner" | "bot"));
                assert_eq!(release["published"], json!(goes_live), "{case}: {release}");
                let app = app_of(&router, &id, &owner).await;
                assert_eq!(app["update_mode"], mode, "{case}: a waiting draft keeps the mode");
                assert_eq!(app["auto_publish"], json!(mode != "ask"), "{case}");
                if goes_live {
                    assert_eq!(app["pinned_version"], 2, "{case}");
                    assert_eq!(app["pending_version"], Value::Null, "{case}");
                    assert_eq!((app["last_update"]["by"].clone(), app["last_update"]["automatic"].clone()),
                        (json!(kind), json!(true)), "{case}");
                    assert_eq!((app["last_update"]["previous_version"].clone(), app["can_undo"].clone()), (json!(1), json!(true)), "{case}");
                } else {
                    assert_eq!(app["pinned_version"], 1, "{case}");
                    assert_eq!(app["pending_version"], json!(base + 1), "{case}");
                    assert_eq!((app["last_update"].clone(), app["can_undo"].clone()), (Value::Null, json!(false)), "{case}");
                }
            }
        }
    }
}

/// Through the real resolvers: a paired device and an API key save without
/// `author`, as the owner's account, and neither counts as the owner.
#[tokio::test]
async fn real_device_and_api_tokens_never_publish_in_mine() {
    let (router, db) = setup().await;
    let owner = who("tk_owner", None, None);
    sqlx::query("INSERT INTO api_tokens (id, token_hash, name, user_id, permissions) VALUES ('tk', $1, 'test', 'tk_owner', '[\"*\"]')")
        .bind(crate::auth::middleware::hash_api_token("allternit_test_mode"))
        .execute(&db).await.unwrap();
    sqlx::query("ALTER TABLE runtime_devices ADD COLUMN previous_credential_hash TEXT, ADD COLUMN previous_credential_expires_at TIMESTAMPTZ")
        .execute(&db).await.unwrap();
    sqlx::query(
        "INSERT INTO runtime_devices (id, user_id, name, status, credential_expires_at, credential_hash) \
         VALUES ('rt_mode', 'tk_owner', 'laptop', 'online', '2999-01-01', $1)",
    )
    .bind(crate::routes::runtime_pairing::sha256_hex(b"allternit_runtime_mode_test"))
    .execute(&db).await.unwrap();

    for token in ["allternit_test_mode", "allternit_runtime_mode_test"] {
        let bearer = |method: &str, path: &str, body: Value| {
            let mut req = request(method, path, None, Some(body));
            req.headers_mut().insert(header::AUTHORIZATION, HeaderValue::from_str(&format!("Bearer {token}")).unwrap());
            req
        };
        let (id, _) = browser_app(&router, &owner, "Tokens").await;
        let (status, _) = patch_app(&router, &id, &owner, json!({"expected_version": 1, "update_mode": "mine"})).await;
        assert_eq!(status, StatusCode::OK);
        let (status, saved) = send(&router, bearer("POST", &format!("/api/v2/artifacts/{id}/versions"),
            json!({"base_version": 1, "body": "two"}))).await;
        assert_eq!(status, StatusCode::CREATED, "{saved}");
        assert_eq!((saved["app_release"]["published"].clone(), saved["app_release"]["pending_version"].clone()), (json!(false), json!(2)), "{token}");
        let got = send(&router, bearer("PATCH", &format!("/api/v2/artifacts/{id}/app"), json!({"expected_version": 1, "version": 2}))).await;
        assert!(refused(&got), "{token}: {got:?}");
    }
}

#[tokio::test]
async fn legacy_auto_publish_bodies_and_older_servers_never_reach_bots() {
    let (router, db) = setup().await;
    let owner = who("lg_owner", None, None);
    let (id, _) = browser_app(&router, &owner, "Legacy").await;
    let legacy = |on: bool| json!({"version": 1, "expected_version": 1, "auto_publish": on});
    let set = |mode: &'static str| json!({"expected_version": 1, "update_mode": mode});
    let mode_after = |body: Value| {
        let (router, id, owner) = (&router, &id, &owner);
        async move {
            let (status, got) = patch_app(router, id, owner, body).await;
            assert_eq!(status, StatusCode::OK, "{got}");
            got["app"]["update_mode"].as_str().unwrap().to_string()
        }
    };
    assert_eq!(mode_after(legacy(true)).await, "mine");
    assert_eq!(mode_after(legacy(false)).await, "ask");
    assert_eq!(mode_after(set("bots")).await, "bots");
    assert_eq!(mode_after(legacy(true)).await, "bots", "true keeps a mode that already publishes");
    assert_eq!(mode_after(legacy(false)).await, "ask");
    let both = json!({"expected_version": 1, "update_mode": "ask", "auto_publish": true});
    assert_eq!(mode_after(both).await, "ask", "update_mode wins");

    // An older server writes only the flag.
    for (start, flag, end) in [("ask", true, "mine"), ("bots", true, "bots"), ("bots", false, "ask"), ("mine", false, "ask")] {
        mode_after(set(start)).await;
        sqlx::query("UPDATE artifacts SET app_auto_publish = $2 WHERE id = $1").bind(&id).bind(flag).execute(&db).await.unwrap();
        let app = app_of(&router, &id, &owner).await;
        assert_eq!((app["update_mode"].clone(), app["auto_publish"].clone()), (json!(end), json!(end != "ask")), "{start} {flag}");
    }

    // Following the latest still needs the latest to be the one going live.
    save(&router, &id, &owner, 1, None).await;
    let (status, got) = patch_app(&router, &id, &owner, legacy(true)).await;
    assert_eq!((status, got["code"].clone()), (StatusCode::CONFLICT, json!("release_conflict")));
    for bad in [json!({"expected_version": 1}), json!({"expected_version": 1, "update_mode": "all"})] {
        assert!(patch_app(&router, &id, &owner, bad).await.0.is_client_error());
    }
}

#[tokio::test]
async fn tokens_cannot_change_an_apps_mode_access_or_waiting_release() {
    let (router, _) = setup().await;
    let owner = who("tl_owner", None, None);
    for kind in ["api_token", "device"] {
        let token = via(&owner, kind);
        // Until it is an app, a token may share it and make it one.
        let id = create(&router, &token, "page", "Limits").await;
        assert_eq!(share(&router, &token, &id, "people", json!([])).await.0, StatusCode::OK);
        let path = format!("/api/v2/artifacts/{id}/app");
        let put = json!({"name": "Limits", "tier": "browser"});
        assert_eq!(call(&router, "PUT", &path, &token, Some(put.clone())).await.0, StatusCode::OK, "first time");

        assert!(refused(&call(&router, "PUT", &path, &token, Some(put.clone())).await), "{kind} PUT");
        assert!(refused(&share(&router, &token, &id, "private", json!([])).await), "{kind} sharing");
        save(&router, &id, &owner, 1, None).await;
        for mode in ["ask", "mine"] {
            let (status, _) = patch_app(&router, &id, &owner, json!({"expected_version": 1, "update_mode": mode})).await;
            assert_eq!(status, StatusCode::OK);
            for body in [
                json!({"expected_version": 1, "version": 2}),
                json!({"expected_version": 1, "update_mode": "bots"}),
                json!({"expected_version": 1, "version": 2, "update_mode": "bots"}),
                json!({"expected_version": 1, "version": 1, "auto_publish": mode == "ask"}),
            ] {
                let got = patch_app(&router, &id, &token, body.clone()).await;
                assert!(refused(&got), "{kind} {mode} {body}: {got:?}");
            }
        }
        let app = app_of(&router, &id, &owner).await;
        assert_eq!((app["pinned_version"].clone(), app["update_mode"].clone()), (json!(1), json!("mine")), "nothing moved");

        // The owner's access change keeps the live version and the mode.
        assert_eq!(call(&router, "PUT", &path, &owner, Some(put)).await.0, StatusCode::OK);
        assert_eq!(share(&router, &owner, &id, "private", json!([])).await.0, StatusCode::OK);
        let app = app_of(&router, &id, &owner).await;
        assert_eq!((app["pinned_version"].clone(), app["update_mode"].clone()), (json!(1), json!("mine")));
    }
}

#[tokio::test]
async fn bots_mode_lets_a_token_publish_only_with_unchanged_permissions_and_format() {
    let (router, _) = setup().await;
    let owner = who("bt_owner", None, None);
    let token = via(&owner, "api_token");
    let (id, _) = browser_app(&router, &owner, "Bots").await;
    save(&router, &id, &owner, 1, None).await; // waits: mode is ask
    patch_app(&router, &id, &owner, json!({"expected_version": 1, "update_mode": "bots"})).await;
    let publish = |from: i32, to: i32| json!({"expected_version": from, "version": to});

    assert_eq!(patch_app(&router, &id, &token, publish(2, 1)).await.0, StatusCode::CONFLICT, "stale live version");
    let (status, got) = patch_app(&router, &id, &token, publish(1, 2)).await;
    assert_eq!(status, StatusCode::OK, "{got}");
    assert_eq!((got["app"]["pinned_version"].clone(), got["app"]["last_update"]["by"].clone()), (json!(2), json!("bot")));

    // New permissions: the save waits and the token can't release it.
    let path = format!("/api/v2/artifacts/{id}");
    let (status, _) = call(&router, "PATCH", &path, &token, Some(json!({"capabilities": {"storage": true}}))).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(save(&router, &id, &token, 2, None).await["published"], false);
    assert!(refused(&patch_app(&router, &id, &token, publish(2, 3)).await));
    // With the permissions back, a new format still needs the owner.
    call(&router, "PATCH", &path, &token, Some(json!({"capabilities": {}}))).await;
    let (status, got) = call(&router, "POST", &format!("{path}/versions"), &token,
        Some(json!({"base_version": 3, "body": "# four", "body_format": "text/markdown"}))).await;
    assert_eq!((status, got["app_release"]["published"].clone()), (StatusCode::CREATED, json!(false)), "{got}");
    assert!(refused(&patch_app(&router, &id, &token, publish(2, 4)).await));
    assert_eq!(app_of(&router, &id, &owner).await["pinned_version"], 2);
    assert_eq!(patch_app(&router, &id, &token, publish(2, 3)).await.0, StatusCode::OK, "same permissions and format");
}

#[tokio::test]
async fn undo_keeps_the_mode_and_holds_the_next_bot_save() {
    let (router, _) = setup().await;
    let owner = who("ud_owner", None, None);
    let viewer = who("ud_viewer", None, None);
    let (id, _) = browser_app(&router, &owner, "Undo").await;
    share(&router, &owner, &id, "people", json!([{"principal_type": "user", "principal_id": "ud_viewer", "level": "view"}])).await;
    patch_app(&router, &id, &owner, json!({"expected_version": 1, "update_mode": "bots"})).await;
    let release = save(&router, &id, &owner, 1, Some("assistant")).await;
    assert_eq!(release, json!({"live_version": 2, "pending_version": null, "pending_permissions": null, "published": true,
        "update_mode": "bots", "can_undo": true, "previous_version": 1}));

    let (status, back) = patch_app(&router, &id, &owner, json!({"expected_version": 2, "version": 1})).await;
    assert_eq!(status, StatusCode::OK, "{back}");
    let app = &back["app"];
    assert_eq!((app["pinned_version"].clone(), app["pending_version"].clone()), (json!(1), json!(2)), "the undone version waits");
    assert_eq!((app["update_mode"].clone(), app["can_undo"].clone()), (json!("bots"), json!(false)));
    assert_eq!((app["last_update"]["by"].clone(), app["last_update"]["automatic"].clone()), (json!("owner"), json!(false)));

    let held = save(&router, &id, &owner, 2, Some("assistant")).await;
    assert_eq!((held["published"].clone(), held["live_version"].clone(), held["pending_version"].clone()), (json!(false), json!(1), json!(3)));
    let seen = app_of(&router, &id, &viewer).await;
    assert_eq!((seen["current_version"].clone(), seen["pending_version"].clone(), seen["last_update"].clone()),
        (json!(1), Value::Null, Value::Null), "a viewer is not told about drafts");

    // Even in bots mode a key or device can't put it back.
    let got = patch_app(&router, &id, &via(&owner, "device"), json!({"expected_version": 1, "version": 3})).await;
    assert!(refused(&got), "{got:?}");

    // The owner publishes, and bot saves go live again.
    assert_eq!(patch_app(&router, &id, &owner, json!({"expected_version": 1, "version": 3})).await.0, StatusCode::OK);
    assert_eq!(save(&router, &id, &owner, 3, Some("assistant")).await["published"], true);
}

#[tokio::test]
async fn only_putting_a_version_live_approves_a_waiting_drafts_permissions() {
    let (router, _) = setup().await;
    let owner = who("sn_owner", None, None);
    let (id, _) = browser_app(&router, &owner, "Snapshot").await;
    let path = format!("/api/v2/artifacts/{id}");
    call(&router, "PATCH", &path, &owner, Some(json!({"capabilities": {"storage": true}}))).await;
    save(&router, &id, &owner, 1, Some("assistant")).await;
    for (body, live, snapshot) in [
        (json!({"name": "New name", "tier": "browser"}), 1, json!({})),
        (json!({"name": "New name", "tier": "browser", "pinned_version": 1}), 1, json!({})),
        (json!({"name": "New name", "tier": "browser", "export_mcp": true}), 1, json!({"export_mcp": true})),
        (json!({"name": "New name", "tier": "browser", "pinned_version": 2}), 2, json!({"storage": true, "export_mcp": true})),
    ] {
        let (status, got) = call(&router, "PUT", &format!("{path}/app"), &owner, Some(body.clone())).await;
        assert_eq!(status, StatusCode::OK, "{got}");
        assert_eq!((got["app"]["pinned_version"].clone(), got["app"]["capability_snapshot"].clone()), (json!(live), snapshot), "{body}");
    }
}

#[tokio::test]
async fn changing_who_can_open_an_app_takes_effect_on_its_public_route() {
    let (router, _) = setup().await;
    let owner = who("ac_owner", None, None);
    let (id, slug) = browser_app(&router, &owner, "Access").await;
    assert_eq!(app_reads(&router, &slug, None).await, HIDDEN);
    assert_eq!(share(&router, &owner, &id, "link", json!([])).await.0, StatusCode::OK);
    assert_eq!(app_reads(&router, &slug, None).await, OPEN, "anyone with the link");
    assert_eq!(share(&router, &owner, &id, "private", json!([])).await.0, StatusCode::OK);
    assert_eq!(app_reads(&router, &slug, None).await, HIDDEN, "only me again");
    assert_eq!(app_of(&router, &id, &owner).await["install_scope"], "private");

    // A full app says it can't be opened by link, and refuses the change.
    let (status, _) = call(&router, "PUT", &format!("/api/v2/artifacts/{id}/app"), &owner,
        Some(json!({"name": "Access", "tier": "full"}))).await;
    assert_eq!(status, StatusCode::OK);
    let (_, sharing) = call(&router, "GET", &format!("/api/v2/artifacts/{id}/sharing"), &owner, None).await;
    assert_eq!(sharing["policy"]["link_allowed"], false, "{sharing}");
    let (status, got) = share(&router, &owner, &id, "link", json!([])).await;
    assert_eq!((status, got["code"].as_str()), (StatusCode::UNPROCESSABLE_ENTITY, Some("link_not_allowed")), "{got}");
}

#[tokio::test]
async fn new_permissions_go_live_only_when_a_person_approves_exactly_them() {
    let (router, _) = setup().await;
    let owner = who("ap_owner", None, None);
    let (id, _) = browser_app(&router, &owner, "Approve").await;
    let path = format!("/api/v2/artifacts/{id}");
    call(&router, "PUT", &format!("{path}/app"), &owner, Some(json!({"name": "Approve", "tier": "full", "export_mcp": true}))).await;
    patch_app(&router, &id, &owner, json!({"expected_version": 1, "update_mode": "bots"})).await;
    let caps = json!({"connectors": [{"connector": "gmail", "tools": ["send"]}]});
    call(&router, "PATCH", &path, &owner, Some(json!({"capabilities": caps}))).await;
    let waiting = save(&router, &id, &owner, 1, Some("assistant")).await;
    assert_eq!(waiting["pending_permissions"], json!({"added": ["Use Gmail"], "removed": [], "capabilities": caps}), "{waiting}");

    let publish = |approve: Option<Value>| {
        let mut body = json!({"expected_version": 1, "version": 2});
        if let Some(approve) = approve {
            body["approve_capabilities"] = approve;
        }
        body
    };
    // Nothing approved, an older review, and more than the version asks for.
    let wider = json!({"ai": true, "connectors": caps["connectors"]});
    for approve in [None, Some(json!({})), Some(wider)] {
        let (status, got) = patch_app(&router, &id, &owner, publish(approve.clone())).await;
        assert_eq!((status, got["code"].as_str()), (StatusCode::CONFLICT, Some("permissions_changed")), "{approve:?}: {got}");
    }
    assert!(refused(&patch_app(&router, &id, &via(&owner, "device"), publish(Some(caps.clone()))).await), "a device can't approve");
    let app = app_of(&router, &id, &owner).await;
    assert_eq!((app["pinned_version"].clone(), app["capability_snapshot"].clone()), (json!(1), json!({"export_mcp": true})));

    let (status, got) = patch_app(&router, &id, &owner, publish(Some(caps.clone()))).await;
    assert_eq!(status, StatusCode::OK, "{got}");
    assert_eq!((got["app"]["pinned_version"].clone(), got["app"]["pending_permissions"].clone()), (json!(2), Value::Null));
    assert_eq!(got["app"]["capability_snapshot"], json!({"connectors": caps["connectors"], "export_mcp": true}));
}

#[tokio::test]
async fn a_waiting_drafts_permissions_change_nothing_live_and_do_not_block_undo() {
    let (router, _) = setup().await;
    let owner = who("wd_owner", None, None);
    let id = create(&router, &owner, "page", "Waiting").await;
    let path = format!("/api/v2/artifacts/{id}");
    let connector = |tools: Value| json!({"connectors": [{"connector": "gmail", "tools": tools}]});
    call(&router, "PATCH", &path, &owner, Some(json!({"capabilities": connector(json!(["read"]))}))).await;
    let (status, made) = call(&router, "PUT", &format!("{path}/app"), &owner, Some(json!({"name": "Waiting", "tier": "full"}))).await;
    assert_eq!(status, StatusCode::OK, "{made}");
    patch_app(&router, &id, &owner, json!({"expected_version": 1, "update_mode": "mine"})).await;
    assert_eq!(save(&router, &id, &owner, 1, None).await["published"], true);

    // The draft swaps one approved tool for a stronger one.
    call(&router, "PATCH", &path, &owner, Some(json!({"capabilities": connector(json!(["send"]))}))).await;
    let held = save(&router, &id, &owner, 2, None).await;
    assert_eq!((held["published"].clone(), held["can_undo"].clone()), (json!(false), json!(true)), "{held}");
    assert_eq!(held["pending_permissions"]["added"], json!(["Use more Gmail actions"]));
    let context = format!("/api/v2/artifact-runtime/{id}/context");
    let (_, live) = call(&router, "GET", &context, &owner, None).await;
    assert_eq!(live["capabilities"], connector(json!(["read"])), "{live}");

    let (status, back) = patch_app(&router, &id, &owner, json!({"expected_version": 2, "version": 1})).await;
    assert_eq!(status, StatusCode::OK, "{back}");
    assert_eq!((back["app"]["pinned_version"].clone(), back["app"]["capability_snapshot"].clone()), (json!(1), connector(json!(["read"]))));
    let (_, live) = call(&router, "GET", &context, &owner, None).await;
    assert_eq!(live["capabilities"], connector(json!(["read"])), "{live}");
}
