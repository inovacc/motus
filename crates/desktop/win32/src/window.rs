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
    BringWindowToTop, EnumWindows, FindWindowW, GW_OWNER, GWL_EXSTYLE, GetClassNameW,
    GetForegroundWindow, GetWindow, GetWindowLongPtrW, GetWindowRect, GetWindowTextW,
    GetWindowThreadProcessId, HWND_NOTOPMOST, HWND_TOPMOST, IsIconic, IsWindow, IsWindowVisible,
    IsZoomed, PostMessageW, SW_MAXIMIZE, SW_MINIMIZE, SW_RESTORE, SWP_ASYNCWINDOWPOS,
    SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SetForegroundWindow, SetWindowPos,
    ShowWindow, ShowWindowAsync, WM_CLOSE, WS_EX_TOPMOST, WS_EX_TRANSPARENT,
};
use windows::core::{BOOL, PWSTR};

use std::time::{Duration, Instant};

use crate::input::Press;
use crate::{Error, Rect};

/// The Alt key's virtual-key code.
const VK_MENU: u16 = 0x12;
/// How long [`raise`] waits for Windows to put the window in front.
const FRONT_WAIT_MS: u64 = 600;
/// How long the first attempt gets before the lone-Alt fallback is tried.
const FIRST_TRY_MS: u64 = 120;
/// How long [`minimize`] waits for the window to report itself minimized.
const MINIMIZE_WAIT_MS: u64 = 400;

/// An opaque window handle, stable for the window's lifetime. Windows may reuse a value after
/// the window is destroyed, so a caller that kept one re-checks it with [`window_info`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct WindowId(pub i64);

impl WindowId {
    pub(crate) fn hwnd(self) -> HWND {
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
    pub maximized: bool,
    /// Whether the window has the always-on-top style.
    pub topmost: bool,
    pub foreground: bool,
}

/// The show state of a window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowState {
    Maximized,
    Restored,
    Minimized,
}

impl WindowState {
    /// The word the tools use for the state.
    pub fn name(self) -> &'static str {
        match self {
            Self::Maximized => "maximized",
            Self::Restored => "restored",
            Self::Minimized => "minimized",
        }
    }
}

/// The first top-level window of a class, shown or not (the taskbar is `Shell_TrayWnd`). `None`
/// when there is none.
pub fn find_by_class(class: &str) -> Option<WindowId> {
    let class: Vec<u16> = class.encode_utf16().chain([0]).collect();
    // SAFETY: the class name is a live, terminated buffer; no title is given.
    let found = unsafe {
        FindWindowW(
            windows::core::PCWSTR(class.as_ptr()),
            windows::core::PCWSTR::null(),
        )
    }
    .ok()?;
    (!found.0.is_null()).then_some(WindowId(found.0 as isize as _))
}

/// Whether Windows draws this window now (`IsWindowVisible`).
pub fn is_shown(window: WindowId) -> bool {
    // SAFETY: a call with a window handle and no pointer; a handle that is no window answers false.
    unsafe {
        windows::Win32::UI::WindowsAndMessaging::IsWindowVisible(HWND(window.0 as isize as _))
    }
    .as_bool()
}

/// Whether Windows draws the window now: visible and not cloaked; false for a window that does not
/// exist (BUG-154).
pub fn is_shown_now(window: WindowId) -> bool {
    is_shown(window) && !is_cloaked(window.hwnd())
}

/// Every visible, uncloaked top-level window with a title, or with none and an owner that has one
/// (a dialog, BUG-120), and at least 32 pixels on a side (or minimized), in Z order (topmost
/// first).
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
        .filter_map(|hwnd| describe(hwnd, foreground, true))
        // The list is what a person would call open windows; window_info still answers for any window.
        .filter(|w| !too_small(w.bounds, w.minimized))
        .collect())
}

/// One shown top-level window in the Z order, for what covers what (BUG-055): every visible,
/// uncloaked one, titled or not, whatever its size.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Layer {
    pub id: WindowId,
    /// The visible frame, in physical pixels.
    pub bounds: Rect,
    pub minimized: bool,
    /// Its owner, the owner's owner and so on (a menu, a dropdown or a dialog of a window is owned
    /// by it), at most eight.
    pub owners: Vec<WindowId>,
    /// The thread that made it; 0 when Windows would not say. A popup menu belongs to the thread
    /// that opened it: another window of the same program has its own thread (Codex).
    pub thread: u32,
    /// A popup menu (class `#32768`): it has no owner window, so only its thread ties it to the
    /// window whose menu it is (planchet, area 6 on rc.19).
    pub menu: bool,
    /// For a popup menu, the window owning it, as its thread says (`hwndMenuOwner`): that window's
    /// top level and root owner. `None` for any other window, or when it cannot be read (BUG-178).
    pub menu_owner: Option<(WindowId, WindowId)>,
    /// The process that made it; 0 when Windows would not say. A popup menu of mmc is owned by a
    /// window of its own, a new one per menu (planchet rc.28): only the process ties it to the
    /// window that opened it (BUG-178).
    pub process: u32,
}

/// Every shown top-level window, topmost first, but the taskbar and click-through overlays (a
/// window with `WS_EX_TRANSPARENT`, such as Motus's border): what a capture of a window's
/// rectangle may meet over it.
pub fn z_stack() -> Result<Vec<Layer>, Error> {
    z_stack_of(None)
}

/// As [`z_stack`], keeping `target` in it when it is the taskbar: what is over the taskbar is asked
/// only when the taskbar itself is what a capture is of (BUG-105).
pub fn z_stack_with(target: WindowId) -> Result<Vec<Layer>, Error> {
    z_stack_of(Some(target))
}

fn z_stack_of(keep: Option<WindowId>) -> Result<Vec<Layer>, Error> {
    let mut handles: Vec<HWND> = Vec::new();
    // SAFETY: `collect` only pushes into the Vec passed through lparam, which outlives the call.
    unsafe {
        EnumWindows(
            Some(collect),
            LPARAM(&mut handles as *mut Vec<HWND> as isize),
        )
    }
    .map_err(|e| Error::os("EnumWindows", &e))?;
    Ok(handles
        .into_iter()
        .filter_map(|hwnd| layer(hwnd, keep))
        .collect())
}

