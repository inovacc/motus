//! Motus: Windows desktop automation for AI agents, served over a local MCP endpoint, with the
//! person's own input always taking priority.
//!
//! This crate is the whole engine; a program embedding it (the `motus` CLI, or another
//! application) only chooses a command and says where its output lines go. Nothing here prints:
//! every command reports through a [`Lines`] sink, and the server stops on a [`Stop`] handle the
//! caller holds (or on Ctrl+C when [`RunOptions::ctrl_c`] is set).

#![forbid(unsafe_code)]

mod caller;
#[cfg(windows)]
mod clipboard;
mod code;
mod config;
#[cfg(windows)]
mod coordination;
#[cfg(feature = "capture")]
mod image;
mod journal;
mod keyboard;
mod keys;
#[cfg(feature = "server")]
mod limit;
mod motion;
#[cfg(windows)]
mod recording;
mod rng;
mod steps;
#[cfg(windows)]
mod stopfile;
mod text_file;
mod typing;
mod verify;
mod wait;
#[cfg(windows)]
mod window_act;

#[cfg(all(windows, feature = "server"))]
mod app;
#[cfg(windows)]
mod callers;
#[cfg(windows)]
mod control;
#[cfg(windows)]
mod desktop;
#[cfg(windows)]
mod engine;
#[cfg(all(windows, feature = "server"))]
mod extension;
#[cfg(all(windows, feature = "server"))]
mod mcp;
#[cfg(all(windows, feature = "server"))]
mod presence;
#[cfg(all(windows, feature = "server"))]
mod server;
#[cfg(all(test, windows, feature = "server"))]
mod testing;
#[cfg(all(windows, feature = "server"))]
mod tools;

/// The in-process API: the MCP tools' actions, called directly, with no port and no process.
#[cfg(windows)]
pub mod hand;
#[cfg(windows)]
pub use hand::{Button, Hand};

pub use caller::{Caller, clean_client_name};
#[cfg(all(windows, feature = "server"))]
pub use desktop::State as DesktopState;
#[cfg(all(windows, feature = "capture"))]
pub use desktop::{CaptureOutcome, CaptureRequest};
#[cfg(all(windows, feature = "server"))]
pub use extension::{BoxFuture, EngineHandle, Extension, ExtensionError, TrayHandle};
#[cfg(all(windows, feature = "server"))]
pub use mcp::Forward;
#[cfg(all(windows, feature = "server"))]
pub use tools::{ToolInfo, ToolOutcome};

use std::sync::Arc;

/// Where a command's output goes, one line per call (no trailing newline).
pub type Lines = Arc<dyn Fn(&str) + Send + Sync>;

/// A command's failure, already worded for the person.
pub type Error = Box<dyn std::error::Error>;

/// What a command ended with: `Ok(0)` success, `Ok(n)` a checked "no" (for example
/// [`status`] when nothing listens), `Err` a failure.
pub type Outcome = Result<u8, Error>;

/// How [`run`] behaves around its caller.
#[derive(Debug, Clone, Copy)]
pub struct RunOptions {
    /// Stop on Ctrl+C as well as on the [`Stop`] handle.
    pub ctrl_c: bool,
    /// Show the notification-area icon (green available, red acting, grey held) with its menu:
    /// Pause and Resume turn the emergency stop on and off, Quit stops the server. When the
    /// icon cannot be created the server runs without it and says so.
    pub tray: bool,
}

impl Default for RunOptions {
    fn default() -> Self {
        Self {
            ctrl_c: true,
            tray: true,
        }
    }
}

/// Stops a running [`run`]; clone it to whoever may end the server (a tray menu, a window).
#[derive(Clone, Default)]
pub struct Stop(Arc<tokio::sync::Notify>, Arc<std::sync::atomic::AtomicBool>);

impl Stop {
    pub fn new() -> Self {
        Self::default()
    }

    /// Asks the server to stop; later calls do nothing more.
    pub fn stop(&self) {
        self.1.store(true, std::sync::atomic::Ordering::Release);
        self.0.notify_waiters();
    }

    pub fn is_stopped(&self) -> bool {
        self.1.load(std::sync::atomic::Ordering::Acquire)
    }

    /// Resolves once [`Stop::stop`] has been called (immediately if it already was).
    pub async fn stopped(&self) {
        let notified = self.0.notified();
        if self.is_stopped() {
            return;
        }
        notified.await;
    }
}

/// The folder where Motus keeps its files (`config.toml` and the rest): `MOTUS_HOME` when set,
/// else `%APPDATA%\motus`. A program that keeps files of its own beside Motus's (the build
/// governor's `build.toml`) asks here instead of repeating the rule.
pub fn data_dir() -> Result<std::path::PathBuf, Error> {
    Ok(config::Paths::locate()?.dir)
}

#[cfg(feature = "server")]
/// Runs the MCP server until `stop` (or Ctrl+C, per `options`), reporting the banner and state
/// changes through `lines`.
pub fn run(lines: Lines, stop: Stop, options: RunOptions) -> Outcome {
    #[cfg(windows)]
    {
        run_with(lines, stop, options, Vec::new())
    }
    #[cfg(not(windows))]
    {
        let _ = (lines, stop, options);
        Err(not_windows())
    }
}

