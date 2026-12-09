//! MCP Events push delivery (SEP-3415, `events/stream`) and the stream
//! plumbing the transports share.
//!
//! * [`RawStream`]: one long-lived request (`events/stream`,
//!   `subscriptions/listen`) and the messages tagged with its id. Transports
//!   open it ([`crate::McpTransport::open_stream`]); dropping it cancels the
//!   request (`notifications/cancelled` on stdio and HTTP+SSE, closing the
//!   response on Streamable HTTP).
//! * [`StreamRouter`]: the demultiplexer for transports where every stream
//!   shares one channel from the server (stdio stdout, the HTTP+SSE GET
//!   stream). It routes by `params._meta["io.modelcontextprotocol/subscriptionId"]`.
//! * [`EventStream`]: a supervised `events/stream` for one subscription. It
//!   keeps the cursor from `active`, `event` and `heartbeat`, treats a stream
//!   that is silent for three granted heartbeats as dead, and reopens it with
//!   the last cursor after a random (jittered) delay. Only
//!   `notifications/events/terminated` or a fatal error ends it.
//! * Core-protocol hooks: `resources/subscribe`, `notifications/resources/updated`
//!   and progress ([`McpClient::subscribe_notifications`]).

use std::collections::HashMap;
use std::sync::{Arc, Mutex as StdMutex};
use std::time::Duration;

use serde_json::{json, Value};
use tokio::sync::{broadcast, mpsc};
use tokio::task::JoinHandle;
use tokio::time::Instant;

use mcp_protocol::events::{parse_error_code, EventErrorKind};

use crate::protocol::{notification_subscription_key, ServerNotification};
use crate::{McpClient, McpError, ProtocolEra, Result};

/// Heartbeat the client assumes before the server grants one (SEP default).
pub const DEFAULT_HEARTBEAT_MS: u64 = 30_000;
/// A stream with no message for this many granted heartbeats is dead.
pub const HEARTBEAT_MISSES: u32 = 3;
/// Longest a single HTTP stream response may stay open before the client
/// reopens it from its cursor (a total-request timeout reqwest needs; the
/// heartbeat check is the real liveness signal).
pub const STREAM_HTTP_TIMEOUT: Duration = Duration::from_secs(24 * 60 * 60);
/// Server notifications buffered per subscriber before the oldest are dropped.
pub(crate) const NOTIFICATION_BUFFER: usize = 256;

/// One message on a [`RawStream`].
#[derive(Debug, Clone, PartialEq)]
pub enum RawStreamItem {
    /// A notification tagged with this stream's id.
    Notification { method: String, params: Value },
    /// The request's result: the server closed the stream gracefully.
    Result(Value),
    /// The request's JSON-RPC error: the stream was refused or ended.
    Error { code: i64, message: String, data: Option<Value> },
    /// The connection under the stream went away (EOF, network error).
    Closed(String),
}

impl RawStreamItem {
    /// The item for a JSON-RPC response object (`result` or `error`).
    pub fn from_response(response: &Value) -> RawStreamItem {
        match response.get("error") {
            Some(error) => RawStreamItem::Error {
                code: error.get("code").and_then(Value::as_i64).unwrap_or(-32603),
                message: error.get("message").and_then(Value::as_str).unwrap_or_default().to_string(),
                data: error.get("data").cloned().filter(|d| !d.is_null()),
            },
            None => RawStreamItem::Result(response.get("result").cloned().unwrap_or(Value::Null)),
        }
    }

    /// The item for a notification object, `None` if `message` has no method.
    pub fn from_notification(message: &Value) -> Option<RawStreamItem> {
        Some(RawStreamItem::Notification {
            method: message.get("method")?.as_str()?.to_string(),
            params: message.get("params").cloned().unwrap_or(Value::Null),
        })
    }
}

/// A long-lived request and the messages tagged with its id. Dropping it
/// cancels the request.
pub struct RawStream {
    id: u64,
    rx: mpsc::UnboundedReceiver<RawStreamItem>,
    on_drop: Option<Box<dyn FnOnce() + Send>>,
}

impl std::fmt::Debug for RawStream {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RawStream").field("id", &self.id).finish()
    }
}

