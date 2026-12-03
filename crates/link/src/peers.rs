//! The peer files: `<dir>\peers\<name>.toml`, one per paired machine. The CLI, the tray and
//! pairing all write them, so every write is under one lock and goes through a temporary file
//! renamed over the old one; every check re-reads the file.
//!
//! Fail closed (design "Trust", the original's rule, kept): a file that does not parse, names an
//! unknown grant, is named other than its content says, or holds a pin that is not a pin, gives
//! its peer no grants, and says why. A broken file is never repaired by overwriting it.
//!
//! Deviation: the original keyed a peer by the authority that signed it; here a peer is its pin.

use std::fmt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use serde::{Deserialize, Serialize};

use crate::files::{Lock, write_atomic};
use crate::grants::{self, ALL, Grant};

/// The folder of the peer files, under the link folder the caller passes.
pub const PEERS_DIR: &str = "peers";
/// Held by every writer.
pub const LOCK_FILE: &str = ".lock";

/// What an unknown or unreadable peer, or a pin that does not match, is refused with.
pub const UNTRUSTED: &str = "untrusted";
/// The code of a peer the person stopped (it is the node's decision which calls it blocks).
pub use crate::grants::PEER_SUSPENDED;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Peer {
    pub name: String,
    /// Lower-case hex SHA-256 of the peer's certificate (64 characters).
    pub pin: String,
    /// The name to dial after pairing.
    pub host: String,
    /// The last address that worked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_address: Option<String>,
    #[serde(default)]
    pub grants: Vec<Grant>,
    /// The person stopped this peer from the tray.
    #[serde(default)]
    pub suspended: bool,
}

/// Names that Windows reserves for devices, whatever the extension.
const DEVICE_NAMES: [&str; 22] = [
    "con", "prn", "aux", "nul", "com1", "com2", "com3", "com4", "com5", "com6", "com7", "com8",
    "com9", "lpt1", "lpt2", "lpt3", "lpt4", "lpt5", "lpt6", "lpt7", "lpt8", "lpt9",
];

/// Whether `name` may name a peer: `[a-z0-9-]{1,32}` and not a Windows device name. The alphabet
/// has no separator, dot, colon or upper-case letter, so a name cannot walk out of the folder,
/// name a stream (`x:y`), or differ from another only in case; `CONIN$` and `CLOCK$` need a `$`.
pub fn valid_name(name: &str) -> bool {
    (1..=32).contains(&name.len())
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        && !DEVICE_NAMES.contains(&name)
}

fn valid_pin(pin: &str) -> bool {
    pin.len() == 64
        && pin
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// What reading a peer file gave.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Entry {
    Readable(Peer),
    /// The file (or the name) could not be trusted; `reason` says why, for `peer list`.
    Unreadable {
        name: String,
        reason: String,
    },
}

impl Entry {
    pub fn name(&self) -> &str {
        match self {
            Entry::Readable(p) => &p.name,
            Entry::Unreadable { name, .. } => name,
        }
    }
}

/// Why a call is refused here: nothing ran.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    /// Unknown or unreadable peer, or a pin that is not the stored one.
    Untrusted,
    GrantMissing(Grant),
}

impl Refusal {
    /// The code of the design's table: `untrusted` or `grant_missing:<grant>`.
    pub fn code(&self) -> String {
        match self {
            Refusal::Untrusted => UNTRUSTED.to_string(),
            Refusal::GrantMissing(g) => grants::missing(*g),
        }
    }
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.code())
    }
}

impl std::error::Error for Refusal {}

/// The peer files under one folder. Cheap to make; every call goes to the disk.
#[derive(Debug, Clone)]
pub struct Store {
    dir: PathBuf,
}

