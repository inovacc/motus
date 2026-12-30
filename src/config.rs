//! Configuration (`config.toml`) and the MCP bearer token, both under the user's
//! `%LOCALAPPDATA%\Motus` (or `MOTUS_HOME` when set, which tests use).

use std::fmt;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// The default MCP port. Loopback only.
pub const DEFAULT_PORT: u16 = 47321;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub server: Server,
    pub activity: Activity,
    /// Deprecated and ignored (support ends 2026-12-31); never written.
    #[serde(skip_serializing)]
    pub idle: Idle,
    pub indicator: Indicator,
    pub recording: Recording,
    /// Retention limits live in a separate additive file so older Motus versions can still read
    /// `config.toml` during rollback.
    #[serde(skip)]
    pub recording_retention: RecordingRetention,
    pub evidence: Evidence,
    pub ai: Ai,
    /// What each caller may do: an autonomy level, 0 to 4, by default and per caller.
    pub policy: crate::policy::Policy,
    /// Which provider answers a capability that has two (BACKLOG M-25).
    pub providers: Providers,
    /// How the scheduled jobs run.
    pub schedule: Schedule,
    /// Who may ask Motus for evidence, and what opening a message may do (contract acquisition/1).
    pub acquisition: Acquisition,
    /// The debugger mode: what Motus keeps of its own model calls.
    pub debug: Debugger,
    /// What was set aside while reading the file: a cosmetic setting out of range is replaced by
    /// its default and named here, so it never stops Motus (BUG-046); a key or section this Motus
    /// does not know is left out and named here too (BUG-083). Never written.
    #[serde(skip)]
    pub warnings: Vec<String>,
}

/// The acquirer's settings (`docs/designs/observable-evidence.md` 4.1).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Acquisition {
    /// The requesters admitted without asking the person: a client's declared name and the sources
    /// it may read, as `sounding = ["gmail"]`. A requester not listed leaves an approval request for
    /// the person; once approved it is admitted for that source from then on.
    pub requesters: std::collections::BTreeMap<String, Vec<String>>,
    /// `allow`: an acquisition may open a message, which marks it read, and says so as a limitation.
    /// `deny`: a request that asks to open messages is rejected, and only list views are read.
    pub mark_read: MarkRead,
    /// Where a source lives on this machine, instead of its own address: `gmail = "http://127.0.0.1:8123"`
    /// for a local test site. One origin per source: a scheme (`http` or `https`), a host and a port,
    /// no path. A source not named keeps its own.
    pub origins: std::collections::BTreeMap<String, String>,
    /// How many days an ended acquisition's evidence stays on this machine when its requester never
    /// confirmed delivery: 1 to 365, 7 by default. Then its readings, records and hand-off folder are
    /// deleted and its response says `expired`. Swept when Motus starts and at each submit.
    pub spool_days: u32,
}

impl Default for Acquisition {
    fn default() -> Self {
        Self {
            requesters: std::collections::BTreeMap::new(),
            mark_read: MarkRead::Allow,
            origins: std::collections::BTreeMap::new(),
            spool_days: 7,
        }
    }
}

/// Whether an acquisition may open a message, which marks it read.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MarkRead {
    Allow,
    Deny,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Schedule {
    /// 0: one run of any job at a time. 1 to 8: that many runs of jobs that start a program at a
    /// time, beside the one run of a job with an objective (the desktop is one). More than 8 is 8.
    pub concurrent_programs: u8,
}

/// A setting kept so that a file that has it still loads (M-79).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Providers {
    /// Reading a control's text (`windows_control_text`).
    pub control_text: Order,
}

/// Either value is accepted and both do the same since Motus reads every control itself (M-79):
/// the setting chose between its reader and the AutoItX library, which is gone.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Order {
    #[default]
    LegacyFirst,
    RustFirst,
}

/// Motus's own model calls on the InovaCC Platform AI API. The key is not here: it is sealed in
/// `ai_key.dpapi` by `motus ai key set`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Ai {
    /// The address of the AI API: `https://` and the host.
    pub base_url: String,
    /// The route: `anthropic/` and a tier (`fast`, `medium`, `smart`, `max`). No other provider is
    /// accepted (the operator's rule, 2026-12-02).
    pub model: String,
    /// The route pictures of the screen are read by (`anthropic/<tier>`), when it is not `model`:
    /// a picture may need a stronger tier than the text of an objective (M-55). Empty: `model`,
    /// and the key is left out of a written file, so a Motus without it still reads that file.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub vision_model: String,
    /// The most tokens the objectives of one caller may use in 24 hours; 0 is no limit. Reached:
    /// a new objective of that caller is refused with `budget_limit`.
    pub daily_tokens_per_caller: u64,
    /// Whether a picture of the screen may be given to Motus's model (`screen_capture` with
    /// `ask`, `screen_ask` in an objective). False: such a call is refused and no picture is taken.
    pub pictures_to_model: bool,
    /// The person's own limit: tools no objective is offered, whatever its agent's definition
    /// lists (`command_run`, `control_click`, `files_apply`, ...).
    pub objective_tools_denied: Vec<String>,
    /// The currency the prices are in, as the person writes it (`USD`, `BRL`). Only repeated in reports.
    pub currency: String,
    /// What a route costs, written by the person from their own bill: no price is built in.
    /// With a price for the route an objective used, its report carries `usage.cost`.
    pub prices: std::collections::BTreeMap<String, Price>,
}

/// The price of one route, in millionths of the currency per million tokens (whole numbers, so
/// no amount of money is ever a floating-point number): 3 of the currency per million is 3000000.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Price {
    pub input_micros_per_million: u64,
    pub output_micros_per_million: u64,
}

impl Price {
    /// What these tokens cost, in millionths of the currency, rounded up.
    #[cfg_attr(
        not(feature = "server"),
        allow(dead_code, reason = "used by the MCP server only")
    )]
    pub fn cost_micros(&self, input_tokens: u64, output_tokens: u64) -> u64 {
        let part =
            |tokens: u64, price: u64| (u128::from(tokens) * u128::from(price)).div_ceil(1_000_000);
        u64::try_from(
            part(input_tokens, self.input_micros_per_million)
                + part(output_tokens, self.output_micros_per_million),
        )
        .unwrap_or(u64::MAX)
    }
}

impl Ai {
    /// The route a picture of the screen goes to: `vision_model`, else `model` (M-55).
    #[cfg_attr(
        not(feature = "server"),
        allow(dead_code, reason = "used by the MCP server only")
    )]
    pub fn vision_route(&self) -> &str {
        if self.vision_model.is_empty() {
            &self.model
        } else {
            &self.vision_model
        }
    }
}

/// Whether `value` names a route Motus may ask for: `anthropic/` and a tier of lower-case letters,
/// digits and dashes. No other provider is used (the operator's rule, 2026-12-02).
pub fn is_route(value: &str) -> bool {
    let tier = value.strip_prefix("anthropic/").unwrap_or("");
    !tier.is_empty()
        && tier
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

impl Default for Ai {
    fn default() -> Self {
        Self {
            base_url: "https://ai.inovacc.dev".into(),
            model: "anthropic/fast".into(),
            vision_model: String::new(),
            daily_tokens_per_caller: 0,
            pictures_to_model: true,
            objective_tools_denied: Vec::new(),
            currency: String::new(),
            prices: std::collections::BTreeMap::new(),
        }
    }
}

/// The picture before and after every action. It has no off switch: the pictures are always
/// taken. `debug` adds to each action's record the intention, the window in control and the
/// window's controls as `windows_inspect` gives them (control texts included).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Evidence {
    pub debug: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Server {
    /// TCP port on 127.0.0.1 where `/mcp` is served.
    pub port: u16,
    /// Who drives the desktop through MCP (operator, 2026-12-10): `tools`, the harness alone
    /// (no objective tools); `agent`, Motus's own agent (objective tools and the tools that
    /// only look); `hybrid`, both, the harness and Motus's agent together. Not set: `agent` when the
    /// Platform key is stored, `hybrid` without it (operator, 2026-12-11: Motus is agentic; the
    /// subsidised Platform budget is spent through it). Read it with [`Server::mode_with`].
    pub mode: Option<Mode>,
}

impl Server {
    /// The mode Motus serves: the one set in `config.toml`, else `agent` when a Platform key is
    /// stored (`key_stored`), else `hybrid`, since an agent with no key cannot run.
    #[cfg_attr(
        not(feature = "server"),
        allow(dead_code, reason = "used by the MCP server only")
    )]
    pub fn mode_with(&self, key_stored: bool) -> Mode {
        self.mode.unwrap_or(if key_stored {
            Mode::Agent
        } else {
            Mode::Hybrid
        })
    }
}

/// Who drives the desktop through MCP ([`Server::mode`]).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    /// The harness drives: every tool but the objective ones (`motus_execute` and the rest).
    Tools,
    /// Motus's agent drives: the objective tools and the tools that only look.
    Agent,
    /// Both: every tool.
    #[default]
    Hybrid,
}

