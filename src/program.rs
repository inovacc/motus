//! A terminal opened for the agent directly, without Start (BACKLOG M-70, step 3).
//!
//! The agent used to open PowerShell by pressing ctrl+esc, typing its name and pressing enter in
//! the Start search; that search window then stayed as a stale target (BUG-189). Here the program
//! is one of a fixed table, found in the place Windows keeps it, and started in a console of its own
//! without waiting for it to end. No argument is passed: opening a window to type into is not
//! running a command line, which stays refused to `command_run` (src/command.rs).
//!
//! On a machine where Windows Terminal is the default console host, a new console is handed to
//! WindowsTerminal.exe and its window does not belong to the started process (observed 2026-12-16,
//! operation be68ed07). The new window is therefore the first one that was not there before the
//! start and belongs to the started process or to a console host.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

/// The name is not one of [`KNOWN`].
pub(crate) const UNKNOWN: &str = "program_unknown";
/// The name is known and its file is not on this machine.
pub(crate) const NOT_FOUND: &str = "program_not_found";

/// The names the agent may give, each with what it opens.
pub(crate) const KNOWN: [(&str, &str); 4] = [
    ("powershell", "Windows PowerShell 5.1"),
    ("pwsh", "PowerShell 7"),
    ("cmd", "Command Prompt"),
    ("terminal", "Windows Terminal"),
];

/// The processes that own the window of a console started by another program.
const CONSOLE_HOSTS: [&str; 3] = ["windowsterminal.exe", "openconsole.exe", "conhost.exe"];
/// How long the new window is looked for; the program goes on running either way.
const WINDOW_WAIT: Duration = Duration::from_secs(10);
const WINDOW_POLL: Duration = Duration::from_millis(250);

/// Where the program of `name` lives, from the variables of the environment (`lookup`), the first
/// candidate that `exists`. `None` for a name not in [`KNOWN`] or with no file found.
pub(crate) fn locate(
    name: &str,
    lookup: impl Fn(&str) -> Option<String>,
    exists: impl Fn(&PathBuf) -> bool,
) -> Option<PathBuf> {
    let under = |var: &str, rest: &str| lookup(var).map(|root| PathBuf::from(root).join(rest));
    let candidates: Vec<Option<PathBuf>> = match name {
        "powershell" => vec![under(
            "SystemRoot",
            r"System32\WindowsPowerShell\v1.0\powershell.exe",
        )],
        "pwsh" => vec![
            under("ProgramFiles", r"PowerShell\7\pwsh.exe"),
            under("ProgramFiles", r"PowerShell\7-preview\pwsh.exe"),
            under("LOCALAPPDATA", r"Microsoft\WindowsApps\pwsh.exe"),
        ],
        // Not %ComSpec%: it may name any program (Codex on #314).
        "cmd" => vec![under("SystemRoot", r"System32\cmd.exe")],
        "terminal" => vec![under("LOCALAPPDATA", r"Microsoft\WindowsApps\wt.exe")],
        _ => return None,
    };
    candidates.into_iter().flatten().find(|path| exists(path))
}

/// The id of the window the start opened, among those in `after` whose id is not in `before`: the
/// one that belongs to `pid`, else the first that belongs to a console host (a host window is not
/// tied to the child, so it is taken only when the child shows none; Codex on #314). `after` is
/// `(id, pid, executable file name)`.
pub(crate) fn new_window(
    before: &HashSet<i64>,
    after: &[(i64, u32, Option<String>)],
    pid: u32,
) -> Option<i64> {
    let fresh = || after.iter().filter(|(id, _, _)| !before.contains(id));
    fresh()
        .find(|(_, owner, _)| *owner == pid)
        .or_else(|| {
            fresh().find(|(_, _, process)| {
                process
                    .as_deref()
                    .is_some_and(|p| CONSOLE_HOSTS.contains(&p.to_ascii_lowercase().as_str()))
            })
        })
        .map(|(id, _, _)| *id)
}

