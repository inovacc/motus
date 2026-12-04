//! Slices A2 and A3 of `docs/designs/observable-evidence.md`, end to end through `motus mcp stdio`: an
//! evidence request of the contract `acquisition/1` is taken by `motus_submit`, keyed by its
//! requester (the client's declared name) and `request_id`, and answered with the contract's
//! response under `acquisition`; `motus_operation` reads it again for that requester only, and
//! `motus_cancel {delivered: true}` deletes its spool.
//!
//! Every program runs with `MOTUS_HOME` in a temp folder and the emergency stop on. Nothing here
//! sends input or reads the screen: with the stop on, an accepted request's execution ends at once
//! `failed` with `desktop_not_available`, before Edge is opened.

use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

const WAIT: Duration = Duration::from_secs(60);

struct Program(Child);

impl Drop for Program {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// A data folder for one test. A `motus mcp stdio` on it with no Motus up starts one in the
/// notification area that outlives the stdio server; that Motus is ended with the folder, failures
/// included (BUG-041).
struct Home(tempfile::TempDir);

impl Home {
    fn path(&self) -> &Path {
        self.0.path()
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        let started: Vec<u32> = {
            let mut hosts = hosts();
            let mine = hosts
                .iter()
                .filter(|(home, _)| home == self.0.path())
                .map(|(_, pid)| *pid)
                .collect();
            hosts.retain(|(home, _)| home != self.0.path());
            mine
        };
        for pid in started {
            let _ = Command::new("taskkill")
                .args(["/PID", &pid.to_string(), "/F"])
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
        }
    }
}

/// The Motus programs `motus mcp stdio` started, by data folder.
fn hosts() -> MutexGuard<'static, Vec<(PathBuf, u32)>> {
    static HOSTS: Mutex<Vec<(PathBuf, u32)>> = Mutex::new(Vec::new());
    HOSTS.lock().unwrap_or_else(PoisonError::into_inner)
}

fn home() -> Home {
    home_with("[acquisition.requesters]\nsounding = [\"gmail\"]\n")
}

/// A Motus folder with the emergency stop on, a free port, and `extra` added to its configuration.
fn home_with(extra: &str) -> Home {
    let dir = tempfile::tempdir().expect("tempdir");
    std::fs::write(dir.path().join("emergency_stop"), b"on\n").expect("marker");
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .and_then(|l| l.local_addr())
        .expect("a free port")
        .port();
    std::fs::write(
        dir.path().join("config.toml"),
        format!("[server]\nport = {port}\n[indicator]\nborder_pixels = 0\n[recording]\nenabled = false\n{extra}"),
    )
    .expect("config");
    Home(dir)
}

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

/// An MCP client over `motus mcp stdio`, connected under a declared name or none.
struct Mcp {
    stdin: ChildStdin,
    replies: Receiver<String>,
    id: u32,
    /// Its error output, read to the end so the program never blocks writing it.
    _said: Receiver<String>,
    _program: Program,
}

impl Mcp {
    fn connect(home: &Path, name: Option<&str>) -> Self {
        let mut child = Command::new(env!("CARGO_BIN_EXE_motus"))
            .args(["mcp", "stdio"])
            .env("MOTUS_HOME", home)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("motus mcp stdio starts");
        // Its first line says whether it started a Motus, joined one or has its own engine; one it
        // started is ended with the folder.
        let said = lines_of(child.stderr.take().expect("stderr"));
        let first = said
            .recv_timeout(WAIT)
            .expect("motus mcp stdio says how it serves");
        if let Some(pid) = first
            .split("(pid ")
            .nth(1)
            .and_then(|rest| rest.split(')').next())
            .and_then(|pid| pid.parse().ok())
        {
            hosts().push((home.to_path_buf(), pid));
        }
        let mut mcp = Self {
            stdin: child.stdin.take().expect("stdin"),
            replies: lines_of(child.stdout.take().expect("stdout")),
            id: 0,
            _said: said,
            _program: Program(child),
        };
        let mut client = json!({ "version": "0" });
        if let Some(name) = name {
            client["name"] = json!(name);
        } else {
            client["name"] = json!("");
        }
        let init = mcp.ask(
            "initialize",
            json!({ "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": client }),
        );
        assert_eq!(init["result"]["serverInfo"]["name"], "motus", "{init}");
        mcp.send(&json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }));
        mcp
    }

    fn send(&mut self, message: &Value) {
        writeln!(self.stdin, "{message}").expect("write");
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

    /// A tool's report: the JSON text of its first content item.
    fn call(&mut self, tool: &str, arguments: Value) -> Value {
        let reply = self.ask(
            "tools/call",
            json!({ "name": tool, "arguments": arguments }),
        );
        let text = reply["result"]["content"][0]["text"]
            .as_str()
            .unwrap_or_else(|| panic!("{tool}: no text in {reply}"));
        serde_json::from_str(text).unwrap_or_else(|e| panic!("{tool}: {e} in {text}"))
    }
}

