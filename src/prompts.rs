//! The debugger mode's record of Motus's own model calls (operator, 2026-12-10): each request
//! Motus sends to its model and the answer it got, kept for fine-tuning later.
//!
//! On only when `debug.record_prompts` is true. One file per call in `debug\prompts`, sealed for
//! this Windows user with DPAPI, because a request holds what the model was shown (screen text)
//! and what it asked to type. The key travels in a header and is never in a record. A record that
//! cannot be written is skipped with a warning: the call itself never fails for it. Past 2 GiB in
//! the folder the oldest records are removed.
//! `motus debug export` reads them back as JSON lines, oldest first.

use std::io::Write;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

const ENTROPY: &[u8] = b"motus-prompt-record-v1";
/// A record past this size (a request with large pictures) is not kept.
const MAX_RECORD_BYTES: usize = 64 * 1024 * 1024;
/// The most the folder keeps; past it the oldest records are removed (2 GiB).
const MAX_FOLDER_BYTES: u64 = 2 * 1024 * 1024 * 1024;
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

/// Seals and writes one record into `dir`, then removes the oldest records while the folder holds
/// more than [`MAX_FOLDER_BYTES`]. Never panics; the error says why nothing was kept.
pub(crate) fn keep(dir: &Path, call: &Call<'_>) -> Result<PathBuf, String> {
    let path = write(dir, call)?;
    prune(dir, MAX_FOLDER_BYTES, &path);
    Ok(path)
}

/// Removes the oldest records, never `kept`, until the folder's records hold at most `most`
/// bytes. Returns how many were removed.
fn prune(dir: &Path, most: u64, kept: &Path) -> usize {
    let Ok(files) = list(dir) else {
        return 0;
    };
    let sized: Vec<(PathBuf, u64)> = files
        .into_iter()
        .filter_map(|path| std::fs::metadata(&path).ok().map(|meta| (path, meta.len())))
        .collect();
    let mut total: u64 = sized
        .iter()
        .map(|(_, size)| *size)
        .fold(0, u64::saturating_add);
    let mut removed = 0;
    for (path, size) in &sized {
        if total <= most {
            break;
        }
        if path == kept {
            continue;
        }
        if std::fs::remove_file(path).is_ok() {
            total = total.saturating_sub(*size);
            removed += 1;
        }
    }
    removed
}

/// Seals and writes one record into `dir`.
fn write(dir: &Path, call: &Call<'_>) -> Result<PathBuf, String> {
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

/// Records that could not be read, counted by cause (BUG-112: one number hid which).
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Unread {
    /// The file could not be opened or read.
    pub file: usize,
    /// Larger than any record Motus keeps.
    pub large: usize,
    /// Windows would not unseal it: sealed under another Windows account, or damaged.
    pub sealed: usize,
    /// Unsealed, but not a record.
    pub not_record: usize,
}

impl Unread {
    pub(crate) fn total(self) -> usize {
        self.file + self.large + self.sealed + self.not_record
    }

    /// One line per cause that happened; none when every record was read.
    pub(crate) fn lines(self) -> Vec<String> {
        let mut lines = Vec::new();
        if self.sealed > 0 {
            lines.push(format!(
                "{} records Windows would not unseal: a record opens only under the Windows account \
                 that ran Motus when it was written; run this under that account (or the record is \
                 damaged)",
                self.sealed
            ));
        }
        if self.file > 0 {
            lines.push(format!("{} record files could not be read", self.file));
        }
        if self.large > 0 {
            lines.push(format!(
                "{} record files are larger than any record Motus keeps",
                self.large
            ));
        }
        if self.not_record > 0 {
            lines.push(format!(
                "{} records are not records Motus wrote",
                self.not_record
            ));
        }
        lines
    }

    fn count(&mut self, why: Why) {
        match why {
            Why::File => self.file += 1,
            Why::Large => self.large += 1,
            Why::Sealed => self.sealed += 1,
            Why::NotRecord => self.not_record += 1,
        }
    }
}

/// Why one record could not be read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Why {
    File,
    Large,
    Sealed,
    NotRecord,
}

/// One record, unsealed: its plain bytes and the record they hold.
fn open(path: &Path) -> Result<(Vec<u8>, Value), Why> {
    let sealed = std::fs::read(path).map_err(|_| Why::File)?;
    if sealed.len() > MAX_RECORD_BYTES.saturating_mul(2) {
        return Err(Why::Large);
    }
    let plain = win32::dpapi::unprotect(&sealed, ENTROPY).map_err(|_| Why::Sealed)?;
    let record = serde_json::from_slice::<Value>(&plain).map_err(|_| Why::NotRecord)?;
    Ok((plain, record))
}

