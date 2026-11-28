//! PR ledger and bot report card (plan: eng-bot-templates, decisions 10-11).
//!
//! The ledger is the existing `bot_events` table: no migration. Event types
//! `pr.opened`, `pr.merged`, `pr.closed`, `pr.review`; payload
//! `{repo, number, url[, reviewId]}`; idempotency key
//! `pr:<repo>#<n>:<type>[:<review id>]`. `append_event` already dedupes on
//! `UNIQUE(bot_id, idempotency_key)`, so a repeated receipt or delivery is
//! one row.
//!
//! Only a bot's own reply can open a ledger entry: the receipt line
//! `Opened PR: https://github.com/<owner>/<repo>/pull/<n>`. Bots act as the
//! user's GitHub account, so a webhook cannot tell who opened a PR. Signed
//! webhook deliveries only move a PR the ledger already holds to merged,
//! closed or reviewed.

use chrono::{DateTime, Duration, Utc};
use rusqlite::params;
use serde::Serialize;
use serde_json::{json, Value};
use tracing::warn;

use crate::bot_event_routes::{append_event, ActorBody, AppendEventBody};
use crate::db::DbHandle;

const RECEIPT_PREFIX: &str = "Opened PR: https://github.com/";

/// `owner/repo` as GitHub allows it (same rule as the webhook triggers).
fn valid_repo(s: &str) -> bool {
    let part = |p: &str| !p.is_empty() && p.len() <= 100 && p.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-')) && !p.chars().all(|c| c == '.');
    matches!(s.split_once('/'), Some((o, n)) if part(o) && part(n))
}

/// Receipt lines in a bot reply, deduped, in order of first appearance.
pub fn parse_receipts(reply: &str) -> Vec<(String, i64)> {
    let mut out: Vec<(String, i64)> = Vec::new();
    for line in reply.lines() {
        let Some(rest) = line.trim().strip_prefix(RECEIPT_PREFIX) else { continue };
        let parts: Vec<&str> = rest.split('/').collect();
        if parts.len() != 4 || parts[2] != "pull" {
            continue;
        }
        let repo = format!("{}/{}", parts[0], parts[1]);
        if !valid_repo(&repo) || parts[3].is_empty() || !parts[3].chars().all(|c| c.is_ascii_digit()) {
            continue;
        }
        let Ok(number) = parts[3].parse::<i64>() else { continue };
        if number < 1 || out.iter().any(|(r, n)| *r == repo && *n == number) {
            continue;
        }
        out.push((repo, number));
    }
    out
}

fn pr_url(repo: &str, number: i64) -> String {
    format!("https://github.com/{repo}/pull/{number}")
}

fn ledger_append(db: &DbHandle, bot_id: &str, event_type: &str, repo: &str, number: i64, review_id: Option<i64>, decided_at: Option<&str>, actor: ActorBody, occurred_at: &str) -> Result<bool, rusqlite::Error> {
    let mut payload = json!({ "repo": repo, "number": number, "url": pr_url(repo, number) });
    if let Some(d) = decided_at {
        payload["decidedAt"] = json!(d);
    }
    let mut key = format!("pr:{repo}#{number}:{event_type}");
    if let Some(id) = review_id {
        payload["reviewId"] = json!(id);
        key.push_str(&format!(":{id}"));
    }
    let body = AppendEventBody {
        event_type: event_type.to_string(),
        actor,
        payload,
        occurred_at: None,
        session_id: None,
        goal_id: None,
        wih_id: None,
        task_id: None,
        run_id: None,
        idempotency_key: Some(key),
    };
    append_event(db, bot_id, &body, occurred_at).map(|(_, inserted)| inserted)
}

fn owns_bot(db: &DbHandle, owner: &str, bot_id: &str) -> bool {
    db.connect()
        .and_then(|c| c.query_row("SELECT EXISTS(SELECT 1 FROM agents WHERE id = ?1 AND user_id = ?2)", params![bot_id, owner], |r| r.get::<_, bool>(0)))
        .unwrap_or(false)
}

