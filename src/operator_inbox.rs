//! Operator comments sent from the paired mobile inbox to a repository or MCP session.

use std::fs::{File, OpenOptions};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::desktop::new_id;

const ENTROPY: &[u8] = b"motus.operator-inbox.v1";
const MAX_COMMENT_CHARS: usize = 4_000;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum Event {
    Posted { comment: Comment },
    Delivered { ids: Vec<String>, at_unix_ms: u64 },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum CommentTarget {
    Repository { repository: String },
    Session { session_id: String },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Comment {
    pub id: String,
    pub target: CommentTarget,
    pub text: String,
    pub created_at_unix_ms: u64,
    pub delivered_at_unix_ms: Option<u64>,
}

pub struct OperatorInbox {
    path: PathBuf,
    comments: Mutex<Vec<Comment>>,
}

impl OperatorInbox {
    pub fn open(path: PathBuf) -> Result<Self, String> {
        let comments = if path.exists() {
            load(&path)?
        } else {
            Vec::new()
        };
        Ok(Self {
            path,
            comments: Mutex::new(comments),
        })
    }

    pub fn post(&self, target: CommentTarget, text: &str) -> Result<Comment, String> {
        let text = text.trim();
        if text.is_empty() || text.chars().count() > MAX_COMMENT_CHARS {
            return Err(format!(
                "comment must contain 1 to {MAX_COMMENT_CHARS} characters"
            ));
        }
        match &target {
            CommentTarget::Repository { repository } if repository.trim().is_empty() => {
                return Err("repository target is empty".into());
            }
            CommentTarget::Session { session_id } if session_id.trim().is_empty() => {
                return Err("session target is empty".into());
            }
            _ => {}
        }
        let comment = Comment {
            id: new_id(),
            target,
            text: text.to_owned(),
            created_at_unix_ms: unix_ms(),
            delivered_at_unix_ms: None,
        };
        let mut comments = self
            .comments
            .lock()
            .map_err(|_| "operator inbox is unavailable")?;
        append(
            &self.path,
            &Event::Posted {
                comment: comment.clone(),
            },
        )?;
        comments.push(comment.clone());
        Ok(comment)
    }

    /// Returns and marks matching messages delivered in one durable operation.
    pub fn take_pending(&self, repository: &str, session_id: &str) -> Result<Vec<Comment>, String> {
        let mut comments = self
            .comments
            .lock()
            .map_err(|_| "operator inbox is unavailable")?;
        let ids: Vec<String> = comments
            .iter()
            .filter(|comment| comment.delivered_at_unix_ms.is_none())
            .filter(|comment| matches_target(&comment.target, repository, session_id))
            .map(|comment| comment.id.clone())
            .collect();
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let delivered_at = unix_ms();
        append(
            &self.path,
            &Event::Delivered {
                ids: ids.clone(),
                at_unix_ms: delivered_at,
            },
        )?;
        let mut out = Vec::with_capacity(ids.len());
        for comment in comments.iter_mut() {
            if ids.iter().any(|id| id == &comment.id) {
                comment.delivered_at_unix_ms = Some(delivered_at);
                out.push(comment.clone());
            }
        }
        Ok(out)
    }

    pub fn recent(&self, limit: usize) -> Result<Vec<Comment>, String> {
        let comments = self
            .comments
            .lock()
            .map_err(|_| "operator inbox is unavailable")?;
        Ok(comments
            .iter()
            .rev()
            .take(limit.min(100))
            .cloned()
            .collect())
    }
}

fn matches_target(target: &CommentTarget, repository: &str, session_id: &str) -> bool {
    match target {
        CommentTarget::Repository { repository: target } => target == repository,
        CommentTarget::Session { session_id: target } => target == session_id,
    }
}

fn load(path: &Path) -> Result<Vec<Comment>, String> {
    let file = File::open(path).map_err(|e| format!("open operator inbox: {e}"))?;
    let mut comments = Vec::<Comment>::new();
    for (index, line) in BufReader::new(file).lines().enumerate() {
        let line = line.map_err(|e| format!("read operator inbox line {}: {e}", index + 1))?;
        let sealed: Vec<u8> = serde_json::from_str(&line)
            .map_err(|e| format!("parse operator inbox line {}: {e}", index + 1))?;
        let plain = win32::dpapi::unprotect(&sealed, ENTROPY)
            .map_err(|e| format!("decrypt operator inbox line {}: {e}", index + 1))?;
        let event: Event = serde_json::from_slice(&plain)
            .map_err(|e| format!("decode operator inbox line {}: {e}", index + 1))?;
        apply(&mut comments, event);
    }
    Ok(comments)
}

fn apply(comments: &mut Vec<Comment>, event: Event) {
    match event {
        Event::Posted { comment } => comments.push(comment),
        Event::Delivered { ids, at_unix_ms } => {
            for comment in comments.iter_mut() {
                if ids.iter().any(|id| id == &comment.id) {
                    comment.delivered_at_unix_ms = Some(at_unix_ms);
                }
            }
        }
    }
}

fn append(path: &Path, event: &Event) -> Result<(), String> {
    let plain = serde_json::to_vec(event).map_err(|e| format!("encode operator comment: {e}"))?;
    let sealed = win32::dpapi::protect(&plain, ENTROPY)
        .map_err(|e| format!("protect operator comment: {e}"))?;
    let line = serde_json::to_vec(&sealed).map_err(|e| format!("encode protected comment: {e}"))?;
    let mut file = OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .map_err(|e| format!("open operator inbox for append: {e}"))?;
    file.write_all(&line)
        .and_then(|()| file.write_all(b"\n"))
        .and_then(|()| file.sync_data())
        .map_err(|e| format!("persist operator inbox: {e}"))
}

fn unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |duration| {
            u64::try_from(duration.as_millis()).unwrap_or(0)
        })
}
