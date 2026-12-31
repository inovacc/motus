//! The one place that changes the desktop. Every pointer and keyboard action goes through
//! [`Desktop::run`], which serializes actions, refuses them while the person is using the
//! machine, and stops an action at the next step once physical input arrives.
//!
//! Priority, highest first: physical human input, emergency stop, agent actions. An action
//! records the activity epoch when it starts; any physical event advances the epoch, and the
//! action checks it before every injected event and every few milliseconds while waiting.
//! An event already delivered to Windows cannot be taken back; a report says what was sent.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::Serialize;
use serde_json::Value;
use win32::activity::ActivityMonitor;
use win32::input::{self, Button, Press};
use win32::session::InputDesktop;
use win32::uia;

#[cfg(feature = "capture")]
mod capture;
mod clipboard;
#[cfg(feature = "capture")]
pub use capture::{CaptureOutcome, CaptureRequest};
#[cfg(feature = "server")]
mod look;
#[cfg(feature = "server")]
pub(crate) use look::{
    Frame, Kept, LOOK_SIDE, LookOutcome, answer as look_answer, compare_and_keep, per_thousand,
};
#[cfg(feature = "server")]
mod watch;

use crate::Caller;
use crate::callers::Callers;
use crate::journal::{self, Entry, Journal};
use crate::keyboard::{Layout, LayoutId};
use crate::keys;
use crate::motion::{self, Bounds};
use crate::rng::Rng;
use crate::steps::StepLog;
use crate::stopfile::StopFile;
use crate::timings::{Clock, Laps, Line};
use crate::typing::{self, Profile};
use crate::verify;
use crate::window_act::{self, WindowOutcome};

/// The automation state an agent sees.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum State {
    /// Agent actions are accepted.
    Available,
    /// An agent action is running.
    Executing,
    /// The person used the keyboard or mouse; actions resume after a quiet period.
    PausedByHuman { resumes_in_ms: u64 },
    /// Input goes to a desktop other than the user's while the session is locked.
    SessionLocked { desktop: String },
    /// A prompt on the secure desktop (UAC consent) holds the input while the session is not
    /// locked: only the person answers it (BUG-150).
    SecureDesktop { desktop: String },
    /// Emergency stop: nothing is sent until it is released.
    EmergencyStop,
}

/// Decides the state from its inputs. Pure, so its rules are tested without the OS.
pub fn decide(
    now_ms: u64,
    last_physical_ms: u64,
    resume_after_ms: u64,
    emergency: bool,
    desktop: &InputDesktop,
    executing: bool,
) -> State {
    if emergency {
        return State::EmergencyStop;
    }
    match desktop {
        InputDesktop::Interactive => {}
        InputDesktop::Other(name) => {
            return State::SessionLocked {
                desktop: name.clone(),
            };
        }
        InputDesktop::Unavailable => {
            return State::SessionLocked {
                desktop: "unavailable".into(),
            };
        }
        InputDesktop::Secure(name) => {
            return State::SecureDesktop {
                desktop: name.clone(),
            };
        }
    }
    let quiet = now_ms.saturating_sub(last_physical_ms);
    if quiet < resume_after_ms {
        return State::PausedByHuman {
            resumes_in_ms: resume_after_ms - quiet,
        };
    }
    if executing {
        State::Executing
    } else {
        State::Available
    }
}

/// The longest a button is held by request (M-103).
pub const HOLD_MOST_MS: u32 = 10_000;

/// The hold a click may have: none for a double click, and no longer than `HOLD_MOST_MS`.
fn held_for(hold_ms: u32, clicks: u8) -> Result<u32, Stop> {
    if hold_ms > HOLD_MOST_MS {
        return Err(Stop::Os(format!("hold_ms is at most {HOLD_MOST_MS}")));
    }
    if hold_ms > 0 && clicks > 1 {
        return Err(Stop::Os("hold_ms is for a single click".to_owned()));
    }
    Ok(hold_ms)
}

/// What an agent asked for.
#[derive(Debug, Clone)]
pub enum Action {
    Move {
        x: i32,
        y: i32,
        /// The top-level window the pointer is meant to go over: when another one is under the
        /// destination, the pointer is not moved (`window_covered`, M-106).
        aim: Option<i64>,
    },
    Click {
        x: i32,
        y: i32,
        button: Button,
        clicks: u8,
        /// The top-level window the click is meant for: when another one is under the point at
        /// the press, nothing is pressed (`window_covered`, BUG-114).
        aim: Option<i64>,
        /// How long the button stays down, in milliseconds; 0 is the length of a person's press
        /// (M-103). At most `HOLD_MOST_MS`, and only for a single click.
        hold_ms: u32,
    },
    Type {
        text: String,
        /// The window the caller expects in front; another program's window there before the first
        /// character refuses the typing, nothing sent (BUG-284). `None`: no comparison.
        window: Option<i64>,
    },
    /// Wheel notches at a point: positive dy scrolls up, positive dx right.
    Scroll {
        x: i32,
        y: i32,
        dx: i32,
        dy: i32,
        /// The top-level window the wheel is meant for: when the person's wheel routing would
        /// give a notch to another one, it is not sent (`window_covered` for a window under the
        /// point, `window_not_foreground` for a window in front; M-106, BUG-294).
        aim: Option<i64>,
    },
    Drag {
        from: (i32, i32),
        to: (i32, i32),
        button: Button,
        /// The top-level window the drag stays in: when another one is under the start or the
        /// end, the button is not pressed (`window_covered`, M-106).
        aim: Option<i64>,
    },
    Keys {
        combo: keys::Combo,
        /// The window the caller expects in front; another program's window there at the first key
        /// refuses the press, nothing sent (BUG-045). `None`: no comparison.
        window: Option<i64>,
    },
    /// Modifiers held across several taps, released in reverse order whatever happens.
    HoldKeys { sequence: keys::Sequence },
    /// Restore the window if minimized and put it in front (an id from `windows_list`). `by_name`
    /// says the id was found from a name, for the step history; neither is a title.
    Activate { window: i64, by_name: bool },
    /// Minimize the window (an id from `windows_list`).
    Minimize { window: i64 },
    /// Maximize, restore or minimize the window and read the state back.
    SetState {
        window: i64,
        state: win32::window::WindowState,
    },
    /// Move and resize the window; a missing value keeps the current one.
    MoveWindow {
        window: i64,
        request: window_act::MoveRequest,
    },
    /// Ask the window to close (`WM_CLOSE` only) and wait up to 2 s for it to go.
    Close { window: i64 },
    /// Put the window in or out of the always-on-top group.
    SetTopmost { window: i64, topmost: bool },
    /// One act on a control of a window, by the selector the window's map gives, without the
    /// pointer.
    ControlAct {
        window: i64,
        selector: String,
        act: win32::grip::Act,
        /// The text for `set_text`, the beginning of the option for `select`.
        value: Option<String>,
    },
    /// Put `text` on the clipboard and press Ctrl+V in the focused window. Input like any
    /// other: the text is never recorded, only its size.
    Paste {
        text: String,
        /// The window the caller expects in front; another program's window there refuses the
        /// paste before the clipboard is written (BUG-284). `None`: no comparison.
        window: Option<i64>,
    },
}

/// What the keys band shows for an act Motus did on a control: how many characters it set (never
/// the text: a field not known as a password can still take a secret, Codex on #288), that it chose
/// an option (never which), or the act by name. `None` for a text set in a password field.
fn band_line(act: win32::grip::Act, value: Option<&str>, password: bool) -> Option<String> {
    use win32::grip::Act;
    let value = value.unwrap_or_default();
    match act {
        Act::SetText if password => None,
        Act::SetText if value.is_empty() => Some("clear the text".into()),
        Act::SetText => Some(match value.chars().count() {
            1 => "type 1 character".to_owned(),
            n => format!("type {n} characters"),
        }),
        Act::Select => Some("choose an option".into()),
        // A press is a click, seen where it lands (operator, 2026-12-17).
        Act::Press => None,
        Act::Check => Some("check".into()),
        Act::Uncheck => Some("uncheck".into()),
    }
}

impl Action {
    /// The act on a control that `windows_control_act` asks for, or why the request is not one:
    /// an unknown act, a value missing where one is needed or given where none is taken.
    pub fn control_act(
        window: i64,
        selector: String,
        act: &str,
        value: Option<String>,
    ) -> Result<Self, String> {
        use win32::grip::Act;
        let Some(act) = Act::parse(act) else {
            return Err(format!(
                "action must be one of press, check, uncheck, set_text, select; got {act:?}"
            ));
        };
        let takes_value = matches!(act, Act::SetText | Act::Select);
        match &value {
            None if takes_value => return Err(format!("{} needs a value", act.name())),
            Some(_) if !takes_value => return Err(format!("{} takes no value", act.name())),
            Some(v) if v.contains('\0') || v.encode_utf16().count() > 32_000 => {
                return Err("the value holds a NUL or more than 32000 UTF-16 units".into());
            }
            Some(v) if act == Act::Select && v.is_empty() => {
                return Err("select needs the beginning of an option, not an empty value".into());
            }
            _ => {}
        }
        Ok(Self::ControlAct {
            window,
            selector,
            act,
            value,
        })
    }

    /// Where this action lands inside a window; `None` for one that acts on a window as a whole.
    #[cfg(feature = "server")]
    fn place(&self) -> Option<crate::sight::Place> {
        use crate::sight::Place;
        match self {
            Self::Move { x, y, .. } | Self::Click { x, y, .. } | Self::Scroll { x, y, .. } => {
                Some(Place::Point(*x, *y))
            }
            Self::Drag { from, .. } => Some(Place::Point(from.0, from.1)),
            Self::Type { .. } | Self::Keys { .. } | Self::HoldKeys { .. } | Self::Paste { .. } => {
                Some(Place::Focus)
            }
            Self::ControlAct {
                window, selector, ..
            } => Some(Place::Control(*window, selector.clone())),
            Self::Activate { .. }
            | Self::Minimize { .. }
            | Self::SetState { .. }
            | Self::MoveWindow { .. }
            | Self::Close { .. }
            | Self::SetTopmost { .. } => None,
        }
    }

    /// The monitor this action lands on: where the pointer goes, for keys the monitor of the
    /// foreground window that receives them, and for a window act the monitor of that window.
    fn monitor(&self) -> Option<win32::Rect> {
        match self {
            Self::Move { x, y, .. } | Self::Click { x, y, .. } | Self::Scroll { x, y, .. } => {
                win32::border::monitor_at(*x, *y)
            }
            Self::Drag { from, .. } => win32::border::monitor_at(from.0, from.1),
            Self::Type { .. } | Self::Keys { .. } | Self::HoldKeys { .. } | Self::Paste { .. } => {
                win32::border::foreground_monitor()
            }
            Self::Activate { window, .. }
            | Self::Minimize { window }
            | Self::SetState { window, .. }
            | Self::MoveWindow { window, .. }
            | Self::Close { window }
            | Self::ControlAct { window, .. }
            | Self::SetTopmost { window, .. } => {
                let w = win32::window::window_info(win32::window::WindowId(*window))?;
                win32::border::monitor_at(
                    w.bounds.x + w.bounds.width / 2,
                    w.bounds.y + w.bounds.height / 2,
                )
            }
        }
    }

    /// The window this action acts on: the one it names, or the one in front, which receives
    /// the pointer's and the keyboard's input.
    fn target_window(&self) -> Option<win32::window::WindowId> {
        match self {
            Self::Activate { window, .. }
            | Self::Minimize { window }
            | Self::SetState { window, .. }
            | Self::MoveWindow { window, .. }
            | Self::Close { window }
            | Self::ControlAct { window, .. }
            | Self::SetTopmost { window, .. } => Some(win32::window::WindowId(*window)),
            _ => win32::window::foreground().map(|f| f.id),
        }
    }

    /// The screen point of a click, the one pointer act that brings a window to the front.
    fn clicked_at(&self) -> Option<(i32, i32)> {
        match self {
            Self::Click { x, y, .. } => Some((*x, *y)),
            _ => None,
        }
    }

    /// Whether the action sends mouse or keyboard input, which Windows drops when an elevated
    /// window is in front. A window act does not: it is how an agent gets out of that state.
    pub(crate) fn sends_input(&self) -> bool {
        !matches!(
            self,
            Self::Activate { .. }
                | Self::Minimize { .. }
                | Self::SetState { .. }
                | Self::MoveWindow { .. }
                | Self::Close { .. }
                | Self::ControlAct { .. }
                | Self::SetTopmost { .. }
        )
    }
    fn kind(&self) -> &'static str {
        match self {
            Self::Move { .. } => "mouse_move",
            Self::Click { clicks: 2, .. } => "mouse_double_click",
            Self::Click { .. } => "mouse_click",
            Self::Type { .. } => "keyboard_type_text",
            Self::Scroll { .. } => "mouse_scroll",
            Self::Drag { .. } => "mouse_drag",
            Self::Keys { .. } => "keyboard_press_keys",
            Self::HoldKeys { .. } => "keyboard_hold_keys",
            Self::Activate { .. } => "windows_activate",
            Self::Minimize { .. } => "windows_minimize",
            Self::SetState { .. } => "windows_set_state",
            Self::MoveWindow { .. } => "windows_move",
            Self::Close { .. } => "windows_close",
            Self::ControlAct { .. } => "windows_control_act",
            Self::SetTopmost { .. } => "windows_set_topmost",
            Self::Paste { .. } => "clipboard_paste",
        }
    }

    /// Parameters useful for later review, deliberately excluding typed text and replay keys.
    fn audit_parameters(&self) -> Value {
        match self {
            Self::Move { x, y, aim } => serde_json::json!({"x": x, "y": y, "aim": aim}),
            Self::Click {
                x,
                y,
                button,
                clicks,
                aim,
                hold_ms,
            } => {
                serde_json::json!({"x": x, "y": y, "button": format!("{button:?}"), "clicks": clicks, "aim": aim, "hold_ms": hold_ms})
            }
            Self::Type { text, .. } => {
                serde_json::json!({"characters": text.chars().count(), "content_recorded": false})
            }
            Self::Scroll { x, y, dx, dy, aim } => {
                serde_json::json!({"x": x, "y": y, "dx": dx, "dy": dy, "aim": aim})
            }
            Self::Drag {
                from,
                to,
                button,
                aim,
            } => {
                serde_json::json!({"from": from, "to": to, "button": format!("{button:?}"), "aim": aim})
            }
            Self::Keys { combo, .. } => serde_json::json!({"keys": combo.label}),
            Self::HoldKeys { sequence } => {
                serde_json::json!({"keys": sequence.label, "taps": sequence.taps.len()})
            }
            // The target's kind and its id, never a title or the name that was given.
            Self::Activate { window, by_name } => serde_json::json!({
                "window_id": window,
                "target": if *by_name { "name" } else { "window_id" },
            }),
            Self::Minimize { window } => {
                serde_json::json!({"window_id": window, "target": "window_id"})
            }
            // The window id and the value asked for, never a title.
            Self::SetState { window, state } => {
                serde_json::json!({"window_id": window, "state": state.name()})
            }
            Self::MoveWindow { window, request } => serde_json::json!({
                "window_id": window,
                "x": request.x,
                "y": request.y,
                "width": request.width,
                "height": request.height,
            }),
            Self::Close { window } => serde_json::json!({"window_id": window}),
            // The value may be a password: only its length is kept.
            Self::ControlAct {
                window,
                selector,
                act,
                value,
            } => serde_json::json!({
                "window_id": window,
                "selector": selector,
                "act": act.name(),
                "value_chars": value.as_ref().map(|v| v.chars().count()),
            }),
            Self::SetTopmost { window, topmost } => {
                serde_json::json!({"window_id": window, "topmost": topmost})
            }
            Self::Paste { text, .. } => crate::clipboard::text_parameters(text),
        }
    }
}

/// How an operation ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    /// Every event was delivered. Whether the UI did what was meant is `verification`.
    Completed,
    /// Stopped by physical input or emergency stop before anything irreversible (no click
    /// sent, or no character typed).
    Interrupted,
    /// Stopped part way: some characters or a button press were already delivered.
    Partial,
    /// Windows refused or the result did not match (see `detail`).
    Failed,
    /// Not started: the state did not allow it.
    Refused,
}

