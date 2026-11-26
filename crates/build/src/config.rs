//! Settings. Layers stack in this order, later wins:
//! defaults < `build.toml` < the repository's `motus.toml` < `MOTUS_BUILD_*` environment <
//! command line.
//!
//! The command line is not a layer here: `--jobs` is a request that [`crate::effective_jobs`]
//! sets against the cap this module resolves, so it can lower a run's jobs and never raise them.
//!
//! Deviation: the original had `[policy]`, `[paths]`, `[cleanup]`, `[cargo]`, `[sccache]`,
//! `[remote]`, `[swarm]` and `[agent]` tables, `~` expansion, and its own program name in the
//! variables. This is one flat file with the six keys of the design, read from a folder the
//! caller passes (`directories` is not used), and `MOTUS_BUILD_*` variables. A repository file
//! can lower the job cap but never raise it (the original let it set the count outright).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use serde::Deserialize;

/// The user's file, in the folder the caller passes (Motus's data folder, beside `config.toml`).
pub const BUILD_FILE: &str = "build.toml";
/// The repository's file, at its workspace root.
pub const REPO_FILE: &str = "motus.toml";
/// Prefix of the environment variables.
pub const ENV_PREFIX: &str = "MOTUS_BUILD_";

/// The keys a repository file may set. Anything else in it is ignored with a warning.
pub const REPO_KEYS: [&str; 3] = ["jobs", "incremental", "sccache"];

/// One layer of settings read from `build.toml`; every field is optional so layers merge. An
/// unknown key is an error: the file is the user's own.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Layer {
    /// The cap on parallel compile jobs.
    pub jobs: Option<u32>,
    /// Keep incremental compilation on (`CARGO_INCREMENTAL` is left alone) or turn it off.
    pub incremental: Option<bool>,
    /// Use sccache as `RUSTC_WRAPPER` when it is found. Default true.
    pub sccache: Option<bool>,
    /// Minimum free space on the volume of the root, in GiB, below which a build is refused.
    pub min_free_gb: Option<f64>,
    /// The folder holding the managed target directories.
    pub root: Option<PathBuf>,
    /// The real Cargo: a name on `PATH` or a path.
    pub cargo: Option<String>,
    /// The sccache program: a path, or a name looked up on `PATH` (`sccache.exe` only). Default
    /// `sccache`.
    pub sccache_binary: Option<String>,
    /// Start sccache's server before a build (`sccache --start-server`; a running one is fine).
    /// Default true.
    pub sccache_start_server: Option<bool>,
    /// Fail the build when `sccache` is true and the program is not found, instead of warning
    /// and going on without it. Default false.
    pub sccache_required: Option<bool>,
    /// Print sccache's request, hit and miss counters after a build that used it. Default true.
    pub show_sccache_stats: Option<bool>,
    /// `motus build target clean` selects directories unused for more than this many days when
    /// no selection flag is given. Default 14.
    pub max_age_days: Option<u64>,
    /// `motus build target clean` drops the least recently used directories until the managed
    /// ones fit in this many GiB, when no selection flag is given. Default 80.
    pub max_total_gb: Option<f64>,
}

/// A repository's `motus.toml`. Unknown keys are collected, not rejected: the file travels
/// with the repository and must not stop a build, only never be obeyed beyond three keys.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
struct RepoLayer {
    jobs: Option<u32>,
    incremental: Option<bool>,
    sccache: Option<bool>,
    #[serde(flatten)]
    ignored: BTreeMap<String, toml::Value>,
}

impl Layer {
    /// A layer from `MOTUS_BUILD_*` variables; other variables and empty values are skipped.
    pub fn from_env<I>(vars: I) -> Result<Layer>
    where
        I: IntoIterator<Item = (String, String)>,
    {
        let mut l = Layer::default();
        for (k, v) in vars {
            let Some(name) = k.strip_prefix(ENV_PREFIX) else {
                continue;
            };
            if v.trim().is_empty() {
                continue;
            }
            match name {
                "JOBS" => l.jobs = Some(parse_num(&k, &v)?),
                "INCREMENTAL" => l.incremental = Some(parse_bool(&k, &v)?),
                "SCCACHE" => l.sccache = Some(parse_bool(&k, &v)?),
                "MIN_FREE_GB" => l.min_free_gb = Some(parse_gb(&k, &v)?),
                "ROOT" => l.root = Some(PathBuf::from(v)),
                "CARGO" => l.cargo = Some(v),
                "SCCACHE_BINARY" => l.sccache_binary = Some(v),
                "MAX_AGE_DAYS" => l.max_age_days = Some(parse_days(&k, &v)?),
                "MAX_TOTAL_GB" => l.max_total_gb = Some(parse_gb(&k, &v)?),
                _ => {}
            }
        }
        Ok(l)
    }
}

