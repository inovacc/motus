//! A picture of the target monitor before and after every action Motus carries out, with a small
//! record between them. Always on: nothing in the settings turns it off.
//!
//! The files stay in `evidence/` under the Motus data directory, three per action and named so
//! that they sort by age: `<unix ms>-<operation id>-1-before.png`, `...-2-after.png` and
//! `<unix ms>-<operation id>.json`. The folder is a ring: it holds at most [`MAX_IMAGES`]
//! pictures, and each new one removes the oldest. A record older than every picture goes too.
//!
//! The act only takes the two pictures. A thread covers the personal data in them and writes them
//! after it (BUG-318): until then the record says `pending`, and nothing uncovered is written.
//!
//! The record always says which action ran, how it ended and which window it acted on. In debug
//! mode (`[evidence] debug = true`, or `MOTUS_DEBUG=1`) it also keeps the intention (the action's
//! audit parameters and who asked; never typed or pasted text), the window's title and place, and
//! the window's controls as AutoItX lists them. Control texts can hold what is on screen, so the
//! debug part is for a person diagnosing a run on their own machine.

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::SyncSender;
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use win32::Rect;
use win32::capture::Bgra;
use win32::window::WindowId;

use crate::covered::Covers;
use crate::timings::{Clock, Laps, Line};

/// The most pictures the folder holds.
pub const MAX_IMAGES: usize = 50;

/// The longest side of a stored picture, in pixels; a larger monitor is shrunk to it.
pub(crate) const MAX_SIDE: u32 = 1920;

// The digit keeps the two pictures of one action in the order they were taken.
const BEFORE: &str = "1-before";
const AFTER: &str = "2-after";

/// One picture taken around an act: in memory only until it is covered.
pub struct Look {
    pub frame: Arc<Bgra>,
    area: Rect,
    /// The control the act is on, in screen coordinates: outlined in the picture.
    mark: Option<Rect>,
}

/// What an act leaves to be written: its two pictures, its record and its video.
pub struct Kept {
    pub stem: String,
    pub before: Result<Look, String>,
    pub after: Result<Look, String>,
    pub record: Value,
    pub clip: Option<Clip>,
}

/// The video of an act that is over: closes it, and says where it is or why there is none.
pub type Clip = Box<dyn FnOnce() -> Value + Send>;

type Job = Box<dyn FnOnce() + Send>;

/// The one thread that covers and writes, started at the first act.
struct Worker {
    jobs: SyncSender<Job>,
    thread: JoinHandle<()>,
}

pub struct Evidence {
    folder: Arc<Folder>,
    debug: bool,
    covers: Arc<Covers>,
    worker: Mutex<Option<Worker>>,
    /// The jobs handed over and not yet ended.
    busy: Arc<AtomicUsize>,
}

/// One job counted in `busy` until this goes.
struct Counted(Arc<AtomicUsize>);

impl Drop for Counted {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

/// The ring of files.
struct Folder {
    dir: PathBuf,
    max_images: usize,
    /// One writer at a time: the ring is counted and trimmed under it.
    ring: Mutex<()>,
}

impl Evidence {
    pub fn new(dir: PathBuf, debug: bool) -> Self {
        Self {
            folder: Arc::new(Folder::new(dir, MAX_IMAGES)),
            debug,
            covers: Arc::new(Covers::new()),
            worker: Mutex::new(None),
            busy: Arc::new(AtomicUsize::new(0)),
        }
    }

    /// How many jobs are waiting or being written.
    pub fn busy(&self) -> usize {
        self.busy.load(Ordering::SeqCst)
    }

    pub fn debug(&self) -> bool {
        self.debug
    }

    /// The covered pictures, shared with the video of the act.
    pub fn covers(&self) -> Arc<Covers> {
        Arc::clone(&self.covers)
    }

    /// The name the files of one action share.
    pub fn stem(at_unix_ms: u128, operation_id: &str) -> String {
        format!("{at_unix_ms:013}-{operation_id}")
    }

    /// Takes one picture and covers nothing: [`Evidence::keep`] does, after the act. Blocking: call
    /// it from a blocking thread.
    pub fn look(area: Rect, mark: Option<Rect>) -> Result<Look, String> {
        // A window that asks a secret is never in a picture (BUG-106): asked before the pixels are
        // read and again after, for one that came meanwhile. Not knowing counts as one being there.
        let secret = || win32::window::secret_window_on(area).unwrap_or(true);
        let refused = || {
            "a Windows credential, consent or sign-in window is on the area: no picture is kept"
                .to_owned()
        };
        if secret() {
            return Err(refused());
        }
        let frame =
            win32::capture::capture(area).map_err(|e| format!("capture the screen: {e}"))?;
        if secret() {
            return Err(refused());
        }
        Ok(Look {
            frame: Arc::new(frame),
            area,
            mark,
        })
    }

