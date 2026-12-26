//! Agent rooms (contracts/agent-rooms, "Rooms (cloud)"): people and their
//! agents in one place, where one post reaches every agent.
//!
//! Callers are the person in their own signed-in app, a computer (runtime
//! signature, on the routes it may use) or an API key (`compute` scope), which
//! an agent can read. Only the first acts as the person: posting, inviting,
//! resuming and the rest are 403 `person_required` for the others. A computer
//! posts as one of its agents in the room; a key reads, adds the person's
//! agents and leaves. A room the caller is not in is 404. This file stores
//! posts and decides who is woken (D11); [`crate::services::room_outbox`]
//! delivers them. The older group chats are a separate feature and are not
//! touched here.

use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;

use allternit_cloud_core::CredentialCipher;
use axum::{
    async_trait,
    body::Bytes,
    extract::{FromRequest, Path, Query, Request},
    http::HeaderMap,
    response::{IntoResponse, Response},
    routing::{delete, get, post},
    Json, Router,
};
use chrono::{DateTime, Duration, Utc};
use serde::{de::DeserializeOwned, Deserialize};
use serde_json::{json, Value};
use sqlx::{PgPool, Postgres, Transaction};
use uuid::Uuid;

use super::runtime_events::{authenticate_runtime, RUNTIME_ID_HEADER, SIG_HEADER};
use super::sign_requests::{interactive_signer, Fail};
use crate::services::kept_messages::{self, may_reach, own_address, ts, CloudEdge, Edge, Permit, BATCH_FEATURE, MESSAGE_MAX_BYTES, NOTE_KEPT};
use crate::services::room_outbox::{end_receipts, Which};
use crate::{ApiError, ApiState};

const ROOM_MAX_AGENTS: i64 = 20;
const ROOM_MAX_PEOPLE: i64 = 20;
const NAME_MAX_CHARS: usize = 80;
/// Who an agent's post wakes. DEFAULT WAITING FOR EOJ. A person's post always wakes everyone.
const AGENT_WAKE_RULE: AgentWake = AgentWake::Named;
/// One `@everyone` per agent in this time (part of the wake rule).
const AGENT_EVERYONE_MINS: i64 = 10;
/// An agent post more replies than this from a person's post wakes nobody.
const AGENT_DEPTH_WAKE_MAX: i32 = 4;
/// More wakes by agents than this in [`WAKE_WINDOW_MINS`] pause the room.
const ROOM_AGENT_WAKES: i64 = 40;
const WAKE_WINDOW_MINS: i64 = 10;
/// Same meaning as "online" in the team roster.
const ONLINE_WITHIN_SECS: i64 = 180;
const PAGE_POSTS: i64 = 100;
const PAGE_BYTES: usize = 1024 * 1024;
const TRACE_MAX: i64 = 20;
/// A 64 KiB post with every character escaped still fits.
const MAX_BODY: usize = 512 * 1024;
const EVERYONE: &str = "everyone";
const NOTE_UPDATE: &str = "Update Allternit on this computer";

#[derive(PartialEq)]
#[allow(dead_code)] // `All` is the other choice in front of Eoj.
enum AgentWake {
    Named,
    All,
}

pub fn routes() -> Router<Arc<ApiState>> {
    Router::new()
        .route("/api/v1/agent-rooms", get(list_rooms).post(create_room))
        .route("/api/v1/agent-rooms/:id", get(get_room).patch(rename_room).delete(delete_room))
        .route("/api/v1/agent-rooms/:id/people", post(add_person))
        .route("/api/v1/agent-rooms/:id/people/:user_id", delete(remove_person))
        .route("/api/v1/agent-rooms/:id/accept", post(accept))
        .route("/api/v1/agent-rooms/:id/members", post(add_member))
        .route("/api/v1/agent-rooms/:id/members/:member_id", delete(remove_member))
        .route("/api/v1/agent-rooms/:id/resume", post(resume))
        .route("/api/v1/agent-rooms/:id/posts", get(get_posts).post(create_post))
        .route("/api/v1/agent-rooms/:id/posts/:post_id", delete(delete_post))
        .route("/api/v1/agent-rooms/:id/posts/:post_id/receipts/:member_id", delete(cancel_receipt))
}

// ------------------------------------------------------------------- callers

/// Who is calling. With `runtime`, a computer acting for its owner `user`.
#[derive(Debug, Clone)]
pub(crate) struct Actor {
    pub user: String,
    pub display: String,
    pub runtime: Option<String>,
    /// The person's own interactive session, never a computer, an API key or an OAuth token.
    pub session: bool,
}

impl Actor {
    /// What only the person may do: an agent can read an API key, but holds no session.
    fn person(&self) -> Result<&str, ApiError> {
        if self.session {
            return Ok(&self.user);
        }
        Err(ApiError::PersonRequired("Only you can do this, signed in to an Allternit app. Open the room in the app. Agents and API keys can't act as you.".into()))
    }
}

/// The caller of a request without a runtime signature.
async fn account_actor(db: &PgPool, headers: &HeaderMap) -> Result<Actor, Response> {
    // An agent's own request, or one from an app's page, is not the person's, whatever token it carries.
    let marked = super::kernel_relay::machine_marker(headers).is_some() || super::artifacts_v2::app_handoff::from_app_origin(headers);
    // Tests stand in for a Clerk session with this header; compiled out of every non-test build
    // (same pattern as connections::session_user).
    #[cfg(test)]
    if let Some(id) = headers.get("x-test-session-user").and_then(|v| v.to_str().ok()) {
        return Ok(Actor { user: id.into(), display: id.into(), runtime: None, session: !marked });
    }
    let user = crate::auth::resolve_user_scoped(db, headers, "compute").await.map_err(IntoResponse::into_response)?;
    let session = if marked || user.token_permissions.is_some() {
        false
    } else {
        match interactive_signer(headers).await {
            Ok(_) => true,
            Err(Fail::Refused(_)) => false,
            Err(Fail::Api(e)) => return Err(e.into_response()),
        }
    };
    Ok(Actor { display: super::team::display_of(&user), user: user.id, runtime: None, session })
}

/// One authenticated request. The signature covers the raw body, so the body
/// is read here and parsed by the handler.
struct Call {
    state: Arc<ApiState>,
    edge: CloudEdge,
    actor: Actor,
    body: Bytes,
}

#[async_trait]
impl FromRequest<Arc<ApiState>> for Call {
    type Rejection = Response;

