//! The notices of this Motus process (BACKLOG M-21): what happened that a person may want to
//! know, with a severity, grouped, rate limited and kept as a short history. A notice's text is
//! made of codes and ids only: never typed text, a window title or what the screen shows.
//!
//! The history is kept in `notices.json` beside the operations database, written after every
//! post, so it is still there after a restart. Two processes overwrite each other's file.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, OnceLock};

use serde_json::{Value, json};

pub const SEVERITIES: [&str; 3] = ["info", "warning", "critical"];
/// How many notices the history keeps.
const KEPT: usize = 200;
/// A repeat of the same group and text within this time is the same notice, counted.
const GROUP_MS: i64 = 60_000;
/// How many notices of one scope pass in [`GROUP_MS`]; a critical one always passes.
const PASS: usize = 5;

#[derive(Debug, Clone, PartialEq, Eq)]
struct Notice {
    scope: String,
    severity: usize,
    group: String,
    text: String,
    first_ms: i64,
    last_ms: i64,
    count: u32,
    /// Whether it passed the rate limit when it was first posted: what a display would show.
    passed: bool,
}

#[derive(Debug, Default)]
pub struct Notices(VecDeque<Notice>, Option<PathBuf>);

impl Notices {
    /// The notices kept in `file`: what it holds now, and where later posts are written. A file
    /// that is missing or is not a list of notices starts an empty history.
    pub fn kept_in(file: &Path) -> Self {
        let rows = std::fs::read(file)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Vec<Value>>(&bytes).ok())
            .unwrap_or_default();
        let kept = rows.iter().filter_map(|row| {
            let text = |name: &str| row[name].as_str().map(str::to_owned);
            Some(Notice {
                scope: text("scope")?,
                severity: SEVERITIES
                    .iter()
                    .position(|s| Some(*s) == row["severity"].as_str())?,
                group: text("group")?,
                text: text("text")?,
                first_ms: row["first_ms"].as_i64()?,
                last_ms: row["last_ms"].as_i64()?,
                count: u32::try_from(row["count"].as_u64()?).ok()?,
                passed: row["rate_limited"] == false,
            })
        });
        let mut all: VecDeque<Notice> = kept.collect();
        while all.len() > KEPT {
            all.pop_front();
        }
        Self(all, Some(file.to_owned()))
    }

    /// Writes the history to its file, through a file beside it so a reader never sees half of
    /// it. A history that cannot be written stops nothing.
    fn write(&self) {
        let Some(file) = &self.1 else { return };
        let rows: Vec<Value> = self.0.iter().map(|n| {
            json!({ "scope": n.scope, "severity": SEVERITIES[n.severity], "group": n.group, "text": n.text, "first_ms": n.first_ms,
                "last_ms": n.last_ms, "count": n.count, "rate_limited": !n.passed })
        }).collect();
        let beside = file.with_extension("json.new");
        if std::fs::write(&beside, Value::Array(rows).to_string()).is_ok() {
            let _ = std::fs::rename(&beside, file);
        }
    }

    /// Posts one notice of `scope`. Answers whether it is new and passed the rate limit.
    pub fn post(&mut self, scope: &str, severity: &str, group: &str, text: &str, now: i64) -> bool {
        let severity = SEVERITIES.iter().position(|s| *s == severity).unwrap_or(0);
        let same = |n: &&mut Notice| {
            n.scope == scope && n.group == group && n.text == text && now - n.last_ms < GROUP_MS
        };
        if let Some(seen) = self.0.iter_mut().rev().find(same) {
            seen.count += 1;
            seen.last_ms = now;
            seen.severity = seen.severity.max(severity);
            self.write();
            return false;
        }
        let lately = self
            .0
            .iter()
            .filter(|n| n.scope == scope && n.passed && now - n.first_ms < GROUP_MS)
            .count();
        let passed = severity == SEVERITIES.len() - 1 || lately < PASS;
        if self.0.len() == KEPT {
            self.0.pop_front();
        }
        self.0.push_back(Notice {
            scope: scope.into(),
            severity,
            group: group.into(),
            text: text.into(),
            first_ms: now,
            last_ms: now,
            count: 1,
            passed,
        });
        self.write();
        passed
    }

    /// When the newest notice was first posted; 0 when there is none.
    pub fn newest_ms(&self) -> i64 {
        self.0.iter().map(|n| n.first_ms).max().unwrap_or(0)
    }

    /// What a display shows of `scope` since `after_ms`: the notices at warning or above that
    /// passed the rate limit and were first posted later, oldest first, as when and the words
    /// to show. An approval request is one of them.
    pub fn to_show(&self, scope: &str, after_ms: i64) -> Vec<(i64, String)> {
        let mut found: Vec<(i64, String)> = self
            .0
            .iter()
            .filter(|n| n.scope == scope && n.severity >= 1 && n.passed && n.first_ms > after_ms)
            .map(|n| {
                (
                    n.first_ms,
                    if n.group == APPROVAL {
                        format!("Approval asked: {}", n.text)
                    } else {
                        n.text.clone()
                    },
                )
            })
            .collect();
        found.sort_by_key(|(at, _)| *at);
        found
    }

    /// The notices of `scope` at `least` severity or above, newest first, at most `most`.
    pub fn list(&self, scope: &str, least: &str, most: usize) -> Vec<Value> {
        let least = SEVERITIES.iter().position(|s| *s == least).unwrap_or(0);
        self.0
            .iter()
            .rev()
            .filter(|n| n.scope == scope && n.severity >= least && n.group != APPROVAL)
            .take(most)
            .map(|n| {
                json!({ "severity": SEVERITIES[n.severity], "group": n.group, "text": n.text, "first_ms": n.first_ms,
                    "last_ms": n.last_ms, "count": n.count, "rate_limited": !n.passed })
            })
            .collect()
    }
}

