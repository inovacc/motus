//! What decides in the window tools, kept apart from the Windows calls so each rule is tested
//! without touching a real window: which open window a name means, whether a window really came
//! to the front or went down to the taskbar (read back, never assumed), whether an elevated
//! window is in front of the input, and what `windows_list` says about the window in front.
//!
//! The Windows calls themselves are reached through [`WindowSystem`]; [`Real`] is the one
//! implementation that touches the desktop, and no test uses it.

#![cfg_attr(
    not(feature = "server"),
    allow(dead_code, reason = "parts are used by the MCP server's tools only")
)]

use serde::Serialize;
use serde_json::{Value, json};
use win32::window::{self, Foreground, WindowId, WindowInfo};

use crate::code;
use crate::desktop::Status;

// --- which window a name means -----------------------------------------------------------------

/// What the resolver reads of one window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Named<'a> {
    pub title: &'a str,
    /// The executable's file name (`notepad.exe`); `None` when Windows would not say.
    pub process: Option<&'a str>,
}

/// The answer: indexes into the list the caller gave.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Found {
    One(usize),
    Many(Vec<usize>),
    None,
}

/// `notepad.exe` and `Notepad.EXE` both become `notepad`.
fn stem(file: &str) -> String {
    let lower = file.trim().to_lowercase();
    lower
        .strip_suffix(".exe")
        .unwrap_or(&lower)
        .trim()
        .to_owned()
}

