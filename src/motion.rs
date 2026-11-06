//! The pointer's path from where it is to where it must end, as a list of timed positions.
//!
//! A movement has the phases a hand produces: a curved primary sweep with minimum-jerk speed
//! (slow start, fast middle, slow end, skewed differently every time) that arrives a few
//! pixels off target, a short evaluation pause, sometimes an intermediate correction, and a
//! final short approach that ends **exactly** on the target. Everything is drawn from a
//! seedable [`Rng`], so tests replay a movement step for step.
//!
//! The planner is pure: it never touches the OS. The executor walks the steps and checks for
//! human input between each.

use crate::rng::Rng;

/// The interval between pointer updates during a sweep, in milliseconds (≈125 Hz, the rate of
/// an ordinary USB mouse).
const TICK_MS: f64 = 8.0;

/// What part of the movement a step belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    Primary,
    Pause,
    Correction,
    Final,
}

/// Put the pointer at `(x, y)`, then wait `wait_ms` before the next step.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Step {
    pub x: i32,
    pub y: i32,
    pub wait_ms: u32,
    pub phase: Phase,
}

/// Where the pointer may go: the virtual desktop, inclusive bounds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Bounds {
    pub min_x: i32,
    pub min_y: i32,
    pub max_x: i32,
    pub max_y: i32,
}

impl Bounds {
    fn clamp(&self, x: f64, y: f64) -> (i32, i32) {
        (
            (x.round() as i32).clamp(self.min_x, self.max_x),
            (y.round() as i32).clamp(self.min_y, self.max_y),
        )
    }
}

#[derive(Debug, Clone, Copy)]
struct P {
    x: f64,
    y: f64,
}

impl P {
    fn of(p: (i32, i32)) -> Self {
        Self {
            x: f64::from(p.0),
            y: f64::from(p.1),
        }
    }
    fn dist(self, o: Self) -> f64 {
        ((self.x - o.x).powi(2) + (self.y - o.y).powi(2)).sqrt()
    }
}

/// Plans a movement from `from` to `to`. The last step is always exactly `to`; every step lies
/// inside `bounds`. `to` must already be inside `bounds` (the caller validates it).
pub fn plan(from: (i32, i32), to: (i32, i32), bounds: Bounds, rng: &mut Rng) -> Vec<Step> {
    let start = P::of(from);
    let target = P::of(to);
    let distance = start.dist(target);
    let mut steps = Vec::new();
    if distance < 0.5 {
        push(&mut steps, &bounds, target, 0, Phase::Final);
        return steps;
    }

    // Phase A/B: a sweep to a point a little off the target. Short hops land directly.
    let miss = if distance < 12.0 {
        0.0
    } else {
        (distance * rng.range(0.006, 0.02)).clamp(1.5, 11.0)
    };
    let angle = rng.range(0.0, std::f64::consts::TAU);
    let arrival = P {
        x: target.x + miss * angle.cos(),
        y: target.y + miss * angle.sin(),
    };
    let duration = (90.0 + 120.0 * (1.0 + distance / 10.0).log2()) * rng.range(0.85, 1.25);
    sweep(
        &mut steps,
        &bounds,
        start,
        arrival,
        duration,
        rng,
        Phase::Primary,
    );

    let arrived = steps.last().map_or(arrival, |s| P::of((s.x, s.y)));
    if arrived.dist(target) >= 0.5 {
        // Phase C: look, judge the miss.
        hold(&mut steps, rng.range(60.0, 220.0));
        let mut here = arrived;
        // Phase E: sometimes a first correction that still does not land.
        if miss > 4.0 && rng.chance(0.35) {
            let keep = rng.range(0.15, 0.4);
            let mid = P {
                x: target.x + (here.x - target.x) * keep + rng.range(-1.0, 1.0),
                y: target.y + (here.y - target.y) * keep + rng.range(-1.0, 1.0),
            };
            sweep(
                &mut steps,
                &bounds,
                here,
                mid,
                rng.range(70.0, 150.0),
                rng,
                Phase::Correction,
            );
            hold(&mut steps, rng.range(40.0, 130.0));
            here = steps.last().map_or(mid, |s| P::of((s.x, s.y)));
        }
        // Phase D/F: the final approach.
        let d = here.dist(target);
        let t = (55.0 + d * 6.0).min(180.0) * rng.range(0.85, 1.2);
        sweep(&mut steps, &bounds, here, target, t, rng, Phase::Final);
    }

    // Exactness is the contract; the sweep rounds, so pin the end.
    match steps.last_mut() {
        Some(last) if (last.x, last.y) == to => last.wait_ms = 0,
        _ => push(&mut steps, &bounds, target, 0, Phase::Final),
    }
    steps
}

/// The total time a plan takes, in milliseconds.
#[cfg(test)]
pub fn duration_ms(steps: &[Step]) -> u64 {
    steps.iter().map(|s| u64::from(s.wait_ms)).sum()
}