fn request(name: &str) -> Value {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../contract/acquisition/cases/request")
        .join(name);
    serde_json::from_str(&std::fs::read_to_string(&path).expect("the vendored case")).expect("JSON")
}

#[test]
fn a_request_is_taken_once_per_requester_and_answered_with_the_contracts_response() {
    let data = home();
    let mut sounding = Mcp::connect(data.path(), Some("sounding"));
    let gmail = request("valid-gmail-without-filters.json");

    let first = sounding.call("motus_submit", json!({ "acquisition": gmail }));
    assert_eq!(
        (first["status"].as_str(), first["code"].as_str()),
        (Some("completed"), Some("ok")),
        "{first}"
    );
    let response = &first["acquisition"];
    assert_eq!(response["protocol_version"], "acquisition/1", "{first}");
    assert_eq!(response["request_id"], gmail["request_id"]);
    assert_eq!(response["status"], "failed", "{first}");
    assert_eq!(
        response["errors"][0]["code"], "desktop_not_available",
        "{first}"
    );
    assert!(response["completed_at"].is_string(), "{first}");
    let execution = response["execution_id"]
        .as_str()
        .expect("an execution id")
        .to_owned();

    // The same request again: the same execution, no second one.
    let again = sounding.call("motus_submit", json!({ "acquisition": gmail }));
    assert_eq!(
        again["acquisition"]["execution_id"],
        json!(execution),
        "{again}"
    );

    // The same id with another body is rejected, naming the field.
    let mut changed = gmail.clone();
    changed["objective"] = json!("Something else.");
    let reused = sounding.call("motus_submit", json!({ "acquisition": changed }));
    assert_eq!(reused["acquisition"]["status"], "rejected", "{reused}");
    assert_eq!(
        reused["acquisition"]["errors"][0]["code"], "request_id_reused",
        "{reused}"
    );
    assert_eq!(
        reused["acquisition"]["errors"][0]["field"], "/request_id",
        "{reused}"
    );
    assert!(
        reused["acquisition"].get("execution_id").is_none(),
        "{reused}"
    );

    // Motus's own refusals, and the contract's.
    let mut jira = gmail.clone();
    jira["request_id"] = json!("0d6f1c2a-7e4b-4d8c-9a51-3e0d2f7b6e8c");
    jira["source"] = json!("jira");
    let refused = sounding.call("motus_submit", json!({ "acquisition": jira }));
    assert_eq!(
        refused["acquisition"]["errors"][0]["code"], "source_not_supported",
        "{refused}"
    );
    let invalid = sounding.call(
        "motus_submit",
        json!({ "acquisition": request("invalid-unknown-field.json") }),
    );
    assert_eq!(
        invalid["acquisition"]["errors"][0]["code"], "request_invalid",
        "{invalid}"
    );
    let mixed = sounding.call(
        "motus_submit",
        json!({ "acquisition": gmail, "max_steps": 3 }),
    );
    assert_eq!(
        mixed["acquisition"]["errors"][0]["code"], "field_not_allowed",
        "{mixed}"
    );

    // Read again by its requester, with an empty page of records.
    let read = sounding.call(
        "motus_operation",
        json!({ "operation_id": execution, "detail": "minimal", "records_limit": 10 }),
    );
    assert_eq!(read["acquisition"]["status"], "failed", "{read}");
    assert_eq!(read["acquisition"]["records_from"], 0, "{read}");
    assert_eq!(read["acquisition"]["evidence_records"], json!([]), "{read}");
    // Its spool is under the data folder, named by the execution; the hand-off folder is in it.
    let spool = data.path().join("acquisitions").join(&execution);
    assert!(
        spool.join("readings").is_dir() && spool.join("records").is_dir(),
        "{read}"
    );
    assert_eq!(
        read["acquisition"]["handoff_dir"].as_str().map(Path::new),
        Some(spool.join("out").as_path()),
        "{read}"
    );

    // Delivered: Motus deletes its copy and says so; asked again, the same answer.
    let delivered = sounding.call(
        "motus_cancel",
        json!({ "operation_id": execution, "delivered": true }),
    );
    assert_eq!(delivered["code"], "ok", "{delivered}");
    let codes = |answer: &Value| -> Vec<Value> {
        answer["acquisition"]["limitations"]
            .as_array()
            .map(|l| l.iter().map(|x| x["code"].clone()).collect())
            .unwrap_or_default()
    };
    assert_eq!(codes(&delivered), [json!("delivered")], "{delivered}");
    assert!(
        delivered["acquisition"].get("handoff_dir").is_none(),
        "{delivered}"
    );
    assert!(!spool.join("readings").exists() && !spool.join("out").exists());
    let twice = sounding.call(
        "motus_cancel",
        json!({ "operation_id": execution, "delivered": true }),
    );
    assert_eq!(codes(&twice), [json!("delivered")], "{twice}");
    drop(sounding);

    // Another client is not its requester: the execution is unknown to it, and it cannot cancel it.
    let mut other = Mcp::connect(data.path(), Some("someone-else"));
    let hidden = other.call("motus_operation", json!({ "operation_id": execution }));
    assert_eq!(hidden["code"], "operation_unknown", "{hidden}");
    let cancel = other.call("motus_cancel", json!({ "operation_id": execution }));
    assert_eq!(cancel["code"], "operation_unknown", "{cancel}");
    let deliver = other.call(
        "motus_cancel",
        json!({ "operation_id": execution, "delivered": true }),
    );
    assert_eq!(deliver["code"], "operation_unknown", "{deliver}");
    // It is not listed as a requester: its first request leaves an approval for the person.
    let asked = other.call("motus_submit", json!({ "acquisition": gmail }));
    assert_eq!(asked["acquisition"]["status"], "rejected", "{asked}");
    assert_eq!(
        asked["acquisition"]["errors"][0]["code"], "requester_not_admitted",
        "{asked}"
    );
    let message = asked["acquisition"]["errors"][0]["message"]
        .as_str()
        .expect("a message")
        .to_owned();
    let approval = message
        .split("approval_id ")
        .nth(1)
        .and_then(|rest| rest.split(')').next())
        .expect("the refusal names the approval")
        .to_owned();
    let again = other.call("motus_submit", json!({ "acquisition": gmail }));
    assert_eq!(
        again["acquisition"]["errors"][0]["code"], "requester_not_admitted",
        "asking again is no approval: {again}"
    );
    let approved = Command::new(env!("CARGO_BIN_EXE_motus"))
        .args(["approvals", "approve", &approval])
        .env("MOTUS_HOME", data.path())
        .output()
        .expect("motus approvals approve runs");
    assert!(
        approved.status.success(),
        "{}",
        String::from_utf8_lossy(&approved.stderr)
    );
    // The approval admits that requester only: another local client, asking first, is not admitted by it.
    let mut third = Mcp::connect(data.path(), Some("a-third-one"));
    let not_yet = third.call("motus_submit", json!({ "acquisition": gmail }));
    assert_eq!(
        not_yet["acquisition"]["errors"][0]["code"], "requester_not_admitted",
        "{not_yet}"
    );
    drop(third);
    // Approved: its request is taken, and its own execution with the same id is not sounding's.
    let own = other.call("motus_submit", json!({ "acquisition": gmail }));
    assert_eq!(
        own["acquisition"]["errors"][0]["code"], "desktop_not_available",
        "{own}"
    );
    assert_ne!(
        own["acquisition"]["execution_id"],
        json!(execution),
        "{own}"
    );
    // Admitted from then on: another request needs no second approval.
    let mut next = gmail.clone();
    next["request_id"] = json!("5b1e7c3a-2f4d-4e8b-9c6a-1d2e3f4a5b6c");
    let later = other.call("motus_submit", json!({ "acquisition": next }));
    assert_eq!(
        later["acquisition"]["errors"][0]["code"], "desktop_not_available",
        "{later}"
    );
    drop(other);

    // A client that declared no name is not a requester.
    let mut unnamed = Mcp::connect(data.path(), None);
    let nameless = unnamed.call("motus_submit", json!({ "acquisition": gmail }));
    assert_eq!(
        nameless["acquisition"]["errors"][0]["code"], "requester_unnamed",
        "{nameless}"
    );
    // motus_execute does not take one.
    let executed = unnamed.call("motus_execute", json!({ "acquisition": gmail }));
    assert_eq!(executed["status"], "refused", "{executed}");
}

