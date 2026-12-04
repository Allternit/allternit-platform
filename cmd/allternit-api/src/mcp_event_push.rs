//! MCP Events pushes (C6, decision D): what the runtime tells the owner's devices.
//!
//! Push is ON for an approval that needs the person (`mcp_event_approval`), a watch that needs
//! them (`mcp_watch_attention`: reauth, lapsed, budget) and an act wake that finished
//! (`mcp_event`); it is OFF for every raw event unless the user chose Push for that exact
//! `<connectorId>:<event>` key. Each send is gated by the user's notify prefs
//! ([`crate::event_notify_prefs`]): Mute sends nothing, Digest sends nothing now (the digest
//! summary is not built here), Push sends. Defaults for the three keys below live in
//! `event_notify_prefs::default_mode`.
//!
//! The send is [`crate::computer_block::push_to_owner`] (relay-signed `POST /push/notify/:runtime_id`
//! on cloud-api). Tap targets are built there from `thread_id` and `bot_id`: the chat thread, or
//! the Needs-you inbox when no thread is known.
//!
//! Digest-mode events wait in `event_digest_queue` (V333); [`run_digests`] sends one summary per
//! user per digest window, counted from the first queued item (decision C).
//!
//! There is no "app is open" signal in the runtime, so a finished act wake always sends (subject
//! to prefs); the phone and web push workers already hold a push while the app is in front.

use std::sync::Arc;

use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};

use crate::event_notify_prefs::{mode_for, Mode};
use crate::AppState;

pub const KEY_APPROVAL: &str = "mcp_event_approval";
pub const KEY_ATTENTION: &str = "mcp_watch_attention";
/// Catch-all pref "New events from apps": used for a raw event with no `<connectorId>:<event>` row.
pub const KEY_APP_EVENT: &str = "app_event";

/// Mode for a raw event: the per-key row, else the user's `app_event` row, else Digest.
fn raw_mode(c: &Connection, user: &str, key: &str) -> Mode {
    let stored = |k: &str| -> Option<Mode> {
        c.query_row("SELECT mode FROM event_notify_prefs WHERE user_id = ?1 AND key = ?2", params![user, k], |r| r.get::<_, String>(0))
            .optional().ok().flatten().and_then(|m| Mode::parse(&m))
    };
    stored(key).or_else(|| stored(KEY_APP_EVENT)).unwrap_or(Mode::Digest)
}
pub const KEY_ACT_WAKE: &str = "act.wake.finished";

/// The HTTP edge: one push to the owner's devices.
pub trait PushSink: Send + Sync {
    fn send(&self, owner: &str, data: Value);
}

/// The real edge: cloud-api through the runtime relay.
pub struct CloudSink;

impl PushSink for CloudSink {
    fn send(&self, owner: &str, data: Value) {
        crate::computer_block::push_to_owner(owner, data);
    }
}

fn wants_push(c: &Connection, user: &str, key: &str) -> bool {
    match mode_for(c, user, key) {
        Ok(m) => m == Mode::Push,
        Err(_) => crate::event_notify_prefs::default_mode(key) == Mode::Push,
    }
}

fn thread_of(c: &Connection, user: &str, session: &str) -> Option<String> {
    c.query_row("SELECT id FROM bot_threads WHERE current_session_id = ?1 AND user_id = ?2 LIMIT 1", params![session, user], |r| r.get(0)).optional().ok().flatten()
}

fn with_target(mut data: Value, thread: Option<&str>, bot: Option<&str>) -> Value {
    if let (Some(t), Some(b)) = (thread, bot) {
        data["thread_id"] = json!(t);
        data["bot_id"] = json!(b);
    }
    data
}