/// Resolves `name` (case-insensitive, trimmed, `.exe` optional) against `windows`. Tiers, the
/// first non-empty one decides: (1) the process file stem equals the name, (2) the title equals
/// the name, (3) the title contains the name. More than one window in the deciding tier is
/// `Many`, never a guess. An empty name finds nothing.
pub fn resolve(name: &str, windows: &[Named<'_>]) -> Found {
    let wanted = name.trim().to_lowercase();
    let wanted_stem = stem(&wanted);
    if wanted.is_empty() || wanted_stem.is_empty() {
        return Found::None;
    }
    let tiers: [&dyn Fn(&Named<'_>) -> bool; 3] = [
        &|w| w.process.is_some_and(|p| stem(p) == wanted_stem),
        &|w| w.title.trim().to_lowercase() == wanted,
        &|w| w.title.to_lowercase().contains(&wanted),
    ];
    for matches in tiers {
        let hits: Vec<usize> = windows
            .iter()
            .enumerate()
            .filter(|(_, w)| matches(w))
            .map(|(i, _)| i)
            .collect();
        match hits.as_slice() {
            [] => {}
            [one] => return Found::One(*one),
            _ => return Found::Many(hits),
        }
    }
    Found::None
}

/// The refusal for a name that fits more than one window or none: the candidates are ids and
/// process names, never titles, and nothing is activated.
pub fn name_refusal(found: &Found, windows: &[WindowInfo]) -> Option<Value> {
    match found {
        Found::One(_) => None,
        Found::Many(hits) => {
            let candidates: Vec<Value> = hits
                .iter()
                .filter_map(|&i| windows.get(i))
                .map(|w| json!({ "window_id": w.id.0, "process": w.process }))
                .collect();
            let mut report = code::refusal(
                "windows_activate",
                code::INVALID,
                format!(
                    "the name fits {} windows; nothing was activated. Call again with the \
                     window_id of the one you mean.",
                    candidates.len()
                ),
            );
            report["match"] = json!("ambiguous");
            report["candidates"] = Value::Array(candidates);
            Some(report)
        }
        Found::None => {
            let mut report = code::refusal(
                "windows_activate",
                code::INVALID,
                "no open window fits that name; nothing was activated. windows_list shows the \
                 open windows."
                    .into(),
            );
            report["match"] = json!("none");
            Some(report)
        }
    }
}

// --- the act and its read-back -----------------------------------------------------------------

/// The Windows calls a window act makes. Tests replace it; only [`Real`] touches the desktop.
pub trait WindowSystem {
    fn exists(&self, id: i64) -> bool;
    /// Restores the window when minimized and asks Windows to put it in front.
    fn raise(&self, id: i64) -> Result<(), String>;
    /// Asks the window to minimize.
    fn minimize(&self, id: i64) -> Result<(), String>;
    /// The window that has the foreground now.
    fn foreground(&self) -> Option<i64>;
    /// Whether the window is minimized now; `None` when it no longer exists.
    fn is_minimized(&self, id: i64) -> Option<bool>;
}

/// The desktop itself.
pub struct Real;

impl WindowSystem for Real {
    fn exists(&self, id: i64) -> bool {
        window::exists(WindowId(id))
    }
    fn raise(&self, id: i64) -> Result<(), String> {
        window::raise(WindowId(id)).map_err(|e| e.to_string())
    }
    fn minimize(&self, id: i64) -> Result<(), String> {
        window::minimize(WindowId(id)).map_err(|e| e.to_string())
    }
    fn foreground(&self) -> Option<i64> {
        window::foreground().map(|f| f.id.0)
    }
    fn is_minimized(&self, id: i64) -> Option<bool> {
        window::is_minimized(WindowId(id))
    }
}

/// What a window act reports of the window, flattened into the report.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(untagged)]
pub enum WindowOutcome {
    Activated {
        window_id: i64,
        /// The window in front after the attempt, `null` when there is none.
        foreground_window_id: Option<i64>,
        foreground_is_target: bool,
    },
    Minimized {
        window_id: i64,
        minimized: bool,
    },
}

/// How a window act ended, before it becomes a report.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActOutcome {
    pub status: Status,
    pub code: &'static str,
    pub detail: Option<String>,
    pub window: Option<WindowOutcome>,
}

/// The verdict of an activation, from the read-back alone: it came to the front only when the
/// window in front now is the target. Anything else is `failed` with `foreground_refused`.
pub fn activation_verdict(target: i64, foreground: Option<i64>) -> (Status, &'static str) {
    if foreground == Some(target) {
        (Status::Completed, code::OK)
    } else {
        (Status::Failed, code::FOREGROUND_REFUSED)
    }
}

/// The verdict of a minimize, from the read-back alone.
pub fn minimize_verdict(minimized: Option<bool>) -> (Status, &'static str) {
    match minimized {
        Some(true) => (Status::Completed, code::OK),
        Some(false) | None => (Status::Failed, code::FAILED),
    }
}

fn missing(id: i64) -> ActOutcome {
    ActOutcome {
        status: Status::Refused,
        code: code::INVALID,
        detail: Some(format!(
            "window {id} does not exist; call windows_list again for current ids"
        )),
        window: None,
    }
}

/// Puts window `id` in front and reads back which window is. The read-back is its own call after
/// the attempt: what `raise` returned is not the verdict.
pub fn activate(sys: &dyn WindowSystem, id: i64) -> ActOutcome {
    if !sys.exists(id) {
        return missing(id);
    }
    let raised = sys.raise(id);
    let foreground = sys.foreground();
    let (status, code) = activation_verdict(id, foreground);
    let detail = match (status, raised) {
        (Status::Completed, _) => Some(format!("window {id} is in front")),
        (_, Err(e)) => Some(format!(
            "window {id} did not come to the front ({e}); an elevated window or a foreground \
             lock can refuse it"
        )),
        (_, Ok(())) => Some(match foreground {
            Some(front) => format!(
                "window {id} did not come to the front; window {front} is in front instead (an \
                 elevated window or a foreground lock can refuse it)"
            ),
            None => format!("window {id} did not come to the front; no window is in front"),
        }),
    };
    ActOutcome {
        status,
        code,
        detail,
        window: Some(WindowOutcome::Activated {
            window_id: id,
            foreground_window_id: foreground,
            foreground_is_target: foreground == Some(id),
        }),
    }
}

/// Minimizes window `id` and reads back whether it is minimized.
pub fn minimize(sys: &dyn WindowSystem, id: i64) -> ActOutcome {
    if !sys.exists(id) {
        return missing(id);
    }
    let asked = sys.minimize(id);
    let minimized = sys.is_minimized(id);
    let (status, code) = minimize_verdict(minimized);
    let detail = match (status, asked) {
        (Status::Completed, _) => Some(format!("window {id} is minimized")),
        (_, Err(e)) => Some(format!("window {id} did not minimize ({e})")),
        (_, Ok(())) => Some(format!("window {id} did not minimize")),
    };
    ActOutcome {
        status,
        code,
        detail,
        window: Some(WindowOutcome::Minimized {
            window_id: id,
            minimized: minimized == Some(true),
        }),
    }
}

// --- an elevated window in front ---------------------------------------------------------------

/// What is in front, as far as the input gate needs it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Front {
    /// No window has the foreground (a moment of transition).
    Nobody,
    /// A window of a process whose integrity level is `level`, `None` when it could not be read.
    Process { level: Option<u32> },
}

