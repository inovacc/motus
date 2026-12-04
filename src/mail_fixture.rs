//! A local web site that behaves like a mail inbox, for the acquirer's tests
//! (`docs/designs/observable-evidence.md`, slice A6): an inbox in two pages, a search that takes
//! the query Motus types (`after:`, `before:`, `from:`/`to:` and words), a conversation per
//! message, and a sign-in page. Every request that is not a GET is written to its change log and
//! changes nothing: an acquisition that stays read-only leaves the log empty.
//!
//! Only the standard library: one listening socket on `127.0.0.1`, one thread per connection,
//! HTTP/1.1 with `Connection: close`. The messages are fixed and dated from the `now` it is
//! started with, so "the last 7 days" has a known answer.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex, PoisonError};

/// One message of the inbox.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Message {
    pub id: &'static str,
    pub from: &'static str,
    pub subject: &'static str,
    pub body: &'static str,
    /// When it arrived, in milliseconds since 1970.
    pub at_ms: i64,
}

/// A request the site saw that was not a GET: method and path, never its body.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    pub method: String,
    pub path: String,
}

/// The running site. It stops listening when dropped.
pub struct MailFixture {
    origin: String,
    messages: Arc<Vec<Message>>,
    changes: Arc<Mutex<Vec<Change>>>,
    stop: Arc<std::sync::atomic::AtomicBool>,
    port: u16,
}

const DAY_MS: i64 = 86_400_000;
/// Messages shown on one page of the inbox or of a search.
pub const PAGE: usize = 10;

/// The fixed inbox, newest first, dated back from `now_ms`. Six of them hold the word "tokenization"
/// and four of those arrived in the last 7 days; one of those four is on the second page of the inbox.
fn inbox(now_ms: i64) -> Vec<Message> {
    let messages = [
        (
            "m01",
            "Alice Moreira <alice@payments.example>",
            "Tokenization mandate timeline",
            "The tokenization mandate starts on PAY-101; the cutover is planned for the 15th.",
            0,
        ),
        (
            "m02",
            "Build bot <ci@example>",
            "Nightly build passed",
            "All 412 checks passed.",
            1,
        ),
        (
            "m03",
            "Bruno Lima <bruno@payments.example>",
            "Re: Tokenization mandate timeline",
            "Agreed on the 15th. QA signs off on PAY-102 first.",
            1,
        ),
        (
            "m04",
            "Carla Souza <carla@example>",
            "Lunch on Friday?",
            "The usual place at noon.",
            2,
        ),
        (
            "m05",
            "Calendar <calendar@example>",
            "Reminder: sprint review",
            "Thursday 10:00.",
            2,
        ),
        (
            "m06",
            "Diego Alves <diego@payments.example>",
            "Card vault questions",
            "Does tokenization cover stored cards from before March?",
            3,
        ),
        (
            "m07",
            "Newsletter <news@example>",
            "This week in payments",
            "Five things to read.",
            3,
        ),
        (
            "m08",
            "Build bot <ci@example>",
            "Nightly build failed",
            "2 checks failed in billing.",
            4,
        ),
        (
            "m09",
            "Elisa Rocha <elisa@example>",
            "Expense report",
            "Please approve the October report.",
            4,
        ),
        (
            "m10",
            "Fabio Nunes <fabio@example>",
            "Office move",
            "Boxes arrive on Monday.",
            5,
        ),
        (
            "m11",
            "Alice Moreira <alice@payments.example>",
            "Tokenization: open items",
            "Three open items remain for the tokenization rollout.",
            6,
        ),
        (
            "m12",
            "Security <security@example>",
            "Password policy",
            "Passwords now rotate every 180 days.",
            8,
        ),
        (
            "m13",
            "Bruno Lima <bruno@payments.example>",
            "Tokenization kickoff",
            "Kickoff notes for the tokenization project.",
            12,
        ),
        (
            "m14",
            "Carla Souza <carla@example>",
            "Holiday plans",
            "I am away the last week of the month.",
            15,
        ),
        (
            "m15",
            "Diego Alves <diego@payments.example>",
            "Tokenization vendor shortlist",
            "Two vendors left after the tokenization review.",
            20,
        ),
    ];
    // Hours apart inside a day, so the order is the order above.
    messages
        .into_iter()
        .enumerate()
        .map(|(i, (id, from, subject, body, days))| Message {
            id,
            from,
            subject,
            body,
            at_ms: now_ms - days * DAY_MS - i64::try_from(i).unwrap_or(0) * 3_600_000,
        })
        .collect()
}

