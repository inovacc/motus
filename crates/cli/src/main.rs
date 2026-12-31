//! The `motus` program. It parses the command line ([`commands`]) and calls the library; the
//! engine, the server and the tray are the library's. Output lines go to stdout, except for
//! `mcp stdio`, where stdout carries the protocol and the lines go to stderr.

mod autostart;
mod build;
mod clipboard;
mod commands;
mod context;
mod control;
mod doctor;
mod pair;
mod peer;
mod self_update;
mod target;
mod tool;

use std::process::ExitCode;
use std::sync::Arc;

use clap::Parser;
use commands::{AiAction, AiKeyAction, Cli, Command, Mcp};

fn main() -> ExitCode {
    if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("__self-update")) {
        return match self_update::apply() {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => {
                eprintln!("motus: automatic update: {error}");
                ExitCode::FAILURE
            }
        };
    }
    self_update::on_start();
    let cli = Cli::parse();
    if std::env::args().nth(1).as_deref() == Some("serve") {
        eprintln!("motus: `serve` is now `run`; `serve` stops working after 2027-01-31.");
    }
    let out: motus::Lines = Arc::new(|line| println!("{line}"));
    let err: motus::Lines = Arc::new(|line| eprintln!("{line}"));
    // No command is a double click (or `motus` alone): the icon in the notification area and
    // nothing else. `motus run` with its icon is the same start from the autostart Run key, a
    // shortcut or the installer (marina, 2026-12-11: a Windows Terminal window stayed open over
    // the application under test, and closing it ended Motus). A console opened only for this
    // process is let go of; one shared with a shell is kept, so `motus run` typed at a prompt
    // still prints there. `--no-tray` keeps it: the console is then the only way to stop Motus.
    let tray_start = matches!(cli.command, None | Some(Command::Run { no_tray: false }));
    let alone = tray_start && motus::leave_own_console();
    let outcome = match cli.command.unwrap_or(Command::Run { no_tray: false }) {
        Command::Run { no_tray } => run(out, no_tray),
        Command::Status => status(out),
        Command::Doctor => motus::doctor(out),
        Command::Autostart { action } => autostart::autostart(out, action),
        Command::Restart => restart(out),
        Command::Update { check } => motus::update(out, check),
        Command::Config => motus::show_config(out),
        Command::Keycast { action } => motus::keycast(
            out,
            match action.unwrap_or(commands::KeycastCommand::Status) {
                commands::KeycastCommand::Show => motus::KeycastAction::Show,
                commands::KeycastCommand::Hide => motus::KeycastAction::Hide,
                commands::KeycastCommand::Capture { state } => {
                    motus::KeycastAction::Capture(state == "on")
                }
                commands::KeycastCommand::Status => motus::KeycastAction::Status,
            },
        ),
        Command::Grid { action } => motus::sight(
            out,
            motus::Sight::Grid,
            action.and_then(commands::SightCommand::on),
        ),
        Command::Targets { action } => motus::sight(
            out,
            motus::Sight::Targets,
            action.and_then(commands::SightCommand::on),
        ),
        Command::Debug { export, sizes } => motus::debug(out, export, sizes),
        Command::Approvals { action } => match action {
            Some(commands::ApprovalAction::Show { id }) => motus::approval_preview(out, id),
            action => motus::approvals(
                out,
                match action {
                    None | Some(commands::ApprovalAction::List) => None,
                    Some(commands::ApprovalAction::Approve { id }) => Some((id, true)),
                    Some(commands::ApprovalAction::Deny { id }) => Some((id, false)),
                    Some(commands::ApprovalAction::Show { .. }) => unreachable!(),
                },
            ),
        },
        Command::Skills { action } => motus::skills(
            out,
            match action {
                None | Some(commands::SkillAction::List) => None,
                Some(commands::SkillAction::Approve { name }) => Some((name, true)),
                Some(commands::SkillAction::Disable { name }) => Some((name, false)),
            },
        ),
        Command::Do {
            objective,
            read_only,
            browse,
            navigate,
            clipboard_secret,
            paste_file,
            agent,
            vision_route,
            queue_ms,
            max_tokens,
            timeout_ms,
            max_steps,
            urgent,
            job,
            operator_asked,
        } => motus::objective_budgeted(
            out,
            objective,
            read_only,
            browse,
            clipboard_secret,
            agent,
            paste_file,
            vision_route,
            queue_ms,
            motus::Budget {
                max_tokens,
                timeout_ms,
                max_steps,
                urgent,
                navigate,
                job,
                asked: operator_asked,
            },
        ),
        Command::Queue { action } => match action {
            commands::QueueAction::Join { app, wait_ms } => motus::queue_join(out, app, wait_ms),
            commands::QueueAction::Leave { job } => motus::queue_leave(out, job),
            commands::QueueAction::List => motus::queue_list(out),
        },
        Command::Quiz { action: None } => motus::quiz(out),
        Command::Quiz {
            action: Some(commands::QuizAction::Answer { choice }),
        } => motus::quiz_answer(out, &choice),
        Command::Tool {
            name,
            arguments,
            batch,
            images,
        } => tool::run(&out, &err, name, arguments, batch, images),
        Command::Clipboard { action } => clipboard::run(
            &out,
            &err,
            match action {
                commands::ClipboardAction::Copy { file } => clipboard::Act::Copy { file },
                commands::ClipboardAction::Read => clipboard::Act::Read,
                commands::ClipboardAction::Paste { file, window, name } => clipboard::Act::Paste {
                    file,
                    target: match (window, name) {
                        (Some(id), _) => clipboard::Target::Window(id),
                        (None, Some(name)) => clipboard::Target::Named(name),
                        (None, None) => clipboard::Target::Front,
                    },
                },
            },
        ),
        Command::Panel { open } => motus::panel(out, open),
        Command::Trail { tool, denied, most } => motus::trail(out, tool, denied, most),
        Command::Calls {
            action:
                Some(commands::CallsAction::Summary {
                    caller,
                    hours,
                    phases,
                }),
            ..
        } => motus::calls_summary(out, caller, hours, phases),
        Command::Calls {
            action: None,
            caller,
            most,
            follow,
        } => motus::calls(out, caller, most, follow),
        Command::Measure { action } => motus::measure(
            out,
            match action {
                commands::MeasureAction::List => motus::Measure::List,
                commands::MeasureAction::Run { case, times } => motus::Measure::Run { case, times },
                commands::MeasureAction::Report => motus::Measure::Report,
            },
        ),
        Command::Acquisitions {
            action: commands::AcquisitionsAction::Resume { id },
        } => motus::acquisition_resume(out, id),
        Command::Operations {
            action: Some(commands::OperationsAction::Summary { hours }),
        } => motus::operations_summary(out, hours),
        Command::Operations { action } => motus::operations(
            out,
            match action {
                Some(commands::OperationsAction::Show { id }) => Some(id),
                None
                | Some(
                    commands::OperationsAction::List | commands::OperationsAction::Summary { .. },
                ) => None,
            },
        ),
        Command::Apps { action } => match action {
            None | Some(commands::AppsAction::List) => motus::apps(out, None, None),
            Some(commands::AppsAction::Show { application }) => {
                motus::apps(out, Some(application), None)
            }
            Some(commands::AppsAction::Forget { id }) => motus::apps(out, None, Some(id)),
        },
        Command::Files { action } => motus::files(
            out,
            match action {
                None | Some(commands::FilesAction::List) => None,
                Some(commands::FilesAction::Show { id }) => Some((id, false)),
                Some(commands::FilesAction::Approve { id }) => Some((id, true)),
            },
        ),
        Command::Learning { action } => motus::learning(
            out,
            match action {
                None | Some(commands::LearningAction::List) => None,
                Some(commands::LearningAction::Approve { id }) => Some((id, "active")),
                Some(commands::LearningAction::Reject { id }) => Some((id, "rejected")),
                Some(commands::LearningAction::Revoke { id }) => Some((id, "revoked")),
            },
        ),
        Command::Memory { action } => motus::memory(
            out,
            match action {
                None => motus::MemoryAction::List { revoked_too: false },
                Some(commands::MemoryAction::List { all }) => {
                    motus::MemoryAction::List { revoked_too: all }
                }
                Some(commands::MemoryAction::Export) => motus::MemoryAction::Export,
                Some(commands::MemoryAction::Forget { id }) => motus::MemoryAction::Forget(id),
                Some(commands::MemoryAction::Delete { id }) => motus::MemoryAction::Delete(id),
            },
        ),
        Command::Mcp(Mcp::Stdio {
            own_engine,
            port,
            relay,
        }) => match relay.as_deref() {
            // The relay is this process's: its model calls must run here, so it serves with its
            // own engine and never forwards to a Motus in the notification area.
            Some(relay) => match motus::use_model_relay(relay) {
                Ok(()) => {
                    err(&format!("model calls go over the relay on {relay}"));
                    motus::mcp_stdio_on(err, motus::Stop::new(), port.as_deref())
                }
                Err(why) => Err(format!("the model relay could not start: {why}").into()),
            },
            None => mcp_stdio(err, own_engine, port.as_deref()),
        },
        Command::Mcp(Mcp::Setup) => motus::mcp_setup(out),
        // Cargo's exit code goes out as the system gave it (a crash code is wider than a u8),
        // and the lines of `motus build` are Cargo's own plus a few on stderr.
        Command::Build(args) => match build::run(args) {
            Ok(code) => std::process::exit(code),
            Err(error) => Err(error),
        },
        Command::Pair(action) => pair::run(action),
        Command::Peer(action) => peer::run(action),
        Command::Ai(AiAction::Key(AiKeyAction::Set)) => ai_key_set(out),
        Command::Ai(AiAction::Check) => motus::ai_check(out),
        Command::Ai(AiAction::Models) => motus::ai_models(out),
        Command::Ai(AiAction::Judge { operation, verdict }) => {
            motus::ai_judge(out, &operation, verdict == "right")
        }
        Command::System => motus::system(out),
        Command::Commands => {
            print!("{}", commands::markdown());
            Ok(0)
        }
        Command::Aicontext { json, compact } => {
            print!("{}", context::aicontext(json, compact));
            Ok(0)
        }
        Command::Cmdtree {
            json,
            brief,
            command,
        } => match context::cmdtree(json, brief, command.as_deref()) {
            Ok(text) => {
                print!("{text}");
                Ok(0)
            }
            Err(reason) => {
                eprintln!("motus: {reason}");
                Ok(1)
            }
        },
    };
    match outcome {
        Ok(code) => ExitCode::from(code),
        Err(error) => {
            if alone {
                // Nobody reads a line: the reason Motus did not stay is said in a box.
                motus::tell_person(&format!("Motus could not keep running: {error}"));
            } else {
                eprintln!("motus: {error}");
            }
            ExitCode::from(1)
        }
    }
}

