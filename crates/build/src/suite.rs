//! The test set Motus runs in a virtual machine: which test programs Cargo built, which of their
//! tests wait for a machine of their own (`#[ignore]`), and the entries a runner in the guest
//! executes one by one. Reading and composing are pure, so they are tested without Cargo; the
//! caller (`motus build vm-suite`) runs Cargo, lists each program and copies the files.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};

/// A test program Cargo built: the target's name and the path of the executable.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TestProgram {
    pub target: String,
    pub executable: PathBuf,
}

/// The test programs among the lines of `cargo test --no-run --message-format=json`: each
/// `compiler-artifact` whose profile is a test and that has an executable. A line that is not
/// JSON (Cargo's own words) is skipped.
pub fn test_programs(messages: &str) -> Vec<TestProgram> {
    let mut found = Vec::new();
    for line in messages.lines() {
        let Ok(message) = serde_json::from_str::<serde_json::Value>(line) else {
            continue;
        };
        if message["reason"] != "compiler-artifact" || message["profile"]["test"] != true {
            continue;
        }
        let (Some(target), Some(executable)) = (
            message["target"]["name"].as_str(),
            message["executable"].as_str(),
        ) else {
            continue;
        };
        found.push(TestProgram {
            target: target.to_owned(),
            executable: PathBuf::from(executable),
        });
    }
    found
}

/// The test names in the output of `<program> --list --ignored`: lines `name: test`. Benchmarks
/// and the summary line are not tests.
pub fn listed_tests(list: &str) -> Vec<String> {
    list.lines()
        .filter_map(|line| line.strip_suffix(": test"))
        .filter(|name| !name.is_empty())
        .map(str::to_owned)
        .collect()
}

/// `tests/vm-suite.toml`: what is left out of the guest, and how long a test may take.
#[derive(Debug, Clone, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct SuiteConfig {
    /// Seconds one ignored test may take, unless `timeouts` names it.
    #[serde(default = "default_alone_s")]
    pub alone_timeout_s: u32,
    #[serde(default)]
    pub exclude: Vec<Excluded>,
    /// Test name to seconds.
    #[serde(default)]
    pub timeouts: BTreeMap<String, u32>,
}

fn default_alone_s() -> u32 {
    300
}

/// A test the guest does not run, and why (it needs a network, a key or elevation).
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Excluded {
    pub name: String,
    pub why: String,
}

/// One step for the runner in the guest.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct Entry {
    /// Unique, `[A-Za-z0-9._-]`: names the step and its output file.
    pub id: String,
    /// The executable's file name in the bundle.
    pub exe: String,
    pub args: Vec<String>,
    /// The variables the step is started with. A value is a folder relative to the bundle, which the
    /// runner creates and gives as a full path.
    pub env_folders: BTreeMap<String, String>,
    /// In the signed-in person's desktop session, not as a service.
    pub interactive: bool,
    pub timeout_s: u32,
    /// Where the step's output goes, relative to the bundle.
    pub output: String,
}

