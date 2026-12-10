//! The debugger mode's record of Motus's own model calls (operator, 2026-12-10): each request
//! Motus sends to its model and the answer it got, kept for fine-tuning later.
//!
//! On only when `debug.record_prompts` is true. One file per call in `debug\prompts`, sealed for
//! this Windows user with DPAPI, because a request holds what the model was shown (screen text)
//! and what it asked to type. The key travels in a header and is never in a record. A record that
//! cannot be written is skipped with a warning: the call itself never fails for it.
//! `motus debug export` reads them back as JSON lines, oldest first.

use std::io::Write;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

const ENTROPY: &[u8] = b"motus-prompt-record-v1";
/// A record past this size (a request with large pictures) is not kept.
const MAX_RECORD_BYTES: usize = 64 * 1024 * 1024;
/// The version of a record's shape, written in each one.
const SHAPE: u32 = 1;

/// One model call: what was sent, and the reply or why there was none.
pub(crate) struct Call<'a> {
    pub operation_id: &'a str,
    pub model: &'a str,
    pub request: &'a Value,
    /// The HTTP status and body of the reply, or the transport's error.
    pub reply: Result<(u16, &'a str), &'a str>,
    pub at_ms: u128,
    pub duration_ms: u128,
}

/// The record of one call, as JSON.
fn shape(call: &Call<'_>) -> Value {
    let mut record = json!({
        "v": SHAPE,
        "at_ms": call.at_ms,
        "duration_ms": call.duration_ms,
        "operation_id": call.operation_id,
        "model": call.model,
        "request": call.request,
    });
    match call.reply {
        Ok((status, body)) => {
            record["status"] = json!(status);
            // The body as JSON when it is JSON, else as the text it was.
            record["response"] =
                serde_json::from_str::<Value>(body).unwrap_or_else(|_| json!(body));
        }
        Err(error) => record["error"] = json!(error),
    }
    record
}

/// The file name of a record: its time first, so a listing sorts oldest first.
fn file_name(at_ms: u128, unique: &str) -> String {
    let unique: String = unique
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .take(16)
        .collect();
    format!("{at_ms:020}-{unique}.dpapi")
}

/// Seals and writes one record into `dir`. Never panics; the error says why nothing was kept.
pub(crate) fn keep(dir: &Path, call: &Call<'_>) -> Result<PathBuf, String> {
    let plain = serde_json::to_vec(&shape(call)).map_err(|error| error.to_string())?;
    if plain.len() > MAX_RECORD_BYTES {
        return Err(format!(
            "the record has {} bytes, past the {MAX_RECORD_BYTES} kept",
            plain.len()
        ));
    }
    let sealed = win32::dpapi::protect(&plain, ENTROPY).map_err(|error| error.to_string())?;
    std::fs::create_dir_all(dir).map_err(|error| error.to_string())?;
    let path = dir.join(file_name(call.at_ms, &crate::desktop::new_id()));
    let temporary = path.with_extension("dpapi.new");
    if let Err(error) = std::fs::write(&temporary, sealed) {
        let _ = std::fs::remove_file(&temporary);
        return Err(error.to_string());
    }
    std::fs::rename(&temporary, &path).map_err(|error| {
        let _ = std::fs::remove_file(&temporary);
        error.to_string()
    })?;
    Ok(path)
}

/// The sealed records in `dir`, oldest first. A missing folder has none.
pub(crate) fn list(dir: &Path) -> Result<Vec<PathBuf>, String> {
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(format!("{}: {error}", dir.display())),
    };
    let mut files: Vec<PathBuf> = entries
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "dpapi"))
        .collect();
    files.sort();
    Ok(files)
}

