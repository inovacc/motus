//! The action indicator: a soft glow on the edge of the whole monitor Motus is acting on, shown
//! only while an action runs. One colour, strongest at the edge of the screen and fading inwards
//! to nothing (BACKLOG M-38, the operator's "no es degradé, es como una difuminación").
//!
//! Four top-most popup windows, one per edge, owned by a dedicated thread with a message loop,
//! each painted with its own alpha for every pixel (`UpdateLayeredWindow`). They never take focus
//! or clicks (`WS_EX_NOACTIVATE`, layered + `WS_EX_TRANSPARENT`, so
//! hit-testing passes through to the window below) and are excluded from screen capture
//! (`WDA_EXCLUDEFROMCAPTURE`, Windows 10 2004 and later), so an agent's screenshot shows the
//! desktop as it is, not the border. Callers on any thread move it with [`Border::show`] and
//! [`Border::hide`], which only post a message.

use std::sync::{Arc, Mutex, mpsc};
use std::thread::JoinHandle;

use windows::Win32::Foundation::{COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, POINT, SIZE, WPARAM};
use windows::Win32::Graphics::Gdi::{
    AC_SRC_ALPHA, AC_SRC_OVER, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION,
    CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS, DeleteDC, DeleteObject, GetMonitorInfoW,
    HGDIOBJ, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint, MonitorFromWindow,
    SelectObject,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetForegroundWindow,
    GetMessageW, HWND_TOPMOST, KillTimer, MSG, PostThreadMessageW, RegisterClassExW, SW_HIDE,
    SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_SHOWWINDOW, SetTimer, SetWindowDisplayAffinity,
    SetWindowPos, ShowWindow, TranslateMessage, ULW_ALPHA, UpdateLayeredWindow,
    WDA_EXCLUDEFROMCAPTURE, WM_APP, WM_QUIT, WM_TIMER, WNDCLASSEXW, WS_EX_LAYERED,
    WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};
use windows::core::w;

use crate::{Error, Rect};

/// A glow colour: red, green, blue.
pub type Rgb = [u8; 3];
/// The colour of an act the caller asked for itself (BACKLOG M-43): blue, `#0072B2`.
pub const TOOLS_GLOW: Rgb = [0x00, 0x72, 0xB2];
/// The colour while the person touches the mouse or the keyboard (BACKLOG M-92): grey, `#808080`.
pub const PERSON_GLOW: Rgb = [0x80, 0x80, 0x80];
/// How often a border that is up asks whether the person touched something.
const PERSON_EVERY_MS: u32 = 100;

/// What is drawn: the border as it was shown, in grey when the person used the computer after that.
fn seen(target: Option<(Rect, Rgb)>, shown_at: u64, epoch: u64) -> Option<(Rect, Rgb)> {
    target.map(|(area, colour)| {
        (
            area,
            if epoch == shown_at {
                colour
            } else {
                PERSON_GLOW
            },
        )
    })
}
/// The glow's opacity at the very edge of the screen, of 255; it falls to 0 at its inner edge.
const PEAK: u32 = 200;

/// The glow's opacity at `distance` pixels in from the nearest edge of the screen, for a glow
/// `width` pixels wide: `PEAK` at the edge, falling with the square of the distance, so the
/// colour thins out quickly and fades to nothing at `width` (a blur, not a band).
pub fn glow_alpha(distance: i32, width: i32) -> u8 {
    if width <= 0 || distance < 0 || distance >= width {
        return 0;
    }
    let (left, width) = (
        u32::try_from(width - distance).unwrap_or(0),
        width.unsigned_abs(),
    );
    u8::try_from(PEAK * left * left / (width * width)).unwrap_or(u8::MAX)
}