fn layer(hwnd: HWND, keep: Option<WindowId>) -> Option<Layer> {
    // SAFETY: the calls below only read properties of a window handle; a stale handle makes them
    // fail, which is handled.
    unsafe {
        if !IsWindowVisible(hwnd).as_bool() || is_cloaked(hwnd) {
            return None;
        }
        let style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
        if style & WS_EX_TRANSPARENT.0 != 0 {
            return None;
        }
        let class = read_text(|b| GetClassNameW(hwnd, b));
        let kept = keep.is_some_and(|id| id.0 == hwnd.0 as isize as i64);
        if !kept && (class == "Shell_TrayWnd" || class == "Shell_SecondaryTrayWnd") {
            return None;
        }
        let bounds = frame_bounds(hwnd)?;
        let minimized = IsIconic(hwnd).as_bool();
        let mut owners = Vec::new();
        let mut at = hwnd;
        while owners.len() < 8 {
            match GetWindow(at, GW_OWNER) {
                Ok(owner) if !owner.is_invalid() => {
                    owners.push(WindowId(owner.0 as isize as i64));
                    at = owner;
                }
                _ => break,
            }
        }
        let mut process = 0u32;
        let thread = GetWindowThreadProcessId(hwnd, Some(&mut process));
        Some(Layer {
            id: WindowId(hwnd.0 as isize as i64),
            bounds,
            minimized,
            owners,
            thread,
            menu: class == "#32768",
            menu_owner: (class == "#32768")
                .then(|| menu_owner_of(hwnd))
                .flatten()
                .map(|(root, owner)| (WindowId(root), WindowId(owner))),
            process,
        })
    }
}

/// The frames of every shown, uncloaked top-level window, titled or not, that is not minimized and
/// whose program's file name is one of `programs` (compared without case). A window whose program
/// cannot be opened is not matched.
pub fn shown_of(programs: &[&str]) -> Result<Vec<Rect>, Error> {
    let mut handles: Vec<HWND> = Vec::new();
    // SAFETY: `collect` only pushes into the Vec passed through lparam, which outlives the call.
    unsafe {
        EnumWindows(
            Some(collect),
            LPARAM(&mut handles as *mut Vec<HWND> as isize),
        )
    }
    .map_err(|e| Error::os("EnumWindows", &e))?;
    Ok(handles
        .into_iter()
        .filter_map(|hwnd| {
            // SAFETY: the calls below only read properties of a window handle; a stale handle
            // makes them fail, which is handled.
            unsafe {
                if !IsWindowVisible(hwnd).as_bool() || is_cloaked(hwnd) || IsIconic(hwnd).as_bool()
                {
                    return None;
                }
                let mut pid = 0u32;
                GetWindowThreadProcessId(hwnd, Some(&mut pid));
                let program = process_name(pid)?;
                if !programs.iter().any(|p| p.eq_ignore_ascii_case(&program)) {
                    return None;
                }
                frame_bounds(hwnd)
            }
        })
        .collect())
}

/// The programs whose windows Windows asks a secret in: the credential dialog, the consent (UAC)
/// dialog and the sign-in screen. No picture is taken of an area one of them is on (BUG-106).
pub const SECRET_HOSTS: [&str; 3] = ["CredentialUIBroker.exe", "consent.exe", "LogonUI.exe"];

/// Whether one of `frames` is on part of `area` (edge to edge is beside it, not on it).
fn touches(frames: &[Rect], area: Rect) -> bool {
    frames.iter().any(|frame| {
        let x0 = i64::from(frame.x.max(area.x));
        let y0 = i64::from(frame.y.max(area.y));
        let x1 = (i64::from(frame.x) + i64::from(frame.width))
            .min(i64::from(area.x) + i64::from(area.width));
        let y1 = (i64::from(frame.y) + i64::from(frame.height))
            .min(i64::from(area.y) + i64::from(area.height));
        x1 > x0 && y1 > y0
    })
}

/// Whether a shown window of one of [`SECRET_HOSTS`] is on part of `area` now. Asked by everything
/// that reads pixels of the screen, before and after it reads them.
///
/// Limit: a window is matched by its program's file name, and a program Windows will not let this
/// process open has no name here, so such a window is not matched. Whether that happens for the
/// credential dialog has not been observed (BUG-106).
pub fn secret_window_on(area: Rect) -> Result<bool, Error> {
    Ok(touches(&shown_of(&SECRET_HOSTS)?, area))
}

/// The current state of one window, `None` when it no longer exists or is not shown.
pub fn window_info(id: WindowId) -> Option<WindowInfo> {
    let hwnd = id.hwnd();
    // SAFETY: IsWindow accepts any value and only reports validity.
    if !unsafe { IsWindow(Some(hwnd)) }.as_bool() {
        return None;
    }
    // SAFETY: no preconditions.
    describe(hwnd, unsafe { GetForegroundWindow() }, true)
}

/// As [`window_info`], also for a shown window with no title (the taskbar): what can be inspected
/// can be captured (BUG-105). For looking only: an act on a window goes by [`window_info`].
pub fn window_info_untitled(id: WindowId) -> Option<WindowInfo> {
    let hwnd = id.hwnd();
    // SAFETY: IsWindow accepts any value and only reports validity.
    if !unsafe { IsWindow(Some(hwnd)) }.as_bool() {
        return None;
    }
    // SAFETY: no preconditions.
    describe(hwnd, unsafe { GetForegroundWindow() }, false)
}

/// The window in front and the process that owns it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Foreground {
    pub id: WindowId,
    /// 0 when Windows would not say.
    pub pid: u32,
    /// The executable's file name; `None` when the process cannot be opened.
    pub process: Option<String>,
    /// When its thread is in a menu now, the top-level window owning that menu (`hwndMenuOwner`):
    /// a menu left open is named by it (BUG-113 b). `None` otherwise.
    pub menu_owner: Option<WindowId>,
}

