//! Request rate limits: token buckets, one for requests that carry the valid bearer token and a
//! smaller one for everything else. A flood without the token is bounded by its own bucket and
//! never spends the authenticated client's budget (seen 2026-11-06 with one shared bucket: a
//! tokenless flood left the real client 3 answers out of 50). Pure arithmetic over a clock
//! passed in, so it is tested without waiting.

use std::collections::HashMap;

/// The authenticated client's budget: bursts of 60, 30 requests per second.
pub const AUTHED: Rate = Rate {
    burst: 60.0,
    per_second: 30.0,
};
/// Requests without a valid token: enough for a client to learn it is unauthorized.
pub const UNAUTHED: Rate = Rate {
    burst: 20.0,
    per_second: 10.0,
};

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rate {
    pub burst: f64,
    pub per_second: f64,
}

#[derive(Debug, Clone)]
pub struct Bucket {
    rate: Rate,
    tokens: f64,
    last_ms: u64,
}

impl Bucket {
    pub fn new(rate: Rate, now_ms: u64) -> Self {
        Self {
            rate,
            tokens: rate.burst,
            last_ms: now_ms,
        }
    }

    /// Takes one request's worth; `false` means answer 429.
    pub fn allow(&mut self, now_ms: u64) -> bool {
        let elapsed = now_ms.saturating_sub(self.last_ms) as f64 / 1000.0;
        self.last_ms = self.last_ms.max(now_ms);
        self.tokens = (self.tokens + elapsed * self.rate.per_second).min(self.rate.burst);
        if self.tokens >= 1.0 {
            self.tokens -= 1.0;
            true
        } else {
            false
        }
    }
}

/// The most identities ever kept.
const MAX_IDENTITIES: usize = 64;
/// How long an identity may sit unused before its bucket is dropped to make room.
const IDLE_MS: u64 = 60_000;

/// One bucket per caller identity (`Caller::rate_key`), so one caller's burst never spends
/// another's budget. Never more than 64 buckets: a new identity that finds the map full drops
/// those unused for 60 s (a dropped bucket comes back full, which is what an idle one would have
/// refilled to) and, when none is idle, the one used longest ago. A caller that changes identity
/// on every call therefore cannot grow the map; what it gains is a full bucket each time, which
/// is why a peer and its tasks share one identity and the HTTP layer keeps its own limit.
#[derive(Debug, Default)]
pub struct PerCaller {
    buckets: HashMap<String, (Bucket, u64)>,
}

impl PerCaller {
    /// Takes one request's worth from `key`'s bucket of `rate`; `false` means refuse as busy.
    pub fn allow(&mut self, key: &str, rate: Rate, now_ms: u64) -> bool {
        if !self.buckets.contains_key(key) && self.buckets.len() >= MAX_IDENTITIES {
            self.buckets
                .retain(|_, (_, used)| now_ms.saturating_sub(*used) < IDLE_MS);
            if self.buckets.len() >= MAX_IDENTITIES
                && let Some(oldest) = self
                    .buckets
                    .iter()
                    .min_by_key(|(_, (_, used))| *used)
                    .map(|(name, _)| name.clone())
            {
                self.buckets.remove(&oldest);
            }
        }
        let (bucket, used) = self
            .buckets
            .entry(key.to_owned())
            .or_insert_with(|| (Bucket::new(rate, now_ms), now_ms));
        *used = now_ms;
        bucket.allow(now_ms)
    }

    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.buckets.len()
    }
}

/// The two buckets, chosen by whether the request is authenticated.
#[derive(Debug, Clone)]
pub struct Limits {
    authed: Bucket,
    unauthed: Bucket,
}

impl Limits {
    pub fn new(now_ms: u64) -> Self {
        Self {
            authed: Bucket::new(AUTHED, now_ms),
            unauthed: Bucket::new(UNAUTHED, now_ms),
        }
    }

