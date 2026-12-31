//! Measurements of Motus's own stages on pictures made in memory (performance mission, W0.2): the
//! cover, the text reading, the PNG encoding and the recorder's frame. No desktop, no window and
//! no turn: nothing of the screen is read and nothing is sent to any program. The pictures hold
//! invented text; only case names and numbers are printed and kept.

use serde_json::{Value, json};
use std::path::Path;
use std::time::{Duration, Instant};
use win32::capture::Bgra;

use crate::desktop::{Frame, LOOK_SIDE};
use crate::mask::{Parts, Readings};
use crate::summary::{FEW, MANY, percentile};

/// The cases, each with what it measures.
pub(crate) const CASES: &[(&str, &str)] = &[
    (
        "mask-monitor-text",
        "the cover on a 1920x1080 picture of text that holds three data to cover",
    ),
    (
        "mask-monitor-blank",
        "the cover on a 1920x1080 picture with no text",
    ),
    (
        "mask-window-text",
        "the cover on a 1280x720 picture of text that holds three data to cover",
    ),
    (
        "mask-window-blank",
        "the cover on a 1280x720 picture with no text",
    ),
    (
        "mask-monitor-plain",
        "the cover on a 1920x1080 picture of ordinary text with nothing to cover",
    ),
    (
        "mask-window-plain",
        "the cover on a 1280x720 picture of ordinary text with nothing to cover",
    ),
    (
        "mask-window-text-both",
        "mask-window-text with the two readings of each piece at the same time",
    ),
    (
        "mask-monitor-text-both",
        "mask-monitor-text with the two readings of each piece at the same time",
    ),
    (
        "mask-window-plain-both",
        "mask-window-plain with the two readings of each piece at the same time",
    ),
    (
        "look-window-text",
        "a look around an act: a 1280x720 picture fitted and compared with a kept frame of it",
    ),
    (
        "look-monitor-text",
        "a look around an act: a 1920x1080 picture fitted and compared with a kept frame of it",
    ),
    (
        "read-1x-made",
        "one text reading of a 1280x720 picture as the cover does it: a copy, a thread, an engine",
    ),
    (
        "read-1x-kept",
        "one text reading of a 1280x720 picture, one engine kept for all",
    ),
    (
        "read-2x-made",
        "one text reading of that picture twice as large, as the cover does it",
    ),
    (
        "read-2x-kept",
        "one text reading of that picture twice as large, one engine kept for all",
    ),
    (
        "encode-png",
        "a 1920x1080 picture fitted and encoded as PNG, as an act's evidence is",
    ),
    (
        "record-frame",
        "one 1920x1080 recorder frame covered and written, a new picture each time",
    ),
    (
        "record-frame-same",
        "one 1920x1080 recorder frame covered and written, the same picture each time",
    ),
];

/// The name that runs every case.
pub(crate) const ALL: &str = "all";
/// The file of the data folder that keeps what each run gave.
pub(crate) const FILE: &str = "measure.jsonl";

const MONITOR: (u32, u32) = (1920, 1080);
const WINDOW: (u32, u32) = (1280, 720);
/// The height of the page's letters, in pixels: the size of a program's ordinary text.
const LETTER: u32 = 22;
/// How many pixels one line of the page takes.
const LINE: u32 = 30;

/// The invented data the page holds, and for each the letters and digits that tell it was read.
/// They are put together here so that no file holds one whole.
fn data() -> [(String, &'static str); 3] {
    [
        (
            format!("write to {}.{}@{}.com now", "ana", "silva", "example"),
            "examplecom",
        ),
        (
            format!("CPF {}.{}.{}-{}", "529", "982", "247", "25"),
            "982247",
        ),
        (format!("call ({}) {}-{}", "11", "91234", "5678"), "912345"),
    ]
}

/// Lines of ordinary text, with nothing to cover.
const PLAIN: [&str; 6] = [
    "The meeting moved to the large room on the second floor",
    "Several files were sorted by date before the review",
    "A short walk after lunch helps the afternoon",
    "The printer near the stairs needs more paper",
    "Green tea is served in the kitchen every morning",
    "Every chart of the report uses the same colours",
];

/// A word of each ordinary line, to tell whether the lines were read.
const PLAIN_MARKS: [&str; 6] = [
    "meeting", "sorted", "lunch", "printer", "kitchen", "colours",
];

/// The lines of a page `height` pixels high, each made by `line` from its number.
fn lines_of(height: u32, line: impl Fn(usize) -> String) -> String {
    let lines = usize::try_from(height.saturating_sub(40) / LINE).unwrap_or(0);
    (0..lines).map(line).collect::<Vec<_>>().join("\n")
}

/// The ordinary line of number `n`.
fn ordinary(n: usize) -> String {
    PLAIN[n % PLAIN.len()].to_owned()
}

/// The text of a page `height` pixels high: ordinary lines, and the three data among them.
fn text(height: u32) -> String {
    let data = data();
    lines_of(height, |n| match n {
        3 => data[0].0.clone(),
        9 => data[1].0.clone(),
        15 => data[2].0.clone(),
        _ => ordinary(n),
    })
}

/// What a page holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Page {
    /// Ordinary lines and the three data.
    Data,
    /// Ordinary lines only.
    Plain,
    /// No text.
    Blank,
}

/// A page of this size.
fn page((width, height): (u32, u32), holds: Page) -> Result<Bgra, String> {
    let text = match holds {
        Page::Data => text(height),
        Page::Plain => lines_of(height, ordinary),
        Page::Blank => String::new(),
    };
    win32::ocr::picture(&text, width, height, LETTER)
        .ok_or_else(|| "the page could not be drawn".to_owned())
}

/// The same picture, to cover without changing the page.
fn copy(shot: &Bgra) -> Bgra {
    Bgra {
        width: shot.width,
        height: shot.height,
        pixels: shot.pixels.clone(),
    }
}