    /// Hands what an act left to the thread that covers and writes it, and answers what the act's
    /// report carries: the three files, or why one is missing. The record is written at once with
    /// `pending`, and again without it when its pictures are there or the reason they are not.
    /// Blocking: with two acts still being written it waits until there is room for this one.
    pub fn keep(&self, kept: Kept) -> Value {
        let asked = Instant::now();
        let (folder, covers) = (Arc::clone(&self.folder), Arc::clone(&self.covers));
        let told = folder.promise(&kept);
        // The jobs ahead of this one.
        let busy = self.busy();
        self.hand_over(Box::new(move || {
            let waited = asked.elapsed();
            let mut laps = Laps::start();
            let operation = operation_of(&kept.stem).map(str::to_owned);
            let pictures = folder.write_timed(kept, &mut laps, |look, laps| {
                draw(look, |shot| covers.cover(shot), laps)
            });
            crate::timings::send(evidence_line(
                operation.as_deref(),
                crate::coordination::Now::real().unix_ms,
                waited,
                &laps,
                pictures,
                busy,
            ));
        }));
        told
    }

    fn hand_over(&self, job: Job) {
        self.busy.fetch_add(1, Ordering::SeqCst);
        let counted = Counted(Arc::clone(&self.busy));
        let job: Job = Box::new(move || {
            let _counted = counted;
            job();
        });
        let mut worker = self.worker.lock().unwrap_or_else(PoisonError::into_inner);
        if worker.is_none() {
            // One is being written and one waits.
            let (jobs, waiting) = std::sync::mpsc::sync_channel::<Job>(1);
            match std::thread::Builder::new()
                .name("motus-evidence".into())
                .spawn(move || {
                    for job in waiting {
                        // One act that cannot be written does not end the thread for the next ones.
                        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(job));
                    }
                }) {
                Ok(thread) => *worker = Some(Worker { jobs, thread }),
                Err(e) => {
                    tracing::warn!(error = %e, "no thread for the evidence: written by the act");
                    drop(worker);
                    job();
                    return;
                }
            }
        }
        if let Some(Worker { jobs, .. }) = worker.as_ref()
            && let Err(back) = jobs.send(job)
        {
            (back.0)();
        }
    }
}

impl Drop for Evidence {
    /// What the last acts left is written before Motus goes.
    fn drop(&mut self) {
        let worker = self
            .worker
            .get_mut()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        if let Some(Worker { jobs, thread }) = worker {
            drop(jobs);
            let _ = thread.join();
        }
    }
}

/// The PNG of one picture: covered by `cover`, its control outlined, and shrunk. The covering is
/// the lap `mask`, the shrinking and encoding the lap `encode`.
fn draw<C: Clock>(
    look: &Look,
    cover: impl FnOnce(&Bgra) -> Result<Bgra, String>,
    laps: &mut Laps<C>,
) -> Result<Vec<u8>, String> {
    laps.pass();
    let covered = cover(&look.frame);
    laps.lap("mask");
    let mut frame = covered.map_err(|why| {
        format!("{why}: personal data could not be covered, so no evidence picture is kept")
    })?;
    if let Some(mark) = look.mark {
        outline(&mut frame.pixels, look.area, mark);
    }
    laps.pass();
    let (image, _) = crate::image::fit(frame.width, frame.height, &frame.pixels, MAX_SIDE);
    let png = crate::image::png(&image);
    laps.lap("encode");
    png.map_err(|e| format!("encode the picture: {e}"))
}

/// The operation id in a stem: what follows its first `-`.
fn operation_of(stem: &str) -> Option<&str> {
    stem.split_once('-')
        .map(|(_, operation)| operation)
        .filter(|operation| !operation.is_empty())
}

/// The `timings.jsonl` line of one act's evidence: numbers, fixed words and the operation id.
fn evidence_line<C: Clock>(
    operation: Option<&str>,
    unix_ms: u64,
    waited: Duration,
    laps: &Laps<C>,
    pictures: u64,
    busy: usize,
) -> Value {
    Line::new(crate::timings::Kind::Evidence, unix_ms, operation, None)
        .ms("waited", waited)
        .count("pictures", pictures)
        .count("busy", u64::try_from(busy).unwrap_or(u64::MAX))
        .laps(laps)
        .finish()
}

/// One picture as the report and the record tell it.
fn side(shot: &Result<PathBuf, String>) -> Value {
    match shot {
        Ok(path) => json!({ "path": path.to_string_lossy() }),
        Err(why) => json!({ "error": why }),
    }
}

impl Folder {
    fn new(dir: PathBuf, max_images: usize) -> Self {
        Self {
            dir,
            max_images: max_images.max(2),
            ring: Mutex::new(()),
        }
    }

    fn picture(&self, stem: &str, phase: &str) -> PathBuf {
        self.dir.join(format!("{stem}-{phase}.png"))
    }

    /// Writes the record of an act whose pictures are still to be covered, and answers what its
    /// report carries.
    fn promise(&self, kept: &Kept) -> Value {
        let will = |look: &Result<Look, String>, phase: &str| match look {
            Ok(_) => Ok(self.picture(&kept.stem, phase)),
            Err(why) => Err(why.clone()),
        };
        let mut record = kept.record.clone();
        record["pending"] = json!(true);
        self.record(
            &kept.stem,
            &will(&kept.before, BEFORE),
            &will(&kept.after, AFTER),
            record,
        )
    }

    /// [`Folder::write_timed`] with no one to read the times.
    #[cfg(test)]
    fn write(&self, kept: Kept, draw: impl Fn(&Look) -> Result<Vec<u8>, String>) {
        self.write_timed(kept, &mut Laps::start(), |look, _| draw(look));
    }

