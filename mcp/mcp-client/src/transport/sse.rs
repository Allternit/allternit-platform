//! SSE (Server-Sent Events) transport implementation for MCP client
//!
//! This transport communicates with MCP servers over HTTP:
//! - HTTP POST for JSON-RPC requests
//! - SSE stream for server→client messages (notifications)
//!
//! Features:
//! - Automatic reconnection with exponential backoff
//! - OAuth Bearer token injection
//! - Connection health monitoring

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use futures::StreamExt;
use reqwest::{Client, StatusCode};
use serde_json::Value;
use tokio::sync::RwLock;
use tracing::{debug, error, info, trace, warn};

use crate::error::{McpError, Result, TransportError};
use crate::events_stream::{self, RawStream, RawStreamItem, StreamRouter};
use crate::protocol::{JsonRpcRequest, JsonRpcResponse};
use crate::transport::streamable_http::{SseEvent, SseParser};
use crate::transport::{McpTransport, TransportType};

/// SSE transport for MCP communication
///
/// Uses HTTP POST for requests and SSE stream for server messages.
#[derive(Debug)]
pub struct SseTransport {
    /// HTTP client
    client: Client,
    /// Base URL for the MCP server
    base_url: String,
    /// SSE endpoint path
    sse_path: String,
    /// POST endpoint path
    post_path: String,
    /// Authentication token
    auth_token: Arc<RwLock<Option<String>>>,
    /// Request timeout
    timeout: Duration,
    /// Request ID counter
    request_counter: AtomicU64,
    /// Whether the transport is closed
    closed: AtomicBool,
    /// Reconnection configuration
    reconnect_config: ReconnectConfig,
    /// Current reconnection attempts
    reconnect_attempts: AtomicU64,
    /// Notifications from the SSE stream that belong to no `events/stream`
    notification_tx: tokio::sync::broadcast::Sender<Value>,
    /// Open `events/stream` requests, by subscription id; their messages
    /// arrive on the shared SSE stream
    streams: Arc<StreamRouter>,
}

/// Configuration for SSE transport
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct SseConfig {
    /// Server base URL
    pub url: String,
    /// SSE endpoint path (default: "/sse")
    pub sse_path: Option<String>,
    /// POST endpoint path (default: "/message")
    pub post_path: Option<String>,
    /// Authentication token (optional)
    pub auth_token: Option<String>,
    /// Request timeout in seconds (default: 60)
    pub timeout_secs: u64,
    /// Reconnection configuration
    pub reconnect: ReconnectConfig,
    /// Connect `host` to exactly this address instead of resolving it again
    /// (closes the DNS-rebinding gap after a caller validated the address).
    #[serde(skip)]
    pub pin: Option<(String, std::net::SocketAddr)>,
}

/// Reconnection configuration
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct ReconnectConfig {
    /// Enable automatic reconnection
    pub enabled: bool,
    /// Base delay for exponential backoff
    pub base_delay: Duration,
    /// Maximum delay between reconnection attempts
    pub max_delay: Duration,
    /// Maximum number of reconnection attempts (0 = unlimited)
    pub max_attempts: u32,
    /// Jitter factor (0.0 - 1.0)
    pub jitter: f64,
}

impl Default for ReconnectConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            base_delay: Duration::from_secs(1),
            max_delay: Duration::from_secs(60),
            max_attempts: 10,
            jitter: 0.1,
        }
    }
}

impl SseTransport {
    /// Create a new SSE transport
    ///
    /// # Arguments
    /// * `config` - Configuration for the SSE transport
    pub fn new(config: SseConfig) -> Result<Arc<Self>> {
        info!("Creating SSE transport for: {}", config.url);

        let mut builder = Client::builder().timeout(Duration::from_secs(config.timeout_secs));
        if let Some((host, addr)) = &config.pin {
            builder = builder.resolve(host, *addr);
        }
        // No redirects: the host SSRF-checks and pins the connector address.
        let client = builder
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|e| TransportError::Http {
                status: 0,
                message: format!("Failed to create HTTP client: {e}"),
            })?;

