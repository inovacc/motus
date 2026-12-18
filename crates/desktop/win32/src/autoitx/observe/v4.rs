//! Observation plan v4 (M-79): the selectors v3 left open, the fallback read and act on other
//! classes, a real WinForms process and the Windows Save As dialog.
//!
//! Same rules as v3: each case is one raw line, and nothing here interprets an answer. The file
//! dialog only returns a path; the harness then writes the file, as a program that asked would.

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::time::Instant;

use windows::Win32::UI::Controls::Dialogs::{
    GetSaveFileNameW, OFN_DONTADDTORECENT, OFN_EXPLORER, OFN_NOCHANGEDIR, OFN_OVERWRITEPROMPT,
    OPENFILENAMEW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumChildWindows, EnumThreadWindows, GetClassNameW, GetDlgCtrlID, IsWindowVisible,
    PostMessageW, WM_CLOSE, WM_GETTEXT,
};
use windows::core::BOOL;

use super::*;

/// A child of a fixture: class, text, extra style, id, rectangle.
type ChildRow = (&'static str, &'static str, u32, i32, [i32; 4]);

/// The children of F4 and F7, in the plan's creation order.
pub(super) fn children(kind: Kind) -> Vec<ChildRow> {
    if kind == Kind::F4 {
        return vec![
            ("BUTTON", "Save", 0, 201, [10, 10, 80, 24]),
            ("BUTTON", "Save as", 0, 202, [100, 10, 80, 24]),
            ("BUTTON", "Cancel", 0, 203, [190, 10, 80, 24]),
            ("EDIT", "file1.txt", 0, 204, [10, 50, 150, 24]),
            ("EDIT", "file22.txt", 0, 205, [10, 90, 150, 24]),
            ("STATIC", "Name:", 0, 206, [200, 50, 80, 24]),
        ];
    }
    vec![
        ("RichEdit20W", "rich", 0, 301, [10, 10, 150, 24]),
        ("RICHEDIT50W", "rich5", 0, 302, [10, 50, 150, 24]),
        ("STATIC", "label", 0, 303, [10, 90, 150, 24]),
        ("msctls_updown32", "", 0, 304, [170, 130, 20, 24]),
        ("EDIT", "3", 0, 305, [10, 130, 150, 24]),
        ("SysDateTimePick32", "", 0, 306, [10, 170, 150, 24]),
        ("SysLink", "<a>link</a>", 0, 307, [10, 210, 150, 24]),
    ]
}

/// The two libraries that register the rich edit classes, kept loaded for the process.
pub(super) fn load_rich_edit() {
    for name in ["riched20.dll", "msftedit.dll"] {
        // SAFETY: system libraries whose load only registers window classes.
        match unsafe { Library::new(name) } {
            Ok(library) => std::mem::forget(library),
            Err(error) => println!("F7: load {name}: {error}"),
        }
    }
}

type GetText = unsafe extern "system" fn(HWND, HWND, PWSTR, i32);
type SetText = unsafe extern "system" fn(HWND, HWND, PCWSTR) -> i32;
type SetFocusTo = unsafe extern "system" fn(HWND, HWND) -> i32;
type ClassList = unsafe extern "system" fn(HWND, PWSTR, i32);

/// v3's calls, and the four v4 adds.
struct More {
    api: Api,
    get_text: GetText,
    set_text: SetText,
    set_focus: SetFocusTo,
    class_list: ClassList,
}

impl More {
    fn bind(dll: &Library) -> Result<Self, String> {
        macro_rules! symbol {
            ($type:ty, $name:literal) => {
                // SAFETY: the signature is AutoItX3_DLL.h's for this export; the library
                // outlives every call (the process-wide mutex holds it while the test runs).
                *unsafe { dll.get::<$type>(concat!($name, "\0").as_bytes()) }
                    .map_err(|error| format!("{}: {error}", $name))?
            };
        }
        Ok(Self {
            api: Api::bind(dll)?,
            get_text: symbol!(GetText, "AU3_ControlGetTextByHandle"),
            set_text: symbol!(SetText, "AU3_ControlSetTextByHandle"),
            set_focus: symbol!(SetFocusTo, "AU3_ControlFocusByHandle"),
            class_list: symbol!(ClassList, "AU3_WinGetClassListByHandle"),
        })
    }

