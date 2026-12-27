//! Bot desktop VNC WebSocket proxy
//!
//! Proxies binary WebSocket frames between the browser (noVNC or a raw VNC
//! client) and the guest VNC TCP endpoint. Auth is checked before the
//! upgrade and again inside the spawned task.

use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Extension, Path, Query, State};
use axum::response::IntoResponse;
use axum::routing::get;
use axum::Router;
use futures::{sink::SinkExt, stream::StreamExt};
use hmac::{Hmac, Mac};
use serde::{Deserialize, Serialize};
use sha2::Sha256;
use std::sync::Arc;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::sync::mpsc;
use tracing::{debug, error, info, warn};

use crate::auth::AuthUser;
use crate::AppState;
use crate::BotDesktopControlState;

pub fn bot_desktop_stream_router() -> Router<Arc<AppState>> {
    // This router is nested under `/ws/bots`, so routes are relative to that
    // prefix (e.g. `/:bot_id/desktop/vnc` -> `/ws/bots/:bot_id/desktop/vnc`).
    Router::new().route("/:bot_id/desktop/vnc", get(bot_desktop_ws_handler))
}

#[derive(Debug, Deserialize)]
pub struct DesktopStreamQuery {
    sandbox_id: String,
    token: String,
}

async fn bot_desktop_ws_handler(
    ws: WebSocketUpgrade,
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    Path(bot_id): Path<String>,
    Query(query): Query<DesktopStreamQuery>,
) -> impl IntoResponse {
    let secret = match desktop_ws_secret(&state) {
        Some(s) => s,
        None => {
            warn!("desktop ws secret not configured");
            return (axum::http::StatusCode::SERVICE_UNAVAILABLE, "desktop ws not configured").into_response();
        }
    };

    let claims = match verify_desktop_token(&secret, &query.token) {
        Ok(c) => c,
        Err(e) => {
            warn!(error = %e, "invalid desktop websocket token");
            return (axum::http::StatusCode::FORBIDDEN, "invalid token").into_response();
        }
    };

    // Reject if the token claims do not match the request path / authenticated user.
    if claims.bot_id != bot_id
        || claims.sandbox_id != query.sandbox_id
        || claims.user_id != user.user_id
    {
        return (axum::http::StatusCode::FORBIDDEN, "token mismatch").into_response();
    }

    ws.on_upgrade(move |socket| handle_bot_desktop_socket(socket, state, bot_id, query.sandbox_id, user.user_id))
}

// ── Signed desktop WebSocket tokens ──────────────────────────────────────────

