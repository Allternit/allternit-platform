//! The cowork Tasks board, served by allternit-api under `/api/factory`.
//!
//! Cowork tasks are nodes in the signed-in user's standing Tasks DAGs, kept
//! in this process's Factory ledger (`cowork_nodes`). Like approvals, these
//! routes are owned here, not proxied to the engine, because the tasks live
//! with the account (web, phone and Desktop all read the same list):
//!
//! * `GET /api/factory/tasks/board?workspace=<id>` → `Board` (the engine's
//!   board over the Tasks DAG; an empty workspace is the personal list)
//! * `GET /api/factory/tasks/nodes/:nodeId` → `NodePage`
//!
//! Team board (vendor bot cards step 11, contract 4e), same file, same board:
//!
//! * `GET …/board?view=board | needs_you | by_bot`: the board plus per-card
//!   `owner`, `botsMayPickUp`, `blocked`, `needsYou`, `runtimeSessionId`,
//!   `files`, `chain`; `columns[]` and `viewer` are added.
//! * `POST …/nodes/:node/{claim,move,tag,release,hold,review,report}` and
//!   `POST|PATCH …/chains/:chain/{pause,resume}` wire step 10's `task_chain`
//!   and `cowork_nodes` functions. Release, hold, review, pause, resume and
//!   the limit are the owner's own button: an outside client, an API key or a
//!   bot gets 403 `human_only`. Only a person moves a task to Done; a
//!   non-person move goes through `bot_move`, which refuses it.
//! * `review` is new (4e lists it only as `board_act review`): `{ decision:
//!   "approve" | "changes", note? }` on a task In review; approve closes it.
//!
//! Static routes, so they win over the `/api/factory/*rest` engine proxy.

use std::sync::Arc;

use allternit_factory_engine::workspace::node_page;
use axum::extract::{Path, Query, State};
use axum::http::HeaderMap;
use axum::response::{IntoResponse, Response};
use axum::extract::Extension;
use axum::http::StatusCode;
use axum::routing::{get, patch, post};
use axum::{Json, Router};
use rusqlite::{params, OptionalExtension};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::auth::{get_user, AuthUser};
use crate::cowork_nodes::{self, ClaimOwner, CoworkError};
use crate::mcp_board_tools as tools;
use crate::task_chain;
use crate::AppState;

pub fn router() -> Router<Arc<AppState>> {
    Router::new()
        .route("/factory/tasks/board", get(board_h))
        .route("/factory/tasks/nodes/:node", get(node_h))
        .route("/factory/tasks/nodes/:node/claim", post(claim_h))
        .route("/factory/tasks/nodes/:node/move", post(move_h))
        .route("/factory/tasks/nodes/:node/tag", post(tag_h))
        .route("/factory/tasks/nodes/:node/release", post(release_h))
        .route("/factory/tasks/nodes/:node/hold", post(hold_h))
        .route("/factory/tasks/nodes/:node/review", post(review_h))
        .route("/factory/tasks/nodes/:node/report", post(report_h))
        .route("/factory/tasks/chains/:chain/pause", post(pause_h))
        .route("/factory/tasks/chains/:chain/resume", post(resume_h))
        .route("/factory/tasks/chains/:chain", patch(limit_h))
}

fn unauthorized() -> Response {
    let e = CoworkError::usage("sign in to see your tasks", "Sign in, then try again.");
    (axum::http::StatusCode::UNAUTHORIZED, Json(e.body())).into_response()
}

