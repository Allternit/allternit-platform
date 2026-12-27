//! The person's Look (wallpaper, glass, logo), following them across devices
//! with no computer. Look panel plan, step 2. Contract fixture:
//! `contracts/look.example.json`.
//!
//! - `GET /api/v1/account/look` → the document, or `null` when none is saved.
//! - `PUT /api/v1/account/look` `{ baseRev, doc }` → the saved document with
//!   `rev = baseRev + 1`. When `baseRev` is not the stored rev (0 when nothing
//!   is saved), 409 with the current document (or `null`) as the body.
//!
//! The document is the client's: the server checks `v == 1` and the size limits
//! and keeps every field. It is stored in `account_prefs` under key `look`.
//!
//! Photo bytes are in [`photos`], which shares nothing with the document routes
//! and can be removed on its own.
//!
//! Auth: a Clerk session, or an API token with the `account` scope
//! ([`crate::auth::resolve_user_scoped`]); none is 401. Never gated on
//! compute. Erased with the account (`account_prefs`, `user_files`).

use std::sync::Arc;

use axum::{
    body::Bytes,
    extract::{DefaultBodyLimit, State},
    http::{header, HeaderMap, HeaderValue, StatusCode},
    response::{IntoResponse, Response},
    routing::get,
    Json, Router,
};
use serde_json::{json, Value};
use sqlx::PgPool;

use crate::error::ApiError;
use crate::routes::files::reply;
use crate::services::user_files::{Failure, Refusal};
use crate::ApiState;

/// The `account_prefs.key` the look document is stored under.
pub const LOOK_KEY: &str = "look";
/// Largest document, as compact JSON.
pub const MAX_DOC_BYTES: usize = 64 * 1024;
/// Largest PUT body read; leaves room for a client that indents its JSON.
const MAX_PUT_BODY_BYTES: usize = 4 * MAX_DOC_BYTES;
const MAX_SCREENS: usize = 128;
const MAX_PHOTOS: usize = 12;

pub fn routes() -> Router<Arc<ApiState>> {
    document_routes().merge(photos::routes())
}

fn document_routes() -> Router<Arc<ApiState>> {
    Router::new().route(
        "/api/v1/account/look",
        get(get_look).put(put_look).layer(DefaultBodyLimit::max(MAX_PUT_BODY_BYTES)),
    )
}

fn private(result: Result<Response, ApiError>) -> Response {
    let mut response = result.unwrap_or_else(IntoResponse::into_response);
    response.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("private, no-store"));
    response
}

/// A `{code, message}` refusal with this status.
fn refused(status: u16, code: &'static str, message: impl Into<String>) -> Result<Response, ApiError> {
    reply(Failure::Refused(Refusal { status, code, message: message.into() }))
}

async fn signed_in(state: &ApiState, headers: &HeaderMap) -> Result<String, ApiError> {
    Ok(crate::auth::resolve_user_scoped(&state.db, headers, "account").await?.id)
}

