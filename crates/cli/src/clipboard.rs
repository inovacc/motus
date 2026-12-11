//! `motus clipboard`: the clipboard of the running Motus from the command line, as PowerShell's
//! `Get-Clipboard` and `Set-Clipboard` are, plus a paste into a window. Text goes from standard
//! input or a file to the clipboard and into the window with Ctrl+V without passing through any
//! agent or model. Every call goes over the control pipe as `motus tool` does: the same gate, the
//! same history, the same desktop turn. What this command writes to its own output is the text
//! only for `read`; `copy` and `paste` print the history entry and counts, never the text.

use std::io::Read;
use std::path::Path;

use motus::{Forward, ToolOutcome};
use serde_json::{Value, json};

/// The name the running Motus shows the person for these calls.
const CLIENT: &str = "motus-cli";

/// The most text `clipboard_copy` takes (1 MiB), checked here first so a large input is refused
/// before it is sent.
pub const MAX_BYTES: usize = 1 << 20;

/// The text to put on the clipboard: the file's content when a path is given, else standard
/// input, read whole. Refused when it is empty, not UTF-8 or larger than [`MAX_BYTES`].
pub fn text_from(file: Option<&Path>, stdin: &mut dyn Read) -> Result<String, String> {
    let mut bytes = Vec::new();
    let limit = u64::try_from(MAX_BYTES)
        .unwrap_or(u64::MAX)
        .saturating_add(1);
    match file {
        Some(path) => std::fs::File::open(path)
            .and_then(|f| f.take(limit).read_to_end(&mut bytes))
            .map_err(|e| format!("{} could not be read: {e}", path.display()))?,
        None => stdin
            .take(limit)
            .read_to_end(&mut bytes)
            .map_err(|e| format!("standard input could not be read: {e}"))?,
    };
    if bytes.len() > MAX_BYTES {
        return Err(format!("the text is larger than {MAX_BYTES} bytes"));
    }
    if bytes.is_empty() {
        return Err("there is no text to copy".into());
    }
    String::from_utf8(bytes).map_err(|_| "the text is not UTF-8".into())
}

/// Where a paste goes: the window in front, or one brought to the front first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    Front,
    Window(i64),
    Named(String),
}

/// Whether a tool did not do what it was asked: flagged as an error, or answered with a status that
/// is not a success (some tools answer `waiting` or `partial` without the error flag).
fn not_done(outcome: &ToolOutcome) -> bool {
    outcome.is_error
        || matches!(
            outcome.report["status"].as_str(),
            Some("refused" | "failed" | "partial" | "interrupted" | "waiting" | "cancelled")
        )
}

async fn call(forward: &dyn Forward, tool: &str, arguments: Value) -> Result<ToolOutcome, String> {
    let outcome = forward
        .call(tool, arguments, Some(CLIENT.to_owned()))
        .await?;
    if not_done(&outcome) {
        let report = &outcome.report;
        let why = ["detail", "error", "reason", "message", "code", "status"]
            .iter()
            .find_map(|field| report[*field].as_str())
            .unwrap_or("refused");
        return Err(format!("{tool}: {why}"));
    }
    Ok(outcome)
}

/// `text` on the clipboard, recorded in the history. Returns the entry id.
pub async fn copy(forward: &dyn Forward, text: String) -> Result<String, String> {
    let outcome = call(forward, "clipboard_copy", json!({ "text": text })).await?;
    outcome.report["entry"]["id"]
        .as_str()
        .map(str::to_owned)
        .ok_or_else(|| "clipboard_copy answered with no entry id".into())
}

/// The text on the clipboard now; `None` when it is empty or not text.
pub async fn read(forward: &dyn Forward) -> Result<Option<String>, String> {
    let outcome = call(forward, "clipboard_read", json!({})).await?;
    Ok(outcome.report["entry"]["text"].as_str().map(str::to_owned))
}