    /// Covers and writes the pictures of an act, closes its video, and writes its record anew.
    /// Answers how many pictures were written. Saving is the lap `write`, the video's closing
    /// `clip_close`; what `draw` does not name goes to `other`.
    fn write_timed<C: Clock>(
        &self,
        kept: Kept,
        laps: &mut Laps<C>,
        draw: impl Fn(&Look, &mut Laps<C>) -> Result<Vec<u8>, String>,
    ) -> u64 {
        let Kept {
            stem,
            before,
            after,
            mut record,
            clip,
        } = kept;
        let one = |look: Result<Look, String>, phase: &str, laps: &mut Laps<C>| {
            look.and_then(|look| draw(&look, laps)).and_then(|png| {
                laps.pass();
                let saved = self.save(&stem, phase, &png);
                laps.lap("write");
                saved
            })
        };
        let before = one(before, BEFORE, laps);
        let after = one(after, AFTER, laps);
        if let Some(clip) = clip {
            laps.pass();
            let recording = clip();
            laps.lap("clip_close");
            record["recording"] = recording;
        }
        self.record(&stem, &before, &after, record);
        laps.pass();
        u64::from(before.is_ok()).saturating_add(u64::from(after.is_ok()))
    }

    /// Writes one picture and trims the ring to its limit.
    fn save(&self, stem: &str, phase: &str, png: &[u8]) -> Result<PathBuf, String> {
        let _ring = self
            .ring
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        std::fs::create_dir_all(&self.dir)
            .map_err(|e| format!("create the evidence folder: {e}"))?;
        let path = self.picture(stem, phase);
        std::fs::write(&path, png).map_err(|e| format!("write the picture: {e}"))?;
        self.trim();
        Ok(path)
    }

    /// Writes the record that sits between the two pictures and returns what the report of the
    /// action carries: the folder's three files, or why one is missing.
    fn record(
        &self,
        stem: &str,
        before: &Result<PathBuf, String>,
        after: &Result<PathBuf, String>,
        mut record: Value,
    ) -> Value {
        let (before, after) = (side(before), side(after));
        if let Some(map) = record.as_object_mut() {
            map.insert("before".into(), before.clone());
            map.insert("after".into(), after.clone());
        }
        let path = self.dir.join(format!("{stem}.json"));
        let written = {
            let _ring = self
                .ring
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            std::fs::create_dir_all(&self.dir)
                .and_then(|()| {
                    std::fs::write(
                        &path,
                        serde_json::to_vec_pretty(&record).unwrap_or_default(),
                    )
                })
                .map_err(|e| format!("write the evidence record: {e}"))
        };
        let record = match written {
            Ok(()) => json!({ "path": path.to_string_lossy() }),
            Err(why) => json!({ "error": why }),
        };
        json!({ "before": before, "after": after, "record": record })
    }

    /// Removes the oldest pictures until at most `max_images` are left, then the records older than
    /// every picture left: a newer one may still wait for its own. A file that cannot be removed is left and tried again next time.
    fn trim(&self) {
        let Ok(entries) = std::fs::read_dir(&self.dir) else {
            return;
        };
        let mut pictures = Vec::new();
        let mut records = Vec::new();
        for name in entries
            .flatten()
            .filter_map(|e| e.file_name().into_string().ok())
        {
            if name.ends_with(".png") {
                // Only the pictures of acts: one an objective saved here under its own name is not
                // counted and never removed (BUG-346).
                if picture_stem(&name).is_some() {
                    pictures.push(name);
                }
            } else if name.ends_with(".json") {
                records.push(name);
            }
        }
        // The names start with the time in a fixed width, so the name order is the age order.
        pictures.sort();
        let extra = pictures.len().saturating_sub(self.max_images);
        for name in pictures.drain(..extra) {
            let _ = std::fs::remove_file(self.dir.join(name));
        }
        for record in records {
            let stem = record.trim_end_matches(".json");
            if pictures
                .first()
                .and_then(|p| picture_stem(p))
                .is_some_and(|oldest| stem < oldest)
            {
                let _ = std::fs::remove_file(self.dir.join(&record));
            }
        }
    }
}

/// The stem of a picture's file name, `None` for a name this module did not write.
fn picture_stem(name: &str) -> Option<&str> {
    let name = name.strip_suffix(".png")?;
    name.strip_suffix("-1-before")
        .or_else(|| name.strip_suffix("-2-after"))
}

/// Whether the environment asks for debug mode.
pub fn debug_from_env() -> bool {
    std::env::var_os("MOTUS_DEBUG").is_some_and(|v| v == "1" || v.eq_ignore_ascii_case("true"))
}

/// The window an action acts on, as the record always names it: id, class and process. `None`
/// when no window is in front or the window is gone.
pub fn window_brief(window: Option<WindowId>) -> Value {
    match window.and_then(win32::window::window_info) {
        Some(w) => {
            json!({ "window_id": w.id.0, "class": w.class, "process": w.process, "pid": w.pid })
        }
        None => Value::Null,
    }
}

