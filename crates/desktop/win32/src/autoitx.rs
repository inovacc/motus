//! Small safe boundary around AutoItX's HWND-based control text API.
//!
//! Set `MOTUS_AUTOITX_DLL` to the absolute path of `AutoItX3_x64.dll` or
//! `AutoItX3.dll`. Motus loads the DLL on the first call and keeps it loaded.
//!
//! Every way a read can end is a value of this module: [`ControlText`] when a text came back
//! (empty and cut-short included) and one [`ControlTextError`] variant per cause when none did.
//! Nothing is reported as free text alone; [`ControlTextError::code`] is the fixed word a caller
//! branches on.

use std::ffi::{OsStr, OsString};
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock, PoisonError};

use libloading::Library;
use sha2::{Digest, Sha256};
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::UI::WindowsAndMessaging::{IsHungAppWindow, IsWindow};
use windows::core::{PCWSTR, PWSTR};

use crate::window::WindowId;

static LIBRARY: OnceLock<Mutex<Option<Library>>> = OnceLock::new();
pub(crate) const MAX_SELECTOR_UNITS: usize = 1024;
const TEXT_BUFFER_UNITS: usize = 32_768;
const X86_DLL_SHA256: &str = "f6eaf5f179759a42b330af96b822de259437a8dfe7a241576d8f70b558ed8627";
const X64_DLL_SHA256: &str = "5330debd46771f496f32d951dc933edda75498d7a929d3ca57494d8646e8db8e";

/// The text of a control that was read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ControlText {
    /// The text; empty when the control holds none.
    pub text: String,
    /// The control held at least as much as one read carries (32 767 UTF-16 units): `text` is the
    /// beginning and the rest was not read.
    pub truncated: bool,
}

/// Why a control's text was not read. One variant per cause; none of them sent anything to the
/// window except [`ControlTextError::ControlNotFound`] and [`ControlTextError::ControlUnreadable`],
/// which are what AutoItX answered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ControlTextError {
    /// The selector is empty, holds a NUL, or is longer than 1024 UTF-16 units.
    SelectorInvalid,
    /// The window id names no window (it closed, or the id was never one).
    WindowGone,
    /// The window's thread does not answer messages; a read would wait on it.
    WindowNotResponding,
    /// The window belongs to a process at a higher integrity level, or one that cannot be
    /// inspected: Windows does not let this process read its controls.
    ElevatedWindow,
    /// The library is not beside the Motus program and `MOTUS_AUTOITX_DLL` names no other copy.
    NotConfigured,
    /// `MOTUS_AUTOITX_DLL` is not an absolute path to `AutoItX3.dll` or `AutoItX3_x64.dll`.
    Misconfigured(String),
    /// The configured DLL does not exist or cannot be read.
    DllMissing(String),
    /// The DLL is not the pinned AutoItX 3.3.18.0 build (SHA-256 differs).
    DllUntrusted {
        expected: &'static str,
        actual: String,
    },
    /// Windows would not load the DLL (wrong architecture, blocked, damaged).
    LoadFailed(String),
    /// The DLL loaded but lacks a function this module calls.
    Incompatible(&'static str),
    /// The window has no control the selector names.
    ControlNotFound,
    /// The control exists and its text could not be read (the error code, or 0).
    ControlUnreadable(i32),
    /// A request the reader does not settle (a status bar part 0 or below).
    Unsupported(String),
    /// The window's process is of another bitness: its structures are not read (R2.1).
    Bitness,
}

impl ControlTextError {
    /// The fixed word of this cause.
    pub fn code(&self) -> &'static str {
        match self {
            Self::SelectorInvalid => "invalid",
            Self::WindowGone => "window_gone",
            Self::WindowNotResponding => "window_not_responding",
            Self::ElevatedWindow => "elevated_window",
            Self::NotConfigured => "autoitx_not_configured",
            Self::Misconfigured(_) => "autoitx_misconfigured",
            Self::DllMissing(_) => "autoitx_dll_missing",
            Self::DllUntrusted { .. } => "autoitx_dll_untrusted",
            Self::LoadFailed(_) => "autoitx_load_failed",
            Self::Incompatible(_) => "autoitx_incompatible",
            Self::ControlNotFound => "control_not_found",
            Self::ControlUnreadable(_) => "control_unreadable",
            Self::Unsupported(_) => "unsupported",
            Self::Bitness => "bitness",
        }
    }

    /// Every code [`ControlTextError::code`] can return, for the callers that publish the list.
    pub const CODES: [&'static str; 14] = [
        "invalid",
        "window_gone",
        "window_not_responding",
        "elevated_window",
        "autoitx_not_configured",
        "autoitx_misconfigured",
        "autoitx_dll_missing",
        "autoitx_dll_untrusted",
        "autoitx_load_failed",
        "autoitx_incompatible",
        "control_not_found",
        "control_unreadable",
        "unsupported",
        "bitness",
    ];

    /// Whether the request or the setup was wrong before anything was asked of the window
    /// (`true`), or the window was asked and the read did not work (`false`).
    pub fn before_the_read(&self) -> bool {
        !matches!(self, Self::ControlNotFound | Self::ControlUnreadable(_))
    }
}

impl std::fmt::Display for ControlTextError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::SelectorInvalid => {
                write!(
                    f,
                    "control selector must contain between 1 and 1024 UTF-16 units and no NUL"
                )
            }
            Self::WindowGone => write!(f, "the window id names no window; list the windows again"),
            Self::WindowNotResponding => {
                write!(f, "the window is not responding; nothing was read")
            }
            Self::ElevatedWindow => write!(
                f,
                "the window belongs to an elevated process; Windows does not let Motus read its controls"
            ),
            Self::NotConfigured => {
                write!(
                    f,
                    "this Motus carries no AutoItX library and none is beside it; name a copy with MOTUS_AUTOITX_DLL"
                )
            }
            Self::Misconfigured(why) => write!(f, "MOTUS_AUTOITX_DLL {why}"),
            Self::DllMissing(why) => write!(f, "the AutoItX DLL cannot be read: {why}"),
            Self::DllUntrusted { expected, actual } => write!(
                f,
                "AutoItX DLL hash mismatch for version 3.3.18.0 (expected {expected}, got {actual})"
            ),
            Self::LoadFailed(why) => write!(f, "could not load AutoItX: {why}"),
            Self::Incompatible(symbol) => write!(f, "AutoItX is missing {symbol}"),
            Self::ControlNotFound => write!(f, "the window has no control that the selector names"),
            Self::ControlUnreadable(error) => {
                write!(f, "the control text could not be read (error {error})")
            }
            Self::Unsupported(what) => write!(f, "not supported: {what}"),
            Self::Bitness => write!(
                f,
                "the window belongs to a 32-bit process; Motus reads the controls of 64-bit processes only"
            ),
        }
    }
}

impl std::error::Error for ControlTextError {}

/// Reads a control's text from the window identified by a `windows_list` id.
///
/// The selector uses AutoItX's control identifier syntax, such as `Edit1` or
/// `[CLASS:Edit; INSTANCE:1]`. This is a read-only call and does not activate the window.
///
/// The checks run in a fixed order, cheapest and most specific to the request first: the
/// selector, then the window (exists, answers, is not elevated), then the DLL, then the control.
pub fn control_text(window: WindowId, selector: &str) -> Result<ControlText, ControlTextError> {
    if selector.is_empty()
        || selector.contains('\0')
        || selector.encode_utf16().count() > MAX_SELECTOR_UNITS
    {
        return Err(ControlTextError::SelectorInvalid);
    }
    let hwnd = readable_window(window)?;
    // Motus's own reader first (M-79); AutoItX only for a selector form it does not know.
    if let Some(read) = crate::control::control_text(window, selector) {
        return read;
    }
    with_library(|dll| read_control(dll, hwnd, selector))
}

/// One control of a window, as AutoItX names and places it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Control {
    /// The control's window class (`Edit`, `Button`, ...).
    pub class: String,
    /// Its number among the controls of that class in the window, from 1.
    pub instance: u32,
    /// The selector that reads it with [`control_text`].
    pub selector: String,
    /// The four values of the RECT AutoItX fills for the control (`left`, `top`, `right`,
    /// `bottom`), relative to the window's client area; `None` when the control has no handle.
    pub position: Option<[i32; 4]>,
    /// What Windows says about the control itself; `None` when the control has no handle.
    pub state: Option<ControlState>,
    /// The control's text, or why it was not read. Empty for a password field: it is not read.
    pub text: Result<ControlText, ControlTextError>,
    /// What a list view or tree view holds; `None` for another kind and when it could not be
    /// read.
    pub items: Option<Items>,
}

/// What a control is, from its window class and style.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    PushButton,
    CheckBox,
    RadioButton,
    GroupBox,
    Edit,
    Password,
    ComboBox,
    ListBox,
    Label,
    ListView,
    TreeView,
    StatusBar,
    Other,
}

impl Kind {
    pub fn name(self) -> &'static str {
        match self {
            Self::PushButton => "push_button",
            Self::CheckBox => "check_box",
            Self::RadioButton => "radio_button",
            Self::GroupBox => "group_box",
            Self::Edit => "edit",
            Self::Password => "password",
            Self::ComboBox => "combo_box",
            Self::ListBox => "list_box",
            Self::Label => "label",
            Self::ListView => "list_view",
            Self::TreeView => "tree_view",
            Self::StatusBar => "status_bar",
            Self::Other => "other",
        }
    }
}

/// The state of a check box or radio button.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Check {
    Checked,
    Unchecked,
    Indeterminate,
}

impl Check {
    pub fn name(self) -> &'static str {
        match self {
            Self::Checked => "checked",
            Self::Unchecked => "unchecked",
            Self::Indeterminate => "indeterminate",
        }
    }
}

/// What Windows reports about one control, read from its handle without sending it input.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ControlState {
    /// The control id its program gave it; a dialog's standard buttons have fixed ones (1 is OK,
    /// 2 is Cancel).
    pub id: i32,
    /// The control's own visible flag. A visible control inside a hidden window is still `true`.
    pub visible: bool,
    /// The control's own enabled flag.
    pub enabled: bool,
    pub kind: Kind,
    /// A push button drawn as the dialog's default.
    pub default: bool,
    /// An edit the person cannot change.
    pub read_only: bool,
    /// For a check box or radio button; `None` for the rest, and when the control did not answer
    /// within half a second.
    pub check: Option<Check>,
}

/// The system class a control's class is built on. Windows Forms registers its own class over each
/// system one, named `WindowsForms10.<BASE>.app.<domain>` (`WindowsForms10.EDIT.app.0.1a3bcd5_r3_ad1`);
/// the control keeps the base's styles and messages. Any other name is returned as it is.
pub fn base_class(class: &str) -> &str {
    const PREFIX: &str = "windowsforms10.";
    match class.get(..PREFIX.len()) {
        Some(head) if head.eq_ignore_ascii_case(PREFIX) => {
            let rest = &class[PREFIX.len()..];
            rest.split('.').next().unwrap_or(rest)
        }
        _ => class,
    }
}

/// The kind of a control, whether it is the default push button and whether it is read-only,
/// from its class name and style bits alone.
pub fn kind_of(class: &str, style: u32) -> (Kind, bool, bool) {
    const ES_PASSWORD: u32 = 0x0020;
    const ES_READONLY: u32 = 0x0800;
    match base_class(class).to_ascii_lowercase().as_str() {
        // The low four bits of a button's style are its type (BS_TYPEMASK).
        "button" => match style & 0x000F {
            0 => (Kind::PushButton, false, false),
            1 => (Kind::PushButton, true, false),
            2 | 3 | 5 | 6 => (Kind::CheckBox, false, false),
            4 | 9 => (Kind::RadioButton, false, false),
            7 => (Kind::GroupBox, false, false),
            // Drawn by its owner (11, BS_OWNERDRAW), a split button (12, 13) and a command link
            // (14, 15) are pressed like a push button (BUG-031). Every Windows Forms button with
            // the default FlatStyle is owner-drawn, and so are its check boxes and radio buttons:
            // the style does not say which; `control_state` asks UI Automation for those.
            11 | 12 | 14 => (Kind::PushButton, false, false),
            13 | 15 => (Kind::PushButton, true, false),
            _ => (Kind::Other, false, false),
        },
        "edit" if style & ES_PASSWORD != 0 => (Kind::Password, false, style & ES_READONLY != 0),
        "edit" => (Kind::Edit, false, style & ES_READONLY != 0),
        "combobox" => (Kind::ComboBox, false, false),
        "listbox" => (Kind::ListBox, false, false),
        "static" => (Kind::Label, false, false),
        "syslistview32" => (Kind::ListView, false, false),
        "systreeview32" => (Kind::TreeView, false, false),
        "msctls_statusbar32" => (Kind::StatusBar, false, false),
        _ => (Kind::Other, false, false),
    }
}

/// Whether the control behind a handle is a button drawn by its owner.
pub(crate) fn owner_drawn_control(control: HWND) -> bool {
    use windows::Win32::UI::WindowsAndMessaging::{GWL_STYLE, GetClassNameW, GetWindowLongW};
    let mut name = [0u16; 128];
    // SAFETY: two reads of a window handle; the buffer is valid for the call.
    let (length, style) = unsafe {
        (
            GetClassNameW(control, &mut name),
            GetWindowLongW(control, GWL_STYLE) as u32,
        )
    };
    owner_drawn(
        &String::from_utf16_lossy(&name[..usize::try_from(length).unwrap_or(0)]),
        style,
    )
}

/// Whether a control is a button drawn by its owner (BS_OWNERDRAW).
fn owner_drawn(class: &str, style: u32) -> bool {
    base_class(class).eq_ignore_ascii_case("button") && style & 0x000F == 11
}

