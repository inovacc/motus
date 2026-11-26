//! sccache: locate, start, stop, read stats. The governor never talks to a cache itself: it sets
//! sccache as `RUSTC_WRAPPER`, makes sure its server is up and reads its counters.
//!
//! Left out of this port: the shared-cache and remote-profile matching (`location_matches`,
//! `location_is_dir`, `cache_location`) and the environment of the original's swarm.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use anyhow::{Context, Result, bail};
use serde::Serialize;

/// Where sccache is: a path as written, or a bare name searched on `PATH` by
/// [`crate::cargo::find_on_path`] (`.exe` only, absolute entries, none inside `avoid`).
///
/// Deviation: the original used the `which` package and took any entry.
pub fn locate(binary: &str, avoid: &[PathBuf]) -> Option<PathBuf> {
    let as_path = Path::new(binary);
    if as_path.components().count() > 1 {
        return as_path.is_file().then(|| as_path.to_path_buf());
    }
    crate::cargo::find_on_path(binary, avoid)
}

/// `sccache --start-server`. A server that is already running is not an error; anything else is
/// reported with sccache's own output. `env` is what the server inherits.
pub fn start_server(bin: &Path, env: &[(String, OsString)]) -> Result<()> {
    let out = Command::new(bin)
        .arg("--start-server")
        .envs(env.iter().map(|(k, v)| (k.as_str(), v.as_os_str())))
        .stdin(Stdio::null())
        .output()
        .with_context(|| format!("running {} --start-server", bin.display()))?;
    if out.status.success() {
        return Ok(());
    }
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    // sccache 0.18 reports a running server as "Address in use"; older versions said "already
    // running".
    let lower = text.to_ascii_lowercase();
    if lower.contains("already") || lower.contains("address in use") {
        return Ok(());
    }
    bail!("{}", text.trim())
}

pub fn stop_server(bin: &Path) -> Result<()> {
    let out = Command::new(bin)
        .arg("--stop-server")
        .stdin(Stdio::null())
        .output()
        .with_context(|| format!("running {} --stop-server", bin.display()))?;
    if out.status.success() {
        return Ok(());
    }
    bail!("{}", String::from_utf8_lossy(&out.stderr).trim())
}

