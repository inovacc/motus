//! End to end for the governor's own commands (`motus build target ...`, `motus build doctor`)
//! and for sccache in a run. Every run of the program has `MOTUS_HOME` in a sandbox temp folder,
//! and `cargo` and `sccache` are fakes compiled with `rustc`: nothing touches the real data
//! folder, no real server is started, and nothing real is deleted.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::OnceLock;

use tempfile::TempDir;

const FAKE_CARGO_SRC: &str = r#"
use std::io::Write;
fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("metadata") => std::process::exit(101),
        Some("--version") => { println!("cargo 0.0.0-fake"); return; }
        _ => {}
    }
    let out = std::env::var("FAKE_CARGO_OUT").expect("FAKE_CARGO_OUT");
    let mut record = format!("args={}\n", args.join(" "));
    for k in ["CARGO_BUILD_JOBS", "CARGO_TARGET_DIR", "RUSTC_WRAPPER"] {
        record.push_str(&format!("{}={}\n", k, std::env::var(k).unwrap_or_default()));
    }
    let mut f = std::fs::OpenOptions::new().create(true).append(true).open(out).unwrap();
    f.write_all(record.as_bytes()).unwrap();
}
"#;

const FAKE_SCCACHE_SRC: &str = r#"
use std::io::Write;
fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let log = |what: &str| {
        if let Ok(p) = std::env::var("FAKE_SCCACHE_LOG") {
            let mut f = std::fs::OpenOptions::new().create(true).append(true).open(p).unwrap();
            writeln!(f, "{what}").unwrap();
        }
    };
    match args.first().map(String::as_str) {
        Some("--version") => println!("sccache 0.0.0-fake"),
        Some("--start-server") => {
            log("start");
            if std::env::var_os("FAKE_SCCACHE_BROKEN").is_some() {
                eprintln!("could not create process");
                std::process::exit(1);
            }
        }
        Some("--stop-server") => log("stop"),
        Some("--show-stats") => {
            log("stats");
            println!("Compile requests                      4");
            println!("Cache hits                            3");
            println!("Cache misses                          1");
        }
        _ => std::process::exit(2),
    }
}
"#;

fn compile(name: &str, src: &str) -> PathBuf {
    let dir = Box::leak(Box::new(tempfile::tempdir().expect("tempdir")));
    let file = dir.path().join(format!("{name}.rs"));
    std::fs::write(&file, src).unwrap();
    let exe = dir.path().join(format!("{name}.exe"));
    let status = Command::new("rustc")
        .args(["--edition", "2021", "-o"])
        .arg(&exe)
        .arg(&file)
        .status()
        .expect("rustc must be runnable to build the fakes");
    assert!(status.success(), "rustc failed to build {name}");
    exe
}

fn fake_cargo() -> &'static Path {
    static BIN: OnceLock<PathBuf> = OnceLock::new();
    BIN.get_or_init(|| compile("cargo", FAKE_CARGO_SRC))
}

