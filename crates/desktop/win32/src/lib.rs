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
pub mod application;
pub mod autostart;
pub mod border;
pub mod capture;
pub mod clipboard;
pub mod console;
pub mod control;
pub mod dpapi;
mod error;
pub mod grip;
pub mod handle;
pub mod input;
pub mod keycast;
pub mod ocr;
pub mod overlay;
pub mod person;
pub mod pipe;
pub mod process;
mod remote;
pub mod serial;
pub mod session;
pub mod system;
pub mod tray;
pub mod uia;
pub mod window;

/// The SHA-256 of a file, read in pieces, in lower-case hexadecimal.
pub fn sha256_file(path: &std::path::Path) -> std::io::Result<String> {
    use sha2::Digest as _;
    let mut hasher = sha2::Sha256::new();
    std::io::copy(&mut std::fs::File::open(path)?, &mut hasher)?;
    Ok(format!("{:x}", hasher.finalize()))
}

/// The SHA-256 of `bytes`, in lower-case hexadecimal.
pub fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::Digest as _;
    format!("{:x}", sha2::Sha256::digest(bytes))
}

pub use error::Error;
pub use system::free_disk_space;

use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext,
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

/// The file names of the programs running now (`notepad.exe`), as the system lists them. Names
/// only: no path, no command line. Empty when the list cannot be taken.
#[must_use]
pub fn process_names() -> Vec<String> {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
        TH32CS_SNAPPROCESS,
    };
    let mut names = Vec::new();
    // SAFETY: a snapshot of the process list; the handle is closed below.
    let Ok(snapshot) = (unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) }) else {
        return names;
    };
    let mut entry = PROCESSENTRY32W {
        dwSize: u32::try_from(std::mem::size_of::<PROCESSENTRY32W>()).unwrap_or(0),
        ..Default::default()
    };
    // SAFETY: `entry` is a valid PROCESSENTRY32W with its size set, as the calls require.
    let mut more = unsafe { Process32FirstW(snapshot, &raw mut entry) }.is_ok();
    while more {
        let end = entry
            .szExeFile
            .iter()
            .position(|c| *c == 0)
            .unwrap_or(entry.szExeFile.len());
        names.push(String::from_utf16_lossy(&entry.szExeFile[..end]));
        // SAFETY: as above.
        more = unsafe { Process32NextW(snapshot, &raw mut entry) }.is_ok();
    }
    // SAFETY: the handle came from CreateToolhelp32Snapshot and is closed once.
    let _ = unsafe { CloseHandle(snapshot) };
    names
}

/// The seconds since midnight on this machine's local clock.
#[must_use]
pub fn local_seconds_of_day() -> u32 {
    // SAFETY: GetLocalTime takes no argument and always answers.
    let now = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
    u32::from(now.wHour) * 3600 + u32::from(now.wMinute) * 60 + u32::from(now.wSecond)
}

/// This machine's local date `(year, month, day)` now, and how many minutes its clock is ahead of
/// UTC (negative when behind), read from the two clocks one after the other: a read that crosses
/// a minute or midnight between them may be off by that step.
#[must_use]
pub fn local_date_and_offset() -> ((u16, u16, u16), i32) {
    // SAFETY: GetSystemTime and GetLocalTime take no argument and always answer.
    let (utc, local) = unsafe {
        (
            windows::Win32::System::SystemInformation::GetSystemTime(),
            windows::Win32::System::SystemInformation::GetLocalTime(),
        )
    };
    let day = |t: &windows::Win32::Foundation::SYSTEMTIME| (t.wYear, t.wMonth, t.wDay);
    let minutes =
        |t: &windows::Win32::Foundation::SYSTEMTIME| i32::from(t.wHour) * 60 + i32::from(t.wMinute);
    // No zone is a day or more from UTC, so the two dates differ by at most one day.
    let days = match day(&local).cmp(&day(&utc)) {
        std::cmp::Ordering::Greater => 1,
        std::cmp::Ordering::Less => -1,
        std::cmp::Ordering::Equal => 0,
    };
    (day(&local), minutes(&local) - minutes(&utc) + days * 1440)
}

/// Makes this process per-monitor DPI aware (v2), so every coordinate the OS gives or takes is
/// a physical pixel. Fails when awareness was already set differently (for example by a
/// manifest), which the caller reports rather than ignores: mixed awareness misplaces clicks.
pub fn make_process_dpi_aware() -> Result<(), Error> {
    // SAFETY: a process-wide setting with a constant, valid context value; no pointers involved.
    let set = unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    match set {
        Ok(()) => Ok(()),
        // Windows refuses a second setting with "access denied". When the process already is
        // per-monitor aware, that is the state asked for and not an error.
        Err(_) if already_per_monitor_aware() => Ok(()),
        Err(e) => Err(Error::os("SetProcessDpiAwarenessContext", &e)),
    }
}

/// Whether this thread already works in physical pixels on every monitor.
fn already_per_monitor_aware() -> bool {
    use windows::Win32::UI::HiDpi::{
        DPI_AWARENESS_PER_MONITOR_AWARE, GetAwarenessFromDpiAwarenessContext,
        GetThreadDpiAwarenessContext,
    };
    // SAFETY: both calls read the calling thread's setting and take no pointers.
    unsafe {
        GetAwarenessFromDpiAwarenessContext(GetThreadDpiAwarenessContext())
            == DPI_AWARENESS_PER_MONITOR_AWARE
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
/// How long ago Windows last saw input in this session, in milliseconds. It counts input a
/// program injected too: Windows keeps one time for both. `None` when Windows does not say.
#[must_use]
pub fn input_idle_ms() -> Option<u64> {
    use windows::Win32::System::SystemInformation::GetTickCount;
    use windows::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};
    let mut last = LASTINPUTINFO {
        cbSize: size_of::<LASTINPUTINFO>() as u32,
        dwTime: 0,
    };
    // SAFETY: the structure is a local with its size set, as the call requires.
    unsafe {
        GetLastInputInfo(&raw mut last)
            .as_bool()
            .then(|| u64::from(GetTickCount().wrapping_sub(last.dwTime)))
    }
}

pub fn tick_ms() -> u64 {
    // SAFETY: no preconditions.
    unsafe { windows::Win32::System::SystemInformation::GetTickCount64() }
}
