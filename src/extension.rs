//! What a program that runs beside the MCP server gets: a handle to the one engine of this
//! process, and the way [`crate::run_with`] starts and ends such programs.
//!
//! Only one input-hook monitor may exist per process, so the engine is built once, by
//! `run`; an extension receives an [`EngineHandle`] and never builds an engine.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use serde_json::Value;
use tokio::sync::watch;
use tokio::task::JoinHandle;

use crate::desktop::State;
use crate::tools::{ToolInfo, ToolOutcome, Tools};
use crate::{Caller, Lines, Stop};

/// A boxed future, the return type of [`Extension::start`].
pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// Why an extension could not run or stopped running.
pub type ExtensionError = Box<dyn std::error::Error + Send + Sync>;

/// How long an extension has, after the stop, to end before it is aborted.
const GRACE: Duration = Duration::from_secs(5);

/// The engine of this process, seen from an extension. Cloning it is cheap; every clone shares
/// the same engine, the same rate limits and the same history.
#[derive(Clone)]
pub struct EngineHandle {
    tools: Arc<Tools>,
    state: watch::Receiver<State>,
    tray: Option<TrayHandle>,
}

impl EngineHandle {
    pub(crate) fn new(
        tools: Arc<Tools>,
        state: watch::Receiver<State>,
        tray: Option<TrayHandle>,
    ) -> Self {
        Self { tools, state, tray }
    }

    /// Runs one tool for `caller` through the same gate and the same body as an MCP call: the
    /// tool must be on the list for that kind of caller, the caller's rate limit applies, the
    /// arguments are checked (a peer's with unknown names refused), and keys, results and the
    /// step history are the caller's own.
    pub async fn call(&self, tool: &str, arguments: Value, caller: Caller) -> ToolOutcome {
        self.tools.dispatch(tool, arguments, caller).await
    }

    /// Every tool, with the text and the JSON schema an MCP client sees, and whether a peer
    /// may call it.
    pub fn tools(&self) -> Vec<ToolInfo> {
        self.tools.list()
    }

    /// Cancels what `peer` has in progress, and refuses what it has queued. Another peer's
    /// operations and every local one are left alone.
    pub fn stop_caller(&self, peer: &str) {
        self.tools.desktop().stop_caller(peer);
    }

    /// The automation state, updated when it changes.
    pub fn state(&self) -> watch::Receiver<State> {
        self.state.clone()
    }

    /// The notification-area icon, when one is up.
    pub fn tray(&self) -> Option<TrayHandle> {
        self.tray.clone()
    }

    /// The shortest time between two screen captures for one peer (2 s until set).
    pub fn set_peer_capture_interval(&self, interval: Duration) {
        self.tools.desktop().set_peer_capture_interval(interval);
    }
}

/// The notification-area icon. Holding the handle keeps the icon alive.
#[derive(Clone)]
pub struct TrayHandle {
    tray: Arc<win32::tray::Tray>,
}

impl TrayHandle {
    pub(crate) fn new(tray: Arc<win32::tray::Tray>) -> Self {
        Self { tray }
    }

    /// Shows one notification from the icon, `title` over `text`, without a sound. It returns
    /// at once; text longer than Windows holds is cut. Never put typed text or screen content in
    /// it.
    pub fn notify(&self, title: &str, text: &str) {
        self.tray.notify(title, text);
    }
}

/// A program that runs inside `run_with`, beside the MCP server.
pub trait Extension: Send + 'static {
    /// Runs until it is done or `stop` is requested. An `Err` writes one line and leaves the
    /// server running.
    fn start(
        self: Box<Self>,
        engine: EngineHandle,
        stop: Stop,
    ) -> BoxFuture<'static, Result<(), ExtensionError>>;
}

/// The extensions that are running.
pub(crate) struct Started {
    tasks: Vec<JoinHandle<()>>,
}

/// Starts every extension as its own task. One that returns an error writes
/// `extension failed: <error>` to `lines` and nothing else happens.
pub(crate) fn start_all(
    extensions: Vec<Box<dyn Extension>>,
    engine: &EngineHandle,
    stop: &Stop,
    lines: &Lines,
) -> Started {
    let tasks = extensions
        .into_iter()
        .map(|extension| {
            let engine = engine.clone();
            let stop = stop.clone();
            let lines = Arc::clone(lines);
            tokio::spawn(async move {
                if let Err(error) = extension.start(engine, stop).await {
                    lines(&format!("extension failed: {error}"));
                }
            })
        })
        .collect();
    Started { tasks }
}