#[cfg(all(windows, feature = "server"))]
/// [`run`] with extensions: programs that run beside the MCP server inside the same process and
/// call the engine through an [`EngineHandle`] (the node that serves peers is one). The engine
/// is built once; an extension never builds one, because only one input-hook monitor may exist
/// per process. Extensions start after the tray, each as its own task; one that returns an
/// error writes a line and does not stop the server. After `stop`, each has 5 s to end, then is
/// aborted.
pub fn run_with(
    lines: Lines,
    stop: Stop,
    options: RunOptions,
    extensions: Vec<Box<dyn Extension>>,
) -> Outcome {
    app::run(&lines, stop, options, extensions)
}

#[cfg(feature = "server")]
/// Serves the MCP tools over stdin/stdout to the client that started this process (for
/// example a Claude Code subagent's inline MCP server), until the client closes the pipe or
/// `stop`. No port, no token. stdout carries the protocol: `lines` must write elsewhere.
pub fn mcp_stdio(lines: Lines, stop: Stop) -> Outcome {
    #[cfg(windows)]
    {
        app::mcp_stdio(&lines, stop)
    }
    #[cfg(not(windows))]
    {
        let _ = (lines, stop);
        Err(not_windows())
    }
}

#[cfg(feature = "server")]
/// Serves the MCP tools over stdin/stdout like [`mcp_stdio`], but builds no engine and installs
/// no hooks: the tools are the ones `forward` publishes and runs, which is how a `motus run`
/// that is already up serves every caller with its one engine. A `forward` that fails is an MCP
/// error result saying the running Motus went away; this server never starts an engine of its
/// own in the middle of a session. stdout carries the protocol: `lines` must write elsewhere.
pub fn mcp_stdio_forward(lines: Lines, stop: Stop, forward: Arc<dyn Forward>) -> Outcome {
    #[cfg(windows)]
    {
        app::mcp_stdio_forward(&lines, stop, forward)
    }
    #[cfg(not(windows))]
    {
        let _ = (lines, stop, forward);
        Err(not_windows())
    }
}

/// The name of the control pipe of this Windows user (and of this `MOTUS_HOME`, when set):
/// `\\.\pipe\motus-control-<user SID>`, with `-<16 hex digits>` of the folder's canonical path
/// (lower-cased, `\` separators, no trailing one) appended when `MOTUS_HOME` is set, so a Motus
/// started on a sandbox folder never meets the person's own, and two spellings of one folder
/// meet each other.
#[cfg(windows)]
pub fn control_pipe_name() -> Result<String, Error> {
    let sid = win32::session::user_sid()?;
    let home = std::env::var_os("MOTUS_HOME").map(|h| control::resolved_home(&h));
    Ok(control::pipe_name(&sid, home.as_deref()))
}

#[cfg(feature = "server")]
/// Whether a Motus server listens on the configured port: `Ok(0)` yes, `Ok(1)` no.
pub fn status(lines: Lines) -> Outcome {
    #[cfg(windows)]
    {
        app::status(&lines)
    }
    #[cfg(not(windows))]
    {
        let _ = lines;
        Err(not_windows())
    }
}

#[cfg(feature = "server")]
/// Checks what Motus needs from this Windows session.
pub fn doctor(lines: Lines) -> Outcome {
    #[cfg(windows)]
    {
        app::doctor(&lines)
    }
    #[cfg(not(windows))]
    {
        let _ = lines;
        Err(not_windows())
    }
}

#[cfg(feature = "server")]
/// Reports the configuration in effect and where it lives.
pub fn show_config(lines: Lines) -> Outcome {
    #[cfg(windows)]
    {
        app::show_config(&lines)
    }
    #[cfg(not(windows))]
    {
        let _ = lines;
        Err(not_windows())
    }
}

#[cfg(feature = "server")]
/// Registers the endpoint with Claude Code (`claude mcp add`, user scope). The token goes to
/// `claude` as an argument and never reaches `lines`.
pub fn mcp_setup(lines: Lines) -> Outcome {
    #[cfg(windows)]
    {
        app::setup(&lines)
    }
    #[cfg(not(windows))]
    {
        let _ = lines;
        Err(not_windows())
    }
}

#[cfg(all(not(windows), feature = "server"))]
fn not_windows() -> Error {
    "motus runs on Windows only".into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_stop_requested_before_waiting_is_not_missed() {
        let stop = Stop::new();
        stop.stop();
        tokio::time::timeout(std::time::Duration::from_millis(200), stop.stopped())
            .await
            .expect("stopped() resolves after an earlier stop()");
    }

    #[tokio::test]
    async fn a_stop_wakes_a_waiter() {
        let stop = Stop::new();
        let waiter = tokio::spawn({
            let stop = stop.clone();
            async move { stop.stopped().await }
        });
        tokio::task::yield_now().await;
        stop.stop();
        tokio::time::timeout(std::time::Duration::from_millis(500), waiter)
            .await
            .expect("waiter woke")
            .expect("waiter task");
    }
}
