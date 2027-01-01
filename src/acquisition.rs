//! Acquisition: a local application (Sounding first) asks Motus for evidence it reads on screen.
//!
//! The contract is `acquisition/1`, vendored under `contract/acquisition/` from `inovacc-shared/specs`:
//! the requester owns the request and the evidence record, Motus owns the response. This module reads a
//! request ([`parse`] holds the contract's rules, [`admit`] Motus's own refusals), keys it for
//! idempotency ([`request_sha256`]) and writes the response ([`response`], [`rejected`]). The design is
//! `docs/designs/observable-evidence.md`.

use serde::Deserialize;
use serde_json::{Value, json};

/// The protocol this build speaks.
pub const PROTOCOL: &str = "acquisition/1";

/// The sources the contract names.
const SOURCES: [&str; 9] = [
    "gmail",
    "google_chat",
    "google_meet",
    "google_calendar",
    "google_drive",
    "jira",
    "confluence",
    "git_host",
    "manual",
];

/// The sources Motus acquires from today.
const SUPPORTED: [&str; 1] = ["gmail"];

/// The actions the contract names.
const ACTIONS: [&str; 8] = [
    "navigate",
    "search",
    "open",
    "read",
    "scroll",
    "select_text",
    "screenshot",
    "download",
];

/// One request, as the contract shapes it.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Request {
    pub protocol_version: String,
    pub request_id: String,
    pub investigation_id: String,
    pub source: String,
    pub objective: String,
    pub natural_language_instruction: String,
    pub time_range: TimeRange,
    #[serde(default)]
    pub filters: Option<Filters>,
    pub allowed_actions: Vec<String>,
    pub execution_limits: Limits,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TimeRange {
    pub from: String,
    pub to: String,
    pub basis: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Filters {
    #[serde(default)]
    pub participants: Option<Vec<String>>,
    #[serde(default)]
    pub projects: Option<Vec<String>>,
    #[serde(default)]
    pub keywords: Option<Vec<String>>,
    #[serde(default)]
    pub locators: Option<Vec<String>>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Limits {
    pub max_duration_seconds: u64,
    pub max_items: u64,
    pub max_bytes: u64,
    pub max_screenshots: u64,
}

/// Why a request is not taken: a code, the field at fault as a JSON pointer when one is, and words.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fault {
    pub code: &'static str,
    pub field: Option<String>,
    pub message: String,
}

fn fault(code: &'static str, field: &str, message: impl Into<String>) -> Fault {
    Fault {
        code,
        field: (!field.is_empty()).then(|| field.to_owned()),
        message: message.into(),
    }
}

fn invalid(field: &str, message: impl Into<String>) -> Fault {
    fault("request_invalid", field, message)
}

/// Whether `text` is a UUID in the contract's pattern (8-4-4-4-12 hexadecimal digits).
fn is_uuid(text: &str) -> bool {
    let groups: Vec<&str> = text.split('-').collect();
    groups.len() == 5
        && groups
            .iter()
            .zip([8, 4, 4, 4, 12])
            .all(|(group, len)| group.len() == len && group.bytes().all(|b| b.is_ascii_hexdigit()))
}

fn length(field: &str, text: &str, least: usize, most: usize) -> Result<(), Fault> {
    let n = text.chars().count();
    if n < least || n > most {
        return Err(invalid(
            field,
            format!("{least} to {most} characters, not {n}"),
        ));
    }
    Ok(())
}

fn within(field: &str, n: u64, least: u64, most: u64) -> Result<(), Fault> {
    if n < least || n > most {
        return Err(invalid(field, format!("{least} to {most}, not {n}")));
    }
    Ok(())
}

/// Reads a request by the contract's rules: what the schema `request.v1` accepts, this accepts.
pub fn parse(value: &Value) -> Result<Request, Fault> {
    let request: Request =
        serde_json::from_value(value.clone()).map_err(|e| invalid("", e.to_string()))?;
    if request.protocol_version != PROTOCOL {
        return Err(invalid("/protocol_version", format!("only {PROTOCOL}")));
    }
    if !is_uuid(&request.request_id) {
        return Err(invalid("/request_id", "not a UUID"));
    }
    length("/investigation_id", &request.investigation_id, 1, 128)?;
    if !SOURCES.contains(&request.source.as_str()) {
        return Err(invalid("/source", format!("one of {}", SOURCES.join(", "))));
    }
    length("/objective", &request.objective, 1, 500)?;
    length(
        "/natural_language_instruction",
        &request.natural_language_instruction,
        1,
        4000,
    )?;
    for (field, text) in [
        ("/time_range/from", &request.time_range.from),
        ("/time_range/to", &request.time_range.to),
    ] {
        if parse_time(text).is_none() {
            return Err(invalid(field, "not an RFC 3339 time with a zone"));
        }
    }
    if !["event", "source_activity"].contains(&request.time_range.basis.as_str()) {
        return Err(invalid("/time_range/basis", "event or source_activity"));
    }
    let filters = request.filters.clone().unwrap_or_default();
    for (name, list) in [
        ("participants", &filters.participants),
        ("projects", &filters.projects),
        ("keywords", &filters.keywords),
        ("locators", &filters.locators),
    ] {
        let list = list.as_deref().unwrap_or_default();
        if list.len() > 100 {
            return Err(invalid(&format!("/filters/{name}"), "at most 100 items"));
        }
        for (i, item) in list.iter().enumerate() {
            length(&format!("/filters/{name}/{i}"), item, 1, 300)?;
        }
    }
    if request.allowed_actions.is_empty() {
        return Err(invalid("/allowed_actions", "at least one action"));
    }
    for (i, action) in request.allowed_actions.iter().enumerate() {
        if !ACTIONS.contains(&action.as_str()) {
            return Err(invalid(
                &format!("/allowed_actions/{i}"),
                format!("one of {}", ACTIONS.join(", ")),
            ));
        }
        if request.allowed_actions[..i].contains(action) {
            return Err(invalid(&format!("/allowed_actions/{i}"), "named twice"));
        }
    }
    let limits = &request.execution_limits;
    within(
        "/execution_limits/max_duration_seconds",
        limits.max_duration_seconds,
        1,
        7200,
    )?;
    within("/execution_limits/max_items", limits.max_items, 1, 1000)?;
    within(
        "/execution_limits/max_bytes",
        limits.max_bytes,
        1,
        1_073_741_824,
    )?;
    within(
        "/execution_limits/max_screenshots",
        limits.max_screenshots,
        0,
        500,
    )?;
    Ok(request)
}

/// Motus's own refusals of a request the contract accepts.
pub fn admit(request: &Request) -> Result<(), Fault> {
    if !SUPPORTED.contains(&request.source.as_str()) {
        return Err(fault(
            "source_not_supported",
            "/source",
            format!("Motus acquires from {} today", SUPPORTED.join(", ")),
        ));
    }
    if let Some(i) = request.allowed_actions.iter().position(|a| a == "download") {
        return Err(fault(
            "action_not_allowed",
            &format!("/allowed_actions/{i}"),
            "Motus does not download",
        ));
    }
    let from = parse_time(&request.time_range.from);
    let to = parse_time(&request.time_range.to);
    if from > to {
        return Err(fault(
            "time_range_reversed",
            "/time_range",
            "from is after to",
        ));
    }
    Ok(())
}

/// The SHA-256, in lowercase hex, of the request as JSON with every object's keys in order and no
/// spaces: the same request sent twice hashes the same whatever order its keys came in.
pub fn request_sha256(value: &Value) -> String {
    let mut text = String::new();
    canonical(value, &mut text);
    win32::sha256_hex(text.as_bytes())
}

fn canonical(value: &Value, out: &mut String) {
    match value {
        Value::Object(map) => {
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort();
            out.push('{');
            for (i, key) in keys.into_iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                out.push_str(&Value::String(key.clone()).to_string());
                out.push(':');
                canonical(&map[key], out);
            }
            out.push('}');
        }
        Value::Array(items) => {
            out.push('[');
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                canonical(item, out);
            }
            out.push(']');
        }
        other => out.push_str(&other.to_string()),
    }
}

/// Days from 1970-01-01 to a date of the proleptic Gregorian calendar.
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let yoe = year - era * 400;
    let mp = (month + 9) % 12;
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// The date of a day counted from 1970-01-01: (year, month, day).
pub(crate) fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    (
        if month <= 2 {
            yoe + era * 400 + 1
        } else {
            yoe + era * 400
        },
        month,
        day,
    )
}

fn days_in_month(year: i64, month: i64) -> i64 {
    match month {
        2 if (year % 4 == 0 && year % 100 != 0) || year % 400 == 0 => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

/// An RFC 3339 time with a zone (`2026-12-04T03:00:00Z`, `2026-12-04T00:00:00.5-03:00`), as
/// milliseconds since 1970 in UTC. A leap second (`:60`) is not taken.
pub fn parse_time(text: &str) -> Option<i64> {
    let bytes = text.as_bytes();
    let digits = |from: usize, len: usize| -> Option<i64> {
        let part = bytes.get(from..from + len)?;
        part.iter()
            .all(u8::is_ascii_digit)
            .then(|| part.iter().fold(0, |n, b| n * 10 + i64::from(b - b'0')))
    };
    let at = |i: usize, c: u8| bytes.get(i) == Some(&c);
    if !(at(4, b'-') && at(7, b'-') && at(10, b'T') && at(13, b':') && at(16, b':')) {
        return None;
    }
    let (year, month, day) = (digits(0, 4)?, digits(5, 2)?, digits(8, 2)?);
    let (hour, minute, second) = (digits(11, 2)?, digits(14, 2)?, digits(17, 2)?);
    if !(1..=12).contains(&month)
        || day < 1
        || day > days_in_month(year, month)
        || hour > 23
        || minute > 59
        || second > 59
    {
        return None;
    }
    let mut i = 19;
    let mut millis = 0;
    if at(i, b'.') {
        let start = i + 1;
        let mut end = start;
        while bytes.get(end).is_some_and(u8::is_ascii_digit) {
            end += 1;
        }
        if end == start {
            return None;
        }
        let first: Vec<i64> = bytes[start..end.min(start + 3)]
            .iter()
            .map(|b| i64::from(b - b'0'))
            .collect();
        millis = first
            .iter()
            .chain(std::iter::repeat(&0))
            .take(3)
            .fold(0, |n, d| n * 10 + d);
        i = end;
    }
    let offset_minutes = match bytes.get(i) {
        Some(b'Z') if i + 1 == bytes.len() => 0,
        Some(sign @ (b'+' | b'-')) if i + 6 == bytes.len() && at(i + 3, b':') => {
            let (h, m) = (digits(i + 1, 2)?, digits(i + 4, 2)?);
            if h > 23 || m > 59 {
                return None;
            }
            if *sign == b'+' {
                h * 60 + m
            } else {
                -(h * 60 + m)
            }
        }
        _ => return None,
    };
    let seconds = days_from_civil(year, month, day) * 86_400 + hour * 3600 + minute * 60 + second
        - offset_minutes * 60;
    Some(seconds * 1000 + millis)
}

/// Milliseconds since 1970 as an RFC 3339 time in UTC, to the second.
pub fn format_time(ms: i64) -> String {
    let seconds = ms.div_euclid(1000);
    let (year, month, day) = civil_from_days(seconds.div_euclid(86_400));
    let rest = seconds.rem_euclid(86_400);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
        rest / 3600,
        rest % 3600 / 60,
        rest % 60
    )
}

/// The response to a request that was not taken.
pub fn rejected(request_id: Option<&str>, fault: &Fault) -> Value {
    let mut error = json!({ "code": fault.code, "message": fault.message });
    if let Some(field) = &fault.field {
        error["field"] = json!(field);
    }
    json!({
        "protocol_version": PROTOCOL,
        "request_id": request_id.filter(|id| is_uuid(id)),
        "status": "rejected",
        "errors": [error],
        "limitations": [],
    })
}

/// An execution as the operations store holds it.
#[derive(Debug, Clone)]
pub struct Execution<'a> {
    pub request_id: &'a str,
    pub execution_id: &'a str,
    /// The operation's state (`running`, `completed`, `failed`, `interrupted`, `cancelled`).
    pub state: &'a str,
    /// The operation's code, once it ended.
    pub code: Option<&'a str>,
    pub created_ms: i64,
    pub updated_ms: i64,
    pub records_total: usize,
    /// The execution's own limitations (`{code, detail?}`): what it could not acquire, or that its
    /// records were delivered or expired.
    pub limitations: Vec<Value>,
}

/// A code as the contract writes one (snake case, at most 64 characters), else `ended`.
fn as_code(text: &str) -> &str {
    let fits = text.len() <= 64
        && text.bytes().next().is_some_and(|b| b.is_ascii_lowercase())
        && text
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_');
    if fits { text } else { "ended" }
}

