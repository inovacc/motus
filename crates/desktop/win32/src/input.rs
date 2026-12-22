//! Synthetic input through `SendInput`. Every event sent here carries the OS "injected" flag,
//! which is how [`crate::activity`] tells it apart from the person's hardware.
//!
//! `SendInput` is subject to User Interface Privilege Isolation: input aimed at a window of a
//! higher integrity level (an elevated program, the UAC prompt) is dropped. Windows reports
//! that only as fewer events inserted, which these functions turn into an error.

use windows::Win32::Foundation::POINT;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyboardLayout, INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBD_EVENT_FLAGS, KEYBDINPUT,
    KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP, KEYEVENTF_UNICODE, MAPVK_VK_TO_CHAR, MAPVK_VK_TO_VSC,
    MOUSE_EVENT_FLAGS, MOUSEEVENTF_ABSOLUTE, MOUSEEVENTF_HWHEEL, MOUSEEVENTF_LEFTDOWN,
    MOUSEEVENTF_LEFTUP, MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP, MOUSEEVENTF_MOVE,
    MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP, MOUSEEVENTF_VIRTUALDESK, MOUSEEVENTF_WHEEL,
    MOUSEINPUT, MapVirtualKeyExW, MapVirtualKeyW, SendInput, VIRTUAL_KEY, VK_BACK, VK_RETURN,
    VK_TAB, VkKeyScanExW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetCursorPos, GetForegroundWindow, GetWindowThreadProcessId, SPI_GETMOUSEWHEELROUTING,
    SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SystemParametersInfoW,
};

use crate::{Error, Rect, virtual_screen};

/// A mouse button.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Button {
    Left,
    Right,
    Middle,
}

/// Whether a button or key goes down or comes up.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Press {
    Down,
    Up,
}

/// Where the pointer is now, in physical virtual-desktop pixels.
pub fn cursor_pos() -> Result<(i32, i32), Error> {
    let mut p = POINT::default();
    // SAFETY: `p` is a valid, writable POINT for the duration of the call.
    unsafe { GetCursorPos(&mut p) }.map_err(|e| Error::os("GetCursorPos", &e))?;
    Ok((p.x, p.y))
}

/// The absolute coordinate `SendInput` expects (0..=65535 over the virtual desktop) that lands
/// on pixel `offset` of an axis `extent` pixels long. Windows maps a normalized value `n` to the
/// pixel `floor(n * extent / 65536)`, so the smallest `n` reaching `offset` is the ceiling of
/// `offset * 65536 / extent`.
pub fn normalize(offset: i32, extent: i32) -> i32 {
    if extent <= 1 {
        return 0;
    }
    let offset = i64::from(offset.clamp(0, extent - 1));
    let extent = i64::from(extent);
    // The ceiling division stays below 65536 because offset < extent.
    let n = (offset * 65536 + extent - 1) / extent;
    i32::try_from(n.min(65535)).unwrap_or(65535)
}

/// Moves the pointer to `(x, y)`, clamped to the virtual desktop, and returns where it ended.
/// The absolute-coordinate mapping can round one pixel off, so the move is checked against
/// `GetCursorPos` and nudged up to three times.
pub fn move_to(x: i32, y: i32) -> Result<(i32, i32), Error> {
    let screen = virtual_screen();
    let (tx, ty) = clamp_into(&screen, x, y);
    let mut nx = normalize(tx - screen.x, screen.width);
    let mut ny = normalize(ty - screen.y, screen.height);
    let mut at = (i32::MIN, i32::MIN);
    for _ in 0..4 {
        send_mouse(
            nx,
            ny,
            0,
            MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK,
        )?;
        at = cursor_pos()?;
        if at == (tx, ty) {
            break;
        }
        nx = (nx + step_toward(at.0, tx, screen.width)).clamp(0, 65535);
        ny = (ny + step_toward(at.1, ty, screen.height)).clamp(0, 65535);
    }
    Ok(at)
}

fn step_toward(now: i32, want: i32, extent: i32) -> i32 {
    let per_pixel = (65536 / extent.max(1)).max(1);
    (want - now) * per_pixel
}

fn clamp_into(screen: &Rect, x: i32, y: i32) -> (i32, i32) {
    (
        x.clamp(screen.x, screen.x + screen.width - 1),
        y.clamp(screen.y, screen.y + screen.height - 1),
    )
}

/// Presses or releases a mouse button where the pointer is.
pub fn button(button: Button, press: Press) -> Result<(), Error> {
    let flags = match (button, press) {
        (Button::Left, Press::Down) => MOUSEEVENTF_LEFTDOWN,
        (Button::Left, Press::Up) => MOUSEEVENTF_LEFTUP,
        (Button::Right, Press::Down) => MOUSEEVENTF_RIGHTDOWN,
        (Button::Right, Press::Up) => MOUSEEVENTF_RIGHTUP,
        (Button::Middle, Press::Down) => MOUSEEVENTF_MIDDLEDOWN,
        (Button::Middle, Press::Up) => MOUSEEVENTF_MIDDLEUP,
    };
    send_mouse(0, 0, 0, flags)
}

