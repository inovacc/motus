//! Who uses Motus: one entry per caller the tool gate saw.
//!
//! An entry is kept by what the presence rule knows a caller by (`Caller::presence_key`), so a
//! local client that declares a name is told apart from another and from a peer. A local client
//! chooses the name it declares: the register says what kind of caller it is next to the name,
//! and the name proves nothing.
//!
//! The register is kept in `callers.json` beside the operations database, written at most once
//! every five seconds: the calls of the last seconds before a process ends may be missing from
//! it. Two processes of Motus each write what they saw; the last one to write wins. What a caller
//! spent is read from the operations database by the tool that answers, not kept here.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError};

use serde_json::{Value, json};

use crate::caller::Caller;

/// The most callers remembered; the one seen longest ago leaves first.
const MOST: usize = 64;

#[derive(Debug, Clone, PartialEq, Eq)]
struct User {
    label: String,
    kind: &'static str,
    scope: String,
    first_ms: u64,
    last_ms: u64,
    calls: u64,
    refused: u64,
    last_tool: String,
    /// The code of the last refusal, and the tool it was for.
    last_refusal: Option<(String, String)>,
    /// Whether the caller called since this process started (an entry read from the file has not).
    this_run: bool,
}

/// How often the register is written, at most.
const WRITE_EVERY_MS: u64 = 5_000;

#[derive(Debug, Default)]
pub(crate) struct Register {
    users: BTreeMap<String, User>,
    /// Where the register is kept; none in tests and when the home cannot be found.
    file: Option<PathBuf>,
    written_ms: u64,
}

impl Register {
    /// The register kept in `file`: what the file holds, when it holds a register.
    pub(crate) fn kept_in(file: &Path) -> Self {
        let mut register = Self {
            file: Some(file.to_owned()),
            ..Self::default()
        };
        let rows = std::fs::read_to_string(file)
            .ok()
            .and_then(|text| serde_json::from_str::<Vec<Value>>(&text).ok());
        for row in rows.unwrap_or_default().into_iter().take(MOST) {
            let text = |name: &str| row[name].as_str().unwrap_or_default().to_owned();
            let kind = match row["kind"].as_str() {
                Some("peer") => "peer",
                Some("task") => "task",
                _ => "local",
            };
            let key = text("key");
            if key.is_empty() {
                continue;
            }
            register.users.insert(
                key,
                User {
                    label: text("caller"),
                    kind,
                    scope: text("scope"),
                    first_ms: row["first_seen_ms"].as_u64().unwrap_or_default(),
                    last_ms: row["last_seen_ms"].as_u64().unwrap_or_default(),
                    calls: row["calls"].as_u64().unwrap_or_default(),
                    refused: row["refused"].as_u64().unwrap_or_default(),
                    last_tool: text("last_tool"),
                    last_refusal: row["last_refusal"]["code"].as_str().map(|code| {
                        (
                            code.to_owned(),
                            row["last_refusal"]["tool"]
                                .as_str()
                                .unwrap_or_default()
                                .to_owned(),
                        )
                    }),
                    this_run: false,
                },
            );
        }
        register
    }

    /// Writes the register to its file, through a file beside it so a reader never sees half of
    /// it. A register that cannot be written stops nothing.
    fn write(&self) {
        let Some(file) = &self.file else { return };
        let rows: Vec<Value> = self
            .users
            .iter()
            .map(|(key, user)| {
                let mut row = Self::row(user);
                row["key"] = json!(key);
                row
            })
            .collect();
        let beside = file.with_extension("json.new");
        if std::fs::write(&beside, Value::Array(rows).to_string()).is_ok() {
            let _ = std::fs::rename(&beside, file);
        }
    }

