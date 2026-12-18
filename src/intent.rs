//! M-82: before an act, one line on the keys band says what Motus is about to do, for the person
//! in front of the screen. The band shows the act alone, in English, with
//! no name before it: it is plainly Motus (operator, 2026-12-17): `open PowerShell`, `scroll down`.
//!
//! The line follows the band's own rule: no typed text, no window title, no screen content.
//! It holds a tool's kind, a count, or the name of a program Motus opens, cleaned and short.
//! A reading (a capture, a list, an inspection) changes nothing and gives no line. The keys
//! a tool presses are already shown by the band, so a key press gives no line either; a click
//! is seen where it lands and gives no line (operator, 2026-12-17).

use serde_json::Value;

/// The longest program name the band shows; a longer one is cut.
const NAME_MAX: usize = 32;

/// The line for `tool` called with `arguments`, or `None` when the tool only reads, or when
/// the person already sees what it does (a key press, a click).
/// The band's line for a scroll: its direction, from `direction` or from the sign of `dy`, then
/// `dx` (positive up and right, as `mouse_scroll` takes them); plain "scroll" when neither says.
fn scroll_line(arguments: &Value) -> String {
    let named = arguments["direction"]
        .as_str()
        .filter(|d| ["up", "down", "left", "right"].contains(d));
    let signed = || {
        let dy = arguments["dy"].as_i64().unwrap_or(0);
        let dx = arguments["dx"].as_i64().unwrap_or(0);
        match (dy.signum(), dx.signum()) {
            (1, _) => Some("up"),
            (-1, _) => Some("down"),
            (_, 1) => Some("right"),
            (_, -1) => Some("left"),
            _ => None,
        }
    };
    named
        .or_else(signed)
        .map_or_else(|| "scroll".to_owned(), |way| format!("scroll {way}"))
}

pub(crate) fn line(tool: &str, arguments: &Value) -> Option<String> {
    Some(match tool {
        "program_start" => format!("open {}", program(arguments["name"].as_str())),
        "command_run" => format!("run {}", program(arguments["program"].as_str())),
        "keyboard_type_text" => {
            let count = arguments["text"]
                .as_str()
                .map_or(0, |text| text.chars().count());
            if count == 1 {
                "type 1 character".to_owned()
            } else {
                format!("type {count} characters")
            }
        }
        "keyboard_type_file" => "type the contents of a file".to_owned(),
        "mouse_drag" => "drag".to_owned(),
        "mouse_move" => "move the pointer".to_owned(),
        "mouse_scroll" => scroll_line(arguments),
        "windows_activate" => "bring a window to the front".to_owned(),
        "windows_close" => "close a window".to_owned(),
        "windows_move" => "move a window".to_owned(),
        "windows_set_state" => "resize a window".to_owned(),
        "windows_minimize" => "minimize a window".to_owned(),
        "windows_set_topmost" => "keep a window on top".to_owned(),
        "windows_control_act" => "use a control of a window".to_owned(),
        "clipboard_copy" => "copy to the clipboard".to_owned(),
        "clipboard_paste" => "paste".to_owned(),
        "files_apply" => "change files".to_owned(),
        "files_rollback" => "undo changes to files".to_owned(),
        _ => return None,
    })
}

/// Whether the act opens a window that may cover the band: the line is given a moment on
/// screen before it runs.
pub(crate) fn opens_a_window(tool: &str) -> bool {
    matches!(tool, "program_start" | "command_run")
}