impl Mode {
    #[cfg_attr(
        not(feature = "server"),
        allow(dead_code, reason = "used by the MCP server only")
    )]
    pub fn name(self) -> &'static str {
        match self {
            Self::Tools => "tools",
            Self::Agent => "agent",
            Self::Hybrid => "hybrid",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Activity {
    /// Seconds without physical keyboard or mouse input before agent actions are accepted
    /// again after the person used the machine.
    pub resume_after_seconds: u64,
}

/// DEPRECATED, removal date 2026-12-31: the `[idle]` section is read so that existing files
/// still start, and every value is ignored. Motus no longer moves the pointer when the computer
/// is idle; it moves it only for an action a caller asked for. A new `config.toml` does not
/// write the section.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Idle {
    /// Ignored. The old idle period of the jiggle, in seconds; 0 was off.
    pub jiggle_after_seconds: u64,
    /// Ignored. The old size of the nudge, in pixels.
    pub jiggle_pixels: i32,
    /// Ignored. The old choice of shake and loops instead of the nudge.
    pub jiggle_gestures: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Indicator {
    /// Width of the glow drawn on the edge of the monitor while an action runs, in physical
    /// pixels: strongest at the edge, fading to nothing this far in (BACKLOG M-38); 0 turns it off.
    pub border_pixels: i32,
    /// How long the border is up before the act it marks, in milliseconds, when it was not up
    /// already; 0 to 2000.
    pub border_lead_ms: u64,
    /// How long the border stays after an act, in milliseconds; an act that starts within that
    /// time finds it up, so a run of acts shows one border and not one flash for each. 0 to 15000.
    pub border_linger_ms: u64,
    /// The glow's colour, `#RRGGBB`, for an act the caller asked for itself through a tool
    /// (BACKLOG M-43).
    #[serde(deserialize_with = "any_text")]
    pub colour_tools: String,
    /// The glow's colour for an act of Motus's agent in an operation its caller is talking with
    /// (`motus_message`).
    #[serde(deserialize_with = "any_text")]
    pub colour_hybrid: String,
    /// The glow's colour for an act of Motus's agent working alone on an objective.
    #[serde(deserialize_with = "any_text")]
    pub colour_agent: String,
    /// Whether the tray icon shows a notification, "<name> (on this computer) is using Motus", when the
    /// application using Motus changes, or comes back after 5 minutes without using it. Off by
    /// default: every notification of Motus is turned on here, one key each (operator,
    /// 2026-12-11). Needs the tray icon: there is none with `--no-tray`.
    pub announce_callers: bool,
    /// Whether the tray icon also shows a notification naming the act and its mode, "Clic · modo
    /// herramientas", once for a run of acts (BACKLOG M-44). Off by default. Needs the tray icon
    /// and the glow.
    pub announce_acts: bool,
    /// Whether what needs the person (a request to approve, an agent that stopped for them) is
    /// also shown as a notification. Off by default; the tray menu counts it either way.
    pub announce_notices: bool,
    /// Whether what Motus types and does on controls (not the person's keys) is shown on screen, in a band near the bottom of the monitor in
    /// front (BACKLOG M-62). On by default: only `motus keycast hide` takes it away (operator,
    /// 2026-12-14). Nothing is shown while the focused control is a password field.
    pub keycast: bool,
    /// Whether that band appears in screen captures and recordings, for a demonstration video.
    /// Off by default: `motus keycast capture on`.
    pub keycast_in_capture: bool,
    /// Whether the grid Motus names places by is shown over the window in front, with the cell it acts
    /// in lit (BACKLOG M-93). Off by default: `motus grid show`.
    pub grid: bool,
    /// Whether the component an act lands on is outlined, from just before the act. Off by
    /// default: `motus targets show`.
    pub targets: bool,
}

#[cfg(all(windows, feature = "server"))]
impl Indicator {
    pub fn switches(&self) -> crate::sight::Switches {
        crate::sight::Switches {
            grid: self.grid,
            targets: self.targets,
        }
    }
}

impl Default for Indicator {
    fn default() -> Self {
        Self {
            border_pixels: 40,
            border_lead_ms: 500,
            border_linger_ms: 5000,
            colour_tools: "#0072B2".into(),
            colour_hybrid: "#E69F00".into(),
            colour_agent: "#CC79A7".into(),
            announce_callers: false,
            announce_acts: false,
            announce_notices: false,
            keycast: true,
            keycast_in_capture: false,
            grid: false,
            targets: false,
        }
    }
}

/// The debugger mode (operator, 2026-12-10). Off unless the person turns it on.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Debugger {
    /// Keep every request Motus sends to its own model and every answer, for fine-tuning later:
    /// one file per call in `debug\prompts`, sealed for this Windows user (DPAPI), read back with
    /// `motus debug export`. They hold what the model was shown and asked to type, screen text
    /// and typed text included; the key is never in them.
    pub record_prompts: bool,
}

/// Screen recording for each accepted agent action. Video stays local to the Motus data dir.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Recording {
    pub enabled: bool,
    /// Frames per second; low rates keep the local audit clips small.
    pub frames_per_second: u8,
}

impl Default for Recording {
    fn default() -> Self {
        Self {
            enabled: true,
            frames_per_second: 5,
        }
    }
}

/// Age and size limits for completed clips, stored in `recording-retention.toml`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct RecordingRetention {
    pub max_age_days: u16,
    pub max_total_mib: u32,
}

impl Default for RecordingRetention {
    fn default() -> Self {
        Self {
            max_age_days: 30,
            max_total_mib: 2048,
        }
    }
}

pub const RECORDING_FPS: std::ops::RangeInclusive<u8> = 1..=15;

/// The narrowest and widest glow accepted (besides 0, off).
pub const BORDER_PIXELS: std::ops::RangeInclusive<i32> = 2..=120;

/// The longest lead of the glow, in milliseconds.
pub const BORDER_MS_MAX: u64 = 2000;
/// The longest the glow stays after an act or a capture, in milliseconds.
pub const BORDER_LINGER_MAX: u64 = 15_000;

impl Default for Server {
    fn default() -> Self {
        Self {
            port: DEFAULT_PORT,
            mode: None,
        }
    }
}

impl Default for Activity {
    fn default() -> Self {
        Self {
            resume_after_seconds: AWAY_AFTER_SECONDS,
        }
    }
}

/// How long without keyboard or mouse input until the person counts as away, and the least a
/// configuration may ask for (operator, 2026-12-26: Motus uses nothing while they use the machine;
/// away was 15 minutes that day and 30 seconds by his word of the same night, BUG-369).
pub const AWAY_AFTER_SECONDS: u64 = 30;

/// What went wrong reading or writing configuration.
#[derive(Debug)]
pub enum ConfigError {
    NoHome,
    Io {
        path: PathBuf,
        source: std::io::Error,
    },
    Parse {
        path: PathBuf,
        message: String,
    },
    Invalid(String),
}

impl fmt::Display for ConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoHome => write!(f, "neither MOTUS_HOME nor APPDATA is set"),
            Self::Io { path, source } => write!(f, "{}: {source}", path.display()),
            Self::Parse { path, message } => write!(f, "{}: {message}", path.display()),
            Self::Invalid(why) => write!(f, "invalid configuration: {why}"),
        }
    }
}

impl std::error::Error for ConfigError {}

/// Where Motus keeps its files.
#[derive(Debug, Clone)]
pub struct Paths {
    pub dir: PathBuf,
    pub config: PathBuf,
    pub recording_retention: PathBuf,
    #[cfg_attr(
        not(feature = "server"),
        allow(dead_code, reason = "used by the MCP server only")
    )]
    /// The bearer token, encrypted for this Windows user (DPAPI): `token.dpapi`.
    pub token: PathBuf,
    #[cfg_attr(
        not(feature = "server"),
        allow(dead_code, reason = "used by the MCP server only")
    )]
    /// The key of Motus's application on the InovaCC Platform, encrypted for this Windows user
    /// (DPAPI): `ai_key.dpapi`. Written by `motus ai key set`.
    pub ai_key: PathBuf,
    /// The operations Motus carried out for an objective: `operations.sqlite`.
    #[cfg_attr(
        not(feature = "server"),
        allow(dead_code, reason = "used by the MCP server only")
    )]
    pub operations: PathBuf,
    /// The trail of the policy's decisions, one JSON object per line.
    #[cfg_attr(
        not(feature = "server"),
        allow(dead_code, reason = "used by the MCP server only")
    )]
    pub audit: PathBuf,
    #[cfg_attr(
        not(feature = "server"),
        allow(dead_code, reason = "used by the MCP server only")
    )]
    /// Where earlier versions kept the token in plain text; migrated and removed on start.
    pub legacy_token: PathBuf,
    /// The operation journal (`operations.jsonl`).
    pub journal: PathBuf,
    /// Append-only sanitized action history (`steps.jsonl`).
    pub steps: PathBuf,
    /// Local MP4 clips, one per accepted action.
    pub recordings: PathBuf,
    /// The picture before and after each action, and its record: a ring of 50 pictures.
    pub evidence: PathBuf,
    /// The marker file of the emergency stop (`emergency_stop`): present while it is on, so a
    /// restart does not clear it.
    pub emergency_stop: PathBuf,
    #[cfg_attr(
        not(feature = "server"),
        allow(dead_code, reason = "used by the MCP server only")
    )]
    /// The debugger mode's model calls, one sealed file each (`debug\prompts`).
    pub prompts: PathBuf,
}

