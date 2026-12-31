//! The command tree of `motus`, and the page that lists it (`docs/COMMANDS.md`), written from
//! the tree itself so the page cannot say something the program does not do.

use std::ffi::OsString;

use clap::{Args, CommandFactory, Parser, Subcommand};

/// Windows desktop automation for AI agents, with the person's own input always first. Start with
/// `motus do "<objective>"`: Motus's own agent carries it out, and no MCP connection is needed.
#[derive(Debug, Parser)]
#[command(name = "motus", version, disable_help_subcommand = true)]
pub struct Cli {
    /// Without a command: `run`, as a double click on the executable starts it.
    #[command(subcommand)]
    pub command: Option<Command>,
}

#[derive(Debug, Subcommand)]
pub enum Command {
    /// Give Motus an objective, here, without any other program. It answers when the objective ended.
    Do {
        /// What you want done, in your words. To keep a picture of a window, name its file in the objective: an absolute path on a fixed disk of this computer, ending in .png, of a file that does not exist yet
        objective: String,
        /// Motus may look and answer but changes nothing.
        #[arg(long)]
        read_only: bool,
        /// Only read, but may open web addresses and go back and forward in a browser window.
        #[arg(long)]
        browse: bool,
        /// With --read-only, may still open a link, a tab, a list item or a tree item to read what is behind it; each such click is marked in the report.
        #[arg(long)]
        navigate: bool,
        /// The clipboard holds a secret you put there (a password): a paste goes only into a password field.
        #[arg(long)]
        clipboard_secret: bool,
        /// A file whose text Motus puts on the clipboard for the objective to paste with ctrl+v, so a text longer than an objective may be is never typed into it; the text the clipboard held is put back after the run (an image or files on it are not).
        #[arg(long, value_name = "PATH")]
        paste_file: Option<std::path::PathBuf>,
        /// The route this objective's pictures of the screen are read by: anthropic/fast, medium, smart or max. Not given: [ai] vision_model, else [ai] model.
        #[arg(long, value_name = "ROUTE")]
        vision_route: Option<String>,
        /// The agent to carry it out, by name. Not given: Motus picks one.
        #[arg(long)]
        agent: Option<String>,
        /// How long, in milliseconds, the objective waits for the desktop when another program is using it (0 to 960000). Not given: 16 minutes.
        #[arg(long, value_name = "MS", value_parser = clap::value_parser!(u64).range(0..=960_000))]
        queue_ms: Option<u64>,
        /// The most tokens the objective may spend on the model, 1000 to 2000000. Not given: 200000.
        #[arg(long, value_name = "TOKENS", value_parser = clap::value_parser!(u64).range(1_000..=2_000_000))]
        max_tokens: Option<u64>,
        /// The most time the objective may take, in milliseconds, 1000 to 600000. Not given: 180000.
        #[arg(long, value_name = "MS", value_parser = clap::value_parser!(u64).range(1_000..=600_000))]
        timeout_ms: Option<u64>,
        /// The most requests to the model, 1 to 40. Not given: 24, or the chosen agent's own cap.
        #[arg(long, value_name = "STEPS", value_parser = clap::value_parser!(u32).range(1..=40))]
        max_steps: Option<u32>,
        /// Ahead of the objectives waiting for the desktop, behind an urgent one that came first; the one running is not cut. For when the person is waiting for the answer.
        #[arg(long)]
        urgent: bool,
        /// Run inside the job `motus queue join` gave: the objective does not wait in line again, and the desktop stays held for the next objective of the same job.
        #[arg(long, value_name = "JOB")]
        job: Option<String>,
        /// The operator's own words asking for this objective now, as they said them: it starts while they are at the computer, each act waits only for their hands to be off for 3 s, and the words are kept in its record. Only for an objective they asked for.
        #[arg(long, value_name = "WORDS")]
        operator_asked: Option<String>,
    },
    /// The line of applications for the desktop: join it for a task of several objectives, and leave it at the end so the next one starts.
    Queue {
        #[command(subcommand)]
        action: QueueAction,
    },
    /// Read the question in front, read-only, into today's quiz folder (quiz\<date>\<NNN>.md in the data folder). Motus never chooses or suggests an answer; `motus quiz answer` selects the option you name. Exit code 0 read, or no question on the page; 1 nothing written.
    Quiz {
        #[command(subcommand)]
        action: Option<QuizAction>,
    },
    /// Serve the MCP tools on 127.0.0.1 until Ctrl+C or Quit in the tray menu.
    // `serve` was its name before 0.1.0; kept until 2027-01-31 for a tray or a Run key that
    // still starts `motus serve` (docs/BACKLOG.md).
    #[command(alias = "serve")]
    Run {
        /// Run without the notification-area icon and its menu.
        #[arg(long)]
        no_tray: bool,
    },
    /// Say whether a Motus server listens on the configured port, its mode, and this program's version and file beside the running Motus's; exit code 0 yes, 1 no.
    Status,
    /// Check what Motus needs from this Windows session.
    Doctor,
    /// Whether a newer Motus is published; without --check, put it in place of this program and restart the running Motus from it. Exit code 0 up to date or updated, 1 a newer one exists (--check).
    Update {
        /// Only say whether a newer one exists; change nothing
        #[arg(long)]
        check: bool,
    },
    /// Quit the Motus that is running and start this program in its place, as after an update. Exit code 0 started, 1 the running Motus is too old to quit on request.
    Restart,
    /// Whether Motus starts when you sign in to Windows (the user's Run key, no administrator rights). Without an action, the state.
    Autostart {
        #[command(subcommand)]
        action: Option<AutostartAction>,
    },
    /// The keys pressed, shown near the bottom of the screen (on unless hidden here). Without an action, the state.
    Keycast {
        #[command(subcommand)]
        action: Option<KeycastCommand>,
    },
    /// The grid Motus names places by, shown over the window in front with the cell it acts in lit (off unless shown here). Without an action, the state.
    Grid {
        #[command(subcommand)]
        action: Option<SightCommand>,
    },
    /// The component Motus is about to act on, outlined just before each act (off unless shown here). Without an action, the state.
    Targets {
        #[command(subcommand)]
        action: Option<SightCommand>,
    },
    /// Show the configuration in effect and where it lives.
    Config,
    /// The debugger mode: whether Motus records its model calls (debug.record_prompts), where, and how many records there are.
    Debug {
        /// Write every record as JSON lines, oldest first, to this file (`-` for this output): the prompts in plain text, for fine-tuning
        #[arg(long)]
        export: Option<std::path::PathBuf>,
        /// What each recorded call sent, in characters by part (rules, tool definitions, the model's own words, the tools' answers) and the tokens it cost; then the totals. Counts only
        #[arg(long, conflicts_with = "export")]
        sizes: bool,
    },
    /// What the policy decided: refusals, your approvals, and calls that sent something out. Newest first.
    Trail {
        /// Only the decisions about this tool
        #[arg(long)]
        tool: Option<String>,
        /// Only the refusals
        #[arg(long)]
        denied: bool,
        /// How many lines
        #[arg(long, default_value_t = 30)]
        most: usize,
    },
    /// Every call Motus received: who asked, which tool, how it ended and how long it took; never what was typed or read. Oldest first
    Calls {
        #[command(subcommand)]
        action: Option<CallsAction>,
        /// Only the calls of this caller (as the list names it)
        #[arg(long)]
        caller: Option<String>,
        /// How many lines
        #[arg(long, default_value_t = 30)]
        most: usize,
        /// Keep printing each new call as it comes, until stopped (Ctrl+C)
        #[arg(long)]
        follow: bool,
    },
    /// Measure Motus's own stages on pictures made in memory: the cover, the text reading, the PNG encoding and the recorder's frame. Touches no window, reads nothing of the screen and needs no running Motus
    Measure {
        #[command(subcommand)]
        action: MeasureAction,
    },
    /// What callers asked to do above their autonomy level, bound to the exact argument payload, and your answer. Previews are encrypted locally and shown only on request. Without a word: the list.
    Approvals {
        #[command(subcommand)]
        action: Option<ApprovalAction>,
    },
    /// The skills in Motus's skills folder and whether you approved them. Without a word: the list.
    Skills {
        #[command(subcommand)]
        action: Option<SkillAction>,
    },
    /// Call one MCP tool of the running Motus, with the same gate and desktop turn as an MCP client. Without a name: the tools. Prints the report as JSON; exit code 0 answered, 1 refused or failed, 2 arguments that cannot be read.
    Tool {
        /// The tool, as listed by `motus tool`.
        name: Option<String>,
        /// Its arguments as one JSON object, as '{"x": 10, "y": 20}'. Not given: {}.
        arguments: Option<String>,
        /// Read the calls from standard input, one JSON object per line ({"tool": "...", "arguments": {...}}), and run them in this one process: a desktop turn taken by one call holds for the next ones and ends with the process. One JSON line per call.
        #[arg(long)]
        batch: bool,
        /// Write each image a call returns to this folder, as NNN-<tool>.png, and give its path in the report line.
        #[arg(long)]
        images: Option<std::path::PathBuf>,
    },
    /// The clipboard of the running Motus, as Get-Clipboard and Set-Clipboard: copy text from standard input or a file, read it, or paste it into a window with Ctrl+V. The text goes through no agent; copy and paste print counts, never the text. Exit code 0 done, 1 refused or failed, 2 input that cannot be read.
    Clipboard {
        #[command(subcommand)]
        action: ClipboardAction,
    },
    /// Your operations: the last 20. With show: one of them, step by step.
    Operations {
        #[command(subcommand)]
        action: Option<OperationsAction>,
    },
    /// Acquisitions of evidence that a requester sent: take up one that was paused.
    Acquisitions {
        #[command(subcommand)]
        action: AcquisitionsAction,
    },
    /// Write what Motus keeps as one page: what waits for you, operations, usage, schedule, learning, agents, skills, memory, applications, plans.
    Panel {
        /// Show the page once it is written.
        #[arg(long)]
        open: bool,
    },
    /// What Motus knows about applications, from every caller. Without a word: every note.
    Apps {
        #[command(subcommand)]
        action: Option<AppsAction>,
    },
    /// The plans to organise a folder, and your approval of one. Without a word: the list.
    Files {
        #[command(subcommand)]
        action: Option<FilesAction>,
    },
    /// What Motus's rules noted from ended objectives, and your answer to what they propose. Without a word: the list.
    Learning {
        #[command(subcommand)]
        action: Option<LearningAction>,
    },
    /// What Motus remembers, from every caller: read it, export it, revoke or remove a record. Without a word: the valid records.
    Memory {
        #[command(subcommand)]
        action: Option<MemoryAction>,
    },
    /// The MCP server for one client, and its registration.
    #[command(subcommand)]
    Mcp(Mcp),
    /// Run Cargo under the build governor: jobs capped, target directory under one root, one record per run.
    Build(BuildArgs),
    /// Pair this machine with another one on the local network: both persons compare a nine-digit code and choose what the other machine may do.
    #[command(subcommand)]
    Pair(PairAction),
    /// The machines this machine trusts, and what each may do here.
    #[command(subcommand)]
    Peer(PeerAction),
    /// Motus's own model calls on the InovaCC Platform: its key and a check.
    #[command(subcommand)]
    Ai(AiAction),
    /// Which Windows this is, in the one line Motus gives its own agent: Windows 10 or 11, version, build, architecture, interface language, and whether it is a virtual machine. Read from Windows, no network.
    System,
    /// Print this program's commands as the Markdown of docs/COMMANDS.md.
    Commands,
    /// Describe this program to an AI assistant: every command with its usage, description and options, as Markdown (the default), a shorter Markdown (--compact) or JSON (--json). Changes nothing.
    Aicontext {
        /// Write JSON: tool, version, description, commands with their flags and subcommands, and global_flags when there are any. A positional argument is marked positional.
        #[arg(long)]
        json: bool,
        /// Shorter Markdown: one line per command.
        #[arg(long)]
        compact: bool,
    },
    /// Draw the command tree: each command with its usage, description and options (--brief: one line each), or one command (--command), or JSON (--json). Changes nothing.
    Cmdtree {
        /// Write JSON: the whole tree, or with --command that command's subtree.
        #[arg(long)]
        json: bool,
        /// A compact tree with a short description per command.
        #[arg(long, short = 'b')]
        brief: bool,
        /// Only this command, by name or by path (`build target list`).
        #[arg(long, short = 'c', value_name = "NAME")]
        command: Option<String>,
    },
}

