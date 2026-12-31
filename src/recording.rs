//! Local, silent MP4 recording while one agent action is being executed.
//!
//! This reads the target monitor. Clips stay under the user's Motus data directory and are
//! referenced by the append-only step history; no pixels or typed text are sent anywhere.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use win32::Rect;
use win32::capture::Bgra;

use crate::covered::Covers;

#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct RetentionSummary {
    pub removed_files: usize,
    pub removed_bytes: u64,
    pub failures: usize,
    pub remaining_bytes: u64,
}

struct Clip {
    path: PathBuf,
    modified: Option<std::time::SystemTime>,
    bytes: u64,
}

/// Applies age and total-size limits to completed MP4s in one directory.
///
/// This is deliberately non-recursive and ignores links and non-MP4 files. A just-completed clip
/// can be protected while the limit is applied; without one, the newest clip is kept even when it
/// alone exceeds the configured cap.
pub(crate) fn enforce_retention(
    directory: &Path,
    max_age: Duration,
    max_total_bytes: u64,
    protected: Option<&Path>,
) -> std::io::Result<RetentionSummary> {
    let entries = match std::fs::read_dir(directory) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(RetentionSummary::default());
        }
        Err(error) => return Err(error),
    };
    let now = std::time::SystemTime::now();
    let mut summary = RetentionSummary::default();
    let mut clips = Vec::new();
    for entry in entries {
        let entry = match entry {
            Ok(entry) => entry,
            Err(_) => {
                summary.failures += 1;
                continue;
            }
        };
        let path = entry.path();
        let completed_clip = path
            .extension()
            .is_some_and(|extension| extension.eq_ignore_ascii_case("mp4"));
        let partial_clip = path.file_name().is_some_and(|name| {
            name.to_string_lossy()
                .to_ascii_lowercase()
                .ends_with(".mp4.partial")
        });
        if !completed_clip && !partial_clip {
            continue;
        }
        let metadata = match std::fs::symlink_metadata(&path) {
            Ok(metadata) if metadata.file_type().is_file() => metadata,
            Ok(_) => continue,
            Err(_) => {
                summary.failures += 1;
                continue;
            }
        };
        let modified = metadata.modified().ok();
        if partial_clip {
            if modified
                .and_then(|modified| now.duration_since(modified).ok())
                .is_some_and(|age| age > max_age)
            {
                match std::fs::remove_file(&path) {
                    Ok(()) => {
                        summary.removed_files += 1;
                        summary.removed_bytes =
                            summary.removed_bytes.saturating_add(metadata.len());
                    }
                    Err(_) => summary.failures += 1,
                }
            }
            continue;
        }
        let clip = Clip {
            path,
            modified,
            bytes: metadata.len(),
        };
        if Some(clip.path.as_path()) != protected
            && clip
                .modified
                .and_then(|modified| now.duration_since(modified).ok())
                .is_some_and(|age| age > max_age)
        {
            match std::fs::remove_file(&clip.path) {
                Ok(()) => {
                    summary.removed_files += 1;
                    summary.removed_bytes = summary.removed_bytes.saturating_add(clip.bytes);
                }
                Err(_) => {
                    summary.failures += 1;
                    clips.push(clip);
                }
            }
        } else {
            clips.push(clip);
        }
    }

    clips.sort_by(|left, right| match (left.modified, right.modified) {
        (Some(left_time), Some(right_time)) => left_time
            .cmp(&right_time)
            .then_with(|| left.path.cmp(&right.path)),
        (Some(_), None) => std::cmp::Ordering::Less,
        (None, Some(_)) => std::cmp::Ordering::Greater,
        (None, None) => left.path.cmp(&right.path),
    });
    let mut total = clips
        .iter()
        .fold(0_u64, |sum, clip| sum.saturating_add(clip.bytes));
    let newest = clips.last().map(|clip| clip.path.as_path());
    for clip in &clips {
        if total <= max_total_bytes {
            break;
        }
        if Some(clip.path.as_path()) == protected || Some(clip.path.as_path()) == newest {
            continue;
        }
        match std::fs::remove_file(&clip.path) {
            Ok(()) => {
                total = total.saturating_sub(clip.bytes);
                summary.removed_files += 1;
                summary.removed_bytes = summary.removed_bytes.saturating_add(clip.bytes);
            }
            Err(_) => summary.failures += 1,
        }
    }
    summary.remaining_bytes = total;
    Ok(summary)
}

