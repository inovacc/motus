//! Cleanup of managed target directories. Only direct children of the governor root that carry
//! a valid marker (`managed::read` is `Some`, so written by Motus) are ever candidates; a
//! symlink or junction, a directory without a marker, with a malformed one or with another
//! owner's is skipped and named, and never touched.
//!
//! Deviation: the original recognised legacy markers and owners (not ported, see `managed`),
//! had no `--all` rule, and its `execute` trusted the root it was given. Here `execute` refuses a
//! root that is a drive root, has fewer than three components, is (or contains) a protected path
//! such as the user profile or the Motus data folder, and re-checks that every selected path is a
//! plain directory directly under the root.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use time::OffsetDateTime;

use crate::disk;
use crate::managed::{self, Metadata};
use crate::policy::{normalize, same_path};

#[derive(Debug, Clone)]
pub struct Entry {
    pub path: PathBuf,
    pub name: String,
    pub size: u64,
    pub last_used: OffsetDateTime,
    pub meta: Metadata,
    /// The current workspace's directory; never deleted in this invocation.
    pub active: bool,
}

#[derive(Debug, Clone)]
pub struct Skipped {
    pub path: PathBuf,
    pub reason: &'static str,
}

/// What selects a directory for deletion. With `all`, every managed directory except the active
/// workspace's; the other two are the original's rules.
#[derive(Debug, Clone, Copy, Default)]
pub struct Rules {
    /// Unused for more than this many days.
    pub max_age_days: Option<u64>,
    /// Least recently used first, until the managed directories fit in this many bytes.
    pub max_total_bytes: Option<u64>,
    /// Every managed directory (not the active workspace's), whatever its age or size.
    pub all: bool,
}

#[derive(Debug, Clone)]
pub struct Plan {
    pub root: PathBuf,
    pub delete: Vec<(Entry, String)>,
    pub keep: Vec<Entry>,
    pub skipped: Vec<Skipped>,
    pub total_bytes: u64,
    pub recover_bytes: u64,
}

/// Inventory of the governor root. A missing root is simply empty.
pub fn scan(root: &Path, protect: Option<&Path>) -> Result<(Vec<Entry>, Vec<Skipped>)> {
    let mut entries = Vec::new();
    let mut skipped = Vec::new();
    let rd = match std::fs::read_dir(root) {
        Ok(rd) => rd,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok((entries, skipped)),
        Err(e) => return Err(e).with_context(|| format!("reading {}", root.display())),
    };
    for item in rd {
        let item = item.with_context(|| format!("reading {}", root.display()))?;
        let path = item.path();
        let ft = item.file_type()?;
        // `file_type` does not follow a link, and Rust counts a junction as one.
        if ft.is_symlink() {
            skipped.push(Skipped {
                path,
                reason: "symlink or junction",
            });
            continue;
        }
        if !ft.is_dir() {
            skipped.push(Skipped {
                path,
                reason: "not a directory",
            });
            continue;
        }
        let Some(meta) = managed::read(&path) else {
            let reason = if managed::marker_path(&path).is_some() {
                "marker is malformed or not Motus's"
            } else {
                "no marker file"
            };
            skipped.push(Skipped { path, reason });
            continue;
        };
        let Some(last_used) = meta.last_used() else {
            skipped.push(Skipped {
                path,
                reason: "marker has an unreadable last_used_at",
            });
            continue;
        };
        let name = item.file_name().to_string_lossy().into_owned();
        let active = protect.is_some_and(|p| same_path(p, &path));
        let size = disk::dir_size(&path);
        entries.push(Entry {
            path,
            name,
            size,
            last_used,
            meta,
            active,
        });
    }
    entries.sort_by_key(|e| e.last_used);
    Ok((entries, skipped))
}

