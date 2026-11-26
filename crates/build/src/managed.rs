//! The ownership marker written into every managed target directory. Cleanup only ever touches a
//! directory that carries a valid marker.
//!
//! The on-disk name is deliberately neutral (`.managed-target.json`, owner `motus`): the marker
//! lands on a build node, and a directory is recognised by the marker alone.
//!
//! Deviation: the original also recognised and migrated the marker names and owners of its
//! earlier versions. Everything here is new, so only the current name and owner exist.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

pub const META_FILE: &str = ".managed-target.json";
pub const MANAGED_BY: &str = "motus";
pub const META_VERSION: u32 = 1;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Metadata {
    pub managed_by: String,
    pub version: u32,
    pub workspace_root: PathBuf,
    pub created_at: String,
    pub last_used_at: String,
    /// Size of the directory as measured after the last build, so `doctor`, `target stats` and
    /// the cleanup do not walk a huge target on every call.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size_bytes: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub measured_at: Option<String>,
}

impl Metadata {
    pub fn is_valid(&self) -> bool {
        self.managed_by == MANAGED_BY && self.version == META_VERSION
    }

    pub fn last_used(&self) -> Option<OffsetDateTime> {
        OffsetDateTime::parse(&self.last_used_at, &Rfc3339).ok()
    }
}

pub fn now_rfc3339() -> String {
    OffsetDateTime::now_utc()
        .format(&Rfc3339)
        .unwrap_or_else(|_| "1970-01-01T00:00:00Z".into())
}

/// Whether `name` is the marker's file name.
pub fn is_marker_name(name: &OsStr) -> bool {
    name == META_FILE
}

/// The marker file in `dir`, when there is one.
pub fn marker_path(dir: &Path) -> Option<PathBuf> {
    Some(dir.join(META_FILE)).filter(|p| p.is_file())
}

/// The marker in `dir`, only if one exists, parses and names the right owner.
pub fn read(dir: &Path) -> Option<Metadata> {
    let text = std::fs::read_to_string(marker_path(dir)?).ok()?;
    let meta: Metadata = serde_json::from_str(&text).ok()?;
    meta.is_valid().then_some(meta)
}

/// Create `dir` if needed and write or refresh its marker.
pub fn touch(dir: &Path, workspace_root: &Path) -> Result<Metadata> {
    std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    let now = now_rfc3339();
    let meta = match read(dir) {
        Some(mut m) => {
            m.last_used_at = now;
            m
        }
        None => Metadata {
            managed_by: MANAGED_BY.into(),
            version: META_VERSION,
            workspace_root: workspace_root.to_path_buf(),
            created_at: now.clone(),
            last_used_at: now,
            size_bytes: None,
            measured_at: None,
        },
    };
    write(dir, &meta)?;
    Ok(meta)
}

/// Remember a freshly measured size in the marker.
pub fn record_size(dir: &Path, bytes: u64) -> Result<()> {
    let Some(mut meta) = read(dir) else {
        return Ok(());
    };
    meta.size_bytes = Some(bytes);
    meta.measured_at = Some(now_rfc3339());
    write(dir, &meta)
}

/// Size of one managed directory: the marker's cached value unless `measure` forces a walk (or
/// nothing was cached yet). The bool says whether it was cached.
pub fn dir_size(dir: &Path, measure: bool) -> (u64, bool) {
    if !measure && let Some(bytes) = read(dir).and_then(|m| m.size_bytes) {
        return (bytes, true);
    }
    (crate::disk::dir_size(dir), false)
}

/// Size of the whole managed root. Directories with a cached size use it; everything else
/// (foreign directories, loose files) is walked. Returns the total and whether any part of it
/// came from a cache.
pub fn root_size(root: &Path, measure: bool) -> (u64, bool) {
    let Ok(entries) = std::fs::read_dir(root) else {
        return (0, false);
    };
    let mut total = 0;
    let mut any_cached = false;
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            let (bytes, cached) = dir_size(&path, measure);
            total += bytes;
            any_cached |= cached;
        } else if let Ok(m) = entry.metadata() {
            total += m.len();
        }
    }
    (total, any_cached)
}

