//! G10 of the design, end to end: with `motus run` up, a call made through `motus mcp stdio` is
//! served by that one engine, so it is refused under the emergency stop and the step is
//! recorded by that engine with the caller. Then without `motus run`, `motus mcp stdio` has its
//! own engine and says so.
//!
//! Every program here runs with `MOTUS_HOME` in a temp folder, so it has its own data and its own
//! control pipe. Nothing sends input, moves the pointer, reads the screen or records: the
//! emergency stop is on from the marker file before the programs start, recording and the border are off,
//! and the only tool called is `mouse_move`, which both refuse.

use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

const WAIT: Duration = Duration::from_secs(60);

/// Kills its program when it goes out of scope, also on a failed assertion.
struct Program(Child);

impl Drop for Program {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// A data folder with the emergency stop on, and the settings that keep the programs from doing
/// anything with the desktop.
fn home(port: u16) -> tempfile::TempDir {
    let dir = tempfile::tempdir().expect("tempdir");
    std::fs::write(dir.path().join("emergency_stop"), b"on\n").expect("marker");
    std::fs::write(
        dir.path().join("config.toml"),
        format!(
            "[server]\nport = {port}\n\
             [indicator]\nborder_pixels = 0\n[recording]\nenabled = false\n"
        ),
    )
    .expect("config");
    dir
}

/// A port nobody listens on now.
fn free_port() -> u16 {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
    listener.local_addr().expect("addr").port()
}

fn motus(home: &Path, args: &[&str]) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_motus"));
    command
        .args(args)
        .env("MOTUS_HOME", home)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    command
}

/// Every line a reader yields, delivered to a channel, so a wait has a limit.
fn lines_of(read: impl std::io::Read + Send + 'static) -> Receiver<String> {
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        for line in BufReader::new(read).lines().map_while(Result::ok) {
            if tx.send(line).is_err() {
                break;
            }
        }
    });
    rx
}

/// Waits for a line that holds `needle`.
fn wait_for(rx: &Receiver<String>, needle: &str) -> String {
    let until = Instant::now() + WAIT;
    while let Some(left) = until.checked_duration_since(Instant::now()) {
        match rx.recv_timeout(left) {
            Ok(line) if line.contains(needle) => return line,
            Ok(_) => {}
            Err(_) => break,
        }
    }
    panic!("no line with {needle:?} in time");
}

/// Includes the child error stream when a program closes stdout before its startup line.
fn wait_for_with_stderr(rx: &Receiver<String>, stderr: &Receiver<String>, needle: &str) -> String {
    let until = Instant::now() + WAIT;
    while let Some(left) = until.checked_duration_since(Instant::now()) {
        match rx.recv_timeout(left) {
            Ok(line) if line.contains(needle) => return line,
            Ok(_) => {}
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                let mut errors = Vec::new();
                while let Ok(line) = stderr.recv_timeout(Duration::from_millis(250)) {
                    errors.push(line);
                }
                panic!(
                    "stdout closed before {needle:?}; stderr: {}",
                    errors.join("\\n")
                );
            }
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => break,
        }
    }
    panic!("no line with {needle:?} in time");
}

/// FNV-1a 64: the test's own copy of the rule for a sandboxed pipe's name, so the name is checked
/// against the program rather than taken from it.
fn fnv1a(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325u64, |hash, byte| {
        (hash ^ u64::from(*byte)).wrapping_mul(0x0000_0100_0000_01b3)
    })
}

