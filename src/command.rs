//! A program started for a caller: arguments as a list, a time limit, its output kept as evidence.
//!
//! There is no shell string. The program and each argument go to the system as they are given, and
//! a command interpreter (`cmd`, `powershell`, `bash`, ...) is refused as the program: a line for
//! an interpreter is a shell string by another door. A command that was read from a screen, a page
//! or a document is not run for that reason; that rule is the caller's and the model's, this code
//! only keeps what was run.
//!
//! The record keeps the program and its arguments as given. A secret does not belong in an
//! argument. What is given on standard input and the values of the variables are not kept: the
//! record has the number of bytes of the input and the names of the variables.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

pub(crate) const NOT_FOUND: &str = "command_not_found";
pub(crate) const NOT_STARTED: &str = "command_not_started";
pub(crate) const TIMEOUT: &str = "command_timeout";
pub(crate) const SHELL: &str = "shell_not_allowed";
pub(crate) const NOT_ALLOWED: &str = "program_not_allowed";
/// A program that restarts, shuts down, signs out or disconnects the session: only the person
/// ends it (BUG-156).
pub(crate) const ENDS_SESSION: &str = "program_ends_session";
/// Those programs, by file stem.
const SESSION_ENDERS: [&str; 3] = ["shutdown", "logoff", "tsdiscon"];

const INTERPRETERS: [&str; 9] = [
    "cmd",
    "powershell",
    "pwsh",
    "bash",
    "sh",
    "wsl",
    "wscript",
    "cscript",
    "mshta",
];
/// What an answer carries of each stream unless all of it is asked for.
const TAIL_LINES: usize = 40;
const TAIL_CHARS: usize = 4_000;
const FULL_CHARS: usize = 65_536;

pub(crate) struct Request {
    pub(crate) program: String,
    pub(crate) args: Vec<String>,
    pub(crate) cwd: Option<String>,
    pub(crate) timeout: Duration,
    /// The whole output (up to 65536 characters of each stream) instead of its end.
    pub(crate) full: bool,
    /// What the program reads on its standard input; then the input is closed.
    pub(crate) stdin: Option<String>,
    /// Variables added to the program's environment.
    pub(crate) env: std::collections::BTreeMap<String, String>,
}

