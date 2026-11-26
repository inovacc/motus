//! Workspace detection: `cargo metadata` first, then walking up for Cargo.toml.

use std::path::{Path, PathBuf};

#[derive(Debug, Clone)]
pub struct Project {
    pub workspace_root: PathBuf,
    pub detected_by: &'static str,
}

impl Project {
    fn new(workspace_root: PathBuf, detected_by: &'static str) -> Project {
        Project {
            workspace_root,
            detected_by,
        }
    }
}

pub fn detect(cargo: Option<&Path>, cwd: &Path) -> Option<Project> {
    if let Some(bin) = cargo
        && let Some(root) = crate::cargo::workspace_root(bin, cwd)
    {
        return Some(Project::new(root, "cargo metadata"));
    }
    walk_up(cwd).map(|root| Project::new(root, "Cargo.toml walk-up"))
}

/// Nearest Cargo.toml, unless a higher one declares `[workspace]`.
pub fn walk_up(start: &Path) -> Option<PathBuf> {
    let mut best: Option<PathBuf> = None;
    for dir in start.ancestors() {
        let manifest = dir.join("Cargo.toml");
        if !manifest.is_file() {
            continue;
        }
        if best.is_none() || declares_workspace(&manifest) {
            best = Some(dir.to_path_buf());
        }
    }
    best
}

fn declares_workspace(manifest: &Path) -> bool {
    std::fs::read_to_string(manifest)
        .map(|t| t.lines().any(|l| l.trim() == "[workspace]"))
        .unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn walk_up_prefers_workspace_root() {
        let tmp = tempfile::tempdir().unwrap();
        let ws = tmp.path().join("ws");
        let member = ws.join("crates").join("a");
        std::fs::create_dir_all(&member).unwrap();
        std::fs::write(
            ws.join("Cargo.toml"),
            "[workspace]\nmembers = [\"crates/a\"]\n",
        )
        .unwrap();
        std::fs::write(member.join("Cargo.toml"), "[package]\nname = \"a\"\n").unwrap();
        assert_eq!(walk_up(&member), Some(ws.clone()));

        // Without [workspace] above, the nearest manifest wins.
        std::fs::write(ws.join("Cargo.toml"), "[package]\nname = \"ws\"\n").unwrap();
        assert_eq!(walk_up(&member), Some(member.clone()));

        assert_eq!(walk_up(tmp.path()), None);
    }
}
