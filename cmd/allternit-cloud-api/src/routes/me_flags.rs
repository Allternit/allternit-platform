//! GET/PUT /api/v1/me/flags — small per-account UI flags.
//!
//! Web and the PWA write these straight into the Clerk user's
//! `unsafe_metadata` with the Clerk client. Allternit Desktop signs in
//! through the browser and has no Clerk client, only a session JWT, so it
//! reads and writes the same keys here and the flag follows the account
//! across Desktop, web and phone (first user: the "Meet your bots" card,
//! `botsIntroSeenAt`).
//!
//! Only the keys in [`ALLOWED_FLAGS`] are readable or writable; each value
//! is an RFC 3339 time. Writes go through Clerk's metadata endpoint, which
//! deep-merges, so other `unsafe_metadata` keys survive. A missing
//! `CLERK_SECRET_KEY` or a Clerk failure answers 503 (fail closed).
//!
//! The `flags` object also carries server feature flags (booleans,
//! read-only, never stored in Clerk; a PUT naming one is a 400).
//! `flags.meetings` gates the Meetings view and is off by default: on for
//! everyone with
//! `ALLTERNIT_MEETINGS_ENABLED=1`, else for the user ids in
//! `ALLTERNIT_MEETINGS_USER_IDS` (comma-separated) and for admins
//! (`ALLTERNIT_ADMIN_USER_IDS`). `flags.files_drive` gates the Files drive
//! (Files tab, sharing) and works the same way with
//! `ALLTERNIT_FILES_DRIVE_ENABLED` / `ALLTERNIT_FILES_DRIVE_USER_IDS`.
//! `flags.native_bridge` (web `phone.nativeBridge`) gates the phone Messages tools:
//! `ALLTERNIT_NATIVE_BRIDGE_ENABLED` / `_USER_IDS`, no admin shortcut.
//!
//! GET also accepts a paired computer's runtime device credential
//! (`allternit_runtime_…`) and answers as the device's owner, so a gizzi that
//! is only paired can read `files_drive`. Read only: a PUT with a device
//! credential is a 403. This route sits outside `auth_middleware`, so this is
//! the one place that grant lives; no other route gains device access.

use axum::{
    extract::State,
    http::HeaderMap,
    routing::get,
    Json, Router,
};
use serde_json::{json, Map, Value};
use std::sync::Arc;

use crate::{
    auth,
    error::ApiError,
    routes::runtime_pairing::{device_token_from_headers, runtime_device_for_token},
    services::user_trust::TrustConfig,
    ApiState,
};

/// Flags a caller may read or write. Anything else in a PUT body is a 400.
pub(crate) const ALLOWED_FLAGS: &[&str] = &[
    "botsIntroSeenAt",
    "introHomeSeenAt",
    "introCodeSeenAt",
    "introAciSeenAt",
    "introProjectsSeenAt",
    "introArtifactsSeenAt",
    "introAutomationSeenAt",
    "introCustomizeSeenAt",
    "introFreeweightsSeenAt",
    // ACI view intros (Eoj 12-05): one first-visit sheet per view that had none.
    "introBrowserSeenAt",
    "introComputersSeenAt",
    "introFilesSeenAt",
    "introExtensionsSeenAt",
    "introTeachSeenAt",
    "introMeetingsSeenAt",
    "introPhonesSeenAt",
    // "Set up your main bot" closed without picking: Bot Mode stops auto-opening it.
    "mainBotSetupSeenAt",
];

/// Longest accepted value (an ISO time with millis and offset is ~29).
const MAX_FLAG_VALUE_LEN: usize = 40;
const CLERK_REQUEST_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);

pub fn routes() -> Router<Arc<ApiState>> {
    Router::new().route("/api/v1/me/flags", get(get_my_flags).put(put_my_flags))
}

async fn get_my_flags(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
) -> Result<Json<Value>, ApiError> {
    get_flags_for(&state.db, &headers, &TrustConfig::from_env()).await.map(Json)
}

async fn put_my_flags(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    put_flags_for(&state.db, &headers, &TrustConfig::from_env(), &body).await.map(Json)
}