impl RawStream {
    /// A stream fed by `rx`; `on_drop` cancels the request (runs once).
    pub fn new(id: u64, rx: mpsc::UnboundedReceiver<RawStreamItem>, on_drop: impl FnOnce() + Send + 'static) -> Self {
        RawStream { id, rx, on_drop: Some(Box::new(on_drop)) }
    }

    /// The JSON-RPC id of the request (the subscription id on the wire).
    pub fn id(&self) -> u64 {
        self.id
    }

    /// The next message; `None` once the transport dropped the stream.
    pub async fn next(&mut self) -> Option<RawStreamItem> {
        self.rx.recv().await
    }
}

impl Drop for RawStream {
    fn drop(&mut self) {
        if let Some(cancel) = self.on_drop.take() {
            cancel();
        }
    }
}

/// Routes stream messages that share one server channel to their
/// [`RawStream`], by subscription id.
#[derive(Debug, Default)]
pub struct StreamRouter {
    routes: StdMutex<HashMap<String, mpsc::UnboundedSender<RawStreamItem>>>,
}

impl StreamRouter {
    /// Start routing messages for request `id`. Register before the request
    /// is written, so nothing the server sends early is lost.
    pub fn register(&self, id: u64) -> mpsc::UnboundedReceiver<RawStreamItem> {
        let (tx, rx) = mpsc::unbounded_channel();
        if let Ok(mut routes) = self.routes.lock() {
            routes.insert(id.to_string(), tx);
        }
        rx
    }

    /// Stop routing request `id` (cancelled or ended).
    pub fn remove(&self, id: u64) {
        if let Ok(mut routes) = self.routes.lock() {
            routes.remove(&id.to_string());
        }
    }

    /// Deliver a notification that carries a known subscription id. Returns
    /// whether it belonged to a stream (then it is not a general notification).
    pub fn route_notification(&self, message: &Value) -> bool {
        let Some(key) = notification_subscription_key(message) else { return false };
        let Ok(mut routes) = self.routes.lock() else { return false };
        let Some(tx) = routes.get(&key) else { return false };
        let Some(item) = RawStreamItem::from_notification(message) else { return false };
        if tx.send(item).is_err() {
            routes.remove(&key);
        }
        true
    }

    /// Deliver the response to a stream request (its end). Returns whether
    /// the response belonged to a stream.
    pub fn route_response(&self, message: &Value) -> bool {
        let Some(key) = message.get("id").and_then(crate::protocol::subscription_key) else { return false };
        let Ok(mut routes) = self.routes.lock() else { return false };
        let Some(tx) = routes.remove(&key) else { return false };
        let _ = tx.send(RawStreamItem::from_response(message));
        true
    }

    /// End every stream: the channel under them closed.
    pub fn close_all(&self, reason: &str) {
        if let Ok(mut routes) = self.routes.lock() {
            for (_, tx) in routes.drain() {
                let _ = tx.send(RawStreamItem::Closed(reason.to_string()));
            }
        }
    }
}

/// The `notifications/cancelled` body for a stream request.
pub(crate) fn cancel_message(id: u64) -> Value {
    json!({ "jsonrpc": "2.0", "method": "notifications/cancelled", "params": { "requestId": id, "reason": "stream closed by client" } })
}

/// Server notifications that are not part of a stream (resources, lists,
/// progress). Lagging subscribers skip what they missed.
#[derive(Debug)]
pub struct ServerNotifications {
    rx: broadcast::Receiver<Value>,
}

impl ServerNotifications {
    pub fn new(rx: broadcast::Receiver<Value>) -> Self {
        ServerNotifications { rx }
    }

    /// The next notification; `None` once the transport closed.
    pub async fn recv(&mut self) -> Option<ServerNotification> {
        loop {
            match self.rx.recv().await {
                Ok(message) => {
                    if let Some(n) = ServerNotification::from_message(&message) {
                        return Some(n);
                    }
                }
                Err(broadcast::error::RecvError::Lagged(missed)) => {
                    tracing::warn!(missed, "server notification subscriber lagged");
                }
                Err(broadcast::error::RecvError::Closed) => return None,
            }
        }
    }
}

