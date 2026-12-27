//! Allternit Cloud API
//!
//! Backend API for cloud deployment management.
//! Provides REST endpoints and WebSocket event streaming.

pub mod artifacts;
#[path = "../../allternit-api/src/answer_contract.rs"]
pub mod answer_contract;
pub mod auth;
pub mod interpret;
#[path = "../../allternit-api/src/net_client.rs"]
pub mod net_client;
pub mod carriers;
pub mod channels;
pub mod db;
pub mod error;
/// AllternitOS kernel embedded in cloud-api: receipts, shadow `check` (plan step 18).
pub mod kernel;
pub mod kernel_approvals;
/// The stored kernel autonomy level (migration 178): GET/PUT /api/v1/kernel/autonomy.
pub mod kernel_autonomy;
/// Tool to action-class table for the tools cloud-api runs itself.
pub mod kernel_tools;
pub mod middleware;
pub mod model_router;
pub mod routes;
pub mod runtime;
pub mod services;
pub mod validation;
pub mod websocket;

pub use middleware::rate_limit::{create_rate_limiter, RateLimitConfig, RateLimiter};
pub use validation::{validate_email, validate_run_name, validate_uuid, Validatable};

use axum::{
    extract::DefaultBodyLimit,
    http::{header, Method},
};
use axum::{
    middleware as axum_middleware,
    routing::{delete, get, post},
    Router,
};
use std::sync::Arc;
use tokio::sync::broadcast;
use tower_http::cors::CorsLayer;

pub use db::models::*;
pub use error::ApiError;
pub use websocket::DeploymentEvent;

/// Origins allowed to call production cloud-api from a browser.
/// Includes the packaged Desktop UI (`:8013`) — without these, Chromium
/// reports CORS on `GET /v1/models` from `http://127.0.0.1:8013`.
pub const DEFAULT_CORS_ORIGINS: &[&str] = &[
    "http://localhost:3013",
    "http://127.0.0.1:3013",
    "http://localhost:8013",
    "http://127.0.0.1:8013",
    "https://platform.allternit.com",
    "https://ai.allternit.com",
    // Allternit Bots: the bots-only app, same build as ai.allternit.com.
    "https://bots.allternit.com",
    // Allternit Mobile (phone PWA), formerly fabrictransport.allternit.com.
    "https://m.allternit.com",
    // Company admin SPA (Cloudflare Access + Clerk; /api/v1/admin/* checks ALLTERNIT_ADMIN_USER_IDS).
    "https://admin.allternit.com",
];

/// Production CORS decision: any configured origin on any route, or a
/// Freeweights origin on a Freeweights route.
pub fn cors_origin_allowed(origin: &str, path: &str, configured: &[String]) -> bool {
    if routes::delivery::public_track::is_public_path(path) {
        return origin == routes::delivery::public_track::track_origin();
    }
    configured.iter().any(|allowed| allowed == origin)
        || (routes::freeweights::FREEWEIGHTS_CORS_ORIGINS.contains(&origin)
            && routes::freeweights::is_freeweights_cors_path(path))
        // D15: hosted app origins (`https://<slug>.allternitusercontent.com`, or
        // `APP_DOMAIN`) reach only the handoff exchange, the page runtime and the
        // public app record + content.
        || (routes::artifacts_v2::app_handoff::is_app_origin(origin)
            && routes::artifacts_v2::app_handoff::is_app_cors_path(path))
}

/// Sign in with Allternit endpoints a browser-only public app (PKCE) calls
/// from its own origin (contract A1, "CORS:"). They read no cookies.
pub const OAUTH_PUBLIC_CORS_PATHS: [&str; 4] = [
    "/oauth2/token",
    "/oauth2/revoke",
    "/oauth2/userinfo",
    "/.well-known/oauth-authorization-server",
];

/// `Access-Control-Allow-Origin: *` without credentials for
/// [`OAUTH_PUBLIC_CORS_PATHS`]; every other path passes through untouched to
/// the global CORS layer. It wraps that layer because the global layer answers
/// every OPTIONS request itself and sets `allow-credentials` on every
/// response, so a layer on the route could neither see a preflight nor drop
/// the credentials header.
async fn oauth_public_cors(request: axum::extract::Request, next: axum_middleware::Next) -> axum::response::Response {
    use axum::{http::HeaderValue, response::IntoResponse};
    if !OAUTH_PUBLIC_CORS_PATHS.contains(&request.uri().path()) {
        return next.run(request).await;
    }
    let preflight = request.method() == Method::OPTIONS;
    let mut response = if preflight {
        axum::http::StatusCode::NO_CONTENT.into_response()
    } else {
        next.run(request).await
    };
    let headers = response.headers_mut();
    headers.remove(header::ACCESS_CONTROL_ALLOW_CREDENTIALS);
    headers.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, HeaderValue::from_static("*"));
    if preflight {
        headers.insert(header::ACCESS_CONTROL_ALLOW_METHODS, HeaderValue::from_static("GET, POST, OPTIONS"));
        headers.insert(header::ACCESS_CONTROL_ALLOW_HEADERS, HeaderValue::from_static("authorization, content-type"));
        headers.insert(header::ACCESS_CONTROL_MAX_AGE, HeaderValue::from_static("3600"));
    }
    response
}

// Tracking has its own IP/token/miss buckets at the outer delivery edge. Keep
// the existing limiter and headers for every other public/crew/webhook route.
async fn delivery_aware_public_rate_limit(
    axum::extract::State(limiter): axum::extract::State<Arc<RateLimiter>>,
    request: axum::extract::Request,
    next: axum_middleware::Next,
) -> axum::response::Response {
    if routes::delivery::public_track::is_public_path(request.uri().path()) {
        next.run(request).await
    } else {
        crate::middleware::rate_limit::rate_limit_middleware(
            axum::extract::State(limiter), request, next,
        ).await
    }
}

