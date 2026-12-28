//! `GET /ws/computers/:id/stream`: this Mac's screen as H.264, and input back.
//! Contract: docs/contracts/CONTRACT-computer-stream-2026-12-27.md.
//!
//! The video comes from phone-remote on loopback, which only ever shows the
//! machine this process runs on. So a computer is served here only when it is
//! provably that machine ([`shows_this_screen`]); every other computer keeps
//! RFB at `/vnc`. Unlike `/vnc`, no Mac sign-in stands behind this route.

use std::sync::{Arc, OnceLock};
use std::time::Duration;

use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Extension, Path, Query, State};
use axum::http::StatusCode;
use axum::response::Response;
use futures::stream::{SplitSink, SplitStream};
use futures::{SinkExt, StreamExt};
use serde_json::{json, Value};
use tokio::net::TcpStream;
use tokio::time::timeout;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::{header::AUTHORIZATION, HeaderValue};
use tokio_tungstenite::tungstenite::protocol::WebSocketConfig;
use tokio_tungstenite::tungstenite::Message as SenderMessage;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream};
use tracing::{info, warn, Instrument};

use super::{register_viewer, validate_vnc_ws_request, ComputerWsQuery, LeaseGuard, VIEWER_SCREEN};
use crate::auth::AuthUser;
use crate::bot_desktop_stream::DesktopTokenClaims;
use crate::computer_routes::{error_response, ComputerResponse};
use crate::mesh_bridge::ScreenAddress;
use crate::AppState;

const KEY_ENV: &str = "ALLTERNIT_SCREEN_STREAM_KEY";
const SENDER_WS: &str = "ws://127.0.0.1:8477/stream";
/// The same path without an upgrade answers `{"available":bool}` and starts nothing.
const SENDER_CHECK: &str = "http://127.0.0.1:8477/stream";
const CHECK_WAIT: Duration = Duration::from_millis(300);
const DIAL_WAIT: Duration = Duration::from_secs(3);
/// One message that can't be written for this long means the other side is gone.
const STALL: Duration = Duration::from_secs(20);
const CLOSE_WAIT: Duration = Duration::from_secs(2);
const CLIENT_MESSAGE_MAX: usize = 4 * 1024;
const VIDEO_MESSAGE_MAX: usize = 16 * 1024 * 1024;

type Sender = WebSocketStream<MaybeTlsStream<TcpStream>>;

static KEY: OnceLock<Option<String>> = OnceLock::new();

/// Move the key out of the environment, so the terminals and agents this
/// process starts don't inherit it: with it they could drive the Mac past the
/// control lease. Called once by `main`, before any other thread exists:
/// changing the environment is not safe while another thread reads it.
pub fn take_key_from_env() {
    let _ = KEY.set(std::env::var(KEY_ENV).ok().filter(|k| !k.trim().is_empty()));
    std::env::remove_var(KEY_ENV);
}

fn key() -> Option<&'static str> {
    KEY.get()?.as_deref()
}

/// True only when `computer` is the Mac this process runs on: a macOS build,
/// a this-device row, and the row Desktop registered with this very process.
fn shows_this_screen(computer: &ComputerResponse) -> bool {
    is_this_mac(computer, crate::computer_routes::registered_this_device().as_deref(), cfg!(target_os = "macos"))
}

fn is_this_mac(computer: &ComputerResponse, registered: Option<&str>, on_macos: bool) -> bool {
    on_macos
        && crate::computer_routes::is_this_device(computer)
        && computer.os.as_deref() == Some("macos")
        && registered == Some(computer.id.as_str())
}

/// What view status says about `ws.stream` for this computer.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct Availability {
    pub stream: bool,
    /// Why not, when the person at the Mac can change it.
    pub off: Option<&'static str>,
    /// Where the same path answers on the person's mesh. Only with `stream`.
    pub direct: Option<ScreenAddress>,
}

/// For services on this machine. No proxy and no redirects: the secrets sent
/// with it must not leave.
pub(crate) fn loopback_client() -> Option<&'static reqwest::Client> {
    static CLIENT: OnceLock<Option<reqwest::Client>> = OnceLock::new();
    CLIENT
        .get_or_init(|| {
            reqwest::Client::builder().no_proxy().redirect(reqwest::redirect::Policy::none()).build().ok()
        })
        .as_ref()
}