pub fn plan(
    root: &Path,
    rules: Rules,
    protect: Option<&Path>,
    now: OffsetDateTime,
) -> Result<Plan> {
    let (entries, skipped) = scan(root, protect)?;
    let total_bytes: u64 = entries.iter().map(|e| e.size).sum();
    let mut delete: Vec<(Entry, String)> = Vec::new();
    let mut keep: Vec<Entry> = Vec::new();

    for e in entries {
        if e.active {
            keep.push(e);
            continue;
        }
        if rules.all {
            delete.push((e, "--all".to_string()));
            continue;
        }
        if let Some(limit) = rules.max_age_days {
            let days = (now - e.last_used).whole_days();
            if days > i64::try_from(limit).unwrap_or(i64::MAX) {
                delete.push((e, format!("unused for {days} days (limit {limit})")));
                continue;
            }
        }
        keep.push(e);
    }

    if let Some(max) = rules.max_total_bytes {
        let mut remaining = total_bytes - delete.iter().map(|(e, _)| e.size).sum::<u64>();
        let mut still = Vec::new();
        // `keep` is oldest first, so this drops least recently used first.
        for e in keep {
            if remaining > max && !e.active {
                remaining -= e.size;
                delete.push((
                    e,
                    format!("root over {} (least recently used first)", disk::human(max)),
                ));
            } else {
                still.push(e);
            }
        }
        keep = still;
    }

    let recover_bytes = delete.iter().map(|(e, _)| e.size).sum();
    Ok(Plan {
        root: root.to_path_buf(),
        delete,
        keep,
        skipped,
        total_bytes,
        recover_bytes,
    })
}

/// Whether `root` may be cleaned at all. It is refused when, after [`normalize`], it has fewer
/// than three components, is a drive root, equals one of `protected` (the user profile, the Motus
/// data folder), or lies above one of them (cleaning it could reach them).
pub fn check_root(root: &Path, protected: &[PathBuf]) -> Result<()> {
    // A root that is itself a link would lead the whole cleanup somewhere else.
    if std::fs::symlink_metadata(root).is_ok_and(|m| m.file_type().is_symlink()) {
        bail!(
            "refusing to clean {}: it is a symlink or junction",
            root.display()
        );
    }
    let norm = normalize(root);
    if norm.components().count() < 3 || norm.parent().is_none() {
        bail!(
            "refusing to clean {}: too close to the top of the drive",
            root.display()
        );
    }
    for p in protected {
        let p = normalize(p);
        if p.starts_with(&norm) {
            bail!(
                "refusing to clean {}: it is, or holds, {}",
                root.display(),
                p.display()
            );
        }
    }
    Ok(())
}

/// Outcome of `execute`: what was removed and what was not.
#[derive(Debug, Default)]
pub struct Outcome {
    pub removed_bytes: u64,
    pub removed_dirs: usize,
    /// (directory, why) for every selected directory that could not be removed.
    pub failures: Vec<(PathBuf, String)>,
}

/// Delete everything the plan selected, after [`check_root`] accepted the root (an `Err` here
/// means nothing was touched). Each directory is re-checked right before removal: it must still
/// be a plain directory (not a link) directly under the root and still carry the marker. The
/// marker is deleted last, so a directory whose removal fails halfway (a locked file,
/// antivirus) stays managed and is retried next time. One failure does not stop the others.
pub fn execute(plan: &Plan, protected: &[PathBuf]) -> Result<Outcome> {
    check_root(&plan.root, protected)?;
    let root = normalize(&plan.root);
    let mut out = Outcome::default();
    for (e, _) in &plan.delete {
        // A link is looked for first: `normalize` would follow it and report where it leads.
        match std::fs::symlink_metadata(&e.path) {
            Ok(m) if m.file_type().is_dir() && !m.file_type().is_symlink() => {}
            _ => {
                out.failures.push((
                    e.path.clone(),
                    "refused: not a plain directory any more (link, file or gone)".into(),
                ));
                continue;
            }
        }
        let path = normalize(&e.path);
        if path.parent() != Some(root.as_path()) {
            out.failures.push((
                e.path.clone(),
                format!("refused: not directly inside {}", plan.root.display()),
            ));
            continue;
        }
        if managed::read(&e.path).is_none() {
            out.failures
                .push((e.path.clone(), "refused: marker is gone".into()));
            continue;
        }
        if in_use(&e.path) {
            out.failures
                .push((e.path.clone(), "refused: a build is using it".into()));
            continue;
        }
        match remove_managed_dir(&e.path) {
            Ok(()) => {
                out.removed_bytes += e.size;
                out.removed_dirs += 1;
            }
            Err(err) => out.failures.push((e.path.clone(), format!("{err:#}"))),
        }
    }
    Ok(out)
}

