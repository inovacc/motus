//! The local HTTP listener: `127.0.0.1:<port>/mcp`, bearer token required, then rmcp's
//! Streamable HTTP service. rmcp itself rejects a `Host` that is not loopback (DNS rebinding)
//! and, with origin validation enforced, any request carrying a browser `Origin`.

use std::convert::Infallible;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use bytes::Bytes;
use http::{Request, Response, StatusCode};
use http_body_util::{BodyExt, Full, combinators::BoxBody};
use hyper::body::Incoming;
use hyper::service::service_fn;
use hyper_util::rt::{TokioExecutor, TokioIo, TokioTimer};
use hyper_util::server::conn::auto::Builder;
use rmcp::transport::streamable_http_server::session::local::LocalSessionManager;
use rmcp::transport::streamable_http_server::{StreamableHttpServerConfig, StreamableHttpService};
use tokio::net::TcpListener;
use tokio::sync::{Notify, Semaphore, watch};
use tokio::task::JoinSet;

use crate::config::Token;
use crate::desktop::new_id;
use crate::limit::Limits;
use crate::mcp::MotusMcp;
use crate::tools::Tools;

/// The largest request body accepted (1 MiB): tool arguments are small.
const MAX_BODY: usize = 1024 * 1024;

/// Connections served at once (after their first byte); one past that is closed at once.
const MAX_CONNECTIONS: usize = 32;

/// Connections still waiting for their first byte. When more arrive, the oldest waiting one
/// is dropped, so silent sockets cannot keep a new client waiting for the first-byte timeout
/// (seen 2026-11-06: 40 silent sockets delayed the client 4977 ms before this cap).
const MAX_PENDING: u64 = 16;

/// How long a connection may take to send a request's headers.
const HEADER_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(5);

/// Binds the port; fails at once when another process holds it, rather than moving to a port
/// no client knows.
pub async fn bind(port: u16) -> std::io::Result<TcpListener> {
    TcpListener::bind(("127.0.0.1", port)).await
}

/// Serves until `shutdown` turns true, then stops accepting and ends open connections. Every
/// MCP session is a `Local` caller named `http:` and 8 hex digits, and goes through the same
/// `tools` as every other caller, so the rate limits are shared with them.
pub async fn serve(
    listener: TcpListener,
    tools: Arc<Tools>,
    token: Token,
    mut shutdown: watch::Receiver<bool>,
) {
    let config = StreamableHttpServerConfig::default()
        .with_legacy_session_mode(false)
        .with_json_response(true)
        .with_sse_keep_alive(None)
        .with_max_request_body_bytes(MAX_BODY)
        .enforce_origin_validation();
    let mcp = Arc::new(StreamableHttpService::new(
        move || {
            Ok(MotusMcp::new(
                Arc::clone(&tools),
                format!("http:{}", &new_id()[..8]),
            ))
        },
        Arc::new(LocalSessionManager::default()),
        config,
    ));
    let token = Arc::new(token);
    let limits = Arc::new(Mutex::new(Limits::new(win32::tick_ms())));
    let mut connections = JoinSet::new();
    let served = Arc::new(Semaphore::new(MAX_CONNECTIONS));
    // Accept counter: a connection still silent when MAX_PENDING newer ones have been accepted
    // is the oldest waiting one and is dropped.
    let accepted = Arc::new(AtomicU64::new(0));
    let newer = Arc::new(Notify::new());
    loop {
        tokio::select! {
            changed = shutdown.changed() => {
                if changed.is_err() || *shutdown.borrow() {
                    break;
                }
            }
            incoming = listener.accept() => {
                let (stream, _peer) = match incoming {
                    Ok(pair) => pair,
                    Err(e) => {
                        tracing::warn!(error = %e, "accept failed; still listening");
                        continue;
                    }
                };
                let mcp = Arc::clone(&mcp);
                let token = Arc::clone(&token);
                let limits = Arc::clone(&limits);
                let served = Arc::clone(&served);
                let accepted = Arc::clone(&accepted);
                let newer = Arc::clone(&newer);
                let me = accepted.fetch_add(1, Ordering::SeqCst) + 1;
                newer.notify_waiters();
                connections.spawn(async move {
                    // A connection that sends nothing is dropped after HEADER_TIMEOUT, or sooner
                    // once it is the oldest of MAX_PENDING waiting ones. hyper's auto builder
                    // waits for the first bytes (to tell HTTP/1 from HTTP/2) before its own
                    // header timeout starts, so this wait is bounded here; seen 2026-11-06:
                    // 40 silent sockets otherwise held every slot indefinitely.
                    if !first_byte(&stream, me, &accepted, &newer).await {
                        return;
                    }
                    let Ok(_permit) = served.try_acquire_owned() else {
                        tracing::warn!("connection refused: {MAX_CONNECTIONS} already served");
                        return;
                    };
                    let service = service_fn(move |req| {
                        handle(Arc::clone(&mcp), Arc::clone(&token), Arc::clone(&limits), req)
                    });
                    let mut builder = Builder::new(TokioExecutor::new());
                    // A connection that never finishes its headers is dropped, so silent sockets
                    // cannot hold every connection slot.
                    builder
                        .http1()
                        .timer(TokioTimer::new())
                        .header_read_timeout(HEADER_TIMEOUT);
                    if let Err(e) = builder
                        .serve_connection(TokioIo::new(stream), service)
                        .await
                    {
                        tracing::debug!(error = %e, "connection ended with an error");
                    }
                });
            }
            Some(_) = connections.join_next(), if !connections.is_empty() => {}
        }
    }
    connections.shutdown().await;
}