/// The file the carry-over leaves in the data folder; once it is there the carry-over is not done
/// again (BACKLOG M-40).
#[cfg(feature = "server")]
pub const CARRIED: &str = "carried-over.txt";

/// The data folder: `MOTUS_HOME` when set, else `%LOCALAPPDATA%\Motus`. `None` when neither
/// variable is set.
fn home(motus_home: Option<PathBuf>, local: Option<PathBuf>) -> Option<PathBuf> {
    motus_home.or_else(|| local.map(|local| local.join("Motus")))
}

/// The data folder of Motus 0.2 and earlier, `%APPDATA%\motus`, when it is still there. Motus
/// no longer reads it, except to copy into the new folder what that one lacks ([`carry_over`]).
#[cfg(feature = "server")]
pub fn old_home() -> Option<PathBuf> {
    if std::env::var_os("MOTUS_HOME").is_some() {
        return None;
    }
    std::env::var_os("APPDATA")
        .map(|roaming| PathBuf::from(roaming).join("motus"))
        .filter(|old| old.is_dir())
}

/// What the carry-over did: how many files it copied, and which were already in the new folder
/// and so were left as they are there.
#[derive(Debug, Default, PartialEq, Eq)]
#[cfg(feature = "server")]
pub struct Carried {
    pub copied: usize,
    pub kept: Vec<String>,
}

/// Copies into `new` every file of `old` that `new` lacks, folders included, and then leaves
/// [`CARRIED`] in `new` (BACKLOG M-40). It never overwrites a file of `new`, never deletes or
/// changes anything in `old`, and never follows a link. A file is written beside its place and
/// then takes its name, so an interrupted copy leaves no half file to be mistaken for a whole
/// one. Without the marker (a failure part way) it runs again next time and copies what is still
/// missing. `None` when there is nothing to do: the marker is there, or `old` is not a folder.
/// The sealed files (`token.dpapi`, `ai_key.dpapi`) open in the new folder: same Windows user,
/// same machine. One process at a time does it ([`CARRYING`]); another that starts meanwhile
/// goes on without it and finds the copy done or does it on a later start.
#[cfg(feature = "server")]
pub fn carry_over(old: &Path, new: &Path) -> std::io::Result<Option<Carried>> {
    if new.join(CARRIED).exists() || !old.is_dir() {
        return Ok(None);
    }
    std::fs::create_dir_all(new)?;
    let Some(_lock) = CarryLock::take(&new.join(CARRYING))? else {
        return Ok(None);
    };
    // Looked at again under the lock: the process that held it may have finished.
    let marker = new.join(CARRIED);
    if marker.exists() {
        return Ok(None);
    }
    let mut carried = Carried::default();
    copy_missing(old, new, Path::new(""), &mut carried)?;
    let mut text = format!(
        "Copied from {} by Motus {}: {} files; {} were already here and were kept as they are here.\n",
        old.display(),
        env!("CARGO_PKG_VERSION"),
        carried.copied,
        carried.kept.len()
    );
    for kept in &carried.kept {
        text.push_str(&format!("kept {kept}\n"));
    }
    std::fs::write(&marker, text)?;
    Ok(Some(carried))
}

/// The lock file of the carry-over in the new folder. It is held open with no sharing, so while
/// one process holds it no other can open, rename or delete it; when that process ends, however it
/// ends, Windows closes the handle and the next process opens the file left behind.
#[cfg(feature = "server")]
const CARRYING: &str = "carrying-over.lock";

/// Windows' answer when another process holds a file open without sharing.
#[cfg(feature = "server")]
const ERROR_SHARING_VIOLATION: i32 = 32;

/// The carry-over's lock: the open file, closed and then removed when dropped.
#[cfg(feature = "server")]
struct CarryLock {
    path: PathBuf,
    file: Option<std::fs::File>,
}

#[cfg(feature = "server")]
impl CarryLock {
    /// The lock, or `None` while another process holds it.
    fn take(path: &Path) -> std::io::Result<Option<Self>> {
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create(true).truncate(false);
        #[cfg(windows)]
        std::os::windows::fs::OpenOptionsExt::share_mode(&mut options, 0);
        #[cfg(not(windows))]
        options.create_new(true);
        match options.open(path) {
            Ok(file) => Ok(Some(Self {
                path: path.to_path_buf(),
                file: Some(file),
            })),
            Err(e)
                if e.raw_os_error() == Some(ERROR_SHARING_VIOLATION)
                    || e.kind() == std::io::ErrorKind::AlreadyExists =>
            {
                Ok(None)
            }
            Err(e) => Err(e),
        }
    }
}

#[cfg(feature = "server")]
impl Drop for CarryLock {
    fn drop(&mut self) {
        drop(self.file.take());
        let _ = std::fs::remove_file(&self.path);
    }
}

/// Whether `path` is a link (or a junction), which the carry-over never follows or writes through.
#[cfg(feature = "server")]
fn is_link(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_symlink())
}

/// A SQLite database's journal files: copied as part of the database's snapshot, never on their own.
#[cfg(feature = "server")]
fn is_sqlite_journal(name: &std::ffi::OsStr) -> bool {
    let name = name.to_string_lossy();
    name.ends_with(".sqlite-wal")
        || name.ends_with(".sqlite-shm")
        || name.ends_with(".sqlite-journal")
}

#[cfg(feature = "server")]
/// Whether the file starts with SQLite's header (`SQLite format 3` and a zero byte).
fn is_sqlite_database(path: &Path) -> bool {
    use std::io::Read;
    let mut head = [0u8; 16];
    std::fs::File::open(path).is_ok_and(|mut f| f.read_exact(&mut head).is_ok())
        && &head == b"SQLite format 3\0"
}

#[cfg(feature = "server")]
fn copy_missing(
    from: &Path,
    to: &Path,
    relative: &Path,
    carried: &mut Carried,
) -> std::io::Result<()> {
    if is_link(to) {
        carried.kept.push(format!(
            "{} (a link here, not followed)",
            relative.display()
        ));
        return Ok(());
    }
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let kind = entry.file_type()?;
        let name = relative.join(entry.file_name());
        let target = to.join(entry.file_name());
        if kind.is_symlink() || is_sqlite_journal(&entry.file_name()) {
            continue;
        }
        if kind.is_dir() && target.exists() && !target.is_dir() {
            // A file here where the old folder has a folder: kept, and the rest goes on.
            carried.kept.push(name.display().to_string());
        } else if kind.is_dir() {
            copy_missing(&entry.path(), &target, &name, carried)?;
        } else if target.exists() || is_link(&target) {
            carried.kept.push(name.display().to_string());
        } else {
            // Beside its place first, named for this process, then renamed into place.
            let mut beside = target.clone().into_os_string();
            beside.push(format!(".carrying-{}", std::process::id()));
            let beside = PathBuf::from(beside);
            let _ = std::fs::remove_file(&beside);
            // A SQLite database goes through SQLite, so rows still in its journal come along; a
            // database it cannot snapshot stops the carry-over, which runs again next start. A file
            // only named like one is copied as it is.
            let copied = if is_sqlite_database(&entry.path()) {
                snapshot_sqlite(&entry.path(), &beside)
            } else {
                std::fs::copy(entry.path(), &beside).map(|_| ())
            };
            if let Err(e) = copied.and_then(|()| std::fs::rename(&beside, &target)) {
                let _ = std::fs::remove_file(&beside);
                return Err(e);
            }
            carried.copied += 1;
        }
    }
    Ok(())
}