/// The record of one operation, returned to the agent and kept for `actions_status`.
#[derive(Debug, Clone, Serialize)]
pub struct Report {
    pub operation_id: String,
    pub action: &'static str,
    pub status: Status,
    /// The fixed value a caller branches on (`crate::code`).
    pub code: &'static str,
    pub interrupted: bool,
    /// For typing: `verified` (the focused field, read through UI Automation, holds exactly
    /// the text inserted), `mismatch`, `focus_moved` or `not_available` (password fields,
    /// controls without a text pattern). For pointer actions, and anything not completed:
    /// `required`, meaning the agent captures the screen to confirm the effect.
    pub verification: &'static str,
    /// For a `mismatch`: how the field differs from what was expected, by counts, never the text
    /// (BUG-013).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub verification_difference: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub final_position: Option<[i32; 2]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub chars_typed: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub chars_total: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub field: Option<FieldReport>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub layout: Option<LayoutId>,
    /// Typos made and corrected (only in prose going to a document field).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub typos_corrected: Option<usize>,
    /// For typing with typos allowed: the seed of the plan, so a `mismatch` can be replayed
    /// exactly (`typing::plan` with `Rng::seeded(seed)`, the same text, layout and profile).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub typing_seed: Option<u64>,
    /// For a line typed into a console that did not read back: counts that say why, never text.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub console: Option<verify::ConsoleCounts>,
    /// For a held key sequence: taps completed and taps asked for.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub taps_sent: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub taps_total: Option<usize>,
    /// For activating or minimizing a window: the window and what was read back after the act
    /// (`window_id`, and `foreground_window_id` and `foreground_is_target`, or `minimized`).
    #[serde(flatten, skip_serializing_if = "Option::is_none")]
    pub window: Option<WindowOutcome>,
    /// For a pointer or keyboard act: the window its input went to, read as the act began (the
    /// one in front). An id only: a title is screen content (BUG-085).
    #[serde(rename = "window_id", skip_serializing_if = "Option::is_none")]
    pub input_window: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    /// The caller's idempotency key, when one was given.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub idempotency_key: Option<String>,
    /// For an action that was carried out: the picture before, the picture after and the record
    /// between them, each a `path` under the Motus data directory or an `error`. The pictures are
    /// covered and written after the act: until then the record says `pending` (BUG-318).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub evidence: Option<Value>,
    /// The video of the act, a path under the Motus data directory, when one was recorded: an
    /// operation names its recordings by it (BUG-167).
    /// It is closed after the act; the evidence record says when it is, or why it was not kept.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub recording: Option<String>,
    /// Why the act has no video when recording is on: the recorder did not start or its clip was
    /// not kept (BUG-179). It names the cause, never screen content.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub recording_error: Option<String>,
    /// What the person touched between Motus's last act and this one (BACKLOG M-92); absent when
    /// the desktop was pristine.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub person_before: Option<Value>,
    /// The gesture the action opened with, `zigzag` or `loops`, when the desktop was at rest.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub start_gesture: Option<&'static str>,
    pub elapsed_ms: u64,
}

/// How long the desktop goes without an action before it is at rest: the next action that sends
/// input opens with a gesture (`crate::gesture`).
const REST_MS: u64 = 30_000;

/// The most wheel notches one scroll call may send per direction.
pub const MAX_NOTCHES: i32 = 50;

pub struct Desktop {
    activity: ActivityMonitor,
    resume_after_ms: u64,
    /// The shared engine of the tests is always paused; the tests of the queue say nobody is here.
    #[cfg(test)]
    pub nobody_here: AtomicBool,
    /// The objectives in progress that the operator asked for by their own words.
    asked: AtomicUsize,
    /// The tick Motus started at; counted as physical input, since the person just launched it.
    started_ms: u64,
    emergency: AtomicBool,
    /// The marker that carries the emergency stop across a restart.
    stop_file: StopFile,
    /// The `wait_change` calls in progress, at most [`watch::MAX_WAITS`].
    #[cfg(feature = "server")]
    waits: watch::WaitSlots,
    executing: AtomicBool,
    /// The tick the last action started or ended at; 0 before the first. A desktop left alone for
    /// [`REST_MS`] is at rest, and the next action that sends input opens with a gesture.
    last_act_ms: AtomicU64,
    /// Counts executions; each one gets the next number.
    generation: AtomicU64,
    /// The number of the execution to end, 0 when none. Naming the execution keeps a late
    /// cancel from ending the one that started after it.
    cancel: AtomicU64,
    /// Which peer's operation is running, and how often each peer was stopped.
    callers: Mutex<Callers>,
    /// The shortest time between two captures for one peer, in milliseconds.
    #[cfg(feature = "capture")]
    peer_capture_interval_ms: AtomicU64,
    /// The tick of each peer's last admitted capture.
    #[cfg(feature = "capture")]
    peer_captures: Mutex<std::collections::HashMap<String, u64>>,
    recording_active: Arc<std::sync::atomic::AtomicUsize>,
    /// Serializes desktop-changing actions; held for an action's whole run.
    scheduler: Arc<tokio::sync::Mutex<()>>,
    journal: Mutex<Journal>,
    steps: StepLog,
    recordings_dir: PathBuf,
    recording_enabled: bool,
    recording_fps: u8,
    recording_max_age_days: u16,
    recording_max_total_mib: u32,
    /// The picture before and after every action; it has no off switch.
    evidence: crate::evidence::Evidence,
    /// The glow on the edge of the monitor being acted on; `None` when turned off or when its
    /// windows could not be created. The tray turns it on, off or to another width while Motus
    /// runs ([`Desktop::set_glow_width`]).
    border: Mutex<Option<Arc<win32::border::Border>>>,
    /// How long a border started later stays up before and after an act: `indicator.border_lead_ms`
    /// and `border_linger_ms`.
    #[cfg_attr(
        not(feature = "server"),
        allow(dead_code, reason = "the tray of the server sets the glow")
    )]
    border_timing: (Duration, Duration),
    /// The glow's colour for each mode (BACKLOG M-43); the tray changes it ([`Desktop::set_glow_colour`]).
    glow: Mutex<crate::origin::Glow>,
    /// Tells the person which act starts and in which mode, when it starts with the glow down
    /// (BACKLOG M-44); `None` without a tray icon or with `indicator.announce_acts` off.
    act_notice: Mutex<Option<ActNotice>>,
    /// Which acts are announced: one per run of acts or change of mode ([`crate::origin::NoticeGate`]).
    notice_gate: Mutex<crate::origin::NoticeGate>,
    /// Where the act in progress lands, for the person who asked to see it (BACKLOG M-93).
    #[cfg(feature = "server")]
    marks: crate::sight::Marks,
    /// The operations running now that keep the border up between their acts ([`Desktop::hold_border`]).
    border_holds: AtomicUsize,
    /// Who holds the turn of the desktop and who waits for it.
    turns: Arc<crate::coordination::Turns>,
    /// What Motus read from and put on the clipboard: memory only, cleared by the emergency stop.
    clipboard: Mutex<crate::clipboard::History>,
}

/// What an engine is built from.
pub struct EngineParts {
    pub activity: ActivityMonitor,
    pub resume_after: Duration,
    pub journal: Journal,
    pub steps: StepLog,
    pub recordings_dir: PathBuf,
    pub recording_enabled: bool,
    pub recording_fps: u8,
    pub recording_max_age_days: u16,
    pub recording_max_total_mib: u32,
    pub evidence: crate::evidence::Evidence,
    pub border: Option<win32::border::Border>,
    /// How long a border started later stays up before and after an act.
    pub border_timing: (Duration, Duration),
    /// The glow's colour for each mode (BACKLOG M-43).
    pub glow: crate::origin::Glow,
    /// The marker file of the emergency stop; `None` keeps it in memory only. The stop starts
    /// on when the file exists.
    pub emergency_file: Option<PathBuf>,
}

impl Desktop {
    pub fn new(parts: EngineParts) -> Self {
        let EngineParts {
            activity,
            resume_after,
            journal,
            steps,
            recordings_dir,
            recording_enabled,
            recording_fps,
            recording_max_age_days,
            recording_max_total_mib,
            evidence,
            border,
            border_timing,
            glow,
            emergency_file,
        } = parts;
        let stop_file = StopFile::new(emergency_file);
        Self {
            activity,
            resume_after_ms: u64::try_from(resume_after.as_millis()).unwrap_or(u64::MAX),
            #[cfg(test)]
            nobody_here: AtomicBool::new(true),
            asked: AtomicUsize::new(0),
            // The start is not the person's input (BUG-021): the pause runs from the last input
            // Windows saw before it. When Windows does not say, from the start, as before.
            started_ms: win32::tick_ms().saturating_sub(win32::input_idle_ms().unwrap_or(0)),
            emergency: AtomicBool::new(stop_file.is_on()),
            stop_file,
            #[cfg(feature = "server")]
            waits: watch::WaitSlots::new(watch::MAX_WAITS),
            executing: AtomicBool::new(false),
            last_act_ms: AtomicU64::new(0),
            generation: AtomicU64::new(0),
            cancel: AtomicU64::new(0),
            callers: Mutex::new(Callers::default()),
            #[cfg(feature = "capture")]
            peer_capture_interval_ms: AtomicU64::new(capture::DEFAULT_PEER_INTERVAL_MS),
            #[cfg(feature = "capture")]
            peer_captures: Mutex::new(std::collections::HashMap::new()),
            recording_active: Arc::new(std::sync::atomic::AtomicUsize::new(0)),
            scheduler: Arc::new(tokio::sync::Mutex::new(())),
            journal: Mutex::new(journal),
            steps,
            recordings_dir,
            recording_enabled,
            recording_fps,
            recording_max_age_days,
            recording_max_total_mib,
            evidence,
            border: Mutex::new(border.map(Arc::new)),
            border_timing,
            glow: Mutex::new(glow),
            act_notice: Mutex::new(None),
            notice_gate: Mutex::new(crate::origin::NoticeGate::default()),
            border_holds: AtomicUsize::new(0),
            #[cfg(feature = "server")]
            marks: crate::sight::Marks::default(),
            // A `motus mcp stdio` process that ended loses its turn and its place at once (BUG-047).
            turns: crate::coordination::Turns::watching(
                crate::coordination::IDLE_MS,
                std::sync::Arc::new(|id: &str| {
                    crate::coordination::stdio_pid(id)
                        .is_some_and(|pid| !win32::pipe::process_running(pid))
                }),
            ),
            clipboard: Mutex::new(crate::clipboard::History::default()),
        }
    }

