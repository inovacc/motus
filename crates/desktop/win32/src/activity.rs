//! Physical-input detection through low-level hooks (`WH_MOUSE_LL`, `WH_KEYBOARD_LL`).
//!
//! Windows marks every event that did not come from a hardware driver with `LLMHF_INJECTED` /
//! `LLKHF_INJECTED`. An event without the flag is counted as the person's: it advances the
//! [`ActivityMonitor::epoch`] and stamps [`ActivityMonitor::last_physical_ms`]. Motus's own
//! `SendInput` events carry the flag and are ignored, and so is input injected by any other
//! program. One exception ([`mouse_counts`]): a mouse move that leaves the pointer where the
//! previous mouse event left it is not counted, because idle devices send those with nobody
//! at the machine. Limits (recorded in docs/KNOWN_LIMITATIONS.md): input arriving through Remote
//! Desktop or a VM console is delivered by a driver and counts as physical; a hook sees nothing
//! while the secure desktop (UAC, lock screen) is active.
//!
//! The hook callbacks have no user-data pointer, so their state is a set of process-wide
//! atomics; only one monitor may run at a time, which [`ActivityMonitor::start`] enforces.

use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU8, AtomicU64, Ordering};
use std::sync::mpsc;
use std::thread::JoinHandle;

use windows::Win32::Foundation::{HINSTANCE, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, DispatchMessageW, GetClipCursor, GetMessageW, HC_ACTION, HHOOK,
    KBDLLHOOKSTRUCT, LLKHF_INJECTED, LLMHF_INJECTED, MSG, MSLLHOOKSTRUCT, PostThreadMessageW,
    SetWindowsHookExW, TranslateMessage, UnhookWindowsHookEx, WH_KEYBOARD_LL, WH_MOUSE_LL, WM_QUIT,
};

use crate::{Error, tick_ms};

static RUNNING: AtomicBool = AtomicBool::new(false);
static EPOCH: AtomicU64 = AtomicU64::new(0);
static LAST_MS: AtomicU64 = AtomicU64::new(0);
static LAST_KIND: AtomicU8 = AtomicU8::new(0);

/// Which device the latest physical event came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Device {
    Mouse,
    Keyboard,
}

/// The latest counted event: which message, and for a mouse event how far the pointer moved.
/// A keyboard event keeps its message only, never which key.
/// One word ([`pack`]), so a reader never sees the device of one event with the message or
/// the delta of another. 0 means none yet.
static LAST_EVENT: AtomicU64 = AtomicU64::new(0);
/// Where the latest mouse event of any origin put the pointer; written by the hook thread only.
static POINT_SEEN: AtomicBool = AtomicBool::new(false);
static POINT_X: AtomicI32 = AtomicI32::new(0);
static POINT_Y: AtomicI32 = AtomicI32::new(0);

const WM_MOUSEMOVE: u32 = 0x0200;

/// The event that last counted as the person's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Counted {
    pub device: Device,
    /// The window message of the event (`WM_MOUSEMOVE`, `WM_KEYDOWN`, ...).
    pub message: u32,
    /// How far the pointer moved, for a mouse event; zero for the keyboard.
    pub dx: i32,
    pub dy: i32,
    /// The tick ([`crate::tick_ms`]) it arrived at.
    pub at_ms: u64,
}

/// The name of a low-level mouse or keyboard message, for a report.
pub fn message_name(message: u32) -> &'static str {
    match message {
        0x0100 => "WM_KEYDOWN",
        0x0101 => "WM_KEYUP",
        0x0104 => "WM_SYSKEYDOWN",
        0x0105 => "WM_SYSKEYUP",
        WM_MOUSEMOVE => "WM_MOUSEMOVE",
        0x0201 => "WM_LBUTTONDOWN",
        0x0202 => "WM_LBUTTONUP",
        0x0204 => "WM_RBUTTONDOWN",
        0x0205 => "WM_RBUTTONUP",
        0x0207 => "WM_MBUTTONDOWN",
        0x0208 => "WM_MBUTTONUP",
        0x020A => "WM_MOUSEWHEEL",
        0x020B => "WM_XBUTTONDOWN",
        0x020C => "WM_XBUTTONUP",
        0x020E => "WM_MOUSEHWHEEL",
        _ => "other",
    }
}

