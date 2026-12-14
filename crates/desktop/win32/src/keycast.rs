//! Keys on screen (keycast, BACKLOG M-62): a band centred a little above the bottom of the
//! monitor in front shows each key and combination as it is pressed, the person's and Motus's
//! own apart, like a typing helper in a demonstration.
//!
//! The keys come from the low-level keyboard hook of [`crate::activity`], which offers each one
//! to [`offer`]; nothing is kept but the line on screen, and nothing is written anywhere. While
//! the focused control is a password field nothing is shown. The band is one top-most popup
//! that never takes focus or clicks, painted with an alpha per pixel like the action border
//! ([`crate::border`]); it is kept out of screen captures unless asked to be in them.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, POINT, SIZE, WPARAM};
use windows::Win32::Graphics::Gdi::{
    AC_SRC_ALPHA, AC_SRC_OVER, ANTIALIASED_QUALITY, BI_RGB, BITMAPINFO, BITMAPINFOHEADER,
    BLENDFUNCTION, CLIP_DEFAULT_PRECIS, CreateCompatibleDC, CreateDIBSection, CreateFontW,
    DEFAULT_CHARSET, DIB_RGB_COLORS, DeleteDC, DeleteObject, FF_DONTCARE, FW_SEMIBOLD,
    GetTextExtentPoint32W, HFONT, HGDIOBJ, OUT_DEFAULT_PRECIS, SelectObject, SetBkMode,
    SetTextColor, TRANSPARENT, TextOutW,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::SystemInformation::GetTickCount;
use windows::Win32::UI::Input::KeyboardAndMouse::GetKeyNameTextW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, HWND_TOPMOST, MSG, PM_REMOVE,
    PeekMessageW, RegisterClassExW, SW_HIDE, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
    SWP_SHOWWINDOW, SetWindowDisplayAffinity, SetWindowPos, ShowWindow, TranslateMessage,
    ULW_ALPHA, UpdateLayeredWindow, WDA_EXCLUDEFROMCAPTURE, WDA_NONE, WNDCLASSEXW, WS_EX_LAYERED,
    WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};
use windows::core::w;

use crate::{Error, Rect};

/// Who pressed a key: the person, or a program that put it in (Motus's own acts).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Who {
    Person,
    Motus,
}

/// One key event as the hook saw it. `vk` 0xE7 (`VK_PACKET`) carries a character in `scan`:
/// that is how Motus types text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Key {
    pub vk: u32,
    pub scan: u32,
    pub extended: bool,
    pub down: bool,
    pub who: Who,
    /// When the hook saw it, on the clock of `GetTickCount` (milliseconds, wrapping).
    pub at_ms: u32,
}

const VK_PACKET: u32 = 0xE7;
const VK_SPACE: u32 = 0x20;

/// The four modifiers, in the order a combination names them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Modifier {
    Ctrl,
    Alt,
    Shift,
    Win,
}

fn modifier(vk: u32) -> Option<Modifier> {
    match vk {
        0x11 | 0xA2 | 0xA3 => Some(Modifier::Ctrl),
        0x12 | 0xA4 | 0xA5 => Some(Modifier::Alt),
        0x10 | 0xA0 | 0xA1 => Some(Modifier::Shift),
        0x5B | 0x5C => Some(Modifier::Win),
        _ => None,
    }
}

/// The longest run of typed characters the band shows; older ones scroll off the left.
pub const TYPED_MOST: usize = 24;
/// A pause longer than this starts a new run of typed characters.
pub const RUN_GAP_MS: u64 = 1500;

/// What the band shows, built from the key events one by one. A combination with Ctrl, Alt or
/// Win is shown by name (`Ctrl + Alt + Supr`); letters and digits pressed alone or with Shift
/// gather into a run as typed (`hola mundo`); any other key is shown by its name (`Espacio`
/// starts no run, it is a space inside one).
#[derive(Debug, Default)]
pub struct Cast {
    /// The names of the modifiers held now, as Windows names them on this keyboard.
    held: [Option<String>; 4],
    typed: String,
    typed_who: Option<Who>,
    last_ms: u64,
}

