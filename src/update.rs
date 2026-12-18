//! Updating Motus from its published releases (BACKLOG M-47; operator, 2026-12-11: "right click on
//! the tray, check for updates … just press update and it brings the update"). The source today is
//! the GitHub releases of `inovacc/motus`; each carries `motus.exe` and `motus.exe.sha256`.
//!
//! The running program cannot be overwritten on Windows, but it can be renamed: the new file is
//! downloaded beside it, checked against the published SHA-256, the running file is renamed aside
//! (`motus.exe.<version>.bak`) and the new one takes its name. `motus restart`, started from the
//! new file, then asks the running Motus to quit over its control pipe and starts in its place.

use std::path::{Path, PathBuf};

/// The latest release of Motus.
pub const LATEST: &str = "https://api.github.com/repos/inovacc/motus/releases/latest";
/// The most a downloaded program may weigh: the 0.2 builds are about 22 MB.
const MOST_BYTES: u64 = 200 * 1024 * 1024;

/// A version as `major.minor.patch`, from a tag such as `v0.2.1` or `0.2.1`. Anything else, a
/// pre-release suffix included, is not a version here.
pub fn version_of(tag: &str) -> Option<(u64, u64, u64)> {
    let text = tag.strip_prefix('v').unwrap_or(tag);
    let mut parts = text.split('.');
    let mut next = || -> Option<u64> {
        let part = parts.next()?;
        if part.is_empty() || !part.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        part.parse().ok()
    };
    let version = (next()?, next()?, next()?);
    parts.next().is_none().then_some(version)
}

/// A version without its candidate suffix: `0.3.5-rc.1` is `0.3.5`.
pub fn without_suffix(version: &str) -> &str {
    version.split('-').next().unwrap_or(version)
}

/// This program's version. A candidate (`0.3.5-rc.1`) counts as the version it is a candidate
/// of, so it is never offered an older release as an update.
pub fn current() -> (u64, u64, u64) {
    version_of(without_suffix(env!("CARGO_PKG_VERSION"))).unwrap_or((0, 0, 0))
}

/// The SHA-256 a `.sha256` file publishes: its first word, 64 hexadecimal characters.
pub fn published_sha(text: &str) -> Option<String> {
    let word = text.split_whitespace().next()?.to_ascii_lowercase();
    (word.len() == 64 && word.bytes().all(|b| b.is_ascii_hexdigit())).then_some(word)
}

/// The SHA-256 of `bytes`, in lower-case hexadecimal.
pub fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::Digest as _;
    sha2::Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// A release that is newer than this program.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Release {
    pub tag: String,
    pub exe_url: String,
    pub sum_url: String,
}

/// What a check found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Checked {
    /// The latest release is this version or older; its tag.
    UpToDate(String),
    Newer(Release),
}

/// Reads a release's JSON (the GitHub API's shape): its tag and the two files.
pub fn read_release(json: &serde_json::Value) -> Result<(String, Release), String> {
    let tag = json
        .get("tag_name")
        .and_then(serde_json::Value::as_str)
        .ok_or("the release has no tag")?
        .to_owned();
    let asset = |name: &str| {
        json.get("assets")
            .and_then(serde_json::Value::as_array)
            .and_then(|assets| {
                assets
                    .iter()
                    .find(|a| a.get("name").and_then(serde_json::Value::as_str) == Some(name))
            })
            .and_then(|a| a.get("browser_download_url"))
            .and_then(serde_json::Value::as_str)
            .filter(|url| url.starts_with("https://"))
            .map(str::to_owned)
            .ok_or_else(|| format!("release {tag} has no {name}"))
    };
    let release = Release {
        tag: tag.clone(),
        exe_url: asset("motus.exe")?,
        sum_url: asset("motus.exe.sha256")?,
    };
    Ok((tag, release))
}

/// Compares the latest release with `current`.
pub fn compare(json: &serde_json::Value, current: (u64, u64, u64)) -> Result<Checked, String> {
    let (tag, release) = read_release(json)?;
    let latest = version_of(&tag).ok_or_else(|| format!("the tag {tag} is not a version"))?;
    Ok(if latest > current {
        Checked::Newer(release)
    } else {
        Checked::UpToDate(tag)
    })
}

fn get(client: &reqwest::blocking::Client, url: &str) -> Result<Vec<u8>, String> {
    let mut response = client
        .get(url)
        .header(
            "Accept",
            "application/vnd.github+json, application/octet-stream",
        )
        .send()
        .map_err(|e| format!("{url}: {}", e.without_url()))?;
    if !response.status().is_success() {
        return Err(format!("{url}: HTTP {}", response.status().as_u16()));
    }
    let mut bytes = Vec::new();
    use std::io::Read as _;
    let read = (&mut response)
        .take(MOST_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| format!("{url}: {e}"))?;
    if u64::try_from(read).unwrap_or(u64::MAX) > MOST_BYTES {
        return Err(format!("{url}: more than {MOST_BYTES} bytes"));
    }
    Ok(bytes)
}