    /// The turn of the desktop.
    #[cfg_attr(
        not(feature = "server"),
        allow(dead_code, reason = "used by the tool dispatch of the MCP server")
    )]
    pub(crate) fn turns(&self) -> &Arc<crate::coordination::Turns> {
        &self.turns
    }

    #[cfg_attr(
        not(feature = "server"),
        allow(dead_code, reason = "used by the MCP server only")
    )]
    /// Whether the action border is on, and whether Windows keeps it out of captures.
    pub fn border_status(&self) -> Option<bool> {
        self.border().map(|border| border.excluded_from_capture())
    }

    /// The border now, when it is on. A clone of its handle: an act keeps the border it started
    /// with even if the tray turns it off meanwhile.
    fn border(&self) -> Option<Arc<win32::border::Border>> {
        self.border.lock().ok().and_then(|border| border.clone())
    }

    #[cfg(feature = "server")]
    pub(crate) fn marks(&self) -> &crate::sight::Marks {
        &self.marks
    }

    /// The glow's colours now.
    fn glow(&self) -> crate::origin::Glow {
        self.glow
            .lock()
            .map_or_else(|_| crate::origin::Glow::default(), |glow| *glow)
    }

    #[cfg_attr(
        not(feature = "server"),
        allow(dead_code, reason = "the tray of the server sets the glow")
    )]
    /// The glow's width now, in physical pixels; 0 when it is off.
    pub fn glow_width(&self) -> i32 {
        self.border().map_or(0, |border| border.thickness())
    }

    #[cfg_attr(
        not(feature = "server"),
        allow(dead_code, reason = "the tray of the server sets the glow")
    )]
    /// Sets the glow's width (BACKLOG M-42): 0 takes the border away, any other width starts it
    /// when it was off. Out-of-range widths are the caller's to refuse; the tray offers none.
    pub fn set_glow_width(&self, pixels: i32) -> Result<(), String> {
        let Ok(mut border) = self.border.lock() else {
            return Err("the border's lock is poisoned".to_owned());
        };
        if pixels == 0 {
            if let Some(old) = border.take() {
                old.retire();
            }
            return Ok(());
        }
        if let Some(on) = border.as_ref() {
            on.set_thickness(pixels);
            return Ok(());
        }
        let mut started = win32::border::Border::start(pixels).map_err(|e| e.to_string())?;
        (started.lead, started.linger) = self.border_timing;
        *border = Some(Arc::new(started));
        Ok(())
    }

    #[cfg_attr(
        not(feature = "server"),
        allow(dead_code, reason = "the tray of the server sets the glow")
    )]
    /// Sets the glow's colour for one mode (BACKLOG M-42); the next act uses it.
    pub fn set_glow_colour(&self, mode: crate::origin::Mode, colour: win32::border::Rgb) {
        if let Ok(mut glow) = self.glow.lock() {
            match mode {
                crate::origin::Mode::Tools => glow.tools = colour,
                crate::origin::Mode::Hybrid => glow.hybrid = colour,
                crate::origin::Mode::Agent => glow.agent = colour,
            }
        }
    }

    #[cfg_attr(
        not(feature = "server"),
        allow(dead_code, reason = "the tray of the server sets the glow")
    )]
    /// What the tray's menu marks: the width and the colour of each mode.
    pub fn glow_menu(&self) -> win32::tray::GlowMenu {
        let glow = self.glow();
        win32::tray::GlowMenu {
            width: self.glow_width(),
            colours: [glow.tools, glow.hybrid, glow.agent],
        }
    }

    fn last_physical_ms(&self) -> u64 {
        self.activity
            .last_physical_ms()
            .unwrap_or(0)
            .max(self.started_ms)
    }

    /// The code of what keeps agent actions from running now: the person's input (`human_paused`),
    /// the session locked or the emergency stop; `None` when actions may run.
    #[cfg_attr(
        not(feature = "server"),
        allow(dead_code, reason = "used by the MCP server only")
    )]
    pub fn pause_code(&self) -> Option<&'static str> {
        match self.state() {
            State::PausedByHuman { .. } => Some(crate::code::HUMAN_PAUSED),
            State::SessionLocked { .. } => Some(crate::code::SESSION_LOCKED),
            State::SecureDesktop { .. } => Some(crate::code::SECURE_DESKTOP),
            State::EmergencyStop => Some(crate::code::EMERGENCY_STOP),
            _ => None,
        }
    }

    /// Why the engine is paused now (`engine_start` or `physical_input`); `None` when it is not
    /// paused by the person.
    pub fn pause_cause(&self) -> Option<&'static str> {
        match self.read_state() {
            (State::PausedByHuman { .. }, Some(watching)) => Some(watching),
            (State::PausedByHuman { .. }, None) => Some(pause_cause(
                self.activity.last_physical_ms(),
                self.started_ms,
            )),
            _ => None,
        }
    }

    #[cfg_attr(
        not(feature = "server"),
        allow(dead_code, reason = "asked by the runs and the queue of the server")
    )]
    /// Why nothing may start or go on now because the person is at the computer; `None` when they
    /// are away. While it is `Some`, no objective and no turn is given, one that only reads
    /// included (BUG-369).
    pub fn person_present(&self) -> Option<String> {
        #[cfg(test)]
        if self.nobody_here.load(Ordering::Acquire) {
            return None;
        }
        // Their own words lift it for the objective they asked for; each act still waits for
        // their hands to be off.
        if self.asked.load(Ordering::Acquire) > 0 {
            return None;
        }
        let state = self.state();
        matches!(state, State::PausedByHuman { .. })
            .then(|| describe_with(&state, self.pause_cause()))
    }

    /// Whether the person touched the computer since Motus last acted (BACKLOG M-92): `pristine`, or
    /// `touched` with when it began, how long ago the last input was, and with what.
    pub fn person(&self) -> Value {
        match self.activity.touch() {
            None => serde_json::json!({ "state": "pristine" }),
            Some(touch) => {
                let mut said = touch_json(touch, win32::tick_ms());
                said["state"] = "touched".into();
                said["still_here"] = matches!(self.state(), State::PausedByHuman { .. }).into();
                said
            }
        }
    }

    /// The event that last counted as the person's (device, message, pointer delta, how long
    /// ago), so a `paused_by_human` nobody caused can be traced. Never which key.
    pub fn last_physical_event(&self) -> Option<Value> {
        let event = self.activity.last_event()?;
        Some(serde_json::json!({
            "device": match event.device {
                win32::activity::Device::Mouse => "mouse",
                win32::activity::Device::Keyboard => "keyboard",
                win32::activity::Device::Unseen => "unseen",
            },
            "message": win32::activity::message_name(event.message),
            "dx": event.dx,
            "dy": event.dy,
            "ms_ago": win32::tick_ms().saturating_sub(event.at_ms),
            "missed_by_hooks": self.activity.missed(),
        }))
    }

    #[cfg_attr(
        not(feature = "server"),
        allow(dead_code, reason = "set by the server's tray menu only")
    )]
    /// Turns the emergency stop on or off. On: nothing is sent, and an action in progress
    /// stops at its next check (within a few milliseconds) as if the person had moved. The
    /// flag changes first and always; the marker file follows it, and a file that cannot be
    /// written is a warning. One lock covers both, so concurrent calls leave the flag and the
    /// file agreeing; readers of the flag stay lock-free.
    pub fn set_emergency(&self, on: bool) {
        self.stop_file.apply(&self.emergency, on);
        if on {
            // The stop ends the turn in progress; whoever waits keeps their place.
            self.turns.end_turn();
            // And it makes Motus forget the clipboard text it held.
            self.clear_clipboard_history();
            // No operation keeps the border up past the stop; an act in progress hides it as it ends.
            if !self.executing.load(Ordering::Acquire)
                && let Some(border) = self.border()
            {
                border.hide();
            }
        }
    }

    pub fn state(&self) -> State {
        self.read_state().0
    }

    /// The state, and what keeps the person here when it is not their input (BUG-369). During an
    /// objective only their input counts: it began with nobody here, and a program it opened may
    /// fill the screen.
    fn read_state(&self) -> (State, Option<&'static str>) {
        // An objective the operator asked for by their own words waits only for their hands to be
        // off, and a game or a video in front does not hold it (BUG-369).
        let asked = self.asked.load(Ordering::Acquire) > 0;
        let resume_after_ms = if asked {
            self.resume_after_ms.min(ASKED_QUIET_MS)
        } else {
            self.resume_after_ms
        };
        let state = decide(
            win32::tick_ms(),
            self.last_physical_ms(),
            resume_after_ms,
            self.emergency.load(Ordering::Acquire),
            &input_desktop(),
            self.executing.load(Ordering::Acquire),
        );
        if state == State::Available
            && !asked
            && self.border_holds.load(Ordering::Acquire) == 0
            && let Some(watching) = win32::window::person_watching()
        {
            return (
                State::PausedByHuman {
                    resumes_in_ms: self.resume_after_ms,
                },
                Some(watching),
            );
        }
        (state, None)
    }

    /// Lets `ms` milliseconds pass without touching the desktop (`crate::wait`): no scheduler
    /// turn, no border, no clip, no input, in every state. Ends early only on the emergency
    /// stop. More than the limit is refused.
    pub async fn wait(&self, ms: u64) -> Value {
        if let Some(why) = crate::wait::refusal(ms) {
            return crate::code::refused("wait", why);
        }
        let ended = crate::wait::run(ms, || self.emergency.load(Ordering::Acquire)).await;
        serde_json::json!({
            "action": "wait",
            "code": if ended.by == crate::wait::ELAPSED { crate::code::OK } else { ended.by },
            "elapsed_ms": ended.elapsed_ms,
            "ended_by": ended.by,
            "state": self.state(),
        })
    }

    /// The report of operation `operation_id` of `scope` (`Caller::scope`); another scope's
    /// operation is not found.
    pub fn report(&self, scope: &str, operation_id: &str) -> Option<Value> {
        let journal = self.journal.lock().ok()?;
        journal.by_id(scope, operation_id).map(|e| e.report.clone())
    }

    #[cfg_attr(
        not(feature = "server"),
        allow(dead_code, reason = "exposed by MCP history while the server runs")
    )]
    /// The last `n` steps (at most 100) of `scope`.
    pub fn recent_steps(&self, scope: &str, n: usize) -> Vec<Value> {
        self.steps.recent(scope, n.min(100))
    }

    #[cfg_attr(
        not(feature = "server"),
        allow(dead_code, reason = "used by the tray while the MCP server runs")
    )]
    pub fn recording_active(&self) -> bool {
        self.recording_active.load(Ordering::Acquire) > 0
    }

    #[cfg_attr(
        not(feature = "server"),
        allow(dead_code, reason = "used by the MCP server only")
    )]
    pub fn recent_reports(&self, scope: &str, n: usize) -> Vec<Value> {
        self.journal
            .lock()
            .map(|j| j.recent(scope, n))
            .unwrap_or_default()
    }

    /// Keeps `report` in the journal under `scope`; a local caller's `session` goes with it, so
    /// `status` can tell one local session's operations from another's (BUG-058).
    fn remember(&self, scope: &str, session: Option<&str>, report: &Report) -> Value {
        let mut value = serde_json::to_value(report).unwrap_or_else(
            |e| serde_json::json!({ "operation_id": report.operation_id, "error": e.to_string() }),
        );
        if let Some(session) = session {
            value["session"] = serde_json::json!(session);
        }
        if let Ok(mut journal) = self.journal.lock() {
            journal.push(Entry {
                scope: scope.to_owned(),
                // A refusal did nothing, so it does not use up the key: retrying the same key
                // once the desktop is available runs the action.
                key: (report.status != Status::Refused)
                    .then(|| report.idempotency_key.clone())
                    .flatten(),
                report: value.clone(),
            });
        }
        value
    }

    /// The earlier report of `scope` for `key`, marked `replayed`, when there is one.
    /// The report of the action this scope ran under `key`, when the journal has one.
    #[cfg_attr(
        not(feature = "server"),
        allow(dead_code, reason = "used by the MCP server only")
    )]
    pub fn by_key(&self, scope: &str, key: &str) -> Option<Value> {
        self.replay(scope, key)
    }

    fn replay(&self, scope: &str, key: &str) -> Option<Value> {
        let journal = self.journal.lock().ok()?;
        let mut report = journal.by_key(scope, key)?.report.clone();
        report["replayed"] = Value::Bool(true);
        Some(report)
    }

    /// Runs one action to its end, interruption or refusal, and returns its report.
    ///
    /// With an idempotency key already in the journal for this caller's scope, nothing runs:
    /// the earlier report comes back marked `replayed`. The key is checked after the scheduler
    /// is taken, so a duplicate sent while the first is still running waits for it and then
    /// replays it. Another scope's key is a different key.
    ///
    /// The operation is its own task: a caller that goes away (a cancelled request, a closed
    /// connection) does not end it, so the scheduler turn, the border and the recording are
    /// released only when the action has really ended. Its report stays in the journal.
    pub async fn run(
        self: &Arc<Self>,
        action: Action,
        key: Option<String>,
        caller: Caller,
    ) -> Value {
        let kind = action.kind();
        let me = Arc::clone(self);
        // The act runs on a task of its own and keeps the mark of who decided it (BACKLOG M-43).
        match crate::origin::to_end(async move { me.run_owned(action, key, caller).await }).await {
            Some(report) => report,
            None => serde_json::to_value(blank(
                &new_id(),
                kind,
                Status::Failed,
                Some("the operation's task ended without a report".into()),
            ))
            .unwrap_or(Value::Null),
        }
    }

    /// Stops what `peer` has in progress: its running operation ends at its next check and
    /// reports `stopped_by_person`, and any operation of that peer still waiting for its turn
    /// is refused with the same code when it gets it. Another peer's operation, and every
    /// local one, is left alone. A request that arrives after this call is not affected.
    #[cfg_attr(
        not(feature = "server"),
        allow(dead_code, reason = "called by the node through the engine handle")
    )]
    pub fn stop_caller(&self, peer: &str) {
        // A stopped peer also loses its turn of the desktop and its place in the queue.
        self.turns.end_identity(&format!("peer:{peer}"));
        let Ok(mut callers) = self.callers.lock() else {
            return;
        };
        // Counted and read under one lock: an operation that registers after this line sees the
        // new count and does not start; one registered before it is named here. Numbers only
        // grow, so a mark for an execution that ends first matches no later one.
        if let Some(generation) = callers.stop(peer) {
            crate::code::mark_cancel(&self.cancel, generation);
        }
    }

    /// Under the callers lock: whether `caller`'s operation may start, and, when it may and it
    /// is a peer's, registered as the running one. Local operations always may.
    fn admit(&self, caller: &Caller, seen: Option<u64>, generation: u64) -> bool {
        let Some(peer) = caller.peer() else {
            return true;
        };
        // No count means the lock was poisoned at arrival: refuse rather than guess.
        let Some(seen) = seen else {
            return false;
        };
        let Ok(mut callers) = self.callers.lock() else {
            return false;
        };
        if !callers.may_start(peer, seen) {
            return false;
        }
        callers.register(generation, peer);
        true
    }

    async fn run_owned(
        self: &Arc<Self>,
        action: Action,
        key: Option<String>,
        caller: Caller,
    ) -> Value {
        // The stopwatch of the `act` line: it runs from here to the end of the act.
        let laps = Laps::start();
        let operation_id = new_id();
        let kind = action.kind();
        let parameters = action.audit_parameters();
        let requested_at_ms = unix_ms();
        // Writes the line however this function ends.
        let mut act_line = ActLine::new(laps, &operation_id, kind, requested_at_ms);
        let scope = caller.scope();
        let caller_json = serde_json::to_value(&caller).unwrap_or(Value::Null);
        // Noted when the request arrives, before it waits for the scheduler.
        let stops_seen = caller
            .peer()
            .and_then(|peer| self.callers.lock().ok().map(|c| c.stops_of(peer)));
        if let Some(k) = key.as_deref()
            && !journal::valid_key(k)
        {
            let mut r = blank(
                &operation_id,
                kind,
                Status::Refused,
                Some(format!(
                    "idempotency_key must be 1 to {} visible ASCII characters",
                    journal::MAX_KEY
                )),
            );
            r.idempotency_key = None;
            // The line is built before the history is written.
            drop(act_line);
            self.steps.append(&serde_json::json!({
                "operation_id": operation_id,
                "at_unix_ms": requested_at_ms,
                "action": kind,
                "caller": caller_json,
                "parameters": parameters,
                "status": "refused",
                "code": r.code,
                "elapsed_ms": 0,
                "recording_error": "invalid idempotency key"
            }));
            return serde_json::to_value(&r).unwrap_or(Value::Null);
        }
        let _turn = self.scheduler.lock().await;
        act_line.lap("queue");
        if let Some(replayed) = key.as_deref().and_then(|k| self.replay(&scope, k)) {
            // Nothing was done: no line.
            act_line.disarm();
            return replayed;
        }
        let started = Instant::now();
        let mut clip_path: Option<PathBuf> = None;
        let mut recording_error: Option<String> = None;
        // `None` while the clip is still being closed.
        let mut recording_frames = Some(0u64);
        let mut clip: Option<crate::evidence::Clip> = None;
        let mut person_before: Option<Value> = None;
        let mut pictures: Option<(Shots, Value, Option<Value>)> = None;
        // Only this task takes numbers, and only while it holds the scheduler turn.
        let next_generation = self.generation.load(Ordering::Acquire) + 1;
        // The person's input is counted from here, read before the desktop is found free: a key
        // or a move after this point, during the border's lead or the picture before the act,
        // stops it (BUG-109). Read after `execute` starts, it let that input through.
        let epoch = self.activity.epoch();
        let report = match self.state() {
            // An elevated window is in front: Windows would drop the input and report nothing,
            // so nothing is sent and the caller is told why.
            State::Available if self.elevated_in_front(&action) => {
                act_line.lap("checks");
                Report {
                    code: crate::code::ELEVATED_WINDOW,
                    ..blank(
                        &operation_id,
                        kind,
                        Status::Refused,
                        Some(window_act::ELEVATED_DETAIL.into()),
                    )
                }
            }
            // The peer was stopped while this operation waited for its turn: nothing is sent.
            State::Available if !self.admit(&caller, stops_seen, next_generation) => {
                act_line.lap("checks");
                Report {
                    code: crate::code::STOPPED_BY_PERSON,
                    ..blank(
                        &operation_id,
                        kind,
                        Status::Refused,
                        Some("stopped for this caller by the person at this machine".into()),
                    )
                }
            }
            State::Available => {
                act_line.lap("checks");
                let generation = next_generation;
                self.generation.store(generation, Ordering::Release);
                self.executing.store(true, Ordering::Release);
                // Motus acts again: what the person did meanwhile goes in this act's report, and the
                // state is pristine from here.
                person_before = self
                    .activity
                    .take_touch()
                    .map(|touch| touch_json(touch, win32::tick_ms()));
                // Dropped at the end of this arm, and also if anything in it panics: the
                // border never stays up and the desktop never stays `executing`.
                let running = Running { desktop: self };
                let monitor = action.monitor();
                act_line.pass();
                // The border marks the monitor where the action lands, for as long as it runs.
                if let Some(border) = self.border()
                    && let Some(area) = monitor
                {
                    let mode = crate::origin::now();
                    let shown = border.show(area, self.glow().of_mode(mode));
                    self.tell_act(kind, mode);
                    if shown && !border.lead.is_zero() {
                        // The border is seen before the act, not at the same instant.
                        tokio::time::sleep(border.lead).await;
                    }
                    act_line.lap("border");
                }
                #[cfg(feature = "server")]
                {
                    act_line.pass();
                    self.marks.before(action.place()).await;
                    act_line.lap("marks");
                }
                let mut recorder = if self.recording_enabled {
                    match monitor {
                        Some(area) => {
                            act_line.pass();
                            let path = self.recordings_dir.join(format!("{operation_id}.mp4"));
                            let begun = match crate::recording::Recording::start(
                                area,
                                &path,
                                self.recording_fps,
                                Arc::clone(&self.recording_active),
                                self.evidence.covers(),
                            ) {
                                Ok(recorder) => Some(recorder),
                                Err(e) => {
                                    recording_error = Some(e);
                                    None
                                }
                            };
                            act_line.lap("recorder_start");
                            begun
                        }
                        None => {
                            recording_error = Some("could not identify the target monitor".into());
                            None
                        }
                    }
                } else {
                    None
                };
                let me = Arc::clone(self);
                let id = operation_id.clone();
                // The pictures show the monitor the action lands on; with none identified, the
                // whole desktop.
                let area = monitor.unwrap_or_else(win32::virtual_screen);
                let target = action.target_window();
                // Where the input of a pointer or keyboard act went, for its report (BUG-085).
                let input_window = action.sends_input().then_some(target).flatten();
                // The window under a click, read before it: the click may bring it to the front
                // (BUG-266) or close it.
                let clicked = action
                    .clicked_at()
                    .and_then(|(x, y)| win32::window::root_at(x, y));
                let stem = crate::evidence::Evidence::stem(requested_at_ms, &operation_id);
                // A control act's pictures outline the control it is on (the operator, 2026-12-14);
                // every other act's pictures are as they were.
                let marked = match &action {
                    Action::ControlAct {
                        window, selector, ..
                    } => Some((*window, selector.clone())),
                    _ => None,
                };
                let laps = Arc::clone(&act_line.laps);
                let joined = tokio::task::spawn_blocking(move || {
                    // Read before the act: a press may close the control's window.
                    let mark = marked.and_then(|(window, selector)| {
                        win32::control::screen_rect(win32::window::WindowId(window), &selector)
                    });
                    // Read before the act: a window it closes is gone afterwards.
                    let window = crate::evidence::window_brief(target);
                    let debug = me
                        .evidence
                        .debug()
                        .then(|| crate::evidence::window_debug(target));
                    stopwatch(&laps).pass();
                    let before = crate::evidence::Evidence::look(area, mark);
                    stopwatch(&laps).lap("before");
                    let (report, gesture) = me.execute(id, action, generation, epoch);
                    stopwatch(&laps).lap("act");
                    let after = crate::evidence::Evidence::look(area, mark);
                    stopwatch(&laps).lap("after");
                    let shots = Shots {
                        stem,
                        before,
                        after,
                    };
                    (report, shots, window, debug, gesture)
                })
                .await;
                if let Some(active) = recorder.take() {
                    // The act does not wait for the frame being covered (BUG-318).
                    active.stop(
                        joined
                            .as_ref()
                            .ok()
                            .and_then(|(_, shots, ..)| shots.after.as_ref().ok())
                            .map(|look| Arc::clone(&look.frame)),
                    );
                    let path = active.path().to_path_buf();
                    let failed = active.is_over();
                    let (dir, days, mib) = (
                        self.recordings_dir.clone(),
                        self.recording_max_age_days,
                        self.recording_max_total_mib,
                    );
                    let close = move || {
                        let (path, error, frames) = active.finish();
                        crate::recording::apply_retention(&dir, days, mib, path.as_deref());
                        (path, error, frames)
                    };
                    if failed {
                        let (path, error, frames) = close();
                        clip_path = path;
                        recording_error = error;
                        recording_frames = Some(frames);
                    } else {
                        clip_path = Some(path);
                        recording_frames = None;
                        clip = Some(Box::new(move || {
                            let (path, error, frames) = close();
                            if let Some(why) = &error {
                                tracing::warn!(error = %why, "the video of an act was not kept");
                            }
                            serde_json::json!({
                                "path": path.map(|p| p.to_string_lossy().into_owned()),
                                "error": error,
                                "frames": frames,
                            })
                        }));
                    }
                }
                drop(running);
                #[cfg(feature = "server")]
                self.marks.after();
                match joined {
                    Ok((mut report, shots, window, debug, gesture)) => {
                        act_line.gesture = gesture;
                        if report.window.is_none() {
                            report.input_window = went_to(
                                input_window,
                                clicked,
                                win32::window::foreground().map(|f| f.id),
                            )
                            .map(|w| w.0);
                        }
                        pictures = Some((shots, window, debug));
                        report
                    }
                    Err(e) => blank(
                        &operation_id,
                        kind,
                        Status::Failed,
                        Some(format!("the action thread failed: {e}")),
                    ),
                }
            }
            other => {
                act_line.lap("checks");
                Report {
                    code: crate::code::for_state(&other),
                    ..blank(
                        &operation_id,
                        kind,
                        Status::Refused,
                        Some(format!(
                            "not available: {}",
                            describe_with(&other, self.pause_cause())
                        )),
                    )
                }
            }
        };
        let mut report = report;
        report.elapsed_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
        tracing::info!(
            operation_id = %report.operation_id,
            action = report.action,
            status = ?report.status,
            elapsed_ms = report.elapsed_ms,
            "action"
        );
        report.idempotency_key = key;
        if let Some((shots, window, debug)) = pictures {
            let mut record = serde_json::json!({
                "operation_id": report.operation_id,
                "at_unix_ms": requested_at_ms,
                "action": report.action,
                "status": format!("{:?}", report.status).to_ascii_lowercase(),
                "code": report.code,
                "elapsed_ms": report.elapsed_ms,
                "window": window,
            });
            if let Some(debug) = debug {
                record["debug"] = serde_json::json!({
                    "intention": { "action": report.action, "parameters": parameters, "caller": caller_json },
                    "window": debug,
                });
            }
            let me = Arc::clone(self);
            let kept = crate::evidence::Kept {
                stem: shots.stem,
                before: shots.before,
                after: shots.after,
                record,
                clip: clip.take(),
            };
            act_line.pass();
            act_line.backlog = Some(self.evidence.busy());
            report.evidence = tokio::task::spawn_blocking(move || me.evidence.keep(kept))
                .await
                .ok();
            act_line.lap("hand_over");
        }
        if let Some(clip) = clip {
            // The act left no pictures to write it with.
            let _ = tokio::task::spawn_blocking(clip).await;
            // The recording is closed here in place of the evidence worker: the same stage.
            act_line.lap("hand_over");
        }
        let recording = clip_path.as_ref().map(|p| p.to_string_lossy().into_owned());
        report.recording.clone_from(&recording);
        report.recording_error.clone_from(&recording_error);
        report.person_before.clone_from(&person_before);
        // The line is built before the history and the journal are written.
        drop(act_line);
        self.steps.append(&serde_json::json!({
            "operation_id": report.operation_id,
            "at_unix_ms": requested_at_ms,
            "action": report.action,
            "caller": caller_json,
            "parameters": parameters,
            "status": format!("{:?}", report.status).to_ascii_lowercase(),
            "code": report.code,
            "elapsed_ms": report.elapsed_ms,
            "recording_path": recording,
            "recording_frames": recording_frames,
            "start_gesture": report.start_gesture,
            "recording_error": recording_error,
            "person_before": person_before,
            "evidence": report.evidence
        }));
        let session = match &caller {
            Caller::Local { session, .. } => Some(session.as_str()),
            _ => None,
        };
        self.remember(&scope, session, &report)
    }

    /// Whether `action` sends input and an elevated window holds the foreground. Reads the
    /// foreground only for an action that sends input.
    fn elevated_in_front(&self, action: &Action) -> bool {
        action.sends_input()
            && window_act::input_gate(true, &window_act::front_now(), window_act::own_level())
                == window_act::Gate::Elevated
    }

    /// Carries out one action. When the desktop was at rest and the action sends input, the
    /// pointer first makes the opening gesture (`crate::gesture`), under the same guard: input from
    /// the person during the gesture stops the action too.
    /// `epoch` is the input mark read when the desktop was found free: input since then stops
    /// the act.
    /// Answers the report and, when the opening gesture was made, the time it took.
    fn execute(
        &self,
        operation_id: String,
        action: Action,
        generation: u64,
        epoch: u64,
    ) -> (Report, Option<Duration>) {
        let rested = self.at_rest();
        let mut gesture_time = None;
        let gesture = if rested && action.sends_input() {
            let began = Instant::now();
            let made = self.start_gesture(&Guard {
                desktop: self,
                generation,
                epoch,
            });
            gesture_time = Some(began.elapsed());
            made
        } else {
            None
        };
        let mut report = self.execute_under(
            operation_id,
            action,
            Guard {
                desktop: self,
                generation,
                epoch,
            },
        );
        report.start_gesture = gesture.map(crate::gesture::Kind::name);
        self.last_act_ms.store(win32::tick_ms(), Ordering::Release);
        (report, gesture_time)
    }

    /// Whether the desktop has been at rest, and the clock of rest restarted from now.
    fn at_rest(&self) -> bool {
        let now = win32::tick_ms();
        let last = self.last_act_ms.swap(now, Ordering::AcqRel);
        last == 0 || now.saturating_sub(last) >= REST_MS
    }

    /// The opening gesture from where the pointer rests, kept on the desktop. Gives the pointer
    /// up at once when the guard stops (the person, the emergency stop, a cancel); the action that
    /// follows then stops on the same guard. Returns the kind when it ran to its end.
    fn start_gesture(&self, guard: &Guard<'_>) -> Option<crate::gesture::Kind> {
        let from = input::cursor_pos().ok()?;
        let screen = win32::virtual_screen();
        let bounds = Bounds {
            min_x: screen.x,
            min_y: screen.y,
            max_x: screen.x + screen.width - 1,
            max_y: screen.y + screen.height - 1,
        };
        let plan = crate::gesture::plan(from, bounds, &mut Rng::from_entropy());
        for step in &plan.steps {
            guard.check(None, false).ok()?;
            let at = input::move_to(step.x, step.y).ok()?;
            guard.wait(u64::from(step.wait_ms), Some(at), false).ok()?;
        }
        Some(plan.kind)
    }

    fn execute_under(&self, operation_id: String, action: Action, guard: Guard<'_>) -> Report {
        let kind = action.kind();
        let result = match action {
            Action::Move { x, y, aim } => self.move_aimed(&guard, x, y, aim).map(|at| (at, None)),
            Action::Click {
                x,
                y,
                button,
                clicks,
                aim,
                hold_ms,
            } => self.do_click(&guard, x, y, button, clicks, aim, hold_ms),
            // The window the text is for, compared before the first character with the rule of the
            // keys: another program in front refuses the typing, nothing sent (BUG-284).
            Action::Type { text, window } => match expected_in_front(window) {
                Ok(()) => return self.do_type(&guard, &operation_id, &text),
                Err(stop) => Err(stop),
            },
            Action::Scroll { x, y, dx, dy, aim } => self.do_scroll(&guard, x, y, dx, dy, aim),
            Action::Drag {
                from,
                to,
                button,
                aim,
            } => self.do_drag(&guard, from, to, button, aim),
            Action::Keys { combo, window } => self.do_keys(&guard, &combo, window),
            Action::HoldKeys { sequence } => {
                return self.do_hold_keys(&guard, &operation_id, &sequence);
            }
            Action::Activate { window, .. } => {
                return self.do_window(&guard, &operation_id, kind, || {
                    window_act::activate(&window_act::Real, window)
                });
            }
            Action::Minimize { window } => {
                return self.do_window(&guard, &operation_id, kind, || {
                    window_act::minimize(&window_act::Real, window)
                });
            }
            Action::SetState { window, state } => {
                return self.do_window(&guard, &operation_id, kind, || {
                    window_act::set_state(&window_act::Real, window, state)
                });
            }
            Action::MoveWindow { window, request } => {
                return self.do_window(&guard, &operation_id, kind, || {
                    window_act::move_window(&window_act::Real, window, request)
                });
            }
            Action::Close { window } => {
                return self.do_window(&guard, &operation_id, kind, || {
                    window_act::close(&window_act::Real, window)
                });
            }
            Action::SetTopmost { window, topmost } => {
                return self.do_window(&guard, &operation_id, kind, || {
                    window_act::set_topmost(&window_act::Real, window, topmost)
                });
            }
            Action::ControlAct {
                window,
                selector,
                act,
                value,
            } => {
                let act = (act, value.as_deref());
                return self.do_control(&guard, &operation_id, kind, (window, &selector), act);
            }
            Action::Paste { text, window } => self.do_paste(&guard, &text, window),
        };
        match result {
            Ok((at, partial)) => Report {
                final_position: Some([at.0, at.1]),
                ..blank(&operation_id, kind, Status::Completed, partial)
            },
            Err(Stop::Human { at, sent_button }) => Report {
                final_position: at.map(|p| [p.0, p.1]),
                interrupted: true,
                code: guard.code(),
                ..blank(
                    &operation_id,
                    kind,
                    if sent_button {
                        Status::Partial
                    } else {
                        Status::Interrupted
                    },
                    Some(guard.why().into()),
                )
            },
            Err(Stop::Os(e)) => blank(&operation_id, kind, Status::Failed, Some(e)),
            Err(Stop::Refused { code, detail }) => Report {
                code,
                ..blank(&operation_id, kind, Status::Refused, Some(detail))
            },
        }
    }

    /// A pointer move meant for window `aim`: with another window under the destination the
    /// pointer stays where it is (M-106). With no aim, [`Self::do_move`] as it is.
    fn move_aimed(
        &self,
        guard: &Guard<'_>,
        x: i32,
        y: i32,
        aim: Option<i64>,
    ) -> Result<(i32, i32), Stop> {
        if aim.is_some() {
            on_screen(x, y)?;
            under_point(aim, (x, y), || "the pointer was not moved".to_owned())?;
        }
        self.do_move(guard, x, y)
    }

    fn do_move(&self, guard: &Guard<'_>, x: i32, y: i32) -> Result<(i32, i32), Stop> {
        let screen = win32::virtual_screen();
        if !screen.contains(x, y) {
            return Err(Stop::Os(out_of_screen(x, y, &screen)));
        }
        let from = input::cursor_pos().map_err(Stop::os)?;
        let bounds = Bounds {
            min_x: screen.x,
            min_y: screen.y,
            max_x: screen.x + screen.width - 1,
            max_y: screen.y + screen.height - 1,
        };
        let steps = motion::plan(from, (x, y), bounds, &mut Rng::from_entropy());
        let mut at = from;
        for step in steps {
            guard.check(Some(at), false)?;
            at = input::move_to(step.x, step.y).map_err(Stop::os)?;
            guard.wait(u64::from(step.wait_ms), Some(at), false)?;
        }
        if at != (x, y) {
            return Err(Stop::Os(missed(x, y, at)));
        }
        Ok(at)
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "one value per field of Action::Click"
    )]
    fn do_click(
        &self,
        guard: &Guard<'_>,
        x: i32,
        y: i32,
        button: Button,
        clicks: u8,
        aim: Option<i64>,
        hold_ms: u32,
    ) -> Result<((i32, i32), Option<String>), Stop> {
        // Refused before the pointer travels when the place is already covered (BUG-350): the
        // travel is most of a click's time. It is read again just before each press.
        if aim.is_some() {
            on_screen(x, y)?;
            under_point(aim, (x, y), || "nothing was clicked".to_owned())?;
        }
        let at = self.do_move(guard, x, y)?;
        let hold_ms = held_for(hold_ms, clicks)?;
        let mut rng = Rng::from_entropy();
        // A short hesitation between arriving and pressing.
        guard.wait(rng.range(40.0, 120.0) as u64, Some(at), false)?;
        for n in 0..clicks.max(1) {
            if n > 0 {
                guard.wait(rng.range(70.0, 140.0) as u64, Some(at), true)?;
            }
            // The pointer must still be where it was sent before pressing.
            if input::cursor_pos().map_err(Stop::os)? != at {
                return Err(Stop::Human {
                    at: Some(at),
                    sent_button: n > 0,
                });
            }
            guard.check(Some(at), n > 0)?;
            // What is under the point, read just before each press: a click meant for one window
            // never lands on another that came over it (BUG-114).
            aimed(
                aim,
                |w| win32::window::point_belongs_to(at.0, at.1, win32::window::WindowId(w)),
                || win32::window::root_at(at.0, at.1).and_then(covering_brief),
                n,
            )?;
            input::button(button, Press::Down).map_err(Stop::os)?;
            // Held for a human-length press; the button is always released, even when
            // interrupted, because Motus pressed it.
            let down_for = match hold_ms {
                0 => rng.range(55.0, 115.0) as u64,
                ms => u64::from(ms),
            };
            let held = guard.wait(down_for, Some(at), true);
            let up = input::button(button, Press::Up);
            held?;
            up.map_err(Stop::os)?;
        }
        Ok((at, (hold_ms > 0).then(|| format!("held {hold_ms} ms"))))
    }

    /// Moves to the point, then turns the wheel one notch at a time, in short bursts that
    /// speed up the way a finger does, pausing between bursts. With `aim`, each notch goes only
    /// while the person's wheel routing gives it to that window (M-106, BUG-294).
    fn do_scroll(
        &self,
        guard: &Guard<'_>,
        x: i32,
        y: i32,
        dx: i32,
        dy: i32,
        aim: Option<i64>,
    ) -> Result<((i32, i32), Option<String>), Stop> {
        if dx.abs() > MAX_NOTCHES || dy.abs() > MAX_NOTCHES {
            return Err(Stop::Os(format!(
                "at most {MAX_NOTCHES} notches per call in each direction"
            )));
        }
        // Which window Windows gives the wheel to is a setting of the person, read before every
        // notch and never assumed or kept: a setting changed between two notches is followed. With
        // no aim it is not read and nothing is compared.
        let may_turn = |at: (i32, i32), sent: i32| -> Result<(), Stop> {
            if aim.is_none() {
                return Ok(());
            }
            wheel_goes_to(
                input::wheel_routing(),
                || under_point(aim, at, || wheel_sent(sent)),
                || in_front_for(aim, &WHEEL, &wheel_sent(sent)),
            )
        };
        if aim.is_some() {
            // Before the pointer leaves: a refusal here moves nothing.
            on_screen(x, y)?;
            may_turn((x, y), 0)?;
        }
        let at = self.do_move(guard, x, y)?;
        let mut rng = Rng::from_entropy();
        guard.wait(rng.range(60.0, 160.0) as u64, Some(at), false)?;
        let mut sent = 0;
        for (count, horizontal) in [(dy, false), (dx, true)] {
            let mut burst = 0;
            let mut burst_len = 3 + (rng.unit() * 4.0) as i32;
            for _ in 0..count.abs() {
                if input::cursor_pos().map_err(Stop::os)? != at {
                    return Err(Stop::Human {
                        at: Some(at),
                        sent_button: sent > 0,
                    });
                }
                guard.check(Some(at), sent > 0)?;
                // Read again just before each notch: a window that came over the point, or took
                // the front, between two notches receives none (BUG-294).
                may_turn(at, sent)?;
                input::wheel(120 * count.signum(), horizontal).map_err(Stop::os)?;
                sent += 1;
                burst += 1;
                let wait = if burst >= burst_len {
                    burst = 0;
                    burst_len = 3 + (rng.unit() * 4.0) as i32;
                    rng.range(160.0, 420.0)
                } else {
                    rng.range(28.0, 70.0) * (1.0 - 0.08 * f64::from(burst.min(5)))
                };
                guard.wait(wait as u64, Some(at), true)?;
            }
        }
        Ok((at, None))
    }

    /// Presses at `from`, moves with the same human motion as a pointer move, releases at
    /// `to`. The button is always released, whatever stops the drag, because Motus pressed it.
    /// With `aim`, nothing is pressed while another window is under the start or the end, and
    /// the end is read again before the release (M-106).
    fn do_drag(
        &self,
        guard: &Guard<'_>,
        from: (i32, i32),
        to: (i32, i32),
        button: Button,
        aim: Option<i64>,
    ) -> Result<((i32, i32), Option<String>), Stop> {
        let screen = win32::virtual_screen();
        if !screen.contains(to.0, to.1) {
            return Err(Stop::Os(out_of_screen(to.0, to.1, &screen)));
        }
        let start = self.do_move(guard, from.0, from.1)?;
        let mut rng = Rng::from_entropy();
        guard.wait(rng.range(60.0, 140.0) as u64, Some(start), false)?;
        if input::cursor_pos().map_err(Stop::os)? != start {
            return Err(Stop::Human {
                at: Some(start),
                sent_button: false,
            });
        }
        guard.check(Some(start), false)?;
        // What is under the start and under the end, read just before the press: a drag meant
        // for one window neither picks up from nor drops on another (M-106).
        for point in [start, to] {
            under_point(aim, point, || "nothing was pressed".to_owned())?;
        }
        input::button(button, Press::Down).map_err(Stop::os)?;
        let carried = (|| {
            guard.wait(rng.range(90.0, 180.0) as u64, Some(start), true)?;
            let end = self.do_move(guard, to.0, to.1)?;
            guard.wait(rng.range(70.0, 150.0) as u64, Some(end), true)?;
            // The end again, before the release. The button Motus pressed is let go either way;
            // the refusal says where.
            under_point(aim, end, || {
                format!(
                    "the button was pressed at ({}, {}) and let go at ({}, {})",
                    start.0, start.1, end.0, end.1
                )
            })?;
            Ok(end)
        })();
        let up = input::button(button, Press::Up);
        let end = carried.map_err(|stop| match stop {
            Stop::Human { at, .. } => Stop::Human {
                at,
                sent_button: true,
            },
            other => other,
        })?;
        up.map_err(Stop::os)?;
        Ok((end, None))
    }

    /// Holds the modifiers down one after another, taps the key, and lets go in reverse
    /// order. Every key pressed is released, whatever stops it.
    fn do_keys(
        &self,
        guard: &Guard<'_>,
        combo: &keys::Combo,
        window: Option<i64>,
    ) -> Result<((i32, i32), Option<String>), Stop> {
        let mut rng = Rng::from_entropy();
        let at = input::cursor_pos().map_err(Stop::os)?;
        guard.check(Some(at), false)?;
        // The window the keys are for, compared at the first key with typing's rule: a dialog of
        // the same program passes, another program's window refuses, nothing sent (BUG-045).
        expected_in_front(window)?;
        let mut held: Vec<u16> = Vec::new();
        let pressed = (|| {
            for &m in &combo.modifiers {
                guard.check(Some(at), !held.is_empty())?;
                input::key(m, Press::Down).map_err(Stop::os)?;
                held.push(m);
                guard.wait(rng.range(35.0, 90.0) as u64, Some(at), true)?;
            }
            guard.check(Some(at), !held.is_empty())?;
            input::key(combo.key, Press::Down).map_err(Stop::os)?;
            held.push(combo.key);
            guard.wait(rng.range(50.0, 110.0) as u64, Some(at), true)
        })();
        let mut released = Ok(());
        for &vk in held.iter().rev() {
            let up = input::key(vk, Press::Up);
            if released.is_ok() {
                released = up;
            }
            std::thread::sleep(Duration::from_millis(rng.range(15.0, 45.0) as u64));
        }
        pressed.map_err(|stop| match stop {
            Stop::Human { at, .. } if !held.is_empty() => Stop::Human {
                at,
                sent_button: true,
            },
            other => other,
        })?;
        released.map_err(Stop::os)?;
        Ok((at, Some(format!("pressed {}", combo.label))))
    }

    /// Puts `text` on the clipboard and presses Ctrl+V. The clipboard is written only once the
    /// action has started (the person's input and the emergency stop are checked first); when
    /// the keys then do not go out, the clipboard holds the text all the same, and the report
    /// says what happened to the keys.
    fn do_paste(
        &self,
        guard: &Guard<'_>,
        text: &str,
        window: Option<i64>,
    ) -> Result<((i32, i32), Option<String>), Stop> {
        let at = input::cursor_pos().map_err(Stop::os)?;
        guard.check(Some(at), false)?;
        // Before the clipboard is written: a paste refused for its window leaves it as it was (BUG-284).
        expected_in_front(window)?;
        win32::clipboard::write_text(text).map_err(Stop::os)?;
        let combo = keys::parse("ctrl+v").map_err(Stop::Os)?;
        let (at, _) = self.do_keys(guard, &combo, window)?;
        Ok((
            at,
            Some(format!("pasted {} characters", text.chars().count())),
        ))
    }

    /// Holds the sequence's modifiers down, taps each key with the pacing of a single
    /// combination (plus a pause between taps, which the window switcher needs to follow), and
    /// lets go of everything still down, last pressed first. Every key pressed is released,
    /// whatever stops it: the person's input, the emergency stop, a cancelled task or an OS error.
    fn do_hold_keys(
        &self,
        guard: &Guard<'_>,
        operation_id: &str,
        sequence: &keys::Sequence,
    ) -> Report {
        let kind = "keyboard_hold_keys";
        let total = sequence.taps.len();
        let mut rng = Rng::from_entropy();
        let at = match input::cursor_pos() {
            Ok(at) => at,
            Err(e) => return blank(operation_id, kind, Status::Failed, Some(e.to_string())),
        };
        let events = keys::hold_events(sequence);
        let driven = keys::drive(&events, |event| match *event {
            keys::Ev::Down(vk) => {
                guard.check(Some(at), true)?;
                input::key(vk, Press::Down).map_err(Stop::os)
            }
            keys::Ev::Up(vk) => input::key(vk, Press::Up).map_err(Stop::os),
            keys::Ev::Pause(pause) => {
                let (low, high) = match pause {
                    keys::Pause::AfterHold => (35.0, 90.0),
                    keys::Pause::BetweenTaps => (90.0, 180.0),
                    keys::Pause::AfterShift => (20.0, 50.0),
                    keys::Pause::KeyDown => (50.0, 110.0),
                };
                guard.wait(rng.range(low, high) as u64, Some(at), true)
            }
            keys::Ev::TapDone => Ok(()),
        });
        let anything_sent = driven.held.any() || driven.taps > 0;
        let mut released = Ok(());
        for vk in driven.held.release_order() {
            let up = input::key(vk, Press::Up);
            if released.is_ok() {
                released = up;
            }
            std::thread::sleep(Duration::from_millis(rng.range(15.0, 45.0) as u64));
        }
        let report = |status, interrupted, code, detail| Report {
            final_position: Some([at.0, at.1]),
            taps_sent: Some(driven.taps),
            taps_total: Some(total),
            interrupted,
            code,
            ..blank(operation_id, kind, status, detail)
        };
        match (driven.stopped.as_ref(), released) {
            (None, Ok(())) => report(
                Status::Completed,
                false,
                crate::code::OK,
                Some(format!(
                    "held {}; {} of {total} taps",
                    sequence.label, driven.taps
                )),
            ),
            (Some(Stop::Human { .. }), _) => report(
                if anything_sent {
                    Status::Partial
                } else {
                    Status::Interrupted
                },
                true,
                guard.code(),
                Some(guard.why().into()),
            ),
            (Some(Stop::Os(e) | Stop::Refused { detail: e, .. }), _) => report(
                if anything_sent {
                    Status::Partial
                } else {
                    Status::Failed
                },
                false,
                crate::code::FAILED,
                Some(e.clone()),
            ),
            (None, Err(e)) => report(
                Status::Failed,
                false,
                crate::code::FAILED,
                Some(e.to_string()),
            ),
        }
    }

    /// Runs one window act by id (`act`, one of the functions of [`window_act`]) and reports
    /// what it read back. The act is one OS call sequence with no step to stop in, so the
    /// person's input and the emergency stop are checked before it.
    fn do_window(
        &self,
        guard: &Guard<'_>,
        operation_id: &str,
        kind: &'static str,
        act: impl FnOnce() -> window_act::ActOutcome,
    ) -> Report {
        if guard.check(None, false).is_err() {
            return Report {
                interrupted: true,
                code: guard.code(),
                ..blank(
                    operation_id,
                    kind,
                    Status::Interrupted,
                    Some(guard.why().into()),
                )
            };
        }
        let done = act();
        Report {
            code: done.code,
            window: done.window,
            ..blank(operation_id, kind, done.status, done.detail)
        }
    }

    /// Carries out one act on a control of a window (`windows_control_act`), without the pointer.
    /// Like a window act it is one call with no step to stop in, so the person's input and the
    /// emergency stop are checked before it. What the control does with the act is not read
    /// back here: `verification` stays `required`.
    fn do_control(
        &self,
        guard: &Guard<'_>,
        operation_id: &str,
        kind: &'static str,
        target: (i64, &str),
        act: (win32::grip::Act, Option<&str>),
    ) -> Report {
        if guard.check(None, false).is_err() {
            return Report {
                interrupted: true,
                code: guard.code(),
                ..blank(
                    operation_id,
                    kind,
                    Status::Interrupted,
                    Some(guard.why().into()),
                )
            };
        }
        let (window, selector) = target;
        let (act, value) = act;
        let window = win32::window::WindowId(window);
        let acted = win32::grip::control_act_with(window, selector, act, value);
        // The keys band shows what Motus did on the control, as it shows Motus's keys.
        if let Ok(done) = &acted
            && let Some(line) = band_line(act, value, done.password)
        {
            win32::keycast::announce(line);
        }
        match acted {
            // A press after which nothing Motus compares changed is not `ok` (BUG-029).
            Ok(done) if !done.change_seen => Report {
                code: "no_change_seen",
                ..blank(
                    operation_id,
                    kind,
                    Status::Failed,
                    Some(format!(
                        "{} sent to {selector}{} and the window is as it was: still open, same title, same controls, no new window",
                        act.name(),
                        if done.second_way {
                            " two ways (a click, then button messages)"
                        } else {
                            ""
                        }
                    )),
                )
            },
            Ok(done) => Report {
                code: crate::code::OK,
                ..blank(
                    operation_id,
                    kind,
                    Status::Completed,
                    Some(format!(
                        "{} done on {selector} without the pointer{} and read back; the window is {}",
                        act.name(),
                        if done.second_way {
                            ", the second way (button messages)"
                        } else {
                            ""
                        },
                        if done.window_open {
                            "still open"
                        } else {
                            "gone"
                        }
                    )),
                )
            },
            Err(error) => Report {
                code: error.code(),
                ..blank(
                    operation_id,
                    kind,
                    if error.before_the_act() {
                        Status::Refused
                    } else {
                        Status::Failed
                    },
                    Some(error.to_string()),
                )
            },
        }
    }

    fn do_type(&self, guard: &Guard<'_>, operation_id: &str, text: &str) -> Report {
        let total = text.chars().count();
        // What has focus, and its text, before the first key: the base the read-back is
        // compared against.
        let field = uia::focused().ok();
        let mut rng = Rng::from_entropy();
        let layout = Layout::new(LayoutId::from_lang_id(input::foreground_lang_id()));
        // Typos only where a corrected slip has no side effect: a multi-line document that
        // is not a password box, receiving prose.
        let typos_allowed = field
            .as_ref()
            .is_some_and(|f| f.kind == uia::FieldKind::Document && !f.is_password)
            && typing::is_prose(text);
        let seed = rng.seed();
        let plan = typing::plan(text, &layout, Profile::Multi, typos_allowed, &mut rng);
        let mut done = 0usize;
        let mut outcome: Result<(), Stop> = Ok(());
        // The window the text is for: the one in front at the first key. Each key goes only
        // while it is still in front (BUG-045).
        let mut target = win32::window::foreground().map(|f| (f.id.0, f.pid));
        let mut moved_to: Option<Option<win32::window::Foreground>> = None;
        for (i, op) in plan.ops.iter().enumerate() {
            if i > 0
                && let Err(stop) = guard.wait(op.wait_ms, None, true)
            {
                outcome = Err(stop);
                break;
            }
            if let Err(stop) = guard.check(None, i > 0) {
                outcome = Err(stop);
                break;
            }
            let now = win32::window::foreground();
            let seen = now.as_ref().map(|f| (f.id.0, f.pid));
            // No window was in front at the start (a moment of transition): the first one seen at a
            // key becomes the target, so a later move is still seen.
            if target.is_none() {
                target = seen;
            }
            if front_moved(target, seen) {
                moved_to = Some(now);
                break;
            }
            let sent = match op.press {
                typing::Press::Char(c) => input::type_char(c),
                typing::Press::Backspace => input::backspace(),
            };
            if let Err(e) = sent {
                outcome = Err(Stop::os(e));
                break;
            }
            done = i + 1;
        }
        // What the field received: the longest correct prefix, and any wrong characters a
        // stop left behind in the middle of a correction.
        let buffer: Vec<char> = typing::replay(&plan.ops[..done]).chars().collect();
        let typed = buffer
            .iter()
            .zip(text.chars())
            .take_while(|(a, b)| **a == *b)
            .count();
        let stray = buffer.len() - typed;
        let stopped_by_guard = matches!(outcome, Err(Stop::Human { .. }));
        let os_failed = matches!(outcome, Err(Stop::Os(_)));
        let (status, interrupted, detail) = match outcome {
            Ok(()) if moved_to.is_some() => (
                if typed == 0 {
                    Status::Interrupted
                } else {
                    Status::Partial
                },
                true,
                moved_to
                    .as_ref()
                    .map(|to| focus_moved_detail(target, to.as_ref(), typed, total)),
            ),
            Ok(()) => (Status::Completed, false, None),
            Err(Stop::Human { .. }) if typed == 0 => {
                (Status::Interrupted, true, Some(guard.why().to_owned()))
            }
            Err(Stop::Human { .. }) => (Status::Partial, true, Some(guard.why().to_owned())),
            Err(Stop::Os(e) | Stop::Refused { detail: e, .. }) if typed == 0 => {
                (Status::Failed, false, Some(e))
            }
            Err(Stop::Os(e) | Stop::Refused { detail: e, .. }) => (Status::Partial, false, Some(e)),
        };
        let detail = if stray > 0 {
            Some(format!(
                "{}; stopped inside a typo correction: {stray} wrong character(s) after the {typed} correct ones are still in the field",
                detail.unwrap_or_default()
            ))
        } else {
            detail
        };
        let (verification, console, verification_difference) = if status == Status::Completed {
            read_back(field.as_ref(), text)
        } else {
            ("required", None, None)
        };
        Report {
            chars_typed: Some(typed),
            chars_total: Some(total),
            interrupted,
            verification,
            verification_difference,
            field: field.as_ref().map(FieldReport::of),
            layout: Some(layout.id),
            typos_corrected: Some(plan.typos),
            typing_seed: typos_allowed.then_some(seed),
            console,
            code: if stopped_by_guard {
                guard.code()
            } else if moved_to.is_some() {
                crate::code::FOCUS_MOVED
            } else if os_failed {
                // Windows refused a key part way: `partial`, but not the person's doing.
                crate::code::FAILED
            } else {
                crate::code::for_status(status)
            },
            ..blank(operation_id, "keyboard_type_text", status, detail)
        }
    }
}

