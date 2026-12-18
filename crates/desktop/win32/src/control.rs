//! A control's text read by Rust alone: the first capability on its way out of AutoItX.
//!
//! It answers the same question as [`crate::autoitx::control_text`] with the same types, for the
//! two selector forms that name a control by its class and its place among the controls of that
//! class (`Edit1` and `[CLASS:Edit; INSTANCE:1]`) and for the ones that name it by its control id
//! (`[ID:100]`, and an id with a class or an instance: `[CLASS:Edit; ID:100]`). Any other form (a
//! text, a position, a class by pattern) is not read here, and the caller is told so by `None`.
//! A number alone is not an id: AutoItX's DLL does not find a control by `100` (seen in the VM),
//! so this reader does not either.
//!
//! Known differences from AutoItX, kept in the register of capabilities: the other selector
//! forms; and the order of the instances is the order `EnumChildWindows` gives, which is what
//! AutoItX is seen to use on the fixtures and is not promised anywhere.

use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumChildWindows, GetClassNameW, GetDlgCtrlID, SMTO_ABORTIFHUNG, SendMessageTimeoutW,
    WM_GETTEXT,
};
use windows::core::BOOL;

use crate::autoitx::{ControlText, ControlTextError};
use crate::window::WindowId;

/// As AutoItX's read: one read carries at most 32 767 UTF-16 units.
const TEXT_BUFFER_UNITS: usize = 32_768;

/// The class and the 1-based instance a selector may name, when it is one of the two forms read
/// here. `SysListView322` reads two ways (`SysListView32` 2, `SysListView3` 22): every way is
/// given, the longest class first, and the controls of the window decide.
pub fn class_instance(selector: &str) -> Option<Vec<(String, usize)>> {
    let selector = selector.trim();
    if let Some(inner) = selector.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
        let (mut class, mut instance) = (None, 1usize);
        for part in inner.split(';') {
            let (key, value) = part.split_once(':')?;
            match key.trim().to_ascii_uppercase().as_str() {
                "CLASS" => class = Some(value.trim().to_owned()),
                "INSTANCE" => instance = value.trim().parse().ok().filter(|n| *n >= 1)?,
                _ => return None,
            }
        }
        return class.filter(|c| !c.is_empty()).map(|c| vec![(c, instance)]);
    }
    let digits = selector
        .chars()
        .rev()
        .take_while(char::is_ascii_digit)
        .count();
    if digits == 0
        || !selector
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "_.:#".contains(c))
    {
        return None;
    }
    let ways: Vec<(String, usize)> = (1..=digits)
        .filter_map(|taken| {
            let (class, number) = selector.split_at(selector.len() - taken);
            let instance = number
                .parse()
                .ok()
                .filter(|n| *n >= 1 && !number.starts_with('0'))?;
            // A class is not a number alone.
            (!class.chars().all(|c| c.is_ascii_digit())).then(|| (class.to_owned(), instance))
        })
        .collect();
    (!ways.is_empty()).then_some(ways)
}

/// What a selector with a text names: the class (if it gives one), the text and the 1-based
/// instance among the controls that match. Read from `[TEXT:t]` with or without `CLASS` and
/// `INSTANCE`. `None`: no text, another property, or no brackets.
pub fn by_text(selector: &str) -> Option<(Option<String>, String, usize)> {
    let inner = selector
        .trim()
        .strip_prefix('[')
        .and_then(|s| s.strip_suffix(']'))?;
    let (mut class, mut text, mut instance) = (None, None, 1usize);
    for part in inner.split(';') {
        let (key, value) = part.split_once(':')?;
        match key.trim().to_ascii_uppercase().as_str() {
            "CLASS" => class = Some(value.trim().to_owned()).filter(|c| !c.is_empty()),
            "TEXT" => text = Some(value.to_owned()).filter(|t| !t.is_empty()),
            "INSTANCE" => instance = value.trim().parse().ok().filter(|n| *n >= 1)?,
            _ => return None,
        }
    }
    text.map(|text| (class, text, instance))
}

/// What a selector with a position names: the class (if it gives one), the X, Y, W and H asked
/// (each or not) and the 1-based instance among the controls that match. Read from a bracketed
/// selector with one of `X`, `Y`, `W`, `H` at least, with or without `CLASS` and `INSTANCE`.
/// `None`: none of the four, another property, or no brackets.
pub fn by_place(selector: &str) -> Option<(Option<String>, [Option<i32>; 4], usize)> {
    let inner = selector
        .trim()
        .strip_prefix('[')
        .and_then(|s| s.strip_suffix(']'))?;
    let number = |text: &str| -> Option<i32> {
        let text = text.trim();
        let digits = text.strip_prefix('-').unwrap_or(text);
        (!digits.is_empty() && digits.len() <= 6 && digits.chars().all(|c| c.is_ascii_digit()))
            .then(|| text.parse().ok())
            .flatten()
    };
    let (mut class, mut place, mut instance) = (None, [None; 4], 1usize);
    for part in inner.split(';') {
        let (key, value) = part.split_once(':')?;
        match key.trim().to_ascii_uppercase().as_str() {
            "CLASS" => class = Some(value.trim().to_owned()).filter(|c| !c.is_empty()),
            "X" => place[0] = Some(number(value)?),
            "Y" => place[1] = Some(number(value)?),
            "W" => place[2] = Some(number(value)?),
            "H" => place[3] = Some(number(value)?),
            "INSTANCE" => instance = value.trim().parse().ok().filter(|n| *n >= 1)?,
            _ => return None,
        }
    }
    place
        .iter()
        .any(Option::is_some)
        .then_some((class, place, instance))
}

/// Where `control` is in the client area of `window`, and its size: x, y, width, height.
pub(crate) fn placed_at(window: HWND, control: HWND) -> Option<[i32; 4]> {
    use windows::Win32::Foundation::{POINT, RECT};
    let mut rect = RECT::default();
    // SAFETY: writes one RECT that outlives the call; a handle that is gone gives an error.
    unsafe { windows::Win32::UI::WindowsAndMessaging::GetWindowRect(control, &raw mut rect) }
        .ok()?;
    let mut corner = POINT {
        x: rect.left,
        y: rect.top,
    };
    // SAFETY: rewrites one POINT that outlives the call.
    unsafe { windows::Win32::Graphics::Gdi::ScreenToClient(window, &raw mut corner) }
        .as_bool()
        .then_some(())?;
    Some([
        corner.x,
        corner.y,
        rect.right - rect.left,
        rect.bottom - rect.top,
    ])
}

/// Whether `control` is an edit that hides what is typed. Its text is never compared with a text
/// a caller gives: found or not found would say whether a guess is right. AutoItX compares it;
/// this reader does not, on purpose.
fn hides_its_text(control: HWND, class: &str) -> bool {
    const ES_PASSWORD: i32 = 0x0020;
    // SAFETY: a plain read on a handle that may be gone; 0 is the answer then.
    class.eq_ignore_ascii_case("Edit")
        && unsafe {
            windows::Win32::UI::WindowsAndMessaging::GetWindowLongW(
                control,
                windows::Win32::UI::WindowsAndMessaging::GWL_STYLE,
            )
        } & ES_PASSWORD
            != 0
}

/// What a selector with an id names: the class (if it gives one), the control id and the 1-based
/// instance among the controls that match both. Read from `[ID:n]` with or without `CLASS` and
/// `INSTANCE`. `None`: no id, a property not known, or no brackets.
pub fn by_id(selector: &str) -> Option<(Option<String>, i32, usize)> {
    let selector = selector.trim();
    let number = |text: &str| -> Option<i32> {
        let text = text.trim();
        (!text.is_empty() && text.len() <= 9 && text.chars().all(|c| c.is_ascii_digit()))
            .then(|| text.parse().ok())
            .flatten()
            .filter(|n| *n >= 1)
    };
    let inner = selector
        .strip_prefix('[')
        .and_then(|s| s.strip_suffix(']'))?;
    let (mut class, mut id, mut instance) = (None, None, 1usize);
    for part in inner.split(';') {
        let (key, value) = part.split_once(':')?;
        match key.trim().to_ascii_uppercase().as_str() {
            "CLASS" => class = Some(value.trim().to_owned()).filter(|c| !c.is_empty()),
            "ID" => id = Some(number(value)?),
            "INSTANCE" => instance = usize::try_from(number(value)?).ok()?,
            _ => return None,
        }
    }
    id.map(|id| (class, id, instance))
}

/// Every control of the window, in the order Windows enumerates them, with its class.
pub(crate) fn children(window: HWND) -> Vec<(HWND, String)> {
    unsafe extern "system" fn each(child: HWND, found: LPARAM) -> BOOL {
        // SAFETY: `found` is the vector the call below passes, alive for the whole enumeration.
        let found = unsafe { &mut *(found.0 as *mut Vec<(HWND, String)>) };
        let mut name = [0u16; 256];
        // SAFETY: the buffer is writable for its length.
        let len = unsafe { GetClassNameW(child, &mut name) };
        found.push((
            child,
            String::from_utf16_lossy(&name[..usize::try_from(len).unwrap_or(0)]),
        ));
        BOOL(1)
    }
    let mut found: Vec<(HWND, String)> = Vec::new();
    // SAFETY: the callback only touches the vector passed to it; a window that closed ends the
    // enumeration with what was seen.
    let _ = unsafe { EnumChildWindows(Some(window), Some(each), LPARAM(&raw mut found as isize)) };
    found
}

/// The ClassNN (`Edit2`: the class name and the 1-based position among the window's descendants
/// of that class, in the order of [`children`], the order of `window_map`) of the control that
/// has the keyboard focus in the window's thread, or `""` when none does or the focused window
/// is not a descendant of `window`. Read with `GetGUIThreadInfo`: nothing is activated and no
/// input queue is attached (behaviour B5 of the specification).
pub fn focused_classnn(window: WindowId) -> String {
    crate::autoitx::readable_window(window)
        .map(focused_classnn_of)
        .unwrap_or_default()
}

/// [`focused_classnn`] for a window handle already checked.
pub(crate) fn focused_classnn_of(window: HWND) -> String {
    let Some(focus) = focused_child(window) else {
        return String::new();
    };
    let mut seen: std::collections::BTreeMap<String, u32> = std::collections::BTreeMap::new();
    for (control, class) in children(window) {
        let instance = seen.entry(class.to_ascii_lowercase()).or_insert(0);
        *instance += 1;
        if control == focus {
            return format!("{class}{instance}");
        }
    }
    String::new()
}

/// The control of `window` that has the keyboard focus, if the focus is inside it.
pub(crate) fn focused_child(window: HWND) -> Option<HWND> {
    use windows::Win32::UI::WindowsAndMessaging::{
        GUITHREADINFO, GetGUIThreadInfo, GetWindowThreadProcessId, IsChild,
    };
    let mut info = GUITHREADINFO {
        cbSize: u32::try_from(std::mem::size_of::<GUITHREADINFO>()).unwrap_or(u32::MAX),
        ..Default::default()
    };
    // SAFETY: a window handle and an out-pointer to a local that outlives the calls; a gone
    // handle gives thread 0, which is not asked.
    let focus = unsafe {
        let thread = GetWindowThreadProcessId(window, None);
        if thread == 0 || GetGUIThreadInfo(thread, &mut info).is_err() {
            return None;
        }
        info.hwndFocus
    };
    // SAFETY: both are window handles; IsChild answers false for a handle that is gone.
    (!focus.is_invalid() && unsafe { IsChild(window, focus) }.as_bool()).then_some(focus)
}

