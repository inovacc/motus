//! Whether a field read back after typing holds exactly what was typed, inserted once into what
//! it held before. Pure, so the rule is tested without a desktop.
//!
//! Line endings are compared as `\n` (rich edit controls store `\r`), and one trailing line
//! break present in both readings is ignored (rich edit documents always end with one).

/// The outcome of reading a field back.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    /// `after` is `before` with `typed` inserted at one position.
    Verified,
    /// The field holds exactly what was typed in place of the prior value.
    Replaced,
    /// The field holds something else (an autocomplete added text,
    /// a character was lost or the wrong control had focus).
    Mismatch,
}

impl Verdict {
    pub fn label(self) -> &'static str {
        match self {
            Self::Verified => "verified",
            Self::Replaced => "replaced",
            Self::Mismatch => "mismatch",
        }
    }
}

fn normalize(s: &str) -> Vec<char> {
    s.replace("\r\n", "\n")
        .replace('\r', "\n")
        .chars()
        .collect()
}

/// Both readings with their line endings alike, and the line break both end with left out.
fn readings(before: &str, after: &str) -> (Vec<char>, Vec<char>) {
    let mut b = normalize(before);
    let mut a = normalize(after);
    if b.last() == Some(&'\n') && a.last() == Some(&'\n') {
        b.pop();
        a.pop();
    }
    (b, a)
}

/// How a field that is a [`Verdict::Mismatch`] differs from what it held plus what was typed
/// (BUG-013), by counts only and never the text: the kind tells an editor that added a bracket
/// from a lost character and from keys that went elsewhere.
pub fn difference(before: &str, after: &str, typed: &str) -> String {
    let (b, a) = readings(before, after);
    let expected = b.len().saturating_add(normalize(typed).len());
    if a == b {
        return "the field is as it was before".into();
    }
    let by = a.len().abs_diff(expected);
    let characters = if by == 1 { "character" } else { "characters" };
    match a.len().cmp(&expected) {
        std::cmp::Ordering::Greater => format!("{by} more {characters} than expected"),
        std::cmp::Ordering::Less => format!("{by} fewer {characters} than expected"),
        std::cmp::Ordering::Equal => "as many characters as expected, some different".into(),
    }
}

pub fn check(before: &str, after: &str, typed: &str) -> Verdict {
    let (b, a) = readings(before, after);
    let t = normalize(typed);
    if !b.is_empty() && a != b && a.strip_suffix(&['\n']).unwrap_or(&a) == t {
        return Verdict::Replaced;
    }
    if a.len() != b.len() + t.len() {
        return Verdict::Mismatch;
    }
    // `after` must agree with `before` up to the insertion point and after it.
    let prefix = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    let suffix = a
        .iter()
        .rev()
        .zip(b.iter().rev())
        .take_while(|(x, y)| x == y)
        .count();
    let lowest = b.len().saturating_sub(suffix);
    let highest = prefix.min(b.len());
    if lowest > highest {
        return Verdict::Mismatch;
    }
    if (lowest..=highest).any(|i| a[i..i + t.len()] == t[..]) {
        Verdict::Verified
    } else {
        Verdict::Mismatch
    }
}

/// [`difference`] from the two readings of one field. The value is told before the text range,
/// which can be something else than what the field holds (BUG-140), unless the value is as it was
/// and the range is not: then the range is the one that saw the typing.
pub fn difference_of(
    text: Option<(&str, &str)>,
    value: Option<(&str, &str)>,
    typed: &str,
) -> Option<String> {
    let changed = |reading: &(&str, &str)| {
        let (b, a) = readings(reading.0, reading.1);
        a != b
    };
    value
        .filter(changed)
        .or(text.filter(changed))
        .or(value)
        .or(text)
        .map(|(before, after)| difference(before, after, typed))
}

/// The verdict from two readings of one field, each a (before, after) pair: its text (UIA's
/// TextPattern) and its value (ValuePattern). Either one showing the typed text inserted once is
/// enough: a page's edit can expose a text range that is not what it holds while its value is
/// exactly the typed text (BUG-140). `None` when the field gave neither reading on both sides.
pub fn check_readings(
    text: Option<(&str, &str)>,
    value: Option<(&str, &str)>,
    typed: &str,
) -> Option<Verdict> {
    let verdicts = [text, value].map(|r| r.map(|(before, after)| check(before, after, typed)));
    if verdicts.contains(&Some(Verdict::Verified)) {
        Some(Verdict::Verified)
    } else if verdicts.contains(&Some(Verdict::Replaced)) {
        Some(Verdict::Replaced)
    } else {
        verdicts.into_iter().flatten().next()
    }
}