pub(crate) fn apply_retention(
    directory: &Path,
    max_age_days: u16,
    max_total_mib: u32,
    protected: Option<&Path>,
) {
    let max_total_bytes = u64::from(max_total_mib).saturating_mul(1024 * 1024);
    match enforce_retention(
        directory,
        Duration::from_secs(u64::from(max_age_days) * 24 * 60 * 60),
        max_total_bytes,
        protected,
    ) {
        Ok(summary) => {
            if summary.removed_files > 0 {
                tracing::info!(
                    removed_files = summary.removed_files,
                    removed_bytes = summary.removed_bytes,
                    "recording retention removed clips"
                );
            }
            if summary.failures > 0 {
                tracing::warn!(
                    failures = summary.failures,
                    "recording retention could not process some clips"
                );
            }
            if summary.remaining_bytes > max_total_bytes {
                tracing::warn!(
                    remaining_bytes = summary.remaining_bytes,
                    max_total_bytes,
                    "recording retention remains over its size limit"
                );
            }
        }
        Err(_) => tracing::warn!("recording retention could not read the recordings directory"),
    }
}

struct ResultData {
    frames: u64,
    error: Option<String>,
}

pub struct Recording {
    stop: Arc<AtomicBool>,
    result: Arc<Mutex<Option<ResultData>>>,
    thread: Option<JoinHandle<()>>,
    partial_path: PathBuf,
    final_path: PathBuf,
    light: Light,
    last: Arc<Mutex<Option<Arc<Bgra>>>>,
}

/// One recording among those that record now. It goes out once, at the end of the act or of a
/// recording that failed before it: a clip still being closed is not one that records (BUG-318).
#[derive(Clone)]
struct Light {
    lit: Arc<AtomicBool>,
    active: Arc<AtomicUsize>,
}

impl Light {
    fn new(active: Arc<AtomicUsize>) -> Self {
        active.fetch_add(1, Ordering::AcqRel);
        Self {
            lit: Arc::new(AtomicBool::new(true)),
            active,
        }
    }

    fn put_out(&self) {
        if self.lit.swap(false, Ordering::AcqRel) {
            self.active.fetch_sub(1, Ordering::AcqRel);
        }
    }
}

impl Recording {
    pub fn start(
        area: Rect,
        path: &Path,
        frames_per_second: u8,
        active: Arc<AtomicUsize>,
        covers: Arc<Covers>,
    ) -> Result<Self, String> {
        if area.width <= 0 || area.height <= 0 {
            return Err("the target monitor has an empty capture area".into());
        }
        let parent = path
            .parent()
            .ok_or_else(|| "the recording path has no parent directory".to_owned())?;
        std::fs::create_dir_all(parent).map_err(|e| format!("create recording directory: {e}"))?;

        let partial_path = path.with_extension("mp4.partial");
        let mut child = ffmpeg(area, &partial_path, frames_per_second)?;
        let input = child
            .stdin
            .take()
            .ok_or_else(|| "FFmpeg did not open its video input".to_owned())?;
        let stop = Arc::new(AtomicBool::new(false));
        let result = Arc::new(Mutex::new(None));
        let light = Light::new(active);
        let last = Arc::new(Mutex::new(None));
        let job = RecordingJob {
            area,
            fps: frames_per_second,
            stop: Arc::clone(&stop),
            result: Arc::clone(&result),
            path: partial_path.clone(),
            light: light.clone(),
            covers,
            last: Arc::clone(&last),
        };
        let thread = match thread::Builder::new()
            .name("motus-screen-recording".into())
            .spawn(move || record_frames(job, input, &mut child))
        {
            Ok(thread) => thread,
            Err(e) => {
                light.put_out();
                let _ = std::fs::remove_file(&partial_path);
                return Err(format!("start screen recording thread: {e}"));
            }
        };
        Ok(Self {
            stop,
            result,
            thread: Some(thread),
            partial_path,
            final_path: path.to_path_buf(),
            light,
            last,
        })
    }