/// One control in [`window_map`]: its class, its number among the controls of that class (from
/// 1), and its rectangle in the window's client area (left, top, right, bottom: the four numbers
/// of the AutoItX map, measured in VM run s109); `None` when Windows did not give the place.
pub type Mapped = (String, u32, Option<[i32; 4]>);

/// The controls of `window` in the order Windows lists them, at most
/// [`crate::autoitx::MAX_CONTROLS`], and whether there were more. Read-only, without AutoItX;
/// the checks of the AutoItX map come first and end the same way. Texts, states and items are
/// not read here.
pub fn window_map(window: WindowId) -> Result<(Vec<Mapped>, bool), ControlTextError> {
    let hwnd = crate::autoitx::readable_window(window)?;
    let all = children(hwnd);
    let more = all.len() > crate::autoitx::MAX_CONTROLS;
    let mut seen: std::collections::BTreeMap<String, u32> = std::collections::BTreeMap::new();
    let mapped = all
        .into_iter()
        .take(crate::autoitx::MAX_CONTROLS)
        .map(|(control, class)| {
            let instance = seen.entry(class.to_ascii_lowercase()).or_insert(0);
            *instance += 1;
            (
                class,
                *instance,
                placed_at(hwnd, control).map(|[x, y, w, h]| [x, y, x + w, y + h]),
            )
        })
        .collect();
    Ok((mapped, more))
}

/// The controls of `window` as the rows of the AutoItX map, read without AutoItX: class,
/// instance, selector, rectangle, state and text. A password field's text is not read. What a
/// list view or a tree view holds (`items`) is not read here: it is `None` on every row. The
/// window's own facts are not part of this map.
pub fn window_controls(
    window: WindowId,
) -> Result<(Vec<crate::autoitx::Control>, bool), ControlTextError> {
    use crate::autoitx::{Control, Kind};
    let hwnd = crate::autoitx::readable_window(window)?;
    let all = children(hwnd);
    let more = all.len() > crate::autoitx::MAX_CONTROLS;
    let mut seen: std::collections::BTreeMap<String, u32> = std::collections::BTreeMap::new();
    let controls = all
        .into_iter()
        .take(crate::autoitx::MAX_CONTROLS)
        .map(|(control, class)| {
            let instance = seen.entry(class.to_ascii_lowercase()).or_insert(0);
            *instance += 1;
            let state = crate::autoitx::control_state(control, &class);
            let text = if state.kind == Kind::Password {
                Ok(ControlText {
                    text: String::new(),
                    truncated: false,
                })
            } else {
                read_text(control)
            };
            Control {
                selector: format!("[CLASS:{class}; INSTANCE:{instance}]"),
                instance: *instance,
                position: placed_at(hwnd, control).map(|[x, y, w, h]| [x, y, x + w, y + h]),
                state: Some(state),
                text,
                items: None,
                class,
            }
        })
        .collect();
    Ok((controls, more))
}

/// Reads the text of the control `selector` names in `window`. `None`: the selector is not of a
/// form this reader knows. The checks are AutoItX's reader's, in the same order.
pub fn control_text(
    window: WindowId,
    selector: &str,
) -> Option<Result<ControlText, ControlTextError>> {
    Some(found(window, selector)?.and_then(|(_, control, class)| {
        // What a password field holds is never read (Codex on #348).
        if crate::autoitx::control_state(control, &class).kind == crate::autoitx::Kind::Password {
            return Ok(ControlText {
                text: String::new(),
                truncated: false,
            });
        }
        read_text(control)
    }))
}

/// Where on the screen the control `selector` names in `window` is, read now: the rectangle the
/// pictures of an act on it outline (the operator, 2026-12-14). `None` when the selector is not of
/// a form this reader knows, the control is not found, or its rectangle cannot be read.
pub fn screen_rect(window: WindowId, selector: &str) -> Option<crate::Rect> {
    use windows::Win32::Foundation::RECT;
    let (_, control, _) = found(window, selector)?.ok()?;
    let mut rect = RECT::default();
    // SAFETY: writes one RECT that outlives the call; a handle that is gone gives an error.
    unsafe { windows::Win32::UI::WindowsAndMessaging::GetWindowRect(control, &raw mut rect) }
        .ok()?;
    Some(crate::Rect {
        x: rect.left,
        y: rect.top,
        width: rect.right.checked_sub(rect.left)?,
        height: rect.bottom.checked_sub(rect.top)?,
    })
}

/// The window and the control `selector` names in it, with the control's class. `None`: the
/// selector is not of a form this reader knows. The checks of a read come first.
fn found(
    window: WindowId,
    selector: &str,
) -> Option<Result<(HWND, HWND, String), ControlTextError>> {
    let (ways, id, text, place) = (
        class_instance(selector).unwrap_or_default(),
        by_id(selector),
        by_text(selector),
        by_place(selector),
    );
    if ways.is_empty() && id.is_none() && text.is_none() && place.is_none() {
        return None;
    }
    Some(crate::autoitx::readable_window(window).and_then(|hwnd| {
        let controls = children(hwnd);
        // By position: of the controls of the class, when one is given, whose place in the
        // window's client area and whose size are the numbers asked, the one the instance names.
        if let Some((class, wanted, instance)) = &place {
            let found = controls
                .iter()
                .filter(|(control, name)| {
                    class
                        .as_ref()
                        .is_none_or(|class| name.eq_ignore_ascii_case(class))
                        && placed_at(hwnd, *control).is_some_and(|at| {
                            wanted
                                .iter()
                                .zip(at)
                                .all(|(asked, is)| asked.is_none_or(|asked| asked == is))
                        })
                })
                .nth(instance - 1)
                .ok_or(ControlTextError::ControlNotFound)?;
            return Ok((hwnd, found.0, found.1.clone()));
        }
        let control = match (&text, id) {
            // By text: of the controls of the class, when one is given, whose text is the text
            // asked, the one the instance names. An edit that hides its text is never one.
            (Some((class, wanted, instance)), _) => controls
                .iter()
                .filter(|(control, name)| {
                    class
                        .as_ref()
                        .is_none_or(|class| name.eq_ignore_ascii_case(class))
                        && !hides_its_text(*control, name)
                        && read_text(*control).is_ok_and(|read| read.text == *wanted)
                })
                .nth(instance - 1),
            // By id: the first control with that id, in the order of the enumeration. A class and
            // an instance given with the id are not compared: AutoItX's DLL reads the control of
            // the id whatever they say (seen in the VM, runs s89 and s90).
            (None, Some((_class, id, _instance))) => controls
                .iter()
                // SAFETY: a plain read on a handle that may be gone; 0 is the answer then.
                .find(|(control, _)| unsafe { GetDlgCtrlID(*control) } == id),
            // By class: the first way whose class the window has decides, found or not.
            (None, None) => ways
                .iter()
                .find(|(class, _)| {
                    controls
                        .iter()
                        .any(|(_, name)| name.eq_ignore_ascii_case(class))
                })
                .and_then(|(class, instance)| {
                    controls
                        .iter()
                        .filter(|(_, name)| name.eq_ignore_ascii_case(class))
                        .nth(instance - 1)
                }),
        }
        .ok_or(ControlTextError::ControlNotFound)?;
        Ok((hwnd, control.0, control.1.clone()))
    }))
}

/// Makes one act on the control `selector` names in `window`, without AutoItX: check, uncheck or
/// set the text, or select an option. `None`: the selector is not of a form this reader knows,
/// or the act is the one only AutoItX makes (press). The checks are those of the AutoItX act, in
/// its order, and the control is read back: what was asked for is what it holds, or the act did
/// not reach. A select tells the control's window that the selection changed; for a list box
/// AutoItX also tells it of a double click, and this act does not (a deviation, on purpose: a
/// double click may start what the caller did not ask for).
pub fn control_act(
    window: WindowId,
    selector: &str,
    act: crate::autoitx::Act,
    value: Option<&str>,
) -> Option<Result<crate::autoitx::Acted, crate::autoitx::ActError>> {
    use crate::autoitx::{Act, ActError, Acted, Check, Kind, actions_of, control_state};
    use windows::Win32::UI::WindowsAndMessaging::IsWindow;
    const BM_CLICK: u32 = 0x00F5;
    const WM_SETTEXT: u32 = 0x000C;
    if selector.is_empty()
        || selector.contains('\0')
        || selector.encode_utf16().count() > crate::autoitx::MAX_SELECTOR_UNITS
    {
        return Some(Err(ActError::Window(ControlTextError::SelectorInvalid)));
    }
    let (hwnd, control, class) = match found(window, selector)? {
        Ok(found) => found,
        Err(why) => return Some(Err(ActError::Window(why))),
    };
    let state = control_state(control, &class);
    match actions_of(&state) {
        Err("hidden") => return Some(Err(ActError::Hidden)),
        Err("disabled") => return Some(Err(ActError::Disabled)),
        Ok(actions) if actions.contains(&act.name()) => {}
        Ok(_) | Err(_) => {
            return Some(Err(ActError::NotAvailable {
                kind: state.kind.name(),
                act: act.name(),
            }));
        }
    }
    // A press is Motus's own from the click to the look after it (M-79, B6).
    if act == Act::Press {
        return Some(crate::autoitx::press_and_see(hwnd, control));
    }
    let wanted = value.unwrap_or("");
    let wide: Vec<u16> = wanted.encode_utf16().chain(Some(0)).collect();
    // One message to the control, bounded: a control that does not answer is not waited for.
    let ask = |message: u32, wparam: usize, lparam: isize| -> Option<isize> {
        let mut result = 0usize;
        // SAFETY: the pointer in `lparam`, when there is one, is to a buffer that outlives the
        // call; the handle may be gone, and the call then fails.
        let answered = unsafe {
            SendMessageTimeoutW(
                control,
                message,
                WPARAM(wparam),
                LPARAM(lparam),
                SMTO_ABORTIFHUNG,
                2000,
                Some(&raw mut result),
            )
        }
        .0 != 0;
        #[allow(clippy::cast_possible_wrap)]
        answered.then_some(result as isize)
    };
    let send = |message: u32, lparam: isize| ask(message, 0, lparam).is_some();
    // A combo box and a list box take the same messages under two sets of numbers: select the
    // first option that begins with a text, the selected index, find the first option that begins
    // with a text.
    let list = if class.eq_ignore_ascii_case("ComboBox") {
        [0x014D, 0x0147, 0x014C]
    } else {
        [0x018C, 0x0188, 0x018F]
    };
    // Whether the selected option is the first that begins with the text, by index: no option's
    // text is copied. CB_GETLBTEXT and LB_GETTEXT take no buffer size and copy the whole option, so
    // no buffer sized from an earlier message is safe from an option that grows in between
    // (unravel's review found a buffer capped at 4097 units; Codex found the race in a sized one).
    let selection_matches = || {
        same_option(
            ask(list[1], 0, 0),
            ask(list[2], usize::MAX, wide.as_ptr() as isize),
        )
    };
    let mark = |on: bool| {
        let now = control_state(control, &class).check;
        if now == Some(if on { Check::Checked } else { Check::Unchecked }) {
            return true;
        }
        // An owner-drawn mark goes through UI Automation, as in the AutoItX act (BUG-031);
        // another takes a click, which tells its window as a person's click does.
        if crate::autoitx::owner_drawn_control(control) {
            crate::uia::mark(control.0 as isize, on)
        } else {
            send(BM_CLICK, 0)
        }
    };
    let sent = match act {
        Act::Check => mark(true),
        Act::Uncheck => mark(false),
        Act::Select => {
            // -1 (every bit set) searches from the first option; a negative answer is no option.
            match ask(list[0], usize::MAX, wide.as_ptr() as isize) {
                None => false,
                Some(index) if index < 0 => return Some(Err(ActError::OptionNotFound)),
                Some(_) => {
                    // The control's window is told the selection changed, as when a person picks.
                    const SELECTION_CHANGED: usize = 1;
                    #[allow(clippy::cast_sign_loss)]
                    let id = (state.id as usize) & 0xFFFF;
                    // SAFETY: a posted message carrying two integers; a parent that is gone fails the call.
                    unsafe {
                        if let Ok(parent) =
                            windows::Win32::UI::WindowsAndMessaging::GetParent(control)
                        {
                            let _ = windows::Win32::UI::WindowsAndMessaging::PostMessageW(
                                Some(parent),
                                0x0111,
                                WPARAM(id | (SELECTION_CHANGED << 16)),
                                LPARAM(control.0 as isize),
                            );
                        }
                    }
                    true
                }
            }
        }
        _ => send(WM_SETTEXT, wide.as_ptr() as isize),
    };
    if !sent {
        return Some(Err(ActError::NotDone));
    }
    // SAFETY: IsWindow only checks whether this handle currently names a window.
    if !unsafe { IsWindow(Some(hwnd)) }.as_bool() {
        return Some(Ok(Acted {
            window_open: false,
            change_seen: true,
            second_way: false,
            password: state.kind == Kind::Password,
        }));
    }
    let reached = match act {
        Act::Check => control_state(control, &class).check == Some(Check::Checked),
        Act::Uncheck => control_state(control, &class).check == Some(Check::Unchecked),
        // The first option that begins with the text, whatever its case, as AutoItX selects.
        Act::Select => selection_matches(),
        // A password field's text is never read, also not to check it.
        _ if state.kind == Kind::Password => true,
        _ => read_text(control).is_ok_and(|read| {
            read.text == wanted || (read.truncated && wanted.starts_with(&read.text))
        }),
    };
    Some(if reached {
        Ok(Acted {
            window_open: true,
            change_seen: true,
            second_way: false,
            password: state.kind == Kind::Password,
        })
    } else {
        Err(ActError::NotReached)
    })
}

