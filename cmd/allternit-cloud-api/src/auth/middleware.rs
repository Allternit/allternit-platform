//! Authentication middleware for Axum
//!
//! Extracts Bearer tokens from Authorization headers and validates them.
//! Supports development mode bypass via environment variable, and the
//! `dev-api-token` backdoor gated by `ALLTERNIT_ALLOW_DEV_TOKEN` (default
//! OFF — see `auth::dev_token`).

use axum::{
    body::Body,
    extract::{Request, State},
    http::{header, StatusCode},
    middleware::Next,
    response::Response,
};
use std::env;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use tower::{Layer, Service};

use crate::auth::models::AuthenticatedUser;
use crate::ApiState;

/// Authentication context added to requests
#[derive(Debug, Clone)]
pub struct AuthContext {
    pub user: AuthenticatedUser,
    pub is_development: bool,
}

impl AuthContext {
    /// Create a development context with full permissions
    pub fn development() -> Self {
        Self {
            user: AuthenticatedUser::development_user(),
            is_development: true,
        }
    }
}

/// Authentication layer for Tower
#[derive(Debug, Clone)]
pub struct AuthLayer {
    development_mode: bool,
}

impl AuthLayer {
    /// Create a new auth layer
    pub fn new() -> Self {
        let development_mode = env::var("Allternit_API_DEVELOPMENT_MODE")
            .map(|v| v == "true" || v == "1")
            .unwrap_or(false);

        if development_mode {
            tracing::warn!("API running in DEVELOPMENT MODE - authentication disabled");
        }

        Self { development_mode }
    }

    /// Create with explicit development mode setting
    pub fn with_development_mode(development_mode: bool) -> Self {
        Self { development_mode }
    }
}

impl Default for AuthLayer {
    fn default() -> Self {
        Self::new()
    }
}

impl<S> Layer<S> for AuthLayer {
    type Service = AuthMiddleware<S>;

    fn layer(&self, inner: S) -> Self::Service {
        AuthMiddleware {
            inner,
            development_mode: self.development_mode,
        }
    }
}

/// Authentication middleware service
#[derive(Debug, Clone)]
pub struct AuthMiddleware<S> {
    inner: S,
    development_mode: bool,
}

impl<S> AuthMiddleware<S> {
    /// Extract Bearer token from Authorization header
    fn extract_token(headers: &axum::http::HeaderMap) -> Option<String> {
        let auth_header = headers.get(header::AUTHORIZATION)?.to_str().ok()?;

        if !auth_header.starts_with("Bearer ") {
            return None;
        }

        Some(auth_header[7..].to_string())
    }

    /// Validate API token (placeholder - full implementation would check database)
    async fn validate_token(&self, token: &str) -> Option<AuthenticatedUser> {
        // TODO: Implement actual token validation against database
        // Development fallbacks — all opt-in and default-OFF. The hardcoded
        // `dev-api-token` is gated by `ALLTERNIT_ALLOW_DEV_TOKEN`
        // (audit finding B1, see `auth::dev_token`); the environment-bearer
        // and legacy-literal overrides are gated by the two functions below
        // and must never work in production.
        if crate::auth::dev_token::is_allowed_dev_token(
            token,
            crate::auth::dev_token::dev_token_allowed(),
        ) || is_dev_api_token(token)
            || is_legacy_dev_api_token(token)
        {
            return Some(AuthenticatedUser::development_user());
        }

        // Anything else is refused. This Tower layer has no database handle, so
        // it cannot check real tokens; the router authenticates with
        // `auth_middleware`, which looks up `allternit_*` tokens and `alt_…`
        // keys in Postgres. An earlier placeholder here accepted any
        // `allternit_` string of 32+ characters as a mock user — fail closed.
        None
    }
}

