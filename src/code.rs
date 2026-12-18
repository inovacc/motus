//! The fixed `code` every report carries, so a caller branches on one value instead of reading
//! `detail`. The vocabulary is the one of `docs/designs/motus-one-product.md`, "Codes".

use std::future::Future;

use serde_json::{Value, json};

use crate::desktop::{State, Status};

/// Every event was delivered.
pub const OK: &str = "ok";
/// The client name `motus acquisitions resume` connects with: the person's own command on this machine,
/// which may lift a pause the person caused.
#[cfg_attr(
    not(feature = "server"),
    allow(dead_code, reason = "used by the MCP server only")
)]
pub const PERSON_CLIENT: &str = "motus-acquisitions";
/// The person's own input stopped or blocked the action.
pub const HUMAN_PAUSED: &str = "human_paused";
/// The running operation was cancelled for its caller.
pub const STOPPED_BY_PERSON: &str = "stopped_by_person";
/// The emergency stop is on.
pub const EMERGENCY_STOP: &str = "emergency_stop";
/// The input desktop is the lock screen, or cannot be read while the session is locked.
pub const SESSION_LOCKED: &str = "session_locked";
/// A prompt on the secure desktop (UAC consent) holds the input while the session is not locked:
/// only the person answers it (BUG-150).
pub const SECURE_DESKTOP: &str = "secure_desktop";
/// Another action holds the desktop.
pub const BUSY: &str = "busy";
/// The request itself cannot be carried out as written.
pub const INVALID: &str = "invalid";
/// A paste of a secret was asked while the keyboard focus was not in a password field.
#[cfg(feature = "server")]
pub const NOT_A_PASSWORD_FIELD: &str = "not_a_password_field";
/// Windows refused, or the result did not match.
pub const FAILED: &str = "failed";
/// An elevated window is in front: Windows drops the input an unelevated program sends to it.
pub const ELEVATED_WINDOW: &str = "elevated_window";
/// A capture asked for a window another window covers in part: its pixels would be the other
/// window's (BUG-055). Bring it in front first.
#[cfg_attr(
    not(feature = "capture"),
    allow(dead_code, reason = "used by the screen capture")
)]
pub const WINDOW_COVERED: &str = "window_covered";
/// A capture was refused: the text of the picture could not be read, so personal data in it could not be
/// covered (M-96).
#[cfg_attr(
    not(feature = "capture"),
    allow(dead_code, reason = "used by the screen capture")
)]
pub const MASK_FAILED: &str = "mask_failed";
/// A capture was refused: a window Windows asks a secret in (a credential or consent dialog, the
/// sign-in screen) is on the area asked for (BUG-106).
#[cfg_attr(
    not(feature = "capture"),
    allow(dead_code, reason = "used by the screen capture")
)]
pub const PROTECTED_WINDOW: &str = "protected_window";
/// Windows would not put the window in front: another one is still there after the attempt.
pub const FOREGROUND_REFUSED: &str = "foreground_refused";
/// Another window took the front while text was being typed: typing stopped there (BUG-045).
pub const FOCUS_MOVED: &str = "focus_moved";
/// A key press named the window it was for, and another program's window was in front at the
/// first key: nothing was sent (BUG-045).
pub const WINDOW_NOT_FOREGROUND: &str = "window_not_foreground";
/// A key press named the window it was for, and that window has closed (a dialog Enter closed):
/// nothing was sent (BUG-149).
pub const WINDOW_CLOSED: &str = "window_closed";
/// The window exists and is not shown (hidden or cloaked): nothing was done to it (BUG-154).
pub const WINDOW_NOT_SHOWN: &str = "window_not_shown";
/// The window did not end in the state that was asked, read back after the attempt.
pub const STATE_NOT_REACHED: &str = "state_not_reached";
/// A window move was asked with no value to change.
pub const NOTHING_TO_CHANGE: &str = "nothing_to_change";
/// The window ended somewhere other than where it was asked to go (Windows adjusted it).
pub const ADJUSTED: &str = "adjusted";
/// The window closed after it was asked to.
pub const CLOSED: &str = "closed";
/// The window was asked to close and is still open: it may be asking to save.
pub const STILL_OPEN: &str = "still_open";
/// Another caller holds the turn of the desktop.
#[cfg_attr(
    not(feature = "server"),
    allow(dead_code, reason = "used by the tool dispatch of the MCP server")
)]
pub const DESKTOP_BUSY: &str = "desktop_busy";
/// The tool is not on the list a peer may call.
#[cfg_attr(
    not(feature = "server"),
    allow(dead_code, reason = "used by the tool dispatch of the MCP server")
)]
pub const TOOL_NOT_ALLOWED: &str = "tool_not_allowed";
/// The caller's autonomy level does not admit the tool's impact class (`[policy]`).
#[cfg_attr(
    not(feature = "server"),
    allow(dead_code, reason = "used by the tool dispatch of the MCP server")
)]
pub const POLICY_DENIED: &str = "policy_denied";

