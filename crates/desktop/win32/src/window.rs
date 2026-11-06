//! Top-level windows: which exist, where they are, and who owns them.

use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, RECT};
use windows::Win32::Graphics::Dwm::{
    DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute,
};
use windows::Win32::System::Threading::{
    OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetClassNameW, GetForegroundWindow, GetWindowTextW, GetWindowThreadProcessId,
    IsIconic, IsWindow, IsWindowVisible,
};
use windows::core::{BOOL, PWSTR};

use crate::{Error, Rect};

/// An opaque window handle, stable for the window's lifetime. Windows may reuse a value after
/// the window is destroyed, so a caller that kept one re-checks it with [`window_info`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct WindowId(pub i64);

impl WindowId {
    fn hwnd(self) -> HWND {
        HWND(self.0 as isize as *mut core::ffi::c_void)
    }
}

/// One top-level window as the desktop shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WindowInfo {
    pub id: WindowId,
    pub title: String,
    pub class: String,
    pub pid: u32,
    /// The executable's file name (`notepad.exe`), `None` when the process cannot be opened
    /// (for example an elevated process).
    pub process: Option<String>,
    /// The visible frame, without the invisible resize borders, in physical pixels.
    pub bounds: Rect,
    pub minimized: bool,
    pub foreground: bool,
}

/// Every visible, uncloaked top-level window with a title, in Z order (topmost first).
pub fn list_windows() -> Result<Vec<WindowInfo>, Error> {
    let mut handles: Vec<HWND> = Vec::new();
    // SAFETY: `collect` only pushes into the Vec passed through lparam, which outlives the call.
    unsafe {
        EnumWindows(
            Some(collect),
            LPARAM(&mut handles as *mut Vec<HWND> as isize),
        )
    }
    .map_err(|e| Error::os("EnumWindows", &e))?;
    // SAFETY: no preconditions.
    let foreground = unsafe { GetForegroundWindow() };
    Ok(handles
        .into_iter()
        .filter_map(|hwnd| describe(hwnd, foreground))
        .collect())
}

/// The current state of one window, `None` when it no longer exists or is not shown.
pub fn window_info(id: WindowId) -> Option<WindowInfo> {
    let hwnd = id.hwnd();
    // SAFETY: IsWindow accepts any value and only reports validity.
    if !unsafe { IsWindow(Some(hwnd)) }.as_bool() {
        return None;
    }
    // SAFETY: no preconditions.
    describe(hwnd, unsafe { GetForegroundWindow() })
}

unsafe extern "system" fn collect(hwnd: HWND, lparam: LPARAM) -> BOOL {
    // SAFETY: lparam is the &mut Vec<HWND> list_windows passed, alive for the enumeration.
    let handles = unsafe { &mut *(lparam.0 as *mut Vec<HWND>) };
    handles.push(hwnd);
    BOOL(1)
}

fn describe(hwnd: HWND, foreground: HWND) -> Option<WindowInfo> {
    // SAFETY: the calls below only read properties of a window handle; a stale handle makes
    // them fail, which is handled.
    unsafe {
        if !IsWindowVisible(hwnd).as_bool() || is_cloaked(hwnd) {
            return None;
        }
        let title = read_text(|b| GetWindowTextW(hwnd, b));
        if title.is_empty() {
            return None;
        }
        let class = read_text(|b| GetClassNameW(hwnd, b));
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        Some(WindowInfo {
            id: WindowId(hwnd.0 as isize as i64),
            title,
            class,
            pid,
            process: process_name(pid),
            bounds: frame_bounds(hwnd)?,
            minimized: IsIconic(hwnd).as_bool(),
            foreground: hwnd == foreground,
        })
    }
}

fn read_text(read: impl FnOnce(&mut [u16]) -> i32) -> String {
    let mut buf = [0u16; 512];
    let n = usize::try_from(read(&mut buf)).unwrap_or(0).min(buf.len());
    String::from_utf16_lossy(&buf[..n])
}

fn is_cloaked(hwnd: HWND) -> bool {
    let mut cloaked = 0u32;
    // SAFETY: `cloaked` is a writable u32, the size DWMWA_CLOAKED returns.
    unsafe {
        DwmGetWindowAttribute(
            hwnd,
            DWMWA_CLOAKED,
            (&mut cloaked as *mut u32).cast(),
            std::mem::size_of::<u32>() as u32,
        )
    }
    .is_ok()
        && cloaked != 0
}

fn frame_bounds(hwnd: HWND) -> Option<Rect> {
    let mut r = RECT::default();
    // SAFETY: `r` is a writable RECT, the size DWMWA_EXTENDED_FRAME_BOUNDS returns.
    unsafe {
        DwmGetWindowAttribute(
            hwnd,
            DWMWA_EXTENDED_FRAME_BOUNDS,
            (&mut r as *mut RECT).cast(),
            std::mem::size_of::<RECT>() as u32,
        )
    }
    .ok()?;
    Some(Rect {
        x: r.left,
        y: r.top,
        width: (r.right - r.left).max(0),
        height: (r.bottom - r.top).max(0),
    })
}

fn process_name(pid: u32) -> Option<String> {
    // SAFETY: limited query access; the handle is closed before returning.
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(
            handle,
            PROCESS_NAME_WIN32,
            PWSTR(buf.as_mut_ptr()),
            &mut len,
        );
        let _ = CloseHandle(handle);
        ok.ok()?;
        let path = String::from_utf16_lossy(&buf[..(len as usize).min(buf.len())]);
        path.rsplit(['\\', '/']).next().map(str::to_owned)
    }
}
