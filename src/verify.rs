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
    /// The field holds something else (a selection was replaced, an autocomplete added text,
    /// a character was lost or the wrong control had focus).
    Mismatch,
}

impl Verdict {
    pub fn label(self) -> &'static str {
        match self {
            Self::Verified => "verified",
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

pub fn check(before: &str, after: &str, typed: &str) -> Verdict {
    let mut b = normalize(before);
    let mut a = normalize(after);
    let t = normalize(typed);
    if b.last() == Some(&'\n') && a.last() == Some(&'\n') {
        b.pop();
        a.pop();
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

#[cfg(test)]
mod tests {
    use super::*;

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

    #[test]
    fn anything_else_is_a_mismatch() {
        assert_eq!(check("", "helo", "hello"), Verdict::Mismatch);
        assert_eq!(check("", "hello!", "hello"), Verdict::Mismatch);
        assert_eq!(check("selected", "hello", "hello"), Verdict::Mismatch);
        assert_eq!(check("ab", "aXbY", "XY"), Verdict::Mismatch);
        assert_eq!(check("ab", "abXZ", "XY"), Verdict::Mismatch);
    }

    #[test]
    fn labels() {
        assert_eq!(Verdict::Verified.label(), "verified");
        assert_eq!(Verdict::Mismatch.label(), "mismatch");
    }
}
