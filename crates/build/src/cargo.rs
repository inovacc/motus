//! Locating and running the real Cargo, and reading the arguments a run passes to it.
//!
//! Left out of this port, because only cleanup, doctor and the remote run use them: the
//! dependency `Graph`, `workspace_packages`, `built_packages`, `profile_dir` and the other
//! argument readers.

use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};

use anyhow::{Context, Result, bail};

/// Resolve `real_cargo` (a name on PATH or a path) and refuse to run Motus itself. A path is
/// taken as written. A bare name is searched on `PATH` by [`find_on_path`], which skips the
/// entries inside `avoid` (the current directory and the repository).
///
/// Deviation: the original looked a bare name up with the `which` package; here it is a search
/// of `PATH` that accepts only `<name>.exe`.
pub fn locate(real_cargo: &str, avoid: &[PathBuf]) -> Result<PathBuf> {
    let as_path = Path::new(real_cargo);
    let resolved = if as_path.components().count() > 1 {
        if !as_path.is_file() {
            bail!("real cargo not found at {}", as_path.display());
        }
        as_path.to_path_buf()
    } else {
        find_on_path(real_cargo, avoid).with_context(|| {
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

/// The first `<name>.exe` on `PATH`. A script (`.cmd`, `.bat`) is never taken.
pub fn find_on_path(name: &str, avoid: &[PathBuf]) -> Option<PathBuf> {
    find_in(name, &std::env::var_os("PATH")?, avoid)
}

/// [`find_on_path`] over the list of directories `path` (separated as `PATH` is). An entry is
/// skipped when it is empty, relative, or lies inside one of `avoid` (compared with
/// [`crate::policy::normalize`]): a program found there would be chosen by whoever wrote the
/// current directory or the repository, not by the user.
pub fn find_in(name: &str, path: &OsStr, avoid: &[PathBuf]) -> Option<PathBuf> {
    let file = if name.to_ascii_lowercase().ends_with(".exe") {
        name.to_string()
    } else {
        format!("{name}.exe")
    };
    let avoid: Vec<PathBuf> = avoid.iter().map(|a| crate::policy::normalize(a)).collect();
    std::env::split_paths(path)
        .filter(|dir| dir.is_absolute())
        .filter(|dir| {
            let dir = crate::policy::normalize(dir);
            !avoid.iter().any(|a| dir.starts_with(a))
        })
        .map(|dir| dir.join(&file))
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

fn command(
    bin: &Path,
    args: &[OsString],
    env: &[(String, OsString)],
    remove: &[String],
) -> Command {
    let mut c = Command::new(bin);
    c.args(args);
    for name in remove {
        c.env_remove(name);
    }
    c.envs(env.iter().map(|(k, v)| (k.as_str(), v.as_os_str())));
    c
}

/// Run Cargo with inherited stdio so its output streams live, and wait for it. `env` is set in
/// its environment and the variables named in `remove` are taken out of it.
pub fn run(
    bin: &Path,
    args: &[OsString],
    env: &[(String, OsString)],
    remove: &[String],
) -> Result<ExitStatus> {
    command(bin, args, env, remove)
        .status()
        .with_context(|| format!("running {}", bin.display()))
}

/// Start Cargo as [`run`] does but do not wait, so the caller can end its process tree
/// ([`crate::proc::kill_tree`]) on Ctrl+C.
///
/// Deviation: not in the original, which waited inside `run` and let the console deliver Ctrl+C
/// to Cargo; the design has Motus end the tree itself.
pub fn spawn(
    bin: &Path,
    args: &[OsString],
    env: &[(String, OsString)],
    remove: &[String],
) -> Result<Child> {
    command(bin, args, env, remove)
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

/// The Cargo commands that take `-j`, with their short aliases.
const JOB_COMMANDS: &[&str] = &[
    "build", "check", "test", "bench", "run", "rustc", "rustdoc", "doc", "install", "fix",
    "clippy", "package", "publish", "b", "c", "t", "r", "d",
];

/// Whether `command` takes `-j` (see [`JOB_COMMANDS`]).
pub fn takes_jobs(command: &str) -> bool {
    JOB_COMMANDS.contains(&command)
}

/// Makes the job count of a run explicit. For a command that takes `-j`, every job flag the
/// caller wrote before any `--` (`-j N`, `-jN`, `--jobs N`, `--jobs=N`) is removed and one
/// `-j <jobs>` is put right after the command word: an explicit flag beats `--config
/// build.jobs=N`, Cargo's config files and `CARGO_BUILD_JOBS`, so nothing the caller or the
/// repository writes can raise the count. Returns the arguments and whether a number higher
/// than `jobs` was removed. Any other command is returned as it came (the environment alone
/// carries the count).
///
/// Limit that remains: a user-defined Cargo alias (`[alias]` in a config file) is not expanded
/// here, so an alias that carries its own `-j` is not capped.
///
/// Not in the original, where a `-j` after the command went through unchecked.
pub fn pin_jobs(args: &[OsString], jobs: u32) -> (Vec<OsString>, bool) {
    let at = command_index(args);
    if !args
        .get(at)
        .is_some_and(|c| takes_jobs(&c.to_string_lossy()))
    {
        return (args.to_vec(), false);
    }
    let mut out: Vec<OsString> = args[..=at].to_vec();
    out.push(OsString::from("-j"));
    out.push(OsString::from(jobs.to_string()));
    let mut lowered = false;
    let mut note = |value: &str| {
        if value.parse::<u32>().is_ok_and(|n| n > jobs) {
            lowered = true;
        }
    };
    // What may follow `-j` as its value: a number or `default`. Any other word is an argument
    // of its own and stays.
    let is_count = |word: &&OsString| {
        let word = word.to_string_lossy();
        word == "default" || word.parse::<i64>().is_ok()
    };
    let mut rest = args[at + 1..].iter().peekable();
    while let Some(arg) = rest.next() {
        let text = arg.to_string_lossy();
        if text == "--" {
            out.push(arg.clone());
            out.extend(rest.by_ref().cloned());
        } else if text == "-j" || text == "--jobs" {
            if let Some(value) = rest.next_if(is_count) {
                note(&value.to_string_lossy());
            }
        } else if let Some(value) = text.strip_prefix("--jobs=") {
            note(value);
        } else if let Some(value) = text.strip_prefix("-j").filter(|v| !v.starts_with('-')) {
            note(value);
        } else {
            out.push(arg.clone());
        }
    }
    (out, lowered)
}

/// Whether the Cargo arguments, before any `--`, would override the directory the governor
/// chose: `--target-dir X`, `--target-dir=X`, or a `--config` value that names `target-dir` or
/// `build-dir` (`--config build.target-dir=X`, `--config 'build = { target-dir = "X" }'`).
///
/// Limit that remains: a `--config <file>` whose file sets one of them is not read here.
pub fn has_target_dir(args: &[OsString]) -> bool {
    let moves = |value: &str| value.contains("target-dir") || value.contains("build-dir");
    let words: Vec<String> = args
        .iter()
        .map(|a| a.to_string_lossy().into_owned())
        .take_while(|a| a != "--")
        .collect();
    words.iter().enumerate().any(|(i, a)| {
        a == "--target-dir"
            || a.starts_with("--target-dir=")
            || a.strip_prefix("--config=").is_some_and(moves)
            || (a == "--config" && words.get(i + 1).is_some_and(|v| moves(v)))
    })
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
    fn every_job_flag_is_replaced_by_one_explicit_flag_after_the_command() {
        for flags in [
            &["-j", "64"][..],
            &["--jobs", "64"],
            &["--jobs=64"],
            &["-j64"],
        ] {
            let mut given = vec!["build"];
            given.extend_from_slice(flags);
            given.push("--release");
            let (args, lowered) = pin_jobs(&os(&given), 4);
            assert_eq!(args, os(&["build", "-j", "4", "--release"]), "{flags:?}");
            assert!(lowered, "{flags:?}");
        }
        let (args, lowered) = pin_jobs(&os(&["build", "-j", "2"]), 4);
        assert_eq!(
            args,
            os(&["build", "-j", "4"]),
            "the flag is the effective count"
        );
        assert!(!lowered, "a lower number is not a lowering");
        let (args, _) = pin_jobs(&os(&["build", "-j", "1", "--jobs=2", "-j3"]), 4);
        assert_eq!(args, os(&["build", "-j", "4"]), "several flags, one left");
    }

    #[test]
    fn a_config_override_cannot_beat_the_explicit_flag() {
        let (args, _) = pin_jobs(&os(&["test", "--config", "build.jobs=64", "-p", "x"]), 2);
        assert_eq!(
            args,
            os(&["test", "-j", "2", "--config", "build.jobs=64", "-p", "x"]),
            "-j 2 comes right after the command, where it wins over --config"
        );
        let (args, _) = pin_jobs(&os(&["+nightly", "check"]), 2);
        assert_eq!(args, os(&["+nightly", "check", "-j", "2"]));
    }

    #[test]
    fn after_the_separator_belongs_to_the_program_and_other_commands_are_left_alone() {
        let (args, lowered) = pin_jobs(&os(&["run", "--", "-j", "64"]), 4);
        assert_eq!(args, os(&["run", "-j", "4", "--", "-j", "64"]));
        assert!(!lowered);
        for command in ["fmt", "metadata", "tree", "clean"] {
            let given = os(&[command, "-j", "64"]);
            let (args, lowered) = pin_jobs(&given, 4);
            assert_eq!(args, given, "{command} takes no -j");
            assert!(!lowered);
        }
        for alias in ["b", "c", "t", "r", "d", "clippy", "bench"] {
            assert_eq!(pin_jobs(&os(&[alias]), 3).0, os(&[alias, "-j", "3"]));
        }
    }

    #[test]
    fn a_target_dir_flag_is_seen() {
        assert!(has_target_dir(&os(&["build", "--target-dir", "x"])));
        assert!(has_target_dir(&os(&["build", "--target-dir=x"])));
        assert!(!has_target_dir(&os(&["build", "--target", "x86"])));
        assert!(!has_target_dir(&os(&["run", "--", "--target-dir", "x"])));
        assert!(has_target_dir(&os(&[
            "build",
            "--config",
            "build.target-dir='x'"
        ])));
        assert!(has_target_dir(&os(&[
            "build",
            "--config=build.build-dir='x'"
        ])));
        assert!(!has_target_dir(&os(&["build", "--config", "build.jobs=4"])));
    }

    #[test]
    fn a_word_after_the_job_flag_that_is_not_a_count_stays() {
        let (args, lowered) = pin_jobs(&os(&["build", "-j", "--release"]), 2);
        assert_eq!(args, os(&["build", "-j", "2", "--release"]));
        assert!(!lowered);
        let (args, _) = pin_jobs(&os(&["build", "--jobs", "default", "-p", "x"]), 2);
        assert_eq!(args, os(&["build", "-j", "2", "-p", "x"]));
    }

    #[test]
    fn only_a_cargo_exe_is_found_on_path() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::write(tmp.path().join("fakecargo.exe"), "").unwrap();
        std::fs::write(tmp.path().join("script.cmd"), "").unwrap();
        std::fs::write(tmp.path().join("other.bat"), "").unwrap();
        let other = tempfile::tempdir().unwrap();
        // The process environment is shared by every test thread, so the directories are
        // given directly instead of through PATH.
        let dirs = std::env::join_paths([other.path(), tmp.path()]).unwrap();
        assert_eq!(
            find_in("fakecargo", &dirs, &[]),
            Some(tmp.path().join("fakecargo.exe"))
        );
        assert_eq!(
            find_in("fakecargo.exe", &dirs, &[]),
            Some(tmp.path().join("fakecargo.exe"))
        );
        assert_eq!(find_in("script", &dirs, &[]), None, "a .cmd is not taken");
        assert_eq!(find_in("script.cmd", &dirs, &[]), None);
        assert_eq!(find_in("other", &dirs, &[]), None, "a .bat is not taken");
        assert!(find_in("no-such-program-motus", &dirs, &[]).is_none());
    }

    #[test]
    fn path_entries_in_the_current_folder_or_relative_or_empty_are_skipped() {
        let repo = tempfile::tempdir().unwrap();
        let inside = repo.path().join("tools");
        std::fs::create_dir_all(&inside).unwrap();
        std::fs::write(inside.join("cargo.exe"), "planted").unwrap();
        let good = tempfile::tempdir().unwrap();
        std::fs::write(good.path().join("cargo.exe"), "real").unwrap();

        let dirs = std::env::join_paths([&inside, good.path()]).unwrap();
        assert_eq!(
            find_in("cargo", &dirs, &[]),
            Some(inside.join("cargo.exe")),
            "without the exclusion the planted one wins"
        );
        assert_eq!(
            find_in("cargo", &dirs, &[repo.path().to_path_buf()]),
            Some(good.path().join("cargo.exe")),
            "inside the given folder: skipped, the next entry wins"
        );

        // A relative entry (and an empty one) is skipped even when it does hold a cargo.exe: a
        // folder made under the test's current directory, removed when the test ends.
        struct Remove(PathBuf);
        impl Drop for Remove {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
        let name = format!("motus-relative-path-test-{}", std::process::id());
        let planted = std::env::current_dir().unwrap().join(&name);
        let _remove = Remove(planted.clone());
        std::fs::create_dir_all(&planted).unwrap();
        std::fs::write(planted.join("cargo.exe"), "planted").unwrap();
        let relative = std::env::join_paths([
            PathBuf::from(&name),
            PathBuf::from(""),
            good.path().to_path_buf(),
        ])
        .unwrap();
        assert_eq!(
            find_in("cargo", &relative, &[]),
            Some(good.path().join("cargo.exe"))
        );
    }

    #[test]
    fn locate_takes_a_path_and_rejects_a_missing_one() {
        let tmp = tempfile::tempdir().unwrap();
        let bin = tmp.path().join("cargo.exe");
        std::fs::write(&bin, "").unwrap();
        // A path is taken as written, even inside a folder that a PATH search would avoid.
        assert_eq!(
            locate(bin.to_str().unwrap(), &[tmp.path().to_path_buf()]).unwrap(),
            bin
        );
        let missing = tmp.path().join("nothing").join("cargo.exe");
        assert!(locate(missing.to_str().unwrap(), &[]).is_err());
    }
}