/// Why a document is refused.
#[derive(Debug, PartialEq)]
pub enum DocError {
    TooLarge,
    Invalid(&'static str),
}

pub fn validate_look(doc: &Value) -> Result<(), DocError> {
    let object = doc.as_object().ok_or(DocError::Invalid("doc must be a JSON object."))?;
    if object.get("v").and_then(Value::as_u64) != Some(1) {
        return Err(DocError::Invalid("doc.v must be 1."));
    }
    if doc.to_string().len() > MAX_DOC_BYTES {
        return Err(DocError::TooLarge);
    }
    let screens = object.get("screens").and_then(Value::as_object).ok_or(DocError::Invalid("doc.screens must be an object."))?;
    if screens.len() > MAX_SCREENS {
        return Err(DocError::Invalid("At most 128 screens."));
    }
    let list = object.get("photos").and_then(Value::as_array).ok_or(DocError::Invalid("doc.photos must be an array."))?;
    if list.len() > MAX_PHOTOS {
        return Err(DocError::Invalid("At most 12 photos."));
    }
    Ok(())
}

/// Outcome of a save.
#[derive(Debug, PartialEq)]
pub enum Saved {
    Stored(Value),
    /// `baseRev` was stale: what is stored now, `null` when nothing is.
    Conflict(Value),
}

/// Replace the document when `base_rev` is still the stored rev.
pub async fn save_look(db: &PgPool, user: &str, base_rev: u64, mut doc: Value) -> Result<Saved, ApiError> {
    let mut tx = db.begin().await?;
    // FOR UPDATE locks nothing without a row. Insert a JSON null placeholder
    // first: a concurrent first write waits on it, then reads what was saved.
    // A refused save rolls the placeholder back.
    sqlx::query("INSERT INTO account_prefs (user_id, key, value) VALUES ($1, $2, 'null'::jsonb) ON CONFLICT (user_id, key) DO NOTHING")
        .bind(user)
        .bind(LOOK_KEY)
        .execute(&mut *tx)
        .await?;
    let current: Value = sqlx::query_scalar("SELECT value FROM account_prefs WHERE user_id = $1 AND key = $2 FOR UPDATE")
        .bind(user)
        .bind(LOOK_KEY)
        .fetch_one(&mut *tx)
        .await?;
    if current.get("rev").and_then(Value::as_u64).unwrap_or(0) != base_rev {
        tx.rollback().await?;
        return Ok(Saved::Conflict(current));
    }
    if let Some(object) = doc.as_object_mut() {
        object.insert("rev".to_string(), json!(base_rev.saturating_add(1)));
    }
    sqlx::query("UPDATE account_prefs SET value = $3, updated_at = now() WHERE user_id = $1 AND key = $2")
        .bind(user)
        .bind(LOOK_KEY)
        .bind(&doc)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(Saved::Stored(doc))
}

async fn get_look(State(state): State<Arc<ApiState>>, headers: HeaderMap) -> Response {
    private(
        async {
            let user = signed_in(&state, &headers).await?;
            let saved = crate::routes::account_prefs::read_pref(&state.db, &user, LOOK_KEY).await?;
            Ok(Json(saved.unwrap_or(Value::Null)).into_response())
        }
        .await,
    )
}

async fn put_look(State(state): State<Arc<ApiState>>, headers: HeaderMap, body: Bytes) -> Response {
    private(
        async {
            let user = signed_in(&state, &headers).await?;
            let bad = || ApiError::BadRequest("Expected a JSON body { baseRev, doc }.".to_string());
            let mut parsed: Value = serde_json::from_slice(&body).map_err(|_| bad())?;
            let base_rev = parsed.get("baseRev").and_then(Value::as_u64).ok_or_else(bad)?;
            let doc = parsed.get_mut("doc").map(Value::take).ok_or_else(bad)?;
            match validate_look(&doc) {
                Ok(()) => {}
                Err(DocError::TooLarge) => return refused(413, "look-too-large", "The look holds at most 64 KB."),
                Err(DocError::Invalid(message)) => return Err(ApiError::BadRequest(message.to_string())),
            }
            Ok(match save_look(&state.db, &user, base_rev, doc).await? {
                Saved::Stored(doc) => Json(doc).into_response(),
                Saved::Conflict(current) => (StatusCode::CONFLICT, Json(current)).into_response(),
            })
        }
        .await,
    )
}

pub mod photos {
    //! Wallpaper photo bytes, private to their owner.
    //!
    //! - `POST /api/v1/account/look/photos` (JPEG body, at most 2 MB) → 201
    //!   `{ id }`. 400 not a JPEG; 409 `photo-limit` (12); 413
    //!   `photo-too-large`, and the plan caps of `services::user_files`.
    //! - `GET /api/v1/account/look/photos/:id` → the bytes.
    //! - `DELETE /api/v1/account/look/photos/:id` → 204.
    //!
    //! The bytes are ordinary `user_files` rows, so they count against the
    //! plan and are erased with the account. An `account_prefs` row
    //! `look-photo:<fileId>`, written only here, marks a file as a look photo:
    //! GET and DELETE answer 404 for any file without the caller's own marker,
    //! whatever its name or type.

    use std::sync::Arc;

    use axum::{
        body::Bytes,
        extract::{DefaultBodyLimit, Path, State},
        http::{header, HeaderMap, StatusCode},
        response::{IntoResponse, Response},
        routing::{get, post},
        Json, Router,
    };
    use chrono::Utc;
    use serde_json::json;
    use sqlx::PgPool;
    use uuid::Uuid;

    use super::{private, refused, signed_in, MAX_PHOTOS};
    use crate::error::ApiError;
    use crate::routes::files::{reply, store};
    use crate::services::r2::ObjectStore;
    use crate::services::user_files::{self, Failure, Refusal};
    use crate::services::voice_usage;
    use crate::ApiState;

