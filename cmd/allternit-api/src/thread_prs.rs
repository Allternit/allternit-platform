//! Pull requests a bot thread opened (Projects gap G2, V314 `bot_thread_prs`).
//!
//! - Capture: a thread turn's reply carries the receipt line
//!   `Opened PR: https://github.com/<owner>/<repo>/pull/<n>`
//!   (`pr_ledger::parse_receipts`). [`capture_reply`] upserts one row per
//!   receipt. It runs after a person's turn (`agent_session_routes::send_message`),
//!   after a coordinator-started turn (`coordinator_routes::finish_turn`) and
//!   after the Create PR turn below.
//! - Refresh: reading a thread refreshes its open rows through
//!   `CiService::snapshot`, at most once a minute per row (`updated_at` is the
//!   cache stamp). A failed snapshot leaves the stored values.
//! - `merged`: a row that flips to merged releases dependents waiting on a
//!   `merged` edge (`ready_dependents`), and they start.
//! - `POST /threads/:id/pull-request {draft?}` sends the thread's worker a turn
//!   that pushes the branch and opens the PR with `gh` as the user. 202.

use std::sync::Arc;

use axum::body::Bytes;
use axum::extract::{Extension, Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use chrono::Utc;
use rusqlite::{params, Connection, OptionalExtension};
use serde::Serialize;
use serde_json::{json, Value};
use tracing::warn;

use crate::auth::AuthUser;
use crate::db::DbHandle;
use crate::AppState;

/// One PR linked to a thread (contract `PrRef`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PrRef {
    pub repo: String,
    pub number: i64,
    pub url: String,
    pub state: String,
    pub checks: String,
    pub head_sha: String,
}

/// Seconds a stored PR row counts as fresh (the snapshot cache).
const FRESH_SECS: i64 = 60;

/// PR rows of a thread, oldest first.
pub fn prs_for_thread(conn: &Connection, thread_id: &str) -> rusqlite::Result<Vec<PrRef>> {
    let mut stmt = conn.prepare(
        "SELECT repo, number, url, state, checks, COALESCE(head_sha, '') FROM bot_thread_prs
         WHERE thread_id = ?1 ORDER BY created_at, repo, number",
    )?;
    let rows = stmt.query_map(params![thread_id], |r| {
        Ok(PrRef {
            repo: r.get(0)?,
            number: r.get(1)?,
            url: r.get(2)?,
            state: r.get(3)?,
            checks: r.get(4)?,
            head_sha: r.get(5)?,
        })
    })?;
    rows.collect()
}

/// The branch last stored with one of the thread's PRs, if any.
pub fn stored_branch(conn: &Connection, thread_id: &str) -> rusqlite::Result<Option<String>> {
    conn.query_row(
        "SELECT branch FROM bot_thread_prs WHERE thread_id = ?1 AND branch IS NOT NULL AND branch <> ''
         ORDER BY updated_at DESC LIMIT 1",
        params![thread_id],
        |r| r.get(0),
    )
    .optional()
}

/// Upsert a row for every receipt in `reply` on this thread. Returns how many
/// receipts were written. The thread's owner and project come from the row.
pub fn record_receipts(
    db: &DbHandle,
    thread_id: &str,
    branch: Option<&str>,
    reply: &str,
) -> rusqlite::Result<usize> {
    let receipts = crate::pr_ledger::parse_receipts(reply);
    if receipts.is_empty() {
        return Ok(0);
    }
    let conn = db.connect()?;
    let Some((user_id, project_id)) = conn
        .query_row(
            "SELECT user_id, COALESCE(project_id, '') FROM bot_threads WHERE id = ?1",
            params![thread_id],
            |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
        )
        .optional()?
    else {
        return Ok(0);
    };
    let now = Utc::now().to_rfc3339();
    let branch = branch.map(str::trim).filter(|b| !b.is_empty());
    for (repo, number) in &receipts {
        conn.execute(
            "INSERT INTO bot_thread_prs (thread_id, project_id, user_id, repo, number, url, branch, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?8)
             ON CONFLICT(thread_id, repo, number) DO UPDATE SET
               branch = COALESCE(excluded.branch, bot_thread_prs.branch)",
            params![thread_id, project_id, user_id, repo, number, format!("https://github.com/{repo}/pull/{number}"), branch, now],
        )?;
    }
    Ok(receipts.len())
}