/// The contract's status of an execution.
pub fn status_of(state: &str, code: Option<&str>, records: usize) -> &'static str {
    match (state, code) {
        ("running", _) => "executing",
        ("completed", _) => "completed",
        ("failed", _) if records > 0 => "partial",
        ("failed", _) => "failed",
        ("interrupted", Some("queued")) => "accepted",
        ("interrupted", Some("needs_person")) => "waiting_for_person",
        ("interrupted", _) => "paused",
        ("cancelled", _) => "cancelled",
        _ => "failed",
    }
}

/// The response for an execution, without records.
pub fn response(execution: &Execution<'_>) -> Value {
    let mut status = status_of(execution.state, execution.code, execution.records_total);
    // Completed with something it could not acquire: partial. A delivery is not such a thing.
    // Marked read is something the execution did, not something it missed.
    let missing = execution.limitations.iter().any(|l| {
        !matches!(
            l["code"].as_str(),
            Some("delivered" | "expired" | "opening_marks_read")
        )
    });
    if status == "completed" && missing {
        status = "partial";
    }
    let ended = matches!(status, "completed" | "partial" | "failed" | "cancelled");
    let started = format_time(execution.created_ms);
    // Waiting its turn, it has not started: its one transition is being accepted.
    let first = if status == "accepted" {
        "accepted"
    } else {
        "executing"
    };
    let mut transitions = vec![json!({ "status": first, "at": started, "cause": "submitted" })];
    if status != first {
        transitions.push(json!({
            "status": status,
            "at": format_time(execution.updated_ms),
            "cause": as_code(execution.code.unwrap_or("ended")),
        }));
    }
    let errors: Vec<Value> = match (status, execution.code) {
        ("failed", code) => vec![json!({ "code": as_code(code.unwrap_or("failed")) })],
        _ => Vec::new(),
    };
    let mut limitations: Vec<Value> = match (status, execution.state, execution.code) {
        ("partial", "failed", code) => vec![json!({ "code": as_code(code.unwrap_or("partial")) })],
        _ => Vec::new(),
    };
    limitations.extend(execution.limitations.iter().cloned());
    json!({
        "protocol_version": PROTOCOL,
        "request_id": execution.request_id,
        "execution_id": execution.execution_id,
        "status": status,
        "records_total": execution.records_total,
        "errors": errors,
        "limitations": limitations,
        "transitions": transitions,
        "started_at": if status == "accepted" { Value::Null } else { json!(started) },
        "completed_at": if ended { json!(format_time(execution.updated_ms)) } else { Value::Null },
    })
}

// ---- The spool: what an execution read and the records it built ----------------------------------

/// The most lines one reading keeps, and the most segments a record joins.
const READING_LINES_MOST: usize = 5000;
const SEGMENTS_MOST: usize = 50;

/// The codes `evidence_limit` takes: why some evidence could not be acquired.
pub const LIMIT_CODES: [&str; 7] = [
    "page_not_loaded",
    "attachment_not_acquired",
    "transcript_not_shown",
    "item_not_found",
    "content_collapsed",
    "results_cut",
    "other",
];

/// The folder of one execution under Motus's data folder: `readings/` (every text the execution read,
/// line by line), `records/` (the evidence records built from them), `out/` (the hand-off folder for
/// artifacts) and `meta.json`. Files are written under a temporary name and renamed.
#[derive(Debug, Clone)]
pub struct Spool {
    dir: std::path::PathBuf,
    meta: Value,
}

/// One text an execution read: from a window's map (`windows_inspect`) or its picture (`screen_text`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reading {
    pub tool: &'static str,
    /// Where the text was: the browser's address bar when the map showed one, else the window's title.
    pub locator: String,
    pub lines: Vec<String>,
    /// Whether the reading stopped before the window's whole text (a cap of the reader).
    pub cut: bool,
}

fn write_atomic(path: &std::path::Path, bytes: &[u8]) -> std::io::Result<()> {
    let temporary = path.with_extension("tmp");
    std::fs::write(&temporary, bytes)?;
    std::fs::rename(&temporary, path)
}

fn spool_fault(code: &'static str, message: impl Into<String>) -> Fault {
    Fault {
        code,
        field: None,
        message: message.into(),
    }
}

/// A UUID of version 4 from 16 random bytes in hex (`crate::desktop::new_id`).
fn uuid_v4(hex: &str) -> String {
    let mut digits: Vec<char> = hex
        .chars()
        .filter(char::is_ascii_hexdigit)
        .take(32)
        .collect();
    digits.resize(32, '0');
    digits[12] = '4';
    digits[16] = ['8', '9', 'a', 'b'][digits[16].to_digit(16).unwrap_or(0) as usize % 4];
    let text: String = digits.into_iter().collect();
    format!(
        "{}-{}-{}-{}-{}",
        &text[..8],
        &text[8..12],
        &text[12..16],
        &text[16..20],
        &text[20..]
    )
}

impl Spool {
    /// The spool of a new execution, under `root` (`<home>/acquisitions`).
    /// `origins` are where the execution may act (`origins_of`, or a test fixture's); `mark_read` is
    /// whether this machine lets an acquisition open a message (`acquisition.mark_read`).
    pub fn create(
        root: &std::path::Path,
        request: &Request,
        request_id: &str,
        execution_id: &str,
        origins: &[String],
        mark_read: bool,
    ) -> std::io::Result<Self> {
        let may_open = mark_read && request.allowed_actions.iter().any(|a| a == "open");
        let dir = root.join(execution_id);
        for part in ["readings", "records", "out"] {
            std::fs::create_dir_all(dir.join(part))?;
        }
        let query =
            if request.source == "gmail" && request.allowed_actions.iter().any(|a| a == "search") {
                gmail_query(request)
            } else {
                String::new()
            };
        let meta = json!({
            "request_id": request_id,
            "execution_id": execution_id,
            "source": request.source,
            "max_items": request.execution_limits.max_items,
            "max_bytes": request.execution_limits.max_bytes,
            "origins": origins,
            "query": query,
            // Which word lists judged this execution's clicks (`CHANGING_WORDS` and the rest).
            "words_version": WORDS_VERSION,
            "may_open": may_open,
        });
        write_atomic(&dir.join("meta.json"), meta.to_string().as_bytes())?;
        Ok(Self { dir, meta })
    }

    /// The spool of an execution, if it has one.
    pub fn open(root: &std::path::Path, execution_id: &str) -> Option<Self> {
        let dir = root.join(execution_id);
        let meta =
            serde_json::from_str(&std::fs::read_to_string(dir.join("meta.json")).ok()?).ok()?;
        Some(Self { dir, meta })
    }

    /// The hand-off folder of this execution.
    pub fn handoff_dir(&self) -> std::path::PathBuf {
        self.dir.join("out")
    }

