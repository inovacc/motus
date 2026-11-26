//! End to end for `motus peer ...`: the program runs in a sandbox (`MOTUS_HOME` is a temp
//! folder), and the peer files are made and read through `link::peers::Store`. Nothing touches
//! the real data folder.

use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};

use link::grants::Grant;
use link::peers::{Entry, Peer, Store};
use tempfile::TempDir;

struct Sandbox {
    home: TempDir,
}

fn sandbox() -> Sandbox {
    Sandbox {
        home: tempfile::tempdir().unwrap(),
    }
}

fn pin(c: char) -> String {
    c.to_string().repeat(64)
}

impl Sandbox {
    fn store(&self) -> Store {
        Store::new(&self.home.path().join("link"))
    }

    fn put(&self, name: &str, grants: &[Grant]) {
        self.store()
            .put(&Peer {
                name: name.into(),
                pin: pin('a'),
                host: format!("{name}.local"),
                last_address: Some("192.168.1.9".into()),
                grants: grants.to_vec(),
                suspended: false,
            })
            .unwrap();
    }

    fn file(&self, name: &str) -> PathBuf {
        self.home
            .path()
            .join("link")
            .join("peers")
            .join(format!("{name}.toml"))
    }

    fn motus(&self, args: &[&str], stdin: &str) -> Output {
        let mut child = Command::new(env!("CARGO_BIN_EXE_motus"))
            .args(args)
            .env("MOTUS_HOME", self.home.path())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(stdin.as_bytes())
            .unwrap();
        child.wait_with_output().unwrap()
    }
}

fn out(o: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    )
}

#[test]
fn list_shows_each_peer_and_says_why_an_unreadable_one_has_no_grants() {
    let sb = sandbox();
    let o = sb.motus(&["peer", "list"], "");
    assert_eq!(o.status.code(), Some(0), "{}", out(&o));
    assert!(out(&o).contains("No peers"));

    sb.put("bob", &[Grant::Message, Grant::Screen]);
    sb.put("carol", &[]);
    sb.store().update("carol", |p| p.suspended = true).unwrap();
    std::fs::write(sb.file("dave"), "name = \"dave\"\ngrants = [\"admin\"]\n").unwrap();
    let o = sb.motus(&["peer", "list"], "");
    assert_eq!(o.status.code(), Some(0), "{}", out(&o));
    let text = out(&o);
    let line = |name: &str| {
        text.lines()
            .find(|l| l.starts_with(name))
            .unwrap_or_else(|| panic!("{name}: {text}"))
    };
    let bob = line("bob");
    assert!(
        bob.contains("aaaaaaaaaaaa...") && !bob.contains(&pin('a')),
        "{bob}"
    );
    assert!(
        bob.contains("bob.local") && bob.contains("192.168.1.9"),
        "{bob}"
    );
    assert!(
        bob.contains("grants: message, screen") && !bob.contains("SUSPENDED"),
        "{bob}"
    );
    assert!(line("carol").contains("grants: nothing") && line("carol").contains("SUSPENDED"));
    let dave = line("dave");
    assert!(
        dave.contains("UNREADABLE, no grants") && dave.contains("dave.toml"),
        "{dave}"
    );
    // Sorted by name.
    let at = |n: &str| text.find(n).unwrap();
    assert!(at("bob") < at("carol") && at("carol") < at("dave"));
}

#[test]
fn grant_shows_each_sentence_and_needs_yes_unless_told_not_to() {
    let sb = sandbox();
    sb.put("bob", &[Grant::Message]);
    // Declined: nothing changes, exit 1.
    let o = sb.motus(&["peer", "grant", "bob", "desktop", "screen"], "no\n");
    assert_eq!(o.status.code(), Some(1), "{}", out(&o));
    let text = out(&o);
    for grant in [Grant::Screen, Grant::Desktop] {
        assert!(text.contains(grant.sentence()), "{grant}: {text}");
    }
    assert!(
        !text.contains(Grant::Full.sentence()),
        "a grant that is not given is described"
    );
    assert_eq!(sb.store().grants_of("bob"), vec![Grant::Message]);
    // "yes" exactly.
    let o = sb.motus(&["peer", "grant", "bob", "desktop"], "yes\n");
    assert_eq!(o.status.code(), Some(0), "{}", out(&o));
    assert_eq!(
        sb.store().grants_of("bob"),
        vec![Grant::Message, Grant::Desktop]
    );
    let o = sb.motus(&["peer", "grant", "bob", "screen"], "YES\n");
    assert_eq!(o.status.code(), Some(1));
    assert_eq!(
        sb.store().grants_of("bob"),
        vec![Grant::Message, Grant::Desktop]
    );
    // --yes asks nothing, and giving what is held again changes nothing.
    let o = sb.motus(&["peer", "grant", "bob", "--yes", "screen", "message"], "");
    assert_eq!(o.status.code(), Some(0), "{}", out(&o));
    assert_eq!(
        sb.store().grants_of("bob"),
        vec![Grant::Message, Grant::Screen, Grant::Desktop]
    );
    assert!(!out(&o).contains("Type yes"));
}

