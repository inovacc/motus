//! What a paired machine may do here. Four grants; the words shown to the person, the tools a
//! peer may call and the refusal code are all fixed by the design ("Trust", "Codes").
//!
//! Deviation: the original had another grant set; this one is the design's.

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Grant {
    Message,
    Screen,
    Desktop,
    Full,
}

/// Every grant, weakest first.
pub const ALL: [Grant; 4] = [Grant::Message, Grant::Screen, Grant::Desktop, Grant::Full];

/// The refusal code of a peer that is stopped (`peer_suspended`, design "Codes").
pub const PEER_SUSPENDED: &str = "peer_suspended";

/// What a peer may call with `screen`.
const SCREEN_TOOLS: [&str; 3] = ["screen_capture", "windows_list", "status"];

/// What a peer may call with `desktop`.
const DESKTOP_TOOLS: [&str; 8] = [
    "mouse_move",
    "mouse_click",
    "mouse_double_click",
    "mouse_scroll",
    "mouse_drag",
    "keyboard_type_text",
    "keyboard_press_keys",
    "wait",
];

impl Grant {
    pub fn as_str(self) -> &'static str {
        match self {
            Grant::Message => "message",
            Grant::Screen => "screen",
            Grant::Desktop => "desktop",
            Grant::Full => "full",
        }
    }

    /// The words shown to the person at pairing, exactly as the design's table has them.
    pub fn sentence(self) -> &'static str {
        match self {
            Grant::Message => "May send text messages to this machine.",
            Grant::Screen => {
                "May take screenshots of this machine, at most one every two seconds. What is on screen leaves this machine."
            }
            Grant::Desktop => {
                "May move the pointer, click and type on this machine while the session is unlocked and Motus's tray icon is up. You can stop it from the tray, and your own input pauses it. It cannot type the content of a file."
            }
            Grant::Full => {
                "May run builds and hand tasks to an AI agent here. Both run code as you: this is the same as letting the other machine sit at this computer. It includes everything above."
            }
        }
    }
}

impl fmt::Display for Grant {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// The text of a name that is not a grant.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnknownGrant(pub String);

impl fmt::Display for UnknownGrant {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "unknown grant '{}'", self.0)
    }
}

impl std::error::Error for UnknownGrant {}

impl FromStr for Grant {
    type Err = UnknownGrant;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        ALL.into_iter()
            .find(|g| g.as_str() == s)
            .ok_or_else(|| UnknownGrant(s.to_string()))
    }
}

/// Whether `held` lets a peer do what `needed` names. `full` includes the other three ("It
/// includes everything above"); `desktop` does not include `screen`, nor `screen` `message`.
pub fn covers(held: &[Grant], needed: Grant) -> bool {
    held.contains(&Grant::Full) || held.contains(&needed)
}

/// The tools a peer holding `held` may call: `screen` gives the capture set, `desktop` the pointer
/// and keyboard set, `full` both. `keyboard_type_file`, `actions_status` and `actions_history` are
/// never on the list.
pub fn tools(held: &[Grant]) -> Vec<&'static str> {
    let mut tools = Vec::new();
    if covers(held, Grant::Screen) {
        tools.extend(SCREEN_TOOLS);
    }
    if covers(held, Grant::Desktop) {
        tools.extend(DESKTOP_TOOLS);
    }
    tools
}

