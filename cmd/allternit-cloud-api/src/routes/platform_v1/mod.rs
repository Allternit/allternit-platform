//! Allternit Platform API (`/v1`): the developer-facing surface.
//!
//! One module per area (`accounts`, `agents`, `conversations`, `ag_ui` (AG-UI frontends), `numbers`, `texts` (SMS, formerly `/v1/messages`), `calls` (voice and realtime), `webhooks`,
//! `channels`, `twin`, `computers`, `phones` (the owner's own phones, relayed to their Desktop), `automations` (the owner's tasks and workflows: start and read), `mailboxes` (email on Allternit Mail), `identities` (number + mailbox + phone in one call), `project_tracing` (OTLP trace export to the developer's collector), `usage`,
//! and the parity-program areas: `items` (the shared conversation/response transcript
//! store, no routes), `decisions`, `responses`, `model_messages` (Anthropic-shaped
//! `/v1/messages`) and `approvals`). Also `billing` (spend caps) and `stripe_plan` (Stripe meters, dry run by default).
//! Hosted agents run on a per-project runtime (`hosting`).
//! Each area exposes `register(RouteTable) -> RouteTable`; `build_table` below
//! is the single list. The route table records every `(method, path)` it
//! registers, and the test `openapi_matches_router` compares that list with
//! `openapi/platform-v1.yaml`, so a route can't ship without its spec entry.
//!
//! `project_billing` adds the console's payment method / plan routes and
//! handles the project events of the shared Stripe webhook.
//!
//! Everything here is inert until `ALLTERNIT_PLATFORM_API=1` (404
//! `platform_api_disabled`). Console routes for projects and keys live in
//! `console` under `/api/v1/platform/*` (Clerk session auth).
//!
//! The console also calls `/v1` itself: a Clerk session plus
//! `X-Allternit-Project: proj_…` acts on that project as its owner (see
//! [`caller::console_caller`]), so console pages use the same endpoints as
//! developers and need no parallel admin routes.
//!
//! Request pipeline for `/v1`: gate → authenticate (`PlatformCaller`) →
//! per-key and per-project rate limit → idempotency (POST + `Idempotency-Key`)
//! → handler.

pub mod accounts;
pub mod ag_ui;
pub mod agent_tools;
pub mod agents;
pub mod approvals;
pub mod automations;
pub mod billing;
pub mod caller;
pub mod calls;
pub mod channels;
pub mod computers;
pub mod console;
pub mod console_governance;
pub mod console_playground;
pub mod console_pricing;
pub mod conversations;
pub mod decisions;
pub mod error;
pub mod events;
pub mod hosting;
pub mod identities;
pub mod items;
pub mod knowledge;
pub mod limits;
pub mod mailboxes;
pub mod model_keys;
pub mod model_messages;
pub mod numbers;
pub mod oauth_apps;
pub mod page;
pub mod phones;
pub mod project_billing;
pub mod project_tracing;
pub mod projects;
pub mod responses;
pub mod slots;
pub mod spend;
pub mod stripe_plan;
pub mod texts;
pub mod twin;
pub mod usage;
pub mod usage_events;
pub mod webhooks;

use std::sync::Arc;

use axum::{
    async_trait,
    extract::{rejection::JsonRejection, FromRequest, FromRequestParts, Query, Request},
    http::{header, request::Parts},
    middleware::Next,
    response::{IntoResponse, Response},
    routing::MethodRouter,
    Router,
};
use serde::de::DeserializeOwned;

use crate::ApiState;

pub use caller::{CallerBilling, OAuthCaller, PlatformCaller, ProjectEnv};
pub use error::PlatformError;
pub use page::{build_page, Page, PageParams};
pub use slots::{acquire_slot, release_slot, SlotGuard};
pub use billing::spend_allowed;
pub use usage_events::{record_usage, record_usage_priced, UsageEvent};

/// Header the console sends with its Clerk session to act on one project.
pub const CONSOLE_PROJECT_HEADER: &str = "x-allternit-project";

