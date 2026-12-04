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
//! There is no "app is open" signal in the runtime, so a finished act wake always sends (subject
//! to prefs); the phone and web push workers already hold a push while the app is in front.

use std::collections::HashSet;
use std::sync::{Arc, Mutex};

use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};

use crate::event_notify_prefs::{mode_for, Mode};
use crate::AppState;

pub const KEY_APPROVAL: &str = "mcp_event_approval";
pub const KEY_ATTENTION: &str = "mcp_watch_attention";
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
pub fn approval_needed(c: &Connection, sink: &dyn PushSink, user: &str, run_id: &str, rule_id: &str, connector: &str, summary: &str, thread: Option<&str>, bot: Option<&str>) -> bool {
    if !wants_push(c, user, KEY_APPROVAL) {
        return false;
    }
    let data = json!({ "kind": "mcp_event_approval", "run_id": run_id, "rule_id": rule_id, "connector": connector, "summary": summary });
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

/// A raw event. Only when the user chose Push for this exact `<connector>:<event>` key
/// (the default is Digest, so nothing is sent otherwise).
pub fn raw_event(c: &Connection, sink: &dyn PushSink, watch_id: &str, connector: &str, event: &str, line: &str) -> bool {
    let row: Option<(String, String, Option<String>)> = c
        .query_row("SELECT user_id, session_id, bot_id FROM mcp_watches WHERE id = ?1", params![watch_id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .optional()
        .ok()
        .flatten();
    let Some((user, session, bot)) = row else { return false };
    if !wants_push(c, &user, &format!("{connector}:{event}")) {
        return false;
    }
    let thread = thread_of(c, &user, &session);
    let data = json!({ "kind": "mcp_event", "watch_id": watch_id, "connector": connector, "event": event, "line": line.chars().take(160).collect::<String>() });
    sink.send(&user, with_target(data, thread.as_deref(), bot.as_deref()));
    true
}

fn pushed_approvals() -> &'static Mutex<HashSet<String>> {
    static SET: std::sync::OnceLock<Mutex<HashSet<String>>> = std::sync::OnceLock::new();
    SET.get_or_init(|| Mutex::new(HashSet::new()))
}

/// Push each job that is `awaiting_approval` (created in the last 2 hours) once per process.
/// A restart can repeat one for a job still waiting inside that window.
pub fn approvals_needed(c: &Connection, sink: &dyn PushSink) {
    let Ok(mut q) = c.prepare(
        "SELECT id, rule_id, user_id, connector_id, thread_id, json_extract(config,'$.botId'), json_extract(config,'$.instructions') \
         FROM mcp_event_jobs WHERE status='awaiting_approval' AND created_at >= datetime('now','-2 hours')",
    ) else {
        return;
    };
    let rows: Vec<(String, String, String, String, Option<String>, Option<String>, Option<String>)> = q
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?)))
        .map(|it| it.flatten().collect())
        .unwrap_or_default();
    for (job, rule, user, connector, thread, bot, instructions) in rows {
        if !pushed_approvals().lock().map(|mut s| s.insert(job.clone())).unwrap_or(false) {
            continue;
        }
        let summary = instructions.filter(|s| !s.trim().is_empty()).unwrap_or_else(|| "A bot is waiting for your OK".to_string());
        approval_needed(c, sink, &user, &job, &rule, &connector, &summary.chars().take(300).collect::<String>(), thread.as_deref(), bot.as_deref());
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
        assert!(approval_needed(&c, &sink, "u1", "run1", "rule1", "gmail", "Send reply?", Some("t1"), Some("bot1")));
        let sent = sink.sent();
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0].0, "u1");
        assert_eq!(sent[0].1["kind"], "mcp_event_approval");
        assert_eq!((sent[0].1["run_id"].as_str(), sent[0].1["thread_id"].as_str()), (Some("run1"), Some("t1")));
    }

    #[tokio::test]
    async fn muted_key_sends_nothing() {
        let (c, sink) = (db().await, Mock::default());
        watch(&c, "w1");
        set_pref(&c, KEY_APPROVAL, "mute");
        set_pref(&c, KEY_ATTENTION, "mute");
        assert!(!approval_needed(&c, &sink, "u1", "run1", "rule1", "gmail", "Send reply?", None, None));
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

    #[tokio::test]
    async fn raw_event_sends_nothing_by_default() {
        let (c, sink) = (db().await, Mock::default());
        watch(&c, "w1");
        assert!(!raw_event(&c, &sink, "w1", "github", "pr.opened", "PR #1 opened"));
        assert!(sink.sent().is_empty());
        set_pref(&c, "github:pr.opened", "push");
        assert!(raw_event(&c, &sink, "w1", "github", "pr.opened", "PR #1 opened"));
        assert_eq!(sink.sent().len(), 1);
    }
}