/// Record a `pr.opened` for every receipt line in `reply`. Returns how many
/// were new. Never fails the caller: a ledger problem is logged.
pub fn record_receipts(db: &DbHandle, owner: &str, bot_id: &str, reply: &str) -> usize {
    let receipts = parse_receipts(reply);
    if receipts.is_empty() || !owns_bot(db, owner, bot_id) {
        return 0;
    }
    let now = Utc::now().to_rfc3339();
    let mut added = 0;
    for (repo, number) in receipts {
        let actor = ActorBody { r#type: "bot".into(), id: bot_id.to_string() };
        match ledger_append(db, bot_id, "pr.opened", &repo, number, None, None, actor, &now) {
            Ok(true) => added += 1,
            Ok(false) => {}
            Err(e) => warn!(bot_id, repo, number, error = %e, "failed to ledger PR receipt"),
        }
    }
    added
}

/// A signed GitHub `pull_request` / `pull_request_review` delivery: for a PR
/// already in this owner's ledger, append merged / closed / review to the
/// bot(s) that opened it. Never creates `pr.opened`. Returns events added.
pub fn record_pr_webhook(db: &DbHandle, owner: &str, github_event: &str, payload: &Value) -> usize {
    let action = payload.get("action").and_then(Value::as_str).unwrap_or("");
    let repo = payload.pointer("/repository/full_name").and_then(Value::as_str).unwrap_or("");
    let number = payload.pointer("/pull_request/number").and_then(Value::as_i64).unwrap_or(0);
    if !valid_repo(repo) || number < 1 {
        return 0;
    }
    let now = Utc::now().to_rfc3339();
    let at = |ptr: &str| payload.pointer(ptr).and_then(Value::as_str).map(str::to_string).unwrap_or_else(|| now.clone());
    let (event_type, review_id, occurred_at) = match (github_event, action) {
        ("pull_request", "closed") => {
            if payload.pointer("/pull_request/merged").and_then(Value::as_bool) == Some(true) {
                ("pr.merged", None, at("/pull_request/merged_at"))
            } else {
                ("pr.closed", None, at("/pull_request/closed_at"))
            }
        }
        ("pull_request_review", "submitted") => match payload.pointer("/review/id").and_then(Value::as_i64) {
            Some(id) => ("pr.review", Some(id), at("/review/submitted_at")),
            None => return 0,
        },
        _ => return 0,
    };
    let bots: Vec<String> = match db.connect().and_then(|conn| {
        let mut stmt = conn.prepare(
            "SELECT DISTINCT e.bot_id FROM bot_events e JOIN agents a ON a.id = e.bot_id
             WHERE a.user_id = ?1 AND e.event_type = 'pr.opened'
               AND json_extract(e.payload, '$.repo') = ?2 AND json_extract(e.payload, '$.number') = ?3",
        )?;
        let rows = stmt.query_map(params![owner, repo, number], |r| r.get::<_, String>(0))?;
        rows.collect::<Result<Vec<_>, _>>()
    }) {
        Ok(b) => b,
        Err(e) => {
            warn!(repo, number, error = %e, "failed to look up PR in ledger");
            return 0;
        }
    };
    let mut added = 0;
    for bot in bots {
        let actor = ActorBody { r#type: "webhook".into(), id: "github".into() };
        match ledger_append(db, &bot, event_type, repo, number, review_id, matches!(event_type, "pr.merged" | "pr.closed").then_some(occurred_at.as_str()), actor, &occurred_at) {
            Ok(true) => added += 1,
            Ok(false) => {}
            Err(e) => warn!(bot, repo, number, error = %e, "failed to ledger PR webhook"),
        }
    }
    added
}

// ─── Report card ────────────────────────────────────────────────────────────

/// One ledger row the fold reads.
#[derive(Debug, Clone)]
pub struct LedgerEvent {
    pub event_type: String,
    pub payload: Value,
    pub occurred_at: String,
}

#[derive(Debug, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PrCounts {
    pub opened: i64,
    pub merged: i64,
    pub closed_unmerged: i64,
    pub open: i64,
}

#[derive(Debug, Serialize, PartialEq)]
pub struct RunCounts {
    pub completed: i64,
    pub failed: i64,
}

#[derive(Debug, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ReportItem {
    pub repo: String,
    pub number: i64,
    pub url: String,
    pub state: String,
    pub opened_at: String,
    pub decided_at: Option<String>,
}