    fn names(&self, part: &str) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(self.dir.join(part))
            .into_iter()
            .flatten()
            .filter_map(Result::ok)
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .filter(|name| name.ends_with(".json"))
            .collect();
        names.sort();
        names
    }

    /// Keeps a reading and answers its id (`r1`, `r2`, ...). Lines that carry the shape of a
    /// credential are kept as `[redacted]`; the answer says how many.
    pub fn read(&self, reading: &Reading, at_ms: i64) -> std::io::Result<(String, usize)> {
        let mut redacted = 0;
        let lines: Vec<String> = reading
            .lines
            .iter()
            .take(READING_LINES_MOST)
            .map(|line| {
                if crate::tools::holds_a_secret(line) {
                    redacted += 1;
                    "[redacted]".to_owned()
                } else {
                    line.clone()
                }
            })
            .collect();
        let cut = reading.cut || reading.lines.len() > READING_LINES_MOST;
        let id = format!("r{}", self.names("readings").len() + 1);
        let body = json!({ "id": id, "tool": reading.tool, "at_ms": at_ms, "locator": reading.locator,
            "lines": lines, "cut": cut, "redacted": redacted });
        write_atomic(
            &self.dir.join("readings").join(format!("{id}.json")),
            body.to_string().as_bytes(),
        )?;
        Ok((id, redacted))
    }

    fn reading(&self, id: &str) -> Option<Value> {
        if !id.starts_with('r') || !id[1..].bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        serde_json::from_str(
            &std::fs::read_to_string(self.dir.join("readings").join(format!("{id}.json"))).ok()?,
        )
        .ok()
    }

    /// How many records the execution kept.
    pub fn records_total(&self) -> usize {
        self.names("records").len()
    }

    /// A page of the records, in the order they were made.
    pub fn records(&self, from: usize, limit: usize) -> Vec<Value> {
        self.names("records")
            .iter()
            .skip(from)
            .take(limit)
            .filter_map(|name| std::fs::read_to_string(self.dir.join("records").join(name)).ok())
            .filter_map(|text| serde_json::from_str(&text).ok())
            .collect()
    }

    /// The execution's own limitations (`evidence_limit`), as the response lists them.
    pub fn limitations(&self) -> Vec<Value> {
        std::fs::read_to_string(self.dir.join("limitations.json"))
            .ok()
            .and_then(|text| serde_json::from_str::<Vec<Value>>(&text).ok())
            .unwrap_or_default()
    }

    /// `evidence_limit`: why some evidence could not be acquired, by a code of [`LIMIT_CODES`].
    pub fn limit(&self, code: &str) -> Result<usize, Fault> {
        let Some(code) = LIMIT_CODES.iter().find(|c| **c == code) else {
            return Err(spool_fault(
                "invalid",
                format!("code is one of {}", LIMIT_CODES.join(", ")),
            ));
        };
        self.note(code, None)
    }

    /// Adds a limitation of Motus's own (`left_origin`), once per code.
    fn note(&self, code: &str, detail: Option<&str>) -> Result<usize, Fault> {
        let mut all = self.limitations();
        if !all.iter().any(|l| l["code"] == code) {
            let mut row = json!({ "code": code });
            if let Some(detail) = detail {
                row["detail"] = json!(detail);
            }
            all.push(row);
        }
        write_atomic(
            &self.dir.join("limitations.json"),
            Value::Array(all.clone()).to_string().as_bytes(),
        )
        .map_err(|e| spool_fault("spool_failed", e.to_string()))?;
        Ok(all.len())
    }

    /// Where this execution may act, and the query it may type.
    pub fn origins(&self) -> Vec<String> {
        self.meta["origins"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|o| o.as_str().map(str::to_owned))
            .collect()
    }

    pub fn query(&self) -> &str {
        self.meta["query"].as_str().unwrap_or_default()
    }

    /// `evidence_add`: a record whose text is lines of readings this execution kept, copied, never
    /// written by the model. The model may name what it read off the screen beside the text (title,
    /// author, participants, event_at, related_entities, project_context): each one it gives is
    /// listed in `derived_fields`. The same segments twice answer the same record.
    pub fn add(&self, arguments: &Value, now_ms: i64) -> Result<Value, Fault> {
        let Some(segments) = arguments["segments"]
            .as_array()
            .filter(|s| !s.is_empty() && s.len() <= SEGMENTS_MOST)
        else {
            return Err(spool_fault(
                "invalid",
                format!("segments is 1 to {SEGMENTS_MOST} items"),
            ));
        };
        let mut lines: Vec<String> = Vec::new();
        let mut steps: Vec<String> = Vec::new();
        let mut limitations: Vec<String> = Vec::new();
        let mut first: Option<Value> = None;
        let mut ocr = false;
        for segment in segments {
            let (Some(id), Some(from), Some(to)) = (
                segment["reading_id"].as_str(),
                segment["from_line"].as_u64(),
                segment["to_line"].as_u64(),
            ) else {
                return Err(spool_fault(
                    "invalid",
                    "a segment is reading_id, from_line and to_line",
                ));
            };
            let Some(reading) = self.reading(id) else {
                return Err(spool_fault(
                    "reading_unknown",
                    format!("no reading {id} in this execution"),
                ));
            };
            let kept = reading["lines"].as_array().map_or(0, Vec::len);
            let (Ok(from), Ok(to)) = (usize::try_from(from), usize::try_from(to)) else {
                return Err(spool_fault("invalid", "a line number is too large"));
            };
            if from > to || to >= kept {
                return Err(spool_fault(
                    "line_out_of_range",
                    format!("reading {id} has lines 0 to {}", kept.saturating_sub(1)),
                ));
            }
            let mut redacted = false;
            for line in &reading["lines"].as_array().expect("lines")[from..=to] {
                let line = line.as_str().unwrap_or_default();
                redacted |= line == "[redacted]";
                lines.push(line.to_owned());
            }
            if redacted {
                limitations.push(format!(
                    "reading {id} had lines with the shape of a credential, kept as [redacted]"
                ));
            }
            if reading["tool"] == "screen_text" {
                ocr = true;
            }
            if reading["cut"] == true {
                limitations.push(format!(
                    "reading {id} stopped before the window's whole text"
                ));
            }
            steps.push(format!(
                "read {} ({id}), lines {from} to {to}",
                reading["tool"].as_str().unwrap_or("a window")
            ));
            first.get_or_insert(reading);
        }
        let first = first.expect("one segment at least");
        let text = lines.join("\n");
        if text.trim().is_empty() {
            return Err(spool_fault("empty_text", "the lines named hold no text"));
        }
        if ocr {
            limitations
                .push("recognised by OCR from the screen's pixels; may contain errors".into());
        }
        limitations.dedup();
        let key = win32::sha256_hex(
            format!("{}\n{}", first["locator"], Value::Array(segments.clone())).as_bytes(),
        );
        if let Some(name) = self
            .names("records")
            .into_iter()
            .find(|name| name.contains(&key[..16]))
        {
            return std::fs::read_to_string(self.dir.join("records").join(name))
                .ok()
                .and_then(|text| serde_json::from_str(&text).ok())
                .ok_or_else(|| spool_fault("spool_failed", "a kept record could not be read"));
        }
        let max_items =
            usize::try_from(self.meta["max_items"].as_u64().unwrap_or(1)).unwrap_or(usize::MAX);
        let made = self.records_total();
        if made >= max_items {
            return Err(spool_fault(
                "max_items_reached",
                format!("the request allows {max_items} records"),
            ));
        }
        let mut derived: Vec<&str> = Vec::new();
        let mut record = json!({
            "protocol_version": PROTOCOL,
            "evidence_id": uuid_v4(&crate::desktop::new_id()),
            "request_id": self.meta["request_id"],
            "execution_id": self.meta["execution_id"],
            "source": self.meta["source"],
            "source_locator": first["locator"].as_str().filter(|l| !l.is_empty()).unwrap_or("(no locator shown)").chars().take(2000).collect::<String>(),
            "event_at": Value::Null,
            "acquired_at": format_time(first["at_ms"].as_i64().unwrap_or(now_ms)),
            "content": { "kind": "text", "text": text, "media_type": "text/plain" },
            "content_sha256": win32::sha256_hex(text.as_bytes()),
            "acquisition_method": if ocr { "ui_ocr" } else { "ui_text_selection" },
            "provenance": { "acquirer": "motus", "acquirer_version": env!("CARGO_PKG_VERSION"), "steps": steps },
            "sensitivity": "unknown",
            "completeness": if limitations.is_empty() { "complete" } else { "partial" },
            "limitations": limitations,
        });
        let text_field = |name: &str, most: usize| -> Result<Option<String>, Fault> {
            match &arguments[name] {
                Value::Null => Ok(None),
                Value::String(s) if !s.trim().is_empty() && s.chars().count() <= most => {
                    Ok(Some(s.clone()))
                }
                _ => Err(spool_fault(
                    "invalid",
                    format!("{name} is a text of 1 to {most} characters"),
                )),
            }
        };
        let person = |value: &Value| -> Result<Value, Fault> {
            let name = value["display_name"]
                .as_str()
                .filter(|n| !n.trim().is_empty() && n.chars().count() <= 200);
            let address = &value["address"];
            match (name, address) {
                (Some(name), Value::Null) => Ok(json!({ "display_name": name })),
                (Some(name), Value::String(a)) if a.chars().count() <= 320 => {
                    Ok(json!({ "display_name": name, "address": a }))
                }
                _ => Err(spool_fault(
                    "invalid",
                    "a person is display_name (1 to 200 characters) and an optional address",
                )),
            }
        };
        if let Some(title) = text_field("title", 500)? {
            record["title"] = json!(title);
            derived.push("title");
        }
        if let Some(context) = text_field("project_context", 300)? {
            record["project_context"] = json!(context);
            derived.push("project_context");
        }
        if !arguments["author"].is_null() {
            record["author"] = person(&arguments["author"])?;
            derived.push("author");
        }
        if let Some(list) = arguments["participants"].as_array() {
            record["participants"] = Value::Array(
                list.iter()
                    .take(500)
                    .map(person)
                    .collect::<Result<_, _>>()?,
            );
            derived.push("participants");
        }
        if let Some(at) = arguments["event_at"].as_str() {
            let Some(ms) = parse_time(at) else {
                return Err(spool_fault(
                    "invalid",
                    "event_at is an RFC 3339 time with a zone",
                ));
            };
            record["event_at"] = json!(format_time(ms));
            derived.push("event_at");
        }
        if let Some(list) = arguments["related_entities"].as_array() {
            const KINDS: [&str; 7] = [
                "jira_issue",
                "repository",
                "person",
                "project",
                "document",
                "meeting",
                "other",
            ];
            let entities: Result<Vec<Value>, Fault> = list
                .iter()
                .take(500)
                .map(|e| match (e["kind"].as_str(), e["value"].as_str()) {
                    (Some(kind), Some(value))
                        if KINDS.contains(&kind)
                            && !value.is_empty()
                            && value.chars().count() <= 300 =>
                    {
                        Ok(json!({ "kind": kind, "value": value }))
                    }
                    _ => Err(spool_fault(
                        "invalid",
                        format!("an entity is a kind of {} and a value", KINDS.join(", ")),
                    )),
                })
                .collect();
            record["related_entities"] = Value::Array(entities?);
            derived.push("related_entities");
        }
        if !derived.is_empty() {
            record["derived_fields"] = json!(derived);
        }
        let name = format!("{:05}-{}.json", made + 1, &key[..16]);
        write_atomic(
            &self.dir.join("records").join(name),
            record.to_string().as_bytes(),
        )
        .map_err(|e| spool_fault("spool_failed", e.to_string()))?;
        Ok(record)
    }

    /// Deletes what the spool holds once the requester confirmed it took the records: the readings,
    /// the records and the hand-off folder go; `meta.json` keeps the count and a `delivered`
    /// limitation, so the response still says what happened. Asked twice, it changes nothing.
    pub fn deliver(&mut self) -> std::io::Result<()> {
        self.close(
            "delivered",
            "the requester confirmed delivery; Motus's copy is deleted",
        )
    }

    /// Deletes what the spool holds when the requester never confirmed delivery within
    /// `acquisition.spool_days` of the end, as [`Spool::deliver`] does, with an `expired` limitation.
    /// A spool already delivered or expired is left as it is.
    pub fn expire(&mut self, days: u32) -> std::io::Result<()> {
        self.close(
            "expired",
            &format!(
                "no delivery was confirmed within {days} days of the end; Motus's copy is deleted"
            ),
        )
    }

    /// Whether the spool's content is gone (delivered or expired): a paused acquisition whose spool
    /// is closed cannot be taken up again.
    pub fn closed(&self) -> bool {
        self.meta["delivered"] == true || self.meta["expired"] == true
    }

    fn close(&mut self, code: &str, detail: &str) -> std::io::Result<()> {
        if self.closed() {
            return Ok(());
        }
        self.meta["records_total"] = json!(self.records_total());
        let mut limitations = self.limitations();
        limitations.push(json!({ "code": code, "detail": detail }));
        for part in ["readings", "records", "out"] {
            match std::fs::remove_dir_all(self.dir.join(part)) {
                Err(error) if error.kind() != std::io::ErrorKind::NotFound => return Err(error),
                _ => {}
            }
        }
        write_atomic(
            &self.dir.join("limitations.json"),
            Value::Array(limitations).to_string().as_bytes(),
        )?;
        self.meta[code] = json!(true);
        write_atomic(
            &self.dir.join("meta.json"),
            self.meta.to_string().as_bytes(),
        )
    }

    /// How many records the execution made, the delivered ones included.
    pub fn records_made(&self) -> usize {
        self.meta["records_total"]
            .as_u64()
            .and_then(|n| usize::try_from(n).ok())
            .unwrap_or_else(|| self.records_total())
    }
}

/// The lines of a window's map, as a reading keeps them: each accessibility element's name, then its
/// value when it differs, in the order the map lists them; then each classic control's text. Each
/// element is told the line its name is on (`line`). The locator is the browser's address bar when
/// the map shows one (an edit whose value starts with `http`), else the window's title.
pub fn map_reading(report: &mut Value) -> Reading {
    let mut lines: Vec<String> = Vec::new();
    let mut address: Option<String> = None;
    for element in report["elements"].as_array_mut().into_iter().flatten() {
        let name = element["name"]
            .as_str()
            .unwrap_or_default()
            .trim()
            .to_owned();
        let value = element["value"]
            .as_str()
            .unwrap_or_default()
            .trim()
            .to_owned();
        if element["kind"] == "edit" && value.starts_with("http") && address.is_none() {
            address = Some(value.clone());
        }
        if !name.is_empty() {
            element["line"] = json!(lines.len());
            lines.push(name.clone());
        }
        if !value.is_empty() && value != name {
            element["value_line"] = json!(lines.len());
            lines.push(value);
        }
    }
    for control in report["controls"].as_array_mut().into_iter().flatten() {
        if let Some(text) = control["text"]
            .as_str()
            .map(str::trim)
            .filter(|t| !t.is_empty())
            .map(str::to_owned)
        {
            control["line"] = json!(lines.len());
            lines.push(text);
        }
    }
    let title = report["window"]["title"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    Reading {
        tool: "windows_inspect",
        locator: address.unwrap_or(title),
        lines,
        cut: report["truncated"] == true || report["elements_truncated"] == true,
    }
}

/// The lines of a window's picture read as text (`screen_capture` with `read_text`); each line is
/// told its number (`n`).
pub fn text_reading(report: &mut Value) -> Reading {
    let title = report["window"]["title"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    let mut lines = Vec::new();
    for (n, line) in report["text"]["lines"]
        .as_array_mut()
        .into_iter()
        .flatten()
        .enumerate()
    {
        lines.push(line["text"].as_str().unwrap_or_default().to_owned());
        line["n"] = json!(n);
    }
    Reading {
        tool: "screen_text",
        locator: title,
        lines,
        cut: report["text"]["truncated"] == true,
    }
}

/// The tools an execution's loop calls, with its spool between them and the desktop: every reading
/// is kept and given an id, and `evidence_add` / `evidence_limit` are answered from the spool.
pub struct Acquiring<'a, W> {
    pub inner: &'a W,
    pub spool: Spool,
    pub now_ms: fn() -> i64,
    /// The window the execution is bound to (the one Motus opened on the source): another window is
    /// neither read nor acted on (`window_not_in_scope`). `None` only in tests of the loop alone.
    pub window: Option<i64>,
    /// The window in front now: pointer and keys go only while the bound window is in front.
    pub front: fn() -> Option<i64>,
    /// What keeps the desktop from Motus now (`Desktop::pause_code`): checked before every step, a
    /// reading too, so the execution pauses on the person's input instead of reading on.
    pub pause: &'a (dyn Fn() -> Option<&'static str> + Sync),
}

/// The tools that send input to whatever window is in front.
const INPUT_TOOLS: [&str; 6] = [
    "mouse_click",
    "mouse_double_click",
    "mouse_scroll",
    "mouse_drag",
    "keyboard_press_keys",
    "keyboard_type_text",
];

impl<W> Acquiring<'_, W> {
    /// The answer when the window just read asks the person to sign in (design 4.4, waiting for a
    /// person): a field whose value Windows withholds (a password) or an address on the source's
    /// sign-in origins. The run then ends `interrupted` with `needs_person`, and the person resumes it.
    fn sign_in(&self, report: &Value, address: &str) -> Option<Value> {
        let password = report["elements"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|e| e["value_withheld"] == true);
        let source = self.spool.meta["source"].as_str().unwrap_or_default();
        let sign_in_page = on_origin(address, &sign_in_origins_of(source));
        (password || sign_in_page).then(|| {
            json!({ "status": "refused", "code": "needs_person",
                "detail": "the window asks the person to sign in; nothing of it is kept and the acquisition waits for the person" })
        })
    }

    /// The refusal of a call outside the bound window: one that names another window, or input while
    /// another window is in front (a link that opened a new window, a dialog, the person's own).
    fn out_of_scope(&self, tool: &str, arguments: &Value) -> Option<Value> {
        let bound = self.window?;
        let named = arguments["window"]
            .as_i64()
            .or_else(|| arguments["window_id"].as_i64());
        if named.is_some_and(|named| named != bound) {
            return Some(json!({ "status": "refused", "code": "window_not_in_scope",
                "detail": "this acquisition reads and acts only in the window Motus opened on the source" }));
        }
        // A picture of the whole screen would hold the person's other windows.
        if tool.starts_with("screen_") && named.is_none() {
            return Some(json!({ "status": "refused", "code": "window_not_in_scope",
                "detail": "an acquisition reads the screen only through the source's window: give window" }));
        }
        if INPUT_TOOLS.contains(&tool) && (self.front)() != Some(bound) {
            let _ = self.note(
                "left_window",
                Some("another window came in front of the source's; Motus sent nothing to it"),
            );
            return Some(json!({ "status": "refused", "code": "window_not_in_scope",
                "detail": "another window is in front of the source's window; nothing was sent" }));
        }
        None
    }

    fn note(&self, code: &str, detail: Option<&str>) -> Result<usize, Fault> {
        self.spool.note(code, detail)
    }
}

