//! Key combinations as agents write them — `"ctrl+s"`, `"shift+tab"`, `"enter"`, `"f5"`,
//! `"ctrl+shift+t"` — parsed into Windows virtual-key codes.
//!
//! The Windows key is refused, with one exception: exactly `win+tab`, the task view, which only
//! shows the open windows. Win+R opens a run box, Win+X a system menu, and Motus does not hand
//! agents a way to start programs, so every other Windows-key combination (`win+shift+tab`,
//! `win+d`, a bare `win`) stays refused. Ctrl+Alt+Delete is handled by Windows itself and cannot
//! be injected; Ctrl+Shift+Esc (Task Manager) is refused for the same reason as the Windows key.
//!
//! A held sequence ([`parse_sequence`]) keeps ctrl, shift or alt down across several taps (the
//! window switcher: Alt held, Tab pressed more than once). Every held-plus-tapped pair goes
//! through [`parse`], so the refusals above have one source.

/// A parsed combination: modifiers held in order, then one key tapped.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Combo {
    pub modifiers: Vec<u16>,
    pub key: u16,
    /// The canonical spelling, for reports (`"ctrl+shift+t"`).
    pub label: String,
}

pub const VK_SHIFT: u16 = 0x10;
pub const VK_CONTROL: u16 = 0x11;
pub const VK_MENU: u16 = 0x12;
/// The left Windows key; only `win+tab` may use it.
pub const VK_LWIN: u16 = 0x5B;

/// The most taps one held sequence may send.
pub const MAX_TAPS: usize = 20;

/// One tap of a held sequence.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tap {
    pub key: u16,
    /// Shift is pressed for this tap only (the sequence does not hold it).
    pub shift: bool,
}

/// Modifiers held down while several keys are tapped, then released in reverse order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sequence {
    pub hold: Vec<u16>,
    pub taps: Vec<Tap>,
    /// The canonical spelling, for reports (`"alt+[tab, tab]"`).
    pub label: String,
}

fn modifier(name: &str) -> Option<(u16, &'static str)> {
    match name {
        "ctrl" | "control" => Some((VK_CONTROL, "ctrl")),
        "shift" => Some((VK_SHIFT, "shift")),
        "alt" => Some((VK_MENU, "alt")),
        _ => None,
    }
}

fn key(name: &str) -> Option<u16> {
    let vk = match name {
        "enter" | "return" => 0x0D,
        "tab" => 0x09,
        "esc" | "escape" => 0x1B,
        "space" => 0x20,
        "backspace" => 0x08,
        "delete" | "del" => 0x2E,
        "insert" | "ins" => 0x2D,
        "home" => 0x24,
        "end" => 0x23,
        "pageup" | "pgup" => 0x21,
        "pagedown" | "pgdn" => 0x22,
        "left" => 0x25,
        "up" => 0x26,
        "right" => 0x27,
        "down" => 0x28,
        "menu" | "apps" => 0x5D,
        _ => {
            let mut chars = name.chars();
            match (chars.next(), chars.next()) {
                (Some(c), None) if c.is_ascii_alphanumeric() => c.to_ascii_uppercase() as u16,
                (Some('f'), Some(_)) => {
                    let n: u16 = name[1..].parse().ok()?;
                    if !(1..=24).contains(&n) {
                        return None;
                    }
                    0x70 + n - 1
                }
                _ => return None,
            }
        }
    };
    Some(vk)
}

/// Parses `text`; the error says what was wrong in words an agent can act on.
pub fn parse(text: &str) -> Result<Combo, String> {
    let lower = text.trim().to_ascii_lowercase();
    let parts: Vec<&str> = lower.split('+').map(str::trim).collect();
    if parts.iter().any(|p| p.is_empty()) {
        return Err(format!(
            "'{text}' has an empty part; write keys joined by '+', e.g. ctrl+s"
        ));
    }
    let Some((last, mods)) = parts.split_last() else {
        return Err("no key given".into());
    };
    if matches!(parts.as_slice(), ["win" | "windows", "tab"]) {
        return Ok(Combo {
            modifiers: vec![VK_LWIN],
            key: 0x09,
            label: "win+tab".into(),
        });
    }
    if ["win", "windows", "super", "meta", "cmd", "lwin", "rwin"]
        .iter()
        .any(|w| parts.contains(w))
    {
        return Err(
            "the Windows key is not available except win+tab: it opens the run box and system menus"
                .into(),
        );
    }
    let mut modifiers = Vec::new();
    let mut label = Vec::new();
    for m in mods {
        let Some((vk, name)) = modifier(m) else {
            return Err(format!("'{m}' is not a modifier (ctrl, shift, alt)"));
        };
        if modifiers.contains(&vk) {
            return Err(format!("'{m}' appears twice"));
        }
        modifiers.push(vk);
        label.push(name);
    }
    let Some(vk) = key(last) else {
        return Err(format!(
            "'{last}' is not a key Motus knows (letters, digits, f1-f24, enter, tab, esc, space, \
             backspace, delete, insert, home, end, pageup, pagedown, arrows, menu)"
        ));
    };
    if vk == 0x1B && modifiers.contains(&VK_CONTROL) && modifiers.contains(&VK_SHIFT) {
        return Err("ctrl+shift+esc (Task Manager) is not available".into());
    }
    if vk == 0x2E && modifiers.contains(&VK_CONTROL) && modifiers.contains(&VK_MENU) {
        return Err("ctrl+alt+delete is reserved by Windows and cannot be sent".into());
    }
    label.push(last);
    Ok(Combo {
        modifiers,
        key: vk,
        label: label.join("+"),
    })
}