/// The letters and digits read on `shot`, in lower case and with nothing between them.
fn letters(shot: &Bgra) -> Result<String, String> {
    let (lines, _) =
        win32::ocr::read(shot).map_err(|e| format!("the page was not read ({e:?})"))?;
    Ok(lines
        .iter()
        .flat_map(|line| line.text.chars())
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect())
}

/// Why a case, or one of its runs, failed.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Failure {
    NoSuchCase(String),
    /// Datum `datum`, counted from 1, was not read before the cover.
    DataNotReadBefore {
        datum: usize,
    },
    DatumStillReadable {
        datum: usize,
        places: usize,
    },
    TooFewPlacesCovered {
        places: usize,
        data: usize,
    },
    CoveredOnBlankPage {
        places: usize,
    },
    CoveredOnPlainPage {
        places: usize,
    },
    /// No place was counted, and words of an ordinary page are gone all the same.
    PlainWordsLost,
    NoLineRead,
    PlainWordsNotRead,
    /// A stage (the cover, the reader, the encoder, the recorder) said why.
    Stage(String),
}

const NO_SUCH_CASE: &str = "no_such_case";
const DATA_NOT_READ_BEFORE: &str = "data_not_read_before";
const DATUM_STILL_READABLE: &str = "datum_still_readable";
const TOO_FEW_PLACES_COVERED: &str = "too_few_places_covered";
const COVERED_WITHOUT_DATA: &str = "covered_on_a_page_without_data";
const NOTHING_READ: &str = "nothing_read";
const STAGE_FAILED: &str = "stage_failed";

/// Each code the file keeps, with the words for a row read back from it.
const KEPT_FAILURES: [(&str, &str); 7] = [
    (NO_SUCH_CASE, "no case of that name"),
    (
        DATA_NOT_READ_BEFORE,
        "data of the page were not read before the cover",
    ),
    (
        DATUM_STILL_READABLE,
        "a datum of the page was still readable after the cover",
    ),
    (TOO_FEW_PLACES_COVERED, "too few places were covered"),
    (
        COVERED_WITHOUT_DATA,
        "the cover covered something on a page without data",
    ),
    (NOTHING_READ, "the page's text was not read"),
    (STAGE_FAILED, "a stage of the case failed"),
];

impl Failure {
    /// The fixed word the file of results keeps.
    fn code(&self) -> &'static str {
        match self {
            Self::NoSuchCase(_) => NO_SUCH_CASE,
            Self::DataNotReadBefore { .. } => DATA_NOT_READ_BEFORE,
            Self::DatumStillReadable { .. } => DATUM_STILL_READABLE,
            Self::TooFewPlacesCovered { .. } => TOO_FEW_PLACES_COVERED,
            Self::CoveredOnBlankPage { .. }
            | Self::CoveredOnPlainPage { .. }
            | Self::PlainWordsLost => COVERED_WITHOUT_DATA,
            Self::NoLineRead | Self::PlainWordsNotRead => NOTHING_READ,
            Self::Stage(_) => STAGE_FAILED,
        }
    }

    /// The sentence the person reads.
    fn words(&self) -> String {
        match self {
            Self::NoSuchCase(case) => format!("no case named {case}"),
            Self::DataNotReadBefore { datum } => format!(
                "datum {datum} of the page was not read before the cover: the case would prove \
                 nothing"
            ),
            Self::DatumStillReadable { datum, places } => format!(
                "datum {datum} of the page is still readable after the cover ({places} places \
                 covered)"
            ),
            Self::TooFewPlacesCovered { places, data } => {
                format!("{places} places covered on a page with {data} data")
            }
            Self::CoveredOnBlankPage { places } => {
                format!("{places} places covered on a blank page")
            }
            Self::CoveredOnPlainPage { places } => {
                format!("{places} places covered on a page of ordinary text")
            }
            Self::PlainWordsLost => {
                "words of the page of ordinary text are not readable after the cover".to_owned()
            }
            Self::NoLineRead => "no line of the page was read".to_owned(),
            Self::PlainWordsNotRead => {
                "the words of the page were not read before the cover: the case would prove nothing"
                    .to_owned()
            }
            Self::Stage(why) => why.clone(),
        }
    }
}

impl From<String> for Failure {
    fn from(why: String) -> Self {
        Self::Stage(why)
    }
}

/// The code and words of a `failure` text of the file. A text that is no code (a sentence an
/// older version kept) is a failed stage; the text itself is not carried on.
fn kept_failure(text: &str) -> (&'static str, &'static str) {
    KEPT_FAILURES
        .iter()
        .copied()
        .find(|(code, _)| *code == text)
        .unwrap_or((STAGE_FAILED, "a stage of the case failed"))
}

/// Whether the cover did its work on the page: each datum was readable `before`, `places` places
/// were covered, and none is readable `after`. A page whose data were not read before proves
/// nothing, so that is a failure too.
fn judge(before: &str, places: usize, after: &str) -> Result<(), Failure> {
    let data = data();
    for (n, (_, mark)) in data.iter().enumerate() {
        if !before.contains(mark) {
            return Err(Failure::DataNotReadBefore { datum: n + 1 });
        }
        if after.contains(mark) {
            return Err(Failure::DatumStillReadable {
                datum: n + 1,
                places,
            });
        }
    }
    if places < data.len() {
        return Err(Failure::TooFewPlacesCovered {
            places,
            data: data.len(),
        });
    }
    Ok(())
}

/// Whether the cover left a page of ordinary text alone: its words were readable `before`, no
/// place was covered, and they are still readable `after`.
fn judge_plain(before: &str, places: usize, after: &str) -> Result<(), Failure> {
    if !PLAIN_MARKS.iter().all(|mark| before.contains(mark)) {
        return Err(Failure::PlainWordsNotRead);
    }
    if places != 0 {
        return Err(Failure::CoveredOnPlainPage { places });
    }
    if !PLAIN_MARKS.iter().all(|mark| after.contains(mark)) {
        return Err(Failure::PlainWordsLost);
    }
    Ok(())
}

