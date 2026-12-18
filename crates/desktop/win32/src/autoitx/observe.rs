//! Observation harness for the AutoItX behavioural specification (plan v3, M-79; plan v4 is in `v4`).
//!
//! Test-only. It builds the plan's fixtures (F1 dialog, F2 with a `ComboBoxEx32`, F3 with a
//! WinForms-style superclassed combo box), makes each of the plan's calls through the bound DLL
//! and writes one raw line per case. Nothing here interprets an answer. The one test is
//! `#[ignore]`d because it puts windows on the real desktop: it is run in a desktop turn.

use std::ffi::c_void;
use std::sync::Mutex;
use std::sync::mpsc;
use std::thread::JoinHandle;
use std::time::Duration;

use libloading::Library;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Input::KeyboardAndMouse::SetFocus;
use windows::Win32::UI::WindowsAndMessaging::{
    AdjustWindowRectEx, CreateWindowExW, DefDlgProcW, DestroyWindow, DispatchMessageW,
    GWLP_WNDPROC, GetClassInfoExW, GetClientRect, GetCursorPos, GetDlgItem, GetMessageW, HMENU,
    MSG, PostThreadMessageW, RegisterClassExW, SW_SHOWMINNOACTIVE, SW_SHOWNOACTIVATE, SendMessageW,
    SetWindowLongPtrW, ShowWindow, WINDOW_EX_STYLE, WINDOW_STYLE, WM_QUIT, WNDCLASSEXW,
};
use windows::core::{PCWSTR, PWSTR, w};

mod v4;

const WS_CHILD: u32 = 0x4000_0000;
const WS_VISIBLE: u32 = 0x1000_0000;
/// `WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX`: a top-level window that can be minimised.
const FRAME_STYLE: u32 = 0x00C0_0000 | 0x0008_0000 | 0x0002_0000;
const BS_DEFPUSHBUTTON: u32 = 0x0001;
const BS_AUTOCHECKBOX: u32 = 0x0003;
const CBS_DROPDOWNLIST: u32 = 0x0003;
const LVS_REPORT: u32 = 0x0001;

const WM_COMMAND: u32 = 0x0111;
const WM_NOTIFY: u32 = 0x004E;
/// Private message: the fixture's own thread gives the control whose id is `wparam` the focus.
const WM_FOCUS_ITEM: u32 = 0x8001;

const BM_GETCHECK: u32 = 0x00F0;
const CB_ADDSTRING: u32 = 0x0143;
const CB_GETCURSEL: u32 = 0x0147;
const CB_FINDSTRING: u32 = 0x014C;
const CBEM_GETCOMBOCONTROL: u32 = 0x0406;
const CBEM_INSERTITEMW: u32 = 0x040B;
const LVM_INSERTCOLUMNW: u32 = 0x1061;
const LVM_INSERTITEMW: u32 = 0x104D;
const LVM_SETITEMTEXTW: u32 = 0x1074;
const LVM_SETITEMSTATE: u32 = 0x102B;
const TVM_INSERTITEMW: u32 = 0x1132;
const SB_SETPARTS: u32 = 0x0404;
const SB_SETTEXTW: u32 = 0x040B;

/// AutoItX's "use the default" marker for a coordinate.
const CENTER: i32 = -2_147_483_647;
const BUFFER_UNITS: usize = 1024;
const SETTLE: Duration = Duration::from_millis(300);
/// `UDM_SETBUDDY`.
const UDM_SETBUDDY: u32 = 0x0469;
const WINFORMS_CLASS: &str = "WindowsForms10.COMBOBOX.app.0.141b42a_r6_ad1";

/// One window message the fixture's dialog procedure saw: (message, low word, high word, code).
type Seen = (u32, u32, u32, i32);
static PARENT_LOG: Mutex<Vec<Seen>> = Mutex::new(Vec::new());

#[repr(C)]
struct Nmhdr {
    hwnd_from: isize,
    id_from: usize,
    code: u32,
}

fn clear_log() {
    PARENT_LOG
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clear();
}

fn take_log() -> Vec<Seen> {
    std::mem::take(
        &mut *PARENT_LOG
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner),
    )
}

unsafe extern "system" fn observing_proc(
    hwnd: HWND,
    message: u32,
    w: WPARAM,
    l: LPARAM,
) -> LRESULT {
    let (low, high) = ((w.0 & 0xFFFF) as u32, ((w.0 >> 16) & 0xFFFF) as u32);
    let seen = match message {
        WM_COMMAND => Some((message, low, high, 0)),
        WM_NOTIFY if l.0 != 0 => {
            // SAFETY: for WM_NOTIFY, lparam points at the NMHDR of the sender, valid for the
            // duration of this call.
            let code = unsafe { (l.0 as *const Nmhdr).read() }.code as i32;
            Some((message, low, high, code))
        }
        _ => None,
    };
    if let Some(seen) = seen {
        PARENT_LOG
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(seen);
    }
    if message == WM_FOCUS_ITEM {
        // SAFETY: runs on the thread that owns the window and its children.
        unsafe {
            if let Ok(item) = GetDlgItem(Some(hwnd), w.0 as i32) {
                let _ = SetFocus(Some(item));
            }
        }
        return LRESULT(1);
    }
    // SAFETY: the default procedure of the dialog class, with the arguments as received.
    unsafe { DefDlgProcW(hwnd, message, w, l) }
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(Some(0)).collect()
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    F1,
    F2,
    F3,
    /// Plan v4: the selector fixture.
    F4,
    /// Plan v4: classes for the fallback read and act cases.
    F7,
}