/// API application state
pub struct ApiState {
    pub db: sqlx::PgPool,
    pub ssh_executor: allternit_cloud_ssh::SshExecutor,
    pub event_tx: broadcast::Sender<DeploymentEvent>,
    /// Shared event store for all operations
    pub event_store: Arc<dyn services::EventStore>,
    /// Shared run service for run lifecycle management
    pub run_service: Arc<dyn services::RunService>,
    /// Shared session manager for multi-client attachments
    pub session_manager: Arc<runtime::session_manager::SessionManager>,
    /// Rate limiter for API protection
    pub rate_limiter: Arc<RateLimiter>,
    /// Public-route rate limiter for pairing and relay endpoints
    pub public_rate_limiter: Arc<RateLimiter>,
    /// Cost service for tracking run costs
    pub cost_service: Arc<dyn services::CostService>,
    /// Quota service for free-tier guardrails
    pub quota_service: services::SharedQuotaService,
    /// Contabo runtime service for hosted runtimes (provisions and manages
    /// workload containers on the Contabo VPS)
    pub contabo_runtime_service: Arc<services::ContaboRuntimeService>,
    /// Gateway used by the P1 control-plane namespaces (agent-sessions,
    /// office, beta; routes::data_plane): resolves the caller's default
    /// data-plane node and relays through the runtime relay machinery.
    /// Behind a trait so handler tests can substitute a mock at the service
    /// boundary.
    pub data_plane_gateway: Arc<dyn routes::data_plane::DataPlaneGateway>,
    /// P2 per-subscription provisioning lane (Incus fleet): fleet
    /// scheduling, per-instance lifecycle (create/start/stop/status/delete),
    /// pairing bind, and run-interval metering.
    pub provisioning_service: Arc<services::ProvisioningService>,
    /// Mesh enrollment service (Headscale), absent when HEADSCALE_API_KEY is unset
    pub mesh_service: Option<Arc<routes::mesh::MeshService>>,
    /// AES-256-GCM cipher for provider tokens and wizard checkpoints,
    /// absent (plaintext-at-rest, dev only) when ALLTERNIT_CREDENTIALS_KEY is unset
    pub credential_cipher: Option<Arc<allternit_cloud_core::CredentialCipher>>,
    /// BYOK inference key store, absent when the credential cipher is absent
    pub inference_key_service: Option<Arc<services::InferenceKeyService>>,
    /// Shared metrics state for request tracking
    pub metrics_state: Arc<crate::middleware::metrics::MetricsState>,
    /// Model router for dispatching inference requests to upstream providers
    pub model_router: crate::model_router::ModelRouter,
    /// Inference pool budgets/circuit breaker for upstream provider spend
    pub inference_pool_service: Arc<services::InferencePoolService>,
}