    async fn from_request(req: Request, state: &Arc<ApiState>) -> Result<Self, Response> {
        let (parts, body) = req.into_parts();
        let body = axum::body::to_bytes(body, MAX_BODY).await.map_err(|_| ApiError::BadRequest("The request is too large".into()).into_response())?;
        let signed = parts.headers.contains_key(RUNTIME_ID_HEADER) || parts.headers.contains_key(SIG_HEADER);
        let actor = if signed {
            let (user, runtime) = authenticate_runtime(&state.db, &parts.headers, parts.method.as_str(), parts.uri.path(), &body, Utc::now().timestamp()).await?;
            Actor { user, display: String::new(), runtime: Some(runtime), session: false }
        } else {
            account_actor(&state.db, &parts.headers).await?
        };
        Ok(Self { state: state.clone(), edge: CloudEdge(state.clone()), actor, body })
    }
}

impl Call {
    fn rooms(&self) -> Rooms<'_> {
        Rooms { db: &self.state.db, cipher: self.state.credential_cipher.as_deref(), edge: &self.edge }
    }

    fn json<T: DeserializeOwned>(&self) -> Result<T, ApiError> {
        serde_json::from_slice(&self.body).map_err(|e| ApiError::BadRequest(format!("Bad request body: {e}")))
    }
}

type Answer = Result<Json<Value>, ApiError>;

async fn list_rooms(call: Call) -> Answer {
    Ok(Json(call.rooms().list(&call.actor).await?))
}

#[derive(Deserialize)]
struct NameBody {
    name: String,
}

async fn create_room(call: Call) -> Answer {
    let body: NameBody = call.json()?;
    Ok(Json(call.rooms().create(&call.actor, &body.name).await?))
}

async fn get_room(Path(id): Path<String>, call: Call) -> Answer {
    Ok(Json(call.rooms().get(&call.actor, &id).await?))
}

async fn rename_room(Path(id): Path<String>, call: Call) -> Answer {
    let body: NameBody = call.json()?;
    Ok(Json(call.rooms().rename(&call.actor, &id, &body.name).await?))
}

async fn delete_room(Path(id): Path<String>, call: Call) -> Answer {
    call.rooms().delete(&call.actor, &id).await?;
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PersonBody {
    user_id: String,
}

async fn add_person(Path(id): Path<String>, call: Call) -> Answer {
    let body: PersonBody = call.json()?;
    Ok(Json(call.rooms().invite(&call.actor, &id, &body.user_id).await?))
}

async fn accept(Path(id): Path<String>, call: Call) -> Answer {
    Ok(Json(call.rooms().accept(&call.actor, &id).await?))
}

async fn remove_person(Path((id, user_id)): Path<(String, String)>, call: Call) -> Answer {
    call.rooms().remove_person(&call.actor, &id, &user_id).await?;
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct MemberBody {
    pub address: String,
    #[serde(default)]
    pub runtime_id: Option<String>,
}

async fn add_member(Path(id): Path<String>, call: Call) -> Answer {
    let body: MemberBody = call.json()?;
    Ok(Json(call.rooms().add_member(&call.actor, &id, &body).await?))
}

async fn remove_member(Path((id, member_id)): Path<(String, String)>, call: Call) -> Answer {
    call.rooms().remove_member(&call.actor, &id, &member_id).await?;
    Ok(Json(json!({ "ok": true })))
}

async fn resume(Path(id): Path<String>, call: Call) -> Answer {
    let (room, computers) = call.rooms().resume(&call.actor, &id).await?;
    for runtime_id in &computers {
        kept_messages::kick(&call.state, runtime_id);
    }
    Ok(Json(room))
}

async fn get_posts(Path(id): Path<String>, Query(q): Query<HashMap<String, String>>, call: Call) -> Answer {
    let after = match q.get("after") {
        None => 0,
        Some(a) => a.parse::<i64>().ok().filter(|a| *a >= 0).ok_or_else(|| ApiError::BadRequest("`after` must be a post number".into()))?,
    };
    Ok(Json(call.rooms().posts(&call.actor, &id, after, q.get("memberId").map(String::as_str)).await?))
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PostBody {
    pub text: String,
    pub mentions: Vec<String>,
    #[serde(default)]
    pub reply_to: Option<String>,
    pub idempotency_key: String,
    #[serde(default)]
    pub member_id: Option<String>,
}

async fn create_post(Path(id): Path<String>, call: Call) -> Answer {
    let body: PostBody = call.json()?;
    let posted = call.rooms().post(&call.actor, &id, &body).await?;
    for runtime_id in &posted.deliver {
        kept_messages::kick(&call.state, runtime_id);
    }
    if !posted.start.is_empty() {
        let state = call.state.clone();
        tokio::spawn(async move {
            for runtime_id in posted.start {
                // Its first heartbeat delivers the post. A computer that cannot be started keeps it waiting.
                if let Err(e) = super::runtime_relay::start_wake(&state, &runtime_id).await {
                    tracing::warn!(%runtime_id, "agent rooms: could not start the computer: {e}");
                }
            }
        });
    }
    Ok(Json(posted.answer))
}

async fn delete_post(Path((id, post_id)): Path<(String, String)>, call: Call) -> Answer {
    call.rooms().delete_post(&call.actor, &id, &post_id).await?;
    Ok(Json(json!({ "ok": true })))
}

async fn cancel_receipt(Path((id, post_id, member_id)): Path<(String, String, String)>, call: Call) -> Answer {
    Ok(Json(call.rooms().cancel_receipt(&call.actor, &id, &post_id, &member_id).await?))
}

// --------------------------------------------------------------------- rooms

/// The rooms themselves, apart from HTTP. `edge` answers who shares an organization.
pub(crate) struct Rooms<'a> {
    pub db: &'a PgPool,
    pub cipher: Option<&'a CredentialCipher>,
    pub edge: &'a dyn Edge,
}

#[derive(Debug, Clone, sqlx::FromRow)]
struct RoomRow {
    id: String,
    name: String,
    owner_user_id: String,
    last_seq: i64,
    paused_at: Option<DateTime<Utc>>,
    wakes_since: DateTime<Utc>,
    created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, sqlx::FromRow)]
struct MemberRow {
    id: String,
    owner_user_id: String,
    runtime_id: String,
    address: String,
    harness: String,
    display: String,
    bot_id: Option<String>,
    joined_seq: i64,
    everyone_at: Option<DateTime<Utc>>,
    cause_depth: Option<i32>,
    cause_at: Option<DateTime<Utc>>,
    joined_at: DateTime<Utc>,
    online: bool,
    takes_batches: bool,
}

/// Members with the state of their computer. `$1` = room, `$2` = features needed, `$3` = online window.
const MEMBERS: &str = "SELECT m.id, m.owner_user_id, m.runtime_id, m.address, m.harness, m.display, m.bot_id, m.joined_seq, m.everyone_at, m.cause_depth, m.cause_at, m.joined_at, \
         COALESCE(d.last_heartbeat_at > now() - make_interval(secs => $3), FALSE) \
             AND EXISTS (SELECT 1 FROM team_sessions s WHERE s.runtime_id = m.runtime_id AND lower(s.address) = m.address_key) AS online, \
         COALESCE($2 = ANY(d.delivery_features), FALSE) AS takes_batches \
     FROM agent_room_members m LEFT JOIN runtime_devices d ON d.id = m.runtime_id AND d.revoked_at IS NULL \
     WHERE m.room_id = $1 ORDER BY m.joined_at, m.id";

impl MemberRow {
    fn view(&self) -> Value {
        let mut v = json!({
            "memberId": self.id, "ownerId": self.owner_user_id, "address": self.address, "runtimeId": self.runtime_id, "harness": self.harness,
            "display": self.display, "joinedAt": ts(self.joined_at), "online": self.online, "needsUpdate": !self.takes_batches,
        });
        if let Some(bot) = &self.bot_id {
            v["botId"] = json!(bot);
        }
        if !self.takes_batches {
            v["note"] = json!(NOTE_UPDATE);
        }
        v
    }
}

#[derive(Debug, sqlx::FromRow)]
struct PostRow {
    id: String,
    seq: i64,
    author_kind: String,
    author_user_id: String,
    author_display: String,
    author_member_id: Option<String>,
    author_address: Option<String>,
    body_cipher: String,
    mentions: Vec<String>,
    reply_to: Option<String>,
    depth: i32,
    created_at: DateTime<Utc>,
}

const POST: &str = "id, seq, author_kind, author_user_id, author_display, author_member_id, author_address, body_cipher, mentions, reply_to, depth, created_at";

impl PostRow {
    fn view(&self, text: &str) -> Value {
        let mut author = json!({ "kind": self.author_kind, "userId": self.author_user_id, "display": self.author_display });
        if let (Some(member), Some(address)) = (&self.author_member_id, &self.author_address) {
            author["memberId"] = json!(member);
            author["address"] = json!(address);
        }
        json!({
            "postId": self.id, "seq": self.seq, "author": author, "text": text, "mentions": self.mentions,
            "replyTo": self.reply_to, "depth": self.depth, "createdAt": ts(self.created_at),
        })
    }
}

/// A stored post and what must happen now that it is committed.
pub(crate) struct Posted {
    /// `CreatePostResponse`.
    pub answer: Value,
    /// Computers with someone to wake.
    pub deliver: BTreeSet<String>,
    /// Computers that are off and whose agent a person named.
    pub start: BTreeSet<String>,
}

fn no_room() -> ApiError {
    ApiError::NotFound("No such room.".into())
}

fn paused(at: Option<DateTime<Utc>>) -> Value {
    at.map_or(Value::Null, |t| json!({ "since": ts(t), "reason": "wake_limit" }))
}

fn room_name(name: &str) -> Result<&str, ApiError> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > NAME_MAX_CHARS {
        return Err(ApiError::BadRequest("A room name is 1 to 80 characters".into()));
    }
    Ok(name)
}

