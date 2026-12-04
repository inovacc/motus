//! Organising the files of a folder, by code (BACKLOG M-30).
//!
//! Four steps, each its own call, and no model in any of them:
//!
//! 1. `inventory`: what is there. Counts, sizes, a category per file decided by the first bytes
//!    of its content and then by its extension, and the files that are the same (SHA-256).
//! 2. `plan`: the exact moves that would put each file in the folder of its category, kept as a
//!    file in Motus's folder. It is a dry run: nothing moves.
//! 3. The person approves that exact plan (`motus files approve <id>`): the approval holds the
//!    SHA-256 of the plan file, so a plan that changed afterwards is not the one approved.
//! 4. `apply`: each move is written to a journal before and after it is made, the file's hash is
//!    checked before (it is still the file that was planned) and after (it arrived whole). A run
//!    that was interrupted goes on from the journal. `rollback` takes the moves back.
//!
//! Nothing here deletes a file. A duplicate is reported and moved like any other file; a target
//! that exists is never written over.

use std::collections::{BTreeMap, HashSet};
use std::io::Write as _;
use std::path::{Component, Path, PathBuf};

use serde_json::{Value, json};

/// The most files one folder is organised with; more is refused, not cut.
const MOST_FILES: usize = 20_000;
pub(crate) const TOO_MANY: &str = "too_many_files";
pub(crate) const FOLDER: &str = "folder_not_allowed";
pub(crate) const PLAN_UNKNOWN: &str = "plan_unknown";
pub(crate) const NOT_APPROVED: &str = "plan_not_approved";
pub(crate) const PLAN_CHANGED: &str = "plan_changed";
pub(crate) const PARTLY: &str = "partly_applied";

const CATEGORIES: [(&str, &[&str]); 7] = [
    (
        "Documents",
        &[
            "txt", "md", "doc", "docx", "pdf", "xls", "xlsx", "ppt", "pptx", "odt", "csv", "rtf",
        ],
    ),
    (
        "Images",
        &[
            "png", "jpg", "jpeg", "gif", "bmp", "webp", "svg", "tif", "tiff", "heic",
        ],
    ),
    ("Audio", &["mp3", "wav", "flac", "ogg", "m4a"]),
    ("Video", &["mp4", "mkv", "avi", "mov", "wmv", "webm"]),
    ("Archives", &["zip", "7z", "rar", "gz", "tar"]),
    (
        "Code",
        &[
            "rs", "py", "js", "ts", "go", "java", "c", "cpp", "h", "cs", "json", "toml", "yaml",
            "yml", "xml", "html", "css", "sh", "ps1",
        ],
    ),
    ("Programs", &["exe", "msi", "dll", "bat", "cmd"]),
];
const OTHER: &str = "Other";

fn by_extension(ext: &str) -> &'static str {
    CATEGORIES
        .iter()
        .find(|(_, exts)| exts.contains(&ext))
        .map_or(OTHER, |(name, _)| name)
}

/// The category the first bytes of a file say, when they say one.
fn by_content(head: &[u8], ext: &str) -> Option<&'static str> {
    let is = |magic: &[u8]| head.starts_with(magic);
    if is(b"%PDF") {
        Some("Documents")
    } else if is(b"\x89PNG") || is(b"\xFF\xD8\xFF") || is(b"GIF8") {
        Some("Images")
    } else if is(b"PK\x03\x04") {
        Some(if ["docx", "xlsx", "pptx", "odt"].contains(&ext) {
            "Documents"
        } else {
            "Archives"
        })
    } else if is(b"7z\xBC\xAF") || is(b"Rar!") || is(b"\x1F\x8B") {
        Some("Archives")
    } else if is(b"ID3") || is(b"fLaC") || is(b"OggS") {
        Some("Audio")
    } else if is(b"MZ") && head.len() >= 64 {
        Some("Programs")
    } else {
        by_container(head)
    }
}

