//! What decides in the window tools, kept apart from the Windows calls so each rule is tested
//! without touching a real window: which open window a name means, whether a window really came
//! to the front or went down to the taskbar (read back, never assumed), whether an elevated
//! window is in front of the input, and what `windows_list` says about the window in front.
//!
//! The Windows calls themselves are reached through [`WindowSystem`]; [`Real`] is the one
//! implementation that touches the desktop, and no test uses it.

#![cfg_attr(
    not(feature = "server"),
    allow(dead_code, reason = "parts are used by the MCP server's tools only")
)]

use serde::Serialize;
use serde_json::{Value, json};
use win32::Rect;
use win32::window::{self, Foreground, WindowId, WindowInfo, WindowState};

use crate::code;
use crate::desktop::Status;

// --- which window a name means -----------------------------------------------------------------

/// What the resolver reads of one window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Named<'a> {
    pub title: &'a str,
    /// The executable's file name (`notepad.exe`); `None` when Windows would not say.
    pub process: Option<&'a str>,
}

/// The answer: indexes into the list the caller gave.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Found {
    One(usize),
    Many(Vec<usize>),
    None,
}

/// `notepad.exe` and `Notepad.EXE` both become `notepad`.
fn stem(file: &str) -> String {
    let lower = file.trim().to_lowercase();
    lower
        .strip_suffix(".exe")
        .unwrap_or(&lower)
        .trim()
        .to_owned()
}

