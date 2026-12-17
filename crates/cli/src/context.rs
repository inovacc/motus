//! `motus aicontext` and `motus cmdtree`: the command tree described for an AI assistant, as
//! Markdown or JSON, and drawn as a tree. Both walk the same `Cli::command()` that
//! `commands::markdown()` walks, so what they list is what the program parses. The field names
//! of the JSON are those of the other tools' `aicontext` and `cmdtree` commands.

use std::fmt::Write as _;

use clap::{Arg, ArgAction, Command as Node, CommandFactory as _};
use serde_json::{Map, Value};

use crate::commands::Cli;

const MIDDLE: &str = "+-- ";
const LAST: &str = "\\-- ";
const INDENT: &str = "|   ";
const SPACE: &str = "    ";
/// The longest description of the brief tree, the column its comments start at, and the width
/// the options of the verbose tree are aligned to.
const MAX_DESC: usize = 40;
const COMMENT_COL: usize = 45;
const FLAG_COL: usize = 26;

/// One option or positional argument, as the two commands show it.
struct Flag {
    name: String,
    shorthand: String,
    kind: &'static str,
    default: String,
    description: String,
    positional: bool,
}

fn flag(arg: &Arg) -> Flag {
    let takes_no_value = matches!(
        arg.get_action(),
        ArgAction::SetTrue | ArgAction::SetFalse | ArgAction::Count
    );
    let mut default = arg
        .get_default_values()
        .iter()
        .map(|v| v.to_string_lossy().into_owned())
        .collect::<Vec<_>>()
        .join(",");
    if default.is_empty() {
        // What a flag that takes no value is when it is not given.
        default = match arg.get_action() {
            ArgAction::SetTrue => "false".into(),
            ArgAction::SetFalse => "true".into(),
            ArgAction::Count => "0".into(),
            _ => default,
        };
    }
    Flag {
        name: arg
            .get_long()
            .map_or_else(|| arg.get_id().to_string(), str::to_string),
        shorthand: arg.get_short().map(String::from).unwrap_or_default(),
        kind: if takes_no_value { "bool" } else { "string" },
        default,
        description: arg.get_help().map(ToString::to_string).unwrap_or_default(),
        positional: arg.is_positional(),
    }
}

/// The same arguments `commands::markdown()` lists: all but help and version.
fn listed(node: &Node) -> impl Iterator<Item = &Arg> {
    node.get_arguments()
        .filter(|a| !matches!(a.get_id().as_str(), "help" | "version"))
}

fn local_flags(node: &Node) -> Vec<Flag> {
    listed(node)
        .filter(|a| !a.is_global_set())
        .map(flag)
        .collect()
}

fn global_flags(node: &Node) -> Vec<Flag> {
    listed(node)
        .filter(|a| a.is_global_set())
        .map(flag)
        .collect()
}

fn children(node: &Node, with_hidden: bool) -> Vec<&Node> {
    node.get_subcommands()
        .filter(|c| with_hidden || !c.is_hide_set())
        .collect()
}

/// The usage line in the cobra style: `motus <path> <positionals> [flags] [command]`.
fn usage(node: &Node, path: &str, with_hidden: bool) -> String {
    let mut line = path.to_string();
    for arg in listed(node).filter(|a| a.is_positional()) {
        let many = if matches!(arg.get_action(), ArgAction::Append) {
            "..."
        } else {
            ""
        };
        let id = arg.get_id();
        if arg.is_required_set() {
            let _ = write!(line, " <{id}>{many}");
        } else {
            let _ = write!(line, " [{id}]{many}");
        }
    }
    if listed(node).any(|a| !a.is_positional()) {
        line.push_str(" [flags]");
    }
    if !children(node, with_hidden).is_empty() {
        line.push_str(" [command]");
    }
    line
}

fn about(node: &Node) -> String {
    node.get_about()
        .map(ToString::to_string)
        .unwrap_or_default()
}