/// One run: the time of each of its parts, or why it failed. A run with one part names it ``.
/// A run with a part named [`WHOLE`] took that long, and its other parts are inside it.
type Run = Result<Parts, Failure>;

/// The part that is the time of the whole run, for parts that do not add up to it.
const WHOLE: &str = "whole";

/// The cover on a page, `runs` times, its two readings done as `readings` says. Before the first,
/// checked once: the data of a page that holds them are covered and unreadable after; a page of
/// ordinary text and a blank page have nothing covered.
fn cover_case(
    size: (u32, u32),
    holds: Page,
    readings: Readings,
    runs: usize,
) -> Result<Vec<Run>, Failure> {
    let shot = page(size, holds)?;
    let mut covered = copy(&shot);
    let places = crate::mask::cover_with(&mut covered, readings, None)?;
    match holds {
        Page::Data => judge(&letters(&shot)?, places, &letters(&covered)?)?,
        Page::Plain => judge_plain(&letters(&shot)?, places, &letters(&covered)?)?,
        Page::Blank if places != 0 => return Err(Failure::CoveredOnBlankPage { places }),
        Page::Blank => {}
    }
    Ok((0..runs)
        .map(|_| {
            let mut again = copy(&shot);
            let mut parts = Parts::new();
            let start = Instant::now();
            let outcome = crate::mask::cover_with(&mut again, readings, Some(&mut parts));
            let whole = start.elapsed();
            outcome
                .map(|_| {
                    parts.push((WHOLE, whole));
                    parts
                })
                .map_err(Failure::Stage)
        })
        .collect())
}

/// The look around an act on a page: the frame fitted, then compared with a kept frame of the same
/// page, `runs` times.
fn look_case(size: (u32, u32), runs: usize) -> Result<Vec<Run>, Failure> {
    let shot = page(size, Page::Data)?;
    let fit = || Frame::fit(shot.width, shot.height, &shot.pixels, LOOK_SIDE).0;
    let kept = fit();
    Ok((0..runs)
        .map(|_| {
            let start = Instant::now();
            let frame = fit();
            let fitted = start.elapsed();
            let start = Instant::now();
            match kept.changed_per_thousand(&frame) {
                Some(0) => Ok(vec![("fit", fitted), ("compare", start.elapsed())]),
                _ => Err(Failure::Stage(
                    "the same page did not compare as unchanged".to_owned(),
                )),
            }
        })
        .collect())
}

/// The text reading of the window-sized page, `larger` times as large, `runs` times.
fn read_case(larger: u32, keep: bool, runs: usize) -> Result<Vec<Run>, Failure> {
    let shot = page(WINDOW, Page::Data)?;
    let shot = if larger > 1 {
        win32::ocr::enlarged(&shot, larger)
    } else {
        shot
    };
    let readings = win32::ocr::read_timed(&shot, runs, keep)
        .map_err(|e| format!("the page was not read ({e:?})"))?;
    Ok(readings
        .into_iter()
        .map(|reading| {
            if reading.lines == 0 {
                Err(Failure::NoLineRead)
            } else {
                // What is left of the whole: the copy of the picture, the thread, the size check.
                let parts = reading.engine.saturating_add(reading.recognize);
                Ok(vec![
                    ("engine", reading.engine),
                    ("recognize", reading.recognize),
                    ("other", reading.whole.saturating_sub(parts)),
                ])
            }
        })
        .collect())
}

/// The monitor-sized page fitted and encoded as an act's evidence picture is.
fn encode_case(runs: usize) -> Result<Vec<Run>, Failure> {
    let shot = page(MONITOR, Page::Data)?;
    Ok((0..runs)
        .map(|_| {
            let start = Instant::now();
            let (image, _) = crate::image::fit(
                shot.width,
                shot.height,
                &shot.pixels,
                crate::evidence::MAX_SIDE,
            );
            let fitted = start.elapsed();
            let start = Instant::now();
            crate::image::png(&image)
                .map(|_| vec![("fit", fitted), ("png", start.elapsed())])
                .map_err(|e| Failure::Stage(format!("the picture was not encoded ({e})")))
        })
        .collect())
}

/// One frame through the recorder's own path: covered, then written. With `same`, every frame is
/// the same picture, so after the first the kept cover serves.
fn record_case(same: bool, runs: usize) -> Result<Vec<Run>, Failure> {
    let mut shot = page(MONITOR, Page::Data)?;
    let covers = crate::covered::Covers::new();
    let mut sink = Vec::with_capacity(shot.pixels.len());
    Ok((0..runs)
        .map(|n| {
            if !same {
                // Two bytes of the first pixel count the frames, so no kept cover serves.
                for (byte, value) in shot.pixels.iter_mut().zip([n % 256, n / 256 % 256]) {
                    *byte = u8::try_from(value).unwrap_or(0);
                }
            }
            sink.clear();
            let start = Instant::now();
            crate::recording::write_sanitized_frame(&mut sink, &shot, false, |frame| {
                covers.cover(frame)
            })
            .map(|()| vec![("", start.elapsed())])
            .map_err(Failure::Stage)
        })
        .collect())
}

