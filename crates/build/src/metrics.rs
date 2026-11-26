//! One JSON record per Cargo run, appended to a JSONL file.

use std::io::Write;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

/// What one run of Cargo did. `jobs` is the effective job count the run was given.
///
/// Deviation: the original stamped `ts` with the time the run ended; the stamp is now
/// `started_at`, the time it began, as the design lists it.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Record {
    pub started_at: String,
    pub workspace: Option<PathBuf>,
    pub command: String,
    pub args: Vec<String>,
    pub exit_code: i32,
    pub duration_ms: u64,
    pub target_dir: Option<PathBuf>,
    pub target_size_bytes: Option<u64>,
    pub jobs: u32,
    /// Whether sccache was the wrapper. Always false until sccache is wired in.
    pub sccache: bool,
}

pub fn append(file: &Path, rec: &Record) -> Result<()> {
    if let Some(parent) = file.parent() {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("creating {}", parent.display()))?;
    }
    let mut f = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(file)
        .with_context(|| format!("opening {}", file.display()))?;
    let line = serde_json::to_string(rec)?;
    writeln!(f, "{line}").with_context(|| format!("writing {}", file.display()))
}

/// The most recent record that parses. A missing file is `None`, not an error.
pub fn last(file: &Path) -> Result<Option<Record>> {
    last_for(file, None)
}

/// The most recent record for `workspace` (any workspace when `None`).
pub fn last_for(file: &Path, workspace: Option<&Path>) -> Result<Option<Record>> {
    let text = match std::fs::read_to_string(file) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e).with_context(|| format!("reading {}", file.display())),
    };
    let wanted = workspace.map(crate::policy::normalize);
    Ok(text
        .lines()
        .rev()
        .filter(|l| !l.trim().is_empty())
        .filter_map(|l| serde_json::from_str::<Record>(l).ok())
        .find(|r| match (&wanted, &r.workspace) {
            (None, _) => true,
            (Some(w), Some(rw)) => crate::policy::normalize(rw) == *w,
            (Some(_), None) => false,
        }))
}

/// The latest `count` records that parse, newest first. A missing file is empty.
///
/// Not in the original, whose `stats` showed only the last one.
pub fn recent(file: &Path, count: usize) -> Result<Vec<Record>> {
    let text = match std::fs::read_to_string(file) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e).with_context(|| format!("reading {}", file.display())),
    };
    Ok(text
        .lines()
        .rev()
        .filter(|l| !l.trim().is_empty())
        .filter_map(|l| serde_json::from_str::<Record>(l).ok())
        .take(count)
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recent_gives_the_latest_first_and_skips_what_does_not_parse() {
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("runs.jsonl");
        assert!(recent(&file, 3).unwrap().is_empty());
        for (i, cmd) in ["a", "b", "c", "d"].into_iter().enumerate() {
            append(&file, &rec(cmd, i as i32)).unwrap();
            if cmd == "b" {
                std::fs::write(
                    &file,
                    format!("{}not json\n", std::fs::read_to_string(&file).unwrap()),
                )
                .unwrap();
            }
        }
        let got: Vec<String> = recent(&file, 3)
            .unwrap()
            .into_iter()
            .map(|r| r.command)
            .collect();
        assert_eq!(got, ["d", "c", "b"]);
        assert_eq!(recent(&file, 10).unwrap().len(), 4);
    }

    fn rec(cmd: &str, code: i32) -> Record {
        Record {
            started_at: "2026-01-01T00:00:00Z".into(),
            workspace: None,
            command: cmd.into(),
            args: vec!["--release".into()],
            exit_code: code,
            duration_ms: 10,
            target_dir: None,
            target_size_bytes: Some(1),
            jobs: 2,
            sccache: false,
        }
    }

    #[test]
    fn append_then_last() {
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("nested").join("runs.jsonl");
        assert!(last(&file).unwrap().is_none());
        append(&file, &rec("build", 0)).unwrap();
        append(&file, &rec("test", 101)).unwrap();
        let l = last(&file).unwrap().unwrap();
        assert_eq!(l.command, "test");
        assert_eq!(l.exit_code, 101);
        assert_eq!(std::fs::read_to_string(&file).unwrap().lines().count(), 2);

        let mut other = rec("doc", 0);
        other.workspace = Some(tmp.path().join("other"));
        append(&file, &other).unwrap();
        let mut mine = rec("build", 3);
        mine.workspace = Some(tmp.path().join("mine"));
        append(&file, &mine).unwrap();
        append(&file, &other).unwrap();
        let l = last_for(&file, Some(&tmp.path().join("mine")))
            .unwrap()
            .unwrap();
        assert_eq!((l.command.as_str(), l.exit_code), ("build", 3));
        assert!(
            last_for(&file, Some(&tmp.path().join("none")))
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn the_record_carries_jobs_in_the_line() {
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("runs.jsonl");
        append(&file, &rec("build", 0)).unwrap();
        let line = std::fs::read_to_string(&file).unwrap();
        let value: serde_json::Value = serde_json::from_str(line.trim()).unwrap();
        assert_eq!(value["jobs"], 2);
        assert_eq!(value["started_at"], "2026-01-01T00:00:00Z");
    }
}