fn fake_sccache() -> &'static Path {
    static BIN: OnceLock<PathBuf> = OnceLock::new();
    BIN.get_or_init(|| compile("sccache", FAKE_SCCACHE_SRC))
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
    /// `motus build <args>` in the project, every setting of the machine removed or pinned.
    fn motus(&self, args: &[&str]) -> Command {
        let mut c = Command::new(env!("CARGO_BIN_EXE_motus"));
        c.arg("build")
            .args(args)
            .current_dir(&self.project)
            .env("MOTUS_HOME", &self.home)
            .env("MOTUS_BUILD_CARGO", fake_cargo())
            .env("MOTUS_BUILD_JOBS", "3")
            .env("MOTUS_BUILD_SCCACHE", "0")
            .env("MOTUS_BUILD_MIN_FREE_GB", "0")
            .env("FAKE_CARGO_OUT", &self.out)
            .env_remove("MOTUS_BUILD_ROOT")
            .env_remove("MOTUS_BUILD_SCCACHE_BINARY")
            .env_remove("MOTUS_BUILD_MAX_AGE_DAYS")
            .env_remove("MOTUS_BUILD_MAX_TOTAL_GB")
            .env_remove("CARGO_TARGET_DIR")
            .env_remove("RUSTC_WRAPPER");
        c
    }

    fn targets(&self) -> PathBuf {
        self.home.join("build").join("targets")
    }

    fn runs(&self) -> PathBuf {
        self.home.join("build").join("runs.jsonl")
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

    /// A directory under the governor root with a valid marker.
    fn marked(&self, name: &str, last_used: &str) -> PathBuf {
        let dir = self.targets().join(name);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("artifact.bin"), vec![0u8; 64]).unwrap();
        let marker = format!(
            r#"{{"managed_by":"motus","version":1,"workspace_root":"C:\\elsewhere\\{name}","created_at":"{last_used}","last_used_at":"{last_used}"}}"#
        );
        std::fs::write(dir.join(".managed-target.json"), marker).unwrap();
        dir
    }

    /// The three kinds of directory that must never be deleted: no marker, a malformed marker,
    /// another owner's marker. Returns them in that order.
    fn untouchable(&self) -> [PathBuf; 3] {
        let plain = self.targets().join("plain-someones-files");
        std::fs::create_dir_all(&plain).unwrap();
        std::fs::write(plain.join("precious.txt"), "keep").unwrap();
        let broken = self.targets().join("broken-marker");
        std::fs::create_dir_all(&broken).unwrap();
        std::fs::write(broken.join(".managed-target.json"), "{ not json").unwrap();
        std::fs::write(broken.join("precious.txt"), "keep").unwrap();
        let foreign = self.targets().join("foreign-owner");
        std::fs::create_dir_all(&foreign).unwrap();
        std::fs::write(
            foreign.join(".managed-target.json"),
            r#"{"managed_by":"someone-else","version":1,"workspace_root":"C:\\x","created_at":"2020-01-01T00:00:00Z","last_used_at":"2020-01-01T00:00:00Z"}"#,
        )
        .unwrap();
        std::fs::write(foreign.join("precious.txt"), "keep").unwrap();
        [plain, broken, foreign]
    }
}

fn text(o: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    )
}

fn stdout(o: &Output) -> String {
    String::from_utf8_lossy(&o.stdout).into_owned()
}

/// Every path under `dir` with its size, sorted: two equal listings mean nothing changed.
fn tree(dir: &Path) -> Vec<(String, u64)> {
    fn walk(base: &Path, dir: &Path, out: &mut Vec<(String, u64)>) {
        let Ok(rd) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in rd.flatten() {
            let path = entry.path();
            let meta = std::fs::symlink_metadata(&path).unwrap();
            out.push((
                path.strip_prefix(base).unwrap().display().to_string(),
                meta.len(),
            ));
            if meta.is_dir() {
                walk(base, &path, out);
            }
        }
    }
    let mut out = Vec::new();
    walk(dir, dir, &mut out);
    out.sort();
    out
}

#[test]
fn target_list_shows_marked_directories_apart_from_the_others() {
    let sb = sandbox();
    sb.marked("alpha-1111111111111111", "2026-01-01T00:00:00Z");
    sb.marked("beta-2222222222222222", "2026-02-01T00:00:00Z");
    sb.untouchable();
    let out = sb.motus(&["target", "list"]).output().unwrap();
    assert_eq!(out.status.code(), Some(0), "{}", text(&out));
    let listing = stdout(&out);
    let (managed, unmanaged) = listing
        .split_once("Not managed")
        .unwrap_or_else(|| panic!("no 'Not managed' section: {listing}"));
    for name in ["alpha-1111111111111111", "beta-2222222222222222"] {
        assert!(managed.contains(name), "{name} missing: {listing}");
        assert!(!unmanaged.contains(name), "{name} listed as not managed");
    }
    for name in ["plain-someones-files", "broken-marker", "foreign-owner"] {
        assert!(unmanaged.contains(name), "{name} missing: {listing}");
        assert!(
            !managed.contains(name),
            "{name} listed as managed: {listing}"
        );
    }
}

