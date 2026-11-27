//! The in-process API: the same actions the MCP tools run, called directly by a program that
//! embeds Motus, with no port, no token and no second process.
//!
//! A [`Hand`] owns the engine the server would own (the input hooks that give the person
//! priority, the action border, the journal). Every action goes through [`Desktop::run`], so the
//! rules are the server's, unchanged: an action is refused while the person is using the
//! computer or input goes to another desktop, the person's own mouse or keyboard stops a running
//! one, and every result is the same JSON report the MCP tools return, with its operation id.
//!
//! One `Hand` per process (the input hooks are process-wide): dropping it removes the hooks and
//! the border, so a program that needs Motus only now and then starts it on demand and drops it
//! when idle. Windows only.

use std::sync::Arc;

use serde_json::{Value, json};
use win32::input::Button as WinButton;

use crate::desktop::{self, Action, Desktop};
use crate::{Caller, Error};

/// Every call of a `Hand` is a local caller named `hand`: its idempotency keys and results are
/// the local scope's, shared with the MCP sessions of the same machine.
fn caller() -> Caller {
    Caller::local("hand", None)
}

/// A mouse button.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Button {
    #[default]
    Left,
    Right,
    Middle,
}

impl From<Button> for WinButton {
    fn from(b: Button) -> Self {
        match b {
            Button::Left => WinButton::Left,
            Button::Right => WinButton::Right,
            Button::Middle => WinButton::Middle,
        }
    }
}

/// The engine, held by the embedding program. Coordinates are physical screen pixels, as the
/// MCP tools take them.
pub struct Hand {
    desktop: Arc<Desktop>,
    border_error: Option<String>,
}

impl Hand {
    /// Starts the engine with the person's Motus settings (`%APPDATA%\motus\config.toml`,
    /// created with the defaults if missing). Fails when the input hooks cannot be installed,
    /// for example because another `Hand` or a Motus server already runs in this process.
    pub fn start() -> Result<Self, Error> {
        let (paths, config) = crate::engine::load()?;
        let (desktop, border_error) = crate::engine::engine(&paths, &config)?;
        Ok(Self {
            desktop,
            border_error,
        })
    }

    /// Why the action border is missing, when its windows could not be created.
    pub fn border_error(&self) -> Option<&str> {
        self.border_error.as_deref()
    }

    /// The automation state: `available`, `executing`, `paused_by_human`, `session_locked` or
    /// `emergency_stop`, as JSON (`{"state": ..}`), with a sentence for the person.
    pub fn state(&self) -> Value {
        let state = self.desktop.state();
        let mut v = serde_json::to_value(&state).unwrap_or_else(|_| json!({}));
        if let Value::Object(map) = &mut v {
            map.insert("describe".into(), Value::String(desktop::describe(&state)));
            if let Some(event) = self.desktop.last_physical_event() {
                map.insert("last_physical_event".into(), event);
            }
        }
        v
    }

    /// The report of an earlier action by operation id.
    pub fn report(&self, operation_id: &str) -> Option<Value> {
        self.desktop.report(&caller().scope(), operation_id)
    }

    /// Moves the pointer to (x, y) along a natural path.
    pub async fn move_to(&self, x: i32, y: i32, key: Option<String>) -> Value {
        self.desktop.run(Action::Move { x, y }, key, caller()).await
    }

    /// Moves to (x, y) and clicks once.
    pub async fn click(&self, x: i32, y: i32, button: Button, key: Option<String>) -> Value {
        let action = Action::Click {
            x,
            y,
            button: button.into(),
            clicks: 1,
        };
        self.desktop.run(action, key, caller()).await
    }

    /// Moves to (x, y) and double-clicks.
    pub async fn double_click(&self, x: i32, y: i32, button: Button, key: Option<String>) -> Value {
        let action = Action::Click {
            x,
            y,
            button: button.into(),
            clicks: 2,
        };
        self.desktop.run(action, key, caller()).await
    }

