//! `GET /api/v1/events/stream`: one SSE feed of "worth interrupting you for"
//! events across all of the caller's bots, so Allternit Desktop can raise native
//! notifications while its window is hidden.
//!
//! It reads `bot_events` (the ledger every channel transport, voice call and
//! thread status change already writes to) rather than hooking each writer, so
//! new writers show up with no change here. Scoped to the caller's own bots.
//! Cursor is the ledger's `rowid`, sent as the SSE `id:`; `Last-Event-ID` or
//! `?after=` resumes. A fresh connection with no cursor starts at "now" and
//! never replays history.

use axum::{
    extract::{Extension, Query, State},
    http::{HeaderMap, StatusCode},
    response::{sse::{Event, KeepAlive}, IntoResponse, Response, Sse},
    routing::get,
    Router,
};
use futures::stream::Stream;
use rusqlite::{params, Connection};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{convert::Infallible, sync::Arc, time::Duration};

use crate::auth::AuthUser;
use crate::AppState;

const BATCH: i64 = 100;

pub fn events_feed_router() -> Router<Arc<AppState>> {
    Router::new().route("/events/stream", get(stream))
}

#[derive(Deserialize)]
struct StreamQuery {
    after: Option<i64>,
}

/// What one ledger row means. The single classification shared by the Desktop
/// feed (`/events/stream`, [`Kind::feed`]) and the runtime → cloud forwarder
/// (`runtime_events`, [`Kind::registry`]), so the two can't disagree about which
/// rows matter. Every ledger type not matched here is ignored by both.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// An inbound channel message from someone else (never our own echo).
    MessageReceived,
    /// A call ended; `missed` when nobody answered.
    CallEnded { missed: bool },
    /// A thread is waiting on its owner (includes an email held for review).
    NeedsUser,
    /// The owner handled an inbox item on another device: refresh, never notify.
    InboxChanged,
    /// A new Inbox card (autonomy draft / digest).
    InboxItemCreated,
    ApprovalRequested,
    ApprovalResolved,
    /// An agent run, or a routine run, finished successfully.
    RunCompleted,
    VendorTicketCreated,
    SubscriptionLoginNeeded,
    SubscriptionSignedIn,
    /// A Subscriptions task stopped for the person (`needs_user`).
    SubscriptionTaskNeedsUser,
    /// A routine run failed or its routine auto-paused. Not pushed on its own: the
    /// push goes through `attention.opened` so one failure is announced once.
    RoutineFailed,
    /// A routine auto-paused after repeated failures. Same feed/push rules as
    /// [`Kind::RoutineFailed`]; split out so the backbone sees `routine.paused`.
    RoutinePaused,
    /// An outbound call was placed (`phone_outbound`). Not in the Desktop feed.
    CallStarted,
    /// `netops::alerts` opened an attention item (something needs fixing).
    AttentionOpened,
    AttentionResolved,
    /// One phone tool call finished (`phone_runs`), from a bot, skill, task or
    /// the Platform API.
    PhoneStep,
    /// A phone task or skill replay ended (`phone_task`, `phone_replay`).
    PhoneRunCompleted,
    /// The phone guard held an action for the owner (`phone_guard`).
    PhoneApprovalRequested,
    /// A phone hold was approved, denied, expired or changed (`phone_guard`).
    PhoneApprovalResolved,
    /// A file landed in Inbox and its task was created (`files_v2::inbox`).
    FilesInboxDropped,
    /// An Inbox or folder-rule task succeeded, failed or was rejected.
    FilesTaskResult,
    /// A Files write landed as a conflict copy.
    FilesConflict,
    /// An agent sent its user a message and asked for a push
    /// (`send_user_message`, `agent_user_tools`).
    AgentMessageSent,
    /// An Island bar job changed state (`bar_routes::record_job_changed`).
    /// cloud-api turns it into a Live Activity push, not a stored event.
    BarJobChanged,
    /// A Factory node changed status (`factory_approvals::bridge_to_backbone`).
    FactoryNodeUpdated,
    /// Every node of a Factory run ended (same bridge).
    FactoryRunCompleted,
    /// A sleep intention with a due time came due (`sleep::intentions::emit_due`).
    IntentionDue,
    /// A connector's event reached its subscription (`mcp_events_client`,
    /// ledger type `connector.event.received`). Shown on the feed as `app_event`;
    /// stays on this runtime (no registry name), since the cloud already has it.
    ConnectorEvent,
    /// A Live run's phone-relevant part changed (`live_run`, ledger payload
    /// `{run, relay}`). The forwarder sends only `relay`; cloud-api turns it
    /// into a Bot Live Activity update, not a stored event. The Desktop feed
    /// gets every change live (`live.run.changed` SSE), not from the ledger.
    LiveRunChanged,
}