impl<S, B> Service<Request<B>> for AuthMiddleware<S>
where
    S: Service<Request<B>, Response = Response> + Send + Sync + Clone + 'static,
    S::Future: Send + 'static,
    B: Send + 'static,
{
    type Response = S::Response;
    type Error = S::Error;
    type Future = Pin<Box<dyn Future<Output = Result<Self::Response, Self::Error>> + Send>>;

    fn poll_ready(&mut self, cx: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        self.inner.poll_ready(cx)
    }

    fn call(&mut self, mut req: Request<B>) -> Self::Future {
        let development_mode = self.development_mode;
        let mut inner = self.inner.clone();

        Box::pin(async move {
            // Development mode: bypass authentication
            if development_mode {
                let auth_context = AuthContext::development();
                req.extensions_mut().insert(auth_context);
                return inner.call(req).await;
            }

            // Extract and validate token
            let token = Self::extract_token(req.headers());

            match token {
                Some(token) => {
                    // Create a simple auth middleware instance for validation
                    let this = AuthMiddleware {
                        inner: inner.clone(),
                        development_mode,
                    };

                    match this.validate_token(&token).await {
                        Some(user) => {
                            let auth_context = AuthContext {
                                user,
                                is_development: false,
                            };
                            req.extensions_mut().insert(auth_context);
                            inner.call(req).await
                        }
                        None => {
                            let response = Response::builder()
                                .status(StatusCode::UNAUTHORIZED)
                                .header(header::CONTENT_TYPE, "application/json")
                                .body(Body::from(r#"{"error":"INVALID_TOKEN","message":"Invalid or expired token"}"#))
                                .unwrap();
                            Ok(response)
                        }
                    }
                }
                None => {
                    let response = Response::builder()
                        .status(StatusCode::UNAUTHORIZED)
                        .header(header::CONTENT_TYPE, "application/json")
                        .header(header::WWW_AUTHENTICATE, "Bearer")
                        .body(Body::from(r#"{"error":"MISSING_TOKEN","message":"Authorization header with Bearer token required"}"#))
                        .unwrap();
                    Ok(response)
                }
            }
        })
    }
}

/// Simple auth middleware function for use with axum::middleware::from_fn
/// Routes a runtime device credential may call: Cloud chat completions only.
/// `AuthenticatedUser::token_id` for a request authenticated by a Clerk
/// session on the chat route (person-only models only).
pub const CLERK_SESSION_TOKEN_ID: &str = "clerk_session";

pub(crate) fn is_device_inference_path(path: &str) -> bool {
    path == "/v1/chat/completions"
}

/// `AuthenticatedUser::token_id` prefix for a "Sign in with Allternit" access
/// token (`oauth:<oauth_tokens.id>`). No `api_keys` row has this id.
pub const OAUTH_TOKEN_ID_PREFIX: &str = "oauth:";

/// The one permission an `alt_oat_` caller's `AuthenticatedUser` carries. It is
/// deliberately not `inference`: `chat_completions` takes the OAuth billing
/// path (the `OAuthCaller` extension, user wallet under the grant cap), and
/// `can_run_inference` refuses this permission everywhere else, so an app can
/// never bill the person's wallet uncapped through a route that skips the cap.
pub const OAUTH_INFERENCE_PERMISSION: &str = "oauth:inference";

/// Prefixes of the "Sign in with Allternit" secrets: access token, refresh
/// token, client secret. None of them is ever an account credential.
fn is_oauth_secret(token: &str) -> bool {
    [
        crate::services::oauth_tokens::ACCESS_TOKEN_PREFIX,
        crate::services::oauth_tokens::REFRESH_TOKEN_PREFIX,
        crate::services::oauth_apps::CLIENT_SECRET_PREFIX,
    ]
    .iter()
    .any(|prefix| token.starts_with(prefix))
}

/// An `alt_oat_` bearer on the chat route (contract A6, A9): the person who
/// consented, with the grant's `inference` scope, under the per-grant rate
/// limit. Puts an `AuthContext` (token id `oauth:<id>`, permission
/// [`OAUTH_INFERENCE_PERMISSION`]) and the `OAuthCaller` (billing marker
/// `UserWallet`) in the request extensions.
async fn oauth_inference(state: &ApiState, token: &str, mut request: Request<Body>, next: Next) -> Response {
    use crate::routes::platform_v1::{caller, limits};
    use axum::response::IntoResponse;
    let oauth = match caller::authenticate_oauth(&state.db, token).await {
        Ok(oauth) => oauth,
        Err(error) => return error.into_response(),
    };
    if let Err(error) = oauth.require("inference") {
        return error.into_response();
    }
    let rate = match limits::check_grant_rate_limit(&state.db, oauth.grant_id).await {
        Ok(info) => info,
        Err((error, info)) => return limits::rate_limited_response(error, info),
    };
    request.extensions_mut().insert(AuthContext {
        user: AuthenticatedUser {
            user_id: oauth.user_id.clone(),
            token_id: format!("{OAUTH_TOKEN_ID_PREFIX}{}", oauth.token_id),
            permissions: vec![OAUTH_INFERENCE_PERMISSION.to_string()],
        },
        is_development: false,
    });
    request.extensions_mut().insert(oauth);
    let mut response = next.run(request).await;
    rate.apply(response.headers_mut());
    response
}

pub async fn auth_middleware(
    State(state): State<Arc<ApiState>>,
    request: Request<Body>,
    next: Next,
) -> Response {
    let development_mode = env::var("Allternit_API_DEVELOPMENT_MODE")
        .map(|v| v == "true" || v == "1")
        .unwrap_or(false);

    if development_mode {
        let mut request = request;
        request.extensions_mut().insert(AuthContext::development());
        return next.run(request).await;
    }

    // Extract token
    let token = request
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|h| h.to_str().ok())
        .and_then(|h| {
            if h.starts_with("Bearer ") {
                Some(h[7..].to_string())
            } else {
                None
            }
        });

    // A paired computer's own device credential (`allternit_runtime_…`) may
    // run Cloud inference as the computer's owner, billed to the owner's
    // credits. Desktop and every cloud computer hand the runtime exactly this
    // credential; without it their Allternit Cloud chats all failed with
    // "Unauthorized". Scoped to the chat route: elsewhere device tokens keep
    // only the narrow routes that already accept them.
    if let Some(device_token) = token
        .as_deref()
        .filter(|t| t.starts_with(crate::routes::runtime_pairing::DEVICE_TOKEN_PREFIX))
    {
        if is_device_inference_path(request.uri().path()) {
            return match crate::routes::runtime_pairing::runtime_device_for_token(&state.db, device_token, None).await {
                Ok(device) => {
                    let mut request = request;
                    request.extensions_mut().insert(AuthContext {
                        user: AuthenticatedUser {
                            user_id: device.user_id,
                            token_id: device.id,
                            permissions: vec!["inference".to_string()],
                        },
                        is_development: false,
                    });
                    next.run(request).await
                }
                Err(_) => unauthorized_response("Invalid or expired token"),
            };
        }
    }

    // "Sign in with Allternit" access tokens work on the chat route only, as the
    // person who consented. Anywhere else they are not a credential (401): an
    // outside app never gets account access.
    if let Some(oat) = token.as_deref().filter(|t| crate::routes::platform_v1::caller::is_oauth_access_token(t)) {
        if is_device_inference_path(request.uri().path()) {
            return oauth_inference(&state, oat, request, next).await;
        }
        return unauthorized_response("Invalid or expired token");
    }

    // A person's signed-in Clerk session on the chat route: web and iOS send
    // their plan chats (`plan/…`, `copilot/…`) and no-computer Allternit Cloud
    // chats (catalog aliases, under the credits gate) here with the session
    // token, not an API key. chat_completions refuses every other model for
    // this token id (CLERK_SESSION_TOKEN_ID).
    if let Some(jwt) = token.as_deref().filter(|t| t.split('.').count() == 3 && !t.starts_with("alt_") && !t.starts_with("allternit_")) {
        if is_device_inference_path(request.uri().path()) {
            if let Ok(user) = crate::auth::clerk::user_from_token(jwt).await {
                let mut request = request;
                request.extensions_mut().insert(AuthContext {
                    user: AuthenticatedUser {
                        user_id: user.id,
                        token_id: CLERK_SESSION_TOKEN_ID.to_string(),
                        permissions: vec!["inference".to_string()],
                    },
                    is_development: false,
                });
                return next.run(request).await;
            }
        }
    }

    // The console's Runs and Schedules pages read the two list routes with the
    // person's Clerk session. Only those two GETs accept it; the handlers
    // scope the result to the caller (runs by tenant, schedules: none, since
    // schedules carry no tenant). Every other run/schedule route stays
    // API-token only.
    if request.method() == axum::http::Method::GET
        && matches!(request.uri().path(), "/api/v1/runs" | "/api/v1/schedules")
    {
        if let Some(jwt) = token.as_deref().filter(|t| t.split('.').count() == 3 && !t.starts_with("alt_") && !t.starts_with("allternit_")) {
            if let Ok(user) = crate::auth::clerk::user_from_token(jwt).await {
                let mut request = request;
                request.extensions_mut().insert(AuthContext {
                    user: AuthenticatedUser {
                        user_id: user.id,
                        token_id: CLERK_SESSION_TOKEN_ID.to_string(),
                        permissions: vec!["read".to_string()],
                    },
                    is_development: false,
                });
                return next.run(request).await;
            }
        }
    }

    match token {
        Some(token) => {
            // Validate against database. An `alt_…` key past its expiry is a
            // 401 and one used from outside its IP allowlist a 403, each with
            // a message saying so (services::api_keys::check_key_policy).
            let client_ip = crate::services::api_keys::client_ip_from_request(&request);
            match validate_token_from_ip(&state.db, &token, client_ip).await {
                Ok(Ok(Some(user))) => {
                    let mut request = request;
                    request.extensions_mut().insert(AuthContext {
                        user,
                        is_development: false,
                    });
                    next.run(request).await
                }
                Ok(Ok(None)) => unauthorized_response("Invalid or expired token"),
                Ok(Err(rejection)) => key_rejection_response(&rejection),
                Err(e) => {
                    tracing::error!("Token validation error: {}", e);
                    unauthorized_response("Token validation failed")
                }
            }
        }
        None => unauthorized_response_with_www_authenticate(
            "Authorization header with Bearer token required",
        ),
    }
}

/// Validate an `allternit_*` API token against `api_tokens` (sha256 hash
/// lookup with legacy-md5 fallback and transparent upgrade, revocation/
/// expiration checks, `last_used_at` touch), then against the modern scoped
/// `alt_…` keys. Also answers the opt-in development overrides: the
/// hardcoded `dev-api-token` gated by `ALLTERNIT_ALLOW_DEV_TOKEN`
/// (default OFF — audit finding B1, see `auth::dev_token`), plus the
/// environment-bearer and legacy-literal overrides (see `is_dev_api_token`
/// and `is_legacy_dev_api_token`), both rejected by default and
/// hard-refused in production environments. Crate-public for
/// `auth::resolve::resolve_user_id`, which offers the same token path to
/// management routes.
pub(crate) async fn validate_token_against_db(
    db: &sqlx::PgPool,
    token: &str,
) -> Result<Option<AuthenticatedUser>, sqlx::Error> {
    // No client IP here: an `alt_…` key with an IP allowlist is refused.
    Ok(validate_token_from_ip(db, token, None).await?.unwrap_or(None))
}

/// [`validate_token_against_db`] with the caller's IP (from the trusted proxy
/// header). `Ok(Err(_))` is an `alt_…` key that exists but is expired or used
/// from outside its allowlist; the request middleware answers it with the
/// rejection's own status and message.
pub(crate) async fn validate_token_from_ip(
    db: &sqlx::PgPool,
    token: &str,
    client_ip: Option<std::net::IpAddr>,
) -> Result<Result<Option<AuthenticatedUser>, crate::services::api_keys::KeyRejection>, sqlx::Error> {
    use crate::services::api_keys::KeyRejection;
    // OAuth tokens and client secrets (contract Part A) never act as the
    // account: not here, not through `resolve_user_id`.
    if is_oauth_secret(token) {
        return Ok(Ok(None));
    }
    if let Some(token_record) = lookup_api_token(db, token).await? {
        // Check expiration
        if token_record.is_expired() {
            return Ok(Ok(None));
        }

        // Update last_used_at
        let _ = sqlx::query("UPDATE api_tokens SET last_used_at = CURRENT_TIMESTAMP WHERE id = $1")
            .bind(&token_record.id)
            .execute(db)
            .await;

        let permissions = token_record.permissions();
        return Ok(Ok(Some(AuthenticatedUser {
            user_id: token_record.user_id,
            token_id: token_record.id,
            permissions,
        })));
    }

    // Modern scoped keys (`alt_…`, sha256-hashed in `api_keys` with a real
    // scopes list). This is the only production validation path for them —
    // without it, keys minted on the platform simply do not work here.
    // Lookup errors fall through as before (no `api_keys` table = no key).
    match crate::services::api_keys::authenticate_api_key_at(db, token, client_ip).await {
        Ok(Ok(key)) => {
            return Ok(Ok(Some(AuthenticatedUser {
                user_id: key.user_id,
                token_id: key.id,
                permissions: key.scopes,
            })));
        }
        Ok(Err(rejection)) if rejection != KeyRejection::Unknown => return Ok(Err(rejection)),
        _ => {}
    }

    // Development overrides — all opt-in and default-OFF. The hardcoded
    // `dev-api-token` requires `ALLTERNIT_ALLOW_DEV_TOKEN` (audit finding
    // B1; see `auth::dev_token`); the other two are gated by the functions
    // below and hard-refused in production environments.
    if crate::auth::dev_token::is_allowed_dev_token(
        token,
        crate::auth::dev_token::dev_token_allowed(),
    ) || is_dev_api_token(token)
        || is_legacy_dev_api_token(token)
    {
        return Ok(Ok(Some(AuthenticatedUser::development_user())));
    }

    Ok(Ok(None))
}


/// SHA-256 hex digest for newly stored `api_tokens` hashes.
pub(crate) fn hash_api_token(token: &str) -> String {
    use sha2::{Digest, Sha256};
    let mut hasher = Sha256::new();
    hasher.update(token.as_bytes());
    hex::encode(hasher.finalize())
}

/// Legacy MD5 hex digest. Only ever used to MATCH existing rows so they can
/// be validated once more and transparently re-hashed to SHA-256.
pub(crate) fn legacy_md5_token_hash(token: &str) -> String {
    format!("{:x}", md5::compute(token.as_bytes()))
}

/// Look up an `api_tokens` row by token. New rows are stored as SHA-256;
/// rows minted before the hashing upgrade hold MD5 digests (32 hex chars) and
/// are accepted here exactly once more — a successful legacy match is
/// transparently re-written to SHA-256 before returning.
pub(crate) async fn lookup_api_token(
    db: &sqlx::PgPool,
    token: &str,
) -> Result<Option<crate::auth::models::ApiToken>, sqlx::Error> {
    use crate::auth::models::ApiToken;

    const SELECT: &str = r#"
        SELECT id, token_hash, name, user_id, permissions, created_at, expires_at, last_used_at, is_revoked
        FROM api_tokens
        WHERE token_hash = $1 AND is_revoked = FALSE
        "#;

    let sha256_hash = hash_api_token(token);
    if let Some(row) = sqlx::query_as::<_, ApiToken>(SELECT)
        .bind(&sha256_hash)
        .fetch_optional(db)
        .await?
    {
        return Ok(Some(row));
    }

    // Legacy MD5 row: validate once more, then upgrade the stored hash.
    let md5_hash = legacy_md5_token_hash(token);
    let Some(row) = sqlx::query_as::<_, ApiToken>(SELECT)
        .bind(&md5_hash)
        .fetch_optional(db)
        .await?
    else {
        return Ok(None);
    };

    let _ = sqlx::query("UPDATE api_tokens SET token_hash = $2 WHERE id = $1")
        .bind(&row.id)
        .bind(&sha256_hash)
        .execute(db)
        .await;
    tracing::info!(token_id = %row.id, "upgraded legacy md5 api_tokens hash to sha256");
    Ok(Some(row))
}

/// Environment-bearer development override for legacy `dev-…` Bearer callers
/// (the shipped iOS app hardcodes such a token). There is **no hardcoded
/// token anywhere in this crate**: this path authenticates only a
/// caller-supplied token that equals the `ALLTERNIT_DEV_BEARER` environment
/// variable, and only when ALL of the following hold:
///
/// 1. `ALLTERNIT_DEV_MODE` is explicitly `true`/`1` (defaults off),
/// 2. `ALLTERNIT_DEV_BEARER` is set to a non-empty value (the local dev
///    operator chooses it — e.g. export the legacy token while migrating
///    the iOS app), and
/// 3. neither `RUST_ENV` nor `ENVIRONMENT` is `production` — the override is
///    hard-refused in production, regardless of the other two settings.
///
/// A process that grants an authentication through this path logs at WARN
/// (once, plus the startup log in `dev_api_token_allowed`).
pub(crate) fn is_dev_api_token(token: &str) -> bool {
    if !dev_api_token_allowed() {
        return false;
    }
    match env::var("ALLTERNIT_DEV_BEARER") {
        Ok(expected) if !expected.is_empty() && token == expected => {
            static LOGGED: std::sync::OnceLock<()> = std::sync::OnceLock::new();
            LOGGED.get_or_init(|| {
                tracing::warn!(
                    "ALLTERNIT_DEV_BEARER override is ACTIVE: requests bearing the \
                     configured development bearer authenticate as the wildcard \
                     dev user. Local development only — this path is refused \
                     when RUST_ENV/ENVIRONMENT=production."
                );
            });
            true
        }
        _ => false,
    }
}

/// Gate for the development bearer override (see `is_dev_api_token`):
/// defaults off, and hard-refused when `RUST_ENV`/`ENVIRONMENT` is
/// `production` even if the enabling variables are set.
fn dev_api_token_allowed() -> bool {
    let production = ["RUST_ENV", "ENVIRONMENT"].iter().any(|key| {
        env::var(key)
            .map(|value| value == "production")
            .unwrap_or(false)
    });
    if production {
        if env::var("ALLTERNIT_DEV_MODE")
            .map(|value| value == "true" || value == "1")
            .unwrap_or(false)
        {
            tracing::error!(
                "ALLTERNIT_DEV_MODE is set but RUST_ENV/ENVIRONMENT=production — \
                 the development bearer override stays DISABLED."
            );
        }
        return false;
    }

    let enabled = env::var("ALLTERNIT_DEV_MODE")
        .map(|value| value == "true" || value == "1")
        .unwrap_or(false);
    if enabled && env::var("ALLTERNIT_DEV_BEARER").is_ok() {
        tracing::warn!(
            "Development bearer override enabled (ALLTERNIT_DEV_MODE=true). \
             Never set ALLTERNIT_DEV_MODE/ALLTERNIT_DEV_BEARER in a deployed \
             environment."
        );
        true
    } else {
        false
    }
}

/// Legacy literal `dev-api-token` development fallback, kept for parity with
/// deployments that predate the environment-bearer override. Same contract:
/// rejected by default, only works when `ALLTERNIT_ALLOW_DEV_API_TOKEN` is
/// explicitly `true`/`1`, and hard-refused when `RUST_ENV`/`ENVIRONMENT` is
/// `production` (local development only — never set this in a deployed
/// environment).
pub(crate) fn is_legacy_dev_api_token(token: &str) -> bool {
    token == "dev-api-token" && legacy_dev_api_token_allowed()
}

pub(crate) fn legacy_dev_api_token_allowed() -> bool {
    let production = ["RUST_ENV", "ENVIRONMENT"].iter().any(|key| {
        env::var(key)
            .map(|value| value == "production")
            .unwrap_or(false)
    });
    if production {
        if env::var("ALLTERNIT_ALLOW_DEV_API_TOKEN")
            .map(|value| value == "true" || value == "1")
            .unwrap_or(false)
        {
            tracing::error!(
                "ALLTERNIT_ALLOW_DEV_API_TOKEN is set but RUST_ENV/ENVIRONMENT=production — \
                 the legacy dev-token override stays DISABLED."
            );
        }
        return false;
    }
    env::var("ALLTERNIT_ALLOW_DEV_API_TOKEN")
        .map(|v| v == "true" || v == "1")
        .unwrap_or(false)
}

/// 401 (expired) or 403 (address not allowed) for an `alt_…` key, in the
/// same `{error, message}` shape as the other auth failures here.
fn key_rejection_response(rejection: &crate::services::api_keys::KeyRejection) -> Response {
    let body = serde_json::json!({
        "error": rejection.code().to_ascii_uppercase(),
        "message": rejection.message(),
    });
    Response::builder()
        .status(rejection.status())
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(body.to_string()))
        .unwrap()
}

fn unauthorized_response(message: &str) -> Response {
    let body = format!(r#"{{"error":"UNAUTHORIZED","message":"{}"}}"#, message);
    Response::builder()
        .status(StatusCode::UNAUTHORIZED)
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(body))
        .unwrap()
}

fn unauthorized_response_with_www_authenticate(message: &str) -> Response {
    let body = format!(r#"{{"error":"UNAUTHORIZED","message":"{}"}}"#, message);
    Response::builder()
        .status(StatusCode::UNAUTHORIZED)
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::WWW_AUTHENTICATE, "Bearer")
        .body(Body::from(body))
        .unwrap()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::auth::dev_token::{ALLOW_DEV_TOKEN_ENV, DEV_TOKEN_ENV_LOCK};
    use serial_test::serial;

    /// The exact token the legacy iOS app ships. It must never authenticate
    /// under default configuration.
    const LEGACY_DEV_TOKEN: &str = "dev-api-token";

    /// The legacy Tower middleware's token check, without needing an inner
    /// service or a database.
    fn legacy_validator() -> AuthMiddleware<()> {
        AuthMiddleware {
            inner: (),
            development_mode: false,
        }
    }

    #[tokio::test]
    #[serial]
    async fn legacy_middleware_rejects_dev_token_by_default() {
        let _guard = DEV_TOKEN_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        std::env::remove_var(ALLOW_DEV_TOKEN_ENV);
        std::env::remove_var("ALLTERNIT_DEV_MODE");
        std::env::remove_var("ALLTERNIT_DEV_BEARER");
        std::env::remove_var("ALLTERNIT_ALLOW_DEV_API_TOKEN");

        let user = legacy_validator()
            .validate_token(LEGACY_DEV_TOKEN)
            .await;
        assert!(
            user.is_none(),
            "hardcoded dev token must be REJECTED when {ALLOW_DEV_TOKEN_ENV} is unset (default)"
        );
    }

    #[tokio::test]
    #[serial]
    async fn legacy_middleware_accepts_dev_token_only_when_gate_env_set() {
        let _guard = DEV_TOKEN_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        std::env::set_var(ALLOW_DEV_TOKEN_ENV, "true");

        let user = legacy_validator()
            .validate_token(LEGACY_DEV_TOKEN)
            .await;
        assert!(
            user.is_some(),
            "dev token accepted only when {ALLOW_DEV_TOKEN_ENV}=true"
        );
        assert_eq!(user.unwrap().user_id, "dev-user");

        std::env::remove_var(ALLOW_DEV_TOKEN_ENV);
        let user = legacy_validator().validate_token(LEGACY_DEV_TOKEN).await;
        assert!(
            user.is_none(),
            "removing the gate env turns the backdoor back off"
        );
    }

    #[tokio::test]
    #[serial]
    async fn legacy_middleware_rejects_unverified_allternit_tokens() {
        let _guard = DEV_TOKEN_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        std::env::remove_var(ALLOW_DEV_TOKEN_ENV);
        let forged = "allternit_0000000000000000000000000000000000";
        assert!(
            legacy_validator().validate_token(forged).await.is_none(),
            "a token the layer cannot look up must not authenticate"
        );
    }

    async fn test_pool() -> sqlx::PgPool {
        let url = "postgres://allternit:allternit_pg_2026@localhost:5432/allternit_test";
        let schema = format!("test_{}", uuid::Uuid::new_v4().simple());
        let schema_for_hook = schema.clone();
        let pool = sqlx::postgres::PgPoolOptions::new()
            .max_connections(1)
            .after_connect(move |conn, _meta| {
                let schema = schema_for_hook.clone();
                Box::pin(async move {
                    sqlx::query(&format!("CREATE SCHEMA IF NOT EXISTS {}", schema))
                        .execute(&mut *conn)
                        .await?;
                    sqlx::query(&format!("SET search_path TO {}", schema))
                        .execute(&mut *conn)
                        .await?;
                    Ok(())
                })
            })
            .connect(url)
            .await
            .unwrap();
        sqlx::query("DROP TABLE IF EXISTS api_tokens CASCADE")
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query(
            r#"
            CREATE TABLE api_tokens (
                id TEXT PRIMARY KEY,
                token_hash TEXT NOT NULL,
                name TEXT NOT NULL,
                user_id TEXT NOT NULL,
                permissions TEXT NOT NULL DEFAULT '[]',
                created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
                expires_at TIMESTAMPTZ,
                last_used_at TIMESTAMPTZ,
                is_revoked BOOLEAN NOT NULL DEFAULT FALSE
            )
            "#,
        )
        .execute(&pool)
        .await
        .unwrap();
        pool
    }

    async fn stored_hash(pool: &sqlx::PgPool, id: &str) -> String {
        sqlx::query_scalar("SELECT token_hash FROM api_tokens WHERE id = $1")
            .bind(id)
            .fetch_one(pool)
            .await
            .unwrap()
    }

    #[test]
    fn new_token_hashes_are_sha256_hex() {
        let token = "allternit_mint_to_verify_roundtrip_0123456789";
        let hash = hash_api_token(token);
        assert_eq!(hash.len(), 64, "sha256 hex is 64 chars");
        assert!(hash.chars().all(|c| c.is_ascii_hexdigit()));
        assert_ne!(
            hash,
            legacy_md5_token_hash(token),
            "new hashes must not be md5"
        );
        // Same input hashes deterministically (mint -> verify roundtrip).
        assert_eq!(hash, hash_api_token(token));
    }

    #[tokio::test]
    async fn sha256_minted_token_validates() {
        let pool = test_pool().await;
        let token = "allternit_sha256_roundtrip_token_0123456789";
        sqlx::query(
            "INSERT INTO api_tokens (id, token_hash, name, user_id, permissions) VALUES ('tok_sha', $1, 't', 'user_sha', '[\"runs:read\"]')",
        )
        .bind(hash_api_token(token))
        .execute(&pool)
        .await
        .unwrap();

        let user = validate_token_against_db(&pool, token).await.unwrap();
        assert_eq!(user.map(|u| u.user_id), Some("user_sha".to_string()));
        assert_eq!(stored_hash(&pool, "tok_sha").await.len(), 64);
    }

    #[tokio::test]
    async fn legacy_md5_token_validates_and_is_upgraded() {
        let pool = test_pool().await;
        let token = "allternit_legacy_md5_token_0123456789";
        let md5_hash = legacy_md5_token_hash(token);
        assert_eq!(md5_hash.len(), 32, "pre-upgrade rows hold 32-char md5");
        sqlx::query(
            "INSERT INTO api_tokens (id, token_hash, name, user_id, permissions) VALUES ('tok_legacy', $1, 't', 'user_legacy', '[\"runs:read\"]')",
        )
        .bind(&md5_hash)
        .execute(&pool)
        .await
        .unwrap();

        // Legacy row still validates...
        let user = validate_token_against_db(&pool, token).await.unwrap();
        assert_eq!(user.map(|u| u.user_id), Some("user_legacy".to_string()));

        // ...and the stored hash was transparently upgraded to sha256.
        let upgraded = stored_hash(&pool, "tok_legacy").await;
        assert_eq!(upgraded.len(), 64);
        assert_eq!(upgraded, hash_api_token(token));

        // The sha256 path now serves the row (no md5 fallback needed).
        let again = validate_token_against_db(&pool, token).await.unwrap();
        assert_eq!(again.map(|u| u.user_id), Some("user_legacy".to_string()));
    }

    #[tokio::test]
    async fn unknown_token_does_not_validate() {
        let pool = test_pool().await;
        assert!(
            validate_token_against_db(&pool, "allternit_no_such_token_0123456789")
                .await
                .unwrap()
                .is_none()
        );
    }

    #[tokio::test]
    #[serial]
    async fn legacy_dev_token_shape_is_rejected_by_default() {
        let _guard = DEV_TOKEN_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        std::env::remove_var("ALLTERNIT_DEV_MODE");
        std::env::remove_var("ALLTERNIT_DEV_BEARER");
        std::env::remove_var("ALLTERNIT_ALLOW_DEV_API_TOKEN");
        std::env::remove_var(ALLOW_DEV_TOKEN_ENV);
        std::env::remove_var("RUST_ENV");
        std::env::remove_var("ENVIRONMENT");
        let pool = test_pool().await;
        let user = validate_token_against_db(&pool, LEGACY_DEV_TOKEN)
            .await
            .unwrap();
        assert!(user.is_none(), "legacy dev-token shape must be rejected");
    }

    #[tokio::test]
    #[serial]
    async fn dev_override_requires_dev_mode_and_env_bearer() {
        let _guard = DEV_TOKEN_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let pool = test_pool().await;

        // ALLTERNIT_DEV_BEARER alone (no DEV_MODE) does not enable anything.
        std::env::remove_var("ALLTERNIT_DEV_MODE");
        std::env::set_var("ALLTERNIT_DEV_BEARER", LEGACY_DEV_TOKEN);
        std::env::remove_var("ALLTERNIT_ALLOW_DEV_API_TOKEN");
        std::env::remove_var(ALLOW_DEV_TOKEN_ENV);
        assert!(
            validate_token_against_db(&pool, LEGACY_DEV_TOKEN)
                .await
                .unwrap()
                .is_none()
        );

        // DEV_MODE + matching env bearer authenticates as the dev user.
        std::env::set_var("ALLTERNIT_DEV_MODE", "1");
        let user = validate_token_against_db(&pool, LEGACY_DEV_TOKEN)
            .await
            .unwrap()
            .expect("override authenticates when explicitly enabled");
        assert_eq!(user.user_id, "dev-user");
        assert!(
            user.permissions.iter().any(|p| p == "*"),
            "dev user keeps wildcard permissions"
        );

        // A different bearer than the configured one is still rejected.
        assert!(
            validate_token_against_db(&pool, "some-other-token")
                .await
                .unwrap()
                .is_none()
        );

        std::env::remove_var("ALLTERNIT_DEV_MODE");
        std::env::remove_var("ALLTERNIT_DEV_BEARER");
    }

    #[tokio::test]
    #[serial]
    async fn dev_override_is_refused_in_production() {
        let _guard = DEV_TOKEN_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let pool = test_pool().await;
        std::env::set_var("ALLTERNIT_DEV_MODE", "1");
        std::env::set_var("ALLTERNIT_DEV_BEARER", LEGACY_DEV_TOKEN);
        std::env::set_var("ENVIRONMENT", "production");
        std::env::remove_var(ALLOW_DEV_TOKEN_ENV);

        assert!(
            validate_token_against_db(&pool, LEGACY_DEV_TOKEN)
                .await
                .unwrap()
                .is_none(),
            "override must stay disabled when ENVIRONMENT=production"
        );
        assert!(
            !dev_api_token_allowed(),
            "gate reports disabled in production"
        );
        assert!(
            !legacy_dev_api_token_allowed(),
            "legacy gate reports disabled in production"
        );

        std::env::remove_var("ALLTERNIT_DEV_MODE");
        std::env::remove_var("ALLTERNIT_DEV_BEARER");
        std::env::remove_var("ENVIRONMENT");
    }
}

#[cfg(test)]
mod device_inference_tests {
    use super::*;
    use crate::routes::test_support::{test_state, MockGateway};
    use axum::{body::Body, extract::Extension, http::Request, routing::post, Router};
    use tower::ServiceExt;

    const DEVICE_TOKEN: &str = "allternit_runtime_device_inference_test_token";

    async fn app() -> Router {
        let state = test_state(Arc::new(MockGateway::new(None, vec![]))).await;
        sqlx::query(
            "INSERT INTO runtime_devices (id, user_id, name, capabilities, status, credential_expires_at, credential_hash) \
             VALUES ('rt_cloud', 'user_owner', 'Allternit cloud computer', '[]', 'online', '2999-01-01', $1)",
        )
        .bind(crate::routes::runtime_pairing::sha256_hex(DEVICE_TOKEN.as_bytes()))
        .execute(&state.db)
        .await
        .unwrap();
        let who = |Extension(auth): Extension<AuthContext>| async move {
            format!("{} {}", auth.user.user_id, auth.user.permissions.join(","))
        };
        Router::new()
            .route("/v1/chat/completions", post(who))
            .route("/api/v1/deployments", post(who))
            .layer(axum::middleware::from_fn_with_state(state.clone(), auth_middleware))
            .with_state(state)
    }

    async fn call(app: Router, path: &str, token: &str) -> (StatusCode, String) {
        let res = app
            .oneshot(Request::post(path).header("authorization", format!("Bearer {token}")).body(Body::empty()).unwrap())
            .await
            .unwrap();
        let status = res.status();
        let body = axum::body::to_bytes(res.into_body(), 1 << 16).await.unwrap();
        (status, String::from_utf8_lossy(&body).to_string())
    }

    #[tokio::test]
    async fn a_paired_computer_runs_cloud_chat_as_its_owner() {
        let (status, body) = call(app().await, "/v1/chat/completions", DEVICE_TOKEN).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body, "user_owner inference");
    }

    #[tokio::test]
    async fn a_device_token_still_cannot_reach_other_protected_routes() {
        let (status, _) = call(app().await, "/api/v1/deployments", DEVICE_TOKEN).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
    }

    #[tokio::test]
    async fn an_unknown_device_token_is_refused_for_chat() {
        let (status, _) = call(app().await, "/v1/chat/completions", "allternit_runtime_not_paired").await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
    }
}