fn sweep(
    steps: &mut Vec<Step>,
    bounds: &Bounds,
    a: P,
    b: P,
    duration_ms: f64,
    rng: &mut Rng,
    phase: Phase,
) {
    let d = a.dist(b);
    if d < 0.5 {
        return;
    }
    let (ux, uy) = ((b.x - a.x) / d, (b.y - a.y) / d);
    let (nx, ny) = (-uy, ux);
    // A hand's path bows to one side; the bow grows with distance but stays bounded.
    let bend = (rng.range(-0.18, 0.18) * d).clamp(-220.0, 220.0);
    let c1 = P {
        x: a.x + ux * d * rng.range(0.22, 0.4) + nx * bend * rng.range(0.6, 1.0),
        y: a.y + uy * d * rng.range(0.22, 0.4) + ny * bend * rng.range(0.6, 1.0),
    };
    let c2 = P {
        x: a.x + ux * d * rng.range(0.6, 0.82) + nx * bend * rng.range(0.25, 0.7),
        y: a.y + uy * d * rng.range(0.6, 0.82) + ny * bend * rng.range(0.25, 0.7),
    };
    // Skewing time before the minimum-jerk profile moves the speed peak earlier or later.
    let skew = rng.range(0.82, 1.18);
    // A slow, small tremor across the path, zero at both ends.
    let tremor = (d / 400.0).min(0.9) * rng.range(0.3, 1.0);
    let freq = rng.range(1.2, 3.2);
    let shift = rng.range(0.0, std::f64::consts::TAU);

    let n = ((duration_ms / TICK_MS).round() as usize).max(2);
    let mut spent = 0.0;
    for i in 1..=n {
        let t = i as f64 / n as f64;
        let u = t.powf(skew);
        let s = u * u * u * (10.0 - 15.0 * u + 6.0 * u * u);
        let mut p = bezier(a, c1, c2, b, s);
        let w = tremor
            * (std::f64::consts::PI * s).sin()
            * (freq * std::f64::consts::TAU * s + shift).sin();
        p.x += nx * w;
        p.y += ny * w;
        let at = duration_ms * t;
        let wait = (at - spent).max(1.0);
        spent += wait;
        push(steps, bounds, p, wait.round() as u32, phase);
    }
}

fn bezier(a: P, c1: P, c2: P, b: P, s: f64) -> P {
    let r = 1.0 - s;
    let (k0, k1, k2, k3) = (r * r * r, 3.0 * r * r * s, 3.0 * r * s * s, s * s * s);
    P {
        x: k0 * a.x + k1 * c1.x + k2 * c2.x + k3 * b.x,
        y: k0 * a.y + k1 * c1.y + k2 * c2.y + k3 * b.y,
    }
}

fn hold(steps: &mut [Step], ms: f64) {
    if let Some(last) = steps.last_mut() {
        last.wait_ms = last.wait_ms.saturating_add(ms.round() as u32);
        if last.phase == Phase::Primary {
            last.phase = Phase::Pause;
        }
    }
}