/// Writes every record in `dir` to `out` as one JSON line each, oldest first. Returns how many
/// were written and the ones that could not be read, by cause.
pub(crate) fn export(dir: &Path, out: &mut dyn Write) -> Result<(usize, Unread), String> {
    let (mut written, mut unread) = (0, Unread::default());
    for path in list(dir)? {
        let plain = match open(&path) {
            Ok((plain, _)) => plain,
            Err(why) => {
                unread.count(why);
                continue;
            }
        };
        out.write_all(&plain)
            .and_then(|()| out.write_all(b"\n"))
            .map_err(|error| error.to_string())?;
        written += 1;
    }
    Ok((written, unread))
}

/// What one recorded call sent, in characters by part, and what it cost: counts, never the text.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Sizes {
    pub operation_id: String,
    /// The rules given to the model.
    pub system: usize,
    /// The definitions of the tools offered.
    pub tools: usize,
    /// The objective and what callers said.
    pub user: usize,
    /// What the model said before: its texts and its tool calls.
    pub assistant: usize,
    /// The tools' answers in the conversation, by tool name: characters and how many answers.
    pub results: std::collections::BTreeMap<String, (usize, usize)>,
    pub input_tokens: u64,
    pub output_tokens: u64,
}

impl Sizes {
    /// The characters of every tool answer.
    pub fn results_chars(&self) -> usize {
        self.results
            .values()
            .fold(0usize, |sum, (chars, _)| sum.saturating_add(*chars))
    }

    /// Adds `other`'s counts to these; the operation id is left as it is.
    pub fn add(&mut self, other: &Sizes) {
        self.system = self.system.saturating_add(other.system);
        self.tools = self.tools.saturating_add(other.tools);
        self.user = self.user.saturating_add(other.user);
        self.assistant = self.assistant.saturating_add(other.assistant);
        for (name, (chars, answers)) in &other.results {
            let slot = self.results.entry(name.clone()).or_default();
            slot.0 = slot.0.saturating_add(*chars);
            slot.1 = slot.1.saturating_add(*answers);
        }
        self.input_tokens = self.input_tokens.saturating_add(other.input_tokens);
        self.output_tokens = self.output_tokens.saturating_add(other.output_tokens);
    }
}

/// The characters of a message's content: of the text when it is text, else of its JSON.
fn chars_of(value: &Value) -> usize {
    match value {
        Value::Null => 0,
        Value::String(text) => text.chars().count(),
        other => other.to_string().chars().count(),
    }
}

/// The sizes of one record ([`shape`]): its request's parts and the usage its reply reported.
pub(crate) fn sizes(record: &Value) -> Sizes {
    let request = &record["request"];
    let mut sizes = Sizes {
        operation_id: record["operation_id"]
            .as_str()
            .unwrap_or_default()
            .to_owned(),
        tools: chars_of(&request["tools"]),
        input_tokens: record["response"]["usage"]["prompt_tokens"]
            .as_u64()
            .unwrap_or(0),
        output_tokens: record["response"]["usage"]["completion_tokens"]
            .as_u64()
            .unwrap_or(0),
        ..Sizes::default()
    };
    // Which tool a call id belongs to: the model's earlier messages name it.
    let mut names = std::collections::BTreeMap::new();
    for message in request["messages"].as_array().into_iter().flatten() {
        let content = chars_of(&message["content"]);
        match message["role"].as_str() {
            Some("system") => sizes.system = sizes.system.saturating_add(content),
            Some("assistant") => {
                for call in message["tool_calls"].as_array().into_iter().flatten() {
                    if let (Some(id), Some(name)) =
                        (call["id"].as_str(), call["function"]["name"].as_str())
                    {
                        names.insert(id.to_owned(), name.to_owned());
                    }
                }
                sizes.assistant = sizes
                    .assistant
                    .saturating_add(content)
                    .saturating_add(chars_of(&message["tool_calls"]));
            }
            Some("tool") => {
                let name = message["tool_call_id"]
                    .as_str()
                    .and_then(|id| names.get(id))
                    .cloned()
                    .unwrap_or_else(|| "unknown".to_owned());
                let slot = sizes.results.entry(name).or_default();
                slot.0 = slot.0.saturating_add(content);
                slot.1 = slot.1.saturating_add(1);
            }
            _ => sizes.user = sizes.user.saturating_add(content),
        }
    }
    sizes
}

/// The sizes of every record in `dir`, oldest first, and the ones that could not be read, by cause.
pub(crate) fn all_sizes(dir: &Path) -> Result<(Vec<Sizes>, Unread), String> {
    let (mut read, mut unread) = (Vec::new(), Unread::default());
    for path in list(dir)? {
        match open(&path) {
            Ok((_, record)) => read.push(sizes(&record)),
            Err(why) => unread.count(why),
        }
    }
    Ok((read, unread))
}
#[cfg(test)]
mod tests {
    use super::{Call, ENTROPY, Unread, all_sizes, export, file_name, keep, list, prune, shape};
    use serde_json::json;

