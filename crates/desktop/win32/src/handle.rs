//! Whether a handle of this process is passed on to the programs it starts.
//!
//! `std::process::Command` starts every program with handle inheritance on, so a program started
//! to outlive this one also receives every inheritable handle this one holds, its own standard
//! input and output among them. A long-lived program that holds the write end of a pipe keeps
//! that pipe open for whoever reads it, who then never sees its end.

use std::os::windows::io::AsRawHandle;

use windows::Win32::Foundation::{
    GetHandleInformation, HANDLE, HANDLE_FLAG_INHERIT, HANDLE_FLAGS, SetHandleInformation,
};

use crate::Error;

/// Stops `handle` from being passed on to programs this process starts from now on.
pub fn not_inherited(handle: &impl AsRawHandle) -> Result<(), Error> {
    let handle = HANDLE(handle.as_raw_handle());
    // SAFETY: a handle this process owns, borrowed for the call; only its inherit flag changes.
    unsafe { SetHandleInformation(handle, HANDLE_FLAG_INHERIT.0, HANDLE_FLAGS(0)) }
        .map_err(|e| Error::os("SetHandleInformation", &e))
}

/// Whether `handle` is passed on to programs this process starts.
pub fn inherited(handle: &impl AsRawHandle) -> Result<bool, Error> {
    let mut flags = 0u32;
    // SAFETY: a handle this process owns, borrowed for the call; `flags` is a live local.
    unsafe { GetHandleInformation(HANDLE(handle.as_raw_handle()), &mut flags) }
        .map_err(|e| Error::os("GetHandleInformation", &e))?;
    Ok(flags & HANDLE_FLAG_INHERIT.0 != 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_handle_made_inheritable_is_no_longer_after_not_inherited() {
        let path = std::env::temp_dir().join(format!("motus-handle-{}", std::process::id()));
        let file = std::fs::File::create(&path).expect("a file");
        // SAFETY: the file's own handle, borrowed for the call; only its inherit flag changes.
        unsafe {
            SetHandleInformation(
                HANDLE(file.as_raw_handle()),
                HANDLE_FLAG_INHERIT.0,
                HANDLE_FLAG_INHERIT,
            )
        }
        .expect("make it inheritable");
        assert!(inherited(&file).expect("read the flag"));
        not_inherited(&file).expect("clear the flag");
        assert!(!inherited(&file).expect("read the flag"));
        drop(file);
        let _ = std::fs::remove_file(&path);
    }
}
