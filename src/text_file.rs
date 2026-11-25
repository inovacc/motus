//! A text file read to be typed (`keyboard_type_file`): Motus reads the file and types its text
//! through the same action as `keyboard_type_text`. The text goes only to the keyboard; reports,
//! the journal and the step history carry the path, the size and the character count, never
//! the content.

use std::path::{Path, PathBuf};

use serde_json::{Value, json};

/// Largest file typed in one call. At a human rhythm 64 KiB is already hours of typing.
pub const MAX_FILE_BYTES: u64 = 64 * 1024;

/// The text to type and the size of the file it came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextFile {
    pub text: String,
    pub bytes: u64,
}

/// Reads `path` on a blocking thread (a slow share must not stall the runtime).
pub async fn read_async(path: PathBuf) -> Result<TextFile, String> {
    tokio::task::spawn_blocking(move || read(&path))
        .await
        .map_err(|e| format!("read the file: {e}"))?
}

/// Reads an absolute path to a regular UTF-8 text file of at most [`MAX_FILE_BYTES`].
pub fn read(path: &Path) -> Result<TextFile, String> {
    if !path.is_absolute() {
        return Err(format!(
            "the path must be absolute (Motus does not share the caller's working directory): {}",
            path.display()
        ));
    }
    let meta = std::fs::metadata(path).map_err(|e| format!("{}: {e}", path.display()))?;
    if !meta.is_file() {
        return Err(format!("{} is not a regular file", path.display()));
    }
    if meta.len() > MAX_FILE_BYTES {
        return Err(format!(
            "{} holds {} bytes; at most {MAX_FILE_BYTES} are typed in one call",
            path.display(),
            meta.len()
        ));
    }
    let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    if bytes.len() as u64 > MAX_FILE_BYTES {
        return Err(format!(
            "{} grew to {} bytes while it was read; at most {MAX_FILE_BYTES} are typed in one call",
            path.display(),
            bytes.len()
        ));
    }
    let size = bytes.len() as u64;
    let text = normalize(&bytes).map_err(|why| format!("{}: {why}", path.display()))?;
    Ok(TextFile { text, bytes: size })
}

/// The file's bytes as the text to type: UTF-8 without a byte-order mark, line breaks as `\n`
/// (Enter), tabs kept (Tab). Any other control character means it is not a text file; the
/// error names the character's code and position, never the surrounding text.
pub fn normalize(bytes: &[u8]) -> Result<String, String> {
    let text = std::str::from_utf8(bytes).map_err(|e| {
        format!(
            "not UTF-8 text (invalid byte at offset {})",
            e.valid_up_to()
        )
    })?;
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    if let Some((i, c)) = text
        .chars()
        .enumerate()
        .find(|(_, c)| c.is_control() && *c != '\n' && *c != '\t')
    {
        return Err(format!(
            "control character U+{:04X} at character {i}: not a text file",
            c as u32
        ));
    }
    if text.is_empty() {
        return Err("the file is empty".into());
    }
    Ok(text)
}

/// The answer when the file cannot be typed: nothing was sent.
pub fn refused(why: String) -> Value {
    json!({
        "action": "keyboard_type_file",
        "status": "refused",
        "detail": why,
    })
}

/// Adds to a typing report which file the text came from.
pub fn annotate(mut report: Value, path: &Path, bytes: u64) -> Value {
    if let Value::Object(map) = &mut report {
        map.insert(
            "source_file".into(),
            json!({
                "path": path.display().to_string(),
                "bytes": bytes,
                "content_recorded": false,
            }),
        );
    }
    report
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn line_breaks_become_enter_and_tabs_stay() {
        assert_eq!(normalize(b"a\r\nb\rc\nd\te").unwrap(), "a\nb\nc\nd\te");
    }

    #[test]
    fn a_byte_order_mark_is_not_typed() {
        assert_eq!(normalize("\u{feff}olá".as_bytes()).unwrap(), "olá");
    }

    #[test]
    fn binary_and_empty_files_are_refused() {
        assert!(
            normalize(&[0x66, 0xff, 0x66])
                .unwrap_err()
                .contains("not UTF-8")
        );
        let nul = normalize(b"ab\0cd").unwrap_err();
        assert!(nul.contains("U+0000 at character 2"), "{nul}");
        assert!(normalize(b"\x1b[31m").unwrap_err().contains("U+001B"));
        assert_eq!(normalize(b"").unwrap_err(), "the file is empty");
        assert_eq!(
            normalize("\u{feff}".as_bytes()).unwrap_err(),
            "the file is empty"
        );
    }

    #[test]
    fn a_refusal_never_quotes_the_content() {
        let why = normalize(b"secret-value\0").unwrap_err();
        assert!(!why.contains("secret"), "{why}");
    }

    #[test]
    fn a_relative_path_is_refused() {
        let why = read(Path::new("notes.txt")).unwrap_err();
        assert!(why.contains("must be absolute"), "{why}");
    }

    #[test]
    fn reads_a_file_and_refuses_one_too_large_or_a_folder() {
        let dir = std::env::temp_dir().join(format!("motus-text-file-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let ok = dir.join("ok.txt");
        std::fs::write(&ok, "line 1\r\nline 2\n").unwrap();
        assert_eq!(
            read(&ok).unwrap(),
            TextFile {
                text: "line 1\nline 2\n".into(),
                bytes: 15
            }
        );
        let big = dir.join("big.txt");
        std::fs::write(&big, vec![b'a'; MAX_FILE_BYTES as usize + 1]).unwrap();
        assert!(read(&big).unwrap_err().contains("at most 65536"));
        assert!(read(&dir).unwrap_err().contains("not a regular file"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_report_names_the_file_without_its_content() {
        let report = annotate(
            json!({"action": "keyboard_type_text", "status": "completed"}),
            Path::new(r"C:\notes\a.txt"),
            12,
        );
        assert_eq!(report["source_file"]["path"], r"C:\notes\a.txt");
        assert_eq!(report["source_file"]["bytes"], 12);
        assert_eq!(report["source_file"]["content_recorded"], false);
        assert_eq!(report["status"], "completed");
    }
}
