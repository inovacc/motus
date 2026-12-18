//! Microsoft UI Automation: what control has keyboard focus, and what text it holds.
//!
//! Used to classify where text is about to go (a password box, a document, an edit) and to read
//! a field back after typing, so a report can say "verified" instead of "delivered". Every call
//! initializes COM (multithreaded) on the calling thread; callers run on blocking threads.

use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx,
};
use windows::Win32::UI::Accessibility::{
    CUIAutomation, IUIAutomation, IUIAutomationElement, IUIAutomationTextPattern,
    IUIAutomationValuePattern, TreeScope_Descendants, UIA_ComboBoxControlTypeId,
    UIA_ControlTypePropertyId, UIA_DocumentControlTypeId, UIA_EditControlTypeId,
    UIA_NamePropertyId, UIA_NativeWindowHandlePropertyId, UIA_TextPatternId, UIA_ValuePatternId,
};

use crate::Error;

/// The kind of control that has focus, as far as Motus distinguishes them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FieldKind {
    /// A multi-line document surface (Notepad, a rich editor).
    Document,
    /// A single text box.
    Edit,
    /// An editable combo box (often a search or address box).
    ComboBox,
    /// Anything else (a button, a list, a canvas): text may still go there, unread.
    Other,
}

/// The focused control.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Focused {
    pub kind: FieldKind,
    pub is_password: bool,
    pub class: String,
    pub pid: u32,
    /// Where the control is on the screen (left, top, right, bottom), when UIA gives it a size.
    pub rect: Option<[i32; 4]>,
    /// The control's text when UIA exposes it (TextPattern, else ValuePattern). Never read for
    /// a password field.
    pub text: Option<String>,
    /// The control's ValuePattern value alone, the reading a map's `value_chars` comes from. A
    /// page's edit can expose a text range that is not what it holds (BUG-140), so the read-back
    /// after typing also compares this one. Never read for a password field.
    pub value: Option<String>,
    /// UI Automation's name of the control (a button's label, a link's text), `None` when it has
    /// none and always for a password field. Screen content: callers keep only its length.
    pub name: Option<String>,
    /// The control type as a short word (see [`focus_role`]); `other` for a type not named there.
    pub role: &'static str,
}

/// The short word for a focused control's type: the ones an agent needs to tell before pressing
/// Enter or Space; anything else is `other`.
pub fn focus_role(control_type: i32) -> &'static str {
    match kind_name(control_type) {
        word @ ("button" | "split_button" | "hyperlink" | "edit" | "document" | "combo_box"
        | "check_box" | "radio_button" | "list_item" | "tab_item" | "menu_item"
        | "tree_item") => word,
        _ => "other",
    }
}

/// The largest text read back from a field (characters); longer fields are reported unread so
/// a huge document does not cost a large allocation on every keystroke batch.
pub const MAX_TEXT: i32 = 1_000_000;

fn automation() -> Result<IUIAutomation, Error> {
    // SAFETY: COM initialization for this thread; S_FALSE / RPC_E_CHANGED_MODE mean COM is
    // already initialized, which is fine for an in-process UIA client.
    let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    // SAFETY: creating the documented UIA client object; the interface is reference counted.
    unsafe { CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER) }
        .map_err(|e| Error::os("CoCreateInstance(CUIAutomation)", &e))
}

/// Whether the control with keyboard focus now is a password field. Reads that one property and
/// nothing else, so it can be asked on every key (the keys on screen, BACKLOG M-62). When UIA
/// cannot say, yes: a key that might be a secret is not shown.
pub fn password_focused() -> bool {
    thread_local! {
        // One client per thread that asks, made once: the keys on screen ask on every key.
        static CLIENT: Option<IUIAutomation> = automation().ok();
    }
    let Some(uia) = CLIENT.with(Clone::clone) else {
        return true;
    };
    // SAFETY: reads one property of a live UIA element through COM.
    unsafe {
        uia.GetFocusedElement()
            .and_then(|e| e.CurrentIsPassword())
            .map_or(true, |b| b.as_bool())
    }
}

