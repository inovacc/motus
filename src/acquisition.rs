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
fn civil_from_days(days: i64) -> (i64, i64, i64) {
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
        ("interrupted", Some("needs_person")) => "waiting_for_person",
        ("interrupted", _) => "paused",
        ("cancelled", _) => "cancelled",
        _ => "failed",
    }
}

/// The response for an execution, without records.
pub fn response(execution: &Execution<'_>) -> Value {
    let status = status_of(execution.state, execution.code, execution.records_total);
    let ended = matches!(status, "completed" | "partial" | "failed" | "cancelled");
    let started = format_time(execution.created_ms);
    let mut transitions =
        vec![json!({ "status": "executing", "at": started, "cause": "submitted" })];
    if status != "executing" {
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
    let limitations: Vec<Value> = match (status, execution.code) {
        ("partial", code) => vec![json!({ "code": as_code(code.unwrap_or("partial")) })],
        _ => Vec::new(),
    };
    json!({
        "protocol_version": PROTOCOL,
        "request_id": execution.request_id,
        "execution_id": execution.execution_id,
        "status": status,
        "records_total": execution.records_total,
        "errors": errors,
        "limitations": limitations,
        "transitions": transitions,
        "started_at": started,
        "completed_at": if ended { json!(format_time(execution.updated_ms)) } else { Value::Null },
    })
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
            }));
        }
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
        assert_eq!(status_of("cancelled", None, 0), "cancelled");
    }
}
