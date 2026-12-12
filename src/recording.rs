//! Local, silent MP4 recording while one agent action is being executed.
//!
//! This reads the target monitor. Clips stay under the user's Motus data directory and are
//! referenced by the append-only step history; no pixels or typed text are sent anywhere.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use win32::Rect;

struct ResultData {
    frames: u64,
    error: Option<String>,
}

pub struct Recording {
    stop: Arc<AtomicBool>,
    result: Arc<Mutex<Option<ResultData>>>,
    thread: Option<JoinHandle<()>>,
    path: PathBuf,
}

impl Recording {
    pub fn start(
        area: Rect,
        path: &Path,
        frames_per_second: u8,
        active: Arc<AtomicBool>,
    ) -> Result<Self, String> {
        if area.width <= 0 || area.height <= 0 {
            return Err("the target monitor has an empty capture area".into());
        }
        let parent = path
            .parent()
            .ok_or_else(|| "the recording path has no parent directory".to_owned())?;
        std::fs::create_dir_all(parent).map_err(|e| format!("create recording directory: {e}"))?;

        let mut child = ffmpeg(area, path, frames_per_second)?;
        let input = child
            .stdin
            .take()
            .ok_or_else(|| "FFmpeg did not open its video input".to_owned())?;
        let stop = Arc::new(AtomicBool::new(false));
        let result = Arc::new(Mutex::new(None));
        active.store(true, Ordering::Release);
        let job = RecordingJob {
            area,
            fps: frames_per_second,
            stop: Arc::clone(&stop),
            result: Arc::clone(&result),
            path: path.to_path_buf(),
            active: Arc::clone(&active),
        };
        let thread = match thread::Builder::new()
            .name("motus-screen-recording".into())
            .spawn(move || record_frames(job, input, &mut child))
        {
            Ok(thread) => thread,
            Err(e) => {
                active.store(false, Ordering::Release);
                let _ = std::fs::remove_file(path);
                return Err(format!("start screen recording thread: {e}"));
            }
        };
        Ok(Self {
            stop,
            result,
            thread: Some(thread),
            path: path.to_path_buf(),
        })
    }

    /// Stops recording, closes FFmpeg's input, and reports whether a playable file was written.
    pub fn finish(mut self) -> (Option<PathBuf>, Option<String>, u64) {
        self.stop.store(true, Ordering::Release);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
        let data = self.result.lock().ok().and_then(|mut result| result.take());
        let Some(data) = data else {
            let _ = std::fs::remove_file(&self.path);
            return (None, Some("recording worker returned no result".into()), 0);
        };
        if let Some(error) = data.error {
            let _ = std::fs::remove_file(&self.path);
            (None, Some(error), data.frames)
        } else {
            (Some(self.path.clone()), None, data.frames)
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
    active: Arc<AtomicBool>,
}

fn record_frames(job: RecordingJob, mut input: impl Write, child: &mut Child) {
    let RecordingJob {
        area,
        fps,
        stop,
        result,
        path,
        active,
    } = job;
    let interval = Duration::from_millis(1000 / u64::from(fps.max(1)));
    let mut frames = 0;
    let mut error = None;
    let mut next = Instant::now();
    while !stop.load(Ordering::Acquire) {
        match win32::capture::capture(area) {
            Ok(mut frame) => {
                // A window that asks a secret is never in a recording (BUG-106): its frames are
                // black. Not knowing counts as one being there. Asked after the read only: the
                // frame is in memory for that moment and is never written; asking twice a frame
                // would double a cost nobody has measured.
                if win32::window::secret_window_on(area).unwrap_or(true) {
                    frame.pixels.fill(0);
                }
                match input.write_all(&frame.pixels) {
                    Ok(()) => frames += 1,
                    Err(e) => {
                        error = Some(format!("write video frame: {e}"));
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
    active.store(false, Ordering::Release);
    if let Ok(mut slot) = result.lock() {
        *slot = Some(ResultData { frames, error });
    }
}