        let transport = Arc::new(Self {
            client,
            base_url: config.url.trim_end_matches('/').to_string(),
            sse_path: config.sse_path.unwrap_or_else(|| "/sse".to_string()),
            post_path: config.post_path.unwrap_or_else(|| "/message".to_string()),
            auth_token: Arc::new(RwLock::new(config.auth_token)),
            timeout: Duration::from_secs(config.timeout_secs),
            request_counter: AtomicU64::new(1),
            closed: AtomicBool::new(false),
            reconnect_config: config.reconnect,
            reconnect_attempts: AtomicU64::new(0),
            notification_tx: tokio::sync::broadcast::channel(events_stream::NOTIFICATION_BUFFER).0,
            streams: Arc::new(StreamRouter::default()),
        });

        // Start the SSE listener task
        let transport_clone = transport.clone();
        tokio::spawn(async move {
            transport_clone.sse_listener_loop().await;
        });

        info!("SSE transport created successfully");
        Ok(transport)
    }

    /// Create a new SSE transport with OAuth token
    pub fn with_auth(url: impl Into<String>, token: String) -> Result<Arc<Self>> {
        Self::new(SseConfig {
            url: url.into(),
            sse_path: None,
            post_path: None,
            auth_token: Some(token),
            timeout_secs: 60,
            reconnect: ReconnectConfig::default(),
            pin: None,
        })
    }

    /// Set or update the authentication token
    pub async fn set_auth_token(&self, token: Option<String>) {
        let mut auth = self.auth_token.write().await;
        *auth = token;
    }

    /// Get the full URL for a path
    fn url(&self, path: &str) -> String {
        format!("{}{}", self.base_url, path)
    }

    /// Build request headers with optional auth
    async fn build_headers(&self) -> reqwest::header::HeaderMap {
        let mut headers = reqwest::header::HeaderMap::new();
        headers.insert(
            reqwest::header::CONTENT_TYPE,
            "application/json".parse().unwrap(),
        );
        headers.insert(reqwest::header::ACCEPT, "application/json".parse().unwrap());

        // Add Bearer token if available
        if let Some(token) = self.auth_token.read().await.as_ref() {
            if let Ok(auth_value) = format!("Bearer {token}").parse() {
                headers.insert(reqwest::header::AUTHORIZATION, auth_value);
            }
        }

        headers
    }

    /// Calculate backoff delay with jitter
    fn backoff_delay(&self, attempt: u64) -> Duration {
        if !self.reconnect_config.enabled {
            return Duration::MAX;
        }

        let exponent = attempt.min(10) as u32;
        let delay_secs = self
            .reconnect_config
            .base_delay
            .as_secs()
            .saturating_mul(2_u64.saturating_pow(exponent));
        let delay = Duration::from_secs(delay_secs.min(self.reconnect_config.max_delay.as_secs()));

        // Add jitter
        if self.reconnect_config.jitter > 0.0 {
            let jitter_factor =
                1.0 + (rand::random::<f64>() - 0.5) * 2.0 * self.reconnect_config.jitter;
            let jittered_millis = (delay.as_millis() as f64 * jitter_factor) as u64;
            Duration::from_millis(jittered_millis)
        } else {
            delay
        }
    }

    /// Check if we should attempt reconnection
    fn should_reconnect(&self) -> bool {
        if !self.reconnect_config.enabled {
            return false;
        }

        if self.closed.load(Ordering::SeqCst) {
            return false;
        }

        let attempts = self.reconnect_attempts.load(Ordering::SeqCst);
        if self.reconnect_config.max_attempts > 0 {
            attempts < self.reconnect_config.max_attempts as u64
        } else {
            true
        }
    }

    /// SSE listener loop with automatic reconnection
    async fn sse_listener_loop(&self) {
        loop {
            if self.closed.load(Ordering::SeqCst) {
                debug!("SSE listener loop ending (transport closed)");
                break;
            }

            match self.connect_sse().await {
                Ok(()) => {
                    // Reset reconnect attempts on successful connection
                    self.reconnect_attempts.store(0, Ordering::SeqCst);
                }
                Err(e) => {
                    warn!("SSE connection error: {e}");

                    if !self.should_reconnect() {
                        error!("Max reconnection attempts reached or reconnection disabled");
                        break;
                    }

                    let attempt = self.reconnect_attempts.fetch_add(1, Ordering::SeqCst);
                    let delay = self.backoff_delay(attempt);
                    warn!("Reconnecting in {:?} (attempt {})", delay, attempt + 1);
                    tokio::time::sleep(delay).await;
                }
            }
        }
    }

    /// Connect to SSE stream and process events
    async fn connect_sse(&self) -> Result<()> {
        let url = self.url(&self.sse_path);
        debug!("Connecting to SSE stream: {url}");

        let mut headers = self.build_headers().await;
        headers.insert(reqwest::header::ACCEPT, "text/event-stream".parse().unwrap());
        // The stream outlives the client's per-request timeout; without this
        // override it was cut (and notifications lost) every `timeout_secs`.
        let response = self
            .client
            .get(&url)
            .headers(headers)
            .timeout(events_stream::STREAM_HTTP_TIMEOUT)
            .send()
            .await
            .map_err(|e| TransportError::Http {
                status: 0,
                message: format!("SSE connection failed: {e}"),
            })?;

        let status = response.status();
        if !status.is_success() {
            return Err(TransportError::Http {
                status: status.as_u16(),
                message: format!("SSE connection failed with status: {status}"),
            }
            .into());
        }

        info!("SSE connection established");
        // This function only returns once the stream is lost, so the attempt
        // counter is reset here; otherwise ten drops over the transport's
        // life stopped the listener (and every later notification) for good.
        self.reconnect_attempts.store(0, Ordering::SeqCst);

        // Process SSE events. Frames can span chunks (and a chunk can end
        // inside a UTF-8 sequence), so bytes are buffered until a whole line.
        let mut stream = response.bytes_stream();
        let mut parser = SseParser::default();
        let mut pending: Vec<u8> = Vec::new();

        let ended = loop {
            let Some(chunk) = stream.next().await else {
                break TransportError::Sse("Stream ended unexpectedly".to_string());
            };
            if self.closed.load(Ordering::SeqCst) {
                break TransportError::Sse("transport closed".to_string());
            }
            match chunk {
                Ok(bytes) => {
                    pending.extend_from_slice(&bytes);
                    let complete = pending.iter().rposition(|b| *b == b'\n' || *b == b'\r').map_or(0, |i| i + 1);
                    if complete == 0 {
                        continue;
                    }
                    let text = String::from_utf8_lossy(&pending[..complete]).into_owned();
                    pending.drain(..complete);
                    for event in parser.push(&text) {
                        self.handle_sse_event(&event);
                    }
                }
                Err(e) => {
                    warn!("SSE stream error: {e}");
                    break TransportError::Sse(format!("Stream error: {e}"));
                }
            }
        };

        warn!("SSE stream ended");
        // Streams riding on this connection lost it; they reopen from their
        // cursor on the next connection.
        self.streams.close_all("SSE stream dropped");
        Err(ended.into())
    }

    /// Deliver one server-sent message: a stream's notification or answer to
    /// its stream, any other notification to subscribers.
    fn handle_sse_event(&self, event: &SseEvent) {
        if event.data.is_empty() {
            return;
        }
        // `endpoint` (and other non-JSON events) carry no JSON-RPC message.
        let Ok(message) = serde_json::from_str::<Value>(&event.data) else {
            trace!(event = ?event.event, "skipping non-JSON SSE event");
            return;
        };
        let has_method = message.get("method").is_some();
        let has_id = message.get("id").is_some();
        match (has_method, has_id) {
            (true, false) => {
                if !self.streams.route_notification(&message) {
                    // Read it outside the macro: inside `debug!`, `Value` names tracing's trait.
                    let method = message.get("method").and_then(serde_json::Value::as_str).unwrap_or_default().to_string();
                    debug!("SSE notification: {method}");
                    let _ = self.notification_tx.send(message);
                }
            }
            (false, true) => {
                // Answers to plain requests come back in the POST body.
                let _ = self.streams.route_response(&message);
            }
            _ => trace!("SSE server request ignored (not supported on HTTP+SSE)"),
        }
    }

    /// Send a JSON-RPC request via HTTP POST
    async fn send_post_request(&self, request: &JsonRpcRequest) -> Result<Value> {
        if self.closed.load(Ordering::SeqCst) {
            return Err(McpError::ConnectionClosed);
        }

        let url = self.url(&self.post_path);
        let headers = self.build_headers().await;
        let body = serde_json::to_vec(request)?;

        trace!("POST {url}: {}", String::from_utf8_lossy(&body));

        let response = self
            .client
            .post(&url)
            .headers(headers)
            .body(body)
            .send()
            .await
            .map_err(|e| TransportError::Http {
                status: 0,
                message: format!("Request failed: {e}"),
            })?;

        let status = response.status();

        // Handle authentication errors
        if status == StatusCode::UNAUTHORIZED {
            return Err(McpError::OAuth(crate::error::OAuthError::TokenExpired));
        }

        if !status.is_success() {
            let error_text = response
                .text()
                .await
                .unwrap_or_else(|_| "Unknown error".to_string());
            return Err(TransportError::Http {
                status: status.as_u16(),
                message: error_text,
            }
            .into());
        }

        let response_body = response.bytes().await.map_err(|e| TransportError::Http {
            status: 0,
            message: format!("Failed to read response: {e}"),
        })?;

        let response_str = String::from_utf8_lossy(&response_body);
        trace!("Response: {response_str}");

        // Notifications are acknowledged with an empty 202/204 body.
        if response_body.iter().all(|b| b.is_ascii_whitespace()) {
            return Ok(Value::Null);
        }
        let json_response: JsonRpcResponse = serde_json::from_slice(&response_body)?;

        if let Some(error) = json_response.error {
            Err(McpError::JsonRpc {
                code: error.code,
                message: error.message,
                data: error.data,
            })
        } else {
            Ok(json_response.result.unwrap_or(Value::Null))
        }
    }

    /// Perform a health check
    pub async fn health_check(&self) -> bool {
        let url = self.url(&self.post_path);
        let headers = self.build_headers().await;

        match self.client.head(&url).headers(headers).send().await {
            Ok(response) => response.status().is_success(),
            Err(_) => false,
        }
    }
}