/// A fixture dialog on its own thread (as `test_support::Window` is), with the plan's children.
struct Fixture {
    window: isize,
    thread_id: u32,
    thread: Option<JoinHandle<()>>,
}

impl Fixture {
    fn new(kind: Kind) -> Result<Self, String> {
        let (ready, made) = mpsc::channel::<Result<(isize, u32), String>>();
        let thread = std::thread::Builder::new()
            .name("motus-autoitx-observe".into())
            .spawn(move || own_window(kind, &ready))
            .map_err(|error| format!("start the fixture thread: {error}"))?;
        match made.recv_timeout(Duration::from_secs(10)) {
            Ok(Ok((window, thread_id))) => {
                let fixture = Self {
                    window,
                    thread_id,
                    thread: Some(thread),
                };
                let hwnd = fixture.hwnd();
                // SAFETY: shows a window of this process; its own thread answers the messages.
                unsafe {
                    let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
                }
                // Let the first paint and the controls' own notifications finish.
                std::thread::sleep(Duration::from_millis(250));
                Ok(fixture)
            }
            Ok(Err(why)) => Err(why),
            Err(_) => Err("the fixture thread did not make the window within 10 s".into()),
        }
    }

    fn hwnd(&self) -> HWND {
        HWND(self.window as *mut c_void)
    }

    fn item(&self, id: i32) -> HWND {
        // SAFETY: looks a child up by id in a window of this process.
        unsafe { GetDlgItem(Some(self.hwnd()), id) }.unwrap_or(HWND(std::ptr::null_mut()))
    }

    fn send(&self, control: HWND, message: u32, wparam: usize, lparam: isize) -> isize {
        // SAFETY: a synchronous send to a control of this process; each caller keeps what the
        // lparam points at alive until the call returns.
        unsafe { SendMessageW(control, message, Some(WPARAM(wparam)), Some(LPARAM(lparam))) }.0
    }

    fn focus(&self, id: i32) {
        self.send(self.hwnd(), WM_FOCUS_ITEM, id as usize, 0);
    }

    fn minimize(&self) {
        // SAFETY: minimises a window of this process without activating it.
        unsafe {
            let _ = ShowWindow(self.hwnd(), SW_SHOWMINNOACTIVE);
        }
    }

    fn add_string(&self, combo: HWND, text: &str) {
        let text = wide(text);
        self.send(combo, CB_ADDSTRING, 0, text.as_ptr() as isize);
    }

    /// Sets or clears the selected state of one row (`-1` is every row).
    fn select_row(&self, list: HWND, row: isize, selected: bool) {
        let mut item = ListItem::zeroed();
        item.state = if selected { 2 } else { 0 };
        item.state_mask = 2; // LVIS_SELECTED
        self.send(
            list,
            LVM_SETITEMSTATE,
            row as usize,
            &raw const item as isize,
        );
    }
}

impl Drop for Fixture {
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

#[repr(C)]
struct ListColumn {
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

/// The layout of `LVITEMW`.
#[repr(C)]
struct ListItem {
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

impl ListItem {
    fn zeroed() -> Self {
        // SAFETY: every field is an integer or a raw pointer, for which all-zero is valid.
        unsafe { std::mem::zeroed() }
    }
}

/// Columns Name and Size, three rows, row 1 selected.
///
/// # Safety
/// `list` is a list view made in report mode on the calling thread's own window.
unsafe fn fill_list(list: HWND) {
    let send = |message: u32, wparam: usize, lparam: isize| {
        // SAFETY: a synchronous send; the structures and texts outlive it.
        unsafe { SendMessageW(list, message, Some(WPARAM(wparam)), Some(LPARAM(lparam))) }
    };
    for (index, name) in ["Name", "Size"].into_iter().enumerate() {
        let mut name = wide(name);
        let mut column = ListColumn {
            mask: 0x2 | 0x4, // width and text
            fmt: 0,
            cx: 90,
            text: name.as_mut_ptr(),
            text_max: 0,
            sub_item: 0,
            image: 0,
            order: 0,
            cx_min: 0,
            cx_default: 0,
            cx_ideal: 0,
        };
        send(LVM_INSERTCOLUMNW, index, &raw mut column as isize);
    }
    for (row, cells) in [["a", "1"], ["b", "2"], ["c", "3"]].into_iter().enumerate() {
        for (sub_item, cell) in cells.into_iter().enumerate() {
            let mut cell = wide(cell);
            let mut item = ListItem::zeroed();
            item.mask = 0x1; // text
            item.item = row as i32;
            item.sub_item = sub_item as i32;
            item.text = cell.as_mut_ptr();
            if sub_item == 0 {
                send(LVM_INSERTITEMW, 0, &raw mut item as isize);
            } else {
                send(LVM_SETITEMTEXTW, row, &raw mut item as isize);
            }
        }
    }
    let mut state = ListItem::zeroed();
    state.state = 2; // LVIS_SELECTED
    state.state_mask = 2;
    send(LVM_SETITEMSTATE, 1, &raw mut state as isize);
}

/// R0 (with C0 and C1) and R1 in a tree view; nothing is expanded.
///
/// # Safety
/// `tree` is a tree view made on the calling thread's own window.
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
            SendMessageW(
                tree,
                TVM_INSERTITEMW,
                Some(WPARAM(0)),
                Some(LPARAM(&raw const insert as isize)),
            )
            .0
        }
    };
    let first = add(TVI_ROOT, "R0");
    add(first, "C0");
    add(first, "C1");
    add(TVI_ROOT, "R1");
}