/// Settings for one [`EventStream`].
#[derive(Debug, Clone)]
pub struct EventStreamConfig {
    /// `maxAgeMs`: how far back the server may replay when there is no cursor.
    pub max_age_ms: Option<u64>,
    /// `heartbeatMs` suggested to the server (it grants the real one).
    pub heartbeat_ms: Option<u64>,
    /// First reconnect delay before jitter; doubles per failed attempt.
    pub reconnect_base: Duration,
    /// Largest reconnect delay before jitter.
    pub reconnect_max: Duration,
    /// Give up after this many reconnects in a row without an `active`
    /// (0 = never).
    pub max_attempts: u32,
}

impl Default for EventStreamConfig {
    fn default() -> Self {
        EventStreamConfig {
            max_age_ms: None,
            heartbeat_ms: None,
            reconnect_base: Duration::from_secs(1),
            reconnect_max: Duration::from_secs(60),
            max_attempts: 0,
        }
    }
}

/// What an [`EventStream`] reports.
#[derive(Debug, Clone, PartialEq)]
pub enum EventStreamItem {
    /// The server confirmed the subscription (`notifications/events/active`),
    /// first and again after a gap (`truncated: true`).
    Active { cursor: Option<String>, truncated: bool, heartbeat_ms: u64 },
    /// One event occurrence (`eventId`, `name`, `timestamp`, `data`, `cursor`).
    Event(Value),
    /// Keepalive; `cursor` is how far the server has checked.
    Heartbeat { cursor: Option<String> },
    /// A recoverable failure (`notifications/events/error`); the stream stays.
    Error { code: i64, message: String, data: Option<Value> },
    /// The stream dropped and is reopened from the cursor after `delay`.
    Reconnecting { attempt: u32, delay: Duration, reason: String },
    /// The subscription ended (`notifications/events/terminated`, or the
    /// server refused it). `kind` maps both error dialects; an expired
    /// subscription is `NotFound` with `data.reason: "expired"`.
    Terminated { kind: Option<EventErrorKind>, code: i64, message: String, data: Option<Value> },
    /// `max_attempts` reconnects failed in a row; the stream stopped.
    GaveUp { reason: String },
}

/// A supervised `events/stream` subscription. Dropping it cancels the stream.
#[derive(Debug)]
pub struct EventStream {
    rx: mpsc::Receiver<EventStreamItem>,
    cursor: Arc<StdMutex<Option<String>>>,
    task: JoinHandle<()>,
}

impl EventStream {
    /// The next item; `None` after `Terminated` / `GaveUp`.
    pub async fn next(&mut self) -> Option<EventStreamItem> {
        self.rx.recv().await
    }

    /// The last cursor the server gave (safe to persist), `None` when the
    /// event type has no replay or nothing arrived yet.
    pub fn cursor(&self) -> Option<String> {
        self.cursor.lock().ok().and_then(|c| c.clone())
    }
}

impl Drop for EventStream {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// Errors after which reopening the same subscription cannot succeed.
fn is_fatal(code: i64) -> bool {
    matches!(
        parse_error_code(code),
        Some(EventErrorKind::NotFound | EventErrorKind::Forbidden | EventErrorKind::Unsupported)
    ) || code == -32602
        || code == -32601
}

/// `Some(new cursor)` when `params` carries `cursor` (`null` = no replay:
/// forget the old one, per SEP "MUST NOT persist"), `None` to keep it.
fn cursor_in(params: &Value) -> Option<Option<String>> {
    params.get("cursor").map(|c| c.as_str().map(String::from))
}

/// Reconnect delay for the `attempt`-th reconnect (1-based): exponential,
/// capped, then a random 50-100 % of it so clients do not return together.
pub fn reconnect_delay(config: &EventStreamConfig, attempt: u32) -> Duration {
    let exp = attempt.saturating_sub(1).min(16);
    let base = config.reconnect_base.saturating_mul(1u32 << exp).min(config.reconnect_max);
    let factor = 0.5 + 0.5 * rand::random::<f64>();
    base.mul_f64(factor).max(Duration::from_millis(1))
}

fn error_parts(params: &Value) -> (i64, String, Option<Value>) {
    let error = params.get("error").cloned().unwrap_or(Value::Null);
    (
        error.get("code").and_then(Value::as_i64).unwrap_or(-32603),
        error.get("message").and_then(Value::as_str).unwrap_or_default().to_string(),
        error.get("data").cloned().filter(|d| !d.is_null()),
    )
}

fn terminated(code: i64, message: String, data: Option<Value>) -> EventStreamItem {
    EventStreamItem::Terminated { kind: parse_error_code(code), code, message, data }
}

/// How one stream connection ended.
enum Ended {
    /// Reopen from the cursor.
    Reconnect(String),
    /// The subscription is over; stop.
    Stop,
}

struct Supervisor {
    client: McpClient,
    name: String,
    arguments: Value,
    config: EventStreamConfig,
    cursor: Arc<StdMutex<Option<String>>>,
    tx: mpsc::Sender<EventStreamItem>,
}

impl Supervisor {
    fn cursor(&self) -> Option<String> {
        self.cursor.lock().ok().and_then(|c| c.clone())
    }

