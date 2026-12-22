//! The clipboard tools on the engine: `clipboard_read`, `clipboard_copy`, `clipboard_history` and
//! `clipboard_paste`. What each answers is `crate::clipboard`'s; this decides when it may run.
//!
//! A paste sends input (Ctrl+V), so it is an [`Action`] through [`Desktop::run`] with every
//! rule of one: the scheduler turn, the person first, the emergency stop, the refusal while an
//! elevated window is in front, and `session_locked`. The other three send no input; they
//! touch the clipboard, which the desktop's other users share, so they take the same scheduler
//! turn (never in the middle of an action), and are refused under the emergency stop and while
//! the session is locked. The person's own input does not stop them: they move nothing.
//!
//! Clipboard text goes into the answer to the caller that asked and nowhere else: a step
//! carries counts ([`crate::clipboard::text_parameters`]).

use std::sync::{Arc, PoisonError};
use std::time::Instant;

use serde_json::{Value, json};

use super::{Action, Desktop, State, describe, new_id, unix_ms};
use crate::Caller;
use crate::clipboard::{self, SystemBoard};
use crate::code;

fn now_ms() -> u64 {
    u64::try_from(unix_ms()).unwrap_or(u64::MAX)
}

/// What the state says about a clipboard tool that sends no input: refused under the emergency
/// stop and while the session is locked, allowed otherwise (the person's input does not stop a
/// tool that moves nothing).
fn refusal_for(state: &State, tool: &'static str) -> Option<Value> {
    matches!(
        state,
        State::EmergencyStop | State::SessionLocked { .. } | State::SecureDesktop { .. }
    )
    .then(|| {
        clipboard::refusal(
            tool,
            code::for_state(state),
            format!("not available: {}", describe(state)),
        )
    })
}

impl Desktop {
    /// Forgets the clipboard text Motus held (the emergency stop).
    pub(crate) fn clear_clipboard_history(&self) {
        self.clipboard
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clear();
    }

    /// The refusal for a clipboard tool that sends no input, when the state forbids it.
    fn clipboard_refusal(&self, tool: &'static str) -> Option<Value> {
        refusal_for(&self.state(), tool)
    }

    /// One line of the step history: the tool, the caller, counts, how it ended. Never text.
    fn note_clipboard(
        &self,
        tool: &'static str,
        caller: &Caller,
        parameters: &Value,
        report: &Value,
        at_unix_ms: u64,
        started: Instant,
    ) {
        self.steps.append(&json!({
            "operation_id": new_id(),
            "at_unix_ms": at_unix_ms,
            "action": tool,
            "caller": serde_json::to_value(caller).unwrap_or(Value::Null),
            "parameters": parameters,
            "status": report.get("status").and_then(Value::as_str).unwrap_or("completed"),
            "code": report.get("code").and_then(Value::as_str).unwrap_or(code::OK),
            "elapsed_ms": u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
        }));
    }

    /// `clipboard_read`: the clipboard's text, recorded in the history.
    pub(crate) async fn clipboard_read(self: &Arc<Self>, caller: &Caller) -> Value {
        let (started, at) = (Instant::now(), now_ms());
        let (report, parameters) = if let Some(refused) = self.clipboard_refusal("clipboard_read") {
            (refused, json!({}))
        } else {
            let _turn = self.scheduler.lock().await;
            // The stop may have come while this call waited for its turn: check again, so
            // nothing is read or recorded after the history was cleared.
            if let Some(refused) = self.clipboard_refusal("clipboard_read") {
                self.note_clipboard("clipboard_read", caller, &json!({}), &refused, at, started);
                return refused;
            }
            let me = Arc::clone(self);
            let joined = tokio::task::spawn_blocking(move || {
                clipboard::read(&SystemBoard, &me.clipboard, new_id(), now_ms())
            })
            .await;
            let report = joined.unwrap_or_else(|e| {
                code::failure(
                    "clipboard_read",
                    format!("the clipboard thread failed: {e}"),
                )
            });
            let parameters = report["entry"]["text"]
                .as_str()
                .map_or_else(|| json!({}), clipboard::text_parameters);
            (report, parameters)
        };
        self.note_clipboard("clipboard_read", caller, &parameters, &report, at, started);
        report
    }

