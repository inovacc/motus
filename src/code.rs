//! The fixed `code` every report carries, so a caller branches on one value instead of reading
//! `detail`. The vocabulary is the one of `docs/designs/motus-one-product.md`, "Codes".

use std::future::Future;

use serde_json::{Value, json};

use crate::desktop::{State, Status};

/// Every event was delivered.
pub const OK: &str = "ok";
/// The person's own input stopped or blocked the action.
pub const HUMAN_PAUSED: &str = "human_paused";
/// The running operation was cancelled for its caller.
pub const STOPPED_BY_PERSON: &str = "stopped_by_person";
/// The emergency stop is on.
pub const EMERGENCY_STOP: &str = "emergency_stop";
/// The input desktop is locked or secure.
pub const SESSION_LOCKED: &str = "session_locked";
/// Another action holds the desktop.
pub const BUSY: &str = "busy";
/// The request itself cannot be carried out as written.
pub const INVALID: &str = "invalid";
/// Windows refused, or the result did not match.
pub const FAILED: &str = "failed";

/// The code of a refusal caused by the desktop's state. `Available` refuses nothing; it maps
/// to `ok` so the function is total.
pub fn for_state(state: &State) -> &'static str {
    match state {
        State::Available => OK,
        State::Executing => BUSY,
        State::PausedByHuman { .. } => HUMAN_PAUSED,
        State::SessionLocked { .. } => SESSION_LOCKED,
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

/// The answer when a request is refused before it reaches the engine: nothing was sent.
pub fn refused(action: &'static str, detail: String) -> Value {
    json!({
        "action": action,
        "status": "refused",
        "code": INVALID,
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

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::Duration;

    use super::*;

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

    /// The defect of BUG-009: a dropped caller must not free what the work holds.
    #[tokio::test]
    async fn dropped_work_keeps_its_turn_until_it_ends() {
        let turn = Arc::new(tokio::sync::Mutex::new(()));
        let finished = Arc::new(AtomicBool::new(false));
        let (held_tx, held_rx) = tokio::sync::oneshot::channel();
        let work = {
            let turn = Arc::clone(&turn);
            let finished = Arc::clone(&finished);
            async move {
                let _turn = turn.lock().await;
                let _ = held_tx.send(());
                tokio::time::sleep(Duration::from_millis(150)).await;
                finished.store(true, Ordering::Release);
            }
        };
        let caller = tokio::spawn(to_end(work));
        held_rx.await.unwrap();
        // The caller goes away while the work is in the middle.
        caller.abort();
        let _ = caller.await;
        // A second action waits for the turn; it gets it only after the first has ended.
        let _second = turn.lock().await;
        assert!(
            finished.load(Ordering::Acquire),
            "the turn was free before the first work ended"
        );
    }
}
