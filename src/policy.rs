//! What a caller may do: an impact class per tool, an autonomy level per caller, and the trail of
//! the decisions that matter.
//!
//! The level of a caller is read from the configuration and nothing in Motus raises it. A level
//! admits every class up to its own; `Security` is admitted by no level.
//!
//! A call the policy refuses leaves a request the person answers with `motus approvals`; an
//! approval admits that caller's exact argument payload for that tool, once, within ten minutes
//! (the tool gate stores only a SHA-256 digest, see `Tools::decide_at`).
//!
//! A class is also raised by selected arguments (for example, a close-window key chord is
//! `Irreversible`). An approval never stores those raw arguments; the digest binds later use to
//! the same serialized payload.

#![cfg_attr(
    not(all(windows, feature = "server")),
    allow(dead_code, reason = "applied by the tool gate of the server")
)]

use std::collections::BTreeMap;
use std::io::Write as _;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use serde_json::json;

/// What a tool can do to the machine, from least to most. The order is the order of the levels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Impact {
    /// Looks, changes nothing.
    Read,
    /// Changes something the person undoes with one gesture: where the pointer is, which window is
    /// in front, the size of a window.
    Reversible,
    /// Sends something off the machine or spends the person's budget: a model call.
    External,
    /// Input whose effect depends on what it lands on: a click, typed text, a key, a paste, an
    /// action on a control; and reading the clipboard, which may hold anything.
    Privileged,
    /// May lose work that cannot be brought back: closing a window.
    Irreversible,
    /// Touches what guards the machine. No tool is in this class today; no level admits it.
    Security,
}

impl Impact {
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Read => "read",
            Self::Reversible => "reversible",
            Self::External => "external",
            Self::Privileged => "privileged",
            Self::Irreversible => "irreversible",
            Self::Security => "security",
        }
    }
}

/// The class of each tool. A tool that is not named here is `Security`: a tool added without a
/// class is refused until it has one (and a test names every tool of the table).
pub(crate) fn impact(tool: &str) -> Impact {
    match tool {
        "status"
        | "windows_list"
        | "windows_inspect"
        | "screen_capture"
        | "screen_compare"
        | "wait"
        | "wait_change"
        | "actions_status"
        | "actions_history"
        | "windows_control_text"
        | "motus_operation"
        | "motus_trail"
        | "motus_callers"
        | "motus_notices"
        | "motus_capabilities"
        | "motus_agents"
        | "motus_skills"
        | "motus_memory"
        | "motus_learning"
        | "files_inventory"
        | "app_identify"
        | "app_knowledge"
        | "desktop_queue" => Impact::Read,
        "mouse_move"
        | "mouse_scroll"
        | "windows_activate"
        | "windows_minimize"
        | "windows_set_state"
        | "windows_move"
        | "windows_set_topmost"
        | "desktop_acquire"
        | "desktop_release"
        // A terminal of a fixed table, no argument: the person closes its window (M-70).
        | "program_start"
        | "motus_cancel"
        | "motus_message"
        | "motus_jobs"
        | "motus_remember"
        | "files_plan"
        | "app_remember"
        | "clipboard_copy" => Impact::Reversible,
        "motus_execute" | "motus_submit" | "motus_mission_submit" | "motus_schedule" => {
            Impact::External
        }
        "mouse_click"
        | "mouse_double_click"
        | "mouse_drag"
        | "keyboard_type_text"
        | "keyboard_type_file"
        | "keyboard_press_keys"
        | "keyboard_hold_keys"
        | "windows_control_act"
        | "command_run"
        | "files_apply"
        | "files_rollback"
        | "clipboard_read"
        | "clipboard_history"
        | "clipboard_paste" => Impact::Privileged,
        "windows_close" => Impact::Irreversible,
        _ => Impact::Security,
    }
}

/// The class of one call: the tool's class, raised by what the call asks for. A key press that
/// closes what is in front or deletes without the bin cannot be undone, whatever the tool's class.
pub(crate) fn impact_of(tool: &str, arguments: &serde_json::Value) -> Impact {
    let base = impact(tool);
    // A capture with a question sends the picture to the model: that leaves the machine and spends
    // the budget, whatever a capture alone is (Codex review of BUG-101).
    if tool == "screen_capture"
        && arguments["ask"]
            .as_str()
            .is_some_and(|question| !question.trim().is_empty())
    {
        return base.max(Impact::External);
    }
    let closes = |keys: &str| {
        let mut parts: Vec<String> = keys
            .split('+')
            .map(|part| part.trim().to_ascii_lowercase())
            .filter(|part| !part.is_empty())
            .collect();
        parts.sort();
        matches!(
            parts.join("+").as_str(),
            "alt+f4"
                | "ctrl+f4"
                | "ctrl+w"
                | "ctrl+shift+w"
                | "ctrl+q"
                | "delete+shift"
                | "del+shift"
        )
    };
    let raised = match tool {
        "keyboard_press_keys" => arguments["keys"].as_str().is_some_and(closes),
        "keyboard_hold_keys" => {
            let held = arguments["hold"].as_str().unwrap_or_default();
            arguments["keys"].as_array().is_some_and(|taps| {
                taps.iter()
                    .filter_map(|tap| tap.as_str())
                    .any(|tap| closes(&format!("{held}+{tap}")))
            })
        }
        _ => false,
    };
    if raised {
        base.max(Impact::Irreversible)
    } else {
        base
    }
}

