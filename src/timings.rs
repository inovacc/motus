//! The times of what Motus does, one JSON line per event in `timings.jsonl` beside the trail:
//! numbers and fixed words only. One thread owns the file and its roll-over; a producer hands it
//! a line and never waits.

#![allow(
    dead_code,
    reason = "its producers arrive with the units W0.3b to W0.3e"
)]

use serde_json::{Map, Value};
use std::collections::{BTreeMap, VecDeque};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, SyncSender, TrySendError};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

/// The file's name.
pub(crate) const FILE: &str = "timings.jsonl";

/// The file rolls over to `timings.jsonl.1` past this size.
pub(crate) const ROLL_AT: u64 = 20 * 1024 * 1024;

/// How many lines may wait for the writer.
const ROOM: usize = 1024;

/// The longest operation id written.
const OPERATION_MAX: usize = 64;

/// The process's one sink.
static SINK: OnceLock<Sink> = OnceLock::new();

/// The timings file beside `beside` (any file of the data folder).
pub(crate) fn beside(beside: &Path) -> PathBuf {
    beside.with_file_name(FILE)
}

/// What a line measures.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    Act,
    Call,
    Capture,
    Evidence,
    Model,
}

impl Kind {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Act => "act",
            Self::Call => "call",
            Self::Capture => "capture",
            Self::Evidence => "evidence",
            Self::Model => "model",
        }
    }
}

/// One line being built. Field names and words are `&'static str`, so no text of a person or a
/// screen can be a field.
pub(crate) struct Line {
    fields: Map<String, Value>,
}

impl Line {
    /// `tool` is a fixed word or absent: the name of one of Motus's own tools, or `"unknown"`.
    /// `operation` is the only value not fixed at compile time: it keeps only ASCII letters,
    /// digits and `-`, at most 64. `None` and an empty result leave the key out.
    pub(crate) fn new(
        kind: Kind,
        unix_ms: u64,
        operation: Option<&str>,
        tool: Option<&'static str>,
    ) -> Self {
        let mut line = Self { fields: Map::new() }
            .word("kind", kind.as_str())
            .count("at_ms", unix_ms)
            .word("version", env!("CARGO_PKG_VERSION"));
        let operation: String = operation
            .unwrap_or_default()
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || *c == '-')
            .take(OPERATION_MAX)
            .collect();
        if !operation.is_empty() {
            line = line.set("operation", Value::from(operation));
        }
        match tool {
            Some(tool) => line.word("tool", tool),
            None => line,
        }
    }

    /// A time, written in whole milliseconds under `name`.
    pub(crate) fn ms(self, name: &'static str, time: Duration) -> Self {
        self.count(name, millis(time))
    }

    /// A count, written under `name`.
    pub(crate) fn count(self, name: &'static str, n: u64) -> Self {
        self.set(name, Value::from(n))
    }

    /// A fixed word, written under `name`.
    pub(crate) fn word(self, name: &'static str, value: &'static str) -> Self {
        self.set(name, Value::from(value))
    }

    /// Every named lap under its name, then `other` and `total`, in milliseconds.
    pub(crate) fn laps<C: Clock>(mut self, laps: &Laps<C>) -> Self {
        for &(name, time) in laps.named() {
            self = self.ms(name, time);
        }
        self.ms("other", laps.other()).ms("total", laps.total())
    }

    /// The line as JSON.
    pub(crate) fn finish(self) -> Value {
        Value::Object(self.fields)
    }

    fn set(mut self, name: &'static str, value: Value) -> Self {
        self.fields.insert(name.to_owned(), value);
        self
    }
}

/// The whole milliseconds of `time`.
fn millis(time: Duration) -> u64 {
    u64::try_from(time.as_millis()).unwrap_or(u64::MAX)
}

/// A clock the laps read: time since a fixed start.
pub(crate) trait Clock {
    fn now(&self) -> Duration;
}

/// The real clock (`std::time::Instant`).
pub(crate) struct Real {
    start: Instant,
}

impl Clock for Real {
    fn now(&self) -> Duration {
        self.start.elapsed()
    }
}

