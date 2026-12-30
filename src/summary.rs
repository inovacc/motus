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

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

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
}
