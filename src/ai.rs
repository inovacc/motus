//! Motus's own model client: chat completions on the InovaCC Platform AI API.
//!
//! The intelligence Motus uses is paid by Motus's own application key, never by the harness that
//! calls Motus. The key is an `aik_` secret, kept sealed for this Windows user (`ai_key.dpapi`)
//! and never printed, logged or put in a record. Only `anthropic/<tier>` routes are used (the
//! operator's rule, 2026-12-02; they are also the only routes that accept tools), and a tool
//! request is never streamed (the platform refuses the two together).
//!
//! Every ending is one code of [`AiError::code`]; nothing here falls back to another model or to
//! the caller's.

use std::fmt;
use std::sync::Arc;

use rustls::pki_types::CertificateDer;
use std::time::Duration;

use serde_json::{Value, json};

use crate::config::Paths;
use crate::timings::{Kind, Line};

/// The key of Motus's application on the platform. Its `Debug` never shows the value.
#[derive(Clone, PartialEq, Eq)]
pub struct Key(String);

impl Key {
    /// `aik_` and 64 hexadecimal characters, with surrounding white space removed.
    pub fn parse(bytes: &[u8]) -> Option<Self> {
        let value = std::str::from_utf8(bytes).ok()?.trim();
        let hex = value.strip_prefix("aik_")?;
        (hex.len() == 64 && hex.bytes().all(|b| b.is_ascii_hexdigit()))
            .then(|| Self(value.to_owned()))
    }

    /// The key as a person can recognise it without it being shown: `aik_`, the first four and
    /// the last four hexadecimal characters, `aik_1a2b…9f3c`. 56 of its 64 characters stay out.
    pub fn hint(&self) -> String {
        let hex = &self.0["aik_".len()..];
        format!("aik_{}…{}", &hex[..4], &hex[hex.len() - 4..])
    }

    /// Seals the key and writes it to `ai_key.dpapi`, replacing an earlier one.
    pub fn store(
        &self,
        paths: &Paths,
        seal: impl Fn(&[u8]) -> Result<Vec<u8>, String>,
    ) -> Result<(), AiError> {
        std::fs::create_dir_all(&paths.dir).map_err(|e| AiError::KeyUnreadable(e.to_string()))?;
        let sealed = seal(self.0.as_bytes()).map_err(AiError::KeyUnreadable)?;
        std::fs::write(&paths.ai_key, sealed).map_err(|e| AiError::KeyUnreadable(e.to_string()))
    }

    /// Reads the sealed key. No file is `ai_key_missing`; a file that does not open for this
    /// user, or does not hold a key, is `ai_key_unreadable`.
    pub fn load(
        paths: &Paths,
        open: impl Fn(&[u8]) -> Result<Vec<u8>, String>,
    ) -> Result<Self, AiError> {
        // With a model relay the key is the relay's, on the host: none is stored here, and this
        // stand-in is never sent (Https::post goes over the relay without it).
        if crate::relay::active() {
            return Ok(Self(format!("aik_{}", "0".repeat(64))));
        }
        let sealed = match std::fs::read(&paths.ai_key) {
            Ok(sealed) => sealed,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Err(AiError::KeyMissing),
            Err(e) => return Err(AiError::KeyUnreadable(e.to_string())),
        };
        let plain = open(&sealed).map_err(AiError::KeyUnreadable)?;
        Self::parse(&plain)
            .ok_or_else(|| AiError::KeyUnreadable("the file does not hold an aik_ key".into()))
    }
}

impl fmt::Debug for Key {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Key(aik_…)")
    }
}

/// Why a model call did not give an answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AiError {
    /// No key was stored: `motus ai key set`.
    KeyMissing,
    /// The key file cannot be read or opened by this Windows user.
    KeyUnreadable(String),
    /// The platform refused the key (401, 403), with its code.
    KeyRejected { status: u16, code: String },
    /// A budget or quota of the organization or the application is used up.
    Budget {
        code: String,
        retry_after: Option<String>,
    },
    /// Too many requests now.
    RateLimited {
        code: String,
        retry_after: Option<String>,
    },
    /// The platform refused the request itself (another 4xx).
    Refused {
        status: u16,
        code: String,
        message: String,
    },
    /// The platform did not answer, or answered 5xx.
    Unavailable(String),
    /// A 200 whose body is not a chat completion Motus can read.
    BadAnswer(String),
    /// The mission-wide duration budget expired before this request began.
    MissionTimeLimit,
}

/// Every code a model call can end with besides success.
#[cfg(test)]
pub const CODES: [&str; 9] = [
    "ai_key_missing",
    "ai_key_unreadable",
    "ai_key_rejected",
    "budget_limit",
    "ai_rate_limited",
    "ai_request_refused",
    "model_unavailable",
    "ai_bad_answer",
    "time_limit",
];

impl AiError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::KeyMissing => "ai_key_missing",
            Self::KeyUnreadable(_) => "ai_key_unreadable",
            Self::KeyRejected { .. } => "ai_key_rejected",
            Self::Budget { .. } => "budget_limit",
            Self::RateLimited { .. } => "ai_rate_limited",
            Self::Refused { .. } => "ai_request_refused",
            Self::Unavailable(_) => "model_unavailable",
            Self::BadAnswer(_) => "ai_bad_answer",
            Self::MissionTimeLimit => "time_limit",
        }
    }
}

impl fmt::Display for AiError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::KeyMissing => write!(f, "no key is stored; pipe it to `motus ai key set`"),
            Self::KeyUnreadable(why) => write!(f, "the stored key cannot be read: {why}"),
            Self::KeyRejected { status, code } => {
                write!(f, "the platform refused the key: HTTP {status} {code}")
            }
            Self::Budget { code, retry_after } | Self::RateLimited { code, retry_after } => {
                write!(f, "{code}")?;
                match retry_after {
                    Some(seconds) => write!(f, "; retry after {seconds} s"),
                    None => Ok(()),
                }
            }
            Self::Refused {
                status,
                code,
                message,
            } => write!(f, "HTTP {status} {code}: {message}"),
            Self::Unavailable(why) => write!(f, "the platform did not answer: {why}"),
            Self::BadAnswer(why) => write!(f, "the answer could not be read: {why}"),
            Self::MissionTimeLimit => write!(f, "mission_time_limit"),
        }
    }
}

impl std::error::Error for AiError {}

/// What came back from one POST.
#[derive(Debug, Clone, Default)]
pub struct Reply {
    pub status: u16,
    pub body: String,
    /// `x-model`: the route that served the call, as `<provider>/<tier>`.
    pub model: Option<String>,
    /// `x-route-id`.
    pub route: Option<String>,
    pub retry_after: Option<String>,
    /// From sending the request to the response's headers: connect and upload included.
    pub sent_to_headers: Option<Duration>,
    /// Reading the response's body.
    pub body_read: Option<Duration>,
}

/// The one thing that touches the network, so the client is tested without it.
pub trait Transport: Send + Sync {
    /// POSTs `body` as JSON. `Err` is a failure before any HTTP status (name, TLS, timeout).
    fn post(&self, url: &str, key: &str, operation_id: &str, body: &str) -> Result<Reply, String>;
}

/// HTTPS: the Windows certificate store plus the Mozilla roots, and the proxies of the machine.
#[derive(Debug, Clone, Copy)]
pub struct Https;

/// The platform gives a model 60 s to start answering; a little more for the whole answer.
const TIMEOUT: Duration = Duration::from_secs(120);

