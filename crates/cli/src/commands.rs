//! The command tree of `motus`, and the page that lists it (`docs/COMMANDS.md`), written from
//! the tree itself so the page cannot say something the program does not do.

use std::ffi::OsString;

use clap::{Args, CommandFactory, Parser, Subcommand};

/// Windows desktop automation for AI agents, with the person's own input always first.
#[derive(Debug, Parser)]
#[command(name = "motus", version, disable_help_subcommand = true)]
pub struct Cli {
    #[command(subcommand)]
    pub command: Command,
}

#[derive(Debug, Subcommand)]
pub enum Command {
    /// Serve the MCP tools on 127.0.0.1 until Ctrl+C or Quit in the tray menu.
    Run {
        /// Run without the notification-area icon and its menu.
        #[arg(long)]
        no_tray: bool,
    },
    /// Say whether a Motus server listens on the configured port; exit code 0 yes, 1 no.
    Status,
    /// Check what Motus needs from this Windows session.
    Doctor,
    /// Show the configuration in effect and where it lives.
    Config,
    /// The MCP server for one client, and its registration.
    #[command(subcommand)]
    Mcp(Mcp),
    /// Run Cargo under the build governor: jobs capped, target directory under one root, one record per run.
    Build(BuildArgs),
    /// Print this program's commands as the Markdown of docs/COMMANDS.md.
    Commands,
}

/// `motus build [--jobs N] <cargo arguments...>`.
#[derive(Debug, Args)]
pub struct BuildArgs {
    /// Ask for at most N compile jobs; the lower of N and the cap (jobs in build.toml) is used. Give it before the Cargo arguments, which are passed untouched.
    #[arg(long, value_name = "N")]
    pub jobs: Option<u32>,
    /// The Cargo arguments. A first word that is not a flag is the Cargo command (test, check, clippy); a flag first, or nothing, means the command is build (--release runs cargo build --release).
    #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
    pub cargo_args: Vec<OsString>,
}

#[derive(Debug, Subcommand)]
pub enum Mcp {
    /// Serve the MCP tools over stdin and stdout to the process that started this one.
    Stdio,
    /// Register the endpoint with Claude Code; the token is never printed.
    Setup,
}

/// The page `docs/COMMANDS.md`: one section per command that can be run, in the order of the
/// tree, with its options.
pub fn markdown() -> String {
    let mut page = String::from(
        "# Motus commands\n\n\
         Written by `motus commands` from the program's own command tree; a test fails when this\n\
         page and the tree differ. To change it, change the command and run\n\
         `cargo run -p cli -- commands` into this file.\n",
    );
    let root = Cli::command();
    section(&mut page, &root, root.get_name());
    page
}

fn section(page: &mut String, command: &clap::Command, path: &str) {
    let children: Vec<&clap::Command> = command.get_subcommands().collect();
    if children.is_empty() {
        page.push_str(&format!("\n## `{path}`\n\n"));
        if let Some(about) = command.get_about() {
            page.push_str(&format!("{about}\n"));
        }
        let options: Vec<&clap::Arg> = command
            .get_arguments()
            .filter(|a| !matches!(a.get_id().as_str(), "help" | "version"))
            .collect();
        if !options.is_empty() {
            page.push_str("\n| Option | What it does |\n|---|---|\n");
            for option in options {
                let name = match option.get_long() {
                    Some(long) => format!("--{long}"),
                    None => format!("<{}>", option.get_id()),
                };
                let help = option
                    .get_help()
                    .map(ToString::to_string)
                    .unwrap_or_default();
                page.push_str(&format!("| `{name}` | {help} |\n"));
            }
        }
        return;
    }
    for child in children {
        section(page, child, &format!("{path} {}", child.get_name()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_tree_is_well_formed() {
        Cli::command().debug_assert();
    }

    #[test]
    fn every_command_of_today_parses() {
        for line in [
            "motus run",
            "motus run --no-tray",
            "motus status",
            "motus doctor",
            "motus config",
            "motus mcp stdio",
            "motus mcp setup",
            "motus build",
            "motus build --release",
            "motus build --jobs 2 test -p x",
            "motus commands",
        ] {
            assert!(
                Cli::try_parse_from(line.split(' ')).is_ok(),
                "does not parse: {line}"
            );
        }
        assert!(Cli::try_parse_from(["motus", "mcp"]).is_err());
        assert!(Cli::try_parse_from(["motus", "nothing"]).is_err());
    }

    #[test]
    fn the_page_has_a_section_per_runnable_command() {
        let page = markdown();
        for heading in [
            "## `motus run`",
            "## `motus status`",
            "## `motus doctor`",
            "## `motus config`",
            "## `motus mcp stdio`",
            "## `motus mcp setup`",
            "## `motus build`",
            "## `motus commands`",
        ] {
            assert!(page.contains(heading), "missing: {heading}");
        }
        // A group is not a command to run: it has no section of its own.
        assert!(!page.contains("## `motus mcp`\n"));
        assert!(page.contains("| `--no-tray` |"));
        assert!(page.contains("| `--jobs` |"));
    }

    /// Everything after the first Cargo word belongs to Cargo, motus's own flags included.
    #[test]
    fn the_cargo_arguments_are_taken_whole() {
        let args = |line: &str| match Cli::try_parse_from(line.split(' ')).unwrap().command {
            Command::Build(b) => (
                b.jobs,
                b.cargo_args
                    .iter()
                    .map(|a| a.to_string_lossy().into_owned())
                    .collect::<Vec<_>>(),
            ),
            other => panic!("not a build: {other:?}"),
        };
        assert_eq!(args("motus build"), (None, vec![]));
        assert_eq!(
            args("motus build --release"),
            (None, vec!["--release".into()])
        );
        assert_eq!(
            args("motus build --jobs 2 test -p x"),
            (Some(2), vec!["test".into(), "-p".into(), "x".into()])
        );
        assert_eq!(
            args("motus build test --jobs 9 -- --nocapture"),
            (
                None,
                vec![
                    "test".into(),
                    "--jobs".into(),
                    "9".into(),
                    "--".into(),
                    "--nocapture".into()
                ]
            ),
            "a --jobs after the Cargo command is Cargo's"
        );
        assert_eq!(
            args("motus build -p x --features a"),
            (
                None,
                vec!["-p".into(), "x".into(), "--features".into(), "a".into()]
            )
        );
    }

    /// The committed page is the program's own output.
    #[test]
    fn docs_commands_md_is_what_the_program_prints() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../docs/COMMANDS.md");
        let committed = std::fs::read_to_string(path).expect("docs/COMMANDS.md is missing");
        assert_eq!(
            // Only the line endings a checkout may change are forgiven.
            committed.replace("\r\n", "\n"),
            markdown(),
            "docs/COMMANDS.md differs from `motus commands`"
        );
    }
}