/// `suite.json`.
#[derive(Debug, Clone, Serialize)]
pub struct Suite {
    pub version: u32,
    /// The Motus version the programs were built from.
    pub motus: String,
    pub entries: Vec<Entry>,
    pub excluded: Vec<ExcludedOut>,
    /// The sum of every entry's timeout: an upper bound, not a measured time.
    pub total_timeout_s: u64,
    /// File name to SHA-256, for every file of the bundle but this one.
    pub files: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct ExcludedOut {
    pub name: String,
    pub why: String,
}

/// The file name a program gets in the bundle: its own, which Cargo makes unique with a hash.
pub fn bundle_name(program: &TestProgram) -> Result<String> {
    program
        .executable
        .file_name()
        .and_then(|n| n.to_str())
        .map(str::to_owned)
        .with_context(|| format!("{} has no file name", program.executable.display()))
}

fn step_id(text: &str) -> String {
    text.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '.' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect()
}

/// The entries: each ignored test of each program alone, in its own step, one thread, matched exactly. An excluded name is left out wherever it
/// is listed; a name `exclude` gives that no program lists is an error, so a renamed test is not
/// silently run.
/// The ordinary tests are not in the set: the release gate ran them on the same commit, and they
/// need what a guest lacks (the repository, Rust, git) and not a desktop (BUG-227).
pub fn compose(
    programs: &[(TestProgram, String, Vec<String>)],
    config: &SuiteConfig,
) -> Result<(Vec<Entry>, Vec<ExcludedOut>)> {
    let mut entries = Vec::new();
    let mut excluded = Vec::new();
    let mut seen = std::collections::BTreeSet::new();
    for (program, exe, ignored) in programs {
        let base = step_id(exe.trim_end_matches(".exe"));
        for name in ignored {
            if let Some(ex) = config.exclude.iter().find(|e| &e.name == name) {
                seen.insert(ex.name.clone());
                excluded.push(ExcludedOut {
                    name: format!("{}::{name}", program.target),
                    why: ex.why.clone(),
                });
                continue;
            }
            let id = step_id(&format!("{base}.{name}"));
            entries.push(Entry {
                id: id.clone(),
                exe: exe.clone(),
                args: vec![
                    "--ignored".to_owned(),
                    "--exact".to_owned(),
                    name.clone(),
                    "--test-threads=1".to_owned(),
                ],
                env_folders: BTreeMap::from([("MOTUS_HOME".to_owned(), format!("home/{id}"))]),
                interactive: true,
                timeout_s: config
                    .timeouts
                    .get(name)
                    .copied()
                    .unwrap_or(config.alone_timeout_s),
                output: format!("out/{id}.log"),
            });
        }
    }
    let unknown: Vec<&str> = config
        .exclude
        .iter()
        .map(|e| e.name.as_str())
        .filter(|n| !seen.contains(*n))
        .collect();
    if !unknown.is_empty() {
        bail!(
            "vm-suite.toml excludes tests no program lists as ignored: {}",
            unknown.join(", ")
        );
    }
    let mut ids = std::collections::BTreeSet::new();
    for e in &entries {
        if !ids.insert(e.id.as_str()) {
            bail!("two steps would have the id {}", e.id);
        }
    }
    Ok((entries, excluded))
}

/// The sum of the timeouts, without overflow.
pub fn total_timeout_s(entries: &[Entry]) -> u64 {
    entries.iter().map(|e| u64::from(e.timeout_s)).sum()
}

/// The suite's settings, in the workspace.
pub const CONFIG: &str = "tests/vm-suite.toml";

fn sha256_of(path: &Path) -> Result<String> {
    use sha2::{Digest, Sha256};
    let bytes = std::fs::read(path).with_context(|| format!("reading {}", path.display()))?;
    Ok(Sha256::digest(&bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect())
}

/// Build the test programs of the workspace with `cargo` (the caller's environment, so its
/// `CARGO_TARGET_DIR`), list each program's ignored tests, and write the bundle into `out`: the
/// programs and `suite.json`. `out` must be missing or empty: nothing in it is
/// replaced.
pub fn bundle(cargo: &Path, workspace: &Path, out: &Path, jobs: u32, motus: &str) -> Result<Suite> {
    if out.exists()
        && std::fs::read_dir(out)
            .with_context(|| format!("reading {}", out.display()))?
            .next()
            .is_some()
    {
        bail!(
            "{} is not empty; the bundle goes into a new folder",
            out.display()
        );
    }
    let config: SuiteConfig = {
        let path = workspace.join(CONFIG);
        let text = std::fs::read_to_string(&path)
            .with_context(|| format!("reading {}", path.display()))?;
        toml::from_str(&text).with_context(|| format!("reading {}", path.display()))?
    };
    let built = Command::new(cargo)
        .args(["test", "--no-run", "--workspace", "--message-format=json"])
        .arg(format!("-j{jobs}"))
        .current_dir(workspace)
        .stdin(Stdio::null())
        .stderr(Stdio::inherit())
        .output()
        .with_context(|| format!("running {}", cargo.display()))?;
    if !built.status.success() {
        bail!("cargo test --no-run ended with {}", built.status);
    }
    let programs = test_programs(&String::from_utf8_lossy(&built.stdout));
    if programs.is_empty() {
        bail!("cargo built no test program");
    }
    let mut listed = Vec::new();
    for program in programs {
        let list = Command::new(&program.executable)
            .args(["--list", "--ignored"])
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
            .with_context(|| format!("listing {}", program.executable.display()))?;
        if !list.status.success() {
            bail!(
                "{} --list ended with {}",
                program.executable.display(),
                list.status
            );
        }
        let name = bundle_name(&program)?;
        let ignored = listed_tests(&String::from_utf8_lossy(&list.stdout));
        listed.push((program, name, ignored));
    }
    let (entries, excluded) = compose(&listed, &config)?;
    if entries.is_empty() {
        bail!("no program has a test that waits for a desktop");
    }
    std::fs::create_dir_all(out.join("out"))
        .with_context(|| format!("creating {}", out.display()))?;
    let mut files = BTreeMap::new();
    // A program no step runs is not carried.
    let copies: Vec<(PathBuf, String)> = listed
        .iter()
        .filter(|(_, name, _)| entries.iter().any(|e| &e.exe == name))
        .map(|(p, name, _)| (p.executable.clone(), name.clone()))
        .collect();
    for (from, name) in copies {
        let to = out.join(&name);
        std::fs::copy(&from, &to)
            .with_context(|| format!("copying {} to {}", from.display(), to.display()))?;
        files.insert(name, sha256_of(&to)?);
    }
    let suite = Suite {
        version: 2,
        motus: motus.to_owned(),
        total_timeout_s: total_timeout_s(&entries),
        entries,
        excluded,
        files,
    };
    let json = serde_json::to_string_pretty(&suite)?;
    std::fs::write(out.join("suite.json"), json)
        .with_context(|| format!("writing {}", out.join("suite.json").display()))?;
    Ok(suite)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn program(target: &str, exe: &str) -> TestProgram {
        TestProgram {
            target: target.to_owned(),
            executable: PathBuf::from(exe),
        }
    }

    #[test]
    fn only_test_artifacts_with_an_executable_are_programs() {
        let messages = [
            r#"{"reason":"compiler-artifact","target":{"name":"motus"},"profile":{"test":true},"executable":"C:\\t\\deps\\motus-1a2b.exe"}"#,
            r#"{"reason":"compiler-artifact","target":{"name":"motus"},"profile":{"test":false},"executable":null}"#,
            r#"{"reason":"compiler-artifact","target":{"name":"build_script_build"},"profile":{"test":true},"executable":null}"#,
            r#"{"reason":"build-finished","success":true}"#,
            "   Compiling motus v0.3.6",
            "",
        ]
        .join("\n");
        assert_eq!(
            test_programs(&messages),
            vec![program("motus", "C:\\t\\deps\\motus-1a2b.exe")]
        );
        assert!(test_programs("").is_empty());
    }

    #[test]
    fn a_list_gives_test_names_only() {
        let list =
            "hand::tests::moves: test\nbench_x: benchmark\n\n2 tests, 0 benchmarks\n: test\n";
        assert_eq!(listed_tests(list), vec!["hand::tests::moves"]);
        assert!(listed_tests("").is_empty());
    }

    #[test]
    fn each_ignored_test_runs_alone_and_an_excluded_one_is_said() {
        let config: SuiteConfig = toml::from_str(
            r#"
            alone_timeout_s = 120
            [[exclude]]
            name = "ai::tests::paid"
            why = "needs a network"
            [timeouts]
            "hand::tests::slow" = 900
            "#,
        )
        .expect("config");
        let programs = vec![(
            program("motus", "C:\\t\\deps\\motus-1a2b.exe"),
            "motus-1a2b.exe".to_owned(),
            vec![
                "hand::tests::slow".to_owned(),
                "ai::tests::paid".to_owned(),
                "hand::tests::quick".to_owned(),
            ],
        )];
        let (entries, excluded) = compose(&programs, &config).expect("composed");
        let ids: Vec<&str> = entries.iter().map(|e| e.id.as_str()).collect();
        assert_eq!(
            ids,
            vec![
                "motus-1a2b.hand__tests__slow",
                "motus-1a2b.hand__tests__quick"
            ]
        );
        assert_eq!(
            entries[0].args,
            vec![
                "--ignored",
                "--exact",
                "hand::tests::slow",
                "--test-threads=1"
            ]
        );
        assert_eq!(entries[0].timeout_s, 900);
        assert_eq!(entries[1].timeout_s, 120);
        // Each step has a data folder of its own, so none reads what another left.
        assert_eq!(
            entries[1].env_folders["MOTUS_HOME"],
            "home/motus-1a2b.hand__tests__quick"
        );
        assert_ne!(entries[0].env_folders, entries[1].env_folders);
        assert_eq!(entries[1].output, "out/motus-1a2b.hand__tests__quick.log");
        assert_eq!(
            excluded,
            vec![ExcludedOut {
                name: "motus::ai::tests::paid".to_owned(),
                why: "needs a network".to_owned()
            }]
        );
        assert_eq!(total_timeout_s(&entries), 900 + 120);
    }

    #[test]
    fn an_exclusion_no_program_lists_is_an_error() {
        let config: SuiteConfig =
            toml::from_str("[[exclude]]\nname = \"gone\"\nwhy = \"x\"\n").expect("config");
        let err = compose(&[], &config).expect_err("unknown exclusion");
        assert!(err.to_string().contains("gone"), "{err}");
    }

    #[test]
    fn an_unknown_key_in_the_config_is_refused() {
        assert!(toml::from_str::<SuiteConfig>("alone_timeout = 1\n").is_err());
    }
}
