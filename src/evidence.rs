//! A picture of the target monitor before and after every action Motus carries out, with a small
//! record between them. Always on: nothing in the settings turns it off.
//!
//! The files stay in `evidence/` under the Motus data directory, three per action and named so
//! that they sort by age: `<unix ms>-<operation id>-1-before.png`, `...-2-after.png` and
//! `<unix ms>-<operation id>.json`. The folder is a ring: it holds at most [`MAX_IMAGES`]
//! pictures, and each new one removes the oldest. A record whose two pictures are gone goes too.
//!
//! The record always says which action ran, how it ended and which window it acted on. In debug
//! mode (`[evidence] debug = true`, or `MOTUS_DEBUG=1`) it also keeps the intention (the action's
//! audit parameters and who asked; never typed or pasted text), the window's title and place, and
//! the window's controls as AutoItX lists them. Control texts can hold what is on screen, so the
//! debug part is for a person diagnosing a run on their own machine.

use std::path::PathBuf;

use serde_json::{Value, json};
use win32::Rect;
use win32::window::WindowId;

/// The most pictures the folder holds.
pub const MAX_IMAGES: usize = 50;

/// The longest side of a stored picture, in pixels; a larger monitor is shrunk to it.
const MAX_SIDE: u32 = 1920;

// The digit keeps the two pictures of one action in the order they were taken.
const BEFORE: &str = "1-before";
const AFTER: &str = "2-after";

pub struct Evidence {
    dir: PathBuf,
    max_images: usize,
    debug: bool,
    /// One writer at a time: the ring is counted and trimmed under it.
    ring: std::sync::Mutex<()>,
}

/// The two pictures of one action: each is the file written, or why there is none.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shots {
    pub stem: String,
    pub before: Result<PathBuf, String>,
    pub after: Result<PathBuf, String>,
}

impl Evidence {
    pub fn new(dir: PathBuf, debug: bool) -> Self {
        Self::with_limit(dir, debug, MAX_IMAGES)
    }

    fn with_limit(dir: PathBuf, debug: bool, max_images: usize) -> Self {
        Self {
            dir,
            max_images: max_images.max(2),
            debug,
            ring: std::sync::Mutex::new(()),
        }
    }

    pub fn debug(&self) -> bool {
        self.debug
    }

    /// The name the files of one action share.
    pub fn stem(at_unix_ms: u128, operation_id: &str) -> String {
        format!("{at_unix_ms:013}-{operation_id}")
    }

    /// Takes the picture before the action. Blocking: call it from a blocking thread.
    pub fn before(&self, stem: &str, area: Rect, mark: Option<Rect>) -> Result<PathBuf, String> {
        self.shoot(stem, BEFORE, area, mark)
    }

    /// Takes the picture after the action. Blocking: call it from a blocking thread.
    pub fn after(&self, stem: &str, area: Rect, mark: Option<Rect>) -> Result<PathBuf, String> {
        self.shoot(stem, AFTER, area, mark)
    }

    /// `mark`, when given, is the control an act is on, in screen coordinates: outlined in the picture.
    fn shoot(
        &self,
        stem: &str,
        phase: &str,
        area: Rect,
        mark: Option<Rect>,
    ) -> Result<PathBuf, String> {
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
        let mut frame =
            win32::capture::capture(area).map_err(|e| format!("capture the screen: {e}"))?;
        crate::mask::cover(&mut frame).map_err(|why| {
            format!("{why}: personal data could not be covered, so no evidence picture is kept")
        })?;
        if let Some(mark) = mark {
            outline(&mut frame.pixels, area, mark);
        }
        if secret() {
            return Err(refused());
        }
        let (image, _) = crate::image::fit(frame.width, frame.height, &frame.pixels, MAX_SIDE);
        let png = crate::image::png(&image).map_err(|e| format!("encode the picture: {e}"))?;
        self.save(stem, phase, &png)
    }

    /// Writes one picture and trims the ring to its limit.
    fn save(&self, stem: &str, phase: &str, png: &[u8]) -> Result<PathBuf, String> {
        let _ring = self
            .ring
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        std::fs::create_dir_all(&self.dir)
            .map_err(|e| format!("create the evidence folder: {e}"))?;
        let path = self.dir.join(format!("{stem}-{phase}.png"));
        std::fs::write(&path, png).map_err(|e| format!("write the picture: {e}"))?;
        self.trim();
        Ok(path)
    }

    /// Writes the record that sits between the two pictures and returns what the report of the
    /// action carries: the folder's three files, or why one is missing.
    pub fn record(&self, shots: &Shots, mut record: Value) -> Value {
        let side = |shot: &Result<PathBuf, String>| match shot {
            Ok(path) => json!({ "path": path.to_string_lossy() }),
            Err(why) => json!({ "error": why }),
        };
        let (before, after) = (side(&shots.before), side(&shots.after));
        if let Some(map) = record.as_object_mut() {
            map.insert("before".into(), before.clone());
            map.insert("after".into(), after.clone());
        }
        let path = self.dir.join(format!("{}.json", shots.stem));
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

    /// Removes the oldest pictures until at most `max_images` are left, then the records whose
    /// pictures are all gone. A file that cannot be removed is left and tried again next time.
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
                pictures.push(name);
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
            if !pictures.iter().any(|p| picture_stem(p) == Some(stem)) {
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

    fn act(evidence: &Evidence, n: u128) -> Value {
        let stem = Evidence::stem(n, &format!("op{n}"));
        let shots = Shots {
            before: evidence.save(&stem, BEFORE, b"png"),
            after: evidence.save(&stem, AFTER, b"png"),
            stem,
        };
        evidence.record(&shots, json!({ "action": "mouse_click" }))
    }

    #[test]
    fn the_ring_keeps_the_newest_pictures_and_drops_the_oldest_first() {
        let dir = folder("ring");
        let evidence = Evidence::with_limit(dir.clone(), false, 4);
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
        let evidence = Evidence::new(dir.clone(), false);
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
        let evidence = Evidence::new(dir.clone(), false);
        let stem = Evidence::stem(7, "op7");
        let shots = Shots {
            before: evidence.save(&stem, BEFORE, b"png"),
            after: Err("capture the screen: no desktop".into()),
            stem,
        };
        let told = evidence.record(&shots, json!({ "action": "keyboard_type_text" }));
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
        let evidence = Evidence::new(dir.clone(), true);
        let path = evidence
            .before(&Evidence::stem(1, "live"), win32::virtual_screen(), None)
            .expect("a picture of the screen");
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
        let evidence = Evidence::new(dir.clone(), true);
        let path = evidence
            .before(
                &Evidence::stem(1, "live-text"),
                win32::virtual_screen(),
                None,
            )
            .expect("a picture of the screen");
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
