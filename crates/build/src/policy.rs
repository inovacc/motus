//! Turns the resolved settings into a managed target directory and the environment handed to
//! Cargo.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

use crate::config::Settings;

/// The job count a run gets: the lower of what was asked for and the cap, the cap when nothing
/// was asked for, and never 0 (design goal G5: a machine never exceeds its own cap).
pub fn effective_jobs(request: Option<u32>, cap: u32) -> u32 {
    request.map_or(cap, |wanted| wanted.min(cap)).max(1)
}

/// Canonical form of a path for hashing and comparison. Windows verbatim prefixes (`\\?\`) are
/// stripped so the same directory always hashes the same.
pub fn normalize(p: &Path) -> PathBuf {
    let c = p.canonicalize().unwrap_or_else(|_| p.to_path_buf());
    let s = c.to_string_lossy();
    if let Some(rest) = s.strip_prefix(r"\\?\UNC\") {
        PathBuf::from(format!(r"\\{rest}"))
    } else if let Some(rest) = s.strip_prefix(r"\\?\") {
        PathBuf::from(rest)
    } else {
        c
    }
}

pub fn same_path(a: &Path, b: &Path) -> bool {
    normalize(a) == normalize(b)
}

/// Sixteen hex chars (64 bits) of SHA-256 over the normalized workspace path. The original cut
/// it to eight (32 bits), where two workspaces of one name could meet.
pub fn project_hash(workspace_root: &Path) -> String {
    let normalized = normalize(workspace_root);
    let digest = Sha256::digest(normalized.to_string_lossy().as_bytes());
    digest.iter().take(8).map(|b| format!("{b:02x}")).collect()
}

/// `<name>-<hash>`, where name is the workspace directory name reduced to `[A-Za-z0-9._-]` and
/// at most 40 chars.
pub fn project_dir_name(workspace_root: &Path) -> String {
    let raw = workspace_root
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let mut name: String = raw
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') {
                c
            } else {
                '_'
            }
        })
        .take(40)
        .collect();
    if name.is_empty() {
        name.push_str("project");
    }
    format!("{name}-{}", project_hash(workspace_root))
}

pub fn managed_target_dir(root: &Path, workspace_root: &Path) -> PathBuf {
    root.join(project_dir_name(workspace_root))
}

/// Whether the free space on the target root's volume allows a build. `free` is `None` when the
/// volume could not be asked; that does not refuse (a build that then fills the disk is Cargo's
/// error to report), the check only refuses on a number it has. The reason is one line.
///
/// Not in the original, which only showed free space in `doctor`: the refusal before Cargo
/// starts is the design's ("Failure modes", disk full on the target).
pub fn free_space_verdict(free: Option<u64>, min_free: u64, root: &Path) -> Result<(), String> {
    match free {
        Some(free) if free < min_free => Err(format!(
            "only {} free on the volume of {}, below the {} minimum (min_free_gb); \
             free some space or lower it in build.toml",
            crate::disk::human(free),
            root.display(),
            crate::disk::human(min_free),
        )),
        _ => Ok(()),
    }
}

/// The variables taken out of Cargo's environment, as the other half of [`build_env`]: when the
/// governor chose a target directory, an inherited `CARGO_BUILD_TARGET_DIR` or
/// `CARGO_BUILD_BUILD_DIR` would move the outputs elsewhere. With no target directory chosen
/// (no project found) nothing is removed.
pub fn env_to_remove(target_dir: Option<&Path>) -> Vec<String> {
    match target_dir {
        Some(_) => vec![
            "CARGO_BUILD_TARGET_DIR".to_string(),
            "CARGO_BUILD_BUILD_DIR".to_string(),
        ],
        None => Vec::new(),
    }
}