/// The window that has the foreground now, `None` when there is none (a moment of transition).
pub fn foreground() -> Option<Foreground> {
    // SAFETY: no preconditions.
    let hwnd = unsafe { GetForegroundWindow() };
    if hwnd.is_invalid() {
        return None;
    }
    let mut pid = 0u32;
    // SAFETY: `pid` is a valid u32; a stale handle leaves it 0.
    unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
    Some(Foreground {
        id: WindowId(hwnd.0 as isize as i64),
        pid,
        process: if pid == 0 { None } else { process_name(pid) },
        menu_owner: menu_owner_of(hwnd)
            .map(|(root, _)| WindowId(root))
            .filter(|root| root.0 != 0),
    })
}

/// What keeps the person at the computer without any input: `full_screen` when a game, a video or a
/// presentation fills the screen, `screen_kept_on` when a program asks Windows to keep the screen
/// on, as a video that plays in a window does (BUG-369). `None` when neither is so or Windows does
/// not say. No window and no title is read.
pub fn person_watching() -> Option<&'static str> {
    use windows::Win32::System::Power::{
        CallNtPowerInformation, ES_DISPLAY_REQUIRED, SystemExecutionState,
    };
    use windows::Win32::UI::Shell::{
        QUNS_BUSY, QUNS_PRESENTATION_MODE, QUNS_RUNNING_D3D_FULL_SCREEN,
        SHQueryUserNotificationState,
    };
    // SAFETY: no preconditions; the state is returned by value.
    if let Ok(state) = unsafe { SHQueryUserNotificationState() }
        && [
            QUNS_BUSY,
            QUNS_RUNNING_D3D_FULL_SCREEN,
            QUNS_PRESENTATION_MODE,
        ]
        .contains(&state)
    {
        return Some("full_screen");
    }
    let mut kept = 0u32;
    // SAFETY: the out-pointer is to a local u32 and its exact size is given.
    let status = unsafe {
        CallNtPowerInformation(
            SystemExecutionState,
            None,
            0,
            Some((&raw mut kept).cast()),
            4,
        )
    };
    (status.is_ok() && kept & ES_DISPLAY_REQUIRED.0 != 0).then_some("screen_kept_on")
}

/// The window that holds the mouse capture in a thread, `None` when none does or the thread
/// cannot be asked; 0 asks the thread that is in front. A held capture takes every click of the
/// pointer while that thread is in front (BUG-302).
fn capture_of_thread(thread: u32) -> Option<HWND> {
    use windows::Win32::UI::WindowsAndMessaging::{GUITHREADINFO, GetGUIThreadInfo};
    let mut info = GUITHREADINFO {
        cbSize: u32::try_from(std::mem::size_of::<GUITHREADINFO>()).unwrap_or(u32::MAX),
        ..Default::default()
    };
    // SAFETY: an out-pointer to a local that outlives the call, with its size set.
    if unsafe { GetGUIThreadInfo(thread, &mut info) }.is_err() {
        return None;
    }
    (!info.hwndCapture.is_invalid()).then_some(info.hwndCapture)
}

/// The window that holds the mouse capture in the thread that is in front now, with its program:
/// what `motus doctor` prints when the person's clicks go nowhere (BUG-302). No title is read.
pub fn front_capture() -> Option<(WindowId, Option<String>)> {
    let holder = capture_of_thread(0)?;
    let mut pid = 0u32;
    // SAFETY: `pid` is a valid u32; a stale handle leaves it 0.
    unsafe { GetWindowThreadProcessId(holder, Some(&mut pid)) };
    Some((
        WindowId(holder.0 as isize as i64),
        if pid == 0 { None } else { process_name(pid) },
    ))
}

/// Whether `id` is a window that exists (listed or not).
pub fn exists(id: WindowId) -> bool {
    // SAFETY: IsWindow accepts any value and only reports validity.
    unsafe { IsWindow(Some(id.hwnd())) }.as_bool()
}

/// Whether the window is minimized; `None` when it does not exist.
pub fn is_minimized(id: WindowId) -> Option<bool> {
    // SAFETY: IsIconic only reads the window's state; a stale handle gives false.
    exists(id).then(|| unsafe { IsIconic(id.hwnd()) }.as_bool())
}

/// The show state of the window; `None` when it does not exist. Minimized is read first: a
/// window minimized from the maximized state still answers `IsZoomed`.
pub fn state(id: WindowId) -> Option<WindowState> {
    let hwnd = id.hwnd();
    // SAFETY: IsIconic and IsZoomed only read the window's state; a stale handle gives false.
    exists(id).then(|| unsafe {
        if IsIconic(hwnd).as_bool() {
            WindowState::Minimized
        } else if IsZoomed(hwnd).as_bool() {
            WindowState::Maximized
        } else {
            WindowState::Restored
        }
    })
}

/// Asks the window to take `state` (`SW_MAXIMIZE`, `SW_RESTORE`, `SW_MINIMIZE`) with
/// `ShowWindowAsync`, which returns at once: `ShowWindow` sends a message to the window's own
/// thread and waits, so a hung window would hang Motus. The window changes a moment later;
/// whether it did is for the caller to read back, polling ([`state`]).
pub fn set_state(id: WindowId, state: WindowState) -> Result<(), Error> {
    let hwnd = id.hwnd();
    if !exists(id) {
        return Err(Error::new("set_state", "the window does not exist"));
    }
    let command = match state {
        WindowState::Maximized => SW_MAXIMIZE,
        WindowState::Restored => SW_RESTORE,
        WindowState::Minimized => SW_MINIMIZE,
    };
    // SAFETY: ShowWindowAsync only queues the request for the window's thread; a stale handle
    // fails.
    if unsafe { ShowWindowAsync(hwnd, command) }.as_bool() {
        Ok(())
    } else {
        Err(Error::new("set_state", "ShowWindowAsync was refused"))
    }
}

/// The window's frame as `windows_list` reports it (the visible frame, without the invisible
/// resize borders); `None` when the window does not exist.
pub fn frame(id: WindowId) -> Option<Rect> {
    let hwnd = id.hwnd();
    if !exists(id) {
        return None;
    }
    frame_bounds(hwnd).or_else(|| outer_rect(hwnd).map(rect_of))
}