/// Whether input sent now would be dropped by Windows because of the window in front: its
/// process runs at a higher integrity level than `mine`. A process that cannot be inspected, or
/// an own level that cannot be read, counts as elevated (fail closed). No window in front is not
/// an elevated window.
pub fn is_elevated(front: &Front, mine: Option<u32>) -> bool {
    match front {
        Front::Nobody => false,
        Front::Process { level } => match (level, mine) {
            (Some(theirs), Some(mine)) => *theirs > mine,
            _ => true,
        },
    }
}

/// What the gate says about an action.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Gate {
    Open,
    /// Refused with `elevated_window`.
    Elevated,
}

/// The gate before an action: only an action that sends input is held back, and only by an
/// elevated foreground. Window acts, captures, lists and waits never are.
pub fn input_gate(sends_input: bool, front: &Front, mine: Option<u32>) -> Gate {
    if sends_input && is_elevated(front, mine) {
        Gate::Elevated
    } else {
        Gate::Open
    }
}

/// The detail of the refusal.
pub const ELEVATED_DETAIL: &str = "an elevated window is in front; Windows drops input to it; \
    bring another window to front with windows_activate";

/// Reads what is in front now.
pub fn front_now() -> Front {
    match window::foreground() {
        None => Front::Nobody,
        Some(f) => Front::Process {
            level: if f.pid == 0 {
                None
            } else {
                win32::session::integrity_of_pid(f.pid).ok()
            },
        },
    }
}

/// This process's integrity level.
pub fn own_level() -> Option<u32> {
    win32::session::own_integrity().ok()
}

/// Whether an elevated window is in front now (the `foreground_elevated` of `status`).
pub fn foreground_elevated_now() -> bool {
    is_elevated(&front_now(), own_level())
}

// --- windows_list ------------------------------------------------------------------------------