/// Whether the window in front is no longer the application the text is for: another process, or
/// no window at all (a key sent then goes to no known window). A window of the same process (an
/// autocomplete list, an IME candidate window, a dialog of the application) is not a move. When
/// Windows did not give a process (0), the window itself is compared. A key is never sent with
/// no window in front. Not seen: a move between two windows of one process.
fn front_moved(target: Option<(i64, u32)>, now: Option<(i64, u32)>) -> bool {
    match (target, now) {
        // No window in front now: a key would go to no known window.
        (_, None) => true,
        (None, Some(_)) => false,
        (Some((_, pid)), Some((_, now_pid))) if pid != 0 && now_pid != 0 => pid != now_pid,
        (Some((id, _)), Some((now_id, _))) => id != now_id,
    }
}

/// The window keys or a text are for, compared before anything is sent: a dialog of the same
/// program passes, another program's window in front (or none) refuses, with both ids, and a
/// window that has closed refuses as closed (BUG-045 for keys, BUG-284 for a text). `None`: no
/// comparison.
fn expected_in_front(window: Option<i64>) -> Result<(), Stop> {
    in_front_for(window, &KEYS, "nothing was sent")
}

/// How a refusal names the input that was held back: keys, or the wheel (M-106).
struct Held {
    /// "the keys were", before "for window N".
    were: &'static str,
    /// The act to do again, at the start of a sentence and inside one.
    again_first: &'static str,
    again: &'static str,
}

