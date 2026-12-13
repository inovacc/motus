//! Whether the desktop receiving input is the user's ordinary one.

use windows::Win32::Foundation::{CloseHandle, HANDLE, HLOCAL, LocalFree};
use windows::Win32::Security::Authorization::ConvertSidToStringSidW;
use windows::Win32::Security::{
    EqualSid, GetSidSubAuthority, GetSidSubAuthorityCount, GetTokenInformation, PSID,
    TOKEN_MANDATORY_LABEL, TOKEN_QUERY, TOKEN_USER, TokenIntegrityLevel, TokenUser,
};
use windows::Win32::System::StationsAndDesktops::{
    CloseDesktop, DESKTOP_CONTROL_FLAGS, DESKTOP_READOBJECTS, GetUserObjectInformationW,
    OpenInputDesktop, UOI_NAME,
};
use windows::Win32::System::Threading::{
    GetCurrentProcess, OpenProcess, OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION,
};

use crate::Error;

/// A handle that is closed when it goes out of scope.
pub(crate) struct Owned(pub(crate) HANDLE);

impl Drop for Owned {
    fn drop(&mut self) {
        // SAFETY: the handle was opened by this crate and is closed once, here.
        let _ = unsafe { CloseHandle(self.0) };
    }
}

/// The user of a process token: the `TOKEN_USER` block Windows filled in, whose SID points
/// inside the same block. Kept as `u64`s so the block is aligned for its pointer.
pub(crate) struct UserSid {
    block: Vec<u64>,
}

impl UserSid {
    /// The user of `token`, which must have been opened with `TOKEN_QUERY`.
    fn of_token(token: HANDLE) -> Result<Self, Error> {
        let mut needed = 0u32;
        // SAFETY: a size query: no buffer is given, `needed` is a valid u32. The call is
        // expected to fail with "insufficient buffer" and fill `needed`.
        let _ = unsafe { GetTokenInformation(token, TokenUser, None, 0, &mut needed) };
        if needed == 0 {
            return Err(Error::new("GetTokenInformation", "no size for the user"));
        }
        let mut block = vec![0u64; (needed as usize).div_ceil(8)];
        // SAFETY: `block` is writable for at least `needed` bytes and aligned to 8.
        unsafe {
            GetTokenInformation(
                token,
                TokenUser,
                Some(block.as_mut_ptr().cast()),
                needed,
                &mut needed,
            )
        }
        .map_err(|e| Error::os("GetTokenInformation", &e))?;
        Ok(Self { block })
    }

    /// The user of the process `process` (a handle that allows querying its token).
    pub(crate) fn of_process(process: HANDLE) -> Result<Self, Error> {
        let mut token = HANDLE::default();
        // SAFETY: `token` is a valid out-pointer; the handle it receives is closed by `Owned`.
        unsafe { OpenProcessToken(process, TOKEN_QUERY, &mut token) }
            .map_err(|e| Error::os("OpenProcessToken", &e))?;
        let token = Owned(token);
        Self::of_token(token.0)
    }

    /// The user this process runs as.
    pub(crate) fn of_self() -> Result<Self, Error> {
        // SAFETY: the pseudo-handle of the current process needs no closing.
        Self::of_process(unsafe { GetCurrentProcess() })
    }

    pub(crate) fn psid(&self) -> PSID {
        // SAFETY: `block` holds a `TOKEN_USER` written by `GetTokenInformation`, aligned to 8
        // and alive as long as `self`.
        unsafe { (*self.block.as_ptr().cast::<TOKEN_USER>()).User.Sid }
    }

    /// Whether both are the same user.
    pub(crate) fn same_as(&self, other: &Self) -> bool {
        // SAFETY: both SIDs point into live `TOKEN_USER` blocks filled by Windows.
        unsafe { EqualSid(self.psid(), other.psid()) }.is_ok()
    }
}