/// What is started to open `name`, found at `path`. Where Windows Terminal (`wt`) is installed it
/// opens the console in a window of its own (`-w new`): a console started on its own is handed to
/// Windows Terminal, which may open it as a tab of the person's window (BUG-198, 6e9b2a96: the run
/// typed into the operator's terminal). Without Windows Terminal, the program alone in a console of
/// its own. The path comes from the fixed table; no argument comes from the caller.
pub(crate) fn launch(
    name: &str,
    path: &Path,
    wt: Option<&Path>,
    home: Option<&str>,
) -> (PathBuf, Vec<String>) {
    let new_window = || vec!["-w".to_owned(), "new".to_owned()];
    match (name, wt) {
        ("terminal", _) => (path.to_path_buf(), new_window()),
        (_, Some(wt)) => {
            let mut args = new_window();
            args.push("new-tab".to_owned());
            if let Some(home) = home {
                args.extend(["-d".to_owned(), wt_escape(home)]);
            }
            args.push(wt_escape(&path.to_string_lossy()));
            (wt.to_path_buf(), args)
        }
        (_, None) => (path.to_path_buf(), Vec::new()),
    }
}

/// A value for Windows Terminal's command line: `;` separates its commands even inside one argument,
/// so it is written `\;` (Codex on #317; learn.microsoft.com, Windows Terminal command line arguments).
fn wt_escape(value: &str) -> String {
    value.replace(';', r"\;")
}

fn windows_now() -> Vec<(i64, u32, Option<String>)> {
    win32::window::list_windows()
        .map(|all| {
            all.into_iter()
                .map(|w| (w.id.0, w.pid, w.process))
                .collect()
        })
        .unwrap_or_default()
}

/// Opens `name` in a console of its own and answers its process id and the id of its window,
/// without waiting for it to end. Blocking: up to [`WINDOW_WAIT`] while the window appears.
pub(crate) fn start(name: &str) -> Value {
    use std::os::windows::process::CommandExt as _;
    const CREATE_NEW_CONSOLE: u32 = 0x10;
    let refused =
        |code: &'static str, detail: String| crate::code::refusal("program_start", code, detail);
    if !KNOWN.iter().any(|(known, _)| *known == name) {
        let names: Vec<&str> = KNOWN.iter().map(|(known, _)| *known).collect();
        return refused(UNKNOWN, format!("name is one of: {}", names.join(", ")));
    }
    // An execution alias of the Store (wt.exe) is a reparse point that `is_file` does not follow.
    let Some(path) = locate(
        name,
        |var| std::env::var(var).ok(),
        // A regular file; the Store alias is a reparse point that is neither a folder nor a link, so it is a file here (Codex on #314).
        |p| p.symlink_metadata().is_ok_and(|m| m.is_file()),
    ) else {
        return refused(
            NOT_FOUND,
            format!("{name} is not installed on this machine"),
        );
    };
    let wt = locate(
        "terminal",
        |var| std::env::var(var).ok(),
        |p| p.symlink_metadata().is_ok_and(|m| m.is_file()),
    );
    let home = std::env::var("USERPROFILE").ok();
    let (program, args) = launch(name, &path, wt.as_deref(), home.as_deref());
    let before: HashSet<i64> = windows_now().into_iter().map(|(id, _, _)| id).collect();
    let mut command = std::process::Command::new(&program);
    command.args(&args).creation_flags(CREATE_NEW_CONSOLE);
    if let Some(home) = &home {
        command.current_dir(home);
    }
    let child = match command.spawn() {
        Ok(child) => child,
        Err(e) => {
            return json!({ "action": "program_start", "status": "failed", "code": crate::code::FAILED, "detail": format!("{name} did not start: {e}") });
        }
    };
    let pid = child.id();
    // The child is not waited for: it is the person's window from now on.
    drop(child);
    let started = Instant::now();
    let mut window = None;
    while window.is_none() && started.elapsed() < WINDOW_WAIT {
        std::thread::sleep(WINDOW_POLL);
        let after = windows_now();
        // The process that owns the window, not the launcher: wt.exe hands the request over and
        // ends (Codex on #317).
        window = new_window(&before, &after, pid).map(|id| {
            let owner = after
                .iter()
                .find(|(w, _, _)| *w == id)
                .map_or(pid, |(_, owner, _)| *owner);
            (id, owner)
        });
    }
    answer(name, pid, window)
}