/// A principal tests put in place of a verified Clerk session.
#[cfg(test)]
#[derive(Clone)]
pub struct TestSession(pub projects::Principal);

fn console_project(request: &Request) -> Option<String> {
    request
        .headers()
        .get(CONSOLE_PROJECT_HEADER)
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .map(str::to_string)
}

/// Console session → caller for the project named in [`CONSOLE_PROJECT_HEADER`].
/// Takes the headers (and a test principal) by value: a `&Request` held across
/// an await would make the middleware future non-`Send`.
async fn console_v1_caller(
    db: &sqlx::PgPool,
    headers: axum::http::HeaderMap,
    test_principal: Option<projects::Principal>,
    project_id: &str,
) -> Result<PlatformCaller, PlatformError> {
    let who = match test_principal {
        Some(who) => who,
        None => console::principal(&headers).await?.0,
    };
    caller::console_caller(db, &who, project_id).await
}

#[cfg(test)]
fn test_principal(request: &Request) -> Option<projects::Principal> {
    request.extensions().get::<TestSession>().map(|t| t.0.clone())
}

#[cfg(not(test))]
fn test_principal(_request: &Request) -> Option<projects::Principal> {
    None
}

/// Is the Platform API switched on for this process?
pub fn platform_api_enabled() -> bool {
    std::env::var("ALLTERNIT_PLATFORM_API")
        .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
        .unwrap_or(false)
}

/// Clerk user ids allowed to use the Platform API while it is switched off for
/// everyone else (`ALLTERNIT_PLATFORM_API_BETA_OWNERS`, comma separated): their
/// console and the projects they own work; every other caller still gets
/// `platform_api_disabled`. Used for live tests before launch.
pub fn beta_owners_from_env() -> Vec<String> {
    std::env::var("ALLTERNIT_PLATFORM_API_BETA_OWNERS")
        .unwrap_or_default()
        .split(',')
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect()
}

/// Where the on/off switch comes from. `FromEnv` in production; tests force it.
#[derive(Clone, Debug)]
pub enum Gate {
    FromEnv,
    Forced(bool),
    /// Off, except for these owners (tests of the beta path).
    BetaOnly(Vec<String>),
}

impl Gate {
    fn enabled(&self) -> bool {
        match self {
            Gate::FromEnv => platform_api_enabled(),
            Gate::Forced(on) => *on,
            Gate::BetaOnly(_) => false,
        }
    }

    fn beta_owners(&self) -> Vec<String> {
        match self {
            Gate::FromEnv => beta_owners_from_env(),
            Gate::Forced(_) => Vec::new(),
            Gate::BetaOnly(owners) => owners.clone(),
        }
    }
}

/// Collects `/v1` routes and remembers `(METHOD, "/v1/x/{id}")` for the
/// OpenAPI check.
pub struct RouteTable {
    router: Router<Arc<ApiState>>,
    routes: Vec<(&'static str, String)>,
}

impl RouteTable {
    fn new() -> Self {
        Self { router: Router::new(), routes: Vec::new() }
    }

