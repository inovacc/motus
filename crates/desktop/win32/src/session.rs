//! Whether the desktop receiving input is the user's ordinary one.

use windows::Win32::Foundation::HANDLE;
use windows::Win32::System::RemoteDesktop::{
    WTS_CURRENT_SERVER_HANDLE, WTS_CURRENT_SESSION, WTSFreeMemory, WTSINFOEXW,
    WTSQuerySessionInformationW, WTSSessionInfoEx,
};
use windows::Win32::System::StationsAndDesktops::{
    CloseDesktop, DESKTOP_CONTROL_FLAGS, DESKTOP_READOBJECTS, GetUserObjectInformationW,
    OpenInputDesktop, UOI_NAME,
};
use windows::core::PWSTR;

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

/// Whether this process's own session is the one in front of the person.
///
/// Measured 2026-11-19: with the session locked (`LogonUI.exe` running), [`input_desktop`] still
/// read "Default", so the desktop name is not a lock signal. The session's own state is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionPresence {
    /// Connected to a console or remote display and not locked.
    Present,
    /// The lock screen is up.
    Locked,
    /// Not the active session: disconnected (Remote Desktop closed) or switched away from.
    Away,
    /// The query failed or Windows did not say; callers fall back to [`input_desktop`].
    Unknown,
}

/// Reads a session's presence from its WTS connect state and its lock flag. Pure.
///
/// `connect_state` is `WTS_CONNECTSTATE_CLASS` (0 is `WTSActive`); `session_flags` is
/// `WTSINFOEX_LEVEL1.SessionFlags` (0 is `WTS_SESSIONSTATE_LOCK`, 1 is `WTS_SESSIONSTATE_UNLOCK`,
/// `0xFFFFFFFF` is unknown).
pub fn classify_session(connect_state: i32, session_flags: i32) -> SessionPresence {
    const ACTIVE: i32 = 0;
    const LOCK: i32 = 0;
    const UNLOCK: i32 = 1;
    if connect_state != ACTIVE {
        return SessionPresence::Away;
    }
    match session_flags {
        LOCK => SessionPresence::Locked,
        UNLOCK => SessionPresence::Present,
        _ => SessionPresence::Unknown,
    }
}

/// Reads this session's presence through `WTSQuerySessionInformationW(WTSSessionInfoEx)`.
pub fn session_presence() -> SessionPresence {
    let mut buf = PWSTR::null();
    let mut bytes = 0u32;
    // SAFETY: the current server and session are the documented sentinels; `buf` and `bytes`
    // are valid out-pointers. On success Windows owns a buffer that is freed below.
    let queried = unsafe {
        WTSQuerySessionInformationW(
            Some(WTS_CURRENT_SERVER_HANDLE),
            WTS_CURRENT_SESSION,
            WTSSessionInfoEx,
            &mut buf,
            &mut bytes,
        )
    };
    if queried.is_err() || buf.is_null() {
        return SessionPresence::Unknown;
    }
    let wanted = std::mem::size_of::<WTSINFOEXW>();
    let presence = if usize::try_from(bytes).is_ok_and(|n| n >= wanted) {
        // SAFETY: Windows returned at least `size_of::<WTSINFOEXW>()` bytes at `buf`; the
        // buffer is not guaranteed to be aligned for the struct, so it is read unaligned.
        let info = unsafe { buf.0.cast::<WTSINFOEXW>().read_unaligned() };
        if info.Level == 1 {
            // SAFETY: `Level == 1` says the union holds the level 1 variant.
            let l1 = unsafe { info.Data.WTSInfoExLevel1 };
            classify_session(l1.SessionState.0, l1.SessionFlags)
        } else {
            SessionPresence::Unknown
        }
    } else {
        SessionPresence::Unknown
    };
    // SAFETY: freeing the buffer Windows allocated for the query above, once.
    unsafe { WTSFreeMemory(buf.0.cast()) };
    presence
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_lock_flag_and_connect_state_are_read_as_documented() {
        assert_eq!(classify_session(0, 1), SessionPresence::Present);
        assert_eq!(classify_session(0, 0), SessionPresence::Locked);
        assert_eq!(classify_session(0, -1), SessionPresence::Unknown);
        // Disconnected (4) or connected-but-not-active (1) sessions are not ours, locked or not.
        assert_eq!(classify_session(4, 1), SessionPresence::Away);
        assert_eq!(classify_session(4, 0), SessionPresence::Away);
        assert_eq!(classify_session(1, -1), SessionPresence::Away);
    }

    #[test]
    fn asking_windows_does_not_panic() {
        // The answer depends on the machine (a locked CI session is legitimate): only the call.
        let _ = session_presence();
    }
}