/// Whether a mouse event is the person's, and if so how far the pointer moved: `None` when it
/// does not count. An injected event never counts. A move that leaves the pointer where the
/// previous mouse event (of any origin) left it does not count either: an idle or jittering
/// device, a digitizer or remote-control software sends those with nobody at the machine
/// (BUG-002). A button or the wheel always counts; so does a move when no earlier point is
/// known, and a move with no displacement while the pointer is `pinned`: held by an edge of
/// the area it may move in, where a person pushing the mouse further changes no coordinate.
pub fn mouse_counts(
    message: u32,
    injected: bool,
    point: (i32, i32),
    previous: Option<(i32, i32)>,
    pinned: bool,
) -> Option<(i32, i32)> {
    if injected {
        return None;
    }
    let delta = previous.map_or((0, 0), |p| {
        (point.0.wrapping_sub(p.0), point.1.wrapping_sub(p.1))
    });
    if message == WM_MOUSEMOVE && previous.is_some() && delta == (0, 0) && !pinned {
        return None;
    }
    Some(delta)
}

/// Whether `point` lies on an edge of the area the pointer may move in (`left`, `top`
/// inclusive; `right`, `bottom` exclusive), or outside it.
pub fn on_edge(point: (i32, i32), left: i32, top: i32, right: i32, bottom: i32) -> bool {
    point.0 <= left || point.1 <= top || point.0 >= right - 1 || point.1 >= bottom - 1
}

/// Whether the pointer at `point` may be held by an edge: of its clip area (the virtual
/// desktop, or the rectangle an application confined it to) or of the monitor it is on. The
/// monitor is asked too because monitors of different sizes leave edges inside the clip
/// rectangle; an edge shared with another monitor holds nothing, and counting there is the
/// safe error. When Windows will not say, yes: the person comes first.
fn pinned(point: (i32, i32)) -> bool {
    let mut clip = RECT::default();
    // SAFETY: `clip` is a valid RECT for the call to fill.
    if unsafe { GetClipCursor(&mut clip) }.is_err() {
        return true;
    }
    if on_edge(point, clip.left, clip.top, clip.right, clip.bottom) {
        return true;
    }
    match crate::border::monitor_at(point.0, point.1) {
        Some(m) => on_edge(point, m.x, m.y, m.x + m.width, m.y + m.height),
        None => true,
    }
}

/// Packs a counted event into one non-zero word: device, message and pointer delta (each
/// component kept within an `i16`).
fn pack(device: Device, message: u32, delta: (i32, i32)) -> u64 {
    let kind: u64 = match device {
        Device::Mouse => 1,
        Device::Keyboard => 2,
    };
    let short = |v: i32| u64::from(v.clamp(i32::from(i16::MIN), i32::from(i16::MAX)) as i16 as u16);
    kind | (u64::from(message & 0xFFFF) << 2) | (short(delta.0) << 18) | (short(delta.1) << 34)
}

/// The inverse of [`pack`]; `None` for 0 (no event yet).
fn unpack(word: u64) -> Option<(Device, u32, (i32, i32))> {
    let device = match word & 0b11 {
        1 => Device::Mouse,
        2 => Device::Keyboard,
        _ => return None,
    };
    let short = |shift: u32| i32::from(((word >> shift) & 0xFFFF) as u16 as i16);
    Some((
        device,
        ((word >> 2) & 0xFFFF) as u32,
        (short(18), short(34)),
    ))
}

fn record(device: Device, message: u32, delta: (i32, i32)) {
    LAST_MS.store(tick_ms(), Ordering::Release);
    LAST_KIND.store(
        match device {
            Device::Mouse => 1,
            Device::Keyboard => 2,
        },
        Ordering::Release,
    );
    LAST_EVENT.store(pack(device, message, delta), Ordering::Release);
    EPOCH.fetch_add(1, Ordering::AcqRel);
}