    fn row(user: &User) -> Value {
        json!({
            "caller": user.label, "kind": user.kind, "scope": user.scope,
            "first_seen_ms": user.first_ms, "last_seen_ms": user.last_ms,
            "calls": user.calls, "refused": user.refused, "last_tool": user.last_tool,
            "last_refusal": user.last_refusal.as_ref().map(|(code, tool)| json!({ "code": code, "tool": tool })),
            "seen_this_run": user.this_run,
        })
    }

    /// A call of `tool` by `caller` reached the gate at `unix_ms`; `refusal` is the code it was
    /// refused with, if it was.
    pub(crate) fn saw(&mut self, caller: &Caller, tool: &str, refusal: Option<&str>, unix_ms: u64) {
        let key = caller.presence_key();
        if !self.users.contains_key(&key) && self.users.len() >= MOST {
            let oldest = self
                .users
                .iter()
                .min_by_key(|(_, user)| user.last_ms)
                .map(|(key, _)| key.clone());
            if let Some(oldest) = oldest {
                self.users.remove(&oldest);
            }
        }
        let user = self.users.entry(key).or_insert_with(|| User {
            label: caller.label(),
            kind: match caller {
                Caller::Local { .. } => "local",
                Caller::Peer { .. } => "peer",
                Caller::Task { .. } => "task",
            },
            scope: caller.scope(),
            first_ms: unix_ms,
            last_ms: unix_ms,
            calls: 0,
            refused: 0,
            last_tool: String::new(),
            last_refusal: None,
            this_run: true,
        });
        user.this_run = true;
        user.last_ms = unix_ms;
        user.calls += 1;
        tool.clone_into(&mut user.last_tool);
        // A task of a peer shares its peer's entry; the scope shown is the last one seen.
        user.scope = caller.scope();
        if let Some(code) = refusal {
            user.refused += 1;
            user.last_refusal = Some((code.to_owned(), tool.to_owned()));
        }
        if self.file.is_some() && unix_ms.saturating_sub(self.written_ms) >= WRITE_EVERY_MS {
            self.written_ms = unix_ms;
            self.write();
        }
    }

    /// The callers, the one seen last first.
    pub(crate) fn list(&self) -> Vec<Value> {
        let mut users: Vec<&User> = self.users.values().collect();
        users.sort_by(|a, b| {
            b.last_ms
                .cmp(&a.last_ms)
                .then_with(|| a.label.cmp(&b.label))
        });
        users.into_iter().map(Self::row).collect()
    }
}

/// The register of this process.
pub(crate) fn register() -> MutexGuard<'static, Register> {
    static REGISTER: OnceLock<Mutex<Register>> = OnceLock::new();
    REGISTER
        .get_or_init(|| Mutex::new(kept()))
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
}

/// The register of the home; in tests a register of memory only, so no test writes to the home.
fn kept() -> Register {
    #[cfg(not(test))]
    if let Some(home) = crate::engine::load()
        .ok()
        .and_then(|(paths, _)| paths.operations.parent().map(Path::to_owned))
    {
        return Register::kept_in(&home.join("callers.json"));
    }
    Register::default()
}

#[cfg(test)]
mod kept_tests {
    use super::Register;
    use crate::caller::Caller;

