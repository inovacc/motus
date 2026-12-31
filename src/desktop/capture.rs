//! A screen capture as an engine operation: it has a caller, the emergency stop refuses it, a
//! peer's captures are budgeted, and every one, taken or refused, is a step in the history
//! (area and size, never pixels, never a window title: a title is screen content).

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

#[cfg(feature = "server")]
use super::look::{Frame, LookOutcome};
use super::{Desktop, new_id, unix_ms};
use crate::{Caller, code, image};

/// The shortest time between two captures for one peer, unless the node sets another.
pub(super) const DEFAULT_PEER_INTERVAL_MS: u64 = 2000;
/// The longest side asked for when none is, and the longest a peer is ever given.
pub(super) const DEFAULT_SIDE: u32 = 1568;
const PEER_MAX_SIDE: u32 = DEFAULT_SIDE;
const MIN_SIDE: u32 = 256;
const LOCAL_MAX_SIDE: u32 = 4096;
/// The most a peer receives in one capture, encoded.
const PEER_MAX_BYTES: usize = 3 * 1024 * 1024;
/// How long the border shows after a capture.
const FLASH: Duration = Duration::from_millis(100);

/// What to capture. With neither `window` nor `region`, the whole virtual desktop.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CaptureRequest {
    /// A window id from `windows_list`; wins over `region`.
    pub window: Option<i64>,
    /// `(x, y, width, height)` in screen coordinates.
    pub region: Option<(i32, i32, i32, i32)>,
    /// The longest side of the returned image.
    pub max_side: Option<u32>,
}

/// How a capture ended.
#[derive(Debug, Clone, PartialEq)]
pub enum CaptureOutcome {
    /// The image and what a caller needs to map it back to the screen.
    Taken { png: Vec<u8>, meta: Value },
    /// Nothing was read: `{ action, status: "refused", code, detail }`.
    Refused(Value),
    /// A read was attempted and did not work: `{ action, status: "failed", code, detail }`.
    Failed(Value),
}

/// The longest side of the image for a caller that asked for `asked`: a local caller keeps
/// `256..=4096`; a peer is held to 1568 whatever it asked.
pub(super) fn budget(caller_is_local: bool, asked: Option<u32>) -> u32 {
    let wanted = asked.unwrap_or(DEFAULT_SIDE);
    if caller_is_local {
        wanted.clamp(MIN_SIDE, LOCAL_MAX_SIDE)
    } else {
        wanted.clamp(MIN_SIDE, PEER_MAX_SIDE)
    }
}

/// The side to try after an encoding that was too large: three quarters, down to 256, then
/// nothing.
pub(super) fn next_side(side: u32) -> Option<u32> {
    if side <= MIN_SIDE {
        return None;
    }
    Some((side * 3 / 4).max(MIN_SIDE))
}

/// Whether a peer whose last admitted capture was at `last` may capture at `now`.
pub(super) fn interval_allows(now: u64, last: Option<u64>, interval_ms: u64) -> bool {
    last.is_none_or(|last| now.saturating_sub(last) >= interval_ms)
}

/// `desktop`, `window` or `region`.
pub(super) fn target_kind(request: &CaptureRequest) -> &'static str {
    match (request.window, request.region) {
        (Some(_), _) => "window",
        (None, Some(_)) => "region",
        (None, None) => "desktop",
    }
}

/// What a capture's step records. There is no field for pixels or for a title.
pub(super) struct StepFacts<'a> {
    pub operation_id: &'a str,
    pub at_unix_ms: u128,
    pub caller: &'a Caller,
    pub status: &'a str,
    pub code: &'a str,
    pub elapsed_ms: u64,
    pub target: &'a str,
    pub window: Option<i64>,
    pub area: Option<win32::Rect>,
    pub image: Option<(u32, u32)>,
    pub bytes: Option<usize>,
    /// Why a capture was refused, as its answer says it: Motus's wording with ids, never a title
    /// (BUG-181: a covered refusal named no coverer in the record).
    pub detail: Option<&'a str>,
}

/// The step written for a capture.
pub(super) fn step_record(facts: &StepFacts<'_>) -> Value {
    let mut parameters = json!({ "target": facts.target });
    if let Some(id) = facts.window {
        parameters["window"] = json!(id);
    }
    if let Some(a) = facts.area {
        parameters["area"] = json!({ "x": a.x, "y": a.y, "width": a.width, "height": a.height });
    }
    if let Some((width, height)) = facts.image {
        parameters["image"] = json!({ "width": width, "height": height });
    }
    if let Some(bytes) = facts.bytes {
        parameters["bytes"] = json!(bytes);
    }
    let mut record = json!({
        "operation_id": facts.operation_id,
        "at_unix_ms": facts.at_unix_ms,
        "action": "screen_capture",
        "caller": facts.caller,
        "parameters": parameters,
        "status": facts.status,
        "code": facts.code,
        "elapsed_ms": facts.elapsed_ms,
    });
    if let Some(detail) = facts.detail {
        record["detail"] = json!(detail);
    }
    record
}

