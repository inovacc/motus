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

/// Why a sequence waits between two events.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pause {
    /// After a held modifier went down.
    AfterHold,
    /// Between two taps: the switcher needs time to follow.
    BetweenTaps,
    /// After shift went down for one tap.
    AfterShift,
    /// How long a key stays down.
    KeyDown,
}

/// One step of a held sequence.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ev {
    Down(u16),
    Up(u16),
    Pause(Pause),
    /// A tap is complete (its key, and shift when it had it, are up again).
    TapDone,
}

/// The events of a held sequence, up to and including the last tap. The held modifiers are not
/// released here: whatever is still down is released by the caller from [`Held`], in reverse
/// order, so a stop or an error part way and a normal end take the same path.
pub fn hold_events(seq: &Sequence) -> Vec<Ev> {
    let mut events = Vec::new();
    for &m in &seq.hold {
        events.push(Ev::Down(m));
        events.push(Ev::Pause(Pause::AfterHold));
    }
    for (i, tap) in seq.taps.iter().enumerate() {
        if i > 0 {
            events.push(Ev::Pause(Pause::BetweenTaps));
        }
        if tap.shift {
            events.push(Ev::Down(VK_SHIFT));
            events.push(Ev::Pause(Pause::AfterShift));
        }
        events.push(Ev::Down(tap.key));
        events.push(Ev::Pause(Pause::KeyDown));
        events.push(Ev::Up(tap.key));
        if tap.shift {
            events.push(Ev::Up(VK_SHIFT));
        }
        events.push(Ev::TapDone);
    }
    events
}

/// The keys this run has pressed and not yet released, in the order they went down.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Held(Vec<u16>);

impl Held {
    /// A key went down.
    pub fn pressed(&mut self, vk: u16) {
        self.0.push(vk);
    }

    /// A key came up. Only the last one pressed with that code is removed.
    pub fn released(&mut self, vk: u16) {
        if let Some(at) = self.0.iter().rposition(|&k| k == vk) {
            self.0.remove(at);
        }
    }

    /// Whether anything is still down.
    pub fn any(&self) -> bool {
        !self.0.is_empty()
    }

    /// What to let go of, last pressed first.
    pub fn release_order(&self) -> Vec<u16> {
        self.0.iter().rev().copied().collect()
    }
}

/// What [`drive`] did: what is still down, how many taps completed, and why it stopped early.
#[derive(Debug, PartialEq, Eq)]
pub struct Driven<E> {
    pub held: Held,
    pub taps: usize,
    pub stopped: Option<E>,
}

/// Runs `events` through `step`, which sends a key or waits. A key is recorded as down only
/// after `step` returned `Ok` for its `Down`, and as up only after `Ok` for its `Up`, so what
/// [`Held`] lists is what Windows was told is down. Stops at the first `Err`.
pub fn drive<E>(events: &[Ev], mut step: impl FnMut(&Ev) -> Result<(), E>) -> Driven<E> {
    let mut held = Held::default();
    let mut taps = 0;
    for ev in events {
        match step(ev) {
            Ok(()) => match *ev {
                Ev::Down(vk) => held.pressed(vk),
                Ev::Up(vk) => held.released(vk),
                Ev::TapDone => taps += 1,
                Ev::Pause(_) => {}
            },
            Err(e) => {
                return Driven {
                    held,
                    taps,
                    stopped: Some(e),
                };
            }
        }
    }
    Driven {
        held,
        taps,
        stopped: None,
    }
}

/// Every spelling of the Windows key.
const WINDOWS_KEY: [&str; 7] = ["win", "windows", "super", "meta", "cmd", "lwin", "rwin"];

fn modifier(name: &str) -> Option<(u16, &'static str)> {
    match name {
        "ctrl" | "control" => Some((VK_CONTROL, "ctrl")),
        "shift" => Some((VK_SHIFT, "shift")),
        "alt" => Some((VK_MENU, "alt")),
        _ => None,
    }
}