/// The code of a refusal caused by the desktop's state. `Available` refuses nothing; it maps
/// to `ok` so the function is total.
pub fn for_state(state: &State) -> &'static str {
    match state {
        State::Available => OK,
        State::Executing => BUSY,
        State::PausedByHuman { .. } => HUMAN_PAUSED,
        State::SessionLocked { .. } => SESSION_LOCKED,
        State::SecureDesktop { .. } => SECURE_DESKTOP,
        State::EmergencyStop => EMERGENCY_STOP,
    }
}

/// The code of an action stopped while running. A cancellation is named first: it is the more
/// specific reason, and the emergency stop next, since it outranks the person's input.
pub fn for_stop(cancelled: bool, emergency: bool) -> &'static str {
    if cancelled {
        STOPPED_BY_PERSON
    } else if emergency {
        EMERGENCY_STOP
    } else {
        HUMAN_PAUSED
    }
}

/// The code a status has when nothing more specific is known.
pub fn for_status(status: Status) -> &'static str {
    match status {
        Status::Completed => OK,
        Status::Interrupted | Status::Partial => HUMAN_PAUSED,
        Status::Failed => FAILED,
        Status::Refused => INVALID,
    }
}

/// Gives a stored report its `code` when it has none (it was written by an earlier version),
/// from the status it recorded. A report that already has one is left as it is.
pub fn backfill(report: &mut Value) {
    if report.get("code").is_some() {
        return;
    }
    let code = match report.get("status").and_then(Value::as_str) {
        Some("completed") => OK,
        Some("interrupted" | "partial") => HUMAN_PAUSED,
        Some("refused") => INVALID,
        _ => FAILED,
    };
    if let Value::Object(map) = report {
        map.insert("code".into(), Value::String(code.into()));
    }
}

/// The answer when a request is refused before it reaches the engine: nothing was sent.
pub fn refused(action: &str, detail: String) -> Value {
    refusal(action, INVALID, detail)
}

/// A refusal with a code of its own: nothing was sent.
pub fn refusal(action: &str, code: &'static str, detail: String) -> Value {
    json!({
        "action": action,
        "status": "refused",
        "code": code,
        "detail": detail,
    })
}

/// A failure of the engine itself, not of the request: something was attempted and did not work.
#[cfg_attr(
    not(feature = "capture"),
    allow(dead_code, reason = "used by the capture and the tool dispatch")
)]
pub fn failure(action: &str, detail: String) -> Value {
    json!({
        "action": action,
        "status": "failed",
        "code": FAILED,
        "detail": detail,
    })
}

/// Runs `work` as its own task and waits for it. When the caller's future is dropped (a client
/// that cancels, a connection that closes), the task keeps running to its end, so what `work`
/// holds (the scheduler turn, the border, the recording) is released only when it is finished.
/// `None` when the task panicked.
pub async fn to_end<F>(work: F) -> Option<F::Output>
where
    F: Future + Send + 'static,
    F::Output: Send + 'static,
{
    tokio::spawn(work).await.ok()
}