#[derive(Debug, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ReportCard {
    pub window_days: i64,
    pub prs: PrCounts,
    pub median_hours_to_decision: Option<f64>,
    pub review_rounds: Option<f64>,
    pub runs: RunCounts,
    pub items: Vec<ReportItem>,
}

fn parse_time(s: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(s).ok().map(|d| d.with_timezone(&Utc))
}

/// When a merge or close happened: payload `decidedAt` (GitHub's merged_at /
/// closed_at) wins over the row's `occurred_at` (when we recorded it).
fn decision_time(e: &LedgerEvent) -> Option<DateTime<Utc>> {
    e.payload.get("decidedAt").and_then(Value::as_str).and_then(parse_time).or_else(|| parse_time(&e.occurred_at))
}

fn pr_key(e: &LedgerEvent) -> Option<(String, i64)> {
    Some((e.payload.get("repo")?.as_str()?.to_string(), e.payload.get("number")?.as_i64()?))
}

/// Fold ledger events (any order) into the card for the `window_days` ending
/// at `now`. PRs and runs count by when they happened inside the window; a
/// PR opened in the window is decided by a merge or close at any later time.
pub fn fold(events: &[LedgerEvent], window_days: i64, now: DateTime<Utc>) -> ReportCard {
    let since = now - Duration::days(window_days);
    let in_window = |e: &LedgerEvent| parse_time(&e.occurred_at).is_some_and(|t| t >= since && t <= now);

    let mut runs = RunCounts { completed: 0, failed: 0 };
    for e in events.iter().filter(|e| in_window(e)) {
        match e.event_type.as_str() {
            "routine.completed" => runs.completed += 1,
            "routine.failed" => runs.failed += 1,
            _ => {}
        }
    }

    let mut opened: Vec<&LedgerEvent> = events.iter().filter(|e| e.event_type == "pr.opened" && in_window(e)).collect();
    opened.sort_by_key(|e| parse_time(&e.occurred_at));
    let mut seen: Vec<(String, i64)> = Vec::new();
    let mut items = Vec::new();
    let (mut merged, mut closed, mut open) = (0, 0, 0);
    let mut hours: Vec<f64> = Vec::new();
    let mut review_counts: Vec<f64> = Vec::new();
    for o in opened {
        let Some(key) = pr_key(o) else { continue };
        if seen.contains(&key) {
            continue;
        }
        seen.push(key.clone());
        let opened_at = parse_time(&o.occurred_at);
        // The first merge or close after opening decides the PR.
        let decision = events
            .iter()
            .filter(|e| matches!(e.event_type.as_str(), "pr.merged" | "pr.closed") && pr_key(e).as_ref() == Some(&key))
            .filter_map(|e| decision_time(e).map(|t| (t, e)))
            .filter(|(t, _)| Some(*t) >= opened_at)
            .min_by_key(|(t, _)| *t);
        let (state, decided_at) = match &decision {
            Some((t, e)) if e.event_type == "pr.merged" => ("merged", Some(t.to_rfc3339())),
            Some((t, _)) => ("closed", Some(t.to_rfc3339())),
            None => ("open", None),
        };
        match state {
            "merged" => merged += 1,
            "closed" => closed += 1,
            _ => open += 1,
        }
        if let (Some((t, _)), Some(start)) = (&decision, opened_at) {
            hours.push((*t - start).num_seconds() as f64 / 3600.0);
            let reviews = events.iter().filter(|e| e.event_type == "pr.review" && pr_key(e).as_ref() == Some(&key)).count();
            review_counts.push(reviews as f64);
        }
        items.push(ReportItem {
            repo: key.0.clone(),
            number: key.1,
            url: pr_url(&key.0, key.1),
            state: state.to_string(),
            opened_at: o.occurred_at.clone(),
            decided_at,
        });
    }
    hours.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let median = match hours.len() {
        0 => None,
        n if n % 2 == 1 => Some(hours[n / 2]),
        n => Some((hours[n / 2 - 1] + hours[n / 2]) / 2.0),
    };
    let rounds = (!review_counts.is_empty()).then(|| review_counts.iter().sum::<f64>() / review_counts.len() as f64);
    ReportCard {
        window_days,
        prs: PrCounts { opened: items.len() as i64, merged, closed_unmerged: closed, open },
        median_hours_to_decision: median,
        review_rounds: rounds,
        runs,
        items,
    }
}