/// A consistent copy of a SQLite database, through SQLite itself (`VACUUM INTO`): what an older
/// Motus has committed counts even while it still holds the database open with its journal.
#[cfg(feature = "server")]
fn snapshot_sqlite(from: &Path, to: &Path) -> std::io::Result<()> {
    let failed = |e: rusqlite::Error| std::io::Error::other(e.to_string());
    let db = rusqlite::Connection::open_with_flags(
        from,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .map_err(failed)?;
    db.execute("VACUUM INTO ?1", [to.to_string_lossy()])
        .map_err(failed)?;
    Ok(())
}

impl Paths {
    /// The data folder (`MOTUS_HOME`, else `%LOCALAPPDATA%\Motus`) and its files. Without
    /// `MOTUS_HOME`, what the folder of Motus 0.2 and earlier (`%APPDATA%\motus`) holds and this one
    /// lacks is copied here first, once ([`carry_over`]); a copy that fails is tried again on the
    /// next start and never stops Motus.
    pub fn locate() -> Result<Self, ConfigError> {
        let dir = home(
            std::env::var_os("MOTUS_HOME").map(PathBuf::from),
            std::env::var_os("LOCALAPPDATA").map(PathBuf::from),
        )
        .ok_or(ConfigError::NoHome)?;
        // Only a Motus with the server carries over: it has SQLite to copy the database whole.
        #[cfg(feature = "server")]
        if let Some(old) = old_home() {
            let _ = carry_over(&old, &dir);
        }
        Ok(Self::under(&dir))
    }

    pub fn under(dir: &Path) -> Self {
        Self {
            dir: dir.to_path_buf(),
            config: dir.join("config.toml"),
            recording_retention: dir.join("recording-retention.toml"),
            token: dir.join("token.dpapi"),
            ai_key: dir.join("ai_key.dpapi"),
            operations: dir.join("operations.sqlite"),
            audit: dir.join("audit.jsonl"),
            legacy_token: dir.join("token"),
            journal: dir.join("operations.jsonl"),
            steps: dir.join("steps.jsonl"),
            recordings: dir.join("recordings"),
            evidence: dir.join("evidence"),
            emergency_stop: dir.join("emergency_stop"),
            prompts: dir.join("debug").join("prompts"),
        }
    }
}

fn io(path: &Path) -> impl FnOnce(std::io::Error) -> ConfigError + '_ {
    move |source| ConfigError::Io {
        path: path.to_path_buf(),
        source,
    }
}

impl Config {
    /// Reads `config.toml`, writing the defaults first when it does not exist.
    pub fn load_or_create(paths: &Paths) -> Result<Self, ConfigError> {
        std::fs::create_dir_all(&paths.dir).map_err(io(&paths.dir))?;
        if !paths.config.exists() {
            let text = Self::default().to_toml()?;
            std::fs::write(&paths.config, text).map_err(io(&paths.config))?;
        }
        let text = std::fs::read_to_string(&paths.config).map_err(io(&paths.config))?;
        let mut config = Self::parse(&text).map_err(|e| match e {
            ConfigError::Parse { message, .. } => ConfigError::Parse {
                path: paths.config.clone(),
                message,
            },
            other => other,
        })?;
        if !paths.recording_retention.exists() {
            let defaults =
                toml::to_string_pretty(&RecordingRetention::default()).map_err(|error| {
                    ConfigError::Parse {
                        path: paths.recording_retention.clone(),
                        message: error.to_string(),
                    }
                })?;
            std::fs::write(&paths.recording_retention, defaults)
                .map_err(io(&paths.recording_retention))?;
        }
        let retention_text = std::fs::read_to_string(&paths.recording_retention)
            .map_err(io(&paths.recording_retention))?;
        config.recording_retention =
            toml::from_str(&retention_text).map_err(|error| ConfigError::Parse {
                path: paths.recording_retention.clone(),
                message: format!("{error} (Motus {})", env!("CARGO_PKG_VERSION")),
            })?;
        if !(1..=3650).contains(&config.recording_retention.max_age_days)
            || config.recording_retention.max_total_mib == 0
        {
            return Err(ConfigError::Parse {
                path: paths.recording_retention.clone(),
                message: "max_age_days must be 1 to 3650 and max_total_mib must be at least 1"
                    .into(),
            });
        }
        for warning in &config.warnings {
            tracing::warn!(path = %paths.config.display(), "{warning}");
        }
        if config.sets_idle_jiggle() {
            tracing::warn!(
                path = %paths.config.display(),
                "[idle] is deprecated and ignored: Motus no longer moves the pointer when the computer is idle; remove the section (support ends 2026-12-31)"
            );
        }
        Ok(config)
    }

    /// Whether the file asks for the old idle jiggle (`jiggle_after_seconds` other than 0).
    /// Nothing acts on it; it only decides whether the deprecation warning is logged.
    fn sets_idle_jiggle(&self) -> bool {
        self.idle.jiggle_after_seconds != 0
    }

    pub fn parse(text: &str) -> Result<Self, ConfigError> {
        let refused = |e: toml::de::Error| ConfigError::Parse {
            path: PathBuf::new(),
            // The program that refused, since a file may be written for a newer one (BUG-083).
            message: format!("{e} (Motus {})", env!("CARGO_PKG_VERSION")),
        };
        // A key or section this Motus does not know is left out and named in `warnings`: a file
        // written for a newer Motus still starts an older one (BUG-083). The sections that guard
        // privacy and safety (`[policy]`, `[acquisition]`, `[ai]`, `[recording]`) still refuse one,
        // since a mistyped key there would fall back to a looser default (Codex).
        let mut unknown = Vec::new();
        let read = toml::Deserializer::parse(text).map_err(refused)?;
        let mut config: Self =
            serde_ignored::deserialize(read, |path| unknown.push(path.to_string()))
                .map_err(refused)?;
        for key in unknown {
            config.warnings.push(format!(
                "{key} is not a setting Motus {} knows; it was left out",
                env!("CARGO_PKG_VERSION")
            ));
        }
        config.settle_cosmetic();
        // The live tests of the test VM write a short wait; nothing else may.
        config.settle_away(if cfg!(test) { 5 } else { AWAY_AFTER_SECONDS });
        config.validate()?;
        Ok(config)
    }

    /// Raises a wait shorter than `least` to 30 seconds and says so in `warnings`: a file written
    /// before the rule still starts Motus, and never with the short wait (BUG-369).
    fn settle_away(&mut self, least: u64) {
        let asked = self.activity.resume_after_seconds;
        if asked < least {
            self.warnings.push(format!(
                "activity.resume_after_seconds = {asked} is refused: Motus does nothing until the person has been away for {AWAY_AFTER_SECONDS} s; {AWAY_AFTER_SECONDS} is used"
            ));
            self.activity.resume_after_seconds = AWAY_AFTER_SECONDS;
        }
    }

    /// Replaces each cosmetic setting out of range (how the glow and the recordings look) by its
    /// default and names it in `warnings`. Such a value must not take the desktop tools away:
    /// a file written for a newer Motus, whose ranges are wider, still starts an older one.
    fn settle_cosmetic(&mut self) {
        let defaults = Self::default();
        let mut set_aside = |name: &str, value: String, range: String, default: String| {
            self.warnings.push(format!(
                "{name} = {value} is out of range ({range}); {default} is used"
            ));
        };
        let border = self.indicator.border_pixels;
        if border != 0 && !BORDER_PIXELS.contains(&border) {
            let range = format!("0 or {} to {}", BORDER_PIXELS.start(), BORDER_PIXELS.end());
            let default = defaults.indicator.border_pixels;
            set_aside(
                "indicator.border_pixels",
                border.to_string(),
                range,
                default.to_string(),
            );
            self.indicator.border_pixels = default;
        }
        let lead = self.indicator.border_lead_ms;
        if lead > BORDER_MS_MAX {
            let default = defaults.indicator.border_lead_ms;
            set_aside(
                "indicator.border_lead_ms",
                lead.to_string(),
                format!("0 to {BORDER_MS_MAX}"),
                default.to_string(),
            );
            self.indicator.border_lead_ms = default;
        }
        let linger = self.indicator.border_linger_ms;
        if linger > BORDER_LINGER_MAX {
            let default = defaults.indicator.border_linger_ms;
            set_aside(
                "indicator.border_linger_ms",
                linger.to_string(),
                format!("0 to {BORDER_LINGER_MAX}"),
                default.to_string(),
            );
            self.indicator.border_linger_ms = default;
        }
        for (name, value, default) in [
            (
                "indicator.colour_tools",
                &mut self.indicator.colour_tools,
                &defaults.indicator.colour_tools,
            ),
            (
                "indicator.colour_hybrid",
                &mut self.indicator.colour_hybrid,
                &defaults.indicator.colour_hybrid,
            ),
            (
                "indicator.colour_agent",
                &mut self.indicator.colour_agent,
                &defaults.indicator.colour_agent,
            ),
        ] {
            if rgb(value).is_none() {
                set_aside(
                    name,
                    format!("{value:?}"),
                    "#RRGGBB".into(),
                    default.clone(),
                );
                value.clone_from(default);
            }
        }
        let fps = self.recording.frames_per_second;
        if !RECORDING_FPS.contains(&fps) {
            let range = format!("{} to {}", RECORDING_FPS.start(), RECORDING_FPS.end());
            let default = defaults.recording.frames_per_second;
            set_aside(
                "recording.frames_per_second",
                fps.to_string(),
                range,
                default.to_string(),
            );
            self.recording.frames_per_second = default;
        }
    }