/// Marks execution number `running` to be ended; 0 means none is running and marks nothing.
/// Numbers only grow, and the mark keeps the highest: a late call that saw an earlier
/// execution cannot erase the mark of a later one. Returns whether an execution was named.
pub fn mark_cancel(cancel: &std::sync::atomic::AtomicU64, running: u64) -> bool {
    if running != 0 {
        cancel.fetch_max(running, std::sync::atomic::Ordering::AcqRel);
    }
    running != 0
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
    use std::time::Duration;

    use super::*;

    #[test]
    fn a_late_cancel_of_an_earlier_execution_keeps_the_later_mark() {
        let cancel = AtomicU64::new(0);
        assert!(!mark_cancel(&cancel, 0));
        assert_eq!(cancel.load(Ordering::Acquire), 0);
        assert!(mark_cancel(&cancel, 2));
        // A call that read execution 1 before it ended writes only now.
        assert!(mark_cancel(&cancel, 1));
        assert_eq!(cancel.load(Ordering::Acquire), 2);
    }

    #[test]
    fn each_state_has_its_code() {
        assert_eq!(for_state(&State::Available), "ok");
        assert_eq!(for_state(&State::Executing), "busy");
        assert_eq!(
            for_state(&State::PausedByHuman { resumes_in_ms: 1 }),
            "human_paused"
        );
        assert_eq!(
            for_state(&State::SessionLocked {
                desktop: "Winlogon".into()
            }),
            "session_locked"
        );
        assert_eq!(for_state(&State::EmergencyStop), "emergency_stop");
    }

    #[test]
    fn every_code_is_its_own_word_and_the_new_ones_are_spelled_as_agents_read_them() {
        let all = [
            OK,
            HUMAN_PAUSED,
            STOPPED_BY_PERSON,
            EMERGENCY_STOP,
            SESSION_LOCKED,
            SECURE_DESKTOP,
            BUSY,
            INVALID,
            FAILED,
            TOOL_NOT_ALLOWED,
            POLICY_DENIED,
            ELEVATED_WINDOW,
            FOREGROUND_REFUSED,
            DESKTOP_BUSY,
        ];
        let distinct: std::collections::BTreeSet<&str> = all.into_iter().collect();
        assert_eq!(distinct.len(), all.len(), "a code twice");
        assert_eq!(ELEVATED_WINDOW, "elevated_window");
        assert_eq!(FOREGROUND_REFUSED, "foreground_refused");
        assert_eq!(DESKTOP_BUSY, "desktop_busy");
    }

    #[test]
    fn a_stop_names_the_most_specific_reason() {
        assert_eq!(for_stop(false, false), "human_paused");
        assert_eq!(for_stop(false, true), "emergency_stop");
        assert_eq!(for_stop(true, false), "stopped_by_person");
        assert_eq!(for_stop(true, true), "stopped_by_person");
    }

    #[test]
    fn each_status_has_a_default_code() {
        assert_eq!(for_status(Status::Completed), "ok");
        assert_eq!(for_status(Status::Interrupted), "human_paused");
        assert_eq!(for_status(Status::Partial), "human_paused");
        assert_eq!(for_status(Status::Failed), "failed");
        assert_eq!(for_status(Status::Refused), "invalid");
    }

    #[test]
    fn a_refusal_before_the_engine_is_invalid() {
        let r = refused("keyboard_press_keys", "no such key".into());
        assert_eq!(r["status"], "refused");
        assert_eq!(r["code"], "invalid");
        assert_eq!(r["action"], "keyboard_press_keys");
    }

    #[test]
    fn a_stored_report_without_a_code_gets_one_from_its_status() {
        for (status, code) in [
            ("completed", "ok"),
            ("interrupted", "human_paused"),
            ("partial", "human_paused"),
            ("refused", "invalid"),
            ("failed", "failed"),
        ] {
            let mut report = json!({ "status": status });
            backfill(&mut report);
            assert_eq!(report["code"], code, "{status}");
        }
        let mut kept = json!({ "status": "partial", "code": "stopped_by_person" });
        backfill(&mut kept);
        assert_eq!(kept["code"], "stopped_by_person");
    }

    /// The defect of BUG-009: a dropped caller must not free what the work holds. The work
    /// ends only when the test lets it, so no timing decides the result.
    #[tokio::test]
    async fn dropped_work_keeps_its_turn_until_it_ends() {
        let turn = Arc::new(tokio::sync::Mutex::new(()));
        let finished = Arc::new(AtomicBool::new(false));
        let (held_tx, held_rx) = tokio::sync::oneshot::channel();
        let (release_tx, release_rx) = tokio::sync::oneshot::channel::<()>();
        let work = {
            let turn = Arc::clone(&turn);
            let finished = Arc::clone(&finished);
            async move {
                let _turn = turn.lock().await;
                let _ = held_tx.send(());
                let _ = release_rx.await;
                finished.store(true, Ordering::Release);
            }
        };
        let caller = tokio::spawn(to_end(work));
        held_rx.await.unwrap();
        // The caller goes away while the work is in the middle.
        caller.abort();
        let _ = caller.await;
        assert!(
            turn.try_lock().is_err(),
            "the turn was free while the work had not ended"
        );
        release_tx
            .send(())
            .expect("the work was dropped with its caller");
        // A second action gets the turn only after the first has ended.
        let _second = tokio::time::timeout(Duration::from_secs(5), turn.lock())
            .await
            .expect("the turn was never released");
        assert!(finished.load(Ordering::Acquire));
    }
}