/// Asks the release source whether a newer Motus exists.
pub fn check() -> Result<Checked, String> {
    let client = crate::ai::download_client()?;
    let body = get(&client, LATEST)?;
    let json: serde_json::Value =
        serde_json::from_slice(&body).map_err(|_| "the release answer is not JSON".to_owned())?;
    compare(&json, current())
}

/// Downloads `release`, checks it against its published SHA-256 and puts it in place of the
/// program at `exe`, which keeps running under its new name. Returns that name.
pub fn install(release: &Release, exe: &Path) -> Result<PathBuf, String> {
    let client = crate::ai::download_client()?;
    let sum = get(&client, &release.sum_url)?;
    let published = published_sha(&String::from_utf8_lossy(&sum))
        .ok_or("the published SHA-256 is not a SHA-256")?;
    let program = get(&client, &release.exe_url)?;
    let actual = sha256_hex(&program);
    if actual != published {
        return Err(format!(
            "the download does not match its published SHA-256 ({actual} against {published}); nothing was changed"
        ));
    }
    let incoming = exe.with_extension("exe.download");
    if let Err(e) = std::fs::write(&incoming, &program) {
        // A write that failed half way leaves nothing behind.
        let _ = std::fs::remove_file(&incoming);
        return Err(format!("{}: {e}", incoming.display()));
    }
    swap(exe, &incoming, &aside_name(exe))
}

/// Where the running program goes: `motus.exe.<version>.bak` beside it, with a number when that
/// name is taken.
pub fn aside_name(exe: &Path) -> PathBuf {
    let (major, minor, patch) = current();
    let name = exe
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "motus.exe".into());
    let base = format!("{name}.{major}.{minor}.{patch}.bak");
    let mut aside = exe.with_file_name(&base);
    let mut n = 1u32;
    while aside.exists() && n < 1000 {
        aside = exe.with_file_name(format!("{base}.{n}"));
        n += 1;
    }
    aside
}

/// Renames `exe` to `aside` and `incoming` to `exe`. When the second rename fails, the first is
/// undone, so `exe` always names a program.
pub fn swap(exe: &Path, incoming: &Path, aside: &Path) -> Result<PathBuf, String> {
    std::fs::rename(exe, aside).map_err(|e| {
        let _ = std::fs::remove_file(incoming);
        format!("{} could not be moved aside: {e}", exe.display())
    })?;
    if let Err(e) = std::fs::rename(incoming, exe) {
        let _ = std::fs::remove_file(incoming);
        return Err(match std::fs::rename(aside, exe) {
            Ok(()) => format!(
                "the new program could not take the name {}: {e}; the previous one is back",
                exe.display()
            ),
            // Neither name holds a program at `exe`: the person is told where it is.
            Err(back) => format!(
                "the new program could not take the name {}: {e}, and the previous one could not be put back ({back}): it is at {}; rename it to {}",
                exe.display(),
                aside.display(),
                exe.display()
            ),
        });
    }
    Ok(aside.to_path_buf())
}

/// Starts `motus restart` from the program at `exe`, on its own: it asks the running Motus to
/// quit and starts in its place.
/// This process's standard handles are the caller's (a terminal, or the pipes of a program that
/// reads the output): they are not passed on. Windows starts a program with every inheritable
/// handle, and the `motus run` that `motus restart` starts lives on, so a caller reading this
/// output through a pipe would never see it end (BUG-048). `control::start_host` does the same.
/// It also leaves this process's job when the job allows it: PowerShell's `Start-Process -Wait` waits for
/// every process of its job, and the Motus that `motus restart` starts lives on. Windows refuses
/// `CREATE_BREAKAWAY_FROM_JOB` with "access denied" when the job does not allow it; it then starts inside.
pub fn restart_from(exe: &Path) -> std::io::Result<()> {
    use std::os::windows::process::CommandExt as _;
    const DETACHED_PROCESS: u32 = 0x0000_0008;
    const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
    const CREATE_BREAKAWAY_FROM_JOB: u32 = 0x0100_0000;
    const ERROR_ACCESS_DENIED: i32 = 5;
    let _ = win32::handle::not_inherited(&std::io::stdin());
    let _ = win32::handle::not_inherited(&std::io::stdout());
    let _ = win32::handle::not_inherited(&std::io::stderr());
    let spawn = |flags: u32| {
        std::process::Command::new(exe)
            .arg("restart")
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .creation_flags(flags)
            .spawn()
            .map(|_| ())
    };
    let flags = DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP;
    match spawn(flags | CREATE_BREAKAWAY_FROM_JOB) {
        Err(e) if e.raw_os_error() == Some(ERROR_ACCESS_DENIED) => spawn(flags),
        started => started,
    }
}

