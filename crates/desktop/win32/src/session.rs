//! Whether the desktop receiving input is the user's ordinary one.

use windows::Win32::Foundation::HANDLE;
use windows::Win32::System::StationsAndDesktops::{
    CloseDesktop, DESKTOP_CONTROL_FLAGS, DESKTOP_READOBJECTS, GetUserObjectInformationW,
    OpenInputDesktop, UOI_NAME,
};

/// What desktop currently receives keyboard and mouse input.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InputDesktop {
    /// The user's interactive desktop ("Default"): input may be sent.
    Interactive,
    /// Another desktop is active (for example "Winlogon" while locked, or a UAC prompt).
    Other(String),
    /// The input desktop could not be opened: Windows denies it to a normal user while the
    /// session is locked or on the secure desktop.
    Unavailable,
}

/// Reads which desktop is receiving input now.
pub fn input_desktop() -> InputDesktop {
    // SAFETY: requesting read access only; the handle is closed below.
    let desk =
        match unsafe { OpenInputDesktop(DESKTOP_CONTROL_FLAGS(0), false, DESKTOP_READOBJECTS) } {
            Ok(d) => d,
            Err(_) => return InputDesktop::Unavailable,
        };
    let mut buf = [0u16; 64];
    let mut needed = 0u32;
    let size = u32::try_from(std::mem::size_of_val(&buf)).unwrap_or(0);
    // SAFETY: `buf` is writable for `size` bytes; `needed` is a valid u32.
    let read = unsafe {
        GetUserObjectInformationW(
            HANDLE(desk.0),
            UOI_NAME,
            Some(buf.as_mut_ptr().cast()),
            size,
            Some(&mut needed),
        )
    };
    // SAFETY: closing the handle opened above, once.
    let _ = unsafe { CloseDesktop(desk) };
    if read.is_err() {
        return InputDesktop::Unavailable;
    }
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    let name = String::from_utf16_lossy(&buf[..len]);
    if name.eq_ignore_ascii_case("Default") {
        InputDesktop::Interactive
    } else {
        InputDesktop::Other(name)
    }
}