/// Waits until the pipe of the sandbox `home` is listed under `\\.\pipe\`.
fn wait_for_pipe(home: &Path) {
    let sid = win32::session::user_sid().expect("sid");
    // The rule: the canonical path of the folder, lower-cased, with `\` separators, without the
    // verbatim prefix or a trailing separator.
    let canonical = std::fs::canonicalize(home).expect("the folder exists");
    let spelled = canonical
        .to_string_lossy()
        .to_lowercase()
        .replace('/', r"\");
    let spelled = spelled.strip_prefix(r"\\?\").unwrap_or(&spelled);
    let wanted = format!(
        "motus-control-{sid}-{:016x}",
        fnv1a(spelled.trim_end_matches('\\').as_bytes())
    );
    let until = Instant::now() + WAIT;
    while Instant::now() < until {
        let listed = std::fs::read_dir(r"\\.\pipe\").expect("the pipe directory");
        if listed
            .filter_map(Result::ok)
            .any(|entry| entry.file_name().to_string_lossy() == wanted)
        {
            return;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    panic!("the pipe {wanted} never appeared");
}

/// An MCP client over a program's stdin and stdout.
struct Mcp {
    stdin: ChildStdin,
    replies: Receiver<String>,
    id: u32,
}

impl Mcp {
    fn send(&mut self, message: &Value) {
        writeln!(self.stdin, "{message}").expect("write to the program");
        self.stdin.flush().expect("flush");
    }

    fn ask(&mut self, method: &str, params: Value) -> Value {
        self.id += 1;
        let id = self.id;
        self.send(&json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }));
        let until = Instant::now() + WAIT;
        while let Some(left) = until.checked_duration_since(Instant::now()) {
            let line = self.replies.recv_timeout(left).expect("a reply in time");
            let reply: Value = serde_json::from_str(&line).expect("json-rpc");
            if reply["id"] == json!(id) {
                return reply;
            }
        }
        panic!("no reply to {method}");
    }

    fn start(&mut self) {
        let init = self.ask(
            "initialize",
            json!({
                "protocolVersion": "2025-06-18",
                "capabilities": {},
                "clientInfo": { "name": "control-test", "version": "0" }
            }),
        );
        assert_eq!(init["result"]["serverInfo"]["name"], "motus");
        self.send(&json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }));
    }

    fn tool_names(&mut self) -> Vec<String> {
        let listed = self.ask("tools/list", json!({}));
        let mut names: Vec<String> = listed["result"]["tools"]
            .as_array()
            .expect("tools")
            .iter()
            .filter_map(|t| t["name"].as_str().map(str::to_owned))
            .collect();
        names.sort();
        names
    }

    /// The report of `mouse_move` to (1, 1): refused, so nothing moves.
    fn refused_move(&mut self) -> Value {
        let reply = self.ask(
            "tools/call",
            json!({ "name": "mouse_move", "arguments": { "x": 1, "y": 1 } }),
        );
        let text = reply["result"]["content"][0]["text"]
            .as_str()
            .unwrap_or_else(|| panic!("no text in {reply}"));
        serde_json::from_str(text).expect("the report is JSON")
    }
}

fn the_tool_list() -> Vec<String> {
    let mut names: Vec<String> = [
        "clipboard_read",
        "clipboard_copy",
        "clipboard_paste",
        "clipboard_history",
        "command_run",
        "status",
        "windows_control_text",
        "windows_inspect",
        "windows_list",
        "screen_capture",
        "screen_compare",
        "mouse_move",
        "mouse_click",
        "mouse_double_click",
        "keyboard_type_text",
        "motus_agents",
        "motus_callers",
        "motus_cancel",
        "motus_capabilities",
        "motus_jobs",
        "motus_learning",
        "motus_memory",
        "motus_message",
        "motus_notices",
        "motus_remember",
        "motus_schedule",
        "motus_skills",
        "motus_trail",
        "motus_execute",
        "motus_operation",
        "motus_submit",
        "motus_mission_submit",
        "keyboard_type_file",
        "mouse_scroll",
        "mouse_drag",
        "keyboard_press_keys",
        "wait",
        "wait_change",
        "actions_status",
        "actions_history",
        "windows_activate",
        "windows_minimize",
        "windows_set_state",
        "windows_move",
        "windows_close",
        "windows_control_act",
        "windows_set_topmost",
        "app_identify",
        "app_knowledge",
        "app_remember",
        "files_apply",
        "files_inventory",
        "files_plan",
        "files_rollback",
        "keyboard_hold_keys",
        "desktop_acquire",
        "desktop_release",
        "desktop_queue",
    ]
    .map(str::to_owned)
    .to_vec();
    names.sort();
    names
}

/// The steps of a data folder, one JSON value per line.
fn steps(home: &Path) -> Vec<Value> {
    std::fs::read_to_string(home.join("steps.jsonl"))
        .unwrap_or_default()
        .lines()
        .filter_map(|line| serde_json::from_str(line).ok())
        .collect()
}

#[test]
fn a_stdio_server_forwards_to_the_running_motus_and_has_its_own_engine_without_one() {
    // Part 1: with `motus run` up.
    let data = home(free_port());
    let mut run = motus(data.path(), &["run", "--no-tray"])
        .spawn()
        .expect("motus run starts");
    let run_out = lines_of(run.stdout.take().expect("stdout"));
    let run_err = lines_of(run.stderr.take().expect("stderr"));
    let _run = Program(run);
    wait_for_with_stderr(&run_out, &run_err, "Ctrl+C stops Motus");
    wait_for_pipe(data.path());

    let mut stdio = motus(data.path(), &["mcp", "stdio"])
        .spawn()
        .expect("motus mcp stdio starts");
    let stdio_pid = stdio.id();
    let stdio_err = lines_of(stdio.stderr.take().expect("stderr"));
    let mut mcp = Mcp {
        stdin: stdio.stdin.take().expect("stdin"),
        replies: lines_of(stdio.stdout.take().expect("stdout")),
        id: 0,
    };
    let _stdio = Program(stdio);
    mcp.start();
    let said = wait_for(&stdio_err, "forwarding");
    assert!(said.contains("running Motus"), "{said}");
    assert_eq!(mcp.tool_names(), the_tool_list());
    let report = mcp.refused_move();
    assert_eq!(report["status"], "refused", "{report}");
    assert_eq!(report["code"], "emergency_stop", "{report}");
    let step = steps(data.path())
        .into_iter()
        .rfind(|s| s["action"] == "mouse_move")
        .expect("the engine of `motus run` wrote the step");
    assert_eq!(step["status"], "refused");
    assert_eq!(step["code"], "emergency_stop");
    assert_eq!(step["caller"]["kind"], "local");
    assert_eq!(
        step["caller"]["session"],
        json!(format!("stdio:{stdio_pid}")),
        "the session is the pid of the client, read from the pipe"
    );

    // Part 2: no `motus run`, in a folder of its own, and `--own-engine`: the program has its own
    // engine, and the emergency stop on disk is honoured by it.
    let alone = home(free_port());
    let mut stdio = motus(alone.path(), &["mcp", "stdio", "--own-engine"])
        .spawn()
        .expect("motus mcp stdio starts");
    let stdio_err = lines_of(stdio.stderr.take().expect("stderr"));
    let mut mcp = Mcp {
        stdin: stdio.stdin.take().expect("stdin"),
        replies: lines_of(stdio.stdout.take().expect("stdout")),
        id: 0,
    };
    let _stdio = Program(stdio);
    mcp.start();
    let said = wait_for(&stdio_err, "own engine");
    assert!(said.contains("no Motus is running"), "{said}");
    assert_eq!(mcp.tool_names(), the_tool_list());
    let report = mcp.refused_move();
    assert_eq!(report["code"], "emergency_stop", "{report}");
    let step = steps(alone.path())
        .into_iter()
        .rfind(|s| s["action"] == "mouse_move")
        .expect("its own engine wrote the step");
    assert_eq!(step["caller"]["session"], "stdio");
}

/// Ends a process by its id when it goes out of scope, also on a failed assertion: the Motus a
/// stdio server starts is not this test's child.
struct Pid(u32);

impl Drop for Pid {
    fn drop(&mut self) {
        let _ = Command::new("taskkill")
            .args(["/PID", &self.0.to_string(), "/F"])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
}

/// `motus status` for the data folder `home`: whether a Motus listens on its port.
fn listening(home: &Path) -> bool {
    motus(home, &["status"])
        .stdin(Stdio::null())
        .output()
        .expect("motus status runs")
        .status
        .success()
}

/// A data folder whose port nothing answers on right now. `free_port` gives the port back before
/// Motus binds it, and `motus status` counts any listener on it, so another process can take it in
/// between (BUG-051, seen once while another build ran); a taken port is skipped, not failed on.
fn quiet_home() -> tempfile::TempDir {
    for _ in 0..10 {
        let data = home(free_port());
        if !listening(data.path()) {
            return data;
        }
    }
    panic!("ten free ports in a row were answered on by another process");
}

#[test]
fn a_stdio_server_with_no_motus_up_starts_one_that_serves_it_and_outlives_it() {
    let data = quiet_home();
    let mut stdio = motus(data.path(), &["mcp", "stdio"])
        .spawn()
        .expect("motus mcp stdio starts");
    let stdio_pid = stdio.id();
    let stdio_err = lines_of(stdio.stderr.take().expect("stderr"));
    let said = wait_for(&stdio_err, "started in the notification area");
    let host: u32 = said
        .split("(pid ")
        .nth(1)
        .and_then(|rest| rest.split(')').next())
        .and_then(|pid| pid.parse().ok())
        .unwrap_or_else(|| panic!("no pid in {said:?}"));
    let _host = Pid(host);
    let mut mcp = Mcp {
        stdin: stdio.stdin.take().expect("stdin"),
        replies: lines_of(stdio.stdout.take().expect("stdout")),
        id: 0,
    };
    let stdio = Program(stdio);
    mcp.start();
    assert_eq!(mcp.tool_names(), the_tool_list());
    let report = mcp.refused_move();
    assert_eq!(report["code"], "emergency_stop", "{report}");
    let step = steps(data.path())
        .into_iter()
        .rfind(|s| s["action"] == "mouse_move")
        .expect("the started Motus wrote the step");
    assert_eq!(
        step["caller"]["session"],
        json!(format!("stdio:{stdio_pid}")),
        "the call went through the pipe, not through an engine of the stdio server"
    );
    // The client closes its end: the stdio server ends and its output reaches its end, which it
    // would not if the started Motus held the client's pipes.
    let Mcp { stdin, replies, .. } = mcp;
    drop(stdin);
    let until = Instant::now() + WAIT;
    loop {
        let left = until
            .checked_duration_since(Instant::now())
            .unwrap_or_default();
        match replies.recv_timeout(left) {
            Ok(_) => {}
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                panic!("the stdio server's output never ended: the started Motus holds its pipe")
            }
        }
    }
    drop(stdio);
    // The client is gone; the Motus it started stays.
    assert!(
        listening(data.path()),
        "the started Motus outlives the stdio server"
    );
    // A second stdio server joins it and starts nothing.
    let mut again = motus(data.path(), &["mcp", "stdio"])
        .spawn()
        .expect("motus mcp stdio starts");
    let again_err = lines_of(again.stderr.take().expect("stderr"));
    let mut mcp = Mcp {
        stdin: again.stdin.take().expect("stdin"),
        replies: lines_of(again.stdout.take().expect("stdout")),
        id: 0,
    };
    let _again = Program(again);
    mcp.start();
    let said = wait_for(&again_err, "forwarding");
    assert!(said.contains("running Motus"), "{said}");
}

/// `--port`: a name that is not a serial port, or a port that is not there, ends at once with the
/// reason on stderr, before any engine is built.
#[test]
fn a_stdio_server_on_a_wrong_or_missing_serial_port_says_why_and_ends() {
    let data = quiet_home();
    for (port, why) in [("LPT1", "is not COM1 to COM256"), ("COM255", "COM255")] {
        let out = motus(
            data.path(),
            &["mcp", "stdio", "--own-engine", "--port", port],
        )
        .output()
        .expect("motus mcp stdio");
        let said = String::from_utf8_lossy(&out.stderr);
        assert!(!out.status.success(), "{port}: {said}");
        assert!(said.contains(why), "{port}: {said}");
        assert!(out.stdout.is_empty(), "{port}: nothing goes to stdout");
    }
}

/// `--relay` on a port that is not there ends at once with the reason, before any engine.
#[test]
fn a_stdio_server_with_a_missing_relay_port_says_why_and_ends() {
    let data = quiet_home();
    let out = motus(
        data.path(),
        &["mcp", "stdio", "--port", "COM254", "--relay", "COM255"],
    )
    .output()
    .expect("motus mcp stdio");
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(!out.status.success(), "{said}");
    assert!(
        said.contains("model relay") && said.contains("COM255"),
        "{said}"
    );
    assert!(out.stdout.is_empty());
}