unsafe extern "system" fn mouse_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        // SAFETY: for WH_MOUSE_LL with HC_ACTION, lparam points to a valid MSLLHOOKSTRUCT for
        // the duration of this callback.
        let info = unsafe { &*(lparam.0 as *const MSLLHOOKSTRUCT) };
        let message = u32::try_from(wparam.0).unwrap_or(0);
        let point = (info.pt.x, info.pt.y);
        let previous = POINT_SEEN.load(Ordering::Acquire).then(|| {
            (
                POINT_X.load(Ordering::Acquire),
                POINT_Y.load(Ordering::Acquire),
            )
        });
        let injected = info.flags & LLMHF_INJECTED != 0;
        // Asked only for the one case it decides: a move that changed no coordinate.
        let held = !injected && message == WM_MOUSEMOVE && previous == Some(point) && pinned(point);
        if let Some(delta) = mouse_counts(message, injected, point, previous, held) {
            record(Device::Mouse, message, delta);
        }
        POINT_X.store(point.0, Ordering::Release);
        POINT_Y.store(point.1, Ordering::Release);
        POINT_SEEN.store(true, Ordering::Release);
    }
    // SAFETY: passing the event on unchanged, as every hook must.
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}

unsafe extern "system" fn keyboard_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        // SAFETY: for WH_KEYBOARD_LL with HC_ACTION, lparam points to a valid KBDLLHOOKSTRUCT.
        let info = unsafe { &*(lparam.0 as *const KBDLLHOOKSTRUCT) };
        // Every key, the person's and the put-in ones, is offered to the keys on screen
        // (BACKLOG M-62); the offer never waits.
        let message = u32::try_from(wparam.0).unwrap_or(0);
        crate::keycast::offer(crate::keycast::Key {
            vk: info.vkCode,
            scan: info.scanCode,
            extended: info.flags.0 & 1 != 0,
            down: message == 0x0100 || message == 0x0104,
            at_ms: info.time,
            // Motus only for an input Motus marked; another program's is shown as unmarked keys.
            who: if info.flags & LLKHF_INJECTED != KBDLLHOOKSTRUCT_FLAGS_NONE
                && info.dwExtraInfo == crate::input::MOTUS_INPUT
            {
                crate::keycast::Who::Motus
            } else {
                crate::keycast::Who::Person
            },
        });
        if info.flags & LLKHF_INJECTED == KBDLLHOOKSTRUCT_FLAGS_NONE {
            record(
                Device::Keyboard,
                u32::try_from(wparam.0).unwrap_or(0),
                (0, 0),
            );
        }
    }
    // SAFETY: as in mouse_proc.
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}

const KBDLLHOOKSTRUCT_FLAGS_NONE: windows::Win32::UI::WindowsAndMessaging::KBDLLHOOKSTRUCT_FLAGS =
    windows::Win32::UI::WindowsAndMessaging::KBDLLHOOKSTRUCT_FLAGS(0);

/// The running hooks. Dropping it unhooks them and ends their thread.
pub struct ActivityMonitor {
    thread_id: u32,
    thread: Option<JoinHandle<()>>,
}

impl ActivityMonitor {
    /// Installs both hooks on a dedicated thread and waits until they are in place.
    pub fn start() -> Result<Self, Error> {
        if RUNNING.swap(true, Ordering::AcqRel) {
            return Err(Error::new(
                "ActivityMonitor::start",
                "a monitor is already running in this process",
            ));
        }
        // A point kept from an earlier monitor in this process says nothing about now: the
        // first move of this one counts.
        POINT_SEEN.store(false, Ordering::Release);
        // Nor does its last counted event: none was seen since this monitor started.
        LAST_EVENT.store(0, Ordering::Release);
        LAST_KIND.store(0, Ordering::Release);
        LAST_MS.store(0, Ordering::Release);
        let (ready_tx, ready_rx) = mpsc::sync_channel::<Result<u32, Error>>(1);
        let thread = std::thread::Builder::new()
            .name("motus-activity".into())
            .spawn(move || hook_thread(&ready_tx))
            .map_err(|e| {
                RUNNING.store(false, Ordering::Release);
                Error::new("spawn activity thread", e.to_string())
            })?;
        match ready_rx.recv() {
            Ok(Ok(thread_id)) => Ok(Self {
                thread_id,
                thread: Some(thread),
            }),
            Ok(Err(e)) => {
                let _ = thread.join();
                RUNNING.store(false, Ordering::Release);
                Err(e)
            }
            Err(_) => {
                let _ = thread.join();
                RUNNING.store(false, Ordering::Release);
                Err(Error::new(
                    "ActivityMonitor::start",
                    "hook thread ended before reporting",
                ))
            }
        }
    }

