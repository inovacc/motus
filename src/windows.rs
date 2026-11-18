//! Going to an application by name: which open window a name ("Argand", "notepad") means.
//!
//! Pure, no Win32: the caller lists the windows and gives their titles and process names. The
//! name is matched in tiers and the first tier with any match decides; more than one window in
//! the deciding tier is never resolved by guessing.

#![cfg_attr(
    not(feature = "server"),
    allow(dead_code, reason = "used by the MCP server only")
)]

/// What the resolver reads of one window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Named<'a> {
    pub title: &'a str,
    /// The executable's file name (`argand.exe`); `None` when Windows would not say.
    pub process: Option<&'a str>,
}

/// The answer: indexes into the list the caller gave.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Found {
    One(usize),
    Many(Vec<usize>),
    None,
}

/// `argand.exe` and `Argand.EXE` both become `argand`.
fn stem(file: &str) -> String {
    let lower = file.trim().to_lowercase();
    lower
        .strip_suffix(".exe")
        .unwrap_or(&lower)
        .trim()
        .to_owned()
}

/// Resolves `name` (case-insensitive, trimmed, `.exe` optional) against `windows`. Tiers, first
/// non-empty one decides: (1) the process file stem equals the name, (2) the title equals the
/// name, (3) the title contains the name. An empty name finds nothing.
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

#[cfg(test)]
mod tests {
    use super::*;

    fn w<'a>(title: &'a str, process: &'a str) -> Named<'a> {
        Named {
            title,
            process: Some(process),
        }
    }

    fn open() -> Vec<Named<'static>> {
        vec![
            w("docket", "WindowsTerminal.exe"),
            w("Docket", "docket.exe"),
            w("Argand", "argand.exe"),
            w("argand", "WindowsTerminal.exe"),
        ]
    }

    #[test]
    fn the_process_decides_before_any_title() {
        // Two titles say "argand"; only one window is the argand.exe process.
        assert_eq!(resolve("Argand", &open()), Found::One(2));
        assert_eq!(resolve("docket", &open()), Found::One(1));
        assert_eq!(resolve("  ARGAND.exe ", &open()), Found::One(2));
    }

    #[test]
    fn a_name_nothing_carries_finds_nothing() {
        assert_eq!(resolve("terminal", &open()), Found::None);
        assert_eq!(resolve("", &open()), Found::None);
        assert_eq!(resolve("   ", &open()), Found::None);
        assert_eq!(resolve(".exe", &open()), Found::None);
        assert_eq!(resolve("argand", &[]), Found::None);
    }

    #[test]
    fn two_windows_of_one_process_are_never_guessed() {
        let two = vec![
            w("a.txt - Notepad", "notepad.exe"),
            w("b.txt - Notepad", "notepad.exe"),
            w("Argand", "argand.exe"),
        ];
        assert_eq!(resolve("notepad", &two), Found::Many(vec![0, 1]));
    }

    #[test]
    fn title_equals_beats_title_contains() {
        let list = vec![
            w("Docs for Argand", "chrome.exe"),
            w("Argand", "unknown.exe"),
        ];
        assert_eq!(resolve("argand", &list), Found::One(1));
        let contains = vec![
            w("Docs for Argand", "chrome.exe"),
            w("Argand notes", "code.exe"),
        ];
        assert_eq!(resolve("argand", &contains), Found::Many(vec![0, 1]));
        let one = vec![w("Docs for Argand", "chrome.exe"), w("Mail", "mail.exe")];
        assert_eq!(resolve("argand", &one), Found::One(0));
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
}