#[derive(Debug, Subcommand)]
pub enum AiAction {
    /// The key of Motus's application on the platform.
    #[command(subcommand)]
    Key(AiKeyAction),
    /// Make one small model call with the stored key and say which route served it and the tokens it used. Each run costs a few tokens. Exit code 0 answered, 1 with the code of why not.
    Check,
    /// The routes Motus may ask for, which one the configuration and each agent name, and what each was used for here (operations, model calls, tokens). Nothing is sent to the platform.
    Models,
    /// Say whether the pictures of an ended objective were read right: the verdict is kept with the route that read them, and `motus ai models` counts it per route. Judging again replaces it. Exit code 0 kept, 1 refused with its reason.
    Judge {
        /// The operation's id (motus operations list)
        operation: String,
        /// right or wrong
        #[arg(value_parser = ["right", "wrong"])]
        verdict: String,
    },
}

#[derive(Debug, Subcommand)]
pub enum AiKeyAction {
    /// Store the key (aik_ and 64 hexadecimal characters), sealed for this Windows user. Piped in, it is read from standard input; at a terminal it is typed or pasted, showing aik_ and four characters and a * for each other one. It is never taken from the command line, and is printed only as aik_ with four characters at each end.
    Set,
}

#[derive(Debug, Subcommand)]
pub enum PairAction {
    /// Wait for one other machine to pair: prints this machine's name and addresses, opens the pairing port for five minutes or one pairing, and closes it. Makes this machine's identity on first use.
    Listen(ListenArgs),
    /// Pair with the machine listening at HOST or HOST:PORT.
    Dial(DialArgs),
}