/// Resolves `name` (case-insensitive, trimmed, `.exe` optional) against `windows`. Tiers, the
/// first non-empty one decides: (1) the process file stem equals the name, (2) the title equals
/// the name, (3) the title contains the name. More than one window in the deciding tier is
/// `Many`, never a guess. An empty name finds nothing.
pub fn resolve(name: &str, windows: &[Named<'_>]) -> Found {
    let wanted = name.trim().to_lowercase();
    let wanted_stem = stem(&wanted);
    if wanted.is_empty() || wanted_stem.is_empty() {
        return Found::None;
    }
    let tiers: [&dyn Fn(&Named<'_>) -> bool; 3] = [
        &|w| w.process.is_some_and(|p| stem(p) == wanted_stem),
        &|w| w.title.trim().to_lowercase() == wanted,
        &|w| w.title.to_lowercase().contains(&wanted),
    ];
    for matches in tiers {
        let hits: Vec<usize> = windows
            .iter()
            .enumerate()
            .filter(|(_, w)| matches(w))
            .map(|(i, _)| i)
            .collect();
        match hits.as_slice() {
            [] => {}
            [one] => return Found::One(*one),
            _ => return Found::Many(hits),
        }
    }
    Found::None
}

/// The refusal for a name that fits more than one window or none: the candidates are ids and
/// process names, never titles, and nothing is activated.
pub fn name_refusal(found: &Found, windows: &[WindowInfo]) -> Option<Value> {
    match found {
        Found::One(_) => None,
        Found::Many(hits) => {
            let candidates: Vec<Value> = hits
                .iter()
                .filter_map(|&i| windows.get(i))
                .map(|w| json!({ "window_id": w.id.0, "process": w.process }))
                .collect();
            let mut report = code::refusal(
                "windows_activate",
                code::INVALID,
                format!(
                    "the name fits {} windows; nothing was activated. Call again with the \
                     window_id of the one you mean.",
                    candidates.len()
                ),
            );
            report["match"] = json!("ambiguous");
            report["candidates"] = Value::Array(candidates);
            Some(report)
        }
        Found::None => {
            let mut report = code::refusal(
                "windows_activate",
                code::INVALID,
                "no open window fits that name; nothing was activated. windows_list shows the \
                 open windows."
                    .into(),
            );
            report["match"] = json!("none");
            Some(report)
        }
    }
}

// --- the act and its read-back -----------------------------------------------------------------

/// The Windows calls a window act makes. Tests replace it; only [`Real`] touches the desktop.
pub trait WindowSystem {
    fn exists(&self, id: i64) -> bool;
    /// Whether the window is visible (`WS_VISIBLE`, BUG-154); a cloaked one counts as shown, since
    /// Windows may bring it forward. A test that does not say so has every window shown.
    fn is_shown(&self, _id: i64) -> bool {
        true
    }
    /// Restores the window when minimized and asks Windows to put it in front.
    fn raise(&self, id: i64) -> Result<(), String>;
    /// Asks the window to minimize.
    fn minimize(&self, id: i64) -> Result<(), String>;
    /// The window that has the foreground now.
    fn foreground(&self) -> Option<i64>;
    /// Whether the window is minimized now; `None` when it no longer exists.
    fn is_minimized(&self, id: i64) -> Option<bool>;
    /// The show state now; `None` when the window no longer exists.
    fn state(&self, id: i64) -> Option<WindowState>;
    /// Asks the window to maximize, restore or minimize.
    fn set_state(&self, id: i64, state: WindowState) -> Result<(), String>;
    /// The window's frame as `windows_list` reports it; `None` when it no longer exists.
    fn frame(&self, id: i64) -> Option<Rect>;
    /// Moves and resizes the window so that its frame is `to`, without activating it.
    fn move_to(&self, id: i64, to: Rect) -> Result<(), String>;
    /// Posts `WM_CLOSE` and nothing else: the application decides.
    fn post_close(&self, id: i64) -> Result<(), String>;
    /// Whether the window has the always-on-top style; `None` when it no longer exists.
    fn is_topmost(&self, id: i64) -> Option<bool>;
    /// Puts the window in or out of the always-on-top group.
    fn set_topmost(&self, id: i64, topmost: bool) -> Result<(), String>;
    /// The integrity level of the process that owns the window; `None` when it cannot be read.
    fn target_level(&self, id: i64) -> Option<u32>;
    /// This process's integrity level.
    fn own_level(&self) -> Option<u32>;
    /// Waits `ms` milliseconds (the close poll); a test records it instead of sleeping.
    fn pause(&self, ms: u64);
    /// The class and program of a window, titled or not; `None` when it no longer exists.
    fn kind_of(&self, id: i64) -> Option<(String, Option<String>)>;
    /// Presses Escape once (down and up): what dismisses a shell panel in front (BUG-084).
    fn press_escape(&self) -> Result<(), String>;
}

/// The programs of Windows's own Search and Start panels: one Escape closes them, and while one is
/// in front Windows refuses an activation (BUG-084). ShellExperienceHost is not among them: it
/// hosts other surfaces too (Codex).
const SHELL_PANELS: [&str; 3] = [
    "SearchHost.exe",
    "SearchApp.exe",
    "StartMenuExperienceHost.exe",
];

/// Whether the program is one of Windows's own panels.
pub(crate) fn is_shell_panel(process: Option<&str>) -> bool {
    process.is_some_and(|p| SHELL_PANELS.iter().any(|s| s.eq_ignore_ascii_case(p)))
}

/// The desktop itself.
pub struct Real;

impl WindowSystem for Real {
    fn exists(&self, id: i64) -> bool {
        window::exists(WindowId(id))
    }
    // Visible only: a cloaked window (on another virtual desktop) may still be brought forward
    // by Windows, so it is tried (Codex).
    fn is_shown(&self, id: i64) -> bool {
        window::is_shown(WindowId(id))
    }
    fn raise(&self, id: i64) -> Result<(), String> {
        window::raise(WindowId(id)).map_err(|e| e.to_string())
    }
    fn minimize(&self, id: i64) -> Result<(), String> {
        window::minimize(WindowId(id)).map_err(|e| e.to_string())
    }
    fn foreground(&self) -> Option<i64> {
        window::foreground().map(|f| f.id.0)
    }
    fn is_minimized(&self, id: i64) -> Option<bool> {
        window::is_minimized(WindowId(id))
    }
    fn state(&self, id: i64) -> Option<WindowState> {
        window::state(WindowId(id))
    }
    fn set_state(&self, id: i64, state: WindowState) -> Result<(), String> {
        window::set_state(WindowId(id), state).map_err(|e| e.to_string())
    }
    fn frame(&self, id: i64) -> Option<Rect> {
        window::frame(WindowId(id))
    }
    fn move_to(&self, id: i64, to: Rect) -> Result<(), String> {
        window::move_to(WindowId(id), to).map_err(|e| e.to_string())
    }
    fn post_close(&self, id: i64) -> Result<(), String> {
        window::post_close(WindowId(id)).map_err(|e| e.to_string())
    }
    fn is_topmost(&self, id: i64) -> Option<bool> {
        window::is_topmost(WindowId(id))
    }
    fn set_topmost(&self, id: i64, topmost: bool) -> Result<(), String> {
        window::set_topmost(WindowId(id), topmost).map_err(|e| e.to_string())
    }
    fn target_level(&self, id: i64) -> Option<u32> {
        window::owner_pid(WindowId(id)).and_then(|pid| win32::session::integrity_of_pid(pid).ok())
    }
    fn own_level(&self) -> Option<u32> {
        own_level()
    }
    fn pause(&self, ms: u64) {
        std::thread::sleep(std::time::Duration::from_millis(ms));
    }
    fn kind_of(&self, id: i64) -> Option<(String, Option<String>)> {
        window::window_info_untitled(WindowId(id)).map(|w| (w.class, w.process))
    }
    fn press_escape(&self) -> Result<(), String> {
        const VK_ESCAPE: u16 = 0x1B;
        let down = win32::input::key(VK_ESCAPE, win32::input::Press::Down);
        // Released whatever the press answered: a key is never left down.
        let up = win32::input::key(VK_ESCAPE, win32::input::Press::Up);
        down.and(up).map_err(|e| e.to_string())
    }
}

/// A rectangle as the tools report it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Frame {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

impl From<Rect> for Frame {
    fn from(r: Rect) -> Self {
        Self {
            x: r.x,
            y: r.y,
            width: r.width,
            height: r.height,
        }
    }
}

impl From<Frame> for Rect {
    fn from(f: Frame) -> Self {
        Self {
            x: f.x,
            y: f.y,
            width: f.width,
            height: f.height,
        }
    }
}

/// What a window act reports of the window, flattened into the report.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(untagged)]
pub enum WindowOutcome {
    Activated {
        window_id: i64,
        /// The window in front after the attempt, `null` when there is none.
        foreground_window_id: Option<i64>,
        foreground_is_target: bool,
    },
    Minimized {
        window_id: i64,
        minimized: bool,
    },
    /// `windows_set_state`: the state asked for and the one read back (`null` when the window
    /// is gone).
    State {
        window_id: i64,
        requested_state: &'static str,
        state: Option<&'static str>,
    },
    /// `windows_move`: the frame asked for and the one read back, in the coordinates of
    /// `windows_list`.
    Moved {
        window_id: i64,
        requested: Frame,
        bounds: Option<Frame>,
        restored_first: bool,
    },
    /// `windows_close`: whether the window is gone after the wait.
    Closed {
        window_id: i64,
        closed: bool,
    },
    /// `windows_set_topmost`: the flag asked for and the one read back.
    Topmost {
        window_id: i64,
        requested_topmost: bool,
        topmost: Option<bool>,
    },
}

/// How a window act ended, before it becomes a report.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActOutcome {
    pub status: Status,
    pub code: &'static str,
    pub detail: Option<String>,
    pub window: Option<WindowOutcome>,
}

/// The verdict of an activation, from the read-back alone: it came to the front only when the
/// window in front now is the target. Anything else is `failed` with `foreground_refused`.
pub fn activation_verdict(target: i64, foreground: Option<i64>) -> (Status, &'static str) {
    if foreground == Some(target) {
        (Status::Completed, code::OK)
    } else {
        (Status::Failed, code::FOREGROUND_REFUSED)
    }
}

/// The verdict of a minimize, from the read-back alone.
pub fn minimize_verdict(minimized: Option<bool>) -> (Status, &'static str) {
    match minimized {
        Some(true) => (Status::Completed, code::OK),
        Some(false) | None => (Status::Failed, code::FAILED),
    }
}

/// A window that exists and is hidden: putting it in front shows nothing
/// and its keys go nowhere the person sees (BUG-154).
fn not_shown(id: i64) -> ActOutcome {
    ActOutcome {
        status: Status::Refused,
        code: code::WINDOW_NOT_SHOWN,
        detail: Some(not_shown_detail(id)),
        window: None,
    }
}

/// Why a hidden window is refused, the same words for every tool that refuses it.
pub fn not_shown_detail(id: i64) -> String {
    format!(
        "window {id} exists but is not shown (hidden): nothing was done. Choose a window \
         from windows_list"
    )
}

fn missing(id: i64) -> ActOutcome {
    ActOutcome {
        status: Status::Refused,
        code: code::INVALID,
        detail: Some(format!(
            "window {id} does not exist; call windows_list again for current ids"
        )),
        window: None,
    }
}

/// How many times an activation is asked, and the wait between two: about two seconds in all.
const ACTIVATE_TRIES: u32 = 4;
const ACTIVATE_WAIT_MS: u64 = 700;

/// Puts window `id` in front and reads back which window is. The read-back is its own call after
/// the attempt: what `raise` returned is not the verdict.
pub fn activate(sys: &dyn WindowSystem, id: i64) -> ActOutcome {
    if !sys.exists(id) {
        return missing(id);
    }
    if !sys.is_shown(id) {
        return not_shown(id);
    }
    let mut raised = sys.raise(id);
    let mut foreground = sys.foreground();
    // A panel of Windows itself (Search, Start) in front refuses every activation while it is
    // open: one Escape closes it, once per activation (BUG-084).
    let mut escaped = false;
    // Another window can hold the front for a moment (a notification of Windows): it is asked
    // again a few times before the refusal is the answer (BUG-076).
    for _ in 1..ACTIVATE_TRIES {
        if foreground == Some(id) {
            break;
        }
        if !escaped
            && let Some(front) = foreground
            && is_shell_panel(sys.kind_of(front).and_then(|(_, p)| p).as_deref())
        {
            escaped = true;
            // Pressing it is the only way: the panel takes no close message. The front is read
            // again just before, so the key goes only while the panel is still there (Codex).
            if sys.foreground() == Some(front) {
                let _ = sys.press_escape();
            }
        }
        sys.pause(ACTIVATE_WAIT_MS);
        raised = sys.raise(id);
        foreground = sys.foreground();
    }
    let (status, code) = activation_verdict(id, foreground);
    let detail = match (status, raised) {
        (Status::Completed, _) => Some(format!("window {id} is in front")),
        (_, Err(e)) => Some(format!(
            "window {id} did not come to the front ({e}); an elevated window or a foreground \
             lock can refuse it"
        )),
        (_, Ok(())) => Some(match foreground {
            // What is in front, by class and program, never its title (BUG-084).
            Some(front) => {
                let (class, process) = sys.kind_of(front).unwrap_or_default();
                format!(
                    "window {id} did not come to the front; window {front} (class {}, {}) is in \
                     front instead{} (an elevated window or a foreground lock can refuse it)",
                    if class.is_empty() { "unknown" } else { &class },
                    process.as_deref().unwrap_or("unknown program"),
                    if escaped {
                        ", after one Escape to close a panel of Windows"
                    } else {
                        ""
                    }
                )
            }
            None => format!("window {id} did not come to the front; no window is in front"),
        }),
    };
    ActOutcome {
        status,
        code,
        detail,
        window: Some(WindowOutcome::Activated {
            window_id: id,
            foreground_window_id: foreground,
            foreground_is_target: foreground == Some(id),
        }),
    }
}

/// Minimizes window `id` and reads back whether it is minimized.
pub fn minimize(sys: &dyn WindowSystem, id: i64) -> ActOutcome {
    if !sys.exists(id) {
        return missing(id);
    }
    let asked = sys.minimize(id);
    let minimized = sys.is_minimized(id);
    let (status, code) = minimize_verdict(minimized);
    let detail = match (status, asked) {
        (Status::Completed, _) => Some(format!("window {id} is minimized")),
        (_, Err(e)) => Some(format!("window {id} did not minimize ({e})")),
        (_, Ok(())) => Some(format!("window {id} did not minimize")),
    };
    ActOutcome {
        status,
        code,
        detail,
        window: Some(WindowOutcome::Minimized {
            window_id: id,
            minimized: minimized == Some(true),
        }),
    }
}

// --- state, move, close and topmost ------------------------------------------------------------

/// How long `windows_close` waits for the window to go, and how often it looks.
const CLOSE_WAIT_MS: u64 = 2_000;
const CLOSE_STEP_MS: u64 = 100;

/// The detail of a refusal for a target at a higher integrity level than Motus.
pub const ELEVATED_TARGET_DETAIL: &str =
    "the window belongs to an elevated process; Windows refuses changes to it from Motus";

/// Reads a state word of `windows_set_state`.
pub fn parse_state(word: &str) -> Option<WindowState> {
    match word.trim().to_ascii_lowercase().as_str() {
        "maximized" => Some(WindowState::Maximized),
        "restored" => Some(WindowState::Restored),
        "minimized" => Some(WindowState::Minimized),
        _ => None,
    }
}

/// Refuses when the window's process runs above Motus or its level cannot be read (fail
/// closed): Windows would reject the change and say nothing. `None` lets the act go on.
fn elevated_target(sys: &dyn WindowSystem, id: i64) -> Option<ActOutcome> {
    let front = Front::Process {
        level: sys.target_level(id),
    };
    is_elevated(&front, sys.own_level()).then(|| ActOutcome {
        status: Status::Refused,
        code: code::ELEVATED_WINDOW,
        detail: Some(ELEVATED_TARGET_DETAIL.into()),
        window: None,
    })
}

/// What stands between a window act and the window: it must exist, and not be elevated.
fn guard_target(sys: &dyn WindowSystem, id: i64) -> Option<ActOutcome> {
    if !sys.exists(id) {
        return Some(missing(id));
    }
    elevated_target(sys, id)
}

fn invalid(detail: String) -> ActOutcome {
    ActOutcome {
        status: Status::Refused,
        code: code::INVALID,
        detail: Some(detail),
        window: None,
    }
}

/// How often and how long a read-back is repeated: the asynchronous calls (`ShowWindowAsync`,
/// `SWP_ASYNCWINDOWPOS`) return before the window changes, and a hung window never answers.
const READBACK_STEP_MS: u64 = 100;
const READBACK_TRIES: u32 = 5;
/// A change of state is waited for longer, as a close is: a window that minimised after 500 ms was
/// told as not minimised (BUG-322).
const STATE_TRIES: u32 = 20;

/// Reads once, then up to `tries` more times 100 ms apart until `done` accepts the
/// value; returns the last read. A read-back that never matches ends with what was last seen.
fn read_back<T>(
    sys: &dyn WindowSystem,
    tries: u32,
    read: impl Fn() -> Option<T>,
    done: impl Fn(&T) -> bool,
) -> Option<T> {
    let mut seen = read();
    for _ in 0..tries {
        if seen.as_ref().is_some_and(&done) {
            break;
        }
        sys.pause(READBACK_STEP_MS);
        seen = read();
    }
    seen
}

/// The verdict of a state change, from the read-back alone: reached only when the state read
/// back is the one asked for.
pub fn state_verdict(requested: WindowState, read: Option<WindowState>) -> (Status, &'static str) {
    if read == Some(requested) {
        (Status::Completed, code::OK)
    } else {
        (Status::Failed, code::STATE_NOT_REACHED)
    }
}

/// Maximizes, restores or minimizes window `id` and reads the state back.
pub fn set_state(sys: &dyn WindowSystem, id: i64, requested: WindowState) -> ActOutcome {
    if let Some(refused) = guard_target(sys, id) {
        return refused;
    }
    // Windows brings a minimised window back as it was before, maximised too: it is back on the
    // screen, which is what was asked (BUG-322).
    let was_minimized =
        requested == WindowState::Restored && sys.state(id) == Some(WindowState::Minimized);
    let back_maximized = |now: WindowState| was_minimized && now == WindowState::Maximized;
    let asked = sys.set_state(id, requested);
    let read = read_back(
        sys,
        STATE_TRIES,
        || sys.state(id),
        |s| *s == requested || back_maximized(*s),
    );
    let came_back = read.is_some_and(back_maximized);
    let (status, code) = if came_back {
        (Status::Completed, code::OK)
    } else {
        state_verdict(requested, read)
    };
    let detail = match (status, asked) {
        (Status::Completed, _) if came_back => Some(format!(
            "window {id} is back on the screen, maximized as it was before; ask for restored again for the smaller window"
        )),
        (Status::Completed, _) => Some(format!("window {id} is {}", requested.name())),
        (_, Err(e)) => Some(format!(
            "window {id} did not become {} ({e})",
            requested.name()
        )),
        (_, Ok(())) => Some(match read {
            Some(now) => format!(
                "window {id} did not become {}; it is {}",
                requested.name(),
                now.name()
            ),
            None => format!(
                "window {id} did not become {}; it is gone",
                requested.name()
            ),
        }),
    };
    ActOutcome {
        status,
        code,
        detail,
        window: Some(WindowOutcome::State {
            window_id: id,
            requested_state: requested.name(),
            state: read.map(WindowState::name),
        }),
    }
}

/// The values of a `windows_move`; a missing one keeps the window's current value.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct MoveRequest {
    pub x: Option<i32>,
    pub y: Option<i32>,
    pub width: Option<i32>,
    pub height: Option<i32>,
}