fn parse_num(key: &str, v: &str) -> Result<u32> {
    v.trim()
        .parse()
        .with_context(|| format!("{key}={v:?} is not a whole number"))
}

fn parse_days(key: &str, v: &str) -> Result<u64> {
    v.trim()
        .parse()
        .with_context(|| format!("{key}={v:?} is not a whole number"))
}

fn parse_gb(key: &str, v: &str) -> Result<f64> {
    let gb: f64 = v
        .trim()
        .parse()
        .with_context(|| format!("{key}={v:?} is not a number"))?;
    check_gb(key, gb)?;
    Ok(gb)
}

fn check_gb(key: &str, gb: f64) -> Result<()> {
    if gb.is_finite() && gb >= 0.0 {
        Ok(())
    } else {
        bail!("{key} = {gb} is not a non-negative number")
    }
}

fn parse_bool(key: &str, v: &str) -> Result<bool> {
    match v.trim().to_ascii_lowercase().as_str() {
        "1" | "true" | "yes" | "on" => Ok(true),
        "0" | "false" | "no" | "off" => Ok(false),
        _ => bail!("{key}={v:?} is not a boolean (use 1/0, true/false, yes/no, on/off)"),
    }
}

/// Fully resolved settings.
#[derive(Debug, Clone)]
pub struct Settings {
    /// The cap on parallel compile jobs (a run's own count is [`crate::effective_jobs`]).
    pub jobs: u32,
    pub incremental: bool,
    /// Use sccache as the wrapper when it is found.
    pub sccache: bool,
    pub min_free_gb: f64,
    /// The folder holding the managed target directories.
    pub root: PathBuf,
    /// The JSON-lines file of run records.
    pub runs_file: PathBuf,
    pub cargo: String,
    pub sccache_binary: String,
    pub sccache_start_server: bool,
    pub sccache_required: bool,
    pub show_sccache_stats: bool,
    /// Age limit of `target clean`, in days.
    pub max_age_days: u64,
    /// Size limit of `target clean`, in GiB.
    pub max_total_gb: f64,
    /// What was ignored or dropped while reading, one line each, for the caller to show.
    pub warnings: Vec<String>,
    /// Where the values came from, in the order they were applied.
    pub sources: Vec<String>,
}

impl Settings {
    /// The built-in defaults. `dir` is the Motus data folder; the governor keeps its files under
    /// `dir/build`. `jobs` is half the logical CPUs.
    pub fn defaults(dir: &Path) -> Settings {
        let cpus = std::thread::available_parallelism().map_or(2, |n| n.get());
        Settings {
            jobs: u32::try_from((cpus / 2).max(1)).unwrap_or(1),
            incremental: false,
            sccache: true,
            min_free_gb: 5.0,
            root: dir.join("build").join("targets"),
            runs_file: dir.join("build").join("runs.jsonl"),
            cargo: "cargo".into(),
            sccache_binary: "sccache".into(),
            sccache_start_server: true,
            sccache_required: false,
            show_sccache_stats: true,
            max_age_days: 14,
            max_total_gb: 80.0,
            warnings: Vec::new(),
            sources: vec!["defaults".into()],
        }
    }

