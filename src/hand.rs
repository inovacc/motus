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
    /// Starts the engine with the person's Motus settings (`%LOCALAPPDATA%\Motus\config.toml`,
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
            let cause = self.desktop.pause_cause();
            map.insert(
                "describe".into(),
                Value::String(desktop::describe_with(&state, cause)),
            );
            if let Some(cause) = cause {
                map.insert("pause_cause".into(), Value::String(cause.into()));
            }
            map.insert("person".into(), self.desktop.person());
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
        let action = Action::Move { x, y, aim: None };
        self.desktop.run(action, key, caller()).await
    }

    /// Moves to (x, y) and clicks once.
    pub async fn click(&self, x: i32, y: i32, button: Button, key: Option<String>) -> Value {
        let action = Action::Click {
            x,
            y,
            button: button.into(),
            clicks: 1,
            aim: None,
            hold_ms: 0,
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
            aim: None,
            hold_ms: 0,
        };
        self.desktop.run(action, key, caller()).await
    }

    /// Types `text` into the focused control, exactly as given, at a human rhythm.
    pub async fn type_text(&self, text: &str, key: Option<String>) -> Value {
        let action = Action::Type {
            text: text.to_owned(),
            window: None,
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
                    .run(
                        Action::Type {
                            text: file.text,
                            window: None,
                        },
                        key,
                        caller(),
                    )
                    .await;
                crate::text_file::annotate(report, &path, file.bytes)
            }
            Err(why) => crate::text_file::refused(why),
        }
    }

    /// Wheel notches at (x, y): positive `dy` scrolls up, positive `dx` right.
    pub async fn scroll(&self, x: i32, y: i32, dx: i32, dy: i32, key: Option<String>) -> Value {
        let action = Action::Scroll {
            x,
            y,
            dx,
            dy,
            aim: None,
        };
        self.desktop.run(action, key, caller()).await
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
            aim: None,
        };
        self.desktop.run(action, key, caller()).await
    }

    /// Presses a key combination written as the MCP tool takes it (`"ctrl+l"`, `"enter"`).
    /// A combination that does not parse, or one Motus refuses, comes back `refused`.
    pub async fn key(&self, combo: &str, key: Option<String>) -> Value {
        match crate::keys::parse(combo) {
            Ok(combo) => {
                self.desktop
                    .run(
                        Action::Keys {
                            combo,
                            window: None,
                        },
                        key,
                        caller(),
                    )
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

    /// Reads a native control's text without activating its window.
    /// `window` is an id returned by `windows_list`; `selector` is a control selector, as `windows_inspect` gives it.
    /// Every ending is a value: the text (with whether it was cut short) or the one cause that
    /// kept it from being read.
    pub fn control_text(
        &self,
        window: i64,
        selector: &str,
    ) -> Result<win32::grip::ControlText, win32::grip::ControlTextError> {
        win32::grip::control_text(win32::window::WindowId(window), selector)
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

    /// Acts on one control of a window without the pointer (`act` is `press`, `check`,
    /// `uncheck`, `set_text` or `select`; `value` goes with the last two), by the selector
    /// the window's map gives. An action: it takes its turn and leaves its evidence. An
    /// unknown `act` is refused as `invalid`.
    pub async fn control_act(
        &self,
        window: i64,
        selector: &str,
        act: &str,
        value: Option<&str>,
        key: Option<String>,
    ) -> Value {
        let value = value.map(str::to_owned);
        let action = match Action::control_act(window, selector.to_owned(), act, value) {
            Ok(action) => action,
            Err(why) => {
                return crate::code::refusal("windows_control_act", crate::code::INVALID, why);
            }
        };
        self.desktop.run(action, key, caller()).await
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
    /// clamped to 256..=4096). Personal data and secrets are
    /// covered in it. Refused under the emergency stop; written to the step history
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

    #[test]
    #[ignore = "starts a real engine and needs MOTUS_HOME; run alone on an interactive desktop"]
    fn hand_checks_writes_and_selects_without_the_pointer_and_reads_each_back() {
        let home = std::path::PathBuf::from(
            std::env::var_os("MOTUS_HOME")
                .expect("MOTUS_HOME names a scratch folder for this test"),
        );
        std::fs::create_dir_all(&home).expect("create the scratch folder");
        std::fs::write(
            home.join("config.toml"),
            "[activity]\nresume_after_seconds = 5\n[indicator]\nborder_pixels = 0\n[recording]\nenabled = false\n",
        )
        .expect("write the test configuration");
        // The home may be shared with other live tests: only the records made from here on are this test's.
        let earlier: std::collections::HashSet<std::path::PathBuf> =
            std::fs::read_dir(home.join("evidence"))
                .map(|entries| {
                    entries
                        .filter_map(Result::ok)
                        .map(|entry| entry.path())
                        .collect()
                })
                .unwrap_or_default();
        let form = win32::grip::test_support::Window::form().expect("the form fixture");
        let hand = Hand::start().expect("start the in-process Motus engine");
        let mut state = hand.state();
        for _ in 0..40 {
            if state["state"] == "available" {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(500));
            state = hand.state();
        }
        assert_eq!(
            state["state"], "available",
            "the engine never became available: {state}"
        );
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("a runtime");
        let act = |selector: &str, act: &str, value: Option<&str>| {
            let report =
                runtime.block_on(hand.control_act(form.window_id(), selector, act, value, None));
            let status = report["status"]
                .as_str()
                .map(str::to_ascii_lowercase)
                .unwrap_or_default();
            (
                status,
                report["code"].as_str().unwrap_or_default().to_owned(),
            )
        };
        let done = ("completed".to_owned(), "ok".to_owned());
        let refused = |code: &str| ("refused".to_owned(), code.to_owned());

        assert_eq!(act("[CLASS:Button; INSTANCE:1]", "check", None), done);
        assert_eq!(
            act("[CLASS:Button; INSTANCE:1]", "check", None),
            refused("action_not_available")
        );
        assert_eq!(
            act(
                "[CLASS:Edit; INSTANCE:1]",
                "set_text",
                Some("written by Motus")
            ),
            done
        );
        assert_eq!(
            act("[CLASS:ComboBox; INSTANCE:1]", "select", Some("Green")),
            done
        );
        assert_eq!(
            act("[CLASS:ComboBox; INSTANCE:1]", "select", Some("Purple")),
            refused("option_not_found")
        );
        assert_eq!(
            act("[CLASS:Edit; INSTANCE:1]", "set_text", None),
            refused("invalid")
        );
        assert_eq!(
            hand.control_text(form.window_id(), "[CLASS:Edit; INSTANCE:1]")
                .expect("read the edit")
                .text,
            "written by Motus"
        );
        // The value is not kept in the record, only its length.
        let records: Vec<String> = std::fs::read_dir(home.join("evidence"))
            .expect("the evidence folder")
            .filter_map(Result::ok)
            .filter(|entry| !earlier.contains(&entry.path()))
            .filter(|entry| entry.path().extension().is_some_and(|e| e == "json"))
            .map(|entry| std::fs::read_to_string(entry.path()).expect("read a record"))
            .collect();
        assert_eq!(
            records.len(),
            5,
            "one record per act that reached the engine"
        );
        assert!(
            records
                .iter()
                .all(|record| !record.contains("written by Motus")),
            "{records:?}"
        );
        println!("evidence records: {}", records.len());
    }

    #[test]
    #[ignore = "a PAID call to Motus's model: needs a network and a MOTUS_HOME that holds a sealed key; run alone in the test VM"]
    fn a_real_objective_writes_a_line_in_motus_own_window() {
        const LINE: &str = "written by a real objective";
        let home = std::path::PathBuf::from(
            std::env::var_os("MOTUS_HOME")
                .expect("MOTUS_HOME names a folder that holds the sealed key"),
        );
        assert!(
            home.join("ai_key.dpapi").is_file(),
            "no sealed key in {}: pipe it to `motus ai key set` first",
            home.display()
        );
        let form = win32::grip::test_support::Window::form().expect("the form fixture");
        let hand = Hand::start().expect("start the in-process Motus engine");
        let mut state = hand.state();
        for _ in 0..40 {
            if state["state"] == "available" {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(500));
            state = hand.state();
        }
        assert_eq!(
            state["state"], "available",
            "the engine never became available: {state}"
        );
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("a runtime");
        let arguments = crate::mcp::ExecuteArgs {
            queue_ms: None,
            job: None,
            urgent: None,
            operator_words: None,
            clipboard_secret: None,
            acquisition: None,
            objective: format!(
                "In the window whose id is {}, make the first edit control (its text is `old`) hold exactly: {LINE}",
                form.window_id()
            ),
            allow_mutations: Some(true),
            browse: None,
            navigate: None,
            max_steps: Some(10),
            timeout_ms: Some(180_000),
            max_tokens: Some(60_000),
            input: None,
            then_agent: None,
            then_objectives: None,
            then_inputs: None,
            agent: None,
            resume_of: None,
            vision_route: None,
        };
        let caller = crate::Caller::local("real-objective-test", None);
        let report = runtime
            .block_on(crate::tools::motus_execute(
                &hand.desktop,
                &caller,
                arguments,
            ))
            .report;
        println!(
            "status {} code {} summary {}",
            report["status"], report["code"], report["summary"]
        );
        println!("agent {} usage {}", report["agent"], report["usage"]);
        for (n, step) in report["steps"].as_array().into_iter().flatten().enumerate() {
            println!(
                "  step {n}: {} {} -> {}",
                step["tool"], step["arguments"], step["code"]
            );
        }
        println!("verification {}", report["verification"]);
        assert_eq!(
            (&report["status"], &report["code"]),
            (&serde_json::json!("completed"), &serde_json::json!("done")),
            "{report}"
        );
        let text = hand
            .control_text(form.window_id(), "[CLASS:Edit; INSTANCE:1]")
            .expect("read the edit back");
        assert_eq!(text.text, LINE, "the edit does not hold the line");
    }

    #[test]
    #[ignore = "moves the real pointer and types on the real keyboard into Notepad; run alone in the test VM, never on a person's desktop"]
    fn hand_moves_the_pointer_clicks_and_types_in_notepad() {
        let home = std::path::PathBuf::from(
            std::env::var_os("MOTUS_HOME")
                .expect("MOTUS_HOME names a scratch folder for this test"),
        );
        std::fs::create_dir_all(&home).expect("create the scratch folder");
        std::fs::write(
            home.join("config.toml"),
            "[activity]
resume_after_seconds = 5
[indicator]
border_pixels = 0
[recording]
enabled = false
",
        )
        .expect("write the test configuration");
        let hand = Hand::start().expect("start the in-process Motus engine");
        let mut state = hand.state();
        for _ in 0..40 {
            if state["state"] == "available" {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(500));
            state = hand.state();
        }
        assert_eq!(
            state["state"], "available",
            "the engine never became available: {state}"
        );
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("a runtime");
        // The pictures go beside this program, so they leave the machine with it.
        let seen = std::env::current_exe()
            .expect("this program")
            .parent()
            .expect("its folder")
            .join("seen");
        let _ = std::fs::create_dir_all(&seen);
        let shot = |name: &str| match runtime.block_on(hand.capture(None, None, Some(1280))) {
            crate::CaptureOutcome::Taken { png, .. } => {
                let file = seen.join(format!("{name}.png"));
                println!(
                    "seen {}: {} bytes, written {}",
                    file.display(),
                    png.len(),
                    std::fs::write(&file, &png).is_ok()
                );
            }
            _ => println!("seen {name}: no picture"),
        };
        let completed = |what: &str, report: &Value| {
            assert_eq!(
                report["status"]
                    .as_str()
                    .map(str::to_ascii_lowercase)
                    .as_deref(),
                Some("completed"),
                "{what}: {report}"
            )
        };

        let mut notepad = std::process::Command::new("notepad.exe")
            .spawn()
            .expect("start Notepad");
        let pid = notepad.id();
        let mut window = None;
        for _ in 0..40 {
            window = win32::window::list_windows().ok().and_then(|all| {
                all.into_iter()
                    .find(|w| w.pid == pid && w.class == "Notepad")
            });
            if window.is_some() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(500));
        }
        let window = window.expect("Notepad's window");
        shot("01-notepad-open");

        // The pointer: moved to the middle of Notepad, and Windows says where it is.
        let (x, y) = (
            window.bounds.x + window.bounds.width / 2,
            window.bounds.y + window.bounds.height / 2,
        );
        completed("move", &runtime.block_on(hand.move_to(x, y, None)));
        let at = win32::input::cursor_pos().expect("the pointer's place");
        assert!(
            (at.0 - x).abs() <= 3 && (at.1 - y).abs() <= 3,
            "the pointer is at {at:?}, asked {x},{y}"
        );
        shot("02-pointer-moved");

        // A click there, then a line typed on the keyboard.
        completed(
            "click",
            &runtime.block_on(hand.click(x, y, Button::Left, None)),
        );
        let line = "Motus typed this line 4217";
        completed("type", &runtime.block_on(hand.type_text(line, None)));
        shot("03-line-typed");

        // Notepad's own edit control holds the line.
        let read = win32::control::control_text(window.id, "[CLASS:Edit; INSTANCE:1]")
            .expect("a selector the reader knows");
        let _ = notepad.kill();
        let _ = notepad.wait();
        assert_eq!(read.map(|t| t.text), Ok(line.to_owned()));
        println!("NOTEPAD HOLDS {line:?}; pointer at {at:?}");
    }

    #[test]
    #[ignore = "moves the real pointer and types on the real keyboard into Edge; run alone in the test VM, never on a person's desktop"]
    fn hand_moves_the_pointer_clicks_and_types_in_a_page_in_edge() {
        let home = std::path::PathBuf::from(
            std::env::var_os("MOTUS_HOME")
                .expect("MOTUS_HOME names a scratch folder for this test"),
        );
        std::fs::create_dir_all(&home).expect("create the scratch folder");
        std::fs::write(
            home.join("config.toml"),
            "[activity]
resume_after_seconds = 5
[indicator]
border_pixels = 0
[recording]
enabled = false
",
        )
        .expect("write the test configuration");
        // One text area over the whole page; what it holds is the page's title.
        let page = home.join("motus-page.html");
        std::fs::write(&page, "<!doctype html><title>motus page empty</title><body style='margin:0'>            <textarea id='t' style='width:100vw;height:100vh;font-size:28px;border:0'></textarea>            <script>t.oninput = () => { document.title = 'held:' + t.value + ':end'; };</script>").expect("write the page");
        let edge = [
            "C:/Program Files (x86)/Microsoft/Edge/Application/msedge.exe",
            "C:/Program Files/Microsoft/Edge/Application/msedge.exe",
        ]
        .into_iter()
        .find(|path| std::path::Path::new(path).exists())
        .expect("Edge on this machine");
        let hand = Hand::start().expect("start the in-process Motus engine");
        let mut state = hand.state();
        for _ in 0..40 {
            if state["state"] == "available" {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(500));
            state = hand.state();
        }
        assert_eq!(
            state["state"], "available",
            "the engine never became available: {state}"
        );
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("a runtime");
        let seen = std::env::current_exe()
            .expect("this program")
            .parent()
            .expect("its folder")
            .join("seen");
        let _ = std::fs::create_dir_all(&seen);
        let shot = |name: &str| match runtime.block_on(hand.capture(None, None, Some(1280))) {
            crate::CaptureOutcome::Taken { png, .. } => {
                let file = seen.join(format!("{name}.png"));
                println!(
                    "seen {}: {} bytes, written {}",
                    file.display(),
                    png.len(),
                    std::fs::write(&file, &png).is_ok()
                );
            }
            _ => println!("seen {name}: no picture"),
        };
        let completed = |what: &str, report: &Value| {
            assert_eq!(
                report["status"]
                    .as_str()
                    .map(str::to_ascii_lowercase)
                    .as_deref(),
                Some("completed"),
                "{what}: {report}"
            )
        };
        // The window of Edge whose title holds a text, waited for.
        let titled = |text: &str| {
            for _ in 0..60 {
                let found = win32::window::list_windows()
                    .ok()
                    .and_then(|all| all.into_iter().find(|w| w.title.contains(text)));
                if found.is_some() {
                    return found;
                }
                std::thread::sleep(std::time::Duration::from_millis(500));
            }
            None
        };

        let mut browser = std::process::Command::new(edge)
            .arg(format!(
                "--user-data-dir={}",
                home.join("edge-profile").display()
            ))
            .args([
                "--no-first-run",
                "--no-default-browser-check",
                "--disable-sync",
                "--new-window",
            ])
            .arg(format!(
                "file:///{}",
                page.display().to_string().replace(r"\", "/")
            ))
            .spawn()
            .expect("start Edge");
        let window = titled("motus page empty");
        if window.is_none() {
            shot("11-edge-not-found");
            let titles: Vec<String> = win32::window::list_windows()
                .unwrap_or_default()
                .into_iter()
                .map(|w| w.title)
                .filter(|t| !t.is_empty())
                .collect();
            let _ = browser.kill();
            let _ = browser.wait();
            panic!("the page's window was not found; windows: {titles:?}");
        }
        let window = window.expect("the page's window");
        shot("11-page-open");

        // A click in the lower half of the window: inside the page, below the browser's own bars.
        let (x, y) = (
            window.bounds.x + window.bounds.width / 2,
            window.bounds.y + window.bounds.height * 2 / 3,
        );
        completed(
            "click",
            &runtime.block_on(hand.click(x, y, Button::Left, None)),
        );
        completed(
            "type",
            &runtime.block_on(hand.type_text("typed in a page 4217", None)),
        );
        let first = titled("held:typed in a page 4217:end").is_some();
        shot("12-line-typed");
        // A shortcut: everything selected, and another line typed over it.
        completed("ctrl+a", &runtime.block_on(hand.key("ctrl+a", None)));
        completed(
            "type",
            &runtime.block_on(hand.type_text("second line", None)),
        );
        let second = titled("held:second line:end").is_some();
        shot("13-typed-over");
        let _ = win32::window::post_close(window.id);
        std::thread::sleep(std::time::Duration::from_millis(1500));
        let _ = browser.kill();
        let _ = browser.wait();
        assert!(first, "the page did not hold the first line");
        assert!(second, "the page did not hold the second line after Ctrl+A");
        println!("PAGE HELD both lines; clicked at {x},{y}");
    }

    #[test]
    #[ignore = "drags with the real pointer and turns the real wheel in Edge; run alone in the test VM, never on a person's desktop"]
    fn hand_moves_the_pointer_drags_and_scrolls_in_a_page_in_edge() {
        let home = std::path::PathBuf::from(
            std::env::var_os("MOTUS_HOME")
                .expect("MOTUS_HOME names a scratch folder for this test"),
        );
        std::fs::create_dir_all(&home).expect("create the scratch folder");
        std::fs::write(home.join("config.toml"), "[activity]\nresume_after_seconds = 5\n[indicator]\nborder_pixels = 0\n[recording]\nenabled = false\n")
            .expect("write the test configuration");
        // A tall page: a box goes where the button is pressed and follows the pointer until the release.
        let page = home.join("motus-drag-page.html");
        std::fs::write(&page, r#"<!doctype html><title>motus drag page empty</title>
<body style='margin:0;height:5000px;user-select:none;background:linear-gradient(#fff,#9cf)'>
<div id='a' style='position:fixed;width:16px;height:16px;background:#c00;display:none'></div>
<div id='b' style='position:fixed;width:60px;height:60px;background:#06c;display:none'></div>
<script>
let from = null, moves = 0;
const put = (el, e) => { el.style.display = 'block'; el.style.left = e.clientX + 'px'; el.style.top = e.clientY + 'px'; };
onmousedown = e => { from = e; moves = 0; put(a, e); put(b, e); };
onmousemove = e => { if (from) { moves++; put(b, e); } };
onmouseup = e => { if (from) { document.title = 'dragged:' + (e.clientX - from.clientX) + ',' + (e.clientY - from.clientY) + ',' + moves + ':end'; from = null; } };
onscroll = () => { document.title = 'scrolled:' + Math.round(scrollY) + ':end'; };
</script>"#).expect("write the page");
        let edge = [
            "C:/Program Files (x86)/Microsoft/Edge/Application/msedge.exe",
            "C:/Program Files/Microsoft/Edge/Application/msedge.exe",
        ]
        .into_iter()
        .find(|path| std::path::Path::new(path).exists())
        .expect("Edge on this machine");
        let hand = Hand::start().expect("start the in-process Motus engine");
        let mut state = hand.state();
        for _ in 0..40 {
            if state["state"] == "available" {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(500));
            state = hand.state();
        }
        assert_eq!(
            state["state"], "available",
            "the engine never became available: {state}"
        );
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("a runtime");
        let seen = std::env::current_exe()
            .expect("this program")
            .parent()
            .expect("its folder")
            .join("seen");
        let _ = std::fs::create_dir_all(&seen);
        let shot = |name: &str| match runtime.block_on(hand.capture(None, None, Some(1280))) {
            crate::CaptureOutcome::Taken { png, .. } => {
                let file = seen.join(format!("{name}.png"));
                println!(
                    "seen {}: {} bytes, written {}",
                    file.display(),
                    png.len(),
                    std::fs::write(&file, &png).is_ok()
                );
            }
            _ => println!("seen {name}: no picture"),
        };
        let completed = |what: &str, report: &Value| {
            assert_eq!(
                report["status"]
                    .as_str()
                    .map(str::to_ascii_lowercase)
                    .as_deref(),
                Some("completed"),
                "{what}: {report}"
            )
        };
        // The window whose title holds a text, waited for; and the numbers the page wrote after it.
        let titled = |text: &str| {
            for _ in 0..60 {
                let found = win32::window::list_windows()
                    .ok()
                    .and_then(|all| all.into_iter().find(|w| w.title.contains(text)));
                if found.is_some() {
                    return found;
                }
                std::thread::sleep(std::time::Duration::from_millis(500));
            }
            None
        };
        let numbers = |title: &str, mark: &str| -> Vec<i32> {
            let rest = title.split(mark).nth(1).unwrap_or("");
            rest.split(":end")
                .next()
                .unwrap_or("")
                .split(',')
                .filter_map(|n| n.trim().parse().ok())
                .collect()
        };

        let mut browser = std::process::Command::new(edge)
            .arg(format!(
                "--user-data-dir={}",
                home.join("edge-profile-drag").display()
            ))
            .args([
                "--no-first-run",
                "--no-default-browser-check",
                "--disable-sync",
                "--new-window",
            ])
            .arg(format!(
                "file:///{}",
                page.display().to_string().replace(r"\", "/")
            ))
            .spawn()
            .expect("start Edge");
        let Some(window) = titled("motus drag page empty") else {
            shot("21-edge-not-found");
            let _ = browser.kill();
            let _ = browser.wait();
            panic!("the page's window was not found");
        };
        shot("21-page-open");

        // A drag of 200 pixels to the right, in the lower half of the window (inside the page).
        let (x, y) = (
            window.bounds.x + window.bounds.width / 4,
            window.bounds.y + window.bounds.height * 2 / 3,
        );
        completed(
            "drag",
            &runtime.block_on(hand.drag((x, y), (x + 200, y), Button::Left, None)),
        );
        let dragged = titled("dragged:").map(|w| numbers(&w.title, "dragged:"));
        shot("22-dragged");
        // The wheel, three notches down, over the page.
        completed("scroll", &runtime.block_on(hand.scroll(x, y, 0, -3, None)));
        let scrolled = titled("scrolled:").map(|w| numbers(&w.title, "scrolled:"));
        shot("23-scrolled");
        let _ = win32::window::post_close(window.id);
        std::thread::sleep(std::time::Duration::from_millis(1500));
        let _ = browser.kill();
        let _ = browser.wait();
        println!(
            "PAGE SAW dragged {dragged:?} (dx, dy, moves) scrolled {scrolled:?}; from {x},{y}"
        );
        let dragged = dragged.expect("the page saw a press and a release");
        assert!(
            dragged.len() == 3
                && (150..=250).contains(&dragged[0])
                && dragged[1].abs() <= 10
                && dragged[2] > 0,
            "the drag the page saw: {dragged:?}"
        );
        let scrolled = scrolled.expect("the page scrolled");
        assert!(
            scrolled.first().is_some_and(|y| *y > 0),
            "how far the page scrolled: {scrolled:?}"
        );
    }

    #[test]
    #[ignore = "moves the real pointer and types on the real keyboard into Edge; run alone in the test VM, never on a person's desktop"]
    fn hand_moves_the_pointer_to_fields_found_by_name_in_a_page_in_edge() {
        let home = std::path::PathBuf::from(
            std::env::var_os("MOTUS_HOME")
                .expect("MOTUS_HOME names a scratch folder for this test"),
        );
        std::fs::create_dir_all(&home).expect("create the scratch folder");
        std::fs::write(home.join("config.toml"), "[activity]\nresume_after_seconds = 5\n[indicator]\nborder_pixels = 0\n[recording]\nenabled = false\n")
            .expect("write the test configuration");
        let page = home.join("motus-form-page.html");
        std::fs::write(&page, r#"<!doctype html><title>motus form page empty</title>
<body style='margin:0;font:20px sans-serif'>
<input id='c' aria-label='Ciudad' style='position:absolute;left:260px;top:330px;width:220px;font-size:20px'>
<input id='n' aria-label='Nombre' style='position:absolute;left:40px;top:70px;width:220px;font-size:20px'>
<button id='g' style='position:absolute;left:150px;top:470px;font-size:20px'>Guardar</button>
<script>
let saved = 'open';
const say = () => { document.title = 'form:' + n.value + '|' + c.value + '|' + saved + ':end'; };
n.oninput = say; c.oninput = say; g.onclick = () => { saved = 'saved'; say(); };
</script>"#).expect("write the page");
        let edge = [
            "C:/Program Files (x86)/Microsoft/Edge/Application/msedge.exe",
            "C:/Program Files/Microsoft/Edge/Application/msedge.exe",
        ]
        .into_iter()
        .find(|path| std::path::Path::new(path).exists())
        .expect("Edge on this machine");
        let hand = Hand::start().expect("start the in-process Motus engine");
        let mut state = hand.state();
        for _ in 0..40 {
            if state["state"] == "available" {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(500));
            state = hand.state();
        }
        assert_eq!(
            state["state"], "available",
            "the engine never became available: {state}"
        );
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("a runtime");
        let seen = std::env::current_exe()
            .expect("this program")
            .parent()
            .expect("its folder")
            .join("seen");
        let _ = std::fs::create_dir_all(&seen);
        let shot = |name: &str| match runtime.block_on(hand.capture(None, None, Some(1280))) {
            crate::CaptureOutcome::Taken { png, .. } => {
                let file = seen.join(format!("{name}.png"));
                println!(
                    "seen {}: {} bytes, written {}",
                    file.display(),
                    png.len(),
                    std::fs::write(&file, &png).is_ok()
                );
            }
            _ => println!("seen {name}: no picture"),
        };
        let completed = |what: &str, report: &Value| {
            assert_eq!(
                report["status"]
                    .as_str()
                    .map(str::to_ascii_lowercase)
                    .as_deref(),
                Some("completed"),
                "{what}: {report}"
            )
        };
        let titled = |text: &str| {
            for _ in 0..60 {
                let found = win32::window::list_windows()
                    .ok()
                    .and_then(|all| all.into_iter().find(|w| w.title.contains(text)));
                if found.is_some() {
                    return found;
                }
                std::thread::sleep(std::time::Duration::from_millis(500));
            }
            None
        };

        let mut browser = std::process::Command::new(edge)
            .arg(format!(
                "--user-data-dir={}",
                home.join("edge-profile-form").display()
            ))
            .args([
                "--no-first-run",
                "--no-default-browser-check",
                "--disable-sync",
                "--new-window",
            ])
            .arg(format!(
                "file:///{}",
                page.display().to_string().replace(r"\", "/")
            ))
            .spawn()
            .expect("start Edge");
        let Some(window) = titled("motus form page empty") else {
            shot("31-edge-not-found");
            let _ = browser.kill();
            let _ = browser.wait();
            panic!("the page's window was not found");
        };
        shot("31-form-open");

        // The middle of the element of a kind with a name, as the window's reader gives it; waited
        // for, since a browser gives its page's elements only after the first reader asked.
        let mut listed = Vec::new();
        let mut middle_of = |kind: &str, name: &str| -> Option<(i32, i32)> {
            for _ in 0..30 {
                let elements = win32::uia::windowless_elements(window.id)
                    .map(|e| e.elements)
                    .unwrap_or_default();
                let found = elements
                    .iter()
                    .find(|e| e.kind == kind && e.name == name && !e.offscreen)
                    .and_then(|e| e.position);
                listed = elements
                    .iter()
                    .filter(|e| !e.name.is_empty())
                    .map(|e| format!("{}:{}", e.kind, e.name))
                    .collect();
                if let Some([l, t, r, b]) = found {
                    return Some(((l + r) / 2, (t + b) / 2));
                }
                std::thread::sleep(std::time::Duration::from_millis(500));
            }
            None
        };
        let places = [
            ("edit", "Ciudad"),
            ("edit", "Nombre"),
            ("button", "Guardar"),
        ]
        .map(|(kind, name)| (name, middle_of(kind, name)));
        println!("FOUND BY NAME {places:?}");
        if places.iter().any(|(_, at)| at.is_none()) {
            let _ = browser.kill();
            let _ = browser.wait();
            panic!("an element was not found by its name; the reader listed {listed:?}");
        }
        let at = |name: &str| {
            places
                .iter()
                .find(|(n, _)| *n == name)
                .and_then(|(_, at)| *at)
                .expect("found above")
        };

        let (x, y) = at("Ciudad");
        completed(
            "click Ciudad",
            &runtime.block_on(hand.click(x, y, Button::Left, None)),
        );
        completed("type", &runtime.block_on(hand.type_text("Lisboa", None)));
        let (x, y) = at("Nombre");
        completed(
            "click Nombre",
            &runtime.block_on(hand.click(x, y, Button::Left, None)),
        );
        completed("type", &runtime.block_on(hand.type_text("Ana", None)));
        shot("32-fields-typed");
        let (x, y) = at("Guardar");
        completed(
            "click Guardar",
            &runtime.block_on(hand.click(x, y, Button::Left, None)),
        );
        let held = titled("form:Ana|Lisboa|saved:end").is_some();
        shot("33-saved");
        let title = win32::window::window_info(window.id)
            .map(|w| w.title)
            .unwrap_or_default();
        let _ = win32::window::post_close(window.id);
        std::thread::sleep(std::time::Duration::from_millis(1500));
        let _ = browser.kill();
        let _ = browser.wait();
        assert!(held, "the form holds {title:?}");
        println!("FORM HELD {title:?}");
    }

    /// In a test VM whose MOTUS_HOME holds no key: asks the host for it through the VM's guestinfo.
    /// The guest publishes a public key made here; the host answers with the key encrypted to it;
    /// it is decrypted in memory and written sealed for this user. Only the ciphertext crosses.
    fn key_from_the_host(home: &std::path::Path) {
        use std::io::Write;
        const SCRIPT: &str = r#"
Add-Type -AssemblyName System.Security
$tools = 'C:\Program Files\VMware\VMware Tools\vmtoolsd.exe'
function Reach($h, $p) { $c = New-Object Net.Sockets.TcpClient; try { $c.ConnectAsync($h, $p).Wait(3000) -and $c.Connected } catch { $false } finally { $c.Close() } }
function Put($name, $value) { & $tools --cmd "info-set guestinfo.$name $value" 2>&1 | Out-Null }
function Get($name) { (& $tools --cmd "info-get guestinfo.$name" 2>$null | Out-String).Trim() }
$proxy = [Uri]$env:MOTUS_AI_PROXY
Write-Output "KEY reach: proxy $($proxy.Host):$($proxy.Port) $(Reach $proxy.Host $proxy.Port); internet 1.1.1.1:443 direct $(Reach '1.1.1.1' 443); host file sharing :445 $(Reach $proxy.Host 445); host RDP :3389 $(Reach $proxy.Host 3389)"
$named = try { [Net.Dns]::GetHostAddresses('ai.inovacc.dev').Count -gt 0 } catch { $false }
Write-Output "KEY reach: a name resolved by DNS $named"
$rsa = New-Object System.Security.Cryptography.RSACryptoServiceProvider 2048
$pub = [Convert]::ToBase64String([Text.Encoding]::UTF8.GetBytes($rsa.ToXmlString($false)))
$pieces = [int][Math]::Ceiling($pub.Length / 100)
for ($i = 0; $i -lt $pieces; $i++) { Put "motus_pub_$i" $pub.Substring($i * 100, [Math]::Min(100, $pub.Length - $i * 100)) }
Put 'motus_pub_n' "$pieces"
Write-Output "KEY public half published in $pieces pieces, $($pub.Length) characters"
$count = 0
for ($i = 0; $i -lt 50 -and $count -lt 1; $i++) { Start-Sleep -Seconds 2; $count = [int]('0' + ((Get 'motus_aik_n') -replace '\D', '')) }
if ($count -lt 1) { Write-Output 'KEY no answer from the host'; exit 3 }
$enc = -join (0..($count - 1) | ForEach-Object { Get "motus_aik_$_" })
$plain = $rsa.Decrypt([Convert]::FromBase64String($enc), $true)
$sealed = [Security.Cryptography.ProtectedData]::Protect($plain, [Text.Encoding]::ASCII.GetBytes($env:MOTUS_KEY_ENTROPY), 'CurrentUser')
[Array]::Clear($plain, 0, $plain.Length)
[IO.File]::WriteAllBytes($env:MOTUS_KEY_OUT, $sealed)
Put 'motus_aik_n' '0'
0..($count - 1) | ForEach-Object { Put "motus_aik_$_" '-' }
Write-Output "KEY sealed for this user, $($sealed.Length) bytes"

"#;
        let child = std::process::Command::new("powershell.exe")
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-ExecutionPolicy",
                "Bypass",
                "-Command",
                "-",
            ])
            .env("MOTUS_KEY_OUT", home.join("ai_key.dpapi"))
            .env(
                "MOTUS_KEY_ENTROPY",
                std::str::from_utf8(crate::app::AI_KEY_ENTROPY).expect("the seal's words are text"),
            )
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn();
        let Ok(mut child) = child else {
            println!("KEY PowerShell did not start");
            return;
        };
        if let Some(mut stdin) = child.stdin.take() {
            let _ = stdin.write_all(SCRIPT.as_bytes());
        }
        match child.wait_with_output() {
            Ok(out) => {
                for line in String::from_utf8_lossy(&out.stdout)
                    .lines()
                    .filter(|line| line.starts_with("KEY "))
                {
                    println!("{line}");
                }
                let errors: String = String::from_utf8_lossy(&out.stderr)
                    .chars()
                    .take(400)
                    .collect();
                if !errors.trim().is_empty() {
                    println!("KEY errors: {errors}");
                }
            }
            Err(error) => println!("KEY the wait failed: {error}"),
        }
    }

    #[test]
    #[ignore = "a PAID call to Motus's model that moves the real pointer: needs a network and a MOTUS_HOME that holds a sealed key; run alone in the test VM"]
    fn a_real_objective_clicks_and_types_a_line_in_notepad() {
        const LINE: &str = "typed by Motus for a real objective";
        let home = std::path::PathBuf::from(
            std::env::var_os("MOTUS_HOME")
                .expect("MOTUS_HOME names a folder that holds the sealed key"),
        );
        std::fs::create_dir_all(&home).expect("create the folder");
        if !home.join("ai_key.dpapi").is_file() {
            key_from_the_host(&home);
        }
        assert!(
            home.join("ai_key.dpapi").is_file(),
            "no sealed key in {}: pipe it to `motus ai key set` first",
            home.display()
        );
        let hand = Hand::start().expect("start the in-process Motus engine");
        let mut state = hand.state();
        for _ in 0..40 {
            if state["state"] == "available" {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(500));
            state = hand.state();
        }
        assert_eq!(
            state["state"], "available",
            "the engine never became available: {state}"
        );
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("a runtime");
        let seen = std::env::current_exe()
            .expect("this program")
            .parent()
            .expect("its folder")
            .join("seen");
        let _ = std::fs::create_dir_all(&seen);
        let shot = |name: &str| match runtime.block_on(hand.capture(None, None, Some(1280))) {
            crate::CaptureOutcome::Taken { png, .. } => {
                let file = seen.join(format!("{name}.png"));
                println!(
                    "seen {}: {} bytes, written {}",
                    file.display(),
                    png.len(),
                    std::fs::write(&file, &png).is_ok()
                );
            }
            _ => println!("seen {name}: no picture"),
        };
        let mut notepad = std::process::Command::new("notepad.exe")
            .spawn()
            .expect("start Notepad");
        let pid = notepad.id();
        let mut window = None;
        for _ in 0..40 {
            window = win32::window::list_windows().ok().and_then(|all| {
                all.into_iter()
                    .find(|w| w.pid == pid && w.class == "Notepad")
            });
            if window.is_some() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(500));
        }
        let window = window.expect("Notepad's window");
        let _ = runtime.block_on(hand.move_to(5, 5, None));
        shot("51-before-the-objective");
        let arguments = crate::mcp::ExecuteArgs {
            queue_ms: None,
            job: None,
            urgent: None,
            operator_words: None,
            clipboard_secret: None,
            acquisition: None,
            objective: format!(
                "Notepad is open and empty. Click in its text area with the pointer and type exactly this line with the keyboard: {LINE}"
            ),
            allow_mutations: Some(true),
            browse: None,
            navigate: None,
            max_steps: Some(10),
            timeout_ms: Some(180_000),
            max_tokens: Some(60_000),
            input: None,
            then_agent: None,
            then_objectives: None,
            then_inputs: None,
            agent: None,
            resume_of: None,
            vision_route: None,
        };
        let caller = crate::Caller::local("real-objective-notepad-test", None);
        let report = runtime
            .block_on(crate::tools::motus_execute(
                &hand.desktop,
                &caller,
                arguments,
            ))
            .report;
        shot("52-after-the-objective");
        println!(
            "REAL status {} code {} summary {}",
            report["status"], report["code"], report["summary"]
        );
        println!("REAL agent {} usage {}", report["agent"], report["usage"]);
        for (n, step) in report["steps"].as_array().into_iter().flatten().enumerate() {
            println!(
                "  REAL step {n}: {} {} -> {}",
                step["tool"], step["arguments"], step["code"]
            );
        }
        println!("REAL verification {}", report["verification"]);
        let read = win32::control::control_text(window.id, "[CLASS:Edit; INSTANCE:1]")
            .expect("a selector the reader knows");
        let _ = notepad.kill();
        let _ = notepad.wait();
        assert_eq!(
            (&report["status"], &report["code"]),
            (&json!("completed"), &json!("done")),
            "{report}"
        );
        assert_eq!(read.map(|t| t.text), Ok(LINE.to_owned()));
        let used: Vec<&str> = report["steps"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|step| step["tool"].as_str())
            .collect();
        println!("REAL NOTEPAD HOLDS {LINE:?}; tools the model chose: {used:?}");
    }

    #[test]
    #[ignore = "a PAID call to Motus's model that moves the real pointer in Edge: needs a way to the model and a key (asked from the host when MOTUS_HOME holds none); run alone in the test VM"]
    fn a_real_objective_fills_a_form_in_a_page_in_edge() {
        let home = std::path::PathBuf::from(
            std::env::var_os("MOTUS_HOME").expect("MOTUS_HOME names a folder for this test"),
        );
        std::fs::create_dir_all(&home).expect("create the folder");
        if !home.join("ai_key.dpapi").is_file() {
            key_from_the_host(&home);
        }
        assert!(
            home.join("ai_key.dpapi").is_file(),
            "no sealed key in {}",
            home.display()
        );
        let page = home.join("motus-real-form-page.html");
        std::fs::write(&page, r#"<!doctype html><title>motus form page empty</title>
<body style='margin:0;font:20px sans-serif'>
<input id='c' aria-label='Ciudad' style='position:absolute;left:260px;top:330px;width:220px;font-size:20px'>
<input id='n' aria-label='Nombre' style='position:absolute;left:40px;top:70px;width:220px;font-size:20px'>
<button id='g' style='position:absolute;left:150px;top:470px;font-size:20px'>Guardar</button>
<script>
let saved = 'open';
const say = () => { document.title = 'form:' + n.value + '|' + c.value + '|' + saved + ':end'; };
n.oninput = say; c.oninput = say; g.onclick = () => { saved = 'saved'; say(); };
</script>"#).expect("write the page");
        let edge = [
            "C:/Program Files (x86)/Microsoft/Edge/Application/msedge.exe",
            "C:/Program Files/Microsoft/Edge/Application/msedge.exe",
        ]
        .into_iter()
        .find(|path| std::path::Path::new(path).exists())
        .expect("Edge on this machine");
        let hand = Hand::start().expect("start the in-process Motus engine");
        let mut state = hand.state();
        for _ in 0..40 {
            if state["state"] == "available" {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(500));
            state = hand.state();
        }
        assert_eq!(
            state["state"], "available",
            "the engine never became available: {state}"
        );
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("a runtime");
        let seen = std::env::current_exe()
            .expect("this program")
            .parent()
            .expect("its folder")
            .join("seen");
        let _ = std::fs::create_dir_all(&seen);
        let shot = |name: &str| match runtime.block_on(hand.capture(None, None, Some(1280))) {
            crate::CaptureOutcome::Taken { png, .. } => {
                let file = seen.join(format!("{name}.png"));
                println!(
                    "seen {}: {} bytes, written {}",
                    file.display(),
                    png.len(),
                    std::fs::write(&file, &png).is_ok()
                );
            }
            _ => println!("seen {name}: no picture"),
        };
        let titled = |text: &str, tries: u32| {
            for _ in 0..tries {
                let found = win32::window::list_windows()
                    .ok()
                    .and_then(|all| all.into_iter().find(|w| w.title.contains(text)));
                if found.is_some() {
                    return found;
                }
                std::thread::sleep(std::time::Duration::from_millis(500));
            }
            None
        };
        let mut browser = std::process::Command::new(edge)
            .arg(format!(
                "--user-data-dir={}",
                home.join("edge-profile-real-form").display()
            ))
            .args([
                "--no-first-run",
                "--no-default-browser-check",
                "--disable-sync",
                "--new-window",
            ])
            .arg(format!(
                "file:///{}",
                page.display().to_string().replace(r"\", "/")
            ))
            .spawn()
            .expect("start Edge");
        titled("motus form page empty", 60).expect("Edge's window with the page");
        std::thread::sleep(std::time::Duration::from_secs(2));
        let _ = runtime.block_on(hand.move_to(5, 5, None));
        shot("61-before-the-objective-form");
        let arguments = crate::mcp::ExecuteArgs {
            queue_ms: None,
            job: None,
            urgent: None,
            operator_words: None,
            clipboard_secret: None,
            acquisition: None,
            objective: "Microsoft Edge shows a page with a small form. Type Ana in the field named Nombre and Lisboa in the field named Ciudad, then press the button Guardar. Use the pointer and the keyboard.".to_owned(),
            allow_mutations: Some(true),
            browse: None,
navigate: None,
            max_steps: Some(16),
            timeout_ms: Some(200_000),
            max_tokens: Some(200_000),
            input: None,
            then_agent: None,
            then_objectives: None,
            then_inputs: None,
            agent: None,
            resume_of: None,
            vision_route: None,
        };
        let caller = crate::Caller::local("real-objective-form-test", None);
        let report = runtime
            .block_on(crate::tools::motus_execute(
                &hand.desktop,
                &caller,
                arguments,
            ))
            .report;
        shot("62-after-the-objective-form");
        println!(
            "REAL status {} code {} summary {}",
            report["status"], report["code"], report["summary"]
        );
        println!("REAL usage {}", report["usage"]);
        for (n, step) in report["steps"].as_array().into_iter().flatten().enumerate() {
            let arguments: String = step["arguments"].to_string().chars().take(160).collect();
            println!(
                "  REAL step {n}: {} {arguments} -> {}",
                step["tool"], step["code"]
            );
        }
        let used: Vec<&str> = report["steps"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|step| step["tool"].as_str())
            .collect();
        let held = titled("form:", 6).map(|w| w.title);
        println!("REAL PAGE TITLE {held:?}; tools the model chose: {used:?}");
        let _ = browser.kill();
        let _ = browser.wait();
        assert!(
            held.as_deref()
                .is_some_and(|title| title.contains("form:Ana|Lisboa|saved:end")),
            "the page holds {held:?}; the report: {} {}",
            report["status"],
            report["code"]
        );
    }

    #[test]
    #[ignore = "Motus types on the real keyboard into Notepad through a chain of agents; run alone in the test VM, never on a person's desktop"]
    fn a_chain_of_agents_and_an_agent_run_type_in_notepad_with_a_stand_in_model() {
        let home = std::path::PathBuf::from(
            std::env::var_os("MOTUS_HOME")
                .expect("MOTUS_HOME names a scratch folder for this test"),
        );
        std::fs::create_dir_all(home.join("agents")).expect("create the scratch folder");
        std::fs::write(home.join("config.toml"), "[activity]\nresume_after_seconds = 5\n[indicator]\nborder_pixels = 0\n[recording]\nenabled = false\n")
            .expect("write the test configuration");
        // An agent a person defined: the desktop's tools and the one that starts another agent.
        std::fs::write(home.join("agents").join("lead.toml"), "name = \"lead\"\nversion = 1\nmission = \"Write, and hand a part to another agent.\"\ntools = [\"windows_list\", \"windows_inspect\", \"control_click\", \"keyboard_press_keys\", \"keyboard_type_text\", \"agent_run\"]\n")
            .expect("write the agent");
        // A key of the right shape, made here: no call leaves this process (the stand-in answers).
        let quiet: crate::Lines = Arc::new(|_: &str| {});
        let made = format!("aik_{}", "0123456789abcdef".repeat(4));
        assert_eq!(
            crate::app::ai_key_set(&quiet, &mut made.as_bytes()).ok(),
            Some(0),
            "the made-up key was not stored"
        );

        // The stand-in: which objective a conversation is for is the marker in what it was asked;
        // the step is how many tool reports it holds. Each objective adds its own piece to Notepad.
        let done: Arc<std::sync::Mutex<Vec<&'static str>>> =
            Arc::new(std::sync::Mutex::new(Vec::new()));
        let asked: Arc<std::sync::Mutex<Vec<String>>> = Arc::new(std::sync::Mutex::new(Vec::new()));
        let (done_in, asked_in) = (Arc::clone(&done), Arc::clone(&asked));
        *crate::tools::stand_in_model() = Some(Arc::new(move |id: &str, messages: &[Value]| {
            let said: String = messages
                .iter()
                .filter(|m| m["role"] == "user" || m["role"] == "system")
                .filter_map(|m| m["content"].as_str())
                .collect::<Vec<_>>()
                .join("\n");
            let mut done = done_in.lock().expect("done");
            let marker = ["PIECE-THREE", "PIECE-TWO", "PIECE-ONE"]
                .into_iter()
                .find(|m| said.contains(m) && !done.contains(m))
                .unwrap_or("none");
            let reports: Vec<Value> = messages
                .iter()
                .filter(|m| m["role"] == "tool")
                .filter_map(|m| serde_json::from_str(m["content"].as_str()?).ok())
                .collect();
            let last = reports.last().cloned().unwrap_or(Value::Null);
            let window = reports
                .iter()
                .find_map(|r| {
                    r["windows"]
                        .as_array()?
                        .iter()
                        .find(|w| w["class"] == "Notepad")?["id"]
                        .as_i64()
                })
                .unwrap_or(0);
            let edit = "[CLASS:Edit; INSTANCE:1]";
            let (piece, whole, summary) = match marker {
                "PIECE-ONE" => ("uno", "uno-tres", r#"{"typed":"uno-tres"}"#),
                "PIECE-THREE" => ("-tres", "uno-tres", "the second piece is added"),
                _ => ("-dos", "uno-tres-dos", "the last piece is added"),
            };
            let finish = json!({ "summary": summary, "checks": [{ "window_id": window, "selector": edit, "field": "text", "equals": whole }] });
            let ok = last["status"] != "refused" && last["status"] != "failed";
            let (name, arguments) = match (marker, reports.len()) {
                ("none", _) => (
                    "give_up",
                    json!({ "reason": "no piece is asked in this conversation" }),
                ),
                (_, _) if !ok => (
                    "give_up",
                    json!({ "reason": format!("the step before did not complete: {}", last.to_string().chars().take(300).collect::<String>()) }),
                ),
                (_, 0) => ("windows_list", json!({ "title_contains": "Notepad" })),
                (_, 1) => ("windows_inspect", json!({ "window": window })),
                (_, 2) => (
                    "control_click",
                    json!({ "window_id": window, "selector": edit }),
                ),
                (_, 3) => ("keyboard_press_keys", json!({ "keys": "ctrl+end" })),
                (_, 4) => ("keyboard_type_text", json!({ "text": piece })),
                ("PIECE-ONE", 5) => (
                    "agent_run",
                    json!({ "agent": "desktop", "objective": "PIECE-THREE: add the second piece to Notepad." }),
                ),
                _ => {
                    done.push(marker);
                    ("finish", finish)
                }
            };
            asked_in
                .lock()
                .expect("asked")
                .push(format!("{marker} {name}"));
            crate::ai::Answer {
                text: None,
                message: json!({ "role": "assistant", "content": null }),
                tool_calls: vec![crate::ai::ToolCall {
                    id: format!("{id}-{}", reports.len()),
                    name: name.to_owned(),
                    arguments,
                }],
                finish_reason: "tool_calls".into(),
                input_tokens: 0,
                output_tokens: 0,
                cached_tokens: None,
                bytes_out: 0,
                bytes_in: 0,
                model: Some("stand-in (no model)".into()),
                route: None,
            }
        }));

        let hand = Hand::start().expect("start the in-process Motus engine");
        let mut state = hand.state();
        for _ in 0..40 {
            if state["state"] == "available" {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(500));
            state = hand.state();
        }
        assert_eq!(
            state["state"], "available",
            "the engine never became available: {state}"
        );
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("a runtime");
        let seen = std::env::current_exe()
            .expect("this program")
            .parent()
            .expect("its folder")
            .join("seen");
        let _ = std::fs::create_dir_all(&seen);
        let shot = |name: &str| match runtime.block_on(hand.capture(None, None, Some(1280))) {
            crate::CaptureOutcome::Taken { png, .. } => {
                let file = seen.join(format!("{name}.png"));
                println!(
                    "seen {}: {} bytes, written {}",
                    file.display(),
                    png.len(),
                    std::fs::write(&file, &png).is_ok()
                );
            }
            _ => println!("seen {name}: no picture"),
        };
        let mut notepad = std::process::Command::new("notepad.exe")
            .spawn()
            .expect("start Notepad");
        let pid = notepad.id();
        let mut window = None;
        for _ in 0..40 {
            window = win32::window::list_windows().ok().and_then(|all| {
                all.into_iter()
                    .find(|w| w.pid == pid && w.class == "Notepad")
            });
            if window.is_some() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(500));
        }
        let window = window.expect("Notepad's window");
        shot("81-before-the-chain");
        let arguments = crate::mcp::ExecuteArgs {
            queue_ms: None,
            job: None,
            urgent: None,
            operator_words: None,
            clipboard_secret: None,
            acquisition: None,
            objective:
                "PIECE-ONE: write the first piece in Notepad and hand the second to another agent."
                    .to_owned(),
            allow_mutations: Some(true),
            browse: None,
            navigate: None,
            max_steps: Some(12),
            timeout_ms: Some(200_000),
            max_tokens: Some(50_000),
            input: None,
            then_agent: Some("desktop".to_owned()),
            then_objectives: Some(vec!["PIECE-TWO: add the last piece to Notepad.".to_owned()]),
            then_inputs: None,
            agent: Some("lead".to_owned()),
            resume_of: None,
            vision_route: None,
        };
        let caller = crate::Caller::local("chain-test", None);
        let report = runtime
            .block_on(crate::tools::motus_execute(
                &hand.desktop,
                &caller,
                arguments,
            ))
            .report;
        shot("82-after-the-chain");
        *crate::tools::stand_in_model() = None;
        let line = |report: &Value| {
            format!(
                "{} {} agent {} summary {}",
                report["status"], report["code"], report["agent"]["agent"], report["summary"]
            )
        };
        println!("CHAIN first: {}", line(&report));
        for (n, step) in report["steps"].as_array().into_iter().flatten().enumerate() {
            println!(
                "  CHAIN first step {n}: {} -> {}",
                step["tool"], step["code"]
            );
        }
        println!("CHAIN then: {}", line(&report["then"]));
        println!(
            "CHAIN asked of the stand-in: {:?}",
            asked.lock().expect("asked")
        );
        let read = win32::control::control_text(window.id, "[CLASS:Edit; INSTANCE:1]")
            .expect("a selector the reader knows")
            .map(|t| t.text);
        println!("CHAIN NOTEPAD HOLDS {read:?}");
        let _ = notepad.kill();
        let _ = notepad.wait();
        assert_eq!(
            (&report["status"], &report["code"]),
            (&json!("completed"), &json!("done")),
            "{report}"
        );
        assert_eq!(
            (&report["then"]["status"], &report["then"]["code"]),
            (&json!("completed"), &json!("done")),
            "{}",
            report["then"]
        );
        assert_eq!(read, Ok("uno-tres-dos".to_owned()));
    }

    #[test]
    #[ignore = "Motus moves the real pointer and draws its border; run alone in the test VM, never on a person's desktop"]
    fn the_border_is_up_before_an_act_and_stays_a_moment_after_it() {
        let home = std::path::PathBuf::from(
            std::env::var_os("MOTUS_HOME")
                .expect("MOTUS_HOME names a scratch folder for this test"),
        );
        std::fs::create_dir_all(&home).expect("create the scratch folder");
        // The border as a person has it: its thickness, its lead are the defaults; the linger is short.
        std::fs::write(
            home.join("config.toml"),
            "[activity]
resume_after_seconds = 5
[recording]
enabled = false
[indicator]
border_linger_ms = 1500
",
        )
        .expect("write the test configuration");
        let hand = Hand::start().expect("start the in-process Motus engine");
        let mut state = hand.state();
        for _ in 0..40 {
            if state["state"] == "available" {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(500));
            state = hand.state();
        }
        assert_eq!(
            state["state"], "available",
            "the engine never became available: {state}"
        );
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("a runtime");
        let shown = || {
            win32::window::find_by_class("MotusActionBorder").is_some_and(win32::window::is_shown)
        };
        let timed = |x: i32, y: i32| {
            let at = std::time::Instant::now();
            let report = runtime.block_on(hand.move_to(x, y, None));
            (at.elapsed().as_millis(), report["status"].clone(), shown())
        };
        let before = shown();
        let first = timed(200, 200);
        let second = timed(320, 260);
        std::thread::sleep(std::time::Duration::from_millis(200));
        let soon = shown();
        std::thread::sleep(std::time::Duration::from_millis(1800));
        let later = shown();
        let third = timed(260, 320);
        println!(
            "BORDER before {before}; first act {first:?}; second act at once {second:?}; shown 200 ms after {soon}; shown 2000 ms after {later}; an act after that {third:?}"
        );
        // An operation holds the border between its acts, however long it thinks between them,
        // and lets it go a linger after its end.
        std::thread::sleep(std::time::Duration::from_millis(2000));
        let held = hand.desktop.hold_border();
        let fourth = timed(200, 260);
        // A capture in the middle of the operation does not put the border out (2026-12-18).
        let taken = runtime.block_on(hand.capture(None, None, Some(200)));
        assert!(matches!(taken, crate::CaptureOutcome::Taken { .. }));
        std::thread::sleep(std::time::Duration::from_millis(2500));
        let thinking = shown();
        let fifth = timed(260, 200);
        drop(held);
        std::thread::sleep(std::time::Duration::from_millis(200));
        let ending = shown();
        std::thread::sleep(std::time::Duration::from_millis(1800));
        let ended = shown();
        println!(
            "HOLD act {fourth:?}; shown 2500 ms later {thinking}; next act {fifth:?}; shown 200 ms after the end {ending}; 2000 ms after {ended}"
        );
        assert!(
            fourth.2 && thinking && fifth.2 && ending && !ended,
            "{fourth:?} {thinking} {fifth:?} {ending} {ended}"
        );
        assert!(
            fifth.0 + 400 < fourth.0,
            "the held border made the next act wait again: {fifth:?} after {fourth:?}"
        );
        assert!(
            !before && !later,
            "the border is hidden when nothing runs: before {before}, later {later}"
        );
        assert!(first.1 == "completed" && second.1 == "completed" && third.1 == "completed");
        // An act that finds no border waits the lead; one that finds it up does not.
        assert!(first.0 >= 500 && third.0 >= 500, "{first:?} {third:?}");
        assert!(
            second.0 + 400 < first.0,
            "the second act waited again: {second:?} after {first:?}"
        );
        // It stays after the act.
        assert!(first.2 && second.2 && soon, "{first:?} {second:?} {soon}");
    }

    /// A stand-in for the model for a form in a page: it asks `set_text` on the two fields by
    /// their selectors, `press` on the button, and finishes with a check on each field.
    struct FillsForm {
        turn: std::sync::Mutex<u32>,
        window: std::sync::Mutex<i64>,
    }

    impl crate::agent::Model for FillsForm {
        async fn ask(
            &self,
            id: String,
            messages: Vec<Value>,
            _: Vec<Value>,
        ) -> Result<crate::ai::Answer, crate::ai::AiError> {
            let last: Value = messages
                .iter()
                .rev()
                .find(|m| m["role"] == "tool")
                .and_then(|m| m["content"].as_str())
                .and_then(|text| serde_json::from_str(text).ok())
                .unwrap_or(Value::Null);
            let mut turn = self.turn.lock().expect("turn");
            let mut window = self.window.lock().expect("window");
            let give_up = |why: String| ("give_up", json!({ "reason": why }));
            let went = last["status"] != "refused" && last["status"] != "failed";
            let act = |window: i64, selector: &str, action: &str, value: Option<&str>| {
                let mut call =
                    json!({ "window_id": window, "selector": selector, "action": action });
                if let Some(value) = value {
                    call["value"] = json!(value);
                }
                ("windows_control_act", call)
            };
            let (name, arguments) = match *turn {
                0 => ("windows_list", json!({})),
                1 => match last["windows"]
                    .as_array()
                    .and_then(|w| {
                        w.iter().find(|w| {
                            w["title"]
                                .as_str()
                                .is_some_and(|t| t.contains("motus form page"))
                        })
                    })
                    .and_then(|w| w["id"].as_i64())
                {
                    Some(found) => {
                        *window = found;
                        ("windows_inspect", json!({ "window": found }))
                    }
                    None => give_up("no window with the page in the list".to_owned()),
                },
                // It reads the window between its acts, as the real model did (run s138).
                2 | 7 if went => ("screen_text", json!({ "window": *window })),
                3 if went => act(
                    *window,
                    "[ELEMENT:edit; NAME:Nombre]",
                    "set_text",
                    Some("Ana"),
                ),
                4 | 6 | 9 if went => ("windows_inspect", json!({ "window": *window })),
                5 if went => act(
                    *window,
                    "[ELEMENT:edit; NAME:Ciudad]",
                    "set_text",
                    Some("Lisboa"),
                ),
                8 if went => act(*window, "[ELEMENT:button; NAME:Guardar]", "press", None),
                10 if went => (
                    "finish",
                    json!({ "summary": "the form is filled and saved", "checks": [
                    { "window_id": *window, "selector": "[ELEMENT:edit; NAME:Nombre]", "field": "text", "equals": "Ana" },
                    { "window_id": *window, "selector": "[ELEMENT:edit; NAME:Ciudad]", "field": "text", "equals": "Lisboa" }] }),
                ),
                _ => give_up(format!(
                    "the step before did not end ok: {}",
                    last.to_string().chars().take(300).collect::<String>()
                )),
            };
            *turn += 1;
            Ok(crate::ai::Answer {
                text: None,
                message: json!({ "role": "assistant", "content": null }),
                tool_calls: vec![crate::ai::ToolCall {
                    id: format!("{id}-call"),
                    name: name.to_owned(),
                    arguments,
                }],
                finish_reason: "tool_calls".into(),
                input_tokens: 0,
                output_tokens: 0,
                cached_tokens: None,
                bytes_out: 0,
                bytes_in: 0,
                model: Some("stand-in (no model)".into()),
                route: None,
            })
        }
    }

    #[test]
    #[ignore = "Motus's loop moves the real pointer and types on the real keyboard into a page in Edge; run alone in the test VM, never on a person's desktop"]
    fn the_loop_sets_the_text_of_fields_of_a_page_in_edge_and_presses_its_button() {
        let home = std::path::PathBuf::from(
            std::env::var_os("MOTUS_HOME").expect("MOTUS_HOME names a folder for this test"),
        );
        std::fs::create_dir_all(&home).expect("create the folder");
        std::fs::write(
            home.join("config.toml"),
            "[activity]
resume_after_seconds = 5
[indicator]
border_pixels = 0
[recording]
enabled = false
",
        )
        .expect("write the test configuration");
        let page = home.join("motus-loop-form-page.html");
        std::fs::write(&page, r#"<!doctype html><title>motus form page empty</title>
<body style='margin:0;font:20px sans-serif'>
<input id='c' aria-label='Ciudad' style='position:absolute;left:260px;top:330px;width:220px;font-size:20px'>
<input id='n' aria-label='Nombre' style='position:absolute;left:40px;top:70px;width:220px;font-size:20px'>
<button id='g' style='position:absolute;left:150px;top:470px;font-size:20px'>Guardar</button>
<script>
let saved = 'open';
const say = () => { document.title = 'form:' + n.value + '|' + c.value + '|' + saved + ':end'; };
n.oninput = say; c.oninput = say; g.onclick = () => { saved = 'saved'; say(); };
</script>"#).expect("write the page");
        let edge = [
            "C:/Program Files (x86)/Microsoft/Edge/Application/msedge.exe",
            "C:/Program Files/Microsoft/Edge/Application/msedge.exe",
        ]
        .into_iter()
        .find(|path| std::path::Path::new(path).exists())
        .expect("Edge on this machine");
        let hand = Hand::start().expect("start the in-process Motus engine");
        let mut state = hand.state();
        for _ in 0..40 {
            if state["state"] == "available" {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(500));
            state = hand.state();
        }
        assert_eq!(
            state["state"], "available",
            "the engine never became available: {state}"
        );
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("a runtime");
        let seen = std::env::current_exe()
            .expect("this program")
            .parent()
            .expect("its folder")
            .join("seen");
        let _ = std::fs::create_dir_all(&seen);
        let shot = |name: &str| match runtime.block_on(hand.capture(None, None, Some(1280))) {
            crate::CaptureOutcome::Taken { png, .. } => {
                let file = seen.join(format!("{name}.png"));
                println!(
                    "seen {}: {} bytes, written {}",
                    file.display(),
                    png.len(),
                    std::fs::write(&file, &png).is_ok()
                );
            }
            _ => println!("seen {name}: no picture"),
        };
        let titled = |text: &str, tries: u32| {
            for _ in 0..tries {
                let found = win32::window::list_windows()
                    .ok()
                    .and_then(|all| all.into_iter().find(|w| w.title.contains(text)));
                if found.is_some() {
                    return found;
                }
                std::thread::sleep(std::time::Duration::from_millis(500));
            }
            None
        };
        let mut browser = std::process::Command::new(edge)
            .arg(format!(
                "--user-data-dir={}",
                home.join("edge-profile-loop-form").display()
            ))
            .args([
                "--no-first-run",
                "--no-default-browser-check",
                "--disable-sync",
                "--new-window",
            ])
            .arg(format!(
                "file:///{}",
                page.display().to_string().replace(r"\", "/")
            ))
            .spawn()
            .expect("start Edge");
        titled("motus form page empty", 60).expect("Edge's window with the page");
        std::thread::sleep(std::time::Duration::from_secs(2));
        let _ = runtime.block_on(hand.move_to(5, 5, None));
        shot("63-before-the-loop-sets-text");
        let caller = crate::Caller::local("loop-form-test", None);
        let world = crate::tools::live_tools_for_test(&hand.desktop, &caller);
        let model = FillsForm {
            turn: std::sync::Mutex::new(0),
            window: std::sync::Mutex::new(0),
        };
        let limits = crate::agent::Limits {
            clipboard_secret: false,
            browse: false,
            navigate: false,
            allow_mutations: true,
            max_model_calls: 14,
            max_time: std::time::Duration::from_secs(150),
            max_tokens: 10_000,
            min_checks: 0,
            acquisition: false,
        };
        let brief = crate::agent::Brief {
            tools: Some(
                crate::agents::DESKTOP_TOOLS
                    .iter()
                    .map(|t| (*t).to_owned())
                    .collect(),
            ),
            ..Default::default()
        };
        let report = runtime.block_on(crate::agent::run_as(
            &brief,
            "Fill the form of the page in Edge and press Guardar.",
            limits,
            "loop-form-test",
            &model,
            &world,
            &|_, _| {},
            &std::sync::atomic::AtomicBool::new(false),
        ));
        shot("64-after-the-loop-sets-text");
        println!(
            "FORM status {} code {} summary {}",
            report["status"], report["code"], report["summary"]
        );
        println!("FORM usage {}", report["usage"]);
        for (n, step) in report["steps"].as_array().into_iter().flatten().enumerate() {
            let arguments: String = step["arguments"].to_string().chars().take(160).collect();
            println!(
                "  FORM step {n}: {} {arguments} -> {}",
                step["tool"], step["code"]
            );
        }
        let used: Vec<&str> = report["steps"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|step| step["tool"].as_str())
            .collect();
        let held = titled("form:", 6).map(|w| w.title);
        println!("FORM PAGE TITLE {held:?}; tools the stand-in asked: {used:?}");
        let _ = browser.kill();
        let _ = browser.wait();
        assert!(
            held.as_deref()
                .is_some_and(|title| title.contains("form:Ana|Lisboa|saved:end")),
            "the page holds {held:?}; the report: {} {}",
            report["status"],
            report["code"]
        );
    }

    #[test]
    #[ignore = "starts motus.exe as a double click does and drives its tray menu with the real pointer; needs motus.exe beside this program; run alone in the test VM"]
    fn the_executable_opened_with_a_double_click_leaves_only_its_icon_and_takes_the_credential() {
        use std::os::windows::process::CommandExt as _;
        const CREATE_NEW_CONSOLE: u32 = 0x10;
        let beside = std::env::current_exe()
            .expect("this program")
            .parent()
            .expect("its folder")
            .to_path_buf();
        let exe = beside.join("motus.exe");
        assert!(
            exe.is_file(),
            "no motus.exe beside the tests: {}",
            exe.display()
        );
        let home = std::path::PathBuf::from(
            std::env::var_os("MOTUS_HOME").expect("MOTUS_HOME names a scratch folder"),
        )
        .join("double-click-home");
        std::fs::create_dir_all(&home).expect("create the folder");
        std::fs::write(
            home.join("config.toml"),
            "[indicator]\nborder_pixels = 0\n[recording]\nenabled = false\n",
        )
        .expect("write the configuration");
        let consoles = || {
            win32::window::list_windows().map_or_else(
                |_| Vec::new(),
                |all| {
                    all.into_iter()
                        .filter(|w| {
                            w.class == "ConsoleWindowClass"
                                || w.class == "CASCADIA_HOSTING_WINDOW_CLASS"
                        })
                        .map(|w| w.title)
                        .collect::<Vec<_>>()
                },
            )
        };
        let before = consoles();
        // What Explorer does for a console program: a console of its own, no arguments.
        let mut motus = std::process::Command::new(&exe)
            .env("MOTUS_HOME", &home)
            .creation_flags(CREATE_NEW_CONSOLE)
            .spawn()
            .expect("start motus.exe");
        let mut listening = false;
        for _ in 0..40 {
            std::thread::sleep(std::time::Duration::from_millis(500));
            listening =
                std::net::TcpStream::connect(("127.0.0.1", crate::config::DEFAULT_PORT)).is_ok();
            if listening {
                break;
            }
        }
        std::thread::sleep(std::time::Duration::from_secs(2));
        let after = consoles();
        let alive = motus.try_wait().ok().flatten().is_none();
        let own: Vec<String> = win32::window::list_windows().map_or_else(
            |_| Vec::new(),
            |all| {
                all.into_iter()
                    .filter(|w| w.pid == motus.id())
                    .map(|w| format!("{} [{}]", w.title, w.class))
                    .collect()
            },
        );
        println!(
            "TRAY alive {alive}; listening {listening}; console windows before {before:?} after {after:?}; its own shown windows {own:?}; its icon's window {:?}",
            win32::window::find_by_class("MotusTray").is_some()
        );

        let hand = Hand::start().expect("start the in-process Motus engine");
        let mut state = hand.state();
        for _ in 0..40 {
            if state["state"] == "available" {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(500));
            state = hand.state();
        }
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("a runtime");
        let seen = beside.join("seen");
        let _ = std::fs::create_dir_all(&seen);
        let shot = |name: &str| match runtime.block_on(hand.capture(None, None, Some(1280))) {
            crate::CaptureOutcome::Taken { png, .. } => {
                let file = seen.join(format!("{name}.png"));
                println!(
                    "seen {}: {} bytes, written {}",
                    file.display(),
                    png.len(),
                    std::fs::write(&file, &png).is_ok()
                );
            }
            _ => println!("seen {name}: no picture"),
        };
        shot("71-after-the-double-click");
        // An element of a window found by its class, by a part of its name; its middle on the screen.
        let element = |class: &str, part: &str| -> Option<(String, i32, i32)> {
            let window = win32::window::find_by_class(class)?;
            let all = win32::uia::windowless_elements(window).ok()?;
            all.elements.into_iter().find_map(|e| {
                let [left, top, right, bottom] = e.position?;
                (e.name.to_lowercase().contains(&part.to_lowercase())
                    && right > left
                    && bottom > top)
                    .then(|| (e.name, (left + right) / 2, (top + bottom) / 2))
            })
        };
        let names = |class: &str| -> Vec<String> {
            win32::window::find_by_class(class)
                .and_then(|window| win32::uia::windowless_elements(window).ok())
                .map_or_else(Vec::new, |all| {
                    all.elements
                        .into_iter()
                        .filter(|e| !e.name.is_empty())
                        .map(|e| format!("{}:{}", e.kind, e.name.replace(char::is_control, " ")))
                        .take(60)
                        .collect()
                })
        };
        let mut stored = None;
        'menu: {
            let mut icon = element("Shell_TrayWnd", "motus");
            if icon.is_none() {
                // Windows keeps a new icon among the hidden ones: open them.
                let by_name = ["chevron", "hidden icons", "iconos ocultos", "ocultos"]
                    .iter()
                    .find_map(|part| element("Shell_TrayWnd", part));
                // The arrow is also a classic control of the taskbar: a Button, placed in its client area.
                let taskbar = win32::window::find_by_class("Shell_TrayWnd");
                let origin = taskbar.and_then(win32::window::frame);
                let buttons: Vec<(String, [i32; 4])> = taskbar
                    .and_then(|window| win32::grip::window_controls(window).ok())
                    .map_or_else(Vec::new, |all| {
                        all.controls
                            .into_iter()
                            .filter(|c| c.class == "Button")
                            .filter_map(|c| Some((c.selector, c.position?)))
                            .collect()
                    });
                println!("TRAY the taskbar at {origin:?}; its Button controls {buttons:?}");
                let by_class = origin.and_then(|at| {
                    buttons
                        .iter()
                        .map(|(_, [l, t, r, b])| {
                            (
                                "the arrow, by its class".to_owned(),
                                at.x + (l + r) / 2,
                                at.y + (t + b) / 2,
                            )
                        })
                        .max_by_key(|(_, x, _)| *x)
                });
                let chevron = by_name.or(by_class);
                println!(
                    "TRAY the icon is not on the taskbar; the way to the hidden ones: {chevron:?}; the taskbar names {:?}",
                    names("Shell_TrayWnd")
                );
                let Some((_, x, y)) = chevron else {
                    break 'menu;
                };
                let _ = runtime.block_on(hand.click(x, y, Button::Left, None));
                std::thread::sleep(std::time::Duration::from_secs(2));
                icon = element("NotifyIconOverflowWindow", "motus");
                if icon.is_none() {
                    println!(
                        "TRAY not among the hidden ones either: {:?}",
                        names("NotifyIconOverflowWindow")
                    );
                }
            }
            let Some((name, x, y)) = icon else {
                break 'menu;
            };
            println!("TRAY the icon: {name:?} at {x},{y}");
            shot("72-the-icon-in-the-notification-area");
            let _ = runtime.block_on(hand.click(x, y, Button::Right, None));
            std::thread::sleep(std::time::Duration::from_secs(2));
            shot("73-the-menu-of-the-icon");
            println!("TRAY the menu names {:?}", names("#32768"));
            let Some((entry, x, y)) = element("#32768", "credencial") else {
                break 'menu;
            };
            println!("TRAY the entry: {entry:?}");
            let _ = runtime.block_on(hand.click(x, y, Button::Left, None));
            std::thread::sleep(std::time::Duration::from_secs(4));
            shot("74-the-credential-dialog");
            let front = win32::window::foreground().map(|f| format!("{f:?}"));
            println!("TRAY in front after choosing the entry: {front:?}");
            // A key made up here: the shape of one, of no account, never written in this file.
            let made_up = format!("aik_{}", "0123456789abcdef".repeat(4));
            let _ = runtime.block_on(hand.type_text(&made_up, None));
            std::thread::sleep(std::time::Duration::from_secs(1));
            let _ = runtime.block_on(hand.key("enter", None));
            std::thread::sleep(std::time::Duration::from_secs(3));
            shot("75-what-motus-says-after-the-credential");
            let _ = runtime.block_on(hand.key("enter", None));
            std::thread::sleep(std::time::Duration::from_secs(1));
            stored = Some(home.join("ai_key.dpapi").is_file());
        }
        println!("TRAY the sealed credential file exists: {stored:?}");
        let _ = motus.kill();
        let _ = motus.wait();
        assert!(
            alive && listening,
            "motus.exe opened with no arguments did not stay and serve: alive {alive}, listening {listening}"
        );
        assert_eq!(after, before, "a console window was left on the screen");
        assert!(
            own.is_empty(),
            "motus.exe shows a window of its own: {own:?}"
        );
        if let Some(stored) = stored {
            assert!(
                stored,
                "the dialog was reached and no sealed file was written"
            );
        }
    }

    #[test]
    #[ignore = "a job of Motus's scheduler types on the real keyboard into Notepad; run alone in the test VM, never on a person's desktop"]
    fn hand_moves_the_pointer_and_a_job_of_the_scheduler_types_in_notepad() {
        const LINE: &str = "typed by a job of the scheduler 4217";
        let home = std::path::PathBuf::from(
            std::env::var_os("MOTUS_HOME")
                .expect("MOTUS_HOME names a scratch folder for this test"),
        );
        std::fs::create_dir_all(&home).expect("create the scratch folder");
        std::fs::write(home.join("config.toml"), "[activity]\nresume_after_seconds = 5\n[indicator]\nborder_pixels = 0\n[recording]\nenabled = false\n")
            .expect("write the test configuration");
        let hand = Hand::start().expect("start the in-process Motus engine");
        let mut state = hand.state();
        for _ in 0..40 {
            if state["state"] == "available" {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(500));
            state = hand.state();
        }
        assert_eq!(
            state["state"], "available",
            "the engine never became available: {state}"
        );
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("a runtime");
        let mut notepad = std::process::Command::new("notepad.exe")
            .spawn()
            .expect("start Notepad");
        let pid = notepad.id();
        let mut window = None;
        for _ in 0..40 {
            window = win32::window::list_windows().ok().and_then(|all| {
                all.into_iter()
                    .find(|w| w.pid == pid && w.class == "Notepad")
            });
            if window.is_some() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(500));
        }
        let window = window.expect("Notepad's window");
        // Two jobs, one after the other: a click in the middle of Notepad, then the line.
        let (x, y) = (
            window.bounds.x + window.bounds.width / 2,
            window.bounds.y + window.bounds.height / 2,
        );
        let caller = crate::Caller::local("job-tool-test", None);
        let job = |tool: &str, arguments: Value| -> crate::mcp::ScheduleArgs {
            serde_json::from_value(json!({ "tool": tool, "tool_arguments": arguments }))
                .expect("the arguments of motus_schedule")
        };
        let mut ends = Vec::new();
        let ticker = runtime.spawn(crate::tools::job_ticker(Arc::clone(&hand.desktop)));
        for (tool, arguments) in [
            ("mouse_click", json!({ "x": x, "y": y })),
            ("keyboard_type_text", json!({ "text": LINE })),
        ] {
            let made = runtime
                .block_on(crate::tools::motus_schedule(&caller, job(tool, arguments)))
                .report;
            assert_eq!(made["code"], "ok", "{made}");
            let id = made["job_id"].as_str().expect("the job's id").to_owned();
            // The engine's own ticker runs the job: nothing here calls the scheduler.
            let end = runtime.block_on(async {
                for _ in 0..120 {
                    tokio::time::sleep(std::time::Duration::from_millis(250)).await;
                    let jobs = crate::tools::motus_jobs(
                        &caller,
                        serde_json::from_value(json!({})).expect("no arguments"),
                    )
                    .await
                    .report;
                    let row = jobs["jobs"]
                        .as_array()
                        .and_then(|rows| {
                            rows.iter()
                                .find(|row| row["job_id"] == id || row["id"] == id)
                        })
                        .cloned();
                    if let Some(row) = row.filter(|row| !row["last_code"].is_null()) {
                        return row;
                    }
                }
                Value::Null
            });
            println!(
                "JOB {tool}: state {} last_code {} operation {}",
                end["state"], end["last_code"], end["last_operation"]
            );
            ends.push(end);
        }
        ticker.abort();
        let at = win32::input::cursor_pos().ok();
        let read = win32::control::control_text(window.id, "[CLASS:Edit; INSTANCE:1]")
            .expect("a selector the reader knows");
        let _ = notepad.kill();
        let _ = notepad.wait();
        assert!(ends.iter().all(|end| end["last_code"] == "ok"), "{ends:?}");
        assert_eq!(read.map(|t| t.text), Ok(LINE.to_owned()));
        println!("JOB NOTEPAD HOLDS {LINE:?}; pointer at {at:?}, asked {x},{y}");
    }

    /// A stand-in for the model that holds no place and no window: each turn it reads the report
    /// of the tool it asked for last and asks for the next one from what the report says.
    struct ReadsReports {
        line: &'static str,
        turn: std::sync::Mutex<u32>,
        /// The window and the selector it found, for the check it gives at the end.
        found: std::sync::Mutex<(i64, String)>,
    }

    impl crate::agent::Model for ReadsReports {
        async fn ask(
            &self,
            id: String,
            messages: Vec<Value>,
            _: Vec<Value>,
        ) -> Result<crate::ai::Answer, crate::ai::AiError> {
            let last: Value = messages
                .iter()
                .rev()
                .find(|m| m["role"] == "tool")
                .and_then(|m| m["content"].as_str())
                .and_then(|text| serde_json::from_str(text).ok())
                .unwrap_or(Value::Null);
            let mut turn = self.turn.lock().expect("turn");
            let give_up = |why: String| ("give_up", json!({ "reason": why }));
            let (name, arguments) = match *turn {
                0 => ("windows_list", json!({ "title_contains": "Notepad" })),
                1 => match last["windows"]
                    .as_array()
                    .and_then(|w| w.iter().find(|w| w["class"] == "Notepad"))
                    .and_then(|w| w["id"].as_i64())
                {
                    Some(window) => {
                        self.found.lock().expect("found").0 = window;
                        ("windows_inspect", json!({ "window": window }))
                    }
                    None => give_up(format!("no Notepad in the list: {last}")),
                },
                2 => match last["controls"]
                    .as_array()
                    .and_then(|c| c.iter().find(|c| c["class"] == "Edit"))
                    .and_then(|c| c["selector"].as_str())
                {
                    Some(selector) => {
                        let mut found = self.found.lock().expect("found");
                        found.1 = selector.to_owned();
                        (
                            "control_click",
                            json!({ "window_id": found.0, "selector": selector }),
                        )
                    }
                    None => give_up(format!(
                        "the map lists no edit control: {}",
                        last["controls"]
                    )),
                },
                3 if last["status"] == "completed" => {
                    ("keyboard_type_text", json!({ "text": self.line }))
                }
                4 if last["status"] == "completed" => {
                    let found = self.found.lock().expect("found");
                    (
                        "finish",
                        json!({ "summary": "the line is typed in Notepad",
                        "checks": [{ "window_id": found.0, "selector": found.1, "field": "text", "equals": self.line }] }),
                    )
                }
                _ => give_up(format!("the step before did not complete: {last}")),
            };
            *turn += 1;
            Ok(crate::ai::Answer {
                text: None,
                message: json!({ "role": "assistant", "content": null }),
                tool_calls: vec![crate::ai::ToolCall {
                    id: format!("{id}-call"),
                    name: name.to_owned(),
                    arguments,
                }],
                finish_reason: "tool_calls".into(),
                input_tokens: 0,
                output_tokens: 0,
                cached_tokens: None,
                bytes_out: 0,
                bytes_in: 0,
                model: Some("stand-in (no model)".into()),
                route: None,
            })
        }
    }

    #[test]
    #[ignore = "Motus's loop moves the real pointer and types on the real keyboard into Notepad; run alone in the test VM, never on a person's desktop"]
    fn hand_moves_the_pointer_when_the_loop_of_an_objective_asks_in_notepad() {
        const LINE: &str = "typed by the loop of an objective 4217";
        let home = std::path::PathBuf::from(
            std::env::var_os("MOTUS_HOME")
                .expect("MOTUS_HOME names a scratch folder for this test"),
        );
        std::fs::create_dir_all(&home).expect("create the scratch folder");
        std::fs::write(home.join("config.toml"), "[activity]\nresume_after_seconds = 5\n[indicator]\nborder_pixels = 0\n[recording]\nenabled = false\n")
            .expect("write the test configuration");
        let hand = Hand::start().expect("start the in-process Motus engine");
        let mut state = hand.state();
        for _ in 0..40 {
            if state["state"] == "available" {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(500));
            state = hand.state();
        }
        assert_eq!(
            state["state"], "available",
            "the engine never became available: {state}"
        );
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("a runtime");
        let seen = std::env::current_exe()
            .expect("this program")
            .parent()
            .expect("its folder")
            .join("seen");
        let _ = std::fs::create_dir_all(&seen);
        let shot = |name: &str| match runtime.block_on(hand.capture(None, None, Some(1280))) {
            crate::CaptureOutcome::Taken { png, .. } => {
                let file = seen.join(format!("{name}.png"));
                println!(
                    "seen {}: {} bytes, written {}",
                    file.display(),
                    png.len(),
                    std::fs::write(&file, &png).is_ok()
                );
            }
            _ => println!("seen {name}: no picture"),
        };

        let mut notepad = std::process::Command::new("notepad.exe")
            .spawn()
            .expect("start Notepad");
        let pid = notepad.id();
        let mut window = None;
        for _ in 0..40 {
            window = win32::window::list_windows().ok().and_then(|all| {
                all.into_iter()
                    .find(|w| w.pid == pid && w.class == "Notepad")
            });
            if window.is_some() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(500));
        }
        let window = window.expect("Notepad's window");
        // The pointer starts away from Notepad, so the click the loop asks for has to move it.
        let _ = runtime.block_on(hand.move_to(5, 5, None));
        shot("41-before-the-loop");

        let caller = crate::Caller::local("loop-pointer-test", None);
        let world = crate::tools::live_tools_for_test(&hand.desktop, &caller);
        let model = ReadsReports {
            line: LINE,
            turn: std::sync::Mutex::new(0),
            found: std::sync::Mutex::new((0, String::new())),
        };
        let limits = crate::agent::Limits {
            clipboard_secret: false,
            browse: false,
            navigate: false,
            allow_mutations: true,
            max_model_calls: 8,
            max_time: std::time::Duration::from_secs(120),
            max_tokens: 10_000,
            min_checks: 0,
            acquisition: false,
        };
        // As the built-in agent `desktop`: the tools an objective is offered when it names no agent.
        let brief = crate::agent::Brief {
            tools: Some(
                crate::agents::DESKTOP_TOOLS
                    .iter()
                    .map(|t| (*t).to_owned())
                    .collect(),
            ),
            ..Default::default()
        };
        let report = runtime.block_on(crate::agent::run_as(
            &brief,
            "Write one line in Notepad with the pointer and the keyboard.",
            limits,
            "loop-pointer-test",
            &model,
            &world,
            &|_, _| {},
            &std::sync::atomic::AtomicBool::new(false),
        ));
        shot("42-after-the-loop");
        println!(
            "LOOP status {} code {} summary {}",
            report["status"], report["code"], report["summary"]
        );
        for (n, step) in report["steps"].as_array().into_iter().flatten().enumerate() {
            println!(
                "  LOOP step {n}: {} {} -> {}",
                step["tool"], step["arguments"], step["code"]
            );
        }
        println!("LOOP verification {}", report["verification"]);
        let at = win32::input::cursor_pos().ok();
        let read = win32::control::control_text(window.id, "[CLASS:Edit; INSTANCE:1]")
            .expect("a selector the reader knows");
        let _ = notepad.kill();
        let _ = notepad.wait();
        assert_eq!(
            (&report["status"], &report["code"]),
            (&json!("completed"), &json!("done")),
            "{report}"
        );
        assert_eq!(read.map(|t| t.text), Ok(LINE.to_owned()));
        println!("LOOP NOTEPAD HOLDS {LINE:?}; pointer at {at:?}");
    }

    #[test]
    #[ignore = "starts a real engine and needs MOTUS_HOME; run alone in the test VM"]
    fn hand_presses_a_button_without_the_pointer_and_leaves_its_evidence() {
        let home = std::path::PathBuf::from(
            std::env::var_os("MOTUS_HOME")
                .expect("MOTUS_HOME names a scratch folder for this test"),
        );
        std::fs::create_dir_all(&home).expect("create the scratch folder");
        std::fs::write(
            home.join("config.toml"),
            "[activity]\nresume_after_seconds = 5\n[indicator]\nborder_pixels = 0\n[recording]\nenabled = false\n",
        )
        .expect("write the test configuration");
        let fixture = win32::grip::test_support::Window::dialog().expect("the dialog fixture");
        let hand = Hand::start().expect("start the in-process Motus engine");
        // Input seen shortly before the start pauses the engine: wait for it to be available.
        let mut state = hand.state();
        for _ in 0..40 {
            if state["state"] == "available" {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(500));
            state = hand.state();
        }
        assert_eq!(
            state["state"], "available",
            "the engine never became available: {state}"
        );
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("a runtime");
        let status = |report: &Value| report["status"].as_str().map(str::to_ascii_lowercase);

        let pressed = runtime.block_on(hand.control_act(
            fixture.window_id(),
            "[CLASS:Button; INSTANCE:2]",
            "press",
            None,
            None,
        ));
        assert_eq!(pressed["action"], "windows_control_act", "{pressed}");
        assert_eq!(status(&pressed).as_deref(), Some("completed"), "{pressed}");
        assert_eq!(pressed["code"], "ok", "{pressed}");
        assert_eq!(
            fixture.presses(),
            [1],
            "the window got the click of its OK button"
        );
        // The evidence: a record always, and each picture is a file or a stated reason.
        let record = pressed["evidence"]["record"]["path"]
            .as_str()
            .expect("the record's path");
        let kept: Value =
            serde_json::from_slice(&std::fs::read(record).expect("read the record")).expect("JSON");
        assert_eq!(kept["action"], "windows_control_act");
        for side in ["before", "after"] {
            let shot = &pressed["evidence"][side];
            assert!(
                shot.get("path").is_some() || shot.get("error").is_some(),
                "{side}: {shot}"
            );
            println!("evidence {side}: {shot}");
        }

        let refused = runtime.block_on(hand.control_act(
            fixture.window_id(),
            "[CLASS:Button; INSTANCE:3]",
            "press",
            None,
            None,
        ));
        assert_eq!(status(&refused).as_deref(), Some("refused"), "{refused}");
        assert_eq!(refused["code"], "control_disabled", "{refused}");
        assert_eq!(
            fixture.presses(),
            [1],
            "nothing was sent to the disabled button"
        );
    }

    #[test]
    #[ignore = "desktop: opens windows; run in the Windows test VM"]
    fn hand_reads_a_real_classic_control() {
        let fixture = win32::grip::test_support::EditControl::new("Motus Hand reads a control")
            .expect("create hidden Edit fixture");
        let hand = Hand::start().expect("start the in-process Motus engine");

        assert_eq!(
            hand.control_text(fixture.window_id(), "Edit1")
                .expect("read Edit control")
                .text,
            "Motus Hand reads a control"
        );
        assert_eq!(
            hand.control_text(fixture.window_id(), "Button1"),
            Err(win32::grip::ControlTextError::ControlNotFound)
        );
        assert_eq!(
            hand.control_text(0, "Edit1"),
            Err(win32::grip::ControlTextError::WindowGone)
        );
    }
}