async fn handle(
    mcp: Arc<StreamableHttpService<MotusMcp, LocalSessionManager>>,
    token: Arc<Token>,
    limits: Arc<Mutex<Limits>>,
    req: Request<Incoming>,
) -> Result<Response<BoxBody<Bytes, Infallible>>, Infallible> {
    if req.uri().path() != "/mcp" {
        return Ok(plain(StatusCode::NOT_FOUND, "not found"));
    }
    // The token is checked first (a constant-time compare against the value in memory) so the
    // request draws from its own bucket: requests without it can never use up the client's.
    let authorized = req
        .headers()
        .get(http::header::AUTHORIZATION)
        .is_some_and(|v| token.matches_header(v.as_bytes()));
    let allowed = limits
        .lock()
        .map(|mut l| l.allow(authorized, win32::tick_ms()))
        .unwrap_or(false);
    if !allowed {
        let response = plain(
            StatusCode::TOO_MANY_REQUESTS,
            "too many requests; slow down",
        );
        return Ok(if authorized {
            response
        } else {
            closing(response)
        });
    }
    if !authorized {
        tracing::warn!("request without a valid bearer token refused");
        return Ok(closing(plain(
            StatusCode::UNAUTHORIZED,
            "missing or wrong bearer token",
        )));
    }
    Ok(mcp.handle(req).await)
}

/// Waits for the connection's first byte: `false` when it closes, stays silent for
/// HEADER_TIMEOUT, or becomes the oldest of more than MAX_PENDING silent connections.
async fn first_byte(
    stream: &tokio::net::TcpStream,
    me: u64,
    accepted: &AtomicU64,
    newer: &Notify,
) -> bool {
    let deadline = tokio::time::sleep(HEADER_TIMEOUT);
    tokio::pin!(deadline);
    let mut first = [0u8; 1];
    loop {
        let notified = newer.notified();
        tokio::pin!(notified);
        notified.as_mut().enable();
        if accepted.load(Ordering::SeqCst).saturating_sub(me) >= MAX_PENDING {
            return false;
        }
        tokio::select! {
            peeked = stream.peek(&mut first) => return matches!(peeked, Ok(n) if n > 0),
            () = &mut deadline => return false,
            () = &mut notified => {}
        }
    }
}

/// Ends the connection after this response: a client without the token does not get to keep a
/// connection slot open.
fn closing(
    mut response: Response<BoxBody<Bytes, Infallible>>,
) -> Response<BoxBody<Bytes, Infallible>> {
    response.headers_mut().insert(
        http::header::CONNECTION,
        http::HeaderValue::from_static("close"),
    );
    response
}

fn plain(status: StatusCode, text: &'static str) -> Response<BoxBody<Bytes, Infallible>> {
    let mut response = Response::new(Full::new(Bytes::from_static(text.as_bytes())).boxed());
    *response.status_mut() = status;
    response
}
