//! Summaries of what Motus already records (performance mission, W0.1): per tool, how many calls
//! the call log holds, the share that ended `ok` and how long those took; and for objectives, how
//! they ended, how long they took and what the model's part was. Numbers, tool names and codes
//! only: nothing a person typed and nothing a screen showed.

use serde_json::Value;
use std::collections::BTreeMap;

/// With fewer values than this, no percentile is given.
pub(crate) const FEW: usize = 20;
/// The 99th percentile is given only from this many values.
pub(crate) const MANY: usize = 100;

/// Whether a call's code says it did what was asked: `ok`, a window that closed, and for an
/// objective `done` or `answered`. Every other code is a refusal, a stop or a failure.
fn succeeded(code: &str) -> bool {
    crate::agent::worked(code) || matches!(code, "done" | "answered")
}

/// The nearest-rank percentile `p` (1 to 100) of `sorted`, which is ascending: the smallest value
/// with at least `p` percent of the values at or below it. `None` when there is no value.
pub(crate) fn percentile(sorted: &[u64], p: usize) -> Option<u64> {
    let rank = p.checked_mul(sorted.len())?.div_ceil(100).max(1);
    sorted.get(rank.checked_sub(1)?).copied()
}

/// One percentile as a table cell: the value, `too few` under [`FEW`] values, and `-` for the
/// 99th under [`MANY`].
fn cell(sorted: &[u64], p: usize) -> String {
    if sorted.len() < FEW {
        return "too few".to_owned();
    }
    if p >= 99 && sorted.len() < MANY {
        return "-".to_owned();
    }
    percentile(sorted, p).map_or_else(|| "-".to_owned(), |value| value.to_string())
}

/// An instant as the person reads it, in UTC: `2026-12-30 15:20Z`.
pub(crate) fn when(unix_ms: u64) -> String {
    let secs = unix_ms / 1000;
    let days = i64::try_from(secs / 86_400).unwrap_or(0);
    let (year, month, day) = crate::acquisition::civil_from_days(days);
    format!(
        "{year:04}-{month:02}-{day:02} {:02}:{:02}Z",
        (secs / 3600) % 24,
        (secs / 60) % 60
    )
}

/// The earliest and the latest of the instants seen so far, with `at` counted.
fn span(first: &mut Option<u64>, last: &mut Option<u64>, at: u64) {
    *first = Some(first.map_or(at, |first| first.min(at)));
    *last = Some(last.map_or(at, |last| last.max(at)));
}

/// What the call log holds, per tool.
#[derive(Debug, Default)]
pub(crate) struct Calls {
    read: usize,
    unreadable: usize,
    first_ms: Option<u64>,
    last_ms: Option<u64>,
    tools: BTreeMap<String, Tool>,
}

/// One tool's calls: how many, and the time of each that succeeded.
#[derive(Debug, Default)]
struct Tool {
    calls: usize,
    ok_ms: Vec<u64>,
}

impl Calls {
    /// Counts the calls of `text` (the content of a calls file) made at or after `since_ms`, of
    /// `caller` only when one is named. A line that is not a call is counted as not readable.
    pub(crate) fn add(&mut self, text: &str, caller: Option<&str>, since_ms: u64) {
        for line in text.lines().filter(|line| !line.trim().is_empty()) {
            let call = serde_json::from_str::<Value>(line).unwrap_or(Value::Null);
            let (Some(tool), Some(at)) = (call["tool"].as_str(), call["at_ms"].as_u64()) else {
                self.unreadable = self.unreadable.saturating_add(1);
                continue;
            };
            if at < since_ms || caller.is_some_and(|who| call["caller"] != who) {
                continue;
            }
            self.read = self.read.saturating_add(1);
            span(&mut self.first_ms, &mut self.last_ms, at);
            // The file may have been written by anything: the name is cut as a logged one is.
            let tool = self.tools.entry(crate::calls::tool_name(tool)).or_default();
            tool.calls = tool.calls.saturating_add(1);
            if call["code"].as_str().is_some_and(succeeded)
                && let Some(ms) = call["ms"].as_u64()
            {
                tool.ok_ms.push(ms);
            }
        }
    }

