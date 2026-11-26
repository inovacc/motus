//! Locating and running the real Cargo, and reading the arguments a run passes to it.
//!
//! Left out of this port, because only cleanup, doctor and the remote run use them: the
//! dependency `Graph`, `workspace_packages`, `built_packages`, `profile_dir` and the other
//! argument readers.

use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};

use anyhow::{Context, Result, bail};

/// Resolve `real_cargo` (a name on PATH or a path) and refuse to run Motus itself.
///
/// Deviation: the original looked a bare name up with the `which` package; here it is a search
/// of `PATH` in [`find_on_path`].
pub fn locate(real_cargo: &str) -> Result<PathBuf> {
    let as_path = Path::new(real_cargo);
    let resolved = if as_path.components().count() > 1 {
        if !as_path.is_file() {
            bail!("real cargo not found at {}", as_path.display());
        }
        as_path.to_path_buf()
    } else {
        find_on_path(real_cargo).with_context(|| {
            format!(
                "'{real_cargo}' not found on PATH; set `cargo` in build.toml or MOTUS_BUILD_CARGO"
            )
        })?
    };
    if let Ok(me) = std::env::current_exe()
        && crate::policy::same_path(&me, &resolved)
    {
        bail!(
            "real cargo resolves to motus itself ({}); point `cargo` in build.toml or MOTUS_BUILD_CARGO at the real cargo",
            resolved.display()
        );
    }
    Ok(resolved)
}

/// The first file called `name` on `PATH`: the name as given when it has an extension, else
/// with `.exe`, `.cmd` and `.bat` tried in that order.
pub fn find_on_path(name: &str) -> Option<PathBuf> {
    find_in(name, &std::env::var_os("PATH")?)
}

/// [`find_on_path`] over the list of directories `path` (separated as `PATH` is).
pub fn find_in(name: &str, path: &OsStr) -> Option<PathBuf> {
    let candidates: Vec<String> = if Path::new(name).extension().is_some() {
        vec![name.to_string()]
    } else {
        ["exe", "cmd", "bat"]
            .iter()
            .map(|ext| format!("{name}.{ext}"))
            .collect()
    };
    std::env::split_paths(path)
        .flat_map(|dir| candidates.iter().map(move |c| dir.join(c)))
        .find(|p| p.is_file())
}

/// First line of `<bin> --version`, if it runs.
pub fn version(bin: &Path) -> Option<String> {
    let out = Command::new(bin)
        .arg("--version")
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .next()
        .map(|l| l.trim().to_string())
}

fn command(bin: &Path, args: &[OsString], env: &[(String, OsString)]) -> Command {
    let mut c = Command::new(bin);
    c.args(args)
        .envs(env.iter().map(|(k, v)| (k.as_str(), v.as_os_str())));
    c
}

/// Run Cargo with inherited stdio so its output streams live, and wait for it.
pub fn run(bin: &Path, args: &[OsString], env: &[(String, OsString)]) -> Result<ExitStatus> {
    command(bin, args, env)
        .status()
        .with_context(|| format!("running {}", bin.display()))
}

/// Start Cargo as [`run`] does but do not wait, so the caller can end its process tree
/// ([`crate::proc::kill_tree`]) on Ctrl+C.
///
/// Deviation: not in the original, which waited inside `run` and let the console deliver Ctrl+C
/// to Cargo; the design has Motus end the tree itself.
pub fn spawn(bin: &Path, args: &[OsString], env: &[(String, OsString)]) -> Result<Child> {
    command(bin, args, env)
        .spawn()
        .with_context(|| format!("running {}", bin.display()))
}

/// `workspace_root` from `cargo metadata --no-deps`, run from `cwd`.
pub fn workspace_root(bin: &Path, cwd: &Path) -> Option<PathBuf> {
    let out = Command::new(bin)
        .args(["metadata", "--no-deps", "--format-version", "1"])
        .current_dir(cwd)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let metadata: serde_json::Value = serde_json::from_slice(&out.stdout).ok()?;
    metadata.get("workspace_root")?.as_str().map(PathBuf::from)
}

/// Cargo commands that only answer a question. The governor still applies its environment but
/// stays silent and records nothing, so `motus build metadata | jq` behaves like
/// `cargo metadata | jq` and no target scan is paid.
const QUERY_COMMANDS: &[&str] = &[
    "metadata",
    "locate-project",
    "pkgid",
    "read-manifest",
    "tree",
    "search",
    "version",
    "info",
    "vendor",
    "generate-lockfile",
    "update",
    "fetch",
    "login",
    "logout",
    "owner",
    "yank",
    "publish",
];

