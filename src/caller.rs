//! Who asks the engine to act. Every tool call carries one, so idempotency keys, results, the
//! rate limit and the step history are the caller's own, and a peer can be stopped without
//! touching anyone else.

use serde::{Deserialize, Serialize};

/// The identity behind one call.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Caller {
    /// A program on this machine: an MCP session, or the in-process API.
    Local { session: String },
    /// Another machine, by its paired name.
    Peer { name: String },
    /// A task a peer handed to this machine.
    Task { peer: String, task_id: String },
}

impl Caller {
    /// What owns idempotency keys and operation results. Every local caller shares one scope,
    /// so a key survives a restart and a reconnect (the session is not part of it); a peer and a
    /// task each have their own.
    pub fn scope(&self) -> String {
        match self {
            Self::Local { .. } => "local".to_owned(),
            Self::Peer { name } => format!("peer:{name}"),
            // The peer is part of it: a task id is chosen by the sender, so two peers may pick
            // the same one, and neither may read or replay the other's operations. A peer name
            // holds no `/`, so the first one ends it.
            Self::Task { peer, task_id } => format!("task:{peer}/{task_id}"),
        }
    }

    /// The rate-limit bucket: one per local session, one per peer shared with its tasks.
    #[cfg_attr(
        not(feature = "server"),
        allow(dead_code, reason = "used by the tool dispatch of the MCP server")
    )]
    pub fn rate_key(&self) -> String {
        match self {
            Self::Local { session } => format!("local:{session}"),
            Self::Peer { name } => format!("peer:{name}"),
            // A task spends its peer's budget: minting task ids buys no new bucket.
            Self::Task { peer, .. } => format!("peer:{peer}"),
        }
    }

    /// The peer this call acts for: the peer itself, or the peer that handed over the task.
    pub fn peer(&self) -> Option<&str> {
        match self {
            Self::Local { .. } => None,
            Self::Peer { name } => Some(name),
            Self::Task { peer, .. } => Some(peer),
        }
    }

    pub fn is_local(&self) -> bool {
        matches!(self, Self::Local { .. })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn local(session: &str) -> Caller {
        Caller::Local {
            session: session.into(),
        }
    }

    #[test]
    fn every_local_caller_shares_one_scope_but_not_one_rate_bucket() {
        assert_eq!(local("stdio").scope(), "local");
        assert_eq!(local("http:ab12cd34").scope(), "local");
        assert_eq!(local("stdio").rate_key(), "local:stdio");
        assert_ne!(local("a").rate_key(), local("b").rate_key());
    }

    #[test]
    fn a_peer_and_a_task_have_scopes_of_their_own() {
        let peer = Caller::Peer { name: "lab".into() };
        let task = Caller::Task {
            peer: "lab".into(),
            task_id: "t1".into(),
        };
        assert_eq!(peer.scope(), "peer:lab");
        assert_eq!(task.scope(), "task:lab/t1");
        assert_eq!(peer.rate_key(), "peer:lab");
        assert_eq!(
            task.rate_key(),
            "peer:lab",
            "a task spends its peer's budget"
        );
        let same_id_other_peer = Caller::Task {
            peer: "shop".into(),
            task_id: "t1".into(),
        };
        assert_ne!(task.scope(), same_id_other_peer.scope());
        assert_ne!(peer.scope(), task.scope());
    }

    #[test]
    fn the_peer_behind_a_call_is_known_for_peers_and_tasks_only() {
        assert_eq!(local("s").peer(), None);
        assert_eq!(Caller::Peer { name: "lab".into() }.peer(), Some("lab"));
        let task = Caller::Task {
            peer: "lab".into(),
            task_id: "t1".into(),
        };
        assert_eq!(task.peer(), Some("lab"));
        assert!(local("s").is_local());
        assert!(!task.is_local());
    }

    #[test]
    fn the_json_form_names_its_kind() {
        let v = serde_json::to_value(local("stdio")).expect("json");
        assert_eq!(
            v,
            serde_json::json!({ "kind": "local", "session": "stdio" })
        );
        let back: Caller = serde_json::from_value(v).expect("back");
        assert_eq!(back, local("stdio"));
    }
}