/// The name Motus knows a key by, for the other ways to write it (BUG-308).
pub(crate) fn known_as(name: &str) -> &str {
    match name {
        "page_up" | "page-up" | "page up" => "pageup",
        "page_down" | "page-down" | "page down" => "pagedown",
        "arrow_up" | "arrowup" | "arrow up" | "up_arrow" | "up arrow" => "up",
        "arrow_down" | "arrowdown" | "arrow down" | "down_arrow" | "down arrow" => "down",
        "arrow_left" | "arrowleft" | "arrow left" | "left_arrow" | "left arrow" => "left",
        "arrow_right" | "arrowright" | "arrow right" | "right_arrow" | "right arrow" => "right",
        other => other,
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

/// Parses `text`; the error says what was wrong in words an agent can act on. A punctuation key
/// (`ctrl+]`) is the key that types it on the foreground window's keyboard layout (BUG-134).
pub fn parse(text: &str) -> Result<Combo, String> {
    parse_with(text, &win32::input::unshifted_vk_for_char)
}

/// A single ASCII punctuation character other than `+`, which joins keys.
fn punctuation(name: &str) -> Option<char> {
    let mut chars = name.chars();
    match (chars.next(), chars.next()) {
        (Some(c), None) if c.is_ascii_punctuation() && c != '+' => Some(c),
        _ => None,
    }
}

/// [`parse`] with the keyboard layout given: `layout` answers the virtual key that types a
/// character with no shift, ctrl or alt, if any.
fn parse_with(text: &str, layout: &dyn Fn(char) -> Option<u16>) -> Result<Combo, String> {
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
    let last = known_as(last);
    if matches!(parts.as_slice(), ["win" | "windows", "tab"]) {
        return Ok(Combo {
            modifiers: vec![VK_LWIN],
            key: 0x09,
            label: "win+tab".into(),
        });
    }
    if WINDOWS_KEY.iter().any(|w| parts.contains(w)) {
        return Err(
            "the Windows key is not available except win+tab: it opens the run box and system \
             menus"
                .into(),
        );
    }
    // A modifier pressed alone is a key, as a person presses it (BUG-349).
    if mods.is_empty()
        && let Some((vk, name)) = modifier(last)
    {
        return Ok(Combo {
            modifiers: Vec::new(),
            key: vk,
            label: name.into(),
        });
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
    let vk = match (key(last), punctuation(last)) {
        (Some(vk), _) => vk,
        (None, Some(c)) => layout(c).ok_or_else(|| {
            format!(
                "'{c}' needs shift or AltGr on this keyboard layout, or the layout has no key \
                 for it; name the keys that type it (e.g. shift+ and the key), or type it with \
                 keyboard_type_text"
            )
        })?,
        (None, None) => {
            return Err(format!(
                "'{last}' is not a key Motus knows (letters, digits, f1-f24, enter, tab, esc, \
                 space, backspace, delete, insert, home, end, pageup, pagedown, arrows, menu, \
                 ctrl, shift or alt alone, or one punctuation character this keyboard layout types without shift)"
            ));
        }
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
#[cfg_attr(
    not(feature = "server"),
    allow(dead_code, reason = "used by the MCP tools of the server")
)]
pub fn parse_sequence(hold: &str, keys: &[String]) -> Result<Sequence, String> {
    let lower = hold.trim().to_ascii_lowercase();
    let mut held: Vec<(u16, &'static str)> = Vec::new();
    for part in lower.split('+').map(str::trim) {
        if WINDOWS_KEY.contains(&part) {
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

    /// BUG-134: a punctuation key is the key the layout types it with, and only without shift.
    #[test]
    fn a_punctuation_key_is_the_key_of_the_layout() {
        // A layout where ']' is its own key (as on US English) and '}' needs shift.
        let layout = |c: char| (c == ']').then_some(0xDD);
        let c = parse_with("ctrl+]", &layout).expect("ctrl+]");
        assert_eq!(c.modifiers, vec![VK_CONTROL]);
        assert_eq!(c.key, 0xDD);
        assert_eq!(c.label, "ctrl+]");
        assert!(parse_with("ctrl+}", &layout).is_err_and(|e| e.contains("shift or AltGr")));
        // Not punctuation, or the joining '+': the usual answers.
        assert!(parse_with("ctrl+é", &layout).is_err_and(|e| e.contains("not a key")));
        assert!(parse_with("ctrl++", &layout).is_err_and(|e| e.contains("empty part")));
        // Names and letters do not ask the layout.
        let none = |_: char| None;
        assert_eq!(
            parse_with("ctrl+s", &none).map(|c| c.key),
            Ok(u16::from(b'S'))
        );
    }

    /// BUG-308: `page_down` ended a run twice.
    #[test]
    fn a_page_or_arrow_key_is_read_however_it_is_written() {
        for (written, name) in [
            ("page_down", "pagedown"),
            ("Page Down", "pagedown"),
            ("page-up", "pageup"),
            ("ArrowDown", "down"),
            ("left_arrow", "left"),
        ] {
            let read = parse(written);
            assert_eq!(read, parse(name), "{written}");
            assert_eq!(
                read.map(|combo| combo.label),
                Ok(name.to_owned()),
                "{written}"
            );
        }
        let held = parse("ctrl+Page_Up").expect("ctrl+Page_Up");
        assert_eq!((held.key, held.label.as_str()), (0x21, "ctrl+pageup"));
        assert!(parse("page").is_err() && parse("page_").is_err());
    }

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
            "super+tab",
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
        // A modifier alone is a key by itself only (BUG-349), never a tap under a held one (Codex).
        assert!(seq("ctrl", &["shift"]).is_err());
        assert!(seq("alt", &["ctrl"]).is_err());
    }

    #[test]
    fn the_events_of_the_window_switcher_hold_alt_and_never_release_it_themselves() {
        let s = seq("alt", &["tab", "shift+tab"]).expect("sequence");
        assert_eq!(
            hold_events(&s),
            vec![
                Ev::Down(VK_MENU),
                Ev::Pause(Pause::AfterHold),
                Ev::Down(0x09),
                Ev::Pause(Pause::KeyDown),
                Ev::Up(0x09),
                Ev::TapDone,
                Ev::Pause(Pause::BetweenTaps),
                Ev::Down(VK_SHIFT),
                Ev::Pause(Pause::AfterShift),
                Ev::Down(0x09),
                Ev::Pause(Pause::KeyDown),
                Ev::Up(0x09),
                Ev::Up(VK_SHIFT),
                Ev::TapDone,
            ]
        );
    }

    #[test]
    fn a_normal_end_leaves_only_the_held_modifiers_to_release() {
        let s = seq("ctrl+alt", &["tab", "tab"]).expect("sequence");
        let done = drive(&hold_events(&s), |_| Ok::<(), ()>(()));
        assert_eq!(done.stopped, None);
        assert_eq!(done.taps, 2);
        assert_eq!(done.held.release_order(), vec![VK_MENU, VK_CONTROL]);
    }

    #[test]
    fn a_stop_part_way_releases_everything_down_last_pressed_first() {
        let s = seq("alt", &["tab", "shift+tab"]).expect("sequence");
        let events = hold_events(&s);
        // Stop at the pause after shift went down in the second tap: alt, shift are down.
        let stop_at = events
            .iter()
            .position(|e| *e == Ev::Pause(Pause::AfterShift))
            .expect("the pause");
        let mut seen = 0;
        let done = drive(&events, |_| {
            let this = seen;
            seen += 1;
            if this == stop_at {
                Err("person")
            } else {
                Ok(())
            }
        });
        assert_eq!(done.stopped, Some("person"));
        assert_eq!(done.taps, 1);
        assert_eq!(done.held.release_order(), vec![VK_SHIFT, VK_MENU]);
    }

    #[test]
    fn a_key_whose_release_failed_is_still_listed_as_down() {
        let s = seq("alt", &["tab"]).expect("sequence");
        let done = drive(&hold_events(&s), |ev| match ev {
            Ev::Up(0x09) => Err("os"),
            _ => Ok(()),
        });
        assert_eq!(done.stopped, Some("os"));
        assert_eq!(done.held.release_order(), vec![0x09, VK_MENU]);
    }

    #[test]
    fn a_key_that_did_not_go_down_is_not_listed() {
        let s = seq("alt", &["tab"]).expect("sequence");
        let done = drive(&hold_events(&s), |ev| match ev {
            Ev::Down(0x09) => Err("os"),
            _ => Ok(()),
        });
        assert_eq!(done.held.release_order(), vec![VK_MENU]);
        assert!(!Held::default().any());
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
        // BUG-349: a modifier alone is a key; two of them with no key are still refused.
        for (alone, vk) in [("shift", VK_SHIFT), ("Ctrl", VK_CONTROL), ("alt", VK_MENU)] {
            let c = parse(alone).expect("a modifier alone");
            assert!(c.modifiers.is_empty(), "{alone}");
            assert_eq!(c.key, vk, "{alone}");
        }
        assert_eq!(parse("control").map(|c| c.label), Ok("ctrl".to_owned()));
    }
}
