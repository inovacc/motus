//! `motus tool`: the MCP tools of the running Motus from the command line (BACKLOG M-41), for a
//! session that has no MCP tools of its own. Every call goes over the control pipe like a call of
//! `motus mcp stdio`: the same gate, the same caller name (`stdio:<pid>` of this process) and the
//! same desktop turn. Each process is one caller, and its turn ends when it ends (BUG-047), so a
//! sequence that needs the turn (`desktop_acquire`, an act, `desktop_release`) is given with
//! `--batch`, one call per line, in one process.

use std::io::BufRead;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use motus::{Forward, ToolOutcome};
use serde_json::{Value, json};

use crate::control;

/// The name the running Motus shows the person for these calls.
const CLIENT: &str = "motus-cli";

/// One call: a tool and its arguments.
#[derive(Debug, Clone, PartialEq)]
pub struct Call {
    pub tool: String,
    pub arguments: Value,
}

/// The arguments given on the command line: a JSON object; none is `{}`.
pub fn arguments(text: Option<&str>) -> Result<Value, String> {
    let Some(text) = text else {
        return Ok(json!({}));
    };
    match serde_json::from_str::<Value>(text) {
        Ok(value @ Value::Object(_)) => Ok(value),
        Ok(_) => Err("the arguments must be a JSON object, as {\"x\": 10}".into()),
        Err(e) => Err(format!("the arguments are not JSON: {e}")),
    }
}

/// One line of `--batch`: `{"tool": "...", "arguments": {...}}`, the arguments optional. A blank
/// line is `None`.
/// The refusal for calls that take the turn of the desktop and do not give it back: this process
/// ends after them, and a turn its caller cannot release would hold the desktop until it is
/// idle (BUG-052). `None` when every `desktop_acquire` has a `desktop_release` after it.
pub fn lone_turn(calls: &[Call]) -> Option<String> {
    let mut held = false;
    for call in calls {
        match call.tool.as_str() {
            "desktop_acquire" => held = true,
            "desktop_release" => held = false,
            _ => {}
        }
    }
    held.then(|| {
        "desktop_acquire would take a turn of the desktop that ends with this process and that no other \
         process can release; give the acquire, the acts and desktop_release in one call: \
         motus tool --batch, one call per line"
            .to_owned()
    })
}

pub fn batch_line(line: &str) -> Result<Option<Call>, String> {
    if line.trim().is_empty() {
        return Ok(None);
    }
    let value: Value =
        serde_json::from_str(line).map_err(|e| format!("the line is not JSON: {e}"))?;
    let tool = value
        .get("tool")
        .and_then(Value::as_str)
        .filter(|tool| !tool.is_empty())
        .ok_or("the line has no \"tool\"")?
        .to_owned();
    let arguments = match value.get("arguments") {
        None | Some(Value::Null) => json!({}),
        Some(object @ Value::Object(_)) => object.clone(),
        Some(_) => return Err("\"arguments\" must be a JSON object".into()),
    };
    Ok(Some(Call { tool, arguments }))
}

/// Where the image of the `n`th call (from 1) is written in `dir`.
pub fn image_path(dir: &Path, n: usize, tool: &str) -> PathBuf {
    let tool: String = tool
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' {
                c
            } else {
                '-'
            }
        })
        .collect();
    dir.join(format!("{n:03}-{tool}.png"))
}

/// How many numbers after its own a picture may take before the write gives up.
const FREE_NAMES: usize = 1000;