/// The environment the governor adds to the real Cargo invocation. `jobs` is the effective job
/// count ([`effective_jobs`]), not the cap.
///
/// Deviation: the original always set `RUSTC_WRAPPER`, empty when sccache was off, and added the
/// shared-cache variables of its swarm. sccache is not wired in this slice, so the wrapper is
/// cleared only when the setting turns sccache off; with it on and no program given, a wrapper
/// the shell already set is left alone. The shared-cache variables are not ported.
pub fn build_env(
    settings: &Settings,
    jobs: u32,
    target_dir: Option<&Path>,
    sccache: Option<&Path>,
) -> Vec<(String, OsString)> {
    let mut env = vec![(
        "CARGO_BUILD_JOBS".to_string(),
        OsString::from(jobs.to_string()),
    )];
    if let Some(d) = target_dir {
        env.push(("CARGO_TARGET_DIR".into(), d.as_os_str().to_owned()));
    }
    if !settings.incremental {
        env.push(("CARGO_INCREMENTAL".into(), OsString::from("0")));
    }
    // An empty value tells Cargo "no wrapper", which overrides a RUSTC_WRAPPER=sccache inherited
    // from the shell when sccache is off.
    match sccache {
        Some(s) => env.push(("RUSTC_WRAPPER".into(), s.as_os_str().to_owned())),
        None if !settings.sccache => env.push(("RUSTC_WRAPPER".into(), OsString::new())),
        None => {}
    }
    env
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings() -> Settings {
        Settings::defaults(Path::new("home"))
    }

    #[test]
    fn effective_jobs_is_the_lower_of_request_and_cap_and_never_zero() {
        assert_eq!(effective_jobs(None, 4), 4, "no request: the cap");
        assert_eq!(effective_jobs(Some(2), 4), 2, "a lower request is kept");
        assert_eq!(effective_jobs(Some(4), 4), 4);
        assert_eq!(
            effective_jobs(Some(64), 4),
            4,
            "a request never raises the cap"
        );
        assert_eq!(effective_jobs(Some(0), 4), 1, "never zero");
        assert_eq!(effective_jobs(None, 0), 1, "a cap of zero is still one job");
        assert_eq!(effective_jobs(Some(u32::MAX), u32::MAX), u32::MAX);
    }

    #[test]
    fn hash_is_stable_and_path_specific() {
        let tmp = tempfile::tempdir().unwrap();
        let a = tmp.path().join("alpha");
        let b = tmp.path().join("beta");
        std::fs::create_dir_all(&a).unwrap();
        std::fs::create_dir_all(&b).unwrap();
        assert_eq!(project_hash(&a), project_hash(&a));
        assert_ne!(project_hash(&a), project_hash(&b));
        assert_eq!(project_hash(&a).len(), 16);
        // A relative spelling of the same directory hashes the same.
        let rel = a.join("..").join("alpha");
        assert_eq!(project_hash(&a), project_hash(&rel));
    }

    #[test]
    fn dir_name_is_sanitized() {
        let ws = Path::new("/home/me/My Project (v2)");
        let name = project_dir_name(ws);
        assert!(name.starts_with("My_Project__v2_-"), "{name}");
        let dir = managed_target_dir(Path::new("/root"), ws);
        assert_eq!(dir.parent(), Some(Path::new("/root")));
    }

    #[test]
    fn env_follows_policy() {
        let mut c = settings();
        c.incremental = false;
        c.sccache = true;
        let env = build_env(
            &c,
            3,
            Some(Path::new("/t")),
            Some(Path::new("/bin/sccache")),
        );
        let get = |k: &str| env.iter().find(|(n, _)| n == k).map(|(_, v)| v.clone());
        assert_eq!(get("CARGO_BUILD_JOBS"), Some(OsString::from("3")));
        assert_eq!(get("CARGO_TARGET_DIR"), Some(OsString::from("/t")));
        assert_eq!(get("CARGO_INCREMENTAL"), Some(OsString::from("0")));
        assert_eq!(get("RUSTC_WRAPPER"), Some(OsString::from("/bin/sccache")));

        c.incremental = true;
        c.sccache = false;
        let env = build_env(&c, 3, None, None);
        assert_eq!(env.len(), 2, "jobs and an empty wrapper: {env:?}");
        let get = |k: &str| env.iter().find(|(n, _)| n == k).map(|(_, v)| v.clone());
        assert_eq!(
            get("RUSTC_WRAPPER"),
            Some(OsString::new()),
            "sccache off must clear an inherited wrapper"
        );

        c.sccache = true;
        let env = build_env(&c, 3, None, None);
        assert_eq!(env.len(), 1, "an inherited wrapper is left alone: {env:?}");
    }

    #[test]
    fn a_chosen_target_dir_removes_the_variables_that_would_move_it() {
        let removed = env_to_remove(Some(Path::new("/t")));
        assert!(removed.contains(&"CARGO_BUILD_TARGET_DIR".to_string()));
        assert!(removed.contains(&"CARGO_BUILD_BUILD_DIR".to_string()));
        assert!(env_to_remove(None).is_empty());
    }

    #[test]
    fn a_full_disk_refuses_and_an_unknown_one_does_not() {
        let root = Path::new("T:/targets");
        let gib = 1024 * 1024 * 1024;
        assert!(free_space_verdict(Some(10 * gib), 5 * gib, root).is_ok());
        assert!(free_space_verdict(Some(5 * gib), 5 * gib, root).is_ok());
        let why = free_space_verdict(Some(gib), 5 * gib, root).unwrap_err();
        assert!(why.contains("1.0 GB") && why.contains("5.0 GB"), "{why}");
        assert!(!why.contains('\n'), "one line");
        assert!(free_space_verdict(None, 5 * gib, root).is_ok());
    }
}
