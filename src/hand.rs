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

use crate::Error;
use crate::desktop::{self, Action, Desktop};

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
        }
        v
    }

    /// The report of an earlier action by operation id.
    pub fn report(&self, operation_id: &str) -> Option<Value> {
        self.desktop.report(operation_id)
    }

    /// Moves the pointer to (x, y) along a natural path.
    pub async fn move_to(&self, x: i32, y: i32, key: Option<String>) -> Value {
        self.desktop.run(Action::Move { x, y }, key).await
    }

    /// Moves to (x, y) and clicks once.
    pub async fn click(&self, x: i32, y: i32, button: Button, key: Option<String>) -> Value {
        let action = Action::Click {
            x,
            y,
            button: button.into(),
            clicks: 1,
        };
        self.desktop.run(action, key).await
    }

    /// Moves to (x, y) and double-clicks.
    pub async fn double_click(&self, x: i32, y: i32, button: Button, key: Option<String>) -> Value {
        let action = Action::Click {
            x,
            y,
            button: button.into(),
            clicks: 2,
        };
        self.desktop.run(action, key).await
    }

    /// Types `text` into the focused control, exactly as given, at a human rhythm.
    pub async fn type_text(&self, text: &str, key: Option<String>) -> Value {
        let action = Action::Type {
            text: text.to_owned(),
        };
        self.desktop.run(action, key).await
    }

    /// Wheel notches at (x, y): positive `dy` scrolls up, positive `dx` right.
    pub async fn scroll(&self, x: i32, y: i32, dx: i32, dy: i32, key: Option<String>) -> Value {
        self.desktop.run(Action::Scroll { x, y, dx, dy }, key).await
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
        self.desktop.run(action, key).await
    }

    /// Presses a key combination written as the MCP tool takes it (`"ctrl+l"`, `"enter"`).
    /// A combination that does not parse, or one Motus refuses, comes back `refused`.
    pub async fn key(&self, combo: &str, key: Option<String>) -> Value {
        match crate::keys::parse(combo) {
            Ok(combo) => self.desktop.run(Action::Keys { combo }, key).await,
            Err(e) => json!({
                "action": "keyboard_press_keys",
                "status": "refused",
                "detail": e,
            }),
        }
    }

    /// Holds the modifiers in `hold` (`"alt"`, `"ctrl+shift"`) while tapping each of `keys`
    /// (a key, or `"shift+<key>"`), then releases them in reverse order, whatever stops it.
    /// `"alt"` with `["tab", "tab"]` walks the window switcher. A sequence that does not parse,
    /// or one Motus refuses, comes back `refused`.
    pub async fn hold_keys(&self, hold: &str, keys: &[String], key: Option<String>) -> Value {
        match crate::keys::parse_sequence(hold, keys) {
            Ok(sequence) => self.desktop.run(Action::HoldKeys { sequence }, key).await,
            Err(e) => json!({
                "action": "keyboard_hold_keys",
                "status": "refused",
                "detail": e,
            }),
        }
    }

    /// Restores the window `window` (an id from the window list) when it is minimized and
    /// brings it to the front. The report carries the window after the act.
    pub async fn activate(&self, window: i64, key: Option<String>) -> Value {
        self.desktop.run(Action::Activate { window }, key).await
    }

    /// Minimizes the window `window` (an id from the window list).
    pub async fn minimize(&self, window: i64, key: Option<String>) -> Value {
        self.desktop.run(Action::Minimize { window }, key).await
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
