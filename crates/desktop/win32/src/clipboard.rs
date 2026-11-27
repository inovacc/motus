//! Explicit Unicode text clipboard access. Motus never installs a background clipboard hook, and
//! never reads the clipboard except when a caller asks for it.

use std::mem::size_of;
use std::ptr;
use std::thread;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{GlobalFree, HANDLE, HGLOBAL};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, OpenClipboard, SetClipboardData,
};
use windows::Win32::System::Memory::{
    GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock,
};
use windows::Win32::System::Ole::CF_UNICODETEXT;

use crate::Error;

/// The most text, in bytes of UTF-16 (terminator included), that is read or written.
pub const MAX_CLIPBOARD_BYTES: usize = 1024 * 1024;

struct ClipboardGuard;

impl ClipboardGuard {
    fn open() -> Result<Self, Error> {
        let deadline = Instant::now() + Duration::from_millis(500);
        loop {
            // SAFETY: OpenClipboard is called with no owner window; no pointer arguments.
            if unsafe { OpenClipboard(None) }.is_ok() {
                return Ok(Self);
            }
            if Instant::now() >= deadline {
                return Err(Error::new("OpenClipboard", "clipboard remained busy"));
            }
            thread::sleep(Duration::from_millis(10));
        }
    }
}

impl Drop for ClipboardGuard {
    fn drop(&mut self) {
        // SAFETY: this guard is created only after a successful OpenClipboard.
        let _ = unsafe { CloseClipboard() };
    }
}

/// Reads CF_UNICODETEXT. `None` means the clipboard has no Unicode text format.
pub fn read_text() -> Result<Option<String>, Error> {
    let _guard = ClipboardGuard::open()?;
    // SAFETY: clipboard is open and the format is a valid predefined clipboard format.
    let handle = match unsafe { GetClipboardData(u32::from(CF_UNICODETEXT.0)) } {
        Ok(handle) => handle,
        Err(_) => return Ok(None),
    };
    let global = HGLOBAL(handle.0);
    // SAFETY: the handle was returned by GetClipboardData while the clipboard remains open.
    let size = unsafe { GlobalSize(global) };
    if size == 0 || size > MAX_CLIPBOARD_BYTES || size % size_of::<u16>() != 0 {
        return Err(Error::new("GetClipboardData", "invalid or oversized text"));
    }
    // SAFETY: global is a valid clipboard HGLOBAL and remains locked only for this scope.
    let locked = unsafe { GlobalLock(global) };
    if locked.is_null() {
        return Err(Error::new("GlobalLock", "could not read clipboard text"));
    }
    let units = size / size_of::<u16>();
    // SAFETY: GlobalSize bounds the pointer; the block stays locked until GlobalUnlock below.
    let slice = unsafe { std::slice::from_raw_parts(locked.cast::<u16>(), units) };
    // The text ends at the first UTF-16 NUL; a block without one is refused rather than read
    // to the end of its allocation.
    let text = slice
        .iter()
        .position(|unit| *unit == 0)
        .map(|end| String::from_utf16_lossy(&slice[..end]));
    // SAFETY: balances GlobalLock for the same HGLOBAL.
    let _ = unsafe { GlobalUnlock(global) };
    let Some(text) = text else {
        return Err(Error::new("GetClipboardData", "the text has no terminator"));
    };
    Ok(Some(text))
}

/// Replaces the clipboard with Unicode text, transferring ownership of the HGLOBAL to Windows.
pub fn write_text(text: &str) -> Result<(), Error> {
    let encoded: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    let bytes = encoded.len().saturating_mul(size_of::<u16>());
    if bytes > MAX_CLIPBOARD_BYTES {
        return Err(Error::new("SetClipboardData", "text exceeds 1 MiB"));
    }
    let _guard = ClipboardGuard::open()?;
    // SAFETY: GMEM_MOVEABLE is the required allocation type for clipboard ownership transfer.
    let memory =
        unsafe { GlobalAlloc(GMEM_MOVEABLE, bytes) }.map_err(|e| Error::os("GlobalAlloc", &e))?;
    // SAFETY: memory is a fresh movable global allocation and is not yet owned by the clipboard.
    let locked = unsafe { GlobalLock(memory) };
    if locked.is_null() {
        // SAFETY: this GlobalAlloc block has not been transferred to the clipboard.
        let _ = unsafe { GlobalFree(Some(memory)) };
        return Err(Error::new(
            "GlobalLock",
            "could not allocate clipboard text",
        ));
    }
    // SAFETY: the allocation is at least `bytes`, and source/destination do not overlap.
    unsafe {
        ptr::copy_nonoverlapping(encoded.as_ptr().cast::<u8>(), locked.cast::<u8>(), bytes);
        let _ = GlobalUnlock(memory);
    }
    // SAFETY: the clipboard is open; freeing old contents precedes transferring this HGLOBAL.
    if let Err(error) = unsafe { EmptyClipboard() } {
        // SAFETY: ownership has not been transferred to the clipboard.
        let _ = unsafe { GlobalFree(Some(memory)) };
        return Err(Error::os("EmptyClipboard", &error));
    }
    // SAFETY: Windows takes ownership of memory on success; CF_UNICODETEXT requires NUL-terminated UTF-16.
    if let Err(error) =
        unsafe { SetClipboardData(u32::from(CF_UNICODETEXT.0), Some(HANDLE(memory.0))) }
    {
        // SAFETY: on failure, Windows did not take ownership of this HGLOBAL.
        let _ = unsafe { GlobalFree(Some(memory)) };
        return Err(Error::os("SetClipboardData", &error));
    }
    Ok(())
}
