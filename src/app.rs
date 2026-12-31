//! The commands behind the public functions in `lib.rs`: the server and the one-shot checks.
//! Everything a command says goes through the caller's [`Lines`].

use std::sync::Arc;
use std::time::Duration;

use crate::config::{Config, Paths, Token};
use crate::desktop::{self, Desktop, State};
use crate::engine::{engine, load};
use crate::extension::{EngineHandle, Extension, TrayHandle, start_all};
use crate::tools::Tools;
use crate::{Error, Lines, Outcome, RunOptions, Stop};

pub(crate) fn run(
    lines: &Lines,
    stop: Stop,
    options: RunOptions,
    extensions: Vec<Box<dyn Extension>>,
) -> Outcome {
    let (paths, config) = load()?;
    let token = Token::load_or_create(&paths, seal_token, open_token)?;
    let (desktop, border_error) = engine(&paths, &config)?;
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()?;
    let lines = Arc::clone(lines);
    runtime.block_on(async move {
        let listener = crate::server::bind(config.server.port).await.map_err(|e| {
            format!(
                "cannot listen on 127.0.0.1:{}: {e} (is another motus running?)",
                config.server.port
            )
        })?;
        // The library earlier versions left here (M-79); goes with `old_library` from 2027-01-18.
        for (file, ended) in crate::old_library::folder()
            .map(|folder| crate::old_library::remove(&folder))
            .unwrap_or_default()
        {
            let file = file.display();
            lines(&match ended {
                Ok(()) => format!("deleted {file}: Motus no longer uses AutoItX"),
                Err(why) => format!("could not delete {file}, which Motus no longer uses: {why}"),
            });
        }
        for line in banner(
            &paths,
            &config,
            &desktop,
            border_error.as_deref(),
            options.tray,
        ) {
            lines(&line);
        }
        let (stop_tx, stop_rx) = tokio::sync::watch::channel(false);
        // The icon first: the tools are told which notification, if any, to show when the
        // application using Motus changes.
        let tray = if options.tray {
            match start_tray(&desktop, &stop, &paths.config) {
                Ok(tray) => Some(tray),
                Err(e) => {
                    lines(&format!("tray icon unavailable: {e}"));
                    None
                }
            }
        } else {
            None
        };
        // The keys on screen belong to the person's desktop, as the icon does (BACKLOG M-62).
        if options.tray {
            follow_keycast(
                paths.config.clone(),
                config.indicator.keycast,
                config.indicator.keycast_in_capture,
                Arc::clone(&lines),
                stop.clone(),
            );
        }
        if options.tray {
            crate::sight::follow(
                paths.config.clone(),
                config.indicator.switches(),
                Arc::clone(&desktop),
                Arc::clone(&lines),
                stop.clone(),
            );
        }
        // One `Tools` for the HTTP server and the handle, so a caller's rate limit is the same
        // whichever way it comes in.
        let tools = Arc::new(
            Tools::with_announcer(
                Arc::clone(&desktop),
                announcer(
                    tray_notifier(tray.as_ref()),
                    config.indicator.announce_callers,
                ),
            )
            .with_guard(crate::policy::Guard {
                policy: config.policy.clone(),
                trail: Some(paths.audit.clone()),
                approvals: Some(paths.operations.clone()),
            })
            .with_mode(
                config
                    .server
                    .mode_with(paths.ai_key.is_file() || crate::relay::active()),
            ),
        );
        desktop.set_act_notice(act_notice(
            tray_notifier(tray.as_ref()),
            config.indicator.announce_acts,
        ));
        let server = tokio::spawn(crate::server::serve(
            listener,
            Arc::clone(&tools),
            token,
            stop_rx,
        ));
        let (state_tx, state_rx) = tokio::sync::watch::channel(desktop.state());
        let watcher = tokio::spawn(watch_state(
            Arc::clone(&desktop),
            Arc::clone(&lines),
            Some(state_tx),
        ));
        let jobs = tokio::spawn(crate::tools::job_ticker(Arc::clone(&desktop)));
        let tray_updater = tray.as_ref().map(|t| {
            tokio::spawn(follow_tray(
                Arc::clone(&desktop),
                Arc::clone(t),
                config.indicator.announce_notices,
            ))
        });
        let handle = EngineHandle::new(
            tools,
            state_rx,
            tray.as_ref().map(|t| TrayHandle::new(Arc::clone(t))),
        );
        // After the tray, each as its own task.
        let running = start_all(extensions, &handle, &stop, &lines);
        if options.ctrl_c {
            tokio::select! {
                _ = tokio::signal::ctrl_c() => {}
                () = stop.stopped() => {}
            }
        } else {
            stop.stopped().await;
        }
        lines("stopping");
        // Ctrl+C reaches the extensions through the same handle the tray's Quit uses.
        stop.stop();
        running.end_at_shutdown().await;
        drop(handle);
        let _ = stop_tx.send(true);
        watcher.abort();
        jobs.abort();
        if let Some(updater) = tray_updater {
            updater.abort();
            let _ = updater.await;
        }
        // Last handle: removes the icon and ends its thread.
        drop(tray);
        let _ = server.await;
        Ok::<(), Error>(())
    })?;
    Ok(0)
}

/// The menu's "Credencial de la plataforma": the person types the key into Windows' credential
/// dialog and it is stored as `motus ai key set` stores it. The key is never shown, logged or
/// kept in a line; the person is told only whether it was stored.
fn ask_ai_key() {
    const TITLE: &str = "Motus";
    let typed = win32::person::ask_secret(
        "Motus: platform credential",
        "Paste the Motus platform key (aik_ and 64 characters). It is stored sealed for this Windows user.",
        "Motus",
    );
    let mut typed = match typed {
        Ok(Some(typed)) => typed,
        Ok(None) => return,
        Err(error) => {
            return win32::person::tell(
                TITLE,
                &format!("The credential dialog could not be opened: {error}"),
                true,
            );
        }
    };
    let quiet: Lines = Arc::new(|_: &str| {});
    let stored = ai_key_set(&quiet, &mut typed.as_slice());
    typed.fill(0);
    let (text, warning) = ai_key_told(&stored);
    win32::person::tell(TITLE, &text, warning);
}

/// What the person is told after giving the credential, and whether it is a warning.
fn ai_key_told(stored: &Outcome) -> (String, bool) {
    match stored {
        Ok(0) => ("The credential is stored, sealed for this Windows user. It applies from the next objective.".to_owned(), false),
        Ok(_) => ("That is not the shape of the key (aik_ and 64 hexadecimal characters). Nothing was stored.".to_owned(), true),
        Err(error) => (format!("The credential could not be stored: {error}"), true),
    }
}

/// The status line of the keys on screen (BACKLOG M-62).
pub(crate) fn keycast_line(on: bool, in_capture: bool) -> String {
    match (on, in_capture) {
        (false, _) => "  keycast        hidden (motus keycast show)".into(),
        (true, false) => {
            "  keycast        what Motus types and does on controls (not your keys), near the bottom of the screen; not in captures (motus keycast hide, motus keycast capture on)".into()
        }
        (true, true) => {
            "  keycast        what Motus types and does on controls (not your keys), near the bottom of the screen; in captures and recordings (motus keycast hide, motus keycast capture off)".into()
        }
    }
}