/// One wheel movement where the pointer is: delta in wheel units (120 is one notch; positive
/// scrolls up, or right when horizontal).
pub fn wheel(delta: i32, horizontal: bool) -> Result<(), Error> {
    let flags = if horizontal {
        MOUSEEVENTF_HWHEEL
    } else {
        MOUSEEVENTF_WHEEL
    };
    // mouseData carries the signed delta in an unsigned field, as the API defines it.
    send_mouse(0, 0, delta as u32, flags)
}

/// Which window Windows gives the wheel to: a setting of the person (`MouseWheelRouting`), as
/// the Windows documentation names its values.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WheelRouting {
    /// 0: the window with the focus.
    Focus,
    /// 1: the hybrid; what it does is not established here.
    Hybrid,
    /// 2: the window under the pointer ("scroll inactive windows when I hover over them").
    MousePosition,
    /// Any other value, or a setting Windows did not give.
    Unknown(u32),
}

impl WheelRouting {
    /// The setting's value as Windows gives it.
    #[must_use]
    pub const fn from_raw(value: u32) -> Self {
        match value {
            0 => Self::Focus,
            1 => Self::Hybrid,
            2 => Self::MousePosition,
            other => Self::Unknown(other),
        }
    }
}

/// The person's wheel routing, read from the system now (`SPI_GETMOUSEWHEELROUTING`). A read
/// Windows refuses is `Unknown(u32::MAX)`.
#[must_use]
pub fn wheel_routing() -> WheelRouting {
    let mut value: u32 = u32::MAX;
    // SAFETY: `value` is a valid, writable u32 for the duration of the call, which is what
    // SPI_GETMOUSEWHEELROUTING writes through `pvParam`; no flag asks for a change.
    let read = unsafe {
        SystemParametersInfoW(
            SPI_GETMOUSEWHEELROUTING,
            0,
            Some((&raw mut value).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    };
    match read {
        Ok(()) => WheelRouting::from_raw(value),
        Err(_) => WheelRouting::Unknown(u32::MAX),
    }
}

/// What every input Motus puts in carries in `dwExtraInfo`, so its own keys are told from another
/// program's (the keys on screen, BACKLOG M-62; Codex on #269): "MOTU".
pub const MOTUS_INPUT: usize = 0x4D4F_5455;

fn send_mouse(dx: i32, dy: i32, data: u32, flags: MOUSE_EVENT_FLAGS) -> Result<(), Error> {
    let input = INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx,
                dy,
                mouseData: data,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: MOTUS_INPUT,
            },
        },
    };
    send(&[input])
}

/// Types one character as the keyboard would deliver it to the focused window. `'\n'` is the
/// Enter key and `'\t'` the Tab key; `'\r'` is skipped so `"\r\n"` makes one line break; every
/// other character goes as Unicode key events (two for characters outside the BMP).
pub fn type_char(c: char) -> Result<(), Error> {
    match c {
        '\r' => Ok(()),
        '\n' => tap_vk(VK_RETURN),
        '\t' => tap_vk(VK_TAB),
        _ => {
            let mut units = [0u16; 2];
            for &unit in c.encode_utf16(&mut units).iter() {
                send(&[
                    key_input(VIRTUAL_KEY(0), unit, KEYEVENTF_UNICODE),
                    key_input(VIRTUAL_KEY(0), unit, KEYEVENTF_UNICODE | KEYEVENTF_KEYUP),
                ])?;
            }
            Ok(())
        }
    }
}

/// Presses or releases a virtual key (`VK_*` code), with its scan code and, for the keys of
/// the navigation block and the right-hand modifiers, the extended flag a real keyboard sets.
pub fn key(vk: u16, press: Press) -> Result<(), Error> {
    let mut flags = match press {
        Press::Down => KEYBD_EVENT_FLAGS(0),
        Press::Up => KEYEVENTF_KEYUP,
    };
    if is_extended(vk) {
        flags |= KEYEVENTF_EXTENDEDKEY;
    }
    // SAFETY: a pure table lookup in the active keyboard layout.
    let scan = unsafe { MapVirtualKeyW(u32::from(vk), MAPVK_VK_TO_VSC) };
    send(&[key_input(
        VIRTUAL_KEY(vk),
        u16::try_from(scan).unwrap_or(0),
        flags,
    )])
}

/// Keys a real keyboard sends with the extended flag: Insert, Delete, Home, End, Page Up,
/// Page Down, the arrows, the right Ctrl/Alt, Num Lock, Print Screen, and the menu key.
fn is_extended(vk: u16) -> bool {
    matches!(
        vk,
        0x21..=0x28 | 0x2D | 0x2E | 0x2C | 0x90 | 0xA3 | 0xA5 | 0x5D
    )
}

fn tap_vk(vk: VIRTUAL_KEY) -> Result<(), Error> {
    send(&[
        key_input(vk, 0, KEYBD_EVENT_FLAGS(0)),
        key_input(vk, 0, KEYEVENTF_KEYUP),
    ])
}