/// Reads a control's state from its handle.
pub(crate) fn control_state(control: HWND, class: &str) -> ControlState {
    use windows::Win32::Foundation::{LPARAM, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{
        GWL_STYLE, GetDlgCtrlID, GetWindowLongW, SMTO_ABORTIFHUNG, SendMessageTimeoutW,
    };
    const WS_VISIBLE: u32 = 0x1000_0000;
    const WS_DISABLED: u32 = 0x0800_0000;
    const BM_GETCHECK: u32 = 0x00F0;
    // SAFETY: the calls read properties of a window handle; a stale handle makes them return 0.
    let (style, id) = unsafe {
        (
            GetWindowLongW(control, GWL_STYLE) as u32,
            GetDlgCtrlID(control),
        )
    };
    let (kind, default, read_only) = kind_of(class, style);
    // An owner-drawn button does not say whether it is a check box or a radio button, nor its
    // mark, in its style or to BM_GETCHECK; UI Automation does (BUG-031).
    if kind == Kind::PushButton
        && owner_drawn(class, style)
        && let Some(marked) = crate::uia::marked(control.0 as isize)
    {
        return ControlState {
            id,
            visible: style & WS_VISIBLE != 0,
            enabled: style & WS_DISABLED == 0,
            kind: if marked.radio {
                Kind::RadioButton
            } else {
                Kind::CheckBox
            },
            default: false,
            read_only,
            check: Some(match marked.state {
                1 => Check::Checked,
                2 => Check::Indeterminate,
                _ => Check::Unchecked,
            }),
        };
    }
    let check = matches!(kind, Kind::CheckBox | Kind::RadioButton)
        .then(|| {
            let mut answer = 0usize;
            // SAFETY: BM_GETCHECK takes no pointers; `answer` is valid for the call, which gives
            // up after half a second or at once when the control's thread does not answer.
            let sent = unsafe {
                SendMessageTimeoutW(
                    control,
                    BM_GETCHECK,
                    WPARAM(0),
                    LPARAM(0),
                    SMTO_ABORTIFHUNG,
                    500,
                    Some(&mut answer),
                )
            };
            (sent.0 != 0).then_some(match answer {
                1 => Check::Checked,
                2 => Check::Indeterminate,
                _ => Check::Unchecked,
            })
        })
        .flatten();
    ControlState {
        id,
        visible: style & WS_VISIBLE != 0,
        enabled: style & WS_DISABLED == 0,
        kind,
        default,
        read_only,
        check,
    }
}

/// What can be asked of a control without the pointer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Act {
    /// Press a push button.
    Press,
    /// Put the mark in a check box or pick a radio button.
    Check,
    /// Take the mark out of a check box.
    Uncheck,
    /// Replace the text of an edit field with the value.
    SetText,
    /// Select the first option of a combo or list box that begins with the value.
    Select,
}

impl Act {
    pub fn name(self) -> &'static str {
        match self {
            Self::Press => "press",
            Self::Check => "check",
            Self::Uncheck => "uncheck",
            Self::SetText => "set_text",
            Self::Select => "select",
        }
    }

    pub fn parse(name: &str) -> Option<Self> {
        [
            Self::Press,
            Self::Check,
            Self::Uncheck,
            Self::SetText,
            Self::Select,
        ]
        .into_iter()
        .find(|act| act.name() == name)
    }
}

/// Every way an act on a control ends without being carried out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ActError {
    /// The selector, the window, the DLL or finding the control: the endings of a read.
    Window(ControlTextError),
    /// The control's own visible flag is off.
    Hidden,
    /// The control is disabled.
    Disabled,
    /// The control is of a kind, or in a state, that does not take this act.
    NotAvailable {
        kind: &'static str,
        act: &'static str,
    },
    /// The combo or list box has no option that begins with the value; its selection is as it
    /// was.
    OptionNotFound,
    /// AutoItX reported that it did not send the act.
    NotDone,
    /// The act was sent and the control, read back, does not hold what was asked for.
    NotReached,
}

impl ActError {
    /// The codes of an act besides those of a read ([`ControlTextError::CODES`]).
    pub const OWN_CODES: [&'static str; 6] = [
        "control_hidden",
        "control_disabled",
        "action_not_available",
        "option_not_found",
        "control_act_failed",
        "control_state_not_reached",
    ];

    pub fn code(&self) -> &'static str {
        match self {
            Self::Window(read) => read.code(),
            Self::Hidden => "control_hidden",
            Self::Disabled => "control_disabled",
            Self::NotAvailable { .. } => "action_not_available",
            Self::OptionNotFound => "option_not_found",
            Self::NotDone => "control_act_failed",
            Self::NotReached => "control_state_not_reached",
        }
    }

    /// Whether the control is as it was: true for every ending but [`Self::NotDone`] and
    /// [`Self::NotReached`].
    pub fn before_the_act(&self) -> bool {
        !matches!(self, Self::NotDone | Self::NotReached)
    }
}

impl std::fmt::Display for ActError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Window(read) => read.fmt(f),
            Self::Hidden => f.write_str("the control is hidden; nothing was sent"),
            Self::Disabled => f.write_str("the control is disabled; nothing was sent"),
            Self::NotAvailable { kind, act } => {
                write!(
                    f,
                    "a control of kind {kind} in this state does not take {act}; nothing was sent"
                )
            }
            Self::OptionNotFound => f.write_str(
                "no option of the control begins with the value; its selection is as it was",
            ),
            Self::NotDone => f.write_str("AutoItX did not send the act to the control"),
            Self::NotReached => f.write_str(
                "the act was sent and the control, read back, does not hold what was asked for",
            ),
        }
    }
}

impl std::error::Error for ActError {}

/// What is known right after an act was sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Acted {
    /// Whether the window still exists a moment after the act (an accept button may close it).
    pub window_open: bool,
    /// Whether anything Motus compares was different after the act: for a press, the window
    /// closed or its [`Look`] changed; for the other acts, the state asked for was read back.
    pub change_seen: bool,
    /// Whether a press was made the second way too (button messages posted to the control),
    /// because the first way left a dialog as it was.
    pub second_way: bool,
    /// Whether the control is a password field: what was set there is never shown or read.
    pub password: bool,
}

/// What Motus compares before and after a press: whether the window is enabled, its title, its
/// child windows with whether each is visible and enabled, and how many visible windows its thread has.
#[derive(Debug, PartialEq, Eq)]
struct Look {
    enabled: bool,
    title: String,
    children: Vec<(isize, bool, bool)>,
    thread_windows: usize,
}

fn look(hwnd: HWND) -> Look {
    use windows::Win32::Foundation::{LPARAM, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{
        EnumChildWindows, EnumThreadWindows, GWL_STYLE, GetWindowLongW, GetWindowTextW,
        GetWindowThreadProcessId,
    };
    use windows::core::BOOL;
    const WS_VISIBLE: u32 = 0x1000_0000;
    const WS_DISABLED: u32 = 0x0800_0000;
    let _ = WPARAM(0);
    unsafe extern "system" fn child(hwnd: HWND, found: LPARAM) -> BOOL {
        // SAFETY: `found` is the vector `look` passes and outlives the enumeration.
        let found = unsafe { &mut *(found.0 as *mut Vec<(isize, bool, bool)>) };
        // SAFETY: reads the style of a live window handle the enumeration just gave.
        let style = unsafe { GetWindowLongW(hwnd, GWL_STYLE) }.cast_unsigned();
        found.push((
            hwnd.0 as isize,
            style & WS_VISIBLE != 0,
            style & WS_DISABLED == 0,
        ));
        BOOL(1)
    }
    unsafe extern "system" fn count(hwnd: HWND, total: LPARAM) -> BOOL {
        // Only windows a person can see: a program's hidden helper windows come and go.
        // SAFETY: reads the style of a live handle; `total` is the counter `look` passes.
        unsafe {
            if GetWindowLongW(hwnd, GWL_STYLE).cast_unsigned() & WS_VISIBLE != 0 {
                *(total.0 as *mut usize) += 1;
            }
        }
        BOOL(1)
    }
    let mut children: Vec<(isize, bool, bool)> = Vec::new();
    let mut thread_windows = 0usize;
    let mut title = [0u16; 256];
    // SAFETY: the callbacks get pointers to locals that live through the calls; the title is
    // read from the window's own record, no message is sent.
    unsafe {
        let _ = EnumChildWindows(Some(hwnd), Some(child), LPARAM(&raw mut children as isize));
        let thread = GetWindowThreadProcessId(hwnd, None);
        let _ = EnumThreadWindows(
            thread,
            Some(count),
            LPARAM(&raw mut thread_windows as isize),
        );
        let length = usize::try_from(GetWindowTextW(hwnd, &mut title)).unwrap_or(0);
        let style = GetWindowLongW(hwnd, GWL_STYLE).cast_unsigned();
        Look {
            enabled: style & WS_DISABLED == 0,
            title: String::from_utf16_lossy(&title[..length.min(title.len())]),
            children,
            thread_windows,
        }
    }
}

/// The second way to press: the pointer over the control, the button down, the button up, each
/// posted to the control at its centre. Some dialogs act only on these (BUG-029).
fn press_with_button_messages(control: HWND) {
    let centre = crate::control::CLICK_CENTRE;
    let _ = crate::control::click(control, "left", 1, centre, centre);
}

/// Carries out `act` on one control of the window identified by a `windows_list` id, without
/// moving the pointer and without activating the window. The control is found and its state read
/// first: an act the control does not take in its state is refused and nothing is sent.
///
/// This changes the window. Motus calls it only from an action of its engine.
pub fn control_act(window: WindowId, selector: &str, act: Act) -> Result<Acted, ActError> {
    control_act_with(window, selector, act, None)
}

/// [`control_act`] with the value `set_text` and `select` take. After the act the control is
/// read back (the mark, the text, the selection); a password field's text is not.
pub fn control_act_with(
    window: WindowId,
    selector: &str,
    act: Act,
    value: Option<&str>,
) -> Result<Acted, ActError> {
    if selector.is_empty()
        || selector.contains('\0')
        || selector.encode_utf16().count() > MAX_SELECTOR_UNITS
    {
        return Err(ActError::Window(ControlTextError::SelectorInvalid));
    }
    let hwnd = readable_window(window).map_err(ActError::Window)?;
    // Motus's own act first (M-79, behaviours B3 and B7); AutoItX only for a press and for a
    // selector form Motus does not know.
    if let Some(acted) = crate::control::control_act(window, selector, act, value) {
        return acted;
    }
    with_library(|dll| Ok(act_on(dll, hwnd, selector, act, value))).map_err(ActError::Window)?
}

/// Presses the push button `control` of the window `hwnd` with Motus's own click (B6) and says
/// what followed: the window closed, or looks otherwise; a dialog that looks as it was is pressed
/// a second way, with the button messages. No AutoItX (M-79).
pub(crate) fn press_and_see(hwnd: HWND, control: HWND) -> Result<Acted, ActError> {
    use windows::Win32::UI::WindowsAndMessaging::GetClassNameW;
    let before = look(hwnd);
    let centre = crate::control::CLICK_CENTRE;
    if crate::control::click(control, "left", 1, centre, centre).is_err() {
        return Err(ActError::NotDone);
    }
    // The act is delivered through the window's message queue: give it a moment.
    std::thread::sleep(std::time::Duration::from_millis(200));
    // SAFETY: IsWindow only checks whether this opaque handle still names a window.
    if !unsafe { IsWindow(Some(hwnd)) }.as_bool() {
        return Ok(Acted {
            window_open: false,
            change_seen: true,
            second_way: false,
            password: false,
        });
    }
    if look(hwnd) != before {
        return Ok(Acted {
            window_open: true,
            change_seen: true,
            second_way: false,
            password: false,
        });
    }
    // A dialog that is as it was: its button did not take the click. The second way.
    let mut name = [0u16; 64];
    // SAFETY: the buffer is writable for its whole length during the call.
    let length = usize::try_from(unsafe { GetClassNameW(hwnd, &mut name) }).unwrap_or(0);
    if String::from_utf16_lossy(&name[..length.min(name.len())]) != "#32770" {
        return Ok(Acted {
            window_open: true,
            change_seen: false,
            second_way: false,
            password: false,
        });
    }
    press_with_button_messages(control);
    std::thread::sleep(std::time::Duration::from_millis(400));
    // SAFETY: as above.
    let window_open = unsafe { IsWindow(Some(hwnd)) }.as_bool();
    let change_seen = !window_open || look(hwnd) != before;
    Ok(Acted {
        window_open,
        change_seen,
        second_way: true,
        password: false,
    })
}

fn act_on(
    dll: &Library,
    hwnd: HWND,
    selector: &str,
    act: Act,
    value: Option<&str>,
) -> Result<Acted, ActError> {
    use windows::Win32::UI::WindowsAndMessaging::GetClassNameW;
    use windows::core::w;
    let incompatible = |name| ActError::Window(ControlTextError::Incompatible(name));
    let wide: Vec<u16> = OsStr::new(selector).encode_wide().chain(Some(0)).collect();
    // SAFETY: the signatures match AutoItX3_DLL.h; the strings are NUL-terminated and outlive the
    // calls; the handles are the live ones just looked up.
    unsafe {
        let get_control = dll
            .get::<unsafe extern "system" fn(HWND, PCWSTR) -> HWND>(b"AU3_ControlGetHandle\0")
            .map_err(|_| incompatible("AU3_ControlGetHandle"))?;
        let control = get_control(hwnd, PCWSTR(wide.as_ptr()));
        if control.0.is_null() {
            return Err(ActError::Window(if IsWindow(Some(hwnd)).as_bool() {
                ControlTextError::ControlNotFound
            } else {
                ControlTextError::WindowGone
            }));
        }
        let mut name = [0u16; 256];
        let length = usize::try_from(GetClassNameW(control, &mut name)).unwrap_or(0);
        let class = String::from_utf16_lossy(&name[..length.min(name.len())]);
        let state = control_state(control, &class);
        match actions_of(&state) {
            Err("hidden") => return Err(ActError::Hidden),
            Err("disabled") => return Err(ActError::Disabled),
            Ok(actions) if actions.contains(&act.name()) => {}
            Ok(_) | Err(_) => {
                return Err(ActError::NotAvailable {
                    kind: state.kind.name(),
                    act: act.name(),
                });
            }
        }
        let get_text = dll
            .get::<unsafe extern "system" fn(HWND, HWND, PWSTR, i32)>(
                b"AU3_ControlGetTextByHandle\0",
            )
            .map_err(|_| incompatible("AU3_ControlGetTextByHandle"))?;
        let set_text = dll
            .get::<unsafe extern "system" fn(HWND, HWND, PCWSTR) -> i32>(
                b"AU3_ControlSetTextByHandle\0",
            )
            .map_err(|_| incompatible("AU3_ControlSetTextByHandle"))?;
        let control_command = dll
            .get::<unsafe extern "system" fn(HWND, HWND, PCWSTR, PCWSTR, PWSTR, i32)>(
                b"AU3_ControlCommandByHandle\0",
            )
            .map_err(|_| incompatible("AU3_ControlCommandByHandle"))?;
        let get_error = dll
            .get::<unsafe extern "C" fn() -> i32>(b"AU3_error\0")
            .map_err(|_| incompatible("AU3_error"))?;
        let wanted = value.unwrap_or("");
        let wanted_wide: Vec<u16> = wanted.encode_utf16().chain(Some(0)).collect();
        let mut answer = vec![0u16; 1024];
        let size = i32::try_from(answer.len()).unwrap_or(i32::MAX);
        // One AutoItX control command; gives AutoItX's error flag (0 is done).
        let command = |name: PCWSTR, extra: PCWSTR, answer: &mut Vec<u16>| {
            answer.fill(0);
            control_command(hwnd, control, name, extra, PWSTR(answer.as_mut_ptr()), size);
            get_error()
        };
        let sent = match act {
            // A press is Motus's own from the click to the look after it (M-79 O9, B6).
            Act::Press => return press_and_see(hwnd, control),
            // An owner-drawn check box or radio button takes its mark through UI Automation:
            // it does not answer the button messages AutoItX's command uses (BUG-031).
            Act::Check | Act::Uncheck if owner_drawn_control(control) => {
                crate::uia::mark(control.0 as isize, act == Act::Check)
            }
            Act::Check => command(w!("Check"), w!(""), &mut answer) == 0,
            Act::Uncheck => command(w!("UnCheck"), w!(""), &mut answer) == 0,
            Act::SetText => set_text(hwnd, control, PCWSTR(wanted_wide.as_ptr())) == 1,
            Act::Select => {
                if command(
                    w!("SelectString"),
                    PCWSTR(wanted_wide.as_ptr()),
                    &mut answer,
                ) != 0
                {
                    return Err(ActError::OptionNotFound);
                }
                true
            }
        };
        if !sent {
            return Err(ActError::NotDone);
        }
        // The act is delivered through the window's message queue: give it a moment.
        std::thread::sleep(std::time::Duration::from_millis(200));
        if !IsWindow(Some(hwnd)).as_bool() {
            return Ok(Acted {
                window_open: false,
                change_seen: true,
                second_way: false,
                password: false,
            });
        }
        // Read the control back: what was asked for is what it now holds.
        let reached = match act {
            // Answered above, by `press_and_see`.
            Act::Press => true,
            Act::Check => control_state(control, &class).check == Some(Check::Checked),
            Act::Uncheck => control_state(control, &class).check == Some(Check::Unchecked),
            // A password field's text is never read, also not to check it.
            Act::SetText if state.kind == Kind::Password => true,
            Act::SetText => {
                let mut buffer = vec![0u16; TEXT_BUFFER_UNITS];
                let units = i32::try_from(buffer.len()).unwrap_or(i32::MAX);
                get_text(hwnd, control, PWSTR(buffer.as_mut_ptr()), units);
                let read = text_of(&buffer);
                read.text == wanted || (read.truncated && wanted.starts_with(&read.text))
            }
            // AutoItX selects the first option that begins with the text, whatever its case.
            Act::Select => {
                command(w!("GetCurrentSelection"), w!(""), &mut answer) == 0
                    && text_of(&answer)
                        .text
                        .to_lowercase()
                        .starts_with(&wanted.to_lowercase())
            }
        };
        if !reached {
            return Err(ActError::NotReached);
        }
        Ok(Acted {
            window_open: true,
            change_seen: true,
            second_way: false,
            password: state.kind == Kind::Password,
        })
    }
}

/// The role of a dialog's standard button, from the control id Windows fixes for it (`IDOK` is
/// 1, `IDCANCEL` 2, ...), whatever the language of its caption. Only inside a window of the
/// dialog class: elsewhere a program is free to give the id 1 to anything.
pub fn role_of(dialog: bool, state: &ControlState) -> Option<&'static str> {
    if !dialog || state.kind != Kind::PushButton {
        return None;
    }
    Some(match state.id {
        1 => "accept",
        2 => "cancel",
        3 => "abort",
        4 => "retry",
        5 => "ignore",
        6 => "yes",
        7 => "no",
        8 => "close",
        9 => "help",
        _ => return None,
    })
}

