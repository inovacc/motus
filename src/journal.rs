//! The operation journal: the last reports, in memory and as JSON lines in
//! `%LOCALAPPDATA%\Motus\operations.jsonl`, so `actions_status` and idempotency keys survive a
//! restart.
//!
//! A report holds no typed text and no screen content — counts, positions, statuses, field
//! kinds — so persisting it keeps the brief's rule of not storing what the person or agent
//! typed. Writing is best effort: a journal that cannot be written costs persistence, never an
//! action.

use std::collections::VecDeque;
use std::io::Write;
use std::path::PathBuf;

use serde_json::Value;

/// Reports kept in memory and after a compaction.
pub const KEEP: usize = 256;
/// The longest idempotency key accepted.
pub const MAX_KEY: usize = 128;

/// The scope of a line written before scopes existed: every such line was a local caller's.
pub const LOCAL_SCOPE: &str = "local";

#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    /// Whose entry this is (`Caller::scope`); keys and operation ids are looked up within it.
    pub scope: String,
    pub key: Option<String>,
    pub report: Value,
}

impl Entry {
    fn operation_id(&self) -> Option<&str> {
        self.report.get("operation_id").and_then(Value::as_str)
    }
}

pub struct Journal {
    path: Option<PathBuf>,
    entries: VecDeque<Entry>,
    /// Lines in the file; compacted back to `KEEP` when it passes `4 * KEEP`.
    lines: usize,
}

/// Whether `key` is a usable idempotency key: 1 to 128 visible ASCII characters.
pub fn valid_key(key: &str) -> bool {
    !key.is_empty() && key.len() <= MAX_KEY && key.bytes().all(|b| b.is_ascii_graphic())
}

impl Journal {
    /// Opens the journal, loading the last `KEEP` well-formed entries; entries from an earlier
    /// run are marked `from_previous_run`. A missing file is an empty journal; lines that do
    /// not parse are skipped.
    pub fn open(path: Option<PathBuf>) -> Self {
        let mut entries = VecDeque::new();
        let mut lines = 0;
        if let Some(text) = path.as_ref().and_then(|p| std::fs::read_to_string(p).ok()) {
            for line in text.lines().filter(|l| !l.trim().is_empty()) {
                lines += 1;
                let Ok(v) = serde_json::from_str::<Value>(line) else {
                    continue;
                };
                let Some(mut report) = v.get("report").cloned() else {
                    continue;
                };
                if !report.is_object() {
                    continue;
                }
                report["from_previous_run"] = Value::Bool(true);
                // A report written before reports had a `code` gets one from its status.
                crate::code::backfill(&mut report);
                let key = v.get("key").and_then(Value::as_str).map(str::to_owned);
                let scope = v
                    .get("scope")
                    .and_then(Value::as_str)
                    .unwrap_or(LOCAL_SCOPE)
                    .to_owned();
                if entries.len() == KEEP {
                    entries.pop_front();
                }
                entries.push_back(Entry { scope, key, report });
            }
        }
        Self {
            path,
            entries,
            lines,
        }
    }

    pub fn push(&mut self, entry: Entry) {
        if self.entries.len() == KEEP {
            self.entries.pop_front();
        }
        let line = line_of(&entry);
        self.entries.push_back(entry);
        let Some(path) = self.path.clone() else {
            return;
        };
        if self.lines + 1 > 4 * KEEP {
            self.compact(&path);
            return;
        }
        let appended = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
            .and_then(|mut f| f.write_all(line.as_bytes()));
        match appended {
            Ok(()) => self.lines += 1,
            Err(e) => tracing::warn!(path = %path.display(), error = %e, "journal not written"),
        }
    }

    /// Rewrites the file with what is in memory, through a temporary file so a crash leaves
    /// either the old or the new journal.
    fn compact(&mut self, path: &PathBuf) {
        let tmp = path.with_extension("jsonl.tmp");
        let text: String = self.entries.iter().map(line_of).collect();
        let done = std::fs::write(&tmp, text).and_then(|()| std::fs::rename(&tmp, path));
        match done {
            Ok(()) => self.lines = self.entries.len(),
            Err(e) => tracing::warn!(path = %path.display(), error = %e, "journal not compacted"),
        }
    }

    /// The latest entry of `scope` for `key`; another scope's key is not seen.
    pub fn by_key(&self, scope: &str, key: &str) -> Option<&Entry> {
        self.entries
            .iter()
            .rev()
            .find(|e| e.scope == scope && e.key.as_deref() == Some(key))
    }

    /// The entry of `scope` for `operation_id`; another scope's operation is not seen.
    pub fn by_id(&self, scope: &str, operation_id: &str) -> Option<&Entry> {
        self.entries
            .iter()
            .rev()
            .find(|e| e.scope == scope && e.operation_id() == Some(operation_id))
    }

    #[cfg_attr(
        not(feature = "server"),
        allow(dead_code, reason = "used by the MCP server only")
    )]
    pub fn recent(&self, scope: &str, n: usize) -> Vec<Value> {
        self.entries
            .iter()
            .rev()
            .filter(|e| e.scope == scope)
            .take(n)
            .map(|e| e.report.clone())
            .collect()
    }
}