fn err(e: CoworkError) -> Response {
    (e.http_status(), Json(e.body())).into_response()
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct BoardQuery {
    workspace: Option<String>,
    view: Option<String>,
}

async fn board_h(State(state): State<Arc<AppState>>, Query(q): Query<BoardQuery>, headers: HeaderMap, oauth: Option<Extension<crate::auth::OAuthAccessToken>>, cred: Option<Extension<crate::enterprise_auth::CredentialContext>>) -> Response {
    let Some(user) = get_user(&headers) else { return unauthorized() };
    let view = q.view.as_deref().unwrap_or("board");
    if !matches!(view, "board" | "needs_you" | "by_bot") {
        return fail(StatusCode::BAD_REQUEST, "bad_view", "view is board, needs_you or by_bot.");
    }
    let events = match cowork_nodes::ledger_events(&state.rails).await {
        Ok(e) => e,
        Err(e) => return err(e),
    };
    let ws = q.workspace.as_deref().unwrap_or("");
    let base = match cowork_nodes::tasks_board(&state.rails, &events, &user.user_id, ws) {
        Ok(b) => b,
        Err(e) => return err(e),
    };
    let human = is_human(&state, &headers, &user, oauth.is_some(), cred.is_some()).await;
    Json(build_view(&state.db, &events, &user.user_id, ws, base, view, human)).into_response()
}

async fn node_h(State(state): State<Arc<AppState>>, Path(node): Path<String>, headers: HeaderMap) -> Response {
    let Some(user) = get_user(&headers) else { return unauthorized() };
    let events = match cowork_nodes::ledger_events(&state.rails).await {
        Ok(e) => e,
        Err(e) => return err(e),
    };
    let task_id = node.strip_prefix("task-").unwrap_or(&node);
    let Some((dag, _)) = cowork_nodes::find(&events, &user.user_id, task_id) else {
        return err(CoworkError::not_found(format!("task node {node} not found")));
    };
    match node_page::build(&state.rails.root_dir, &events, &dag, &cowork_nodes::node_id(task_id)) {
        Ok(p) => Json(p).into_response(),
        Err(e) => err(CoworkError::not_found(e.to_string())),
    }
}

// ─── Cards ───────────────────────────────────────────────────────────────────

fn fail(status: StatusCode, code: &str, message: &str) -> Response {
    (status, Json(json!({ "error": code, "message": message }))).into_response()
}

/// A person (the owner's app), as opposed to an outside client, an API key or a bot.
async fn is_human(state: &AppState, headers: &HeaderMap, user: &AuthUser, oauth: bool, cred: bool) -> bool {
    crate::runtime_session_gateway::human_gate(state, headers, user, oauth, cred).await.is_ok()
}

fn human_only() -> Response {
    fail(StatusCode::FORBIDDEN, crate::runtime_session_gateway::HUMAN_ONLY, "Only you can do that, from an Allternit app. Outside apps, API keys and bots cannot.")
}

/// The column a task shows in. Cancelled and failed tasks sit in Done and In
/// review (a failed one needs a look); blocked and needs-you are badges.
pub fn column_of(node: &allternit_factory_engine::work::DagNode) -> &'static str {
    use cowork_nodes::TaskStatus as S;
    match cowork_nodes::task_status_of(node) {
        S::Backlog => "backlog",
        S::Todo => "todo",
        S::InProgress => "in-progress",
        S::InReview | S::Failed => "in-review",
        S::Done | S::Cancelled => "done",
    }
}

/// Why a task needs the owner, from the same node facts that write its Needs
/// you items (`{ kind, ref }`): a hop-limit stop, a held hand-off, a bot asking
/// approval, a task a bot proposed, or a task In review.
pub fn needs_you_of(node: &allternit_factory_engine::work::DagNode) -> Option<Value> {
    let st = |k: &str| cowork_nodes::state_of(node, k);
    let chain = task_chain::chain_of(node);
    match st("blocked_reason") {
        Some("hop_limit") => return Some(json!({ "kind": "hop_limit", "ref": chain.id })),
        Some("injection_hold") => return Some(json!({ "kind": "handoff_held", "ref": chain.id })),
        _ => {}
    }
    let column = column_of(node);
    if column == "done" {
        return None;
    }
    if st("report_status") == Some("needs_approval") {
        return Some(json!({ "kind": "approval", "ref": st("claim_owner_id") }));
    }
    if st("proposed_by").is_some() && !cowork_nodes::bots_may_pick_up(node) && column == "backlog" {
        return Some(json!({ "kind": "proposed", "ref": st("proposed_by") }));
    }
    if column == "in-review" {
        return Some(json!({ "kind": "review", "ref": node.node_id }));
    }
    None
}