/// Makes the common controls' classes known, `ComboBoxEx32` included.
fn init_common_controls() -> Result<(), String> {
    #[repr(C)]
    struct Icc {
        size: u32,
        classes: u32,
    }
    // SAFETY: comctl32 is a system library, kept loaded for the process; the signature is
    // that of InitCommonControlsEx and the structure outlives the call.
    unsafe {
        let library =
            Library::new("comctl32.dll").map_err(|error| format!("load comctl32: {error}"))?;
        let init = *library
            .get::<unsafe extern "system" fn(*const Icc) -> i32>(b"InitCommonControlsEx\0")
            .map_err(|error| format!("InitCommonControlsEx: {error}"))?;
        // ICC_WIN95_CLASSES (0xFF), ICC_DATE_CLASSES (0x100) and ICC_USEREX_CLASSES (0x200).
        let icc = Icc {
            size: size_of::<Icc>() as u32,
            classes: 0x3FF,
        };
        let done = init(&icc);
        std::mem::forget(library);
        if done == 0 {
            return Err("InitCommonControlsEx refused the classes".into());
        }
    }
    Ok(())
}

/// Registers `WindowsForms10.COMBOBOX.app.0.141b42a_r6_ad1` as a superclass of `COMBOBOX`
/// (the way WinForms does): the original class's data and window procedure are kept.
fn register_winforms_class() -> Result<(), String> {
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    let name = wide(WINFORMS_CLASS);
    // SAFETY: the class structure is filled by GetClassInfoExW and only the name and the
    // instance are changed; the name outlives the calls.
    unsafe {
        let mut known = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            ..Default::default()
        };
        if GetClassInfoExW(None, PCWSTR(name.as_ptr()), &mut known).is_ok() {
            return Ok(());
        }
        let mut class = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            ..Default::default()
        };
        GetClassInfoExW(None, w!("COMBOBOX"), &mut class)
            .map_err(|error| format!("read the COMBOBOX class: {error}"))?;
        let module = GetModuleHandleW(None).map_err(|error| format!("module: {error}"))?;
        class.hInstance = windows::Win32::Foundation::HINSTANCE(module.0);
        class.lpszClassName = PCWSTR(name.as_ptr());
        if RegisterClassExW(&class) == 0 {
            return Err(format!(
                "register the superclass: {}",
                windows::core::Error::from_win32()
            ));
        }
    }
    Ok(())
}