#[test]
fn revoke_removes_only_the_named_grants() {
    let sb = sandbox();
    sb.put("bob", &[Grant::Message, Grant::Screen, Grant::Desktop]);
    let o = sb.motus(&["peer", "revoke", "bob", "screen", "full"], "");
    assert_eq!(o.status.code(), Some(0), "{}", out(&o));
    assert_eq!(
        sb.store().grants_of("bob"),
        vec![Grant::Message, Grant::Desktop]
    );
    assert!(out(&o).contains("message, desktop"));
}

#[test]
fn remove_suspend_resume_and_set_address_edit_the_file() {
    let sb = sandbox();
    sb.put("bob", &[Grant::Full]);
    let o = sb.motus(&["peer", "suspend", "bob"], "");
    assert_eq!(o.status.code(), Some(0), "{}", out(&o));
    let Entry::Readable(p) = sb.store().read("bob") else {
        panic!()
    };
    assert!(p.suspended);
    assert_eq!(p.grants, vec![Grant::Full], "suspending keeps the grants");
    let o = sb.motus(&["peer", "resume", "bob"], "");
    assert_eq!(o.status.code(), Some(0));
    let Entry::Readable(p) = sb.store().read("bob") else {
        panic!()
    };
    assert!(!p.suspended);

    let o = sb.motus(&["peer", "set-address", "bob", "10.1.2.3:47331"], "");
    assert_eq!(o.status.code(), Some(0), "{}", out(&o));
    let Entry::Readable(p) = sb.store().read("bob") else {
        panic!()
    };
    assert_eq!(p.last_address.as_deref(), Some("10.1.2.3:47331"));
    for bad in ["not an address", "", "bob.local", "1.2.3"] {
        let o = sb.motus(&["peer", "set-address", "bob", bad], "");
        assert_eq!(o.status.code(), Some(1), "{bad:?}: {}", out(&o));
    }
    let Entry::Readable(p) = sb.store().read("bob") else {
        panic!()
    };
    assert_eq!(
        p.last_address.as_deref(),
        Some("10.1.2.3:47331"),
        "a bad address was stored"
    );

    let o = sb.motus(&["peer", "remove", "bob"], "");
    assert_eq!(o.status.code(), Some(0), "{}", out(&o));
    assert!(!sb.file("bob").exists());
    assert_eq!(
        sb.motus(&["peer", "remove", "bob"], "").status.code(),
        Some(1)
    );
}

#[test]
fn a_peer_that_is_not_there_or_cannot_be_read_is_refused_and_left_as_it_is() {
    let sb = sandbox();
    for args in [
        &["peer", "suspend", "nobody"][..],
        &["peer", "resume", "nobody"],
        &["peer", "revoke", "nobody", "full"],
        &["peer", "grant", "nobody", "full", "--yes"],
        &["peer", "set-address", "nobody", "10.0.0.1"],
        &["peer", "remove", "nobody"],
        &["peer", "suspend", "Not A Name"],
    ] {
        let o = sb.motus(args, "");
        assert_eq!(o.status.code(), Some(1), "{args:?}: {}", out(&o));
    }
    std::fs::create_dir_all(sb.file("dave").parent().unwrap()).unwrap();
    let broken = "name = \"dave\"\ngrants = [\"admin\"]\n";
    std::fs::write(sb.file("dave"), broken).unwrap();
    for args in [
        &["peer", "suspend", "dave"][..],
        &["peer", "revoke", "dave", "full"],
        &["peer", "grant", "dave", "full", "--yes"],
        &["peer", "set-address", "dave", "10.0.0.1"],
    ] {
        let o = sb.motus(args, "");
        assert_eq!(o.status.code(), Some(1), "{args:?}: {}", out(&o));
        assert_eq!(
            std::fs::read_to_string(sb.file("dave")).unwrap(),
            broken,
            "{args:?}"
        );
    }
    // Removing a broken peer is allowed: that is how it goes away.
    assert_eq!(
        sb.motus(&["peer", "remove", "dave"], "").status.code(),
        Some(0)
    );
}

#[test]
fn usage_errors_exit_2() {
    let sb = sandbox();
    for args in [
        &["peer"][..],
        &["peer", "grant", "bob"],
        &["peer", "grant", "bob", "admin"],
        &["peer", "revoke", "bob"],
        &["peer", "frobnicate"],
        &["pair"],
        &["pair", "dial"],
        &["pair", "listen", "--port", "99999"],
    ] {
        let o = sb.motus(args, "");
        assert_eq!(o.status.code(), Some(2), "{args:?}: {}", out(&o));
    }
}

#[test]
fn the_help_of_the_commands_that_cannot_stop_work_says_so() {
    let sb = sandbox();
    for command in ["revoke", "remove", "suspend"] {
        let o = sb.motus(&["peer", command, "--help"], "");
        let text = out(&o).to_lowercase();
        assert!(text.contains("no running node"), "{command}: {text}");
    }
}

#[test]
fn a_dial_with_a_bad_target_exits_2_without_touching_the_data_folder() {
    let sb = sandbox();
    let o = sb.motus(&["pair", "dial", "a b"], "");
    assert_eq!(o.status.code(), Some(2), "{}", out(&o));
    // No identity was made: the link folder does not exist.
    assert!(!sb.home.path().join("link").exists());
}
