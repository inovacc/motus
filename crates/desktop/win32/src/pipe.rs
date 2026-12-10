//! Who is at the other end of a connected named pipe. The control pipe of Motus carries typed
//! text, so each end checks the other runs as the same Windows user before it trusts it.

use std::os::windows::io::RawHandle;

use windows::Win32::Foundation::{ERROR_INVALID_PARAMETER, HANDLE, WAIT_OBJECT_0};
use windows::Win32::System::Pipes::{GetNamedPipeClientProcessId, GetNamedPipeServerProcessId};
use windows::Win32::System::Threading::{
    OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE, WaitForSingleObject,
};

use crate::Error;
use crate::session::{Owned, UserSid, integrity_of_process, integrity_of_self};

/// Which end of the pipe the process in question holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    /// The process that created the pipe.
    Server,
    /// The process that connected to it.
    Client,
}

/// The id of the process at `side` of the connected pipe `handle`.
pub fn process_id(handle: RawHandle, side: Side) -> Result<u32, Error> {
    let pipe = HANDLE(handle);
    let mut pid = 0u32;
    // SAFETY: `pipe` is a handle the caller holds open for the call; `pid` is a valid u32.
    let got = unsafe {
        match side {
            Side::Server => GetNamedPipeServerProcessId(pipe, &mut pid),
            Side::Client => GetNamedPipeClientProcessId(pipe, &mut pid),
        }
    };
    got.map_err(|e| {
        Error::os(
            match side {
                Side::Server => "GetNamedPipeServerProcessId",
                Side::Client => "GetNamedPipeClientProcessId",
            },
            &e,
        )
    })?;
    Ok(pid)
}

/// Whether the process `pid` is still running. A process that no longer exists cannot be opened
/// (`ERROR_INVALID_PARAMETER`) and is not running; one that can be opened is running until its
/// handle is signalled (its exit code is not read: an ended process may have exited with 259,
/// `STILL_ACTIVE`). Any other failure (access denied, a failed wait) answers running: a caller
/// must never end a live process's turn on a doubt.
pub fn process_running(pid: u32) -> bool {
    let access = PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE;
    // SAFETY: opens a handle with the least access that allows waiting on it; closed by `Owned`.
    let handle = match unsafe { OpenProcess(access, false, pid) } {
        Ok(handle) => Owned(handle),
        Err(e) => return e.code() != ERROR_INVALID_PARAMETER.to_hresult(),
    };
    // SAFETY: `handle` is open for the call, with SYNCHRONIZE access; a zero timeout never blocks.
    let waited = unsafe { WaitForSingleObject(handle.0, 0) };
    waited != WAIT_OBJECT_0
}

/// Whether a peer at integrity level `theirs` may be trusted by a process at `mine`: only when
/// it is not lower. A sandboxed process of the same user (lower level) could otherwise create
/// the pipe name first, or connect and drive the desktop.
pub fn integrity_allows(mine: u32, theirs: u32) -> bool {
    theirs >= mine
}

/// Whether the process at `side` of the connected pipe `handle` may be trusted: it runs as the
/// same user as this process AND its integrity level is not lower than this process's. Fails
/// closed: when the process cannot be opened or its user or level cannot be read, the answer is
/// `Err` (or `Ok(false)`), and a caller refuses in both cases.
pub fn trusted_peer(handle: RawHandle, side: Side) -> Result<bool, Error> {
    let pid = process_id(handle, side)?;
    // SAFETY: opens a handle with the least access that allows reading the token; closed by
    // `Owned`.
    let other = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }
        .map_err(|e| Error::os("OpenProcess", &e))?;
    let other = Owned(other);
    let theirs = UserSid::of_process(other.0)?;
    let mine = UserSid::of_self()?;
    if !mine.same_as(&theirs) {
        return Ok(false);
    }
    let their_level = integrity_of_process(other.0)?;
    Ok(integrity_allows(integrity_of_self()?, their_level))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn this_process_is_running_and_one_that_ended_is_not() {
        assert!(process_running(std::process::id()));
        let mut child = std::process::Command::new("cmd")
            .args(["/C", "exit 0"])
            .spawn()
            .expect("cmd starts");
        let pid = child.id();
        child.wait().expect("cmd ends");
        drop(child);
        assert!(
            !process_running(pid),
            "an ended process whose handles are closed"
        );
        // Ended with the code a running process reports (259, STILL_ACTIVE), its handle still
        // open: it is told apart by its signalled handle, not by its code.
        let mut child = std::process::Command::new("cmd")
            .args(["/C", "exit 259"])
            .spawn()
            .expect("cmd starts");
        assert_eq!(child.wait().expect("cmd ends").code(), Some(259));
        assert!(!process_running(child.id()), "ended with 259");
        drop(child);
        // Not a process id Windows gives out (ids are multiples of 4).
        assert!(!process_running(u32::MAX - 2));
    }

    #[test]
    fn an_equal_or_higher_integrity_peer_is_allowed_and_a_lower_one_is_not() {
        const MEDIUM: u32 = 0x2000;
        assert!(integrity_allows(MEDIUM, MEDIUM));
        assert!(integrity_allows(MEDIUM, 0x3000));
        assert!(!integrity_allows(MEDIUM, 0x1000));
    }
}