/// Appends a step, folding it into the previous one when rounding put both on one pixel.
fn push(steps: &mut Vec<Step>, bounds: &Bounds, p: P, wait_ms: u32, phase: Phase) {
    let (x, y) = bounds.clamp(p.x, p.y);
    if let Some(last) = steps.last_mut()
        && (last.x, last.y) == (x, y)
    {
        last.wait_ms = last.wait_ms.saturating_add(wait_ms);
        return;
    }
    steps.push(Step {
        x,
        y,
        wait_ms,
        phase,
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCREEN: Bounds = Bounds {
        min_x: -1920,
        min_y: 0,
        max_x: 2559,
        max_y: 1439,
    };

    fn jumps(from: (i32, i32), steps: &[Step]) -> Vec<f64> {
        let mut prev = P::of(from);
        steps
            .iter()
            .map(|s| {
                let p = P::of((s.x, s.y));
                let d = prev.dist(p);
                prev = p;
                d
            })
            .collect()
    }

    #[test]
    fn every_plan_ends_exactly_on_target() {
        let cases = [
            ((0, 0), (850, 420)),
            ((300, 650), (850, 420)),
            ((2500, 1400), (-1900, 5)),
            ((10, 10), (12, 11)),
            ((100, 100), (100, 100)),
            ((0, 0), (2559, 1439)),
            ((-1920, 0), (-1920, 1439)),
        ];
        for seed in 0..200 {
            let mut rng = Rng::seeded(seed);
            for (from, to) in cases {
                let steps = plan(from, to, SCREEN, &mut rng);
                let last = steps.last().expect("a plan always has a step");
                assert_eq!((last.x, last.y), to, "seed {seed} {from:?}->{to:?}");
                assert_eq!(last.wait_ms, 0);
            }
        }
    }

    #[test]
    fn steps_stay_on_the_desktop_near_edges() {
        for seed in 0..200 {
            let mut rng = Rng::seeded(seed);
            for (from, to) in [((0, 0), (2559, 0)), ((2559, 1439), (-1920, 1439))] {
                for s in plan(from, to, SCREEN, &mut rng) {
                    assert!((SCREEN.min_x..=SCREEN.max_x).contains(&s.x));
                    assert!((SCREEN.min_y..=SCREEN.max_y).contains(&s.y));
                }
            }
        }
    }

    #[test]
    fn a_seed_replays_and_seeds_differ() {
        let a = plan((300, 650), (850, 420), SCREEN, &mut Rng::seeded(11));
        let b = plan((300, 650), (850, 420), SCREEN, &mut Rng::seeded(11));
        let c = plan((300, 650), (850, 420), SCREEN, &mut Rng::seeded(12));
        assert_eq!(a, b);
        assert_ne!(a, c);
    }

    #[test]
    fn long_moves_are_smooth_not_teleports() {
        for seed in 0..100 {
            let from = (0, 0);
            let steps = plan(from, (1800, 900), SCREEN, &mut Rng::seeded(seed));
            assert!(steps.len() > 30, "seed {seed}: {} steps", steps.len());
            let worst = jumps(from, &steps).into_iter().fold(0.0, f64::max);
            // ~2000 px over >= 60 ticks: a minimum-jerk peak is ~2x the mean step.
            assert!(worst < 160.0, "seed {seed}: a {worst:.0} px jump");
        }
    }

    #[test]
    fn speed_rises_then_falls() {
        let from = (0, 0);
        let steps = plan(from, (1500, 0), SCREEN, &mut Rng::seeded(3));
        let primary: Vec<f64> = jumps(from, &steps)
            .into_iter()
            .zip(&steps)
            .filter(|(_, s)| s.phase == Phase::Primary)
            .map(|(d, _)| d)
            .collect();
        let n = primary.len();
        let early: f64 = primary[..n / 8].iter().sum::<f64>() / (n / 8) as f64;
        let middle: f64 = primary[3 * n / 8..5 * n / 8].iter().sum::<f64>() / (n / 4) as f64;
        let late: f64 = primary[7 * n / 8..].iter().sum::<f64>() / (n - 7 * n / 8) as f64;
        assert!(middle > 2.0 * early, "early {early:.1} middle {middle:.1}");
        assert!(middle > 2.0 * late, "late {late:.1} middle {middle:.1}");
    }

    #[test]
    fn paths_curve_and_vary() {
        let mut bows = Vec::new();
        for seed in 0..50 {
            let steps = plan((0, 500), (2000, 500), SCREEN, &mut Rng::seeded(seed));
            let bow = steps.iter().map(|s| (s.y - 500).abs()).max().unwrap_or(0);
            bows.push(bow);
        }
        assert!(bows.iter().filter(|&&b| b > 20).count() > 25, "{bows:?}");
        bows.sort_unstable();
        bows.dedup();
        assert!(bows.len() > 20, "too few distinct shapes: {bows:?}");
    }

    #[test]
    fn long_moves_usually_correct_before_landing() {
        let mut corrected = 0;
        let mut extra = 0;
        for seed in 0..200 {
            let steps = plan((100, 100), (1600, 900), SCREEN, &mut Rng::seeded(seed));
            if steps.iter().any(|s| s.phase == Phase::Pause) {
                corrected += 1;
            }
            if steps.iter().any(|s| s.phase == Phase::Correction) {
                extra += 1;
            }
        }
        assert!(corrected > 180, "{corrected}");
        assert!(extra > 20 && extra < 150, "{extra}");
    }

    #[test]
    fn duration_grows_with_distance_and_varies() {
        let avg = |to: (i32, i32)| -> f64 {
            (0..100)
                .map(|s| duration_ms(&plan((0, 0), to, SCREEN, &mut Rng::seeded(s))) as f64)
                .sum::<f64>()
                / 100.0
        };
        let short = avg((60, 0));
        let long = avg((2000, 0));
        assert!(long > short * 1.6, "short {short:.0} long {long:.0}");
        let spread: Vec<u64> = (0..20)
            .map(|s| duration_ms(&plan((0, 0), (1000, 300), SCREEN, &mut Rng::seeded(s))))
            .collect();
        let (lo, hi) = (spread.iter().min().unwrap(), spread.iter().max().unwrap());
        assert!(*hi as f64 > *lo as f64 * 1.2, "{spread:?}");
    }

    #[test]
    fn tiny_hops_land_directly() {
        let steps = plan((500, 500), (505, 503), SCREEN, &mut Rng::seeded(1));
        assert!(steps.iter().all(|s| s.phase != Phase::Pause));
        assert_eq!(plan((5, 5), (5, 5), SCREEN, &mut Rng::seeded(1)).len(), 1);
    }
}