/// `motus ai key set`: the key comes through a pipe or, at a terminal, is typed or pasted with
/// only `aik_` and four characters shown and the rest masked.
fn ai_key_set(out: motus::Lines) -> motus::Outcome {
    use std::io::IsTerminal as _;
    let mut input = std::io::stdin();
    if input.is_terminal() {
        return motus::ai_key_type(out);
    }
    motus::ai_key_set(out, &mut input)
}

/// `motus run`: the server, with the control pipe served beside it. When a Motus of this user
/// already serves the pipe, nothing more is started: there is one per user. When the pipe's name
/// cannot be made, the server runs without it and says so.
fn run(out: motus::Lines, no_tray: bool) -> motus::Outcome {
    let options = motus::RunOptions {
        ctrl_c: true,
        tray: !no_tray,
    };
    match motus::control_pipe_name() {
        Ok(name) if control::probe(&name) == control::Probe::Ours => {
            out("Motus is already running in the notification area; nothing more was started");
            Ok(0)
        }
        Ok(name) => motus::run_with(
            out,
            motus::Stop::new(),
            options,
            vec![Box::new(control::Control::new(name))],
        ),
        Err(error) => {
            out(&format!("control pipe unavailable: {error}"));
            motus::run(out, motus::Stop::new(), options)
        }
    }
}