/// The highest class a level admits.
fn ceiling(level: u8) -> Impact {
    match level {
        0 => Impact::Read,
        1 => Impact::Reversible,
        2 => Impact::External,
        3 => Impact::Privileged,
        _ => Impact::Irreversible,
    }
}

/// The highest level there is.
pub(crate) const MAX_LEVEL: u8 = 4;

/// `[policy]` of the configuration. The default admits what Motus admitted before there was a
/// policy: every tool, for every caller the other gates let in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Policy {
    /// The autonomy level, 0 to 4, of a caller that is not named in `callers`.
    pub level: u8,
    /// A level per caller scope: `local`, `peer:<name>`. A task of a peer has its peer's level.
    pub callers: BTreeMap<String, u8>,
    /// The programs `command_run` starts, per caller scope, by name without folder or extension
    /// (`git`, `cargo`). A caller named here runs only these; one not named is not narrowed. A
    /// task of a peer has its peer's list.
    pub programs: BTreeMap<String, Vec<String>>,
}

impl Default for Policy {
    fn default() -> Self {
        Self {
            level: MAX_LEVEL,
            callers: BTreeMap::new(),
            programs: BTreeMap::new(),
        }
    }
}

/// A call the policy refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Denied {
    pub(crate) impact: Impact,
    pub(crate) level: u8,
}

impl Denied {
    pub(crate) fn detail(&self, tool: &str) -> String {
        if self.impact == Impact::Security {
            return format!("{tool} is a security action; it needs the person's approval");
        }
        format!(
            "{tool} is {} {} action; this caller's autonomy level is {}, which admits up to {}",
            if self.impact.name().starts_with(['e', 'i']) {
                "an"
            } else {
                "a"
            },
            self.impact.name(),
            self.level,
            ceiling(self.level).name()
        )
    }
}

impl Policy {
    /// Why the configuration is not usable, if it is not.
    pub(crate) fn invalid(&self) -> Option<String> {
        let wrong = std::iter::once(("level".to_owned(), self.level))
            .chain(
                self.callers
                    .iter()
                    .map(|(scope, level)| (format!("callers.{scope}"), *level)),
            )
            .find(|(_, level)| *level > MAX_LEVEL)?;
        Some(format!(
            "policy.{} is {}; a level is 0 to {MAX_LEVEL}",
            wrong.0, wrong.1
        ))
    }

