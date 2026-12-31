//! The look an objective takes around each act: only to learn whether the window changed. The
//! frames are compared in memory and never covered, encoded or answered, so their pixels stay in
//! this module; what leaves it is whether the window looked the same.

use std::sync::{Arc, Mutex, PoisonError};

use serde_json::{Value, json};

use super::new_id;
use crate::{code, image};

/// The longest side of a frame: that of a local capture that asks for none.
pub(crate) const LOOK_SIDE: u32 = super::capture::DEFAULT_SIDE;
/// How many windows have their last frame kept.
const KEPT_WINDOWS: usize = 8;

/// The pixels of one look, not covered. No `Debug`, `Display`, `Clone` or `Serialize`.
pub(crate) struct Frame(image::Rgb);

impl Frame {
    /// The frame of BGRA pixels, made smaller as a capture's are, and its width and height.
    pub(crate) fn fit(width: u32, height: u32, bgra: &[u8], side: u32) -> (Self, (u32, u32)) {
        let (img, _) = image::fit(width, height, bgra, side);
        let size = (img.width, img.height);
        (Self(img), size)
    }

    /// The pixels of `other` that differ from this frame's, per thousand, rounded up; `None` when
    /// the sizes differ.
    pub(crate) fn changed_per_thousand(&self, other: &Self) -> Option<u64> {
        per_thousand(&self.0, &other.0)
    }
}

/// The pixels of `after` that differ from `before`, per thousand, rounded up; `None` when their
/// sizes differ.
pub(crate) fn per_thousand(before: &image::Rgb, after: &image::Rgb) -> Option<u64> {
    let change = image::compare(before, after)?;
    let total = u64::from(before.width).checked_mul(u64::from(before.height))?;
    if total == 0 {
        return Some(0);
    }
    Some(change.pixels.checked_mul(1000)?.div_ceil(total))
}

/// Whether `after` still looks as `before`: identical when no limit is given, else at most `most`
/// changed pixels per thousand.
fn same(before: &Frame, after: &Frame, most: Option<u32>) -> bool {
    match most {
        None => before.0 == after.0,
        Some(most) => before
            .changed_per_thousand(after)
            .is_some_and(|changed| changed <= u64::from(most)),
    }
}

/// The last frame of each window, to compare the next look with.
#[derive(Default)]
pub(crate) struct Kept {
    /// Window, the frame's id and the frame; the one looked at longest ago first.
    windows: Vec<(i64, String, Arc<Frame>)>,
}

impl Kept {
    /// The frame kept for `window`, when `id` names it.
    fn find(&self, window: i64, id: &str) -> Option<Arc<Frame>> {
        self.windows
            .iter()
            .find(|(of, kept, _)| *of == window && kept == id)
            .map(|(_, _, frame)| Arc::clone(frame))
    }

    /// Ends a look at `window`. `unchanged_from` is the id of the kept frame the new one looked
    /// the same as: that earlier frame stays. Else the new frame replaces the window's. Answers the
    /// id of the frame now kept, and whether the window looked the same.
    fn settle(
        &mut self,
        window: i64,
        unchanged_from: Option<&str>,
        frame: Frame,
    ) -> (String, bool) {
        let earlier = self
            .windows
            .iter()
            .position(|(of, ..)| *of == window)
            .map(|at| self.windows.remove(at));
        let (entry, unchanged) = match earlier {
            Some(entry) if unchanged_from == Some(entry.1.as_str()) => (entry, true),
            _ => ((window, new_id(), Arc::new(frame)), false),
        };
        let id = entry.1.clone();
        self.windows.push(entry);
        if self.windows.len() > KEPT_WINDOWS {
            self.windows.remove(0);
        }
        (id, unchanged)
    }
}

/// Compares `frame` with the one `earlier` names for `window`, off the async threads, and keeps
/// what the next look is compared with. The store is never held while waiting, and no blocking job
/// holds it.
pub(crate) async fn compare_and_keep(
    kept: &Mutex<Kept>,
    window: i64,
    earlier: Option<String>,
    most: Option<u32>,
    frame: Frame,
) -> Result<(String, bool), String> {
    let before = earlier.and_then(|id| {
        let found = kept
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .find(window, &id);
        found.map(|before| (id, before))
    });
    let (unchanged_from, frame) = match before {
        None => (None, frame),
        Some((id, before)) => tokio::task::spawn_blocking(move || {
            let unchanged_from = same(&before, &frame, most).then_some(id);
            (unchanged_from, frame)
        })
        .await
        .map_err(|e| e.to_string())?,
    };
    Ok(kept.lock().unwrap_or_else(PoisonError::into_inner).settle(
        window,
        unchanged_from.as_deref(),
        frame,
    ))
}