/// The account a flags read answers for: a Clerk session or an `account`
/// API token, else a valid (unexpired, unrevoked) runtime device credential,
/// which reads as the device's owner. Only the GET calls this.
pub(crate) async fn flags_reader_id(db: &sqlx::PgPool, headers: &HeaderMap) -> Result<String, ApiError> {
    match auth::resolve_user_scoped(db, headers, "account").await {
        Ok(user) => Ok(user.id),
        Err(primary) => {
            let Some(token) = device_token_from_headers(headers) else {
                return Err(primary);
            };
            Ok(runtime_device_for_token(db, token, None).await?.user_id)
        }
    }
}

pub(crate) async fn get_flags_for(db: &sqlx::PgPool, headers: &HeaderMap, config: &TrustConfig) -> Result<Value, ApiError> {
    let user_id = flags_reader_id(db, headers).await?;
    let flags = read_flags_with(config, &user_id).await?;
    Ok(with_features(flags, &user_id))
}

/// Writes need a Clerk session or an `account` API token. A runtime device
/// credential is refused before anything else runs: devices only read.
pub(crate) async fn put_flags_for(
    db: &sqlx::PgPool,
    headers: &HeaderMap,
    config: &TrustConfig,
    body: &Value,
) -> Result<Value, ApiError> {
    if device_token_from_headers(headers).is_some() {
        return Err(ApiError::Forbidden(
            "A paired computer's device credential can read account flags but not change them".to_string(),
        ));
    }
    let user = auth::resolve_user_scoped(db, headers, "account").await?;
    let updates = validate_updates(body)?;
    let flags = write_flags_with(config, &user.id, updates).await?;
    Ok(with_features(flags, &user.id))
}

/// Server feature flags for `user_id`, added to the `flags` object.
fn with_features(mut flags: Value, user_id: &str) -> Value {
    let meetings = feature_on(
        std::env::var("ALLTERNIT_MEETINGS_ENABLED").ok().as_deref(),
        std::env::var("ALLTERNIT_MEETINGS_USER_IDS").ok().as_deref(),
        user_id,
        auth::is_admin_user(user_id),
    );
    if let Some(map) = flags.get_mut("flags").and_then(Value::as_object_mut) {
        map.insert("meetings".to_string(), Value::Bool(meetings));
        // The one Files drive check: the relay, wake consent, snapshot
        // ingest, the sharing gateway and this answer all call it.
        map.insert("files_drive".to_string(), Value::Bool(files_drive_on(user_id)));
        // Native Bridge (phone Messages tools and Settings): off unless enabled or listed.
        // Web reads it as `phone.nativeBridge`. Never an admin shortcut: the runtime's
        // `phone_messages::enabled_for` has none, and the two must agree.
        map.insert("native_bridge".to_string(), Value::Bool(native_bridge_on(user_id)));
    }
    flags
}

/// The owner's `files_drive` flag (Files drive plan D10): on for everyone
/// with `ALLTERNIT_FILES_DRIVE_ENABLED`, else for the ids in
/// `ALLTERNIT_FILES_DRIVE_USER_IDS`, and for admins. The only definition:
/// `computer_files` (relay, wake consent, snapshot ingest, queued drops) and
/// `files_gateway` (sharing) call this one.
pub fn files_drive_on(user_id: &str) -> bool {
    feature_on(
        std::env::var("ALLTERNIT_FILES_DRIVE_ENABLED").ok().as_deref(),
        std::env::var("ALLTERNIT_FILES_DRIVE_USER_IDS").ok().as_deref(),
        user_id,
        auth::is_admin_user(user_id),
    )
}

/// The owner's `native_bridge` flag: on for everyone while `ALLTERNIT_NATIVE_BRIDGE_ENABLED` is
/// unset or true, else the ids in `ALLTERNIT_NATIVE_BRIDGE_USER_IDS`. Same rule as the runtime's
/// `phone_messages::enabled_for`.
pub fn native_bridge_on(user_id: &str) -> bool {
    feature_on(
        Some(std::env::var("ALLTERNIT_NATIVE_BRIDGE_ENABLED").ok().filter(|v| !v.trim().is_empty()).as_deref().unwrap_or("on")),
        std::env::var("ALLTERNIT_NATIVE_BRIDGE_USER_IDS").ok().as_deref(),
        user_id,
        false,
    )
}