/// Makes the window and its children, says so, and answers messages until told to quit.
fn own_window(kind: Kind, ready: &mpsc::Sender<Result<(isize, u32), String>>) {
    if let Err(why) = init_common_controls() {
        let _ = ready.send(Err(why));
        return;
    }
    if kind == Kind::F7 {
        v4::load_rich_edit();
    }
    if kind == Kind::F3
        && let Err(why) = register_winforms_class()
    {
        let _ = ready.send(Err(format!("F3 not built: {why}")));
        return;
    }
    // SAFETY: the class names are system classes (or the one registered above), the strings
    // are NUL-terminated and outlive the calls, and every handle is used on the thread that
    // created it.
    unsafe {
        // The window is sized so that the client area is 600 by 400.
        let mut frame = RECT {
            left: 0,
            top: 0,
            right: 600,
            bottom: 400,
        };
        let _ = AdjustWindowRectEx(
            &mut frame,
            WINDOW_STYLE(FRAME_STYLE),
            false,
            WINDOW_EX_STYLE(0),
        );
        let parent = match CreateWindowExW(
            WINDOW_EX_STYLE(0),
            w!("#32770"),
            w!("Motus AutoItX observe"),
            WINDOW_STYLE(FRAME_STYLE),
            60,
            60,
            frame.right - frame.left,
            frame.bottom - frame.top,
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
        SetWindowLongPtrW(
            parent,
            GWLP_WNDPROC,
            observing_proc as *const () as usize as isize,
        );

        // Class, text, extra style, id, rectangle (x, y, w, h): the plan's table, in order.
        let mut children: Vec<(&str, &str, u32, i32, [i32; 4])> = vec![
            ("BUTTON", "", BS_AUTOCHECKBOX, 101, [10, 10, 120, 20]),
            ("BUTTON", "OK", BS_DEFPUSHBUTTON, 1, [10, 40, 80, 24]),
            ("BUTTON", "Go", 0, 103, [100, 40, 80, 24]),
            ("EDIT", "alpha", 0, 104, [20, 80, 100, 30]),
            ("EDIT", "", 0, 105, [20, 120, 100, 30]),
            ("COMBOBOX", "", CBS_DROPDOWNLIST, 106, [200, 10, 120, 200]),
            ("SysListView32", "", LVS_REPORT, 107, [200, 60, 200, 100]),
            ("SysTreeView32", "", 0, 108, [200, 170, 200, 100]),
            // The plan gives the status bar no rectangle: along the bottom edge.
            ("msctls_statusbar32", "", 0, 0, [0, 380, 600, 20]),
        ];
        if matches!(kind, Kind::F4 | Kind::F7) {
            children = v4::children(kind);
        }
        if kind == Kind::F2 {
            children.push((
                "ComboBoxEx32",
                "",
                CBS_DROPDOWNLIST,
                110,
                [350, 10, 120, 200],
            ));
        }
        if kind == Kind::F3 {
            children.push((
                WINFORMS_CLASS,
                "",
                CBS_DROPDOWNLIST,
                111,
                [350, 60, 120, 200],
            ));
        }
        for (class, text, style, id, [left, top, width, height]) in children {
            let (class_w, text_w) = (wide(class), wide(text));
            let menu = HMENU(id as isize as *mut c_void);
            let made = match CreateWindowExW(
                WINDOW_EX_STYLE(0),
                PCWSTR(class_w.as_ptr()),
                PCWSTR(text_w.as_ptr()),
                WINDOW_STYLE(WS_CHILD | WS_VISIBLE | style),
                left,
                top,
                width,
                height,
                Some(parent),
                (id != 0).then_some(menu),
                None,
                None,
            ) {
                Ok(made) => made,
                // F7 asks for classes this process may not have: the case says the child is missing.
                Err(error) if kind == Kind::F7 => {
                    println!("F7: no {class} child: {error}");
                    continue;
                }
                Err(error) => {
                    let _ = DestroyWindow(parent);
                    let _ = ready.send(Err(format!("create a {class} child: {error}")));
                    return;
                }
            };
            let send = |message: u32, wparam: usize, lparam: isize| {
                SendMessageW(made, message, Some(WPARAM(wparam)), Some(LPARAM(lparam)))
            };
            match class {
                "COMBOBOX" | WINFORMS_CLASS => {
                    for option in ["Red", "green", "Blue"] {
                        let option = wide(option);
                        send(CB_ADDSTRING, 0, option.as_ptr() as isize);
                    }
                }
                "ComboBoxEx32" => {
                    // The layout of COMBOBOXEXITEMW.
                    #[repr(C)]
                    struct ExItem {
                        mask: u32,
                        item: isize,
                        text: *mut u16,
                        text_max: i32,
                        image: i32,
                        selected_image: i32,
                        overlay: i32,
                        indent: i32,
                        lparam: isize,
                    }
                    for option in ["Red", "green", "Blue"] {
                        let mut option = wide(option);
                        let item = ExItem {
                            mask: 0x1, // CBEIF_TEXT
                            item: -1,
                            text: option.as_mut_ptr(),
                            text_max: 0,
                            image: 0,
                            selected_image: 0,
                            overlay: 0,
                            indent: 0,
                            lparam: 0,
                        };
                        send(CBEM_INSERTITEMW, 0, &raw const item as isize);
                    }
                }
                "SysListView32" => fill_list(made),
                "SysTreeView32" => fill_tree(made),
                "msctls_statusbar32" => {
                    let edges: [i32; 2] = [300, -1];
                    send(SB_SETPARTS, 2, edges.as_ptr() as isize);
                    for (part, label) in ["one", "two"].into_iter().enumerate() {
                        let label = wide(label);
                        send(SB_SETTEXTW, part, label.as_ptr() as isize);
                    }
                }
                _ => {}
            }
        }
        if kind == Kind::F7
            && let (Ok(updown), Ok(buddy)) =
                (GetDlgItem(Some(parent), 304), GetDlgItem(Some(parent), 305))
        {
            SendMessageW(
                updown,
                UDM_SETBUDDY,
                Some(WPARAM(buddy.0 as usize)),
                Some(LPARAM(0)),
            );
        }
        let _ = ready.send(Ok((parent.0 as isize, GetCurrentThreadId())));
        let mut message = MSG::default();
        // 0 is WM_QUIT and -1 an error: both end the loop.
        while GetMessageW(&mut message, None, 0, 0).0 > 0 {
            DispatchMessageW(&message);
        }
        // Destroying the parent destroys its children with it.
        let _ = DestroyWindow(parent);
    }
}

// The exports the plan calls, with the signatures the crate already declares for them.
type GetHandle = unsafe extern "system" fn(HWND, PCWSTR) -> HWND;
type Click = unsafe extern "system" fn(HWND, HWND, PCWSTR, i32, i32, i32) -> i32;
type Command = unsafe extern "system" fn(HWND, HWND, PCWSTR, PCWSTR, PWSTR, i32);
type GetFocus = unsafe extern "system" fn(HWND, PWSTR, i32);
type GetPos = unsafe extern "system" fn(HWND, HWND, *mut RECT) -> i32;
type Status = unsafe extern "system" fn(HWND, i32, PWSTR, i32);
type Items = unsafe extern "system" fn(HWND, HWND, PCWSTR, PCWSTR, PCWSTR, PWSTR, i32);
type ErrorFlag = unsafe extern "C" fn() -> i32;

struct Api {
    get_handle: GetHandle,
    click: Click,
    command: Command,
    focus: GetFocus,
    pos: GetPos,
    status: Status,
    list: Items,
    tree: Items,
    error: ErrorFlag,
}

impl Api {
    fn bind(dll: &Library) -> Result<Self, String> {
        macro_rules! symbol {
            ($type:ty, $name:literal) => {
                // SAFETY: the signature is the one the crate declares for this export (and
                // AutoItX3_DLL.h); the library outlives every call (it is held by the process-wide
                // mutex while the test runs).
                *unsafe { dll.get::<$type>(concat!($name, "\0").as_bytes()) }
                    .map_err(|error| format!("{}: {error}", $name))?
            };
        }
        Ok(Self {
            get_handle: symbol!(GetHandle, "AU3_ControlGetHandle"),
            click: symbol!(Click, "AU3_ControlClickByHandle"),
            command: symbol!(Command, "AU3_ControlCommandByHandle"),
            focus: symbol!(GetFocus, "AU3_ControlGetFocusByHandle"),
            pos: symbol!(GetPos, "AU3_ControlGetPosByHandle"),
            status: symbol!(Status, "AU3_StatusbarGetTextByHandle"),
            list: symbol!(Items, "AU3_ControlListViewByHandle"),
            tree: symbol!(Items, "AU3_ControlTreeViewByHandle"),
            error: symbol!(ErrorFlag, "AU3_error"),
        })
    }

    fn handle(&self, parent: HWND, selector: &str) -> HWND {
        let selector = wide(selector);
        // SAFETY: the selector is NUL-terminated and outlives the call.
        unsafe { (self.get_handle)(parent, PCWSTR(selector.as_ptr())) }
    }

    fn err(&self) -> i32 {
        // SAFETY: AU3_error takes no arguments.
        unsafe { (self.error)() }
    }
}

/// What one call gave back.
struct Called {
    ret: String,
    err: i32,
    buf: Vec<u16>,
}

impl Called {
    fn fields(&self) -> Vec<String> {
        vec![format!("ret={}", self.ret), format!("err={}", self.err)]
    }
}

fn quote(units: &[u16]) -> String {
    let mut out = String::new();
    for ch in String::from_utf16_lossy(units).chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{{{:x}}}", c as u32)),
            c => out.push(c),
        }
    }
    out
}

