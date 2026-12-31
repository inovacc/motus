//! The model relay: in a machine with no network, Motus's model calls go over a serial line to
//! a relay on the host, which adds the key and makes the HTTPS call (planchet, 2026-12-11,
//! contract version 1). The key never crosses the line and is never stored in the machine.
//!
//! One line per request, one per reply, UTF-8 JSON, `\n`-terminated; one request at a time:
//! - request: `{"v":1,"id":"<operation_id>-<n>","url":"…","operation_id":"…","body":"…"}`
//! - reply: `{"v":1,"id":"…","status":200,"model":…,"route":…,"retry_after":…,"body":"…"}`
//! - failure before any HTTP status: `{"v":1,"id":"…","error":"…"}`

use std::io::{Read, Write};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::ai::Reply;

/// How long a reply may take: the platform's own limit for a whole answer, and a margin for the line.
pub const REPLY_WAIT: Duration = Duration::from_secs(180);

/// The longest reply line read; a longer one is refused rather than held.
pub const MOST_REPLY_BYTES: usize = 64 * 1024 * 1024;

/// A serial line, or anything read and written like one.
pub trait Line: Read + Write + Send {}
impl<T: Read + Write + Send> Line for T {}

/// The line and what was read past the last reply.
pub struct Relay {
    line: Box<dyn Line>,
    pending: Vec<u8>,
    sent: u64,
}

static RELAY: OnceLock<Mutex<Relay>> = OnceLock::new();

/// Sends every later model call over `line`. Once per process; a second call is refused.
pub fn use_relay(line: Box<dyn Line>) -> Result<(), String> {
    RELAY
        .set(Mutex::new(Relay::new(line)))
        .map_err(|_| "a model relay is already in use".to_owned())
}

/// Whether model calls go over a relay.
pub fn active() -> bool {
    RELAY.get().is_some()
}

/// Posts one request over the relay; `None` when there is none.
pub fn post(url: &str, operation_id: &str, body: &str) -> Option<Result<Reply, String>> {
    let relay = RELAY.get()?;
    let mut relay = match relay.lock() {
        Ok(relay) => relay,
        Err(poisoned) => poisoned.into_inner(),
    };
    Some(relay.post(url, operation_id, body, REPLY_WAIT))
}

impl Relay {
    pub fn new(line: Box<dyn Line>) -> Self {
        Self {
            line,
            pending: Vec::new(),
            sent: 0,
        }
    }

    /// Writes the request and reads lines until the reply with its id, or until `wait` runs out.
    /// A line with another id is a reply to an earlier request that gave up: it is skipped.
    pub fn post(
        &mut self,
        url: &str,
        operation_id: &str,
        body: &str,
        wait: Duration,
    ) -> Result<Reply, String> {
        self.sent = self.sent.saturating_add(1);
        let id = format!("{operation_id}-{}", self.sent);
        let request =
            json!({ "v": 1, "id": id, "url": url, "operation_id": operation_id, "body": body });
        let mut text = request.to_string();
        text.push('\n');
        self.line
            .write_all(text.as_bytes())
            .and_then(|()| self.line.flush())
            .map_err(|e| format!("the model relay took no request: {e}"))?;
        let until = Instant::now() + wait;
        loop {
            while let Some(end) = self.pending.iter().position(|&b| b == b'\n') {
                let line: Vec<u8> = self.pending.drain(..=end).collect();
                let Ok(reply) = serde_json::from_slice::<Value>(&line) else {
                    continue;
                };
                if reply["id"] != id.as_str() {
                    continue;
                }
                return read_reply(&reply);
            }
            if self.pending.len() > MOST_REPLY_BYTES {
                self.pending.clear();
                return Err("the model relay sent a reply longer than Motus reads".into());
            }
            if Instant::now() >= until {
                return Err(format!(
                    "the model relay did not answer within {} s",
                    wait.as_secs()
                ));
            }
            let mut buffer = [0u8; 8192];
            match self.line.read(&mut buffer) {
                // The port's wait ran out with nothing: not the end, read again.
                Ok(0) => std::thread::sleep(Duration::from_millis(5)),
                Ok(n) => self.pending.extend_from_slice(&buffer[..n]),
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                Err(e) => return Err(format!("the model relay could not be read: {e}")),
            }
        }
    }
}

