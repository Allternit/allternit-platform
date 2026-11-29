//! `GET /api/v1/models/thinking`: the shared thinking table
//! (`model-thinking.json`, the same file allternit-api serves on its own
//! `/api/v1/models/thinking`). Web and phones read it here when no computer is
//! paired. Public and static, body unchanged, with a strong ETag (SHA-256 of
//! the file) and `Cache-Control: public, max-age=3600`; `If-None-Match`
//! answers 304.

use std::sync::{Arc, OnceLock};

use axum::{
    http::{header, HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::get,
    Router,
};
use sha2::{Digest, Sha256};

use crate::ApiState;

const TABLE_JSON: &str =
    include_str!("../../../gizzi-code/src/runtime/providers/discovery/model-thinking.json");

pub fn routes() -> Router<Arc<ApiState>> {
    Router::new().route("/api/v1/models/thinking", get(get_thinking))
}

fn etag_for(table_json: &str) -> String {
    let digest = Sha256::digest(table_json.as_bytes());
    format!("\"mt-{}\"", hex::encode(&digest[..16]))
}

fn etag() -> &'static str {
    static ETAG: OnceLock<String> = OnceLock::new();
    ETAG.get_or_init(|| etag_for(TABLE_JSON))
}

fn etag_matches(headers: &HeaderMap, etag: &str) -> bool {
    headers
        .get_all(header::IF_NONE_MATCH)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(','))
        .map(|v| v.trim().trim_start_matches("W/"))
        .any(|v| v == "*" || v == etag)
}

async fn get_thinking(headers: HeaderMap) -> Response {
    let etag = etag();
    let cache = [
        (header::ETAG, etag),
        (header::CACHE_CONTROL, "public, max-age=3600"),
    ];
    if etag_matches(&headers, etag) {
        return (StatusCode::NOT_MODIFIED, cache).into_response();
    }
    (
        cache,
        [(header::CONTENT_TYPE, "application/json")],
        TABLE_JSON,
    )
        .into_response()
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use axum::http::Request;
    use http_body_util::BodyExt;
    use serde_json::Value;
    use tower::ServiceExt;

    fn router() -> Router {
        Router::new().route("/api/v1/models/thinking", get(get_thinking))
    }

    #[tokio::test]
    async fn thinking_route_is_public_cached_and_unchanged() {
        let response = router()
            .oneshot(Request::get("/api/v1/models/thinking").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(response.headers()[header::CACHE_CONTROL], "public, max-age=3600");
        let tag = response.headers()[header::ETAG].to_str().unwrap().to_string();
        assert_eq!(tag, etag_for(TABLE_JSON));
        let payload: Value =
            serde_json::from_slice(&response.into_body().collect().await.unwrap().to_bytes()).unwrap();
        assert_eq!(payload, serde_json::from_str::<Value>(TABLE_JSON).unwrap());

        let response = router()
            .oneshot(
                Request::get("/api/v1/models/thinking")
                    .header(header::IF_NONE_MATCH, tag)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::NOT_MODIFIED);
    }
}