/// The refusal code for a missing grant: `grant_missing:<grant>`.
pub fn missing(needed: Grant) -> String {
    format!("grant_missing:{}", needed.as_str())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The grant table of the design, parsed at test time: `(grant, sentence)` rows.
    fn design_table() -> Vec<(String, String)> {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../docs/designs/motus-one-product.md"
        );
        let text = std::fs::read_to_string(path).expect("the design document is missing");
        let mut rows = Vec::new();
        let mut in_table = false;
        for line in text.lines() {
            if line.starts_with("What a grant means") {
                in_table = true;
                continue;
            }
            if !in_table {
                continue;
            }
            if line.trim().is_empty() {
                if rows.is_empty() {
                    continue;
                }
                break;
            }
            let cells: Vec<&str> = line.trim().trim_matches('|').split(" | ").collect();
            if let [grant, shown] = cells[..]
                && let Some(grant) = grant
                    .trim()
                    .strip_prefix('`')
                    .and_then(|g| g.strip_suffix('`'))
                && let Some(sentence) = shown
                    .trim()
                    .strip_prefix('"')
                    .and_then(|s| s.strip_suffix('"'))
            {
                rows.push((grant.to_string(), sentence.to_string()));
            }
        }
        rows
    }

    /// Design goal G3: the words the person is shown are the design's, word for word.
    #[test]
    fn the_sentences_are_the_designs_table_word_for_word() {
        let table = design_table();
        assert_eq!(
            table.iter().map(|(g, _)| g.as_str()).collect::<Vec<_>>(),
            ["message", "screen", "desktop", "full"],
            "the table does not have exactly these four grants"
        );
        for (name, sentence) in &table {
            let grant: Grant = name.parse().unwrap();
            assert_eq!(grant.sentence(), sentence, "{name}");
        }
        for grant in ALL {
            assert!(table.iter().any(|(g, _)| g == grant.as_str()));
        }
    }

    #[test]
    fn names_round_trip_through_text_and_serde() {
        for grant in ALL {
            assert_eq!(grant.as_str().parse::<Grant>().unwrap(), grant);
            assert_eq!(grant.to_string(), grant.as_str());
            let toml = toml::to_string(&Wrapper { grant }).unwrap();
            assert_eq!(toml.trim(), format!("grant = \"{}\"", grant.as_str()));
            assert_eq!(toml::from_str::<Wrapper>(&toml).unwrap().grant, grant);
        }
        for bad in ["", "Full", "FULL", "admin", "message ", "all"] {
            assert!(bad.parse::<Grant>().is_err(), "{bad:?}");
            assert!(toml::from_str::<Wrapper>(&format!("grant = {bad:?}")).is_err());
        }
        assert_eq!(
            ALL.map(Grant::as_str),
            ["message", "screen", "desktop", "full"]
        );
    }

    #[derive(Serialize, Deserialize)]
    struct Wrapper {
        grant: Grant,
    }

    #[test]
    fn full_includes_the_others_and_the_others_do_not_include_each_other() {
        for needed in ALL {
            assert!(covers(&[Grant::Full], needed), "{needed}");
            assert!(covers(&[needed], needed), "{needed} alone");
            assert!(!covers(&[], needed), "nothing covers {needed}");
        }
        assert!(!covers(&[Grant::Desktop], Grant::Screen));
        assert!(!covers(&[Grant::Screen], Grant::Message));
        assert!(!covers(&[Grant::Screen], Grant::Desktop));
        assert!(!covers(&[Grant::Desktop], Grant::Message));
        assert!(!covers(
            &[Grant::Message, Grant::Screen, Grant::Desktop],
            Grant::Full
        ));
    }

    #[test]
    fn the_tools_follow_the_designs_lists() {
        assert!(tools(&[]).is_empty());
        assert!(tools(&[Grant::Message]).is_empty());
        assert_eq!(
            tools(&[Grant::Screen]),
            ["screen_capture", "windows_list", "status"]
        );
        assert_eq!(
            tools(&[Grant::Desktop]),
            [
                "mouse_move",
                "mouse_click",
                "mouse_double_click",
                "mouse_scroll",
                "mouse_drag",
                "keyboard_type_text",
                "keyboard_press_keys",
                "wait"
            ]
        );
        let full = tools(&[Grant::Full]);
        assert_eq!(full.len(), 11);
        assert_eq!(full, tools(&[Grant::Screen, Grant::Desktop]));
    }

    #[test]
    fn no_combination_of_grants_ever_allows_the_three_withheld_tools() {
        for mask in 0..16u8 {
            let held: Vec<Grant> = ALL
                .into_iter()
                .enumerate()
                .filter(|(i, _)| mask & (1 << i) != 0)
                .map(|(_, g)| g)
                .collect();
            let tools = tools(&held);
            for never in ["keyboard_type_file", "actions_status", "actions_history"] {
                assert!(!tools.contains(&never), "{never} for {held:?}");
            }
        }
    }

    #[test]
    fn the_refusal_code_is_the_designs() {
        assert_eq!(missing(Grant::Desktop), "grant_missing:desktop");
        assert_eq!(missing(Grant::Message), "grant_missing:message");
        assert_eq!(PEER_SUSPENDED, "peer_suspended");
    }
}
