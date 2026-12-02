//! Projects G1: actions Al proposes in the project chat ("merge these PRs",
//! "watch this").
//!
//! - A pending action is one durable `cowork_approvals` row (`source` =
//!   `project:merge` | `project:watch`, PLAN decision 2), linked to the kernel
//!   through `authority/adapters/cowork.rs`, plus one coordinator message
//!   (`kind: "action"`) that carries the card. Released inboxes read
//!   `source = 'gizzi-permission'` only, so these rows stay out of them, and the
//!   generic `POST /cowork/approvals` refuses them (`decide_in_project`).
//! - Row content: `{title, projectId, type, messageId, state, createdAt, merge?,
//!   watch?, result?, reask?, reasked?}`. `merge.prs` is what Al proposed
//!   (repo, number, headSha, checks).
//! - "These PRs" are the open `bot_thread_prs` rows of this project's threads
//!   (PLAN decision 4). No GitHub list call.
//! - Approve, deny and merge-requests are person only (`InteractiveOwner`, 403
//!   `person_required`). A decision made in the kernel inbox runs the same path
//!   ([`decide_from_kernel`], called by `cowork::write_back`).
//! - Merge runs one PR at a time: a fresh `CiService::snapshot`; a moved head,
//!   a non-green check, a draft or an unmergeable PR is skipped; otherwise
//!   `prepare` then `execute`. The only `pulls/{n}/merge` call stays in
//!   `github_ci.rs`. A skipped PR gets a new pending card when it turns green
//!   ([`on_pr_green`]); nothing merges without a fresh decision for that SHA.
//! - Pending actions older than 24 h become `expired`.
//! - Watch: approve marks the action approved and calls [`on_watch_approved`]
//!   (step 5 creates the routine there).

use std::sync::Arc;