#[async_trait]
impl McpTransport for SseTransport {
    async fn request(&self, method: &str, params: Option<Value>) -> Result<Value> {
        let id = self.request_counter.fetch_add(1, Ordering::SeqCst);
        let request = JsonRpcRequest::new(id, method, params);
        self.send_post_request(&request).await
    }

    async fn notify(&self, method: &str, params: Option<Value>) -> Result<()> {
        // Notifications are the same as requests but without waiting for response
        // In SSE transport, we can just send without ID
        let request = JsonRpcRequest::notification(method, params);
        let _ = self.send_post_request(&request).await?;
        Ok(())
    }

    async fn send(&self, message: crate::protocol::JsonRpcMessage) -> Result<()> {
        // POST the message; the reply (if any) is not surfaced here.
        use crate::protocol::JsonRpcMessage;
        let body = match message {
            JsonRpcMessage::Request(r) => r,
            JsonRpcMessage::Notification(n) => JsonRpcRequest::notification(n.method, n.params),
            _ => return Err(McpError::Protocol("clients may only send requests and notifications".into())),
        };
        let _ = self.send_post_request(&body).await?;
        Ok(())
    }

    async fn open_stream(&self, method: &str, params: Option<Value>) -> Result<RawStream> {
        if self.closed.load(Ordering::SeqCst) {
            return Err(McpError::ConnectionClosed);
        }
        let id = self.request_counter.fetch_add(1, Ordering::SeqCst);
        // Route before POSTing: the stream's messages arrive on the SSE GET.
        let mut rx = self.streams.register(id);
        let request = JsonRpcRequest::new(id, method, params);
        match self.send_post_request(&request).await {
            // 202: everything follows on the SSE stream.
            Ok(Value::Null) => {}
            // A server that answered in the POST body ended the stream already.
            Ok(result) => {
                self.streams.remove(id);
                let (tx, new_rx) = tokio::sync::mpsc::unbounded_channel();
                let _ = tx.send(RawStreamItem::Result(result));
                rx = new_rx;
            }
            Err(e) => {
                self.streams.remove(id);
                return Err(e);
            }
        }
        let streams = self.streams.clone();
        let client = self.client.clone();
        let url = self.url(&self.post_path);
        let headers = self.build_headers().await;
        Ok(RawStream::new(id, rx, move || {
            streams.remove(id);
            let Ok(runtime) = tokio::runtime::Handle::try_current() else { return };
            let body = events_stream::cancel_message(id);
            runtime.spawn(async move {
                let _ = client.post(&url).headers(headers).json(&body).send().await;
            });
        }))
    }

