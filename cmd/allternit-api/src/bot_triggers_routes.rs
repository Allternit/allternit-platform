//! `GET /api/v1/bots/:bot_id/triggers`: one read-only list of everything that
//! can wake a bot: schedules (routines), webhook triggers and MCP connector
//! event subscriptions. Writes stay on their own routes
//! (`/automation/routines`, `/webhook-triggers`, `/mcp/connectors/:id/events`).

use axum::{
    extract::{Extension, Path, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::get,
    Json, Router,
};
use rusqlite::params;
use serde_json::{json, Value};
use std::sync::Arc;

use crate::{auth::AuthUser, bot_event_routes::verify_bot_ownership, AppState};

pub fn bot_triggers_router() -> Router<Arc<AppState>> {
    Router::new().route("/bots/:bot_id/triggers", get(list_bot_triggers))
}

/// Map a connector subscription status onto active / paused / error.
fn connector_status(status: &str) -> &'static str {
    match status {
        "active" => "active",
        "error" | "needs_reauth" => "error",
        _ => "paused",
    }
}

fn routine_status(status: &str, last_run_failed: bool) -> &'static str {
    match status {
        "active" if last_run_failed => "error",
        "active" => "active",
        "error" | "failed" => "error",
        _ => "paused",
    }
}

fn item(kind: &str, id: &str, name: &str, status: &str, last: Option<String>, reason: Option<String>, extra: Value) -> Value {
    let mut v = json!({
        "kind": kind, "id": id, "name": name, "status": status,
        "lastFiredAt": last, "errorReason": reason,
    });
    if let (Some(o), Some(e)) = (v.as_object_mut(), extra.as_object()) {
        for (k, val) in e {
            o.insert(k.clone(), val.clone());
        }
    }
    v
}

fn schedule_items(conn: &rusqlite::Connection, user_id: &str, bot_id: &str) -> rusqlite::Result<Vec<Value>> {
    let mut stmt = conn.prepare(
        "SELECT r.id, r.name, r.status, r.schedule_type, r.schedule_expression, r.timezone, r.last_run_at, r.next_run_at,
                (SELECT status FROM routine_runs x WHERE x.routine_id = r.id ORDER BY x.scheduled_at DESC LIMIT 1),
                (SELECT outcome_reason FROM routine_runs x WHERE x.routine_id = r.id ORDER BY x.scheduled_at DESC LIMIT 1)
         FROM routines r WHERE r.user_id = ?1 AND r.agent_id = ?2 ORDER BY r.created_at, r.id",
    )?;
    let rows = stmt.query_map(params![user_id, bot_id], |r| {
        let kind: String = r.get(3)?;
        let expr: String = r.get(4)?;
        let run_status: Option<String> = r.get(8)?;
        let failed = run_status.as_deref() == Some("failed");
        let reason: Option<String> = r.get(9)?;
        let status: String = r.get(2)?;
        Ok(item(
            "schedule",
            &r.get::<_, String>(0)?,
            &r.get::<_, String>(1)?,
            routine_status(&status, failed),
            r.get(6)?,
            if failed { reason } else { None },
            json!({
                "cron": (kind == "cron").then(|| expr.clone()),
                "scheduleType": kind,
                "scheduleExpression": expr,
                "timezone": r.get::<_, Option<String>>(5)?,
                "nextRunAt": r.get::<_, Option<String>>(7)?,
            }),
        ))
    })?;
    rows.collect()
}

fn webhook_items(conn: &rusqlite::Connection, user_id: &str, org_id: Option<&str>, bot_id: &str) -> rusqlite::Result<Vec<Value>> {
    let mut stmt = conn.prepare(
        "SELECT t.id, t.name, t.active, t.source, t.event_type, t.public_url,
                (SELECT created_at FROM webhook_trigger_deliveries d WHERE d.trigger_id = t.id ORDER BY d.created_at DESC LIMIT 1),
                (SELECT status FROM webhook_trigger_deliveries d WHERE d.trigger_id = t.id ORDER BY d.created_at DESC LIMIT 1),
                (SELECT error FROM webhook_trigger_deliveries d WHERE d.trigger_id = t.id ORDER BY d.created_at DESC LIMIT 1)
         FROM webhook_triggers t
         WHERE t.target_agent_id = ?3 AND (t.user_id = ?1 OR (?2 IS NOT NULL AND t.org_id = ?2))
         ORDER BY t.created_at, t.id",
    )?;
    let rows = stmt.query_map(params![user_id, org_id, bot_id], |r| {
        let active = r.get::<_, i32>(2)? != 0;
        let failed = r.get::<_, Option<String>>(7)?.as_deref() == Some("failed");
        let status = if !active { "paused" } else if failed { "error" } else { "active" };
        let reason: Option<String> = r.get(8)?;
        let id: String = r.get(0)?;
        Ok(item(
            "webhook",
            &id,
            &r.get::<_, String>(1)?,
            status,
            r.get(6)?,
            if failed { reason } else { None },
            json!({
                "webhookId": id,
                "source": r.get::<_, String>(3)?,
                "event": r.get::<_, String>(4)?,
                "url": r.get::<_, Option<String>>(5)?,
            }),
        ))
    })?;
    rows.collect()
}

