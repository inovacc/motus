//! The engine every way of driving Motus shares: the person's settings, the input hooks that give
//! the person priority, the action border, the idle jiggle and the journal. Outside the `server`
//! feature, so `motus::Hand` builds without the MCP server.

use std::sync::Arc;
use std::time::Duration;

use crate::Error;
use crate::config::{Config, Paths};
use crate::desktop::Desktop;

pub(crate) fn load() -> Result<(Paths, Config), Error> {
    let paths = Paths::locate()?;
    let config = Config::load_or_create(&paths)?;
    Ok((paths, config))
}

/// The engine both transports share: input hooks, the action border, the idle jiggle and the
/// journal. Returns why the border is missing when it could not start.
/// `count_start_as_input` is true when a person launched this process and false when an MCP
/// client spawned it (see `EngineParts::count_start_as_input`).
pub(crate) fn engine(
    paths: &Paths,
    config: &Config,
    count_start_as_input: bool,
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
    let desktop = Arc::new(Desktop::new(crate::desktop::EngineParts {
        activity,
        resume_after: Duration::from_secs(config.activity.resume_after_seconds),
        jiggle: (config.idle.jiggle_after_seconds > 0).then(|| crate::idle::Jiggle {
            after_ms: config.idle.jiggle_after_seconds.saturating_mul(1000),
            pixels: config.idle.jiggle_pixels,
            gestures: config.idle.jiggle_gestures,
        }),
        journal: crate::journal::Journal::open(Some(paths.journal.clone())),
        steps: crate::steps::StepLog::open(paths.steps.clone()),
        recordings_dir: paths.recordings.clone(),
        recording_enabled: config.recording.enabled,
        recording_fps: config.recording.frames_per_second,
        border,
        emergency_file: Some(paths.emergency_stop.clone()),
        count_start_as_input,
    }));
    Ok((desktop, border_error))
}