pub(crate) async fn available(computer: &ComputerResponse) -> Availability {
    let no = Availability::default();
    if !shows_this_screen(computer) {
        return no;
    }
    let Some(key) = key() else { return no };
    let Some(client) = loopback_client() else { return no };
    let answer = client.get(SENDER_CHECK).bearer_auth(key).timeout(CHECK_WAIT).send().await;
    let Ok(answer) = answer else { return no };
    if answer.status().as_u16() != 200 {
        return no;
    }
    // The time limit covers the body too.
    let Ok(body) = answer.json::<Value>().await else { return no };
    let stream = body["available"] == true;
    let direct = if stream && super::direct::bound() { crate::mesh_bridge::screen_address().await } else { None };
    Availability {
        stream,
        direct,
        off: match body["reason"].as_str() {
            Some("turned_off") => Some("turned_off"),
            Some("permission_needed") => Some("permission_needed"),
            _ => None,
        },
    }
}

/// `/vnc`'s checks, minus embed tokens.
pub(super) async fn validate(
    state: &Arc<AppState>,
    user: Option<&AuthUser>,
    id: &str,
    token: &str,
) -> Result<(ComputerResponse, bool, DesktopTokenClaims), Response> {
    let valid = validate_vnc_ws_request(state, user, id, token).await?;
    if valid.2.purpose.as_deref() != Some("vnc") {
        warn!(computer_id = id, "token purpose does not allow the screen stream");
        return Err(error_response(StatusCode::FORBIDDEN, "invalid token"));
    }
    Ok(valid)
}

pub(super) async fn handler(
    ws: WebSocketUpgrade,
    State(state): State<Arc<AppState>>,
    user: Option<Extension<AuthUser>>,
    Path(id): Path<String>,
    Query(query): Query<ComputerWsQuery>,
) -> Response {
    let (computer, read_only, claims) = match validate(&state, user.as_ref().map(|e| &e.0), &id, &query.token).await {
        Ok(valid) => valid,
        Err(response) => return response,
    };
    let span = tracing::info_span!("screen_stream", attempt = claims.viewer.as_ref().map(|v| v.id.as_str()).unwrap_or("legacy"));
    ws.max_message_size(CLIENT_MESSAGE_MAX)
        .max_frame_size(CLIENT_MESSAGE_MAX)
        .on_upgrade(move |socket| serve(socket, state, computer, read_only, claims).instrument(span))
}

async fn serve(socket: WebSocket, state: Arc<AppState>, computer: ComputerResponse, read_only: bool, claims: DesktopTokenClaims) {
    let (mut client_tx, mut client_rx) = socket.split();
    if !shows_this_screen(&computer) {
        return finish(client_tx, client_rx, Some("sender_unavailable")).await;
    }
    // Only a socket with a guard may send input.
    let guard = if read_only {
        None
    } else {
        let expected = claims.viewer.and_then(|v| v.lease);
        let Some(guard) = LeaseGuard::open(&state, &computer.id, &claims.user_id, expected).await else {
            return finish(client_tx, client_rx, Some("control_changed")).await;
        };
        Some(guard)
    };
    let Some(sender) = dial(guard.is_some()).await else {
        return finish(client_tx, client_rx, Some("sender_unavailable")).await;
    };
    // Listed in `GET /computers/{id}/session` while the socket is open.
    let _viewer = register_viewer(&computer.id, VIEWER_SCREEN, Some(&claims.user_id), read_only);
    info!(computer_id = %computer.id, read_only, "Screen stream opened");
    let (mut sender_tx, mut sender_rx) = sender.split();

    // Nothing is queued here: the next picture is read only once the client
    // took the last one. phone-remote does the dropping, from the client's
    // `got` messages: the relay hops after this one queue without a limit.
    let to_client = async {
        while let Some(Ok(message)) = sender_rx.next().await {
            let message = match message {
                SenderMessage::Binary(data) => Message::Binary(data),
                SenderMessage::Text(text) => Message::Text(text),
                SenderMessage::Close(_) => break,
                _ => continue,
            };
            if !matches!(timeout(STALL, client_tx.send(message)).await, Ok(Ok(()))) {
                break;
            }
        }
        None::<&'static str>
    };
    let to_sender = async {
        let mut recheck = tokio::time::interval(Duration::from_secs(1));
        recheck.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tokio::select! {
                message = client_rx.next() => {
                    let text = match message {
                        Some(Ok(Message::Text(text))) => text,
                        Some(Ok(Message::Close(_))) | Some(Err(_)) | None => return None::<&'static str>,
                        Some(Ok(_)) => continue,
                    };
                    let Some(message) = client_message(&text, guard.is_some()) else { continue };
                    if !still_controls(&guard).await {
                        return Some("control_changed");
                    }
                    if !matches!(timeout(STALL, sender_tx.send(SenderMessage::Text(message))).await, Ok(Ok(()))) {
                        return None;
                    }
                }
                _ = recheck.tick() => {
                    // Another account signed in to Desktop on this Mac.
                    if !shows_this_screen(&computer) {
                        return Some("computer_gone");
                    }
                    if !still_controls(&guard).await {
                        return Some("control_changed");
                    }
                }
            }
        }
    };
    let reason = tokio::select! {
        reason = to_client => reason,
        reason = to_sender => reason,
    };

    // phone-remote first: it releases held keys and buttons when this closes.
    let _ = timeout(CLOSE_WAIT, sender_tx.close()).await;
    drop(sender_tx);
    drop(sender_rx);
    finish(client_tx, client_rx, reason).await;
    info!(computer_id = %computer.id, reason = reason.unwrap_or("closed"), "Screen stream closed");
}

