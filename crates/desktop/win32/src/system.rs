//! Facts about the machine that the rest of Motus asks for: free disk space.

use std::os::windows::ffi::OsStrExt;
use std::path::Path;

use windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
use windows::core::PCWSTR;

/// Bytes available to the current user on the volume holding `path`, or on the volume of its
/// nearest existing ancestor when `path` itself does not exist yet. `None` when no ancestor
/// exists (for example a drive letter that is not mounted), the path holds a NUL code unit (the
/// API would read the name only up to it), or the call fails.
pub fn free_disk_space(path: &Path) -> Option<u64> {
    if path.as_os_str().encode_wide().any(|unit| unit == 0) {
        return None;
    }
    let mut existing = path;
    while !existing.exists() {
        existing = existing.parent()?;
    }
    let wide: Vec<u16> = existing
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let mut available = 0u64;
    // SAFETY: `wide` is NUL-terminated and lives through the call; `available` is a live u64
    // the call writes to; the two optional out-pointers are null, which the API allows.
    unsafe { GetDiskFreeSpaceExW(PCWSTR(wide.as_ptr()), Some(&mut available), None, None) }.ok()?;
    Some(available)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_system_drive_reports_free_space() {
        let drive = std::env::var("SystemDrive").unwrap_or_else(|_| "C:".into());
        let root = std::path::PathBuf::from(format!("{drive}\\"));
        let free = free_disk_space(&root).expect("the system drive answers");
        assert!(free > 0, "free space on {}: {free}", root.display());
    }

    #[test]
    fn a_path_that_does_not_exist_yet_uses_its_nearest_ancestor() {
        let missing = std::env::temp_dir()
            .join("motus-no-such-folder")
            .join("deeper");
        assert!(free_disk_space(&missing).is_some_and(|free| free > 0));
    }

    #[test]
    fn a_path_with_a_nul_reports_none() {
        use std::os::windows::ffi::OsStringExt;
        // `C:\` then NUL then more: cut at the NUL it would name the system drive's root.
        let units: Vec<u16> = "C:\\\0Windows".encode_utf16().collect();
        let path = std::path::PathBuf::from(std::ffi::OsString::from_wide(&units));
        assert_eq!(free_disk_space(&path), None);
    }

    #[test]
    fn a_drive_that_is_not_there_reports_none_and_does_not_panic() {
        // Probe from the end of the alphabet for a letter with no volume.
        let unused = ('D'..='Z')
            .rev()
            .map(|letter| format!("{letter}:\\"))
            .find(|root| !Path::new(root).exists());
        if let Some(root) = unused {
            assert_eq!(free_disk_space(&Path::new(&root).join("nothing")), None);
        }
    }
}
