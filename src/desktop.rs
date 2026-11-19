//! The one place that changes the desktop. Every pointer and keyboard action goes through
//! [`Desktop::run`], which serializes actions, refuses them while the person is using the
//! machine, and stops an action at the next step once physical input arrives.
//!
//! Priority, highest first: physical human input, emergency stop, agent actions. An action
//! records the activity epoch when it starts; any physical event advances the epoch, and the
//! action checks it before every injected event and every few milliseconds while waiting.
//! An event already delivered to Windows cannot be taken back; a report says what was sent.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::Serialize;
use serde_json::Value;
use win32::activity::ActivityMonitor;
use win32::input::{self, Button, Press};
use win32::session::{self, InputDesktop, SessionPresence};
use win32::uia;

use crate::config::Capture;
use crate::idle;
use crate::journal::{self, Entry, Journal};
use crate::keyboard::{Layout, LayoutId};
use crate::keys;
use crate::motion::{self, Bounds};
use crate::rng::Rng;
use crate::typing::{self, Profile};
use crate::verify;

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
    /// Input goes to a desktop other than the user's (locked, UAC prompt).
    SessionLocked { desktop: String },
    /// Emergency stop: nothing is sent until it is released.
    EmergencyStop,
}

/// Decides the state from its inputs. Pure, so its rules are tested without the OS.
pub fn decide(
    now_ms: u64,
    last_physical_ms: u64,
    resume_after_ms: u64,
    emergency: bool,
    presence: SessionPresence,
    desktop: &InputDesktop,
    executing: bool,
) -> State {
    if emergency {
        return State::EmergencyStop;
    }
    // The session's own state comes first: the input desktop reads "Default" on a locked
    // session (measured 2026-11-19). `Unknown` falls through to the desktop test below.
    match presence {
        SessionPresence::Locked => {
            return State::SessionLocked {
                desktop: "locked".into(),
            };
        }
        SessionPresence::Away => {
            return State::SessionLocked {
                desktop: "disconnected".into(),
            };
        }
        SessionPresence::Present | SessionPresence::Unknown => {}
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

/// What an agent asked for.
#[derive(Debug, Clone)]
pub enum Action {
    Move {
        x: i32,
        y: i32,
    },
    Click {
        x: i32,
        y: i32,
        button: Button,
        clicks: u8,
    },
    Type {
        text: String,
    },
    /// Wheel notches at a point: positive dy scrolls up, positive dx right.
    Scroll {
        x: i32,
        y: i32,
        dx: i32,
        dy: i32,
    },
    Drag {
        from: (i32, i32),
        to: (i32, i32),
        button: Button,
    },
    Keys {
        combo: keys::Combo,
    },
    /// Modifiers held across several taps, released in reverse order whatever happens.
    HoldKeys {
        sequence: keys::Sequence,
    },
    /// Restore the window if minimized and bring it to the front (an id from `windows_list`).
    Activate {
        window: i64,
    },
    /// Minimize the window (an id from `windows_list`).
    Minimize {
        window: i64,
    },
}

impl Action {
    /// The monitor this action lands on: where the pointer goes, for keys the monitor of the
    /// foreground window that receives them, and for a window act the monitor of that window.
    pub(crate) fn monitor(&self) -> Option<win32::Rect> {
        match self {
            Self::Move { x, y } | Self::Click { x, y, .. } | Self::Scroll { x, y, .. } => {
                win32::border::monitor_at(*x, *y)
            }
            Self::Drag { from, .. } => win32::border::monitor_at(from.0, from.1),
            Self::Type { .. } | Self::Keys { .. } | Self::HoldKeys { .. } => {
                win32::border::foreground_monitor()
            }
            Self::Activate { window } | Self::Minimize { window } => {
                let w = win32::window::window_info(win32::window::WindowId(*window))?;
                win32::border::monitor_at(
                    w.bounds.x + w.bounds.width / 2,
                    w.bounds.y + w.bounds.height / 2,
                )
            }
        }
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
    pub interrupted: bool,
    /// For typing: `verified` (the focused field, read through UI Automation, holds exactly
    /// the text inserted), `mismatch`, `focus_moved` or `not_available` (password fields,
    /// controls without a text pattern). For pointer actions, and anything not completed:
    /// `required`, meaning the agent captures the screen to confirm the effect.
    pub verification: &'static str,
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
    /// For a held key sequence: taps delivered and taps asked for.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub taps_sent: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub taps_total: Option<usize>,
    /// For activating or minimizing a window: the window as it stands after the act.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub window: Option<WindowReport>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    /// The caller's idempotency key, when one was given.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub idempotency_key: Option<String>,
    pub elapsed_ms: u64,
}

/// The most wheel notches one scroll call may send per direction.
pub const MAX_NOTCHES: i32 = 50;

pub struct Desktop {
    activity: ActivityMonitor,
    resume_after_ms: u64,
    /// The tick Motus started at; counted as physical input, since the person just launched it.
    started_ms: u64,
    emergency: AtomicBool,
    executing: AtomicBool,
    /// Serializes desktop-changing actions; held for an action's whole run.
    scheduler: tokio::sync::Mutex<()>,
    journal: Mutex<Journal>,
    #[cfg_attr(
        not(feature = "server"),
        allow(dead_code, reason = "used by the MCP server only")
    )]
    jiggle: Option<idle::Jiggle>,
    /// Tick at which the last agent action ended.
    last_action_ms: AtomicU64,
    #[cfg_attr(
        not(feature = "server"),
        allow(dead_code, reason = "used by the MCP server only")
    )]
    last_jiggle_ms: AtomicU64,
    /// Tick at which the session was last seen locked or away; counts as input for the jiggle.
    last_held_ms: AtomicU64,
    #[cfg_attr(
        not(feature = "server"),
        allow(dead_code, reason = "used by the MCP server only")
    )]
    jiggles: AtomicU64,
    /// "Mantener activo" from the tray menu: forces the jiggle on.
    keep_awake: AtomicBool,
    /// The red border around the monitor being acted on; `None` when turned off or when its
    /// windows could not be created.
    border: Option<win32::border::Border>,
    /// Screenshots around actions (`[capture]` in the configuration).
    capture: Capture,
}