/// A default-off server feature: on for everyone when `all` is truthy,
/// else for the ids in the comma-separated `allowlist`, and for admins.
pub(crate) fn feature_on(all: Option<&str>, allowlist: Option<&str>, user_id: &str, is_admin: bool) -> bool {
    let truthy = matches!(
        all.map(|v| v.trim().to_ascii_lowercase()).as_deref(),
        Some("1" | "true" | "yes" | "on")
    );
    truthy
        || is_admin
        || (!user_id.is_empty()
            && allowlist.is_some_and(|list| list.split(',').any(|id| id.trim() == user_id)))
}

/// Check a PUT body: a non-empty object of allowlisted keys, each an
/// RFC 3339 time string of at most [`MAX_FLAG_VALUE_LEN`] chars, or JSON
/// `null` to clear the key (Clerk's metadata merge deletes a key set to null).
pub(crate) fn validate_updates(body: &Value) -> Result<Map<String, Value>, ApiError> {
    let Some(object) = body.as_object() else {
        return Err(ApiError::BadRequest("Body must be a JSON object of flags".to_string()));
    };
    if object.is_empty() {
        return Err(ApiError::BadRequest("No flags given".to_string()));
    }
    let mut updates = Map::new();
    for (key, value) in object {
        if !ALLOWED_FLAGS.contains(&key.as_str()) {
            return Err(ApiError::BadRequest(format!("Unknown flag '{key}'")));
        }
        if value.is_null() {
            updates.insert(key.clone(), Value::Null);
            continue;
        }
        let Some(text) = value.as_str() else {
            return Err(ApiError::BadRequest(format!("Flag '{key}' must be an ISO-8601 time string or null")));
        };
        if text.len() > MAX_FLAG_VALUE_LEN || chrono::DateTime::parse_from_rfc3339(text).is_err() {
            return Err(ApiError::BadRequest(format!("Flag '{key}' must be an ISO-8601 time string")));
        }
        updates.insert(key.clone(), Value::String(text.to_string()));
    }
    Ok(updates)
}

/// The response shape for a Clerk user object: every allowlisted flag,
/// `null` when unset or not a string.
pub(crate) fn flags_response(clerk_user: &Value) -> Value {
    let metadata = clerk_user.get("unsafe_metadata");
    let flags: Map<String, Value> = ALLOWED_FLAGS
        .iter()
        .map(|key| {
            let value = metadata
                .and_then(|m| m.get(*key))
                .and_then(Value::as_str)
                .map(|s| Value::String(s.to_string()))
                .unwrap_or(Value::Null);
            (key.to_string(), value)
        })
        .collect();
    json!({ "flags": flags })
}

/// Clerk's `PATCH /v1/users/{id}/metadata` body; Clerk deep-merges it.
pub(crate) fn merge_body(updates: Map<String, Value>) -> Value {
    json!({ "unsafe_metadata": updates })
}

pub(crate) async fn read_flags_with(config: &TrustConfig, user_id: &str) -> Result<Value, ApiError> {
    let (client, secret) = clerk_client(config)?;
    let request = client.get(user_url(config, user_id, "")).bearer_auth(secret);
    clerk_user(request, user_id).await.map(|user| flags_response(&user))
}

pub(crate) async fn write_flags_with(
    config: &TrustConfig,
    user_id: &str,
    updates: Map<String, Value>,
) -> Result<Value, ApiError> {
    let (client, secret) = clerk_client(config)?;
    let request = client
        .patch(user_url(config, user_id, "/metadata"))
        .bearer_auth(secret)
        .json(&merge_body(updates));
    clerk_user(request, user_id).await.map(|user| flags_response(&user))
}

fn clerk_client(config: &TrustConfig) -> Result<(reqwest::Client, &str), ApiError> {
    let Some(secret) = config.clerk_secret_key.as_deref().filter(|s| !s.is_empty()) else {
        return Err(ApiError::ServiceUnavailable(
            "Account flags are unavailable: CLERK_SECRET_KEY is not set".to_string(),
        ));
    };
    let client = reqwest::Client::builder()
        .timeout(CLERK_REQUEST_TIMEOUT)
        .build()
        .map_err(|e| ApiError::Internal(format!("Clerk client build failed: {e}")))?;
    Ok((client, secret))
}