/// What can be done with a control in the state it is in, or why nothing can: `hidden`,
/// `disabled`, `read_only`, `already_checked` (a picked radio button), `no_action` (a label, a
/// group box, a list view, a tree view) or `unknown_kind`.
pub fn actions_of(state: &ControlState) -> Result<Vec<&'static str>, &'static str> {
    if !state.visible {
        return Err("hidden");
    }
    if !state.enabled {
        return Err("disabled");
    }
    match state.kind {
        Kind::PushButton => Ok(vec!["press"]),
        // A radio button is taken out by picking another of its group, not by an act on it.
        Kind::RadioButton if state.check == Some(Check::Checked) => Err("already_checked"),
        Kind::RadioButton => Ok(vec!["check"]),
        Kind::CheckBox => Ok(match state.check {
            Some(Check::Checked) => vec!["uncheck"],
            Some(Check::Unchecked) => vec!["check"],
            Some(Check::Indeterminate) | None => vec!["check", "uncheck"],
        }),
        Kind::Edit if state.read_only => Err("read_only"),
        Kind::Edit | Kind::Password => Ok(vec!["set_text"]),
        Kind::ComboBox | Kind::ListBox => Ok(vec!["select"]),
        Kind::GroupBox | Kind::Label | Kind::StatusBar | Kind::ListView | Kind::TreeView => {
            Err("no_action")
        }
        Kind::Other => Err("unknown_kind"),
    }
}

/// What the window says about itself, besides its controls.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WindowFacts {
    /// The window's class name.
    pub class: String,
    /// Whether it is of the system dialog class (`#32770`), where the ids of the standard
    /// buttons mean what Windows fixes for them.
    pub dialog: bool,
    /// The selector of the push button drawn as the default; `None` when there is none.
    pub default_button: Option<String>,
    /// Width and height of the client area; `None` when Windows did not say.
    pub client_size: Option<[i32; 2]>,
    /// Where the client area's top left corner is on the screen (x, y); `None` when Windows did not say.
    /// A control's `position` is counted from here.
    pub client_origin: Option<[i32; 2]>,
    pub minimized: bool,
    pub maximized: bool,
    /// What its frame allows now, in a fixed order: `minimize`, `maximize`, `restore`, `close`.
    pub frame_actions: Vec<&'static str>,
    /// The selector of the control that has the keyboard focus; `None` when no listed control
    /// has it.
    pub focus: Option<String>,
    /// The text of each part of the window's status bar; empty when it has none.
    pub status_bar: Vec<String>,
}

/// The most status bar parts read.
const MAX_STATUS_PARTS: i32 = 16;

/// What a window's frame allows, from its style bits and state alone.
pub fn frame_actions(style: u32, minimized: bool, maximized: bool) -> Vec<&'static str> {
    const WS_MAXIMIZEBOX: u32 = 0x0001_0000;
    const WS_MINIMIZEBOX: u32 = 0x0002_0000;
    const WS_SYSMENU: u32 = 0x0008_0000;
    let mut actions = Vec::new();
    if style & WS_MINIMIZEBOX != 0 && !minimized {
        actions.push("minimize");
    }
    if style & WS_MAXIMIZEBOX != 0 && !maximized {
        actions.push("maximize");
    }
    if minimized || maximized {
        actions.push("restore");
    }
    if style & WS_SYSMENU != 0 {
        actions.push("close");
    }
    actions
}

/// Reads the facts of the window. `controls` are the ones just listed, and `focus` the selector
/// of the listed control that has the keyboard focus, if one has it.
fn window_facts(
    hwnd: HWND,
    controls: &[Control],
    focus: Option<String>,
) -> Result<WindowFacts, ControlTextError> {
    use windows::Win32::UI::WindowsAndMessaging::{
        GWL_STYLE, GetClassNameW, GetClientRect, GetWindowLongW, IsIconic, IsZoomed,
    };
    // SAFETY: the Win32 calls read properties of a window handle.
    unsafe {
        let style = GetWindowLongW(hwnd, GWL_STYLE) as u32;
        let mut rect = RECT::default();
        let client_size = GetClientRect(hwnd, &mut rect)
            .is_ok()
            .then(|| [rect.right - rect.left, rect.bottom - rect.top]);
        let mut corner = windows::Win32::Foundation::POINT::default();
        let client_origin = windows::Win32::Graphics::Gdi::ClientToScreen(hwnd, &mut corner)
            .as_bool()
            .then_some([corner.x, corner.y]);
        let (minimized, maximized) = (IsIconic(hwnd).as_bool(), IsZoomed(hwnd).as_bool());
        let mut name = [0u16; 256];
        let length = usize::try_from(GetClassNameW(hwnd, &mut name)).unwrap_or(0);
        let class = String::from_utf16_lossy(&name[..length.min(name.len())]);
        let dialog = class == "#32770";
        let default_button = controls
            .iter()
            .find(|c| {
                c.state
                    .is_some_and(|s| s.default && s.kind == Kind::PushButton)
            })
            .map(|c| c.selector.clone());

        // Motus's own read, the AutoItX StatusbarGetText no longer (M-79 O13, behaviour B10).
        let mut status_bar = Vec::new();
        for part in 1..=MAX_STATUS_PARTS {
            // An error is the end of the parts, or a window with no status bar at all.
            match crate::control::statusbar_text_of(hwnd, part) {
                Ok(read) => status_bar.push(read.text),
                Err(_) => break,
            }
        }
        Ok(WindowFacts {
            class,
            dialog,
            default_button,
            client_size,
            client_origin,
            minimized,
            maximized,
            frame_actions: frame_actions(style, minimized, maximized),
            focus,
            status_bar,
        })
    }
}

/// What a list view or a tree view holds, as text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Items {
    List {
        row_count: u32,
        column_count: u32,
        /// The text of each cell, row by row; fewer rows than `row_count` when `truncated`.
        rows: Vec<Vec<String>>,
        /// The indexes of the selected rows.
        selected: Vec<u32>,
        truncated: bool,
    },
    Tree {
        /// Every node in the order a person reads the open tree, each with its place.
        nodes: Vec<TreeNode>,
        truncated: bool,
    },
}

/// One node of a tree view.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TreeNode {
    /// Its place by index from the root, as AutoItX writes it: `#0|#2` is the third child of the
    /// first root.
    pub path: String,
    pub text: String,
}

/// The most cells of a list view read, the most columns, the most nodes of a tree and how deep.
pub const MAX_LIST_CELLS: usize = 400;
pub const MAX_LIST_COLUMNS: u32 = 16;
pub const MAX_TREE_NODES: usize = 200;
pub const MAX_TREE_DEPTH: usize = 8;

/// Reads what a list view or tree view holds, with Motus's own readers (M-79 O11 and O12,
/// behaviours B8 and B9). `None` for another kind, and when a list's rows cannot be counted.
fn read_items(control: HWND, kind: Kind) -> Option<Items> {
    match kind {
        Kind::ListView => list_items(&mut |command, one, two| {
            crate::control::list_view(control, command, one, two).ok()
        }),
        Kind::TreeView => {
            // A question that failed (the window hung, another bitness, the memory read) makes the
            // whole reading `None`, never an empty or cut tree (Codex on #347).
            let mut failed = false;
            let mut ask = |command: &str, path: &str, _: &str| match crate::control::tree_view(
                control, command, path,
            ) {
                Ok(answer) => Some(answer),
                Err(_) => {
                    failed = true;
                    None
                }
            };
            let mut nodes = Vec::new();
            let mut truncated = false;
            walk_tree(&mut ask, "", 0, &mut nodes, &mut truncated);
            (!failed).then_some(Items::Tree { nodes, truncated })
        }
        _ => None,
    }
}

