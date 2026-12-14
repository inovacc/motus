//! `wait_change`: lets an agent wait for the screen to change instead of polling captures
//! itself. It is not an action: no scheduler turn, no border, no clip, no input. It reads the
//! screen, so it goes through the engine like a capture: refused under the emergency stop before
//! a pixel is read, ended by it between frames, and recorded as one step (the caller, the kind
//! of target, the area, how it ended, how long it took: never a pixel, never a title).
//!
//! A first frame is taken, then one every 500 ms; the screen has changed when at least 1 % of
//! the pixels differ from the first frame by more than 8/255 in luma.

use std::future::Future;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::Instant as StdInstant;

use serde_json::{Value, json};
use tokio::time::Instant;

use super::capture::{CaptureRequest, locate, target_kind};
use super::{Desktop, new_id, unix_ms};
use crate::{Caller, code};

/// The longest a call may wait.
pub const MAX_TIMEOUT_MS: u64 = 120_000;
/// The time between two frames.
const FRAME_EVERY_MS: u64 = 500;
/// A pixel differs when its luma is further than this from the first frame's.
const LUMA_STEP: u8 = 8;
/// The screen has changed when this percent of the pixels differ.
const CHANGE_PERCENT: u64 = 1;

/// How many `wait_change` calls one engine runs at once; one more is refused `busy`.
pub const MAX_WAITS: usize = 4;

/// The places for waits in progress. A wait takes one before it reads a pixel and gives it back
/// when it ends.
pub struct WaitSlots(Arc<tokio::sync::Semaphore>);

impl WaitSlots {
    pub fn new(places: usize) -> Self {
        Self(Arc::new(tokio::sync::Semaphore::new(places)))
    }

    /// A place for one wait, or `None` when all are taken (nothing is queued).
    pub fn admit(&self) -> Option<tokio::sync::OwnedSemaphorePermit> {
        Arc::clone(&self.0).try_acquire_owned().ok()
    }
}

/// The screen changed.
pub const CHANGED: &str = "changed";
/// The time ran out with no change.
pub const TIMEOUT: &str = "timeout";

/// One frame, reduced to the brightness of each pixel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    pub width: u32,
    pub height: u32,
    /// `width * height` values, rows top to bottom.
    pub luma: Vec<u8>,
}

impl Frame {
    /// The frame of a capture: 4 bytes a pixel in B, G, R, unused order. Luma is
    /// `(54 R + 183 G + 19 B) / 256`, the Rec. 709 weights in integers.
    pub fn from_bgra(width: u32, height: u32, bgra: &[u8]) -> Self {
        let (pixels, _rest) = bgra.as_chunks::<4>();
        let luma = pixels
            .iter()
            .map(|[b, g, r, _]| {
                let (b, g, r) = (u32::from(*b), u32::from(*g), u32::from(*r));
                ((54 * r + 183 * g + 19 * b) >> 8) as u8
            })
            .collect();
        Self {
            width,
            height,
            luma,
        }
    }
}

/// How many pixels differ, of how many.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Difference {
    pub changed: u64,
    pub total: u64,
}

impl Difference {
    /// The share of pixels that differ, 0 to 1.
    pub fn fraction(self) -> f64 {
        if self.total == 0 {
            0.0
        } else {
            self.changed as f64 / self.total as f64
        }
    }

    /// Whether that is a change: at least 1 %, counted in integers so exactly 1 % counts.
    pub fn is_change(self) -> bool {
        self.total > 0 && self.changed * 100 >= self.total * CHANGE_PERCENT
    }
}

/// Compares two frames. Frames of different sizes count as changed whole: the window moved or
/// was resized.
pub fn compare(first: &Frame, now: &Frame) -> Difference {
    if (first.width, first.height) != (now.width, now.height) {
        let all = (u64::from(now.width) * u64::from(now.height)).max(1);
        return Difference {
            changed: all,
            total: all,
        };
    }
    let changed = first
        .luma
        .iter()
        .zip(&now.luma)
        .filter(|(a, b)| a.abs_diff(**b) > LUMA_STEP)
        .count() as u64;
    Difference {
        changed,
        total: first.luma.len() as u64,
    }
}

/// How a watch ended.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Ended {
    /// `changed`, `timeout` or `emergency_stop`.
    pub by: &'static str,
    pub elapsed_ms: u64,
    /// The share of pixels that differed at the last frame compared.
    pub fraction: f64,
}

