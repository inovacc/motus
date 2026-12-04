//! Who asks the engine to act. Every tool call carries one, so idempotency keys, results, the
//! rate limit and the step history are the caller's own, and a peer can be stopped without
//! touching anyone else.

use serde::{Deserialize, Serialize};

/// The identity behind one call.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Caller {
    /// A program on this machine: an MCP session, or the in-process API. `client` is the name
    /// the program declared when it connected (an MCP `clientInfo.name`, or an HTTP
    /// `User-Agent` product), cleaned by [`clean_client_name`]; it only names the caller to the
    /// person, and takes no part in the scope or the rate limit.
    Local {
        session: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        client: Option<String>,
    },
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

    /// The caller a stored operation's owner names, to act for it later (an acquisition that
    /// waited its turn). The inverse of [`Self::scope`]; a local owner gets the session `queue`,
    /// which is not part of the scope. `None` for a scope it never writes.
    pub fn of_scope(scope: &str) -> Option<Self> {
        if scope == "local" {
            return Some(Self::Local {
                session: "queue".to_owned(),
                client: None,
            });
        }
        if let Some(name) = scope.strip_prefix("peer:").filter(|n| !n.is_empty()) {
            return Some(Self::Peer {
                name: name.to_owned(),
            });
        }
        let (peer, task_id) = scope.strip_prefix("task:")?.split_once('/')?;
        (!peer.is_empty() && !task_id.is_empty()).then(|| Self::Task {
            peer: peer.to_owned(),
            task_id: task_id.to_owned(),
        })
    }

    /// The rate-limit bucket: one per local session, one per peer shared with its tasks.
    #[cfg_attr(
        not(feature = "server"),
        allow(dead_code, reason = "used by the tool dispatch of the MCP server")
    )]
    pub fn rate_key(&self) -> String {
        match self {
            Self::Local { session, .. } => format!("local:{session}"),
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

    /// A local caller named `session`, with the client name it declared, if any. The name is
    /// cleaned here, so what is stored is already fit to show.
    pub fn local(session: impl Into<String>, client: Option<&str>) -> Self {
        Self::Local {
            session: session.into(),
            client: client.and_then(clean_client_name),
        }
    }

    /// What the person is told this caller is: a peer, or a task of a peer, by the peer's name;
    /// a local caller by the client name it declared, else by the kind of connection (`HTTP`,
    /// `stdio`, `in-process`) its session names. Always cleaned and never empty: it is shown in
    /// a notification.
    pub fn label(&self) -> String {
        let named = match self {
            Self::Local { session, client } => Some(
                client
                    .as_deref()
                    .and_then(clean_client_name)
                    .unwrap_or_else(|| connection_kind(session).to_owned()),
            ),
            Self::Peer { name } => clean_client_name(name),
            Self::Task { peer, .. } => clean_client_name(peer),
        };
        named.unwrap_or_else(|| "peer".to_owned())
    }

    /// What the presence rule remembers this caller by. The kind is part of it: a local client
    /// that declares the name of a peer is not that peer, and a local caller with no name is
    /// told apart from one that declared the name `HTTP`.
    pub fn presence_key(&self) -> String {
        match self {
            Self::Local { session, client } => {
                match client.as_deref().and_then(clean_client_name) {
                    Some(name) => format!("local-named:{name}"),
                    None => format!("local-kind:{}", connection_kind(session)),
                }
            }
            Self::Peer { .. } | Self::Task { .. } => format!("peer:{}", self.label()),
        }
    }

    /// The sentence the person reads when this caller starts using Motus: it says what kind of
    /// caller it is, because a local client chooses the name it declares.
    pub fn announcement(&self) -> String {
        let label = self.label();
        match self {
            Self::Local { session, client } => {
                if client.as_deref().and_then(clean_client_name).is_some() {
                    format!("{label} (en este equipo) está usando Motus")
                } else {
                    let kind = connection_kind(session);
                    format!("Una aplicación de este equipo ({kind}) está usando Motus")
                }
            }
            Self::Peer { .. } | Self::Task { .. } => format!("El equipo {label} está usando Motus"),
        }
    }
}

/// The longest declared name shown to the person, in characters.
pub const MAX_CLIENT_NAME: usize = 48;

/// Characters that draw nothing or reorder the text around them (zero-width and bidirectional
/// controls, the byte order mark): a name carrying one could pass for another.
fn is_invisible(c: char) -> bool {
    matches!(
        c,
        '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2060}'..='\u{2064}'
            | '\u{2066}'..='\u{2069}' | '\u{FEFF}'
    )
}

/// A name a program declared, made fit to show to the person: whitespace (and so a line break
/// or a tab) becomes one space, other control and invisible characters are removed, and it is cut
/// to [`MAX_CLIENT_NAME`] characters. `None` when nothing is left, which counts as not declared.
pub fn clean_client_name(raw: &str) -> Option<String> {
    let mut out = String::new();
    let mut count = 0;
    let mut pending_space = false;
    for c in raw.chars() {
        if count >= MAX_CLIENT_NAME {
            break;
        }
        if c.is_whitespace() {
            pending_space = count > 0;
        } else if c.is_control() || is_invisible(c) || is_combining(c) {
            // Removed: draws nothing, or stacks on the letter before it.
        } else {
            if pending_space {
                // A space with no room for the letter after it would only be trimmed.
                if count + 1 >= MAX_CLIENT_NAME {
                    break;
                }
                out.push(' ');
                count += 1;
                pending_space = false;
            }
            out.push(c);
            count += 1;
        }
    }
    (!out.is_empty()).then_some(out)
}

/// Combining marks: a long stack of them on one letter would overflow the line of the
/// notification.
fn is_combining(c: char) -> bool {
    matches!(
        c,
        '\u{0300}'..='\u{036F}' | '\u{1AB0}'..='\u{1AFF}' | '\u{1DC0}'..='\u{1DFF}'
            | '\u{20D0}'..='\u{20FF}' | '\u{FE20}'..='\u{FE2F}'
    )
}

/// The kind of connection a local session name stands for.
fn connection_kind(session: &str) -> &'static str {
    if session.starts_with("http:") {
        "HTTP"
    } else if session == "stdio" || session.starts_with("stdio:") {
        "stdio"
    } else if session == "hand" {
        "in-process"
    } else {
        "local"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stored_owner_names_the_caller_it_was_and_nothing_else() {
        for caller in [
            local("stdio"),
            Caller::Peer {
                name: "laptop".into(),
            },
            Caller::Task {
                peer: "laptop".into(),
                task_id: "t/1".into(),
            },
        ] {
            let again = Caller::of_scope(&caller.scope()).expect("its own scope");
            assert_eq!(again.scope(), caller.scope(), "{caller:?}");
        }
        for bad in [
            "",
            "Local",
            "peer:",
            "task:",
            "task:laptop",
            "task:/t1",
            "task:laptop/",
            "other:x",
        ] {
            assert_eq!(Caller::of_scope(bad), None, "{bad:?}");
        }
    }

    fn local(session: &str) -> Caller {
        Caller::local(session, None)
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

    #[test]
    fn a_declared_name_does_not_change_the_scope_or_the_rate_bucket() {
        let named = Caller::local("stdio:7", Some("Claude Code"));
        assert_eq!(named.scope(), "local");
        assert_eq!(named.rate_key(), local("stdio:7").rate_key());
        assert_ne!(named, local("stdio:7"));
    }

    #[test]
    fn the_json_of_a_caller_with_no_name_is_the_old_one_and_an_old_record_still_reads() {
        // The step history holds this shape: a caller that declared nothing adds no key.
        let v = serde_json::to_value(local("s")).expect("json");
        assert!(v.get("client").is_none(), "{v}");
        let old = serde_json::json!({ "kind": "local", "session": "s" });
        assert_eq!(
            serde_json::from_value::<Caller>(old).expect("old form"),
            local("s")
        );
        let named = serde_json::to_value(Caller::local("s", Some("probe"))).expect("json");
        assert_eq!(named["client"], "probe");
        assert_eq!(
            serde_json::from_value::<Caller>(named).expect("back"),
            Caller::local("s", Some("probe"))
        );
    }

    #[test]
    fn a_peer_and_its_task_are_labelled_by_the_peers_name() {
        assert_eq!(Caller::Peer { name: "lab".into() }.label(), "lab");
        let task = Caller::Task {
            peer: "lab".into(),
            task_id: "t1".into(),
        };
        assert_eq!(task.label(), "lab");
    }

    #[test]
    fn a_local_caller_is_labelled_by_its_declared_name_else_by_its_kind_of_connection() {
        assert_eq!(Caller::local("http:ab12cd34", Some("curl")).label(), "curl");
        assert_eq!(local("http:ab12cd34").label(), "HTTP");
        assert_eq!(local("stdio").label(), "stdio");
        assert_eq!(local("stdio:4242").label(), "stdio");
        assert_eq!(local("hand").label(), "in-process");
        // A name that cleans to nothing is not a name.
        assert_eq!(
            Caller::local("stdio:1", Some(" \u{202E}\n")).label(),
            "stdio"
        );
        // A caller built by hand with an unclean name is cleaned when it is labelled.
        let raw = Caller::Local {
            session: "stdio".into(),
            client: Some("a\u{7}b".into()),
        };
        assert_eq!(raw.label(), "ab");
    }

    #[test]
    fn a_declared_name_is_cleaned_before_it_is_shown() {
        assert_eq!(
            clean_client_name("claude-code").as_deref(),
            Some("claude-code")
        );
        assert_eq!(
            clean_client_name("  two \t\n words  ").as_deref(),
            Some("two words"),
            "whitespace collapses to one space"
        );
        assert_eq!(
            clean_client_name("bel\u{7}l\u{0}nul\u{1b}[31m").as_deref(),
            Some("bellnul[31m"),
            "control characters are removed"
        );
        assert_eq!(
            clean_client_name("a\u{202E}b\u{200B}c\u{FEFF}").as_deref(),
            Some("abc"),
            "bidirectional and zero-width characters are removed"
        );
        assert_eq!(clean_client_name(""), None);
        assert_eq!(clean_client_name(" \t\r\n\u{7}"), None);
    }

    #[test]
    fn a_declared_name_is_cut_to_48_characters_on_a_character_boundary() {
        let long = "x".repeat(300);
        let cut = clean_client_name(&long).expect("a name");
        assert_eq!(cut.chars().count(), MAX_CLIENT_NAME);
        // Multi-byte characters are counted as characters, never split.
        let wide = "é".repeat(100);
        let cut = clean_client_name(&wide).expect("a name");
        assert_eq!(cut.chars().count(), MAX_CLIENT_NAME);
        assert!(cut.chars().all(|c| c == 'é'));
        // A cut that ends on a space leaves no trailing space.
        let spaced = format!("{} tail", "y".repeat(47));
        assert_eq!(clean_client_name(&spaced), Some("y".repeat(47)));
    }

    #[test]
    fn combining_marks_are_removed_so_a_stack_of_them_cannot_ride_one_letter() {
        let stacked = format!("e{}", "\u{0301}".repeat(500));
        assert_eq!(clean_client_name(&stacked).as_deref(), Some("e"));
        for mark in ['\u{1AB0}', '\u{1DC0}', '\u{20D0}', '\u{FE20}'] {
            let name = format!("a{mark}b");
            assert_eq!(clean_client_name(&name).as_deref(), Some("ab"), "{mark:?}");
        }
    }

    #[test]
    fn a_ten_mebibyte_name_is_cut_while_it_is_read() {
        let huge = "ab ".repeat(10 * 1024 * 1024 / 3);
        let cut = clean_client_name(&huge).expect("a name");
        assert!(cut.chars().count() <= MAX_CLIENT_NAME);
        let marks = format!("x{}", "\u{0301}".repeat(10 * 1024 * 1024 / 2));
        assert_eq!(clean_client_name(&marks).as_deref(), Some("x"));
    }

    #[test]
    fn a_local_client_named_like_a_peer_has_another_key_and_another_sentence() {
        let peer = Caller::Peer { name: "lab".into() };
        let local = Caller::local("stdio:1", Some("lab"));
        assert_ne!(peer.presence_key(), local.presence_key());
        assert_ne!(peer.announcement(), local.announcement());
        assert_eq!(peer.announcement(), "El equipo lab está usando Motus");
        assert_eq!(
            local.announcement(),
            "lab (en este equipo) está usando Motus"
        );
    }

    #[test]
    fn a_local_caller_with_no_name_is_told_by_its_kind_and_keyed_by_it() {
        let http = Caller::local("http:ab12cd34", None);
        assert_eq!(
            http.announcement(),
            "Una aplicación de este equipo (HTTP) está usando Motus"
        );
        assert_ne!(
            http.presence_key(),
            Caller::local("stdio:9", None).presence_key()
        );
        // A client that declares the name `HTTP` is not an unnamed HTTP caller.
        let declared = Caller::local("http:ab12cd34", Some("HTTP"));
        assert_ne!(http.presence_key(), declared.presence_key());
        assert_ne!(http.announcement(), declared.announcement());
        let task = Caller::Task {
            peer: "lab".into(),
            task_id: "t".into(),
        };
        assert_eq!(
            task.presence_key(),
            Caller::Peer { name: "lab".into() }.presence_key()
        );
        assert_eq!(task.announcement(), "El equipo lab está usando Motus");
    }
}
