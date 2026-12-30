//! The log of every call Motus receives (M-83): who asked, which tool, how it ended and how long
//! it took, one JSON line per call in `calls.jsonl` beside the trail. The arguments are never
//! written: they hold typed text and screen content.

use serde_json::{Value, json};
use std::io::Write as _;
use std::path::{Path, PathBuf};

/// The file rolls over to `calls.jsonl.1` past this size.
pub(crate) const ROLL_AT: u64 = 5 * 1024 * 1024;

/// The code logged when a forwarding server could not reach the running Motus.
pub(crate) const WENT_AWAY: &str = "went_away";

/// The longest tool name written; a real tool name is far shorter.
const TOOL_MAX: usize = 64;

/// Where the calls are logged, beside the policy's trail file.
pub(crate) fn beside(trail: &Path) -> PathBuf {
    trail.with_file_name("calls.jsonl")
}

/// A tool's name as it is written and shown: a tool the client names that does not exist is its
/// own text, so it is kept short and on one line.
pub(crate) fn tool_name(tool: &str) -> String {
    tool.chars()
        .filter(|c| !c.is_control())
        .take(TOOL_MAX)
        .collect()
}

/// One call, as it is written: no argument, no report.
pub(crate) fn entry(
    unix_ms: u64,
    caller: &str,
    tool: &str,
    code: &str,
    ms: u64,
    operation: Option<&str>,
) -> Value {
    let tool = tool_name(tool);
    let mut line =
        json!({ "at_ms": unix_ms, "caller": caller, "tool": tool, "code": code, "ms": ms });
    if let Some(operation) = operation {
        line["operation"] = json!(operation);
    }
    line
}

/// Appends `line` to `path`, rolling the file over first when it is past [`ROLL_AT`]. A failure to
/// write is not the call's failure: it is dropped.
pub(crate) fn record(path: &Path, line: &Value) {
    if std::fs::metadata(path).is_ok_and(|m| m.len() >= ROLL_AT) {
        let _ = std::fs::rename(path, path.with_extension("jsonl.1"));
    }
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
    {
        let _ = writeln!(file, "{line}");
    }
}

/// The last `most` calls in the order they came, of `caller` only when one is named. A line that
/// is not a call is skipped; no file is no call.
#[cfg(test)]
pub(crate) fn read(path: &Path, caller: Option<&str>, most: usize) -> Vec<Value> {
    let Ok(text) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    parse(&text, caller, most)
}

/// The last `most` calls of `text` (the content of a calls file), as [`read`] gives them.
pub(crate) fn parse(text: &str, caller: Option<&str>, most: usize) -> Vec<Value> {
    let mut calls: Vec<Value> = text
        .lines()
        .rev()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .filter(|call| call["tool"].is_string())
        .filter(|call| caller.is_none_or(|who| call["caller"] == who))
        .take(most)
        .collect();
    calls.reverse();
    calls
}

/// One call as the person reads it: `01:43:12Z  legein  program_start  ok  120 ms`.
pub(crate) fn show(call: &Value) -> String {
    let secs = call["at_ms"].as_u64().unwrap_or(0) / 1000;
    let (h, m, s) = ((secs / 3600) % 24, (secs / 60) % 60, secs % 60);
    let text = |key: &str| call[key].as_str().unwrap_or("-").to_owned();
    format!(
        "{h:02}:{m:02}:{s:02}Z  {:<24} {:<26} {:<20} {} ms",
        text("caller"),
        text("tool"),
        text("code"),
        call["ms"].as_u64().unwrap_or(0)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("motus-calls-{}", crate::desktop::new_id()));
        std::fs::create_dir_all(&dir).expect("dir");
        dir
    }

    #[test]
    fn calls_are_written_without_arguments_and_read_back_in_order() {
        let dir = scratch();
        let path = beside(&dir.join("audit.jsonl"));
        assert_eq!(path, dir.join("calls.jsonl"));
        assert!(read(&path, None, 10).is_empty());
        record(
            &path,
            &entry(1_000, "legein", "program_start", "ok", 120, None),
        );
        record(
            &path,
            &entry(2_000, "warden", "screen_text", "invalid", 3, Some("op1")),
        );
        record(
            &path,
            &entry(3_000, "legein", "keyboard_type_text", "ok", 40, None),
        );
        let all = read(&path, None, 10);
        let tools: Vec<&str> = all.iter().map(|c| c["tool"].as_str().unwrap()).collect();
        assert_eq!(
            tools,
            ["program_start", "screen_text", "keyboard_type_text"]
        );
        assert_eq!(read(&path, Some("legein"), 10).len(), 2);
        assert_eq!(read(&path, None, 1)[0]["tool"], "keyboard_type_text");
        // Only these keys: never an argument, never a report.
        for call in &all {
            let keys: Vec<&String> = call.as_object().unwrap().keys().collect();
            assert!(
                keys.iter()
                    .all(|k| ["at_ms", "caller", "tool", "code", "ms", "operation"]
                        .contains(&k.as_str())),
                "{call}"
            );
        }
        assert_eq!(
            show(&all[0]),
            "00:00:01Z  legein                   program_start              ok                   120 ms"
        );
    }

    #[test]
    fn a_tool_name_the_client_made_up_is_cut_and_kept_on_one_line() {
        let long = format!("x{}\nnext", "y".repeat(200));
        let line = entry(1, "c", &long, "invalid", 0, None);
        let tool = line["tool"].as_str().unwrap();
        assert_eq!(tool.chars().count(), TOOL_MAX);
        assert!(!tool.contains('\n'));
        assert_eq!(entry(1, "c", "a\nb\tc", "invalid", 0, None)["tool"], "abc");
        let exact = "z".repeat(TOOL_MAX);
        assert_eq!(entry(1, "c", &exact, "ok", 0, None)["tool"], exact);
    }

    #[test]
    fn the_log_rolls_over_past_its_size() {
        let dir = scratch();
        let path = dir.join("calls.jsonl");
        std::fs::write(&path, vec![b'x'; usize::try_from(ROLL_AT).unwrap()]).expect("write");
        record(&path, &entry(1, "a", "status", "ok", 1, None));
        assert!(dir.join("calls.jsonl.1").exists());
        assert_eq!(read(&path, None, 10).len(), 1);
    }
}