/// Writes every record in `dir` to `out` as one JSON line each, oldest first. Returns how many
/// were written and how many could not be read (another user's, damaged, too large).
pub(crate) fn export(dir: &Path, out: &mut dyn Write) -> Result<(usize, usize), String> {
    let (mut written, mut unreadable) = (0, 0);
    for path in list(dir)? {
        let Ok(sealed) = std::fs::read(&path) else {
            unreadable += 1;
            continue;
        };
        if sealed.len() > MAX_RECORD_BYTES.saturating_mul(2) {
            unreadable += 1;
            continue;
        }
        let Ok(plain) = win32::dpapi::unprotect(&sealed, ENTROPY) else {
            unreadable += 1;
            continue;
        };
        if serde_json::from_slice::<Value>(&plain).is_err() {
            unreadable += 1;
            continue;
        }
        out.write_all(&plain)
            .and_then(|()| out.write_all(b"\n"))
            .map_err(|error| error.to_string())?;
        written += 1;
    }
    Ok((written, unreadable))
}

#[cfg(test)]
mod tests {
    use super::{Call, export, file_name, keep, list, shape};
    use serde_json::json;

    fn call<'a>(
        request: &'a serde_json::Value,
        reply: Result<(u16, &'a str), &'a str>,
    ) -> Call<'a> {
        Call {
            operation_id: "op-1",
            model: "anthropic/fast",
            request,
            reply,
            at_ms: 1_765_000_000_000,
            duration_ms: 812,
        }
    }

    #[test]
    fn a_record_holds_the_request_and_the_parsed_answer() {
        let request = json!({ "model": "anthropic/fast", "messages": [{ "role": "user", "content": "hola" }] });
        let record = shape(&call(
            &request,
            Ok((200, r#"{"choices":[{"message":{"content":"ok"}}]}"#)),
        ));
        assert_eq!(record["v"], 1);
        assert_eq!(record["request"], request);
        assert_eq!(record["status"], 200);
        assert_eq!(record["response"]["choices"][0]["message"]["content"], "ok");
        assert!(record.get("error").is_none());
    }

    #[test]
    fn a_reply_that_is_not_json_is_kept_as_text_and_a_failed_call_keeps_its_error() {
        let request = json!({});
        assert_eq!(
            shape(&call(&request, Ok((502, "Bad Gateway"))))["response"],
            "Bad Gateway"
        );
        let failed = shape(&call(&request, Err("connection reset")));
        assert_eq!(failed["error"], "connection reset");
        assert!(failed.get("status").is_none());
    }

    #[test]
    fn file_names_sort_by_time_and_keep_only_plain_characters() {
        let early = file_name(9, "a/b\\c..d");
        let late = file_name(10, "zz");
        assert_eq!(early, "00000000000000000009-abcd.dpapi");
        assert!(early < late);
    }

    #[test]
    fn records_are_sealed_on_disk_and_exported_oldest_first() {
        let dir = std::env::temp_dir().join(format!("motus-prompts-{}", crate::desktop::new_id()));
        let first =
            json!({ "messages": [{ "role": "user", "content": "the secret word is lighthouse" }] });
        let second = json!({ "messages": [{ "role": "user", "content": "second" }] });
        let mut one = call(&first, Ok((200, "{}")));
        let mut two = call(&second, Ok((200, "{}")));
        one.at_ms = 1;
        two.at_ms = 2;
        let path = keep(&dir, &two).unwrap();
        keep(&dir, &one).unwrap();
        let on_disk = std::fs::read(&path).unwrap();
        assert!(!String::from_utf8_lossy(&on_disk).contains("second"));
        assert_eq!(list(&dir).unwrap().len(), 2);
        std::fs::write(dir.join("not-a-record.txt"), "x").unwrap();
        std::fs::write(dir.join("00000000000000000003-damaged.dpapi"), "x").unwrap();
        let mut out = Vec::new();
        assert_eq!(export(&dir, &mut out).unwrap(), (2, 1));
        let text = String::from_utf8(out).unwrap();
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 2);
        assert!(lines[0].contains("lighthouse"));
        assert!(lines[1].contains("second"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_missing_folder_has_no_records() {
        let dir = std::env::temp_dir().join("motus-prompts-none-such");
        assert!(list(&dir).unwrap().is_empty());
        assert_eq!(export(&dir, &mut Vec::new()).unwrap(), (0, 0));
    }
}
