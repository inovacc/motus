//! Comment-only, paired phone inbox on the local network. It has no MCP or desktop controls.

use std::collections::VecDeque;
use std::net::{IpAddr, Ipv4Addr, UdpSocket};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use bytes::Bytes;
use http::{Method, Request, Response, StatusCode};
use http_body_util::{BodyExt, Full, Limited};
use hyper::body::Incoming;
use hyper::service::service_fn;
use hyper_util::rt::{TokioExecutor, TokioIo};
use hyper_util::server::conn::auto::Builder;
use serde::Deserialize;
use tokio::net::TcpListener;
use tokio::sync::{Semaphore, watch};
use tokio::task::JoinSet;

use crate::engine::ServerState;
use crate::operator_inbox::CommentTarget;

const PORT: u16 = 47322;
const MAX_BODY: usize = 16 * 1024;
const PAIR_WINDOW: Duration = Duration::from_secs(600);
const MAX_PAIR_ATTEMPTS: usize = 5;
const COMMENT_WINDOW: Duration = Duration::from_secs(60);
const MAX_COMMENTS_PER_WINDOW: usize = 10;

#[derive(Clone)]
struct MobileAuth(Arc<Mutex<AuthState>>);

struct AuthState {
    pairing_code: String,
    session_token: Option<String>,
    attempts: VecDeque<Instant>,
    comment_posts: VecDeque<Instant>,
}

pub struct MobileServer {
    listener: TcpListener,
    auth: MobileAuth,
    address: String,
}

impl MobileServer {
    pub async fn bind() -> Result<Self, String> {
        let listener = TcpListener::bind((Ipv4Addr::UNSPECIFIED, PORT))
            .await
            .map_err(|e| format!("bind mobile inbox on port {PORT}: {e}"))?;
        let mut code = [0_u8; 6];
        getrandom::fill(&mut code).map_err(|e| format!("create mobile pairing code: {e}"))?;
        let pairing_code = code.iter().map(|byte| format!("{byte:02X}")).collect();
        let ip = lan_ipv4().ok_or_else(|| {
            "mobile inbox is listening, but no private IPv4 address could be selected".to_owned()
        })?;
        Ok(Self {
            listener,
            auth: MobileAuth(Arc::new(Mutex::new(AuthState {
                pairing_code,
                session_token: None,
                attempts: VecDeque::new(),
                comment_posts: VecDeque::new(),
            }))),
            address: format!("http://{ip}:{PORT}"),
        })
    }

    pub fn address(&self) -> &str {
        &self.address
    }

    pub fn pairing_code(&self) -> String {
        self.auth
            .0
            .lock()
            .map(|state| state.pairing_code.clone())
            .unwrap_or_default()
    }

    pub async fn serve(self, state: Arc<ServerState>, mut shutdown: watch::Receiver<bool>) {
        let auth = self.auth;
        let mut connections = JoinSet::new();
        let limit = Arc::new(Semaphore::new(32));
        loop {
            tokio::select! {
                changed = shutdown.changed() => {
                    if changed.is_err() || *shutdown.borrow() { break; }
                }
                accepted = self.listener.accept() => {
                    let (stream, peer) = match accepted {
                        Ok(pair) => pair,
                        Err(error) => {
                            tracing::warn!(error = %error, "mobile inbox accept failed");
                            continue;
                        }
                    };
                    if !is_private(peer.ip()) { continue; }
                    let permit = match Arc::clone(&limit).try_acquire_owned() {
                        Ok(permit) => permit,
                        Err(_) => continue,
                    };
                    let auth = auth.clone();
                    let state = Arc::clone(&state);
                    connections.spawn(async move {
                        let _permit = permit;
                        let service = service_fn(move |request| {
                            let auth = auth.clone();
                            let state = Arc::clone(&state);
                            async move { handle(request, auth, state).await }
                        });
                        if let Err(error) = Builder::new(TokioExecutor::new())
                            .serve_connection(TokioIo::new(stream), service)
                            .await
                        {
                            tracing::debug!(error = %error, "mobile inbox connection ended");
                        }
                    });
                }
                Some(_) = connections.join_next(), if !connections.is_empty() => {}
            }
        }
        connections.shutdown().await;
    }
}

