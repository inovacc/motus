//! The action indicator: a red border around the whole monitor Motus is acting on, shown only
//! while an action runs.
//!
//! Four thin top-most popup windows, one per edge, owned by a dedicated thread with a message
//! loop. They never take focus or clicks (`WS_EX_NOACTIVATE`, layered + `WS_EX_TRANSPARENT`, so
//! hit-testing passes through to the window below) and are excluded from screen capture
//! (`WDA_EXCLUDEFROMCAPTURE`, Windows 10 2004 and later), so an agent's screenshot shows the
//! desktop as it is, not the border. Callers on any thread move it with [`Border::show`] and
//! [`Border::hide`], which only post a message.

use std::sync::{Arc, Mutex, mpsc};
use std::thread::JoinHandle;

use windows::Win32::Foundation::{COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, EndPaint, GRADIENT_FILL_RECT_H, GRADIENT_FILL_RECT_V, GRADIENT_RECT,
    GetMonitorInfoW, GradientFill, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint,
    MonitorFromWindow, PAINTSTRUCT, TRIVERTEX,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetClientRect,
    GetForegroundWindow, GetMessageW, HWND_TOPMOST, LWA_ALPHA, MSG, PostThreadMessageW,
    RegisterClassExW, SW_HIDE, SWP_NOACTIVATE, SWP_SHOWWINDOW, SetLayeredWindowAttributes,
    SetWindowDisplayAffinity, SetWindowPos, ShowWindow, TranslateMessage, WDA_EXCLUDEFROMCAPTURE,
    WM_APP, WM_ERASEBKGND, WM_PAINT, WM_QUIT, WNDCLASSEXW, WS_EX_LAYERED, WS_EX_NOACTIVATE,
    WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};
use windows::core::w;

use crate::{Error, Rect};

/// Thread message that tells the border thread to apply the current target.
const WM_BORDER_UPDATE: u32 = WM_APP + 1;

/// The four edge strips of `area`, each `thickness` pixels wide: top, bottom, left, right.
/// The side strips run between the top and bottom ones, so corners are not drawn twice.
pub fn strips(area: Rect, thickness: i32) -> [Rect; 4] {
    let t = thickness.clamp(1, (area.width.min(area.height) / 2).max(1));
    let inner = (area.height - 2 * t).max(0);
    [
        Rect {
            x: area.x,
            y: area.y,
            width: area.width,
            height: t,
        },
        Rect {
            x: area.x,
            y: area.y + area.height - t,
            width: area.width,
            height: t,
        },
        Rect {
            x: area.x,
            y: area.y + t,
            width: t,
            height: inner,
        },
        Rect {
            x: area.x + area.width - t,
            y: area.y + t,
            width: t,
            height: inner,
        },
    ]
}

/// The monitor holding the pixel `(x, y)`, or the nearest one.
pub fn monitor_at(x: i32, y: i32) -> Option<Rect> {
    // SAFETY: MonitorFromPoint takes a value and a flag; with DEFAULTTONEAREST it never fails.
    let monitor = unsafe { MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONEAREST) };
    monitor_rect(monitor)
}

/// The monitor holding most of the foreground window (where typed keys go).
pub fn foreground_monitor() -> Option<Rect> {
    // SAFETY: no preconditions; a null window yields the nearest (primary) monitor.
    let monitor = unsafe { MonitorFromWindow(GetForegroundWindow(), MONITOR_DEFAULTTONEAREST) };
    monitor_rect(monitor)
}

fn monitor_rect(monitor: windows::Win32::Graphics::Gdi::HMONITOR) -> Option<Rect> {
    let mut info = MONITORINFO {
        cbSize: u32::try_from(std::mem::size_of::<MONITORINFO>()).ok()?,
        ..Default::default()
    };
    // SAFETY: `info` is a properly sized MONITORINFO that GetMonitorInfoW fills.
    if !unsafe { GetMonitorInfoW(monitor, &mut info) }.as_bool() {
        return None;
    }
    let r = info.rcMonitor;
    Some(Rect {
        x: r.left,
        y: r.top,
        width: r.right - r.left,
        height: r.bottom - r.top,
    })
}