/// Whether `command` only answers a question (see [`QUERY_COMMANDS`]).
pub fn is_query(command: &str) -> bool {
    QUERY_COMMANDS.contains(&command)
}

fn is_toolchain(arg: &OsStr) -> bool {
    arg.to_string_lossy().starts_with('+')
}

fn is_flag(arg: &OsStr) -> bool {
    arg.to_string_lossy().starts_with('-')
}

/// The arguments for Cargo from what followed `motus build`, untouched except for one word: a
/// first word that is not a Cargo command (nothing, or a flag such as `--release`) means the
/// command is `build`, which is put in front. A leading `+toolchain` stays first and the same
/// rule applies to the word after it.
pub fn cargo_args(passthrough: &[OsString]) -> Vec<OsString> {
    let after_toolchain = usize::from(passthrough.first().is_some_and(|a| is_toolchain(a)));
    let mut args = passthrough.to_vec();
    if passthrough.get(after_toolchain).is_none_or(|a| is_flag(a)) {
        args.insert(after_toolchain, OsString::from("build"));
    }
    args
}

/// Where the Cargo command sits in `args`: after a leading `+toolchain`, if any.
fn command_index(args: &[OsString]) -> usize {
    usize::from(args.first().is_some_and(|a| is_toolchain(a)))
}