fn long_about(node: &Node) -> String {
    node.get_long_about()
        .map(ToString::to_string)
        .unwrap_or_default()
}

// ---------------------------------------------------------------- aicontext

fn flag_json(f: &Flag, global: bool) -> Value {
    let mut m = Map::new();
    m.insert("name".into(), f.name.clone().into());
    if !f.shorthand.is_empty() {
        m.insert("shorthand".into(), f.shorthand.clone().into());
    }
    m.insert("type".into(), f.kind.into());
    m.insert("default".into(), f.default.clone().into());
    m.insert("description".into(), f.description.clone().into());
    if global {
        m.insert("global".into(), true.into());
    }
    // A positional argument is given by its place, never as `--name` (BUG-212).
    if f.positional {
        m.insert("positional".into(), true.into());
    }
    Value::Object(m)
}

fn ai_command(node: &Node, path: &str) -> Value {
    let mut m = Map::new();
    m.insert("name".into(), node.get_name().into());
    m.insert("usage".into(), usage(node, path, false).into());
    m.insert("description".into(), about(node).into());
    let flags: Vec<Value> = local_flags(node)
        .iter()
        .map(|f| flag_json(f, false))
        .collect();
    if !flags.is_empty() {
        m.insert("flags".into(), flags.into());
    }
    let subs: Vec<Value> = children(node, false)
        .into_iter()
        .map(|c| ai_command(c, &format!("{path} {}", c.get_name())))
        .collect();
    if !subs.is_empty() {
        m.insert("subcommands".into(), subs.into());
    }
    Value::Object(m)
}

fn default_note(f: &Flag) -> String {
    if f.default.is_empty() || f.default == "false" || f.default == "0" {
        String::new()
    } else {
        format!(" (default: {})", f.default)
    }
}

fn flag_label(f: &Flag) -> String {
    if f.positional {
        format!("`<{}>`", f.name)
    } else if f.shorthand.is_empty() {
        format!("`--{}`", f.name)
    } else {
        format!("`--{}`, `-{}`", f.name, f.shorthand)
    }
}

fn ai_markdown_commands(out: &mut String, nodes: &[&Node], parent: &str, nested: bool) {
    for c in nodes {
        let path = format!("{parent} {}", c.get_name());
        let heading = if nested { "####" } else { "###" };
        let shown = path.strip_prefix(&format!("{} ", Cli::command().get_name()));
        let _ = write!(out, "{heading} {}\n\n", shown.unwrap_or(&path));
        let _ = write!(out, "Usage: `{}`\n\n", usage(c, &path, false));
        let _ = write!(out, "{}\n\n", about(c));
        let flags = local_flags(c);
        if !flags.is_empty() {
            out.push_str("Flags:\n");
            for f in &flags {
                let _ = writeln!(
                    out,
                    "- {} - {}{}",
                    flag_label(f),
                    f.description,
                    default_note(f)
                );
            }
            out.push('\n');
        }
        ai_markdown_commands(out, &children(c, false), &path, true);
    }
}

fn ai_compact_commands(out: &mut String, nodes: &[&Node], parent: &str) {
    for c in nodes {
        let path = format!("{parent} {}", c.get_name());
        let _ = write!(out, "- `{path}` - {}", about(c));
        let names: Vec<String> = local_flags(c)
            .iter()
            .map(|f| format!("`{}`", flag_name(f)))
            .collect();
        if !names.is_empty() {
            let _ = write!(out, " [{}]", names.join(", "));
        }
        out.push('\n');
        ai_compact_commands(out, &children(c, false), &path);
    }
}

fn flag_name(f: &Flag) -> String {
    if f.positional {
        format!("<{}>", f.name)
    } else {
        format!("--{}", f.name)
    }
}

