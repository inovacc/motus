//! The engine every way of driving Motus shares: the person's settings, the input hooks that give
//! the person priority, the action border and the journal. Outside the `server`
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

/// The engine both transports share: input hooks, the action border and the journal. Returns why the border is missing when it could not start.
pub(crate) fn engine(
    paths: &Paths,
    config: &Config,
) -> Result<(Arc<Desktop>, Option<String>), Error> {
    win32::make_process_dpi_aware()?;
    crate::recording::apply_retention(
        &paths.recordings,
        config.recording_retention.max_age_days,
        config.recording_retention.max_total_mib,
        None,
    );
    let activity = win32::activity::ActivityMonitor::start()?;
    // The action border is a visual aid: if its windows cannot be created, Motus runs without
    // it and says so in the banner.
    let mut border_error = None;
    let border = if config.indicator.border_pixels > 0 {
        match win32::border::Border::start(config.indicator.border_pixels).map(|mut border| {
            border.lead = std::time::Duration::from_millis(config.indicator.border_lead_ms);
            border.linger = std::time::Duration::from_millis(config.indicator.border_linger_ms);
            border
        }) {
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
        journal: crate::journal::Journal::open(Some(paths.journal.clone())),
        steps: crate::steps::StepLog::open(paths.steps.clone()),
        recordings_dir: paths.recordings.clone(),
        recording_enabled: config.recording.enabled,
        recording_fps: config.recording.frames_per_second,
        recording_max_age_days: config.recording_retention.max_age_days,
        recording_max_total_mib: config.recording_retention.max_total_mib,
        evidence: crate::evidence::Evidence::new(
            paths.evidence.clone(),
            config.evidence.debug || crate::evidence::debug_from_env(),
        ),
        border,
        border_timing: (
            Duration::from_millis(config.indicator.border_lead_ms),
            Duration::from_millis(config.indicator.border_linger_ms),
        ),
        glow: crate::origin::Glow::of(&config.indicator),
        emergency_file: Some(paths.emergency_stop.clone()),
    }));
    crate::timings::start(crate::timings::beside(&paths.steps));
    Ok((desktop, border_error))
}