/// The 4e per-card fields for one task node.
pub fn card_extras(db: &crate::db::DbHandle, owner: &str, node: &allternit_factory_engine::work::DagNode) -> Value {
    let st = |k: &str| cowork_nodes::state_of(node, k);
    let claim = st("claim_owner_id");
    let owner_json = claim.map(|id| json!({ "kind": st("claim_owner_kind").unwrap_or("bot"), "id": id, "name": st("claim_owner_name").unwrap_or(id) }));
    let runtime = claim.filter(|_| st("claim_owner_kind").unwrap_or("bot") == "bot").and_then(|id| tools::card_for_bot(db, owner, id));
    let why = needs_you_of(node);
    let chain = task_chain::chain_of(node);
    json!({
        "taskId": node.node_id.trim_start_matches("task-"),
        "column": column_of(node),
        "owner": owner_json,
        "botsMayPickUp": cowork_nodes::bots_may_pick_up(node),
        "blocked": cowork_nodes::blocked_of(node).map(|(reason, note)| json!({ "reason": reason, "note": note })),
        "needsYou": why.is_some(),
        "needsYouWhy": why,
        "runtimeSessionId": runtime,
        "files": cowork_nodes::files_of(node).iter().map(|f| json!({ "fileId": f["fileId"], "name": f["name"], "size": f["size"], "mime": f["mime"] })).collect::<Vec<_>>(),
        "chain": chain.id.as_ref().map(|_| chain.json()),
    })
}

fn merge(card: &mut Value, extras: Value) {
    if let (Some(c), Some(e)) = (card.as_object_mut(), extras.as_object()) {
        for (k, v) in e {
            c.insert(k.clone(), v.clone());
        }
    }
}

const COLUMNS: [(&str, &str); 5] = [("backlog", "Backlog"), ("todo", "To do"), ("in-progress", "In progress"), ("in-review", "In review"), ("done", "Done")];

/// The board in one of its three views. Every card appears once per view:
/// the cards are the board's own nodes, each placed in one column, one Needs
/// you list or one bot group.
pub fn build_view(db: &crate::db::DbHandle, events: &[allternit_factory_engine::core::types::AllternitEvent], owner: &str, workspace: &str, mut base: Value, view: &str, human: bool) -> Value {
    let nodes: std::collections::HashMap<String, allternit_factory_engine::work::DagNode> =
        cowork_nodes::user_task_nodes(events, owner, Some(workspace)).into_iter().map(|(_, n)| (n.node_id.clone(), n)).collect();
    let mut cards: Vec<Value> = vec![];
    if let Some(waves) = base["waves"].as_array_mut() {
        for w in waves {
            if let Some(list) = w["nodes"].as_array_mut() {
                for c in list {
                    if let Some(n) = c["nodeId"].as_str().and_then(|id| nodes.get(id)) {
                        let extras = card_extras(db, owner, n);
                        merge(c, extras);
                    }
                    cards.push(c.clone());
                }
            }
        }
    }
    let viewer = json!({ "isOwner": true, "canReview": human, "canPause": human, "canRelease": human });
    match view {
        "needs_you" => {
            let mut hot: Vec<Value> = cards.into_iter().filter(|c| c["needsYou"] == true).collect();
            let updated = |c: &Value| nodes.get(c["nodeId"].as_str().unwrap_or_default()).and_then(|n| n.updated_at.clone()).unwrap_or_default();
            hot.sort_by(|a, b| updated(b).cmp(&updated(a)));
            json!({ "view": "needs_you", "cards": hot, "viewer": viewer })
        }
        "by_bot" => {
            let mut bots: Vec<Value> = vec![];
            let mut unassigned: Vec<Value> = vec![];
            for c in cards {
                let Some(id) = c["owner"]["id"].as_str().map(str::to_string) else {
                    unassigned.push(c);
                    continue;
                };
                match bots.iter_mut().find(|b| b["botId"] == id.as_str()) {
                    Some(b) => b["cards"].as_array_mut().unwrap().push(c),
                    None => bots.push(json!({
                        "botId": id, "name": c["owner"]["name"], "kind": bot_kind(db, owner, &id),
                        "runtimeSessionId": c["runtimeSessionId"], "state": "idle", "cards": [c],
                    })),
                }
            }
            for b in &mut bots {
                let working = b["cards"].as_array().is_some_and(|l| l.iter().any(|c| c["column"] == "in-progress"));
                b["state"] = json!(if working { "working" } else { "idle" });
            }
            json!({ "view": "by_bot", "bots": bots, "unassigned": unassigned, "viewer": viewer })
        }
        _ => {
            let columns: Vec<Value> = COLUMNS
                .iter()
                .map(|(id, label)| json!({ "id": id, "label": label, "cards": cards.iter().filter(|c| c["column"] == *id).cloned().collect::<Vec<_>>() }))
                .collect();
            base["columns"] = Value::Array(columns);
            base["viewer"] = viewer;
            base["view"] = json!("board");
            base
        }
    }
}