    /// The summary as the person reads it; `files` names what was read. The direct tools come
    /// first, most called first; the objective tools (`motus_…`) after them, since one of those is
    /// many calls and the model's time.
    pub(crate) fn lines(self, files: &[String]) -> Vec<String> {
        let (Some(first), Some(last)) = (self.first_ms, self.last_ms) else {
            return vec![format!(
                "no call in the period ({} lines not readable; read: {})",
                self.unreadable,
                files.join(", ")
            )];
        };
        let mut out = vec![
            format!(
                "{} calls from {} to {} ({} lines not readable; read: {})",
                self.read,
                when(first),
                when(last),
                self.unreadable,
                files.join(", ")
            ),
            format!(
                "ok is ok, closed, done or answered; times are of those calls, in ms; under {FEW} of them: too few; the 99th needs {MANY}"
            ),
            format!(
                "{:<30} {:>7} {:>5} {:>9} {:>9} {:>9}",
                "tool", "calls", "ok %", "p50", "p95", "p99"
            ),
        ];
        let mut rows: Vec<(String, Tool)> = self.tools.into_iter().collect();
        rows.sort_by(|a, b| {
            (a.0.starts_with("motus_"), b.1.calls, &a.0).cmp(&(
                b.0.starts_with("motus_"),
                a.1.calls,
                &b.0,
            ))
        });
        for (name, mut tool) in rows {
            tool.ok_ms.sort_unstable();
            let ok_percent = tool
                .ok_ms
                .len()
                .saturating_mul(100)
                .checked_div(tool.calls)
                .unwrap_or(0);
            out.push(format!(
                "{name:<30} {:>7} {ok_percent:>5} {:>9} {:>9} {:>9}",
                tool.calls,
                cell(&tool.ok_ms, 50),
                cell(&tool.ok_ms, 95),
                cell(&tool.ok_ms, 99)
            ));
        }
        out
    }
}

/// What the operation store holds of the objectives: how they ended and their numbers.
#[derive(Debug, Default)]
pub(crate) struct Operations {
    total: usize,
    first_ms: Option<u64>,
    last_ms: Option<u64>,
    ended: BTreeMap<String, usize>,
    without: usize,
    time_ms: Vec<u64>,
    model_percent: Vec<u64>,
    model_calls: Vec<u64>,
    tokens_in: Vec<u64>,
    tokens_out: Vec<u64>,
}

impl Operations {
    /// Counts one operation: how it ended, and its numbers when its report keeps them (one that
    /// is still running, or that an older Motus wrote, keeps none).
    pub(crate) fn add(&mut self, state: &str, code: Option<&str>, created_ms: u64, report: &Value) {
        self.total = self.total.saturating_add(1);
        span(&mut self.first_ms, &mut self.last_ms, created_ms);
        let ended = code.map_or_else(|| state.to_owned(), |code| format!("{state} ({code})"));
        let count = self.ended.entry(ended).or_default();
        *count = count.saturating_add(1);
        let Some(elapsed) = report["elapsed_ms"].as_u64() else {
            self.without = self.without.saturating_add(1);
            return;
        };
        self.time_ms.push(elapsed);
        for (list, value) in [
            (&mut self.model_percent, &report["numbers"]["model_percent"]),
            (&mut self.model_calls, &report["usage"]["model_calls"]),
            (&mut self.tokens_in, &report["usage"]["input_tokens"]),
            (&mut self.tokens_out, &report["usage"]["output_tokens"]),
        ] {
            if let Some(value) = value.as_u64() {
                list.push(value);
            }
        }
    }

    /// The summary as the person reads it.
    pub(crate) fn lines(mut self) -> Vec<String> {
        let (Some(first), Some(last)) = (self.first_ms, self.last_ms) else {
            return vec!["no operation in the period".to_owned()];
        };
        let mut out = vec![
            format!(
                "{} operations begun from {} to {}",
                self.total,
                when(first),
                when(last)
            ),
            "how they ended:".to_owned(),
        ];
        let mut ended: Vec<(String, usize)> = self.ended.into_iter().collect();
        ended.sort_by(|a, b| (b.1, &a.0).cmp(&(a.1, &b.0)));
        for (how, count) in ended {
            out.push(format!("  {how:<40} {count:>7}"));
        }
        out.push(format!(
            "numbers of the {} whose report keeps them ({} keep none); under {FEW}: too few",
            self.time_ms.len(),
            self.without
        ));
        out.push(format!(
            "  {:<20} {:>7} {:>10} {:>10}",
            "", "n", "p50", "p95"
        ));
        for (name, list) in [
            ("time ms", &mut self.time_ms),
            ("model share %", &mut self.model_percent),
            ("model calls", &mut self.model_calls),
            ("tokens in", &mut self.tokens_in),
            ("tokens out", &mut self.tokens_out),
        ] {
            list.sort_unstable();
            out.push(format!(
                "  {name:<20} {:>7} {:>10} {:>10}",
                list.len(),
                cell(list, 50),
                cell(list, 95)
            ));
        }
        out
    }
}

