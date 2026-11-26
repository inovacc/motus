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

/// `motus build [--jobs N] <cargo arguments...>`, and the governor's own commands `motus build
/// target ...` and `motus build doctor`.
///
/// The shape: the passthrough is the command itself (a trailing variable argument), and `target`
/// and `doctor` are subcommands that win when they are the first word. `args_conflicts_with_
/// subcommands` keeps the two apart, so `motus build --jobs 2 target list` is an error rather than
/// a guess. The price: a Cargo command literally named `target` or `doctor` cannot be reached
/// through `motus build`.
#[derive(Debug, Args)]
#[command(
    args_conflicts_with_subcommands = true,
    subcommand_precedence_over_arg = true,
    disable_help_subcommand = true
)]
pub struct BuildArgs {
    #[command(subcommand)]
    pub action: Option<BuildAction>,
    /// Ask for at most N compile jobs; the lower of N and the cap (jobs in build.toml) is used. Give it before the Cargo arguments, which are passed untouched.
    #[arg(long, value_name = "N")]
    pub jobs: Option<u32>,
    /// The Cargo arguments. A first word that is not a flag is the Cargo command (test, check, clippy); a flag first, or nothing, means the command is build (--release runs cargo build --release). The words target and doctor first are the governor's own commands, so a Cargo command with either name cannot be given here.
    #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
    pub cargo_args: Vec<OsString>,
}

#[derive(Debug, Subcommand)]
pub enum BuildAction {
    /// The managed target directories under the governor's root.
    #[command(subcommand)]
    Target(TargetAction),
    /// Check what the governor needs: real Cargo, root, free space, sccache, settings; exit code 0 when no check failed, 1 otherwise.
    Doctor,
}

#[derive(Debug, Subcommand)]
pub enum TargetAction {
    /// List the managed target directories (workspace, size, last used); directories without a valid marker are listed apart as not managed.
    List,
    /// Show which managed target directories would be deleted and, with --delete, delete them: never anything without Motus's marker, a link, or the current workspace's own.
    Clean(CleanArgs),
    /// Totals: managed directories, size, free space on the root's volume, the last runs.
    Stats,
}

#[derive(Debug, Args)]
pub struct CleanArgs {
    /// Delete what was selected. Without it the command only prints what it would delete.
    #[arg(long, conflicts_with = "dry_run")]
    pub delete: bool,
    /// Print what would be deleted and delete nothing. This is what the command does unless --delete is given.
    #[arg(long)]
    pub dry_run: bool,
    /// Select managed directories not used for more than DAYS days. With neither this nor --max-total-gb nor --all, the limits of build.toml (max_age_days, max_total_gb) apply.
    #[arg(long, value_name = "DAYS", conflicts_with = "all")]
    pub older_than: Option<u64>,
    /// Select the least recently used managed directories until the managed ones fit in GB gigabytes.
    #[arg(long, value_name = "GB", conflicts_with = "all")]
    pub max_total_gb: Option<f64>,
    /// Select every managed directory, whatever its age or size (the current workspace's is still kept).
    #[arg(long)]
    pub all: bool,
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
    // A command with subcommands is also a command to run when it does not require one
    // (`motus build` runs Cargo, `motus build target list` is its sibling).
    if children.is_empty() || !command.is_subcommand_required_set() {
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
        if children.is_empty() {
            return;
        }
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
            "motus build target list",
            "motus build target stats",
            "motus build target clean",
            "motus build target clean --dry-run",
            "motus build target clean --older-than 30",
            "motus build target clean --all --dry-run",
            "motus build doctor",
            "motus commands",
        ] {
            assert!(
                Cli::try_parse_from(line.split(' ')).is_ok(),
                "does not parse: {line}"
            );
        }
        assert!(Cli::try_parse_from(["motus", "mcp"]).is_err());
        assert!(Cli::try_parse_from(["motus", "nothing"]).is_err());
        assert!(Cli::try_parse_from(["motus", "build", "target"]).is_err());
        assert!(Cli::try_parse_from(["motus", "build", "target", "nothing"]).is_err());
        assert!(
            Cli::try_parse_from([
                "motus",
                "build",
                "target",
                "clean",
                "--all",
                "--older-than",
                "3"
            ])
            .is_err(),
            "--all and a limit exclude each other"
        );
    }

    /// The governor's own commands are subcommands of `build`, and the passthrough is
    /// untouched around them: which of the two a line is, is decided by the first word.
    #[test]
    fn the_governors_commands_and_the_passthrough_do_not_mix() {
        let kind = |line: &str| -> String {
            match Cli::try_parse_from(line.split(' ')).unwrap().command {
                Command::Build(b) => match b.action {
                    Some(BuildAction::Doctor) => "doctor".into(),
                    Some(BuildAction::Target(TargetAction::List)) => "target list".into(),
                    Some(BuildAction::Target(TargetAction::Stats)) => "target stats".into(),
                    Some(BuildAction::Target(TargetAction::Clean(c))) => format!(
                        "target clean dry={} older={:?} all={}",
                        c.dry_run, c.older_than, c.all
                    ),
                    None => format!(
                        "cargo jobs={:?} {:?}",
                        b.jobs,
                        b.cargo_args
                            .iter()
                            .map(|a| a.to_string_lossy().into_owned())
                            .collect::<Vec<_>>()
                    ),
                },
                other => panic!("not a build: {other:?}"),
            }
        };
        assert_eq!(kind("motus build"), "cargo jobs=None []");
        assert_eq!(
            kind("motus build --release"),
            r#"cargo jobs=None ["--release"]"#
        );
        assert_eq!(
            kind("motus build test -p x"),
            r#"cargo jobs=None ["test", "-p", "x"]"#
        );
        assert_eq!(
            kind("motus build --jobs 2 check"),
            r#"cargo jobs=Some(2) ["check"]"#
        );
        assert_eq!(kind("motus build target list"), "target list");
        assert_eq!(kind("motus build target stats"), "target stats");
        assert_eq!(
            kind("motus build target clean --dry-run"),
            "target clean dry=true older=None all=false"
        );
        assert_eq!(
            kind("motus build target clean --older-than 30"),
            "target clean dry=false older=Some(30) all=false"
        );
        assert_eq!(kind("motus build doctor"), "doctor");
        // Not first: the words are Cargo's.
        assert_eq!(
            kind("motus build test doctor"),
            r#"cargo jobs=None ["test", "doctor"]"#
        );
        assert_eq!(
            kind("motus build run -- target list"),
            r#"cargo jobs=None ["run", "--", "target", "list"]"#
        );
        // A governor command is the first word: after a flag it is Cargo's word (Cargo then
        // answers that it has no such command).
        assert_eq!(
            kind("motus build --jobs 2 doctor"),
            r#"cargo jobs=Some(2) ["doctor"]"#
        );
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
            "## `motus build target list`",
            "## `motus build target clean`",
            "## `motus build target stats`",
            "## `motus build doctor`",
            "## `motus commands`",
        ] {
            assert!(page.contains(heading), "missing: {heading}");
        }
        // A group is not a command to run: it has no section of its own.
        assert!(!page.contains("## `motus mcp`\n"));
        assert!(!page.contains("## `motus build target`\n"));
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