/// The integrity level of the process `process` (a handle that allows querying its token): the
/// last sub-authority of the token's mandatory label SID (0x1000 low, 0x2000 medium, 0x3000
/// high, 0x4000 system).
pub(crate) fn integrity_of_process(process: HANDLE) -> Result<u32, Error> {
    let mut token = HANDLE::default();
    // SAFETY: `token` is a valid out-pointer; the handle it receives is closed by `Owned`.
    unsafe { OpenProcessToken(process, TOKEN_QUERY, &mut token) }
        .map_err(|e| Error::os("OpenProcessToken", &e))?;
    let token = Owned(token);
    let mut needed = 0u32;
    // SAFETY: a size query: no buffer is given, `needed` is a valid u32. The call is expected to
    // fail with "insufficient buffer" and fill `needed`.
    let _ = unsafe { GetTokenInformation(token.0, TokenIntegrityLevel, None, 0, &mut needed) };
    if needed == 0 {
        return Err(Error::new(
            "GetTokenInformation",
            "no size for the integrity level",
        ));
    }
    let mut block = vec![0u64; (needed as usize).div_ceil(8)];
    // SAFETY: `block` is writable for at least `needed` bytes and aligned to 8.
    unsafe {
        GetTokenInformation(
            token.0,
            TokenIntegrityLevel,
            Some(block.as_mut_ptr().cast()),
            needed,
            &mut needed,
        )
    }
    .map_err(|e| Error::os("GetTokenInformation", &e))?;
    // SAFETY: `block` holds a `TOKEN_MANDATORY_LABEL` written by `GetTokenInformation`, aligned
    // to 8 and alive for this function; its SID points inside the same block.
    let sid = unsafe { (*block.as_ptr().cast::<TOKEN_MANDATORY_LABEL>()).Label.Sid };
    // SAFETY: `sid` is a valid SID inside `block`; the count pointer it returns is valid for a
    // read while `block` lives.
    let count = unsafe { *GetSidSubAuthorityCount(sid) };
    if count == 0 {
        return Err(Error::new(
            "GetSidSubAuthorityCount",
            "the integrity label has no sub-authority",
        ));
    }
    // SAFETY: `count - 1` is below the sub-authority count just read, so the pointer is valid
    // for a read while `block` lives.
    Ok(unsafe { *GetSidSubAuthority(sid, u32::from(count) - 1) })
}

/// The integrity level of this process.
pub(crate) fn integrity_of_self() -> Result<u32, Error> {
    // SAFETY: the pseudo-handle of the current process needs no closing.
    integrity_of_process(unsafe { GetCurrentProcess() })
}

/// The integrity level of the process `pid`. `Err` when the process cannot be opened or its token
/// cannot be read, which Windows does for a process at a higher level than this one: a caller
/// that compares levels treats `Err` as higher.
pub fn integrity_of_pid(pid: u32) -> Result<u32, Error> {
    // SAFETY: opens a handle with the least access that allows reading the token; closed by
    // `Owned`.
    let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }
        .map_err(|e| Error::os("OpenProcess", &e))?;
    let process = Owned(process);
    integrity_of_process(process.0)
}

/// The integrity level of this process (0x2000 medium, 0x3000 high).
pub fn own_integrity() -> Result<u32, Error> {
    integrity_of_self()
}

/// The user this process runs as, as the text form of its SID (`S-1-5-21-...`).
pub fn user_sid() -> Result<String, Error> {
    let me = UserSid::of_self()?;
    let mut text = windows::core::PWSTR::null();
    // SAFETY: the SID is valid for the call; `text` receives a LocalAlloc string freed below.
    unsafe { ConvertSidToStringSidW(me.psid(), &mut text) }
        .map_err(|e| Error::os("ConvertSidToStringSidW", &e))?;
    // SAFETY: on success `text` is a NUL-terminated wide string; it is copied before the one
    // LocalFree.
    let out = unsafe {
        let s = text.to_string();
        let _ = LocalFree(Some(HLOCAL(text.0.cast())));
        s
    };
    out.map_err(|_| Error::new("ConvertSidToStringSidW", "the SID text is not valid"))
}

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
    /// Input goes to another desktop, or to one that cannot be opened, while Windows says the
    /// session is not locked: a prompt on the secure desktop (UAC consent), which only the person
    /// answers (BUG-150). Holds the desktop's name, or `unavailable`.
    Secure(String),
}

/// What a desktop that is not the user's means, given Windows' own lock flag (BUG-150): with the
/// session not locked it is a prompt on the secure desktop; locked, or unreadable, it stays what
/// it was (fail closed as a lock).
pub fn with_lock_flag(desktop: InputDesktop, locked: Option<bool>) -> InputDesktop {
    match (desktop, locked) {
        (InputDesktop::Other(name), Some(false)) => InputDesktop::Secure(name),
        (InputDesktop::Unavailable, Some(false)) => InputDesktop::Secure("unavailable".into()),
        (other, _) => other,
    }
}

/// Reads which desktop is receiving input now; a desktop that is not the user's while the session
/// is not locked is [`InputDesktop::Secure`] (BUG-150).
pub fn input_desktop() -> InputDesktop {
    match read_input_desktop() {
        InputDesktop::Interactive => InputDesktop::Interactive,
        other => with_lock_flag(other, session_locked()),
    }
}