/// The bot thread a session belongs to: `(thread_id, user_id, bot_id)`.
pub fn thread_of_session(
    conn: &Connection,
    session_id: &str,
) -> rusqlite::Result<Option<(String, String, String)>> {
    conn.query_row(
        "SELECT t.id, t.user_id, t.bot_id FROM bot_threads t
         WHERE t.current_session_id = ?1
            OR t.id IN (SELECT thread_id FROM bot_thread_sessions WHERE session_id = ?1)
         LIMIT 1",
        params![session_id],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
    )
    .optional()
}

/// After any thread turn: thread rows plus the bot's PR ledger. Never fails
/// the caller; problems are logged.
pub fn capture_reply(db: &DbHandle, thread_id: &str, branch: Option<&str>, reply: &str) {
    if !reply.contains("Opened PR:") {
        return;
    }
    match record_receipts(db, thread_id, branch, reply) {
        Ok(0) => return,
        Ok(_) => {}
        Err(e) => {
            warn!(thread = %thread_id, error = %e, "failed to record thread PR receipt");
            return;
        }
    }
    let owner = db.connect().ok().and_then(|c| {
        c.query_row(
            "SELECT user_id, bot_id FROM bot_threads WHERE id = ?1",
            params![thread_id],
            |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
        )
        .ok()
    });
    if let Some((user, bot)) = owner {
        crate::pr_ledger::record_receipts(db, &user, &bot, reply);
    }
}

/// [`capture_reply`] for a session's turn (a person's message in a thread).
/// A session that is not a bot thread's is ignored.
pub fn capture_session_reply(db: &DbHandle, session_id: &str, reply: &str) {
    if !reply.contains("Opened PR:") {
        return;
    }
    let thread = db
        .connect()
        .ok()
        .and_then(|c| thread_of_session(&c, session_id).ok().flatten());
    if let Some((thread_id, _, _)) = thread {
        capture_reply(db, &thread_id, None, reply);
    }
}

/// `open` | `closed` | `merged` | `draft` from a `CiService::snapshot`.
pub fn state_of(snapshot: &Value) -> &'static str {
    match snapshot["state"].as_str() {
        Some("merged") => "merged",
        Some("closed") => "closed",
        _ if snapshot["draft"] == true => "draft",
        _ => "open",
    }
}

/// `passing` | `failing` | `running` | `none` from a snapshot's `checks`.
pub fn checks_of(snapshot: &Value) -> &'static str {
    let Some(jobs) = snapshot["checks"].as_array().filter(|j| !j.is_empty()) else {
        return "none";
    };
    let failed = |c: &str| {
        matches!(
            c,
            "failure" | "timed_out" | "cancelled" | "action_required" | "startup_failure" | "error"
        )
    };
    if jobs
        .iter()
        .any(|j| j["conclusion"].as_str().is_some_and(failed))
    {
        return "failing";
    }
    if jobs.iter().any(|j| {
        j["status"].as_str() != Some("completed")
            || j["conclusion"].is_null()
            || j["conclusion"] == "pending"
    }) {
        return "running";
    }
    "passing"
}

/// Write a snapshot onto a row. Returns true when the row just became merged.
pub fn apply_snapshot(
    conn: &Connection,
    thread_id: &str,
    repo: &str,
    number: i64,
    state: &str,
    checks: &str,
    head_sha: Option<&str>,
) -> rusqlite::Result<bool> {
    let was: Option<String> = conn
        .query_row(
            "SELECT state FROM bot_thread_prs WHERE thread_id = ?1 AND repo = ?2 AND number = ?3",
            params![thread_id, repo, number],
            |r| r.get(0),
        )
        .optional()?;
    let Some(was) = was else { return Ok(false) };
    conn.execute(
        "UPDATE bot_thread_prs SET state = ?4, checks = ?5, head_sha = COALESCE(?6, head_sha), updated_at = ?7
         WHERE thread_id = ?1 AND repo = ?2 AND number = ?3",
        params![thread_id, repo, number, state, checks, head_sha, Utc::now().to_rfc3339()],
    )?;
    Ok(state == "merged" && was != "merged")
}

