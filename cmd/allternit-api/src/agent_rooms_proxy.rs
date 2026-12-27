//! `/api/v1/agent-rooms…` for local callers (Gizzi, any MCP client): the cloud's room
//! routes a computer may call, signed with the runtime signature and passed through with
//! the cloud's own status and body (contracts/agent-rooms).
//!
//! The signature speaks for the account this computer is paired to, so only that owner
//! (or the local service token acting for it) gets through. The people, rename, delete
//! and resume routes need a person's token and are not here.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use axum::{
    body::Bytes,
    extract::{Extension, Path, RawQuery},
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::{delete, get, post},
    Json, Router,
};
use reqwest::Method;
use serde_json::{json, Value};

use crate::auth::{AuthUser, INTERNAL_SERVICE_USER_ID};
use crate::relay_auth::RelaySecret;
use crate::AppState;

/// The same path on the cloud and here.
pub const ROOMS_PATH: &str = "/api/v1/agent-rooms";
const TIMEOUT: Duration = Duration::from_secs(20);

/// The cloud's room routes, called as this computer.
#[async_trait]
pub trait RoomCloud: Send + Sync {
    /// The account this computer is paired to.
    fn owner(&self) -> Option<String>;
    /// `(status, JSON body)`; `Err` when the cloud could not be asked.
    async fn call(&self, method: Method, path: &str, query: Option<&str>, body: Vec<u8>) -> Result<(u16, Value), String>;
}

pub struct HttpRooms {
    base: String,
    secret: Arc<dyn RelaySecret>,
}

impl HttpRooms {
    pub fn from_process() -> Self {
        Self { base: crate::phone_sync::cloud_base(), secret: crate::relay_auth::process_secret() }
    }
}

#[async_trait]
impl RoomCloud for HttpRooms {
    fn owner(&self) -> Option<String> {
        self.secret.paired_owner()
    }

    async fn call(&self, method: Method, path: &str, query: Option<&str>, body: Vec<u8>) -> Result<(u16, Value), String> {
        let (Some(token), Some(owner), Some(runtime_id)) = (self.secret.device_token(), self.secret.paired_owner(), self.secret.runtime_id()) else {
            return Err("This computer isn't connected to an Allternit account.".into());
        };
        let query = query.map(|q| format!("?{q}")).unwrap_or_default();
        let mut req = crate::net_client::client()
            .request(method.clone(), format!("{}{path}{query}", self.base))
            .timeout(TIMEOUT)
            .header("content-type", "application/json")
            .header(crate::relay_auth::RUNTIME_ID_HEADER, runtime_id);
        // Signed over the path without the query, like every runtime call.
        for (k, v) in crate::relay_auth::signed_headers(&token, &owner, method.as_str(), path, &body) {
            req = req.header(k, v);
        }
        let res = req.body(body).send().await.map_err(|e| format!("The Allternit cloud can't be reached: {}", e.without_url()))?;
        let status = res.status().as_u16();
        let value = res.json::<Value>().await.map_err(|_| format!("The Allternit cloud answered {status} without a readable body."))?;
        Ok((status, value))
    }
}

pub fn agent_rooms_router() -> Router<Arc<AppState>> {
    router_with(Arc::new(HttpRooms::from_process()))
}

pub fn router_with<S: Clone + Send + Sync + 'static>(cloud: Arc<dyn RoomCloud>) -> Router<S> {
    Router::new()
        .route("/agent-rooms", get(forward))
        .route("/agent-rooms/:id", get(forward))
        .route("/agent-rooms/:id/members", post(forward))
        .route("/agent-rooms/:id/members/:member_id", delete(forward))
        .route("/agent-rooms/:id/posts", get(forward).post(forward))
        .layer(Extension(cloud))
}

fn fail(status: StatusCode, message: &str) -> Response {
    (status, Json(json!({ "error": message }))).into_response()
}

/// The cloud path for a matched route. Ids are encoded again, so none can add a segment.
fn cloud_path(route: &str, params: &HashMap<String, String>) -> String {
    let id = |k: &str| params.get(k).map(|v| urlencoding::encode(v).into_owned()).unwrap_or_default();
    let tail = route.split_once("/agent-rooms").map_or("", |(_, t)| t);
    format!("{ROOMS_PATH}{}", tail.replace(":member_id", &id("member_id")).replace(":id", &id("id")))
}

