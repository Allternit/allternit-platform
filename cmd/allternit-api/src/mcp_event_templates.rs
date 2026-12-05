//! MCP Events program step 4.14 (contract C13 and C14).
//!
//! `GET /api/v1/mcp/events/templates` serves `assets/event_templates.json`, the
//! one source of truth for event templates: the official set ships with the app
//! (`origin: "allternit"`), community templates are added to the same file
//! through a reviewed PR. The file is validated at load with the same rules as
//! a rule or watch (`mcp_wake::validate_when`), so a bad entry fails the
//! tests, not a user.
//!
//! `GET /api/v1/mcp/events/webhooks` reads the webhook store (the rows the
//! Catalog Webhooks tab shows) as `{webhooks:[{id,name,target,lastDeliveryAt,
//! status}]}` for Automation Tasks (C14); the overview route includes it.

use std::collections::HashSet;
use std::sync::{Arc, OnceLock};

use axum::{extract::State, http::StatusCode, response::{IntoResponse, Response}, routing::get, Extension, Json, Router};
use rusqlite::params;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::{auth::AuthUser, mcp_wake::WhenFilter, AppState};

const BUNDLED: &str = include_str!("../assets/event_templates.json");

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    templates: Vec<Template>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Template {
    pub id: String,
    pub origin: String,
    pub author: String,
    pub title: String,
    pub description: String,
    pub source: Value,
    pub event: String,
    pub mode: String,
    #[serde(default)]
    pub when: Vec<WhenFilter>,
    pub instruction: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub digest_window_seconds: Option<u32>,
}

fn validate(t: &Template) -> Result<(), String> {
    let id = &t.id;
    if id.trim().is_empty() || t.title.trim().is_empty() || t.event.trim().is_empty() || t.instruction.trim().is_empty() {
        return Err(format!("template {id}: id, title, event and instruction are required"));
    }
    if !matches!(t.origin.as_str(), "allternit" | "community") || t.author.trim().is_empty() {
        return Err(format!("template {id}: origin is allternit or community, and an author is required"));
    }
    if !matches!(t.mode.as_str(), "wake" | "watch") {
        return Err(format!("template {id}: mode is wake or watch"));
    }
    let kind = t.source.get("kind").and_then(Value::as_str);
    let ok = match kind {
        Some("connector") => t.source.get("connector").and_then(Value::as_str).is_some_and(|c| !c.is_empty()),
        Some("allternit") => true,
        _ => false,
    };
    if !ok {
        return Err(format!("template {id}: source is {{kind:connector,connector}} or {{kind:allternit}}"));
    }
    crate::mcp_wake::validate_when(&t.when).map_err(|e| format!("template {id}: {e}"))?;
    if let Some(w) = t.digest_window_seconds {
        crate::mcp_wake::validate_digest_window(w).map_err(|e| format!("template {id}: {e}"))?;
    }
    Ok(())
}

pub fn parse(raw: &str) -> Result<Vec<Template>, String> {
    let file: File = serde_json::from_str(raw).map_err(|e| format!("event_templates.json: {e}"))?;
    let mut seen = HashSet::new();
    for t in &file.templates {
        validate(t)?;
        if !seen.insert(t.id.clone()) {
            return Err(format!("template {}: duplicate id", t.id));
        }
    }
    Ok(file.templates)
}

fn bundled() -> &'static Result<Vec<Template>, String> {
    static CELL: OnceLock<Result<Vec<Template>, String>> = OnceLock::new();
    CELL.get_or_init(|| parse(BUNDLED))
}

async fn templates_h() -> Response {
    match bundled() {
        Ok(t) => Json(json!({ "templates": t })).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({ "error": e }))).into_response(),
    }
}

