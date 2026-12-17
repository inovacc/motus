//! Reading a structure from another window's process (B2 of the clean-room specification, M-79).
//!
//! A message whose lParam points at memory the system does not marshal (`SB_GETTEXTW`,
//! `LVM_GETITEMTEXTW`, `TVM_GETITEMW`) is sent with an address inside the window's own process:
//! one block is allocated there, written, named in the message, read back and freed. Only a
//! process of this one's bitness is read (R2.1); a block whose message timed out is left
//! allocated, since the window may still write into it, and a process that holds four such
//! blocks is not read again until Motus restarts (R2.6).

use std::collections::BTreeMap;
use std::sync::{Mutex, PoisonError};

use windows::Win32::Foundation::{CloseHandle, HANDLE, HWND, LPARAM, WPARAM};
use windows::Win32::System::Diagnostics::Debug::{ReadProcessMemory, WriteProcessMemory};
use windows::Win32::System::Memory::{
    MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_READWRITE, VirtualAllocEx, VirtualFreeEx,
};
use windows::Win32::System::SystemInformation::IMAGE_FILE_MACHINE_UNKNOWN;
use windows::Win32::System::Threading::{
    IsWow64Process2, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_VM_OPERATION,
    PROCESS_VM_READ, PROCESS_VM_WRITE,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetWindowThreadProcessId, SMTO_ABORTIFHUNG, SendMessageTimeoutW,
};

use crate::autoitx::ControlTextError;

/// How long one message may wait for the window's answer (R2.5).
const ANSWER_MS: u32 = 2_000;

/// Blocks left allocated in one process after which it is not read again (R2.6).
const MOST_LEFT: u8 = 4;

/// The blocks left allocated, by process id.
static LEFT: Mutex<BTreeMap<u32, u8>> = Mutex::new(BTreeMap::new());

/// Sends a message and waits at most [`ANSWER_MS`] for its answer (R2.5). A window that does
/// not answer in time, or hangs, is `WindowNotResponding`.
pub(crate) fn send(
    hwnd: HWND,
    message: u32,
    wparam: usize,
    lparam: isize,
) -> Result<usize, ControlTextError> {
    let mut answer = 0usize;
    // SAFETY: the message carries integers or an address in the window's own process; the
    // answer is a local that outlives the call.
    let sent = unsafe {
        SendMessageTimeoutW(
            hwnd,
            message,
            WPARAM(wparam),
            LPARAM(lparam),
            SMTO_ABORTIFHUNG,
            ANSWER_MS,
            Some(&mut answer),
        )
    };
    if sent.0 == 0 {
        return Err(ControlTextError::WindowNotResponding);
    }
    Ok(answer)
}

/// The error code of the last failed call, for `ControlUnreadable`.
fn last_error(error: &windows::core::Error) -> i32 {
    error.code().0
}

/// A transfer that moved fewer bytes than asked is not a read (Codex on #345).
fn whole(moved: usize, asked: usize) -> Result<(), ControlTextError> {
    if moved == asked {
        Ok(())
    } else {
        Err(ControlTextError::ControlUnreadable(0))
    }
}

/// One block of memory in the process of a window.
pub(crate) struct Block {
    process: HANDLE,
    process_id: u32,
    address: *mut core::ffi::c_void,
    bytes: usize,
    /// Left allocated: the message that named it timed out.
    left: bool,
}