impl Kind {
    /// The Desktop feed's `kind`, or `None` when the feed doesn't show it.
    pub fn feed(self) -> Option<&'static str> {
        match self {
            Kind::MessageReceived => Some("channel_message"),
            Kind::CallEnded { missed: true } => Some("missed_call"),
            Kind::NeedsUser => Some("needs_you"),
            Kind::InboxChanged => Some("inbox_changed"),
            Kind::AgentMessageSent => Some("agent_message"),
            Kind::ConnectorEvent => Some("app_event"),
            _ => None,
        }
    }

    /// The event registry name the cloud backbone knows it by, or `None` when
    /// it stays on this runtime.
    pub fn registry(self) -> Option<&'static str> {
        match self {
            Kind::MessageReceived => Some("message.received"),
            Kind::CallStarted => Some("call.started"),
            Kind::CallEnded { .. } => Some("call.ended"),
            Kind::NeedsUser | Kind::SubscriptionTaskNeedsUser => Some("thread.needs_user"),
            // Local on purpose: a runtime-only inbox refresh, not a backbone event.
            Kind::InboxChanged => None,
            Kind::InboxItemCreated => Some("inbox.item.created"),
            Kind::ApprovalRequested => Some("approval.requested"),
            Kind::ApprovalResolved => Some("approval.resolved"),
            Kind::RunCompleted => Some("agent.run.completed"),
            Kind::VendorTicketCreated => Some("vendor.ticket.created"),
            Kind::SubscriptionLoginNeeded => Some("subscription.login_needed"),
            Kind::SubscriptionSignedIn => Some("subscription.signed_in"),
            Kind::RoutineFailed => Some("routine.failed"),
            Kind::RoutinePaused => Some("routine.paused"),
            Kind::AttentionOpened => Some("attention.opened"),
            Kind::AttentionResolved => Some("attention.resolved"),
            Kind::PhoneStep => Some("phone.step"),
            Kind::PhoneRunCompleted => Some("phone.run.completed"),
            Kind::PhoneApprovalRequested => Some("phone.approval.requested"),
            Kind::PhoneApprovalResolved => Some("phone.approval.resolved"),
            Kind::FilesInboxDropped => Some("files.inbox.dropped"),
            Kind::FilesTaskResult => Some("files.task.result"),
            Kind::FilesConflict => Some("files.conflict"),
            Kind::AgentMessageSent => Some("agent.message.sent"),
            Kind::BarJobChanged => Some("bar_job.changed"),
            Kind::FactoryNodeUpdated => Some("factory.node.updated"),
            Kind::FactoryRunCompleted => Some("factory.run.completed"),
            Kind::IntentionDue => Some("intention.due"),
            Kind::ConnectorEvent => None,
            Kind::LiveRunChanged => Some(crate::live_run::LIVE_RUN_CHANGED),
        }
    }
}