/// The input desktop as its name and the lock flag of the Default desktop read it.
fn read_input_desktop() -> InputDesktop {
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
    if !name.eq_ignore_ascii_case("Default") {
        return InputDesktop::Other(name);
    }
    // On Windows 11 the lock screen (LockApp) runs on the Default desktop, so the name alone
    // says nothing while the session is locked: Windows' own session flag is asked too.
    // An unreadable flag counts as not interactive (fail closed), like an input desktop that
    // cannot be opened. (Windows 7 and Server 2008 R2 report the flag inverted; Motus targets
    // Windows 10 and 11.)
    match session_locked() {
        Some(false) => InputDesktop::Interactive,
        Some(true) => InputDesktop::Other(LOCKED.into()),
        None => InputDesktop::Unavailable,
    }
}

/// The name [`input_desktop`] gives the Default desktop while the session is locked.
pub const LOCKED: &str = "Default (session locked)";

/// Whether Windows says this session is locked (`WTSSessionInfoEx`, `SessionFlags`).
/// `None` when it cannot be read.
pub fn session_locked() -> Option<bool> {
    use windows::Win32::System::RemoteDesktop::{
        WTS_CURRENT_SERVER_HANDLE, WTS_CURRENT_SESSION, WTS_SESSIONSTATE_LOCK, WTSFreeMemory,
        WTSINFOEXW, WTSQuerySessionInformationW, WTSSessionInfoEx,
    };
    use windows::core::PWSTR;
    let mut buf = PWSTR::null();
    let mut bytes = 0u32;
    // SAFETY: the out-pointers are valid locals; on success Windows allocates `buf`, which is
    // freed below with WTSFreeMemory, once.
    unsafe {
        WTSQuerySessionInformationW(
            Some(WTS_CURRENT_SERVER_HANDLE),
            WTS_CURRENT_SESSION,
            WTSSessionInfoEx,
            &mut buf,
            &mut bytes,
        )
    }
    .ok()?;
    if buf.is_null() {
        return None;
    }
    let size_ok = usize::try_from(bytes).is_ok_and(|b| b >= std::mem::size_of::<WTSINFOEXW>());
    // SAFETY: Windows returned at least `bytes` bytes holding a WTSINFOEXW (checked above);
    // Level 1 is the only level, and its union member is read only when Level says so.
    let flags = size_ok
        .then(|| unsafe {
            let info = &*(buf.0 as *const WTSINFOEXW);
            if info.Level == 1 {
                Some(info.Data.WTSInfoExLevel1.SessionFlags)
            } else {
                None
            }
        })
        .flatten();
    // SAFETY: `buf` was allocated by WTSQuerySessionInformationW and is freed once.
    unsafe { WTSFreeMemory(buf.0.cast()) };
    flags
        .and_then(|f| u32::try_from(f).ok())
        .map(|f| f == WTS_SESSIONSTATE_LOCK)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Reads Windows' session flag (it sends nothing and shows nothing). Run with the session
    /// locked, it must print `locked=Some(true)`; that is the check of the lock reading.
    #[test]
    fn the_session_lock_flag_can_be_read() {
        let locked = session_locked();
        println!("locked={locked:?} input_desktop={:?}", input_desktop());
        assert!(locked.is_some(), "WTSSessionInfoEx could not be read");
    }

    /// BUG-150, planchet's area 9 A (233efd80): the UAC consent prompt on the secure desktop was
    /// read as a lock. Another desktop with the session not locked is a secure prompt; locked or
    /// unreadable stays a lock (fail closed).
    #[test]
    fn another_desktop_with_the_session_not_locked_is_a_secure_prompt() {
        let other = || InputDesktop::Other("Winlogon".into());
        assert_eq!(
            with_lock_flag(other(), Some(false)),
            InputDesktop::Secure("Winlogon".into())
        );
        assert_eq!(
            with_lock_flag(InputDesktop::Unavailable, Some(false)),
            InputDesktop::Secure("unavailable".into())
        );
        assert_eq!(with_lock_flag(other(), Some(true)), other());
        assert_eq!(with_lock_flag(other(), None), other());
        assert_eq!(
            with_lock_flag(InputDesktop::Unavailable, None),
            InputDesktop::Unavailable
        );
        assert_eq!(
            with_lock_flag(InputDesktop::Interactive, Some(false)),
            InputDesktop::Interactive
        );
    }

    #[test]
    fn the_user_sid_is_a_sid_and_the_same_every_time() {
        let sid = user_sid().expect("the user's SID");
        assert!(sid.starts_with("S-1-"), "{sid}");
        assert_eq!(sid, user_sid().expect("again"));
    }

    #[test]
    fn this_process_has_a_known_integrity_level() {
        let level = integrity_of_self().expect("the integrity level");
        assert!(level >= 0x1000, "{level:#x}");
        assert_eq!(level, integrity_of_self().expect("again"));
    }

    #[test]
    fn this_process_is_the_same_user_as_itself() {
        let a = UserSid::of_self().expect("a");
        let b = UserSid::of_self().expect("b");
        assert!(a.same_as(&b));
    }
}