#[derive(Debug, Args)]
pub struct ListenArgs {
    /// The port to listen on (default 47332).
    #[arg(long, value_name = "N")]
    pub port: Option<u16>,
    /// The name this machine gives itself to the other (default: the host name, lower-cased, reduced to a-z, 0-9 and -).
    #[arg(long, value_name = "NAME")]
    pub name: Option<String>,
    /// Replace a peer of the same name that has another certificate (its old grants are not kept).
    #[arg(long)]
    pub replace: bool,
}

#[derive(Debug, Args)]
pub struct DialArgs {
    /// The listening machine: a host name or address, with a port after a colon if it is not 47332.
    #[arg(value_name = "HOST[:PORT]")]
    pub target: String,
    /// The name this machine gives itself to the other (default: the host name, lower-cased, reduced to a-z, 0-9 and -).
    #[arg(long, value_name = "NAME")]
    pub name: Option<String>,
    /// Replace a peer of the same name that has another certificate (its old grants are not kept).
    #[arg(long)]
    pub replace: bool,
}

#[derive(Debug, Subcommand)]
pub enum PeerAction {
    /// List the peers: name, pin, host, last address, grants, suspended. A peer whose file cannot be trusted is shown with the reason and no grants.
    List,
    /// Give a peer grants: message, screen, desktop, full. Shows the sentence of each and asks for yes.
    Grant(GrantArgs),
    /// Take grants away from a peer. The peer file changes at once and every later check reads it; there is no running node yet to stop work already in progress.
    Revoke(RevokeArgs),
    /// Delete a peer's file. The peer is unknown from then on; there is no running node yet to end work already in progress.
    Remove(NameArgs),
    /// Mark a peer suspended in its file. Nothing acts on the mark yet: there is no running node.
    Suspend(NameArgs),
    /// Clear the suspended mark of a peer.
    Resume(NameArgs),
    /// Set the address to dial a peer at when its host name does not resolve.
    SetAddress(SetAddressArgs),
}

