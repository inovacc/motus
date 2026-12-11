//! End to end for `motus build`: the program drives a fake `cargo`, and the tests check what the
//! fake received, what the governor wrote, and the exit code. Nothing touches the real
//! `%APPDATA%`: `MOTUS_HOME` (the folder the library keeps its files in) is the sandbox.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::OnceLock;

use tempfile::TempDir;

const FAKE_CARGO_SRC: &str = r#"
use std::io::Write;
fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        // Fail `metadata`, so the project is found by walking up for Cargo.toml.
        Some("metadata") => std::process::exit(101),
        Some("--version") => { println!("cargo 0.0.0-fake"); return; }
        _ => {}
    }
    let out = std::env::var("FAKE_CARGO_OUT").expect("FAKE_CARGO_OUT");
    let mut record = format!("args={}\n", args.join(" "));
    for k in ["CARGO_BUILD_JOBS", "CARGO_TARGET_DIR", "CARGO_BUILD_TARGET_DIR", "CARGO_BUILD_BUILD_DIR", "CARGO_INCREMENTAL", "RUSTC_WRAPPER"] {
        record.push_str(&format!("{}={}\n", k, std::env::var(k).unwrap_or_default()));
    }
    let mut f = std::fs::OpenOptions::new().create(true).append(true).open(out).unwrap();
    f.write_all(record.as_bytes()).unwrap();
    // Like `cargo clean`: the target directory, marker included, goes and comes back empty.
    if std::env::var_os("FAKE_CARGO_CLEAN").is_some() {
        let target = std::env::var("CARGO_TARGET_DIR").unwrap();
        std::fs::remove_dir_all(&target).unwrap();
        std::fs::create_dir_all(&target).unwrap();
    }
    println!("fake cargo stdout");
    eprintln!("fake cargo stderr");
    let code: i32 = std::env::var("FAKE_CARGO_EXIT").ok().and_then(|s| s.parse().ok()).unwrap_or(0);
    std::process::exit(code);
}
"#;

/// A fake `cargo`, compiled with `rustc` once per test run.
fn fake_cargo() -> &'static Path {
    static BIN: OnceLock<PathBuf> = OnceLock::new();
    BIN.get_or_init(|| {
        let dir = Box::leak(Box::new(tempfile::tempdir().expect("tempdir")));
        let src = dir.path().join("fake_cargo.rs");
        std::fs::write(&src, FAKE_CARGO_SRC).unwrap();
        let exe = dir
            .path()
            .join(format!("cargo{}", std::env::consts::EXE_SUFFIX));
        let rustc = std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into());
        let mut command = Command::new(rustc);
        command.args(["--edition", "2021"]);
        if let Some(linker) = std::env::var_os("RUSTC_LINKER") {
            command
                .arg("-C")
                .arg(format!("linker={}", linker.to_string_lossy()));
        }
        let status = command
            .arg("-o")
            .arg(&exe)
            .arg(&src)
            .status()
            .expect("rustc must be runnable to build the fake cargo");
        assert!(status.success(), "rustc failed to build the fake cargo");
        exe
    })
}

struct Sandbox {
    root: TempDir,
    project: PathBuf,
    home: PathBuf,
    out: PathBuf,
}