/// Keeps the keys on screen as `indicator.keycast` and `indicator.keycast_in_capture` say, for
/// the life of this process: the file is looked at once a second, so `motus keycast hide` from
/// another console takes effect here without a restart. A file that does not parse changes
/// nothing.
fn follow_keycast(
    config: std::path::PathBuf,
    on: bool,
    in_capture: bool,
    lines: Lines,
    stop: Stop,
) {
    let told = Arc::clone(&lines);
    let started = std::thread::Builder::new()
        .name("motus-keycast-follow".into())
        .spawn(move || {
            let lines = told;
            let mut running: Option<win32::keycast::Keycast> = None;
            let mut seen = None;
            let mut want = (on, in_capture);
            // Ends with the server (Codex on #269): the band goes with the Keycast it drops.
            while !stop.is_stopped() {
                match (want.0, running.as_ref()) {
                    (true, None) => {
                        match win32::keycast::Keycast::start(want.1, win32::uia::password_focused) {
                            Ok(k) => running = Some(k),
                            Err(e) => {
                                lines(&format!("keycast unavailable: {e}"));
                                return;
                            }
                        }
                    }
                    (true, Some(k)) => k.set_in_capture(want.1),
                    (false, Some(_)) => running = None,
                    (false, None) => {}
                }
                std::thread::sleep(std::time::Duration::from_secs(1));
                let stamp = std::fs::metadata(&config).and_then(|m| m.modified()).ok();
                if stamp == seen {
                    continue;
                }
                seen = stamp;
                if let Ok(c) = std::fs::read_to_string(&config)
                    .map_err(|e| e.to_string())
                    .and_then(|t| crate::config::Config::parse(&t).map_err(|e| e.to_string()))
                {
                    want = (c.indicator.keycast, c.indicator.keycast_in_capture);
                }
            }
        });
    if let Err(e) = started {
        lines(&format!("keycast unavailable: {e}"));
    }
}

/// The icon and its menu: Pause and Resume drive the emergency stop, Quit stops the server.
fn start_tray(
    desktop: &Arc<Desktop>,
    stop: &Stop,
    config: &std::path::Path,
) -> Result<Arc<win32::tray::Tray>, Error> {
    use win32::tray::{Tray, TrayEvent};
    let desktop = Arc::clone(desktop);
    let stop = stop.clone();
    let config = config.to_path_buf();
    win32::tray::show_glow(desktop.glow_menu());
    let tray = Tray::start(Box::new(move |event| match event {
        // The glow's width and colours (BACKLOG M-42): applied at once, kept in config.toml.
        TrayEvent::GlowWidth(pixels) => {
            let done = desktop.set_glow_width(pixels).and_then(|()| {
                crate::config::set_indicator(&config, "border_pixels", i64::from(pixels))
            });
            glow_told(&desktop, done);
        }
        TrayEvent::GlowColour { mode, colour } => {
            let (mode, key) = match mode {
                0 => (crate::origin::Mode::Tools, "colour_tools"),
                1 => (crate::origin::Mode::Hybrid, "colour_hybrid"),
                _ => (crate::origin::Mode::Agent, "colour_agent"),
            };
            desktop.set_glow_colour(mode, colour);
            let done = crate::config::set_indicator(&config, key, crate::config::hex(colour));
            glow_told(&desktop, done);
        }
        TrayEvent::Pause => desktop.set_emergency(true),
        TrayEvent::Resume => desktop.set_emergency(false),
        TrayEvent::Quit => stop.stop(),
        // Off the icon's thread: the page is written and handed to Windows, as `motus panel --open`.
        TrayEvent::Panel => {
            std::thread::spawn(|| {
                let _ = crate::panel(Arc::new(|_: &str| {}), true);
            });
        }
        // A console of its own, left open by the person: `motus calls --follow` (M-83).
        TrayEvent::Calls => {
            if let Err(error) = calls_window().and_then(|mut command| command.spawn()) {
                std::thread::spawn(move || {
                    win32::person::tell(
                        "Motus",
                        &format!("The calls window could not be opened: {error}"),
                        true,
                    );
                });
            }
        }
        // Off the icon's thread: the dialog waits for the person.
        TrayEvent::Credential => {
            std::thread::spawn(ask_ai_key);
        }
        // Off the icon's thread: the check and the download talk to the release source.
        TrayEvent::Update => {
            std::thread::spawn(|| {
                let (text, warning) = crate::update::update_now();
                win32::person::tell("Motus", &text, warning);
            });
        }
    }))?;
    Ok(Arc::new(tray))
}

/// After a glow choice: the menu marks what holds now, and the person is told when it could not
/// be applied or kept.
fn glow_told(desktop: &Desktop, done: Result<(), String>) {
    win32::tray::show_glow(desktop.glow_menu());
    // Off the icon's thread: the message waits for the person.
    if let Err(error) = done {
        std::thread::spawn(move || {
            win32::person::tell(
                "Motus",
                &format!("The border could not be changed or saved: {error}"),
                true,
            );
        });
    }
}

/// What shows a notification: its title and its text.
type Notifier = Arc<dyn Fn(&str, &str) + Send + Sync>;

/// The icon's notification, when there is an icon. It holds the icon weakly, so the tools never
/// keep it alive past the last handle `run` drops.
fn tray_notifier(tray: Option<&Arc<win32::tray::Tray>>) -> Option<Notifier> {
    let weak = Arc::downgrade(tray?);
    Some(Arc::new(move |title: &str, text: &str| {
        if let Some(tray) = weak.upgrade() {
            tray.notify(title, text);
        }
    }))
}

/// What the person reads when a caller starts using Motus: the title and `sentence`
/// ([`Caller::announcement`](crate::caller::Caller::announcement), in the language of the tray
/// menu, which says what kind of caller it is). Only the caller's name goes in it: never typed
/// text, a window title or screen content.
fn announcement(sentence: &str) -> (&'static str, String) {
    ("Motus", sentence.to_owned())
}

/// What the tools call when the application using Motus changes: shows the announcement through
/// `notifier`. None when there is no notifier (no icon, `--no-tray`) or the setting
/// `indicator.announce_callers` is off.
fn announcer(notifier: Option<Notifier>, enabled: bool) -> Option<crate::tools::Announcer> {
    let notifier = notifier.filter(|_| enabled)?;
    Some(Arc::new(move |sentence: &str| {
        let (title, text) = announcement(sentence);
        notifier(title, &text);
    }))
}

/// What the desktop calls when an act starts with the glow down: shows "Motus" and the act's
/// sentence through `notifier` (BACKLOG M-44). None without an icon or with
/// `indicator.announce_acts` off.
fn act_notice(notifier: Option<Notifier>, enabled: bool) -> Option<crate::desktop::ActNotice> {
    let notifier = notifier.filter(|_| enabled)?;
    Some(Arc::new(move |sentence: &str| notifier("Motus", sentence)))
}

/// What the icon shows for a state: red while an action runs, green when one may start, grey
/// for every reason agents are held back.
fn tray_state(state: &State, recording: bool) -> win32::tray::TrayState {
    use win32::tray::TrayState;
    match state {
        State::Available => TrayState::Available,
        State::Executing if recording => TrayState::Recording,
        State::Executing => TrayState::Acting,
        State::PausedByHuman { .. }
        | State::SessionLocked { .. }
        | State::SecureDesktop { .. }
        | State::EmergencyStop => TrayState::Held,
    }
}