/// The two clients of a process. `proxied` follows the proxy rules; `direct` is for loopback hosts, which are
/// never proxied. Both are blocking clients: `reqwest::blocking` panics when used or dropped on an async
/// runtime thread, so `Transport::post` is only ever reached from a plain thread (the CLI's `main`) or from
/// `spawn_blocking` (src/tools.rs), and these two live in a `static` that is never dropped.
struct Clients {
    proxied: reqwest::blocking::Client,
    direct: reqwest::blocking::Client,
    /// `MOTUS_AI_PROXY` was set: a connect failure is a failure to reach that proxy.
    explicit_proxy: bool,
}

/// One set of clients for the process, so a second call reuses the connection of the first.
///
/// With `MOTUS_AI_PROXY` (`http://host:port`) every call goes through that proxy and nothing else: the
/// environment and the system proxy are ignored, and a value that is not such an address fails every call: a
/// proxy that was asked for is never gone around. Without it reqwest's default applies: `HTTPS_PROXY` and
/// `NO_PROXY`, then the Windows system proxy.
fn clients() -> Result<&'static Clients, String> {
    static CLIENTS: std::sync::OnceLock<Result<Clients, String>> = std::sync::OnceLock::new();
    CLIENTS
        .get_or_init(|| {
            let mozilla = webpki_root_certs::TLS_SERVER_ROOT_CERTS.to_vec();
            make_clients(std::env::var("MOTUS_AI_PROXY").ok().as_deref(), mozilla)
        })
        .as_ref()
        .map_err(Clone::clone)
}

/// `extra_roots` are trusted in addition to the Windows store: production passes the Mozilla roots.
fn make_clients(
    proxy_value: Option<&str>,
    extra_roots: Vec<CertificateDer<'static>>,
) -> Result<Clients, String> {
    let proxy = proxy_of(proxy_value)?;
    let explicit_proxy = proxy.is_some();
    let proxied = match proxy {
        // `no_proxy()` first: nothing but the named proxy is ever used.
        Some(proxy) => build_client(
            Some(reqwest::blocking::Client::builder().no_proxy().proxy(proxy)),
            extra_roots.clone(),
        )?,
        None => build_client(None, extra_roots.clone())?,
    };
    let direct = build_client(
        Some(reqwest::blocking::Client::builder().no_proxy()),
        extra_roots,
    )?;
    Ok(Clients {
        proxied,
        direct,
        explicit_proxy,
    })
}

/// The rustls configuration: the Windows store and the Mozilla roots, `ring` passed explicitly.
fn tls_config(extra_roots: Vec<CertificateDer<'static>>) -> Result<rustls::ClientConfig, String> {
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let verifier = rustls_platform_verifier::Verifier::new_with_extra_roots(
        extra_roots,
        Arc::clone(&provider),
    )
    .map_err(|e| format!("tls: the certificate verifier could not be built: {e}"))?;
    let mut config = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|e| format!("tls: {e}"))?
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(verifier))
        .with_no_client_auth();
    // TLS 1.2 and 1.3 (the safe defaults). reqwest does not set ALPN on a preconfigured configuration
    // (reqwest 0.13.5 src/async_impl/client.rs:824-844 does it only for its own): the protocols are named here.
    config.alpn_protocols = vec![b"h2".to_vec(), b"http/1.1".to_vec()];
    Ok(config)
}

fn build_client(
    builder: Option<reqwest::blocking::ClientBuilder>,
    extra_roots: Vec<CertificateDer<'static>>,
) -> Result<reqwest::blocking::Client, String> {
    builder
        .unwrap_or_else(reqwest::blocking::Client::builder)
        .timeout(TIMEOUT)
        .connect_timeout(Duration::from_secs(5))
        // A POST carrying the key never follows a redirect: the 3xx comes back as a `Reply`.
        .redirect(reqwest::redirect::Policy::none())
        .dns_resolver(Arc::new(Ipv4First))
        .user_agent(concat!("motus/", env!("CARGO_PKG_VERSION")))
        .tls_backend_preconfigured(tls_config(extra_roots)?)
        .build()
        .map_err(|e| {
            format!(
                "the HTTP client could not be built: {}",
                chain(&e.without_url())
            )
        })
}

/// A client that downloads public files (Motus's releases, src/update.rs): the same trust and proxies as
/// the model's client, a longer timeout for a program of tens of megabytes, and redirects followed (a
/// release asset is served from another host), at most five and only to HTTPS. It carries no key.
pub(crate) fn download_client() -> Result<reqwest::blocking::Client, String> {
    let mozilla = webpki_root_certs::TLS_SERVER_ROOT_CERTS.to_vec();
    let https_only = reqwest::redirect::Policy::custom(|attempt| {
        if attempt.previous().len() >= 5 {
            attempt.error("more than five redirects")
        } else if attempt.url().scheme() != "https" {
            attempt.error("a redirect away from HTTPS")
        } else {
            attempt.follow()
        }
    });
    reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(600))
        .connect_timeout(Duration::from_secs(10))
        .redirect(https_only)
        .dns_resolver(Arc::new(Ipv4First))
        .user_agent(concat!("motus/", env!("CARGO_PKG_VERSION")))
        .tls_backend_preconfigured(tls_config(mozilla)?)
        .build()
        .map_err(|e| {
            format!(
                "the download client could not be built: {}",
                chain(&e.without_url())
            )
        })
}

/// The host's IPv4 addresses are tried before its IPv6 ones: on a machine with no IPv6 route a connect to an
/// IPv6 address waits 21 s before it fails (BUG-023), and the connector tries them in order.
struct Ipv4First;

impl Ipv4First {
    fn lookup(host: &str) -> std::io::Result<Vec<std::net::SocketAddr>> {
        use std::net::ToSocketAddrs as _;
        let mut found: Vec<std::net::SocketAddr> = (host, 0).to_socket_addrs()?.collect();
        found.sort_by_key(|address| !address.is_ipv4());
        Ok(found)
    }
}

impl reqwest::dns::Resolve for Ipv4First {
    fn resolve(&self, name: reqwest::dns::Name) -> reqwest::dns::Resolving {
        let host = name.as_str().to_owned();
        Box::pin(async move {
            let found = tokio::task::spawn_blocking(move || {
                Self::lookup(&host).map_err(|e| format!("dns lookup failed for {host}: {e}"))
            })
            .await
            .map_err(|e| format!("dns lookup failed: {e}"))??;
            Ok(Box::new(found.into_iter()) as reqwest::dns::Addrs)
        })
    }
}

/// The proxy `MOTUS_AI_PROXY` names: none when it is not set or empty, an error when it is not
/// `http://host:port`.
fn proxy_of(value: Option<&str>) -> Result<Option<reqwest::Proxy>, String> {
    let Some(value) = value.map(str::trim).filter(|value| !value.is_empty()) else {
        return Ok(None);
    };
    let wrong = || "MOTUS_AI_PROXY must be http://host:port; no call is made without it".to_owned();
    let rest = value.strip_prefix("http://").ok_or_else(wrong)?;
    let (host, port) = rest
        .trim_end_matches('/')
        .rsplit_once(':')
        .ok_or_else(wrong)?;
    if host.is_empty() || host.contains(['/', '@']) || port.parse::<u16>().is_err() {
        return Err(wrong());
    }
    reqwest::Proxy::all(format!("http://{host}:{port}"))
        .map(Some)
        .map_err(|_| wrong())
}

