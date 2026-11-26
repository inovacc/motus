//! What the pointer does when the idle jiggle is due: one of the small things a person does
//! with a pointer at rest. A nudge of a couple of pixels; a quick shake from side to side, the
//! way someone looks for the pointer with a mouse, never an even zigzag (the strokes differ in
//! length and drift up and down); or a few loops, the way someone does it on a touchpad: an
//! oval that never closes on itself, whose ends do not meet, never a circle. Kind, size, speed
//! and shape are drawn from a seedable [`Rng`], so tests replay a gesture step for step.
//!
//! Every gesture ends exactly where it started: an agent that looked at the screen before the
//! gesture finds the pointer where it was. The planner is pure; the executor walks the steps
//! and gives the pointer up the moment the person touches anything, the emergency stop goes
//! on, or an agent action asks for its turn.

use std::f64::consts::{PI, TAU};

use crate::motion::Bounds;
use crate::rng::Rng;

/// The interval between pointer updates, in milliseconds (≈125 Hz, as in `motion`).
const TICK_MS: u32 = 8;

/// Which gesture a plan is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
    Nudge,
    Zigzag,
    Loops,
}

impl Kind {
    #[cfg_attr(
        not(feature = "server"),
        allow(dead_code, reason = "reported by the MCP server only")
    )]
    pub fn name(self) -> &'static str {
        match self {
            Kind::Nudge => "nudge",
            Kind::Zigzag => "zigzag",
            Kind::Loops => "loops",
        }
    }
}

/// Put the pointer at `(x, y)`, then wait `wait_ms` before the next step.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Step {
    pub x: i32,
    pub y: i32,
    pub wait_ms: u32,
}

/// One gesture: its kind and its timed positions. The last position is the starting point.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan {
    pub kind: Kind,
    pub steps: Vec<Step>,
}

/// The gesture for a pointer resting at `from`. `pixels` is how far a nudge goes. With
/// `varied` off the plan is always the nudge.
pub fn plan(from: (i32, i32), bounds: Bounds, pixels: i32, varied: bool, rng: &mut Rng) -> Plan {
    if !varied {
        return nudge(from, bounds, pixels);
    }
    let roll = rng.unit();
    if roll < 0.25 {
        nudge(from, bounds, pixels)
    } else if roll < 0.65 {
        zigzag(from, bounds, rng)
    } else {
        loops(from, bounds, rng).0
    }
}

/// How long a plan takes, in milliseconds.
#[cfg(test)]
pub fn duration_ms(plan: &Plan) -> u64 {
    plan.steps.iter().map(|s| u64::from(s.wait_ms)).sum()
}

fn nudge(from: (i32, i32), bounds: Bounds, pixels: i32) -> Plan {
    let width = bounds.max_x - bounds.min_x + 1;
    // On a desktop narrower than the nudge neither side fits: stay inside it.
    let x =
        crate::idle::nudge_x(from.0, pixels, bounds.min_x, width).clamp(bounds.min_x, bounds.max_x);
    Plan {
        kind: Kind::Nudge,
        steps: vec![
            Step {
                x,
                y: from.1,
                wait_ms: 60,
            },
            Step {
                x: from.0,
                y: from.1,
                wait_ms: 0,
            },
        ],
    }
}

/// A small gesture or a wide one, each half of the time: sizes in between are rarer than
/// either, as with a hand that either twitches or really looks for the pointer.
fn size(rng: &mut Rng, small: (f64, f64), large: (f64, f64)) -> f64 {
    if rng.chance(0.5) {
        rng.range(small.0, small.1)
    } else {
        rng.range(large.0, large.1)
    }
}

fn zigzag(from: (i32, i32), bounds: Bounds, rng: &mut Rng) -> Plan {
    let mut path = Path::new(from, bounds, rng.range(-0.35, 0.35));
    let reach = size(rng, (18.0, 60.0), (60.0, 170.0));
    let strokes = 3 + (rng.unit() * 5.0) as usize;
    let mut side = if rng.chance(0.5) { 1.0 } else { -1.0 };
    let mut at = (0.0, 0.0);
    for i in 0..strokes {
        // Each stroke reaches a different distance, a little less as the hand tires, and
        // ends higher or lower than the one before.
        let fade = 1.0 - 0.06 * i as f64;
        // Never level: every stroke climbs or drops by at least three pixels.
        let climb = reach * rng.range(0.1, 0.35_f64).max(3.0 / reach);
        let up = if rng.chance(0.5) { 1.0 } else { -1.0 };
        let to = (side * reach * fade * rng.range(0.6, 1.1), at.1 + up * climb);
        path.stroke(at, to, rng.range(70.0, 140.0), rng);
        at = to;
        side = -side;
    }
    path.home(at, rng);
    path.finish(Kind::Zigzag)
}