/// Laps of one stopwatch. Each lap is the time since the lap before it. The clock is read in
/// whole milliseconds, so the laps as written add up to the total as written.
pub(crate) struct Laps<C: Clock = Real> {
    clock: C,
    last: Duration,
    named: Vec<(&'static str, Duration)>,
    other: Duration,
}

impl Laps<Real> {
    pub(crate) fn start() -> Self {
        Self::with(Real {
            start: Instant::now(),
        })
    }
}

impl<C: Clock> Laps<C> {
    pub(crate) fn with(clock: C) -> Self {
        let last = Duration::from_millis(millis(clock.now()));
        Self {
            clock,
            last,
            named: Vec::new(),
            other: Duration::ZERO,
        }
    }

    /// Ends a lap and names it. The same name twice adds to it.
    pub(crate) fn lap(&mut self, name: &'static str) {
        let time = self.end();
        match self.named.iter_mut().find(|(known, _)| *known == name) {
            Some((_, sum)) => *sum = sum.saturating_add(time),
            None => self.named.push((name, time)),
        }
    }

    /// Ends a lap that has no name: its time goes to `other`.
    pub(crate) fn pass(&mut self) {
        let time = self.end();
        self.other = self.other.saturating_add(time);
    }

    /// The named laps, in the order each name first appeared.
    pub(crate) fn named(&self) -> &[(&'static str, Duration)] {
        &self.named
    }

    pub(crate) fn other(&self) -> Duration {
        self.other
    }

    /// The sum of every lap, named or not, up to the last `lap` or `pass`.
    pub(crate) fn total(&self) -> Duration {
        self.named
            .iter()
            .fold(self.other, |sum, &(_, time)| sum.saturating_add(time))
    }

    /// The time of the lap that ends now.
    fn end(&mut self) -> Duration {
        let now = Duration::from_millis(millis(self.clock.now()));
        let time = now.saturating_sub(self.last);
        self.last = now;
        time
    }
}

/// The one writer of the file.
pub(crate) struct Sink {
    lines: SyncSender<Value>,
    thread: Option<std::thread::JoinHandle<()>>,
    /// Lines dropped for want of room, or that could not be written, and not yet told in a line.
    dropped: Arc<AtomicU64>,
}

impl Sink {
    /// Starts the thread `motus-timings` that owns `path`. Room for 1024 waiting lines.
    pub(crate) fn open(path: PathBuf) -> Self {
        Self::with_limits(path, ROOM, ROLL_AT, None)
    }

    /// As [`Sink::open`]; with a `hold`, the writer takes no line until that channel sends or
    /// closes (the tests fill the room this way).
    fn with_limits(path: PathBuf, room: usize, roll_at: u64, hold: Option<Receiver<()>>) -> Self {
        let (lines, waiting) = std::sync::mpsc::sync_channel::<Value>(room);
        let dropped = Arc::new(AtomicU64::new(0));
        let lost = Arc::clone(&dropped);
        let spawned = std::thread::Builder::new()
            .name("motus-timings".into())
            .spawn(move || {
                if let Some(hold) = hold {
                    let _ = hold.recv();
                }
                for line in waiting {
                    if !append(&path, roll_at, &line) {
                        lost.fetch_add(1, Ordering::Relaxed);
                    }
                }
            });
        let thread = match spawned {
            Ok(thread) => Some(thread),
            Err(e) => {
                tracing::warn!(error = %e, "no thread for the timings: none is written");
                None
            }
        };
        Self {
            lines,
            thread,
            dropped,
        }
    }

    /// Never waits: with no room the line is dropped and counted, and the next line written
    /// carries `"dropped": <count>`.
    pub(crate) fn send(&self, mut line: Value) {
        let mut told = 0;
        if let Value::Object(fields) = &mut line {
            told = self.dropped.swap(0, Ordering::Relaxed);
            if told > 0 {
                fields.insert("dropped".to_owned(), Value::from(told));
            }
        }
        if let Err(TrySendError::Full(_)) = self.lines.try_send(line) {
            self.dropped
                .fetch_add(told.saturating_add(1), Ordering::Relaxed);
        }
    }