/// The rectangle of what is at a point of the screen, or of what holds the keyboard focus with `None`.
/// Reads nothing else of it. `None` when UI Automation does not say.
pub fn rect_of(at: Option<(i32, i32)>) -> Option<crate::Rect> {
    let uia = automation().ok()?;
    // SAFETY: reads the rectangle of a live UIA element through COM.
    let rect = unsafe {
        match at {
            Some((x, y)) => uia.ElementFromPoint(windows::Win32::Foundation::POINT { x, y }),
            None => uia.GetFocusedElement(),
        }
        .and_then(|element| element.CurrentBoundingRectangle())
    }
    .ok()?;
    let (width, height) = (
        rect.right.checked_sub(rect.left)?,
        rect.bottom.checked_sub(rect.top)?,
    );
    (width > 0 && height > 0).then_some(crate::Rect {
        x: rect.left,
        y: rect.top,
        width,
        height,
    })
}

/// The control with keyboard focus now.
pub fn focused() -> Result<Focused, Error> {
    let uia = automation()?;
    // SAFETY: the calls below read properties of a live UIA element through COM; failures are
    // returned as errors.
    unsafe {
        let element = uia
            .GetFocusedElement()
            .map_err(|e| Error::os("GetFocusedElement", &e))?;
        let kind = match element.CurrentControlType() {
            Ok(t) if t == UIA_DocumentControlTypeId => FieldKind::Document,
            Ok(t) if t == UIA_EditControlTypeId => FieldKind::Edit,
            Ok(t) if t == UIA_ComboBoxControlTypeId => FieldKind::ComboBox,
            _ => FieldKind::Other,
        };
        let password = element.CurrentIsPassword();
        let is_password = password.as_ref().is_ok_and(|b| b.as_bool());
        // The name leaves only when UIA says the field is not a password one: unknown withholds it
        // (Codex on #326).
        let withhold_name = password.map_or(true, |b| b.as_bool());
        let class = element
            .CurrentClassName()
            .map(|b| b.to_string())
            .unwrap_or_default();
        let pid = element
            .CurrentProcessId()
            .ok()
            .and_then(|p| u32::try_from(p).ok())
            .unwrap_or(0);
        let rect = element
            .CurrentBoundingRectangle()
            .ok()
            .filter(|r| r.right > r.left && r.bottom > r.top)
            .map(|r| [r.left, r.top, r.right, r.bottom]);
        let (text, value) = if is_password {
            (None, None)
        } else {
            (read_text(&element), read_value_pattern(&element))
        };
        // The name is never read for a password field, nor when that cannot be told.
        let name = if withhold_name {
            None
        } else {
            element
                .CurrentName()
                .ok()
                .map(|b| b.to_string())
                .filter(|n| !n.is_empty())
        };
        let role = focus_role(element.CurrentControlType().map_or(0, |t| t.0));
        Ok(Focused {
            kind,
            is_password,
            class,
            pid,
            rect,
            text,
            value,
            name,
            role,
        })
    }
}

fn read_value_pattern(element: &IUIAutomationElement) -> Option<String> {
    // SAFETY: a pattern query on a live element; it returns an owned COM interface or an error.
    unsafe {
        let pattern = element
            .GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId)
            .ok()?;
        let value = pattern.CurrentValue().ok()?.to_string();
        (value.chars().count() < MAX_TEXT as usize).then_some(value)
    }
}

fn read_text(element: &IUIAutomationElement) -> Option<String> {
    // SAFETY: pattern queries on a live element; each returns an owned COM interface or error.
    unsafe {
        if let Ok(pattern) =
            element.GetCurrentPatternAs::<IUIAutomationTextPattern>(UIA_TextPatternId)
            && let Ok(range) = pattern.DocumentRange()
            && let Ok(text) = range.GetText(MAX_TEXT)
        {
            let text = text.to_string();
            if text.chars().count() < MAX_TEXT as usize {
                return Some(text);
            }
            return None;
        }
        if let Ok(pattern) =
            element.GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId)
            && let Ok(value) = pattern.CurrentValue()
        {
            return Some(value.to_string());
        }
        None
    }
}

/// One element UI Automation shows inside a window that has no window of its own, so AutoItX
/// cannot address it: the content of a modern application, an item of a list, a menu entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Element {
    /// How deep under the window: 1 is a child of the window.
    pub depth: u32,
    /// The control type, as a fixed name (`button`, `edit`, `list_item`, ...; `other` for a
    /// type this list does not name).
    pub kind: &'static str,
    pub name: String,
    pub automation_id: String,
    pub class: String,
    /// Left, top, right, bottom in screen pixels; `None` when the element has no rectangle.
    pub position: Option<[i32; 4]>,
    pub enabled: bool,
    pub offscreen: bool,
    pub password: bool,
    /// What the element holds, when it has a value. Never read for a password field.
    pub value: Option<String>,
    /// Its toggle or expand state, for a kind a press can turn (`on`, `off`, `mixed`,
    /// `expanded`, `collapsed`, `partly`, `leaf`); `None` when it has neither pattern (BUG-138).
    pub state: Option<&'static str>,
    /// For a tab, a list, tree or data item: whether it is the selected one, as UI Automation's
    /// selection says; `None` when the element has no selection pattern (BUG-172).
    pub selected: Option<bool>,
}

