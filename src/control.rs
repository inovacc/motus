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

/// `\\.\pipe\motus-control-<sid>`; with a `MOTUS_HOME`, `-<16 hex digits of FNV-1a 64 of the
/// folder's path as given>` after it.
pub(crate) fn pipe_name(sid: &str, home: Option<&OsStr>) -> String {
    let mut name = format!(r"\\.\pipe\motus-control-{sid}");
    if let Some(home) = home {
        name.push_str(&format!(
            "-{:016x}",
            fnv1a(home.to_string_lossy().as_bytes())
        ));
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
        let a = pipe_name(SID, Some(OsStr::new(r"C:\tmp\a")));
        let b = pipe_name(SID, Some(OsStr::new(r"C:\tmp\b")));
        assert!(a.starts_with(&pipe_name(SID, None)));
        assert_ne!(a, b);
        assert_ne!(a, pipe_name(SID, None));
        assert_eq!(a, pipe_name(SID, Some(OsStr::new(r"C:\tmp\a"))));
        let suffix = a.rsplit('-').next().expect("suffix");
        assert_eq!(suffix.len(), 16);
        assert!(suffix.bytes().all(|b| b.is_ascii_hexdigit()));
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