/// Classifies a ledger row (`bot_events` or `runtime_user_events`), or `None`
/// when nothing downstream cares about it.
pub fn classify(event_type: &str, payload: &Value) -> Option<Kind> {
    match event_type {
        // Our own echoes are not "new messages".
        "channel.message.received" if payload["own"].as_bool() != Some(true) => Some(Kind::MessageReceived),
        // A bot posted on its own (the main bot reaching out, a check-in): new message for its owner.
        "bot.message.posted" => Some(Kind::MessageReceived),
        "call.started" => Some(Kind::CallStarted),
        "call.ended" => {
            let missed = payload["missed"].as_bool() == Some(true)
                || payload["answered"].as_bool() == Some(false)
                || matches!(payload["reason"].as_str(), Some("missed" | "no_answer"));
            Some(Kind::CallEnded { missed })
        }
        // An outbound email held for the owner's OK also writes `approval.requested`
        // (`inbox_needs::record_email_draft`), which carries its inbox id.
        "thread.needs_user" => Some(Kind::NeedsUser),
        "inbox.changed" => Some(Kind::InboxChanged),
        "inbox.item.created" => Some(Kind::InboxItemCreated),
        "approval.requested" => Some(Kind::ApprovalRequested),
        "approval.resolved" => Some(Kind::ApprovalResolved),
        // `run.completed` mirrors allternit-api's `agent.run.completed`;
        // `routine.completed` is a scheduled run of the bot that succeeded.
        "run.completed" | "routine.completed" => Some(Kind::RunCompleted),
        "vendor.ticket.created" => Some(Kind::VendorTicketCreated),
        "subscription.login_needed" => Some(Kind::SubscriptionLoginNeeded),
        "subscription.signed_in" => Some(Kind::SubscriptionSignedIn),
        "subscription.task.needs_user" => Some(Kind::SubscriptionTaskNeedsUser),
        "routine.failed" => Some(Kind::RoutineFailed),
        "routine.paused" => Some(Kind::RoutinePaused),
        "attention.opened" => Some(Kind::AttentionOpened),
        "attention.resolved" => Some(Kind::AttentionResolved),
        "phone.step" => Some(Kind::PhoneStep),
        "phone.run.completed" => Some(Kind::PhoneRunCompleted),
        "phone.approval.requested" => Some(Kind::PhoneApprovalRequested),
        "phone.approval.resolved" => Some(Kind::PhoneApprovalResolved),
        "files.inbox.dropped" => Some(Kind::FilesInboxDropped),
        "files.task.result" => Some(Kind::FilesTaskResult),
        "files.conflict" => Some(Kind::FilesConflict),
        "agent.message.sent" => Some(Kind::AgentMessageSent),
        "bar_job.changed" => Some(Kind::BarJobChanged),
        "factory.node.updated" => Some(Kind::FactoryNodeUpdated),
        "factory.run.completed" => Some(Kind::FactoryRunCompleted),
        "intention.due" => Some(Kind::IntentionDue),
        "connector.event.received" => Some(Kind::ConnectorEvent),
        "live.run.changed" => Some(Kind::LiveRunChanged),
        _ => None,
    }
}

/// The ledger types the Desktop feed reads (an index filter, kept in step
/// with [`Kind::feed`] by `feed_types_match_classify`).
const FEED_TYPES: &[&str] = &["channel.message.received", "bot.message.posted", "call.ended", "thread.needs_user", "inbox.changed", "agent.message.sent", "connector.event.received"];

fn max_rowid(conn: &Connection, user_id: &str) -> rusqlite::Result<i64> {
    conn.query_row(
        "SELECT COALESCE(MAX(e.rowid), 0) FROM bot_events e JOIN agents a ON a.id = e.bot_id WHERE a.user_id = ?1",
        params![user_id],
        |r| r.get(0),
    )
}