/// Write the marker.
pub fn write(dir: &Path, meta: &Metadata) -> Result<()> {
    let path = dir.join(META_FILE);
    let text = serde_json::to_string_pretty(meta)?;
    std::fs::write(&path, text).with_context(|| format!("writing {}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn touch_creates_then_refreshes() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("proj-abcd1234");
        let first = touch(&dir, Path::new("/ws")).unwrap();
        assert!(dir.join(META_FILE).is_file());
        assert_eq!(first.managed_by, MANAGED_BY);
        assert_eq!(first.created_at, first.last_used_at);

        let mut aged = first.clone();
        aged.last_used_at = "2020-01-01T00:00:00Z".into();
        write(&dir, &aged).unwrap();

        let second = touch(&dir, Path::new("/other")).unwrap();
        assert_eq!(
            second.created_at, first.created_at,
            "created_at is preserved"
        );
        assert_eq!(
            second.workspace_root,
            PathBuf::from("/ws"),
            "existing marker is kept"
        );
        assert_ne!(second.last_used_at, "2020-01-01T00:00:00Z");
    }

    #[test]
    fn read_rejects_foreign_or_broken_markers() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        assert!(read(dir).is_none(), "no marker");

        std::fs::write(dir.join(META_FILE), "not json").unwrap();
        assert!(read(dir).is_none(), "broken marker");

        std::fs::write(
            dir.join(META_FILE),
            r#"{"managed_by":"someone-else","version":1,"workspace_root":"/x","created_at":"2020-01-01T00:00:00Z","last_used_at":"2020-01-01T00:00:00Z"}"#,
        )
        .unwrap();
        assert!(read(dir).is_none(), "foreign owner");

        std::fs::write(
            dir.join(META_FILE),
            r#"{"managed_by":"motus","version":99,"workspace_root":"/x","created_at":"2020-01-01T00:00:00Z","last_used_at":"2020-01-01T00:00:00Z"}"#,
        )
        .unwrap();
        assert!(read(dir).is_none(), "unknown version");

        std::fs::write(
            dir.join(META_FILE),
            r#"{"managed_by":"motus","version":1,"workspace_root":"/x","created_at":"2020-01-01T00:00:00Z","last_used_at":"2020-01-01T00:00:00Z","extra":true}"#,
        )
        .unwrap();
        let m = read(dir).expect("valid marker with extra field");
        assert_eq!(m.last_used().unwrap().year(), 2020);
        assert!(is_marker_name(OsStr::new(META_FILE)));
        assert!(!is_marker_name(OsStr::new("other.json")));
    }

    #[test]
    fn size_cache_round_trips_and_survives_touch() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("root");
        let dir = root.join("proj-abcd1234");
        touch(&dir, Path::new("/ws")).unwrap();
        std::fs::write(dir.join("blob"), [0u8; 500]).unwrap();
        assert!(!dir_size(&dir, false).1, "nothing cached yet: walked");

        record_size(&dir, 123_456).unwrap();
        assert_eq!(dir_size(&dir, false), (123_456, true));
        let (walked, cached) = dir_size(&dir, true);
        assert!(!cached && walked >= 500, "--measure walks: {walked}");

        touch(&dir, Path::new("/ws")).unwrap();
        assert_eq!(
            read(&dir).unwrap().size_bytes,
            Some(123_456),
            "touch keeps the cache"
        );

        let foreign = root.join("foreign");
        std::fs::create_dir_all(&foreign).unwrap();
        std::fs::write(foreign.join("x"), [0u8; 100]).unwrap();
        std::fs::write(root.join("loose"), [0u8; 10]).unwrap();
        assert_eq!(root_size(&root, false), (123_456 + 100 + 10, true));
        let (measured, cached) = root_size(&root, true);
        assert!(!cached && measured >= 500 + 100 + 10);
        assert_eq!(root_size(&root.join("missing"), false), (0, false));
    }
}
