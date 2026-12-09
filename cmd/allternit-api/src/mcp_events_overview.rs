//! MCP Events program step 4.2 (contract C10, C13, C14).
//!
//! * `GET /api/v1/mcp/events/overview` → `{subscriptions, watches, rules,
//!   recent, webhooks}`: everything the user has listening, in one read.
//!   `recent` is newest first, at most 50 (`{at, connectorId?, event?, text,
//!   watchId?, subscriptionId?}`); `webhooks` comes from the webhook store
//!   ([`crate::mcp_event_templates::webhooks_for`]).
//! * `GET /api/v1/mcp/watches/:id/history` → `{history:[{at, kind, text?,
//!   eventCount?, state?, stateReason?}]}` newest first: the watch's woken
//!   turns (`wake`, or `error` when the turn failed) and its state changes;
//!   404 when the watch is not the caller's.
//! * `POST /api/v1/mcp/connectors/:id/events/reauth` → `{ok:true, authUrl?,
//!   subscriptions}`: retries the connector's subscriptions now; `authUrl`
//!   when the connector's sign-in expired and the user must open it.
//! * The Allternit source (C13): connector id [`ALLTERNIT_SOURCE`] is
//!   Allternit's own events from the backbone, read from the owner ledger
//!   (`runtime_user_events`) and the owner's bots' `bot_events`. There is no
//!   MCP server: watches poll the ledger ([`events_after`]) and subscriptions
//!   are fed by [`pump`].

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use axum::{
    extract::{Extension, Path, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use rusqlite::{params, Connection};
use serde_json::{json, Value};
use tracing::warn;

use crate::auth::AuthUser;
use crate::mcp_events_client::{self as client, Ctx};
use crate::AppState;

/// The connector id of Allternit's own events (C13).
pub const ALLTERNIT_SOURCE: &str = "allternit";

/// The backbone events the Allternit source offers.
pub const ALLTERNIT_EVENTS: &[(&str, &str)] = &[
    ("approval.requested", "Something is waiting for your approval"),
    ("factory.node.updated", "A Factory step changed state"),
    ("factory.run.completed", "A Factory run finished"),
    ("intention.due", "A planned wait reached its due time"),
    ("task.updated", "A task changed"),
    ("computer.status.changed", "A computer started, stopped or changed state"),
];

/// How often an Allternit-source watch reads the ledger.
pub const ALLTERNIT_POLL_MS: u64 = 2000;
/// Most ledger rows one read scans per source table.
const LEDGER_BATCH: i64 = 200;
/// Longest `recent` list the overview returns.
pub const RECENT_MAX: usize = 50;

/// `events/list` for the Allternit source: every event, by poll and webhook.
pub fn allternit_event_defs() -> Vec<Value> {
    ALLTERNIT_EVENTS
        .iter()
        .map(|(name, description)| json!({ "name": name, "description": description, "delivery": ["poll", "webhook"], "inputSchema": { "type": "object" } }))
        .collect()
}

pub fn is_allternit_event(name: &str) -> bool {
    ALLTERNIT_EVENTS.iter().any(|(n, _)| *n == name)
}

// ---------------------------------------------------------------- the owner ledger as an event source

/// `ue:<runtime_user_events.seq>;be:<bot_events.rowid>`.
fn parse_cursor(cursor: &str) -> Option<(i64, i64)> {
    let (mut ue, mut be) = (None, None);
    for part in cursor.split(';') {
        match part.split_once(':') {
            Some(("ue", n)) => ue = n.parse().ok(),
            Some(("be", n)) => be = n.parse().ok(),
            _ => return None,
        }
    }
    Some((ue?, be?))
}

fn format_cursor(ue: i64, be: i64) -> String {
    format!("ue:{ue};be:{be}")
}

fn ledger_end(conn: &Connection, owner: &str) -> rusqlite::Result<(i64, i64)> {
    let ue = conn.query_row("SELECT COALESCE(MAX(seq), 0) FROM runtime_user_events WHERE user_id = ?1", params![owner], |r| r.get(0))?;
    let be = conn.query_row("SELECT COALESCE(MAX(e.rowid), 0) FROM bot_events e JOIN agents a ON a.id = e.bot_id WHERE a.user_id = ?1", params![owner], |r| r.get(0))?;
    Ok((ue, be))
}

/// The backbone name of a ledger row: its registry name when the feed
/// classifies it, else the raw ledger type (emitters such as `intention.due`
/// write the backbone name as the type).
fn backbone_name(event_type: &str, payload: &Value) -> String {
    crate::events_feed::classify(event_type, payload)
        .and_then(|k| k.registry())
        .map(String::from)
        .unwrap_or_else(|| event_type.to_string())
}

/// `owner`'s ledger events named `event` after `cursor`, as event
/// occurrences (`eventId`, `name`, `timestamp`, `data`, `cursor`), and the
/// cursor to read from next. No cursor = from now: nothing is replayed.
/// Rows on incognito threads are never offered.
pub fn events_after(conn: &Connection, owner: &str, event: &str, cursor: Option<&str>) -> rusqlite::Result<(Vec<Value>, String)> {
    let (ue0, be0) = match cursor.and_then(parse_cursor) {
        Some(c) => c,
        None => {
            let (ue, be) = ledger_end(conn, owner)?;
            return Ok((Vec::new(), format_cursor(ue, be)));
        }
    };
    let mut found: Vec<(String, Value)> = Vec::new();
    let (mut ue, mut be) = (ue0, be0);
    {
        let mut stmt = conn.prepare("SELECT seq, id, event_type, payload, occurred_at, thread_id FROM runtime_user_events WHERE user_id = ?1 AND seq > ?2 ORDER BY seq LIMIT ?3")?;
        let rows = stmt.query_map(params![owner, ue0, LEDGER_BATCH], |r| {
            Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get::<_, String>(3)?, r.get::<_, String>(4)?, r.get::<_, Option<String>>(5)?))
        })?;
        for row in rows {
            let (seq, id, ty, payload, at, thread) = row?;
            ue = ue.max(seq);
            let payload: Value = serde_json::from_str(&payload).unwrap_or(Value::Null);
            if backbone_name(&ty, &payload) == event {
                found.push((at.clone(), occurrence(&format!("allternit:ue:{id}"), event, &at, payload, thread.as_deref(), None)));
            }
        }
    }
    {
        let mut stmt = conn.prepare(
            "SELECT e.rowid, e.id, e.event_type, e.payload, e.occurred_at, e.thread_id, e.bot_id, COALESCE(t.incognito, 0)
             FROM bot_events e JOIN agents a ON a.id = e.bot_id LEFT JOIN bot_threads t ON t.id = e.thread_id
             WHERE a.user_id = ?1 AND e.rowid > ?2 ORDER BY e.rowid LIMIT ?3",
        )?;
        let rows = stmt.query_map(params![owner, be0, LEDGER_BATCH], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, String>(4)?,
                r.get::<_, Option<String>>(5)?,
                r.get::<_, String>(6)?,
                r.get::<_, i64>(7)? != 0,
            ))
        })?;
        for row in rows {
            let (rowid, id, ty, payload, at, thread, bot, incognito) = row?;
            be = be.max(rowid);
            if incognito {
                continue;
            }
            let payload: Value = serde_json::from_str(&payload).unwrap_or(Value::Null);
            if backbone_name(&ty, &payload) == event {
                found.push((at.clone(), occurrence(&format!("allternit:be:{id}"), event, &at, payload, thread.as_deref(), Some(&bot))));
            }
        }
    }
    let next = format_cursor(ue, be);
    found.sort_by(|a, b| a.0.cmp(&b.0));
    let events = found
        .into_iter()
        .map(|(_, mut e)| {
            e["cursor"] = json!(next);
            e
        })
        .collect();
    Ok((events, next))
}