/// Why the request is not one to run, if it is not.
pub(crate) fn invalid(request: &Request) -> Option<(&'static str, String)> {
    let bad = |text: &str, most: usize| {
        text.is_empty() || text.chars().count() > most || text.contains('\0')
    };
    if bad(&request.program, 1024) {
        return Some((
            crate::code::INVALID,
            "program is 1 to 1024 characters".into(),
        ));
    }
    if request.args.len() > 128
        || request
            .args
            .iter()
            .any(|a| a.chars().count() > 8192 || a.contains('\0'))
    {
        return Some((
            crate::code::INVALID,
            "at most 128 arguments of at most 8192 characters".into(),
        ));
    }
    if request
        .stdin
        .as_ref()
        .is_some_and(|text| text.chars().count() > FULL_CHARS)
    {
        return Some((
            crate::code::INVALID,
            "stdin is at most 65536 characters".into(),
        ));
    }
    let bad_variable = |(name, value): (&String, &String)| {
        bad(name, 128) || name.contains('=') || value.chars().count() > 8192 || value.contains('\0')
    };
    if request.env.len() > 32 || request.env.iter().any(bad_variable) {
        return Some((
            crate::code::INVALID,
            "env is at most 32 variables: a name of 1 to 128 characters without =, a value of at most 8192".into(),
        ));
    }
    let name = Path::new(&request.program)
        .file_stem()
        .map(|stem| stem.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    // rundll32 with user32's LockWorkStation locks the screen in front of the person (Codex).
    let locks = name == "rundll32"
        && request
            .args
            .iter()
            .any(|a| a.to_ascii_lowercase().contains("lockworkstation"));
    if SESSION_ENDERS.contains(&name.as_str()) || locks {
        return Some((
            ENDS_SESSION,
            format!(
                "{name} restarts, shuts down, signs out, locks or disconnects the session; only the person \
                 does that, and nothing was started"
            ),
        ));
    }
    if INTERPRETERS.contains(&name.as_str()) {
        return Some((
            SHELL,
            format!(
                "{name} is a command interpreter; name the program itself and give its arguments as a list"
            ),
        ));
    }
    let cwd = request
        .cwd
        .as_ref()
        .filter(|cwd| !Path::new(cwd).is_dir())?;
    Some((crate::code::INVALID, format!("cwd {cwd} is not a folder")))
}

/// The end of `text`: its last lines, within a number of characters, and whether anything was
/// left out.
fn tail(text: &str, lines: usize, chars: usize) -> (String, bool) {
    let kept: Vec<&str> = text
        .lines()
        .rev()
        .take(lines)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    let mut out = kept.join("\n");
    let mut cut = kept.len() < text.lines().count();
    if out.chars().count() > chars {
        out = out
            .chars()
            .rev()
            .take(chars)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect();
        cut = true;
    }
    (out, cut)
}

fn stream(path: &Path, full: bool) -> Value {
    let bytes = std::fs::read(path).unwrap_or_default();
    let text = String::from_utf8_lossy(&bytes);
    let (shown, cut) = if full {
        tail(&text, usize::MAX, FULL_CHARS)
    } else {
        tail(&text, TAIL_LINES, TAIL_CHARS)
    };
    json!({ "bytes": bytes.len(), "text": shown, "cut": cut, "file": path })
}

/// Runs the request and waits for its end. `folder` receives the two output files and the record,
/// named after `id`. Blocks: call it off the async threads.
pub(crate) fn run(request: &Request, folder: &Path, id: &str) -> Value {
    let refusal =
        |code: &'static str, detail: String| crate::code::refusal("command_run", code, detail);
    if let Some((code, detail)) = invalid(request) {
        return refusal(code, detail);
    }
    let file = |what: &str| -> PathBuf { folder.join(format!("{id}-command-{what}")) };
    let (out_path, err_path, record_path) =
        (file("stdout.txt"), file("stderr.txt"), file("record.json"));
    let opened = std::fs::create_dir_all(folder).and_then(|()| {
        Ok((
            std::fs::File::create(&out_path)?,
            std::fs::File::create(&err_path)?,
        ))
    });
    let (out, err) = match opened {
        Ok(files) => files,
        Err(e) => {
            return failed(
                NOT_STARTED,
                format!("the output files in {}: {e}", folder.display()),
            );
        }
    };
    let mut command = Command::new(&request.program);
    let input = if request.stdin.is_some() {
        Stdio::piped()
    } else {
        Stdio::null()
    };
    command
        .args(&request.args)
        .envs(&request.env)
        .stdin(input)
        .stdout(out)
        .stderr(err);
    if let Some(cwd) = &request.cwd {
        command.current_dir(cwd);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    let began = Instant::now();
    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(e) => {
            let _ = (
                std::fs::remove_file(&out_path),
                std::fs::remove_file(&err_path),
            );
            return if e.kind() == std::io::ErrorKind::NotFound {
                refusal(
                    NOT_FOUND,
                    format!("there is no program {}", request.program),
                )
            } else {
                failed(NOT_STARTED, format!("{}: {e}", request.program))
            };
        }
    };
    // The input is written from its own thread and then closed: a program that does not read
    // cannot hold the wait for its end.
    if let (Some(text), Some(mut pipe)) = (request.stdin.clone(), child.stdin.take()) {
        std::thread::spawn(move || {
            use std::io::Write as _;
            let _ = pipe.write_all(text.as_bytes());
        });
    }
    let exit = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status.code()),
            Ok(None) if began.elapsed() < request.timeout => {
                std::thread::sleep(Duration::from_millis(25))
            }
            _ => {
                kill_tree(child.id());
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
        }
    };
    let elapsed_ms = u64::try_from(began.elapsed().as_millis()).unwrap_or(u64::MAX);
    let mut report = match exit {
        Some(code) => {
            json!({ "action": "command_run", "status": "completed", "code": crate::code::OK, "exit_code": code })
        }
        None => failed(
            TIMEOUT,
            format!(
                "ended by Motus after {} ms with its children",
                request.timeout.as_millis()
            ),
        ),
    };
    report["elapsed_ms"] = json!(elapsed_ms);
    report["stdout"] = stream(&out_path, request.full);
    report["stderr"] = stream(&err_path, request.full);
    let record = json!({
        "program": request.program, "args": request.args, "cwd": request.cwd,
        "timeout_ms": u64::try_from(request.timeout.as_millis()).unwrap_or(u64::MAX),
        "status": report["status"], "code": report["code"], "exit_code": report.get("exit_code"),
        "elapsed_ms": elapsed_ms,
        "stdin_bytes": request.stdin.as_ref().map(String::len),
        "env_names": request.env.keys().collect::<Vec<_>>(),
        "stdout_bytes": report["stdout"]["bytes"], "stderr_bytes": report["stderr"]["bytes"],
    });
    report["record"] = match std::fs::write(&record_path, record.to_string()) {
        Ok(()) => json!({ "stored": true, "file": record_path }),
        Err(e) => json!({ "stored": false, "detail": e.to_string() }),
    };
    report
}