/// The text of one control, as one read of at most 32 767 UTF-16 units.
pub(crate) fn read_text(control: HWND) -> Result<ControlText, ControlTextError> {
    let mut buffer = vec![0u16; TEXT_BUFFER_UNITS];
    let mut copied = 0usize;
    // SAFETY: WM_GETTEXT writes at most `wparam` units into the buffer, which outlives the
    // call; the call gives up after two seconds or at once when the thread does not answer.
    let sent = unsafe {
        SendMessageTimeoutW(
            control,
            WM_GETTEXT,
            WPARAM(buffer.len()),
            LPARAM(buffer.as_mut_ptr() as isize),
            SMTO_ABORTIFHUNG,
            2000,
            Some(&mut copied),
        )
    };
    if sent.0 == 0 {
        return Err(ControlTextError::WindowNotResponding);
    }
    let copied = copied.min(buffer.len() - 1);
    Ok(ControlText {
        text: String::from_utf16_lossy(&buffer[..copied]),
        truncated: copied >= TEXT_BUFFER_UNITS - 1,
    })
}

/// Whether the selected index names the option the search found: both answered, neither an
/// error (CB_ERR and LB_ERR are -1), and the same index.
fn same_option(selected: Option<isize>, found: Option<isize>) -> bool {
    matches!((selected, found), (Some(now), Some(first)) if now >= 0 && now == first)
}

/// "The centre of the control" for a click coordinate (B6.2 of the specification).
pub const CLICK_CENTRE: i32 = -2_147_483_647;

/// A mouse button as a click names it (B6.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MouseButton {
    Left,
    Right,
    Middle,
}

/// Why a click was not carried out (B6, errors.md).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClickError {
    /// A button name, or a click count, the specification does not settle: nothing is posted.
    Unsupported(String),
    /// A message could not be queued to the control (a handle that is gone).
    NotPosted,
}

/// The button a name means (B6.1): `left` and `""` left, `right`, `middle`; `main` and `primary`
/// the primary button and `menu` and `secondary` the other, swapped when the person swapped the
/// buttons. Any other name: `None`.
pub(crate) fn button_named(name: &str, swapped: bool) -> Option<MouseButton> {
    let (primary, other) = if swapped {
        (MouseButton::Right, MouseButton::Left)
    } else {
        (MouseButton::Left, MouseButton::Right)
    };
    match name {
        "" | "left" => Some(MouseButton::Left),
        "right" => Some(MouseButton::Right),
        "middle" => Some(MouseButton::Middle),
        "main" | "primary" => Some(primary),
        "menu" | "secondary" => Some(other),
        _ => None,
    }
}

/// The lParam of the click messages for a point in client coordinates (B6.2): [`CLICK_CENTRE`]
/// on an axis is half the client size on that axis, rounded down. `None` when a coordinate does not
/// fit an `i16`: nothing is posted and the click still answers success (obs-click-3).
pub(crate) fn click_point(client: (i32, i32), x: i32, y: i32) -> Option<isize> {
    let axis = |value: i32, size: i32| {
        let value = if value == CLICK_CENTRE {
            size.div_euclid(2)
        } else {
            value
        };
        i16::try_from(value).ok()
    };
    let x = axis(x, client.0)?;
    let y = axis(y, client.1)?;
    let packed = (u32::from(y.cast_unsigned()) << 16) | u32::from(x.cast_unsigned());
    isize::try_from(packed).ok()
}

/// Clicks a control with posted messages, as the `ControlClick` of AutoItX does (B6, M-79 O9):
/// for each click the pointer move, the button down, 120 ms, the move again, the button up, at
/// the point given in the control's client coordinates. The pointer does not move and no window is
/// activated; a posted button-down gives Button and Edit controls the focus inside their own
/// thread (R2.4).
/// Success means every message was queued; whether the control acted is the caller's read-back.
pub fn click(control: HWND, button: &str, clicks: i32, x: i32, y: i32) -> Result<(), ClickError> {
    use windows::Win32::Foundation::RECT;
    use windows::Win32::UI::WindowsAndMessaging::{
        GetClientRect, GetSystemMetrics, PostMessageW, SM_SWAPBUTTON,
    };
    const WM_MOUSEMOVE: u32 = 0x0200;
    // SAFETY: GetSystemMetrics reads an integer and has no preconditions.
    let swapped = unsafe { GetSystemMetrics(SM_SWAPBUTTON) } != 0;
    let button = button_named(button, swapped)
        .ok_or_else(|| ClickError::Unsupported(format!("button {button:?}")))?;
    // Two clicks were observed (obs-click-4); more, or fewer than none, were not (B6.4).
    if !(0..=2).contains(&clicks) {
        return Err(ClickError::Unsupported(format!("{clicks} clicks")));
    }
    if clicks == 0 {
        return Ok(());
    }
    let (down, up, flag) = match button {
        MouseButton::Left => (0x0201, 0x0202, 0x0001),
        MouseButton::Right => (0x0204, 0x0205, 0x0002),
        MouseButton::Middle => (0x0207, 0x0208, 0x0010),
    };
    let mut rect = RECT::default();
    // SAFETY: the rectangle is a local that outlives the call; a gone handle fails the call.
    if unsafe { GetClientRect(control, &mut rect) }.is_err() {
        return Err(ClickError::NotPosted);
    }
    let Some(point) = click_point((rect.right, rect.bottom), x, y) else {
        return Ok(());
    };
    let point = LPARAM(point);
    // SAFETY: posting only queues a message to a window; a stale handle makes the call fail.
    let post = |message: u32, wparam: usize| unsafe {
        PostMessageW(Some(control), message, WPARAM(wparam), point)
            .map_err(|_| ClickError::NotPosted)
    };
    for _ in 0..clicks {
        post(WM_MOUSEMOVE, 0)?;
        post(down, flag)?;
        std::thread::sleep(std::time::Duration::from_millis(120));
        // The control has the capture while held: a move of the real pointer in those 120 ms
        // reaches it as a move outside, and a button let go there clicks nothing (BUG-225). Back
        // on the point, with the release queued right behind it. The same point as the press, so
        // it starts no drag. AutoItX sends no such move.
        post(WM_MOUSEMOVE, flag)?;
        post(up, 0)?;
    }
    Ok(())
}

/// The text of one part of the window's status bar, counted from 1 (behaviour B10 of the
/// specification, M-79 O13): the first descendant of class `msctls_statusbar32`, in the order of
/// [`children`]. Part 0 or below is `Unsupported`; a part past the bar's count, or a window with
/// no bar, `ControlNotFound`; an owner-drawn part, or one longer than one read carries,
/// `ControlUnreadable`. The text is read through a block in the window's process (B2).
pub fn statusbar_text(window: WindowId, part: i32) -> Result<ControlText, ControlTextError> {
    if part <= 0 {
        return Err(ControlTextError::Unsupported(format!(
            "status bar part {part}"
        )));
    }
    let hwnd = crate::autoitx::readable_window(window)?;
    statusbar_text_of(hwnd, part)
}

/// [`statusbar_text`] for a window already found readable.
pub(crate) fn statusbar_text_of(window: HWND, part: i32) -> Result<ControlText, ControlTextError> {
    const WM_USER: u32 = 0x0400;
    const SB_GETPARTS: u32 = WM_USER + 6;
    const SB_GETTEXTLENGTHW: u32 = WM_USER + 12;
    const SB_GETTEXTW: u32 = WM_USER + 13;
    const SBT_OWNERDRAW: usize = 0x1000;
    let index = part
        .checked_sub(1)
        .and_then(|index| usize::try_from(index).ok())
        .ok_or_else(|| ControlTextError::Unsupported(format!("status bar part {part}")))?;
    let Some((bar, _)) = children(window)
        .into_iter()
        .find(|(_, class)| class.eq_ignore_ascii_case("msctls_statusbar32"))
    else {
        return Err(ControlTextError::ControlNotFound);
    };
    let count = crate::remote::send(bar, SB_GETPARTS, 0, 0)?;
    if index >= count {
        return Err(ControlTextError::ControlNotFound);
    }
    let answer = crate::remote::send(bar, SB_GETTEXTLENGTHW, index, 0)?;
    // The low word is the length, the high word the part's type.
    if (answer >> 16) & SBT_OWNERDRAW != 0 {
        return Err(ControlTextError::ControlUnreadable(0));
    }
    let length = answer & 0xFFFF;
    // SB_GETTEXTW writes the whole text: the buffer is the length plus one, never smaller (R2.8).
    if length >= TEXT_BUFFER_UNITS {
        return Err(ControlTextError::ControlUnreadable(0));
    }
    // SB_GETTEXTW takes no size: the bar may grow between the two messages, so the block is
    // always the largest text one read carries, and a text found longer afterwards is refused
    // (Codex on #345).
    let bytes = TEXT_BUFFER_UNITS
        .checked_mul(2)
        .ok_or(ControlTextError::ControlUnreadable(0))?;
    let mut block = crate::remote::Block::open(bar, bytes)?;
    block.write(&vec![0u8; bytes])?;
    block.send(bar, SB_GETTEXTW, index)?;
    let mut raw = vec![0u8; bytes];
    block.read(&mut raw)?;
    let (pairs, _) = raw.as_chunks::<2>();
    let wide: Vec<u16> = pairs
        .iter()
        .map(|pair| u16::from_le_bytes(*pair))
        .take_while(|unit| *unit != 0)
        .collect();
    if wide.len() >= TEXT_BUFFER_UNITS {
        return Err(ControlTextError::ControlUnreadable(0));
    }
    Ok(ControlText {
        text: String::from_utf16_lossy(&wide),
        truncated: false,
    })
}