    fn validate(&self) -> Result<(), ConfigError> {
        if !(1..=365).contains(&self.acquisition.spool_days) {
            return Err(ConfigError::Invalid(
                "acquisition.spool_days must be 1 to 365".into(),
            ));
        }
        if self.server.port == 0 {
            return Err(ConfigError::Invalid("server.port must not be 0".into()));
        }
        if let Some(why) = self.policy.invalid() {
            return Err(ConfigError::Invalid(why));
        }
        if self.ai.base_url.len() <= "https://".len() || !self.ai.base_url.starts_with("https://") {
            return Err(ConfigError::Invalid(
                "ai.base_url must be an https:// address".into(),
            ));
        }
        let route = is_route;
        if !route(&self.ai.model) {
            return Err(ConfigError::Invalid(
                "ai.model must be anthropic/<tier>, for example anthropic/fast; no other provider is used"
                    .into(),
            ));
        }
        if !self.ai.vision_model.is_empty() && !route(&self.ai.vision_model) {
            return Err(ConfigError::Invalid(
                "ai.vision_model must be empty or anthropic/<tier>, for example anthropic/smart; no \
                 other provider is used"
                    .into(),
            ));
        }
        Ok(())
    }

    pub fn to_toml(&self) -> Result<String, ConfigError> {
        toml::to_string_pretty(self).map_err(|e| ConfigError::Invalid(e.to_string()))
    }

    #[cfg_attr(
        not(feature = "server"),
        allow(dead_code, reason = "used by the MCP server only")
    )]
    pub fn endpoint(&self) -> String {
        format!("http://127.0.0.1:{}/mcp", self.server.port)
    }
}

#[cfg_attr(
    not(feature = "server"),
    allow(dead_code, reason = "used by the MCP server only")
)]
/// The MCP bearer token. Its `Debug` and `Display` never show the value.
#[derive(Clone, PartialEq, Eq)]
pub struct Token(String);

#[cfg_attr(
    not(feature = "server"),
    allow(dead_code, reason = "used by the MCP server only")
)]
impl Token {
    /// Reads the sealed token, creating a fresh 256-bit token when there is none. A plain
    /// token left by an earlier version is sealed and its plain file removed, keeping the same
    /// value so an existing Claude Code registration still works. `seal` and `open` are the
    /// at-rest protection (DPAPI in the program, a stand-in in tests).
    pub fn load_or_create(
        paths: &Paths,
        seal: impl Fn(&[u8]) -> Result<Vec<u8>, String>,
        open: impl Fn(&[u8]) -> Result<Vec<u8>, String>,
    ) -> Result<Self, ConfigError> {
        std::fs::create_dir_all(&paths.dir).map_err(io(&paths.dir))?;
        if let Ok(sealed) = std::fs::read(&paths.token) {
            match open(&sealed).map(|plain| Self::parse(&plain)) {
                Ok(Some(token)) => return Ok(token),
                // Unreadable (another user, another machine, damage): a new token is made and
                // `motus mcp setup` must be run again.
                Ok(None) | Err(_) => {
                    tracing::warn!(path = %paths.token.display(), "token could not be read; a new one is made");
                }
            }
        }
        let legacy = std::fs::read(&paths.legacy_token)
            .ok()
            .and_then(|plain| Self::parse(&plain));
        let token = match legacy {
            Some(token) => token,
            None => Self::generate()?,
        };
        let sealed = seal(token.0.as_bytes())
            .map_err(|e| ConfigError::Invalid(format!("the token could not be protected: {e}")))?;
        std::fs::write(&paths.token, sealed).map_err(io(&paths.token))?;
        if paths.legacy_token.exists() {
            std::fs::remove_file(&paths.legacy_token).map_err(io(&paths.legacy_token))?;
        }
        Ok(token)
    }

    /// A fresh random token that is never stored, for a test that serves HTTP.
    #[cfg(test)]
    pub(crate) fn random_for_tests() -> Self {
        Self::generate().expect("OS randomness")
    }

    fn parse(plain: &[u8]) -> Option<Self> {
        let value = std::str::from_utf8(plain).ok()?.trim();
        (value.len() == 64 && value.bytes().all(|b| b.is_ascii_hexdigit()))
            .then(|| Self(value.to_owned()))
    }
    fn generate() -> Result<Self, ConfigError> {
        let mut bytes = [0u8; 32];
        getrandom::fill(&mut bytes)
            .map_err(|e| ConfigError::Invalid(format!("no OS randomness for the token: {e}")))?;
        Ok(Self(bytes.iter().map(|b| format!("{b:02x}")).collect()))
    }

    /// The value, for the one place that needs it: the `Authorization` check and setup.
    pub fn expose(&self) -> &str {
        &self.0
    }

    /// Whether an `Authorization` header value carries this token. Compares every byte so the
    /// time taken does not reveal how much of a guess was right.
    pub fn matches_header(&self, header: &[u8]) -> bool {
        let Some(given) = header.strip_prefix(b"Bearer ") else {
            return false;
        };
        let want = self.0.as_bytes();
        if given.len() != want.len() {
            return false;
        }
        given
            .iter()
            .zip(want)
            .fold(0u8, |acc, (a, b)| acc | (a ^ b))
            == 0
    }
}

impl fmt::Debug for Token {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Token(<redacted>)")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("motus-config-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn defaults_round_trip() {
        let text = Config::default().to_toml().expect("serializes");
        assert_eq!(Config::parse(&text).expect("parses"), Config::default());
    }

    #[test]
    fn partial_files_take_defaults() {
        let c = Config::parse("[server]\nport = 5000\n").expect("parses");
        assert_eq!(c.server.port, 5000);
        assert_eq!(c.activity.resume_after_seconds, 30);
        assert_eq!(c.endpoint(), "http://127.0.0.1:5000/mcp");
        // Not set: agent with a stored key, hybrid without one.
        assert_eq!(c.server.mode, None);
        assert_eq!(c.server.mode_with(true), Mode::Agent);
        assert_eq!(c.server.mode_with(false), Mode::Hybrid);
    }

    #[test]
    fn the_mode_is_read_by_name_and_an_unknown_one_is_refused() {
        for (text, mode) in [
            ("tools", Mode::Tools),
            ("agent", Mode::Agent),
            ("hybrid", Mode::Hybrid),
        ] {
            let c = Config::parse(&format!("[server]\nmode = \"{text}\"\n")).expect("parses");
            assert_eq!(c.server.mode, Some(mode));
            assert_eq!(c.server.mode_with(true).name(), text);
            assert_eq!(
                c.server.mode_with(false),
                mode,
                "a mode set is kept with or without a key"
            );
        }
        assert!(Config::parse("[server]\nmode = \"\"\n").is_err());
        assert!(Config::parse("[server]\nmode = \"Tools\"\n").is_err());
        assert!(Config::parse("[server]\nmode = \"both\"\n").is_err());
    }

    /// M-55: pictures go to `[ai] vision_model` when it is set, else to `[ai] model`; a value
    /// that is not an anthropic route refuses the file like `ai.model`.
    #[test]
    fn pictures_take_the_vision_route_when_one_is_set() {
        assert_eq!(Config::default().ai.vision_route(), "anthropic/fast");
        // Unset, it is not written: a Motus that does not know the key still reads the file (Codex).
        let written = Config::default().to_toml().expect("writes");
        assert!(!written.contains("vision_model"), "{written}");
        let c = Config::parse("[ai]\nvision_model = \"anthropic/smart\"\n").expect("parses");
        assert_eq!(c.ai.vision_route(), "anthropic/smart");
        assert_eq!(c.ai.model, "anthropic/fast");
        let c = Config::parse("[ai]\nmodel = \"anthropic/medium\"\nvision_model = \"\"\n")
            .expect("parses");
        assert_eq!(c.ai.vision_route(), "anthropic/medium");
        for bad in ["openai/gpt", "anthropic/", "anthropic/Smart", "smart"] {
            match Config::parse(&format!("[ai]\nvision_model = \"{bad}\"\n")) {
                Err(ConfigError::Invalid(why)) => assert!(why.contains("ai.vision_model"), "{why}"),
                other => panic!("{bad:?} accepted: {other:?}"),
            }
        }
    }

    #[test]
    fn rejects_unknown_and_invalid_values() {
        // An unknown key of [policy] still refuses the file, naming this program's version.
        match Config::parse("[policy]\nlevle = 0\n") {
            Err(ConfigError::Parse { message, .. }) => {
                assert!(message.contains("levle"), "{message}");
                assert!(message.contains(env!("CARGO_PKG_VERSION")), "{message}");
            }
            other => panic!("{other:?}"),
        }
        // So do the other sections where a mistyped key would leave a looser default (Codex).
        for strict in [
            "[acquisition]\nmark_reed = \"deny\"\n",
            "[ai]\npictures_to_modle = false\n",
            "[recording]\nenabeld = false\n",
        ] {
            assert!(
                matches!(Config::parse(strict), Err(ConfigError::Parse { .. })),
                "{strict}"
            );
        }
        assert!(matches!(
            Config::parse("[server]\nport = 0\n"),
            Err(ConfigError::Invalid(_))
        ));
    }

    /// BUG-369: a wait under 30 seconds is not used, whatever the file says, and Motus still starts.
    #[test]
    fn a_wait_under_thirty_seconds_is_raised_and_named() {
        for (asked, used, warned) in [(1, 30, 1), (29, 30, 1), (30, 30, 0), (31, 31, 0)] {
            let mut c = Config::default();
            c.activity.resume_after_seconds = asked;
            c.settle_away(AWAY_AFTER_SECONDS);
            assert_eq!(c.activity.resume_after_seconds, used, "{asked}");
            assert_eq!(c.warnings.len(), warned, "{asked}: {:?}", c.warnings);
        }
    }