impl MoveRequest {
    /// The refusal for a request that cannot be carried out as written, before any window is
    /// touched.
    fn refusal(&self) -> Option<ActOutcome> {
        if self.x.is_none() && self.y.is_none() && self.width.is_none() && self.height.is_none() {
            return Some(ActOutcome {
                status: Status::Refused,
                code: code::NOTHING_TO_CHANGE,
                detail: Some("give at least one of x, y, width, height; nothing was moved".into()),
                window: None,
            });
        }
        if self.width.is_some_and(|w| w <= 0) || self.height.is_some_and(|h| h <= 0) {
            return Some(invalid(
                "width and height must be greater than 0; nothing was moved".into(),
            ));
        }
        None
    }

    fn over(&self, now: Rect) -> Rect {
        Rect {
            x: self.x.unwrap_or(now.x),
            y: self.y.unwrap_or(now.y),
            width: self.width.unwrap_or(now.width),
            height: self.height.unwrap_or(now.height),
        }
    }
}

/// The frame `frame` takes inside `area` (M-52): moved the least that makes it fit, and shrunk
/// to the area on a side where it is larger. `None` when it is inside already, or when either
/// rectangle has no size.
pub fn inside(frame: Rect, area: Rect) -> Option<Rect> {
    if frame.width <= 0 || frame.height <= 0 || area.width <= 0 || area.height <= 0 {
        return None;
    }
    let width = frame.width.min(area.width);
    let height = frame.height.min(area.height);
    // In i64: a far-off frame plus its size cannot overflow.
    let place = |at: i32, size: i32, from: i32, span: i32| -> i32 {
        let (at, size, from, span) = (
            i64::from(at),
            i64::from(size),
            i64::from(from),
            i64::from(span),
        );
        let last = from + span - size;
        // `size <= span`, so `from <= last` and both are within the area: i32 again.
        i32::try_from(at.clamp(from, last)).unwrap_or(i32::MAX)
    };
    let to = Rect {
        x: place(frame.x, width, area.x, area.width),
        y: place(frame.y, height, area.y, area.height),
        width,
        height,
    };
    (to != frame).then_some(to)
}

/// Moves and resizes window `id`. A maximized or minimized window is restored first (a
/// maximized window cannot be placed), and the report says so. The frame is read back: equal to
/// the request is `ok`; anything else Windows did (a minimum size, DPI rounding) is `adjusted`
/// with both rectangles, never silent.
pub fn move_window(sys: &dyn WindowSystem, id: i64, request: MoveRequest) -> ActOutcome {
    if let Some(refused) = request.refusal() {
        return refused;
    }
    if let Some(refused) = guard_target(sys, id) {
        return refused;
    }
    let mut restored_first = false;
    if sys.state(id).is_some_and(|s| s != WindowState::Restored) {
        restored_first = true;
        let _ = sys.set_state(id, WindowState::Restored);
        read_back(
            sys,
            READBACK_TRIES,
            || sys.state(id),
            |s| *s == WindowState::Restored,
        );
    }
    let Some(now) = sys.frame(id) else {
        return ActOutcome {
            status: Status::Failed,
            code: code::FAILED,
            detail: Some(format!(
                "window {id} could not be measured; nothing was moved"
            )),
            window: None,
        };
    };
    let wanted = request.over(now);
    let asked = sys.move_to(id, wanted);
    let read = read_back(sys, READBACK_TRIES, || sys.frame(id), |f| *f == wanted);
    let requested = Frame::from(wanted);
    let bounds = read.map(Frame::from);
    let (status, code, detail) = match (bounds, asked) {
        (Some(b), _) if b == requested => (
            Status::Completed,
            code::OK,
            format!("window {id} is at the requested frame"),
        ),
        (Some(_), Ok(())) => (
            Status::Completed,
            code::ADJUSTED,
            format!(
                "window {id} was placed, but Windows adjusted the frame; bounds says where it is"
            ),
        ),
        (Some(_), Err(e)) => (
            Status::Failed,
            code::FAILED,
            format!("window {id} did not move ({e})"),
        ),
        (None, _) => (
            Status::Failed,
            code::FAILED,
            format!("window {id} could not be read back after the move"),
        ),
    };
    ActOutcome {
        status,
        code,
        detail: Some(detail),
        window: Some(WindowOutcome::Moved {
            window_id: id,
            requested,
            bounds,
            restored_first,
        }),
    }
}

/// Asks window `id` to close with `WM_CLOSE` alone, then looks every 100 ms for up to 2 s. Gone
/// is `closed`; still there is `failed` with `still_open`: the application may be asking to save, and it
/// decides. Motus never ends the process and never tries again.
pub fn close(sys: &dyn WindowSystem, id: i64) -> ActOutcome {
    if let Some(refused) = guard_target(sys, id) {
        return refused;
    }
    let asked = sys.post_close(id);
    let mut waited = 0;
    let mut gone = false;
    while waited < CLOSE_WAIT_MS && !gone {
        sys.pause(CLOSE_STEP_MS);
        waited += CLOSE_STEP_MS;
        gone = !sys.exists(id);
    }
    let (status, code, detail) = match (gone, asked) {
        (true, _) => (
            Status::Completed,
            code::CLOSED,
            format!("window {id} is closed"),
        ),
        (false, Ok(())) => (
            Status::Failed,
            code::STILL_OPEN,
            "the window may be asking to save; it is still open".to_owned(),
        ),
        (false, Err(e)) => (
            Status::Failed,
            code::FAILED,
            format!("window {id} was not asked to close ({e})"),
        ),
    };
    ActOutcome {
        status,
        code,
        detail: Some(detail),
        window: Some(WindowOutcome::Closed {
            window_id: id,
            closed: gone,
        }),
    }
}