    /// Types `text` into the focused control, exactly as given, at a human rhythm.
    pub async fn type_text(&self, text: &str, key: Option<String>) -> Value {
        let action = Action::Type {
            text: text.to_owned(),
        };
        self.desktop.run(action, key, caller()).await
    }

    /// Reads the text file at `path` (absolute, UTF-8, at most 64 KiB) and types it into the
    /// focused control exactly as [`Hand::type_text`] would. The report adds `source_file`
    /// (path and size); the file's content is never recorded. A file that cannot be read as
    /// text comes back `refused`, with nothing sent.
    pub async fn type_file(&self, path: impl AsRef<std::path::Path>, key: Option<String>) -> Value {
        let path = path.as_ref().to_path_buf();
        match crate::text_file::read_async(path.clone()).await {
            Ok(file) => {
                let report = self
                    .desktop
                    .run(Action::Type { text: file.text }, key, caller())
                    .await;
                crate::text_file::annotate(report, &path, file.bytes)
            }
            Err(why) => crate::text_file::refused(why),
        }
    }

    /// Wheel notches at (x, y): positive `dy` scrolls up, positive `dx` right.
    pub async fn scroll(&self, x: i32, y: i32, dx: i32, dy: i32, key: Option<String>) -> Value {
        self.desktop
            .run(Action::Scroll { x, y, dx, dy }, key, caller())
            .await
    }

    /// Presses `button` at `from`, moves to `to` and releases; the button is always released.
    pub async fn drag(
        &self,
        from: (i32, i32),
        to: (i32, i32),
        button: Button,
        key: Option<String>,
    ) -> Value {
        let action = Action::Drag {
            from,
            to,
            button: button.into(),
        };
        self.desktop.run(action, key, caller()).await
    }

    /// Presses a key combination written as the MCP tool takes it (`"ctrl+l"`, `"enter"`).
    /// A combination that does not parse, or one Motus refuses, comes back `refused`.
    pub async fn key(&self, combo: &str, key: Option<String>) -> Value {
        match crate::keys::parse(combo) {
            Ok(combo) => {
                self.desktop
                    .run(Action::Keys { combo }, key, caller())
                    .await
            }
            Err(e) => crate::code::refused("keyboard_press_keys", e),
        }
    }

    /// Holds `hold` (`"alt"`, `"ctrl+shift"`) while tapping each of `keys` in order, then
    /// releases what it held, last pressed first, also on a stop or an error.
    pub async fn hold_keys(&self, hold: &str, keys: &[String], key: Option<String>) -> Value {
        match crate::keys::parse_sequence(hold, keys) {
            Ok(sequence) => {
                self.desktop
                    .run(Action::HoldKeys { sequence }, key, caller())
                    .await
            }
            Err(e) => crate::code::refused("keyboard_hold_keys", e),
        }
    }

    /// Restores the window (an id from `windows_list`) if minimized and puts it in front, then
    /// reads back which window is in front: `foreground_refused` when it is not this one.
    pub async fn activate(&self, window: i64, key: Option<String>) -> Value {
        let action = Action::Activate {
            window,
            by_name: false,
        };
        self.desktop.run(action, key, caller()).await
    }

    /// Minimizes the window (an id from `windows_list`) and reads back that it is minimized.
    pub async fn minimize(&self, window: i64, key: Option<String>) -> Value {
        self.desktop
            .run(Action::Minimize { window }, key, caller())
            .await
    }

    /// Maximizes, restores or minimizes the window (`state` is `"maximized"`, `"restored"` or
    /// `"minimized"`) and reads the state back: `state_not_reached` when it is not the one asked.
    pub async fn set_state(&self, window: i64, state: &str, key: Option<String>) -> Value {
        match crate::window_act::parse_state(state) {
            Some(state) => {
                self.desktop
                    .run(Action::SetState { window, state }, key, caller())
                    .await
            }
            None => crate::code::refused(
                "windows_set_state",
                "state must be maximized, restored or minimized".into(),
            ),
        }
    }

