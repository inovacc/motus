//! When the person is told who is using Motus: the rule, with no UI and no clock of its own.
//!
//! The person is told when the caller that uses Motus changes, and when the same caller comes
//! back after more than [`WINDOW_MS`] without using it; never again while one caller keeps
//! using it, however often. The window runs from the caller's last use, not from the last
//! notice, so a caller that uses Motus every few minutes for an hour is announced once.

/// How long the same caller may be silent and still count as the one already announced: 5
/// minutes.
pub(crate) const WINDOW_MS: u64 = 5 * 60 * 1000;

/// The caller announced last and when it last used Motus.
#[derive(Debug, Default)]
pub(crate) struct Presence {
    last: Option<(String, u64)>,
}

impl Presence {
    /// Records that `label` uses Motus at `now_ms` (any monotonic clock, in milliseconds), and
    /// says whether the person is to be told: the label differs from the last one, or it is the
    /// same and more than [`WINDOW_MS`] passed since that caller's last use. Every call records
    /// `now_ms` as the label's last use.
    pub(crate) fn note(&mut self, label: &str, now_ms: u64) -> bool {
        let announce = match &self.last {
            Some((last, at)) if last == label => now_ms.saturating_sub(*at) > WINDOW_MS,
            _ => true,
        };
        match &mut self.last {
            Some((last, at)) if last == label => *at = now_ms,
            slot => *slot = Some((label.to_owned(), now_ms)),
        }
        announce
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SECOND: u64 = 1000;
    const MINUTE: u64 = 60 * SECOND;

    #[test]
    fn the_first_use_is_announced() {
        assert!(Presence::default().note("Claude Code", 0));
    }

    #[test]
    fn ten_uses_inside_five_minutes_announce_once() {
        let mut presence = Presence::default();
        let told = (0..10)
            .filter(|n| presence.note("Claude Code", n * 20 * SECOND))
            .count();
        assert_eq!(told, 1);
    }

    #[test]
    fn the_same_caller_after_five_minutes_and_a_second_of_silence_is_announced_again() {
        let mut presence = Presence::default();
        assert!(presence.note("Claude Code", 0));
        assert!(
            !presence.note("Claude Code", 5 * MINUTE),
            "exactly five minutes is still inside the window"
        );
        // The window is from the last use (5 min), so 5 min 1 s after that.
        assert!(presence.note("Claude Code", 5 * MINUTE + 5 * MINUTE + SECOND));
    }

    #[test]
    fn five_minutes_and_a_second_after_the_only_use_announces_again() {
        let mut presence = Presence::default();
        assert!(presence.note("Claude Code", 0));
        assert!(presence.note("Claude Code", 5 * MINUTE + SECOND));
    }

    #[test]
    fn a_use_every_four_minutes_for_an_hour_announces_once() {
        let mut presence = Presence::default();
        let told = (0..=15)
            .filter(|n| presence.note("Claude Code", n * 4 * MINUTE))
            .count();
        assert_eq!(
            told, 1,
            "the window runs from the last use, not the last notice"
        );
    }

    #[test]
    fn a_then_b_then_a_inside_a_minute_announces_three_times() {
        let mut presence = Presence::default();
        assert!(presence.note("a", 0));
        assert!(presence.note("b", 10 * SECOND));
        assert!(presence.note("a", 20 * SECOND));
    }

    #[test]
    fn a_clock_that_goes_back_does_not_announce_by_itself() {
        let mut presence = Presence::default();
        assert!(presence.note("a", 10 * MINUTE));
        assert!(!presence.note("a", 0));
    }
}
