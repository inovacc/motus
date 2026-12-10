//! Encrypted, short-lived previews for action-specific approval requests.
//!
//! The operation database, notices, reports and step history keep only the payload digest.
//! This separate DPAPI-protected file exists only so the local operator can inspect the exact
//! pending arguments on demand with `motus approvals show`.

use std::path::{Path, PathBuf};

use serde_json::Value;

const ENTROPY: &[u8] = b"motus-approval-preview-v1";
const MAX_PREVIEW_BYTES: usize = 16 * 1024;

fn path(home: &Path, id: &str) -> Result<PathBuf, String> {
    if id.is_empty()
        || id.len() > 64
        || !id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
    {
        return Err("approval id has an invalid shape".into());
    }
    Ok(home.join("approval-previews").join(format!("{id}.dpapi")))
}

pub(crate) fn save(home: &Path, id: &str, payload: &Value) -> Result<(), String> {
    let path = path(home, id)?;
    let plain = serde_json::to_vec(payload).map_err(|error| error.to_string())?;
    if plain.len() > MAX_PREVIEW_BYTES {
        return Err("approval preview exceeds 16 KiB".into());
    }
    let sealed = win32::dpapi::protect(&plain, ENTROPY).map_err(|error| error.to_string())?;
    let directory = path
        .parent()
        .ok_or_else(|| "approval preview has no parent folder".to_owned())?;
    std::fs::create_dir_all(directory).map_err(|error| error.to_string())?;
    if path.exists() {
        return Err("approval preview already exists".into());
    }
    let temporary = path.with_extension("dpapi.new");
    if let Err(error) = std::fs::write(&temporary, sealed) {
        let _ = std::fs::remove_file(&temporary);
        return Err(error.to_string());
    }
    std::fs::rename(&temporary, &path).map_err(|error| {
        let _ = std::fs::remove_file(&temporary);
        error.to_string()
    })
}

pub(crate) fn read(home: &Path, id: &str) -> Result<Value, String> {
    let path = path(home, id)?;
    let sealed = std::fs::read(&path).map_err(|error| error.to_string())?;
    if sealed.len() > MAX_PREVIEW_BYTES * 2 {
        return Err("approval preview file exceeds its size limit".into());
    }
    let plain = win32::dpapi::unprotect(&sealed, ENTROPY).map_err(|error| error.to_string())?;
    if plain.len() > MAX_PREVIEW_BYTES {
        return Err("decrypted approval preview exceeds 16 KiB".into());
    }
    serde_json::from_slice(&plain).map_err(|error| error.to_string())
}

pub(crate) fn remove(home: &Path, id: &str) {
    if let Ok(path) = path(home, id) {
        let _ = std::fs::remove_file(path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn previews_are_encrypted_and_scoped_to_one_approval_id() {
        let home = std::env::temp_dir().join(format!(
            "motus-approval-preview-{}",
            crate::desktop::new_id()
        ));
        let payload = serde_json::json!({
            "tool": "keyboard_type_text",
            "arguments": { "text": "private proposed text" }
        });
        save(&home, "abc123ef", &payload).expect("save encrypted preview");
        let file = path(&home, "abc123ef").expect("preview path");
        let sealed = std::fs::read(&file).expect("read ciphertext");
        assert!(!sealed.windows(7).any(|part| part == b"private"));
        assert_eq!(read(&home, "abc123ef").expect("decrypt preview"), payload);
        assert!(read(&home, "abc123ee").is_err());
        remove(&home, "abc123ef");
        assert!(!file.exists());
        let _ = std::fs::remove_dir_all(home);
    }

    #[test]
    fn preview_ids_cannot_escape_their_directory() {
        let home = std::env::temp_dir();
        assert!(path(&home, "..\\outside").is_err());
        assert!(path(&home, "").is_err());
    }
}