/// An error and its causes as one line.
fn chain(error: &(dyn std::error::Error + 'static)) -> String {
    let mut text = error.to_string();
    let mut next = error.source();
    while let Some(cause) = next {
        text.push_str(": ");
        text.push_str(&cause.to_string());
        next = cause.source();
    }
    text
}

/// Names the class of a failure before any HTTP status as a prefix; anything else keeps the library's text.
/// The URL is stripped from the text (it could carry userinfo or a query); no header is ever in it.
fn classify(error: reqwest::Error, explicit_proxy: bool) -> String {
    let error = error.without_url();
    let text = chain(&error);
    let lower = text.to_lowercase();
    let mut tls: Option<Option<&'static str>> = None;
    let mut next: Option<&(dyn std::error::Error + 'static)> = Some(&error);
    while let Some(cause) = next {
        let found = cause.downcast_ref::<rustls::Error>().or_else(|| {
            cause
                .downcast_ref::<std::io::Error>()
                .and_then(std::io::Error::get_ref)
                .and_then(|inner| inner.downcast_ref::<rustls::Error>())
        });
        if let Some(found) = found {
            use rustls::CertificateError as C;
            tls = Some(match found {
                rustls::Error::InvalidCertificate(C::UnknownIssuer) => Some("unknown issuer"),
                rustls::Error::InvalidCertificate(C::Expired | C::ExpiredContext { .. }) => {
                    Some("expired")
                }
                rustls::Error::InvalidCertificate(
                    C::NotValidForName | C::NotValidForNameContext { .. },
                ) => Some("name mismatch"),
                _ => None,
            });
        }
        next = cause.source();
    }
    if error.is_timeout() || lower.contains("timed out") {
        return format!("timeout: {text}");
    }
    if let Some(sub) = tls {
        return match sub {
            Some(sub) => format!("tls: {sub}: {text}"),
            None => format!("tls: {text}"),
        };
    }
    if lower.contains("invalid peer certificate") {
        // The connector may hand the rustls error on as text: its variant names are the stable part.
        let sub = if lower.contains("unknownissuer") {
            Some("unknown issuer")
        } else if lower.contains("expired") {
            Some("expired")
        } else if lower.contains("notvalidforname") {
            Some("name mismatch")
        } else {
            None
        };
        return match sub {
            Some(sub) => format!("tls: {sub}: {text}"),
            None => format!("tls: {text}"),
        };
    }
    let class = if lower.contains("proxy authentication required")
        || lower.contains("proxy authorization required")
    {
        return format!("proxy: 407 {text}");
    } else if lower.contains("unsuccessful tunnel") || lower.contains("proxy") {
        "proxy"
    } else if lower.contains("dns") {
        "dns"
    } else if error.is_connect() {
        if explicit_proxy { "proxy" } else { "connect" }
    } else {
        return text;
    };
    format!("{class}: {text}")
}

/// A loopback host is never proxied.
fn is_loopback(url: &str) -> bool {
    let Ok(url) = reqwest::Url::parse(url) else {
        return false;
    };
    let host = url
        .host_str()
        .unwrap_or("")
        .trim_start_matches('[')
        .trim_end_matches(']');
    host.eq_ignore_ascii_case("localhost")
        || host.to_ascii_lowercase().ends_with(".localhost")
        || host
            .parse::<std::net::IpAddr>()
            .is_ok_and(|address| address.is_loopback())
}

fn post_via(
    clients: &Clients,
    url: &str,
    key: &str,
    operation_id: &str,
    body: &str,
) -> Result<Reply, String> {
    let client = if is_loopback(url) {
        &clients.direct
    } else {
        &clients.proxied
    };
    let class = |e: reqwest::Error| classify(e, clients.explicit_proxy && !is_loopback(url));
    // Any HTTP status is a reply, as it always was; only a failure before one is an `Err`. The message names
    // the host and the cause, never a header.
    let request = client
        .post(url)
        .header("Authorization", format!("Bearer {key}"))
        .header("X-Operation-Id", operation_id)
        .header("Content-Type", "application/json")
        .body(body.to_owned());
    let sending = std::time::Instant::now();
    let response = request.send().map_err(class)?;
    let sent_to_headers = sending.elapsed();
    let header = |name: &str| {
        response
            .headers()
            .get(name)
            .and_then(|v| v.to_str().ok())
            .map(str::to_owned)
    };
    let (model, route, retry_after) = (
        header("x-model"),
        header("x-route-id"),
        header("retry-after"),
    );
    let status = response.status().as_u16();
    let reading = std::time::Instant::now();
    let body = response.text().map_err(class)?;
    let body_read = reading.elapsed();
    Ok(Reply {
        status,
        body,
        model,
        route,
        retry_after,
        sent_to_headers: Some(sent_to_headers),
        body_read: Some(body_read),
    })
}

impl Transport for Https {
    fn post(&self, url: &str, key: &str, operation_id: &str, body: &str) -> Result<Reply, String> {
        // With a model relay (a machine with no network) the call goes over its line, without the key.
        if let Some(reply) = crate::relay::post(url, operation_id, body) {
            return reply;
        }
        post_via(clients()?, url, key, operation_id, body)
    }
}

/// Calls the platform's public video-knowledge routes with Motus's sealed application key.
/// The route is constrained to the documented API surface; the key is never returned to callers.
/// Knowledge calls go to the platform with the key, which a machine behind the model relay does not
/// hold (only chat completions cross the relay, contract version 1): refused there.
fn no_relay() -> Result<(), String> {
    if crate::relay::active() {
        return Err("knowledge calls are not available over the model relay".into());
    }
    Ok(())
}

pub(crate) fn knowledge_request(
    base: &str,
    key: &Key,
    method: &str,
    route: &str,
    operation_id: Option<&str>,
    content_type: Option<&str>,
    body: Option<Vec<u8>>,
) -> Result<Reply, String> {
    no_relay()?;
    if !base.starts_with("https://")
        || !route.starts_with("/v1/")
        || route.contains("..")
        || route.contains('?')
        || route.contains('#')
        || !(route == "/v1/capabilities"
            || route == "/v1/uploads"
            || route.starts_with("/v1/uploads/")
            || route.starts_with("/v1/knowledge/")
            || route.starts_with("/v1/collections"))
    {
        return Err("invalid Platform AI route".into());
    }
    let method =
        reqwest::Method::from_bytes(method.as_bytes()).map_err(|_| "invalid Platform AI method")?;
    if method != reqwest::Method::GET
        && method != reqwest::Method::POST
        && method != reqwest::Method::PUT
    {
        return Err("unsupported Platform AI method".into());
    }
    let url = format!("{}{}", base.trim_end_matches('/'), route);
    let clients = clients()?;
    let client = if is_loopback(&url) {
        &clients.direct
    } else {
        &clients.proxied
    };
    let mut request = client
        .request(method, &url)
        .header("Authorization", format!("Bearer {}", key.0));
    if let Some(operation_id) = operation_id {
        request = request.header("X-Operation-Id", operation_id);
    }
    if let Some(content_type) = content_type {
        request = request.header("Content-Type", content_type);
    }
    if let Some(body) = body {
        request = request.body(body);
    }
    let response = request
        .send()
        .map_err(|error| classify(error, clients.explicit_proxy && !is_loopback(&url)))?;
    let header = |name: &str| {
        response
            .headers()
            .get(name)
            .and_then(|value| value.to_str().ok())
            .map(str::to_owned)
    };
    let (model, route_id, retry_after) = (
        header("x-model"),
        header("x-route-id"),
        header("retry-after"),
    );
    let status = response.status().as_u16();
    let body = response
        .text()
        .map_err(|error| classify(error, clients.explicit_proxy && !is_loopback(&url)))?;
    Ok(Reply {
        status,
        body,
        model,
        route: route_id,
        retry_after,
        ..Reply::default()
    })
}

/// Streams one exact multipart-upload chunk; the request never buffers the whole video.
#[expect(
    clippy::too_many_arguments,
    reason = "one value per field of the Platform's part-upload request"
)]
pub(crate) fn knowledge_upload_part(
    base: &str,
    key: &Key,
    upload_id: &str,
    part: u32,
    operation_id: &str,
    path: &std::path::Path,
    offset: u64,
    length: u64,
    content_type: &str,
) -> Result<Reply, String> {
    no_relay()?;
    use std::io::{Read as _, Seek as _, SeekFrom};
    if upload_id.is_empty()
        || !upload_id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
        || part == 0
        || length == 0
        || length > 67_108_864
    {
        return Err("invalid Platform AI upload part".into());
    }
    let mut file = std::fs::File::open(path).map_err(|_| "video file could not be opened")?;
    file.seek(SeekFrom::Start(offset))
        .map_err(|_| "video file could not be read")?;
    let body = reqwest::blocking::Body::new(file.take(length));
    let route = format!("/v1/uploads/{upload_id}/parts/{part}");
    let url = format!("{}{}", base.trim_end_matches('/'), route);
    let clients = clients()?;
    let client = if is_loopback(&url) {
        &clients.direct
    } else {
        &clients.proxied
    };
    let response = client
        .put(&url)
        .header("Authorization", format!("Bearer {}", key.0))
        .header("X-Operation-Id", operation_id)
        .header("Content-Type", content_type)
        .header(reqwest::header::CONTENT_LENGTH, length.to_string())
        .body(body)
        .send()
        .map_err(|error| classify(error, clients.explicit_proxy && !is_loopback(&url)))?;
    let header = |name: &str| {
        response
            .headers()
            .get(name)
            .and_then(|value| value.to_str().ok())
            .map(str::to_owned)
    };
    let (model, route_id, retry_after) = (
        header("x-model"),
        header("x-route-id"),
        header("retry-after"),
    );
    let status = response.status().as_u16();
    let body = response
        .text()
        .map_err(|error| classify(error, clients.explicit_proxy && !is_loopback(&url)))?;
    Ok(Reply {
        status,
        body,
        model,
        route: route_id,
        retry_after,
        ..Reply::default()
    })
}