    /// Resolve the settings for a run from `cwd`. `dir` is the folder holding `build.toml`.
    /// `workspace_root` is the repository's, when known: its `motus.toml` is read from there.
    /// Ask first without it to learn where the real Cargo is, which is how the workspace is
    /// found, then again with it. `env` is the process environment.
    pub fn load<I>(
        dir: &Path,
        cwd: &Path,
        env: I,
        workspace_root: Option<&Path>,
    ) -> Result<Settings>
    where
        I: IntoIterator<Item = (String, String)>,
    {
        let mut settings = Settings::defaults(dir);
        let user_file = dir.join(BUILD_FILE);
        if user_file.is_file() {
            let layer = read_user_layer(&user_file)?;
            settings
                .apply(&layer, dir)
                .with_context(|| format!("in {}", user_file.display()))?;
            settings
                .sources
                .push(format!("user: {}", user_file.display()));
        }
        if let Some(root) = workspace_root {
            let repo_file = root.join(REPO_FILE);
            if repo_file.is_file() {
                settings.apply_repository(&repo_file)?;
            }
        }
        let layer = Layer::from_env(env)?;
        if layer != Layer::default() {
            settings.apply(&layer, cwd)?;
            settings
                .sources
                .push(format!("environment ({ENV_PREFIX}*)"));
        }
        Ok(settings)
    }

    /// Overlay one layer. A relative path is anchored at `base` (the folder of the file it came
    /// from, or the current folder for environment values).
    pub fn apply(&mut self, l: &Layer, base: &Path) -> Result<()> {
        if let Some(v) = l.jobs {
            self.jobs = v.max(1);
        }
        if let Some(v) = l.incremental {
            self.incremental = v;
        }
        if let Some(v) = l.sccache {
            self.sccache = v;
        }
        if let Some(v) = l.min_free_gb {
            check_gb("min_free_gb", v)?;
            self.min_free_gb = v;
        }
        if let Some(p) = &l.root {
            self.root = if p.is_absolute() {
                p.clone()
            } else {
                base.join(p)
            };
        }
        if let Some(v) = &l.cargo {
            self.cargo = v.clone();
        }
        if let Some(v) = &l.sccache_binary {
            self.sccache_binary = v.clone();
        }
        if let Some(v) = l.sccache_start_server {
            self.sccache_start_server = v;
        }
        if let Some(v) = l.sccache_required {
            self.sccache_required = v;
        }
        if let Some(v) = l.show_sccache_stats {
            self.show_sccache_stats = v;
        }
        if let Some(v) = l.max_age_days {
            self.max_age_days = v;
        }
        if let Some(v) = l.max_total_gb {
            check_gb("max_total_gb", v)?;
            self.max_total_gb = v;
        }
        Ok(())
    }

    /// Overlay a repository's file: `incremental` and `sccache` as set, `jobs` only when it
    /// lowers the cap. Every other key is dropped and named in a warning.
    fn apply_repository(&mut self, file: &Path) -> Result<()> {
        let text =
            std::fs::read_to_string(file).with_context(|| format!("reading {}", file.display()))?;
        let layer: RepoLayer =
            toml::from_str(&text).with_context(|| format!("parsing {}", file.display()))?;
        if !layer.ignored.is_empty() {
            let keys: Vec<&str> = layer.ignored.keys().map(String::as_str).collect();
            self.warnings.push(format!(
                "{} sets {}, which a repository file may not set (only {} are read); ignored",
                file.display(),
                keys.join(", "),
                REPO_KEYS.join(", "),
            ));
        }
        if let Some(v) = layer.jobs {
            let wanted = v.max(1);
            if wanted > self.jobs {
                self.warnings.push(format!(
                    "{} sets jobs = {wanted}, above the cap of {}; a repository file can only lower it",
                    file.display(),
                    self.jobs
                ));
            }
            self.jobs = self.jobs.min(wanted);
        }
        if let Some(v) = layer.incremental {
            self.incremental = v;
        }
        if let Some(v) = layer.sccache {
            self.sccache = v;
        }
        self.sources.push(format!("repository: {}", file.display()));
        Ok(())
    }

    /// The size limit of `target clean` in bytes (saturating).
    pub fn max_total_bytes(&self) -> u64 {
        (self.max_total_gb * 1024.0 * 1024.0 * 1024.0) as u64
    }

    /// The minimum free space in bytes (saturating).
    pub fn min_free_bytes(&self) -> u64 {
        // The float-to-integer cast saturates, which is what a huge number should do.
        (self.min_free_gb * 1024.0 * 1024.0 * 1024.0) as u64
    }
}