/// The classes of a console's text area: Windows Terminal's (`TermControl`, read in warden's
/// operation 0050a940 of 2026-12-17) and the classic console's window.
pub const CONSOLE_CLASSES: [&str; 2] = ["TermControl", "ConsoleWindowClass"];

/// How much may follow the typed line at the end of a console's buffer, whitespace left out: a
/// suggestion PSReadLine draws after the cursor, a prompt's right part.
const CONSOLE_TAIL_BYTES: usize = 256;

/// A console's text after typing (BUG-229). Its reading is the whole screen buffer: a long line
/// wraps, padding fills each row, and the shell may draw a suggestion after the cursor, so the
/// buffer is never the old one with the typed text inserted. The typed text is held when it
/// appears more times in the buffer than it did before, whitespace left out of both.
pub fn check_console(before: &str, after: &str, typed: &str) -> Verdict {
    // Rows joined and every space and line break left out: a row may end padded or break at a
    // space, so whitespace is not compared.
    let bare = |s: &str| -> String { s.chars().filter(|c| !c.is_whitespace()).collect() };
    let typed = bare(typed);
    if typed.is_empty() {
        return Verdict::Mismatch;
    }
    let (before, after) = (bare(before), bare(after));
    // And its last copy sits at the end of the buffer, where the cursor is: an older copy
    // further up, or one in output, is not the line just typed (Codex). What may follow it there
    // is a suggestion the shell draws, which is short.
    let at_the_end = after
        .rfind(typed.as_str())
        .is_some_and(|at| after.len() - (at + typed.len()) <= CONSOLE_TAIL_BYTES);
    if at_the_end && after.matches(typed.as_str()).count() > before.matches(typed.as_str()).count()
    {
        Verdict::Verified
    } else {
        Verdict::Mismatch
    }
}

/// What a console's two readings had in common with the line typed, as counts only (BUG-229):
/// enough to tell a line that never arrived from one Motus failed to find. Whitespace is left
/// out of every number, as [`check_console`] leaves it out.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
pub struct ConsoleCounts {
    /// Times the whole line was in the buffer before, and after.
    pub copies_before: usize,
    pub copies_after: usize,
    /// Characters after its last copy; none when there is no copy.
    pub chars_after_last: Option<usize>,
    /// Characters the buffer held before, and after.
    pub chars_before: usize,
    pub chars_after: usize,
    /// Characters of the line.
    pub chars_typed: usize,
    /// The longest start of the line, in characters, found at the end of the buffer before, and
    /// after: growing to the whole line when it arrived, to part of it when it was cut. A few
    /// characters can be there by chance. None for a line over [`CONSOLE_START_BYTES`].
    pub start_before: Option<usize>,
    pub start_after: Option<usize>,
    /// How long Motus waited for the line, in milliseconds.
    pub waited_ms: u64,
}

/// The longest line whose start is looked for in a console: the search compares it at every place
/// of the buffer's end, which holds the line and [`CONSOLE_TAIL_BYTES`].
const CONSOLE_START_BYTES: usize = 4_000;

/// How many characters of the start of `line` are found, at the most, in the end of `text`.
fn longest_start_at_the_end(text: &str, line: &str) -> usize {
    let mut from = text.len().saturating_sub(line.len() + CONSOLE_TAIL_BYTES);
    while !text.is_char_boundary(from) {
        from += 1;
    }
    let end = &text[from..];
    end.char_indices()
        .map(|(at, _)| {
            let same = end[at..].chars().zip(line.chars());
            same.take_while(|(a, b)| a == b).count()
        })
        .max()
        .unwrap_or(0)
}

/// The counts of [`ConsoleCounts`] for two readings of a console.
pub fn console_counts(before: &str, after: &str, typed: &str, waited_ms: u64) -> ConsoleCounts {
    let bare = |s: &str| -> String { s.chars().filter(|c| !c.is_whitespace()).collect() };
    let (before, after, typed) = (bare(before), bare(after), bare(typed));
    let copies = |text: &str, line: &str| {
        if line.is_empty() {
            0
        } else {
            text.matches(line).count()
        }
    };
    let start = |text: &str| {
        (typed.len() <= CONSOLE_START_BYTES).then(|| longest_start_at_the_end(text, &typed))
    };
    ConsoleCounts {
        copies_before: copies(&before, &typed),
        copies_after: copies(&after, &typed),
        chars_after_last: (!typed.is_empty())
            .then(|| after.rfind(typed.as_str()))
            .flatten()
            .map(|at| after[at + typed.len()..].chars().count()),
        chars_before: before.chars().count(),
        chars_after: after.chars().count(),
        chars_typed: typed.chars().count(),
        start_before: start(&before),
        start_after: start(&after),
        waited_ms,
    }
}

