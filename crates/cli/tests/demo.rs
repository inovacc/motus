//! The demo cases of the build governor (`demo/README.md`): `motus build` driven through the
//! three projects under `demo/` with the real Cargo. The projects are copied to a temporary
//! folder and `MOTUS_HOME` points there, so the real data folder and `demo/` itself stay as they
//! are.
//!
//! Deviation: the source's runner was a PowerShell script that counted the expectations that did
//! not hold. Here the cases are a test of the program, and an expectation that does not hold
//! fails it. One test runs every case in order, because the cases build on each other and so
//! that only one Cargo compiles at a time.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use serde_json::Value;

struct Demo {
    _root: tempfile::TempDir,
    projects: PathBuf,
    home: PathBuf,
}

fn copy_tree(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for item in std::fs::read_dir(from).unwrap() {
        let item = item.unwrap();
        let name = item.file_name();
        // A `target` or a lock file someone left in `demo/` is not part of the fixture.
        if name == "target" || name == "Cargo.lock" {
            continue;
        }
        let dest = to.join(&name);
        if item.file_type().unwrap().is_dir() {
            copy_tree(&item.path(), &dest);
        } else {
            std::fs::copy(item.path(), dest).unwrap();
        }
    }
}

impl Demo {
    fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        let projects = root.path().join("demo");
        let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../demo");
        copy_tree(&fixtures, &projects);
        let home = root.path().join("home");
        std::fs::create_dir_all(&home).unwrap();
        // The user's own settings of the sandbox: a cap of 2 jobs, no sccache, a 7-day age rule.
        std::fs::write(
            home.join("build.toml"),
            "jobs = 2
sccache = false
min_free_gb = 0
max_age_days = 7
",
        )
        .unwrap();
        Demo {
            _root: root,
            projects,
            home,
        }
    }

    /// `motus build <args>` in `folder` (relative to the copied `demo/`), with the real Cargo
    /// from PATH, the sandbox's `build.toml` and nothing of the machine's own settings.
    fn motus(&self, folder: &str, args: &[&str]) -> Command {
        let mut c = Command::new(env!("CARGO_BIN_EXE_motus"));
        c.arg("build")
            .args(args)
            .current_dir(self.projects.join(folder))
            .env("MOTUS_HOME", &self.home);
        for name in [
            "MOTUS_BUILD_CARGO",
            "MOTUS_BUILD_JOBS",
            "MOTUS_BUILD_SCCACHE",
            "MOTUS_BUILD_MIN_FREE_GB",
            "MOTUS_BUILD_MAX_AGE_DAYS",
            "MOTUS_BUILD_ROOT",
            "MOTUS_BUILD_INCREMENTAL",
            "MOTUS_BUILD_SCCACHE_BINARY",
            "MOTUS_BUILD_MAX_TOTAL_GB",
            "CARGO_TARGET_DIR",
            "CARGO_BUILD_JOBS",
            "CARGO_INCREMENTAL",
            "RUSTC_WRAPPER",
            "RUSTC",
            "RUSTC_WORKSPACE_WRAPPER",
            "RUSTFLAGS",
            "CARGO_ENCODED_RUSTFLAGS",
            "CARGO_BUILD_TARGET",
        ] {
            c.env_remove(name);
        }
        c
    }

    fn run(&self, case: &str, folder: &str, args: &[&str]) -> Output {
        let out = self.motus(folder, args).output().unwrap();
        println!(
            "CASE {case}  > motus build {}   (in {folder})",
            args.join(" ")
        );
        for line in text(&out).lines() {
            println!("    | {line}");
        }
        out
    }

    fn targets(&self) -> PathBuf {
        self.home.join("build").join("targets")
    }

    /// The managed directory whose name starts with `<name>-`, if there is one.
    fn managed(&self, name: &str) -> Option<PathBuf> {
        let prefix = format!("{name}-");
        std::fs::read_dir(self.targets())
            .ok()?
            .flatten()
            .map(|e| e.path())
            .find(|p| {
                p.is_dir()
                    && p.file_name()
                        .is_some_and(|n| n.to_string_lossy().starts_with(&prefix))
            })
    }

    fn runs(&self) -> Vec<Value> {
        std::fs::read_to_string(self.home.join("build").join("runs.jsonl"))
            .unwrap_or_default()
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect()
    }

    fn last_run(&self) -> Value {
        self.runs().pop().expect("a run was recorded")
    }

    /// A managed directory nobody used since `last_used`.
    fn stale(&self, name: &str, last_used: &str) -> PathBuf {
        let dir = self.targets().join(name);
        std::fs::create_dir_all(dir.join("debug")).unwrap();
        std::fs::write(dir.join("debug").join("blob.bin"), vec![0u8; 4096]).unwrap();
        let marker = format!(
            r#"{{"managed_by":"motus","version":1,"workspace_root":"C:\\old\\{name}","created_at":"{last_used}","last_used_at":"{last_used}"}}"#
        );
        std::fs::write(dir.join(".managed-target.json"), marker).unwrap();
        dir
    }
}

