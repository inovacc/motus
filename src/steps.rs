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
    pub fn recent(&self, limit: usize) -> Vec<Value> {
        let Ok(file) = std::fs::File::open(&self.path) else {
            return Vec::new();
        };
        let mut steps = VecDeque::with_capacity(limit.min(256));
        for line in BufReader::new(file).lines().map_while(Result::ok) {
            let Ok(step) = serde_json::from_str::<Value>(&line) else {
                continue;
            };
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