/// `text` put on the clipboard and pasted with Ctrl+V into `target`, inside one desktop turn that
/// is released at the end, on a failure too. Returns the paste's report.
pub async fn paste(forward: &dyn Forward, text: String, target: &Target) -> Result<Value, String> {
    let entry = copy(forward, text).await?;
    let acquired = call(
        forward,
        "desktop_acquire",
        json!({ "label": "motus clipboard paste" }),
    )
    .await?;
    // Without a lease the turn is not this process's: nothing is brought forward or pasted.
    let Some(lease) = acquired.report["lease_id"].as_str().map(str::to_owned) else {
        return Err("desktop_acquire: no turn was granted".into());
    };
    let pasted = async {
        match target {
            Target::Front => {}
            Target::Window(id) => {
                call(forward, "windows_activate", json!({ "window_id": id })).await?;
            }
            Target::Named(name) => {
                call(forward, "windows_activate", json!({ "name": name })).await?;
            }
        }
        call(forward, "clipboard_paste", json!({ "entry_id": entry }))
            .await
            .map(|outcome| outcome.report)
    }
    .await;
    let _ = call(forward, "desktop_release", json!({ "lease_id": lease })).await;
    pasted
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use motus::{BoxFuture, ToolInfo};

    use super::*;

    struct Fake {
        asked: Mutex<Vec<(String, Value)>>,
        answers: Mutex<Vec<ToolOutcome>>,
    }

    impl Fake {
        fn new(answers: Vec<ToolOutcome>) -> Self {
            Self {
                asked: Mutex::new(Vec::new()),
                answers: Mutex::new(answers),
            }
        }

        fn tools(&self) -> Vec<String> {
            self.asked
                .lock()
                .expect("asked")
                .iter()
                .map(|(tool, _)| tool.clone())
                .collect()
        }
    }

    impl Forward for Fake {
        fn tools(&self) -> BoxFuture<'_, Result<Vec<ToolInfo>, String>> {
            Box::pin(async { Ok(Vec::new()) })
        }

        fn call(
            &self,
            tool: &str,
            arguments: Value,
            _client: Option<String>,
        ) -> BoxFuture<'_, Result<ToolOutcome, String>> {
            self.asked
                .lock()
                .expect("asked")
                .push((tool.to_owned(), arguments));
            let answer = self.answers.lock().expect("answers").remove(0);
            Box::pin(async move { Ok(answer) })
        }
    }

    fn ok(report: Value) -> ToolOutcome {
        ToolOutcome {
            report,
            png: None,
            response_text: None,
            is_error: false,
        }
    }

    fn refused(code: &str) -> ToolOutcome {
        ToolOutcome {
            report: json!({ "status": "refused", "code": code }),
            png: None,
            response_text: None,
            is_error: true,
        }
    }

    fn block_on<F: std::future::Future>(f: F) -> F::Output {
        tokio::runtime::Builder::new_current_thread()
            .build()
            .expect("runtime")
            .block_on(f)
    }

    #[test]
    fn the_text_comes_from_a_file_or_standard_input_and_is_refused_empty_too_large_or_not_utf8() {
        let mut stdin: &[u8] = b"from stdin\n";
        assert_eq!(text_from(None, &mut stdin), Ok("from stdin\n".into()));
        let dir = std::env::temp_dir().join(format!("motus-cli-clip-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("dir");
        let file = dir.join("t.txt");
        std::fs::write(&file, "from file").expect("write");
        let mut unused: &[u8] = b"ignored";
        assert_eq!(text_from(Some(&file), &mut unused), Ok("from file".into()));
        let mut empty: &[u8] = b"";
        assert!(text_from(None, &mut empty).is_err());
        let mut bad: &[u8] = &[0xff, 0xfe];
        assert!(text_from(None, &mut bad).is_err());
        let exact = vec![b'a'; MAX_BYTES];
        assert_eq!(
            text_from(None, &mut exact.as_slice()).map(|t| t.len()),
            Ok(MAX_BYTES)
        );
        let over = vec![b'a'; MAX_BYTES + 1];
        assert!(text_from(None, &mut over.as_slice()).is_err());
        assert!(text_from(Some(&dir.join("absent.txt")), &mut unused).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_paste_copies_takes_the_turn_brings_the_window_pastes_and_releases_the_turn() {
        let fake = Fake::new(vec![
            ok(json!({ "entry": { "id": "e1", "text": "x" } })),
            ok(json!({ "lease_id": "L" })),
            ok(json!({ "status": "completed" })),
            ok(json!({ "status": "completed", "entry_id": "e1" })),
            ok(json!({ "released": true })),
        ]);
        let report = block_on(paste(&fake, "x".into(), &Target::Window(7))).expect("pasted");
        assert_eq!(report["entry_id"], "e1");
        assert_eq!(
            fake.tools(),
            [
                "clipboard_copy",
                "desktop_acquire",
                "windows_activate",
                "clipboard_paste",
                "desktop_release"
            ]
        );
        let asked = fake.asked.lock().expect("asked");
        assert_eq!(asked[2].1, json!({ "window_id": 7 }));
        assert_eq!(asked[3].1, json!({ "entry_id": "e1" }));
        assert_eq!(asked[4].1, json!({ "lease_id": "L" }));
    }

    #[test]
    fn a_window_that_cannot_come_to_the_front_pastes_nothing_and_still_releases_the_turn() {
        let fake = Fake::new(vec![
            ok(json!({ "entry": { "id": "e1" } })),
            ok(json!({ "lease_id": "L" })),
            refused("foreground_refused"),
            ok(json!({ "released": true })),
        ]);
        let failed = block_on(paste(&fake, "x".into(), &Target::Named("notepad".into())));
        assert!(failed.unwrap_err().contains("foreground_refused"));
        assert_eq!(
            fake.tools(),
            [
                "clipboard_copy",
                "desktop_acquire",
                "windows_activate",
                "desktop_release"
            ]
        );
    }

    #[test]
    fn a_paste_into_the_front_window_brings_no_window_and_a_busy_desktop_pastes_nothing() {
        let fake = Fake::new(vec![
            ok(json!({ "entry": { "id": "e1" } })),
            ok(json!({ "lease_id": "L" })),
            ok(json!({ "status": "completed" })),
            ok(json!({})),
        ]);
        block_on(paste(&fake, "x".into(), &Target::Front)).expect("pasted");
        assert_eq!(
            fake.tools(),
            [
                "clipboard_copy",
                "desktop_acquire",
                "clipboard_paste",
                "desktop_release"
            ]
        );
        let busy = Fake::new(vec![
            ok(json!({ "entry": { "id": "e1" } })),
            refused("desktop_busy"),
        ]);
        assert!(
            block_on(paste(&busy, "x".into(), &Target::Front))
                .unwrap_err()
                .contains("desktop_busy")
        );
        assert_eq!(busy.tools(), ["clipboard_copy", "desktop_acquire"]);
    }

    #[test]
    fn an_acquire_that_waited_out_or_a_paste_that_failed_is_reported_and_nothing_follows() {
        let waited = Fake::new(vec![
            ok(json!({ "entry": { "id": "e1" } })),
            ok(
                json!({ "status": "waiting", "code": "desktop_busy", "detail": "held by someone else" }),
            ),
        ]);
        let why = block_on(paste(&waited, "x".into(), &Target::Window(7))).unwrap_err();
        assert!(why.contains("held by someone else"), "{why}");
        assert_eq!(waited.tools(), ["clipboard_copy", "desktop_acquire"]);
        let failed = Fake::new(vec![
            ok(json!({ "entry": { "id": "e1" } })),
            ok(json!({ "lease_id": "L" })),
            ok(json!({ "status": "failed", "detail": "elevated window in front" })),
            ok(json!({})),
        ]);
        assert!(block_on(paste(&failed, "x".into(), &Target::Front)).is_err());
        assert_eq!(
            failed.tools(),
            [
                "clipboard_copy",
                "desktop_acquire",
                "clipboard_paste",
                "desktop_release"
            ]
        );
    }

    #[test]
    fn read_gives_the_text_or_nothing_and_copy_gives_the_entry() {
        let fake = Fake::new(vec![
            ok(json!({ "entry": { "text": "hello" } })),
            ok(json!({ "status": "completed", "code": "empty_or_non_text" })),
            ok(json!({ "entry": { "id": "e9", "text": "t" } })),
        ]);
        assert_eq!(block_on(read(&fake)), Ok(Some("hello".into())));
        assert_eq!(block_on(read(&fake)), Ok(None));
        assert_eq!(block_on(copy(&fake, "t".into())), Ok("e9".into()));
    }
}

/// What `motus clipboard` was asked to do.
#[derive(Debug)]
pub enum Act {
    Copy {
        file: Option<std::path::PathBuf>,
    },
    Read,
    Paste {
        file: Option<std::path::PathBuf>,
        target: Target,
    },
}

/// `motus clipboard`: exit code 0 done, 1 refused or failed, 2 input that cannot be read.
pub fn run(out: &motus::Lines, err: &motus::Lines, act: Act) -> motus::Outcome {
    let text = match &act {
        Act::Copy { file } | Act::Paste { file, .. } => {
            match text_from(file.as_deref(), &mut std::io::stdin().lock()) {
                Ok(text) => Some(text),
                Err(why) => {
                    err(&why);
                    return Ok(2);
                }
            }
        }
        Act::Read => None,
    };
    let forward = crate::tool::reach()?;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let chars = text.as_deref().map_or(0, |t| t.chars().count());
    let done = runtime.block_on(async {
        match (act, text) {
            (Act::Copy { .. }, Some(text)) => copy(&forward, text)
                .await
                .map(|entry| format!("copied {chars} characters (entry {entry})")),
            (Act::Paste { target, .. }, Some(text)) => paste(&forward, text, &target)
                .await
                .map(|_| format!("pasted {chars} characters")),
            (Act::Read, _) => read(&forward).await.map(Option::unwrap_or_default),
            _ => Err("no text".into()),
        }
    });
    match done {
        Ok(line) => {
            out(&line);
            Ok(0)
        }
        Err(why) => {
            err(&why);
            Ok(1)
        }
    }
}

#[cfg(test)]
mod status_tests {
    use super::*;

    fn answer(report: Value) -> ToolOutcome {
        ToolOutcome {
            report,
            png: None,
            response_text: None,
            is_error: false,
        }
    }

    #[test]
    fn a_status_that_is_not_a_success_counts_as_not_done_without_the_error_flag() {
        for status in [
            "refused",
            "failed",
            "partial",
            "interrupted",
            "waiting",
            "cancelled",
        ] {
            assert!(not_done(&answer(json!({ "status": status }))), "{status}");
        }
        for status in ["completed", "acquired"] {
            assert!(!not_done(&answer(json!({ "status": status }))), "{status}");
        }
        assert!(!not_done(&answer(json!({ "entry": { "id": "e" } }))));
    }
}
