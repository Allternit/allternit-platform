//! A second listener that serves the screen stream and nothing else, so
//! Desktop can put it on the person's own mesh without exposing this API.
//! Contract: docs/contracts/CONTRACT-computer-stream-2026-12-27.md, section 9.
//!
//! Mesh connections arrive here from loopback (`mesh-node --forward`), so the
//! peer address says nothing about who is calling. No auth middleware and no
//! connect info on purpose: the computer token `stream::handler` checks is the
//! whole credential.

use std::io;
use std::net::SocketAddr;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::Duration;

use axum::routing::get;
use axum::Router;
use hyper::server::conn::http1;
use hyper_util::rt::TokioIo;
use hyper_util::service::TowerToHyperService;
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{broadcast, OwnedSemaphorePermit, Semaphore};
use tokio::time::{sleep, timeout};
use tracing::{info, warn};

use crate::AppState;

const ADDR_ENV: &str = "ALLTERNIT_SCREEN_DIRECT_ADDR";
const CONNECTIONS_MAX: usize = 8;
/// From accept to an open WebSocket. It covers the headers, an unread
/// response and an idle keep-alive connection; an upgraded one is past it.
const OPEN_WAIT: Duration = Duration::from_secs(10);

static BOUND: AtomicBool = AtomicBool::new(false);

/// True while the listener is up. View status offers `ws.direct` only then.
pub(crate) fn bound() -> bool {
    BOUND.load(Ordering::Relaxed)
}

/// Start the listener if Desktop asked for one. Any failure leaves the rest of
/// the API running without it.
pub async fn start(state: Arc<AppState>, mut shutdown: broadcast::Receiver<()>) {
    let Ok(value) = std::env::var(ADDR_ENV) else { return };
    let Some(addr) = loopback_addr(&value) else {
        warn!("{ADDR_ENV} is not a loopback address and port; no direct screen connections");
        return;
    };
    // `desktop_ws_secret` falls back to a guessable secret in local dev. That
    // must not guard something other devices can reach.
    if std::env::var("ALLTERNIT_DESKTOP_WS_SECRET").map_or(true, |s| s.is_empty()) {
        warn!("ALLTERNIT_DESKTOP_WS_SECRET is not set; no direct screen connections");
        return;
    }
    let listener = match TcpListener::bind(addr).await {
        Ok(listener) => listener,
        Err(e) => {
            warn!(error = %e, %addr, "Could not bind the direct screen listener; screens use the relay");
            return;
        }
    };
    BOUND.store(true, Ordering::Relaxed);
    info!(%addr, "Direct screen listener ready");
    tokio::spawn(async move {
        tokio::select! {
            _ = shutdown.recv() => {}
            _ = serve(listener, router(state)) => {}
        }
        BOUND.store(false, Ordering::Relaxed);
    });
}

fn loopback_addr(value: &str) -> Option<SocketAddr> {
    value.trim().parse::<SocketAddr>().ok().filter(|addr| addr.ip().is_loopback())
}

fn router(state: Arc<AppState>) -> Router {
    Router::new()
        .route("/ws/computers/:id/stream", get(super::stream::handler))
        .with_state(state)
}

/// `axum::serve` has no connection limit and no time limit for the headers.
async fn serve(listener: TcpListener, app: Router) {
    let slots = Arc::new(Semaphore::new(CONNECTIONS_MAX));
    loop {
        let stream = match listener.accept().await {
            Ok((stream, _)) => stream,
            Err(e) => {
                warn!(error = %e, "Direct screen listener could not accept a connection");
                sleep(Duration::from_secs(1)).await;
                continue;
            }
        };
        // Full: closing now lets the client go to the relay without a wait.
        let Ok(slot) = slots.clone().try_acquire_owned() else {
            warn!("Too many direct screen connections; closed a new one");
            continue;
        };
        let _ = stream.set_nodelay(true);
        let connection = http1::Builder::new()
            .serve_connection(TokioIo::new(Counted { stream, _slot: slot }), TowerToHyperService::new(app.clone()))
            .with_upgrades();
        // Ends at the upgrade; the WebSocket then lives in its own task.
        tokio::spawn(async move {
            let _ = timeout(OPEN_WAIT, connection).await;
        });
    }
}

