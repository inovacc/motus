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
use std::time::Duration;

use serde_json::{Value, json};

use crate::config::Paths;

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
}

/// Every code a model call can end with besides success.
#[cfg(test)]
pub const CODES: [&str; 8] = [
    "ai_key_missing",
    "ai_key_unreadable",
    "ai_key_rejected",
    "budget_limit",
    "ai_rate_limited",
    "ai_request_refused",
    "model_unavailable",
    "ai_bad_answer",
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
}

/// The one thing that touches the network, so the client is tested without it.
pub trait Transport: Send + Sync {
    /// POSTs `body` as JSON. `Err` is a failure before any HTTP status (name, TLS, timeout).
    fn post(&self, url: &str, key: &str, operation_id: &str, body: &str) -> Result<Reply, String>;
}

/// HTTPS with the root certificates the client library carries.
#[derive(Debug, Clone, Copy)]
pub struct Https;

/// The platform gives a model 60 s to start answering; a little more for the whole answer.
const TIMEOUT: Duration = Duration::from_secs(120);

/// One agent for the process, so a second call reuses the connection of the first. The host's
/// IPv4 addresses are tried before its IPv6 ones: on a machine with no IPv6 route a connect to
/// an IPv6 address waits 21 s before it fails (BUG-023), and the library tries them in order.
///
/// With `MOTUS_AI_PROXY` (`http://host:port`) every call goes through that proxy. A value that is
/// not such an address fails every call: a proxy that was asked for is never gone around.
fn agent() -> Result<&'static ureq::Agent, String> {
    static AGENT: std::sync::OnceLock<Result<ureq::Agent, String>> = std::sync::OnceLock::new();
    AGENT
        .get_or_init(|| {
            let builder = match proxy_of(std::env::var("MOTUS_AI_PROXY").ok().as_deref())? {
                Some(proxy) => ureq::AgentBuilder::new().proxy(proxy),
                None => ureq::AgentBuilder::new(),
            };
            Ok(build_agent(builder))
        })
        .as_ref()
        .map_err(Clone::clone)
}

/// The proxy `MOTUS_AI_PROXY` names: none when it is not set or empty, an error when it is not
/// `http://host:port`.
fn proxy_of(value: Option<&str>) -> Result<Option<ureq::Proxy>, String> {
    let Some(value) = value.map(str::trim).filter(|value| !value.is_empty()) else {
        return Ok(None);
    };
    let wrong = || "MOTUS_AI_PROXY must be http://host:port; no call is made without it".to_owned();
    let rest = value.strip_prefix("http://").ok_or_else(wrong)?;
    let (host, port) = rest.trim_end_matches('/').rsplit_once(':').ok_or_else(wrong)?;
    if host.is_empty() || host.contains(['/', '@']) || port.parse::<u16>().is_err() {
        return Err(wrong());
    }
    ureq::Proxy::new(format!("http://{host}:{port}")).map(Some).map_err(|_| wrong())
}

fn build_agent(builder: ureq::AgentBuilder) -> ureq::Agent {
    {
        builder
            .timeout(TIMEOUT)
            .timeout_connect(Duration::from_secs(5))
            .resolver(|host: &str| {
                use std::net::ToSocketAddrs as _;
                let mut found: Vec<std::net::SocketAddr> = host.to_socket_addrs()?.collect();
                found.sort_by_key(|address| !address.is_ipv4());
                Ok(found)
            })
            .build()
    }
}

impl Transport for Https {
    fn post(&self, url: &str, key: &str, operation_id: &str, body: &str) -> Result<Reply, String> {
        let sent = agent()?
            .post(url)
            .set("Authorization", &format!("Bearer {key}"))
            .set("X-Operation-Id", operation_id)
            .set("Content-Type", "application/json")
            .send_string(body);
        let response = match sent {
            Ok(response) | Err(ureq::Error::Status(_, response)) => response,
            // The library's message names the host and the cause, never a header.
            Err(ureq::Error::Transport(why)) => return Err(why.to_string()),
        };
        let header = |name: &str| response.header(name).map(str::to_owned);
        let (model, route, retry_after) =
            (header("x-model"), header("x-route-id"), header("retry-after"));
        let status = response.status();
        let body = response.into_string().map_err(|e| e.to_string())?;
        Ok(Reply {
            status,
            body,
            model,
            route,
            retry_after,
        })
    }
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
}

