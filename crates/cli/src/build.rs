//! `motus build`: the real Cargo under the governor (the `build` package). This file decides what
//! is printed and when; the choices (settings, target directory, job cap, records) are the
//! package's, and the paths come from here: Motus's data folder, which `MOTUS_HOME` moves.
//!
//! The package is `::build`, written with the leading `::` because this module has its name.

use std::ffi::OsString;
use std::process::ExitStatus;
use std::time::{Duration, Instant};

use std::path::PathBuf;

use ::build::config::Settings;
use ::build::project::Project;
use ::build::{cargo, disk, effective_jobs, managed, metrics, policy, proc, project, sccache};

use crate::commands::{BuildAction, BuildArgs};

/// What `motus build` exits with, and records, when Ctrl+C ended the run.
const INTERRUPTED_EXIT: i32 = 130;

pub(crate) fn say(message: impl AsRef<str>) {
    eprintln!("motus: {}", message.as_ref());
}

/// The process environment as text; a variable that is not Unicode cannot be a setting.
fn environment() -> Vec<(String, String)> {
    std::env::vars_os()
        .filter_map(|(k, v)| Some((k.into_string().ok()?, v.into_string().ok()?)))
        .collect()
}

/// Everything every `motus build` command starts from: the folder the governor's files live in,
/// the settings (read twice, see [`Context::load`]), the real Cargo when it was found, and the
/// project around the current folder.
pub(crate) struct Context {
    /// Motus's data folder (`MOTUS_HOME`, else `%LOCALAPPDATA%\Motus`).
    pub dir: PathBuf,
    pub cwd: PathBuf,
    pub settings: Settings,
    /// Folders a program found on `PATH` is never taken from: the current one and the
    /// repository around it.
    pub avoid: Vec<PathBuf>,
    /// The real Cargo, or why it was not found (a command may go on without it).
    pub cargo: Result<PathBuf, String>,
    pub project: Option<Project>,
}

impl Context {
    /// Settings twice: the real Cargo is needed to find the workspace, and the workspace's own
    /// file is part of the settings.
    pub fn load() -> Result<Context, motus::Error> {
        let dir = motus::data_dir()?;
        let cwd = std::env::current_dir()?;
        let first = Settings::load(&dir, &cwd, environment(), None)?;
        // A program found on PATH is never one inside the current folder or the repository
        // around it (the nearest manifest, found without running anything), which whoever wrote
        // them could have planted.
        let mut avoid = vec![cwd.clone()];
        avoid.extend(project::walk_up(&cwd));
        let cargo = cargo::locate(&first.cargo, &avoid).map_err(|e| format!("{e:#}"));
        let project = project::detect(cargo.as_deref().ok(), &cwd);
        let workspace = project.as_ref().map(|p| p.workspace_root.as_path());
        let settings = Settings::load(&dir, &cwd, environment(), workspace)?;
        // The final settings name the program that runs. They name the same one as the first
        // pass unless a layer that only the second pass reads (the repository's) changed it,
        // which that file may not do (`tests/build.rs` holds that).
        let cargo = if settings.cargo == first.cargo {
            cargo
        } else {
            avoid.extend(workspace.map(std::path::Path::to_path_buf));
            cargo::locate(&settings.cargo, &avoid).map_err(|e| format!("{e:#}"))
        };
        Ok(Context {
            dir,
            cwd,
            settings,
            avoid,
            cargo,
            project,
        })
    }

    pub fn print_warnings(&self) {
        for warning in &self.settings.warnings {
            say(format!("warning: {warning}"));
        }
    }
}

/// Runs a `motus build` command and returns the code to exit with. For Cargo it is its own,
/// passed through as the system gave it, 1 when the build was refused for want of disk space or
/// a directory that is not ours, 2 for a refused `--target-dir`, 130 after Ctrl+C. The governor's
/// own commands (`target`, `doctor`) are in `target.rs` and `doctor.rs`.
pub fn run(args: BuildArgs) -> Result<i32, motus::Error> {
    match args.action {
        Some(BuildAction::Doctor) => crate::doctor::run(Context::load()?),
        Some(BuildAction::Target(action)) => crate::target::run(Context::load()?, action),
        Some(BuildAction::VmSuite(v)) => vm_suite(Context::load()?, v),
        None => run_cargo_command(args),
    }
}