/// The elements of a window, in the order of the tree, parents before children.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Elements {
    pub elements: Vec<Element>,
    /// Whether the window was shown and not minimized. UI Automation lists nothing under a
    /// window that is not, so `false` means "not looked at", not "has none".
    pub window_visible: bool,
    /// There were more than [`MAX_ELEMENTS`], a branch went deeper than its limit ([`MAX_DEPTH`]
    /// in the window, [`MAX_DEPTH`] more below each document), or the walk took longer than
    /// [`WALK_BUDGET`].
    pub truncated: bool,
}

pub const MAX_ELEMENTS: usize = 200;
pub const MAX_DEPTH: u32 = 12;
pub const WALK_BUDGET: std::time::Duration = std::time::Duration::from_secs(2);
/// The most elements a search by name answers.
pub const MAX_FOUND: usize = 50;
/// The most characters of a value kept.
pub const MAX_VALUE_CHARS: usize = 2000;

/// The fixed name of a UI Automation control type id.
pub fn kind_name(control_type: i32) -> &'static str {
    match control_type {
        50000 => "button",
        50002 => "check_box",
        50003 => "combo_box",
        50004 => "edit",
        50005 => "hyperlink",
        50006 => "image",
        50007 => "list_item",
        50008 => "list",
        50009 => "menu",
        50010 => "menu_bar",
        50011 => "menu_item",
        50012 => "progress_bar",
        50013 => "radio_button",
        50014 => "scroll_bar",
        50015 => "slider",
        50016 => "spinner",
        50017 => "status_bar",
        50018 => "tab",
        50019 => "tab_item",
        50020 => "text",
        50021 => "tool_bar",
        50023 => "tree",
        50024 => "tree_item",
        50025 => "custom",
        50026 => "group",
        50027 => "thumb",
        50028 => "data_grid",
        50029 => "data_item",
        50030 => "document",
        50031 => "split_button",
        50032 => "window",
        50033 => "pane",
        50034 => "header",
        50035 => "header_item",
        50036 => "table",
        50037 => "title_bar",
        50038 => "separator",
        _ => "other",
    }
}

/// Whether an element's children are read after the window's own controls: a document (a web page,
/// an editor's text) can hold more elements than the list keeps (BUG-062).
fn deferred(kind: &str) -> bool {
    kind == "document"
}

/// Whether an element is left out of the list with everything under it: the title bar (the
/// window's frame actions cover it) and scroll bars.
fn skipped_with_its_children(kind: &str) -> bool {
    matches!(kind, "title_bar" | "scroll_bar")
}

/// Whether an element is only a container with nothing to say.
fn says_nothing(kind: &str, name: &str) -> bool {
    name.is_empty()
        && matches!(
            kind,
            "pane" | "group" | "custom" | "separator" | "thumb" | "other"
        )
}

/// What UI Automation says an owner-drawn button is, when it is a check box or a radio button.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Marked {
    /// A radio button; else a check box.
    pub radio: bool,
    /// 0 without the mark, 1 with it, 2 neither (a check box of three states).
    pub state: i32,
}

/// The element of a control's own window.
fn element_of(control: isize) -> Option<IUIAutomationElement> {
    let uia = automation().ok()?;
    let hwnd = windows::Win32::Foundation::HWND(control as *mut core::ffi::c_void);
    // SAFETY: a read of the UIA element of a window handle through COM; a stale handle is an error.
    unsafe { uia.ElementFromHandle(hwnd) }.ok()
}