/// The work area (the monitor less the taskbar and docked bars) of the monitor that holds most
/// of window `id`, in the space of [`frame`]; `None` when the window does not exist (M-52).
pub fn work_area(id: WindowId) -> Option<Rect> {
    use windows::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow,
    };
    if !exists(id) {
        return None;
    }
    // SAFETY: a window handle and a flag; with DEFAULTTONEAREST it always names a monitor.
    let monitor = unsafe { MonitorFromWindow(id.hwnd(), MONITOR_DEFAULTTONEAREST) };
    let mut info = MONITORINFO {
        cbSize: u32::try_from(std::mem::size_of::<MONITORINFO>()).ok()?,
        ..Default::default()
    };
    // SAFETY: `info` is a properly sized MONITORINFO that GetMonitorInfoW fills.
    if !unsafe { GetMonitorInfoW(monitor, &mut info) }.as_bool() {
        return None;
    }
    let r = info.rcWork;
    Some(Rect {
        x: r.left,
        y: r.top,
        width: r.right.checked_sub(r.left)?,
        height: r.bottom.checked_sub(r.top)?,
    })
}

/// Whether what is under the screen point (`x`, `y`) belongs to window `aim`, read the moment it
/// is asked: its top-level window is `aim`, or both are owned by the same window (a menu, a
/// dropdown or a dialog the application opened). False when no window is there.
pub fn point_belongs_to(x: i32, y: i32, aim: WindowId) -> bool {
    use windows::Win32::Foundation::POINT;
    use windows::Win32::UI::WindowsAndMessaging::{
        GA_ROOT, GA_ROOTOWNER, GetAncestor, WindowFromPoint,
    };
    // SAFETY: a point by value; the call returns a handle or null.
    let hit = unsafe { WindowFromPoint(POINT { x, y }) };
    if hit.is_invalid() {
        return false;
    }
    // SAFETY: window handles; GetAncestor walks the parent (GA_ROOT) or owner (GA_ROOTOWNER)
    // chain and returns null for a handle that is gone.
    let (root, hit_owner, aim_owner) = unsafe {
        (
            GetAncestor(hit, GA_ROOT),
            GetAncestor(hit, GA_ROOTOWNER),
            GetAncestor(aim.hwnd(), GA_ROOTOWNER),
        )
    };
    if root == aim.hwnd() || (!hit_owner.is_invalid() && hit_owner == aim_owner) {
        return true;
    }
    // A popup menu has no owner chain back to the window that opened it (BUG-178). Its thread
    // says which window owns the menu it is showing: that window, read to its top level, must be
    // the target, or owned with it. Only read on the way to a refusal.
    // SAFETY: reads the class of a window handle; a gone handle gives an empty class.
    let class = unsafe { read_text(|b| GetClassNameW(root, b)) };
    let owned = menu_owner_of(root);
    let (menu_root, menu_owner) = owned.unwrap_or((0, 0));
    let aim_root_owner = aim_owner.0 as isize as i64;
    if menu_of_the_aim(&class, menu_root, menu_owner, aim.0, aim_root_owner) {
        return true;
    }
    // mmc owns each menu by a window of its own, never the target's (planchet rc.28): a menu
    // its thread is showing, of the target's own process, with the target in front, is its.
    let mut menu_process = 0u32;
    let mut aim_process = 0u32;
    // SAFETY: window handles and out-pointers to locals; a gone handle leaves 0.
    let in_front = unsafe {
        GetWindowThreadProcessId(root, Some(&mut menu_process));
        GetWindowThreadProcessId(aim.hwnd(), Some(&mut aim_process));
        GetForegroundWindow() == aim.hwnd()
    };
    // The list of a drop-down box is a window of its own as well, never in a menu.
    let list = class == "ComboLBox";
    menu_of_the_app(
        class == "#32768" || list,
        owned.is_some() || list,
        menu_process,
        aim_process,
        in_front,
    )
}

/// Whether a popup menu (`menu`) whose thread is in a menu now (`showing`) is the target's own
/// app's: made by the target's process (both known) while the target is in front (BUG-178).
pub fn menu_of_the_app(
    menu: bool,
    showing: bool,
    menu_process: u32,
    aim_process: u32,
    aim_in_front: bool,
) -> bool {
    menu && showing && aim_in_front && menu_process != 0 && menu_process == aim_process
}

/// What the thread of a popup menu says about the menu it shows (BUG-178): whether it is in a menu
/// now, and the window owning that menu (`hwndMenuOwner`) with its top-level window and root owner,
/// as ids (0 for none). `None` when the thread cannot be read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MenuReading {
    pub in_menu: bool,
    pub owner: i64,
    pub root: i64,
    pub root_owner: i64,
}

/// Reads [`MenuReading`] from the GUI state of the thread of `menu`.
pub fn menu_reading(menu: WindowId) -> Option<MenuReading> {
    read_menu(menu.hwnd())
}

fn read_menu(menu: HWND) -> Option<MenuReading> {
    use windows::Win32::UI::WindowsAndMessaging::{
        GA_ROOT, GA_ROOTOWNER, GUI_INMENUMODE, GUITHREADINFO, GetAncestor, GetGUIThreadInfo,
    };
    let mut info = GUITHREADINFO {
        cbSize: u32::try_from(std::mem::size_of::<GUITHREADINFO>()).unwrap_or(u32::MAX),
        ..Default::default()
    };
    // SAFETY: a window handle and an out-pointer to a local that outlives the calls; a gone
    // handle gives thread 0, which is not asked; GetAncestor of a null handle returns null.
    unsafe {
        let thread = GetWindowThreadProcessId(menu, None);
        if thread == 0 || GetGUIThreadInfo(thread, &mut info).is_err() {
            return None;
        }
        let owner = info.hwndMenuOwner;
        let id = |hwnd: HWND| hwnd.0 as isize as i64;
        Some(MenuReading {
            in_menu: info.flags.0 & GUI_INMENUMODE.0 != 0,
            owner: id(owner),
            root: if owner.is_invalid() {
                0
            } else {
                id(GetAncestor(owner, GA_ROOT))
            },
            root_owner: if owner.is_invalid() {
                0
            } else {
                id(GetAncestor(owner, GA_ROOTOWNER))
            },
        })
    }
}