    /// BUG-083: a key, a nested key or a section this Motus does not know is left out with a
    /// warning naming it; the rest of the file is read as written.
    #[test]
    fn a_setting_this_motus_does_not_know_is_a_warning_not_a_refusal() {
        let c = Config::parse(
            "mode_v9 = \"x\"\n[server]\nprot = 1\nport = 5000\n[future]\nanything = true\n",
        )
        .expect("an unknown setting must not stop Motus");
        assert_eq!(c.server.port, 5000);
        let mut named: Vec<&str> = c
            .warnings
            .iter()
            .map(|w| w.split(' ').next().unwrap_or_default())
            .collect();
        named.sort_unstable();
        assert_eq!(
            named,
            ["future", "mode_v9", "server.prot"],
            "{:?}",
            c.warnings
        );
        assert!(
            c.warnings
                .iter()
                .all(|w| w.contains(env!("CARGO_PKG_VERSION")))
        );
        // A known file warns of nothing.
        assert!(
            Config::parse("[server]\nport = 5000\n")
                .unwrap()
                .warnings
                .is_empty()
        );
    }

    #[test]
    fn an_old_file_with_the_idle_section_still_parses_and_nothing_reads_it() {
        let old = Config::parse(
            "[server]\nport = 5000\n[idle]\njiggle_after_seconds = 90\njiggle_pixels = 2\njiggle_gestures = true\n",
        )
        .expect("an existing file with [idle] must start");
        assert_eq!(old.server.port, 5000);
        assert_eq!(old.idle.jiggle_after_seconds, 90);
        assert!(old.sets_idle_jiggle());
        // Any value is accepted: it is ignored.
        for odd in [
            "[idle]\njiggle_after_seconds = 10\n",
            "[idle]\njiggle_pixels = 0\n",
            "[idle]\njiggle_pixels = 11\n",
        ] {
            assert!(Config::parse(odd).is_ok(), "{odd}");
        }
        // Without the section, or with the jiggle at 0, there is nothing to warn about.
        let none = Config::parse("[server]\nport = 5000\n").expect("parses");
        assert!(!none.sets_idle_jiggle());
        let off = Config::parse("[idle]\njiggle_after_seconds = 0\n").expect("parses");
        assert!(!off.sets_idle_jiggle());
        // A new file never carries the section.
        let text = Config::default().to_toml().expect("serializes");
        assert!(!text.contains("idle"), "{text}");
        assert!(!text.contains("jiggle"), "{text}");
    }

    #[test]
    fn every_notification_is_off_by_default_and_each_turns_on_with_its_key() {
        // Operator, 2026-12-11: the notifications are born off, and a key of the file turns each on.
        let born = Config::default().indicator;
        assert!(!born.announce_callers && !born.announce_acts && !born.announce_notices);
        // A file written before the keys existed gets the defaults.
        let old = Config::parse("[indicator]\nborder_pixels = 5\n").expect("parses");
        assert!(!old.indicator.announce_callers && !old.indicator.announce_notices);
        assert_eq!(old.indicator.border_pixels, 5);
        for key in ["announce_callers", "announce_acts", "announce_notices"] {
            let on = Config::parse(&format!("[indicator]\n{key} = true\n")).expect("parses");
            let set = [
                on.indicator.announce_callers,
                on.indicator.announce_acts,
                on.indicator.announce_notices,
            ];
            assert_eq!(
                set.iter().filter(|on| **on).count(),
                1,
                "{key} turns on only itself"
            );
            assert_eq!(on.indicator.border_pixels, 40);
        }
        // `motus config` prints this text.
        let shown = Config::default().to_toml().expect("serializes");
        assert!(shown.contains("announce_callers = false"), "{shown}");
        assert!(shown.contains("announce_notices = false"), "{shown}");
    }

    #[test]
    fn the_action_glow_defaults_to_forty_pixels_and_has_bounds() {
        assert_eq!(Config::default().indicator.border_pixels, 40);
        // The border is seen half a second before an act and stays five seconds after it.
        assert_eq!(
            (
                Config::default().indicator.border_lead_ms,
                Config::default().indicator.border_linger_ms
            ),
            (500, 5000)
        );
        let still = Config::parse("[indicator]\nborder_lead_ms = 0\nborder_linger_ms = 0\n")
            .expect("0 is the old behaviour");
        assert_eq!(
            (
                still.indicator.border_lead_ms,
                still.indicator.border_linger_ms
            ),
            (0, 0)
        );
        let off = Config::parse("[indicator]\nborder_pixels = 0\n").expect("0 is off");
        assert_eq!(off.indicator.border_pixels, 0);
        assert!(off.warnings.is_empty());
        for ok in [2, 120] {
            let text = format!("[indicator]\nborder_pixels = {ok}\n");
            let c = Config::parse(&text).expect("in range");
            assert_eq!(c.indicator.border_pixels, ok);
            assert!(c.warnings.is_empty(), "{ok}: {:?}", c.warnings);
        }
        for ms in [0, 2000] {
            let text = format!(
                "[indicator]\nborder_lead_ms = {ms}\nborder_linger_ms = {linger}\n",
                linger = ms * 15 / 2
            );
            assert!(Config::parse(&text).expect("in range").warnings.is_empty());
        }
    }

    #[test]
    fn a_cosmetic_setting_out_of_range_takes_its_default_and_a_warning_and_never_stops_motus() {
        // BUG-046: one of these stopped every Motus process, the MCP server included.
        for (text, warned) in [
            (
                "[indicator]\nborder_pixels = 1\n",
                "indicator.border_pixels = 1",
            ),
            (
                "[indicator]\nborder_pixels = 121\n",
                "indicator.border_pixels = 121",
            ),
            (
                "[indicator]\nborder_pixels = -3\n",
                "indicator.border_pixels = -3",
            ),
            (
                "[indicator]\nborder_lead_ms = 2001\n",
                "indicator.border_lead_ms = 2001",
            ),
            (
                "[indicator]\nborder_linger_ms = 15001\n",
                "indicator.border_linger_ms = 15001",
            ),
            (
                "[recording]\nframes_per_second = 0\n",
                "recording.frames_per_second = 0",
            ),
            (
                "[recording]\nframes_per_second = 16\n",
                "recording.frames_per_second = 16",
            ),
        ] {
            let c = Config::parse(text).expect("a cosmetic value never refuses the file");
            assert_eq!(c.warnings.len(), 1, "{text}: {:?}", c.warnings);
            assert!(c.warnings[0].starts_with(warned), "{:?}", c.warnings);
            assert_eq!(c.indicator, Config::default().indicator, "{text}");
            assert_eq!(c.recording, Config::default().recording, "{text}");
        }
        let c = Config::parse("[indicator]\nborder_pixels = 400\n").expect("parses");
        assert_eq!(
            c.warnings,
            ["indicator.border_pixels = 400 is out of range (0 or 2 to 120); 40 is used"]
        );
        // The other settings in the file are kept.
        let c = Config::parse(
            "[server]\nport = 5000\n[indicator]\nborder_pixels = 400\nannounce_callers = false\n",
        )
        .expect("parses");
        assert_eq!(c.server.port, 5000);
        assert!(!c.indicator.announce_callers);
        // A setting that is not cosmetic still refuses the file, and says which.
        assert!(matches!(
            Config::parse("[indicator]\nborder_pixels = 400\n[server]\nport = 0\n"),
            Err(ConfigError::Invalid(why)) if why.contains("server.port")
        ));
        // The warnings are never written back.
        let shown = c.to_toml().expect("serializes");
        assert!(!shown.contains("warnings"), "{shown}");
    }

