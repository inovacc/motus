//! `motus build`: the real Cargo under the governor (the `build` package). This file decides what
//! is printed and when; the choices (settings, target directory, job cap, records) are the
//! package's, and the paths come from here: Motus's data folder, which `MOTUS_HOME` moves.
//!
//! The package is `::build`, written with the leading `::` because this module has its name.

use std::ffi::OsString;
use std::process::ExitStatus;
use std::time::{Duration, Instant};

use ::build::config::Settings;
use ::build::{cargo, disk, effective_jobs, managed, metrics, policy, proc, project};

use crate::commands::BuildArgs;

/// What `motus build` exits with, and records, when Ctrl+C ended the run.
const INTERRUPTED_EXIT: i32 = 130;

fn say(message: impl AsRef<str>) {
    eprintln!("motus: {}", message.as_ref());
}

/// The process environment as text; a variable that is not Unicode cannot be a setting.
fn environment() -> Vec<(String, String)> {
    std::env::vars_os()
        .filter_map(|(k, v)| Some((k.into_string().ok()?, v.into_string().ok()?)))
        .collect()
}

/// Runs the command and returns the code to exit with: Cargo's own, passed through as the
/// system gave it, 1 when the build was refused for want of disk space, 130 after Ctrl+C.
pub fn run(args: BuildArgs) -> Result<i32, motus::Error> {
    let dir = motus::data_dir()?;
    let cwd = std::env::current_dir()?;

    // Settings twice: the real Cargo is needed to find the workspace, and the workspace's own
    // file is part of the settings.
    let first = Settings::load(&dir, &cwd, environment(), None)?;
    let cargo_bin = cargo::locate(&first.cargo)?;
    let project = project::detect(Some(&cargo_bin), &cwd);
    let workspace = project.as_ref().map(|p| p.workspace_root.as_path());
    let settings = Settings::load(&dir, &cwd, environment(), workspace)?;
    // The final settings name the program that runs. They name the same one as the first pass
    // unless a layer that only the second pass reads (the repository's) changed it, which that
    // file may not do (`tests/build.rs` holds that).
    let cargo_bin = if settings.cargo == first.cargo {
        cargo_bin
    } else {
        cargo::locate(&settings.cargo)?
    };
    for warning in &settings.warnings {
        say(format!("warning: {warning}"));
    }

    let wanted = cargo::cargo_args(&args.cargo_args);
    let command = cargo::command_of(&wanted);
    let quiet = cargo::is_query(&command);
    let jobs = effective_jobs(args.jobs, settings.jobs);
    let (raw, lowered) = cargo::limit_jobs_flag(&wanted, jobs);
    if lowered && !quiet {
        say(format!(
            "warning: a job count above {jobs} was lowered to {jobs}"
        ));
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

    let env = policy::build_env(&settings, jobs, target_dir.as_deref(), None);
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
        eprintln!();
    }

    let started_at = managed::now_rfc3339();
    let started = Instant::now();
    let (status, interrupted) = run_cargo(&cargo_bin, &raw, &env)?;
    let elapsed = started.elapsed();
    let cargo_code = status.code().unwrap_or(1);
    let exit_code = if interrupted {
        INTERRUPTED_EXIT
    } else {
        cargo_code
    };

    if quiet {
        return Ok(exit_code);
    }

    // `cargo clean` removes the whole target dir, marker included, and a failed clean can remove
    // the marker but not the rest. Put it back whenever the directory still exists, so cleanup
    // keeps seeing it.
    if let (Some(p), Some(dir)) = (&project, &target_dir)
        && dir.is_dir()
        && managed::read(dir).is_none()
    {
        managed::touch(dir, &p.workspace_root)?;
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
        say(format!(
            "interrupted (Ctrl+C); cargo exit code={cargo_code}; recorded as {exit_code}"
        ));
    } else {
        say(format!("cargo exit code={exit_code}"));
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
        sccache: false,
    };
    if let Err(e) = metrics::append(&settings.runs_file, &record) {
        say(format!(
            "warning: could not write the run record to {}: {e:#}",
            settings.runs_file.display()
        ));
    }
    Ok(exit_code)
}

/// Starts Cargo and waits for it, ending its whole process tree if Ctrl+C comes first. The
/// bool says whether it was interrupted. While Cargo runs, Ctrl+C is Motus's to handle, so the
/// run is still recorded afterwards.
fn run_cargo(
    bin: &std::path::Path,
    args: &[OsString],
    env: &[(String, OsString)],
) -> Result<(ExitStatus, bool), motus::Error> {
    let child = cargo::spawn(bin, args, env)?;
    let pid = child.id();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let (waited, interrupted) = runtime.block_on(async move {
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
        tokio::select! {
            result = &mut wait => (result, false),
            () = interrupt => {
                // The console sends the same Ctrl+C to Cargo, which may already be gone, and
                // then taskkill finds nothing: that is not a failure to report.
                let _ = proc::kill_tree(pid);
                (wait.await, true)
            }
        }
    });
    let status = waited
        .map_err(|e| format!("waiting for cargo: {e}"))?
        .map_err(|e| format!("waiting for cargo: {e}"))?;
    Ok((status, interrupted))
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

    #[test]
    fn durations_read_as_seconds_then_minutes() {
        assert_eq!(format_duration(Duration::from_millis(1500)), "1.5s");
        assert_eq!(format_duration(Duration::from_secs(125)), "2m 05s");
    }
}