/// The window owning the popup menu `menu`'s thread is showing: its top-level window and its root
/// owner, as ids. `None` when the thread shows no menu now or cannot be read. A popup menu has no
/// owner chain back to the window that opened it (BUG-178), and may run on another thread than
/// that window's (mmc, planchet rc.26). The thread must be in a menu now: its owner is then the
/// shown menu's (Codex on #290).
fn menu_owner_of(menu: HWND) -> Option<(i64, i64)> {
    read_menu(menu)
        .filter(|m| m.in_menu && m.owner != 0)
        .map(|m| (m.root, m.root_owner))
}

/// Whether a window of class `class` is a popup menu the target showed (BUG-178): the window
/// owning the menu, at its top level (`menu_root`) or its root owner (`menu_owner`), is the target
/// `aim` or shares its root owner `aim_owner`. 0 is no window.
fn menu_of_the_aim(class: &str, menu_root: i64, menu_owner: i64, aim: i64, aim_owner: i64) -> bool {
    class == "#32768"
        && ((menu_root != 0 && menu_root == aim) || (menu_owner != 0 && menu_owner == aim_owner))
}

/// The top-level window under the screen point (`x`, `y`), read the moment it is asked; `None` when
/// no window is there (BUG-164: a click refused for a covered point names what covers it).
pub fn root_at(x: i32, y: i32) -> Option<WindowId> {
    use windows::Win32::Foundation::POINT;
    use windows::Win32::UI::WindowsAndMessaging::{GA_ROOT, GetAncestor, WindowFromPoint};
    // SAFETY: a point by value; the call returns a handle or null.
    let hit = unsafe { WindowFromPoint(POINT { x, y }) };
    if hit.is_invalid() {
        return None;
    }
    // SAFETY: a window handle; GetAncestor returns null for a handle that is gone.
    let root = unsafe { GetAncestor(hit, GA_ROOT) };
    (!root.is_invalid()).then_some(WindowId(root.0 as isize as i64))
}

/// Whether each corner of `frame` lies inside the work area of some monitor: a window spread over
/// two screens is inside; one whose corner sits behind a taskbar or on no screen is not (M-52).
pub fn within_work_areas(frame: Rect) -> bool {
    use windows::Win32::Foundation::POINT;
    use windows::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MONITOR_DEFAULTTONULL, MONITORINFO, MonitorFromPoint,
    };
    let (Some(right), Some(bottom)) = (
        frame
            .x
            .checked_add(frame.width)
            .and_then(|r| r.checked_sub(1)),
        frame
            .y
            .checked_add(frame.height)
            .and_then(|b| b.checked_sub(1)),
    ) else {
        return false;
    };
    [
        (frame.x, frame.y),
        (right, frame.y),
        (frame.x, bottom),
        (right, bottom),
    ]
    .into_iter()
    .all(|(x, y)| {
        // SAFETY: a point and a flag; with DEFAULTTONULL a point on no monitor gives null.
        let monitor = unsafe { MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONULL) };
        if monitor.is_invalid() {
            return false;
        }
        let Ok(size) = u32::try_from(std::mem::size_of::<MONITORINFO>()) else {
            return false;
        };
        let mut info = MONITORINFO {
            cbSize: size,
            ..Default::default()
        };
        // SAFETY: `info` is a properly sized MONITORINFO that GetMonitorInfoW fills.
        if !unsafe { GetMonitorInfoW(monitor, &mut info) }.as_bool() {
            return false;
        }
        let w = info.rcWork;
        x >= w.left && x < w.right && y >= w.top && y < w.bottom
    })
}

/// Moves and resizes the window so that its visible frame becomes `to` (the same space and
/// measure as `bounds` in `windows_list`). `SetWindowPos` takes the outer rectangle, which has
/// invisible borders the frame lacks, so they are added back. Never changes the Z order or the
/// activation. Whether Windows kept the rectangle is for the caller to read back ([`frame`]).
pub fn move_to(id: WindowId, to: Rect) -> Result<(), Error> {
    let hwnd = id.hwnd();
    if !exists(id) {
        return Err(Error::new("move_to", "the window does not exist"));
    }
    let outer = outer_rect(hwnd);
    let visible = frame_bounds(hwnd);
    let (dl, dt, dw, dh) = match (outer, visible) {
        (Some(o), Some(v)) => (
            v.x - o.left,
            v.y - o.top,
            (o.right - o.left) - v.width,
            (o.bottom - o.top) - v.height,
        ),
        _ => (0, 0, 0, 0),
    };
    // SAFETY: SetWindowPos only acts on the window handle; a stale handle fails.
    unsafe {
        SetWindowPos(
            hwnd,
            None,
            to.x - dl,
            to.y - dt,
            to.width + dw,
            to.height + dh,
            SWP_NOZORDER | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS,
        )
    }
    .map_err(|e| Error::os("SetWindowPos", &e))
}

/// Posts `WM_CLOSE`, which is what the window's close button does: the application decides
/// whether to close (it may ask to save). Never ends the process, never destroys the window.
pub fn post_close(id: WindowId) -> Result<(), Error> {
    if !exists(id) {
        return Err(Error::new("post_close", "the window does not exist"));
    }
    // SAFETY: PostMessageW only queues a message for the window; a stale handle fails.
    unsafe {
        PostMessageW(
            Some(id.hwnd()),
            WM_CLOSE,
            Default::default(),
            Default::default(),
        )
    }
    .map_err(|e| Error::os("PostMessageW", &e))
}

/// Whether the window has the always-on-top style; `None` when it does not exist.
pub fn is_topmost(id: WindowId) -> Option<bool> {
    exists(id).then(|| has_topmost_style(id.hwnd()))
}

/// Puts the window in or out of the always-on-top group without moving, resizing or activating
/// it. Whether it took is for the caller to read back ([`is_topmost`]).
pub fn set_topmost(id: WindowId, topmost: bool) -> Result<(), Error> {
    if !exists(id) {
        return Err(Error::new("set_topmost", "the window does not exist"));
    }
    let after = if topmost {
        HWND_TOPMOST
    } else {
        HWND_NOTOPMOST
    };
    // SAFETY: SetWindowPos only acts on the window handle; a stale handle fails.
    unsafe {
        SetWindowPos(
            id.hwnd(),
            Some(after),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS,
        )
    }
    .map_err(|e| Error::os("SetWindowPos", &e))
}

