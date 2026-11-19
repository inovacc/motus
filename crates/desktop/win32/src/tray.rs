//! The notification-area (tray) icon: shows that Motus is running and what it is doing, and
//! gives the person a menu to pause agents, keep the machine awake ("Mantener activo", a checked
//! item, off at every start) or quit.
//!
//! A hidden window on a dedicated thread owns the icon and its message loop. The icon is a
//! filled circle drawn at run time (no resource file): green when agents may act, red while an
//! action runs, grey while agents are held back (by the person's own input, the menu's pause,
//! or a locked session). Menu choices reach the caller through the callback given to
//! [`Tray::start`]; state changes reach the icon through [`Tray::set`], which only posts a
//! message. Explorer restarts are followed: the icon is added again on `TaskbarCreated`.

use std::cell::RefCell;
use std::sync::mpsc;
use std::thread::JoinHandle;

use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateBitmap, CreateDIBSection, DIB_RGB_COLORS,
    DeleteObject, HBITMAP, HGDIOBJ,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Shell::{
    NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY, NOTIFYICONDATAW,
    Shell_NotifyIconW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreateIconIndirect, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyIcon,
    DestroyMenu, DestroyWindow, DispatchMessageW, GetCursorPos, GetMessageW, GetSystemMetrics,
    HICON, ICONINFO, MF_CHECKED, MF_GRAYED, MF_SEPARATOR, MF_STRING, MSG, PostMessageW,
    PostThreadMessageW, RegisterClassExW, RegisterWindowMessageW, SM_CXSMICON, SetForegroundWindow,
    SetTimer, TPM_RETURNCMD, TPM_RIGHTBUTTON, TrackPopupMenu, TranslateMessage, WM_APP,
    WM_CONTEXTMENU, WM_LBUTTONUP, WM_NULL, WM_QUIT, WM_RBUTTONUP, WM_TIMER, WNDCLASSEXW,
    WS_EX_TOOLWINDOW, WS_POPUP,
};
use windows::core::{PCWSTR, w};

use crate::Error;
use crate::session::{input_desktop, keep_display_awake, keep_display_request, session_presence};

/// What the icon shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayState {
    /// Agents may act now.
    Available,
    /// An action is running.
    Acting,
    /// Agents are held back: the person is using the machine, the session is locked, or the
    /// person paused agents from the menu.
    Held,
}

/// What the person chose in the menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayEvent {
    /// Hold agents back until released (the emergency stop).
    Pause,
    /// Release the hold.
    Resume,
    /// "Mantener activo" was turned on (`true`) or off (`false`). The tray thread has already
    /// asked Windows to keep the display awake (or withdrawn the request).
    KeepAwake(bool),
    /// Stop Motus.
    Quit,
}

/// Thread message: apply the state in wparam (0, 1, 2) with the paused flag in lparam.
const WM_TRAY_SET: u32 = WM_APP + 10;
/// The icon's callback message.
const WM_TRAY_ICON: u32 = WM_APP + 11;
const ICON_ID: u32 = 1;
const CMD_PAUSE: usize = 1;
const CMD_RESUME: usize = 2;
const CMD_QUIT: usize = 3;
const CMD_KEEP_AWAKE: usize = 4;
/// The timer that re-reads the session and withdraws or restores the keep-awake request.
const TIMER_AWAKE: usize = 1;
/// How often that timer fires; a lock withdraws the request within this long.
const AWAKE_POLL_MS: u32 = 2000;

/// The running icon. Dropping it removes the icon and ends its thread.
pub struct Tray {
    thread_id: u32,
    thread: Option<JoinHandle<()>>,
}

type Callback = Box<dyn Fn(TrayEvent) + Send>;

impl Tray {
    /// Adds the icon (green, "available") and starts its thread. `on_event` runs on the icon's
    /// thread for each menu choice; it must return quickly.
    pub fn start(on_event: Callback) -> Result<Self, Error> {
        let (ready_tx, ready_rx) = mpsc::sync_channel::<Result<u32, Error>>(1);
        let thread = std::thread::Builder::new()
            .name("motus-tray".into())
            .spawn(move || tray_thread(on_event, &ready_tx))
            .map_err(|e| Error::new("spawn tray thread", e.to_string()))?;
        match ready_rx.recv() {
            Ok(Ok(thread_id)) => Ok(Self {
                thread_id,
                thread: Some(thread),
            }),
            Ok(Err(e)) => {
                let _ = thread.join();
                Err(e)
            }
            Err(_) => {
                let _ = thread.join();
                Err(Error::new(
                    "Tray::start",
                    "tray thread ended before reporting",
                ))
            }
        }
    }