/// A capture's pixels, encoded, with what is needed to describe them.
struct Shot {
    png: Vec<u8>,
    /// The window's own picture, taken while another window was over it.
    own: bool,
    area: win32::Rect,
    /// `"desktop"`, `"region"` or `{ window, title }`: goes to the caller, never to a log.
    target: Value,
    width: u32,
    height: u32,
    scale: f64,
    screen: win32::Rect,
    /// How many places with personal data were covered.
    masked: usize,
    /// How long finding and covering them took.
    mask_ms: u64,
}

/// What a capture that was taken answers. It says `completed` and `ok` like every other report:
/// the agent's tools read a capture by its status, and one without it was taken for a failure
/// (BUG-078: `screen_click_label` answered ok and clicked nothing).
fn taken_meta(operation_id: &str, at_unix_ms: u128, shot: &Shot) -> Value {
    let mut meta = json!({
        "status": "completed",
        "code": code::OK,
        "snapshot_id": operation_id,
        "captured_at_unix_ms": at_unix_ms,
        "target": shot.target,
        "coordinate_space": "physical pixels of the virtual desktop",
        "area": { "x": shot.area.x, "y": shot.area.y, "width": shot.area.width, "height": shot.area.height },
        "image": { "width": shot.width, "height": shot.height },
        "scale": shot.scale,
        "to_screen": "x = area.x + image_x * scale; y = area.y + image_y * scale",
        "virtual_screen": { "x": shot.screen.x, "y": shot.screen.y, "width": shot.screen.width, "height": shot.screen.height },
        "method": if shot.own { "print_window" } else { "gdi_bitblt" },
    });
    meta["masked"] = json!(shot.masked);
    meta["mask_ms"] = json!(shot.mask_ms);
    if shot.masked > 0 {
        meta["masked_note"] = json!(
            "the blurred patches of soft square tiles are personal data or secrets Motus covered on purpose: they are not unreadable text, and looking again or closer does not show them"
        );
    }
    if shot.own {
        meta["covered"] = json!(true);
        meta["note"] = json!(OWN_PICTURE);
    }
    meta
}

fn intersect(a: win32::Rect, b: win32::Rect) -> Option<win32::Rect> {
    let x0 = a.x.max(b.x);
    let y0 = a.y.max(b.y);
    let x1 = (a.x + a.width).min(b.x + b.width);
    let y1 = (a.y + a.height).min(b.y + b.height);
    (x1 > x0 && y1 > y0).then(|| win32::Rect {
        x: x0,
        y: y0,
        width: x1 - x0,
        height: y1 - y0,
    })
}