fn failed(code: &'static str, detail: String) -> Value {
    json!({ "action": "command_run", "status": "failed", "code": code, "detail": detail })
}

/// Ends the process and what it started.
fn kill_tree(pid: u32) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        let _ = Command::new("taskkill")
            .args(["/PID", &pid.to_string(), "/T", "/F"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(0x0800_0000)
            .status();
    }
    #[cfg(not(windows))]
    let _ = pid;
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    fn folder(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("motus-command-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    fn request(program: &str, args: &[&str]) -> Request {
        Request {
            program: program.into(),
            args: args.iter().map(|a| (*a).to_owned()).collect(),
            cwd: None,
            timeout: Duration::from_secs(20),
            full: false,
            stdin: None,
            env: std::collections::BTreeMap::new(),
        }
    }

    #[test]
    fn a_program_reads_what_it_is_given_on_stdin_and_the_variables_added_and_the_record_keeps_neither()
     {
        let dir = folder("input");
        let mut sorted = request("sort.exe", &[]);
        sorted.stdin = Some("pear\r\napple\r\n".into());
        let report = run(&sorted, &dir, "d1");
        assert_eq!(report["exit_code"], 0, "{report}");
        let lines: Vec<&str> = report["stdout"]["text"].as_str().unwrap().lines().collect();
        assert_eq!(lines, ["apple", "pear"], "{report}");
        // `where $NAME:file` looks in the folders the variable NAME holds.
        let mut found = request("where.exe", &["$MOTUS_TEST_DIR:win.ini"]);
        assert_ne!(
            run(&found, &dir, "d2")["exit_code"],
            0,
            "without the variable there is nothing to find"
        );
        found
            .env
            .insert("MOTUS_TEST_DIR".into(), "C:\\Windows".into());
        let report = run(&found, &dir, "d3");
        assert_eq!(report["exit_code"], 0, "{report}");
        assert!(
            report["stdout"]["text"]
                .as_str()
                .unwrap()
                .to_lowercase()
                .contains("c:\\windows\\win.ini"),
            "{report}"
        );
        let kept = |id: &str| {
            std::fs::read_to_string(dir.join(format!("{id}-command-record.json"))).unwrap()
        };
        assert!(
            kept("d1").contains("\"stdin_bytes\":13") && !kept("d1").contains("pear"),
            "{}",
            kept("d1")
        );
        assert!(
            kept("d3").contains("MOTUS_TEST_DIR") && !kept("d3").to_lowercase().contains("windows"),
            "{}",
            kept("d3")
        );
        let mut bad = request("whoami.exe", &[]);
        bad.env.insert("A=B".into(), "x".into());
        assert_eq!(run(&bad, &dir, "d4")["code"], "invalid");
        let mut long = request("whoami.exe", &[]);
        long.stdin = Some("x".repeat(65_537));
        assert_eq!(run(&long, &dir, "d5")["code"], "invalid");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_program_runs_with_its_arguments_as_given_and_its_output_and_exit_code_come_back() {
        let dir = folder("ok");
        // An argument with a space and an `&` reaches the program as one argument: no shell read it.
        let report = run(
            &request(
                "findstr.exe",
                &["/C:no such text & more", "C:\\Windows\\win.ini"],
            ),
            &dir,
            "a1",
        );
        assert_eq!(report["status"], "completed", "{report}");
        assert_eq!(report["code"], "ok");
        assert_eq!(report["exit_code"], 1, "findstr found nothing: {report}");
        let report = run(&request("whoami.exe", &[]), &dir, "a2");
        assert_eq!(report["exit_code"], 0, "{report}");
        assert!(report["stdout"]["bytes"].as_u64().unwrap() > 0);
        assert_eq!(report["stdout"]["cut"], false);
        let kept = std::fs::read_to_string(dir.join("a2-command-stdout.txt")).unwrap();
        assert_eq!(
            kept.trim(),
            report["stdout"]["text"].as_str().unwrap().trim()
        );
        let record: Value = serde_json::from_str(
            &std::fs::read_to_string(dir.join("a2-command-record.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(record["program"], "whoami.exe");
        assert_eq!(record["exit_code"], 0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_program_that_does_not_end_in_time_is_ended_with_its_children_and_says_command_timeout() {
        let dir = folder("slow");
        let mut slow = request("ping.exe", &["-n", "30", "127.0.0.1"]);
        slow.timeout = Duration::from_millis(1500);
        let began = Instant::now();
        let report = run(&slow, &dir, "b1");
        assert_eq!(report["status"], "failed", "{report}");
        assert_eq!(report["code"], TIMEOUT);
        assert!(
            // The program would end by itself after 29 s; a loaded machine takes seconds to end the
            // tree (BUG-337).
            began.elapsed() < Duration::from_secs(25),
            "the wait ended with the limit"
        );
        assert!(
            report["stdout"]["bytes"].as_u64().unwrap() > 0,
            "what it wrote before is kept: {report}"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// BUG-156: the session is the person's. Checked on the request alone: this test never
    /// starts a process, so a broken rule cannot restart the machine running it.
    #[test]
    fn a_program_that_ends_the_session_is_refused_before_anything_starts() {
        for ender in [
            "shutdown",
            "C:\\Windows\\System32\\SHUTDOWN.EXE",
            "logoff.exe",
            "tsdiscon",
        ] {
            let refused = invalid(&request(ender, &["/r", "/t", "0"]));
            assert_eq!(refused.map(|(code, _)| code), Some(ENDS_SESSION), "{ender}");
        }
        let locks = invalid(&request("rundll32.exe", &["user32.dll,LockWorkStation"]));
        assert_eq!(locks.map(|(code, _)| code), Some(ENDS_SESSION));
        assert_eq!(
            invalid(&request("rundll32.exe", &["shell32.dll,Control_RunDLL"])),
            None
        );
        assert_eq!(invalid(&request("whoami.exe", &[])), None);
    }

    #[test]
    fn an_interpreter_a_missing_program_and_a_bad_request_are_refused_and_nothing_runs() {
        let dir = folder("refused");
        for shell in [
            "cmd",
            "cmd.exe",
            "C:\\Windows\\System32\\CMD.EXE",
            "powershell",
            "pwsh.exe",
            "bash",
        ] {
            let report = run(&request(shell, &["/c", "echo hi"]), &dir, "c1");
            assert_eq!(report["status"], "refused", "{shell}: {report}");
            assert_eq!(report["code"], SHELL, "{shell}");
        }
        let report = run(&request("no-such-program-motus.exe", &[]), &dir, "c2");
        assert_eq!(report["code"], NOT_FOUND, "{report}");
        assert_eq!(report["status"], "refused");
        assert_eq!(run(&request("", &[]), &dir, "c3")["code"], "invalid");
        let mut away = request("whoami.exe", &[]);
        away.cwd = Some("C:\\no\\such\\folder".into());
        assert_eq!(run(&away, &dir, "c4")["code"], "invalid");
        assert!(
            !dir.join("c2-command-stdout.txt").exists(),
            "a refused command leaves no output file"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_answer_carries_the_end_of_a_long_output_and_says_it_was_cut() {
        let text: String = (1..=100).map(|n| format!("line {n}\n")).collect();
        let (shown, cut) = tail(&text, 40, 4000);
        assert!(cut);
        assert!(
            shown.starts_with("line 61") && shown.ends_with("line 100"),
            "{shown}"
        );
        assert_eq!(tail("one\ntwo", 40, 4000), ("one\ntwo".to_owned(), false));
        let (shown, cut) = tail(&"x".repeat(5000), 40, 4000);
        assert!(cut);
        assert_eq!(shown.len(), 4000);
    }
}