/// The text of `motus aicontext`: Markdown, shorter Markdown, or JSON.
pub fn aicontext(json: bool, compact: bool) -> String {
    let root = Cli::command();
    let name = root.get_name().to_string();
    let globals = global_flags(&root);
    let top = children(&root, false);
    if json {
        let mut m = Map::new();
        m.insert("tool".into(), name.clone().into());
        m.insert("version".into(), env!("CARGO_PKG_VERSION").into());
        m.insert("description".into(), about(&root).into());
        if !globals.is_empty() {
            let g: Vec<Value> = globals.iter().map(|f| flag_json(f, true)).collect();
            m.insert("global_flags".into(), g.into());
        }
        let commands: Vec<Value> = top
            .iter()
            .map(|c| ai_command(c, &format!("{name} {}", c.get_name())))
            .collect();
        m.insert("commands".into(), commands.into());
        let mut text = serde_json::to_string_pretty(&Value::Object(m)).unwrap_or_default();
        text.push('\n');
        return text;
    }
    let mut out = String::new();
    if compact {
        let _ = write!(out, "# {name} - {}\n\n", about(&root));
        if !globals.is_empty() {
            let parts: Vec<String> = globals
                .iter()
                .map(|f| format!("`{}` {}", flag_name(f), f.description))
                .collect();
            let _ = write!(out, "**Global:** {}\n\n", parts.join(", "));
        }
        ai_compact_commands(&mut out, &top, &name);
        return out;
    }
    let _ = write!(out, "# {name} - AI Context\n\n## Overview\n\n");
    let _ = write!(out, "{}\n\n", about(&root));
    if !globals.is_empty() {
        out.push_str("## Global Flags\n\nThese flags apply to all commands:\n\n");
        for f in &globals {
            let _ = writeln!(
                out,
                "- {} - {}{}",
                flag_label(f),
                f.description,
                default_note(f)
            );
        }
        out.push('\n');
    }
    out.push_str("## Commands\n\n");
    ai_markdown_commands(&mut out, &top, &name, false);
    out
}

// ------------------------------------------------------------------ cmdtree

fn detail(node: &Node, path: &str) -> Value {
    let mut m = Map::new();
    m.insert("name".into(), node.get_name().into());
    m.insert("use".into(), usage(node, path, true).into());
    m.insert("short".into(), about(node).into());
    let long = long_about(node);
    if !long.is_empty() {
        m.insert("long".into(), long.into());
    }
    let flags: Vec<Value> = local_flags(node)
        .iter()
        .map(|f| flag_json(f, false))
        .collect();
    if !flags.is_empty() {
        m.insert("flags".into(), flags.into());
    }
    let globals: Vec<Value> = global_flags(node)
        .iter()
        .map(|f| flag_json(f, false))
        .collect();
    if !globals.is_empty() {
        m.insert("global_flags".into(), globals.into());
    }
    let subs: Vec<Value> = children(node, true)
        .into_iter()
        .map(|c| detail(c, &format!("{path} {}", c.get_name())))
        .collect();
    if !subs.is_empty() {
        m.insert("commands".into(), subs.into());
    }
    Value::Object(m)
}

fn print_flag(out: &mut String, prefix: &str, f: &Flag) {
    let mut label = if f.positional {
        format!("    <{}>", f.name)
    } else if f.shorthand.is_empty() {
        format!("    --{}", f.name)
    } else {
        format!("-{}, --{}", f.shorthand, f.name)
    };
    if f.kind != "bool" {
        label.push(' ');
        label.push_str(f.kind);
    }
    let pad = FLAG_COL.saturating_sub(label.chars().count()).max(2);
    let _ = writeln!(out, "{prefix}{label}{}{}", " ".repeat(pad), f.description);
}

fn description(node: &Node) -> String {
    let long = long_about(node);
    if long.is_empty() { about(node) } else { long }
}

fn global_block(out: &mut String, root: &Node, title: &str) {
    let globals = global_flags(root);
    if globals.is_empty() {
        return;
    }
    let _ = writeln!(out, "{INDENT}");
    let _ = writeln!(out, "{INDENT}{title}:");
    for f in &globals {
        print_flag(out, &format!("{INDENT}  "), f);
    }
    let _ = writeln!(out, "{INDENT}");
}