/// Whether the control is a check box or a radio button, and its mark. `None`: neither, or UI
/// Automation did not answer. Read-only.
pub fn marked(control: isize) -> Option<Marked> {
    use windows::Win32::UI::Accessibility::{
        IUIAutomationSelectionItemPattern, IUIAutomationTogglePattern, UIA_CheckBoxControlTypeId,
        UIA_RadioButtonControlTypeId, UIA_SelectionItemPatternId, UIA_TogglePatternId,
    };
    let element = element_of(control)?;
    // SAFETY: reads of a live UIA element through COM; failures are `None`.
    unsafe {
        let kind = element.CurrentControlType().ok()?;
        if kind == UIA_CheckBoxControlTypeId {
            let toggle: IUIAutomationTogglePattern =
                element.GetCurrentPatternAs(UIA_TogglePatternId).ok()?;
            Some(Marked {
                radio: false,
                state: toggle.CurrentToggleState().ok()?.0,
            })
        } else if kind == UIA_RadioButtonControlTypeId {
            let item: IUIAutomationSelectionItemPattern = element
                .GetCurrentPatternAs(UIA_SelectionItemPatternId)
                .ok()?;
            Some(Marked {
                radio: true,
                state: i32::from(item.CurrentIsSelected().ok()?.as_bool()),
            })
        } else {
            None
        }
    }
}

/// Puts or takes the mark of a check box, or picks a radio button, through UI Automation, without
/// the pointer. `false`: the control is neither, a radio button was asked to lose its mark, or UI
/// Automation refused.
pub fn mark(control: isize, on: bool) -> bool {
    use windows::Win32::UI::Accessibility::{
        IUIAutomationSelectionItemPattern, IUIAutomationTogglePattern, UIA_SelectionItemPatternId,
        UIA_TogglePatternId,
    };
    let Some(now) = marked(control) else {
        return false;
    };
    if (now.state == 1) == on && now.state != 2 {
        return true;
    }
    let Some(element) = element_of(control) else {
        return false;
    };
    // SAFETY: one UIA pattern call on a live element through COM; failures are `false`.
    unsafe {
        if now.radio {
            on && element
                .GetCurrentPatternAs::<IUIAutomationSelectionItemPattern>(
                    UIA_SelectionItemPatternId,
                )
                .and_then(|item| item.Select())
                .is_ok()
        } else {
            // A check box of three states may need two steps to reach the one asked.
            (0..2).any(|_| {
                let toggled = element
                    .GetCurrentPatternAs::<IUIAutomationTogglePattern>(UIA_TogglePatternId)
                    .and_then(|toggle| toggle.Toggle())
                    .is_ok();
                toggled
                    && marked(control)
                        .is_some_and(|after| (after.state == 1) == on && after.state != 2)
            })
        }
    }
}

/// The elements inside a window that have no window of their own, read through UI Automation's
/// control view. Read-only. The caller has already checked that the window exists, answers and
/// is not elevated.
pub fn windowless_elements(window: crate::window::WindowId) -> Result<Elements, Error> {
    let uia = automation()?;
    let hwnd = windows::Win32::Foundation::HWND(window.0 as isize as *mut core::ffi::c_void);
    if exists_and_not_shown(hwnd) {
        return Ok(Elements::default());
    }
    // SAFETY: the calls read a live UIA tree through COM; failures are returned as errors.
    unsafe {
        let root = uia
            .ElementFromHandle(hwnd)
            .map_err(|e| Error::os("ElementFromHandle", &e))?;
        let walker = uia
            .ControlViewWalker()
            .map_err(|e| Error::os("ControlViewWalker", &e))?;
        let mut out = Elements {
            window_visible: true,
            ..Elements::default()
        };
        let until = std::time::Instant::now() + WALK_BUDGET;
        // The window's own controls first, then what its documents hold: a page of hundreds of
        // elements used up the 200 before a browser's address bar was reached (BUG-062).
        let mut documents = Vec::new();
        walk(
            &walker,
            &root,
            1,
            MAX_DEPTH,
            until,
            &mut out,
            Some(&mut documents),
        );
        // A branch cut by depth does not end the reading: only the count or the time does
        // (BUG-128: one deep branch of the frame used to leave every page unread).
        // A document inside a document waits its turn the same way and gets its own depth too
        // (Codex).
        let mut queue = std::collections::VecDeque::from(documents);
        while let Some((document, depth)) = queue.pop_front() {
            if spent(out.elements.len(), std::time::Instant::now(), until) {
                out.truncated = true;
                break;
            }
            // A page's content is counted from its document: inside a browser's frame it
            // starts deep already (BUG-128, rc.13: every page walk ended at depth 12).
            let limit = depth.saturating_add(MAX_DEPTH);
            let mut nested = Vec::new();
            walk(
                &walker,
                &document,
                depth.saturating_add(1),
                limit,
                until,
                &mut out,
                Some(&mut nested),
            );
            queue.extend(nested);
        }
        Ok(out)
    }
}