impl Cast {
    /// Forgets the typed run, keeping the modifiers held.
    pub fn drop_run(&mut self) {
        self.typed.clear();
        self.typed_who = None;
    }

    /// Takes one key event at `now_ms`; answers the line to show and whose keys it holds, or
    /// `None` when the line does not change (a modifier alone, a key let go). `name` gives the
    /// name of a key as this keyboard writes it.
    pub fn key(
        &mut self,
        key: Key,
        now_ms: u64,
        name: impl Fn(&Key) -> String,
    ) -> Option<(String, Who)> {
        if let Some(m) = modifier(key.vk) {
            let slot = &mut self.held[m as usize];
            *slot = key.down.then(|| match m {
                Modifier::Win => "Win".to_owned(),
                _ => title(&name(&key)),
            });
            return None;
        }
        if !key.down {
            return None;
        }
        let gap = now_ms.saturating_sub(self.last_ms) > RUN_GAP_MS;
        self.last_ms = now_ms;
        if gap || self.typed_who != Some(key.who) {
            self.typed.clear();
        }
        let ctrl_alt_win = [Modifier::Ctrl, Modifier::Alt, Modifier::Win]
            .iter()
            .any(|m| self.held[*m as usize].is_some());
        let shift = self.held[Modifier::Shift as usize].is_some();
        let typed = match key.vk {
            _ if ctrl_alt_win => None,
            VK_PACKET => char::from_u32(key.scan).filter(|c| !c.is_control()),
            0x41..=0x5A => {
                let c = char::from_u32(key.vk).unwrap_or('?');
                Some(if shift { c } else { c.to_ascii_lowercase() })
            }
            0x30..=0x39 if !shift => char::from_u32(key.vk),
            0x60..=0x69 => char::from_u32(key.vk - 0x30),
            VK_SPACE if !self.typed.is_empty() => Some(' '),
            _ => None,
        };
        if let Some(c) = typed {
            self.typed.push(c);
            self.typed_who = Some(key.who);
            let extra = self.typed.chars().count().saturating_sub(TYPED_MOST);
            if extra > 0 {
                self.typed = self.typed.chars().skip(extra).collect();
            }
            return Some((self.typed.replace(' ', "\u{2423}"), key.who));
        }
        self.typed.clear();
        self.typed_who = None;
        let mut parts: Vec<String> = self.held.iter().flatten().cloned().collect();
        parts.push(title(&name(&key)));
        Some((parts.join(" + "), key.who))
    }
}

/// `SUPR` → `Supr`, `BLOQ MAYÚS` → `Bloq mayús`: the first letter up, the rest down.
fn title(name: &str) -> String {
    let lower = name.to_lowercase();
    let mut chars = lower.chars();
    chars.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(chars).collect()
    })
}

/// The name of a key as the keyboard layout of this session writes it (`Supr`, `Espacio`).
pub fn key_name(key: &Key) -> String {
    let lparam = (i32::try_from(key.scan & 0xFF).unwrap_or(0) << 16)
        | if key.extended { 1 << 24 } else { 0 };
    let mut buffer = [0u16; 64];
    // SAFETY: `buffer` is a valid, writable UTF-16 buffer of the length passed.
    let units = unsafe { GetKeyNameTextW(lparam, &mut buffer) };
    let units = usize::try_from(units).unwrap_or(0).min(buffer.len());
    if units == 0 {
        return format!("#{:02X}", key.vk);
    }
    String::from_utf16_lossy(&buffer[..units])
}