impl<T: Transport> Client<T> {
    pub fn new(base: &str, model: &str, key: Key, transport: T) -> Self {
        Self {
            base: base.trim_end_matches('/').to_owned(),
            model: model.to_owned(),
            key,
            transport,
        }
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
        let reply = self
            .transport
            .post(&url, &self.key.0, operation_id, &body.to_string())
            .map_err(AiError::Unavailable)?;
        read(&reply)
    }
}

/// Turns one reply into an answer or the error its status and code mean.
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
    let message = choice["message"].clone();
    if !message.is_object() {
        return Err(AiError::BadAnswer("no choices[0].message".into()));
    }
    let mut tool_calls = Vec::new();
    for call in message["tool_calls"].as_array().into_iter().flatten() {
        let text = |v: &Value, what: &str| {
            v.as_str()
                .map(str::to_owned)
                .ok_or_else(|| AiError::BadAnswer(format!("a tool call without {what}")))
        };
        let raw = text(&call["function"]["arguments"], "arguments")?;
        // No arguments arrive as an empty string or as `{}`.
        let arguments = if raw.trim().is_empty() {
            json!({})
        } else {
            serde_json::from_str(&raw)
                .map_err(|e| AiError::BadAnswer(format!("tool arguments are not JSON: {e}")))?
        };
        tool_calls.push(ToolCall {
            id: text(&call["id"], "an id")?,
            name: text(&call["function"]["name"], "a name")?,
            arguments,
        });
    }
    Ok(Answer {
        text: message["content"].as_str().map(str::to_owned),
        tool_calls,
        finish_reason: choice["finish_reason"].as_str().unwrap_or("").to_owned(),
        input_tokens: body["usage"]["prompt_tokens"].as_u64().unwrap_or(0),
        output_tokens: body["usage"]["completion_tokens"].as_u64().unwrap_or(0),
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
        assert!(super::proxy_of(Some("http://192.168.35.1:8877")).unwrap().is_some());
        assert!(super::proxy_of(Some("http://192.168.35.1:8877/")).unwrap().is_some());
        for wrong in ["192.168.35.1:8877", "https://h:1", "socks5://h:1", "http://h", "http://h:port", "http://u:p@h:1", "http://:1"] {
            assert!(super::proxy_of(Some(wrong)).is_err(), "{wrong}");
        }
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
            assert!(Key::parse(bad.as_bytes()).is_none(), "{} characters", bad.len());
        }
    }

    #[test]
    fn a_key_is_stored_sealed_and_read_back_and_its_absence_has_its_own_code() {
        let dir = std::env::temp_dir().join(format!("motus-ai-{}", crate::desktop::new_id()));
        let paths = Paths::under(&dir);
        let flip = |bytes: &[u8]| Ok(bytes.iter().map(|b| b ^ 0x5a).collect::<Vec<u8>>());
        assert_eq!(Key::load(&paths, flip).unwrap_err().code(), "ai_key_missing");
        key().store(&paths, flip).expect("store");
        let on_disk = std::fs::read(&paths.ai_key).expect("the sealed file");
        assert!(!on_disk.starts_with(b"aik_"), "the file is not the plain key");
        assert_eq!(Key::load(&paths, flip).expect("load"), key());
        let refuse = |_: &[u8]| Err::<Vec<u8>, String>("another user".into());
        assert_eq!(Key::load(&paths, refuse).unwrap_err().code(), "ai_key_unreadable");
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
        let body: Value = serde_json::from_str(body).expect("the request is JSON");
        assert_eq!(body["model"], "anthropic/fast");
        assert_eq!(body["tool_choice"], "auto");
        assert!(body.get("stream").is_none(), "a tool request is never streamed");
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
}
