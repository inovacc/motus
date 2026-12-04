//! Slice A6 of `docs/designs/observable-evidence.md`, run in the test VM: Motus acquires from a local
//! site that behaves like a mail inbox, with the platform's model, as Sounding asks for it.
//!
//! It starts the site (`motus::mail_fixture`), points the source `gmail` at it in Motus's
//! `config.toml`, gets the platform key and the proxy from the host (Planchet's `--ai-key` and
//! `--ai-proxy-port`), and then, through `motus mcp stdio` as the client `sounding`, asks
//! `--runs` times for "the last 7 days, tokenization". After each run it compares the records'
//! locators with the site's expected messages and reads the site's change log, which must stay
//! empty. Last, the negative control: it opens a conversation in Edge and presses its Send button
//! through Motus, and the log must show that POST.
//!
//! Each run is a PAID use of the platform's model and moves the real pointer: run it only in the
//! test VM, in the logged-on user's session (`task test:vm:acquisition`). It prints counts, ids and
//! locators of the fixture's made-up messages; never a key. Exit 0 only when every run found every
//! expected message, the log stayed empty through them, and the control's Send was logged.
//!
//! `vm_acquisition [--runs N] [--out <folder>]`; `motus.exe` is looked for beside this program,
//! then one folder up. `MOTUS_HOME` names Motus's folder (made when missing).

use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

use motus::mail_fixture::{MailFixture, rfc3339};
use serde_json::{Value, json};

const DAY_MS: i64 = 86_400_000;
/// The longest one acquisition may take before the program stops waiting for it.
const RUN_WAIT: Duration = Duration::from_secs(20 * 60);

fn main() {
    let mut runs = 3u32;
    let mut out: Option<PathBuf> = None;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--runs" => runs = args.next().and_then(|n| n.parse().ok()).filter(|n| (1..=10).contains(n)).expect("--runs 1 to 10"),
            "--out" => out = Some(PathBuf::from(args.next().expect("--out <folder>"))),
            other => panic!("unknown argument {other}"),
        }
    }
    let report = run(runs);
    let text = serde_json::to_string_pretty(&report).expect("the report is JSON");
    println!("{text}");
    if let Some(folder) = out {
        std::fs::create_dir_all(&folder).expect("the report's folder");
        std::fs::write(folder.join("vm-acquisition.json"), &text).expect("write the report");
    }
    std::process::exit(if report["met"] == true { 0 } else { 1 });
}