fn bot_kind(db: &crate::db::DbHandle, owner: &str, bot_id: &str) -> &'static str {
    if bot_id == "runtime-session" {
        return "runtime";
    }
    let vendor = db
        .connect()
        .ok()
        .and_then(|c| c.query_row("SELECT 1 FROM bot_execution_bindings WHERE owner = ?1 AND bot_id = ?2 AND type = 'vendor'", params![owner, bot_id], |r| r.get::<_, i64>(0)).optional().ok().flatten())
        .is_some();
    if vendor {
        "vendor"
    } else {
        "allternit"
    }
}

/// One task as a board card (the answer of claim, move, release, review).
async fn card_answer(state: &AppState, user: &str, task_id: &str) -> Response {
    let events = match cowork_nodes::ledger_events(&state.rails).await {
        Ok(e) => e,
        Err(e) => return err(e),
    };
    let Some((dag, node)) = cowork_nodes::find(&events, user, task_id) else {
        return err(CoworkError::not_found(format!("task {task_id} not found")));
    };
    let mut card = json!({ "dagId": dag, "nodeId": node.node_id, "title": node.title, "status": node.status });
    merge(&mut card, card_extras(&state.db, user, &node));
    Json(json!({ "card": card })).into_response()
}

// ─── Routes ──────────────────────────────────────────────────────────────────

fn task_of_node(node: &str) -> &str {
    node.strip_prefix("task-").unwrap_or(node)
}

macro_rules! user_or_401 {
    ($headers:expr) => {
        match get_user($headers) {
            Some(u) => u,
            None => return unauthorized(),
        }
    };
}

type OAuth = Option<Extension<crate::auth::OAuthAccessToken>>;
type Cred = Option<Extension<crate::enterprise_auth::CredentialContext>>;