/// The band's pixels, premultiplied BGRA rows top down: a rounded dark plate of `width` ×
/// `height` with `cover` (the text's coverage, 0 to 255 per pixel) drawn in `ink` over it.
pub fn compose(cover: &[u8], width: i32, height: i32, ink: [u8; 3]) -> Vec<u32> {
    const PLATE: [u8; 3] = [24, 24, 28];
    const PLATE_ALPHA: u32 = 215;
    let radius = (height / 4).max(1);
    let (w, h) = (
        usize::try_from(width).unwrap_or(0),
        usize::try_from(height).unwrap_or(0),
    );
    let mut out = vec![0u32; w * h];
    for y in 0..h {
        for x in 0..w {
            let (xi, yi) = (i32::try_from(x).unwrap_or(0), i32::try_from(y).unwrap_or(0));
            if !inside_rounded(xi, yi, width, height, radius) {
                continue;
            }
            let c = u32::from(cover.get(y * w + x).copied().unwrap_or(0));
            let mix =
                |plate: u8, ink: u8| (u32::from(plate) * (255 - c) + u32::from(ink) * c) / 255;
            let alpha = PLATE_ALPHA + (255 - PLATE_ALPHA) * c / 255;
            let pre = |v: u32| v * alpha / 255;
            let (r, g, b) = (
                pre(mix(PLATE[0], ink[0])),
                pre(mix(PLATE[1], ink[1])),
                pre(mix(PLATE[2], ink[2])),
            );
            out[y * w + x] = (alpha << 24) | (r << 16) | (g << 8) | b;
        }
    }
    out
}

fn inside_rounded(x: i32, y: i32, width: i32, height: i32, radius: i32) -> bool {
    let cx = if x < radius {
        radius
    } else if x >= width - radius {
        width - radius - 1
    } else {
        return true;
    };
    let cy = if y < radius {
        radius
    } else if y >= height - radius {
        height - radius - 1
    } else {
        return true;
    };
    let (dx, dy) = (x - cx, y - cy);
    dx * dx + dy * dy <= radius * radius
}

/// Where the band goes on `monitor` for a band `width` × `height`: centred, its bottom 5% of
/// the monitor's height above the monitor's bottom.
pub fn place(monitor: Rect, width: i32, height: i32) -> Rect {
    Rect {
        x: monitor.x + (monitor.width - width) / 2,
        y: monitor.y + monitor.height - monitor.height / 20 - height,
        width,
        height,
    }
}

/// The colour of the person's keys and of Motus's own.
const INK_PERSON: [u8; 3] = [0xF5, 0xF5, 0xF5];
const INK_MOTUS: [u8; 3] = [0x56, 0xB4, 0xE9];
/// The longest a key may wait between the hook and the band before it is dropped, unseen.
pub const FRESH_MS: u32 = 150;
/// How long the band stays after the last key.
const LINGER: Duration = Duration::from_millis(2000);

static SINK: Mutex<Option<mpsc::SyncSender<Key>>> = Mutex::new(None);
/// Where an act Motus does on a control (a text it sets, a button it presses) goes, as the line
/// to show: those put in no key, and are shown as Motus's keys are.
static ACTS: Mutex<Option<mpsc::SyncSender<String>>> = Mutex::new(None);

/// Shows `line` as something Motus did on a control, on the running keycast if any, without
/// waiting; the caller never passes what a password field took. Not shown while the focus is in
/// a password field.
pub fn announce(line: String) {
    if let Ok(sink) = ACTS.try_lock()
        && let Some(sink) = sink.as_ref()
    {
        let _ = sink.try_send(line);
    }
}

/// Called by the keyboard hook for every key event: handed to the running keycast, if any,
/// without waiting. A key the band cannot take now is dropped.
pub(crate) fn offer(key: Key) {
    if let Ok(sink) = SINK.try_lock()
        && let Some(sink) = sink.as_ref()
    {
        let _ = sink.try_send(key);
    }
}

/// The running keycast. Dropping it takes the band away and ends its thread.
pub struct Keycast {
    thread: Option<JoinHandle<()>>,
    in_capture: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
}