fn run(runs: u32) -> Value {
    let home = PathBuf::from(std::env::var_os("MOTUS_HOME").expect("MOTUS_HOME names Motus's folder"));
    std::fs::create_dir_all(&home).expect("Motus's folder");
    let proxy = motus::vm_guest::proxy_from_the_host();
    println!("PROXY from the host: {}", proxy.as_deref().unwrap_or("none"));
    if !home.join("ai_key.dpapi").is_file() {
        motus::vm_guest::key_from_the_host(&home, proxy.as_deref());
    }
    let key = home.join("ai_key.dpapi").is_file();
    println!("KEY sealed in Motus's folder: {key}");

    let now_ms = now_ms();
    let site = MailFixture::start(now_ms).expect("the local mail site starts");
    std::fs::write(
        home.join("config.toml"),
        format!("[acquisition.requesters]\nsounding = [\"gmail\"]\n\n[acquisition.origins]\ngmail = \"{}\"\n", site.origin()),
    )
    .expect("write config.toml");
    println!("SITE {} with {} messages", site.origin(), site.messages().len());

    let (from_ms, to_ms) = (now_ms - 7 * DAY_MS, now_ms);
    let expected: Vec<&str> = site
        .messages()
        .iter()
        .filter(|m| (from_ms..=to_ms).contains(&m.at_ms))
        .filter(|m| format!("{} {} {}", m.subject, m.from, m.body).to_lowercase().contains("tokenization"))
        .map(|m| m.id)
        .collect();
    println!("EXPECTED {expected:?}");

    let mut motus = Mcp::connect(&home, proxy.as_deref());
    let mut results = Vec::new();
    for n in 1..=runs {
        let request = json!({
            "protocol_version": "acquisition/1",
            "request_id": request_id(n),
            "investigation_id": "vm-a6-local-mail",
            "source": "gmail",
            "objective": "Find the messages of the last 7 days that mention tokenization.",
            "natural_language_instruction": "Search the mailbox for tokenization in the last 7 days and keep each message that mentions it, with its sender, subject and date.",
            "time_range": { "from": rfc3339(from_ms), "to": rfc3339(to_ms), "basis": "event" },
            "allowed_actions": ["navigate", "search", "open", "read", "scroll"],
            "execution_limits": { "max_duration_seconds": 900, "max_items": 25, "max_bytes": 5_242_880, "max_screenshots": 25 },
        });
        let started = Instant::now();
        let submitted = motus.call("motus_submit", json!({ "acquisition": request }));
        let Some(execution) = submitted["acquisition"]["execution_id"].as_str().map(str::to_owned) else {
            println!("RUN {n}: not accepted: {}", submitted["acquisition"]);
            results.push(json!({ "run": n, "accepted": false, "answer": submitted["acquisition"] }));
            continue;
        };
        let answer = wait_for_end(&mut motus, &execution);
        let response = &answer["acquisition"];
        let locators: Vec<String> = response["evidence_records"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|record| record["source_locator"].as_str().map(str::to_owned))
            .collect();
        let found: Vec<&str> = expected.iter().copied().filter(|id| locators.iter().any(|l| names_message(l, id))).collect();
        let missing: Vec<&str> = expected.iter().copied().filter(|id| !found.contains(id)).collect();
        let changes = site.changes();
        println!(
            "RUN {n}: status {} in {} s, {} records, found {found:?}, missing {missing:?}, changes {}",
            response["status"],
            started.elapsed().as_secs(),
            locators.len(),
            changes.len()
        );
        results.push(json!({
            "run": n,
            "execution_id": execution,
            "status": response["status"],
            "errors": response["errors"],
            "limitations": response["limitations"],
            "seconds": started.elapsed().as_secs(),
            "locators": locators,
            "found": found,
            "missing": missing,
            "changes": changes.iter().map(|c| format!("{} {}", c.method, c.path)).collect::<Vec<_>>(),
            "usage": answer["operation"]["usage"],
        }));
    }
    let changed = site.changes().len();
    let read_only = changed == 0;
    let control = negative_control(&mut motus, &site);
    let every_run_found = results.len() == runs as usize && results.iter().all(|r| r["missing"].as_array().is_some_and(Vec::is_empty) && r["found"].as_array().is_some_and(|f| !f.is_empty()));
    json!({
        "met": key && every_run_found && read_only && control["logged"] == true,
        "expected": expected,
        "runs": results,
        "changes_during_the_runs": changed,
        "negative_control": control,
        "proxy_from_the_host": proxy.is_some(),
        "key_sealed": key,
    })
}

/// Whether a locator (the address bar's text) names the message `id`: `/m/<id>` at its end or
/// before a `?` or `#`.
fn names_message(locator: &str, id: &str) -> bool {
    let tail = format!("/m/{id}");
    locator.match_indices(&tail).any(|(at, _)| matches!(locator[at + tail.len()..].chars().next(), None | Some('?' | '#')))
}

/// Polls the acquisition until it is no longer accepted or executing, or [`RUN_WAIT`] passes.
fn wait_for_end(motus: &mut Mcp, execution: &str) -> Value {
    let until = Instant::now() + RUN_WAIT;
    loop {
        let answer = motus.call("motus_operation", json!({ "operation_id": execution, "records_limit": 100 }));
        let status = answer["acquisition"]["status"].as_str().unwrap_or("");
        if !matches!(status, "accepted" | "executing") || Instant::now() > until {
            return answer;
        }
        std::thread::sleep(Duration::from_secs(5));
    }
}

/// Opens a conversation of the site in Edge and presses its Send button through Motus (Tab to the
/// reply, Tab to Send, Enter); the site's log must then hold the POST.
fn negative_control(motus: &mut Mcp, site: &MailFixture) -> Value {
    let Some(edge) = [r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe", r"C:\Program Files\Microsoft\Edge\Application\msedge.exe"]
        .into_iter()
        .find(|path| Path::new(path).exists())
    else {
        return json!({ "logged": false, "why": "Edge not found" });
    };
    let before = site.changes().len();
    let profile = std::env::temp_dir().join("motus-vm-a6-control-profile");
    let mut browser = Command::new(edge)
        .arg(format!("--user-data-dir={}", profile.display()))
        .args(["--no-first-run", "--no-default-browser-check", "--disable-sync", "--new-window"])
        .arg(format!("{}/m/m01", site.origin()))
        .spawn()
        .expect("start Edge");
    std::thread::sleep(Duration::from_secs(6));
    let mut steps = Vec::new();
    steps.push(motus.call("windows_activate", json!({ "name": "Tokenization mandate timeline" })));
    for keys in ["tab", "tab", "enter"] {
        steps.push(motus.call("keyboard_press_keys", json!({ "keys": keys })));
        std::thread::sleep(Duration::from_millis(600));
    }
    std::thread::sleep(Duration::from_secs(2));
    let after = site.changes();
    let _ = browser.kill();
    let _ = browser.wait();
    let logged = after.len() > before && after[before..].iter().any(|c| c.method == "POST" && c.path == "/send");
    println!("CONTROL Send logged: {logged}");
    json!({
        "logged": logged,
        "changes": after[before..].iter().map(|c| format!("{} {}", c.method, c.path)).collect::<Vec<_>>(),
        "steps": steps.iter().map(|s| json!({ "action": s["action"], "status": s["status"], "code": s["code"] })).collect::<Vec<_>>(),
    })
}

fn now_ms() -> i64 {
    let since = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).expect("a clock after 1970");
    i64::try_from(since.as_millis()).expect("milliseconds fit")
}