#[test]
fn the_machine_refuses_a_model_off_the_platform_and_opening_when_mark_read_is_deny() {
    let elsewhere = home_with(
        "[ai]\nbase_url = \"https://api.example.com\"\n[acquisition.requesters]\nsounding = [\"gmail\"]\n",
    );
    let mut sounding = Mcp::connect(elsewhere.path(), Some("sounding"));
    let off = sounding.call(
        "motus_submit",
        json!({ "acquisition": request("valid-gmail-without-filters.json") }),
    );
    assert_eq!(off["acquisition"]["status"], "rejected", "{off}");
    assert_eq!(
        off["acquisition"]["errors"][0]["code"], "model_not_platform",
        "{off}"
    );
    drop(sounding);

    let unread = home_with(
        "[acquisition]\nmark_read = \"deny\"\n[acquisition.requesters]\nsounding = [\"gmail\"]\n",
    );
    let mut sounding = Mcp::connect(unread.path(), Some("sounding"));
    let gmail = request("valid-gmail-without-filters.json");
    let opens = sounding.call("motus_submit", json!({ "acquisition": gmail }));
    assert_eq!(
        opens["acquisition"]["errors"][0]["code"], "action_not_allowed",
        "{opens}"
    );
    let at = gmail["allowed_actions"]
        .as_array()
        .unwrap()
        .iter()
        .position(|a| a == "open")
        .unwrap();
    assert_eq!(
        opens["acquisition"]["errors"][0]["field"],
        format!("/allowed_actions/{at}"),
        "{opens}"
    );
    // The same request without `open` reads list views only, and is taken.
    let mut lists = gmail.clone();
    lists["allowed_actions"]
        .as_array_mut()
        .unwrap()
        .retain(|a| a != "open");
    let taken = sounding.call("motus_submit", json!({ "acquisition": lists }));
    assert_eq!(
        taken["acquisition"]["errors"][0]["code"], "desktop_not_available",
        "{taken}"
    );
}

