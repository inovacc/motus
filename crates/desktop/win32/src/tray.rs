//! The notification-area (tray) icon: shows that Motus is running and what it is doing, and
//! gives the person a menu to pause agents or quit.
//!
//! A hidden window on a dedicated thread owns the icon and its message loop. The icon is a
//! filled circle drawn at run time (no resource file): green when agents may act, red while an
//! action runs, grey while agents are held back (by the person's own input, the menu's pause,
//! or a locked session). Menu choices reach the caller through the callback given to
//! [`Tray::start`]; state changes reach the icon through [`Tray::set`], which only posts a
//! message. Explorer restarts are followed: the icon is added again on `TaskbarCreated`.
//! [`Tray::notify`] shows one notification (the icon's balloon, which Windows 10 and 11 present
//! as a toast) the same way: it queues the text and posts a message, and the icon's thread shows
//! it.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::sync::{Arc, Mutex, mpsc};
use std::thread::JoinHandle;

use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateBitmap, CreateDIBSection, DIB_RGB_COLORS,
    DeleteObject, HBITMAP, HGDIOBJ,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Shell::{
    NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_TIP, NIIF_INFO, NIIF_NOSOUND, NIM_ADD, NIM_DELETE,
    NIM_MODIFY, NOTIFYICONDATAW, Shell_NotifyIconW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreateIconIndirect, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyIcon,
    DestroyMenu, DestroyWindow, DispatchMessageW, GetCursorPos, GetMessageW, GetSystemMetrics,
    HICON, ICONINFO, MF_CHECKED, MF_GRAYED, MF_POPUP, MF_SEPARATOR, MF_STRING, MF_UNCHECKED, MSG,
    PostMessageW, PostThreadMessageW, RegisterClassExW, RegisterWindowMessageW, SM_CXSMICON,
    SetForegroundWindow, TPM_RETURNCMD, TPM_RIGHTBUTTON, TrackPopupMenu, TranslateMessage, WM_APP,
    WM_CONTEXTMENU, WM_LBUTTONUP, WM_NULL, WM_QUIT, WM_RBUTTONUP, WNDCLASSEXW, WS_EX_TOOLWINDOW,
    WS_POPUP,
};
use windows::core::{PCWSTR, w};

use crate::Error;
use crate::border::Rgb;

/// What the icon shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayState {
    /// Agents may act now.
    Available,
    /// An action is running.
    Acting,
    /// An action is running and its screen recording has started.
    Recording,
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
    /// Stop Motus.
    Quit,
    /// Show the panel: what waits for the person, and the rest of what Motus keeps.
    Panel,
    /// Give the credential of the platform Motus's own model is called through.
    Credential,
    /// Look for a newer Motus and, when there is one, put it in place and restart.
    Update,
    /// Open a window that follows the calls Motus receives (`motus calls --follow`, M-83).
    Calls,
    /// The glow's width chosen in the menu, in physical pixels; 0 turns the glow off.
    GlowWidth(i32),
    /// The colour chosen for one mode's glow: 0 the harness's own acts (tools), 1 Motus's agent
    /// with the harness (hybrid), 2 Motus's agent alone (agent).
    GlowColour { mode: usize, colour: Rgb },
}

/// Thread message: apply the state in wparam (0, 1, 2) with the paused flag in lparam.
const WM_TRAY_SET: u32 = WM_APP + 10;
/// The icon's callback message.
const WM_TRAY_ICON: u32 = WM_APP + 11;
/// Thread message: show the notifications that are queued.
const WM_TRAY_NOTIFY: u32 = WM_APP + 12;
/// `szInfoTitle` of `NOTIFYICONDATAW`, in UTF-16 units including the terminator.
const INFO_TITLE_UNITS: usize = 64;
/// `szInfo` of `NOTIFYICONDATAW`, in UTF-16 units including the terminator.
const INFO_TEXT_UNITS: usize = 256;
/// Notifications waiting for the icon's thread; past this the oldest is dropped, so a thread
/// that does not run cannot make the queue grow.
const MAX_QUEUED: usize = 8;

/// A notification waiting to be shown: title and text.
type Pending = Arc<Mutex<VecDeque<(String, String)>>>;
const ICON_ID: u32 = 1;
const CMD_PAUSE: usize = 1;
const CMD_RESUME: usize = 2;
const CMD_QUIT: usize = 3;
const CMD_PANEL: usize = 4;
const CMD_CREDENTIAL: usize = 5;
const CMD_UPDATE: usize = 6;
const CMD_CALLS: usize = 7;
/// The first command of the glow's widths; one per entry of [`GLOW_WIDTHS`].
const CMD_WIDTH: usize = 100;
/// The first command of the glow's colours: `CMD_COLOUR + 10 * mode + colour`.
const CMD_COLOUR: usize = 200;