    #[test]
    fn the_sizes_of_a_call_are_counts_by_part_and_name_the_tool_of_each_answer() {
        let record = json!({
            "operation_id": "op1",
            "request": {
                "tools": [{ "name": "a" }],
                "messages": [
                    { "role": "system", "content": "rules" },
                    { "role": "user", "content": "do it" },
                    { "role": "assistant", "content": null, "tool_calls": [
                        { "id": "c1", "function": { "name": "windows_inspect", "arguments": "{}" } },
                        { "id": "c2", "function": { "name": "screen_text", "arguments": "{}" } }] },
                    { "role": "tool", "tool_call_id": "c1", "content": "0123456789" },
                    { "role": "tool", "tool_call_id": "c2", "content": "áé" },
                    { "role": "tool", "tool_call_id": "c1", "content": "012" },
                    { "role": "tool", "tool_call_id": "gone", "content": "x" },
                ],
            },
            "response": { "usage": { "prompt_tokens": 40, "completion_tokens": 3 } },
        });
        let sizes = super::sizes(&record);
        assert_eq!(sizes.operation_id, "op1");
        assert_eq!((sizes.system, sizes.user), (5, 5));
        assert_eq!(sizes.tools, r#"[{"name":"a"}]"#.len());
        assert!(sizes.assistant > 0);
        assert_eq!(sizes.results["windows_inspect"], (13, 2));
        // Characters, not bytes.
        assert_eq!(sizes.results["screen_text"], (2, 1));
        assert_eq!(sizes.results["unknown"], (1, 1));
        assert_eq!(sizes.results_chars(), 16);
        assert_eq!((sizes.input_tokens, sizes.output_tokens), (40, 3));
        let mut total = super::Sizes::default();
        total.add(&sizes);
        total.add(&sizes);
        assert_eq!(total.results["windows_inspect"], (26, 4));
        assert_eq!(total.input_tokens, 80);
        // A record with no request or reply counts nothing.
        assert_eq!(super::sizes(&json!({})), super::Sizes::default());
    }

    #[test]
    fn past_the_folder_limit_the_oldest_records_go_and_the_new_one_stays() {
        let dir =
            std::env::temp_dir().join(format!("motus-prompts-prune-{}", crate::desktop::new_id()));
        std::fs::create_dir_all(&dir).unwrap();
        for n in 1..=4 {
            std::fs::write(dir.join(format!("{n:020}-x.dpapi")), [0u8; 10]).unwrap();
        }
        let newest = dir.join(format!("{:020}-x.dpapi", 4));
        // 40 bytes held, 25 allowed: the two oldest go.
        assert_eq!(prune(&dir, 25, &newest), 2);
        let left = list(&dir).unwrap();
        assert_eq!(left.len(), 2);
        assert!(left.contains(&newest));
        // At the limit exactly, nothing goes; one past it, the oldest goes but never the new one.
        assert_eq!(prune(&dir, 20, &newest), 0);
        assert_eq!(prune(&dir, 19, &newest), 1);
        assert_eq!(prune(&dir, 0, &newest), 0);
        assert_eq!(list(&dir).unwrap(), vec![newest]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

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
        let (written, unread) = export(&dir, &mut out).unwrap();
        assert_eq!(written, 2);
        // BUG-112: each cause is counted on its own and said in words.
        assert_eq!(
            unread,
            Unread {
                sealed: 1,
                ..Unread::default()
            }
        );
        assert_eq!(unread.total(), 1);
        assert!(unread.lines()[0].starts_with("1 records Windows would not unseal"));
        // Unsealed but not a record, and a file that is not a file: counted apart.
        let sealed = win32::dpapi::protect(b"not a record", ENTROPY).unwrap();
        std::fs::write(dir.join("00000000000000000004-not-json.dpapi"), sealed).unwrap();
        std::fs::create_dir(dir.join("00000000000000000005-folder.dpapi")).unwrap();
        let (read, unread) = all_sizes(&dir).unwrap();
        assert_eq!(read.len(), 2);
        assert_eq!(
            unread,
            Unread {
                file: 1,
                sealed: 1,
                not_record: 1,
                ..Unread::default()
            }
        );
        assert_eq!(unread.lines().len(), 3);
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
        let (written, unread) = export(&dir, &mut Vec::new()).unwrap();
        assert_eq!((written, unread.total()), (0, 0));
        assert!(unread.lines().is_empty());
    }
}