/// The loops of a "circle". No hand draws a circle: this is an oval that never closes. Each
/// turn is wider or narrower than the one before and its centre has moved, so a pass never
/// lands on the previous one, and the number of turns is never whole, so the loop ends away
/// from where it began.
#[derive(Debug, Clone, Copy)]
struct Loops {
    radius: f64,
    turns: f64,
    /// 1.0 or -1.0: which way round.
    direction: f64,
    /// Height over width, always below 1.
    flat: f64,
    /// How much of the radius a turn adds (or takes, when negative).
    growth: f64,
    /// How far the centre moves in one turn, in pixels.
    drift: (f64, f64),
    breath: f64,
    breath_rate: f64,
}

impl Loops {
    fn draw(rng: &mut Rng) -> Self {
        let radius = size(rng, (10.0, 32.0), (32.0, 95.0));
        let turns = 1.0 + (rng.unit() * 2.0).floor() + rng.range(0.15, 0.85);
        let direction = if rng.chance(0.5) { 1.0 } else { -1.0 };
        let flat = rng.range(0.55, 0.9);
        // At least four pixels between one pass and the next, however small the oval.
        let mut growth = rng.range(0.2, 0.3_f64).max(4.0 / radius);
        let shrinks = rng.chance(0.5);
        // It may close in only while enough of the oval is left at the end.
        if shrinks && growth * turns <= 0.6 {
            growth = -growth;
        }
        let drift = (
            growth.signum() * radius * rng.range(0.12, 0.3),
            radius * rng.range(-0.25, 0.25),
        );
        Self {
            radius,
            turns,
            direction,
            flat,
            growth,
            drift,
            breath: rng.range(0.03, 0.08),
            breath_rate: rng.range(0.7, 1.9),
        }
    }

    /// The position after `turns` turns, relative to the resting point, which is where the
    /// loop starts (on the rim, one radius from the first centre).
    fn at(&self, turns: f64) -> (f64, f64) {
        let angle = self.direction * TAU * turns;
        let r = self.radius
            * (1.0 + self.growth * turns + self.breath * (TAU * self.breath_rate * turns).sin());
        (
            -self.radius + self.drift.0 * turns + r * angle.cos(),
            self.drift.1 * turns + r * self.flat * angle.sin(),
        )
    }
}

/// The loops gesture, and how many of its steps are the loops themselves (the rest is the
/// stroke back to the resting point).
fn loops(from: (i32, i32), bounds: Bounds, rng: &mut Rng) -> (Plan, usize) {
    let mut path = Path::new(from, bounds, rng.range(0.0, TAU));
    let loops = Loops::draw(rng);
    let period_ms = rng.range(340.0, 620.0) + loops.radius * 1.5;
    let ticks = ((loops.turns * period_ms) / f64::from(TICK_MS))
        .round()
        .max(8.0) as usize;
    let mut at = (0.0, 0.0);
    for k in 1..=ticks {
        let t = k as f64 / ticks as f64;
        // Mostly steady, a little slower when it starts and when it ends.
        let along = 0.7 * t + 0.3 * ease(t);
        let p = loops.at(loops.turns * along);
        at = (p.0 + rng.range(-0.4, 0.4), p.1 + rng.range(-0.4, 0.4));
        path.push(at, TICK_MS);
    }
    let looped = path.steps.len();
    path.home(at, rng);
    (path.finish(Kind::Loops), looped)
}

/// Slow start, fast middle, slow end.
fn ease(t: f64) -> f64 {
    t * t * (3.0 - 2.0 * t)
}

/// Positions relative to the resting point, in a frame turned by `tilt`, written out as
/// screen pixels inside the bounds.
struct Path {
    from: (i32, i32),
    bounds: Bounds,
    cos: f64,
    sin: f64,
    steps: Vec<Step>,
}

impl Path {
    fn new(from: (i32, i32), bounds: Bounds, tilt: f64) -> Self {
        Self {
            from,
            bounds,
            cos: tilt.cos(),
            sin: tilt.sin(),
            steps: Vec::new(),
        }
    }