/// Keeps the icon on the current state, posting only changes.
/// The person's notices are shown as notifications only with `show_notices`
/// (`indicator.announce_notices`); the menu counts them either way.
async fn follow_tray(desktop: Arc<Desktop>, tray: Arc<win32::tray::Tray>, show_notices: bool) {
    let mut last = None;
    let mut tick = tokio::time::interval(Duration::from_millis(200));
    // The person's notices are shown on the icon: those posted from now on (BACKLOG M-21).
    let mut shown_ms = crate::notices::notices().newest_ms();
    let started_ms = shown_ms;
    let mut ticks = 0u32;
    loop {
        tick.tick().await;
        ticks = ticks.wrapping_add(1);
        // Every two seconds. One notification replaces the one before it, so the newest is shown.
        if ticks.is_multiple_of(10) {
            // What the menu says waits: the requests still pending, the notices since the start.
            tray.waiting(
                crate::tools::approvals_waiting(),
                crate::notices::notices()
                    .to_show(crate::notices::PERSON, started_ms)
                    .len(),
            );
            let newest = crate::notices::notices()
                .to_show(crate::notices::PERSON, shown_ms)
                .pop();
            if let Some((at, text)) = newest {
                shown_ms = at;
                if show_notices {
                    tray.notify("Motus", &text);
                }
            }
        }
        let state = desktop.state();
        let shown = (
            tray_state(&state, desktop.recording_active()),
            state == State::EmergencyStop,
        );
        if last != Some(shown) {
            tray.set(shown.0, shown.1);
            last = Some(shown);
        }
    }
}

/// Serves the same tools over stdin/stdout for the one client that started this process (a
/// Claude Code subagent's inline MCP server). No port and no token: the pipe belongs to the
/// parent alone. stdout carries the protocol, so `lines` must not write there.
pub(crate) fn mcp_stdio(lines: &Lines, stop: Stop, port: Option<&str>) -> Outcome {
    // The port first: a wrong or busy port fails before any engine is built.
    let port = open_port(port)?;
    let (paths, config) = load()?;
    let (desktop, border_error) = engine(&paths, &config)?;
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()?;
    let lines = Arc::clone(lines);
    runtime.block_on(async move {
        lines(&format!(
            "motus {} serving MCP on stdio; journal {}",
            env!("CARGO_PKG_VERSION"),
            paths.journal.display()
        ));
        if let Some(e) = border_error {
            lines(&format!("action border unavailable: {e}"));
        }
        let watcher = tokio::spawn(watch_state(Arc::clone(&desktop), Arc::clone(&lines), None));
        let jobs = tokio::spawn(crate::tools::job_ticker(Arc::clone(&desktop)));
        let tools = Arc::new(
            Tools::new(Arc::clone(&desktop))
                .with_guard(crate::policy::Guard {
                    policy: config.policy.clone(),
                    trail: Some(paths.audit.clone()),
                    approvals: Some(paths.operations.clone()),
                })
                .with_mode(
                    config
                        .server
                        .mode_with(paths.ai_key.is_file() || crate::relay::active()),
                ),
        );
        let served = serve_stdio(
            crate::mcp::MotusMcp::new(tools, "stdio".into()),
            &stop,
            port,
        )
        .await;
        watcher.abort();
        jobs.abort();
        served
    })?;
    Ok(0)
}

/// The same MCP server over stdin/stdout, with no engine: every tool is the running Motus's,
/// reached through `forward`. Nothing here builds an engine or installs the input hooks.
pub(crate) fn mcp_stdio_forward(
    lines: &Lines,
    stop: Stop,
    forward: Arc<dyn crate::mcp::Forward>,
    port: Option<&str>,
) -> Outcome {
    let port = open_port(port)?;
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()?;
    runtime.block_on(async move {
        lines(&format!(
            "motus {} serving MCP on stdio, forwarding every tool call to the running Motus",
            env!("CARGO_PKG_VERSION")
        ));
        // The running Motus's version, asked once: the client is told it, not this program's.
        // When the question itself fails, nothing is known: this program's own version is given.
        let engine_version = match forward.version().await {
            Ok(version) => version,
            Err(_) => Some(env!("CARGO_PKG_VERSION").to_owned()),
        };
        // What the forwarding server refuses itself is logged where the running Motus logs: the
        // calls log of this data folder (M-83).
        let calls_log = crate::config::Paths::locate()
            .ok()
            .map(|paths| crate::calls::beside(&paths.audit));
        serve_stdio(
            crate::mcp::ForwardMcp::new(forward, engine_version, calls_log),
            &stop,
            port,
        )
        .await
    })?;
    Ok(0)
}

/// Serves `handler` on stdin/stdout, or on the serial port `port` (`COM2`), until the client
/// closes them or `stop`.
async fn serve_stdio<H: rmcp::ServerHandler>(
    handler: H,
    stop: &Stop,
    port: Option<std::fs::File>,
) -> Result<(), Error> {
    match port {
        None => serve_on(handler, rmcp::transport::stdio(), stop).await,
        Some(port) => serve_on(handler, serial_streams(port)?, stop).await,
    }
}

/// The line Motus writes on a serial port as soon as it is open, before anything else: bytes a
/// client wrote before the port was open are lost (planchet, a virtual machine's port), so a
/// client waits for this line and only then sends `initialize`. A JSON-RPC notification.
pub(crate) const SERIAL_READY: &str =
    "{\"jsonrpc\":\"2.0\",\"method\":\"notifications/motus/ready\"}";

/// The notification a client sends on a serial port to end the session: a serial line has no end of
/// input, so this line stands for it (planchet). Motus answers nothing and the process ends.
pub(crate) const SERIAL_EXIT_METHOD: &str = "notifications/motus/exit";

/// Whether `line` is the exit notification.
fn is_serial_exit(line: &[u8]) -> bool {
    serde_json::from_slice::<serde_json::Value>(line).is_ok_and(|v| {
        v["jsonrpc"] == "2.0" && v["method"] == SERIAL_EXIT_METHOD && v.get("id").is_none()
    })
}

/// Opens the serial port named, if any, and writes [`SERIAL_READY`] on it.
fn open_port(name: Option<&str>) -> Result<Option<std::fs::File>, Error> {
    use std::io::Write;
    let Some(name) = name else {
        return Ok(None);
    };
    let mut port = win32::serial::open(name).map_err(|e| e.to_string())?;
    port.write_all(format!("{SERIAL_READY}\n").as_bytes())
        .and_then(|()| port.flush())
        .map_err(|e| format!("{name} took no line: {e}"))?;
    Ok(Some(port))
}

/// The serial port `name` as the two halves of a stream. Two threads carry the bytes, because a
/// read of the port blocks: from the port to the server (an empty read is the port's wait running
/// out, not the end, so it reads again), and from the server to the port. The framing is the
/// stdio one, a JSON-RPC message per line; nothing here reads it.
fn serial_streams(
    port: std::fs::File,
) -> Result<
    (
        tokio::io::ReadHalf<tokio::io::DuplexStream>,
        tokio::io::WriteHalf<tokio::io::DuplexStream>,
    ),
    Error,