    fn take_cursor(&self, params: &Value) {
        if let (Some(next), Ok(mut slot)) = (cursor_in(params), self.cursor.lock()) {
            *slot = next;
        }
    }

    fn params(&self) -> Value {
        let mut params = json!({ "name": self.name, "arguments": self.arguments, "cursor": self.cursor() });
        if let Some(ms) = self.config.max_age_ms {
            params["maxAgeMs"] = json!(ms);
        }
        if let Some(ms) = self.config.heartbeat_ms {
            params["heartbeatMs"] = json!(ms);
        }
        params
    }

    /// Send to the caller; `false` when nobody listens any more.
    async fn emit(&self, item: EventStreamItem) -> bool {
        self.tx.send(item).await.is_ok()
    }

    async fn run(self) {
        let mut attempt: u32 = 0;
        loop {
            let ended = match self.client.open_stream("events/stream", Some(self.params())).await {
                Ok(raw) => self.drive(raw, &mut attempt).await,
                Err(e) => match crate::rpc_error_in(&e) {
                    Some(rpc) => {
                        let (code, message, data) = error_parts(&json!({ "error": rpc }));
                        if is_fatal(code) {
                            let _ = self.emit(terminated(code, message, data)).await;
                            Ended::Stop
                        } else {
                            Ended::Reconnect(format!("{message} ({code})"))
                        }
                    }
                    // Not connected, or the transport was closed on purpose:
                    // reopening cannot work.
                    None if matches!(e, McpError::NotReady | McpError::ConnectionClosed) => {
                        let _ = self.emit(EventStreamItem::GaveUp { reason: e.to_string() }).await;
                        Ended::Stop
                    }
                    None => Ended::Reconnect(e.to_string()),
                },
            };
            let reason = match ended {
                Ended::Stop => return,
                Ended::Reconnect(reason) => reason,
            };
            if self.tx.is_closed() {
                return;
            }
            attempt += 1;
            if self.config.max_attempts > 0 && attempt > self.config.max_attempts {
                let _ = self.emit(EventStreamItem::GaveUp { reason }).await;
                return;
            }
            let delay = reconnect_delay(&self.config, attempt);
            tracing::debug!(name = %self.name, attempt, ?delay, %reason, "events/stream reconnecting");
            if !self.emit(EventStreamItem::Reconnecting { attempt, delay, reason }).await {
                return;
            }
            tokio::time::sleep(delay).await;
        }
    }