    /// A counter that advances on every physical event. An action records it when it starts
    /// and stops as soon as it changes.
    pub fn epoch(&self) -> u64 {
        EPOCH.load(Ordering::Acquire)
    }

    /// The tick ([`crate::tick_ms`]) of the latest physical event, `None` if none was seen
    /// since the monitor started.
    pub fn last_physical_ms(&self) -> Option<u64> {
        match LAST_MS.load(Ordering::Acquire) {
            0 => None,
            ms => Some(ms),
        }
    }

    /// The device of the latest physical event.
    pub fn last_device(&self) -> Option<Device> {
        match LAST_KIND.load(Ordering::Acquire) {
            1 => Some(Device::Mouse),
            2 => Some(Device::Keyboard),
            _ => None,
        }
    }

    /// The event that last counted as the person's, so a pause nobody caused can be traced
    /// to its message and device. `None` if none was seen since the monitor started.
    pub fn last_event(&self) -> Option<Counted> {
        let (device, message, (dx, dy)) = unpack(LAST_EVENT.load(Ordering::Acquire))?;
        Some(Counted {
            device,
            message,
            dx,
            dy,
            // Read apart from the word above: under a burst of events it may be the time of
            // the next one, a few milliseconds later.
            at_ms: self.last_physical_ms()?,
        })
    }
}

impl Drop for ActivityMonitor {
    fn drop(&mut self) {
        // SAFETY: posting WM_QUIT to the hook thread's own queue; a failure means the thread
        // is already gone, which the join below observes.
        let _ = unsafe { PostThreadMessageW(self.thread_id, WM_QUIT, WPARAM(0), LPARAM(0)) };
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
        RUNNING.store(false, Ordering::Release);
    }
}