impl Block {
    /// Allocates `bytes` in the process of `hwnd`, after checking that it is of this process's
    /// bitness and holds fewer than [`MOST_LEFT`] blocks left behind.
    pub(crate) fn open(hwnd: HWND, bytes: usize) -> Result<Self, ControlTextError> {
        let mut process_id = 0u32;
        // SAFETY: writes the process id into a local; a window that is gone gives 0.
        unsafe { GetWindowThreadProcessId(hwnd, Some(&mut process_id)) };
        if process_id == 0 {
            return Err(ControlTextError::WindowGone);
        }
        let left = LEFT
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&process_id)
            .copied()
            .unwrap_or(0);
        if left >= MOST_LEFT {
            return Err(ControlTextError::WindowNotResponding);
        }
        let access = PROCESS_VM_OPERATION
            | PROCESS_VM_READ
            | PROCESS_VM_WRITE
            | PROCESS_QUERY_LIMITED_INFORMATION;
        // SAFETY: opens a handle to a process by id; it is closed when the block is dropped.
        let process = unsafe { OpenProcess(access, false, process_id) }
            .map_err(|error| ControlTextError::ControlUnreadable(last_error(&error)))?;
        let mut block = Self {
            process,
            process_id,
            address: core::ptr::null_mut(),
            bytes,
            left: false,
        };
        // A WOW64 process reports the machine it emulates; a native one reports none (R2.1).
        let mut machine = IMAGE_FILE_MACHINE_UNKNOWN;
        // SAFETY: the handle is open with query access; the machine is a local.
        unsafe { IsWow64Process2(block.process, &mut machine, None) }
            .map_err(|error| ControlTextError::ControlUnreadable(last_error(&error)))?;
        if machine != IMAGE_FILE_MACHINE_UNKNOWN {
            return Err(ControlTextError::Bitness);
        }
        // SAFETY: reserves and commits `bytes` of read-write memory in the opened process.
        block.address = unsafe {
            VirtualAllocEx(
                block.process,
                None,
                bytes,
                MEM_COMMIT | MEM_RESERVE,
                PAGE_READWRITE,
            )
        };
        if block.address.is_null() {
            let error = windows::core::Error::from_win32();
            return Err(ControlTextError::ControlUnreadable(last_error(&error)));
        }
        Ok(block)
    }

    /// The block's address in the window's process, as a message's lParam.
    pub(crate) fn address(&self) -> isize {
        self.address as isize
    }

    /// Writes `data` at the start of the block.
    pub(crate) fn write(&self, data: &[u8]) -> Result<(), ControlTextError> {
        if data.len() > self.bytes {
            return Err(ControlTextError::ControlUnreadable(0));
        }
        let mut moved = 0usize;
        // SAFETY: the block holds `bytes` at `address` and `data` is no longer; the source is
        // a live slice and the count a local.
        unsafe {
            WriteProcessMemory(
                self.process,
                self.address,
                data.as_ptr().cast(),
                data.len(),
                Some(&mut moved),
            )
        }
        .map_err(|error| ControlTextError::ControlUnreadable(last_error(&error)))?;
        whole(moved, data.len())
    }

    /// Reads the start of the block into `into`.
    pub(crate) fn read(&self, into: &mut [u8]) -> Result<(), ControlTextError> {
        if into.len() > self.bytes {
            return Err(ControlTextError::ControlUnreadable(0));
        }
        let mut moved = 0usize;
        // SAFETY: the block holds `bytes` at `address` and `into` is no longer and writable; the
        // count is a local.
        unsafe {
            ReadProcessMemory(
                self.process,
                self.address,
                into.as_mut_ptr().cast(),
                into.len(),
                Some(&mut moved),
            )
        }
        .map_err(|error| ControlTextError::ControlUnreadable(last_error(&error)))?;
        whole(moved, into.len())
    }

    /// Sends a message that names this block; when the window does not answer, the block is
    /// left allocated and counted (R2.6).
    pub(crate) fn send(
        &mut self,
        hwnd: HWND,
        message: u32,
        wparam: usize,
    ) -> Result<usize, ControlTextError> {
        let answer = send(hwnd, message, wparam, self.address());
        if answer.is_err() {
            self.left = true;
            let mut left = LEFT.lock().unwrap_or_else(PoisonError::into_inner);
            let count = left.entry(self.process_id).or_insert(0);
            *count = count.saturating_add(1);
        }
        answer
    }
}

impl Drop for Block {
    fn drop(&mut self) {
        // SAFETY: the address was allocated in this process handle by `open` and is freed once;
        // the handle is closed once.
        unsafe {
            if !self.address.is_null() && !self.left {
                let _ = VirtualFreeEx(self.process, self.address, 0, MEM_RELEASE);
            }
            let _ = CloseHandle(self.process);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A block in this process: what is written is read back, and a write or read longer than
    /// the block is refused.
    #[test]
    #[cfg_attr(
        motus_ci,
        ignore = "desktop: opens windows and acts on them; the GitHub gate builds with --cfg motus_ci and leaves it to the Windows test VM"
    )]
    fn a_block_reads_back_what_was_written() {
        let fixture = crate::autoitx::test_support::Window::framed().expect("a window");
        let hwnd = HWND(fixture.window_id() as isize as *mut core::ffi::c_void);
        let block = Block::open(hwnd, 8).expect("a block");
        block.write(&[1, 2, 3, 4]).expect("written");
        let mut back = [0u8; 4];
        block.read(&mut back).expect("read");
        assert_eq!(back, [1, 2, 3, 4]);
        assert!(block.write(&[0; 9]).is_err());
        assert!(block.read(&mut [0; 9]).is_err());
        assert_ne!(block.address(), 0);
    }

    /// Only a whole transfer counts.
    #[test]
    fn a_short_transfer_is_not_a_read() {
        assert_eq!(whole(4, 4), Ok(()));
        assert_eq!(whole(3, 4), Err(ControlTextError::ControlUnreadable(0)));
        assert_eq!(whole(0, 4), Err(ControlTextError::ControlUnreadable(0)));
    }

    /// A window that is gone has no process to read.
    #[test]
    fn a_gone_window_has_no_block() {
        let hwnd = HWND(core::ptr::null_mut());
        assert!(matches!(
            Block::open(hwnd, 8),
            Err(ControlTextError::WindowGone)
        ));
    }
}