    fn subscribe_notifications(&self) -> Option<tokio::sync::broadcast::Receiver<Value>> {
        Some(self.notification_tx.subscribe())
    }

    async fn is_healthy(&self) -> bool {
        !self.closed.load(Ordering::SeqCst) && self.health_check().await
    }

    async fn close(&self) -> Result<()> {
        info!("Closing SSE transport");
        self.closed.store(true, Ordering::SeqCst);
        Ok(())
    }

    fn transport_type(&self) -> TransportType {
        TransportType::Sse
    }
}

impl Drop for SseTransport {
    fn drop(&mut self) {
        self.closed.store(true, Ordering::SeqCst);
        debug!("SseTransport dropped");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn test_backoff_delay() {
        let config = SseConfig {
            url: "http://localhost:3000".to_string(),
            sse_path: None,
            post_path: None,
            auth_token: None,
            timeout_secs: 60,
            reconnect: ReconnectConfig {
                enabled: true,
                base_delay: Duration::from_secs(1),
                max_delay: Duration::from_secs(60),
                max_attempts: 10,
                jitter: 0.0,
            },
            pin: None,
        };

        let transport = SseTransport::new(config).unwrap();

        // Test exponential backoff
        assert_eq!(transport.backoff_delay(0).as_secs(), 1);
        assert_eq!(transport.backoff_delay(1).as_secs(), 2);
        assert_eq!(transport.backoff_delay(2).as_secs(), 4);
        assert_eq!(transport.backoff_delay(3).as_secs(), 8);
    }

    #[tokio::test]
    async fn test_should_reconnect() {
        let config = SseConfig {
            url: "http://localhost:3000".to_string(),
            sse_path: None,
            post_path: None,
            auth_token: None,
            timeout_secs: 60,
            reconnect: ReconnectConfig {
                enabled: true,
                base_delay: Duration::from_secs(1),
                max_delay: Duration::from_secs(60),
                max_attempts: 3,
                jitter: 0.0,
            },
            pin: None,
        };

        let transport = SseTransport::new(config).unwrap();
        assert!(transport.should_reconnect());

        transport.reconnect_attempts.store(3, Ordering::SeqCst);
        assert!(!transport.should_reconnect());
    }

    /// Before the fix every notification on the SSE stream hit a TODO and
    /// was dropped (and a frame cut across two chunks could never parse).
    #[tokio::test]
    async fn sse_stream_delivers_notifications_it_used_to_drop() {
        use axum::{body::Body, response::Response, routing::get, Router};
        use futures::stream;

        let app = Router::new().route(
            "/sse",
            get(|| async {
                let frames = vec![
                    "event: endpoint\ndata: /message\n\n",
                    "data: {\"jsonrpc\":\"2.0\",\"method\":\"notifications/resources/upd",
                    "ated\",\"params\":{\"uri\":\"file:///a\"}}\n\n",
                    "data: {\"jsonrpc\":\"2.0\",\"method\":\"notifications/progress\",\"params\":{\"progressToken\":\"t\",\"progress\":1,\"total\":2}}\n\n",
                ];
                // A pause first, so the test has subscribed before anything is sent.
                let body = stream::iter(frames)
                    .then(|frame| async move {
                        tokio::time::sleep(Duration::from_millis(100)).await;
                        Ok::<_, std::io::Error>(bytes::Bytes::from(frame))
                    })
                    .chain(stream::pending());
                Response::builder()
                    .header("content-type", "text/event-stream")
                    .body(Body::from_stream(body))
                    .unwrap()
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

        let transport = SseTransport::new(SseConfig {
            url: format!("http://{addr}"),
            sse_path: None,
            post_path: None,
            auth_token: None,
            timeout_secs: 60,
            reconnect: ReconnectConfig::default(),
            pin: None,
        })
        .unwrap();
        let mut notes = crate::events_stream::ServerNotifications::new(
            transport.subscribe_notifications().expect("SSE has notifications"),
        );

        let first = tokio::time::timeout(Duration::from_secs(5), notes.recv()).await.expect("notification in time");
        assert_eq!(first, Some(crate::protocol::ServerNotification::ResourceUpdated { uri: "file:///a".into() }));
        let second = tokio::time::timeout(Duration::from_secs(5), notes.recv()).await.expect("notification in time");
        assert_eq!(
            second,
            Some(crate::protocol::ServerNotification::Progress {
                token: serde_json::json!("t"),
                progress: 1.0,
                total: Some(2.0),
                message: None,
            })
        );
        transport.close().await.unwrap();
    }
}