/// The report of `windows_list`: the windows whose title contains `needle`, and always which
/// window is in front (`foreground_window_id`, its process, and whether its row is among
/// `windows`), whatever the filter says. A window outside the filter is named by id and process
/// only, never by title.
pub fn list_report(
    windows: &[WindowInfo],
    needle: Option<&str>,
    front: Option<&Foreground>,
) -> Value {
    let needle = needle.map(str::to_lowercase);
    let shown: Vec<&WindowInfo> = windows
        .iter()
        .filter(|w| {
            needle
                .as_ref()
                .is_none_or(|n| w.title.to_lowercase().contains(n))
        })
        .collect();
    let rows: Vec<Value> = shown
        .iter()
        .map(|w| {
            json!({
                "id": w.id.0,
                "title": w.title,
                "class": w.class,
                "process": w.process,
                "pid": w.pid,
                "bounds": { "x": w.bounds.x, "y": w.bounds.y, "width": w.bounds.width, "height": w.bounds.height },
                "minimized": w.minimized,
                "foreground": w.foreground,
            })
        })
        .collect();
    // The window in front: what Windows says now, else the row that was marked when listed.
    let front_id = front
        .map(|f| f.id.0)
        .or_else(|| windows.iter().find(|w| w.foreground).map(|w| w.id.0));
    let front_process = front.and_then(|f| f.process.clone()).or_else(|| {
        windows
            .iter()
            .find(|w| Some(w.id.0) == front_id)
            .and_then(|w| w.process.clone())
    });
    json!({
        "windows": rows,
        "foreground_window_id": front_id,
        "foreground_process": front_process,
        "foreground_matched_filter": front_id.is_some_and(|id| shown.iter().any(|w| w.id.0 == id)),
    })
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use super::*;

    fn w<'a>(title: &'a str, process: &'a str) -> Named<'a> {
        Named {
            title,
            process: Some(process),
        }
    }

    fn open() -> Vec<Named<'static>> {
        vec![
            w("ledger", "WindowsTerminal.exe"),
            w("Ledger", "ledger.exe"),
            w("Atlas", "atlas.exe"),
            w("atlas", "WindowsTerminal.exe"),
        ]
    }

    // --- names ---

    #[test]
    fn the_process_decides_before_any_title() {
        // Two titles say "atlas"; only one window is the atlas.exe process.
        assert_eq!(resolve("Atlas", &open()), Found::One(2));
        assert_eq!(resolve("ledger", &open()), Found::One(1));
        assert_eq!(resolve("  ATLAS.exe ", &open()), Found::One(2));
    }

    #[test]
    fn a_name_nothing_carries_finds_nothing() {
        assert_eq!(resolve("terminal", &open()), Found::None);
        assert_eq!(resolve("", &open()), Found::None);
        assert_eq!(resolve("   ", &open()), Found::None);
        assert_eq!(resolve(".exe", &open()), Found::None);
        assert_eq!(resolve("atlas", &[]), Found::None);
    }

    #[test]
    fn two_windows_of_one_process_are_never_guessed() {
        let two = vec![
            w("a.txt - Notepad", "notepad.exe"),
            w("b.txt - Notepad", "notepad.exe"),
            w("Atlas", "atlas.exe"),
        ];
        assert_eq!(resolve("notepad", &two), Found::Many(vec![0, 1]));
    }

    #[test]
    fn title_equals_beats_title_contains() {
        let list = vec![w("Docs for Atlas", "chrome.exe"), w("Atlas", "unknown.exe")];
        assert_eq!(resolve("atlas", &list), Found::One(1));
        let contains = vec![
            w("Docs for Atlas", "chrome.exe"),
            w("Atlas notes", "code.exe"),
        ];
        assert_eq!(resolve("atlas", &contains), Found::Many(vec![0, 1]));
        let one = vec![w("Docs for Atlas", "chrome.exe"), w("Mail", "mail.exe")];
        assert_eq!(resolve("atlas", &one), Found::One(0));
    }

    #[test]
    fn a_window_without_a_known_process_is_matched_by_title() {
        let list = vec![Named {
            title: "Elevated Tool",
            process: None,
        }];
        assert_eq!(resolve("elevated tool", &list), Found::One(0));
        assert_eq!(resolve("elevated", &list), Found::One(0));
    }

    fn info(id: i64, title: &str, process: &str, foreground: bool) -> WindowInfo {
        WindowInfo {
            id: WindowId(id),
            title: title.into(),
            class: "Cls".into(),
            pid: 10,
            process: Some(process.into()),
            bounds: win32::Rect {
                x: 0,
                y: 0,
                width: 10,
                height: 10,
            },
            minimized: false,
            foreground,
        }
    }

    #[test]
    fn the_refusal_for_a_name_lists_ids_and_processes_and_never_titles() {
        let windows = vec![
            info(1, "SECRET-TITLE-A", "notepad.exe", false),
            info(2, "SECRET-TITLE-B", "notepad.exe", false),
        ];
        let many = name_refusal(&Found::Many(vec![0, 1]), &windows).expect("refused");
        assert_eq!(many["status"], "refused");
        assert_eq!(many["code"], "invalid");
        assert_eq!(many["match"], "ambiguous");
        assert_eq!(
            many["candidates"],
            json!([
                { "window_id": 1, "process": "notepad.exe" },
                { "window_id": 2, "process": "notepad.exe" },
            ])
        );
        assert!(!many.to_string().contains("SECRET-TITLE"));
        let none = name_refusal(&Found::None, &windows).expect("refused");
        assert_eq!(none["match"], "none");
        assert_eq!(none["code"], "invalid");
        assert!(none.get("candidates").is_none());
        assert!(name_refusal(&Found::One(0), &windows).is_none());
    }

    // --- the read-back ---

    /// A window system with made-up answers that records what it was asked.
    struct Fake {
        present: bool,
        /// Where the foreground is after `raise`.
        front_after: Option<i64>,
        /// Whether the window is minimized after `minimize`.
        minimized_after: Option<bool>,
        raise_error: Option<&'static str>,
        calls: RefCell<Vec<&'static str>>,
    }

    impl Fake {
        fn new() -> Self {
            Self {
                present: true,
                front_after: None,
                minimized_after: Some(true),
                raise_error: None,
                calls: RefCell::new(Vec::new()),
            }
        }
    }

    impl WindowSystem for Fake {
        fn exists(&self, _: i64) -> bool {
            self.calls.borrow_mut().push("exists");
            self.present
        }
        fn raise(&self, _: i64) -> Result<(), String> {
            self.calls.borrow_mut().push("raise");
            self.raise_error.map_or(Ok(()), |e| Err(e.to_owned()))
        }
        fn minimize(&self, _: i64) -> Result<(), String> {
            self.calls.borrow_mut().push("minimize");
            Ok(())
        }
        fn foreground(&self) -> Option<i64> {
            self.calls.borrow_mut().push("foreground");
            self.front_after
        }
        fn is_minimized(&self, _: i64) -> Option<bool> {
            self.calls.borrow_mut().push("is_minimized");
            self.minimized_after
        }
    }

    #[test]
    fn an_activation_is_done_only_when_the_window_in_front_is_the_target() {
        assert_eq!(activation_verdict(7, Some(7)), (Status::Completed, "ok"));
        assert_eq!(
            activation_verdict(7, Some(8)),
            (Status::Failed, "foreground_refused")
        );
        assert_eq!(
            activation_verdict(7, None),
            (Status::Failed, "foreground_refused")
        );
    }

    #[test]
    fn an_activation_that_left_an_elevated_window_in_front_is_failed_with_the_read_back() {
        let sys = Fake {
            front_after: Some(99),
            ..Fake::new()
        };
        let out = activate(&sys, 7);
        assert_eq!(out.status, Status::Failed);
        assert_eq!(out.code, "foreground_refused");
        assert_eq!(
            out.window,
            Some(WindowOutcome::Activated {
                window_id: 7,
                foreground_window_id: Some(99),
                foreground_is_target: false,
            })
        );
        // The verdict came after a read of the foreground, not from what raise returned.
        assert_eq!(
            sys.calls.borrow().as_slice(),
            ["exists", "raise", "foreground"]
        );
    }

    #[test]
    fn a_raise_that_reports_an_error_but_left_the_target_in_front_is_done() {
        let sys = Fake {
            front_after: Some(7),
            raise_error: Some("odd"),
            ..Fake::new()
        };
        let out = activate(&sys, 7);
        assert_eq!((out.status, out.code), (Status::Completed, "ok"));
    }

    #[test]
    fn an_activation_that_came_to_the_front_says_so_in_the_report_fields() {
        let sys = Fake {
            front_after: Some(7),
            ..Fake::new()
        };
        let out = activate(&sys, 7);
        let report = serde_json::to_value(&out.window).expect("json");
        assert_eq!(
            report,
            json!({ "window_id": 7, "foreground_window_id": 7, "foreground_is_target": true })
        );
    }

    #[test]
    fn a_window_that_does_not_exist_is_refused_and_nothing_is_asked_of_it() {
        let sys = Fake {
            present: false,
            ..Fake::new()
        };
        for out in [activate(&sys, 7), minimize(&sys, 7)] {
            assert_eq!((out.status, out.code), (Status::Refused, "invalid"));
        }
        assert!(sys.calls.borrow().iter().all(|c| *c == "exists"));
    }

    #[test]
    fn a_minimize_is_done_only_when_the_window_reads_back_minimized() {
        assert_eq!(minimize_verdict(Some(true)), (Status::Completed, "ok"));
        assert_eq!(minimize_verdict(Some(false)), (Status::Failed, "failed"));
        assert_eq!(minimize_verdict(None), (Status::Failed, "failed"));
        let sys = Fake {
            minimized_after: Some(false),
            ..Fake::new()
        };
        let out = minimize(&sys, 3);
        assert_eq!((out.status, out.code), (Status::Failed, "failed"));
        assert_eq!(
            out.window,
            Some(WindowOutcome::Minimized {
                window_id: 3,
                minimized: false
            })
        );
        assert_eq!(
            sys.calls.borrow().as_slice(),
            ["exists", "minimize", "is_minimized"]
        );
    }

    // --- the elevated foreground ---

    const MEDIUM: u32 = 0x2000;
    const HIGH: u32 = 0x3000;
    const LOW: u32 = 0x1000;

    #[test]
    fn a_higher_integrity_foreground_is_elevated_and_an_equal_or_lower_one_is_not() {
        let at = |level| Front::Process { level };
        assert!(is_elevated(&at(Some(HIGH)), Some(MEDIUM)));
        assert!(!is_elevated(&at(Some(MEDIUM)), Some(MEDIUM)));
        assert!(!is_elevated(&at(Some(LOW)), Some(MEDIUM)));
        assert!(is_elevated(&at(Some(MEDIUM)), Some(LOW)));
    }

    #[test]
    fn a_foreground_that_cannot_be_inspected_counts_as_elevated() {
        assert!(is_elevated(&Front::Process { level: None }, Some(MEDIUM)));
        assert!(is_elevated(
            &Front::Process {
                level: Some(MEDIUM)
            },
            None
        ));
        assert!(!is_elevated(&Front::Nobody, Some(MEDIUM)));
    }

    #[test]
    fn only_an_action_that_sends_input_is_held_back_by_an_elevated_foreground() {
        let elevated = Front::Process { level: Some(HIGH) };
        let ordinary = Front::Process {
            level: Some(MEDIUM),
        };
        assert_eq!(input_gate(true, &elevated, Some(MEDIUM)), Gate::Elevated);
        assert_eq!(input_gate(false, &elevated, Some(MEDIUM)), Gate::Open);
        assert_eq!(input_gate(true, &ordinary, Some(MEDIUM)), Gate::Open);
        assert_eq!(
            input_gate(true, &Front::Process { level: None }, Some(MEDIUM)),
            Gate::Elevated
        );
        assert!(ELEVATED_DETAIL.contains("windows_activate"));
    }

    // --- windows_list ---

    #[test]
    fn the_window_in_front_is_named_whatever_the_filter_says_and_without_its_title() {
        let windows = vec![
            info(1, "Report draft", "word.exe", false),
            info(2, "SECRET-FRONT-TITLE", "tool.exe", true),
        ];
        let front = Foreground {
            id: WindowId(2),
            pid: 10,
            process: Some("tool.exe".into()),
        };
        let filtered = list_report(&windows, Some("report"), Some(&front));
        assert_eq!(filtered["windows"].as_array().map(Vec::len), Some(1));
        assert_eq!(filtered["foreground_window_id"], 2);
        assert_eq!(filtered["foreground_process"], "tool.exe");
        assert_eq!(filtered["foreground_matched_filter"], false);
        assert!(!filtered.to_string().contains("SECRET-FRONT-TITLE"));
        let matching = list_report(&windows, Some("secret"), Some(&front));
        assert_eq!(matching["foreground_matched_filter"], true);
        let unfiltered = list_report(&windows, None, Some(&front));
        assert_eq!(unfiltered["foreground_matched_filter"], true);
    }

    #[test]
    fn a_foreground_that_is_not_listed_is_still_named_and_none_in_front_is_null() {
        let windows = vec![info(1, "Report draft", "word.exe", false)];
        let front = Foreground {
            id: WindowId(50),
            pid: 10,
            process: None,
        };
        let r = list_report(&windows, None, Some(&front));
        assert_eq!(r["foreground_window_id"], 50);
        assert_eq!(r["foreground_process"], Value::Null);
        assert_eq!(r["foreground_matched_filter"], false);
        let none = list_report(&windows, None, None);
        assert_eq!(none["foreground_window_id"], Value::Null);
        assert_eq!(none["foreground_matched_filter"], false);
        // Without a live read, the row marked in front is the one named.
        let marked = vec![info(4, "T", "p.exe", true)];
        let from_rows = list_report(&marked, None, None);
        assert_eq!(from_rows["foreground_window_id"], 4);
        assert_eq!(from_rows["foreground_process"], "p.exe");
    }
}