/// `motus restart`: the Motus running now quits, as Quit in its tray menu does, and this program starts
/// in its place. After an update renamed the running file aside and put the new one at its path, this
/// program is the new one (M-46). With none running, this program starts.
fn restart(out: motus::Lines) -> motus::Outcome {
    let name = motus::control_pipe_name()?;
    match control::probe(&name) {
        control::Probe::Ours => {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()?;
            match runtime.block_on(control::ask_quit(&name)) {
                Ok(true) => {}
                Ok(false) => {
                    out(
                        "the running Motus is older than motus restart and does not quit on request: quit it from its tray icon, then run motus restart again",
                    );
                    return Ok(1);
                }
                Err(e) => {
                    return Err(format!("could not ask the running Motus to quit: {e}").into());
                }
            }
            let pause = std::time::Duration::from_millis(100);
            let tries = u32::try_from(control::QUIT_WAIT.as_millis() / pause.as_millis())
                .unwrap_or(u32::MAX);
            let mut gone = false;
            for _ in 0..tries {
                if control::probe(&name) == control::Probe::Absent {
                    gone = true;
                    break;
                }
                std::thread::sleep(pause);
            }
            if !gone {
                return Err(format!(
                    "the running Motus did not let go of the control pipe within {} s",
                    control::QUIT_WAIT.as_secs()
                )
                .into());
            }
        }
        control::Probe::Absent => {}
        control::Probe::Foreign(why) => {
            return Err(format!("the control pipe is not this user's ({why})").into());
        }
    }
    let pid =
        control::start_host_and_wait(&name).map_err(|why| format!("Motus did not start: {why}"))?;
    let exe = std::env::current_exe()
        .map(|p| p.display().to_string())
        .unwrap_or_default();
    out(&format!(
        "Motus {} runs from {exe} (process {pid})",
        env!("CARGO_PKG_VERSION")
    ));
    Ok(0)
}

