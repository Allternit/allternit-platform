//! Team roster (agent-network phase 2, WP13).
//!
//! * Runtimes report live CLI sessions (`LiveSession`, contract C6) in the
//!   presence heartbeat; [`store_sessions`] keeps them in `team_sessions`
//!   (pruned after 24 h by the presence sweeper).
//! * `GET /api/v1/team/roster`: people → machines → sessions/bots of the
//!   caller's Clerk org (just the caller's own machines with no org).
//! * `POST /api/v1/team/send {to, message, replyTo?, idempotencyKey?,
//!   fromAddress?, fromRuntimeId?, toRuntimeId?}`: resolves the address to the owner's
//!   runtime and relays it signed to allternit-api. A message to a computer
//!   that is off is kept ([`crate::services::kept_messages`]). Returns C1
//!   `{hopId, state, tier, note}` plus `kept`, `messageId`, `expiresAt`,
//!   `stage` and `code` (contracts/agent-rooms).
//! * `GET /api/v1/team/messages?state=`: the caller's own sent messages.
//! * `DELETE /api/v1/team/messages/:id`: cancel one that has not left yet.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use axum::{
    extract::{Path, Query, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{delete, get, post},
    Json, Router,
};
use chrono::{DateTime, Utc};
use serde::Deserialize;
use serde_json::{json, Value};
use sqlx::PgPool;

use crate::services::kept_messages::{self, CloudEdge, NewMessage};
use crate::{ApiError, ApiState};

const MAX_SESSIONS: usize = 100;
const PRUNE_HOURS: i32 = 24;
const ONLINE_WITHIN_SECS: i64 = 180;

pub fn routes() -> Router<Arc<ApiState>> {
    Router::new()
        .route("/api/v1/team/roster", get(roster))
        .route("/api/v1/team/send", post(send))
        .route("/api/v1/team/messages", get(messages))
        .route("/api/v1/team/messages/:id", delete(cancel))
}

/// Keep only well-formed sessions: an address and a harness, `doing` ≤ 120 chars.
pub fn clean_sessions(parsed: &Value) -> Vec<(String, Value)> {
    parsed["sessions"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|s| {
                    let address = s["address"].as_str().filter(|x| !x.is_empty() && x.len() <= 200 && x.contains('/'))?;
                    s["harness"].as_str().filter(|x| !x.is_empty() && x.len() <= 32)?;
                    let mut v = s.clone();
                    if let Some(d) = s["doing"].as_str() {
                        v["doing"] = Value::from(d.chars().take(120).collect::<String>());
                    }
                    Some((address.to_string(), v))
                })
                .take(MAX_SESSIONS)
                .collect()
        })
        .unwrap_or_default()
}

/// Replace this runtime's session rows with what its heartbeat reported.
pub async fn store_sessions(db: &PgPool, user_id: &str, runtime_id: &str, parsed: &Value) -> Result<(), sqlx::Error> {
    if parsed.get("sessions").is_none() {
        return Ok(());
    }
    let org: String = sqlx::query_scalar("SELECT org_id FROM team_members_seen WHERE user_id = $1 ORDER BY last_seen DESC LIMIT 1")
        .bind(user_id)
        .fetch_optional(db)
        .await?
        .unwrap_or_default();
    let list = clean_sessions(parsed);
    let addresses: Vec<String> = list.iter().map(|(a, _)| a.clone()).collect();
    sqlx::query("DELETE FROM team_sessions WHERE runtime_id = $1 AND NOT (address = ANY($2))")
        .bind(runtime_id)
        .bind(&addresses)
        .execute(db)
        .await?;
    for (address, payload) in &list {
        sqlx::query(
            "INSERT INTO team_sessions (runtime_id, user_id, org_id, address, payload, updated_at) VALUES ($1,$2,$3,$4,$5,now()) \
             ON CONFLICT (runtime_id, address) DO UPDATE SET user_id = $2, org_id = $3, payload = $5, updated_at = now()",
        )
        .bind(runtime_id)
        .bind(user_id)
        .bind(&org)
        .bind(address)
        .bind(payload)
        .execute(db)
        .await?;
    }
    // Kept for 30 days, so a message can still find a computer that is off.
    kept_messages::remember_addresses(db, user_id, runtime_id, &org, &list).await
}

