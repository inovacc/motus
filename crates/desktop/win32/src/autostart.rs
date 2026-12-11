//! Starting Motus when the person signs in: one value under the user's `Run` key
//! (`HKCU\Software\Microsoft\Windows\CurrentVersion\Run`), which Windows reads at sign-in. No
//! administrator rights, nothing outside the current user.

use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS, WIN32_ERROR};
use windows::Win32::System::Registry::{
    HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_SZ, RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW,
};
use windows::core::HSTRING;

use crate::Error;

/// The key Windows reads at sign-in, under `HKEY_CURRENT_USER`.
pub const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
/// The name of Motus's value under it.
pub const VALUE: &str = "Motus";

fn failed(op: &'static str, code: WIN32_ERROR) -> Error {
    Error::os(op, &windows::core::Error::from(code.to_hresult()))
}

/// Sets `value` under `HKEY_CURRENT_USER\<key>` to `command`, creating the key when needed.
pub fn set(key: &str, value: &str, command: &str) -> Result<(), Error> {
    let wide: Vec<u16> = command.encode_utf16().chain(Some(0)).collect();
    let bytes = u32::try_from(wide.len() * 2)
        .map_err(|_| Error::new("RegSetKeyValueW", "command too long"))?;
    // SAFETY: the key and value names are NUL-terminated HSTRINGs alive for the call; `wide`
    // holds `bytes` bytes of a NUL-terminated UTF-16 string, as REG_SZ requires.
    let code = unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            &HSTRING::from(key),
            &HSTRING::from(value),
            REG_SZ.0,
            Some(wide.as_ptr().cast()),
            bytes,
        )
    };
    if code == ERROR_SUCCESS {
        Ok(())
    } else {
        Err(failed("RegSetKeyValueW", code))
    }
}

/// The command `value` under `HKEY_CURRENT_USER\<key>` holds; `None` when there is none.
pub fn get(key: &str, value: &str) -> Result<Option<String>, Error> {
    let (key, value) = (HSTRING::from(key), HSTRING::from(value));
    let mut bytes = 0u32;
    // SAFETY: a size query: no buffer, `bytes` receives the size the value needs.
    let code = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            &key,
            &value,
            RRF_RT_REG_SZ,
            None,
            None,
            Some(&mut bytes),
        )
    };
    if code == ERROR_FILE_NOT_FOUND {
        return Ok(None);
    }
    if code != ERROR_SUCCESS {
        return Err(failed("RegGetValueW", code));
    }
    let mut wide = vec![0u16; (bytes as usize).div_ceil(2)];
    // SAFETY: `wide` holds at least `bytes` bytes, the size the query above reported.
    let code = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            &key,
            &value,
            RRF_RT_REG_SZ,
            None,
            Some(wide.as_mut_ptr().cast()),
            Some(&mut bytes),
        )
    };
    if code == ERROR_FILE_NOT_FOUND {
        return Ok(None);
    }
    if code != ERROR_SUCCESS {
        return Err(failed("RegGetValueW", code));
    }
    let end = wide.iter().position(|&u| u == 0).unwrap_or(wide.len());
    Ok(Some(String::from_utf16_lossy(&wide[..end])))
}

/// Removes `value` under `HKEY_CURRENT_USER\<key>`; true when there was one.
pub fn remove(key: &str, value: &str) -> Result<bool, Error> {
    // SAFETY: the key and value names are NUL-terminated HSTRINGs alive for the call.
    let code = unsafe {
        RegDeleteKeyValueW(
            HKEY_CURRENT_USER,
            &HSTRING::from(key),
            &HSTRING::from(value),
        )
    };
    match code {
        ERROR_SUCCESS => Ok(true),
        ERROR_FILE_NOT_FOUND => Ok(false),
        other => Err(failed("RegDeleteKeyValueW", other)),
    }
}

/// The command Windows runs at sign-in for the program at `exe`: `"<exe>" run`.
pub fn command_for(exe: &std::path::Path) -> String {
    format!("\"{}\" run", exe.display())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_value_is_set_read_and_removed_under_a_key_of_the_test_only() {
        // A key of its own, never the Run key: a test that stopped half way starts nothing.
        let key = format!(r"Software\Inovacc\MotusTest-{}", std::process::id());
        assert_eq!(get(&key, VALUE).expect("read"), None);
        assert!(!remove(&key, VALUE).expect("nothing to remove"));
        let command = command_for(std::path::Path::new(r"C:\Program Files\Motus é\motus.exe"));
        assert_eq!(command, "\"C:\\Program Files\\Motus é\\motus.exe\" run");
        set(&key, VALUE, &command).expect("set");
        assert_eq!(
            get(&key, VALUE).expect("read").as_deref(),
            Some(command.as_str())
        );
        set(&key, VALUE, "\"C:\\other.exe\" run").expect("set again");
        assert_eq!(
            get(&key, VALUE).expect("read").as_deref(),
            Some("\"C:\\other.exe\" run")
        );
        assert!(remove(&key, VALUE).expect("removed"));
        assert_eq!(get(&key, VALUE).expect("read"), None);
        // The empty key the test made is left out of the way under Software\Inovacc.
        let _ = std::process::Command::new("reg")
            .args(["delete", &format!(r"HKCU\{key}"), "/f"])
            .output();
    }
}
