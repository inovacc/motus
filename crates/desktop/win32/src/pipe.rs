//! Who is at the other end of a connected named pipe. The control pipe of Motus carries typed
//! text, so each end checks the other runs as the same Windows user before it trusts it.

use std::os::windows::io::RawHandle;

use windows::Win32::Foundation::HANDLE;
use windows::Win32::System::Pipes::{GetNamedPipeClientProcessId, GetNamedPipeServerProcessId};
use windows::Win32::System::Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};

use crate::Error;
use crate::session::{Owned, UserSid};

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

/// Whether the process at `side` of the connected pipe `handle` runs as the same user as this
/// process. Fails closed: when the process cannot be opened or its user cannot be read, the
/// answer is `Err` (or `Ok(false)`), and a caller refuses in both cases.
pub fn same_user(handle: RawHandle, side: Side) -> Result<bool, Error> {
    let pid = process_id(handle, side)?;
    // SAFETY: opens a handle with the least access that allows reading the token; closed by
    // `Owned`.
    let other = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }
        .map_err(|e| Error::os("OpenProcess", &e))?;
    let other = Owned(other);
    let theirs = UserSid::of_process(other.0)?;
    let mine = UserSid::of_self()?;
    Ok(mine.same_as(&theirs))
}