/// `motus mcp stdio`: every tool call is forwarded to the one Motus in the notification area and
/// this process builds no engine. When none is up, it is started first. Only when it cannot be
/// started does this process have its own engine, and it says why. A pipe that exists and is not
/// this user's is an error: no engine is started beside it. With `own_engine` none is started:
/// with no Motus up, this process has its own engine, as before.
fn mcp_stdio(err: motus::Lines, own_engine: bool, port: Option<&str>) -> motus::Outcome {
    let name = motus::control_pipe_name()?;
    let forward = |err: motus::Lines, name: String| {
        motus::mcp_stdio_forward_on(
            err,
            motus::Stop::new(),
            std::sync::Arc::new(control::PipeForward::new(name)),
            port,
        )
    };
    match control::probe(&name) {
        control::Probe::Ours => forward(err, name),
        control::Probe::Absent if own_engine => {
            err("no Motus is running and --own-engine was given; this process has its own engine");
            motus::mcp_stdio_on(err, motus::Stop::new(), port)
        }
        control::Probe::Absent => match control::start_host_and_wait(&name) {
            Ok(pid) => {
                err(&format!(
                    "no Motus was running; one was started in the notification area (pid {pid}) and every call goes to it"
                ));
                forward(err, name)
            }
            Err(why) => {
                err(&format!(
                    "no Motus is running and none could be started in the notification area ({why}); this process has its own engine"
                ));
                motus::mcp_stdio_on(err, motus::Stop::new(), port)
            }
        },
        control::Probe::Foreign(why) => Err(format!(
            "the control pipe {name} exists but is not this user's ({why}); \
             not starting an engine beside it"
        )
        .into()),
    }
}

/// `motus status`: the library's lines, with the mode the Motus that is running says it is in.
/// The `input` line says how long ago Windows last saw input; this process reads it itself, so it
/// is printed with no Motus running too (BACKLOG M-116).
fn status(out: motus::Lines) -> motus::Outcome {
    let report = running_report();
    let said = |key: &str| {
        report
            .as_ref()
            .and_then(|r| r[key].as_str())
            .map(str::to_owned)
    };
    let (mode, version) = (said("mode"), said("version"));
    if let Some(turn) = report
        .as_ref()
        .and_then(|r| desktop_line(&r["desktop_turn"]))
    {
        out(&turn);
    }
    if let Some(line) = report
        .as_ref()
        .and_then(|r| match r["person"]["state"].as_str() {
            Some("pristine") => Some("not here since Motus last acted".to_owned()),
            _ => motus::person_line(&r["person"]),
        })
    {
        out(&format!("person    {line}"));
    }
    if let Some(line) = input_line(win32::input_idle_ms()) {
        out(&line);
    }
    motus::status_running(out, mode, version)
}

/// How long ago Windows last saw input, a program's input included; `None` when Windows does not
/// say.
fn input_line(idle_ms: Option<u64>) -> Option<String> {
    let s = idle_ms? / 1000;
    let ago = if s < 60 {
        format!("{s} s ago")
    } else {
        format!("{s} s ago ({} min)", s / 60)
    };
    Some(format!(
        "input     {ago}, as Windows counts it (a program's input too)"
    ))
}