    /// Appends a position, folding it into the previous one when both land on one pixel.
    fn push(&mut self, p: (f64, f64), wait_ms: u32) {
        let x = f64::from(self.from.0) + p.0 * self.cos - p.1 * self.sin;
        let y = f64::from(self.from.1) + p.0 * self.sin + p.1 * self.cos;
        let x = (x.round() as i32).clamp(self.bounds.min_x, self.bounds.max_x);
        let y = (y.round() as i32).clamp(self.bounds.min_y, self.bounds.max_y);
        if let Some(last) = self.steps.last_mut()
            && (last.x, last.y) == (x, y)
        {
            last.wait_ms = last.wait_ms.saturating_add(wait_ms);
            return;
        }
        self.steps.push(Step { x, y, wait_ms });
    }

    /// One quick stroke from `a` to `b` in about `ms`: eased, slightly bowed, with the small
    /// unevenness of a hand.
    fn stroke(&mut self, a: (f64, f64), b: (f64, f64), ms: f64, rng: &mut Rng) {
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let length = (dx * dx + dy * dy).sqrt();
        let ticks = (ms / f64::from(TICK_MS)).round().max(2.0) as usize;
        let bow = length * rng.range(-0.08, 0.08);
        // The unit vector across the stroke, for the bow.
        let (nx, ny) = if length > 0.0 {
            (-dy / length, dx / length)
        } else {
            (0.0, 0.0)
        };
        for k in 1..=ticks {
            let t = k as f64 / ticks as f64;
            let s = ease(t);
            let lift = bow * (PI * t).sin();
            let shake = if k == ticks {
                0.0
            } else {
                rng.range(-0.6, 0.6)
            };
            self.push(
                (
                    a.0 + dx * s + nx * lift + shake,
                    a.1 + dy * s + ny * lift + shake,
                ),
                TICK_MS,
            );
        }
    }

    /// The stroke back to the resting point from `a`; a longer way takes longer.
    fn home(&mut self, a: (f64, f64), rng: &mut Rng) {
        let length = (a.0 * a.0 + a.1 * a.1).sqrt();
        let ms = rng.range(90.0, 170.0) + length * 0.6;
        self.stroke(a, (0.0, 0.0), ms, rng);
    }