/// The elements of a window whose name holds every word of `words`, whatever their case and
/// accents, from its whole tree and not only from its first [`MAX_ELEMENTS`] (BUG-235). The
/// names are asked for in one call: asked one by one, a page of ChatGPT took 4 to 5 seconds.
/// Their depth is not known and is told as 0. Read-only; the caller has checked the window, as
/// for [`windowless_elements`]. With no word, nothing is found.
pub fn elements_named(window: crate::window::WindowId, words: &str) -> Result<Elements, Error> {
    let hwnd = windows::Win32::Foundation::HWND(window.0 as isize as *mut core::ffi::c_void);
    if exists_and_not_shown(hwnd) {
        return Ok(Elements::default());
    }
    let mut out = Elements {
        window_visible: true,
        ..Elements::default()
    };
    if words.trim().is_empty() {
        return Ok(out);
    }
    let uia = automation()?;
    // SAFETY: the calls read a live UIA tree through COM; failures are returned as errors, and
    // an element that went away meanwhile is left out.
    unsafe {
        let root = uia
            .ElementFromHandle(hwnd)
            .map_err(|e| Error::os("ElementFromHandle", &e))?;
        let asked = uia
            .CreateCacheRequest()
            .map_err(|e| Error::os("CreateCacheRequest", &e))?;
        for property in [
            UIA_NamePropertyId,
            UIA_ControlTypePropertyId,
            UIA_NativeWindowHandlePropertyId,
        ] {
            asked
                .AddProperty(property)
                .map_err(|e| Error::os("AddProperty", &e))?;
        }
        let shown = uia
            .ControlViewCondition()
            .map_err(|e| Error::os("ControlViewCondition", &e))?;
        let all = root
            .FindAllBuildCache(TreeScope_Descendants, &shown, &asked)
            .map_err(|e| Error::os("FindAllBuildCache", &e))?;
        for at in 0..all.Length().map_err(|e| Error::os("Length", &e))? {
            let Ok(element) = all.GetElement(at) else {
                continue;
            };
            let name = element
                .CachedName()
                .map(|b| b.to_string())
                .unwrap_or_default();
            let own_window = element
                .CachedNativeWindowHandle()
                .is_ok_and(|h| !h.0.is_null());
            if own_window || !holds_words(&name, words) {
                continue;
            }
            if out.elements.len() >= MAX_FOUND {
                out.truncated = true;
                break;
            }
            let kind = kind_name(element.CachedControlType().map(|t| t.0).unwrap_or(0));
            out.elements.push(described(&element, 0, kind, name));
        }
    }
    Ok(out)
}

/// Whether the window exists and nothing of it is drawn: hidden or minimized.
fn exists_and_not_shown(hwnd: windows::Win32::Foundation::HWND) -> bool {
    use windows::Win32::UI::WindowsAndMessaging::{IsIconic, IsWindow, IsWindowVisible};
    // SAFETY: reads of a window's state by its handle.
    unsafe {
        IsWindow(Some(hwnd)).as_bool()
            && !(IsWindowVisible(hwnd).as_bool() && !IsIconic(hwnd).as_bool())
    }
}

/// Whether `text` holds every word of `words`, whatever the case and the accents; no word holds
/// in nothing.
#[must_use]
pub fn holds_words(text: &str, words: &str) -> bool {
    let (text, words) = (plain(text), plain(words));
    let mut words = words.split_whitespace().peekable();
    words.peek().is_some() && words.all(|word| text.contains(word))
}

/// A text in small letters and without the accents of the Latin letters, to compare names.
fn plain(text: &str) -> String {
    text.chars()
        .flat_map(char::to_lowercase)
        .map(|c| match c {
            'á' | 'à' | 'â' | 'ã' | 'ä' => 'a',
            'é' | 'è' | 'ê' | 'ë' => 'e',
            'í' | 'ì' | 'î' | 'ï' => 'i',
            'ó' | 'ò' | 'ô' | 'õ' | 'ö' => 'o',
            'ú' | 'ù' | 'û' | 'ü' => 'u',
            'ç' => 'c',
            'ñ' => 'n',
            other => other,
        })
        .collect()
}

/// Whether the reading has used up its elements or its time: then it ends, everywhere.
fn spent(count: usize, now: std::time::Instant, until: std::time::Instant) -> bool {
    count >= MAX_ELEMENTS || now >= until
}