pub fn show_stats(bin: &Path) -> Result<String> {
    let out = Command::new(bin)
        .arg("--show-stats")
        .stdin(Stdio::null())
        .output()
        .with_context(|| format!("running {} --show-stats", bin.display()))?;
    if !out.status.success() {
        bail!("{}", String::from_utf8_lossy(&out.stderr).trim());
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Summary {
    pub compile_requests: u64,
    pub cache_hits: u64,
    pub cache_misses: u64,
}

impl Summary {
    pub fn hit_rate_percent(&self) -> f64 {
        let total = self.cache_hits + self.cache_misses;
        if total == 0 {
            0.0
        } else {
            self.cache_hits as f64 * 100.0 / total as f64
        }
    }
}

/// Pull the three headline counters out of `sccache --show-stats` text. Lines look like
/// `Cache hits                        123`; per-language breakdowns such as `Cache hits (Rust)`
/// are ignored.
pub fn summarize(raw: &str) -> Option<Summary> {
    let mut s = Summary::default();
    let mut found = false;
    for line in raw.lines() {
        let line = line.trim();
        let Some((key, value)) = line.rsplit_once(char::is_whitespace) else {
            continue;
        };
        let Ok(n) = value.trim().parse::<u64>() else {
            continue;
        };
        match key.trim() {
            "Compile requests" => {
                s.compile_requests = n;
                found = true;
            }
            "Cache hits" => {
                s.cache_hits = n;
                found = true;
            }
            "Cache misses" => {
                s.cache_misses = n;
                found = true;
            }
            _ => {}
        }
    }
    found.then_some(s)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A batch file standing in for sccache: `body` is its script. Run through `cmd`, so no
    /// real server is ever started.
    fn fake(dir: &Path, body: &str) -> PathBuf {
        let path = dir.join("fake-sccache.cmd");
        std::fs::write(&path, format!("@echo off\r\n{body}\r\n")).unwrap();
        path
    }

    #[test]
    fn summarize_reads_headline_counters_only() {
        let raw = "\
Compile requests                      120
Compile requests executed             100
Cache hits                             80
Cache hits (Rust)                      80
Cache misses                           20
Cache misses (Rust)                    20
Cache timeouts                          0
Cache location                  Local disk: \"C:\\\\x\"
";
        let s = summarize(raw).unwrap();
        assert_eq!(
            s,
            Summary {
                compile_requests: 120,
                cache_hits: 80,
                cache_misses: 20
            }
        );
        assert!((s.hit_rate_percent() - 80.0).abs() < f64::EPSILON);
        assert!(summarize("nothing useful").is_none());
        assert_eq!(Summary::default().hit_rate_percent(), 0.0);
    }

    #[test]
    fn start_treats_a_running_server_as_success_and_anything_else_as_an_error() {
        let tmp = tempfile::tempdir().unwrap();
        let ok = fake(tmp.path(), "exit /b 0");
        assert!(start_server(&ok, &[]).is_ok());
        let running = fake(tmp.path(), "echo Address in use 1>&2\r\nexit /b 2");
        assert!(start_server(&running, &[]).is_ok());
        let broken = fake(tmp.path(), "echo cannot bind 1>&2\r\nexit /b 2");
        let err = start_server(&broken, &[]).unwrap_err().to_string();
        assert!(err.contains("cannot bind"), "{err}");
    }

    #[test]
    fn the_server_gets_the_environment_it_is_given() {
        let tmp = tempfile::tempdir().unwrap();
        let out = tmp.path().join("seen.txt");
        let bin = fake(
            tmp.path(),
            &format!("echo %SCCACHE_TEST_DIR%> \"{}\"", out.display()),
        );
        start_server(&bin, &[("SCCACHE_TEST_DIR".into(), "somewhere".into())]).unwrap();
        assert_eq!(std::fs::read_to_string(out).unwrap().trim(), "somewhere");
    }

    #[test]
    fn stop_and_stats_report_what_sccache_says() {
        let tmp = tempfile::tempdir().unwrap();
        let bin = fake(
            tmp.path(),
            "if \"%1\"==\"--stop-server\" exit /b 0\r\n\
             if \"%1\"==\"--show-stats\" (\r\necho Cache hits   3\r\necho Cache misses   1\r\nexit /b 0\r\n)\r\nexit /b 9",
        );
        stop_server(&bin).unwrap();
        let stats = summarize(&show_stats(&bin).unwrap()).unwrap();
        assert_eq!((stats.cache_hits, stats.cache_misses), (3, 1));

        let failing = fake(tmp.path(), "echo no server 1>&2\r\nexit /b 1");
        assert!(
            stop_server(&failing)
                .unwrap_err()
                .to_string()
                .contains("no server")
        );
        assert!(show_stats(&failing).is_err());
    }

    #[test]
    fn locate_takes_a_path_as_written_and_a_name_only_as_an_exe() {
        let tmp = tempfile::tempdir().unwrap();
        let exe = tmp.path().join("sccache.exe");
        std::fs::write(&exe, "").unwrap();
        assert_eq!(locate(exe.to_str().unwrap(), &[]), Some(exe.clone()));
        assert_eq!(
            locate(exe.to_str().unwrap(), &[tmp.path().to_path_buf()]),
            Some(exe),
            "a path is taken as written"
        );
        let missing = tmp.path().join("none").join("sccache.exe");
        assert_eq!(locate(missing.to_str().unwrap(), &[]), None);
        assert_eq!(locate("sccache-that-is-not-installed-anywhere", &[]), None);
    }
}