fn millis(started: Instant) -> u64 {
    u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX)
}

/// Takes a frame from `next`, then one every 500 ms (counted from the start, so the time a
/// capture takes does not stretch the rhythm), until one differs enough from the first, the time
/// is up, or `stopped` says so. `stopped` is looked at before every frame and every 50 ms
/// between them. An error from `next` ends the watch with it.
pub async fn watch<F, Fut>(
    timeout_ms: u64,
    stopped: impl Fn() -> bool,
    mut next: F,
) -> Result<Ended, String>
where
    F: FnMut() -> Fut,
    Fut: Future<Output = Result<Frame, String>>,
{
    let started = Instant::now();
    let ended = |by, fraction| Ended {
        by,
        elapsed_ms: millis(started),
        fraction,
    };
    if stopped() {
        return Ok(ended(code::EMERGENCY_STOP, 0.0));
    }
    let first = next().await?;
    // The stop is looked at again after every frame is read: a frame read while it came on is
    // dropped unread.
    if stopped() {
        return Ok(ended(code::EMERGENCY_STOP, 0.0));
    }
    let mut fraction = 0.0;
    let mut tick = 1u64;
    loop {
        if timeout_ms == 0 {
            return Ok(ended(TIMEOUT, fraction));
        }
        let due = (tick * FRAME_EVERY_MS).min(timeout_ms);
        let now = millis(started);
        if stopped() {
            return Ok(ended(code::EMERGENCY_STOP, fraction));
        }
        if due > now && crate::wait::run(due - now, &stopped).await.by == code::EMERGENCY_STOP {
            return Ok(ended(code::EMERGENCY_STOP, fraction));
        }
        let frame = next().await?;
        if stopped() {
            return Ok(ended(code::EMERGENCY_STOP, fraction));
        }
        let difference = compare(&first, &frame);
        fraction = difference.fraction();
        if difference.is_change() {
            return Ok(ended(CHANGED, fraction));
        }
        if due >= timeout_ms {
            return Ok(ended(TIMEOUT, fraction));
        }
        tick += 1;
    }
}

/// Reads one frame of what `request` names, noting its area.
fn read_frame(request: CaptureRequest, area: &Mutex<Option<win32::Rect>>) -> Result<Frame, String> {
    let (rect, _title_is_not_kept) = locate(request, win32::virtual_screen())?;
    // A window that asks a secret is not watched (BUG-106): asked before the pixels are read and
    // again after, for one that came meanwhile. Not knowing counts as one being there.
    let secret = || win32::window::secret_window_on(rect).unwrap_or(true);
    let refused = || {
        "a Windows credential, consent or sign-in window is on the area: it is not watched"
            .to_owned()
    };
    if secret() {
        return Err(refused());
    }
    let shot = win32::capture::capture(rect).map_err(|e| e.to_string())?;
    if secret() {
        return Err(refused());
    }
    if let Ok(mut seen) = area.lock() {
        *seen = Some(rect);
    }
    Ok(Frame::from_bgra(shot.width, shot.height, &shot.pixels))
}

