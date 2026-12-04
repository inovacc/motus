//! What an ended objective has to teach, read by rules (BACKLOG M-29).
//!
//! Nothing here calls a model and nothing here changes Motus: a rule reads the report of an
//! objective that ended and names what it saw, as a key (what makes two observations the same)
//! and a sentence. The lifecycle is in the store: `observed`, then `proposed` once two operations
//! showed the same thing, then the person's answer (`active` or `rejected`), then `revoked`. Only
//! an active learning is given to later objectives, as data.

use serde_json::Value;

/// How many operations must show the same thing before it is proposed to the person.
pub(crate) const PROPOSE_AT: i64 = 2;

fn advice(code: &str) -> &'static str {
    match code {
        "inspect_first" => {
            " Read the window with windows_inspect before acting on one of its controls."
        }
        "control_not_in_map" => {
            " Act only on a selector the last windows_inspect of that window gave."
        }
        "action_not_offered" => " Ask a control only for an action its row of the map offers.",
        "checks_missing" | "checks_failed" => {
            " Finish with checks that name what the change left on the screen."
        }
        _ => "",
    }
}

/// The observations of one report: a key and a sentence each, none twice.
pub(crate) fn observations(report: &Value) -> Vec<(String, String)> {
    let steps = report["steps"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    let tool = |step: &Value| step["tool"].as_str().unwrap_or_default().to_owned();
    let code = |step: &Value| step["code"].as_str().unwrap_or("ok").to_owned();
    let ending = |step: &Value| ["finish", "give_up"].contains(&tool(step).as_str());
    let mut seen = Vec::<(String, String)>::new();
    let mut note = |key: String, text: String| {
        if !seen.iter().any(|(k, _)| *k == key) {
            seen.push((key, text));
        }
    };
    for (at, step) in steps.iter().enumerate() {
        let (name, answer) = (tool(step), code(step));
        if answer == "ok" || name.is_empty() {
            continue;
        }
        if ending(step) {
            // A finish that was not accepted and a later one that was.
            if answer != "answered" && answer != "done" && answer != "needs_operator" {
                note(
                    format!("finish:{answer}"),
                    format!(
                        "An objective tried to finish and was answered {answer}.{}",
                        advice(&answer)
                    ),
                );
            }
            continue;
        }
        if steps[at + 1..]
            .iter()
            .any(|later| tool(later) == name && code(later) == "ok")
        {
            note(
                format!("recovered:{name}:{answer}"),
                format!(
                    "{name} was answered {answer} and a later call of it worked.{}",
                    advice(&answer)
                ),
            );
        }
    }
    let ended = report["code"].as_str().unwrap_or_default();
    if report["status"] == "failed" && !["cancelled", "needs_operator", ""].contains(&ended) {
        note(
            format!("ended:{ended}"),
            format!("An objective ended as failed with code {ended}."),
        );
    }
    seen
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_rules_name_a_recovery_a_refused_finish_and_a_failed_ending_once_each() {
        let report = json!({ "status": "failed", "code": "step_limit", "steps": [
            { "tool": "windows_control_act", "code": "inspect_first" },
            { "tool": "windows_inspect", "code": "ok" },
            { "tool": "windows_control_act", "code": "inspect_first" },
            { "tool": "windows_control_act", "code": "ok" },
            { "tool": "windows_control_act", "code": "disabled" },
            { "tool": "finish", "code": "checks_missing" },
        ]});
        let seen = observations(&report);
        let keys: Vec<&str> = seen.iter().map(|(k, _)| k.as_str()).collect();
        assert_eq!(
            keys,
            [
                "recovered:windows_control_act:inspect_first",
                "finish:checks_missing",
                "ended:step_limit"
            ]
        );
        assert!(
            seen[0].1.ends_with("before acting on one of its controls."),
            "{}",
            seen[0].1
        );
        let clean = json!({ "status": "completed", "code": "answered", "steps": [
            { "tool": "windows_list", "code": "ok" }, { "tool": "finish", "status": "completed", "code": "answered" } ]});
        assert!(observations(&clean).is_empty());
        assert!(
            observations(&json!({ "status": "failed", "code": "cancelled" })).is_empty(),
            "a cancellation teaches nothing"
        );
    }
}