    fn text(&self, parent: HWND, control: HWND) -> Called {
        // SAFETY: the buffer is `len` units and outlives the call.
        void_call(&self.api, |out, len| unsafe {
            (self.get_text)(parent, control, out, len);
        })
    }

    fn write(&self, parent: HWND, control: HWND, text: &str) -> Called {
        let text = wide(text);
        // SAFETY: the text is NUL-terminated and outlives the call.
        let ret = unsafe { (self.set_text)(parent, control, PCWSTR(text.as_ptr())) };
        self.returned(ret)
    }

    fn focus(&self, parent: HWND, control: HWND) -> Called {
        // SAFETY: two window handles, no memory passed.
        let ret = unsafe { (self.set_focus)(parent, control) };
        self.returned(ret)
    }

    fn classes(&self, parent: HWND) -> Called {
        // SAFETY: the buffer is `len` units and outlives the call.
        void_call(&self.api, |out, len| unsafe {
            (self.class_list)(parent, out, len);
        })
    }

    fn returned(&self, ret: i32) -> Called {
        Called {
            ret: ret.to_string(),
            err: self.api.err(),
            buf: Vec::new(),
        }
    }

    /// `ControlGetHandle`: the handle and its fields, `hwnd_is` named by `who`.
    fn resolve(&self, parent: HWND, selector: &str, who: impl Fn(HWND) -> String) -> Vec<String> {
        let found = self.api.handle(parent, selector);
        let err = self.api.err();
        vec![
            format!("selector={selector}"),
            format!("ret={}", if found.0.is_null() { "0" } else { "handle" }),
            format!("err={err}"),
            format!(
                "hwnd_is={}",
                if found.0.is_null() {
                    "0".into()
                } else {
                    who(found)
                }
            ),
        ]
    }
}

/// The whole buffer up to the first NUL (class lists are longer than `buf_text` shows).
fn whole(buffer: &[u16]) -> String {
    let len = buffer.iter().position(|u| *u == 0).unwrap_or(buffer.len());
    format!("({len}) \"{}\"", quote(&buffer[..len]))
}

fn with_buf(called: &Called) -> Vec<String> {
    let mut fields = called.fields();
    fields.push(format!("buf={}", buf_text(&called.buf)));
    fields
}

fn window_text(control: HWND) -> Vec<u16> {
    let mut text = buffer();
    // SAFETY: the buffer is as long as the size given and outlives the synchronous send.
    unsafe {
        SendMessageW(
            control,
            WM_GETTEXT,
            Some(WPARAM(text.len())),
            Some(LPARAM(text.as_mut_ptr() as isize)),
        );
    }
    text
}

fn class_of(window: HWND) -> String {
    let mut name = [0u16; 256];
    // SAFETY: the slice's own length is passed.
    let len = unsafe { GetClassNameW(window, &mut name) };
    String::from_utf16_lossy(&name[..usize::try_from(len).unwrap_or(0)])
}

// ---- selectors on F4 ----

const SELECTORS: [(&str, &str); 10] = [
    ("sel-1", "[CLASS:Button]"),
    ("sel-2", "[CLASS:Edit]"),
    ("sel-3", "[REGEXPCLASS:^Butt]"),
    ("sel-4", "[REGEXPCLASS:(?i)edit]"),
    ("sel-5", "[REGEXPCLASS:[]"),
    ("sel-6", "[REGEXPTEXT:^Save$]"),
    ("sel-7", r"[REGEXPTEXT:file\d+\.txt; INSTANCE:2]"),
    ("sel-8", "[CLASS:Button; TEXT:Cancel]"),
    ("sel-9", "[CLASS:Edit; TEXT:file22.txt; INSTANCE:1]"),
    ("sel-10", "[TEXT:Save]"),
];

fn selector_case(more: &More, selector: &str) -> Outcome {
    let fixture = Fixture::new(Kind::F4)?;
    Ok(more.resolve(fixture.hwnd(), selector, |found| {
        (201..=206)
            .find(|id| fixture.item(*id) == found)
            .map_or_else(|| "other".into(), |id| format!("#{}", id - 200))
    }))
}