impl Desktop {
    /// Waits for the screen (the desktop, a window or a region, as a capture chooses) to change,
    /// for at most `timeout_ms`. Returns `{ action, code, changed, ended_by, elapsed_ms,
    /// fraction, state }`, or a refusal or failure; never an image.
    pub async fn wait_change(
        self: &Arc<Self>,
        request: CaptureRequest,
        timeout_ms: u64,
        caller: Caller,
    ) -> Value {
        let operation_id = new_id();
        let at_unix_ms = unix_ms();
        let started = StdInstant::now();
        let target = target_kind(&request);
        let seen: Arc<Mutex<Option<win32::Rect>>> = Arc::new(Mutex::new(None));
        let step = |status: &str, outcome: &str, ended_by: Option<&str>, elapsed_ms: u64| {
            let mut parameters = json!({ "target": target, "timeout_ms": timeout_ms });
            if let Some(a) = seen.lock().ok().and_then(|a| *a) {
                parameters["area"] =
                    json!({ "x": a.x, "y": a.y, "width": a.width, "height": a.height });
            }
            self.steps.append(&json!({
                "operation_id": operation_id,
                "at_unix_ms": at_unix_ms,
                "action": "wait_change",
                "caller": caller,
                "parameters": parameters,
                "status": status,
                "code": outcome,
                "ended_by": ended_by,
                "elapsed_ms": elapsed_ms,
            }));
        };
        let refuse = |outcome: &'static str, detail: String| {
            step("refused", outcome, None, 0);
            let mut value = code::refusal("wait_change", outcome, detail);
            value["operation_id"] = json!(operation_id);
            value
        };
        if timeout_ms > MAX_TIMEOUT_MS {
            return refuse(
                code::INVALID,
                format!(
                    "timeout_ms must be at most {MAX_TIMEOUT_MS}; call wait_change again for longer"
                ),
            );
        }
        if self.emergency.load(Ordering::Acquire) {
            return refuse(
                code::EMERGENCY_STOP,
                "emergency stop is on; no pixel was read".into(),
            );
        }
        // At most MAX_WAITS in one engine, counted before any pixel is read.
        let Some(_place) = self.waits.admit() else {
            return refuse(
                code::BUSY,
                format!("{MAX_WAITS} wait_change calls are already in progress; try again later"),
            );
        };
        let frames = {
            let seen = Arc::clone(&seen);
            move || {
                let seen = Arc::clone(&seen);
                async move {
                    tokio::task::spawn_blocking(move || read_frame(request, &seen))
                        .await
                        .map_err(|e| e.to_string())?
                }
            }
        };
        let stopped = || self.emergency.load(Ordering::Acquire);
        match watch(timeout_ms, stopped, frames).await {
            Ok(ended) => {
                let by_stop = ended.by == code::EMERGENCY_STOP;
                let outcome = if by_stop {
                    code::EMERGENCY_STOP
                } else {
                    code::OK
                };
                step(
                    if by_stop { "interrupted" } else { "completed" },
                    outcome,
                    Some(ended.by),
                    ended.elapsed_ms,
                );
                json!({
                    "action": "wait_change",
                    "code": outcome,
                    "changed": ended.by == CHANGED,
                    "ended_by": ended.by,
                    "elapsed_ms": ended.elapsed_ms,
                    "fraction": ended.fraction,
                    "state": self.state(),
                })
            }
            Err(why) => {
                // BUG-150: a UAC prompt or a lock, not a failure of the watch; the step keeps the
                // time it waited (Codex).
                if let Some((code, detail)) = super::read_held_by(&self.state()) {
                    let waited = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
                    step("refused", code, None, waited);
                    let mut value = code::refusal("wait_change", code, detail);
                    value["operation_id"] = json!(operation_id);
                    return value;
                }
                step(
                    "failed",
                    code::FAILED,
                    None,
                    u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
                );
                let mut value = code::failure("wait_change", why);
                value["operation_id"] = json!(operation_id);
                value
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicBool, AtomicU32};

    use super::*;

    fn flat(width: u32, height: u32, luma: u8) -> Frame {
        Frame {
            width,
            height,
            luma: vec![luma; (width * height) as usize],
        }
    }

    /// `flat` with the first `n` pixels set to `luma`.
    fn with_first(mut frame: Frame, n: usize, luma: u8) -> Frame {
        for v in frame.luma.iter_mut().take(n) {
            *v = luma;
        }
        frame
    }

    #[test]
    fn identical_frames_differ_by_nothing() {
        let d = compare(&flat(100, 100, 40), &flat(100, 100, 40));
        assert_eq!(d.changed, 0);
        assert_eq!(d.fraction(), 0.0);
        assert!(!d.is_change());
    }

    #[test]
    fn one_pixel_in_ten_thousand_is_not_a_change() {
        let d = compare(&flat(100, 100, 0), &with_first(flat(100, 100, 0), 1, 255));
        assert_eq!((d.changed, d.total), (1, 10_000));
        assert!(!d.is_change());
    }

    #[test]
    fn exactly_one_percent_is_a_change_and_one_pixel_less_is_not() {
        let base = flat(100, 100, 0);
        let exact = compare(&base, &with_first(flat(100, 100, 0), 100, 255));
        assert_eq!((exact.changed, exact.total), (100, 10_000));
        assert!((exact.fraction() - 0.01).abs() < 1e-12);
        assert!(exact.is_change());
        let under = compare(&base, &with_first(flat(100, 100, 0), 99, 255));
        assert!(!under.is_change());
    }

    #[test]
    fn a_difference_of_eight_in_luma_is_none_and_nine_is_one() {
        let base = flat(10, 10, 100);
        let eight = compare(&base, &flat(10, 10, 108));
        assert_eq!(eight.changed, 0, "8 is not a difference");
        let nine = compare(&base, &flat(10, 10, 109));
        assert_eq!(nine.changed, 100, "9 is");
        let down = compare(&base, &flat(10, 10, 91));
        assert_eq!(down.changed, 100, "darker counts the same");
        assert_eq!(compare(&base, &flat(10, 10, 92)).changed, 0);
    }

    #[test]
    fn frames_of_different_sizes_count_as_changed_whole() {
        let d = compare(&flat(10, 10, 5), &flat(10, 11, 5));
        assert!(d.is_change());
        assert_eq!(d.fraction(), 1.0);
        let d = compare(&flat(10, 10, 5), &flat(11, 10, 5));
        assert!(d.is_change());
    }

    #[test]
    fn luma_comes_from_blue_green_red_with_integer_weights() {
        // Pixels are B, G, R, unused.
        let bgra = [
            255, 255, 255, 0, // white
            0, 0, 0, 0, // black
            0, 255, 0, 0, // green
            0, 0, 255, 0, // red
            255, 0, 0, 0, // blue
        ];
        let f = Frame::from_bgra(5, 1, &bgra);
        assert_eq!(f.luma, [255, 0, 182, 53, 18]);
    }

    /// Frames a test serves one after the other; the last repeats.
    fn served(
        frames: Vec<Frame>,
        calls: Arc<AtomicU32>,
    ) -> impl FnMut() -> std::future::Ready<Result<Frame, String>> {
        move || {
            let n = calls.fetch_add(1, Ordering::AcqRel) as usize;
            std::future::ready(Ok(frames[n.min(frames.len() - 1)].clone()))
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_change_on_the_third_frame_ends_it_at_1000_ms() {
        let calls = Arc::new(AtomicU32::new(0));
        let still = flat(20, 20, 10);
        let moved = flat(20, 20, 200);
        let ended = watch(
            60_000,
            || false,
            served(vec![still.clone(), still, moved], Arc::clone(&calls)),
        )
        .await
        .expect("watched");
        assert_eq!(ended.by, "changed");
        assert_eq!(ended.elapsed_ms, 1000);
        assert_eq!(ended.fraction, 1.0);
        assert_eq!(calls.load(Ordering::Acquire), 3);
    }

    #[tokio::test(start_paused = true)]
    async fn no_change_ends_with_timeout_at_the_timeout() {
        let calls = Arc::new(AtomicU32::new(0));
        let ended = watch(
            1200,
            || false,
            served(vec![flat(20, 20, 10)], Arc::clone(&calls)),
        )
        .await
        .expect("watched");
        assert_eq!(ended.by, "timeout");
        assert_eq!(ended.elapsed_ms, 1200);
        assert_eq!(ended.fraction, 0.0);
        // Frames at 0, 500, 1000 and the last one at 1200.
        assert_eq!(calls.load(Ordering::Acquire), 4);
    }

    #[tokio::test(start_paused = true)]
    async fn a_timeout_shorter_than_a_frame_still_looks_once_at_the_end() {
        let calls = Arc::new(AtomicU32::new(0));
        let ended = watch(
            200,
            || false,
            served(vec![flat(5, 5, 1), flat(5, 5, 250)], Arc::clone(&calls)),
        )
        .await
        .expect("watched");
        assert_eq!((ended.by, ended.elapsed_ms), ("changed", 200));
        let none = watch(
            0,
            || false,
            served(vec![flat(5, 5, 1)], Arc::new(AtomicU32::new(0))),
        )
        .await
        .expect("watched");
        assert_eq!((none.by, none.elapsed_ms), ("timeout", 0));
    }

    #[tokio::test(start_paused = true)]
    async fn the_emergency_stop_ends_it_between_frames() {
        let stop = Arc::new(AtomicBool::new(false));
        let calls = Arc::new(AtomicU32::new(0));
        let frames = {
            let stop = Arc::clone(&stop);
            let calls = Arc::clone(&calls);
            move || {
                // The stop comes on while the second frame is being read.
                if calls.fetch_add(1, Ordering::AcqRel) == 1 {
                    stop.store(true, Ordering::Release);
                }
                std::future::ready(Ok(flat(8, 8, 3)))
            }
        };
        let ended = watch(60_000, || stop.load(Ordering::Acquire), frames)
            .await
            .expect("watched");
        assert_eq!(ended.by, "emergency_stop");
        assert_eq!(ended.elapsed_ms, 500);
        assert_eq!(calls.load(Ordering::Acquire), 2);
    }

    #[tokio::test(start_paused = true)]
    async fn a_frame_read_as_the_stop_comes_on_is_dropped_unread() {
        let stop = Arc::new(AtomicBool::new(false));
        let calls = Arc::new(AtomicU32::new(0));
        let frames = {
            let stop = Arc::clone(&stop);
            let calls = Arc::clone(&calls);
            move || {
                // The second frame would be a change, and the stop comes on while it is read.
                let n = calls.fetch_add(1, Ordering::AcqRel);
                if n == 1 {
                    stop.store(true, Ordering::Release);
                }
                std::future::ready(Ok(flat(8, 8, if n == 0 { 3 } else { 250 })))
            }
        };
        let ended = watch(60_000, || stop.load(Ordering::Acquire), frames)
            .await
            .expect("watched");
        assert_eq!(ended.by, "emergency_stop", "not changed");
        assert_eq!(ended.fraction, 0.0, "the frame was not compared");
        assert_eq!(calls.load(Ordering::Acquire), 2);
    }

    #[test]
    fn a_fifth_wait_has_no_place_until_one_ends() {
        let slots = WaitSlots::new(MAX_WAITS);
        let held: Vec<_> = (0..MAX_WAITS)
            .map(|_| slots.admit().expect("a place"))
            .collect();
        assert!(slots.admit().is_none(), "the fifth is refused, not queued");
        drop(held);
        assert!(slots.admit().is_some(), "places come back when waits end");
    }

    #[tokio::test(start_paused = true)]
    async fn a_stop_already_on_reads_no_frame() {
        let calls = Arc::new(AtomicU32::new(0));
        let ended = watch(
            60_000,
            || true,
            served(vec![flat(2, 2, 0)], Arc::clone(&calls)),
        )
        .await
        .expect("watched");
        assert_eq!((ended.by, ended.elapsed_ms), ("emergency_stop", 0));
        assert_eq!(calls.load(Ordering::Acquire), 0, "no pixel was read");
    }

    #[tokio::test(start_paused = true)]
    async fn a_frame_that_cannot_be_read_ends_it_with_the_error() {
        let result = watch(
            1000,
            || false,
            || std::future::ready(Err::<Frame, _>("no screen".to_owned())),
        )
        .await;
        assert_eq!(result, Err("no screen".to_owned()));
    }

    #[tokio::test]
    async fn under_the_emergency_stop_it_is_refused_and_the_step_has_no_pixels() {
        let _lock = crate::testing::state_lock().await;
        let desktop = crate::testing::desktop();
        desktop.set_emergency(true);
        let caller = Caller::local("watch-refused", None);
        let out = crate::testing::handle()
            .call("wait_change", json!({ "timeout_ms": 1000 }), caller)
            .await;
        let too_long = crate::testing::handle()
            .call(
                "wait_change",
                json!({ "timeout_ms": MAX_TIMEOUT_MS + 1 }),
                Caller::local("watch-refused", None),
            )
            .await;
        desktop.set_emergency(false);
        assert!(out.is_error);
        assert_eq!(out.code(), "emergency_stop");
        assert!(out.png.is_none());
        assert!(too_long.is_error);
        assert_eq!(too_long.code(), "invalid");
        let step = desktop
            .recent_steps("local", 100)
            .into_iter()
            .rfind(|s| s["operation_id"] == out.report["operation_id"])
            .expect("the refusal is in the step history");
        assert_eq!(step["action"], "wait_change");
        assert_eq!(step["status"], "refused");
        assert_eq!(step["code"], "emergency_stop");
        assert_eq!(
            step["caller"],
            json!({ "kind": "local", "session": "watch-refused" })
        );
        assert_eq!(step["parameters"]["target"], "desktop");
    }
}