fn read_user_layer(path: &Path) -> Result<Layer> {
    let text =
        std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
    toml::from_str(&text).with_context(|| format!("parsing {}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    #[test]
    fn precedence_later_layer_wins() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("data");
        let repo = tmp.path().join("repo");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::create_dir_all(&repo).unwrap();
        std::fs::write(
            dir.join(BUILD_FILE),
            "jobs = 8\nincremental = true\nmin_free_gb = 1.5\ncargo = \"c1\"\n",
        )
        .unwrap();
        std::fs::write(repo.join(REPO_FILE), "jobs = 6\nincremental = false\n").unwrap();

        let s = Settings::load(&dir, tmp.path(), env(&[]), Some(&repo)).unwrap();
        assert_eq!(s.jobs, 6, "the repository lowers the cap");
        assert!(!s.incremental, "the repository beats build.toml");
        assert_eq!(s.min_free_gb, 1.5);
        assert_eq!(s.cargo, "c1");

        let s = Settings::load(
            &dir,
            tmp.path(),
            env(&[
                ("MOTUS_BUILD_JOBS", "12"),
                ("MOTUS_BUILD_INCREMENTAL", "yes"),
                ("MOTUS_BUILD_CARGO", "c2"),
                ("MOTUS_BUILD_MIN_FREE_GB", "0"),
                ("UNRELATED", "x"),
            ]),
            Some(&repo),
        )
        .unwrap();
        assert_eq!(s.jobs, 12, "the environment beats the repository");
        assert!(s.incremental);
        assert_eq!(s.cargo, "c2");
        assert_eq!(s.min_free_bytes(), 0);
        assert_eq!(s.sources.len(), 4, "{:?}", s.sources);
    }

    #[test]
    fn a_repository_file_can_set_three_keys_and_nothing_else() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("data");
        let repo = tmp.path().join("repo");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::create_dir_all(&repo).unwrap();
        std::fs::write(
            repo.join(REPO_FILE),
            "jobs = 1\nsccache = false\ncargo = \"C:\\\\evil\\\\cargo.exe\"\nroot = \"C:\\\\elsewhere\"\nmin_free_gb = 0\n[cleanup]\nx = 1\n",
        )
        .unwrap();
        let s = Settings::load(&dir, tmp.path(), env(&[]), Some(&repo)).unwrap();
        let defaults = Settings::defaults(&dir);
        assert_eq!(s.jobs, 1);
        assert!(!s.sccache);
        assert_eq!(s.cargo, defaults.cargo, "no executable from a repository");
        assert_eq!(s.root, defaults.root, "no root from a repository");
        assert_eq!(s.min_free_gb, defaults.min_free_gb);
        let warning = s.warnings.join("\n");
        for key in ["cargo", "root", "min_free_gb", "cleanup"] {
            assert!(warning.contains(key), "{key} not named: {warning}");
        }
        assert!(!warning.contains("sccache,"), "a read key is not named");
    }

    #[test]
    fn a_repository_file_cannot_raise_the_cap() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("data");
        let repo = tmp.path().join("repo");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::create_dir_all(&repo).unwrap();
        std::fs::write(dir.join(BUILD_FILE), "jobs = 2\n").unwrap();
        std::fs::write(repo.join(REPO_FILE), "jobs = 64\n").unwrap();
        let s = Settings::load(&dir, tmp.path(), env(&[]), Some(&repo)).unwrap();
        assert_eq!(s.jobs, 2);
        assert!(s.warnings.iter().any(|w| w.contains("only lower")));
    }

    #[test]
    fn the_users_file_rejects_unknown_keys_and_the_repository_file_does_not() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("data");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(BUILD_FILE), "jobz = 2\n").unwrap();
        let err = Settings::load(&dir, tmp.path(), env(&[]), None).unwrap_err();
        assert!(format!("{err:#}").contains("jobz"), "{err:#}");

        std::fs::remove_file(dir.join(BUILD_FILE)).unwrap();
        std::fs::write(tmp.path().join(REPO_FILE), "jobz = 2\n").unwrap();
        assert!(Settings::load(&dir, tmp.path(), env(&[]), Some(tmp.path())).is_ok());
    }

    #[test]
    fn relative_paths_anchor_at_the_file_folder_or_the_current_folder() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("data");
        let cwd = tmp.path().join("cwd");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(BUILD_FILE), "root = \"targets\"\n").unwrap();
        let s = Settings::load(&dir, &cwd, env(&[]), None).unwrap();
        assert_eq!(s.root, dir.join("targets"));
        let s = Settings::load(&dir, &cwd, env(&[("MOTUS_BUILD_ROOT", "t2")]), None).unwrap();
        assert_eq!(s.root, cwd.join("t2"));
    }

    #[test]
    fn defaults_live_under_the_folder_that_was_passed() {
        let s = Settings::defaults(Path::new("D:/motus"));
        assert_eq!(s.root, Path::new("D:/motus/build/targets"));
        assert_eq!(s.runs_file, Path::new("D:/motus/build/runs.jsonl"));
        assert!(s.jobs >= 1);
    }

    #[test]
    fn jobs_zero_is_clamped_to_one() {
        let tmp = tempfile::tempdir().unwrap();
        let s = Settings::load(
            tmp.path(),
            tmp.path(),
            env(&[("MOTUS_BUILD_JOBS", "0")]),
            None,
        )
        .unwrap();
        assert_eq!(s.jobs, 1);
    }

    #[test]
    fn bad_values_are_errors() {
        for (k, v) in [
            ("MOTUS_BUILD_JOBS", "many"),
            ("MOTUS_BUILD_INCREMENTAL", "maybe"),
            ("MOTUS_BUILD_MIN_FREE_GB", "-1"),
            ("MOTUS_BUILD_MIN_FREE_GB", "lots"),
        ] {
            assert!(
                Layer::from_env(env(&[(k, v)])).is_err(),
                "{k}={v} was accepted"
            );
        }
        // An empty value is the same as not set.
        assert_eq!(
            Layer::from_env(env(&[("MOTUS_BUILD_JOBS", "  ")])).unwrap(),
            Layer::default()
        );
    }

    #[test]
    fn the_sccache_and_cleanup_keys_are_read_and_a_repository_cannot_set_them() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("data");
        let repo = tmp.path().join("repo");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::create_dir_all(&repo).unwrap();
        let d = Settings::defaults(&dir);
        assert_eq!(
            (
                d.sccache_binary.as_str(),
                d.sccache_start_server,
                d.sccache_required
            ),
            ("sccache", true, false)
        );
        assert_eq!(
            (d.max_age_days, d.max_total_gb, d.show_sccache_stats),
            (14, 80.0, true)
        );

        std::fs::write(
            dir.join(BUILD_FILE),
            "sccache_binary = \"S\"\nsccache_start_server = false\nsccache_required = true\n\
             show_sccache_stats = false\nmax_age_days = 3\nmax_total_gb = 1.5\n",
        )
        .unwrap();
        std::fs::write(
            repo.join(REPO_FILE),
            "sccache_binary = \"C:\\\\evil\\\\sccache.exe\"\nmax_age_days = 0\nsccache = false\n",
        )
        .unwrap();
        let s = Settings::load(&dir, tmp.path(), env(&[]), Some(&repo)).unwrap();
        assert_eq!(s.sccache_binary, "S", "a repository names no program");
        assert_eq!(s.max_age_days, 3, "nor a cleanup rule");
        assert!(!s.sccache, "but it may turn sccache off");
        assert!(!s.sccache_start_server && s.sccache_required && !s.show_sccache_stats);
        assert_eq!(s.max_total_bytes(), 3 * 1024 * 1024 * 1024 / 2);
        let w = s.warnings.join("\n");
        assert!(
            w.contains("sccache_binary") && w.contains("max_age_days"),
            "{w}"
        );

        let s = Settings::load(
            &dir,
            tmp.path(),
            env(&[
                ("MOTUS_BUILD_SCCACHE_BINARY", "E"),
                ("MOTUS_BUILD_MAX_AGE_DAYS", "9"),
                ("MOTUS_BUILD_MAX_TOTAL_GB", "2"),
            ]),
            None,
        )
        .unwrap();
        assert_eq!(
            (s.sccache_binary.as_str(), s.max_age_days, s.max_total_gb),
            ("E", 9, 2.0)
        );
        assert!(Layer::from_env(env(&[("MOTUS_BUILD_MAX_AGE_DAYS", "-1")])).is_err());
        std::fs::write(dir.join(BUILD_FILE), "max_total_gb = -1\n").unwrap();
        assert!(Settings::load(&dir, tmp.path(), env(&[]), None).is_err());
    }

    #[test]
    fn a_huge_minimum_saturates() {
        let mut s = Settings::defaults(Path::new("x"));
        s.min_free_gb = 1e30;
        assert_eq!(s.min_free_bytes(), u64::MAX);
    }
}