/// Whether a Cargo build holds `dir` right now. Cargo keeps a `.cargo-lock` file open in each
/// profile directory (`debug/`, `<triple>/release/`) for as long as it builds there; asking for
/// that file with no sharing fails while another process has it open.
///
/// Not in the original, which deleted a directory another workspace was building in.
pub fn in_use(dir: &Path) -> bool {
    fn locks(dir: &Path, depth: u8, found: &mut Vec<PathBuf>) {
        let Ok(rd) = std::fs::read_dir(dir) else {
            return;
        };
        for item in rd.flatten() {
            let Ok(ft) = item.file_type() else { continue };
            if ft.is_file() && item.file_name() == ".cargo-lock" {
                found.push(item.path());
            } else if ft.is_dir() && !ft.is_symlink() && depth > 0 {
                locks(&item.path(), depth - 1, found);
            }
        }
    }
    let mut found = Vec::new();
    locks(dir, 2, &mut found);
    // Only "another process has it open" counts; a lock file that cannot be opened for another
    // reason (read-only, gone meanwhile) does not make the directory busy.
    const SHARING_VIOLATION: i32 = 32;
    found.iter().any(|lock| {
        use std::os::windows::fs::OpenOptionsExt;
        std::fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(lock)
            .is_err_and(|e| e.raw_os_error() == Some(SHARING_VIOLATION))
    })
}