#[test]
fn a_dry_run_lists_only_marked_directories_and_deletes_nothing() {
    let sb = sandbox();
    sb.marked("alpha-1111111111111111", "2020-01-01T00:00:00Z");
    sb.marked("beta-2222222222222222", "2020-02-01T00:00:00Z");
    sb.untouchable();
    std::fs::write(sb.targets().join("loose-file"), "x").unwrap();
    let before = tree(&sb.home);
    let out = sb
        .motus(&["target", "clean", "--dry-run", "--all"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0), "{}", text(&out));
    assert_eq!(before, tree(&sb.home), "the dry run changed the tree");
    let report = stdout(&out);
    let would: Vec<&str> = report
        .lines()
        .filter(|l| l.contains("WOULD DELETE"))
        .collect();
    assert_eq!(would.len(), 2, "{report}");
    assert!(
        would
            .iter()
            .all(|l| l.contains("alpha-") || l.contains("beta-"))
    );
    for name in [
        "plain-someones-files",
        "broken-marker",
        "foreign-owner",
        "loose-file",
    ] {
        let line = report
            .lines()
            .find(|l| l.contains("SKIPPED") && l.contains(name))
            .unwrap_or_else(|| panic!("{name} not named as skipped: {report}"));
        assert!(line.contains("not touched"), "{line}");
    }
    assert!(report.contains("Nothing deleted (dry run)"));
}

#[test]
fn clean_deletes_a_marked_directory_and_names_every_other_as_skipped() {
    let sb = sandbox();
    let old = sb.marked("alpha-1111111111111111", "2020-01-01T00:00:00Z");
    let fresh = sb.marked("fresh-3333333333333333", &time_now());
    let [plain, broken, foreign] = sb.untouchable();
    // No flag: the limits of build.toml (14 days) decide, so only the old one goes.
    let out = sb.motus(&["target", "clean", "--delete"]).output().unwrap();
    assert_eq!(out.status.code(), Some(0), "{}", text(&out));
    assert!(!old.exists(), "the old marked directory is still there");
    assert!(
        fresh.join("artifact.bin").exists(),
        "a fresh one was deleted"
    );
    let report = stdout(&out);
    assert!(report.contains("Deleted 1 of 1"), "{report}");
    for (dir, reason) in [
        (&plain, "no marker file"),
        (&broken, "marker is malformed or not Motus's"),
        (&foreign, "marker is malformed or not Motus's"),
    ] {
        assert!(
            dir.join("precious.txt").exists(),
            "{} was touched",
            dir.display()
        );
        let name = dir.file_name().unwrap().to_string_lossy().into_owned();
        let line = report
            .lines()
            .find(|l| l.contains("SKIPPED") && l.contains(&name))
            .unwrap_or_else(|| panic!("{name} not named: {report}"));
        assert!(line.contains(reason), "{line}");
    }
    assert!(
        std::fs::read(broken.join(".managed-target.json")).unwrap() == b"{ not json",
        "a malformed marker was rewritten"
    );
}

/// The current time as the marker writes it, so a directory is "fresh" whenever the test runs.
fn time_now() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    // Days since 1970-01-01 to a civil date (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let year = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if month <= 2 { year + 1 } else { year };
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
        rem / 3600,
        rem % 3600 / 60,
        rem % 60
    )
}