/// A resume lifts a pause only: the person's command and the requester's `resume` refuse an
/// acquisition that ended without one, and an id that is not an acquisition of this machine; another
/// requester's acquisition is unknown to it.
#[test]
fn a_resume_takes_up_a_pause_only_and_another_requesters_acquisition_is_unknown() {
    let data = home();
    let mut sounding = Mcp::connect(data.path(), Some("sounding"));
    let first = sounding.call(
        "motus_submit",
        json!({ "acquisition": request("valid-gmail-without-filters.json") }),
    );
    let execution = first["acquisition"]["execution_id"]
        .as_str()
        .expect("an execution id")
        .to_owned();
    assert_eq!(
        first["acquisition"]["status"], "failed",
        "it ended without a pause: {first}"
    );

    let own = sounding.call(
        "motus_cancel",
        json!({ "operation_id": execution, "resume": true }),
    );
    assert_eq!(
        (own["status"].as_str(), own["code"].as_str()),
        (Some("refused"), Some("operation_state")),
        "{own}"
    );
    let mut other = Mcp::connect(data.path(), Some("someone-else"));
    let theirs = other.call(
        "motus_cancel",
        json!({ "operation_id": execution, "resume": true }),
    );
    assert_eq!(theirs["code"], "operation_unknown", "{theirs}");

    let resume = |id: &str| {
        Command::new(env!("CARGO_BIN_EXE_motus"))
            .args(["acquisitions", "resume", id])
            .env("MOTUS_HOME", data.path())
            .output()
            .expect("motus acquisitions resume runs")
    };
    let person = resume(&execution);
    assert_eq!(
        person.status.code(),
        Some(1),
        "refused: {}",
        String::from_utf8_lossy(&person.stdout)
    );
    assert!(
        String::from_utf8_lossy(&person.stdout).contains("refused (operation_state)"),
        "{}",
        String::from_utf8_lossy(&person.stdout)
    );
    let unknown = resume("no-such-execution");
    assert_eq!(unknown.status.code(), Some(1));
    assert!(
        String::from_utf8_lossy(&unknown.stdout).contains("refused (operation_unknown)"),
        "{}",
        String::from_utf8_lossy(&unknown.stdout)
    );
}

/// A source this machine points somewhere wrong is named, never guessed around: the request is
/// rejected with `source_not_configured` at `/source` before anything starts.
#[test]
fn a_wrong_origin_for_a_source_is_rejected_by_name() {
    let data = home_with(
        "[acquisition.requesters]\nsounding = [\"gmail\"]\n[acquisition.origins]\ngmail = \"127.0.0.1:8123\"\n",
    );
    let mut sounding = Mcp::connect(data.path(), Some("sounding"));
    let answer = sounding.call(
        "motus_submit",
        json!({ "acquisition": request("valid-gmail-without-filters.json") }),
    );
    assert_eq!(answer["acquisition"]["status"], "rejected", "{answer}");
    assert_eq!(
        answer["acquisition"]["errors"][0]["code"], "source_not_configured",
        "{answer}"
    );
    assert_eq!(
        answer["acquisition"]["errors"][0]["field"], "/source",
        "{answer}"
    );
}
