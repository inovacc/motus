//! A small seedable PRNG (SplitMix64). Motion and typing draw from it so a seed reproduces a
//! run exactly in tests; production seeds it from the OS.

/// SplitMix64: fast, full-period over u64, and good enough statistically for animation jitter.
/// Not for secrets.
#[derive(Debug, Clone)]
pub struct Rng(u64);

impl Rng {
    /// A fixed sequence, for tests that replay a movement or a reported typing plan.
    #[cfg(test)]
    pub fn seeded(seed: u64) -> Self {
        Self(seed)
    }

    /// The seed that reproduces this generator from here on: `Rng::seeded(r.seed())`. A typing
    /// report carries it as `typing_seed` so a mismatch can be replayed.
    #[cfg_attr(
        not(windows),
        allow(dead_code, reason = "read by the Windows typing path only")
    )]
    pub fn seed(&self) -> u64 {
        self.0
    }

    /// Seeded from the OS; falls back to the clock if the OS source is unavailable, which only
    /// affects how varied the animation is, never correctness.
    pub fn from_entropy() -> Self {
        let mut bytes = [0u8; 8];
        if getrandom::fill(&mut bytes).is_ok() {
            Self(u64::from_le_bytes(bytes))
        } else {
            let nanos = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos() as u64);
            Self(nanos)
        }
    }

    pub fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// Uniform in `[0, 1)`.
    pub fn unit(&mut self) -> f64 {
        (self.next_u64() >> 11) as f64 / (1u64 << 53) as f64
    }

    /// Uniform in `[lo, hi)`.
    pub fn range(&mut self, lo: f64, hi: f64) -> f64 {
        lo + (hi - lo) * self.unit()
    }

    /// True with probability `p`.
    pub fn chance(&mut self, p: f64) -> bool {
        self.unit() < p
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_seed_same_sequence() {
        let mut a = Rng::seeded(42);
        let mut b = Rng::seeded(42);
        for _ in 0..100 {
            assert_eq!(a.next_u64(), b.next_u64());
        }
    }

    #[test]
    fn a_reported_seed_replays_the_typing_plan() {
        // What do_type does: seed from the OS, record the seed, plan. Replaying from the
        // recorded seed must give the same keys and waits.
        let layout = crate::keyboard::Layout::new(crate::keyboard::LayoutId::Abnt2);
        let text = "Motus plugin: hello from the subagent, typed twice the same way.";
        for _ in 0..50 {
            let mut live = Rng::from_entropy();
            let seed = live.seed();
            let first = crate::typing::plan(
                text,
                &layout,
                crate::typing::Profile::Multi,
                true,
                &mut live,
            );
            let again = crate::typing::plan(
                text,
                &layout,
                crate::typing::Profile::Multi,
                true,
                &mut Rng::seeded(seed),
            );
            assert_eq!(first, again, "seed {seed}");
        }
    }

    #[test]
    fn unit_stays_in_range_and_spreads() {
        let mut r = Rng::seeded(7);
        let mut low = 0;
        for _ in 0..10_000 {
            let u = r.unit();
            assert!((0.0..1.0).contains(&u));
            if u < 0.5 {
                low += 1;
            }
        }
        assert!((4_500..5_500).contains(&low), "{low}");
    }

    #[test]
    fn range_and_chance() {
        let mut r = Rng::seeded(9);
        for _ in 0..1000 {
            let v = r.range(-2.0, 3.0);
            assert!((-2.0..3.0).contains(&v));
        }
        assert!(!r.chance(0.0));
        assert!(r.chance(1.0));
    }

    #[test]
    fn entropy_seeds_differ() {
        assert_ne!(
            Rng::from_entropy().next_u64(),
            Rng::from_entropy().next_u64()
        );
    }
}
