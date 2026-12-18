//! What Motus can do, capability by capability, and who does it. A test keeps the table whole:
//! every tool belongs to exactly one capability. The states are the specification's (BACKLOG
//! M-25). The controls of native windows crossed the AutoItX library until 0.3.6-rc.41; nothing
//! does since (M-79).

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
        providers: &["rust"],
        state: "legacy_removed",
        notes: "Reads the text of one control by the selector windows_inspect gives, or by CLASS and INSTANCE, CLASSNN, ID, TEXT, or X, Y, W and H. NAME and REGEXPCLASS are answered `unsupported`.",
    },
    Capability {
        name: "control.map",
        tools: &["windows_inspect"],
        providers: &["rust"],
        state: "legacy_removed",
        notes: "Win32 lists the controls, their selectors, texts, states and list items; UI Automation reads the elements that are not windows.",
    },
    Capability {
        name: "control.act",
        tools: &["windows_control_act"],
        providers: &["rust"],
        state: "legacy_removed",
        notes: "The act is sent to the control and the control is read back to say what changed.",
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
        notes: "Always Motus's own.",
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
        notes: "Always Motus's own.",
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
        notes: "Always Motus's own.",
    },
    Capability {
        name: "screen",
        tools: &["screen_capture", "screen_compare", "wait", "wait_change"],
        providers: &["rust"],
        state: "rust_only",
        notes: "Always Motus's own.",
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
        notes: "Always Motus's own.",
    },
    Capability {
        name: "command",
        tools: &["command_run"],
        providers: &["rust"],
        state: "rust_only",
        notes: "Always Motus's own.",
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
        notes: "An objective that acts on a control uses control.map and control.act.",
    },
    Capability {
        name: "applications",
        tools: &["app_identify", "app_remember", "app_knowledge"],
        providers: &["rust"],
        state: "rust_only",
        notes: "Always Motus's own.",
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
        notes: "Always Motus's own.",
    },
    Capability {
        name: "memory",
        tools: &["motus_remember", "motus_memory", "motus_learning"],
        providers: &["rust"],
        state: "rust_only",
        notes: "Always Motus's own.",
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
        notes: "Always Motus's own.",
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
            assert_eq!(c.providers, ["rust"], "{}", c.name);
        }
        let report = report();
        assert_eq!(report["states"]["legacy_only"], 0);
        assert_eq!(report["states"]["legacy_removed"], 3);
        assert_eq!(report["states"]["rust_only"], 11);
    }
}