#[derive(Deserialize)]
struct PairRequest {
    code: String,
}

#[derive(Deserialize)]
struct CommentRequest {
    target: CommentTarget,
    text: String,
}

async fn handle(
    request: Request<Incoming>,
    auth: MobileAuth,
    state: Arc<ServerState>,
) -> Result<Response<Full<Bytes>>, std::convert::Infallible> {
    let method = request.method().clone();
    let path = request.uri().path().to_owned();
    let host = request
        .headers()
        .get(http::header::HOST)
        .and_then(|value| value.to_str().ok())
        .unwrap_or("")
        .to_owned();
    let origin_ok = request
        .headers()
        .get(http::header::ORIGIN)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|origin| origin == format!("http://{host}"));

    if method == Method::GET && path == "/" {
        return Ok(html(PAGE));
    }
    if method == Method::POST && path == "/pair" {
        if !origin_ok {
            return Ok(plain(StatusCode::FORBIDDEN, "same-origin required"));
        }
        let body = match body(request).await {
            Ok(body) => body,
            Err(response) => return Ok(response),
        };
        let pair: PairRequest = match serde_json::from_slice(&body) {
            Ok(pair) => pair,
            Err(_) => return Ok(plain(StatusCode::BAD_REQUEST, "invalid pairing request")),
        };
        let mut guard = match auth.0.lock() {
            Ok(guard) => guard,
            Err(_) => {
                return Ok(plain(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "pairing unavailable",
                ));
            }
        };
        let now = Instant::now();
        while guard
            .attempts
            .front()
            .is_some_and(|time| now.duration_since(*time) > PAIR_WINDOW)
        {
            guard.attempts.pop_front();
        }
        if guard.attempts.len() >= MAX_PAIR_ATTEMPTS {
            return Ok(plain(
                StatusCode::TOO_MANY_REQUESTS,
                "pairing temporarily locked",
            ));
        }
        guard.attempts.push_back(now);
        if guard.session_token.is_some() || pair.code != guard.pairing_code {
            return Ok(plain(StatusCode::UNAUTHORIZED, "pairing code rejected"));
        }
        let mut random = [0_u8; 32];
        if getrandom::fill(&mut random).is_err() {
            return Ok(plain(
                StatusCode::INTERNAL_SERVER_ERROR,
                "pairing unavailable",
            ));
        }
        let token: String = random.iter().map(|byte| format!("{byte:02x}")).collect();
        guard.session_token = Some(token.clone());
        let cookie =
            format!("motus_mobile={token}; HttpOnly; SameSite=Strict; Path=/; Max-Age=86400");
        return Ok(Response::builder()
            .status(StatusCode::OK)
            .header(http::header::CONTENT_TYPE, "application/json")
            .header(http::header::SET_COOKIE, cookie)
            .body(Full::new(Bytes::from(r#"{"paired":true}"#)))
            .unwrap_or_else(|_| plain(StatusCode::INTERNAL_SERVER_ERROR, "response error")));
    }

    let presented = request
        .headers()
        .get(http::header::COOKIE)
        .and_then(|value| value.to_str().ok())
        .and_then(|cookie| {
            cookie
                .split(';')
                .map(str::trim)
                .find_map(|part| part.strip_prefix("motus_mobile="))
        });
    let authenticated = auth.0.lock().is_ok_and(|guard| {
        presented.is_some_and(|value| guard.session_token.as_deref() == Some(value))
    });
    if !authenticated {
        return Ok(plain(StatusCode::UNAUTHORIZED, "pair this device first"));
    }
    if method == Method::GET && path == "/api/clients" {
        return Ok(json_response(state.coordinator.clients(), StatusCode::OK));
    }
    if method == Method::GET && path == "/api/comments" {
        return Ok(json_response(state.inbox.recent(100), StatusCode::OK));
    }
    if method == Method::POST && path == "/api/comments" {
        if !origin_ok {
            return Ok(plain(StatusCode::FORBIDDEN, "same-origin required"));
        }
        let body = match body(request).await {
            Ok(body) => body,
            Err(response) => return Ok(response),
        };
        let comment: CommentRequest = match serde_json::from_slice(&body) {
            Ok(comment) => comment,
            Err(_) => return Ok(plain(StatusCode::BAD_REQUEST, "invalid comment")),
        };
        let now = Instant::now();
        let mut guard = match auth.0.lock() {
            Ok(guard) => guard,
            Err(_) => {
                return Ok(plain(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "inbox unavailable",
                ));
            }
        };
        while guard
            .comment_posts
            .front()
            .is_some_and(|time| now.duration_since(*time) > COMMENT_WINDOW)
        {
            guard.comment_posts.pop_front();
        }
        if guard.comment_posts.len() >= MAX_COMMENTS_PER_WINDOW {
            return Ok(plain(
                StatusCode::TOO_MANY_REQUESTS,
                "comment rate limit exceeded",
            ));
        }
        guard.comment_posts.push_back(now);
        drop(guard);
        return Ok(match state.inbox.post(comment.target, &comment.text) {
            Ok(comment) => json_value(&comment, StatusCode::CREATED),
            Err(error) => plain(StatusCode::BAD_REQUEST, &error),
        });
    }
    Ok(plain(StatusCode::NOT_FOUND, "not found"))
}

async fn body(request: Request<Incoming>) -> Result<Bytes, Response<Full<Bytes>>> {
    let collected = Limited::new(request.into_body(), MAX_BODY)
        .collect()
        .await
        .map_err(|_| plain(StatusCode::BAD_REQUEST, "invalid request body"))?;
    let bytes = collected.to_bytes();
    if bytes.len() > MAX_BODY {
        return Err(plain(StatusCode::PAYLOAD_TOO_LARGE, "request too large"));
    }
    Ok(bytes)
}

fn json_response<T: serde::Serialize>(
    result: Result<T, String>,
    status: StatusCode,
) -> Response<Full<Bytes>> {
    match result {
        Ok(value) => json_value(&value, status),
        Err(error) => plain(StatusCode::INTERNAL_SERVER_ERROR, &error),
    }
}

fn json_value(value: &impl serde::Serialize, status: StatusCode) -> Response<Full<Bytes>> {
    let data = serde_json::to_vec(value).unwrap_or_else(|_| b"null".to_vec());
    Response::builder()
        .status(status)
        .header(
            http::header::CONTENT_TYPE,
            "application/json; charset=utf-8",
        )
        .header(http::header::CACHE_CONTROL, "no-store")
        .body(Full::new(Bytes::from(data)))
        .unwrap_or_else(|_| plain(StatusCode::INTERNAL_SERVER_ERROR, "response error"))
}

fn html(page: &str) -> Response<Full<Bytes>> {
    Response::builder()
        .status(StatusCode::OK)
        .header(http::header::CONTENT_TYPE, "text/html; charset=utf-8")
        .header(http::header::CACHE_CONTROL, "no-store")
        .header(http::header::X_CONTENT_TYPE_OPTIONS, "nosniff")
        .header("Content-Security-Policy", "default-src 'self'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; connect-src 'self'; base-uri 'none'; frame-ancestors 'none'; form-action 'self'")
        .body(Full::new(Bytes::from(page.to_owned())))
        .unwrap_or_else(|_| plain(StatusCode::INTERNAL_SERVER_ERROR, "response error"))
}

fn plain(status: StatusCode, text: &str) -> Response<Full<Bytes>> {
    Response::builder()
        .status(status)
        .header(http::header::CONTENT_TYPE, "text/plain; charset=utf-8")
        .header(http::header::CACHE_CONTROL, "no-store")
        .body(Full::new(Bytes::from(text.to_owned())))
        .unwrap_or_else(|_| Response::new(Full::new(Bytes::new())))
}

fn lan_ipv4() -> Option<Ipv4Addr> {
    let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).ok()?;
    socket.connect((Ipv4Addr::new(192, 0, 2, 1), 9)).ok()?;
    let IpAddr::V4(ip) = socket.local_addr().ok()?.ip() else {
        return None;
    };
    is_private(IpAddr::V4(ip)).then_some(ip)
}

fn is_private(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => ip.is_private() || ip.is_loopback(),
        IpAddr::V6(_) => false,
    }
}

