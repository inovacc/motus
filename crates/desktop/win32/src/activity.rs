//! Physical-input detection through low-level hooks (`WH_MOUSE_LL`, `WH_KEYBOARD_LL`).
//!
//! Windows marks every event that did not come from a hardware driver with `LLMHF_INJECTED` /
//! `LLKHF_INJECTED`. An event without the flag is counted as the person's: it advances the
//! [`ActivityMonitor::epoch`] and stamps [`ActivityMonitor::last_physical_ms`]. Motus's own
//! `SendInput` events carry the flag and are ignored, and so is input injected by any other
//! program. Limits (recorded in docs/KNOWN_LIMITATIONS.md): input arriving through Remote
//! Desktop or a VM console is delivered by a driver and counts as physical; a hook sees nothing
//! while the secure desktop (UAC, lock screen) is active.
//!
//! The hook callbacks have no user-data pointer, so their state is a set of process-wide
//! atomics; only one monitor may run at a time, which [`ActivityMonitor::start`] enforces.

use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering};
use std::sync::mpsc;
use std::thread::JoinHandle;

use windows::Win32::Foundation::{HINSTANCE, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, DispatchMessageW, GetMessageW, HC_ACTION, HHOOK, KBDLLHOOKSTRUCT,
    LLKHF_INJECTED, LLMHF_INJECTED, MSG, MSLLHOOKSTRUCT, PostThreadMessageW, SetWindowsHookExW,
    TranslateMessage, UnhookWindowsHookEx, WH_KEYBOARD_LL, WH_MOUSE_LL, WM_QUIT,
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

fn record(device: Device) {
    LAST_MS.store(tick_ms(), Ordering::Release);
    LAST_KIND.store(
        match device {
            Device::Mouse => 1,
            Device::Keyboard => 2,
        },
        Ordering::Release,
    );
    EPOCH.fetch_add(1, Ordering::AcqRel);
}

unsafe extern "system" fn mouse_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        // SAFETY: for WH_MOUSE_LL with HC_ACTION, lparam points to a valid MSLLHOOKSTRUCT for
        // the duration of this callback.
        let info = unsafe { &*(lparam.0 as *const MSLLHOOKSTRUCT) };
        if info.flags & LLMHF_INJECTED == 0 {
            record(Device::Mouse);
        }
    }
    // SAFETY: passing the event on unchanged, as every hook must.
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}

unsafe extern "system" fn keyboard_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        // SAFETY: for WH_KEYBOARD_LL with HC_ACTION, lparam points to a valid KBDLLHOOKSTRUCT.
        let info = unsafe { &*(lparam.0 as *const KBDLLHOOKSTRUCT) };
        if info.flags & LLKHF_INJECTED == KBDLLHOOKSTRUCT_FLAGS_NONE {
            record(Device::Keyboard);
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