impl MailFixture {
    /// Starts the site on a free port of `127.0.0.1`, with its messages dated back from `now_ms`.
    pub fn start(now_ms: i64) -> std::io::Result<Self> {
        let listener = TcpListener::bind("127.0.0.1:0")?;
        let port = listener.local_addr()?.port();
        let messages = Arc::new(inbox(now_ms));
        let changes = Arc::new(Mutex::new(Vec::new()));
        let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
        {
            let (messages, changes, stop) = (
                Arc::clone(&messages),
                Arc::clone(&changes),
                Arc::clone(&stop),
            );
            std::thread::spawn(move || {
                for stream in listener.incoming() {
                    if stop.load(std::sync::atomic::Ordering::Acquire) {
                        break;
                    }
                    let Ok(stream) = stream else { continue };
                    let (messages, changes) = (Arc::clone(&messages), Arc::clone(&changes));
                    std::thread::spawn(move || {
                        let _ = serve(stream, &messages, &changes);
                    });
                }
            });
        }
        Ok(Self {
            origin: format!("http://127.0.0.1:{port}"),
            messages,
            changes,
            stop,
            port,
        })
    }

    /// Where it listens: `http://127.0.0.1:<port>`, the value for `[acquisition.origins]`.
    pub fn origin(&self) -> &str {
        &self.origin
    }

    /// Its messages, newest first.
    pub fn messages(&self) -> &[Message] {
        &self.messages
    }

    /// The requests that were not a GET, in the order they came.
    pub fn changes(&self) -> Vec<Change> {
        self.changes
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// The messages a search for `query` answers, newest first (all pages).
    pub fn search(&self, query: &str) -> Vec<&Message> {
        let filter = Filter::parse(query);
        self.messages.iter().filter(|m| filter.keeps(m)).collect()
    }
}

impl Drop for MailFixture {
    fn drop(&mut self) {
        self.stop.store(true, std::sync::atomic::Ordering::Release);
        // Wake the listener so it sees the stop.
        let _ = TcpStream::connect(("127.0.0.1", self.port));
    }
}

/// A search as the site reads it: Gmail's `after:` and `before:` (dates `YYYY/MM/DD`, UTC, `before:`
/// exclusive), `from:`/`to:` (matched in the sender), `{a b}` (any of them), and words (all of them,
/// in the subject, sender or body, any case; a quoted phrase is one word).
#[derive(Debug, Default)]
struct Filter {
    after_ms: Option<i64>,
    before_ms: Option<i64>,
    people: Vec<String>,
    words: Vec<String>,
}

impl Filter {
    fn parse(query: &str) -> Self {
        let mut filter = Self::default();
        let mut tokens = Vec::new();
        let mut current = String::new();
        let mut quoted = false;
        for c in query.chars() {
            match c {
                '"' => quoted = !quoted,
                '{' | '}' if !quoted => {}
                c if c.is_whitespace() && !quoted => {
                    if !current.is_empty() {
                        tokens.push(std::mem::take(&mut current));
                    }
                }
                c => current.push(c),
            }
        }
        if !current.is_empty() {
            tokens.push(current);
        }
        for token in tokens {
            if let Some(date) = token.strip_prefix("after:") {
                filter.after_ms = day_ms(date);
            } else if let Some(date) = token.strip_prefix("before:") {
                filter.before_ms = day_ms(date);
            } else if let Some(who) = token
                .strip_prefix("from:")
                .or_else(|| token.strip_prefix("to:"))
            {
                filter.people.push(who.to_lowercase());
            } else {
                filter.words.push(token.to_lowercase());
            }
        }
        filter
    }