// ---- fallback read and act on F7 ----

fn fallback_case(more: &More, case: u8, id: i32) -> Outcome {
    let fixture = Fixture::new(Kind::F7)?;
    let (parent, control) = (fixture.hwnd(), fixture.item(id));
    if control.0.is_null() {
        return Err("this process could not make the class".into());
    }
    let command =
        |name: &str, extra: &str| control_command(&more.api, parent, control, name, extra);
    let after = || format!("after={}", buf_text(&window_text(control)));
    Ok(match case {
        1 => with_buf(&more.text(parent, control)),
        2 => {
            let mut fields = more.write(parent, control, "new").fields();
            std::thread::sleep(SETTLE);
            fields.push(after());
            fields
        }
        3 => with_buf(&command("IsEnabled", "")),
        4 => with_buf(&command("IsVisible", "")),
        5 => with_buf(&command("GetLine", "1")),
        _ => {
            let mut fields = command("EditPaste", "xy").fields();
            std::thread::sleep(SETTLE);
            fields.push(after());
            fields
        }
    })
}

// ---- F6, the WinForms process ----

/// The fixture program: where `MOTUS_WINFORMS_FIXTURE` says, or beside the test program.
fn winforms_program() -> Result<PathBuf, String> {
    let path = match std::env::var_os("MOTUS_WINFORMS_FIXTURE") {
        Some(path) => PathBuf::from(path),
        None => std::env::current_exe()
            .map_err(|error| format!("this program's path: {error}"))?
            .with_file_name("winforms-fixture.exe"),
    };
    if path.is_file() {
        Ok(path)
    } else {
        Err("no winforms-fixture.exe (task fixture:winforms makes it)".into())
    }
}

struct Form {
    child: Child,
    asks: Option<ChildStdin>,
    answers: mpsc::Receiver<String>,
    handles: BTreeMap<String, isize>,
}

impl Form {
    fn start() -> Result<Self, String> {
        let mut child = Command::new(winforms_program()?)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .map_err(|error| format!("start the WinForms fixture: {error}"))?;
        let asks = child.stdin.take();
        let output = child.stdout.take();
        let (send, answers) = mpsc::channel();
        // Made before anything can fail, so that a drop always ends the process.
        let mut form = Self {
            child,
            asks,
            answers,
            handles: BTreeMap::new(),
        };
        let output = output.ok_or("the fixture has no output")?;
        std::thread::spawn(move || {
            for line in BufReader::new(output).lines().map_while(Result::ok) {
                if send.send(line).is_err() {
                    break;
                }
            }
        });
        loop {
            let line = form.next()?;
            if line == "ready" {
                break;
            }
            if let Some((name, handle)) = line.split_once('=')
                && let Ok(handle) = handle.parse()
            {
                form.handles.insert(name.to_owned(), handle);
            }
        }
        std::thread::sleep(SETTLE);
        Ok(form)
    }

    fn next(&self) -> Result<String, String> {
        self.answers
            .recv_timeout(Duration::from_secs(20))
            .map_err(|_| "the WinForms fixture did not answer".to_owned())
    }

    fn ask(&mut self, what: &str) -> Result<String, String> {
        let asks = self.asks.as_mut().ok_or("the fixture has no input")?;
        writeln!(asks, "{what}").map_err(|error| format!("ask the fixture: {error}"))?;
        self.next()
    }

    fn window(&self, name: &str) -> Result<HWND, String> {
        self.handles
            .get(name)
            .map(|handle| HWND(*handle as *mut c_void))
            .ok_or_else(|| format!("the fixture did not name {name}"))
    }
}