fn brief_tree(out: &mut String, nodes: &[&Node], prefix: &str) {
    for (i, c) in nodes.iter().enumerate() {
        let last = i + 1 == nodes.len();
        let connector = if last { LAST } else { MIDDLE };
        let mut desc = about(c);
        if desc.is_empty() {
            desc = long_about(c);
        }
        if desc.chars().count() > MAX_DESC {
            desc = desc.chars().take(MAX_DESC - 3).collect::<String>() + "...";
        }
        let part = format!("{prefix}{connector}{}", c.get_name());
        let pad = COMMENT_COL.saturating_sub(part.chars().count()).max(2);
        let _ = writeln!(out, "{part}{}# {desc}", " ".repeat(pad));
        let next = format!("{prefix}{}", if last { SPACE } else { INDENT });
        brief_tree(out, &children(c, true), &next);
    }
}

fn verbose_tree(out: &mut String, nodes: &[&Node], prefix: &str, parent: &str) {
    for (i, c) in nodes.iter().enumerate() {
        let last = i + 1 == nodes.len();
        let connector = if last { LAST } else { MIDDLE };
        let path = format!("{parent} {}", c.get_name());
        let _ = writeln!(out, "{prefix}{connector}{}", c.get_name());
        let inner = format!("{prefix}{}", if last { SPACE } else { INDENT });
        let _ = writeln!(out, "{inner}Usage: {}", usage(c, &path, true));
        let desc = description(c);
        if !desc.is_empty() {
            let _ = writeln!(out, "{inner}Description: {desc}");
        }
        let flags = local_flags(c);
        if !flags.is_empty() {
            let _ = writeln!(out, "{inner}");
            let _ = writeln!(out, "{inner}Flags:");
            for f in &flags {
                print_flag(out, &format!("{inner}  "), f);
            }
        }
        let _ = writeln!(out, "{inner}");
        verbose_tree(out, &children(c, true), &inner, &path);
    }
}

/// The node called `name`: the root, a path from it (`build target list`), or the shallowest
/// command with that name or alias. Returns its path too.
fn find<'a>(root: &'a Node, name: &str) -> Option<(String, &'a Node)> {
    let tool = root.get_name().to_string();
    let words: Vec<&str> = name.split_whitespace().collect();
    let named = |c: &Node, w: &str| c.get_name() == w || c.get_all_aliases().any(|a| a == w);
    if words.len() > 1 {
        let mut node = root;
        let mut path = tool;
        let skip = usize::from(words[0] == root.get_name());
        for w in &words[skip..] {
            node = node.get_subcommands().find(|c| named(c, w))?;
            path = format!("{path} {}", node.get_name());
        }
        return Some((path, node));
    }
    let word = *words.first()?;
    if root.get_name() == word {
        return Some((tool, root));
    }
    let mut level = vec![(tool, root)];
    while !level.is_empty() {
        let mut next = Vec::new();
        for (path, node) in &level {
            for c in node.get_subcommands() {
                let p = format!("{path} {}", c.get_name());
                if named(c, word) {
                    return Some((p, c));
                }
                next.push((p, c));
            }
        }
        level = next;
    }
    None
}

fn single_text(node: &Node, path: &str) -> String {
    let mut out = String::new();
    let _ = write!(
        out,
        "# {}\n\nUsage: {}\n\n",
        node.get_name(),
        usage(node, path, true)
    );
    let desc = description(node);
    if !desc.is_empty() {
        let _ = write!(out, "Description: {desc}\n\n");
    }
    for (title, flags) in [
        ("Flags", local_flags(node)),
        ("Global Flags", global_flags(node)),
    ] {
        if !flags.is_empty() {
            let _ = writeln!(out, "{title}:");
            for f in &flags {
                print_flag(&mut out, "  ", f);
            }
            out.push('\n');
        }
    }
    let subs = children(node, true);
    if !subs.is_empty() {
        out.push_str("Subcommands:\n");
        for c in subs {
            let _ = writeln!(out, "  {} - {}", c.get_name(), about(c));
        }
    }
    out
}