    /// Read one stream connection until it ends.
    async fn drive(&self, mut raw: RawStream, attempt: &mut u32) -> Ended {
        let suggested = self.config.heartbeat_ms.unwrap_or(DEFAULT_HEARTBEAT_MS).max(1);
        let mut window = Duration::from_millis(suggested) * HEARTBEAT_MISSES;
        let mut deadline = Instant::now() + window;
        loop {
            let item = tokio::select! {
                biased;
                item = raw.next() => item,
                _ = tokio::time::sleep_until(deadline) => {
                    return Ended::Reconnect(format!("no message for {} ms ({HEARTBEAT_MISSES} heartbeats)", window.as_millis()));
                }
            };
            let (method, params) = match item {
                None => return Ended::Reconnect("stream closed".into()),
                Some(RawStreamItem::Closed(reason)) => return Ended::Reconnect(reason),
                Some(RawStreamItem::Result(_)) => return Ended::Reconnect("server closed the stream".into()),
                Some(RawStreamItem::Error { code, message, data }) => {
                    if is_fatal(code) {
                        let _ = self.emit(terminated(code, message, data)).await;
                        return Ended::Stop;
                    }
                    return Ended::Reconnect(format!("{message} ({code})"));
                }
                Some(RawStreamItem::Notification { method, params }) => (method, params),
            };
            deadline = Instant::now() + window;
            let out = match method.as_str() {
                "notifications/events/active" => {
                    self.take_cursor(&params);
                    let granted = params.get("heartbeatMs").and_then(Value::as_u64).unwrap_or(suggested).max(1);
                    window = Duration::from_millis(granted) * HEARTBEAT_MISSES;
                    deadline = Instant::now() + window;
                    *attempt = 0;
                    EventStreamItem::Active {
                        cursor: self.cursor(),
                        truncated: params.get("truncated").and_then(Value::as_bool).unwrap_or(false),
                        heartbeat_ms: granted,
                    }
                }
                "notifications/events/event" => {
                    self.take_cursor(&params);
                    EventStreamItem::Event(params)
                }
                "notifications/events/heartbeat" => {
                    self.take_cursor(&params);
                    EventStreamItem::Heartbeat { cursor: self.cursor() }
                }
                "notifications/events/error" => {
                    let (code, message, data) = error_parts(&params);
                    EventStreamItem::Error { code, message, data }
                }
                "notifications/events/terminated" => {
                    let (code, message, data) = error_parts(&params);
                    let _ = self.emit(terminated(code, message, data)).await;
                    return Ended::Stop;
                }
                _ => continue,
            };
            if !self.emit(out).await {
                return Ended::Stop;
            }
        }
    }
}

impl McpClient {
    /// Open a long-lived request (`events/stream`, `subscriptions/listen`)
    /// shaped for the negotiated era. The stream's messages are routed by
    /// its id; dropping the [`RawStream`] cancels it. Most callers want
    /// [`Self::events_stream`].
    pub async fn open_stream(&self, method: &str, params: Option<Value>) -> Result<RawStream> {
        self.ensure_initialized()?;
        let params = match &self.era {
            ProtocolEra::Modern { version } => Some(mcp_protocol::client::with_modern_meta(
                params,
                version,
                &self.client_capabilities,
                &self.client_info,
            )),
            _ => params,
        };
        self.transport.open_stream(method, params).await
    }

    /// Subscribe to `name` with push delivery (`events/stream`), resuming
    /// after `cursor` (`None` = from now, or `maxAgeMs` back). The stream
    /// reconnects by itself; read it with [`EventStream::next`] and persist
    /// [`EventStream::cursor`].
    pub fn events_stream(&self, name: &str, arguments: Value, cursor: Option<String>, config: EventStreamConfig) -> EventStream {
        let cursor = Arc::new(StdMutex::new(cursor));
        let (tx, rx) = mpsc::channel(256);
        let supervisor = Supervisor {
            client: self.clone(),
            name: name.to_string(),
            arguments,
            config,
            cursor: cursor.clone(),
            tx,
        };
        let task = tokio::spawn(supervisor.run());
        EventStream { rx, cursor, task }
    }

    /// `resources/subscribe`: the server then sends
    /// `notifications/resources/updated` for `uri`
    /// ([`Self::subscribe_notifications`]).
    pub async fn subscribe_resource(&self, uri: &str) -> Result<()> {
        self.send("resources/subscribe", Some(json!({ "uri": uri }))).await.map(|_| ())
    }

    /// `resources/unsubscribe` for `uri`.
    pub async fn unsubscribe_resource(&self, uri: &str) -> Result<()> {
        self.send("resources/unsubscribe", Some(json!({ "uri": uri }))).await.map(|_| ())
    }

    /// Server notifications outside streams: resource updates, list changes
    /// and progress. Subscribe before the request that causes them. `None`
    /// when the transport has no server-to-client channel.
    pub fn subscribe_notifications(&self) -> Option<ServerNotifications> {
        self.transport.subscribe_notifications().map(ServerNotifications::new)
    }