/// `(len) "text"`: the length in UTF-16 units up to the first NUL, and the text, cut to its
/// first 64 units when it is longer.
fn buf_text(buffer: &[u16]) -> String {
    let len = buffer
        .iter()
        .position(|unit| *unit == 0)
        .unwrap_or(buffer.len());
    format!("({len}) \"{}\"", quote(&buffer[..len.min(64)]))
}

fn log_text(log: &[Seen]) -> String {
    let items: Vec<String> = log
        .iter()
        .map(|(message, low, high, code)| format!("(0x{message:X},{low},{high},{code})"))
        .collect();
    format!("[{}]", items.join(","))
}

fn buffer() -> Vec<u16> {
    vec![0u16; BUFFER_UNITS]
}

fn size() -> i32 {
    BUFFER_UNITS as i32
}

/// Runs a call that has no return value and answers in a buffer.
fn void_call(api: &Api, call: impl FnOnce(PWSTR, i32)) -> Called {
    let mut buf = buffer();
    call(PWSTR(buf.as_mut_ptr()), size());
    Called {
        ret: "void".into(),
        err: api.err(),
        buf,
    }
}

fn control_command(api: &Api, parent: HWND, control: HWND, command: &str, extra: &str) -> Called {
    let (command, extra) = (wide(command), wide(extra));
    void_call(api, |out, len| {
        // SAFETY: the strings are NUL-terminated and the buffer is `len` units; all outlive the
        // call.
        unsafe {
            (api.command)(
                parent,
                control,
                PCWSTR(command.as_ptr()),
                PCWSTR(extra.as_ptr()),
                out,
                len,
            );
        }
    })
}

fn control_items(
    api: &Api,
    call: Items,
    parent: HWND,
    control: HWND,
    command: &str,
    one: &str,
    two: &str,
) -> Called {
    let (command, one, two) = (wide(command), wide(one), wide(two));
    void_call(api, |out, len| {
        // SAFETY: as in `control_command`.
        unsafe {
            call(
                parent,
                control,
                PCWSTR(command.as_ptr()),
                PCWSTR(one.as_ptr()),
                PCWSTR(two.as_ptr()),
                out,
                len,
            );
        }
    })
}