/// The keys of a timings line that are not measures.
const WORDS: [&str; 7] = [
    "at_ms",
    "kind",
    "tool",
    "version",
    "operation",
    "ended",
    "total",
];

/// The keys of a timings line that are counts, never added to a time.
const COUNTS: [&str; 11] = [
    "pixels",
    "pictures",
    "busy",
    "backlog",
    "bytes_out",
    "bytes_in",
    "status",
    "input_tokens",
    "output_tokens",
    "cached_tokens",
    "dropped",
];

/// The order the stages are shown in; other times follow by name, and `other` is last.
const ORDER: [&str; 20] = [
    "queue",
    "gate",
    "checks",
    "intent",
    "border",
    "marks",
    "recorder_start",
    "before",
    "act",
    "after",
    "hand_over",
    "capture",
    "mask",
    "encode",
    "write",
    "clip_close",
    "body",
    "headers",
    "waited",
    "gesture",
];

/// Whether the time `key` of a line of `kind` lies outside, or inside another time, and so is no
/// part of the sum to `total`.
fn outside_sum(kind: &str, key: &str) -> bool {
    matches!(key, "waited" | "gesture") || (kind == "model" && matches!(key, "headers" | "body"))
}

/// Where a time key stands among the stage rows.
fn rank(key: &str) -> usize {
    if key == "other" {
        return ORDER.len() + 1;
    }
    ORDER
        .iter()
        .position(|known| *known == key)
        .unwrap_or(ORDER.len())
}

/// What the timings file holds, per kind and, for calls, captures and acts, per tool.
#[derive(Debug, Default)]
pub(crate) struct Phases {
    read: usize,
    unreadable: usize,
    dropped: u64,
    first_ms: Option<u64>,
    last_ms: Option<u64>,
    groups: BTreeMap<String, Group>,
}

/// The lines of one kind, or of one tool of a kind.
#[derive(Debug, Default)]
struct Group {
    kind: String,
    lines: usize,
    total: Vec<u64>,
    times: BTreeMap<String, Vec<u64>>,
    counts: BTreeMap<String, Vec<u64>>,
    /// Lines whose stages do not add up to their `total`.
    unsummed: usize,
}

impl Phases {
    /// Counts one line of the timings file. One without a `kind` or an `at_ms` is counted as not
    /// readable; a value that is not a whole number is left out.
    pub(crate) fn add(&mut self, line: &Value) {
        let (Some(fields), Some(kind), Some(at)) = (
            line.as_object(),
            line["kind"].as_str(),
            line["at_ms"].as_u64(),
        ) else {
            self.unreadable = self.unreadable.saturating_add(1);
            return;
        };
        self.read = self.read.saturating_add(1);
        span(&mut self.first_ms, &mut self.last_ms, at);
        self.dropped = self
            .dropped
            .saturating_add(line["dropped"].as_u64().unwrap_or(0));
        // The file may have been written by anything: the words are cut as a logged tool is.
        let mut name = crate::calls::tool_name(kind);
        if matches!(kind, "act" | "call" | "capture")
            && let Some(tool) = line["tool"].as_str()
        {
            name = format!("{name} {}", crate::calls::tool_name(tool));
        }
        let group = self.groups.entry(name).or_default();
        group.kind = kind.to_owned();
        group.lines = group.lines.saturating_add(1);
        let total = line["total"].as_u64();
        if let Some(total) = total {
            group.total.push(total);
        }
        let mut sum = Some(0_u64);
        for (key, value) in fields {
            let Some(value) = value.as_u64() else {
                continue;
            };
            let key = key.as_str();
            if WORDS.contains(&key) {
                continue;
            }
            if COUNTS.contains(&key) {
                group.counts.entry(key.to_owned()).or_default().push(value);
                continue;
            }
            group.times.entry(key.to_owned()).or_default().push(value);
            if !outside_sum(kind, key) {
                sum = sum.and_then(|sum| sum.checked_add(value));
            }
        }
        if kind != "model" && line["other"].is_u64() && total.is_some() && sum != total {
            group.unsummed = group.unsummed.saturating_add(1);
        }
    }