impl Keycast {
    /// Starts the band on its own thread; `in_capture` puts it in screen captures.
    /// `password_focused` answers whether the focused control is a password field.
    pub fn start(in_capture: bool, password_focused: fn() -> bool) -> Result<Self, Error> {
        let (tx, rx) = mpsc::sync_channel::<Key>(256);
        let (acts_tx, acts_rx) = mpsc::sync_channel::<String>(16);
        let in_capture = Arc::new(AtomicBool::new(in_capture));
        let stop = Arc::new(AtomicBool::new(false));
        let (ready_tx, ready_rx) = mpsc::sync_channel::<Result<(), Error>>(1);
        let (capture, ends) = (Arc::clone(&in_capture), Arc::clone(&stop));
        let thread = std::thread::Builder::new()
            .name("motus-keycast".into())
            .spawn(move || {
                band_thread(
                    (&rx, &acts_rx),
                    &capture,
                    &ends,
                    password_focused,
                    &ready_tx,
                )
            })
            .map_err(|e| Error::new("spawn keycast thread", e.to_string()))?;
        match ready_rx.recv() {
            Ok(Ok(())) => {
                if let Ok(mut sink) = SINK.lock() {
                    *sink = Some(tx);
                }
                if let Ok(mut acts) = ACTS.lock() {
                    *acts = Some(acts_tx);
                }
                Ok(Self {
                    thread: Some(thread),
                    in_capture,
                    stop,
                })
            }
            Ok(Err(e)) => {
                let _ = thread.join();
                Err(e)
            }
            Err(_) => {
                let _ = thread.join();
                Err(Error::new(
                    "Keycast::start",
                    "keycast thread ended before reporting",
                ))
            }
        }
    }

    /// Puts the band in screen captures, or keeps it out; the next key applies it.
    pub fn set_in_capture(&self, on: bool) {
        self.in_capture.store(on, Ordering::Release);
    }

    pub fn in_capture(&self) -> bool {
        self.in_capture.load(Ordering::Acquire)
    }
}

impl Drop for Keycast {
    fn drop(&mut self) {
        if let Ok(mut acts) = ACTS.lock() {
            *acts = None;
        }
        if let Ok(mut sink) = SINK.lock() {
            *sink = None;
        }
        self.stop.store(true, Ordering::Release);
        // Not joined: the thread may be inside a UIA call a stalled program never answers (Codex
        // on #269). It sees the closed channel or `stop` within 50 ms and ends by itself.
        drop(self.thread.take());
    }
}

unsafe extern "system" fn band_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    // SAFETY: default handling for a window of this thread, arguments passed through unchanged.
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