impl Desktop {
    pub fn new(
        activity: ActivityMonitor,
        resume_after: Duration,
        jiggle: Option<idle::Jiggle>,
        journal: Journal,
        border: Option<win32::border::Border>,
    ) -> Self {
        Self {
            activity,
            resume_after_ms: u64::try_from(resume_after.as_millis()).unwrap_or(u64::MAX),
            started_ms: win32::tick_ms(),
            emergency: AtomicBool::new(false),
            executing: AtomicBool::new(false),
            scheduler: tokio::sync::Mutex::new(()),
            journal: Mutex::new(journal),
            jiggle,
            last_action_ms: AtomicU64::new(0),
            last_jiggle_ms: AtomicU64::new(0),
            last_held_ms: AtomicU64::new(0),
            jiggles: AtomicU64::new(0),
            keep_awake: AtomicBool::new(false),
            border,
            capture: Capture::default(),
        }
    }

    /// Sets the screenshots taken around actions; the default takes none.
    #[must_use]
    pub fn with_capture(mut self, capture: Capture) -> Self {
        self.capture = capture;
        self
    }

    #[cfg_attr(
        not(feature = "server"),
        allow(dead_code, reason = "used by the MCP server only")
    )]
    pub fn capture_config(&self) -> &Capture {
        &self.capture
    }

    #[cfg_attr(
        not(feature = "server"),
        allow(dead_code, reason = "used by the MCP server only")
    )]
    /// Writes one journal line saying captures were attached to `operation_id` (the image bytes
    /// are never kept) and returns nothing: a journal that cannot be written costs only the line.
    pub fn note_capture(&self, operation_id: &str, attached: &[&str]) {
        if let Ok(mut journal) = self.journal.lock() {
            journal.push(Entry {
                key: None,
                report: serde_json::json!({
                    "operation_id": new_id(),
                    "action": "capture_attached",
                    "for_operation": operation_id,
                    "captures": attached,
                }),
            });
        }
    }

    #[cfg_attr(
        not(feature = "server"),
        allow(dead_code, reason = "used by the MCP server only")
    )]
    /// How many idle jiggles ran since start.
    pub fn jiggles(&self) -> u64 {
        self.jiggles.load(Ordering::Relaxed)
    }

    #[cfg_attr(
        not(feature = "server"),
        allow(dead_code, reason = "used by the MCP server only")
    )]
    /// Whether the action border is on, and whether Windows keeps it out of captures.
    pub fn border_status(&self) -> Option<bool> {
        self.border
            .as_ref()
            .map(win32::border::Border::excluded_from_capture)
    }

    #[cfg_attr(
        not(feature = "server"),
        allow(dead_code, reason = "used by the MCP server only")
    )]
    /// The jiggle in force now: the configured one, or 60 s and 2 px while keep-awake is on and
    /// none is configured.
    pub fn jiggle_effective(&self) -> Option<idle::Jiggle> {
        idle::effective(self.jiggle, self.keep_awake())
    }

    #[cfg_attr(
        not(feature = "server"),
        allow(dead_code, reason = "set by the server's tray menu only")
    )]
    /// Turns "Mantener activo" on or off. On, the idle jiggle runs even when the configuration
    /// turned it off; its other rules (never during an action, never over the person's input,
    /// stopped by the emergency stop) are unchanged.
    pub fn set_keep_awake(&self, on: bool) {
        self.keep_awake.store(on, Ordering::Release);
    }

    #[cfg_attr(
        not(feature = "server"),
        allow(dead_code, reason = "used by the MCP server only")
    )]
    /// Whether "Mantener activo" is on. Off at every start.
    pub fn keep_awake(&self) -> bool {
        self.keep_awake.load(Ordering::Acquire)
    }

    #[cfg_attr(
        not(feature = "server"),
        allow(dead_code, reason = "used by the MCP server only")
    )]
    /// Runs one idle jiggle when it is due and nothing else wants the desktop. Returns whether
    /// it ran.
    pub async fn idle_tick(self: &Arc<Self>) -> bool {
        let Some(jiggle) = self.jiggle_effective() else {
            return false;
        };
        let now = win32::tick_ms();
        // `state()` goes first: it records a locked session, which postpones the jiggle, and a
        // locked or away session returns here before `last_jiggle_ms` is touched.
        if self.state() != State::Available
            || !idle::due(
                now,
                self.last_physical_ms(),
                self.last_action_ms.load(Ordering::Acquire),
                self.last_jiggle_ms.load(Ordering::Acquire),
                self.last_held_ms.load(Ordering::Acquire),
                jiggle.after_ms,
            )
        {
            return false;
        }
        // Never queue behind an agent action: if the scheduler is taken, this is not idle.
        let Ok(_turn) = self.scheduler.try_lock() else {
            return false;
        };
        // The session may have locked since the first look; look again before moving anything.
        if self.state() != State::Available {
            return false;
        }
        let me = Arc::clone(self);
        let ran = tokio::task::spawn_blocking(move || me.jiggle_once(jiggle.pixels))
            .await
            .unwrap_or(false);
        self.last_jiggle_ms
            .store(win32::tick_ms(), Ordering::Release);
        if ran {
            self.jiggles.fetch_add(1, Ordering::Relaxed);
        }
        ran
    }

    #[cfg_attr(
        not(feature = "server"),
        allow(dead_code, reason = "used by the MCP server only")
    )]
    fn jiggle_once(&self, pixels: i32) -> bool {
        let epoch = self.activity.epoch();
        let Ok((x, y)) = input::cursor_pos() else {
            return false;
        };
        let screen = win32::virtual_screen();
        if input::move_to(idle::nudge_x(x, pixels, screen.x, screen.width), y).is_err() {
            return false;
        }
        std::thread::sleep(Duration::from_millis(60));
        // The person moved in the meantime: the pointer is theirs, leave it where they put it.
        if self.activity.epoch() != epoch {
            return true;
        }
        input::move_to(x, y).is_ok()
    }

    fn last_physical_ms(&self) -> u64 {
        self.activity
            .last_physical_ms()
            .unwrap_or(0)
            .max(self.started_ms)
    }

    #[cfg_attr(
        not(feature = "server"),
        allow(dead_code, reason = "set by the server's tray menu only")
    )]
    /// Turns the emergency stop on or off. On: nothing is sent, and an action in progress
    /// stops at its next check (within a few milliseconds) as if the person had moved.
    pub fn set_emergency(&self, on: bool) {
        self.emergency.store(on, Ordering::Release);
    }

    pub fn state(&self) -> State {
        let now = win32::tick_ms();
        let state = decide(
            now,
            self.last_physical_ms(),
            self.resume_after_ms,
            self.emergency.load(Ordering::Acquire),
            session::session_presence(),
            &session::input_desktop(),
            self.executing.load(Ordering::Acquire),
        );
        if matches!(state, State::SessionLocked { .. }) {
            // The session was not the person's at `now`: the quiet period for the idle jiggle
            // restarts here, so nothing fires the instant it comes back.
            self.last_held_ms.store(now, Ordering::Release);
        }
        state
    }

    pub fn report(&self, operation_id: &str) -> Option<Value> {
        let journal = self.journal.lock().ok()?;
        journal.by_id(operation_id).map(|e| e.report.clone())
    }

    #[cfg_attr(
        not(feature = "server"),
        allow(dead_code, reason = "used by the MCP server only")
    )]
    pub fn recent_reports(&self, n: usize) -> Vec<Value> {
        self.journal.lock().map(|j| j.recent(n)).unwrap_or_default()
    }

    fn remember(&self, report: &Report) -> Value {
        let value = serde_json::to_value(report).unwrap_or_else(
            |e| serde_json::json!({ "operation_id": report.operation_id, "error": e.to_string() }),
        );
        if let Ok(mut journal) = self.journal.lock() {
            journal.push(Entry {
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

    /// The earlier report for `key`, marked `replayed`, when there is one.
    fn replay(&self, key: &str) -> Option<Value> {
        let journal = self.journal.lock().ok()?;
        let mut report = journal.by_key(key)?.report.clone();
        report["replayed"] = Value::Bool(true);
        Some(report)
    }
    /// Runs one action to its end, interruption or refusal, and returns its report.
    ///
    /// With an idempotency key already in the journal, nothing runs: the earlier report comes
    /// back marked `replayed`. The key is checked after the scheduler is taken, so a
    /// duplicate sent while the first is still running waits for it and then replays it.
    pub async fn run(self: &Arc<Self>, action: Action, key: Option<String>) -> Value {
        let operation_id = new_id();
        let kind = action.kind();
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
            return serde_json::to_value(&r).unwrap_or(Value::Null);
        }
        let _turn = self.scheduler.lock().await;
        if let Some(replayed) = key.as_deref().and_then(|k| self.replay(k)) {
            return replayed;
        }
        let started = Instant::now();
        let report = match self.state() {
            State::Available => {
                self.executing.store(true, Ordering::Release);
                // The border marks the monitor where the action lands, for as long as it runs.
                if let Some(border) = &self.border
                    && let Some(area) = action.monitor()
                {
                    border.show(area);
                }
                let me = Arc::clone(self);
                let id = operation_id.clone();
                let joined = tokio::task::spawn_blocking(move || me.execute(id, action)).await;
                if let Some(border) = &self.border {
                    border.hide();
                }
                self.executing.store(false, Ordering::Release);
                match joined {
                    Ok(report) => report,
                    Err(e) => blank(
                        &operation_id,
                        kind,
                        Status::Failed,
                        Some(format!("the action thread failed: {e}")),
                    ),
                }
            }
            other => blank(
                &operation_id,
                kind,
                Status::Refused,
                Some(format!("not available: {}", describe(&other))),
            ),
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
        self.last_action_ms
            .store(win32::tick_ms(), Ordering::Release);
        report.idempotency_key = key;
        self.remember(&report)
    }

    fn execute(&self, operation_id: String, action: Action) -> Report {
        let guard = Guard {
            desktop: self,
            epoch: self.activity.epoch(),
        };
        let kind = action.kind();
        let result = match action {
            Action::Move { x, y } => self.do_move(&guard, x, y).map(|at| (at, None)),
            Action::Click {
                x,
                y,
                button,
                clicks,
            } => self.do_click(&guard, x, y, button, clicks),
            Action::Type { text } => return self.do_type(&guard, &operation_id, &text),
            Action::Scroll { x, y, dx, dy } => self.do_scroll(&guard, x, y, dx, dy),
            Action::Drag { from, to, button } => self.do_drag(&guard, from, to, button),
            Action::Keys { combo } => self.do_keys(&guard, &combo),
            Action::HoldKeys { sequence } => {
                return self.do_hold_keys(&guard, &operation_id, &sequence);
            }
            Action::Activate { window } => {
                return self.do_window(&guard, &operation_id, kind, window, true);
            }
            Action::Minimize { window } => {
                return self.do_window(&guard, &operation_id, kind, window, false);
            }
        };
        match result {
            Ok((at, partial)) => Report {
                final_position: Some([at.0, at.1]),
                ..blank(&operation_id, kind, Status::Completed, partial)
            },
            Err(Stop::Human { at, sent_button }) => Report {
                final_position: at.map(|p| [p.0, p.1]),
                interrupted: true,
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
        }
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

    fn do_click(
        &self,
        guard: &Guard<'_>,
        x: i32,
        y: i32,
        button: Button,
        clicks: u8,
    ) -> Result<((i32, i32), Option<String>), Stop> {
        let at = self.do_move(guard, x, y)?;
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
            input::button(button, Press::Down).map_err(Stop::os)?;
            // Held for a human-length press; the button is always released, even when
            // interrupted, because Motus pressed it.
            let held = guard.wait(rng.range(55.0, 115.0) as u64, Some(at), true);
            let up = input::button(button, Press::Up);
            held?;
            up.map_err(Stop::os)?;
        }
        Ok((at, None))
    }

    /// Moves to the point, then turns the wheel one notch at a time, in short bursts that
    /// speed up the way a finger does, pausing between bursts.
    fn do_scroll(
        &self,
        guard: &Guard<'_>,
        x: i32,
        y: i32,
        dx: i32,
        dy: i32,
    ) -> Result<((i32, i32), Option<String>), Stop> {
        if dx.abs() > MAX_NOTCHES || dy.abs() > MAX_NOTCHES {
            return Err(Stop::Os(format!(
                "at most {MAX_NOTCHES} notches per call in each direction"
            )));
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
    fn do_drag(
        &self,
        guard: &Guard<'_>,
        from: (i32, i32),
        to: (i32, i32),
        button: Button,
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
        input::button(button, Press::Down).map_err(Stop::os)?;
        let carried = (|| {
            guard.wait(rng.range(90.0, 180.0) as u64, Some(start), true)?;
            let end = self.do_move(guard, to.0, to.1)?;
            guard.wait(rng.range(70.0, 150.0) as u64, Some(end), true)?;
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
    ) -> Result<((i32, i32), Option<String>), Stop> {
        let mut rng = Rng::from_entropy();
        let at = input::cursor_pos().map_err(Stop::os)?;
        guard.check(Some(at), false)?;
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

    /// Holds the sequence's modifiers down, taps each key with the pacing of a single
    /// combination (plus a pause between taps, which the window switcher needs to follow), and
    /// lets go of everything still down in reverse order. Every key pressed is released,
    /// whatever stops it: the person's input, the emergency stop, a cancelled task or an OS
    /// error.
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
        let mut held: Vec<u16> = Vec::new();
        let mut sent = 0usize;
        let pressed = (|| {
            guard.check(Some(at), false)?;
            for &m in &sequence.hold {
                guard.check(Some(at), !held.is_empty())?;
                input::key(m, Press::Down).map_err(Stop::os)?;
                held.push(m);
                guard.wait(rng.range(35.0, 90.0) as u64, Some(at), true)?;
            }
            for (i, tap) in sequence.taps.iter().enumerate() {
                if i > 0 {
                    guard.wait(rng.range(90.0, 180.0) as u64, Some(at), true)?;
                }
                guard.check(Some(at), true)?;
                if tap.shift {
                    input::key(keys::VK_SHIFT, Press::Down).map_err(Stop::os)?;
                    held.push(keys::VK_SHIFT);
                    guard.wait(rng.range(20.0, 50.0) as u64, Some(at), true)?;
                }
                input::key(tap.key, Press::Down).map_err(Stop::os)?;
                held.push(tap.key);
                guard.wait(rng.range(50.0, 110.0) as u64, Some(at), true)?;
                input::key(tap.key, Press::Up).map_err(Stop::os)?;
                held.pop();
                if tap.shift {
                    input::key(keys::VK_SHIFT, Press::Up).map_err(Stop::os)?;
                    held.pop();
                }
                sent += 1;
            }
            Ok::<(), Stop>(())
        })();
        let anything_down = !held.is_empty() || sent > 0;
        let mut released = Ok(());
        for &vk in held.iter().rev() {
            let up = input::key(vk, Press::Up);
            if released.is_ok() {
                released = up;
            }
            std::thread::sleep(Duration::from_millis(rng.range(15.0, 45.0) as u64));
        }
        let report = |status, interrupted, detail| Report {
            final_position: Some([at.0, at.1]),
            taps_sent: Some(sent),
            taps_total: Some(total),
            interrupted,
            ..blank(operation_id, kind, status, detail)
        };
        match (pressed, released) {
            (Ok(()), Ok(())) => report(
                Status::Completed,
                false,
                Some(format!("held {}; {sent} of {total} taps", sequence.label)),
            ),
            (Err(Stop::Human { .. }), _) => report(
                if anything_down {
                    Status::Partial
                } else {
                    Status::Interrupted
                },
                true,
                Some(guard.why().into()),
            ),
            (Err(Stop::Os(e)), _) => report(
                if anything_down {
                    Status::Partial
                } else {
                    Status::Failed
                },
                false,
                Some(e),
            ),
            (Ok(()), Err(e)) => report(Status::Failed, false, Some(e.to_string())),
        }
    }

    /// Activates or minimizes one window by id. The act itself is one OS call sequence with no
    /// step to stop in, so the person's input and the emergency stop are checked before it.
    fn do_window(
        &self,
        guard: &Guard<'_>,
        operation_id: &str,
        kind: &'static str,
        window: i64,
        activate: bool,
    ) -> Report {
        if guard.check(None, false).is_err() {
            return Report {
                interrupted: true,
                ..blank(
                    operation_id,
                    kind,
                    Status::Interrupted,
                    Some(guard.why().into()),
                )
            };
        }
        let id = win32::window::WindowId(window);
        let done = if activate {
            win32::window::activate(id)
        } else {
            win32::window::minimize(id)
        };
        match done {
            Ok(info) => Report {
                window: Some(WindowReport::of(&info)),
                ..blank(
                    operation_id,
                    kind,
                    Status::Completed,
                    Some(if activate {
                        format!("window {window} is in front")
                    } else {
                        format!("window {window} is minimized")
                    }),
                )
            },
            Err(e) => blank(operation_id, kind, Status::Failed, Some(e.to_string())),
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
        let (status, interrupted, detail) = match outcome {
            Ok(()) => (Status::Completed, false, None),
            Err(Stop::Human { .. }) if typed == 0 => {
                (Status::Interrupted, true, Some(guard.why().to_owned()))
            }
            Err(Stop::Human { .. }) => (Status::Partial, true, Some(guard.why().to_owned())),
            Err(Stop::Os(e)) if typed == 0 => (Status::Failed, false, Some(e)),
            Err(Stop::Os(e)) => (Status::Partial, false, Some(e)),
        };
        let detail = if stray > 0 {
            Some(format!(
                "{}; stopped inside a typo correction: {stray} wrong character(s) after the {typed} correct ones are still in the field",
                detail.unwrap_or_default()
            ))
        } else {
            detail
        };
        let verification = if status == Status::Completed {
            read_back(field.as_ref(), text)
        } else {
            "required"
        };
        Report {
            chars_typed: Some(typed),
            chars_total: Some(total),
            interrupted,
            verification,
            field: field.as_ref().map(FieldReport::of),
            layout: Some(layout.id),
            typos_corrected: Some(plan.typos),
            typing_seed: typos_allowed.then_some(seed),
            ..blank(operation_id, "keyboard_type_text", status, detail)
        }
    }
}

/// Reads the focused field back and compares it with what it held plus what was typed. A
/// control may update its text model a moment after the last key, so a mismatch is re-read a
/// few times before it is reported.
fn read_back(before: Option<&uia::Focused>, typed: &str) -> &'static str {
    let Some(before) = before else {
        return "not_available";
    };
    let Some(base) = before.text.as_deref() else {
        return "not_available";
    };
    let mut verdict = verify::Verdict::Mismatch;
    for attempt in 0..5 {
        if attempt > 0 {
            std::thread::sleep(Duration::from_millis(60));
        }
        let Ok(now) = uia::focused() else {
            return "not_available";
        };
        if now.pid != before.pid || now.class != before.class {
            return "focus_moved";
        }
        let Some(after) = now.text.as_deref() else {
            return "not_available";
        };
        verdict = verify::check(base, after, typed);
        if verdict == verify::Verdict::Verified {
            break;
        }
    }
    verdict.label()
}

/// A window as it stands after Motus activated or minimized it.
#[derive(Debug, Clone, Serialize)]
pub struct WindowReport {
    pub id: i64,
    pub title: String,
    pub process: Option<String>,
    pub foreground: bool,
    pub minimized: bool,
}

impl WindowReport {
    fn of(w: &win32::window::WindowInfo) -> Self {
        Self {
            id: w.id.0,
            title: w.title.clone(),
            process: w.process.clone(),
            foreground: w.foreground,
            minimized: w.minimized,
        }
    }
}

/// What Motus knows about the field text went to; never its content.
#[derive(Debug, Clone, Serialize)]
pub struct FieldReport {
    pub kind: &'static str,
    pub is_password: bool,
    pub class: String,
    pub readable: bool,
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
}

impl Stop {
    fn os(e: win32::Error) -> Self {
        Self::Os(e.to_string())
    }
}

/// Checks, between steps, that the action may go on.
struct Guard<'a> {
    desktop: &'a Desktop,
    epoch: u64,
}

impl Guard<'_> {
    fn stopped(&self) -> bool {
        self.desktop.activity.epoch() != self.epoch
            || self.desktop.emergency.load(Ordering::Acquire)
    }

    fn why(&self) -> &'static str {
        if self.desktop.emergency.load(Ordering::Acquire) {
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
        interrupted: false,
        verification: "required",
        final_position: None,
        chars_typed: None,
        chars_total: None,
        field: None,
        layout: None,
        typos_corrected: None,
        typing_seed: None,
        taps_sent: None,
        taps_total: None,
        window: None,
        detail,
        idempotency_key: None,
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
        State::SessionLocked { desktop } => match desktop.as_str() {
            "locked" => "the session is locked".into(),
            "disconnected" => "the session is disconnected or switched away".into(),
            other => format!("the input desktop is '{other}' (locked or secure desktop)"),
        },
        State::EmergencyStop => "emergency stop is on".into(),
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

#[cfg(test)]
mod tests {
    use super::*;

    const RESUME: u64 = 60_000;
    const P: SessionPresence = SessionPresence::Present;

    #[test]
    fn human_input_pauses_until_the_quiet_period_ends() {
        let d = InputDesktop::Interactive;
        assert_eq!(
            decide(100_000, 90_000, RESUME, false, P, &d, false),
            State::PausedByHuman {
                resumes_in_ms: 50_000
            }
        );
        assert_eq!(
            decide(150_000, 90_000, RESUME, false, P, &d, false),
            State::Available
        );
        assert_eq!(
            decide(150_000, 90_000, RESUME, false, P, &d, true),
            State::Executing
        );
    }

    #[test]
    fn emergency_and_locked_sessions_win() {
        let d = InputDesktop::Interactive;
        assert_eq!(
            decide(999_999, 0, RESUME, true, P, &d, false),
            State::EmergencyStop
        );
        let locked = InputDesktop::Other("Winlogon".into());
        assert_eq!(
            decide(999_999, 0, RESUME, false, P, &locked, false),
            State::SessionLocked {
                desktop: "Winlogon".into()
            }
        );
        assert_eq!(
            decide(999_999, 0, RESUME, true, P, &locked, false),
            State::EmergencyStop
        );
        assert!(matches!(
            decide(999_999, 0, RESUME, false, P, &InputDesktop::Unavailable, false),
            State::SessionLocked { .. }
        ));
    }

    #[test]
    fn a_locked_session_is_held_even_when_the_input_desktop_says_interactive() {
        // The measured case (2026-11-19): LogonUI up, input desktop read "Default".
        let d = InputDesktop::Interactive;
        assert_eq!(
            decide(999_999, 0, RESUME, false, SessionPresence::Locked, &d, false),
            State::SessionLocked {
                desktop: "locked".into()
            }
        );
        assert_eq!(
            decide(999_999, 0, RESUME, false, SessionPresence::Locked, &d, true),
            State::SessionLocked {
                desktop: "locked".into()
            }
        );
    }

    #[test]
    fn an_away_session_is_held_and_the_emergency_stop_still_wins() {
        let d = InputDesktop::Interactive;
        assert_eq!(
            decide(999_999, 0, RESUME, false, SessionPresence::Away, &d, false),
            State::SessionLocked {
                desktop: "disconnected".into()
            }
        );
        for presence in [SessionPresence::Locked, SessionPresence::Away] {
            assert_eq!(
                decide(999_999, 0, RESUME, true, presence, &d, false),
                State::EmergencyStop
            );
        }
    }

    #[test]
    fn an_unknown_presence_falls_back_to_the_input_desktop() {
        let u = SessionPresence::Unknown;
        assert_eq!(
            decide(999_999, 0, RESUME, false, u, &InputDesktop::Interactive, false),
            State::Available
        );
        assert!(matches!(
            decide(999_999, 0, RESUME, false, u, &InputDesktop::Unavailable, false),
            State::SessionLocked { .. }
        ));
        assert_eq!(
            decide(999_999, 0, RESUME, false, u, &InputDesktop::Other("Winlogon".into()), false),
            State::SessionLocked {
                desktop: "Winlogon".into()
            }
        );
    }

    #[test]
    fn a_clock_behind_the_last_event_still_pauses() {
        assert_eq!(
            decide(
                1_000,
                5_000,
                RESUME,
                false,
                P,
                &InputDesktop::Interactive,
                false
            ),
            State::PausedByHuman {
                resumes_in_ms: RESUME
            }
        );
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
    }
}
