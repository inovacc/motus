//! What Motus asks or tells the person with Windows' own dialogs when it has no console: a
//! secret typed into the credential dialog, a message box, and letting go of a console that was
//! opened only for this process (a double click on the executable).

use windows::Win32::Foundation::{ERROR_CANCELLED, ERROR_SUCCESS};
use windows::Win32::Security::Credentials::{
    CREDUI_FLAGS_ALWAYS_SHOW_UI, CREDUI_FLAGS_DO_NOT_PERSIST, CREDUI_FLAGS_EXCLUDE_CERTIFICATES,
    CREDUI_FLAGS_GENERIC_CREDENTIALS, CREDUI_FLAGS_KEEP_USERNAME, CREDUI_INFOW,
    CredUIPromptForCredentialsW,
};
use windows::Win32::System::Console::{FreeConsole, GetConsoleProcessList};
use windows::Win32::UI::WindowsAndMessaging::{
    MB_ICONINFORMATION, MB_ICONWARNING, MB_OK, MB_SETFOREGROUND, MessageBoxW,
};
use windows::core::PCWSTR;

use crate::Error;

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

/// Asks the person for a secret in Windows' credential dialog, where what is typed is masked.
/// `name` fills the user field, which cannot be changed. `None` when the person cancelled. The
/// secret is returned as bytes and the dialog's buffer is wiped; nothing is kept by Windows.
pub fn ask_secret(caption: &str, message: &str, name: &str) -> Result<Option<Vec<u8>>, Error> {
    let (caption, message) = (wide(caption), wide(message));
    let info = CREDUI_INFOW {
        cbSize: u32::try_from(std::mem::size_of::<CREDUI_INFOW>()).unwrap_or(0),
        pszCaptionText: PCWSTR(caption.as_ptr()),
        pszMessageText: PCWSTR(message.as_ptr()),
        ..Default::default()
    };
    let mut user = [0u16; 64];
    for (slot, unit) in user.iter_mut().zip(name.encode_utf16().take(63)) {
        *slot = unit;
    }
    let mut secret = [0u16; 257];
    let flags = CREDUI_FLAGS_GENERIC_CREDENTIALS
        | CREDUI_FLAGS_ALWAYS_SHOW_UI
        | CREDUI_FLAGS_DO_NOT_PERSIST
        | CREDUI_FLAGS_KEEP_USERNAME
        | CREDUI_FLAGS_EXCLUDE_CERTIFICATES;
    // SAFETY: every pointer is to a live buffer of this frame; the dialog writes at most the
    // lengths of the two slices.
    let answer = unsafe {
        CredUIPromptForCredentialsW(
            Some(&raw const info),
            PCWSTR(caption.as_ptr()),
            None,
            0,
            &mut user,
            &mut secret,
            None,
            flags,
        )
    };
    let typed: String =
        String::from_utf16_lossy(&secret[..secret.iter().position(|unit| *unit == 0).unwrap_or(0)]);
    secret.fill(0);
    if answer == ERROR_CANCELLED {
        return Ok(None);
    }
    if answer != ERROR_SUCCESS {
        return Err(Error::new(
            "CredUIPromptForCredentialsW",
            format!("error {}", answer.0),
        ));
    }
    Ok(Some(typed.into_bytes()))
}

/// A message box with one button. `warning` picks the icon.
pub fn tell(title: &str, text: &str, warning: bool) {
    let (title, text) = (wide(title), wide(text));
    let icon = if warning {
        MB_ICONWARNING
    } else {
        MB_ICONINFORMATION
    };
    // SAFETY: both strings live until the call returns.
    unsafe {
        let _ = MessageBoxW(
            None,
            PCWSTR(text.as_ptr()),
            PCWSTR(title.as_ptr()),
            MB_OK | icon | MB_SETFOREGROUND,
        );
    }
}

/// Lets go of the console when it was opened only for this process, as a double click on the
/// executable does. True when it did; a console shared with a shell is kept.
pub fn leave_own_console() -> bool {
    let mut processes = [0u32; 4];
    // SAFETY: the list is a live buffer; FreeConsole takes no argument.
    unsafe { GetConsoleProcessList(&mut processes) == 1 && FreeConsole().is_ok() }
}