    /// Register `path` (axum `:param` syntax) with the HTTP methods in `verbs`
    /// (the verbs `handlers` actually serves; they are what the spec lists).
    pub fn add(
        mut self,
        path: &'static str,
        verbs: &[&'static str],
        handlers: MethodRouter<Arc<ApiState>>,
    ) -> Self {
        self.router = self.router.route(path, handlers);
        let spec_path = path
            .split('/')
            .map(|seg| match seg.strip_prefix(':') {
                Some(name) => format!("{{{name}}}"),
                None => seg.to_string(),
            })
            .collect::<Vec<_>>()
            .join("/");
        for verb in verbs {
            self.routes.push((verb, spec_path.clone()));
        }
        self
    }
}

fn build_table() -> RouteTable {
    // One line per area. Later phases add theirs here.
    let table = RouteTable::new();
    let table = accounts::register(table);
    let table = agents::register(table);
    let table = knowledge::register(table);
    let table = conversations::register(table);
    let table = ag_ui::register(table);
    let table = model_keys::register(table);
    let table = numbers::register(table);
    let table = texts::register(table);
    let table = calls::register(table);
    let table = webhooks::register(table);
    let table = billing::register(table);
    let table = channels::register(table);
    let table = twin::register(table);
    let table = computers::register(table);
    let table = phones::register(table);
    let table = mailboxes::register(table);
    let table = identities::register(table);
    let table = project_tracing::register(table);
    // Platform API parity program (lanes 1-4 fill these in; nothing else edits this list).
    let table = decisions::register(table);
    let table = responses::register(table);
    let table = model_messages::register(table);
    let table = approvals::register(table);
    let table = automations::register(table);
    usage::register(table)
}

/// `(METHOD, path)` for every registered `/v1` route, with `{param}` paths.
pub fn registered_routes() -> Vec<(&'static str, String)> {
    build_table().routes
}

#[derive(Clone)]
struct PlatformState {
    api: Arc<ApiState>,
    gate: Gate,
    /// `/v1/agents` is also the Agency API's path: non-project credentials go there.
    agency: Arc<crate::routes::agency_forward::AgencyForward>,
}

/// The Platform API router (`/v1/*` plus the console routes). Mount once from
/// `lib.rs`: `.merge(routes::platform_v1::router(&state))`.
pub fn router(state: &Arc<ApiState>) -> Router<Arc<ApiState>> {
    router_gated(state, Gate::FromEnv)
}

pub fn router_gated(state: &Arc<ApiState>, gate: Gate) -> Router<Arc<ApiState>> {
    router_with_agency(state, gate, Arc::new(crate::routes::agency_forward::AgencyForward::from_env()))
}

pub fn router_with_agency(state: &Arc<ApiState>, gate: Gate, agency: Arc<crate::routes::agency_forward::AgencyForward>) -> Router<Arc<ApiState>> {
    if let Some(c) = &state.credential_cipher {
        project_tracing::set_cipher(c.clone());
    }
    let ps = PlatformState { api: state.clone(), gate, agency };

    let v1 = build_table()
        .router
        .layer(axum::middleware::from_fn_with_state(ps.clone(), v1_middleware));

    // Console route files, one per lane (console Waves 1–6): every one sits
    // behind console_gate with the projects and keys routes.
    let console = console::routes()
        .merge(project_billing::routes())
        .merge(console_playground::routes())
        .merge(console_pricing::routes())
        .merge(console_governance::routes())
        .merge(oauth_apps::routes())
        .layer(axum::middleware::from_fn_with_state(ps, console_gate));

    Router::new().merge(v1).merge(console)
}

async fn console_gate(
    axum::extract::State(ps): axum::extract::State<PlatformState>,
    request: Request,
    next: Next,
) -> Response {
    if !ps.gate.enabled() {
        let beta = ps.gate.beta_owners();
        let allowed = !beta.is_empty()
            && match console::principal(request.headers()).await {
                Ok((p, _)) => beta.contains(&p.user_id),
                Err(_) => false,
            };
        if !allowed {
            return PlatformError::disabled().into_response();
        }
    }
    next.run(request).await
}

async fn v1_middleware(
    axum::extract::State(ps): axum::extract::State<PlatformState>,
    mut request: Request,
    next: Next,
) -> Response {
    // The Agency API owns `/v1/agents` and `/v1/decisions` for everything but project
    // keys (and OAuth access tokens, which get the Platform's 403 below), whether or
    // not the Platform API is switched on. Clerk and `allternit_*`
    // callers of `/v1/decisions` (Desktop, computer use) keep reaching the agency node;
    // project keys and console sessions get the Platform Decisions resource
    // (`decisions.rs`), every method: `GET /v1/decisions` (the list) included.
    // Handlers that call the agency node (`decisions.rs`) take it from here, so tests
    // can point `router_with_agency` at a stand-in node.
    request.extensions_mut().insert(ps.agency.clone());
    let console_project = console_project(&request);
    if matches!(request.uri().path(), "/v1/agents" | "/v1/decisions") {
        let platform_bearer = request
            .headers()
            .get(header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.strip_prefix("Bearer "))
            .is_some_and(|t| caller::is_platform_bearer(t.trim()));
        if !platform_bearer && console_project.is_none() {
            return crate::routes::agency_forward::forward(ps.api.clone(), ps.agency.clone(), request).await;
        }
    }
    let beta = if ps.gate.enabled() { None } else { Some(ps.gate.beta_owners()) };
    if beta.as_ref().is_some_and(Vec::is_empty) {
        return PlatformError::disabled().into_response();
    }
    let db = &ps.api.db;

    let token = request
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .map(str::trim);
    let authenticated = match (&console_project, token) {
        // A project key (or OAuth token) always wins; the console header only
        // applies to a session.
        (Some(project_id), Some(t)) if !caller::is_platform_bearer(t) => {
            let (headers, test) = (request.headers().clone(), test_principal(&request));
            console_v1_caller(db, headers, test, project_id).await
        }
        _ => {
            let client_ip = crate::services::api_keys::client_ip_from_request(&request);
            caller::authenticate_from(db, token, client_ip).await
        }
    };
    let caller = match authenticated {
        Ok(c) => c,
        // While switched off, nobody learns more than "disabled" from a bad key.
        Err(_) if beta.is_some() => return PlatformError::disabled().into_response(),
        Err(error) => return error.into_response(),
    };
    if beta.as_ref().is_some_and(|owners| !owners.contains(&caller.owner_user_id)) {
        return PlatformError::disabled().into_response();
    }

    let rate = match limits::check_rate_limit(db, &caller).await {
        Ok(info) => info,
        Err((error, info)) => return limits::rate_limited_response(error, info),
    };

    request.extensions_mut().insert(caller.clone());
    let mut response = if request.method() == axum::http::Method::POST {
        limits::run_idempotent(db, &caller, request, next).await
    } else {
        next.run(request).await
    };
    rate.apply(response.headers_mut());
    response
}

/// JSON body extractor that reports malformed input in the `/v1` error format.
pub struct ApiJson<T>(pub T);

#[async_trait]
impl<S: Send + Sync, T: DeserializeOwned> FromRequest<S> for ApiJson<T> {
    type Rejection = PlatformError;