/// Reads what a list view holds, one question at a time through `ask` (AutoItX's
/// `ControlListView` commands, answered in decimal text).
fn list_items(ask: &mut dyn FnMut(&str, &str, &str) -> Option<String>) -> Option<Items> {
    let row_count: u32 = ask("GetItemCount", "", "")?.trim().parse().ok()?;
    let columns: u32 = ask("GetSubItemCount", "", "")
        .and_then(|n| n.trim().parse().ok())
        .unwrap_or(0);
    // A list without a header still has one text per row.
    let column_count = columns.max(1);
    let read_columns = column_count.min(MAX_LIST_COLUMNS);
    let mut truncated = read_columns < column_count;
    let mut rows = Vec::new();
    for row in 0..row_count {
        if (rows.len() + 1) * read_columns as usize > MAX_LIST_CELLS {
            truncated = true;
            break;
        }
        let cells = (0..read_columns)
            .map(|column| ask("GetText", &row.to_string(), &column.to_string()).unwrap_or_default())
            .collect();
        rows.push(cells);
    }
    let selected = ask("GetSelected", "1", "")
        .map(|list| {
            list.split('|')
                .filter_map(|n| n.trim().parse().ok())
                .collect()
        })
        .unwrap_or_default();
    Some(Items::List {
        row_count,
        column_count,
        rows,
        selected,
        truncated,
    })
}

/// Lists the children of the node at `parent` (the roots for an empty path), depth first.
fn walk_tree(
    ask: &mut dyn FnMut(&str, &str, &str) -> Option<String>,
    parent: &str,
    depth: usize,
    nodes: &mut Vec<TreeNode>,
    truncated: &mut bool,
) {
    for index in 0.. {
        let path = if parent.is_empty() {
            format!("#{index}")
        } else {
            format!("{parent}|#{index}")
        };
        if ask("Exists", &path, "").as_deref().map(str::trim) != Some("1") {
            return;
        }
        if nodes.len() == MAX_TREE_NODES {
            *truncated = true;
            return;
        }
        let text = ask("GetText", &path, "").unwrap_or_default();
        nodes.push(TreeNode {
            path: path.clone(),
            text,
        });
        if depth + 1 < MAX_TREE_DEPTH {
            walk_tree(ask, &path, depth + 1, nodes, truncated);
        } else if ask("Exists", &format!("{path}|#0"), "")
            .as_deref()
            .map(str::trim)
            == Some("1")
        {
            *truncated = true;
        }
        if *truncated {
            return;
        }
    }
}

/// The controls of a window, in the order AutoItX lists their classes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Controls {
    /// The window's own facts: size, frame, focus, status bar.
    pub window: WindowFacts,
    pub controls: Vec<Control>,
    /// The window has more controls than one listing carries ([`MAX_CONTROLS`]); the rest were
    /// not read.
    pub truncated: bool,
}

/// The most controls [`window_controls`] describes.
pub const MAX_CONTROLS: usize = 200;

/// Lists the controls of the window identified by a `windows_list` id, each with its class,
/// selector, place and text. Read-only; the window is not activated. The same checks as
/// [`control_text`] come first and end the same way.
pub fn window_controls(window: WindowId) -> Result<Controls, ControlTextError> {
    let hwnd = readable_window(window)?;
    // The focused control is taken as a handle before the controls are listed (on the CI runner a
    // read after the listing came back empty, BUG-211), and named by the listed control whose
    // handle it is, so no instance numbering is compared across two reads.
    let focused = crate::control::focused_child(hwnd);
    // Motus's own listing, the AutoItX class list, handle lookup and position no longer (M-79):
    // the descendants in the order EnumChildWindows visits them, numbered per class as ClassNN
    // counts them (B1.1, B1.5), placed in the window's client area (B4).
    let all = crate::control::children(hwnd);
    let more = all.len() > MAX_CONTROLS;
    let mut seen: std::collections::BTreeMap<String, u32> = std::collections::BTreeMap::new();
    let mut controls = Vec::with_capacity(all.len().min(MAX_CONTROLS));
    let mut focus = None;
    for (handle, class) in all.into_iter().take(MAX_CONTROLS) {
        let counted = seen.entry(class.to_ascii_lowercase()).or_insert(0);
        *counted = counted.saturating_add(1);
        let instance = *counted;
        let selector = format!("[CLASS:{class}; INSTANCE:{instance}]");
        if focused == Some(handle) {
            focus = Some(selector.clone());
        }
        let position = crate::control::placed_at(hwnd, handle)
            .and_then(|[x, y, w, h]| Some([x, y, x.checked_add(w)?, y.checked_add(h)?]));
        let state = control_state(handle, &class);
        // What a password field holds is never read.
        let text = if state.kind == Kind::Password {
            Ok(ControlText {
                text: String::new(),
                truncated: false,
            })
        } else {
            crate::control::read_text(handle)
        };
        let items = read_items(handle, state.kind);
        controls.push(Control {
            class,
            instance,
            selector,
            position,
            state: Some(state),
            text,
            items,
        });
    }
    let window = window_facts(hwnd, &controls, focus)?;
    Ok(Controls {
        window,
        controls,
        truncated: more,
    })
}

/// The checks every read makes before the DLL is touched: the window exists, answers, and is
/// not above this process.
pub(crate) fn readable_window(window: WindowId) -> Result<HWND, ControlTextError> {
    let hwnd = HWND(window.0 as isize as *mut core::ffi::c_void);
    // SAFETY: IsWindow only checks whether this opaque handle currently names a window.
    if !unsafe { IsWindow(Some(hwnd)) }.as_bool() {
        return Err(ControlTextError::WindowGone);
    }
    // SAFETY: IsHungAppWindow only reads the state Windows keeps for the window's thread.
    if unsafe { IsHungAppWindow(hwnd) }.as_bool() {
        return Err(ControlTextError::WindowNotResponding);
    }
    if window_is_elevated(window) {
        return Err(ControlTextError::ElevatedWindow);
    }
    Ok(hwnd)
}

/// Runs `work` with the AutoItX library, loading and checking it on the first call.
fn with_library<T>(
    work: impl FnOnce(&Library) -> Result<T, ControlTextError>,
) -> Result<T, ControlTextError> {
    let mutex = LIBRARY.get_or_init(|| Mutex::new(None));
    // A panic while the lock was held leaves either no library or a fully initialized one, so
    // the value is usable either way.
    let mut library = mutex.lock().unwrap_or_else(PoisonError::into_inner);
    if library.is_none() {
        let path = library_file()?;
        verify_dll(&path)?;
        // SAFETY: the path is canonicalized and absolute. The library remains held in the
        // process-wide mutex for every call, so resolved function pointers cannot outlive it.
        let loaded = unsafe { Library::new(path) }
            .map_err(|error| ControlTextError::LoadFailed(error.to_string()))?;
        // SAFETY: the symbol name and signature match the AutoItX3 DLL header.
        let init = unsafe {
            loaded
                .get::<unsafe extern "system" fn()>(b"AU3_Init\0")
                .map_err(|_| ControlTextError::Incompatible("AU3_Init"))?
        };
        // SAFETY: AU3_Init takes no arguments and initializes AutoItX's process state.
        unsafe { init() };
        *library = Some(loaded);
    }
    match library.as_ref() {
        Some(dll) => work(dll),
        // Unreachable: the branch above either returned or stored the library.
        None => Err(ControlTextError::LoadFailed(
            "the library was not kept".into(),
        )),
    }
}

/// Reads one control's text. `selector` is already checked.
fn read_control(
    dll: &Library,
    hwnd: HWND,
    selector: &str,
) -> Result<ControlText, ControlTextError> {
    let selector: Vec<u16> = OsStr::new(selector).encode_wide().chain(Some(0)).collect();
    // SAFETY: both function signatures match AutoItX3_DLL.h. HWND is the live opaque id supplied
    // by windows_list, the selector is NUL-terminated, and the output buffer stays writable and
    // valid for the duration of the call.
    unsafe {
        let get_control = dll
            .get::<unsafe extern "system" fn(HWND, PCWSTR) -> HWND>(b"AU3_ControlGetHandle\0")
            .map_err(|_| ControlTextError::Incompatible("AU3_ControlGetHandle"))?;
        let get_text = dll
            .get::<unsafe extern "system" fn(HWND, HWND, PWSTR, i32)>(
                b"AU3_ControlGetTextByHandle\0",
            )
            .map_err(|_| ControlTextError::Incompatible("AU3_ControlGetTextByHandle"))?;
        let get_error = dll
            .get::<unsafe extern "C" fn() -> i32>(b"AU3_error\0")
            .map_err(|_| ControlTextError::Incompatible("AU3_error"))?;

        let control = get_control(hwnd, PCWSTR(selector.as_ptr()));
        if control.0.is_null() {
            // The window may have closed between the check and the call.
            return Err(if IsWindow(Some(hwnd)).as_bool() {
                ControlTextError::ControlNotFound
            } else {
                ControlTextError::WindowGone
            });
        }

        let mut buffer = vec![0u16; TEXT_BUFFER_UNITS];
        get_text(
            hwnd,
            control,
            PWSTR(buffer.as_mut_ptr()),
            i32::try_from(buffer.len()).unwrap_or(i32::MAX),
        );
        let error = get_error();
        if error != 0 {
            return Err(if IsWindow(Some(hwnd)).as_bool() {
                ControlTextError::ControlUnreadable(error)
            } else {
                ControlTextError::WindowGone
            });
        }
        Ok(text_of(&buffer))
    }
}

/// The text AutoItX left in `buffer`. A buffer with no room left after the text (or with no NUL
/// at all) means the control held more than one read carries.
fn text_of(buffer: &[u16]) -> ControlText {
    let length = buffer
        .iter()
        .position(|unit| *unit == 0)
        .unwrap_or(buffer.len());
    ControlText {
        text: String::from_utf16_lossy(&buffer[..length]),
        truncated: length + 1 >= buffer.len(),
    }
}

/// Whether the window's process runs above this one (or cannot be inspected): fail closed, as
/// the input gate does.
fn window_is_elevated(window: WindowId) -> bool {
    let Some(pid) = crate::window::owner_pid(window) else {
        return true;
    };
    match (
        crate::session::integrity_of_pid(pid),
        crate::session::own_integrity(),
    ) {
        (Ok(theirs), Ok(mine)) => theirs > mine,
        _ => true,
    }
}

/// The name of the library for this build of Motus.
const SHIPPED_NAME: &str = if cfg!(target_pointer_width = "64") {
    "AutoItX3_x64.dll"
} else {
    "AutoItX3.dll"
};

/// The AutoItX library Motus would load here: the copy `MOTUS_AUTOITX_DLL` names, otherwise the
/// one beside the running program, where it ships. Not loaded and not checked yet.
///
/// # Errors
/// Each way of not finding it has its own error.
pub fn library_file() -> Result<PathBuf, ControlTextError> {
    let beside = std::env::current_exe()
        .ok()
        .and_then(|program| program.parent().map(Path::to_path_buf));
    match dll_path(std::env::var_os("MOTUS_AUTOITX_DLL"), beside.as_deref()) {
        // Nothing named and nothing beside the program: the copy this program carries.
        Err(ControlTextError::NotConfigured) => match std::env::var_os("LOCALAPPDATA") {
            Some(local) => carried(&PathBuf::from(local).join("motus").join("autoitx")),
            None => Err(ControlTextError::NotConfigured),
        },
        other => other,
    }
}

/// The library as this program carries it (vendor/autoitx): the pinned 64-bit build.
#[cfg(target_pointer_width = "64")]
const CARRIED: Option<&[u8]> = Some(include_bytes!(
    "../../../../vendor/autoitx/AutoItX3_x64.dll"
));
/// A 32-bit Motus carries none.
#[cfg(not(target_pointer_width = "64"))]
const CARRIED: Option<&[u8]> = None;

/// Writes the carried library under `folder`, in a folder named after its hash, unless the same
/// bytes are already there, and says where it is.
fn carried(folder: &Path) -> Result<PathBuf, ControlTextError> {
    let bytes = CARRIED.ok_or(ControlTextError::NotConfigured)?;
    let folder = folder.join(&X64_DLL_SHA256[..16]);
    let file = folder.join(SHIPPED_NAME);
    let missing = |error: std::io::Error| {
        ControlTextError::DllMissing(format!("{}: {error}", file.display()))
    };
    if std::fs::read(&file).map_or(true, |there| there != bytes) {
        std::fs::create_dir_all(&folder).map_err(missing)?;
        std::fs::write(&file, bytes).map_err(missing)?;
    }
    file.canonicalize().map_err(missing)
}

/// The DLL to load. `configured` is the value of `MOTUS_AUTOITX_DLL`; `beside` is the folder of
/// the running program, where the library ships.
fn dll_path(
    configured: Option<OsString>,
    beside: Option<&Path>,
) -> Result<PathBuf, ControlTextError> {
    let Some(configured) = configured.filter(|value| !value.is_empty()) else {
        // Nothing was named: the copy that travels with Motus.
        let shipped = beside
            .map(|folder| folder.join(SHIPPED_NAME))
            .filter(|file| file.is_file());
        return shipped
            .ok_or(ControlTextError::NotConfigured)?
            .canonicalize()
            .map_err(|error| ControlTextError::DllMissing(error.to_string()));
    };
    let path = PathBuf::from(configured);
    if !path.is_absolute() {
        return Err(ControlTextError::Misconfigured(
            "must be an absolute path".into(),
        ));
    }
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or_default();
    if !name.eq_ignore_ascii_case("AutoItX3.dll") && !name.eq_ignore_ascii_case("AutoItX3_x64.dll")
    {
        return Err(ControlTextError::Misconfigured(
            "must name AutoItX3.dll or AutoItX3_x64.dll".into(),
        ));
    }
    path.canonicalize()
        .map_err(|error| ControlTextError::DllMissing(error.to_string()))
}

fn verify_dll(path: &Path) -> Result<(), ControlTextError> {
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or_default();
    let expected = if name.eq_ignore_ascii_case("AutoItX3_x64.dll") {
        X64_DLL_SHA256
    } else {
        X86_DLL_SHA256
    };
    let bytes =
        std::fs::read(path).map_err(|error| ControlTextError::DllMissing(error.to_string()))?;
    let actual = format!("{:x}", Sha256::digest(bytes));
    if actual != expected {
        return Err(ControlTextError::DllUntrusted { expected, actual });
    }
    Ok(())
}