/// The bytes of an `LVITEMW` for x64 that asks for the text of `sub_item` into `text`, a buffer of
/// `units` UTF-16 units: mask `LVIF_TEXT`, iSubItem, pszText and cchTextMax, the rest zero.
fn list_item_bytes(sub_item: i32, text: isize, units: i32) -> [u8; LVITEM_BYTES] {
    const LVIF_TEXT: u32 = 0x0001;
    let mut item = [0u8; LVITEM_BYTES];
    item[0..4].copy_from_slice(&LVIF_TEXT.to_le_bytes());
    item[8..12].copy_from_slice(&sub_item.to_le_bytes());
    item[24..32].copy_from_slice(&(text as i64).to_le_bytes());
    item[32..36].copy_from_slice(&units.to_le_bytes());
    item
}

/// The size of `LVITEMW` on x64.
const LVITEM_BYTES: usize = 88;

/// A row or column number given as text, counted from 0; anything else is `Unsupported`.
fn list_index(text: &str, what: &str) -> Result<usize, ControlTextError> {
    text.trim()
        .parse::<usize>()
        .map_err(|_| ControlTextError::Unsupported(format!("{what} {text:?}")))
}

/// One question to a list view (behaviour B8 of the specification, M-79 O11), answered as
/// AutoItX's `ControlListView` answers it, in decimal text:
/// - `GetItemCount`: the rows.
/// - `GetSubItemCount`: the header's columns, `0` with no header.
/// - `GetText row col`: the text of the cell, both counted from 0; a row at or past the count is
///   `""`. Read through a block in the window's process (B2).
/// - `GetSelected 1`: every selected row, joined by `|`; `GetSelected` with `""` or `0`: the
///   first one; `""` when none is selected.
///
/// Any other command is `Unsupported`.
pub(crate) fn list_view(
    list: HWND,
    command: &str,
    one: &str,
    two: &str,
) -> Result<String, ControlTextError> {
    const LVM_GETITEMCOUNT: u32 = 0x1004;
    const LVM_GETNEXTITEM: u32 = 0x100C;
    const LVM_GETHEADER: u32 = 0x101F;
    const LVM_GETITEMTEXTW: u32 = 0x1073;
    const HDM_GETITEMCOUNT: u32 = 0x1200;
    const LVNI_SELECTED: isize = 0x0002;
    let count = || crate::remote::send(list, LVM_GETITEMCOUNT, 0, 0);
    match command {
        "GetItemCount" => Ok(count()?.to_string()),
        "GetSubItemCount" => {
            let header = crate::remote::send(list, LVM_GETHEADER, 0, 0)?;
            if header == 0 {
                return Ok("0".to_owned());
            }
            let header = HWND(header as *mut core::ffi::c_void);
            let columns = crate::remote::send(header, HDM_GETITEMCOUNT, 0, 0)?.cast_signed();
            if columns < 0 {
                return Err(ControlTextError::ControlUnreadable(0));
            }
            Ok(columns.to_string())
        }
        "GetText" => {
            let row = list_index(one, "row")?;
            let column = list_index(two, "column")?;
            if row >= count()? {
                return Ok(String::new());
            }
            // The message takes the row as a signed int; a row under the count always fits, this is
            // the guard (Codex on #346).
            if i32::try_from(row).is_err() {
                return Err(ControlTextError::Unsupported(format!("row {one:?}")));
            }
            let sub_item = i32::try_from(column)
                .map_err(|_| ControlTextError::Unsupported(format!("column {two:?}")))?;
            let units = i32::try_from(TEXT_BUFFER_UNITS).unwrap_or(i32::MAX);
            let text_bytes = TEXT_BUFFER_UNITS
                .checked_mul(2)
                .ok_or(ControlTextError::ControlUnreadable(0))?;
            let bytes = LVITEM_BYTES
                .checked_add(text_bytes)
                .ok_or(ControlTextError::ControlUnreadable(0))?;
            let mut block = crate::remote::Block::open(list, bytes)?;
            let text_at = block
                .address()
                .checked_add(isize::try_from(LVITEM_BYTES).unwrap_or(isize::MAX))
                .ok_or(ControlTextError::ControlUnreadable(0))?;
            let mut first = vec![0u8; bytes];
            first[..LVITEM_BYTES].copy_from_slice(&list_item_bytes(sub_item, text_at, units));
            block.write(&first)?;
            block.send(list, LVM_GETITEMTEXTW, row)?;
            let mut raw = vec![0u8; bytes];
            block.read(&mut raw)?;
            let (pairs, _) = raw[LVITEM_BYTES..].as_chunks::<2>();
            let wide: Vec<u16> = pairs
                .iter()
                .map(|pair| u16::from_le_bytes(*pair))
                .take_while(|unit| *unit != 0)
                .collect();
            Ok(String::from_utf16_lossy(&wide))
        }
        "GetSelected" => {
            let every = match one.trim() {
                "1" => true,
                "" | "0" => false,
                other => {
                    return Err(ControlTextError::Unsupported(format!(
                        "GetSelected {other:?}"
                    )));
                }
            };
            let rows = count()?;
            let mut selected = Vec::new();
            // -1 starts the search; each answer is the next selected row, -1 the end. A list
            // never has more selected rows than rows, so the loop is bounded.
            let mut from = usize::MAX;
            for _ in 0..rows {
                let next = crate::remote::send(list, LVM_GETNEXTITEM, from, LVNI_SELECTED)?;
                if next.cast_signed() < 0 || next >= rows || (from != usize::MAX && next <= from) {
                    break;
                }
                selected.push(next.to_string());
                if !every {
                    break;
                }
                from = next;
            }
            Ok(selected.join("|"))
        }
        other => Err(ControlTextError::Unsupported(format!("ListView {other:?}"))),
    }
}

/// The largest sibling index a tree path may name, plus one.
const TREE_INDEX_MOST: usize = 10_000;

/// The size of `TVITEMW` on x64.
const TVITEM_BYTES: usize = 56;

/// The bytes of a `TVITEMW` for x64 that asks for the text of `item` into `text`, a buffer of
/// `units` UTF-16 units: mask `TVIF_TEXT`, hItem, pszText and cchTextMax, the rest zero.
fn tree_item_bytes(item: usize, text: isize, units: i32) -> [u8; TVITEM_BYTES] {
    const TVIF_TEXT: u32 = 0x0001;
    let mut bytes = [0u8; TVITEM_BYTES];
    bytes[0..4].copy_from_slice(&TVIF_TEXT.to_le_bytes());
    bytes[8..16].copy_from_slice(&(item as u64).to_le_bytes());
    bytes[24..32].copy_from_slice(&(text as i64).to_le_bytes());
    bytes[32..36].copy_from_slice(&units.to_le_bytes());
    bytes
}

/// The sibling indices of a path such as `#0|#2`, counted from 0 (B9). Any other form is
/// `Unsupported`: items are not found by their text here.
fn tree_path(path: &str) -> Result<Vec<usize>, ControlTextError> {
    let unsupported = || ControlTextError::Unsupported(format!("tree path {path:?}"));
    path.trim()
        .split('|')
        .map(|step| {
            step.trim()
                .strip_prefix('#')
                .and_then(|index| index.parse::<usize>().ok())
                // No list or tree here holds more items than this; a larger index is refused before it
                // costs one message per sibling (Codex on #347).
                .filter(|index| *index < TREE_INDEX_MOST)
                .ok_or_else(unsupported)
        })
        .collect()
}

/// The item a path names, walking from the root with `TVM_GETNEXTITEM` (B9.1); collapsed items are
/// walked too. `None` when the path names no item.
fn tree_item(tree: HWND, path: &[usize]) -> Result<Option<usize>, ControlTextError> {
    const TVM_GETNEXTITEM: u32 = 0x110A;
    const TVGN_ROOT: usize = 0x0000;
    const TVGN_NEXT: usize = 0x0001;
    const TVGN_CHILD: usize = 0x0004;
    let next = |code: usize, from: usize| {
        crate::remote::send(tree, TVM_GETNEXTITEM, code, from.cast_signed())
    };
    let mut item = 0usize;
    for (depth, index) in path.iter().enumerate() {
        item = if depth == 0 {
            next(TVGN_ROOT, 0)?
        } else {
            next(TVGN_CHILD, item)?
        };
        for _ in 0..*index {
            if item == 0 {
                break;
            }
            item = next(TVGN_NEXT, item)?;
        }
        if item == 0 {
            return Ok(None);
        }
    }
    Ok((item != 0).then_some(item))
}

/// One question to a tree view (behaviour B9 of the specification, M-79 O12), answered as
/// AutoItX's `ControlTreeView` answers it:
/// - `Exists path`: `1` or `0`.
/// - `GetText path`: the item's text, read through a block in the window's process (B2); no such
///   item is `ControlNotFound`.
///
/// Any other command is `Unsupported`.
pub(crate) fn tree_view(tree: HWND, command: &str, path: &str) -> Result<String, ControlTextError> {
    const TVM_GETITEMW: u32 = 0x113E;
    match command {
        "Exists" => {
            let steps = tree_path(path)?;
            Ok(if tree_item(tree, &steps)?.is_some() {
                "1"
            } else {
                "0"
            }
            .to_owned())
        }
        "GetText" => {
            let steps = tree_path(path)?;
            let Some(item) = tree_item(tree, &steps)? else {
                return Err(ControlTextError::ControlNotFound);
            };
            let units = i32::try_from(TEXT_BUFFER_UNITS).unwrap_or(i32::MAX);
            let text_bytes = TEXT_BUFFER_UNITS
                .checked_mul(2)
                .ok_or(ControlTextError::ControlUnreadable(0))?;
            let bytes = TVITEM_BYTES
                .checked_add(text_bytes)
                .ok_or(ControlTextError::ControlUnreadable(0))?;
            let mut block = crate::remote::Block::open(tree, bytes)?;
            let text_at = block
                .address()
                .checked_add(isize::try_from(TVITEM_BYTES).unwrap_or(isize::MAX))
                .ok_or(ControlTextError::ControlUnreadable(0))?;
            let mut first = vec![0u8; bytes];
            first[..TVITEM_BYTES].copy_from_slice(&tree_item_bytes(item, text_at, units));
            block.write(&first)?;
            if block.send(tree, TVM_GETITEMW, 0)? == 0 {
                return Err(ControlTextError::ControlUnreadable(0));
            }
            let mut raw = vec![0u8; bytes];
            block.read(&mut raw)?;
            let (pairs, _) = raw[TVITEM_BYTES..].as_chunks::<2>();
            let wide: Vec<u16> = pairs
                .iter()
                .map(|pair| u16::from_le_bytes(*pair))
                .take_while(|unit| *unit != 0)
                .collect();
            Ok(String::from_utf16_lossy(&wide))
        }
        other => Err(ControlTextError::Unsupported(format!("TreeView {other:?}"))),
    }
}