/// Remove `dir`: every child except the marker first, then the marker, then the directory
/// itself. A link inside (symlink or junction) is unlinked, never descended into.
fn remove_managed_dir(dir: &Path) -> Result<()> {
    for item in std::fs::read_dir(dir).with_context(|| format!("reading {}", dir.display()))? {
        let item = item.with_context(|| format!("reading {}", dir.display()))?;
        if managed::is_marker_name(&item.file_name()) {
            continue;
        }
        let p = item.path();
        let ft = item.file_type()?;
        let res = if ft.is_symlink() {
            // A directory symlink or junction is removed as a directory, a file symlink as a
            // file; either way only the link goes.
            std::fs::remove_dir(&p).or_else(|_| std::fs::remove_file(&p))
        } else if ft.is_dir() {
            std::fs::remove_dir_all(&p)
        } else {
            std::fs::remove_file(&p)
        };
        res.with_context(|| format!("deleting {}", p.display()))?;
    }
    // The marker goes last, so a partial failure above leaves the directory still recognised
    // and retried next time.
    if let Some(marker) = managed::marker_path(dir) {
        std::fs::remove_file(&marker).with_context(|| format!("deleting {}", marker.display()))?;
    }
    std::fs::remove_dir(dir).with_context(|| format!("deleting {}", dir.display()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use time::macros::datetime;

    fn managed_dir(root: &Path, name: &str, last_used: &str, bytes: usize) -> PathBuf {
        let dir = root.join(name);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("blob"), vec![0u8; bytes]).unwrap();
        managed::write(
            &dir,
            &Metadata {
                managed_by: managed::MANAGED_BY.into(),
                version: 1,
                workspace_root: PathBuf::from("/ws").join(name),
                created_at: last_used.into(),
                last_used_at: last_used.into(),
                size_bytes: None,
                measured_at: None,
            },
        )
        .unwrap();
        dir
    }

    fn fixture() -> (tempfile::TempDir, PathBuf, PathBuf, PathBuf, PathBuf) {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("targets");
        let old = managed_dir(&root, "old-11111111", "2026-01-01T00:00:00Z", 300);
        let mid = managed_dir(&root, "mid-22222222", "2026-02-01T00:00:00Z", 200);
        let new = managed_dir(&root, "new-33333333", "2026-03-01T00:00:00Z", 100);
        let decoy = root.join("decoy");
        std::fs::create_dir_all(&decoy).unwrap();
        std::fs::write(decoy.join("blob"), vec![0u8; 999]).unwrap();
        std::fs::write(root.join("loose-file"), b"x").unwrap();
        (tmp, old, mid, new, decoy)
    }

    const NOW: OffsetDateTime = datetime!(2026-03-10 00:00 UTC);

    fn age_rule() -> Rules {
        Rules {
            max_age_days: Some(30),
            ..Rules::default()
        }
    }

    /// A junction `link` to `target` (no privilege needed, unlike a symlink). `None` and a
    /// printed reason when `mklink` cannot be run.
    #[cfg(windows)]
    fn junction(link: &Path, target: &Path) -> Option<()> {
        let out = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(link)
            .arg(target)
            .output()
            .ok()?;
        if out.status.success() {
            Some(())
        } else {
            eprintln!(
                "skipped: mklink /J failed: {}",
                String::from_utf8_lossy(&out.stdout)
            );
            None
        }
    }

    #[test]
    fn age_rule_selects_only_stale_managed_dirs() {
        let (tmp, old, mid, new, decoy) = fixture();
        let root = tmp.path().join("targets");
        let p = plan(&root, age_rule(), None, NOW).unwrap();
        let del: Vec<_> = p.delete.iter().map(|(e, _)| e.path.clone()).collect();
        assert_eq!(del, vec![old.clone(), mid.clone()]);
        assert_eq!(p.keep.len(), 1);
        assert_eq!(p.keep[0].path, new);
        assert_eq!(p.skipped.len(), 2, "{:?}", p.skipped);
        assert!(
            p.skipped
                .iter()
                .any(|s| s.path == decoy && s.reason == "no marker file")
        );
        assert_eq!(p.total_bytes, 600 + 3 * p.keep[0].meta_size_overhead());
        assert_eq!(p.recover_bytes, 500 + 2 * p.keep[0].meta_size_overhead());
    }

    #[test]
    fn size_rule_drops_least_recently_used_first() {
        let (tmp, old, mid, new, _) = fixture();
        let root = tmp.path().join("targets");
        let overhead = std::fs::metadata(new.join(managed::META_FILE))
            .unwrap()
            .len();
        // Keep under 350 bytes of payload (+ marker files): drops old (300), then mid (200).
        let limit = 150 + 2 * overhead;
        let p = plan(
            &root,
            Rules {
                max_total_bytes: Some(limit),
                ..Rules::default()
            },
            None,
            NOW,
        )
        .unwrap();
        let del: Vec<_> = p.delete.iter().map(|(e, _)| e.path.clone()).collect();
        assert_eq!(del, vec![old, mid]);
        assert_eq!(p.keep[0].path, new);
    }

    #[test]
    fn all_selects_every_managed_dir_but_the_active_one() {
        let (tmp, old, mid, new, decoy) = fixture();
        let root = tmp.path().join("targets");
        let rules = Rules {
            all: true,
            ..Rules::default()
        };
        let p = plan(&root, rules, Some(&new), NOW).unwrap();
        let del: Vec<_> = p.delete.iter().map(|(e, _)| e.path.clone()).collect();
        assert_eq!(del, vec![old, mid]);
        assert!(p.keep.iter().any(|e| e.path == new && e.active));
        assert!(p.delete.iter().all(|(_, why)| why == "--all"));
        assert!(p.skipped.iter().any(|s| s.path == decoy));
    }

    #[test]
    fn active_workspace_dir_is_never_selected() {
        let (tmp, old, _, _, _) = fixture();
        let root = tmp.path().join("targets");
        let p = plan(
            &root,
            Rules {
                max_age_days: Some(1),
                max_total_bytes: Some(1),
                all: true,
            },
            Some(&old),
            NOW,
        )
        .unwrap();
        assert!(p.delete.iter().all(|(e, _)| e.path != old));
        assert!(p.keep.iter().any(|e| e.path == old && e.active));
    }

    #[test]
    fn execute_removes_selected_and_nothing_else() {
        let (tmp, old, mid, new, decoy) = fixture();
        let root = tmp.path().join("targets");
        let p = plan(&root, age_rule(), None, NOW).unwrap();
        // Dry run is the caller's decision: the plan itself deletes nothing.
        assert!(old.exists() && mid.exists());

        let out = execute(&p, &[]).unwrap();
        assert!(out.failures.is_empty(), "{:?}", out.failures);
        assert_eq!(out.removed_bytes, p.recover_bytes);
        assert_eq!(out.removed_dirs, 2);
        assert!(!old.exists());
        assert!(!mid.exists());
        assert!(new.exists());
        assert!(decoy.exists());
        assert!(root.join("loose-file").exists());
    }

    #[test]
    fn execute_refuses_when_marker_disappeared() {
        let (tmp, old, _, _, _) = fixture();
        let root = tmp.path().join("targets");
        let p = plan(&root, age_rule(), None, NOW).unwrap();
        std::fs::remove_file(old.join(managed::META_FILE)).unwrap();
        let out = execute(&p, &[]).unwrap();
        assert!(old.exists());
        assert!(old.join("blob").exists(), "contents untouched");
        assert_eq!(out.failures.len(), 1);
        assert!(out.failures[0].1.contains("marker is gone"));
        // The other selected directory (mid) was still removed.
        assert_eq!(out.removed_dirs, 1);
    }

    #[test]
    fn a_marker_that_is_malformed_or_not_motuss_is_skipped_with_its_reason() {
        let (tmp, old, _, _, _) = fixture();
        let root = tmp.path().join("targets");
        let bad = root.join("bad-marker");
        std::fs::create_dir_all(&bad).unwrap();
        std::fs::write(bad.join(managed::META_FILE), b"{ nope").unwrap();
        let theirs = root.join("theirs");
        std::fs::create_dir_all(&theirs).unwrap();
        std::fs::write(
            theirs.join(managed::META_FILE),
            r#"{"managed_by":"someone-else","version":1,"workspace_root":"/x","created_at":"2020-01-01T00:00:00Z","last_used_at":"2020-01-01T00:00:00Z"}"#,
        )
        .unwrap();
        let rules = Rules {
            all: true,
            ..Rules::default()
        };
        let p = plan(&root, rules, None, NOW).unwrap();
        for dir in [&bad, &theirs] {
            let s = p.skipped.iter().find(|s| &s.path == dir).expect("skipped");
            assert_eq!(s.reason, "marker is malformed or not Motus's");
        }
        assert!(p.delete.iter().any(|(e, _)| e.path == old));
        let out = execute(&p, &[]).unwrap();
        assert!(out.failures.is_empty());
        assert!(bad.join(managed::META_FILE).exists() && theirs.join(managed::META_FILE).exists());
    }

    #[test]
    fn a_root_too_close_to_the_top_or_holding_a_protected_path_is_refused() {
        let tmp = tempfile::tempdir().unwrap();
        // Nothing may be deleted: a plan with an entry is made by hand, to see `execute` refuse.
        let victim = tmp.path().join("victim");
        std::fs::create_dir_all(&victim).unwrap();
        std::fs::write(victim.join("keep"), "x").unwrap();
        let refused = |root: &Path, protected: &[PathBuf]| {
            let p = Plan {
                root: root.to_path_buf(),
                delete: vec![],
                keep: vec![],
                skipped: vec![],
                total_bytes: 0,
                recover_bytes: 0,
            };
            execute(&p, protected).is_err()
        };
        assert!(refused(Path::new("C:\\"), &[]), "a drive root");
        assert!(refused(Path::new("targets"), &[]), "one component");
        assert!(refused(Path::new("\\\\host\\share"), &[]), "a share root");
        let profile = tmp.path().join("profile");
        let data = profile.join("AppData").join("motus");
        std::fs::create_dir_all(&data).unwrap();
        assert!(
            refused(&profile, std::slice::from_ref(&profile)),
            "the profile itself"
        );
        assert!(
            refused(&data, std::slice::from_ref(&data)),
            "the Motus data folder"
        );
        assert!(
            refused(&profile.join("AppData"), std::slice::from_ref(&data)),
            "a folder above the data folder"
        );
        assert!(
            !refused(
                &data.join("build").join("targets"),
                &[data.clone(), profile]
            ),
            "a folder below them is fine"
        );
        assert!(victim.join("keep").exists());
    }

    #[test]
    fn a_selected_path_that_is_not_directly_under_the_root_is_refused() {
        let (tmp, old, _, _, _) = fixture();
        let root = tmp.path().join("targets");
        let mut p = plan(&root, age_rule(), None, NOW).unwrap();
        // The root says `targets`, the entry lives one level deeper.
        let nested = root.join("old-11111111");
        std::fs::create_dir_all(nested.join("inner")).unwrap();
        managed::touch(&nested.join("inner"), Path::new("/ws")).unwrap();
        p.delete.clear();
        let mut entry = scan(&nested, None).unwrap().0.remove(0);
        entry.path = nested.join("inner");
        p.delete.push((entry, "test".into()));
        let out = execute(&p, &[]).unwrap();
        assert_eq!(out.failures.len(), 1);
        assert!(out.failures[0].1.contains("not directly inside"));
        assert!(nested.join("inner").exists() && old.exists());
    }

    /// A locked file inside a managed dir must leave the marker in place so the dir is retried
    /// next time, and must not stop the other deletions.
    #[cfg(windows)]
    #[test]
    fn locked_file_keeps_marker_and_continues_with_others() {
        use std::os::windows::fs::OpenOptionsExt;
        let (tmp, old, mid, _, _) = fixture();
        let root = tmp.path().join("targets");
        let nested = old.join("release");
        std::fs::create_dir_all(&nested).unwrap();
        let locked_path = nested.join("locked.exe");
        std::fs::write(&locked_path, b"x").unwrap();
        let _lock = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(0) // deny delete while open
            .open(&locked_path)
            .unwrap();

        let p = plan(&root, age_rule(), None, NOW).unwrap();
        let out = execute(&p, &[]).unwrap();
        assert_eq!(out.failures.len(), 1, "{:?}", out.failures);
        assert_eq!(out.failures[0].0, old);
        assert!(
            old.join(managed::META_FILE).exists(),
            "marker survives a partial delete"
        );
        assert!(managed::read(&old).is_some());
        assert!(!mid.exists(), "the other selected dir was still removed");
        assert_eq!(out.removed_dirs, 1);
    }

    #[cfg(windows)]
    #[test]
    fn a_junction_under_the_root_is_neither_followed_nor_deleted() {
        let (tmp, _, _, _, _) = fixture();
        let root = tmp.path().join("targets");
        // A real, marked directory elsewhere that the junction points at.
        let outside = tmp.path().join("outside");
        let outside_dir = managed_dir(&outside, "victim", "2026-01-01T00:00:00Z", 50);
        let link = root.join("link-to-victim");
        if junction(&link, &outside_dir).is_none() {
            return;
        }
        let rules = Rules {
            all: true,
            ..Rules::default()
        };
        let p = plan(&root, rules, None, NOW).unwrap();
        let s = p.skipped.iter().find(|s| s.path == link).expect("listed");
        assert_eq!(s.reason, "symlink or junction");
        assert!(p.delete.iter().all(|(e, _)| e.path != link));
        let out = execute(&p, &[]).unwrap();
        assert!(out.failures.is_empty(), "{:?}", out.failures);
        assert!(outside_dir.join("blob").exists(), "the target was followed");
        assert!(link.exists(), "the junction itself was deleted");
    }

    #[cfg(windows)]
    #[test]
    fn a_directory_swapped_for_a_junction_after_the_plan_is_refused() {
        let (tmp, old, _, _, _) = fixture();
        let root = tmp.path().join("targets");
        let outside = tmp.path().join("outside");
        let outside_dir = managed_dir(&outside, "victim", "2026-01-01T00:00:00Z", 50);
        let p = plan(&root, age_rule(), None, NOW).unwrap();
        // Between the plan and the deletion, the directory becomes a junction.
        std::fs::remove_dir_all(&old).unwrap();
        if junction(&old, &outside_dir).is_none() {
            return;
        }
        let out = execute(&p, &[]).unwrap();
        assert!(
            out.failures
                .iter()
                .any(|(path, why)| path == &old && why.contains("not a plain directory")),
            "{:?}",
            out.failures
        );
        assert!(outside_dir.join("blob").exists(), "the target was followed");
    }

    #[cfg(windows)]
    #[test]
    fn a_junction_inside_a_managed_dir_is_unlinked_not_descended() {
        let (tmp, old, _, _, _) = fixture();
        let root = tmp.path().join("targets");
        let outside = tmp.path().join("outside-files");
        std::fs::create_dir_all(&outside).unwrap();
        std::fs::write(outside.join("precious"), "keep").unwrap();
        if junction(&old.join("inner-link"), &outside).is_none() {
            return;
        }
        let p = plan(&root, age_rule(), None, NOW).unwrap();
        let out = execute(&p, &[]).unwrap();
        assert!(out.failures.is_empty(), "{:?}", out.failures);
        assert!(!old.exists(), "the managed dir was not removed");
        assert_eq!(
            std::fs::read_to_string(outside.join("precious")).unwrap(),
            "keep"
        );
    }

    #[test]
    fn missing_root_is_empty() {
        let tmp = tempfile::tempdir().unwrap();
        let p = plan(&tmp.path().join("nope"), Rules::default(), None, NOW).unwrap();
        assert!(p.delete.is_empty() && p.keep.is_empty() && p.skipped.is_empty());
    }

    impl Entry {
        /// Size of this entry's marker file, so tests can reason in payload bytes.
        fn meta_size_overhead(&self) -> u64 {
            std::fs::metadata(self.path.join(managed::META_FILE))
                .map(|m| m.len())
                .unwrap_or(0)
        }
    }

    #[test]
    fn a_root_that_is_a_junction_is_refused() {
        let tmp = tempfile::tempdir().unwrap();
        let real = tmp.path().join("a").join("b").join("real");
        std::fs::create_dir_all(&real).unwrap();
        let link = tmp.path().join("a").join("b").join("link");
        if junction(&link, &real).is_none() {
            return;
        }
        let err = check_root(&link, &[]).unwrap_err();
        assert!(
            format!("{err:#}").contains("symlink or junction"),
            "{err:#}"
        );
        assert!(check_root(&real, &[]).is_ok());
    }

    #[test]
    fn a_directory_a_build_holds_is_not_deleted() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("a").join("targets");
        let dir = managed_dir(&root, "busy-1111111111111111", "2020-01-01T00:00:00Z", 10);
        std::fs::create_dir_all(dir.join("debug")).unwrap();
        let lock = dir.join("debug").join(".cargo-lock");
        std::fs::write(&lock, "").unwrap();
        assert!(!in_use(&dir));
        // A lock file left read-only by a finished build is not a build.
        let mut perms = std::fs::metadata(&lock).unwrap().permissions();
        perms.set_readonly(true);
        std::fs::set_permissions(&lock, perms.clone()).unwrap();
        assert!(!in_use(&dir));
        #[allow(clippy::permissions_set_readonly_false)]
        perms.set_readonly(false);
        std::fs::set_permissions(&lock, perms).unwrap();
        // Cargo keeps the file open while it builds.
        let held = std::fs::File::open(&lock).unwrap();
        assert!(in_use(&dir));
        let rules = Rules {
            max_age_days: None,
            max_total_bytes: None,
            all: true,
        };
        let now = datetime!(2026-01-01 0:00 UTC);
        let plan = plan(&root, rules, None, now).unwrap();
        let out = execute(&plan, &[]).unwrap();
        assert_eq!(out.removed_dirs, 0);
        assert!(out.failures[0].1.contains("a build is using it"));
        assert!(dir.join("blob").exists());
        drop(held);
        let out = execute(&plan, &[]).unwrap();
        assert_eq!(out.removed_dirs, 1);
        assert!(!dir.exists());
    }
}