/// What is told of one element, with the kind and the name already read.
fn described(
    element: &IUIAutomationElement,
    depth: u32,
    kind: &'static str,
    name: String,
) -> Element {
    // SAFETY: property reads on a live element; a failed one is told as missing.
    unsafe {
        let password = element.CurrentIsPassword().is_ok_and(|b| b.as_bool());
        Element {
            depth,
            kind,
            name,
            automation_id: element
                .CurrentAutomationId()
                .map(|b| b.to_string())
                .unwrap_or_default(),
            class: element
                .CurrentClassName()
                .map(|b| b.to_string())
                .unwrap_or_default(),
            position: element
                .CurrentBoundingRectangle()
                .ok()
                .filter(|r| r.right > r.left && r.bottom > r.top)
                .map(|r| [r.left, r.top, r.right, r.bottom]),
            enabled: element.CurrentIsEnabled().is_ok_and(|b| b.as_bool()),
            offscreen: element.CurrentIsOffscreen().is_ok_and(|b| b.as_bool()),
            password,
            value: if password { None } else { read_value(element) },
            state: if pressable(kind) {
                turn_state(element)
            } else {
                None
            },
            selected: if selectable(kind) {
                is_selected(element)
            } else {
                None
            },
        }
    }
}

/// Lists the children of `parent`, each before its own children, down to depth `limit`. With
/// `documents`, a document's children are not walked now: the document is listed and kept there,
/// with its depth, for later. A child past `limit` marks the reading truncated and only its
/// branch is left; its siblings are still read.
unsafe fn walk(
    walker: &windows::Win32::UI::Accessibility::IUIAutomationTreeWalker,
    parent: &IUIAutomationElement,
    depth: u32,
    limit: u32,
    until: std::time::Instant,
    out: &mut Elements,
    mut documents: Option<&mut Vec<(IUIAutomationElement, u32)>>,
) {
    // SAFETY: property reads and tree steps on live elements; an error ends that branch.
    unsafe {
        let mut next = walker.GetFirstChildElement(parent).ok();
        while let Some(element) = next {
            if spent(out.elements.len(), std::time::Instant::now(), until) {
                out.truncated = true;
                return;
            }
            let kind = kind_name(element.CurrentControlType().map(|t| t.0).unwrap_or(0));
            if !skipped_with_its_children(kind) {
                let name = element
                    .CurrentName()
                    .map(|b| b.to_string())
                    .unwrap_or_default();
                let own_window = element
                    .CurrentNativeWindowHandle()
                    .is_ok_and(|h| !h.0.is_null());
                if !own_window && !says_nothing(kind, &name) {
                    out.elements.push(described(&element, depth, kind, name));
                }
                // A document is deferred, and its content later gets a depth of its own.
                if let (true, Some(later)) = (deferred(kind), documents.as_deref_mut()) {
                    later.push((element.clone(), depth));
                } else if depth < limit {
                    walk(
                        walker,
                        &element,
                        depth.saturating_add(1),
                        limit,
                        until,
                        out,
                        documents.as_deref_mut(),
                    );
                    if spent(out.elements.len(), std::time::Instant::now(), until) {
                        out.truncated = true;
                        return;
                    }
                } else if walker.GetFirstChildElement(&element).is_ok() {
                    // Too deep: this branch is left, its siblings are still read.
                    out.truncated = true;
                }
            }
            next = walker.GetNextSiblingElement(&element).ok();
        }
    }
}

/// The value of an element that has one, cut at [`MAX_VALUE_CHARS`].
/// Whether a press can turn this kind of element on or off, open or shut: only these are asked
/// for a toggle or expand state, which costs two pattern queries.
fn pressable(kind: &str) -> bool {
    matches!(
        kind,
        "button"
            | "split_button"
            | "check_box"
            | "menu_item"
            | "tree_item"
            | "list_item"
            | "tab_item"
            | "combo_box"
            | "hyperlink"
    )
}

/// The kinds whose selected state is read (BUG-172): which tab shows, which item is chosen.
fn selectable(kind: &str) -> bool {
    matches!(kind, "tab_item" | "list_item" | "tree_item" | "data_item")
}