    /// Moves and resizes the window (the coordinates of `windows_list`); a missing value keeps
    /// the current one. A maximized or minimized window is restored first
    /// (`restored_first`). The report has `requested` and the `bounds` read back; `adjusted`
    /// when Windows placed it elsewhere.
    pub async fn move_window(
        &self,
        window: i64,
        x: Option<i32>,
        y: Option<i32>,
        width: Option<i32>,
        height: Option<i32>,
        key: Option<String>,
    ) -> Value {
        let request = crate::window_act::MoveRequest {
            x,
            y,
            width,
            height,
        };
        self.desktop
            .run(Action::MoveWindow { window, request }, key, caller())
            .await
    }

    /// Asks the window to close (`WM_CLOSE`, as its close button does) and waits up to 2 s:
    /// `closed`, or `still_open` when the application is asking to save. Never ends a process.
    pub async fn close(&self, window: i64, key: Option<String>) -> Value {
        self.desktop
            .run(Action::Close { window }, key, caller())
            .await
    }

    /// Puts the window in or out of the always-on-top group and reads the flag back.
    pub async fn set_topmost(&self, window: i64, topmost: bool, key: Option<String>) -> Value {
        self.desktop
            .run(Action::SetTopmost { window, topmost }, key, caller())
            .await
    }

    /// Reads the clipboard's Unicode text and records it in Motus's history (memory only, the
    /// newest 100, forgotten at the emergency stop): `{"status":"read","entry":{id, source,
    /// text, created_at_unix_ms}}`, or `empty_or_non_text`. Refused under the emergency stop and
    /// while the session is locked. The text is in the answer and nowhere else.
    pub async fn clipboard_read(&self) -> Value {
        self.desktop.clipboard_read(&caller()).await
    }

    /// Puts `text` (at most 1 MiB) on the clipboard and records it in the history:
    /// `{"status":"copied","entry":{..}}`. Refused like [`Hand::clipboard_read`].
    pub async fn clipboard_copy(&self, text: &str) -> Value {
        self.desktop
            .clipboard_copy(text.to_owned(), &caller())
            .await
    }

    /// The newest `limit` history entries (1 to 100, default 20), newest first, with their text,
    /// so a caller can pass an id to [`Hand::clipboard_paste`]. Refused like
    /// [`Hand::clipboard_read`].
    pub fn clipboard_history(&self, limit: Option<usize>) -> Value {
        self.desktop.clipboard_history(limit, &caller())
    }

    /// Restores the history entry `entry_id` to the clipboard and presses Ctrl+V in the focused
    /// window. Input like any other action: refused while the person is using the computer,
    /// under the emergency stop, while the session is locked and while an elevated window is in
    /// front. The answer's `paste` is the action's report.
    pub async fn clipboard_paste(&self, entry_id: &str) -> Value {
        self.desktop.clipboard_paste(entry_id, caller()).await
    }

    /// Lets `ms` milliseconds (at most 120 000) pass without touching the desktop: no pointer
    /// motion, no input, in every state. Ends early only on the emergency stop. Returns
    /// `elapsed_ms`, `ended_by` (`elapsed` or `emergency_stop`) and the state at the end.
    pub async fn wait(&self, ms: u64) -> Value {
        self.desktop.wait(ms).await
    }

    /// Captures the whole desktop, a window (an id from the window list) or a region
    /// `(x, y, width, height)`, as a PNG whose longest side is `max_side` (default 1568,
    /// clamped to 256..=4096). Refused under the emergency stop; written to the step history
    /// like every capture (area and size, never pixels or a title).
    #[cfg(feature = "capture")]
    pub async fn capture(
        &self,
        window: Option<i64>,
        region: Option<(i32, i32, i32, i32)>,
        max_side: Option<u32>,
    ) -> crate::CaptureOutcome {
        let request = crate::CaptureRequest {
            window,
            region,
            max_side,
        };
        self.desktop.capture(request, caller()).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn buttons_map_one_to_one() {
        assert_eq!(WinButton::from(Button::Left), WinButton::Left);
        assert_eq!(WinButton::from(Button::Right), WinButton::Right);
        assert_eq!(WinButton::from(Button::Middle), WinButton::Middle);
        assert_eq!(Button::default(), Button::Left);
    }
}
