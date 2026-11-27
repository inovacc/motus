//! The clipboard tools' own logic: the history of what Motus read from and put on the clipboard,
//! and the answers of `clipboard_read`, `clipboard_copy` and `clipboard_history`.
//!
//! The history is held in memory only: it is never written to disk, it holds at most
//! [`MAX_ENTRIES`] entries (the oldest goes first), and the emergency stop clears it. Clipboard
//! text is like typed text: it is returned to the caller that asked for it and nowhere else. It
//! is never logged and never put in a step; a step carries counts only ([`text_parameters`]).
//!
//! The Windows clipboard is reached through [`Board`], so the answers are tested with one that
//! touches nothing.

use std::collections::VecDeque;
use std::sync::Mutex;

use serde::Serialize;
use serde_json::{Value, json};

use crate::code;

/// The most entries the history holds.
pub const MAX_ENTRIES: usize = 100;
/// How many entries `clipboard_history` returns when it is not told.
pub const DEFAULT_LIMIT: usize = 20;
/// The most text, in bytes, one entry holds.
pub const MAX_TEXT_BYTES: usize = 1024 * 1024;

/// One explicit Motus read or copy.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Entry {
    pub id: String,
    /// `read` or `copy`.
    pub source: String,
    pub text: String,
    pub created_at_unix_ms: u64,
}

/// The entries, oldest first. Memory only.
#[derive(Debug, Default)]
pub struct History {
    entries: VecDeque<Entry>,
}

impl History {
    /// Adds an entry, dropping the oldest ones beyond [`MAX_ENTRIES`]. Text over
    /// [`MAX_TEXT_BYTES`] is refused and nothing is added.
    pub fn record(
        &mut self,
        source: &str,
        text: &str,
        id: String,
        created_at_unix_ms: u64,
    ) -> Result<Entry, String> {
        if text.len() > MAX_TEXT_BYTES {
            return Err("clipboard text exceeds 1 MiB".into());
        }
        let entry = Entry {
            id,
            source: source.to_owned(),
            text: text.to_owned(),
            created_at_unix_ms,
        };
        self.entries.push_back(entry.clone());
        while self.entries.len() > MAX_ENTRIES {
            self.entries.pop_front();
        }
        Ok(entry)
    }

    /// The newest `limit` entries (1 to [`MAX_ENTRIES`]), newest first.
    pub fn recent(&self, limit: usize) -> Vec<Entry> {
        self.entries
            .iter()
            .rev()
            .take(limit.clamp(1, MAX_ENTRIES))
            .cloned()
            .collect()
    }

    pub fn get(&self, id: &str) -> Option<Entry> {
        self.entries.iter().find(|entry| entry.id == id).cloned()
    }

    /// Forgets everything (the emergency stop).
    pub fn clear(&mut self) {
        self.entries.clear();
    }

    #[cfg(test)]
    fn len(&self) -> usize {
        self.entries.len()
    }
}

/// The text clipboard. The program's is [`SystemBoard`]; a test brings its own.
pub trait Board {
    /// The Unicode text on the clipboard; `None` when it holds none.
    fn read_text(&self) -> Result<Option<String>, String>;
    fn write_text(&self, text: &str) -> Result<(), String>;
}

/// The Windows clipboard.
pub struct SystemBoard;

impl Board for SystemBoard {
    fn read_text(&self) -> Result<Option<String>, String> {
        win32::clipboard::read_text().map_err(|e| e.to_string())
    }

    fn write_text(&self, text: &str) -> Result<(), String> {
        win32::clipboard::write_text(text).map_err(|e| e.to_string())
    }
}

/// What a step may say about clipboard text: how much, never which.
pub fn text_parameters(text: &str) -> Value {
    json!({
        "characters": text.chars().count(),
        "lines": text.lines().count(),
        "content_recorded": false,
    })
}

/// A refusal in the engine's shape, with `error` carrying the same sentence as `detail` (the
/// field the answers of these tools had before).
pub fn refusal(action: &str, code: &'static str, detail: String) -> Value {
    let mut report = code::refusal(action, code, detail);
    report["error"] = report["detail"].clone();
    report
}

fn failed(action: &str, error: String) -> Value {
    json!({ "action": action, "status": "failed", "code": code::FAILED, "error": error })
}

fn record(
    history: &Mutex<History>,
    source: &str,
    text: &str,
    id: String,
    now_ms: u64,
) -> Result<Entry, String> {
    history
        .lock()
        .map_err(|_| "clipboard history is unavailable".to_owned())?
        .record(source, text, id, now_ms)
}