/// Signed context for a computer viewer. Legacy tokens and explicit
/// approval grants do not acquire a lease by opening a socket.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ViewerAttempt {
    pub owner_type: String,
    pub owner_id: String,
    pub id: String,
    pub lease: Option<ViewerLease>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ViewerLease {
    pub acquired_at: String,
    pub device_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DesktopTokenClaims {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub viewer: Option<ViewerAttempt>,
    pub bot_id: String,
    /// Set for computer-scoped tokens (Phase 3 `/ws/computers/*`); bot tokens
    /// leave this unset.
    #[serde(default)]
    pub computer_id: Option<String>,
    /// Token purpose discriminator for computer tokens
    /// ("pty" | "events" | "vnc" | "embed").
    #[serde(default)]
    pub purpose: Option<String>,
    /// VNC-only: when true, the ws proxy suppresses the client->TCP direction
    /// so the viewer cannot inject input (view-only). Absent on legacy tokens
    /// and non-VNC purposes; defaults to false.
    #[serde(default)]
    pub read_only: bool,
    pub sandbox_id: String,
    pub user_id: String,
    pub exp: u64,
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum DesktopTokenError {
    #[error("token has expired")]
    Expired,
    #[error("invalid token format")]
    Format,
    #[error("base64 decode error")]
    Decode,
    #[error("json error")]
    Json,
    #[error("invalid signature")]
    Signature,
    #[error("token is not scoped to this computer")]
    ComputerMismatch,
    #[error("token purpose does not match this endpoint")]
    PurposeMismatch,
}

/// Return the configured desktop WS secret, or a deterministic dev fallback.
/// In production `ALLTERNIT_DESKTOP_WS_SECRET` must be set. In local dev the
/// fallback uses the data dir so restarts do not invalidate in-flight tokens.
pub fn desktop_ws_secret(state: &AppState) -> Option<String> {
    std::env::var("ALLTERNIT_DESKTOP_WS_SECRET")
        .ok()
        .filter(|s| !s.is_empty())
        .or_else(|| {
            if std::env::var("ALLTERNIT_LOCAL_DEV_BYPASS").as_deref() == Ok("true") {
                Some(format!("dev-desktop-ws-secret-{}", state.data_dir.display()))
            } else {
                None
            }
        })
}

/// Sign a short-lived desktop WebSocket token.
pub fn sign_desktop_token(
    secret: &str,
    bot_id: &str,
    sandbox_id: &str,
    user_id: &str,
    expires_in_seconds: u64,
) -> String {
    let header = serde_json::json!({"alg": "HS256", "typ": "DT"});
    let claims = DesktopTokenClaims {
        viewer: None,
        bot_id: bot_id.to_string(),
        computer_id: None,
        purpose: None,
        read_only: false,
        sandbox_id: sandbox_id.to_string(),
        user_id: user_id.to_string(),
        exp: chrono::Utc::now().timestamp() as u64 + expires_in_seconds,
    };

    let header_b64 = b64_encode(&serde_json::to_vec(&header).unwrap_or_default());
    let payload_b64 = b64_encode(&serde_json::to_vec(&claims).unwrap_or_default());
    let signing_input = format!("{}.{}", header_b64, payload_b64);
    let signature = hmac_sign(secret, &signing_input);

    format!("{}.{}", signing_input, signature)
}

/// Sign a short-lived computer-scoped WebSocket token (Phase 3
/// `/ws/computers/:id/*`). The claims carry `computer_id` + `purpose` instead
/// of a bot id; bots never accept these (bot validation requires a bot_id
/// match against the path). `read_only` marks view-only VNC tokens (embed
/// tokens are always signed read-only).
pub fn sign_computer_token(
    secret: &str,
    computer_id: &str,
    sandbox_id: &str,
    user_id: &str,
    expires_in_seconds: u64,
    purpose: &str,
    read_only: bool,
) -> String {
    sign_computer_attempt(secret, computer_id, sandbox_id, user_id, expires_in_seconds, purpose, read_only, None)
}

pub(crate) fn sign_computer_attempt(
    secret: &str,
    computer_id: &str,
    sandbox_id: &str,
    user_id: &str,
    expires_in_seconds: u64,
    purpose: &str,
    read_only: bool,
    viewer: Option<ViewerAttempt>,
) -> String {
    let header = serde_json::json!({"alg": "HS256", "typ": "DT"});
    let claims = DesktopTokenClaims {
        viewer,
        bot_id: String::new(),
        computer_id: Some(computer_id.to_string()),
        purpose: Some(purpose.to_string()),
        read_only,
        sandbox_id: sandbox_id.to_string(),
        user_id: user_id.to_string(),
        exp: chrono::Utc::now().timestamp() as u64 + expires_in_seconds,
    };

    let header_b64 = b64_encode(&serde_json::to_vec(&header).unwrap_or_default());
    let payload_b64 = b64_encode(&serde_json::to_vec(&claims).unwrap_or_default());
    let signing_input = format!("{}.{}", header_b64, payload_b64);
    let signature = hmac_sign(secret, &signing_input);

    format!("{}.{}", signing_input, signature)
}

/// Verify a computer-scoped WebSocket token: signature, expiry, and that the
/// claims name this computer and purpose. Bot tokens (no `computer_id`) are
/// rejected with `ComputerMismatch`.
pub fn verify_computer_token(
    secret: &str,
    token: &str,
    computer_id: &str,
    purpose: &str,
) -> Result<DesktopTokenClaims, DesktopTokenError> {
    let claims = verify_desktop_token(secret, token)?;
    if claims.computer_id.as_deref() != Some(computer_id) {
        return Err(DesktopTokenError::ComputerMismatch);
    }
    if claims.purpose.as_deref() != Some(purpose) {
        return Err(DesktopTokenError::PurposeMismatch);
    }
    Ok(claims)
}

/// Verify a desktop WebSocket token and return its claims.
pub fn verify_desktop_token(secret: &str, token: &str) -> Result<DesktopTokenClaims, DesktopTokenError> {
    let mut parts = token.split('.');
    let header_b64 = parts.next().ok_or(DesktopTokenError::Format)?;
    let payload_b64 = parts.next().ok_or(DesktopTokenError::Format)?;
    let signature_b64 = parts.next().ok_or(DesktopTokenError::Format)?;
    if parts.next().is_some() {
        return Err(DesktopTokenError::Format);
    }

    let signing_input = format!("{}.{}", header_b64, payload_b64);
    let expected = hmac_sign(secret, &signing_input);
    if !constant_time_eq(signature_b64.as_bytes(), expected.as_bytes()) {
        return Err(DesktopTokenError::Signature);
    }

    let payload_bytes = b64_decode(payload_b64).map_err(|_| DesktopTokenError::Decode)?;
    let claims: DesktopTokenClaims = serde_json::from_slice(&payload_bytes).map_err(|_| DesktopTokenError::Json)?;

    let now = chrono::Utc::now().timestamp() as u64;
    if claims.exp < now {
        return Err(DesktopTokenError::Expired);
    }

    Ok(claims)
}

pub(crate) fn hmac_sign(secret: &str, input: &str) -> String {
    type HmacSha256 = Hmac<Sha256>;
    let mut mac = HmacSha256::new_from_slice(secret.as_bytes()).expect("HMAC can take key of any size");
    mac.update(input.as_bytes());
    let result = mac.finalize();
    b64_encode(&result.into_bytes())
}

pub(crate) fn b64_encode(input: &[u8]) -> String {
    use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
    URL_SAFE_NO_PAD.encode(input)
}

pub(crate) fn b64_decode(input: &str) -> Result<Vec<u8>, base64::DecodeError> {
    use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
    URL_SAFE_NO_PAD.decode(input)
}

pub(crate) fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut result = 0u8;
    for (x, y) in a.iter().zip(b.iter()) {
        result |= x ^ y;
    }
    result == 0
}

async fn handle_bot_desktop_socket(
    socket: WebSocket,
    state: Arc<AppState>,
    bot_id: String,
    sandbox_id: String,
    user_id: String,
) {
    // Double-check ownership inside the spawned task before opening any TCP.
    if !verify_bot_ownership(&state, &user_id, &bot_id).await {
        let _ = socket.close().await;
        return;
    }

    let control_state = {
        let sessions = state.bot_desktop_sessions.read().await;
        sessions
            .get(&bot_id)
            .filter(|s| s.sandbox_id == sandbox_id)
            .map(|s| s.control_state)
            .unwrap_or(BotDesktopControlState::BotControls)
    };

    // The human can view the desktop in observe mode and drive it in control
    // mode. Bot-only control rejects the socket so the bot's VNC session is not
    // accidentally shared.
    if !matches!(
        control_state,
        BotDesktopControlState::HumanControls | BotDesktopControlState::HumanObserving
    ) {
        warn!(bot_id, user_id, "Desktop socket opened before take-over");
        let _ = socket.close().await;
        return;
    }

    let endpoint = match &state.vm_driver {
        Some(driver) => match driver.get_desktop_endpoint_by_native_id(&sandbox_id).await {
            Ok(Some(ep)) => ep,
            Ok(None) => {
                warn!(sandbox_id, "No desktop endpoint found");
                let _ = socket.close().await;
                return;
            }
            Err(e) => {
                error!(error = %e, sandbox_id, "Failed to resolve desktop endpoint");
                let _ = socket.close().await;
                return;
            }
        },
        None => {
            warn!("No VM driver available");
            let _ = socket.close().await;
            return;
        }
    };

    if !matches!(endpoint.protocol, allternit_driver_interface::DesktopProtocol::Vnc) {
        warn!(protocol = ?endpoint.protocol, "Only raw VNC over TCP is supported for WebSocket proxy");
        let _ = socket.close().await;
        return;
    }

    let tcp_addr = match parse_tcp_addr(&endpoint.url) {
        Some(addr) => addr,
        None => {
            error!(url = %endpoint.url, "Could not parse VNC URL as TCP address");
            let _ = socket.close().await;
            return;
        }
    };

    info!(bot_id, sandbox_id, %tcp_addr, "Opening VNC WebSocket proxy");

    let tcp = match TcpStream::connect(&tcp_addr).await {
        Ok(stream) => stream,
        Err(e) => {
            error!(error = %e, %tcp_addr, "Failed to connect to VNC endpoint");
            let _ = socket.close().await;
            return;
        }
    };

    let vnc_token = endpoint.token;

    let (mut ws_sender, mut ws_receiver) = socket.split();
    let (mut tcp_read, mut tcp_write) = tokio::io::split(tcp);

    // Channel for messages that need to go to the browser.
    let (ws_tx, mut ws_rx) = mpsc::channel::<Message>(128);
    let ws_tx2 = ws_tx.clone();

    // Guests run x11vnc with a driver-known password (BOT_DESKTOP_VNC_PASSWORD,
    // default "allternit") and offer no None-security, so browser viewers
    // cannot complete the RFB handshake themselves. Run the handshake inline
    // here — the interceptor answers the DES challenge with the shared
    // password and only then becomes a transparent pipe.
    if let Some(token) = vnc_token {
        type HsErr = Box<dyn std::error::Error + Send + Sync>;
        let mut auth = crate::vnc_auth::VncAuthInterceptor::new(&token);
        let mut buf = vec![0u8; 16384];
        let handshake = async {
            loop {
                tokio::select! {
                    n = tcp_read.read(&mut buf) => match n {
                        Ok(0) => break,
                        Ok(n) => {
                            let pipe = auth.server_bytes(&buf[..n]).map_err(|e| -> HsErr { e.into() })?;
                            if !pipe.to_server.is_empty() {
                                tcp_write.write_all(&pipe.to_server).await.map_err(|e| -> HsErr { e.into() })?;
                            }
                            if !pipe.to_client.is_empty() {
                                ws_sender.send(Message::Binary(pipe.to_client)).await.map_err(|e| -> HsErr { e.into() })?;
                            }
                            if auth.handshake_done() { break; }
                        }
                        Err(e) => return Err(e.into()),
                    },
                    msg = ws_receiver.next() => match msg {
                        Some(Ok(Message::Binary(data))) => {
                            let pipe = auth.client_bytes(&data).map_err(|e| -> HsErr { e.into() })?;
                            if !pipe.to_server.is_empty() {
                                tcp_write.write_all(&pipe.to_server).await.map_err(|e| -> HsErr { e.into() })?;
                            }
                            if !pipe.to_client.is_empty() {
                                ws_sender.send(Message::Binary(pipe.to_client)).await.map_err(|e| -> HsErr { e.into() })?;
                            }
                            if auth.handshake_done() { break; }
                        }
                        Some(Ok(Message::Close(_))) | None => break,
                        Some(Ok(Message::Ping(data))) => {
                            let _ = ws_sender.send(Message::Pong(data)).await;
                        }
                        _ => {}
                    },
                }
            }
            Ok::<(), HsErr>(())
        };
        if let Err(e) = tokio::time::timeout(std::time::Duration::from_secs(15), handshake).await {
            warn!(bot_id, sandbox_id, error = %e, "VNC auth handshake failed");
            return;
        }
    }

    // Forward channel -> WebSocket sender.
    let forward_to_ws = tokio::spawn(async move {
        while let Some(msg) = ws_rx.recv().await {
            if ws_sender.send(msg).await.is_err() {
                break;
            }
        }
    });

    // Forward WebSocket receiver -> TCP.
    let ws_to_tcp = tokio::spawn(async move {
        while let Some(msg) = ws_receiver.next().await {
            match msg {
                Ok(Message::Binary(data)) => {
                    if tcp_write.write_all(&data).await.is_err() {
                        break;
                    }
                }
                Ok(Message::Close(_)) => break,
                Ok(Message::Ping(data)) => {
                    let _ = ws_tx2.send(Message::Pong(data)).await;
                }
                Ok(Message::Pong(_)) => {}
                Err(e) => {
                    debug!(error = %e, "WebSocket receive error");
                    break;
                }
                _ => {}
            }
        }
    });

    // Forward TCP -> WebSocket channel.
    let tcp_to_ws = tokio::spawn(async move {
        let mut buf = vec![0u8; 16384];
        loop {
            match tcp_read.read(&mut buf).await {
                Ok(0) => break,
                Ok(n) => {
                    if ws_tx.send(Message::Binary(buf[..n].to_vec())).await.is_err() {
                        break;
                    }
                }
                Err(e) => {
                    debug!(error = %e, "VNC TCP read error");
                    break;
                }
            }
        }
    });

    // Wait for any direction to finish, then clean up.
    tokio::select! {
        _ = forward_to_ws => {},
        _ = ws_to_tcp => {},
        _ = tcp_to_ws => {},
    }

    info!(bot_id, sandbox_id, "VNC WebSocket proxy closed");
}

async fn verify_bot_ownership(state: &AppState, user_id: &str, bot_id: &str) -> bool {
    let db = state.db.clone();
    let bot_id = bot_id.to_string();
    let user_id = user_id.to_string();

    let result = tokio::task::spawn_blocking(move || {
        let conn = db.connect()?;
        let mut stmt = conn.prepare("SELECT 1 FROM agents WHERE id = ?1 AND user_id = ?2 LIMIT 1")?;
        let exists: Option<i64> = stmt.query_row(rusqlite::params![bot_id, user_id], |row| {
            row.get(0)
        }).ok();
        Ok::<_, rusqlite::Error>(exists.is_some())
    })
    .await;

    match result {
        Ok(Ok(true)) => true,
        _ => false,
    }
}

/// Parse a TCP host:port from desktop endpoint URLs.
/// Accepts `tcp://host:port`, `ws://host:port`, `host:port`, or `http://host:port`.
pub(crate) fn parse_tcp_addr(url: &str) -> Option<String> {
    let url = url.trim();

    // Strip known schemes.
    let stripped = url
        .strip_prefix("tcp://")
        .or_else(|| url.strip_prefix("ws://"))
        .or_else(|| url.strip_prefix("wss://"))
        .or_else(|| url.strip_prefix("http://"))
        .or_else(|| url.strip_prefix("https://"))
        .unwrap_or(url);

    // Strip any path.
    let host_port = stripped.split('/').next()?;

    // Validate it looks like host:port.
    let parts: Vec<&str> = host_port.split(':').collect();
    if parts.len() != 2 {
        return None;
    }
    let port: u16 = parts[1].parse().ok()?;
    if port == 0 {
        return None;
    }

    Some(host_port.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEST_SECRET: &str = "test-ws-secret-for-unit-tests";

    #[test]
    fn sign_and_verify_valid_token() {
        let token = sign_desktop_token(TEST_SECRET, "bot-1", "sandbox-1", "user-1", 60);
        let claims = verify_desktop_token(TEST_SECRET, &token).unwrap();
        assert_eq!(claims.bot_id, "bot-1");
        assert_eq!(claims.sandbox_id, "sandbox-1");
        assert_eq!(claims.user_id, "user-1");
    }

    #[test]
    fn verify_rejects_expired_token() {
        let token = sign_desktop_token(TEST_SECRET, "bot-1", "sandbox-1", "user-1", 1);
        std::thread::sleep(std::time::Duration::from_secs(2));
        let err = verify_desktop_token(TEST_SECRET, &token).unwrap_err();
        assert!(matches!(err, DesktopTokenError::Expired));
    }

    #[test]
    fn verify_rejects_tampered_payload() {
        let token = sign_desktop_token(TEST_SECRET, "bot-1", "sandbox-1", "user-1", 60);
        let mut parts: Vec<&str> = token.split('.').collect();
        // Corrupt the payload segment.
        parts[1] = "dGFtcGVyZWQ";
        let tampered = parts.join(".");
        let err = verify_desktop_token(TEST_SECRET, &tampered).unwrap_err();
        assert!(matches!(err, DesktopTokenError::Signature));
    }

    #[test]
    fn verify_rejects_wrong_secret() {
        let token = sign_desktop_token(TEST_SECRET, "bot-1", "sandbox-1", "user-1", 60);
        let err = verify_desktop_token("wrong-secret", &token).unwrap_err();
        assert!(matches!(err, DesktopTokenError::Signature));
    }

    #[test]
    fn verify_rejects_malformed_token() {
        let err = verify_desktop_token(TEST_SECRET, "not-a-token").unwrap_err();
        assert!(matches!(err, DesktopTokenError::Format));
    }

    #[test]
    fn parse_tcp_addr_handles_schemes() {
        assert_eq!(parse_tcp_addr("tcp://host:5900"), Some("host:5900".to_string()));
        assert_eq!(parse_tcp_addr("ws://host:5900"), Some("host:5900".to_string()));
        assert_eq!(parse_tcp_addr("host:5900"), Some("host:5900".to_string()));
        assert_eq!(parse_tcp_addr("http://host:5900/path"), Some("host:5900".to_string()));
        assert_eq!(parse_tcp_addr("host"), None);
    }

    #[test]
    fn computer_token_round_trip() {
        let token = sign_computer_token(TEST_SECRET, "computer-1", "sandbox-1", "user-1", 60, "pty", false);
        let claims = verify_computer_token(TEST_SECRET, &token, "computer-1", "pty").unwrap();
        assert_eq!(claims.computer_id.as_deref(), Some("computer-1"));
        assert_eq!(claims.purpose.as_deref(), Some("pty"));
        assert_eq!(claims.sandbox_id, "sandbox-1");
        assert_eq!(claims.user_id, "user-1");
        assert_eq!(claims.bot_id, "");
        // pty tokens are interactive: never read-only.
        assert!(!claims.read_only);
    }

    #[test]
    fn computer_token_read_only_round_trip() {
        let token = sign_computer_token(TEST_SECRET, "computer-1", "sandbox-1", "user-1", 60, "vnc", true);
        let claims = verify_computer_token(TEST_SECRET, &token, "computer-1", "vnc").unwrap();
        assert!(claims.read_only);
        // read_only defaults to false when absent (legacy tokens).
        let token = sign_computer_token(TEST_SECRET, "computer-1", "sandbox-1", "user-1", 60, "vnc", false);
        let claims = verify_computer_token(TEST_SECRET, &token, "computer-1", "vnc").unwrap();
        assert!(!claims.read_only);
    }

    #[test]
    fn computer_token_rejects_wrong_computer_and_purpose() {
        let token = sign_computer_token(TEST_SECRET, "computer-1", "sandbox-1", "user-1", 60, "pty", false);
        let err = verify_computer_token(TEST_SECRET, &token, "computer-2", "pty").unwrap_err();
        assert!(matches!(err, DesktopTokenError::ComputerMismatch));
        let err = verify_computer_token(TEST_SECRET, &token, "computer-1", "events").unwrap_err();
        assert!(matches!(err, DesktopTokenError::PurposeMismatch));
    }

    #[test]
    fn computer_token_rejects_expired() {
        let token = sign_computer_token(TEST_SECRET, "computer-1", "sandbox-1", "user-1", 1, "pty", false);
        std::thread::sleep(std::time::Duration::from_secs(2));
        let err = verify_computer_token(TEST_SECRET, &token, "computer-1", "pty").unwrap_err();
        assert!(matches!(err, DesktopTokenError::Expired));
    }

    #[test]
    fn bot_tokens_remain_valid_and_are_not_computer_tokens() {
        let bot_token = sign_desktop_token(TEST_SECRET, "bot-1", "sandbox-1", "user-1", 60);
        // Existing bot validation is unchanged.
        let claims = verify_desktop_token(TEST_SECRET, &bot_token).unwrap();
        assert_eq!(claims.bot_id, "bot-1");
        assert!(claims.computer_id.is_none());
        assert!(claims.purpose.is_none());
        // A bot token must not be usable as a computer token.
        let err = verify_computer_token(TEST_SECRET, &bot_token, "bot-1", "pty").unwrap_err();
        assert!(matches!(err, DesktopTokenError::ComputerMismatch));
        // And a computer token must not validate as a bot token claim shape
        // with a bot id (it carries an empty bot_id).
        let computer_token = sign_computer_token(TEST_SECRET, "computer-1", "sandbox-1", "user-1", 60, "pty", false);
        let claims = verify_desktop_token(TEST_SECRET, &computer_token).unwrap();
        assert_eq!(claims.bot_id, "");
    }

    #[test]
    fn legacy_token_without_read_only_still_validates() {
        // A computer token minted before the read_only field existed (payload
        // without the key) must still verify, defaulting to read_only=false.
        let header = b64_encode(br#"{"alg":"HS256","typ":"DT"}"#);
        let payload = b64_encode(
            br#"{"bot_id":"","computer_id":"computer-1","purpose":"vnc","sandbox_id":"s","user_id":"u","exp":9999999999}"#,
        );
        let signing_input = format!("{}.{}", header, payload);
        let signature = hmac_sign(TEST_SECRET, &signing_input);
        let legacy = format!("{}.{}", signing_input, signature);
        let claims = verify_computer_token(TEST_SECRET, &legacy, "computer-1", "vnc").unwrap();
        assert!(!claims.read_only);
    }

    #[test]
    fn legacy_token_without_new_claims_still_validates() {
        // A token minted before the computer_id/purpose fields existed
        // (payload without those keys) must still verify.
        let header = b64_encode(br#"{"alg":"HS256","typ":"DT"}"#);
        let payload = b64_encode(br#"{"bot_id":"bot-9","sandbox_id":"s","user_id":"u","exp":9999999999}"#);
        let signing_input = format!("{}.{}", header, payload);
        let signature = hmac_sign(TEST_SECRET, &signing_input);
        let legacy = format!("{}.{}", signing_input, signature);
        let claims = verify_desktop_token(TEST_SECRET, &legacy).unwrap();
        assert_eq!(claims.bot_id, "bot-9");
        assert!(claims.computer_id.is_none());
        assert!(claims.purpose.is_none());
    }
}
