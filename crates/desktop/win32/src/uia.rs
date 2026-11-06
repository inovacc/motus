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
    IUIAutomationValuePattern, UIA_ComboBoxControlTypeId, UIA_DocumentControlTypeId,
    UIA_EditControlTypeId, UIA_TextPatternId, UIA_ValuePatternId,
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
    /// The control's text when UIA exposes it (TextPattern, else ValuePattern). Never read for
    /// a password field.
    pub text: Option<String>,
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
        let is_password = element.CurrentIsPassword().is_ok_and(|b| b.as_bool());
        let class = element
            .CurrentClassName()
            .map(|b| b.to_string())
            .unwrap_or_default();
        let pid = element
            .CurrentProcessId()
            .ok()
            .and_then(|p| u32::try_from(p).ok())
            .unwrap_or(0);
        let text = if is_password {
            None
        } else {
            read_text(&element)
        };
        Ok(Focused {
            kind,
            is_password,
            class,
            pid,
            text,
        })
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