/// Real Win32 controls for the live tests of this crate and of the crates above it. Hidden:
/// nothing is shown and no input is sent.
#[doc(hidden)]
pub mod test_support {
    use std::sync::mpsc;
    use std::thread::JoinHandle;

    use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
    use windows::Win32::System::Threading::GetCurrentThreadId;
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefDlgProcW, DefWindowProcW, DestroyWindow, DispatchMessageW,
        GWLP_WNDPROC, GetMessageW, HMENU, MSG, PostThreadMessageW, SendMessageW, SetWindowLongPtrW,
        WINDOW_EX_STYLE, WINDOW_STYLE, WM_QUIT, WS_POPUP,
    };
    use windows::core::{PCWSTR, w};

    const WS_CHILD: u32 = 0x4000_0000;
    const WS_VISIBLE: u32 = 0x1000_0000;
    const WS_DISABLED: u32 = 0x0800_0000;
    const ES_PASSWORD: u32 = 0x0020;
    const ES_READONLY: u32 = 0x0800;
    const BS_DEFPUSHBUTTON: u32 = 0x0001;
    const BS_AUTOCHECKBOX: u32 = 0x0003;
    const BM_SETCHECK: u32 = 0x00F1;

    /// One child control of a fixture window.
    struct Child {
        class: &'static str,
        text: String,
        /// Style bits besides `WS_CHILD`.
        style: u32,
        id: i32,
        /// Left, top, width, height in the window's client area.
        place: [i32; 4],
        checked: bool,
    }

    /// A hidden top-level window with child controls. Its own thread makes it and answers its
    /// messages, as a real program's does, so it can be read from any thread for as long as this
    /// value lives; without that the window stops answering and Windows marks it as not
    /// responding after about 5 seconds.
    pub struct Window {
        window: i64,
        thread_id: u32,
        thread: Option<JoinHandle<()>>,
    }

    /// A window with one read-only `Edit` holding a text, at the client origin, 300 by 30.
    pub struct EditControl(Window);

    impl EditControl {
        pub fn new(text: &str) -> Result<Self, String> {
            Window::with(vec![Child {
                class: "EDIT",
                text: text.to_owned(),
                style: ES_READONLY,
                id: 0,
                place: [0, 0, 300, 30],
                checked: false,
            }])
            .map(Self)
        }

        /// The id `windows_list` would give for the fixture window.
        pub fn window_id(&self) -> i64 {
            self.0.window_id()
        }

        /// Shows the window, as [`Window::show`] does.
        pub fn show(&self) -> Result<(), String> {
            self.0.show()
        }
    }

    impl Window {
        /// A window of the system dialog class (`#32770`), in this order: an edit (id 100, text "name"), a
        /// checked check box (id 101, "Remember"), a password edit (id 102, text "secret"), the
        /// default push button OK (id 1) and a disabled push button Cancel (id 2). Every control
        /// has its own visible flag set.
        pub fn dialog() -> Result<Self, String> {
            let child = |class, text: &str, style, id, top, checked| Child {
                class,
                text: text.to_owned(),
                style: style | WS_VISIBLE,
                id,
                place: [10, top, 200, 24],
                checked,
            };
            Self::styled(
                WS_POPUP,
                true,
                vec![
                    child("EDIT", "name", 0, 100, 10, false),
                    child("BUTTON", "Remember", BS_AUTOCHECKBOX, 101, 40, true),
                    child("EDIT", "secret", ES_PASSWORD, 102, 70, false),
                    child("BUTTON", "OK", BS_DEFPUSHBUTTON, 1, 100, false),
                    child("BUTTON", "Cancel", WS_DISABLED, 2, 130, false),
                ],
            )
        }

        /// A window of the dialog class to act on, in this order: an edit (id 100, text "old"),
        /// an unchecked check box (id 101, "Agree"), a drop-down list (id 102) with the options
        /// Red, Green, Blue and none selected, and a password edit (id 103, text "pw").
        pub fn form() -> Result<Self, String> {
            const CBS_DROPDOWNLIST: u32 = 0x0003;
            let child = |class, text: &str, style, id, top, height| Child {
                class,
                text: text.to_owned(),
                style: style | WS_VISIBLE,
                id,
                place: [10, top, 200, height],
                checked: false,
            };
            Self::styled(
                WS_POPUP,
                true,
                vec![
                    child("EDIT", "old", 0, 100, 10, 24),
                    child("BUTTON", "Agree", BS_AUTOCHECKBOX, 101, 40, 24),
                    // A combo box's options, separated by `|`.
                    child("COMBOBOX", "Red|Green|Blue", CBS_DROPDOWNLIST, 102, 70, 120),
                    child("EDIT", "pw", ES_PASSWORD, 103, 100, 24),
                ],
            )
        }

        /// A window of the dialog class with two edits: id 104 (text "alpha") and id 105 (empty),
        /// as the two edits of the observation fixture F1.
        pub fn edits() -> Result<Self, String> {
            let child = |text: &str, id, top| Child {
                class: "EDIT",
                text: text.to_owned(),
                style: WS_VISIBLE,
                id,
                place: [20, top, 100, 30],
                checked: false,
            };
            Self::styled(
                WS_POPUP,
                true,
                vec![child("alpha", 104, 80), child("", 105, 120)],
            )
        }

        /// Gives the focus to the child with this control id, from the window's own thread.
        /// Nothing is activated and no input is sent.
        pub fn focus(&self, id: i32) {
            let hwnd = HWND(self.window as isize as *mut core::ffi::c_void);
            // SAFETY: a synchronous send to a window of this process, whose thread answers it.
            unsafe {
                SendMessageW(
                    hwnd,
                    WM_FOCUS_CHILD,
                    Some(WPARAM(usize::try_from(id).unwrap_or(0))),
                    None,
                );
            }
        }

        /// A window with a list view in report mode (id 100: columns Name and Size, rows
        /// a.txt / 1 KB and b.txt / 2 KB) and a tree view (id 101: Root with Child A and
        /// Child B, then Other).
        pub fn lists() -> Result<Self, String> {
            const LVS_REPORT: u32 = 0x0001;
            // The common controls' classes exist once their library is loaded.
            // SAFETY: loads a system library by name; it stays loaded for the process.
            unsafe {
                windows::Win32::System::LibraryLoader::LoadLibraryW(w!("comctl32.dll"))
                    .map_err(|error| format!("load comctl32: {error}"))?;
            }
            let child = |class, style, id, top| Child {
                class,
                text: String::new(),
                style: style | WS_VISIBLE,
                id,
                place: [10, top, 280, 90],
                checked: false,
            };
            Self::styled(
                WS_POPUP,
                true,
                vec![
                    child("SysListView32", LVS_REPORT, 100, 10),
                    child("SysTreeView32", 0, 101, 110),
                ],
            )
        }

        /// An empty window with a caption, a system menu and a minimize box, and no
        /// maximize box. Hidden like the others.
        pub fn framed() -> Result<Self, String> {
            const WS_CAPTION_SYSMENU_MINIMIZEBOX: u32 = 0x00C0_0000 | 0x0008_0000 | 0x0002_0000;
            Self::styled(
                WINDOW_STYLE(WS_CAPTION_SYSMENU_MINIMIZEBOX),
                false,
                Vec::new(),
            )
        }

        /// A window with a status bar (id 100) whose parts hold `parts`, in order, as the
        /// observation fixture's bar (one, two, three).
        pub fn status_bar(parts: &[&str]) -> Result<Self, String> {
            const SB_SETPARTS: u32 = 0x0400 + 4;
            const SB_SETTEXTW: u32 = 0x0400 + 11;
            // SAFETY: loads a system library by name; it stays loaded for the process.
            unsafe {
                windows::Win32::System::LibraryLoader::LoadLibraryW(w!("comctl32.dll"))
                    .map_err(|error| format!("load comctl32: {error}"))?;
            }
            let fixture = Self::styled(
                WS_POPUP,
                true,
                vec![Child {
                    class: "msctls_statusbar32",
                    text: String::new(),
                    style: WS_VISIBLE,
                    id: 100,
                    place: [0, 0, 0, 0],
                    checked: false,
                }],
            )?;
            let parent = HWND(fixture.window as isize as *mut core::ffi::c_void);
            // SAFETY: a window of this process; a missing id gives an error.
            let bar =
                unsafe { windows::Win32::UI::WindowsAndMessaging::GetDlgItem(Some(parent), 100) }
                    .map_err(|error| format!("the status bar: {error}"))?;
            let edges: Vec<i32> = (1..=parts.len())
                .map(|n| i32::try_from(n * 80).unwrap_or(i32::MAX))
                .collect();
            // SAFETY: synchronous sends to a window of this process; the array and the texts are
            // NUL-terminated or sized, and outlive each call.
            unsafe {
                SendMessageW(
                    bar,
                    SB_SETPARTS,
                    Some(WPARAM(edges.len())),
                    Some(LPARAM(edges.as_ptr() as isize)),
                );
                for (index, text) in parts.iter().enumerate() {
                    let text = wide(text);
                    SendMessageW(
                        bar,
                        SB_SETTEXTW,
                        Some(WPARAM(index)),
                        Some(LPARAM(text.as_ptr() as isize)),
                    );
                }
            }
            Ok(fixture)
        }

        /// Minimises the window without activating anything.
        pub fn minimize(&self) {
            use windows::Win32::UI::WindowsAndMessaging::{SW_SHOWMINNOACTIVE, ShowWindow};
            let hwnd = HWND(self.window as isize as *mut core::ffi::c_void);
            // SAFETY: a window of this process; its own thread answers.
            let _ = unsafe { ShowWindow(hwnd, SW_SHOWMINNOACTIVE) };
        }

        fn with(children: Vec<Child>) -> Result<Self, String> {
            Self::styled(WS_POPUP, false, children)
        }

        fn styled(style: WINDOW_STYLE, dialog: bool, children: Vec<Child>) -> Result<Self, String> {
            let (ready, made) = mpsc::channel::<Result<(i64, u32), String>>();
            let thread = std::thread::Builder::new()
                .name("motus-autoitx-fixture".into())
                .spawn(move || own_window(style, dialog, &children, &ready))
                .map_err(|error| format!("start the fixture thread: {error}"))?;
            match made.recv() {
                Ok(Ok((window, thread_id))) => Ok(Self {
                    window,
                    thread_id,
                    thread: Some(thread),
                }),
                Ok(Err(why)) => Err(why),
                Err(_) => Err("the fixture thread ended before it made the window".into()),
            }
        }

        /// The id `windows_list` would give for the fixture window.
        pub fn window_id(&self) -> i64 {
            self.window
        }

        /// Shows the window without giving it the focus. UI Automation lists nothing under a
        /// hidden window; AutoItX reads it either way.
        ///
        /// Returns a description of the window's state when it is still not visible afterwards
        /// (seen in the test VM, run s9), so a test fails with the cause in its message.
        pub fn show(&self) -> Result<(), String> {
            use windows::Win32::UI::WindowsAndMessaging::{
                GWL_STYLE, GetWindowLongPtrW, IsIconic, IsWindowVisible, SW_SHOWNOACTIVATE,
                SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SWP_SHOWWINDOW, SetWindowPos,
                ShowWindow,
            };
            let hwnd = HWND(self.window as isize as *mut core::ffi::c_void);
            // SAFETY: shows a window of this process and reads its state; its own thread answers
            // the messages.
            unsafe {
                let first = ShowWindow(hwnd, SW_SHOWNOACTIVATE).as_bool();
                let mut second = String::from("not needed");
                if !IsWindowVisible(hwnd).as_bool() {
                    // The first ShowWindow of a process can be overridden by how it was started.
                    let flags =
                        SWP_SHOWWINDOW | SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER;
                    second = format!("{:?}", SetWindowPos(hwnd, None, 0, 0, 0, 0, flags));
                }
                if IsWindowVisible(hwnd).as_bool() {
                    return Ok(());
                }
                Err(format!(
                    "still not visible: ShowWindow said was_visible={first}, SetWindowPos {second},                      style {:#x}, iconic {}",
                    GetWindowLongPtrW(hwnd, GWL_STYLE),
                    IsIconic(hwnd).as_bool()
                ))
            }
        }

        /// The control ids whose click this window has received so far, in order.
        pub fn presses(&self) -> Vec<i32> {
            let presses = PRESSES
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            presses
                .iter()
                .filter(|(window, _)| *window as i64 == self.window)
                .map(|(_, id)| *id)
                .collect()
        }
    }

    /// The clicks each fixture window received from its controls: (window, control id).
    static PRESSES: std::sync::Mutex<Vec<(isize, i32)>> = std::sync::Mutex::new(Vec::new());

    /// Notes a button's click notification (`WM_COMMAND` with `BN_CLICKED`) before the window's
    /// own procedure sees it.
    fn note_press(hwnd: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) {
        const WM_COMMAND: u32 = 0x0111;
        // The high word of wparam is the notification (0 is BN_CLICKED), the low word the id.
        if message == WM_COMMAND && lparam.0 != 0 && (wparam.0 >> 16) & 0xFFFF == 0 {
            let id = (wparam.0 & 0xFFFF) as i32;
            let mut presses = PRESSES
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            presses.push((hwnd.0 as isize, id));
            // As a real button does, the click shows: the title counts the clicks.
            let title: Vec<u16> = format!("pressed {}\0", presses.len())
                .encode_utf16()
                .collect();
            // SAFETY: the text is NUL-terminated and outlives the call; the window is this thread's.
            let _ = unsafe {
                windows::Win32::UI::WindowsAndMessaging::SetWindowTextW(
                    hwnd,
                    PCWSTR(title.as_ptr()),
                )
            };
        }
    }

    /// Private message: the window's own thread gives the focus to the child whose id is wparam
    /// (`SetFocus` works only from the thread of the window).
    const WM_FOCUS_CHILD: u32 = 0x8001;

    /// Answers [`WM_FOCUS_CHILD`]; true when the message was that one.
    fn focus_child(hwnd: HWND, message: u32, w: WPARAM) -> bool {
        if message != WM_FOCUS_CHILD {
            return false;
        }
        // SAFETY: runs on the thread that owns the window and its children.
        unsafe {
            if let Ok(child) = windows::Win32::UI::WindowsAndMessaging::GetDlgItem(
                Some(hwnd),
                i32::try_from(w.0).unwrap_or(0),
            ) {
                let _ = windows::Win32::UI::Input::KeyboardAndMouse::SetFocus(Some(child));
            }
        }
        true
    }

    unsafe extern "system" fn dialog_proc(
        hwnd: HWND,
        message: u32,
        w: WPARAM,
        l: LPARAM,
    ) -> LRESULT {
        if focus_child(hwnd, message, w) {
            return LRESULT(1);
        }
        note_press(hwnd, message, w, l);
        // SAFETY: the default procedure of the dialog class, with the arguments as received.
        unsafe { DefDlgProcW(hwnd, message, w, l) }
    }

    unsafe extern "system" fn plain_proc(
        hwnd: HWND,
        message: u32,
        w: WPARAM,
        l: LPARAM,
    ) -> LRESULT {
        if focus_child(hwnd, message, w) {
            return LRESULT(1);
        }
        note_press(hwnd, message, w, l);
        // SAFETY: the default window procedure, with the arguments as received.
        unsafe { DefWindowProcW(hwnd, message, w, l) }
    }

    /// Two columns (Name, Size) and two rows in a list view made in report mode.
    unsafe fn fill_list(list: HWND) {
        #[repr(C)]
        struct Column {
            mask: u32,
            fmt: i32,
            cx: i32,
            text: *mut u16,
            text_max: i32,
            sub_item: i32,
            image: i32,
            order: i32,
            cx_min: i32,
            cx_default: i32,
            cx_ideal: i32,
        }
        #[repr(C)]
        struct Item {
            mask: u32,
            item: i32,
            sub_item: i32,
            state: u32,
            state_mask: u32,
            text: *mut u16,
            text_max: i32,
            image: i32,
            lparam: isize,
            indent: i32,
            group_id: i32,
            columns: u32,
            pu_columns: *mut u32,
            col_fmt: *mut i32,
            group: i32,
        }
        const LVM_INSERTCOLUMNW: u32 = 0x1061;
        const LVM_INSERTITEMW: u32 = 0x104D;
        const LVM_SETITEMTEXTW: u32 = 0x1074;
        // SAFETY: the structures have the layout of LVCOLUMNW and LVITEMW; the texts outlive the
        // synchronous sends, on the thread that owns the list.
        unsafe {
            for (index, name) in ["Name", "Size"].into_iter().enumerate() {
                let mut name = wide(name);
                let mut column: Column = std::mem::zeroed();
                column.mask = 0x2 | 0x4; // width and text
                column.cx = 90;
                column.text = name.as_mut_ptr();
                let column = LPARAM(&raw const column as isize);
                SendMessageW(list, LVM_INSERTCOLUMNW, Some(WPARAM(index)), Some(column));
            }
            for (row, cells) in [["a.txt", "1 KB"], ["b.txt", "2 KB"]]
                .into_iter()
                .enumerate()
            {
                for (sub_item, cell) in cells.into_iter().enumerate() {
                    let mut cell = wide(cell);
                    let mut item: Item = std::mem::zeroed();
                    item.mask = 0x1; // text
                    item.item = row as i32;
                    item.sub_item = sub_item as i32;
                    item.text = cell.as_mut_ptr();
                    let item = LPARAM(&raw const item as isize);
                    if sub_item == 0 {
                        SendMessageW(list, LVM_INSERTITEMW, Some(WPARAM(0)), Some(item));
                    } else {
                        SendMessageW(list, LVM_SETITEMTEXTW, Some(WPARAM(row)), Some(item));
                    }
                }
            }
        }
    }

    /// Root (with Child A and Child B) and Other in a tree view.
    unsafe fn fill_tree(tree: HWND) {
        #[repr(C)]
        struct Item {
            mask: u32,
            h_item: isize,
            state: u32,
            state_mask: u32,
            text: *mut u16,
            text_max: i32,
            image: i32,
            selected_image: i32,
            children: i32,
            lparam: isize,
        }
        #[repr(C)]
        struct Insert {
            parent: isize,
            after: isize,
            item: Item,
            // The room the larger variant of the item (TVITEMEXW) takes.
            rest: [usize; 6],
        }
        const TVM_INSERTITEMW: u32 = 0x1132;
        const TVI_ROOT: isize = -0x10000;
        const TVI_LAST: isize = -0xFFFE;
        let add = |parent: isize, text: &str| -> isize {
            let mut text = wide(text);
            // SAFETY: the structure has the layout of TVINSERTSTRUCTW; the text outlives the
            // synchronous send, on the thread that owns the tree.
            unsafe {
                let mut insert: Insert = std::mem::zeroed();
                insert.parent = parent;
                insert.after = TVI_LAST;
                insert.item.mask = 0x1; // text
                insert.item.text = text.as_mut_ptr();
                let insert = LPARAM(&raw const insert as isize);
                SendMessageW(tree, TVM_INSERTITEMW, Some(WPARAM(0)), Some(insert)).0
            }
        };
        let root = add(TVI_ROOT, "Root");
        add(root, "Child A");
        add(root, "Child B");
        add(TVI_ROOT, "Other");
    }

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain(Some(0)).collect()
    }

    /// Makes the window and its children, says so, and answers messages until told to quit.
    fn own_window(
        style: WINDOW_STYLE,
        dialog: bool,
        children: &[Child],
        ready: &mpsc::Sender<Result<(i64, u32), String>>,
    ) {
        // SAFETY: the class names are system classes, the strings are NUL-terminated and outlive
        // the calls, and every handle is used on the thread that created it.
        unsafe {
            let parent = match CreateWindowExW(
                WINDOW_EX_STYLE(0),
                // `#32770` is the class every system dialog has.
                if dialog { w!("#32770") } else { w!("STATIC") },
                w!("Motus AutoItX fixture"),
                style,
                0,
                0,
                320,
                220,
                None,
                None,
                None,
                None,
            ) {
                Ok(parent) => parent,
                Err(error) => {
                    let _ = ready.send(Err(format!("create the fixture window: {error}")));
                    return;
                }
            };
            // The window notes the clicks its controls report, then behaves as its class does.
            let procedure: unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT =
                if dialog { dialog_proc } else { plain_proc };
            SetWindowLongPtrW(parent, GWLP_WNDPROC, procedure as usize as isize);
            for child in children {
                let (class, text) = (wide(child.class), wide(&child.text));
                let [left, top, width, height] = child.place;
                // A child window's menu parameter is its control id.
                let id = HMENU(child.id as isize as *mut core::ffi::c_void);
                match CreateWindowExW(
                    WINDOW_EX_STYLE(0),
                    PCWSTR(class.as_ptr()),
                    PCWSTR(text.as_ptr()),
                    WINDOW_STYLE(WS_CHILD | child.style),
                    left,
                    top,
                    width,
                    height,
                    Some(parent),
                    (child.id != 0).then_some(id),
                    None,
                    None,
                ) {
                    Ok(made) if child.class == "SysListView32" => fill_list(made),
                    Ok(made) if child.class == "SysTreeView32" => fill_tree(made),
                    Ok(made) if child.class == "COMBOBOX" => {
                        const CB_ADDSTRING: u32 = 0x0143;
                        for option in child.text.split('|') {
                            let option = wide(option);
                            let text = LPARAM(option.as_ptr() as isize);
                            SendMessageW(made, CB_ADDSTRING, Some(WPARAM(0)), Some(text));
                        }
                    }
                    Ok(made) if child.checked => {
                        SendMessageW(made, BM_SETCHECK, Some(WPARAM(1)), Some(LPARAM(0)));
                    }
                    Ok(_) => {}
                    Err(error) => {
                        let _ = DestroyWindow(parent);
                        let _ = ready.send(Err(format!("create a {} child: {error}", child.class)));
                        return;
                    }
                }
            }
            let _ = ready.send(Ok((parent.0 as isize as i64, GetCurrentThreadId())));
            let mut message = MSG::default();
            // 0 is WM_QUIT and -1 an error: both end the loop.
            while GetMessageW(&mut message, None, 0, 0).0 > 0 {
                DispatchMessageW(&message);
            }
            // Destroying the parent destroys its children with it.
            let _ = DestroyWindow(parent);
        }
    }

    impl Drop for Window {
        fn drop(&mut self) {
            // SAFETY: posts a message to the fixture's own thread, which is alive until joined.
            unsafe {
                let _ = PostThreadMessageW(self.thread_id, WM_QUIT, WPARAM(0), LPARAM(0));
            }
            if let Some(thread) = self.thread.take() {
                let _ = thread.join();
            }
        }
    }
}