    /// Ends the path exactly on the resting point.
    fn finish(mut self, kind: Kind) -> Plan {
        if self.steps.last().map(|s| (s.x, s.y)) != Some(self.from) {
            self.steps.push(Step {
                x: self.from.0,
                y: self.from.1,
                wait_ms: 0,
            });
        }
        Plan {
            kind,
            steps: self.steps,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;

    const SCREEN: Bounds = Bounds {
        min_x: -1920,
        min_y: 0,
        max_x: 2559,
        max_y: 1439,
    };
    const REST: (i32, i32) = (600, 500);

    fn plans(kind: Kind) -> Vec<Plan> {
        (0..400)
            .map(|seed| plan(REST, SCREEN, 2, true, &mut Rng::seeded(seed)))
            .filter(|p| p.kind == kind)
            .collect()
    }

    /// Width and height of the box a plan's positions fill.
    fn extent(p: &Plan) -> (i32, i32) {
        let xs = p.steps.iter().map(|s| s.x);
        let ys = p.steps.iter().map(|s| s.y);
        (
            xs.clone().max().unwrap() - xs.min().unwrap(),
            ys.clone().max().unwrap() - ys.min().unwrap(),
        )
    }

    #[test]
    fn every_gesture_ends_exactly_where_it_started() {
        for seed in 0..400 {
            let p = plan(REST, SCREEN, 2, true, &mut Rng::seeded(seed));
            let last = p.steps.last().expect("a plan has steps");
            assert_eq!((last.x, last.y), REST, "seed {seed} ({:?})", p.kind);
        }
    }

    #[test]
    fn the_three_kinds_all_happen() {
        let mut seen: HashMap<Kind, usize> = HashMap::new();
        for seed in 0..400 {
            *seen
                .entry(plan(REST, SCREEN, 2, true, &mut Rng::seeded(seed)).kind)
                .or_default() += 1;
        }
        for kind in [Kind::Nudge, Kind::Zigzag, Kind::Loops] {
            assert!(
                seen.get(&kind).copied().unwrap_or(0) >= 40,
                "{kind:?}: {seen:?}"
            );
        }
    }

    #[test]
    fn without_variety_it_is_always_the_nudge() {
        for seed in 0..50 {
            let p = plan(REST, SCREEN, 2, false, &mut Rng::seeded(seed));
            assert_eq!(p.kind, Kind::Nudge);
            assert_eq!(
                p.steps,
                [
                    Step {
                        x: 602,
                        y: 500,
                        wait_ms: 60
                    },
                    Step {
                        x: 600,
                        y: 500,
                        wait_ms: 0
                    }
                ]
            );
        }
    }

    #[test]
    fn gestures_stay_on_the_desktop_at_its_corners() {
        for from in [(-1920, 0), (2559, 1439), (-1920, 1439), (2559, 0)] {
            for seed in 0..200 {
                let p = plan(from, SCREEN, 2, true, &mut Rng::seeded(seed));
                for s in &p.steps {
                    assert!(
                        (SCREEN.min_x..=SCREEN.max_x).contains(&s.x)
                            && (SCREEN.min_y..=SCREEN.max_y).contains(&s.y),
                        "seed {seed} left the desktop at ({}, {})",
                        s.x,
                        s.y
                    );
                }
                let last = p.steps.last().unwrap();
                assert_eq!((last.x, last.y), from);
            }
        }
    }

    #[test]
    fn a_seed_replays_and_seeds_differ() {
        let a = plan(REST, SCREEN, 2, true, &mut Rng::seeded(7));
        let b = plan(REST, SCREEN, 2, true, &mut Rng::seeded(7));
        assert_eq!(a, b);
        let zigzags = plans(Kind::Zigzag);
        assert_ne!(zigzags[0], zigzags[1]);
    }

    #[test]
    fn a_gesture_is_quick_and_moves_without_jumps() {
        for seed in 0..400 {
            let p = plan(REST, SCREEN, 2, true, &mut Rng::seeded(seed));
            let ms = duration_ms(&p);
            assert!(ms <= 2_600, "seed {seed} takes {ms} ms");
            let mut at = REST;
            for s in &p.steps {
                let jump = f64::from((s.x - at.0).pow(2) + (s.y - at.1).pow(2)).sqrt();
                assert!(jump <= 48.0, "seed {seed} jumps {jump:.0} px");
                at = (s.x, s.y);
            }
        }
    }

    #[test]
    fn zigzags_and_loops_come_small_and_large() {
        for kind in [Kind::Zigzag, Kind::Loops] {
            let widest: Vec<i32> = plans(kind)
                .iter()
                .map(|p| {
                    let (w, h) = extent(p);
                    w.max(h)
                })
                .collect();
            let small = widest.iter().filter(|w| **w < 70).count();
            let large = widest.iter().filter(|w| **w > 130).count();
            assert!(
                small >= 10 && large >= 10,
                "{kind:?}: {small} small, {large} large"
            );
        }
    }

    /// The positions where a zigzag changes direction along its longer axis.
    fn turns(p: &Plan) -> Vec<(i32, i32)> {
        let (w, h) = extent(p);
        let along = |s: &Step| if w >= h { s.x } else { s.y };
        let mut turns = Vec::new();
        let mut direction = 0;
        // The farthest point reached in the current direction.
        let mut extreme = Step {
            x: REST.0,
            y: REST.1,
            wait_ms: 0,
        };
        for s in &p.steps {
            let d = along(s) - along(&extreme);
            if d == 0 {
                continue;
            }
            if direction == 0 {
                if d.abs() >= 4 {
                    direction = d.signum();
                    extreme = *s;
                }
            } else if d.signum() == direction {
                extreme = *s;
            } else if d.abs() >= 4 {
                // It came back four pixels from the extreme: that extreme was a turn.
                turns.push((extreme.x, extreme.y));
                direction = -direction;
                extreme = *s;
            }
        }
        turns
    }

    #[test]
    fn a_desktop_smaller_than_the_gesture_keeps_it_inside() {
        let tiny = Bounds {
            min_x: 0,
            min_y: 0,
            max_x: 1,
            max_y: 1,
        };
        for varied in [false, true] {
            for seed in 0..100 {
                let p = plan((0, 0), tiny, 2, varied, &mut Rng::seeded(seed));
                assert!(!p.steps.is_empty());
                for s in &p.steps {
                    assert!(
                        (0..=1).contains(&s.x) && (0..=1).contains(&s.y),
                        "seed {seed} left a 2 by 2 desktop at ({}, {})",
                        s.x,
                        s.y
                    );
                }
            }
        }
    }

    /// The steps the planner writes for the loops are the model `Loops`, whose shape the next
    /// test checks: the same draws, turned by the same tilt, a pixel or two of hand apart.
    #[test]
    fn the_planned_loops_follow_the_model() {
        for seed in 0..40 {
            let (plan, looped) = loops(REST, SCREEN, &mut Rng::seeded(seed));
            let mut rng = Rng::seeded(seed);
            let tilt = rng.range(0.0, TAU);
            let model = Loops::draw(&mut rng);
            let samples = (model.turns * 900.0) as usize;
            let curve: Vec<(f64, f64)> = (0..=samples)
                .map(|i| {
                    let p = model.at(model.turns * i as f64 / samples as f64);
                    (
                        f64::from(REST.0) + p.0 * tilt.cos() - p.1 * tilt.sin(),
                        f64::from(REST.1) + p.0 * tilt.sin() + p.1 * tilt.cos(),
                    )
                })
                .collect();
            assert!(looped >= 8 && looped < plan.steps.len(), "seed {seed}");
            for s in &plan.steps[..looped] {
                let off = curve
                    .iter()
                    .map(|c| (c.0 - f64::from(s.x)).hypot(c.1 - f64::from(s.y)))
                    .fold(f64::MAX, f64::min);
                assert!(
                    off <= 2.5,
                    "seed {seed}: ({}, {}) is {off:.1} px off",
                    s.x,
                    s.y
                );
            }
            // The last step of the loops is the far end of the model, not its start.
            let end = &plan.steps[looped - 1];
            let last = curve[samples];
            assert!((last.0 - f64::from(end.x)).hypot(last.1 - f64::from(end.y)) <= 2.5);
        }
    }

    #[test]
    fn loops_are_ovals_that_never_close() {
        let apart =
            |a: (f64, f64), b: (f64, f64)| ((a.0 - b.0).powi(2) + (a.1 - b.1).powi(2)).sqrt();
        for seed in 0..400 {
            let l = Loops::draw(&mut Rng::seeded(seed));
            assert!(l.flat <= 0.9, "seed {seed}: as tall as wide");
            let part = l.turns.fract();
            assert!(
                (0.15..=0.85).contains(&part),
                "seed {seed}: {} turns",
                l.turns
            );
            // One turn later the pointer is not where it was a turn before.
            let mut k = 0.0;
            while k + 1.0 <= l.turns {
                let gap = apart(l.at(k), l.at(k + 1.0));
                assert!(gap >= 3.0, "seed {seed}: turn {k} closes ({gap:.1} px)");
                k += 1.0;
            }
            // The two ends of the loop do not meet.
            let ends = apart(l.at(0.0), l.at(l.turns));
            assert!(ends >= 3.0, "seed {seed}: the ends meet ({ends:.1} px)");
        }
    }

    #[test]
    fn a_zigzag_goes_from_side_to_side_and_is_never_even() {
        let zigzags = plans(Kind::Zigzag);
        assert!(zigzags.len() >= 100);
        for p in &zigzags {
            let turns = turns(p);
            assert!(turns.len() >= 2, "{} turns", turns.len());
            // An even zigzag turns on one line through the resting point. This one does not:
            // it climbs and drops as it shakes.
            let from_rest = |t: &(i32, i32)| (f64::from(t.0 - REST.0), f64::from(t.1 - REST.1));
            let far = turns
                .iter()
                .map(from_rest)
                .fold((0.0, 0.0), |a: (f64, f64), b| {
                    if b.0.hypot(b.1) > a.0.hypot(a.1) {
                        b
                    } else {
                        a
                    }
                });
            let off_line = turns
                .iter()
                .map(from_rest)
                .map(|t| (t.0 * far.1 - t.1 * far.0).abs() / far.0.hypot(far.1))
                .fold(0.0, f64::max);
            assert!(off_line >= 1.5, "turning points on one line: {turns:?}");
        }
    }

    #[test]
    fn the_loops_go_all_the_way_round_and_are_never_a_circle() {
        let all = plans(Kind::Loops);
        assert!(all.len() >= 80);
        for p in &all {
            let n = p.steps.len() as f64;
            let cx = p.steps.iter().map(|s| f64::from(s.x)).sum::<f64>() / n;
            let cy = p.steps.iter().map(|s| f64::from(s.y)).sum::<f64>() / n;
            let mut swept = 0.0;
            let mut previous: Option<f64> = None;
            let mut radii = Vec::new();
            for s in &p.steps {
                let (dx, dy) = (f64::from(s.x) - cx, f64::from(s.y) - cy);
                radii.push((dx * dx + dy * dy).sqrt());
                let angle = dy.atan2(dx);
                if let Some(before) = previous {
                    let mut d = angle - before;
                    if d > PI {
                        d -= TAU;
                    } else if d < -PI {
                        d += TAU;
                    }
                    swept += d;
                }
                previous = Some(angle);
            }
            assert!(
                swept.abs() >= TAU * 0.8,
                "swept {:.0} degrees",
                swept.to_degrees()
            );
            let near = radii.iter().copied().fold(f64::MAX, f64::min);
            let far = radii.iter().copied().fold(0.0, f64::max);
            assert!(
                far - near >= 1.5,
                "a true circle: radius {near:.1} to {far:.1}"
            );
        }
    }
}