/// What one case gave, as it is printed and kept. Times are microseconds.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct Row {
    pub case: String,
    /// The runs after the first, and how many of them succeeded.
    pub runs: usize,
    pub ok: usize,
    /// The first run, which pays what later runs find ready. `None` when it failed.
    pub first: Option<u64>,
    /// Of the later runs that succeeded. A percentile is `None` with too few of them.
    pub p50: Option<u64>,
    pub p95: Option<u64>,
    pub p99: Option<u64>,
    pub min: Option<u64>,
    pub max: Option<u64>,
    /// Each part of a run with more than one: its name, 50th and 95th percentile.
    pub parts: Vec<(String, Option<u64>, Option<u64>)>,
    /// Why the case, or the first of its runs that failed, failed: the sentence for the screen.
    pub failure: Option<String>,
    /// The same failure as the fixed code the file keeps.
    pub failure_code: Option<&'static str>,
    /// The process's processor time over the case, in microseconds. This and the three below are
    /// `None` when the system did not answer.
    pub cpu_us: Option<u64>,
    /// The most memory the process had held at once, read after the case.
    pub peak_working_set_bytes: Option<u64>,
    /// The bytes the process read over the case.
    pub read_bytes: Option<u64>,
    /// The bytes the process wrote over the case.
    pub written_bytes: Option<u64>,
}

fn micros(time: Duration) -> u64 {
    u64::try_from(time.as_micros()).unwrap_or(u64::MAX)
}

/// The percentile `p` of `sorted`, when there are enough values for it.
fn enough(sorted: &[u64], p: usize) -> Option<u64> {
    if sorted.len() < FEW || (p >= 99 && sorted.len() < MANY) {
        return None;
    }
    percentile(sorted, p)
}

/// The row of a case from its runs, the first of which is given apart.
fn row(case: &str, runs: &[Run]) -> Row {
    let total = |run: &Run| {
        run.as_ref().ok().map(|parts| {
            parts.iter().find(|(name, _)| *name == WHOLE).map_or_else(
                || {
                    parts
                        .iter()
                        .fold(0u64, |sum, (_, time)| sum.saturating_add(micros(*time)))
                },
                |(_, time)| micros(*time),
            )
        })
    };
    let later = runs.get(1..).unwrap_or_default();
    let mut times: Vec<u64> = later.iter().filter_map(total).collect();
    times.sort_unstable();
    let names: Vec<&'static str> = later
        .iter()
        .find_map(|run| run.as_ref().ok())
        .filter(|parts| parts.len() > 1)
        .map(|parts| parts.iter().map(|(name, _)| *name).collect())
        .unwrap_or_default();
    let parts = names
        .iter()
        .enumerate()
        // The whole is the row's own time, not a part under it.
        .filter(|(_, name)| **name != WHOLE)
        .map(|(at, name)| {
            let mut of: Vec<u64> = later
                .iter()
                .filter_map(|run| run.as_ref().ok()?.get(at).map(|(_, time)| micros(*time)))
                .collect();
            of.sort_unstable();
            ((*name).to_owned(), enough(&of, 50), enough(&of, 95))
        })
        .collect();
    Row {
        case: case.to_owned(),
        runs: later.len(),
        ok: times.len(),
        first: runs.first().and_then(total),
        p50: enough(&times, 50),
        p95: enough(&times, 95),
        p99: enough(&times, 99),
        min: times.first().copied(),
        max: times.last().copied(),
        parts,
        failure: runs
            .iter()
            .find_map(|run| run.as_ref().err().map(Failure::words)),
        failure_code: runs
            .iter()
            .find_map(|run| run.as_ref().err().map(Failure::code)),
        ..Row::default()
    }
}

/// The row of a case that did not run.
fn failed(case: &str, why: &Failure) -> Row {
    Row {
        case: case.to_owned(),
        failure: Some(why.words()),
        failure_code: Some(why.code()),
        ..Row::default()
    }
}

/// Puts on `row` what the process cost between the two readings.
fn spent(row: &mut Row, before: win32::process::Cost, after: win32::process::Cost) {
    row.cpu_us = Some(micros(after.cpu.saturating_sub(before.cpu)));
    row.peak_working_set_bytes = Some(after.peak_working_set);
    row.read_bytes = Some(after.read.saturating_sub(before.read));
    row.written_bytes = Some(after.written.saturating_sub(before.written));
}

/// Runs `case` once and then `times` more, and answers its row. A case that could not start, or
/// whose check failed, answers a row with no run and the reason.
pub(crate) fn run(case: &str, times: usize) -> Row {
    let runs = times.saturating_add(1);
    let before = win32::process::cost();
    let measured = match case {
        "mask-monitor-text" => cover_case(MONITOR, Page::Data, Readings::InTurn, runs),
        "mask-monitor-blank" => cover_case(MONITOR, Page::Blank, Readings::InTurn, runs),
        "mask-window-text" => cover_case(WINDOW, Page::Data, Readings::InTurn, runs),
        "mask-window-blank" => cover_case(WINDOW, Page::Blank, Readings::InTurn, runs),
        "mask-monitor-plain" => cover_case(MONITOR, Page::Plain, Readings::InTurn, runs),
        "mask-window-plain" => cover_case(WINDOW, Page::Plain, Readings::InTurn, runs),
        "mask-window-text-both" => cover_case(WINDOW, Page::Data, Readings::Together, runs),
        "mask-monitor-text-both" => cover_case(MONITOR, Page::Data, Readings::Together, runs),
        "mask-window-plain-both" => cover_case(WINDOW, Page::Plain, Readings::Together, runs),
        "look-window-text" => look_case(WINDOW, runs),
        "look-monitor-text" => look_case(MONITOR, runs),
        "read-1x-made" => read_case(1, false, runs),
        "read-1x-kept" => read_case(1, true, runs),
        "read-2x-made" => read_case(2, false, runs),
        "read-2x-kept" => read_case(2, true, runs),
        "encode-png" => encode_case(runs),
        "record-frame" => record_case(false, runs),
        "record-frame-same" => record_case(true, runs),
        // Nothing ran, so there is no cost to give.
        _ => return failed(case, &Failure::NoSuchCase(case.to_owned())),
    };
    let after = win32::process::cost();
    let mut row = match measured {
        Ok(runs) => row(case, &runs),
        Err(why) => failed(case, &why),
    };
    if let (Ok(before), Ok(after)) = (before, after) {
        spent(&mut row, before, after);
    }
    row
}