const KEYS: Held = Held {
    were: "the keys were",
    again_first: "Press",
    again: "press",
};

const WHEEL: Held = Held {
    were: "the wheel was",
    again_first: "Scroll",
    again: "scroll",
};

/// The front-window test of [`expected_in_front`] for the input `held` names; `sent` says what
/// already went ("nothing was sent").
fn in_front_for(window: Option<i64>, held: &Held, sent: &str) -> Result<(), Stop> {
    let Some(expected) = window else {
        return Ok(());
    };
    let pid =
        win32::window::window_info_untitled(win32::window::WindowId(expected)).map_or(0, |w| w.pid);
    let now = win32::window::foreground();
    if front_moved(Some((expected, pid)), now.as_ref().map(|f| (f.id.0, f.pid))) {
        let closed = !win32::window::exists(win32::window::WindowId(expected));
        return Err(Stop::Refused {
            code: if closed {
                crate::code::WINDOW_CLOSED
            } else {
                crate::code::WINDOW_NOT_FOREGROUND
            },
            detail: front_detail(held, sent, expected, closed, now.as_ref()),
        });
    }
    Ok(())
}

/// Why a key press was refused: the window it was for and the one in front, by id, and the
/// process name of the one in front; never a title.
#[cfg(test)]
fn not_in_front_detail(
    expected: i64,
    closed: bool,
    now: Option<&win32::window::Foreground>,
) -> String {
    front_detail(&KEYS, "nothing was sent", expected, closed, now)
}

/// [`not_in_front_detail`] for the input `held` names, with what already went in `sent`.
fn front_detail(
    held: &Held,
    sent: &str,
    expected: i64,
    closed: bool,
    now: Option<&win32::window::Foreground>,
) -> String {
    let Held {
        were,
        again_first,
        again,
    } = held;
    // BUG-149: a window that has closed reads pid 0, so the rule compared ids and the detail said
    // "another program" for a dialog of the same program that Enter had just closed.
    if closed {
        return match now {
            Some(f) => format!(
                "{were} for window {expected}, which has closed; window {} ({}) is in front: \
                 {sent}. {again_first} again aimed at the window you mean (windows_activate it first)",
                f.id.0,
                f.process.as_deref().unwrap_or("unknown program")
            ),
            None => format!(
                "{were} for window {expected}, which has closed, and no window is in front: {sent}"
            ),
        };
    }
    match now {
        Some(f) => format!(
            "{were} for window {expected}, and window {} ({}) of another program is in front: \
             {sent}. Bring window {expected} to the front (windows_activate), then {again} again",
            f.id.0,
            f.process.as_deref().unwrap_or("unknown program")
        ),
        None => format!("{were} for window {expected}, and no window is in front: {sent}"),
    }
}