/// Refresh a thread's open PR rows that are older than a minute. When one
/// flips to merged, dependents on a `merged` edge start.
pub async fn refresh_thread(state: &Arc<AppState>, thread_id: &str) {
    let db = state.db.clone();
    let cutoff = (Utc::now() - chrono::Duration::seconds(FRESH_SECS)).to_rfc3339();
    let tid = thread_id.to_string();
    let rows = tokio::task::spawn_blocking(move || -> rusqlite::Result<(Option<(String, String)>, Vec<(String, i64)>)> {
        let conn = db.connect()?;
        let owner = conn
            .query_row("SELECT user_id, project_id FROM bot_threads WHERE id = ?1", params![tid], |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?)))
            .optional()?;
        let mut stmt = conn.prepare("SELECT repo, number FROM bot_thread_prs WHERE thread_id = ?1 AND state NOT IN ('merged', 'closed') AND updated_at < ?2")?;
        let stale = stmt.query_map(params![tid, cutoff], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok((owner.map(|(u, p)| (u, p.unwrap_or_default())), stale))
    })
    .await;
    let (Some((user_id, project_id)), stale) = (match rows {
        Ok(Ok(v)) => v,
        _ => return,
    }) else {
        return;
    };
    if stale.is_empty() {
        return;
    }
    let Some(token) = crate::github_ci::user_token(&state.db, &user_id) else {
        return;
    };
    let ci = crate::github_ci::CiService::new(state.db.clone());
    let mut merged = false;
    let mut green: Vec<(String, i64)> = vec![];
    for (repo, number) in stale {
        let snap = match ci.snapshot(&token, &repo, number.max(0) as u64).await {
            Ok(s) => s,
            Err(_) => {
                warn!(thread = %thread_id, repo, number, "PR snapshot failed; keeping stored values");
                continue;
            }
        };
        let (st, ck, sha) = (
            state_of(&snap),
            checks_of(&snap),
            snap["headSha"].as_str().map(str::to_string),
        );
        match state
            .db
            .connect()
            .and_then(|c| apply_snapshot(&c, thread_id, &repo, number, st, ck, sha.as_deref()))
        {
            Ok(flipped) => {
                merged |= flipped;
                if ck == "passing" && st == "open" {
                    green.push((repo.clone(), number));
                }
            }
            Err(e) => warn!(thread = %thread_id, error = %e, "failed to store PR snapshot"),
        }
    }
    if !project_id.is_empty() {
        for (repo, number) in green {
            crate::project_actions::on_pr_green(&state.db, &user_id, &project_id, &repo, number)
                .await;
        }
    }
    if merged && !project_id.is_empty() {
        release_merged(state, &user_id, &project_id, thread_id);
    }
}

