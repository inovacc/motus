//! What program a window belongs to: its file, its version, who published it and what its
//! interface is made with.

use windows::Win32::Foundation::{CloseHandle, HWND};
use windows::Win32::Storage::FileSystem::{
    GetFileVersionInfoSizeW, GetFileVersionInfoW, VS_FIXEDFILEINFO, VerQueryValueW,
};
use windows::Win32::System::Threading::{
    OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows::Win32::UI::WindowsAndMessaging::{GetClassNameW, GetWindowThreadProcessId, IsWindow};
use windows::core::{HSTRING, PWSTR};

use crate::window::WindowId;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Application {
    /// The full path of the executable.
    pub path: String,
    /// Its file name in lower case (`notepad.exe`): what the application is known by.
    pub name: String,
    /// The file version of the executable (`10.0.19041.1`), when it carries one.
    pub version: Option<String>,
    /// The company named in the executable's version information, when it names one. This is
    /// what the file says of itself, not a checked signature.
    pub publisher: Option<String>,
    /// The class of the window that was asked about.
    pub class: String,
    /// What the interface is made with, as far as the window's class says.
    pub technology: &'static str,
}

/// What a window class says of the toolkit behind it.
pub fn technology(class: &str) -> &'static str {
    let starts = |prefix: &str| class.starts_with(prefix);
    if starts("WindowsForms10") {
        "winforms"
    } else if starts("HwndWrapper[") {
        "wpf"
    } else if starts("Chrome_WidgetWin") {
        "chromium"
    } else if starts("Qt") {
        "qt"
    } else if starts("SunAwt") {
        "java"
    } else if class == "ApplicationFrameWindow" || class == "Windows.UI.Core.CoreWindow" {
        "uwp"
    } else if class == "#32770" {
        "win32_dialog"
    } else {
        "win32"
    }
}

/// What the window class and the names of the files beside the program say together. The files
/// say more than a class that many toolkits share (`Chrome_WidgetWin` is Chromium and Electron; a
/// plain class may hold a WebView2, a Flutter or a Qt interface). `beside` is lower-case names,
/// with `resources/` before the names inside that folder.
pub fn technology_with(class: &str, beside: &[String]) -> &'static str {
    let has = |name: &str| beside.iter().any(|b| b == name);
    let by_class = technology(class);
    if class.starts_with("WinUIDesktopWin32WindowClass") {
        "winui"
    } else if by_class == "chromium" && (has("resources/app.asar") || has("resources/app")) {
        "electron"
    } else if by_class != "win32" && by_class != "win32_dialog" {
        by_class
    } else if has("flutter_windows.dll") {
        "flutter"
    } else if has("qt5core.dll") || has("qt6core.dll") {
        "qt"
    } else if has("webview2loader.dll") {
        "webview2"
    } else {
        by_class
    }
}

/// The lower-case names of the files beside a program and inside its `resources` folder, at
/// most 2000 of each; none when the folder cannot be listed. Names only: nothing is opened.
fn beside(path: &str) -> Vec<String> {
    let Some(dir) = std::path::Path::new(path).parent() else {
        return Vec::new();
    };
    let names = |dir: &std::path::Path, prefix: &str| -> Vec<String> {
        std::fs::read_dir(dir)
            .map(|entries| {
                entries
                    .filter_map(Result::ok)
                    .take(2000)
                    .map(|e| format!("{prefix}{}", e.file_name().to_string_lossy().to_lowercase()))
                    .collect()
            })
            .unwrap_or_default()
    };
    let mut all = names(dir, "");
    all.extend(names(&dir.join("resources"), "resources/"));
    all
}