/// Create the API router
pub fn create_router(state: Arc<ApiState>) -> Router {
    // Create protected routes with auth middleware
    let protected_routes = Router::new()
        // Vendor catalog for Settings → Connections (static; not relayed)
        .route("/api/v1/gateway/catalog", get(routes::gateway_catalog::catalog))
        // Plugin Catalog (catalog/catalog.json; installs happen on the computer)
        .route("/api/v1/catalog", get(routes::catalog::catalog))
        // Run endpoints (Cowork Runtime)
        .route("/api/v1/runs", post(routes::runs::create_run))
        .route("/api/v1/runs", get(routes::runs::list_runs))
        .route("/api/v1/runs/:id", get(routes::runs::get_run))
        .route(
            "/api/v1/runs/:id",
            axum::routing::put(routes::runs::update_run),
        )
        .route(
            "/api/v1/runs/:id",
            axum::routing::delete(routes::runs::delete_run),
        )
        .route("/api/v1/runs/:id/start", post(routes::runs::start_run))
        .route("/api/v1/runs/:id/pause", post(routes::runs::pause_run))
        .route("/api/v1/runs/:id/resume", post(routes::runs::resume_run))
        .route("/api/v1/runs/:id/cancel", post(routes::runs::cancel_run))
        .route("/api/v1/runs/:id/attach", post(routes::runs::attach_to_run))
        .route(
            "/api/v1/runs/:id/detach",
            post(routes::runs::detach_from_run),
        )
        .route(
            "/api/v1/runs/:id/attachments",
            get(routes::runs::get_run_attachments),
        )
        .route("/api/v1/runs/:id/events", get(routes::runs::get_run_events))
        .route(
            "/api/v1/runs/:id/events/stream",
            get(routes::runs::run_events_sse),
        )
        // Checkpoint endpoints
        .route(
            "/api/v1/runs/:id/checkpoints",
            post(routes::runs::create_checkpoint),
        )
        .route(
            "/api/v1/runs/:id/checkpoints",
            get(routes::runs::list_checkpoints),
        )
        .route("/api/v1/checkpoints/:id", get(routes::runs::get_checkpoint))
        .route(
            "/api/v1/checkpoints/:id",
            axum::routing::delete(routes::runs::delete_checkpoint),
        )
        .route(
            "/api/v1/runs/:id/restore",
            post(routes::runs::restore_checkpoint),
        )
        .route("/api/v1/runs/:id/recover", post(routes::runs::recover_run))
        .route(
            "/api/v1/runs/:run_id/handoffs",
            get(routes::runs::list_handoffs),
        )
        .route(
            "/api/v1/runs/:run_id/handoffs",
            post(routes::runs::create_handoff),
        )
        // Job endpoints
        .route("/api/v1/runs/:run_id/jobs", post(routes::jobs::create_job))
        .route("/api/v1/runs/:run_id/jobs", get(routes::jobs::list_jobs))
        .route(
            "/api/v1/runs/:run_id/jobs/:job_id",
            get(routes::jobs::get_job),
        )
        .route(
            "/api/v1/runs/:run_id/jobs/:job_id",
            axum::routing::put(routes::jobs::update_job),
        )
        .route(
            "/api/v1/runs/:run_id/jobs/:job_id",
            axum::routing::delete(routes::jobs::delete_job),
        )
        .route(
            "/api/v1/runs/:run_id/jobs/:job_id/start",
            post(routes::jobs::start_job),
        )
        .route(
            "/api/v1/runs/:run_id/jobs/:job_id/complete",
            post(routes::jobs::complete_job),
        )
        .route(
            "/api/v1/runs/:run_id/jobs/:job_id/fail",
            post(routes::jobs::fail_job),
        )
        .route(
            "/api/v1/runs/:run_id/jobs/:job_id/cancel",
            post(routes::jobs::cancel_job),
        )
        // Schedule endpoints
        .route(
            "/api/v1/schedules",
            post(routes::schedules::create_schedule),
        )
        .route("/api/v1/schedules", get(routes::schedules::list_schedules))
        .route(
            "/api/v1/schedules/:id",
            get(routes::schedules::get_schedule),
        )
        .route(
            "/api/v1/schedules/:id",
            axum::routing::put(routes::schedules::update_schedule),
        )
        .route(
            "/api/v1/schedules/:id",
            axum::routing::delete(routes::schedules::delete_schedule),
        )
        .route(
            "/api/v1/schedules/:id/enable",
            post(routes::schedules::enable_schedule),
        )
        .route(
            "/api/v1/schedules/:id/disable",
            post(routes::schedules::disable_schedule),
        )
        .route(
            "/api/v1/schedules/:id/trigger",
            post(routes::schedules::trigger_schedule),
        )
        // Approval endpoints
        .route(
            "/api/v1/approvals",
            post(routes::approvals::create_approval),
        )
        .route("/api/v1/approvals", get(routes::approvals::list_approvals))
        .route(
            "/api/v1/approvals/:id",
            get(routes::approvals::get_approval),
        )
        .route(
            "/api/v1/approvals/:id/approve",
            post(routes::approvals::approve_request),
        )
        .route(
            "/api/v1/approvals/:id/deny",
            post(routes::approvals::deny_request),
        )
        .route(
            "/api/v1/approvals/:id/cancel",
            post(routes::approvals::cancel_request),
        )
        // Task endpoints
        .merge(routes::tasks::task_routes())
        // Mirror session endpoints (merged from api/cloud/allternit-cloud-api)
        .merge(routes::mirror::create_mirror_routes())
        // Deployment endpoints (existing)
        .route(
            "/api/v1/deployments",
            post(routes::deployments::create_deployment),
        )
        .route(
            "/api/v1/deployments",
            get(routes::deployments::list_deployments),
        )
        .route(
            "/api/v1/deployments/:id",
            get(routes::deployments::get_deployment),
        )
        .route(
            "/api/v1/deployments/:id/cancel",
            delete(routes::deployments::cancel_deployment),
        )
        // WebSocket endpoint for live events
        .route("/api/v1/deployments/:id/events", get(websocket::ws_handler))
        // Provider endpoints
        .route("/api/v1/providers", get(routes::providers::list_providers))
        .route(
            "/api/v1/providers/:id/validate",
            post(routes::providers::validate_credentials),
        )
        // Model router chat completions (auth-protected)
        .route(
            "/v1/chat/completions",
            post(routes::model_router::chat_completions),
        )
        // Region endpoints
        .route("/api/v1/regions", get(routes::regions::list_regions))
        .route("/api/v1/regions/:id", get(routes::regions::get_region))
        .route(
            "/api/v1/regions/:id/capacity",
            get(routes::regions::get_region_capacity),
        )
        // Instance endpoints
        .route("/api/v1/instances", get(routes::instances::list_instances))
        .route(
            "/api/v1/instances/:id",
            get(routes::instances::get_instance),
        )
        .route(
            "/api/v1/instances/:id/restart",
            post(routes::instances::restart_instance),
        )
        .route(
            "/api/v1/instances/:id/destroy",
            delete(routes::instances::destroy_instance),
        )
        // Cost tracking endpoints
        .route("/api/v1/runs/:id/cost", get(routes::costs::get_run_cost))
        .route(
            "/api/v1/costs/summary",
            get(routes::costs::get_cost_summary),
        )
        .route(
            "/api/v1/costs/breakdown",
            get(routes::costs::get_cost_breakdown),
        )
        .route("/api/v1/costs/budget", get(routes::costs::get_budget))
        .route(
            "/api/v1/costs/budget",
            axum::routing::put(routes::costs::update_budget),
        )
        .route("/api/v1/costs/rates", get(routes::costs::list_cost_rates))
        .route("/api/v1/costs/rates", post(routes::costs::set_cost_rate))
        .route(
            "/api/v1/costs/recalculate",
            post(routes::costs::recalculate_costs),
        )
        .route(
            "/api/v1/costs/reset",
            post(routes::costs::reset_monthly_costs),
        )
        .layer(axum_middleware::from_fn_with_state(
            state.rate_limiter.clone(),
            crate::middleware::rate_limit::rate_limit_middleware,
        ))
        .layer(axum_middleware::from_fn_with_state(
            state.clone(),
            auth::middleware::auth_middleware,
        ))
        .with_state(state.clone());

    // Create public routes (no auth required)
    let public_runtime_routes = Router::new()
        // Runtime pairing performs its own Clerk or device-credential checks on
        // each endpoint. Pairing creation/exchange intentionally remain public
        // like an OAuth device authorization endpoint.
        .merge(routes::runtime_pairing::routes())
        .merge(routes::runtime_relay::routes())
        // Runtime registry (static, public; same JSON allternit-api embeds).
        .merge(routes::runtimes::routes())
        // Thinking table (static, public, ETag; same JSON allternit-api serves).
        .merge(routes::model_thinking::routes())
        // Picker catalog (public; locks from the caller's credits when signed in).
        .merge(routes::picker_catalog::routes())
        // Files drive: wake consent, wake settings, endpoints, token keys
        // (each handler resolves the user itself).
        .merge(routes::computer_files::routes())
        // Brain runner boxes dial in here with their own token (no session,
        // no compute gate; CONTRACT-connections-2026-11 section 9.7).
        .merge(routes::brain_runners::routes(services::brain_runners::shared(&state.db)))
        .merge(routes::runtime_viewer::routes())
        // Model hosts (a phone/browser tab serving a small model to its owner's
        // agents): each handler resolves the caller itself; the device socket
        // takes a single-use ticket. All state in memory.
        .merge(routes::model_hosts::routes())
        .merge(routes::phone_live::routes())
        // Channels hybrid relay: management routes check the Clerk session;
        // /channels/in/:key is public, the unguessable key is the credential.
        .merge(routes::channel_inbound::routes())
        // Connector sign-ins that run on a user's runtime return here: the OAuth `state`
        // names the runtime; only its three OAuth callbacks are relayed.
        .merge(routes::connect_return::routes())
        // Public MCP edge (Clerk OAuth checked in the handler, then relayed to the
        // owner's runtime). Inert (503) until MCP_PUBLIC_URL is set.
        .merge(routes::mcp_edge::routes())
        // Public A2A v1.0 edge + agent contacts (inert until A2A_CARD_SIGNING_KEY is set).
        .merge(routes::a2a_edge::routes())
        // Keys for the allternit-bot CLI (issue/list/revoke by the owner; instructions by key). Part of the MCP edge: 503 until MCP_PUBLIC_URL is set.
        .merge(routes::vendor_bot_keys::routes())
        .merge(routes::mcp_oauth_approvals::routes())
        // Managed connector auth: the org ID-JAG issuer, its admin and runtime
        // routes, and the edge's trusted issuers + JWT-bearer authorization
        // server. Each handler checks its own credential; 503 without
        // ALLTERNIT_IDJAG_ES256_PEM.
        .merge(routes::managed_auth::routes())
        .merge(routes::edge_auth::routes())
        // Link your Claude organization: our issuer's JWKS and discovery
        // (public; 503 without ALLTERNIT_ANTHROPIC_CLIENT_ES256_PEM).
        .merge(routes::anthropic_client_issuer::routes())
        // Link your Claude organization: start/status/unlink check the Clerk session
        // in the handler; the callback has none (single-use state). 503 until
        // ALLTERNIT_CLAUDE_LINK=1 and the B1 env are set.
        .merge(routes::claude_link::routes())
        // Sign in with Allternit: RFC 8414 metadata, /oauth2/authorize (public; never
        // redirects to an unregistered URI) and the consent API (Clerk session only).
        .merge(routes::oauth_server::routes())
        // The person's grants (Clerk session only) and the admin app review (admin session).
        .merge(routes::oauth_grants::routes())
        // The event registry in plain words (signed-in users; Settings › Connected apps).
        .merge(routes::allternit_events::routes())
        // Runtimes forward their bot_events ledger into the event backbone (relay-signature auth in the handler).
        .merge(routes::runtime_events::routes())
        // Office view live link: the runtime pushes the public floor (relay-signed); GET /api/v2/public/floors/:token is public, 404 when off.
        .merge(routes::floor_shares::routes())
        // Shared chat threads: owner routes check the Clerk session (or device token) per request;
        // GET /api/v2/public/threads/:token is public, 404 once the share is deleted.
        .merge(routes::thread_shares::routes())
        // Runtime heartbeats (relay-signed) and the owner's presence list (agent network WP4).
        .merge(routes::runtime_presence::routes())
        // Start anywhere folder snapshot: the computer PUTs its own (device credential,
        // scoped to :id); GET /api/v1/start-options returns the owner's (Clerk session).
        .merge(routes::start_options::routes())
        // Team roster + send (agent network phase 2, WP13).
        .merge(routes::team::routes())
        // Agent rooms (contracts/agent-rooms): a user token or a runtime signature, checked per request.
        .merge(routes::agent_rooms::routes())
        // MCP Events client (P6): public Standard Webhooks receiver for events from a user's
        // connected MCP servers + the runtime's signed subscription registration.
        .merge(routes::mcp_event_callbacks::routes())
        // Phone numbers + SMS: Clerk-checked per request; 503 phone_not_configured when the carrier env is unset.
        .merge(routes::phone::routes())
        // The runtime pulls its own numbers with its device credential.
        .merge(routes::phone_sync::routes())
        // Invite links for a bot's phone: owner routes check the Clerk session; /i/:code/* is
        // public, scoped by the unguessable code and rate limited per invite and number.
        .merge(routes::phone_invites::routes())
        // Free messages + calls between invite-linked Allternit users; 503 livekit_not_configured on ring without LiveKit env.
        .merge(routes::inapp_calls::routes())
        // Web Push for rings and messages when the app is closed; 503 push_not_configured until the VAPID env is set.
        .merge(routes::web_push::routes())
        // Native iOS push tokens (APNs); 503 apns_not_configured until APNS_KEY_P8 / APNS_KEY_ID / APNS_TEAM_ID are set.
        .merge(routes::apns::routes())
        // Device read token (iPhone notification extension, widgets): status summary + notification content only.
        .merge(routes::device_read::routes())
        // Notification preferences per event type (Clerk session or compute key); the push sink reads them.
        .merge(routes::notifications::routes())
        // WhatsApp Embedded Signup + 24h-window send; each handler resolves the user itself.
        .merge(routes::whatsapp_es::routes())
        // Voice tickets + minutes metering: user routes check the Clerk session; the
        // redeem/usage routes take the voice service's bearer token. 503 cloud-unavailable
        // when the voice env is unset.
        .merge(routes::voice_tickets::routes())
        // Custom voices with consent on file: user routes check the Clerk session; the
        // consent/clip routes take the voice service's bearer token.
        .merge(routes::voice_consent::routes())
        // Call recording playback: 10-minute presigned R2 URL for the caller's own call; 503 when ALLTERNIT_R2_* is unset.
        .merge(routes::voice_recordings::routes())
        // User file uploads to R2 with per-plan caps (presigned PUT/GET); 503 when ALLTERNIT_R2_* is unset.
        .merge(routes::files::routes())
        .merge(interpret::routes(state.clone()))
        // Review & sign (migration 167): each handler resolves the caller itself; /sign, /decline and
        // /signature take an interactive Clerk session only, never an agent, runtime or API key.
        .merge(routes::sign_requests::routes())
        .merge(routes::runtime_files::routes())
        // Files drive sharing (contracts/files-drive): owner share routes check the Clerk session per request;
        // token-keys, files-gateway summary/redeem and the guest gateway are public (Files-Guest tokens).
        .merge(routes::files_gateway::routes())
        // Files key sharing (contracts/files-drive SPEC section 13): owner only, every handler resolves the
        // caller; stores public keys and sealed envelopes, never the Files root key.
        .merge(routes::files_keys::routes())
        // Artifacts v2 (docs/design/artifacts-v2.md): every handler resolves
        // the caller itself (Clerk session or scoped token); the public link
        // route /api/v2/public/artifacts/:id takes no auth.
        .merge(routes::artifacts_v2::routes())
        // Share-link registry (Apps + MCP 2026, migration 161): owner-scoped, every
        // handler resolves the caller itself (Clerk session, token or device token).
        .merge(routes::share_links::routes())
        .merge(routes::admin_share_links::routes())
        // App shelf, installs, vendor app records (Apps + MCP 2026 lane 9).
        .merge(routes::apps::routes())
        .merge(routes::apps_catalog::routes())
        // App bundles (Allternit Apps contract §3.2, migration 201): content-addressed upload to R2,
        // owner-only; every handler resolves the caller itself. 503 when ALLTERNIT_R2_* is unset.
        .merge(routes::app_bundles::routes())
        // OpenTunnel analytics -> bytes meter (lane 29); shared-secret header, no session.
        .merge(routes::share_link_usage::routes())
        .merge(routes::artifacts_comments::routes())
        // Agent suggestions (SPEC-agent-watch): pending edits the client accepts or rejects.
        .merge(routes::artifacts_suggestions::routes())
        // Discord shared app: install/send/commands check the Clerk session; the OAuth
        // callback and interactions are public (state / Ed25519 signature).
        .merge(routes::discord_app::routes())
        // Telegram Managed Bots onboarding: management routes verify the
        // Clerk session per-request (like channel-inbound); the manager bot
        // webhook gates itself on its path secret + Telegram's secret_token
        // echo, and every route 503s telegram_managed_not_configured when the
        // manager bot env is unset.
        .merge(routes::channel_onboarding::routes())
        // Cloud side of phone calls (worker service token + user-auth
        // bot-config/control routes), per HANDOFF-realtime-voice
        // -2026-10-02.md §4.1.
        .merge(routes::voice_calls_cloud::routes())
        // Teams shared app: the Azure Bot's messaging endpoint (edge JWT
        // check, then queued to the user's runtime) plus the cloud send /
        // connect / register / admin Graph routes. 503 teams_not_configured
        // when APP_ID/APP_PASSWORD are unset.
        .merge(channels::teams_app::routes())
        // Owner status of the shared channel apps (admin) + public availability flags.
        .merge(channels::channel_apps::routes())
        // Slack shared app: one Allternit app; install/OAuth, signed Events API
        // edge (url_verification inline, everything else queued by team), and
        // bot-identity sends. Same self-authenticating pattern as above.
        .merge(routes::slack_app::routes())
        // These handlers verify Clerk or billing credentials themselves. They
        // must not pass through the legacy allternit_* API-token middleware.
        .merge(routes::hosted_runtimes::routes())
        .merge(routes::contabo_hosted_runtimes::routes())
        .merge(routes::hosted_entitlements::routes())
        // Server-to-server wallet transfers (org fabric ledger bridge) are
        // gated by the billing sync secret, like the entitlement sync routes.
        .merge(routes::billing_transfer::routes())
        // Credit balance verifies the Clerk session per-request, like the
        // hosted runtime routes.
        .merge(routes::billing_credits::routes())
        // Desktop device tokens and Clerk sessions both read Allternit
        // subscription remaining compute here (plan + credits).
        .merge(routes::me_usage::routes())
        // Per-account UI flags (Meet your bots seen) in Clerk unsafe_metadata;
        // Clerk session or `account` API token per-request, 503 without
        // CLERK_SECRET_KEY. Desktop's way to share what web writes directly.
        .merge(routes::me_flags::routes())
        // Allternit Meetings: user routes (Clerk session, `compute` API
        // token or device token, checked per request), settings and usage,
        // and the pod-token routes. Unique prefixes /api/v1/meetings,
        // /api/v1/meeting-sessions, /api/v1/me/meeting-*,
        // /api/v1/orgs/:org/meeting-settings.
        .merge(routes::meetings::routes())
        // Meetings calendar connections: Google OAuth start (Clerk session)
        // and callback (state-verified, no session), ICS feeds. Unique prefix
        // /api/v1/calendar.
        .merge(routes::calendar_oauth::routes())
        // Zoom for Meetings: /api/v1/zoom/* and the pod-token
        // /api/v1/meeting-sessions/:sid/zoom-tokens (docs/meetings/ZOOM.md).
        .merge(routes::zoom::routes())
        // Compute gate (which computer the account has, chat-only choice);
        // Clerk session or `account` API token per-request.
        .merge(routes::account_compute::routes())
        // Account preferences (project pad templates + per-mode default);
        // Clerk session or `account` API token per-request, never gated on compute.
        .merge(routes::account_prefs::routes())
        // Look document and wallpaper photos; Clerk session or `account` API
        // token per-request, never gated on compute.
        .merge(routes::account_look::routes())
        // Status (online / autopilot / dnd / away); dnd, away and autopilot hold non-urgent pushes.
        .merge(routes::me_status::routes())
        .merge(routes::web_search::routes())
        // Setup checklist: live checks for account, brain, computers, channels.
        .merge(routes::setup_checks::routes())
        // Open lane settings (acceptable use, 18+, refusal handoff); Clerk
        // session or `account` API token per-request.
        .merge(routes::open_lane::routes())
        // Photo avatars included with a plan (Allternit-paid, per-plan monthly
        // allowance); Clerk session or `compute` API token per-request.
        .merge(routes::photo_avatars::routes())
        // The pack catalog is public; checkout creation verifies the Clerk
        // session per-request and answers 503 billing_not_configured when
        // STRIPE_SECRET_KEY is unset.
        .merge(routes::billing_checkout::routes())
        // Auto top-up settings and card setup verify the Clerk session
        // per-request; the off-session charge itself runs from wallet debits
        // (services::auto_topup).
        .merge(routes::billing_auto_topup::routes())
        // The plan catalog is public; subscribe/portal verify the Clerk session
        // per-request and answer 503 billing_not_configured when STRIPE_SECRET_KEY
        // or the plan's STRIPE_PRICE_* id is unset.
        .merge(routes::billing_subscriptions::routes())
        // Store purchases (Apple / Google) under the unique prefix
        // /api/v1/billing/store/*: preflight verifies the Clerk session
        // per-request and answers 503 store_billing_not_configured while that
        // store's secrets are unset (services::store_billing::StoreConfig).
        .merge(routes::billing_store::routes())
        // Freeweights entitlement claim: Clerk session or alt_ key verified per
        // request; 503 entitlement_unavailable when
        // FREEWEIGHTS_ENTITLEMENT_SIGNING_KEY is unset.
        .merge(routes::freeweights::routes())
        // BYOK inference keys verify the Clerk session per-request and answer
        // 503 inference_keys_not_configured when ALLTERNIT_CREDENTIALS_KEY is unset.
        .merge(routes::inference_keys::routes())
        // Voice keys saved to the account + the QR handoff relay: signed-in
        // Clerk session only (API tokens 403), keys returned decrypted to their
        // owner, sealed at rest with the credential cipher.
        .merge(routes::voice_keys::routes())
        // Connect kit account rows (CONTRACT-connections-2026-11): signed-in
        // Clerk session only (API tokens 403); never gated on compute.
        .merge(routes::connections::routes())
        // Plan chat store (CONTRACT-connections-2026-11 section 9.10): Clerk
        // session only, never gated on compute.
        .merge(routes::plan_threads::routes())
        // Account projects (migration 149): Clerk session or a paired
        // runtime's signed request; never gated on compute.
        .merge(routes::account_projects::routes())
        // Automation tasks (migration 209): Clerk session or a paired runtime's
        // signed request; deciding an approval is Clerk session only.
        .merge(routes::account_automations::routes())
        .merge(routes::drive_google::routes())
        // Spaces beta (migration 181): Clerk session or a paired runtime's
        // signed request; membership checked on every route.
        .merge(routes::spaces::routes())
        // Delivery crew (migration 184): Clerk session only, workspace role per
        // request (owner / dispatcher / driver); public tracking and the Square
        // webhook authenticate themselves.
        .merge(routes::delivery::routes())
        // Routed approvals for the runtime device token / Clerk session
        // (lane 14b); `/api/v1/approvals` itself stays API-token only.
        .merge(routes::approvals::routed_routes())
        // AllternitOS kernel approval relay to phones (step 18): runtime signature on
        // /requests, Clerk session only on the phone routes; self-authenticating.
        .merge(routes::kernel_relay::routes())
        // Agents wall B5: cross-runtime Stop all (person's session or runtime
        // signature) and the merged agents list (session); self-authenticating.
        .merge(routes::computer_agents::routes())
        // The cloud kernel's stored autonomy level (D2-15d-cloud): GET for any caller of the
        // account, PUT a person's Clerk session only (403 person_required) with a consent
        // receipt in the same transaction; self-authenticating.
        .merge(kernel_autonomy::routes())
        // API keys verify the Clerk session per-request and store only hashes.
        .merge(routes::api_keys::routes())
        // Allternit Platform API (/v1/accounts, /v1/usage, … plus console
        // /api/v1/platform/*): inert (404 platform_api_disabled) until
        // ALLTERNIT_PLATFORM_API=1; authenticates project keys itself.
        // Bot email for every runtime: mailbox provisioning on Allternit Mail (503 until ALLTERNIT_MAILFLARE_* are set).
        .merge(routes::bot_email::routes())
        .merge(routes::platform_v1::agent_tools::runtime_routes())
        .merge(routes::platform_v1::router(&state))
        // The Stripe webhook verifies the Stripe-Signature HMAC itself and
        // answers 503 webhook_not_configured when STRIPE_WEBHOOK_SECRET is unset.
        .merge(routes::billing_webhooks::routes())
        .merge(routes::clerk_webhooks::routes())
        .merge(routes::admin_customers::routes())
        // Product activity, usage prefs, email unsubscribe/newsletter links and the admin activity views (migration 176).
        .merge(routes::product_activity::routes())
        // Admin emails/broadcast/newsletter/surveys + public survey pages (migration 177).
        .merge(routes::admin_emails::routes())
        .merge(routes::survey_pages::routes())
        // Upstream funding coverage (admin only): provider balances, burn, wallet liability.
        .merge(routes::admin_funding::routes())
        .merge(routes::admin_open_lane::routes())
        .merge(routes::admin_voice_billing::routes())
        .merge(routes::admin_zero_cost::routes())
        // Dispatch handoff verifies the Clerk session per-request, like the
        // pairing routes (the token only ever means "this user, that
        // runtime" — it is not itself a credential).
        .merge(routes::dispatch_handoff::routes())
        // Gizzi instances are self-registered over a per-request Clerk
        // session, like the pairing routes — no allternit_* API token.
        .merge(routes::gizzi_instances::routes())
        // Agent-sessions control-plane namespace (P1): Clerk session verified
        // per-request inside each handler (resolve_user_scoped), then proxied
        // to the caller's default data-plane node via the runtime relay.
        .merge(routes::agent_sessions::routes())
        .merge(routes::continuation::routes())
        // Office namespace (P1): bindings/bootstrap/runtime-state, relayed to
        // the caller's default node. Office state is in-memory per :8013
        // process, so these handlers are node-affine by design (§3.3).
        .merge(routes::office::routes())
        // Workbook sessions on this host's office engine, for people with no
        // computer. Clerk session verified per-request; each session is its owner's.
        .merge(routes::office_engine::routes())
        // Beta namespace (P1): research tasks + playground sessions, relayed
        // to the caller's default node. The WS event stream
        // (/beta/sessions/:id/events/ws) is intentionally not exposed — it
        // needs the socket-ticket WS relay, not the request relay.
        .merge(routes::beta::routes())
        // Canvas namespace (P1, tranche 2): user-wide list plus per-canvas
        // get/patch/delete, relayed to the caller's default node. The data
        // plane owns no streaming canvas variant — plain JSON CRUD only.
        .merge(routes::canvases::routes())
        // P2 per-subscription provisioning lane: owner-scoped instance
        // lifecycle (subscription-gated create, start/stop/status/delete,
        // usage) plus admin-only fleet host management. Control plane only —
        // the provisioned container is reached via the runtime relay like
        // any registered node.
        .merge(routes::provisioned_instances::routes())
        // Cloud Android phones (redroid) for Phone Link. Off unless
        // CLOUD_PHONES_ENABLED=1; every route answers 503 otherwise.
        .merge(routes::cloud_phones::routes())
        // Data-plane JWT public key (decision A1): nodes fetch cloud-api's
        // Ed25519 verifying key at startup. Public, fail-closed 503 when
        // ALLTERNIT_DP_JWT_SEED is unset.
        .route(
            "/api/v1/auth/dp-jwks",
            get(auth::dataplane_jwt::dp_jwks),
        )
        // Mesh enrollment verifies the Clerk session per-request and answers
        // 503 mesh_not_configured when HEADSCALE_API_KEY is unset.
        .merge(routes::mesh::routes())
        .merge(routes::paired_computers::routes())
        // Computers console list (signed in or device token, same caller rule).
        .merge(routes::computers_console::routes())
        // Computers console history: GET /api/v1/computers/:id/metrics (same caller rule).
        .merge(routes::computer_metrics::routes())
        // Computers console alert rules + incidents (step 2.8).
        .merge(routes::computer_alerts::routes())
        // Agent-browser pushes forwarded by allternit-api (relay-signed in the handler).
        .merge(routes::aci_push::routes())
        // Computers console live host data, approvals and port forwards through
        // the runtime relay; never wakes a computer (same caller rule).
        .merge(routes::computers_host::routes())
        // Computers console snippets: CRUD + run on many computers, approval required (step 2.9).
        .merge(routes::computer_snippets::routes())
        // Cloud store for user and org Agent Skills, served over MCP as skill:// (lane 47b).
        .merge(routes::cloud_skills::routes())
        // One computer, one row: unpair a whole machine by any of its ids (step 2.10).
        .merge(routes::computer_machines::routes())
        // Whole-disk file roots on servers, setting-gated, default off (step 2.11).
        .merge(routes::computer_file_roots::routes())
        .merge(routes::computers_cloud::routes())
        // Phone stream relay (Phones 2.0): the account's runtime upserts and
        // lists its registered phones with its device credential.
        .merge(routes::registered_phones::routes())
        .merge(routes::device_capabilities::routes())
        // iPhone via the App Store app: Clerk-managed app phone keys, and a
        // key-authenticated socket ticket for that phone's own node sockets.
        .merge(routes::app_phones::routes())
        // Code mode cloud environments (CODE_PARITY Contract B): Clerk
        // session / compute-scoped API token / runtime device token per
        // request; `/resolve` is runtime-device only and the one place secret
        // values leave the server.
        .merge(routes::code_environments::routes())
        // BYO-VPS deploy wizard: Clerk session verified per-request (injected
        // as the wizard's AuthenticatedUser), checkpoints in wizard_sessions.
        .merge(routes::wizard::routes(&state))
        // Provider token management: Clerk session per-request, tokens
        // encrypted at rest, never echoed back.
        .merge(routes::providers::clerk_routes())
        // Agency API (WP11) + public receipt JWKS, forwarded to the node on
        // this host. Clerk session or allternit_* token verified per-request
        // before anything reaches the node (see routes::agency_forward).
        .merge(routes::agency_forward::routes(Arc::new(
            routes::agency_forward::AgencyForward::from_env(),
        )))
        .layer(axum_middleware::from_fn_with_state(
            state.public_rate_limiter.clone(),
            delivery_aware_public_rate_limit,
        ))
        .with_state(state.clone());

    let public_health_routes = Router::new()
        // Health endpoints (public). `/health` (no /api/v1 prefix) is the
        // conventional load-balancer/UptimeRobot probe path — serve the same
        // public health handler there so monitors don't get 401.
        .route("/health", get(routes::health::health_check))
        .route("/api/v1/health", get(routes::health::health_check))
        .route("/api/v1/health/ready", get(routes::health::readiness_check))
        .route("/api/v1/health/live", get(routes::health::liveness_check))
        .route("/api/v1/health/computers", get(routes::health::computers_health))
        .route("/api/v1/metrics", get(routes::health::metrics))
        .with_state(state.clone());

    let public_model_routes = Router::new()
        // Public model catalog
        .route("/v1/models", get(routes::model_router::list_models))
        .with_state(state.clone());

    // Run-event WebSocket: authenticates inside the handler — the legacy
    // auth_middleware only understands API tokens and would reject browser
    // clients holding a Clerk session JWT before the upgrade is decided.
    let run_ws_routes = Router::new()
        .route("/ws/runs/:id", get(websocket::run_ws_handler))
        .layer(axum_middleware::from_fn_with_state(
            state.public_rate_limiter.clone(),
            crate::middleware::rate_limit::rate_limit_middleware,
        ))
        .with_state(state.clone());

    // Create auth-protected routes (require auth but listed separately for clarity)
    let auth_routes = Router::new()
        .route("/api/v1/auth/me", get(routes::auth::get_current_user))
        .route("/api/v1/auth/tokens", get(routes::auth::list_tokens))
        .route("/api/v1/auth/tokens", post(routes::auth::create_token))
        .route(
            "/api/v1/auth/tokens/:id",
            delete(routes::auth::revoke_token),
        )
        .layer(axum_middleware::from_fn_with_state(
            state.rate_limiter.clone(),
            crate::middleware::rate_limit::rate_limit_middleware,
        ))
        .layer(axum_middleware::from_fn_with_state(
            state.clone(),
            auth::middleware::auth_middleware,
        ))
        .with_state(state.clone());

    // Configure CORS
    let cors = if std::env::var("Allternit_API_DEVELOPMENT_MODE")
        .map(|v| v == "true" || v == "1")
        .unwrap_or(false)
    {
        // Development: Allow all origins
        CorsLayer::permissive()
    } else {
        // Production: Restrictive CORS
        let mut origin_list = DEFAULT_CORS_ORIGINS
            .iter()
            .map(|origin| origin.to_string())
            .collect::<Vec<_>>();
        if let Ok(extra) = std::env::var("CORS_ALLOWED_ORIGINS") {
            for origin in extra.split(',') {
                let origin = origin.trim();
                if !origin.is_empty() && !origin_list.iter().any(|existing| existing == origin) {
                    origin_list.push(origin.to_string());
                }
            }
        }
        // Freeweights origins reach only the Freeweights routes and the public
        // plan catalog (routes::freeweights::is_freeweights_cors_path), not the
        // rest of the API.
        CorsLayer::new()
            .allow_origin(tower_http::cors::AllowOrigin::predicate(
                move |origin: &axum::http::HeaderValue, parts: &axum::http::request::Parts| {
                    origin
                        .to_str()
                        .map(|origin| cors_origin_allowed(origin, parts.uri.path(), &origin_list))
                        .unwrap_or(false)
                },
            ))
            .expose_headers([
                axum::http::HeaderName::from_static("x-request-id"),
                axum::http::HeaderName::from_static("x-next-cursor"),
                axum::http::header::CONTENT_DISPOSITION,
                axum::http::header::ETAG,
                axum::http::header::CONTENT_RANGE,
                axum::http::header::ACCEPT_RANGES,
                axum::http::header::RETRY_AFTER,
                axum::http::header::WWW_AUTHENTICATE,
            ])
            .allow_methods([
                Method::GET,
                Method::POST,
                Method::PUT,
                Method::DELETE,
                Method::PATCH,
                Method::OPTIONS,
            ])
            .allow_headers([
                header::CONTENT_TYPE,
                header::AUTHORIZATION,
                header::ACCEPT,
                header::ORIGIN,
                header::HeaderName::from_static("x-requested-with"),
                header::HeaderName::from_static("x-client-version"),
                header::HeaderName::from_static("x-allternit-tenant-id"),
                // D16: the person's Clerk session on human-act calls, relayed
                // to their runtime (see runtime_relay::filtered_headers).
                header::HeaderName::from_static("x-allternit-human-proof"),
                // Subscriptions: the one-use human action a task send carries.
                header::HeaderName::from_static("x-allternit-human-action"),
                // Platform API: the console acting on one project over `/v1`.
                header::HeaderName::from_static("x-allternit-project"),
                // Agency API: idempotent creates and SSE resume.
                header::HeaderName::from_static("idempotency-key"),
                header::HeaderName::from_static("last-event-id"),
                // Interpret capture admission, revision checks and private media.
                header::HeaderName::from_static("x-allternit-interpret-session"),
                header::HeaderName::from_static("x-allternit-interpret-role"),
                header::HeaderName::from_static("x-allternit-route"),
                header::RANGE,
                // Stateless MCP delivery transport (also used by modern MCP clients).
                header::HeaderName::from_static("mcp-protocol-version"),
                header::HeaderName::from_static("mcp-method"),
                header::HeaderName::from_static("mcp-name"),
                // Delivery crew: the workspace picker and order revision checks.
                header::HeaderName::from_static("x-delivery-workspace"),
                header::IF_MATCH,
                // Zero company cost policy on /v1/chat/completions (ADR-0045).
                header::HeaderName::from_static("x-allternit-cost-policy"),
                header::HeaderName::from_static("x-allternit-turn"),
            ])
            .allow_credentials(true)
            .max_age(std::time::Duration::from_secs(3600))
    };

    // Get max body size from env (default 10MB)
    let max_body_size = std::env::var("MAX_BODY_SIZE_BYTES")
        .ok()
        .and_then(|v| v.parse::<usize>().ok())
        .unwrap_or(10 * 1024 * 1024); // 10MB default

    // Combine all routes
    Router::new()
        .merge(public_health_routes)
        .merge(run_ws_routes)
        .merge(public_model_routes)
        .merge(public_runtime_routes)
        .merge(auth_routes)
        .merge(protected_routes)
        // Everything else under /api/v1 that lives on the user's runtime
        // (subscriptions, agent gateway, computers, …) is relayed to their
        // default data-plane node, so the web works like the Desktop app.
        .fallback(routes::data_plane_fallback::fallback)
        .layer(DefaultBodyLimit::max(max_body_size))
        .layer(cors)
        // Outside the global CORS layer: the OAuth token endpoints answer any origin.
        .layer(axum_middleware::from_fn(oauth_public_cors))
        // Tracking CORS/privacy also cover global CORS preflights and limiter errors.
        .layer(axum_middleware::from_fn_with_state(
            state.clone(),
            routes::delivery::public_track::public_edge,
        ))
        .layer(axum::middleware::from_fn_with_state(
            state.metrics_state.clone(),
            crate::middleware::metrics::metrics_middleware,
        ))
        .with_state(state)
}