#[test]
fn the_current_workspaces_own_directory_is_never_deleted() {
    let sb = sandbox();
    // Make the project's own managed directory by building once, then age its marker.
    let out = sb.motus(&["check"]).output().unwrap();
    assert_eq!(out.status.code(), Some(0), "{}", text(&out));
    let target = PathBuf::from(
        sb.fake_saw()
            .iter()
            .find(|(k, _)| k == "CARGO_TARGET_DIR")
            .unwrap()
            .1
            .clone(),
    );
    let text_marker = std::fs::read_to_string(target.join(".managed-target.json")).unwrap();
    let aged = text_marker
        .lines()
        .map(|l| {
            if l.contains("last_used_at") {
                "  \"last_used_at\": \"2020-01-01T00:00:00Z\",".to_string()
            } else {
                l.to_string()
            }
        })
        .collect::<Vec<_>>()
        .join("\n");
    std::fs::write(target.join(".managed-target.json"), aged).unwrap();
    let out = sb
        .motus(&["target", "clean", "--delete", "--all"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0), "{}", text(&out));
    assert!(
        target.is_dir(),
        "the current workspace's directory was deleted"
    );
    assert!(stdout(&out).contains("(this workspace)"));
}

#[test]
fn a_dangerous_root_is_refused_for_a_dry_run_and_for_a_real_clean() {
    let sb = sandbox();
    // The data folder itself as the root: refused, nothing deleted.
    let victim = sb.marked("looks-managed-1111111111111111", "2020-01-01T00:00:00Z");
    for args in [
        &["target", "clean", "--delete", "--all"][..],
        &["target", "clean", "--dry-run", "--all"],
    ] {
        let out = sb
            .motus(args)
            .env("MOTUS_BUILD_ROOT", &sb.home)
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(1), "{}", text(&out));
        assert!(
            String::from_utf8_lossy(&out.stderr).contains("refusing to clean"),
            "{}",
            text(&out)
        );
    }
    assert!(victim.join("artifact.bin").exists());

    // The user's profile as the root, and a drive root: a dry run only, so a broken refusal
    // could only read, never delete.
    let profile = std::env::var("USERPROFILE").expect("USERPROFILE");
    for root in [profile.as_str(), "C:\\"] {
        let out = sb
            .motus(&["target", "clean", "--dry-run", "--all"])
            .env("MOTUS_BUILD_ROOT", root)
            .env("USERPROFILE", &profile)
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(1), "{root}: {}", text(&out));
        assert!(String::from_utf8_lossy(&out.stderr).contains("refusing to clean"));
    }
}

#[test]
fn a_junction_under_the_root_is_not_followed_and_not_deleted() {
    let sb = sandbox();
    std::fs::create_dir_all(sb.targets()).unwrap();
    // A marked directory outside the root, and a junction to it inside.
    let outside = sb.root.path().join("outside");
    std::fs::create_dir_all(&outside).unwrap();
    std::fs::write(outside.join("precious.txt"), "keep").unwrap();
    std::fs::write(
        outside.join(".managed-target.json"),
        r#"{"managed_by":"motus","version":1,"workspace_root":"C:\\x","created_at":"2020-01-01T00:00:00Z","last_used_at":"2020-01-01T00:00:00Z"}"#,
    )
    .unwrap();
    let link = sb.targets().join("link-to-outside");
    let made = Command::new("cmd")
        .args(["/C", "mklink", "/J"])
        .arg(&link)
        .arg(&outside)
        .output()
        .unwrap();
    if !made.status.success() {
        eprintln!(
            "skipped: mklink /J failed: {}",
            String::from_utf8_lossy(&made.stdout)
        );
        return;
    }
    for args in [
        &["target", "clean", "--dry-run", "--all"][..],
        &["target", "clean", "--delete", "--all"],
    ] {
        let out = sb.motus(args).output().unwrap();
        assert_eq!(out.status.code(), Some(0), "{}", text(&out));
        let report = stdout(&out);
        let line = report
            .lines()
            .find(|l| l.contains("SKIPPED") && l.contains("link-to-outside"))
            .unwrap_or_else(|| panic!("the link is not named: {report}"));
        assert!(line.contains("symlink or junction"), "{line}");
        assert!(!report.contains("DELETE  link"), "{report}");
        assert!(
            outside.join("precious.txt").exists(),
            "the target was followed"
        );
        assert!(link.exists(), "the junction was deleted");
    }
    let listing = sb.motus(&["target", "list"]).output().unwrap();
    assert!(stdout(&listing).contains("link-to-outside"));
}