fn occurrence(id: &str, event: &str, at: &str, mut data: Value, thread: Option<&str>, bot: Option<&str>) -> Value {
    if !data.is_object() {
        data = json!({ "value": data });
    }
    if let Some(t) = thread.filter(|t| !t.is_empty()) {
        data.as_object_mut().expect("object").entry("threadId").or_insert_with(|| json!(t));
    }
    if let Some(b) = bot {
        data.as_object_mut().expect("object").entry("botId").or_insert_with(|| json!(b));
    }
    json!({ "eventId": id, "name": event, "timestamp": at, "data": data })
}

/// Feeds active Allternit-source subscriptions: every 5 s, each one's new
/// ledger events go through [`client::ingest`], the same path a relayed
/// webhook delivery takes (ticket, rules, push). A subscription first seen
/// starts from now; its read position is stored on the subscription row
/// (`ledger_cursor`), so after a restart it resumes where it stopped. Runs
/// inside [`client::run`].
pub async fn pump(state: Arc<AppState>) {
    let mut cursors: HashMap<String, String> = HashMap::new();
    loop {
        tokio::time::sleep(Duration::from_secs(5)).await;
        let db = state.db.clone();
        let subs = tokio::task::spawn_blocking(move || -> rusqlite::Result<Vec<(String, String, String, Option<String>)>> {
            let c = db.connect()?;
            active_subscriptions(&c)
        })
        .await;
        let subs = match subs {
            Ok(Ok(s)) => s,
            Ok(Err(e)) => {
                warn!(error = %e, "allternit events: subscription read failed");
                continue;
            }
            Err(_) => continue,
        };
        cursors.retain(|id, _| subs.iter().any(|(s, _, _, _)| s == id));
        for (sid, owner, name, stored) in subs {
            // The live position first, else the one stored before a restart.
            let (db, o, n, cur) = (state.db.clone(), owner.clone(), name.clone(), cursors.get(&sid).cloned().or(stored.clone()));
            let read = tokio::task::spawn_blocking(move || db.connect().and_then(|c| events_after(&c, &o, &n, cur.as_deref()))).await;
            let Ok(Ok((events, next))) = read else { continue };
            cursors.insert(sid.clone(), next.clone());
            for event in events {
                let body = json!({ "subscriptionKey": sid, "event": event });
                if let Err(e) = client::ingest(&state, &owner, &body).await {
                    warn!(subscription = %sid, "allternit events: not delivered: {e}");
                }
            }
            // Stored after delivery, so a restart mid-batch repeats events (the
            // receipts drop duplicates) rather than losing them.
            if stored.as_deref() != Some(next.as_str()) {
                let (db, id, cur) = (state.db.clone(), sid.clone(), next);
                let _ = tokio::task::spawn_blocking(move || db.connect().and_then(|c| save_ledger_cursor(&c, &id, &cur))).await;
            }
        }
    }
}