/// `clipboard_read`: the clipboard's text, recorded as a `read` entry.
pub fn read(board: &dyn Board, history: &Mutex<History>, id: String, now_ms: u64) -> Value {
    match board.read_text() {
        Ok(Some(text)) => match record(history, "read", &text, id, now_ms) {
            Ok(entry) => json!({
                "action": "clipboard_read",
                "status": "read",
                "code": code::OK,
                "entry": entry,
            }),
            Err(error) => failed("clipboard_read", error),
        },
        Ok(None) => json!({
            "action": "clipboard_read",
            "status": "empty_or_non_text",
            "code": code::OK,
        }),
        Err(error) => failed("clipboard_read", error),
    }
}

/// `clipboard_copy`: `text` on the clipboard, recorded as a `copy` entry. Text the history would
/// refuse is refused before the clipboard changes.
pub fn copy(
    board: &dyn Board,
    history: &Mutex<History>,
    text: &str,
    id: String,
    now_ms: u64,
) -> Value {
    if text.len() > MAX_TEXT_BYTES {
        return refusal(
            "clipboard_copy",
            code::INVALID,
            "clipboard text exceeds 1 MiB".into(),
        );
    }
    if let Err(error) = board.write_text(text) {
        return failed("clipboard_copy", error);
    }
    match record(history, "copy", text, id, now_ms) {
        Ok(entry) => json!({
            "action": "clipboard_copy",
            "status": "copied",
            "code": code::OK,
            "entry": entry,
        }),
        Err(error) => {
            let mut report = failed("clipboard_copy", error);
            report["clipboard_changed"] = json!(true);
            report
        }
    }
}

