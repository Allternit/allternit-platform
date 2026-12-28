//! Runtime presence (contract C6): a 60 s heartbeat to the cloud
//! (`POST /api/v1/runtime-presence/heartbeat`, relay-signed like
//! `runtime_events`) carrying the routines due in the next 24 h, so the cloud
//! (which is awake when this computer is not) can tell the owner when a
//! scheduled run is missed because this computer is asleep. It also carries the
//! live agent sessions on this computer (`sessions`, contract C6/C7), the
//! Files drive's storage discovery (`filesStorage`, Files SPEC section 15),
//! the Computers console `hostSample` (the `/v1/host/snapshot` body), and what this
//! runtime can do (`features`) with the later states of delivered messages
//! (`messageReceipts`, contracts/agent-rooms).

use std::sync::Arc;
use std::time::Duration;

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Extension, Json, Router};
use chrono::{DateTime, NaiveDateTime, Utc};
use serde_json::{json, Value};

use crate::auth::AuthUser;
use crate::room_delivery::{self, Receipts};
use crate::runtime_events::EventSink;
use crate::AppState;

pub const HEARTBEAT_PATH: &str = "/api/v1/runtime-presence/heartbeat";
/// The heartbeat field cloud-api stores as this runtime's metrics sample
/// (`computer_metrics::SAMPLE_FIELD`).
pub const HOST_SAMPLE_KEY: &str = "hostSample";
const EVERY: Duration = Duration::from_secs(60);
const HORIZON_HOURS: i64 = 24;
const MAX_DUE: usize = 50;
const MAX_SESSIONS: usize = 100;

/// `routines.next_run_at` is free text: RFC 3339 or SQLite `YYYY-MM-DD HH:MM:SS` (UTC).
fn parse_at(s: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(s)
        .map(|t| t.with_timezone(&Utc))
        .ok()
        .or_else(|| NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M:%S").ok().map(|n| n.and_utc()))
}

/// The heartbeat body (`{runtimeId, nextDue: [{routineId, title, at}]}`):
/// the owner's active routines due within 24 h, soonest first. `runtimeId`
/// is filled by the caller (the cloud takes it from the signed header).
pub fn heartbeat_payload(conn: &rusqlite::Connection, owner: &str) -> Value {
    heartbeat_payload_at(conn, owner, Utc::now())
}

pub fn heartbeat_payload_at(conn: &rusqlite::Connection, owner: &str, now: DateTime<Utc>) -> Value {
    let horizon = now + chrono::Duration::hours(HORIZON_HOURS);
    let mut due: Vec<(DateTime<Utc>, String, String)> = Vec::new();
    if let Ok(mut st) = conn.prepare(
        "SELECT id, name, next_run_at FROM routines WHERE user_id = ?1 AND status = 'active' AND next_run_at IS NOT NULL",
    ) {
        if let Ok(rows) = st.query_map([owner], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?))) {
            for (id, title, at) in rows.flatten() {
                // Overdue routines are included: that is the missed run the cloud watches for.
                if let Some(t) = parse_at(&at).filter(|t| *t <= horizon) {
                    due.push((t, id, title));
                }
            }
        }
    }
    due.sort_by_key(|d| d.0);
    due.truncate(MAX_DUE);
    json!({
        "features": room_delivery::FEATURES,
        "failovers": bot_failovers(conn, owner),
        // Filled in by the async beat (`live_sessions`); the table-only payload carries none.
        "sessions": [],
        "nextDue": due.into_iter().map(|(t, id, title)| json!({ "routineId": id, "title": title, "at": t.to_rfc3339() })).collect::<Vec<_>>(),
    })
}

/// The live sessions (C6) for the heartbeat: the Factory engine knows the panes, so ask it; if it is down,
/// fall back to what the session files alone show. Never fails the heartbeat.
pub async fn live_sessions(runtime_id: &str) -> Value {
    let person = allternit_factory_engine::agents::live_sessions::default_person();
    let url = format!("{}/api/factory/sessions?person={}", crate::factory_proxy::engine_url(), urlencoding::encode(&person));
    let fetched = async {
        let res = crate::net_client::client().get(url).timeout(Duration::from_secs(3)).send().await.ok()?;
        res.status().is_success().then_some(())?;
        res.json::<Vec<Value>>().await.ok()
    }
    .await;
    let mut list = match fetched {
        Some(l) => l,
        None => discover_here(person).await.unwrap_or_default(),
    };
    for s in &mut list {
        s["machine"] = json!(runtime_id);
        // The holder's own flags stay on this computer: they can name files, profiles or keys.
        if let Some(o) = s.as_object_mut() {
            o.remove("carriedFlags");
            o.remove("moveCommand");
            o.remove("copyCommand");
            o.remove("newCommand");
        }
    }
    list.truncate(MAX_SESSIONS);
    Value::Array(list)
}