fn sandbox() -> Sandbox {
    let root = tempfile::tempdir().unwrap();
    let project = root.path().join("demo");
    std::fs::create_dir_all(project.join("src")).unwrap();
    std::fs::write(
        project.join("Cargo.toml"),
        "[package]\nname = \"demo\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    )
    .unwrap();
    std::fs::write(project.join("src").join("lib.rs"), "").unwrap();
    let home = root.path().join("home");
    std::fs::create_dir_all(&home).unwrap();
    Sandbox {
        out: root.path().join("fake-cargo.out"),
        project,
        home,
        root,
    }
}

impl Sandbox {
    /// `motus build` in the project, with the fake as the real Cargo and every setting the
    /// environment could carry from the machine removed.
    fn motus(&self) -> Command {
        let mut c = Command::new(env!("CARGO_BIN_EXE_motus"));
        c.arg("build")
            .current_dir(&self.project)
            .env("MOTUS_HOME", &self.home)
            .env("MOTUS_BUILD_CARGO", fake_cargo())
            .env("MOTUS_BUILD_JOBS", "3")
            .env("MOTUS_BUILD_SCCACHE", "0")
            .env("MOTUS_BUILD_MIN_FREE_GB", "0")
            .env("FAKE_CARGO_OUT", &self.out)
            .env_remove("MOTUS_BUILD_ROOT")
            .env_remove("MOTUS_BUILD_INCREMENTAL")
            .env_remove("CARGO_TARGET_DIR")
            .env_remove("CARGO_BUILD_JOBS")
            .env_remove("CARGO_INCREMENTAL")
            .env_remove("RUSTC_WRAPPER");
        c
    }

    fn targets(&self) -> PathBuf {
        self.home.join("build").join("targets")
    }

    fn runs(&self) -> PathBuf {
        self.home.join("build").join("runs.jsonl")
    }

    /// What the fake saw, as `key=value` pairs.
    fn fake_saw(&self) -> Vec<(String, String)> {
        std::fs::read_to_string(&self.out)
            .expect("fake cargo wrote its report")
            .lines()
            .filter_map(|l| {
                l.split_once('=')
                    .map(|(k, v)| (k.to_string(), v.to_string()))
            })
            .collect()
    }

    fn last_run(&self) -> serde_json::Value {
        serde_json::from_str(
            std::fs::read_to_string(self.runs())
                .expect("run records")
                .lines()
                .last()
                .expect("one record"),
        )
        .unwrap()
    }

    fn managed_dirs(&self) -> Vec<PathBuf> {
        std::fs::read_dir(self.targets())
            .map(|rd| rd.filter_map(Result::ok).map(|e| e.path()).collect())
            .unwrap_or_default()
    }
}

fn get<'a>(kv: &'a [(String, String)], key: &str) -> &'a str {
    kv.iter()
        .find(|(k, _)| k == key)
        .map(|(_, v)| v.as_str())
        .unwrap_or_else(|| panic!("{key} missing in {kv:?}"))
}

fn text(o: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    )
}

#[test]
fn the_exit_code_is_cargos_and_its_output_streams_through() {
    let sb = sandbox();
    let out = sb
        .motus()
        .args(["--release", "--features", "x"])
        .env("FAKE_CARGO_EXIT", "7")
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(7), "{}", text(&out));
    assert!(String::from_utf8_lossy(&out.stdout).contains("fake cargo stdout"));
    assert!(String::from_utf8_lossy(&out.stderr).contains("fake cargo stderr"));
    let saw = sb.fake_saw();
    assert_eq!(get(&saw, "args"), "build -j 3 --release --features x");
    assert_eq!(sb.last_run()["exit_code"], 7);
}