/// The process that owns the window; `None` when the window does not exist or Windows would not
/// say.
pub fn owner_pid(id: WindowId) -> Option<u32> {
    if !exists(id) {
        return None;
    }
    let mut pid = 0u32;
    // SAFETY: `pid` is a valid u32; a stale handle leaves it 0.
    unsafe { GetWindowThreadProcessId(id.hwnd(), Some(&mut pid)) };
    (pid != 0).then_some(pid)
}

fn has_topmost_style(hwnd: HWND) -> bool {
    // SAFETY: GetWindowLongPtrW only reads the window's extended style; a stale handle gives 0.
    let style = unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) } as u32;
    style & WS_EX_TOPMOST.0 != 0
}

fn outer_rect(hwnd: HWND) -> Option<RECT> {
    let mut r = RECT::default();
    // SAFETY: `r` is a writable RECT.
    unsafe { GetWindowRect(hwnd, &mut r) }.ok()?;
    Some(r)
}

fn rect_of(r: RECT) -> Rect {
    Rect {
        x: r.left,
        y: r.top,
        width: (r.right - r.left).max(0),
        height: (r.bottom - r.top).max(0),
    }
}

/// Restores the window when it is minimized and asks Windows to put it in front, past the
/// foreground lock, then waits up to about 600 ms. It does NOT say whether that worked: the
/// caller reads the foreground back ([`foreground`]). Windows lets only the foreground thread
/// (or a thread attached to its input) take the foreground, so the first attempt attaches this
/// thread's input to the current foreground window's thread and the target's, raises the window
/// and detaches; if another window is still in front, a lone Alt tap (Windows counts it as the
/// person's last input) and a second `SetForegroundWindow` follow.
///
/// Call it from one thread at a time: it attaches and detaches the calling thread's input queue.
pub fn raise(id: WindowId) -> Result<(), Error> {
    let hwnd = id.hwnd();
    if !exists(id) {
        return Err(Error::new("raise", "the window does not exist"));
    }
    // SAFETY: IsIconic and ShowWindow only act on the window handle; a stale handle fails.
    unsafe {
        if IsIconic(hwnd).as_bool() {
            let _ = ShowWindow(hwnd, SW_RESTORE);
        }
    }
    raise_attached(hwnd);
    if !wait_front(hwnd, FIRST_TRY_MS) {
        // The Alt key-up is sent only after a delivered key-down, and retried, so Alt is never
        // left held. Windows drops it when an elevated window is in front, and then the
        // read-back reports the refusal.
        if crate::input::key(VK_MENU, Press::Down).is_ok() {
            for _ in 0..3 {
                if crate::input::key(VK_MENU, Press::Up).is_ok() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
        }
        // SAFETY: SetForegroundWindow only acts on the window handle; a stale handle fails.
        let _ = unsafe { SetForegroundWindow(hwnd) };
        wait_front(hwnd, FRONT_WAIT_MS - FIRST_TRY_MS);
    }
    Ok(())
}

/// Asks the window to minimize and waits up to about 400 ms for it to say it is. Whether it
/// ended minimized is for the caller to read back ([`is_minimized`]).
pub fn minimize(id: WindowId) -> Result<(), Error> {
    let hwnd = id.hwnd();
    if !exists(id) {
        return Err(Error::new("minimize", "the window does not exist"));
    }
    // SAFETY: ShowWindow only acts on the window handle; a stale handle fails.
    let _ = unsafe { ShowWindow(hwnd, SW_MINIMIZE) };
    let deadline = Instant::now() + Duration::from_millis(MINIMIZE_WAIT_MS);
    // SAFETY: IsIconic only reads the window's state.
    while !unsafe { IsIconic(hwnd) }.as_bool() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(20));
    }
    Ok(())
}