/// Drop sessions not seen for 24 h.
pub async fn prune(db: &PgPool) -> Result<(), sqlx::Error> {
    sqlx::query("DELETE FROM team_sessions WHERE updated_at < now() - make_interval(hours => $1)")
        .bind(PRUNE_HOURS)
        .execute(db)
        .await?;
    Ok(())
}

#[derive(Debug, Clone)]
pub struct SessionRow {
    pub runtime_id: String,
    pub user_id: String,
    pub payload: Value,
}

#[derive(Debug, Clone)]
pub struct MachineRow {
    pub id: String,
    pub user_id: String,
    pub name: String,
    pub online: bool,
}

/// people → machines → sessions + bots. `names` maps user id → display name.
pub fn build_roster(me: &str, machines: &[MachineRow], sessions: &[SessionRow], names: &HashMap<String, String>) -> Value {
    let mut people: BTreeMap<String, Vec<Value>> = BTreeMap::new();
    for m in machines {
        let mut list = Vec::new();
        let mut unread = 0i64;
        let mut held = 0i64;
        let mut bots = Vec::new();
        for s in sessions.iter().filter(|s| s.runtime_id == m.id) {
            unread += s.payload["unread"].as_i64().unwrap_or(0);
            held += s.payload["held"].as_i64().unwrap_or(0);
            if s.payload["botId"].as_str().is_some_and(|b| !b.is_empty()) {
                bots.push(s.payload.clone());
            } else {
                list.push(s.payload.clone());
            }
        }
        people.entry(m.user_id.clone()).or_default().push(json!({
            "runtimeId": m.id, "name": m.name, "online": m.online,
            "sessions": list, "bots": bots, "unread": unread, "held": held,
        }));
    }
    let mut out: Vec<Value> = people
        .into_iter()
        .map(|(uid, machines)| {
            let unread: i64 = machines.iter().map(|m| m["unread"].as_i64().unwrap_or(0)).sum();
            let held: i64 = machines.iter().map(|m| m["held"].as_i64().unwrap_or(0)).sum();
            json!({
                "userId": uid, "display": names.get(&uid).cloned().unwrap_or_else(|| "Teammate".into()),
                "me": uid == me, "machines": machines, "unread": unread, "held": held,
            })
        })
        .collect();
    out.sort_by_key(|p| !p["me"].as_bool().unwrap_or(false));
    json!({ "people": out })
}

pub(crate) fn display_of(user: &crate::auth::resolve::ResolvedUser) -> String {
    user.name
        .clone()
        .filter(|n| !n.trim().is_empty())
        .or_else(|| user.email.as_ref().and_then(|e| e.split('@').next()).map(str::to_string))
        .unwrap_or_else(|| "Me".into())
}