fn hook_thread(ready: &mpsc::SyncSender<Result<u32, Error>>) {
    // SAFETY: GetModuleHandleW(None) returns this executable's module handle; no pointers kept.
    let module = match unsafe { GetModuleHandleW(None) } {
        Ok(m) => HINSTANCE(m.0),
        Err(e) => {
            let _ = ready.send(Err(Error::os("GetModuleHandleW", &e)));
            return;
        }
    };
    // SAFETY: the callbacks are 'static functions with the HOOKPROC signature; the hooks are
    // removed below before this thread (which owns them) ends.
    let mouse = unsafe { SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_proc), Some(module), 0) };
    let mouse = match mouse {
        Ok(h) => h,
        Err(e) => {
            let _ = ready.send(Err(Error::os("SetWindowsHookExW(WH_MOUSE_LL)", &e)));
            return;
        }
    };
    // SAFETY: as above.
    let keyboard =
        unsafe { SetWindowsHookExW(WH_KEYBOARD_LL, Some(keyboard_proc), Some(module), 0) };
    let keyboard = match keyboard {
        Ok(h) => h,
        Err(e) => {
            unhook(mouse);
            let _ = ready.send(Err(Error::os("SetWindowsHookExW(WH_KEYBOARD_LL)", &e)));
            return;
        }
    };
    // SAFETY: no preconditions.
    let _ = ready.send(Ok(unsafe { GetCurrentThreadId() }));

    // Low-level hooks are called through this thread's message loop; it must keep pumping.
    let mut msg = MSG::default();
    // SAFETY: `msg` is a valid MSG; GetMessageW returns 0 on WM_QUIT and -1 on error.
    while unsafe { GetMessageW(&mut msg, None, 0, 0) }.0 > 0 {
        // SAFETY: `msg` was filled by GetMessageW.
        unsafe {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    unhook(keyboard);
    unhook(mouse);
}

fn unhook(hook: HHOOK) {
    // SAFETY: `hook` was returned by SetWindowsHookExW on this thread and is removed once.
    let _ = unsafe { UnhookWindowsHookEx(hook) };
}

#[cfg(test)]
mod tests {
    use super::*;

    const LBUTTONDOWN: u32 = 0x0201;
    const WHEEL: u32 = 0x020A;

    /// The test BUG-002 asks for: a non-injected move that does not move the pointer.
    #[test]
    fn a_move_with_no_displacement_does_not_count() {
        assert_eq!(
            mouse_counts(WM_MOUSEMOVE, false, (10, 20), Some((10, 20)), false),
            None
        );
    }

    /// A person pushing the mouse against an edge changes no coordinate and still counts.
    #[test]
    fn a_move_with_no_displacement_counts_when_an_edge_holds_the_pointer() {
        assert_eq!(
            mouse_counts(WM_MOUSEMOVE, false, (0, 20), Some((0, 20)), true),
            Some((0, 0))
        );
    }

    #[test]
    fn the_edges_of_the_area_and_beyond_hold_the_pointer() {
        // The area is x 0..=1919, y 0..=1079.
        assert!(!on_edge((10, 20), 0, 0, 1920, 1080));
        assert!(!on_edge((1918, 1078), 0, 0, 1920, 1080));
        assert!(on_edge((0, 20), 0, 0, 1920, 1080));
        assert!(on_edge((10, 0), 0, 0, 1920, 1080));
        assert!(on_edge((1919, 20), 0, 0, 1920, 1080));
        assert!(on_edge((10, 1079), 0, 0, 1920, 1080));
        assert!(on_edge((-5, 20), 0, 0, 1920, 1080));
        // A second monitor to the left: negative coordinates are inside.
        assert!(!on_edge((-100, 20), -1920, 0, 1920, 1080));
    }

    #[test]
    fn a_move_that_displaces_the_pointer_counts_with_its_delta() {
        assert_eq!(
            mouse_counts(WM_MOUSEMOVE, false, (13, 18), Some((10, 20)), false),
            Some((3, -2))
        );
        // No earlier point known: the person comes first.
        assert_eq!(
            mouse_counts(WM_MOUSEMOVE, false, (13, 18), None, false),
            Some((0, 0))
        );
    }

    #[test]
    fn a_button_or_the_wheel_counts_without_displacement() {
        assert_eq!(
            mouse_counts(LBUTTONDOWN, false, (10, 20), Some((10, 20)), false),
            Some((0, 0))
        );
        assert_eq!(
            mouse_counts(WHEEL, false, (10, 20), Some((10, 20)), false),
            Some((0, 0))
        );
    }

    #[test]
    fn an_injected_event_never_counts() {
        assert_eq!(
            mouse_counts(WM_MOUSEMOVE, true, (13, 18), Some((10, 20)), true),
            None
        );
        assert_eq!(
            mouse_counts(LBUTTONDOWN, true, (10, 20), Some((10, 20)), true),
            None
        );
    }

    #[test]
    fn a_counted_event_survives_its_word() {
        assert_eq!(unpack(0), None);
        for (device, message, delta) in [
            (Device::Mouse, WM_MOUSEMOVE, (3, -2)),
            (Device::Mouse, WHEEL, (0, 0)),
            (Device::Keyboard, 0x0100, (0, 0)),
            (Device::Mouse, WM_MOUSEMOVE, (-1920, 1080)),
        ] {
            assert_eq!(
                unpack(pack(device, message, delta)),
                Some((device, message, delta))
            );
        }
        // A delta beyond an i16 is kept at the limit, not wrapped.
        assert_eq!(
            unpack(pack(Device::Mouse, WM_MOUSEMOVE, (100_000, -100_000))),
            Some((Device::Mouse, WM_MOUSEMOVE, (32_767, -32_768)))
        );
    }

    #[test]
    fn messages_have_names() {
        assert_eq!(message_name(WM_MOUSEMOVE), "WM_MOUSEMOVE");
        assert_eq!(message_name(0x0100), "WM_KEYDOWN");
        assert_eq!(message_name(0x9999), "other");
    }
}