    pub const MAX_PHOTO_BYTES: usize = 2 * 1024 * 1024;
    /// Above the photo limit, so a slightly large photo gets the JSON refusal.
    const MAX_UPLOAD_BODY_BYTES: usize = MAX_PHOTO_BYTES + 1024 * 1024;
    const MARKER_PREFIX: &str = "look-photo:";

    pub(super) fn routes() -> Router<Arc<ApiState>> {
        Router::new()
            .route(
                "/api/v1/account/look/photos",
                post(upload).layer(DefaultBodyLimit::max(MAX_UPLOAD_BODY_BYTES)),
            )
            .route("/api/v1/account/look/photos/:id", get(download).delete(remove))
    }

    fn marker(id: Uuid) -> String {
        format!("{MARKER_PREFIX}{id}")
    }

    fn refusal(status: u16, code: &'static str, message: &str) -> Failure {
        Failure::Refused(Refusal { status, code, message: message.to_string() })
    }

    fn not_found() -> Failure {
        refusal(404, "not-found", "No such photo.")
    }

    fn limit_reached() -> Failure {
        refusal(409, "photo-limit", "At most 12 photos. Delete one first.")
    }

    /// Look photos whose file is still live.
    async fn count(conn: &mut sqlx::PgConnection, user: &str) -> Result<i64, sqlx::Error> {
        sqlx::query_scalar(
            "SELECT COUNT(*) FROM account_prefs p JOIN user_files f
               ON f.user_id = p.user_id AND p.key = $2 || f.id::text AND f.deleted_at IS NULL
             WHERE p.user_id = $1",
        )
        .bind(user)
        .bind(MARKER_PREFIX)
        .fetch_one(conn)
        .await
    }

    /// The object key of one of this user's look photos.
    async fn owned_key(db: &PgPool, user: &str, id: Uuid) -> Result<String, Failure> {
        let key: Option<String> = sqlx::query_scalar(
            "SELECT f.key FROM account_prefs p JOIN user_files f
               ON f.user_id = p.user_id AND f.id = $3 AND f.deleted_at IS NULL
             WHERE p.user_id = $1 AND p.key = $2",
        )
        .bind(user)
        .bind(marker(id))
        .bind(id)
        .fetch_optional(db)
        .await?;
        key.ok_or_else(not_found)
    }