/// The notices of this process.
pub fn notices() -> MutexGuard<'static, Notices> {
    static ALL: OnceLock<Mutex<Notices>> = OnceLock::new();
    ALL.get_or_init(|| Mutex::new(kept()))
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// The notices of the home; in tests a history of memory only, so no test writes to the home.
fn kept() -> Notices {
    #[cfg(not(test))]
    if let Some(home) = crate::engine::load()
        .ok()
        .and_then(|(paths, _)| paths.operations.parent().map(Path::to_owned))
    {
        return Notices::kept_in(&home.join("notices.json"));
    }
    Notices::default()
}

/// The group of the requests for the person's approval: listed apart from the ordinary notices.
pub const APPROVAL: &str = "approval";
/// Whom an approval is asked of: the person at this computer.
pub const PERSON: &str = "local";

impl Notices {
    /// The approval requests posted to `scope`, newest first, at most `most`.
    pub fn requests(&self, scope: &str, most: usize) -> Vec<Value> {
        self.0
            .iter()
            .rev()
            .filter(|n| n.scope == scope && n.group == APPROVAL)
            .take(most)
            .map(|n| json!({ "text": n.text, "first_ms": n.first_ms, "last_ms": n.last_ms, "count": n.count }))
            .collect()
    }
}

/// What the person is told when the policy asks an approval: who, which tool, of what impact,
/// and the id to decide it with. Never the arguments of the call.
pub fn of_approval(id: &str, caller: &str, tool: &str, impact: &str) -> String {
    format!(
        "approval {id} asked: {caller} wants {tool} ({impact}); decide with motus approvals approve|deny {id}"
    )
}

/// What the person is told when an acquisition waits for them to sign in: the source and the command
/// that resumes it. A fixed text, never what the window shows.
pub fn of_sign_in(id: &str, source: &str) -> String {
    format!(
        "acquisition {id} waits for you to sign in to {source} in its window; then resume it with motus acquisitions resume {id} (it ends in 30 minutes otherwise)"
    )
}