/// The kind a container says it holds, read past its first bytes: RIFF, ISO media, Matroska, TIFF.
fn by_container(head: &[u8]) -> Option<&'static str> {
    let at = |from: usize, magic: &[u8]| head.get(from..from + magic.len()) == Some(magic);
    if at(0, b"RIFF") {
        // The form type is after the four bytes of the size.
        return [
            (&b"WAVE"[..], "Audio"),
            (b"AVI ", "Video"),
            (b"WEBP", "Images"),
        ]
        .iter()
        .find(|(form, _)| at(8, form))
        .map(|(_, kind)| *kind);
    }
    if at(4, b"ftyp") {
        // The major brand says what the ISO media file is for.
        let brand = head.get(8..12)?;
        return Some(match brand {
            b"M4A " | b"M4B " => "Audio",
            b"heic" | b"heix" | b"mif1" | b"avif" => "Images",
            _ => "Video",
        });
    }
    if at(0, b"\x1AE\xDF\xA3") {
        return Some("Video");
    }
    (at(0, b"II*\0") || at(0, b"MM\0*")).then_some("Images")
}

struct Found {
    /// Relative to the folder, with `/`.
    rel: String,
    bytes: u64,
    category: &'static str,
    /// The category the extension said, when the content said another.
    mismatch: Option<&'static str>,
}