/// Microseconds as milliseconds with one decimal.
fn ms(micros: u64) -> String {
    format!("{}.{}", micros / 1000, micros % 1000 / 100)
}

/// The lines above the rows: what ran them, how to read them, the columns.
pub(crate) fn heading() -> Vec<String> {
    let build = if cfg!(debug_assertions) {
        "debug build: its times are not those of an installed Motus"
    } else {
        "release build"
    };
    let processors = std::thread::available_parallelism().map_or(0, std::num::NonZero::get);
    vec![
        format!(
            "motus {}, {build}; {} logical processors; pictures made in memory, no desktop",
            env!("CARGO_PKG_VERSION"),
            processors
        ),
        format!(
            "times in ms; first is the first run, given apart; the rest are of the later runs \
             that succeeded; under {FEW} of them: too few; the 99th needs {MANY}"
        ),
        format!(
            "{:<22}{:>6}{:>6}{:>10}{:>10}{:>10}{:>10}{:>10}{:>10}",
            "case", "runs", "ok %", "first", "p50", "p95", "p99", "min", "max"
        ),
    ]
}

/// A row as the person reads it: the case, its parts under it, and its failure when it has one.
pub(crate) fn shown(row: &Row) -> Vec<String> {
    let cell = |value: Option<u64>| {
        value.map_or_else(
            || {
                if row.ok < FEW {
                    "too few".to_owned()
                } else {
                    "-".to_owned()
                }
            },
            ms,
        )
    };
    let plain = |value: Option<u64>| value.map_or_else(|| "-".to_owned(), ms);
    let share = row
        .ok
        .saturating_mul(100)
        .checked_div(row.runs)
        .map_or_else(|| "-".to_owned(), |percent| percent.to_string());
    let mut lines = vec![format!(
        "{:<22}{:>6}{:>6}{:>10}{:>10}{:>10}{:>10}{:>10}{:>10}",
        row.case,
        row.runs,
        share,
        plain(row.first),
        cell(row.p50),
        cell(row.p95),
        cell(row.p99),
        plain(row.min),
        plain(row.max)
    )];
    for (name, p50, p95) in &row.parts {
        lines.push(format!(
            "  {:<20}{:>6}{:>6}{:>10}{:>10}{:>10}",
            name,
            "",
            "",
            "",
            cell(*p50),
            cell(*p95)
        ));
    }
    if let (Some(cpu), Some(peak), Some(read), Some(written)) = (
        row.cpu_us,
        row.peak_working_set_bytes,
        row.read_bytes,
        row.written_bytes,
    ) {
        lines.push(format!(
            "  process: cpu {} ms, peak memory {} MiB, read {} KiB, written {} KiB",
            ms(cpu),
            peak / (1024 * 1024),
            read / 1024,
            written / 1024
        ));
    }
    if let Some(why) = &row.failure {
        lines.push(format!("  failed: {why}"));
    }
    lines
}

/// Adds `row` to the file of results, with when it was measured and by which Motus.
pub(crate) fn keep(file: &Path, row: &Row, unix_ms: u64) {
    use std::io::Write;
    let parts: Vec<Value> = row
        .parts
        .iter()
        .map(|(name, p50, p95)| json!({ "name": name, "p50_us": p50, "p95_us": p95 }))
        .collect();
    let line = json!({
        "at_ms": unix_ms,
        "version": env!("CARGO_PKG_VERSION"),
        "debug": cfg!(debug_assertions),
        "case": row.case,
        "runs": row.runs,
        "ok": row.ok,
        "first_us": row.first,
        "p50_us": row.p50,
        "p95_us": row.p95,
        "p99_us": row.p99,
        "min_us": row.min,
        "max_us": row.max,
        "parts": parts,
        "failure": row.failure_code,
        "cpu_us": row.cpu_us,
        "peak_working_set_bytes": row.peak_working_set_bytes,
        "read_bytes": row.read_bytes,
        "written_bytes": row.written_bytes,
    });
    if let Ok(mut out) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(file)
    {
        let _ = writeln!(out, "{line}");
    }
}

