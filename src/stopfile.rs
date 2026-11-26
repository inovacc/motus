//! The emergency stop on disk: a marker file that exists while the stop is on, so a restart of
//! Motus does not clear it (design, "The person at the target"). The in-memory flag of the engine
//! is the authority while it runs; this file only carries it across a restart, and a file that
//! cannot be written or removed is a warning, never a failure.

use std::io;
use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

/// What the outcome of looking for the marker means: not found is off, found is on, and any
/// other error (the state cannot be read) is on too, so the stop fails closed.
fn means_on<T>(outcome: &io::Result<T>) -> bool {
    match outcome {
        Ok(_) => true,
        Err(e) => e.kind() != io::ErrorKind::NotFound,
    }
}

/// Where the marker lives; with `None` nothing is read or written.
#[derive(Debug, Default)]
pub struct StopFile {
    path: Option<PathBuf>,
    /// Held while the flag and the file are changed together.
    lock: Mutex<()>,
}

impl StopFile {
    pub fn new(path: Option<PathBuf>) -> Self {
        Self {
            path,
            lock: Mutex::new(()),
        }
    }

    /// Whether the stop is on according to the marker: it exists, or its state cannot be read
    /// (that is a warning, and counts as on).
    pub fn is_on(&self) -> bool {
        let Some(path) = &self.path else {
            return false;
        };
        let outcome = std::fs::metadata(path);
        if let Err(e) = &outcome
            && e.kind() != io::ErrorKind::NotFound
        {
            tracing::warn!(path = %path.display(), error = %e, "emergency stop file unreadable: the stop starts on");
        }
        means_on(&outcome)
    }

    /// Stores `on` in `flag` and updates the marker, both under one lock, so two concurrent
    /// calls leave the flag and the file agreeing. Readers of the flag never take the lock.
    pub fn apply(&self, flag: &AtomicBool, on: bool) {
        let _both = self
            .lock
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        flag.store(on, Ordering::Release);
        self.set(on);
    }

    /// Creates the marker (and its folder) when `on`, removes it otherwise. A failure is a
    /// warning that names the path and the error.
    pub fn set(&self, on: bool) {
        let Some(path) = &self.path else {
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
    fn only_not_found_means_off() {
        assert!(!means_on(&Err::<(), _>(io::ErrorKind::NotFound.into())));
        assert!(means_on(&Ok(())));
        assert!(means_on(&Err::<(), _>(
            io::ErrorKind::PermissionDenied.into()
        )));
        assert!(means_on(&Err::<(), _>(io::ErrorKind::Other.into())));
    }

    #[test]
    fn concurrent_sets_leave_the_flag_and_the_file_agreeing() {
        let dir = folder("race");
        std::fs::create_dir_all(&dir).expect("folder");
        let path = dir.join("emergency_stop");
        let file = std::sync::Arc::new(StopFile::new(Some(path.clone())));
        let flag = std::sync::Arc::new(AtomicBool::new(false));
        for round in 0..300 {
            let barrier = std::sync::Arc::new(std::sync::Barrier::new(2));
            let spawn = |on: bool| {
                let (file, flag, barrier) = (file.clone(), flag.clone(), barrier.clone());
                std::thread::spawn(move || {
                    barrier.wait();
                    file.apply(&flag, on);
                })
            };
            let (a, b) = (spawn(true), spawn(false));
            a.join().expect("a");
            b.join().expect("b");
            assert_eq!(
                flag.load(Ordering::Acquire),
                path.exists(),
                "round {round}: the flag and the file disagree"
            );
        }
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