/// Whether the element is selected, through its selection pattern; `None` when it has none.
/// Read-only (BUG-172).
fn is_selected(element: &IUIAutomationElement) -> Option<bool> {
    use windows::Win32::UI::Accessibility::{
        IUIAutomationSelectionItemPattern, UIA_SelectionItemPatternId,
    };
    // SAFETY: a pattern query and a property read on a live element; an error is `None`.
    unsafe {
        let item = element
            .GetCurrentPatternAs::<IUIAutomationSelectionItemPattern>(UIA_SelectionItemPatternId)
            .ok()?;
        Some(item.CurrentIsSelected().ok()?.as_bool())
    }
}

/// The toggle state of an element, else its expand state, as a fixed word; `None` when it has
/// neither pattern. Read-only (BUG-138).
fn turn_state(element: &IUIAutomationElement) -> Option<&'static str> {
    use windows::Win32::UI::Accessibility::{
        ExpandCollapseState_Collapsed, ExpandCollapseState_Expanded, ExpandCollapseState_LeafNode,
        ExpandCollapseState_PartiallyExpanded, IUIAutomationExpandCollapsePattern,
        IUIAutomationTogglePattern, ToggleState_Indeterminate, ToggleState_Off, ToggleState_On,
        UIA_ExpandCollapsePatternId, UIA_TogglePatternId,
    };
    // SAFETY: pattern queries and property reads on a live element; an error is `None`.
    unsafe {
        if let Ok(toggle) =
            element.GetCurrentPatternAs::<IUIAutomationTogglePattern>(UIA_TogglePatternId)
        {
            return match toggle.CurrentToggleState().ok()? {
                s if s == ToggleState_On => Some("on"),
                s if s == ToggleState_Off => Some("off"),
                s if s == ToggleState_Indeterminate => Some("mixed"),
                _ => None,
            };
        }
        let expand = element
            .GetCurrentPatternAs::<IUIAutomationExpandCollapsePattern>(UIA_ExpandCollapsePatternId)
            .ok()?;
        match expand.CurrentExpandCollapseState().ok()? {
            s if s == ExpandCollapseState_Expanded => Some("expanded"),
            s if s == ExpandCollapseState_Collapsed => Some("collapsed"),
            s if s == ExpandCollapseState_PartiallyExpanded => Some("partly"),
            s if s == ExpandCollapseState_LeafNode => Some("leaf"),
            _ => None,
        }
    }
}

fn read_value(element: &IUIAutomationElement) -> Option<String> {
    // SAFETY: a pattern query on a live element; it returns an owned COM interface or an error.
    unsafe {
        let pattern = element
            .GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId)
            .ok()?;
        let value = pattern.CurrentValue().ok()?.to_string();
        Some(value.chars().take(MAX_VALUE_CHARS).collect())
    }
}

#[cfg(test)]
mod tests {
    /// BUG-062: only a document waits; the controls around it are listed first.
    #[test]
    fn only_a_document_is_read_after_the_window_controls() {
        assert_eq!(super::kind_name(50030), "document");
        assert!(super::deferred(super::kind_name(50030)));
        for kind in [50000, 50004, 50033, 50026] {
            assert!(!super::deferred(super::kind_name(kind)), "{kind}");
        }
    }

    use super::*;

    /// BUG-128: only the count of elements or the time ends a reading; the depth does not.
    #[test]
    fn a_reading_ends_on_its_count_or_its_time_only() {
        let now = std::time::Instant::now();
        let later = now + std::time::Duration::from_secs(1);
        assert!(!spent(0, now, later));
        assert!(!spent(MAX_ELEMENTS - 1, now, later));
        assert!(spent(MAX_ELEMENTS, now, later));
        assert!(spent(0, later, later));
        assert!(spent(0, later, now));
    }

    #[test]
    fn a_name_holds_the_words_whatever_their_case_order_and_accents() {
        let name = "Diseño del motor de EFICIENCIA, chat in project Motus";
        assert!(holds_words(name, "diseno motor eficiencia"));
        assert!(holds_words(name, "  Motus   chat "));
        assert!(!holds_words(name, "motor reusabilidad"));
        assert!(!holds_words(name, ""));
        assert!(!holds_words(name, "   "));
        assert!(!holds_words("", "motor"));
    }