    /// `clipboard_copy`: `text` on the clipboard, recorded in the history.
    pub(crate) async fn clipboard_copy(self: &Arc<Self>, text: String, caller: &Caller) -> Value {
        let (started, at) = (Instant::now(), now_ms());
        let parameters = clipboard::text_parameters(&text);
        let report = if let Some(refused) = self.clipboard_refusal("clipboard_copy") {
            refused
        } else {
            let _turn = self.scheduler.lock().await;
            // The stop may have come while this call waited for its turn: check again.
            if let Some(refused) = self.clipboard_refusal("clipboard_copy") {
                self.note_clipboard("clipboard_copy", caller, &parameters, &refused, at, started);
                return refused;
            }
            let me = Arc::clone(self);
            let joined = tokio::task::spawn_blocking(move || {
                clipboard::copy(&SystemBoard, &me.clipboard, &text, new_id(), now_ms())
            })
            .await;
            joined.unwrap_or_else(|e| {
                code::failure(
                    "clipboard_copy",
                    format!("the clipboard thread failed: {e}"),
                )
            })
        };
        self.note_clipboard("clipboard_copy", caller, &parameters, &report, at, started);
        report
    }

    /// `clipboard_history`: the newest entries, newest first (`limit` 1 to 100, default 20).
    pub(crate) fn clipboard_history(&self, limit: Option<usize>, caller: &Caller) -> Value {
        let (started, at) = (Instant::now(), now_ms());
        let report = self
            .clipboard_refusal("clipboard_history")
            .unwrap_or_else(|| clipboard::recent(&self.clipboard, limit));
        let returned = report["entries"].as_array().map_or(0, Vec::len);
        let parameters = json!({ "limit": limit, "returned": returned });
        self.note_clipboard(
            "clipboard_history",
            caller,
            &parameters,
            &report,
            at,
            started,
        );
        report
    }

    /// `clipboard_paste`: restores history entry `entry_id` to the clipboard and presses Ctrl+V
    /// in the focused window. An action: see the module's description.
    pub(crate) async fn clipboard_paste(self: &Arc<Self>, entry_id: &str, caller: Caller) -> Value {
        if let Some(refused) = self.clipboard_refusal("clipboard_paste") {
            let (started, at) = (Instant::now(), now_ms());
            self.note_clipboard(
                "clipboard_paste",
                &caller,
                &json!({}),
                &refused,
                at,
                started,
            );
            return refused;
        }
        let entry = self
            .clipboard
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(entry_id);
        let Some(entry) = entry else {
            let (started, at) = (Instant::now(), now_ms());
            let refused = clipboard::refusal(
                "clipboard_paste",
                code::INVALID,
                "clipboard history entry not found".into(),
            );
            self.note_clipboard(
                "clipboard_paste",
                &caller,
                &json!({}),
                &refused,
                at,
                started,
            );
            return refused;
        };
        // The step is written by `run`, with the size of the text and nothing else.
        let paste = self
            .run(
                Action::Paste {
                    text: entry.text,
                    window: None,
                },
                None,
                caller,
            )
            .await;
        json!({
            "action": "clipboard_paste",
            "entry_id": entry.id,
            "status": paste["status"],
            "code": paste["code"],
            "paste": paste,
        })
    }
}

#[cfg(all(test, feature = "server"))]
mod tests {
    use super::*;
    use crate::testing;

    fn caller() -> Caller {
        Caller::local("clipboard-test", None)
    }