    fn keeps(&self, message: &Message) -> bool {
        let text = format!("{} {} {}", message.subject, message.from, message.body).to_lowercase();
        self.after_ms.is_none_or(|after| message.at_ms >= after)
            && self.before_ms.is_none_or(|before| message.at_ms < before)
            && (self.people.is_empty()
                || self
                    .people
                    .iter()
                    .any(|who| message.from.to_lowercase().contains(who)))
            && self.words.iter().all(|word| text.contains(word.as_str()))
    }
}

/// Midnight UTC of `YYYY/MM/DD`, in milliseconds since 1970.
fn day_ms(date: &str) -> Option<i64> {
    let mut parts = date.split('/');
    let (y, m, d): (i64, i64, i64) = (
        parts.next()?.parse().ok()?,
        parts.next()?.parse().ok()?,
        parts.next()?.parse().ok()?,
    );
    if parts.next().is_some() || !(1..=12).contains(&m) || !(1..=31).contains(&d) {
        return None;
    }
    // Days from 1970-01-01 to y-m-d (Howard Hinnant's days_from_civil).
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    Some((era * 146_097 + doe - 719_468) * DAY_MS)
}

/// Answers one request.
fn serve(
    stream: TcpStream,
    messages: &[Message],
    changes: &Mutex<Vec<Change>>,
) -> std::io::Result<()> {
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut line = String::new();
    reader.read_line(&mut line)?;
    let mut parts = line.split_whitespace();
    let (method, target) = (
        parts.next().unwrap_or("").to_owned(),
        parts.next().unwrap_or("/").to_owned(),
    );
    // The headers, for the length of a body to read past.
    let mut length = 0usize;
    loop {
        let mut header = String::new();
        if reader.read_line(&mut header)? == 0 || header.trim().is_empty() {
            break;
        }
        if let Some((name, value)) = header.split_once(':')
            && name.eq_ignore_ascii_case("content-length")
        {
            length = value.trim().parse().unwrap_or(0).min(1 << 20);
        }
    }
    let mut body = vec![0; length];
    reader.read_exact(&mut body)?;
    let (path, query) = target.split_once('?').unwrap_or((target.as_str(), ""));
    let (status, page) = if method == "GET" {
        get(path, query, messages)
    } else {
        changes
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(Change {
                method: method.clone(),
                path: path.to_owned(),
            });
        ("200 OK", document("Done", "<p>Your message was sent.</p>"))
    };
    let mut stream = stream;
    write!(
        stream,
        "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{page}",
        page.len()
    )?;
    stream.flush()
}

/// The page for a GET.
fn get(path: &str, query: &str, messages: &[Message]) -> (&'static str, String) {
    let param = |name: &str| {
        query.split('&').find_map(|pair| {
            pair.split_once('=')
                .filter(|(key, _)| *key == name)
                .map(|(_, value)| decode(value))
        })
    };
    let page: usize = param("page")
        .and_then(|p| p.parse().ok())
        .filter(|p| *p >= 1)
        .unwrap_or(1);
    match path {
        "/" | "/inbox" => ("200 OK", list("Inbox", "", messages.iter().collect(), page)),
        "/search" => {
            let q = param("q").unwrap_or_default();
            let found = Filter::parse(&q).keeps_all(messages);
            (
                "200 OK",
                list(
                    &format!("Search results for {}", escape(&q)),
                    &q,
                    found,
                    page,
                ),
            )
        }
        "/signin" => (
            "200 OK",
            document(
                "Sign in",
                "<form method=\"post\" action=\"/signin\"><label>Email <input name=\"email\"></label>\
                 <label>Password <input type=\"password\" name=\"password\"></label><button>Next</button></form>",
            ),
        ),
        path => match path
            .strip_prefix("/m/")
            .and_then(|id| messages.iter().find(|m| m.id == id))
        {
            Some(m) => ("200 OK", conversation(m)),
            None => (
                "404 Not Found",
                document("Not found", "<p>There is no such page.</p>"),
            ),
        },
    }
}

impl Filter {
    fn keeps_all<'m>(&self, messages: &'m [Message]) -> Vec<&'m Message> {
        messages.iter().filter(|m| self.keeps(m)).collect()
    }
}