    /// Record the marker, holding a per-user lock so parallel uploads cannot
    /// pass the limit together.
    async fn mark(db: &PgPool, user: &str, id: Uuid) -> Result<(), Failure> {
        let mut tx = db.begin().await?;
        sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1, 202))").bind(user).execute(&mut *tx).await?;
        if count(&mut tx, user).await? >= MAX_PHOTOS as i64 {
            return Err(limit_reached());
        }
        sqlx::query("INSERT INTO account_prefs (user_id, key, value) VALUES ($1, $2, $3)")
            .bind(user)
            .bind(marker(id))
            .bind(json!({ "fileId": id }))
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(())
    }

    pub async fn add_photo(db: &PgPool, objects: &dyn ObjectStore, user: &str, plan: &str, data: Vec<u8>) -> Result<Uuid, Failure> {
        // Checked again under the lock; this one avoids a wasted upload.
        if count(&mut *db.acquire().await?, user).await? >= MAX_PHOTOS as i64 {
            return Err(limit_reached());
        }
        let stored = user_files::store_bytes(db, objects, user, plan, "look-photo.jpg", "image/jpeg", data, Utc::now()).await?;
        let id = stored["fileId"]
            .as_str()
            .and_then(|s| Uuid::parse_str(s).ok())
            .ok_or_else(|| Failure::Api(ApiError::Internal("stored file has no id".to_string())))?;
        if let Err(e) = mark(db, user, id).await {
            if let Err(cleanup) = user_files::delete_file(db, objects, user, id, Utc::now()).await {
                tracing::warn!(error = ?cleanup, "look photos: could not remove an unrecorded upload");
            }
            return Err(e);
        }
        Ok(id)
    }

    pub async fn read_photo(db: &PgPool, objects: &dyn ObjectStore, user: &str, id: Uuid) -> Result<Vec<u8>, Failure> {
        let key = owned_key(db, user, id).await?;
        match objects.get(user_files::BUCKET, &key).await {
            Ok(Some(data)) => Ok(data),
            Ok(None) => Err(not_found()),
            Err(e) => {
                tracing::warn!(error = %e, "look photos: R2 read failed");
                Err(refusal(502, "storage-error", "File storage did not answer. Try again."))
            }
        }
    }

    pub async fn delete_photo(db: &PgPool, objects: &dyn ObjectStore, user: &str, id: Uuid) -> Result<(), Failure> {
        owned_key(db, user, id).await?;
        user_files::delete_file(db, objects, user, id, Utc::now()).await?;
        sqlx::query("DELETE FROM account_prefs WHERE user_id = $1 AND key = $2")
            .bind(user)
            .bind(marker(id))
            .execute(db)
            .await?;
        Ok(())
    }

    async fn upload(State(state): State<Arc<ApiState>>, headers: HeaderMap, body: Bytes) -> Response {
        private(
            async {
                let user = signed_in(&state, &headers).await?;
                if body.len() > MAX_PHOTO_BYTES {
                    return refused(413, "photo-too-large", "A photo holds at most 2 MB.");
                }
                if !body.starts_with(&[0xFF, 0xD8, 0xFF]) {
                    return Err(ApiError::BadRequest("Send the photo as a JPEG.".to_string()));
                }
                let plan = voice_usage::plan_for_user(&state.db, &user).await?;
                let r2 = match store() {
                    Ok(r2) => r2,
                    Err(f) => return reply(f),
                };
                match add_photo(&state.db, &r2, &user, &plan, body.to_vec()).await {
                    Ok(id) => Ok((StatusCode::CREATED, Json(json!({ "id": id }))).into_response()),
                    Err(f) => reply(f),
                }
            }
            .await,
        )
    }

    async fn download(State(state): State<Arc<ApiState>>, headers: HeaderMap, Path(id): Path<String>) -> Response {
        private(
            async {
                let user = signed_in(&state, &headers).await?;
                let Ok(id) = Uuid::parse_str(&id) else { return reply(not_found()) };
                // Ownership first: a stranger gets 404 even when storage is down.
                if let Err(f) = owned_key(&state.db, &user, id).await {
                    return reply(f);
                }
                let r2 = match store() {
                    Ok(r2) => r2,
                    Err(f) => return reply(f),
                };
                match read_photo(&state.db, &r2, &user, id).await {
                    Ok(data) => Ok((
                        [(header::CONTENT_TYPE, "image/jpeg"), (header::X_CONTENT_TYPE_OPTIONS, "nosniff")],
                        data,
                    )
                        .into_response()),
                    Err(f) => reply(f),
                }
            }
            .await,
        )
    }

    async fn remove(State(state): State<Arc<ApiState>>, headers: HeaderMap, Path(id): Path<String>) -> Response {
        private(
            async {
                let user = signed_in(&state, &headers).await?;
                let Ok(id) = Uuid::parse_str(&id) else { return reply(not_found()) };
                if let Err(f) = owned_key(&state.db, &user, id).await {
                    return reply(f);
                }
                let r2 = match store() {
                    Ok(r2) => r2,
                    Err(f) => return reply(f),
                };
                match delete_photo(&state.db, &r2, &user, id).await {
                    Ok(()) => Ok(StatusCode::NO_CONTENT.into_response()),
                    Err(f) => reply(f),
                }
            }
            .await,
        )
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use crate::auth::dev_token::{ALLOW_DEV_TOKEN_ENV, DEV_TOKEN_ENV_LOCK};
        use crate::routes::account_look::tests::{router_and_db, send};
        use crate::routes::test_support::authed_request;
        use crate::services::r2::R2Error;
        use axum::body::Body;
        use axum::http::Request;
        use std::{collections::HashMap, sync::Mutex, time::Duration};

        const PATH: &str = "/api/v1/account/look/photos";

        #[derive(Default)]
        struct Fake {
            objects: Mutex<HashMap<String, Vec<u8>>>,
        }

        #[async_trait::async_trait]
        impl ObjectStore for Fake {
            fn presign_get(&self, _b: &str, _k: &str, _t: Duration) -> Result<String, R2Error> {
                Err(R2Error::Unavailable)
            }
            async fn head(&self, _b: &str, k: &str) -> Result<Option<u64>, R2Error> {
                Ok(self.objects.lock().unwrap().get(k).map(|v| v.len() as u64))
            }
            async fn put(&self, _b: &str, k: &str, bytes: Vec<u8>, _c: &str) -> Result<(), R2Error> {
                self.objects.lock().unwrap().insert(k.to_string(), bytes);
                Ok(())
            }
            async fn delete(&self, _b: &str, k: &str) -> Result<(), R2Error> {
                self.objects.lock().unwrap().remove(k);
                Ok(())
            }
            async fn get(&self, _b: &str, k: &str) -> Result<Option<Vec<u8>>, R2Error> {
                Ok(self.objects.lock().unwrap().get(k).cloned())
            }
        }

        async fn setup() -> (Router, PgPool) {
            let (router, db) = router_and_db().await;
            sqlx::raw_sql(&include_str!("../../migrations_pg/042_user_files.sql").replace("public.", ""))
                .execute(&db)
                .await
                .expect("042 applies");
            (router, db)
        }

        fn jpeg() -> Vec<u8> {
            vec![0xFF, 0xD8, 0xFF, 0xE0]
        }

        fn status_of(result: Result<impl std::fmt::Debug, Failure>) -> u16 {
            match result {
                Err(Failure::Refused(r)) => r.status,
                other => panic!("expected a refusal, got {other:?}"),
            }
        }

        #[tokio::test]
        #[serial_test::serial]
        async fn account_look_photos_need_a_signed_in_caller() {
            let (router, _db) = setup().await;
            let one = format!("{PATH}/{}", Uuid::new_v4());
            for (method, path) in [("POST", PATH), ("GET", one.as_str()), ("DELETE", one.as_str())] {
                let request = Request::builder().method(method).uri(path).body(Body::from(jpeg())).unwrap();
                assert_eq!(send(&router, request).await.0, StatusCode::UNAUTHORIZED, "{method}");
            }
        }

        #[tokio::test]
        #[serial_test::serial]
        async fn account_look_photos_of_others_and_other_files_are_404() {
            let _guard = DEV_TOKEN_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
            std::env::set_var(ALLOW_DEV_TOKEN_ENV, "true");
            let (router, db) = setup().await;
            let objects = Fake::default();

            let theirs = add_photo(&db, &objects, "someone-else", "free", jpeg()).await.expect("stored");
            let (status, _) = send(&router, authed_request("GET", &format!("{PATH}/{theirs}"), "")).await;
            assert_eq!(status, StatusCode::NOT_FOUND);
            let (status, _) = send(&router, authed_request("DELETE", &format!("{PATH}/{theirs}"), "")).await;
            assert_eq!(status, StatusCode::NOT_FOUND);
            assert_eq!(read_photo(&db, &objects, "someone-else", theirs).await.expect("still there"), jpeg());

            // The owner's ordinary file is not a look photo, whatever its name.
            let file = user_files::store_bytes(&db, &objects, "someone-else", "free", "look-photo.jpg", "image/jpeg", jpeg(), Utc::now())
                .await
                .expect("stored");
            let file_id = Uuid::parse_str(file["fileId"].as_str().unwrap()).unwrap();
            assert_eq!(status_of(read_photo(&db, &objects, "someone-else", file_id).await), 404);
            assert_eq!(status_of(delete_photo(&db, &objects, "someone-else", file_id).await), 404);
            assert_eq!(objects.objects.lock().unwrap().len(), 2);

            delete_photo(&db, &objects, "someone-else", theirs).await.expect("owner deletes");
            assert_eq!(status_of(read_photo(&db, &objects, "someone-else", theirs).await), 404);
            std::env::remove_var(ALLOW_DEV_TOKEN_ENV);
        }

        #[tokio::test]
        #[serial_test::serial]
        async fn account_look_photos_refuse_oversize_non_jpeg_and_a_thirteenth() {
            let _guard = DEV_TOKEN_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
            std::env::set_var(ALLOW_DEV_TOKEN_ENV, "true");
            let (router, db) = setup().await;

            let mut big = jpeg();
            big.resize(MAX_PHOTO_BYTES + 1, 0);
            for (data, expected) in [(big, StatusCode::PAYLOAD_TOO_LARGE), (b"\x89PNG".to_vec(), StatusCode::BAD_REQUEST)] {
                let request = Request::builder()
                    .method("POST")
                    .uri(PATH)
                    .header("authorization", "Bearer dev-api-token")
                    .body(Body::from(data))
                    .unwrap();
                assert_eq!(send(&router, request).await.0, expected);
            }

            let objects = Fake::default();
            for _ in 0..MAX_PHOTOS {
                add_photo(&db, &objects, "u1", "free", jpeg()).await.expect("stored");
            }
            assert_eq!(status_of(add_photo(&db, &objects, "u1", "free", jpeg()).await), 409);
            assert_eq!(objects.objects.lock().unwrap().len(), MAX_PHOTOS);
            std::env::remove_var(ALLOW_DEV_TOKEN_ENV);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::auth::dev_token::{ALLOW_DEV_TOKEN_ENV, DEV_TOKEN_ENV_LOCK};
    use crate::routes::test_support::{authed_request, test_state, MockGateway};
    use axum::body::Body;
    use axum::http::Request;
    use http_body_util::BodyExt;
    use tower::ServiceExt;

    const PATH: &str = "/api/v1/account/look";
    const FIXTURE: &str = include_str!("../../contracts/look.example.json");

    pub(super) async fn router_and_db() -> (Router, PgPool) {
        let state = test_state(Arc::new(MockGateway::new(None, vec![]))).await;
        sqlx::raw_sql(include_str!("../../migrations_pg/145_account_prefs.sql")).execute(&state.db).await.expect("145 applies");
        let db = state.db.clone();
        (routes().with_state(state), db)
    }

    pub(super) async fn send(router: &Router, request: Request<Body>) -> (StatusCode, Value) {
        let response = router.clone().oneshot(request).await.unwrap();
        let status = response.status();
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
    }

    fn fixture() -> Value {
        serde_json::from_str(FIXTURE).expect("fixture parses")
    }

    fn put(base_rev: u64, doc: &Value) -> Request<Body> {
        authed_request("PUT", PATH, &json!({ "baseRev": base_rev, "doc": doc }).to_string())
    }

    #[test]
    fn account_look_fixture_passes_and_limits_hold() {
        assert_eq!(validate_look(&fixture()), Ok(()));

        let mut wrong_version = fixture();
        wrong_version["v"] = json!(2);
        assert!(matches!(validate_look(&wrong_version), Err(DocError::Invalid(_))));

        let mut too_large = fixture();
        too_large["all"]["greeting"] = json!("x".repeat(MAX_DOC_BYTES));
        assert_eq!(validate_look(&too_large), Err(DocError::TooLarge));

        let mut screens = fixture();
        screens["screens"] = Value::Object((0..=MAX_SCREENS).map(|i| (format!("view:{i}"), json!({}))).collect());
        assert!(matches!(validate_look(&screens), Err(DocError::Invalid(_))));

        let mut many_photos = fixture();
        many_photos["photos"] = Value::Array(vec![json!({}); MAX_PHOTOS + 1]);
        assert!(matches!(validate_look(&many_photos), Err(DocError::Invalid(_))));
    }

    #[tokio::test]
    #[serial_test::serial]
    async fn account_look_needs_a_signed_in_caller() {
        let (router, _db) = router_and_db().await;
        for method in ["GET", "PUT"] {
            let request = Request::builder().method(method).uri(PATH).body(Body::from("{}")).unwrap();
            assert_eq!(send(&router, request).await.0, StatusCode::UNAUTHORIZED, "{method}");
        }
    }

    #[tokio::test]
    #[serial_test::serial]
    async fn account_look_first_write_then_stale_rev_is_409_with_the_current_document() {
        let _guard = DEV_TOKEN_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        std::env::set_var(ALLOW_DEV_TOKEN_ENV, "true");
        let (router, _db) = router_and_db().await;

        assert_eq!(send(&router, authed_request("GET", PATH, "")).await, (StatusCode::OK, Value::Null));
        // A stale rev with nothing saved leaves nothing behind.
        assert_eq!(send(&router, put(3, &fixture())).await, (StatusCode::CONFLICT, Value::Null));
        assert_eq!(send(&router, authed_request("GET", PATH, "")).await.1, Value::Null);

        let (status, saved) = send(&router, put(0, &fixture())).await;
        assert_eq!(status, StatusCode::OK, "{saved}");
        let mut expected = fixture();
        expected["rev"] = json!(1);
        assert_eq!(saved, expected);

        assert_eq!(send(&router, put(0, &fixture())).await, (StatusCode::CONFLICT, expected.clone()));
        assert_eq!(send(&router, authed_request("GET", PATH, "")).await.1, expected);
        assert_eq!(send(&router, put(1, &fixture())).await.1["rev"], 2);
        std::env::remove_var(ALLOW_DEV_TOKEN_ENV);
    }
}