/// Feed items after `after` for this user. Returns (items, new cursor). The
/// cursor advances past rows that are filtered out so they are not rescanned.
pub fn fetch_batch(conn: &Connection, user_id: &str, after: i64) -> rusqlite::Result<(Vec<(i64, Value)>, i64)> {
    let in_list = FEED_TYPES.iter().map(|t| format!("'{t}'")).collect::<Vec<_>>().join(", ");
    let mut stmt = conn.prepare(&format!(
        "SELECT e.rowid, e.event_type, e.bot_id, e.thread_id, e.payload, e.occurred_at, a.name, t.title
         FROM bot_events e
         JOIN agents a ON a.id = e.bot_id
         LEFT JOIN bot_threads t ON t.id = e.thread_id
         WHERE a.user_id = ?1 AND e.rowid > ?2
           AND e.event_type IN ({in_list})
         ORDER BY e.rowid LIMIT ?3"
    ))?;
    let rows = stmt.query_map(params![user_id, after, BATCH], |r| {
        Ok((
            r.get::<_, i64>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, Option<String>>(3)?,
            r.get::<_, String>(4)?,
            r.get::<_, String>(5)?,
            r.get::<_, String>(6)?,
            r.get::<_, Option<String>>(7)?,
        ))
    })?;
    let mut cursor = after;
    let mut out = Vec::new();
    for row in rows {
        let (rowid, event_type, bot_id, thread_id, payload, at, bot_name, title) = row?;
        cursor = cursor.max(rowid);
        let payload: Value = serde_json::from_str(&payload).unwrap_or(Value::Null);
        let Some(kind) = classify(&event_type, &payload).and_then(Kind::feed) else { continue };
        out.push((
            rowid,
            json!({
                "kind": kind,
                "eventType": event_type,
                "botId": bot_id,
                "botName": bot_name,
                "threadId": thread_id,
                "threadTitle": title,
                "text": payload["text"].as_str().map(|s| s.chars().take(240).collect::<String>()),
                "connectorId": payload["connectorId"].as_str(),
                "connectorName": payload["connectorName"].as_str(),
                "name": payload["name"].as_str(),
                "from": payload["from"].as_str().or_else(|| payload["user"].as_str()),
                "channel": payload["channel"].as_str().or_else(|| payload["provider"].as_str()),
                "occurredAt": at,
            }),
        ));
    }
    Ok((out, cursor))
}