/// The live sessions this process can see itself (session files, the process table, hooks), without
/// the Factory engine. Pane-only entries need the engine; pane-held processes still show as held by
/// `Allternit` from their parent process.
async fn discover_here(person: String) -> Result<Vec<Value>, tokio::task::JoinError> {
    tokio::task::spawn_blocking(move || {
        allternit_factory_engine::agents::live_sessions::discover(&person, None).into_iter().filter_map(|s| serde_json::to_value(s).ok()).collect()
    })
    .await
}

/// One `{botId, failoverRuntimeId}` per always-on bot that has a failover computer.
fn bot_failovers(conn: &rusqlite::Connection, owner: &str) -> Vec<Value> {
    let Ok(mut st) = conn.prepare(
        "SELECT id, json_extract(config, '$.availability.failoverRuntimeId') FROM agents
         WHERE user_id = ?1 AND json_valid(config) AND json_extract(config, '$.availability.alwaysOn') IN (1, 'true')
           AND COALESCE(json_extract(config, '$.availability.failoverRuntimeId'), '') <> ''
         ORDER BY created_at",
    ) else { return Vec::new() };
    let rows: Vec<(String, String)> = st
        .query_map([owner], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
        .map(|rows| rows.flatten().collect())
        .unwrap_or_default();
    rows.into_iter()
        .map(|(bot, to)| json!({ "botId": bot, "failoverRuntimeId": to, "accounts": default_accounts(conn, owner, &bot) }))
        .collect()
}

/// The channel connections whose default bot is `bot`: their public addresses
/// (cloud routes, labelled with the account id) follow this bot when it fails over.
fn default_accounts(conn: &rusqlite::Connection, owner: &str, bot: &str) -> Vec<String> {
    conn.prepare("SELECT account_id FROM channel_account_bots WHERE owner = ?1 AND bot_id = ?2 AND is_default = 1 ORDER BY account_id LIMIT 32")
        .and_then(|mut st| st.query_map(rusqlite::params![owner, bot], |r| r.get::<_, String>(0)).map(|rows| rows.flatten().collect()))
        .unwrap_or_default()
}

/// Write the failovers the cloud reports (it carried this computer's messages
/// while it was offline) to each always-on bot: a `bot_failovers` row and a
/// `bot.failover` event on its standing threads. Idempotent per failover id.
pub fn record_failovers(db: &crate::db::DbHandle, owner: &str, reply: &Value) -> usize {
    let Ok(conn) = db.connect() else { return 0 };
    let mut n = 0;
    for f in reply["failovers"].as_array().into_iter().flatten() {
        let (Some(fid), Some(from), Some(to), Some(start)) = (f["id"].as_str(), f["from"].as_str(), f["to"].as_str(), f["startedAt"].as_str()) else { continue };
        let reason = f["reason"].as_str().unwrap_or("home runtime offline");
        let end = f["endedAt"].as_str();
        // A per-bot failover names its bot; an older cloud's does not (every always-on bot on that computer).
        let only_bot = f["botId"].as_str();
        let bots: Vec<String> = conn
            .prepare(
                "SELECT id FROM agents WHERE user_id = ?1 AND json_valid(config)
                   AND json_extract(config, '$.availability.alwaysOn') IN (1, 'true')
                   AND json_extract(config, '$.availability.failoverRuntimeId') = ?2
                   AND (?3 IS NULL OR id = ?3)",
            )
            .and_then(|mut st| st.query_map(rusqlite::params![owner, to, only_bot], |r| r.get(0)).map(|rows| rows.flatten().collect()))
            .unwrap_or_default();
        for bot in bots {
            let row_id = format!("{fid}:{bot}");
            let inserted = conn
                .execute(
                    "INSERT OR IGNORE INTO bot_failovers (id, bot_id, from_runtime, to_runtime, started_at, ended_at, reason) VALUES (?1,?2,?3,?4,?5,?6,?7)",
                    rusqlite::params![row_id, bot, from, to, start, end, reason],
                )
                .unwrap_or(0);
            if inserted == 0 {
                continue;
            }
            n += 1;
            let threads: Vec<String> = conn
                .prepare("SELECT id FROM bot_threads WHERE bot_id = ?1 AND kind = 'standing'")
                .and_then(|mut st| st.query_map([&bot], |r| r.get(0)).map(|rows| rows.flatten().collect()))
                .unwrap_or_default();
            for t in threads {
                let payload = json!({ "from": from, "to": to, "startedAt": start, "endedAt": end, "reason": reason });
                // The thread event rides the bot ledger, like every other thread event.
                let _ = crate::bot_event_routes::append_event(
                    db,
                    &bot,
                    &crate::bot_event_routes::AppendEventBody {
                        event_type: "bot.failover".into(),
                        actor: crate::bot_event_routes::ActorBody { r#type: "system".into(), id: "presence".into() },
                        payload,
                        occurred_at: None,
                        session_id: None,
                        goal_id: None,
                        wih_id: None,
                        task_id: None,
                        run_id: None,
                        idempotency_key: Some(format!("failover:{fid}:{t}")),
                    },
                    &Utc::now().to_rfc3339(),
                )
                .map(|_| {
                    let _ = conn.execute(
                        "UPDATE bot_events SET thread_id = ?1 WHERE bot_id = ?2 AND idempotency_key = ?3",
                        rusqlite::params![t, bot, format!("failover:{fid}:{t}")],
                    );
                });
            }
        }
    }
    n
}

/// `GET /live-sessions` (under `/api/v1`): this computer's live agent sessions, proxied from the
/// Factory engine (`GET /api/factory/sessions`), which also knows the panes. The address prefix is
/// the caller's username (email local-part). Engine down or failing → the same discovery run here
/// as a library (session files and the process table, so every holder still shows); only if that
/// fails too → 502 with the usual transport error, never an empty list.
async fn live_sessions_route(Extension(user): Extension<AuthUser>) -> Response {
    let person = user
        .email
        .as_deref()
        .and_then(|e| e.split('@').next())
        .filter(|p| !p.is_empty())
        .map(str::to_string)
        .unwrap_or_else(allternit_factory_engine::agents::live_sessions::default_person);
    let url = format!("{}/api/factory/sessions?person={}", crate::factory_proxy::engine_url(), urlencoding::encode(&person));
    let engine_err = match crate::net_client::client().get(url).timeout(Duration::from_secs(10)).send().await {
        Ok(r) if r.status().is_success() => match r.json::<Value>().await {
            Ok(Value::Array(mut v)) => {
                // Move jobs run in this process, not the engine's.
                allternit_factory_engine::agents::adopt::annotate_json(&mut v);
                return Json(Value::Array(v)).into_response();
            }
            Ok(_) => "the Factory engine's reply was not a session list".to_string(),
            Err(e) => format!("the Factory engine's reply was not JSON: {e}"),
        },
        Ok(r) => format!("the Factory engine answered {}", r.status()),
        Err(e) => format!("the Factory engine is not reachable: {e}"),
    };
    tracing::debug!("live sessions: {engine_err}; discovering here");
    match discover_here(person).await {
        Ok(mut list) => {
            allternit_factory_engine::agents::adopt::annotate_json(&mut list);
            Json(Value::Array(list)).into_response()
        }
        Err(e) => (
            StatusCode::BAD_GATEWAY,
            Json(json!({ "error": { "code": "transport", "fact": format!("{engine_err}, and session discovery here failed: {e}"), "action": "Start the Factory engine (allternit-factory serve; Allternit Desktop starts it) and retry." } })),
        )
            .into_response(),
    }
}

/// `POST /live-sessions/adopt` (under `/api/v1`): move a session into an Allternit terminal, open a
/// copy of it, or a new session in its folder (`allternit_factory_engine::agents::adopt`). Runs the
/// job here as a library, so it works with the Factory engine's HTTP down. Move → 202
/// `{jobId, state}` (the job runs on; it shows on `LiveSession.move`); copy and new → 200
/// `{terminalId}`; cancel → 200 `{jobId, state, code}`. Errors → `{error: <code>, message}`.
async fn adopt_route(
    State(state): State<Arc<AppState>>,
    peer: Option<axum::extract::ConnectInfo<std::net::SocketAddr>>,
    headers: axum::http::HeaderMap,
    body: axum::body::Bytes,
) -> Response {
    use allternit_factory_engine::agents::adopt::{self, Adopted, CreateFuture, CreateSpec, Creator};
    // Start anywhere safety switch (D6): with it off, another device may not open a new session
    // or a copy here (move and cancel act on a session that is already running).
    if adopt_opens_session(&body) {
        if let Some(refused) = crate::session_start_routes::refuse_if_off(&headers, peer.map(|c| c.0)) {
            return refused;
        }
    }
    // Parsed here (not with the Json extractor) so a missing content-type or bad body is the same JSON error.
    let req: adopt::AdoptRequest = match serde_json::from_slice(&body) {
        Ok(r) => r,
        Err(e) => return adopt_error(400, "bad_request", &format!("Expected {{sessionId, harness, mode: move|copy|new|cancel, cols, rows}}: {e}")),
    };
    let store = state.terminal_sessions.clone();
    let create: Creator = Arc::new(move |spec: CreateSpec| -> CreateFuture {
        let store = store.clone();
        Box::pin(async move {
            let request = crate::terminal_routes::agent_request(&spec.argv, &spec.cwd, &spec.title, spec.cols, spec.rows);
            crate::terminal_routes::create_with(&store, request, Some(spec.argv)).await.map_err(|(status, Json(body))| format!("terminal create answered {status}: {}", body.message))
        })
    });
    match adopt::adopt(req, create).await {
        Ok(Adopted::Job(j)) => (StatusCode::ACCEPTED, Json(json!({ "jobId": j.job_id, "state": j.state }))).into_response(),
        Ok(Adopted::Terminal(id)) => Json(json!({ "terminalId": id })).into_response(),
        Ok(Adopted::Cancelled(j)) => Json(json!({ "jobId": j.job_id, "state": j.state, "code": j.code })).into_response(),
        Err(e) => adopt_error(e.status, e.code, &e.message),
    }
}

/// `GET /live-sessions/adopt/:jobId`: a Move job's state (kept 10 min after it ends), for a client
/// whose session left the list (a failed start).
async fn adopt_job_route(Path(job_id): Path<String>) -> Response {
    match allternit_factory_engine::agents::adopt::job(&job_id) {
        Some(j) => Json(j).into_response(),
        None => adopt_error(404, "no_job", "No Move job with that id (jobs are kept 10 minutes after they end)."),
    }
}

/// Adopt `new` or `copy`: starts a session process (the switch guards these).
fn adopt_opens_session(body: &[u8]) -> bool {
    serde_json::from_slice::<Value>(body).is_ok_and(|v| matches!(v["mode"].as_str(), Some("new" | "copy")))
}

fn adopt_error(status: u16, code: &str, message: &str) -> Response {
    let status = StatusCode::from_u16(status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    (status, Json(json!({ "error": code, "message": message }))).into_response()
}

/// The heartbeat goes out, not in; the routes are the local session list and adopt.
pub fn router() -> Router<Arc<AppState>> {
    Router::new()
        .route("/live-sessions", get(live_sessions_route))
        .route("/live-sessions/adopt", post(adopt_route))
        .route("/live-sessions/adopt/:job_id", get(adopt_job_route))
        .merge(crate::session_start_routes::router())
}

/// The table-only payload plus the message receipts the cloud has not confirmed.
async fn payload_with_receipts(state: &AppState, owner: &str) -> Result<(Value, Receipts), String> {
    let (db, owner) = (state.db.clone(), owner.to_string());
    tokio::task::spawn_blocking(move || {
        let conn = db.connect().map_err(|e| e.to_string())?;
        let mut body = heartbeat_payload(&conn, &owner);
        let receipts = room_delivery::pending_receipts(&conn, &owner);
        body["messageReceipts"] = json!(receipts.wire);
        Ok((body, receipts))
    })
    .await
    .map_err(|e| e.to_string())?
}

/// The cloud took the heartbeat: don't send its receipts again.
async fn confirm_receipts(state: &AppState, owner: &str, receipts: Receipts) {
    let (db, owner) = (state.db.clone(), owner.to_string());
    let _ = tokio::task::spawn_blocking(move || db.connect().map(|c| room_delivery::mark_reported(&c, &owner, &receipts))).await;
}

/// Send one heartbeat. `Ok(false)` = not paired (nothing to do).
pub async fn beat_once(state: &AppState, sink: &dyn EventSink, cloud: &str) -> Result<bool, String> {
    let secret = crate::relay_auth::process_secret();
    let (Some(token), Some(owner), Some(runtime_id)) = (secret.device_token(), secret.paired_owner(), secret.runtime_id()) else {
        return Ok(false);
    };
    let (mut body, receipts) = payload_with_receipts(state, &owner).await?;
    body["sessions"] = live_sessions(&runtime_id).await;
    crate::session_blocked_push::notify_transitions(state, &owner, &body["sessions"]).await;
    body["runtimeId"] = json!(runtime_id);
    // Files drive (SPEC section 15): storage discovery, kept by the cloud while this computer sleeps.
    if let Some(storage) = crate::files_v2::heartbeat_report().await {
        body[crate::files_v2::HEARTBEAT_KEY] = storage;
    }
    // Computers console (D4): this computer's HostSnapshot, sampled off the async runtime.
    if let Some(sample) = crate::host_routes::host_api().host_sample().await {
        body[HOST_SAMPLE_KEY] = sample;
    }
    let bytes = serde_json::to_vec(&body).map_err(|e| e.to_string())?;
    let headers = sign(&token, &owner, &runtime_id, &bytes);
    match sink.post(&format!("{cloud}{HEARTBEAT_PATH}"), headers, bytes).await {
        Ok(s) if (200..300).contains(&s) => {
            confirm_receipts(state, &owner, receipts).await;
            Ok(true)
        }
        Ok(s) => Err(format!("the cloud answered {s}")),
        Err(e) => Err(e),
    }
}

fn sign(token: &str, owner: &str, runtime_id: &str, body: &[u8]) -> Vec<(String, String)> {
    // Same relay scheme as the events forwarder, different path.
    let mut h: Vec<(String, String)> = crate::relay_auth::signed_headers(token, owner, "POST", HEARTBEAT_PATH, body)
        .into_iter()
        .map(|(k, v)| (k.to_string(), v))
        .collect();
    h.push((crate::relay_auth::RUNTIME_ID_HEADER.into(), runtime_id.to_string()));
    h
}

/// [`beat_once`] over HTTP that also reads the cloud's reply: the failovers
/// that carried this computer's messages while it was offline are written to
/// the always-on bots ([`record_failovers`]).
async fn beat_and_reconcile(state: &AppState, cloud: &str) -> Result<bool, String> {
    let secret = crate::relay_auth::process_secret();
    let (Some(token), Some(owner), Some(runtime_id)) = (secret.device_token(), secret.paired_owner(), secret.runtime_id()) else {
        return Ok(false);
    };
    let (mut body, receipts) = payload_with_receipts(state, &owner).await?;
    body["sessions"] = live_sessions(&runtime_id).await;
    crate::session_blocked_push::notify_transitions(state, &owner, &body["sessions"]).await;
    body["runtimeId"] = json!(runtime_id);
    // Files drive (SPEC section 15): storage discovery, kept by the cloud while this computer sleeps.
    if let Some(storage) = crate::files_v2::heartbeat_report().await {
        body[crate::files_v2::HEARTBEAT_KEY] = storage;
    }
    // Computers console (D4): this computer's HostSnapshot, sampled off the async runtime.
    if let Some(sample) = crate::host_routes::host_api().host_sample().await {
        // Control (D8): keep this machine's LAN facts on its own row for Wake-on-LAN.
        let (db, lan_sample) = (state.db.clone(), sample.clone());
        let _ = tokio::task::spawn_blocking(move || db.connect().map(|c| crate::computer_routes::store_this_device_lan(&c, &lan_sample))).await;
        body[HOST_SAMPLE_KEY] = sample;
    }
    let bytes = serde_json::to_vec(&body).map_err(|e| e.to_string())?;
    let mut req = crate::net_client::client().post(format!("{cloud}{HEARTBEAT_PATH}")).timeout(Duration::from_secs(20)).header("content-type", "application/json");
    for (k, v) in sign(&token, &owner, &runtime_id, &bytes) {
        req = req.header(k, v);
    }
    let res = req.body(bytes).send().await.map_err(|e| e.to_string())?;
    if !res.status().is_success() {
        return Err(format!("the cloud answered {}", res.status()));
    }
    confirm_receipts(state, &owner, receipts).await;
    if let Ok(reply) = res.json::<Value>().await {
        // Control (D8): the cloud says which public IP this heartbeat came
        // from; the next host sample carries it as `lan.publicIp`.
        if let Some(ip) = reply["publicIp"].as_str() {
            host_probe::lan::set_public_ip(Some(ip));
        }
        if reply["failovers"].as_array().is_some_and(|a| !a.is_empty()) {
            let db = state.db.clone();
            let _ = tokio::task::spawn_blocking(move || record_failovers(&db, &owner, &reply)).await;
        }
    }
    Ok(true)
}

/// The heartbeat loop (inert until the runtime is paired). Every tick also
/// marks this machine's own this-device computer rows as seen, paired or not:
/// "Re-run on my Mac" offers only Macs seen in the last two minutes
/// (`computer_block::rerun_targets`).
pub fn spawn(state: Arc<AppState>) {
    // Start anywhere (D7): the folder snapshot to cloud-api, on its own 10 min cadence.
    crate::session_start_routes::spawn_snapshot(state.clone());
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(EVERY).await;
            let db = state.db.clone();
            let _ = tokio::task::spawn_blocking(move || db.connect().map(|c| crate::computer_block::mark_this_device_seen(&c))).await;
            if let Err(e) = beat_and_reconcile(&state, &crate::phone_sync::cloud_base()).await {
                tracing::debug!("runtime presence heartbeat: {e}");
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn payload_lists_routines_due_within_24h_soonest_first() {
        let c = rusqlite::Connection::open_in_memory().unwrap();
        c.execute_batch(
            "CREATE TABLE routines (id TEXT, user_id TEXT, name TEXT, status TEXT, next_run_at TEXT);
             INSERT INTO routines VALUES ('late','u','Late','active','2026-10-17 20:00:00');
             INSERT INTO routines VALUES ('soon','u','Morning briefing','active','2026-10-16T08:00:00Z');
             INSERT INTO routines VALUES ('far','u','Far','active','2026-10-20 08:00:00');
             INSERT INTO routines VALUES ('off','u','Paused','paused','2026-10-16 09:00:00');
             INSERT INTO routines VALUES ('theirs','v','Theirs','active','2026-10-16 09:00:00');",
        )
        .unwrap();
        let now = DateTime::parse_from_rfc3339("2026-10-16T07:00:00Z").unwrap().with_timezone(&Utc);
        let v = heartbeat_payload_at(&c, "u", now);
        let ids: Vec<&str> = v["nextDue"].as_array().unwrap().iter().map(|d| d["routineId"].as_str().unwrap()).collect();
        assert_eq!(ids, ["soon"]);
        assert_eq!(v["nextDue"][0]["title"], "Morning briefing");
    }

    #[test]
    fn payload_lists_one_failover_per_always_on_bot_with_its_default_channels() {
        let c = rusqlite::Connection::open_in_memory().unwrap();
        c.execute_batch(
            r#"CREATE TABLE routines (id TEXT, user_id TEXT, name TEXT, status TEXT, next_run_at TEXT);
             CREATE TABLE agents (id TEXT, user_id TEXT, config TEXT, created_at TEXT);
             CREATE TABLE channel_account_bots (account_id TEXT, bot_id TEXT, owner TEXT, is_default INTEGER);
             INSERT INTO agents VALUES ('b1','u','{"availability":{"alwaysOn":true,"failoverRuntimeId":"cloud1"}}','1');
             INSERT INTO agents VALUES ('b2','u','{"availability":{"alwaysOn":true,"failoverRuntimeId":"cloud2"}}','2');
             INSERT INTO agents VALUES ('b3','u','{"availability":{"alwaysOn":false,"failoverRuntimeId":"cloud1"}}','3');
             INSERT INTO agents VALUES ('b4','v','{"availability":{"alwaysOn":true,"failoverRuntimeId":"cloud9"}}','4');
             INSERT INTO channel_account_bots VALUES ('tg-1','b1','u',1);
             INSERT INTO channel_account_bots VALUES ('tg-2','b1','u',0);
             INSERT INTO channel_account_bots VALUES ('wa-1','b2','u',1);"#,
        )
        .unwrap();
        let v = heartbeat_payload_at(&c, "u", Utc::now());
        assert_eq!(
            v["failovers"],
            json!([
                { "botId": "b1", "failoverRuntimeId": "cloud1", "accounts": ["tg-1"] },
                { "botId": "b2", "failoverRuntimeId": "cloud2", "accounts": ["wa-1"] }
            ])
        );
    }
}