    async fn from_request(request: Request, state: &S) -> Result<Self, Self::Rejection> {
        match axum::Json::<T>::from_request(request, state).await {
            Ok(axum::Json(value)) => Ok(ApiJson(value)),
            Err(JsonRejection::MissingJsonContentType(_)) => Err(PlatformError::invalid_request(
                "invalid_content_type",
                "Send a JSON body with 'Content-Type: application/json'.",
            )),
            Err(rejection) => Err(PlatformError::invalid_request(
                "invalid_json",
                rejection.body_text(),
            )),
        }
    }
}

/// Query-string extractor that reports malformed input in the `/v1` error format.
pub struct ApiQuery<T>(pub T);

#[async_trait]
impl<S: Send + Sync, T: DeserializeOwned> FromRequestParts<S> for ApiQuery<T> {
    type Rejection = PlatformError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        Query::<T>::from_request_parts(parts, state)
            .await
            .map(|Query(v)| ApiQuery(v))
            .map_err(|r| PlatformError::invalid_request("invalid_query", r.body_text()))
    }
}

/// `{id}` path params: a missing/foreign row is always 404, never a hint.
pub fn new_id(prefix: &str) -> String {
    format!("{prefix}{}", hex::encode(rand::random::<[u8; 12]>()))
}

#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_p1;
#[cfg(test)]
mod tests_p2;
#[cfg(test)]
mod tests_p2_tools;
#[cfg(test)]
mod tests_p5_console;
#[cfg(test)]
mod tests_governance;
#[cfg(test)]
mod tests_p3;
#[cfg(test)]
mod tests_p5;
#[cfg(test)]
mod tests_p4;
#[cfg(test)]
mod tests_p6_computers;
#[cfg(test)]
mod tests_p7_phones;
#[cfg(test)]
mod tests_p7_mail;
#[cfg(test)]
mod tests_p8_automations;
#[cfg(test)]
mod tests_oauth_caller;