/// One control of a window's map as JSON, the same in the answer of `windows_inspect` and in the
/// debug part of the evidence record: class, instance, selector, position, and when the control
/// has a handle its id, kind and flags. A password field carries `text_withheld` and no text.
///
/// It names its reader (`win32`). With a state it also carries what can be done with it (`actions`, or `no_action_reason`)
/// and, in a dialog, the `role` of a standard button.
pub fn control_row(c: &win32::grip::Control, dialog: bool) -> Value {
    control_row_of(c, dialog)
}

/// One element UI Automation read that AutoItX cannot address. `windows_control_act` does not
/// reach it: its `actions` are empty and the reason is `pointer_only`, with the rectangle to
/// aim the pointer at.
#[cfg_attr(
    not(feature = "server"),
    allow(dead_code, reason = "used by the MCP server only")
)]
pub fn element_row(e: &win32::uia::Element) -> Value {
    let mut row = json!({
        "reader": "uia",
        "depth": e.depth,
        "kind": e.kind,
        "name": e.name,
        "automation_id": e.automation_id,
        "class": e.class,
        "position": e.position.map(|[left, top, right, bottom]| {
            json!({ "left": left, "top": top, "right": right, "bottom": bottom })
        }),
        "enabled": e.enabled,
        "offscreen": e.offscreen,
        "actions": [],
        "no_action_reason": "pointer_only",
    });
    if e.password {
        row["value_withheld"] = json!(true);
    } else if let Some(value) = &e.value {
        row["value"] = json!(value);
    }
    // A state, never content: on, off, expanded, collapsed (BUG-138).
    if let Some(state) = e.state {
        row["state"] = json!(state);
    }
    // Which tab or item is the selected one (BUG-172); a state, never content.
    if let Some(selected) = e.selected {
        row["selected"] = json!(selected);
    }
    row
}

fn control_row_of(c: &win32::grip::Control, dialog: bool) -> Value {
    let mut row = json!({
        // Who read this row; an `elements` row of the window map says `uia`.
        "reader": "win32",
        "class": c.class,
        "instance": c.instance,
        "selector": c.selector,
        "position": c.position.map(|[left, top, right, bottom]| {
            json!({ "left": left, "top": top, "right": right, "bottom": bottom })
        }),
    });
    let mut password = false;
    if let Some(s) = c.state {
        password = s.kind == win32::grip::Kind::Password;
        row["id"] = json!(s.id);
        row["kind"] = json!(s.kind.name());
        row["visible"] = json!(s.visible);
        row["enabled"] = json!(s.enabled);
        if s.default {
            row["default"] = json!(true);
        }
        if s.read_only {
            row["read_only"] = json!(true);
        }
        if let Some(check) = s.check {
            row["check"] = json!(check.name());
        }
        if let Some(role) = win32::grip::role_of(dialog, &s) {
            row["role"] = json!(role);
        }
        match win32::grip::actions_of(&s) {
            Ok(actions) => row["actions"] = json!(actions),
            Err(why) => {
                row["actions"] = json!([]);
                row["no_action_reason"] = json!(why);
            }
        }
    }
    use win32::grip::{Items, Kind};
    match &c.items {
        Some(Items::List {
            row_count,
            column_count,
            rows,
            selected,
            truncated,
        }) => {
            row["items"] = json!({
                "row_count": row_count,
                "column_count": column_count,
                "rows": rows,
                "selected": selected,
                "truncated": truncated,
            });
        }
        Some(Items::Tree { nodes, truncated }) => {
            let nodes: Vec<Value> = nodes
                .iter()
                .map(|n| json!({ "path": n.path, "text": n.text }))
                .collect();
            row["items"] = json!({ "nodes": nodes, "truncated": truncated });
        }
        // A list or a tree that could not be read says so.
        None if c
            .state
            .is_some_and(|s| matches!(s.kind, Kind::ListView | Kind::TreeView)) =>
        {
            row["items_code"] = json!("items_unreadable");
        }
        None => {}
    }
    match &c.text {
        Ok(_) if password => row["text_withheld"] = json!(true),
        Ok(read) => {
            row["text"] = json!(read.text);
            row["text_truncated"] = json!(read.truncated);
        }
        Err(e) => row["text_code"] = json!(e.code()),
    }
    row
}

/// What debug mode adds about the window in control: its title and place, and its controls as
/// AutoItX lists them. Every ending is a value with a known code; nothing here fails the action.
pub fn window_debug(window: Option<WindowId>) -> Value {
    let Some(id) = window else {
        return json!({ "code": "no_window", "detail": "no window was in front" });
    };
    let info = win32::window::window_info(id);
    let controls = match win32::grip::window_controls(id) {
        Ok(listed) => json!({
            "code": crate::code::OK,
            "truncated": listed.truncated,
            "controls": listed
                .controls
                .iter()
                .map(|c| control_row(c, listed.window.dialog))
                .collect::<Vec<_>>(),
        }),
        Err(e) => json!({ "code": e.code(), "detail": e.to_string() }),
    };
    // A hidden or untitled window is not one `windows_list` shows, but it exists and has controls.
    let mut told = match info {
        Some(w) => json!({
            "window_id": w.id.0,
            "listed": true,
            "title": w.title,
            "class": w.class,
            "process": w.process,
            "pid": w.pid,
            "bounds": [w.bounds.x, w.bounds.y, w.bounds.width, w.bounds.height],
            "minimized": w.minimized,
            "maximized": w.maximized,
        }),
        None => json!({ "window_id": id.0, "listed": false }),
    };
    told["components"] = controls;
    told
}

