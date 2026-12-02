//! Motus's Windows boundary. Every `unsafe` call Motus makes lives in this crate; the rest of
//! the program sees safe functions with typed errors.
//!
//! Coordinates here are always **physical pixels of the virtual desktop** (the union of every
//! monitor, origin at the primary monitor's top-left, negative on monitors left of or above it).
//! That only holds once [`make_process_dpi_aware`] has run, so the binary calls it first.
//!
//! Thread affinity: the activity hooks own one dedicated thread with a message loop
//! ([`activity::ActivityMonitor`]); every other function may be called from any thread, and the
//! input functions block for the few microseconds `SendInput` takes.

#![cfg(windows)]

pub mod activity;
pub mod border;
pub mod capture;
pub mod clipboard;
pub mod dpapi;
mod error;
pub mod input;
pub mod pipe;
pub mod session;
pub mod system;
pub mod tray;
pub mod uia;
pub mod window;

pub use error::Error;
pub use system::free_disk_space;

use windows::Win32::UI::HiDpi::{
    AreDpiAwarenessContextsEqual, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
    GetThreadDpiAwarenessContext, SetProcessDpiAwarenessContext,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetSystemMetrics, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN,
};

/// A rectangle in physical virtual-desktop pixels. `width` and `height` are never negative.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

impl Rect {
    /// Whether the pixel `(px, py)` lies inside this rectangle.
    pub fn contains(&self, px: i32, py: i32) -> bool {
        px >= self.x && py >= self.y && px < self.x + self.width && py < self.y + self.height
    }
}

/// Makes this process per-monitor DPI aware (v2), so every coordinate the OS gives or takes is
/// a physical pixel. If a host manifest already selected the same context, accept it; a
/// different context still fails because mixed awareness misplaces clicks.
pub fn make_process_dpi_aware() -> Result<(), Error> {
    // SAFETY: a process-wide setting with a constant, valid context value; no pointers involved.
    match unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) } {
        Ok(()) => Ok(()),
        Err(set_error) => {
            // GUI hosts commonly set DPI awareness before an embedded Motus Hand starts.
            // SAFETY: both APIs only read the current thread's DPI context.
            let current = unsafe { GetThreadDpiAwarenessContext() };
            if unsafe {
                AreDpiAwarenessContextsEqual(current, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2)
            }
            .as_bool()
            {
                Ok(())
            } else {
                Err(Error::os("SetProcessDpiAwarenessContext", &set_error))
            }
        }
    }
}

/// The virtual desktop: the bounding box of every monitor.
pub fn virtual_screen() -> Rect {
    // SAFETY: GetSystemMetrics reads integers and has no preconditions.
    unsafe {
        Rect {
            x: GetSystemMetrics(SM_XVIRTUALSCREEN),
            y: GetSystemMetrics(SM_YVIRTUALSCREEN),
            width: GetSystemMetrics(SM_CXVIRTUALSCREEN),
            height: GetSystemMetrics(SM_CYVIRTUALSCREEN),
        }
    }
}

/// Milliseconds since boot from the monotonic system tick, the clock the input hooks stamp
/// events with.
pub fn tick_ms() -> u64 {
    // SAFETY: no preconditions.
    unsafe { windows::Win32::System::SystemInformation::GetTickCount64() }
}