    /// Reads a window that is open now, changing nothing: `MOTUS_FIND_WINDOW` its id and
    /// `MOTUS_FIND_WORDS` words of a name. Prints counts and times, never a name.
    #[test]
    #[ignore = "reads a real window named by MOTUS_FIND_WINDOW; changes nothing"]
    fn a_name_is_found_in_an_open_window() {
        let window = std::env::var("MOTUS_FIND_WINDOW").expect("a window id");
        let words = std::env::var("MOTUS_FIND_WORDS").expect("words of a name");
        let window = crate::window::WindowId(window.parse().expect("a number"));
        for _ in 0..2 {
            let start = std::time::Instant::now();
            let map = windowless_elements(window).expect("the map");
            let in_map = map
                .elements
                .iter()
                .filter(|e| holds_words(&e.name, &words))
                .count();
            println!(
                "map: {} elements, cut {}, {in_map} with the words, {} ms",
                map.elements.len(),
                map.truncated,
                start.elapsed().as_millis()
            );
            let start = std::time::Instant::now();
            let found = elements_named(window, &words).expect("the search");
            println!(
                "find: {} elements, cut {}, {} on the screen, {} ms",
                found.elements.len(),
                found.truncated,
                found.elements.iter().filter(|e| !e.offscreen).count(),
                start.elapsed().as_millis()
            );
        }
    }

    #[test]
    fn a_control_type_has_one_fixed_name_and_an_unknown_one_is_other() {
        assert_eq!(kind_name(50000), "button");
        assert_eq!(kind_name(50007), "list_item");
        assert_eq!(kind_name(50037), "title_bar");
        assert_eq!(kind_name(0), "other");
        assert_eq!(kind_name(59999), "other");
        assert!(skipped_with_its_children("title_bar"));
        assert!(!skipped_with_its_children("menu_bar"));
        assert!(says_nothing("pane", ""));
        assert!(!says_nothing("pane", "Results"));
        assert!(!says_nothing("button", ""));
    }

    #[test]
    fn a_focused_control_type_is_one_short_word_and_an_unnamed_type_is_other() {
        assert_eq!(focus_role(50000), "button");
        assert_eq!(focus_role(50005), "hyperlink");
        assert_eq!(focus_role(50004), "edit");
        assert_eq!(focus_role(50030), "document");
        assert_eq!(focus_role(50003), "combo_box");
        assert_eq!(focus_role(50002), "check_box");
        assert_eq!(focus_role(50007), "list_item");
        assert_eq!(focus_role(50019), "tab_item");
        assert_eq!(focus_role(50011), "menu_item");
        // A type kind_name knows but a focus does not name, and one it does not know.
        assert_eq!(focus_role(50033), "other");
        assert_eq!(focus_role(0), "other");
    }

    #[test]
    fn a_window_that_is_gone_is_an_error_not_an_empty_list() {
        assert!(windowless_elements(crate::window::WindowId(0)).is_err());
    }

    #[test]
    #[ignore = "reads a live UI Automation tree; run explicitly in the Windows test VM"]
    fn the_items_of_a_list_view_are_elements_without_a_window_of_their_own() {
        let fixture = crate::grip::test_support::Window::lists().expect("the lists fixture");
        // Hidden, the window has no elements at all for UI Automation.
        let hidden = windowless_elements(crate::window::WindowId(fixture.window_id()))
            .expect("walk the hidden fixture");
        assert_eq!(hidden.elements, Vec::new());
        assert!(
            !hidden.window_visible,
            "a hidden window is reported as not looked at"
        );
        fixture.show().expect("the fixture is shown");
        let listed = windowless_elements(crate::window::WindowId(fixture.window_id()))
            .expect("walk the fixture");
        let named = |name: &str| listed.elements.iter().find(|e| e.name == name);
        assert!(listed.window_visible);
        let item = named("a.txt").unwrap_or_else(|| panic!("no a.txt in {:?}", listed.elements));
        assert_eq!(item.kind, "list_item", "{item:?}");
        assert!(!item.password);
        assert!(
            named("Child A").is_some() || named("Root").is_some(),
            "{:?}",
            listed.elements
        );
        // The list and the tree themselves have windows: AutoItX lists those, not this reader.
        assert!(
            listed
                .elements
                .iter()
                .all(|e| e.kind != "list" && e.kind != "tree")
        );
        // A window whose controls all have windows of their own adds nothing.
        let dialog = crate::grip::test_support::Window::dialog().expect("the dialog fixture");
        dialog.show().expect("the fixture is shown");
        let listed = windowless_elements(crate::window::WindowId(dialog.window_id()))
            .expect("walk the dialog");
        assert_eq!(listed.elements, Vec::new(), "{:?}", listed.elements);
    }
}