    /// The table as the person reads it; `unreadable` counts the lines of the file that were not
    /// JSON lines. The groups with the most lines come first.
    pub(crate) fn lines(self, unreadable: usize) -> Vec<String> {
        let (Some(first), Some(last)) = (self.first_ms, self.last_ms) else {
            return vec!["no timing line in the period".to_owned()];
        };
        let mut out = vec![
            format!(
                "{} lines from {} to {} ({} lines not readable; {} lines dropped)",
                self.read,
                when(first),
                when(last),
                self.unreadable.saturating_add(unreadable),
                self.dropped
            ),
            format!(
                "times in ms; under {FEW} lines: too few; share is the stage's part of the group's \
                 summed total"
            ),
            format!(
                "{:<30} {:>7} {:>9} {:>9} {:>5}",
                "kind and stage", "lines", "p50", "p95", "share"
            ),
        ];
        let mut groups: Vec<(String, Group)> = self.groups.into_iter().collect();
        groups.sort_by(|a, b| (b.1.lines, &a.0).cmp(&(a.1.lines, &b.0)));
        for (name, group) in groups {
            group.rows(&name, &mut out);
        }
        out
    }
}

impl Group {
    /// The group's row, one row per time key, one per count key, and the lines that do not add up.
    fn rows(mut self, name: &str, out: &mut Vec<String>) {
        self.total.sort_unstable();
        let whole = self.total.iter().fold(0_u64, |a, &b| a.saturating_add(b));
        out.push(format!(
            "{name:<30} {:>7} {:>9} {:>9}",
            self.lines,
            cell(&self.total, 50),
            cell(&self.total, 95)
        ));
        let mut times: Vec<(String, Vec<u64>)> = self.times.into_iter().collect();
        times.sort_by(|a, b| (rank(&a.0), &a.0).cmp(&(rank(&b.0), &b.0)));
        for (key, mut values) in times {
            values.sort_unstable();
            let share = if outside_sum(&self.kind, &key) {
                "-".to_owned()
            } else {
                values
                    .iter()
                    .fold(0_u64, |a, &b| a.saturating_add(b))
                    .saturating_mul(100)
                    .checked_div(whole)
                    .unwrap_or(0)
                    .to_string()
            };
            out.push(row(&crate::calls::tool_name(&key), &values, &share));
        }
        for (key, mut values) in self.counts {
            values.sort_unstable();
            out.push(row(&format!("{key} (count)"), &values, "-"));
        }
        if self.unsummed > 0 {
            out.push(format!(
                "  lines whose stages do not add up: {}",
                self.unsummed
            ));
        }
    }
}

/// One stage or count row, under its group's row. `values` is ascending.
fn row(name: &str, values: &[u64], share: &str) -> String {
    format!(
        "  {name:<28} {:>7} {:>9} {:>9} {share:>5}",
        values.len(),
        cell(values, 50),
        cell(values, 95)
    )
}

/// The timings lines of one operation as text, placed by the step they belong to.
#[derive(Debug, Default)]
pub(crate) struct StepTimes {
    /// For each step, in the steps' order, its lines in the order of their time.
    pub(crate) under: Vec<Vec<String>>,
    /// The lines of the operation later than its last step.
    pub(crate) after: Vec<String>,
}

/// Places the timings lines of `operation` under its steps. A call, capture or model line of the
/// operation goes under the first step at or after it; an act or evidence line goes under the step
/// that keeps its id as `act`. With no step there is nothing to place. A model line carries its
/// request's id, which is made from the operation's ([`of_operation`]).
pub(crate) fn step_times(operation: &Value, lines: &[Value]) -> StepTimes {
    let steps = operation["steps"].as_array().map_or(&[][..], Vec::as_slice);
    let mut placed = StepTimes {
        under: vec![Vec::new(); steps.len()],
        after: Vec::new(),
    };
    if steps.is_empty() {
        return placed;
    }
    let id = operation["operation_id"].as_str();
    let mut timed: Vec<(u64, &Value)> = lines
        .iter()
        .filter_map(|line| Some((line["at_ms"].as_u64()?, line)))
        .collect();
    timed.sort_by_key(|&(at, _)| at);
    for (at, line) in timed {
        let (Some(kind), Some(of)) = (line["kind"].as_str(), line["operation"].as_str()) else {
            continue;
        };
        let step = match kind {
            "call" | "capture" | "model" if id.is_some_and(|id| of_operation(kind, of, id)) => {
                steps
                    .iter()
                    .position(|step| step["at_ms"].as_u64().is_some_and(|end| end >= at))
            }
            "act" | "evidence" => {
                let by_id = steps
                    .iter()
                    .position(|step| step["step"]["act"].as_str() == Some(of));
                if by_id.is_none() {
                    continue;
                }
                by_id
            }
            _ => continue,
        };
        let text = time_line(kind, line);
        match step.and_then(|step| placed.under.get_mut(step)) {
            Some(under) => under.push(text),
            None => placed.after.push(text),
        }
    }
    placed
}