fn band_thread(
    (keys, acts): (&mpsc::Receiver<Key>, &mpsc::Receiver<String>),
    in_capture: &AtomicBool,
    stop: &AtomicBool,
    password_focused: fn() -> bool,
    ready: &mpsc::SyncSender<Result<(), Error>>,
) {
    let hwnd = match create_band() {
        Ok(hwnd) => hwnd,
        Err(e) => {
            let _ = ready.send(Err(e));
            return;
        }
    };
    let _ = ready.send(Ok(()));
    let started = Instant::now();
    let mut cast = Cast::default();
    let mut shown_until: Option<Instant> = None;
    let mut affinity: Option<bool> = None;
    while !stop.load(Ordering::Acquire) {
        pump();
        // What Motus did on a control: shown as its keys are, never in a password field.
        while let Ok(line) = acts.try_recv() {
            cast.drop_run();
            if password_focused() {
                continue;
            }
            set_affinity(hwnd, in_capture.load(Ordering::Acquire), &mut affinity);
            if show(hwnd, &format!("Motus \u{00B7} {line}"), INK_MOTUS).is_ok() {
                shown_until = Some(Instant::now() + LINGER);
            }
        }
        match keys.recv_timeout(Duration::from_millis(50)) {
            Ok(key) => {
                // Only what Motus does is shown: the person's own keys are theirs to see (the
                // operator, 2026-12-14).
                if key.who != Who::Motus {
                    continue;
                }
                // A key is shown only while the focus it is checked against is the one it was
                // typed into: one that waited longer than FRESH_MS is dropped with the run it
                // would join, and a password field drops everything queued (Codex on #269).
                // SAFETY: no preconditions.
                let tick = unsafe { GetTickCount() };
                if tick.wrapping_sub(key.at_ms) > FRESH_MS {
                    // A modifier still counts, so a held Ctrl is not lost (Codex on #269).
                    if modifier(key.vk).is_some() {
                        let _ = cast.key(key, 0, key_name);
                    } else {
                        cast.drop_run();
                    }
                    continue;
                }
                let now = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
                let Some((line, who)) = cast.key(key, now, key_name) else {
                    continue;
                };
                // What is typed into a password field is never shown, not even by name.
                if password_focused() {
                    cast = Cast::default();
                    while keys.try_recv().is_ok() {}
                    hide(hwnd);
                    shown_until = None;
                    continue;
                }
                set_affinity(hwnd, in_capture.load(Ordering::Acquire), &mut affinity);
                let ink = if who == Who::Motus {
                    INK_MOTUS
                } else {
                    INK_PERSON
                };
                let line = if who == Who::Motus {
                    format!("Motus \u{00B7} {line}")
                } else {
                    line
                };
                if show(hwnd, &line, ink).is_ok() {
                    shown_until = Some(Instant::now() + LINGER);
                }
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {
                if shown_until.is_some_and(|t| Instant::now() >= t) {
                    hide(hwnd);
                    shown_until = None;
                }
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }
    // SAFETY: the window was created on this thread and is destroyed once.
    let _ = unsafe { DestroyWindow(hwnd) };
}

/// Puts the band in captures or keeps it out of them, as `capture` says, when that changed.
fn set_affinity(hwnd: HWND, capture: bool, affinity: &mut Option<bool>) {
    if *affinity != Some(capture) {
        let mode = if capture {
            WDA_NONE
        } else {
            WDA_EXCLUDEFROMCAPTURE
        };
        // SAFETY: a window of this thread.
        let _ = unsafe { SetWindowDisplayAffinity(hwnd, mode) };
        *affinity = Some(capture);
    }
}

/// Hands this thread's window messages on, so the band never looks hung to Windows.
fn pump() {
    let mut msg = MSG::default();
    // SAFETY: `msg` is a valid MSG; PeekMessageW with PM_REMOVE takes one message if any.
    while unsafe { PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE) }.as_bool() {
        // SAFETY: `msg` was filled by PeekMessageW.
        unsafe {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

fn create_band() -> Result<HWND, Error> {
    // SAFETY: this executable's module handle; no pointers kept.
    let module =
        unsafe { GetModuleHandleW(None) }.map_err(|e| Error::os("GetModuleHandleW", &e))?;
    let class = WNDCLASSEXW {
        cbSize: u32::try_from(std::mem::size_of::<WNDCLASSEXW>()).unwrap_or(0),
        lpfnWndProc: Some(band_proc),
        hInstance: HINSTANCE(module.0),
        lpszClassName: w!("MotusKeycast"),
        ..Default::default()
    };
    // SAFETY: `class` is fully initialised; a second registration fails harmlessly.
    unsafe { RegisterClassExW(&class) };
    // SAFETY: a top-level popup of the class registered above; no parent, menu or param.
    let hwnd = unsafe {
        CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST,
            w!("MotusKeycast"),
            w!(""),
            WS_POPUP,
            0,
            0,
            1,
            1,
            None,
            None,
            Some(HINSTANCE(module.0)),
            None,
        )
    }
    .map_err(|e| Error::os("CreateWindowExW(keycast)", &e))?;
    // SAFETY: a window of this thread; kept out of captures until asked otherwise.
    let _ = unsafe { SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE) };
    Ok(hwnd)
}

fn hide(hwnd: HWND) {
    // SAFETY: a window of this thread.
    let _ = unsafe { ShowWindow(hwnd, SW_HIDE) };
}

/// Draws `line` in `ink` on the band and shows it on the monitor in front.
fn show(hwnd: HWND, line: &str, ink: [u8; 3]) -> Result<(), Error> {
    let monitor = crate::border::foreground_monitor()
        .ok_or_else(|| Error::new("keycast", "no monitor in front"))?;
    let font_px = (monitor.height * 32 / 1000).clamp(18, 64);
    let wide: Vec<u16> = line.encode_utf16().collect();
    // SAFETY: a memory DC compatible with the screen, deleted below.
    let dc = unsafe { CreateCompatibleDC(None) };
    if dc.is_invalid() {
        return Err(Error::new(
            "CreateCompatibleDC(keycast)",
            "no device context",
        ));
    }
    // SAFETY: a font from a static face name; deleted below.
    let font: HFONT = unsafe {
        CreateFontW(
            -font_px,
            0,
            0,
            0,
            FW_SEMIBOLD.0 as i32,
            0,
            0,
            0,
            DEFAULT_CHARSET,
            OUT_DEFAULT_PRECIS,
            CLIP_DEFAULT_PRECIS,
            ANTIALIASED_QUALITY,
            FF_DONTCARE.0.into(),
            w!("Segoe UI"),
        )
    };
    // SAFETY: selects the font into the DC; put back below.
    let earlier_font = unsafe { SelectObject(dc, HGDIOBJ(font.0)) };
    let mut extent = SIZE::default();
    // SAFETY: `wide` and `extent` outlive the call.
    let _ = unsafe { GetTextExtentPoint32W(dc, &wide, &mut extent) };
    let pad = font_px * 3 / 4;
    let (width, height) = (extent.cx + 2 * pad, extent.cy + pad);
    let result = paint_text(hwnd, dc, &wide, monitor, width, height, pad, ink);
    // SAFETY: puts the DC's font back, then releases the font and the DC once.
    unsafe {
        SelectObject(dc, earlier_font);
        let _ = DeleteObject(HGDIOBJ(font.0));
        let _ = DeleteDC(dc);
    }
    result
}

#[allow(clippy::too_many_arguments, reason = "one draw, its parts named")]
fn paint_text(
    hwnd: HWND,
    dc: windows::Win32::Graphics::Gdi::HDC,
    wide: &[u16],
    monitor: Rect,
    width: i32,
    height: i32,
    pad: i32,
    ink: [u8; 3],
) -> Result<(), Error> {
    if width <= 0 || height <= 0 {
        return Err(Error::new("keycast", "empty band"));
    }
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: u32::try_from(std::mem::size_of::<BITMAPINFOHEADER>()).unwrap_or(0),
            biWidth: width,
            biHeight: -height,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
    // SAFETY: `info` describes a 32-bit top-down bitmap; Windows allocates its pixels, zeroed.
    let bitmap = unsafe { CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut bits, None, 0) }
        .map_err(|e| Error::os("CreateDIBSection(keycast)", &e))?;
    if bits.is_null() {
        // SAFETY: the bitmap was created above and is released once.
        let _ = unsafe { DeleteObject(HGDIOBJ(bitmap.0)) };
        return Err(Error::new("CreateDIBSection(keycast)", "no pixels"));
    }
    // SAFETY: selects the bitmap into the DC; put back below.
    let earlier = unsafe { SelectObject(dc, HGDIOBJ(bitmap.0)) };
    let count = usize::try_from(width).unwrap_or(0) * usize::try_from(height).unwrap_or(0);
    // White text on the zeroed (black) bitmap: its brightness is the text's coverage.
    // SAFETY: the DC holds the bitmap and the font; `wide` outlives the call.
    unsafe {
        SetBkMode(dc, TRANSPARENT);
        SetTextColor(dc, COLORREF(0x00FF_FFFF));
        let _ = TextOutW(dc, pad, pad / 2, wide);
    }
    // SAFETY: the bitmap holds `count` 32-bit pixels and GDI has finished drawing (GdiFlush is
    // implied by reading after a synchronous TextOutW on a memory DC).
    let cover: Vec<u8> = unsafe { std::slice::from_raw_parts(bits.cast::<u32>(), count) }
        .iter()
        .map(|p| u8::try_from((p >> 8) & 0xFF).unwrap_or(0))
        .collect();
    let pixels = compose(&cover, width, height, ink);
    // SAFETY: the same `count` pixels, written back premultiplied.
    unsafe { std::ptr::copy_nonoverlapping(pixels.as_ptr(), bits.cast::<u32>(), count) };
    let at = place(monitor, width, height);
    let blend = BLENDFUNCTION {
        BlendOp: u8::try_from(AC_SRC_OVER).unwrap_or(0),
        BlendFlags: 0,
        SourceConstantAlpha: 255,
        AlphaFormat: u8::try_from(AC_SRC_ALPHA).unwrap_or(1),
    };
    // SAFETY: a layered window of this thread; every pointer is to a local that outlives it.
    let painted = unsafe {
        UpdateLayeredWindow(
            hwnd,
            None,
            Some(&POINT { x: at.x, y: at.y }),
            Some(&SIZE {
                cx: width,
                cy: height,
            }),
            Some(dc),
            Some(&POINT { x: 0, y: 0 }),
            COLORREF(0),
            Some(&blend),
            ULW_ALPHA,
        )
    };
    // SAFETY: puts the DC's bitmap back and releases the bitmap once.
    unsafe {
        SelectObject(dc, earlier);
        let _ = DeleteObject(HGDIOBJ(bitmap.0));
    }
    painted.map_err(|e| Error::os("UpdateLayeredWindow(keycast)", &e))?;
    // SAFETY: a window of this thread, raised and shown without activation.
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
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn named(key: &Key) -> String {
        match key.vk {
            0x11 | 0xA2 => "CTRL".into(),
            0x12 | 0xA4 => "ALT".into(),
            0x10 | 0xA0 => "MAYÚS".into(),
            0x2E => "SUPR".into(),
            0x20 => "ESPACIO".into(),
            0x0D => "ENTRAR".into(),
            vk => format!("K{vk:X}"),
        }
    }

    fn press(cast: &mut Cast, vk: u32, at: u64) -> Option<(String, Who)> {
        let key = |down| Key {
            vk,
            scan: 0,
            extended: false,
            down,
            who: Who::Person,
            at_ms: 0,
        };
        let line = cast.key(key(true), at, named);
        let _ = cast.key(key(false), at, named);
        line
    }

    fn hold(cast: &mut Cast, vk: u32, down: bool) {
        let key = Key {
            vk,
            scan: 0,
            extended: false,
            down,
            who: Who::Person,
            at_ms: 0,
        };
        assert_eq!(
            cast.key(key, 0, named),
            None,
            "a modifier alone shows nothing"
        );
    }

    #[test]
    fn a_combination_is_shown_by_name_in_order() {
        let mut cast = Cast::default();
        hold(&mut cast, 0xA4, true);
        hold(&mut cast, 0xA2, true);
        assert_eq!(
            press(&mut cast, 0x2E, 10),
            Some(("Ctrl + Alt + Supr".to_owned(), Who::Person))
        );
        hold(&mut cast, 0xA4, false);
        hold(&mut cast, 0xA2, false);
        assert_eq!(
            press(&mut cast, 0x0D, 20),
            Some(("Entrar".to_owned(), Who::Person))
        );
    }

    #[test]
    fn letters_gather_into_a_run_as_typed_and_a_pause_starts_another() {
        let mut cast = Cast::default();
        assert_eq!(press(&mut cast, 0x48, 0).unwrap().0, "h");
        hold(&mut cast, 0xA0, true);
        assert_eq!(
            press(&mut cast, 0x4F, 100).unwrap().0,
            "hO",
            "Shift gives the capital"
        );
        hold(&mut cast, 0xA0, false);
        assert_eq!(press(&mut cast, 0x20, 200).unwrap().0, "hO\u{2423}");
        assert_eq!(press(&mut cast, 0x31, 300).unwrap().0, "hO\u{2423}1");
        assert_eq!(
            press(&mut cast, 0x41, 300 + RUN_GAP_MS).unwrap().0,
            "hO\u{2423}1a",
            "the edge"
        );
        assert_eq!(
            press(&mut cast, 0x42, 301 + 2 * RUN_GAP_MS).unwrap().0,
            "b",
            "one past it"
        );
        assert_eq!(
            press(&mut cast, 0x20, 302 + 4 * RUN_GAP_MS).unwrap().0,
            "Espacio",
            "alone, a name"
        );
    }

    #[test]
    fn a_run_keeps_its_newest_characters_and_motus_keys_start_their_own() {
        let mut cast = Cast::default();
        for (i, vk) in (0x41..=0x5A).enumerate() {
            press(&mut cast, vk, i as u64);
        }
        let line = press(&mut cast, 0x41, 30).unwrap().0;
        assert_eq!(line.chars().count(), TYPED_MOST);
        assert!(line.ends_with("yza"), "{line}");
        let typed = |c: char| Key {
            vk: VK_PACKET,
            scan: c as u32,
            extended: false,
            down: true,
            who: Who::Motus,
            at_ms: 0,
        };
        assert_eq!(
            cast.key(typed('ñ'), 31, named),
            Some(("ñ".to_owned(), Who::Motus))
        );
        assert_eq!(
            cast.key(typed('\r'), 32, named),
            Some(("Ke7".to_owned(), Who::Motus)),
            "a control character is a key, not text"
        );
    }

    #[test]
    fn the_plate_is_rounded_and_the_ink_covers_it() {
        let (w, h) = (40, 20);
        let mut cover = vec![0u8; 800];
        cover[10 * 40 + 20] = 255;
        let px = compose(&cover, w, h, [255, 0, 0]);
        assert_eq!(px[0], 0, "a corner is outside the plate");
        let plate = px[10 * 40 + 5];
        assert_eq!(plate >> 24, 215);
        let ink = px[10 * 40 + 20];
        assert_eq!(ink >> 24, 255);
        assert_eq!((ink >> 16) & 0xFF, 255, "full red where the text covers");
        assert_eq!(ink & 0xFF, 0);
    }

    #[test]
    fn the_band_is_centred_five_percent_above_the_bottom() {
        let m = Rect {
            x: -1920,
            y: 0,
            width: 1920,
            height: 1080,
        };
        let at = place(m, 400, 60);
        assert_eq!(at.x, -1920 + 760);
        assert_eq!(at.y + at.height, 1080 - 54);
    }

    /// Codex on #269: a late key forgets the run, not the modifiers held.
    #[test]
    fn dropping_a_run_keeps_the_modifiers_held() {
        let mut cast = Cast::default();
        assert_eq!(press(&mut cast, 0x41, 0).unwrap().0, "a");
        hold(&mut cast, 0xA2, true);
        cast.drop_run();
        assert_eq!(press(&mut cast, 0x43, 10).unwrap().0, "Ctrl + K43");
    }

    #[test]
    fn titles_are_written_as_names() {
        assert_eq!(title("BLOQ MAYÚS"), "Bloq mayús");
        assert_eq!(title(""), "");
    }

    /// Windows names keys on this machine's keyboard: a space has a name.
    #[test]
    fn this_keyboard_names_the_space_bar() {
        let space = Key {
            vk: 0x20,
            scan: 0x39,
            extended: false,
            down: true,
            who: Who::Person,
            at_ms: 0,
        };
        assert!(!key_name(&space).starts_with('#'), "{}", key_name(&space));
    }
}