impl Started {
    /// Waits for every extension to end, giving each until `grace` from now; one still running
    /// then is aborted, and its future is dropped before this returns.
    pub(crate) async fn end(self, grace: Duration) {
        let deadline = tokio::time::Instant::now() + grace;
        for mut task in self.tasks {
            if tokio::time::timeout_at(deadline, &mut task).await.is_err() {
                task.abort();
                let _ = task.await;
            }
        }
    }

    /// [`Started::end`] with the grace period the engine gives.
    pub(crate) async fn end_at_shutdown(self) {
        self.end(GRACE).await;
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicBool, Ordering};

    use super::*;

    struct Failing;
    impl Extension for Failing {
        fn start(
            self: Box<Self>,
            _engine: EngineHandle,
            _stop: Stop,
        ) -> BoxFuture<'static, Result<(), ExtensionError>> {
            Box::pin(async { Err("the link could not start".into()) })
        }
    }

    /// Holds a flag that is set when the extension's future is dropped.
    struct DropFlag(Arc<AtomicBool>);
    impl Drop for DropFlag {
        fn drop(&mut self) {
            self.0.store(true, Ordering::Release);
        }
    }

    struct Never(Arc<AtomicBool>);
    impl Extension for Never {
        fn start(
            self: Box<Self>,
            _engine: EngineHandle,
            _stop: Stop,
        ) -> BoxFuture<'static, Result<(), ExtensionError>> {
            let flag = DropFlag(self.0);
            Box::pin(async move {
                let _flag = flag;
                std::future::pending::<()>().await;
                Ok(())
            })
        }
    }

    /// Ends when the stop is requested.
    struct Polite(Arc<AtomicBool>);
    impl Extension for Polite {
        fn start(
            self: Box<Self>,
            _engine: EngineHandle,
            stop: Stop,
        ) -> BoxFuture<'static, Result<(), ExtensionError>> {
            Box::pin(async move {
                stop.stopped().await;
                self.0.store(true, Ordering::Release);
                Ok(())
            })
        }
    }

    fn sink() -> (Lines, Arc<Mutex<Vec<String>>>) {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let lines: Lines = {
            let seen = Arc::clone(&seen);
            Arc::new(move |line: &str| seen.lock().expect("lines").push(line.to_owned()))
        };
        (lines, seen)
    }

    #[tokio::test(start_paused = true)]
    async fn an_extension_that_fails_writes_a_line_and_the_others_go_on() {
        let (lines, seen) = sink();
        let stop = Stop::new();
        let ended = Arc::new(AtomicBool::new(false));
        let started = start_all(
            vec![Box::new(Failing), Box::new(Polite(Arc::clone(&ended)))],
            &crate::testing::handle(),
            &stop,
            &lines,
        );
        tokio::task::yield_now().await;
        assert_eq!(
            *seen.lock().expect("lines"),
            ["extension failed: the link could not start"]
        );
        assert!(
            !ended.load(Ordering::Acquire),
            "the other one was not touched"
        );
        stop.stop();
        tokio::time::timeout(Duration::from_secs(60), started.end(GRACE))
            .await
            .expect("every extension ended");
        assert!(ended.load(Ordering::Acquire));
    }

    #[tokio::test(start_paused = true)]
    async fn an_extension_that_never_ends_is_aborted_after_the_grace_period() {
        let (lines, _seen) = sink();
        let dropped = Arc::new(AtomicBool::new(false));
        let started = start_all(
            vec![Box::new(Never(Arc::clone(&dropped)))],
            &crate::testing::handle(),
            &Stop::new(),
            &lines,
        );
        tokio::task::yield_now().await;
        assert!(
            !dropped.load(Ordering::Acquire),
            "running until it is aborted"
        );
        let before = tokio::time::Instant::now();
        tokio::time::timeout(Duration::from_secs(60), started.end(GRACE))
            .await
            .expect("the ending did not wait for ever");
        assert!(dropped.load(Ordering::Acquire), "its future was dropped");
        assert_eq!(
            before.elapsed(),
            GRACE,
            "it was given the whole grace period"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn an_extension_that_ends_at_once_is_not_waited_for_the_whole_period() {
        let (lines, _seen) = sink();
        let ended = Arc::new(AtomicBool::new(false));
        let stop = Stop::new();
        stop.stop();
        let started = start_all(
            vec![Box::new(Polite(Arc::clone(&ended)))],
            &crate::testing::handle(),
            &stop,
            &lines,
        );
        let before = tokio::time::Instant::now();
        started.end(GRACE).await;
        assert!(ended.load(Ordering::Acquire));
        assert!(before.elapsed() < GRACE);
    }
}