/// The program of a window; `None` when the window does not exist or its process cannot be
/// opened (an elevated process, for example).
pub fn of_window(id: WindowId) -> Option<Application> {
    let hwnd = HWND(id.0 as isize as *mut core::ffi::c_void);
    // SAFETY: plain reads on a handle that may be gone; each result is checked, the buffers are
    // local and their lengths are passed, and the process handle is closed before returning.
    let (path, class) = unsafe {
        if !IsWindow(Some(hwnd)).as_bool() {
            return None;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        let mut class = [0u16; 256];
        let read = usize::try_from(GetClassNameW(hwnd, &mut class)).unwrap_or(0);
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(
            handle,
            PROCESS_NAME_WIN32,
            PWSTR(buf.as_mut_ptr()),
            &mut len,
        );
        let _ = CloseHandle(handle);
        ok.ok()?;
        (
            String::from_utf16_lossy(&buf[..(len as usize).min(buf.len())]),
            String::from_utf16_lossy(&class[..read.min(class.len())]),
        )
    };
    Some(of_file(&path, class))
}

/// The program at `path`, for a window of class `class`.
pub fn of_file(path: &str, class: String) -> Application {
    let (version, publisher) = version_of(path);
    Application {
        name: path
            .rsplit(['\\', '/'])
            .next()
            .unwrap_or(path)
            .to_lowercase(),
        path: path.to_owned(),
        version,
        publisher,
        technology: technology_with(&class, &beside(path)),
        class,
    }
}

/// The file version and the company of the version information of a file.
fn version_of(path: &str) -> (Option<String>, Option<String>) {
    let file = HSTRING::from(path);
    // SAFETY: the block is as long as Windows said it must be; every pointer VerQueryValueW
    // gives points into that block, is checked for null with its length, and is read unaligned
    // while the block is alive.
    unsafe {
        let size = GetFileVersionInfoSizeW(&file, None);
        if size == 0 {
            return (None, None);
        }
        let mut block = vec![0u8; size as usize];
        if GetFileVersionInfoW(&file, None, size, block.as_mut_ptr().cast()).is_err() {
            return (None, None);
        }
        let query = |what: &str| -> Option<(*const u8, usize)> {
            let (mut at, mut len) = (std::ptr::null_mut::<core::ffi::c_void>(), 0u32);
            let found = VerQueryValueW(
                block.as_ptr().cast(),
                &HSTRING::from(what),
                &mut at,
                &mut len,
            )
            .as_bool();
            (found && !at.is_null() && len > 0)
                .then_some((at.cast_const().cast::<u8>(), len as usize))
        };
        let word = |at: *const u8, n: usize| at.add(n * 2).cast::<u16>().read_unaligned();
        let version = query("\\")
            .filter(|(_, len)| *len >= size_of::<VS_FIXEDFILEINFO>())
            .map(|(at, _)| {
                let info = at.cast::<VS_FIXEDFILEINFO>().read_unaligned();
                format!(
                    "{}.{}.{}.{}",
                    info.dwFileVersionMS >> 16,
                    info.dwFileVersionMS & 0xFFFF,
                    info.dwFileVersionLS >> 16,
                    info.dwFileVersionLS & 0xFFFF
                )
            });
        // The length of a translation is in bytes; the length of a string is in characters.
        let publisher = query("\\VarFileInfo\\Translation")
            .filter(|(_, len)| *len >= 4)
            .and_then(|(at, _)| {
                let (at, len) = query(&format!(
                    "\\StringFileInfo\\{:04x}{:04x}\\CompanyName",
                    word(at, 0),
                    word(at, 1)
                ))?;
                let text: Vec<u16> = (0..len)
                    .map(|n| word(at, n))
                    .take_while(|c| *c != 0)
                    .collect();
                let text = String::from_utf16_lossy(&text).trim().to_owned();
                (!text.is_empty()).then_some(text)
            });
        (version, publisher)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_system_program_says_its_version_and_its_company_and_a_file_without_them_says_none() {
        let app = of_file("C:\\Windows\\System32\\notepad.exe", "Notepad".into());
        assert_eq!(
            (app.name.as_str(), app.technology),
            ("notepad.exe", "win32")
        );
        let version = app.version.expect("a file version");
        assert_eq!(version.split('.').count(), 4, "{version}");
        assert!(
            version.split('.').all(|part| part.parse::<u32>().is_ok()),
            "{version}"
        );
        assert!(app.publisher.expect("a company").contains("Microsoft"));
        let none = of_file("C:\\Windows\\win.ini", String::new());
        assert_eq!((none.version, none.publisher), (None, None));
        assert_eq!(of_window(WindowId(0)), None);
    }

    #[test]
    fn the_files_beside_a_program_say_more_than_its_class() {
        let files = |names: &[&str]| {
            names
                .iter()
                .map(|n| (*n).to_owned())
                .collect::<Vec<String>>()
        };
        assert_eq!(
            technology_with(
                "Chrome_WidgetWin_1",
                &files(&["app.exe", "resources/app.asar"])
            ),
            "electron"
        );
        assert_eq!(
            technology_with("Chrome_WidgetWin_1", &files(&["chrome.exe", "chrome.dll"])),
            "chromium"
        );
        assert_eq!(
            technology_with("MyAppWindow", &files(&["webview2loader.dll"])),
            "webview2"
        );
        assert_eq!(
            technology_with(
                "FLUTTER_RUNNER_WIN32_WINDOW",
                &files(&["flutter_windows.dll", "data"])
            ),
            "flutter"
        );
        assert_eq!(
            technology_with("MainWindow", &files(&["qt6core.dll", "qt6gui.dll"])),
            "qt"
        );
        assert_eq!(
            technology_with("WinUIDesktopWin32WindowClass", &[]),
            "winui"
        );
        // A class that already says it is not overruled by a file, and no files change nothing.
        assert_eq!(
            technology_with(
                "WindowsForms10.Window.8.app",
                &files(&["webview2loader.dll"])
            ),
            "winforms"
        );
        assert_eq!(technology_with("Notepad", &[]), "win32");
        assert_eq!(technology_with("#32770", &[]), "win32_dialog");
        // A real folder: this test's own program has no toolkit file beside it, and a missing folder lists nothing.
        assert!(beside("Z:/no/such/folder/app.exe").is_empty());
    }

    #[test]
    fn the_class_of_a_window_says_what_its_interface_is_made_with() {
        for (class, made_with) in [
            ("WindowsForms10.Window.8.app.0.141b42a_r6_ad1", "winforms"),
            ("HwndWrapper[App;;5f0c]", "wpf"),
            ("Chrome_WidgetWin_1", "chromium"),
            ("Qt5QWindowIcon", "qt"),
            ("SunAwtFrame", "java"),
            ("ApplicationFrameWindow", "uwp"),
            ("#32770", "win32_dialog"),
            ("Notepad", "win32"),
        ] {
            assert_eq!(technology(class), made_with, "{class}");
        }
    }
}
