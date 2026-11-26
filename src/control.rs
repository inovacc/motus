//! The name of the control pipe. The pipe itself is the program's (`motus run` serves it,
//! `motus mcp stdio` connects to it); the rule for its name is here, so both sides and the
//! engine's tests agree on it.

use std::ffi::OsStr;

/// FNV-1a, 64 bits.
fn fnv1a(bytes: &[u8]) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for byte in bytes {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

/// A folder path in the one spelling the pipe name is made from: lower case, `\` for `/`, no
/// verbatim `\\?\` prefix and no trailing separator, so two spellings of one folder agree.
fn normalized(path: &str) -> String {
    let lower = path.to_lowercase().replace('/', r"\");
    let bare = lower.strip_prefix(r"\\?\").unwrap_or(&lower);
    bare.trim_end_matches('\\').to_owned()
}

/// The text a `MOTUS_HOME` folder is named by: its canonical path when the folder exists, else
/// the path as given. Not yet normalized: [`pipe_name`] does that.
pub(crate) fn resolved_home(home: &OsStr) -> String {
    std::fs::canonicalize(home)
        .unwrap_or_else(|_| home.into())
        .to_string_lossy()
        .into_owned()
}

/// `\\.\pipe\motus-control-<sid>`; with a resolved `MOTUS_HOME` path, `-<16 hex digits of FNV-1a
/// 64 of its normalized spelling>` after it.
pub(crate) fn pipe_name(sid: &str, home: Option<&str>) -> String {
    let mut name = format!(r"\\.\pipe\motus-control-{sid}");
    if let Some(home) = home {
        name.push_str(&format!("-{:016x}", fnv1a(normalized(home).as_bytes())));
    }
    name
}

#[cfg(test)]
mod tests {
    use super::*;

    const SID: &str = "S-1-5-21-1-2-3-1001";

    #[test]
    fn the_name_is_the_users_and_a_sandbox_gets_a_suffix_of_its_own() {
        assert_eq!(
            pipe_name(SID, None),
            r"\\.\pipe\motus-control-S-1-5-21-1-2-3-1001"
        );
        let a = pipe_name(SID, Some(r"C:\tmp\a"));
        let b = pipe_name(SID, Some(r"C:\tmp\b"));
        assert!(a.starts_with(&pipe_name(SID, None)));
        assert_ne!(a, b);
        assert_ne!(a, pipe_name(SID, None));
        assert_eq!(a, pipe_name(SID, Some(r"C:\tmp\a")));
        let suffix = a.rsplit('-').next().expect("suffix");
        assert_eq!(suffix.len(), 16);
        assert!(suffix.bytes().all(|b| b.is_ascii_hexdigit()));
    }

    #[test]
    fn case_slash_direction_and_a_trailing_separator_do_not_change_the_name() {
        let base = pipe_name(SID, Some(r"C:\Tmp\Sandbox"));
        for spelling in [
            r"c:\tmp\sandbox",
            "C:/Tmp/Sandbox",
            r"C:\Tmp\Sandbox\",
            "C:/Tmp/Sandbox/",
        ] {
            assert_eq!(pipe_name(SID, Some(spelling)), base, "{spelling}");
        }
        assert_ne!(pipe_name(SID, Some(r"C:\Tmp\Other")), base);
    }

    #[test]
    fn an_existing_folder_reached_through_a_dot_segment_has_the_same_name() {
        let folder = std::env::temp_dir().join(format!("motus-pipe-name-{}", std::process::id()));
        std::fs::create_dir_all(&folder).expect("a temp folder");
        let plain = pipe_name(SID, Some(&resolved_home(folder.as_os_str())));
        let dotted = pipe_name(SID, Some(&resolved_home(folder.join(".").as_os_str())));
        let _ = std::fs::remove_dir(&folder);
        assert_eq!(plain, dotted);
    }

    #[test]
    fn a_folder_that_does_not_exist_is_named_by_the_path_as_given() {
        let gone = std::env::temp_dir().join("motus-pipe-name-absent-folder");
        assert_eq!(resolved_home(gone.as_os_str()), gone.to_string_lossy());
    }

    #[test]
    fn the_hash_is_fnv1a_64() {
        // The published test vectors of FNV-1a 64.
        assert_eq!(fnv1a(b""), 0xcbf2_9ce4_8422_2325);
        assert_eq!(fnv1a(b"a"), 0xaf63_dc4c_8601_ec8c);
        assert_eq!(fnv1a(b"foobar"), 0x8594_4171_f739_67e8);
    }

    #[test]
    fn the_real_name_names_this_user() {
        let name = crate::control_pipe_name().expect("a name");
        let sid = win32::session::user_sid().expect("sid");
        assert!(name.contains(&sid), "{name}");
    }
}