/// What the report says when typing stopped because another window took the front: counts and
/// window ids, and the process name of the window that took it; never the text.
fn focus_moved_detail(
    target: Option<(i64, u32)>,
    to: Option<&win32::window::Foreground>,
    typed: usize,
    total: usize,
) -> String {
    let from = target.map_or_else(|| "none".to_owned(), |(id, _)| id.to_string());
    let to = to.map_or_else(
        || "no window".to_owned(),
        |f| {
            format!(
                "window {} ({})",
                f.id.0,
                f.process.as_deref().unwrap_or("process unknown")
            )
        },
    );
    format!(
        "the window in front changed from window {from} to {to} after {typed} of {total} characters; \
         typing stopped there and the rest was not sent"
    )
}

/// Reads the focused field back and compares it with what it held plus what was typed. A
/// control may update its text model a moment after the last key, so a mismatch is re-read a
/// few times before it is reported; a console is waited for while it draws ([`verify::await_console`]).
fn read_back(
    before: Option<&uia::Focused>,
    typed: &str,
) -> (&'static str, Option<verify::ConsoleCounts>, Option<String>) {
    const NOT_AVAILABLE: (&str, Option<verify::ConsoleCounts>, Option<String>) =
        ("not_available", None, None);
    let Some(before) = before else {
        return NOT_AVAILABLE;
    };
    if before.text.is_none() && before.value.is_none() {
        return NOT_AVAILABLE;
    }
    // A console's reading is its whole buffer, and its shell draws the line itself (BUG-229).
    if verify::CONSOLE_CLASSES.contains(&before.class.as_str()) {
        let started = Instant::now();
        let mut first = true;
        let waited = verify::await_console(typed, || {
            if !std::mem::take(&mut first) {
                std::thread::sleep(Duration::from_millis(100));
            }
            let now = uia::focused().map_err(|_| "not_available")?;
            if now.pid != before.pid || now.class != before.class {
                return Err("focus_moved");
            }
            let at = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
            // The text range, or the value where the console gives only that (Codex).
            before
                .text
                .as_deref()
                .zip(now.text)
                .or_else(|| before.value.as_deref().zip(now.value))
                .map(|(was, is)| (was, is, at))
                .ok_or("not_available")
        });
        return match waited {
            Ok((verdict, counts)) => (verdict.label(), counts, None),
            Err(why) => (why, None, None),
        };
    }
    let mut verdict = verify::Verdict::Mismatch;
    let mut difference = None;
    for attempt in 0..5 {
        if attempt > 0 {
            std::thread::sleep(Duration::from_millis(60));
        }
        let Ok(now) = uia::focused() else {
            return NOT_AVAILABLE;
        };
        if now.pid != before.pid || now.class != before.class {
            return ("focus_moved", None, None);
        }
        // Both readings: the text range, and the value a map counts (BUG-140).
        let by_text = before.text.as_deref().zip(now.text.as_deref());
        let by_value = before.value.as_deref().zip(now.value.as_deref());
        let Some(v) = verify::check_readings(by_text, by_value, typed) else {
            return NOT_AVAILABLE;
        };
        verdict = v;
        if verdict != verify::Verdict::Mismatch {
            difference = None;
            break;
        }
        difference = verify::difference_of(by_text, by_value, typed);
    }
    (verdict.label(), None, difference)
}

/// What Motus knows about the field text went to; never its content.
#[derive(Debug, Clone, Serialize)]
pub struct FieldReport {
    pub kind: &'static str,
    pub is_password: bool,
    pub class: String,
    pub readable: bool,
    /// Where the focused control is on the screen (left, top, right, bottom); a place, not
    /// content (BUG-137).
    pub rect: Option<[i32; 4]>,
}

impl FieldReport {
    fn of(f: &uia::Focused) -> Self {
        Self {
            kind: match f.kind {
                uia::FieldKind::Document => "document",
                uia::FieldKind::Edit => "edit",
                uia::FieldKind::ComboBox => "combo_box",
                uia::FieldKind::Other => "other",
            },
            is_password: f.is_password,
            class: f.class.clone(),
            readable: f.text.is_some(),
            rect: f.rect,
        }
    }
}

/// Why an action stopped early.
enum Stop {
    Human {
        at: Option<(i32, i32)>,
        sent_button: bool,
    },
    Os(String),
    /// Not started: the state did not allow it; nothing was sent.
    Refused {
        code: &'static str,
        detail: String,
    },
}

impl Stop {
    fn os(e: win32::Error) -> Self {
        Self::Os(e.to_string())
    }
}

/// A window under a point, as a refusal names it (BUG-164): its id, class, program and how long its
/// title is; never the title, which is screen content.
fn covering_brief(id: win32::window::WindowId) -> Option<String> {
    win32::window::window_info_untitled(id).map(|info| brief_of(&info))
}

/// As [`covering_brief`], of a window already read.
fn brief_of(info: &win32::window::WindowInfo) -> String {
    // A window where Windows asks a secret is never described, not even by id (Codex on #278).
    let secret = info.process.as_deref().is_some_and(|program| {
        win32::window::SECRET_HOSTS
            .iter()
            .any(|host| host.eq_ignore_ascii_case(program))
    }) || info.class == "Credential Dialog Xaml Host";
    if secret {
        return "a Windows security window".to_owned();
    }
    let named = format!(
        "window {} (class {}, {}, a title of {} characters)",
        info.id.0,
        info.class,
        info.process
            .as_deref()
            .unwrap_or("a program Motus cannot open"),
        info.title.chars().count()
    );
    // A popup menu: what its thread says of it, so a refusal shows why it was not taken for the
    // target's own (BUG-178). Ids only.
    if info.class == "#32768" {
        return format!("{named}{}", menu_said(win32::window::menu_reading(info.id)));
    }
    named
}

/// A menu's reading as a refusal says it (BUG-178).
fn menu_said(reading: Option<win32::window::MenuReading>) -> String {
    match reading {
        None => ", its thread could not be read".to_owned(),
        Some(m) => format!(
            ", its thread {} a menu, the menu owned by window {} (top level {}, root owner {})",
            if m.in_menu { "in" } else { "not in" },
            m.owner,
            m.root,
            m.root_owner
        ),
    }
}

/// The window an input act went to: the one in `front` before it, or the one under the click when
/// the click brought it to the front (BUG-266: the next keys were aimed at the window that was in
/// front before). A menu or a drop-down is under the click and never in front, so the window it
/// belongs to stays.
fn went_to<T: PartialEq>(front: Option<T>, clicked: Option<T>, now: Option<T>) -> Option<T> {
    if clicked.is_some() && clicked == now {
        clicked
    } else {
        front
    }
}

/// Whether a press of a click meant for window `aim` may go, with `belongs` saying whether what
/// is under the point belongs to a window: with no aim, always; with one, only when it does
/// (BUG-114). `pressed` is how many presses of this click already went.
fn aimed(
    aim: Option<i64>,
    belongs: impl FnOnce(i64) -> bool,
    under: impl FnOnce() -> Option<String>,
    pressed: u8,
) -> Result<(), Stop> {
    covered(aim, belongs, under, |window| {
        if pressed == 0 {
            "nothing was clicked".to_owned()
        } else {
            format!("{pressed} press went to window {window}, the next was not sent")
        }
    })
}

/// The test of [`aimed`] for any pointer act (a click, a wheel notch, a drag, a pointer move):
/// with an aim, refused as `window_covered` when what is under the point does not belong to that
/// window. `sent` says, given the window, what of the act already went ("nothing was clicked").
fn covered(
    aim: Option<i64>,
    belongs: impl FnOnce(i64) -> bool,
    under: impl FnOnce() -> Option<String>,
    sent: impl FnOnce(i64) -> String,
) -> Result<(), Stop> {
    match aim {
        Some(window) if !belongs(window) => Err(Stop::Refused {
            code: crate::code::WINDOW_COVERED,
            detail: format!(
                "{} is under the point meant for window {window}: {}; bring window \
                 {window} in front, or close what covers it, and read it again",
                // What covers it, so the model can act on it (BUG-164); never its title.
                under().unwrap_or_else(|| "another window".to_owned()),
                sent(window)
            ),
        }),
        _ => Ok(()),
    }
}

/// [`covered`] read from the desktop at `at`, now.
fn under_point(
    aim: Option<i64>,
    at: (i32, i32),
    sent: impl FnOnce() -> String,
) -> Result<(), Stop> {
    covered(
        aim,
        |w| win32::window::point_belongs_to(at.0, at.1, win32::window::WindowId(w)),
        || win32::window::root_at(at.0, at.1).and_then(covering_brief),
        |_| sent(),
    )
}

/// The point is on the virtual desktop, or the failure a pointer move gives for one that is not.
fn on_screen(x: i32, y: i32) -> Result<(), Stop> {
    let screen = win32::virtual_screen();
    if screen.contains(x, y) {
        Ok(())
    } else {
        Err(Stop::Os(out_of_screen(x, y, &screen)))
    }
}

/// What a refused wheel turn says already went: `sent` notches of this call.
fn wheel_sent(sent: i32) -> String {
    match sent {
        0 => "nothing was sent".to_owned(),
        1 => "1 notch was sent, the next was not".to_owned(),
        n => format!("{n} notches were sent, the next was not"),
    }
}

/// Whether a wheel notch meant for a window may go, by the person's wheel routing (M-106): with
/// the wheel given to the window under the pointer, the test under the point; given to the window
/// with the focus, the test of the front window; with the hybrid or a value not known here, both.
fn wheel_goes_to(
    routing: input::WheelRouting,
    under: impl FnOnce() -> Result<(), Stop>,
    front: impl FnOnce() -> Result<(), Stop>,
) -> Result<(), Stop> {
    use win32::input::WheelRouting;
    match routing {
        WheelRouting::MousePosition => under(),
        WheelRouting::Focus => front(),
        WheelRouting::Hybrid | WheelRouting::Unknown(_) => {
            under()?;
            front()
        }
    }
}

#[cfg(test)]
mod aim_tests {
    use super::*;

    /// BUG-266: operation 20db9f78 clicked Notepad (9) behind the terminal (6), and the next keys
    /// were aimed at the terminal.
    #[test]
    fn a_click_that_brings_a_window_to_the_front_went_to_that_window() {
        assert_eq!(went_to(Some(6), Some(9), Some(9)), Some(9));
        assert_eq!(went_to(None, Some(9), Some(9)), Some(9));
        assert_eq!(went_to(Some(6), Some(3), Some(6)), Some(6));
        assert_eq!(went_to(Some(6), Some(6), Some(9)), Some(6));
        assert_eq!(went_to(Some(6), None, Some(6)), Some(6));
        assert_eq!(went_to::<i64>(None, None, None), None);
    }

    /// M-103: a hold is 0 (a person's press) to `HOLD_MOST_MS`, and never with a double click.
    #[test]
    fn a_hold_is_bounded_and_only_for_one_click() {
        assert!(matches!(held_for(0, 1), Ok(0)));
        assert!(matches!(held_for(0, 2), Ok(0)));
        assert!(matches!(held_for(1, 1), Ok(1)));
        assert!(matches!(held_for(HOLD_MOST_MS, 1), Ok(HOLD_MOST_MS)));
        assert!(matches!(held_for(HOLD_MOST_MS + 1, 1), Err(Stop::Os(_))));
        assert!(matches!(held_for(u32::MAX, 1), Err(Stop::Os(_))));
        assert!(matches!(held_for(1, 2), Err(Stop::Os(_))));
    }

    #[test]
    fn only_click_has_a_clicked_point() {
        let click = Action::Click {
            x: 4,
            y: 5,
            button: win32::input::Button::Left,
            clicks: 1,
            aim: None,
            hold_ms: 0,
        };
        assert_eq!(click.clicked_at(), Some((4, 5)));
        let moved = Action::Move {
            x: 4,
            y: 5,
            aim: None,
        };
        assert_eq!(moved.clicked_at(), None);
    }

    /// BUG-164: a covering window is named by id, class, program and title length, never by its
    /// BUG-178: a covering menu says whether its thread was in a menu and which window owns it, by
    /// ids; a thread that cannot be read says so.
    #[test]
    fn a_covering_menu_names_its_thread_state_and_owner_by_id() {
        let read = win32::window::MenuReading {
            in_menu: false,
            owner: 11,
            root: 22,
            root_owner: 33,
        };
        assert_eq!(
            menu_said(Some(read)),
            ", its thread not in a menu, the menu owned by window 11 (top level 22, root owner 33)"
        );
        let in_menu = win32::window::MenuReading {
            in_menu: true,
            ..read
        };
        assert!(menu_said(Some(in_menu)).starts_with(", its thread in a menu,"));
        assert_eq!(menu_said(None), ", its thread could not be read");
    }

    /// title; a window that asks a secret is not described at all (Codex on #278).
    #[test]
    fn a_covering_window_is_named_without_its_title() {
        let mut info = win32::window::WindowInfo {
            id: win32::window::WindowId(9),
            title: "Nuevo usuario".into(),
            class: "#32770".into(),
            pid: 1,
            process: Some("mmc.exe".into()),
            bounds: win32::Rect {
                x: 0,
                y: 0,
                width: 10,
                height: 10,
            },
            minimized: false,
            maximized: false,
            topmost: false,
            foreground: true,
        };
        let told = brief_of(&info);
        assert_eq!(
            told,
            "window 9 (class #32770, mmc.exe, a title of 13 characters)"
        );
        assert!(!told.contains("Nuevo"));
        info.process = Some("credentialuibroker.exe".into());
        assert_eq!(brief_of(&info), "a Windows security window");
        info.process = None;
        info.class = "Credential Dialog Xaml Host".into();
        assert_eq!(brief_of(&info), "a Windows security window");
    }

    /// BUG-114: a click meant for a window presses only when that window is under its point.
    #[test]
    fn a_click_meant_for_a_window_presses_only_on_it() {
        let on = |w: i64| move |aim: i64| aim == w;
        assert!(aimed(None, |_| false, || None, 0).is_ok());
        assert!(aimed(Some(7), on(7), || None, 0).is_ok());
        // BUG-164: the refusal names what covers the point, as given.
        let cover =
            || Some("window 9 (class #32770, mmc.exe, a title of 12 characters)".to_owned());
        match aimed(Some(7), on(9), cover, 0) {
            Err(Stop::Refused { code, detail }) => {
                assert_eq!(code, "window_covered");
                assert!(detail.contains("nothing was clicked"), "{detail}");
                assert!(
                    detail.starts_with(
                        "window 9 (class #32770, mmc.exe, a title of 12 characters) is under"
                    ),
                    "{detail}"
                );
            }
            _ => panic!("a click over another window must be refused"),
        }
        // The second press of a double click, once another window came over the point (Codex).
        match aimed(Some(7), |_| false, || None, 1) {
            Err(Stop::Refused { detail, .. }) => {
                assert!(detail.contains("1 press went"), "{detail}");
                assert!(detail.starts_with("another window is under"), "{detail}");
                assert!(!detail.contains("nothing was clicked"), "{detail}");
            }
            _ => panic!("the second press must be refused"),
        }
    }

    /// M-106: a wheel notch, a drag and a pointer move meant for a window are refused like a
    /// click when another window is under the point, in their own words and never a click's.
    #[test]
    fn a_wheel_a_drag_and_a_move_meant_for_a_window_go_only_on_it() {
        let on = |w: i64| move |aim: i64| aim == w;
        let cover = || Some("window 9 (class Chrome_WidgetWin_1, chrome.exe)".to_owned());
        for said in [
            wheel_sent(0),
            "nothing was pressed".to_owned(),
            "the pointer was not moved".to_owned(),
        ] {
            // No aim: no comparison, whatever is under the point. The aim under it: sent.
            assert!(covered(None, |_| false, || None, |_| said.clone()).is_ok());
            assert!(covered(Some(7), on(7), || None, |_| said.clone()).is_ok());
            match covered(Some(7), on(9), cover, |_| said.clone()) {
                Err(Stop::Refused { code, detail }) => {
                    assert_eq!(code, "window_covered");
                    assert_eq!(
                        detail,
                        format!(
                            "window 9 (class Chrome_WidgetWin_1, chrome.exe) is under the point \
                             meant for window 7: {said}; bring window 7 in front, or close what \
                             covers it, and read it again"
                        )
                    );
                    assert!(!detail.contains("click"), "{detail}");
                }
                _ => panic!("another window under the point must refuse: {said}"),
            }
        }
        // A window that came over the point between two notches: what went is counted.
        assert_eq!(wheel_sent(0), "nothing was sent");
        assert_eq!(wheel_sent(1), "1 notch was sent, the next was not");
        assert_eq!(wheel_sent(4), "4 notches were sent, the next was not");
    }