    /// Whether the caller with this scope may have `program` started: yes when no list names the
    /// caller, else only when the program's name (no folder, no extension, any case) is in its
    /// list. `Err` carries the list.
    pub(crate) fn may_run(&self, scope: &str, program: &str) -> Result<(), &[String]> {
        let of_peer = scope
            .strip_prefix("task:")
            .and_then(|rest| rest.split_once('/'))
            .map(|(peer, _)| format!("peer:{peer}"));
        let Some(list) = self
            .programs
            .get(scope)
            .or_else(|| of_peer.and_then(|peer| self.programs.get(&peer)))
        else {
            return Ok(());
        };
        let name = std::path::Path::new(program)
            .file_stem()
            .map(|stem| stem.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        if !name.is_empty() && list.iter().any(|allowed| allowed.to_lowercase() == name) {
            Ok(())
        } else {
            Err(list)
        }
    }

    /// The level of the caller with this scope (`Caller::scope`).
    pub(crate) fn level_of(&self, scope: &str) -> u8 {
        if let Some(level) = self.callers.get(scope) {
            return *level;
        }
        // `task:<peer>/<id>` acts for its peer.
        scope
            .strip_prefix("task:")
            .and_then(|rest| rest.split_once('/'))
            .and_then(|(peer, _)| self.callers.get(&format!("peer:{peer}")))
            .copied()
            .unwrap_or(self.level)
    }

    /// Whether the caller with this scope may call `tool`.
    #[cfg(test)]
    pub(crate) fn check(&self, scope: &str, tool: &str) -> Result<Impact, Denied> {
        self.check_call(scope, tool, &serde_json::Value::Null)
    }

    /// Whether the caller with this scope may make this call of `tool` (see [`impact_of`]).
    pub(crate) fn check_call(
        &self,
        scope: &str,
        tool: &str,
        arguments: &serde_json::Value,
    ) -> Result<Impact, Denied> {
        let (impact, level) = (impact_of(tool, arguments), self.level_of(scope));
        if impact == Impact::Security || impact > ceiling(level) {
            return Err(Denied { impact, level });
        }
        Ok(impact)
    }
}

/// The decisions kept in the trail file, newest first: at most `most`, of `caller` only when one
/// is named, of `tool` only when one is named, refusals only when `denied_only`. A line that is
/// not a decision is skipped; a file that is not there is an empty trail.
pub(crate) fn trail(
    path: &std::path::Path,
    caller: Option<&str>,
    tool: Option<&str>,
    denied_only: bool,
    most: usize,
) -> Vec<serde_json::Value> {
    let Ok(text) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    text.lines()
        .rev()
        .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
        .filter(|entry| entry["decision"].is_string())
        .filter(|entry| caller.is_none_or(|who| entry["caller"] == who))
        .filter(|entry| tool.is_none_or(|name| entry["tool"] == name))
        .filter(|entry| !denied_only || entry["decision"] == "denied")
        .take(most)
        .collect()
}

/// The policy an engine applies, and where it writes its trail.
#[derive(Debug, Clone, Default)]
pub(crate) struct Guard {
    pub(crate) policy: Policy,
    /// `audit.jsonl` in Motus's folder; none in tests that write nowhere.
    pub(crate) trail: Option<PathBuf>,
    /// The operations database, where a refused call leaves a request for the person's approval;
    /// none where nothing is asked (a model's own calls, tests).
    pub(crate) approvals: Option<PathBuf>,
}

impl Guard {
    /// Decides the call and writes the decision down when it is a refusal or an admitted call
    /// that sends something out, can do anything, or cannot be undone. Reads and reversible
    /// gestures are not written: the evidence journal already has every action.
    pub(crate) fn decide(&self, scope: &str, tool: &str, unix_ms: u64) -> Result<Impact, Denied> {
        self.decide_call(scope, tool, &serde_json::Value::Null, unix_ms)
    }

    /// As [`Self::decide`], for one call with its arguments.
    pub(crate) fn decide_call(
        &self,
        scope: &str,
        tool: &str,
        arguments: &serde_json::Value,
        unix_ms: u64,
    ) -> Result<Impact, Denied> {
        let decision = self.policy.check_call(scope, tool, arguments);
        let (impact, level, admitted) = match &decision {
            Ok(impact) => (*impact, self.policy.level_of(scope), true),
            Err(denied) => (denied.impact, denied.level, false),
        };
        if !admitted || impact >= Impact::External {
            self.write(&json!({
                "at_ms": unix_ms, "caller": scope, "tool": tool, "impact": impact.name(),
                "level": level, "decision": if admitted { "admitted" } else { "denied" },
            }));
        }
        decision
    }

    /// One line; a trail that cannot be written does not stop the call (the refusal or the action
    /// is still answered to the caller and, for an action, kept as evidence).
    pub(crate) fn write(&self, line: &serde_json::Value) {
        let Some(path) = &self.trail else { return };
        if let Ok(mut file) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
        {
            let _ = writeln!(file, "{line}");
        }
    }
}

#[cfg(test)]
mod call_tests {
    use super::{Impact, impact_of};
    use serde_json::json;