/// How wide the outline of a control is, in pixels of the screen.
const OUTLINE: i32 = 3;
/// Its colour, as the picture holds it (blue, green, red, alpha): a strong red.
const OUTLINE_BGRA: [u8; 4] = [0x30, 0x30, 0xE0, 0xFF];

/// Draws a frame [`OUTLINE`] pixels wide just inside `mark` (screen coordinates) on `pixels`, a
/// picture of `area` in BGRA rows top down (the operator, 2026-12-14: the pictures of a control
/// act show the control). What of the frame falls outside the picture is not drawn.
fn outline(pixels: &mut [u8], area: Rect, mark: Rect) {
    let (width, height) = (area.width.max(0), area.height.max(0));
    let x0 = mark.x.saturating_sub(area.x);
    let y0 = mark.y.saturating_sub(area.y);
    let x1 = x0.saturating_add(mark.width.max(0));
    let y1 = y0.saturating_add(mark.height.max(0));
    let mut paint = |from: i32, to: i32, y: i32| {
        for x in from.max(0)..to.min(width) {
            let at =
                usize::try_from(y.saturating_mul(width).saturating_add(x)).unwrap_or(usize::MAX);
            if let Some(pixel) = at.checked_mul(4).and_then(|i| pixels.get_mut(i..i + 4)) {
                pixel.copy_from_slice(&OUTLINE_BGRA);
            }
        }
    };
    for y in y0.max(0)..y1.min(height) {
        if y < y0.saturating_add(OUTLINE) || y >= y1.saturating_sub(OUTLINE) {
            paint(x0, x1, y);
        } else {
            paint(x0, x0.saturating_add(OUTLINE), y);
            paint(x1.saturating_sub(OUTLINE), x1, y);
        }
    }
}

#[cfg(test)]
mod tests {

    /// The outline of a control act: a frame just inside the control, clipped to the picture,
    /// the inside and the outside left as they were.
    #[test]
    fn a_control_is_outlined_inside_its_rectangle_and_clipped() {
        let area = Rect {
            x: 100,
            y: 50,
            width: 20,
            height: 10,
        };
        let at = |pixels: &[u8], x: usize, y: usize| {
            pixels[(y * 20 + x) * 4..(y * 20 + x) * 4 + 4].to_vec()
        };
        let mut pixels = vec![0u8; 20 * 10 * 4];
        outline(
            &mut pixels,
            area,
            Rect {
                x: 102,
                y: 51,
                width: 10,
                height: 8,
            },
        );
        assert_eq!(at(&pixels, 2, 1), OUTLINE_BGRA);
        assert_eq!(at(&pixels, 11, 8), OUTLINE_BGRA);
        assert_eq!(at(&pixels, 4, 4), OUTLINE_BGRA, "the left side");
        assert_eq!(at(&pixels, 6, 4), vec![0; 4], "the inside");
        assert_eq!(at(&pixels, 1, 1), vec![0; 4], "left of the control");
        assert_eq!(at(&pixels, 12, 4), vec![0; 4], "right of the control");
        // A control partly off the picture is drawn where it shows, and nothing panics.
        let mut pixels = vec![0u8; 20 * 10 * 4];
        outline(
            &mut pixels,
            area,
            Rect {
                x: 90,
                y: 40,
                width: 15,
                height: 15,
            },
        );
        assert_eq!(at(&pixels, 4, 4), OUTLINE_BGRA);
        assert_eq!(
            at(&pixels, 0, 0),
            vec![0; 4],
            "inside, at the corner of the picture"
        );
        let mut pixels = vec![0u8; 20 * 10 * 4];
        outline(
            &mut pixels,
            area,
            Rect {
                x: i32::MAX - 1,
                y: i32::MIN,
                width: i32::MAX,
                height: 5,
            },
        );
        assert!(pixels.iter().all(|b| *b == 0));
    }
    use super::*;
    use std::path::Path;
    use std::sync::atomic::AtomicU64;