    /// M-106: which test a wheel notch gets follows the person's wheel routing: under the pointer
    /// (2), the front window (0), and both for the hybrid (1) or a value not known.
    #[test]
    fn a_wheel_notch_is_tested_by_the_wheel_routing_of_the_person() {
        use std::cell::Cell;
        use win32::input::WheelRouting;
        let stop = |code: &'static str| Stop::Refused {
            code,
            detail: String::new(),
        };
        // What each routing answers for (under passes, front passes), and which tests it ran.
        let ask = |routing: WheelRouting, under_ok: bool, front_ok: bool| {
            let (ran_under, ran_front) = (Cell::new(false), Cell::new(false));
            let answer = wheel_goes_to(
                routing,
                || {
                    ran_under.set(true);
                    if under_ok {
                        Ok(())
                    } else {
                        Err(stop("window_covered"))
                    }
                },
                || {
                    ran_front.set(true);
                    if front_ok {
                        Ok(())
                    } else {
                        Err(stop("window_not_foreground"))
                    }
                },
            );
            let code = match answer {
                Ok(()) => "ok",
                Err(Stop::Refused { code, .. }) => code,
                Err(_) => "other",
            };
            (code, ran_under.get(), ran_front.get())
        };
        // Under the pointer: only that test, whatever is in front.
        let at = WheelRouting::MousePosition;
        assert_eq!(ask(at, true, true), ("ok", true, false));
        assert_eq!(ask(at, true, false), ("ok", true, false));
        assert_eq!(ask(at, false, true), ("window_covered", true, false));
        assert_eq!(ask(at, false, false), ("window_covered", true, false));
        // The focus: only the front window, whatever is under the pointer.
        let focus = WheelRouting::Focus;
        assert_eq!(ask(focus, true, true), ("ok", false, true));
        assert_eq!(ask(focus, false, true), ("ok", false, true));
        assert_eq!(
            ask(focus, true, false),
            ("window_not_foreground", false, true)
        );
        assert_eq!(
            ask(focus, false, false),
            ("window_not_foreground", false, true)
        );
        // The hybrid, a value not known, and a setting Windows did not give: both must pass.
        for both in [
            WheelRouting::Hybrid,
            WheelRouting::Unknown(3),
            WheelRouting::Unknown(u32::MAX),
        ] {
            assert_eq!(ask(both, true, true), ("ok", true, true));
            assert_eq!(
                ask(both, true, false),
                ("window_not_foreground", true, true)
            );
            assert_eq!(ask(both, false, true), ("window_covered", true, false));
            assert_eq!(ask(both, false, false), ("window_covered", true, false));
        }
    }

    /// M-106: a wheel refused by the front window says "the wheel", never "the keys", with ids
    /// and the process only.
    #[test]
    fn a_wheel_refused_by_the_front_window_is_told_as_a_wheel() {
        let to = win32::window::Foreground {
            id: win32::window::WindowId(9),
            pid: 4,
            process: Some("chrome.exe".into()),
            menu_owner: None,
        };
        let told = front_detail(&WHEEL, &wheel_sent(2), 7, false, Some(&to));
        assert_eq!(
            told,
            "the wheel was for window 7, and window 9 (chrome.exe) of another program is in \
             front: 2 notches were sent, the next was not. Bring window 7 to the front \
             (windows_activate), then scroll again"
        );
        assert!(!told.contains("keys"), "{told}");
        let closed = front_detail(&WHEEL, &wheel_sent(0), 7, true, Some(&to));
        assert!(closed.starts_with("the wheel was for window 7, which has closed"));
        assert!(closed.contains("Scroll again aimed"), "{closed}");
    }
}

/// Checks, between steps, that the action may go on.
struct Guard<'a> {
    desktop: &'a Desktop,
    epoch: u64,
    /// The number of the execution this guard watches.
    generation: u64,
}

/// The pictures taken around an act, not covered yet.
struct Shots {
    stem: String,
    before: Result<crate::evidence::Look, String>,
    after: Result<crate::evidence::Look, String>,
}

/// The `act` line of `timings.jsonl`, written when it is dropped: however `run_owned` ends.
struct ActLine {
    /// Shared with the thread that carries the act out, which ends three of the laps.
    laps: Arc<Mutex<Laps>>,
    operation_id: String,
    kind: &'static str,
    requested_at_ms: u64,
    /// The time of the opening gesture: a part of the `act` lap, not a lap of its own.
    gesture: Option<Duration>,
    /// The evidence jobs ahead when this act's was handed over.
    backlog: Option<usize>,
    armed: bool,
}

impl ActLine {
    fn new(laps: Laps, operation_id: &str, kind: &'static str, requested_at_ms: u128) -> Self {
        Self {
            laps: Arc::new(Mutex::new(laps)),
            operation_id: operation_id.to_owned(),
            kind,
            requested_at_ms: u64::try_from(requested_at_ms).unwrap_or(u64::MAX),
            gesture: None,
            backlog: None,
            armed: true,
        }
    }

    /// Ends the lap of the stage `name`.
    fn lap(&self, name: &'static str) {
        stopwatch(&self.laps).lap(name);
    }

    /// Ends the time that belongs to no stage.
    fn pass(&self) {
        stopwatch(&self.laps).pass();
    }

    /// No line is written.
    fn disarm(&mut self) {
        self.armed = false;
    }
}

impl Drop for ActLine {
    fn drop(&mut self) {
        if !self.armed {
            return;
        }
        let mut laps = stopwatch(&self.laps);
        laps.pass();
        crate::timings::send(act_line(
            &self.operation_id,
            self.kind,
            self.requested_at_ms,
            &laps,
            self.gesture,
            self.backlog,
        ));
    }
}

/// The stopwatch, held for one reading. A panic elsewhere does not lose the line.
fn stopwatch(laps: &Mutex<Laps>) -> std::sync::MutexGuard<'_, Laps> {
    laps.lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// The line of one act: numbers, fixed words and the operation id. `gesture` is a part of the
/// `act` lap, so the sum that makes `total` is of the laps and `other`, without it.
fn act_line<C: Clock>(
    operation_id: &str,
    kind: &'static str,
    at_ms: u64,
    laps: &Laps<C>,
    gesture: Option<Duration>,
    backlog: Option<usize>,
) -> Value {
    let act = crate::timings::Kind::Act;
    let mut line = Line::new(act, at_ms, Some(operation_id), Some(kind)).laps(laps);
    if let Some(gesture) = gesture {
        line = line.ms("gesture", gesture);
    }
    if let Some(backlog) = backlog {
        line = line.count("backlog", u64::try_from(backlog).unwrap_or(u64::MAX));
    }
    let line = line.finish();
    #[cfg(test)]
    BUILT.with_borrow_mut(|built| built.push(line.clone()));
    line
}

#[cfg(test)]
thread_local! {
    /// The `act` lines built on this thread, for the tests of the guard.
    static BUILT: std::cell::RefCell<Vec<Value>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Marks the desktop as executing for as long as it lives.
struct Running<'a> {
    desktop: &'a Desktop,
}

/// Keeps the border up between the acts of one operation (operator, 2026-12-04: the border
/// flashed off between the acts of one operation while the model chose the next one). While a
/// hold lives, an act that ends leaves the border up; when the last hold ends, the border goes
/// [`win32::border::Border::linger`] later. The emergency stop takes it down at once.
/// How long the operator's hands are off before an act of an objective they asked for goes out.
const ASKED_QUIET_MS: u64 = 3_000;

/// Held by an objective the operator asked for by their own words, from its start to its end.
#[cfg_attr(
    not(feature = "server"),
    allow(dead_code, reason = "used by the MCP server only")
)]
pub struct AskedHold {
    desktop: Arc<Desktop>,
}

impl Drop for AskedHold {
    fn drop(&mut self) {
        self.desktop.asked.fetch_sub(1, Ordering::AcqRel);
    }
}

#[cfg_attr(
    not(feature = "server"),
    allow(dead_code, reason = "used by the MCP server only")
)]
pub struct BorderHold {
    desktop: Arc<Desktop>,
}

/// What shows the notice of an act: given the sentence (BACKLOG M-44).
pub type ActNotice = Arc<dyn Fn(&str) + Send + Sync>;

impl Desktop {
    /// Sets what tells the person which act starts (see [`ActNotice`]).
    #[cfg_attr(
        not(feature = "server"),
        allow(dead_code, reason = "the tray icon is the MCP server's")
    )]
    pub fn set_act_notice(&self, notice: Option<ActNotice>) {
        if let Ok(mut slot) = self.act_notice.lock() {
            *slot = notice;
        }
    }

    /// Tells the person which act starts and in which mode, once for a run of acts. Nothing here can fail or hold up the
    /// act: a poisoned lock is no notice, and a panic in the notice is caught.
    fn tell_act(&self, kind: &str, mode: crate::origin::Mode) {
        let notice = self.act_notice.lock().ok().and_then(|slot| slot.clone());
        if let Some(notice) = notice {
            // One notice for a run of acts, not one each time the glow comes back up. Only acts that
            // could be told count: with no notice set, nothing is recorded.
            let due = self
                .notice_gate
                .lock()
                .is_ok_and(|mut gate| gate.act(mode, std::time::Instant::now()));
            if !due {
                return;
            }
            let sentence = crate::origin::act_sentence(kind, mode);
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| notice(&sentence)));
        }
    }
}

impl Desktop {
    /// Marks an objective the operator asked for by their own words: until the hold is dropped the
    /// rule of the person at the computer does not refuse it (BUG-369).
    #[cfg_attr(
        not(feature = "server"),
        allow(dead_code, reason = "used by the MCP server only")
    )]
    pub fn asked_hold(self: &Arc<Self>) -> AskedHold {
        self.asked.fetch_add(1, Ordering::AcqRel);
        AskedHold {
            desktop: Arc::clone(self),
        }
    }

    /// Holds the border up from the first act of an operation to its end (see [`BorderHold`]).
    /// An operation that never acts shows no border.
    #[cfg_attr(
        not(feature = "server"),
        allow(dead_code, reason = "used by the MCP server only")
    )]
    pub fn hold_border(self: &Arc<Self>) -> BorderHold {
        self.border_holds.fetch_add(1, Ordering::AcqRel);
        BorderHold {
            desktop: Arc::clone(self),
        }
    }

    /// Whether an act that just ended leaves the border up: an operation still holds it and the
    /// emergency stop is off.
    fn border_held(&self) -> bool {
        self.border_holds.load(Ordering::SeqCst) > 0 && !self.emergency.load(Ordering::Acquire)
    }
}

impl Drop for BorderHold {
    fn drop(&mut self) {
        let desktop = &self.desktop;
        let last = desktop.border_holds.fetch_sub(1, Ordering::SeqCst) == 1;
        #[cfg(feature = "server")]
        if last {
            crate::sight::Marks::found(desktop, Vec::new());
        }
        if last
            && !desktop.executing.load(Ordering::SeqCst)
            && let Some(border) = desktop.border()
        {
            border.hide_later();
        }
    }
}
impl Drop for Running<'_> {
    fn drop(&mut self) {
        if let Ok(mut callers) = self.desktop.callers.lock() {
            callers.clear();
        }
        // Marked ended before the hold is asked for, and a hold is given up before it asks whether
        // an act runs: whichever ends last sees the other ended and puts the border out.
        self.desktop.executing.store(false, Ordering::SeqCst);
        // It stays a moment: an act that follows at once finds it up. An operation that holds it
        // keeps it up until its end. The emergency stop puts it out at once.
        if let Some(border) = self.desktop.border() {
            if self.desktop.emergency.load(Ordering::Acquire) {
                border.hide();
            } else if !self.desktop.border_held() {
                border.hide_later();
            }
        }
    }
}

impl Guard<'_> {
    fn cancelled(&self) -> bool {
        self.desktop.cancel.load(Ordering::Acquire) == self.generation
    }

    fn stopped(&self) -> bool {
        self.desktop.activity.epoch() != self.epoch
            || self.desktop.emergency.load(Ordering::Acquire)
            || self.cancelled()
    }

    /// The code of a stop this guard reported.
    fn code(&self) -> &'static str {
        crate::code::for_stop(
            self.cancelled(),
            self.desktop.emergency.load(Ordering::Acquire),
        )
    }

    fn why(&self) -> &'static str {
        if self.cancelled() {
            "stopped for this caller by the person at this machine"
        } else if self.desktop.emergency.load(Ordering::Acquire) {
            "emergency stop"
        } else {
            "physical input from the person; agent actions resume after the quiet period"
        }
    }

    fn check(&self, at: Option<(i32, i32)>, sent_button: bool) -> Result<(), Stop> {
        if self.stopped() {
            Err(Stop::Human { at, sent_button })
        } else {
            Ok(())
        }
    }

    /// Waits `ms`, checking every 4 ms so an interruption lands within a frame.
    fn wait(&self, ms: u64, at: Option<(i32, i32)>, sent_button: bool) -> Result<(), Stop> {
        let end = Instant::now() + Duration::from_millis(ms);
        loop {
            self.check(at, sent_button)?;
            let now = Instant::now();
            if now >= end {
                return Ok(());
            }
            std::thread::sleep((end - now).min(Duration::from_millis(4)));
        }
    }
}

fn out_of_screen(x: i32, y: i32, s: &win32::Rect) -> String {
    format!(
        "({x}, {y}) is outside the virtual desktop x {}..{} y {}..{}",
        s.x,
        s.x + s.width - 1,
        s.y,
        s.y + s.height - 1
    )
}

fn missed(x: i32, y: i32, at: (i32, i32)) -> String {
    format!(
        "the pointer ended at ({}, {}) instead of ({x}, {y}); something else moved or confined it",
        at.0, at.1
    )
}

fn blank(
    operation_id: &str,
    action: &'static str,
    status: Status,
    detail: Option<String>,
) -> Report {
    Report {
        operation_id: operation_id.to_owned(),
        action,
        status,
        code: crate::code::for_status(status),
        interrupted: false,
        verification: "required",
        verification_difference: None,
        final_position: None,
        chars_typed: None,
        chars_total: None,
        field: None,
        layout: None,
        typos_corrected: None,
        typing_seed: None,
        console: None,
        taps_sent: None,
        taps_total: None,
        window: None,
        input_window: None,
        detail,
        idempotency_key: None,
        evidence: None,
        recording: None,
        recording_error: None,
        person_before: None,
        start_gesture: None,
        elapsed_ms: 0,
    }
}

pub fn describe(state: &State) -> String {
    match state {
        State::Available => "available".into(),
        State::Executing => "executing".into(),
        State::PausedByHuman { resumes_in_ms } => format!(
            "paused because the person is using the computer; resumes after {} s without physical input",
            resumes_in_ms.div_ceil(1000)
        ),
        State::SessionLocked { desktop } => {
            format!("the input desktop is '{desktop}' (locked or secure desktop)")
        }
        State::SecureDesktop { desktop } => format!(
            "a prompt on the secure desktop ('{desktop}', for example UAC consent) holds the input: only the person answers it"
        ),
        State::EmergencyStop => "emergency stop is on".into(),
    }
}

/// A pixel read that failed while a UAC prompt or a lock held the input: its code and sentence, so
/// the caller reads `secure_desktop` or `session_locked`, not Windows' "BitBlt failed: Access is
/// denied" (BUG-150). `None` in any other state: the failure is reported as it came.
#[cfg(any(feature = "capture", feature = "server"))]
pub fn read_held_by(state: &State) -> Option<(&'static str, String)> {
    match state {
        State::SecureDesktop { .. } | State::SessionLocked { .. } => Some((
            crate::code::for_state(state),
            format!("{}; no pixel could be read", describe(state)),
        )),
        _ => None,
    }
}

/// Why the engine is paused: `engine_start` when nothing physical was seen since Motus started
/// (the pause then runs from the last input Windows saw before the start), else `physical_input`.
pub fn pause_cause(last_event_ms: Option<u64>, started_ms: u64) -> &'static str {
    match last_event_ms {
        Some(at) if at >= started_ms => "physical_input",
        _ => "engine_start",
    }
}

/// A touch of the person, in times before `now_ms`. Never which keys, nor how many.
fn touch_json(touch: win32::activity::Touch, now_ms: u64) -> Value {
    serde_json::json!({
        "began_ms_ago": now_ms.saturating_sub(touch.began_ms),
        "last_ms_ago": now_ms.saturating_sub(touch.last_ms),
        "mouse": touch.mouse,
        "keyboard": touch.keyboard,
    })
}

/// The sentence for a state, given why a pause began.
pub fn describe_with(state: &State, cause: Option<&str>) -> String {
    match (state, cause) {
        (State::PausedByHuman { resumes_in_ms }, Some("engine_start")) => format!(
            "paused because the computer was in use shortly before Motus started (no physical input was seen since the start); resumes after {} s without physical input",
            resumes_in_ms.div_ceil(1000)
        ),
        (State::PausedByHuman { .. }, Some("full_screen")) => "paused because a program fills the screen (a game, a video, a presentation): the person counts as here while it does, with no keyboard or mouse input too".to_owned(),
        (State::PausedByHuman { .. }, Some("screen_kept_on")) => "paused because a program keeps the screen on, as a video that plays does: the person counts as here while it does, with no keyboard or mouse input too".to_owned(),
        _ => describe(state),
    }
}