/// The Cargo command of `args` as [`cargo_args`] left them (`build`, `test`, ...).
pub fn command_of(args: &[OsString]) -> String {
    args.get(command_index(args))
        .map(|a| a.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// The arguments after the Cargo command, as text, for the run record.
pub fn rest_of(args: &[OsString]) -> Vec<String> {
    args.iter()
        .skip(command_index(args) + 1)
        .map(|a| a.to_string_lossy().into_owned())
        .collect()
}

/// A job count the caller wrote into the Cargo arguments (`-j N`, `-jN`, `--jobs N`,
/// `--jobs=N`, before any `--`) is capped at `cap`, so a build cannot step over the governor by
/// asking Cargo for more than the environment gave it. Returns the arguments and whether any
/// number was lowered. A value that is not a number is left for Cargo to reject.
///
/// Not in the original, where a `-j` after the command went through unchecked.
pub fn limit_jobs_flag(args: &[OsString], cap: u32) -> (Vec<OsString>, bool) {
    let mut out = Vec::with_capacity(args.len());
    let mut lowered = false;
    let mut cap_next = false;
    let mut after_separator = false;
    let lower = |value: &str, lowered: &mut bool| -> Option<String> {
        let n: u32 = value.parse().ok()?;
        (n > cap).then(|| {
            *lowered = true;
            cap.to_string()
        })
    };
    for arg in args {
        let text = arg.to_string_lossy();
        if after_separator {
            out.push(arg.clone());
        } else if cap_next {
            cap_next = false;
            out.push(lower(&text, &mut lowered).map_or_else(|| arg.clone(), OsString::from));
        } else if text == "--" {
            after_separator = true;
            out.push(arg.clone());
        } else if text == "-j" || text == "--jobs" {
            cap_next = true;
            out.push(arg.clone());
        } else if let Some(value) = text.strip_prefix("--jobs=") {
            out.push(
                lower(value, &mut lowered)
                    .map_or_else(|| arg.clone(), |n| OsString::from(format!("--jobs={n}"))),
            );
        } else if let Some(value) = text.strip_prefix("-j").filter(|v| !v.starts_with('-')) {
            out.push(
                lower(value, &mut lowered)
                    .map_or_else(|| arg.clone(), |n| OsString::from(format!("-j{n}"))),
            );
        } else {
            out.push(arg.clone());
        }
    }
    (out, lowered)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn os(args: &[&str]) -> Vec<OsString> {
        args.iter().map(OsString::from).collect()
    }

    #[test]
    fn a_flag_first_means_build_and_a_word_first_is_the_command() {
        assert_eq!(cargo_args(&os(&[])), os(&["build"]));
        assert_eq!(cargo_args(&os(&["--release"])), os(&["build", "--release"]));
        assert_eq!(
            cargo_args(&os(&["test", "-p", "x"])),
            os(&["test", "-p", "x"])
        );
        assert_eq!(cargo_args(&os(&["-p", "x"])), os(&["build", "-p", "x"]));
        assert_eq!(
            cargo_args(&os(&["+nightly", "--release"])),
            os(&["+nightly", "build", "--release"])
        );
        assert_eq!(
            cargo_args(&os(&["+nightly", "check"])),
            os(&["+nightly", "check"])
        );
        assert_eq!(cargo_args(&os(&["+nightly"])), os(&["+nightly", "build"]));
    }

    #[test]
    fn the_command_and_its_rest_are_read_past_a_toolchain() {
        let plain = os(&["test", "-p", "x"]);
        assert_eq!(command_of(&plain), "test");
        assert_eq!(rest_of(&plain), ["-p", "x"]);
        let pinned = os(&["+nightly", "build", "--release"]);
        assert_eq!(command_of(&pinned), "build");
        assert_eq!(rest_of(&pinned), ["--release"]);
        assert_eq!(command_of(&[]), "");
        assert!(rest_of(&[]).is_empty());
    }

    #[test]
    fn query_commands_are_known() {
        assert!(is_query("metadata"));
        assert!(is_query("tree"));
        assert!(!is_query("build"));
        assert!(!is_query("test"));
    }

    #[test]
    fn a_job_count_in_the_arguments_is_capped() {
        let (args, lowered) = limit_jobs_flag(&os(&["build", "-j", "64"]), 4);
        assert_eq!(args, os(&["build", "-j", "4"]));
        assert!(lowered);
        let (args, _) = limit_jobs_flag(&os(&["build", "--jobs=64"]), 4);
        assert_eq!(args, os(&["build", "--jobs=4"]));
        let (args, _) = limit_jobs_flag(&os(&["build", "--jobs", "64"]), 4);
        assert_eq!(args, os(&["build", "--jobs", "4"]));
        let (args, _) = limit_jobs_flag(&os(&["build", "-j64"]), 4);
        assert_eq!(args, os(&["build", "-j4"]));

        let (args, lowered) = limit_jobs_flag(&os(&["build", "-j", "2"]), 4);
        assert_eq!(args, os(&["build", "-j", "2"]), "a lower number stays");
        assert!(!lowered);
        let (args, lowered) = limit_jobs_flag(&os(&["run", "--", "-j", "64"]), 4);
        assert_eq!(
            args,
            os(&["run", "--", "-j", "64"]),
            "after -- belongs to the program"
        );
        assert!(!lowered);
        let (args, _) = limit_jobs_flag(&os(&["build", "-j", "many"]), 4);
        assert_eq!(
            args,
            os(&["build", "-j", "many"]),
            "left for Cargo to reject"
        );
        let (args, _) = limit_jobs_flag(&os(&["build", "--keep-going", "-p", "x"]), 4);
        assert_eq!(args, os(&["build", "--keep-going", "-p", "x"]));
    }

    #[test]
    fn a_name_on_path_is_found_with_its_extension() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::write(tmp.path().join("fakecargo.exe"), "").unwrap();
        std::fs::write(tmp.path().join("script.cmd"), "").unwrap();
        let other = tempfile::tempdir().unwrap();
        // The process environment is shared by every test thread, so the directories are
        // given directly instead of through PATH.
        let dirs = std::env::join_paths([other.path(), tmp.path()]).unwrap();
        assert_eq!(
            find_in("fakecargo", &dirs),
            Some(tmp.path().join("fakecargo.exe"))
        );
        assert_eq!(
            find_in("script.cmd", &dirs),
            Some(tmp.path().join("script.cmd"))
        );
        assert_eq!(
            find_in("script", &dirs),
            Some(tmp.path().join("script.cmd"))
        );
        assert!(find_in("no-such-program-motus", &dirs).is_none());
    }

    #[test]
    fn locate_takes_a_path_and_rejects_a_missing_one() {
        let tmp = tempfile::tempdir().unwrap();
        let bin = tmp.path().join("cargo.exe");
        std::fs::write(&bin, "").unwrap();
        assert_eq!(locate(bin.to_str().unwrap()).unwrap(), bin);
        let missing = tmp.path().join("nothing").join("cargo.exe");
        assert!(locate(missing.to_str().unwrap()).is_err());
    }
}