    #[test]
    fn first_launch_writes_the_file_then_reads_it() {
        let dir = temp("first");
        let paths = Paths::under(&dir);
        let c = Config::load_or_create(&paths).expect("created");
        assert_eq!(c, Config::default());
        assert!(paths.config.exists());
        assert!(paths.recording_retention.exists());
        let config_text = std::fs::read_to_string(&paths.config).expect("main config");
        assert!(!config_text.contains("max_age_days"), "{config_text}");
        let retention_text =
            std::fs::read_to_string(&paths.recording_retention).expect("retention config");
        assert!(
            retention_text.contains("max_total_mib = 2048"),
            "{retention_text}"
        );
        std::fs::write(
            &paths.recording_retention,
            "max_age_days = 14\nmax_total_mib = 1024\n",
        )
        .expect("retention settings");
        let configured = Config::load_or_create(&paths).expect("retention settings read");
        assert_eq!(configured.recording_retention.max_age_days, 14);
        assert_eq!(configured.recording_retention.max_total_mib, 1024);
        std::fs::write(&paths.config, "[server]\nport = 6000\n").expect("write");
        assert_eq!(
            Config::load_or_create(&paths).expect("read").server.port,
            6000
        );
        std::fs::write(&paths.config, "nonsense =").expect("write");
        let err = Config::load_or_create(&paths).expect_err("broken file");
        assert!(err.to_string().contains("config.toml"), "{err}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn token_is_created_once_and_kept() {
        let dir = temp("token");
        let paths = Paths::under(&dir);
        let a = Token::load_or_create(&paths, seal, open).expect("created");
        let b = Token::load_or_create(&paths, seal, open).expect("read");
        assert_eq!(a, b);
        assert_eq!(a.expose().len(), 64);
        let on_disk = std::fs::read(&paths.token).expect("sealed file");
        assert!(
            !on_disk.windows(8).any(|w| w == &a.expose().as_bytes()[..8]),
            "plaintext on disk"
        );
        std::fs::write(&paths.token, "short").expect("write");
        let c = Token::load_or_create(&paths, seal, open).expect("replaced");
        assert_ne!(c, a);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A stand-in for DPAPI: reversible, and never the plaintext.
    fn seal(p: &[u8]) -> Result<Vec<u8>, String> {
        Ok(p.iter().map(|b| b ^ 0x5A).rev().collect())
    }
    fn open(s: &[u8]) -> Result<Vec<u8>, String> {
        Ok(s.iter().rev().map(|b| b ^ 0x5A).collect())
    }

    #[test]
    fn a_plain_token_from_an_earlier_version_is_sealed_with_the_same_value() {
        let dir = temp("legacy");
        let paths = Paths::under(&dir);
        std::fs::create_dir_all(&dir).expect("dir");
        let old = "cd".repeat(32);
        std::fs::write(&paths.legacy_token, format!("{old}\n")).expect("legacy");
        let t = Token::load_or_create(&paths, seal, open).expect("migrated");
        assert_eq!(t.expose(), old);
        assert!(!paths.legacy_token.exists(), "plain file left behind");
        assert_eq!(
            open(&std::fs::read(&paths.token).expect("sealed")).expect("open"),
            old.as_bytes()
        );
        // An unreadable sealed file yields a new token rather than a failure.
        let t2 = Token::load_or_create(&paths, seal, |_| Err("other user".into())).expect("new");
        assert_ne!(t2, t);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn token_never_prints_and_matches_only_the_exact_bearer() {
        let t = Token("ab".repeat(32));
        assert_eq!(format!("{t:?}"), "Token(<redacted>)");
        let good = format!("Bearer {}", "ab".repeat(32));
        assert!(t.matches_header(good.as_bytes()));
        assert!(!t.matches_header("ab".repeat(32).as_bytes()));
        assert!(!t.matches_header(format!("Bearer {}", "ac".repeat(32)).as_bytes()));
        assert!(!t.matches_header(b"Bearer short"));
    }

    #[test]
    fn the_acquisition_section_lists_requesters_and_whether_a_message_may_be_opened() {
        let none = Config::default().acquisition;
        assert!(none.requesters.is_empty());
        assert_eq!(none.mark_read, MarkRead::Allow);
        let set = Config::parse("[acquisition]\nmark_read = \"deny\"\n[acquisition.requesters]\nsounding = [\"gmail\"]\n")
            .expect("a valid section");
        assert_eq!(set.acquisition.mark_read, MarkRead::Deny);
        assert_eq!(set.acquisition.requesters["sounding"], ["gmail"]);
        assert!(Config::parse("[acquisition]\nmark_read = \"sometimes\"\n").is_err());
        assert!(none.origins.is_empty());
        let here = Config::parse("[acquisition.origins]\ngmail = \"http://127.0.0.1:8123\"\n")
            .expect("an origin");
        assert_eq!(here.acquisition.origins["gmail"], "http://127.0.0.1:8123");
        assert_eq!(none.spool_days, 7);
        assert_eq!(
            Config::parse(
                "[acquisition]
spool_days = 1
"
            )
            .expect("one day")
            .acquisition
            .spool_days,
            1
        );
        assert_eq!(
            Config::parse(
                "[acquisition]
spool_days = 365
"
            )
            .expect("a year")
            .acquisition
            .spool_days,
            365
        );
        assert!(
            Config::parse(
                "[acquisition]
spool_days = 0
"
            )
            .is_err()
        );
        assert!(
            Config::parse(
                "[acquisition]
spool_days = 366
"
            )
            .is_err()
        );
        assert!(
            Config::parse(
                "[acquisition]
spool_days = -1
"
            )
            .is_err()
        );
    }
}

/// Reads any TOML value as text, so that a colour written as a number or a table reaches
/// `settle_cosmetic`, which replaces it with its default and a warning, instead of stopping Motus.
fn any_text<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<String, D::Error> {
    let value = <toml::Value as serde::Deserialize>::deserialize(deserializer)?;
    Ok(match value {
        toml::Value::String(text) => text,
        other => other.to_string(),
    })
}

/// A colour written `#RRGGBB` (the `#` may be left out), as red, green and blue.
pub fn rgb(text: &str) -> Option<[u8; 3]> {
    let hex = text.trim();
    let hex = hex.strip_prefix('#').unwrap_or(hex);
    if hex.len() != 6 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let part = |at: usize| u8::from_str_radix(&hex[at..at + 2], 16).ok();
    Some([part(0)?, part(2)?, part(4)?])
}

/// `colour` written as `config.toml` holds it: `#RRGGBB`, upper case.
#[cfg_attr(
    not(feature = "server"),
    allow(dead_code, reason = "the tray of the server sets the glow")
)]
pub fn hex(colour: [u8; 3]) -> String {
    format!("#{:02X}{:02X}{:02X}", colour[0], colour[1], colour[2])
}

/// Writes `indicator.<key> = value` into the configuration file at `path` and keeps every other
/// line, comment and order the person wrote (BACKLOG M-42). The file and its `[indicator]` table
/// are made when missing. The new text goes to a file beside it first and then takes its name,
/// so a failure never leaves half a file.
#[cfg(feature = "server")]
pub fn set_indicator(
    path: &Path,
    key: &str,
    value: impl Into<toml_edit::Value>,
) -> Result<(), String> {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(format!("{}: {e}", path.display())),
    };
    let mut document: toml_edit::DocumentMut = text
        .parse()
        .map_err(|e| format!("{}: {e}", path.display()))?;
    let Some(indicator) = document
        .entry("indicator")
        .or_insert(toml_edit::table())
        .as_table_like_mut()
    else {
        return Err(format!("{}: indicator is not a table", path.display()));
    };
    // A key already there keeps its place and the comment above it: only its value changes.
    let mut value: toml_edit::Value = value.into();
    match indicator
        .get_mut(key)
        .and_then(toml_edit::Item::as_value_mut)
    {
        Some(old) => {
            *value.decor_mut() = old.decor().clone();
            *old = value;
        }
        None => {
            indicator.insert(key, toml_edit::value(value));
        }
    }
    let beside = path.with_extension("toml.new");
    std::fs::write(&beside, document.to_string())
        .map_err(|e| format!("{}: {e}", beside.display()))?;
    std::fs::rename(&beside, path).map_err(|e| {
        let _ = std::fs::remove_file(&beside);
        format!("{}: {e}", path.display())
    })
}

#[cfg(all(test, feature = "server"))]
mod write_tests {
    use super::*;

    #[test]
    fn one_setting_is_written_and_the_rest_of_the_file_is_kept() {
        let folder =
            std::env::temp_dir().join(format!("motus-set-indicator-{}", std::process::id()));
        std::fs::create_dir_all(&folder).expect("folder");
        let path = folder.join("config.toml");
        std::fs::write(
            &path,
            "# mine\n[server]\nport = 47321\n\n[indicator]\n# the glow\nborder_pixels = 3\n",
        )
        .expect("write");
        set_indicator(&path, "border_pixels", 40_i64).expect("set");
        set_indicator(&path, "colour_agent", hex([0xCC, 0x79, 0xA7])).expect("set");
        let text = std::fs::read_to_string(&path).expect("read");
        assert!(
            text.starts_with("# mine\n[server]\nport = 47321\n"),
            "{text}"
        );
        assert!(text.contains("# the glow\nborder_pixels = 40\n"), "{text}");
        assert!(text.contains("colour_agent = \"#CC79A7\""), "{text}");
        let read = Config::parse(&text).expect("parses");
        assert_eq!(read.indicator.border_pixels, 40);
        assert_eq!(read.indicator.colour_agent, "#CC79A7");
        assert!(!folder.join("config.toml.new").exists());

        // No file yet: it is made with its table.
        let fresh = folder.join("fresh.toml");
        let _ = std::fs::remove_file(&fresh);
        set_indicator(&fresh, "border_pixels", 0_i64).expect("set");
        assert_eq!(
            Config::parse(&std::fs::read_to_string(&fresh).expect("read"))
                .expect("parses")
                .indicator
                .border_pixels,
            0
        );

        // A file that is not TOML is left as it is.
        std::fs::write(&path, "[indicator\n").expect("write");
        assert!(set_indicator(&path, "border_pixels", 40_i64).is_err());
        assert_eq!(
            std::fs::read_to_string(&path).expect("read"),
            "[indicator\n"
        );
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn a_colour_is_written_as_six_upper_case_digits() {
        assert_eq!(hex([0x00, 0x72, 0xB2]), "#0072B2");
        assert_eq!(rgb(&hex([0xF0, 0xE4, 0x42])), Some([0xF0, 0xE4, 0x42]));
    }
}

#[cfg(test)]
mod colour_tests {
    use super::*;