fn control_click(
    api: &Api,
    parent: HWND,
    control: HWND,
    button: &str,
    clicks: i32,
    x: i32,
    y: i32,
) -> Called {
    let button = wide(button);
    // SAFETY: the string is NUL-terminated and outlives the call.
    let ret = unsafe { (api.click)(parent, control, PCWSTR(button.as_ptr()), clicks, x, y) };
    Called {
        ret: ret.to_string(),
        err: api.err(),
        buf: Vec::new(),
    }
}

fn cursor() -> (i32, i32) {
    let mut at = POINT::default();
    // SAFETY: GetCursorPos writes one POINT.
    let _ = unsafe { GetCursorPos(&mut at) };
    (at.x, at.y)
}

/// One case's line: `id: field field ...`, or `id: not run: <reason>`.
type Outcome = Result<Vec<String>, String>;

/// Makes the call between a cleared parent log and the 300 ms after it, and gives the log.
fn with_log(call: impl FnOnce() -> Vec<String>) -> (Vec<String>, String) {
    // Whatever the setup set going has finished before the call is watched.
    std::thread::sleep(Duration::from_millis(150));
    clear_log();
    let fields = call();
    std::thread::sleep(SETTLE);
    (fields, format!("parent_log={}", log_text(&take_log())))
}

fn cur_sel(fixture: &Fixture, combo: HWND) -> isize {
    fixture.send(combo, CB_GETCURSEL, 0, 0)
}

fn find_string(fixture: &Fixture, combo: HWND, text: &str) -> isize {
    let text = wide(text);
    fixture.send(
        combo,
        CB_FINDSTRING,
        usize::MAX, // -1: from the start
        text.as_ptr() as isize,
    )
}

fn get_pos(selector: &'static str) -> impl Fn(&Api, &Fixture) -> Outcome {
    move |api, fixture| {
        let parent = fixture.hwnd();
        let control = api.handle(parent, selector);
        let mut rect = RECT {
            left: -7,
            top: -7,
            right: -7,
            bottom: -7,
        };
        // SAFETY: the RECT is valid and writable for the call.
        let ret = unsafe { (api.pos)(parent, control, &mut rect) };
        let called = Called {
            ret: ret.to_string(),
            err: api.err(),
            buf: Vec::new(),
        };
        let mut fields = called.fields();
        fields.push(format!(
            "rect={{{},{},{},{}}}",
            rect.left, rect.top, rect.right, rect.bottom
        ));
        Ok(fields)
    }
}

fn select_combo(selector: &'static str, text: &'static str) -> impl Fn(&Api, &Fixture) -> Outcome {
    move |api, fixture| {
        let parent = fixture.hwnd();
        let control = api.handle(parent, selector);
        let mut called = None;
        let (mut fields, log) = with_log(|| {
            let done = control_command(api, parent, control, "SelectString", text);
            let fields = done.fields();
            called = Some(done);
            fields
        });
        if let Some(done) = &called {
            fields.push(format!("buf={}", buf_text(&done.buf)));
        }
        fields.push(log);
        Ok(fields)
    }
}

fn click_case(
    button: &'static str,
    clicks: i32,
    x: i32,
    y: i32,
    asks_cursor: bool,
    asks_check: bool,
) -> impl Fn(&Api, &Fixture) -> Outcome {
    move |api, fixture| {
        let parent = fixture.hwnd();
        let control = api.handle(parent, if asks_check { "Button1" } else { "Button3" });
        let (mut before, mut after) = ((0, 0), (0, 0));
        let (mut fields, log) = with_log(|| {
            before = cursor();
            let done = control_click(api, parent, control, button, clicks, x, y);
            after = cursor();
            done.fields()
        });
        fields.push(log);
        if asks_check {
            fields.push(format!(
                "after=BM_GETCHECK={}",
                fixture.send(fixture.item(101), BM_GETCHECK, 0, 0)
            ));
        }
        if asks_cursor {
            fields.push(format!("cursor_moved={}", before != after));
        }
        Ok(fields)
    }
}

fn list_case(
    command: &'static str,
    one: &'static str,
    two: &'static str,
    set_up: fn(&Fixture, HWND),
) -> impl Fn(&Api, &Fixture) -> Outcome {
    move |api, fixture| {
        let parent = fixture.hwnd();
        let control = api.handle(parent, "SysListView321");
        set_up(fixture, fixture.item(107));
        let done = control_items(api, api.list, parent, control, command, one, two);
        let mut fields = done.fields();
        fields.push(format!("buf={}", buf_text(&done.buf)));
        Ok(fields)
    }
}

fn tree_case(command: &'static str, one: &'static str) -> impl Fn(&Api, &Fixture) -> Outcome {
    move |api, fixture| {
        let parent = fixture.hwnd();
        let control = api.handle(parent, "SysTreeView321");
        let done = control_items(api, api.tree, parent, control, command, one, "");
        let mut fields = done.fields();
        fields.push(format!("buf={}", buf_text(&done.buf)));
        Ok(fields)
    }
}

