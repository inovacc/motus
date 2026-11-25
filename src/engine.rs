//! The engine every way of driving Motus shares: the person's settings, the input hooks that give
//! the person priority, the action border, the idle jiggle and the journal. Outside the `server`
//! feature, so `motus::Hand` builds without the MCP server.

use std::sync::Arc;
use std::time::Duration;

use crate::Error;
use crate::config::{Config, Paths};
use crate::desktop::Desktop;

#[cfg(feature = "server")]
use crate::clipboard_history::ClipboardHistory;
#[cfg(feature = "server")]
use crate::coordination::TaskCoordinator;
#[cfg(feature = "server")]
use crate::operator_inbox::OperatorInbox;

#[cfg(feature = "server")]
pub(crate) struct ServerState {
    pub desktop: Arc<Desktop>,
    pub coordinator: Arc<TaskCoordinator>,
    pub inbox: Arc<OperatorInbox>,
    pub clipboard_history: Arc<ClipboardHistory>,
}

pub(crate) fn load() -> Result<(Paths, Config), Error> {
    let paths = Paths::locate()?;
    let config = Config::load_or_create(&paths)?;
    Ok((paths, config))
}

/// The engine both transports share: input hooks, the action border, the idle jiggle and the
/// journal. Returns why the border is missing when it could not start.
pub(crate) fn engine(
    paths: &Paths,
    config: &Config,
) -> Result<(Arc<Desktop>, Option<String>), Error> {
    win32::make_process_dpi_aware()?;
    let activity = win32::activity::ActivityMonitor::start()?;
    // The action border is a visual aid: if its windows cannot be created, Motus runs without
    // it and says so in the banner.
    let mut border_error = None;
    let border = if config.indicator.border_pixels > 0 {
        match win32::border::Border::start(config.indicator.border_pixels) {
            Ok(b) => Some(b),
            Err(e) => {
                border_error = Some(e.to_string());
                None
            }
        }
    } else {
        None
    };
    let desktop = Arc::new(Desktop::new(
        activity,
        Duration::from_secs(config.activity.resume_after_seconds),
        (config.idle.jiggle_after_seconds > 0).then(|| crate::idle::Jiggle {
            after_ms: config.idle.jiggle_after_seconds.saturating_mul(1000),
            pixels: config.idle.jiggle_pixels,
        }),
        crate::journal::Journal::open(Some(paths.journal.clone())),
        crate::steps::StepLog::open(paths.steps.clone()),
        paths.recordings.clone(),
        config.recording.enabled,
        config.recording.frames_per_second,
        border,
    ));
    Ok((desktop, border_error))
}

#[cfg(feature = "server")]
pub(crate) fn server_state(
    paths: &Paths,
    desktop: Arc<Desktop>,
) -> Result<Arc<ServerState>, Error> {
    Ok(Arc::new(ServerState {
        desktop,
        coordinator: TaskCoordinator::new(Duration::from_secs(300)),
        inbox: Arc::new(
            OperatorInbox::open(paths.operator_inbox.clone())
                .map_err(|e| format!("load operator inbox: {e}"))?,
        ),
        clipboard_history: Arc::new(
            ClipboardHistory::open(paths.clipboard_history.clone())
                .map_err(|e| format!("load clipboard history: {e}"))?,
        ),
    }))
}