/// The room, locked until the transaction ends: posts, members and people change one at a time.
async fn lock_room(tx: &mut Transaction<'_, Postgres>, id: &str) -> Result<RoomRow, ApiError> {
    let row: Option<RoomRow> = sqlx::query_as("SELECT id, name, owner_user_id, last_seq, paused_at, wakes_since, created_at FROM agent_rooms WHERE id = $1 FOR UPDATE").bind(id).fetch_optional(&mut **tx).await?;
    row.ok_or_else(no_room)
}

/// `role`, `status` of a person in a room.
async fn seat<'e, X: sqlx::Executor<'e, Database = Postgres>>(db: X, room: &str, user: &str) -> Result<Option<(String, String)>, sqlx::Error> {
    sqlx::query_as("SELECT role, status FROM agent_room_people WHERE room_id = $1 AND user_id = $2").bind(room).bind(user).fetch_optional(db).await
}

/// Take agents out: what they did not get yet is cancelled, and nothing more goes to them.
async fn drop_members(tx: &mut Transaction<'_, Postgres>, ids: &[String]) -> Result<(), sqlx::Error> {
    end_receipts(tx, Which::Members(ids), "cancelled", "The agent left the room.").await?;
    sqlx::query("DELETE FROM agent_room_members WHERE id = ANY($1)").bind(ids).execute(&mut **tx).await?;
    Ok(())
}

