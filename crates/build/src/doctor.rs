//! `motus build doctor`: what the governor needs, as one line per check, each ok, warn or fail.
//! It reads and creates (the root folder) and runs `--version` of the tools; it deletes nothing.
//!
//! Deviation: the original printed a report with sections and a JSON form, and also checked its
//! swarm's shared cache, remote cache profile and `CARGO_HOME`; none of that is local to this
//! machine's builds. Here every check is a [`Check`], and the report is `ok` when none failed.

use std::path::{Path, PathBuf};

use crate::config::Settings;
use crate::{cargo, disk, managed, policy, project, sccache};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Ok,
    Warn,
    Fail,
}

impl Status {
    pub fn label(self) -> &'static str {
        match self {
            Status::Ok => "ok",
            Status::Warn => "warn",
            Status::Fail => "fail",
        }
    }
}

#[derive(Debug, Clone)]
pub struct Check {
    pub name: &'static str,
    pub status: Status,
    pub detail: String,
}

#[derive(Debug, Clone, Default)]
pub struct Report {
    pub checks: Vec<Check>,
}

impl Report {
    fn add(&mut self, name: &'static str, status: Status, detail: impl Into<String>) {
        self.checks.push(Check {
            name,
            status,
            detail: detail.into(),
        });
    }

    /// True when no check failed (a warning does not fail the report).
    pub fn ok(&self) -> bool {
        self.checks.iter().all(|c| c.status != Status::Fail)
    }
}

/// Runs every check. `avoid` is the folders a PATH search must not take a program from (as for
/// [`cargo::locate`]); `cwd` is where the command was run.
pub fn run(settings: &Settings, cwd: &Path, avoid: &[PathBuf]) -> Report {
    let mut report = Report::default();

    report.add("settings", Status::Ok, settings.sources.join(" < "));
    for warning in &settings.warnings {
        report.add("settings", Status::Warn, warning.clone());
    }
    report.add(
        "job cap",
        Status::Ok,
        format!(
            "{} (a run gets the lower of this and what it asks for)",
            settings.jobs
        ),
    );

    let cargo_bin = match cargo::locate(&settings.cargo, avoid) {
        Ok(path) => match cargo::version(&path) {
            Some(version) => {
                report.add(
                    "cargo",
                    Status::Ok,
                    format!("{version}  [{}]", path.display()),
                );
                Some(path)
            }
            None => {
                report.add(
                    "cargo",
                    Status::Fail,
                    format!("{} was found but `--version` failed", path.display()),
                );
                Some(path)
            }
        },
        Err(e) => {
            report.add("cargo", Status::Fail, format!("{e:#}"));
            None
        }
    };

    match cargo::find_on_path("rustc", avoid) {
        Some(path) => match cargo::version(&path) {
            Some(version) => report.add(
                "rustc",
                Status::Ok,
                format!("{version}  [{}]", path.display()),
            ),
            None => report.add(
                "rustc",
                Status::Warn,
                format!("{} was found but `--version` failed", path.display()),
            ),
        },
        None => report.add("rustc", Status::Warn, "rustc.exe not found on PATH"),
    }

    sccache_check(&mut report, settings, avoid);

    match project::detect(cargo_bin.as_deref(), cwd) {
        Some(p) => {
            let target = policy::managed_target_dir(&settings.root, &p.workspace_root);
            let state = if managed::read(&target).is_some() {
                "marked"
            } else {
                "not created yet"
            };
            let mut detail = format!(
                "{} (found by {}); its target directory {} is {state}",
                p.workspace_root.display(),
                p.detected_by,
                target.display()
            );
            let status = if p.detected_by == "cargo metadata" {
                Status::Ok
            } else {
                detail.push_str("; `cargo metadata --no-deps` failed here, run it to see why");
                Status::Warn
            };
            report.add("project", status, detail);
        }
        None => report.add(
            "project",
            Status::Warn,
            format!("no Cargo project in {}", cwd.display()),
        ),
    }

    match std::fs::create_dir_all(&settings.root) {
        Ok(()) => report.add(
            "root",
            Status::Ok,
            format!("{} exists and can be created in", settings.root.display()),
        ),
        Err(e) => report.add(
            "root",
            Status::Fail,
            format!("cannot create {}: {e}", settings.root.display()),
        ),
    }

    match disk::free_space(&settings.root) {
        Some(free) => {
            let verdict =
                policy::free_space_verdict(Some(free), settings.min_free_bytes(), &settings.root);
            match verdict {
                Ok(()) => report.add(
                    "free space",
                    Status::Ok,
                    format!(
                        "{} free, minimum {} (min_free_gb)",
                        disk::human(free),
                        disk::human(settings.min_free_bytes())
                    ),
                ),
                Err(why) => report.add("free space", Status::Fail, why),
            }
        }
        None => report.add(
            "free space",
            Status::Warn,
            "the volume of the root could not be asked; the check before a build is skipped",
        ),
    }
    report
}