    /// Send a request with `_meta.progressToken = token`; the server reports
    /// progress as [`ServerNotification::Progress`] with that token.
    pub async fn request_with_progress(&self, method: &str, params: Option<Value>, token: Value) -> Result<Value> {
        let mut params = match params {
            Some(Value::Object(map)) => Value::Object(map),
            _ => json!({}),
        };
        if !params.get("_meta").is_some_and(Value::is_object) {
            params["_meta"] = json!({});
        }
        params["_meta"]["progressToken"] = token;
        self.send(method, Some(params)).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{McpTransport, TransportType};
    use async_trait::async_trait;
    use std::collections::VecDeque;

    /// One scripted `events/stream` connection: items sent at open, and
    /// whether the server then keeps it open (silent) or drops it.
    struct Script {
        items: Vec<RawStreamItem>,
        keep_open: bool,
    }

    /// The network edge as an in-process modern server: answers
    /// `server/discover`, and serves `events/stream` from scripts. The
    /// client under test is the real `McpClient` + `EventStream`.
    #[derive(Default)]
    struct FakeStreamServer {
        scripts: StdMutex<VecDeque<Script>>,
        opens: StdMutex<Vec<Value>>,
        held: StdMutex<Vec<mpsc::UnboundedSender<RawStreamItem>>>,
    }

    impl std::fmt::Debug for FakeStreamServer {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("FakeStreamServer")
        }
    }

    #[async_trait]
    impl McpTransport for FakeStreamServer {
        async fn request(&self, method: &str, _params: Option<Value>) -> Result<Value> {
            match method {
                "server/discover" => Ok(json!({
                    "resultType": "complete",
                    "supportedVersions": [mcp_protocol::LATEST],
                    "capabilities": { "extensions": { "io.modelcontextprotocol/events": {} } }
                })),
                _ => Err(McpError::JsonRpc { code: -32601, message: "Method not found".into(), data: None }),
            }
        }
        async fn notify(&self, _method: &str, _params: Option<Value>) -> Result<()> {
            Ok(())
        }
        async fn open_stream(&self, method: &str, params: Option<Value>) -> Result<RawStream> {
            assert_eq!(method, "events/stream");
            let id = {
                let mut opens = self.opens.lock().unwrap();
                opens.push(params.unwrap_or(Value::Null));
                opens.len() as u64
            };
            let script = self.scripts.lock().unwrap().pop_front().unwrap_or(Script { items: vec![], keep_open: true });
            let (tx, rx) = mpsc::unbounded_channel();
            for item in script.items {
                tx.send(item).unwrap();
            }
            if script.keep_open {
                self.held.lock().unwrap().push(tx);
            }
            Ok(RawStream::new(id, rx, || {}))
        }
        async fn is_healthy(&self) -> bool {
            true
        }
        async fn close(&self) -> Result<()> {
            Ok(())
        }
        fn transport_type(&self) -> TransportType {
            TransportType::StreamableHttp
        }
    }

    fn note(method: &str, params: Value) -> RawStreamItem {
        RawStreamItem::Notification { method: method.into(), params }
    }

    fn fast() -> EventStreamConfig {
        EventStreamConfig {
            reconnect_base: Duration::from_millis(1),
            reconnect_max: Duration::from_millis(5),
            ..EventStreamConfig::default()
        }
    }

    async fn connected(server: Arc<FakeStreamServer>) -> McpClient {
        let mut client = McpClient::new(server);
        client.initialize().await.expect("fake server initializes");
        client
    }

    async fn next(stream: &mut EventStream) -> EventStreamItem {
        tokio::time::timeout(Duration::from_secs(5), stream.next()).await.expect("stream item in time").expect("stream open")
    }

