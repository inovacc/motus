//! Append-only, local action history for later review and improvement.
//!
//! Text contents are never written: keyboard typing is represented only by its character count.

use std::collections::VecDeque;
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use serde_json::Value;

#[derive(Debug, Clone)]
pub struct StepLog {
    path: PathBuf,
    write_lock: Arc<Mutex<()>>,
}

impl StepLog {
    pub fn open(path: PathBuf) -> Self {
        Self {
            path,
            write_lock: Arc::new(Mutex::new(())),
        }
    }

    pub fn append(&self, step: &Value) {
        let Ok(_guard) = self.write_lock.lock() else {
            return;
        };
        let Some(parent) = self.path.parent() else {
            return;
        };
        if let Err(e) = std::fs::create_dir_all(parent).and_then(|()| {
            let mut file = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(&self.path)?;
            serde_json::to_writer(&mut file, step)?;
            file.write_all(b"\n")
        }) {
            tracing::warn!(path = %self.path.display(), error = %e, "step history not written");
        }
    }

    #[cfg_attr(
        not(feature = "server"),
        allow(dead_code, reason = "exposed by MCP history while the server runs")
    )]
    /// The last `limit` steps of `scope` (`Caller::scope`), oldest first.
    pub fn recent(&self, scope: &str, limit: usize) -> Vec<Value> {
        let Ok(file) = std::fs::File::open(&self.path) else {
            return Vec::new();
        };
        let mut steps = VecDeque::with_capacity(limit.min(256));
        for line in BufReader::new(file).lines().map_while(Result::ok) {
            let Ok(step) = serde_json::from_str::<Value>(&line) else {
                continue;
            };
            if scope_of(&step) != scope {
                continue;
            }
            if steps.len() == limit {
                steps.pop_front();
            }
            if limit > 0 {
                steps.push_back(step);
            }
        }
        steps.into_iter().collect()
    }
}

/// The scope a step belongs to: its `caller`'s scope; a step written before callers existed has
/// no `caller` and was a local one; a `caller` that does not parse belongs to no scope a caller
/// can name, so it is shown to nobody.
pub fn scope_of(step: &Value) -> String {
    match step.get("caller") {
        None => crate::journal::LOCAL_SCOPE.to_owned(),
        Some(caller) => serde_json::from_value::<crate::Caller>(caller.clone())
            .map_or_else(|_| "unreadable".to_owned(), |c| c.scope()),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_step_belongs_to_the_scope_of_its_caller() {
        let local = json!({ "caller": { "kind": "local", "session": "stdio" } });
        let peer = json!({ "caller": { "kind": "peer", "name": "lab" } });
        let task = json!({ "caller": { "kind": "task", "peer": "lab", "task_id": "t9" } });
        assert_eq!(scope_of(&local), "local");
        assert_eq!(scope_of(&peer), "peer:lab");
        assert_eq!(scope_of(&task), "task:lab/t9");
    }

    #[test]
    fn a_step_without_a_caller_is_local_and_a_broken_one_is_nobodys() {
        assert_eq!(scope_of(&json!({ "action": "mouse_move" })), "local");
        let broken = json!({ "caller": { "kind": "stranger" } });
        assert_ne!(scope_of(&broken), "local");
        assert!(!scope_of(&broken).starts_with("peer:"));
    }

    #[test]
    fn recent_returns_only_the_steps_of_one_scope() {
        let dir = std::env::temp_dir().join(format!(
            "motus-steps-{}-{}",
            std::process::id(),
            crate::rng::Rng::from_entropy().next_u64()
        ));
        let log = StepLog::open(dir.join("steps.jsonl"));
        log.append(&json!({ "n": 1 }));
        log.append(&json!({ "n": 2, "caller": { "kind": "peer", "name": "lab" } }));
        log.append(&json!({ "n": 3, "caller": { "kind": "local", "session": "s" } }));
        log.append(&json!({ "n": 4, "caller": { "kind": "peer", "name": "lab" } }));
        let local: Vec<i64> = log
            .recent("local", 10)
            .iter()
            .filter_map(|s| s["n"].as_i64())
            .collect();
        assert_eq!(local, [1, 3]);
        let lab: Vec<i64> = log
            .recent("peer:lab", 1)
            .iter()
            .filter_map(|s| s["n"].as_i64())
            .collect();
        assert_eq!(lab, [4]);
        assert!(log.recent("peer:other", 10).is_empty());
        let _ = std::fs::remove_dir_all(dir);
    }
}