/// Puts window `id` in or out of the always-on-top group and reads the flag back.
pub fn set_topmost(sys: &dyn WindowSystem, id: i64, topmost: bool) -> ActOutcome {
    if let Some(refused) = guard_target(sys, id) {
        return refused;
    }
    let asked = sys.set_topmost(id, topmost);
    let read = read_back(
        sys,
        READBACK_TRIES,
        || sys.is_topmost(id),
        |t| *t == topmost,
    );
    let (status, code) = if read == Some(topmost) {
        (Status::Completed, code::OK)
    } else {
        (Status::Failed, code::FAILED)
    };
    let detail = match (status, asked) {
        (Status::Completed, _) => Some(format!("window {id} topmost is {topmost}")),
        (_, Err(e)) => Some(format!("window {id} topmost did not change ({e})")),
        (_, Ok(())) => Some(format!(
            "window {id} topmost did not become {topmost}; it reads {read:?}"
        )),
    };
    ActOutcome {
        status,
        code,
        detail,
        window: Some(WindowOutcome::Topmost {
            window_id: id,
            requested_topmost: topmost,
            topmost: read,
        }),
    }
}

// --- an elevated window in front ---------------------------------------------------------------

/// What is in front, as far as the input gate needs it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Front {
    /// No window has the foreground (a moment of transition).
    Nobody,
    /// A window of a process whose integrity level is `level`, `None` when it could not be read.
    Process { level: Option<u32> },
}

/// Whether input sent now would be dropped by Windows because of the window in front: its
/// process runs at a higher integrity level than `mine`. A process that cannot be inspected, or
/// an own level that cannot be read, counts as elevated (fail closed). No window in front is not
/// an elevated window.
pub fn is_elevated(front: &Front, mine: Option<u32>) -> bool {
    match front {
        Front::Nobody => false,
        Front::Process { level } => match (level, mine) {
            (Some(theirs), Some(mine)) => *theirs > mine,
            _ => true,
        },
    }
}

/// What the gate says about an action.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Gate {
    Open,
    /// Refused with `elevated_window`.
    Elevated,
}

/// The gate before an action: only an action that sends input is held back, and only by an
/// elevated foreground. Window acts, captures, lists and waits never are.
pub fn input_gate(sends_input: bool, front: &Front, mine: Option<u32>) -> Gate {
    if sends_input && is_elevated(front, mine) {
        Gate::Elevated
    } else {
        Gate::Open
    }
}

/// The detail of the refusal.
pub const ELEVATED_DETAIL: &str = "an elevated window is in front; Windows drops input to it; \
    bring another window to front with windows_activate";

/// Reads what is in front now.
pub fn front_now() -> Front {
    match window::foreground() {
        None => Front::Nobody,
        Some(f) => Front::Process {
            level: if f.pid == 0 {
                None
            } else {
                win32::session::integrity_of_pid(f.pid).ok()
            },
        },
    }
}

/// This process's integrity level.
pub fn own_level() -> Option<u32> {
    win32::session::own_integrity().ok()
}

/// Whether an elevated window is in front now (the `foreground_elevated` of `status`).
pub fn foreground_elevated_now() -> bool {
    is_elevated(&front_now(), own_level())
}

// --- windows_list ------------------------------------------------------------------------------

/// The report of `windows_list`: the windows whose title contains `needle`, and always which
/// window is in front (`foreground_window_id`, its process, and whether its row is among
/// `windows`), whatever the filter says. A window outside the filter is named by id and process
/// only, never by title.
/// Why the window in front can be absent from the list.
const FRONT_NOT_LISTED: &str = "the window in front is not one this list holds: the list has the \
     windows of applications with a title; the taskbar, the desktop and a window without a title are \
     left out. It is not a window to look for";

