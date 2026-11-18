//! Configuration (`config.toml`) and the MCP bearer token, both under the user's
//! `%APPDATA%\motus` (or `MOTUS_HOME` when set, which tests use).

use std::fmt;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// The default MCP port. Loopback only.
pub const DEFAULT_PORT: u16 = 47321;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    pub server: Server,
    pub activity: Activity,
    pub idle: Idle,
    pub indicator: Indicator,
    pub capture: Capture,
}

/// Screenshots taken around an action and returned with its result (MCP image content). Both
/// switches are off by default; a call can override them with its own `capture` argument.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Capture {
    /// Attach a capture of the monitor where the action landed after every action that
    /// completed.
    pub after_success: bool,
    /// Also capture that monitor before the action runs (the before image comes back even when
    /// the action does not complete). Implies the after capture.
    pub before_after: bool,
    /// Longest side of each captured image in pixels.
    pub max_side: u32,
}

impl Default for Capture {
    fn default() -> Self {
        Self {
            after_success: false,
            before_after: false,
            max_side: DEFAULT_CAPTURE_SIDE,
        }
    }
}

/// The default longest side of an image captured around an action.
pub const DEFAULT_CAPTURE_SIDE: u32 = 1568;

/// The smallest and largest `capture.max_side` accepted (the range `screen_capture` takes).
pub const CAPTURE_SIDE: std::ops::RangeInclusive<u32> = 256..=4096;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Server {
    /// TCP port on 127.0.0.1 where `/mcp` is served.
    pub port: u16,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Activity {
    /// Seconds without physical keyboard or mouse input before agent actions are accepted
    /// again after the person used the machine.
    pub resume_after_seconds: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Idle {
    /// Seconds with no input at all (person, agent or previous jiggle) before the pointer is
    /// nudged and put back; 0 turns the jiggle off.
    pub jiggle_after_seconds: u64,
    /// How far the nudge goes, in physical pixels.
    pub jiggle_pixels: i32,
}

impl Default for Idle {
    fn default() -> Self {
        Self {
            jiggle_after_seconds: 90,
            jiggle_pixels: 2,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Indicator {
    /// Thickness of the red border drawn around the monitor while an action runs, in physical
    /// pixels; 0 turns it off.
    pub border_pixels: i32,
}

impl Default for Indicator {
    fn default() -> Self {
        Self { border_pixels: 3 }
    }
}

/// The thinnest and thickest border accepted (besides 0, off).
pub const BORDER_PIXELS: std::ops::RangeInclusive<i32> = 2..=20;

/// The shortest jiggle period accepted: shorter would move the pointer under a person who is
/// reading.
pub const MIN_JIGGLE_AFTER_SECONDS: u64 = 30;

impl Default for Server {
    fn default() -> Self {
        Self { port: DEFAULT_PORT }
    }
}

impl Default for Activity {
    fn default() -> Self {
        Self {
            resume_after_seconds: 60,
        }
    }
}

/// The smallest accepted resume delay: below it, a person reaching for the mouse could lose
/// the race against the next agent action.
pub const MIN_RESUME_AFTER_SECONDS: u64 = 5;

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
    /// Where earlier versions kept the token in plain text; migrated and removed on start.
    pub legacy_token: PathBuf,
    /// The operation journal (`operations.jsonl`).
    pub journal: PathBuf,
}

impl Paths {
    pub fn locate() -> Result<Self, ConfigError> {
        let dir = std::env::var_os("MOTUS_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("APPDATA").map(|a| PathBuf::from(a).join("motus")))
            .ok_or(ConfigError::NoHome)?;
        Ok(Self::under(&dir))
    }

    pub fn under(dir: &Path) -> Self {
        Self {
            dir: dir.to_path_buf(),
            config: dir.join("config.toml"),
            token: dir.join("token.dpapi"),
            legacy_token: dir.join("token"),
            journal: dir.join("operations.jsonl"),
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
        Self::parse(&text).map_err(|e| match e {
            ConfigError::Parse { message, .. } => ConfigError::Parse {
                path: paths.config.clone(),
                message,
            },
            other => other,
        })
    }

    pub fn parse(text: &str) -> Result<Self, ConfigError> {
        let config: Self = toml::from_str(text).map_err(|e| ConfigError::Parse {
            path: PathBuf::new(),
            message: e.to_string(),
        })?;
        config.validate()?;
        Ok(config)
    }

    fn validate(&self) -> Result<(), ConfigError> {
        let idle = &self.idle;
        if idle.jiggle_after_seconds != 0 && idle.jiggle_after_seconds < MIN_JIGGLE_AFTER_SECONDS {
            return Err(ConfigError::Invalid(format!(
                "idle.jiggle_after_seconds must be 0 (off) or at least {MIN_JIGGLE_AFTER_SECONDS}"
            )));
        }
        if !(1..=10).contains(&idle.jiggle_pixels) {
            return Err(ConfigError::Invalid(
                "idle.jiggle_pixels must be 1 to 10".into(),
            ));
        }
        let border = self.indicator.border_pixels;
        if border != 0 && !BORDER_PIXELS.contains(&border) {
            return Err(ConfigError::Invalid(format!(
                "indicator.border_pixels must be 0 (off) or {} to {}",
                BORDER_PIXELS.start(),
                BORDER_PIXELS.end()
            )));
        }
        if !CAPTURE_SIDE.contains(&self.capture.max_side) {
            return Err(ConfigError::Invalid(format!(
                "capture.max_side must be {} to {}",
                CAPTURE_SIDE.start(),
                CAPTURE_SIDE.end()
            )));
        }
        if self.server.port == 0 {
            return Err(ConfigError::Invalid("server.port must not be 0".into()));
        }
        if self.activity.resume_after_seconds < MIN_RESUME_AFTER_SECONDS {
            return Err(ConfigError::Invalid(format!(
                "activity.resume_after_seconds must be at least {MIN_RESUME_AFTER_SECONDS}"
            )));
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
        assert_eq!(c.activity.resume_after_seconds, 60);
        assert_eq!(c.endpoint(), "http://127.0.0.1:5000/mcp");
    }

    #[test]
    fn rejects_unknown_and_invalid_values() {
        assert!(matches!(
            Config::parse("[server]\nprot = 1\n"),
            Err(ConfigError::Parse { .. })
        ));
        assert!(matches!(
            Config::parse("[server]\nport = 0\n"),
            Err(ConfigError::Invalid(_))
        ));
        assert!(matches!(
            Config::parse("[activity]\nresume_after_seconds = 1\n"),
            Err(ConfigError::Invalid(_))
        ));
        for bad in [
            "[idle]\njiggle_after_seconds = 10\n",
            "[idle]\njiggle_pixels = 0\n",
            "[idle]\njiggle_pixels = 11\n",
        ] {
            assert!(
                matches!(Config::parse(bad), Err(ConfigError::Invalid(_))),
                "{bad}"
            );
        }
    }

    #[test]
    fn idle_jiggle_defaults_on_and_can_be_turned_off() {
        let c = Config::default();
        assert_eq!((c.idle.jiggle_after_seconds, c.idle.jiggle_pixels), (90, 2));
        let off = Config::parse("[idle]\njiggle_after_seconds = 0\n").expect("parses");
        assert_eq!(off.idle.jiggle_after_seconds, 0);
        let slow = Config::parse("[idle]\njiggle_after_seconds = 30\n").expect("parses");
        assert_eq!(slow.idle.jiggle_after_seconds, 30);
    }

    #[test]
    fn the_action_border_defaults_to_three_pixels_and_has_bounds() {
        assert_eq!(Config::default().indicator.border_pixels, 3);
        let off = Config::parse("[indicator]\nborder_pixels = 0\n").expect("0 is off");
        assert_eq!(off.indicator.border_pixels, 0);
        for ok in [2, 20] {
            let text = format!("[indicator]\nborder_pixels = {ok}\n");
            assert_eq!(
                Config::parse(&text)
                    .expect("in range")
                    .indicator
                    .border_pixels,
                ok
            );
        }
        for bad in [1, 21, -3] {
            let text = format!("[indicator]\nborder_pixels = {bad}\n");
            assert!(Config::parse(&text).is_err(), "{bad} accepted");
        }
    }

    #[test]
    fn captures_around_actions_are_off_by_default_and_parse() {
        let d = Config::default().capture;
        assert!(!d.after_success && !d.before_after);
        assert_eq!(d.max_side, 1568);
        let c = Config::parse("[capture]\nafter_success = true\n").expect("parses");
        assert!(c.capture.after_success && !c.capture.before_after);
        assert_eq!(c.capture.max_side, 1568, "unset keys keep their defaults");
        let c = Config::parse("[capture]\nbefore_after = true\nmax_side = 800\n").expect("parses");
        assert!(c.capture.before_after && !c.capture.after_success);
        assert_eq!(c.capture.max_side, 800);
        assert!(
            Config::parse("[capture]\nafter = true\n").is_err(),
            "unknown key"
        );
    }

    #[test]
    fn the_capture_side_has_bounds() {
        for ok in [256, 4096] {
            let text = format!("[capture]\nmax_side = {ok}\n");
            assert!(Config::parse(&text).is_ok(), "{ok} refused");
        }
        for bad in [0, 255, 4097] {
            let text = format!("[capture]\nmax_side = {bad}\n");
            assert!(
                matches!(Config::parse(&text), Err(ConfigError::Invalid(_))),
                "{bad} accepted"
            );
        }
    }

    #[test]
    fn first_launch_writes_the_file_then_reads_it() {
        let dir = temp("first");
        let paths = Paths::under(&dir);
        let c = Config::load_or_create(&paths).expect("created");
        assert_eq!(c, Config::default());
        assert!(paths.config.exists());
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
}