/// Why a capture was not taken: refused before any pixel was read, or failed.
enum NotTaken {
    Refused(&'static str, String),
    /// This many windows are over the one asked for.
    Covered(usize),
    Failed(String),
}

impl From<String> for NotTaken {
    fn from(why: String) -> Self {
        Self::Failed(why)
    }
}

/// How many windows above `target` in the Z order (`stack`, topmost first) cover part of `bounds`,
/// leaving out minimized ones, those `target` owns (its dropdowns and dialogs belong in its
/// picture) and a popup menu it showed: of its own thread, or whose owning window is it or is
/// owned with it (BUG-178: mmc's menu runs on another thread). `None` when
/// `target` is not in the stack: not shown on this desktop.
#[cfg(test)]
pub(super) fn covering(
    stack: &[win32::window::Layer],
    target: i64,
    bounds: win32::Rect,
) -> Option<usize> {
    covering_with(stack, target, bounds, false)
}

/// [`covering`], also leaving out a menu its target's own process is showing while the target is
/// in front (`in_front`): mmc owns each menu by a window of its own (BUG-178, planchet rc.28).
pub(super) fn covering_with(
    stack: &[win32::window::Layer],
    target: i64,
    bounds: win32::Rect,
    in_front: bool,
) -> Option<usize> {
    let at = stack.iter().position(|layer| layer.id.0 == target)?;
    let thread = stack[at].thread;
    let process = stack[at].process;
    // The window at the root of the target's owner chain: itself when nothing owns it.
    let root_owner = stack[at].owners.last().map_or(target, |owner| owner.0);
    Some(
        stack[..at]
            .iter()
            .filter(|layer| {
                !layer.minimized
                    && !layer.owners.iter().any(|owner| owner.0 == target)
                    // Its own open menu has no owner window; its thread says whose it is.
                    && !(layer.menu && thread != 0 && layer.thread == thread)
                    // Or another thread's menu its window owns: the thread names the menu's owner.
                    && !(layer.menu
                        && layer.menu_owner.is_some_and(|(top, owner)| {
                            top.0 == target || owner.0 == root_owner
                        }))
                    && !win32::window::menu_of_the_app(
                        layer.menu,
                        layer.menu_owner.is_some(),
                        layer.process,
                        process,
                        in_front,
                    )
                    && intersect(layer.bounds, bounds).is_some()
            })
            .count(),
    )
}

/// What the refusal says of a covered window that gave no picture of its own: the two ways to read it, one of which moves nothing,
/// so an objective that may only read is not left without one (BUG-170).
fn covered_detail(id: i64, over: usize) -> String {
    format!(
        "window {id} is covered in part by {over} other window(s) and gave no picture of its own; no \
         picture is returned. \
         Bring it in front with windows_activate, then capture it; or, moving nothing, capture \
         the whole screen (no window; screen_ask with screen true) and read what shows of it"
    )
}

/// The refusal when something other than `id` and its own windows is over `area` now.
fn covered(id: i64, area: win32::Rect) -> Result<(), NotTaken> {
    let stack =
        win32::window::z_stack_with(win32::window::WindowId(id)).map_err(|e| e.to_string())?;
    let in_front = win32::window::foreground().is_some_and(|front| front.id.0 == id);
    match covering_with(&stack, id, area, in_front) {
        Some(0) => Ok(()),
        Some(over) => Err(NotTaken::Covered(over)),
        None => Err(NotTaken::Refused(
            code::WINDOW_COVERED,
            format!("window {id} is not shown on this desktop; no picture is returned"),
        )),
    }
}

/// The refusal when a window that asks a secret is on `area` now (BUG-106): what the person types
/// there is never in a picture, whoever asks and whatever the capture is of.
fn secret_over(area: win32::Rect) -> Result<(), NotTaken> {
    if win32::window::secret_window_on(area).map_err(|e| e.to_string())? {
        return Err(NotTaken::Refused(
            code::PROTECTED_WINDOW,
            "a Windows credential, consent or sign-in window is on the area; no picture is returned \
             while it is there. The person answers it; do not look at it"
                .to_owned(),
        ));
    }
    Ok(())
}

/// What the answer says of a picture the window gave of itself.
const OWN_PICTURE: &str = "another window is over this one: the picture is the window's own, taken \
     without moving anything, and leaves out menus and dialogs it shows in windows of their own. \
     Nothing in it can be clicked where it is until the window is brought in front \
     (windows_activate)";

/// The pixels of `area`, and whether they are window `id`'s own picture: the screen's when nothing
/// is over the window, before and after they are read, else what the window itself draws, whatever
/// is over it (BUG-216). The screen is never answered for a window something covered meanwhile
/// (BUG-055: a covered window gave the person's browser).
fn pixels_of(
    id: i64,
    over: impl Fn() -> Result<(), NotTaken>,
    screen: impl FnOnce() -> Result<win32::capture::Bgra, String>,
    own: impl FnOnce() -> Result<win32::capture::Bgra, String>,
) -> Result<(win32::capture::Bgra, bool), NotTaken> {
    let refusal = match over() {
        Err(refusal) => refusal,
        Ok(()) => {
            let shot = screen()?;
            match over() {
                Ok(()) => return Ok((shot, false)),
                Err(refusal) => refusal,
            }
        }
    };
    match refusal {
        NotTaken::Covered(over) => match own() {
            Ok(shot) => Ok((shot, true)),
            Err(why) => Err(NotTaken::Refused(
                code::WINDOW_COVERED,
                format!("{}; its own picture: {why}", covered_detail(id, over)),
            )),
        },
        other => Err(other),
    }
}

/// The pixels of a picture that passed every check, before anything is done to them.
struct Pixels {
    bgra: win32::capture::Bgra,
    /// The window's own picture, taken while another window was over it.
    own: bool,
    area: win32::Rect,
    /// `"desktop"`, `"region"` or `{ window, title }`: goes to the caller, never to a log.
    target: Value,
    screen: win32::Rect,
}

/// Reads the pixels of what was asked, with the checks before and after they are read.
fn read(request: CaptureRequest) -> Result<Pixels, NotTaken> {
    let screen = win32::virtual_screen();
    let (area, target) = locate(request, screen)?;
    secret_over(area)?;
    let screen_pixels = || win32::capture::capture(area).map_err(|e| e.to_string());
    let (bgra, own) = match request.window {
        Some(id) => pixels_of(
            id,
            || covered(id, area),
            screen_pixels,
            || {
                win32::capture::capture_window(win32::window::WindowId(id), area)
                    .map_err(|e| e.to_string())
            },
        )?,
        None => (screen_pixels()?, false),
    };
    secret_over(area)?;
    Ok(Pixels {
        bgra,
        own,
        area,
        target,
        screen,
    })
}

/// Reads the pixels, covers them and encodes them. A peer's image is held to the budget: when the
/// PNG is larger than the limit it is encoded again at three quarters of the side, down to 256.
fn take(request: CaptureRequest, side: u32, local: bool) -> Result<Shot, NotTaken> {
    let Pixels {
        bgra: mut shot,
        own,
        area,
        target,
        screen,
    } = read(request)?;
    // In the pixels as they were taken: made smaller first, a text too small for Windows to read could
    // still be read by a model.
    let begun = Instant::now();
    let masked = crate::mask::cover(&mut shot).map_err(|why| {
        NotTaken::Refused(
            code::MASK_FAILED,
            format!("{why}: personal data could not be covered, so no picture is returned"),
        )
    })?;
    let mask_ms = u64::try_from(begun.elapsed().as_millis()).unwrap_or(u64::MAX);
    let mut side = side;
    loop {
        let (img, scale) = image::fit(shot.width, shot.height, &shot.pixels, side);
        let png = image::png(&img).map_err(|e| e.to_string())?;
        if local || png.len() <= PEER_MAX_BYTES {
            return Ok(Shot {
                png,
                own,
                area,
                target,
                width: img.width,
                height: img.height,
                scale,
                screen,
                masked,
                mask_ms,
            });
        }
        side = next_side(side).ok_or_else(|| {
            format!("the image does not fit in {PEER_MAX_BYTES} bytes even at {side} px")
        })?;
    }
}

/// The area of the screen a request names, clipped to the virtual desktop, and what to call the
/// target (`{ window, title }` carries a title: it goes to the caller, never to a log).
pub(super) fn locate(
    request: CaptureRequest,
    screen: win32::Rect,
) -> Result<(win32::Rect, Value), String> {
    let (area, target) = match (request.window, request.region) {
        (Some(id), _) => {
            let info =
                win32::window::window_info_untitled(win32::window::WindowId(id)).ok_or_else(|| {
                    format!("window {id} is not a shown window now (closed, hidden or cloaked); call windows_list again")
                })?;
            if info.minimized {
                return Err(format!(
                    "window {id} ('{}') is minimized; it has nothing on screen",
                    info.title
                ));
            }
            (info.bounds, json!({ "window": id, "title": info.title }))
        }
        (None, Some((x, y, width, height))) => (
            win32::Rect {
                x,
                y,
                width,
                height,
            },
            json!("region"),
        ),
        (None, None) => (screen, json!("desktop")),
    };
    let area = intersect(area, screen).ok_or("the area is outside the virtual desktop")?;
    Ok((area, target))
}

/// Why an attempt at a picture gave none, as its report.
enum Stopped {
    Refused(Value),
    Failed(Value),
}

/// One attempt at a picture: what its step and its reports share.
struct Attempt<'a> {
    desktop: &'a Desktop,
    operation_id: String,
    at_unix_ms: u128,
    started: Instant,
    caller: &'a Caller,
    request: CaptureRequest,
}