/// A watcher has nothing to lose; a failed lookup counts as lost control.
async fn still_controls(guard: &Option<Arc<LeaseGuard>>) -> bool {
    match guard {
        Some(guard) => guard.valid().await,
        None => true,
    }
}

async fn dial(may_control: bool) -> Option<Sender> {
    let key = key()?;
    let mut request = SENDER_WS.into_client_request().ok()?;
    let mut bearer = HeaderValue::from_str(&format!("Bearer {key}")).ok()?;
    bearer.set_sensitive(true);
    request.headers_mut().insert(AUTHORIZATION, bearer);
    request
        .headers_mut()
        .insert("x-allternit-control", HeaderValue::from_static(if may_control { "1" } else { "0" }));
    let mut config = WebSocketConfig::default();
    config.max_message_size = Some(VIDEO_MESSAGE_MAX);
    config.max_frame_size = Some(VIDEO_MESSAGE_MAX);
    match timeout(DIAL_WAIT, tokio_tungstenite::connect_async_with_config(request, Some(config), true)).await {
        Ok(Ok((socket, _))) => Some(socket),
        Ok(Err(e)) => {
            warn!(error = %e, "Mac screen sender unavailable");
            None
        }
        Err(_) => {
            warn!("Mac screen sender timed out");
            None
        }
    }
}

/// Say why (when it is deliberate) and close. What the client still sends is
/// read and dropped until it closes too: closing over unread input resets the
/// connection, and the reason would be lost.
async fn finish(mut client_tx: SplitSink<WebSocket, Message>, mut client_rx: SplitStream<WebSocket>, reason: Option<&str>) {
    let _ = timeout(CLOSE_WAIT, async {
        if let Some(reason) = reason {
            let bye = json!({ "type": "bye", "reason": reason }).to_string();
            if client_tx.send(Message::Text(bye)).await.is_err() {
                return;
            }
        }
        if client_tx.close().await.is_err() {
            return;
        }
        while let Some(Ok(_)) = client_rx.next().await {}
    })
    .await;
}