fn line_of(entry: &Entry) -> String {
    let mut line = serde_json::json!({
        "scope": entry.scope,
        "key": entry.key,
        "report": entry.report,
    })
    .to_string();
    line.push('\n');
    line
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "motus-journal-{name}-{}-{}",
            std::process::id(),
            crate::rng::Rng::from_entropy().next_u64()
        ));
        std::fs::create_dir_all(&dir).expect("temp dir");
        dir.join("operations.jsonl")
    }

    fn entry(id: &str, key: Option<&str>) -> Entry {
        scoped("local", id, key)
    }

    fn scoped(scope: &str, id: &str, key: Option<&str>) -> Entry {
        Entry {
            scope: scope.to_owned(),
            key: key.map(str::to_owned),
            report: json!({ "operation_id": id, "status": "completed" }),
        }
    }

    #[test]
    fn one_scope_never_sees_the_keys_or_operations_of_another() {
        let mut j = Journal::open(None);
        j.push(scoped("local", "op-1", Some("same")));
        j.push(scoped("peer:lab", "op-2", Some("same")));
        assert_eq!(
            j.by_key("local", "same")
                .map(|e| e.report["operation_id"].clone()),
            Some(json!("op-1"))
        );
        assert_eq!(
            j.by_key("peer:lab", "same")
                .map(|e| e.report["operation_id"].clone()),
            Some(json!("op-2"))
        );
        assert!(j.by_key("peer:other", "same").is_none());
        assert!(j.by_id("peer:lab", "op-1").is_none(), "another scope's id");
        assert!(j.by_id("local", "op-1").is_some());
        assert_eq!(j.recent("local", 10).len(), 1);
        assert_eq!(j.recent("peer:lab", 10)[0]["operation_id"], "op-2");
        assert!(j.recent("task:x", 10).is_empty());
    }

    #[test]
    fn the_scope_is_written_and_a_line_without_one_loads_as_local() {
        let path = temp("scope");
        let mut j = Journal::open(Some(path.clone()));
        j.push(scoped("peer:lab", "op-1", Some("k")));
        let text = std::fs::read_to_string(&path).expect("read");
        let written: Value =
            serde_json::from_str(text.lines().next().expect("line")).expect("json");
        assert_eq!(written["scope"], "peer:lab");
        std::fs::write(
            &path,
            "{\"key\":\"old\",\"report\":{\"operation_id\":\"op-0\",\"status\":\"completed\"}}\n",
        )
        .expect("seed");
        let again = Journal::open(Some(path.clone()));
        assert!(again.by_key("local", "old").is_some());
        assert!(again.by_key("peer:lab", "old").is_none());
        let _ = std::fs::remove_dir_all(path.parent().expect("dir"));
    }

    #[test]
    fn keys_are_short_visible_ascii() {
        assert!(valid_key("order-42/step:3"));
        assert!(valid_key(&"k".repeat(MAX_KEY)));
        for bad in ["", "has space", "tab\t", "ção", &"k".repeat(MAX_KEY + 1)] {
            assert!(!valid_key(bad), "{bad:?}");
        }
    }

    #[test]
    fn entries_survive_a_reopen_and_are_marked() {
        let path = temp("reopen");
        let mut j = Journal::open(Some(path.clone()));
        j.push(entry("op-1", Some("k1")));
        j.push(entry("op-2", None));
        assert_eq!(
            j.by_key("local", "k1")
                .map(|e| e.report["from_previous_run"].clone()),
            Some(Value::Null)
        );
        let again = Journal::open(Some(path.clone()));
        let e = again.by_key("local", "k1").expect("key survives");
        assert_eq!(e.report["operation_id"], "op-1");
        assert_eq!(e.report["from_previous_run"], true);
        assert!(again.by_id("local", "op-2").is_some());
        assert_eq!(again.recent("local", 1)[0]["operation_id"], "op-2");
        let _ = std::fs::remove_dir_all(path.parent().expect("dir"));
    }

    #[test]
    fn the_file_stays_bounded_and_bad_lines_are_skipped() {
        let path = temp("bounded");
        std::fs::write(&path, "not json\n{\"report\": 5}\n\n").expect("seed");
        let mut j = Journal::open(Some(path.clone()));
        assert!(j.recent("local", 10).is_empty());
        for n in 0..(4 * KEEP + 10) {
            j.push(entry(&format!("op-{n}"), Some(&format!("k{n}"))));
        }
        let lines = std::fs::read_to_string(&path)
            .expect("read")
            .lines()
            .count();
        assert!(lines <= 4 * KEEP, "{lines} lines");
        let again = Journal::open(Some(path.clone()));
        assert_eq!(again.recent("local", KEEP + 5).len(), KEEP);
        assert!(
            again
                .by_key("local", &format!("k{}", 4 * KEEP + 9))
                .is_some()
        );
        assert!(again.by_key("local", "k0").is_none());
        let _ = std::fs::remove_dir_all(path.parent().expect("dir"));
    }

    #[test]
    fn the_latest_entry_for_a_key_wins_and_no_path_means_memory_only() {
        let mut j = Journal::open(None);
        j.push(entry("op-1", Some("same")));
        j.push(entry("op-2", Some("same")));
        assert_eq!(
            j.by_key("local", "same")
                .map(|e| e.report["operation_id"].clone()),
            Some(json!("op-2"))
        );
        assert!(j.by_id("local", "op-1").is_some());
    }
}