impl Store {
    /// `link_dir` is the caller's `<data>\link`; the files are in its `peers` folder.
    pub fn new(link_dir: &Path) -> Store {
        Store {
            dir: link_dir.join(PEERS_DIR),
        }
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    fn path(&self, name: &str) -> PathBuf {
        self.dir.join(format!("{name}.toml"))
    }

    /// Whether something is stored under this name, readable or not (a link counts: it is there).
    /// Pairing uses it to tell "no such peer" from "a peer file that cannot be trusted".
    pub fn exists(&self, name: &str) -> bool {
        valid_name(name) && std::fs::symlink_metadata(self.path(name)).is_ok()
    }

    /// Reads one peer. An invalid name is unreadable without any file being touched.
    pub fn read(&self, name: &str) -> Entry {
        if !valid_name(name) {
            return Entry::Unreadable {
                name: name.to_string(),
                reason: "not a valid peer name ([a-z0-9-], 1 to 32 characters, no device name)"
                    .into(),
            };
        }
        let unreadable = |reason: String| Entry::Unreadable {
            name: name.to_string(),
            reason,
        };
        // A link (symlink or junction) is never followed, for the folder or for the file: what a
        // link points at is not what the person paired.
        if let Some(why) = self.folder_problem() {
            return unreadable(why);
        }
        let path = self.path(name);
        if std::fs::symlink_metadata(&path).is_ok_and(|m| m.file_type().is_symlink()) {
            return unreadable(format!(
                "{} is a link; links are not followed",
                path.display()
            ));
        }
        let text = match read_with_retry(&path) {
            Ok(text) => text,
            Err(e) => return unreadable(format!("cannot read {}: {e}", path.display())),
        };
        let peer: Peer = match toml::from_str(&text) {
            Ok(peer) => peer,
            Err(e) => {
                return unreadable(format!("{}: {}", path.display(), one_line(&e.to_string())));
            }
        };
        if let Err(why) = check_peer(&peer) {
            return unreadable(format!("{}: {why}", path.display()));
        }
        // Written files never repeat a grant (`normalized`); a repeat means someone edited it.
        let mut seen = Vec::new();
        if peer.grants.iter().any(|g| {
            let repeated = seen.contains(g);
            seen.push(*g);
            repeated
        }) {
            return unreadable(format!("{}: a grant is listed twice", path.display()));
        }
        if peer.name != name {
            return unreadable(format!(
                "{}: it says it is '{}', not '{name}'",
                path.display(),
                peer.name
            ));
        }
        Entry::Readable(peer)
    }

    /// The grants of a peer: none for an unknown or unreadable one.
    pub fn grants_of(&self, name: &str) -> Vec<Grant> {
        match self.read(name) {
            Entry::Readable(p) => p.grants,
            Entry::Unreadable { .. } => Vec::new(),
        }
    }

    /// Every `.toml` file of the folder, sorted by name, with the reason when one cannot be
    /// trusted. A file whose stem is not a valid name is listed as unreadable and never opened.
    pub fn list(&self) -> Vec<Entry> {
        // A folder that is a link is reported, not listed.
        if let Some(reason) = self.folder_problem() {
            return vec![Entry::Unreadable {
                name: "(peers folder)".into(),
                reason,
            }];
        }
        let Ok(rd) = std::fs::read_dir(&self.dir) else {
            return Vec::new();
        };
        let mut entries: Vec<Entry> = rd
            .flatten()
            .filter_map(|e| {
                let path = e.path();
                if path.extension().is_none_or(|x| x != "toml") {
                    return None;
                }
                let stem = path.file_stem()?.to_string_lossy().into_owned();
                Some(self.read(&stem))
            })
            .collect();
        entries.sort_by(|a, b| a.name().cmp(b.name()));
        entries
    }

    /// The check of one call: the peer must be stored, readable, and present the stored pin
    /// (`Untrusted` otherwise), and hold a grant that covers `needed` (`GrantMissing`). The file
    /// is read now. `suspended` is carried in the returned peer; which calls it blocks is the
    /// caller's decision.
    pub fn check(&self, name: &str, presented_pin: &str, needed: Grant) -> Result<Peer, Refusal> {
        let Entry::Readable(peer) = self.read(name) else {
            return Err(Refusal::Untrusted);
        };
        if !constant_time_eq(peer.pin.as_bytes(), presented_pin.as_bytes()) {
            return Err(Refusal::Untrusted);
        }
        if !grants::covers(&peer.grants, needed) {
            return Err(Refusal::GrantMissing(needed));
        }
        Ok(peer)
    }

    /// Why the peers folder cannot be trusted, if it cannot: it is a link (symlink or junction)
    /// or not a folder. A folder that does not exist yet is fine.
    fn folder_problem(&self) -> Option<String> {
        match std::fs::symlink_metadata(&self.dir) {
            Ok(m) if m.file_type().is_symlink() => Some(format!(
                "the peers folder {} is a link; links are not followed",
                self.dir.display()
            )),
            Ok(m) if !m.is_dir() => Some(format!("{} is not a folder", self.dir.display())),
            _ => None,
        }
    }

    fn lock(&self) -> Result<Lock> {
        if let Some(why) = self.folder_problem() {
            bail!("{why}");
        }
        std::fs::create_dir_all(&self.dir)
            .with_context(|| format!("creating {}", self.dir.display()))?;
        Lock::acquire(&self.dir.join(LOCK_FILE))
    }

    /// Creates or replaces a peer file.
    pub fn put(&self, peer: &Peer) -> Result<()> {
        let peer = normalized(peer)?;
        let _lock = self.lock()?;
        self.write(&peer)
    }

    /// Creates or replaces a peer file only if `allow` accepts what is stored under that name now
    /// (`None` when nothing is). The look and the write happen under one lock, so no other writer
    /// can change the file between them. A refusal is returned as it is and nothing is written.
    pub fn put_if<E>(
        &self,
        peer: &Peer,
        allow: impl FnOnce(Option<&Entry>) -> std::result::Result<(), E>,
    ) -> Result<std::result::Result<(), E>> {
        let peer = normalized(peer)?;
        let _lock = self.lock()?;
        let existing = self.exists(&peer.name).then(|| self.read(&peer.name));
        if let Err(refusal) = allow(existing.as_ref()) {
            return Ok(Err(refusal));
        }
        self.write(&peer)?;
        Ok(Ok(()))
    }

    /// Reads a peer, lets `change` edit it and writes it back, all under the lock, so changes made
    /// at the same time by several writers all land. An unreadable file is an error and is left
    /// as it is; so is a change that makes the peer invalid or renames it.
    pub fn update(&self, name: &str, change: impl FnOnce(&mut Peer)) -> Result<Peer> {
        if !valid_name(name) {
            bail!("'{name}' is not a valid peer name");
        }
        let _lock = self.lock()?;
        let mut peer = match self.read(name) {
            Entry::Readable(peer) => peer,
            Entry::Unreadable { reason, .. } => {
                bail!("not changing the peer file, it cannot be read: {reason}")
            }
        };
        change(&mut peer);
        if peer.name != name {
            bail!("a peer cannot be renamed ('{name}' to '{}')", peer.name);
        }
        let peer = normalized(&peer)?;
        self.write(&peer)?;
        Ok(peer)
    }

    /// Deletes a peer file. A peer that is not there is an error; a file that cannot be read is
    /// deleted all the same, which is what removing a broken peer means.
    pub fn remove(&self, name: &str) -> Result<()> {
        if !valid_name(name) {
            bail!("'{name}' is not a valid peer name");
        }
        let _lock = self.lock()?;
        let path = self.path(name);
        std::fs::remove_file(&path).with_context(|| format!("removing {}", path.display()))
    }

    fn write(&self, peer: &Peer) -> Result<()> {
        let text = toml::to_string(peer).map_err(|e| anyhow!("writing the peer: {e}"))?;
        let path = self.path(&peer.name);
        if std::fs::symlink_metadata(&path).is_ok_and(|m| m.file_type().is_symlink()) {
            bail!(
                "{} is a link; nothing is written through it",
                path.display()
            );
        }
        write_atomic(&path, text.as_bytes())
    }
}

/// The peer as it is stored: valid, and its grants once each in the order of [`ALL`].
fn normalized(peer: &Peer) -> Result<Peer> {
    if !valid_name(&peer.name) {
        bail!("'{}' is not a valid peer name", peer.name);
    }
    check_peer(peer).map_err(|why| anyhow!("{why}"))?;
    let mut peer = peer.clone();
    peer.grants = ALL
        .into_iter()
        .filter(|g| peer.grants.contains(g))
        .collect();
    Ok(peer)
}

fn check_peer(peer: &Peer) -> Result<(), String> {
    if !valid_name(&peer.name) {
        return Err(format!("'{}' is not a valid peer name", peer.name));
    }
    if !valid_pin(&peer.pin) {
        return Err("the pin is not 64 lower-case hex digits".into());
    }
    if !valid_host(&peer.host) {
        return Err(
            "the host is not a host name or address (1 to 253 of letters, digits, - . : [ ] %)"
                .into(),
        );
    }
    if let Some(address) = &peer.last_address
        && !valid_address(address)
    {
        return Err("last_address is not an IP address, with or without a port".into());
    }
    Ok(())
}

/// What a host name or an IP literal can hold: 1 to 253 ASCII letters, digits and `-`, `.`, `:`,
/// `[`, `]`, `%`. No whitespace, control character, `/`, `\` or `@`, so a stored host can never
/// be read as a path, a URL with credentials or two words.
pub fn valid_host(host: &str) -> bool {
    (1..=253).contains(&host.len())
        && host.bytes().all(|b| {
            b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b':' | b'[' | b']' | b'%')
        })
}