    /// Ends the recording with the act; `last`, the picture after it, is the last frame. It does not
    /// wait for the frame being covered: [`Recording::finish`] does, after the act (BUG-318).
    pub fn stop(&self, last: Option<Arc<Bgra>>) {
        if let Ok(mut slot) = self.last.lock() {
            *slot = last;
        }
        self.stop.store(true, Ordering::Release);
        self.light.put_out();
    }

    /// Whether it has ended already, as one whose FFmpeg failed: [`Recording::finish`] does not wait.
    pub fn is_over(&self) -> bool {
        self.result.lock().is_ok_and(|result| result.is_some())
    }

    /// Where the clip will be when it is closed.
    pub fn path(&self) -> &Path {
        &self.final_path
    }

    /// Stops recording, closes FFmpeg's input, and reports whether a playable file was written.
    pub fn finish(mut self) -> (Option<PathBuf>, Option<String>, u64) {
        self.stop.store(true, Ordering::Release);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
        let data = self.result.lock().ok().and_then(|mut result| result.take());
        let Some(data) = data else {
            let _ = std::fs::remove_file(&self.partial_path);
            return (None, Some("recording worker returned no result".into()), 0);
        };
        if let Some(error) = data.error {
            let _ = std::fs::remove_file(&self.partial_path);
            (None, Some(error), data.frames)
        } else {
            match std::fs::rename(&self.partial_path, &self.final_path) {
                Ok(()) => (Some(self.final_path.clone()), None, data.frames),
                Err(error) => {
                    let _ = std::fs::remove_file(&self.partial_path);
                    (
                        None,
                        Some(format!("publish finished video: {error}")),
                        data.frames,
                    )
                }
            }
        }
    }
}

fn ffmpeg(area: Rect, path: &Path, fps: u8) -> Result<Child, String> {
    let mut command = Command::new("ffmpeg");
    command
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-y",
            "-f",
            "rawvideo",
            "-pixel_format",
            "bgra",
            "-video_size",
        ])
        .arg(format!("{}x{}", area.width, area.height))
        .args([
            "-framerate",
            &fps.to_string(),
            "-i",
            "pipe:0",
            "-an",
            "-f",
            "mp4",
            "-vf",
            "pad=ceil(iw/2)*2:ceil(ih/2)*2",
            "-c:v",
            "libx264",
            "-preset",
            "ultrafast",
            "-pix_fmt",
            "yuv420p",
            "-movflags",
            "+faststart",
        ])
        .arg(path)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command
        .spawn()
        .map_err(|e| format!("start FFmpeg (install it or add it to PATH): {e}"))
}

/// What the recording thread works on: the area, the pace, and what it shares with its owner.
struct RecordingJob {
    area: Rect,
    fps: u8,
    stop: Arc<AtomicBool>,
    result: Arc<Mutex<Option<ResultData>>>,
    path: PathBuf,
    light: Light,
    covers: Arc<Covers>,
    last: Arc<Mutex<Option<Arc<Bgra>>>>,
}