    #[tokio::test]
    async fn reconnect_resumes_from_the_last_cursor() {
        let server = Arc::new(FakeStreamServer::default());
        server.scripts.lock().unwrap().extend([
            Script {
                items: vec![
                    note("notifications/events/active", json!({ "cursor": "c1", "truncated": false, "heartbeatMs": 60000 })),
                    note("notifications/events/event", json!({ "eventId": "e1", "name": "email.received", "cursor": "c2" })),
                    note("notifications/events/heartbeat", json!({ "cursor": "c3" })),
                    RawStreamItem::Closed("connection reset".into()),
                ],
                keep_open: false,
            },
            Script {
                items: vec![note("notifications/events/active", json!({ "cursor": "c3", "truncated": false, "heartbeatMs": 60000 }))],
                keep_open: true,
            },
        ]);
        let client = connected(server.clone()).await;
        let mut stream = client.events_stream("email.received", json!({ "from": "*" }), Some("c0".into()), fast());

        assert!(matches!(next(&mut stream).await, EventStreamItem::Active { cursor: Some(c), .. } if c == "c1"));
        assert!(matches!(next(&mut stream).await, EventStreamItem::Event(e) if e["eventId"] == "e1"));
        assert_eq!(next(&mut stream).await, EventStreamItem::Heartbeat { cursor: Some("c3".into()) });
        assert!(matches!(next(&mut stream).await, EventStreamItem::Reconnecting { attempt: 1, reason, .. } if reason == "connection reset"));
        assert!(matches!(next(&mut stream).await, EventStreamItem::Active { .. }));

        let opens = server.opens.lock().unwrap().clone();
        assert_eq!(opens.len(), 2);
        assert_eq!(opens[0]["cursor"], "c0");
        assert_eq!(opens[0]["name"], "email.received");
        assert_eq!(opens[0]["arguments"], json!({ "from": "*" }));
        // The heartbeat's cursor, not the last event's.
        assert_eq!(opens[1]["cursor"], "c3");
        assert_eq!(stream.cursor().as_deref(), Some("c3"));
    }

    #[tokio::test]
    async fn a_stream_silent_for_three_heartbeats_reconnects_with_its_cursor() {
        let server = Arc::new(FakeStreamServer::default());
        server.scripts.lock().unwrap().extend([
            Script {
                items: vec![note("notifications/events/active", json!({ "cursor": "h1", "heartbeatMs": 10 }))],
                keep_open: true,
            },
            Script { items: vec![note("notifications/events/active", json!({ "cursor": "h1", "heartbeatMs": 60000 }))], keep_open: true },
        ]);
        let client = connected(server.clone()).await;
        let mut stream = client.events_stream("site.down", json!({}), None, fast());

        assert!(matches!(next(&mut stream).await, EventStreamItem::Active { heartbeat_ms: 10, .. }));
        assert!(matches!(next(&mut stream).await, EventStreamItem::Reconnecting { attempt: 1, .. }));
        assert!(matches!(next(&mut stream).await, EventStreamItem::Active { heartbeat_ms: 60000, .. }));
        let opens = server.opens.lock().unwrap().clone();
        assert_eq!(opens[0]["cursor"], Value::Null);
        assert_eq!(opens[1]["cursor"], "h1");
    }

    #[tokio::test]
    async fn terminated_ends_the_stream_and_maps_both_dialects() {
        for code in [-32024, -32012] {
            let server = Arc::new(FakeStreamServer::default());
            server.scripts.lock().unwrap().push_back(Script {
                items: vec![note(
                    "notifications/events/terminated",
                    json!({ "error": { "code": code, "message": "Forbidden", "data": { "reason": "ended_by_owner" } } }),
                )],
                keep_open: true,
            });
            let client = connected(server.clone()).await;
            let mut stream = client.events_stream("call.started", json!({}), None, fast());
            let item = next(&mut stream).await;
            assert!(
                matches!(&item, EventStreamItem::Terminated { kind: Some(EventErrorKind::Forbidden), data: Some(d), .. } if d["reason"] == "ended_by_owner"),
                "{item:?}"
            );
            assert!(tokio::time::timeout(Duration::from_secs(5), stream.next()).await.unwrap().is_none());
            assert_eq!(server.opens.lock().unwrap().len(), 1, "a terminated subscription is not reopened");
        }
    }

    #[test]
    fn reconnect_delay_is_jittered_and_capped() {
        let config = EventStreamConfig { reconnect_base: Duration::from_secs(1), reconnect_max: Duration::from_secs(8), ..Default::default() };
        for _ in 0..50 {
            let first = reconnect_delay(&config, 1);
            assert!(first >= Duration::from_millis(500) && first <= Duration::from_secs(1), "{first:?}");
            let late = reconnect_delay(&config, 30);
            assert!(late >= Duration::from_secs(4) && late <= Duration::from_secs(8), "{late:?}");
        }
    }
}