type Refusal = (&'static str, String);

/// The folder as a path Motus organises: absolute, a folder, not the root of a drive and not
/// inside Windows or the program folders.
fn allowed(folder: &str) -> Result<PathBuf, Refusal> {
    let path = PathBuf::from(folder);
    if !path.is_absolute() || !path.is_dir() {
        return Err((
            crate::code::INVALID,
            format!("{folder} is not the full path of a folder"),
        ));
    }
    let normal = path
        .components()
        .filter(|c| matches!(c, Component::Normal(_)))
        .count();
    let lower = folder.replace('/', "\\").to_lowercase();
    let system = [
        "\\windows",
        "\\program files",
        "\\program files (x86)",
        "\\programdata",
    ]
    .iter()
    .any(|part| {
        lower
            .get(2..)
            .is_some_and(|rest| rest == *part || rest.starts_with(&format!("{part}\\")))
    });
    if normal == 0 || system {
        return Err((
            FOLDER,
            format!(
                "{folder} is the root of a drive or a folder of the system; Motus does not organise it"
            ),
        ));
    }
    Ok(path)
}

fn walk(root: &Path) -> Result<Vec<Found>, Refusal> {
    let (mut found, mut pending) = (Vec::new(), vec![root.to_path_buf()]);
    while let Some(dir) = pending.pop() {
        let entries = std::fs::read_dir(&dir)
            .map_err(|e| (crate::code::FAILED, format!("{}: {e}", dir.display())))?;
        for entry in entries.filter_map(Result::ok) {
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            // A link is not followed and not moved: what it points to is somewhere else.
            if kind.is_symlink() {
                continue;
            }
            let path = entry.path();
            if kind.is_dir() {
                pending.push(path);
                continue;
            }
            if found.len() == MOST_FILES {
                return Err((
                    TOO_MANY,
                    format!("more than {MOST_FILES} files; organise a folder inside it"),
                ));
            }
            let rel = path
                .strip_prefix(root)
                .unwrap_or(&path)
                .to_string_lossy()
                .replace('\\', "/");
            let ext = path
                .extension()
                .map(|e| e.to_string_lossy().to_lowercase())
                .unwrap_or_default();
            let mut head = [0u8; 64];
            let read = std::fs::File::open(&path)
                .and_then(|mut f| std::io::Read::read(&mut f, &mut head))
                .unwrap_or(0);
            let (said, content) = (by_extension(&ext), by_content(&head[..read], &ext));
            found.push(Found {
                rel,
                bytes: entry.metadata().map(|m| m.len()).unwrap_or(0),
                category: content.unwrap_or(said),
                mismatch: content
                    .filter(|c| *c != said && said != OTHER)
                    .map(|_| said),
            });
        }
    }
    found.sort_by(|a, b| a.rel.cmp(&b.rel));
    Ok(found)
}

fn refusal(action: &str, (code, detail): Refusal) -> Value {
    crate::code::refusal(action, code, detail)
}

/// What is in the folder. Reads; changes nothing.
pub(crate) fn inventory(folder: &str) -> Value {
    let (root, found) =
        match allowed(folder).and_then(|root| walk(&root).map(|found| (root, found))) {
            Ok(found) => found,
            Err(why) => return refusal("files_inventory", why),
        };
    let mut categories = BTreeMap::<&str, (u64, u64)>::new();
    let mut extensions = BTreeMap::<String, u64>::new();
    let mut sizes = BTreeMap::<u64, Vec<&Found>>::new();
    for file in &found {
        let row = categories.entry(file.category).or_default();
        *row = (row.0 + 1, row.1 + file.bytes);
        let ext = Path::new(&file.rel)
            .extension()
            .map(|e| e.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        *extensions.entry(ext).or_default() += 1;
        if file.bytes > 0 {
            sizes.entry(file.bytes).or_default().push(file);
        }
    }
    // Only files of the same size can be the same file: only those are read whole.
    let mut same = BTreeMap::<String, (u64, Vec<&str>)>::new();
    for (bytes, files) in sizes.iter().filter(|(_, files)| files.len() > 1) {
        for file in files {
            if let Ok(hash) = win32::sha256_file(&root.join(&file.rel)) {
                same.entry(hash)
                    .or_insert((*bytes, Vec::new()))
                    .1
                    .push(&file.rel);
            }
        }
    }
    let groups: Vec<(&String, &(u64, Vec<&str>))> = same
        .iter()
        .filter(|(_, (_, files))| files.len() > 1)
        .collect();
    let spare: u64 = groups
        .iter()
        .map(|(_, (bytes, files))| bytes * (files.len() as u64 - 1))
        .sum();
    let mut top: Vec<(String, u64)> = extensions.into_iter().collect();
    top.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    let categories: serde_json::Map<String, Value> = categories
        .iter()
        .map(|(name, (files, bytes))| {
            (
                (*name).to_owned(),
                json!({ "files": files, "bytes": bytes }),
            )
        })
        .collect();
    json!({
        "action": "files_inventory", "status": "completed", "code": crate::code::OK, "folder": root,
        "files": found.len(), "bytes": found.iter().map(|f| f.bytes).sum::<u64>(),
        "categories": categories,
        "extensions": top.iter().take(20).map(|(ext, files)| json!({ "extension": ext, "files": files })).collect::<Vec<_>>(),
        "duplicate_groups": groups.len(), "duplicate_bytes": spare,
        "duplicates": groups.iter().take(50).map(|(hash, (bytes, files))| json!({ "sha256": hash, "bytes": bytes, "files": files })).collect::<Vec<_>>(),
        "content_says_otherwise": found.iter().filter_map(|f| f.mismatch.map(|said| json!({ "file": f.rel, "extension_says": said, "content_says": f.category }))).take(50).collect::<Vec<_>>(),
    })
}

fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 40 && id.chars().all(|c| c.is_ascii_alphanumeric())
}

fn plan_file(dir: &Path, id: &str) -> PathBuf {
    dir.join(format!("{id}.plan.json"))
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

/// `Documents/name.txt`, or `Documents/name (2).txt` when that is taken on disk or in the plan.
fn target(root: &Path, category: &str, rel: &str, taken: &mut HashSet<String>) -> String {
    let name = Path::new(rel);
    let stem = name
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let ext = name
        .extension()
        .map(|e| format!(".{}", e.to_string_lossy()))
        .unwrap_or_default();
    let mut n = 1u32;
    loop {
        let candidate = if n == 1 {
            format!("{category}/{stem}{ext}")
        } else {
            format!("{category}/{stem} ({n}){ext}")
        };
        if !root.join(&candidate).exists() && taken.insert(candidate.to_lowercase()) {
            return candidate;
        }
        n += 1;
    }
}

/// The exact moves that would organise the folder, kept in `dir` as `<id>.plan.json`. Nothing
/// moves. A file already in the folder of its category stays where it is.
pub(crate) fn plan(folder: &str, dir: &Path, id: &str) -> Value {
    let (root, found) =
        match allowed(folder).and_then(|root| walk(&root).map(|found| (root, found))) {
            Ok(found) => found,
            Err(why) => return refusal("files_plan", why),
        };
    let (mut taken, mut moves, mut unreadable) = (HashSet::new(), Vec::new(), Vec::new());
    let in_place = |file: &Found| {
        file.rel
            .split_once('/')
            .is_some_and(|(top, _)| top.eq_ignore_ascii_case(file.category))
    };
    for file in found.iter().filter(|file| !in_place(file)) {
        match win32::sha256_file(&root.join(&file.rel)) {
            Ok(hash) => moves.push(json!({
                "from": file.rel, "to": target(&root, file.category, &file.rel, &mut taken), "bytes": file.bytes, "sha256": hash,
            })),
            Err(e) => unreadable.push(json!({ "file": file.rel, "why": e.to_string() })),
        }
    }
    let mut per = BTreeMap::<String, u64>::new();
    for step in &moves {
        *per.entry(
            step["to"]
                .as_str()
                .unwrap_or_default()
                .split('/')
                .next()
                .unwrap_or_default()
                .to_owned(),
        )
        .or_default() += 1;
    }
    let kept = json!({ "plan_id": id, "folder": root, "created_ms": now_ms(), "moves": moves });
    let path = plan_file(dir, id);
    if let Err(e) =
        std::fs::create_dir_all(dir).and_then(|()| std::fs::write(&path, kept.to_string()))
    {
        return refusal(
            "files_plan",
            (crate::code::FAILED, format!("{}: {e}", path.display())),
        );
    }
    json!({
        "action": "files_plan", "status": "completed", "code": crate::code::OK, "dry_run": true,
        "plan_id": id, "plan_file": path, "folder": root,
        "files": found.len(), "moves": moves.len(), "stay": found.len() - moves.len() - unreadable.len(),
        "moves_per_folder": per, "not_read": unreadable,
        "first_moves": moves.iter().take(20).map(|m| json!({ "from": m["from"], "to": m["to"] })).collect::<Vec<_>>(),
        "next": format!("nothing moved; the person approves this exact plan with: motus files approve {id}"),
    })
}

struct Plan {
    root: PathBuf,
    /// From, to, SHA-256.
    moves: Vec<(String, String, String)>,
    /// SHA-256 of the plan file as it is now.
    hash: String,
}

fn load(dir: &Path, id: &str) -> Result<Plan, Refusal> {
    let unknown = || (PLAN_UNKNOWN, format!("there is no plan {id}"));
    if !valid_id(id) {
        return Err(unknown());
    }
    let bytes = std::fs::read(plan_file(dir, id)).map_err(|_| unknown())?;
    let kept: Value = serde_json::from_slice(&bytes)
        .map_err(|e| (PLAN_CHANGED, format!("the plan file is not a plan: {e}")))?;
    let text = |v: &Value| v.as_str().map(str::to_owned);
    let inside = |rel: &str| {
        !rel.is_empty()
            && Path::new(rel)
                .components()
                .all(|c| matches!(c, Component::Normal(_)))
    };
    let moves: Option<Vec<(String, String, String)>> = kept["moves"].as_array().and_then(|moves| {
        moves
            .iter()
            .map(|m| {
                Some((text(&m["from"])?, text(&m["to"])?, text(&m["sha256"])?))
                    .filter(|(from, to, _)| inside(from) && inside(to))
            })
            .collect()
    });
    match (text(&kept["folder"]), moves) {
        (Some(root), Some(moves)) => Ok(Plan {
            root: PathBuf::from(root),
            moves,
            hash: win32::sha256_hex(&bytes),
        }),
        _ => Err((
            PLAN_CHANGED,
            "the plan file is not a plan: a move leaves the folder or lacks a part".into(),
        )),
    }
}

/// The person's approval of the plan as its file is now. Returns the number of its moves.
pub(crate) fn approve(dir: &Path, id: &str) -> Result<usize, (&'static str, String)> {
    let plan = load(dir, id)?;
    std::fs::write(dir.join(format!("{id}.approved")), &plan.hash)
        .map_err(|e| (crate::code::FAILED, e.to_string()))?;
    Ok(plan.moves.len())
}

fn approved(dir: &Path, id: &str, plan: &Plan) -> Result<(), Refusal> {
    match std::fs::read_to_string(dir.join(format!("{id}.approved"))) {
        Err(_) => Err((
            NOT_APPROVED,
            format!(
                "the person has not approved this plan; they do it with: motus files approve {id}"
            ),
        )),
        Ok(hash) if hash.trim() != plan.hash => Err((
            PLAN_CHANGED,
            "the plan file is not the one the person approved".into(),
        )),
        Ok(_) => Ok(()),
    }
}

struct Journal {
    file: PathBuf,
    /// The last state written for each move.
    last: BTreeMap<usize, String>,
}

impl Journal {
    fn open(dir: &Path, id: &str) -> Self {
        let file = dir.join(format!("{id}.journal.jsonl"));
        let last = std::fs::read_to_string(&file)
            .unwrap_or_default()
            .lines()
            .filter_map(|line| serde_json::from_str::<Value>(line).ok())
            .filter_map(|line| {
                Some((
                    usize::try_from(line["move"].as_u64()?).ok()?,
                    line["state"].as_str()?.to_owned(),
                ))
            })
            .collect();
        Self { file, last }
    }

    /// One line, written before the next thing is done. A journal that cannot be written stops
    /// the run: a move nobody wrote down could not be taken back.
    fn note(&mut self, n: usize, state: &str) -> Result<(), String> {
        let line = json!({ "move": n, "state": state, "at_ms": now_ms() });
        std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.file)
            .and_then(|mut file| writeln!(file, "{line}").and_then(|()| file.sync_data()))
            .map_err(|e| format!("the journal {}: {e}", self.file.display()))?;
        self.last.insert(n, state.to_owned());
        Ok(())
    }
}

/// Makes the moves of an approved plan that are not made yet.
pub(crate) fn apply(dir: &Path, id: &str) -> Value {
    let plan = match load(dir, id).and_then(|plan| approved(dir, id, &plan).map(|()| plan)) {
        Ok(plan) => plan,
        Err(why) => return refusal("files_apply", why),
    };
    let mut journal = Journal::open(dir, id);
    let (mut moved, mut already, mut skipped) = (0usize, 0usize, Vec::new());
    for (n, (from, to, hash)) in plan.moves.iter().enumerate() {
        let (source, dest) = (plan.root.join(from), plan.root.join(to));
        let is = |path: &Path| win32::sha256_file(path).is_ok_and(|found| found == *hash);
        let state = journal.last.get(&n).cloned().unwrap_or_default();
        if state == "done" {
            already += 1;
            continue;
        }
        // Begun and not ended: the rename either happened or it did not.
        let arrived = state == "begun" && !source.exists() && is(&dest);
        if !arrived {
            let why = if !source.is_file() {
                Some("source_missing".to_owned())
            } else if !is(&source) {
                Some("source_changed".to_owned())
            } else if dest.exists() {
                Some("target_exists".to_owned())
            } else {
                None
            };
            if let Some(why) = why {
                skipped.push(json!({ "from": from, "to": to, "why": why }));
                continue;
            }
            let ready = dest
                .parent()
                .map_or(Ok(()), std::fs::create_dir_all)
                .map_err(|e| e.to_string())
                .and_then(|()| journal.note(n, "begun"));
            if let Err(why) = ready {
                return refusal("files_apply", (crate::code::FAILED, why));
            }
            if let Err(e) = std::fs::rename(&source, &dest) {
                skipped.push(json!({ "from": from, "to": to, "why": format!("not_moved: {e}") }));
                continue;
            }
            if !is(&dest) {
                let _ = std::fs::rename(&dest, &source);
                skipped
                    .push(json!({ "from": from, "to": to, "why": "hash_differs_after_the_move" }));
                continue;
            }
        }
        if let Err(why) = journal.note(n, "done") {
            return refusal("files_apply", (crate::code::FAILED, why));
        }
        moved += 1;
    }
    json!({
        "action": "files_apply", "status": "completed", "code": if skipped.is_empty() { crate::code::OK } else { PARTLY },
        "plan_id": id, "folder": plan.root, "moves": plan.moves.len(), "moved": moved, "already_moved": already,
        "skipped": skipped, "journal": journal.file, "deleted": 0,
    })
}

/// Takes back the moves the journal says were made, the last one first.
pub(crate) fn rollback(dir: &Path, id: &str) -> Value {
    let plan = match load(dir, id) {
        Ok(plan) => plan,
        Err(why) => return refusal("files_rollback", why),
    };
    let mut journal = Journal::open(dir, id);
    let (mut undone, mut kept) = (0usize, Vec::new());
    for (n, (from, to, hash)) in plan.moves.iter().enumerate().rev() {
        if journal.last.get(&n).map(String::as_str) != Some("done") {
            continue;
        }
        let (source, dest) = (plan.root.join(from), plan.root.join(to));
        let why = if source.exists() {
            Some("the first place is taken".to_owned())
        } else if !win32::sha256_file(&dest).is_ok_and(|found| found == *hash) {
            Some("the file is no longer the one that was moved".to_owned())
        } else {
            source
                .parent()
                .map_or(Ok(()), std::fs::create_dir_all)
                .and_then(|()| std::fs::rename(&dest, &source))
                .err()
                .map(|e| e.to_string())
        };
        if let Some(why) = why {
            kept.push(json!({ "file": to, "why": why }));
            continue;
        }
        if let Err(why) = journal.note(n, "undone") {
            return refusal("files_rollback", (crate::code::FAILED, why));
        }
        undone += 1;
        // The folder the move made, when nothing else is in it. A folder with anything stays.
        if let Some(parent) = dest.parent() {
            let _ = std::fs::remove_dir(parent);
        }
    }
    json!({
        "action": "files_rollback", "status": "completed", "code": if kept.is_empty() { crate::code::OK } else { PARTLY },
        "plan_id": id, "folder": plan.root, "undone": undone, "left_where_they_are": kept, "journal": journal.file,
    })
}

/// The plans kept in `dir`: id, folder, moves, approved or not, moves made.
pub(crate) fn plans(dir: &Path) -> Vec<Value> {
    let mut ids: Vec<String> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .filter_map(|entry| {
            entry
                .file_name()
                .to_string_lossy()
                .strip_suffix(".plan.json")
                .map(str::to_owned)
        })
        .collect();
    ids.sort();
    ids.iter()
        .filter_map(|id| {
            let plan = load(dir, id).ok()?;
            let made = Journal::open(dir, id).last.values().filter(|state| *state == "done").count();
            Some(json!({
                "plan_id": id, "folder": plan.root, "moves": plan.moves.len(), "made": made,
                "approval": match approved(dir, id, &plan) { Ok(()) => "approved", Err((code, _)) => code },
                "list": plan.moves.iter().map(|(from, to, _)| json!({ "from": from, "to": to })).collect::<Vec<_>>(),
            }))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_container_says_what_it_holds_past_its_first_bytes() {
        let riff = |form: &[u8]| [b"RIFF\x10\0\0\0", form].concat();
        let iso = |brand: &[u8]| [b"\0\0\0\x18ftyp", brand].concat();
        assert_eq!(by_content(&riff(b"WAVE"), "wav"), Some("Audio"));
        assert_eq!(by_content(&riff(b"AVI "), "avi"), Some("Video"));
        assert_eq!(by_content(&riff(b"WEBP"), "jpg"), Some("Images"));
        assert_eq!(by_content(&riff(b"CDR "), "cdr"), None);
        assert_eq!(by_content(&iso(b"M4A "), "mp4"), Some("Audio"));
        assert_eq!(by_content(&iso(b"heic"), "heic"), Some("Images"));
        assert_eq!(by_content(&iso(b"isom"), "txt"), Some("Video"));
        assert_eq!(by_content(b"\x1AE\xDF\xA3rest", "mkv"), Some("Video"));
        assert_eq!(by_content(b"II*\0rest", "tif"), Some("Images"));
        assert_eq!(by_content(b"MM\0*rest", "tif"), Some("Images"));
        // Too short to say, and plain text: the name decides.
        assert_eq!(by_content(b"RIFF", "wav"), None);
        assert_eq!(by_content(b"\0\0\0\x18ftyp", "mp4"), None);
        assert_eq!(by_content(b"hello", "txt"), None);
    }

    fn tree(name: &str) -> (PathBuf, PathBuf) {
        let base = std::env::temp_dir().join(format!("motus-files-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let (root, dir) = (base.join("folder"), base.join("motus"));
        std::fs::create_dir_all(root.join("sub")).unwrap();
        std::fs::create_dir_all(root.join("Documents")).unwrap();
        std::fs::write(root.join("a.txt"), "the same text").unwrap();
        std::fs::write(root.join("sub").join("a.txt"), "the same text").unwrap();
        std::fs::write(root.join("b.PNG"), b"\x89PNG\r\n\x1a\n picture").unwrap();
        let mut program = b"MZ".to_vec();
        program.resize(80, 0);
        std::fs::write(root.join("notes.txt"), program).unwrap();
        std::fs::write(root.join("Documents").join("kept.txt"), "already there").unwrap();
        std::fs::write(root.join("thing.zzz"), "unknown").unwrap();
        (root, dir)
    }

    fn all(root: &Path) -> Vec<String> {
        walk(root).unwrap().into_iter().map(|f| f.rel).collect()
    }

    #[test]
    fn the_inventory_counts_puts_content_before_extension_and_names_the_files_that_are_the_same() {
        let (root, _) = tree("inventory");
        let report = inventory(&root.to_string_lossy());
        assert_eq!(
            (&report["code"], &report["files"]),
            (&json!("ok"), &json!(6)),
            "{report}"
        );
        assert_eq!(report["categories"]["Documents"]["files"], 3);
        assert_eq!(report["categories"]["Images"]["files"], 1);
        assert_eq!(
            report["categories"]["Programs"]["files"], 1,
            "a .txt that is a program"
        );
        assert_eq!(report["categories"]["Other"]["files"], 1);
        assert_eq!(
            report["content_says_otherwise"][0],
            json!({ "file": "notes.txt", "extension_says": "Documents", "content_says": "Programs" })
        );
        assert_eq!(
            (&report["duplicate_groups"], &report["duplicate_bytes"]),
            (&json!(1), &json!(13))
        );
        assert_eq!(
            report["duplicates"][0]["files"],
            json!(["a.txt", "sub/a.txt"])
        );
        assert_eq!(inventory("C:\\")["code"], FOLDER);
        assert_eq!(inventory("C:\\Windows\\System32")["code"], FOLDER);
        assert_eq!(inventory("relative\\folder")["code"], "invalid");
        let _ = std::fs::remove_dir_all(root.parent().unwrap());
    }

    #[test]
    fn a_plan_moves_nothing_and_is_applied_only_as_the_person_approved_it_then_taken_back() {
        let (root, dir) = tree("plan");
        let before = all(&root);
        let planned = plan(&root.to_string_lossy(), &dir, "p1");
        assert_eq!(
            (&planned["code"], &planned["moves"], &planned["stay"]),
            (&json!("ok"), &json!(5), &json!(1)),
            "{planned}"
        );
        assert_eq!(all(&root), before, "a plan is a dry run");
        let moves: Vec<(String, String)> = plans(&dir)[0]["list"]
            .as_array()
            .unwrap()
            .iter()
            .map(|m| {
                (
                    m["from"].as_str().unwrap().to_owned(),
                    m["to"].as_str().unwrap().to_owned(),
                )
            })
            .collect();
        let to = |from: &str| moves.iter().find(|(f, _)| f == from).unwrap().1.clone();
        assert_eq!(to("a.txt"), "Documents/a.txt");
        assert_eq!(
            to("sub/a.txt"),
            "Documents/a (2).txt",
            "the same name: another name, never written over"
        );
        assert_eq!(
            (to("b.PNG"), to("notes.txt"), to("thing.zzz")),
            (
                "Images/b.PNG".into(),
                "Programs/notes.txt".into(),
                "Other/thing.zzz".into()
            )
        );
        assert_eq!(apply(&dir, "p1")["code"], NOT_APPROVED);
        assert_eq!(all(&root), before);
        assert_eq!(approve(&dir, "p1").unwrap(), 5);
        // The file changes after the approval: it is not the plan that was approved.
        let file = plan_file(&dir, "p1");
        let kept = std::fs::read_to_string(&file).unwrap();
        std::fs::write(
            &file,
            kept.replace("Other/thing.zzz", "Documents/thing.zzz"),
        )
        .unwrap();
        assert_eq!(apply(&dir, "p1")["code"], PLAN_CHANGED);
        std::fs::write(&file, &kept).unwrap();
        // One file changes after the plan: it stays, the rest moves.
        std::fs::write(root.join("thing.zzz"), "edited since").unwrap();
        let applied = apply(&dir, "p1");
        assert_eq!(
            (&applied["code"], &applied["moved"], &applied["deleted"]),
            (&json!(PARTLY), &json!(4), &json!(0)),
            "{applied}"
        );
        assert_eq!(applied["skipped"][0]["why"], "source_changed");
        assert_eq!(
            all(&root),
            [
                "Documents/a (2).txt",
                "Documents/a.txt",
                "Documents/kept.txt",
                "Images/b.PNG",
                "Programs/notes.txt",
                "thing.zzz"
            ]
        );
        assert_eq!(
            std::fs::read_to_string(root.join("Documents").join("a (2).txt")).unwrap(),
            "the same text",
            "a duplicate is kept"
        );
        let again = apply(&dir, "p1");
        assert_eq!(
            (&again["moved"], &again["already_moved"]),
            (&json!(0), &json!(4)),
            "a second run moves nothing twice"
        );
        let back = rollback(&dir, "p1");
        assert_eq!(
            (&back["code"], &back["undone"]),
            (&json!("ok"), &json!(4)),
            "{back}"
        );
        assert_eq!(all(&root), before);
        assert!(
            root.join("Documents").is_dir() && !root.join("Images").exists(),
            "a folder the moves made goes; one that held a file stays"
        );
        assert_eq!(rollback(&dir, "p1")["undone"], 0);
        assert_eq!(apply(&dir, "nope")["code"], PLAN_UNKNOWN);
        assert_eq!(apply(&dir, "..\\p1")["code"], PLAN_UNKNOWN);
        let _ = std::fs::remove_dir_all(root.parent().unwrap());
    }

    #[test]
    fn a_run_that_stopped_before_it_wrote_the_end_goes_on_and_a_plan_that_leaves_the_folder_is_not_one()
     {
        let (root, dir) = tree("resume");
        plan(&root.to_string_lossy(), &dir, "p2");
        approve(&dir, "p2").unwrap();
        // Move 0 was begun and made, and the process ended before it wrote "done".
        let first = plans(&dir)[0]["list"][0].clone();
        let (from, to) = (
            root.join(first["from"].as_str().unwrap()),
            root.join(first["to"].as_str().unwrap()),
        );
        std::fs::create_dir_all(to.parent().unwrap()).unwrap();
        std::fs::rename(&from, &to).unwrap();
        Journal::open(&dir, "p2").note(0, "begun").unwrap();
        let applied = apply(&dir, "p2");
        assert_eq!(
            (&applied["code"], &applied["moved"]),
            (&json!("ok"), &json!(5)),
            "{applied}"
        );
        assert_eq!(plans(&dir)[0]["made"], 5);
        std::fs::write(plan_file(&dir, "p3"), json!({ "folder": root, "moves": [{ "from": "a.txt", "to": "../out.txt", "sha256": "x" }] }).to_string()).unwrap();
        assert_eq!(approve(&dir, "p3").unwrap_err().0, PLAN_CHANGED);
        let _ = std::fs::remove_dir_all(root.parent().unwrap());
    }
}