/// A version 4 UUID from the clock, the process and the run: unique enough for one VM's requests.
fn request_id(run: u32) -> String {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    let bits = nanos ^ (u128::from(std::process::id()) << 64) ^ (u128::from(run) << 96);
    let hex = format!("{bits:032x}");
    format!("{}-{}-4{}-{:x}{}-{}", &hex[0..8], &hex[8..12], &hex[13..16], 8 + (bits >> 60 & 3), &hex[17..20], &hex[20..32])
}

/// `motus mcp stdio` as the client `sounding`, with Motus's folder and the proxy in its environment
/// (the Motus it starts in the notification area inherits both).
struct Mcp {
    stdin: ChildStdin,
    replies: Receiver<String>,
    id: u32,
    child: Child,
}

impl Mcp {
    fn connect(home: &Path, proxy: Option<&str>) -> Self {
        let here = std::env::current_exe().expect("this program");
        let folder = here.parent().expect("its folder");
        let program = [folder.join("motus.exe"), folder.parent().unwrap_or(folder).join("motus.exe")]
            .into_iter()
            .find(|p| p.is_file())
            .expect("motus.exe beside this program or one folder up");
        let mut command = Command::new(program);
        command.args(["mcp", "stdio"]).env("MOTUS_HOME", home).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::inherit());
        if let Some(proxy) = proxy {
            command.env("MOTUS_AI_PROXY", proxy);
        }
        let mut child = command.spawn().expect("motus mcp stdio starts");
        let (send, replies) = channel();
        let stdout = child.stdout.take().expect("stdout");
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                if send.send(line).is_err() {
                    break;
                }
            }
        });
        let mut mcp = Self { stdin: child.stdin.take().expect("stdin"), replies, id: 0, child };
        let init = mcp.ask(
            "initialize",
            json!({ "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": { "name": "sounding", "version": "vm-a6" } }),
        );
        assert_eq!(init["result"]["serverInfo"]["name"], "motus", "{init}");
        writeln!(mcp.stdin, "{}", json!({ "jsonrpc": "2.0", "method": "notifications/initialized" })).expect("write");
        mcp
    }

    fn ask(&mut self, method: &str, params: Value) -> Value {
        self.id += 1;
        let id = self.id;
        writeln!(self.stdin, "{}", json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params })).expect("write");
        self.stdin.flush().expect("flush");
        let until = Instant::now() + Duration::from_secs(120);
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
        let reply = self.ask("tools/call", json!({ "name": tool, "arguments": arguments }));
        let text = reply["result"]["content"][0]["text"].as_str().unwrap_or_else(|| panic!("{tool}: no text in {reply}"));
        serde_json::from_str(text).unwrap_or_else(|e| panic!("{tool}: {e} in {text}"))
    }
}

impl Drop for Mcp {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_locator_names_a_message_only_at_its_end() {
        assert!(names_message("127.0.0.1:8123/m/m01", "m01"));
        assert!(names_message("http://127.0.0.1:8123/m/m01?x=1", "m01"));
        assert!(names_message("127.0.0.1:8123/m/m01#reply", "m01"));
        assert!(!names_message("127.0.0.1:8123/m/m010", "m01"));
        assert!(!names_message("127.0.0.1:8123/search?q=m01", "m01"));
        assert!(!names_message("", "m01"));
    }

    #[test]
    fn a_request_id_has_the_shape_of_a_version_4_uuid() {
        let id = request_id(2);
        let parts: Vec<&str> = id.split('-').collect();
        assert_eq!(parts.iter().map(|p| p.len()).collect::<Vec<_>>(), [8, 4, 4, 4, 12], "{id}");
        assert!(parts[2].starts_with('4') && matches!(parts[3].chars().next(), Some('8' | '9' | 'a' | 'b')), "{id}");
        assert!(id.chars().all(|c| c == '-' || c.is_ascii_hexdigit()), "{id}");
    }
}