#[derive(Debug, Args)]
pub struct NameArgs {
    /// The peer's name.
    pub name: String,
}

#[derive(Debug, Args)]
pub struct GrantArgs {
    /// The peer's name.
    pub name: String,
    /// What to give: message, screen, desktop, full.
    #[arg(required = true, value_name = "GRANT")]
    pub grants: Vec<link::grants::Grant>,
    /// Do not ask for yes.
    #[arg(long)]
    pub yes: bool,
}

#[derive(Debug, Args)]
pub struct RevokeArgs {
    /// The peer's name.
    pub name: String,
    /// What to take away: message, screen, desktop, full.
    #[arg(required = true, value_name = "GRANT")]
    pub grants: Vec<link::grants::Grant>,
}

#[derive(Debug, Args)]
pub struct SetAddressArgs {
    /// The peer's name.
    pub name: String,
    /// An IP address, with or without a port.
    pub address: String,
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

#[derive(Debug, Clone, Copy, Subcommand)]
pub enum SightCommand {
    /// Show it on the screen; a running Motus takes it within a second.
    Show,
    /// Hide it (the default).
    Hide,
    /// Say whether it is shown.
    Status,
}

impl SightCommand {
    /// What to turn it to; `None` only asks.
    pub fn on(self) -> Option<bool> {
        match self {
            Self::Show => Some(true),
            Self::Hide => Some(false),
            Self::Status => None,
        }
    }
}

#[derive(Debug, Subcommand)]
pub enum KeycastCommand {
    /// Show what Motus types and does on controls, not the person's keys (the default).
    Show,
    /// Hide them until `motus keycast show`.
    Hide,
    /// Whether they appear in screen captures and recordings (off by default).
    Capture {
        /// on to let captures and recordings hold them, off to keep them out.
        #[arg(value_parser = ["on", "off"])]
        state: String,
    },
    /// Say whether they are shown and whether captures hold them.
    Status,
}

#[derive(Debug, Subcommand)]
pub enum AutostartAction {
    /// Start this program, `motus run`, when you sign in.
    On,
    /// Do not start Motus when you sign in.
    Off,
    /// Say whether it starts, and which program.
    Status,
}

#[derive(Debug, Subcommand)]
pub enum ApprovalAction {
    /// The last requests and their state.
    List,
    /// Let that caller make that call once, within 10 minutes.
    Approve {
        /// The request's id, as the refused call and the list give it
        id: String,
    },
    /// Refuse the request.
    Deny {
        /// The request's id, as the refused call and the list give it
        id: String,
    },
    /// Show the exact sensitive arguments of one pending request.
    Show {
        /// The request's id
        id: String,
    },
}

#[derive(Debug, Subcommand)]
pub enum SkillAction {
    /// Every skill with its version, state, uses and the start of its SHA-256.
    List,
    /// Let objectives use the skill with the content it has now. A skill that changes is proposed again.
    Approve {
        /// The skill's name
        name: String,
    },
    /// Keep objectives from using the skill.
    Disable {
        /// The skill's name
        name: String,
    },
}

#[derive(Debug, Subcommand)]
pub enum AcquisitionsAction {
    /// Take up an acquisition paused by your input, the session lock, the emergency stop or its
    /// requester: it runs again under the same id, once the desktop is free for Motus.
    Resume {
        /// The acquisition's execution id
        id: String,
    },
}

#[derive(Debug, Subcommand)]
pub enum ClipboardAction {
    /// Put text on the clipboard: standard input, or the file given. At most 1 MiB of UTF-8.
    Copy {
        /// Read the text from this file instead of standard input.
        #[arg(long)]
        file: Option<std::path::PathBuf>,
    },
    /// Print the text on the clipboard (nothing when it is empty or not text).
    Read,
    /// Put text on the clipboard and paste it with Ctrl+V, in the window in front or the one given, inside one desktop turn.
    Paste {
        /// Read the text from this file instead of standard input.
        #[arg(long)]
        file: Option<std::path::PathBuf>,
        /// Bring this window to the front first: an id from windows_list.
        #[arg(long, conflicts_with = "name")]
        window: Option<i64>,
        /// Bring this application or window title to the front first ("notepad").
        #[arg(long)]
        name: Option<String>,
    },
}

#[derive(Debug, Subcommand)]
pub enum OperationsAction {
    /// The last 20: id, state, code, objective.
    List,
    /// One operation: what was asked, how it ended, what it cost, each step with its tool and code.
    Show {
        /// The operation's id
        id: String,
    },
    /// What the objectives cost: how many, how they ended, and the 50th and 95th percentile of their time, of the model's share, of its calls and of its tokens. Of every caller; numbers only. Reads the store on disk and starts nothing.
    Summary {
        /// Only the operations begun in the last so many hours
        #[arg(long)]
        hours: Option<u64>,
    },
}

#[derive(Debug, Subcommand)]
pub enum CallsAction {
    /// What the calls cost, per tool: how many, the share that ended ok, and the 50th, 95th and 99th percentile of the time of those. Tool names and numbers only. Reads the log on disk and starts nothing.
    Summary {
        /// Only the calls of this caller (as the list names it)
        #[arg(long)]
        caller: Option<String>,
        /// Only the calls of the last so many hours
        #[arg(long)]
        hours: Option<u64>,
        /// Where the time of each kind of event went, stage by stage, read from the timings file
        #[arg(long)]
        phases: bool,
    },
}

#[derive(Debug, Subcommand)]
pub enum MeasureAction {
    /// The cases, each with what it measures
    List,
    /// Run one case, or `all`: once, then so many times more; print the first run apart and the 50th, 95th and 99th percentile of the rest, and add the result to `measure.jsonl` of the data folder
    Run {
        /// The case, as `motus measure list` names it, or `all`
        case: String,
        /// How many runs after the first (1 to 1000)
        #[arg(long, default_value_t = 30, value_parser = clap::value_parser!(u32).range(1..=1000))]
        times: u32,
    },
    /// The last result of each case measured on this machine
    Report,
}

#[derive(Debug, Subcommand)]
pub enum AppsAction {
    /// Every note: id, application, the version it was written for, kind, caller, text.
    List,
    /// The notes about one application.
    Show {
        /// The executable's file name, as notepad.exe
        application: String,
    },
    /// Revoke a note: it is kept and no longer given to anything.
    Forget {
        /// The note's id
        id: String,
    },
}

#[derive(Debug, Subcommand)]
pub enum FilesAction {
    /// Every plan: id, approved or not, moves made, folder.
    List,
    /// Every move of a plan, from and to.
    Show {
        /// The plan's id
        id: String,
    },
    /// Approve the plan exactly as it is now. A plan that changes afterwards is not approved.
    Approve {
        /// The plan's id
        id: String,
    },
}

#[derive(Debug, Subcommand)]
pub enum LearningAction {
    /// Every learning: id, state, caller, in how many operations it was seen, what it says.
    List,
    /// Validate a proposed learning: that caller's later objectives are given it, as data.
    Approve {
        /// The learning's id
        id: i64,
    },
    /// Reject a proposed learning: it is kept and never proposed again.
    Reject {
        /// The learning's id
        id: i64,
    },
    /// Take back a learning you validated.
    Revoke {
        /// The learning's id
        id: i64,
    },
}

#[derive(Debug, Subcommand)]
pub enum MemoryAction {
    /// The records: id, kind, version, owner, subject, text, origin, uses.
    List {
        /// Show the revoked records too.
        #[arg(long)]
        all: bool,
    },
    /// Every record, revoked ones too, one JSON object per line.
    Export,
    /// Revoke a record: it is kept and no longer given to anything.
    Forget {
        /// The record's id
        id: String,
    },
    /// Remove a record for good. It cannot be brought back.
    Delete {
        /// The record's id
        id: String,
    },
}

#[derive(Debug, Subcommand)]
pub enum BuildAction {
    /// The managed target directories under the governor's root.
    #[command(subcommand)]
    Target(TargetAction),
    /// Check what the governor needs: real Cargo, root, free space, sccache, settings; exit code 0 when no check failed, 1 otherwise.
    Doctor,
    /// Build the workspace's test programs and write the set a virtual machine runs into a new folder: the programs and suite.json (one step per test that waits for a desktop, alone, with a data folder of its own; what tests/vm-suite.toml leaves out, with why; each file's SHA-256).
    VmSuite(VmSuiteArgs),
}

#[derive(Debug, Args)]
pub struct VmSuiteArgs {
    /// The folder the set is written to; missing or empty.
    #[arg(long, value_name = "DIR")]
    pub out: std::path::PathBuf,
    /// At most N compile jobs (the cap in build.toml still applies).
    #[arg(long, value_name = "N")]
    pub jobs: Option<u32>,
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
    /// Serve the MCP tools over stdin and stdout to the process that started this one. Every call is forwarded to the one Motus in the notification area, which is started when none is up; this process has no engine of its own unless that Motus cannot be started.
    Stdio {
        /// Do not start a Motus in the notification area: with none up, this process has its own engine.
        #[arg(long)]
        own_engine: bool,
        /// Serve on this serial port (COM1 to COM256, opened at 115200 8N1) instead of stdin and stdout: for a
        /// machine with no network, such as a virtual machine whose port is a named pipe on its host.
        /// The session ends only with the line {"jsonrpc":"2.0","method":"notifications/motus/exit"}:
        /// a serial line carries no close, so a host that shuts its end without that line leaves
        /// Motus waiting.
        #[arg(long, value_name = "COMn")]
        port: Option<String>,
        /// Send Motus's model calls over this serial port to a relay on the host, which adds the key and
        /// makes the call (for a machine with no network). No key is needed in this machine.
        #[arg(long, value_name = "COMn")]
        relay: Option<String>,
    },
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
    /// M-63: --queue-ms takes 0 to 960000 milliseconds, the engine's most; one past it, a sign
    /// or nothing is refused before any objective starts.
    #[test]
    fn motus_do_takes_a_queue_wait_up_to_sixteen_minutes() {
        use clap::Parser as _;
        let queue = |value: &str| {
            super::Cli::try_parse_from(["motus", "do", "x", "--queue-ms", value]).map(|cli| {
                match cli.command {
                    Some(super::Command::Do { queue_ms, .. }) => queue_ms,
                    _ => panic!("not do"),
                }
            })
        };
        assert_eq!(queue("0").unwrap(), Some(0));
        assert_eq!(queue("960000").unwrap(), Some(960_000));
        for wrong in ["960001", "-1", "", "+", "1.5"] {
            assert!(queue(wrong).is_err(), "{wrong}");
        }
        let none = super::Cli::try_parse_from(["motus", "do", "x"]).expect("parses");
        assert!(matches!(
            none.command,
            Some(super::Command::Do { queue_ms: None, .. })
        ));
    }