async fn roster(State(state): State<Arc<ApiState>>, headers: HeaderMap) -> Result<Response, ApiError> {
    let user = crate::auth::resolve_user_scoped(&state.db, &headers, "compute").await?;
    let org = user.organization_id.clone().filter(|o| !o.is_empty());
    let display = display_of(&user);
    if let Some(org) = &org {
        sqlx::query(
            "INSERT INTO team_members_seen (org_id, user_id, display, last_seen) VALUES ($1,$2,$3,now()) \
             ON CONFLICT (org_id, user_id) DO UPDATE SET display = $3, last_seen = now()",
        )
        .bind(org)
        .bind(&user.id)
        .bind(&display)
        .execute(&state.db)
        .await?;
    }
    let org_s = org.clone().unwrap_or_default();
    let member_ids: Vec<String> = if org.is_some() {
        sqlx::query_scalar("SELECT user_id FROM team_members_seen WHERE org_id = $1")
            .bind(&org_s)
            .fetch_all(&state.db)
            .await?
    } else {
        vec![]
    };
    let mut ids = member_ids;
    if !ids.contains(&user.id) {
        ids.push(user.id.clone());
    }
    let names: HashMap<String, String> = if org.is_some() {
        sqlx::query_as::<_, (String, String)>("SELECT user_id, display FROM team_members_seen WHERE org_id = $1")
            .bind(&org_s)
            .fetch_all(&state.db)
            .await?
            .into_iter()
            .collect()
    } else {
        HashMap::from([(user.id.clone(), display)])
    };
    let rows: Vec<(String, String, Option<String>, Option<DateTime<Utc>>)> = sqlx::query_as(
        "SELECT id, user_id, name, last_heartbeat_at FROM runtime_devices \
         WHERE user_id = ANY($1) AND revoked_at IS NULL ORDER BY created_at",
    )
    .bind(&ids)
    .fetch_all(&state.db)
    .await?;
    let connected = super::runtime_relay::connected_runtime_ids().await;
    let now = Utc::now();
    let machines: Vec<MachineRow> = rows
        .into_iter()
        .map(|(id, user_id, name, beat)| MachineRow {
            online: connected.contains(&id) || beat.is_some_and(|b| (now - b).num_seconds() < ONLINE_WITHIN_SECS),
            name: name.unwrap_or_else(|| "Computer".into()),
            id,
            user_id,
        })
        .collect();
    let srows: Vec<(String, String, Value)> =
        sqlx::query_as("SELECT runtime_id, user_id, payload FROM team_sessions WHERE user_id = ANY($1) ORDER BY address")
            .bind(&ids)
            .fetch_all(&state.db)
            .await?;
    let sessions: Vec<SessionRow> = srows
        .into_iter()
        .filter(|(rid, _, _)| machines.iter().any(|m| &m.id == rid))
        .map(|(runtime_id, user_id, payload)| SessionRow { runtime_id, user_id, payload })
        .collect();
    let mut body = build_roster(&user.id, &machines, &sessions, &names);
    body["org"] = json!(org);
    Ok(Json(body).into_response())
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SendBody {
    to: String,
    message: String,
    #[serde(default)]
    reply_to: Option<String>,
    #[serde(default)]
    idempotency_key: Option<String>,
    /// The session this comes from, so the receiver can answer it.
    #[serde(default)]
    from_address: Option<String>,
    /// Picks the computer when `fromAddress` exists on two.
    #[serde(default)]
    from_runtime_id: Option<String>,
    /// Picks the computer when `to` exists on two.
    #[serde(default)]
    to_runtime_id: Option<String>,
}

/// 403 with its own code: the address is not one of the caller's sessions.
fn not_your_address() -> Response {
    let code = "not_your_address";
    (StatusCode::FORBIDDEN, Json(json!({ "error": code, "message": "fromAddress is not one of your sessions.", "code": code }))).into_response()
}

/// Where a message to an address goes.
#[derive(Debug, sqlx::FromRow)]
struct Destination {
    runtime_id: String,
    owner: String,
    address: String,
    session_id: String,
    /// In the last heartbeat's list. `false` = only remembered.
    reporting: bool,
    last_heartbeat_at: Option<DateTime<Utc>>,
}

/// Same org (or my own machine); an address outside the org does not resolve.
/// A session that still reports wins over one that is only remembered.
/// `runtime_id` narrows it to one computer; it never widens who can be reached.
async fn destination(db: &PgPool, user_id: &str, org: &str, to: &str, runtime_id: Option<&str>) -> Result<Option<Destination>, sqlx::Error> {
    sqlx::query_as(
        "SELECT t.runtime_id, t.user_id AS owner, t.address, t.session_id, t.reporting, d.last_heartbeat_at FROM ( \
             SELECT runtime_id, user_id, org_id, address, COALESCE(payload->>'sessionId', '') AS session_id, TRUE AS reporting, updated_at AS seen \
               FROM team_sessions WHERE lower(address) = lower($1) \
             UNION ALL SELECT runtime_id, user_id, org_id, address, session_id, FALSE, last_seen FROM team_addresses WHERE address_key = lower($1)) t \
         JOIN runtime_devices d ON d.id = t.runtime_id AND d.user_id = t.user_id AND d.revoked_at IS NULL \
         WHERE (t.user_id = $2 OR (t.org_id <> '' AND t.org_id = $3)) AND ($4::text IS NULL OR t.runtime_id = $4) \
         ORDER BY t.reporting DESC, t.seen DESC LIMIT 1",
    )
    .bind(to)
    .bind(user_id)
    .bind(org)
    .bind(runtime_id)
    .fetch_optional(db)
    .await
}

async fn send(State(state): State<Arc<ApiState>>, headers: HeaderMap, Json(body): Json<SendBody>) -> Result<Response, ApiError> {
    let user = crate::auth::resolve_user_scoped(&state.db, &headers, "compute").await?;
    let to = body.to.trim().to_string();
    if to.is_empty() || !to.contains('/') || body.message.trim().is_empty() {
        return Err(ApiError::BadRequest("`to` must be person/session and `message` is required".into()));
    }
    if body.message.len() > kept_messages::MESSAGE_MAX_BYTES {
        return Err(ApiError::BadRequest("Message is over 64 KiB".into()));
    }
    let key = body.idempotency_key;
    if key.as_ref().is_some_and(|k| k.is_empty() || k.len() > 200) {
        return Err(ApiError::BadRequest("`idempotencyKey` must be 1 to 200 characters".into()));
    }
    // Never pass on an address that is not the caller's own.
    let from = match (body.from_address.as_deref().map(str::trim), body.from_runtime_id.as_deref()) {
        (Some(address), runtime) => match kept_messages::own_address(&state.db, &user.id, address, runtime).await? {
            Some(own) => Some(own),
            None => return Ok(not_your_address()),
        },
        (None, Some(_)) => return Err(ApiError::BadRequest("`fromRuntimeId` needs `fromAddress`".into())),
        (None, None) => None,
    };
    // Before the address lookup: a retry gets its first result even when the session has gone.
    if let Some(key) = &key {
        if let Some(earlier) = kept_messages::replayed_send(&state.db, &user.id, key).await? {
            return Ok(Json(earlier).into_response());
        }
    }
    let org = user.organization_id.clone().unwrap_or_default();
    let Some(dest) = destination(&state.db, &user.id, &org, &to, body.to_runtime_id.as_deref()).await? else {
        return Ok(Json(kept_messages::send_failed("not_found", "No teammate session with that address is reporting right now.")).into_response());
    };
    if !dest.reporting {
        let connected = super::runtime_relay::runtime_is_connected(&dest.runtime_id).await;
        if connected || dest.last_heartbeat_at.is_some_and(|b| (Utc::now() - b).num_seconds() < ONLINE_WITHIN_SECS) {
            let note = "That session has ended. Their computer is on, so nothing was kept.";
            return Ok(Json(kept_messages::send_failed("session_ended", note)).into_response());
        }
    }
    let message = NewMessage {
        display: display_of(&user),
        sender: user.id,
        owner: dest.owner,
        runtime_id: dest.runtime_id,
        address: dest.address,
        session_id: dest.session_id,
        text: body.message,
        reply_to: body.reply_to,
        from,
        idempotency_key: key,
    };
    let sent = kept_messages::send(&state.db, state.credential_cipher.as_deref(), &CloudEdge(state.clone()), &message).await?;
    if sent["kept"] == true {
        // The computer may be on already, with older messages ahead of this one.
        kept_messages::kick(&state, &message.runtime_id);
    }
    Ok(Json(sent).into_response())
}

#[derive(Deserialize)]
struct MessagesQuery {
    state: Option<String>,
}

async fn messages(State(state): State<Arc<ApiState>>, headers: HeaderMap, Query(q): Query<MessagesQuery>) -> Result<Response, ApiError> {
    let user = crate::auth::resolve_user_scoped(&state.db, &headers, "compute").await?;
    Ok(Json(kept_messages::list(&state.db, &user.id, q.state.as_deref()).await?).into_response())
}

async fn cancel(State(state): State<Arc<ApiState>>, headers: HeaderMap, Path(id): Path<String>) -> Result<Response, ApiError> {
    let user = crate::auth::resolve_user_scoped(&state.db, &headers, "compute").await?;
    Ok(Json(kept_messages::cancel(&state.db, &user.id, &id).await?).into_response())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roster_groups_people_machines_and_bots() {
        let machines = vec![
            MachineRow { id: "r1".into(), user_id: "u1".into(), name: "MacBook".into(), online: true },
            MachineRow { id: "r2".into(), user_id: "u2".into(), name: "Studio".into(), online: false },
        ];
        let s = |rt: &str, u: &str, p: Value| SessionRow { runtime_id: rt.into(), user_id: u.into(), payload: p };
        let sessions = vec![
            s("r1", "u1", json!({"address":"eoj/a-claude","harness":"claude","unread":2})),
            s("r1", "u1", json!({"address":"eoj/gizzi","harness":"gizzi","botId":"b1","held":1})),
            s("r2", "u2", json!({"address":"sam/x-codex","harness":"codex"})),
        ];
        let names = HashMap::from([("u1".to_string(), "Eoj".to_string())]);
        let r = build_roster("u2", &machines, &sessions, &names);
        assert_eq!(r["people"][0]["userId"], "u2"); // me first
        assert_eq!(r["people"][1]["display"], "Eoj");
        assert_eq!(r["people"][1]["machines"][0]["sessions"].as_array().unwrap().len(), 1);
        assert_eq!(r["people"][1]["machines"][0]["bots"].as_array().unwrap().len(), 1);
        assert_eq!(r["people"][1]["unread"], 2);
        assert_eq!(r["people"][1]["held"], 1);
        assert_eq!(r["people"][0]["display"], "Teammate");
    }

    #[test]
    fn sessions_are_cleaned() {
        let long = "x".repeat(300);
        let c = clean_sessions(&json!({"sessions":[{"address":"a/b","harness":"claude","doing":long},{"address":"nope","harness":"x"},{"harness":"y"}]}));
        assert_eq!(c.len(), 1);
        assert_eq!(c[0].1["doing"].as_str().unwrap().len(), 120);
    }

    async fn setup() -> (axum::Router, PgPool) {
        use super::super::test_support::{test_state, MockGateway};
        let state = test_state(Arc::new(MockGateway::new(None, vec![]))).await;
        sqlx::raw_sql("ALTER TABLE runtime_devices ADD COLUMN last_heartbeat_at timestamptz").execute(&state.db).await.unwrap();
        for sql in [include_str!("../../migrations_pg/096_team_sessions.sql"), include_str!("../../migrations_pg/208_agent_messages.sql")] {
            sqlx::raw_sql(&sql.replace("public.", "")).execute(&state.db).await.unwrap();
        }
        let db = state.db.clone();
        for user in ["eoj", "sam"] {
            sqlx::query("INSERT INTO api_tokens (id, token_hash, name, user_id, permissions) VALUES ($1, $2, 't', $1, '[\"*\"]')")
                .bind(user)
                .bind(crate::services::api_keys::hash_token(&format!("allternit_{user}")))
                .execute(&db)
                .await
                .unwrap();
            super::super::test_support::seed_runtime_device(&db, &format!("rt_{user}"), user).await;
            let beat = json!({ "sessions": [{ "address": format!("{user}/a-claude"), "harness": "claude", "sessionId": "s" }] });
            store_sessions(&db, user, &format!("rt_{user}"), &beat).await.unwrap();
        }
        (routes().with_state(state), db)
    }

    async fn call(app: &axum::Router, user: &str, body: Value) -> (StatusCode, Value) {
        use tower::ServiceExt;
        let request = axum::http::Request::post("/api/v1/team/send")
            .header("content-type", "application/json")
            .header("authorization", format!("Bearer allternit_{user}"))
            .body(axum::body::Body::from(body.to_string()))
            .unwrap();
        let resp = app.clone().oneshot(request).await.unwrap();
        let status = resp.status();
        let bytes = axum::body::to_bytes(resp.into_body(), 1 << 20).await.unwrap();
        (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
    }

    #[tokio::test]
    async fn send_refuses_an_address_that_is_not_the_callers() {
        let (app, db) = setup().await;
        let (status, v) = call(&app, "eoj", json!({ "to": "eoj/a-claude", "message": "hi", "fromAddress": "sam/a-claude" })).await;
        assert_eq!((status, v["code"].as_str()), (StatusCode::FORBIDDEN, Some("not_your_address")));
        let rows: i64 = sqlx::query_scalar("SELECT count(*) FROM team_messages").fetch_one(&db).await.unwrap();
        assert_eq!(rows, 0, "nothing was sent or stored");
    }

    #[tokio::test]
    async fn a_remembered_session_on_a_computer_that_is_on_has_ended() {
        let (app, db) = setup().await;
        store_sessions(&db, "eoj", "rt_eoj", &json!({ "sessions": [] })).await.unwrap();
        sqlx::query("UPDATE runtime_devices SET last_heartbeat_at = now()").execute(&db).await.unwrap();
        let (status, v) = call(&app, "eoj", json!({ "to": "eoj/a-claude", "message": "hi" })).await;
        assert_eq!((status, v["code"].as_str()), (StatusCode::OK, Some("session_ended")));
        let (_, v) = call(&app, "eoj", json!({ "to": "sam/a-claude", "message": "hi" })).await;
        assert_eq!(v["code"], "not_found", "someone outside the org does not resolve");
    }

    #[tokio::test]
    async fn to_runtime_id_picks_one_of_two_computers_with_the_same_address() {
        let (app, db) = setup().await;
        super::super::test_support::seed_runtime_device(&db, "rt_eoj2", "eoj").await;
        let beat = json!({ "sessions": [{ "address": "eoj/a-claude", "harness": "claude", "sessionId": "s2" }] });
        store_sessions(&db, "eoj", "rt_eoj2", &beat).await.unwrap();
        sqlx::query("UPDATE team_sessions SET updated_at = now() - interval '1 minute' WHERE runtime_id = 'rt_eoj'").execute(&db).await.unwrap();
        let at = |rt: Option<&'static str>| {
            let db = db.clone();
            async move { destination(&db, "eoj", "", "EOJ/a-claude", rt).await.unwrap().map(|d| (d.runtime_id, d.session_id)) }
        };
        let is = |rt: &str, s: &str| Some((rt.to_string(), s.to_string()));
        assert_eq!(at(None).await, is("rt_eoj2", "s2"), "absent: the one that reported last");
        assert_eq!(at(Some("rt_eoj")).await, is("rt_eoj", "s"));
        assert_eq!(at(Some("rt_eoj2")).await, is("rt_eoj2", "s2"));

        // Naming a computer never reaches one outside the org, and says no more than an unknown address does.
        let (_, unknown) = call(&app, "eoj", json!({ "to": "eoj/nobody", "message": "hi" })).await;
        for (to, rt) in [("sam/a-claude", "rt_sam"), ("eoj/a-claude", "rt_sam"), ("eoj/a-claude", "rt_none")] {
            let (status, v) = call(&app, "eoj", json!({ "to": to, "toRuntimeId": rt, "message": "hi" })).await;
            assert_eq!((status, &v), (StatusCode::OK, &unknown), "{to} on {rt}");
        }
        assert_eq!(unknown["code"], "not_found");

        // The same key gives the first result, whatever the second call names.
        sqlx::query("INSERT INTO team_messages (id, sender_user_id, idempotency_key, owner_user_id, runtime_id, address, state, stage, note, pending, expires_at) VALUES ('msg_1', 'eoj', 'k', 'eoj', 'rt_eoj', 'eoj/a-claude', 'delivered', 'session', 'Delivered.', FALSE, now() + interval '7 days')")
            .execute(&db)
            .await
            .unwrap();
        let (_, v) = call(&app, "eoj", json!({ "to": "eoj/a-claude", "toRuntimeId": "rt_none", "message": "hi", "idempotencyKey": "k" })).await;
        assert_eq!((v["messageId"].as_str(), v["state"].as_str()), (Some("msg_1"), Some("delivered")));
    }
}
