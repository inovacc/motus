//! Encrypted history of explicit Motus clipboard operations only.

use std::fs;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::desktop::new_id;

const ENTROPY: &[u8] = b"motus.clipboard-history.v1";
const MAX_ENTRIES: usize = 100;
const MAX_TEXT_BYTES: usize = 1024 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ClipboardEntry {
    pub id: String,
    pub source: String,
    pub text: String,
    pub created_at_unix_ms: u64,
}

pub struct ClipboardHistory {
    path: PathBuf,
    entries: Mutex<Vec<ClipboardEntry>>,
}

impl ClipboardHistory {
    pub fn open(path: PathBuf) -> Result<Self, String> {
        let entries = if path.exists() {
            let sealed = fs::read(&path).map_err(|e| format!("read clipboard history: {e}"))?;
            if sealed.is_empty() {
                Vec::new()
            } else {
                let plain = win32::dpapi::unprotect(&sealed, ENTROPY)
                    .map_err(|e| format!("decrypt clipboard history: {e}"))?;
                serde_json::from_slice::<Vec<ClipboardEntry>>(&plain)
                    .map_err(|e| format!("decode clipboard history: {e}"))?
            }
        } else {
            Vec::new()
        };
        Ok(Self {
            path,
            entries: Mutex::new(
                entries
                    .into_iter()
                    .rev()
                    .take(MAX_ENTRIES)
                    .collect::<Vec<_>>()
                    .into_iter()
                    .rev()
                    .collect(),
            ),
        })
    }

    pub fn record(&self, source: &str, text: &str) -> Result<ClipboardEntry, String> {
        if text.len() > MAX_TEXT_BYTES {
            return Err("clipboard text exceeds 1 MiB".into());
        }
        let entry = ClipboardEntry {
            id: new_id(),
            source: source.to_owned(),
            text: text.to_owned(),
            created_at_unix_ms: unix_ms(),
        };
        let mut entries = self
            .entries
            .lock()
            .map_err(|_| "clipboard history is unavailable")?;
        let mut updated = entries.clone();
        updated.push(entry.clone());
        if updated.len() > MAX_ENTRIES {
            let excess = updated.len() - MAX_ENTRIES;
            updated.drain(..excess);
        }
        self.persist(&updated)?;
        *entries = updated;
        Ok(entry)
    }

    pub fn recent(&self, limit: usize) -> Result<Vec<ClipboardEntry>, String> {
        let entries = self
            .entries
            .lock()
            .map_err(|_| "clipboard history is unavailable")?;
        Ok(entries
            .iter()
            .rev()
            .take(limit.clamp(1, MAX_ENTRIES))
            .cloned()
            .collect())
    }

    pub fn get(&self, id: &str) -> Result<Option<ClipboardEntry>, String> {
        let entries = self
            .entries
            .lock()
            .map_err(|_| "clipboard history is unavailable")?;
        Ok(entries.iter().find(|entry| entry.id == id).cloned())
    }

    fn persist(&self, entries: &[ClipboardEntry]) -> Result<(), String> {
        let plain =
            serde_json::to_vec(entries).map_err(|e| format!("encode clipboard history: {e}"))?;
        let sealed = win32::dpapi::protect(&plain, ENTROPY)
            .map_err(|e| format!("protect clipboard history: {e}"))?;
        fs::write(&self.path, sealed).map_err(|e| format!("persist clipboard history: {e}"))
    }
}

fn unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |duration| {
            u64::try_from(duration.as_millis()).unwrap_or(0)
        })
}