use axum::body::Bytes;
use axum::extract::{Extension, Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use chrono::{DateTime, Utc};
use rusqlite::{params, Connection, OptionalExtension};
use serde::Deserialize;
use serde_json::{json, Value};
use tracing::warn;

use crate::auth::{AuthUser, InteractiveOwner};
use crate::db::DbHandle;
use crate::github_ci::{Action, CiService};
use crate::AppState;

pub const SOURCE_MERGE: &str = "project:merge";
pub const SOURCE_WATCH: &str = "project:watch";
const EXPIRE_HOURS: i64 = 24;
const MAX_PRS: usize = 10;
const MAX_REQUESTS: usize = 4;

pub fn project_actions_router() -> Router<Arc<AppState>> {
    Router::new()
        .route("/projects/:project_id/actions/:action_id", get(get_action))
        .route(
            "/projects/:project_id/actions/:action_id/approve",
            post(approve_action),
        )
        .route(
            "/projects/:project_id/actions/:action_id/deny",
            post(deny_action),
        )
        .route("/projects/:project_id/merge-requests", post(merge_requests))
}

// ─── Planner `act` action ──────────────────────────────────────────────────

/// `act` in a planner reply: `{requests: [{type: "merge", prs?} | {type: "watch", name, prompt, every}]}`.
#[derive(Debug, Clone, Default, Deserialize, PartialEq)]
pub struct ActPlan {
    #[serde(default)]
    pub requests: Vec<ActRequest>,
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
pub struct ActRequest {
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(default)]
    pub prs: Vec<i64>,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub prompt: Option<String>,
    #[serde(default)]
    pub every: Option<String>,
}

/// JSON Schema of `act` (planner schema, `coordinator_routes::proposal_schema`).
pub fn act_schema() -> Value {
    json!({
        "type": "object",
        "additionalProperties": false,
        "properties": {
            "requests": { "type": "array", "maxItems": MAX_REQUESTS, "items": {
                "type": "object",
                "additionalProperties": false,
                "required": ["type"],
                "properties": {
                    "type": { "type": "string", "enum": ["merge", "watch"] },
                    "prs": { "type": "array", "items": { "type": "integer", "minimum": 1 } },
                    "name": { "type": "string" },
                    "prompt": { "type": "string" },
                    "every": { "type": "string" }
                }
            } }
        }
    })
}

/// Planner prompt lines: the PRs linked to this project's threads (empty when none).
pub fn prs_prompt(db: &DbHandle, project_id: &str, user_id: &str) -> String {
    let Ok(conn) = db.connect() else {
        return String::new();
    };
    let linked = linked_prs(&conn, user_id, project_id).unwrap_or_default();
    if linked.is_empty() {
        return String::new();
    }
    let mut p = String::from("\n\nPull requests linked to this project's threads:\n");
    for l in linked.iter().take(MAX_PRS * 2) {
        p.push_str(&format!(
            "- {}#{} · {} · checks {} · thread \"{}\"\n",
            l.repo, l.number, l.state, l.checks, l.thread_title
        ));
    }
    p
}

/// The planner chose `act`: one pending card per request. Returns the first
/// card's message (or Al's answer when nothing could be proposed).
pub async fn act_from_planner(
    db: &DbHandle,
    user_id: &str,
    project_id: &str,
    reply: &str,
    plan: &ActPlan,
) -> Result<Value, String> {
    let mut first: Option<Value> = None;
    let mut notes: Vec<String> = Vec::new();
    for req in plan.requests.iter().take(MAX_REQUESTS) {
        let text = if first.is_none() { reply } else { "" };
        match req.kind.as_str() {
            "merge" => {
                if crate::github_ci::user_credential(db, user_id).is_none() {
                    notes.push("Connect GitHub in Settings, then ask me again to merge.".into());
                    continue;
                }
                let linked = {
                    let conn = db.connect().map_err(|e| e.to_string())?;
                    linked_prs(&conn, user_id, project_id).map_err(|e| e.to_string())?
                };
                let picked: Vec<LinkedPr> = linked
                    .into_iter()
                    .filter(|l| req.prs.is_empty() || req.prs.contains(&l.number))
                    .collect();
                match propose_from(db, user_id, project_id, picked, text).await? {
                    Some(m) => {
                        first.get_or_insert(m);
                    }
                    None => notes
                        .push("No open pull requests are linked to this project's threads.".into()),
                }
            }
            "watch" => match propose_watch(db, user_id, project_id, req, text) {
                Ok(m) => {
                    first.get_or_insert(m);
                }
                Err(why) => notes.push(why),
            },
            _ => {}
        }
    }
    if notes.is_empty() {
        if let Some(m) = first {
            return Ok(m);
        }
    }
    let text = if notes.is_empty() {
        reply.to_string()
    } else {
        notes.join(" ")
    };
    let note = crate::coordinator_routes::add_message(
        db,
        project_id,
        user_id,
        "coordinator",
        &text,
        json!({"kind": "answer"}),
    )
    .map_err(|e| e.to_string())?;
    Ok(first.unwrap_or(note))
}

// ─── Linked PRs and cards ──────────────────────────────────────────────────

#[derive(Debug, Clone)]
pub struct LinkedPr {
    pub thread_id: String,
    pub thread_title: String,
    pub repo: String,
    pub number: i64,
    pub state: String,
    pub checks: String,
    pub head_sha: String,
}

/// Open (or draft) PRs linked to this project's threads, oldest first.
pub fn linked_prs(
    conn: &Connection,
    user_id: &str,
    project_id: &str,
) -> rusqlite::Result<Vec<LinkedPr>> {
    let mut stmt = conn.prepare(
        "SELECT p.thread_id, COALESCE(t.title, ''), p.repo, p.number, p.state, p.checks, COALESCE(p.head_sha, '')
         FROM bot_thread_prs p LEFT JOIN bot_threads t ON t.id = p.thread_id
         WHERE p.project_id = ?1 AND p.user_id = ?2 AND p.state IN ('open', 'draft') AND p.number > 0
         ORDER BY p.created_at, p.repo, p.number",
    )?;
    let rows = stmt.query_map(params![project_id, user_id], |r| {
        Ok(LinkedPr {
            thread_id: r.get(0)?,
            thread_title: r.get(1)?,
            repo: r.get(2)?,
            number: r.get(3)?,
            state: r.get(4)?,
            checks: r.get(5)?,
            head_sha: r.get(6)?,
        })
    })?;
    rows.collect()
}

/// Contract `MergePr.checks` counts from a snapshot.
pub fn check_counts(snapshot: &Value) -> Value {
    let (mut passed, mut failed, mut running) = (0u64, 0u64, 0u64);
    for c in snapshot["checks"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or(&[])
    {
        match c["conclusion"].as_str() {
            Some("success" | "neutral" | "skipped") if c["status"] == "completed" => passed += 1,
            Some(
                "failure" | "timed_out" | "cancelled" | "action_required" | "startup_failure"
                | "error",
            ) => failed += 1,
            _ => running += 1,
        }
    }
    json!({"passed": passed, "failed": failed, "running": running, "total": passed + failed + running})
}

fn merge_pr(l: &LinkedPr, snap: Option<&Value>) -> Value {
    let mut pr = json!({
        "repo": l.repo, "number": l.number, "title": l.thread_title, "threadId": l.thread_id,
        "headSha": l.head_sha, "state": l.state, "mergeable": Value::Null,
        "checks": {"passed": 0, "failed": 0, "running": 0, "total": 0}
    });
    if let Some(s) = snap {
        refresh_pr(&mut pr, s);
    }
    pr
}

/// Write a fresh snapshot's facts onto a `MergePr`.
fn refresh_pr(pr: &mut Value, s: &Value) {
    if let Some(sha) = s["headSha"].as_str() {
        pr["headSha"] = json!(sha);
    }
    if let Some(t) = s["title"].as_str().filter(|t| !t.is_empty()) {
        pr["title"] = json!(t);
    }
    pr["state"] = json!(crate::thread_prs::state_of(s));
    pr["mergeable"] = s["mergeable"].clone();
    pr["checks"] = check_counts(s);
}

/// Why a PR cannot merge at `approved_sha` right now: `closed` | `stale` | `checks`.
fn verdict(s: &Value, approved_sha: &str) -> Result<(), &'static str> {
    if s["state"] != "open" {
        return Err("closed");
    }
    if s["headSha"].as_str() != Some(approved_sha) {
        return Err("stale");
    }
    let green = s["complete"] == true
        && s["draft"] == false
        && s["mergeable"] == true
        && s["checks"].as_array().is_some_and(|cs| {
            !cs.is_empty()
                && cs.iter().all(|c| {
                    c["status"] == "completed"
                        && matches!(
                            c["conclusion"].as_str(),
                            Some("success" | "neutral" | "skipped")
                        )
                })
        });
    if green {
        Ok(())
    } else {
        Err("checks")
    }
}

fn now() -> String {
    Utc::now().to_rfc3339()
}

/// Store a pending action and post its card. Returns the coordinator message.
pub fn insert_action(
    db: &DbHandle,
    user_id: &str,
    project_id: &str,
    kind: &str,
    title: &str,
    text: &str,
    body: Value,
) -> rusqlite::Result<Value> {
    let id = format!("act-{}", uuid::Uuid::new_v4());
    let mut content = json!({
        "title": title, "projectId": project_id, "type": kind, "state": "pending", "createdAt": now()
    });
    content[kind] = body;
    let source = if kind == "watch" {
        SOURCE_WATCH
    } else {
        SOURCE_MERGE
    };
    db.connect()?.execute(
        "INSERT INTO cowork_approvals (id, user_id, content, source) VALUES (?1, ?2, ?3, ?4)",
        params![id, user_id, content.to_string(), source],
    )?;
    let text = if text.trim().is_empty() { title } else { text };
    let msg = match crate::coordinator_routes::add_message(
        db,
        project_id,
        user_id,
        "coordinator",
        text,
        payload_of(&id, &content),
    ) {
        Ok(m) => m,
        Err(e) => {
            let _ = db
                .connect()
                .and_then(|c| c.execute("DELETE FROM cowork_approvals WHERE id = ?1", params![id]));
            return Err(e);
        }
    };
    content["messageId"] = msg["id"].clone();
    db.connect()?.execute(
        "UPDATE cowork_approvals SET content = ?2 WHERE id = ?1",
        params![id, content.to_string()],
    )?;
    crate::authority::adapters::cowork::link_row(db, &id);
    Ok(msg)
}

/// A merge card for `picked` (fresh snapshots when GitHub is connected).
/// `Ok(None)` when nothing is picked.
pub async fn propose_from(
    db: &DbHandle,
    user_id: &str,
    project_id: &str,
    picked: Vec<LinkedPr>,
    text: &str,
) -> Result<Option<Value>, String> {
    if picked.is_empty() {
        return Ok(None);
    }
    let cred = crate::github_ci::user_credential(db, user_id);
    let ci = CiService::new(db.clone());
    let mut prs = Vec::new();
    for l in picked.iter().take(MAX_PRS) {
        let snap = match &cred {
            Some((_, token)) => ci
                .snapshot(token, &l.repo, l.number.max(0) as u64)
                .await
                .ok(),
            None => None,
        };
        prs.push(merge_pr(l, snap.as_ref()));
    }
    let title = match picked.as_slice() {
        [one] => format!("Merge {}#{}", one.repo, one.number),
        _ => format!("Merge {} pull requests", prs.len()),
    };
    let text = if text.trim().is_empty() {
        format!("{title}? Approve to merge the ones whose checks pass.")
    } else {
        text.to_string()
    };
    insert_action(
        db,
        user_id,
        project_id,
        "merge",
        &title,
        &text,
        json!({"prs": prs}),
    )
    .map(Some)
    .map_err(|e| e.to_string())
}

fn valid_every(every: &str) -> bool {
    let (n, unit) = every.split_at(every.len().saturating_sub(1));
    matches!(unit, "m" | "h" | "d") && n.parse::<u32>().is_ok_and(|n| n > 0 && n <= 1000)
}

fn propose_watch(
    db: &DbHandle,
    user_id: &str,
    project_id: &str,
    req: &ActRequest,
    text: &str,
) -> Result<Value, String> {
    let clean = |s: &Option<String>, cap: usize| -> String {
        s.as_deref()
            .unwrap_or("")
            .trim()
            .chars()
            .take(cap)
            .collect()
    };
    let (name, prompt, every) = (
        clean(&req.name, 80),
        clean(&req.prompt, 2000),
        clean(&req.every, 8),
    );
    if name.is_empty() || prompt.is_empty() || !valid_every(&every) {
        return Err("I could not set up that watch. Say what to watch and how often (for example every 1h).".into());
    }
    let title = format!("Watch: {name}");
    insert_action(
        db,
        user_id,
        project_id,
        "watch",
        &title,
        text,
        json!({"name": name, "prompt": prompt, "every": every}),
    )
    .map_err(|e| e.to_string())
}

// ─── Stored actions ────────────────────────────────────────────────────────

struct Row {
    user_id: String,
    content: Value,
    dismissed: bool,
}

fn state_of(c: &Value) -> &str {
    c["state"].as_str().unwrap_or("pending")
}

/// Contract `ActionPayload` (plus `kind: "action"` for the message payload).
pub fn payload_of(id: &str, c: &Value) -> Value {
    let mut p = json!({"kind": "action", "actionId": id, "type": c["type"], "state": state_of(c)});
    for k in ["merge", "watch", "result"] {
        if !c[k].is_null() {
            p[k] = c[k].clone();
        }
    }
    p
}

/// A project action row of `user_id`. With `project`, it must belong to that
/// owned project.
fn load(
    conn: &Connection,
    user_id: &str,
    project: Option<&str>,
    id: &str,
) -> rusqlite::Result<Option<Row>> {
    let row: Option<(String, String, i64)> = conn
        .query_row(
            "SELECT user_id, content, dismissed FROM cowork_approvals
             WHERE id = ?1 AND user_id = ?2 AND source IN ('project:merge', 'project:watch')",
            params![id, user_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?;
    let Some((user_id, content, dismissed)) = row else {
        return Ok(None);
    };
    let content: Value = serde_json::from_str(&content).unwrap_or(Value::Null);
    if let Some(project) = project {
        if content["projectId"].as_str() != Some(project)
            || !owned_project(conn, &user_id, project)?
        {
            return Ok(None);
        }
    }
    Ok(Some(Row {
        user_id,
        content,
        dismissed: dismissed != 0,
    }))
}

fn owned_project(conn: &Connection, user_id: &str, project_id: &str) -> rusqlite::Result<bool> {
    Ok(conn
        .query_row(
            "SELECT 1 FROM cowork_projects WHERE id = ?1 AND user_id = ?2",
            params![project_id, user_id],
            |_| Ok(()),
        )
        .optional()?
        .is_some())
}

fn sync_message(conn: &Connection, id: &str, c: &Value) {
    if let Some(mid) = c["messageId"].as_str() {
        if let Err(e) = conn.execute(
            "UPDATE project_messages SET payload = ?2 WHERE id = ?1",
            params![mid, payload_of(id, c).to_string()],
        ) {
            warn!(action = id, error = %e, "project action: card not updated");
        }
    }
}

fn save(conn: &Connection, id: &str, c: &Value) -> rusqlite::Result<()> {
    conn.execute(
        "UPDATE cowork_approvals SET content = ?2 WHERE id = ?1",
        params![id, c.to_string()],
    )?;
    sync_message(conn, id, c);
    Ok(())
}

/// Close a still-open row with `content` (already carrying the new state).
/// Exactly one of several concurrent decisions gets `true`.
fn claim(
    conn: &Connection,
    id: &str,
    user_id: &str,
    decision: Option<&str>,
    c: &Value,
) -> rusqlite::Result<bool> {
    let n = conn.execute(
        "UPDATE cowork_approvals SET dismissed = 1, decision = ?3, decided_at = CURRENT_TIMESTAMP, content = ?4
         WHERE id = ?1 AND user_id = ?2 AND dismissed = 0",
        params![id, user_id, decision, c.to_string()],
    )?;
    if n == 1 {
        sync_message(conn, id, c);
    }
    Ok(n == 1)
}

fn is_old(c: &Value) -> bool {
    c["createdAt"]
        .as_str()
        .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
        .is_some_and(|t| Utc::now() - t.with_timezone(&Utc) > chrono::Duration::hours(EXPIRE_HOURS))
}

/// A pending row older than 24 h becomes `expired`. True when it is (now) expired.
fn expire_if_old(db: &DbHandle, conn: &Connection, id: &str, row: &mut Row) -> bool {
    if state_of(&row.content) == "expired" {
        return true;
    }
    if row.dismissed || state_of(&row.content) != "pending" || !is_old(&row.content) {
        return false;
    }
    row.content["state"] = json!("expired");
    if claim(conn, id, &row.user_id, None, &row.content).unwrap_or(false) {
        row.dismissed = true;
        crate::authority::adapters::cowork::unlink(db, id, "project action expired after 24 hours");
        return true;
    }
    false
}

/// Expire every pending project action older than 24 h. Returns how many.
/// Safe to call at boot or on a timer; the routes also expire lazily.
pub fn expire_pending(db: &DbHandle) -> usize {
    let Ok(conn) = db.connect() else { return 0 };
    let ids: Vec<(String, String)> = conn
        .prepare("SELECT id, user_id FROM cowork_approvals WHERE dismissed = 0 AND source IN ('project:merge', 'project:watch')")
        .and_then(|mut s| {
            let rows = s.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<Vec<_>>>();
            rows
        })
        .unwrap_or_default();
    let mut n = 0;
    for (id, user) in ids {
        if let Ok(Some(mut row)) = load(&conn, &user, None, &id) {
            if expire_if_old(db, &conn, &id, &mut row) {
                n += 1;
            }
        }
    }
    n
}

// ─── Decisions ─────────────────────────────────────────────────────────────

type Failure = (StatusCode, &'static str, String);

fn fail(status: StatusCode, code: &'static str, message: &str) -> Failure {
    (status, code, message.to_string())
}

fn db_fail(e: rusqlite::Error) -> Failure {
    warn!(error = %e, "project action: database error");
    fail(
        StatusCode::INTERNAL_SERVER_ERROR,
        "internal",
        "Could not save the action.",
    )
}

fn respond(f: Failure) -> Response {
    (f.0, Json(json!({"error": f.1, "message": f.2}))).into_response()
}

fn person_required() -> Response {
    respond(fail(
        StatusCode::FORBIDDEN,
        "person_required",
        "Approve in the app. Only the signed-in person can decide this.",
    ))
}

/// One PR the person approved, at the head SHA they saw.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApprovedPr {
    pub repo: String,
    pub number: i64,
    pub head_sha: String,
}

#[derive(Debug, Default, Deserialize)]
struct ApproveBody {
    #[serde(default)]
    prs: Vec<ApprovedPr>,
}

/// Merge each approved PR, one at a time, through `CiService`. A PR whose
/// head moved, whose checks are not all green, or that cannot merge is
/// skipped with its reason; no merge call is made for it.
pub async fn run_merge(
    ci: &CiService,
    user_id: &str,
    connection: &str,
    token: &str,
    prs: &[ApprovedPr],
) -> Value {
    let (mut merged, mut skipped, mut errors) = (Vec::new(), Vec::new(), Vec::new());
    for pr in prs {
        let n = pr.number.max(0) as u64;
        let skip = |reason: &str| json!({"repo": pr.repo, "number": pr.number, "reason": reason});
        let snap = match ci.snapshot(token, &pr.repo, n).await {
            Ok(s) => s,
            Err(_) => {
                skipped.push(skip("stale"));
                continue;
            }
        };
        if let Err(reason) = verdict(&snap, &pr.head_sha) {
            skipped.push(skip(reason));
            continue;
        }
        let action = Action {
            action: "merge".into(),
            head_sha: pr.head_sha.clone(),
            run_id: None,
            run_attempt: None,
        };
        let review = match ci
            .prepare(user_id, connection, token, &pr.repo, n, &action)
            .await
        {
            Ok(r) => r,
            Err(_) => {
                skipped.push(skip("checks"));
                continue;
            }
        };
        let Some(review_id) = review["id"].as_str() else {
            errors.push(format!(
                "Could not record the review of {}#{}.",
                pr.repo, pr.number
            ));
            continue;
        };
        match ci
            .execute(user_id, connection, token, &pr.repo, n, review_id)
            .await
        {
            Ok(_) => merged.push(json!({"repo": pr.repo, "number": pr.number})),
            Err(_) => errors.push(format!(
                "GitHub did not confirm the merge of {}#{}. Check the PR before trying again.",
                pr.repo, pr.number
            )),
        }
    }
    let mut result = json!({"merged": merged, "skipped": skipped});
    if !errors.is_empty() {
        result["error"] = json!(errors.join(" "));
    }
    result
}

fn pr_list(items: &[Value]) -> String {
    items
        .iter()
        .map(|v| format!("{}#{}", v["repo"].as_str().unwrap_or(""), v["number"]))
        .collect::<Vec<_>>()
        .join(", ")
}

/// Al's reply after a merge run.
fn merge_summary(result: &Value) -> String {
    let merged = result["merged"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    let skipped = result["skipped"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    let mut parts = Vec::new();
    if !merged.is_empty() {
        parts.push(format!("Merged {}.", pr_list(merged)));
    }
    for s in skipped {
        let why = match s["reason"].as_str() {
            Some("stale") => "its branch changed since you approved",
            Some("closed") => "it is closed or already merged",
            _ => "its checks are not all green or it cannot merge yet",
        };
        parts.push(format!(
            "Skipped {}#{}: {why}.",
            s["repo"].as_str().unwrap_or(""),
            s["number"]
        ));
    }
    if skipped.iter().any(|s| s["reason"] != "closed") {
        parts.push("I will ask again when the skipped ones are green.".into());
    }
    if let Some(e) = result["error"].as_str() {
        parts.push(e.to_string());
    }
    if parts.is_empty() {
        "Nothing was merged.".into()
    } else {
        parts.join(" ")
    }
}

/// Shortest watch interval, in minutes: a heartbeat costs one model call per run.
const MIN_WATCH_MINUTES: i64 = 15;

/// `"30m"`, `"1h"`, `"1d"` (a bare number is minutes) to whole minutes. Refuses
/// anything under [`MIN_WATCH_MINUTES`].
pub fn parse_every(every: &str) -> Result<i64, String> {
    let t = every.trim().to_lowercase();
    let (num, unit) = t.split_at(t.find(|c: char| !c.is_ascii_digit()).unwrap_or(t.len()));
    let n: i64 = num
        .parse()
        .map_err(|_| format!("\"{every}\" is not an interval. Use 30m, 1h or 1d."))?;
    let mins = match unit.trim() {
        "" | "m" | "min" | "mins" => n,
        "h" | "hr" | "hrs" => n * 60,
        "d" | "day" | "days" => n * 1440,
        _ => {
            return Err(format!(
                "\"{every}\" is not an interval. Use 30m, 1h or 1d."
            ))
        }
    };
    if mins < MIN_WATCH_MINUTES {
        return Err(format!(
            "A watch can run at most every {MIN_WATCH_MINUTES} minutes. Ask for 15m or longer."
        ));
    }
    Ok(mins)
}

/// Create the heartbeat routine for an approved watch and return its id. It is
/// listed by the project's Routines tab (`workspace_id = projectId`), runs as
/// the project's worker, and reports through `config.delivery.projectId`.
/// If no connected source fits the prompt, the first run says so.
pub fn on_watch_approved(
    db: &DbHandle,
    user_id: &str,
    project_id: &str,
    _action_id: &str,
    watch: &Value,
) -> Result<String, String> {
    let mins = parse_every(watch["every"].as_str().unwrap_or(""))?;
    let prompt = watch["prompt"]
        .as_str()
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .ok_or("A watch needs something to watch for.")?;
    let name = watch["name"]
        .as_str()
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .unwrap_or("Watch");
    let team =
        crate::coordinator_routes::load_team(db, project_id, user_id).map_err(|e| e.to_string())?;
    let worker = team
        .iter()
        .find(|b| b.kind == "bot")
        .or_else(|| team.first())
        .ok_or("This project has no bot to run the watch.")?;
    let now = Utc::now().to_rfc3339();
    let id = uuid::Uuid::new_v4().to_string();
    let routine = crate::automation_routes::Routine {
        id: id.clone(),
        user_id: user_id.to_string(),
        workspace_id: Some(project_id.to_string()),
        agent_id: Some(worker.id.clone()),
        goal_id: None,
        gizzi_job_id: None,
        name: name.to_string(),
        description: Some(prompt.to_string()),
        status: "active".into(),
        schedule_type: "interval".into(),
        schedule_expression: format!("{mins}m"),
        timezone: None,
        execution_domain: "local".into(),
        config: json!({
            "jobType": "agent",
            "kind": "heartbeat",
            "prompt": format!("{prompt}\n\nIf none of your connected sources can answer this, NOTIFY once that nothing is connected for it."),
            "delivery": {"projectId": project_id},
        }),
        tags: None,
        metadata: Some(json!({"origin": "project_watch", "projectId": project_id})),
        max_runs: None,
        timeout_seconds: None,
        max_retries: None,
        created_at: now.clone(),
        updated_at: now,
        next_run_at: None,
        last_run_at: None,
    };
    let conn = db.connect().map_err(|e| e.to_string())?;
    crate::automation_routes::insert_routine(&conn, &routine).map_err(|e| e.to_string())?;
    Ok(id)
}

/// Approve an action. `chosen` is the route body's PR list (head SHAs the
/// person saw); `None` (kernel inbox) approves the PRs as proposed. Returns
/// the payload and whether every approved head had moved.
#[allow(clippy::too_many_arguments)]
async fn approve_core(
    db: &DbHandle,
    ci: &CiService,
    cred: Option<(String, String)>,
    user_id: &str,
    project: Option<&str>,
    id: &str,
    chosen: Option<Vec<ApprovedPr>>,
    from_kernel: bool,
) -> Result<(Value, bool), Failure> {
    let not_found = || {
        fail(
            StatusCode::NOT_FOUND,
            "action_not_found",
            "No such action in this project.",
        )
    };
    let stale = || {
        fail(
            StatusCode::CONFLICT,
            "stale",
            "This action was already decided.",
        )
    };
    let (mut content, prs) = {
        let conn = db.connect().map_err(db_fail)?;
        let mut row = load(&conn, user_id, project, id)
            .map_err(db_fail)?
            .ok_or_else(not_found)?;
        if expire_if_old(db, &conn, id, &mut row) {
            return Err(fail(
                StatusCode::GONE,
                "expired",
                "This action expired. Ask Al again.",
            ));
        }
        if row.dismissed || state_of(&row.content) != "pending" {
            return Err(stale());
        }
        let mut content = row.content;
        if content["type"] == "watch" {
            if let Err(e) = parse_every(content["watch"]["every"].as_str().unwrap_or("")) {
                return Err(fail(StatusCode::BAD_REQUEST, "watch_interval", &e));
            }
            content["state"] = json!("approved");
            if !claim(&conn, id, user_id, Some("approved"), &content).map_err(db_fail)? {
                return Err(stale());
            }
            (content, None)
        } else {
            let proposed: Vec<ApprovedPr> = content["merge"]["prs"]
                .as_array()
                .map(Vec::as_slice)
                .unwrap_or(&[])
                .iter()
                .filter_map(|p| {
                    Some(ApprovedPr {
                        repo: p["repo"].as_str()?.to_string(),
                        number: p["number"].as_i64()?,
                        head_sha: p["headSha"].as_str().unwrap_or("").to_string(),
                    })
                })
                .collect();
            let prs: Vec<ApprovedPr> = match chosen {
                // Only PRs on this card, at the SHA the person saw.
                Some(chosen) => chosen
                    .into_iter()
                    .filter(|c| {
                        proposed
                            .iter()
                            .any(|p| p.repo == c.repo && p.number == c.number)
                    })
                    .collect(),
                None => proposed,
            };
            if prs.is_empty() {
                return Err(fail(
                    StatusCode::BAD_REQUEST,
                    "no_prs",
                    "Pick at least one pull request on this card.",
                ));
            }
            if cred.is_none() && !from_kernel {
                return Err(fail(
                    StatusCode::CONFLICT,
                    "github_not_connected",
                    "Connect GitHub in Settings to merge.",
                ));
            }
            content["state"] = json!("approved");
            if !claim(&conn, id, user_id, Some("approved"), &content).map_err(db_fail)? {
                return Err(stale());
            }
            (content, Some(prs))
        }
    };
    if !from_kernel {
        crate::authority::adapters::cowork::unlink(
            db,
            id,
            "decided by the signed-in owner in the project chat",
        );
    }
    let project_id = content["projectId"].as_str().unwrap_or("").to_string();
    let Some(prs) = prs else {
        // Watch.
        match on_watch_approved(db, user_id, &project_id, id, &content["watch"]) {
            Ok(routine) => {
                content["state"] = json!("done");
                content["result"] = json!({"routineId": routine});
            }
            Err(e) => {
                content["state"] = json!("failed");
                content["result"] = json!({"error": e});
            }
        }
        db.connect()
            .and_then(|c| save(&c, id, &content))
            .map_err(db_fail)?;
        return Ok((payload_of(id, &content), false));
    };
    let result = match &cred {
        Some((connection, token)) => run_merge(ci, user_id, connection, token, &prs).await,
        None => {
            json!({"merged": [], "skipped": [], "error": "Connect GitHub in Settings to merge."})
        }
    };
    let all_stale = result["merged"].as_array().is_some_and(Vec::is_empty)
        && result["error"].is_null()
        && result["skipped"]
            .as_array()
            .is_some_and(|s| !s.is_empty() && s.iter().all(|x| x["reason"] == "stale"));
    content["state"] = json!(if result["error"].is_null() {
        "done"
    } else {
        "failed"
    });
    let reask: Vec<Value> = result["skipped"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or(&[])
        .iter()
        .filter(|s| s["reason"] != "closed")
        .map(|s| json!({"repo": s["repo"], "number": s["number"]}))
        .collect();
    content["reask"] = json!(reask);
    content["result"] = result;
    {
        let conn = db.connect().map_err(db_fail)?;
        save(&conn, id, &content).map_err(db_fail)?;
    }
    if !project_id.is_empty() {
        let _ = crate::coordinator_routes::add_message(
            db,
            &project_id,
            user_id,
            "coordinator",
            &merge_summary(&content["result"]),
            json!({"kind": "text", "actionId": id}),
        );
    }
    Ok((payload_of(id, &content), all_stale))
}

fn deny_core(
    db: &DbHandle,
    user_id: &str,
    project: Option<&str>,
    id: &str,
    from_kernel: bool,
) -> Result<Value, Failure> {
    let conn = db.connect().map_err(db_fail)?;
    let mut row = load(&conn, user_id, project, id)
        .map_err(db_fail)?
        .ok_or_else(|| {
            fail(
                StatusCode::NOT_FOUND,
                "action_not_found",
                "No such action in this project.",
            )
        })?;
    if expire_if_old(db, &conn, id, &mut row) {
        return Err(fail(StatusCode::GONE, "expired", "This action expired."));
    }
    let stale = || {
        fail(
            StatusCode::CONFLICT,
            "stale",
            "This action was already decided.",
        )
    };
    if row.dismissed || state_of(&row.content) != "pending" {
        return Err(stale());
    }
    let mut content = row.content;
    content["state"] = json!("denied");
    if !claim(&conn, id, user_id, Some("rejected"), &content).map_err(db_fail)? {
        return Err(stale());
    }
    if !from_kernel {
        crate::authority::adapters::cowork::unlink(
            db,
            id,
            "denied by the signed-in owner in the project chat",
        );
    }
    Ok(payload_of(id, &content))
}

/// The kernel inbox decided a project action (`cowork::write_back`): the same
/// path as the card. `actor` is the kernel owner (the row's user). A kernel
/// approve merges the PRs at the head SHAs on the card.
pub async fn decide_from_kernel(
    state: &Arc<AppState>,
    id: &str,
    approve: bool,
    actor: &str,
) -> Result<(), String> {
    if approve {
        let ci = CiService::new(state.db.clone());
        let cred = crate::github_ci::user_credential(&state.db, actor);
        approve_core(&state.db, &ci, cred, actor, None, id, None, true)
            .await
            .map(|_| ())
            .map_err(|f| f.2)
    } else {
        deny_core(&state.db, actor, None, id, true)
            .map(|_| ())
            .map_err(|f| f.2)
    }
}

/// Re-ask hook: `repo#number` in this project is green now. Every finished
/// merge action that skipped it gets one new pending card for it (once).
/// Called by `GET .../actions/:id`; `thread_prs::refresh_thread` should call it
/// after `apply_snapshot` stores checks `passing`.
pub async fn on_pr_green(
    db: &DbHandle,
    user_id: &str,
    project_id: &str,
    repo: &str,
    number: i64,
) -> Option<Value> {
    let picked = {
        let conn = db.connect().ok()?;
        let rows: Vec<(String, String)> = conn
            .prepare(
                "SELECT id, content FROM cowork_approvals
                 WHERE user_id = ?1 AND source = 'project:merge' AND json_extract(content, '$.projectId') = ?2
                   AND json_extract(content, '$.state') IN ('done', 'failed')",
            )
            .and_then(|mut s| {
                let rows = s.query_map(params![user_id, project_id], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<Vec<_>>>();
                rows
            })
            .ok()?;
        let same =
            |v: &Value| v["repo"].as_str() == Some(repo) && v["number"].as_i64() == Some(number);
        let mut due = false;
        for (id, content) in rows {
            let mut c: Value = serde_json::from_str(&content).unwrap_or(Value::Null);
            let asked = c["reask"].as_array().is_some_and(|a| a.iter().any(same));
            let done = c["reasked"].as_array().is_some_and(|a| a.iter().any(same));
            if asked && !done {
                if !c["reasked"].is_array() {
                    c["reasked"] = json!([]);
                }
                if let Some(a) = c["reasked"].as_array_mut() {
                    a.push(json!({"repo": repo, "number": number}));
                }
                if save(&conn, &id, &c).is_ok() {
                    due = true;
                }
            }
        }
        if !due {
            return None;
        }
        linked_prs(&conn, user_id, project_id)
            .ok()?
            .into_iter()
            .filter(|l| l.repo == repo && l.number == number)
            .collect::<Vec<_>>()
    };
    let text = format!("{repo}#{number} is green now. Merge it?");
    propose_from(db, user_id, project_id, picked, &text)
        .await
        .ok()
        .flatten()
}

// ─── Routes ────────────────────────────────────────────────────────────────

/// `GET /projects/:project_id/actions/:action_id`: the card with fresh PR facts.
async fn get_action(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    Path((project, id)): Path<(String, String)>,
) -> Response {
    let content = {
        let conn = match state.db.connect() {
            Ok(c) => c,
            Err(e) => return respond(db_fail(e)),
        };
        let mut row = match load(&conn, &user.user_id, Some(&project), &id) {
            Ok(Some(r)) => r,
            Ok(None) => {
                return respond(fail(
                    StatusCode::NOT_FOUND,
                    "action_not_found",
                    "No such action in this project.",
                ))
            }
            Err(e) => return respond(db_fail(e)),
        };
        expire_if_old(&state.db, &conn, &id, &mut row);
        row.content
    };
    let mut payload = payload_of(&id, &content);
    if content["type"] == "merge" {
        let Some((_, token)) = crate::github_ci::user_credential(&state.db, &user.user_id) else {
            return respond(fail(
                StatusCode::CONFLICT,
                "github_not_connected",
                "Connect GitHub in Settings to see these pull requests.",
            ));
        };
        let ci = CiService::new(state.db.clone());
        let finished = matches!(state_of(&content), "done" | "failed");
        let mut green = Vec::new();
        if let Some(prs) = payload["merge"]["prs"].as_array_mut() {
            for pr in prs.iter_mut() {
                let (Some(repo), Some(n)) = (
                    pr["repo"].as_str().map(str::to_string),
                    pr["number"].as_i64(),
                ) else {
                    continue;
                };
                if let Ok(s) = ci.snapshot(&token, &repo, n.max(0) as u64).await {
                    refresh_pr(pr, &s);
                    if finished
                        && s["headSha"]
                            .as_str()
                            .is_some_and(|sha| verdict(&s, sha).is_ok())
                    {
                        green.push((repo, n));
                    }
                }
            }
        }
        for (repo, n) in green {
            on_pr_green(&state.db, &user.user_id, &project, &repo, n).await;
        }
    }
    Json(payload).into_response()
}

/// `POST .../approve`, person only. Body `{prs:[{repo,number,headSha}]}` (merge) or `{}` (watch).
async fn approve_action(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    human: Option<Extension<InteractiveOwner>>,
    Path((project, id)): Path<(String, String)>,
    body: Bytes,
) -> Response {
    if human.is_none() {
        return person_required();
    }
    let body: ApproveBody = if body.iter().all(u8::is_ascii_whitespace) {
        ApproveBody::default()
    } else {
        match serde_json::from_slice(&body) {
            Ok(b) => b,
            Err(_) => {
                return respond(fail(
                    StatusCode::BAD_REQUEST,
                    "bad_request",
                    "Body must be {prs:[{repo,number,headSha}]} or {}.",
                ))
            }
        }
    };
    let ci = CiService::new(state.db.clone());
    let cred = crate::github_ci::user_credential(&state.db, &user.user_id);
    match approve_core(&state.db, &ci, cred, &user.user_id, Some(&project), &id, Some(body.prs), false).await {
        Ok((payload, true)) => (
            StatusCode::CONFLICT,
            Json(json!({"error": "stale", "message": "Every pull request changed since you looked. Al will ask again.", "action": payload})),
        )
            .into_response(),
        Ok((payload, false)) => Json(payload).into_response(),
        Err(f) => respond(f),
    }
}

/// `POST .../deny`, person only.
async fn deny_action(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    human: Option<Extension<InteractiveOwner>>,
    Path((project, id)): Path<(String, String)>,
) -> Response {
    if human.is_none() {
        return person_required();
    }
    match deny_core(&state.db, &user.user_id, Some(&project), &id, false) {
        Ok(payload) => Json(payload).into_response(),
        Err(f) => respond(f),
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct MergeRequestBody {
    #[serde(default)]
    thread_ids: Option<Vec<String>>,
}

/// `POST /projects/:project_id/merge-requests {threadIds?}`, person only: a
/// merge card without a chat message.
async fn merge_requests(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    human: Option<Extension<InteractiveOwner>>,
    Path(project): Path<String>,
    body: Bytes,
) -> Response {
    if human.is_none() {
        return person_required();
    }
    let body: MergeRequestBody = if body.iter().all(u8::is_ascii_whitespace) {
        MergeRequestBody::default()
    } else {
        match serde_json::from_slice(&body) {
            Ok(b) => b,
            Err(_) => {
                return respond(fail(
                    StatusCode::BAD_REQUEST,
                    "bad_request",
                    "Body must be {threadIds?: string[]}.",
                ))
            }
        }
    };
    let linked = {
        let conn = match state.db.connect() {
            Ok(c) => c,
            Err(e) => return respond(db_fail(e)),
        };
        match owned_project(&conn, &user.user_id, &project) {
            Ok(true) => {}
            Ok(false) => {
                return respond(fail(
                    StatusCode::NOT_FOUND,
                    "project_not_found",
                    "No such project.",
                ))
            }
            Err(e) => return respond(db_fail(e)),
        }
        match linked_prs(&conn, &user.user_id, &project) {
            Ok(l) => l,
            Err(e) => return respond(db_fail(e)),
        }
    };
    if crate::github_ci::user_credential(&state.db, &user.user_id).is_none() {
        return respond(fail(
            StatusCode::CONFLICT,
            "github_not_connected",
            "Connect GitHub in Settings to merge.",
        ));
    }
    let picked: Vec<LinkedPr> = linked
        .into_iter()
        .filter(|l| {
            body.thread_ids
                .as_ref()
                .map_or(true, |ids| ids.contains(&l.thread_id))
        })
        .collect();
    match propose_from(&state.db, &user.user_id, &project, picked, "").await {
        Ok(Some(message)) => {
            (StatusCode::CREATED, Json(json!({"message": message}))).into_response()
        }
        Ok(None) => respond(fail(
            StatusCode::CONFLICT,
            "no_prs",
            "No open pull requests are linked to these threads.",
        )),
        Err(e) => {
            warn!(project = %project, error = %e, "merge request not created");
            respond(fail(
                StatusCode::INTERNAL_SERVER_ERROR,
                "internal",
                "Could not create the merge card.",
            ))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use axum::http::Request;
    use std::sync::Mutex;
    use tower::ServiceExt;

    fn owner() -> AuthUser {
        AuthUser {
            user_id: "u".into(),
            email: None,
            name: None,
            avatar_url: None,
            tenant_id: None,
            organization_id: None,
            organization_role: None,
            organization_slug: None,
        }
    }

    async fn state(tag: &str) -> (Arc<AppState>, tempfile::TempDir) {
        let temp = tempfile::Builder::new()
            .prefix(&format!("project-actions-{tag}"))
            .tempdir()
            .unwrap();
        let state = crate::test_helpers::app_state(temp.path()).await;
        state
            .db
            .connect()
            .unwrap()
            .execute(
                "INSERT INTO cowork_projects (id, user_id, title) VALUES ('p1', 'u', 'Launch')",
                [],
            )
            .unwrap();
        (state, temp)
    }

    fn merge_card(db: &DbHandle, sha: &str) -> String {
        let pr = json!({"repo": "acme/app", "number": 128, "title": "Session refresh", "threadId": "t1", "headSha": sha,
            "state": "open", "mergeable": true, "checks": {"passed": 1, "failed": 0, "running": 0, "total": 1}});
        let msg = insert_action(
            db,
            "u",
            "p1",
            "merge",
            "Merge acme/app#128",
            "Merge it?",
            json!({"prs": [pr]}),
        )
        .unwrap();
        msg["payload"]["actionId"].as_str().unwrap().to_string()
    }

    #[tokio::test]
    async fn watch_under_fifteen_minutes_is_refused() {
        assert_eq!(parse_every("1h"), Ok(60));
        assert_eq!(parse_every("15m"), Ok(15));
        assert!(parse_every("10m").unwrap_err().contains("15 minutes"));
        assert!(parse_every("soon").is_err());
        let (state, _t) = state("watch15").await;
        let err = on_watch_approved(
            &state.db,
            "u",
            "p1",
            "a",
            &json!({"name": "n", "prompt": "x", "every": "5m"}),
        )
        .unwrap_err();
        assert!(err.contains("15 minutes"));
    }

    fn stored(db: &DbHandle, id: &str) -> (i64, Value) {
        let (d, c): (i64, String) = db
            .connect()
            .unwrap()
            .query_row(
                "SELECT dismissed, content FROM cowork_approvals WHERE id = ?1",
                params![id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        (d, serde_json::from_str(&c).unwrap())
    }

    #[derive(Default)]
    struct Vendor {
        sha: String,
        writes: Vec<String>,
    }

    /// The GitHub HTTP edge, as in `github_ci.rs` tests: one PR (#128) with one green check.
    async fn github(State(v): State<Arc<Mutex<Vendor>>>, request: Request<Body>) -> Response {
        let path = request.uri().path().to_string();
        let mut v = v.lock().unwrap();
        if request.method() != axum::http::Method::GET {
            v.writes.push(format!("{} {path}", request.method()));
            return Json(json!({"merged": true})).into_response();
        }
        let sha = v.sha.clone();
        let value = if path.ends_with("/pulls/128") {
            json!({"title": "Session refresh", "state": "open", "merged": false, "draft": false, "mergeable": true,
                "head": {"sha": sha, "ref": "fix/session"}, "base": {"ref": "main"}, "html_url": "https://github.com/acme/app/pull/128"})
        } else if path.ends_with("/check-runs") {
            json!({"check_runs": [{"id": 1, "name": "Tests", "head_sha": sha, "status": "completed", "conclusion": "success",
                "started_at": "2026-12-01T12:00:00Z", "completed_at": "2026-12-01T12:00:30Z", "check_suite": {"id": 9},
                "output": {"summary": "", "text": ""}, "html_url": "https://github.com/acme/app/actions/runs/12"}]})
        } else if path.ends_with("/statuses") {
            json!([])
        } else if path.ends_with("/actions/runs") {
            json!({"workflow_runs": []})
        } else {
            return StatusCode::NOT_FOUND.into_response();
        };
        Json(value).into_response()
    }

    async fn vendor(
        db: &DbHandle,
        sha: &str,
    ) -> (CiService, Arc<Mutex<Vendor>>, tokio::task::JoinHandle<()>) {
        let v = Arc::new(Mutex::new(Vendor {
            sha: sha.into(),
            ..Default::default()
        }));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let origin = format!("http://{}", listener.local_addr().unwrap());
        let app = Router::new().fallback(github).with_state(v.clone());
        let server = tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        (CiService::with_origin(db.clone(), origin), v, server)
    }

    #[tokio::test]
    async fn approve_without_a_person_is_refused_and_merges_nothing() {
        let (state, _t) = state("person").await;
        let id = merge_card(&state.db, &"a".repeat(40));
        let body = json!({"prs": [{"repo": "acme/app", "number": 128, "headSha": "a".repeat(40)}]})
            .to_string();
        let request = Request::builder()
            .method("POST")
            .uri(format!("/projects/p1/actions/{id}/approve"))
            .extension(owner())
            .header("content-type", "application/json")
            .body(Body::from(body))
            .unwrap();
        let response = project_actions_router()
            .with_state(state.clone())
            .oneshot(request)
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::FORBIDDEN);
        let bytes = axum::body::to_bytes(response.into_body(), 1 << 16)
            .await
            .unwrap();
        let v: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(v["error"], "person_required");
        let (dismissed, content) = stored(&state.db, &id);
        assert_eq!(dismissed, 0);
        assert_eq!(content["state"], "pending");
        assert!(content["result"].is_null());
        // Deny and merge-requests hold the same gate.
        for (uri, body) in [
            (format!("/projects/p1/actions/{id}/deny"), "{}"),
            ("/projects/p1/merge-requests".to_string(), "{}"),
        ] {
            let request = Request::builder()
                .method("POST")
                .uri(uri)
                .extension(owner())
                .header("content-type", "application/json")
                .body(Body::from(body))
                .unwrap();
            let response = project_actions_router()
                .with_state(state.clone())
                .oneshot(request)
                .await
                .unwrap();
            assert_eq!(response.status(), StatusCode::FORBIDDEN);
        }
        assert_eq!(stored(&state.db, &id).0, 0);
    }

    #[tokio::test]
    async fn a_moved_head_is_skipped_with_no_merge_call() {
        let (state, _t) = state("moved").await;
        let seen = "a".repeat(40);
        let id = merge_card(&state.db, &seen);
        // The branch was pushed after the person looked.
        let (ci, v, server) = vendor(&state.db, &"b".repeat(40)).await;
        let chosen = vec![ApprovedPr {
            repo: "acme/app".into(),
            number: 128,
            head_sha: seen.clone(),
        }];
        let cred = Some(("c".to_string(), "token".to_string()));
        let (payload, all_stale) = approve_core(
            &state.db,
            &ci,
            cred.clone(),
            "u",
            Some("p1"),
            &id,
            Some(chosen),
            false,
        )
        .await
        .unwrap();
        assert!(all_stale);
        assert_eq!(payload["state"], "done");
        assert_eq!(payload["result"]["skipped"][0]["reason"], "stale");
        assert!(payload["result"]["merged"].as_array().unwrap().is_empty());
        assert!(
            v.lock().unwrap().writes.is_empty(),
            "no merge call for a moved head"
        );
        // Decided once: a second approve is stale.
        let again = vec![ApprovedPr {
            repo: "acme/app".into(),
            number: 128,
            head_sha: "b".repeat(40),
        }];
        let err = approve_core(
            &state.db,
            &ci,
            cred.clone(),
            "u",
            Some("p1"),
            &id,
            Some(again),
            false,
        )
        .await
        .unwrap_err();
        assert_eq!((err.0, err.1), (StatusCode::CONFLICT, "stale"));
        assert!(v.lock().unwrap().writes.is_empty());
        // A fresh card at the current head merges through CiService (one PUT .../merge).
        let fresh = merge_card(&state.db, &"b".repeat(40));
        let chosen = vec![ApprovedPr {
            repo: "acme/app".into(),
            number: 128,
            head_sha: "b".repeat(40),
        }];
        let (payload, all_stale) = approve_core(
            &state.db,
            &ci,
            cred,
            "u",
            Some("p1"),
            &fresh,
            Some(chosen),
            false,
        )
        .await
        .unwrap();
        assert!(!all_stale);
        assert_eq!(payload["result"]["merged"][0]["number"], 128);
        assert_eq!(
            v.lock().unwrap().writes,
            vec!["PUT /repos/acme/app/pulls/128/merge".to_string()]
        );
        server.abort();
    }

    #[tokio::test]
    async fn pending_actions_expire_after_a_day() {
        let (state, _t) = state("expire").await;
        let id = merge_card(&state.db, &"a".repeat(40));
        let (_, mut content) = stored(&state.db, &id);
        content["createdAt"] = json!((Utc::now() - chrono::Duration::hours(25)).to_rfc3339());
        state
            .db
            .connect()
            .unwrap()
            .execute(
                "UPDATE cowork_approvals SET content = ?2 WHERE id = ?1",
                params![id, content.to_string()],
            )
            .unwrap();
        assert_eq!(expire_pending(&state.db), 1);
        let (dismissed, content) = stored(&state.db, &id);
        assert_eq!((dismissed, content["state"].as_str()), (1, Some("expired")));
        let err = deny_core(&state.db, "u", Some("p1"), &id, false).unwrap_err();
        assert_eq!(err.1, "expired");
    }

    #[test]
    fn planner_act_parses_and_watch_cadence_is_checked() {
        let plan: ActPlan = serde_json::from_value(json!({"requests": [{"type": "merge", "prs": [7]}, {"type": "watch", "name": "CI", "prompt": "p", "every": "1h"}]})).unwrap();
        assert_eq!(plan.requests[0].prs, vec![7]);
        assert!(
            valid_every("30m")
                && valid_every("1d")
                && !valid_every("h")
                && !valid_every("0h")
                && !valid_every("5w")
        );
    }
}
