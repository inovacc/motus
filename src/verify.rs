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

#[cfg(test)]
mod tests {
    use super::*;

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
