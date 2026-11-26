//! Directory sizes and free space.

use std::path::Path;

/// Sum of file sizes under `path`, without following links. Unreadable entries are skipped; a
/// missing directory is 0.
///
/// Deviation: the original walked with the `walkdir` package; this is `std::fs` only, with the
/// same rules (files only, links not followed, unreadable entries skipped).
pub fn dir_size(path: &Path) -> u64 {
    let Ok(entries) = std::fs::read_dir(path) else {
        return 0;
    };
    entries
        .filter_map(Result::ok)
        .map(|entry| match entry.file_type() {
            // `DirEntry::file_type` does not follow a link, so a link is neither of these.
            Ok(kind) if kind.is_dir() => dir_size(&entry.path()),
            Ok(kind) if kind.is_file() => entry.metadata().map_or(0, |m| m.len()),
            _ => 0,
        })
        .sum()
}

pub fn human(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut v = bytes as f64;
    let mut i = 0;
    while v >= 1024.0 && i < UNITS.len() - 1 {
        v /= 1024.0;
        i += 1;
    }
    if i == 0 {
        format!("{bytes} B")
    } else {
        format!("{v:.1} {}", UNITS[i])
    }
}

/// Bytes available to this user on the volume holding `path` (or its nearest existing
/// ancestor), `None` when it cannot be asked.
///
/// Deviation: the original declared `GetDiskFreeSpaceExW` itself; the call now lives in the
/// `win32` package, where every `unsafe` of Motus is.
#[cfg(windows)]
pub fn free_space(path: &Path) -> Option<u64> {
    win32::free_disk_space(path)
}

/// Motus runs on Windows only; elsewhere the question has no answer.
#[cfg(not(windows))]
pub fn free_space(_path: &Path) -> Option<u64> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn human_units() {
        assert_eq!(human(0), "0 B");
        assert_eq!(human(1023), "1023 B");
        assert_eq!(human(1024), "1.0 KB");
        assert_eq!(human(12_400 * 1024 * 1024 / 10), "1.2 GB");
    }

    #[test]
    fn dir_size_sums_files() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::write(tmp.path().join("a"), [0u8; 100]).unwrap();
        std::fs::create_dir(tmp.path().join("sub")).unwrap();
        std::fs::write(tmp.path().join("sub").join("b"), [0u8; 50]).unwrap();
        assert_eq!(dir_size(tmp.path()), 150);
        assert_eq!(dir_size(&tmp.path().join("missing")), 0);
    }

    #[cfg(windows)]
    #[test]
    fn free_space_of_a_folder_not_made_yet_is_its_volume() {
        let tmp = tempfile::tempdir().unwrap();
        let free = free_space(&tmp.path().join("not").join("yet"));
        assert!(free.is_some_and(|bytes| bytes > 0));
    }
}