    /// BUG-199 c: --max-tokens takes 1000 to 2000000 and --timeout-ms 1000 to 600000, the engine's
    /// bounds; the edge and one past it, a sign or nothing is refused before any objective starts.
    #[test]
    fn motus_do_takes_a_token_and_time_budget_inside_the_engine_bounds() {
        use clap::Parser as _;
        let budget = |flag: &str, value: &str| {
            super::Cli::try_parse_from(["motus", "do", "x", flag, value]).map(|cli| {
                match cli.command {
                    Some(super::Command::Do {
                        max_tokens,
                        timeout_ms,
                        ..
                    }) => (max_tokens, timeout_ms),
                    _ => panic!("not do"),
                }
            })
        };
        assert_eq!(budget("--max-tokens", "1000").unwrap(), (Some(1_000), None));
        assert_eq!(
            budget("--max-tokens", "2000000").unwrap(),
            (Some(2_000_000), None)
        );
        assert_eq!(budget("--timeout-ms", "1000").unwrap(), (None, Some(1_000)));
        assert_eq!(
            budget("--timeout-ms", "600000").unwrap(),
            (None, Some(600_000))
        );
        for wrong in ["999", "2000001", "-1", "", "+", "1.5"] {
            assert!(budget("--max-tokens", wrong).is_err(), "{wrong}");
        }
        for wrong in ["999", "600001", "-1", "", "+"] {
            assert!(budget("--timeout-ms", wrong).is_err(), "{wrong}");
        }
    }

