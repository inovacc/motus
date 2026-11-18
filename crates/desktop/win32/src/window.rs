//! Top-level windows: which exist, where they are, and who owns them.

use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, RECT};
use windows::Win32::Graphics::Dwm::{
    DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute,
};
use windows::Win32::System::Threading::{
    AttachThreadInput, GetCurrentThreadId, OpenProcess, PROCESS_NAME_WIN32,
    PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    BringWindowToTop, EnumWindows, GetClassNameW, GetForegroundWindow, GetWindowTextW,
    GetWindowThreadProcessId, IsIconic, IsWindow, IsWindowVisible, SW_MINIMIZE, SW_RESTORE,
    SetForegroundWindow, ShowWindow,
};
use windows::core::{BOOL, PWSTR};

use std::time::{Duration, Instant};

use crate::input::Press;
use crate::{Error, Rect};

/// The Alt key's virtual-key code.
const VK_MENU: u16 = 0x12;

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

/// How long [`activate`] waits for Windows to put the window in front.
const FRONT_WAIT_MS: u64 = 600;
/// How long the first attempt gets before the lone-Alt fallback is tried.
const FIRST_TRY_MS: u64 = 120;
/// How long [`minimize`] waits for the window to report itself minimized.
const MINIMIZE_WAIT_MS: u64 = 400;

/// Restores the window when it is minimized and puts it in front, past Windows' foreground
/// lock. The window must exist. Windows lets only the foreground thread (or a thread attached
/// to its input) take the foreground, so the first attempt attaches this thread's input to the
/// current foreground window's thread and the target's, raises the window and detaches; if
/// another window is still in front, a lone Alt tap (which Windows counts as the person's last
/// input) and a second `SetForegroundWindow` follow. Success means `GetForegroundWindow` equals
/// the target within about 600 ms; otherwise the error names the window that stayed in front
/// (an elevated window, or a lock imposed by policy, can still refuse).
///
/// Call it from one thread at a time: it attaches and detaches the calling thread's input queue.
pub fn activate(id: WindowId) -> Result<WindowInfo, Error> {
    let hwnd = id.hwnd();
    // SAFETY: IsWindow accepts any value and only reports validity.
    if !unsafe { IsWindow(Some(hwnd)) }.as_bool() {
        return Err(Error::new(
            "activate",
            format!(
                "window {} does not exist; call windows_list again for current ids",
                id.0
            ),
        ));
    }
    // SAFETY: IsIconic and ShowWindow only act on the window handle; a stale handle fails.
    unsafe {
        if IsIconic(hwnd).as_bool() {
            let _ = ShowWindow(hwnd, SW_RESTORE);
        }
    }
    raise_attached(hwnd);
    let mut in_front = wait_front(hwnd, FIRST_TRY_MS);
    if !in_front {
        // Windows refused the attach route: a lone Alt tap, then ask again.
        let _ = crate::input::key(VK_MENU, Press::Down);
        let _ = crate::input::key(VK_MENU, Press::Up);
        // SAFETY: SetForegroundWindow only acts on the window handle; a stale handle fails.
        let _ = unsafe { SetForegroundWindow(hwnd) };
        in_front = wait_front(hwnd, FRONT_WAIT_MS - FIRST_TRY_MS);
    }
    if in_front {
        return window_info(id).ok_or_else(|| {
            Error::new(
                "activate",
                format!("window {} is in front but no longer listed", id.0),
            )
        });
    }
    Err(Error::new(
        "activate",
        format!(
            "window {} did not come to the front; {} is in front instead (an elevated window or a \
             foreground lock set by policy can refuse it)",
            id.0,
            front_description()
        ),
    ))
}

/// Minimizes the window and confirms it reports itself minimized (within about 400 ms).
pub fn minimize(id: WindowId) -> Result<WindowInfo, Error> {
    let hwnd = id.hwnd();
    // SAFETY: IsWindow accepts any value and only reports validity.
    if !unsafe { IsWindow(Some(hwnd)) }.as_bool() {
        return Err(Error::new(
            "minimize",
            format!(
                "window {} does not exist; call windows_list again for current ids",
                id.0
            ),
        ));
    }
    // SAFETY: ShowWindow only acts on the window handle; a stale handle fails.
    let _ = unsafe { ShowWindow(hwnd, SW_MINIMIZE) };
    let deadline = Instant::now() + Duration::from_millis(MINIMIZE_WAIT_MS);
    loop {
        // SAFETY: IsIconic only reads the window's state.
        if unsafe { IsIconic(hwnd) }.as_bool() {
            return window_info(id).ok_or_else(|| {
                Error::new(
                    "minimize",
                    format!("window {} is minimized but no longer listed", id.0),
                )
            });
        }
        if Instant::now() >= deadline {
            return Err(Error::new(
                "minimize",
                format!("window {} did not minimize", id.0),
            ));
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Raises `hwnd` with this thread's input queue attached to the foreground window's thread and
/// to the target's, so `SetForegroundWindow` is allowed; always detaches again.
fn raise_attached(hwnd: HWND) {
    // SAFETY: thread ids come from live windows or the calling thread; every attach below is
    // matched by a detach before returning, and a failed attach is skipped.
    unsafe {
        let me = GetCurrentThreadId();
        let front = GetForegroundWindow();
        let front_thread = if front.is_invalid() {
            0
        } else {
            GetWindowThreadProcessId(front, None)
        };
        let target_thread = GetWindowThreadProcessId(hwnd, None);
        let mut attached = Vec::new();
        for other in [front_thread, target_thread] {
            if other != 0
                && other != me
                && !attached.contains(&other)
                && AttachThreadInput(me, other, true).as_bool()
            {
                attached.push(other);
            }
        }
        let _ = BringWindowToTop(hwnd);
        let _ = SetForegroundWindow(hwnd);
        for other in attached {
            let _ = AttachThreadInput(me, other, false);
        }
    }
}

/// Polls `GetForegroundWindow` every 20 ms for up to `ms`; whether it became `hwnd`.
fn wait_front(hwnd: HWND, ms: u64) -> bool {
    let deadline = Instant::now() + Duration::from_millis(ms);
    loop {
        // SAFETY: no preconditions.
        if unsafe { GetForegroundWindow() } == hwnd {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Which window is in front now, for an error: id, title and process when they can be read.
fn front_description() -> String {
    // SAFETY: no preconditions.
    let front = unsafe { GetForegroundWindow() };
    if front.is_invalid() {
        return "no window".into();
    }
    let id = WindowId(front.0 as isize as i64);
    match window_info(id) {
        Some(w) => format!(
            "window {} '{}' ({})",
            id.0,
            w.title,
            w.process.as_deref().unwrap_or("process unknown")
        ),
        None => format!("window {} (not listed)", id.0),
    }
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