#[cfg(test)]
mod tests {
    /// The check reads indexes only: the same index matches, a different one, an error (-1) or a
    /// control that did not answer does not.
    #[test]
    fn a_selection_matches_only_the_found_index() {
        assert!(super::same_option(Some(3), Some(3)));
        assert!(super::same_option(Some(0), Some(0)));
        assert!(!super::same_option(Some(2), Some(3)));
        assert!(!super::same_option(Some(-1), Some(-1)));
        assert!(!super::same_option(Some(3), Some(-1)));
        assert!(!super::same_option(None, Some(3)));
        assert!(!super::same_option(Some(3), None));
    }

    use super::*;

    /// Vectors tv-1 to tv-4 on the tree fixture (Root with Child A and Child B, then Other, never
    /// expanded): an item that exists and one that does not, a text, and no such item.
    #[test]
    #[cfg_attr(
        motus_ci,
        ignore = "desktop: opens windows and acts on them; the GitHub gate builds with --cfg motus_ci and leaves it to the Windows test VM"
    )]
    fn a_tree_view_answers_as_the_vectors_say() {
        let fixture = crate::autoitx::test_support::Window::lists().expect("the list fixture");
        let tree = child(&fixture, 101);
        let ask = |command, path| tree_view(tree, command, path);
        assert_eq!(
            ask("Exists", "#0|#1"),
            Ok("1".to_owned()),
            "collapsed, still walked"
        );
        assert_eq!(
            ask("Exists", "#0|#2"),
            Ok("0".to_owned()),
            "one past the children"
        );
        assert_eq!(
            ask("Exists", "#2"),
            Ok("0".to_owned()),
            "one past the roots"
        );
        assert_eq!(
            ask("Exists", "#1|#0"),
            Ok("0".to_owned()),
            "a leaf has no child"
        );
        assert_eq!(ask("GetText", "#0|#1"), Ok("Child B".to_owned()));
        assert_eq!(ask("GetText", "#0"), Ok("Root".to_owned()));
        assert_eq!(ask("GetText", "#1"), Ok("Other".to_owned()));
        assert_eq!(ask("GetText", "#5"), Err(ControlTextError::ControlNotFound));
        for path in ["", "Root", "#", "#-1", "#0|", "0", "#10000"] {
            assert!(
                matches!(ask("GetText", path), Err(ControlTextError::Unsupported(_))),
                "{path:?}"
            );
        }
        assert!(matches!(
            ask("Expand", "#0"),
            Err(ControlTextError::Unsupported(_))
        ));
    }

    /// The item asks for its own text into the given buffer, the rest zero.
    #[test]
    fn a_tree_item_names_the_item_and_the_buffer() {
        let item = tree_item_bytes(0xABCD, 0x1000, 64);
        assert_eq!(item[0..4], 1u32.to_le_bytes());
        assert_eq!(item[8..16], 0xABCDu64.to_le_bytes());
        assert_eq!(item[24..32], 0x1000i64.to_le_bytes());
        assert_eq!(item[32..36], 64i32.to_le_bytes());
        assert!(item[36..].iter().all(|byte| *byte == 0));
    }

    /// Vectors lv-1 to lv-7 on the list fixture (columns Name and Size; rows a.txt / 1 KB and
    /// b.txt / 2 KB): the counts, a cell, a row past the count, and the selection with none, one
    /// and every row selected.
    #[test]
    #[cfg_attr(
        motus_ci,
        ignore = "desktop: opens windows and acts on them; the GitHub gate builds with --cfg motus_ci and leaves it to the Windows test VM"
    )]
    fn a_list_view_answers_as_the_vectors_say() {
        use windows::Win32::UI::WindowsAndMessaging::SendMessageW;
        const LVM_SETITEMSTATE: u32 = 0x102B;
        const LVIS_SELECTED: u32 = 0x0002;
        let fixture = crate::autoitx::test_support::Window::lists().expect("the list fixture");
        let list = child(&fixture, 100);
        let ask = |command, one, two| list_view(list, command, one, two);
        assert_eq!(ask("GetItemCount", "", ""), Ok("2".to_owned()));
        assert_eq!(ask("GetSubItemCount", "", ""), Ok("2".to_owned()));
        assert_eq!(ask("GetText", "1", "1"), Ok("2 KB".to_owned()));
        assert_eq!(ask("GetText", "0", "0"), Ok("a.txt".to_owned()));
        assert_eq!(
            ask("GetText", "2", "0"),
            Ok(String::new()),
            "one past the count"
        );
        assert!(matches!(
            ask("GetText", "-1", "0"),
            Err(ControlTextError::Unsupported(_))
        ));
        assert!(matches!(
            ask("GetText", "x", "0"),
            Err(ControlTextError::Unsupported(_))
        ));
        assert_eq!(
            ask("GetText", "2147483648", "0"),
            Ok(String::new()),
            "past the count, however far"
        );
        assert!(matches!(
            ask("GetText", "0", "2147483648"),
            Err(ControlTextError::Unsupported(_))
        ));
        assert_eq!(
            ask("GetSelected", "1", ""),
            Ok(String::new()),
            "none selected"
        );
        let select = |row: usize| {
            let mut item = [0u8; LVITEM_BYTES];
            item[12..16].copy_from_slice(&LVIS_SELECTED.to_le_bytes());
            item[16..20].copy_from_slice(&LVIS_SELECTED.to_le_bytes());
            // SAFETY: a synchronous send to a list of this process; the item outlives the call.
            unsafe {
                SendMessageW(
                    list,
                    LVM_SETITEMSTATE,
                    Some(WPARAM(row)),
                    Some(LPARAM(item.as_ptr() as isize)),
                );
            }
        };
        select(1);
        assert_eq!(ask("GetSelected", "1", ""), Ok("1".to_owned()));
        select(0);
        assert_eq!(ask("GetSelected", "1", ""), Ok("0|1".to_owned()));
        assert_eq!(
            ask("GetSelected", "", ""),
            Ok("0".to_owned()),
            "the first only"
        );
        assert!(matches!(
            ask("GetSelected", "2", ""),
            Err(ControlTextError::Unsupported(_))
        ));
        assert!(matches!(
            ask("Bogus", "", ""),
            Err(ControlTextError::Unsupported(_))
        ));
    }

    /// The item asks for one sub-item's text into the given buffer, the rest zero.
    #[test]
    fn a_list_item_names_the_column_and_the_buffer() {
        let item = list_item_bytes(3, 0x1000, 64);
        assert_eq!(item[0..4], 1u32.to_le_bytes());
        assert_eq!(item[8..12], 3i32.to_le_bytes());
        assert_eq!(item[24..32], 0x1000i64.to_le_bytes());
        assert_eq!(item[32..36], 64i32.to_le_bytes());
        assert!(item[36..].iter().all(|byte| *byte == 0));
    }

    /// B6.1: the button names, swapped or not; an unknown name is no button.
    #[test]
    fn a_click_button_is_named_as_the_specification_says() {
        use super::MouseButton::{Left, Middle, Right};
        for (name, plain, swapped) in [
            ("", Left, Left),
            ("left", Left, Left),
            ("right", Right, Right),
            ("middle", Middle, Middle),
            ("main", Left, Right),
            ("primary", Left, Right),
            ("menu", Right, Left),
            ("secondary", Right, Left),
        ] {
            assert_eq!(button_named(name, false), Some(plain), "{name}");
            assert_eq!(button_named(name, true), Some(swapped), "{name}");
        }
        for unknown in ["bogus", "LEFT", "Left ", "x1"] {
            assert_eq!(button_named(unknown, false), None, "{unknown:?}");
        }
    }

    /// B6.2: the centre is half the client size rounded down; a value that does not fit an i16
    /// gives no point; the packing is y in the high word, x in the low word.
    #[test]
    fn a_click_point_is_the_centre_or_the_given_place_when_it_fits() {
        assert_eq!(
            click_point((201, 25), CLICK_CENTRE, CLICK_CENTRE),
            Some((12 << 16) | 100)
        );
        assert_eq!(click_point((200, 24), 5, 7), Some((7 << 16) | 5));
        assert_eq!(click_point((200, 24), i32::from(i16::MAX), 0), Some(0x7FFF));
        assert_eq!(click_point((200, 24), i32::from(i16::MAX) + 1, 0), None);
        assert_eq!(click_point((200, 24), 40_000, 5), None);
        assert_eq!(click_point((200, 24), 0, i32::from(i16::MIN) - 1), None);
        assert_eq!(click_point((200, 24), -1, 0), Some(0xFFFF));
        assert_eq!(click_point((200, 24), i32::from(i16::MIN), 0), Some(0x8000));
    }

    /// Vectors sb-1, sb-2, sb-3 and sb-4 on a bar holding one, two, three: part 2 is "two", part
    /// 5 is past the count, part 0 is not a part, and a minimised window is still read.
    #[test]
    #[cfg_attr(
        motus_ci,
        ignore = "desktop: opens windows and acts on them; the GitHub gate builds with --cfg motus_ci and leaves it to the Windows test VM"
    )]
    fn a_status_bar_part_is_read_as_the_vectors_say() {
        let fixture = crate::autoitx::test_support::Window::status_bar(&["one", "two", "three"])
            .expect("the status bar fixture");
        let window = WindowId(fixture.window_id());
        let text = |part| statusbar_text(window, part).map(|read| read.text);
        assert_eq!(text(2), Ok("two".to_owned()));
        assert_eq!(text(3), Ok("three".to_owned()));
        assert_eq!(text(5), Err(ControlTextError::ControlNotFound));
        assert_eq!(
            text(4),
            Err(ControlTextError::ControlNotFound),
            "one past the count"
        );
        assert!(matches!(text(0), Err(ControlTextError::Unsupported(_))));
        assert!(matches!(text(-1), Err(ControlTextError::Unsupported(_))));
        assert!(matches!(
            text(i32::MIN),
            Err(ControlTextError::Unsupported(_))
        ));
        fixture.minimize();
        assert_eq!(text(1), Ok("one".to_owned()), "minimised");
    }

    /// A window with no status bar has no part to read.
    #[test]
    #[cfg_attr(
        motus_ci,
        ignore = "desktop: opens windows and acts on them; the GitHub gate builds with --cfg motus_ci and leaves it to the Windows test VM"
    )]
    fn a_window_without_a_status_bar_has_no_part() {
        let fixture = crate::autoitx::test_support::Window::dialog().expect("the dialog fixture");
        assert_eq!(
            statusbar_text(WindowId(fixture.window_id()), 1),
            Err(ControlTextError::ControlNotFound)
        );
    }

    /// The handle of the fixture's child with `id`.
    fn child(fixture: &crate::autoitx::test_support::Window, id: i32) -> HWND {
        use windows::Win32::UI::WindowsAndMessaging::GetDlgItem;
        let parent = HWND(fixture.window_id() as isize as *mut core::ffi::c_void);
        // SAFETY: a window of this process; a missing id gives an error.
        unsafe { GetDlgItem(Some(parent), id) }.expect("the child")
    }

    /// The presses the fixture saw, once its thread has handled what was posted.
    fn presses_after(fixture: &crate::autoitx::test_support::Window, at_least: usize) -> Vec<i32> {
        for _ in 0..40 {
            if fixture.presses().len() >= at_least {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        std::thread::sleep(std::time::Duration::from_millis(200));
        fixture.presses()
    }

    /// Vectors click-1, click-2, click-3 and click-5 on the push button OK (id 1) of the dialog
    /// fixture: one left click at the centre is one BN_CLICKED from it, and the pointer does not
    /// move; an unknown button, a coordinate outside i16 and zero clicks reach nothing.
    #[test]
    #[cfg_attr(
        motus_ci,
        ignore = "desktop: opens windows and acts on them; the GitHub gate builds with --cfg motus_ci and leaves it to the Windows test VM"
    )]
    fn a_click_reaches_the_parent_as_the_vectors_say() {
        use windows::Win32::Foundation::{POINT, RECT};
        use windows::Win32::UI::WindowsAndMessaging::{GetCursorPos, GetWindowRect};
        let pointer = || {
            let mut at = POINT::default();
            // SAFETY: an out-pointer to a local.
            unsafe { GetCursorPos(&mut at) }.ok().map(|()| (at.x, at.y))
        };
        let fixture = crate::autoitx::test_support::Window::dialog().expect("the dialog fixture");
        fixture.show().expect("shown");
        let ok = child(&fixture, 1);
        assert!(matches!(
            click(ok, "bogus", 1, CLICK_CENTRE, CLICK_CENTRE),
            Err(ClickError::Unsupported(_))
        ));
        assert_eq!(click(ok, "left", 1, 40_000, 5), Ok(()));
        assert_eq!(click(ok, "left", 0, CLICK_CENTRE, CLICK_CENTRE), Ok(()));
        assert_eq!(presses_after(&fixture, 0), Vec::<i32>::new());
        assert_eq!(click(ok, "left", 1, CLICK_CENTRE, CLICK_CENTRE), Ok(()));
        assert_eq!(presses_after(&fixture, 1), [1]);
        // The person may move the pointer meanwhile, so it is not compared with where it was:
        // what a click must not do is put it on the button (BUG-225).
        let mut button = RECT::default();
        // SAFETY: an out-pointer to a local; the button is alive.
        unsafe { GetWindowRect(ok, &mut button) }.expect("the button's place");
        let centre = (
            i32::midpoint(button.left, button.right),
            i32::midpoint(button.top, button.bottom),
        );
        assert_ne!(pointer(), Some(centre), "the pointer was put on the button");
    }

    /// BUG-225: the person's pointer moves while a click is held down. The button has the capture
    /// then, so it gets that move, outside itself, and lets go; the click must reach the parent
    /// all the same.
    #[test]
    #[cfg_attr(
        motus_ci,
        ignore = "desktop: opens windows and acts on them; the GitHub gate builds with --cfg motus_ci and leaves it to the Windows test VM"
    )]
    fn a_pointer_move_during_a_click_does_not_lose_it() {
        use windows::Win32::UI::WindowsAndMessaging::PostMessageW;
        const WM_MOUSEMOVE: u32 = 0x0200;
        const MK_LBUTTON: usize = 0x0001;
        let fixture = crate::autoitx::test_support::Window::dialog().expect("the dialog fixture");
        fixture.show().expect("shown");
        let ok = child(&fixture, 1);
        let target = ok.0 as isize;
        let mover = std::thread::spawn(move || {
            // Inside the 120 ms between the press and the release.
            std::thread::sleep(std::time::Duration::from_millis(60));
            // (-50, -50) in the button's client coordinates: outside it.
            let outside = LPARAM(0xFFCE_FFCE);
            // SAFETY: posts to a window of this process, alive until the test ends.
            unsafe {
                PostMessageW(
                    Some(HWND(target as *mut core::ffi::c_void)),
                    WM_MOUSEMOVE,
                    WPARAM(MK_LBUTTON),
                    outside,
                )
            }
        });
        assert_eq!(click(ok, "left", 1, CLICK_CENTRE, CLICK_CENTRE), Ok(()));
        mover.join().expect("the mover").expect("posted");
        assert_eq!(presses_after(&fixture, 1), [1]);
    }

    /// Vector click-4: two clicks on an auto check box are two BN_CLICKED, and the box is back
    /// where it started; clicks the specification does not settle are refused.
    #[test]
    #[cfg_attr(
        motus_ci,
        ignore = "desktop: opens windows and acts on them; the GitHub gate builds with --cfg motus_ci and leaves it to the Windows test VM"
    )]
    fn two_clicks_on_a_check_box_toggle_it_twice() {
        use windows::Win32::UI::WindowsAndMessaging::SendMessageW;
        const BM_GETCHECK: u32 = 0x00F0;
        let fixture = crate::autoitx::test_support::Window::form().expect("the form fixture");
        fixture.show().expect("shown");
        let agree = child(&fixture, 101);
        assert!(matches!(
            click(agree, "left", 3, CLICK_CENTRE, CLICK_CENTRE),
            Err(ClickError::Unsupported(_))
        ));
        assert!(matches!(
            click(agree, "left", -1, CLICK_CENTRE, CLICK_CENTRE),
            Err(ClickError::Unsupported(_))
        ));
        assert_eq!(click(agree, "left", 2, CLICK_CENTRE, CLICK_CENTRE), Ok(()));
        assert_eq!(presses_after(&fixture, 2), [101, 101]);
        // SAFETY: a check box of this process; its thread answers.
        let state = unsafe { SendMessageW(agree, BM_GETCHECK, None, None) };
        assert_eq!(state.0, 0, "unchecked, as before");
    }
    use crate::autoitx::test_support::EditControl;

    #[test]
    fn a_selector_by_class_and_instance_is_read_and_any_other_form_is_not() {
        assert_eq!(class_instance("Edit1"), Some(vec![("Edit".into(), 1)]));
        assert_eq!(
            class_instance("SysListView322"),
            Some(vec![
                ("SysListView32".into(), 2),
                ("SysListView3".into(), 22),
                ("SysListView".into(), 322)
            ])
        );
        assert_eq!(
            class_instance("Edit10"),
            Some(vec![("Edit".into(), 10)]),
            "an instance does not begin with 0"
        );
        assert_eq!(
            class_instance("[CLASS:Edit; INSTANCE:3]"),
            Some(vec![("Edit".into(), 3)])
        );
        assert_eq!(
            class_instance("[class:Button]"),
            Some(vec![("Button".into(), 1)])
        );
        for other in [
            "",
            "Edit",
            "Edit0",
            "[ID:5]",
            "[CLASS:Edit; TEXT:ok]",
            "[CLASS:Edit; INSTANCE:0]",
            "12",
            "OK button1",
        ] {
            assert_eq!(class_instance(other), None, "{other}");
        }
    }

    /// Vector focus-1: the second edit has the focus, the answer is its ClassNN. The same name,
    /// looked up in the rows of `window_controls`, is the control whose id was focused.
    #[test]
    #[cfg_attr(
        motus_ci,
        ignore = "desktop: opens windows and acts on them; the GitHub gate builds with --cfg motus_ci and leaves it to the Windows test VM"
    )]
    fn the_focused_control_is_named_by_class_and_instance() {
        use crate::autoitx::test_support::Window;
        let fixture = Window::edits().expect("the two-edit fixture");
        let window = WindowId(fixture.window_id());
        fixture.focus(105);
        assert_eq!(focused_classnn(window), "Edit2");
        fixture.focus(104);
        // Read once, before the controls are listed: on the CI runner a later read found no focus.
        let named = focused_classnn(window);
        assert_eq!(named, "Edit1");
        let (controls, _) = window_controls(window).expect("the controls");
        let row = controls
            .iter()
            .find(|c| format!("{}{}", c.class, c.instance) == named)
            .expect("a row names the focused control");
        assert_eq!(row.selector, "[CLASS:Edit; INSTANCE:1]");
        assert_eq!(row.text.as_ref().map(|t| t.text.as_str()), Ok("alpha"));
    }

    /// Vector focus-2: a window never focused has no focused descendant: `""`, not an error.
    #[test]
    #[cfg_attr(
        motus_ci,
        ignore = "desktop: opens windows and acts on them; the GitHub gate builds with --cfg motus_ci and leaves it to the Windows test VM"
    )]
    fn a_window_never_focused_has_no_focused_control() {
        use crate::autoitx::test_support::Window;
        let fixture = Window::edits().expect("the two-edit fixture");
        assert_eq!(focused_classnn(WindowId(fixture.window_id())), "");
        assert_eq!(focused_classnn(WindowId(1)), "");
    }

    #[test]
    #[cfg_attr(
        motus_ci,
        ignore = "desktop: opens windows and acts on them; the GitHub gate builds with --cfg motus_ci and leaves it to the Windows test VM"
    )]
    fn the_rust_reader_reads_an_edit_and_says_what_it_did_not_find() {
        let fixture = EditControl::new("text read by Rust: á 你 ✓").expect("the Edit fixture");
        let window = WindowId(fixture.window_id());
        assert_eq!(
            control_text(window, "Edit1"),
            Some(Ok(ControlText {
                text: "text read by Rust: á 你 ✓".into(),
                truncated: false
            }))
        );
        assert_eq!(
            control_text(window, "[CLASS:Edit; INSTANCE:1]")
                .unwrap()
                .unwrap()
                .text,
            "text read by Rust: á 你 ✓"
        );
        assert_eq!(
            control_text(window, "Edit2"),
            Some(Err(ControlTextError::ControlNotFound))
        );
        assert_eq!(
            control_text(window, "[TEXT:ok]"),
            Some(Err(ControlTextError::ControlNotFound))
        );
        // A form this reader does not know goes to AutoItX.
        assert_eq!(control_text(window, "[REGEXPCLASS:Ed.*]"), None);
        assert_eq!(
            control_text(WindowId(1), "Edit1"),
            Some(Err(ControlTextError::WindowGone))
        );
    }

    #[test]
    #[cfg_attr(
        motus_ci,
        ignore = "desktop: opens windows and acts on them; the GitHub gate builds with --cfg motus_ci and leaves it to the Windows test VM"
    )]
    fn the_rust_reader_finds_a_control_by_its_id() {
        assert_eq!(by_id("[ID:100]"), Some((None, 100, 1)));
        assert_eq!(by_id(" [id: 7] "), Some((None, 7, 1)));
        assert_eq!(
            by_id("[ID:100; CLASS:Edit]"),
            Some((Some("Edit".into()), 100, 1))
        );
        assert_eq!(
            by_id("[CLASS:Edit; ID:100; INSTANCE:2]"),
            Some((Some("Edit".into()), 100, 2))
        );
        for other in [
            "[ID:0]",
            "[ID:-1]",
            "[ID:x]",
            "[ID:]",
            "ID:100",
            "0",
            "[ID:1234567890]",
            "[CLASS:Edit]",
            "[ID:100; TEXT:ok]",
            "[ID:100; INSTANCE:0]",
            "Edit1",
            "100",
        ] {
            assert_eq!(by_id(other), None, "{other}");
        }
        let form = crate::autoitx::test_support::Window::form().expect("the form fixture");
        let window = WindowId(form.window_id());
        // The form's edit is id 100 and its check box is id 101.
        assert_eq!(
            control_text(window, "[ID:100]").unwrap().unwrap().text,
            "old"
        );
        assert_eq!(
            control_text(window, "[ID:101]").unwrap().unwrap().text,
            "Agree"
        );
        assert_eq!(
            control_text(window, "[ID:999]"),
            Some(Err(ControlTextError::ControlNotFound))
        );
        assert_eq!(
            control_text(window, "[ID:100]"),
            control_text(window, "Edit1")
        );
        // With a class and with an instance; a number alone is left to AutoItX.
        assert_eq!(control_text(window, "100"), None);
        assert_eq!(
            control_text(window, "[CLASS:Edit; ID:100]")
                .unwrap()
                .unwrap()
                .text,
            "old"
        );
        // The id decides, as in AutoItX: a class that is not the control's changes nothing.
        assert_eq!(
            control_text(window, "[CLASS:Button; ID:100]")
                .unwrap()
                .unwrap()
                .text,
            "old"
        );
        assert_eq!(
            control_text(window, "[ID:100; INSTANCE:2]")
                .unwrap()
                .unwrap()
                .text,
            "old"
        );
        // By text.
        assert_eq!(by_text("[TEXT:Agree]"), Some((None, "Agree".into(), 1)));
        assert_eq!(
            by_text("[class:Button; text:Save: now; instance:2]"),
            Some((Some("Button".into()), "Save: now".into(), 2))
        );
        for other in [
            "Agree",
            "[TEXT:]",
            "[TEXT:a; ID:1]",
            "[CLASS:Button]",
            "[TEXT:a; INSTANCE:0]",
        ] {
            assert_eq!(by_text(other), None, "{other}");
        }
        assert_eq!(
            control_text(window, "[TEXT:Agree]").unwrap().unwrap().text,
            "Agree"
        );
        assert_eq!(
            control_text(window, "[CLASS:Button; TEXT:Agree]")
                .unwrap()
                .unwrap()
                .text,
            "Agree"
        );
        assert_eq!(
            control_text(window, "[TEXT:old]"),
            control_text(window, "Edit1")
        );
        for none in [
            "[CLASS:Edit; TEXT:Agree]",
            "[TEXT:nothing here]",
            "[TEXT:Agree; INSTANCE:2]",
        ] {
            assert_eq!(
                control_text(window, none),
                Some(Err(ControlTextError::ControlNotFound)),
                "{none}"
            );
        }
        // By position in the client area, with or without a size and a class.
        assert_eq!(
            by_place("[X:10; Y:40]"),
            Some((None, [Some(10), Some(40), None, None], 1))
        );
        assert_eq!(
            by_place("[class:Button; w:200; h:24; instance:2]"),
            Some((Some("Button".into()), [None, None, Some(200), Some(24)], 2))
        );
        for other in [
            "[CLASS:Button]",
            "[X:ten]",
            "[X:10; ID:1]",
            "X:10",
            "[X:10; INSTANCE:0]",
        ] {
            assert_eq!(by_place(other), None, "{other}");
        }
        assert_eq!(
            control_text(window, "[X:10; Y:10]").unwrap().unwrap().text,
            "old"
        );
        assert_eq!(
            control_text(window, "[X:10; Y:40]").unwrap().unwrap().text,
            "Agree"
        );
        assert_eq!(
            control_text(window, "[CLASS:Button; X:10; Y:40]")
                .unwrap()
                .unwrap()
                .text,
            "Agree"
        );
        assert_eq!(
            control_text(window, "[X:10; Y:10; W:200; H:24]")
                .unwrap()
                .unwrap()
                .text,
            "old"
        );
        for none in [
            "[X:11; Y:10]",
            "[CLASS:Edit; X:10; Y:40]",
            "[X:10; Y:10; W:201]",
        ] {
            assert_eq!(
                control_text(window, none),
                Some(Err(ControlTextError::ControlNotFound)),
                "{none}"
            );
        }
        // The password edit holds "pw": it is not found by it.
        assert_eq!(
            control_text(window, "[TEXT:pw]"),
            Some(Err(ControlTextError::ControlNotFound))
        );
    }

    const HOST: &str = "MOTUS_TEST_FORM_HOST";

    /// Not a check: when [`HOST`] is set, this process owns the form for another test process,
    /// says its window id on one line and lives until its input closes. Else it does nothing.
    #[test]
    fn zz_hosts_the_form_for_another_process() {
        use std::io::Write as _;
        if std::env::var_os(HOST).is_none() {
            return;
        }
        let form = crate::autoitx::test_support::Window::form().expect("the form fixture");
        println!("FORM {}", form.window_id());
        let _ = std::io::stdout().flush();
        // Until the input closes, and never more than a minute: a reader that went away without
        // closing it must not leave this process behind.
        let (closed, wait) = std::sync::mpsc::channel::<()>();
        std::thread::spawn(move || {
            let mut line = String::new();
            let _ = std::io::stdin().read_line(&mut line);
            let _ = closed.send(());
        });
        let _ = wait.recv_timeout(std::time::Duration::from_secs(60));
    }

    /// The form fixture owned by a second copy of this test program. Dropped: its input closes
    /// and it ends.
    struct Hosted {
        child: std::process::Child,
        window: WindowId,
    }

    impl Hosted {
        fn form() -> Self {
            use std::io::BufRead as _;
            let mut child =
                std::process::Command::new(std::env::current_exe().expect("this program"))
                    .args([
                        "control::tests::zz_hosts_the_form_for_another_process",
                        "--exact",
                        "--nocapture",
                        "--test-threads=1",
                    ])
                    .env(HOST, "1")
                    .stdin(std::process::Stdio::piped())
                    .stdout(std::process::Stdio::piped())
                    .stderr(std::process::Stdio::null())
                    .spawn()
                    .expect("start the host of the form");
            let lines = std::io::BufReader::new(child.stdout.take().expect("the host's output"));
            let window = lines
                .lines()
                .map_while(Result::ok)
                // The harness writes `test <name> ... ` before it on the same line.
                .find_map(|line| {
                    line.split("FORM ")
                        .nth(1)
                        .and_then(|id| id.trim().parse::<i64>().ok())
                })
                .expect("the host said its window id");
            Self {
                child,
                window: WindowId(window),
            }
        }
    }

    impl Drop for Hosted {
        fn drop(&mut self) {
            drop(self.child.stdin.take());
            let _ = self.child.wait();
        }
    }

    #[test]
    fn the_rust_reader_reads_a_form_of_another_process() {
        let hosted = Hosted::form();
        assert_ne!(
            crate::window::owner_pid(hosted.window),
            Some(std::process::id()),
            "the form is another process's"
        );
        assert_eq!(
            control_text(hosted.window, "[ID:100]")
                .unwrap()
                .unwrap()
                .text,
            "old"
        );
        assert_eq!(
            control_text(hosted.window, "Edit1").unwrap().unwrap().text,
            "old"
        );
        assert_eq!(
            control_text(hosted.window, "Button1")
                .unwrap()
                .unwrap()
                .text,
            "Agree"
        );
        assert_eq!(
            control_text(hosted.window, "[ID:999]"),
            Some(Err(ControlTextError::ControlNotFound))
        );
    }

    #[test]
    #[ignore = "requires the pinned AutoItX DLL; run explicitly in the Windows test VM"]
    fn the_rust_reader_and_autoitx_answer_the_same_on_a_form_of_another_process() {
        let hosted = Hosted::form();
        let mut differ: Vec<String> = Vec::new();
        // The password edit (Edit2, id 103) is not read.
        for selector in [
            "Edit1",
            "Button1",
            "Button2",
            "[CLASS:Edit; INSTANCE:1]",
            "[CLASS:Button; INSTANCE:1]",
            "[ID:100]",
            "[ID:101]",
            "[ID:102]",
            "[ID:999]",
            "[CLASS:Button; ID:100]",
            "[ID:100; INSTANCE:2]",
            "[TEXT:Agree]",
            "[CLASS:Button; TEXT:Agree]",
            "[CLASS:Edit; TEXT:Agree]",
            "[TEXT:old]",
            "[TEXT:agree]",
            "[TEXT:Agr]",
            "[TEXT:nothing here]",
            "[TEXT:Agree; INSTANCE:2]",
            // By position. The place of the password edit (Y:100) is not asked.
            "[X:10; Y:10]",
            "[X:10; Y:40]",
            "[CLASS:Button; X:10; Y:40]",
            "[X:10; Y:10; W:200; H:24]",
            "[X:11; Y:10]",
            "[CLASS:Edit; X:10; Y:40]",
            "[X:10; Y:10; W:201]",
            "[Y:40]",
            "[W:200; H:24]",
            "[W:200; H:24; INSTANCE:2]",
        ] {
            let (rust, autoitx) = (
                control_text(hosted.window, selector).expect("a form the Rust reader knows"),
                crate::autoitx::control_text(hosted.window, selector),
            );
            if rust != autoitx {
                differ.push(format!("{selector}: rust {rust:?}, autoitx {autoitx:?}"));
            }
        }
        assert!(
            differ.is_empty(),
            "across processes the readers differ on: {}",
            differ.join(" | ")
        );
    }

    #[test]
    #[cfg_attr(
        motus_ci,
        ignore = "desktop: opens windows and acts on them; the GitHub gate builds with --cfg motus_ci and leaves it to the Windows test VM"
    )]
    fn the_rust_map_lists_the_controls_of_the_form_with_their_places() {
        let form = crate::autoitx::test_support::Window::form().expect("the form fixture");
        let (map, more) = window_map(WindowId(form.window_id())).expect("the map");
        assert!(!more);
        assert_eq!(map[0], ("Edit".to_owned(), 1, Some([10, 10, 210, 34])));
        assert_eq!(map[1], ("Button".to_owned(), 1, Some([10, 40, 210, 64])));
        // Instances count per class, from 1, in the order listed.
        for (index, (class, instance, _)) in map.iter().enumerate() {
            let before = map[..index]
                .iter()
                .filter(|(other, _, _)| other.eq_ignore_ascii_case(class))
                .count();
            assert_eq!(*instance as usize, before + 1, "{class}");
        }
        assert_eq!(window_map(WindowId(1)), Err(ControlTextError::WindowGone));
    }

    #[test]
    #[ignore = "requires the pinned AutoItX DLL; run explicitly in the Windows test VM"]
    fn the_rust_map_and_the_autoitx_map_list_the_same_controls_at_the_same_places() {
        let form = crate::autoitx::test_support::Window::form().expect("the form fixture");
        let hosted = Hosted::form();
        for window in [WindowId(form.window_id()), hosted.window] {
            let (rust, more) = window_map(window).expect("the Rust map");
            let autoitx = crate::autoitx::window_controls(window).expect("the AutoItX map");
            let theirs: Vec<Mapped> = autoitx
                .controls
                .iter()
                .map(|c| (c.class.clone(), c.instance, c.position))
                .collect();
            assert_eq!(rust, theirs);
            assert_eq!(more, autoitx.truncated);
        }
    }

    #[test]
    #[cfg_attr(
        motus_ci,
        ignore = "desktop: opens windows and acts on them; the GitHub gate builds with --cfg motus_ci and leaves it to the Windows test VM"
    )]
    fn the_rust_map_gives_each_control_its_state_and_text_and_no_password() {
        let form = crate::autoitx::test_support::Window::form().expect("the form fixture");
        let (controls, more) = window_controls(WindowId(form.window_id())).expect("the map");
        assert!(!more);
        let edit = &controls[0];
        assert_eq!(
            (
                edit.selector.as_str(),
                edit.text.as_ref().map(|t| t.text.as_str())
            ),
            ("[CLASS:Edit; INSTANCE:1]", Ok("old"))
        );
        assert_eq!(edit.state.map(|s| s.id), Some(100));
        assert_eq!(
            controls[1].text.as_ref().map(|t| t.text.as_str()),
            Ok("Agree")
        );
        // The password edit: its kind says so and its text is not read.
        let password = controls
            .iter()
            .find(|c| {
                c.state
                    .is_some_and(|s| s.kind == crate::autoitx::Kind::Password)
            })
            .expect("the password edit");
        assert_eq!(password.text.as_ref().map(|t| t.text.as_str()), Ok(""));
        assert!(controls.iter().all(|c| c.items.is_none()));
    }

    #[test]
    #[ignore = "requires the pinned AutoItX DLL; run explicitly in the Windows test VM"]
    fn the_rust_map_and_the_autoitx_map_give_the_same_rows() {
        let form = crate::autoitx::test_support::Window::form().expect("the form fixture");
        let hosted = Hosted::form();
        for window in [WindowId(form.window_id()), hosted.window] {
            let (rust, more) = window_controls(window).expect("the Rust map");
            let autoitx = crate::autoitx::window_controls(window).expect("the AutoItX map");
            // What a list or a tree holds is not read by the Rust map.
            let theirs: Vec<crate::autoitx::Control> = autoitx
                .controls
                .into_iter()
                .map(|mut c| {
                    c.items = None;
                    c
                })
                .collect();
            let differ: Vec<String> = rust
                .iter()
                .zip(&theirs)
                .filter(|(ours, theirs)| ours != theirs)
                .map(|(ours, theirs)| format!("rust {ours:?} autoitx {theirs:?}"))
                .collect();
            assert!(
                differ.is_empty() && rust.len() == theirs.len(),
                "the maps differ ({} and {} rows): {}",
                rust.len(),
                theirs.len(),
                differ.join(" | ")
            );
            assert_eq!(more, autoitx.truncated);
        }
    }

    /// The acts both sides make in the tests: a selector, the act and its value.
    fn acts() -> Vec<(&'static str, crate::autoitx::Act, Option<&'static str>)> {
        use crate::autoitx::Act;
        vec![
            ("[ID:101]", Act::Uncheck, None),
            ("[ID:101]", Act::Check, None),
            ("[ID:101]", Act::Check, None),
            ("[ID:101]", Act::Uncheck, None),
            ("[ID:100]", Act::SetText, Some("written by an act")),
            ("[ID:100]", Act::SetText, Some("")),
            ("[CLASS:Edit; INSTANCE:1]", Act::SetText, Some("á 你 ✓")),
            // What a control does not take, and what is not there.
            ("[ID:100]", Act::Check, None),
            ("[ID:101]", Act::SetText, Some("no")),
            ("[ID:999]", Act::Check, None),
            // The combo: an option, the beginning of one in another case, one it does not have, a control that is no list.
            ("[ID:102]", Act::Select, Some("Green")),
            ("[ID:102]", Act::Select, Some("bl")),
            ("[ID:102]", Act::Select, Some("Yellow")),
            ("[CLASS:ComboBox; INSTANCE:1]", Act::Select, Some("Red")),
            ("[ID:100]", Act::Select, Some("Red")),
        ]
    }

    #[test]
    #[cfg_attr(
        motus_ci,
        ignore = "desktop: opens windows and acts on them; the GitHub gate builds with --cfg motus_ci and leaves it to the Windows test VM"
    )]
    fn the_rust_acts_check_uncheck_and_write_and_read_the_control_back() {
        use crate::autoitx::{Act, ActError, Acted, Check};
        let form = crate::autoitx::test_support::Window::form().expect("the form fixture");
        let window = WindowId(form.window_id());
        let done = Ok(Acted {
            window_open: true,
            change_seen: true,
            second_way: false,
            password: false,
        });
        let mark = || window_controls(window).unwrap().0[1].state.unwrap().check;
        assert_eq!(
            control_act(window, "[ID:101]", Act::Check, None),
            Some(done.clone())
        );
        assert_eq!(mark(), Some(Check::Checked));
        assert_eq!(
            control_act(window, "[ID:101]", Act::Uncheck, None),
            Some(done.clone())
        );
        assert_eq!(mark(), Some(Check::Unchecked));
        assert_eq!(
            control_act(window, "[ID:100]", Act::SetText, Some("written by an act")),
            Some(done)
        );
        assert_eq!(
            control_text(window, "[ID:100]").unwrap().unwrap().text,
            "written by an act"
        );
        assert!(matches!(
            control_act(window, "[ID:100]", Act::Check, None),
            Some(Err(ActError::NotAvailable { .. }))
        ));
        assert_eq!(
            control_act(window, "[ID:999]", Act::Check, None),
            Some(Err(ActError::Window(ControlTextError::ControlNotFound)))
        );
        assert_eq!(
            control_act(WindowId(1), "[ID:101]", Act::Check, None),
            Some(Err(ActError::Window(ControlTextError::WindowGone)))
        );
        // The combo: the first option that begins with the text; none is said, and nothing moves.
        assert_eq!(
            control_act(window, "[ID:102]", Act::Select, Some("gre")),
            Some(Ok(Acted {
                window_open: true,
                change_seen: true,
                second_way: false,
                password: false,
            }))
        );
        assert_eq!(
            control_text(window, "[ID:102]").unwrap().unwrap().text,
            "Green"
        );
        assert_eq!(
            control_act(window, "[ID:102]", Act::Select, Some("Yellow")),
            Some(Err(ActError::OptionNotFound))
        );
        assert_eq!(
            control_text(window, "[ID:102]").unwrap().unwrap().text,
            "Green"
        );
        // A press is Motus's own now (M-79): a check box does not take one. An unknown selector
        // form is still AutoItX's.
        assert!(matches!(
            control_act(window, "[ID:101]", Act::Press, None),
            Some(Err(ActError::NotAvailable { .. }))
        ));
        assert_eq!(
            control_act(window, "[REGEXPCLASS:Ed.*]", Act::Check, None),
            None
        );
    }

    #[test]
    #[ignore = "requires the pinned AutoItX DLL; run explicitly in the Windows test VM"]
    fn the_rust_acts_and_the_autoitx_acts_answer_the_same_and_leave_the_same_form() {
        let ours = crate::autoitx::test_support::Window::form().expect("a form for the Rust acts");
        let theirs =
            crate::autoitx::test_support::Window::form().expect("a form for the AutoItX acts");
        let (ours, theirs) = (WindowId(ours.window_id()), WindowId(theirs.window_id()));
        let mut differ: Vec<String> = Vec::new();
        for (selector, act, value) in acts() {
            let rust = control_act(ours, selector, act, value).expect("an act the Rust side makes");
            let autoitx = crate::autoitx::control_act_with(theirs, selector, act, value);
            if rust != autoitx {
                differ.push(format!(
                    "{selector} {}: rust {rust:?}, autoitx {autoitx:?}",
                    act.name()
                ));
            }
            let (left, right) = (
                window_controls(ours).unwrap().0,
                window_controls(theirs).unwrap().0,
            );
            if left != right {
                differ.push(format!("after {selector} {}: the forms differ", act.name()));
            }
        }
        assert!(
            differ.is_empty(),
            "the acts differ on: {}",
            differ.join(" | ")
        );
    }

    #[test]
    #[ignore = "requires the pinned AutoItX DLL; run explicitly in the Windows test VM"]
    fn the_rust_reader_and_autoitx_answer_the_same_on_the_fixtures() {
        for text in [
            "",
            "plain",
            "two\r\nlines",
            "á 你 ✓ unicode",
            &"x".repeat(5000),
        ] {
            let fixture = EditControl::new(text).expect("the Edit fixture");
            let window = WindowId(fixture.window_id());
            for selector in ["Edit1", "[CLASS:Edit; INSTANCE:1]", "Edit2", "Button1"] {
                assert_eq!(
                    control_text(window, selector).expect("a form the Rust reader knows"),
                    crate::autoitx::control_text(window, selector),
                    "{selector} on {:?}",
                    text.chars().take(20).collect::<String>()
                );
            }
        }
        assert_eq!(
            control_text(WindowId(1), "Edit1").unwrap(),
            crate::autoitx::control_text(WindowId(1), "Edit1")
        );
        // By id, on the form: the edit, the check box, the list, and an id no control has.
        let form = crate::autoitx::test_support::Window::form().expect("the form fixture");
        let window = WindowId(form.window_id());
        let mut differ: Vec<String> = Vec::new();
        for selector in [
            "[ID:100]",
            "[ID:101]",
            "[ID:102]",
            "[ID:999]",
            "[CLASS:Edit; ID:100]",
            "[CLASS:Button; ID:101]",
            "[CLASS:Button; ID:100]",
            "[ID:100; INSTANCE:1]",
            "[ID:100; INSTANCE:2]",
            "[ID:101; INSTANCE:1]",
            "[CLASS:Edit; ID:100; INSTANCE:2]",
            // By text. The password edit's text is not asked.
            "[TEXT:Agree]",
            "[CLASS:Button; TEXT:Agree]",
            "[CLASS:Edit; TEXT:Agree]",
            "[TEXT:old]",
            "[TEXT:agree]",
            "[TEXT:Agr]",
            "[TEXT:nothing here]",
            "[TEXT:Agree; INSTANCE:2]",
            // By position. The place of the password edit (Y:100) is not asked.
            "[X:10; Y:10]",
            "[X:10; Y:40]",
            "[CLASS:Button; X:10; Y:40]",
            "[X:10; Y:10; W:200; H:24]",
            "[X:11; Y:10]",
            "[CLASS:Edit; X:10; Y:40]",
            "[X:10; Y:10; W:201]",
            "[Y:40]",
            "[W:200; H:24]",
            "[W:200; H:24; INSTANCE:2]",
        ] {
            let (rust, autoitx) = (
                control_text(window, selector).expect("a form the Rust reader knows"),
                crate::autoitx::control_text(window, selector),
            );
            if rust != autoitx {
                differ.push(format!("{selector}: rust {rust:?}, autoitx {autoitx:?}"));
            }
        }
        assert!(
            differ.is_empty(),
            "the readers differ on: {}",
            differ.join(" | ")
        );
    }
}