/// `motus build vm-suite`: the test set a virtual machine runs, from the current workspace, built
/// in the caller's environment (its `CARGO_TARGET_DIR`).
fn vm_suite(ctx: Context, args: crate::commands::VmSuiteArgs) -> Result<i32, motus::Error> {
    let cargo_bin = ctx.cargo.map_err(motus::Error::from)?;
    let Some(project) = ctx.project else {
        return Err("no Cargo workspace here".into());
    };
    let jobs = effective_jobs(args.jobs, ctx.settings.jobs);
    let suite = ::build::suite::bundle(
        &cargo_bin,
        &project.workspace_root,
        &args.out,
        jobs,
        env!("CARGO_PKG_VERSION"),
    )
    .map_err(|e| motus::Error::from(format!("{e:#}")))?;
    println!(
        "{}: {} steps, {} left out, {} files, at most {} s",
        args.out.display(),
        suite.entries.len(),
        suite.excluded.len(),
        suite.files.len() + 1,
        suite.total_timeout_s
    );
    Ok(0)
}

fn run_cargo_command(args: BuildArgs) -> Result<i32, motus::Error> {
    let ctx = Context::load()?;
    let Context {
        settings,
        avoid,
        cargo: cargo_bin,
        project,
        ..
    } = ctx;
    let cargo_bin = cargo_bin?;
    for warning in &settings.warnings {
        say(format!("warning: {warning}"));
    }

    let wanted = cargo::cargo_args(&args.cargo_args);
    let command = cargo::command_of(&wanted);
    let quiet = cargo::is_query(&command);
    let jobs = effective_jobs(args.jobs, settings.jobs);
    let (raw, lowered) = cargo::pin_jobs(&wanted, jobs);
    if lowered && !quiet {
        say(format!(
            "warning: a job count above {jobs} was lowered to {jobs}"
        ));
    }

    // `--target-dir` would override the directory the governor chooses, so it is refused rather
    // than obeyed or silently dropped. Without a project there is no chosen directory.
    if project.is_some() && cargo::has_target_dir(&wanted) {
        say(
            "refusing to build: the governor chooses the target directory, so --target-dir is \
             not accepted; to move the directories set `root` in build.toml",
        );
        return Ok(2);
    }

    if !quiet {
        let free = disk::free_space(&settings.root);
        if let Err(reason) =
            policy::free_space_verdict(free, settings.min_free_bytes(), &settings.root)
        {
            say(format!("refusing to build: {reason}"));
            return Ok(1);
        }
    }

    let target_dir = match &project {
        Some(p) => {
            let dir = policy::managed_target_dir(&settings.root, &p.workspace_root);
            // Query commands get the same CARGO_TARGET_DIR but do not create or refresh the
            // managed dir: they do not build.
            if !quiet {
                managed::touch(&dir, &p.workspace_root)?;
            }
            Some(dir)
        }
        None => {
            if !quiet {
                say("no Cargo project detected here; forwarding without a managed target dir");
            }
            None
        }
    };

    // sccache: the wrapper only when it is wanted and found. Wanted and missing is one warning
    // and a build without it (an error when `sccache_required` is set).
    let mut sccache_bin = if settings.sccache {
        match sccache::locate(&settings.sccache_binary, &avoid) {
            Some(bin) => Some(bin),
            None if settings.sccache_required => {
                return Err(format!(
                    "sccache is required (sccache_required) but '{}' was not found",
                    settings.sccache_binary
                )
                .into());
            }
            None => {
                if !quiet {
                    say(format!(
                        "warning: sccache '{}' not found; building without it",
                        settings.sccache_binary
                    ));
                }
                None
            }
        }
    } else {
        None
    };
    if let Some(bin) = &sccache_bin
        && settings.sccache_start_server
        && !quiet
        && let Err(e) = sccache::start_server(bin, &[])
    {
        // Deviation: the source kept the wrapper after a failed start, so every compiler call
        // then went through a program that does not run and the build failed. Here a wrapper
        // that does not start is not used.
        if settings.sccache_required {
            return Err(format!(
                "sccache is required (sccache_required) but its server did not start: {e:#}"
            )
            .into());
        }
        say(format!(
            "warning: sccache --start-server failed, building without it: {e:#}"
        ));
        sccache_bin = None;
    }

    let env = policy::build_env(
        &settings,
        jobs,
        target_dir.as_deref(),
        sccache_bin.as_deref(),
    );
    let remove = policy::env_to_remove(target_dir.as_deref());
    if !quiet {
        say(format!("using jobs={jobs}"));
        if let Some(d) = &target_dir {
            say(format!("target dir={}", d.display()));
        }
        say(format!(
            "incremental={}",
            if settings.incremental {
                "enabled"
            } else {
                "disabled"
            }
        ));
        say(format!(
            "sccache {}",
            if sccache_bin.is_some() {
                "enabled"
            } else {
                "disabled"
            }
        ));
        eprintln!();
    }

    let started_at = managed::now_rfc3339();
    let started = Instant::now();
    let ended = run_cargo(&cargo_bin, &raw, &env, &remove)?;
    let elapsed = started.elapsed();
    let (exit_code, cargo_code, interrupted) = decide(&ended);

    if quiet {
        return Ok(exit_code);
    }

    // `cargo clean` removes the whole target dir, marker included, and a failed clean can remove
    // the marker but not the rest. Put it back whenever the directory still exists, so cleanup
    // keeps seeing it. This run claimed the directory with `touch` before Cargo started, so it
    // may restore the marker without asking again.
    if let (Some(p), Some(dir)) = (&project, &target_dir)
        && dir.is_dir()
        && managed::read(dir).is_none()
    {
        managed::remark(dir, &p.workspace_root)?;
    }

    let size = target_dir.as_deref().map(disk::dir_size);
    if let (Some(dir), Some(bytes)) = (&target_dir, size) {
        // Remembered in the marker so doctor and stats need not walk it again.
        if let Err(e) = managed::record_size(dir, bytes) {
            say(format!("warning: could not record the target size: {e:#}"));
        }
    }
    eprintln!();
    say(format!("duration={}", format_duration(elapsed)));
    if let Some(bytes) = size {
        say(format!("target size={}", disk::human(bytes)));
    }
    if interrupted {
        let seen = cargo_code.map_or_else(|| "unknown".to_string(), |c| c.to_string());
        say(format!(
            "interrupted (Ctrl+C); cargo exit code={seen}; recorded as {exit_code}"
        ));
    } else {
        say(format!("cargo exit code={exit_code}"));
    }

    if let Some(bin) = &sccache_bin
        && settings.show_sccache_stats
    {
        match sccache::show_stats(bin) {
            Ok(text) => match sccache::summarize(&text) {
                Some(s) => say(format!(
                    "sccache requests={} hits={} misses={} hit rate={:.0}%",
                    s.compile_requests,
                    s.cache_hits,
                    s.cache_misses,
                    s.hit_rate_percent()
                )),
                None => eprint!("{text}"),
            },
            Err(e) => say(format!("warning: sccache --show-stats failed: {e:#}")),
        }
    }

    let record = metrics::Record {
        started_at,
        workspace: project.as_ref().map(|p| p.workspace_root.clone()),
        command,
        args: cargo::rest_of(&wanted),
        exit_code,
        duration_ms: u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX),
        target_dir,
        target_size_bytes: size,
        jobs,
        sccache: sccache_bin.is_some(),
    };
    if let Err(e) = metrics::append(&settings.runs_file, &record) {
        say(format!(
            "warning: could not write the run record to {}: {e:#}",
            settings.runs_file.display()
        ));
    }
    Ok(exit_code)
}