    /// Shows `state`; `paused` decides whether the menu offers Pause or Resume.
    pub fn set(&self, state: TrayState, paused: bool) {
        let code = match state {
            TrayState::Available => 0,
            TrayState::Acting => 1,
            TrayState::Held => 2,
        };
        // SAFETY: a thread message carrying two integers; failure means the thread is gone.
        let _ = unsafe {
            PostThreadMessageW(
                self.thread_id,
                WM_TRAY_SET,
                WPARAM(code),
                LPARAM(isize::from(paused)),
            )
        };
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        // SAFETY: as in `set`.
        let _ = unsafe { PostThreadMessageW(self.thread_id, WM_QUIT, WPARAM(0), LPARAM(0)) };
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// The tray thread's state, reached from the window procedure (same thread only).
struct Ctx {
    on_event: Callback,
    state: TrayState,
    paused: bool,
    /// "Mantener activo" as the menu draws it; off at every start.
    keep_awake: bool,
    /// Whether Windows holds this thread's keep-awake request now. It differs from `keep_awake`
    /// while the session is locked or away: the choice stands, the request is withdrawn.
    awake_requested: bool,
    icons: [HICON; 3],
    taskbar_created: u32,
}

thread_local! {
    static CTX: RefCell<Option<Ctx>> = const { RefCell::new(None) };
}

fn tooltip(state: TrayState, paused: bool) -> &'static str {
    match (state, paused) {
        (_, true) => "Motus: en pausa (agentes detenidos desde el menú)",
        (TrayState::Acting, false) => "Motus: actuando",
        (TrayState::Held, false) => {
            "Motus: en espera (estás usando el equipo o la sesión está bloqueada)"
        }
        (TrayState::Available, false) => "Motus: disponible para agentes",
    }
}

/// The grey line at the top of the menu: the tooltip's sentence, plus ` · mantener activo` when
/// keep-awake is on.
fn status_line(state: TrayState, paused: bool, keep_awake: bool) -> String {
    let base = tooltip(state, paused);
    if keep_awake {
        format!("{base} · mantener activo")
    } else {
        base.to_owned()
    }
}

fn notify(
    hwnd: HWND,
    op: windows::Win32::UI::Shell::NOTIFY_ICON_MESSAGE,
    icon: HICON,
    tip: &str,
) -> bool {
    let mut data = NOTIFYICONDATAW {
        cbSize: u32::try_from(std::mem::size_of::<NOTIFYICONDATAW>()).unwrap_or(0),
        hWnd: hwnd,
        uID: ICON_ID,
        uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP,
        uCallbackMessage: WM_TRAY_ICON,
        hIcon: icon,
        ..Default::default()
    };
    for (slot, unit) in data.szTip.iter_mut().zip(tip.encode_utf16().take(127)) {
        *slot = unit;
    }
    // SAFETY: `data` is a fully initialised NOTIFYICONDATAW for a window of this thread.
    unsafe { Shell_NotifyIconW(op, &data) }.as_bool()
}

fn show(hwnd: HWND) {
    CTX.with(|c| {
        if let Some(ctx) = c.borrow().as_ref() {
            let icon = ctx.icons[match (ctx.state, ctx.paused) {
                (_, true) | (TrayState::Held, _) => 2,
                (TrayState::Acting, _) => 1,
                (TrayState::Available, _) => 0,
            }];
            notify(hwnd, NIM_MODIFY, icon, tooltip(ctx.state, ctx.paused));
        }
    });
}

/// Brings Windows' keep-awake request in line with the person's choice and the session: asked
/// only while the session is theirs (see [`keep_display_request`]). Returns false when Windows
/// refused a change, which leaves everything as it was. Runs on the tray thread, the one that owns
/// the request.
fn reconcile_awake() -> bool {
    let Some((choice, held)) = CTX.with(|c| {
        c.borrow()
            .as_ref()
            .map(|x| (x.keep_awake, x.awake_requested))
    }) else {
        return true;
    };
    let want = keep_display_request(choice, session_presence(), &input_desktop());
    if want == held {
        return true;
    }
    if keep_display_awake(want).is_err() {
        return false;
    }
    CTX.with(|c| {
        if let Some(ctx) = c.borrow_mut().as_mut() {
            ctx.awake_requested = want;
        }
    });
    true
}

fn menu(hwnd: HWND) {
    let (paused, state, keep_awake) = CTX.with(|c| {
        c.borrow()
            .as_ref()
            .map_or((false, TrayState::Available, false), |x| {
                (x.paused, x.state, x.keep_awake)
            })
    });
    // SAFETY: a popup menu created, shown and destroyed on this thread; strings are static or
    // outlive the call (`status`).
    let chosen = unsafe {
        let Ok(menu) = CreatePopupMenu() else {
            return;
        };
        let status: Vec<u16> = status_line(state, paused, keep_awake)
            .encode_utf16()
            .chain([0])
            .collect();
        let _ = AppendMenuW(menu, MF_STRING | MF_GRAYED, 0, PCWSTR(status.as_ptr()));
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
        if paused {
            let _ = AppendMenuW(menu, MF_STRING, CMD_RESUME, w!("Reanudar agentes"));
        } else {
            let _ = AppendMenuW(menu, MF_STRING, CMD_PAUSE, w!("Pausar agentes"));
        }
        let keep_flags = if keep_awake {
            MF_STRING | MF_CHECKED
        } else {
            MF_STRING
        };
        let _ = AppendMenuW(menu, keep_flags, CMD_KEEP_AWAKE, w!("Mantener activo"));
        let _ = AppendMenuW(menu, MF_STRING, CMD_QUIT, w!("Salir de Motus"));
        let mut at = POINT::default();
        let _ = GetCursorPos(&mut at);
        // The documented dance for tray menus: foreground first, so the menu closes when the
        // person clicks elsewhere, and a null message after it.
        let _ = SetForegroundWindow(hwnd);
        let cmd = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_RIGHTBUTTON,
            at.x,
            at.y,
            None,
            hwnd,
            None,
        );
        let _ = PostMessageW(Some(hwnd), WM_NULL, WPARAM(0), LPARAM(0));
        let _ = DestroyMenu(menu);
        usize::try_from(cmd.0).unwrap_or(0)
    };
    let event = match chosen {
        CMD_PAUSE => TrayEvent::Pause,
        CMD_RESUME => TrayEvent::Resume,
        CMD_KEEP_AWAKE => {
            let on = !keep_awake;
            // The request belongs to this thread, the one that stays for the icon's life. A
            // request Windows refuses changes nothing: the item stays as it was drawn.
            let set = |value: bool| {
                CTX.with(|c| {
                    if let Some(ctx) = c.borrow_mut().as_mut() {
                        ctx.keep_awake = value;
                    }
                });
            };
            set(on);
            if !reconcile_awake() {
                set(keep_awake);
                return;
            }
            TrayEvent::KeepAwake(on)
        }
        CMD_QUIT => TrayEvent::Quit,
        _ => return,
    };
    CTX.with(|c| {
        if let Some(ctx) = c.borrow().as_ref() {
            (ctx.on_event)(event);
        }
    });
}