/// Webhook rows for the user (own, or their organization's), newest first.
pub fn webhooks_for(conn: &rusqlite::Connection, user_id: &str, org_id: Option<&str>) -> rusqlite::Result<Vec<Value>> {
    let mut stmt = conn.prepare(
        "SELECT t.id, t.name, t.target_agent_id, t.active,
                (SELECT MAX(d.created_at) FROM webhook_trigger_deliveries d WHERE d.trigger_id = t.id)
         FROM webhook_triggers t WHERE t.user_id = ?1 OR t.org_id = ?2 ORDER BY t.created_at DESC",
    )?;
    let rows = stmt
        .query_map(params![user_id, org_id], |r| {
            let active: bool = r.get(3)?;
            Ok(json!({
                "id": r.get::<_, String>(0)?,
                "name": r.get::<_, String>(1)?,
                "target": r.get::<_, String>(2)?,
                "lastDeliveryAt": r.get::<_, Option<String>>(4)?,
                "status": if active { "active" } else { "paused" },
            }))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}

async fn webhooks_h(State(state): State<Arc<AppState>>, Extension(user): Extension<AuthUser>) -> Response {
    let db = state.db.clone();
    let rows = tokio::task::spawn_blocking(move || {
        let conn = db.connect()?;
        webhooks_for(&conn, &user.user_id, user.organization_id.as_deref())
    })
    .await;
    match rows {
        Ok(Ok(w)) => Json(json!({ "webhooks": w })).into_response(),
        Ok(Err(e)) => (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({ "error": e.to_string() }))).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({ "error": e.to_string() }))).into_response(),
    }
}

/// Merged into `mcp_events_client::connector_events_router_with`, so these are
/// `/api/v1/mcp/events/templates` and `/api/v1/mcp/events/webhooks`. No
/// existing route starts with `/events/` (the others are `/connectors/:id/events…`).
pub fn router() -> Router<Arc<AppState>> {
    Router::new()
        .route("/events/templates", get(templates_h))
        .route("/events/webhooks", get(webhooks_h))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundled_set_is_ten_official_templates_with_valid_filters() {
        let t = bundled().as_ref().expect("bundled templates parse and validate");
        assert_eq!(t.len(), 10);
        assert!(t.iter().all(|t| t.origin == "allternit" && t.author == "Allternit"));
        assert!(t.iter().all(|t| t.when.len() <= crate::mcp_wake::WHEN_MAX_FILTERS && crate::mcp_wake::validate_when(&t.when).is_ok()));
        assert!(t.iter().all(|t| t.event != "booking.created"));
        assert_eq!(t.iter().filter(|t| t.mode == "wake").count() + t.iter().filter(|t| t.mode == "watch").count(), 10);
    }

    #[test]
    fn parse_refuses_a_bad_filter_and_a_duplicate_id() {
        let bad = BUNDLED.replacen("\"op\": \"eq\"", "\"op\": \"matches\"", 1);
        assert!(parse(&bad).is_err());
        let one = &bundled().as_ref().unwrap()[0];
        let dup = serde_json::to_string(&json!({ "templates": [one, one] })).unwrap();
        assert!(parse(&dup).unwrap_err().contains("duplicate"));
    }

    #[tokio::test]
    async fn templates_route_serves_the_bundled_set() {
        use axum::{body::Body, http::Request};
        use http_body_util::BodyExt;
        use tower::ServiceExt;
        let res = Router::new()
            .route("/events/templates", get(templates_h))
            .oneshot(Request::get("/events/templates").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let v: Value = serde_json::from_slice(&res.into_body().collect().await.unwrap().to_bytes()).unwrap();
        let list = v["templates"].as_array().unwrap();
        assert_eq!(list.len(), 10);
        assert!(list.iter().all(|t| t["origin"] == "allternit" && t["event"] != "booking.created"));
    }

    #[test]
    fn webhooks_reader_lists_a_stored_webhook_with_its_last_delivery() {
        let db = crate::db::DbHandle::new_memory().unwrap();
        let c = db.connect().unwrap();
        c.execute("INSERT INTO webhook_triggers (id,user_id,org_id,name,source,event_type,target_agent_id,secret_hash,active) VALUES ('wh1','u1',NULL,'Deploys','github','*','bot_1','h',1)", []).unwrap();
        c.execute("INSERT INTO webhook_triggers (id,user_id,org_id,name,source,event_type,target_agent_id,secret_hash,active) VALUES ('wh2','u2',NULL,'Other','github','*','bot_2','h',1)", []).unwrap();
        c.execute("INSERT INTO webhook_trigger_deliveries (id,trigger_id,event,payload,status,created_at) VALUES ('d1','wh1','push','{}','accepted','2026-12-04 10:00:00')", []).unwrap();
        let rows = webhooks_for(&c, "u1", None).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0]["id"], "wh1");
        assert_eq!(rows[0]["name"], "Deploys");
        assert_eq!(rows[0]["target"], "bot_1");
        assert_eq!(rows[0]["lastDeliveryAt"], "2026-12-04 10:00:00");
        assert_eq!(rows[0]["status"], "active");
    }
}