/// Parses a held sequence: `hold` is one or more of ctrl, shift, alt joined by `+`; each entry of
/// `keys` is a key or `shift+<key>` (shift for that tap only). The error says what was wrong in
/// words an agent can act on.
pub fn parse_sequence(hold: &str, keys: &[String]) -> Result<Sequence, String> {
    let lower = hold.trim().to_ascii_lowercase();
    let mut held: Vec<(u16, &'static str)> = Vec::new();
    for part in lower.split('+').map(str::trim) {
        if ["win", "windows", "super", "meta", "cmd", "lwin", "rwin"].contains(&part) {
            return Err(
                "the Windows key cannot be held; hold ctrl, shift or alt (win+tab goes \
                 through keyboard_press_keys)"
                    .into(),
            );
        }
        let Some((vk, name)) = modifier(part) else {
            return Err(format!(
                "'{part}' cannot be held; hold is ctrl, shift or alt joined by '+', e.g. alt"
            ));
        };
        if held.iter().any(|(v, _)| *v == vk) {
            return Err(format!("'{part}' appears twice in hold"));
        }
        held.push((vk, name));
    }
    if keys.is_empty() || keys.len() > MAX_TAPS {
        return Err(format!(
            "keys must hold 1 to {MAX_TAPS} entries, got {}",
            keys.len()
        ));
    }
    let hold_names: Vec<&str> = held.iter().map(|(_, n)| *n).collect();
    let shift_held = held.iter().any(|(v, _)| *v == VK_SHIFT);
    let mut taps = Vec::new();
    let mut spelled = Vec::new();
    for entry in keys {
        let entry = entry.trim().to_ascii_lowercase();
        let parts: Vec<&str> = entry.split('+').map(str::trim).collect();
        let (shift, name) = match parts.as_slice() {
            [name] => (false, *name),
            ["shift", name] => (!shift_held, *name),
            _ => {
                return Err(format!(
                    "'{entry}' is not a tap; each entry is a key or shift+key (put ctrl and alt \
                     in hold)"
                ));
            }
        };
        // The same refusals as one combination: build the pair and let `parse` judge it.
        let mut pair = hold_names.clone();
        if shift {
            pair.push("shift");
        }
        pair.push(name);
        let combo = parse(&pair.join("+"))?;
        taps.push(Tap {
            key: combo.key,
            shift,
        });
        spelled.push(if shift {
            format!("shift+{name}")
        } else {
            name.to_owned()
        });
    }
    Ok(Sequence {
        hold: held.iter().map(|(v, _)| *v).collect(),
        taps,
        label: format!("{}+[{}]", hold_names.join("+"), spelled.join(", ")),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn win_tab_is_the_only_windows_key_combination() {
        for ok in ["win+tab", "Windows+Tab", " win + tab "] {
            let c = parse(ok).unwrap_or_else(|e| panic!("{ok:?}: {e}"));
            assert_eq!(c.modifiers, vec![VK_LWIN], "{ok:?}");
            assert_eq!(c.key, 0x09, "{ok:?}");
            assert_eq!(c.label, "win+tab", "{ok:?}");
        }
        for bad in [
            "win+shift+tab",
            "win+d",
            "win+tab+tab",
            "ctrl+win+tab",
            "win",
            "win+r",
        ] {
            assert!(
                parse(bad).is_err_and(|e| e.contains("Windows key")),
                "{bad:?} should be refused as a Windows key"
            );
        }
    }

    fn seq(hold: &str, keys: &[&str]) -> Result<Sequence, String> {
        let keys: Vec<String> = keys.iter().map(|k| (*k).to_owned()).collect();
        parse_sequence(hold, &keys)
    }

    #[test]
    fn held_sequences_parse() {
        let s = seq("alt", &["tab", "tab", "tab"]).expect("alt+tab x3");
        assert_eq!(s.hold, vec![VK_MENU]);
        assert_eq!(s.taps.len(), 3);
        assert!(s.taps.iter().all(|t| t.key == 0x09 && !t.shift));
        assert_eq!(s.label, "alt+[tab, tab, tab]");
        let s = seq("alt", &["tab", "shift+tab"]).expect("alt then alt+shift+tab");
        assert_eq!(
            s.taps[1],
            Tap {
                key: 0x09,
                shift: true
            }
        );
        let s = seq("ctrl", &["tab"]).expect("ctrl+tab");
        assert_eq!((s.hold, s.taps[0].key), (vec![VK_CONTROL], 0x09));
        // Shift already held: the tap adds nothing.
        let s = seq("shift", &["shift+tab"]).expect("shift held");
        assert!(!s.taps[0].shift);
        assert_eq!(
            seq("ctrl+alt", &["tab"]).map(|s| s.hold),
            Ok(vec![VK_CONTROL, VK_MENU])
        );
        assert!(seq("alt", &["tab"; MAX_TAPS]).is_ok());
    }

    #[test]
    fn held_sequences_keep_every_refusal() {
        assert!(seq("alt", &[]).is_err(), "no keys");
        assert!(seq("alt", &["tab"; MAX_TAPS + 1]).is_err(), "21 keys");
        assert!(seq("win", &["tab"]).is_err_and(|e| e.contains("Windows key")));
        assert!(seq("alt+alt", &["tab"]).is_err_and(|e| e.contains("twice")));
        assert!(seq("tab", &["tab"]).is_err(), "tab is not a modifier");
        assert!(seq("", &["tab"]).is_err(), "empty hold");
        assert!(seq("ctrl+shift", &["esc"]).is_err_and(|e| e.contains("Task Manager")));
        assert!(seq("ctrl+alt", &["delete"]).is_err_and(|e| e.contains("reserved")));
        assert!(seq("ctrl", &["shift+esc"]).is_err_and(|e| e.contains("Task Manager")));
        assert!(seq("alt", &["ctrl+tab"]).is_err());
        assert!(seq("alt", &["win+tab"]).is_err());
        assert!(seq("alt", &["tab+tab"]).is_err());
        assert!(seq("alt", &["ctrl+shift+tab"]).is_err());
    }

    #[test]
    fn common_combinations_parse() {
        let c = parse("Ctrl+S").expect("ctrl+s");
        assert_eq!(
            (c.modifiers.as_slice(), c.key, c.label.as_str()),
            (&[VK_CONTROL][..], 0x53, "ctrl+s")
        );
        let c = parse(" control + shift + t ").expect("ctrl+shift+t");
        assert_eq!(c.modifiers, vec![VK_CONTROL, VK_SHIFT]);
        assert_eq!(c.label, "ctrl+shift+t");
        assert_eq!(parse("enter").map(|c| c.key), Ok(0x0D));
        assert_eq!(
            parse("shift+tab").map(|c| (c.modifiers, c.key)),
            Ok((vec![VK_SHIFT], 0x09))
        );
        assert_eq!(parse("f5").map(|c| c.key), Ok(0x74));
        assert_eq!(parse("f12").map(|c| c.key), Ok(0x7B));
        assert_eq!(parse("alt+f4").map(|c| c.key), Ok(0x73));
        assert_eq!(parse("ctrl+1").map(|c| c.key), Ok(0x31));
        assert_eq!(parse("pagedown").map(|c| c.key), Ok(0x22));
        assert_eq!(parse("left").map(|c| c.key), Ok(0x25));
    }

    #[test]
    fn unsafe_and_malformed_combinations_are_refused() {
        for bad in [
            "win+r",
            "Win+X",
            "super+l",
            "ctrl+win+d",
            "win+shift+tab",
            "win+d",
            "win+tab+tab",
            "ctrl+win+tab",
            "win",
            "ctrl+shift+esc",
            "ctrl+alt+delete",
            "ctrl+alt+del",
            "",
            "ctrl+",
            "+s",
            "ctrl+ctrl+s",
            "hyper+s",
            "ctrl+f25",
            "ctrl+f0",
            "ctrl+ç",
            "ctrl+shift",
        ] {
            assert!(parse(bad).is_err(), "{bad:?} should be refused");
        }
        assert!(parse("win+r").is_err_and(|e| e.contains("Windows key")));
    }
}