    pub fn allow(&mut self, authenticated: bool, now_ms: u64) -> bool {
        if authenticated {
            self.authed.allow(now_ms)
        } else {
            self.unauthed.allow(now_ms)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_burst_passes_then_the_rate_holds() {
        let mut b = Bucket::new(AUTHED, 0);
        assert!((0..60).all(|_| b.allow(0)));
        assert!(!b.allow(0), "61st request in the same instant");
        // 100 ms later three more fit (30 per second), not four.
        assert!((0..3).all(|_| b.allow(100)));
        assert!(!b.allow(100));
        // A long quiet refills to the burst size, never beyond.
        let mut n = 0;
        while b.allow(60_000) {
            n += 1;
        }
        assert_eq!(n, 60);
    }

    #[test]
    fn one_callers_burst_never_spends_anothers_budget() {
        let mut limits = PerCaller::default();
        assert!((0..60).all(|_| limits.allow("peer:lab", AUTHED, 0)));
        assert!(
            !limits.allow("peer:lab", AUTHED, 0),
            "the 61st in the same instant"
        );
        assert!(
            limits.allow("peer:other", AUTHED, 0),
            "another caller is unaffected"
        );
        assert!(limits.allow("local:stdio", AUTHED, 0));
    }

    #[test]
    fn identities_that_sat_idle_are_dropped_once_there_are_too_many() {
        let mut limits = PerCaller::default();
        for n in 0..64 {
            assert!(limits.allow(&format!("peer:p{n}"), AUTHED, 0));
        }
        assert_eq!(limits.len(), 64);
        // 61 s later, one of the old ones is used again, then a new one arrives.
        assert!(limits.allow("peer:p0", AUTHED, 61_000));
        assert!(limits.allow("peer:new", AUTHED, 61_000));
        assert_eq!(
            limits.len(),
            2,
            "the 63 idle ones are gone, the two used are kept"
        );
    }

    #[test]
    fn a_recently_used_identity_survives_the_cleanup_with_its_spent_budget() {
        let mut limits = PerCaller::default();
        for n in 0..63 {
            limits.allow(&format!("peer:p{n}"), AUTHED, 0);
        }
        while limits.allow("peer:busy", AUTHED, 100_000) {}
        // Full: the 63 idle ones go, `busy` was used this instant, stays, and stays empty.
        assert!(limits.allow("peer:fresh", AUTHED, 100_000));
        assert_eq!(limits.len(), 2);
        assert!(!limits.allow("peer:busy", AUTHED, 100_000));
    }

    /// A caller that changes identity on every call, all within the idle window.
    #[test]
    fn fresh_identities_never_grow_the_map_past_its_cap() {
        let mut limits = PerCaller::default();
        while limits.allow("peer:spent", AUTHED, 0) {}
        for n in 0..1000 {
            assert!(limits.allow(&format!("local:http:{n}"), AUTHED, 1));
            assert!(limits.len() <= 64, "{} buckets", limits.len());
        }
        // The one used longest ago went first.
        assert!(
            limits.allow("peer:spent", AUTHED, 1),
            "its bucket was dropped and came back full"
        );
    }

    #[test]
    fn a_clock_going_backwards_grants_nothing_extra() {
        let mut b = Bucket::new(AUTHED, 10_000);
        while b.allow(10_000) {}
        assert!(!b.allow(5_000));
        assert!(!b.allow(10_000));
        assert!(b.allow(10_034));
    }

    #[test]
    fn a_tokenless_flood_never_spends_the_authenticated_budget() {
        let mut l = Limits::new(0);
        // Ten seconds of 1000 tokenless requests per second, the client at 5 per second.
        let mut client_ok = 0;
        let mut flood_ok = 0;
        for ms in (0..10_000).step_by(1) {
            if l.allow(false, ms) {
                flood_ok += 1;
            }
            if ms % 200 == 0 && l.allow(true, ms) {
                client_ok += 1;
            }
        }
        assert_eq!(client_ok, 50, "the client lost requests to the flood");
        // The flood is bounded by its own bucket: burst plus rate times time.
        assert!(flood_ok <= 20 + 10 * 10 + 1, "{flood_ok}");
    }
}