/// The text of `motus cmdtree`. An unknown `--command` is an error naming the known ones.
pub fn cmdtree(json: bool, brief: bool, command: Option<&str>) -> Result<String, String> {
    let root = Cli::command();
    let name = root.get_name().to_string();
    let (path, node) = match command {
        None => (name.clone(), &root),
        Some(wanted) => find(&root, wanted).ok_or_else(|| {
            let known: Vec<&str> = children(&root, true).iter().map(|c| c.get_name()).collect();
            format!(
                "command not found: {wanted}; the commands are: {}",
                known.join(", ")
            )
        })?,
    };
    if json {
        let mut text = serde_json::to_string_pretty(&detail(node, &path)).unwrap_or_default();
        text.push('\n');
        return Ok(text);
    }
    if command.is_some() {
        return Ok(single_text(node, &path));
    }
    let mut out = String::from("# Command Tree\n\n```\n");
    let _ = writeln!(out, "{name}");
    let top = children(&root, true);
    if brief {
        global_block(&mut out, &root, "Global flags");
        brief_tree(&mut out, &top, "");
    } else {
        global_block(&mut out, &root, "Global Flags");
        verbose_tree(&mut out, &top, "", &name);
    }
    out.push_str("```\n");
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every command path `docs/COMMANDS.md` has a section for, read from `markdown()` itself.
    fn runnable_paths() -> Vec<String> {
        crate::commands::markdown()
            .lines()
            .filter_map(|l| l.strip_prefix("## `")?.strip_suffix('`'))
            .map(str::to_string)
            .collect()
    }

    /// Every path of a node of the JSON, `motus a b`, walking `key` for the children.
    fn json_paths(node: &Value, key: &str, path: &str, into: &mut Vec<String>) {
        into.push(path.to_string());
        for child in node[key].as_array().into_iter().flatten() {
            let name = child["name"].as_str().expect("a command has a name");
            json_paths(child, key, &format!("{path} {name}"), into);
        }
    }

    #[test]
    fn the_page_has_runnable_commands_to_check() {
        let paths = runnable_paths();
        assert!(paths.len() > 20, "{paths:?}");
        assert!(paths.contains(&"motus build target list".to_string()));
    }

    #[test]
    fn every_runnable_command_is_in_the_aicontext_json_and_the_cmdtree_json() {
        let ai: Value = serde_json::from_str(&aicontext(true, false)).expect("aicontext is JSON");
        let mut in_ai = Vec::new();
        for c in ai["commands"].as_array().expect("commands") {
            let name = c["name"].as_str().expect("name");
            json_paths(c, "subcommands", &format!("motus {name}"), &mut in_ai);
        }
        let tree: Value =
            serde_json::from_str(&cmdtree(true, false, None).unwrap()).expect("cmdtree is JSON");
        let mut in_tree = Vec::new();
        json_paths(&tree, "commands", "motus", &mut in_tree);
        for path in runnable_paths() {
            // The root runs (as `motus run` does) but is not one of aicontext's commands.
            if path != "motus" {
                assert!(in_ai.contains(&path), "aicontext misses `{path}`");
            }
            assert!(in_tree.contains(&path), "cmdtree misses `{path}`");
        }
    }

    /// Codex on #328: every option of every command reaches the aicontext JSON, by its long
    /// name or, for a positional, its id.
    #[test]
    fn every_option_of_every_command_is_in_the_aicontext_json() {
        fn walk(command: &clap::Command, node: &Value, path: &str) {
            let names: Vec<&str> = node["flags"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|f| f["name"].as_str())
                .collect();
            for arg in command
                .get_arguments()
                .filter(|a| !matches!(a.get_id().as_str(), "help" | "version"))
            {
                let name = arg
                    .get_long()
                    .map_or_else(|| arg.get_id().to_string(), str::to_string);
                assert!(
                    names.contains(&name.as_str()),
                    "`{path}` misses `{name}` in {names:?}"
                );
            }
            for child in command.get_subcommands().filter(|c| !c.is_hide_set()) {
                let found = node["subcommands"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .find(|n| n["name"] == child.get_name())
                    .unwrap_or_else(|| panic!("`{path}` misses `{}`", child.get_name()));
                walk(child, found, &format!("{path} {}", child.get_name()));
            }
        }
        let ai: Value = serde_json::from_str(&aicontext(true, false)).unwrap();
        let root = crate::commands::Cli::command();
        for command in root.get_subcommands().filter(|c| !c.is_hide_set()) {
            let node = ai["commands"]
                .as_array()
                .unwrap()
                .iter()
                .find(|n| n["name"] == command.get_name())
                .unwrap_or_else(|| panic!("aicontext misses `{}`", command.get_name()));
            walk(command, node, &format!("motus {}", command.get_name()));
        }
    }

    /// An empty or blank --command names no command.
    #[test]
    fn an_empty_command_name_is_refused() {
        for blank in ["", "   "] {
            assert!(cmdtree(false, false, Some(blank)).is_err(), "{blank:?}");
            assert!(cmdtree(true, false, Some(blank)).is_err(), "{blank:?}");
        }
    }

    /// BUG-213: every argument and option of every command says what it takes; an empty one
    /// leaves the reader of `--help`, `aicontext` and COMMANDS.md guessing; hidden ones too, since
    /// both pages list them.
    #[test]
    fn every_argument_of_every_command_has_a_description() {
        fn walk(cmd: &clap::Command, path: &str, empty: &mut Vec<String>) {
            for arg in cmd.get_arguments() {
                let id = arg.get_id().as_str();
                if matches!(id, "help" | "version") {
                    continue;
                }
                if arg
                    .get_help()
                    .is_none_or(|h| h.to_string().trim().is_empty())
                {
                    empty.push(format!("{path} {id}"));
                }
            }
            for sub in cmd.get_subcommands() {
                walk(sub, &format!("{path} {}", sub.get_name()), empty);
            }
        }
        let mut empty = Vec::new();
        walk(&crate::commands::Cli::command(), "motus", &mut empty);
        assert!(empty.is_empty(), "no description: {empty:?}");
    }

    /// BUG-212: a positional argument is marked, a flag is not, and `global_flags` appears only
    /// when a global flag exists (Motus has none), as the help of `--json` says.
    #[test]
    fn a_positional_argument_is_marked_and_global_flags_only_when_there_are_any() {
        let ai: Value = serde_json::from_str(&aicontext(true, false)).unwrap();
        let run = ai["commands"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["name"] == "do")
            .expect("do");
        let flag = |name: &str| {
            run["flags"]
                .as_array()
                .unwrap()
                .iter()
                .find(|f| f["name"] == name)
                .cloned()
                .unwrap_or_else(|| panic!("{name}"))
        };
        assert_eq!(flag("objective")["positional"], true);
        assert!(flag("read-only").get("positional").is_none());
        let globals = crate::commands::Cli::command()
            .get_arguments()
            .any(|a| a.is_global_set());
        assert_eq!(ai.get("global_flags").is_some(), globals);
    }

    #[test]
    fn the_aicontext_json_has_the_keys_and_every_command_has_the_three_fields() {
        let ai: Value = serde_json::from_str(&aicontext(true, false)).unwrap();
        for key in ["tool", "version", "description", "commands"] {
            assert!(ai.get(key).is_some(), "missing key {key}");
        }
        assert_eq!(ai["tool"], "motus");
        assert_eq!(ai["version"], env!("CARGO_PKG_VERSION"));
        fn walk(c: &Value, seen: &mut usize) {
            for key in ["name", "usage", "description"] {
                assert!(
                    c[key].as_str().is_some_and(|s| !s.is_empty()),
                    "{c} has no {key}"
                );
            }
            for f in c["flags"].as_array().into_iter().flatten() {
                assert!(f["name"].is_string() && f["type"].is_string());
                assert!(f["default"].is_string() && f["description"].is_string());
            }
            *seen += 1;
            for s in c["subcommands"].as_array().into_iter().flatten() {
                walk(s, seen);
            }
        }
        let mut seen = 0;
        for c in ai["commands"].as_array().unwrap() {
            walk(c, &mut seen);
        }
        assert!(seen > 20);
        let doc = ai["commands"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["name"] == "do")
            .expect("do");
        let flag = doc["flags"]
            .as_array()
            .unwrap()
            .iter()
            .find(|f| f["name"] == "read-only")
            .expect("--read-only");
        assert_eq!(
            (flag["type"].as_str(), flag["default"].as_str()),
            (Some("bool"), Some("false"))
        );
        assert!(
            doc["usage"]
                .as_str()
                .unwrap()
                .starts_with("motus do <objective>")
        );
    }

    #[test]
    fn cmdtree_command_gives_only_that_subtree_and_an_unknown_name_lists_the_known_ones() {
        let one: Value =
            serde_json::from_str(&cmdtree(true, false, Some("do")).unwrap()).expect("JSON");
        assert_eq!(one["name"], "do");
        assert!(one.get("commands").is_none(), "do has no subcommands");
        let text = cmdtree(false, false, Some("do")).unwrap();
        assert!(
            text.starts_with("# do\n\nUsage: motus do <objective>"),
            "{text}"
        );
        assert!(!text.contains("# Command Tree"));
        let group: Value =
            serde_json::from_str(&cmdtree(true, false, Some("build target")).unwrap()).unwrap();
        assert_eq!(group["name"], "target");
        assert_eq!(group["use"], "motus build target [command]");
        let error = cmdtree(false, false, Some("nothing")).unwrap_err();
        assert!(error.contains("command not found: nothing"), "{error}");
        for known in [
            "do",
            "run",
            "status",
            "build",
            "commands",
            "aicontext",
            "cmdtree",
        ] {
            assert!(error.contains(known), "{error} lacks {known}");
        }
    }

    #[test]
    fn the_tree_is_drawn_with_the_ascii_connectors_and_ends_on_a_last_connector() {
        for brief in [true, false] {
            let text = cmdtree(false, brief, None).unwrap();
            assert!(text.starts_with("# Command Tree\n\n```\nmotus\n"), "{text}");
            assert!(text.ends_with("```\n"));
            let top: Vec<&str> = text
                .lines()
                .filter(|l| l.starts_with(MIDDLE) || l.starts_with(LAST))
                .collect();
            assert!(top.len() > 20);
            let (last, rest) = top.split_last().unwrap();
            assert!(last.starts_with("\\-- "), "last child: {last}");
            assert!(rest.iter().all(|l| l.starts_with("+-- ")));
            // A group draws its children under a `|   ` or four-space prefix.
            assert!(
                text.lines().any(|l| l.starts_with("|   +-- ")),
                "no nested connector"
            );
        }
        let brief = cmdtree(false, true, None).unwrap();
        assert!(
            brief
                .lines()
                .any(|l| l.starts_with("+-- do ") && l.contains("# "))
        );
    }

    #[test]
    fn the_markdown_has_a_section_per_command() {
        let page = aicontext(false, false);
        assert!(page.starts_with("# motus - AI Context\n"));
        assert!(page.contains("\n### do\n\nUsage: `motus do <objective> [flags]`"));
        assert!(page.contains("\n#### build target list\n"));
        let compact = aicontext(false, true);
        assert!(compact.contains("- `motus do` - "));
        assert!(compact.contains("- `motus build target list` - "));
    }
}