/// The running border. Dropping it destroys the windows and ends their thread.
pub struct Border {
    thread_id: u32,
    thread: Option<JoinHandle<()>>,
    target: Arc<Mutex<Option<Rect>>>,
    excluded: bool,
    /// Whether the border is drawn now.
    up: Arc<std::sync::atomic::AtomicBool>,
    /// Counts the shows and the hides: a hide that waited acts only if nothing came after it.
    turn: Arc<std::sync::atomic::AtomicU64>,
    /// How long the border is up before the act it marks, when it was not up already.
    pub lead: std::time::Duration,
    /// How long the border stays after the act it marked.
    pub linger: std::time::Duration,
}

impl Border {
    /// Creates the (hidden) border windows on their own thread; `thickness` in physical pixels.
    pub fn start(thickness: i32) -> Result<Self, Error> {
        let target = Arc::new(Mutex::new(None));
        let shared = Arc::clone(&target);
        let (ready_tx, ready_rx) = mpsc::sync_channel::<Result<(u32, bool), Error>>(1);
        let thread = std::thread::Builder::new()
            .name("motus-border".into())
            .spawn(move || border_thread(thickness, &shared, &ready_tx))
            .map_err(|e| Error::new("spawn border thread", e.to_string()))?;
        match ready_rx.recv() {
            Ok(Ok((thread_id, excluded))) => Ok(Self {
                thread_id,
                thread: Some(thread),
                target,
                excluded,
                up: Arc::new(std::sync::atomic::AtomicBool::new(false)),
                turn: Arc::new(std::sync::atomic::AtomicU64::new(0)),
                lead: std::time::Duration::ZERO,
                linger: std::time::Duration::ZERO,
            }),
            Ok(Err(e)) => {
                let _ = thread.join();
                Err(e)
            }
            Err(_) => {
                let _ = thread.join();
                Err(Error::new(
                    "Border::start",
                    "border thread ended before reporting",
                ))
            }
        }
    }

    /// Draws the border around `area` (a monitor). True when it was not drawn before: the caller
    /// then waits [`Border::lead`] before it acts, so the border is seen first.
    pub fn show(&self, area: Rect) -> bool {
        use std::sync::atomic::Ordering;
        self.turn.fetch_add(1, Ordering::AcqRel);
        let fresh = !self.up.swap(true, Ordering::AcqRel);
        self.set(Some(area));
        fresh
    }

    /// Takes the border away [`Border::linger`] from now, unless it is shown or hidden again
    /// before: the acts of one run keep one border.
    pub fn hide_later(&self) {
        use std::sync::atomic::Ordering;
        if self.linger.is_zero() {
            return self.hide();
        }
        let mine = self.turn.fetch_add(1, Ordering::AcqRel) + 1;
        let (turn, up, target, thread_id, linger) = (
            Arc::clone(&self.turn),
            Arc::clone(&self.up),
            Arc::clone(&self.target),
            self.thread_id,
            self.linger,
        );
        let waited = std::thread::Builder::new()
            .name("motus-border-linger".into())
            .spawn(move || {
                std::thread::sleep(linger);
                if turn.load(Ordering::Acquire) == mine {
                    up.store(false, Ordering::Release);
                    post(&target, thread_id, None);
                }
            });
        if waited.is_err() {
            self.hide();
        }
    }

    /// Whether Windows keeps the border out of screen captures (false before Windows 10 2004).
    pub fn excluded_from_capture(&self) -> bool {
        self.excluded
    }

    pub fn hide(&self) {
        use std::sync::atomic::Ordering;
        self.turn.fetch_add(1, Ordering::AcqRel);
        self.up.store(false, Ordering::Release);
        self.set(None);
    }

    fn set(&self, area: Option<Rect>) {
        post(&self.target, self.thread_id, area);
    }
}