impl Rooms<'_> {
    /// The room, if the caller has joined it and still shares an organization
    /// with its owner. Everyone else gets the same 404.
    async fn enter(&self, actor: &Actor, id: &str) -> Result<RoomRow, ApiError> {
        let room: Option<RoomRow> = sqlx::query_as(
            "SELECT r.id, r.name, r.owner_user_id, r.last_seq, r.paused_at, r.wakes_since, r.created_at FROM agent_rooms r \
             JOIN agent_room_people p ON p.room_id = r.id AND p.user_id = $2 AND p.status = 'joined' WHERE r.id = $1",
        )
        .bind(id)
        .bind(&actor.user)
        .fetch_optional(self.db)
        .await?;
        let room = room.ok_or_else(no_room)?;
        self.shares_org(&actor.user, &room.owner_user_id, no_room()).await?;
        Ok(room)
    }

    async fn enter_as_owner(&self, actor: &Actor, id: &str, refusal: &str) -> Result<RoomRow, ApiError> {
        let user = actor.person()?;
        let room = self.enter(actor, id).await?;
        if room.owner_user_id != user {
            return Err(ApiError::Forbidden(refusal.into()));
        }
        Ok(room)
    }

    async fn shares_org(&self, a: &str, b: &str, otherwise: ApiError) -> Result<(), ApiError> {
        match may_reach(self.edge, a, b).await {
            Permit::Yes => Ok(()),
            Permit::No => Err(otherwise),
            Permit::Unsure => Err(ApiError::ServiceUnavailable("Your organization could not be checked. Try again.".into())),
        }
    }

    async fn members(&self, room: &str) -> Result<Vec<MemberRow>, sqlx::Error> {
        sqlx::query_as(MEMBERS).bind(room).bind(BATCH_FEATURE).bind(ONLINE_WITHIN_SECS as f64).fetch_all(self.db).await
    }

    /// `Room`, as this person sees it.
    async fn view(&self, id: &str, user: &str) -> Result<Value, ApiError> {
        let room: Option<RoomRow> = sqlx::query_as("SELECT id, name, owner_user_id, last_seq, paused_at, wakes_since, created_at FROM agent_rooms WHERE id = $1").bind(id).fetch_optional(self.db).await?;
        let room = room.ok_or_else(no_room)?;
        let people: Vec<(String, String, String, String)> =
            sqlx::query_as("SELECT user_id, display, role, status FROM agent_room_people WHERE room_id = $1 ORDER BY role DESC, created_at, user_id").bind(id).fetch_all(self.db).await?;
        let unread: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM agent_room_posts p JOIN agent_room_people me ON me.room_id = p.room_id AND me.user_id = $2 \
             WHERE p.room_id = $1 AND p.seq > me.read_seq AND p.author_key <> $2",
        )
        .bind(id)
        .bind(user)
        .fetch_one(self.db)
        .await?;
        let people: Vec<Value> = people.iter().map(|(user, display, role, status)| json!({ "userId": user, "display": display, "role": role, "status": status })).collect();
        Ok(json!({
            "roomId": room.id, "name": room.name, "ownerId": room.owner_user_id, "paused": paused(room.paused_at), "people": people,
            "members": self.members(id).await?.iter().map(MemberRow::view).collect::<Vec<_>>(), "createdAt": ts(room.created_at), "unread": unread,
        }))
    }

    /// `RoomList`. A person also sees invitations. A room whose owner no longer
    /// shares an organization with them is left out.
    pub async fn list(&self, actor: &Actor) -> Result<Value, ApiError> {
        type Summary = (String, String, String, String, Option<DateTime<Utc>>, i64, i64, i64, DateTime<Utc>);
        let rows: Vec<Summary> = sqlx::query_as(
            "SELECT r.id, r.name, r.owner_user_id, me.status, r.paused_at, \
                 CASE WHEN me.status = 'joined' THEN (SELECT count(*) FROM agent_room_posts p WHERE p.room_id = r.id AND p.seq > me.read_seq AND p.author_key <> $1) ELSE 0 END, \
                 (SELECT count(*) FROM agent_room_people x WHERE x.room_id = r.id), (SELECT count(*) FROM agent_room_members m WHERE m.room_id = r.id), r.updated_at \
             FROM agent_rooms r JOIN agent_room_people me ON me.room_id = r.id AND me.user_id = $1 \
             WHERE me.status = 'joined' OR $2 ORDER BY r.updated_at DESC, r.id",
        )
        .bind(&actor.user)
        .bind(actor.runtime.is_none())
        .fetch_all(self.db)
        .await?;
        let mut reach: HashMap<String, Permit> = HashMap::new();
        let mut rooms = Vec::new();
        for (id, name, owner, status, paused_at, unread, people, members, updated) in rows {
            let permit = match reach.get(&owner) {
                Some(p) => *p,
                None => {
                    let p = may_reach(self.edge, &actor.user, &owner).await;
                    reach.insert(owner.clone(), p);
                    p
                }
            };
            if permit == Permit::No {
                continue;
            }
            rooms.push(json!({
                "roomId": id, "name": name, "ownerId": owner, "status": status, "paused": paused(paused_at), "unread": unread,
                "peopleCount": people, "memberCount": members, "updatedAt": ts(updated),
            }));
        }
        Ok(json!({ "rooms": rooms }))
    }

    pub async fn create(&self, actor: &Actor, name: &str) -> Result<Value, ApiError> {
        let user = actor.person()?;
        let name = room_name(name)?;
        let id = format!("room_{}", Uuid::new_v4().simple());
        let mut tx = self.db.begin().await?;
        sqlx::query("INSERT INTO agent_rooms (id, owner_user_id, name) VALUES ($1, $2, $3)").bind(&id).bind(user).bind(name).execute(&mut *tx).await?;
        sqlx::query("INSERT INTO agent_room_people (room_id, user_id, display, role, status) VALUES ($1, $2, $3, 'owner', 'joined')")
            .bind(&id)
            .bind(user)
            .bind(&actor.display)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        self.view(&id, user).await
    }

    pub async fn get(&self, actor: &Actor, id: &str) -> Result<Value, ApiError> {
        self.enter(actor, id).await?;
        self.view(id, &actor.user).await
    }

    pub async fn rename(&self, actor: &Actor, id: &str, name: &str) -> Result<Value, ApiError> {
        self.enter_as_owner(actor, id, "Only the room owner can rename it.").await?;
        sqlx::query("UPDATE agent_rooms SET name = $2, updated_at = now() WHERE id = $1").bind(id).bind(room_name(name)?).execute(self.db).await?;
        self.view(id, &actor.user).await
    }

    pub async fn delete(&self, actor: &Actor, id: &str) -> Result<(), ApiError> {
        self.enter_as_owner(actor, id, "Only the room owner can delete it.").await?;
        sqlx::query("DELETE FROM agent_rooms WHERE id = $1").bind(id).execute(self.db).await?;
        Ok(())
    }

    // ---------------------------------------------------------------- people

    pub async fn invite(&self, actor: &Actor, id: &str, person: &str) -> Result<Value, ApiError> {
        self.enter_as_owner(actor, id, "Only the room owner can invite people.").await?;
        if person.is_empty() || person.len() > 200 {
            return Err(ApiError::BadRequest("`userId` must be 1 to 200 characters".into()));
        }
        self.shares_org(&actor.user, person, ApiError::Forbidden("You can only invite people in your organization.".into())).await?;
        let mut tx = self.db.begin().await?;
        lock_room(&mut tx, id).await?;
        if seat(&mut *tx, id, person).await?.is_none() {
            let people: i64 = sqlx::query_scalar("SELECT count(*) FROM agent_room_people WHERE room_id = $1").bind(id).fetch_one(&mut *tx).await?;
            if people >= ROOM_MAX_PEOPLE {
                return Err(ApiError::Conflict("A room holds 20 people.".into()));
            }
            sqlx::query(
                "INSERT INTO agent_room_people (room_id, user_id, display) \
                 VALUES ($1, $2, COALESCE((SELECT NULLIF(display, '') FROM team_members_seen WHERE user_id = $2 ORDER BY last_seen DESC LIMIT 1), 'Teammate'))",
            )
            .bind(id)
            .bind(person)
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        self.view(id, &actor.user).await
    }

    /// Unread starts at the invitation's end: the history is there, but not as unread.
    pub async fn accept(&self, actor: &Actor, id: &str) -> Result<Value, ApiError> {
        let user = actor.person()?;
        let owner: Option<String> =
            sqlx::query_scalar("SELECT r.owner_user_id FROM agent_rooms r JOIN agent_room_people p ON p.room_id = r.id AND p.user_id = $2 WHERE r.id = $1").bind(id).bind(user).fetch_optional(self.db).await?;
        self.shares_org(user, &owner.ok_or_else(no_room)?, no_room()).await?;
        sqlx::query(
            "UPDATE agent_room_people p SET status = 'joined', display = $3, read_seq = r.last_seq FROM agent_rooms r \
             WHERE r.id = p.room_id AND p.room_id = $1 AND p.user_id = $2 AND p.status = 'invited'",
        )
        .bind(id)
        .bind(user)
        .bind(&actor.display)
        .execute(self.db)
        .await?;
        self.view(id, user).await
    }

    /// The owner removes someone, or a person leaves or declines. Their agents go with them.
    /// Leaving takes no session; removing someone else does.
    pub async fn remove_person(&self, actor: &Actor, id: &str, person: &str) -> Result<(), ApiError> {
        let leaving = actor.runtime.is_none() && person == actor.user;
        let user = if leaving { actor.user.as_str() } else { actor.person()? };
        let mut tx = self.db.begin().await?;
        let room = lock_room(&mut tx, id).await?;
        let mine = seat(&mut *tx, id, user).await?.ok_or_else(no_room)?;
        if person != user && mine.1 != "joined" {
            return Err(no_room());
        }
        if person != user && room.owner_user_id != user {
            return Err(ApiError::Forbidden("Only the room owner can remove people.".into()));
        }
        if person == room.owner_user_id {
            return Err(ApiError::Forbidden("The owner can't leave the room. Delete it instead.".into()));
        }
        let gone = sqlx::query("DELETE FROM agent_room_people WHERE room_id = $1 AND user_id = $2").bind(id).bind(person).execute(&mut *tx).await?.rows_affected();
        if gone == 0 {
            return Err(ApiError::NotFound("No such person in this room.".into()));
        }
        let agents: Vec<String> = sqlx::query_scalar("SELECT id FROM agent_room_members WHERE room_id = $1 AND owner_user_id = $2").bind(id).bind(person).fetch_all(&mut *tx).await?;
        drop_members(&mut tx, &agents).await?;
        tx.commit().await?;
        Ok(())
    }

    // ---------------------------------------------------------------- agents

    /// Only an agent's owner adds it. A computer adds only its own sessions.
    pub async fn add_member(&self, actor: &Actor, id: &str, body: &MemberBody) -> Result<Value, ApiError> {
        self.enter(actor, id).await?;
        let not_yours = || ApiError::Forbidden("Only an agent's owner can add it.".into());
        let picked = match (&actor.runtime, &body.runtime_id) {
            (Some(own), Some(asked)) if own != asked => return Err(not_yours()),
            (Some(own), _) => Some(own.as_str()),
            (None, asked) => asked.as_deref(),
        };
        let (address, runtime_id) = own_address(self.db, &actor.user, body.address.trim(), picked).await?.ok_or_else(not_yours)?;
        let known: Option<(String, String, Option<String>)> =
            sqlx::query_as("SELECT harness, name, bot_id FROM team_addresses WHERE runtime_id = $1 AND address_key = lower($2)").bind(&runtime_id).bind(&address).fetch_optional(self.db).await?;
        let tail = address.rsplit('/').next().unwrap_or(&address).to_string();
        let (harness, name, bot_id) = known.unwrap_or_else(|| (tail.rsplit('-').next().unwrap_or_default().to_string(), String::new(), None));
        // A bot goes by its name, a session by the end of its address.
        let display = if bot_id.is_some() && !name.is_empty() { name } else { tail };

        let mut tx = self.db.begin().await?;
        let room = lock_room(&mut tx, id).await?;
        // They may have been removed since `enter`.
        if seat(&mut *tx, id, &actor.user).await?.is_none() {
            return Err(no_room());
        }
        let existing: Option<String> =
            sqlx::query_scalar("SELECT id FROM agent_room_members WHERE room_id = $1 AND runtime_id = $2 AND address_key = lower($3)").bind(id).bind(&runtime_id).bind(&address).fetch_optional(&mut *tx).await?;
        let member_id = match existing {
            Some(member_id) => member_id,
            None => {
                let agents: i64 = sqlx::query_scalar("SELECT count(*) FROM agent_room_members WHERE room_id = $1").bind(id).fetch_one(&mut *tx).await?;
                if agents >= ROOM_MAX_AGENTS {
                    return Err(ApiError::Conflict("A room holds 20 agents.".into()));
                }
                let member_id = format!("mem_{}", Uuid::new_v4().simple());
                sqlx::query(
                    "INSERT INTO agent_room_members (id, room_id, owner_user_id, runtime_id, address, address_key, harness, display, bot_id, joined_seq, delivered_seq) \
                     VALUES ($1, $2, $3, $4, $5, lower($5), $6, $7, $8, $9, $9)",
                )
                .bind(&member_id)
                .bind(id)
                .bind(&actor.user)
                .bind(&runtime_id)
                .bind(&address)
                .bind(&harness)
                .bind(&display)
                .bind(&bot_id)
                .bind(room.last_seq)
                .execute(&mut *tx)
                .await?;
                member_id
            }
        };
        tx.commit().await?;
        let members = self.members(id).await?;
        let member = members.iter().find(|m| m.id == member_id).ok_or_else(no_room)?;
        Ok(json!({ "member": member.view() }))
    }

    pub async fn remove_member(&self, actor: &Actor, id: &str, member_id: &str) -> Result<(), ApiError> {
        let room = self.enter(actor, id).await?;
        let mut tx = self.db.begin().await?;
        lock_room(&mut tx, id).await?;
        let member: Option<(String, String)> = sqlx::query_as("SELECT owner_user_id, runtime_id FROM agent_room_members WHERE id = $1 AND room_id = $2").bind(member_id).bind(id).fetch_optional(&mut *tx).await?;
        let (owner, runtime_id) = member.ok_or_else(|| ApiError::NotFound("No such agent in this room.".into()))?;
        let allowed = match &actor.runtime {
            Some(own) => *own == runtime_id,
            None => owner == actor.user || room.owner_user_id == actor.user,
        };
        if !allowed {
            return Err(ApiError::Forbidden("Only the agent's owner or the room owner can remove it.".into()));
        }
        // The room owner takes out someone else's agent in person.
        if actor.runtime.is_none() && owner != actor.user {
            actor.person()?;
        }
        drop_members(&mut tx, &[member_id.to_string()]).await?;
        tx.commit().await?;
        Ok(())
    }

    /// End the pause. Returns the room and the computers with something to wake for.
    pub async fn resume(&self, actor: &Actor, id: &str) -> Result<(Value, BTreeSet<String>), ApiError> {
        let user = actor.person()?;
        self.enter(actor, id).await?;
        sqlx::query("UPDATE agent_rooms SET paused_at = NULL, wakes_since = now() WHERE id = $1 AND paused_at IS NOT NULL").bind(id).execute(self.db).await?;
        let computers: Vec<String> = sqlx::query_scalar(
            "SELECT DISTINCT m.runtime_id FROM agent_room_members m JOIN agent_room_receipts x ON x.member_id = m.id AND x.pending AND x.wake WHERE m.room_id = $1",
        )
        .bind(id)
        .fetch_all(self.db)
        .await?;
        Ok((self.view(id, user).await?, computers.into_iter().collect()))
    }

    // ----------------------------------------------------------------- posts

    fn cipher(&self) -> Result<&CredentialCipher, ApiError> {
        self.cipher.ok_or_else(|| ApiError::ServiceUnavailable("Rooms can't store or read posts on this server.".into()))
    }

    fn open(&self, row: &PostRow) -> Result<String, ApiError> {
        Ok(self.cipher()?.decrypt(&row.body_cipher).unwrap_or_else(|e| {
            tracing::error!(post = %row.id, "agent rooms: cannot open the stored text: {e}");
            "[This post could not be read.]".to_string()
        }))
    }

    /// `PostsResponse`. A person reads all history; an agent from when it joined.
    pub async fn posts(&self, actor: &Actor, id: &str, after: i64, member_id: Option<&str>) -> Result<Value, ApiError> {
        self.enter(actor, id).await?;
        let floor = match &actor.runtime {
            None => 0,
            Some(runtime) => {
                let member_id = member_id.ok_or_else(|| ApiError::BadRequest("`memberId` is required".into()))?;
                self.own_member(id, member_id, runtime).await?.joined_seq
            }
        };
        let rows: Vec<PostRow> = sqlx::query_as(&format!("SELECT {POST} FROM agent_room_posts WHERE room_id = $1 AND seq > $2 ORDER BY seq LIMIT {PAGE_POSTS}"))
            .bind(id)
            .bind(after.max(floor))
            .fetch_all(self.db)
            .await?;
        let older: i64 = sqlx::query_scalar("SELECT count(*) FROM agent_room_posts WHERE room_id = $1 AND seq > $2 AND seq <= $3").bind(id).bind(floor).bind(after).fetch_one(self.db).await?;
        let mut bytes = 0;
        let mut page = Vec::new();
        for row in rows {
            let text = self.open(&row)?;
            bytes += text.len();
            if bytes > PAGE_BYTES && !page.is_empty() {
                break;
            }
            page.push((row, text));
        }
        let ids: Vec<String> = page.iter().map(|(row, _)| row.id.clone()).collect();
        let mut receipts = self.receipts(&ids, true).await?;
        let last = page.last().map(|(row, _)| row.seq);
        if let (None, Some(last)) = (&actor.runtime, last) {
            sqlx::query("UPDATE agent_room_people SET read_seq = GREATEST(read_seq, $3) WHERE room_id = $1 AND user_id = $2").bind(id).bind(&actor.user).bind(last).execute(self.db).await?;
        }
        let posts: Vec<Value> = page
            .iter()
            .map(|(row, text)| {
                let mut v = row.view(text);
                v["receipts"] = json!(receipts.remove(&row.id).unwrap_or_default());
                v
            })
            .collect();
        Ok(json!({ "posts": posts, "nextAfter": last.unwrap_or(after), "olderCount": older }))
    }

    /// A member that lives on the signing computer.
    async fn own_member(&self, room: &str, member_id: &str, runtime_id: &str) -> Result<MemberRow, ApiError> {
        self.members(room)
            .await?
            .into_iter()
            .find(|m| m.id == member_id && m.runtime_id == runtime_id)
            .ok_or_else(|| ApiError::Forbidden("That agent is not on this computer.".into()))
    }

    /// `Receipt`s by post, each with the steps it went through when `trace`.
    async fn receipts(&self, posts: &[String], trace: bool) -> Result<HashMap<String, Vec<Value>>, sqlx::Error> {
        let mut steps: HashMap<(String, String), Vec<Value>> = HashMap::new();
        if trace {
            type Step = (String, String, String, String, String, DateTime<Utc>);
            // The newest steps of each receipt, oldest first.
            let rows: Vec<Step> = sqlx::query_as(
                "SELECT post_id, member_id, state, stage, note, at FROM ( \
                     SELECT t.*, row_number() OVER (PARTITION BY post_id, member_id ORDER BY id DESC) AS n FROM agent_room_receipt_trace t WHERE post_id = ANY($1)) t \
                 WHERE n <= $2 ORDER BY id",
            )
            .bind(posts)
            .bind(TRACE_MAX)
            .fetch_all(self.db)
            .await?;
            for (post, member, state, stage, note, at) in rows {
                let mut step = json!({ "state": state, "stage": stage, "at": ts(at) });
                if !note.is_empty() {
                    step["note"] = json!(note);
                }
                steps.entry((post, member)).or_default().push(step);
            }
        }
        type Row = (String, String, String, String, String, String, DateTime<Utc>);
        let rows: Vec<Row> = sqlx::query_as("SELECT post_id, member_id, state, stage, tier, note, at FROM agent_room_receipts WHERE post_id = ANY($1) ORDER BY post_id, member_id").bind(posts).fetch_all(self.db).await?;
        let mut out: HashMap<String, Vec<Value>> = HashMap::new();
        for (post, member, state, stage, tier, note, at) in rows {
            let mut receipt = json!({ "memberId": member, "state": state, "stage": stage, "tier": tier, "note": note, "at": ts(at) });
            if let Some(trace) = steps.remove(&(post.clone(), member)) {
                receipt["trace"] = json!(trace);
            }
            out.entry(post).or_default().push(receipt);
        }
        Ok(out)
    }

    /// Store a post with one receipt per member, and decide who it wakes. It is
    /// a computer's named agent's, or the person's own.
    pub async fn post(&self, actor: &Actor, id: &str, body: &PostBody) -> Result<Posted, ApiError> {
        let bad = |why: &str| ApiError::BadRequest(why.into());
        if actor.runtime.is_none() {
            actor.person()?;
        }
        self.enter(actor, id).await?;
        if body.text.trim().is_empty() || body.text.len() > MESSAGE_MAX_BYTES {
            return Err(bad("A post is 1 byte to 64 KiB of text"));
        }
        if body.idempotency_key.is_empty() || body.idempotency_key.len() > 200 {
            return Err(bad("`idempotencyKey` must be 1 to 200 characters"));
        }
        if body.mentions.len() as i64 > ROOM_MAX_AGENTS + 1 {
            return Err(bad("Too many mentions"));
        }
        let author = match (&actor.runtime, &body.member_id) {
            (None, None) => None,
            (None, Some(_)) => return Err(bad("`memberId` is only for an agent's computer")),
            (Some(_), None) => return Err(bad("`memberId` is required")),
            (Some(runtime), Some(member_id)) => Some(self.own_member(id, member_id, runtime).await?),
        };
        let sealed = self.cipher()?.encrypt(&body.text).map_err(|e| {
            tracing::error!("agent rooms: seal failed: {e}");
            ApiError::ServiceUnavailable("The post could not be stored.".into())
        })?;
        let author_key = author.as_ref().map_or_else(|| actor.user.clone(), |m| m.id.clone());
        let now = Utc::now();

        let mut tx = self.db.begin().await?;
        let room = lock_room(&mut tx, id).await?;
        let author_display: Option<String> =
            sqlx::query_scalar("SELECT display FROM agent_room_people WHERE room_id = $1 AND user_id = $2 AND status = 'joined'").bind(id).bind(&actor.user).fetch_optional(&mut *tx).await?;
        let person_display = author_display.ok_or_else(no_room)?;
        let earlier: Option<PostRow> = sqlx::query_as(&format!("SELECT {POST} FROM agent_room_posts WHERE room_id = $1 AND author_key = $2 AND idempotency_key = $3"))
            .bind(id)
            .bind(&author_key)
            .bind(&body.idempotency_key)
            .fetch_optional(&mut *tx)
            .await?;
        if let Some(row) = earlier {
            drop(tx);
            let text = self.open(&row)?;
            return Ok(Posted { answer: self.answer(&row, &text).await?, deliver: BTreeSet::new(), start: BTreeSet::new() });
        }
        // Read under the lock: nobody joins, leaves or posts until this commits.
        let members: Vec<MemberRow> = sqlx::query_as(MEMBERS).bind(id).bind(BATCH_FEATURE).bind(ONLINE_WITHIN_SECS as f64).fetch_all(&mut *tx).await?;
        let author = match author {
            None => None,
            Some(a) => Some(members.iter().find(|m| m.id == a.id).cloned().ok_or_else(|| ApiError::Forbidden("That agent is no longer in the room.".into()))?),
        };
        if body.mentions.iter().any(|m| m != EVERYONE && !members.iter().any(|x| x.id == *m)) {
            return Err(bad("A mention is not in this room"));
        }
        let everyone = body.mentions.iter().any(|m| m == EVERYONE);
        let parent: Option<i32> = match &body.reply_to {
            None => None,
            Some(parent) => {
                let depth: Option<i32> = sqlx::query_scalar("SELECT depth FROM agent_room_posts WHERE id = $1 AND room_id = $2").bind(parent).bind(id).fetch_optional(&mut *tx).await?;
                Some(depth.ok_or_else(|| bad("`replyTo` is not a post in this room"))?)
            }
        };
        let depth = match &author {
            None => 0,
            Some(a) => {
                if everyone {
                    if a.everyone_at.is_some_and(|t| now - t < Duration::minutes(AGENT_EVERYONE_MINS)) {
                        return Err(ApiError::TooManyRequests("An agent can use @everyone once per 10 minutes.".into()));
                    }
                    sqlx::query("UPDATE agent_room_members SET everyone_at = now() WHERE id = $1").bind(&a.id).execute(&mut *tx).await?;
                }
                // No replyTo: count from the post that woke it.
                let cause = a.cause_depth.filter(|_| a.cause_at.is_some_and(|t| now - t < Duration::minutes(WAKE_WINDOW_MINS)));
                parent.or(cause).unwrap_or(0).saturating_add(1)
            }
        };

        let others: Vec<&MemberRow> = members.iter().filter(|m| m.id != author_key).collect();
        let named = |m: &MemberRow| everyone || body.mentions.contains(&m.id);
        let mut is_paused = room.paused_at.is_some();
        let mut wakes: Vec<bool> = match &author {
            None => vec![true; others.len()],
            Some(_) => others.iter().map(|m| !is_paused && depth <= AGENT_DEPTH_WAKE_MAX && (AGENT_WAKE_RULE == AgentWake::All || named(m))).collect(),
        };
        let agent_wakes = if author.is_some() { wakes.iter().filter(|w| **w).count() as i64 } else { 0 };
        if agent_wakes > 0 {
            let recent: i64 = sqlx::query_scalar("SELECT COALESCE(sum(wakes), 0)::bigint FROM agent_room_wakes WHERE room_id = $1 AND at > $2")
                .bind(id)
                .bind(room.wakes_since.max(now - Duration::minutes(WAKE_WINDOW_MINS)))
                .fetch_one(&mut *tx)
                .await?;
            if recent + agent_wakes > ROOM_AGENT_WAKES {
                // This post is stored and unread; it wakes nobody.
                is_paused = true;
                wakes = vec![false; others.len()];
                sqlx::query("UPDATE agent_rooms SET paused_at = now() WHERE id = $1").bind(id).execute(&mut *tx).await?;
            } else {
                sqlx::query("INSERT INTO agent_room_wakes (room_id, wakes) VALUES ($1, $2)").bind(id).bind(agent_wakes as i32).execute(&mut *tx).await?;
            }
        }

        let row: PostRow = sqlx::query_as(&format!(
            "INSERT INTO agent_room_posts (id, room_id, seq, author_kind, author_key, author_user_id, author_display, author_member_id, author_address, body_cipher, body_bytes, \
                 mentions, reply_to, depth, idempotency_key) VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14,$15) RETURNING {POST}"
        ))
        .bind(format!("post_{}", Uuid::new_v4().simple()))
        .bind(id)
        .bind(room.last_seq + 1)
        .bind(if author.is_some() { "agent" } else { "person" })
        .bind(&author_key)
        .bind(&actor.user)
        .bind(author.as_ref().map_or(&person_display, |a| &a.display))
        .bind(author.as_ref().map(|a| &a.id))
        .bind(author.as_ref().map(|a| &a.address))
        .bind(&sealed)
        .bind(body.text.len() as i32)
        .bind(&body.mentions)
        .bind(&body.reply_to)
        .bind(depth)
        .bind(&body.idempotency_key)
        .fetch_one(&mut *tx)
        .await?;
        sqlx::query("UPDATE agent_rooms SET last_seq = $2, updated_at = now() WHERE id = $1").bind(id).bind(row.seq).execute(&mut *tx).await?;
        let notes: Vec<&str> = others
            .iter()
            .zip(&wakes)
            .map(|(m, wake)| match wake {
                _ if !m.takes_batches => NOTE_UPDATE,
                true if m.online => "Will be woken.",
                true => NOTE_KEPT,
                false if is_paused => "Not woken: the room is paused.",
                false if depth > AGENT_DEPTH_WAKE_MAX => "Not woken: too many replies since a person posted.",
                false => "Unread. Only the agents it names are woken.",
            })
            .collect();
        sqlx::query(
            "WITH made AS ( \
                 INSERT INTO agent_room_receipts (post_id, member_id, room_id, seq, note, wake, agent_wake) \
                 SELECT $1, u.member, $2, $3, u.note, u.wake, u.wake AND $4 FROM unnest($5::text[], $6::text[], $7::boolean[]) AS u(member, note, wake) \
                 RETURNING post_id, member_id, state, stage, note, at) \
             INSERT INTO agent_room_receipt_trace (post_id, member_id, state, stage, note, at) SELECT post_id, member_id, state, stage, note, at FROM made",
        )
        .bind(&row.id)
        .bind(id)
        .bind(row.seq)
        .bind(author.is_some())
        .bind(others.iter().map(|m| m.id.clone()).collect::<Vec<_>>())
        .bind(notes.iter().map(|n| n.to_string()).collect::<Vec<_>>())
        .bind(&wakes)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;

        let deliver = others.iter().zip(&wakes).filter(|(_, wake)| **wake).map(|(m, _)| m.runtime_id.clone()).collect();
        // A sleeping cloud computer costs its owner money: only a person naming the agent starts it.
        let start = others.iter().filter(|m| author.is_none() && !m.online && m.takes_batches && body.mentions.contains(&m.id)).map(|m| m.runtime_id.clone()).collect();
        Ok(Posted { answer: self.answer(&row, &body.text).await?, deliver, start })
    }

    /// `CreatePostResponse`.
    async fn answer(&self, row: &PostRow, text: &str) -> Result<Value, ApiError> {
        let receipts = self.receipts(std::slice::from_ref(&row.id), false).await?.remove(&row.id).unwrap_or_default();
        Ok(json!({ "post": row.view(text), "receipts": receipts }))
    }

    /// Cancel one member's kept copy of a post; the post and the other copies
    /// stay. Returns its `Receipt`. Once a computer may have it, it is too late.
    pub async fn cancel_receipt(&self, actor: &Actor, id: &str, post_id: &str, member_id: &str) -> Result<Value, ApiError> {
        let user = actor.person()?;
        let room = self.enter(actor, id).await?;
        let found: Option<(String, bool)> = sqlx::query_as(
            "SELECT p.author_user_id, x.pending FROM agent_room_posts p JOIN agent_room_receipts x ON x.post_id = p.id AND x.member_id = $3 WHERE p.id = $1 AND p.room_id = $2",
        )
        .bind(post_id)
        .bind(id)
        .bind(member_id)
        .fetch_optional(self.db)
        .await?;
        let (author, pending) = found.ok_or_else(|| ApiError::NotFound("No such receipt.".into()))?;
        if author != user && room.owner_user_id != user {
            return Err(ApiError::Forbidden("Only the post's author or the room owner can cancel it.".into()));
        }
        let mut tx = self.db.begin().await?;
        let ended = end_receipts(&mut tx, Which::One(post_id, member_id), "cancelled", "Cancelled.").await?;
        tx.commit().await?;
        if ended == 0 {
            let why = if pending { "It is already being delivered, so it can't be cancelled." } else { "It is already finished, so it can't be cancelled." };
            return Err(ApiError::Conflict(why.into()));
        }
        let receipts = self.receipts(&[post_id.to_string()], true).await?.remove(post_id).unwrap_or_default();
        receipts.into_iter().find(|r| r["memberId"] == member_id).ok_or_else(|| ApiError::NotFound("No such receipt.".into()))
    }

    pub async fn delete_post(&self, actor: &Actor, id: &str, post_id: &str) -> Result<(), ApiError> {
        let user = actor.person()?;
        let room = self.enter(actor, id).await?;
        let author: Option<String> = sqlx::query_scalar("SELECT author_user_id FROM agent_room_posts WHERE id = $1 AND room_id = $2").bind(post_id).bind(id).fetch_optional(self.db).await?;
        let author = author.ok_or_else(|| ApiError::NotFound("No such post.".into()))?;
        if author != user && room.owner_user_id != user {
            return Err(ApiError::Forbidden("Only its author or the room owner can delete a post.".into()));
        }
        sqlx::query("DELETE FROM agent_room_posts WHERE id = $1").bind(post_id).execute(self.db).await?;
        Ok(())
    }
}

#[cfg(test)]
#[path = "agent_rooms_tests.rs"]
mod tests;