/// Writes the completed knowledge package to a caller-chosen local file without buffering it.
pub(crate) fn knowledge_download(
    base: &str,
    key: &Key,
    job_id: &str,
    destination: &std::path::Path,
) -> Result<(u16, u64), String> {
    no_relay()?;
    use std::io::Read as _;
    const MAX_PACKAGE_BYTES: u64 = 512 * 1024 * 1024;
    if job_id.is_empty()
        || !job_id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    {
        return Err("invalid Platform AI job id".into());
    }
    let url = format!(
        "{}/v1/knowledge/jobs/{job_id}/download",
        base.trim_end_matches('/')
    );
    let clients = clients()?;
    let client = if is_loopback(&url) {
        &clients.direct
    } else {
        &clients.proxied
    };
    let response = client
        .get(&url)
        .header("Authorization", format!("Bearer {}", key.0))
        .send()
        .map_err(|error| classify(error, clients.explicit_proxy && !is_loopback(&url)))?;
    let status = response.status().as_u16();
    if !(200..300).contains(&status) {
        let body = response
            .text()
            .map_err(|error| classify(error, clients.explicit_proxy && !is_loopback(&url)))?;
        let code = serde_json::from_str::<serde_json::Value>(&body)
            .ok()
            .and_then(|value| value.get("error")?.get("code")?.as_str().map(str::to_owned))
            .unwrap_or_else(|| "download_refused".to_owned());
        return Err(format!("Platform AI HTTP {status}: {code}"));
    }
    if response
        .content_length()
        .is_some_and(|length| length > MAX_PACKAGE_BYTES)
    {
        return Err("knowledge package exceeds the 512 MiB local limit".into());
    }
    let mut output = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(destination)
        .map_err(|_| "knowledge package destination could not be created")?;
    let size = match std::io::copy(&mut response.take(MAX_PACKAGE_BYTES + 1), &mut output) {
        Ok(size) if size <= MAX_PACKAGE_BYTES => size,
        Ok(_) => {
            drop(output);
            let _ = std::fs::remove_file(destination);
            return Err("knowledge package exceeds the 512 MiB local limit".into());
        }
        Err(_) => {
            drop(output);
            let _ = std::fs::remove_file(destination);
            return Err("knowledge package download was interrupted".into());
        }
    };
    Ok((status, size))
}

/// One tool the model asked for.
#[derive(Debug, Clone, PartialEq)]
pub struct ToolCall {
    /// To be sent back unchanged with the tool's result.
    pub id: String,
    pub name: String,
    /// The arguments as a JSON value (the platform sends them as a string of JSON).
    pub arguments: Value,
}

/// What the model answered.
#[derive(Debug, Clone, PartialEq)]
pub struct Answer {
    pub text: Option<String>,
    pub tool_calls: Vec<ToolCall>,
    /// `stop`, `length`, `content_filter` or `tool_calls`.
    pub finish_reason: String,
    pub input_tokens: u64,
    pub output_tokens: u64,
    /// How many of `input_tokens` came from the provider's cache; `None` when the reply does not say.
    pub cached_tokens: Option<u64>,
    /// The bytes of the request body sent for this call; 0 when no request was made (M-107).
    pub bytes_out: u64,
    /// The bytes of the reply body received for this call (M-107).
    pub bytes_in: u64,
    pub model: Option<String>,
    pub route: Option<String>,
    /// The assistant message exactly as returned, to put back in the next request.
    pub message: Value,
}

/// A client for one key, one base address and one route.
pub struct Client<T> {
    base: String,
    model: String,
    key: Key,
    transport: T,
    /// The debugger mode's folder: each call is recorded there when set.
    record: Option<std::path::PathBuf>,
}

impl<T: Transport> Client<T> {
    pub fn new(base: &str, model: &str, key: Key, transport: T) -> Self {
        Self {
            base: base.trim_end_matches('/').to_owned(),
            model: model.to_owned(),
            key,
            transport,
            record: None,
        }
    }

    /// Records each call in `dir` when given (`debug.record_prompts`, [`crate::prompts`]).
    #[must_use]
    pub fn recording(mut self, dir: Option<std::path::PathBuf>) -> Self {
        self.record = dir;
        self
    }

    /// One chat completion. `operation_id` is new for a new call and the same only for a retry
    /// of that call: the platform stores the first successful answer under it and does not
    /// charge twice. `tools` may be empty.
    pub fn chat(
        &self,
        operation_id: &str,
        messages: &[Value],
        tools: &[Value],
        max_tokens: u32,
    ) -> Result<Answer, AiError> {
        let mut body = json!({
            "model": self.model,
            "max_tokens": max_tokens,
            "messages": messages,
        });
        if !tools.is_empty() {
            body["tools"] = Value::Array(tools.to_vec());
            body["tool_choice"] = json!("auto");
        }
        let url = format!("{}/v1/chat/completions", self.base);
        let started = std::time::Instant::now();
        let request = body.to_string();
        let bytes_out = u64::try_from(request.len()).unwrap_or(u64::MAX);
        let posting = std::time::Instant::now();
        let sent = self
            .transport
            .post(&url, &self.key.0, operation_id, &request);
        let total = posting.elapsed();
        if let Some(dir) = &self.record {
            let at_ms = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |since| since.as_millis());
            let call = crate::prompts::Call {
                operation_id,
                model: &self.model,
                request: &body,
                reply: sent
                    .as_ref()
                    .map(|reply| (reply.status, reply.body.as_str()))
                    .map_err(String::as_str),
                at_ms,
                duration_ms: started.elapsed().as_millis(),
            };
            if let Err(error) = crate::prompts::keep(dir, &call) {
                tracing::warn!(%error, "debugger mode: a model call was not recorded");
            }
        }
        let (reply, answer) = match sent {
            Ok(reply) => {
                let answer = read(&reply);
                (Some(reply), answer)
            }
            Err(why) => (None, Err(AiError::Unavailable(why))),
        };
        let ended_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |since| {
                u64::try_from(since.as_millis()).unwrap_or(u64::MAX)
            });
        crate::timings::send(model_line(
            ended_ms,
            operation_id,
            total,
            bytes_out,
            reply.as_ref(),
            answer.as_ref().ok(),
        ));
        let mut answer = answer?;
        answer.bytes_out = bytes_out;
        Ok(answer)
    }
}