fn record_frames(job: RecordingJob, mut input: impl Write, child: &mut Child) {
    let RecordingJob {
        area,
        fps,
        stop,
        result,
        path,
        light,
        covers,
        last,
    } = job;
    let interval = Duration::from_millis(1000 / u64::from(fps.max(1)));
    let mut frames = 0;
    let mut error = None;
    let mut next = Instant::now();
    while !stop.load(Ordering::Acquire) {
        match win32::capture::capture(area) {
            Ok(frame) => {
                // A window that asks a secret is black; every other frame passes the same local
                // sanitizer as screen_capture before any bytes reach FFmpeg. A sanitizer error
                // ends this recording and the partial file is removed below.
                let secret_window = win32::window::secret_window_on(area).unwrap_or(true);
                match write_sanitized_frame(&mut input, &frame, secret_window, |frame| {
                    covers.cover(frame)
                }) {
                    Ok(()) => frames += 1,
                    Err(e) => {
                        error = Some(e);
                        break;
                    }
                }
            }
            Err(e) => {
                error = Some(format!("capture video frame: {e}"));
                break;
            }
        }
        next += interval;
        if let Some(delay) = next.checked_duration_since(Instant::now()) {
            thread::sleep(delay);
        } else {
            next = Instant::now();
        }
    }
    // The picture after the act, taken with no secret window on the area.
    let last = last.lock().ok().and_then(|mut last| last.take());
    if error.is_none()
        && let Some(frame) = last
        && i64::from(frame.width) == i64::from(area.width)
        && i64::from(frame.height) == i64::from(area.height)
    {
        match write_sanitized_frame(&mut input, &frame, false, |frame| covers.cover(frame)) {
            Ok(()) => frames += 1,
            Err(e) => error = Some(e),
        }
    }
    drop(input);
    match child.wait() {
        Ok(status) if status.success() && frames > 0 && error.is_none() => {}
        Ok(status) => {
            error.get_or_insert_with(|| {
                if frames == 0 {
                    "recording ended before a video frame was captured".into()
                } else {
                    format!("FFmpeg exited with status {status}")
                }
            });
        }
        Err(e) => {
            error.get_or_insert_with(|| format!("wait for FFmpeg: {e}"));
        }
    }
    if error.is_some() {
        let _ = std::fs::remove_file(&path);
    }
    light.put_out();
    if let Ok(mut slot) = result.lock() {
        *slot = Some(ResultData { frames, error });
    }
}

/// Sanitizes one raw frame before handing its bytes to a persistence sink.
///
/// The injected `cover` function keeps the write boundary testable without a live desktop or OCR.
pub(crate) fn write_sanitized_frame(
    input: &mut impl Write,
    frame: &Bgra,
    secret_window: bool,
    cover: impl FnOnce(&Bgra) -> Result<Bgra, String>,
) -> Result<(), String> {
    let pixels = if secret_window {
        vec![0; frame.pixels.len()]
    } else {
        cover(frame)
            .map_err(|why| {
                format!("{why}: personal data could not be covered; the frame was not recorded")
            })?
            .pixels
    };
    input
        .write_all(&pixels)
        .map_err(|e| format!("write sanitized video frame: {e}"))
}

#[cfg(test)]
mod retention_tests {
    use super::*;