> {
    use std::io::{Read, Write};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let mut from_port = port.try_clone().map_err(|e| {
        format!("the serial port could not be shared between reading and writing: {e}")
    })?;
    let mut to_port = port;
    let (ours, theirs) = tokio::io::duplex(64 * 1024);
    let (mut their_read, mut their_write) = tokio::io::split(theirs);
    let runtime = tokio::runtime::Handle::current();
    let inbound = runtime.clone();
    std::thread::spawn(move || {
        let mut buffer = vec![0u8; 4096];
        let mut pending: Vec<u8> = Vec::new();
        loop {
            match from_port.read(&mut buffer) {
                Ok(0) => {}
                Ok(n) => {
                    pending.extend_from_slice(&buffer[..n]);
                    // Whole lines only: the exit line ends the session here, as the end of
                    // stdin would: the writer is shut down, which the server reads as the end.
                    while let Some(end) = pending.iter().position(|&b| b == b'\n') {
                        let line: Vec<u8> = pending.drain(..=end).collect();
                        if is_serial_exit(&line) {
                            let _ = inbound.block_on(their_write.shutdown());
                            return;
                        }
                        if inbound.block_on(their_write.write_all(&line)).is_err() {
                            return;
                        }
                    }
                }
                Err(_) => return,
            }
        }
    });
    std::thread::spawn(move || {
        let mut buffer = vec![0u8; 4096];
        loop {
            match runtime.block_on(their_read.read(&mut buffer)) {
                Ok(0) | Err(_) => return,
                Ok(n) => {
                    if to_port
                        .write_all(&buffer[..n])
                        .and_then(|()| to_port.flush())
                        .is_err()
                    {
                        return;
                    }
                }
            }
        }
    });
    Ok(tokio::io::split(ours))
}

/// Serves `handler` on `transport` until the client closes it or `stop`.
async fn serve_on<H, T, E, A>(handler: H, transport: T, stop: &Stop) -> Result<(), Error>
where
    H: rmcp::ServerHandler,
    T: rmcp::transport::IntoTransport<rmcp::RoleServer, E, A> + 'static,
    E: std::error::Error + Send + Sync + 'static,
{
    use rmcp::ServiceExt;
    let service = handler
        .serve(transport)
        .await
        .map_err(|e| format!("MCP over stdio did not start: {e}"))?;
    let cancel = service.cancellation_token();
    tokio::select! {
        r = service.waiting() => { r.map_err(|e| format!("MCP over stdio ended: {e}"))?; }
        () = stop.stopped() => { cancel.cancel(); }
    }
    Ok(())
}

fn banner(
    paths: &Paths,
    config: &Config,
    desktop: &Desktop,
    border_error: Option<&str>,
    tray: bool,
) -> Vec<String> {
    let screen = win32::virtual_screen();
    let mut out = vec![
        format!("Motus {}", env!("CARGO_PKG_VERSION")),
        format!("  MCP endpoint   {}", config.endpoint()),
        format!("  machine        {}", machine_name()),
        format!(
            "  desktop        {}x{} at ({}, {}), physical pixels",
            screen.width, screen.height, screen.x, screen.y
        ),
        format!("  config         {}", paths.config.display()),
        format!(
            "  token          sealed for this Windows user (DPAPI) in {}",
            paths.token.display()
        ),
        format!("  journal        {}", paths.journal.display()),
        format!(
            "  human priority physical input pauses agents for {} s",
            config.activity.resume_after_seconds
        ),
    ];
    out.push(match (desktop.border_status(), border_error) {
        (Some(true), _) => format!(
            "  action border  a {} px glow on the edge of the monitor while an action runs (kept out of captures)",
            config.indicator.border_pixels
        ),
        (Some(false), _) => format!(
            "  action border  a {} px glow while an action runs; Windows does not keep it out of captures",
            config.indicator.border_pixels
        ),
        (None, Some(e)) => format!("  action border  unavailable: {e}"),
        (None, None) => "  action border  off".into(),
    });
    out.push(if config.indicator.announce_callers {
        "  caller notice  a tray notification when another application starts using Motus".into()
    } else {
        "  caller notice  off (set indicator.announce_callers = true to enable)".into()
    });
    out.push(if config.indicator.announce_notices {
        "  notices        a tray notification for what needs you (the menu counts them either way)".into()
    } else {
        "  notices        off in notifications, counted in the menu (indicator.announce_notices = true to enable)".into()
    });
    out.push(if config.indicator.announce_acts {
        "  act notice     a tray notification naming the act and its mode when the glow comes up"
            .into()
    } else {
        "  act notice     off (set indicator.announce_acts = true to enable)".into()
    });
    // The keys on screen come with the icon: a run without it shows none (Codex on #269).
    out.push(if tray {
        keycast_line(
            config.indicator.keycast,
            config.indicator.keycast_in_capture,
        )
    } else {
        "  keycast        off in a run without the tray icon".into()
    });
    if config.recording.enabled {
        out.push(format!(
            "  screen video   local MP4 during actions at {} fps; step history: {}",
            config.recording.frames_per_second,
            paths.steps.display()
        ));
    } else {
        out.push("  screen video   off (set recording.enabled = true to enable)".into());
    }
    out.push("  Ctrl+C stops Motus.".into());
    out
}

/// Reports the automation state when it changes; every 500 ms. It only reads: it never moves the
/// pointer.
/// A `feed`, when given, is sent the state each time it changes.
async fn watch_state(
    desktop: Arc<Desktop>,
    lines: Lines,
    feed: Option<tokio::sync::watch::Sender<State>>,
) {
    let mut last: Option<String> = None;
    let mut tick = tokio::time::interval(Duration::from_millis(500));
    loop {
        tick.tick().await;
        let state = desktop.state();
        if let Some(feed) = &feed {
            feed.send_if_modified(|current| {
                let changed = *current != state;
                if changed {
                    current.clone_from(&state);
                }
                changed
            });
        }
        let label = match &state {
            State::PausedByHuman { .. } => "paused by human".to_owned(),
            other => desktop::describe(other),
        };
        if last.as_deref() != Some(&label) {
            lines(&format!("[state] {}", desktop::describe(&state)));
            last = Some(label);
        }
    }
}

/// Bound into the DPAPI blob: the token file opens only for Motus's own purpose.
const TOKEN_ENTROPY: &[u8] = b"motus bearer token v1";

fn seal_token(plain: &[u8]) -> Result<Vec<u8>, String> {
    win32::dpapi::protect(plain, TOKEN_ENTROPY).map_err(|e| e.to_string())
}

fn open_token(sealed: &[u8]) -> Result<Vec<u8>, String> {
    win32::dpapi::unprotect(sealed, TOKEN_ENTROPY).map_err(|e| e.to_string())
}

/// Bound into the DPAPI blob of the platform key, apart from the token's.
pub(crate) const AI_KEY_ENTROPY: &[u8] = b"motus inovacc ai key v1";

fn seal_ai_key(plain: &[u8]) -> Result<Vec<u8>, String> {
    win32::dpapi::protect(plain, AI_KEY_ENTROPY).map_err(|e| e.to_string())
}

pub(crate) fn open_ai_key(sealed: &[u8]) -> Result<Vec<u8>, String> {
    win32::dpapi::unprotect(sealed, AI_KEY_ENTROPY).map_err(|e| e.to_string())
}

/// `motus ai key set`: reads the key from `input` (a pipe, never the command line), checks its
/// shape and stores it sealed. The key is never written to a line.
pub(crate) fn ai_key_set(lines: &Lines, input: &mut dyn std::io::Read) -> Outcome {
    use std::io::Read as _;
    let (paths, _) = load()?;
    let mut bytes = Vec::new();
    input.take(1024).read_to_end(&mut bytes)?;
    let Some(key) = crate::ai::Key::parse(&bytes) else {
        lines("ai_key_invalid: expected aik_ and 64 hexadecimal characters; nothing was stored");
        return Ok(2);
    };
    key.store(&paths, seal_ai_key)?;
    lines(&format!(
        "the key {} is stored, sealed for this Windows user: {}",
        key.hint(),
        paths.ai_key.display()
    ));
    Ok(0)
}

