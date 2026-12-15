//! Cloud-only private picked Drive. No local mount or native redirect claims.
use super::account_projects::member;
use crate::{
    services::drive_google::{self as drive, Error},
    ApiState,
};
use axum::{
    body::{Body, Bytes},
    extract::{DefaultBodyLimit, Path, Query, State},
    http::{HeaderMap, Method, Request, Uri},
    middleware::{self, Next},
    response::{IntoResponse, Redirect, Response},
    routing::{get, post},
    Json, Router,
};
use serde::Deserialize;
use serde_json::Value;
use std::sync::Arc;
use uuid::Uuid;

async fn private_headers(request: Request<Body>, next: Next) -> Response {
    let mut response = next.run(request).await;
    if response.status().is_client_error() || response.status().is_server_error() {
        let is_json = response
            .headers()
            .get("content-type")
            .and_then(|h| h.to_str().ok())
            .is_some_and(|h| h.starts_with("application/json"));
        if !is_json {
            let status = response.status().as_u16();
            response = Error::new(
                status,
                match status {
                    413 => "request_too_large",
                    401 => "unauthorized",
                    403 => "forbidden",
                    _ => "bad_request",
                },
            )
            .into_response();
        }
    }
    response
        .headers_mut()
        .insert("cache-control", "no-store".parse().unwrap());
    response
        .headers_mut()
        .insert("referrer-policy", "no-referrer".parse().unwrap());
    response
}
pub fn routes() -> Router<Arc<ApiState>> {
    Router::new()
        .route("/api/v1/drive/google/config", get(config))
        .route("/api/v1/drive/google/start", post(start))
        .route("/api/v1/drive/google/callback", get(callback))
        .route("/api/v1/drive/google/status", get(status))
        .route("/api/v1/drive/google/connect", post(connect))
        .route("/api/v1/drive/google/picked", post(picked))
        .route("/api/v1/drive/google/disconnect", post(disconnect))
        .route("/api/v1/drive/google/search", post(search))
        .route("/api/v1/drive/google/files/:id/text", get(text))
        .layer(DefaultBodyLimit::max(16_384))
        .layer(middleware::from_fn(private_headers))
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Start {
    flow: Option<String>,
    return_to: Option<String>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Empty {}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Picked {
    file_ids: Vec<String>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Search {
    query: String,
    limit: Option<usize>,
}
#[derive(Deserialize)]
struct Callback {
    state: String,
    code: Option<String>,
    scope: Option<String>,
    error: Option<String>,
}
fn parse<T: serde::de::DeserializeOwned>(body: &[u8]) -> Result<T, Error> {
    serde_json::from_slice(body).map_err(|_| Error::new(400, "bad_request"))
}
async fn config(State(state): State<Arc<ApiState>>) -> Json<Value> {
    Json(drive::capability(&state))
}
async fn start(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    method: Method,
    uri: Uri,
    body: Bytes,
) -> Response {
    let who = match member(&state, &headers, &method, &uri, &body).await {
        Ok(w) => w,
        Err(r) => return r,
    };
    let b: Start = match parse(&body) {
        Ok(b) => b,
        Err(e) => return e.into_response(),
    };
    if b.flow.as_deref().is_some_and(|s| s != "web") {
        return Error::new(400, "unsupported_flow").into_response();
    }
    match drive::start(
        &state,
        &who.user,
        who.org.as_deref().unwrap_or(""),
        b.return_to.as_deref(),
    )
    .await
    {
        Ok(v) => Json(v).into_response(),
        Err(e) => e.into_response(),
    }
}
async fn callback(State(state): State<Arc<ApiState>>, Query(q): Query<Callback>) -> Response {
    match drive::callback(
        &state,
        &q.state,
        q.code.as_deref(),
        q.scope.as_deref(),
        q.error.is_some(),
    )
    .await
    {
        Ok((ret, success)) => Redirect::to(&format!(
            "{ret}?drive={}",
            if success { "connected" } else { "error" }
        ))
        .into_response(),
        Err(e) => e.into_response(),
    }
}
async fn status(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    method: Method,
    uri: Uri,
) -> Response {
    let who = match member(&state, &headers, &method, &uri, &[]).await {
        Ok(w) => w,
        Err(r) => return r,
    };
    match drive::status(&state, &who.user, who.org.as_deref().unwrap_or("")).await {
        Ok(v) => Json(v).into_response(),
        Err(e) => e.into_response(),
    }
}
async fn connect(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    method: Method,
    uri: Uri,
    body: Bytes,
) -> Response {
    let who = match member(&state, &headers, &method, &uri, &body).await {
        Ok(w) => w,
        Err(r) => return r,
    };
    if let Err(e) = parse::<Empty>(&body) {
        return e.into_response();
    }
    match drive::picker_token(&state, &who.user, who.org.as_deref().unwrap_or("")).await {
        Ok(v) => Json(v).into_response(),
        Err(e) => e.into_response(),
    }
}
async fn picked(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    method: Method,
    uri: Uri,
    body: Bytes,
) -> Response {
    let who = match member(&state, &headers, &method, &uri, &body).await {
        Ok(w) => w,
        Err(r) => return r,
    };
    let b: Picked = match parse(&body) {
        Ok(b) => b,
        Err(e) => return e.into_response(),
    };
    match drive::picked(
        &state,
        &who.user,
        who.org.as_deref().unwrap_or(""),
        &b.file_ids,
    )
    .await
    {
        Ok(v) => Json(v).into_response(),
        Err(e) => e.into_response(),
    }
}
async fn disconnect(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    method: Method,
    uri: Uri,
    body: Bytes,
) -> Response {
    let who = match member(&state, &headers, &method, &uri, &body).await {
        Ok(w) => w,
        Err(r) => return r,
    };
    if let Err(e) = parse::<Empty>(&body) {
        return e.into_response();
    }
    match drive::disconnect(&state, &who.user, who.org.as_deref().unwrap_or("")).await {
        Ok(v) => Json(v).into_response(),
        Err(e) => e.into_response(),
    }
}
async fn search(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    method: Method,
    uri: Uri,
    body: Bytes,
) -> Response {
    let who = match member(&state, &headers, &method, &uri, &body).await {
        Ok(w) => w,
        Err(r) => return r,
    };
    let b: Search = match parse(&body) {
        Ok(b) => b,
        Err(e) => return e.into_response(),
    };
    match drive::search(
        &state,
        &who.user,
        who.org.as_deref().unwrap_or(""),
        &b.query,
        b.limit.unwrap_or(10),
    )
    .await
    {
        Ok(v) => Json(v).into_response(),
        Err(e) => e.into_response(),
    }
}
async fn text(
    State(state): State<Arc<ApiState>>,
    Path(id): Path<Uuid>,
    headers: HeaderMap,
    method: Method,
    uri: Uri,
) -> Response {
    let who = match member(&state, &headers, &method, &uri, &[]).await {
        Ok(w) => w,
        Err(r) => return r,
    };
    match drive::read(&state, &who.user, who.org.as_deref().unwrap_or(""), id).await {
        Ok(v) => Json(v).into_response(),
        Err(e) => e.into_response(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::routes::test_support::{test_state, MockGateway};
    use axum::{
        body::{to_bytes, Body},
        http::{Request, StatusCode},
    };
    use serde_json::json;
    use sqlx::Row;
    use tower::ServiceExt;

    // Regression fixture uses real Postgres tables/transactions. No provider
    // request is made: these cases stop before token exchange/content fetch.
    async fn context() -> Arc<ApiState> {
        let base = test_state(Arc::new(MockGateway::new(None, vec![]))).await;
        let schema: String = sqlx::query_scalar("SELECT current_schema()")
            .fetch_one(&base.db)
            .await
            .unwrap();
        // The lifecycle lease deliberately holds a dedicated connection while
        // storage work commits. This fixture therefore needs >1 connection.
        let db = sqlx::postgres::PgPoolOptions::new()
            .max_connections(6)
            .after_connect(move |c, _| {
                let schema = schema.clone();
                Box::pin(async move {
                    sqlx::query("SELECT set_config('search_path',$1,false)")
                        .bind(schema)
                        .execute(c)
                        .await?;
                    Ok(())
                })
            })
            .connect_with(base.db.connect_options().as_ref().clone())
            .await
            .unwrap();
        sqlx::raw_sql(include_str!("../../migrations_pg/182_drive_google.sql"))
            .execute(&db)
            .await
            .unwrap();
        sqlx::raw_sql("CREATE TABLE user_files(id UUID PRIMARY KEY,user_id TEXT NOT NULL,key TEXT NOT NULL,name TEXT,bytes BIGINT,deleted_at TIMESTAMPTZ)").execute(&db).await.unwrap();
        let mut state = Arc::try_unwrap(base).ok().unwrap();
        state.db = db;
        state.credential_cipher = Some(Arc::new(allternit_cloud_core::CredentialCipher::new(
            "drive regression key",
        )));
        Arc::new(state)
    }
    fn request(method: &str, path: &str, body: Value, user: &str, tenant: &str) -> Request<Body> {
        Request::builder()
            .method(method)
            .uri(path)
            .header("content-type", "application/json")
            .header("x-test-session-user", user)
            .header("x-test-session-org", tenant)
            .body(Body::from(body.to_string()))
            .unwrap()
    }
    async fn value(response: Response) -> Value {
        serde_json::from_slice(&to_bytes(response.into_body(), 2_000_000).await.unwrap()).unwrap()
    }
    struct Env(Vec<(&'static str, Option<std::ffi::OsString>)>);
    impl Env {
        fn configured() -> Self {
            let vars = [
                (
                    "DRIVE_GOOGLE_WEB_CLIENT_ID",
                    "web.apps.googleusercontent.com",
                ),
                ("DRIVE_GOOGLE_WEB_CLIENT_SECRET", "test-secret"),
                ("DRIVE_GOOGLE_PICKER_API_KEY", "test-key"),
                ("DRIVE_GOOGLE_APP_ID", "12345"),
                ("DRIVE_GOOGLE_CALLBACK_URL", drive::CALLBACK),
                ("ALLTERNIT_R2_ENDPOINT", "https://r2.invalid"),
                ("ALLTERNIT_R2_ACCESS_KEY", "test-key"),
                ("ALLTERNIT_R2_SECRET", "test-secret"),
            ];
            let old = vars
                .iter()
                .map(|(k, _)| (*k, std::env::var_os(k)))
                .collect();
            for (k, v) in vars {
                std::env::set_var(k, v)
            }
            Self(old)
        }
    }
    impl Drop for Env {
        fn drop(&mut self) {
            for (k, v) in self.0.drain(..) {
                match v {
                    Some(v) => std::env::set_var(k, v),
                    None => std::env::remove_var(k),
                }
            }
        }
    }

    #[tokio::test]
    #[serial_test::serial]
    async fn callback_state_is_durable_owner_bound_and_one_use() {
        let _env = Env::configured();
        let state = context().await;
        let start = drive::start(&state, "owner", "tenant", None)
            .await
            .unwrap_or_else(|_| panic!("start"));
        let url = url::Url::parse(start["url"].as_str().unwrap()).unwrap();
        let nonce = url
            .query_pairs()
            .find(|(k, _)| k == "state")
            .unwrap()
            .1
            .into_owned();
        let row = sqlx::query("SELECT user_id,tenant,sealed_verifier FROM drive_google_states")
            .fetch_one(&state.db)
            .await
            .unwrap();
        assert_eq!(row.get::<String, _>("user_id"), "owner");
        assert_eq!(row.get::<String, _>("tenant"), "tenant");
        assert!(!row.get::<String, _>("sealed_verifier").is_empty());
        // Cancellation consumes state without contacting Google.
        let (_, success) = drive::callback(&state, &nonce, None, None, true)
            .await
            .unwrap_or_else(|_| panic!("callback"));
        assert!(!success);
        assert_eq!(
            drive::callback(&state, &nonce, None, None, true)
                .await
                .err()
                .unwrap()
                .code,
            "bad_state"
        );
    }
    #[tokio::test]
    #[serial_test::serial]
    async fn rejects_scope_escalation_redirects_native_and_unbound_code() {
        let _env = Env::configured();
        let state = context().await;
        let app = routes().with_state(state.clone());
        let redirect = app
            .clone()
            .oneshot(request(
                "POST",
                "/api/v1/drive/google/start",
                json!({"return_to":"https://ai.allternit.com.evil/"}),
                "u",
                "t",
            ))
            .await
            .unwrap();
        assert_eq!(redirect.status(), StatusCode::BAD_REQUEST);
        let native = app
            .clone()
            .oneshot(request(
                "POST",
                "/api/v1/drive/google/start",
                json!({"flow":"ios"}),
                "u",
                "t",
            ))
            .await
            .unwrap();
        assert_eq!(value(native).await["error"]["code"], "unsupported_flow");
        let code = app
            .clone()
            .oneshot(request(
                "POST",
                "/api/v1/drive/google/connect",
                json!({"code":"unbound","redirect_uri":"https://evil/"}),
                "u",
                "t",
            ))
            .await
            .unwrap();
        assert_eq!(code.status(), StatusCode::BAD_REQUEST);
        let start = drive::start(&state, "u", "t", None)
            .await
            .unwrap_or_else(|_| panic!("start"));
        let nonce = url::Url::parse(start["url"].as_str().unwrap())
            .unwrap()
            .query_pairs()
            .find(|(k, _)| k == "state")
            .unwrap()
            .1
            .into_owned();
        let (_, ok) = drive::callback(
            &state,
            &nonce,
            Some("never-exchanged"),
            Some("https://www.googleapis.com/auth/drive"),
            false,
        )
        .await
        .unwrap_or_else(|_| panic!("callback"));
        assert!(!ok);
        let left: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM drive_google_states")
            .fetch_one(&state.db)
            .await
            .unwrap();
        assert_eq!(left, 0);
    }
    #[tokio::test]
    async fn private_file_identity_never_crosses_owner_or_tenant_and_bounds_fail_before_provider() {
        let state = context().await;
        let app = routes().with_state(state.clone());
        // The advisory lease is database-wide even when fixtures use separate
        // schemas. Do not contend with the disconnect test's deliberate lock.
        let owner = Uuid::new_v4().to_string();
        let source = Uuid::new_v4();
        let generation = Uuid::new_v4();
        sqlx::query("INSERT INTO drive_google_connections(user_id,tenant,source_id,generation) VALUES($3,'org',$1,$2)").bind(source).bind(generation).bind(&owner).execute(&state.db).await.unwrap();
        sqlx::query("INSERT INTO drive_google_files(id,user_id,tenant,generation,google_id,name,text_body) VALUES($1,$3,'org',$2,'explicit','private','secret')").bind(Uuid::new_v4()).bind(generation).bind(&owner).execute(&state.db).await.unwrap();
        for (user, tenant) in [("other", "org"), (owner.as_str(), "other")] {
            let response = app
                .clone()
                .oneshot(request(
                    "GET",
                    "/api/v1/drive/google/status",
                    json!({}),
                    user,
                    tenant,
                ))
                .await
                .unwrap();
            let v = value(response).await;
            assert_eq!(v["files"], json!([]));
            assert_eq!(v["connected"], false);
        }
        let oversized = app
            .clone()
            .oneshot(request(
                "POST",
                "/api/v1/drive/google/picked",
                json!({"file_ids":["a".repeat(20_000)]}),
                &owner,
                "org",
            ))
            .await
            .unwrap();
        assert_eq!(oversized.status(), StatusCode::PAYLOAD_TOO_LARGE);
        assert_eq!(value(oversized).await["error"]["code"], "request_too_large");
        for ids in [
            json!(["../../secret"]),
            json!(["dup", "dup"]),
            json!(vec!["file"; 21]),
        ] {
            let response = app
                .clone()
                .oneshot(request(
                    "POST",
                    "/api/v1/drive/google/picked",
                    json!({"file_ids":ids}),
                    &owner,
                    "org",
                ))
                .await
                .unwrap();
            assert_eq!(response.status(), StatusCode::BAD_REQUEST);
        }
    }
    #[tokio::test]
    async fn disconnect_cannot_race_refresh_and_hides_copy_durably_without_r2() {
        let state = context().await;
        let generation = Uuid::new_v4();
        let file = Uuid::new_v4();
        let copy = Uuid::new_v4();
        sqlx::query("INSERT INTO drive_google_connections(user_id,tenant,source_id,generation) VALUES('owner','org',$1,$2)").bind(Uuid::new_v4()).bind(generation).execute(&state.db).await.unwrap();
        sqlx::query(
            "INSERT INTO user_files(id,user_id,key,bytes) VALUES($1,'owner','private-key',6)",
        )
        .bind(copy)
        .execute(&state.db)
        .await
        .unwrap();
        sqlx::query("INSERT INTO drive_google_files(id,user_id,tenant,generation,google_id,text_body,copy_id) VALUES($1,'owner','org',$2,'explicit','secret',$3)").bind(file).bind(generation).bind(copy).execute(&state.db).await.unwrap();
        let refresh = drive::lease(&state.db, "owner")
            .await
            .unwrap_or_else(|_| panic!("lease"));
        assert_eq!(
            drive::disconnect(&state, "owner", "org")
                .await
                .err()
                .unwrap()
                .code,
            "busy"
        );
        refresh.rollback().await.unwrap();
        drive::disconnect(&state, "owner", "org")
            .await
            .unwrap_or_else(|_| panic!("disconnect"));
        let v = drive::status(&state, "owner", "org")
            .await
            .unwrap_or_else(|_| panic!("status"));
        assert_eq!(v["connected"], false);
        assert_eq!(v["files"], json!([]));
        assert_eq!(v["cleanup_pending"], true);
        let hidden: bool =
            sqlx::query_scalar("SELECT deleted_at IS NOT NULL FROM user_files WHERE id=$1")
                .bind(copy)
                .fetch_one(&state.db)
                .await
                .unwrap();
        assert!(hidden);
        let receipts: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM drive_google_cleanup WHERE copy_id=$1")
                .bind(copy)
                .fetch_one(&state.db)
                .await
                .unwrap();
        assert_eq!(receipts, 1);
        let now:Uuid=sqlx::query_scalar("SELECT generation FROM drive_google_connections WHERE user_id='owner' AND tenant='org'").fetch_one(&state.db).await.unwrap();
        assert_ne!(generation, now);
    }
}
