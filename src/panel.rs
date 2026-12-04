//! The product's views, read from the real state (BACKLOG M-32, first part).
//!
//! `snapshot` reads what Motus keeps (the operations database and the folders beside it) and
//! `html` writes it as one page: what waits for the person first, each with the command that
//! answers it, then what ran, what is scheduled, what was learned and what is kept. The page is a
//! picture of one moment and says when it was taken; it changes nothing and sends nothing.
//!
//! Every text on the page that came from a caller, a model or a file is escaped: an objective is
//! shown, never run by the page.

use std::path::Path;

use serde_json::{Value, json};

use crate::operations::Store;

/// Whose operations, schedule and usage the page shows: the person's own.
const PERSON: &str = "local";

pub(crate) fn snapshot(store: &Store, dir: &Path, now: i64) -> Value {
    let rows = |read: Result<Vec<Value>, crate::operations::StoreError>| read.unwrap_or_default();
    let (skills, not_skills) = crate::skills::load(&dir.join("skills"));
    let skill_states = crate::skills::sync(store, &skills, now).unwrap_or_default();
    let (agents, not_agents) = crate::agents::load(&dir.join("agents"));
    let mut plans = crate::files::plans(&dir.join("files"));
    for plan in &mut plans {
        if let Some(plan) = plan.as_object_mut() {
            plan.remove("list");
        }
    }
    let learnings = rows(store.learnings(None));
    json!({
        "taken_ms": now,
        "waiting": {
            "approvals": rows(store.approvals(now)).into_iter().filter(|a| a["state"] == "pending").collect::<Vec<_>>(),
            "learning": learnings.iter().filter(|l| l["state"] == "proposed").collect::<Vec<_>>(),
            "skills": skill_states.iter().filter(|(_, state)| state == "proposed").map(|(skill, _)| json!({ "skill": skill.name, "version": skill.version, "description": skill.description })).collect::<Vec<_>>(),
            "plans": plans.iter().filter(|p| p["approval"] == crate::files::NOT_APPROVED).collect::<Vec<_>>(),
        },
        "operations": rows(store.recent(PERSON, 20)),
        // Who the tool gate saw, as the engine last wrote it (at most every five seconds).
        "callers": crate::users::Register::kept_in(&dir.join("callers.json")).list(),
        // What the engine posted that the person may want to know: a warning or worse, the latest.
        "notices": crate::notices::Notices::kept_in(&dir.join("notices.json")).list(PERSON, "warning", 20),
        "usage_24h": store.usage(PERSON, now - 86_400_000).unwrap_or(Value::Null),
        "schedule": rows(store.jobs(PERSON)),
        "learning": learnings,
        "agents": agents.iter().map(crate::agents::Definition::row).collect::<Vec<_>>(),
        "skills": skill_states.iter().map(|(skill, state)| json!({ "skill": skill.name, "version": skill.version, "state": state, "origin": skill.origin.as_deref().unwrap_or("not said"), "description": skill.description })).collect::<Vec<_>>(),
        "not_definitions": not_agents.iter().chain(not_skills.iter()).map(|(file, why)| json!({ "file": file, "why": why })).collect::<Vec<_>>(),
        "memory": rows(store.memory_list(None, None, None, false)),
        "applications": rows(store.app_notes(None, None, false)),
        "plans": plans,
    })
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

/// A value as the text of a cell: a string as it is, a number or a flag as written, anything
/// else as short JSON.
fn cell(value: &Value) -> String {
    let text = match value {
        Value::Null => String::new(),
        Value::String(text) => text.clone(),
        other => other.to_string(),
    };
    let short: String = text.chars().take(240).collect();
    escape(&if short.len() < text.len() {
        format!("{short}...")
    } else {
        short
    })
}

/// A table of the rows with the columns named, in that order; a row without a column has an
/// empty cell. `command` is what the person types for a row, when there is something to type.
fn table(rows: &[Value], columns: &[&str], command: Option<&dyn Fn(&Value) -> String>) -> String {
    if rows.is_empty() {
        return "<p class=\"none\">none</p>".into();
    }
    let mut out = String::from("<table><tr>");
    for column in columns {
        out.push_str(&format!("<th>{}</th>", escape(column)));
    }
    if command.is_some() {
        out.push_str("<th>you type</th>");
    }
    out.push_str("</tr>");
    for row in rows {
        out.push_str("<tr>");
        for column in columns {
            out.push_str(&format!("<td>{}</td>", cell(&row[*column])));
        }
        if let Some(command) = command {
            out.push_str(&format!("<td><code>{}</code></td>", escape(&command(row))));
        }
        out.push_str("</tr>");
    }
    out.push_str("</table>");
    out
}

fn list(value: &Value) -> &[Value] {
    value.as_array().map(Vec::as_slice).unwrap_or_default()
}

pub(crate) fn html(s: &Value) -> String {
    let text = |row: &Value, key: &str| {
        row[key]
            .as_str()
            .map_or_else(|| row[key].to_string(), str::to_owned)
    };
    let waiting = &s["waiting"];
    let count = ["approvals", "learning", "skills", "plans"]
        .iter()
        .map(|key| list(&waiting[*key]).len())
        .sum::<usize>();
    let usage = &s["usage_24h"];
    let mut page = String::from(
        "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\"><title>Motus</title><style>\
         body{font:14px/1.45 Segoe UI,system-ui,sans-serif;margin:24px;color:#1b1b1b;background:#fafafa}\
         h1{font-size:20px;margin:0}h2{font-size:15px;margin:22px 0 6px;border-bottom:1px solid #ccc}\
         table{border-collapse:collapse;width:100%}th,td{text-align:left;padding:3px 10px 3px 0;vertical-align:top}\
         th{font-weight:600;color:#555}code{background:#eee;padding:1px 4px}.none{color:#777;margin:2px 0}\
         .when{color:#555}</style></head><body><h1>Motus</h1>",
    );
    page.push_str(&format!(
        "<p class=\"when\">A picture of the state at {} ms since 1970. It does not refresh: run <code>motus panel</code> again. \
         To give Motus an objective: <code>motus do \"what you want\"</code>.</p>",
        cell(&s["taken_ms"])
    ));
    page.push_str(&format!("<h2>Waiting for you ({count})</h2>"));
    page.push_str("<h3>Calls refused by policy</h3>");
    page.push_str(&table(
        list(&waiting["approvals"]),
        &["approval_id", "caller", "tool", "impact"],
        Some(&|r| format!("motus approvals approve {}", text(r, "approval_id"))),
    ));
    page.push_str("<h3>Learnings proposed</h3>");
    page.push_str(&table(
        list(&waiting["learning"]),
        &["learning_id", "owner", "operations", "text"],
        Some(&|r| format!("motus learning approve {}", text(r, "learning_id"))),
    ));
    page.push_str("<h3>Skills proposed</h3>");
    page.push_str(&table(
        list(&waiting["skills"]),
        &["skill", "version", "description"],
        Some(&|r| format!("motus skills approve {}", text(r, "skill"))),
    ));
    page.push_str("<h3>Plans to organise a folder</h3>");
    page.push_str(&table(
        list(&waiting["plans"]),
        &["plan_id", "folder", "moves"],
        Some(&|r| {
            format!(
                "motus files show {0}  then  motus files approve {0}",
                text(r, "plan_id")
            )
        }),
    ));
    page.push_str("<h2>Your last operations</h2>");
    page.push_str(&table(
        list(&s["operations"]),
        &["operation_id", "state", "code", "objective", "created_ms"],
        None,
    ));
    page.push_str("<h2>Who has used Motus</h2><p class=\"when\">Seen by the engine, the last one first; not who is connected at this moment.</p>");
    page.push_str(&table(
        list(&s["callers"]),
        &[
            "caller",
            "kind",
            "last_seen_ms",
            "calls",
            "refused",
            "last_tool",
        ],
        None,
    ));
    page.push_str("<h2>Notices</h2>");
    page.push_str(&table(
        list(&s["notices"]),
        &["severity", "text", "count", "last_ms"],
        None,
    ));
    page.push_str("<h2>Used in the last 24 hours</h2>");
    page.push_str(&table(
        std::slice::from_ref(usage),
        &[
            "operations",
            "completed",
            "model_calls",
            "input_tokens",
            "output_tokens",
            "tool_calls",
            "recovered",
            "model_ms",
            "elapsed_ms",
        ],
        None,
    ));
    page.push_str("<h2>Schedule</h2>");
    page.push_str(&table(
        list(&s["schedule"]),
        &["job_id", "state", "objective", "next_ms", "runs_left"],
        None,
    ));
    page.push_str("<h2>Learning</h2>");
    page.push_str(&table(
        list(&s["learning"]),
        &[
            "learning_id",
            "state",
            "owner",
            "operations",
            "given",
            "given_completed",
            "text",
        ],
        None,
    ));
    page.push_str("<h2>Agents</h2>");
    page.push_str(&table(
        list(&s["agents"]),
        &[
            "agent",
            "version",
            "route",
            "allow_mutations",
            "tools",
            "keywords",
        ],
        None,
    ));
    page.push_str("<h2>Skills</h2>");
    page.push_str(&table(
        list(&s["skills"]),
        &["skill", "version", "state", "description"],
        None,
    ));
    page.push_str("<h2>Files that are not an agent or a skill</h2>");
    page.push_str(&table(list(&s["not_definitions"]), &["file", "why"], None));
    page.push_str("<h2>Memory</h2>");
    page.push_str(&table(
        list(&s["memory"]),
        &[
            "memory_id",
            "kind",
            "owner",
            "subject",
            "text",
            "origin",
            "uses",
        ],
        None,
    ));
    page.push_str("<h2>Applications</h2>");
    page.push_str(&table(
        list(&s["applications"]),
        &["note_id", "application", "version", "kind", "owner", "text"],
        None,
    ));
    page.push_str("<h2>Plans</h2>");
    page.push_str(&table(
        list(&s["plans"]),
        &["plan_id", "approval", "made", "moves", "folder"],
        None,
    ));
    page.push_str("</body></html>");
    page
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_page_shows_who_has_used_motus_from_the_register_file() {
        let dir = std::env::temp_dir().join(format!("motus-panel-callers-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("callers.json"), json!([
            { "key": "local:a", "caller": "claude-code", "kind": "local", "scope": "local", "first_seen_ms": 1, "last_seen_ms": 5, "calls": 4, "refused": 1, "last_tool": "status" },
            { "key": "peer:b", "caller": "<b>peer</b>", "kind": "peer", "scope": "peer:b", "first_seen_ms": 2, "last_seen_ms": 9, "calls": 2, "refused": 0, "last_tool": "windows_list" },
        ]).to_string()).unwrap();
        let taken = snapshot(&Store::in_memory(), &dir, 10);
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(
            taken["callers"][0]["last_tool"], "windows_list",
            "{}",
            taken["callers"]
        );
        let page = html(&taken);
        assert!(page.contains("<h2>Who has used Motus</h2>") && page.contains("claude-code"));
        // A caller's name is text, never markup.
        assert!(page.contains("&lt;b&gt;peer&lt;/b&gt;") && !page.contains("<b>peer</b>"));
        // No register file: an empty view, not an error.
        assert_eq!(
            snapshot(&Store::in_memory(), &dir, 10)["callers"],
            json!([])
        );
    }

    #[test]
    fn the_page_shows_the_persons_notices_at_warning_or_above() {
        let dir = std::env::temp_dir().join(format!("motus-panel-notices-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let _ = std::fs::remove_file(dir.join("notices.json"));
        let mut notices = crate::notices::Notices::kept_in(&dir.join("notices.json"));
        notices.post(
            PERSON,
            "info",
            "operation",
            "operation a ended completed (done)",
            1,
        );
        notices.post(
            PERSON,
            "warning",
            "operation",
            "operation b ended failed (step_limit)",
            2,
        );
        notices.post(
            "peer:x",
            "critical",
            "operation",
            "operation c ended failed (needs_operator)",
            3,
        );
        let taken = snapshot(&Store::in_memory(), &dir, 10);
        assert_eq!(
            taken["notices"].as_array().unwrap().len(),
            1,
            "{}",
            taken["notices"]
        );
        let page = html(&taken);
        assert!(
            page.contains("<h2>Notices</h2>")
                && page.contains("operation b ended failed (step_limit)")
        );
        assert!(!page.contains("operation a ended") && !page.contains("operation c ended"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_page_shows_what_waits_with_its_command_and_never_runs_a_text_it_was_given() {
        let store = Store::in_memory();
        let dir = std::env::temp_dir().join(format!("motus-panel-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        store
            .begin("op1", PERSON, "<script>alert(1)</script> & close it")
            .unwrap();
        store
            .learning_observe(PERSON, "k", "Inspect <first>.", "op1", 1, 5)
            .unwrap();
        store
            .memory_add(
                "m1",
                "peer:x",
                "preference",
                "language",
                "Answers in \"Spanish\".",
                "caller: x",
                None,
                None,
                6,
            )
            .unwrap();
        let taken = snapshot(&store, &dir, 10);
        assert_eq!(taken["waiting"]["learning"].as_array().unwrap().len(), 1);
        assert_eq!(taken["agents"][0]["agent"], "desktop");
        assert_eq!(
            taken["memory"][0]["owner"], "peer:x",
            "the person sees every caller's"
        );
        let page = html(&taken);
        assert!(page.contains("Waiting for you (1)"), "{page}");
        assert!(page.contains("<code>motus learning approve 1</code>"));
        assert!(page.contains("Inspect &lt;first&gt;."));
        assert!(
            page.contains("&lt;script&gt;alert(1)&lt;/script&gt; &amp; close it")
                && !page.contains("<script>")
        );
        assert!(page.contains("Answers in &quot;Spanish&quot;."));
        assert!(
            page.contains("<p class=\"none\">none</p>"),
            "an empty view says so"
        );
        assert_eq!(
            cell(&json!("x".repeat(300))).len(),
            243,
            "a long text is cut and says so"
        );
    }
}