/// Owner-only gate for the buttons: `Err` is the 403 answer.
async fn owner_only(state: &AppState, headers: &HeaderMap, user: &AuthUser, oauth: &OAuth, cred: &Cred) -> Result<(), Response> {
    if is_human(state, headers, user, oauth.is_some(), cred.is_some()).await {
        Ok(())
    } else {
        Err(human_only())
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ClaimBody {
    agent_id: String,
}

async fn claim_h(State(state): State<Arc<AppState>>, Path(node): Path<String>, headers: HeaderMap, Json(b): Json<ClaimBody>) -> Response {
    let user = user_or_401!(&headers);
    let task = task_of_node(&node);
    let name: Option<String> = state.db.connect().ok().and_then(|c| c.query_row("SELECT name FROM agents WHERE id = ?1 AND user_id = ?2", params![b.agent_id, user.user_id], |r| r.get(0)).optional().ok().flatten());
    let Some(name) = name else { return fail(StatusCode::NOT_FOUND, "bot_not_found", "That bot is not one of yours.") };
    let who = ClaimOwner { kind: "bot".into(), id: b.agent_id, name };
    match cowork_nodes::claim_task(&state.rails, &user.user_id, task, &who).await {
        Ok(Ok(_)) => card_answer(&state, &user.user_id, task).await,
        Ok(Err(held)) => (StatusCode::CONFLICT, Json(json!({ "error": "already_claimed", "message": format!("Already claimed by {}.", held.name), "owner": held.json() }))).into_response(),
        Err(e) => err(e),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct MoveBody {
    column: String,
    #[serde(default)]
    note: Option<String>,
}

async fn move_h(State(state): State<Arc<AppState>>, Path(node): Path<String>, headers: HeaderMap, oauth: OAuth, cred: Cred, Json(b): Json<MoveBody>) -> Response {
    let user = user_or_401!(&headers);
    let task = task_of_node(&node);
    // Only a person moves a task to Done; anyone else goes through bot_move, which refuses it.
    let moved = if is_human(&state, &headers, &user, oauth.is_some(), cred.is_some()).await {
        cowork_nodes::owner_move(&state.rails, &user.user_id, task, &b.column).await
    } else {
        cowork_nodes::bot_move(&state.rails, &user.user_id, task, &b.column).await
    };
    if let Err(e) = moved {
        return err(e);
    }
    if let Some(note) = b.note.as_deref().filter(|n| !n.trim().is_empty()) {
        let _ = cowork_nodes::add_comment(&state.rails, &user.user_id, task, "owner", note).await;
    }
    card_answer(&state, &user.user_id, task).await
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct TagBody {
    agent_id: String,
    note: String,
}

/// The tagging side of a route call: the task's holder, else the owner's own session.
fn route_actor(state: &AppState, user: &str, node: &allternit_factory_engine::work::DagNode) -> tools::Actor {
    match cowork_nodes::state_of(node, "claim_owner_id") {
        Some(bot) => tools::actor_for(&state.db, user, bot),
        None => tools::Actor { owner: user.into(), bot_id: "runtime-session".into(), bot_name: "You".into(), card: None, may_act: true },
    }
}

async fn tag_h(State(state): State<Arc<AppState>>, Path(node): Path<String>, headers: HeaderMap, Json(b): Json<TagBody>) -> Response {
    let user = user_or_401!(&headers);
    let task = task_of_node(&node);
    let events = match cowork_nodes::ledger_events(&state.rails).await {
        Ok(e) => e,
        Err(e) => return err(e),
    };
    let Some((_, n)) = cowork_nodes::find(&events, &user.user_id, task) else { return err(CoworkError::not_found(format!("task {node} not found"))) };
    let actor = route_actor(&state, &user.user_id, &n);
    let card = task_chain::CardWaker { db: state.db.clone() };
    let turn = tools::LiveTurn { state: state.clone() };
    let waker = tools::BoardWaker { card: &card, turn: &turn };
    let env = tools::Env { rails: &state.rails, db: &state.db, waker: &waker };
    match tools::tag(&env, &actor, task, &b.agent_id, &b.note).await {
        Ok(v) => (StatusCode::ACCEPTED, Json(v)).into_response(),
        Err(m) => fail(StatusCode::BAD_REQUEST, "tag_failed", &m),
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ReleaseBody {
    bots_may_pick_up: bool,
}

async fn release_h(State(state): State<Arc<AppState>>, Path(node): Path<String>, headers: HeaderMap, oauth: OAuth, cred: Cred, Json(b): Json<ReleaseBody>) -> Response {
    let user = user_or_401!(&headers);
    if let Err(r) = owner_only(&state, &headers, &user, &oauth, &cred).await {
        return r;
    }
    match cowork_nodes::release_task(&state.rails, &user.user_id, task_of_node(&node), b.bots_may_pick_up).await {
        Ok(_) => card_answer(&state, &user.user_id, task_of_node(&node)).await,
        Err(e) => err(e),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct HoldBody {
    held: bool,
    #[serde(default)]
    note: Option<String>,
}

/// The owner puts a hold on a task (blocked, reason `owner`) or lifts any hold.
async fn hold_h(State(state): State<Arc<AppState>>, Path(node): Path<String>, headers: HeaderMap, oauth: OAuth, cred: Cred, Json(b): Json<HoldBody>) -> Response {
    let user = user_or_401!(&headers);
    if let Err(r) = owner_only(&state, &headers, &user, &oauth, &cred).await {
        return r;
    }
    let task = task_of_node(&node);
    let hold = b.held.then(|| b.note.clone().unwrap_or_default());
    match cowork_nodes::set_hold(&state.rails, &user.user_id, task, hold.as_deref()).await {
        Ok(_) => card_answer(&state, &user.user_id, task).await,
        Err(e) => err(e),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ReviewBody {
    decision: String,
    #[serde(default)]
    note: Option<String>,
}

/// The owner's review of a task In review: `approve` closes it (the only way a
/// task reaches Done), `changes` sends it back to In progress with the note.
async fn review_h(State(state): State<Arc<AppState>>, Path(node): Path<String>, headers: HeaderMap, oauth: OAuth, cred: Cred, Json(b): Json<ReviewBody>) -> Response {
    let user = user_or_401!(&headers);
    if let Err(r) = owner_only(&state, &headers, &user, &oauth, &cred).await {
        return r;
    }
    let task = task_of_node(&node);
    let events = match cowork_nodes::ledger_events(&state.rails).await {
        Ok(e) => e,
        Err(e) => return err(e),
    };
    let Some((_, n)) = cowork_nodes::find(&events, &user.user_id, task) else { return err(CoworkError::not_found(format!("task {node} not found"))) };
    if column_of(&n) != "in-review" {
        return fail(StatusCode::CONFLICT, "not_in_review", "Only a task In review can be reviewed.");
    }
    let target = match b.decision.as_str() {
        "approve" => "done",
        "changes" => "in-progress",
        _ => return fail(StatusCode::BAD_REQUEST, "bad_decision", "decision is approve or changes."),
    };
    if let Err(e) = cowork_nodes::owner_move(&state.rails, &user.user_id, task, target).await {
        return err(e);
    }
    let _ = cowork_nodes::set_task_states(&state.rails, &user.user_id, task, &[("report_status", String::new())]).await;
    if let Some(note) = b.note.as_deref().filter(|n| !n.trim().is_empty()) {
        let _ = cowork_nodes::add_comment(&state.rails, &user.user_id, task, "owner", note).await;
    }
    card_answer(&state, &user.user_id, task).await
}

/// A bot's `report_result` through the owner's route (strict shape; a bad
/// shape is 400 and writes nothing; a flagged one is held).
async fn report_h(State(state): State<Arc<AppState>>, Path(node): Path<String>, headers: HeaderMap, Json(body): Json<Value>) -> Response {
    let user = user_or_401!(&headers);
    let task = task_of_node(&node);
    let events = match cowork_nodes::ledger_events(&state.rails).await {
        Ok(e) => e,
        Err(e) => return err(e),
    };
    let Some((_, n)) = cowork_nodes::find(&events, &user.user_id, task) else { return err(CoworkError::not_found(format!("task {node} not found"))) };
    if body["taskId"].as_str().map(task_of_node) != Some(task) {
        return fail(StatusCode::BAD_REQUEST, "invalid_report", "taskId must be the task in the path.");
    }
    let actor = route_actor(&state, &user.user_id, &n);
    let card = task_chain::CardWaker { db: state.db.clone() };
    let turn = tools::LiveTurn { state: state.clone() };
    let waker = tools::BoardWaker { card: &card, turn: &turn };
    let env = tools::Env { rails: &state.rails, db: &state.db, waker: &waker };
    match tools::call(&env, &actor, "report_result", &body).await {
        Ok(v) => Json(v).into_response(),
        Err(m) => fail(StatusCode::BAD_REQUEST, "invalid_report", &m),
    }
}

/// Task ids whose chain is `chain`.
fn chain_tasks(events: &[allternit_factory_engine::core::types::AllternitEvent], user: &str, chain: &str) -> Vec<String> {
    cowork_nodes::user_task_nodes(events, user, None)
        .into_iter()
        .filter(|(_, n)| cowork_nodes::state_of(n, "chain_id") == Some(chain))
        .map(|(_, n)| n.node_id.trim_start_matches("task-").to_string())
        .collect()
}

async fn set_chain_paused(state: Arc<AppState>, chain: String, headers: HeaderMap, oauth: OAuth, cred: Cred, paused: bool) -> Response {
    let user = user_or_401!(&headers);
    if let Err(r) = owner_only(&state, &headers, &user, &oauth, &cred).await {
        return r;
    }
    let events = match cowork_nodes::ledger_events(&state.rails).await {
        Ok(e) => e,
        Err(e) => return err(e),
    };
    let tasks = chain_tasks(&events, &user.user_id, &chain);
    if tasks.is_empty() {
        return fail(StatusCode::NOT_FOUND, "chain_not_found", "No such chain.");
    }
    let mut last = Value::Null;
    for t in &tasks {
        match task_chain::set_paused(&state.rails, &state.db, &user.user_id, t, paused).await {
            Ok(v) => last = v,
            Err(e) => return fail(StatusCode::BAD_REQUEST, e.code, &e.message),
        }
    }
    Json(json!({ "chain": last["chain"], "droppedWakes": last["droppedWakes"] })).into_response()
}

async fn pause_h(State(state): State<Arc<AppState>>, Path(chain): Path<String>, headers: HeaderMap, oauth: OAuth, cred: Cred) -> Response {
    set_chain_paused(state, chain, headers, oauth, cred, true).await
}

async fn resume_h(State(state): State<Arc<AppState>>, Path(chain): Path<String>, headers: HeaderMap, oauth: OAuth, cred: Cred) -> Response {
    set_chain_paused(state, chain, headers, oauth, cred, false).await
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LimitBody {
    limit: i64,
}

/// Owner raises or lowers a chain's hop limit; a hop-limit stop lifts when the new limit is above the hops used.
async fn limit_h(State(state): State<Arc<AppState>>, Path(chain): Path<String>, headers: HeaderMap, oauth: OAuth, cred: Cred, Json(b): Json<LimitBody>) -> Response {
    let user = user_or_401!(&headers);
    if let Err(r) = owner_only(&state, &headers, &user, &oauth, &cred).await {
        return r;
    }
    if !(1..=100).contains(&b.limit) {
        return fail(StatusCode::BAD_REQUEST, "bad_limit", "limit is 1 to 100.");
    }
    let events = match cowork_nodes::ledger_events(&state.rails).await {
        Ok(e) => e,
        Err(e) => return err(e),
    };
    let tasks = chain_tasks(&events, &user.user_id, &chain);
    if tasks.is_empty() {
        return fail(StatusCode::NOT_FOUND, "chain_not_found", "No such chain.");
    }
    let mut last = Value::Null;
    for t in &tasks {
        match cowork_nodes::set_task_states(&state.rails, &user.user_id, t, &[("chain_limit", b.limit.to_string())]).await {
            Ok((_, n)) => {
                let c = task_chain::chain_of(&n);
                if cowork_nodes::state_of(&n, "blocked_reason") == Some("hop_limit") && b.limit > c.hops {
                    let _ = cowork_nodes::set_hold(&state.rails, &user.user_id, t, None).await;
                }
                last = c.json();
            }
            Err(e) => return err(e),
        }
    }
    Json(json!({ "chain": last })).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use axum::http::Request;
    use tower::ServiceExt;

    async fn setup() -> Arc<AppState> {
        let dir = std::env::temp_dir().join(format!("allternit-board-routes-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let state = crate::test_helpers::app_state(&dir).await;
        allternit_factory_engine::policy::inject_policy(&state.rails.root_dir, &state.rails.ledger, None, "gateway").await.unwrap();
        state
            .db
            .connect()
            .unwrap()
            .execute("INSERT INTO agents (id, user_id, name, model, provider, is_bot, config) VALUES ('bot-a', 'user-a', 'Duet', 'm', 'p', 1, '{}')", [])
            .unwrap();
        state
    }

    async fn task(state: &AppState, id: &str) {
        let f = cowork_nodes::TaskFields { title: Some(format!("Task {id}")), ..Default::default() };
        cowork_nodes::create(&state.rails, "user-a", "", id, &f, false).await.unwrap();
    }

    /// `machine` = an API key caller (not a person).
    async fn call(state: &Arc<AppState>, machine: bool, method: &str, path: &str, body: Option<Value>) -> (StatusCode, Value) {
        let app = Router::new().nest("/api", router()).with_state(state.clone());
        let mut b = Request::builder().method(method).uri(path).header("content-type", "application/json").header("x-allternit-user-id", "user-a");
        if machine {
            b = b.extension(crate::enterprise_auth::CredentialContext { credential_id: "k1".into(), kind: "access", scopes: vec!["*".into()] });
        }
        let resp = app.oneshot(b.body(body.map(|v| Body::from(v.to_string())).unwrap_or_else(Body::empty)).unwrap()).await.unwrap();
        let status = resp.status();
        let bytes = axum::body::to_bytes(resp.into_body(), 1 << 20).await.unwrap();
        (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
    }

    fn count(v: &Value, id: &str) -> usize {
        match v {
            Value::Object(m) => usize::from(m.get("taskId").and_then(Value::as_str) == Some(id)) + m.values().map(|x| count(x, id)).sum::<usize>(),
            Value::Array(a) => a.iter().map(|x| count(x, id)).sum(),
            _ => 0,
        }
    }

    #[tokio::test]
    async fn a_card_appears_once_per_view() {
        let st = setup().await;
        for id in ["t-1", "t-2", "t-3"] {
            task(&st, id).await;
        }
        let (s, _) = call(&st, false, "POST", "/api/factory/tasks/nodes/task-t-1/claim", Some(json!({ "agentId": "bot-a" }))).await;
        assert_eq!(s, StatusCode::OK);
        cowork_nodes::bot_move(&st.rails, "user-a", "t-1", "in-progress").await.unwrap();
        cowork_nodes::bot_move(&st.rails, "user-a", "t-2", "in-review").await.unwrap();

        let (_, board) = call(&st, false, "GET", "/api/factory/tasks/board", None).await;
        assert_eq!(board["columns"].as_array().unwrap().len(), 5);
        for id in ["t-1", "t-2", "t-3"] {
            let cols: usize = board["columns"].as_array().unwrap().iter().map(|c| count(&c["cards"], id)).sum();
            assert_eq!(cols, 1, "{id} once across the columns");
        }
        let in_review = board["columns"].as_array().unwrap().iter().find(|c| c["id"] == "in-review").unwrap();
        assert_eq!(count(&in_review["cards"], "t-2"), 1);

        let (_, needs) = call(&st, false, "GET", "/api/factory/tasks/board?view=needs_you", None).await;
        assert_eq!((count(&needs, "t-2"), count(&needs, "t-1"), count(&needs, "t-3")), (1, 0, 0), "only the task In review needs the owner");
        assert_eq!(needs["cards"][0]["needsYouWhy"]["kind"], "review");

        let (_, by_bot) = call(&st, false, "GET", "/api/factory/tasks/board?view=by_bot", None).await;
        assert_eq!(by_bot["bots"].as_array().unwrap().len(), 1);
        assert_eq!(by_bot["bots"][0]["botId"], "bot-a");
        assert_eq!((count(&by_bot["bots"], "t-1"), count(&by_bot["unassigned"], "t-2"), count(&by_bot["unassigned"], "t-3"), count(&by_bot, "t-1")), (1, 1, 1, 1));
    }

    #[tokio::test]
    async fn review_is_owner_only_and_a_bot_move_never_closes() {
        let st = setup().await;
        task(&st, "t-9").await;
        cowork_nodes::bot_move(&st.rails, "user-a", "t-9", "in-review").await.unwrap();
        let path = "/api/factory/tasks/nodes/task-t-9/review";
        // An API key (not a person) is refused, and nothing changes.
        let (s, out) = call(&st, true, "POST", path, Some(json!({ "decision": "approve" }))).await;
        assert_eq!((s, out["error"].as_str()), (StatusCode::FORBIDDEN, Some("human_only")), "{out}");
        let (s, _) = call(&st, true, "POST", "/api/factory/tasks/nodes/task-t-9/move", Some(json!({ "column": "done" }))).await;
        assert!(!s.is_success(), "a non-person move to Done is refused");
        let (_, node) = cowork_nodes::find(&cowork_nodes::ledger_events(&st.rails).await.unwrap(), "user-a", "t-9").unwrap();
        assert_eq!(cowork_nodes::task_status_of(&node), cowork_nodes::TaskStatus::InReview);
        // The owner's own session reviews: changes sends it back, approve closes it.
        let (s, out) = call(&st, false, "POST", path, Some(json!({ "decision": "changes", "note": "Add the chart" }))).await;
        assert_eq!((s, out["card"]["column"].as_str()), (StatusCode::OK, Some("in-progress")), "{out}");
        let (s, out) = call(&st, false, "POST", path, Some(json!({ "decision": "approve" }))).await;
        assert_eq!(s, StatusCode::CONFLICT, "not In review any more: {out}");
        cowork_nodes::bot_move(&st.rails, "user-a", "t-9", "in-review").await.unwrap();
        let (s, out) = call(&st, false, "POST", path, Some(json!({ "decision": "approve" }))).await;
        assert_eq!((s, out["card"]["column"].as_str()), (StatusCode::OK, Some("done")), "{out}");
    }
}