const PAGE: &str = r#"<!doctype html><meta name="viewport" content="width=device-width,initial-scale=1"><meta charset="utf-8"><title>Motus inbox</title><style>body{font:16px system-ui;max-width:42rem;margin:2rem auto;padding:0 1rem;background:#17171c;color:#eee}input,textarea,button,select{font:inherit;padding:.7rem;margin:.3rem 0;width:100%;box-sizing:border-box;background:#27272f;color:#eee;border:1px solid #555;border-radius:.4rem}button{cursor:pointer;background:#245b92}.card{padding:.8rem;margin:.6rem 0;background:#25252c;border-radius:.5rem;overflow-wrap:anywhere}</style><h1>Motus · inbox</h1><section id="pair"><p>Introduce el código que aparece en el menú del icono de Motus.</p><input id="code" autocomplete="one-time-code" placeholder="Código de emparejamiento"><button onclick="pair()">Emparejar teléfono</button></section><main id="app" hidden><h2>Chats en la fila</h2><button onclick="refresh()">Actualizar lista</button><div id="clients"></div><h2>Enviar comentario</h2><select id="targetType"><option value="repository">Repositorio</option><option value="session">Sesión</option></select><input id="target" placeholder="Etiqueta del repo o session id"><textarea id="text" maxlength="4000" placeholder="Comentario para el próximo desktop_acquire"></textarea><button onclick="sendComment()">Enviar comentario</button><h2>Comentarios recientes</h2><div id="comments"></div></main><p id="msg"></p><script>const $=id=>document.getElementById(id);async function pair(){let r=await fetch('/pair',{method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify({code:$('code').value.trim()})});$('msg').textContent=r.ok?'Teléfono emparejado.':'No se pudo emparejar: '+await r.text();if(r.ok){$('pair').hidden=true;$('app').hidden=false;refresh()}}async function refresh(){let [a,b]=await Promise.all([fetch('/api/clients'),fetch('/api/comments')]);if(a.status===401){$('pair').hidden=false;$('app').hidden=true;return}let cs=await a.json(),ms=await b.json();$('clients').innerHTML=cs.map(x=>`<div class="card">${esc(x.repository)} · ${esc(x.short_id)} · sesión ${esc(x.session_id)} · ${x.owns_desktop?'usando Motus':'posición '+x.position}</div>`).join('')||'<p>Sin chats en la fila.</p>';$('comments').innerHTML=ms.map(x=>`<div class="card">${esc(x.target.repository||x.target.session_id)} · ${esc(x.text)} · ${x.delivered_at_unix_ms?'entregado':'pendiente'}</div>`).join('')||'<p>Sin comentarios.</p>'}async function sendComment(){let target=$('targetType').value==='repository'?{type:'repository',repository:$('target').value.trim()}:{type:'session',session_id:$('target').value.trim()};let r=await fetch('/api/comments',{method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify({target,text:$('text').value})});$('msg').textContent=r.ok?'Comentario guardado.':await r.text();if(r.ok){$('text').value='';refresh()}}function esc(v){let e=document.createElement('span');e.textContent=v;return e.innerHTML}setInterval(()=>{if(!$('app').hidden)refresh()},5000)</script>"#;