/// How the run of Cargo ended.
#[derive(Debug)]
enum Ended {
    /// Cargo finished by itself with this status.
    Finished(ExitStatus),
    /// Ctrl+C came first. The status is Cargo's when it ended within the time allowed after its
    /// process tree was killed, `None` when it did not (or its status could not be read).
    Interrupted(Option<ExitStatus>),
}

/// How long to wait for Cargo to end after Ctrl+C and the kill of its tree.
const ENDING_TIME: Duration = Duration::from_secs(10);

/// What the run exits with and records, Cargo's own code when it has one, and whether Ctrl+C
/// ended it: `(exit code, Cargo's code, interrupted)`. After Ctrl+C the exit code is 130 whatever
/// Cargo said, or did not.
fn decide(ended: &Ended) -> (i32, Option<i32>, bool) {
    match ended {
        // On Windows a process that has finished always has an exit code, so the fallback to 1
        // is only for a status that cannot be read; the no-status case of Ctrl+C is the other
        // arm.
        Ended::Finished(status) => {
            let code = status.code().unwrap_or(1);
            (code, Some(code), false)
        }
        Ended::Interrupted(status) => (INTERRUPTED_EXIT, status.and_then(|s| s.code()), true),
    }
}

/// Starts Cargo and waits for it, ending its whole process tree if Ctrl+C comes first. While
/// Cargo runs, Ctrl+C is Motus's to handle, so the run is still recorded afterwards. After a
/// Ctrl+C the wait for Cargo to end is bounded by [`ENDING_TIME`]: if it is still running then,
/// a line says so and the run returns without a status instead of waiting for ever.
fn run_cargo(
    bin: &std::path::Path,
    args: &[OsString],
    env: &[(String, OsString)],
    remove: &[String],
) -> Result<Ended, motus::Error> {
    let child = cargo::spawn(bin, args, env, remove)?;
    let pid = child.id();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let ended = runtime.block_on(async move {
        let mut wait = tokio::task::spawn_blocking(move || {
            let mut child = child;
            child.wait()
        });
        // A failure to listen for Ctrl+C is not an interrupt: the build just goes on unwatched.
        let interrupt = async {
            if tokio::signal::ctrl_c().await.is_err() {
                std::future::pending::<()>().await;
            }
        };
        // `biased`, the wait first: when Cargo has already ended, that is what happened, even if
        // Ctrl+C is ready too.
        tokio::select! {
            biased;
            result = &mut wait => match result {
                Ok(Ok(status)) => Ok(Ended::Finished(status)),
                Ok(Err(e)) => Err(format!("waiting for cargo: {e}")),
                Err(e) => Err(format!("waiting for cargo: {e}")),
            },
            () = interrupt => {
                // The console sends the same Ctrl+C to Cargo, which may already be gone, and
                // then taskkill finds nothing: that is not a failure to report. What counts is
                // whether Cargo ends.
                let _ = proc::kill_tree(pid);
                match tokio::time::timeout(ENDING_TIME, wait).await {
                    Ok(Ok(Ok(status))) => Ok(Ended::Interrupted(Some(status))),
                    Ok(_) => Ok(Ended::Interrupted(None)),
                    Err(_) => {
                        say(format!("cargo (pid {pid}) did not end after Ctrl+C"));
                        Ok(Ended::Interrupted(None))
                    }
                }
            }
        }
    })?;
    // The blocking wait of a Cargo that did not end must not hold the process.
    runtime.shutdown_timeout(Duration::ZERO);
    Ok(ended)
}

