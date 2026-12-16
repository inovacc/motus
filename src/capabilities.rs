//! What Motus can do, capability by capability, and who does it: Rust, or the AutoItX DLL.
//!
//! AutoItX is a bridge with an end (BACKLOG M-25). This table is the one place that says which
//! capabilities still cross it, in which state of the way out each one is, and what is known to
//! differ. It is written by hand and a test keeps it whole: every tool of the table of tools
//! belongs to exactly one capability.
//!
//! The states are the specification's: `legacy_only`, `rust_experimental`, `parity_testing`,
//! `rust_preferred`, `rust_only`, `legacy_removed`. Nothing routes on this table yet: a
//! capability in `legacy_only` has one provider, so there is nothing to choose.

use serde_json::{Value, json};

pub(crate) struct Capability {
    pub(crate) name: &'static str,
    pub(crate) tools: &'static [&'static str],
    /// Who does the work today, in the order they are tried.
    pub(crate) providers: &'static [&'static str],
    pub(crate) state: &'static str,
    /// What is known to differ, or to be missing, between the providers or from what is wanted.
    pub(crate) notes: &'static str,
}

pub(crate) const STATES: [&str; 6] = [
    "legacy_only",
    "rust_experimental",
    "parity_testing",
    "rust_preferred",
    "rust_only",
    "legacy_removed",
];

pub(crate) const TABLE: [Capability; 14] = [
    Capability {
        name: "control.text",
        tools: &["windows_control_text"],
        providers: &["autoitx", "rust"],
        state: "rust_experimental",
        notes: "AutoItX reads the text of one control by its selector. A Rust reader (WM_GETTEXT) exists for the selectors `Class1` and `[CLASS:x; INSTANCE:n]` and is used only when the AutoItX DLL is not usable; its answer says `reader: rust`. Other selector forms have no Rust reader. A test compares the two on a fixture.",
    },
    Capability {
        name: "control.map",
        tools: &["windows_inspect"],
        providers: &["autoitx", "rust"],
        state: "legacy_only",
        notes: "AutoItX lists the controls, their selectors and text; Rust (Win32) reads class, style, state and list items, and UI Automation reads the elements that are not windows. A window whose controls AutoItX cannot list has no map of controls.",
    },
    Capability {
        name: "control.act",
        tools: &["windows_control_act"],
        providers: &["autoitx"],
        state: "legacy_only",
        notes: "AutoItX sends the act to the control; Rust reads the control back to say what changed. No Rust sender exists.",
    },
    Capability {
        name: "pointer",
        tools: &[
            "mouse_move",
            "mouse_click",
            "mouse_double_click",
            "mouse_scroll",
            "mouse_drag",
        ],
        providers: &["rust"],
        state: "rust_only",
        notes: "Never crossed AutoItX.",
    },
    Capability {
        name: "keyboard",
        tools: &[
            "keyboard_type_text",
            "keyboard_type_file",
            "keyboard_press_keys",
            "keyboard_hold_keys",
        ],
        providers: &["rust"],
        state: "rust_only",
        notes: "Never crossed AutoItX.",
    },
    Capability {
        name: "window.frame",
        tools: &[
            "windows_list",
            "windows_activate",
            "windows_minimize",
            "windows_set_state",
            "windows_move",
            "windows_close",
            "windows_set_topmost",
        ],
        providers: &["rust"],
        state: "rust_only",
        notes: "Never crossed AutoItX.",
    },
    Capability {
        name: "screen",
        tools: &["screen_capture", "screen_compare", "wait", "wait_change"],
        providers: &["rust"],
        state: "rust_only",
        notes: "Never crossed AutoItX.",
    },
    Capability {
        name: "clipboard",
        tools: &[
            "clipboard_read",
            "clipboard_copy",
            "clipboard_history",
            "clipboard_paste",
        ],
        providers: &["rust"],
        state: "rust_only",
        notes: "Never crossed AutoItX.",
    },
    Capability {
        name: "command",
        tools: &["command_run", "program_start"],
        providers: &["rust"],
        state: "rust_only",
        notes: "Never crossed AutoItX.",
    },
    Capability {
        name: "objective",
        tools: &[
            "motus_execute",
            "motus_submit",
            "motus_mission_submit",
            "motus_cancel",
            "motus_message",
            "motus_operation",
            "motus_schedule",
            "motus_jobs",
            "motus_agents",
            "motus_skills",
        ],
        providers: &["rust"],
        state: "rust_only",
        notes: "An objective that acts on a control uses control.map and control.act, and so AutoItX.",
    },
    Capability {
        name: "applications",
        tools: &["app_identify", "app_remember", "app_knowledge"],
        providers: &["rust"],
        state: "rust_only",
        notes: "Never crossed AutoItX.",
    },
    Capability {
        name: "files",
        tools: &[
            "files_inventory",
            "files_plan",
            "files_apply",
            "files_rollback",
        ],
        providers: &["rust"],
        state: "rust_only",
        notes: "Never crossed AutoItX.",
    },
    Capability {
        name: "memory",
        tools: &["motus_remember", "motus_memory", "motus_learning"],
        providers: &["rust"],
        state: "rust_only",
        notes: "Never crossed AutoItX.",
    },
    Capability {
        name: "coordination",
        tools: &[
            "status",
            "actions_status",
            "actions_history",
            "desktop_acquire",
            "desktop_release",
            "desktop_queue",
            "motus_callers",
            "motus_notices",
            "motus_trail",
            "motus_capabilities",
        ],
        providers: &["rust"],
        state: "rust_only",
        notes: "Never crossed AutoItX.",
    },
];

/// The register as a caller reads it, with how many capabilities are in each state.
pub(crate) fn report() -> Value {
    let rows: Vec<Value> = TABLE
        .iter()
        .map(|c| json!({ "capability": c.name, "tools": c.tools, "providers": c.providers, "state": c.state, "notes": c.notes }))
        .collect();
    let mut states = serde_json::Map::new();
    for state in STATES {
        states.insert(
            state.to_owned(),
            json!(TABLE.iter().filter(|c| c.state == state).count()),
        );
    }
    json!({ "capabilities": rows, "states": states })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_capability_has_a_state_of_the_specification_and_a_provider_that_fits_it() {
        for c in &TABLE {
            assert!(STATES.contains(&c.state), "{}: {}", c.name, c.state);
            assert!(!c.providers.is_empty() && !c.notes.is_empty(), "{}", c.name);
            let legacy = c.providers.contains(&"autoitx");
            assert_eq!(
                legacy,
                !["rust_only", "legacy_removed"].contains(&c.state),
                "{}: its state and its providers disagree",
                c.name
            );
        }
        let report = report();
        assert_eq!(report["states"]["legacy_only"], 2);
        assert_eq!(report["states"]["rust_experimental"], 1);
        assert_eq!(report["states"]["rust_only"], 11);
    }
}