    #[test]
    fn the_emergency_stop_and_a_locked_session_refuse_and_nothing_else_does() {
        let stop = refusal_for(&State::EmergencyStop, "clipboard_read").expect("refused");
        assert_eq!(stop["status"], "refused");
        assert_eq!(stop["code"], "emergency_stop");
        assert_eq!(stop["action"], "clipboard_read");
        assert_eq!(stop["error"], stop["detail"]);
        let locked = State::SessionLocked {
            desktop: "Winlogon".into(),
        };
        assert_eq!(
            refusal_for(&locked, "clipboard_copy").expect("refused")["code"],
            "session_locked"
        );
        // The person's input moves nothing here, so it does not stop a read or a copy.
        for state in [
            State::Available,
            State::Executing,
            State::PausedByHuman { resumes_in_ms: 5 },
        ] {
            assert!(refusal_for(&state, "clipboard_read").is_none(), "{state:?}");
        }
    }

    #[tokio::test]
    async fn the_emergency_stop_forgets_the_history_and_the_history_tool_is_refused_under_it() {
        let _lock = testing::state_lock().await;
        let d = testing::desktop();
        d.clipboard
            .lock()
            .expect("history")
            .record("copy", "text that must go", "keep-1".into(), 1)
            .expect("recorded");
        assert!(d.clipboard.lock().expect("history").get("keep-1").is_some());
        d.set_emergency(true);
        let forgotten = d.clipboard.lock().expect("history").get("keep-1").is_none();
        let refused = d.clipboard_history(None, &caller());
        d.set_emergency(false);
        assert!(forgotten, "the stop clears the history");
        assert_eq!(refused["code"], "emergency_stop");
        assert!(refused.get("entries").is_none());
    }

    #[tokio::test]
    async fn the_history_answers_newest_first_and_its_step_carries_counts_only() {
        let _lock = testing::state_lock().await;
        let d = testing::desktop();
        d.clear_clipboard_history();
        for n in 0..3 {
            d.clipboard
                .lock()
                .expect("history")
                .record("read", "top secret words", format!("h{n}"), n)
                .expect("recorded");
        }
        let answer = d.clipboard_history(Some(2), &caller());
        d.clear_clipboard_history();
        let entries = answer["entries"].as_array().expect("entries");
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0]["id"], "h2");
        assert_eq!(entries[1]["id"], "h1");
        let steps = d.recent_steps(&caller().scope(), 100);
        let mine = steps
            .iter()
            .rev()
            .find(|s| s["action"] == "clipboard_history")
            .expect("a step was written");
        assert_eq!(mine["parameters"]["returned"], 2);
        assert!(!mine.to_string().contains("secret"), "{mine}");
    }

    #[tokio::test]
    async fn a_paste_of_an_unknown_entry_is_refused_before_anything_is_written() {
        let _lock = testing::state_lock().await;
        let d = testing::desktop();
        let answer = d.clipboard_paste("no-such-entry", caller()).await;
        assert_eq!(answer["status"], "refused");
        assert_eq!(answer["code"], "invalid");
        assert_eq!(answer["error"], "clipboard history entry not found");
    }

    #[tokio::test]
    async fn a_paste_is_an_action_so_the_person_pausing_the_engine_refuses_it() {
        let _lock = testing::state_lock().await;
        let d = testing::desktop();
        d.clipboard
            .lock()
            .expect("history")
            .record("copy", "never typed", "paste-1".into(), 0)
            .expect("recorded");
        // The shared engine is `paused_by_human` for a day, so `run` refuses before `execute`.
        let answer = d.clipboard_paste("paste-1", caller()).await;
        d.clear_clipboard_history();
        assert_eq!(answer["entry_id"], "paste-1");
        assert_eq!(answer["status"], "refused");
        assert_eq!(answer["code"], "human_paused");
        assert_eq!(answer["paste"]["action"], "clipboard_paste");
        assert!(!answer.to_string().contains("never typed"));
    }
}