#[test]
fn doctor_exits_0_in_a_healthy_sandbox_and_1_without_cargo() {
    let sb = sandbox();
    let out = sb.motus(&["doctor"]).output().unwrap();
    assert_eq!(out.status.code(), Some(0), "{}", text(&out));
    let report = stdout(&out);
    for name in [
        "cargo",
        "root",
        "free space",
        "sccache",
        "job cap",
        "settings",
    ] {
        assert!(
            report.lines().any(|l| l.contains(name)),
            "no line for {name}: {report}"
        );
    }
    assert!(report.contains("cargo 0.0.0-fake"), "{report}");
    assert!(!report.contains("FAIL"), "{report}");

    let missing = sb.root.path().join("nowhere").join("cargo.exe");
    let out = sb
        .motus(&["doctor"])
        .env("MOTUS_BUILD_CARGO", &missing)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1), "{}", text(&out));
    assert!(
        stdout(&out)
            .lines()
            .any(|l| l.starts_with("[FAIL]") && l.contains("cargo")),
        "{}",
        text(&out)
    );
}

#[test]
fn doctor_fails_when_the_free_space_is_below_the_minimum() {
    let sb = sandbox();
    let out = sb
        .motus(&["doctor"])
        .env("MOTUS_BUILD_MIN_FREE_GB", "1000000000")
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1), "{}", text(&out));
    assert!(
        stdout(&out)
            .lines()
            .any(|l| l.starts_with("[FAIL]") && l.contains("free space"))
    );
}

#[test]
fn stats_counts_the_managed_directories_and_shows_the_last_runs() {
    let sb = sandbox();
    sb.marked("alpha-1111111111111111", "2026-01-01T00:00:00Z");
    sb.untouchable();
    let out = sb.motus(&["check"]).output().unwrap();
    assert_eq!(out.status.code(), Some(0), "{}", text(&out));
    let out = sb.motus(&["target", "stats"]).output().unwrap();
    assert_eq!(out.status.code(), Some(0), "{}", text(&out));
    let report = stdout(&out);
    // alpha, and the project's own directory made by the run.
    assert!(report.contains("Managed target directories: 2"), "{report}");
    assert!(
        report.contains("not managed entries (left alone): 3"),
        "{report}"
    );
    assert!(
        report.contains("free on the volume of the root"),
        "{report}"
    );
    assert!(
        report.contains("cargo check") && report.contains("jobs 3"),
        "{report}"
    );
}

#[test]
fn sccache_found_becomes_the_wrapper_and_the_record_says_so() {
    let sb = sandbox();
    let log = sb.root.path().join("sccache.log");
    let out = sb
        .motus(&["check"])
        .env("MOTUS_BUILD_SCCACHE", "1")
        .env("MOTUS_BUILD_SCCACHE_BINARY", fake_sccache())
        .env("FAKE_SCCACHE_LOG", &log)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0), "{}", text(&out));
    let saw = sb.fake_saw();
    let wrapper = &saw.iter().find(|(k, _)| k == "RUSTC_WRAPPER").unwrap().1;
    assert_eq!(
        PathBuf::from(wrapper),
        fake_sccache(),
        "the wrapper is not the program"
    );
    assert_eq!(sb.last_run()["sccache"], true);
    // The server was asked to start (the fake only logs it) and its counters were read.
    let calls = std::fs::read_to_string(&log).unwrap();
    assert!(
        calls.contains("start") && calls.contains("stats"),
        "{calls}"
    );
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(
        err.contains("sccache requests=4 hits=3 misses=1 hit rate=75%"),
        "{err}"
    );
    assert!(err.contains("sccache enabled"), "{err}");
}