impl Drop for Form {
    fn drop(&mut self) {
        // The end of its input closes the form; the process this harness started is ended if not.
        self.asks = None;
        let limit = Instant::now() + Duration::from_secs(5);
        while Instant::now() < limit {
            if matches!(self.child.try_wait(), Ok(Some(_))) {
                return;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn form_classes(more: &More) -> Outcome {
    let form = Form::start()?;
    let done = more.classes(form.window("form")?);
    let mut fields = done.fields();
    fields.push(format!("buf={}", whole(&done.buf)));
    Ok(fields)
}

fn form_selector(more: &More, selector: &str) -> Outcome {
    let form = Form::start()?;
    Ok(more.resolve(form.window("form")?, selector, |found| {
        form.handles
            .iter()
            .find(|(_, handle)| **handle == found.0 as isize)
            .map_or_else(|| "other".into(), |(name, _)| name.clone())
    }))
}

fn form_text(more: &More) -> Outcome {
    let mut form = Form::start()?;
    let (parent, control) = (form.window("form")?, form.window("txtFile")?);
    let mut fields = vec!["get:".to_owned()];
    fields.extend(with_buf(&more.text(parent, control)));
    fields.push("set:".into());
    fields.extend(more.write(parent, control, "w2").fields());
    std::thread::sleep(SETTLE);
    fields.push(format!("after=\"{}\"", form.ask("text")?));
    Ok(fields)
}

fn form_select(more: &More) -> Outcome {
    let mut form = Form::start()?;
    let (parent, control) = (form.window("form")?, form.window("cboType")?);
    let mut fields = with_buf(&control_command(
        &more.api,
        parent,
        control,
        "SelectString",
        "B",
    ));
    std::thread::sleep(SETTLE);
    fields.push(format!("after=\"{}\"", form.ask("selected")?));
    Ok(fields)
}

// ---- F8, the Save As dialog ----

/// The visible top-level windows of a thread.
fn windows_of(thread_id: u32) -> Vec<HWND> {
    unsafe extern "system" fn each(window: HWND, found: LPARAM) -> BOOL {
        // SAFETY: `found` is the vector below, alive for the whole enumeration.
        unsafe {
            if IsWindowVisible(window).as_bool() {
                (*(found.0 as *mut Vec<HWND>)).push(window);
            }
        }
        true.into()
    }
    let mut found: Vec<HWND> = Vec::new();
    // SAFETY: the callback only runs during this call, on this thread.
    unsafe {
        let _ = EnumThreadWindows(thread_id, Some(each), LPARAM(&raw mut found as isize));
    }
    found
}

/// Every descendant as `Class:id`, for a prompt whose buttons the plan asks about.
fn ids_of(window: HWND) -> String {
    unsafe extern "system" fn each(child: HWND, found: LPARAM) -> BOOL {
        // SAFETY: as in `windows_of`.
        unsafe { (*(found.0 as *mut Vec<HWND>)).push(child) };
        true.into()
    }
    let mut found: Vec<HWND> = Vec::new();
    // SAFETY: the callback only runs during this call, on this thread.
    unsafe {
        let _ = EnumChildWindows(Some(window), Some(each), LPARAM(&raw mut found as isize));
    }
    let rows: Vec<String> = found
        .into_iter()
        // SAFETY: reads the id of a window; a stale handle gives 0.
        .map(|child| format!("{}:{}", class_of(child), unsafe { GetDlgCtrlID(child) }))
        .collect();
    format!("[{}]", rows.join(","))
}

/// The dialog on its own thread, in a new temporary folder.
struct SaveAs {
    folder: PathBuf,
    thread_id: u32,
    window: isize,
    thread: Option<JoinHandle<Option<PathBuf>>>,
}

/// A folder no earlier run left.
fn new_folder() -> Result<PathBuf, String> {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_nanos());
    let folder = std::env::temp_dir().join(format!("motus-observe-{stamp}"));
    std::fs::create_dir(&folder).map_err(|error| format!("make the folder: {error}"))?;
    Ok(folder)
}

/// Asks with `GetSaveFileNameW` and gives the path the person (here the case) accepted.
fn ask_where(folder: &Path) -> Option<PathBuf> {
    use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize};
    let initial = wide(&folder.to_string_lossy());
    let mut name = wide("start.txt");
    name.resize(1024, 0);
    let mut ask = OPENFILENAMEW {
        lStructSize: size_of::<OPENFILENAMEW>() as u32,
        lpstrInitialDir: PCWSTR(initial.as_ptr()),
        lpstrFile: PWSTR(name.as_mut_ptr()),
        nMaxFile: name.len() as u32,
        Flags: OFN_EXPLORER | OFN_OVERWRITEPROMPT | OFN_NOCHANGEDIR | OFN_DONTADDTORECENT,
        ..Default::default()
    };
    // SAFETY: the strings and the structure outlive the call, which runs its own message loop on
    // this thread; COM is started and ended here, in pairs.
    let accepted = unsafe {
        let com = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let started = com.is_ok();
        if !started {
            println!("F8: COM did not start on the dialog's thread: {com:?}");
        }
        let accepted = GetSaveFileNameW(&mut ask).as_bool();
        if started {
            CoUninitialize();
        }
        accepted
    };
    let len = name.iter().position(|u| *u == 0).unwrap_or(name.len());
    accepted.then(|| PathBuf::from(String::from_utf16_lossy(&name[..len])))
}

impl SaveAs {
    fn open() -> Result<Self, String> {
        let folder = new_folder()?;
        let (ready, started) = mpsc::channel();
        let inside = folder.clone();
        let thread = std::thread::spawn(move || {
            // SAFETY: takes no arguments.
            let _ = ready.send(unsafe { GetCurrentThreadId() });
            let path = ask_where(&inside)?;
            // What a program does with the answer; kept inside the harness's own folder.
            if path.starts_with(&inside) {
                let _ = std::fs::write(&path, b"motus");
            }
            Some(path)
        });
        let mut dialog = Self {
            folder,
            thread_id: started
                .recv_timeout(Duration::from_secs(5))
                .map_err(|_| "the dialog's thread did not start".to_owned())?,
            window: 0,
            thread: Some(thread),
        };
        let limit = Instant::now() + Duration::from_secs(20);
        while Instant::now() < limit {
            if let Some(window) = windows_of(dialog.thread_id)
                .into_iter()
                .find(|window| class_of(*window) == "#32770")
            {
                dialog.window = window.0 as isize;
                // Its folder view loads after the window shows.
                std::thread::sleep(Duration::from_millis(1500));
                return Ok(dialog);
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        Err("the Save As dialog did not appear within 20 s".into())
    }

    fn hwnd(&self) -> HWND {
        HWND(self.window as *mut c_void)
    }

    /// The file-name field: the first of the plan's two selectors that resolves.
    fn field(&self, more: &More) -> Result<(&'static str, HWND), String> {
        ["[ID:1148]", "[CLASS:Edit; INSTANCE:1]"]
            .into_iter()
            .map(|selector| (selector, more.api.handle(self.hwnd(), selector)))
            .find(|(_, found)| !found.0.is_null())
            .ok_or_else(|| "neither [ID:1148] nor [CLASS:Edit; INSTANCE:1] resolves".into())
    }

    fn closed(&self) -> bool {
        let limit = Instant::now() + Duration::from_secs(3);
        while Instant::now() < limit {
            if self.thread.as_ref().is_none_or(JoinHandle::is_finished) {
                return true;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        false
    }

    /// What the closed dialog gave back: a path in the folder, one elsewhere (not written down),
    /// or none. The dialog must have closed.
    fn returned(&mut self) -> String {
        let Some(thread) = self.thread.take_if(|thread| thread.is_finished()) else {
            return "returned=still_open".into();
        };
        match thread.join() {
            Ok(Some(path)) => match path.strip_prefix(&self.folder) {
                Ok(name) => format!("returned=<temp>\\{}", name.display()),
                Err(_) => "returned=elsewhere".into(),
            },
            Ok(None) => "returned=none".into(),
            Err(_) => "returned=panic".into(),
        }
    }

    /// The file's size, or that it is not there.
    fn file(&self, name: &str) -> String {
        match std::fs::metadata(self.folder.join(name)) {
            Ok(about) => format!("file={name}:{}", about.len()),
            Err(_) => format!("file={name}:absent"),
        }
    }

    /// The temporary folder's name never goes into a line: it holds the user's.
    fn clean(&self, fields: Vec<String>) -> Vec<String> {
        let folder = self.folder.to_string_lossy();
        let quoted = folder.replace('\\', "\\\\");
        fields
            .into_iter()
            .map(|field| field.replace(&quoted, "<temp>").replace(&*folder, "<temp>"))
            .collect()
    }
}

impl Drop for SaveAs {
    fn drop(&mut self) {
        let limit = Instant::now() + Duration::from_secs(10);
        while Instant::now() < limit && self.thread.as_ref().is_some_and(|t| !t.is_finished()) {
            for window in windows_of(self.thread_id) {
                // SAFETY: asks a window of this process to close.
                unsafe {
                    let _ = PostMessageW(Some(window), WM_CLOSE, WPARAM(0), LPARAM(0));
                }
            }
            std::thread::sleep(Duration::from_millis(200));
        }
        if let Some(thread) = self.thread.take() {
            if !thread.is_finished() {
                // It ends with this process; its folder may still be in use.
                println!("F8: the dialog did not close within 10 s; its folder is left");
                return;
            }
            let _ = thread.join();
        }
        // The folder this harness made, with what it wrote there.
        let _ = std::fs::remove_dir_all(&self.folder);
    }
}

fn save_classes(more: &More) -> Outcome {
    let dialog = SaveAs::open()?;
    let done = more.classes(dialog.hwnd());
    let classes = whole(&done.buf);
    let mut fields = done.fields();
    let modern = classes.contains("DirectUIHWND");
    fields.push(format!("has_DirectUIHWND={modern}"));
    fields.push(format!("buf={classes}"));
    Ok(dialog.clean(fields))
}

fn save_selector(more: &More, selector: &str) -> Outcome {
    let dialog = SaveAs::open()?;
    Ok(more.resolve(dialog.hwnd(), selector, |found| {
        // SAFETY: reads the id of a window; a stale handle gives 0.
        format!("{}:{}", class_of(found), unsafe { GetDlgCtrlID(found) })
    }))
}

fn save_case(more: &More, case: u8) -> Outcome {
    let mut dialog = SaveAs::open()?;
    let parent = dialog.hwnd();
    let click = |selector: &str| {
        let button = more.api.handle(parent, selector);
        control_click(&more.api, parent, button, "left", 1, CENTER, CENTER).fields()
    };
    let mut fields = Vec::new();
    if case != 6 {
        let (selector, field) = dialog.field(more)?;
        fields.push(format!("field={selector}"));
        match case {
            1 => fields.extend(with_buf(&more.text(parent, field))),
            7 => {
                fields.push("focus:".into());
                fields.extend(more.focus(parent, field).fields());
                std::thread::sleep(SETTLE);
                fields.push("get_focus:".into());
                // SAFETY: the buffer is `len` units and outlives the call.
                fields.extend(with_buf(&void_call(&more.api, |out, len| unsafe {
                    (more.api.focus)(parent, out, len);
                })));
            }
            _ => {
                let name = if case == 5 {
                    "existing.txt"
                } else {
                    "out1.txt"
                };
                let path = dialog.folder.join(name);
                if case == 5 {
                    std::fs::write(&path, b"before!")
                        .map_err(|error| format!("make the existing file: {error}"))?;
                }
                fields.push("set:".into());
                fields.extend(more.write(parent, field, &path.to_string_lossy()).fields());
                std::thread::sleep(SETTLE);
                fields.push("get:".into());
                fields.extend(with_buf(&more.text(parent, field)));
            }
        }
    }
    match case {
        3 => {
            fields.push("click:".into());
            fields.extend(click("[ID:1]"));
            fields.push(format!("dialog_closed={}", dialog.closed()));
            fields.push(dialog.returned());
            fields.push(dialog.file("out1.txt"));
        }
        4 => {
            let button = more.api.handle(parent, "[ID:1]");
            fields.push("is_enabled:".into());
            fields.extend(with_buf(&control_command(
                &more.api,
                parent,
                button,
                "IsEnabled",
                "",
            )));
        }
        5 => {
            fields.push("click:".into());
            fields.extend(click("[ID:1]"));
            fields.push(format!("dialog_closed={}", dialog.closed()));
            let prompt = windows_of(dialog.thread_id)
                .into_iter()
                .find(|window| *window != parent && class_of(*window) == "#32770");
            match prompt {
                Some(prompt) => {
                    let done = more.classes(prompt);
                    fields.push("prompt:".into());
                    fields.extend(done.fields());
                    fields.push(format!("buf={}", whole(&done.buf)));
                    fields.push(format!("ids={}", ids_of(prompt)));
                }
                None => fields.push("prompt=none".into()),
            }
            fields.push(dialog.file("existing.txt"));
        }
        6 => {
            fields.extend(click("[ID:2]"));
            fields.push(format!("dialog_closed={}", dialog.closed()));
            fields.push(dialog.returned());
            fields.push(dialog.file("start.txt"));
        }
        _ => {}
    }
    Ok(dialog.clean(fields))
}

// ---- the run ----

type Case<'a> = (String, Box<dyn Fn(&More) -> Outcome + 'a>);

fn cases_v4() -> Vec<Case<'static>> {
    let mut all: Vec<Case<'static>> = Vec::new();
    for (id, selector) in SELECTORS {
        all.push((
            id.into(),
            Box::new(move |more| selector_case(more, selector)),
        ));
    }
    all.push(("f6-classes".into(), Box::new(form_classes)));
    for (run, name) in ["txtFile", "btnSave", "cboType", "nope"]
        .into_iter()
        .enumerate()
    {
        all.push((
            format!("sel-11.{}", run + 1),
            Box::new(move |more| form_selector(more, &format!("[NAME:{name}]"))),
        ));
    }
    all.push((
        "sel-12".into(),
        Box::new(|more| form_selector(more, "[NAME:txtFile; INSTANCE:2]")),
    ));
    for case in 1..=6u8 {
        for (class, _, _, id, _) in children(Kind::F7) {
            if case >= 5 && !class.to_ascii_lowercase().starts_with("richedit") {
                continue;
            }
            all.push((
                format!("fb-{case} {class}"),
                Box::new(move |more| fallback_case(more, case, id)),
            ));
        }
    }
    all.push(("fb-7".into(), Box::new(form_text)));
    all.push(("fb-8".into(), Box::new(form_select)));
    all.push(("f8-classes".into(), Box::new(save_classes)));
    for (run, selector) in ["[ID:1]", "[ID:2]", "[ID:1148]", "[CLASS:Edit; INSTANCE:1]"]
        .into_iter()
        .enumerate()
    {
        all.push((
            format!("f8-handle.{}", run + 1),
            Box::new(move |more| save_selector(more, selector)),
        ));
    }
    for case in 1..=7u8 {
        all.push((
            format!("sa-{case}"),
            Box::new(move |more| save_case(more, case)),
        ));
    }
    all
}

/// Runs every case and writes each line as it happens, so that a run cut short leaves what it saw;
/// the last line says the run is whole. Gives the number of cases.
fn observe_v4(dll: &Library, path: &Path) -> Result<usize, String> {
    let more = More::bind(dll)?;
    let mut out = std::fs::File::create(path).map_err(|error| format!("the output: {error}"))?;
    let mut keep = |line: &str| {
        println!("{line}");
        writeln!(out, "{line}")
            .and_then(|()| out.sync_data())
            .map_err(|error| format!("write a line: {error}"))
    };
    let mut count = 0;
    for (id, run) in cases_v4() {
        let line = match run(&more) {
            Ok(fields) => format!("{id}: {}", fields.join(" ")),
            Err(why) => format!("{id}: not run: {why}"),
        };
        keep(&line)?;
        count += 1;
    }
    keep(&format!("complete: {count} cases"))?;
    Ok(count)
}

#[test]
#[ignore = "puts AutoItX fixture windows and Save As dialogs on the real desktop; run in the test VM"]
fn observe_autoitx_plan_v4() {
    let path = std::env::var_os("MOTUS_OBSERVE_OUT").map_or_else(
        || std::env::temp_dir().join("observe-v4.txt"),
        PathBuf::from,
    );
    match super::super::with_library(|dll| Ok(observe_v4(dll, &path))) {
        Ok(Ok(count)) => println!("wrote {count} cases to {}", path.display()),
        Ok(Err(why)) => panic!("the harness could not run: {why}"),
        Err(error) => panic!("the AutoItX DLL could not be loaded: {error}"),
    }
}