#[cfg(test)]
mod observe;

#[cfg(test)]
mod tests {
    use super::test_support::EditControl;
    use super::*;

    /// M-79: a window is listed, its texts read and its lists and trees read with no AutoItX DLL
    /// on the machine (tests run without it): the same lists fixture the DLL test reads.
    #[test]
    #[cfg_attr(
        motus_ci,
        ignore = "desktop: opens windows and acts on them; the GitHub gate builds with --cfg motus_ci and leaves it to the Windows test VM"
    )]
    fn a_window_is_listed_and_read_without_the_dll() {
        let fixture = test_support::Window::lists().expect("the lists fixture");
        let read = window_controls(WindowId(fixture.window_id())).expect("listed without the DLL");
        let list = read
            .controls
            .iter()
            .find(|c| c.class == "SysListView32")
            .expect("the list view is listed");
        assert_eq!(list.selector, "[CLASS:SysListView32; INSTANCE:1]");
        assert!(list.position.is_some(), "placed");
        match &list.items {
            Some(Items::List {
                row_count,
                column_count,
                rows,
                ..
            }) => {
                assert_eq!((*row_count, *column_count), (2, 2));
                assert_eq!(rows[1][0], "b.txt");
            }
            other => panic!("the list's items: {other:?}"),
        }
        let tree = read
            .controls
            .iter()
            .find(|c| c.class == "SysTreeView32")
            .expect("the tree view is listed");
        match &tree.items {
            Some(Items::Tree { nodes, truncated }) => {
                let texts: Vec<&str> = nodes.iter().map(|n| n.text.as_str()).collect();
                assert_eq!(texts, ["Root", "Child A", "Child B", "Other"]);
                assert!(!truncated);
            }
            other => panic!("the tree's items: {other:?}"),
        }
        assert!(!read.truncated);
    }

    /// M-79: a control's text is read, and a check box acted on, with no AutoItX DLL.
    #[test]
    #[cfg_attr(
        motus_ci,
        ignore = "desktop: opens windows and acts on them; the GitHub gate builds with --cfg motus_ci and leaves it to the Windows test VM"
    )]
    fn a_text_is_read_and_a_box_checked_without_the_dll() {
        let form = test_support::Window::form().expect("the form fixture");
        let read = |selector| control_text(WindowId(form.window_id()), selector).map(|t| t.text);
        assert_eq!(read("[CLASS:Edit; INSTANCE:1]"), Ok("old".to_owned()));
        // A password field is never read, by this route either (Codex on #348).
        assert_eq!(read("[CLASS:Edit; INSTANCE:2]"), Ok(String::new()));
        let listed = window_controls(WindowId(form.window_id())).expect("listed");
        if let Some(check) = listed
            .controls
            .iter()
            .find(|c| c.state.is_some_and(|s| s.kind == Kind::CheckBox))
        {
            let acted = control_act(WindowId(form.window_id()), &check.selector, Act::Check);
            assert!(acted.is_ok(), "{acted:?}");
        }
    }

    #[test]
    fn a_bad_selector_is_refused_before_anything_else_is_looked_at() {
        for bad in [
            "",
            "Edit\0; INSTANCE:1",
            &"x".repeat(MAX_SELECTOR_UNITS + 1),
        ] {
            assert_eq!(
                control_text(WindowId(0), bad),
                Err(ControlTextError::SelectorInvalid)
            );
        }
    }

    #[test]
    fn a_window_id_that_names_no_window_is_window_gone_without_the_dll() {
        assert_eq!(
            control_text(WindowId(0), "Edit1"),
            Err(ControlTextError::WindowGone)
        );
        let closed = {
            let fixture = EditControl::new("soon gone").expect("create hidden Edit fixture");
            fixture.window_id()
        };
        assert_eq!(
            control_text(WindowId(closed), "Edit1"),
            Err(ControlTextError::WindowGone)
        );
    }

    #[test]
    fn each_way_the_dll_setting_is_wrong_has_its_own_error() {
        assert_eq!(dll_path(None, None), Err(ControlTextError::NotConfigured));
        assert_eq!(
            dll_path(Some(OsString::new()), None),
            Err(ControlTextError::NotConfigured)
        );
        assert!(matches!(
            dll_path(Some("AutoItX3_x64.dll".into()), None),
            Err(ControlTextError::Misconfigured(_))
        ));
        assert!(matches!(
            dll_path(Some(r"C:\Windows\System32\user32.dll".into()), None),
            Err(ControlTextError::Misconfigured(_))
        ));
        let dir = std::env::temp_dir().join(format!("motus-autoitx-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("create the scratch folder");
        let dll = dir.join("AutoItX3_x64.dll");
        assert!(matches!(
            dll_path(Some(dll.clone().into_os_string()), None),
            Err(ControlTextError::DllMissing(_))
        ));
        // BUG-028: nothing named and nothing beside the program is one error; the copy beside
        // the program is the one loaded, and a named copy still comes first.
        assert_eq!(
            dll_path(None, Some(&dir)),
            Err(ControlTextError::NotConfigured)
        );
        std::fs::write(&dll, b"not the pinned build").expect("write the stand-in file");
        let found =
            dll_path(Some(dll.clone().into_os_string()), None).expect("the file exists now");
        if cfg!(target_pointer_width = "64") {
            assert_eq!(
                dll_path(None, Some(&dir)),
                Ok(found.clone()),
                "the copy beside the program"
            );
            assert_eq!(
                dll_path(Some(OsString::new()), Some(&dir)),
                Ok(found.clone())
            );
        }
        assert!(matches!(
            dll_path(
                Some(
                    dir.join("elsewhere")
                        .join("AutoItX3_x64.dll")
                        .into_os_string()
                ),
                Some(&dir)
            ),
            Err(ControlTextError::DllMissing(_))
        ));
        // The copy the program carries is the pinned build, is written once, and is put back
        // when something else took its place.
        if cfg!(target_pointer_width = "64") {
            let written = carried(&dir.join("carried")).expect("the carried copy is written");
            assert_eq!(verify_dll(&written), Ok(()));
            std::fs::write(&written, b"something else").expect("spoil the copy");
            assert_eq!(carried(&dir.join("carried")), Ok(written.clone()));
            assert_eq!(verify_dll(&written), Ok(()));
        }
        assert!(matches!(
            verify_dll(&found),
            Err(ControlTextError::DllUntrusted {
                expected: X64_DLL_SHA256,
                ..
            })
        ));
        assert!(matches!(
            verify_dll(&dir.join("AutoItX3.dll")),
            Err(ControlTextError::DllMissing(_))
        ));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_full_buffer_is_reported_as_cut_short_and_a_short_text_is_not() {
        let mut buffer = vec![0u16; 8];
        assert_eq!(
            text_of(&buffer),
            ControlText {
                text: String::new(),
                truncated: false
            }
        );
        buffer[..3].copy_from_slice(&[b'a' as u16, b'b' as u16, b'c' as u16]);
        assert_eq!(
            text_of(&buffer),
            ControlText {
                text: "abc".into(),
                truncated: false
            }
        );
        let full: Vec<u16> = std::iter::repeat_n(b'x' as u16, 7).chain(Some(0)).collect();
        assert_eq!(
            text_of(&full),
            ControlText {
                text: "x".repeat(7),
                truncated: true
            }
        );
        let no_nul = vec![b'y' as u16; 8];
        assert_eq!(
            text_of(&no_nul),
            ControlText {
                text: "y".repeat(8),
                truncated: true
            }
        );
    }

    #[test]
    fn every_error_has_one_code_of_the_published_list_and_a_detail() {
        let all = [
            ControlTextError::SelectorInvalid,
            ControlTextError::WindowGone,
            ControlTextError::WindowNotResponding,
            ControlTextError::ElevatedWindow,
            ControlTextError::NotConfigured,
            ControlTextError::Misconfigured("x".into()),
            ControlTextError::DllMissing("x".into()),
            ControlTextError::DllUntrusted {
                expected: "a",
                actual: "b".into(),
            },
            ControlTextError::LoadFailed("x".into()),
            ControlTextError::Incompatible("AU3_Init"),
            ControlTextError::ControlNotFound,
            ControlTextError::ControlUnreadable(1),
            ControlTextError::Unsupported("x".into()),
            ControlTextError::Bitness,
        ];
        let codes: Vec<&str> = all.iter().map(ControlTextError::code).collect();
        assert_eq!(codes, ControlTextError::CODES);
        let distinct: std::collections::BTreeSet<&str> = codes.iter().copied().collect();
        assert_eq!(distinct.len(), all.len(), "a code twice");
        assert!(all.iter().all(|error| !error.to_string().is_empty()));
        assert!(all.iter().filter(|error| !error.before_the_read()).count() == 2);
    }

    #[test]
    #[ignore = "requires the pinned AutoItX DLL; run explicitly in the Windows test VM"]
    fn reads_text_from_a_classic_edit_control_with_autoitx() {
        let fixture =
            EditControl::new("fixture text from AutoItX").expect("create hidden Edit fixture");
        assert_eq!(
            control_text(WindowId(fixture.window_id()), "Edit1"),
            Ok(ControlText {
                text: "fixture text from AutoItX".into(),
                truncated: false
            })
        );
        assert_eq!(
            control_text(WindowId(fixture.window_id()), "[CLASS:Edit; INSTANCE:1]")
                .map(|read| read.text),
            Ok("fixture text from AutoItX".into())
        );
    }

    fn state(id: i32, kind: Kind) -> ControlState {
        ControlState {
            id,
            visible: true,
            enabled: true,
            kind,
            default: false,
            read_only: false,
            check: None,
        }
    }

    #[test]
    fn a_standard_button_has_its_role_only_inside_a_dialog() {
        let roles: Vec<_> = (0..=10)
            .map(|id| role_of(true, &state(id, Kind::PushButton)))
            .collect();
        assert_eq!(
            roles,
            [
                None,
                Some("accept"),
                Some("cancel"),
                Some("abort"),
                Some("retry"),
                Some("ignore"),
                Some("yes"),
                Some("no"),
                Some("close"),
                Some("help"),
                None
            ]
        );
        assert_eq!(
            role_of(false, &state(1, Kind::PushButton)),
            None,
            "not a dialog"
        );
        assert_eq!(role_of(true, &state(1, Kind::Edit)), None, "not a button");
    }

    #[test]
    fn what_can_be_done_with_a_control_follows_from_its_kind_and_state() {
        assert_eq!(actions_of(&state(1, Kind::PushButton)), Ok(vec!["press"]));
        assert_eq!(actions_of(&state(0, Kind::Edit)), Ok(vec!["set_text"]));
        assert_eq!(actions_of(&state(0, Kind::Password)), Ok(vec!["set_text"]));
        assert_eq!(actions_of(&state(0, Kind::ComboBox)), Ok(vec!["select"]));
        let checked = ControlState {
            check: Some(Check::Checked),
            ..state(0, Kind::CheckBox)
        };
        assert_eq!(actions_of(&checked), Ok(vec!["uncheck"]));
        let unchecked = ControlState {
            check: Some(Check::Unchecked),
            ..state(0, Kind::RadioButton)
        };
        assert_eq!(actions_of(&unchecked), Ok(vec!["check"]));
        let picked = ControlState {
            check: Some(Check::Checked),
            ..state(0, Kind::RadioButton)
        };
        assert_eq!(actions_of(&picked), Err("already_checked"));
        assert_eq!(actions_of(&state(0, Kind::ListView)), Err("no_action"));
        for act in [
            Act::Press,
            Act::Check,
            Act::Uncheck,
            Act::SetText,
            Act::Select,
        ] {
            assert_eq!(Act::parse(act.name()), Some(act));
        }
        assert_eq!(
            actions_of(&state(0, Kind::CheckBox)),
            Ok(vec!["check", "uncheck"])
        );
        assert_eq!(
            actions_of(&ControlState {
                read_only: true,
                ..state(0, Kind::Edit)
            }),
            Err("read_only")
        );
        assert_eq!(
            actions_of(&ControlState {
                enabled: false,
                ..state(1, Kind::PushButton)
            }),
            Err("disabled")
        );
        // Hidden wins over disabled: the first reason a person would see.
        let gone = ControlState {
            visible: false,
            enabled: false,
            ..state(1, Kind::PushButton)
        };
        assert_eq!(actions_of(&gone), Err("hidden"));
        assert_eq!(actions_of(&state(0, Kind::Label)), Err("no_action"));
        assert_eq!(actions_of(&state(0, Kind::Other)), Err("unknown_kind"));
    }

    /// BUG-211: the focused control is named by the listed control whose handle it is.
    #[test]
    #[ignore = "requires the pinned AutoItX DLL; run explicitly in the Windows test VM"]
    fn the_listing_names_the_focused_control_by_its_handle() {
        let fixture = test_support::Window::edits().expect("the two-edit fixture");
        fixture.focus(105);
        let listed = window_controls(WindowId(fixture.window_id())).expect("list the controls");
        assert_eq!(
            listed.window.focus.as_deref(),
            Some("[CLASS:Edit; INSTANCE:2]")
        );
    }

    #[test]
    #[ignore = "requires the pinned AutoItX DLL; run explicitly in the Windows test VM"]
    fn a_dialog_names_its_class_its_default_button_and_the_roles_of_its_buttons() {
        let fixture = test_support::Window::dialog().expect("create the dialog fixture");
        let listed = window_controls(WindowId(fixture.window_id())).expect("list the controls");
        assert_eq!(listed.window.class, "#32770");
        assert!(listed.window.dialog);
        assert_eq!(
            listed.window.default_button.as_deref(),
            Some("[CLASS:Button; INSTANCE:2]")
        );
        let told: Vec<_> = listed
            .controls
            .iter()
            .map(|c| {
                let s = c.state.expect("a state");
                (role_of(listed.window.dialog, &s), actions_of(&s))
            })
            .collect();
        assert_eq!(
            told,
            [
                (None, Ok(vec!["set_text"])),
                (None, Ok(vec!["uncheck"])),
                (None, Ok(vec!["set_text"])),
                (Some("accept"), Ok(vec!["press"])),
                (Some("cancel"), Err("disabled")),
            ]
        );
        // The same buttons in a window that is not a dialog have no role.
        let plain = test_support::EditControl::new("x").expect("create hidden Edit fixture");
        let listed = window_controls(WindowId(plain.window_id())).expect("list the controls");
        assert!(!listed.window.dialog);
        assert_eq!(listed.window.default_button, None);
    }

    #[test]
    fn every_ending_of_an_act_has_one_known_code_and_says_whether_anything_was_sent() {
        let endings = [
            ActError::Window(ControlTextError::WindowGone),
            ActError::Window(ControlTextError::ControlNotFound),
            ActError::Hidden,
            ActError::Disabled,
            ActError::NotAvailable {
                kind: "edit",
                act: "press",
            },
            ActError::NotDone,
        ];
        for ending in &endings {
            let code = ending.code();
            assert!(
                ActError::OWN_CODES.contains(&code) || ControlTextError::CODES.contains(&code),
                "{code}"
            );
            assert!(!ending.to_string().is_empty());
            assert_eq!(ending.before_the_act(), *ending != ActError::NotDone);
        }
        assert_eq!(Act::parse("press"), Some(Act::Press));
        assert_eq!(Act::parse("click"), None);
        assert_eq!(
            control_act(WindowId(0), "", Act::Press),
            Err(ActError::Window(ControlTextError::SelectorInvalid))
        );
        assert_eq!(
            control_act(WindowId(0), "Button1", Act::Press),
            Err(ActError::Window(ControlTextError::WindowGone))
        );
    }

    #[test]
    #[cfg_attr(
        motus_ci,
        ignore = "desktop: opens windows and acts on them; the GitHub gate builds with --cfg motus_ci and leaves it to the Windows test VM"
    )]
    fn a_push_button_is_pressed_without_moving_the_pointer() {
        use windows::Win32::Foundation::POINT;
        use windows::Win32::UI::WindowsAndMessaging::GetCursorPos;
        let pointer = || {
            let mut at = POINT::default();
            // SAFETY: `at` is a valid POINT for the call.
            unsafe { GetCursorPos(&mut at) }.ok().map(|()| (at.x, at.y))
        };
        let fixture = test_support::Window::dialog().expect("create the dialog fixture");
        let window = WindowId(fixture.window_id());
        let before = pointer();

        // Nothing is sent for an act the control does not take in its state.
        assert_eq!(
            control_act(window, "[CLASS:Button; INSTANCE:3]", Act::Press),
            Err(ActError::Disabled)
        );
        assert_eq!(
            control_act(window, "[CLASS:Edit; INSTANCE:1]", Act::Press),
            Err(ActError::NotAvailable {
                kind: "edit",
                act: "press"
            })
        );
        assert_eq!(
            control_act(window, "[CLASS:Button; INSTANCE:9]", Act::Press),
            Err(ActError::Window(ControlTextError::ControlNotFound))
        );
        assert_eq!(
            fixture.presses(),
            Vec::<i32>::new(),
            "nothing reached the window"
        );

        // The OK button (id 1): the window receives the press as a click of that control.
        // Through Motus's own act, so no DLL can answer for it (M-79).
        assert_eq!(
            crate::control::control_act(window, "[CLASS:Button; INSTANCE:2]", Act::Press, None),
            Some(Ok(Acted {
                window_open: true,
                change_seen: true,
                second_way: false,
                password: false,
            }))
        );
        assert_eq!(
            fixture.presses(),
            [1],
            "the window got one click of the control with id 1"
        );
        assert_eq!(pointer(), before, "the pointer did not move");
    }

    #[test]
    #[cfg_attr(
        motus_ci,
        ignore = "desktop: opens windows and acts on them; the GitHub gate builds with --cfg motus_ci and leaves it to the Windows test VM"
    )]
    fn a_check_box_an_edit_and_a_list_are_changed_without_the_pointer_and_read_back() {
        let form = test_support::Window::form().expect("create the form fixture");
        let window = WindowId(form.window_id());
        let done = Ok(Acted {
            window_open: true,
            change_seen: true,
            second_way: false,
            password: false,
        });
        let check_box = "[CLASS:Button; INSTANCE:1]";
        let check_of = || {
            let listed = window_controls(window).expect("list the controls");
            listed.controls[1].state.expect("a state").check
        };

        assert_eq!(check_of(), Some(Check::Unchecked));
        assert_eq!(control_act_with(window, check_box, Act::Check, None), done);
        assert_eq!(check_of(), Some(Check::Checked));
        // Already checked: the map offers only uncheck, and asking to check sends nothing.
        assert!(matches!(
            control_act_with(window, check_box, Act::Check, None),
            Err(ActError::NotAvailable { act: "check", .. })
        ));
        assert_eq!(
            control_act_with(window, check_box, Act::Uncheck, None),
            done
        );
        assert_eq!(check_of(), Some(Check::Unchecked));

        let edit = "[CLASS:Edit; INSTANCE:1]";
        assert_eq!(
            control_text(window, edit).expect("read the edit").text,
            "old"
        );
        assert_eq!(
            control_act_with(window, edit, Act::SetText, Some("new text")),
            done
        );
        assert_eq!(
            control_text(window, edit).expect("read the edit").text,
            "new text"
        );
        assert_eq!(control_act_with(window, edit, Act::SetText, Some("")), done);
        assert_eq!(control_text(window, edit).expect("read the edit").text, "");
        // A password field takes the text; it is not read back.
        assert_eq!(
            control_act_with(window, "[CLASS:Edit; INSTANCE:2]", Act::SetText, Some("x")),
            done.clone().map(|acted| Acted {
                password: true,
                ..acted
            })
        );

        let list = "[CLASS:ComboBox; INSTANCE:1]";
        assert_eq!(
            control_act_with(window, list, Act::Select, Some("Green")),
            done
        );
        assert_eq!(
            control_act_with(window, list, Act::Select, Some("bl")),
            done,
            "by its beginning"
        );
        assert_eq!(
            control_act_with(window, list, Act::Select, Some("Purple")),
            Err(ActError::OptionNotFound)
        );
        // An act of another kind of control is refused and nothing is sent.
        assert!(matches!(
            control_act_with(window, list, Act::Press, None),
            Err(ActError::NotAvailable { act: "press", .. })
        ));
    }

    #[test]
    #[ignore = "requires the pinned AutoItX DLL; run explicitly in the Windows test VM"]
    fn a_list_view_and_a_tree_view_are_read_as_text() {
        let fixture = test_support::Window::lists().expect("create the lists fixture");
        let listed = window_controls(WindowId(fixture.window_id())).expect("list the controls");
        let of = |kind| {
            listed
                .controls
                .iter()
                .find(|c| c.state.is_some_and(|s| s.kind == kind))
                .unwrap_or_else(|| panic!("no {kind:?} among {:?}", listed.controls))
                .items
                .clone()
        };
        let text = |cells: [&str; 2]| cells.map(str::to_owned).to_vec();
        assert_eq!(
            of(Kind::ListView),
            Some(Items::List {
                row_count: 2,
                column_count: 2,
                rows: vec![text(["a.txt", "1 KB"]), text(["b.txt", "2 KB"])],
                selected: Vec::new(),
                truncated: false,
            })
        );
        let node = |path: &str, text: &str| TreeNode {
            path: path.into(),
            text: text.into(),
        };
        assert_eq!(
            of(Kind::TreeView),
            Some(Items::Tree {
                nodes: vec![
                    node("#0", "Root"),
                    node("#0|#0", "Child A"),
                    node("#0|#1", "Child B"),
                    node("#1", "Other"),
                ],
                truncated: false,
            })
        );
        // A control of another kind has no items.
        let dialog = test_support::Window::dialog().expect("create the dialog fixture");
        let listed = window_controls(WindowId(dialog.window_id())).expect("list the controls");
        assert!(listed.controls.iter().all(|c| c.items.is_none()));
    }

    #[test]
    fn the_frame_actions_come_from_the_style_and_the_state_alone() {
        const CAPTION_SYSMENU: u32 = 0x00C8_0000;
        const MIN: u32 = 0x0002_0000;
        const MAX: u32 = 0x0001_0000;
        assert_eq!(
            frame_actions(0x8000_0000, false, false),
            Vec::<&str>::new(),
            "a bare popup"
        );
        assert_eq!(frame_actions(CAPTION_SYSMENU, false, false), ["close"]);
        assert_eq!(
            frame_actions(CAPTION_SYSMENU | MIN, false, false),
            ["minimize", "close"]
        );
        assert_eq!(
            frame_actions(CAPTION_SYSMENU | MIN | MAX, false, false),
            ["minimize", "maximize", "close"]
        );
        assert_eq!(
            frame_actions(CAPTION_SYSMENU | MIN | MAX, false, true),
            ["minimize", "restore", "close"]
        );
        assert_eq!(
            frame_actions(CAPTION_SYSMENU | MIN | MAX, true, false),
            ["maximize", "restore", "close"]
        );
    }

    #[test]
    #[ignore = "requires the pinned AutoItX DLL; run explicitly in the Windows test VM"]
    fn a_window_s_facts_say_what_its_frame_allows_and_how_large_its_client_area_is() {
        let framed = test_support::Window::framed().expect("create the framed fixture");
        let listed = window_controls(WindowId(framed.window_id())).expect("list the controls");
        assert_eq!(
            listed.window.frame_actions,
            ["minimize", "close"],
            "{:?}",
            listed.window
        );
        assert!(!listed.window.minimized && !listed.window.maximized);
        let [width, height] = listed.window.client_size.expect("a client size");
        assert!(
            width > 0 && width <= 320 && height > 0 && height < 220,
            "{width} x {height}"
        );
        assert_eq!(
            listed.window.status_bar,
            Vec::<String>::new(),
            "the fixture has no status bar"
        );

        // A bare popup has no frame: nothing to minimize, maximize or close by its frame.
        let dialog = test_support::Window::dialog().expect("create the dialog fixture");
        let listed = window_controls(WindowId(dialog.window_id())).expect("list the controls");
        assert_eq!(listed.window.frame_actions, Vec::<&str>::new());
        assert_eq!(listed.window.client_size, Some([320, 220]));
        assert!(listed.window.client_origin.is_some(), "{:?}", listed.window);
        // Whatever has the focus, it is named by a selector of the list or not at all.
        if let Some(focus) = &listed.window.focus {
            assert!(
                listed.controls.iter().any(|c| &c.selector == focus),
                "{focus}"
            );
        }
    }

    #[test]
    fn the_kind_of_a_control_comes_from_its_class_and_style_alone() {
        assert_eq!(kind_of("Button", 0), (Kind::PushButton, false, false));
        // Windows Forms: its own class name over the system one.
        assert_eq!(
            base_class("WindowsForms10.EDIT.app.0.1a3bcd5_r3_ad1"),
            "EDIT"
        );
        assert_eq!(
            base_class("WindowsForms10.SysListView32.app.0.141b42a_r8_ad1"),
            "SysListView32"
        );
        assert_eq!(base_class("Edit"), "Edit");
        assert_eq!(base_class("WindowsForms10"), "WindowsForms10");
        assert_eq!(
            kind_of("WindowsForms10.EDIT.app.0.1a3bcd5_r3_ad1", 0).0,
            Kind::Edit
        );
        assert_eq!(
            kind_of("WindowsForms10.BUTTON.app.0.1a3bcd5_r3_ad1", 3).0,
            Kind::CheckBox
        );
        assert_eq!(
            kind_of("WindowsForms10.Window.8.app.0.1a3bcd5_r3_ad1", 0).0,
            Kind::Other
        );
        assert_eq!(
            kind_of("BUTTON", 0x5001_0001),
            (Kind::PushButton, true, false)
        );
        // BUG-031: what a Windows Forms button is, a split button and a default command link.
        assert_eq!(
            kind_of("WindowsForms10.Button.app.0.32bd428_r3_ad1", 0x5601_000B),
            (Kind::PushButton, false, false)
        );
        assert_eq!(
            kind_of("BUTTON", 0x5001_000C),
            (Kind::PushButton, false, false)
        );
        assert_eq!(
            kind_of("BUTTON", 0x5001_000F),
            (Kind::PushButton, true, false)
        );
        assert_eq!(kind_of("BUTTON", 0x5001_0008), (Kind::Other, false, false));
        for check in [2, 3, 5, 6] {
            assert_eq!(kind_of("Button", check).0, Kind::CheckBox);
        }
        assert_eq!(kind_of("Button", 4).0, Kind::RadioButton);
        assert_eq!(kind_of("Button", 9).0, Kind::RadioButton);
        assert_eq!(kind_of("Button", 7).0, Kind::GroupBox);
        assert_eq!(kind_of("Edit", 0x0800), (Kind::Edit, false, true));
        assert_eq!(kind_of("Edit", 0x0020), (Kind::Password, false, false));
        assert_eq!(kind_of("SysListView32", 0).0, Kind::ListView);
        assert_eq!(
            kind_of("SomethingElse", 0xFFFF_FFFF),
            (Kind::Other, false, false)
        );
    }

    #[test]
    #[ignore = "requires the pinned AutoItX DLL; run explicitly in the Windows test VM"]
    fn a_dialog_s_controls_come_back_with_id_flags_kind_and_check_state() {
        let fixture = test_support::Window::dialog().expect("create the dialog fixture");
        let listed = window_controls(WindowId(fixture.window_id())).expect("list the controls");
        let told: Vec<_> = listed
            .controls
            .iter()
            .map(|c| {
                let s = c.state.expect("a control with a handle has a state");
                (
                    c.selector.as_str(),
                    s.id,
                    s.kind,
                    s.enabled,
                    s.default,
                    s.check,
                )
            })
            .collect();
        assert_eq!(
            told,
            [
                (
                    "[CLASS:Edit; INSTANCE:1]",
                    100,
                    Kind::Edit,
                    true,
                    false,
                    None
                ),
                (
                    "[CLASS:Button; INSTANCE:1]",
                    101,
                    Kind::CheckBox,
                    true,
                    false,
                    Some(Check::Checked)
                ),
                (
                    "[CLASS:Edit; INSTANCE:2]",
                    102,
                    Kind::Password,
                    true,
                    false,
                    None
                ),
                (
                    "[CLASS:Button; INSTANCE:2]",
                    1,
                    Kind::PushButton,
                    true,
                    true,
                    None
                ),
                (
                    "[CLASS:Button; INSTANCE:3]",
                    2,
                    Kind::PushButton,
                    false,
                    false,
                    None
                ),
            ],
            "{listed:?}"
        );
        assert!(
            listed
                .controls
                .iter()
                .all(|c| c.state.is_some_and(|s| s.visible))
        );
        let text = |n: usize| listed.controls[n].text.as_ref().map(|t| t.text.as_str());
        assert_eq!(text(0), Ok("name"));
        assert_eq!(text(3), Ok("OK"));
        assert_eq!(text(2), Ok(""), "a password field is not read");
    }

    #[test]
    fn a_window_that_is_gone_lists_nothing() {
        assert_eq!(
            window_controls(WindowId(0)),
            Err(ControlTextError::WindowGone)
        );
    }

    #[test]
    #[ignore = "requires the pinned AutoItX DLL; run explicitly in the Windows test VM"]
    fn the_controls_of_a_window_come_back_with_class_selector_place_and_text() {
        let fixture = EditControl::new("listed by AutoItX").expect("create hidden Edit fixture");
        let listed = window_controls(WindowId(fixture.window_id())).expect("list the controls");
        assert!(!listed.truncated);
        assert_eq!(listed.controls.len(), 1, "{listed:?}");
        let edit = &listed.controls[0];
        assert_eq!((edit.class.as_str(), edit.instance), ("Edit", 1));
        assert_eq!(edit.selector, "[CLASS:Edit; INSTANCE:1]");
        assert_eq!(
            edit.text.as_ref().map(|read| read.text.as_str()),
            Ok("listed by AutoItX")
        );
        // The fixture puts the Edit at the client origin, 300 by 30.
        assert_eq!(edit.position, Some([0, 0, 300, 30]), "{listed:?}");
    }

    #[test]
    #[ignore = "requires the pinned AutoItX DLL; run explicitly in the Windows test VM"]
    fn an_empty_control_is_an_empty_text_and_not_an_error() {
        let fixture = EditControl::new("").expect("create hidden Edit fixture");
        assert_eq!(
            control_text(WindowId(fixture.window_id()), "Edit1"),
            Ok(ControlText {
                text: String::new(),
                truncated: false
            })
        );
    }

    #[test]
    #[ignore = "requires the pinned AutoItX DLL; run explicitly in the Windows test VM"]
    fn a_selector_that_names_no_control_is_control_not_found() {
        let fixture = EditControl::new("present").expect("create hidden Edit fixture");
        for absent in [
            "Button1",
            "Edit2",
            "[CLASS:SysListView32; INSTANCE:1]",
            "no such control",
        ] {
            assert_eq!(
                control_text(WindowId(fixture.window_id()), absent),
                Err(ControlTextError::ControlNotFound),
                "{absent}"
            );
        }
    }

    #[test]
    #[ignore = "requires the pinned AutoItX DLL; run explicitly in the Windows test VM"]
    fn a_text_longer_than_one_read_comes_back_cut_short_and_says_so() {
        let long = "m".repeat(TEXT_BUFFER_UNITS + 500);
        let fixture = EditControl::new(&long).expect("create hidden Edit fixture");
        let read =
            control_text(WindowId(fixture.window_id()), "Edit1").expect("the read itself works");
        assert!(
            read.truncated,
            "{} units read",
            read.text.encode_utf16().count()
        );
        assert!(long.starts_with(&read.text));
        assert!(!read.text.is_empty());
    }
}