unsafe extern "system" fn tray_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_TIMER && wparam.0 == TIMER_AWAKE {
        let _ = reconcile_awake();
        return LRESULT(0);
    }
    if msg == WM_TRAY_ICON {
        let mouse = u32::try_from(lparam.0 & 0xFFFF).unwrap_or(0);
        if mouse == WM_RBUTTONUP || mouse == WM_LBUTTONUP || mouse == WM_CONTEXTMENU {
            menu(hwnd);
        }
        return LRESULT(0);
    }
    let restarted = CTX.with(|c| {
        c.borrow()
            .as_ref()
            .is_some_and(|x| x.taskbar_created == msg)
    });
    if restarted {
        // Explorer restarted: the icon is gone and must be added again.
        let icon = CTX.with(|c| c.borrow().as_ref().map(|x| x.icons[0]));
        if let Some(icon) = icon {
            notify(hwnd, NIM_ADD, icon, tooltip(TrayState::Available, false));
            show(hwnd);
        }
        return LRESULT(0);
    }
    // SAFETY: default handling, arguments passed through unchanged.
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

fn tray_thread(on_event: Callback, ready: &mpsc::SyncSender<Result<u32, Error>>) {
    let setup = || -> Result<(HWND, [HICON; 3]), Error> {
        // SAFETY: this executable's module handle; no pointers kept.
        let module =
            unsafe { GetModuleHandleW(None) }.map_err(|e| Error::os("GetModuleHandleW", &e))?;
        let instance = HINSTANCE(module.0);
        let class = WNDCLASSEXW {
            cbSize: u32::try_from(std::mem::size_of::<WNDCLASSEXW>()).unwrap_or(0),
            lpfnWndProc: Some(tray_proc),
            hInstance: instance,
            lpszClassName: w!("MotusTray"),
            ..Default::default()
        };
        // SAFETY: a fully initialised class with a static name; a repeat registration fails
        // harmlessly.
        unsafe { RegisterClassExW(&class) };
        // SAFETY: a hidden, never-shown top-level window that only receives the icon's messages.
        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_TOOLWINDOW,
                w!("MotusTray"),
                w!("Motus"),
                WS_POPUP,
                0,
                0,
                0,
                0,
                None,
                None,
                Some(instance),
                None,
            )
        }
        .map_err(|e| Error::os("CreateWindowExW(tray)", &e))?;
        let icons = [
            circle_icon(0x2E, 0xB8, 0x4E)?, // green
            circle_icon(0xE0, 0x1B, 0x1B)?, // red
            circle_icon(0x8A, 0x8A, 0x8A)?, // grey
        ];
        Ok((hwnd, icons))
    };
    let (hwnd, icons) = match setup() {
        Ok(v) => v,
        Err(e) => {
            let _ = ready.send(Err(e));
            return;
        }
    };
    // SAFETY: a static, NUL-terminated name.
    let taskbar_created = unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) };
    CTX.with(|c| {
        *c.borrow_mut() = Some(Ctx {
            on_event,
            state: TrayState::Available,
            paused: false,
            keep_awake: false,
            awake_requested: false,
            icons,
            taskbar_created,
        });
    });
    // SAFETY: a timer on this thread's own window; it ends with the window, and a failed
    // start only means the request is not withdrawn on lock until the menu is next used.
    let _ = unsafe { SetTimer(Some(hwnd), TIMER_AWAKE, AWAKE_POLL_MS, None) };
    if !notify(
        hwnd,
        NIM_ADD,
        icons[0],
        tooltip(TrayState::Available, false),
    ) {
        let _ = ready.send(Err(Error::new(
            "Shell_NotifyIconW(NIM_ADD)",
            "the icon was not added",
        )));
        cleanup(hwnd, icons);
        return;
    }
    // SAFETY: no preconditions.
    let _ = ready.send(Ok(unsafe { GetCurrentThreadId() }));
    let mut msg = MSG::default();
    // SAFETY: `msg` is a valid MSG; GetMessageW returns 0 on WM_QUIT and -1 on error.
    while unsafe { GetMessageW(&mut msg, None, 0, 0) }.0 > 0 {
        if msg.hwnd.is_invalid() && msg.message == WM_TRAY_SET {
            let state = match msg.wParam.0 {
                1 => TrayState::Acting,
                2 => TrayState::Held,
                _ => TrayState::Available,
            };
            let paused = msg.lParam.0 != 0;
            let changed = CTX.with(|c| {
                c.borrow_mut().as_mut().is_some_and(|x| {
                    let changed = x.state != state || x.paused != paused;
                    x.state = state;
                    x.paused = paused;
                    changed
                })
            });
            if changed {
                show(hwnd);
            }
            continue;
        }
        // SAFETY: `msg` was filled by GetMessageW.
        unsafe {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    // The keep-awake request belongs to this thread: withdraw it here, before the thread ends.
    let _ = keep_display_awake(false);
    notify(hwnd, NIM_DELETE, icons[0], "");
    CTX.with(|c| *c.borrow_mut() = None);
    cleanup(hwnd, icons);
}

fn cleanup(hwnd: HWND, icons: [HICON; 3]) {
    for icon in icons {
        // SAFETY: each icon was created by circle_icon and is destroyed once.
        let _ = unsafe { DestroyIcon(icon) };
    }
    // SAFETY: the window was created on this thread.
    let _ = unsafe { DestroyWindow(hwnd) };
}

/// Pixels (BGRA, premultiplied alpha) of a filled, anti-aliased circle on a transparent
/// `size`×`size` square, top row first.
pub fn circle_pixels(size: usize, r: u8, g: u8, b: u8) -> Vec<u8> {
    let mut out = vec![0u8; size * size * 4];
    let c = (size as f64 - 1.0) / 2.0;
    let radius = size as f64 / 2.0 - 1.0;
    for y in 0..size {
        for x in 0..size {
            let d = ((x as f64 - c).powi(2) + (y as f64 - c).powi(2)).sqrt();
            // Coverage falls from 1 to 0 across one pixel at the edge.
            let a = (radius + 0.5 - d).clamp(0.0, 1.0);
            let p = (y * size + x) * 4;
            let scale = |v: u8| (f64::from(v) * a).round() as u8;
            out[p] = scale(b);
            out[p + 1] = scale(g);
            out[p + 2] = scale(r);
            out[p + 3] = (255.0 * a).round() as u8;
        }
    }
    out
}

fn circle_icon(r: u8, g: u8, b: u8) -> Result<HICON, Error> {
    // SAFETY: GetSystemMetrics has no preconditions.
    let size = usize::try_from(unsafe { GetSystemMetrics(SM_CXSMICON) })
        .ok()
        .filter(|s| (8..=256).contains(s))
        .unwrap_or(16);
    let pixels = circle_pixels(size, r, g, b);
    let side = i32::try_from(size).unwrap_or(16);
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: u32::try_from(std::mem::size_of::<BITMAPINFOHEADER>()).unwrap_or(0),
            biWidth: side,
            // Negative height: rows top-down, matching circle_pixels.
            biHeight: -side,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut bits: *mut core::ffi::c_void = core::ptr::null_mut();
    // SAFETY: a 32-bit top-down DIB section; `bits` receives a buffer of size*size*4 bytes
    // owned by the bitmap, filled once below before the bitmap is used.
    let color = unsafe { CreateDIBSection(None, &info, DIB_RGB_COLORS, &mut bits, None, 0) }
        .map_err(|e| Error::os("CreateDIBSection(tray icon)", &e))?;
    if bits.is_null() {
        delete(color);
        return Err(Error::new("CreateDIBSection(tray icon)", "no pixel buffer"));
    }
    // SAFETY: `bits` points to exactly pixels.len() writable bytes (32 bpp, size×size).
    unsafe { core::ptr::copy_nonoverlapping(pixels.as_ptr(), bits.cast::<u8>(), pixels.len()) };
    // An all-zero 1-bpp mask: with an alpha channel the mask only has to exist.
    let mask_bytes = vec![0u8; size.div_ceil(16) * 2 * size];
    // SAFETY: `mask_bytes` holds size rows of word-aligned 1-bpp bits; CreateBitmap copies them.
    let mask = unsafe { CreateBitmap(side, side, 1, 1, Some(mask_bytes.as_ptr().cast())) };
    let icon_info = ICONINFO {
        fIcon: true.into(),
        hbmMask: mask,
        hbmColor: color,
        ..Default::default()
    };
    // SAFETY: both bitmaps are valid; CreateIconIndirect copies them, so they are deleted after.
    let icon = unsafe { CreateIconIndirect(&icon_info) };
    delete(color);
    delete(mask);
    icon.map_err(|e| Error::os("CreateIconIndirect(tray icon)", &e))
}

fn delete(bitmap: HBITMAP) {
    // SAFETY: a bitmap this module created and no longer uses.
    let _ = unsafe { DeleteObject(HGDIOBJ(bitmap.0)) };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_status_line_says_when_keep_awake_is_on() {
        let off = status_line(TrayState::Available, false, false);
        assert_eq!(off, tooltip(TrayState::Available, false));
        let on = status_line(TrayState::Available, false, true);
        assert_eq!(on, format!("{off} · mantener activo"));
    }

    #[test]
    fn the_circle_is_opaque_inside_and_clear_at_the_corners() {
        let px = circle_pixels(16, 0xE0, 0x1B, 0x1B);
        let at = |x: usize, y: usize| &px[(y * 16 + x) * 4..(y * 16 + x) * 4 + 4];
        assert_eq!(
            at(8, 8),
            &[0x1B, 0x1B, 0xE0, 255],
            "centre: BGRA red, opaque"
        );
        assert_eq!(at(0, 0)[3], 0, "corner transparent");
        assert_eq!(at(15, 15)[3], 0, "corner transparent");
        // Premultiplied: no channel exceeds alpha anywhere.
        assert!(
            px.chunks(4)
                .all(|p| p[0] <= p[3] && p[1] <= p[3] && p[2] <= p[3])
        );
    }
}