fn format_duration(d: Duration) -> String {
    let secs = d.as_secs_f64();
    if secs < 60.0 {
        format!("{secs:.1}s")
    } else {
        format!("{}m {:02}s", d.as_secs() / 60, d.as_secs() % 60)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn status(code: u32) -> ExitStatus {
        use std::os::windows::process::ExitStatusExt;
        ExitStatus::from_raw(code)
    }

    #[test]
    fn the_exit_code_is_cargos_and_after_ctrl_c_it_is_130() {
        assert_eq!(decide(&Ended::Finished(status(7))), (7, Some(7), false));
        assert_eq!(decide(&Ended::Finished(status(0))), (0, Some(0), false));
        // A crash code is wider than a byte and is passed as the system gave it.
        assert_eq!(
            decide(&Ended::Finished(status(0xC000_0005))).0,
            0xC000_0005_u32 as i32
        );
        assert_eq!(
            decide(&Ended::Interrupted(Some(status(1)))),
            (130, Some(1), true)
        );
        // Cargo did not end in the time allowed: no status, still 130 and recorded.
        assert_eq!(decide(&Ended::Interrupted(None)), (130, None, true));
    }

    #[test]
    fn durations_read_as_seconds_then_minutes() {
        assert_eq!(format_duration(Duration::from_millis(1500)), "1.5s");
        assert_eq!(format_duration(Duration::from_secs(125)), "2m 05s");
    }
}