pub fn list_report(
    windows: &[WindowInfo],
    needle: Option<&str>,
    front: Option<&Foreground>,
) -> Value {
    let needle = needle.map(str::to_lowercase);
    let shown: Vec<&WindowInfo> = windows
        .iter()
        .filter(|w| {
            needle
                .as_ref()
                .is_none_or(|n| w.title.to_lowercase().contains(n))
        })
        .collect();
    let rows: Vec<Value> = shown
        .iter()
        .map(|w| {
            json!({
                "id": w.id.0,
                "title": w.title,
                "class": w.class,
                "process": w.process,
                "pid": w.pid,
                "bounds": { "x": w.bounds.x, "y": w.bounds.y, "width": w.bounds.width, "height": w.bounds.height },
                "minimized": w.minimized,
                "maximized": w.maximized,
                "topmost": w.topmost,
                "foreground": w.foreground,
            })
        })
        .collect();
    // The window in front: what Windows says now, else the row that was marked when listed.
    let front_id = front
        .map(|f| f.id.0)
        .or_else(|| windows.iter().find(|w| w.foreground).map(|w| w.id.0));
    let front_process = front.and_then(|f| f.process.clone()).or_else(|| {
        windows
            .iter()
            .find(|w| Some(w.id.0) == front_id)
            .and_then(|w| w.process.clone())
    });
    let mut report = json!({
        "windows": rows,
        "foreground_window_id": front_id,
        "foreground_process": front_process,
        "foreground_matched_filter": front_id.is_some_and(|id| shown.iter().any(|w| w.id.0 == id)),
    });
    // A window in front that the list does not hold at all (not one the filter left out): said, so
    // the answer does not disagree with itself (BUG-080).
    if front_id.is_some_and(|id| !windows.iter().any(|w| w.id.0 == id)) {
        report["foreground_note"] = json!(FRONT_NOT_LISTED);
    }
    // A menu open in front, by the window owning it (BUG-113 b).
    if let Some(owner) = front.and_then(|f| f.menu_owner) {
        report["foreground_menu_owner_id"] = json!(owner.0);
    }
    report
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use super::*;

    fn w<'a>(title: &'a str, process: &'a str) -> Named<'a> {
        Named {
            title,
            process: Some(process),
        }
    }

    fn open() -> Vec<Named<'static>> {
        vec![
            w("ledger", "WindowsTerminal.exe"),
            w("Ledger", "ledger.exe"),
            w("Atlas", "atlas.exe"),
            w("atlas", "WindowsTerminal.exe"),
        ]
    }

    // --- names ---

    #[test]
    fn the_process_decides_before_any_title() {
        // Two titles say "atlas"; only one window is the atlas.exe process.
        assert_eq!(resolve("Atlas", &open()), Found::One(2));
        assert_eq!(resolve("ledger", &open()), Found::One(1));
        assert_eq!(resolve("  ATLAS.exe ", &open()), Found::One(2));
    }

    #[test]
    fn a_name_nothing_carries_finds_nothing() {
        assert_eq!(resolve("terminal", &open()), Found::None);
        assert_eq!(resolve("", &open()), Found::None);
        assert_eq!(resolve("   ", &open()), Found::None);
        assert_eq!(resolve(".exe", &open()), Found::None);
        assert_eq!(resolve("atlas", &[]), Found::None);
    }

    #[test]
    fn two_windows_of_one_process_are_never_guessed() {
        let two = vec![
            w("a.txt - Notepad", "notepad.exe"),
            w("b.txt - Notepad", "notepad.exe"),
            w("Atlas", "atlas.exe"),
        ];
        assert_eq!(resolve("notepad", &two), Found::Many(vec![0, 1]));
    }

    #[test]
    fn title_equals_beats_title_contains() {
        let list = vec![w("Docs for Atlas", "chrome.exe"), w("Atlas", "unknown.exe")];
        assert_eq!(resolve("atlas", &list), Found::One(1));
        let contains = vec![
            w("Docs for Atlas", "chrome.exe"),
            w("Atlas notes", "code.exe"),
        ];
        assert_eq!(resolve("atlas", &contains), Found::Many(vec![0, 1]));
        let one = vec![w("Docs for Atlas", "chrome.exe"), w("Mail", "mail.exe")];
        assert_eq!(resolve("atlas", &one), Found::One(0));
    }

    #[test]
    fn a_window_without_a_known_process_is_matched_by_title() {
        let list = vec![Named {
            title: "Elevated Tool",
            process: None,
        }];
        assert_eq!(resolve("elevated tool", &list), Found::One(0));
        assert_eq!(resolve("elevated", &list), Found::One(0));
    }

    fn info(id: i64, title: &str, process: &str, foreground: bool) -> WindowInfo {
        WindowInfo {
            id: WindowId(id),
            title: title.into(),
            class: "Cls".into(),
            pid: 10,
            process: Some(process.into()),
            bounds: win32::Rect {
                x: 0,
                y: 0,
                width: 10,
                height: 10,
            },
            minimized: false,
            maximized: false,
            topmost: false,
            foreground,
        }
    }

    #[test]
    fn the_refusal_for_a_name_lists_ids_and_processes_and_never_titles() {
        let windows = vec![
            info(1, "SECRET-TITLE-A", "notepad.exe", false),
            info(2, "SECRET-TITLE-B", "notepad.exe", false),
        ];
        let many = name_refusal(&Found::Many(vec![0, 1]), &windows).expect("refused");
        assert_eq!(many["status"], "refused");
        assert_eq!(many["code"], "invalid");
        assert_eq!(many["match"], "ambiguous");
        assert_eq!(
            many["candidates"],
            json!([
                { "window_id": 1, "process": "notepad.exe" },
                { "window_id": 2, "process": "notepad.exe" },
            ])
        );
        assert!(!many.to_string().contains("SECRET-TITLE"));
        let none = name_refusal(&Found::None, &windows).expect("refused");
        assert_eq!(none["match"], "none");
        assert_eq!(none["code"], "invalid");
        assert!(none.get("candidates").is_none());
        assert!(name_refusal(&Found::One(0), &windows).is_none());
    }

    // --- the read-back ---

    /// A window system with made-up answers that records what it was asked.
    struct Fake {
        present: bool,
        /// Where the foreground is after `raise`.
        front_after: Option<i64>,
        /// Where the foreground is once this many pauses were taken: a window that held the front
        /// for a moment and let go.
        front_after_pauses: Option<(usize, i64)>,
        /// Whether the window is minimized after `minimize`.
        minimized_after: Option<bool>,
        raise_error: Option<&'static str>,
        calls: RefCell<Vec<&'static str>>,
        /// The state the window is in now; `set_state` changes it unless `refuses_state`.
        shown: RefCell<WindowState>,
        refuses_state: bool,
        /// A minimised window that was maximised before: restored, it comes back maximised.
        was_maximized: bool,
        /// The frame now; `move_to` sets it to the request unless `frame_instead` is given.
        at: RefCell<Rect>,
        frame_instead: Option<Rect>,
        moved_to: RefCell<Vec<Rect>>,
        /// The `topmost` flag now; `set_topmost` changes it unless `refuses_topmost`.
        on_top: RefCell<bool>,
        refuses_topmost: bool,
        /// The window is gone after this many pauses; `None` it never goes.
        gone_after_pauses: Option<usize>,
        pauses: RefCell<Vec<u64>>,
        gone: RefCell<bool>,
        /// The asynchronous calls take effect only after this many read-backs.
        settles_after_reads: usize,
        pending_state: RefCell<Option<WindowState>>,
        pending_frame: RefCell<Option<Rect>>,
        reads: RefCell<usize>,
        target: Option<u32>,
        mine: Option<u32>,
        /// The class and program `kind_of` answers for any window.
        front_kind: Option<(&'static str, &'static str)>,
        /// How many times Escape was pressed.
        escapes: RefCell<u32>,
        /// Where the foreground is once Escape was pressed.
        front_after_escape: Option<i64>,
        /// The window exists and is not drawn (BUG-154).
        hidden: bool,
    }

    fn rect(x: i32, y: i32, width: i32, height: i32) -> Rect {
        Rect {
            x,
            y,
            width,
            height,
        }
    }

    impl Fake {
        fn new() -> Self {
            Self {
                present: true,
                front_after: None,
                front_after_pauses: None,
                minimized_after: Some(true),
                raise_error: None,
                calls: RefCell::new(Vec::new()),
                shown: RefCell::new(WindowState::Restored),
                refuses_state: false,
                was_maximized: false,
                at: RefCell::new(rect(100, 200, 640, 480)),
                frame_instead: None,
                moved_to: RefCell::new(Vec::new()),
                on_top: RefCell::new(false),
                refuses_topmost: false,
                gone_after_pauses: None,
                pauses: RefCell::new(Vec::new()),
                gone: RefCell::new(false),
                settles_after_reads: 0,
                pending_state: RefCell::new(None),
                pending_frame: RefCell::new(None),
                reads: RefCell::new(0),
                target: Some(MEDIUM),
                mine: Some(MEDIUM),
                front_kind: None,
                escapes: RefCell::new(0),
                hidden: false,
                front_after_escape: None,
            }
        }

        /// What was asked of the window, without the reads.
        fn acts(&self) -> Vec<&'static str> {
            self.calls
                .borrow()
                .iter()
                .copied()
                .filter(|c| {
                    [
                        "set_state",
                        "move_to",
                        "post_close",
                        "set_topmost",
                        "raise",
                        "minimize",
                    ]
                    .contains(c)
                })
                .collect()
        }
    }

    impl WindowSystem for Fake {
        fn is_shown(&self, _: i64) -> bool {
            !self.hidden
        }
        fn exists(&self, _: i64) -> bool {
            self.calls.borrow_mut().push("exists");
            self.present && !*self.gone.borrow()
        }
        fn state(&self, _: i64) -> Option<WindowState> {
            self.calls.borrow_mut().push("state");
            let pending_state = *self.pending_state.borrow();
            if let Some(next) = pending_state {
                if *self.reads.borrow() >= self.settles_after_reads {
                    *self.shown.borrow_mut() = next;
                    *self.pending_state.borrow_mut() = None;
                } else {
                    *self.reads.borrow_mut() += 1;
                }
            }
            Some(*self.shown.borrow())
        }
        fn set_state(&self, _: i64, state: WindowState) -> Result<(), String> {
            self.calls.borrow_mut().push("set_state");
            if !self.refuses_state {
                *self.reads.borrow_mut() = 0;
                *self.pending_state.borrow_mut() =
                    Some(if self.was_maximized && state == WindowState::Restored {
                        WindowState::Maximized
                    } else {
                        state
                    });
            }
            Ok(())
        }
        fn frame(&self, _: i64) -> Option<Rect> {
            self.calls.borrow_mut().push("frame");
            let pending_frame = *self.pending_frame.borrow();
            if let Some(next) = pending_frame {
                if *self.reads.borrow() >= self.settles_after_reads {
                    *self.at.borrow_mut() = next;
                    *self.pending_frame.borrow_mut() = None;
                } else {
                    *self.reads.borrow_mut() += 1;
                }
            }
            Some(*self.at.borrow())
        }
        fn move_to(&self, _: i64, to: Rect) -> Result<(), String> {
            self.calls.borrow_mut().push("move_to");
            self.moved_to.borrow_mut().push(to);
            *self.reads.borrow_mut() = 0;
            *self.pending_frame.borrow_mut() = Some(self.frame_instead.unwrap_or(to));
            Ok(())
        }
        fn post_close(&self, _: i64) -> Result<(), String> {
            self.calls.borrow_mut().push("post_close");
            Ok(())
        }
        fn is_topmost(&self, _: i64) -> Option<bool> {
            self.calls.borrow_mut().push("is_topmost");
            Some(*self.on_top.borrow())
        }
        fn set_topmost(&self, _: i64, topmost: bool) -> Result<(), String> {
            self.calls.borrow_mut().push("set_topmost");
            if !self.refuses_topmost {
                *self.on_top.borrow_mut() = topmost;
            }
            Ok(())
        }
        fn target_level(&self, _: i64) -> Option<u32> {
            self.calls.borrow_mut().push("target_level");
            self.target
        }
        fn own_level(&self) -> Option<u32> {
            self.calls.borrow_mut().push("own_level");
            self.mine
        }
        fn pause(&self, ms: u64) {
            self.pauses.borrow_mut().push(ms);
            if self
                .gone_after_pauses
                .is_some_and(|n| self.pauses.borrow().len() >= n)
            {
                *self.gone.borrow_mut() = true;
            }
        }
        fn raise(&self, _: i64) -> Result<(), String> {
            self.calls.borrow_mut().push("raise");
            self.raise_error.map_or(Ok(()), |e| Err(e.to_owned()))
        }
        fn minimize(&self, _: i64) -> Result<(), String> {
            self.calls.borrow_mut().push("minimize");
            Ok(())
        }
        fn kind_of(&self, _: i64) -> Option<(String, Option<String>)> {
            self.calls.borrow_mut().push("kind_of");
            self.front_kind
                .map(|(class, process)| (class.to_owned(), Some(process.to_owned())))
        }
        fn press_escape(&self) -> Result<(), String> {
            self.calls.borrow_mut().push("press_escape");
            *self.escapes.borrow_mut() += 1;
            Ok(())
        }
        fn foreground(&self) -> Option<i64> {
            self.calls.borrow_mut().push("foreground");
            if let (Some(front), true) = (self.front_after_escape, *self.escapes.borrow() > 0) {
                return Some(front);
            }
            match self.front_after_pauses {
                Some((pauses, front)) if self.pauses.borrow().len() >= pauses => Some(front),
                _ => self.front_after,
            }
        }
        fn is_minimized(&self, _: i64) -> Option<bool> {
            self.calls.borrow_mut().push("is_minimized");
            self.minimized_after
        }
    }

    #[test]
    fn an_activation_is_done_only_when_the_window_in_front_is_the_target() {
        assert_eq!(activation_verdict(7, Some(7)), (Status::Completed, "ok"));
        assert_eq!(
            activation_verdict(7, Some(8)),
            (Status::Failed, "foreground_refused")
        );
        assert_eq!(
            activation_verdict(7, None),
            (Status::Failed, "foreground_refused")
        );
    }

    #[test]
    fn an_activation_that_left_an_elevated_window_in_front_is_failed_with_the_read_back() {
        let sys = Fake {
            front_after: Some(99),
            ..Fake::new()
        };
        let out = activate(&sys, 7);
        assert_eq!(out.status, Status::Failed);
        assert_eq!(out.code, "foreground_refused");
        assert_eq!(
            out.window,
            Some(WindowOutcome::Activated {
                window_id: 7,
                foreground_window_id: Some(99),
                foreground_is_target: false,
            })
        );
        // The verdict came after a read of the foreground, not from what raise returned; it was
        // asked four times, with a wait between, before the refusal was the answer. What is in
        // front is also read, to know whether it is a panel of Windows (BUG-084).
        let asked: Vec<&str> = sys
            .calls
            .borrow()
            .iter()
            .copied()
            .filter(|c| *c != "kind_of")
            .collect();
        assert_eq!(
            asked,
            [
                "exists",
                "raise",
                "foreground",
                "raise",
                "foreground",
                "raise",
                "foreground",
                "raise",
                "foreground"
            ]
        );
        assert_eq!(sys.pauses.borrow().as_slice(), [700, 700, 700]);
    }

    /// BUG-154, planchet's aa14b06d: the hidden console that started Motus was activated ok. A
    /// window that exists and is not shown is refused, and nothing is asked of Windows.
    #[test]
    fn a_window_that_is_not_shown_is_not_activated() {
        let sys = Fake {
            front_after: Some(262_310),
            hidden: true,
            ..Fake::new()
        };
        let out = activate(&sys, 262_310);
        assert_eq!(
            (out.status, out.code),
            (Status::Refused, "window_not_shown")
        );
        assert!(
            out.detail
                .as_deref()
                .is_some_and(|d| d.contains("not shown")),
            "{:?}",
            out.detail
        );
        assert!(!sys.calls.borrow().contains(&"raise"), "{:?}", sys.calls);
        // A shown window is activated as before.
        let shown = Fake {
            front_after: Some(7),
            ..Fake::new()
        };
        assert_eq!(activate(&shown, 7).code, "ok");
    }

    /// BUG-076: a notification held the front for a moment; the window comes to the front on a
    /// later try, and a window already in front is not asked twice.
    #[test]
    fn an_activation_is_asked_again_while_another_window_holds_the_front_for_a_moment() {
        let sys = Fake {
            front_after: Some(99),
            front_after_pauses: Some((2, 7)),
            ..Fake::new()
        };
        let out = activate(&sys, 7);
        assert_eq!((out.status, out.code), (Status::Completed, "ok"));
        assert_eq!(sys.pauses.borrow().len(), 2);
        let at_once = Fake {
            front_after: Some(7),
            ..Fake::new()
        };
        assert_eq!(activate(&at_once, 7).code, "ok");
        assert!(at_once.pauses.borrow().is_empty());
        assert_eq!(
            at_once.calls.borrow().as_slice(),
            ["exists", "raise", "foreground"]
        );
    }

    /// BUG-084: a panel of Windows in front is closed with one Escape and the activation goes on;
    /// any other window in front gets no key, and a refusal names its class and program.
    #[test]
    fn a_shell_panel_in_front_is_closed_once_and_others_are_named() {
        let panel = Fake {
            front_after: Some(99),
            front_kind: Some(("Windows.UI.Core.CoreWindow", "SearchHost.exe")),
            front_after_escape: Some(7),
            ..Fake::new()
        };
        let out = activate(&panel, 7);
        assert_eq!((out.status, out.code), (Status::Completed, "ok"));
        assert_eq!(*panel.escapes.borrow(), 1);

        // A panel that stays: one Escape only, and the refusal names it.
        let stays = Fake {
            front_after: Some(99),
            front_kind: Some(("Windows.UI.Core.CoreWindow", "searchhost.exe")),
            ..Fake::new()
        };
        let out = activate(&stays, 7);
        assert_eq!(out.code, "foreground_refused");
        assert_eq!(*stays.escapes.borrow(), 1);
        let detail = out.detail.unwrap();
        assert!(
            detail.contains("class Windows.UI.Core.CoreWindow, searchhost.exe")
                && detail.contains("after one Escape"),
            "{detail}"
        );

        // A window of another program: no key is pressed.
        let other = Fake {
            front_after: Some(99),
            front_kind: Some(("Notepad", "notepad.exe")),
            ..Fake::new()
        };
        let out = activate(&other, 7);
        assert_eq!(*other.escapes.borrow(), 0);
        assert!(out.detail.unwrap().contains("class Notepad, notepad.exe"));
    }

    #[test]
    fn a_raise_that_reports_an_error_but_left_the_target_in_front_is_done() {
        let sys = Fake {
            front_after: Some(7),
            raise_error: Some("odd"),
            ..Fake::new()
        };
        let out = activate(&sys, 7);
        assert_eq!((out.status, out.code), (Status::Completed, "ok"));
    }

    #[test]
    fn an_activation_that_came_to_the_front_says_so_in_the_report_fields() {
        let sys = Fake {
            front_after: Some(7),
            ..Fake::new()
        };
        let out = activate(&sys, 7);
        let report = serde_json::to_value(&out.window).expect("json");
        assert_eq!(
            report,
            json!({ "window_id": 7, "foreground_window_id": 7, "foreground_is_target": true })
        );
    }

    #[test]
    fn a_window_that_does_not_exist_is_refused_and_nothing_is_asked_of_it() {
        let sys = Fake {
            present: false,
            ..Fake::new()
        };
        for out in [activate(&sys, 7), minimize(&sys, 7)] {
            assert_eq!((out.status, out.code), (Status::Refused, "invalid"));
        }
        assert!(sys.calls.borrow().iter().all(|c| *c == "exists"));
    }

    #[test]
    fn a_minimize_is_done_only_when_the_window_reads_back_minimized() {
        assert_eq!(minimize_verdict(Some(true)), (Status::Completed, "ok"));
        assert_eq!(minimize_verdict(Some(false)), (Status::Failed, "failed"));
        assert_eq!(minimize_verdict(None), (Status::Failed, "failed"));
        let sys = Fake {
            minimized_after: Some(false),
            ..Fake::new()
        };
        let out = minimize(&sys, 3);
        assert_eq!((out.status, out.code), (Status::Failed, "failed"));
        assert_eq!(
            out.window,
            Some(WindowOutcome::Minimized {
                window_id: 3,
                minimized: false
            })
        );
        assert_eq!(
            sys.calls.borrow().as_slice(),
            ["exists", "minimize", "is_minimized"]
        );
    }

    // --- the elevated foreground ---

    const MEDIUM: u32 = 0x2000;
    const HIGH: u32 = 0x3000;
    const LOW: u32 = 0x1000;

    #[test]
    fn a_higher_integrity_foreground_is_elevated_and_an_equal_or_lower_one_is_not() {
        let at = |level| Front::Process { level };
        assert!(is_elevated(&at(Some(HIGH)), Some(MEDIUM)));
        assert!(!is_elevated(&at(Some(MEDIUM)), Some(MEDIUM)));
        assert!(!is_elevated(&at(Some(LOW)), Some(MEDIUM)));
        assert!(is_elevated(&at(Some(MEDIUM)), Some(LOW)));
    }

    #[test]
    fn a_foreground_that_cannot_be_inspected_counts_as_elevated() {
        assert!(is_elevated(&Front::Process { level: None }, Some(MEDIUM)));
        assert!(is_elevated(
            &Front::Process {
                level: Some(MEDIUM)
            },
            None
        ));
        assert!(!is_elevated(&Front::Nobody, Some(MEDIUM)));
    }

    #[test]
    fn only_an_action_that_sends_input_is_held_back_by_an_elevated_foreground() {
        let elevated = Front::Process { level: Some(HIGH) };
        let ordinary = Front::Process {
            level: Some(MEDIUM),
        };
        assert_eq!(input_gate(true, &elevated, Some(MEDIUM)), Gate::Elevated);
        assert_eq!(input_gate(false, &elevated, Some(MEDIUM)), Gate::Open);
        assert_eq!(input_gate(true, &ordinary, Some(MEDIUM)), Gate::Open);
        assert_eq!(
            input_gate(true, &Front::Process { level: None }, Some(MEDIUM)),
            Gate::Elevated
        );
        assert!(ELEVATED_DETAIL.contains("windows_activate"));
    }

    // --- windows_list ---

    #[test]
    fn the_window_in_front_is_named_whatever_the_filter_says_and_without_its_title() {
        let windows = vec![
            info(1, "Report draft", "word.exe", false),
            info(2, "SECRET-FRONT-TITLE", "tool.exe", true),
        ];
        let front = Foreground {
            id: WindowId(2),
            pid: 10,
            process: Some("tool.exe".into()),
            menu_owner: None,
        };
        let filtered = list_report(&windows, Some("report"), Some(&front));
        assert_eq!(filtered["windows"].as_array().map(Vec::len), Some(1));
        assert_eq!(filtered["foreground_window_id"], 2);
        assert_eq!(filtered["foreground_process"], "tool.exe");
        assert_eq!(filtered["foreground_matched_filter"], false);
        assert!(!filtered.to_string().contains("SECRET-FRONT-TITLE"));
        let matching = list_report(&windows, Some("secret"), Some(&front));
        assert_eq!(matching["foreground_matched_filter"], true);
        let unfiltered = list_report(&windows, None, Some(&front));
        assert_eq!(unfiltered["foreground_matched_filter"], true);
        assert_eq!(unfiltered["foreground_menu_owner_id"], Value::Null);
        // BUG-113 b: a menu open in front is named by the window owning it.
        let in_menu = Foreground {
            menu_owner: Some(WindowId(2)),
            ..front
        };
        assert_eq!(
            list_report(&windows, None, Some(&in_menu))["foreground_menu_owner_id"],
            2
        );
    }

    #[test]
    fn a_foreground_that_is_not_listed_is_still_named_and_none_in_front_is_null() {
        let windows = vec![info(1, "Report draft", "word.exe", false)];
        let front = Foreground {
            id: WindowId(50),
            pid: 10,
            process: None,
            menu_owner: None,
        };
        let r = list_report(&windows, None, Some(&front));
        assert_eq!(r["foreground_window_id"], 50);
        assert_eq!(r["foreground_process"], Value::Null);
        assert_eq!(r["foreground_note"], FRONT_NOT_LISTED);
        // A window the filter left out is in the list of windows: no note.
        let front_listed = Foreground {
            id: WindowId(1),
            pid: 10,
            process: None,
            menu_owner: None,
        };
        let left_out = list_report(&windows, Some("nothing"), Some(&front_listed));
        assert_eq!(left_out["foreground_note"], Value::Null);
        assert_eq!(r["foreground_matched_filter"], false);
        let none = list_report(&windows, None, None);
        assert_eq!(none["foreground_note"], Value::Null);
        assert_eq!(none["foreground_window_id"], Value::Null);
        assert_eq!(none["foreground_matched_filter"], false);
        // Without a live read, the row marked in front is the one named.
        let marked = vec![info(4, "T", "p.exe", true)];
        let from_rows = list_report(&marked, None, None);
        assert_eq!(from_rows["foreground_window_id"], 4);
        assert_eq!(from_rows["foreground_process"], "p.exe");
    }

    #[test]
    fn the_list_says_whether_a_window_is_maximized_or_topmost() {
        let mut one = info(1, "T", "p.exe", false);
        one.maximized = true;
        one.topmost = true;
        let r = list_report(&[one, info(2, "U", "q.exe", false)], None, None);
        assert_eq!(r["windows"][0]["maximized"], true);
        assert_eq!(r["windows"][0]["topmost"], true);
        assert_eq!(r["windows"][1]["maximized"], false);
        assert_eq!(r["windows"][1]["topmost"], false);
    }

    // --- state, move, close, topmost ---

    #[test]
    fn a_state_words_are_the_three_and_nothing_else() {
        assert_eq!(parse_state("maximized"), Some(WindowState::Maximized));
        assert_eq!(parse_state(" Restored "), Some(WindowState::Restored));
        assert_eq!(parse_state("MINIMIZED"), Some(WindowState::Minimized));
        assert_eq!(parse_state("fullscreen"), None);
        assert_eq!(parse_state(""), None);
    }

    #[test]
    fn a_maximize_that_reads_back_not_maximized_is_failed_with_the_state_it_is_in() {
        let sys = Fake {
            refuses_state: true,
            ..Fake::new()
        };
        let out = set_state(&sys, 5, WindowState::Maximized);
        assert_eq!(
            (out.status, out.code),
            (Status::Failed, "state_not_reached")
        );
        assert_eq!(
            out.window,
            Some(WindowOutcome::State {
                window_id: 5,
                requested_state: "maximized",
                state: Some("restored"),
            })
        );
        // The verdict follows a read of the state after the act.
        assert_eq!(
            sys.calls.borrow()[..5],
            ["exists", "target_level", "own_level", "set_state", "state"]
        );
        assert_eq!(sys.acts(), ["set_state"]);
        // It looked again for 2 s (the asynchronous call returns before the window changes).
        assert_eq!(sys.pauses.borrow().as_slice(), [100; 20]);
    }

    #[test]
    fn a_state_that_reads_back_as_asked_is_done_and_restored_means_neither_zoomed_nor_iconic() {
        for requested in [
            WindowState::Maximized,
            WindowState::Restored,
            WindowState::Minimized,
        ] {
            let sys = Fake::new();
            let out = set_state(&sys, 5, requested);
            assert_eq!((out.status, out.code), (Status::Completed, "ok"));
            assert_eq!(sys.acts(), ["set_state"]);
        }
        // Asking to restore a window that stays maximized is not reached.
        let sys = Fake {
            refuses_state: true,
            shown: RefCell::new(WindowState::Maximized),
            ..Fake::new()
        };
        let out = set_state(&sys, 5, WindowState::Restored);
        assert_eq!(
            (out.status, out.code),
            (Status::Failed, "state_not_reached")
        );
        assert_eq!(
            state_verdict(WindowState::Restored, Some(WindowState::Minimized)),
            (Status::Failed, "state_not_reached")
        );
        assert_eq!(
            state_verdict(WindowState::Restored, None),
            (Status::Failed, "state_not_reached")
        );
    }

    /// BUG-322: a minimise that took more than 500 ms was told as not reached, and a minimised window
    /// that came back maximised, as it was before, was told as not restored.
    #[test]
    fn a_slow_minimise_is_waited_for_and_a_window_back_maximised_is_restored() {
        let slow = Fake {
            settles_after_reads: 12,
            ..Fake::new()
        };
        let out = set_state(&slow, 5, WindowState::Minimized);
        assert_eq!((out.status, out.code), (Status::Completed, "ok"));
        let minimized = |was_maximized| Fake {
            was_maximized,
            shown: RefCell::new(WindowState::Minimized),
            ..Fake::new()
        };
        let out = set_state(&minimized(true), 5, WindowState::Restored);
        assert_eq!((out.status, out.code), (Status::Completed, "ok"));
        assert!(out.detail.unwrap().contains("maximized as it was before"));
        assert_eq!(
            out.window,
            Some(WindowOutcome::State {
                window_id: 5,
                requested_state: "restored",
                state: Some("maximized"),
            })
        );
        let out = set_state(&minimized(false), 5, WindowState::Restored);
        assert_eq!(out.detail.as_deref(), Some("window 5 is restored"));
    }

    #[test]
    fn a_move_with_only_a_width_keeps_the_other_three_values() {
        let sys = Fake::new();
        let out = move_window(
            &sys,
            5,
            MoveRequest {
                width: Some(800),
                ..MoveRequest::default()
            },
        );
        assert_eq!((out.status, out.code), (Status::Completed, "ok"));
        assert_eq!(sys.moved_to.borrow().as_slice(), [rect(100, 200, 800, 480)]);
        assert_eq!(
            out.window,
            Some(WindowOutcome::Moved {
                window_id: 5,
                requested: Frame::from(rect(100, 200, 800, 480)),
                bounds: Some(Frame::from(rect(100, 200, 800, 480))),
                restored_first: false,
            })
        );
    }

    #[test]
    fn a_move_of_a_maximized_window_restores_it_first_and_says_so() {
        let sys = Fake {
            shown: RefCell::new(WindowState::Maximized),
            ..Fake::new()
        };
        let out = move_window(
            &sys,
            5,
            MoveRequest {
                x: Some(0),
                ..MoveRequest::default()
            },
        );
        assert_eq!((out.status, out.code), (Status::Completed, "ok"));
        assert_eq!(sys.acts(), ["set_state", "move_to"]);
        assert_eq!(*sys.shown.borrow(), WindowState::Restored);
        let Some(WindowOutcome::Moved { restored_first, .. }) = out.window else {
            panic!("not a move outcome");
        };
        assert!(restored_first);
        // A minimized one is restored first too.
        let sys = Fake {
            shown: RefCell::new(WindowState::Minimized),
            ..Fake::new()
        };
        move_window(
            &sys,
            5,
            MoveRequest {
                y: Some(1),
                ..MoveRequest::default()
            },
        );
        assert_eq!(sys.acts(), ["set_state", "move_to"]);
    }

    #[test]
    fn a_restored_window_is_moved_without_a_restore() {
        let sys = Fake::new();
        move_window(
            &sys,
            5,
            MoveRequest {
                x: Some(1),
                ..MoveRequest::default()
            },
        );
        assert_eq!(sys.acts(), ["move_to"]);
    }

    #[test]
    fn a_move_that_windows_adjusted_is_completed_as_adjusted_with_both_rectangles() {
        let sys = Fake {
            frame_instead: Some(rect(100, 200, 200, 480)),
            ..Fake::new()
        };
        let out = move_window(
            &sys,
            5,
            MoveRequest {
                width: Some(50),
                ..MoveRequest::default()
            },
        );
        assert_eq!((out.status, out.code), (Status::Completed, "adjusted"));
        assert_eq!(
            out.window,
            Some(WindowOutcome::Moved {
                window_id: 5,
                requested: Frame::from(rect(100, 200, 50, 480)),
                bounds: Some(Frame::from(rect(100, 200, 200, 480))),
                restored_first: false,
            })
        );
    }

    #[test]
    fn a_move_with_nothing_to_change_or_a_size_of_zero_is_refused_and_touches_nothing() {
        let sys = Fake::new();
        let none = move_window(&sys, 5, MoveRequest::default());
        assert_eq!(
            (none.status, none.code),
            (Status::Refused, "nothing_to_change")
        );
        for bad in [
            MoveRequest {
                width: Some(0),
                ..MoveRequest::default()
            },
            MoveRequest {
                x: Some(3),
                height: Some(-4),
                ..MoveRequest::default()
            },
        ] {
            let out = move_window(&sys, 5, bad);
            assert_eq!((out.status, out.code), (Status::Refused, "invalid"));
        }
        assert!(sys.calls.borrow().is_empty());
    }

    #[test]
    fn a_close_of_a_window_that_goes_is_closed_and_waits_in_steps_of_100_ms() {
        let sys = Fake {
            gone_after_pauses: Some(3),
            ..Fake::new()
        };
        let out = close(&sys, 5);
        assert_eq!((out.status, out.code), (Status::Completed, "closed"));
        assert_eq!(
            out.window,
            Some(WindowOutcome::Closed {
                window_id: 5,
                closed: true
            })
        );
        assert_eq!(sys.pauses.borrow().as_slice(), [100, 100, 100]);
        assert_eq!(sys.acts(), ["post_close"]);
    }

    #[test]
    fn a_window_still_there_after_two_seconds_is_still_open_and_nothing_else_is_sent() {
        let sys = Fake::new();
        let out = close(&sys, 5);
        assert_eq!((out.status, out.code), (Status::Failed, "still_open"));
        assert_eq!(
            out.window,
            Some(WindowOutcome::Closed {
                window_id: 5,
                closed: false
            })
        );
        assert!(
            out.detail
                .as_deref()
                .is_some_and(|d| d.contains("asking to save"))
        );
        assert_eq!(sys.pauses.borrow().len(), 20);
        assert_eq!(sys.pauses.borrow().iter().sum::<u64>(), 2_000);
        // Exactly one WM_CLOSE and no other act: no second close, no state change, no kill.
        assert_eq!(sys.acts(), ["post_close"]);
    }

    #[test]
    fn a_topmost_is_done_only_when_the_flag_reads_back_as_asked() {
        let sys = Fake::new();
        let out = set_topmost(&sys, 5, true);
        assert_eq!((out.status, out.code), (Status::Completed, "ok"));
        assert_eq!(
            out.window,
            Some(WindowOutcome::Topmost {
                window_id: 5,
                requested_topmost: true,
                topmost: Some(true),
            })
        );
        assert_eq!(sys.acts(), ["set_topmost"]);
        let sys = Fake {
            refuses_topmost: true,
            ..Fake::new()
        };
        let out = set_topmost(&sys, 5, true);
        assert_eq!((out.status, out.code), (Status::Failed, "failed"));
        assert_eq!(
            out.window,
            Some(WindowOutcome::Topmost {
                window_id: 5,
                requested_topmost: true,
                topmost: Some(false),
            })
        );
        let sys = Fake {
            on_top: RefCell::new(true),
            ..Fake::new()
        };
        let out = set_topmost(&sys, 5, false);
        assert_eq!((out.status, out.code), (Status::Completed, "ok"));
    }

    #[test]
    fn the_four_acts_refuse_a_target_above_motus_or_unreadable_and_ask_nothing_of_it() {
        for target in [Some(HIGH), None] {
            let go = |sys: &Fake| {
                [
                    set_state(sys, 5, WindowState::Maximized),
                    move_window(
                        sys,
                        5,
                        MoveRequest {
                            x: Some(1),
                            ..MoveRequest::default()
                        },
                    ),
                    close(sys, 5),
                    set_topmost(sys, 5, true),
                ]
            };
            let sys = Fake {
                target,
                ..Fake::new()
            };
            for out in go(&sys) {
                assert_eq!((out.status, out.code), (Status::Refused, "elevated_window"));
                assert_eq!(out.detail.as_deref(), Some(ELEVATED_TARGET_DETAIL));
                assert!(out.window.is_none());
            }
            assert!(sys.acts().is_empty(), "{:?}", sys.calls.borrow());
            assert!(sys.pauses.borrow().is_empty());
        }
        // Motus's own level unreadable fails closed too.
        let sys = Fake {
            mine: None,
            ..Fake::new()
        };
        let out = close(&sys, 5);
        assert_eq!((out.status, out.code), (Status::Refused, "elevated_window"));
        assert!(sys.acts().is_empty());
        // An equal or lower level goes through.
        let sys = Fake {
            target: Some(LOW),
            ..Fake::new()
        };
        assert_eq!(set_topmost(&sys, 5, true).status, Status::Completed);
    }

    #[test]
    fn the_four_acts_refuse_a_window_that_does_not_exist_and_ask_nothing_of_it() {
        let sys = Fake {
            present: false,
            ..Fake::new()
        };
        let outs = [
            set_state(&sys, 5, WindowState::Maximized),
            move_window(
                &sys,
                5,
                MoveRequest {
                    x: Some(1),
                    ..MoveRequest::default()
                },
            ),
            close(&sys, 5),
            set_topmost(&sys, 5, true),
        ];
        for out in outs {
            assert_eq!((out.status, out.code), (Status::Refused, "invalid"));
            assert!(out.detail.is_some_and(|d| d.contains("does not exist")));
        }
        assert!(sys.calls.borrow().iter().all(|c| *c == "exists"));
    }

    #[test]
    fn the_outcomes_serialize_flat_and_never_carry_a_title() {
        let said = [
            set_state(&Fake::new(), 5, WindowState::Minimized),
            move_window(
                &Fake::new(),
                5,
                MoveRequest {
                    x: Some(1),
                    ..MoveRequest::default()
                },
            ),
            set_topmost(&Fake::new(), 5, true),
        ]
        .map(|o| serde_json::to_value(o.window).expect("json"));
        assert_eq!(
            said[0],
            json!({ "window_id": 5, "requested_state": "minimized", "state": "minimized" })
        );
        assert_eq!(said[1]["requested"]["x"], 1);
        assert_eq!(said[1]["bounds"]["width"], 640);
        assert_eq!(said[1]["restored_first"], false);
        assert_eq!(
            said[2],
            json!({ "window_id": 5, "requested_topmost": true, "topmost": true })
        );
    }

    #[test]
    fn a_read_back_that_matches_only_on_the_second_look_is_still_completed() {
        let sys = Fake {
            settles_after_reads: 1,
            ..Fake::new()
        };
        let out = set_state(&sys, 5, WindowState::Maximized);
        assert_eq!((out.status, out.code), (Status::Completed, "ok"));
        assert_eq!(sys.pauses.borrow().as_slice(), [100]);
        let sys = Fake {
            settles_after_reads: 2,
            ..Fake::new()
        };
        let out = move_window(
            &sys,
            5,
            MoveRequest {
                x: Some(9),
                ..MoveRequest::default()
            },
        );
        assert_eq!((out.status, out.code), (Status::Completed, "ok"));
        assert_eq!(sys.pauses.borrow().as_slice(), [100, 100]);
    }

    #[test]
    fn a_read_back_that_never_matches_ends_after_2_s_for_a_state_and_500_ms_for_a_move() {
        let sys = Fake {
            refuses_state: true,
            ..Fake::new()
        };
        let out = set_state(&sys, 5, WindowState::Maximized);
        assert_eq!(
            (out.status, out.code),
            (Status::Failed, "state_not_reached")
        );
        assert_eq!(sys.pauses.borrow().iter().sum::<u64>(), 2_000);
        let sys = Fake {
            frame_instead: Some(rect(0, 0, 10, 10)),
            ..Fake::new()
        };
        let out = move_window(
            &sys,
            5,
            MoveRequest {
                x: Some(9),
                ..MoveRequest::default()
            },
        );
        assert_eq!((out.status, out.code), (Status::Completed, "adjusted"));
        assert_eq!(sys.pauses.borrow().iter().sum::<u64>(), 500);
    }
}