/// How many characters of a key typed at a terminal are shown as they are: `aik_` and four
/// hexadecimal characters. Every later one is shown as `*`.
const KEY_SHOWN: usize = 8;

/// The most characters a typed key may have; more are not taken (a key has 68).
const KEY_TYPED_MOST: usize = 1024;

/// What one character typed at the terminal does to the key being typed.
#[derive(Debug, PartialEq, Eq)]
enum KeyStep {
    /// Write this to the terminal.
    Echo(String),
    /// Enter: the key is complete.
    Done,
    /// Ctrl+C: nothing is stored.
    Cancel,
    /// Nothing changes and nothing is written.
    Ignore,
}

/// Takes one character into `typed`. The first [`KEY_SHOWN`] characters are echoed as they are,
/// the rest as `*`; Backspace removes the last one, Enter ends, Ctrl+C cancels, other control
/// characters are ignored.
fn key_step(typed: &mut String, c: char) -> KeyStep {
    match c {
        '\r' | '\n' => KeyStep::Done,
        '\u{3}' => KeyStep::Cancel,
        '\u{8}' | '\u{7f}' => match typed.pop() {
            Some(_) => KeyStep::Echo("\u{8} \u{8}".to_owned()),
            None => KeyStep::Ignore,
        },
        c if c.is_control() => KeyStep::Ignore,
        _ if typed.chars().count() >= KEY_TYPED_MOST => KeyStep::Ignore,
        c => {
            let shown = if typed.chars().count() < KEY_SHOWN {
                c
            } else {
                '*'
            };
            typed.push(c);
            KeyStep::Echo(shown.to_string())
        }
    }
}

/// `motus ai key set` at a terminal: the person types or pastes the key, sees `aik_` and the
/// next four characters and a `*` for each other one, and presses Enter. It is stored as a piped
/// key is. Ctrl+C stores nothing.
pub(crate) fn ai_key_type(lines: &Lines) -> Outcome {
    use std::io::Write as _;
    let keys = win32::console::RawKeys::open()?;
    let mut screen = std::io::stderr();
    write!(
        screen,
        "key (aik_ and 64 hexadecimal characters; Enter stores it, Ctrl+C cancels): "
    )?;
    screen.flush()?;
    let mut typed = String::new();
    let ended = loop {
        let Some(c) = char::from_u32(u32::from(keys.next_unit()?)) else {
            continue;
        };
        match key_step(&mut typed, c) {
            KeyStep::Echo(shown) => {
                write!(screen, "{shown}")?;
                screen.flush()?;
            }
            KeyStep::Ignore => {}
            KeyStep::Done => break true,
            KeyStep::Cancel => break false,
        }
    };
    drop(keys);
    writeln!(screen)?;
    let mut bytes = std::mem::take(&mut typed).into_bytes();
    let outcome = if ended {
        ai_key_set(lines, &mut bytes.as_slice())
    } else {
        lines("ai_key_cancelled: nothing was stored");
        Ok(2)
    };
    bytes.fill(0);
    outcome
}

/// `motus ai models`: the routes Motus may ask for and what each was used for here. Nothing is
/// sent to the platform: the key is for chat only.
pub(crate) fn ai_models(lines: &Lines) -> Outcome {
    let (paths, config) = load()?;
    let (agents, _) = crate::agents::load(&paths.dir.join("agents"));
    lines(&format!(
        "platform {}   daily tokens per caller: {}",
        config.ai.base_url,
        match config.ai.daily_tokens_per_caller {
            0 => "no limit".to_owned(),
            most => most.to_string(),
        }
    ));
    let used = |since: i64| -> Vec<serde_json::Value> {
        if !paths.operations.exists() {
            return Vec::new();
        }
        crate::operations::Store::open_beside(&paths.operations)
            .and_then(|store| store.usage_by_route(since))
            .unwrap_or_default()
    };
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX));
    let (day, all) = (used(now - 86_400_000), used(0));
    // What each route read in pictures, and how the person judged it (M-55).
    let pictures: Vec<serde_json::Value> = if paths.operations.exists() {
        crate::operations::Store::open_beside(&paths.operations)
            .and_then(|store| store.vision_by_route(0))
            .unwrap_or_default()
    } else {
        Vec::new()
    };
    let line = |route: &str, rows: &[serde_json::Value]| {
        rows.iter().find(|row| row["route"] == route).map_or_else(
            || "0 operations".to_owned(),
            |row| {
                format!(
                    "{} operations, {} model calls, {} + {} tokens",
                    row["operations"],
                    row["model_calls"],
                    row["input_tokens"],
                    row["output_tokens"]
                )
            },
        )
    };
    let mut routes: Vec<String> = crate::agents::TIERS
        .iter()
        .map(|tier| format!("anthropic/{tier}"))
        .collect();
    routes.push("not recorded".into());
    for route in &routes {
        if route == "not recorded" && !all.iter().any(|row| row["route"] == "not recorded") {
            continue;
        }
        let by: Vec<&str> = agents
            .iter()
            .filter(|agent| agent.route.as_deref() == Some(route.as_str()))
            .map(|agent| agent.name.as_str())
            .collect();
        let served = all
            .iter()
            .find(|row| row["route"] == route.as_str())
            .and_then(|row| row["served_by"].as_str())
            .unwrap_or("")
            .to_owned();
        lines(&format!(
            "{route:<17}{}{}{}",
            if *route == config.ai.model {
                " the configuration's route"
            } else {
                ""
            },
            // Where pictures of the screen go, when that is a route of its own (M-55).
            if *route == config.ai.vision_route() && config.ai.vision_route() != config.ai.model {
                " the route for pictures"
            } else {
                ""
            },
            if by.is_empty() {
                String::new()
            } else {
                format!("  agents: {}", by.join(", "))
            },
        ));
        lines(&format!("    last 24 hours: {}", line(route, &day)));
        lines(&format!(
            "    all:           {}{}",
            line(route, &all),
            if served.is_empty() {
                String::new()
            } else {
                format!("  served by {served}")
            }
        ));
        if let Some(read) = pictures.iter().find(|row| row["route"] == route.as_str()) {
            lines(&format!("    pictures:      {}", pictures_line(read)));
        }
    }
    Ok(0)
}

/// What a route for pictures read here and how the person judged it (M-55): counts only.
fn pictures_line(row: &serde_json::Value) -> String {
    format!(
        "{} pictures in {} operations; judged right {}, wrong {} (motus ai judge)",
        row["pictures"], row["operations"], row["right"], row["wrong"]
    )
}

/// `motus ai judge`: keeps the person's verdict on how an ended objective's pictures were read,
/// in that operation's record, beside the route that read them (M-55).
pub(crate) fn ai_judge(lines: &Lines, operation: &str, right: bool) -> Outcome {
    let (paths, _) = load()?;
    if !paths.operations.exists() {
        lines("operation_unknown: no operation has been recorded here");
        return Ok(1);
    }
    let store = crate::operations::Store::open_beside(&paths.operations)?;
    match store.judge_vision(operation.trim(), right) {
        Ok(route) => {
            lines(&format!(
                "kept: operation {}, pictures read by {route}: {}",
                operation.trim(),
                if right { "right" } else { "wrong" }
            ));
            Ok(0)
        }
        Err(error) => {
            lines(&format!("{}: {error}", error.code()));
            Ok(1)
        }
    }
}