/// A random 128-bit id in hex.
pub fn new_id() -> String {
    let mut bytes = [0u8; 16];
    if getrandom::fill(&mut bytes).is_err() {
        let n = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        bytes = n.to_le_bytes();
    }
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn unix_ms() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |duration| duration.as_millis())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The keys band shows what Motus did on a control (operator, 2026-12-14), never the text a
    /// password field took.
    #[test]
    fn the_band_shows_a_control_act_but_not_a_password() {
        use win32::grip::Act;
        assert_eq!(
            band_line(Act::SetText, Some("Ana"), false).as_deref(),
            Some("type 3 characters")
        );
        assert_eq!(
            band_line(Act::SetText, Some("ñ"), false).as_deref(),
            Some("type 1 character")
        );
        assert_eq!(band_line(Act::SetText, Some("secret"), true), None);
        assert_eq!(
            band_line(Act::SetText, Some(""), false).as_deref(),
            Some("clear the text")
        );
        assert_eq!(
            band_line(Act::Select, Some("Rojo"), false).as_deref(),
            Some("choose an option")
        );
        assert_eq!(
            band_line(Act::Press, None, false),
            None,
            "a press is a click"
        );
        assert_eq!(band_line(Act::Check, None, true).as_deref(), Some("check"));
    }

    const RESUME: u64 = 60_000;

    #[test]
    fn typing_goes_on_only_while_the_window_it_began_in_is_in_front() {
        assert!(!front_moved(Some((7, 100)), Some((7, 100))));
        // Another application took the front.
        assert!(front_moved(Some((7, 100)), Some((8, 200))));
        assert!(front_moved(Some((7, 100)), None));
        // A window of the same process (an autocomplete list, an IME window) is not a move.
        assert!(!front_moved(Some((7, 100)), Some((9, 100))));
        // No process known: the window decides.
        assert!(front_moved(Some((7, 0)), Some((8, 0))));
        assert!(!front_moved(Some((7, 0)), Some((7, 100))));
        // No window in front now: never a key, whatever came before.
        assert!(front_moved(None, None));
        assert!(!front_moved(None, Some((8, 200))));
    }

    /// BUG-045: a refused key press names both windows by id and the program in front, no title.
    #[test]
    fn a_key_press_refused_for_the_front_names_both_windows_and_no_title() {
        let to = win32::window::Foreground {
            id: win32::window::WindowId(9),
            pid: 200,
            process: Some("casement.exe".into()),
            menu_owner: None,
        };
        let detail = not_in_front_detail(7, false, Some(&to));
        assert!(detail.contains("window 7") && detail.contains("window 9 (casement.exe)"));
        assert!(detail.contains("nothing was sent"));
        assert!(not_in_front_detail(7, false, None).contains("no window is in front"));
        // BUG-149: a closed window is said to have closed, never "another program".
        let closed = not_in_front_detail(7, true, Some(&to));
        assert!(
            closed.contains("window 7, which has closed")
                && !closed.contains("another program")
                && closed.contains("window 9 (casement.exe)"),
            "{closed}"
        );
        assert!(not_in_front_detail(7, true, None).contains("which has closed"));
        // The rule compared at the first key: another program refuses, a dialog of the same
        // program passes, an unknown process falls back to the window id.
        assert!(front_moved(Some((7, 100)), Some((9, 200))));
        assert!(!front_moved(Some((7, 100)), Some((9, 100))));
        assert!(front_moved(Some((7, 0)), Some((9, 100))));
        assert!(!front_moved(Some((7, 0)), Some((7, 100))));
    }

    #[test]
    fn the_focus_moved_detail_names_both_windows_and_the_counts_and_no_text() {
        let to = win32::window::Foreground {
            id: win32::window::WindowId(8),
            pid: 1,
            process: Some("casement.exe".into()),
            menu_owner: None,
        };
        let detail = focus_moved_detail(Some((7, 100)), Some(&to), 120, 1295);
        assert!(detail.contains("window 7"), "{detail}");
        assert!(detail.contains("window 8 (casement.exe)"), "{detail}");
        assert!(detail.contains("after 120 of 1295 characters"), "{detail}");
        let none = focus_moved_detail(Some((7, 100)), None, 0, 5);
        assert!(none.contains("to no window"), "{none}");
    }

    #[test]
    fn human_input_pauses_until_the_quiet_period_ends() {
        let d = InputDesktop::Interactive;
        assert_eq!(
            decide(100_000, 90_000, RESUME, false, &d, false),
            State::PausedByHuman {
                resumes_in_ms: 50_000
            }
        );
        assert_eq!(
            decide(150_000, 90_000, RESUME, false, &d, false),
            State::Available
        );
        assert_eq!(
            decide(150_000, 90_000, RESUME, false, &d, true),
            State::Executing
        );
    }

    #[test]
    fn emergency_and_locked_sessions_win() {
        let d = InputDesktop::Interactive;
        assert_eq!(
            decide(999_999, 0, RESUME, true, &d, false),
            State::EmergencyStop
        );
        let locked = InputDesktop::Other("Winlogon".into());
        assert_eq!(
            decide(999_999, 0, RESUME, false, &locked, false),
            State::SessionLocked {
                desktop: "Winlogon".into()
            }
        );
        assert_eq!(
            decide(999_999, 0, RESUME, true, &locked, false),
            State::EmergencyStop
        );
        assert!(matches!(
            decide(999_999, 0, RESUME, false, &InputDesktop::Unavailable, false),
            State::SessionLocked { .. }
        ));
        // BUG-150: a UAC prompt is its own state and code, never a lock.
        let secure = decide(
            999_999,
            0,
            RESUME,
            false,
            &InputDesktop::Secure("Winlogon".into()),
            false,
        );
        assert_eq!(
            secure,
            State::SecureDesktop {
                desktop: "Winlogon".into()
            }
        );
        assert_eq!(crate::code::for_state(&secure), "secure_desktop");
    }

    /// BUG-150, planchet's area 9 T: a capture under the UAC prompt answered "BitBlt failed:
    /// Access is denied". A failed read under a prompt or a lock is said by its state.
    #[test]
    #[cfg(any(feature = "capture", feature = "server"))]
    fn a_read_that_fails_under_a_prompt_or_a_lock_is_said_by_its_state() {
        let prompt = State::SecureDesktop {
            desktop: "Winlogon".into(),
        };
        let (code, detail) = read_held_by(&prompt).expect("a prompt holds the read");
        assert_eq!(code, "secure_desktop");
        assert!(detail.contains("only the person answers it"), "{detail}");
        assert!(!detail.contains("BitBlt"), "{detail}");
        let locked = State::SessionLocked {
            desktop: "Winlogon".into(),
        };
        assert_eq!(
            read_held_by(&locked).map(|(c, _)| c),
            Some("session_locked")
        );
        // In any other state the failure is the tool's own.
        assert_eq!(read_held_by(&State::Available), None);
        assert_eq!(read_held_by(&State::EmergencyStop), None);
    }

    #[test]
    fn a_clock_behind_the_last_event_still_pauses() {
        assert_eq!(
            decide(
                1_000,
                5_000,
                RESUME,
                false,
                &InputDesktop::Interactive,
                false
            ),
            State::PausedByHuman {
                resumes_in_ms: RESUME
            }
        );
    }

    #[test]
    fn a_paste_is_input_so_the_elevated_window_refusal_covers_it() {
        let paste = Action::Paste {
            text: "anything".into(),
            window: None,
        };
        assert!(paste.sends_input());
        assert_eq!(paste.kind(), "clipboard_paste");
        // The window acts are the only ones that send none.
        assert!(!Action::Minimize { window: 1 }.sends_input());
    }

    fn window_acts() -> Vec<Action> {
        vec![
            Action::SetState {
                window: 7,
                state: win32::window::WindowState::Maximized,
            },
            Action::MoveWindow {
                window: 7,
                request: window_act::MoveRequest {
                    x: Some(1),
                    width: Some(300),
                    ..window_act::MoveRequest::default()
                },
            },
            Action::Close { window: 7 },
            Action::SetTopmost {
                window: 7,
                topmost: true,
            },
        ]
    }

    #[test]
    fn the_four_new_window_acts_send_no_input_and_carry_their_tool_name() {
        let names = [
            "windows_set_state",
            "windows_move",
            "windows_close",
            "windows_set_topmost",
        ];
        for (action, name) in window_acts().iter().zip(names) {
            assert!(!action.sends_input(), "{name}");
            assert_eq!(action.kind(), name);
        }
    }

    #[test]
    fn the_steps_of_the_four_window_acts_carry_ids_and_values_and_never_a_title() {
        for action in window_acts() {
            let parameters = action.audit_parameters();
            assert_eq!(parameters["window_id"], 7, "{}", action.kind());
            let said = parameters.to_string();
            assert!(!said.contains("title"), "{said}");
        }
        let moved = window_acts()[1].audit_parameters();
        assert_eq!(moved["x"], 1);
        assert_eq!(moved["y"], Value::Null);
        assert_eq!(moved["width"], 300);
        assert_eq!(window_acts()[0].audit_parameters()["state"], "maximized");
        assert_eq!(window_acts()[3].audit_parameters()["topmost"], true);
    }

    #[test]
    fn a_paste_steps_carry_the_size_of_the_text_and_never_the_text() {
        let paste = Action::Paste {
            text: "pass word\nline two".into(),
            window: None,
        };
        let parameters = paste.audit_parameters();
        assert_eq!(parameters["characters"], 18);
        assert_eq!(parameters["lines"], 2);
        assert_eq!(parameters["content_recorded"], false);
        let said = parameters.to_string();
        assert!(!said.contains("pass"));
        assert!(!said.contains("line two"));
    }

    #[test]
    fn ids_are_hex_and_distinct() {
        let a = new_id();
        assert_eq!(a.len(), 32);
        assert!(a.bytes().all(|b| b.is_ascii_hexdigit()));
        assert_ne!(a, new_id());
    }

    #[test]
    fn states_read_plainly() {
        assert!(
            describe(&State::PausedByHuman {
                resumes_in_ms: 1_500
            })
            .contains("2 s")
        );
        assert!(describe(&State::EmergencyStop).contains("emergency"));
        // BUG-021: a pause nobody caused names the start, not a person.
        assert_eq!(pause_cause(None, 500), "engine_start");
        assert_eq!(pause_cause(Some(499), 500), "engine_start");
        assert_eq!(pause_cause(Some(500), 500), "physical_input");
        let paused = State::PausedByHuman {
            resumes_in_ms: 59_001,
        };
        let at_start = describe_with(&paused, Some("engine_start"));
        assert!(
            at_start.contains("before Motus started") && at_start.contains("60 s"),
            "{at_start}"
        );
        assert!(!at_start.contains("the person is using"), "{at_start}");
        assert!(describe_with(&paused, Some("physical_input")).contains("the person is using"));
        assert_eq!(describe_with(&State::Available, None), "available");
        // BUG-369: a game or a video in front names itself, and no time after which it ends.
        for cause in ["full_screen", "screen_kept_on"] {
            let said = describe_with(&paused, Some(cause));
            assert!(
                said.contains("counts as here") && !said.contains("60 s"),
                "{said}"
            );
        }
    }

    /// A clock the test sets.
    struct Set(std::rc::Rc<std::cell::Cell<Duration>>);

    impl Clock for Set {
        fn now(&self) -> Duration {
            self.0.get()
        }
    }

    /// Laps of a clock that reads each of `stages` one after another; a stage with no name is a
    /// pass.
    fn laps_of(stages: &[(Option<&'static str>, u64)]) -> Laps<Set> {
        let time = std::rc::Rc::new(std::cell::Cell::new(Duration::ZERO));
        let mut laps = Laps::with(Set(std::rc::Rc::clone(&time)));
        for &(name, ms) in stages {
            time.set(time.get() + Duration::from_millis(ms));
            match name {
                Some(name) => laps.lap(name),
                None => laps.pass(),
            }
        }
        laps
    }

    /// The keys of `line`, sorted.
    fn keys_of(line: &Value) -> Vec<String> {
        let mut keys: Vec<String> = line
            .as_object()
            .expect("an object")
            .keys()
            .cloned()
            .collect();
        keys.sort();
        keys
    }

    #[test]
    fn an_act_line_has_its_laps_and_they_sum_to_the_total() {
        let named = [
            "queue",
            "checks",
            "border",
            "marks",
            "recorder_start",
            "before",
            "act",
            "after",
            "hand_over",
        ];
        let mut stages = Vec::new();
        for (name, ms) in named.iter().zip(1_u64..) {
            stages.push((None, 10));
            stages.push((Some(*name), ms));
        }
        let line = act_line("op-1", "click", 5, &laps_of(&stages), None, Some(2));
        let mut sum = line["other"].as_u64().expect("other");
        for (name, ms) in named.iter().zip(1_u64..) {
            assert_eq!(line[*name], ms, "{name}");
            sum += ms;
        }
        assert_eq!(line["other"], 90);
        assert_eq!(line["total"], sum);
        assert_eq!(line["backlog"], 2);
        let mut expected: Vec<String> = named
            .iter()
            .chain(&[
                "kind",
                "at_ms",
                "version",
                "operation",
                "tool",
                "other",
                "total",
                "backlog",
            ])
            .map(|key| (*key).to_owned())
            .collect();
        expected.sort();
        assert_eq!(keys_of(&line), expected);
    }

    #[test]
    fn a_stage_that_did_not_run_is_absent() {
        // Recording off and no gesture: neither has a key.
        let laps = laps_of(&[(Some("queue"), 1), (Some("act"), 4), (None, 1)]);
        let line = act_line("op-1", "click", 5, &laps, None, None);
        for key in ["recorder_start", "gesture", "backlog", "border", "marks"] {
            assert!(line.get(key).is_none(), "{key}");
        }
        // A gesture is a part of `act`, outside the sum.
        let made = Some(Duration::from_millis(3));
        let line = act_line("op-1", "click", 5, &laps, made, None);
        assert_eq!(line["gesture"], 3);
        assert_eq!(line["total"], 6);
    }

    #[test]
    fn no_field_of_an_act_line_is_free_text() {
        let laps = laps_of(&[(Some("queue"), 1), (Some("act"), 4)]);
        let made = Some(Duration::from_millis(3));
        let line = act_line("op-1 \"Secret\"", "type", 5, &laps, made, Some(1));
        for (key, value) in line.as_object().expect("an object") {
            match key.as_str() {
                "kind" => assert_eq!(value, "act"),
                "version" => assert_eq!(value, env!("CARGO_PKG_VERSION")),
                "operation" => assert_eq!(value, "op-1Secret"),
                "tool" => assert_eq!(value, "type"),
                _ => assert!(value.is_u64(), "{key}: {value}"),
            }
        }
    }

    /// Runs `action` on the shared engine under its emergency stop, so that it is refused and
    /// nothing reaches the desktop, and returns its report with the `act` lines it built.
    #[cfg(feature = "server")]
    async fn refused_run(action: Action, key: Option<String>) -> (Value, Vec<Value>) {
        let _lock = crate::testing::state_lock().await;
        let desktop = crate::testing::desktop();
        BUILT.with_borrow_mut(Vec::clear);
        desktop.set_emergency(true);
        let report = desktop
            .run(action, key, Caller::local("act-line", None))
            .await;
        desktop.set_emergency(false);
        (report, BUILT.with_borrow_mut(std::mem::take))
    }

    #[cfg(feature = "server")]
    #[tokio::test]
    async fn a_refused_act_writes_queue_checks_other_and_total_only() {
        let (report, lines) = refused_run(Action::Close { window: 0 }, None).await;
        assert_eq!(report["status"], "refused");
        assert_eq!(lines.len(), 1);
        assert_eq!(
            keys_of(&lines[0]),
            [
                "at_ms",
                "checks",
                "kind",
                "operation",
                "other",
                "queue",
                "tool",
                "total",
                "version"
            ]
        );
    }

    #[cfg(feature = "server")]
    #[tokio::test]
    async fn the_guard_writes_one_line_on_every_way_out_but_a_replay() {
        // An invalid idempotency key: refused before the turn.
        let (report, lines) = refused_run(Action::Close { window: 0 }, Some(String::new())).await;
        assert_eq!(report["status"], "refused");
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0]["operation"], report["operation_id"]);
        assert!(lines[0].get("queue").is_none());

        // An ordinary act, refused by the state.
        let (report, lines) = refused_run(Action::Close { window: 0 }, None).await;
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0]["operation"], report["operation_id"]);
        assert_eq!(lines[0]["tool"], "windows_close");

        // A key the journal holds: replayed. A refusal keeps no key, so the entry is put there.
        let key = new_id();
        crate::testing::desktop()
            .journal
            .lock()
            .expect("the journal")
            .push(Entry {
                scope: "local".into(),
                key: Some(key.clone()),
                report: serde_json::json!({ "operation_id": new_id(), "status": "completed" }),
            });
        let (report, lines) = refused_run(Action::Close { window: 0 }, Some(key)).await;
        assert_eq!(report["replayed"], true);
        assert!(lines.is_empty(), "{lines:?}");
    }
}

/// The desktop that receives input, as the engine's state reads it.
#[cfg(not(test))]
fn input_desktop() -> InputDesktop {
    win32::session::input_desktop()
}

/// In this crate's unit-test binary the engine's state does not read the machine's input desktop:
/// a test gives the same answer whether or not the person's session is locked (BUG-210). The
/// rules for a locked or secure desktop are tested through [`decide`], which takes it as input.
#[cfg(test)]
fn input_desktop() -> InputDesktop {
    InputDesktop::Interactive
}