fn text(o: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    )
}

fn would_delete(report: &str, name: &str) -> bool {
    report
        .lines()
        .any(|l| l.contains("WOULD DELETE") && l.contains(name))
}

#[test]
fn the_demo_cases_hold_with_the_real_cargo() {
    let demo = Demo::new();

    // 1. doctor in a single-crate project.
    let out = demo.run("1", "hello", &["doctor"]);
    let said = text(&out);
    assert_eq!(out.status.code(), Some(0), "{said}");
    assert!(said.contains("found by cargo metadata"), "{said}");
    assert!(said.contains("not created yet"), "{said}");

    // 2. First build: managed directory, marker, the binary, a record; no `target` in the project.
    let out = demo.run("2", "hello", &[]);
    let said = text(&out);
    assert_eq!(out.status.code(), Some(0), "{said}");
    let hello = demo
        .managed("hello")
        .expect("a managed directory for hello");
    let marker: Value = serde_json::from_str(
        &std::fs::read_to_string(hello.join(".managed-target.json")).expect("the marker"),
    )
    .unwrap();
    assert_eq!(marker["managed_by"], "motus");
    assert!(
        marker["workspace_root"]
            .as_str()
            .is_some_and(|r| r.ends_with("hello")),
        "{marker}"
    );
    assert!(!demo.projects.join("hello").join("target").exists());
    assert!(hello.join("debug").join("hello.exe").is_file());
    assert_eq!(demo.runs().len(), 1);
    assert!(said.contains("duration="), "{said}");
    assert!(said.contains("cargo exit code=0"), "{said}");

    // 3. A workspace member: the root is the workspace, `motus.toml` lowers the jobs, and the
    //    key a repository may not set is named.
    let out = demo.run("3", "workspace/crates/cli", &["check", "-p", "cli"]);
    let said = text(&out);
    assert_eq!(out.status.code(), Some(0), "{said}");
    assert!(
        demo.managed("workspace").is_some(),
        "no directory for the workspace"
    );
    assert!(
        demo.managed("cli").is_none(),
        "the member got its own directory"
    );
    assert_eq!(demo.last_run()["jobs"], 1);
    assert!(
        said.contains("max_age_days") && said.contains("ignored"),
        "{said}"
    );
    assert!(said.contains("incremental=enabled"), "{said}");

    // 4. The lower of the request and the cap is used, in both directions.
    let out = demo.run("4", "workspace", &["--jobs", "3", "check", "-p", "greeter"]);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out));
    assert_eq!(
        demo.last_run()["jobs"],
        1,
        "--jobs raised the repository's 1"
    );
    let out = demo.run("4", "hello", &["--jobs", "1", "check"]);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out));
    assert_eq!(
        demo.last_run()["jobs"],
        1,
        "--jobs did not lower the cap of 2"
    );
    let out = demo.run("4", "hello", &["check"]);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out));
    assert_eq!(demo.last_run()["jobs"], 2);
    // A variable of the person's own shell is above the repository's file (the design's order).
    let out = demo
        .motus("workspace", &["check", "-p", "greeter"])
        .env("MOTUS_BUILD_JOBS", "2")
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0), "{}", text(&out));
    assert_eq!(demo.last_run()["jobs"], 2);

    // 5. A project that does not compile: Cargo's text and exit code come through.
    let out = demo.run("5", "broken", &[]);
    let said = text(&out);
    assert_eq!(out.status.code(), Some(101), "{said}");
    assert!(
        said.contains("E0308") || said.contains("mismatched types"),
        "{said}"
    );
    assert!(said.contains("cargo exit code=101"), "{said}");
    let last = demo.last_run();
    assert_eq!(last["command"], "build");
    assert_eq!(last["exit_code"], 101);

    // 6. Stats: the three directories and the failed run among the last ones.
    let out = demo.run("6", "hello", &["target", "stats"]);
    let said = text(&out);
    assert_eq!(out.status.code(), Some(0), "{said}");
    assert!(said.contains("Managed target directories: 3"), "{said}");
    assert!(said.contains("exit 101"), "{said}");

    // 7. A query command: Cargo's JSON alone on stdout, nothing recorded.
    let before = demo.runs().len();
    let out = demo.run(
        "7",
        "workspace",
        &["metadata", "--no-deps", "--format-version", "1"],
    );
    assert_eq!(out.status.code(), Some(0), "{}", text(&out));
    let meta: Value = serde_json::from_slice(&out.stdout).expect("stdout is JSON and nothing else");
    assert!(
        meta["workspace_root"]
            .as_str()
            .is_some_and(|r| r.ends_with("workspace")),
        "{meta}"
    );
    assert_eq!(demo.runs().len(), before, "the query was recorded");

    // 8. sccache off and a wrapper in the environment that does not exist. The source is
    //    changed first, so the compiler has to run and would go through the wrapper.
    let main = demo.projects.join("hello").join("src").join("main.rs");
    let mut source = std::fs::read_to_string(&main).unwrap();
    source.push_str(
        "// changed for case 8
",
    );
    std::fs::write(&main, source).unwrap();
    let out = demo
        .motus("hello", &["check"])
        .env("RUSTC_WRAPPER", r"C:\does\not\exist\sccache.exe")
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0), "{}", text(&out));

    // 9. Cleanup: two stale managed directories, one without a marker, a loose file.
    let stale_a = demo.stale("stale-a-1111111111111111", "2025-01-01T00:00:00Z");
    let stale_b = demo.stale("stale-b-2222222222222222", "2025-06-01T00:00:00Z");
    let decoy = demo.targets().join("someone-elses-dir");
    std::fs::create_dir_all(&decoy).unwrap();
    std::fs::write(decoy.join("important.bin"), vec![0u8; 4096]).unwrap();
    let loose = demo.targets().join("loose-file.txt");
    std::fs::write(&loose, "not a directory").unwrap();

    let out = demo.run("9", "hello", &["target", "clean"]);
    let said = text(&out);
    assert_eq!(out.status.code(), Some(0), "{said}");
    assert!(
        said.contains("dry run") && said.contains("Nothing deleted"),
        "{said}"
    );
    assert!(would_delete(&said, "stale-a-"), "{said}");
    assert!(would_delete(&said, "stale-b-"), "{said}");
    assert!(!would_delete(&said, "hello-"), "{said}");
    assert!(!would_delete(&said, "workspace-"), "{said}");
    assert!(
        said.lines()
            .any(|l| l.contains("SKIPPED") && l.contains("someone-elses-dir")),
        "{said}"
    );
    assert!(stale_a.exists() && stale_b.exists() && decoy.exists());

    let out = demo.run(
        "9",
        "hello",
        &["target", "clean", "--dry-run", "--max-total-gb", "0"],
    );
    let said = text(&out);
    assert!(would_delete(&said, "stale-a-"), "{said}");
    assert!(would_delete(&said, "workspace-"), "{said}");
    assert!(
        !would_delete(&said, "hello-"),
        "the current workspace: {said}"
    );
    assert!(stale_a.exists() && demo.managed("workspace").is_some());

    let out = demo.run(
        "9",
        "hello",
        &["target", "clean", "--delete", "--older-than", "30"],
    );
    assert_eq!(out.status.code(), Some(0), "{}", text(&out));
    assert!(!stale_a.exists() && !stale_b.exists(), "stale ones stayed");
    assert!(
        decoy.join("important.bin").is_file(),
        "the decoy was touched"
    );
    assert!(loose.is_file(), "the loose file was touched");
    assert!(demo.managed("hello").is_some() && demo.managed("workspace").is_some());
    assert!(demo.managed("broken").is_some());

    // The fixtures in the repository were never built in.
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../demo");
    for project in ["hello", "workspace", "broken"] {
        assert!(!fixtures.join(project).join("target").exists());
    }
}