/// Load the ledger rows the card reads for one bot: all `pr.*` events (a PR
/// opened in the window may be decided later) and recent routine runs.
pub fn load_events(db: &DbHandle, bot_id: &str, window_days: i64) -> Result<Vec<LedgerEvent>, rusqlite::Error> {
    let conn = db.connect()?;
    let since = (Utc::now() - Duration::days(window_days)).to_rfc3339();
    let mut stmt = conn.prepare(
        "SELECT event_type, payload, occurred_at FROM bot_events
         WHERE bot_id = ?1 AND (event_type LIKE 'pr.%' OR (event_type IN ('routine.completed', 'routine.failed') AND occurred_at >= ?2))
         ORDER BY seq ASC",
    )?;
    let rows = stmt.query_map(params![bot_id, since], |r| {
        let payload: String = r.get(1)?;
        Ok(LedgerEvent { event_type: r.get(0)?, payload: serde_json::from_str(&payload).unwrap_or(Value::Null), occurred_at: r.get(2)? })
    })?;
    rows.collect()
}

// ─── Reconcile with GitHub ──────────────────────────────────────────────────

const RECONCILE_MAX_PRS: usize = 20;
const RECONCILE_EVERY: std::time::Duration = std::time::Duration::from_secs(600);

type FetchFuture<'a> = std::pin::Pin<Box<dyn std::future::Future<Output = Result<Value, ()>> + Send + 'a>>;

/// One GitHub GET (path like `/repos/a/b/pulls/1`). Abstract so tests never
/// touch the network; any failure is just `Err(())`.
pub trait PrFetcher: Send + Sync {
    fn get<'a>(&'a self, path: &'a str) -> FetchFuture<'a>;
}

/// Real fetcher: the user's own GitHub token through `github_ci`'s client.
pub struct GithubFetcher {
    svc: crate::github_ci::CiService,
    token: String,
}

impl GithubFetcher {
    /// None when the owner has no connected GitHub account.
    pub fn for_user(db: &DbHandle, owner: &str) -> Option<Self> {
        let token = crate::github_ci::user_token(db, owner)?;
        Some(Self { svc: crate::github_ci::CiService::new(db.clone()), token })
    }
}

impl PrFetcher for GithubFetcher {
    fn get<'a>(&'a self, path: &'a str) -> FetchFuture<'a> {
        Box::pin(async move { self.svc.get(&self.token, path).await.map_err(|_| ()) })
    }
}

fn reconcile_cache() -> &'static std::sync::Mutex<std::collections::HashMap<String, std::time::Instant>> {
    static CACHE: std::sync::OnceLock<std::sync::Mutex<std::collections::HashMap<String, std::time::Instant>>> = std::sync::OnceLock::new();
    CACHE.get_or_init(Default::default)
}

/// True (and starts the 10-minute window) if `bot_id` has not reconciled recently.
fn cache_allows(bot_id: &str) -> bool {
    let Ok(mut m) = reconcile_cache().lock() else { return false };
    let now = std::time::Instant::now();
    if m.get(bot_id).is_some_and(|t| now.duration_since(*t) < RECONCILE_EVERY) {
        return false;
    }
    m.insert(bot_id.to_string(), now);
    true
}