/// Who is using the desktop and who waits for it, in order (BUG-203); `None` when the running
/// Motus did not say.
fn desktop_line(turn: &serde_json::Value) -> Option<String> {
    let waiting = turn["waiting"].as_u64()?;
    let mut line = match turn["held_by_label"].as_str() {
        Some(label) => match turn["held_for_ms"].as_u64() {
            Some(ms) => format!("desktop   used by {label} for {} s", ms / 1000),
            None => format!("desktop   used by {label}"),
        },
        None => "desktop   free".to_owned(),
    };
    if waiting > 0 {
        line.push_str(&format!("; {waiting} waiting"));
        let names: Vec<String> = turn["queue"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|w| {
                let label = w["label"].as_str()?;
                Some(if w["urgent"] == true {
                    format!("{label} (urgent)")
                } else {
                    label.to_owned()
                })
            })
            .collect();
        if !names.is_empty() {
            line.push_str(&format!(": {}", names.join(", ")));
        }
    }
    Some(line)
}

/// What the running Motus answers to its `status` tool (BUG-092). Only a control pipe that
/// already exists and is this user's is asked, for at most two seconds: `motus status` starts no
/// Motus and never waits on one. `None` when none is up or it did not
/// answer.
fn running_report() -> Option<serde_json::Value> {
    use motus::Forward as _;
    let name = motus::control_pipe_name().ok()?;
    if !matches!(control::probe(&name), control::Probe::Ours) {
        return None;
    }
    let forward = control::PipeForward::new(name);
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .ok()?;
    let answer = runtime
        .block_on(async {
            tokio::time::timeout(
                std::time::Duration::from_secs(2),
                forward.call(
                    "status",
                    serde_json::json!({}),
                    Some("motus status".to_owned()),
                ),
            )
            .await
        })
        .ok()?
        .ok()?;
    Some(answer.report)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    /// BUG-203: the person reads who uses the desktop and who waits, in order.
    #[test]
    fn the_desktop_line_names_the_one_using_it_and_the_ones_waiting() {
        let line = |turn| super::desktop_line(&turn);
        assert_eq!(
            line(json!({ "waiting": 0, "queue": [] })).as_deref(),
            Some("desktop   free")
        );
        assert_eq!(
            line(json!({ "held_by_label": "motus operation ab", "held_for_ms": 12_900, "waiting": 2, "queue": [
                { "position": 1, "label": "motus operation cd", "urgent": true },
                { "position": 2, "label": "legein", "urgent": false },
            ] }))
            .as_deref(),
            Some("desktop   used by motus operation ab for 12 s; 2 waiting: motus operation cd (urgent), legein")
        );
        // A running Motus of an earlier version gives only the label and the count.
        assert_eq!(
            line(json!({ "held_by_label": "a", "waiting": 1 })).as_deref(),
            Some("desktop   used by a; 1 waiting")
        );
        assert_eq!(line(serde_json::Value::Null), None);
    }

    /// M-116: the whole line, in seconds, and from a minute on in whole minutes too.
    #[test]
    fn the_input_line_says_the_seconds_and_from_a_minute_the_minutes() {
        for (ms, ago) in [
            (0, "0 s ago"),
            (59_999, "59 s ago"),
            (60_000, "60 s ago (1 min)"),
            (899_999, "899 s ago (14 min)"),
            (900_000, "900 s ago (15 min)"),
        ] {
            assert_eq!(
                super::input_line(Some(ms)),
                Some(format!(
                    "input     {ago}, as Windows counts it (a program's input too)"
                ))
            );
        }
    }

    #[test]
    fn the_input_line_starts_in_the_column_of_the_other_lines() {
        let line = super::input_line(Some(5_000)).unwrap();
        assert_eq!(&line[..10], "input     ");
        assert_eq!(&line[10..11], "5");
    }

    #[test]
    fn no_input_line_when_windows_does_not_say() {
        assert_eq!(super::input_line(None), None);
    }

    #[test]
    fn the_largest_time_does_not_overflow() {
        assert!(super::input_line(Some(u64::MAX)).is_some());
    }
}