/// The last result of each case in `text` (the content of the file of results), in the order of
/// [`CASES`]: when it was measured, by which version, whether by a debug build, and its row.
pub(crate) fn kept(text: &str) -> Vec<(u64, String, bool, Row)> {
    let count = |value: &Value| value.as_u64().and_then(|n| usize::try_from(n).ok());
    let mut last: Vec<Option<(u64, String, bool, Row)>> = vec![None; CASES.len()];
    for line in text.lines() {
        let Ok(value) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        let Some(at) = value["case"]
            .as_str()
            .and_then(|case| CASES.iter().position(|(name, _)| *name == case))
        else {
            continue;
        };
        let parts = value["parts"]
            .as_array()
            .map(|parts| {
                parts
                    .iter()
                    .filter_map(|part| {
                        Some((
                            part["name"].as_str()?.to_owned(),
                            part["p50_us"].as_u64(),
                            part["p95_us"].as_u64(),
                        ))
                    })
                    .collect()
            })
            .unwrap_or_default();
        let failure = value["failure"].as_str().map(kept_failure);
        last[at] = Some((
            value["at_ms"].as_u64().unwrap_or(0),
            value["version"].as_str().unwrap_or("?").to_owned(),
            value["debug"].as_bool().unwrap_or(false),
            Row {
                case: CASES[at].0.to_owned(),
                runs: count(&value["runs"]).unwrap_or(0),
                ok: count(&value["ok"]).unwrap_or(0),
                first: value["first_us"].as_u64(),
                p50: value["p50_us"].as_u64(),
                p95: value["p95_us"].as_u64(),
                p99: value["p99_us"].as_u64(),
                min: value["min_us"].as_u64(),
                max: value["max_us"].as_u64(),
                parts,
                failure: failure.map(|(_, words)| words.to_owned()),
                failure_code: failure.map(|(code, _)| code),
                cpu_us: value["cpu_us"].as_u64(),
                peak_working_set_bytes: value["peak_working_set_bytes"].as_u64(),
                read_bytes: value["read_bytes"].as_u64(),
                written_bytes: value["written_bytes"].as_u64(),
            },
        ));
    }
    last.into_iter().flatten().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn part(micros: u64) -> Run {
        Ok(vec![("", Duration::from_micros(micros))])
    }

    #[test]
    fn the_page_holds_its_three_data_and_no_other_line_holds_one() {
        let text = text(1080);
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 34, "(1080 - 40) / 30");
        let squeezed = |line: &str| -> String {
            line.chars()
                .filter(|c| c.is_alphanumeric())
                .flat_map(char::to_lowercase)
                .collect()
        };
        for (datum, mark) in data() {
            let with: Vec<&str> = lines
                .iter()
                .copied()
                .filter(|line| squeezed(line).contains(mark))
                .collect();
            assert_eq!(with, [datum.as_str()], "{mark}");
        }
        // A page too low for the data's lines holds fewer; one with no room holds none.
        assert_eq!(text_lines(40 + 30 * 4), 4);
        assert_eq!(text_lines(69), 0);
        assert_eq!(text_lines(0), 0);
    }

    fn text_lines(height: u32) -> usize {
        text(height).lines().count()
    }

    #[test]
    fn the_cover_is_judged_by_what_can_still_be_read() {
        let all = "aexamplecomb982247c912345d";
        assert_eq!(judge(all, 3, "abcd"), Ok(()));
        assert_eq!(judge(all, 5, ""), Ok(()));
        // One datum still readable after the cover fails the case, whatever was counted.
        let left = judge(all, 3, "x982247x").expect_err("a datum left");
        assert_eq!(left.code(), "datum_still_readable");
        let left = left.words();
        assert!(
            left.contains("datum 2") && left.contains("still readable"),
            "{left}"
        );
        // A page whose data were not read before proves nothing.
        let unread = judge("aexamplecomb982247", 3, "").expect_err("not read before");
        assert_eq!(unread.code(), "data_not_read_before");
        let unread = unread.words();
        assert!(
            unread.contains("datum 3") && unread.contains("prove nothing"),
            "{unread}"
        );
        // Fewer places than data.
        let few = judge(all, 2, "").expect_err("two places");
        assert_eq!(few.code(), "too_few_places_covered");
        assert!(few.words().contains("2 places covered"), "{few:?}");
    }

    /// The letters of the ordinary page, as [`letters`] gives them when all of it is read.
    fn plain_letters() -> String {
        PLAIN
            .concat()
            .chars()
            .filter(|c| c.is_alphanumeric())
            .flat_map(char::to_lowercase)
            .collect()
    }

    #[test]
    fn a_page_of_ordinary_text_has_nothing_covered_and_stays_readable() {
        let read = plain_letters();
        assert_eq!(judge_plain(&read, 0, &read), Ok(()));
        for (datum, mark) in data() {
            assert!(!read.contains(mark), "{datum}");
        }
        // A page whose words were not read before proves nothing.
        let unread = judge_plain("meeting", 0, &read).expect_err("not read");
        assert_eq!(unread.code(), "nothing_read");
    }

    #[test]
    fn a_cover_that_covers_ordinary_text_is_a_failure() {
        let read = plain_letters();
        let covered = judge_plain(&read, 1, &read).expect_err("one place");
        assert_eq!(covered.code(), "covered_on_a_page_without_data");
        assert_eq!(
            covered.words(),
            "1 places covered on a page of ordinary text"
        );
        let lost = judge_plain(&read, 0, "").expect_err("words gone");
        assert_eq!(lost.code(), "covered_on_a_page_without_data");
    }

    #[test]
    fn the_two_plain_cases_are_listed_and_run_by_name() {
        for case in ["mask-monitor-plain", "mask-window-plain"] {
            assert!(CASES.iter().any(|(name, _)| *name == case), "{case}");
        }
        // Whatever the text engine of this machine answers, the name is known.
        let row = run("mask-window-plain", 0);
        assert_ne!(row.failure_code, Some("no_such_case"), "{row:?}");
    }

    /// A page covered with `readings`: how many places, and the picture after.
    fn covered_with(shot: &Bgra, readings: Readings) -> (usize, Vec<u8>) {
        let mut covered = copy(shot);
        let places = crate::mask::cover_with(&mut covered, readings, None).expect("a cover");
        (places, covered.pixels)
    }

    #[test]
    fn the_two_readings_together_cover_the_same_as_in_turn() {
        let shot = page(WINDOW, Page::Data).expect("the page");
        let (in_turn, one) = covered_with(&shot, Readings::InTurn);
        let (together, other) = covered_with(&shot, Readings::Together);
        assert_eq!(in_turn, together);
        assert!(one == other, "the covered pixels differ");
    }

    #[test]
    fn a_page_of_ordinary_text_is_left_alone_by_both() {
        let shot = page(WINDOW, Page::Plain).expect("the page");
        for readings in [Readings::InTurn, Readings::Together] {
            let (places, pixels) = covered_with(&shot, readings);
            assert_eq!(places, 0, "{readings:?}");
            assert!(pixels == shot.pixels, "{readings:?}: pixels changed");
        }
    }

    #[test]
    fn a_cover_case_gives_its_parts_and_the_whole() {
        let names = [
            "cut", "enlarge", "read_1x", "read_2x", "places", "unread", "paint", "readings",
        ];
        let row = run("mask-window-blank", 1);
        assert_eq!(row.failure, None, "{row:?}");
        let parts: Vec<&str> = row.parts.iter().map(|(name, ..)| name.as_str()).collect();
        assert_eq!(parts, names);
        // The row keeps no percentile of so few runs, so the times are compared on the runs.
        let runs = cover_case(WINDOW, Page::Blank, Readings::InTurn, 2).expect("the case");
        let later = runs[1].as_ref().expect("a run");
        let of = |wanted: &str| {
            later
                .iter()
                .find(|(name, _)| *name == wanted)
                .map(|(_, time)| *time)
                .expect("the part")
        };
        assert!(of(WHOLE) >= of("readings"), "{later:?}");
        assert_eq!(super::row("x", &runs).min, Some(micros(of(WHOLE))));
    }

    #[test]
    fn the_together_cases_are_listed_and_run_by_name() {
        for case in [
            "mask-window-text-both",
            "mask-monitor-text-both",
            "mask-window-plain-both",
        ] {
            assert!(CASES.iter().any(|(name, _)| *name == case), "{case}");
            let row = run(case, 0);
            assert_ne!(row.failure_code, Some("no_such_case"), "{row:?}");
        }
    }

    #[test]
    fn the_two_look_cases_are_listed_and_give_fit_and_compare() {
        for case in ["look-window-text", "look-monitor-text"] {
            assert!(CASES.iter().any(|(name, _)| *name == case), "{case}");
            let row = run(case, 1);
            assert_eq!(row.failure, None, "{row:?}");
            let parts: Vec<&str> = row.parts.iter().map(|(name, ..)| name.as_str()).collect();
            assert_eq!(parts, ["fit", "compare"], "{case}");
        }
    }

    #[test]
    fn every_failure_has_a_code_of_lower_case_letters_and_underscores() {
        let every = [
            Failure::NoSuchCase("x".to_owned()),
            Failure::DataNotReadBefore { datum: 1 },
            Failure::DatumStillReadable {
                datum: 1,
                places: 0,
            },
            Failure::TooFewPlacesCovered { places: 1, data: 3 },
            Failure::CoveredOnBlankPage { places: 1 },
            Failure::CoveredOnPlainPage { places: 1 },
            Failure::PlainWordsLost,
            Failure::NoLineRead,
            Failure::PlainWordsNotRead,
            Failure::Stage("why".to_owned()),
        ];
        for failure in every {
            let code = failure.code();
            assert!(
                !code.is_empty() && code.chars().all(|c| c.is_ascii_lowercase() || c == '_'),
                "{code}"
            );
            // A code read back from the file is the same code.
            assert_eq!(kept_failure(code).0, code);
        }
    }

    #[test]
    fn a_failure_is_kept_as_its_code_and_never_as_its_sentence() {
        let dir = std::env::temp_dir().join(format!("motus-measure-{}", crate::desktop::new_id()));
        std::fs::create_dir_all(&dir).expect("dir");
        let file = dir.join(FILE);
        let why = Failure::DatumStillReadable {
            datum: 2,
            places: 3,
        };
        keep(&file, &failed("mask-window-text", &why), 1_000);
        let text = std::fs::read_to_string(&file).expect("the file");
        assert!(text.contains("\"datum_still_readable\""), "{text}");
        for word in ["still readable", "datum 2", "places covered"] {
            assert!(!text.contains(word), "{word}: {text}");
        }
        let back = kept(&text);
        assert_eq!(back[0].3.failure_code, Some("datum_still_readable"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_sentence_kept_by_an_older_version_is_read_as_stage_failed() {
        let back = kept(r#"{"case":"read-1x-made","failure":"no line of the page was read"}"#);
        assert_eq!(back[0].3.failure_code, Some("stage_failed"));
        assert_eq!(
            back[0].3.failure.as_deref(),
            Some("a stage of the case failed")
        );
    }

    #[test]
    fn the_process_cost_is_kept_and_read_back() {
        let dir = std::env::temp_dir().join(format!("motus-measure-{}", crate::desktop::new_id()));
        std::fs::create_dir_all(&dir).expect("dir");
        let file = dir.join(FILE);
        let before = win32::process::Cost {
            cpu: Duration::from_millis(10),
            peak_working_set: 1024,
            read: 100,
            written: 200,
        };
        let after = win32::process::Cost {
            cpu: Duration::from_millis(1_510),
            peak_working_set: 50 * 1024 * 1024,
            read: 100 + 2048,
            written: 200 + 3072,
        };
        let mut measured = row("encode-png", &[part(5)]);
        spent(&mut measured, before, after);
        assert_eq!(
            shown(&measured)[1],
            "  process: cpu 1500.0 ms, peak memory 50 MiB, read 2 KiB, written 3 KiB"
        );
        keep(&file, &measured, 1_000);
        let back = kept(&std::fs::read_to_string(&file).expect("the file"));
        assert_eq!(back[0].3, measured);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_line_without_the_cost_reads_as_unknown() {
        let back = kept(r#"{"case":"encode-png","runs":1,"ok":1}"#);
        let row = &back[0].3;
        assert_eq!((row.cpu_us, row.peak_working_set_bytes), (None, None));
        assert_eq!((row.read_bytes, row.written_bytes), (None, None));
        assert_eq!(row.failure_code, None);
        assert_eq!(shown(row).len(), 1);
    }

    #[test]
    fn a_row_gives_the_first_run_apart_and_percentiles_only_with_enough_runs() {
        // The first run and nineteen more: too few for a percentile.
        let mut runs: Vec<Run> = vec![part(9_000)];
        runs.extend((1..=19).map(|n| part(n * 1_000)));
        let few = row("encode-png", &runs);
        assert_eq!((few.runs, few.ok, few.first), (19, 19, Some(9_000)));
        assert_eq!((few.p50, few.p95, few.p99), (None, None, None));
        assert_eq!((few.min, few.max), (Some(1_000), Some(19_000)));
        // Twenty: the 50th and the 95th, and no 99th.
        runs.push(part(20_000));
        let twenty = row("encode-png", &runs);
        assert_eq!(
            (twenty.p50, twenty.p95, twenty.p99),
            (Some(10_000), Some(19_000), None)
        );
        // A hundred: the 99th too.
        runs.extend((21..=100).map(|n| part(n * 1_000)));
        let hundred = row("encode-png", &runs);
        assert_eq!(
            (hundred.p50, hundred.p95, hundred.p99),
            (Some(50_000), Some(95_000), Some(99_000))
        );
        assert!(hundred.parts.is_empty());
        assert_eq!(hundred.failure, None);
    }

    #[test]
    fn a_failed_run_is_counted_and_left_out_of_the_times_and_parts_are_given_apart() {
        let two = |engine: u64, recognize: u64| -> Run {
            Ok(vec![
                ("engine", Duration::from_micros(engine)),
                ("recognize", Duration::from_micros(recognize)),
            ])
        };
        let mut runs: Vec<Run> = vec![two(40_000, 60_000)];
        runs.extend((1..=20).map(|n| two(1_000, n * 1_000)));
        runs.push(Err(Failure::NoLineRead));
        let row = row("read-1x-made", &runs);
        assert_eq!((row.runs, row.ok, row.first), (21, 20, Some(100_000)));
        assert_eq!((row.min, row.max), (Some(2_000), Some(21_000)));
        assert_eq!(
            row.parts,
            [
                ("engine".to_owned(), Some(1_000), Some(1_000)),
                ("recognize".to_owned(), Some(10_000), Some(19_000))
            ]
        );
        assert_eq!(row.failure.as_deref(), Some("no line of the page was read"));
        assert_eq!(row.failure_code, Some("nothing_read"));
        // No run at all, and only the first.
        assert_eq!(super::row("x", &[]).runs, 0);
        let only = super::row("x", &[part(5)]);
        assert_eq!(
            (only.runs, only.ok, only.first, only.min),
            (0, 0, Some(5), None)
        );
    }

    #[test]
    fn a_case_that_does_not_exist_answers_a_row_with_the_reason_and_no_run() {
        let row = run("no-such-case", 3);
        assert_eq!((row.runs, row.ok), (0, 0));
        assert_eq!(row.failure.as_deref(), Some("no case named no-such-case"));
        assert_eq!(row.failure_code, Some("no_such_case"));
        let lines = shown(&row);
        assert_eq!(lines.len(), 2);
        assert!(lines[0].starts_with("no-such-case"), "{}", lines[0]);
        assert_eq!(lines[1], "  failed: no case named no-such-case");
    }

    #[test]
    fn a_row_is_shown_in_milliseconds_with_its_parts_under_it() {
        let row = Row {
            case: "read-1x-made".to_owned(),
            runs: 30,
            ok: 30,
            first: Some(123_456),
            p50: Some(45_678),
            p95: Some(50_049),
            p99: None,
            min: Some(40_000),
            max: Some(60_999),
            parts: vec![("engine".to_owned(), Some(5_000), Some(6_500))],
            failure: None,
            ..Row::default()
        };
        let lines = shown(&row);
        assert_eq!(lines.len(), 2);
        assert_eq!(
            lines[0].split_whitespace().collect::<Vec<_>>(),
            [
                "read-1x-made",
                "30",
                "100",
                "123.4",
                "45.6",
                "50.0",
                "-",
                "40.0",
                "60.9"
            ]
        );
        // Every column has its width, so the rows line up under the heading.
        assert_eq!(lines[0].len(), 22 + 6 + 6 + 10 * 6);
        assert_eq!(lines[0].len(), heading()[2].len());
        // A part goes under the case, its percentiles under the case's.
        assert!(lines[1].starts_with("  engine "), "{}", lines[1]);
        assert_eq!(
            lines[1].split_whitespace().collect::<Vec<_>>(),
            ["engine", "5.0", "6.5"]
        );
        assert_eq!(lines[1].len(), 22 + 6 + 6 + 10 * 3);
        assert_eq!(ms(0), "0.0");
        assert_eq!(ms(999), "0.9");
        assert_eq!(ms(1_000), "1.0");
        // Under twenty runs a percentile says so.
        let few = Row {
            ok: 19,
            runs: 19,
            ..row
        };
        assert!(shown(&few)[0].contains("too few"), "{}", shown(&few)[0]);
        assert_eq!(heading().len(), 3);
    }

    #[test]
    fn what_is_kept_is_read_back_and_the_last_of_a_case_wins() {
        let dir = std::env::temp_dir().join(format!("motus-measure-{}", crate::desktop::new_id()));
        std::fs::create_dir_all(&dir).expect("dir");
        let file = dir.join(FILE);
        let mut runs: Vec<Run> = vec![part(9_000)];
        runs.extend((1..=20).map(|n| part(n * 1_000)));
        let first = row("encode-png", &runs);
        let later = Row {
            p50: Some(7),
            ..first.clone()
        };
        let other = run("no-such-case", 1);
        keep(&file, &first, 1_000);
        keep(&file, &row("record-frame", &runs), 2_000);
        keep(&file, &later, 3_000);
        // A case this Motus does not know is not shown.
        keep(&file, &other, 4_000);
        let text = std::fs::read_to_string(&file).expect("the file");
        assert_eq!(text.lines().count(), 4);
        let back = kept(&format!("{text}not a line\n"));
        assert_eq!(back.len(), 2);
        // In the order of the cases, not of the file.
        assert_eq!(back[0].3, later);
        assert_eq!(
            (back[0].0, back[0].1.as_str()),
            (3_000, env!("CARGO_PKG_VERSION"))
        );
        assert_eq!(
            (back[1].0, back[1].3.case.as_str()),
            (2_000, "record-frame")
        );
        assert!(kept("").is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