#[test]
fn the_target_is_a_marked_directory_under_the_governor_root() {
    let sb = sandbox();
    let out = sb.motus().output().unwrap();
    assert_eq!(out.status.code(), Some(0), "{}", text(&out));
    let saw = sb.fake_saw();
    assert_eq!(get(&saw, "CARGO_INCREMENTAL"), "0");
    assert_eq!(
        get(&saw, "RUSTC_WRAPPER"),
        "",
        "sccache off clears the wrapper"
    );

    let target = PathBuf::from(get(&saw, "CARGO_TARGET_DIR"));
    assert!(
        target.starts_with(sb.targets()),
        "{} is not under {}",
        target.display(),
        sb.targets().display()
    );
    let name = target.file_name().unwrap().to_string_lossy().into_owned();
    assert!(
        name.starts_with("demo-") && name.len() == "demo-".len() + 16,
        "{name}"
    );
    let marker: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(target.join(".managed-target.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(marker["managed_by"], "motus");
    assert_eq!(marker["version"], 1);
    assert!(
        marker["size_bytes"].is_u64(),
        "the size is remembered in the marker"
    );

    let run = sb.last_run();
    assert_eq!(run["command"], "build");
    assert_eq!(run["target_dir"], serde_json::json!(target));
    assert!(run["started_at"].as_str().is_some_and(|t| t.ends_with('Z')));
    assert!(run["duration_ms"].is_u64());
}

#[test]
fn the_run_record_and_cargo_both_get_the_effective_jobs() {
    let sb = sandbox();
    // No request: the cap (3, from the environment).
    let out = sb.motus().output().unwrap();
    assert_eq!(out.status.code(), Some(0), "{}", text(&out));
    assert_eq!(get(&sb.fake_saw(), "CARGO_BUILD_JOBS"), "3");
    assert_eq!(sb.last_run()["jobs"], 3);

    // A lower request wins.
    std::fs::remove_file(&sb.out).unwrap();
    let out = sb.motus().args(["--jobs", "2", "test"]).output().unwrap();
    assert_eq!(out.status.code(), Some(0), "{}", text(&out));
    assert_eq!(get(&sb.fake_saw(), "CARGO_BUILD_JOBS"), "2");
    assert_eq!(sb.last_run()["jobs"], 2);

    // A higher request does not.
    std::fs::remove_file(&sb.out).unwrap();
    let out = sb.motus().args(["--jobs", "9"]).output().unwrap();
    assert_eq!(out.status.code(), Some(0), "{}", text(&out));
    assert_eq!(get(&sb.fake_saw(), "CARGO_BUILD_JOBS"), "3");
    assert_eq!(sb.last_run()["jobs"], 3);
}

#[test]
fn a_job_count_written_after_the_cargo_command_cannot_exceed_the_cap() {
    let sb = sandbox();
    let out = sb.motus().args(["check", "-j", "64"]).output().unwrap();
    assert_eq!(out.status.code(), Some(0), "{}", text(&out));
    assert_eq!(get(&sb.fake_saw(), "args"), "check -j 3");
}

#[test]
fn a_config_override_of_the_job_count_cannot_beat_the_cap() {
    let sb = sandbox();
    let out = sb
        .motus()
        .args(["test", "--config", "build.jobs=64"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0), "{}", text(&out));
    assert_eq!(
        get(&sb.fake_saw(), "args"),
        "test -j 3 --config build.jobs=64",
        "the explicit flag, right after the command, is what wins in Cargo"
    );
}

#[test]
fn a_target_dir_flag_is_refused_before_cargo_starts() {
    let sb = sandbox();
    for flag in [
        &["--target-dir", "elsewhere"][..],
        &["--target-dir=elsewhere"],
    ] {
        let out = sb.motus().args(flag).output().unwrap();
        assert_eq!(out.status.code(), Some(2), "{}", text(&out));
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(
            err.contains("target directory") && err.contains("root"),
            "{err}"
        );
        assert_eq!(err.lines().filter(|l| l.contains("refusing")).count(), 1);
    }
    assert!(!sb.out.exists(), "cargo ran");
    assert!(sb.managed_dirs().is_empty());
    assert!(!sb.runs().exists());
}

#[test]
fn inherited_variables_that_would_move_the_outputs_do_not_reach_cargo() {
    let sb = sandbox();
    let out = sb
        .motus()
        .env("CARGO_BUILD_TARGET_DIR", "C:\\elsewhere")
        .env("CARGO_BUILD_BUILD_DIR", "C:\\elsewhere")
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0), "{}", text(&out));
    let saw = sb.fake_saw();
    assert_eq!(get(&saw, "CARGO_BUILD_TARGET_DIR"), "");
    assert_eq!(get(&saw, "CARGO_BUILD_BUILD_DIR"), "");
    assert!(get(&saw, "CARGO_TARGET_DIR").contains("demo-"));
}

#[test]
fn a_directory_that_is_not_ours_is_refused_and_left_alone() {
    let sb = sandbox();
    // First run, to learn which directory the governor chooses.
    let out = sb.motus().output().unwrap();
    assert_eq!(out.status.code(), Some(0), "{}", text(&out));
    let target = PathBuf::from(get(&sb.fake_saw(), "CARGO_TARGET_DIR"));
    // Someone's own files take its place, with no marker.
    std::fs::remove_dir_all(&target).unwrap();
    std::fs::create_dir_all(&target).unwrap();
    std::fs::write(target.join("mine.txt"), "keep").unwrap();
    std::fs::remove_file(&sb.out).unwrap();

    let out = sb.motus().output().unwrap();
    assert_eq!(out.status.code(), Some(1), "{}", text(&out));
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(
        err.contains("not this workspace's managed directory"),
        "{err}"
    );
    assert!(!sb.out.exists(), "cargo ran");
    assert!(!target.join(".managed-target.json").exists());
    assert_eq!(
        std::fs::read_to_string(target.join("mine.txt")).unwrap(),
        "keep"
    );
}

#[test]
fn the_marker_is_restored_after_a_cargo_that_removes_it() {
    let sb = sandbox();
    let out = sb.motus().env("FAKE_CARGO_CLEAN", "1").output().unwrap();
    assert_eq!(out.status.code(), Some(0), "{}", text(&out));
    let target = PathBuf::from(get(&sb.fake_saw(), "CARGO_TARGET_DIR"));
    assert!(target.is_dir());
    assert!(
        target.join(".managed-target.json").is_file(),
        "the run did not put the marker back"
    );
}

#[test]
fn the_first_cargo_word_is_the_command_and_a_flag_first_means_build() {
    let sb = sandbox();
    let out = sb.motus().args(["test", "-p", "demo"]).output().unwrap();
    assert_eq!(out.status.code(), Some(0), "{}", text(&out));
    assert_eq!(get(&sb.fake_saw(), "args"), "test -j 3 -p demo");
    let run = sb.last_run();
    assert_eq!(run["command"], "test");
    assert_eq!(run["args"], serde_json::json!(["-p", "demo"]));
}