/// The widths the menu offers, in physical pixels; 0 is off. Each is 0 or inside the range
/// `config.toml` accepts (2 to 120).
pub const GLOW_WIDTHS: [i32; 5] = [0, 20, 40, 60, 80];
/// The colours the menu offers (Okabe-Ito, told apart with colour blindness). No red, which
/// marks the emergency stop, and no green.
pub const GLOW_COLOURS: [(&str, Rgb); 5] = [
    ("Azul", [0x00, 0x72, 0xB2]),
    ("Naranja", [0xE6, 0x9F, 0x00]),
    ("Púrpura", [0xCC, 0x79, 0xA7]),
    ("Celeste", [0x56, 0xB4, 0xE9]),
    ("Amarillo", [0xF0, 0xE4, 0x42]),
];
/// The three modes whose colour the menu sets, in the order of [`TrayEvent::GlowColour`].
const GLOW_MODES: [&str; 3] = [
    "Color: el harness actúa (MCP)",
    "Color: agente de Motus con el harness",
    "Color: agente de Motus solo",
];

/// What the glow is now, as the menu marks it: its width and the colour of each mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GlowMenu {
    pub width: i32,
    pub colours: [Rgb; 3],
}

/// The glow the menu shows; `None` until [`show_glow`] is called, and until then the menu has
/// no glow section.
static GLOW: Mutex<Option<GlowMenu>> = Mutex::new(None);

/// Tells the menu what the glow is now, so it marks the current width and colours. Until it is
/// called the menu has no glow section.
pub fn show_glow(glow: GlowMenu) {
    if let Ok(mut shown) = GLOW.lock() {
        *shown = Some(glow);
    }
}

/// The event of a glow command of the menu; `None` for any other command.
pub fn glow_event(cmd: usize) -> Option<TrayEvent> {
    if let Some(at) = cmd
        .checked_sub(CMD_WIDTH)
        .filter(|at| *at < GLOW_WIDTHS.len())
    {
        return Some(TrayEvent::GlowWidth(GLOW_WIDTHS[at]));
    }
    let at = cmd.checked_sub(CMD_COLOUR)?;
    let (mode, colour) = (at / 10, at % 10);
    (mode < GLOW_MODES.len() && colour < GLOW_COLOURS.len()).then(|| TrayEvent::GlowColour {
        mode,
        colour: GLOW_COLOURS[colour].1,
    })
}
/// Posted to the icon's thread: how many approval requests (wParam) and notices (lParam) wait.
const WM_TRAY_WAITING: u32 = WM_APP + 13;

/// The menu's line about what waits for the person; `None` when nothing does.
pub fn waiting_line(approvals: usize, notices: usize) -> Option<String> {
    let said = |n: usize, one: &str, many: &str| {
        (n > 0).then(|| format!("{n} {}", if n == 1 { one } else { many }))
    };
    let parts: Vec<String> = [
        said(
            approvals,
            "solicitud de aprobación",
            "solicitudes de aprobación",
        ),
        said(notices, "aviso", "avisos"),
    ]
    .into_iter()
    .flatten()
    .collect();
    (!parts.is_empty()).then(|| parts.join(" · "))
}

/// The running icon. Dropping it removes the icon and ends its thread.
pub struct Tray {
    thread_id: u32,
    thread: Option<JoinHandle<()>>,
    pending: Pending,
}

type Callback = Box<dyn Fn(TrayEvent) + Send>;