    /// Writes what waits and ends the thread.
    pub(crate) fn close(self) {
        let Self { lines, thread, .. } = self;
        drop(lines);
        if let Some(thread) = thread {
            let _ = thread.join();
        }
    }
}

/// The file `path` rolls over to: `<path>.1`.
fn rolled(path: &Path) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(".1");
    PathBuf::from(name)
}

/// Appends `line` to `path` in one write, rolling the file over first when it is at or past
/// `roll_at`. Answers whether the line was written: a failure is not the producer's failure, and
/// the writer counts the line as dropped.
fn append(path: &Path, roll_at: u64, line: &Value) -> bool {
    if std::fs::metadata(path).is_ok_and(|m| m.len() >= roll_at) {
        let _ = std::fs::rename(path, rolled(path));
    }
    std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .and_then(|mut file| file.write_all(format!("{line}\n").as_bytes()))
        .is_ok()
}

/// Starts the process's sink once; a second call does nothing.
pub(crate) fn start(path: PathBuf) {
    SINK.get_or_init(|| Sink::open(path));
}

/// Adds a line to the tally, then sends it to the process's sink. With no sink started, only
/// the tally has it.
pub(crate) fn send(line: Value) {
    tally(&line);
    if let Some(sink) = SINK.get() {
        sink.send(line);
    }
}

/// The most operations the tally holds.
const KEPT: usize = 1024;

/// What the lines of one operation add up to, in whole milliseconds.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Sums {
    pub(crate) model_ms: u64,
    pub(crate) capture_ms: u64,
    pub(crate) act_ms: u64,
    /// The pictures taken around the acts, a part of `act_ms`.
    pub(crate) act_pictures_ms: u64,
}

impl Sums {
    /// Each sum of `self` and `more` together, never past `u64::MAX`.
    pub(crate) fn plus(self, more: Self) -> Self {
        Self {
            model_ms: self.model_ms.saturating_add(more.model_ms),
            capture_ms: self.capture_ms.saturating_add(more.capture_ms),
            act_ms: self.act_ms.saturating_add(more.act_ms),
            act_pictures_ms: self.act_pictures_ms.saturating_add(more.act_pictures_ms),
        }
    }
}

/// The sums by operation id, and the ids in the order they first arrived.
struct Tally {
    sums: BTreeMap<String, Sums>,
    arrived: VecDeque<String>,
}

impl Tally {
    const fn new() -> Self {
        Self {
            sums: BTreeMap::new(),
            arrived: VecDeque::new(),
        }
    }

    /// Adds `more` to `operation`; a new id drops the oldest one when [`KEPT`] are held.
    fn add(&mut self, operation: &str, more: Sums) {
        if let Some(sums) = self.sums.get_mut(operation) {
            *sums = sums.plus(more);
            return;
        }
        if self.arrived.len() >= KEPT
            && let Some(oldest) = self.arrived.pop_front()
        {
            self.sums.remove(&oldest);
        }
        self.arrived.push_back(operation.to_owned());
        self.sums.insert(operation.to_owned(), more);
    }

    fn take(&mut self, operation: &str) -> Sums {
        let Some(sums) = self.sums.remove(operation) else {
            return Sums::default();
        };
        self.arrived.retain(|id| id != operation);
        sums
    }
}

/// The process's one tally.
static TALLY: Mutex<Tally> = Mutex::new(Tally::new());

/// Adds to the tally what `line` adds.
fn tally(line: &Value) {
    if let Some((operation, sums)) = added(line) {
        TALLY
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .add(operation, sums);
    }
}

/// The operation `line` adds to and what it adds: a `model`, `capture` or `act` line with an
/// operation and a `total`.
fn added(line: &Value) -> Option<(&str, Sums)> {
    let operation = line["operation"].as_str().filter(|id| !id.is_empty())?;
    let total = line["total"].as_u64()?;
    let mut sums = Sums::default();
    let operation = match line["kind"].as_str()? {
        "model" => {
            sums.model_ms = total;
            asked_by(operation)
        }
        "capture" => {
            sums.capture_ms = total;
            operation
        }
        "act" => {
            sums.act_ms = total;
            let before = line["before"].as_u64().unwrap_or(0);
            sums.act_pictures_ms = before.saturating_add(line["after"].as_u64().unwrap_or(0));
            operation
        }
        _ => return None,
    };
    Some((operation, sums))
}

