//! The notices of this Motus process (BACKLOG M-21): what happened that a person may want to
//! know, with a severity, grouped, rate limited and kept as a short history. A notice's text is
//! made of codes and ids only: never typed text, a window title or what the screen shows.

use std::collections::VecDeque;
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
pub struct Notices(VecDeque<Notice>);

impl Notices {
    /// Posts one notice of `scope`. Answers whether it is new and passed the rate limit.
    pub fn post(&mut self, scope: &str, severity: &str, group: &str, text: &str, now: i64) -> bool {
        let severity = SEVERITIES.iter().position(|s| *s == severity).unwrap_or(0);
        let same = |n: &&mut Notice| n.scope == scope && n.group == group && n.text == text && now - n.last_ms < GROUP_MS;
        if let Some(seen) = self.0.iter_mut().rev().find(same) {
            seen.count += 1;
            seen.last_ms = now;
            seen.severity = seen.severity.max(severity);
            return false;
        }
        let lately = self.0.iter().filter(|n| n.scope == scope && n.passed && now - n.first_ms < GROUP_MS).count();
        let passed = severity == SEVERITIES.len() - 1 || lately < PASS;
        if self.0.len() == KEPT {
            self.0.pop_front();
        }
        self.0.push_back(Notice { scope: scope.into(), severity, group: group.into(), text: text.into(), first_ms: now, last_ms: now, count: 1, passed });
        passed
    }

    /// The notices of `scope` at `least` severity or above, newest first, at most `most`.
    pub fn list(&self, scope: &str, least: &str, most: usize) -> Vec<Value> {
        let least = SEVERITIES.iter().position(|s| *s == least).unwrap_or(0);
        self.0
            .iter()
            .rev()
            .filter(|n| n.scope == scope && n.severity >= least)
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
    ALL.get_or_init(|| Mutex::new(Notices::default())).lock().unwrap_or_else(std::sync::PoisonError::into_inner)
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
        assert_eq!(n.list("a", "info", 10), [json!({ "severity": "critical", "group": "operation", "text": "x failed", "first_ms": 0,
            "last_ms": 30_000, "count": 2, "rate_limited": false })]);
        // After a minute without it, it is a new one.
        assert!(n.post("a", "warning", "operation", "x failed", 95_000));
        // Five pass in a minute, the sixth is kept and marked; a critical one passes anyway; another scope is apart.
        let mut n = Notices::default();
        let passed: Vec<bool> = (0..7).map(|i| n.post("a", "info", "operation", &format!("op {i}"), i)).collect();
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
    fn the_end_of_an_objective_is_a_notice_by_its_state_and_code() {
        assert_eq!(of_operation("op", "completed", "done"), ("info", "operation op ended completed (done)".to_owned()));
        assert_eq!(of_operation("op", "interrupted", "paused").0, "info");
        assert_eq!(of_operation("op", "failed", "step_limit").0, "warning");
        assert_eq!(of_operation("op", "failed", "needs_operator").0, "critical");
    }
}