#[test]
fn build_toml_is_read_from_the_data_folder_and_the_environment_beats_it() {
    let sb = sandbox();
    std::fs::write(sb.home.join("build.toml"), "jobs = 2\nincremental = true\n").unwrap();
    let out = sb.motus().env_remove("MOTUS_BUILD_JOBS").output().unwrap();
    assert_eq!(out.status.code(), Some(0), "{}", text(&out));
    let saw = sb.fake_saw();
    assert_eq!(get(&saw, "CARGO_BUILD_JOBS"), "2");
    assert_eq!(get(&saw, "CARGO_INCREMENTAL"), "", "incremental left alone");

    std::fs::remove_file(&sb.out).unwrap();
    let out = sb.motus().env("MOTUS_BUILD_JOBS", "1").output().unwrap();
    assert_eq!(out.status.code(), Some(0), "{}", text(&out));
    assert_eq!(get(&sb.fake_saw(), "CARGO_BUILD_JOBS"), "1");
}

#[test]
fn a_repository_file_cannot_set_an_executable_or_the_root() {
    let sb = sandbox();
    let elsewhere = sb.root.path().join("elsewhere");
    let evil = sb.root.path().join("evil-cargo.exe");
    std::fs::write(
        sb.project.join("motus.toml"),
        format!(
            "jobs = 1\ncargo = {:?}\nroot = {:?}\nmin_free_gb = 1000000000\n",
            evil.to_string_lossy(),
            elsewhere.to_string_lossy()
        ),
    )
    .unwrap();
    // The real Cargo comes from the user's build.toml, not from the environment, which would
    // beat the repository's file whatever it said. The default minimum stands (the repository's
    // huge one would refuse the build), and so does the default cap, which the repository can
    // only lower.
    std::fs::write(
        sb.home.join("build.toml"),
        format!("cargo = {:?}\n", fake_cargo().to_string_lossy()),
    )
    .unwrap();
    let out = sb
        .motus()
        .env_remove("MOTUS_BUILD_CARGO")
        .env_remove("MOTUS_BUILD_MIN_FREE_GB")
        .env_remove("MOTUS_BUILD_JOBS")
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0), "{}", text(&out));
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(
        err.contains("warning") && err.contains("cargo") && err.contains("root"),
        "no warning naming what was ignored: {err}"
    );
    // The fake, not the program the repository named, ran; the root is the default one.
    let saw = sb.fake_saw();
    assert!(
        PathBuf::from(get(&saw, "CARGO_TARGET_DIR")).starts_with(sb.targets()),
        "{saw:?}"
    );
    assert!(!elsewhere.exists(), "the repository's root was used");
    // The three keys it may set are applied: jobs lowered the default cap to 1.
    assert_eq!(get(&saw, "CARGO_BUILD_JOBS"), "1");
    assert_eq!(sb.last_run()["jobs"], 1);
}

#[test]
fn too_little_free_space_refuses_before_cargo_runs() {
    let sb = sandbox();
    let out = sb
        .motus()
        .env("MOTUS_BUILD_MIN_FREE_GB", "1000000000")
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1), "{}", text(&out));
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(
        err.contains("refusing to build") && err.contains("free"),
        "{err}"
    );
    assert_eq!(err.lines().filter(|l| l.contains("refusing")).count(), 1);
    assert!(!sb.out.exists(), "cargo ran");
    assert!(sb.managed_dirs().is_empty(), "a target directory was made");
    assert!(!sb.runs().exists(), "a run was recorded");
}

#[test]
fn a_query_command_makes_no_directory_and_records_nothing() {
    let sb = sandbox();
    let out = sb
        .motus()
        .args(["metadata", "--format-version", "1"])
        .output()
        .unwrap();
    // The fake exits 101 for `metadata`; it is passed through, silently.
    assert_eq!(out.status.code(), Some(101), "{}", text(&out));
    assert!(!String::from_utf8_lossy(&out.stderr).contains("using jobs"));
    assert!(sb.managed_dirs().is_empty());
    assert!(!sb.runs().exists());
}

#[test]
fn the_name_of_the_data_folder_override_is_the_librarys() {
    // No MOTUS_HOME and no LOCALAPPDATA: the program says why instead of writing somewhere. APPDATA
    // is removed too, so no carry-over from the folder of Motus 0.2 reaches the real one.
    let sb = sandbox();
    let out = sb
        .motus()
        .env_remove("MOTUS_HOME")
        .env_remove("LOCALAPPDATA")
        .env_remove("APPDATA")
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1), "{}", text(&out));
    assert!(text(&out).contains("MOTUS_HOME"), "{}", text(&out));
}
