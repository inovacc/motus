//! When the person is told who is using Motus: the rule, with no UI and no clock of its own.
//!
//! Each caller is remembered by its key with the time it last used Motus. The person is told
//! when a caller has no entry, or comes back after more than [`WINDOW_MS`] without using it;
//! never again while it keeps using it, however often (the window runs from its last use, not
//! from the last notice). Whoever the caller, at most one notice every [`FLOOR_MS`]: a caller
//! held back by that floor is not recorded, so its next use announces it, and a caller that
//! changes its name on every call cannot produce more than one notice per floor.

use std::collections::HashMap;

/// How long the same caller may be silent and still count as the one already announced: 5
/// minutes.
pub(crate) const WINDOW_MS: u64 = 5 * 60 * 1000;

/// The least time between two notices, whoever the callers: 10 seconds.
pub(crate) const FLOOR_MS: u64 = 10 * 1000;

/// The most callers remembered at once.
pub(crate) const MAX_CALLERS: usize = 16;

/// The callers announced and when each last used Motus, and when the last notice was shown.
#[derive(Debug, Default)]
pub(crate) struct Presence {
    seen: HashMap<String, u64>,
    last_notice: Option<u64>,
}

impl Presence {
    /// Records that the caller `key` uses Motus at `now_ms` (any monotonic clock, in
    /// milliseconds), and says whether the person is to be told: the key has no entry or its
    /// last use is more than [`WINDOW_MS`] old, and the last notice is at least [`FLOOR_MS`]
    /// old. A use that is not announced because of the floor is not recorded.
    pub(crate) fn note(&mut self, key: &str, now_ms: u64) -> bool {
        let due = self
            .seen
            .get(key)
            .is_none_or(|at| now_ms.saturating_sub(*at) > WINDOW_MS);
        if !due {
            // Still the caller already announced: its last use moves forward.
            if let Some(at) = self.seen.get_mut(key) {
                *at = now_ms;
            }
            return false;
        }
        if self
            .last_notice
            .is_some_and(|at| now_ms.saturating_sub(at) < FLOOR_MS)
        {
            return false;
        }
        if !self.seen.contains_key(key) && self.seen.len() >= MAX_CALLERS {
            self.make_room(now_ms);
        }
        self.seen.insert(key.to_owned(), now_ms);
        self.last_notice = Some(now_ms);
        true
    }

    /// Drops the entries unused for more than the window; when none is, the one used longest ago.
    fn make_room(&mut self, now_ms: u64) {
        self.seen
            .retain(|_, at| now_ms.saturating_sub(*at) <= WINDOW_MS);
        if self.seen.len() >= MAX_CALLERS
            && let Some(oldest) = self
                .seen
                .iter()
                .min_by_key(|(_, at)| **at)
                .map(|(key, _)| key.clone())
        {
            self.seen.remove(&oldest);
        }
    }

    #[cfg(test)]
    fn remembered(&self) -> usize {
        self.seen.len()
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
    fn a_b_a_b_inside_a_minute_announces_each_caller_once() {
        let mut presence = Presence::default();
        assert!(presence.note("a", 0));
        assert!(presence.note("b", 10 * SECOND), "B after the floor");
        assert!(!presence.note("a", 20 * SECOND));
        assert!(!presence.note("b", 30 * SECOND));
    }

    #[test]
    fn a_caller_arriving_inside_the_floor_is_held_back_then_announced() {
        let mut presence = Presence::default();
        assert!(presence.note("a", 0));
        assert!(!presence.note("b", SECOND), "inside the floor");
        assert!(
            presence.note("b", SECOND + 10 * SECOND),
            "held back is not recorded, so its next use announces it"
        );
    }

    #[test]
    fn a_caller_held_back_by_the_floor_is_not_recorded() {
        let mut presence = Presence::default();
        assert!(presence.note("a", 0));
        assert!(!presence.note("b", SECOND));
        assert_eq!(presence.remembered(), 1);
    }

    #[test]
    fn a_caller_changing_its_name_on_every_call_gets_one_notice_per_floor() {
        let mut presence = Presence::default();
        let told = (0..100)
            .filter(|n| presence.note(&format!("name-{n}"), n * SECOND))
            .count();
        assert_eq!(told, 10, "100 seconds, one notice every 10 s");
    }

    #[test]
    fn a_hundred_keys_in_one_second_announce_once_and_none_but_one_is_kept() {
        let mut presence = Presence::default();
        let told = (0..100)
            .filter(|n| presence.note(&format!("k{n}"), 5 * SECOND))
            .count();
        assert_eq!(told, 1);
        assert_eq!(presence.remembered(), 1);
    }

    #[test]
    fn the_map_never_holds_more_than_sixteen_callers() {
        let mut presence = Presence::default();
        for n in 0..100u64 {
            assert!(presence.note(&format!("k{n}"), n * FLOOR_MS));
            assert!(presence.remembered() <= MAX_CALLERS);
        }
        assert_eq!(presence.remembered(), MAX_CALLERS);
    }

    #[test]
    fn the_caller_unused_for_longest_is_the_one_dropped_when_all_are_recent() {
        let mut presence = Presence::default();
        for n in 0..MAX_CALLERS as u64 {
            assert!(presence.note(&format!("k{n}"), n * FLOOR_MS));
        }
        assert!(presence.note("new", MAX_CALLERS as u64 * FLOOR_MS));
        // k0 was the oldest and is gone, so it counts as a new caller (after the floor).
        assert!(presence.note("k0", (MAX_CALLERS as u64 + 1) * FLOOR_MS));
    }

    #[test]
    fn a_clock_that_goes_back_announces_nothing_extra_and_does_not_panic() {
        let mut presence = Presence::default();
        assert!(presence.note("a", 10 * MINUTE));
        assert!(!presence.note("a", 0));
        assert!(
            !presence.note("b", 0),
            "inside the floor of the first notice"
        );
        assert!(!presence.note("a", 0));
    }
}