fn user_url(config: &TrustConfig, user_id: &str, suffix: &str) -> String {
    format!(
        "{}/v1/users/{}{}",
        config.clerk_api_base.trim_end_matches('/'),
        user_id,
        suffix
    )
}

/// Send a Clerk user request and return the user object. Clerk 404 is a
/// 404 (no such account); any other failure is a 503.
async fn clerk_user(request: reqwest::RequestBuilder, user_id: &str) -> Result<Value, ApiError> {
    let unavailable = || ApiError::ServiceUnavailable("Account flags could not be reached — retry in a moment".to_string());
    let response = request.send().await.map_err(|error| {
        tracing::warn!(user_id = %user_id, "me/flags: Clerk request failed: {error}");
        unavailable()
    })?;
    let status = response.status();
    if status == reqwest::StatusCode::NOT_FOUND {
        return Err(ApiError::NotFound("Account not found".to_string()));
    }
    if !status.is_success() {
        tracing::warn!(user_id = %user_id, status = %status, "me/flags: Clerk answered non-success");
        return Err(unavailable());
    }
    response.json::<Value>().await.map_err(|error| {
        tracing::warn!(user_id = %user_id, "me/flags: Clerk response unparseable: {error}");
        unavailable()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    fn config(base: &str) -> TrustConfig {
        TrustConfig {
            skip: false,
            clerk_api_base: base.to_string(),
            clerk_secret_key: Some("sk_test_mock".to_string()),
            cache_ttl: chrono::Duration::hours(24),
        }
    }

    /// (method, path, authorization, body) per Clerk call.
    type Calls = Arc<Mutex<Vec<(String, String, String, Value)>>>;

    /// Mock Clerk: `GET /v1/users/:id` and `PATCH /v1/users/:id/metadata`
    /// answer with a user whose `unsafe_metadata` holds `stored` (the PATCH
    /// merges its body's `unsafe_metadata` first, like Clerk). Any id other
    /// than `user_1` is a 404; `fail` answers 500 to everything.
    async fn spawn_mock_clerk(stored: Value, fail: bool) -> (String, Calls) {
        use axum::{
            extract::Path,
            http::{HeaderMap, Method, StatusCode},
            response::IntoResponse,
            routing::{get, patch},
        };

        let calls: Calls = Arc::new(Mutex::new(Vec::new()));
        let stored = Arc::new(Mutex::new(stored));
        let handler = {
            let calls = calls.clone();
            let stored = stored.clone();
            move |method: Method, Path(id): Path<String>, headers: HeaderMap, body: axum::body::Bytes| {
                let calls = calls.clone();
                let stored = stored.clone();
                async move {
                    let body: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
                    let auth = headers
                        .get("authorization")
                        .and_then(|v| v.to_str().ok())
                        .unwrap_or_default()
                        .to_string();
                    let path = if method == Method::PATCH {
                        format!("/v1/users/{id}/metadata")
                    } else {
                        format!("/v1/users/{id}")
                    };
                    calls.lock().unwrap().push((method.to_string(), path, auth, body.clone()));
                    if fail {
                        return (StatusCode::INTERNAL_SERVER_ERROR, "boom").into_response();
                    }
                    if id != "user_1" {
                        return (StatusCode::NOT_FOUND, "{}").into_response();
                    }
                    let mut metadata = stored.lock().unwrap();
                    if let Some(updates) = body.get("unsafe_metadata").and_then(Value::as_object) {
                        let object = metadata.as_object_mut().unwrap();
                        for (k, v) in updates {
                            object.insert(k.clone(), v.clone());
                        }
                    }
                    Json(json!({ "id": id, "unsafe_metadata": metadata.clone() })).into_response()
                }
            }
        };
        let app = Router::new()
            .route("/v1/users/:id", get(handler.clone()))
            .route("/v1/users/:id/metadata", patch(handler));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        (format!("http://{addr}"), calls)
    }

    #[test]
    fn only_allowlisted_keys_are_accepted() {
        let ok = validate_updates(&json!({ "botsIntroSeenAt": "2026-10-20T12:00:00.000Z" })).unwrap();
        assert_eq!(ok.get("botsIntroSeenAt").unwrap(), "2026-10-20T12:00:00.000Z");
        for body in [
            json!({ "isAdmin": "2026-10-20T12:00:00Z" }),
            json!({ "botsIntroSeenAt": "2026-10-20T12:00:00Z", "plan": "2026-10-20T12:00:00Z" }),
            json!({}),
            json!([]),
            json!("botsIntroSeenAt"),
        ] {
            assert!(
                matches!(validate_updates(&body), Err(ApiError::BadRequest(_))),
                "{body} must be a 400"
            );
        }
    }

    #[test]
    fn intro_keys_are_allowed_and_null_clears() {
        assert_eq!(ALLOWED_FLAGS.len(), 17);
        for key in [
            "introHomeSeenAt", "introCodeSeenAt", "introAciSeenAt", "introProjectsSeenAt",
            "introArtifactsSeenAt", "introAutomationSeenAt", "introCustomizeSeenAt", "introFreeweightsSeenAt",
            "introBrowserSeenAt", "introComputersSeenAt", "introFilesSeenAt", "introExtensionsSeenAt",
            "introTeachSeenAt", "introMeetingsSeenAt", "introPhonesSeenAt",
        ] {
            let ok = validate_updates(&json!({ key: "2026-11-23T12:00:00Z" })).unwrap();
            assert_eq!(ok.get(key).unwrap(), "2026-11-23T12:00:00Z");
            let cleared = validate_updates(&json!({ key: null })).unwrap();
            assert_eq!(cleared.get(key).unwrap(), &Value::Null, "{key} null clears");
            assert_eq!(merge_body(cleared), json!({ "unsafe_metadata": { key: null } }));
        }
        let bots = validate_updates(&json!({ "botsIntroSeenAt": null })).unwrap();
        assert_eq!(bots.get("botsIntroSeenAt").unwrap(), &Value::Null);
        assert!(matches!(
            validate_updates(&json!({ "introUnknownSeenAt": null })),
            Err(ApiError::BadRequest(_))
        ));
        let user = json!({ "unsafe_metadata": { "introHomeSeenAt": "2026-11-23T12:00:00Z" } });
        let flags = flags_response(&user);
        assert_eq!(flags["flags"].as_object().unwrap().len(), ALLOWED_FLAGS.len());
        assert_eq!(flags["flags"]["introHomeSeenAt"], "2026-11-23T12:00:00Z");
        assert_eq!(flags["flags"]["introCodeSeenAt"], Value::Null);
    }

    #[test]
    fn values_must_be_short_rfc3339_times() {
        for good in ["2026-10-20T12:00:00Z", "2026-10-20T12:00:00.123+02:00"] {
            assert!(validate_updates(&json!({ "botsIntroSeenAt": good })).is_ok(), "{good}");
        }
        let too_long = format!("2026-10-20T12:00:00.{}Z", "1".repeat(30));
        for bad in [
            json!(true),
            json!(1_760_000_000),
            json!(""),
            json!("yesterday"),
            json!("2026-10-20"),
            json!(too_long),
        ] {
            assert!(
                matches!(validate_updates(&json!({ "botsIntroSeenAt": bad })), Err(ApiError::BadRequest(_))),
                "{bad} must be a 400"
            );
        }
    }

    #[test]
    fn response_maps_only_allowlisted_string_flags() {
        let user = json!({
            "id": "user_1",
            "unsafe_metadata": { "botsIntroSeenAt": "2026-10-20T12:00:00Z", "other": "x" },
            "private_metadata": { "secret": "no" }
        });
        let flags = flags_response(&user);
        assert_eq!(flags["flags"]["botsIntroSeenAt"], "2026-10-20T12:00:00Z");
        assert!(flags["flags"].get("other").is_none());
        assert!(flags["flags"].get("secret").is_none());
        for user in [
            json!({ "id": "user_1" }),
            json!({ "unsafe_metadata": {} }),
            json!({ "unsafe_metadata": { "botsIntroSeenAt": 5 } }),
        ] {
            assert_eq!(flags_response(&user)["flags"]["botsIntroSeenAt"], Value::Null);
        }
    }

    #[test]
    fn meetings_feature_is_off_unless_enabled_listed_or_admin() {
        assert!(!feature_on(None, None, "user_1", false), "default off");
        assert!(!feature_on(Some("0"), Some("user_2, user_3"), "user_1", false));
        assert!(!feature_on(None, Some(""), "", false), "empty id never matches");
        assert!(feature_on(Some("true"), None, "user_1", false));
        assert!(feature_on(None, Some("user_2, user_1"), "user_1", false));
        assert!(feature_on(None, None, "user_1", true), "admins see it");
        let flags = with_features(json!({ "flags": { "botsIntroSeenAt": null } }), "nobody-listed");
        assert_eq!(flags["flags"]["botsIntroSeenAt"], Value::Null, "stored flags untouched");
        assert!(flags["flags"]["meetings"].is_boolean());
        assert!(flags["flags"]["files_drive"].is_boolean());
        assert!(flags["flags"]["native_bridge"].is_boolean());
        assert!(!feature_on(None, None, "user_1", false), "default off, admins get no shortcut here");
        assert!(matches!(
            validate_updates(&json!({ "native_bridge": "2026-12-04T00:00:00Z" })),
            Err(ApiError::BadRequest(_))
        ));
        assert!(matches!(
            validate_updates(&json!({ "files_drive": "2026-11-15T00:00:00Z" })),
            Err(ApiError::BadRequest(_))
        ));
        // Read-only: a client can't switch its own feature on.
        assert!(matches!(
            validate_updates(&json!({ "meetings": "2026-11-13T00:00:00Z" })),
            Err(ApiError::BadRequest(_))
        ));
    }

    #[test]
    fn merge_body_nests_updates_under_unsafe_metadata() {
        let updates = validate_updates(&json!({ "botsIntroSeenAt": "2026-10-20T12:00:00Z" })).unwrap();
        assert_eq!(
            merge_body(updates),
            json!({ "unsafe_metadata": { "botsIntroSeenAt": "2026-10-20T12:00:00Z" } })
        );
    }

    #[tokio::test]
    async fn read_then_write_round_trips_through_clerk_and_keeps_other_keys() {
        let (base, calls) = spawn_mock_clerk(json!({ "theme": "dark" }), false).await;
        let cfg = config(&base);

        let read = read_flags_with(&cfg, "user_1").await.unwrap();
        assert_eq!(read["flags"]["botsIntroSeenAt"], Value::Null);

        let updates = validate_updates(&json!({ "botsIntroSeenAt": "2026-10-20T12:00:00Z" })).unwrap();
        let written = write_flags_with(&cfg, "user_1", updates).await.unwrap();
        assert_eq!(written["flags"]["botsIntroSeenAt"], "2026-10-20T12:00:00Z");

        let read = read_flags_with(&cfg, "user_1").await.unwrap();
        assert_eq!(read, written);

        let calls = calls.lock().unwrap().clone();
        assert_eq!(calls.len(), 3);
        assert_eq!((calls[0].0.as_str(), calls[0].1.as_str()), ("GET", "/v1/users/user_1"));
        assert_eq!((calls[1].0.as_str(), calls[1].1.as_str()), ("PATCH", "/v1/users/user_1/metadata"));
        assert_eq!(
            calls[1].3,
            json!({ "unsafe_metadata": { "botsIntroSeenAt": "2026-10-20T12:00:00Z" } }),
            "only the flag is sent; Clerk merges it"
        );
        assert!(calls.iter().all(|c| c.2 == "Bearer sk_test_mock"));
    }

    #[tokio::test]
    async fn clerk_errors_map_to_404_and_503() {
        let (base, _) = spawn_mock_clerk(json!({}), false).await;
        assert!(matches!(
            read_flags_with(&config(&base), "user_missing").await,
            Err(ApiError::NotFound(_))
        ));

        let (base, _) = spawn_mock_clerk(json!({}), true).await;
        assert!(matches!(
            read_flags_with(&config(&base), "user_1").await,
            Err(ApiError::ServiceUnavailable(_))
        ));
        let updates = validate_updates(&json!({ "botsIntroSeenAt": "2026-10-20T12:00:00Z" })).unwrap();
        assert!(matches!(
            write_flags_with(&config(&base), "user_1", updates).await,
            Err(ApiError::ServiceUnavailable(_))
        ));

        // Unreachable Clerk is a 503 too.
        assert!(matches!(
            read_flags_with(&config("http://127.0.0.1:1"), "user_1").await,
            Err(ApiError::ServiceUnavailable(_))
        ));
    }

    #[tokio::test]
    async fn missing_secret_key_fails_closed_without_calling_clerk() {
        let (base, calls) = spawn_mock_clerk(json!({}), false).await;
        let mut cfg = config(&base);
        cfg.clerk_secret_key = None;
        let error = read_flags_with(&cfg, "user_1").await.unwrap_err();
        assert!(matches!(&error, ApiError::ServiceUnavailable(m) if m.contains("CLERK_SECRET_KEY")));
        cfg.clerk_secret_key = Some(String::new());
        let updates = validate_updates(&json!({ "botsIntroSeenAt": "2026-10-20T12:00:00Z" })).unwrap();
        assert!(matches!(
            write_flags_with(&cfg, "user_1", updates).await,
            Err(ApiError::ServiceUnavailable(_))
        ));
        assert!(calls.lock().unwrap().is_empty());
    }

    /// The full app router builds (axum panics on overlapping routes) and
    /// `/api/v1/me/flags` is served by this module, not the data-plane
    /// fallback: unauthenticated GET/PUT are 401, not 404.
    #[tokio::test]
    async fn full_router_serves_me_flags_without_route_collisions() {
        use crate::routes::test_support::{test_state, MockGateway};
        use axum::{body::Body, http::Request, http::StatusCode};
        use tower::ServiceExt;

        let gateway = Arc::new(MockGateway::new(Some(MockGateway::healthy_node()), vec![]));
        let app = crate::create_router(test_state(gateway.clone()).await);
        for method in ["GET", "PUT"] {
            let request = Request::builder()
                .method(method)
                .uri("/api/v1/me/flags")
                .header("content-type", "application/json")
                .body(Body::from(r#"{"botsIntroSeenAt":"2026-10-20T12:00:00Z"}"#))
                .unwrap();
            let response = app.clone().oneshot(request).await.unwrap();
            assert_eq!(response.status(), StatusCode::UNAUTHORIZED, "{method} /api/v1/me/flags");
        }
        assert!(gateway.recorded().is_empty(), "never relayed to a runtime");
    }

    // A paired computer's runtime device credential: GET only, as its owner.

    const DEVICE_TOKEN: &str = "allternit_runtime_me_flags_device_test";
    const EXPIRED_TOKEN: &str = "allternit_runtime_me_flags_expired_test";
    const REVOKED_TOKEN: &str = "allternit_runtime_me_flags_revoked_test";

    /// The minimal test `runtime_devices` plus the grace-window columns the
    /// credential lookup reads, with three devices owned by `user_1`: one
    /// valid, one expired, one revoked.
    async fn seed_devices(db: &sqlx::PgPool) {
        sqlx::query(
            "ALTER TABLE runtime_devices ADD COLUMN IF NOT EXISTS previous_credential_hash TEXT, \
             ADD COLUMN IF NOT EXISTS previous_credential_expires_at TIMESTAMPTZ",
        )
        .execute(db)
        .await
        .unwrap();
        for (id, token, expires, revoked) in [
            ("rt_ok", DEVICE_TOKEN, "2999-01-01", None),
            ("rt_expired", EXPIRED_TOKEN, "2000-01-01", None),
            ("rt_revoked", REVOKED_TOKEN, "2999-01-01", Some("2026-01-01")),
        ] {
            sqlx::query(
                "INSERT INTO runtime_devices (id, user_id, name, status, credential_expires_at, credential_hash, revoked_at) \
                 VALUES ($1, 'user_1', 'paired gizzi', 'online', $2::timestamptz, $3, $4::timestamptz)",
            )
            .bind(id)
            .bind(expires)
            .bind(crate::routes::runtime_pairing::sha256_hex(token.as_bytes()))
            .bind(revoked)
            .execute(db)
            .await
            .unwrap();
        }
    }

    fn bearer(token: &str) -> HeaderMap {
        let mut headers = HeaderMap::new();
        headers.insert(axum::http::header::AUTHORIZATION, format!("Bearer {token}").parse().unwrap());
        headers
    }

    #[tokio::test]
    async fn a_device_token_reads_its_owners_flags() {
        let db = crate::routes::test_support::test_pool().await;
        seed_devices(&db).await;
        let (base, calls) = spawn_mock_clerk(json!({ "botsIntroSeenAt": "2026-10-20T12:00:00Z" }), false).await;

        let flags = get_flags_for(&db, &bearer(DEVICE_TOKEN), &config(&base)).await.unwrap();
        assert_eq!(flags["flags"]["botsIntroSeenAt"], "2026-10-20T12:00:00Z");
        assert!(flags["flags"]["files_drive"].is_boolean(), "gizzi reads files_drive here");
        assert!(flags["flags"]["meetings"].is_boolean());

        let calls = calls.lock().unwrap().clone();
        assert_eq!(calls.len(), 1);
        assert_eq!((calls[0].0.as_str(), calls[0].1.as_str()), ("GET", "/v1/users/user_1"), "read as the device's owner");
    }

    #[tokio::test]
    async fn a_device_token_cannot_put_flags() {
        let db = crate::routes::test_support::test_pool().await;
        seed_devices(&db).await;
        let (base, calls) = spawn_mock_clerk(json!({}), false).await;

        let error = put_flags_for(
            &db,
            &bearer(DEVICE_TOKEN),
            &config(&base),
            &json!({ "botsIntroSeenAt": "2026-10-20T12:00:00Z" }),
        )
        .await
        .unwrap_err();
        assert!(matches!(error, ApiError::Forbidden(_)), "device PUT must be a 403, got {error:?}");
        assert!(calls.lock().unwrap().is_empty(), "nothing reaches Clerk");
    }

    #[tokio::test]
    async fn expired_revoked_or_unknown_device_tokens_cannot_read_flags() {
        let db = crate::routes::test_support::test_pool().await;
        seed_devices(&db).await;
        let (base, calls) = spawn_mock_clerk(json!({}), false).await;
        let cfg = config(&base);

        let expired = get_flags_for(&db, &bearer(EXPIRED_TOKEN), &cfg).await.unwrap_err();
        assert!(matches!(expired, ApiError::TokenExpired(_)), "expired: {expired:?}");
        for token in [REVOKED_TOKEN, "allternit_runtime_never_paired"] {
            let error = get_flags_for(&db, &bearer(token), &cfg).await.unwrap_err();
            assert!(matches!(error, ApiError::Unauthorized(_)), "{token}: {error:?}");
        }
        assert!(calls.lock().unwrap().is_empty(), "nothing reaches Clerk");
    }

    /// Through the full router: the device token's PUT on /me/flags is a
    /// 403, and the same token still gets a 401 on other protected routes
    /// (auth_middleware is unchanged).
    #[tokio::test]
    async fn full_router_device_token_is_read_only_and_gains_no_other_route() {
        use crate::routes::test_support::{test_state, MockGateway};
        use axum::{body::Body, http::Request, http::StatusCode};
        use tower::ServiceExt;

        let gateway = Arc::new(MockGateway::new(Some(MockGateway::healthy_node()), vec![]));
        let state = test_state(gateway.clone()).await;
        seed_devices(&state.db).await;
        let app = crate::create_router(state);
        for (method, uri, expected) in [
            ("PUT", "/api/v1/me/flags", StatusCode::FORBIDDEN),
            ("GET", "/api/v1/deployments", StatusCode::UNAUTHORIZED),
            ("POST", "/api/v1/deployments", StatusCode::UNAUTHORIZED),
        ] {
            let request = Request::builder()
                .method(method)
                .uri(uri)
                .header("authorization", format!("Bearer {DEVICE_TOKEN}"))
                .header("content-type", "application/json")
                .body(Body::from(r#"{"botsIntroSeenAt":"2026-10-20T12:00:00Z"}"#))
                .unwrap();
            let response = app.clone().oneshot(request).await.unwrap();
            assert_eq!(response.status(), expected, "{method} {uri} with a device token");
        }
    }
}