fn status_case(part: i32, minimised: bool) -> impl Fn(&Api, &Fixture) -> Outcome {
    move |api, fixture| {
        if minimised {
            fixture.minimize();
            std::thread::sleep(Duration::from_millis(300));
        }
        let done = void_call(api, |out, len| {
            // SAFETY: the buffer is `len` units and outlives the call.
            unsafe { (api.status)(fixture.hwnd(), part, out, len) };
        });
        let mut fields = done.fields();
        fields.push(format!("buf={}", buf_text(&done.buf)));
        Ok(fields)
    }
}

fn focus_case(set_first: bool) -> impl Fn(&Api, &Fixture) -> Outcome {
    move |api, fixture| {
        if set_first {
            fixture.focus(105);
            std::thread::sleep(Duration::from_millis(150));
        }
        let done = void_call(api, |out, len| {
            // SAFETY: the buffer is `len` units and outlives the call.
            unsafe { (api.focus)(fixture.hwnd(), out, len) };
        });
        let mut fields = done.fields();
        fields.push(format!("buf={}", buf_text(&done.buf)));
        Ok(fields)
    }
}

fn nothing(_: &Fixture, _: HWND) {}

/// The selection the plan asks for in each list view case.
fn clear_selection(fixture: &Fixture, list: HWND) {
    fixture.select_row(list, -1, false);
}

fn more_selected(fixture: &Fixture, list: HWND) {
    fixture.select_row(list, 0, true);
    fixture.select_row(list, 2, true);
}

/// Every case of the plan, in its order.
type Run = Box<dyn Fn(&Api, &Fixture) -> Outcome>;