    #[test]
    fn the_register_is_read_back_by_the_next_process_and_says_who_has_not_called_since() {
        let dir = std::env::temp_dir().join(format!("motus-callers-{}", crate::desktop::new_id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("callers.json");
        let one = Caller::local("stdio-1", Some("one"));
        let two = Caller::local("stdio-2", Some("two"));
        let mut first = Register::kept_in(&file);
        assert!(first.list().is_empty(), "no file is an empty register");
        first.saw(&one, "status", None, 10_000);
        first.saw(&two, "mouse_click", Some("policy_denied"), 16_000);
        // Within five seconds of the last write: in memory, not in the file.
        first.saw(&two, "status", None, 17_000);

        let mut second = Register::kept_in(&file);
        let listed = second.list();
        assert_eq!(listed.len(), 2);
        assert_eq!(
            (
                listed[0]["caller"].as_str(),
                listed[0]["calls"].as_u64(),
                listed[0]["seen_this_run"].as_bool()
            ),
            (Some("two"), Some(1), Some(false))
        );
        assert_eq!(listed[0]["last_refusal"]["code"], "policy_denied");
        assert_eq!(listed[1]["first_seen_ms"], 10_000);
        second.saw(&one, "wait", None, 30_000);
        let listed = second.list();
        assert_eq!(
            (
                listed[0]["caller"].as_str(),
                listed[0]["calls"].as_u64(),
                listed[0]["seen_this_run"].as_bool()
            ),
            (Some("one"), Some(2), Some(true))
        );
        assert_eq!(
            listed[0]["first_seen_ms"], 10_000,
            "the first time seen is the one of the earlier process"
        );

        // A file that is not a register is an empty register, and is replaced at the next write.
        std::fs::write(&file, "not json").unwrap();
        let mut third = Register::kept_in(&file);
        assert!(third.list().is_empty());
        third.saw(&one, "status", None, 40_000);
        assert_eq!(Register::kept_in(&file).list().len(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_caller_is_one_entry_with_its_calls_its_refusals_and_what_it_did_last() {
        let mut register = Register::default();
        let editor = Caller::local("stdio-1", Some("editor"));
        let peer = Caller::Peer {
            name: "laptop".into(),
        };
        register.saw(&editor, "status", None, 10);
        register.saw(&editor, "mouse_click", Some("policy_denied"), 20);
        register.saw(&editor, "windows_list", None, 30);
        register.saw(&peer, "status", None, 25);
        register.saw(
            &Caller::Task {
                peer: "laptop".into(),
                task_id: "7".into(),
            },
            "status",
            None,
            40,
        );
        let list = register.list();
        assert_eq!(list.len(), 2, "a task is its peer: {list:?}");
        assert_eq!(list[0]["caller"], "laptop");
        assert_eq!(
            (&list[0]["kind"], &list[0]["calls"], &list[0]["scope"]),
            (&json!("peer"), &json!(2), &json!("task:laptop/7"))
        );
        let editor = &list[1];
        assert_eq!(
            (&editor["caller"], &editor["kind"], &editor["scope"]),
            (&json!("editor"), &json!("local"), &json!("local"))
        );
        assert_eq!(
            (&editor["first_seen_ms"], &editor["last_seen_ms"]),
            (&json!(10), &json!(30))
        );
        assert_eq!(
            (&editor["calls"], &editor["refused"], &editor["last_tool"]),
            (&json!(3), &json!(1), &json!("windows_list"))
        );
        assert_eq!(
            editor["last_refusal"],
            json!({ "code": "policy_denied", "tool": "mouse_click" })
        );
    }

    #[test]
    fn a_local_client_with_the_name_of_a_peer_is_another_entry() {
        let mut register = Register::default();
        register.saw(&Caller::local("stdio-1", Some("laptop")), "status", None, 1);
        register.saw(
            &Caller::Peer {
                name: "laptop".into(),
            },
            "status",
            None,
            2,
        );
        let kinds: Vec<_> = register.list().iter().map(|u| u["kind"].clone()).collect();
        assert_eq!(kinds, [json!("peer"), json!("local")]);
    }

    #[test]
    fn the_register_keeps_a_bounded_number_and_drops_the_one_seen_longest_ago() {
        let mut register = Register::default();
        for n in 0..MOST as u64 + 3 {
            register.saw(
                &Caller::local("stdio", Some(&format!("client{n}"))),
                "status",
                None,
                n,
            );
        }
        let list = register.list();
        assert_eq!(list.len(), MOST);
        assert!(
            list.iter()
                .all(|u| u["caller"] != "client0" && u["caller"] != "client2")
        );
        assert_eq!(list[0]["caller"], format!("client{}", MOST + 2));
    }
}
