//! Motus's automatic self-update through the InovaCC update control plane.
//!
//! Release builds receive `MOTUS_UPDATE_APP_SECRET` at compile time. A build without that
//! deployment value (including ordinary local builds) does not contact the update service.

use std::path::PathBuf;
use std::time::Duration;

use update::selfupdate::{self, SelfUpdateConfig};

const APP_ID: &str = "motus";
const COMPONENT: &str = "cli";
const RUNTIME: &str = "cli";
const HOST: &str = "compute.inovacc.dev";
const RESPONSE_PUBKEY_B64: &str = "nEypK/342W1AK/B48d2g3hUKWAoXg7mUzH78Au6zheY=";
const RELEASE_PUBKEY_B64: &str = "GxKZQKgFJb0TSpXSQTpldh/3WasxQLbRYyyzH8iJNHs=";
const MIN_INTERVAL: Duration = Duration::from_secs(6 * 60 * 60);
const OPT_OUT_ENV: &str = "MOTUS_NO_SELF_UPDATE";
const SELF_UPDATE_SUBCOMMAND: &str = "__self-update";

fn state_dir() -> Option<PathBuf> {
    let root = std::env::var_os("LOCALAPPDATA")?;
    Some(PathBuf::from(root).join("Motus").join("update"))
}

fn config() -> Option<SelfUpdateConfig> {
    let app_secret = option_env!("MOTUS_UPDATE_APP_SECRET").filter(|secret| !secret.is_empty())?;
    Some(SelfUpdateConfig::new(
        APP_ID,
        COMPONENT,
        RUNTIME,
        env!("CARGO_PKG_VERSION"),
        HOST,
        app_secret,
        RESPONSE_PUBKEY_B64,
        RELEASE_PUBKEY_B64,
        MIN_INTERVAL,
        state_dir()?,
    ))
}

/// Starts one throttled, detached check without delaying the command Motus was asked to run.
pub fn on_start() {
    if std::env::var_os(OPT_OUT_ENV).is_some() {
        return;
    }
    let Some(config) = config() else {
        return;
    };
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    selfupdate::on_start(&config, &exe, &[SELF_UPDATE_SUBCOMMAND]);
}

/// Runs only in the detached update child. On an update, restart Motus from the replaced path.
pub fn apply() -> Result<(), Box<dyn std::error::Error>> {
    let config = config().ok_or("no automatic-update deployment values are configured")?;
    let exe = std::env::current_exe()?;
    if selfupdate::run_update(&config, &exe)? == selfupdate::Outcome::Updated {
        // The updater process still contains the old image; restart launches the new image and
        // asks any tray instance to quit cleanly over Motus's control pipe.
        let status = std::process::Command::new(&exe).arg("restart").status()?;
        if !status.success() {
            return Err(format!("motus restart exited with {status}").into());
        }
    }
    Ok(())
}