/// A connection that holds its slot. An upgrade moves the socket itself from
/// hyper to the WebSocket, so the slot moves along and is free when it closes.
struct Counted {
    stream: TcpStream,
    _slot: OwnedSemaphorePermit,
}

impl AsyncRead for Counted {
    fn poll_read(mut self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &mut ReadBuf<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_read(cx, buf)
    }
}

impl AsyncWrite for Counted {
    fn poll_write(mut self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &[u8]) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.stream).poll_write(cx, buf)
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_shutdown(cx)
    }

    fn poll_write_vectored(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        bufs: &[io::IoSlice<'_>],
    ) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.stream).poll_write_vectored(cx, bufs)
    }

    fn is_write_vectored(&self) -> bool {
        self.stream.is_write_vectored()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bot_desktop_stream::sign_computer_token;
    use crate::computer_ws::tests::{handler_test_secret, state_with_computer, StubDriver, TEST_SECRET};
    use axum::extract::ws::WebSocketUpgrade;
    use futures::StreamExt;
    use tokio::io::AsyncReadExt;
    use tokio_tungstenite::connect_async;
    use tokio_tungstenite::tungstenite::Error;

    async fn listen(app: Router) -> SocketAddr {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(serve(listener, app));
        addr
    }

    #[test]
    fn only_loopback_is_bound() {
        assert!(loopback_addr("127.0.0.1:18478").is_some());
        for refused in ["0.0.0.0:18478", "[::]:18478", "100.64.0.2:18478", "192.168.1.5:18478", "127.0.0.1", ""] {
            assert_eq!(loopback_addr(refused), None, "{refused}");
        }
    }

    #[tokio::test]
    async fn serves_only_the_stream_and_only_with_its_token() {
        handler_test_secret();
        let addr = listen(router(state_with_computer(Some(Arc::new(StubDriver(None)))).await)).await;
        // What opening `path` from loopback, with no session, answers.
        let refusal = |path: String| async move {
            match connect_async(format!("ws://{addr}{path}")).await {
                Err(Error::Http(response)) => response.status().as_u16(),
                other => panic!("{path} was not refused over HTTP: {other:?}"),
            }
        };
        let token = |computer: &str, purpose: &str| {
            sign_computer_token(TEST_SECRET, computer, "sandbox-1", "user-1", 60, purpose, true)
        };
        let good = token("computer-1", "vnc");

        for path in ["/api/v1/computers", "/health", "/ws/computers/computer-1/vnc", "/ws/computers/computer-1/pty"] {
            assert_eq!(refusal(format!("{path}?token={good}")).await, 404, "{path}");
        }
        let stream = "/ws/computers/computer-1/stream";
        for bad in ["junk".to_string(), token("computer-1", "embed"), token("computer-2", "vnc")] {
            assert_eq!(refusal(format!("{stream}?token={bad}")).await, 403);
        }
        assert_eq!(refusal(stream.to_string()).await, 400, "no token at all");

        // The token alone opens it. This computer is not the host's screen.
        let (mut socket, _) = connect_async(format!("ws://{addr}{stream}?token={good}")).await.unwrap();
        let first = socket.next().await.unwrap().unwrap().into_text().unwrap();
        assert!(first.contains("sender_unavailable"), "{first}");
    }

    #[tokio::test]
    async fn an_open_websocket_keeps_its_slot_and_a_silent_connection_does_not() {
        let app = Router::new().route(
            "/",
            get(|ws: WebSocketUpgrade| async move {
                ws.on_upgrade(|mut socket| async move { while let Some(Ok(_)) = socket.recv().await {} })
            }),
        );
        let addr = listen(app).await;
        let url = format!("ws://{addr}/");
        let mut silent = TcpStream::connect(addr).await.unwrap();
        let mut open = Vec::new();
        for _ in 1..CONNECTIONS_MAX {
            open.push(connect_async(url.as_str()).await.unwrap());
        }
        assert!(connect_async(url.as_str()).await.is_err(), "all slots are taken");

        tokio::time::pause();
        tokio::time::advance(OPEN_WAIT + Duration::from_secs(1)).await;
        tokio::time::resume();
        assert_eq!(silent.read(&mut [0; 1]).await.unwrap(), 0, "closed: it never sent its headers");

        open.push(connect_async(url.as_str()).await.unwrap());
        assert!(connect_async(url.as_str()).await.is_err(), "the open ones still count after the upgrade");
    }
}