/// How the person knows the program: a known name in plain words, otherwise the file name
/// without its folder or extension, cleaned and short.
fn program(name: Option<&str>) -> String {
    let Some(name) = name else {
        return "a program".to_owned();
    };
    let file = name
        .trim()
        .rsplit(['\\', '/'])
        .next()
        .unwrap_or(name)
        .trim();
    // The extension of a program, in any case, is not part of the name the person knows.
    let stem = match file.rsplit_once('.') {
        Some((stem, ext))
            if ["exe", "cmd", "bat", "com"]
                .iter()
                .any(|known| ext.eq_ignore_ascii_case(known)) =>
        {
            stem
        }
        _ => file,
    };
    match stem.to_ascii_lowercase().as_str() {
        "powershell" | "pwsh" => "PowerShell".to_owned(),
        "cmd" => "Command Prompt".to_owned(),
        "terminal" | "wt" | "windowsterminal" => "the terminal".to_owned(),
        "notepad" => "Notepad".to_owned(),
        "explorer" => "File Explorer".to_owned(),
        "chrome" => "Chrome".to_owned(),
        "msedge" | "edge" => "Edge".to_owned(),
        "firefox" => "Firefox".to_owned(),
        "brave" => "Brave".to_owned(),
        _ => {
            let clean: String = stem
                .chars()
                .filter(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | '.' | ' '))
                .take(NAME_MAX)
                .collect();
            let clean = clean.trim();
            if clean.is_empty() {
                "a program".to_owned()
            } else {
                clean.to_owned()
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_program_or_a_terminal_is_announced_by_the_name_the_person_knows() {
        for (name, said) in [
            ("powershell", "open PowerShell"),
            (r"C:\Program Files\PowerShell\7\pwsh.exe", "open PowerShell"),
            ("terminal", "open the terminal"),
            ("cmd.exe", "open Command Prompt"),
            ("notepad", "open Notepad"),
            ("myapp.exe", "open myapp"),
            ("powershell.exe ", "open PowerShell"),
            ("PowerShell.Exe", "open PowerShell"),
            ("tool.bar.EXE", "open tool.bar"),
            ("run.cmd", "open run"),
            ("notes.txt", "open notes.txt"),
        ] {
            assert_eq!(
                line("program_start", &json!({ "name": name })).as_deref(),
                Some(said),
                "{name}"
            );
        }
        assert_eq!(
            line(
                "command_run",
                &json!({ "program": "pwsh", "args": ["-c", "secret"] })
            )
            .as_deref(),
            Some("run PowerShell")
        );
        assert_eq!(
            line("program_start", &json!({})).as_deref(),
            Some("open a program")
        );
    }

    #[test]
    fn typed_text_is_never_shown_only_counted() {
        let text = "my password is this";
        let said = line("keyboard_type_text", &json!({ "text": text })).unwrap();
        assert_eq!(said, "type 19 characters");
        assert!(!said.contains("password"));
        assert_eq!(
            line("keyboard_type_text", &json!({ "text": "x" })).as_deref(),
            Some("type 1 character")
        );
        assert_eq!(
            line("keyboard_type_text", &json!({ "text": "" })).as_deref(),
            Some("type 0 characters")
        );
    }

    #[test]
    fn a_program_name_made_of_anything_is_cleaned_and_cut() {
        let said = line(
            "program_start",
            &json!({ "name": format!("a\nb\u{1b}[31m{}", "z".repeat(100)) }),
        )
        .unwrap();
        let name = said.strip_prefix("open ").unwrap();
        assert_eq!(name.chars().count(), NAME_MAX);
        assert!(name.chars().all(|c| !c.is_control()), "{name:?}");
        assert_eq!(
            line("program_start", &json!({ "name": "\n\t" })).as_deref(),
            Some("open a program")
        );
    }

    #[test]
    fn readings_key_presses_and_clicks_give_no_line() {
        for tool in [
            "status",
            "screen_capture",
            "windows_list",
            "windows_inspect",
            "clipboard_read",
            "wait",
            "keyboard_press_keys",
            "keyboard_hold_keys",
            "motus_execute",
            "mouse_click",
            "mouse_double_click",
            "an_unknown_tool",
        ] {
            assert_eq!(line(tool, &json!({})), None, "{tool}");
        }
    }

    /// Operator, 2026-12-17: no line names Motus (it is plainly Motus), and every line is English.
    #[test]
    fn every_other_act_of_the_policy_has_a_line_in_english_without_motus() {
        // A tool that changes the desktop and is not in `line` would act unannounced.
        for tool in [
            "mouse_drag",
            "mouse_move",
            "mouse_scroll",
            "windows_activate",
            "windows_close",
            "windows_move",
            "windows_set_state",
            "windows_minimize",
            "windows_set_topmost",
            "windows_control_act",
            "clipboard_copy",
            "clipboard_paste",
            "files_apply",
            "files_rollback",
            "keyboard_type_file",
            "keyboard_type_text",
            "program_start",
            "command_run",
        ] {
            let said = line(tool, &json!({})).unwrap_or_else(|| panic!("{tool}"));
            assert!(!said.contains("Motus"), "{tool}: {said}");
            assert!(said.is_ascii(), "{tool}: {said}");
        }
        assert_eq!(line("mouse_scroll", &json!({})).as_deref(), Some("scroll"));
        for (arguments, said) in [
            (json!({ "direction": "up", "amount": 3 }), "scroll up"),
            (json!({ "direction": "down" }), "scroll down"),
            (json!({ "direction": "left" }), "scroll left"),
            (json!({ "direction": "right" }), "scroll right"),
            (json!({ "dy": 2 }), "scroll up"),
            (json!({ "dy": -1 }), "scroll down"),
            (json!({ "dy": 0, "dx": 4 }), "scroll right"),
            (json!({ "dx": -4 }), "scroll left"),
            (json!({ "dy": 0 }), "scroll"),
            (json!({ "direction": "sideways" }), "scroll"),
        ] {
            assert_eq!(
                line("mouse_scroll", &arguments).as_deref(),
                Some(said),
                "{arguments}"
            );
        }
        assert!(opens_a_window("program_start") && opens_a_window("command_run"));
        assert!(!opens_a_window("mouse_click"));
    }
}