impl Tray {
    /// Adds the icon (green, "available") and starts its thread. `on_event` runs on the icon's
    /// thread for each menu choice; it must return quickly.
    pub fn start(on_event: Callback) -> Result<Self, Error> {
        let (ready_tx, ready_rx) = mpsc::sync_channel::<Result<u32, Error>>(1);
        let pending: Pending = Arc::default();
        let thread = std::thread::Builder::new()
            .name("motus-tray".into())
            .spawn({
                let pending = Arc::clone(&pending);
                move || tray_thread(on_event, &pending, &ready_tx)
            })
            .map_err(|e| Error::new("spawn tray thread", e.to_string()))?;
        match ready_rx.recv() {
            Ok(Ok(thread_id)) => Ok(Self {
                thread_id,
                thread: Some(thread),
                pending,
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
            TrayState::Recording => 3,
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

    /// Tells the menu how many approval requests and notices wait for the person.
    pub fn waiting(&self, approvals: usize, notices: usize) {
        // SAFETY: a thread message carrying two integers; failure means the thread is gone.
        let _ = unsafe {
            PostThreadMessageW(
                self.thread_id,
                WM_TRAY_WAITING,
                WPARAM(approvals),
                LPARAM(isize::try_from(notices).unwrap_or(isize::MAX)),
            )
        };
    }

    /// Shows one notification from the icon: `title` over `text`, quietly (no sound). Both are cut
    /// to what Windows holds (63 and 255 UTF-16 units) on a character boundary. It only queues
    /// the text and posts a message, so it returns at once and never blocks; when the icon's
    /// thread is gone the notification is simply not shown.
    pub fn notify(&self, title: &str, text: &str) {
        if let Ok(mut queue) = self.pending.lock() {
            if queue.len() >= MAX_QUEUED {
                queue.pop_front();
            }
            queue.push_back((title.to_owned(), text.to_owned()));
        }
        // SAFETY: a thread message carrying no data (the text is in the queue); failure means
        // the thread is gone.
        let _ = unsafe { PostThreadMessageW(self.thread_id, WM_TRAY_NOTIFY, WPARAM(0), LPARAM(0)) };
    }
}

/// `text` as UTF-16 units that fit a fixed buffer of `capacity` units with its terminator: at
/// most `capacity - 1` units, cut between characters, so a surrogate pair is kept whole or
/// dropped whole and the result is always valid UTF-16.
pub fn fit_utf16(text: &str, capacity: usize) -> Vec<u16> {
    let room = capacity.saturating_sub(1);
    let mut units = Vec::with_capacity(room.min(text.len()));
    let mut buffer = [0u16; 2];
    for c in text.chars() {
        let encoded = c.encode_utf16(&mut buffer);
        if units.len() + encoded.len() > room {
            break;
        }
        units.extend_from_slice(encoded);
    }
    units
}

/// Shows the notification on the icon: the balloon, with no sound. Only on the icon's thread.
fn balloon(hwnd: HWND, title: &str, text: &str) -> bool {
    let mut data = NOTIFYICONDATAW {
        cbSize: u32::try_from(std::mem::size_of::<NOTIFYICONDATAW>()).unwrap_or(0),
        hWnd: hwnd,
        uID: ICON_ID,
        uFlags: NIF_INFO,
        dwInfoFlags: NIIF_INFO | NIIF_NOSOUND,
        ..Default::default()
    };
    // The buffers are zeroed, so the terminator is whatever the copy leaves untouched.
    for (slot, unit) in data
        .szInfoTitle
        .iter_mut()
        .zip(fit_utf16(title, INFO_TITLE_UNITS))
    {
        *slot = unit;
    }
    for (slot, unit) in data.szInfo.iter_mut().zip(fit_utf16(text, INFO_TEXT_UNITS)) {
        *slot = unit;
    }
    // SAFETY: `data` is a fully initialised NOTIFYICONDATAW for the icon of a window of this
    // thread; its text buffers hold at most 63 and 255 units and end in a zero.
    unsafe { Shell_NotifyIconW(NIM_MODIFY, &data) }.as_bool()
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
    /// Approval requests and notices that wait for the person.
    waiting: (usize, usize),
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
        (TrayState::Recording, false) => "Motus: actuando y grabando pantalla",
        (TrayState::Held, false) => {
            "Motus: en espera (estás usando el equipo o la sesión está bloqueada)"
        }
        (TrayState::Available, false) => "Motus: disponible para agentes",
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
                (TrayState::Recording, _) => 1,
                (TrayState::Available, _) => 0,
            }];
            notify(hwnd, NIM_MODIFY, icon, tooltip(ctx.state, ctx.paused));
        }
    });
}