async fn stream(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    headers: HeaderMap,
    Query(q): Query<StreamQuery>,
) -> Response {
    let resume = q.after.or_else(|| headers.get("last-event-id").and_then(|v| v.to_str().ok()).and_then(|v| v.parse().ok()));
    let db = state.db.clone();
    let uid = user.user_id.clone();
    let start = match resume {
        Some(n) => n,
        None => {
            let (db, uid) = (db.clone(), uid.clone());
            match tokio::task::spawn_blocking(move || db.connect().and_then(|c| max_rowid(&c, &uid))).await {
                Ok(Ok(n)) => n,
                _ => return (StatusCode::INTERNAL_SERVER_ERROR, "database error").into_response(),
            }
        }
    };
    // App-phone pairing prompts (`phone_app`) ride the same stream as named
    // SSE events (`phone_app.pair_request` / `phone_app.pair_resolved`), live
    // only: a Desktop that reconnects reads GET /api/v1/phones/app/pair/pending.
    let mut app_phone_events = crate::phone_app::subscribe();
    // Allternit Live: every change of the caller's runs, as a named SSE event
    // `live.run.changed` with `{type, run}` (`run` is `LiveRun::for_ledger`).
    // Live only; a client that reconnects reads GET /api/v1/live/runs?active=1.
    let mut live_runs = crate::live_run::subscribe();
    let mut flow_events = crate::flow::events::subscribe();
    let s: std::pin::Pin<Box<dyn Stream<Item = Result<Event, Infallible>> + Send>> = Box::pin(async_stream::stream! {
        let mut cursor = start;
        // Wake on a ledger append (ledger_signal); the 30 s fallback covers a missed signal.
        let mut ledger = crate::ledger_signal::subscribe();
        let mut primed = false;
        loop {
            let pushed: Option<(String, String)> = tokio::select! {
                _ = async {
                    if primed { ledger.wait(crate::ledger_signal::FALLBACK).await } else { primed = true }
                } => None,
                event = app_phone_events.recv() => match event {
                    Ok(event) if event.account == uid => Some((event.name.to_string(), event.data.to_string())),
                    _ => continue,
                },
                change = live_runs.recv() => match change {
                    Ok((owner, run)) if owner == uid => {
                        let event = crate::live_run::LiveRunEvent::RunChanged { run: Box::new(run) };
                        Some((crate::live_run::LIVE_RUN_CHANGED.to_string(), serde_json::to_string(&event).unwrap_or_default()))
                    }
                    _ => continue,
                },
                // Automation runs of this owner only; skips a lag, never resolves once closed.
                event = crate::flow::events::next_for(&mut flow_events, &uid) => Some(event),
            };
            if let Some((name, data)) = pushed {
                yield Ok(Event::default().event(name).data(data));
                continue;
            }
            let (db, uid, after) = (db.clone(), uid.clone(), cursor);
            let res = tokio::task::spawn_blocking(move || db.connect().and_then(|c| fetch_batch(&c, &uid, after))).await;
            if let Ok(Ok((items, next))) = res {
                cursor = next;
                for (rowid, item) in items {
                    yield Ok(Event::default().id(rowid.to_string()).event("notify").data(item.to_string()));
                }
            }
        }
    });
    Sse::new(s).keep_alive(KeepAlive::new().interval(Duration::from_secs(20))).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn setup() -> Arc<AppState> {
        let dir = std::env::temp_dir().join(format!("allternit-feed-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let state = crate::test_helpers::app_state(&dir).await;
        let c = state.db.connect().unwrap();
        for (id, u) in [("bot-a", "user-a"), ("bot-b", "user-b")] {
            c.execute("INSERT INTO agents (id, user_id, name, model, provider, is_bot, config) VALUES (?1, ?2, 'Ledger', 'm', 'p', 1, '{}')", params![id, u]).unwrap();
        }
        state
    }

    fn put(c: &Connection, bot: &str, seq: i64, ty: &str, payload: Value) {
        c.execute(
            "INSERT INTO bot_events (id, bot_id, seq, event_type, actor_type, actor_id, payload, occurred_at, thread_id) VALUES (?1, ?2, ?3, ?4, 'user', 'x', ?5, 't', 'th-1')",
            params![format!("e{bot}{seq}"), bot, seq, ty, payload.to_string()],
        ).unwrap();
    }

    #[tokio::test]
    async fn feed_is_scoped_filtered_and_cursored() {
        let st = setup().await;
        let c = st.db.connect().unwrap();
        put(&c, "bot-a", 1, "channel.message.received", json!({ "text": "hi", "channel": "telegram" }));
        put(&c, "bot-a", 2, "channel.message.received", json!({ "text": "echo", "own": true }));
        put(&c, "bot-a", 3, "call.ended", json!({ "reason": "hangup", "durationSec": 12 }));
        put(&c, "bot-a", 4, "call.ended", json!({ "reason": "no_answer" }));
        put(&c, "bot-a", 5, "thread.needs_user", json!({}));
        put(&c, "bot-b", 1, "channel.message.received", json!({ "text": "other user" }));
        let (items, cur) = fetch_batch(&c, "user-a", 0).unwrap();
        let kinds: Vec<_> = items.iter().map(|(_, v)| v["kind"].as_str().unwrap().to_string()).collect();
        assert_eq!(kinds, ["channel_message", "missed_call", "needs_you"]);
        assert_eq!(items[0].1["text"], "hi");
        assert_eq!(items[0].1["botName"], "Ledger");
        assert!(cur >= items[2].0);
        // Nothing new past the cursor; a later event shows up.
        assert!(fetch_batch(&c, "user-a", cur).unwrap().0.is_empty());
        put(&c, "bot-a", 6, "channel.message.received", json!({ "text": "again" }));
        assert_eq!(fetch_batch(&c, "user-a", cur).unwrap().0.len(), 1);
        assert_eq!(max_rowid(&c, "user-b").unwrap() > 0, true);
    }

    #[test]
    fn feed_types_match_classify() {
        // Every type the feed can show is in its SQL filter, and vice versa.
        let samples = [
            ("channel.message.received", json!({})),
            ("bot.message.posted", json!({})),
            ("call.ended", json!({ "reason": "no_answer" })),
            ("thread.needs_user", json!({})),
            ("inbox.changed", json!({})),
            ("agent.message.sent", json!({ "text": "Your report is ready" })),
            ("connector.event.received", json!({ "connectorId": "c1", "name": "issue.opened" })),
        ];
        for (ty, payload) in &samples {
            assert!(classify(ty, payload).and_then(Kind::feed).is_some(), "{ty}");
        }
        assert_eq!(FEED_TYPES.len(), samples.len());
        assert!(classify("call.ended", &json!({ "reason": "hangup" })).and_then(Kind::feed).is_none());
    }

    #[tokio::test]
    async fn a_connector_event_shows_on_the_feed_as_app_event() {
        let st = setup().await;
        let c = st.db.connect().unwrap();
        put(&c, "bot-a", 1, "connector.event.received", json!({ "connectorId": "conn-1", "connectorName": "GitHub", "name": "issue.opened", "data": { "n": 7 } }));
        put(&c, "bot-b", 1, "connector.event.received", json!({ "connectorId": "conn-2", "name": "other.user" }));
        let (items, _) = fetch_batch(&c, "user-a", 0).unwrap();
        assert_eq!(items.len(), 1);
        let v = &items[0].1;
        assert_eq!((v["kind"].as_str(), v["connectorId"].as_str(), v["connectorName"].as_str(), v["name"].as_str()), (Some("app_event"), Some("conn-1"), Some("GitHub"), Some("issue.opened")));
        // Stays off the cloud forwarder.
        assert_eq!(classify("connector.event.received", &json!({})).and_then(Kind::registry), None);
    }

    #[test]
    fn call_started_and_routine_events_get_registry_names_and_stay_off_the_feed() {
        let payload = json!({ "callId": "r1", "direction": "outbound", "placeholder": true });
        for (ty, name) in [("call.started", "call.started"), ("routine.failed", "routine.failed"), ("routine.paused", "routine.paused")] {
            let kind = classify(ty, &payload).unwrap_or_else(|| panic!("{ty} not classified"));
            assert_eq!(kind.registry(), Some(name), "{ty}");
            assert_eq!(kind.feed(), None, "{ty} must stay off the Desktop feed");
            assert!(!FEED_TYPES.contains(&ty), "{ty}");
        }
        assert_eq!(classify("routine.failed", &payload), Some(Kind::RoutineFailed));
        assert_eq!(classify("routine.paused", &payload), Some(Kind::RoutinePaused));
        // inbox.changed stays local: feed shows it, backbone does not.
        let inbox = classify("inbox.changed", &json!({})).unwrap();
        assert_eq!((inbox.registry(), inbox.feed()), (None, Some("inbox_changed")));
    }

    #[tokio::test]
    async fn stream_route_answers_as_event_stream() {
        use axum::{body::Body, http::Request};
        use tower::ServiceExt;
        let st = setup().await;
        let app = events_feed_router().with_state(st);
        let user = AuthUser { user_id: "user-a".into(), email: None, name: None, avatar_url: None, tenant_id: None, organization_id: None, organization_role: None, organization_slug: None };
        let resp = app.oneshot(Request::builder().uri("/events/stream").extension(user).body(Body::empty()).unwrap()).await.unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        assert_eq!(resp.headers()["content-type"], "text/event-stream");
    }
}