/// The `model` line of `timings.jsonl`: times, sizes, tokens and how the call ended. `total` is
/// the whole `post`; `reply` is absent when the platform was not reached, `answer` when the reply
/// was not read as one.
fn model_line(
    unix_ms: u64,
    operation_id: &str,
    total: Duration,
    bytes_out: u64,
    reply: Option<&Reply>,
    answer: Option<&Answer>,
) -> Value {
    let mut line = Line::new(Kind::Model, unix_ms, Some(operation_id), None)
        .ms("total", total)
        .count("bytes_out", bytes_out);
    if let Some(reply) = reply {
        if let Some(time) = reply.sent_to_headers {
            line = line.ms("headers", time);
        }
        if let Some(time) = reply.body_read {
            line = line.ms("body", time);
        }
        line = line
            .count(
                "bytes_in",
                u64::try_from(reply.body.len()).unwrap_or(u64::MAX),
            )
            .count("status", u64::from(reply.status));
    }
    if let Some(answer) = answer {
        line = line
            .count("input_tokens", answer.input_tokens)
            .count("output_tokens", answer.output_tokens);
        if let Some(cached) = answer.cached_tokens {
            line = line.count("cached_tokens", cached);
        }
    }
    let ended = match (reply, answer) {
        (_, Some(_)) => "ok",
        (Some(_), None) => "refused",
        (None, None) => "unreachable",
    };
    line.word("ended", ended).finish()
}

