//! Who uses Motus: one entry per caller the tool gate saw since this process started.
//!
//! An entry is kept by what the presence rule knows a caller by (`Caller::presence_key`), so a
//! local client that declares a name is told apart from another and from a peer. A local client
//! chooses the name it declares: the register says what kind of caller it is next to the name,
//! and the name proves nothing.
//!
//! The register is memory of this process only. What a caller spent is read from the operations
//! database by the tool that answers, not kept here.

use std::collections::BTreeMap;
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
}

#[derive(Debug, Default)]
pub(crate) struct Register {
    users: BTreeMap<String, User>,
}

impl Register {
    /// A call of `tool` by `caller` reached the gate at `unix_ms`; `refusal` is the code it was
    /// refused with, if it was.
    pub(crate) fn saw(&mut self, caller: &Caller, tool: &str, refusal: Option<&str>, unix_ms: u64) {
        let key = caller.presence_key();
        if !self.users.contains_key(&key) && self.users.len() >= MOST {
            let oldest = self.users.iter().min_by_key(|(_, user)| user.last_ms).map(|(key, _)| key.clone());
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
        });
        user.last_ms = unix_ms;
        user.calls += 1;
        tool.clone_into(&mut user.last_tool);
        // A task of a peer shares its peer's entry; the scope shown is the last one seen.
        user.scope = caller.scope();
        if let Some(code) = refusal {
            user.refused += 1;
            user.last_refusal = Some((code.to_owned(), tool.to_owned()));
        }
    }

    /// The callers, the one seen last first.
    pub(crate) fn list(&self) -> Vec<Value> {
        let mut users: Vec<&User> = self.users.values().collect();
        users.sort_by(|a, b| b.last_ms.cmp(&a.last_ms).then_with(|| a.label.cmp(&b.label)));
        users
            .into_iter()
            .map(|user| {
                json!({
                    "caller": user.label, "kind": user.kind, "scope": user.scope,
                    "first_seen_ms": user.first_ms, "last_seen_ms": user.last_ms,
                    "calls": user.calls, "refused": user.refused, "last_tool": user.last_tool,
                    "last_refusal": user.last_refusal.as_ref().map(|(code, tool)| json!({ "code": code, "tool": tool })),
                })
            })
            .collect()
    }
}

/// The register of this process.
pub(crate) fn register() -> MutexGuard<'static, Register> {
    static REGISTER: OnceLock<Mutex<Register>> = OnceLock::new();
    REGISTER.get_or_init(Mutex::default).lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_caller_is_one_entry_with_its_calls_its_refusals_and_what_it_did_last() {
        let mut register = Register::default();
        let editor = Caller::local("stdio-1", Some("editor"));
        let peer = Caller::Peer { name: "laptop".into() };
        register.saw(&editor, "status", None, 10);
        register.saw(&editor, "mouse_click", Some("policy_denied"), 20);
        register.saw(&editor, "windows_list", None, 30);
        register.saw(&peer, "status", None, 25);
        register.saw(&Caller::Task { peer: "laptop".into(), task_id: "7".into() }, "status", None, 40);
        let list = register.list();
        assert_eq!(list.len(), 2, "a task is its peer: {list:?}");
        assert_eq!(list[0]["caller"], "laptop");
        assert_eq!((&list[0]["kind"], &list[0]["calls"], &list[0]["scope"]), (&json!("peer"), &json!(2), &json!("task:laptop/7")));
        let editor = &list[1];
        assert_eq!((&editor["caller"], &editor["kind"], &editor["scope"]), (&json!("editor"), &json!("local"), &json!("local")));
        assert_eq!((&editor["first_seen_ms"], &editor["last_seen_ms"]), (&json!(10), &json!(30)));
        assert_eq!((&editor["calls"], &editor["refused"], &editor["last_tool"]), (&json!(3), &json!(1), &json!("windows_list")));
        assert_eq!(editor["last_refusal"], json!({ "code": "policy_denied", "tool": "mouse_click" }));
    }

    #[test]
    fn a_local_client_with_the_name_of_a_peer_is_another_entry() {
        let mut register = Register::default();
        register.saw(&Caller::local("stdio-1", Some("laptop")), "status", None, 1);
        register.saw(&Caller::Peer { name: "laptop".into() }, "status", None, 2);
        let kinds: Vec<_> = register.list().iter().map(|u| u["kind"].clone()).collect();
        assert_eq!(kinds, [json!("peer"), json!("local")]);
    }

    #[test]
    fn the_register_keeps_a_bounded_number_and_drops_the_one_seen_longest_ago() {
        let mut register = Register::default();
        for n in 0..MOST as u64 + 3 {
            register.saw(&Caller::local("stdio", Some(&format!("client{n}"))), "status", None, n);
        }
        let list = register.list();
        assert_eq!(list.len(), MOST);
        assert!(list.iter().all(|u| u["caller"] != "client0" && u["caller"] != "client2"));
        assert_eq!(list[0]["caller"], format!("client{}", MOST + 2));
    }
}
