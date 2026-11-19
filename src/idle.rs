//! Idle jiggle: after a configured quiet period with no input at all — not from the person, not
//! from an agent action, not from a previous jiggle — the pointer moves a couple of pixels and
//! comes back, so the session does not go idle while an agent is between tasks.
//!
//! It never competes with anyone: it runs only when the desktop is `available`, takes the
//! scheduler only if it is free at that instant, and if the person touches anything between the
//! nudge and the return, it leaves the pointer to them.
//!
//! "Mantener activo" in the tray menu turns the jiggle on even when the configuration has it
//! off, at 60 s and 2 px ([`effective`]); the same rules apply.

/// When to jiggle and by how much.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Jiggle {
    pub after_ms: u64,
    pub pixels: i32,
}

/// The quiet period of the jiggle "Mantener activo" turns on when the configuration has none.
pub const KEEP_AWAKE_AFTER_MS: u64 = 60_000;
/// The nudge of that jiggle, in pixels.
pub const KEEP_AWAKE_PIXELS: i32 = 2;

#[cfg_attr(
    not(feature = "server"),
    allow(dead_code, reason = "used by the MCP server only")
)]
/// Which jiggle applies: the configured one when there is one, whatever keep-awake says; with
/// none configured, 60 s and 2 px while keep-awake is on, and no jiggle while it is off.
pub fn effective(configured: Option<Jiggle>, keep_awake: bool) -> Option<Jiggle> {
    configured.or_else(|| {
        keep_awake.then_some(Jiggle {
            after_ms: KEEP_AWAKE_AFTER_MS,
            pixels: KEEP_AWAKE_PIXELS,
        })
    })
}

#[cfg_attr(
    not(feature = "server"),
    allow(dead_code, reason = "used by the MCP server only")
)]
/// Whether a jiggle is due at `now`: the latest input of any kind is at least `after_ms` old.
/// `last_held` is when the session was last seen locked or away; it counts as input, so a
/// session that just came back gets a full quiet period first.
pub fn due(
    now: u64,
    last_physical: u64,
    last_action: u64,
    last_jiggle: u64,
    last_held: u64,
    after_ms: u64,
) -> bool {
    let latest = last_physical
        .max(last_action)
        .max(last_jiggle)
        .max(last_held);
    now.saturating_sub(latest) >= after_ms
}

#[cfg_attr(
    not(feature = "server"),
    allow(dead_code, reason = "used by the MCP server only")
)]
/// The nudge target for a pointer at `x`: `pixels` to the right, or to the left when that would
/// leave the virtual screen whose columns are `left..left + width`.
pub fn nudge_x(x: i32, pixels: i32, left: i32, width: i32) -> i32 {
    if x + pixels < left + width {
        x + pixels
    } else {
        x - pixels
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn due_only_after_every_kind_of_input_is_quiet() {
        let after = 90_000;
        assert!(!due(100_000, 20_000, 0, 0, 0, after));
        assert!(due(110_000, 20_000, 0, 0, 0, after));
        // A recent agent action or a recent jiggle postpones it.
        assert!(!due(110_000, 20_000, 30_000, 0, 0, after));
        assert!(!due(110_000, 20_000, 0, 25_000, 0, after));
        assert!(due(200_000, 20_000, 30_000, 110_000, 0, after));
        // A clock that is behind the last input never underflows into "due".
        assert!(!due(10, 20_000, 0, 0, 0, after));
    }

    #[test]
    fn a_session_that_was_locked_gets_a_full_quiet_period_after_it_returns() {
        let after = 90_000;
        // Everything else is long quiet, but the session was last seen locked at 500_000.
        assert!(!due(500_001, 0, 0, 0, 500_000, after));
        assert!(!due(589_999, 0, 0, 0, 500_000, after));
        assert!(due(590_000, 0, 0, 0, 500_000, after));
    }

    #[test]
    fn keep_awake_turns_on_a_jiggle_only_where_none_is_configured() {
        let configured = Jiggle {
            after_ms: 90_000,
            pixels: 3,
        };
        let fallback = Jiggle {
            after_ms: 60_000,
            pixels: 2,
        };
        // Configured and keep-awake off or on: the configured values, unchanged.
        assert_eq!(effective(Some(configured), false), Some(configured));
        assert_eq!(effective(Some(configured), true), Some(configured));
        // Not configured: nothing while off, 60 s and 2 px while on.
        assert_eq!(effective(None, false), None);
        assert_eq!(effective(None, true), Some(fallback));
    }

    #[test]
    fn nudge_stays_on_the_desktop() {
        assert_eq!(nudge_x(100, 2, -177, 2097), 102);
        assert_eq!(nudge_x(1918, 2, -177, 2097), 1916);
        // The last column is -177 + 2097 - 1 = 1919: 1917 + 2 still fits.
        assert_eq!(nudge_x(1917, 2, -177, 2097), 1919);
        assert_eq!(nudge_x(1919, 2, -177, 2097), 1917);
        assert_eq!(nudge_x(1916, 2, -177, 2097), 1918);
        assert_eq!(nudge_x(-177, 2, -177, 2097), -175);
    }
}