/// Tells the border's thread what to draw.
fn post(target: &Mutex<Option<Rect>>, thread_id: u32, area: Option<Rect>) {
    if let Ok(mut target) = target.lock() {
        *target = area;
    }
    // SAFETY: posting a thread message without pointers; a failure means the thread is
    // gone, and then there is no border to update.
    let _ = unsafe { PostThreadMessageW(thread_id, WM_BORDER_UPDATE, WPARAM(0), LPARAM(0)) };
}

impl Drop for Border {
    fn drop(&mut self) {
        // SAFETY: as in `set`.
        let _ = unsafe { PostThreadMessageW(self.thread_id, WM_QUIT, WPARAM(0), LPARAM(0)) };
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

unsafe extern "system" fn border_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_ERASEBKGND {
        return LRESULT(1);
    }
    if msg == WM_PAINT {
        let mut paint = PAINTSTRUCT::default();
        let dc = unsafe { BeginPaint(hwnd, &mut paint) };
        {
            let mut area = RECT::default();
            if unsafe { GetClientRect(hwnd, &mut area) }.is_ok() {
                let horizontal = area.right - area.left >= area.bottom - area.top;
                let vertices = [
                    TRIVERTEX {
                        x: area.left,
                        y: area.top,
                        Red: 0x2200,
                        Green: 0x6A00,
                        Blue: 0xFF00,
                        Alpha: 0xFF00,
                    },
                    TRIVERTEX {
                        x: area.right,
                        y: area.bottom,
                        Red: 0xA800,
                        Green: 0xD800,
                        Blue: 0xFF00,
                        Alpha: 0xFF00,
                    },
                ];
                let mesh = GRADIENT_RECT {
                    UpperLeft: 0,
                    LowerRight: 1,
                };
                let mode = if horizontal {
                    GRADIENT_FILL_RECT_H
                } else {
                    GRADIENT_FILL_RECT_V
                };
                // SAFETY: the vertices and mesh remain alive for the synchronous GDI call.
                let _ = unsafe {
                    GradientFill(
                        dc,
                        &vertices,
                        &mesh as *const GRADIENT_RECT as *const _,
                        1,
                        mode,
                    )
                };
            }
        }
        // SAFETY: `paint` was initialised by BeginPaint for this window.
        let _ = unsafe { EndPaint(hwnd, &paint) };
        return LRESULT(0);
    }
    // SAFETY: default handling for a window of this thread, arguments passed through unchanged.
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

fn border_thread(
    thickness: i32,
    target: &Mutex<Option<Rect>>,
    ready: &mpsc::SyncSender<Result<(u32, bool), Error>>,
) {
    let windows = match create_windows() {
        Ok(w) => w,
        Err(e) => {
            let _ = ready.send(Err(e));
            return;
        }
    };
    // SAFETY: no preconditions.
    let _ = ready.send(Ok((unsafe { GetCurrentThreadId() }, windows.excluded)));
    let mut msg = MSG::default();
    // SAFETY: `msg` is a valid MSG; GetMessageW returns 0 on WM_QUIT and -1 on error.
    while unsafe { GetMessageW(&mut msg, None, 0, 0) }.0 > 0 {
        if msg.hwnd.is_invalid() && msg.message == WM_BORDER_UPDATE {
            let area = target.lock().ok().and_then(|t| *t);
            apply(&windows.hwnds, area, thickness);
            continue;
        }
        // SAFETY: `msg` was filled by GetMessageW.
        unsafe {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    for hwnd in windows.hwnds {
        // SAFETY: each window was created on this thread and is destroyed once.
        let _ = unsafe { DestroyWindow(hwnd) };
    }
}

struct Windows {
    hwnds: [HWND; 4],
    excluded: bool,
}

fn create_windows() -> Result<Windows, Error> {
    // SAFETY: this executable's module handle; no pointers kept.
    let module =
        unsafe { GetModuleHandleW(None) }.map_err(|e| Error::os("GetModuleHandleW", &e))?;
    let instance = HINSTANCE(module.0);
    let class = WNDCLASSEXW {
        cbSize: u32::try_from(std::mem::size_of::<WNDCLASSEXW>()).unwrap_or(0),
        lpfnWndProc: Some(border_proc),
        hInstance: instance,
        lpszClassName: w!("MotusActionBorder"),
        ..Default::default()
    };
    // SAFETY: `class` is fully initialised; the class name is a static wide string. A second
    // registration in the same process fails harmlessly and the existing class is used.
    unsafe { RegisterClassExW(&class) };
    let mut hwnds = [HWND::default(); 4];
    let mut excluded = true;
    for slot in &mut hwnds {
        // SAFETY: a top-level popup of the class registered above; no parent, menu or param.
        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_LAYERED
                    | WS_EX_TRANSPARENT
                    | WS_EX_TOOLWINDOW
                    | WS_EX_NOACTIVATE
                    | WS_EX_TOPMOST,
                w!("MotusActionBorder"),
                w!(""),
                WS_POPUP,
                0,
                0,
                1,
                1,
                None,
                None,
                Some(instance),
                None,
            )
        }
        .map_err(|e| Error::os("CreateWindowExW(border)", &e))?;
        // SAFETY: `hwnd` is the window just created on this thread.
        unsafe { SetLayeredWindowAttributes(hwnd, COLORREF(0), 255, LWA_ALPHA) }
            .map_err(|e| Error::os("SetLayeredWindowAttributes(border)", &e))?;
        // Kept out of screenshots; on Windows before 10 2004 this fails and the border would
        // appear in captures, which `Border::excluded_from_capture` reports.
        // SAFETY: as above.
        excluded &= unsafe { SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE) }.is_ok();
        *slot = hwnd;
    }
    Ok(Windows { hwnds, excluded })
}

fn apply(hwnds: &[HWND; 4], area: Option<Rect>, thickness: i32) {
    match area {
        Some(area) => {
            for (hwnd, r) in hwnds.iter().zip(strips(area, thickness)) {
                // SAFETY: a window of this thread; shown above everything without activation.
                let _ = unsafe {
                    SetWindowPos(
                        *hwnd,
                        Some(HWND_TOPMOST),
                        r.x,
                        r.y,
                        r.width,
                        r.height,
                        SWP_NOACTIVATE | SWP_SHOWWINDOW,
                    )
                };
            }
        }
        None => {
            for hwnd in hwnds {
                // SAFETY: a window of this thread.
                let _ = unsafe { ShowWindow(*hwnd, SW_HIDE) };
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_frame_the_monitor_without_overlap() {
        let m = Rect {
            x: -177,
            y: 0,
            width: 1920,
            height: 1080,
        };
        let [top, bottom, left, right] = strips(m, 3);
        assert_eq!(
            top,
            Rect {
                x: -177,
                y: 0,
                width: 1920,
                height: 3
            }
        );
        assert_eq!(
            bottom,
            Rect {
                x: -177,
                y: 1077,
                width: 1920,
                height: 3
            }
        );
        assert_eq!(
            left,
            Rect {
                x: -177,
                y: 3,
                width: 3,
                height: 1074
            }
        );
        assert_eq!(
            right,
            Rect {
                x: 1740,
                y: 3,
                width: 3,
                height: 1074
            }
        );
        // Every edge pixel is covered exactly once.
        let covered = |px: i32, py: i32| strips(m, 3).iter().filter(|r| r.contains(px, py)).count();
        for (px, py) in [
            (-177, 0),
            (1742, 1079),
            (-177, 540),
            (1742, 540),
            (800, 1078),
        ] {
            assert_eq!(covered(px, py), 1, "({px},{py})");
        }
        assert_eq!(covered(800, 540), 0, "the middle stays clear");
    }

    #[test]
    fn a_thickness_larger_than_the_area_is_clamped() {
        let tiny = Rect {
            x: 0,
            y: 0,
            width: 10,
            height: 6,
        };
        let [top, bottom, left, _] = strips(tiny, 50);
        assert_eq!((top.height, bottom.y, left.height), (3, 3, 0));
    }
}