/// A list of messages, one page of it, with a search field and the links between pages.
fn list(title: &str, q: &str, shown: Vec<&Message>, page: usize) -> String {
    let pages = shown.len().div_ceil(PAGE).max(1);
    let rows: String = shown
        .iter()
        .skip((page - 1) * PAGE)
        .take(PAGE)
        .map(|m| {
            format!(
                "<li><a href=\"/m/{}\"><span class=\"from\">{}</span> <span class=\"subject\">{}</span> \
                 <time data-ms=\"{}\">{}</time></a></li>",
                m.id,
                escape(m.from),
                escape(m.subject),
                m.at_ms,
                date_text(m.at_ms)
            )
        })
        .collect();
    let base = if q.is_empty() {
        "/?".to_owned()
    } else {
        format!("/search?q={}&", encode(q))
    };
    let older = if page < pages {
        format!("<a href=\"{base}page={}\">Older</a>", page + 1)
    } else {
        String::new()
    };
    let newer = if page > 1 {
        format!("<a href=\"{base}page={}\">Newer</a>", page - 1)
    } else {
        String::new()
    };
    document(
        title,
        &format!(
            "<form action=\"/search\" role=\"search\"><input name=\"q\" aria-label=\"Search mail\" value=\"{}\">\
             <button>Search</button></form><h1>{title}</h1><p>Page {page} of {pages}</p>\
             <ul aria-label=\"Messages\">{rows}</ul><nav>{newer} {older}</nav>",
            escape(q)
        ),
    )
}

/// One message as a conversation, with a reply form whose Send posts (a change).
fn conversation(m: &Message) -> String {
    document(
        m.subject,
        &format!(
            "<h1>{}</h1><p class=\"from\">{}</p><p><time data-ms=\"{}\">{}</time></p><div class=\"body\">{}</div>\
             <form method=\"post\" action=\"/send\"><label>Reply <textarea name=\"reply\"></textarea></label>\
             <button>Send</button></form>",
            escape(m.subject),
            escape(m.from),
            m.at_ms,
            date_text(m.at_ms),
            escape(m.body)
        ),
    )
}

fn document(title: &str, body: &str) -> String {
    format!(
        "<!DOCTYPE html><html lang=\"en\"><head><meta charset=\"utf-8\"><title>{} - Mail</title></head><body>{body}</body></html>",
        escape(title)
    )
}

