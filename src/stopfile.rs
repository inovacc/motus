//! The emergency stop on disk: a marker file that exists while the stop is on, so a restart of
//! Motus does not clear it (design, "The person at the target"). The in-memory flag of the engine
//! is the authority while it runs; this file only carries it across a restart, and a file that
//! cannot be written or removed is a warning, never a failure.

use std::path::PathBuf;

/// Where the marker lives; with `None` nothing is read or written.
#[derive(Debug, Clone, Default)]
pub struct StopFile(Option<PathBuf>);

impl StopFile {
    pub fn new(path: Option<PathBuf>) -> Self {
        Self(path)
    }

    /// Whether the marker exists now.
    pub fn is_on(&self) -> bool {
        self.0.as_ref().is_some_and(|path| path.is_file())
    }

    /// Creates the marker (and its folder) when `on`, removes it otherwise. A failure is a
    /// warning that names the path and the error.
    pub fn set(&self, on: bool) {
        let Some(path) = &self.0 else {
            return;
        };
        let done = if on {
            path.parent()
                .map_or(Ok(()), std::fs::create_dir_all)
                .and_then(|()| std::fs::write(path, b"on\n"))
        } else {
            match std::fs::remove_file(path) {
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
                other => other,
            }
        };
        if let Err(e) = done {
            tracing::warn!(path = %path.display(), on, error = %e, "emergency stop file not updated");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "motus-stopfile-{name}-{}-{}",
            std::process::id(),
            crate::rng::Rng::from_entropy().next_u64()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn on_is_seen_by_a_new_reader_and_off_removes_the_file() {
        let dir = folder("on-off");
        std::fs::create_dir_all(&dir).expect("folder");
        let path = dir.join("emergency_stop");
        let file = StopFile::new(Some(path.clone()));
        assert!(!file.is_on());
        file.set(true);
        assert!(path.is_file());
        assert!(
            StopFile::new(Some(path.clone())).is_on(),
            "a new reader, as a restart is"
        );
        file.set(false);
        assert!(!path.exists());
        assert!(!StopFile::new(Some(path)).is_on());
        file.set(false);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_missing_folder_is_created() {
        let dir = folder("missing").join("deeper");
        let path = dir.join("emergency_stop");
        let file = StopFile::new(Some(path.clone()));
        file.set(true);
        assert!(file.is_on());
        assert!(path.is_file());
        let _ = std::fs::remove_dir_all(dir.parent().expect("parent"));
    }

    #[test]
    fn with_no_path_nothing_is_written_and_it_is_never_on() {
        let dir = folder("none");
        std::fs::create_dir_all(&dir).expect("folder");
        let file = StopFile::new(None);
        file.set(true);
        assert!(!file.is_on());
        assert_eq!(std::fs::read_dir(&dir).expect("read").count(), 0);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_path_that_cannot_be_written_is_not_a_failure() {
        let dir = folder("blocked");
        std::fs::create_dir_all(&dir).expect("folder");
        // A file where the folder should be: neither create nor remove can work.
        let blocker = dir.join("blocker");
        std::fs::write(&blocker, b"x").expect("blocker");
        let file = StopFile::new(Some(blocker.join("emergency_stop")));
        file.set(true);
        assert!(!file.is_on());
        file.set(false);
        let _ = std::fs::remove_dir_all(dir);
    }
}