/// The message to pass on, or `None` to drop it. It is rebuilt from the fields
/// the contract names, so phone-remote parses exactly what was checked here.
fn client_message(text: &str, may_control: bool) -> Option<String> {
    let message: Value = serde_json::from_str(text).ok()?;
    let kind = message.get("type")?.as_str()?;
    if !may_control && !matches!(kind, "got" | "keyframe" | "quality") {
        return None;
    }
    let number = |field: &str| message.get(field).and_then(Value::as_f64);
    let whole = |field: &str| message.get(field).and_then(Value::as_u64);
    let down = || message.get("down").and_then(Value::as_bool);
    let checked = match kind {
        "got" => json!({ "type": "got", "frame": whole("frame")? }),
        "keyframe" => json!({ "type": "keyframe" }),
        "quality" => json!({ "type": "quality", "maxKbps": whole("maxKbps")? }),
        "move" => json!({ "type": "move", "seq": whole("seq")?, "x": number("x")?, "y": number("y")? }),
        "button" => {
            let button = message.get("button")?.as_str().filter(|b| matches!(*b, "left" | "right"))?;
            json!({ "type": "button", "seq": whole("seq")?, "button": button, "down": down()?, "x": number("x")?, "y": number("y")? })
        }
        "scroll" => json!({
            "type": "scroll", "seq": whole("seq")?,
            "dx": number("dx")?, "dy": number("dy")?, "x": number("x")?, "y": number("y")?,
        }),
        "key" => json!({ "type": "key", "seq": whole("seq")?, "keysym": whole("keysym")?, "down": down()? }),
        _ => return None,
    };
    Some(checked.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::computer_routes::{ComputerKind, ComputerStatus, SSH_PROVIDER, THIS_DEVICE_PROVIDER};
    use crate::mesh_bridge::FABRIC_PROVIDER;

    #[test]
    fn a_watchers_input_never_passes() {
        for input in [
            r#"{"type":"move","seq":1,"x":1,"y":1}"#,
            r#"{"type":"button","seq":1,"button":"left","down":true,"x":1,"y":1}"#,
            r#"{"type":"scroll","seq":1,"dx":0,"dy":1,"x":1,"y":1}"#,
            r#"{"type":"key","seq":1,"keysym":97,"down":true}"#,
        ] {
            assert!(client_message(input, true).is_some(), "{input}");
            assert_eq!(client_message(input, false), None, "{input}");
        }
        // Two types in one object: only the one that was checked is passed on.
        let smuggled = r#"{"type":"key","seq":1,"keysym":97,"down":true,"type":"keyframe"}"#;
        assert_eq!(client_message(smuggled, false).as_deref(), Some(r#"{"type":"keyframe"}"#));
        assert!(client_message(r#"{"type":"quality","maxKbps":6000}"#, false).is_some());
        // Not in the contract: dropped for everyone.
        assert_eq!(client_message(r#"{"type":"view","imgW":1}"#, true), None);
    }

    fn computer(kind: ComputerKind, provider: &str, os: &str) -> ComputerResponse {
        ComputerResponse {
            id: "cmp-1".into(),
            kind,
            provider: provider.into(),
            status: ComputerStatus::Running,
            owner_type: "user".into(),
            owner_id: "user-1".into(),
            bot_id: None,
            session_id: None,
            name: "Mac".into(),
            os: Some(os.into()),
            cpu_cores: None,
            memory_mb: None,
            disk_mb: None,
            region: None,
            host: Some("100.64.0.2".into()),
            native_id: Some("desktop-1".into()),
            template_id: None,
            billing_source: "free".into(),
            created_at: "2026-12-27T00:00:00Z".into(),
            updated_at: "2026-12-27T00:00:00Z".into(),
            idle_timeout_secs: None,
            last_activity_at: None,
            group_id: None,
            role: "user".into(),
        }
    }

    #[test]
    fn only_the_mac_this_process_runs_on_is_shown() {
        let here = computer(ComputerKind::Local, THIS_DEVICE_PROVIDER, "macos");
        assert!(is_this_mac(&here, Some("cmp-1"), true));

        assert!(!is_this_mac(&here, None, true), "Desktop has not registered it with this process");
        assert!(!is_this_mac(&here, Some("cmp-2"), true), "a leftover row of another machine or account");
        assert!(!is_this_mac(&here, Some("cmp-1"), false), "not a macOS host");
        for other in [
            computer(ComputerKind::Local, FABRIC_PROVIDER, "macos"),
            computer(ComputerKind::CloudDesktop, "incus", "macos"),
            computer(ComputerKind::CloudDesktop, THIS_DEVICE_PROVIDER, "macos"),
            computer(ComputerKind::ByoVps, SSH_PROVIDER, "macos"),
            computer(ComputerKind::Local, THIS_DEVICE_PROVIDER, "windows"),
            computer(ComputerKind::Local, THIS_DEVICE_PROVIDER, "linux"),
        ] {
            assert!(!is_this_mac(&other, Some("cmp-1"), true), "{} {:?}", other.provider, other.os);
        }
    }
}