/// `motus ai check`: one small chat call with the stored key. It costs a few tokens.
pub(crate) fn ai_check(lines: &Lines) -> Outcome {
    let (paths, config) = load()?;
    let said = |error: &crate::ai::AiError| lines(&format!("{}: {error}", error.code()));
    let key = match crate::ai::Key::load(&paths, open_ai_key) {
        Ok(key) => key,
        Err(error) => {
            said(&error);
            return Ok(1);
        }
    };
    let client =
        crate::ai::Client::new(&config.ai.base_url, &config.ai.model, key, crate::ai::Https)
            .recording(config.debug.record_prompts.then(|| paths.prompts.clone()));
    let operation = format!("motus-check-{}", crate::desktop::new_id());
    let question =
        serde_json::json!({ "role": "user", "content": "Answer with the single word ok." });
    match client.chat(&operation, &[question], &[], 16) {
        Ok(answer) => {
            lines(&format!(
                "ok  asked {}  served by {} (route {})  {} input and {} output tokens",
                config.ai.model,
                answer.model.as_deref().unwrap_or("unknown"),
                answer.route.as_deref().unwrap_or("unknown"),
                answer.input_tokens,
                answer.output_tokens
            ));
            Ok(0)
        }
        Err(error) => {
            said(&error);
            Ok(1)
        }
    }
}

fn machine_name() -> String {
    std::env::var("COMPUTERNAME").unwrap_or_else(|_| "unknown".into())
}

/// The `mode` line of `motus status`: the mode the running Motus loaded, and what the configuration
/// asks for when that differs (it takes effect at the next start).
fn mode_line(asked: &str, up: bool, running: Option<&str>) -> String {
    match running {
        Some(running) if running != asked => format!(
            "mode      {running} (the running Motus; the configuration asks for {asked}: run `motus restart` for it to take effect)"
        ),
        Some(running) => format!("mode      {running}"),
        // An older Motus answers without its mode.
        None if up => format!(
            "mode      {asked} (from the configuration; the running Motus did not say its mode)"
        ),
        None => format!("mode      {asked}"),
    }
}

/// The version line of `motus status` (BUG-168): this program's version and file, and the running
/// Motus's version when it said one. A session can run an old `motus` from another folder without
/// knowing it; when the two differ the line says which is older and what to do.
fn version_line(ours: &str, program: &str, up: bool, running: Option<&str>) -> String {
    match running {
        Some(running) if running != ours => {
            let what = if crate::older_than(running, ours) {
                "the running Motus is older: run `motus restart`".to_owned()
            } else if crate::older_than(ours, running) {
                format!(
                    "this program is older than the running Motus: {program} is not the installed one"
                )
            } else {
                "they differ".to_owned()
            };
            format!("version   {ours} ({program}); running {running}: {what}")
        }
        Some(_) => format!("version   {ours} ({program}), the same as the running Motus"),
        // Not known: it did not answer in time, or is older than the question (BUG-387).
        None if up => {
            format!("version   {ours} ({program}); the running Motus did not say its version")
        }
        None => format!("version   {ours} ({program})"),
    }
}

pub(crate) fn status(lines: &Lines, running: Option<&str>) -> Outcome {
    status_full(lines, running, None)
}

pub(crate) fn status_full(
    lines: &Lines,
    running: Option<&str>,
    running_version: Option<&str>,
) -> Outcome {
    let (paths, config) = load()?;
    let up = std::net::TcpStream::connect_timeout(
        &([127, 0, 0, 1], config.server.port).into(),
        Duration::from_millis(500),
    )
    .is_ok();
    lines(&format!("endpoint  {}", config.endpoint()));
    lines(&format!("listening {}", if up { "yes" } else { "no" }));
    let asked = config
        .server
        .mode_with(paths.ai_key.is_file() || crate::relay::active())
        .name();
    // `running` is the mode the Motus that is up says it loaded: its gate goes by that, not by
    // the file. The caller asked it; this function starts nothing.
    lines(&mode_line(asked, up, running));
    let program = std::env::current_exe()
        .map(|p| p.display().to_string())
        .unwrap_or_else(|_| "this program".to_owned());
    lines(&version_line(
        env!("CARGO_PKG_VERSION"),
        &program,
        up,
        running_version,
    ));
    lines(&format!("folder    {}", paths.dir.display()));
    // The folder of Motus 0.2 and earlier, still on disk: no longer read (BACKLOG M-40).
    if let Some(old) = crate::config::old_home() {
        lines(&format!(
            "old data  {} is no longer read; what this folder lacked was copied from it ({})",
            old.display(),
            paths.dir.join(crate::config::CARRIED).display()
        ));
    }
    for warning in &config.warnings {
        lines(&format!("warning   {warning}"));
    }
    Ok(if up { 0 } else { 1 })
}

pub(crate) fn doctor(lines: &Lines) -> Outcome {
    match load() {
        Ok((paths, config)) if config.warnings.is_empty() => {
            lines(&format!(
                "config                     ok ({})",
                paths.config.display()
            ));
        }
        Ok((paths, config)) => {
            lines(&format!(
                "config                     {}",
                paths.config.display()
            ));
            for warning in &config.warnings {
                lines(&format!("  warning                  {warning}"));
            }
        }
        Err(e) => lines(&format!("config                     {e}")),
    }
    let dpi = win32::make_process_dpi_aware();
    lines(&format!(
        "per-monitor DPI awareness  {}",
        dpi.as_ref()
            .map_or_else(|e| e.to_string(), |()| "ok".into())
    ));
    let s = win32::virtual_screen();
    lines(&format!(
        "virtual desktop            {}x{} at ({}, {})",
        s.width, s.height, s.x, s.y
    ));
    lines(&format!(
        "input desktop              {:?}",
        win32::session::input_desktop()
    ));
    lines(&match win32::activity::ActivityMonitor::start() {
        Ok(_) => "input hooks                ok".to_owned(),
        Err(e) => format!("input hooks                {e}"),
    });
    // Who holds the mouse capture in the thread in front: a held one takes the person's clicks
    // (BUG-302). The program only, never a title.
    lines(&match win32::window::front_capture() {
        None => "mouse capture              none".to_owned(),
        Some((id, program)) => format!(
            "mouse capture              held by window {} of {}",
            id.0,
            program.as_deref().unwrap_or("an unknown program")
        ),
    });
    lines(&match win32::input::cursor_pos() {
        Ok((x, y)) => format!("pointer                    ({x}, {y})"),
        Err(e) => format!("pointer                    {e}"),
    });
    // Both sides canonical: the same file can be spelled with an 8.3 name, a link or `\\?\` (Codex).
    let real = |p: std::path::PathBuf| std::fs::canonicalize(&p).unwrap_or(p);
    let this = std::env::current_exe().ok().map(real);
    let path = std::env::var_os("PATH").unwrap_or_default();
    let found: Vec<std::path::PathBuf> = std::env::split_paths(&path)
        .map(|dir| dir.join("motus.exe"))
        .filter(|candidate| candidate.is_file())
        .map(real)
        .collect();
    lines(&path_report(this.as_deref(), &found));
    Ok(0)
}