impl<'a> Attempt<'a> {
    fn new(desktop: &'a Desktop, caller: &'a Caller, request: CaptureRequest) -> Self {
        Self {
            desktop,
            operation_id: new_id(),
            at_unix_ms: unix_ms(),
            started: Instant::now(),
            caller,
            request,
        }
    }

    fn step(
        &self,
        status: &str,
        outcome: &str,
        area: Option<win32::Rect>,
        image: Option<(u32, u32)>,
        bytes: Option<usize>,
        detail: Option<&str>,
    ) {
        self.desktop.steps.append(&step_record(&StepFacts {
            operation_id: &self.operation_id,
            at_unix_ms: self.at_unix_ms,
            caller: self.caller,
            status,
            code: outcome,
            elapsed_ms: u64::try_from(self.started.elapsed().as_millis()).unwrap_or(u64::MAX),
            target: target_kind(&self.request),
            window: self.request.window,
            area,
            image,
            bytes,
            detail,
        }));
    }

    fn refused(&self, code: &'static str, detail: &str) -> Value {
        self.step("refused", code, None, None, None, Some(detail));
        let mut value = code::refusal("screen_capture", code, detail.to_owned());
        value["operation_id"] = json!(self.operation_id);
        value
    }

    fn failed(&self, detail: String) -> Value {
        self.step("failed", code::FAILED, None, None, None, None);
        let mut value = code::failure("screen_capture", detail);
        value["operation_id"] = json!(self.operation_id);
        value
    }

    /// The refusal of the emergency stop: asked first, before any pixel is read.
    fn emergency(&self) -> Option<Value> {
        self.desktop.emergency.load(Ordering::Acquire).then(|| {
            self.refused(
                code::EMERGENCY_STOP,
                "emergency stop is on; no pixel was read",
            )
        })
    }

    /// What the blocking read gave, after the checks that need the engine.
    fn settle<T>(
        &self,
        done: Result<Result<T, NotTaken>, tokio::task::JoinError>,
        own: impl Fn(&T) -> bool,
    ) -> Result<T, Stopped> {
        let held = || super::read_held_by(&self.desktop.state());
        let refuse = |code, detail: &str| Err(Stopped::Refused(self.refused(code, detail)));
        match done {
            // A window draws itself behind the lock screen or a prompt too, where the screen gives
            // nothing: it is not read there either.
            Ok(Ok(shot)) if own(&shot) => match held() {
                Some((code, detail)) => refuse(code, &detail),
                None => Ok(shot),
            },
            Ok(Ok(shot)) => Ok(shot),
            Ok(Err(NotTaken::Refused(code, why))) => refuse(code, &why),
            Ok(Err(NotTaken::Covered(over))) => refuse(
                code::WINDOW_COVERED,
                &covered_detail(self.request.window.unwrap_or_default(), over),
            ),
            Ok(Err(NotTaken::Failed(why))) => {
                // BUG-150: the read is refused by Windows while a prompt or a lock holds the input.
                if let Some((code, detail)) = held() {
                    return refuse(code, &detail);
                }
                Err(Stopped::Failed(self.failed(why)))
            }
            Err(e) => Err(Stopped::Failed(self.failed(e.to_string()))),
        }
    }
}