impl<W: crate::agent::World + Sync> crate::agent::World for Acquiring<'_, W> {
    fn machine(&self) -> Option<String> {
        self.inner.machine()
    }

    async fn call(&self, tool: &'static str, arguments: Value) -> Value {
        let refused = |fault: Fault| json!({ "status": "refused", "code": fault.code, "detail": fault.message });
        let keep =
            |report: &mut Value, reading: Reading| match self.spool.read(&reading, (self.now_ms)())
            {
                Ok((id, redacted)) => {
                    report["reading_id"] = json!(id);
                    report["reading_lines"] = json!(reading.lines.len());
                    if redacted > 0 {
                        report["reading_redacted_lines"] = json!(redacted);
                    }
                }
                Err(error) => report["reading_error"] = json!(error.to_string()),
            };
        if !matches!(tool, "evidence_add" | "evidence_limit")
            && let Some(code) = (self.pause)()
        {
            return json!({ "status": "refused", "code": code, "detail": "the desktop is the person's now: the acquisition pauses" });
        }
        if let Some(refusal) = self.out_of_scope(tool, &arguments) {
            return refusal;
        }
        match tool {
            // Only the bound window is listed: the titles of the person's other windows go nowhere.
            "windows_list" if self.window.is_some() => {
                let mut report = self.inner.call(tool, arguments).await;
                if let Some(rows) = report["windows"].as_array_mut() {
                    rows.retain(|row| row["id"].as_i64() == self.window);
                }
                for field in [
                    "foreground_window_id",
                    "foreground_process",
                    "foreground_matched_filter",
                    "foreground_note",
                ] {
                    if let Some(object) = report.as_object_mut() {
                        object.remove(field);
                    }
                }
                report
            }
            "windows_inspect" => {
                let mut report = self.inner.call(tool, arguments).await;
                if report["status"] == "completed" {
                    let reading = map_reading(&mut report);
                    // A sign-in is the person's: nothing of that window is kept, and the run waits.
                    if let Some(waiting) = self.sign_in(&report, &reading.locator) {
                        return waiting;
                    }
                    keep(&mut report, reading);
                }
                report
            }
            "screen_capture" if arguments["read_text"] == true => {
                let mut report = self.inner.call(tool, arguments).await;
                if report["status"] == "completed" && report["text"]["lines"].is_array() {
                    let reading = text_reading(&mut report);
                    keep(&mut report, reading);
                }
                report
            }
            "evidence_add" => match self.spool.add(&arguments, (self.now_ms)()) {
                Ok(record) => {
                    json!({ "status": "completed", "code": "ok", "evidence_id": record["evidence_id"],
                    "completeness": record["completeness"], "records_so_far": self.spool.records_total() })
                }
                Err(fault) => refused(fault),
            },
            "evidence_limit" => match self
                .spool
                .limit(arguments["code"].as_str().unwrap_or_default())
            {
                Ok(n) => json!({ "status": "completed", "code": "ok", "limitations": n }),
                Err(fault) => refused(fault),
            },
            // Asked by the loop before every act of an acquisition: the window's address bar, read
            // now, must be on the source's origins. Off them, Motus goes back once and says so.
            "acquisition_origin" => {
                // A click that opens a message (a row of a list or a tree) only when the request allows
                // `open` and this machine lets a message be marked read.
                if arguments["opens"] == true && self.spool.meta["may_open"] != true {
                    return json!({ "status": "refused", "code": "open_not_allowed",
                        "detail": "this acquisition may not open a message: the request does not allow open, or this machine's acquisition.mark_read is deny" });
                }
                let window = arguments["window"].clone();
                let mut report = self
                    .inner
                    .call("windows_inspect", json!({ "window": window }))
                    .await;
                if report["status"] != "completed" {
                    return report;
                }
                let address = map_reading(&mut report).locator;
                // A sign-in page is not left with alt+left: it is the person's to answer.
                if let Some(waiting) = self.sign_in(&report, &address) {
                    return waiting;
                }
                let origins = self.spool.origins();
                if on_origin(&address, &origins) {
                    if arguments["opens"] == true {
                        // Opening a message marks it read in the source: the requester is told.
                        let _ = self.spool.note(
                            "opening_marks_read",
                            Some("a message this execution opened is marked read in the source"),
                        );
                    }
                    return json!({ "status": "completed", "code": "ok" });
                }
                let back = self
                    .inner
                    .call("keyboard_press_keys", json!({ "keys": "alt+left" }))
                    .await;
                let _ = self.spool.note(
                    "left_origin",
                    Some("a page outside the source's site was reached; Motus went back"),
                );
                json!({ "status": "refused", "code": "origin_not_allowed",
                    "detail": format!("the page is not on {}; Motus pressed alt+left ({})", origins.join(", "), back["code"].as_str().unwrap_or("?")) })
            }
            // The only text an acquisition types is the query Motus built from the request.
            "keyboard_type_text"
                if arguments["text"].as_str() != Some(self.spool.query())
                    || self.spool.query().is_empty() =>
            {
                json!({ "status": "refused", "code": "text_not_allowed",
                    "detail": "an acquisition types only the search query Motus built from the request" })
            }
            _ => self.inner.call(tool, arguments).await,
        }
    }
}

/// The acquirer's brief: what it is for, and the tools it is offered. It moves through the source's
/// pages only by the acts the acquisition mode admits (links, rows, tabs, paging, the search with
/// the query Motus built, scrolling, a closed set of keys); nothing it is offered sends, deletes or
/// edits, and the loop refuses an act that would.
pub fn brief(query: &str) -> crate::agent::Brief {
    let search = if query.is_empty() {
        "There is no search for this request.".to_owned()
    } else {
        format!(
            "To search, set_text this exact query on the page's search field, then press enter: {query}"
        )
    };
    crate::agent::Brief {
        mission: format!(
            "You acquire evidence for a requester, as the request says: read the windows and keep, with \
             evidence_add, each item that answers the request as line ranges of readings (each \
             windows_inspect and screen_text answer gives a reading_id; elements carry `line`, text lines \
             carry `n`). Never write the evidence yourself: Motus copies the lines. Name what the screen \
             shows beside the item (title, author, participants, event_at, related entities) only when you \
             read it there. You may click links, rows, tabs and the paging buttons of the page, scroll, and \
             press only enter (right after the search), the arrows, pageup, pagedown, home, end, escape and \
             alt+left. Motus refuses anything that would send, delete, archive, mark or edit, and any act \
             outside the source's site. {search} When something the request wants cannot be acquired, call \
             evidence_limit with a code. Call finish when the request is answered as far as the windows \
             allow; no checks are needed."
        ),
        tools: Some(
            [
                "windows_list",
                "windows_inspect",
                "screen_text",
                "screen_changed",
                "control_click",
                "control_scroll",
                "windows_control_act",
                "keyboard_press_keys",
                "evidence_add",
                "evidence_limit",
            ]
            .map(str::to_owned)
            .to_vec(),
        ),
        output_keys: Vec::new(),
        allow_clarification: false,
    }
}

// ---- Acquisition mode: what the loop may do on a source's pages (design §4.3) --------------------

/// The version of the word lists below; a change to a list bumps it.
pub const WORDS_VERSION: u32 = 1;

/// Verbs (English, Spanish, Portuguese, accent-folded) that name an act changing something: an
/// element whose name holds one as a word is never clicked.
const CHANGING_WORDS: [&str; 78] = [
    "send",
    "reply",
    "forward",
    "delete",
    "archive",
    "mark",
    "move",
    "label",
    "snooze",
    "star",
    "mute",
    "spam",
    "unsubscribe",
    "block",
    "discard",
    "edit",
    "comment",
    "approve",
    "accept",
    "decline",
    "transition",
    "assign",
    "share",
    "create",
    "compose",
    "upload",
    "remove",
    "trash",
    "report",
    "enviar",
    "responder",
    "reenviar",
    "eliminar",
    "borrar",
    "archivar",
    "marcar",
    "mover",
    "etiquetar",
    "etiqueta",
    "posponer",
    "destacar",
    "silenciar",
    "bloquear",
    "descartar",
    "editar",
    "comentar",
    "aprobar",
    "aceptar",
    "rechazar",
    "asignar",
    "compartir",
    "crear",
    "redactar",
    "subir",
    "papelera",
    "suscripcion",
    "encaminhar",
    "excluir",
    "apagar",
    "arquivar",
    "marcador",
    "adiar",
    "estrela",
    "aprovar",
    "aceitar",
    "recusar",
    "atribuir",
    "compartilhar",
    "criar",
    "escrever",
    "carregar",
    "lixeira",
    "inscricao",
    "denunciar",
    "mudar",
    "transicao",
    "transicion",
    "novo",
];

/// Names of a button that only turns a page of results.
const PAGING_WORDS: [&str; 14] = [
    "next",
    "older",
    "newer",
    "previous",
    "back",
    "siguiente",
    "anterior",
    "mas antiguos",
    "mas recientes",
    "proximo",
    "proxima",
    "mais antigas",
    "mais recentes",
    "voltar",
];

/// Words in the name of a page's search field.
const SEARCH_WORDS: [&str; 4] = ["search", "buscar", "pesquisar", "busca"];

/// The element kinds a click may open or move to.
const CLICKABLE_KINDS: [&str; 6] = [
    "hyperlink",
    "list_item",
    "tab_item",
    "tree_item",
    "data_item",
    "header_item",
];

/// The keys the acquirer may press. `enter` only right after the search (see [`key_allowed`]).
const KEYS: [&str; 11] = [
    "enter", "up", "down", "left", "right", "pageup", "pagedown", "home", "end", "escape",
    "alt+left",
];

/// Lower case, accents folded, every other character a space.
fn fold(text: &str) -> String {
    text.chars()
        .flat_map(char::to_lowercase)
        .map(|c| match c {
            'á' | 'à' | 'â' | 'ã' | 'ä' => 'a',
            'é' | 'è' | 'ê' | 'ë' => 'e',
            'í' | 'ì' | 'î' | 'ï' => 'i',
            'ó' | 'ò' | 'ô' | 'õ' | 'ö' => 'o',
            'ú' | 'ù' | 'û' | 'ü' => 'u',
            'ç' => 'c',
            'ñ' => 'n',
            c if c.is_alphanumeric() => c,
            _ => ' ',
        })
        .collect()
}

/// Whether `name`, folded, holds `phrase` as whole words.
fn holds_words(name: &str, phrase: &str) -> bool {
    let name = format!(
        " {} ",
        fold(name).split_whitespace().collect::<Vec<_>>().join(" ")
    );
    name.contains(&format!(" {phrase} "))
}

/// The changing verb an element's name holds, if any.
fn changing_word(name: &str) -> Option<&'static str> {
    CHANGING_WORDS
        .iter()
        .copied()
        .find(|word| holds_words(name, word))
}

/// The name of a map row: an element's name, else its text.
fn row_name(row: &Value) -> &str {
    row["name"]
        .as_str()
        .or_else(|| row["text"].as_str())
        .unwrap_or("")
        .trim()
}