/// The pixels of one strip of the glow around `area` (a monitor), top row first, each a
/// premultiplied `0xAARRGGBB` as a 32-bit top-down DIB holds it. A pixel's distance is to the
/// nearest edge of the monitor, so where two strips meet the corner is one glow, not two.
pub fn glow_pixels(area: Rect, strip: Rect, width: i32, colour: Rgb) -> Vec<u32> {
    let [cr, cg, cb] = colour.map(u32::from);
    let (right, bottom) = (area.x + area.width - 1, area.y + area.height - 1);
    let mut pixels = Vec::with_capacity(
        usize::try_from(strip.width.max(0)).unwrap_or(0)
            * usize::try_from(strip.height.max(0)).unwrap_or(0),
    );
    for y in strip.y..strip.y + strip.height {
        for x in strip.x..strip.x + strip.width {
            let distance = (x - area.x).min(right - x).min(y - area.y).min(bottom - y);
            let a = u32::from(glow_alpha(distance, width));
            let (r, g, b) = (cr * a / 255, cg * a / 255, cb * a / 255);
            pixels.push(a << 24 | r << 16 | g << 8 | b);
        }
    }
    pixels
}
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
    target: Arc<Mutex<Option<(Rect, Rgb)>>>,
    excluded: bool,
    /// The glow's width in physical pixels, read by the border's thread at each draw.
    thickness: Arc<std::sync::atomic::AtomicI32>,
    /// Set by [`Border::retire`]: a border turned off is never drawn again, even by an act that
    /// took its handle before.
    retired: std::sync::atomic::AtomicBool,
    /// Whether the border is drawn now.
    up: Arc<std::sync::atomic::AtomicBool>,
    /// The person's input count ([`crate::activity`]) when the border was last shown.
    shown_at: Arc<std::sync::atomic::AtomicU64>,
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
        let thickness = Arc::new(std::sync::atomic::AtomicI32::new(thickness));
        let width = Arc::clone(&thickness);
        let shown_at = Arc::new(std::sync::atomic::AtomicU64::new(0));
        let since = Arc::clone(&shown_at);
        let (ready_tx, ready_rx) = mpsc::sync_channel::<Result<(u32, bool), Error>>(1);
        let thread = std::thread::Builder::new()
            .name("motus-border".into())
            .spawn(move || border_thread(&width, &shared, &since, &ready_tx))
            .map_err(|e| Error::new("spawn border thread", e.to_string()))?;
        match ready_rx.recv() {
            Ok(Ok((thread_id, excluded))) => Ok(Self {
                thread_id,
                thread: Some(thread),
                target,
                excluded,
                thickness,
                retired: std::sync::atomic::AtomicBool::new(false),
                up: Arc::new(std::sync::atomic::AtomicBool::new(false)),
                shown_at,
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

    /// Draws the border around `area` (a monitor) in `colour`. True when it was not drawn before: the caller
    /// then waits [`Border::lead`] before it acts, so the border is seen first.
    pub fn show(&self, area: Rect, colour: Rgb) -> bool {
        use std::sync::atomic::Ordering;
        // Checked and set under the target's lock, which `retire` holds while it marks the
        // border: a show either lands before the retirement (and is cleared by it) or sees it.
        let mut target = self
            .target
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if self.retired.load(Ordering::Acquire) {
            return false;
        }
        self.turn.fetch_add(1, Ordering::AcqRel);
        let fresh = !self.up.swap(true, Ordering::AcqRel);
        self.shown_at
            .store(crate::activity::epoch_now(), Ordering::Release);
        *target = Some((area, colour));
        drop(target);
        wake(self.thread_id);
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

    /// Changes the glow's width, in physical pixels; the next draw uses it.
    pub fn set_thickness(&self, thickness: i32) {
        self.thickness
            .store(thickness, std::sync::atomic::Ordering::Release);
        // The thread draws again with the target it holds now, so a new width is seen during a
        // long act too; the target itself is left as it is, so a hide is never undone.
        wake(self.thread_id);
    }

    /// Takes the border away for good: hidden now, and [`Border::show`] draws nothing after it.
    pub fn retire(&self) {
        use std::sync::atomic::Ordering;
        let mut target = self
            .target
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        self.retired.store(true, Ordering::Release);
        self.turn.fetch_add(1, Ordering::AcqRel);
        self.up.store(false, Ordering::Release);
        *target = None;
        drop(target);
        wake(self.thread_id);
    }

    /// The glow's width now, in physical pixels.
    pub fn thickness(&self) -> i32 {
        self.thickness.load(std::sync::atomic::Ordering::Acquire)
    }

    fn set(&self, area: Option<(Rect, Rgb)>) {
        post(&self.target, self.thread_id, area);
    }
}

/// Tells the border's thread what to draw.
fn post(target: &Mutex<Option<(Rect, Rgb)>>, thread_id: u32, area: Option<(Rect, Rgb)>) {
    if let Ok(mut target) = target.lock() {
        *target = area;
    }
    wake(thread_id);
}

/// Tells the border's thread to draw what its target holds now.
fn wake(thread_id: u32) {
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
    // SAFETY: default handling for a window of this thread, arguments passed through unchanged.
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

fn border_thread(
    thickness: &std::sync::atomic::AtomicI32,
    target: &Mutex<Option<(Rect, Rgb)>>,
    shown_at: &std::sync::atomic::AtomicU64,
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
    let mut drawn: Option<(Rect, Rgb)> = None;
    // Runs only while the border is up.
    let mut timer = 0usize;
    // SAFETY: `msg` is a valid MSG; GetMessageW returns 0 on WM_QUIT and -1 on error.
    while unsafe { GetMessageW(&mut msg, None, 0, 0) }.0 > 0 {
        let asked = msg.message == WM_BORDER_UPDATE;
        if msg.hwnd.is_invalid() && (asked || msg.message == WM_TIMER) {
            // The target stays locked while it is drawn: `retire` and `show` wait for the draw, so
            // a target cleared by `retire` is never painted after it returns. Drawing touches only
            // this thread's own windows and takes no other lock.
            let held = target
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let now = seen(
                *held,
                shown_at.load(std::sync::atomic::Ordering::Acquire),
                crate::activity::epoch_now(),
            );
            // A look of the timer draws only a change of colour.
            if asked || now != drawn {
                apply(
                    &windows.hwnds,
                    now,
                    thickness.load(std::sync::atomic::Ordering::Acquire),
                );
                drawn = now;
            }
            drop(held);
            if now.is_some() && timer == 0 {
                // SAFETY: no window and no callback: WM_TIMER comes to this thread's own queue.
                timer = unsafe { SetTimer(None, 0, PERSON_EVERY_MS, None) };
            } else if now.is_none() && timer != 0 {
                // SAFETY: the timer of this thread, made above.
                let _ = unsafe { KillTimer(None, timer) };
                timer = 0;
            }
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
    let mut hwnds = [HWND::default(); 4];
    let mut excluded = true;
    for slot in &mut hwnds {
        let (hwnd, kept_out) = create_window()?;
        excluded &= kept_out;
        *slot = hwnd;
    }
    Ok(Windows { hwnds, excluded })
}

/// A hidden layered window of this thread that lets clicks through, and whether Windows keeps it out
/// of screen captures.
pub(crate) fn create_window() -> Result<(HWND, bool), Error> {
    // SAFETY: this executable's module handle; no pointers kept.
    let module =
        unsafe { GetModuleHandleW(None) }.map_err(|e| Error::os("GetModuleHandleW", &e))?;
    let instance = HINSTANCE(module.0);
    // No background brush: every pixel comes from `paint`, with its own alpha.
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
    // SAFETY: a top-level popup of the class registered above; no parent, menu or param.
    let hwnd = unsafe {
        CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST,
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
    // No SetLayeredWindowAttributes: a window given one cannot be painted with
    // UpdateLayeredWindow, which `paint` uses for an alpha per pixel.
    // Kept out of screenshots; on Windows before 10 2004 this fails and the border would
    // appear in captures, which `Border::excluded_from_capture` reports.
    // SAFETY: as above.
    let kept_out = unsafe { SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE) }.is_ok();
    Ok((hwnd, kept_out))
}

fn apply(hwnds: &[HWND; 4], area: Option<(Rect, Rgb)>, thickness: i32) {
    match area {
        Some((area, colour)) => {
            for (hwnd, r) in hwnds.iter().zip(strips(area, thickness)) {
                if paint(*hwnd, area, r, thickness, colour).is_err() {
                    continue;
                }
                raise(*hwnd);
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

/// Shows a window of this thread above everything, without activation.
pub(crate) fn raise(hwnd: HWND) {
    // SAFETY: a window of this thread, already placed; only its order and visibility change.
    let _ = unsafe {
        SetWindowPos(
            hwnd,
            Some(HWND_TOPMOST),
            0,
            0,
            0,
            0,
            SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW,
        )
    };
}

/// Places `hwnd` over `strip` and gives it the glow's pixels, each with its own alpha.
fn paint(hwnd: HWND, area: Rect, strip: Rect, width: i32, colour: Rgb) -> Result<(), Error> {
    if strip.width <= 0 || strip.height <= 0 {
        return Err(Error::new("paint(border)", "empty strip"));
    }
    lay(hwnd, strip, &glow_pixels(area, strip, width, colour))
}

/// Places the layered window `hwnd`, of this thread, over `strip` with these pixels: one
/// `0xAARRGGBB` each, premultiplied, rows top to bottom.
pub(crate) fn lay(hwnd: HWND, strip: Rect, pixels: &[u32]) -> Result<(), Error> {
    let side = |length: i32| usize::try_from(length).ok().filter(|l| *l > 0);
    let count = side(strip.width)
        .zip(side(strip.height))
        .and_then(|(w, h)| w.checked_mul(h));
    if count != Some(pixels.len()) {
        return Err(Error::new("lay", "the pixels do not fill the rectangle"));
    }
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: u32::try_from(std::mem::size_of::<BITMAPINFOHEADER>()).unwrap_or(0),
            biWidth: strip.width,
            // Negative: top-down, the first row is the top one, as `glow_pixels` writes them.
            biHeight: -strip.height,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    // SAFETY: a memory DC compatible with the screen, deleted below.
    let dc = unsafe { CreateCompatibleDC(None) };
    if dc.is_invalid() {
        return Err(Error::new(
            "CreateCompatibleDC(border)",
            "no device context",
        ));
    }
    let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
    // SAFETY: `info` describes a 32-bit top-down bitmap; Windows allocates its pixels and
    // writes their address to `bits`, owned by the bitmap until it is deleted below.
    let bitmap =
        match unsafe { CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut bits, None, 0) } {
            Ok(bitmap) if !bits.is_null() => bitmap,
            Ok(bitmap) => {
                // SAFETY: the bitmap and DC were created above and are released once.
                unsafe {
                    let _ = DeleteObject(bitmap.into());
                    let _ = DeleteDC(dc);
                }
                return Err(Error::new("CreateDIBSection(border)", "no pixels"));
            }
            Err(e) => {
                // SAFETY: the DC was created above and is released once.
                let _ = unsafe { DeleteDC(dc) };
                return Err(Error::os("CreateDIBSection(border)", &e));
            }
        };
    // SAFETY: the bitmap holds exactly width × height 32-bit pixels (its header above), the
    // count `pixels` was checked to hold; `bits` is aligned for u32 (a DIB section is page
    // aligned) and nothing else writes to it while this runs.
    unsafe { std::ptr::copy_nonoverlapping(pixels.as_ptr(), bits.cast::<u32>(), pixels.len()) };
    // SAFETY: selects the bitmap into the DC; the earlier object is put back below.
    let earlier = unsafe { SelectObject(dc, HGDIOBJ(bitmap.0)) };
    let blend = BLENDFUNCTION {
        BlendOp: u8::try_from(AC_SRC_OVER).unwrap_or(0),
        BlendFlags: 0,
        SourceConstantAlpha: 255,
        AlphaFormat: u8::try_from(AC_SRC_ALPHA).unwrap_or(1),
    };
    let (at, size, from) = (
        POINT {
            x: strip.x,
            y: strip.y,
        },
        SIZE {
            cx: strip.width,
            cy: strip.height,
        },
        POINT { x: 0, y: 0 },
    );
    // SAFETY: a layered window of this thread with no SetLayeredWindowAttributes; every pointer
    // is to a local that outlives the call.
    let painted = unsafe {
        UpdateLayeredWindow(
            hwnd,
            None,
            Some(&at),
            Some(&size),
            Some(dc),
            Some(&from),
            COLORREF(0),
            Some(&blend),
            ULW_ALPHA,
        )
    };
    // SAFETY: puts the DC's earlier object back, then releases the bitmap and the DC once.
    unsafe {
        SelectObject(dc, earlier);
        let _ = DeleteObject(HGDIOBJ(bitmap.0));
        let _ = DeleteDC(dc);
    }
    painted.map_err(|e| Error::os("UpdateLayeredWindow(border)", &e))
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

    /// BACKLOG M-92: grey from the person's input until the border is shown again.
    #[test]
    fn the_border_is_grey_after_the_person_touched_something() {
        let area = Rect {
            x: 0,
            y: 0,
            width: 10,
            height: 10,
        };
        let shown = Some((area, TOOLS_GLOW));
        assert_eq!(seen(shown, 7, 7), shown);
        assert_eq!(seen(shown, 7, 8), Some((area, PERSON_GLOW)));
        assert_eq!(seen(shown, 8, 8), shown, "shown again");
        assert_eq!(seen(None, 7, 8), None, "a border that is down stays down");
    }

    #[test]
    fn the_glow_is_strongest_at_the_edge_and_fades_to_nothing_at_its_width() {
        assert_eq!(glow_alpha(0, 40), 200, "the very edge");
        assert_eq!(
            glow_alpha(39, 40),
            0,
            "the last pixel: 200 × 1 / 1600 rounds down"
        );
        assert_eq!(glow_alpha(40, 40), 0, "one past the width");
        assert_eq!(glow_alpha(-1, 40), 0, "outside the screen");
        assert_eq!(glow_alpha(5, 0), 0, "no width, no glow");
        assert_eq!(glow_alpha(0, 1), 200);
        assert_eq!(glow_alpha(20, 40), 50, "half way in: a quarter of the edge");
        let fall: Vec<u8> = (0..40).map(|d| glow_alpha(d, 40)).collect();
        assert!(
            fall.windows(2).all(|w| w[0] >= w[1]),
            "never brighter further in: {fall:?}"
        );
    }

    #[test]
    fn the_glow_pixels_are_premultiplied_and_one_glow_at_the_corner() {
        let m = Rect {
            x: -100,
            y: 50,
            width: 200,
            height: 100,
        };
        let [top, _, left, _] = strips(m, 10);
        let pixels = glow_pixels(m, top, 10, [0x10, 0x80, 0xFF]);
        assert_eq!(pixels.len(), 200 * 10);
        let at = |pixels: &[u32], strip: Rect, x: i32, y: i32| {
            pixels[usize::try_from((y - strip.y) * strip.width + (x - strip.x)).unwrap()]
        };
        // The top-left corner pixel: the edge, full glow, colour scaled by its alpha.
        let corner = at(&pixels, top, -100, 50);
        assert_eq!(corner >> 24, 200);
        assert_eq!(corner & 0xFF, 0xFF * 200 / 255, "blue, premultiplied");
        assert_eq!(
            (corner >> 8) & 0xFF,
            0x80 * 200 / 255,
            "green, premultiplied"
        );
        assert_eq!(
            (corner >> 16) & 0xFF,
            0x10 * 200 / 255,
            "red, premultiplied"
        );
        // Inside the corner the nearest edge wins: 3 in from the left, 6 down from the top.
        assert_eq!(
            at(&pixels, top, -97, 56) >> 24,
            u32::from(glow_alpha(3, 10))
        );
        // The left strip starts below the top one and holds the same glow as it does there.
        let side = glow_pixels(m, left, 10, [0x10, 0x80, 0xFF]);
        assert_eq!(at(&side, left, -100, 60) >> 24, 200);
        assert_eq!(
            at(&side, left, -91, 100) >> 24,
            u32::from(glow_alpha(9, 10))
        );
    }

    /// Draws the glow on the monitor in front, two seconds in each of the three colours of the
    /// modes (tools, hybrid, agent), for a person to look at: it is kept out of captures, so no
    /// test can see it. `task test -- -p win32 glow_on_screen --ignored`.
    #[test]
    #[ignore = "draws on the real screen for a person to look at"]
    fn glow_on_screen() {
        let monitor = foreground_monitor().expect("a monitor");
        let border = Border::start(40).expect("the border starts");
        for colour in [TOOLS_GLOW, [0xE6, 0x9F, 0x00], [0xCC, 0x79, 0xA7]] {
            border.show(monitor, colour);
            std::thread::sleep(std::time::Duration::from_secs(2));
        }
        border.hide();
        std::thread::sleep(std::time::Duration::from_millis(300));
    }
}