impl Desktop {
    /// The look an objective takes around an act, for `caller`: the gates and the checks of
    /// [`Desktop::capture`], then the frame, not covered and not encoded. It writes a step and
    /// lights the border as a capture does. No peer reaches it, so it keeps no peer interval.
    #[cfg(feature = "server")]
    pub(crate) async fn look(
        self: &Arc<Self>,
        request: CaptureRequest,
        caller: Caller,
    ) -> LookOutcome {
        let attempt = Attempt::new(self, &caller, request);
        if let Some(refusal) = attempt.emergency() {
            return LookOutcome::Refused(refusal);
        }
        let side = budget(caller.is_local(), request.max_side);
        let done = tokio::task::spawn_blocking(move || {
            read(request).map(|pixels| {
                let shot = pixels.bgra;
                let (frame, size) = Frame::fit(shot.width, shot.height, &shot.pixels, side);
                (frame, size, pixels.own, pixels.area)
            })
        })
        .await;
        let (frame, size, _, area) = match attempt.settle(done, |shot| shot.2) {
            Ok(shot) => shot,
            Err(Stopped::Refused(value)) => return LookOutcome::Refused(value),
            Err(Stopped::Failed(value)) => return LookOutcome::Failed(value),
        };
        attempt.step("completed", code::OK, Some(area), Some(size), None, None);
        self.flash(area);
        LookOutcome::Seen {
            frame,
            operation_id: attempt.operation_id,
            area,
        }
    }