/// PRs the ledger holds as still open, newest opened first, at most `max`.
fn open_prs(events: &[LedgerEvent], max: usize) -> Vec<(String, i64)> {
    let mut opened: Vec<&LedgerEvent> = events.iter().filter(|e| e.event_type == "pr.opened").collect();
    opened.sort_by_key(|e| std::cmp::Reverse(parse_time(&e.occurred_at)));
    let mut out: Vec<(String, i64)> = Vec::new();
    for o in opened {
        let Some(key) = pr_key(o) else { continue };
        let decided = events.iter().any(|e| matches!(e.event_type.as_str(), "pr.merged" | "pr.closed") && pr_key(e).as_ref() == Some(&key));
        if !decided && !out.contains(&key) {
            out.push(key);
            if out.len() == max {
                break;
            }
        }
    }
    out
}

/// Ask GitHub about the bot's still-open PRs and append merged / closed /
/// review events it has not recorded. At most once per bot per 10 minutes.
/// Never creates `pr.opened`; any GitHub failure skips that PR silently.
/// Returns events added.
pub async fn reconcile(db: &DbHandle, bot_id: &str, fetcher: &dyn PrFetcher) -> usize {
    if !cache_allows(bot_id) {
        return 0;
    }
    let events = match load_events(db, bot_id, 365) {
        Ok(e) => e,
        Err(_) => return 0,
    };
    let mut added = 0;
    for (repo, number) in open_prs(&events, RECONCILE_MAX_PRS) {
        if !valid_repo(&repo) {
            continue;
        }
        let base = format!("/repos/{repo}/pulls/{number}");
        let Ok(pr) = fetcher.get(&base).await else { continue };
        let actor = || ActorBody { r#type: "webhook".into(), id: "github".into() };
        let now = Utc::now().to_rfc3339();
        if pr["state"].as_str() == Some("closed") {
            let merged_at = pr["merged_at"].as_str().filter(|s| parse_time(s).is_some());
            let closed_at = pr["closed_at"].as_str().filter(|s| parse_time(s).is_some());
            let decision = match (merged_at, closed_at) {
                (Some(m), _) => Some(("pr.merged", m)),
                (None, Some(c)) => Some(("pr.closed", c)),
                _ => None,
            };
            if let Some((ty, at)) = decision {
                if matches!(ledger_append(db, bot_id, ty, &repo, number, None, Some(at), actor(), &now), Ok(true)) {
                    added += 1;
                }
            }
        }
        let Ok(reviews) = fetcher.get(&format!("{base}/reviews")).await else { continue };
        for r in reviews.as_array().into_iter().flatten() {
            let (Some(id), Some(at)) = (r["id"].as_i64(), r["submitted_at"].as_str().filter(|s| parse_time(s).is_some())) else { continue };
            if matches!(ledger_append(db, bot_id, "pr.review", &repo, number, Some(id), None, actor(), at), Ok(true)) {
                added += 1;
            }
        }
    }
    added
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ev(t: &str, repo: &str, n: i64, at: &str) -> LedgerEvent {
        LedgerEvent { event_type: t.into(), payload: json!({ "repo": repo, "number": n }), occurred_at: at.into() }
    }
    fn now() -> DateTime<Utc> {
        parse_time("2026-11-28T12:00:00Z").unwrap()
    }

    #[test]
    fn parser_reads_receipt_lines_with_text_around() {
        let reply = "Done.\nOpened PR: https://github.com/acme/web/pull/12\nthanks\n  Opened PR: https://github.com/acme/api.v2/pull/7  ";
        assert_eq!(parse_receipts(reply), vec![("acme/web".to_string(), 12), ("acme/api.v2".to_string(), 7)]);
    }

    #[test]
    fn parser_rejects_bad_owner_number_and_shape() {
        let reply = "Opened PR: https://github.com/ac me/web/pull/1\nOpened PR: https://github.com/../web/pull/1\nOpened PR: https://github.com/acme/web/pull/0\nOpened PR: https://github.com/acme/web/pull/x\nOpened PR: https://github.com/acme/web/issues/3\nOpened PR: https://github.com/acme/web/pull/4/files\nI Opened PR: https://github.com/acme/web/pull/5";
        assert!(parse_receipts(reply).is_empty());
    }

    #[test]
    fn parser_dedupes() {
        let reply = "Opened PR: https://github.com/a/b/pull/1\nOpened PR: https://github.com/a/b/pull/1\nOpened PR: https://github.com/a/b/pull/2";
        assert_eq!(parse_receipts(reply), vec![("a/b".to_string(), 1), ("a/b".to_string(), 2)]);
    }

    #[test]
    fn fold_window_median_open_and_decided() {
        let events = vec![
            ev("pr.opened", "a/b", 1, "2026-11-20T00:00:00Z"),
            ev("pr.merged", "a/b", 1, "2026-11-20T04:00:00Z"),
            ev("pr.review", "a/b", 1, "2026-11-20T02:00:00Z"),
            ev("pr.review", "a/b", 1, "2026-11-20T03:00:00Z"),
            ev("pr.opened", "a/b", 2, "2026-11-21T00:00:00Z"),
            ev("pr.closed", "a/b", 2, "2026-11-21T10:00:00Z"),
            ev("pr.opened", "a/b", 3, "2026-11-25T00:00:00Z"),
            // outside a 30-day window
            ev("pr.opened", "a/b", 4, "2026-09-01T00:00:00Z"),
            ev("routine.completed", "-", 0, "2026-11-26T00:00:00Z"),
            ev("routine.failed", "-", 0, "2026-11-26T01:00:00Z"),
            ev("routine.completed", "-", 0, "2026-08-01T00:00:00Z"),
        ];
        let card = fold(&events, 30, now());
        assert_eq!(card.prs, PrCounts { opened: 3, merged: 1, closed_unmerged: 1, open: 1 });
        assert_eq!(card.median_hours_to_decision, Some(7.0)); // median of 4h and 10h
        assert_eq!(card.review_rounds, Some(1.0)); // (2 + 0) / 2
        assert_eq!(card.runs, RunCounts { completed: 1, failed: 1 });
        assert_eq!(card.items.len(), 3);
        assert_eq!(card.items[2].state, "open");
        assert!(card.items[2].decided_at.is_none());
        let v = serde_json::to_value(&card).unwrap();
        assert_eq!(v["windowDays"], 30);
        assert_eq!(v["prs"]["closedUnmerged"], 1);
        assert_eq!(v["items"][0]["openedAt"], "2026-11-20T00:00:00Z");
    }

    #[test]
    fn fold_with_nothing_decided_is_null() {
        let card = fold(&[ev("pr.opened", "a/b", 1, "2026-11-27T00:00:00Z")], 7, now());
        assert_eq!(card.median_hours_to_decision, None);
        assert_eq!(card.review_rounds, None);
        assert_eq!(card.prs.open, 1);
    }

    async fn setup(tag: &str) -> std::sync::Arc<crate::AppState> {
        let dir = std::env::temp_dir().join(format!("allternit-pr-ledger-{tag}-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let state = crate::test_helpers::app_state(&dir).await;
        let conn = state.db.connect().unwrap();
        conn.execute("INSERT INTO agents (id, user_id, name, model, provider) VALUES ('bot-1', 'user-a', 'Bot', 'm', 'p')", []).unwrap();
        state
    }

    fn count(state: &crate::AppState, ty: &str) -> i64 {
        state.db.connect().unwrap().query_row("SELECT COUNT(*) FROM bot_events WHERE bot_id = 'bot-1' AND event_type = ?1", params![ty], |r| r.get(0)).unwrap()
    }

    #[tokio::test]
    async fn the_same_receipt_twice_is_one_pr_opened() {
        let state = setup("idem").await;
        let reply = "Opened PR: https://github.com/a/b/pull/9";
        assert_eq!(record_receipts(&state.db, "user-a", "bot-1", reply), 1);
        assert_eq!(record_receipts(&state.db, "user-a", "bot-1", reply), 0);
        assert_eq!(count(&state, "pr.opened"), 1);
        // another owner cannot write to this bot's ledger
        assert_eq!(record_receipts(&state.db, "user-b", "bot-1", "Opened PR: https://github.com/a/b/pull/10"), 0);
    }

    #[tokio::test]
    async fn webhooks_update_only_prs_the_ledger_knows() {
        let state = setup("hook").await;
        record_receipts(&state.db, "user-a", "bot-1", "Opened PR: https://github.com/a/b/pull/9");
        let merged = |n: i64| json!({"action": "closed", "repository": {"full_name": "a/b"}, "pull_request": {"number": n, "merged": true, "merged_at": "2026-11-28T01:00:00Z"}});
        assert_eq!(record_pr_webhook(&state.db, "user-a", "pull_request", &merged(77)), 0);
        assert_eq!(record_pr_webhook(&state.db, "user-a", "pull_request", &merged(9)), 1);
        assert_eq!(record_pr_webhook(&state.db, "user-a", "pull_request", &merged(9)), 0);
        assert_eq!(record_pr_webhook(&state.db, "user-b", "pull_request", &merged(9)), 0);
        let review = json!({"action": "submitted", "repository": {"full_name": "a/b"}, "pull_request": {"number": 9}, "review": {"id": 5}});
        assert_eq!(record_pr_webhook(&state.db, "user-a", "pull_request_review", &review), 1);
        let closed = json!({"action": "closed", "repository": {"full_name": "a/b"}, "pull_request": {"number": 9, "merged": false}});
        assert_eq!(record_pr_webhook(&state.db, "user-a", "pull_request", &closed), 1);
        assert_eq!((count(&state, "pr.opened"), count(&state, "pr.merged"), count(&state, "pr.review"), count(&state, "pr.closed")), (1, 1, 1, 1));
        // an unknown PR never creates pr.opened
        assert_eq!(count(&state, "pr.opened"), 1);
    }

    #[test]
    fn fold_prefers_payload_decided_at() {
        let mut merged = ev("pr.merged", "a/b", 1, "2026-11-27T00:00:00Z"); // recorded late
        merged.payload["decidedAt"] = json!("2026-11-20T06:00:00Z");
        let card = fold(&[ev("pr.opened", "a/b", 1, "2026-11-20T00:00:00Z"), merged], 30, now());
        assert_eq!(card.median_hours_to_decision, Some(6.0));
        assert_eq!(card.items[0].decided_at.as_deref(), Some("2026-11-20T06:00:00+00:00"));
    }

    struct Fake {
        calls: std::sync::Mutex<Vec<String>>,
        pulls: std::collections::HashMap<String, Value>,
        reviews: Value,
        fail: bool,
    }
    impl PrFetcher for Fake {
        fn get<'a>(&'a self, path: &'a str) -> FetchFuture<'a> {
            Box::pin(async move {
                self.calls.lock().unwrap().push(path.to_string());
                if self.fail {
                    return Err(());
                }
                if path.ends_with("/reviews") {
                    return Ok(self.reviews.clone());
                }
                self.pulls.get(path).cloned().ok_or(())
            })
        }
    }
    fn fake(pulls: &[(&str, Value)], reviews: Value, fail: bool) -> Fake {
        Fake { calls: Default::default(), pulls: pulls.iter().map(|(k, v)| (k.to_string(), v.clone())).collect(), reviews, fail }
    }
    fn add_bot(state: &crate::AppState, id: &str) {
        state.db.connect().unwrap().execute("INSERT INTO agents (id, user_id, name, model, provider) VALUES (?1, 'user-a', 'Bot', 'm', 'p')", params![id]).unwrap();
    }
    fn count_b(state: &crate::AppState, bot: &str, ty: &str) -> i64 {
        state.db.connect().unwrap().query_row("SELECT COUNT(*) FROM bot_events WHERE bot_id = ?1 AND event_type = ?2", params![bot, ty], |r| r.get(0)).unwrap()
    }
    fn open_two(state: &crate::AppState, bot: &str) {
        record_receipts(&state.db, "user-a", bot, "Opened PR: https://github.com/a/b/pull/1\nOpened PR: https://github.com/a/b/pull/2");
    }

    #[tokio::test]
    async fn reconcile_open_to_merged_and_closed_with_reviews_once() {
        let state = setup("recon").await;
        add_bot(&state, "bot-r1");
        open_two(&state, "bot-r1");
        let f = fake(
            &[
                ("/repos/a/b/pulls/1", json!({"state": "closed", "merged_at": "2026-11-28T01:00:00Z", "closed_at": "2026-11-28T01:00:00Z"})),
                ("/repos/a/b/pulls/2", json!({"state": "closed", "merged_at": null, "closed_at": "2026-11-28T02:00:00Z"})),
            ],
            json!([{"id": 11, "submitted_at": "2026-11-28T00:30:00Z"}, {"id": 12}]),
            false,
        );
        // 2 decisions + review 11 on each PR (12 is pending: no submitted_at)
        assert_eq!(reconcile(&state.db, "bot-r1", &f).await, 4);
        assert_eq!((count_b(&state, "bot-r1", "pr.opened"), count_b(&state, "bot-r1", "pr.merged"), count_b(&state, "bot-r1", "pr.closed"), count_b(&state, "bot-r1", "pr.review")), (2, 1, 1, 2));
        let events = load_events(&state.db, "bot-r1", 30).unwrap();
        let merged = events.iter().find(|e| e.event_type == "pr.merged").unwrap();
        assert_eq!(merged.payload["decidedAt"], "2026-11-28T01:00:00Z");
        // decided PRs are no longer open, so a later pass (cache cleared) asks nothing
        reconcile_cache().lock().unwrap().remove("bot-r1");
        let before = f.calls.lock().unwrap().len();
        assert_eq!(reconcile(&state.db, "bot-r1", &f).await, 0);
        assert_eq!(f.calls.lock().unwrap().len(), before);
    }

    #[tokio::test]
    async fn reconcile_open_pr_gets_reviews_once_and_cache_skips_second_call() {
        let state = setup("recon-open").await;
        add_bot(&state, "bot-r2");
        record_receipts(&state.db, "user-a", "bot-r2", "Opened PR: https://github.com/a/b/pull/1");
        let f = fake(&[("/repos/a/b/pulls/1", json!({"state": "open"}))], json!([{"id": 5, "submitted_at": "2026-11-28T00:30:00Z"}]), false);
        assert_eq!(reconcile(&state.db, "bot-r2", &f).await, 1);
        let calls = f.calls.lock().unwrap().len();
        assert_eq!(reconcile(&state.db, "bot-r2", &f).await, 0); // cache
        assert_eq!(f.calls.lock().unwrap().len(), calls);
        reconcile_cache().lock().unwrap().remove("bot-r2");
        assert_eq!(reconcile(&state.db, "bot-r2", &f).await, 0); // review already in ledger
        assert_eq!((count_b(&state, "bot-r2", "pr.review"), count_b(&state, "bot-r2", "pr.merged")), (1, 0));
    }

    #[tokio::test]
    async fn reconcile_error_changes_nothing() {
        let state = setup("recon-err").await;
        add_bot(&state, "bot-r3");
        open_two(&state, "bot-r3");
        let f = fake(&[], json!([]), true);
        assert_eq!(reconcile(&state.db, "bot-r3", &f).await, 0);
        assert_eq!((count_b(&state, "bot-r3", "pr.opened"), count_b(&state, "bot-r3", "pr.merged"), count_b(&state, "bot-r3", "pr.closed"), count_b(&state, "bot-r3", "pr.review")), (2, 0, 0, 0));
    }
}