/// Writes the image of the `n`th call into `dir` under the first number from `n` that no file
/// has: a file of an earlier run in the same folder is never overwritten (BUG-103). The file is
/// made only if absent, so two processes writing at once take different names.
fn write_image(dir: &Path, n: usize, tool: &str, png: &[u8]) -> std::io::Result<PathBuf> {
    use std::io::Write as _;
    std::fs::create_dir_all(dir)?;
    for number in n..n.saturating_add(FREE_NAMES) {
        let path = image_path(dir, number, tool);
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
        {
            Ok(mut file) => {
                // A picture cut short is not left as if it were one: the file goes, the error names it.
                if let Err(e) = file.write_all(png) {
                    drop(file);
                    let _ = std::fs::remove_file(&path);
                    return Err(std::io::Error::new(
                        e.kind(),
                        format!("{}: {e}", path.display()),
                    ));
                }
                return Ok(path);
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => {
                return Err(std::io::Error::new(
                    e.kind(),
                    format!("{}: {e}", path.display()),
                ));
            }
        }
    }
    Err(std::io::Error::new(
        std::io::ErrorKind::AlreadyExists,
        format!("no free file name in {}", dir.display()),
    ))
}

/// What one call printed: the tool, whether it failed, its report, and the file its image was
/// written to.
fn line_of(call: &Call, outcome: &ToolOutcome, image: Option<&Path>) -> Value {
    let mut line = json!({
        "tool": call.tool,
        "is_error": outcome.is_error,
        "report": outcome.report,
    });
    if let Some(image) = image {
        line["image"] = json!(image.display().to_string());
    }
    line
}

/// Runs `calls` in order through `forward`, one after the other; the image of a call goes to
/// `images` when given. A call that cannot reach Motus stops the rest: what follows may need the
/// turn the failed call was to take. Returns one line per call made and whether any failed.
/// When a run stops early holding the turn, sends the `desktop_release` it was to send later, so the
/// turn does not outlive the process (BUG-052). Its answer is one more line.
/// The arguments a call is sent with: a `desktop_release` that names no lease takes the lease of the
/// turn this run acquired, which a batch cannot know when it is written (BUG-097).
fn arguments_of(call: &Call, lease: Option<&str>) -> Value {
    let mut arguments = call.arguments.clone();
    if call.tool == "desktop_release"
        && arguments.get("lease_id").and_then(Value::as_str).is_none()
        && let (Some(lease), Some(fields)) = (lease, arguments.as_object_mut())
    {
        fields.insert("lease_id".into(), json!(lease));
    }
    arguments
}

async fn give_back(
    forward: &dyn Forward,
    rest: &[Call],
    held: bool,
    lease: Option<&str>,
    lines: &mut Vec<Value>,
) {
    let Some(release) = rest
        .iter()
        .find(|c| c.tool == "desktop_release")
        .filter(|_| held)
    else {
        return;
    };
    match forward
        .call(
            &release.tool,
            arguments_of(release, lease),
            Some(CLIENT.to_owned()),
        )
        .await
    {
        Ok(outcome) => lines.push(line_of(release, &outcome, None)),
        Err(why) => lines.push(json!({ "tool": release.tool, "is_error": true, "error": why })),
    }
}

pub async fn call_each(
    forward: &dyn Forward,
    calls: &[Call],
    images: Option<&Path>,
) -> (Vec<Value>, bool) {
    let mut lines = Vec::new();
    let mut failed = false;
    // Whether this run holds the turn of the desktop: a run that stops early gives it back (BUG-052).
    let mut held = false;
    // The lease of the turn this run acquired, for its own release line.
    let mut lease: Option<String> = None;
    for (index, call) in calls.iter().enumerate() {
        let outcome = forward
            .call(
                &call.tool,
                arguments_of(call, lease.as_deref()),
                Some(CLIENT.to_owned()),
            )
            .await;
        let outcome = match outcome {
            Ok(outcome) => outcome,
            Err(why) => {
                lines.push(json!({ "tool": call.tool, "is_error": true, "error": why }));
                give_back(
                    forward,
                    &calls[index + 1..],
                    held,
                    lease.as_deref(),
                    &mut lines,
                )
                .await;
                return (lines, true);
            }
        };
        match call.tool.as_str() {
            "desktop_acquire" if !outcome.is_error => {
                held = true;
                lease = outcome.report["lease_id"].as_str().map(str::to_owned);
            }
            "desktop_release" if !outcome.is_error => held = false,
            _ => {}
        }
        let image = match (images, &outcome.png) {
            (Some(dir), Some(png)) => match write_image(dir, index + 1, &call.tool, png) {
                Ok(path) => Some(path),
                Err(e) => {
                    lines.push(json!({
                        "tool": call.tool,
                        "is_error": true,
                        "error": format!("the image could not be written: {e}"),
                    }));
                    give_back(
                        forward,
                        &calls[index + 1..],
                        held,
                        lease.as_deref(),
                        &mut lines,
                    )
                    .await;
                    return (lines, true);
                }
            },
            _ => None,
        };
        failed |= outcome.is_error;
        lines.push(line_of(call, &outcome, image.as_deref()));
    }
    (lines, failed)
}

/// The running Motus, started in the notification area when none is up, as `motus mcp stdio`
/// does. A pipe that is not this user's is refused.
pub(crate) fn reach() -> Result<control::PipeForward, String> {
    let name = motus::control_pipe_name().map_err(|e| e.to_string())?;
    match control::probe(&name) {
        control::Probe::Ours => {}
        control::Probe::Absent => {
            control::start_host_and_wait(&name)
                .map_err(|why| format!("no Motus is running and none could be started: {why}"))?;
        }
        control::Probe::Foreign(why) => {
            return Err(format!(
                "the control pipe {name} exists but is not this user's ({why})"
            ));
        }
    }
    Ok(control::PipeForward::new(name))
}

/// `motus tool`: without a name, the tools and the first sentence of each; with a name, that
/// tool; with `--batch`, the calls read from standard input. Exit code 0 when every call
/// answered without error, 1 otherwise, 2 for arguments that cannot be read.
pub fn run(
    out: &motus::Lines,
    err: &motus::Lines,
    name: Option<String>,
    text: Option<String>,
    batch: bool,
    images: Option<PathBuf>,
) -> motus::Outcome {
    let calls = if batch {
        if name.is_some() || text.is_some() {
            err("--batch reads the calls from standard input; give no tool name");
            return Ok(2);
        }
        let mut calls = Vec::new();
        for (n, line) in std::io::stdin().lock().lines().enumerate() {
            let line = match line {
                Ok(line) => line,
                Err(e) => {
                    err(&format!("standard input could not be read: {e}"));
                    return Ok(2);
                }
            };
            match batch_line(&line) {
                Ok(Some(call)) => calls.push(call),
                Ok(None) => {}
                Err(why) => {
                    err(&format!("line {}: {why}", n + 1));
                    return Ok(2);
                }
            }
        }
        Some(calls)
    } else {
        match name {
            Some(tool) => match arguments(text.as_deref()) {
                Ok(arguments) => Some(vec![Call { tool, arguments }]),
                Err(why) => {
                    err(&why);
                    return Ok(2);
                }
            },
            None => None,
        }
    };
    if let Some(why) = calls.as_deref().and_then(lone_turn) {
        err(&why);
        return Ok(2);
    }
    let forward = Arc::new(reach()?);
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let Some(calls) = calls else {
        let tools = runtime.block_on(forward.tools())?;
        for tool in tools {
            let first = tool.description.split(". ").next().unwrap_or_default();
            out(&format!("{:<28} {first}", tool.name));
        }
        return Ok(0);
    };
    let (lines, failed) = runtime.block_on(call_each(&*forward, &calls, images.as_deref()));
    for line in &lines {
        if batch {
            out(&line.to_string());
        } else {
            out(&serde_json::to_string_pretty(line).map_err(|e| e.to_string())?);
        }
    }
    Ok(u8::from(failed))
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use motus::{BoxFuture, ToolInfo};

    use super::*;

    /// BUG-052: a turn this process takes must be given back in the same call.
    #[test]
    fn a_desktop_acquire_without_a_release_after_it_is_refused() {
        let call = |tool: &str| Call {
            tool: tool.into(),
            arguments: json!({}),
        };
        let calls = |tools: &[&str]| tools.iter().map(|t| call(t)).collect::<Vec<_>>();
        assert!(lone_turn(&calls(&["desktop_acquire"])).is_some());
        assert!(lone_turn(&calls(&["desktop_acquire", "screen_capture"])).is_some());
        assert!(
            lone_turn(&calls(&[
                "desktop_acquire",
                "desktop_release",
                "desktop_acquire"
            ]))
            .is_some()
        );
        assert!(
            lone_turn(&calls(&[
                "desktop_acquire",
                "screen_capture",
                "desktop_release"
            ]))
            .is_none()
        );
        assert!(lone_turn(&calls(&["desktop_release"])).is_none());
        assert!(lone_turn(&calls(&["status"])).is_none());
        assert!(lone_turn(&[]).is_none());
    }

    #[test]
    fn the_arguments_are_a_json_object_and_none_is_empty() {
        assert_eq!(arguments(None), Ok(json!({})));
        assert_eq!(arguments(Some(r#"{"x": 10}"#)), Ok(json!({"x": 10})));
        assert_eq!(arguments(Some("{}")), Ok(json!({})));
        for bad in ["", "[]", "10", "\"x\"", "{", "-", "null"] {
            assert!(arguments(Some(bad)).is_err(), "{bad:?} accepted");
        }
    }

    #[test]
    fn a_batch_line_names_a_tool_and_may_leave_out_its_arguments() {
        assert_eq!(batch_line(""), Ok(None));
        assert_eq!(batch_line("   "), Ok(None));
        assert_eq!(
            batch_line(r#"{"tool": "status"}"#),
            Ok(Some(Call {
                tool: "status".into(),
                arguments: json!({})
            }))
        );
        assert_eq!(
            batch_line(r#"{"tool": "mouse_click", "arguments": {"x": 1, "y": 2}}"#),
            Ok(Some(Call {
                tool: "mouse_click".into(),
                arguments: json!({"x": 1, "y": 2})
            }))
        );
        for bad in [
            "status",
            "{}",
            r#"{"tool": ""}"#,
            r#"{"tool": 5}"#,
            r#"{"tool": "status", "arguments": [1]}"#,
            r#"{"tool": "status", "arguments": "x"}"#,
        ] {
            assert!(batch_line(bad).is_err(), "{bad:?} accepted");
        }
    }

    #[test]
    fn an_image_file_is_numbered_and_named_after_its_tool() {
        let dir = Path::new("shots");
        assert_eq!(
            image_path(dir, 1, "screen_capture"),
            dir.join("001-screen_capture.png")
        );
        assert_eq!(image_path(dir, 12, "../x y"), dir.join("012----x-y.png"));
    }

    /// BUG-103: a second run into the same folder takes the next free number and keeps the first file.
    #[test]
    fn an_image_never_overwrites_one_already_in_the_folder() {
        let dir = std::env::temp_dir().join(format!("motus-free-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let first = write_image(&dir, 1, "screen_capture", &[1]).expect("first");
        let second = write_image(&dir, 1, "screen_capture", &[2]).expect("second");
        assert_eq!(first, dir.join("001-screen_capture.png"));
        assert_eq!(second, dir.join("002-screen_capture.png"));
        assert_eq!(std::fs::read(&first).expect("kept"), [1]);
        assert_eq!(std::fs::read(&second).expect("written"), [2]);
        // Another tool has its own names.
        assert_eq!(
            write_image(&dir, 1, "screen_compare", &[3]).expect("other"),
            dir.join("001-screen_compare.png")
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Answers each call from a list and keeps what it was asked.
    struct Fake {
        asked: Mutex<Vec<(String, Value, Option<String>)>>,
        answers: Mutex<Vec<Result<ToolOutcome, String>>>,
    }

    impl Forward for Fake {
        fn tools(&self) -> BoxFuture<'_, Result<Vec<ToolInfo>, String>> {
            Box::pin(async { Ok(Vec::new()) })
        }

        fn call(
            &self,
            tool: &str,
            arguments: Value,
            client: Option<String>,
        ) -> BoxFuture<'_, Result<ToolOutcome, String>> {
            self.asked
                .lock()
                .expect("asked")
                .push((tool.to_owned(), arguments, client));
            let answer = self.answers.lock().expect("answers").remove(0);
            Box::pin(async move { answer })
        }
    }

    fn outcome(report: Value, png: Option<Vec<u8>>, is_error: bool) -> ToolOutcome {
        ToolOutcome {
            report,
            png,
            response_text: None,
            is_error,
        }
    }

    fn calls(tools: &[&str]) -> Vec<Call> {
        tools
            .iter()
            .map(|tool| Call {
                tool: (*tool).to_owned(),
                arguments: json!({}),
            })
            .collect()
    }

    /// BUG-097: the release line of a batch takes the lease its own acquire was given; a lease the
    /// line names is kept.
    #[tokio::test]
    async fn a_batch_releases_the_turn_with_the_lease_its_acquire_was_given() {
        let fake = Fake {
            asked: Mutex::new(Vec::new()),
            answers: Mutex::new(vec![
                Ok(outcome(
                    json!({"status": "granted", "lease_id": "abc"}),
                    None,
                    false,
                )),
                Ok(outcome(json!({"status": "released"}), None, false)),
                Ok(outcome(json!({"status": "released"}), None, false)),
            ]),
        };
        let mut batch = calls(&["desktop_acquire", "desktop_release", "desktop_release"]);
        batch[2].arguments = json!({ "lease_id": "named" });
        let (_, failed) = call_each(&fake, &batch, None).await;
        assert!(!failed);
        let asked = fake.asked.lock().expect("asked");
        assert_eq!(asked[0].1, json!({}));
        assert_eq!(asked[1].1, json!({ "lease_id": "abc" }));
        assert_eq!(asked[2].1, json!({ "lease_id": "named" }));
    }

    #[tokio::test]
    async fn the_calls_run_in_order_under_one_client_name_and_images_are_written() {
        let dir = std::env::temp_dir().join(format!("motus-tool-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let fake = Fake {
            asked: Mutex::new(Vec::new()),
            answers: Mutex::new(vec![
                Ok(outcome(json!({"status": "granted"}), None, false)),
                Ok(outcome(
                    json!({"status": "taken"}),
                    Some(vec![137, 80]),
                    false,
                )),
                Ok(outcome(json!({"status": "refused"}), None, true)),
            ]),
        };
        let (lines, failed) = call_each(
            &fake,
            &calls(&["desktop_acquire", "screen_capture", "mouse_click"]),
            Some(&dir),
        )
        .await;
        assert!(failed, "a refused call makes the run fail");
        assert_eq!(lines.len(), 3, "a refused call does not stop the rest");
        let asked = fake.asked.lock().expect("asked");
        let tools: Vec<&str> = asked.iter().map(|(tool, ..)| tool.as_str()).collect();
        assert_eq!(tools, ["desktop_acquire", "screen_capture", "mouse_click"]);
        assert!(
            asked
                .iter()
                .all(|(.., client)| client.as_deref() == Some(CLIENT))
        );
        let image = dir.join("002-screen_capture.png");
        assert_eq!(lines[1]["image"], json!(image.display().to_string()));
        assert_eq!(std::fs::read(&image).expect("written"), [137, 80]);
        assert!(lines[0].get("image").is_none());
        assert_eq!(lines[2]["is_error"], true);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// BUG-052 and its Codex review: a run that stops early while it holds the turn still sends its
    /// release; one that does not hold it sends nothing more.
    #[tokio::test]
    async fn a_run_that_stops_early_holding_the_turn_gives_it_back() {
        let fake = Fake {
            asked: Mutex::new(Vec::new()),
            answers: Mutex::new(vec![
                Ok(outcome(json!({"status": "granted"}), None, false)),
                Err("the running Motus closed the connection".into()),
                Ok(outcome(json!({"status": "released"}), None, false)),
            ]),
        };
        let run = calls(&[
            "desktop_acquire",
            "mouse_click",
            "screen_capture",
            "desktop_release",
        ]);
        let (lines, failed) = call_each(&fake, &run, None).await;
        assert!(failed);
        let asked: Vec<String> = fake
            .asked
            .lock()
            .expect("asked")
            .iter()
            .map(|(t, ..)| t.clone())
            .collect();
        assert_eq!(asked, ["desktop_acquire", "mouse_click", "desktop_release"]);
        assert_eq!(lines.len(), 3);
        assert_eq!(lines[2]["tool"], "desktop_release");

        // An acquire that was refused holds nothing: nothing more is sent.
        let fake = Fake {
            asked: Mutex::new(Vec::new()),
            answers: Mutex::new(vec![
                Ok(outcome(json!({"status": "refused"}), None, true)),
                Err("the running Motus closed the connection".into()),
            ]),
        };
        let (lines, _) = call_each(&fake, &run, None).await;
        assert_eq!(fake.asked.lock().expect("asked").len(), 2);
        assert_eq!(lines.len(), 2);
    }

    #[tokio::test]
    async fn a_call_that_cannot_reach_motus_stops_the_rest() {
        let fake = Fake {
            asked: Mutex::new(Vec::new()),
            answers: Mutex::new(vec![
                Ok(outcome(json!({}), None, false)),
                Err("the running Motus closed the connection".into()),
            ]),
        };
        let (lines, failed) = call_each(&fake, &calls(&["a", "b", "c"]), None).await;
        assert!(failed);
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[1]["error"], "the running Motus closed the connection");
        assert_eq!(
            fake.asked.lock().expect("asked").len(),
            2,
            "c was not called"
        );
    }
}