    /// How long a peer must wait between two captures. The node sets it from its configuration.
    #[cfg_attr(
        not(feature = "server"),
        allow(dead_code, reason = "called by the node through the engine handle")
    )]
    pub fn set_peer_capture_interval(&self, interval: Duration) {
        self.peer_capture_interval_ms.store(
            u64::try_from(interval.as_millis()).unwrap_or(u64::MAX),
            Ordering::Release,
        );
    }

    /// Takes the peer's slot when its last capture is far enough back. The slot is taken when
    /// the capture is admitted, not when it ends, so a slow capture does not let a second in.
    fn admit_peer_capture(&self, peer: &str) -> bool {
        let now = win32::tick_ms();
        let interval = self.peer_capture_interval_ms.load(Ordering::Acquire);
        let Ok(mut last) = self.peer_captures.lock() else {
            return false;
        };
        if !interval_allows(now, last.get(peer).copied(), interval) {
            return false;
        }
        // An entry older than the interval refuses nothing any more: dropped here, so the map
        // holds only the peers that captured within the last interval.
        last.retain(|_, at| !interval_allows(now, Some(*at), interval));
        last.insert(peer.to_owned(), now);
        true
    }

    /// Captures the screen for `caller`.
    ///
    /// Order: the emergency stop refuses first, before any pixel is read; a peer or task that
    /// captured less than the minimum interval ago is refused `busy`; then the pixels are read
    /// and encoded off the async threads. A peer's image is at most 1568 px on its longest side
    /// and 3 MiB encoded; a local caller keeps its own clamp and no size limit. Every capture
    /// writes a step with the caller; the operation id is the `snapshot_id` returned.
    pub async fn capture(
        self: &Arc<Self>,
        request: CaptureRequest,
        caller: Caller,
    ) -> CaptureOutcome {
        let attempt = Attempt::new(self, &caller, request);
        if let Some(refusal) = attempt.emergency() {
            return CaptureOutcome::Refused(refusal);
        }
        if let Some(peer) = caller.peer()
            && !self.admit_peer_capture(peer)
        {
            return CaptureOutcome::Refused(attempt.refused(
                code::BUSY,
                "this caller captured too recently; wait before capturing again",
            ));
        }
        let side = budget(caller.is_local(), request.max_side);
        let local = caller.is_local();
        let done = tokio::task::spawn_blocking(move || take(request, side, local)).await;
        let shot = match attempt.settle(done, |shot| shot.own) {
            Ok(shot) => shot,
            Err(Stopped::Refused(value)) => return CaptureOutcome::Refused(value),
            Err(Stopped::Failed(value)) => return CaptureOutcome::Failed(value),
        };
        attempt.step(
            "completed",
            code::OK,
            Some(shot.area),
            Some((shot.width, shot.height)),
            Some(shot.png.len()),
            None,
        );
        self.flash(shot.area);
        let meta = taken_meta(&attempt.operation_id, attempt.at_unix_ms, &shot);
        CaptureOutcome::Taken {
            png: shot.png,
            meta,
        }
    }

    /// Shows the border on the monitor of the captured area's centre, after the
    /// capture was taken, never during it. Only when nothing holds the scheduler: an action in
    /// progress has its own border up. Never while the person is using the computer. The capture's answer does not wait for
    /// it.
    fn flash(self: &Arc<Self>, area: win32::Rect) {
        if self.border().is_none() {
            return;
        }
        // Not over the person's own work: while they use the computer (or it is locked or
        // stopped) a capture lights nothing (BUG-109).
        let epoch = self.activity.epoch();
        if !matches!(self.state(), super::State::Available) {
            return;
        }
        let Ok(turn) = Arc::clone(&self.scheduler).try_lock_owned() else {
            return;
        };
        // Read here: the blocking task below runs outside the task that knows who asked.
        let colour = self.glow().of_mode(crate::origin::now());
        let me = Arc::clone(self);
        tokio::task::spawn_blocking(move || {
            let _turn = turn;
            let monitor =
                win32::border::monitor_at(area.x + area.width / 2, area.y + area.height / 2);
            // Asked again just before it shows: the person may have started meanwhile.
            let free =
                me.activity.epoch() == epoch && matches!(me.state(), super::State::Available);
            if let (true, Some(border), Some(monitor)) = (free, me.border(), monitor) {
                border.show(monitor, colour);
                // Never put out here at once: the glow of an operation stays up until its end, and
                // another one stays its linger, so a run of captures and acts is one steady glow
                // and not a loose contact (operator, 2026-12-18).
                if border.linger.is_zero() {
                    std::thread::sleep(FLASH);
                }
                if !me.border_held() {
                    border.hide_later();
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// BUG-078: a capture that was taken says so in the words every report uses.
    #[test]
    fn a_capture_that_was_taken_says_completed_and_ok() {
        let r = win32::Rect {
            x: -10,
            y: 0,
            width: 40,
            height: 30,
        };
        let shot = Shot {
            masked: 0,
            mask_ms: 0,
            png: Vec::new(),
            own: false,
            area: r,
            target: json!("desktop"),
            width: 40,
            height: 30,
            scale: 1.0,
            screen: r,
        };
        let meta = taken_meta("op", 5, &shot);
        assert_eq!(
            (&meta["status"], &meta["code"]),
            (&json!("completed"), &json!("ok"))
        );
        assert_eq!(meta["scale"], 1.0);
        assert_eq!(meta["area"]["x"], -10);
        assert_eq!(meta["virtual_screen"]["width"], 40);
    }

    /// BUG-055: a window with another over part of it is not captured; one over nothing of it, one
    /// minimized, or one below it does not count.
    #[test]
    fn a_window_is_covered_only_by_a_shown_window_above_it_that_overlaps_it() {
        use win32::window::{Layer, WindowId};
        let r = |x, y, width, height| win32::Rect {
            x,
            y,
            width,
            height,
        };
        let layer = |id, bounds, minimized, owners: &[i64]| Layer {
            id: WindowId(id),
            bounds,
            minimized,
            owners: owners.iter().map(|o| WindowId(*o)).collect(),
            thread: 40,
            menu: false,
            menu_owner: None,
            process: 0,
        };
        let target = r(100, 100, 400, 300);
        let stack = [
            layer(1, r(0, 0, 50, 50), false, &[]),      // above, elsewhere
            layer(2, r(450, 350, 200, 200), true, &[]), // above, overlaps, minimized
            layer(5, r(150, 150, 100, 100), false, &[3]), // above, overlaps, owned by it (a menu)
            layer(6, r(150, 150, 100, 100), false, &[5, 3]), // owned through its menu
            layer(3, target, false, &[]),               // the window
            layer(4, r(0, 0, 2000, 2000), false, &[]),  // below it
        ];
        assert_eq!(covering(&stack, 3, target), Some(0));
        let mut over = stack.to_vec();
        over[1].minimized = false;
        assert_eq!(covering(&over, 3, target), Some(1));
        // A window owned by another one is not the target's: it covers.
        over[2].owners = vec![WindowId(9)];
        assert_eq!(covering(&over, 3, target), Some(2));
        // Touching edges are not an overlap; one pixel inside is.
        let edge = [
            layer(1, r(500, 100, 10, 10), false, &[]),
            layer(3, target, false, &[]),
        ];
        assert_eq!(covering(&edge, 3, target), Some(0));
        let inside = [
            layer(1, r(499, 100, 10, 10), false, &[]),
            layer(3, target, false, &[]),
        ];
        assert_eq!(covering(&inside, 3, target), Some(1));
        // The topmost window; and one not shown on this desktop, which is refused.
        assert_eq!(covering(&stack, 1, r(0, 0, 50, 50)), Some(0));
        assert_eq!(covering(&stack, 9, target), None);
        // Planchet, area 6 on rc.19: lusrmgr's Action menu is a #32768 popup with no owner. A menu
        // of the window's own thread does not cover it; one of another thread (another window of
        // the same program, or another program) does.
        let mut menu = layer(7, r(150, 150, 100, 100), false, &[]);
        menu.menu = true;
        let with_menu = [menu.clone(), layer(3, target, false, &[])];
        assert_eq!(covering(&with_menu, 3, target), Some(0));
        let mut foreign = menu;
        foreign.thread = 41;
        let with_foreign = [foreign.clone(), layer(3, target, false, &[])];
        assert_eq!(covering(&with_foreign, 3, target), Some(1));
        // Planchet, area 6 on rc.26: mmc's menu runs on another thread, and its thread names the
        // window owning it. Owned by the target, or by a window with the target's root owner, it
        // does not cover; owned by another window, it does.
        let owned_by = |top: i64, owner: i64| {
            let mut menu = foreign.clone();
            menu.menu_owner = Some((WindowId(top), WindowId(owner)));
            menu
        };
        let by_target = [owned_by(3, 3), layer(3, target, false, &[])];
        assert_eq!(covering(&by_target, 3, target), Some(0));
        let by_sibling = [owned_by(12, 10), layer(3, target, false, &[11, 10])];
        assert_eq!(covering(&by_sibling, 3, target), Some(0));
        let by_other = [owned_by(12, 12), layer(3, target, false, &[])];
        assert_eq!(covering(&by_other, 3, target), Some(1));
        // A window that is not a menu is never let through by a menu owner.
        let mut not_menu = owned_by(3, 3);
        not_menu.menu = false;
        let by_not_menu = [not_menu, layer(3, target, false, &[])];
        assert_eq!(covering(&by_not_menu, 3, target), Some(1));
        // A window of the same thread that is not a menu still covers.
        let sibling = [
            layer(8, r(150, 150, 100, 100), false, &[]),
            layer(3, target, false, &[]),
        ];
        assert_eq!(covering(&sibling, 3, target), Some(1));
        // BUG-178 on rc.28: mmc's menu is owned by a window of its own. Showing, of the
        // target's process, with the target in front, it is the target's; not in front, or of
        // another process, or with its thread out of menu mode, it covers.
        let app_menu = |process| Layer {
            menu: true,
            menu_owner: Some((WindowId(70), WindowId(70))),
            thread: 41,
            process,
            ..layer(71, r(150, 150, 100, 100), false, &[])
        };
        let mut aim = layer(3, target, false, &[]);
        aim.process = 4064;
        let ours = [app_menu(4064), aim.clone()];
        assert_eq!(covering_with(&ours, 3, target, true), Some(0));
        assert_eq!(covering_with(&ours, 3, target, false), Some(1));
        let theirs = [app_menu(5000), aim.clone()];
        assert_eq!(covering_with(&theirs, 3, target, true), Some(1));
        let mut closed = app_menu(4064);
        closed.menu_owner = None;
        assert_eq!(covering_with(&[closed, aim], 3, target, true), Some(1));
    }

    #[test]
    fn a_peer_is_held_to_1568_and_a_local_caller_keeps_its_clamp() {
        assert_eq!(budget(false, None), 1568);
        assert_eq!(
            budget(false, Some(4096)),
            1568,
            "a peer cannot ask for more"
        );
        assert_eq!(budget(false, Some(1000)), 1000);
        assert_eq!(budget(false, Some(10)), 256);
        assert_eq!(budget(true, None), 1568);
        assert_eq!(budget(true, Some(4096)), 4096);
        assert_eq!(budget(true, Some(9999)), 4096);
        assert_eq!(budget(true, Some(10)), 256);
    }

    #[test]
    fn an_oversized_encoding_is_retried_at_three_quarters_down_to_256() {
        let mut sides = vec![1568];
        while let Some(next) = next_side(*sides.last().expect("one")) {
            sides.push(next);
        }
        assert_eq!(sides, [1568, 1176, 882, 661, 495, 371, 278, 256]);
        assert_eq!(next_side(256), None);
        assert_eq!(next_side(300), Some(256), "never below 256");
    }

    #[test]
    fn a_peer_waits_the_interval_between_captures_and_a_first_capture_is_free() {
        assert!(interval_allows(1_000, None, 2_000));
        assert!(!interval_allows(2_999, Some(1_000), 2_000));
        assert!(interval_allows(3_000, Some(1_000), 2_000));
        assert!(
            !interval_allows(500, Some(1_000), 2_000),
            "a clock behind the last capture"
        );
        assert!(
            interval_allows(0, Some(0), 0),
            "an interval of zero allows every capture"
        );
    }

    #[test]
    fn the_step_of_a_capture_holds_no_title_and_no_pixels() {
        let caller = Caller::Peer { name: "lab".into() };
        let record = step_record(&StepFacts {
            operation_id: "op1",
            at_unix_ms: 7,
            caller: &caller,
            status: "completed",
            code: "ok",
            elapsed_ms: 12,
            target: "window",
            window: Some(42),
            area: Some(win32::Rect {
                x: 1,
                y: 2,
                width: 30,
                height: 40,
            }),
            image: Some((15, 20)),
            bytes: Some(900),
            detail: None,
        });
        assert_eq!(record["action"], "screen_capture");
        assert_eq!(record["caller"], json!({ "kind": "peer", "name": "lab" }));
        assert_eq!(record["operation_id"], "op1");
        let p = &record["parameters"];
        assert_eq!(p["target"], "window");
        assert_eq!(p["window"], 42);
        assert_eq!(
            p["area"],
            json!({ "x": 1, "y": 2, "width": 30, "height": 40 })
        );
        assert_eq!(p["image"], json!({ "width": 15, "height": 20 }));
        assert_eq!(p["bytes"], 900);
        let text = record.to_string();
        for forbidden in ["title", "pixels", "png", "data"] {
            assert!(!text.contains(forbidden), "{forbidden} in {text}");
        }
    }

    #[test]
    fn a_refused_capture_records_only_what_is_known() {
        let caller = Caller::local("hand", None);
        let record = step_record(&StepFacts {
            operation_id: "op2",
            at_unix_ms: 1,
            caller: &caller,
            status: "refused",
            code: "emergency_stop",
            elapsed_ms: 0,
            target: "desktop",
            window: None,
            area: None,
            image: None,
            bytes: None,
            detail: Some("window 7 is covered in part by 1 other window(s)"),
        });
        assert_eq!(record["parameters"], json!({ "target": "desktop" }));
        assert_eq!(record["status"], "refused");
        assert_eq!(record["code"], "emergency_stop");
        // BUG-181: a refusal keeps why, as the answer said it.
        assert_eq!(
            record["detail"],
            "window 7 is covered in part by 1 other window(s)"
        );
    }

    #[test]
    fn the_target_is_named_by_what_was_asked() {
        let mut request = CaptureRequest::default();
        assert_eq!(target_kind(&request), "desktop");
        request.region = Some((0, 0, 1, 1));
        assert_eq!(target_kind(&request), "region");
        request.window = Some(5);
        assert_eq!(target_kind(&request), "window");
    }

    /// BUG-170: a read-only run, refused windows_activate, is still told a read that moves nothing.
    /// BUG-216: the picture of a covered window is its own, never what is over it; and one that
    /// something covered while the screen was read is not answered from the screen (BUG-055).
    #[test]
    fn a_covered_window_gives_its_own_picture_and_never_the_screens() {
        let shot = |n: u8| {
            Ok(win32::capture::Bgra {
                width: 1,
                height: 1,
                pixels: vec![n; 4],
            })
        };
        // What is over the window before the screen is read, and after.
        let taken = |before: usize, after: usize, own: Result<win32::capture::Bgra, String>| {
            let asked = std::cell::Cell::new(0);
            pixels_of(
                5,
                || {
                    let over = if asked.replace(1) == 0 { before } else { after };
                    if over == 0 {
                        Ok(())
                    } else {
                        Err(NotTaken::Covered(over))
                    }
                },
                || shot(1),
                || own,
            )
        };
        let told = |taken: Result<(win32::capture::Bgra, bool), NotTaken>| {
            taken.ok().map(|(shot, own)| (shot.pixels[0], own))
        };
        assert_eq!(told(taken(0, 0, shot(2))), Some((1, false)));
        assert_eq!(told(taken(2, 2, shot(2))), Some((2, true)));
        assert_eq!(told(taken(0, 1, shot(2))), Some((2, true)));
        match taken(2, 2, Err("no".into())) {
            Err(NotTaken::Refused(code, why)) => {
                assert_eq!(code, "window_covered");
                assert!(
                    why.contains("covered in part by 2") && why.ends_with("no"),
                    "{why}"
                );
            }
            _ => panic!("a covered window with no picture is refused"),
        }
    }

    /// The covered windows open now, read where they are: prints ids, how many windows are over
    /// each and how many lines were read, never a title or a text.
    #[test]
    #[ignore = "reads the covered windows of this desktop; changes nothing"]
    fn the_covered_windows_open_now_are_read_where_they_are() {
        let screen = win32::virtual_screen();
        for window in win32::window::list_windows().expect("the windows") {
            let request = CaptureRequest {
                window: Some(window.id.0),
                ..CaptureRequest::default()
            };
            let Ok((area, _)) = locate(request, screen) else {
                continue;
            };
            let Err(NotTaken::Covered(over)) = covered(window.id.0, area) else {
                continue;
            };
            let start = Instant::now();
            let told = match take(request, DEFAULT_SIDE, true) {
                Ok(shot) => {
                    let text = crate::tools::text_of_picture(&shot.png);
                    let lines = text["lines"].as_array().map_or(0, Vec::len);
                    format!("own picture {}, {lines} lines of text", shot.own)
                }
                Err(NotTaken::Refused(code, _)) => format!("refused {code}"),
                Err(NotTaken::Failed(why)) => format!("failed: {why}"),
                Err(NotTaken::Covered(_)) => "covered".to_owned(),
            };
            println!(
                "window {} under {over}: {told}, {} ms",
                window.id.0,
                start.elapsed().as_millis()
            );
        }
    }

    #[test]
    fn a_covered_refusal_names_a_read_that_moves_nothing() {
        let detail = covered_detail(5, 2);
        assert!(detail.contains("windows_activate"), "{detail}");
        assert!(detail.contains("screen true"), "{detail}");
        assert!(detail.contains("moving nothing"), "{detail}");
    }

    #[test]
    fn intersect_clips_and_rejects_disjoint() {
        let screen = win32::Rect {
            x: -100,
            y: 0,
            width: 300,
            height: 100,
        };
        let r = intersect(
            win32::Rect {
                x: 150,
                y: 50,
                width: 100,
                height: 100,
            },
            screen,
        );
        assert_eq!(
            r,
            Some(win32::Rect {
                x: 150,
                y: 50,
                width: 50,
                height: 50
            })
        );
        assert_eq!(
            intersect(
                win32::Rect {
                    x: 500,
                    y: 0,
                    width: 10,
                    height: 10
                },
                screen
            ),
            None
        );
    }
}