/// An address that parses as an IP address or as one with a port (`192.168.1.2`, `[::1]:47331`).
pub fn valid_address(address: &str) -> bool {
    address.parse::<std::net::SocketAddr>().is_ok() || address.parse::<std::net::IpAddr>().is_ok()
}

fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Reads a file as text. A read that meets a writer's rename can fail for an instant with
/// "access denied"; it is tried again a few times before it counts as a failure.
fn read_with_retry(path: &Path) -> std::io::Result<String> {
    let mut last = None;
    for attempt in 0..5 {
        let read = crate::files::read_capped(path).and_then(|bytes| {
            String::from_utf8(bytes)
                .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))
        });
        match read {
            Ok(text) => return Ok(text),
            Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied && attempt < 4 => {
                last = Some(e);
                std::thread::sleep(Duration::from_millis(5));
            }
            Err(e) => return Err(e),
        }
    }
    Err(last.unwrap_or_else(|| std::io::Error::other("unreadable")))
}

/// Equal bytes, in a time that does not depend on where they first differ (the length is not
/// secret: a pin is 64 characters).
fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;
    use std::sync::{
        Arc, Barrier,
        atomic::{AtomicBool, Ordering},
    };

    fn pin_of(c: char) -> String {
        c.to_string().repeat(64)
    }

    fn peer(name: &str, grants: &[Grant]) -> Peer {
        Peer {
            name: name.into(),
            pin: pin_of('a'),
            host: format!("{name}.local"),
            last_address: None,
            grants: grants.to_vec(),
            suspended: false,
        }
    }

    fn store() -> (tempfile::TempDir, Store) {
        let tmp = tempfile::tempdir().unwrap();
        let store = Store::new(&tmp.path().join("link"));
        (tmp, store)
    }

    fn write_raw(store: &Store, file: &str, text: &str) {
        std::fs::create_dir_all(store.dir()).unwrap();
        #[cfg(windows)]
        let path = {
            // `canonicalize` may already return an extended-length path on Windows.
            // Avoid doubling its prefix, which makes the path unresolvable.
            let canonical = store.dir().canonicalize().unwrap();
            let canonical = canonical.to_string_lossy();
            let canonical = canonical.strip_prefix(r"\\?\").unwrap_or(&canonical);
            PathBuf::from(format!(r"\\?\{canonical}")).join(file)
        };
        #[cfg(not(windows))]
        let path = store.dir().join(file);
        std::fs::write(path, text).unwrap();
    }

    #[test]
    fn a_peer_round_trips_through_its_file() {
        let (_tmp, store) = store();
        let mut p = peer("desk", &[Grant::Desktop, Grant::Message]);
        p.last_address = Some("192.168.1.20".into());
        p.suspended = true;
        store.put(&p).unwrap();
        let mut expected = p.clone();
        expected.grants = vec![Grant::Message, Grant::Desktop];
        assert_eq!(store.read("desk"), Entry::Readable(expected.clone()));
        assert_eq!(
            store.grants_of("desk"),
            vec![Grant::Message, Grant::Desktop]
        );
        assert!(store.dir().join("desk.toml").is_file());
        // Replaced, not duplicated.
        p.grants = vec![Grant::Full];
        store.put(&p).unwrap();
        assert_eq!(store.grants_of("desk"), vec![Grant::Full]);
        store.remove("desk").unwrap();
        assert!(matches!(store.read("desk"), Entry::Unreadable { .. }));
        assert!(store.remove("desk").is_err());
        assert!(store.list().is_empty());
    }

    #[test]
    fn names_are_lower_case_letters_digits_and_hyphens_and_never_a_device() {
        for ok in [
            "a",
            "desk",
            "my-laptop",
            "0",
            "a-1",
            &"x".repeat(32),
            "con1x",
            "com",
            "lpt",
        ] {
            assert!(valid_name(ok), "{ok}");
        }
        for bad in [
            "",
            &"x".repeat(33),
            "Desk",
            "DESK",
            "a.b",
            "a b",
            "a/b",
            "a\\b",
            "..",
            ".",
            "a:b",
            "C:x",
            "a_b",
            "é",
            "a\0",
            "a\n",
            "con",
            "prn",
            "aux",
            "nul",
            "com1",
            "com9",
            "lpt1",
            "lpt9",
            "conin$",
            "clock$",
            "a.toml",
            "a,b",
        ] {
            assert!(!valid_name(bad), "{bad:?}");
        }
        // No separator, dot or upper-case letter can be in a valid name, by the alphabet.
        for c in (0u8..=255).map(char::from) {
            let name = format!("a{c}");
            if valid_name(&name) {
                assert!(
                    c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-',
                    "{c:?}"
                );
            }
        }
        for dev in DEVICE_NAMES {
            assert!(!valid_name(dev), "{dev}");
        }
    }

    #[test]
    fn a_name_that_walks_out_of_the_folder_is_refused_before_any_file_is_touched() {
        let (tmp, store) = store();
        // A file outside the peers folder that such a name would reach.
        let outside = tmp.path().join("link").join("secret.toml");
        std::fs::create_dir_all(store.dir()).unwrap();
        std::fs::write(
            &outside,
            format!(
                "name = \"secret\"\npin = \"{}\"\nhost = \"h\"\ngrants = [\"full\"]\n",
                pin_of('b')
            ),
        )
        .unwrap();
        let absolute = outside.with_extension("").to_string_lossy().into_owned();
        for name in [
            "..\\secret",
            "../secret",
            "a/b",
            "a\\b",
            "C:x",
            "..",
            &absolute,
            "secret.toml",
        ] {
            assert!(
                matches!(store.read(name), Entry::Unreadable { .. }),
                "{name}"
            );
            assert!(store.grants_of(name).is_empty(), "{name}");
            assert!(store.check(name, &pin_of('b'), Grant::Message).is_err());
            assert!(store.update(name, |_| {}).is_err());
            assert!(store.remove(name).is_err());
            let mut p = peer("x", &[Grant::Full]);
            p.name = name.to_string();
            assert!(store.put(&p).is_err(), "{name}");
        }
        assert!(outside.is_file(), "something outside was removed");
        assert!(
            std::fs::read_dir(store.dir()).unwrap().next().is_none(),
            "files appeared"
        );
    }

    #[test]
    fn every_fail_closed_case_gives_no_grants_and_a_reason() {
        let (_tmp, store) = store();
        let good = |extra: &str| {
            format!(
                "name = \"NAME\"\npin = \"{}\"\nhost = \"h\"\ngrants = [\"full\"]\n{extra}",
                pin_of('c')
            )
        };
        let cases: Vec<(&str, String)> = vec![
            ("syntax", "this is = = not toml [".into()),
            (
                "grant",
                good("")
                    .replace("\"full\"", "\"admin\"")
                    .replace("NAME", "grant"),
            ),
            ("extra", good("surprise = 1\n").replace("NAME", "extra")),
            ("mismatch", good("").replace("NAME", "someone-else")),
            ("badname", good("").replace("NAME", "Bad_Name")),
            (
                "short",
                good("")
                    .replace(&pin_of('c'), "abc")
                    .replace("NAME", "short"),
            ),
            (
                "upper",
                good("")
                    .replace(&pin_of('c'), &pin_of('C'))
                    .replace("NAME", "upper"),
            ),
            (
                "nothex",
                good("")
                    .replace(&pin_of('c'), &pin_of('g'))
                    .replace("NAME", "nothex"),
            ),
            ("empty", String::new()),
        ];
        for (name, text) in &cases {
            write_raw(&store, &format!("{name}.toml"), text);
        }
        // A file whose stem is not a valid name is listed, never opened by a caller's name.
        write_raw(
            &store,
            "Not_Valid.toml",
            &good("").replace("NAME", "not-valid"),
        );
        write_raw(&store, "con.toml", &good("").replace("NAME", "con"));
        write_raw(&store, "ignored.txt", "not a peer file");
        let list = store.list();
        for (name, _) in &cases {
            assert!(store.grants_of(name).is_empty(), "{name} has grants");
            let Entry::Unreadable { reason, .. } = store.read(name) else {
                panic!("{name} is readable");
            };
            assert!(
                !reason.is_empty() && reason.contains(name),
                "{name}: {reason}"
            );
            assert!(
                store.check(name, &pin_of('c'), Grant::Message).is_err(),
                "{name}"
            );
            assert!(
                store.update(name, |p| p.suspended = true).is_err(),
                "{name}"
            );
        }
        let names: Vec<&str> = list.iter().map(Entry::name).collect();
        let mut sorted = names.clone();
        sorted.sort();
        assert_eq!(names, sorted, "not sorted");
        assert!(names.contains(&"Not_Valid") && names.contains(&"con"));
        assert!(!names.contains(&"ignored"));
        assert_eq!(list.len(), cases.len() + 2);
        assert!(list.iter().all(|e| matches!(e, Entry::Unreadable { .. })));
        // None of those files was changed by the attempts to update them.
        assert_eq!(
            std::fs::read_to_string(store.dir().join("syntax.toml")).unwrap(),
            "this is = = not toml ["
        );
    }

    #[test]
    fn a_host_and_an_address_are_checked_on_write_and_on_read() {
        for good in [
            "desk",
            "desk.local",
            "192.168.1.20",
            "fe80::1%12",
            "[fe80::1]",
            "a-b.c-d.example.com",
            &"a".repeat(253),
        ] {
            assert!(valid_host(good), "{good}");
        }
        for bad in [
            "",
            &"a".repeat(254),
            "two words",
            "tab\there",
            "line\nbreak",
            "nul\0",
            "a/b",
            "a\\b",
            "user@host",
            "http://host",
            "host;rm",
            "é.local",
            "host#1",
            "host?x",
        ] {
            assert!(!valid_host(bad), "{bad:?}");
        }
        for good in [
            "192.168.1.2",
            "192.168.1.2:47331",
            "[::1]:47331",
            "::1",
            "10.0.0.1",
        ] {
            assert!(valid_address(good), "{good}");
        }
        for bad in [
            "",
            "desk",
            "1.2.3.4:",
            "1.2.3.4:99999",
            "1.2.3.4 ",
            "evil/..",
            "1.2.3",
            "::1:::",
        ] {
            assert!(!valid_address(bad), "{bad:?}");
        }

        let (_tmp, store) = store();
        let mut p = peer("desk", &[Grant::Message]);
        for bad_host in ["", "a b", "a/b", "x@y", &"h".repeat(254)] {
            p.host = bad_host.into();
            assert!(store.put(&p).is_err(), "{bad_host:?}");
        }
        p.host = "desk.local".into();
        p.last_address = Some("not an address".into());
        assert!(store.put(&p).is_err());
        assert!(store.list().is_empty(), "something was written");
        p.last_address = Some("10.0.0.7:47331".into());
        store.put(&p).unwrap();
        assert!(
            store
                .update("desk", |p| p.host = "bad host".into())
                .is_err()
        );
        assert!(
            store
                .update("desk", |p| p.last_address = Some("x".into()))
                .is_err()
        );
        assert_eq!(store.read("desk"), Entry::Readable(p));

        // On read: a file someone edited gives no grants.
        let text = |host: &str, address: &str| {
            format!(
                "name = \"edited\"\npin = \"{}\"\nhost = {host:?}\nlast_address = {address:?}\ngrants = [\"full\"]\n",
                pin_of('d')
            )
        };
        for (host, address) in [
            ("", "1.2.3.4"),
            ("a b", "1.2.3.4"),
            ("h", "not-an-ip"),
            ("h", ""),
        ] {
            write_raw(&store, "edited.toml", &text(host, address));
            assert!(
                matches!(store.read("edited"), Entry::Unreadable { .. }),
                "{host:?} {address:?}"
            );
            assert!(store.grants_of("edited").is_empty());
        }
        write_raw(&store, "edited.toml", &text("h", "1.2.3.4"));
        assert!(matches!(store.read("edited"), Entry::Readable(_)));
    }

    #[test]
    fn a_grant_listed_twice_is_normalised_on_write_and_refused_on_read() {
        let (_tmp, store) = store();
        store
            .put(&peer(
                "desk",
                &[
                    Grant::Desktop,
                    Grant::Message,
                    Grant::Desktop,
                    Grant::Message,
                ],
            ))
            .unwrap();
        assert_eq!(
            store.grants_of("desk"),
            vec![Grant::Message, Grant::Desktop]
        );
        let file = std::fs::read_to_string(store.dir().join("desk.toml")).unwrap();
        assert_eq!(file.matches("\"desktop\"").count(), 1, "{file}");
        store
            .update("desk", |p| p.grants.extend([Grant::Screen, Grant::Screen]))
            .unwrap();
        assert_eq!(
            store.grants_of("desk"),
            vec![Grant::Message, Grant::Screen, Grant::Desktop]
        );
        // A file edited by hand to repeat a grant is not trusted.
        write_raw(
            &store,
            "twice.toml",
            &format!(
                "name = \"twice\"\npin = \"{}\"\nhost = \"h\"\ngrants = [\"message\", \"message\"]\n",
                pin_of('e')
            ),
        );
        let Entry::Unreadable { reason, .. } = store.read("twice") else {
            panic!("a repeated grant was accepted");
        };
        assert!(reason.contains("twice"), "{reason}");
        assert!(store.grants_of("twice").is_empty());
    }

    /// A junction `link` to `target` (no privilege needed). `None`, with the reason printed, when
    /// it cannot be made.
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
    fn a_peers_folder_that_is_a_junction_is_not_followed() {
        let tmp = tempfile::tempdir().unwrap();
        let link_dir = tmp.path().join("link");
        // A real folder elsewhere holding a peer that would hold the `full` grant.
        let elsewhere = Store::new(&tmp.path().join("elsewhere"));
        elsewhere.put(&peer("desk", &[Grant::Full])).unwrap();
        std::fs::create_dir_all(&link_dir).unwrap();
        if junction(&link_dir.join(PEERS_DIR), elsewhere.dir()).is_none() {
            return;
        }
        let store = Store::new(&link_dir);
        let Entry::Unreadable { reason, .. } = store.read("desk") else {
            panic!("a peer was read through a junction");
        };
        // The folder's own name has `link` in it, so the words of the reason are what is read.
        assert!(reason.contains("links are not followed"), "{reason}");
        assert!(store.grants_of("desk").is_empty());
        assert!(store.check("desk", &pin_of('a'), Grant::Message).is_err());
        let list = store.list();
        assert!(
            matches!(list.as_slice(), [Entry::Unreadable { reason, .. }] if reason.contains("links are not followed"))
        );
        assert!(store.put(&peer("new", &[Grant::Message])).is_err());
        assert!(store.update("desk", |p| p.suspended = true).is_err());
        assert!(store.remove("desk").is_err());
        // Nothing was written through it.
        assert!(!elsewhere.dir().join("new.toml").exists());
        assert_eq!(
            elsewhere.read("desk"),
            Entry::Readable(peer("desk", &[Grant::Full]))
        );
    }

    /// The file-link branch without a privilege: a junction standing where a peer file should be
    /// (the check is on the link, whatever it points at).
    #[test]
    fn a_junction_in_place_of_a_peer_file_is_not_followed_and_not_written_through() {
        let (tmp, store) = store();
        std::fs::create_dir_all(store.dir()).unwrap();
        let target = tmp.path().join("a-folder");
        std::fs::create_dir_all(&target).unwrap();
        let link = store.dir().join("desk.toml");
        if junction(&link, &target).is_none() {
            return;
        }
        let Entry::Unreadable { reason, .. } = store.read("desk") else {
            panic!("a link was read");
        };
        assert!(reason.contains("links are not followed"), "{reason}");
        assert!(store.grants_of("desk").is_empty());
        assert!(matches!(
            store.list().as_slice(),
            [Entry::Unreadable { .. }]
        ));
        assert!(store.update("desk", |p| p.suspended = true).is_err());
        let err = store.put(&peer("desk", &[Grant::Message])).unwrap_err();
        assert!(
            err.to_string().contains("nothing is written through it"),
            "{err}"
        );
        assert!(
            std::fs::read_dir(&target).unwrap().next().is_none(),
            "something was written through it"
        );
        assert!(
            std::fs::symlink_metadata(&link)
                .unwrap()
                .file_type()
                .is_symlink()
        );
    }

    #[test]
    fn a_peer_file_that_is_a_link_is_not_followed_and_not_written_through() {
        let (tmp, store) = store();
        std::fs::create_dir_all(store.dir()).unwrap();
        let outside = tmp.path().join("outside.toml");
        let target_text = format!(
            "name = \"desk\"\npin = \"{}\"\nhost = \"h\"\ngrants = [\"full\"]\n",
            pin_of('a')
        );
        std::fs::write(&outside, &target_text).unwrap();
        let link = store.dir().join("desk.toml");
        // A file symlink needs a privilege on Windows; a junction to a folder cannot stand for a
        // file. Whichever can be made is tested; when neither can, the test says so.
        if std::os::windows::fs::symlink_file(&outside, &link).is_err() {
            eprintln!("skipped: a file symlink cannot be made without the privilege");
            return;
        }
        let Entry::Unreadable { reason, .. } = store.read("desk") else {
            panic!("a peer was read through a link");
        };
        assert!(reason.contains("links are not followed"), "{reason}");
        assert!(store.grants_of("desk").is_empty());
        assert!(store.check("desk", &pin_of('a'), Grant::Message).is_err());
        assert!(matches!(
            store.list().as_slice(),
            [Entry::Unreadable { .. }]
        ));
        assert!(store.update("desk", |p| p.suspended = true).is_err());
        assert!(store.put(&peer("desk", &[Grant::Message])).is_err());
        assert_eq!(std::fs::read_to_string(&outside).unwrap(), target_text);
        assert!(
            std::fs::symlink_metadata(&link)
                .unwrap()
                .file_type()
                .is_symlink()
        );
    }

    #[test]
    fn check_needs_the_stored_pin_and_a_covering_grant_and_reads_the_file_each_time() {
        let (_tmp, store) = store();
        store.put(&peer("desk", &[Grant::Screen])).unwrap();
        let ok = store.check("desk", &pin_of('a'), Grant::Screen).unwrap();
        assert_eq!(ok.name, "desk");
        let refused = |r: Result<Peer, Refusal>| r.unwrap_err().code();
        assert_eq!(
            refused(store.check("desk", &pin_of('b'), Grant::Screen)),
            "untrusted"
        );
        assert_eq!(refused(store.check("desk", "", Grant::Screen)), "untrusted");
        assert_eq!(
            refused(store.check("desk", &pin_of('a'), Grant::Desktop)),
            "grant_missing:desktop"
        );
        assert_eq!(
            refused(store.check("desk", &pin_of('a'), Grant::Message)),
            "grant_missing:message"
        );
        assert_eq!(
            refused(store.check("nobody", &pin_of('a'), Grant::Message)),
            "untrusted"
        );
        // A change on the disk is seen by the next call.
        store
            .update("desk", |p| p.grants = vec![Grant::Full])
            .unwrap();
        assert!(store.check("desk", &pin_of('a'), Grant::Desktop).is_ok());
        write_raw(&store, "desk.toml", "garbage");
        assert_eq!(
            refused(store.check("desk", &pin_of('a'), Grant::Message)),
            "untrusted"
        );
        // Suspended is carried, not refused here.
        store.put(&peer("desk", &[Grant::Full])).unwrap();
        store.update("desk", |p| p.suspended = true).unwrap();
        let p = store.check("desk", &pin_of('a'), Grant::Desktop).unwrap();
        assert!(p.suspended);
        assert_eq!(PEER_SUSPENDED, "peer_suspended");
        assert_eq!(Refusal::Untrusted.to_string(), "untrusted");
    }

    #[test]
    fn the_pin_comparison_looks_at_every_byte() {
        assert!(constant_time_eq(b"abcd", b"abcd"));
        assert!(!constant_time_eq(b"abcd", b"abce"));
        assert!(!constant_time_eq(b"abcd", b"bbcd"));
        assert!(!constant_time_eq(b"abcd", b"abc"));
        assert!(constant_time_eq(b"", b""));
    }

    #[test]
    fn update_on_an_unreadable_file_is_an_error_and_leaves_it_as_it_is() {
        let (_tmp, store) = store();
        write_raw(
            &store,
            "desk.toml",
            "name = \"desk\"\ngrants = [\"admin\"]\n",
        );
        let before = std::fs::read(store.dir().join("desk.toml")).unwrap();
        let err = store
            .update("desk", |p| p.suspended = true)
            .unwrap_err()
            .to_string();
        assert!(err.contains("cannot be read"), "{err}");
        assert_eq!(
            std::fs::read(store.dir().join("desk.toml")).unwrap(),
            before
        );
        // A change that would make the peer invalid, or rename it, writes nothing either.
        store.put(&peer("ok", &[Grant::Message])).unwrap();
        let before = std::fs::read(store.dir().join("ok.toml")).unwrap();
        assert!(store.update("ok", |p| p.pin = "short".into()).is_err());
        assert!(store.update("ok", |p| p.name = "other".into()).is_err());
        assert_eq!(std::fs::read(store.dir().join("ok.toml")).unwrap(), before);
    }

    #[test]
    fn concurrent_writers_do_not_lose_a_write_and_readers_never_see_half_a_file() {
        let (tmp, first) = store();
        // Two store values on the same folder, as the CLI and the tray are.
        let stores = [first.clone(), Store::new(&tmp.path().join("link"))];
        first.put(&peer("desk", &[])).unwrap();
        let rounds = 6;
        let writers = 8;
        let barrier = Arc::new(Barrier::new(writers));
        let done = Arc::new(AtomicBool::new(false));

        let readers: Vec<_> = (0..2)
            .map(|i| {
                let store = stores[i].clone();
                let done = done.clone();
                std::thread::spawn(move || {
                    let mut reads = 0u32;
                    while !done.load(Ordering::Relaxed) {
                        match store.read("desk") {
                            Entry::Readable(_) => reads += 1,
                            Entry::Unreadable { reason, .. } => {
                                panic!("a reader saw an unreadable file: {reason}")
                            }
                        }
                        assert!(
                            matches!(store.list().as_slice(), [Entry::Readable(_)]),
                            "a listing saw a broken file"
                        );
                    }
                    reads
                })
            })
            .collect();

        let handles: Vec<_> = (0..writers)
            .map(|w| {
                let store = stores[w % 2].clone();
                let barrier = barrier.clone();
                std::thread::spawn(move || {
                    barrier.wait();
                    for round in 0..rounds {
                        // Each writer makes a change of its own kind, many times over.
                        store
                            .update("desk", |p| match w % 4 {
                                0 => p.grants.push(ALL[w / 4 % 4]),
                                1 => p.suspended = round % 2 == 0 || p.suspended,
                                2 => p.last_address = Some(format!("10.0.{w}.{round}")),
                                _ => p.host = format!("host-{w}-{round}.local"),
                            })
                            .unwrap();
                    }
                })
            })
            .collect();
        for h in handles {
            h.join().unwrap();
        }
        done.store(true, Ordering::Relaxed);
        let reads: u32 = readers.into_iter().map(|h| h.join().unwrap()).sum();
        assert!(reads > 0, "the readers never ran");

        let Entry::Readable(p) = first.read("desk") else {
            panic!("the file does not parse at the end");
        };
        // Every kind of change is there: the grant writers (w = 0 and 4) added message and screen.
        assert_eq!(p.grants, vec![Grant::Message, Grant::Screen]);
        assert!(p.suspended, "the suspended change was lost");
        assert!(
            p.last_address
                .as_deref()
                .is_some_and(|a| a.ends_with(&format!(".{}", rounds - 1)))
        );
        assert!(
            p.host.ends_with(&format!("-{}.local", rounds - 1)),
            "{}",
            p.host
        );
        // No temporary file is left, and the folder holds the peer and the lock only.
        let names: BTreeSet<String> = std::fs::read_dir(first.dir())
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(
            names,
            BTreeSet::from(["desk.toml".to_string(), LOCK_FILE.to_string()]),
            "{names:?}"
        );
    }

    #[test]
    fn a_writer_that_fails_leaves_no_temporary_file() {
        let (_tmp, store) = store();
        store.put(&peer("desk", &[])).unwrap();
        // A directory where the file should go: the rename fails, the temporary file must not stay.
        std::fs::remove_file(store.dir().join("desk.toml")).unwrap();
        std::fs::create_dir(store.dir().join("desk.toml")).unwrap();
        assert!(store.put(&peer("desk", &[Grant::Full])).is_err());
        let names: Vec<String> = std::fs::read_dir(store.dir())
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        assert!(names.iter().all(|n| !n.ends_with(".tmp")), "{names:?}");
    }

    #[test]
    fn a_peer_file_larger_than_the_limit_gives_no_grants() {
        let (_tmp, store) = store();
        std::fs::create_dir_all(store.dir()).unwrap();
        let mut text = format!(
            "name = \"big\"\npin = \"{}\"\nhost = \"h\"\ngrants = [\"full\"]\n",
            pin_of('c')
        );
        std::fs::write(store.dir().join("big.toml"), &text).unwrap();
        assert_eq!(store.grants_of("big"), vec![Grant::Full]);
        // The same peer, valid TOML still, padded with comments past the limit.
        while text.len() as u64 <= crate::files::MAX_FILE_BYTES {
            text.push_str("# padding padding padding padding padding padding padding\n");
        }
        std::fs::write(store.dir().join("big.toml"), &text).unwrap();
        assert!(store.grants_of("big").is_empty());
        assert!(matches!(store.read("big"), Entry::Unreadable { .. }));
    }

    #[test]
    fn put_if_shows_what_is_stored_and_a_refusal_writes_nothing() {
        let (_tmp, store) = store();
        // Nothing stored: the closure sees None and the peer is written.
        let seen = store
            .put_if(&peer("desk", &[Grant::Message]), |e| {
                if e.is_none() {
                    Ok(())
                } else {
                    Err("something")
                }
            })
            .unwrap();
        assert_eq!(seen, Ok(()));
        let before = std::fs::read(store.dir().join("desk.toml")).unwrap();
        // Stored: the closure sees the stored peer; its refusal comes back and the file stays.
        let mut other = peer("desk", &[Grant::Full]);
        other.pin = pin_of('b');
        let refused = store
            .put_if(&other, |e| match e {
                Some(Entry::Readable(p)) if p.pin == pin_of('a') => Err("another pin"),
                _ => Ok(()),
            })
            .unwrap();
        assert_eq!(refused, Err("another pin"));
        assert_eq!(
            std::fs::read(store.dir().join("desk.toml")).unwrap(),
            before
        );
        assert_eq!(store.grants_of("desk"), vec![Grant::Message]);
    }
}