fn sccache_check(report: &mut Report, settings: &Settings, avoid: &[PathBuf]) {
    if !settings.sccache {
        report.add("sccache", Status::Ok, "off (sccache = false)");
        return;
    }
    let missing = if settings.sccache_required {
        Status::Fail
    } else {
        Status::Warn
    };
    match sccache::locate(&settings.sccache_binary, avoid) {
        Some(path) => {
            let version = cargo::version(&path);
            match (&version, sccache::show_stats(&path)) {
                (Some(v), Ok(_)) => {
                    report.add("sccache", Status::Ok, format!("{v}  [{}]", path.display()))
                }
                (_, Err(e)) => report.add(
                    "sccache",
                    Status::Warn,
                    format!("{}: `--show-stats` failed: {e:#}", path.display()),
                ),
                (None, Ok(_)) => report.add(
                    "sccache",
                    Status::Warn,
                    format!("{} was found but `--version` failed", path.display()),
                ),
            }
        }
        None => report.add(
            "sccache",
            missing,
            format!(
                "'{}' not found; builds run without it{}",
                settings.sccache_binary,
                if settings.sccache_required {
                    " (sccache_required is set)"
                } else {
                    ""
                }
            ),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A script standing in for a program that prints `text` for `--version` and succeeds for
    /// anything else.
    fn fake(dir: &Path, name: &str, text: &str) -> PathBuf {
        let path = dir.join(name);
        std::fs::write(&path, format!("@echo off\r\necho {text}\r\nexit /b 0\r\n")).unwrap();
        path
    }

    fn settings(dir: &Path, cargo: &Path) -> Settings {
        let mut s = Settings::defaults(dir);
        s.cargo = cargo.to_string_lossy().into_owned();
        s.sccache = false;
        s.min_free_gb = 0.0;
        s
    }

    fn status_of(report: &Report, name: &str) -> Status {
        report
            .checks
            .iter()
            .find(|c| c.name == name)
            .unwrap_or_else(|| panic!("no check {name}"))
            .status
    }

    #[test]
    fn a_healthy_setup_has_no_failure() {
        let tmp = tempfile::tempdir().unwrap();
        let cargo = fake(tmp.path(), "cargo.cmd", "cargo 0.0.0-fake");
        let s = settings(tmp.path(), &cargo);
        let r = run(&s, tmp.path(), &[]);
        assert!(r.ok(), "{:?}", r.checks);
        assert_eq!(status_of(&r, "cargo"), Status::Ok);
        assert_eq!(status_of(&r, "root"), Status::Ok);
        assert_eq!(status_of(&r, "free space"), Status::Ok);
        assert_eq!(status_of(&r, "sccache"), Status::Ok);
        assert_eq!(status_of(&r, "job cap"), Status::Ok);
        assert!(s.root.is_dir(), "the root is made");
    }

    #[test]
    fn a_missing_cargo_fails_the_report() {
        let tmp = tempfile::tempdir().unwrap();
        let s = settings(tmp.path(), &tmp.path().join("nowhere").join("cargo.exe"));
        let r = run(&s, tmp.path(), &[]);
        assert!(!r.ok());
        assert_eq!(status_of(&r, "cargo"), Status::Fail);
    }

    #[test]
    fn a_cargo_that_will_not_say_its_version_fails() {
        let tmp = tempfile::tempdir().unwrap();
        let cargo = tmp.path().join("cargo.cmd");
        std::fs::write(&cargo, "@echo off\r\nexit /b 1\r\n").unwrap();
        let r = run(&settings(tmp.path(), &cargo), tmp.path(), &[]);
        assert_eq!(status_of(&r, "cargo"), Status::Fail);
    }

    #[test]
    fn too_little_free_space_fails_and_an_unwritable_root_fails() {
        let tmp = tempfile::tempdir().unwrap();
        let cargo = fake(tmp.path(), "cargo.cmd", "cargo 0.0.0-fake");
        let mut s = settings(tmp.path(), &cargo);
        s.min_free_gb = 1e9;
        let r = run(&s, tmp.path(), &[]);
        assert_eq!(status_of(&r, "free space"), Status::Fail);
        assert!(!r.ok());

        // A file where the root's parent folder should be: the root cannot be created.
        let blocker = tmp.path().join("blocker");
        std::fs::write(&blocker, "x").unwrap();
        let mut s = settings(tmp.path(), &cargo);
        s.root = blocker.join("targets");
        let r = run(&s, tmp.path(), &[]);
        assert_eq!(status_of(&r, "root"), Status::Fail);
    }

    #[test]
    fn sccache_missing_warns_unless_it_is_required() {
        let tmp = tempfile::tempdir().unwrap();
        let cargo = fake(tmp.path(), "cargo.cmd", "cargo 0.0.0-fake");
        let mut s = settings(tmp.path(), &cargo);
        s.sccache = true;
        s.sccache_binary = tmp
            .path()
            .join("none")
            .join("sccache.exe")
            .to_string_lossy()
            .into_owned();
        let r = run(&s, tmp.path(), &[]);
        assert_eq!(status_of(&r, "sccache"), Status::Warn);
        assert!(r.ok(), "a warning does not fail the report");
        s.sccache_required = true;
        let r = run(&s, tmp.path(), &[]);
        assert_eq!(status_of(&r, "sccache"), Status::Fail);
    }

    #[test]
    fn sccache_found_is_ok_and_settings_warnings_are_carried() {
        let tmp = tempfile::tempdir().unwrap();
        let cargo = fake(tmp.path(), "cargo.cmd", "cargo 0.0.0-fake");
        let sccache = fake(tmp.path(), "sccache.cmd", "sccache 0.0.0-fake");
        let mut s = settings(tmp.path(), &cargo);
        s.sccache = true;
        s.sccache_binary = sccache.to_string_lossy().into_owned();
        s.warnings.push("a.toml sets root, which is ignored".into());
        let r = run(&s, tmp.path(), &[]);
        assert_eq!(status_of(&r, "sccache"), Status::Ok);
        assert!(
            r.checks
                .iter()
                .any(|c| c.name == "settings" && c.status == Status::Warn)
        );
    }

    #[test]
    fn a_project_is_found_by_walking_up_when_cargo_metadata_cannot() {
        let tmp = tempfile::tempdir().unwrap();
        let cargo = tmp.path().join("cargo.cmd");
        // Answers --version, fails everything else (so `metadata` fails).
        std::fs::write(
            &cargo,
            "@echo off\r\nif \"%1\"==\"--version\" (echo cargo 0.0.0-fake & exit /b 0)\r\nexit /b 101\r\n",
        )
        .unwrap();
        let ws = tmp.path().join("ws");
        std::fs::create_dir_all(&ws).unwrap();
        std::fs::write(ws.join("Cargo.toml"), "[package]\nname = \"x\"\n").unwrap();
        let r = run(&settings(tmp.path(), &cargo), &ws, &[]);
        assert_eq!(status_of(&r, "project"), Status::Warn);
        let none = run(&settings(tmp.path(), &cargo), tmp.path(), &[]);
        assert_eq!(status_of(&none, "project"), Status::Warn);
    }
}