/// A run waits for Approve or Deny. Pushes unless the user muted `mcp_event_approval`.
pub fn approval_needed(c: &Connection, sink: &dyn PushSink, user: &str, run_id: &str, subscription_id: &str, rule_id: &str, connector: &str, summary: &str, thread: Option<&str>, bot: Option<&str>) -> bool {
    if !wants_push(c, user, KEY_APPROVAL) {
        return false;
    }
    let data = json!({ "kind": "mcp_event_approval", "run_id": run_id, "subscription_id": subscription_id, "rule_id": rule_id, "connector": connector, "summary": summary });
    sink.send(user, with_target(data, thread, bot));
    true
}

/// A watch needs the person: `reason` is `reauth`, `lapsed` or `budget`. Pushes unless
/// the user muted `mcp_watch_attention`.
pub fn watch_attention(c: &Connection, sink: &dyn PushSink, watch_id: &str, reason: &str) -> bool {
    let row: Option<(String, String, Option<String>)> = c
        .query_row("SELECT user_id, session_id, bot_id FROM mcp_watches WHERE id = ?1", params![watch_id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .optional()
        .ok()
        .flatten();
    let Some((user, session, bot)) = row else { return false };
    if !wants_push(c, &user, KEY_ATTENTION) {
        return false;
    }
    let thread = thread_of(c, &user, &session);
    let data = json!({ "kind": "mcp_watch_attention", "watch_id": watch_id, "reason": reason });
    sink.send(&user, with_target(data, thread.as_deref(), bot.as_deref()));
    true
}

/// The lease lapsed: push only when the row really is `lapsed` now (a resume that renewed it wins).
pub fn watch_lapsed(c: &Connection, sink: &dyn PushSink, watch_id: &str) -> bool {
    let lapsed: bool = c.query_row("SELECT state = 'lapsed' FROM mcp_watches WHERE id = ?1", params![watch_id], |r| r.get(0)).unwrap_or(false);
    lapsed && watch_attention(c, sink, watch_id, "lapsed")
}

/// A woken turn finished. Needs `act.wake.finished` on (default Push) and the exact
/// `<connector>:<event>` key not muted.
pub fn act_wake_finished(c: &Connection, sink: &dyn PushSink, watch_id: &str, connector: &str, event: &str, line: &str) -> bool {
    let row: Option<(String, String, Option<String>)> = c
        .query_row("SELECT user_id, session_id, bot_id FROM mcp_watches WHERE id = ?1", params![watch_id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .optional()
        .ok()
        .flatten();
    let Some((user, session, bot)) = row else { return false };
    if !wants_push(c, &user, KEY_ACT_WAKE) || matches!(mode_for(c, &user, &format!("{connector}:{event}")), Ok(Mode::Mute)) {
        return false;
    }
    let thread = thread_of(c, &user, &session);
    let data = json!({ "kind": "mcp_event", "watch_id": watch_id, "connector": connector, "event": event, "line": line.chars().take(160).collect::<String>() });
    sink.send(&user, with_target(data, thread.as_deref(), bot.as_deref()));
    true
}

/// A raw event for `user`. Own events never push. The key is `<connectorId>:<event>`:
/// Push sends one `mcp_event` now, Digest (the default) queues it for the summary, Mute does nothing.
#[allow(clippy::too_many_arguments)]
pub fn raw_event(c: &Connection, sink: &dyn PushSink, own: bool, user: &str, connector_id: &str, connector: &str, event: &str, line: &str, now_ms: i64) -> bool {
    if own {
        return false;
    }
    let key = format!("{connector_id}:{event}");
    match raw_mode(c, user, &key) {
        Mode::Push => {
            let data = json!({ "kind": "mcp_event", "watch_id": key, "connector": connector, "event": event, "line": line.chars().take(160).collect::<String>() });
            sink.send(user, data);
            true
        }
        Mode::Digest => {
            let _ = queue_digest(c, user, &key, connector, event, line, now_ms);
            false
        }
        Mode::Mute => false,
    }
}

/// Queue one event for the user's next digest and wake the timer.
pub fn queue_digest(c: &Connection, user: &str, key: &str, connector: &str, event: &str, line: &str, now_ms: i64) -> rusqlite::Result<()> {
    c.execute(
        "INSERT INTO event_digest_queue(user_id, key, connector, event, line, created_at) VALUES(?1,?2,?3,?4,?5,?6)",
        params![user, key, connector, event, line.chars().take(160).collect::<String>(), now_ms],
    )?;
    digest_wake().notify_one();
    Ok(())
}

fn digest_wake() -> &'static tokio::sync::Notify {
    static N: std::sync::OnceLock<tokio::sync::Notify> = std::sync::OnceLock::new();
    N.get_or_init(tokio::sync::Notify::new)
}

/// "5 app events: 3 pr.opened (GitHub), 2 invoice.created (Stripe)", at most 160 chars.
fn digest_line(groups: &[(String, String, i64)]) -> String {
    let total: i64 = groups.iter().map(|g| g.2).sum();
    let mut out = format!("{total} app event{}: ", if total == 1 { "" } else { "s" });
    let mut shown = 0;
    for (i, (connector, event, n)) in groups.iter().enumerate() {
        let part = format!("{n} {event} ({connector})");
        let sep = if i == 0 { "" } else { ", " };
        let rest = groups.len() - i - 1;
        let tail = if rest > 0 { format!(" and {rest} more") } else { String::new() };
        if out.chars().count() + sep.len() + part.chars().count() + tail.chars().count() > 160 && i > 0 {
            break;
        }
        out.push_str(sep);
        out.push_str(&part);
        shown = i + 1;
    }
    if shown < groups.len() {
        out.push_str(&format!(" and {} more", groups.len() - shown));
    }
    out.chars().take(160).collect()
}

/// Send one summary push for every user whose window (from their first queued item) has ended
/// at `now_ms`, and delete those rows. Returns the earliest remaining due time, if any.
pub fn flush_digests(c: &Connection, sink: &dyn PushSink, now_ms: i64) -> rusqlite::Result<Option<i64>> {
    let users: Vec<(String, i64)> = c
        .prepare("SELECT user_id, MIN(created_at) FROM event_digest_queue GROUP BY user_id")?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<Result<_, _>>()?;
    let mut next: Option<i64> = None;
    for (user, first) in users {
        let window = crate::event_notify_prefs::digest_window_seconds(c, &user)?.max(1) * 1000;
        let due = first + window;
        if due > now_ms {
            next = Some(next.map_or(due, |n| n.min(due)));
            continue;
        }
        let max_id: i64 = c.query_row("SELECT MAX(id) FROM event_digest_queue WHERE user_id = ?1 AND created_at <= ?2", params![user, now_ms], |r| r.get(0))?;
        let groups: Vec<(String, String, i64)> = c
            .prepare("SELECT connector, event, COUNT(*) FROM event_digest_queue WHERE user_id = ?1 AND id <= ?2 GROUP BY connector, event ORDER BY COUNT(*) DESC, connector, event")?
            .query_map(params![user, max_id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .collect::<Result<_, _>>()?;
        if !groups.is_empty() {
            sink.send(&user, json!({ "kind": "mcp_event", "watch_id": "digest", "connector": "App events", "event": "digest", "line": digest_line(&groups) }));
        }
        c.execute("DELETE FROM event_digest_queue WHERE user_id = ?1 AND id <= ?2", params![user, max_id])?;
        let left: Option<i64> = c.query_row("SELECT MIN(created_at) FROM event_digest_queue WHERE user_id = ?1", params![user], |r| r.get(0))?;
        if let Some(f) = left {
            next = Some(next.map_or(f + window, |n| n.min(f + window)));
        }
    }
    Ok(next)
}

/// The digest timer: sleeps until the earliest due window (no fixed poll), woken by an insert.
pub async fn run_digests(state: Arc<AppState>) {
    loop {
        let db = state.db.clone();
        let next = tokio::task::spawn_blocking(move || {
            let c = db.connect().ok()?;
            flush_digests(&c, &CloudSink, chrono::Utc::now().timestamp_millis()).ok().flatten()
        })
        .await
        .ok()
        .flatten();
        match next {
            Some(due) => {
                let wait = std::time::Duration::from_millis((due - chrono::Utc::now().timestamp_millis()).max(1) as u64);
                tokio::select! { _ = tokio::time::sleep(wait) => {}, _ = digest_wake().notified() => {} }
            }
            None => digest_wake().notified().await,
        }
    }
}

/// Async edge for ingest: a raw event for `user` (own events never push).
#[allow(clippy::too_many_arguments)]
pub async fn raw_event_bg(state: &Arc<AppState>, own: bool, user: &str, connector_id: &str, connector: &str, event: &str, line: &str) {
    if own {
        return;
    }
    let (db, user, cid, connector, event, line) = (state.db.clone(), user.to_string(), connector_id.to_string(), connector.to_string(), event.to_string(), line.to_string());
    let _ = tokio::task::spawn_blocking(move || {
        if let Ok(c) = db.connect() {
            raw_event(&c, &CloudSink, false, &user, &cid, &connector, &event, &line, chrono::Utc::now().timestamp_millis());
        }
    })
    .await;
}

/// Push each job that is `awaiting_approval` (created in the last 2 hours) once: the pushed
/// marker is stored (`approval_push_marker`, V333), so a restart never repeats it.
pub fn approvals_needed(c: &Connection, sink: &dyn PushSink) {
    let Ok(mut q) = c.prepare(
        "SELECT id, rule_id, subscription_id, user_id, connector_id, thread_id, json_extract(config,'$.botId'), json_extract(config,'$.instructions') \
         FROM mcp_event_jobs WHERE status='awaiting_approval' AND created_at >= datetime('now','-2 hours')",
    ) else {
        return;
    };
    let rows: Vec<(String, String, String, String, String, Option<String>, Option<String>, Option<String>)> = q
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?, r.get(7)?)))
        .map(|it| it.flatten().collect())
        .unwrap_or_default();
    for (job, rule, sub, user, connector, thread, bot, instructions) in rows {
        if c.execute("INSERT OR IGNORE INTO approval_push_marker(job_id) VALUES(?1)", params![job]).unwrap_or(0) == 0 {
            continue;
        }
        let summary = instructions.filter(|s| !s.trim().is_empty()).unwrap_or_else(|| "A bot is waiting for your OK".to_string());
        approval_needed(c, sink, &user, &job, &sub, &rule, &connector, &summary.chars().take(300).collect::<String>(), thread.as_deref(), bot.as_deref());
    }
}

/// Async edge for the wake path: `reason` budget. Runs the DB work off the runtime.
pub async fn attention(state: &Arc<AppState>, watch_id: &str, reason: &'static str) {
    let (db, id) = (state.db.clone(), watch_id.to_string());
    let _ = tokio::task::spawn_blocking(move || {
        if let Ok(c) = db.connect() {
            watch_attention(&c, &CloudSink, &id, reason);
        }
    })
    .await;
}

/// A woken turn ended without error: tell the owner (prefs decide).
pub async fn wake_finished(state: &Arc<AppState>, watch_id: &str, connector: &str, event: &str, line: &str) {
    let (db, id, connector, event, line) = (state.db.clone(), watch_id.to_string(), connector.to_string(), event.to_string(), line.to_string());
    let _ = tokio::task::spawn_blocking(move || {
        if let Ok(c) = db.connect() {
            act_wake_finished(&c, &CloudSink, &id, &connector, &event, &line);
        }
    })
    .await;
}

/// A subscription needs sign-in: every watch on it gets `reauth`.
pub async fn reauth_subscription(state: &Arc<AppState>, subscription_id: &str) {
    let (db, sub) = (state.db.clone(), subscription_id.to_string());
    let _ = tokio::task::spawn_blocking(move || {
        let Ok(c) = db.connect() else { return };
        let ids: Vec<String> = c
            .prepare("SELECT id FROM mcp_watches WHERE subscription_id = ?1 AND state IN ('active','paused')")
            .and_then(|mut q| q.query_map(params![sub], |r| r.get(0)).map(|it| it.flatten().collect()))
            .unwrap_or_default();
        for id in ids {
            watch_attention(&c, &CloudSink, &id, "reauth");
        }
    })
    .await;
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;
    use crate::mcp_watch_store::{self as store, WatchRow};

    #[derive(Default)]
    struct Mock(Mutex<Vec<(String, Value)>>);
    impl PushSink for Mock {
        fn send(&self, owner: &str, data: Value) {
            self.0.lock().unwrap().push((owner.to_string(), data));
        }
    }
    impl Mock {
        fn sent(&self) -> Vec<(String, Value)> {
            self.0.lock().unwrap().clone()
        }
    }

    async fn db() -> Connection {
        let dir = std::env::temp_dir().join(format!("allternit-evpush-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let state = crate::test_helpers::app_state(&dir).await;
        state.db.connect().unwrap()
    }

    fn watch(c: &Connection, id: &str) {
        let lease = chrono::Utc::now() + chrono::Duration::hours(1);
        store::insert(c, &WatchRow::new(id, "u1", "github", "pr.opened", &json!({}), "s1", Some("bot1"), "poll", None, lease)).unwrap();
    }

    fn set_pref(c: &Connection, key: &str, mode: &str) {
        c.execute("INSERT OR REPLACE INTO event_notify_prefs(user_id, key, mode) VALUES('u1', ?1, ?2)", params![key, mode]).unwrap();
    }

    #[tokio::test]
    async fn needed_approval_sends_mcp_event_approval() {
        let (c, sink) = (db().await, Mock::default());
        assert!(approval_needed(&c, &sink, "u1", "run1", "sub1", "rule1", "gmail", "Send reply?", Some("t1"), Some("bot1")));
        let sent = sink.sent();
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0].0, "u1");
        assert_eq!(sent[0].1["kind"], "mcp_event_approval");
        assert_eq!((sent[0].1["run_id"].as_str(), sent[0].1["thread_id"].as_str()), (Some("run1"), Some("t1")));
        assert_eq!(sent[0].1["subscription_id"], "sub1");
    }

    #[tokio::test]
    async fn muted_key_sends_nothing() {
        let (c, sink) = (db().await, Mock::default());
        watch(&c, "w1");
        set_pref(&c, KEY_APPROVAL, "mute");
        set_pref(&c, KEY_ATTENTION, "mute");
        assert!(!approval_needed(&c, &sink, "u1", "run1", "sub1", "rule1", "gmail", "Send reply?", None, None));
        assert!(!watch_attention(&c, &sink, "w1", "budget"));
        assert!(sink.sent().is_empty());
    }

    #[tokio::test]
    async fn budget_stop_sends_watch_attention_budget() {
        let (c, sink) = (db().await, Mock::default());
        watch(&c, "w1");
        assert!(watch_attention(&c, &sink, "w1", "budget"));
        let sent = sink.sent();
        assert_eq!((sent[0].1["kind"].as_str(), sent[0].1["reason"].as_str(), sent[0].1["watch_id"].as_str()), (Some("mcp_watch_attention"), Some("budget"), Some("w1")));
    }

    const T0: i64 = 1_000_000;

    #[tokio::test]
    async fn raw_event_sends_nothing_by_default_and_queues() {
        let (c, sink) = (db().await, Mock::default());
        assert!(!raw_event(&c, &sink, false, "u1", "github", "GitHub", "pr.opened", "PR #1 opened", T0));
        assert!(sink.sent().is_empty());
        let n: i64 = c.query_row("SELECT COUNT(*) FROM event_digest_queue", [], |r| r.get(0)).unwrap();
        assert_eq!(n, 1);
    }

    #[tokio::test]
    async fn app_event_mute_silences_raw_events_but_per_key_push_still_pushes() {
        let (c, sink) = (db().await, Mock::default());
        set_pref(&c, "app_event", "mute");
        assert!(!raw_event(&c, &sink, false, "u1", "github", "GitHub", "pr.opened", "PR #1", T0));
        assert!(sink.sent().is_empty());
        let n: i64 = c.query_row("SELECT COUNT(*) FROM event_digest_queue", [], |r| r.get(0)).unwrap();
        assert_eq!(n, 0);
        set_pref(&c, "github:pr.opened", "push");
        assert!(raw_event(&c, &sink, false, "u1", "github", "GitHub", "pr.opened", "PR #2", T0));
        assert_eq!(sink.sent().len(), 1);
    }

    #[tokio::test]
    async fn push_key_sends_one_push_per_event_and_own_never_pushes() {
        let (c, sink) = (db().await, Mock::default());
        set_pref(&c, "github:pr.opened", "push");
        assert!(raw_event(&c, &sink, false, "u1", "github", "GitHub", "pr.opened", "PR #1", T0));
        assert!(raw_event(&c, &sink, false, "u1", "github", "GitHub", "pr.opened", "PR #2", T0));
        assert!(!raw_event(&c, &sink, true, "u1", "github", "GitHub", "pr.opened", "own", T0));
        let sent = sink.sent();
        assert_eq!(sent.len(), 2);
        assert!(sent.iter().all(|(_, d)| d["kind"] == "mcp_event"));
    }

    #[tokio::test]
    async fn three_digest_events_in_one_window_send_one_push_and_mute_never_queues() {
        let (c, sink) = (db().await, Mock::default());
        set_pref(&c, "stripe:invoice.created", "mute");
        raw_event(&c, &sink, false, "u1", "stripe", "Stripe", "invoice.created", "x", T0);
        raw_event(&c, &sink, false, "u1", "github", "GitHub", "pr.opened", "a", T0);
        raw_event(&c, &sink, false, "u1", "github", "GitHub", "pr.opened", "b", T0 + 1000);
        raw_event(&c, &sink, false, "u1", "gmail", "Gmail", "mail.new", "c", T0 + 2000);
        // Inside the window: nothing yet, and the next due time is the first item plus the window.
        let next = flush_digests(&c, &sink, T0 + 60_000).unwrap();
        assert!(sink.sent().is_empty());
        assert_eq!(next, Some(T0 + 3_600_000));
        // After the window: exactly one push, rows cleared.
        assert_eq!(flush_digests(&c, &sink, T0 + 3_600_001).unwrap(), None);
        let sent = sink.sent();
        assert_eq!(sent.len(), 1);
        let line = sent[0].1["line"].as_str().unwrap();
        assert!(line.starts_with("3 app events: 2 pr.opened (GitHub)"), "{line}");
        assert!(line.chars().count() <= 160);
        assert_eq!(flush_digests(&c, &sink, T0 + 9_000_000).unwrap(), None);
        assert_eq!(sink.sent().len(), 1);
    }

    #[tokio::test]
    async fn approval_push_marker_survives_restart() {
        let dir = std::env::temp_dir().join(format!("allternit-evpush-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let state = crate::test_helpers::app_state(&dir).await;
        let c = state.db.connect().unwrap();
        c.execute(
            "INSERT INTO mcp_event_jobs(id, rule_id, subscription_id, user_id, connector_id, rule_version, config, status, ready_at, event_ids, payload) VALUES('j1','r1','s1','u1','gmail',1,'{\"botId\":\"bot1\"}','awaiting_approval',0,'[]','[]')",
            [],
        )
        .unwrap();
        let sink = Mock::default();
        approvals_needed(&c, &sink);
        assert_eq!(sink.sent().len(), 1);
        // A restart: a new store handle, nothing in memory.
        let c2 = state.db.connect().unwrap();
        approvals_needed(&c2, &sink);
        assert_eq!(sink.sent().len(), 1);
    }
}