fn key_input(vk: VIRTUAL_KEY, scan: u16, flags: KEYBD_EVENT_FLAGS) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk,
                wScan: scan,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: MOTUS_INPUT,
            },
        },
    }
}

fn send(inputs: &[INPUT]) -> Result<(), Error> {
    let size = i32::try_from(std::mem::size_of::<INPUT>()).unwrap_or(i32::MAX);
    // SAFETY: `inputs` is a valid slice of fully initialised INPUT structures and `size` is
    // their exact size, as SendInput requires.
    let sent = unsafe { SendInput(inputs, size) };
    if sent as usize == inputs.len() {
        Ok(())
    } else {
        Err(Error::new(
            "SendInput",
            format!(
                "{sent} of {} events inserted; Windows blocked the rest (a higher-integrity window, \
                 a secure desktop or a locked session)",
                inputs.len()
            ),
        ))
    }
}

/// Presses and releases Backspace (a real key, so the target edits as it would for a person).
pub fn backspace() -> Result<(), Error> {
    tap_vk(VK_BACK)
}

/// The virtual key that types `c` on the keyboard layout of the foreground window's thread, when
/// that layout types it with no shift, ctrl or alt; `None` when it needs one of them or the
/// layout has no key for it, or its key is a dead key there (it waits for the next key to
/// compose, Codex).
pub fn unshifted_vk_for_char(c: char) -> Option<u16> {
    let unit = u16::try_from(u32::from(c)).ok()?;
    // SAFETY: plain queries with no pointers kept; a null window yields thread 0, whose layout
    // query returns the calling thread's layout.
    let (scan, dead) = unsafe {
        let hwnd = GetForegroundWindow();
        let thread = if hwnd.is_invalid() {
            0
        } else {
            GetWindowThreadProcessId(hwnd, None)
        };
        let hkl = GetKeyboardLayout(thread);
        let scan = VkKeyScanExW(unit, hkl);
        let [vk, _] = scan.to_le_bytes();
        // The top bit of the character a key types marks a dead key.
        let dead = MapVirtualKeyExW(u32::from(vk), MAPVK_VK_TO_CHAR, Some(hkl)) & 0x8000_0000 != 0;
        (scan, dead)
    };
    if scan == -1 || dead {
        return None;
    }
    let [vk, shift] = scan.to_le_bytes();
    (shift == 0 && vk != 0).then_some(u16::from(vk))
}

/// The language id (low word of the HKL) of the keyboard layout active in the foreground
/// window's thread; 0 when there is no foreground window.
pub fn foreground_lang_id() -> u16 {
    // SAFETY: plain queries with no pointers kept; a null window yields thread 0, whose layout
    // query returns the calling thread's layout.
    unsafe {
        let hwnd = GetForegroundWindow();
        if hwnd.is_invalid() {
            return 0;
        }
        let thread = GetWindowThreadProcessId(hwnd, None);
        let hkl = GetKeyboardLayout(thread);
        (hkl.0 as usize & 0xFFFF) as u16
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Windows maps `n` to `floor(n * extent / 65536)`; every pixel must round-trip.
    #[test]
    fn normalize_round_trips_every_pixel() {
        for extent in [1, 2, 800, 1366, 1920, 2560, 3840, 5760, 7680] {
            for offset in 0..extent {
                let n = normalize(offset, extent);
                assert!(
                    (0..=65535).contains(&n),
                    "extent {extent} offset {offset}: {n}"
                );
                if extent > 1 {
                    let back = (i64::from(n) * i64::from(extent)) / 65536;
                    assert_eq!(back, i64::from(offset), "extent {extent} offset {offset}");
                }
            }
        }
    }

    /// M-106: the three values Windows documents, and anything else kept as it came.
    #[test]
    fn a_wheel_routing_value_is_named_or_kept_as_unknown() {
        assert_eq!(WheelRouting::from_raw(0), WheelRouting::Focus);
        assert_eq!(WheelRouting::from_raw(1), WheelRouting::Hybrid);
        assert_eq!(WheelRouting::from_raw(2), WheelRouting::MousePosition);
        assert_eq!(WheelRouting::from_raw(3), WheelRouting::Unknown(3));
        assert_eq!(
            WheelRouting::from_raw(u32::MAX),
            WheelRouting::Unknown(u32::MAX)
        );
    }

    #[test]
    fn normalize_clamps_outside_the_axis() {
        assert_eq!(normalize(-5, 1920), 0);
        assert_eq!(normalize(5000, 1920), normalize(1919, 1920));
    }

    #[test]
    fn clamp_keeps_points_on_the_desktop() {
        let screen = Rect {
            x: -1920,
            y: 0,
            width: 3840,
            height: 1080,
        };
        assert_eq!(clamp_into(&screen, -5000, -10), (-1920, 0));
        assert_eq!(clamp_into(&screen, 5000, 5000), (1919, 1079));
        assert_eq!(clamp_into(&screen, 10, 10), (10, 10));
    }
}
