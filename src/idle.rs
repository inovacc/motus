//! Idle jiggle: after a configured quiet period with no input at all — not from the person, not
//! from an agent action, not from a previous jiggle — the pointer makes one small gesture and
//! comes back, so the session does not go idle while an agent is between tasks. The gesture is
//! a nudge of a couple of pixels or, with `gestures` on, sometimes a shake from side to side
//! or a few loops (`crate::gesture`).
//!
//! It never competes with anyone: it runs only when the desktop is `available`, takes the
//! scheduler only if it is free at that instant, and if the person touches anything between the
//! nudge and the return, it leaves the pointer to them.

/// When to jiggle and by how much.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Jiggle {
    pub after_ms: u64,
    pub pixels: i32,
    /// Whether the jiggle is sometimes a shake or a few loops instead of the nudge.
    pub gestures: bool,
}

#[cfg_attr(
    not(feature = "server"),
    allow(dead_code, reason = "used by the MCP server only")
)]
/// Whether a jiggle is due at `now`: the latest input of any kind is at least `after_ms` old.
pub fn due(
    now: u64,
    last_physical: u64,
    last_action: u64,
    last_jiggle: u64,
    after_ms: u64,
) -> bool {
    let latest = last_physical.max(last_action).max(last_jiggle);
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
        assert!(!due(100_000, 20_000, 0, 0, after));
        assert!(due(110_000, 20_000, 0, 0, after));
        // A recent agent action or a recent jiggle postpones it.
        assert!(!due(110_000, 20_000, 30_000, 0, after));
        assert!(!due(110_000, 20_000, 0, 25_000, after));
        assert!(due(200_000, 20_000, 30_000, 110_000, after));
        // A clock that is behind the last input never underflows into "due".
        assert!(!due(10, 20_000, 0, 0, after));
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