    #[test]
    fn a_key_press_that_closes_or_deletes_for_good_is_irreversible_and_a_level_three_caller_is_refused_it()
     {
        for keys in [
            "alt+f4",
            "Alt + F4",
            "f4+alt",
            "ctrl+w",
            "ctrl+shift+w",
            "shift+ctrl+w",
            "ctrl+f4",
            "ctrl+q",
            "shift+delete",
        ] {
            assert_eq!(
                impact_of("keyboard_press_keys", &json!({"keys": keys})),
                Impact::Irreversible,
                "{keys}"
            );
        }
        for keys in [
            "enter",
            "ctrl+s",
            "alt+f",
            "f4",
            "delete",
            "ctrl+shift+t",
            "w",
        ] {
            assert_eq!(
                impact_of("keyboard_press_keys", &json!({"keys": keys})),
                Impact::Privileged,
                "{keys}"
            );
        }
        assert_eq!(
            impact_of(
                "keyboard_hold_keys",
                &json!({"hold": "alt", "keys": ["tab", "f4"]})
            ),
            Impact::Irreversible
        );
        assert_eq!(
            impact_of(
                "keyboard_hold_keys",
                &json!({"hold": "alt", "keys": ["tab", "tab"]})
            ),
            Impact::Privileged
        );
        // Arguments do not lower a class, and another tool's arguments do not raise it.
        assert_eq!(
            impact_of("windows_close", &json!({"keys": "enter"})),
            Impact::Irreversible
        );
        assert_eq!(
            impact_of("status", &json!({"keys": "alt+f4"})),
            Impact::Read
        );
        // A capture alone looks; a capture with a question is a model call; a blank question is none.
        assert_eq!(
            impact_of("screen_capture", &json!({"window": 7})),
            Impact::Read
        );
        assert_eq!(
            impact_of(
                "screen_capture",
                &json!({"window": 7, "ask": "what time is it"})
            ),
            Impact::External
        );
        assert_eq!(
            impact_of("screen_capture", &json!({"window": 7, "ask": " "})),
            Impact::Read
        );
        assert_eq!(
            impact_of("keyboard_press_keys", &serde_json::Value::Null),
            Impact::Privileged
        );

        let mut policy = super::Policy::default();
        policy.callers.insert("peer:three".into(), 3);
        assert!(
            policy
                .check_call(
                    "peer:three",
                    "keyboard_press_keys",
                    &json!({"keys": "ctrl+s"})
                )
                .is_ok()
        );
        let denied = policy
            .check_call(
                "peer:three",
                "keyboard_press_keys",
                &json!({"keys": "alt+f4"}),
            )
            .unwrap_err();
        assert_eq!((denied.impact, denied.level), (Impact::Irreversible, 3));
        assert!(
            policy
                .check_call("local", "keyboard_press_keys", &json!({"keys": "alt+f4"}))
                .is_ok(),
            "the default level admits it"
        );
    }
}

#[cfg(test)]
mod program_tests {
    #[test]
    fn a_caller_with_a_list_runs_only_its_programs_and_one_without_a_list_is_not_narrowed() {
        let mut policy = super::Policy::default();
        policy
            .programs
            .insert("peer:build".into(), vec!["git".into(), "Cargo".into()]);
        policy.programs.insert("peer:none".into(), Vec::new());
        assert!(
            policy.may_run("local", "anything.exe").is_ok(),
            "no list for local"
        );
        assert!(policy.may_run("peer:build", "git").is_ok());
        assert!(
            policy
                .may_run("peer:build", "C:\\Program Files\\Git\\cmd\\GIT.EXE")
                .is_ok(),
            "by name, any case"
        );
        assert!(
            policy.may_run("task:build/7", "cargo.exe").is_ok(),
            "a task has its peer's list"
        );
        assert_eq!(
            policy
                .may_run("peer:build", "whoami.exe")
                .unwrap_err()
                .len(),
            2
        );
        assert!(
            policy.may_run("task:build/7", "git-evil.exe").is_err(),
            "the whole name, not its beginning"
        );
        assert!(
            policy.may_run("peer:none", "git").is_err(),
            "an empty list runs nothing"
        );
        assert!(policy.may_run("peer:build", "").is_err());
    }
}

#[cfg(test)]
mod trail_tests {
    #[test]
    fn the_trail_is_read_newest_first_and_narrowed_by_caller_tool_and_refusal() {
        let dir = std::env::temp_dir().join(format!("motus-trail-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("the scratch folder");
        let file = dir.join("audit.jsonl");
        assert!(
            super::trail(&file, None, None, false, 10).is_empty(),
            "no file: an empty trail"
        );
        let lines = [
            r#"{"at_ms":1,"caller":"local","decision":"admitted","impact":"external","level":4,"tool":"motus_execute"}"#,
            r#"{"at_ms":2,"caller":"peer:a","decision":"denied","impact":"privileged","level":1,"tool":"files_apply"}"#,
            "not a line of the trail",
            r#"{"at_ms":3,"caller":"local","decision":"denied","impact":"external","level":0,"tool":"motus_execute"}"#,
            r#"{"at_ms":4,"caller":"local","decision":"approved_by_the_person","impact":"external","level":0,"tool":"motus_execute"}"#,
        ];
        std::fs::write(&file, lines.join("\n")).expect("write the trail");
        let at = |found: Vec<serde_json::Value>| {
            found
                .iter()
                .map(|e| e["at_ms"].as_u64().unwrap())
                .collect::<Vec<_>>()
        };
        assert_eq!(at(super::trail(&file, None, None, false, 10)), [4, 3, 2, 1]);
        assert_eq!(
            at(super::trail(&file, Some("local"), None, false, 2)),
            [4, 3]
        );
        assert_eq!(
            at(super::trail(&file, Some("peer:a"), None, false, 10)),
            [2]
        );
        assert_eq!(
            at(super::trail(&file, None, Some("motus_execute"), true, 10)),
            [3]
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn with(level: u8, callers: &[(&str, u8)]) -> Policy {
        Policy {
            level,
            callers: callers.iter().map(|(s, l)| ((*s).to_owned(), *l)).collect(),
            programs: BTreeMap::new(),
        }
    }

    #[test]
    fn each_level_admits_its_class_and_those_below_and_refuses_the_next() {
        let ladder = [
            "status",
            "mouse_move",
            "motus_execute",
            "mouse_click",
            "windows_close",
        ];
        for level in 0..=MAX_LEVEL {
            let policy = with(level, &[]);
            for (rung, tool) in ladder.iter().enumerate() {
                assert_eq!(
                    policy.check("local", tool).is_ok(),
                    rung <= level as usize,
                    "level {level}, {tool}"
                );
            }
        }
    }

    #[test]
    fn the_default_admits_every_tool_that_has_a_class() {
        let policy = Policy::default();
        assert_eq!(
            policy.check("local", "windows_close"),
            Ok(Impact::Irreversible)
        );
        assert_eq!(
            policy.check("peer:laptop", "mouse_click"),
            Ok(Impact::Privileged)
        );
    }

    #[test]
    fn a_tool_without_a_class_is_a_security_action_and_no_level_admits_it() {
        let denied = with(MAX_LEVEL, &[])
            .check("local", "a_tool_added_tomorrow")
            .unwrap_err();
        assert_eq!(
            denied,
            Denied {
                impact: Impact::Security,
                level: MAX_LEVEL
            }
        );
        assert!(denied.detail("a_tool_added_tomorrow").contains("approval"));
    }

    #[test]
    fn a_caller_has_its_own_level_and_a_task_has_its_peers() {
        let policy = with(4, &[("peer:laptop", 1), ("local", 3)]);
        assert_eq!(policy.level_of("local"), 3);
        assert_eq!(policy.level_of("peer:laptop"), 1);
        assert_eq!(policy.level_of("task:laptop/42"), 1);
        assert_eq!(policy.level_of("peer:other"), 4);
        assert_eq!(policy.level_of("task:other/42"), 4);
        let denied = policy.check("task:laptop/42", "mouse_click").unwrap_err();
        assert_eq!(
            denied.detail("mouse_click"),
            "mouse_click is a privileged action; this caller's autonomy level is 1, which admits up to reversible"
        );
    }

    #[test]
    fn a_level_above_the_highest_is_not_a_configuration() {
        assert_eq!(Policy::default().invalid(), None);
        assert_eq!(
            with(5, &[]).invalid().as_deref(),
            Some("policy.level is 5; a level is 0 to 4")
        );
        assert!(
            with(1, &[])
                .check("local", "motus_execute")
                .unwrap_err()
                .detail("motus_execute")
                .starts_with("motus_execute is an external action;")
        );
        assert!(
            with(4, &[("peer:x", 9)])
                .invalid()
                .unwrap()
                .contains("callers.peer:x")
        );
    }

    #[test]
    fn the_trail_keeps_refusals_and_admitted_calls_from_external_up_and_no_reads() {
        let path = std::env::temp_dir().join(format!(
            "motus-audit-{}-{}.jsonl",
            std::process::id(),
            line!()
        ));
        let _ = std::fs::remove_file(&path);
        let guard = Guard {
            policy: with(2, &[]),
            trail: Some(path.clone()),
            approvals: None,
        };
        assert!(guard.decide("local", "status", 1).is_ok());
        assert!(guard.decide("local", "mouse_move", 2).is_ok());
        assert!(guard.decide("local", "motus_execute", 3).is_ok());
        assert!(guard.decide("local", "mouse_click", 4).is_err());
        let lines: Vec<serde_json::Value> = std::fs::read_to_string(&path)
            .unwrap()
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        let _ = std::fs::remove_file(&path);
        assert_eq!(lines.len(), 2, "{lines:?}");
        assert_eq!(
            lines[0],
            json!({"at_ms": 3, "caller": "local", "tool": "motus_execute", "impact": "external", "level": 2, "decision": "admitted"})
        );
        assert_eq!(lines[1]["decision"], "denied");
        assert_eq!(lines[1]["impact"], "privileged");
    }
}