/// What `motus` typed at a prompt runs, from the `motus.exe` files in PATH order (`found`) and
/// this program's own path (BUG-049: an old `~\.cargo\bin\motus.exe` came first and answered
/// instead of the installed one). Names the other file; Motus never deletes it.
fn path_report(this: Option<&std::path::Path>, found: &[std::path::PathBuf]) -> String {
    let shown = |p: &std::path::Path| {
        let p = p.display().to_string();
        p.strip_prefix(r"\\?\").map(str::to_owned).unwrap_or(p)
    };
    let same = |a: &std::path::Path, b: &std::path::Path| {
        a.to_string_lossy()
            .eq_ignore_ascii_case(&b.to_string_lossy())
    };
    match (found.first(), this) {
        (None, _) => {
            "motus on PATH              none: `motus` typed at a prompt is not found".into()
        }
        (Some(first), Some(this)) if same(first, this) => {
            format!("motus on PATH              ok ({})", shown(first))
        }
        (Some(first), Some(this)) => format!(
            "motus on PATH              {} comes first, not this program ({}): remove it or put \
             this folder before it in PATH",
            shown(first),
            shown(this)
        ),
        (Some(first), None) => format!("motus on PATH              {}", shown(first)),
    }
}

pub(crate) fn show_config(lines: &Lines) -> Outcome {
    let (paths, config) = load()?;
    lines(&format!("# {}", paths.config.display()));
    for line in config.to_toml()?.lines() {
        lines(line);
    }
    Ok(0)
}

pub(crate) fn setup(lines: &Lines) -> Outcome {
    let (paths, config) = load()?;
    let token = Token::load_or_create(&paths, seal_token, open_token)?;
    let header = format!("Authorization: Bearer {}", token.expose());
    let out = std::process::Command::new("claude")
        .args([
            "mcp",
            "add",
            "--transport",
            "http",
            "--scope",
            "user",
            "motus",
        ])
        .arg(config.endpoint())
        .args(["--header", &header])
        .output()
        .map_err(|e| format!("could not run `claude` (is Claude Code on PATH?): {e}"))?;
    let redact = |s: &[u8]| String::from_utf8_lossy(s).replace(token.expose(), "<token>");
    for line in redact(&out.stdout)
        .lines()
        .chain(redact(&out.stderr).lines())
    {
        lines(line);
    }
    if out.status.success() {
        lines(&format!(
            "registered motus at {} (user scope)",
            config.endpoint()
        ));
        Ok(0)
    } else {
        lines(
            "`claude mcp add` failed; if an entry named motus exists, remove it with \
             `claude mcp remove motus --scope user` and run setup again",
        );
        Ok(1)
    }
}

#[cfg(test)]
mod tests {
    /// BUG-168: the version line names this program and the running Motus, and which is older.
    #[test]
    fn the_version_line_says_which_motus_is_older() {
        let line = |r| super::version_line("0.3.6", "C:\\m\\motus.exe", true, r);
        assert!(line(Some("0.3.6")).ends_with("the same as the running Motus"));
        let old = line(Some("0.3.5"));
        assert!(
            old.contains("running 0.3.5") && old.ends_with("run `motus restart`"),
            "{old}"
        );
        let ahead = line(Some("0.4.0"));
        assert!(
            ahead.contains("C:\\m\\motus.exe is not the installed one"),
            "{ahead}"
        );
        assert!(line(Some("0.3.6-rc.24")).ends_with("they differ"));
        assert!(line(None).contains("did not say its version"));
        assert!(!line(None).contains("restart"));
        assert_eq!(
            super::version_line("0.3.6", "m.exe", false, None),
            "version   0.3.6 (m.exe)"
        );
    }

    /// BUG-092: the mode line is the running Motus's; the configuration is named when it differs.
    #[test]
    fn the_mode_line_is_the_running_one_and_names_a_differing_configuration() {
        assert_eq!(
            super::mode_line("agent", true, Some("agent")),
            "mode      agent"
        );
        let differs = super::mode_line("hybrid", true, Some("agent"));
        assert!(
            differs.starts_with("mode      agent (the running Motus"),
            "{differs}"
        );
        assert!(differs.contains("asks for hybrid"), "{differs}");
        assert_eq!(super::mode_line("tools", false, None), "mode      tools");
        assert!(super::mode_line("tools", true, None).contains("did not say its mode"));
    }

    /// The line written on a serial port before anything else is one JSON-RPC notification.
    #[test]
    fn only_the_exit_notification_ends_a_serial_session() {
        assert!(super::is_serial_exit(
            b"{\"jsonrpc\":\"2.0\",\"method\":\"notifications/motus/exit\"}\n"
        ));
        for other in [
            &b"{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"notifications/motus/exit\"}\n"[..],
            b"{\"jsonrpc\":\"2.0\",\"method\":\"tools/list\",\"id\":2}\n",
            b"{\"method\":\"notifications/motus/exit\"}\n",
            b"notifications/motus/exit\n",
            b"\n",
        ] {
            assert!(!super::is_serial_exit(other));
        }
    }

    #[test]
    fn the_serial_ready_line_is_a_json_rpc_notification() {
        let line: serde_json::Value = serde_json::from_str(super::SERIAL_READY).expect("json");
        assert_eq!(line["jsonrpc"], "2.0");
        assert_eq!(line["method"], "notifications/motus/ready");
        assert!(line.get("id").is_none() && !super::SERIAL_READY.contains('\n'));
    }

    /// BUG-049: doctor names an older motus.exe that comes first on PATH.
    #[test]
    fn doctor_names_another_motus_first_on_path() {
        use std::path::PathBuf;
        let installed = PathBuf::from(r"C:\Users\a\AppData\Local\Programs\Motus\motus.exe");
        let cargo = PathBuf::from(r"C:\Users\a\.cargo\bin\motus.exe");
        let first = super::path_report(Some(&installed), &[cargo.clone(), installed.clone()]);
        assert!(
            first.contains(".cargo") && first.contains("comes first"),
            "{first}"
        );
        let ok = super::path_report(Some(&installed), &[installed.clone(), cargo]);
        assert!(ok.contains(" ok "), "{ok}");
        // Windows paths compare without case.
        let upper = PathBuf::from(installed.to_string_lossy().to_uppercase());
        assert!(super::path_report(Some(&installed), &[upper]).contains(" ok "));
        assert!(super::path_report(Some(&installed), &[]).contains("none"));
        let prefixed = PathBuf::from(r"\\?\C:\x\motus.exe");
        let other = PathBuf::from(r"\\?\C:\y\motus.exe");
        let said = super::path_report(Some(&other), &[prefixed]);
        assert!(
            said.contains(r"C:\x\motus.exe") && !said.contains(r"\\?\"),
            "{said}"
        );
    }

    use std::sync::Mutex;

    use serde_json::json;

    use super::*;
    use crate::Caller;
    use win32::tray::TrayState;

    /// A notifier that keeps what it is asked to show: no tray, no desktop.
    type Shown = Arc<Mutex<Vec<(String, String)>>>;

    fn recording() -> (Notifier, Shown) {
        let shown = Arc::new(Mutex::new(Vec::new()));
        let notifier: Notifier = {
            let shown = Arc::clone(&shown);
            Arc::new(move |title: &str, text: &str| {
                shown
                    .lock()
                    .expect("shown")
                    .push((title.to_owned(), text.to_owned()));
            })
        };
        (notifier, shown)
    }

    #[test]
    fn the_announcement_is_the_title_motus_and_the_callers_sentence_and_nothing_else() {
        let sentence = Caller::Peer {
            name: "Claude Code".into(),
        }
        .announcement();
        assert_eq!(
            announcement(&sentence),
            (
                "Motus",
                "The computer Claude Code is using Motus".to_owned()
            )
        );
    }

    #[test]
    fn the_act_notice_shows_motus_and_the_sentence_only_with_an_icon_and_the_setting_on() {
        let seen = Arc::new(std::sync::Mutex::new(Vec::<(String, String)>::new()));
        let notifier: Notifier = {
            let seen = Arc::clone(&seen);
            Arc::new(move |title: &str, text: &str| {
                seen.lock()
                    .unwrap()
                    .push((title.to_owned(), text.to_owned()));
            })
        };
        assert!(act_notice(None, true).is_none());
        assert!(act_notice(Some(Arc::clone(&notifier)), false).is_none());
        let notice = act_notice(Some(notifier), true).expect("icon and setting on");
        notice("scroll down · tools mode");
        assert_eq!(
            *seen.lock().unwrap(),
            [("Motus".to_owned(), "scroll down · tools mode".to_owned())]
        );
    }

    #[test]
    fn there_is_no_announcer_without_an_icon_or_with_the_setting_off() {
        let (notifier, _) = recording();
        assert!(
            announcer(None, true).is_none(),
            "no icon, as with --no-tray"
        );
        assert!(announcer(Some(Arc::clone(&notifier)), false).is_none());
        assert!(announcer(Some(notifier), true).is_some());
        assert!(tray_notifier(None).is_none());
    }

    #[tokio::test]
    async fn the_tools_show_one_notification_for_one_caller_and_another_for_the_next() {
        let (notifier, shown) = recording();
        let tools =
            Tools::with_announcer(crate::testing::desktop(), announcer(Some(notifier), true));
        let first = Caller::local("http:11112222", Some("agent-one"));
        let second = Caller::local("stdio:77", Some("agent-two"));
        // Times are injected: the second caller comes after the floor between notices.
        for (caller, at) in [(&first, 0), (&first, 1_000), (&second, 20_000)] {
            assert!(tools.lets_through_at("wait", caller, at));
        }
        // A refused call shows nothing.
        tools
            .dispatch("no_such_tool", json!({}), Caller::local("hand", None))
            .await;
        assert_eq!(
            *shown.lock().expect("shown"),
            [
                (
                    "Motus".to_owned(),
                    "agent-one (on this computer) is using Motus".to_owned()
                ),
                (
                    "Motus".to_owned(),
                    "agent-two (on this computer) is using Motus".to_owned()
                ),
            ]
        );
    }

    #[test]
    fn the_icon_is_red_only_while_acting_and_grey_for_every_hold() {
        assert_eq!(tray_state(&State::Available, false), TrayState::Available);
        assert_eq!(tray_state(&State::Executing, false), TrayState::Acting);
        assert_eq!(tray_state(&State::Executing, true), TrayState::Recording);
        for held in [
            State::PausedByHuman { resumes_in_ms: 900 },
            State::SessionLocked {
                desktop: "Winlogon".into(),
            },
            State::EmergencyStop,
        ] {
            assert_eq!(tray_state(&held, false), TrayState::Held, "{held:?}");
        }
    }

    /// Types `text` and returns what the terminal showed.
    fn type_in(typed: &mut String, text: &str) -> String {
        text.chars()
            .map(|c| match key_step(typed, c) {
                KeyStep::Echo(shown) => shown,
                other => panic!("{c:?} gave {other:?}"),
            })
            .collect()
    }

    #[test]
    fn a_typed_key_shows_aik_and_four_characters_and_a_star_for_each_other_one() {
        // Built at run time: a key-shaped literal is never written in the source.
        let key = format!("aik_1a2b{}9f3c", "0".repeat(56));
        let mut typed = String::new();
        let shown = type_in(&mut typed, &key);
        assert_eq!(shown, format!("aik_1a2b{}", "*".repeat(60)));
        assert_eq!(typed, key, "what was typed is kept whole");
        assert_eq!(key_step(&mut typed, '\r'), KeyStep::Done);
        assert_eq!(key_step(&mut typed, '\n'), KeyStep::Done);
    }

    #[test]
    fn backspace_takes_the_last_character_and_the_eighth_is_shown_again_the_ninth_masked() {
        let mut typed = String::new();
        assert_eq!(
            key_step(&mut typed, '\u{8}'),
            KeyStep::Ignore,
            "nothing to remove"
        );
        assert_eq!(type_in(&mut typed, "aik_1a2b"), "aik_1a2b");
        assert_eq!(
            key_step(&mut typed, '\u{8}'),
            KeyStep::Echo("\u{8} \u{8}".into())
        );
        assert_eq!(typed, "aik_1a2");
        // The eighth position, and the one past it.
        assert_eq!(type_in(&mut typed, "b"), "b");
        assert_eq!(type_in(&mut typed, "c"), "*");
        assert_eq!(
            key_step(&mut typed, '\u{7f}'),
            KeyStep::Echo("\u{8} \u{8}".into())
        );
        assert_eq!(typed, "aik_1a2b");
    }

    #[test]
    fn ctrl_c_cancels_and_other_control_keys_are_ignored() {
        let mut typed = String::from("aik_");
        assert_eq!(key_step(&mut typed, '\u{3}'), KeyStep::Cancel);
        for c in ['\u{1b}', '\t', '\u{0}', '\u{16}'] {
            assert_eq!(key_step(&mut typed, c), KeyStep::Ignore, "{c:?}");
        }
        assert_eq!(typed, "aik_");
    }

    #[test]
    fn a_typed_key_takes_at_most_its_limit_of_characters() {
        let mut typed = "a".repeat(KEY_TYPED_MOST - 1);
        assert_eq!(
            key_step(&mut typed, 'b'),
            KeyStep::Echo("*".into()),
            "the last one taken"
        );
        assert_eq!(
            key_step(&mut typed, 'c'),
            KeyStep::Ignore,
            "one past the limit"
        );
        assert_eq!(typed.chars().count(), KEY_TYPED_MOST);
    }
}

/// The command the tray's "Ver llamadas" starts: this same program, `calls --follow`, in a new
/// console window the person closes when done (M-83). It inherits the environment, so a Motus
/// started with `MOTUS_HOME` follows the calls of that data folder.
fn calls_window() -> std::io::Result<std::process::Command> {
    use std::os::windows::process::CommandExt;
    /// `CREATE_NEW_CONSOLE`: the tray runs without a console, so the follower gets its own.
    const CREATE_NEW_CONSOLE: u32 = 0x0000_0010;
    let mut command = std::process::Command::new(std::env::current_exe()?);
    command
        .args(["calls", "--follow"])
        .creation_flags(CREATE_NEW_CONSOLE);
    Ok(command)
}

#[cfg(test)]
mod calls_window_tests {
    /// M-83: the tray's entry starts this program following the calls, and nothing else.
    #[test]
    fn ver_llamadas_starts_this_program_following_the_calls() {
        let command = super::calls_window().expect("the command");
        assert_eq!(
            std::path::Path::new(command.get_program()),
            std::env::current_exe().unwrap()
        );
        let args: Vec<_> = command.get_args().collect();
        assert_eq!(args, ["calls", "--follow"]);
    }
}