/// Initialize the database with configured connection pooling.
///
/// The API targets PostgreSQL in production. After connecting, the embedded
/// `migrations_pg` directory is applied with `sqlx::migrate!` — every file is
/// written to be idempotent (IF NOT EXISTS / guarded DO blocks) so the first
/// run against the already-migrated production database converges instead of
/// failing. Set `ALLTERNIT_SKIP_MIGRATIONS=1` to opt out (escape hatch for
/// deploys where migrations are applied manually).
///
/// Note: `db::migrations` (the earlier opt-in ordered runner) is superseded
/// by this path — its `MIGRATIONS` list excludes 001 and predates the
/// idempotent rewrite of the whole directory.
pub async fn init_db(database_url: &str) -> Result<sqlx::PgPool, ApiError> {
    use sqlx::postgres::{PgConnectOptions, PgPoolOptions};
    use std::str::FromStr;

    // Get pool configuration from environment
    let max_connections = std::env::var("DB_MAX_CONNECTIONS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(10);

    let min_connections = std::env::var("DB_MIN_CONNECTIONS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(2);

    let acquire_timeout_secs = std::env::var("DB_ACQUIRE_TIMEOUT_SECS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(30);

    let max_lifetime_mins = std::env::var("DB_MAX_LIFETIME_MINS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(30);

    let idle_timeout_mins = std::env::var("DB_IDLE_TIMEOUT_MINS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(10);

    tracing::info!(
        "Database pool config: max={}, min={}, acquire_timeout={}s, max_lifetime={}m, idle_timeout={}m",
        max_connections, min_connections, acquire_timeout_secs, max_lifetime_mins, idle_timeout_mins
    );

    let connect_options = PgConnectOptions::from_str(database_url)?;

    let pool = PgPoolOptions::new()
        .max_connections(max_connections)
        .min_connections(min_connections)
        .acquire_timeout(std::time::Duration::from_secs(acquire_timeout_secs))
        .max_lifetime(std::time::Duration::from_secs(max_lifetime_mins * 60))
        .idle_timeout(std::time::Duration::from_secs(idle_timeout_mins * 60))
        .connect_with(connect_options)
        .await?;

    if std::env::var("ALLTERNIT_SKIP_MIGRATIONS")
        .map(|v| v == "1" || v == "true")
        .unwrap_or(false)
    {
        tracing::warn!("ALLTERNIT_SKIP_MIGRATIONS set — skipping embedded Postgres migrations");
    } else {
        // Path is relative to the crate root (CARGO_MANIFEST_DIR).
        sqlx::migrate!("./migrations_pg")
            .run(&pool)
            .await
            .map_err(|e| ApiError::Internal(format!("Postgres migration failed: {e}")))?;
        tracing::info!("Postgres migrations applied (migrations_pg)");
    }

    tracing::info!(
        "Database pool initialized with {} max connections",
        max_connections
    );
    Ok(pool)
}

/// Start the API server with graceful shutdown
pub async fn start_server(state: Arc<ApiState>, addr: &str) -> Result<(), ApiError> {
    let listener = tokio::net::TcpListener::bind(addr).await?;
    tracing::info!("API server listening on {}", addr);

    let router = create_router(state);

    // Setup graceful shutdown
    let (shutdown_tx, shutdown_rx) = tokio::sync::oneshot::channel::<()>();

    tokio::spawn(async move {
        // Wait for shutdown signal
        let mut sigterm = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
            .expect("Failed to create SIGTERM handler");
        let mut sigint = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::interrupt())
            .expect("Failed to create SIGINT handler");

        tokio::select! {
            _ = sigterm.recv() => tracing::info!("Received SIGTERM, shutting down gracefully..."),
            _ = sigint.recv() => tracing::info!("Received SIGINT, shutting down gracefully..."),
        }

        let _ = shutdown_tx.send(());
    });

    // Start server with graceful shutdown. ConnectInfo carries the TCP peer so
    // key IP allowlists can trust `X-Real-IP` only from a loopback proxy
    // (services::api_keys::client_ip) and the rate limiter can key by address.
    axum::serve(
        listener,
        router.into_make_service_with_connect_info::<std::net::SocketAddr>(),
    )
        .with_graceful_shutdown(async {
            let _ = shutdown_rx.await;
        })
        .await?;

    tracing::info!("Server shutdown complete");
    Ok(())
}

#[cfg(test)]
mod cors_origin_tests {
    use super::DEFAULT_CORS_ORIGINS;

    #[test]
    fn freeweights_origins_reach_only_freeweights_routes() {
        let configured: Vec<String> = DEFAULT_CORS_ORIGINS.iter().map(|o| o.to_string()).collect();
        for origin in ["https://freeweights.allternit.com", "https://fw-preview.allternit.com"] {
            assert!(super::cors_origin_allowed(origin, "/api/v1/freeweights/entitlement", &configured));
            assert!(super::cors_origin_allowed(origin, "/api/v1/billing/plans", &configured));
            assert!(!super::cors_origin_allowed(origin, "/api/v1/api-keys", &configured));
            assert!(!super::cors_origin_allowed(origin, "/api/v1/billing/subscription", &configured));
        }
        assert!(super::cors_origin_allowed("https://ai.allternit.com", "/api/v1/api-keys", &configured));
        assert!(!super::cors_origin_allowed("https://evil.example", "/api/v1/freeweights/entitlement", &configured));
    }

    #[test]
    fn desktop_loopback_ui_is_an_allowed_origin() {
        assert!(DEFAULT_CORS_ORIGINS.contains(&"http://127.0.0.1:8013"));
        assert!(DEFAULT_CORS_ORIGINS.contains(&"http://localhost:8013"));
    }
}

#[cfg(test)]
mod migration_tests {
    /// Applies the embedded `migrations_pg` directory (the same
    /// `sqlx::migrate!("./migrations_pg")` call `init_db` makes) against the
    /// local PG test database. The migrations are idempotent, so this passes
    /// on an empty database, on a fully-migrated one, and on re-runs — and it
    /// proves the macro resolves the directory relative to the crate root.
    #[tokio::test]
    async fn migrations_pg_applies_cleanly() {
        // CI's Postgres service; TEST_DATABASE_URL points a local run elsewhere (as test_support does).
        let url = std::env::var("TEST_DATABASE_URL")
            .unwrap_or_else(|_| "postgres://allternit:allternit_pg_2026@localhost:5432/allternit_test".to_string());
        let pool = sqlx::PgPool::connect(&url)
        .await
        .expect("connect to the local PG test database (allternit_test)");
        sqlx::migrate!("./migrations_pg")
            .run(&pool)
            .await
            .expect("embedded migrations_pg must apply cleanly and idempotently");
    }
}

/// Shared Speech role catalog; no model or provider SDK is linked by this module.
#[path = "../../../contracts/speech/mod.rs"]
pub mod speech;