/// `clipboard_history`: the newest entries, newest first.
pub fn recent(history: &Mutex<History>, limit: Option<usize>) -> Value {
    match history.lock() {
        Ok(history) => json!({
            "action": "clipboard_history",
            "code": code::OK,
            "entries": history.recent(limit.unwrap_or(DEFAULT_LIMIT)),
        }),
        Err(_) => json!({
            "action": "clipboard_history",
            "code": code::FAILED,
            "error": "clipboard history is unavailable",
        }),
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use super::*;

    /// A clipboard in memory: no test reads or writes the real one.
    struct Fake {
        text: RefCell<Option<String>>,
        fail: bool,
    }

    impl Fake {
        fn holding(text: Option<&str>) -> Self {
            Self {
                text: RefCell::new(text.map(str::to_owned)),
                fail: false,
            }
        }
    }

    impl Board for Fake {
        fn read_text(&self) -> Result<Option<String>, String> {
            if self.fail {
                return Err("clipboard remained busy".into());
            }
            Ok(self.text.borrow().clone())
        }

        fn write_text(&self, text: &str) -> Result<(), String> {
            if self.fail {
                return Err("clipboard remained busy".into());
            }
            *self.text.borrow_mut() = Some(text.to_owned());
            Ok(())
        }
    }

    fn history() -> Mutex<History> {
        Mutex::new(History::default())
    }

    #[test]
    fn the_history_keeps_the_newest_hundred_and_lists_newest_first() {
        let mut h = History::default();
        for n in 0..(MAX_ENTRIES + 5) {
            h.record("copy", &format!("t{n}"), format!("id{n}"), n as u64)
                .expect("recorded");
        }
        assert_eq!(h.len(), MAX_ENTRIES);
        assert!(h.get("id4").is_none(), "the oldest five are gone");
        assert!(h.get("id5").is_some());
        let recent = h.recent(3);
        let ids: Vec<&str> = recent.iter().map(|e| e.id.as_str()).collect();
        assert_eq!(ids, ["id104", "id103", "id102"]);
    }

    #[test]
    fn the_limit_is_clamped_to_one_through_one_hundred() {
        let mut h = History::default();
        for n in 0..3 {
            h.record("read", "x", format!("id{n}"), 0)
                .expect("recorded");
        }
        assert_eq!(h.recent(0).len(), 1, "0 is raised to 1");
        assert_eq!(
            h.recent(1_000).len(),
            3,
            "more than held returns what is held"
        );
        for n in 3..150 {
            h.record("read", "x", format!("id{n}"), 0)
                .expect("recorded");
        }
        assert_eq!(h.recent(1_000).len(), MAX_ENTRIES);
    }

    #[test]
    fn text_over_a_mebibyte_is_not_recorded() {
        let mut h = History::default();
        let big = "a".repeat(MAX_TEXT_BYTES + 1);
        assert!(h.record("copy", &big, "id".into(), 0).is_err());
        assert_eq!(h.len(), 0);
        assert!(
            h.record("copy", &big[..MAX_TEXT_BYTES], "id".into(), 0)
                .is_ok()
        );
    }

    #[test]
    fn clearing_forgets_every_entry() {
        let mut h = History::default();
        h.record("copy", "secret", "a".into(), 0).expect("recorded");
        h.clear();
        assert_eq!(h.len(), 0);
        assert!(h.get("a").is_none());
        assert!(h.recent(20).is_empty());
    }

    #[test]
    fn a_read_answers_with_the_entry_and_records_it() {
        let board = Fake::holding(Some("hello"));
        let h = history();
        let answer = read(&board, &h, "e1".into(), 42);
        assert_eq!(answer["status"], "read");
        assert_eq!(answer["code"], "ok");
        assert_eq!(answer["entry"]["id"], "e1");
        assert_eq!(answer["entry"]["source"], "read");
        assert_eq!(answer["entry"]["text"], "hello");
        assert_eq!(answer["entry"]["created_at_unix_ms"], 42);
        assert_eq!(h.lock().expect("lock").len(), 1);
    }

    #[test]
    fn a_clipboard_without_text_is_empty_or_non_text_and_records_nothing() {
        let h = history();
        let answer = read(&Fake::holding(None), &h, "e1".into(), 0);
        assert_eq!(answer["status"], "empty_or_non_text");
        assert_eq!(h.lock().expect("lock").len(), 0);
    }

    #[test]
    fn a_busy_clipboard_is_a_failure_that_records_nothing() {
        let mut board = Fake::holding(Some("x"));
        board.fail = true;
        let h = history();
        let answer = read(&board, &h, "e1".into(), 0);
        assert_eq!(answer["status"], "failed");
        assert_eq!(answer["code"], "failed");
        assert!(answer["error"].as_str().is_some_and(|e| e.contains("busy")));
        assert_eq!(h.lock().expect("lock").len(), 0);
        let copied = copy(&board, &h, "y", "e2".into(), 0);
        assert_eq!(copied["status"], "failed");
        assert_eq!(h.lock().expect("lock").len(), 0);
    }

    #[test]
    fn a_copy_puts_the_text_on_the_clipboard_and_records_a_copy_entry() {
        let board = Fake::holding(Some("before"));
        let h = history();
        let answer = copy(&board, &h, "after", "e1".into(), 7);
        assert_eq!(answer["status"], "copied");
        assert_eq!(answer["entry"]["source"], "copy");
        assert_eq!(answer["entry"]["text"], "after");
        assert_eq!(board.text.borrow().as_deref(), Some("after"));
    }

    #[test]
    fn a_copy_too_big_for_the_history_leaves_the_clipboard_alone() {
        let board = Fake::holding(Some("before"));
        let h = history();
        let answer = copy(&board, &h, &"a".repeat(MAX_TEXT_BYTES + 1), "e1".into(), 0);
        assert_eq!(answer["status"], "refused");
        assert_eq!(answer["code"], "invalid");
        assert_eq!(answer["error"], answer["detail"]);
        assert_eq!(board.text.borrow().as_deref(), Some("before"));
    }

    #[test]
    fn the_history_answer_lists_entries_newest_first_with_a_default_of_twenty() {
        let h = history();
        for n in 0..25 {
            h.lock()
                .expect("lock")
                .record("copy", "x", format!("id{n}"), n)
                .expect("recorded");
        }
        let answer = recent(&h, None);
        let entries = answer["entries"].as_array().expect("entries");
        assert_eq!(entries.len(), DEFAULT_LIMIT);
        assert_eq!(entries[0]["id"], "id24");
        assert_eq!(
            recent(&h, Some(2))["entries"].as_array().expect("e").len(),
            2
        );
    }

    #[test]
    fn a_step_says_how_much_text_and_never_which() {
        let secret = "hunter2\nsecond line";
        let parameters = text_parameters(secret);
        assert_eq!(parameters["characters"], 19);
        assert_eq!(parameters["lines"], 2);
        assert_eq!(parameters["content_recorded"], false);
        let said = parameters.to_string();
        assert!(!said.contains("hunter2"));
        assert!(!said.contains("second"));
    }

    #[test]
    fn a_refusal_carries_the_sentence_as_detail_and_as_error() {
        let r = refusal("clipboard_read", code::EMERGENCY_STOP, "stopped".into());
        assert_eq!(r["status"], "refused");
        assert_eq!(r["code"], "emergency_stop");
        assert_eq!(r["detail"], "stopped");
        assert_eq!(r["error"], "stopped");
    }
}