/// How long a console's text has to stay the same before a line it does not hold is given up, and the
/// longest it is waited for while it changes, in milliseconds.
const CONSOLE_STILL_MS: u64 = 1_200;
const CONSOLE_MOST_MS: u64 = 10_000;

/// Reads a console again until it holds the line typed, for as long as its text goes on changing: on a
/// busy machine the shell draws a line seconds after its keys (BUG-192). `read` gives the text of before
/// the typing, the text now and the milliseconds since the first reading; its error ends the wait. A line
/// that is not held comes with its counts.
pub fn await_console<'a, E>(
    typed: &str,
    mut read: impl FnMut() -> Result<(&'a str, String, u64), E>,
) -> Result<(Verdict, Option<ConsoleCounts>), E> {
    let mut last: Option<String> = None;
    let mut changed_at = 0;
    loop {
        let (before, now, at) = read()?;
        if check_console(before, &now, typed) == Verdict::Verified {
            return Ok((Verdict::Verified, None));
        }
        if last.as_ref() != Some(&now) {
            changed_at = at;
        }
        if at.saturating_sub(changed_at) >= CONSOLE_STILL_MS || at >= CONSOLE_MOST_MS {
            let counts = console_counts(before, &now, typed, at);
            return Ok((Verdict::Mismatch, Some(counts)));
        }
        last = Some(now);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// BUG-013: a field that does not hold what was typed says how it differs, by counts.
    #[test]
    fn a_mismatch_says_its_kind_of_difference_and_never_the_text() {
        for (before, after, typed, said) in [
            // An editor closed the bracket itself.
            ("", "f()", "f(", "1 more character than expected"),
            ("ab", "abcdeXY", "cde", "2 more characters than expected"),
            ("", "hell", "hello", "1 fewer character than expected"),
            ("ab", "abc", "cde", "2 fewer characters than expected"),
            (
                "",
                "hellO",
                "hello",
                "as many characters as expected, some different",
            ),
            ("ab", "ab", "cde", "the field is as it was before"),
            ("", "", "x", "the field is as it was before"),
            // The line break a rich edit ends with, and its line endings, are not a difference.
            ("\r", "f()\r", "f(", "1 more character than expected"),
            ("a\r\nb", "a\nbcX", "c", "1 more character than expected"),
        ] {
            assert_eq!(check(before, after, typed), Verdict::Mismatch, "{said}");
            assert_eq!(difference(before, after, typed), said);
        }
        // Text range and value apart: the value, unless only the range saw the typing.
        let (more, fewer) = (("", "f()"), ("", "f"));
        let said = |text, value| difference_of(text, value, "f(");
        assert_eq!(
            said(Some(fewer), Some(more)).as_deref(),
            Some("1 more character than expected")
        );
        assert_eq!(
            said(Some(fewer), Some(("", ""))).as_deref(),
            Some("1 fewer character than expected")
        );
        assert_eq!(
            said(Some(("x", "x")), Some(more)).as_deref(),
            Some("1 more character than expected")
        );
        assert_eq!(
            said(Some(fewer), None).as_deref(),
            Some("1 fewer character than expected")
        );
        assert_eq!(said(None, None), None);
    }

    /// BUG-192: on 2026-12-23 a terminal showed 12 of 14 characters 1.2 s after the keys, and the Enter
    /// that followed was refused. A line still being drawn is waited for; one that stays cut is not.
    #[test]
    fn a_console_that_is_still_drawing_the_line_is_waited_for() {
        const PROMPT: &str = "PS C:\\w> ";
        const LINE: &str = "echo BRAVO-9032";
        // `shown` says how many characters of the line are drawn at a time, in milliseconds.
        let wait = |shown: &dyn Fn(u64) -> String| {
            let mut at = 0;
            let mut readings = 0;
            let read = || {
                let now = at;
                at += 100;
                readings += 1;
                Ok::<_, &'static str>((PROMPT, format!("{PROMPT}{}", shown(now)), now))
            };
            let (verdict, counts) = await_console(LINE, read).unwrap();
            (verdict, counts, readings)
        };
        let of_line =
            |chars: u64| -> String { LINE.chars().take(usize::try_from(chars).unwrap()).collect() };
        // One character every 400 ms: whole after 6 s, and never still for as long as 1.2 s.
        let (verdict, counts, _) = wait(&|at| of_line(at / 400));
        assert_eq!((verdict, counts), (Verdict::Verified, None));
        // Cut at 12 characters for good: given up 1.2 s after the last one, with its counts.
        let (verdict, counts, _) = wait(&|at| of_line((at / 100).min(12)));
        assert_eq!(verdict, Verdict::Mismatch);
        assert_eq!(counts.unwrap().waited_ms, 1_200 + CONSOLE_STILL_MS);
        // A program that never stops writing ends the wait too.
        let (verdict, counts, readings) = wait(&|at| format!("line {at}"));
        assert_eq!(verdict, Verdict::Mismatch);
        assert_eq!(counts.unwrap().waited_ms, CONSOLE_MOST_MS);
        assert_eq!(readings, 101);
        // The focus moved, or there is no text: told as such, at once.
        assert_eq!(
            await_console(LINE, || Err("focus_moved")),
            Err("focus_moved")
        );
    }

    /// BUG-229: warden's 83-character cd line into Windows Terminal read back as not held. The
    /// buffer wraps it, pads its rows and may draw a suggestion after it; it is held all the same.
    #[test]
    fn a_line_typed_into_a_console_is_held_through_wraps_padding_and_a_suggestion() {
        let typed =
            "cd C:\\Users\\someone\\work\\a-long-folder-name\\another-folder\\and-one-more ";
        let before = "PS C:\\> \r\n\r\n";
        let wrapped = format!("PS C:\\> {}   \r\n{}    \r\n", &typed[..40], &typed[40..]);
        assert_eq!(check_console(before, &wrapped, typed), Verdict::Verified);
        let suggested = format!("PS C:\\> {typed}ls -la\r\n");
        assert_eq!(check_console(before, &suggested, typed), Verdict::Verified);
        // Nothing new in the buffer, or only part of the line: not held.
        assert_eq!(check_console(before, before, typed), Verdict::Mismatch);
        let part = format!("PS C:\\> {}\r\n", &typed[..30]);
        assert_eq!(check_console(before, &part, typed), Verdict::Mismatch);
        // The same line typed once before: it must appear once more.
        let once = format!("PS C:\\> {typed}\r\nPS C:\\> ");
        assert_eq!(check_console(&once, &once, typed), Verdict::Mismatch);
        let twice = format!("{once}{typed}");
        assert_eq!(check_console(&once, &twice, typed), Verdict::Verified);
        // A copy that is not at the end, where the cursor is (output after it): not the line typed.
        let in_output = format!("PS C:\\> \r\n{typed}\r\n{}", "output line\r\n".repeat(40));
        assert_eq!(check_console(before, &in_output, typed), Verdict::Mismatch);
        // Nothing to look for: not held.
        assert_eq!(
            check_console(before, "PS C:\\> x", " \r\n"),
            Verdict::Mismatch
        );
        assert_eq!(check_console("", "", ""), Verdict::Mismatch);
    }

    /// BUG-229: the counts tell a line that never arrived, one cut short and one Motus refused
    /// because of what follows it; none of them carries the text.
    #[test]
    fn a_console_reading_is_told_apart_by_its_counts() {
        let typed = "ls -la";
        let before = "PS C:\\> ";
        let nothing = console_counts(before, before, typed, 900);
        assert_eq!((nothing.copies_after, nothing.start_after), (0, Some(0)));
        assert_eq!((nothing.chars_typed, nothing.waited_ms), (5, 900));
        let cut = console_counts(before, "PS C:\\> ls -", typed, 0);
        assert_eq!((cut.copies_after, cut.start_after), (0, Some(3)));
        let followed = format!("PS C:\\> ls -la\r\n{}", "x".repeat(400));
        let followed = console_counts(before, &followed, typed, 0);
        assert_eq!((followed.copies_before, followed.copies_after), (0, 1));
        assert_eq!(followed.chars_after_last, Some(400));
        // 400 characters follow it: its start is no longer at the end.
        assert_eq!(followed.start_after, Some(0));
        // Its first character was there before it was typed (Codex): the whole line is counted.
        let there = console_counts("a", "ab", "ab", 0);
        assert_eq!((there.start_before, there.start_after), (Some(1), Some(2)));
        // Nothing to look for, and a character wider than a byte.
        let empty = console_counts(before, before, " ", 0);
        assert_eq!((empty.chars_typed, empty.chars_after_last), (0, None));
        assert_eq!(console_counts("", "año", "año", 0).start_after, Some(3));
        // The end of the buffer never begins inside a character.
        let wide = "ñ".repeat(400);
        assert_eq!(console_counts("", &wide, "ñx", 0).start_after, Some(1));
        // At the longest line the start is looked for, and one past it.
        let long = "x".repeat(CONSOLE_START_BYTES);
        let at = console_counts("", &long, &long, 0);
        assert_eq!(at.start_after, Some(CONSOLE_START_BYTES));
        let over = format!("{long}x");
        assert_eq!(console_counts("", &over, &over, 0).start_after, None);
    }

    #[test]
    fn a_value_that_holds_the_typed_text_verifies_when_the_text_reading_disagrees() {
        let typed = "Reschedule the meeting about project Alder";
        // The page's text range reads something else; its value went from empty to exactly
        // what was typed (planchet, rc.16, ST-097: value_chars 0 then 42).
        assert_eq!(
            check_readings(Some(("", "Ask Lumi")), Some(("", typed)), typed),
            Some(Verdict::Verified)
        );
        assert_eq!(
            check_readings(Some(("", typed)), Some(("", "x")), typed),
            Some(Verdict::Verified)
        );
        assert_eq!(
            check_readings(Some(("", "Ask Lumi")), Some(("", "Reschedule")), typed),
            Some(Verdict::Mismatch)
        );
        assert_eq!(
            check_readings(None, Some(("", "Reschedule")), typed),
            Some(Verdict::Mismatch)
        );
        assert_eq!(
            check_readings(None, Some(("", typed)), typed),
            Some(Verdict::Verified)
        );
        assert_eq!(check_readings(None, None, typed), None);
    }

    #[test]
    fn insertion_anywhere_is_verified() {
        assert_eq!(check("", "hello", "hello"), Verdict::Verified);
        assert_eq!(check("ab", "aXYb", "XY"), Verdict::Verified);
        assert_eq!(check("ab", "XYab", "XY"), Verdict::Verified);
        assert_eq!(check("ab", "abXY", "XY"), Verdict::Verified);
        // Inserting letters equal to their neighbours is ambiguous but still exact.
        assert_eq!(check("helo", "hello", "l"), Verdict::Verified);
        assert_eq!(check("aaa", "aaaaa", "aa"), Verdict::Verified);
    }

    #[test]
    fn rich_edit_line_endings_and_final_break_match() {
        assert_eq!(check("\r", "one\rtwo\r", "one\ntwo"), Verdict::Verified);
        // A rich edit holding "x" and a line break, plus its own final break, gets "yz"
        // typed on the second line.
        assert_eq!(check("x\r\r", "x\ryz\r", "yz"), Verdict::Verified);
        assert_eq!(check("x\r\n\r\n", "x\r\nyz\r\n", "yz"), Verdict::Verified);
    }

    /// BUG-263: ctrl+a and a text typed over what the field held.
    #[test]
    fn a_text_typed_over_the_whole_field_is_told_as_replaced() {
        assert_eq!(check("selected", "hello", "hello"), Verdict::Replaced);
        assert_eq!(check("a\rb\r", "one\rtwo\r", "one\ntwo"), Verdict::Replaced);
        assert_eq!(check("a\rb", "one\rtwo\r", "one\ntwo"), Verdict::Replaced);
        assert_eq!(
            check_readings(Some(("a", "b!")), Some(("a", "b")), "b"),
            Some(Verdict::Replaced)
        );
    }

    #[test]
    fn anything_else_is_a_mismatch() {
        assert_eq!(check("", "helo", "hello"), Verdict::Mismatch);
        assert_eq!(check("", "hello!", "hello"), Verdict::Mismatch);
        assert_eq!(check("selected", "hello!", "hello"), Verdict::Mismatch);
        assert_eq!(check("hello", "hello", "hello"), Verdict::Mismatch);
        assert_eq!(check("ab", "aXbY", "XY"), Verdict::Mismatch);
        assert_eq!(check("ab", "abXZ", "XY"), Verdict::Mismatch);
    }

    #[test]
    fn labels() {
        assert_eq!(Verdict::Verified.label(), "verified");
        assert_eq!(Verdict::Replaced.label(), "replaced");
        assert_eq!(Verdict::Mismatch.label(), "mismatch");
    }
}
