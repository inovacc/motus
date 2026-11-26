//! `motus peer ...`: look at and change the peer files, through `link::peers::Store` (every
//! change under its lock). Nothing here runs a node or talks to one: there is none yet, so a
//! change takes effect the next time something reads the file, and work already in progress is
//! not stopped.
//!
//! Exit codes: 0 done, 1 refused or failed (a peer that is not there, a file that cannot be read,
//! a decline), 2 usage (from the command line parser).

use std::io::{self, BufRead, Write};

use link::grants::{ALL, Grant};
use link::peers::{Entry, Peer, Store, valid_address};

use crate::commands::PeerAction;

pub fn run(action: PeerAction) -> motus::Outcome {
    let store = Store::new(&motus::data_dir()?.join("link"));
    let stdin = io::stdin();
    execute(&store, action, &mut stdin.lock(), &mut io::stdout())
}

/// Runs one `peer` command against `store`, reading answers from `input` and writing to
/// `output`.
pub fn execute(
    store: &Store,
    action: PeerAction,
    input: &mut dyn BufRead,
    output: &mut dyn Write,
) -> motus::Outcome {
    Ok(match action {
        PeerAction::List => {
            list(store, output)?;
            0
        }
        PeerAction::Grant(args) => grant(store, &args.name, &args.grants, args.yes, input, output)?,
        PeerAction::Revoke(args) => change(
            store,
            &args.name,
            output,
            |p| p.grants.retain(|g| !args.grants.contains(g)),
            |p| format!("'{}' may now: {}.", p.name, grants_text(&p.grants)),
        )?,
        PeerAction::Remove(args) => match store.remove(&args.name) {
            Ok(()) => {
                writeln!(output, "Removed '{}'. Its file is deleted.", args.name)?;
                0
            }
            Err(e) => refused(output, &format!("{e:#}"))?,
        },
        PeerAction::Suspend(args) => change(
            store,
            &args.name,
            output,
            |p| p.suspended = true,
            |p| format!("'{}' is marked suspended.", p.name),
        )?,
        PeerAction::Resume(args) => change(
            store,
            &args.name,
            output,
            |p| p.suspended = false,
            |p| format!("'{}' is no longer marked suspended.", p.name),
        )?,
        PeerAction::SetAddress(args) => {
            if !valid_address(&args.address) {
                writeln!(
                    output,
                    "'{}' is not an IP address (with or without a port, like 192.168.1.5 or [::1]:47331).",
                    args.address
                )?;
                return Ok(1);
            }
            change(
                store,
                &args.name,
                output,
                |p| p.last_address = Some(args.address.clone()),
                |p| {
                    format!(
                        "'{}' will be dialed at {} when its host name does not resolve.",
                        p.name, args.address
                    )
                },
            )?
        }
    })
}

fn grants_text(grants: &[Grant]) -> String {
    if grants.is_empty() {
        "nothing".to_string()
    } else {
        grants
            .iter()
            .map(|g| g.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    }
}

/// The first twelve characters of a pin, for a table.
fn short(pin: &str) -> String {
    format!("{}...", pin.chars().take(12).collect::<String>())
}

fn list(store: &Store, output: &mut dyn Write) -> io::Result<()> {
    let entries = store.list();
    if entries.is_empty() {
        return writeln!(
            output,
            "No peers. Pair with `motus pair listen` and `motus pair dial`."
        );
    }
    for entry in entries {
        match entry {
            Entry::Readable(p) => writeln!(
                output,
                "{:<20} {}  host {}  last address {}  grants: {}{}",
                p.name,
                short(&p.pin),
                p.host,
                p.last_address.as_deref().unwrap_or("-"),
                grants_text(&p.grants),
                if p.suspended { "  SUSPENDED" } else { "" }
            )?,
            Entry::Unreadable { name, reason } => {
                writeln!(output, "{name:<20} UNREADABLE, no grants: {reason}")?
            }
        }
    }
    Ok(())
}

fn refused(output: &mut dyn Write, why: &str) -> io::Result<u8> {
    writeln!(output, "Refused: {why}")?;
    Ok(1)
}

/// Edits one peer under the store's lock and says what it is now. A peer that is not there, or
/// whose file cannot be read, is refused and the file is left as it is.
fn change(
    store: &Store,
    name: &str,
    output: &mut dyn Write,
    edit: impl FnOnce(&mut Peer),
    done: impl FnOnce(&Peer) -> String,
) -> io::Result<u8> {
    match store.update(name, edit) {
        Ok(peer) => {
            writeln!(output, "{}", done(&peer))?;
            Ok(0)
        }
        Err(e) => refused(output, &format!("{e:#}")),
    }
}

/// Shows the sentence of each grant being given and asks for `yes` (not asked with `yes`).
fn grant(
    store: &Store,
    name: &str,
    grants: &[Grant],
    assume_yes: bool,
    input: &mut dyn BufRead,
    output: &mut dyn Write,
) -> io::Result<u8> {
    // Look first, so a peer that is not there is refused before anything is asked.
    if let Entry::Unreadable { reason, .. } = store.read(name) {
        return refused(output, &format!("'{name}' cannot be used: {reason}"));
    }
    writeln!(output, "Giving '{name}':")?;
    for grant in ALL.into_iter().filter(|g| grants.contains(g)) {
        writeln!(output, "  {:<8} {}", grant.as_str(), grant.sentence())?;
    }
    if !assume_yes {
        write!(output, "Type yes to give these; anything else cancels: ")?;
        output.flush()?;
        let mut answer = String::new();
        input.read_line(&mut answer)?;
        if answer.trim_end_matches(['\r', '\n']) != "yes" {
            writeln!(output, "Cancelled. Nothing was changed.")?;
            return Ok(1);
        }
    }
    change(
        store,
        name,
        output,
        |p| {
            for g in grants {
                if !p.grants.contains(g) {
                    p.grants.push(*g);
                }
            }
        },
        |p| format!("'{}' may now: {}.", p.name, grants_text(&p.grants)),
    )
}