fn cases() -> Vec<(&'static str, Kind, Run)> {
    let mut all: Vec<(&'static str, Kind, Run)> = Vec::new();
    macro_rules! case {
        ($id:literal, $kind:expr, $run:expr) => {
            all.push(($id, $kind, Box::new($run)));
        };
    }
    case!("obs-pos-1", Kind::F1, get_pos("Edit1"));
    case!("obs-pos-2", Kind::F1, get_pos("SysListView321"));
    case!("obs-pos-3", Kind::F1, get_pos("[CLASS:Edit; INSTANCE:9]"));

    case!("obs-cbx-1", Kind::F2, |api, fixture| {
        let mut fields = select_combo("ComboBoxEx321", "gr")(api, fixture)?;
        let outer = fixture.item(110);
        let inner = HWND(fixture.send(outer, CBEM_GETCOMBOCONTROL, 0, 0) as *mut c_void);
        fields.push(format!(
            "after={{CB_GETCURSEL(ComboBoxEx32)={},CB_GETCURSEL(inner)={}}}",
            cur_sel(fixture, outer),
            cur_sel(fixture, inner)
        ));
        Ok(fields)
    });
    case!("obs-cbx-2", Kind::F2, |api, fixture| {
        let parent = fixture.hwnd();
        let control = api.handle(parent, "ComboBoxEx321");
        let done = control_command(api, parent, control, "SelectString", "zz");
        std::thread::sleep(SETTLE);
        let mut fields = done.fields();
        fields.push(format!(
            "after=CB_GETCURSEL={}",
            cur_sel(fixture, fixture.item(110))
        ));
        Ok(fields)
    });
    case!("obs-cbx-3", Kind::F2, |api, fixture| {
        let parent = fixture.hwnd();
        let control = api.handle(parent, "ComboBox2");
        let (mut fields, log) =
            with_log(|| control_command(api, parent, control, "SelectString", "gr").fields());
        fields.push(log);
        let outer = fixture.item(110);
        let inner = HWND(fixture.send(outer, CBEM_GETCOMBOCONTROL, 0, 0) as *mut c_void);
        fields.push(format!(
            "after={{CB_GETCURSEL(inner)={},CB_GETCURSEL(ComboBoxEx32)={}}}",
            cur_sel(fixture, inner),
            cur_sel(fixture, outer)
        ));
        Ok(fields)
    });
    case!("obs-wf-1", Kind::F3, |api, fixture| {
        let parent = fixture.hwnd();
        let control = api.handle(parent, &format!("[CLASS:{WINFORMS_CLASS}; INSTANCE:1]"));
        let (mut fields, log) =
            with_log(|| control_command(api, parent, control, "SelectString", "gr").fields());
        fields.push(log);
        fields.push(format!(
            "after=CB_GETCURSEL={}",
            cur_sel(fixture, fixture.item(111))
        ));
        Ok(fields)
    });

    case!("obs-cmd-4", Kind::F1, |api, fixture| {
        let parent = fixture.hwnd();
        let control = api.handle(parent, "ComboBox1");
        let (mut fields, log) =
            with_log(|| control_command(api, parent, control, "SelectString", "gr").fields());
        fields.push(log);
        let combo = fixture.item(106);
        fields.push(format!(
            "after={{CB_GETCURSEL={},CB_FINDSTRING(-1,\"gr\")={}}}",
            cur_sel(fixture, combo),
            find_string(fixture, combo, "gr")
        ));
        Ok(fields)
    });
    case!("obs-cmd-6", Kind::F1, |api, fixture| {
        let parent = fixture.hwnd();
        let control = api.handle(parent, "ComboBox1");
        let done = control_command(api, parent, control, "SelectString", "zz");
        std::thread::sleep(SETTLE);
        let mut fields = done.fields();
        fields.push(format!(
            "after=CB_GETCURSEL={}",
            cur_sel(fixture, fixture.item(106))
        ));
        Ok(fields)
    });
    case!("obs-cmd-9", Kind::F1, |api, fixture| {
        let parent = fixture.hwnd();
        let combo = fixture.item(106);
        fixture.add_string(combo, &"y".repeat(5000));
        let control = api.handle(parent, "ComboBox1");
        let (mut fields, log) =
            with_log(|| control_command(api, parent, control, "SelectString", "yyy").fields());
        fields.push(log);
        fields.push(format!(
            "after={{CB_GETCURSEL={},CB_FINDSTRING(-1,\"yyy\")={}}}",
            cur_sel(fixture, combo),
            find_string(fixture, combo, "yyy")
        ));
        Ok(fields)
    });

    case!("obs-focus-1", Kind::F1, focus_case(true));
    case!("obs-focus-2", Kind::F1, focus_case(false));

    case!(
        "obs-click-1",
        Kind::F1,
        click_case("left", 1, CENTER, CENTER, true, false)
    );
    case!(
        "obs-click-2",
        Kind::F1,
        click_case("bogus", 1, CENTER, CENTER, false, false)
    );
    case!(
        "obs-click-3",
        Kind::F1,
        click_case("left", 1, 40000, 5, false, false)
    );
    case!(
        "obs-click-4",
        Kind::F1,
        click_case("left", 2, CENTER, CENTER, false, true)
    );
    case!(
        "obs-click-5",
        Kind::F1,
        click_case("left", 0, CENTER, CENTER, false, false)
    );

    case!(
        "obs-lv-1",
        Kind::F1,
        list_case("GetItemCount", "", "", nothing)
    );
    case!(
        "obs-lv-2",
        Kind::F1,
        list_case("GetSubItemCount", "", "", nothing)
    );
    case!(
        "obs-lv-3",
        Kind::F1,
        list_case("GetText", "2", "1", nothing)
    );
    case!(
        "obs-lv-4",
        Kind::F1,
        list_case("GetText", "9", "0", nothing)
    );
    case!(
        "obs-lv-5",
        Kind::F1,
        list_case("GetSelected", "1", "", nothing)
    );
    case!(
        "obs-lv-6",
        Kind::F1,
        list_case("GetSelected", "1", "", clear_selection)
    );
    case!(
        "obs-lv-7",
        Kind::F1,
        list_case("GetSelected", "1", "", more_selected)
    );

    case!("obs-tv-1", Kind::F1, tree_case("Exists", "#0|#1"));
    case!("obs-tv-2", Kind::F1, tree_case("Exists", "#1|#0"));
    case!("obs-tv-3", Kind::F1, tree_case("GetText", "#0|#1"));
    case!("obs-tv-4", Kind::F1, tree_case("GetText", "#5"));

    case!("obs-sb-1", Kind::F1, status_case(2, false));
    case!("obs-sb-2", Kind::F1, status_case(5, false));
    case!("obs-sb-3", Kind::F1, status_case(0, false));
    case!("obs-sb-4", Kind::F1, status_case(1, true));
    all
}

/// Runs the plan against the bound DLL and returns the reply lines, or why the harness itself
/// could not start.
fn observe(dll: &Library) -> Result<Vec<String>, String> {
    let api = Api::bind(dll)?;
    // The harness's own check: F1 must be buildable, or nothing can be observed.
    {
        let probe = Fixture::new(Kind::F1).map_err(|why| format!("F1 not built: {why}"))?;
        let mut client = RECT::default();
        // SAFETY: reads the client rectangle of a window of this process.
        let _ = unsafe { GetClientRect(probe.hwnd(), &mut client) };
        println!(
            "F1 client area {}x{}",
            client.right - client.left,
            client.bottom - client.top
        );
    }
    let mut lines = Vec::new();
    for (id, kind, run) in cases() {
        let line = match Fixture::new(kind) {
            Ok(fixture) => {
                let outcome = run(&api, &fixture);
                drop(fixture);
                match outcome {
                    Ok(fields) => format!("{id}: {}", fields.join(" ")),
                    Err(why) => format!("{id}: not run: {why}"),
                }
            }
            Err(why) => format!("{id}: not run: {why}"),
        };
        println!("{line}");
        lines.push(line);
    }
    Ok(lines)
}

#[test]
#[ignore = "puts AutoItX fixture windows on the real desktop; run in a desktop turn"]
fn observe_autoitx_plan_v3() {
    let outcome = super::with_library(|dll| Ok(observe(dll)));
    let lines = match outcome {
        Ok(Ok(lines)) => lines,
        Ok(Err(why)) => panic!("the harness could not run: {why}"),
        Err(error) => panic!("the AutoItX DLL could not be loaded: {error}"),
    };
    let path = std::env::var_os("MOTUS_OBSERVE_OUT")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::env::temp_dir().join("observe-v3.txt"));
    std::fs::write(&path, lines.join("\n") + "\n").expect("write the observation file");
    println!("wrote {} lines to {}", lines.len(), path.display());
}