/// Turns one reply into an answer or the error its status and code mean. `bytes_in` is the
/// length of the reply's body; `bytes_out` is 0 here and set by the caller that sent the request.
pub fn read(reply: &Reply) -> Result<Answer, AiError> {
    let parsed: Option<Value> = serde_json::from_str(&reply.body).ok();
    if reply.status != 200 {
        let error = parsed.as_ref().map(|v| &v["error"]);
        let field = |name: &str| {
            error
                .and_then(|e| e[name].as_str())
                .unwrap_or("unknown")
                .to_owned()
        };
        let (code, retry_after) = (field("code"), reply.retry_after.clone());
        return Err(match reply.status {
            401 | 403 => AiError::KeyRejected {
                status: reply.status,
                code,
            },
            429 if matches!(code.as_str(), "budget_exhausted" | "quota_exceeded") => {
                AiError::Budget { code, retry_after }
            }
            429 => AiError::RateLimited { code, retry_after },
            400..=499 => AiError::Refused {
                status: reply.status,
                code,
                message: field("message"),
            },
            status => AiError::Unavailable(format!("HTTP {status} {code}")),
        });
    }
    let body = parsed.ok_or_else(|| AiError::BadAnswer("the body is not JSON".into()))?;
    let choice = &body["choices"][0];
    let mut message = choice["message"].clone();
    if !message.is_object() {
        return Err(AiError::BadAnswer("no choices[0].message".into()));
    }
    let finish_reason = choice["finish_reason"].as_str().unwrap_or("").to_owned();
    let cut = matches!(finish_reason.as_str(), "length" | "max_tokens");
    let mut tool_calls = Vec::new();
    let mut complete_messages = Vec::new();
    for call in message["tool_calls"].as_array().into_iter().flatten() {
        let text = |v: &Value, what: &str| {
            v.as_str()
                .map(str::to_owned)
                .ok_or_else(|| AiError::BadAnswer(format!("a tool call without {what}")))
        };
        let parsed = (|| {
            let raw = text(&call["function"]["arguments"], "arguments")?;
            // No arguments arrive as an empty string or as `{}`.
            let arguments = if raw.trim().is_empty() {
                json!({})
            } else {
                serde_json::from_str(&raw)
                    .map_err(|e| AiError::BadAnswer(format!("tool arguments are not JSON: {e}")))?
            };
            Ok::<_, AiError>(ToolCall {
                id: text(&call["id"], "an id")?,
                name: text(&call["function"]["name"], "a name")?,
                arguments,
            })
        })();
        match parsed {
            Ok(tool_call) => {
                tool_calls.push(tool_call);
                complete_messages.push(call.clone());
            }
            Err(_) if cut => {}
            Err(error) => return Err(error),
        }
    }
    if cut && message["tool_calls"].is_array() {
        // Keep the assistant message in step with the calls the agent can safely answer.
        message["tool_calls"] = Value::Array(complete_messages);
    }
    Ok(Answer {
        text: message["content"].as_str().map(str::to_owned),
        tool_calls,
        finish_reason,
        input_tokens: body["usage"]["prompt_tokens"].as_u64().unwrap_or(0),
        output_tokens: body["usage"]["completion_tokens"].as_u64().unwrap_or(0),
        cached_tokens: body["usage"]["prompt_tokens_details"]["cached_tokens"].as_u64(),
        bytes_out: 0,
        bytes_in: u64::try_from(reply.body.len()).unwrap_or(u64::MAX),
        model: reply.model.clone(),
        route: reply.route.clone(),
        message,
    })
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_proxy_for_the_model_is_an_http_address_or_every_call_fails() {
        assert!(super::proxy_of(None).unwrap().is_none());
        assert!(super::proxy_of(Some("  ")).unwrap().is_none());
        assert!(
            super::proxy_of(Some("http://192.168.35.1:8877"))
                .unwrap()
                .is_some()
        );
        assert!(
            super::proxy_of(Some("http://192.168.35.1:8877/"))
                .unwrap()
                .is_some()
        );
        for wrong in [
            "192.168.35.1:8877",
            "https://h:1",
            "socks5://h:1",
            "http://h",
            "http://h:port",
            "http://u:p@h:1",
            "http://:1",
        ] {
            assert!(super::proxy_of(Some(wrong)).is_err(), "{wrong}");
        }
    }

    use rustls::pki_types::CertificateDer;
    use std::io::{Read as _, Write as _};
    use std::net::TcpListener;

    #[test]
    fn the_addresses_of_a_host_come_ipv4_first() {
        let v6: std::net::SocketAddr = "[::1]:0".parse().unwrap();
        let v4: std::net::SocketAddr = "127.0.0.1:0".parse().unwrap();
        let mut found = vec![v6, v4, v6, v4];
        found.sort_by_key(|address| !address.is_ipv4());
        assert_eq!(found, vec![v4, v4, v6, v6]);
        // The resolver's own lookup: localhost has both families on most machines; whichever it has, no IPv6
        // address precedes an IPv4 one.
        let looked_up = super::Ipv4First::lookup("localhost").unwrap();
        assert!(!looked_up.is_empty());
        let first_v6 = looked_up
            .iter()
            .position(|a| a.is_ipv6())
            .unwrap_or(looked_up.len());
        assert!(looked_up[first_v6..].iter().all(|a| a.is_ipv6()));
    }

    #[test]
    fn loopback_hosts_are_never_proxied() {
        for url in [
            "https://localhost/x",
            "https://127.0.0.1:8443/",
            "https://[::1]:1/",
            "https://a.localhost/",
        ] {
            assert!(super::is_loopback(url), "{url}");
        }
        for url in [
            "https://ai.example.invalid/",
            "https://10.0.0.1/",
            "not a url",
        ] {
            assert!(!super::is_loopback(url), "{url}");
        }
    }

    /// An HTTPS server on 127.0.0.1 whose certificate is signed by a root made now, in neither trust list.
    /// Answers every request `200 {}`. Returns the port and that root.
    fn serve_tls() -> (u16, CertificateDer<'static>) {
        let root_key = rcgen::KeyPair::generate().unwrap();
        let mut root_params = rcgen::CertificateParams::new(Vec::new()).unwrap();
        root_params.is_ca = rcgen::IsCa::Ca(rcgen::BasicConstraints::Unconstrained);
        root_params
            .distinguished_name
            .push(rcgen::DnType::CommonName, "motus test root");
        let root = root_params.self_signed(&root_key).unwrap();
        let root_der = root.der().clone();
        let leaf_key = rcgen::KeyPair::generate().unwrap();
        let leaf_params = rcgen::CertificateParams::new(vec!["localhost".to_owned()]).unwrap();
        let leaf = leaf_params
            .signed_by(&leaf_key, &rcgen::Issuer::new(root_params, root_key))
            .unwrap();
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let mut config = rustls::ServerConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(
                vec![leaf.der().clone()],
                rustls::pki_types::PrivateKeyDer::try_from(leaf_key.serialize_der()).unwrap(),
            )
            .unwrap();
        config.alpn_protocols = vec![b"http/1.1".to_vec()];
        let config = Arc::new(config);
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        std::thread::spawn(move || {
            while let Ok((mut socket, _)) = listener.accept() {
                let mut connection = rustls::ServerConnection::new(Arc::clone(&config)).unwrap();
                let mut tls = rustls::Stream::new(&mut connection, &mut socket);
                let mut seen = Vec::new();
                let mut buffer = [0u8; 2048];
                // A refused handshake ends in an error on the first read: nothing to answer.
                while !seen.windows(4).any(|w| w == b"\r\n\r\n") {
                    match tls.read(&mut buffer) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => seen.extend_from_slice(&buffer[..n]),
                    }
                }
                if !seen.is_empty() {
                    let _ = tls.write_all(
                        b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}",
                    );
                    let _ = tls.flush();
                    tls.conn.send_close_notify();
                    let _ = tls.flush();
                }
            }
        });
        (port, root_der)
    }

    #[test]
    fn a_certificate_from_an_unknown_root_is_a_tls_error_until_that_root_is_given() {
        let (port, root) = serve_tls();
        let url = format!("https://localhost:{port}/v1/chat/completions");
        // The normal roots: the Windows store and Mozilla's. The test root is in neither.
        let normal =
            super::make_clients(None, webpki_root_certs::TLS_SERVER_ROOT_CERTS.to_vec()).unwrap();
        let error = super::post_via(&normal, &url, "k", "op", "{}").unwrap_err();
        assert!(error.starts_with("tls: unknown issuer"), "{error}");
        // The same builder with that root as an extra root passes.
        let trusting = super::make_clients(None, vec![root]).unwrap();
        let reply = super::post_via(&trusting, &url, "k", "op", "{}").unwrap();
        assert_eq!((reply.status, reply.body.as_str()), (200, "{}"));
    }

    /// The case of a company product that re-signs TLS: its root is in the Windows store and nowhere else.
    /// Puts a root made now into the machine's store with `certutil` (needs an elevated process), so it runs only
    /// where it is asked for by name, in a disposable machine; the root is taken out again at the end.
    #[test]
    #[ignore = "changes the machine's root store: disposable VM only, elevated"]
    fn a_root_that_is_only_in_the_windows_store_is_trusted() {
        let (port, root) = serve_tls();
        let url = format!("https://localhost:{port}/v1/chat/completions");
        let normal = || {
            super::make_clients(None, webpki_root_certs::TLS_SERVER_ROOT_CERTS.to_vec()).unwrap()
        };
        let before = super::post_via(&normal(), &url, "k", "op", "{}").unwrap_err();
        assert!(before.starts_with("tls: unknown issuer"), "{before}");
        let file = std::env::temp_dir().join(format!("motus-test-root-{port}.cer"));
        std::fs::write(&file, root.as_ref()).unwrap();
        let certutil = |args: &[&str]| {
            std::process::Command::new("certutil")
                .args(args)
                .output()
                .unwrap()
        };
        let added = certutil(&["-addstore", "-f", "Root", file.to_str().unwrap()]);
        assert!(
            added.status.success(),
            "certutil -addstore: {}",
            String::from_utf8_lossy(&added.stdout)
        );
        let after = super::post_via(&normal(), &url, "k", "op", "{}");
        let removed = certutil(&["-delstore", "Root", "motus test root"]);
        let _ = std::fs::remove_file(&file);
        let reply = after.unwrap();
        assert_eq!((reply.status, reply.body.as_str()), (200, "{}"));
        assert!(
            removed.status.success(),
            "certutil -delstore: {}",
            String::from_utf8_lossy(&removed.stdout)
        );
        println!(
            "store-only root: refused before ({before}), 200 after it was in the Windows store"
        );
    }

    /// A proxy that answers every request with `407`.
    fn serve_proxy_407() -> u16 {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        std::thread::spawn(move || {
            while let Ok((mut socket, _)) = listener.accept() {
                let mut seen = Vec::new();
                let mut buffer = [0u8; 1024];
                while !seen.windows(4).any(|w| w == b"\r\n\r\n") {
                    match socket.read(&mut buffer) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => seen.extend_from_slice(&buffer[..n]),
                    }
                }
                let _ = socket.write_all(
                    b"HTTP/1.1 407 Proxy Authentication Required\r\nProxy-Authenticate: Basic realm=\"x\"\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                );
            }
        });
        port
    }

    #[test]
    fn a_proxy_that_answers_407_is_a_proxy_error() {
        let port = serve_proxy_407();
        let clients =
            super::make_clients(Some(&format!("http://127.0.0.1:{port}")), Vec::new()).unwrap();
        let error = super::post_via(
            &clients,
            "https://ai.example.invalid/v1/chat/completions",
            "k",
            "op",
            "{}",
        )
        .unwrap_err();
        assert!(error.starts_with("proxy: 407"), "{error}");
    }

    /// `Transport::post` is called from `spawn_blocking` on the multi-thread runtime, as src/tools.rs does.
    #[tokio::test(flavor = "multi_thread")]
    async fn the_blocking_client_runs_under_spawn_blocking() {
        let port = serve_proxy_407();
        let error = tokio::task::spawn_blocking(move || {
            let clients =
                super::make_clients(Some(&format!("http://127.0.0.1:{port}")), Vec::new()).unwrap();
            super::post_via(&clients, "https://ai.example.invalid/", "k", "op", "{}")
        })
        .await
        .unwrap()
        .unwrap_err();
        assert!(error.starts_with("proxy: 407"), "{error}");
    }

    use std::sync::Mutex;

    use super::*;

    fn key() -> Key {
        // Built at run time: a key-shaped literal is never written in the source.
        Key::parse(format!("aik_{}", "ab".repeat(32)).as_bytes()).expect("a well-formed key")
    }

    /// Answers every POST with one reply and keeps what it was sent.
    struct Fake {
        reply: Result<Reply, String>,
        sent: Mutex<Vec<(String, String, String)>>,
    }

    impl Fake {
        fn answering(status: u16, body: Value) -> Self {
            Self {
                reply: Ok(Reply {
                    status,
                    body: body.to_string(),
                    model: Some("anthropic/fast".into()),
                    route: Some("chat-5".into()),
                    retry_after: (status == 429).then(|| "120".to_owned()),
                    ..Reply::default()
                }),
                sent: Mutex::new(Vec::new()),
            }
        }
    }

    impl Transport for &Fake {
        fn post(&self, url: &str, key: &str, operation: &str, body: &str) -> Result<Reply, String> {
            assert!(key.starts_with("aik_"));
            let mut sent = self.sent.lock().expect("the fake's record");
            sent.push((url.to_owned(), operation.to_owned(), body.to_owned()));
            self.reply.clone()
        }
    }

    fn ask(fake: &Fake, tools: &[Value]) -> Result<Answer, AiError> {
        Client::new("https://example.invalid/", "anthropic/fast", key(), fake).chat(
            "motus-test-0001",
            &[json!({ "role": "user", "content": "press OK" })],
            tools,
            200,
        )
    }

    #[test]
    fn the_debugger_mode_records_each_call_without_the_key_and_only_when_asked() {
        let dir =
            std::env::temp_dir().join(format!("motus-ai-record-{}", crate::desktop::new_id()));
        let fake = Fake::answering(
            200,
            json!({ "choices": [{ "message": { "content": "done" } }] }),
        );
        let _ = ask(&fake, &[]);
        assert!(
            crate::prompts::list(&dir).unwrap().is_empty(),
            "off by default"
        );
        let _ = Client::new("https://example.invalid/", "anthropic/fast", key(), &fake)
            .recording(Some(dir.clone()))
            .chat(
                "motus-test-0002",
                &[json!({ "role": "user", "content": "press OK" })],
                &[],
                200,
            );
        let mut out = Vec::new();
        let (written, unread) = crate::prompts::export(&dir, &mut out).unwrap();
        assert_eq!((written, unread.total()), (1, 0));
        let record: Value = serde_json::from_slice(&out).unwrap();
        assert_eq!(record["operation_id"], "motus-test-0002");
        assert_eq!(record["request"]["messages"][0]["content"], "press OK");
        assert_eq!(
            record["response"]["choices"][0]["message"]["content"],
            "done"
        );
        assert!(
            !String::from_utf8_lossy(&out).contains("aik_"),
            "the key is never recorded"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_key_is_aik_and_64_hex_and_never_shows_in_debug() {
        let good = format!("aik_{}\r\n", "0f".repeat(32));
        let parsed = Key::parse(good.as_bytes()).expect("white space around it is removed");
        assert_eq!(format!("{parsed:?}"), "Key(aik_…)");
        for bad in [
            String::new(),
            "aik_".to_owned(),
            format!("apb_{}", "0f".repeat(32)),
            format!("aik_{}", "0f".repeat(31)),
            format!("aik_{}zz", "0f".repeat(31)),
        ] {
            assert!(
                Key::parse(bad.as_bytes()).is_none(),
                "{} characters",
                bad.len()
            );
        }
    }

    #[test]
    fn a_key_hint_shows_four_hex_characters_at_each_end_and_nothing_between() {
        let hex = format!("1a2b{}9f3c", "0".repeat(56));
        let key = Key::parse(format!("aik_{hex}").as_bytes()).expect("a well-formed key");
        assert_eq!(key.hint(), "aik_1a2b…9f3c");
        assert!(
            !key.hint().contains("0"),
            "a character from the middle is shown"
        );
    }

    #[test]
    fn a_key_is_stored_sealed_and_read_back_and_its_absence_has_its_own_code() {
        let dir = std::env::temp_dir().join(format!("motus-ai-{}", crate::desktop::new_id()));
        let paths = Paths::under(&dir);
        let flip = |bytes: &[u8]| Ok(bytes.iter().map(|b| b ^ 0x5a).collect::<Vec<u8>>());
        assert_eq!(
            Key::load(&paths, flip).unwrap_err().code(),
            "ai_key_missing"
        );
        key().store(&paths, flip).expect("store");
        let on_disk = std::fs::read(&paths.ai_key).expect("the sealed file");
        assert!(
            !on_disk.starts_with(b"aik_"),
            "the file is not the plain key"
        );
        assert_eq!(Key::load(&paths, flip).expect("load"), key());
        let refuse = |_: &[u8]| Err::<Vec<u8>, String>("another user".into());
        assert_eq!(
            Key::load(&paths, refuse).unwrap_err().code(),
            "ai_key_unreadable"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_tool_call_comes_back_with_its_id_name_and_parsed_arguments() {
        let fake = Fake::answering(
            200,
            json!({
                "choices": [{ "finish_reason": "tool_calls", "message": {
                    "role": "assistant", "content": null,
                    "tool_calls": [{ "id": "call_2c80a5044adc85acaa2a4774", "type": "function",
                        "function": { "name": "press", "arguments": "{\"selector\":\"OK\"}" } }]
                }}],
                "usage": { "prompt_tokens": 385, "completion_tokens": 47, "total_tokens": 432 }
            }),
        );
        let tool = json!({ "type": "function", "function": { "name": "press" } });
        let answer = ask(&fake, &[tool]).expect("an answer");
        assert_eq!(answer.finish_reason, "tool_calls");
        assert_eq!(answer.text, None);
        assert_eq!(answer.tool_calls.len(), 1);
        assert_eq!(answer.tool_calls[0].id, "call_2c80a5044adc85acaa2a4774");
        assert_eq!(answer.tool_calls[0].name, "press");
        assert_eq!(answer.tool_calls[0].arguments, json!({ "selector": "OK" }));
        assert_eq!((answer.input_tokens, answer.output_tokens), (385, 47));
        assert_eq!(answer.model.as_deref(), Some("anthropic/fast"));
        assert_eq!(answer.message["tool_calls"][0]["type"], "function");

        let sent = fake.sent.lock().expect("record");
        let (url, operation, body) = &sent[0];
        assert_eq!(url, "https://example.invalid/v1/chat/completions");
        assert_eq!(operation, "motus-test-0001");
        assert!(!body.contains("aik_"), "the key is not in the body");
        // M-107: the answer carries the bytes of the body sent and of the body received.
        assert!(answer.bytes_out > 0 && answer.bytes_in > 0);
        assert_eq!(answer.bytes_out, body.len() as u64);
        assert_eq!(
            answer.bytes_in,
            fake.reply.as_ref().expect("a reply").body.len() as u64
        );
        let body: Value = serde_json::from_str(body).expect("the request is JSON");
        assert_eq!(body["model"], "anthropic/fast");
        assert_eq!(body["tool_choice"], "auto");
        assert!(
            body.get("stream").is_none(),
            "a tool request is never streamed"
        );
    }

    #[test]
    fn a_length_cut_keeps_complete_tool_calls_before_incomplete_arguments() {
        let fake = Fake::answering(
            200,
            json!({
                "choices": [{ "finish_reason": "length", "message": {
                    "role": "assistant", "content": null,
                    "tool_calls": [
                        { "id": "complete", "type": "function",
                          "function": { "name": "windows_inspect", "arguments": "{\"window\":7}" } },
                        { "id": "cut", "type": "function",
                          "function": { "name": "keyboard_press_keys", "arguments": "{\"keys\":\"ctrl+" } }
                    ]
                }}]
            }),
        );

        let answer = ask(&fake, &[json!({ "type": "function" })]).expect("a cut answer");

        assert_eq!(answer.finish_reason, "length");
        assert_eq!(answer.tool_calls.len(), 1);
        assert_eq!(answer.tool_calls[0].id, "complete");
        assert_eq!(answer.tool_calls[0].name, "windows_inspect");
        assert_eq!(answer.tool_calls[0].arguments, json!({ "window": 7 }));
        assert_eq!(
            answer.message["tool_calls"].as_array().map(Vec::len),
            Some(1)
        );
    }

    #[test]
    fn a_request_without_tools_sends_no_tool_fields() {
        let fake = Fake::answering(
            200,
            json!({ "choices": [{ "finish_reason": "stop",
                "message": { "role": "assistant", "content": "ok" } }],
                "usage": { "prompt_tokens": 9, "completion_tokens": 1 } }),
        );
        let answer = ask(&fake, &[]).expect("an answer");
        assert_eq!(answer.text.as_deref(), Some("ok"));
        assert!(answer.tool_calls.is_empty());
        let body: Value =
            serde_json::from_str(&fake.sent.lock().expect("record")[0].2).expect("JSON");
        assert!(body.get("tools").is_none() && body.get("tool_choice").is_none());
    }

    #[test]
    fn every_refusal_of_the_platform_has_its_own_code() {
        let error = |code: &str| json!({ "error": { "type": "x", "code": code, "message": "m" } });
        for (status, platform, ours) in [
            (401, "invalid_credentials", "ai_key_rejected"),
            (403, "capability_not_enabled", "ai_key_rejected"),
            (403, "key_disabled", "ai_key_rejected"),
            (429, "budget_exhausted", "budget_limit"),
            (429, "quota_exceeded", "budget_limit"),
            (429, "rate_limited", "ai_rate_limited"),
            (429, "concurrency_limited", "ai_rate_limited"),
            (400, "missing_operation_id", "ai_request_refused"),
            (400, "input_too_large", "ai_request_refused"),
            (413, "request_too_large", "ai_request_refused"),
            (503, "service_unavailable", "model_unavailable"),
            (504, "timeout_error", "model_unavailable"),
        ] {
            let failed = ask(&Fake::answering(status, error(platform)), &[]).unwrap_err();
            assert_eq!(failed.code(), ours, "{status} {platform}");
            assert!(CODES.contains(&failed.code()));
            assert!(failed.to_string().contains(platform), "{failed}");
        }
        let budget = ask(&Fake::answering(429, error("budget_exhausted")), &[]).unwrap_err();
        assert!(budget.to_string().contains("retry after 120 s"), "{budget}");
    }

    #[test]
    fn no_answer_and_an_unreadable_answer_are_two_codes() {
        let down = Fake {
            reply: Err("dns error".into()),
            sent: Mutex::new(Vec::new()),
        };
        assert_eq!(ask(&down, &[]).unwrap_err().code(), "model_unavailable");
        let html = Fake {
            reply: Ok(Reply {
                status: 200,
                body: "<html>".into(),
                ..Reply::default()
            }),
            sent: Mutex::new(Vec::new()),
        };
        assert_eq!(ask(&html, &[]).unwrap_err().code(), "ai_bad_answer");
        let empty = Fake::answering(200, json!({ "choices": [] }));
        assert_eq!(ask(&empty, &[]).unwrap_err().code(), "ai_bad_answer");
        let broken = Fake::answering(
            200,
            json!({ "choices": [{ "finish_reason": "tool_calls", "message": { "tool_calls": [
                { "id": "call_1", "function": { "name": "press", "arguments": "{not json" } }
            ] } }] }),
        );
        assert_eq!(ask(&broken, &[]).unwrap_err().code(), "ai_bad_answer");
    }

    /// The line of a call that got `reply`, read as `chat` reads it.
    fn line_of(reply: Option<&Reply>) -> Value {
        let answer = reply.and_then(|reply| read(reply).ok());
        model_line(
            1_000,
            "motus-test-0001",
            Duration::from_millis(12),
            90,
            reply,
            answer.as_ref(),
        )
    }

    /// A reply with a tool call and its token counts.
    fn counted() -> Reply {
        let fake = Fake::answering(
            200,
            json!({
                "choices": [{ "finish_reason": "tool_calls", "message": {
                    "role": "assistant", "content": "press the button",
                    "tool_calls": [{ "id": "call_1", "type": "function",
                        "function": { "name": "press", "arguments": "{}" } }]
                }}],
                "usage": { "prompt_tokens": 385, "completion_tokens": 47 }
            }),
        );
        fake.reply.expect("a reply")
    }

    /// What came from the cache is told as the reply gives it; a reply that says nothing of it is
    /// not a reply of zero.
    #[test]
    fn the_cached_tokens_are_the_ones_the_reply_gives_and_none_when_it_gives_none() {
        let mut reply = counted();
        assert_eq!(read(&reply).expect("an answer").cached_tokens, None);
        for cached in [0, 256] {
            let mut body: Value = serde_json::from_str(&reply.body).expect("json");
            body["usage"]["prompt_tokens_details"] = json!({ "cached_tokens": cached });
            reply.body = body.to_string();
            assert_eq!(read(&reply).expect("an answer").cached_tokens, Some(cached));
            assert_eq!(line_of(Some(&reply))["cached_tokens"], cached);
        }
    }

    #[test]
    fn a_model_line_has_its_operation_its_sizes_its_tokens_and_ends_ok() {
        let mut reply = counted();
        reply.sent_to_headers = Some(Duration::from_millis(7));
        reply.body_read = Some(Duration::from_millis(3));
        let line = line_of(Some(&reply));
        assert_eq!(line["kind"], "model");
        assert_eq!(line["at_ms"], 1_000);
        assert_eq!(line["operation"], "motus-test-0001");
        assert_eq!(line["total"], 12);
        assert_eq!(line["headers"], 7);
        assert_eq!(line["body"], 3);
        assert_eq!(line["bytes_out"], 90);
        let received = u64::try_from(reply.body.len()).expect("a small body");
        assert_eq!(line["bytes_in"], received);
        assert_eq!(line["status"], 200);
        assert_eq!(line["input_tokens"], 385);
        assert_eq!(line["output_tokens"], 47);
        assert!(line.get("cached_tokens").is_none(), "{line}");
        assert_eq!(line["ended"], "ok");
    }

    #[test]
    fn a_reply_with_no_times_leaves_headers_and_body_out() {
        let line = line_of(Some(&counted()));
        assert!(line.get("headers").is_none());
        assert!(line.get("body").is_none());
        assert_eq!(line["total"], 12);
    }

    #[test]
    fn a_refused_call_and_an_unreachable_platform_still_write_a_line() {
        let limited = Fake::answering(429, json!({ "error": { "code": "rate_limited" } }));
        let refused = line_of(limited.reply.as_ref().ok());
        assert_eq!(refused["ended"], "refused");
        assert_eq!(refused["status"], 429);
        assert!(refused.get("input_tokens").is_none());
        assert!(refused.get("output_tokens").is_none());

        let unreachable = line_of(None);
        assert_eq!(unreachable["ended"], "unreachable");
        assert_eq!(unreachable["bytes_out"], 90);
        assert!(unreachable.get("status").is_none());
        assert!(unreachable.get("bytes_in").is_none());
    }

    #[test]
    fn no_field_of_a_model_line_is_free_text() {
        let reply = counted();
        assert!(reply.model.is_some() && reply.route.is_some());
        let line = line_of(Some(&reply));
        for (name, value) in line.as_object().expect("an object") {
            match name.as_str() {
                "kind" => assert_eq!(value, "model"),
                "version" => assert_eq!(value, env!("CARGO_PKG_VERSION")),
                "operation" => assert_eq!(value, "motus-test-0001"),
                "ended" => assert_eq!(value, "ok"),
                _ => assert!(value.is_u64(), "{name} is not a number"),
            }
        }
        let text = line.to_string();
        for held in ["anthropic", "chat-5", "press"] {
            assert!(!text.contains(held), "{held} is in the line");
        }
    }
}