/// The id a model request's id was made from: `<id>-<n>`, `<id>-partial` or
/// `<id>-vision-<own>`. Any other id is its own.
pub(crate) fn asked_by(request: &str) -> &str {
    if let Some((of, _)) = request.split_once("-vision-") {
        return of;
    }
    match request.rsplit_once('-') {
        Some((of, end))
            if end == "partial"
                || (!end.is_empty() && end.bytes().all(|b| b.is_ascii_digit())) =>
        {
            of
        }
        _ => request,
    }
}

/// What the lines of `operation` added up to; the tally holds it no longer.
pub(crate) fn taken(operation: &str) -> Sums {
    TALLY
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .take(operation)
}

/// The lines of `path` and of its rolled file (`<path>.1` first, then `path`) whose `at_ms` is at
/// least `since_ms`, in the order written, and how many lines could not be read as JSON objects
/// that hold an `at_ms`.
pub(crate) fn read(path: &Path, since_ms: u64) -> (Vec<Value>, usize) {
    let mut lines = Vec::new();
    let mut unreadable = 0_usize;
    for file in [rolled(path), path.to_path_buf()] {
        let Ok(bytes) = std::fs::read(file) else {
            continue;
        };
        // Bytes, not text: one line that is not UTF-8 does not lose the others.
        for line in bytes.split(|b| *b == b'\n') {
            if line.is_empty() {
                continue;
            }
            match serde_json::from_slice::<Value>(line) {
                Ok(value) if value.is_object() => match value["at_ms"].as_u64() {
                    Some(at) if at >= since_ms => lines.push(value),
                    Some(_) => {}
                    None => unreadable = unreadable.saturating_add(1),
                },
                _ => unreadable = unreadable.saturating_add(1),
            }
        }
    }
    (lines, unreadable)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::cell::Cell;
    use std::rc::Rc;

    fn scratch() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("motus-timings-{}", crate::desktop::new_id()));
        std::fs::create_dir_all(&dir).expect("dir");
        dir
    }

    fn numbered(n: u64) -> Value {
        Line::new(Kind::Act, n, None, None).finish()
    }

    fn times(lines: &[Value]) -> Vec<u64> {
        lines.iter().filter_map(|l| l["at_ms"].as_u64()).collect()
    }

    /// A clock the test sets.
    struct Set(Rc<Cell<Duration>>);

    impl Clock for Set {
        fn now(&self) -> Duration {
            self.0.get()
        }
    }

    fn timed(kind: Kind, operation: &str, total: u64) -> Value {
        Line::new(kind, 1, Some(operation), None)
            .count("total", total)
            .finish()
    }

    #[test]
    fn a_model_a_capture_and_an_act_line_add_to_their_sums() {
        let id = "tally-three";
        // A model request's id is the operation's with its own end.
        tally(&timed(Kind::Model, "tally-three-1", 600));
        tally(&timed(Kind::Model, "tally-three-partial", 60));
        tally(&timed(Kind::Model, "tally-three-vision-ab12", 6));
        tally(&timed(Kind::Capture, id, 90));
        let act = Line::new(Kind::Act, 1, Some(id), None)
            .count("before", 40)
            .count("after", 5)
            .count("total", 150)
            .finish();
        tally(&act);
        assert_eq!(
            taken(id),
            Sums {
                model_ms: 666,
                capture_ms: 90,
                act_ms: 150,
                act_pictures_ms: 45,
            }
        );
        assert_eq!(taken(id), Sums::default());
    }

    #[test]
    fn a_call_an_evidence_and_a_line_without_operation_add_nothing() {
        let id = "tally-nothing";
        for line in [
            timed(Kind::Call, id, 10),
            timed(Kind::Evidence, id, 10),
            Line::new(Kind::Model, 1, None, None)
                .count("total", 10)
                .finish(),
            json!({ "kind": "model", "operation": "", "total": 10 }),
            json!({ "kind": "model", "operation": id, "total": "10" }),
            json!({ "kind": "model", "operation": id }),
        ] {
            assert_eq!(added(&line), None, "{line}");
            tally(&line);
        }
        assert_eq!(taken(id), Sums::default());
    }

    #[test]
    fn the_tally_keeps_a_bounded_number_of_operations() {
        // A tally of its own: filling the process's one would drop what other tests put there.
        let mut held = Tally::new();
        let one = Sums {
            model_ms: 1,
            ..Sums::default()
        };
        for n in 0..=KEPT {
            held.add(&format!("bounded{n}"), one);
        }
        assert_eq!(held.sums.len(), KEPT);
        assert_eq!(held.arrived.len(), KEPT);
        assert_eq!(held.take("bounded0"), Sums::default());
        assert_eq!(held.take(&format!("bounded{KEPT}")), one);
        assert_eq!(held.arrived.len(), KEPT - 1);
    }

    #[test]
    fn sums_saturate() {
        let id = "tally-most";
        tally(&timed(Kind::Model, id, u64::MAX));
        tally(&timed(Kind::Model, id, u64::MAX));
        assert_eq!(taken(id).model_ms, u64::MAX);
    }

    #[test]
    fn the_tally_counts_with_no_sink_started() {
        // This test starts no sink. Another test of the process may have: the tally counts
        // either way.
        send(timed(Kind::Model, "tally-unsunk", 12));
        assert_eq!(taken("tally-unsunk").model_ms, 12);
    }

    #[test]
    fn a_full_sink_drops_and_the_next_line_says_how_many() {
        let dir = scratch();
        let path = beside(&dir.join("audit.jsonl"));
        assert_eq!(path, dir.join(FILE));
        let (release, hold) = std::sync::mpsc::channel::<()>();
        let sink = Sink::with_limits(path.clone(), 2, ROLL_AT, Some(hold));
        for n in 1..=4 {
            sink.send(numbered(n));
        }
        drop(release);
        let deadline = Instant::now() + Duration::from_secs(10);
        while read(&path, 0).0.len() < 2 {
            assert!(Instant::now() < deadline, "the two lines were not written");
            std::thread::sleep(Duration::from_millis(5));
        }
        sink.send(numbered(5));
        sink.send(numbered(6));
        sink.close();
        let (lines, unreadable) = read(&path, 0);
        assert_eq!(unreadable, 0);
        assert_eq!(times(&lines), [1, 2, 5, 6]);
        assert!(lines[0].get("dropped").is_none());
        assert!(lines[1].get("dropped").is_none());
        assert_eq!(lines[2]["dropped"], 2);
        assert!(lines[3].get("dropped").is_none());
        std::fs::remove_dir_all(&dir).expect("remove");
    }

    #[test]
    fn a_roll_over_in_a_burst_loses_no_line_and_splits_none() {
        let dir = scratch();
        let path = dir.join(FILE);
        let sink = Sink::with_limits(path.clone(), ROOM, 2_000, None);
        for n in 1..=200 {
            sink.send(numbered(n));
        }
        sink.close();
        assert!(rolled(&path).exists());
        for file in [rolled(&path), path.clone()] {
            let text = std::fs::read_to_string(file).expect("read");
            assert!(text.ends_with('\n'));
        }
        let (lines, unreadable) = read(&path, 0);
        assert_eq!(unreadable, 0);
        let at = times(&lines);
        assert_eq!(at.len(), lines.len());
        let first = at.first().copied().expect("a line");
        assert_eq!(at, (first..=200).collect::<Vec<u64>>());
        std::fs::remove_dir_all(&dir).expect("remove");
    }

    #[test]
    fn laps_sum_to_the_total_and_unnamed_time_is_other() {
        let time = Rc::new(Cell::new(Duration::from_millis(100)));
        let mut laps = Laps::with(Set(Rc::clone(&time)));
        time.set(Duration::from_millis(105));
        laps.lap("a");
        time.set(Duration::from_millis(112));
        laps.pass();
        time.set(Duration::from_millis(115));
        laps.lap("b");
        let ms = Duration::from_millis;
        assert_eq!(laps.named(), [("a", ms(5)), ("b", ms(3))]);
        assert_eq!(laps.other(), ms(7));
        assert_eq!(laps.total(), ms(15));
        time.set(ms(117));
        laps.lap("a");
        assert_eq!(laps.named(), [("a", ms(7)), ("b", ms(3))]);
        assert_eq!(laps.total(), ms(17));
        let line = Line::new(Kind::Act, 1, None, None).laps(&laps).finish();
        assert_eq!(line["a"], 7);
        assert_eq!(line["b"], 3);
        assert_eq!(line["other"], 7);
        assert_eq!(line["total"], 17);

        // Parts of a millisecond are not lost between laps.
        time.set(Duration::ZERO);
        let mut fine = Laps::with(Set(Rc::clone(&time)));
        time.set(Duration::from_micros(1_600));
        fine.lap("x");
        time.set(Duration::from_micros(3_200));
        fine.lap("y");
        assert_eq!(fine.named(), [("x", ms(1)), ("y", ms(2))]);
        assert_eq!(fine.total(), ms(3));
    }

    #[test]
    fn a_line_holds_numbers_and_fixed_words_only() {
        let line = Line::new(Kind::Call, 42, Some("ab 1\"-x'é\n"), Some("screen_text"))
            .ms("took", Duration::from_micros(2_500))
            .count("bytes", 7)
            .word("outcome", "ok")
            .finish();
        // The keys' order is serde_json's; what is checked is that there is nothing else.
        assert_eq!(
            line,
            json!({
                "kind": "call",
                "at_ms": 42,
                "version": env!("CARGO_PKG_VERSION"),
                "operation": "ab1-x",
                "tool": "screen_text",
                "took": 2,
                "bytes": 7,
                "outcome": "ok",
            })
        );
        let bare = Line::new(Kind::Model, 1, Some(" \"' "), None).finish();
        assert!(bare.get("operation").is_none());
        assert!(bare.get("tool").is_none());
        let long = "a".repeat(200);
        let cut = Line::new(Kind::Evidence, 1, Some(&long), None).finish();
        assert_eq!(cut["operation"], "a".repeat(OPERATION_MAX));
        assert_eq!(
            [
                Kind::Act,
                Kind::Call,
                Kind::Capture,
                Kind::Evidence,
                Kind::Model
            ]
            .map(Kind::as_str),
            ["act", "call", "capture", "evidence", "model"]
        );
    }

    #[test]
    fn a_line_that_cannot_be_written_is_counted_and_told_by_the_next_one() {
        let dir = scratch();
        let path = dir.join(FILE);
        // A folder where the file should be: the writer cannot open it.
        std::fs::create_dir(&path).expect("dir");
        let sink = Sink::with_limits(path.clone(), ROOM, ROLL_AT, None);
        for n in 1..=3 {
            sink.send(numbered(n));
        }
        let deadline = Instant::now() + Duration::from_secs(10);
        while sink.dropped.load(Ordering::Relaxed) < 3 {
            assert!(
                Instant::now() < deadline,
                "the three failures were not counted"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
        std::fs::remove_dir(&path).expect("remove the folder");
        sink.send(numbered(4));
        sink.close();
        let (lines, unreadable) = read(&path, 0);
        assert_eq!(unreadable, 0);
        assert_eq!(times(&lines), [4]);
        assert_eq!(lines[0]["dropped"], 3);
        std::fs::remove_dir_all(&dir).expect("remove");
    }

    #[test]
    fn read_counts_what_is_not_a_line_and_leaves_out_what_is_older() {
        let dir = scratch();
        let path = dir.join(FILE);
        assert_eq!(read(&path, 0), (Vec::new(), 0));
        std::fs::write(&path, "{\"at_ms\":10}\ngarbage\n{\"at_ms\":1}\n{\"x\":1}\n")
            .expect("write");
        let (lines, unreadable) = read(&path, 5);
        assert_eq!(times(&lines), [10]);
        assert_eq!(unreadable, 2);
        std::fs::write(rolled(&path), "{\"at_ms\":6}\n[1]\n").expect("write");
        let (lines, unreadable) = read(&path, 5);
        assert_eq!(times(&lines), [6, 10]);
        assert_eq!(unreadable, 3);
        std::fs::remove_dir_all(&dir).expect("remove");
    }
}