#[test]
fn sccache_wanted_but_missing_is_one_warning_and_a_build_without_it() {
    let sb = sandbox();
    let missing = sb.root.path().join("nowhere").join("sccache.exe");
    let out = sb
        .motus(&["check"])
        .env("MOTUS_BUILD_SCCACHE", "1")
        .env("MOTUS_BUILD_SCCACHE_BINARY", &missing)
        .env("RUSTC_WRAPPER", "C:\\inherited\\wrapper.exe")
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0), "{}", text(&out));
    let err = String::from_utf8_lossy(&out.stderr);
    assert_eq!(
        err.lines()
            .filter(|l| l.contains("not found; building without it"))
            .count(),
        1,
        "{err}"
    );
    let saw = sb.fake_saw();
    assert_eq!(
        saw.iter().find(|(k, _)| k == "RUSTC_WRAPPER").unwrap().1,
        "",
        "an inherited wrapper must not survive a build that says it has none"
    );
    assert_eq!(sb.last_run()["sccache"], false);

    // `sccache_required` turns the same situation into a refusal before Cargo runs.
    std::fs::remove_file(&sb.out).unwrap();
    let out = sb
        .motus(&["check"])
        .env("MOTUS_BUILD_SCCACHE", "1")
        .env("MOTUS_BUILD_SCCACHE_BINARY", &missing)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0), "not required by default");
    std::fs::write(sb.home.join("build.toml"), "sccache_required = true\n").unwrap();
    std::fs::remove_file(&sb.out).unwrap();
    let out = sb
        .motus(&["check"])
        .env("MOTUS_BUILD_SCCACHE", "1")
        .env("MOTUS_BUILD_SCCACHE_BINARY", &missing)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1), "{}", text(&out));
    assert!(String::from_utf8_lossy(&out.stderr).contains("sccache_required"));
    assert!(!sb.out.exists(), "cargo ran");
}

#[test]
fn passthrough_still_reaches_cargo_next_to_the_governors_commands() {
    let sb = sandbox();
    for (args, want) in [
        (&["--release"][..], "build -j 3 --release"),
        (&["test", "-p", "demo"], "test -j 3 -p demo"),
        (&["--jobs", "2", "check"], "check -j 2"),
        (&[], "build -j 3"),
    ] {
        let _ = std::fs::remove_file(&sb.out);
        let out = sb.motus(args).output().unwrap();
        assert_eq!(out.status.code(), Some(0), "{args:?}: {}", text(&out));
        let saw = sb.fake_saw();
        assert_eq!(
            saw.iter().find(|(k, _)| k == "args").unwrap().1,
            want,
            "{args:?}"
        );
    }
}

#[test]
fn clean_without_delete_is_a_dry_run() {
    let sb = sandbox();
    sb.marked("alpha-1111111111111111", "2020-01-01T00:00:00Z");
    let before = tree(&sb.home);
    for args in [&["target", "clean"][..], &["target", "clean", "--all"]] {
        let out = sb.motus(args).output().unwrap();
        assert_eq!(out.status.code(), Some(0), "{}", text(&out));
        assert!(stdout(&out).contains("WOULD DELETE"), "{}", text(&out));
        assert_eq!(before, tree(&sb.home), "{args:?} changed the tree");
    }
    // The two flags contradict each other.
    let out = sb
        .motus(&["target", "clean", "--delete", "--dry-run"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2), "{}", text(&out));
    assert_eq!(before, tree(&sb.home));
}

#[test]
fn an_sccache_that_does_not_start_is_one_warning_and_a_build_without_it() {
    let sb = sandbox();
    let broken = || {
        sb.motus(&["check"])
            .env("MOTUS_BUILD_SCCACHE", "1")
            .env("MOTUS_BUILD_SCCACHE_BINARY", fake_sccache())
            .env("FAKE_SCCACHE_BROKEN", "1")
            .output()
            .unwrap()
    };
    let out = broken();
    assert_eq!(out.status.code(), Some(0), "{}", text(&out));
    let saw = sb.fake_saw();
    let wrapper = &saw.iter().find(|(k, _)| k == "RUSTC_WRAPPER").unwrap().1;
    assert_eq!(wrapper, "", "a wrapper that does not start reached Cargo");
    assert_eq!(sb.last_run()["sccache"], false);
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("building without it"), "{err}");
}