/// The answer of a start: the window found and its process, and how to end exactly that window.
/// A console is ended with `windows_close` on its id, as its close button does: never by window
/// title or by ending its process, which for Windows Terminal is every window and tab of the
/// person (BUG-200: a `taskkill` by title ended every session of the machine).
pub(crate) fn answer(name: &str, launcher: u32, window: Option<(i64, u32)>) -> Value {
    match window {
        Some((id, owner)) => json!({
            "action": "program_start", "status": "completed", "code": crate::code::OK,
            "program": name, "pid": owner, "window": id,
            "close": { "tool": "windows_close", "arguments": { "window_id": id } },
            "detail": "to end it: windows_close with this window; never by title, never by ending its process",
        }),
        None => json!({
            "action": "program_start", "status": "completed", "code": crate::code::OK,
            "program": name, "pid": launcher, "window": Value::Null,
            "detail": format!("started; no new window seen in {} s: list the windows", WINDOW_WAIT.as_secs()),
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env(var: &str) -> Option<String> {
        match var {
            "SystemRoot" => Some(r"C:\Windows".into()),
            "ProgramFiles" => Some(r"C:\Program Files".into()),
            "LOCALAPPDATA" => Some(r"C:\Users\u\AppData\Local".into()),
            "ComSpec" => Some(r"C:\Temp\other.exe".into()),
            _ => None,
        }
    }

    #[test]
    fn each_known_name_is_found_in_its_place_and_an_unknown_one_nowhere() {
        let all = |_: &PathBuf| true;
        assert_eq!(
            locate("powershell", env, all),
            Some(PathBuf::from(
                r"C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe"
            ))
        );
        assert_eq!(
            locate("pwsh", env, all),
            Some(PathBuf::from(r"C:\Program Files\PowerShell\7\pwsh.exe"))
        );
        // %ComSpec% names another program here: cmd is still the one Windows keeps (Codex on #314).
        assert_eq!(
            locate("cmd", env, all),
            Some(PathBuf::from(r"C:\Windows\System32\cmd.exe"))
        );
        assert_eq!(
            locate("terminal", env, all),
            Some(PathBuf::from(
                r"C:\Users\u\AppData\Local\Microsoft\WindowsApps\wt.exe"
            ))
        );
        // Only the table: an interpreter by another name or a path is not opened.
        for name in [
            "bash",
            "wsl",
            "",
            r"C:\Windows\System32\cmd.exe",
            "PowerShell",
        ] {
            assert_eq!(locate(name, env, all), None, "{name}");
        }
    }

    /// BUG-200: the answer says how to end exactly the window it opened (windows_close on its id),
    /// so a caller never ends a console by title or by ending Windows Terminal.
    #[test]
    fn a_start_says_how_to_close_its_own_window_and_nothing_else() {
        let reply = answer("pwsh", 10, Some((77, 20)));
        assert_eq!(reply["pid"], 20);
        assert_eq!(reply["window"], 77);
        assert_eq!(reply["close"]["tool"], "windows_close");
        assert_eq!(reply["close"]["arguments"], json!({ "window_id": 77 }));
        assert!(reply["detail"].as_str().unwrap().contains("never by title"));
        // No window seen: nothing to close is offered, and the launcher is the only pid known.
        let none = answer("pwsh", 10, None);
        assert!(none.get("close").is_none(), "{none}");
        assert_eq!(none["pid"], 10);
    }

    #[test]
    fn a_program_not_installed_is_not_found_and_the_next_place_is_tried() {
        assert_eq!(locate("pwsh", env, |_| false), None);
        let only_store = |p: &PathBuf| p.to_string_lossy().contains("WindowsApps");
        assert_eq!(
            locate("pwsh", env, only_store),
            Some(PathBuf::from(
                r"C:\Users\u\AppData\Local\Microsoft\WindowsApps\pwsh.exe"
            ))
        );
        // No SystemRoot: nothing is guessed.
        let no_root = |var: &str| if var == "SystemRoot" { None } else { env(var) };
        assert_eq!(locate("cmd", no_root, |_| true), None);
    }

    #[test]
    fn the_new_window_is_the_childs_or_a_console_hosts_and_never_one_that_was_there() {
        let before: HashSet<i64> = [1, 2].into_iter().collect();
        let host = |id, name: &str| (id, 900, Some(name.to_owned()));
        // The console handed to Windows Terminal (be68ed07): owned by the host, not by the child.
        assert_eq!(
            new_window(&before, &[(1, 7, None), host(5, "WindowsTerminal.exe")], 42),
            Some(5)
        );
        // The child's own window.
        assert_eq!(
            new_window(&before, &[(6, 42, Some("cmd.exe".into()))], 42),
            Some(6)
        );
        // A window that was there before, even the child's or a host's, is not the new one.
        assert_eq!(
            new_window(&before, &[(2, 42, None), host(1, "conhost.exe")], 42),
            None
        );
        // A new host window that came first does not win over the child's own (Codex on #314).
        assert_eq!(
            new_window(&before, &[host(5, "conhost.exe"), (6, 42, None)], 42),
            Some(6)
        );
        // A new window of another program (a notice, a browser) is not taken.
        assert_eq!(
            new_window(&before, &[(9, 77, Some("notepad.exe".into()))], 42),
            None
        );
        assert_eq!(new_window(&before, &[], 42), None);
    }

    /// BUG-198 (6e9b2a96): with Windows Terminal installed, a console is opened in a window of
    /// its own (`-w new`), never handed to the person's window; without it, the program alone.
    #[test]
    fn a_console_opens_in_a_new_window_of_windows_terminal_and_alone_without_it() {
        let wt = PathBuf::from(r"C:\Users\u\AppData\Local\Microsoft\WindowsApps\wt.exe");
        let pwsh = PathBuf::from(r"C:\Program Files\PowerShell\7\pwsh.exe");
        assert_eq!(
            launch("pwsh", &pwsh, Some(&wt), Some(r"C:\Users\u")),
            (
                wt.clone(),
                vec![
                    "-w".to_owned(),
                    "new".into(),
                    "new-tab".into(),
                    "-d".into(),
                    r"C:\Users\u".into(),
                    r"C:\Program Files\PowerShell\7\pwsh.exe".into(),
                ]
            )
        );
        assert_eq!(
            launch(
                "cmd",
                &PathBuf::from(r"C:\Windows\System32\cmd.exe"),
                Some(&wt),
                None
            )
            .1,
            ["-w", "new", "new-tab", r"C:\Windows\System32\cmd.exe"]
        );
        // Windows Terminal itself: a new window, never the last one.
        assert_eq!(
            launch("terminal", &wt, Some(&wt), None),
            (wt.clone(), vec!["-w".to_owned(), "new".into()])
        );
        // A `;` in the home or the path is escaped: Windows Terminal reads it as a new command
        // even inside one argument (Codex on #317).
        assert_eq!(
            launch(
                "cmd",
                &PathBuf::from(r"C:\a;b\cmd.exe"),
                Some(&wt),
                Some(r"C:\Users\x;new-tab")
            )
            .1,
            [
                "-w",
                "new",
                "new-tab",
                "-d",
                r"C:\Users\x\;new-tab",
                r"C:\a\;b\cmd.exe"
            ]
        );
        // No Windows Terminal: the program alone, no argument.
        assert_eq!(
            launch("powershell", &pwsh, None, Some(r"C:\Users\u")),
            (pwsh, Vec::new())
        );
    }
}