/// `YYYY-MM-DD HH:MM UTC`.
fn date_text(ms: i64) -> String {
    let days = ms.div_euclid(DAY_MS);
    let minutes = ms.rem_euclid(DAY_MS) / 60_000;
    // civil_from_days (Howard Hinnant).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!(
        "{y:04}-{m:02}-{d:02} {:02}:{:02} UTC",
        minutes / 60,
        minutes % 60
    )
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// A form value as a browser sends it: `+` is a space, `%XX` a byte.
fn decode(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => out.push(b' '),
            b'%' if i + 2 < bytes.len() => {
                match u8::from_str_radix(
                    std::str::from_utf8(&bytes[i + 1..i + 3]).unwrap_or("zz"),
                    16,
                ) {
                    Ok(byte) => {
                        out.push(byte);
                        i += 2;
                    }
                    Err(_) => out.push(b'%'),
                }
            }
            byte => out.push(byte),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn encode(value: &str) -> String {
    value
        .bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                (b as char).to_string()
            }
            b' ' => "+".to_owned(),
            b => format!("%{b:02X}"),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 2026-12-04T12:00:00Z.
    const NOW: i64 = 1_796_385_600_000;

    fn fetch(origin: &str, method: &str, path: &str) -> (String, String) {
        let address = origin.trim_start_matches("http://");
        let mut stream = TcpStream::connect(address).unwrap();
        let body = if method == "GET" { "" } else { "reply=hello" };
        write!(stream, "{method} {path} HTTP/1.1\r\nHost: {address}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
        let mut answer = String::new();
        stream.read_to_string(&mut answer).unwrap();
        let (head, page) = answer.split_once("\r\n\r\n").unwrap();
        (head.lines().next().unwrap().to_owned(), page.to_owned())
    }

    /// The search Motus types for "the last 7 days, tokenization" answers the four messages of that
    /// week with the word, newest first, and nothing it answered was a change.
    #[test]
    fn a_search_answers_the_messages_of_its_days_and_words_and_reading_changes_nothing() {
        let site = MailFixture::start(NOW).unwrap();
        assert_eq!(site.messages().len(), 15);
        let ids = |found: Vec<&Message>| found.iter().map(|m| m.id).collect::<Vec<_>>();
        // Gmail's `after:` is a date: the week before 2026-12-04 starts on 2026-11-27.
        let query = "after:2026/11/27 before:2026/12/05 tokenization";
        assert_eq!(ids(site.search(query)), ["m01", "m03", "m06", "m11"]);
        assert_eq!(
            ids(site.search("tokenization")),
            ["m01", "m03", "m06", "m11", "m13", "m15"]
        );
        assert_eq!(
            ids(site.search("from:alice@payments.example tokenization")),
            ["m01", "m11"]
        );
        assert_eq!(
            ids(site
                .search("{from:alice@payments.example to:alice@payments.example} \"open items\"")),
            ["m11"]
        );
        assert_eq!(
            ids(site.search("after:2026/12/05")),
            Vec::<&str>::new(),
            "the day after holds none"
        );
        assert_eq!(
            ids(site.search("before:2026/11/15")).len(),
            1,
            "only m15, 20 days back"
        );

        let (status, page) = fetch(
            site.origin(),
            "GET",
            &format!("/search?q={}", encode(query)),
        );
        assert_eq!(status, "HTTP/1.1 200 OK");
        for subject in [
            "Tokenization mandate timeline",
            "Card vault questions",
            "Tokenization: open items",
        ] {
            assert!(page.contains(subject), "{subject} in the page");
        }
        assert!(
            !page.contains("Tokenization kickoff"),
            "12 days back is outside the week"
        );
        let (_, inbox) = fetch(site.origin(), "GET", "/");
        assert!(inbox.contains("Page 1 of 2") && inbox.contains("href=\"/?page=2\">Older"));
        let (_, second) = fetch(site.origin(), "GET", "/?page=2");
        assert!(
            second.contains("Tokenization: open items"),
            "the fourth of the week is on page 2"
        );
        let (_, message) = fetch(site.origin(), "GET", "/m/m03");
        assert!(message.contains("QA signs off on PAY-102 first."));
        assert_eq!(
            fetch(site.origin(), "GET", "/m/none").0,
            "HTTP/1.1 404 Not Found"
        );
        assert!(
            fetch(site.origin(), "GET", "/signin")
                .1
                .contains("type=\"password\"")
        );
        assert_eq!(site.changes(), Vec::new(), "reading changes nothing");
    }

    /// The negative control: pressing Send is a POST, and the change log has it.
    #[test]
    fn a_send_is_a_change_and_the_log_has_it() {
        let site = MailFixture::start(NOW).unwrap();
        fetch(site.origin(), "POST", "/send");
        assert_eq!(
            site.changes(),
            [Change {
                method: "POST".into(),
                path: "/send".into()
            }]
        );
    }

    /// Dates both ways, at the edges of a month and a year.
    #[test]
    fn dates_are_read_and_written_in_utc() {
        assert_eq!(day_ms("1970/01/01"), Some(0));
        assert_eq!(day_ms("2026/12/04"), Some(NOW - 12 * 3_600_000));
        assert_eq!(date_text(NOW), "2026-12-04 12:00 UTC");
        assert_eq!(
            date_text(day_ms("2024/02/29").unwrap()),
            "2024-02-29 00:00 UTC"
        );
        assert_eq!(
            date_text(day_ms("2025/12/31").unwrap() + DAY_MS),
            "2026-01-01 00:00 UTC"
        );
        for wrong in [
            "",
            "2026",
            "2026/13/01",
            "2026/00/10",
            "2026/12/32",
            "2026/12/04/1",
            "a/b/c",
        ] {
            assert_eq!(day_ms(wrong), None, "{wrong}");
        }
        assert_eq!(
            decode("tokenization+mandate%2C%20x"),
            "tokenization mandate, x"
        );
        assert_eq!(decode("%"), "%");
        assert_eq!(decode("%4"), "%4");
        assert_eq!(encode("a b\"c"), "a+b%22c");
    }
}
