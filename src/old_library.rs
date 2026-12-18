//! Deletes the AutoItX library that Motus up to 0.3.6-rc.41 wrote on this machine (BACKLOG M-79).
//!
//! Motus no longer loads it. The operator asked for this cleanup in the release that leaves the
//! library and the next two (2026-12-17). REMOVE THIS MODULE, its call in `app::run` and its
//! dependency-free tests from 2027-01-18 on, once three releases have carried it.

use std::path::{Path, PathBuf};

/// The only two files this deletes, whatever else the folder holds.
const NAMES: [&str; 2] = ["AutoItX3_x64.dll", "AutoItX3.dll"];

/// The folder earlier versions wrote the library in.
pub(crate) fn folder() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA")
        .filter(|local| !local.is_empty())
        .map(|local| PathBuf::from(local).join("motus").join("autoitx"))
}

/// Deletes the library from `folder` and from its direct subfolders, then each of those folders
/// left empty. A link is not followed. Gives each file it tried, with how it ended.
pub(crate) fn remove(folder: &Path) -> Vec<(PathBuf, std::io::Result<()>)> {
    let real = |path: &Path| std::fs::symlink_metadata(path).is_ok_and(|m| m.is_dir());
    if !real(folder) {
        return Vec::new();
    }
    let mut folders: Vec<PathBuf> = std::fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| real(path))
        .collect();
    folders.push(folder.to_path_buf());
    let mut tried = Vec::new();
    for folder in folders {
        for file in NAMES.map(|name| folder.join(name)) {
            if std::fs::symlink_metadata(&file).is_ok_and(|m| m.is_file()) {
                let ended = std::fs::remove_file(&file);
                tried.push((file, ended));
            }
        }
        // Only an empty folder goes: Windows refuses the others.
        let _ = std::fs::remove_dir(&folder);
    }
    tried
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_library_goes_and_only_empty_folders_with_it() {
        let root = std::env::temp_dir().join(format!("motus-old-library-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let folder = root.join("autoitx");
        let deep = folder.join("3.3.18.0").join("deeper");
        std::fs::create_dir_all(&deep).unwrap();
        std::fs::create_dir_all(folder.join("5330debd46771f49")).unwrap();
        for file in [
            folder.join("5330debd46771f49").join("AutoItX3_x64.dll"),
            folder.join("3.3.18.0").join("AutoItX3.dll"),
            folder.join("3.3.18.0").join("notes.txt"),
            deep.join("AutoItX3.dll"),
            root.join("AutoItX3.dll"),
        ] {
            std::fs::write(file, b"x").unwrap();
        }
        let tried = remove(&folder);
        assert_eq!(tried.len(), 2, "{tried:?}");
        assert!(tried.iter().all(|(_, ended)| ended.is_ok()), "{tried:?}");
        assert!(!folder.join("5330debd46771f49").exists());
        assert!(!folder.join("3.3.18.0").join("AutoItX3.dll").exists());
        // Another name, a deeper folder and what is outside stay.
        assert!(folder.join("3.3.18.0").join("notes.txt").exists());
        assert!(deep.join("AutoItX3.dll").exists());
        assert!(root.join("AutoItX3.dll").exists());
        assert!(remove(&folder).is_empty());
        std::fs::remove_dir_all(&root).unwrap();
        assert!(remove(&folder).is_empty());
    }
}
