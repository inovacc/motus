//! The one engine of this crate's unit-test binary.
//!
//! `ActivityMonitor::start` installs the input hooks and refuses a second monitor in one
//! process, and every unit test of the crate runs in one process, so the whole binary shares one
//! `Desktop`. It only listens: no test sends input, moves the pointer, reads the screen or starts
//! a recording. A test that changes the engine's shared state (the emergency stop) holds
//! [`state_lock`] and restores the state before it lets go.

use std::sync::{Arc, OnceLock};
use std::time::Duration;

use crate::desktop::{Desktop, EngineParts};
use crate::extension::EngineHandle;
use crate::journal::Journal;
use crate::steps::StepLog;
use crate::tools::Tools;

struct Fixture {
    desktop: Arc<Desktop>,
    tools: Arc<Tools>,
}

fn fixture() -> &'static Fixture {
    static FIXTURE: OnceLock<Fixture> = OnceLock::new();
    FIXTURE.get_or_init(|| {
        let dir = scratch(&format!("motus-fixture-{}", std::process::id()));
        let desktop = Arc::new(Desktop::new(EngineParts {
            activity: win32::activity::ActivityMonitor::start()
                .expect("the input hooks (only one monitor per process)"),
            // A day: the start counts as the person's input, so the engine is never `available`
            // in this binary and an action tool called by mistake is refused, not carried out.
            resume_after: Duration::from_secs(24 * 60 * 60),
            journal: Journal::open(None),
            steps: StepLog::open(dir.join("steps.jsonl")),
            recordings_dir: dir.join("recordings"),
            recording_enabled: false,
            recording_fps: 10,
            recording_max_age_days: 30,
            recording_max_total_mib: 2048,
            evidence: crate::evidence::Evidence::new(dir.join("evidence"), false),
            border: None,
            border_timing: (std::time::Duration::ZERO, std::time::Duration::ZERO),
            glow: crate::origin::Glow::default(),
            emergency_file: None,
        }));
        let tools = Arc::new(Tools::new(Arc::clone(&desktop)));
        Fixture { desktop, tools }
    })
}

/// A folder for files a test cannot remove before the process ends (the shared engine's
/// history, a database the process-wide store keeps open): beside the test binary, in the build
/// folder, so it goes with it and never stays in %TEMP% (the operator, 2026-12-14). %TEMP% only
/// when the binary's place cannot be read.
pub(crate) fn scratch(name: &str) -> std::path::PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|dir| dir.join("motus-test")))
        .unwrap_or_else(std::env::temp_dir)
        .join(name)
}

pub(crate) fn desktop() -> Arc<Desktop> {
    Arc::clone(&fixture().desktop)
}

pub(crate) fn tools() -> Arc<Tools> {
    Arc::clone(&fixture().tools)
}

/// A handle on the shared engine, with no tray.
pub(crate) fn handle() -> EngineHandle {
    let (_sender, state) = tokio::sync::watch::channel(fixture().desktop.state());
    EngineHandle::new(tools(), state, None)
}

/// Held for the whole of a test that turns the emergency stop on.
pub(crate) async fn state_lock() -> tokio::sync::MutexGuard<'static, ()> {
    static LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    LOCK.lock().await
}

/// The operator found the shared engine's folder and the approval test's database left in
/// %TEMP% after each run (2026-12-14): they go beside the test binary instead.
#[test]
fn files_a_test_cannot_remove_stay_in_the_build_folder_not_in_temp() {
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(std::path::Path::to_path_buf))
        .expect("the test binary's folder");
    let place = scratch("motus-fixture-1");
    assert!(place.starts_with(&exe_dir), "{}", place.display());
    assert!(
        !place.starts_with(std::env::temp_dir()),
        "{}",
        place.display()
    );
}