/// A reply line as a [`Reply`], or the relay's own error.
fn read_reply(reply: &Value) -> Result<Reply, String> {
    if reply["v"] != 1 {
        return Err("the model relay answered with another contract version".into());
    }
    if let Some(error) = reply["error"].as_str() {
        return Err(format!("the model relay answered: {error}"));
    }
    let status = reply["status"]
        .as_u64()
        .and_then(|s| u16::try_from(s).ok())
        .ok_or("the model relay's reply has no status")?;
    let text = |key: &str| reply[key].as_str().map(str::to_owned);
    Ok(Reply {
        status,
        body: text("body").ok_or("the model relay's reply has no body")?,
        model: text("model"),
        route: text("route"),
        retry_after: text("retry_after"),
        ..Reply::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;
    use std::sync::Arc;

    /// A line whose replies are written in advance and whose requests are kept.
    struct Fake {
        replies: Cursor<Vec<u8>>,
        written: Arc<Mutex<Vec<u8>>>,
    }

    impl Read for Fake {
        fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
            self.replies.read(buffer)
        }
    }

    impl Write for Fake {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.written.lock().unwrap().extend_from_slice(bytes);
            Ok(bytes.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    fn fake_relay(replies: &str) -> (Relay, Arc<Mutex<Vec<u8>>>) {
        let written = Arc::new(Mutex::new(Vec::new()));
        let fake = Fake {
            replies: Cursor::new(replies.as_bytes().to_vec()),
            written: Arc::clone(&written),
        };
        (Relay::new(Box::new(fake)), written)
    }

    const URL: &str = "https://ai.inovacc.dev/v1/chat/completions";

    #[test]
    fn a_request_is_one_line_without_a_key_and_its_reply_is_matched_by_id() {
        let (mut relay, written) = fake_relay(concat!(
            "noise that is not json\n",
            "{\"v\":1,\"id\":\"op-0\",\"status\":500,\"body\":\"old\"}\n",
            "{\"v\":1,\"id\":\"op-1\",\"status\":200,\"model\":\"anthropic/fast\",\"route\":\"r1\",\"retry_after\":null,\"body\":\"{\\\"ok\\\":true}\"}\n",
        ));
        let reply = relay
            .post(URL, "op", "{\"messages\":[]}", Duration::from_secs(1))
            .expect("reply");
        assert_eq!(reply.status, 200);
        assert_eq!(reply.body, "{\"ok\":true}");
        assert_eq!(reply.model.as_deref(), Some("anthropic/fast"));
        assert_eq!(reply.route.as_deref(), Some("r1"));
        assert_eq!(reply.retry_after, None);
        let sent = String::from_utf8(written.lock().unwrap().clone()).unwrap();
        assert!(
            sent.ends_with('\n') && sent.matches('\n').count() == 1,
            "{sent}"
        );
        let request: Value = serde_json::from_str(sent.trim_end()).unwrap();
        assert_eq!(
            request,
            json!({ "v": 1, "id": "op-1", "url": URL, "operation_id": "op", "body": "{\"messages\":[]}" })
        );
        assert!(!sent.contains("aik_") && !sent.to_ascii_lowercase().contains("authorization"));
    }

    #[test]
    fn the_relay_s_error_and_a_reply_with_no_status_are_errors() {
        let (mut relay, _) = fake_relay("{\"v\":1,\"id\":\"op-1\",\"error\":\"host refused\"}\n");
        let error = relay
            .post(URL, "op", "{}", Duration::from_secs(1))
            .unwrap_err();
        assert!(error.contains("host refused"), "{error}");
        let (mut relay, _) = fake_relay("{\"v\":1,\"id\":\"op-1\",\"body\":\"x\"}\n");
        assert!(relay.post(URL, "op", "{}", Duration::from_secs(1)).is_err());
        for wrong in [
            "{\"v\":2,\"id\":\"op-1\",\"status\":200,\"body\":\"x\"}\n",
            "{\"id\":\"op-1\",\"status\":200,\"body\":\"x\"}\n",
            "{\"v\":1,\"id\":\"op-1\",\"status\":200}\n",
        ] {
            let (mut relay, _) = fake_relay(wrong);
            assert!(
                relay.post(URL, "op", "{}", Duration::from_secs(1)).is_err(),
                "{wrong}"
            );
        }
    }

    #[test]
    fn no_reply_within_the_wait_is_an_error_and_a_later_request_gets_a_new_id() {
        let (mut relay, written) = fake_relay("");
        let error = relay
            .post(URL, "op", "{}", Duration::from_millis(30))
            .unwrap_err();
        assert!(error.contains("did not answer"), "{error}");
        let _ = relay.post(URL, "op", "{}", Duration::from_millis(1));
        let sent = String::from_utf8(written.lock().unwrap().clone()).unwrap();
        assert!(
            sent.contains("\"op-1\"") && sent.contains("\"op-2\""),
            "{sent}"
        );
    }
}