/// The notice the end of an objective leaves: its severity and its text, from the state and the code.
pub fn of_operation(id: &str, state: &str, code: &str) -> (&'static str, String) {
    let severity = match (state, code) {
        ("completed", _) | (_, "cancelled" | "paused") => "info",
        (_, "needs_operator" | "budget_limit" | "ai_key_missing" | "ai_unauthorized") => "critical",
        _ => "warning",
    };
    (severity, format!("operation {id} ended {state} ({code})"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_repeat_is_counted_the_rate_is_limited_and_a_critical_notice_always_passes() {
        let mut n = Notices::default();
        assert!(n.post("a", "warning", "operation", "x failed", 0));
        // The same within a minute is the same notice; a harsher repeat raises it.
        assert!(!n.post("a", "critical", "operation", "x failed", 30_000));
        assert_eq!(
            n.list("a", "info", 10),
            [
                json!({ "severity": "critical", "group": "operation", "text": "x failed", "first_ms": 0,
            "last_ms": 30_000, "count": 2, "rate_limited": false })
            ]
        );
        // After a minute without it, it is a new one.
        assert!(n.post("a", "warning", "operation", "x failed", 95_000));
        // Five pass in a minute, the sixth is kept and marked; a critical one passes anyway; another scope is apart.
        let mut n = Notices::default();
        let passed: Vec<bool> = (0..7)
            .map(|i| n.post("a", "info", "operation", &format!("op {i}"), i))
            .collect();
        assert_eq!(passed, [true, true, true, true, true, false, false]);
        assert!(n.post("a", "critical", "operation", "op 9", 9));
        assert!(n.post("b", "info", "operation", "op 0", 9));
        assert_eq!(n.list("a", "info", 100).len(), 8);
        assert_eq!(n.list("a", "critical", 100).len(), 1);
        assert_eq!(n.list("a", "info", 2)[1]["rate_limited"], true);
        assert_eq!(n.list("b", "info", 100).len(), 1);
        // The history is the latest 200.
        for i in 0..300 {
            n.post("c", "info", "g", &format!("{i}"), 1_000_000 + i);
        }
        assert_eq!((n.0.len(), n.list("a", "info", 300).len()), (KEPT, 0));
    }

    #[test]
    fn the_history_is_read_again_from_its_file() {
        let dir = std::env::temp_dir().join(format!("motus-notices-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("notices.json");
        let _ = std::fs::remove_file(&file);
        let mut first = Notices::kept_in(&file);
        first.post(
            "a",
            "warning",
            "operation",
            "op 1 ended failed (step_limit)",
            10,
        );
        first.post(
            "a",
            "warning",
            "operation",
            "op 1 ended failed (step_limit)",
            20,
        );
        first.post(
            "b",
            "critical",
            "operation",
            "op 2 ended failed (needs_operator)",
            30,
        );
        let again = Notices::kept_in(&file);
        assert_eq!(again.list("a", "info", 10), first.list("a", "info", 10));
        assert_eq!(again.list("a", "info", 10)[0]["count"], 2);
        assert_eq!(again.list("b", "critical", 10).len(), 1);
        // A file that is not a list of notices starts an empty history and is written over by the next post.
        std::fs::write(&file, "not json").unwrap();
        let mut empty = Notices::kept_in(&file);
        assert!(empty.list("a", "info", 10).is_empty());
        empty.post("a", "info", "g", "t", 1);
        assert_eq!(Notices::kept_in(&file).list("a", "info", 10).len(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_display_shows_the_persons_later_notices_at_warning_or_above_that_passed() {
        let mut notices = Notices::default();
        assert_eq!(
            (notices.newest_ms(), notices.to_show(PERSON, 0)),
            (0, vec![])
        );
        notices.post(PERSON, "info", "operation", "an operation ended", 1_000);
        notices.post(PERSON, "warning", "operation", "an operation failed", 2_000);
        notices.post(
            "peer:other",
            "critical",
            "operation",
            "a peer's operation failed",
            2_500,
        );
        notices.post(
            PERSON,
            "critical",
            APPROVAL,
            "claude asks command_run",
            3_000,
        );
        assert_eq!(notices.newest_ms(), 3_000);
        assert_eq!(
            notices.to_show(PERSON, 0),
            [
                (2_000, "an operation failed".to_owned()),
                (3_000, "Approval asked: claude asks command_run".to_owned())
            ]
        );
        // Only what came after what was shown, and nothing twice.
        assert_eq!(notices.to_show(PERSON, 2_000).len(), 1);
        assert!(notices.to_show(PERSON, 3_000).is_empty());
        // A notice the rate limit held back is not shown: five passed in the minute, the sixth did not.
        let mut many = Notices::default();
        for n in 0..7 {
            many.post(
                PERSON,
                "warning",
                "operation",
                &format!("failure {n}"),
                10_000 + n,
            );
        }
        assert_eq!(many.to_show(PERSON, 0).len(), PASS);
    }

    #[test]
    fn an_approval_request_is_listed_apart_from_the_ordinary_notices() {
        let mut notices = Notices(std::collections::VecDeque::new(), None);
        notices.post(
            PERSON,
            "warning",
            "operation",
            "operation b ended failed (step_limit)",
            1,
        );
        let text = of_approval("ab12cd34", "peer:x", "windows_close", "irreversible");
        assert!(notices.post(PERSON, "critical", APPROVAL, &text, 2));
        // The same request asked again within a minute is one entry, counted.
        notices.post(PERSON, "critical", APPROVAL, &text, 3);
        let ordinary = notices.list(PERSON, "info", 50);
        assert_eq!(ordinary.len(), 1, "{ordinary:?}");
        assert_eq!(ordinary[0]["group"], "operation");
        let requests = notices.requests(PERSON, 50);
        assert_eq!(requests.len(), 1, "{requests:?}");
        assert_eq!(
            (
                &requests[0]["count"],
                requests[0]["text"].as_str().unwrap().contains("ab12cd34")
            ),
            (&json!(2), true)
        );
        // Another scope is asked nothing.
        assert!(notices.requests("peer:x", 50).is_empty());
    }

    #[test]
    fn the_end_of_an_objective_is_a_notice_by_its_state_and_code() {
        assert_eq!(
            of_operation("op", "completed", "done"),
            ("info", "operation op ended completed (done)".to_owned())
        );
        assert_eq!(of_operation("op", "interrupted", "paused").0, "info");
        assert_eq!(of_operation("op", "failed", "step_limit").0, "warning");
        assert_eq!(of_operation("op", "failed", "needs_operator").0, "critical");
    }
}