/// What a look that was taken answers: no image, size, title, target or count of changed pixels.
pub(crate) fn answer(operation_id: &str, hash: &str, unchanged: bool) -> Value {
    let mut report = json!({
        "status": "completed",
        "code": code::OK,
        "action": "screen_capture",
        "operation_id": operation_id,
        "hash": hash,
    });
    if unchanged {
        report["unchanged"] = json!(true);
    }
    report
}

/// How a look ended.
pub(crate) enum LookOutcome {
    /// The frame, the look's own id and the screen area that was read.
    Seen {
        frame: Frame,
        operation_id: String,
        area: win32::Rect,
    },
    /// The report of a refusal, as a capture gives it.
    Refused(Value),
    /// The report of a read that did not work.
    Failed(Value),
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A grey picture of 100x10 (1000 pixels) whose first `changed` pixels are white.
    fn frame(changed: usize) -> Frame {
        sized(100, 10, changed)
    }

    fn sized(width: u32, height: u32, changed: usize) -> Frame {
        let mut pixels = vec![100; (width * height * 3) as usize];
        pixels[..changed * 3].fill(255);
        Frame(image::Rgb {
            width,
            height,
            pixels,
        })
    }

    #[test]
    fn identical_frames_are_unchanged_with_0_changed() {
        assert_eq!(frame(0).changed_per_thousand(&frame(0)), Some(0));
        assert!(same(&frame(0), &frame(0), None));
        assert!(same(&frame(0), &frame(0), Some(1)));
        assert!(
            !same(&frame(0), &frame(1), None),
            "no limit: only identical"
        );
    }

    #[test]
    fn exactly_the_limit_is_unchanged_and_one_pixel_over_it_is_not() {
        assert_eq!(frame(0).changed_per_thousand(&frame(5)), Some(5));
        assert!(same(&frame(0), &frame(5), Some(5)));
        assert!(!same(&frame(0), &frame(6), Some(5)));
    }

    #[test]
    fn frames_of_different_sizes_are_not_unchanged() {
        let other = sized(10, 100, 0);
        assert_eq!(frame(0).changed_per_thousand(&other), None);
        assert!(!same(&frame(0), &other, Some(50)));
        assert!(!same(&frame(0), &other, None));
    }

    #[tokio::test]
    async fn an_unknown_id_is_not_unchanged() {
        let kept = Mutex::new(Kept::default());
        let look = |window, earlier: Option<&str>| {
            compare_and_keep(&kept, window, earlier.map(str::to_owned), Some(5), frame(0))
        };
        let (first, unchanged) = look(1, Some("nothing kept")).await.expect("a look");
        assert!(!unchanged);
        let (second, unchanged) = look(1, Some("not this one")).await.expect("a look");
        assert!(!unchanged);
        assert_ne!(first, second, "the new frame is the kept one");
        // Another window's frame is not this window's.
        let (_, unchanged) = look(2, Some(&second)).await.expect("a look");
        assert!(!unchanged);
    }

    #[tokio::test]
    async fn an_unchanged_look_keeps_the_earlier_frame_and_answers_its_id() {
        let kept = Mutex::new(Kept::default());
        let look = |earlier: Option<String>, changed| {
            compare_and_keep(&kept, 1, earlier, Some(5), frame(changed))
        };
        let (first, _) = look(None, 0).await.expect("a look");
        let again = look(Some(first.clone()), 4).await.expect("a look");
        assert_eq!(again, (first.clone(), true));
        // Measured against the earlier frame, not the one just seen: 8 changed from it, 4 from that.
        let (later, unchanged) = look(Some(first.clone()), 8).await.expect("a look");
        assert!(!unchanged);
        assert_ne!(later, first);
    }

    #[test]
    fn the_ninth_window_evicts_the_one_looked_at_longest_ago() {
        let mut kept = Kept::default();
        let ids: Vec<String> = (1..=8)
            .map(|window| kept.settle(window, None, frame(0)).0)
            .collect();
        // Window 1 is looked at again, unchanged: window 2 is now the one looked at longest ago.
        assert!(kept.settle(1, Some(&ids[0]), frame(0)).1);
        kept.settle(9, None, frame(0));
        assert!(kept.find(1, &ids[0]).is_some());
        assert!(kept.find(2, &ids[1]).is_none());
        assert!(kept.find(3, &ids[2]).is_some());
        assert_eq!(kept.windows.len(), KEPT_WINDOWS);
    }

    #[test]
    fn the_answer_of_a_look_has_only_the_keys_of_the_contract() {
        let keys = |report: Value| {
            let mut keys: Vec<String> = report.as_object().unwrap().keys().cloned().collect();
            keys.sort_unstable();
            keys
        };
        assert_eq!(
            keys(answer("op", "h", false)),
            ["action", "code", "hash", "operation_id", "status"]
        );
        assert_eq!(
            keys(answer("op", "h", true)),
            [
                "action",
                "code",
                "hash",
                "operation_id",
                "status",
                "unchanged"
            ]
        );
    }
}