    /// BUG-231: --max-steps takes 1 to 40, the engine's bounds; the edges, one past each, a sign
    /// or nothing is refused before any objective starts.
    #[test]
    fn motus_do_takes_a_cap_of_model_requests_inside_the_engine_bounds() {
        use clap::Parser as _;
        let steps = |value: &str| {
            super::Cli::try_parse_from(["motus", "do", "x", "--max-steps", value]).map(|cli| {
                match cli.command {
                    Some(super::Command::Do { max_steps, .. }) => max_steps,
                    _ => panic!("not do"),
                }
            })
        };
        assert_eq!(steps("1").unwrap(), Some(1));
        assert_eq!(steps("40").unwrap(), Some(40));
        for wrong in ["0", "41", "-1", "+", ""] {
            assert!(steps(wrong).is_err(), "{wrong:?}");
        }
    }

    #[test]
    fn serve_still_starts_the_server_as_run_does() {
        use clap::Parser as _;
        let cli =
            super::Cli::try_parse_from(["motus", "serve", "--no-tray"]).expect("serve parses");
        assert!(matches!(
            cli.command,
            Some(super::Command::Run { no_tray: true })
        ));
        // M-62: the keys on screen are hidden, shown and put in captures by name only.
        let cli =
            super::Cli::try_parse_from(["motus", "keycast", "capture", "on"]).expect("parses");
        assert!(matches!(
            cli.command,
            Some(super::Command::Keycast {
                action: Some(super::KeycastCommand::Capture { ref state })
            }) if state == "on"
        ));
        assert!(super::Cli::try_parse_from(["motus", "keycast", "capture", "yes"]).is_err());
        assert!(matches!(
            super::Cli::try_parse_from(["motus", "keycast", "hide"])
                .expect("parses")
                .command,
            Some(super::Command::Keycast {
                action: Some(super::KeycastCommand::Hide)
            })
        ));
        let cli = super::Cli::try_parse_from(["motus", "autostart", "on"]).expect("parses");
        assert!(matches!(
            cli.command,
            Some(super::Command::Autostart {
                action: Some(super::AutostartAction::On)
            })
        ));
    }