/// Whether a line of `kind` written under `of` is the operation `id`'s. A call or capture line
/// carries the id itself; a model line the id of a request made from it, or from
/// `motus-exec-<id>`.
fn of_operation(kind: &str, of: &str, id: &str) -> bool {
    if kind != "model" {
        return of == id;
    }
    let asked = crate::timings::asked_by(of);
    asked == id || asked.strip_prefix("motus-exec-") == Some(id)
}

/// One timings line of a known `kind` as the person reads it: known stages and counts only.
fn time_line(kind: &str, line: &Value) -> String {
    let number = |key: &str| line[key].as_u64();
    let named = |key: &str| number(key).map_or_else(String::new, |n| format!(" {key} {n}"));
    let total = number("total").map_or_else(|| "-".to_owned(), |ms| ms.to_string());
    let tool = line["tool"]
        .as_str()
        .filter(|_| kind == "call")
        .map_or_else(String::new, |tool| {
            format!(" {}", crate::calls::tool_name(tool))
        });
    let mut out = format!("{kind}{tool}: {total} ms");
    if kind == "model" {
        out.push_str(&named("headers"));
        out.push_str(&named("body"));
        if let (Some(input), Some(output)) = (number("input_tokens"), number("output_tokens")) {
            out.push_str(&format!(", {input} + {output} tokens"));
        }
        if let Some(word) = line["ended"].as_str().filter(|word| *word != "ok") {
            out.push_str(&format!(", ended {}", crate::calls::tool_name(word)));
        }
        return out;
    }
    if kind == "evidence"
        && let Some(waited) = number("waited")
    {
        out.push_str(&format!(" after waiting {waited} ms"));
    }
    for stage in ORDER.into_iter().chain(["other"]) {
        if !outside_sum(kind, stage) {
            out.push_str(&named(stage));
        }
    }
    let beside: &[&str] = match kind {
        "capture" => &["pixels"],
        "act" => &["gesture", "backlog"],
        "evidence" => &["pictures"],
        _ => &[],
    };
    for key in beside {
        out.push_str(&named(key));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// Ids of the shapes the program writes: 32 lower-case hex digits.
    const ID: &str = "0123456789abcdef0123456789abcdef";
    const OTHER: &str = "fedcba9876543210fedcba9876543210";
    const OWN: &str = "00112233445566778899aabbccddeeff";

    #[test]
    fn a_model_line_of_the_loop_belongs_to_its_operation() {
        for end in ["1", "12", "partial"] {
            let of = format!("motus-exec-{ID}-{end}");
            assert!(of_operation("model", &of, ID), "{of}");
        }
    }

    #[test]
    fn a_picture_question_belongs_to_its_operation() {
        let whole = format!("{ID}-vision-{OWN}");
        // As `Line::new` cuts it.
        let cut: String = whole.chars().take(64).collect();
        assert!(cut.len() < whole.len());
        assert!(of_operation("model", &whole, ID));
        assert!(of_operation("model", &cut, ID));
    }

    #[test]
    fn a_model_line_of_another_operation_is_not_taken() {
        for of in [
            format!("motus-exec-{OTHER}-1"),
            format!("{OTHER}-vision-{OWN}"),
            format!("motus-exec-{ID}ab-1"),
        ] {
            assert!(!of_operation("model", &of, ID), "{of}");
        }
    }

    #[test]
    fn a_call_and_a_capture_line_keep_the_bare_id() {
        for kind in ["call", "capture"] {
            assert!(of_operation(kind, ID, ID), "{kind}");
            assert!(
                !of_operation(kind, &format!("motus-exec-{ID}"), ID),
                "{kind}"
            );
        }
    }

    #[test]
    fn a_percentile_is_the_nearest_rank_computed_by_hand() {
        let ten: Vec<u64> = (1..=10).collect();
        // rank = ceil(p * 10 / 100): 5, 10, 10, 1.
        assert_eq!(percentile(&ten, 50), Some(5));
        assert_eq!(percentile(&ten, 95), Some(10));
        assert_eq!(percentile(&ten, 99), Some(10));
        assert_eq!(percentile(&ten, 1), Some(1));
        assert_eq!(percentile(&ten, 100), Some(10));
        // Twenty values: the 95th is the 19th, the 50th the 10th.
        let twenty: Vec<u64> = (1..=20).map(|n| n * 10).collect();
        assert_eq!(percentile(&twenty, 95), Some(190));
        assert_eq!(percentile(&twenty, 50), Some(100));
        assert_eq!(percentile(&[7], 50), Some(7));
        assert_eq!(percentile(&[], 50), None);
        // Past the last rank there is no value.
        assert_eq!(percentile(&ten, 101), None);
    }

    #[test]
    fn nineteen_values_are_too_few_and_the_99th_needs_a_hundred() {
        let values = |n: u64| (1..=n).collect::<Vec<u64>>();
        assert_eq!(cell(&values(19), 50), "too few");
        assert_eq!(cell(&values(20), 50), "10");
        assert_eq!(cell(&values(20), 95), "19");
        assert_eq!(cell(&values(99), 99), "-");
        assert_eq!(cell(&values(99), 95), "95");
        assert_eq!(cell(&values(100), 99), "99");
    }

    fn log() -> String {
        let mut text = String::new();
        // 20 clicks that ended ok, 10 to 200 ms; two that did not.
        for n in 1..=20_u64 {
            text.push_str(&format!(
                "{}\n",
                json!({ "at_ms": 1_000 + n, "caller": "a", "tool": "mouse_click", "code": "ok", "ms": n * 10 })
            ));
        }
        for code in ["human_paused", "invalid"] {
            text.push_str(&format!(
                "{}\n",
                json!({ "at_ms": 2_000, "caller": "b", "tool": "mouse_click", "code": code, "ms": 9_999 })
            ));
        }
        text.push_str(&format!(
            "{}\n",
            json!({ "at_ms": 3_000, "caller": "b", "tool": "motus_execute", "code": "done", "ms": 60_000 })
        ));
        text.push_str(&format!(
            "{}\n",
            json!({ "at_ms": 86_400_000_u64 + 3_660_000, "caller": "b", "tool": "status", "code": "ok", "ms": 1 })
        ));
        text.push_str("not a call\n\n{\"tool\":\"no_time\"}\n");
        text
    }

    #[test]
    fn the_calls_are_counted_per_tool_and_timed_only_when_they_ended_ok() {
        let mut calls = Calls::default();
        calls.add(&log(), None, 0);
        let lines = calls.lines(&["calls.jsonl".to_owned()]);
        assert_eq!(
            lines[0],
            "24 calls from 1970-01-01 00:00Z to 1970-01-02 01:01Z (2 lines not readable; read: calls.jsonl)"
        );
        // 22 clicks, 20 of them ok (90 %); the failed ones' 9999 ms are in no percentile.
        assert_eq!(
            lines[3],
            format!(
                "{:<30} {:>7} {:>5} {:>9} {:>9} {:>9}",
                "mouse_click", 22, 90, 100, 190, "-"
            )
        );
        assert!(lines[4].starts_with("status "), "{lines:?}");
        assert!(
            lines[4].ends_with("too few   too few   too few"),
            "{lines:?}"
        );
        // The objective tool comes after the direct ones.
        assert!(lines[5].starts_with("motus_execute "), "{lines:?}");
        // An objective that ended `done` succeeded: 1 of 1.
        assert!(lines[5].contains("     1   100 "), "{lines:?}");
        assert_eq!(lines.len(), 6);
    }

    #[test]
    fn a_closed_window_and_an_answered_objective_succeeded_and_a_stop_did_not() {
        for (code, yes) in [
            ("ok", true),
            ("closed", true),
            ("done", true),
            ("answered", true),
            ("partly_done", false),
            ("still_open", false),
            ("human_paused", false),
            ("", false),
        ] {
            assert_eq!(succeeded(code), yes, "{code}");
        }
    }

    #[test]
    fn a_tool_name_read_from_the_file_is_cut_and_kept_on_one_line() {
        let long = format!("x{}\u{1b}[2Jnext", "y".repeat(200));
        let mut calls = Calls::default();
        calls.add(
            &json!({ "at_ms": 1, "caller": "a", "tool": long, "code": "ok", "ms": 1 }).to_string(),
            None,
            0,
        );
        let lines = calls.lines(&[]);
        let name = lines[3].split_whitespace().next().expect("a name");
        assert_eq!(name.chars().count(), 64);
        assert!(lines.iter().all(|line| !line.chars().any(char::is_control)));
    }

    #[test]
    fn a_caller_and_a_start_narrow_what_is_counted() {
        let mut of_b = Calls::default();
        of_b.add(&log(), Some("b"), 0);
        assert!(of_b.lines(&[])[0].starts_with("4 calls "));
        let mut late = Calls::default();
        late.add(&log(), None, 3_000);
        assert!(late.lines(&[])[0].starts_with("2 calls "));
        let mut after = Calls::default();
        after.add(&log(), None, u64::MAX);
        assert_eq!(
            after.lines(&["calls.jsonl".to_owned()]),
            ["no call in the period (2 lines not readable; read: calls.jsonl)"]
        );
    }

    #[test]
    fn operations_are_counted_by_their_ending_and_their_numbers() {
        let mut operations = Operations::default();
        for n in 1..=20_u64 {
            operations.add(
                "completed",
                Some("ok"),
                n * 60_000,
                &json!({ "elapsed_ms": n * 1_000,
                    "numbers": { "model_percent": 50 + n },
                    "usage": { "model_calls": n, "input_tokens": n * 100, "output_tokens": n } }),
            );
        }
        operations.add(
            "failed",
            Some("stopped_by_person"),
            5,
            &json!({ "elapsed_ms": 30_000 }),
        );
        operations.add("running", None, 6, &Value::Null);
        let lines = operations.lines();
        assert_eq!(
            lines[0],
            "22 operations begun from 1970-01-01 00:00Z to 1970-01-01 00:20Z"
        );
        assert_eq!(lines[2], format!("  {:<40} {:>7}", "completed (ok)", 20));
        assert_eq!(
            lines[3],
            format!("  {:<40} {:>7}", "failed (stopped_by_person)", 1)
        );
        assert_eq!(lines[4], format!("  {:<40} {:>7}", "running", 1));
        assert_eq!(
            lines[5],
            "numbers of the 21 whose report keeps them (1 keep none); under 20: too few"
        );
        // 21 times: 1000..20000 and 30000; the 50th is the 11th (11000), the 95th the 20th.
        assert_eq!(
            lines[7],
            format!(
                "  {:<20} {:>7} {:>10} {:>10}",
                "time ms", 21, 11_000, 20_000
            )
        );
        // 20 shares, 51..70: the 50th is the 10th (60), the 95th the 19th (69).
        assert_eq!(
            lines[8],
            format!("  {:<20} {:>7} {:>10} {:>10}", "model share %", 20, 60, 69)
        );
        assert_eq!(
            lines[10],
            format!(
                "  {:<20} {:>7} {:>10} {:>10}",
                "tokens in", 20, 1_000, 1_900
            )
        );
        assert_eq!(
            Operations::default().lines(),
            ["no operation in the period"]
        );
    }

    /// The table of `lines`.
    fn phases(lines: &[Value]) -> Vec<String> {
        let mut phases = Phases::default();
        for line in lines {
            phases.add(line);
        }
        phases.lines(0)
    }

    /// The row of a stage or a count, by its name.
    fn stage<'a>(lines: &'a [String], name: &str) -> &'a str {
        let start = format!("  {name} ");
        lines
            .iter()
            .find(|line| line.starts_with(&start))
            .unwrap_or_else(|| panic!("no row {name}: {lines:?}"))
    }

    /// How many lines a row counts and its share: the first and last words after its name.
    fn counted(row: &str) -> (&str, &str) {
        let mut words = row.get(30..).expect("columns").split_whitespace();
        let lines = words.next().expect("lines");
        (lines, words.next_back().expect("share"))
    }

    #[test]
    fn phases_group_by_kind_and_tool_and_give_each_stage_its_share() {
        let call = |at: u64, gate: u64, body: u64, other: u64| {
            json!({ "kind": "call", "at_ms": at, "version": "0.4.10", "tool": "screen_text",
                "gate": gate, "body": body, "other": other, "total": gate + body + other })
        };
        let lines = phases(&[call(1, 10, 30, 5), call(2, 20, 40, 5), call(3, 30, 50, 10)]);
        assert_eq!(
            lines[0],
            "3 lines from 1970-01-01 00:00Z to 1970-01-01 00:00Z \
             (0 lines not readable; 0 lines dropped)"
        );
        assert_eq!(
            lines[3],
            format!(
                "{:<30} {:>7} {:>9} {:>9}",
                "call screen_text", 3, "too few", "too few"
            )
        );
        // 200 ms in all: gate 60, body 120, other 20.
        for (at, name, share) in [(4, "gate", "30"), (5, "body", "60"), (6, "other", "10")] {
            assert_eq!(
                lines[at],
                format!(
                    "  {name:<28} {:>7} {:>9} {:>9} {share:>5}",
                    3, "too few", "too few"
                )
            );
        }
        assert_eq!(lines.len(), 7);
    }

    #[test]
    fn a_stage_absent_from_a_line_is_not_counted_as_zero() {
        let lines = phases(&[
            json!({ "kind": "call", "at_ms": 1, "gate": 1, "other": 0, "total": 1 }),
            json!({ "kind": "call", "at_ms": 2, "gate": 1, "intent": 4, "other": 0, "total": 5 }),
            json!({ "kind": "call", "at_ms": 3, "gate": 1, "other": 0, "total": 1 }),
        ]);
        assert_eq!(counted(stage(&lines, "gate")).0, "3");
        assert_eq!(counted(stage(&lines, "intent")).0, "1");
    }

    #[test]
    fn counts_are_shown_as_counts_and_never_added_to_a_time() {
        let lines = phases(&[
            json!({ "kind": "capture", "at_ms": 1, "tool": "screen_capture",
            "capture": 30, "mask": 10, "other": 0, "total": 40, "pixels": 2_073_600 }),
        ]);
        assert!(lines[3].starts_with("capture screen_capture "), "{lines:?}");
        assert_eq!(counted(stage(&lines, "capture")).1, "75");
        assert_eq!(counted(stage(&lines, "mask")).1, "25");
        assert_eq!(counted(stage(&lines, "pixels (count)")), ("1", "-"));
        assert!(
            !lines.iter().any(|line| line.contains("do not add up")),
            "{lines:?}"
        );
    }

    #[test]
    fn keys_outside_the_sum_have_no_share() {
        let lines = phases(&[
            json!({ "kind": "evidence", "at_ms": 1, "waited": 500, "write": 8, "other": 2,
                "total": 10 }),
            json!({ "kind": "model", "at_ms": 2, "headers": 70, "body": 20, "total": 100 }),
        ]);
        assert_eq!(counted(stage(&lines, "waited")).1, "-");
        assert_eq!(counted(stage(&lines, "write")).1, "80");
        assert_eq!(counted(stage(&lines, "headers")).1, "-");
        assert_eq!(counted(stage(&lines, "body")).1, "-");
        assert!(
            !lines.iter().any(|line| line.contains("do not add up")),
            "{lines:?}"
        );
    }

    #[test]
    fn a_line_whose_stages_do_not_add_up_is_counted() {
        let lines = phases(&[
            json!({ "kind": "call", "at_ms": 1, "gate": 5, "other": 0, "total": 9 }),
            json!({ "kind": "call", "at_ms": 2, "gate": 5, "other": 4, "total": 9 }),
        ]);
        assert_eq!(
            lines.last().map(String::as_str),
            Some("  lines whose stages do not add up: 1")
        );
    }

    #[test]
    fn a_tool_name_from_the_file_is_cut_and_a_made_up_key_is_shown_as_a_time_only_if_numeric() {
        let long = format!("x{}\u{1b}[2Jnext", "y".repeat(200));
        let lines = phases(&[json!({ "kind": "call", "at_ms": 1, "tool": long,
            "zebra": 3, "secret": "typed words", "dropped": 2 })]);
        assert!(lines[0].ends_with("2 lines dropped)"), "{lines:?}");
        let name = lines[3].split_whitespace().nth(1).expect("a name");
        assert_eq!(name, crate::calls::tool_name(&long));
        assert_eq!(counted(stage(&lines, "zebra")).0, "1");
        assert!(
            lines
                .iter()
                .all(|line| !line.contains("secret") && !line.contains("typed words")),
            "{lines:?}"
        );
        assert!(lines.iter().all(|line| !line.chars().any(char::is_control)));
    }

    #[test]
    fn no_line_in_the_period_says_so() {
        assert_eq!(Phases::default().lines(3), ["no timing line in the period"]);
    }
}