/// Raises `hwnd` with this thread's input queue attached to the foreground window's thread and
/// to the target's, so `SetForegroundWindow` is allowed; always detaches again.
fn raise_attached(hwnd: HWND) {
    // SAFETY: thread ids come from live windows or the calling thread; a failed attach is
    // skipped, and every successful attach is detached on the return path. Nothing between
    // the attach and the detach panics (only Win32 calls whose results are ignored).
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

unsafe extern "system" fn collect(hwnd: HWND, lparam: LPARAM) -> BOOL {
    // SAFETY: lparam is the &mut Vec<HWND> list_windows passed, alive for the enumeration.
    let handles = unsafe { &mut *(lparam.0 as *mut Vec<HWND>) };
    handles.push(hwnd);
    BOOL(1)
}

fn describe(hwnd: HWND, foreground: HWND, titled_only: bool) -> Option<WindowInfo> {
    // SAFETY: the calls below only read properties of a window handle; a stale handle makes
    // them fail, which is handled.
    unsafe {
        if !IsWindowVisible(hwnd).as_bool() || is_cloaked(hwnd) {
            return None;
        }
        let title = read_text(|b| GetWindowTextW(hwnd, b));
        // A dialog of a titled window (a browser's F12 prompt) has no title of its own: it is
        // listed and acted on like its owner (BUG-120). The taskbar, owned by nothing, is not.
        if titled_only && !listed_by_title(&title, || owned_by_titled(hwnd)) {
            return None;
        }
        let bounds = frame_bounds(hwnd)?;
        let minimized = IsIconic(hwnd).as_bool();
        let class = read_text(|b| GetClassNameW(hwnd, b));
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        Some(WindowInfo {
            id: WindowId(hwnd.0 as isize as i64),
            title,
            class,
            pid,
            process: process_name(pid),
            bounds,
            minimized,
            // A window minimized from the maximized state still answers IsZoomed.
            maximized: IsZoomed(hwnd).as_bool() && !minimized,
            topmost: has_topmost_style(hwnd),
            foreground: hwnd == foreground,
        })
    }
}

/// The side, in physical pixels, below which a window that is not minimized is a helper no person
/// works in (BUG-050: a 16x16 tool window was listed as an open window). A minimized window keeps
/// its listing whatever its frame reads.
const SMALLEST_SIDE: i32 = 32;

/// Whether a window with this title is in the list of open windows: a title, or none and an owner
/// that has one (a dialog, BUG-120). The owner is looked up only for a window with no title.
fn listed_by_title(title: &str, owner_titled: impl FnOnce() -> bool) -> bool {
    !title.is_empty() || owner_titled()
}

/// Whether the direct owner of `hwnd` is a shown, uncloaked window with a title: one the list
/// itself would hold (Codex).
fn owned_by_titled(hwnd: HWND) -> bool {
    // SAFETY: the calls below only read properties of window handles; a stale handle makes them
    // fail, which answers false.
    unsafe {
        match GetWindow(hwnd, GW_OWNER) {
            Ok(owner) if !owner.is_invalid() => {
                IsWindowVisible(owner).as_bool()
                    && !is_cloaked(owner)
                    && !read_text(|b| GetWindowTextW(owner, b)).is_empty()
            }
            _ => false,
        }
    }
}

fn too_small(bounds: Rect, minimized: bool) -> bool {
    !minimized && (bounds.width < SMALLEST_SIDE || bounds.height < SMALLEST_SIDE)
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

#[cfg(test)]
mod tests {
    use super::*;

    /// BUG-302: "after a period of Motus use I cannot click any element", Explorer above all. A folder
    /// is clicked after each thing Motus does to put a window in front, and the test says after which
    /// of them the click selects nothing, whether an Escape ends it, and what holds the mouse then.
    #[test]
    #[ignore = "desktop: opens a folder, clicks and types; run in the Windows test VM"]
    fn a_folder_takes_a_click_after_each_way_motus_puts_a_window_in_front() {
        use crate::input::{self, Button};
        use std::process::Stdio;

        /// What the test opened or may be holding, let go also when it panics.
        struct Tidy {
            children: Vec<std::process::Child>,
            shown: Option<WindowId>,
            folder: std::path::PathBuf,
        }
        impl Drop for Tidy {
            fn drop(&mut self) {
                let _ = input::button(Button::Left, Press::Up);
                let _ = input::key(VK_MENU, Press::Up);
                // The folder first: its process may live as long as its window.
                if let Some(shown) = self.shown {
                    let _ = post_close(shown);
                    std::thread::sleep(Duration::from_secs(3));
                }
                for child in &mut self.children {
                    let _ = child.kill();
                    let _ = child.wait();
                }
                let _ = std::fs::remove_dir_all(&self.folder);
            }
        }
        let pause = |ms: u64| std::thread::sleep(Duration::from_millis(ms));
        let folder = std::env::temp_dir().join(format!("motus-probe-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        for name in ["one", "two", "three", "four"] {
            std::fs::write(folder.join(format!("probe-{name}.txt")), name).unwrap();
        }
        let title = folder.file_name().unwrap().to_string_lossy().into_owned();
        let window_of = |matches: &dyn Fn(&WindowInfo) -> bool| {
            for _ in 0..100 {
                if let Some(found) = list_windows().unwrap().into_iter().find(|w| matches(w)) {
                    return found.id;
                }
                pause(100);
            }
            panic!("the window did not open");
        };
        // No output: a child that keeps the test's own output open keeps its log open too.
        let mut tidy = Tidy {
            children: Vec::new(),
            shown: None,
            folder: folder.clone(),
        };
        let explorer = std::process::Command::new("explorer.exe")
            .arg(&folder)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        tidy.children.push(explorer);
        let shown = window_of(&|w| w.class == "CabinetWClass" && w.title.contains(&title));
        tidy.shown = Some(shown);
        let other = std::process::Command::new("charmap.exe")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let other_pid = other.id();
        tidy.children.push(other);
        let behind = window_of(&|w| w.pid == other_pid);
        pause(1_500);

        // Clicks a file as a person would and says whether it is the selected one after.
        let click = |name: &str| -> bool {
            let item = || {
                crate::uia::elements_named(shown, &format!("probe-{name}"))
                    .unwrap()
                    .elements
                    .into_iter()
                    .find(|e| e.kind == "list_item" && e.position.is_some())
            };
            let Some([left, top, right, bottom]) = item().and_then(|e| e.position) else {
                println!("  {name}: not on the screen");
                return false;
            };
            input::move_to(left.midpoint(right), top.midpoint(bottom)).unwrap();
            pause(60);
            input::button(Button::Left, Press::Down).unwrap();
            pause(60);
            input::button(Button::Left, Press::Up).unwrap();
            pause(500);
            item().is_some_and(|e| e.selected == Some(true))
        };
        let tap = |vk: u16| {
            input::key(vk, Press::Down).unwrap();
            pause(20);
            input::key(vk, Press::Up).unwrap();
            pause(300);
        };
        let state = |when: &str| {
            println!(
                "  {when}: in front {:?}, folder's thread in a menu {:?}, capture {:?}",
                foreground().map(|f| (f.id.0, f.process)),
                read_menu(shown.hwnd()).map(|menu| menu.in_menu),
                front_capture()
            );
        };

        let mut deaf = Vec::new();
        let mut check = |what: &str, act: &dyn Fn()| {
            raise(shown).unwrap();
            pause(300);
            click("four");
            act();
            println!("{what}");
            state("before the clicks");
            let clicks = [click("one"), click("two"), click("three")];
            state("after the clicks");
            println!("  selected at each click: {clicks:?}");
            if clicks != [true; 3] {
                deaf.push(what.to_owned());
                tap(0x1B);
                println!("  after an Escape: {}", click("one"));
            }
        };
        check("nothing", &|| {});
        check("20 joined raises, one window and the other", &|| {
            for _ in 0..20 {
                raise_attached(behind.hwnd());
                pause(60);
                raise_attached(shown.hwnd());
                pause(60);
            }
        });
        check("a lone Alt with the folder in front", &|| tap(VK_MENU));
        check("three lone Alts", &|| (0..3).for_each(|_| tap(VK_MENU)));
        check("a lone Alt, then the other window and back", &|| {
            tap(VK_MENU);
            raise_attached(behind.hwnd());
            pause(200);
            tap(VK_MENU);
            raise_attached(shown.hwnd());
            pause(200);
        });
        check("a joined raise in the middle of an Alt", &|| {
            input::key(VK_MENU, Press::Down).unwrap();
            raise_attached(behind.hwnd());
            input::key(VK_MENU, Press::Up).unwrap();
            pause(200);
            raise_attached(shown.hwnd());
            pause(200);
        });
        check("a joined raise in the middle of a click", &|| {
            input::button(Button::Left, Press::Down).unwrap();
            raise_attached(behind.hwnd());
            input::button(Button::Left, Press::Up).unwrap();
            pause(200);
            raise_attached(shown.hwnd());
            pause(200);
        });

        drop(tidy);
        assert!(deaf.is_empty(), "no selection after: {deaf:?}");
    }

    /// BUG-178: a popup menu whose owning window is the target, or owned with it, counts as the
    /// target's; a menu of another window (of the same program too), a window of another class,
    /// or a menu with no owner does not (Codex on #284).
    #[test]
    fn a_menu_the_target_showed_belongs_to_it() {
        assert!(menu_of_the_aim("#32768", 7, 7, 7, 7));
        assert!(menu_of_the_aim("#32768", 9, 3, 7, 3));
        assert!(!menu_of_the_aim("#32768", 9, 9, 7, 7));
        assert!(!menu_of_the_aim("#32770", 7, 7, 7, 7));
        assert!(!menu_of_the_aim("#32768", 0, 0, 7, 0));
        // BUG-178 on rc.28: mmc's menu, owned by a window of its own, of the target's process
        // with the target in front, is the target's; any one condition missing, it is not.
        assert!(menu_of_the_app(true, true, 4064, 4064, true));
        assert!(!menu_of_the_app(false, true, 4064, 4064, true));
        assert!(!menu_of_the_app(true, false, 4064, 4064, true));
        assert!(!menu_of_the_app(true, true, 4064, 5000, true));
        assert!(!menu_of_the_app(true, true, 4064, 4064, false));
        assert!(!menu_of_the_app(true, true, 0, 0, true));
    }

    fn rect(width: i32, height: i32) -> Rect {
        Rect {
            x: 0,
            y: 0,
            width,
            height,
        }
    }

    /// BUG-106: a secret window anywhere on the area is found; one beside it is not.
    #[test]
    fn a_secret_window_on_the_area_is_found_and_one_beside_it_is_not() {
        let rect = |x, y, width, height| Rect {
            x,
            y,
            width,
            height,
        };
        let area = rect(100, 100, 800, 600);
        assert!(!touches(&[], area));
        assert!(
            touches(&[rect(850, 650, 400, 300)], area),
            "a corner over it"
        );
        assert!(touches(&[rect(0, 0, 3000, 2000)], area), "all over it");
        assert!(
            !touches(&[rect(900, 100, 400, 300)], area),
            "beside it, edge to edge"
        );
        assert!(touches(
            &[rect(2000, 0, 10, 10), rect(300, 300, 50, 50)],
            area
        ));
        // A frame of no size is on nothing; sizes at the edge of i32 do not overflow.
        assert!(!touches(&[rect(300, 300, 0, 0)], area));
        assert!(touches(
            &[rect(i32::MAX - 10, 0, i32::MAX, 10)],
            rect(i32::MAX - 5, 0, i32::MAX, 5)
        ));
    }

    /// BUG-106: windows are found by their program's file name, without case; a name no program
    /// has finds none. Reads only; with no shown taskbar there is nothing to compare.
    #[test]
    fn shown_windows_are_found_by_program_name() {
        assert_eq!(
            shown_of(&["no-such-program-of-motus.exe"]).expect("list"),
            vec![]
        );
        assert_eq!(shown_of(&[]).expect("list"), vec![]);
        let Some(taskbar) = find_by_class("Shell_TrayWnd").filter(|id| is_shown(*id)) else {
            return;
        };
        let Some(info) = window_info_untitled(taskbar) else {
            return;
        };
        let Some(program) = info.process else {
            return;
        };
        let frames = shown_of(&[&program.to_uppercase()]).expect("list");
        assert!(
            frames.contains(&info.bounds),
            "the taskbar's frame is among its program's"
        );
    }

    /// BUG-105: the taskbar is shown and has no title. It is not in the list of open windows, and
    /// `window_info` answers for it, so a capture finds what an inspection finds. Reads only; on a
    /// machine with no shown taskbar (a session without a shell) there is nothing to compare.
    #[test]
    fn a_shown_window_with_no_title_is_described_and_not_listed() {
        let Some(taskbar) = find_by_class("Shell_TrayWnd") else {
            return;
        };
        if !is_shown(taskbar) {
            return;
        }
        let Some(info) = window_info_untitled(taskbar) else {
            // Cloaked or without a frame: not a window a capture could take either.
            return;
        };
        assert_eq!(info.class, "Shell_TrayWnd");
        if info.title.is_empty() {
            let listed = list_windows().expect("the list");
            assert!(
                listed.iter().all(|w| w.id != taskbar),
                "untitled, so not listed"
            );
            // An act goes by window_info, which still does not answer for it.
            assert!(window_info(taskbar).is_none());
        }
        // It is in the stack only when asked for by its own id.
        assert!(z_stack().expect("stack").iter().all(|l| l.id != taskbar));
        assert!(
            z_stack_with(taskbar)
                .expect("stack")
                .iter()
                .any(|l| l.id == taskbar)
        );
    }

    /// BUG-120: a window with no title is listed only when its owner has one (a dialog); the owner
    /// is not looked up for a titled window.
    #[test]
    fn a_window_with_no_title_is_listed_only_as_the_dialog_of_a_titled_one() {
        assert!(listed_by_title("Notepad", || panic!(
            "not looked up for a titled window"
        )));
        assert!(listed_by_title("", || true));
        assert!(!listed_by_title("", || false));
    }

    #[test]
    fn a_window_smaller_than_32_pixels_on_a_side_is_not_listed_unless_minimized() {
        assert!(too_small(rect(16, 16), false));
        assert!(too_small(rect(31, 600), false));
        assert!(too_small(rect(800, 31), false));
        assert!(!too_small(rect(32, 32), false));
        assert!(!too_small(rect(800, 600), false));
        assert!(!too_small(rect(0, 0), true));
        assert!(!too_small(rect(16, 16), true));
    }
}