/// Active Allternit-source subscriptions: `(id, user, event name, stored ledger cursor)`.
fn active_subscriptions(c: &Connection) -> rusqlite::Result<Vec<(String, String, String, Option<String>)>> {
    let mut stmt = c.prepare("SELECT id, user_id, name, ledger_cursor FROM mcp_event_subscriptions WHERE connector_id = ?1 AND status = 'active'")?;
    let rows = stmt.query_map(params![ALLTERNIT_SOURCE], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?.collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

/// Store how far a subscription has read the ledger (never a null cursor).
fn save_ledger_cursor(c: &Connection, subscription_id: &str, cursor: &str) -> rusqlite::Result<()> {
    c.execute("UPDATE mcp_event_subscriptions SET ledger_cursor = ?2 WHERE id = ?1", params![subscription_id, cursor]).map(|_| ())
}

// ---------------------------------------------------------------- routes

/// Merged into [`client::connector_events_router_with`] (served under
/// `/api/v1/mcp`). No existing route has these paths: the others under
/// `/events/` are `templates` and `webhooks`, under `/watches/:id/` are
/// `lines`, `resume` and `wake-limit`, and under `/connectors/:id/events/`
/// only `subscriptions/:sid…`.
pub fn router() -> Router<Arc<AppState>> {
    Router::new()
        .route("/events/overview", get(overview_h))
        .route("/watches/:id/history", get(history_h))
        .route("/connectors/:id/events/reauth", post(reauth_h))
}

fn err(status: StatusCode, code: &str, message: &str) -> Response {
    // The same body as the other MCP Events routes.
    (status, Json(json!({ "error": message, "code": code }))).into_response()
}

async fn blocking<T: Send + 'static>(state: &Arc<AppState>, f: impl FnOnce(&Connection) -> rusqlite::Result<T> + Send + 'static) -> Result<T, String> {
    let db = state.db.clone();
    tokio::task::spawn_blocking(move || db.connect().and_then(|c| f(&c))).await.map_err(|e| e.to_string())?.map_err(|e| e.to_string())
}

/// The stored parts of the overview: subscriptions (not ended), rules with
/// their subscription and connector, received events from the ledger (newest
/// first), webhooks.
fn stored_overview(c: &Connection, user: &str, org: Option<&str>) -> rusqlite::Result<(Vec<Value>, Vec<Value>, Vec<Value>, Vec<Value>)> {
    let subs = client::subscription_views(c, user)?;
    let mut stmt = c.prepare(
        "SELECT r.id, r.version, r.config, r.subscription_id, s.connector_id FROM mcp_event_rules r
         LEFT JOIN mcp_event_subscriptions s ON s.id = r.subscription_id
         WHERE r.user_id = ?1 ORDER BY r.created_at, r.id",
    )?;
    let rules = stmt
        .query_map(params![user], |r| {
            let config: String = r.get(2)?;
            Ok(json!({
                "id": r.get::<_, String>(0)?,
                "version": r.get::<_, i64>(1)?,
                "config": serde_json::from_str::<Value>(&config).unwrap_or(Value::Null),
                "subscriptionId": r.get::<_, Option<String>>(3)?,
                "connectorId": r.get::<_, Option<String>>(4)?,
            }))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut stmt = c.prepare(
        "SELECT e.payload, e.occurred_at FROM bot_events e JOIN agents a ON a.id = e.bot_id
         WHERE a.user_id = ?1 AND e.event_type = ?2 ORDER BY e.rowid DESC LIMIT ?3",
    )?;
    let recent = stmt
        .query_map(params![user, client::LEDGER_TYPE, RECENT_MAX as i64], |r| {
            let p: Value = serde_json::from_str(&r.get::<_, String>(0)?).unwrap_or(Value::Null);
            let at: String = r.get(1)?;
            let event = p["name"].as_str().map(String::from);
            let text = client::event_text(&p).unwrap_or_else(|| event.clone().unwrap_or_default());
            Ok(json!({
                "at": at,
                "connectorId": p["connectorId"],
                "event": event,
                "text": text,
                "watchId": null,
                "subscriptionId": p["subscriptionId"],
                "eventId": p["eventId"],
            }))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let webhooks = crate::mcp_event_templates::webhooks_for(c, user, org)?;
    Ok((subs, rules, recent, webhooks))
}

fn sort_key(at: &str) -> i64 {
    chrono::DateTime::parse_from_rfc3339(at)
        .map(|d| d.timestamp_micros())
        .or_else(|_| chrono::NaiveDateTime::parse_from_str(at, "%Y-%m-%d %H:%M:%S").map(|d| d.and_utc().timestamp_micros()))
        .unwrap_or(0)
}

/// Ledger events and watch lines, newest first, at most [`RECENT_MAX`]. An
/// event that reached the user twice (a watch's poll and the ledger) is one
/// entry: the first of the same connector and `eventId` stays, and the
/// ledger's (it knows the subscription) comes first in `a`. `eventId` is
/// dropped from what is returned.
pub fn merge_recent(mut a: Vec<Value>, b: Vec<Value>) -> Vec<Value> {
    a.extend(b);
    let mut seen = std::collections::HashSet::new();
    a.retain(|v| match v["eventId"].as_str().filter(|id| !id.is_empty()) {
        Some(id) => seen.insert((v["connectorId"].as_str().unwrap_or_default().to_string(), id.to_string())),
        None => true,
    });
    a.sort_by_key(|v| std::cmp::Reverse(sort_key(v["at"].as_str().unwrap_or_default())));
    a.truncate(RECENT_MAX);
    for v in &mut a {
        if let Some(o) = v.as_object_mut() {
            o.remove("eventId");
        }
    }
    a
}

async fn overview_h(State(state): State<Arc<AppState>>, Extension(user): Extension<AuthUser>) -> Response {
    let (uid, org) = (user.user_id.clone(), user.organization_id.clone());
    let stored = blocking(&state, move |c| stored_overview(c, &uid, org.as_deref())).await;
    let (subscriptions, rules, recent, webhooks) = match stored {
        Ok(s) => s,
        Err(e) => return err(StatusCode::INTERNAL_SERVER_ERROR, "store_error", &e),
    };
    let watches = client::watch_views(&state, &user.user_id, None).await;
    let recent = merge_recent(recent, client::recent_watch_lines(&user.user_id));
    Json(json!({ "subscriptions": subscriptions, "watches": watches, "rules": rules, "recent": recent, "webhooks": webhooks })).into_response()
}

fn ms_to_rfc3339(ms: i64) -> String {
    chrono::DateTime::from_timestamp_millis(ms).unwrap_or_default().to_rfc3339()
}

/// A stored watch's history: its woken turns, its creation and its latest
/// state change, newest first. `None` when the watch is not `user`'s.
pub fn history_for(c: &Connection, user: &str, watch_id: &str) -> rusqlite::Result<Option<Vec<Value>>> {
    let Some(row) = crate::mcp_watch_store::get(c, watch_id)?.filter(|r| r.user_id == user) else { return Ok(None) };
    let mut out: Vec<(i64, Value)> = Vec::new();
    let mut stmt = c.prepare("SELECT started_ms, lines, error FROM mcp_wake_turns WHERE watch_id = ?1 AND user_id = ?2 ORDER BY started_ms DESC LIMIT 100")?;
    let turns = stmt.query_map(params![watch_id, user], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?, r.get::<_, Option<String>>(2)?)))?;
    for t in turns {
        let (ms, lines, error) = t?;
        let at = ms_to_rfc3339(ms);
        let entry = match error {
            Some(e) => json!({ "at": at, "kind": "error", "text": e, "eventCount": lines }),
            None => json!({ "at": at, "kind": "wake", "eventCount": lines }),
        };
        out.push((ms * 1000, entry));
    }
    out.push((sort_key(&row.created_at), json!({ "at": row.created_at, "kind": "state", "state": "active", "stateReason": null, "text": "Started" })));
    if row.state != crate::mcp_watch_store::ACTIVE || row.state_reason.is_some() {
        out.push((sort_key(&row.updated_at), json!({ "at": row.updated_at, "kind": "state", "state": row.state, "stateReason": row.state_reason })));
    }
    out.sort_by_key(|(k, _)| std::cmp::Reverse(*k));
    Ok(Some(out.into_iter().map(|(_, v)| v).collect()))
}

async fn history_h(State(state): State<Arc<AppState>>, Extension(user): Extension<AuthUser>, Path(id): Path<String>) -> Response {
    let (uid, wid) = (user.user_id.clone(), id.clone());
    match blocking(&state, move |c| history_for(c, &uid, &wid)).await {
        Ok(Some(history)) => Json(json!({ "history": history })).into_response(),
        Ok(None) => err(StatusCode::NOT_FOUND, "watch_not_found", "watch not found"),
        Err(e) => err(StatusCode::INTERNAL_SERVER_ERROR, "store_error", &e),
    }
}

/// Retry the connector's subscriptions that need sign-in or failed. When the
/// connector's own sign-in expired, start a new one and return its page as
/// `authUrl` (a managed sign-in finishes without one).
async fn reauth_h(State(state): State<Arc<AppState>>, Extension(ctx): Extension<Ctx>, Extension(user): Extension<AuthUser>, Path(id): Path<String>) -> Response {
    if id == ALLTERNIT_SOURCE {
        return Json(json!({ "ok": true, "subscriptions": [] })).into_response();
    }
    let connector = match crate::mcp_apps::load_connector(&state, &user.user_id, &id, ctx.allow_private).await {
        Ok(Some(c)) => c,
        Ok(None) => return err(StatusCode::NOT_FOUND, "connector_not_found", "connector not found"),
        Err(_) => return err(StatusCode::NOT_FOUND, "connector_not_found", "connector not found"),
    };
    let mut auth_url = None;
    if connector.auth_failed() {
        match crate::mcp_directory_routes::start_oauth(&state, &user.user_id, &id, false).await {
            Ok(crate::mcp_directory_routes::OAuthStart::Authorize(url)) => auth_url = Some(url),
            Ok(crate::mcp_directory_routes::OAuthStart::Done(_)) => {}
            Err(_) => return err(StatusCode::BAD_GATEWAY, "reauth_failed", "couldn't start the app's sign-in; try again"),
        }
    }
    let subscriptions = client::retry_connector(&state, &ctx, &user.user_id, &id).await;
    let mut body = json!({ "ok": true, "subscriptions": subscriptions });
    if let Some(url) = auth_url {
        body["authUrl"] = json!(url);
    }
    Json(body).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn db() -> crate::db::DbHandle {
        crate::db::DbHandle::new_memory().unwrap()
    }

    #[test]
    fn the_ledger_source_offers_only_the_watched_event_from_the_cursor_on() {
        let db = db();
        let c = db.connect().unwrap();
        // Before the watch starts: never replayed.
        crate::runtime_events::record_user_event(&c, "u1", "intention.due", None, &json!({ "intentionId": "old" }), Some("intention.due:old")).unwrap();
        let (none, cursor) = events_after(&c, "u1", "intention.due", None).unwrap();
        assert!(none.is_empty(), "no cursor = from now");
        crate::runtime_events::record_user_event(&c, "u1", "intention.due", None, &json!({ "intentionId": "i1" }), Some("intention.due:i1")).unwrap();
        crate::runtime_events::record_user_event(&c, "u1", "task.updated", None, &json!({ "taskId": "t1" }), Some("task.updated:t1")).unwrap();
        crate::runtime_events::record_user_event(&c, "u2", "intention.due", None, &json!({ "intentionId": "other" }), Some("intention.due:other")).unwrap();
        let (events, next) = events_after(&c, "u1", "intention.due", Some(&cursor)).unwrap();
        assert_eq!(events.len(), 1, "{events:?}");
        assert_eq!(events[0]["name"], "intention.due");
        assert_eq!(events[0]["data"]["intentionId"], "i1");
        assert_eq!(events[0]["cursor"], json!(next));
        assert!(events[0]["eventId"].as_str().unwrap().starts_with("allternit:ue:"));
        let (again, _) = events_after(&c, "u1", "intention.due", Some(&next)).unwrap();
        assert!(again.is_empty(), "the cursor moves past what was read");
    }

    #[test]
    fn history_lists_wakes_and_state_newest_first_and_hides_other_users_watches() {
        let db = db();
        let c = db.connect().unwrap();
        let mut row = crate::mcp_watch_store::WatchRow::new("w1", "u1", "conn", "ev", &json!({}), "s", Some("bot"), "poll", None, chrono::Utc::now() + chrono::Duration::hours(2));
        row.created_at = "2026-12-04T10:00:00.000000Z".into();
        row.updated_at = row.created_at.clone();
        crate::mcp_watch_store::insert(&c, &row).unwrap();
        let wake_ms = chrono::DateTime::parse_from_rfc3339("2026-12-04T11:00:00Z").unwrap().timestamp_millis();
        c.execute("INSERT INTO mcp_wake_turns (id, user_id, watch_id, session_id, lines, started_ms, started_at) VALUES ('t1', 'u1', 'w1', 's', 3, ?1, '2026-12-04 11:00:00')", params![wake_ms]).unwrap();
        c.execute("INSERT INTO mcp_wake_turns (id, user_id, watch_id, session_id, lines, started_ms, started_at, error) VALUES ('t2', 'u1', 'w1', 's', 1, ?1, '2026-12-04 12:00:00', 'Chat is closed')", params![wake_ms + 3_600_000]).unwrap();
        crate::mcp_watch_store::set_state(&c, "w1", crate::mcp_watch_store::PAUSED, Some("budget")).unwrap();

        let h = history_for(&c, "u1", "w1").unwrap().unwrap();
        let kinds: Vec<&str> = h.iter().map(|e| e["kind"].as_str().unwrap()).collect();
        assert_eq!(kinds, vec!["state", "error", "wake", "state"], "{h:?}");
        assert_eq!((h[0]["state"].as_str(), h[0]["stateReason"].as_str()), (Some("paused"), Some("budget")));
        assert_eq!(h[1]["text"], "Chat is closed");
        assert_eq!(h[2]["eventCount"], 3);
        assert!(history_for(&c, "u2", "w1").unwrap().is_none(), "another user's watch is not found");
    }

    #[test]
    fn recent_is_newest_first_and_capped() {
        let ledger: Vec<Value> = (0..40).map(|i| json!({ "at": format!("2026-12-04T10:{i:02}:00Z"), "text": format!("l{i}") })).collect();
        let lines: Vec<Value> = (0..30).map(|i| json!({ "at": format!("2026-12-04T11:{i:02}:00+00:00"), "text": format!("w{i}"), "watchId": "w" })).collect();
        let r = merge_recent(ledger, lines);
        assert_eq!(r.len(), RECENT_MAX);
        assert_eq!(r[0]["text"], "w29");
        assert_eq!(r[30]["text"], "l39");
    }

    #[test]
    fn an_event_seen_by_poll_and_in_the_ledger_is_one_recent_entry() {
        let ledger = vec![json!({ "at": "2026-12-04T10:00:00Z", "connectorId": "c1", "event": "mail", "text": "hi", "watchId": null, "subscriptionId": "s1", "eventId": "e1" })];
        let lines = vec![
            json!({ "at": "2026-12-04T10:00:01+00:00", "connectorId": "c1", "event": "mail", "text": "hi", "watchId": "w1", "subscriptionId": null, "eventId": "e1" }),
            json!({ "at": "2026-12-04T10:00:02+00:00", "connectorId": "c1", "event": "mail", "text": "again", "watchId": "w1", "subscriptionId": null, "eventId": "e2" }),
            json!({ "at": "2026-12-04T10:00:03+00:00", "connectorId": "c2", "event": "mail", "text": "same id, other app", "watchId": "w2", "subscriptionId": null, "eventId": "e1" }),
        ];
        let r = merge_recent(ledger, lines);
        let texts: Vec<&str> = r.iter().map(|v| v["text"].as_str().unwrap()).collect();
        assert_eq!(texts, vec!["same id, other app", "again", "hi"], "e1 on c1 appears once");
        let kept = r.iter().find(|v| v["text"] == "hi").unwrap();
        assert_eq!(kept["subscriptionId"], "s1", "the ledger's entry is the one kept");
        assert!(r.iter().all(|v| v.get("eventId").is_none()), "eventId is not part of the shape");
    }

    #[test]
    fn an_allternit_subscription_resumes_from_its_stored_ledger_position() {
        let db = db();
        let c = db.connect().unwrap();
        c.execute(
            "INSERT INTO mcp_event_subscriptions (id, user_id, connector_id, name, bot_id, secret, status) VALUES ('sub1', 'u1', ?1, 'intention.due', 'bot', 'x', 'active')",
            params![ALLTERNIT_SOURCE],
        )
        .unwrap();
        // First round: starts from now, stores where it got to.
        let subs = active_subscriptions(&c).unwrap();
        assert_eq!(subs[0].3, None);
        let (none, cursor) = events_after(&c, "u1", "intention.due", subs[0].3.as_deref()).unwrap();
        assert!(none.is_empty());
        save_ledger_cursor(&c, "sub1", &cursor).unwrap();
        // The service is down; an event lands in the ledger.
        crate::runtime_events::record_user_event(&c, "u1", "intention.due", None, &json!({ "intentionId": "while-down" }), Some("intention.due:while-down")).unwrap();
        // After the restart the in-memory cursors are empty: the stored one is used.
        let subs = active_subscriptions(&c).unwrap();
        assert_eq!(subs[0].3.as_deref(), Some(cursor.as_str()));
        let (events, next) = events_after(&c, "u1", "intention.due", subs[0].3.as_deref()).unwrap();
        assert_eq!(events.len(), 1, "the event from the downtime is delivered, not skipped");
        assert_eq!(events[0]["data"]["intentionId"], "while-down");
        save_ledger_cursor(&c, "sub1", &next).unwrap();
        let (again, _) = events_after(&c, "u1", "intention.due", active_subscriptions(&c).unwrap()[0].3.as_deref()).unwrap();
        assert!(again.is_empty(), "and only once");
    }
}