async fn list_bot_triggers(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    Path(bot_id): Path<String>,
) -> Response {
    if !verify_bot_ownership(&state, &user.user_id, &bot_id).await {
        return (StatusCode::FORBIDDEN, Json(json!({"error": "bot not found or access denied"}))).into_response();
    }
    let db = state.db.clone();
    let (uid, oid, bid) = (user.user_id.clone(), user.organization_id.clone(), bot_id.clone());
    let local = tokio::task::spawn_blocking(move || {
        let conn = db.connect()?;
        let mut all = schedule_items(&conn, &uid, &bid)?;
        all.extend(webhook_items(&conn, &uid, oid.as_deref(), &bid)?);
        Ok::<_, rusqlite::Error>(all)
    })
    .await;
    let mut triggers = match local {
        Ok(Ok(v)) => v,
        Ok(Err(e)) => return (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({"error": e.to_string()}))).into_response(),
        Err(e) => return (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({"error": e.to_string()}))).into_response(),
    };
    match crate::mcp_events_client::subscriptions_for_bot(&state, &user.user_id, &bot_id).await {
        Ok(subs) => {
            for s in subs {
                let failed = connector_status(&s.status) == "error";
                triggers.push(item(
                    "connector_event",
                    &s.id,
                    &s.name,
                    connector_status(&s.status),
                    s.last_event_at.clone(),
                    if failed { s.error_reason.clone().or(s.error_message.clone()) } else { None },
                    json!({ "connectorId": s.connector_id, "event": s.name }),
                ));
            }
        }
        Err(e) => return (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({"error": e}))).into_response(),
    }
    let total = triggers.len();
    Json(json!({ "botId": bot_id, "triggers": triggers, "total": total })).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use axum::http::Request;
    use http_body_util::BodyExt;
    use tower::ServiceExt;

    fn user(id: &str) -> AuthUser {
        AuthUser {
            user_id: id.to_string(),
            email: None,
            name: None,
            avatar_url: None,
            tenant_id: None,
            organization_id: None,
            organization_role: None,
            organization_slug: None,
        }
    }

    async fn get_triggers(app: &Router, bot: &str, uid: &str) -> (StatusCode, Value) {
        let resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/bots/{bot}/triggers"))
                    .extension(user(uid))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let status = resp.status();
        let bytes = resp.into_body().collect().await.unwrap().to_bytes();
        (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
    }

    #[test]
    fn status_mapping() {
        assert_eq!(connector_status("active"), "active");
        assert_eq!(connector_status("needs_reauth"), "error");
        assert_eq!(connector_status("pending"), "paused");
        assert_eq!(routine_status("active", true), "error");
        assert_eq!(routine_status("paused", false), "paused");
    }

    #[tokio::test]
    async fn lists_three_kinds_for_own_bot_only() {
        let temp = std::env::temp_dir().join(format!("allternit-bot-triggers-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&temp).unwrap();
        let state = crate::test_helpers::app_state(&temp).await;
        {
            let c = state.db.connect().unwrap();
            c.execute("INSERT INTO agents (id, user_id, name, model, provider) VALUES ('b1','u1','Bot','m','p')", []).unwrap();
            c.execute(
                "INSERT INTO routines (id, user_id, agent_id, name, status, schedule_type, schedule_expression, config)
                 VALUES ('r1','u1','b1','Morning','active','cron','0 9 * * *','{}')",
                [],
            )
            .unwrap();
            c.execute(
                "INSERT INTO webhook_triggers (id, user_id, name, source, event_type, target_agent_id, execution_mode, secret_hash, active)
                 VALUES ('w1','u1','Push','github','push','b1','REQUIRE_APPROVAL','h',1)",
                [],
            )
            .unwrap();
            c.execute(
                "INSERT INTO mcp_event_subscriptions (id, user_id, connector_id, name, arguments, bot_id, execution_mode, secret, status, event_count, created_at, updated_at)
                 VALUES ('s1','u1','c1','issue.opened','{}','b1','REQUIRE_APPROVAL','x','active',0,'2026-01-01','2026-01-01')",
                [],
            )
            .unwrap();
        }
        let app = bot_triggers_router().with_state(state);
        let (status, body) = get_triggers(&app, "b1", "u1").await;
        assert_eq!(status, StatusCode::OK);
        let kinds: Vec<&str> = body["triggers"].as_array().unwrap().iter().map(|t| t["kind"].as_str().unwrap()).collect();
        assert_eq!(kinds, vec!["schedule", "webhook", "connector_event"]);
        assert_eq!(body["triggers"][0]["cron"], "0 9 * * *");
        assert_eq!(body["triggers"][2]["connectorId"], "c1");
        let (status, _) = get_triggers(&app, "b1", "u2").await;
        assert_eq!(status, StatusCode::FORBIDDEN);
    }
}