    fn folder(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("motus-evidence-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    fn names(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(dir)
            .expect("the folder")
            .flatten()
            .filter_map(|e| e.file_name().into_string().ok())
            .collect();
        names.sort();
        names
    }

    /// The picture before an act on the real screen, once Motus has written it.
    fn live_picture(dir: &std::path::Path, name: &str) -> PathBuf {
        let evidence = Evidence::new(dir.to_path_buf(), true);
        let told = evidence.keep(Kept {
            stem: Evidence::stem(1, name),
            before: Evidence::look(win32::virtual_screen(), None),
            after: Err("not taken".into()),
            record: json!({}),
            clip: None,
        });
        drop(evidence);
        PathBuf::from(
            told["before"]["path"]
                .as_str()
                .expect("a picture of the screen"),
        )
    }

    fn look(value: u8) -> Look {
        Look {
            frame: Arc::new(Bgra {
                width: 2,
                height: 2,
                pixels: vec![value; 16],
            }),
            area: Rect {
                x: 0,
                y: 0,
                width: 2,
                height: 2,
            },
            mark: None,
        }
    }

    fn read(told: &Value) -> Value {
        let path = told["record"]["path"].as_str().expect("the record's path");
        serde_json::from_slice(&std::fs::read(path).expect("read")).expect("json")
    }

    /// BUG-318: the report names the pictures at once; the record says they are pending until they
    /// are covered and written, and says so of one that could not be.
    #[test]
    fn the_pictures_are_promised_at_once_and_written_after() {
        let dir = folder("promise");
        let evidence = Folder::new(dir.clone(), MAX_IMAGES);
        let stem = Evidence::stem(9, "op9");
        let kept = Kept {
            stem: stem.clone(),
            before: Ok(look(1)),
            after: Ok(look(2)),
            record: json!({ "action": "mouse_click" }),
            clip: Some(Box::new(|| json!({ "path": "a.mp4", "frames": 3 }))),
        };
        let told = evidence.promise(&kept);
        assert_eq!(read(&told)["pending"], true);
        assert_eq!(names(&dir), [format!("{stem}.json")], "no picture yet");
        // Another act's picture trims the ring meanwhile: the record that waits stays.
        evidence
            .save(&Evidence::stem(8, "op8"), BEFORE, b"png")
            .expect("saved");
        assert!(names(&dir).contains(&format!("{stem}.json")));
        evidence.write(kept, |look| match look.frame.pixels[0] {
            1 => Ok(b"covered".to_vec()),
            _ => Err("not read".into()),
        });
        let record = read(&told);
        assert!(record["pending"].is_null(), "{record}");
        assert_eq!(record["before"], told["before"]);
        assert_eq!(record["after"]["error"], "not read");
        assert_eq!(record["recording"]["frames"], 3);
        let before = told["before"]["path"].as_str().expect("the picture");
        assert_eq!(std::fs::read(before).expect("read"), b"covered");
        assert!(
            !std::path::Path::new(told["after"]["path"].as_str().expect("promised")).exists(),
            "a picture that could not be covered is not written"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// BUG-346: pictures saved in the folder under other names do not push the acts' own out of it.
    #[test]
    fn pictures_of_other_names_are_not_counted_and_not_removed() {
        let dir = folder("foreign");
        std::fs::create_dir_all(&dir).expect("the folder");
        for n in 0..6 {
            std::fs::write(dir.join(format!("saved-by-an-objective-{n}.png")), b"png")
                .expect("saved");
        }
        let evidence = Folder::new(dir.clone(), 4);
        for n in 1..=3 {
            act(&evidence, n);
        }
        let names = names(&dir);
        assert_eq!(
            names.iter().filter(|n| n.starts_with("saved-by")).count(),
            6
        );
        // The limit of four holds the two pictures of each of the last two acts.
        let own: Vec<_> = names.iter().filter(|n| picture_stem(n).is_some()).collect();
        assert_eq!(own.len(), 4, "{names:?}");
        assert!(own.iter().all(|n| !n.contains("op1")), "{names:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// What was handed over is written when the evidence goes, a job that panics included.
    #[test]
    fn the_worker_ends_what_it_was_given_before_it_goes() {
        let dir = folder("worker");
        let evidence = Evidence::new(dir.clone(), false);
        let done = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        evidence.hand_over(Box::new(|| panic!("one act that cannot be written")));
        for _ in 0..3 {
            let done = Arc::clone(&done);
            evidence.hand_over(Box::new(move || {
                std::thread::sleep(std::time::Duration::from_millis(5));
                done.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            }));
        }
        drop(evidence);
        assert_eq!(done.load(std::sync::atomic::Ordering::SeqCst), 3);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A clock the test sets, in milliseconds.
    struct Set(Arc<AtomicU64>);

    impl Clock for Set {
        fn now(&self) -> Duration {
            Duration::from_millis(self.0.load(Ordering::SeqCst))
        }
    }

    #[test]
    fn an_evidence_line_has_its_operation_its_stages_and_a_total_they_sum_to() {
        let dir = folder("line");
        let evidence = Folder::new(dir.clone(), MAX_IMAGES);
        let time = Arc::new(AtomicU64::new(0));
        let mut laps = Laps::with(Set(Arc::clone(&time)));
        let closing = Arc::clone(&time);
        let stem = Evidence::stem(9, "op-7f");
        let kept = Kept {
            stem: stem.clone(),
            before: Ok(look(1)),
            after: Ok(look(2)),
            record: json!({}),
            clip: Some(Box::new(move || {
                closing.fetch_add(40, Ordering::SeqCst);
                json!({})
            })),
        };
        let pictures = evidence.write_timed(kept, &mut laps, |_, laps| {
            time.fetch_add(10, Ordering::SeqCst);
            laps.lap("mask");
            time.fetch_add(3, Ordering::SeqCst);
            laps.lap("encode");
            Ok(b"png".to_vec())
        });
        let waited = Duration::from_millis(5);
        let line = evidence_line(operation_of(&stem), 77, waited, &laps, pictures, 1);
        assert_eq!(line["kind"], "evidence");
        assert_eq!(line["at_ms"], 77);
        assert_eq!(line["operation"], "op-7f");
        assert_eq!(line["waited"], 5);
        assert_eq!(line["pictures"], 2);
        assert_eq!(line["busy"], 1);
        assert_eq!(line["mask"], 20);
        assert_eq!(line["encode"], 6);
        assert_eq!(line["write"], 0);
        assert_eq!(line["clip_close"], 40);
        assert_eq!(line["other"], 0);
        assert_eq!(line["total"], 66);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_operation_is_what_follows_the_first_dash_of_the_stem() {
        assert_eq!(operation_of("0001700000000-op-7f"), Some("op-7f"));
        assert_eq!(operation_of("0001700000000-"), None);
        assert_eq!(operation_of("nostem"), None);
    }

    #[test]
    fn busy_counts_a_job_until_it_ends() {
        let dir = folder("busy");
        let evidence = Evidence::new(dir.clone(), false);
        assert_eq!(evidence.busy(), 0);
        let (started, has_started) = std::sync::mpsc::channel::<()>();
        let (release, hold) = std::sync::mpsc::channel::<()>();
        evidence.hand_over(Box::new(move || {
            let _ = started.send(());
            let _ = hold.recv();
        }));
        has_started.recv().expect("the job started");
        assert_eq!(evidence.busy(), 1);
        drop(release);
        let deadline = Instant::now() + Duration::from_secs(10);
        while evidence.busy() != 0 {
            assert!(
                Instant::now() < deadline,
                "the job was not counted as ended"
            );
            std::thread::sleep(Duration::from_millis(5));
        }

        // A worker that takes no job gives it back: it runs on the caller.
        let gone = Evidence::new(dir.clone(), false);
        let (jobs, waiting) = std::sync::mpsc::sync_channel::<Job>(1);
        drop(waiting);
        *gone.worker.lock().unwrap_or_else(PoisonError::into_inner) = Some(Worker {
            jobs,
            thread: std::thread::spawn(|| {}),
        });
        gone.keep(Kept {
            stem: Evidence::stem(1, "op1"),
            before: Err("not taken".into()),
            after: Err("not taken".into()),
            record: json!({}),
            clip: None,
        });
        assert_eq!(gone.busy(), 0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn no_field_of_an_evidence_line_is_free_text() {
        let mut laps = Laps::start();
        laps.lap("mask");
        let operation = operation_of("0001700000000-op-7f");
        let line = evidence_line(operation, 1, Duration::ZERO, &laps, 0, 0);
        let fields = line.as_object().expect("an object");
        for (name, value) in fields {
            match name.as_str() {
                "kind" => assert_eq!(value, "evidence"),
                "version" => assert_eq!(value, env!("CARGO_PKG_VERSION")),
                "operation" => assert_eq!(value, "op-7f"),
                _ => assert!(value.is_u64(), "{name}: {value}"),
            }
        }
    }

    #[test]
    fn the_pictures_written_are_the_same_bytes_with_and_without_the_laps() {
        let mark = Rect {
            x: 0,
            y: 0,
            width: 1,
            height: 2,
        };
        let mut shot = look(7);
        shot.mark = Some(mark);
        let timed = draw(
            &shot,
            |frame| {
                Ok(Bgra {
                    width: frame.width,
                    height: frame.height,
                    pixels: frame.pixels.clone(),
                })
            },
            &mut Laps::start(),
        )
        .expect("drawn");
        let mut pixels = shot.frame.pixels.clone();
        outline(&mut pixels, shot.area, mark);
        let (image, _) = crate::image::fit(2, 2, &pixels, MAX_SIDE);
        assert_eq!(timed, crate::image::png(&image).expect("encoded"));
    }

    fn act(folder: &Folder, n: u128) -> Value {
        let stem = Evidence::stem(n, &format!("op{n}"));
        let before = folder.save(&stem, BEFORE, b"png");
        let after = folder.save(&stem, AFTER, b"png");
        folder.record(&stem, &before, &after, json!({ "action": "mouse_click" }))
    }

    #[test]
    fn the_ring_keeps_the_newest_pictures_and_drops_the_oldest_first() {
        let dir = folder("ring");
        let evidence = Folder::new(dir.clone(), 4);
        for n in 1..=2 {
            act(&evidence, n);
        }
        assert_eq!(
            names(&dir).len(),
            6,
            "two actions: four pictures, two records"
        );
        // The fifth picture removes the first one, and only that.
        let stem = Evidence::stem(3, "op3");
        evidence.save(&stem, BEFORE, b"png").expect("saved");
        let now = names(&dir);
        assert!(
            !now.contains(&"0000000000001-op1-1-before.png".to_owned()),
            "{now:?}"
        );
        assert!(
            now.contains(&"0000000000001-op1-2-after.png".to_owned()),
            "{now:?}"
        );
        assert!(
            now.contains(&"0000000000001-op1.json".to_owned()),
            "a picture is left: {now:?}"
        );
        // The sixth removes the second, and the record of the first action goes with it.
        evidence.save(&stem, AFTER, b"png").expect("saved");
        let now = names(&dir);
        assert_eq!(
            now.iter().filter(|n| n.ends_with(".png")).count(),
            4,
            "{now:?}"
        );
        assert!(!now.iter().any(|n| n.contains("op1")), "{now:?}");
        assert!(
            now.contains(&"0000000000002-op2.json".to_owned()),
            "{now:?}"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_default_limit_is_fifty_pictures_however_many_actions_run() {
        let dir = folder("fifty");
        let evidence = Folder::new(dir.clone(), MAX_IMAGES);
        for n in 1..=40 {
            act(&evidence, n);
        }
        let now = names(&dir);
        assert_eq!(
            now.iter().filter(|n| n.ends_with(".png")).count(),
            MAX_IMAGES
        );
        assert_eq!(
            now.iter().filter(|n| n.ends_with(".json")).count(),
            MAX_IMAGES / 2
        );
        assert!(
            now[0].starts_with("0000000000016-"),
            "the oldest kept is action 16: {}",
            now[0]
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_record_names_both_pictures_and_a_missing_one_says_why() {
        let dir = folder("record");
        let evidence = Folder::new(dir.clone(), MAX_IMAGES);
        let stem = Evidence::stem(7, "op7");
        let told = evidence.record(
            &stem,
            &evidence.save(&stem, BEFORE, b"png"),
            &Err("capture the screen: no desktop".into()),
            json!({ "action": "keyboard_type_text" }),
        );
        assert!(
            told["before"]["path"]
                .as_str()
                .is_some_and(|p| p.ends_with("-op7-1-before.png"))
        );
        assert_eq!(told["after"]["error"], "capture the screen: no desktop");
        let path = told["record"]["path"].as_str().expect("the record's path");
        let kept: Value =
            serde_json::from_slice(&std::fs::read(path).expect("read")).expect("json");
        assert_eq!(kept["action"], "keyboard_type_text");
        assert_eq!(kept["after"]["error"], "capture the screen: no desktop");
        assert_eq!(kept["before"], told["before"]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    #[ignore = "reads the real screen; run explicitly on a desktop session or in the test VM"]
    fn a_real_picture_of_the_screen_is_a_png_file_in_the_folder() {
        let dir = folder("live");
        let path = live_picture(&dir, "live");
        let bytes = std::fs::read(&path).expect("read the picture");
        assert_eq!(
            &bytes[..8],
            [0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a]
        );
        assert!(bytes.len() > 1000, "{} bytes", bytes.len());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    #[ignore = "reads the real screen; run explicitly in the test VM"]
    fn a_real_picture_of_the_screen_is_read_as_text() {
        let dir = folder("live-text");
        let path = live_picture(&dir, "live-text");
        let read = crate::tools::text_of_picture(&std::fs::read(&path).expect("read the picture"));
        let _ = std::fs::remove_dir_all(&dir);
        // A desktop always shows some text (the taskbar's clock at least).
        let lines = read["lines"]
            .as_array()
            .unwrap_or_else(|| panic!("no reading: {read}"));
        let words = lines
            .iter()
            .filter(|line| {
                line["text"]
                    .as_str()
                    .is_some_and(|t| t.chars().filter(|c| c.is_alphanumeric()).count() >= 3)
            })
            .count();
        assert!(
            words >= 1,
            "no text read from the screen: {} lines",
            lines.len()
        );
        println!(
            "OCR READ {} lines, {words} with three letters or digits",
            lines.len()
        );
    }

    #[test]
    #[ignore = "desktop: opens windows; run in the Windows test VM"]
    fn debug_lists_the_controls_of_the_window_in_control() {
        let fixture = win32::grip::test_support::EditControl::new("seen in debug")
            .expect("create hidden Edit fixture");
        let told = window_debug(Some(WindowId(fixture.window_id())));
        assert_eq!(told["listed"], false, "the fixture is hidden");
        assert_eq!(told["components"]["code"], "ok", "{told}");
        let controls = told["components"]["controls"]
            .as_array()
            .expect("the controls");
        assert_eq!(controls.len(), 1, "{told}");
        assert_eq!(controls[0]["selector"], "[CLASS:Edit; INSTANCE:1]");
        assert_eq!(controls[0]["text"], "seen in debug");
    }

    #[test]
    fn a_window_that_is_gone_or_missing_is_a_known_ending_in_debug() {
        assert_eq!(window_debug(None)["code"], "no_window");
        assert_eq!(
            window_debug(Some(WindowId(0)))["components"]["code"],
            "window_gone"
        );
        assert_eq!(window_brief(Some(WindowId(0))), Value::Null);
    }

    /// BUG-172: an element row says which tab or item is selected; with no selection pattern it
    /// says nothing, and the model is told only the one that is.
    #[test]
    fn an_element_row_says_which_item_is_selected() {
        let tab = |selected| win32::uia::Element {
            depth: 2,
            kind: "tab_item",
            name: "Audit".into(),
            automation_id: String::new(),
            class: String::new(),
            position: Some([0, 0, 10, 10]),
            enabled: true,
            offscreen: false,
            password: false,
            value: None,
            state: None,
            selected,
        };
        assert_eq!(element_row(&tab(Some(true)))["selected"], true);
        assert_eq!(element_row(&tab(Some(false)))["selected"], false);
        assert!(element_row(&tab(None)).get("selected").is_none());
    }
}
