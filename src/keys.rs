//! Key combinations as agents write them — `"ctrl+s"`, `"shift+tab"`, `"enter"`, `"f5"`,
//! `"ctrl+shift+t"` — parsed into Windows virtual-key codes.
//!
//! The Windows key is refused: Win+R opens a run box, Win+X a system menu, and Motus does not
//! hand agents a way to start programs. Ctrl+Alt+Delete is handled by Windows itself and cannot
//! be injected; Ctrl+Shift+Esc (Task Manager) and Alt+F4 on the desktop are refused for the same
//! reason as the Windows key.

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
    if ["win", "windows", "super", "meta", "cmd", "lwin", "rwin"]
        .iter()
        .any(|w| parts.contains(w))
    {
        return Err(
            "the Windows key is not available: it opens the run box and system menus".into(),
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

#[cfg(test)]
mod tests {
    use super::*;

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