fn menu(hwnd: HWND) {
    let (paused, state, waiting) = CTX.with(|c| {
        c.borrow()
            .as_ref()
            .map_or((false, TrayState::Available, (0, 0)), |x| {
                (x.paused, x.state, x.waiting)
            })
    });
    // SAFETY: a popup menu created, shown and destroyed on this thread; strings are static.
    let chosen = unsafe {
        let Ok(menu) = CreatePopupMenu() else {
            return;
        };
        let status: Vec<u16> = tooltip(state, paused).encode_utf16().chain([0]).collect();
        let _ = AppendMenuW(menu, MF_STRING | MF_GRAYED, 0, PCWSTR(status.as_ptr()));
        // What waits for the person, when something does, and the way to see it.
        let waits: Option<Vec<u16>> =
            waiting_line(waiting.0, waiting.1).map(|line| line.encode_utf16().chain([0]).collect());
        if let Some(waits) = &waits {
            let _ = AppendMenuW(menu, MF_STRING | MF_GRAYED, 0, PCWSTR(waits.as_ptr()));
        }
        let _ = AppendMenuW(menu, MF_STRING, CMD_PANEL, w!("Abrir el panel de Motus"));
        let _ = AppendMenuW(menu, MF_STRING, CMD_CALLS, w!("Ver llamadas"));
        let _ = AppendMenuW(
            menu,
            MF_STRING,
            CMD_CREDENTIAL,
            w!("Credencial de la plataforma…"),
        );
        let _ = AppendMenuW(menu, MF_STRING, CMD_UPDATE, w!("Buscar actualizaciones"));
        // The glow's submenu: its width (or off) and the colour of each mode, the current ones
        // checked. Each label is its own heap buffer, kept until the menu is destroyed below.
        let glow = GLOW.lock().ok().and_then(|g| *g);
        let mut labels: Vec<Vec<u16>> = Vec::new();
        let mut label = |text: &str| -> PCWSTR {
            let units: Vec<u16> = text.encode_utf16().chain([0]).collect();
            let at = units.as_ptr();
            labels.push(units);
            PCWSTR(at)
        };
        if let Some(glow) = glow
            && let Ok(section) = CreatePopupMenu()
        {
            if let Ok(widths) = CreatePopupMenu() {
                for (at, width) in GLOW_WIDTHS.iter().enumerate() {
                    let text = if *width == 0 {
                        "Apagado".to_owned()
                    } else {
                        format!("{width} px")
                    };
                    let checked = if *width == glow.width {
                        MF_CHECKED
                    } else {
                        MF_UNCHECKED
                    };
                    let _ = AppendMenuW(widths, MF_STRING | checked, CMD_WIDTH + at, label(&text));
                }
                let _ = AppendMenuW(section, MF_POPUP, widths.0 as usize, label("Ancho"));
            }
            for (mode, title) in GLOW_MODES.iter().enumerate() {
                let Ok(colours) = CreatePopupMenu() else {
                    continue;
                };
                for (at, (name, rgb)) in GLOW_COLOURS.iter().enumerate() {
                    let checked = if *rgb == glow.colours[mode] {
                        MF_CHECKED
                    } else {
                        MF_UNCHECKED
                    };
                    let _ = AppendMenuW(
                        colours,
                        MF_STRING | checked,
                        CMD_COLOUR + 10 * mode + at,
                        label(name),
                    );
                }
                let _ = AppendMenuW(section, MF_POPUP, colours.0 as usize, label(title));
            }
            let _ = AppendMenuW(menu, MF_POPUP, section.0 as usize, label("Borde de Motus"));
        }
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
        if paused {
            let _ = AppendMenuW(menu, MF_STRING, CMD_RESUME, w!("Reanudar agentes"));
        } else {
            let _ = AppendMenuW(menu, MF_STRING, CMD_PAUSE, w!("Pausar agentes"));
        }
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
        CMD_QUIT => TrayEvent::Quit,
        CMD_PANEL => TrayEvent::Panel,
        CMD_CREDENTIAL => TrayEvent::Credential,
        CMD_UPDATE => TrayEvent::Update,
        CMD_CALLS => TrayEvent::Calls,
        other => match glow_event(other) {
            Some(event) => event,
            None => return,
        },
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

fn tray_thread(
    on_event: Callback,
    pending: &Pending,
    ready: &mpsc::SyncSender<Result<u32, Error>>,
) {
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
            waiting: (0, 0),
            icons,
            taskbar_created,
        });
    });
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
        if msg.hwnd.is_invalid() && msg.message == WM_TRAY_WAITING {
            let waiting = (msg.wParam.0, usize::try_from(msg.lParam.0).unwrap_or(0));
            CTX.with(|c| {
                if let Some(x) = c.borrow_mut().as_mut() {
                    x.waiting = waiting;
                }
            });
            continue;
        }
        if msg.hwnd.is_invalid() && msg.message == WM_TRAY_SET {
            let state = match msg.wParam.0 {
                1 => TrayState::Acting,
                2 => TrayState::Held,
                3 => TrayState::Recording,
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
        if msg.hwnd.is_invalid() && msg.message == WM_TRAY_NOTIFY {
            // Taken out of the lock before the shell is called.
            let queued: Vec<(String, String)> = pending
                .lock()
                .map(|mut queue| queue.drain(..).collect())
                .unwrap_or_default();
            for (title, text) in queued {
                balloon(hwnd, &title, &text);
            }
            continue;
        }
        // SAFETY: `msg` was filled by GetMessageW.
        unsafe {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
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

    fn text_of(units: &[u16]) -> String {
        String::from_utf16(units).expect("valid UTF-16")
    }

    #[test]
    fn each_glow_command_is_one_width_or_one_colour_of_one_mode_and_nothing_else() {
        assert_eq!(glow_event(CMD_WIDTH), Some(TrayEvent::GlowWidth(0)));
        assert_eq!(glow_event(CMD_WIDTH + 2), Some(TrayEvent::GlowWidth(40)));
        assert_eq!(
            glow_event(CMD_WIDTH + GLOW_WIDTHS.len() - 1),
            Some(TrayEvent::GlowWidth(80))
        );
        assert_eq!(glow_event(CMD_WIDTH + GLOW_WIDTHS.len()), None);
        assert_eq!(glow_event(CMD_WIDTH - 1), None);
        assert_eq!(
            glow_event(CMD_COLOUR + 10 * 2 + 1),
            Some(TrayEvent::GlowColour {
                mode: 2,
                colour: [0xE6, 0x9F, 0x00]
            })
        );
        assert_eq!(glow_event(CMD_COLOUR + GLOW_COLOURS.len()), None);
        assert_eq!(glow_event(CMD_COLOUR + 10 * GLOW_MODES.len()), None);
        for command in [0, CMD_PAUSE, CMD_QUIT, CMD_UPDATE] {
            assert_eq!(glow_event(command), None);
        }
        // Every width offered is one `config.toml` keeps: 0, or 2 to 120.
        assert!(GLOW_WIDTHS.iter().all(|w| *w == 0 || (2..=120).contains(w)));
    }

    #[test]
    fn the_menu_says_what_waits_and_nothing_when_nothing_does() {
        assert_eq!(waiting_line(0, 0), None);
        assert_eq!(
            waiting_line(1, 0).as_deref(),
            Some("1 solicitud de aprobación")
        );
        assert_eq!(waiting_line(0, 1).as_deref(), Some("1 aviso"));
        assert_eq!(
            waiting_line(2, 3).as_deref(),
            Some("2 solicitudes de aprobación · 3 avisos")
        );
    }

    #[test]
    fn a_short_text_is_kept_whole() {
        assert_eq!(text_of(&fit_utf16("Motus", INFO_TITLE_UNITS)), "Motus");
        assert!(fit_utf16("", INFO_TEXT_UNITS).is_empty());
    }

    #[test]
    fn a_name_of_300_characters_leaves_room_for_the_terminator() {
        let long = "n".repeat(300);
        assert_eq!(fit_utf16(&long, INFO_TEXT_UNITS).len(), 255);
        assert_eq!(fit_utf16(&long, INFO_TITLE_UNITS).len(), 63);
        // Exactly the limit fits; one more does not.
        assert_eq!(fit_utf16(&"n".repeat(255), INFO_TEXT_UNITS).len(), 255);
        assert_eq!(fit_utf16(&"n".repeat(256), INFO_TEXT_UNITS).len(), 255);
        assert_eq!(fit_utf16("abc", 0), Vec::<u16>::new());
        assert_eq!(fit_utf16("abc", 1), Vec::<u16>::new());
    }

    #[test]
    fn a_surrogate_pair_at_the_cut_is_dropped_whole_never_split() {
        let pair = "\u{1F600}";
        assert_eq!(pair.encode_utf16().count(), 2);
        // 254 units of text, then the pair: 256 units do not fit in 255, and the pair is not cut.
        let at_the_cut = format!("{}{pair}", "a".repeat(254));
        let fitted = fit_utf16(&at_the_cut, INFO_TEXT_UNITS);
        assert_eq!(fitted.len(), 254);
        assert_eq!(text_of(&fitted), "a".repeat(254));
        // One unit earlier it fits whole.
        let fits = format!("{}{pair}", "a".repeat(253));
        let fitted = fit_utf16(&fits, INFO_TEXT_UNITS);
        assert_eq!(fitted.len(), 255);
        assert!(text_of(&fitted).ends_with(pair));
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