/// The whole update: check, install over the running program, restart. What the person is told,
/// and whether it is a warning.
pub fn update_now() -> (String, bool) {
    let release = match check() {
        Ok(Checked::UpToDate(tag)) => {
            return (format!("Motus is up to date ({tag})."), false);
        }
        Ok(Checked::Newer(release)) => release,
        Err(e) => return (format!("Could not check for an update: {e}"), true),
    };
    let exe = match std::env::current_exe() {
        Ok(exe) => exe,
        Err(e) => {
            return (
                format!("Where this program is could not be found: {e}"),
                true,
            );
        }
    };
    if let Err(e) = install(&release, &exe) {
        return (format!("Could not install {}: {e}", release.tag), true);
    }
    match restart_from(&exe) {
        Ok(()) => (
            format!("Motus {} installed; restarting now.", release.tag),
            false,
        ),
        Err(e) => (
            format!(
                "Motus {} installed, but it could not restart ({e}): quit Motus and open it again.",
                release.tag
            ),
            true,
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_version_is_three_numbers_with_an_optional_v() {
        assert_eq!(version_of("v0.2.1"), Some((0, 2, 1)));
        assert_eq!(version_of("10.20.30"), Some((10, 20, 30)));
        for bad in [
            "",
            "v",
            ".",
            "v0.2",
            "v0.2.1.4",
            "v0.2.1-rc1",
            "v0..1",
            "v-1.2.3",
            "v+1.2.3",
            "v0.2.x",
            "vv0.2.1",
        ] {
            assert_eq!(version_of(bad), None, "{bad:?}");
        }
        assert_eq!(
            version_of("v18446744073709551615.0.0"),
            Some((u64::MAX, 0, 0))
        );
        assert_eq!(
            version_of("v18446744073709551616.0.0"),
            None,
            "one past u64"
        );
        assert_eq!(
            version_of(without_suffix(env!("CARGO_PKG_VERSION"))),
            Some(current())
        );
        assert_ne!(current(), (0, 0, 0), "this program's version is read");
        assert_eq!(without_suffix("0.3.5-rc.1"), "0.3.5");
        assert_eq!(without_suffix("0.3.5"), "0.3.5");
        assert_eq!(
            version_of("v0.3.5-rc.1"),
            None,
            "a tag with a suffix is not a release"
        );
    }

    #[test]
    fn a_published_sha_is_the_first_word_of_64_hex() {
        let sha = "992533b26866f0741d5730cfc590a61991451ecbd76e7f8161a52fc17031f926";
        assert_eq!(
            published_sha(&format!("{sha}  motus.exe\n")).as_deref(),
            Some(sha)
        );
        assert_eq!(published_sha(&sha.to_uppercase()).as_deref(), Some(sha));
        assert_eq!(published_sha(""), None);
        assert_eq!(published_sha(&sha[1..]), None, "63 characters");
        assert_eq!(published_sha(&format!("{sha}0")), None, "65 characters");
        assert_eq!(published_sha(&format!("{}g", &sha[1..])), None);
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    fn release(tag: &str) -> serde_json::Value {
        json!({
            "tag_name": tag,
            "assets": [
                { "name": "motus.exe", "browser_download_url": "https://example.test/motus.exe" },
                { "name": "motus.exe.sha256", "browser_download_url": "https://example.test/motus.exe.sha256" },
            ]
        })
    }

    #[test]
    fn only_a_higher_version_is_newer() {
        let now = (0, 2, 1);
        assert!(matches!(
            compare(&release("v0.2.2"), now),
            Ok(Checked::Newer(_))
        ));
        assert!(matches!(
            compare(&release("v0.3.0"), now),
            Ok(Checked::Newer(_))
        ));
        assert_eq!(
            compare(&release("v0.2.1"), now),
            Ok(Checked::UpToDate("v0.2.1".into()))
        );
        assert_eq!(
            compare(&release("v0.2.0"), now),
            Ok(Checked::UpToDate("v0.2.0".into()))
        );
        assert!(compare(&release("nightly"), now).is_err());
        let mut plain = release("v9.0.0");
        plain["assets"][0]["browser_download_url"] = json!("http://example.test/motus.exe");
        assert!(
            compare(&plain, now).is_err(),
            "a program over plain HTTP is not taken"
        );
        assert!(compare(&json!({ "tag_name": "v9.0.0", "assets": [] }), now).is_err());
        assert!(compare(&json!({}), now).is_err());
    }

    #[test]
    fn the_swap_leaves_the_new_program_at_the_name_and_the_old_aside() {
        let dir = std::env::temp_dir().join(format!("motus-update-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("dir");
        let exe = dir.join("motus.exe");
        let incoming = dir.join("motus.exe.download");
        std::fs::write(&exe, b"old").expect("old");
        std::fs::write(&incoming, b"new").expect("new");
        let aside = aside_name(&exe);
        assert_eq!(aside.parent(), exe.parent());
        assert!(aside.to_string_lossy().ends_with(".bak"));
        assert_eq!(swap(&exe, &incoming, &aside), Ok(aside.clone()));
        assert_eq!(std::fs::read(&exe).expect("exe"), b"new");
        assert_eq!(std::fs::read(&aside).expect("aside"), b"old");
        assert!(!incoming.exists());
        // A second update finds the first `.bak` taken and picks another name.
        assert_ne!(aside_name(&exe), aside);
        // No incoming file: the program stays where it was.
        let missing = dir.join("absent.download");
        let again = aside_name(&exe);
        assert!(swap(&exe, &missing, &again).is_err());
        assert_eq!(std::fs::read(&exe).expect("exe kept"), b"new");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