    #[test]
    fn motus_alone_is_a_command_line_and_names_no_command() {
        use clap::Parser as _;
        // A double click gives no word: the program then runs with its icon (main.rs).
        assert!(
            super::Cli::try_parse_from(["motus"])
                .unwrap()
                .command
                .is_none()
        );
        assert!(matches!(
            super::Cli::try_parse_from(["motus", "run"])
                .unwrap()
                .command,
            Some(super::Command::Run { no_tray: false })
        ));
    }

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
            "motus pair listen",
            "motus pair listen --port 5000 --name desk --replace",
            "motus pair dial bob",
            "motus pair dial bob:5000 --name desk --replace",
            "motus peer list",
            "motus peer grant bob message screen",
            "motus peer grant bob full --yes",
            "motus peer revoke bob desktop",
            "motus peer remove bob",
            "motus peer suspend bob",
            "motus peer resume bob",
            "motus peer set-address bob 192.168.1.5",
            "motus commands",
        ] {
            assert!(
                Cli::try_parse_from(line.split(' ')).is_ok(),
                "does not parse: {line}"
            );
        }
        assert!(Cli::try_parse_from(["motus", "mcp"]).is_err());
        assert!(Cli::try_parse_from(["motus", "nothing"]).is_err());
        for bad in [
            "motus pair",
            "motus pair dial",
            "motus pair listen --port x",
            "motus pair listen --port 70000",
            "motus peer",
            "motus peer grant bob",
            "motus peer grant bob admin",
            "motus peer revoke bob",
            "motus peer remove",
            "motus peer set-address bob",
        ] {
            assert!(
                Cli::try_parse_from(bad.split(' ')).is_err(),
                "parses but should not: {bad}"
            );
        }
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
            match Cli::try_parse_from(line.split(' '))
                .unwrap()
                .command
                .expect("a command")
            {
                Command::Build(b) => match b.action {
                    Some(BuildAction::Doctor) => "doctor".into(),
                    Some(BuildAction::VmSuite(v)) => {
                        format!("vm-suite out={} jobs={:?}", v.out.display(), v.jobs)
                    }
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
        assert_eq!(
            kind("motus build vm-suite --out dist --jobs 2"),
            "vm-suite out=dist jobs=Some(2)"
        );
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
            "## `motus pair listen`",
            "## `motus pair dial`",
            "## `motus peer list`",
            "## `motus peer grant`",
            "## `motus peer revoke`",
            "## `motus peer remove`",
            "## `motus peer suspend`",
            "## `motus peer resume`",
            "## `motus peer set-address`",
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
        let args = |line: &str| match Cli::try_parse_from(line.split(' '))
            .unwrap()
            .command
            .expect("a command")
        {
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

/// What `motus queue` does.
#[derive(Debug, Subcommand)]
pub enum QueueAction {
    /// Wait in line for the desktop and print a job when the turn is yours. Every `motus do --job <job>` then runs inside it, one after another, and no other application gets the desktop in between. It ends with `motus queue leave`, or by itself after five minutes with no objective.
    Join {
        /// The name of the application, as the others see it in the line (at most 48 characters)
        #[arg(long, value_name = "NAME")]
        app: String,
        /// How long, in milliseconds, to wait in line (0 to 960000). Not given: 16 minutes.
        #[arg(long, value_name = "MS", value_parser = clap::value_parser!(u64).range(0..=960_000))]
        wait_ms: Option<u64>,
    },
    /// End a job: the next application in line has the desktop at once.
    Leave {
        /// The job `motus queue join` printed
        job: String,
    },
    /// Who holds the desktop and who waits, in order.
    List,
}

/// What `motus quiz` does besides reading.
#[derive(Debug, Subcommand)]
pub enum QuizAction {
    /// Select the option you name on the question motus quiz read last today: its label (A, b, C)) or its whole text, exactly. The page is read again first and must be the same question. Nothing is sent. Exit code 0 the option was seen selected, 1 otherwise.
    Answer {
        /// The option's label, or its whole text
        choice: String,
    },
}