/// A refusal of the acquisition mode: a code and why.
pub type Refusal = (&'static str, String);

/// Whether the acquirer may click this row of a map: an element of the page (never the browser's
/// own controls) of a kind that opens or moves (a link, a row, a tab, an item of a tree), or a button
/// that only turns a page of results; never an element whose name holds a changing verb, and never
/// one with no name.
pub fn click_allowed(row: &Value) -> Result<(), Refusal> {
    let name = row_name(row);
    let kind = row["kind"].as_str().unwrap_or("other");
    if name.is_empty() {
        return Err((
            "unnamed_element",
            "an element with no name is not clicked in an acquisition".into(),
        ));
    }
    if row["in_page"] != true {
        return Err((
            "not_in_page",
            "only elements of the page are clicked, not the browser's own".into(),
        ));
    }
    let paging = kind == "button" && PAGING_WORDS.iter().any(|w| holds_words(name, w));
    if !CLICKABLE_KINDS.contains(&kind) && !paging {
        return Err((
            "kind_not_allowed",
            format!("an acquisition clicks links, rows, tabs and paging buttons, not a {kind}"),
        ));
    }
    // A row of a list names its content: a long name is the item's text, not an act.
    let content = kind != "button" && name.split_whitespace().count() > 4;
    if let Some(word) = changing_word(name).filter(|_| !content) {
        return Err((
            "changing_element",
            format!("its name holds \"{word}\": an acquisition changes nothing"),
        ));
    }
    Ok(())
}

/// Whether the acquirer may set the text of this row: an edit field of the page whose name is a
/// search field's.
pub fn set_text_allowed(row: &Value) -> Result<(), Refusal> {
    let name = row_name(row);
    if row["kind"] != "edit" || row["in_page"] != true {
        return Err((
            "not_search_field",
            "only the page's own search field takes text in an acquisition".into(),
        ));
    }
    if !SEARCH_WORDS.iter().any(|w| holds_words(name, w)) {
        return Err((
            "not_search_field",
            "this field's name is not a search field's".into(),
        ));
    }
    Ok(())
}

/// Whether the acquirer may press `keys`; `after_search` is whether the last act was the search's
/// text. Every other key (single letters, `tab`, modifier combinations) is refused: Gmail binds `e`
/// to archive and `#` to delete.
pub fn key_allowed(keys: &str, after_search: bool) -> Result<(), Refusal> {
    let keys = keys.trim().to_ascii_lowercase();
    let keys = crate::keys::known_as(&keys);
    if !KEYS.contains(&keys) {
        return Err((
            "key_not_allowed",
            format!("an acquisition presses only {}", KEYS.join(", ")),
        ));
    }
    if keys == "enter" && !after_search {
        return Err((
            "key_not_allowed",
            "enter only right after the search's text".into(),
        ));
    }
    Ok(())
}

/// The origins an execution may act on, by source; the test fixture's are given to the spool.
pub fn origins_of(source: &str) -> Vec<String> {
    match source {
        "gmail" => vec!["https://mail.google.com".to_owned()],
        _ => Vec::new(),
    }
}

/// Where a source asks the person to sign in: a page there makes the acquisition wait for the person
/// instead of going back from it.
pub fn sign_in_origins_of(source: &str) -> Vec<String> {
    match source {
        "gmail" => vec!["https://accounts.google.com".to_owned()],
        _ => Vec::new(),
    }
}

/// The origins of `source` on this machine: the one `[acquisition.origins]` names for it, else its
/// own ([`origins_of`]). A named one is a scheme (`http` or `https`), a host and an optional port,
/// with no user part, path, query or fragment (a `/` at the end is dropped); anything else is an
/// error naming the source, so a typing mistake never points an acquisition somewhere else.
pub fn origins_for(
    source: &str,
    named: &std::collections::BTreeMap<String, String>,
) -> Result<Vec<String>, String> {
    let Some(origin) = named.get(source) else {
        return Ok(origins_of(source));
    };
    let origin = origin.trim().trim_end_matches('/');
    let wrong =
        || format!("acquisition.origins.{source} is not a scheme, a host and a port: {origin:?}");
    let rest = origin
        .strip_prefix("https://")
        .or_else(|| origin.strip_prefix("http://"))
        .ok_or_else(wrong)?;
    let (host, port) = rest
        .rsplit_once(':')
        .map_or((rest, None), |(host, port)| (host, Some(port)));
    let host_ok = !host.is_empty()
        && host
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-');
    let port_ok = port.is_none_or(|port| port.parse::<u16>().is_ok_and(|n| n > 0));
    if host_ok && port_ok {
        Ok(vec![origin.to_owned()])
    } else {
        Err(wrong())
    }
}

/// The platform's AI host: the only model an acquisition's readings go to.
const PLATFORM_HOST: &str = "ai.inovacc.dev";

/// Whether `base_url` (`ai.base_url`) is the platform's: `https://` and exactly its host, with no
/// user part and no other port.
pub fn on_platform(base_url: &str) -> bool {
    let Some(rest) = base_url.strip_prefix("https://") else {
        return false;
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    authority.eq_ignore_ascii_case(PLATFORM_HOST)
        || authority.eq_ignore_ascii_case(&format!("{PLATFORM_HOST}:443"))
}

/// Whether `address` (the address bar's text) is on one of `origins`: the same scheme and host, and a
/// path or nothing after it.
pub fn on_origin(address: &str, origins: &[String]) -> bool {
    let address = address.trim();
    let address = if address.contains("://") {
        address.to_owned()
    } else {
        format!("https://{address}")
    };
    origins.iter().any(|origin| {
        address
            .strip_prefix(origin.as_str())
            .is_some_and(|rest| rest.is_empty() || rest.starts_with(['/', '?', '#']))
    })
}

/// The query Motus types in a Gmail search for a request: its time range as `after:` / `before:`
/// (dates in UTC, `before:` the day after the end), its participants as `from:` or `to:`, its
/// keywords and projects as words (quoted when they hold a space). Never written by the model.
pub fn gmail_query(request: &Request) -> String {
    let date = |ms: i64| {
        let (y, m, d) = civil_from_days(ms.div_euclid(86_400_000));
        format!("{y:04}/{m:02}/{d:02}")
    };
    let mut parts = Vec::new();
    if let Some(from) = parse_time(&request.time_range.from) {
        parts.push(format!("after:{}", date(from)));
    }
    if let Some(to) = parse_time(&request.time_range.to) {
        parts.push(format!("before:{}", date(to.saturating_add(86_400_000))));
    }
    let quoted = |w: &str| {
        let w = w.replace('"', "");
        if w.contains(' ') {
            format!("\"{w}\"")
        } else {
            w
        }
    };
    if let Some(filters) = &request.filters {
        for person in filters.participants.iter().flatten() {
            let person = quoted(person);
            parts.push(format!("{{from:{person} to:{person}}}"));
        }
        for word in filters
            .keywords
            .iter()
            .chain(filters.projects.iter())
            .flatten()
        {
            parts.push(quoted(word));
        }
    }
    parts.join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn root() -> std::path::PathBuf {
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("contract")
            .join("acquisition")
    }

    fn read(path: &std::path::Path) -> Value {
        serde_json::from_str(&std::fs::read_to_string(path).expect("a case")).expect("JSON")
    }

    fn cases(dir: &str) -> Vec<(String, Value)> {
        let mut out: Vec<(String, Value)> = std::fs::read_dir(root().join("cases").join(dir))
            .expect("the vendored cases")
            .map(|e| e.expect("an entry").path())
            .map(|p| {
                (
                    p.file_name().unwrap().to_string_lossy().into_owned(),
                    read(&p),
                )
            })
            .collect();
        out.sort_by(|a, b| a.0.cmp(&b.0));
        out
    }

    fn response_validator() -> jsonschema::Validator {
        let schema = |file: &str| read(&root().join("schema").join(file));
        let record = schema("evidence-record.v1.schema.json");
        let id = record["$id"].as_str().unwrap().to_owned();
        let registry = jsonschema::Registry::new()
            .add(id, record)
            .unwrap()
            .prepare()
            .unwrap();
        jsonschema::options()
            .with_draft(jsonschema::Draft::Draft202012)
            .should_validate_formats(true)
            .with_registry(&registry)
            .offline()
            .build(&schema("response.v1.schema.json"))
            .unwrap()
    }

    fn gmail() -> Value {
        cases("request")
            .into_iter()
            .find(|(n, _)| n == "valid-gmail-without-filters.json")
            .unwrap()
            .1
    }

    #[test]
    fn parse_agrees_with_the_schema_on_every_request_case() {
        let cases = cases("request");
        assert!(cases.len() >= 9);
        for (name, case) in cases {
            assert_eq!(
                parse(&case).is_ok(),
                name.starts_with("valid-"),
                "{name}: {:?}",
                parse(&case).err()
            );
        }
    }

    #[test]
    fn admit_refuses_another_source_a_download_and_a_reversed_range() {
        let mut request = parse(&gmail()).unwrap();
        assert_eq!(admit(&request), Ok(()));
        request.source = "jira".into();
        assert_eq!(admit(&request).unwrap_err().code, "source_not_supported");
        let mut request = parse(&gmail()).unwrap();
        request.allowed_actions.push("download".into());
        let refused = admit(&request).unwrap_err();
        assert_eq!(
            (refused.code, refused.field.as_deref()),
            ("action_not_allowed", Some("/allowed_actions/7"))
        );
        let mut request = parse(&gmail()).unwrap();
        request.time_range.to = request.time_range.from.clone();
        assert_eq!(admit(&request), Ok(()), "from equal to to is not reversed");
        request.time_range.to = "2026-08-31T23:59:59.999Z".into();
        assert_eq!(
            admit(&request).unwrap_err().code,
            "time_range_reversed",
            "one millisecond before from"
        );
    }

    #[test]
    fn the_hash_ignores_key_order_and_sees_any_change() {
        let a = json!({ "b": [1, { "y": "x", "a": true }], "a": null });
        let b = json!({ "a": null, "b": [1, { "a": true, "y": "x" }] });
        assert_eq!(request_sha256(&a), request_sha256(&b));
        assert_eq!(
            request_sha256(&json!({})),
            "44136fa355b3678a1146ad16f7e8649e94fb4fc21fe77e8310c060f61caaff8a",
            "the SHA-256 of `{{}}`"
        );
        assert_ne!(
            request_sha256(&a),
            request_sha256(&json!({ "b": [1, { "y": "x", "a": false }], "a": null }))
        );
    }

    #[test]
    fn a_time_reads_with_its_zone_and_its_edges() {
        assert_eq!(parse_time("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(parse_time("1970-01-01T00:00:00.5Z"), Some(500));
        assert_eq!(parse_time("1970-01-01T00:00:00.123456Z"), Some(123));
        assert_eq!(parse_time("1970-01-01T00:00:00-03:00"), Some(3 * 3_600_000));
        assert_eq!(parse_time("2024-02-29T00:00:00Z"), Some(1_709_164_800_000));
        assert_eq!(parse_time("2023-02-29T00:00:00Z"), None, "not a leap year");
        assert_eq!(
            parse_time("2026-12-31T23:59:59Z")
                .map(format_time)
                .as_deref(),
            Some("2026-12-31T23:59:59Z")
        );
        for bad in [
            "",
            "-",
            "Z",
            "2026-12-04",
            "2026-12-04 00:00:00Z",
            "2026-12-04T00:00:00",
            "2026-12-04T00:00:00.Z",
            "2026-13-01T00:00:00Z",
            "2026-12-32T00:00:00Z",
            "2026-12-04T24:00:00Z",
            "2026-12-04T23:60:00Z",
            "2026-12-04T23:59:60Z",
            "2026-12-04T00:00:00+24:00",
            "2026-12-04T00:00:00+03:00x",
        ] {
            assert_eq!(parse_time(bad), None, "{bad:?}");
        }
        assert_eq!(format_time(0), "1970-01-01T00:00:00Z");
        assert_eq!(format_time(-1), "1969-12-31T23:59:59Z");
    }

    #[test]
    fn every_response_this_writes_is_one_the_contract_accepts() {
        let validator = response_validator();
        let id = "6f1c2a7e-4b8d-4c3e-9a51-0d2f7b6e8c14";
        let mut written = vec![
            rejected(Some(id), &invalid("/source", "x")),
            rejected(Some("not-a-uuid"), &invalid("/request_id", "not a UUID")),
            rejected(None, &invalid("", "missing field")),
        ];
        for (state, code, records) in [
            ("running", None, 0),
            ("completed", Some("completed"), 3),
            ("failed", Some("acquirer_not_built"), 0),
            ("failed", Some("max_items_reached"), 2),
            ("interrupted", Some("paused"), 0),
            ("interrupted", Some("needs_person"), 1),
            ("interrupted", Some("queued"), 0),
            ("cancelled", Some("cancelled"), 0),
            ("failed", Some("Not A Code!"), 0),
        ] {
            written.push(response(&Execution {
                request_id: id,
                execution_id: "e1",
                state,
                code,
                created_ms: 1_764_820_800_000,
                updated_ms: 1_764_820_860_000,
                records_total: records,
                limitations: Vec::new(),
            }));
        }
        // Completed with something it could not acquire is partial; a delivery is not such a thing.
        let ended = |limitations: Vec<Value>| {
            response(&Execution {
                request_id: id,
                execution_id: "e1",
                state: "completed",
                code: Some("answered"),
                created_ms: 1_764_820_800_000,
                updated_ms: 1_764_820_860_000,
                records_total: 2,
                limitations,
            })
        };
        let short = ended(vec![json!({ "code": "item_not_found" })]);
        assert_eq!(short["status"], "partial");
        let delivered = ended(vec![json!({ "code": "delivered", "detail": "x" })]);
        assert_eq!(delivered["status"], "completed");
        let waiting = written
            .iter()
            .find(|r| r["status"] == "accepted")
            .expect("the queued one");
        assert_eq!(
            waiting["transitions"],
            json!([{ "status": "accepted", "at": "2025-12-04T04:00:00Z", "cause": "submitted" }])
        );
        assert_eq!(
            (
                waiting["started_at"].clone(),
                waiting["completed_at"].clone()
            ),
            (Value::Null, Value::Null)
        );
        written.extend([short, delivered]);
        for answer in written {
            let why: Vec<String> = validator
                .iter_errors(&answer)
                .map(|e| e.to_string())
                .collect();
            assert!(why.is_empty(), "{answer}: {why:?}");
        }
    }

    #[test]
    fn the_status_follows_the_operation() {
        assert_eq!(status_of("running", None, 0), "executing");
        assert_eq!(status_of("failed", Some("x"), 0), "failed");
        assert_eq!(status_of("failed", Some("x"), 1), "partial");
        assert_eq!(
            status_of("interrupted", Some("needs_person"), 0),
            "waiting_for_person"
        );
        assert_eq!(
            status_of("interrupted", Some("stopped_by_person"), 0),
            "paused"
        );
        assert_eq!(status_of("interrupted", Some("queued"), 0), "accepted");
        assert_eq!(status_of("cancelled", None, 0), "cancelled");
    }

    // ---- The acquirer's loop over a stand-in model and a stand-in inbox --------------------------

    const BODY: [&str; 2] = [
        "Decision: the acceptance window for the new tokenization rule starts on 2027-04-01.",
        "Owner: payments team.",
    ];
    const BODY_SHA256: &str = "fda2e7e2a9da074b7347f7011c83d70f0fee365b8c36af7910696edfffd5a37c";
    const OCR_LINE: &str = "Mandate timeline confirmed by the network on 14 October.";
    const OCR_SHA256: &str = "bb4a20230b89e4168e89125ce5cf1155f983c7ce838eaa5aabacf8a6842afb18";
    const ADDRESS: &str = "https://mail.google.com/mail/u/0/#inbox/FMfcgz";

    /// A model that answers from a script, one turn per request.
    struct Script(std::sync::Mutex<Vec<Vec<(&'static str, Value)>>>);

    impl crate::agent::Model for Script {
        async fn ask(
            &self,
            id: String,
            _: Vec<Value>,
            _: Vec<Value>,
        ) -> Result<crate::ai::Answer, crate::ai::AiError> {
            let calls = self.0.lock().unwrap().pop().unwrap_or_default();
            Ok(crate::ai::Answer {
                text: None,
                tool_calls: calls
                    .into_iter()
                    .enumerate()
                    .map(|(n, (name, arguments))| crate::ai::ToolCall {
                        id: format!("{id}-{n}"),
                        name: name.into(),
                        arguments,
                    })
                    .collect(),
                finish_reason: "tool_calls".into(),
                input_tokens: 10,
                output_tokens: 1,
                cached_tokens: None,
                bytes_out: 0,
                bytes_in: 0,
                model: None,
                route: None,
                message: json!({ "role": "assistant", "content": null }),
            })
        }
    }

    /// An open message in a browser: its map has the address bar, the subject and the body; its
    /// picture read as text has one line.
    struct Inbox;

    impl crate::agent::World for Inbox {
        async fn call(&self, tool: &'static str, _: Value) -> Value {
            let element = |kind: &str, name: &str, value: &str| json!({ "reader": "uia", "kind": kind, "name": name, "value": value });
            match tool {
                "windows_inspect" => json!({ "status": "completed", "code": "ok",
                    "window": { "id": 7, "title": "Inbox - Gmail - Edge" }, "controls": [],
                    "elements": [
                        element("edit", "Address and search bar", ADDRESS),
                        element("text", "Re: Tokenization mandate timeline", ""),
                        element("text", BODY[0], ""),
                        element("text", BODY[1], ""),
                        element("text", "password = hunter2", ""),
                    ] }),
                "screen_capture" => json!({ "status": "completed", "code": "ok",
                    "window": { "id": 7, "title": "Inbox - Gmail - Edge" },
                    "text": { "lines": [ { "text": OCR_LINE, "x": 1, "y": 1 } ], "truncated": false } }),
                _ => json!({ "status": "refused", "code": "not_in_this_test" }),
            }
        }
    }

    fn spool_dir(name: &str) -> std::path::PathBuf {
        let dir =
            std::env::temp_dir().join(format!("motus-acq-{name}-{}", crate::desktop::new_id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn record_validator() -> jsonschema::Validator {
        let schema = read(&root().join("schema").join("evidence-record.v1.schema.json"));
        jsonschema::options()
            .with_draft(jsonschema::Draft::Draft202012)
            .should_validate_formats(true)
            .offline()
            .build(&schema)
            .unwrap()
    }

    async fn acquire(
        root: &std::path::Path,
        turns: Vec<Vec<(&'static str, Value)>>,
        max_items: u64,
    ) -> (Value, Spool) {
        let mut request = parse(&gmail()).unwrap();
        request.execution_limits.max_items = max_items;
        let spool = Spool::create(
            root,
            &request,
            &request.request_id,
            "exec-1",
            &origins_of("gmail"),
            true,
        )
        .unwrap();
        let world = Acquiring {
            inner: &Inbox,
            spool: spool.clone(),
            now_ms: || 1_764_820_800_000,
            window: None,
            front: || None,
            pause: &|| None,
        };
        let limits = crate::agent::Limits {
            clipboard_secret: false,
            browse: false,
            navigate: false,
            allow_mutations: false,
            max_model_calls: 12,
            max_time: std::time::Duration::from_secs(30),
            max_tokens: 100_000,
            min_checks: 0,
            acquisition: true,
        };
        let script = Script(std::sync::Mutex::new(turns.into_iter().rev().collect()));
        let report = crate::agent::run_as(
            &brief(""),
            "acquire",
            limits,
            "exec-1",
            &script,
            &world,
            &|_, _| {},
            &std::sync::atomic::AtomicBool::new(false),
        )
        .await;
        (report, spool)
    }

    fn segment(reading: &str, from: u64, to: u64) -> Value {
        json!({ "segments": [{ "reading_id": reading, "from_line": from, "to_line": to }] })
    }

    /// A browser window on a sign-in: its address bar, and a field whose value Windows withholds
    /// when `password` is set.
    struct SignIn {
        address: &'static str,
        password: bool,
    }

    impl crate::agent::World for SignIn {
        async fn call(&self, tool: &'static str, _: Value) -> Value {
            let mut elements = vec![
                json!({ "reader": "uia", "kind": "edit", "name": "Address and search bar", "value": self.address }),
                json!({ "reader": "uia", "kind": "text", "name": "Sign in", "value": "" }),
            ];
            if self.password {
                elements.push(json!({ "reader": "uia", "kind": "edit", "name": "Enter your password", "value_withheld": true }));
            }
            match tool {
                "windows_inspect" => {
                    json!({ "status": "completed", "code": "ok", "window": { "id": 7, "title": "Sign in - Edge" },
                    "controls": [], "elements": elements })
                }
                _ => json!({ "status": "refused", "code": "not_in_this_test" }),
            }
        }
    }

    /// A password field, or the source's sign-in page, pauses the run for the person with
    /// `needs_person`, and nothing of that window is kept; a page of the source itself does not.
    #[tokio::test]
    async fn a_sign_in_pauses_the_acquisition_for_the_person_and_nothing_of_it_is_kept() {
        let request = parse(&gmail()).unwrap();
        for (address, password, waits) in [
            ("https://mail.google.com/mail/u/0/#inbox", true, true),
            (
                "https://accounts.google.com/v3/signin/identifier",
                false,
                true,
            ),
            ("https://accounts.google.com.example/", false, false),
            ("https://mail.google.com/mail/u/0/#inbox", false, false),
        ] {
            let root = spool_dir("sign-in");
            let spool = Spool::create(
                &root,
                &request,
                &request.request_id,
                "exec-9",
                &origins_of("gmail"),
                true,
            )
            .unwrap();
            let world = Acquiring {
                inner: &SignIn { address, password },
                spool: spool.clone(),
                now_ms: || 0,
                window: None,
                front: || None,
                pause: &|| None,
            };
            let limits = crate::agent::Limits {
                clipboard_secret: false,
                browse: false,
                navigate: false,
                allow_mutations: false,
                max_model_calls: 4,
                max_time: std::time::Duration::from_secs(30),
                max_tokens: 100_000,
                min_checks: 0,
                acquisition: true,
            };
            let script = Script(std::sync::Mutex::new(vec![
                vec![("finish", json!({ "summary": "s" }))],
                vec![("windows_inspect", json!({ "window": 7 }))],
            ]));
            let report = crate::agent::run_as(
                &brief(""),
                "acquire",
                limits,
                "exec-9",
                &script,
                &world,
                &|_, _| {},
                &std::sync::atomic::AtomicBool::new(false),
            )
            .await;
            let kept = std::fs::read_dir(root.join("exec-9").join("readings"))
                .unwrap()
                .count();
            if waits {
                assert_eq!(
                    (report["status"].as_str(), report["code"].as_str()),
                    (Some("interrupted"), Some("needs_person")),
                    "{address} {password}: {report}"
                );
                assert_eq!(kept, 0, "{address}: no reading of a sign-in");
                assert_eq!(
                    status_of("interrupted", Some("needs_person"), 0),
                    "waiting_for_person"
                );
            } else {
                assert_eq!(report["code"], "answered", "{address} {password}: {report}");
                assert_eq!(kept, 1, "{address}: the page is read");
            }
            std::fs::remove_dir_all(root).unwrap();
        }
    }

    #[tokio::test]
    async fn a_record_holds_the_lines_read_not_the_models_words_and_the_hash_of_them() {
        let root = spool_dir("loop");
        let mut with_names = segment("r1", 3, 4);
        with_names["title"] = json!("Re: Tokenization mandate timeline");
        with_names["event_at"] = json!("2026-10-14T15:02:00-03:00");
        with_names["text"] = json!("words the model wrote, which no field takes");
        let (report, spool) = acquire(
            &root,
            vec![
                vec![("windows_inspect", json!({ "window": 7 }))],
                vec![
                    ("evidence_add", with_names.clone()),
                    ("evidence_add", with_names),
                ],
                vec![("screen_text", json!({ "window": 7 }))],
                vec![
                    ("evidence_add", segment("r2", 0, 0)),
                    ("evidence_add", segment("r1", 3, 9)),
                    ("evidence_add", segment("r9", 0, 0)),
                ],
                vec![(
                    "evidence_limit",
                    json!({ "code": "attachment_not_acquired" }),
                )],
                vec![("finish", json!({ "summary": "two items" }))],
            ],
            25,
        )
        .await;
        assert_eq!(
            (report["status"].as_str(), report["code"].as_str()),
            (Some("completed"), Some("answered")),
            "{report}"
        );
        let codes: Vec<&str> = report["steps"]
            .as_array()
            .unwrap()
            .iter()
            .map(|s| s["code"].as_str().unwrap())
            .collect();
        assert_eq!(
            codes,
            [
                "ok",
                "ok",
                "ok",
                "ok",
                "ok",
                "line_out_of_range",
                "reading_unknown",
                "ok",
                "answered"
            ],
            "{report}"
        );

        // Nothing read on the screen reaches the report: not the text, not what the model named.
        let said = report.to_string();
        for canary in [
            BODY[0],
            OCR_LINE,
            "Re: Tokenization",
            "hunter2",
            "2026-10-14",
        ] {
            assert!(!said.contains(canary), "{canary} in {said}");
        }
        let records = spool.records(0, 10);
        assert_eq!(records.len(), 2, "the same segments twice made one record");
        let validator = record_validator();
        for record in &records {
            let why: Vec<String> = validator
                .iter_errors(record)
                .map(|e| e.to_string())
                .collect();
            assert!(why.is_empty(), "{record}: {why:?}");
        }
        let (mail, ocr) = (&records[0], &records[1]);
        assert_eq!(mail["content"]["text"], BODY.join("\n"));
        assert_eq!(mail["content_sha256"], BODY_SHA256);
        assert_eq!(
            mail["source_locator"], ADDRESS,
            "the locator is the address bar, never the model's"
        );
        assert_eq!(mail["acquisition_method"], "ui_text_selection");
        assert_eq!(mail["completeness"], "complete");
        assert_eq!(mail["event_at"], "2026-10-14T18:02:00Z");
        assert_eq!(mail["derived_fields"], json!(["title", "event_at"]));
        assert_eq!(ocr["content"]["text"], OCR_LINE);
        assert_eq!(ocr["content_sha256"], OCR_SHA256);
        assert_eq!(
            (&ocr["acquisition_method"], &ocr["completeness"]),
            (&json!("ui_ocr"), &json!("partial"))
        );
        assert!(ocr.get("derived_fields").is_none());
        // The reading kept the credential-shaped line as [redacted], and the answer said so.
        let reading =
            std::fs::read_to_string(root.join("exec-1").join("readings").join("r1.json")).unwrap();
        assert!(
            !reading.contains("hunter2") && reading.contains("[redacted]"),
            "{reading}"
        );
        let codes: Vec<Value> = spool
            .limitations()
            .iter()
            .map(|l| l["code"].clone())
            .collect();
        assert_eq!(codes, [json!("attachment_not_acquired")]);

        let mut spool = spool;
        spool.deliver().unwrap();
        spool.deliver().unwrap();
        assert_eq!((spool.records_total(), spool.records_made()), (0, 2));
        assert!(!root.join("exec-1").join("readings").exists());
        let codes: Vec<Value> = spool
            .limitations()
            .iter()
            .map(|l| l["code"].clone())
            .collect();
        assert_eq!(
            codes,
            [json!("attachment_not_acquired"), json!("delivered")]
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn the_item_limit_ends_the_run_and_ten_refusals_end_it() {
        let root = spool_dir("limits");
        let (report, spool) = acquire(
            &root,
            vec![
                vec![("windows_inspect", json!({ "window": 7 }))],
                vec![
                    ("evidence_add", segment("r1", 2, 2)),
                    ("evidence_add", segment("r1", 3, 3)),
                ],
                vec![("finish", json!({ "summary": "not reached" }))],
            ],
            1,
        )
        .await;
        assert_eq!(report["code"], "max_items_reached", "{report}");
        assert_eq!(spool.records_total(), 1);

        let refusals: Vec<Vec<(&'static str, Value)>> = (0..10)
            .map(|n| vec![("evidence_add", segment("r1", 90 + n, 90 + n))])
            .collect();
        let mut turns = vec![vec![("windows_inspect", json!({ "window": 7 }))]];
        turns.extend(refusals);
        let other = spool_dir("refusals");
        let (report, _) = acquire(&other, turns, 25).await;
        assert_eq!(report["code"], "refusal_limit", "{report}");
        // A tool the acquirer is not offered is not there, whatever the model asks.
        let third = spool_dir("offered");
        let (report, _) = acquire(
            &third,
            vec![
                vec![
                    ("keyboard_type_text", json!({ "text": "x" })),
                    ("command_run", json!({ "program": "cmd" })),
                ],
                vec![("finish", json!({ "summary": "s" }))],
            ],
            25,
        )
        .await;
        let codes: Vec<&str> = report["steps"]
            .as_array()
            .unwrap()
            .iter()
            .map(|s| s["code"].as_str().unwrap())
            .collect();
        assert_eq!(
            codes,
            ["unknown_tool", "unknown_tool", "answered"],
            "{report}"
        );
        for dir in [root, other, third] {
            std::fs::remove_dir_all(dir).unwrap();
        }
    }

    #[test]
    fn a_line_with_the_shape_of_a_credential_is_kept_redacted_and_its_record_is_partial() {
        let root = spool_dir("redacted");
        let request = parse(&gmail()).unwrap();
        let spool = Spool::create(
            &root,
            &request,
            &request.request_id,
            "exec-2",
            &origins_of("gmail"),
            true,
        )
        .unwrap();
        let reading = Reading {
            tool: "windows_inspect",
            locator: ADDRESS.into(),
            lines: vec!["Hello".into(), "password = hunter2".into()],
            cut: false,
        };
        assert_eq!(spool.read(&reading, 0).unwrap(), ("r1".into(), 1));
        let clean = spool.add(&segment("r1", 0, 0), 0).unwrap();
        assert_eq!(
            (&clean["completeness"], &clean["limitations"]),
            (&json!("complete"), &json!([]))
        );
        let over = spool.add(&segment("r1", 0, 1), 0).unwrap();
        assert_eq!(
            (&over["completeness"], &over["content"]["text"]),
            (&json!("partial"), &json!("Hello\n[redacted]"))
        );
        // A line that is empty in every segment named is no record.
        let blank = Reading {
            tool: "screen_text",
            locator: String::new(),
            lines: vec!["  ".into()],
            cut: true,
        };
        spool.read(&blank, 0).unwrap();
        assert_eq!(
            spool.add(&segment("r2", 0, 0), 0).unwrap_err().code,
            "empty_text"
        );
        assert_eq!(spool.limit("not_a_code").unwrap_err().code, "invalid");
        std::fs::remove_dir_all(root).unwrap();
    }

    /// A spool nobody confirmed is emptied when it expires and says so; one already delivered
    /// keeps its `delivered` and is not expired after it.
    #[test]
    fn an_expired_spool_is_emptied_once_and_a_delivered_one_is_left_as_it_is() {
        let root = spool_dir("expired");
        let request = parse(&gmail()).unwrap();
        let reading = Reading {
            tool: "windows_inspect",
            locator: ADDRESS.into(),
            lines: vec!["Hello".into()],
            cut: false,
        };
        let mut spool = Spool::create(
            &root,
            &request,
            &request.request_id,
            "exec-7",
            &origins_of("gmail"),
            true,
        )
        .unwrap();
        spool.read(&reading, 0).unwrap();
        spool.add(&segment("r1", 0, 0), 0).unwrap();
        assert!(!spool.closed());
        spool.expire(7).unwrap();
        spool.expire(7).unwrap();
        assert!(spool.closed());
        assert_eq!((spool.records_total(), spool.records_made()), (0, 1));
        for part in ["readings", "records", "out"] {
            assert!(!root.join("exec-7").join(part).exists(), "{part} is gone");
        }
        let codes: Vec<Value> = spool
            .limitations()
            .iter()
            .map(|l| l["code"].clone())
            .collect();
        assert_eq!(
            codes,
            [json!("expired")],
            "one limitation, however many sweeps"
        );
        let again = Spool::open(&root, "exec-7").unwrap();
        assert!(again.closed(), "closed when read back from disk");

        let mut delivered = Spool::create(
            &root,
            &request,
            &request.request_id,
            "exec-8",
            &origins_of("gmail"),
            true,
        )
        .unwrap();
        delivered.deliver().unwrap();
        delivered.expire(7).unwrap();
        let codes: Vec<Value> = delivered
            .limitations()
            .iter()
            .map(|l| l["code"].clone())
            .collect();
        assert_eq!(codes, [json!("delivered")]);
        std::fs::remove_dir_all(root).unwrap();
    }

    // ---- Acquisition mode: each input path through the loop (slice A4) -----------------------

    const MAIL: &str = "https://mail.google.com/mail/u/0/#inbox";

    /// A browser window on a mail page: its address bar (the browser's), and in the page a search
    /// field, a Send button, a short list item "Archive", a paging button and two links, one of
    /// which leads off the site. Every call is kept; a click on "Elsewhere" changes the address and
    /// `alt+left` brings it back.
    struct Mail {
        address: std::sync::Mutex<String>,
        calls: std::sync::Mutex<Vec<(&'static str, Value)>>,
    }

    fn at(left: i64, top: i64, right: i64, bottom: i64) -> Value {
        json!({ "left": left, "top": top, "right": right, "bottom": bottom })
    }

    impl crate::agent::World for Mail {
        async fn call(&self, tool: &'static str, arguments: Value) -> Value {
            self.calls.lock().unwrap().push((tool, arguments.clone()));
            match tool {
                "windows_inspect" => {
                    let element = |kind: &str, name: &str, value: &str, position: Value| json!({ "reader": "uia", "kind": kind, "name": name, "value": value, "position": position, "enabled": true });
                    json!({ "status": "completed", "code": "ok",
                        "window": { "id": 7, "title": "Inbox - Edge", "client_origin": { "x": 0, "y": 0 } },
                        "controls": [{ "selector": "[CLASS:Chrome_RenderWidgetHostHWND; INSTANCE:1]", "position": at(0, 100, 800, 700) }],
                        "elements": [
                            element("edit", "Address and search bar", &self.address.lock().unwrap(), at(100, 10, 700, 40)),
                            element("edit", "Search mail", "", at(100, 120, 500, 150)),
                            element("button", "Send", "", at(600, 120, 680, 150)),
                            element("list_item", "Archive", "", at(10, 160, 90, 190)),
                            element("hyperlink", "Tokenization mandate timeline", "", at(100, 200, 700, 230)),
                            element("hyperlink", "Elsewhere", "", at(100, 300, 700, 330)),
                            element("button", "Older", "", at(700, 650, 780, 680)),
                            element("list_item", "Re: Tokenization mandate timeline, Alice, 2 Dec", "", at(10, 400, 790, 430)),
                        ] })
                }
                "mouse_click" if arguments["y"] == 315 => {
                    *self.address.lock().unwrap() = "https://other.example/page".into();
                    json!({ "status": "completed", "code": "ok" })
                }
                "keyboard_press_keys" if arguments["keys"] == "alt+left" => {
                    *self.address.lock().unwrap() = MAIL.into();
                    json!({ "status": "completed", "code": "ok" })
                }
                _ => json!({ "status": "completed", "code": "ok" }),
            }
        }
    }

    #[test]
    fn the_query_is_built_from_the_request_and_never_from_the_model() {
        let mut request = parse(&gmail()).unwrap();
        assert_eq!(gmail_query(&request), "after:2026/09/01 before:2026/12/05");
        request.filters = Some(Filters {
            participants: Some(vec!["payments@example.com".into()]),
            keywords: Some(vec!["tokenization mandate".into(), "PAY-100".into()]),
            ..Filters::default()
        });
        assert_eq!(
            gmail_query(&request),
            "after:2026/09/01 before:2026/12/05 {from:payments@example.com to:payments@example.com} \"tokenization mandate\" PAY-100"
        );
        assert!(
            on_origin(MAIL, &origins_of("gmail"))
                && on_origin("mail.google.com", &origins_of("gmail"))
        );
        assert!(!on_origin(
            "https://mail.google.com.evil.example/",
            &origins_of("gmail")
        ));
        assert!(!on_origin(
            "https://accounts.google.com/",
            &origins_of("gmail")
        ));
    }

    /// A machine names where a source lives; only a scheme, a host and a port are taken, and the
    /// origin checks follow it.
    #[test]
    fn a_machine_names_where_a_source_lives_and_nothing_else_is_taken() {
        let named = |value: &str| {
            std::collections::BTreeMap::from([("gmail".to_owned(), value.to_owned())])
        };
        assert_eq!(
            origins_for("gmail", &std::collections::BTreeMap::new()).unwrap(),
            origins_of("gmail")
        );
        assert_eq!(
            origins_for("gmail", &named("http://127.0.0.1:8123/")).unwrap(),
            ["http://127.0.0.1:8123"]
        );
        assert_eq!(
            origins_for("gmail", &named("https://mail.test")).unwrap(),
            ["https://mail.test"]
        );
        assert_eq!(
            origins_for("jira", &named("http://127.0.0.1:8123")).unwrap(),
            Vec::<String>::new(),
            "another source's entry"
        );
        for wrong in [
            "127.0.0.1:8123",
            "ftp://h",
            "http://",
            "http://h/inbox",
            "http://user@h",
            "http://h:0",
            "http://h:65536",
            "http://h:",
            "http://h?x",
        ] {
            assert!(origins_for("gmail", &named(wrong)).is_err(), "{wrong}");
        }
        let here = origins_for("gmail", &named("http://127.0.0.1:8123")).unwrap();
        assert!(on_origin("http://127.0.0.1:8123/search?q=x", &here));
        assert!(!on_origin("http://127.0.0.1:81234/", &here) && !on_origin(MAIL, &here));
    }

    #[test]
    fn the_words_refuse_what_changes_and_let_content_and_paging_through() {
        let row = |kind: &str, name: &str| json!({ "kind": kind, "name": name, "in_page": true });
        assert_eq!(
            click_allowed(&row("list_item", "Archivar")).unwrap_err().0,
            "changing_element"
        );
        assert_eq!(
            click_allowed(&row("hyperlink", "Marcar como leída"))
                .unwrap_err()
                .0,
            "changing_element"
        );
        assert_eq!(
            click_allowed(&row("button", "Responder a todos"))
                .unwrap_err()
                .0,
            "kind_not_allowed"
        );
        assert_eq!(
            click_allowed(&row("hyperlink", "")).unwrap_err().0,
            "unnamed_element"
        );
        assert_eq!(
            click_allowed(&json!({ "kind": "hyperlink", "name": "Inbox" }))
                .unwrap_err()
                .0,
            "not_in_page"
        );
        // A message's row names its content: a verb inside a subject does not stop it opening.
        assert!(
            click_allowed(&row(
                "hyperlink",
                "Please send the tokenization report by Friday"
            ))
            .is_ok()
        );
        assert!(click_allowed(&row("button", "Más antiguos")).is_ok());
        assert!(
            click_allowed(&row("hyperlink", "Starred")).is_ok(),
            "star is a word, not a prefix"
        );
        assert_eq!(
            key_allowed("shift+3", false).unwrap_err().0,
            "key_not_allowed"
        );
        assert!(key_allowed("PageDown", false).is_ok() && key_allowed("enter", true).is_ok());
    }

    #[tokio::test]
    async fn every_input_path_of_an_acquisition_is_checked_before_anything_is_sent() {
        let root = spool_dir("mode");
        let request = parse(&gmail()).unwrap();
        let query = gmail_query(&request);
        let spool = Spool::create(
            &root,
            &request,
            &request.request_id,
            "exec-3",
            &origins_of("gmail"),
            true,
        )
        .unwrap();
        let mail = Mail {
            address: std::sync::Mutex::new(MAIL.into()),
            calls: std::sync::Mutex::new(Vec::new()),
        };
        let world = Acquiring {
            inner: &mail,
            spool: spool.clone(),
            now_ms: || 1_764_820_800_000,
            window: None,
            front: || None,
            pause: &|| None,
        };
        let set = |name: &str, value: &str| {
            (
                "windows_control_act",
                json!({ "window_id": 7, "selector": format!("[ELEMENT:edit; NAME:{name}]"), "action": "set_text", "value": value }),
            )
        };
        let click = |kind: &str, name: &str| {
            (
                "control_click",
                json!({ "window_id": 7, "selector": format!("[ELEMENT:{kind}; NAME:{name}]") }),
            )
        };
        let key = |keys: &str| ("keyboard_press_keys", json!({ "keys": keys }));
        let turns: Vec<Vec<(&'static str, Value)>> = vec![
            vec![("windows_inspect", json!({ "window": 7 }))],
            vec![set("Address and search bar", "https://other.example")],
            vec![set("Search mail", "in:sent")],
            vec![key("tab"), key("enter")],
            vec![
                click("button", "Send"),
                key("e"),
                key("shift+3"),
                click("list_item", "Archive"),
            ],
            vec![set("Search mail", &query)],
            vec![key("enter")],
            vec![
                ("windows_inspect", json!({ "window": 7 })),
                click("button", "Older"),
                click("hyperlink", "Elsewhere"),
            ],
            vec![click("hyperlink", "Tokenization mandate timeline")],
            vec![("finish", json!({ "summary": "s" }))],
        ];
        let script = Script(std::sync::Mutex::new(turns.into_iter().rev().collect()));
        let limits = crate::agent::Limits {
            clipboard_secret: false,
            browse: false,
            navigate: false,
            allow_mutations: false,
            max_model_calls: 20,
            max_time: std::time::Duration::from_secs(60),
            max_tokens: 1_000_000,
            min_checks: 0,
            acquisition: true,
        };
        let report = crate::agent::run_as(
            &brief(&query),
            "acquire",
            limits,
            "exec-3",
            &script,
            &world,
            &|_, _| {},
            &std::sync::atomic::AtomicBool::new(false),
        )
        .await;
        let codes: Vec<&str> = report["steps"]
            .as_array()
            .unwrap()
            .iter()
            .map(|s| s["code"].as_str().unwrap())
            .collect();
        assert_eq!(
            codes,
            [
                "ok",
                "not_search_field",
                "text_not_allowed",
                "key_not_allowed",
                "key_not_allowed",
                "kind_not_allowed",
                "key_not_allowed",
                "key_not_allowed",
                "changing_element",
                "ok",
                "ok",
                "ok",
                "ok",
                "ok",
                "origin_not_allowed",
                "answered",
            ],
            "{report}"
        );
        // What reached the desktop: the clicks on the search field, the paging button and the two
        // links; ctrl+a twice; the query once; enter once, after it; alt+left once, from Motus.
        let calls = mail.calls.lock().unwrap();
        let typed: Vec<&Value> = calls
            .iter()
            .filter(|(t, _)| *t == "keyboard_type_text")
            .map(|(_, a)| &a["text"])
            .collect();
        assert_eq!(
            typed,
            [&json!(query)],
            "only the query Motus built reached the desktop; the model's text was refused before it"
        );
        let keys: Vec<&str> = calls
            .iter()
            .filter(|(t, _)| *t == "keyboard_press_keys")
            .filter_map(|(_, a)| a["keys"].as_str())
            .collect();
        assert_eq!(keys, ["ctrl+a", "ctrl+a", "enter", "alt+left"]);
        let clicked: Vec<(i64, i64)> = calls
            .iter()
            .filter(|(t, _)| *t == "mouse_click")
            .map(|(_, a)| (a["x"].as_i64().unwrap(), a["y"].as_i64().unwrap()))
            .collect();
        assert_eq!(
            clicked,
            [(300, 135), (300, 135), (740, 665), (400, 315)],
            "never Send, Archive or the address bar"
        );
        assert!(
            spool
                .limitations()
                .iter()
                .any(|l| l["code"] == "left_origin"),
            "{:?}",
            spool.limitations()
        );
        drop(calls);
        std::fs::remove_dir_all(root).unwrap();
    }

    /// A row of the message list opens the message, which marks it read: only when the request
    /// allows `open` and this machine's `acquisition.mark_read` is `allow`.
    #[tokio::test]
    async fn a_message_is_opened_only_when_the_request_and_the_machine_allow_it() {
        let row = "Re: Tokenization mandate timeline, Alice, 2 Dec";
        for (n, (mark_read, open_in_request, expected)) in [
            (true, true, "ok"),
            (false, true, "open_not_allowed"),
            (true, false, "open_not_allowed"),
        ]
        .into_iter()
        .enumerate()
        {
            let root = spool_dir(&format!("open-{n}"));
            let mut request = parse(&gmail()).unwrap();
            if !open_in_request {
                request.allowed_actions.retain(|a| a != "open");
            }
            let spool = Spool::create(
                &root,
                &request,
                &request.request_id,
                "exec-4",
                &origins_of("gmail"),
                mark_read,
            )
            .unwrap();
            let mail = Mail {
                address: std::sync::Mutex::new(MAIL.into()),
                calls: std::sync::Mutex::new(Vec::new()),
            };
            let world = Acquiring {
                inner: &mail,
                spool,
                now_ms: || 1_764_820_800_000,
                window: None,
                front: || None,
                pause: &|| None,
            };
            let turns: Vec<Vec<(&'static str, Value)>> = vec![
                vec![("windows_inspect", json!({ "window": 7 }))],
                vec![(
                    "control_click",
                    json!({ "window_id": 7, "selector": format!("[ELEMENT:list_item; NAME:{row}]") }),
                )],
                vec![("finish", json!({ "summary": "s" }))],
            ];
            let script = Script(std::sync::Mutex::new(turns.into_iter().rev().collect()));
            let limits = crate::agent::Limits {
                clipboard_secret: false,
                browse: false,
                navigate: false,
                allow_mutations: false,
                max_model_calls: 10,
                max_time: std::time::Duration::from_secs(60),
                max_tokens: 1_000_000,
                min_checks: 0,
                acquisition: true,
            };
            let report = crate::agent::run_as(
                &brief(""),
                "acquire",
                limits,
                "exec-4",
                &script,
                &world,
                &|_, _| {},
                &std::sync::atomic::AtomicBool::new(false),
            )
            .await;
            assert_eq!(
                report["steps"][1]["code"], expected,
                "mark_read {mark_read}, open {open_in_request}: {report}"
            );
            let clicked = mail
                .calls
                .lock()
                .unwrap()
                .iter()
                .filter(|(t, _)| *t == "mouse_click")
                .count();
            assert_eq!(
                clicked,
                usize::from(expected == "ok"),
                "nothing is sent when opening is not allowed"
            );
            let marked = world
                .spool
                .limitations()
                .iter()
                .any(|l| l["code"] == "opening_marks_read");
            assert_eq!(
                marked,
                expected == "ok",
                "the requester is told a message it opened is marked read, and only then"
            );
            std::fs::remove_dir_all(root).unwrap();
        }
    }

    #[test]
    fn only_the_platforms_host_is_the_platform() {
        assert!(on_platform("https://ai.inovacc.dev"));
        assert!(on_platform("https://AI.inovacc.dev:443/v1"));
        for other in [
            "http://ai.inovacc.dev",
            "https://ai.inovacc.dev.example.com",
            "https://user@ai.inovacc.dev",
            "https://ai.inovacc.dev:8443",
            "https://api.anthropic.com",
            "",
        ] {
            assert!(!on_platform(other), "{other}");
        }
    }

    /// The window in front, as a test sets it.
    static FRONT: std::sync::atomic::AtomicI64 = std::sync::atomic::AtomicI64::new(7);

    /// Bound to window 7: another window is neither listed, read nor acted on, the screen is read only
    /// through window 7, and input goes only while window 7 is in front.
    #[tokio::test]
    async fn an_acquisition_reads_and_acts_only_in_its_own_window() {
        struct Desk(std::sync::Mutex<Vec<&'static str>>);
        impl crate::agent::World for Desk {
            async fn call(&self, tool: &'static str, _: Value) -> Value {
                self.0.lock().unwrap().push(tool);
                match tool {
                    "windows_list" => {
                        json!({ "status": "completed", "code": "ok", "foreground_window_id": 9, "foreground_process": "notepad.exe",
                        "windows": [{ "id": 7, "title": "Inbox" }, { "id": 9, "title": "Private notes - Notepad" }] })
                    }
                    _ => json!({ "status": "completed", "code": "ok" }),
                }
            }
        }
        let root = spool_dir("bound");
        let request = parse(&gmail()).unwrap();
        let spool = Spool::create(
            &root,
            &request,
            &request.request_id,
            "exec-5",
            &origins_of("gmail"),
            true,
        )
        .unwrap();
        let desk = Desk(std::sync::Mutex::new(Vec::new()));
        let world = Acquiring {
            inner: &desk,
            spool,
            now_ms: || 1_764_820_800_000,
            window: Some(7),
            front: || Some(FRONT.load(std::sync::atomic::Ordering::SeqCst)),
            pause: &|| None,
        };
        use crate::agent::World as _;
        let listed = world.call("windows_list", json!({})).await;
        assert_eq!(
            listed["windows"],
            json!([{ "id": 7, "title": "Inbox" }]),
            "{listed}"
        );
        assert!(listed.get("foreground_process").is_none(), "{listed}");
        let code = |v: Value| v["code"].as_str().unwrap().to_owned();
        assert_eq!(
            code(world.call("windows_inspect", json!({ "window": 9 })).await),
            "window_not_in_scope"
        );
        assert_eq!(
            code(world.call("screen_text", json!({})).await),
            "window_not_in_scope"
        );
        assert_eq!(
            code(
                world
                    .call(
                        "windows_control_act",
                        json!({ "window_id": 9, "selector": "x", "action": "press" })
                    )
                    .await
            ),
            "window_not_in_scope"
        );
        FRONT.store(7, std::sync::atomic::Ordering::SeqCst);
        assert_eq!(
            code(world.call("mouse_click", json!({ "x": 1, "y": 1 })).await),
            "ok"
        );
        // A link opened a new window, now in front: nothing goes to it.
        FRONT.store(9, std::sync::atomic::Ordering::SeqCst);
        assert_eq!(
            code(
                world
                    .call("keyboard_press_keys", json!({ "keys": "enter" }))
                    .await
            ),
            "window_not_in_scope"
        );
        assert_eq!(
            code(world.call("mouse_click", json!({ "x": 1, "y": 1 })).await),
            "window_not_in_scope"
        );
        assert!(
            world
                .spool
                .limitations()
                .iter()
                .any(|l| l["code"] == "left_window")
        );
        assert_eq!(
            *desk.0.lock().unwrap(),
            ["windows_list", "mouse_click"],
            "only the list and the click in front of window 7 reached the desktop"
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    /// The person's input between two readings: the second is not made, and the execution ends
    /// `interrupted` with the cause, which the response reads as `paused`.
    #[tokio::test]
    async fn the_persons_input_pauses_an_acquisition_even_between_readings() {
        let root = spool_dir("pause");
        let request = parse(&gmail()).unwrap();
        let spool = Spool::create(
            &root,
            &request,
            &request.request_id,
            "exec-6",
            &origins_of("gmail"),
            true,
        )
        .unwrap();
        let mail = Mail {
            address: std::sync::Mutex::new(MAIL.into()),
            calls: std::sync::Mutex::new(Vec::new()),
        };
        let asked = std::sync::atomic::AtomicUsize::new(0);
        let pause = || {
            (asked.fetch_add(1, std::sync::atomic::Ordering::SeqCst) >= 1).then_some("human_paused")
        };
        let world = Acquiring {
            inner: &mail,
            spool,
            now_ms: || 1_764_820_800_000,
            window: None,
            front: || None,
            pause: &pause,
        };
        let turns: Vec<Vec<(&'static str, Value)>> = vec![
            vec![("windows_inspect", json!({ "window": 7 }))],
            vec![("windows_inspect", json!({ "window": 7 }))],
            vec![("finish", json!({ "summary": "s" }))],
        ];
        let script = Script(std::sync::Mutex::new(turns.into_iter().rev().collect()));
        let limits = crate::agent::Limits {
            clipboard_secret: false,
            browse: false,
            navigate: false,
            allow_mutations: false,
            max_model_calls: 10,
            max_time: std::time::Duration::from_secs(60),
            max_tokens: 1_000_000,
            min_checks: 0,
            acquisition: true,
        };
        let report = crate::agent::run_as(
            &brief(""),
            "acquire",
            limits,
            "exec-6",
            &script,
            &world,
            &|_, _| {},
            &std::sync::atomic::AtomicBool::new(false),
        )
        .await;
        assert_eq!(
            (report["status"].as_str(), report["code"].as_str()),
            (Some("interrupted"), Some("human_paused")),
            "{report}"
        );
        assert_eq!(
            mail.calls.lock().unwrap().len(),
            1,
            "the second reading was not made"
        );
        assert_eq!(status_of("interrupted", Some("human_paused"), 0), "paused");
        std::fs::remove_dir_all(root).unwrap();
    }
}