    #[test]
    fn a_colour_is_read_from_six_hex_digits_with_or_without_the_hash() {
        assert_eq!(rgb("#0072B2"), Some([0x00, 0x72, 0xB2]));
        assert_eq!(rgb(" e69f00 "), Some([0xE6, 0x9F, 0x00]));
        assert_eq!(rgb("#FFFFFF"), Some([0xFF; 3]));
        for bad in [
            "", "#", "#12345", "#1234567", "#GGGGGG", "#+12345", "blue", "#12 345",
        ] {
            assert_eq!(rgb(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn a_colour_that_is_not_one_takes_its_default_and_a_warning() {
        let config =
            Config::parse("[indicator]\ncolour_tools = \"azul\"\ncolour_agent = \"#112233\"\n")
                .expect("a cosmetic setting never stops Motus");
        assert_eq!(config.indicator.colour_tools, "#0072B2");
        assert_eq!(config.indicator.colour_agent, "#112233");
        assert_eq!(config.indicator.colour_hybrid, "#E69F00");
        assert_eq!(config.warnings.len(), 1, "{:?}", config.warnings);
        assert!(config.warnings[0].starts_with("indicator.colour_tools = \"azul\""));
        let number = Config::parse("[indicator]\ncolour_hybrid = 123\n")
            .expect("a colour that is not text never stops Motus either");
        assert_eq!(number.indicator.colour_hybrid, "#E69F00");
        assert_eq!(number.warnings.len(), 1, "{:?}", number.warnings);
    }
}

#[cfg(all(test, feature = "server"))]
mod home_tests {
    use super::*;

    #[test]
    fn the_folder_is_motus_home_else_local_app_data_and_nothing_without_either() {
        let local = PathBuf::from(r"C:\Users\x\AppData\Local");
        assert_eq!(
            home(Some(PathBuf::from(r"D:\m")), Some(local.clone())),
            Some(PathBuf::from(r"D:\m"))
        );
        assert_eq!(home(None, Some(local.clone())), Some(local.join("Motus")));
        assert_eq!(home(None, None), None);
    }

    #[test]
    fn the_carry_over_copies_what_is_missing_keeps_what_is_there_and_runs_once() {
        let root = std::env::temp_dir().join(format!("motus-carry-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let (old, new) = (root.join("old"), root.join("new"));
        std::fs::create_dir_all(old.join("recordings")).expect("old");
        std::fs::create_dir_all(&new).expect("new");
        std::fs::write(old.join("token.dpapi"), b"sealed").expect("write");
        std::fs::write(old.join("config.toml"), "[server]\nport = 1\n").expect("write");
        std::fs::write(old.join("recordings").join("a.mp4"), b"video").expect("write");
        std::fs::write(new.join("config.toml"), "[server]\nport = 2\n").expect("write");

        let carried = carry_over(&old, &new).expect("carry").expect("done");
        assert_eq!(carried.copied, 2);
        assert_eq!(carried.kept, ["config.toml"]);
        assert_eq!(
            std::fs::read(new.join("token.dpapi")).expect("read"),
            b"sealed"
        );
        assert_eq!(
            std::fs::read(new.join("recordings").join("a.mp4")).expect("read"),
            b"video"
        );
        // The new folder's own file is not overwritten, and the old folder is left as it was.
        assert_eq!(
            std::fs::read_to_string(new.join("config.toml")).expect("read"),
            "[server]\nport = 2\n"
        );
        assert_eq!(
            std::fs::read_to_string(old.join("config.toml")).expect("read"),
            "[server]\nport = 1\n"
        );
        assert!(old.join("token.dpapi").exists());
        let marker = std::fs::read_to_string(new.join(CARRIED)).expect("marker");
        assert!(marker.contains("2 files; 1 were already here"), "{marker}");
        assert!(marker.contains("kept config.toml"), "{marker}");
        assert!(!new.join("token.dpapi.carrying").exists());

        // Once the marker is there nothing is copied again, even what appears later.
        std::fs::write(old.join("late.txt"), b"late").expect("write");
        assert_eq!(carry_over(&old, &new).expect("carry"), None);
        assert!(!new.join("late.txt").exists());

        // No old folder: nothing to do, and no marker is made.
        let fresh = root.join("fresh");
        assert_eq!(
            carry_over(&root.join("absent"), &fresh).expect("carry"),
            None
        );
        assert!(!fresh.join(CARRIED).exists());
        let _ = std::fs::remove_dir_all(&root);
    }
}

#[cfg(all(test, feature = "server"))]
mod carry_sqlite_tests {
    use super::*;

    #[test]
    fn a_database_still_open_with_its_journal_is_carried_whole_and_its_journal_is_not_copied() {
        let root = std::env::temp_dir().join(format!("motus-carry-db-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let (old, new) = (root.join("old"), root.join("new"));
        std::fs::create_dir_all(&old).expect("old");
        // An older Motus holds the database open in WAL mode with a row not yet checkpointed.
        let open = rusqlite::Connection::open(old.join("operations.sqlite")).expect("open");
        open.execute_batch(
            "PRAGMA journal_mode = WAL; PRAGMA wal_autocheckpoint = 0;
             CREATE TABLE t (v TEXT); INSERT INTO t VALUES ('committed');",
        )
        .expect("write");
        assert!(old.join("operations.sqlite-wal").exists());

        let carried = carry_over(&old, &new).expect("carry").expect("done");
        assert_eq!(carried.copied, 1, "{carried:?}");
        assert!(!new.join("operations.sqlite-wal").exists());
        assert!(!new.join("operations.sqlite-shm").exists());
        let copy = rusqlite::Connection::open(new.join("operations.sqlite")).expect("copy");
        let v: String = copy
            .query_row("SELECT v FROM t", [], |row| row.get(0))
            .expect("the committed row is in the copy");
        assert_eq!(v, "committed");
        drop((open, copy));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_second_process_goes_on_without_the_carry_over_while_the_first_holds_its_lock() {
        let root = std::env::temp_dir().join(format!("motus-carry-lock-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let (old, new) = (root.join("old"), root.join("new"));
        std::fs::create_dir_all(&old).expect("old");
        std::fs::create_dir_all(&new).expect("new");
        std::fs::write(old.join("a.txt"), b"a").expect("write");
        let held = CarryLock::take(&new.join(CARRYING))
            .expect("take")
            .expect("held");
        assert_eq!(carry_over(&old, &new).expect("carry"), None);
        assert!(!new.join("a.txt").exists() && !new.join(CARRIED).exists());
        drop(held);
        assert_eq!(
            carry_over(&old, &new).expect("carry").expect("done").copied,
            1
        );
        assert!(!new.join(CARRYING).exists());
        let _ = std::fs::remove_dir_all(&root);
    }
}

#[cfg(all(test, feature = "server"))]
mod carry_name_tests {
    use super::*;

    #[test]
    fn a_file_named_like_a_database_that_is_not_one_is_copied_as_it_is() {
        let root = std::env::temp_dir().join(format!("motus-carry-fake-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let (old, new) = (root.join("old"), root.join("new"));
        std::fs::create_dir_all(&old).expect("old");
        std::fs::write(old.join("notes.sqlite"), b"not a database").expect("write");
        let carried = carry_over(&old, &new).expect("carry").expect("done");
        assert_eq!(carried.copied, 1);
        assert_eq!(
            std::fs::read(new.join("notes.sqlite")).expect("read"),
            b"not a database"
        );
        assert!(new.join(CARRIED).exists());
        let _ = std::fs::remove_dir_all(&root);
    }
}

#[cfg(all(test, feature = "server"))]
mod carry_conflict_tests {
    use super::*;

    #[test]
    fn a_file_where_the_old_folder_has_a_folder_is_kept_and_the_rest_is_copied() {
        let root = std::env::temp_dir().join(format!("motus-carry-clash-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let (old, new) = (root.join("old"), root.join("new"));
        std::fs::create_dir_all(old.join("recordings")).expect("old");
        std::fs::write(old.join("recordings").join("a.mp4"), b"v").expect("write");
        std::fs::write(old.join("audit.jsonl"), b"{}").expect("write");
        std::fs::create_dir_all(&new).expect("new");
        std::fs::write(new.join("recordings"), b"a file").expect("write");
        let carried = carry_over(&old, &new).expect("carry").expect("done");
        assert_eq!(carried.copied, 1);
        assert_eq!(carried.kept, ["recordings"]);
        assert!(new.join("audit.jsonl").exists() && new.join(CARRIED).exists());
        let _ = std::fs::remove_dir_all(&root);
    }
}
