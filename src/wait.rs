//! `wait`: lets time pass without touching the desktop. It is not an action: it takes no
//! scheduler turn, shows no border, records no clip and sends no input, so it runs in every
//! state. It ends early only on the emergency stop. An agent uses it while an application
//! finishes something, instead of moving the pointer to pass time (BUG-006).

use std::time::Duration;

use tokio::time::Instant;

/// The longest wait one call may ask for.
pub const MAX_MS: u64 = 120_000;

/// How often the emergency stop is looked at while waiting.
const STEP: Duration = Duration::from_millis(50);

/// The whole time passed.
pub const ELAPSED: &str = "elapsed";

/// How a wait ended: the milliseconds that passed, and `elapsed` or `emergency_stop`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Ended {
    pub elapsed_ms: u64,
    pub by: &'static str,
}

/// Why `ms` cannot be waited, if it cannot.
pub fn refusal(ms: u64) -> Option<String> {
    (ms > MAX_MS).then(|| format!("ms must be at most {MAX_MS}; call wait again for longer"))
}

/// Waits `ms` milliseconds, looking at `stopped` first and then every 50 ms; ends at once
/// when it answers true. A stop turned on and off again between two looks is not seen. The
/// wait is never shorter than `ms`; on a starved runtime it is longer, and `elapsed_ms` says
/// by how much.
pub async fn run(ms: u64, stopped: impl Fn() -> bool) -> Ended {
    let started = Instant::now();
    let total = Duration::from_millis(ms);
    loop {
        let elapsed = started.elapsed();
        if stopped() {
            return Ended {
                elapsed_ms: millis(elapsed),
                by: crate::code::EMERGENCY_STOP,
            };
        }
        if elapsed >= total {
            return Ended {
                elapsed_ms: millis(elapsed),
                by: ELAPSED,
            };
        }
        tokio::time::sleep(STEP.min(total - elapsed)).await;
    }
}

fn millis(d: Duration) -> u64 {
    u64::try_from(d.as_millis()).unwrap_or(u64::MAX)
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU32, Ordering};

    use super::*;

    // The clock of these tests is paused: it moves only when the wait sleeps, so the times
    // are exact on any machine.

    #[tokio::test(start_paused = true)]
    async fn the_whole_time_passes_when_nothing_stops_it() {
        let ended = run(120, || false).await;
        assert_eq!(
            ended,
            Ended {
                elapsed_ms: 120,
                by: "elapsed"
            }
        );
    }

    #[tokio::test(start_paused = true)]
    async fn the_emergency_stop_ends_it_early() {
        let looks = AtomicU32::new(0);
        // Free at the first look, stopped from the second on: one step of 50 ms.
        let ended = run(60_000, || looks.fetch_add(1, Ordering::AcqRel) >= 1).await;
        assert_eq!(
            ended,
            Ended {
                elapsed_ms: 50,
                by: "emergency_stop"
            }
        );
    }

    #[tokio::test(start_paused = true)]
    async fn a_stop_already_on_ends_it_at_once() {
        let ended = run(60_000, || true).await;
        assert_eq!(
            ended,
            Ended {
                elapsed_ms: 0,
                by: "emergency_stop"
            }
        );
    }

    #[test]
    fn more_than_the_limit_is_refused() {
        assert!(refusal(MAX_MS).is_none());
        assert!(refusal(0).is_none());
        assert!(refusal(MAX_MS + 1).is_some());
    }
}