    fn directory(name: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!(
            "motus-recording-retention-{name}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).expect("test directory");
        path
    }

    fn clip(directory: &Path, name: &str, bytes: usize, age_days: u64) -> PathBuf {
        let path = directory.join(name);
        let mut file = std::fs::File::create(&path).expect("clip");
        file.write_all(&vec![b'x'; bytes]).expect("clip bytes");
        file.set_modified(std::time::SystemTime::now() - Duration::from_secs(age_days * 86400))
            .expect("clip time");
        path
    }

    #[test]
    fn age_limit_removes_old_mp4_but_leaves_other_files_and_nested_content() {
        let dir = directory("age");
        let old = clip(&dir, "old.mp4", 3, 31);
        let recent = clip(&dir, "recent.mp4", 4, 1);
        let other = dir.join("notes.txt");
        std::fs::write(&other, b"preserve").expect("other file");
        let nested = dir.join("nested");
        std::fs::create_dir_all(&nested).expect("nested dir");
        let nested_clip = clip(&nested, "nested.mp4", 5, 60);

        let summary =
            enforce_retention(&dir, Duration::from_secs(30 * 86400), 100, None).expect("retention");

        assert!(!old.exists());
        assert!(recent.exists());
        assert!(other.exists());
        assert!(nested_clip.exists());
        assert_eq!(summary.removed_files, 1);
        assert_eq!(summary.removed_bytes, 3);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn size_limit_removes_oldest_completed_clips_and_keeps_newest() {
        let dir = directory("size");
        let oldest = clip(&dir, "oldest.mp4", 4, 10);
        let middle = clip(&dir, "middle.mp4", 4, 5);
        let newest = clip(&dir, "newest.mp4", 4, 1);

        let summary =
            enforce_retention(&dir, Duration::from_secs(3650 * 86400), 5, None).expect("retention");

        assert!(!oldest.exists());
        assert!(!middle.exists());
        assert!(newest.exists());
        assert_eq!(summary.removed_files, 2);
        assert_eq!(summary.remaining_bytes, 4);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn one_oversized_newest_clip_is_kept_and_reported_over_limit() {
        let dir = directory("oversized");
        let newest = clip(&dir, "newest.mp4", 8, 1);

        let summary =
            enforce_retention(&dir, Duration::from_secs(30 * 86400), 5, None).expect("retention");

        assert!(newest.exists());
        assert_eq!(summary.removed_files, 0);
        assert_eq!(summary.remaining_bytes, 8);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn active_partial_clip_is_ignored_and_old_partial_is_expired() {
        let dir = directory("partial");
        let active = clip(&dir, "active.mp4.partial", 8, 1);
        let stale = clip(&dir, "stale.mp4.partial", 8, 31);
        let complete = clip(&dir, "complete.mp4", 8, 1);

        let summary =
            enforce_retention(&dir, Duration::from_secs(30 * 86400), 1, None).expect("retention");

        assert!(active.exists());
        assert!(!stale.exists());
        assert!(complete.exists());
        assert_eq!(summary.removed_files, 1);
        assert_eq!(summary.remaining_bytes, 8);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn missing_recordings_directory_is_an_empty_retention_run() {
        let dir = std::env::temp_dir().join(format!(
            "motus-recording-retention-missing-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);

        let summary = enforce_retention(&dir, Duration::from_secs(30 * 86400), 5, None)
            .expect("missing directory");

        assert_eq!(summary, RetentionSummary::default());
    }

    #[test]
    fn a_frame_is_not_written_when_sanitization_fails() {
        let frame = Bgra {
            width: 1,
            height: 1,
            pixels: vec![17, 34, 51, 255],
        };
        let mut output = Vec::new();

        let result = write_sanitized_frame(&mut output, &frame, false, |_| {
            Err("synthetic sanitizer failure".to_owned())
        });

        assert!(matches!(result, Err(error) if error.contains("synthetic sanitizer failure")));
        assert!(output.is_empty(), "the original frame reached the recorder");
    }

    #[test]
    fn the_recorded_bytes_are_the_sanitized_frame() {
        let frame = Bgra {
            width: 1,
            height: 1,
            pixels: vec![17, 34, 51, 255],
        };
        let mut output = Vec::new();

        let result = write_sanitized_frame(&mut output, &frame, false, |frame| {
            Ok(Bgra {
                width: frame.width,
                height: frame.height,
                pixels: vec![0; 4],
            })
        });

        assert_eq!(result, Ok(()));
        assert_eq!(output, [0, 0, 0, 0]);
    }

    #[test]
    fn a_secret_window_is_black_without_calling_the_text_sanitizer() {
        let frame = Bgra {
            width: 1,
            height: 1,
            pixels: vec![17, 34, 51, 255],
        };
        let mut output = Vec::new();

        let result = write_sanitized_frame(&mut output, &frame, true, |_| {
            panic!("a secret window must not be inspected by OCR")
        });

        assert_eq!(result, Ok(()));
        assert_eq!(output, [0, 0, 0, 0]);
    }

    /// BUG-318: a clip that is still being closed does not put out the light of the next one.
    #[test]
    fn a_light_goes_out_once_and_only_its_own() {
        let active = Arc::new(AtomicUsize::new(0));
        let first = Light::new(Arc::clone(&active));
        first.put_out();
        let second = Light::new(Arc::clone(&active));
        first.clone().put_out();
        assert_eq!(active.load(Ordering::Acquire), 1);
        second.put_out();
        assert_eq!(active.load(Ordering::Acquire), 0);
    }
}