/// A webhook says PR `repo#number` is now `state` / `head_sha` / `checks`
/// (each optional, `None` keeps the stored value) for rows owned by `owner`.
/// Returns `(user_id, project_id, thread_id)` of every row that just became
/// merged, for [`release_merged`].
pub fn apply_webhook(
    db: &DbHandle,
    owner: &str,
    repo: &str,
    number: i64,
    state: Option<&str>,
    head_sha: Option<&str>,
    checks: Option<&str>,
) -> Vec<(String, String, String)> {
    let Ok(conn) = db.connect() else {
        return vec![];
    };
    let rows: Vec<(String, String)> = conn
        .prepare("SELECT thread_id, COALESCE(project_id, '') FROM bot_thread_prs WHERE user_id = ?1 AND repo = ?2 AND number = ?3")
        .and_then(|mut s| {
            s.query_map(params![owner, repo, number], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect::<rusqlite::Result<Vec<_>>>()
        })
        .unwrap_or_default();
    let mut merged = vec![];
    for (thread_id, project_id) in rows {
        let stored: Option<(String, String)> = conn
            .query_row(
                "SELECT state, checks FROM bot_thread_prs WHERE thread_id = ?1 AND repo = ?2 AND number = ?3",
                params![thread_id, repo, number],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()
            .ok()
            .flatten();
        let Some((old_state, old_checks)) = stored else {
            continue;
        };
        match apply_snapshot(
            &conn,
            &thread_id,
            repo,
            number,
            state.unwrap_or(&old_state),
            checks.unwrap_or(&old_checks),
            head_sha,
        ) {
            Ok(true) => merged.push((owner.to_string(), project_id, thread_id)),
            Ok(false) => {}
            Err(e) => warn!(thread = %thread_id, error = %e, "failed to apply PR webhook"),
        }
    }
    merged
}

/// A signed GitHub `pull_request` / `check_suite` / `check_run` delivery:
/// update matching thread PR rows and release dependents of any that merged.
pub fn apply_webhook_event(state: &Arc<AppState>, owner: &str, gh_event: &str, payload: &Value) {
    let Some(repo) = payload
        .pointer("/repository/full_name")
        .and_then(Value::as_str)
    else {
        return;
    };
    let mut hits: Vec<(i64, Option<&str>, Option<&str>, Option<&str>)> = vec![];
    let checks_for = |c: &Value| -> &'static str {
        match (c["status"].as_str(), c["conclusion"].as_str()) {
            (Some("completed"), Some("success" | "neutral" | "skipped")) => "passing",
            (Some("completed"), Some(_)) => "failing",
            _ => "running",
        }
    };
    match gh_event {
        "pull_request" => {
            let pr = &payload["pull_request"];
            let Some(number) = pr["number"].as_i64() else {
                return;
            };
            let st = if pr["state"] == "closed" {
                if pr["merged"] == true {
                    "merged"
                } else {
                    "closed"
                }
            } else if pr["draft"] == true {
                "draft"
            } else {
                "open"
            };
            hits.push((
                number,
                Some(st),
                pr.pointer("/head/sha").and_then(Value::as_str),
                None,
            ));
        }
        "check_suite" | "check_run" => {
            let obj = &payload[gh_event];
            let ck = checks_for(obj);
            let sha = obj["head_sha"].as_str();
            for pr in obj["pull_requests"].as_array().into_iter().flatten() {
                if let Some(n) = pr["number"].as_i64() {
                    hits.push((n, None, sha, Some(ck)));
                }
            }
        }
        _ => return,
    }
    for (number, st, sha, ck) in hits {
        for (user, project, thread) in apply_webhook(&state.db, owner, repo, number, st, sha, ck) {
            if !project.is_empty() {
                release_merged(state, &user, &project, &thread);
            }
        }
        // Checks just went green on an open PR: re-ask about a merge the person
        // skipped (`project_actions::on_pr_green` asks at most once per PR).
        let green: Vec<String> = state
            .db
            .connect()
            .ok()
            .and_then(|c| {
                c.prepare("SELECT DISTINCT COALESCE(project_id, '') FROM bot_thread_prs WHERE user_id = ?1 AND repo = ?2 AND number = ?3 AND state = 'open' AND checks = 'passing'")
                    .and_then(|mut q| q.query_map(params![owner, repo, number], |r| r.get(0))?.collect::<rusqlite::Result<Vec<String>>>())
                    .ok()
            })
            .unwrap_or_default();
        for project in green.into_iter().filter(|p| !p.is_empty()) {
            let (db, owner, repo) = (state.db.clone(), owner.to_string(), repo.to_string());
            tokio::spawn(async move {
                crate::project_actions::on_pr_green(&db, &owner, &project, &repo, number).await;
            });
        }
    }
}

/// A PR of `thread_id` merged: start dependents whose gates are now met (the
/// same path as `approve-result` in `project_session_routes.rs`).
pub fn release_merged(state: &Arc<AppState>, user_id: &str, project_id: &str, thread_id: &str) {
    let ready = crate::coordinator_routes::ready_dependents(&state.db, project_id, thread_id);
    if ready.is_empty() {
        return;
    }
    let st = state.clone();
    let (user, project) = (user_id.to_string(), project_id.to_string());
    tokio::spawn(async move {
        let rt = crate::coordinator_routes::GizziCoordinator { state: st.clone() };
        crate::coordinator_routes::start_threads(&st.db, &rt, &user, &project, ready).await;
    });
}

/// The turn the worker gets for Create PR.
pub fn pull_request_prompt(branch: &str, draft: bool) -> String {
    let kind = if draft {
        "a draft pull request (`gh pr create --draft`)"
    } else {
        "a pull request (`gh pr create`)"
    };
    format!(
        "Open {kind} for this thread's work.\n\
         1. Commit any finished, uncommitted work on branch `{branch}`.\n\
         2. Push `{branch}` to origin (`git push -u origin {branch}`).\n\
         3. Run `gh pr create` from that branch with a short title and a body that says what changed and how to check it.\n\
         If a pull request for `{branch}` already exists, do not open another; use its URL.\n\
         End your reply with this line, exactly, using the real URL:\n\
         Opened PR: https://github.com/<owner>/<repo>/pull/<number>"
    )
}

fn conflict(code: &str, message: &str) -> Response {
    (
        StatusCode::CONFLICT,
        Json(json!({ "error": code, "message": message })),
    )
        .into_response()
}

/// `POST /threads/:id/pull-request {draft?}` (registered in `thread_router`).
pub async fn create_pull_request(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    Path(id): Path<String>,
    body: Bytes,
) -> Response {
    let draft = serde_json::from_slice::<Value>(&body)
        .ok()
        .and_then(|v| v.get("draft").and_then(Value::as_bool))
        .unwrap_or(false);
    let db = state.db.clone();
    let (tid, uid) = (id.clone(), user.user_id.clone());
    let row = tokio::task::spawn_blocking(move || {
        db.connect().and_then(|c| {
            c.query_row(
                "SELECT current_session_id, bot_id, status FROM bot_threads WHERE id = ?1 AND user_id = ?2",
                params![tid, uid],
                |r| Ok((r.get::<_, Option<String>>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?)),
            )
            .optional()
        })
    })
    .await;
    let (session, bot_id, status) = match row {
        Ok(Ok(Some(r))) => r,
        Ok(Ok(None)) => {
            return (
                StatusCode::NOT_FOUND,
                Json(json!({ "error": "thread_not_found" })),
            )
                .into_response()
        }
        _ => {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({ "error": "database error" })),
            )
                .into_response()
        }
    };
    let Some(session) = session else {
        return conflict(
            "no_branch",
            "This thread has no branch to open a pull request from.",
        );
    };
    let Some(branch) = crate::agent_session_routes::session_branch(&session).await else {
        return conflict(
            "no_branch",
            "This thread has no branch to open a pull request from.",
        );
    };
    let busy = crate::agent_session_routes::session_busy(&session)
        .await
        .unwrap_or(status == "working");
    if busy {
        return conflict("turn_running", "Wait for the current turn to finish.");
    }
    let turn_id = uuid::Uuid::new_v4().to_string();
    let prompt = pull_request_prompt(&branch, draft);
    let st = state.clone();
    tokio::spawn(async move {
        match crate::agent_session_routes::send_bot_turn(&st.db, &session, &bot_id, &prompt).await {
            Ok(reply) => {
                capture_reply(&st.db, &id, Some(&branch), &reply);
                refresh_thread(&st, &id).await;
            }
            Err(e) => warn!(thread = %id, error = %e, "create PR turn failed"),
        }
    });
    (StatusCode::ACCEPTED, Json(json!({ "turnId": turn_id }))).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn state(tag: &str) -> Arc<AppState> {
        let dir = std::env::temp_dir().join(format!(
            "allternit-thread-prs-{tag}-{}",
            uuid::Uuid::new_v4()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let state = crate::test_helpers::app_state(&dir).await;
        let conn = state.db.connect().unwrap();
        conn.execute("INSERT INTO agents (id, user_id, name, model, provider, is_bot, config) VALUES ('bot-1', 'user-a', 'ledger', 'm', 'p', 1, '{}')", []).unwrap();
        conn.execute(
            "INSERT INTO bot_threads (id, user_id, bot_id, project_id, kind, title, status, created_by, last_activity_at, created_at, updated_at)
             VALUES ('t1', 'user-a', 'bot-1', 'p1', 'task', 'Fix login', 'review', 'user', '2026-12-01T00:00:00Z', '2026-12-01T00:00:00Z', '2026-12-01T00:00:00Z')",
            [],
        )
        .unwrap();
        state
    }

    #[tokio::test]
    async fn webhook_merge_flips_row_for_owner_only() {
        let state = state("webhook").await;
        record_receipts(
            &state.db,
            "t1",
            None,
            "Opened PR: https://github.com/acme/web/pull/42",
        )
        .unwrap();
        assert!(apply_webhook(
            &state.db,
            "user-b",
            "acme/web",
            42,
            Some("merged"),
            None,
            None
        )
        .is_empty());
        let flipped = apply_webhook(
            &state.db,
            "user-a",
            "acme/web",
            42,
            Some("merged"),
            Some("abc123"),
            Some("passing"),
        );
        assert_eq!(
            flipped,
            vec![("user-a".to_string(), "p1".to_string(), "t1".to_string())]
        );
        // Merged once: a repeat delivery does not release again.
        assert!(apply_webhook(
            &state.db,
            "user-a",
            "acme/web",
            42,
            Some("merged"),
            None,
            None
        )
        .is_empty());
        let prs = prs_for_thread(&state.db.connect().unwrap(), "t1").unwrap();
        assert_eq!(
            (
                prs[0].state.as_str(),
                prs[0].checks.as_str(),
                prs[0].head_sha.as_str()
            ),
            ("merged", "passing", "abc123")
        );
        // release_merged(flipped) -> ready_dependents starts waiting dependents (same path as refresh_thread).
    }

    #[tokio::test]
    async fn receipt_lines_upsert_one_row_per_pr() {
        let state = state("receipts").await;
        let reply = "Pushed the fix.\nOpened PR: https://github.com/acme/web/pull/42\nOpened PR: https://github.com/acme/web/pull/42\nnot a receipt: https://github.com/acme/web/pull/7";
        assert_eq!(
            record_receipts(&state.db, "t1", Some("fix/login"), reply).unwrap(),
            1
        );
        // The same receipt again keeps one row and its branch.
        assert_eq!(
            record_receipts(
                &state.db,
                "t1",
                None,
                "Opened PR: https://github.com/acme/web/pull/42"
            )
            .unwrap(),
            1
        );
        let conn = state.db.connect().unwrap();
        let prs = prs_for_thread(&conn, "t1").unwrap();
        assert_eq!(
            prs,
            vec![PrRef {
                repo: "acme/web".into(),
                number: 42,
                url: "https://github.com/acme/web/pull/42".into(),
                state: "open".into(),
                checks: "none".into(),
                head_sha: String::new()
            }]
        );
        let (project, user): (String, String) = conn
            .query_row(
                "SELECT project_id, user_id FROM bot_thread_prs WHERE thread_id = 't1'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!((project.as_str(), user.as_str()), ("p1", "user-a"));
        assert_eq!(
            stored_branch(&conn, "t1").unwrap().as_deref(),
            Some("fix/login")
        );
        // A snapshot that reports merged flips the row once.
        assert!(apply_snapshot(
            &conn,
            "t1",
            "acme/web",
            42,
            "merged",
            "passing",
            Some("abc")
        )
        .unwrap());
        assert!(!apply_snapshot(&conn, "t1", "acme/web", 42, "merged", "passing", None).unwrap());
    }

    async fn post(state: &Arc<AppState>, uri: &str, user_id: &str) -> (StatusCode, Value) {
        use http_body_util::BodyExt;
        use tower::ServiceExt;
        let user = AuthUser {
            user_id: user_id.into(),
            email: None,
            name: None,
            avatar_url: None,
            tenant_id: None,
            organization_id: None,
            organization_role: None,
            organization_slug: None,
        };
        let req = axum::http::Request::builder()
            .method("POST")
            .uri(uri)
            .extension(user)
            .header("content-type", "application/json")
            .body(axum::body::Body::from(r#"{"draft":true}"#))
            .unwrap();
        let resp = crate::thread_routes::thread_router()
            .with_state(state.clone())
            .oneshot(req)
            .await
            .unwrap();
        let status = resp.status();
        let bytes = resp.into_body().collect().await.unwrap().to_bytes();
        (
            status,
            serde_json::from_slice(&bytes).unwrap_or(Value::Null),
        )
    }

    #[tokio::test]
    async fn create_pr_without_a_branch_is_409_no_branch() {
        let state = state("no-branch").await;
        // t1 has no session, so no worktree branch: nothing to push.
        let (status, body) = post(&state, "/threads/t1/pull-request", "user-a").await;
        assert_eq!(status, StatusCode::CONFLICT);
        assert_eq!(body["error"], "no_branch");
        // Another user's thread is not found, not a conflict.
        let (status, body) = post(&state, "/threads/t1/pull-request", "user-b").await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        assert_eq!(body["error"], "thread_not_found");
    }

    #[test]
    fn snapshot_state_and_checks() {
        assert_eq!(state_of(&json!({"state": "open", "draft": true})), "draft");
        assert_eq!(
            state_of(&json!({"state": "merged", "draft": true})),
            "merged"
        );
        assert_eq!(checks_of(&json!({"checks": []})), "none");
        assert_eq!(
            checks_of(
                &json!({"checks": [{"status": "completed", "conclusion": "success"}, {"status": "in_progress", "conclusion": null}]})
            ),
            "running"
        );
        assert_eq!(
            checks_of(
                &json!({"checks": [{"status": "completed", "conclusion": "failure"}, {"status": "in_progress", "conclusion": null}]})
            ),
            "failing"
        );
        assert_eq!(
            checks_of(&json!({"checks": [{"status": "completed", "conclusion": "success"}]})),
            "passing"
        );
    }
}