async fn forward(
    Extension(cloud): Extension<Arc<dyn RoomCloud>>,
    Extension(user): Extension<AuthUser>,
    route: axum::extract::MatchedPath,
    Path(params): Path<HashMap<String, String>>,
    RawQuery(query): RawQuery,
    method: Method,
    body: Bytes,
) -> Response {
    let Some(owner) = cloud.owner() else {
        return fail(StatusCode::BAD_GATEWAY, "This computer isn't connected to an Allternit account.");
    };
    if user.user_id != owner && user.user_id != INTERNAL_SERVICE_USER_ID {
        return fail(StatusCode::FORBIDDEN, "This computer is connected to another Allternit account.");
    }
    if params.values().any(|v| matches!(v.as_str(), "." | "..")) {
        return fail(StatusCode::NOT_FOUND, "Room not found.");
    }
    match cloud.call(method, &cloud_path(route.as_str(), &params), query.as_deref(), body.to_vec()).await {
        Ok((status, v)) => (StatusCode::from_u16(status).unwrap_or(StatusCode::BAD_GATEWAY), Json(v)).into_response(),
        Err(e) => fail(StatusCode::BAD_GATEWAY, &e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;
    use tower::ServiceExt;

    #[derive(Default)]
    struct Fake {
        calls: Mutex<Vec<(String, String, Option<String>, Vec<u8>)>>,
        down: bool,
    }

    #[async_trait]
    impl RoomCloud for Fake {
        fn owner(&self) -> Option<String> {
            Some("eoj".into())
        }
        async fn call(&self, method: Method, path: &str, query: Option<&str>, body: Vec<u8>) -> Result<(u16, Value), String> {
            self.calls.lock().unwrap().push((method.to_string(), path.into(), query.map(str::to_string), body));
            if self.down {
                return Err("The Allternit cloud can't be reached".into());
            }
            Ok((429, json!({ "error": "RATE_LIMITED" })))
        }
    }

    async fn ask(cloud: Arc<Fake>, user: &str, method: &str, path: &str, body: &str) -> (u16, Value) {
        let user = AuthUser { user_id: user.into(), email: None, name: None, avatar_url: None, tenant_id: None, organization_id: None, organization_role: None, organization_slug: None };
        // Nested like production, where the matched route starts with `/api/v1`.
        let app: Router = Router::new().nest("/api/v1", router_with(cloud)).layer(Extension(user));
        let req = axum::http::Request::builder().method(method).uri(path).body(axum::body::Body::from(body.to_string())).unwrap();
        let res = app.oneshot(req).await.unwrap();
        let status = res.status().as_u16();
        let bytes = axum::body::to_bytes(res.into_body(), 1 << 20).await.unwrap();
        (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
    }

    #[tokio::test]
    async fn a_room_call_keeps_its_path_query_and_body_and_the_clouds_answer() {
        let cloud = Arc::new(Fake::default());
        let (status, v) = ask(cloud.clone(), "eoj", "POST", "/api/v1/agent-rooms/room_1/posts", "{\"text\":\"hi\"}").await;
        assert_eq!((status, v["error"].as_str()), (429, Some("RATE_LIMITED")));
        ask(cloud.clone(), "eoj", "GET", "/api/v1/agent-rooms/room_1/posts?after=2&memberId=mem_1", "").await;
        ask(cloud.clone(), INTERNAL_SERVICE_USER_ID, "DELETE", "/api/v1/agent-rooms/room_1/members/mem%2F1", "").await;
        ask(cloud.clone(), "eoj", "GET", "/api/v1/agent-rooms", "").await;
        let calls = cloud.calls.lock().unwrap();
        assert_eq!(calls[0], ("POST".into(), "/api/v1/agent-rooms/room_1/posts".into(), None, b"{\"text\":\"hi\"}".to_vec()));
        assert_eq!((calls[1].1.as_str(), calls[1].2.as_deref()), ("/api/v1/agent-rooms/room_1/posts", Some("after=2&memberId=mem_1")));
        assert_eq!(calls[2].1, "/api/v1/agent-rooms/room_1/members/mem%2F1");
        assert_eq!(calls[3].1, "/api/v1/agent-rooms");
    }

    #[tokio::test]
    async fn another_account_is_refused_and_a_cloud_that_is_down_is_a_502() {
        let cloud = Arc::new(Fake { down: true, ..Default::default() });
        assert_eq!(ask(cloud.clone(), "sam", "GET", "/api/v1/agent-rooms", "").await.0, 403);
        assert!(cloud.calls.lock().unwrap().is_empty());
        let (status, v) = ask(cloud.clone(), "eoj", "GET", "/api/v1/agent-rooms", "").await;
        assert_eq!(status, 502);
        assert!(v["error"].is_string());
        // A person's routes are not proxied.
        assert_eq!(ask(cloud, "eoj", "POST", "/api/v1/agent-rooms/room_1/resume", "{}").await.0, 404);
    }
}
